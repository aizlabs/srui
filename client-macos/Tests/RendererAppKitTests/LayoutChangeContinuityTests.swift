//
// LayoutChangeContinuityTests.swift
// RendererAppKitTests
//
// PX-073-G11 (§12.2, §22.4, §22.5, §23): a layout change keeps the window and what each pane
// shows.
//
// - A structural commit (a panel hidden, shown, moved, the defaults restored: MOVE_NODE,
//   REORDER_CHILDREN, CREATE_NODE, DELETE_NODE) is applied in place. The Surface window, the
//   Split and its panes are the same objects afterwards, as is every view outside the subtree the
//   commit names; a table keeps its own scroll position, its selection and keyboard focus.
// - Whatever a sequence of structural commits does, the mounted tree is the one a mount of the
//   committed store gives (same native class per node, same child order).
// - Each Scroll keeps the content it shows where it was, clamped to the new content, across a
//   panel layout change and across a `visibility` change of a large subtree.
// - A resize from 1617 x 942 to 760 x 560 leaves table rows in view in the process pane.
//
// Every tree is standard nodes only, mounted through LayoutRenderer in a real Surface window;
// nothing here is srtop-specific and nothing is sent.
//

import AppKit
import SemanticModel
import Testing
import Text
@testable import RendererAppKit
@testable import Collections

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct LayoutChangeContinuityTests {
    typealias Op = SemanticModel.Operation

    static let surface = NodeId(1)
    static let split = NodeId(2)
    static let root = NodeId(5)
    static let panelPane = NodeId(10)
    static let panels = NodeId(11)
    static let samplingRow = NodeId(12)
    static let layoutControls = NodeId(13)
    static let groups = [NodeId(14), NodeId(15)]
    static let hiddenPanels = NodeId(16)
    static let panelTail = NodeId(17)
    static let listPane = NodeId(20)
    static let listColumn = NodeId(21)
    static let filterRow = NodeId(22)
    static let filter = NodeId(260)
    static let chooserRow = NodeId(23)
    static let inspector = NodeId(25)
    static let table = NodeId(30)
    static let model = ModelId(7)
    static let restore = NodeId(230)
    static let compact = NSSize(width: 760, height: 560)
    static let wide = NSSize(width: 1617, height: 942)

    static func panel(_ index: Int) -> NodeId { NodeId(150 + UInt64(index)) }
    static func heading(_ index: Int) -> NodeId { NodeId(160 + UInt64(index)) }
    static func toggle(_ index: Int) -> NodeId { NodeId(170 + UInt64(index)) }
    static func graph(_ index: Int) -> NodeId { NodeId(190 + UInt64(index)) }
    static func controlRow(_ index: Int) -> NodeId { NodeId(200 + UInt64(index)) }
    static func control(_ index: Int, _ button: Int) -> NodeId { NodeId(210 + UInt64(index * 3 + button)) }

    static func node(_ id: NodeId, _ type: TypeRef, _ parent: NodeId?, _ properties: [(PropertyRef, Value)] = []) -> Op {
        .createNode(id: id, nodeType: type, parentID: parent, properties: properties)
    }
    static func text(_ id: NodeId, _ parent: NodeId, _ text: String, _ properties: [(PropertyRef, Value)] = []) -> Op {
        node(id, .text, parent, [(.text, .string(text))] + properties)
    }
    static func button(_ id: NodeId, _ parent: NodeId, _ label: String) -> Op {
        node(id, .button, parent, [(.label, .string(label))])
    }
    static let fill: (PropertyRef, Value) = (.horizontalAlignment, .enumToken(.horizontalAlignmentFill))
    static let spacing: (PropertyRef, Value) = (.spacingRole, .enumToken(.spacingRoleNormal))
    static func minimum(_ width: Double, _ height: Double) -> (PropertyRef, Value) {
        (.minimumSize, .size(Size(width: width, height: height)))
    }
    static let collapsed: (PropertyRef, Value) = (.visibility, .enumToken(.visibilityCollapsed))

    /// A model-backed table (its own scroller, as a process list has), 200 rows.
    static func tableOps(parent: NodeId) -> [Op] {
        [
            .createModel(id: model, modelType: .table, itemCount: 0),
            .modelInsert(id: model, index: 0, items: (0..<200).map {
                ModelItem(itemID: ItemId(UInt64($0 + 1)), value: .string("process \($0)"))
            }),
            node(table, .table, parent, [
                (.modelRef, .unsignedInt(model.value)), (.columns, .list([.string("Command")])),
                (.selectionMode, .enumToken(.selectionModeSingle)), minimum(0, 280),
            ]),
        ]
    }

    /// A dashboard's shape: a stacked Split of two Scroll panes. The panel pane holds a sampling
    /// row, one row of layout controls per panel, two panel groups (wrapping Rows of growing panel
    /// Columns, 440 pt at least, each with a tall graph-sized leaf), a collapsed container for
    /// hidden panels, and a tail. The process pane holds a filter row, a row of chooser buttons
    /// (twelve, or the sixty a resize needs to push the table out of the pane), a model-backed
    /// table and an inspector.
    static func dashboard(chooserButtons: Int = 12) -> [Op] {
        var ops: [Op] = [
            node(surface, .surface, nil, [(.label, .string("Process Explorer"))]),
            node(root, .column, surface, [fill, spacing, (.grow, .float64(1))]),
            text(NodeId(6), root, "Process Explorer"),
            node(split, .split, root, [(.splitAxis, .enumToken(.splitAxisStacked)), (.grow, .float64(1))]),
            node(panelPane, .scroll, split, [(.label, .string("Host activity"))]),
            node(panels, .column, panelPane, [spacing]),
            node(samplingRow, .row, panels, [spacing]),
            button(NodeId(120), samplingRow, "Pause view"),
            button(NodeId(121), samplingRow, "Refresh now"),
            node(layoutControls, .column, panels, [spacing, (.label, .string("Panel layout"))]),
        ]
        let names = ["CPU", "Memory and swap", "Disk", "Network"]
        for (index, name) in names.enumerated() {
            ops.append(node(controlRow(index), .row, layoutControls, [spacing]))
            for (offset, verb) in ["Hide", "Move earlier:", "Move later:"].enumerated() {
                ops.append(button(control(index, offset), controlRow(index), "\(verb) \(name) panel"))
            }
        }
        ops.append(button(restore, layoutControls, "Restore default panels"))
        for group in groups {
            ops.append(node(group, .row, panels, [spacing]))
        }
        ops.append(node(hiddenPanels, .column, panels, [collapsed, (.label, .string("Hidden panels"))]))
        for (index, name) in names.enumerated() {
            ops += [
                node(panel(index), .column, groups[index / 2], [(.grow, .float64(1)), minimum(440, 0), (.label, .string("\(name) panel"))]),
                text(heading(index), panel(index), name),
                button(toggle(index), panel(index), "Expand \(name) panel"),
                text(graph(index), panel(index), "\(name) graph", [minimum(0, 150)]),
            ]
        }
        ops.append(text(panelTail, panels, "Block devices and interfaces", [minimum(0, 320)]))
        ops += [
            node(listPane, .scroll, split, [(.grow, .float64(1)), minimum(0, 160), (.label, .string("Processes"))]),
            node(listColumn, .column, listPane, [fill, spacing]),
            node(filterRow, .row, listColumn, [spacing]),
            node(filter, .textInput, filterRow, [(.label, .string("Filter"))]),
            text(NodeId(261), filterRow, "Filter: none · showing all 200 processes of 200 collected"),
            node(chooserRow, .row, listColumn, [spacing]),
        ]
        for index in 0..<chooserButtons {
            ops.append(button(NodeId(300 + UInt64(index)), chooserRow, "Column control \(index)"))
        }
        ops += tableOps(parent: listColumn)
        ops += [
            node(inspector, .column, listColumn, [(.label, .string("Inspector"))]),
            text(NodeId(250), inspector, "Selected process: PID 4102 · worker"),
            text(NodeId(251), inspector, "Process history: recorded since 07:34:53 UTC; no gaps", [minimum(0, 260)]),
        ]
        return ops
    }

    // The transactions a dashboard server sends for its panel layout controls: MOVE_NODEs into
    // the two groups and the collapsed container, and the labels that change.
    static let hideMemory: [Op] = [
        .moveNode(id: panel(1), newParentID: hiddenPanels, newChildIndex: 0),
        .moveNode(id: panel(2), newParentID: groups[0], newChildIndex: 1),
        .setProperty(id: control(1, 0), property: .label, value: .string("Show Memory and swap panel")),
    ]
    static let showMemory: [Op] = [
        .moveNode(id: panel(1), newParentID: groups[0], newChildIndex: 1),
        .moveNode(id: panel(2), newParentID: groups[1], newChildIndex: 0),
        .setProperty(id: control(1, 0), property: .label, value: .string("Hide Memory and swap panel")),
    ]
    static let moveCPULater: [Op] = [
        .moveNode(id: panel(1), newParentID: groups[0], newChildIndex: 0),
        .moveNode(id: controlRow(1), newParentID: layoutControls, newChildIndex: 0),
        .setProperty(id: control(0, 1), property: .enabled, value: .bool(true)),
    ]
    static let restoreDefaults: [Op] = [
        .moveNode(id: panel(0), newParentID: groups[0], newChildIndex: 0),
        .moveNode(id: controlRow(0), newParentID: layoutControls, newChildIndex: 0),
        .clearProperty(id: control(0, 1), property: .enabled),
    ]

    @MainActor
    final class Harness {
        let renderer: LayoutRenderer
        var store = SemanticStore()
        var interactions: [SemanticInteraction] = []
        var rangeRequests = 0

        /// Whether the windows are ordered in (concealed in a test host), which a Dialog's sheet
        /// needs to be presented.
        let shown: Bool

        /// `menuBar` is where the tree's menu-bar Menus go (PX-016-G02): a test that looks at the
        /// main menu gives one with a main menu and a key window of its own.
        init(
            _ operations: [Op], size: NSSize, shown: Bool = false, menuBar: ServerMenuBar = ServerMenuBar(),
            renderer configure: (LayoutRenderer) -> Void = { _ in }
        ) throws {
            self.shown = shown
            renderer = LayoutRenderer(menuBar: menuBar)
            for operation in operations {
                try operation.apply(to: &store)
            }
            renderer.controlFactory.onInteraction = { [weak self] in self?.interactions.append($0) }
            renderer.controlFactory.onCollectionRangeRequest = { [weak self] _ in self?.rangeRequests += 1 }
            configure(renderer)
            try renderer.mount(store: store)
            if shown {
                renderer.showWindows()
            }
            resize(to: size)
        }

        var window: NSWindow { renderer.registry.handle(for: surface)!.window! }

        func resize(to size: NSSize) {
            window.setContentSize(size)
            window.setFrameOrigin(.zero)
            layout()
        }

        func layout() {
            window.contentView?.layoutSubtreeIfNeeded()
            window.attachedSheet?.contentView?.layoutSubtreeIfNeeded()
        }

        @discardableResult
        func commit(_ operations: [Op]) throws -> [DirtyClassification] {
            var next = store
            for operation in operations {
                try operation.apply(to: &next)
            }
            let classifications = try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations),
                newStore: next
            )
            store = next
            return classifications
        }

        func view(_ id: NodeId, sourceLocation: SourceLocation = #_sourceLocation) throws -> NSView {
            try #require(renderer.registry.view(for: id), "#\(id.value) is mounted", sourceLocation: sourceLocation)
        }

        func scroll(_ id: NodeId) throws -> NSScrollView {
            try #require(try view(id) as? NSScrollView)
        }

        func tableView(_ id: NodeId = table) throws -> NSTableView {
            try #require(try scroll(id).documentView as? NSTableView)
        }

        /// The views of every mounted node, by node.
        var views: [NodeId: NSView] {
            Dictionary(uniqueKeysWithValues: renderer.registry.allHandles.map { ($0.nodeID, $0.view) })
        }

        func tearDown() {
            renderer.dismissDialogs(of: renderer.registry.allHandles)
            for handle in renderer.registry.surfaceHandles {
                handle.window?.close()
            }
        }
    }

    /// Every node of `store`.
    static func nodeIDs(_ store: SemanticStore) -> Set<NodeId> {
        var found: Set<NodeId> = []
        var pending = store.rootIDs
        while let id = pending.popLast() {
            guard found.insert(id).inserted, let node = store.getNode(id) else { continue }
            pending += node.orderedChildren
        }
        return found
    }

    // MARK: - Measuring a Scroll

    /// Distance from the top of the Scroll's document to the top of what it shows.
    static func top(_ scroll: NSScrollView) -> CGFloat {
        let document = scroll.documentView!
        let visible = scroll.contentView.convert(scroll.contentView.bounds, to: document)
        return document.isFlipped ? visible.minY - document.bounds.minY : document.bounds.maxY - visible.maxY
    }

    static func maximumTop(_ scroll: NSScrollView) -> CGFloat {
        max(0, scroll.documentView!.frame.height - scroll.contentView.bounds.height)
    }

    /// How far below the top of what the Scroll shows the top of `view` is (negative: above it).
    static func offset(of view: NSView, in scroll: NSScrollView) -> CGFloat {
        let visible = scroll.contentView.convert(scroll.contentView.bounds, to: nil)
        return visible.maxY - view.convert(view.bounds, to: nil).maxY
    }

    /// A user's scroll, as it lands on the clip view.
    static func userScroll(_ scroll: NSScrollView, toTop target: CGFloat) {
        let clip = scroll.contentView
        var bounds = clip.bounds
        let delta = target - top(scroll)
        bounds.origin.y += clip.isFlipped ? delta : -delta
        clip.scroll(to: clip.constrainBoundsRect(bounds).origin)
        scroll.reflectScrolledClipView(clip)
    }

    /// Scrolls so the top of `view` is `offset` below the top of what the Scroll shows.
    static func userScroll(_ scroll: NSScrollView, placing view: NSView, at offset: CGFloat) {
        userScroll(scroll, toTop: top(scroll) + Self.offset(of: view, in: scroll) - offset)
    }

    /// The table's rows that are entirely in view, through every clip above the table.
    static func rowsInView(_ table: NSTableView) -> [Int] {
        let visible = table.visibleRect
        let range = table.rows(in: visible)
        guard range.length > 0 else { return [] }
        return (range.location..<(range.location + range.length)).filter {
            visible.insetBy(dx: 0, dy: -0.5).contains(table.rect(ofRow: $0))
        }
    }

    // MARK: - The mounted tree against a mount of the committed store

    /// A node's children as its native view holds them.
    static func nativeChildren(of handle: RenderHandle, ids: [ObjectIdentifier: NodeId]) -> [NodeId] {
        let views: [NSView]
        switch handle.view {
        case let split as SemanticSplitView:
            views = split.panes.compactMap { $0.subviews.first }
        case let tabs as SemanticTabsView:
            views = tabs.pageIDs.compactMap { tabs.pageView(for: $0)?.subviews.first }
        case let row as WrappingRowView:
            views = row.arrangedSubviews
        case let stack as NSStackView:
            views = stack.arrangedSubviews
        case let grid as NSGridView:
            views = (0..<grid.numberOfRows).compactMap { grid.cell(atColumnIndex: 0, rowIndex: $0).contentView }
        case let scroll as NSScrollView where handle.nodeType == .scroll:
            views = (scroll.documentView as? NSStackView)?.arrangedSubviews ?? []
        default:
            views = handle.view.subviews
        }
        return views.compactMap { ids[ObjectIdentifier($0)] }
    }

    /// What a node in its window's shell shows natively (PX-016-G02): a Menu's items in native
    /// order (`?` for an item no mounted node owns), where a Menu is attached (the menu bar
    /// registration, its parent Menu, its collection), a menu item's title, mark, state and key
    /// equivalent, the Toolbar's items as the controller and as `NSToolbar` hold them, and a
    /// toolbar item's native item. Empty for content.
    static func shellShape(of handle: RenderHandle, in renderer: LayoutRenderer, items: [ObjectIdentifier: NodeId]) -> String {
        let registry = renderer.registry
        var line = ""
        if let window = handle.window {
            let bar = renderer.menuBar.menus(for: window).map { items[ObjectIdentifier($0)].map { String($0.value) } ?? "?" }
            line += " menuBar=\(bar) toolbar=\(window.toolbar != nil) toolbarStyle=\(window.toolbarStyle.rawValue)"
        }
        if let table = (handle.view as? NSScrollView)?.documentView as? NSTableView {
            line += " contextMenu=\(table.menu.flatMap { menu in registry.allHandles.first { $0.menu === menu } }.map { String($0.nodeID.value) } ?? (table.menu == nil ? "none" : "?"))"
        }
        guard let placement = handle.shellPlacement else { return line }
        line += " shell=\(placement)"
        let parent = handle.parentID.flatMap { registry.handle(for: $0) }
        if let menu = handle.menu {
            line += " items=\(menu.items.map { items[ObjectIdentifier($0)].map { String($0.value) } ?? "?" })"
        }
        if let item = handle.menuItem {
            line += " item=\(item.isSeparatorItem ? "separator" : item.title) enabled=\(item.isEnabled) hidden=\(item.isHidden)"
                + " state=\(item.state.rawValue) key=\(item.keyEquivalent)/\(item.keyEquivalentModifierMask.rawValue)"
                + " routed=\(handle.shortcutBinding != nil) inParentMenu=\(item.menu != nil && item.menu === parent?.menu)"
        }
        if let controller = handle.modelAdapter as? ContextMenuController {
            line += " attached=\(controller.isAttached)"
        }
        if let controller = renderer.controlFactory.toolbarController(of: handle) {
            line += " onWindow=\(parent?.window?.toolbar === controller.toolbar) visible=\(controller.toolbar.isVisible)"
                + " entries=\(controller.entries.map(\.nodeID.value)) shown=\(controller.shownNodeIDs.map(\.value))"
                + " native=\(controller.toolbar.items.map(\.itemIdentifier.rawValue))"
        }
        if placement == .toolbarItem {
            let controller = parent.flatMap { renderer.controlFactory.toolbarController(of: $0) }
            // Not whether the native item is enabled: AppKit disables a window's toolbar items
            // while a sheet is up on it.
            line += " toolbarItem=\(handle.toolbarItem.map { "\(type(of: $0)) \($0.label)" } ?? "none")"
                + " ofItsToolbar=\(handle.toolbarController != nil && handle.toolbarController === controller)"
                + " routed=\(handle.shortcutBinding != nil)"
        }
        return line
    }

    /// One line per mounted node: its native class, whether it is hidden, and its children in
    /// native order (a Dialog child is in its own sheet, not among them); a Tabs' tabs and shown
    /// page; what a Menu, a menu item, the Toolbar or a toolbar item shows (`shellShape`); with
    /// `frames`, also where it is in its window. Whether a Dialog is presented is checked against
    /// the committed store (`expectDialogsPresentedAsCommitted`).
    static func shape(_ renderer: LayoutRenderer, frames: Bool = false) -> [String] {
        let handles = renderer.registry.allHandles
        let ids = Dictionary(uniqueKeysWithValues: handles.map { (ObjectIdentifier($0.view), $0.nodeID) })
        let items = Dictionary(
            handles.compactMap { handle in handle.menuItem.map { (ObjectIdentifier($0), handle.nodeID) } }
        ) { first, _ in first }
        return handles.map { handle in
            // Whether a toolbar item's control is hidden is `NSToolbar`'s own business: it hides a
            // search field it has collapsed or not placed yet.
            let hidden = handle.shellPlacement == .toolbarItem ? "-" : String(handle.view.isHidden)
            var line = "#\(handle.nodeID.value) \(type(of: handle.view)) hidden=\(hidden) "
                + "children=\(nativeChildren(of: handle, ids: ids).map(\.value)) recorded=\(handle.childIDs.map(\.value))"
            line += shellShape(of: handle, in: renderer, items: items)
            if let tabs = handle.view as? SemanticTabsView {
                let titles = (0..<tabs.strip.segmentCount).map { tabs.strip.label(forSegment: $0) ?? "" }
                line += " tabs=\(tabs.tabPageIDs.map(\.value)) titles=\(titles) shown=\(tabs.shownPageID.map { String($0.value) } ?? "none")"
                    + " hidden pages=\(tabs.pageIDs.filter { tabs.pageView(for: $0)?.isHidden == true }.map(\.value))"
            }
            if handle.nodeType == .dialog {
                let controller = renderer.controlFactory.dialogController(of: handle)
                line += " in sheet=\(handle.view.window === controller?.sheet)"
            }
            // A toolbar item's control is placed by `NSToolbar`, in its own time.
            if frames, handle.nodeType != .surface, handle.shellPlacement == nil,
               handle.view.superview != nil, !handle.view.isHiddenOrHasHiddenAncestor {
                let r = SplitRenderingTests.windowRect(handle.view)
                line += " frame=\(Int(r.minX.rounded())),\(Int(r.minY.rounded())) \(Int(r.width.rounded()))x\(Int(r.height.rounded()))"
            }
            return line
        }
    }

    /// The shape a renderer gives `store` when it mounts it from nothing, at `size`. Its windows
    /// are never ordered in (that costs a window-server round trip per comparison); with
    /// `sheetsFitted`, each Dialog the store presents has its sheet sized to its content, as
    /// presenting it does, so the frames inside it can be compared.
    static func freshShape(of store: SemanticStore, size: NSSize?, frames: Bool = false, sheetsFitted: Bool = false) throws -> [String] {
        let renderer = LayoutRenderer(menuBar: ServerMenuBar())
        try renderer.mount(store: store)
        defer {
            for handle in renderer.registry.surfaceHandles { handle.window?.close() }
        }
        if let size, let window = renderer.registry.surfaceHandles.first?.window {
            window.setContentSize(size)
            window.setFrameOrigin(.zero)
            window.contentView?.layoutSubtreeIfNeeded()
        }
        if sheetsFitted {
            for handle in renderer.registry.allHandles where handle.nodeType == .dialog {
                guard let node = store.getNode(handle.nodeID), dialogIsPresented(visibility: node.getProperty(.visibility)) else { continue }
                renderer.controlFactory.dialogController(of: handle)?.fitToContent()
            }
        }
        return shape(renderer, frames: frames)
    }

    /// Every mounted Dialog is presented, on its tree's window, exactly when the committed store
    /// presents it (the windows are ordered in).
    static func expectDialogsPresentedAsCommitted(_ h: Harness, _ when: String, sourceLocation: SourceLocation = #_sourceLocation) {
        for handle in h.renderer.registry.allHandles where handle.nodeType == .dialog {
            guard let controller = h.renderer.controlFactory.dialogController(of: handle) else { continue }
            let wanted = h.store.getNode(handle.nodeID).map { dialogIsPresented(visibility: $0.getProperty(.visibility)) } ?? false
            #expect(controller.isPresented == wanted, "\(when): Dialog #\(handle.nodeID.value) presented=\(controller.isPresented), the store says \(wanted)", sourceLocation: sourceLocation)
            if wanted {
                #expect(controller.parentWindow === h.renderer.hostWindow(of: handle), "\(when): Dialog #\(handle.nodeID.value) is on its tree's window", sourceLocation: sourceLocation)
            }
        }
    }

    static func expectSameShape(_ h: Harness, size: NSSize?, frames: Bool = false, _ when: String, sourceLocation: SourceLocation = #_sourceLocation) throws {
        let fresh = try freshShape(of: h.store, size: size, frames: frames, sheetsFitted: h.shown)
        if h.shown {
            expectDialogsPresentedAsCommitted(h, when, sourceLocation: sourceLocation)
        }
        let inPlace = shape(h.renderer, frames: frames)
        #expect(inPlace.count == fresh.count, "\(when): \(inPlace.count) mounted nodes, a fresh mount has \(fresh.count)", sourceLocation: sourceLocation)
        for (mine, theirs) in zip(inPlace, fresh) where mine != theirs {
            Issue.record("\(when): in place \(mine); a fresh mount \(theirs)", sourceLocation: sourceLocation)
        }
    }

    // MARK: - (a) The window, the panes and everything outside the change are kept

    @Test
    func aPanelLayoutChangeKeepsTheWindowThePanesAndTheProcessPane() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        let number = window.windowNumber
        let frame = window.frame
        let splitView = try h.view(Self.split)
        let paneViews = try [Self.panelPane, Self.listPane].map { try h.view($0) }
        let panes = try #require(splitView as? SemanticSplitView).panes
        // The process table: a row selected, scrolled in its own scroller, holding keyboard focus.
        let table = try h.tableView()
        table.selectRowIndexes(IndexSet(integer: 42), byExtendingSelection: false)
        table.scrollRowToVisible(60)
        h.layout()
        #expect(window.makeFirstResponder(table))
        let tableOrigin = table.enclosingScrollView!.contentView.bounds.origin
        #expect(tableOrigin.y > 100, "the table is scrolled: \(tableOrigin)")
        let interactions = h.interactions.count
        var known = h.views

        for (name, operations, rebuilt) in [
            ("hide", Self.hideMemory, [Self.panel(1), Self.panel(2)]),
            ("show", Self.showMemory, [Self.panel(1), Self.panel(2)]),
            ("move", Self.moveCPULater, []),
            ("restore", Self.restoreDefaults, []),
        ] {
            let classifications = try h.commit(operations)
            h.layout()
            #expect(classifications.contains { $0.isStructureAffecting }, "\(name) is a structural commit")
            #expect(h.window === window, "\(name): the same NSWindow")
            #expect(h.window.windowNumber == number, "\(name): the same window number")
            #expect(h.window.frame == frame, "\(name): the same frame")
            #expect(h.renderer.registry.surfaceHandles.count == 1)
            #expect(try h.view(Self.split) === splitView, "\(name): the same split view")
            #expect(try #require(splitView as? SemanticSplitView).panes.elementsEqual(panes, by: ===), "\(name): the same panes")
            for (id, pane) in zip([Self.panelPane, Self.listPane], paneViews) {
                #expect(try h.view(id) === pane, "\(name): pane #\(id.value) is the same scroll view")
            }
            // Only the panels that changed group were mounted again; every other node's view is
            // the view it had, the moved rows and reordered panels included.
            var rebuiltNodes: Set<NodeId> = []
            for panel in rebuilt {
                let index = Int(panel.value - 150)
                rebuiltNodes.formUnion([panel, Self.heading(index), Self.toggle(index), Self.graph(index)])
            }
            for (id, view) in h.views {
                if rebuiltNodes.contains(id) {
                    continue
                }
                #expect(known[id] === view, "\(name): #\(id.value) kept its view")
            }
            for id in rebuiltNodes {
                #expect(known[id] !== h.views[id], "\(name): #\(id.value), in a panel that changed group, was mounted again")
            }
            #expect(h.views.count == known.count)
            known = h.views
            // The process pane: the table's own scroll position, selection and focus.
            #expect(try h.tableView() === table)
            #expect(table.enclosingScrollView!.contentView.bounds.origin == tableOrigin, "\(name): the table's scroll position")
            #expect(table.selectedRowIndexes == IndexSet(integer: 42), "\(name): the selection")
            #expect(window.firstResponder === table, "\(name): keyboard focus stays in the table")
            #expect(h.interactions.count == interactions, "\(name): nothing is sent")
            // In place gives what a mount of the committed tree gives.
            try Self.expectSameShape(h, size: nil, "\(name)")
            // Each step mounts a second window to compare with: let other main-actor work in.
            await Task.yield()
        }
        // The committed order reached the native views.
        let group = try #require(try h.view(Self.groups[0]) as? WrappingRowView)
        #expect(group.arrangedSubviews.elementsEqual([try h.view(Self.panel(0)), try h.view(Self.panel(1))], by: ===))
        #expect(h.rangeRequests == 0)
    }

    @Test
    func everyStructuralOperationIsAppliedInPlace() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        let before = h.views
        let transactions: [(String, [Op], Set<NodeId>)] = [
            ("create", [Self.button(NodeId(400), Self.samplingRow, "Apply interval")], [NodeId(400)]),
            ("create first", [.createNode(id: NodeId(401), nodeType: .text, parentID: Self.panels, childIndex: 0, properties: [(.text, .string("Live"))])], [NodeId(401)]),
            ("reorder", [.reorderChildren(parentID: Self.samplingRow, newOrder: [NodeId(400), NodeId(121), NodeId(120)])], []),
            ("delete", [.deleteNode(id: NodeId(400))], []),
            ("delete a subtree", [.deleteNode(id: Self.panel(3))], []),
            // A node id is never used again (§6.2), so the panel comes back under new ids.
            ("create a subtree", [
                Self.node(NodeId(410), .column, Self.groups[1], [(.grow, .float64(1)), Self.minimum(440, 0)]),
                Self.text(NodeId(411), NodeId(410), "Network"),
                Self.text(NodeId(412), NodeId(410), "Network graph", [Self.minimum(0, 150)]),
            ], [NodeId(410), NodeId(411), NodeId(412)]),
            // Created and moved, created and deleted, deleted and another created, in one commit.
            ("mixed", [
                Self.text(NodeId(402), Self.panels, "moved at once"),
                .moveNode(id: NodeId(402), newParentID: Self.inspector, newChildIndex: 0),
                Self.text(NodeId(403), Self.panels, "never shown"),
                .setProperty(id: NodeId(403), property: .text, value: .string("set, then deleted")),
                .setProperty(id: NodeId(401), property: .text, value: .string("set, then deleted")),
                .deleteNode(id: NodeId(403)),
                .deleteNode(id: NodeId(401)),
                .createNode(id: NodeId(406), nodeType: .button, parentID: Self.layoutControls, childIndex: 0, properties: [(.label, .string("Customize"))]),
            ], [NodeId(406), NodeId(402)]),
            ("a pane added and one moved first", [
                Self.node(NodeId(404), .scroll, Self.split),
                Self.text(NodeId(405), NodeId(404), "Alerts"),
                .moveNode(id: NodeId(404), newParentID: Self.split, newChildIndex: 0),
            ], [NodeId(404), NodeId(405)]),
            ("a pane removed", [.deleteNode(id: NodeId(404))], []),
        ]
        var known = before
        for (name, operations, created) in transactions {
            try h.commit(operations)
            h.layout()
            #expect(h.window === window, "\(name): the same NSWindow")
            for (id, view) in h.views where !created.contains(id) {
                #expect(known[id] === view, "\(name): #\(id.value) kept its view")
            }
            known = h.views
            #expect(Set(h.views.keys) == Self.nodeIDs(h.store), "\(name): exactly the committed nodes are mounted")
            try Self.expectSameShape(h, size: Self.compact, frames: true, "\(name)")
            await Task.yield()
        }
        // The panes that were attached again follow a new window size as freshly mounted ones do.
        h.resize(to: Self.wide)
        await Task.yield()
        try Self.expectSameShape(h, size: Self.wide, frames: true, "resized after the commits")
        #expect(h.interactions.isEmpty && h.rangeRequests == 0)
    }

    /// Whatever a run of structural commits does, the mounted tree is the one a mount of the
    /// committed store gives: 60 random commits (fixed seed) of creates, deletes, moves and
    /// reorders over Rows, Columns, Scrolls, Splits, Grids, Tabs, Dialogs (presented and not; the
    /// store admits one presented per window) and leaves, the choice controls among them; and
    /// over the window's shell (PX-016-G02): menu-bar Menus with submenus, a collection's context
    /// Menu, the Toolbar, and their items, created, deleted, reordered and moved in, out and
    /// between them (the store refuses what no placement admits).
    @Test
    func randomStructuralCommitsMatchAFreshMount() async throws {
        // The seed whose run has every kind of tree asserted at the end in most of its rounds.
        var generator = SplitMix64(seed: 13)
        let h = try Harness([
            Self.node(Self.surface, .surface, nil),
            Self.node(NodeId(2), .column, Self.surface),
            Self.node(NodeId(3), .row, NodeId(2)),
            Self.node(NodeId(4), .scroll, NodeId(2)),
            Self.text(NodeId(5), NodeId(3), "a"),
            // A Tabs of three pages and a presented Dialog, for the commits to work on.
            Self.node(NodeId(6), .tabs, NodeId(2)),
            Self.node(NodeId(7), .column, NodeId(6), [(.label, .string("One"))]),
            Self.node(NodeId(8), .column, NodeId(6), [(.label, .string("Two"))]),
            Self.node(NodeId(9), .row, NodeId(6), [(.label, .string("Three"))]),
            Self.text(NodeId(10), NodeId(8), "b"),
            Self.node(NodeId(11), .dialog, Self.surface),
            Self.text(NodeId(12), NodeId(11), "c"),
            // A menu-bar Menu with a submenu, a table with a context Menu, and a Toolbar.
            Self.node(NodeId(20), .menu, Self.surface, [(.label, .string("View"))]),
            Self.button(NodeId(21), NodeId(20), "Refresh"),
            Self.node(NodeId(22), .menu, NodeId(20), [(.label, .string("Interval"))]),
            Self.node(NodeId(23), .toggle, NodeId(22), [(.label, .string("1 s"))]),
            Self.node(NodeId(24), .separator, NodeId(20)),
            Self.node(NodeId(30), .table, NodeId(2), [(.items, .list([.string("p0"), .string("p1")]))]),
            Self.node(NodeId(31), .menu, NodeId(30), [(.label, .string("Process"))]),
            Self.button(NodeId(32), NodeId(31), "Tag"),
            Self.node(NodeId(40), .toolbar, Self.surface),
            Self.button(NodeId(41), NodeId(40), "Pause"),
            Self.node(NodeId(42), .spacer, NodeId(40)),
        ], size: NSSize(width: 900, height: 700), shown: true)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        let containers: [TypeRef] = [.column, .row, .scroll, .split, .grid, .tabs, .dialog]
        let leaves: [TypeRef] = [.text, .button, .textInput, .toggle, .separator, .progress, .choiceGroup, .select]
        let shellItems: [TypeRef] = [.button, .toggle, .separator, .menu, .spacer, .choiceGroup, .select, .textInput]
        var tabsSeen = 0, dialogsPresented = 0
        // Rounds whose tree held each kind of shell node, and the shell operations applied.
        var submenusSeen = 0, contextMenusSeen = 0, toolbarsSeen = 0
        var shellCreates = 0, shellDeletes = 0, shellMoves = 0, shellReorders = 0
        var nextID: UInt64 = 100
        var applied = 0
        for round in 0..<60 {
            var operations: [Op] = []
            var next = h.store
            // Every third round gives the window back the shell nodes earlier rounds deleted, so
            // the commits keep having a submenu, a context Menu and a Toolbar to work on: each is
            // created in place, by the same commit as the round's random operations.
            if round % 3 == 0 {
                func type(_ id: NodeId) -> TypeRef? { next.getNode(id)?.nodeType }
                func children(_ id: NodeId) -> [NodeId] { next.getNode(id)?.orderedChildren ?? [] }
                func add(_ type: TypeRef, _ parent: NodeId, _ properties: [(PropertyRef, Value)] = []) -> NodeId {
                    nextID += 1
                    let operation = Op.createNode(id: NodeId(nextID), nodeType: type, parentID: parent, properties: properties)
                    var trial = next
                    if (try? operation.apply(to: &trial)) != nil {
                        next = trial
                        operations.append(operation)
                        shellCreates += type == .table ? 0 : 1
                    }
                    return NodeId(nextID)
                }
                let top = children(Self.surface)
                let all = Self.nodeIDs(next).sorted()
                if !top.contains(where: { menu in type(menu) == .menu && children(menu).contains { type($0) == .menu && !children($0).isEmpty } }) {
                    let menu = add(.menu, Self.surface, [(.label, .string("m\(nextID)"))])
                    _ = add(.button, add(.menu, menu, [(.label, .string("s\(nextID)"))]))
                }
                if !all.contains(where: { type($0) == .table && children($0).contains { type($0) == .menu } }) {
                    let table = all.first { type($0) == .table } ?? add(.table, Self.surface)
                    _ = add(.button, add(.menu, table))
                }
                let toolbar = top.first { type($0) == .toolbar } ?? add(.toolbar, Self.surface)
                if children(toolbar).count < 2 {
                    _ = add(.button, toolbar, [(.label, .string("b\(nextID)"))])
                    _ = add(.spacer, toolbar)
                }
            }
            for _ in 0..<Int.random(in: 1...4, using: &generator) {
                let nodes = Self.nodeIDs(next).sorted()
                let parents = nodes.filter { id in
                    next.getNode(id).map { containers.contains($0.nodeType) || $0.nodeType == .surface } ?? false
                }
                // The Menus and the Toolbar, and the nodes that stand in one.
                func isShell(_ id: NodeId) -> Bool {
                    next.getNode(id).map { $0.nodeType == .menu || $0.nodeType == .toolbar } ?? false
                }
                func isInShell(_ id: NodeId) -> Bool {
                    isShell(id) || (next.getNode(id)?.parentID).map(isShell) ?? false
                }
                let shells = nodes.filter(isShell)
                let operation: Op
                // 0: none; 1 create, 2 delete, 3 move, 4 reorder of or in a Menu or the Toolbar.
                var shellOperation = 0
                switch Int.random(in: 0..<16, using: &generator) {
                case 0..<4:
                    let type = (Bool.random(using: &generator) ? containers : leaves).randomElement(using: &generator)!
                    let parent = parents.randomElement(using: &generator)!
                    let count = next.getNode(parent)?.orderedChildren.count ?? 0
                    nextID += 1
                    operation = .createNode(
                        id: NodeId(nextID), nodeType: type, parentID: parent,
                        childIndex: Bool.random(using: &generator) ? nil : Int.random(in: 0...count, using: &generator),
                        properties: type == .text ? [(.text, .string("t\(nextID)"))]
                            : type == .dialog && Bool.random(using: &generator) ? [Self.collapsed] : []
                    )
                case 4..<6:
                    guard let victim = nodes.filter({ $0 != Self.surface }).randomElement(using: &generator) else { continue }
                    operation = .deleteNode(id: victim)
                    shellOperation = isInShell(victim) ? 2 : 0
                case 6..<9:
                    guard let moved = nodes.filter({ $0 != Self.surface }).randomElement(using: &generator) else { continue }
                    let parent = parents.randomElement(using: &generator)!
                    let count = next.getNode(parent)?.orderedChildren.count ?? 0
                    operation = .moveNode(
                        id: moved, newParentID: parent,
                        newChildIndex: Bool.random(using: &generator) ? nil : Int.random(in: 0...count, using: &generator)
                    )
                    shellOperation = isInShell(moved) ? 3 : 0
                case 9:
                    guard let parent = parents.filter({ (next.getNode($0)?.orderedChildren.count ?? 0) > 1 }).randomElement(using: &generator) else { continue }
                    operation = .reorderChildren(parentID: parent, newOrder: next.getNode(parent)!.orderedChildren.shuffled(using: &generator))
                    shellOperation = parent == Self.surface && next.getNode(parent)!.orderedChildren.contains(where: isShell) ? 4 : 0
                // The window's shell (PX-016-G02).
                case 10:
                    // A Menu in the menu bar, in a Menu or on a table; the Toolbar; a table.
                    let tables = nodes.filter { next.getNode($0)?.nodeType == .table }
                    let (type, parent): (TypeRef, NodeId)
                    switch Int.random(in: 0..<4, using: &generator) {
                    case 0: (type, parent) = (.toolbar, Self.surface)
                    case 1: (type, parent) = (.table, parents.randomElement(using: &generator)!)
                    default: (type, parent) = (.menu, ([Self.surface] + shells + tables).randomElement(using: &generator)!)
                    }
                    nextID += 1
                    operation = .createNode(id: NodeId(nextID), nodeType: type, parentID: parent, properties: [(.label, .string("s\(nextID)"))])
                    shellOperation = type == .table ? 0 : 1
                case 11..<13:
                    // An item of a Menu or of the Toolbar, of any kind either admits.
                    guard let parent = shells.randomElement(using: &generator) else { continue }
                    let type = shellItems.randomElement(using: &generator)!
                    let count = next.getNode(parent)?.orderedChildren.count ?? 0
                    nextID += 1
                    operation = .createNode(
                        id: NodeId(nextID), nodeType: type, parentID: parent,
                        childIndex: Bool.random(using: &generator) ? nil : Int.random(in: 0...count, using: &generator),
                        properties: type == .textInput ? [(.role, .enumToken(.inputRoleSearch))]
                            : type == .button || type == .toggle || type == .menu ? [(.label, .string("i\(nextID)"))] : []
                    )
                    shellOperation = 1
                case 13..<15:
                    // A node moved into a Menu or the Toolbar, out of one, or within one.
                    let inside = nodes.filter { $0 != Self.surface && isInShell($0) }
                    let pool = Bool.random(using: &generator) ? inside : nodes.filter { $0 != Self.surface }
                    guard let moved = pool.randomElement(using: &generator),
                          let parent = (Bool.random(using: &generator) ? shells : parents).randomElement(using: &generator) else { continue }
                    let count = next.getNode(parent)?.orderedChildren.count ?? 0
                    operation = .moveNode(
                        id: moved, newParentID: parent,
                        newChildIndex: Bool.random(using: &generator) ? nil : Int.random(in: 0...count, using: &generator)
                    )
                    shellOperation = 3
                default:
                    // The items of a Menu or of the Toolbar, or the window's children, in a new order.
                    guard let parent = (shells + [Self.surface]).filter({ (next.getNode($0)?.orderedChildren.count ?? 0) > 1 }).randomElement(using: &generator) else { continue }
                    operation = .reorderChildren(parentID: parent, newOrder: next.getNode(parent)!.orderedChildren.shuffled(using: &generator))
                    shellOperation = 4
                }
                // The store refuses what the protocol does (a cycle, a ninth pane, an index past the
                // end, a Menu or Toolbar where no placement admits it, a node neither admits as an item).
                var trial = next
                if (try? operation.apply(to: &trial)) != nil {
                    next = trial
                    operations.append(operation)
                    switch shellOperation {
                    case 1: shellCreates += 1
                    case 2: shellDeletes += 1
                    case 3: shellMoves += 1
                    case 4: shellReorders += 1
                    default: break
                    }
                }
            }
            guard !operations.isEmpty else { continue }
            try h.renderer.apply(
                transaction: Transaction(baseRevision: h.store.revision, operations: operations),
                newStore: next
            )
            h.store = next
            applied += 1
            #expect(h.window === window, "round \(round): the same NSWindow")
            #expect(Set(h.views.keys) == Self.nodeIDs(next), "round \(round): exactly the committed nodes are mounted after \(operations)")
            let handles = h.renderer.registry.allHandles
            for handle in handles {
                if handle.nodeType == .tabs, handle.childIDs.count > 1 { tabsSeen += 1 }
                if h.renderer.controlFactory.dialogController(of: handle)?.isPresented == true { dialogsPresented += 1 }
            }
            // A menu-bar Menu with a submenu that has an item; a context Menu on its table; a
            // Toolbar on the window with two items or more.
            if handles.contains(where: { handle in
                handle.shellPlacement == .menu(.submenu) && !(handle.menu?.items.isEmpty ?? true)
                    && h.renderer.menuBar.menus(for: window).contains { $0.submenu?.items.contains { $0 === handle.menuItem } == true }
            }) { submenusSeen += 1 }
            if handles.contains(where: { ($0.modelAdapter as? ContextMenuController)?.isAttached == true }) { contextMenusSeen += 1 }
            if handles.contains(where: { handle in
                h.renderer.controlFactory.toolbarController(of: handle).map { window.toolbar === $0.toolbar && $0.toolbar.items.count > 1 } ?? false
            }) { toolbarsSeen += 1 }
            try Self.expectSameShape(h, size: nil, "round \(round) after \(operations)")
            await Task.yield()
        }
        #expect(applied > 45, "\(applied) commits applied")
        #expect(tabsSeen > 10 && dialogsPresented > 10, "the trees held Tabs with pages (\(tabsSeen) rounds) and a presented Dialog (\(dialogsPresented) rounds)")
        #expect(
            submenusSeen > 10 && contextMenusSeen > 10 && toolbarsSeen > 10,
            "the trees held a menu-bar Menu with a submenu (\(submenusSeen) rounds), a context Menu (\(contextMenusSeen) rounds) and a Toolbar with items (\(toolbarsSeen) rounds)"
        )
        #expect(
            shellCreates > 10 && shellDeletes > 3 && shellMoves > 5 && shellReorders > 5,
            "shell operations applied: \(shellCreates) creates, \(shellDeletes) deletes, \(shellMoves) moves, \(shellReorders) reorders"
        )
        h.layout()
        #expect(h.interactions.isEmpty)
    }

    @Test
    func aSplitAxisChangeRebuildsThatSplitAndNothingAboveIt() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        let rootView = try h.view(Self.root)
        let splitView = try h.view(Self.split)
        try h.commit([.setProperty(id: Self.split, property: .splitAxis, value: .enumToken(.splitAxisSideBySide))])
        h.layout()
        #expect(h.window === window)
        #expect(try h.view(Self.root) === rootView)
        let rebuilt = try #require(try h.view(Self.split) as? SemanticSplitView)
        #expect(rebuilt !== splitView && rebuilt.isVertical)
        try Self.expectSameShape(h, size: Self.compact, frames: true, "side by side")
    }

    @Test
    func aModelCreatedByACommitFillsTheMountedTableInPlace() async throws {
        let h = try Harness([
            Self.node(Self.surface, .surface, nil),
            Self.node(Self.table, .table, Self.surface, [(.columns, .list([.string("Command")])), Self.minimum(0, 200)]),
        ], size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        let table = try h.tableView()
        #expect(table.numberOfRows == 0)
        let classifications = try h.commit([
            .createModel(id: Self.model, modelType: .table, itemCount: 0),
            .modelInsert(id: Self.model, index: 0, items: (0..<5).map { ModelItem(itemID: ItemId(UInt64($0 + 1)), value: .string("row \($0)")) }),
            .setProperty(id: Self.table, property: .modelRef, value: .unsignedInt(Self.model.value)),
        ])
        #expect(classifications.contains { $0.isStructureAffecting })
        let tableAfter = try h.tableView()
        #expect(h.window === window && tableAfter === table)
        #expect(table.numberOfRows == 5)
        let adapter = try #require(h.renderer.registry.handle(for: Self.table)?.modelAdapter as? TableCollectionAdapter)
        #expect(adapter.rows.map(\.cells) == (0..<5).map { ["row \($0)"] })
    }

    /// Whether a container takes its column's width depends on what it holds (PX-070-G04): a
    /// table created or deleted deep in nested columns changes the width of every column above
    /// it, as in a mount.
    @Test
    func aChildCreatedOrDeletedDeepInAColumnResizesTheContainersAboveIt() async throws {
        let h = try Harness([
            Self.node(Self.surface, .surface, nil),
            Self.node(NodeId(2), .column, Self.surface),
            Self.text(NodeId(7), NodeId(2), "A line wider than the short one below it"),
            Self.node(NodeId(3), .column, NodeId(2)),
            Self.node(NodeId(4), .column, NodeId(3)),
            Self.text(NodeId(5), NodeId(4), "short"),
        ], size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let inner = try h.view(NodeId(4))
        let narrow = inner.frame.width
        #expect(narrow < 300, "the column is as wide as its text: \(narrow)")
        // A window whose content has no flexible height takes that content's height at AppKit's
        // next turn, so the size under test is given again after each commit.
        try h.commit([Self.node(Self.table, .table, NodeId(4), [(.columns, .list([.string("Command")])), Self.minimum(0, 120)])])
        h.resize(to: Self.compact)
        #expect(try h.view(NodeId(4)) === inner)
        #expect(inner.frame.width > 600, "the column takes the window's width for its table: \(inner.frame.width)")
        try Self.expectSameShape(h, size: Self.compact, frames: true, "a table created")
        try h.commit([.deleteNode(id: Self.table)])
        h.resize(to: Self.compact)
        #expect(abs(inner.frame.width - narrow) < 1, "back to its text's width: \(inner.frame.width), was \(narrow)")
        try Self.expectSameShape(h, size: Self.compact, frames: true, "the table deleted")
    }

    @Test
    func aWindowIsCreatedOrClosedOnlyByTheCommitThatNamesIt() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        h.renderer.showWindows()
        h.renderer.setSessionWindowStatus("disconnected (stale)")
        h.renderer.setSessionWindowStatus(nil)
        let window = h.window
        try h.commit([
            Self.node(NodeId(500), .surface, nil, [(.label, .string("Customize"))]),
            Self.text(NodeId(501), NodeId(500), "Columns"),
        ])
        let dialog = try #require(h.renderer.registry.handle(for: NodeId(500))?.window)
        #expect(h.window === window && window.isVisible, "the open window is neither closed nor rebuilt")
        #expect(dialog !== window && dialog.isVisible, "the new window is shown")
        #expect(dialog.title == "Customize")
        try h.commit([.deleteNode(id: NodeId(500))])
        #expect(!dialog.isVisible, "the deleted Surface's window is closed")
        #expect(h.window === window && window.isVisible)
        #expect(h.renderer.registry.surfaceHandles.count == 1)
        try Self.expectSameShape(h, size: nil, "after the dialog")
    }

    // MARK: - Keyboard focus and local text

    @Test
    func keyboardFocusFollowsItsNodeThroughAStructuralCommit() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        // A control whose row is moved among its siblings: the same button keeps the focus.
        let earlier = try #require(try h.view(Self.control(1, 1)) as? NSButton)
        window.makeFirstResponder(earlier)
        #expect(window.firstResponder === earlier)
        try h.commit(Self.moveCPULater)
        #expect(try h.view(Self.control(1, 1)) === earlier, "the row was attached again, not rebuilt")
        #expect(window.firstResponder === earlier, "focus stays on the pressed control")

        // A control in a panel that changes group: the panel is rebuilt, focus goes to its node.
        let toggle = try #require(try h.view(Self.toggle(2)) as? NSButton)
        window.makeFirstResponder(toggle)
        try h.commit([.moveNode(id: Self.panel(2), newParentID: Self.groups[0], newChildIndex: 0)])
        let rebuilt = try #require(try h.view(Self.toggle(2)) as? NSButton)
        #expect(rebuilt !== toggle)
        #expect(window.firstResponder === rebuilt, "focus follows the node into its rebuilt view")

        // A commit that deletes the focused node leaves no dangling responder.
        try h.commit([.deleteNode(id: Self.panel(2))])
        #expect(window.firstResponder === window || (window.firstResponder as? NSView)?.window === window)
    }

    @Test
    func anEditorOutsideAStructuralCommitKeepsItsFieldEditorAndItsComposition() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact) { renderer in
            renderer.controlFactory.textEditingSession.debounceNanoseconds = 1_000_000_000
        }
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        let handle = try #require(h.renderer.registry.handle(for: Self.filter))
        let adapter = try #require(handle.textAdapter)
        let field = try #require(handle.view as? NSTextField)
        #expect(window.makeFirstResponder(field))
        let editor = try #require(window.firstResponder as? NSText)
        adapter.compositionOverride = true
        field.stringValue = "ss"
        adapter.notifyTextDidChangeForTests()
        let session = h.renderer.controlFactory.textEditingSession
        #expect(session.isComposing(for: Self.filter))

        try h.commit(Self.hideMemory)
        h.layout()
        #expect(try h.view(Self.filter) === field)
        #expect(window.firstResponder === editor, "the field keeps its field editor")
        #expect(session.isComposing(for: Self.filter), "a commit elsewhere does not end the composition")
        #expect(field.stringValue == "ss")
        #expect(h.interactions.isEmpty, "no TEXT_EDIT is flushed by the commit")

        // Nor does a commit in the editor's own row that leaves the editor in its place.
        try h.commit([Self.button(NodeId(420), Self.filterRow, "Clear filter")])
        h.layout()
        #expect(try h.view(Self.filter) === field)
        #expect(window.firstResponder === editor && session.isComposing(for: Self.filter))
        #expect(field.stringValue == "ss" && h.interactions.isEmpty)
    }

    @Test
    func anEditorMovedAmongItsSiblingsKeepsItsTextFocusAndCaret() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact) { renderer in
            renderer.controlFactory.textEditingSession.debounceNanoseconds = 1_000_000_000
        }
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        let handle = try #require(h.renderer.registry.handle(for: Self.filter))
        let adapter = try #require(handle.textAdapter)
        let field = try #require(handle.view as? NSTextField)
        #expect(window.makeFirstResponder(field))
        field.stringValue = "sshd"
        adapter.notifyTextDidChangeForTests()
        try #require(field.currentEditor()).selectedRange = NSRange(location: 2, length: 0)

        // The editor's row puts the status first: the field is attached again, the same view.
        try h.commit([.reorderChildren(parentID: Self.filterRow, newOrder: [NodeId(261), Self.filter])])
        h.layout()
        #expect(try h.view(Self.filter) === field)
        let row = try #require(try h.view(Self.filterRow) as? WrappingRowView)
        #expect(row.arrangedSubviews.last === field)
        #expect(field.stringValue == "sshd", "the unsent text stays in the field")
        #expect(h.renderer.controlFactory.textEditingSession.localValue(for: Self.filter) == "sshd")
        #expect(field.currentEditor() != nil && window.firstResponder === field.currentEditor(), "the field is being edited again")
        #expect(field.currentEditor()?.selectedRange == NSRange(location: 2, length: 0), "the caret is where it was")
        #expect(h.interactions.isEmpty, "taking the field out of the window flushed no TEXT_EDIT")
    }

    // MARK: - (a) Each pane shows the same content

    @Test
    func eachPaneShowsTheSameContentAcrossAPanelLayoutChange() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let panelScroll = try h.scroll(Self.panelPane)
        let listScroll = try h.scroll(Self.listPane)
        let network = try h.view(Self.heading(3))
        let tableScroll = try h.scroll(Self.table)
        // One panel per line at this width, so hiding a panel takes a line out above Network.
        let firstPanel = try h.view(Self.panel(0)), secondPanel = try h.view(Self.panel(1))
        #expect(firstPanel.frame.minY != secondPanel.frame.minY)
        Self.userScroll(panelScroll, placing: network, at: 12)
        Self.userScroll(listScroll, placing: tableScroll, at: -40)
        h.layout()
        #expect(abs(Self.offset(of: network, in: panelScroll) - 12) < 1)
        let listTop = Self.top(listScroll)
        #expect(listTop > 100, "the process pane is scrolled: \(listTop)")

        var panelTops = [Self.top(panelScroll)]
        for (name, operations) in [
            ("hide", Self.hideMemory), ("show", Self.showMemory),
            ("move", Self.moveCPULater), ("restore", Self.restoreDefaults),
        ] {
            try h.commit(operations)
            h.layout()
            // The Network panel is where the user left it; the document moved under it.
            #expect(abs(Self.offset(of: network, in: panelScroll) - 12) < 1,
                    "\(name): the Network heading is \(Self.offset(of: network, in: panelScroll)) pt below the pane's top, was 12")
            #expect(try h.view(Self.heading(3)) === network)
            #expect(abs(Self.top(listScroll) - listTop) < 0.5, "\(name): the process pane did not move")
            #expect(abs(Self.offset(of: tableScroll, in: listScroll) + 40) < 1, "\(name): the table is where it was")
            panelTops.append(Self.top(panelScroll))
            await Task.yield()
        }
        // Hiding took a panel's height out above what is shown, and showing put it back.
        #expect(panelTops[1] < panelTops[0] - 100, "the hide shortened the content above: \(panelTops)")
        #expect(abs(panelTops[2] - panelTops[0]) < 1 && abs(panelTops[4] - panelTops[0]) < 1, "\(panelTops)")
        #expect(h.interactions.isEmpty && h.rangeRequests == 0)
    }

    @Test
    func aPaneAtItsTopStaysAtItsTopAndAShorterDocumentIsClamped() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let panelScroll = try h.scroll(Self.panelPane)
        // At the top: a change below shows from the top still.
        try h.commit(Self.hideMemory)
        h.layout()
        #expect(abs(Self.top(panelScroll)) < 0.5)
        try h.commit(Self.showMemory)
        h.layout()
        #expect(abs(Self.top(panelScroll)) < 0.5)

        // At the end, showing only the tail: the tail is deleted, so nothing that was in view is
        // left. The offset is kept as far as the shorter document allows: its new end is shown.
        Self.userScroll(panelScroll, toTop: Self.maximumTop(panelScroll))
        h.layout()
        let before = Self.top(panelScroll)
        let tail = try h.view(Self.panelTail)
        #expect(Self.offset(of: tail, in: panelScroll) < 0, "only the tail is in view")
        try h.commit([.deleteNode(id: Self.panelTail)])
        h.layout()
        #expect(Self.maximumTop(panelScroll) < before - 200, "the document is shorter")
        #expect(abs(Self.top(panelScroll) - Self.maximumTop(panelScroll)) < 1,
                "clamped to the document's end: \(Self.top(panelScroll)) of \(Self.maximumTop(panelScroll))")
        // The last panel's graph ends at the pane's lower edge.
        let graph = try h.view(Self.graph(3))
        let visible = panelScroll.contentView.convert(panelScroll.contentView.bounds, to: nil)
        #expect(visible.intersects(graph.convert(graph.bounds, to: nil)))
    }

    @Test
    func aScrollMadeAfterACommitAndBeforeItsLayoutIsKept() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let panelScroll = try h.scroll(Self.panelPane)
        let network = try h.view(Self.heading(3))
        Self.userScroll(panelScroll, placing: network, at: 12)
        h.layout()
        // The commit notes what the pane shows (a panel's graph collapses above it); then a
        // reveal, or the user, scrolls before the window is laid out. That scroll is the newer
        // intent: the pane shows what it scrolled to, where it scrolled it.
        let classifications = try h.commit([.setProperty(id: Self.graph(0), property: .visibility, value: .enumToken(.visibilityCollapsed))])
        #expect(!classifications.contains { $0.isStructureAffecting })
        let tail = try h.view(Self.panelTail)
        Self.userScroll(panelScroll, placing: tail, at: 30)
        h.layout()
        #expect(abs(Self.offset(of: tail, in: panelScroll) - 30) < 1,
                "the tail is \(Self.offset(of: tail, in: panelScroll)) pt below the pane's top, was scrolled to 30")
        #expect(try h.view(Self.graph(0)).isHidden)

        // A commit that changes no layout never scrolls.
        let top = Self.top(panelScroll)
        try h.commit([.setProperty(id: Self.control(0, 0), property: .accessibleDescription, value: .string("Hides the panel"))])
        h.layout()
        #expect(abs(Self.top(panelScroll) - top) < 0.5)
    }

    // MARK: - A visibility change of a large subtree

    static let band = NodeId(42)
    static let bandToggle = NodeId(43)
    static let footer = NodeId(44)

    /// One Scroll: a toolbar row, a band of three tall graphs, the table, a tall footer.
    static func graphsAboveTheTable() -> [Op] {
        var ops: [Op] = [
            node(surface, .surface, nil),
            node(NodeId(40), .scroll, surface),
            node(NodeId(41), .column, NodeId(40), [fill, spacing]),
            node(NodeId(45), .row, NodeId(41), [spacing]),
            button(bandToggle, NodeId(45), "Graphs"),
            node(band, .column, NodeId(41), [fill, spacing, (.label, .string("Graphs"))]),
        ]
        for index in 0..<3 {
            ops += [
                text(heading(index), band, "Graph \(index)"),
                text(graph(index), band, "graph \(index)", [minimum(0, 160)]),
            ]
        }
        ops += tableOps(parent: NodeId(41))
        ops.append(text(footer, NodeId(41), "Inspector", [minimum(0, 700)]))
        return ops
    }

    @Test
    func collapsingAndExpandingALargeBandKeepsTheWindowTheTableAndFocus() async throws {
        let h = try Harness(Self.graphsAboveTheTable(), size: NSSize(width: 900, height: 700))
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        let number = window.windowNumber
        let scroll = try h.scroll(NodeId(40))
        let table = try h.tableView()
        let tableScroll = try h.scroll(Self.table)
        table.selectRowIndexes(IndexSet(integer: 17), byExtendingSelection: false)
        table.scrollRowToVisible(40)
        h.layout()
        #expect(window.makeFirstResponder(table))
        let tableOrigin = tableScroll.contentView.bounds.origin
        #expect(tableOrigin.y > 100)
        let interactions = h.interactions.count
        let before = h.views
        let bandHeight = try h.view(Self.band).frame.height
        #expect(bandHeight > 480, "the band is a large subtree: \(bandHeight) pt")

        func expectKept(_ when: String, sourceLocation: SourceLocation = #_sourceLocation) throws {
            #expect(h.window === window && window.windowNumber == number, "\(when): the same window", sourceLocation: sourceLocation)
            for (id, view) in h.views {
                #expect(before[id] === view, "\(when): #\(id.value) kept its view", sourceLocation: sourceLocation)
            }
            #expect(tableScroll.contentView.bounds.origin == tableOrigin, "\(when): the table's scroll position", sourceLocation: sourceLocation)
            #expect(table.selectedRowIndexes == IndexSet(integer: 17), "\(when): the selection", sourceLocation: sourceLocation)
            #expect(window.firstResponder === table, "\(when): keyboard focus", sourceLocation: sourceLocation)
            #expect(h.interactions.count == interactions, "\(when): nothing is sent", sourceLocation: sourceLocation)
        }
        func setBand(_ visibility: EnumToken) throws {
            let classifications = try h.commit([.setProperty(id: Self.band, property: .visibility, value: .enumToken(visibility))])
            #expect(!classifications.contains { $0.isStructureAffecting })
            h.layout()
        }

        // At the top: the band goes, the table moves up into view; the band comes back on top.
        try setBand(.visibilityCollapsed)
        try expectKept("collapsed at the top")
        #expect(abs(Self.top(scroll)) < 0.5)
        #expect(Self.rowsInView(table).count >= 3, "the table's rows are in view")
        try setBand(.visibilityVisible)
        try expectKept("expanded at the top")
        #expect(abs(Self.top(scroll)) < 0.5, "at the top, the expanded band shows")
        let firstHeading = try h.view(Self.heading(0))
        #expect(abs(Self.offset(of: firstHeading, in: scroll)) < 60, "the first graph's heading is under the toolbar row")

        // Scrolled a little, with the graphs filling most of the pane and the table's first rows
        // at its lower edge: the largest thing in view is a graph, which the collapse hides, so
        // the table is what is kept; it cannot stay that low, and comes up to the document's top.
        Self.userScroll(scroll, toTop: 60)
        h.layout()
        #expect(Self.offset(of: tableScroll, in: scroll) > 450)
        try setBand(.visibilityCollapsed)
        try expectKept("collapsed while the graphs filled the pane")
        #expect(abs(Self.top(scroll)) < 0.5, "the table comes into view from its top: \(Self.top(scroll))")
        try setBand(.visibilityVisible)

        // Scrolled so the table is near the top of the pane: the band above collapses and comes
        // back without moving the table.
        Self.userScroll(scroll, placing: tableScroll, at: 24)
        h.layout()
        #expect(abs(Self.offset(of: tableScroll, in: scroll) - 24) < 1)
        let scrolled = Self.top(scroll)
        try setBand(.visibilityCollapsed)
        try expectKept("collapsed while scrolled")
        #expect(abs(Self.offset(of: tableScroll, in: scroll) - 24) < 1,
                "collapsed: the table is \(Self.offset(of: tableScroll, in: scroll)) pt below the pane's top, was 24")
        #expect(Self.top(scroll) < scrolled - 400, "the document above the table is shorter")
        try setBand(.visibilityVisible)
        try expectKept("expanded while scrolled")
        #expect(abs(Self.offset(of: tableScroll, in: scroll) - 24) < 1,
                "expanded: the table is \(Self.offset(of: tableScroll, in: scroll)) pt below the pane's top, was 24")
        #expect(abs(Self.top(scroll) - scrolled) < 1)
    }

    @Test
    func collapsingAPaneKeepsTheOtherPanesTableAndItsContent() async throws {
        let h = try Harness(Self.dashboard(), size: Self.compact)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let window = h.window
        let listScroll = try h.scroll(Self.listPane)
        let tableScroll = try h.scroll(Self.table)
        let table = try h.tableView()
        table.selectRowIndexes(IndexSet(integer: 9), byExtendingSelection: false)
        #expect(window.makeFirstResponder(table))
        Self.userScroll(listScroll, placing: tableScroll, at: 10)
        h.layout()
        let before = h.views
        for visibility in [EnumToken.visibilityCollapsed, .visibilityVisible] {
            try h.commit([.setProperty(id: Self.panelPane, property: .visibility, value: .enumToken(visibility))])
            h.layout()
            #expect(h.window === window)
            for (id, view) in h.views {
                #expect(before[id] === view)
            }
            // The process pane grew or shrank; nothing in its document moved, so its offset is kept.
            #expect(abs(Self.offset(of: tableScroll, in: listScroll) - 10) < 1, "\(visibility)")
            #expect(table.selectedRowIndexes == IndexSet(integer: 9) && window.firstResponder === table)
        }
    }

    // MARK: - (b) A resize keeps the table's rows in view

    @Test(arguments: [false, true])
    func resizingFromWideToCompactLeavesTableRowsInView(scrolledToTheTable: Bool) async throws {
        let h = try Harness(Self.dashboard(chooserButtons: 60), size: Self.wide)
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        #expect(h.window.contentView?.bounds.size == Self.wide, "the window has the size asked for")
        let window = h.window
        let listScroll = try h.scroll(Self.listPane)
        let tableScroll = try h.scroll(Self.table)
        let table = try h.tableView()
        if scrolledToTheTable {
            Self.userScroll(listScroll, placing: tableScroll, at: 6)
            h.layout()
        }
        let rowsBefore = Self.rowsInView(table)
        #expect(rowsBefore.count >= 3, "wide: the user is looking at the table's rows: \(rowsBefore)")
        let offsetBefore = Self.offset(of: tableScroll, in: listScroll)
        // At the compact width the sixty controls above the table wrap onto more lines than the
        // pane is tall, so the offset the pane had shows none of the table.
        await Task.yield()
        h.resize(to: Self.compact)
        await Task.yield()
        #expect(h.window === window && h.window.contentView?.bounds.size == Self.compact)
        let chooser = try h.view(Self.chooserRow)
        #expect(chooser.frame.height > listScroll.contentView.bounds.height, "the controls alone fill the pane")
        let rows = Self.rowsInView(table)
        #expect(rows.count >= 1, "compact: at least one table row is in view (was \(rowsBefore.count)); the table is \(Self.offset(of: tableScroll, in: listScroll)) pt below the pane's top, was \(offsetBefore)")
        #expect(rows.count >= 3, "compact: the rows fill at least half the pane: \(rows)")
        #expect(Self.top(listScroll) <= Self.maximumTop(listScroll) + 0.5)
        // And back: the table is still what the pane shows.
        await Task.yield()
        h.resize(to: Self.wide)
        #expect(Self.rowsInView(table).count >= 3)
        #expect(h.interactions.isEmpty && h.rangeRequests == 0)
    }

    @Test
    func aResizeThatMovesNothingInAPaneChangesNoOffset() async throws {
        let h = try Harness(Self.graphsAboveTheTable(), size: NSSize(width: 900, height: 700))
        defer { h.tearDown() }
        // The mount and its first layout hold the main actor: let waiting work in.
        await Task.yield()
        let scroll = try h.scroll(NodeId(40))
        Self.userScroll(scroll, toTop: 180)
        h.layout()
        // Shorter and taller windows at one width: nothing in the document wraps differently.
        for height in [420.0, 300.0, 700.0] {
            h.resize(to: NSSize(width: 900, height: height))
            #expect(abs(Self.top(scroll) - 180) < 0.5, "height \(height): \(Self.top(scroll))")
        }
    }
}

// MARK: - Review of #169: cards, width bounds and `shrink`

extension LayoutChangeContinuityTests {
    /// Halfway down a tall card, content that comes in above what the user reads, in the same
    /// card, does not move it: the card's background is no anchor.
    @Test
    func contentAddedAboveInsideATallCardKeepsTheReadingPosition() async throws {
        let (scrollID, card) = (NodeId(40), NodeId(41))
        func line(_ index: Int) -> NodeId { NodeId(100 + UInt64(index)) }
        let h = try Harness([
            Self.node(Self.surface, .surface, nil),
            Self.node(scrollID, .scroll, Self.surface),
            Self.node(card, .column, scrollID, [Self.fill, (.label, .string("Log")), (.role, .enumToken(.importanceEmphasized))]),
        ] + (0..<60).map { Self.text(line($0), card, "Line \($0)", [Self.minimum(0, 40)]) }, size: NSSize(width: 500, height: 400))
        defer { h.tearDown() }
        await Task.yield()
        let scroll = try h.scroll(scrollID)
        #expect(try h.view(card).subviews.contains { $0 is CardBackgroundView })
        let read = try h.view(line(30))
        Self.userScroll(scroll, placing: read, at: 20)
        h.layout()
        try h.commit([.setProperty(id: line(3), property: .minimumSize, value: .size(Size(width: 0, height: 240)))])
        h.layout()
        #expect(abs(Self.offset(of: read, in: scroll) - 20) < 1, "a line above grew: \(Self.offset(of: read, in: scroll))")
        try h.commit([.createNode(id: NodeId(200), nodeType: .text, parentID: card, childIndex: 0, properties: [
            (.text, .string("New")), Self.minimum(0, 90),
        ])])
        h.layout()
        #expect(abs(Self.offset(of: read, in: scroll) - 20) < 1, "a line was inserted: \(Self.offset(of: read, in: scroll))")
    }

    /// A Scroll whose width bounds fix its width takes no spare width; when either bound
    /// changes in place it does, or stops, as a fresh mount of the same tree lays it out.
    @Test
    func aChangedWidthBoundIsLaidOutAsAFreshMountIs() async throws {
        let (column, inner) = (NodeId(40), NodeId(41))
        func bound(_ width: Double) -> Value { .size(Size(width: width, height: 0)) }
        let h = try Harness([
            Self.node(Self.surface, .surface, nil),
            Self.node(column, .column, Self.surface),
            Self.node(inner, .scroll, column, [(.minimumSize, bound(220)), (.maximumSize, .size(Size(width: 220, height: 10_000)))]),
            Self.text(NodeId(42), inner, "content"),
            Self.text(NodeId(43), column, "A line that makes the Column wider than the Scroll it holds, by a good deal"),
        ], size: NSSize(width: 700, height: 400))
        defer { h.tearDown() }
        await Task.yield()
        #expect(abs(try h.view(inner).frame.width - 220) < 0.5)
        for (operations, what) in [
            ([.clearProperty(id: inner, property: .maximumSize)], "no maximum"),
            ([.setProperty(id: inner, property: .maximumSize, value: .size(Size(width: 220, height: 10_000)))], "fixed again"),
            ([.clearProperty(id: inner, property: .minimumSize)], "no minimum"),
        ] as [([Op], String)] {
            try h.commit(operations)
            h.layout()
            let fresh = LayoutRenderer()
            try fresh.mount(store: h.store)
            let window = try #require(fresh.registry.handle(for: Self.surface)?.window)
            defer { window.close() }
            window.setContentSize(NSSize(width: 700, height: 400))
            window.contentView?.layoutSubtreeIfNeeded()
            let expected = try #require(fresh.registry.view(for: inner)).frame.width
            let width = try h.view(inner).frame.width
            #expect(abs(width - expected) < 0.5, "\(what): \(width), a fresh mount \(expected)")
            if what == "no maximum" { #expect(expected > 300, "it takes the Column's width") }
        }
    }

    /// Clearing `shrink` gives every view the compression resistance it is mounted with: a
    /// wrapping Row's lines and a graph are below the priority that holds a window's size.
    @Test
    func aClearedShrinkIsAMountWithoutOne() throws {
        let harness = try PlainGraphRenderingTests.harness(PlainGraphRenderingTests.cpu)
        let row = NodeId(901), button = NodeId(902), graph = PlainGraphRenderingTests.graphID
        _ = try harness.commit([
            .createNode(id: row, nodeType: .row, parentID: PlainGraphRenderingTests.group),
            .createNode(id: button, nodeType: .button, parentID: row, properties: [(.label, .string("Go"))]),
        ])
        func priorities(_ id: NodeId) throws -> [Float] {
            let view = try #require(harness.renderer.registry.view(for: id))
            return [.horizontal, .vertical].map { view.contentCompressionResistancePriority(for: $0).rawValue }
        }
        for id in [row, graph, button] {
            let mounted = try priorities(id)
            for weights in [[1.0], [0.0], [1.0, 0.0, 2.0]] {
                for weight in weights {
                    _ = try harness.commit([.setProperty(id: id, property: .shrink, value: .float64(weight))])
                    #expect(try priorities(id) == (weight > 0 ? [250, 250] : [750, 750]))
                }
                _ = try harness.commit([.clearProperty(id: id, property: .shrink)])
                #expect(try priorities(id) == mounted, "#\(id.value)")
            }
        }
        #expect(try priorities(row) == [300, 490])
    }
}

/// A small seeded generator, so the random commits are the same on every run.
private struct SplitMix64: RandomNumberGenerator {
    var state: UInt64
    init(seed: UInt64) { state = seed }
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
