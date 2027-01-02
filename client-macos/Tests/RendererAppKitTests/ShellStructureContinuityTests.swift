//
// ShellStructureContinuityTests.swift
// RendererAppKitTests
//
// PX-073-G11 on PX-016-G02's Menu and Toolbar (§7.2, §22.4, §22.5, §23): a structural commit is
// applied in place to a window's shell too.
//
// - Menu: a menu-bar Menu, a submenu, a collection's context Menu and the items of each are
//   created, deleted, moved and reordered as the same `NSMenu`s and `NSMenuItem`s; no Menu has a
//   place among its siblings' views, so none of this moves a content view.
// - Toolbar: the Toolbar is created and deleted on the same window; its items are created,
//   deleted, moved and reordered as the same `NSToolbarItem`s, and the text typed in its search
//   field, the caret and the keyboard focus stay.
// - A node moved between content and a Menu or the Toolbar is mounted again as what its new
//   place makes it.
// - A stale session disables what a commit mounts; `visibility` still works across the commits.
//
// The window, its content views, its first responder, the text being typed and its table's
// selection and scroll position are untouched by every one of these, and every result is compared
// with a mount of the committed store.
//

import AppKit
import SemanticModel
import Testing
import Text
@testable import RendererAppKit
@testable import Collections

// One test at a time, and none before the main actor is quiet (`whenTheMainActorIsQuiet`): each
// step mounts the committed store again to compare with, on the main actor, and in the first
// minute of a whole-package run the session suites' 60-second tests wait for that same actor.
@Suite(.serialized, .timeLimit(.minutes(5)))
@MainActor
struct ShellStructureContinuityTests {
    typealias L = LayoutChangeContinuityTests
    typealias C = ContainerStructureContinuityTests
    typealias Op = SemanticModel.Operation

    static let surface = L.surface
    static let root = NodeId(2)
    static let filter = NodeId(4)
    static let table = NodeId(20)
    static let list = NodeId(21)
    static let aside = NodeId(30)
    static let prepare = NodeId(301)
    static let follow = NodeId(302)
    static let find = NodeId(303)
    static let toolbar = NodeId(10)
    static let pause = NodeId(11)
    static let graphs = NodeId(12)
    static let mode = NodeId(13)
    static let space = NodeId(14)
    static let savedView = NodeId(15)
    static let search = NodeId(16)
    static let refresh = NodeId(17)
    static let viewMenu = NodeId(40)
    static let refreshNow = NodeId(41)
    static let asTree = NodeId(42)
    static let viewSeparator = NodeId(43)
    static let interval = NodeId(44)
    static let oneSecond = NodeId(441)
    static let twoSeconds = NodeId(442)
    static let otherInterval = NodeId(443)
    static let processMenu = NodeId(50)
    static let tag = NodeId(51)
    static let terminate = NodeId(52)
    static let contextMenu = NodeId(60)
    static let contextTag = NodeId(61)
    static let contextSeparator = NodeId(62)
    static let contextTerminate = NodeId(63)
    /// Short enough for the CI runner's 768 pt screen: AppKit shrinks a taller window as it is shown,
    /// and the fresh mount it is compared with is never shown.
    static let size = NSSize(width: 820, height: 600)
    static let stale = "disconnected — showing data from revision 4 (stale)"

    /// Returns once nothing else is waiting for the main actor (three yields in a row come
    /// straight back), or after 75 seconds. Run alone, the suite starts at once.
    static func whenTheMainActorIsQuiet() async {
        let clock = ContinuousClock()
        let deadline = clock.now.advanced(by: .seconds(75))
        var quiet = 0
        while quiet < 3, clock.now < deadline {
            let asked = clock.now
            await Task.yield()
            if clock.now - asked < .milliseconds(2) {
                quiet += 1
            } else {
                quiet = 0
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    static func label(_ text: String) -> (PropertyRef, Value) { (.label, .string(text)) }
    static func shortcut(_ text: String) -> (PropertyRef, Value) { (.shortcut, .string(text)) }
    static let searchRole: (PropertyRef, Value) = (.role, .enumToken(.inputRoleSearch))

    static func create(_ id: NodeId, _ type: TypeRef, _ parent: NodeId, at index: Int? = nil, _ properties: [(PropertyRef, Value)] = []) -> Op {
        .createNode(id: id, nodeType: type, parentID: parent, childIndex: index, properties: properties)
    }

    /// The window's content: a filter field, a table of 60 rows, a list, and an inspector Column
    /// with a Button, a Toggle and a search-role field.
    static func content() -> [Op] {
        [
            L.node(surface, .surface, nil, [label("Process Explorer")]),
            L.node(root, .column, surface, [L.fill, L.spacing, (.grow, .float64(1))]),
            L.text(NodeId(3), root, "Process Explorer"),
            L.node(filter, .textInput, root, [label("Filter")]),
            C.table(table, root, rows: 60, "process"),
            L.node(list, .list, root, [
                (.items, .list((0..<12).map { .string("host \($0)") })),
                (.selectionMode, .enumToken(.selectionModeSingle)),
                (.minimumSize, .size(Size(width: 200, height: 80))),
                (.maximumSize, .size(Size(width: 2000, height: 80))),
            ]),
            L.node(aside, .column, root, [label("Inspector")]),
            L.text(NodeId(300), aside, "Selected process"),
            L.node(prepare, .button, aside, [label("Prepare action"), shortcut("primary+alt+a")]),
            L.node(follow, .toggle, aside, [label("Follow"), (.value, .bool(true))]),
            L.node(find, .textInput, aside, [label("Find"), searchRole]),
            // Takes the spare height, so the window keeps the size it is given.
            L.node(NodeId(31), .spacer, root, [(.grow, .float64(1))]),
        ]
    }

    /// The Toolbar with an item of every admitted kind. `offset` gives another Toolbar with other
    /// node ids: a deleted node's id is never used again (§6.2).
    static func toolbarOps(at index: Int? = nil, offset: UInt64 = 0) -> [Op] {
        func id(_ node: NodeId) -> NodeId { NodeId(node.value + offset) }
        return [
            create(id(toolbar), .toolbar, surface, at: index),
            L.node(id(pause), .button, id(toolbar), [label("Pause"), (.icon, .enumToken(StandardIcon.pause.enumToken)), shortcut("primary+alt+p")]),
            L.node(id(graphs), .toggle, id(toolbar), [label("Graphs"), (.value, .bool(true))]),
            L.node(id(mode), .choiceGroup, id(toolbar), [
                label("Mode"), (.items, C.choices([(1, "Live"), (2, "History")])), (.value, .itemID(ItemId(1))),
            ]),
            L.node(id(space), .spacer, id(toolbar)),
            L.node(id(savedView), .select, id(toolbar), [
                label("Saved view"), (.items, C.choices([(10, "Default"), (11, "Busy")])), (.value, .itemID(ItemId(10))),
            ]),
            L.node(id(search), .textInput, id(toolbar), [label("Search"), searchRole, shortcut("primary+alt+f")]),
            L.node(id(refresh), .button, id(toolbar), [label("Refresh"), (.enabled, .bool(false))]),
        ]
    }

    /// Two menu-bar Menus, the first with a check item, a separator and a submenu.
    static func menuOps() -> [Op] {
        [
            L.node(viewMenu, .menu, surface, [label("View")]),
            L.node(refreshNow, .button, viewMenu, [label("Refresh Now"), shortcut("primary+r")]),
            L.node(asTree, .toggle, viewMenu, [label("As Process Tree"), (.value, .bool(true))]),
            L.node(viewSeparator, .separator, viewMenu),
            L.node(interval, .menu, viewMenu, [label("Update Interval")]),
            L.node(oneSecond, .toggle, interval, [label("1 s"), (.value, .bool(true))]),
            L.node(twoSeconds, .toggle, interval, [label("2 s")]),
            L.node(otherInterval, .button, interval, [label("Other…")]),
            L.node(processMenu, .menu, surface, [label("Process")]),
            L.node(tag, .button, processMenu, [label("Tag Selected"), shortcut("primary+shift+g")]),
            L.node(terminate, .button, processMenu, [label("Terminate…"), (.enabled, .bool(false))]),
        ]
    }

    /// The table's context Menu.
    static func contextOps() -> [Op] {
        [
            L.node(contextMenu, .menu, table, [label("Process")]),
            L.node(contextTag, .button, contextMenu, [label("Tag"), shortcut("primary+shift+t")]),
            L.node(contextSeparator, .separator, contextMenu),
            L.node(contextTerminate, .button, contextMenu, [label("Terminate…")]),
        ]
    }

    static func tree() -> [Op] { content() + toolbarOps() + menuOps() + contextOps() }

    /// A mounted tree whose window is key as far as its own menu bar can tell, with a main menu
    /// shaped like the client's.
    @MainActor
    struct Fixture {
        let h: L.Harness
        let mainMenu: NSMenu
        let menuBar: ServerMenuBar
        /// The window's content size.
        let size: NSSize

        init(_ operations: [Op], size: NSSize = ShellStructureContinuityTests.size) throws {
            let main = MenuToolbarRenderingTests.makeMainMenu()
            let bar = ServerMenuBar()
            bar.mainMenu = { main }
            bar.keyWindow = { nil }
            mainMenu = main
            menuBar = bar
            self.size = size
            h = try L.Harness(operations, size: size, shown: true, menuBar: bar) { renderer in
                renderer.controlFactory.textEditingSession.debounceNanoseconds = 60_000_000_000
                // A test host never activates, so no window is key (as ShortcutRoutingTests does).
                renderer.shortcutRouter.isWindowKey = { _ in true }
            }
            let renderer = h.renderer
            bar.keyWindow = { [weak renderer] in renderer?.registry.handle(for: ShellStructureContinuityTests.surface)?.window }
            bar.reconcile()
        }

        func handle(_ id: NodeId, sourceLocation: SourceLocation = #_sourceLocation) throws -> RenderHandle {
            try #require(h.renderer.registry.handle(for: id), "#\(id.value) is mounted", sourceLocation: sourceLocation)
        }

        func menuItem(_ id: NodeId, sourceLocation: SourceLocation = #_sourceLocation) throws -> NSMenuItem {
            try #require(try handle(id, sourceLocation: sourceLocation).menuItem, sourceLocation: sourceLocation)
        }

        /// The titles of a Menu's native items, in order (`-` for a separator).
        func titles(_ id: NodeId) throws -> [String] {
            try #require(try handle(id).menu).items.map { $0.isSeparatorItem ? "-" : $0.title }
        }

        /// The server menus in the main menu: what stands between Edit and Window.
        var serverTitles: [String] {
            let titles = mainMenu.items.map(\.title)
            #expect(titles.prefix(3) == ["SRUI", "File", "Edit"] && titles.last == "Window", "the client's own menus: \(titles)")
            return Array(titles.dropFirst(3).dropLast())
        }

        var toolbarController: ToolbarController {
            get throws { try #require(h.renderer.controlFactory.toolbarController(of: try handle(ShellStructureContinuityTests.toolbar))) }
        }

        /// The node ids of the items `NSToolbar` holds, in order (`nil` for a flexible space).
        func nativeToolbarItems() throws -> [UInt64?] {
            try toolbarController.toolbar.items.map { item in
                // "srui.toolbar.item.NodeId(16)": the digits are the node's id.
                item.itemIdentifier == .flexibleSpace ? nil : UInt64(item.itemIdentifier.rawValue.filter(\.isNumber))
            }
        }

        /// The native menu item of every Menu and menu item node, by node.
        var menuItems: [NodeId: NSMenuItem] {
            Dictionary(uniqueKeysWithValues: h.renderer.registry.allHandles.compactMap { handle in
                handle.menuItem.map { (handle.nodeID, $0) }
            })
        }

        /// The native toolbar item of every toolbar item node that has one, by node.
        var toolbarItems: [NodeId: NSToolbarItem] {
            Dictionary(uniqueKeysWithValues: h.renderer.registry.allHandles.compactMap { handle in
                handle.toolbarItem.map { (handle.nodeID, $0) }
            })
        }

        /// What choosing a menu item sends: its action to its target, while enabled and visible.
        func choose(_ item: NSMenuItem) {
            guard item.isEnabled, !item.isHidden, let action = item.action else { return }
            NSApp.sendAction(action, to: item.target, from: item)
        }
    }

    /// The window's own local state: a composition in its filter field, which holds the keyboard
    /// focus, and its table's selection and scroll position.
    @MainActor
    struct WindowState {
        let h: L.Harness
        let window: NSWindow
        let number: Int
        let field: NSTextField
        let editor: NSText
        let tableView: NSTableView
        let origin: NSPoint
        let contentOrder: [NSView]

        init(_ h: L.Harness) throws {
            self.h = h
            window = h.window
            number = window.windowNumber
            let handle = try #require(h.renderer.registry.handle(for: ShellStructureContinuityTests.filter))
            field = try #require(handle.view as? NSTextField)
            let adapter = try #require(handle.textAdapter)
            #expect(window.makeFirstResponder(field))
            editor = try #require(window.firstResponder as? NSText)
            adapter.compositionOverride = true
            field.stringValue = "ss"
            adapter.notifyTextDidChangeForTests()
            #expect(h.renderer.controlFactory.textEditingSession.isComposing(for: ShellStructureContinuityTests.filter))
            tableView = try h.tableView(ShellStructureContinuityTests.table)
            let scroll = try #require(tableView.enclosingScrollView)
            tableView.selectRowIndexes(IndexSet(integer: 45), byExtendingSelection: false)
            tableView.scrollRowToVisible(45)
            scroll.reflectScrolledClipView(scroll.contentView)
            origin = scroll.contentView.bounds.origin
            #expect(origin.y > 100, "the table is scrolled: \(origin)")
            contentOrder = try Self.order(h)
        }

        /// The Surface's and the root Column's views, in native order.
        static func order(_ h: L.Harness) throws -> [NSView] {
            let surface = try #require(try h.view(ShellStructureContinuityTests.surface) as? NSStackView)
            let root = try #require(try h.view(ShellStructureContinuityTests.root) as? NSStackView)
            return surface.arrangedSubviews + root.arrangedSubviews
        }

        /// Nothing of the window changed: the same window, the same content views in the same
        /// places, the composition still running in the field that holds the focus, and the
        /// table's selection and scroll position. A content view that is taken out of its window
        /// and attached again loses the composition, so this fails for it.
        func expectUntouched(_ when: String, sourceLocation: SourceLocation = #_sourceLocation) throws {
            #expect(h.window === window && window.windowNumber == number && window.isVisible, "\(when): the same window", sourceLocation: sourceLocation)
            #expect(try Self.order(h).elementsEqual(contentOrder, by: ===), "\(when): the content views are where they were", sourceLocation: sourceLocation)
            #expect(window.firstResponder === editor, "\(when): the window's first responder", sourceLocation: sourceLocation)
            #expect(
                h.renderer.controlFactory.textEditingSession.isComposing(for: ShellStructureContinuityTests.filter) && field.stringValue == "ss",
                "\(when): the text being typed", sourceLocation: sourceLocation
            )
            #expect(tableView.selectedRowIndexes == IndexSet(integer: 45), "\(when): the table's selection", sourceLocation: sourceLocation)
            #expect(tableView.enclosingScrollView?.contentView.bounds.origin == origin, "\(when): the table's scroll position", sourceLocation: sourceLocation)
            #expect(h.interactions.isEmpty, "\(when): nothing is sent", sourceLocation: sourceLocation)
        }
    }

    /// Commits `operations` and checks what holds for every structural commit of this suite: it
    /// is structural, exactly the committed nodes are mounted, every node outside `rebuilt` kept
    /// its view, its `NSMenuItem` and its `NSToolbarItem`, and the mounted tree is the one a mount
    /// of the committed store gives.
    static func step(
        _ f: Fixture, _ name: String, _ operations: [Op], rebuilt: Set<NodeId> = [], frames: Bool = false,
        beforeLayout: () throws -> Void = {}, sourceLocation: SourceLocation = #_sourceLocation
    ) async throws {
        let h = f.h
        let views = h.views, menuItems = f.menuItems, toolbarItems = f.toolbarItems
        let classifications = try h.commit(operations)
        // What the commit itself did, before any layout pass of the window.
        try beforeLayout()
        h.layout()
        #expect(classifications.contains { $0.isStructureAffecting }, "\(name): a structural commit", sourceLocation: sourceLocation)
        #expect(Set(h.views.keys) == L.nodeIDs(h.store), "\(name): exactly the committed nodes are mounted", sourceLocation: sourceLocation)
        for (id, view) in h.views where !rebuilt.contains(id) {
            guard let before = views[id] else { continue }
            #expect(before === view, "\(name): #\(id.value) kept its view", sourceLocation: sourceLocation)
        }
        for (id, item) in f.menuItems where !rebuilt.contains(id) {
            guard let before = menuItems[id] else { continue }
            #expect(before === item, "\(name): #\(id.value) kept its NSMenuItem", sourceLocation: sourceLocation)
        }
        for (id, item) in f.toolbarItems where !rebuilt.contains(id) {
            guard let before = toolbarItems[id] else { continue }
            #expect(before === item, "\(name): #\(id.value) kept its NSToolbarItem", sourceLocation: sourceLocation)
        }
        for id in rebuilt where views[id] != nil {
            #expect(views[id] !== h.views[id], "\(name): #\(id.value) was mounted again", sourceLocation: sourceLocation)
        }
        try L.expectSameShape(h, size: f.size, frames: frames, name, sourceLocation: sourceLocation)
        await Task.yield()
        // A commit, a layout and a mount to compare with hold the main actor: let waiting work in.
        await Task.yield()
    }

    // MARK: - Menu bar

    @Test
    func menuBarMenusAreCreatedDeletedMovedAndReorderedWithoutTouchingTheWindow() async throws {
        await Self.whenTheMainActorIsQuiet()
        let f = try Fixture(Self.tree())
        defer { f.h.tearDown() }
        let h = f.h
        await Task.yield()
        let state = try WindowState(h)
        #expect(f.serverTitles == ["View", "Process"])
        let viewItem = try f.menuItem(Self.viewMenu)
        let tools = NodeId(70), help = NodeId(80)

        func expect(_ titles: [String], _ name: String) throws {
            #expect(f.serverTitles == titles, "\(name): the menu bar")
            #expect(f.menuBar.menus(for: state.window).map(\.title) == titles, "\(name): the window's registered menus")
            #expect(f.menuBar.installedItems.allSatisfy { $0.menu === f.mainMenu })
            try state.expectUntouched(name)
        }
        // A Menu has no place among its siblings' views: created as the window's first child, it
        // moves none of them.
        try await Self.step(f, "a menu created as the window's first child", [
            Self.create(tools, .menu, Self.surface, at: 0, [Self.label("Tools")]),
            L.button(NodeId(71), tools, "Sample Now"),
        ], frames: true)
        try expect(["Tools", "View", "Process"], "a menu created first")
        #expect(try f.titles(tools) == ["Sample Now"])
        f.choose(try f.menuItem(NodeId(71)))
        #expect(h.interactions == [.activate(nodeID: NodeId(71))], "the created command sends its ACTIVATE")
        h.interactions.removeAll()

        try await Self.step(f, "a menu created last", [
            L.node(help, .menu, Self.surface, [Self.label("Help")]),
            L.button(NodeId(81), help, "Shortcuts"),
        ])
        try expect(["Tools", "View", "Process", "Help"], "a menu created last")

        // The window's children reversed: the content keeps its place, the menus change order.
        let children = try #require(h.store.getNode(Self.surface)).orderedChildren
        try await Self.step(f, "the window's children reordered", [
            .reorderChildren(parentID: Self.surface, newOrder: children.reversed()),
        ], frames: true)
        try expect(["Help", "Process", "View", "Tools"], "the window's children reordered")

        try await Self.step(f, "a menu moved among its siblings", [
            .moveNode(id: Self.viewMenu, newParentID: Self.surface, newChildIndex: 0),
        ])
        try expect(["View", "Help", "Process", "Tools"], "a menu moved among its siblings")
        #expect(f.mainMenu.item(at: 3) === viewItem, "the same NSMenuItem, with its menu")

        try await Self.step(f, "a menu deleted", [.deleteNode(id: help)])
        try expect(["View", "Process", "Tools"], "a menu deleted")
        #expect(h.renderer.registry.handle(for: NodeId(81)) == nil)

        // A commit that changes the menus and the content together, and titles a Menu after it
        // created it: the menu bar takes the commit whole.
        try await Self.step(f, "a menu deleted and one created beside a content node", [
            .deleteNode(id: tools),
            Self.create(NodeId(90), .menu, Self.surface, at: 1, [Self.label("Layout")]),
            L.text(NodeId(305), Self.aside, "added"),
            .setProperty(id: NodeId(90), property: .label, value: .string("Window Layout")),
        ], frames: true)
        try expect(["View", "Window Layout", "Process"], "menus and content changed together")

        // The last menus go: the window registers none, and the menu bar is the client's own.
        try await Self.step(f, "every menu deleted", [
            .deleteNode(id: Self.viewMenu), .deleteNode(id: Self.processMenu), .deleteNode(id: NodeId(90)),
        ])
        try expect([], "every menu deleted")
        #expect(f.menuBar.owner == nil && viewItem.menu == nil)
    }

    // MARK: - Submenus and items

    @Test
    func submenusAndMenuItemsAreCreatedDeletedMovedAndReorderedAsTheSameItems() async throws {
        await Self.whenTheMainActorIsQuiet()
        let f = try Fixture(Self.tree())
        defer { f.h.tearDown() }
        let h = f.h
        await Task.yield()
        let state = try WindowState(h)
        let viewItem = try f.menuItem(Self.viewMenu)
        let view = try #require(try f.handle(Self.viewMenu).menu)
        let intervalMenu = try #require(try f.handle(Self.interval).menu)
        let sample = NodeId(45), showGraphs = NodeId(46), columns = NodeId(48)

        func expect(_ titles: [String], _ name: String) throws {
            #expect(try f.titles(Self.viewMenu) == titles, "\(name): the View menu")
            #expect(try f.handle(Self.viewMenu).menu === view && viewItem.submenu === view, "\(name): the same NSMenu")
            #expect(f.mainMenu.item(at: 3) === viewItem && f.serverTitles.first == "View", "\(name): still in the menu bar")
            try state.expectUntouched(name)
        }
        try await Self.step(f, "a command created first", [
            Self.create(sample, .button, Self.viewMenu, at: 0, [Self.label("Sample Now"), Self.shortcut("primary+shift+s")]),
        ])
        try expect(["Sample Now", "Refresh Now", "As Process Tree", "-", "Update Interval"], "a command created first")
        #expect(try f.menuItem(sample).keyEquivalent.lowercased() == "s", "its shortcut is its key equivalent")
        f.choose(try f.menuItem(sample))
        #expect(h.interactions == [.activate(nodeID: sample)], "the created command sends its ACTIVATE")
        h.interactions.removeAll()

        try await Self.step(f, "a check item created last", [
            L.node(showGraphs, .toggle, Self.viewMenu, [Self.label("Show Graphs"), (.value, .bool(true))]),
        ])
        try expect(["Sample Now", "Refresh Now", "As Process Tree", "-", "Update Interval", "Show Graphs"], "a check item created last")
        #expect(try f.menuItem(showGraphs).state == .on)

        try await Self.step(f, "the items reordered", [
            .reorderChildren(parentID: Self.viewMenu, newOrder: [
                Self.refreshNow, sample, Self.interval, Self.viewSeparator, Self.asTree, showGraphs,
            ]),
        ])
        try expect(["Refresh Now", "Sample Now", "Update Interval", "-", "As Process Tree", "Show Graphs"], "the items reordered")
        #expect(try f.handle(Self.interval).menu === intervalMenu, "the submenu moved as the same NSMenu")

        try await Self.step(f, "an item moved among its siblings", [
            .moveNode(id: Self.asTree, newParentID: Self.viewMenu, newChildIndex: 0),
        ])
        try expect(["As Process Tree", "Refresh Now", "Sample Now", "Update Interval", "-", "Show Graphs"], "an item moved among its siblings")

        try await Self.step(f, "a separator created and one deleted", [
            Self.create(NodeId(47), .separator, Self.viewMenu, at: 1),
            .deleteNode(id: Self.viewSeparator),
        ])
        try expect(["As Process Tree", "-", "Refresh Now", "Sample Now", "Update Interval", "Show Graphs"], "a separator created and one deleted")

        let deleted = try f.menuItem(sample)
        try await Self.step(f, "an item deleted", [.deleteNode(id: sample)])
        try expect(["As Process Tree", "-", "Refresh Now", "Update Interval", "Show Graphs"], "an item deleted")
        #expect(deleted.menu == nil, "the deleted item is in no menu")

        try await Self.step(f, "a submenu created with its items", [
            Self.create(columns, .menu, Self.viewMenu, at: 1, [Self.label("Columns")]),
            L.button(NodeId(481), columns, "Choose…"),
            L.node(NodeId(482), .toggle, columns, [Self.label("CPU"), (.value, .bool(true))]),
        ])
        try expect(["As Process Tree", "Columns", "-", "Refresh Now", "Update Interval", "Show Graphs"], "a submenu created")
        #expect(try f.titles(columns) == ["Choose…", "CPU"])
        #expect(try f.menuItem(columns).submenu === f.handle(columns).menu)

        try await Self.step(f, "a submenu's items reordered and one created", [
            .reorderChildren(parentID: Self.interval, newOrder: [Self.otherInterval, Self.oneSecond, Self.twoSeconds]),
            Self.create(NodeId(444), .toggle, Self.interval, at: 1, [Self.label("5 s")]),
        ])
        #expect(try f.titles(Self.interval) == ["Other…", "5 s", "1 s", "2 s"])
        #expect(try f.handle(Self.interval).menu === intervalMenu)
        try expect(["As Process Tree", "Columns", "-", "Refresh Now", "Update Interval", "Show Graphs"], "a submenu's items changed")

        // An item that changes Menu is mounted again in the new one.
        try await Self.step(f, "an item moved into a submenu", [
            .moveNode(id: Self.refreshNow, newParentID: Self.interval, newChildIndex: 0),
        ], rebuilt: [Self.refreshNow])
        #expect(try f.titles(Self.interval) == ["Refresh Now", "Other…", "5 s", "1 s", "2 s"])
        try expect(["As Process Tree", "Columns", "-", "Update Interval", "Show Graphs"], "an item moved into a submenu")

        try await Self.step(f, "a submenu moved to another menu", [
            .moveNode(id: columns, newParentID: Self.processMenu, newChildIndex: 1),
        ], rebuilt: [columns, NodeId(481), NodeId(482)])
        #expect(try f.titles(Self.processMenu) == ["Tag Selected", "Columns", "Terminate…"])
        #expect(try f.titles(columns) == ["Choose…", "CPU"])
        try expect(["As Process Tree", "-", "Update Interval", "Show Graphs"], "a submenu moved to another menu")

        let intervalItem = try f.menuItem(Self.interval)
        try await Self.step(f, "a submenu deleted", [.deleteNode(id: Self.interval)])
        try expect(["As Process Tree", "-", "Show Graphs"], "a submenu deleted")
        #expect(intervalItem.menu == nil && h.renderer.registry.handle(for: Self.oneSecond) == nil)

        // A menu-bar item's key equivalent is the main menu's to fire; in a context menu the
        // router fires it. Moved from one to the other, it is bound as its new place says.
        #expect(try f.handle(Self.tag).shellPlacement == .menuItem(inMenuBar: true))
        #expect(try f.handle(Self.tag).shortcutBinding == nil)
        try await Self.step(f, "a menu-bar item moved to the context menu", [
            .moveNode(id: Self.tag, newParentID: Self.contextMenu, newChildIndex: 0),
        ], rebuilt: [Self.tag])
        #expect(try f.titles(Self.contextMenu) == ["Tag Selected", "Tag", "-", "Terminate…"])
        #expect(try f.titles(Self.processMenu) == ["Columns", "Terminate…"])
        #expect(try f.handle(Self.tag).shellPlacement == .menuItem(inMenuBar: false))
        #expect(try f.handle(Self.tag).shortcutBinding != nil, "the router fires a context-menu item's shortcut")
        try state.expectUntouched("a menu-bar item moved to the context menu")
    }

    // MARK: - Context menu

    @Test
    func aContextMenuAndItsItemsAreCreatedDeletedAndMovedOnTheSameCollection() async throws {
        await Self.whenTheMainActorIsQuiet()
        let f = try Fixture(Self.tree())
        defer { f.h.tearDown() }
        let h = f.h
        await Task.yield()
        let state = try WindowState(h)
        let tableView = state.tableView
        let listView = try h.tableView(Self.list)
        let menu = try #require(try f.handle(Self.contextMenu).menu)
        #expect(tableView.menu === menu && listView.menu == nil)

        try await Self.step(f, "an item created, one deleted and the rest reordered", [
            Self.create(NodeId(64), .toggle, Self.contextMenu, at: 0, [Self.label("Follow"), (.value, .bool(true))]),
            .deleteNode(id: Self.contextSeparator),
            .reorderChildren(parentID: Self.contextMenu, newOrder: [Self.contextTerminate, NodeId(64), Self.contextTag]),
        ])
        #expect(try f.titles(Self.contextMenu) == ["Terminate…", "Follow", "Tag"])
        #expect(tableView.menu === menu, "the same NSMenu is still the table's context menu")
        #expect(try f.handle(Self.contextTag).shortcutBinding != nil)
        try state.expectUntouched("context items changed")
        f.choose(try f.menuItem(NodeId(64)))
        #expect(h.interactions == [.valueChanged(nodeID: NodeId(64), value: .bool(false))], "the created check item reports its value")
        h.interactions.removeAll()

        try await Self.step(f, "the context menu deleted", [.deleteNode(id: Self.contextMenu)])
        #expect(tableView.menu == nil, "the table has no context menu left")
        try state.expectUntouched("the context menu deleted")

        let created = NodeId(65)
        try await Self.step(f, "a context menu created", [
            Self.create(created, .menu, Self.table, [Self.label("Process")]),
            L.button(NodeId(66), created, "Inspect"),
        ])
        let createdMenu = try #require(try f.handle(created).menu)
        #expect(tableView.menu === createdMenu && tableView.menu !== menu)
        #expect(try f.handle(created).shellPlacement == .menu(.context))
        try state.expectUntouched("a context menu created")

        // A Menu that changes parent is mounted again where its new parent places it.
        try await Self.step(f, "the context menu moved to another collection", [
            .moveNode(id: created, newParentID: Self.list, newChildIndex: nil),
        ], rebuilt: [created, NodeId(66)])
        #expect(try tableView.menu == nil && listView.menu === f.handle(created).menu)
        try state.expectUntouched("the context menu moved to another collection")

        try await Self.step(f, "the context menu moved into the menu bar", [
            .moveNode(id: created, newParentID: Self.surface, newChildIndex: nil),
        ], rebuilt: [created, NodeId(66)])
        #expect(listView.menu == nil && tableView.menu == nil)
        #expect(try f.handle(created).shellPlacement == .menu(.menuBar))
        #expect(f.serverTitles == ["View", "Process", "Process"])
        try state.expectUntouched("the context menu moved into the menu bar")

        try await Self.step(f, "a menu-bar menu moved onto a collection", [
            .moveNode(id: Self.processMenu, newParentID: Self.table, newChildIndex: nil),
        ], rebuilt: [Self.processMenu, Self.tag, Self.terminate])
        #expect(try tableView.menu === f.handle(Self.processMenu).menu)
        #expect(f.serverTitles == ["View", "Process"])
        #expect(try f.handle(Self.tag).shortcutBinding != nil, "its item's shortcut is the router's now")
        try state.expectUntouched("a menu-bar menu moved onto a collection")

        // The collection goes with its menu; nothing of it stays behind.
        try await Self.step(f, "the collection deleted with its context menu", [.deleteNode(id: Self.list)], frames: true)
        #expect(f.serverTitles == ["View", "Process"])
    }

    // MARK: - Toolbar

    @Test
    func theToolbarIsCreatedAndDeletedOnTheSameWindow() async throws {
        await Self.whenTheMainActorIsQuiet()
        let f = try Fixture(Self.content() + Self.menuOps() + Self.contextOps())
        defer { f.h.tearDown() }
        let h = f.h
        await Task.yield()
        let state = try WindowState(h)
        let window = state.window
        #expect(window.toolbar == nil)

        // Created as the window's first child: it has no place among the content views.
        try await Self.step(f, "the Toolbar created", Self.toolbarOps(at: 0))
        let controller = try f.toolbarController
        #expect(window.toolbar === controller.toolbar && controller.toolbar.isVisible)
        #expect(controller.shownNodeIDs == [Self.pause, Self.graphs, Self.mode, Self.space, Self.savedView, Self.search, Self.refresh])
        #expect(try f.nativeToolbarItems() == [11, 12, 13, nil, 15, 16, 17])
        #expect(try f.handle(Self.search).view is NSSearchField)
        try state.expectUntouched("the Toolbar created")
        // The window keeps its size; given the same content size, the content is laid out as in
        // a mount of the committed store.
        h.resize(to: Self.size)
        try L.expectSameShape(h, size: Self.size, frames: true, "the Toolbar created")
        await Task.yield()
        let pause = try #require(try f.handle(Self.pause).view as? NSButton)
        pause.sendAction(pause.action, to: pause.target)
        #expect(h.interactions == [.activate(nodeID: Self.pause)], "a created item sends its ACTIVATE")
        h.interactions.removeAll()

        try await Self.step(f, "the Toolbar deleted", [.deleteNode(id: Self.toolbar)])
        #expect(window.toolbar == nil, "the window has no toolbar left")
        #expect(h.renderer.registry.handle(for: Self.search) == nil)
        try state.expectUntouched("the Toolbar deleted")
        h.resize(to: Self.size)
        try L.expectSameShape(h, size: Self.size, frames: true, "the Toolbar deleted")
        await Task.yield()

        // One commit that deletes a Toolbar and creates another: the window shows the new one.
        let second = NodeId(110), third = NodeId(210)
        try await Self.step(f, "another Toolbar created", Self.toolbarOps(offset: 100))
        let secondController = try #require(h.renderer.controlFactory.toolbarController(of: try f.handle(second)))
        #expect(secondController !== controller && window.toolbar === secondController.toolbar)
        try await Self.step(f, "the Toolbar replaced by another", [
            .deleteNode(id: second),
            Self.create(third, .toolbar, Self.surface),
            L.button(NodeId(211), third, "Sample"),
        ])
        let thirdController = try #require(h.renderer.controlFactory.toolbarController(of: try f.handle(third)))
        #expect(window.toolbar === thirdController.toolbar && thirdController.shownNodeIDs == [NodeId(211)])
        #expect(thirdController.toolbar.items.map(\.itemIdentifier) == [ToolbarController.itemIdentifier(for: NodeId(211))])
        try state.expectUntouched("the Toolbar replaced")
        try await Self.step(f, "the last Toolbar deleted", [.deleteNode(id: third)])
        #expect(window.toolbar == nil)

        // A window that has a toolbar the renderer did not give it: a Toolbar node is not shown
        // there, and deleting that node leaves the window's own toolbar alone.
        let own = NSToolbar(identifier: "test.own.\(UUID().uuidString)")
        window.toolbar = own
        try h.commit([Self.create(NodeId(310), .toolbar, Self.surface), L.button(NodeId(311), NodeId(310), "Sample")])
        #expect(window.toolbar === own)
        try h.commit([.deleteNode(id: NodeId(310))])
        #expect(window.toolbar === own, "a Toolbar that was never shown takes no toolbar off its window")
    }

    @Test
    func toolbarItemsAreCreatedDeletedMovedAndReorderedAroundTheTextBeingTyped() async throws {
        await Self.whenTheMainActorIsQuiet()
        // Wide enough for every item: AppKit's own overflow, which collapses a search field that
        // has no room and ends its editing, is not what this is about.
        let f = try Fixture(Self.tree(), size: NSSize(width: 1500, height: 600))
        defer { f.h.tearDown() }
        let h = f.h
        await Task.yield()
        let window = h.window
        let controller = try f.toolbarController
        let toolbar = controller.toolbar
        // A composition in the toolbar's search field, which holds the keyboard focus.
        let handle = try f.handle(Self.search)
        let field = try #require(handle.view as? NSSearchField)
        let adapter = try #require(handle.textAdapter)
        #expect(window.makeFirstResponder(field))
        let editor = try #require(window.firstResponder as? NSText)
        adapter.compositionOverride = true
        field.stringValue = "ss"
        adapter.notifyTextDidChangeForTests()
        let session = h.renderer.controlFactory.textEditingSession
        #expect(session.isComposing(for: Self.search))
        let searchItem = try #require(handle.toolbarItem as? NSSearchToolbarItem)
        let content = try WindowState.order(h)
        var text = "ss"

        /// `composing`: the field was never taken out of its window, so its composition goes on.
        func expect(_ items: [UInt64?], _ name: String, composing: Bool = true) throws {
            #expect(h.window === window && window.toolbar === toolbar, "\(name): the same window and NSToolbar")
            #expect(try f.toolbarController === controller, "\(name): the same controller")
            #expect(try f.nativeToolbarItems() == items, "\(name): the toolbar's items")
            #expect(controller.shownNodeIDs.map(\.value) == h.store.getNode(Self.toolbar)?.orderedChildren.map(\.value), "\(name): in document order")
            #expect(try f.handle(Self.search).view === field && handle.toolbarItem === searchItem && searchItem.searchField === field, "\(name): the same search field and item")
            #expect(field.stringValue == text, "\(name): the typed text")
            #expect(field.currentEditor() != nil && window.firstResponder === editor, "\(name): the field is being edited")
            #expect(session.isComposing(for: Self.search) == composing, "\(name): the composition")
            #expect(try WindowState.order(h).elementsEqual(content, by: ===), "\(name): the content views are where they were")
            #expect(h.interactions.isEmpty, "\(name): no TEXT_EDIT is flushed, nothing is sent")
        }
        try expect([11, 12, 13, nil, 15, 16, 17], "mounted")

        let sample = NodeId(18), secondSpace = NodeId(19), pin = NodeId(180)
        try await Self.step(f, "an item created before the field", [
            Self.create(sample, .button, Self.toolbar, at: 0, [Self.label("Sample")]),
        ])
        try expect([18, 11, 12, 13, nil, 15, 16, 17], "an item created before the field")
        #expect(try f.handle(sample).shellPlacement == .toolbarItem)

        try await Self.step(f, "a Spacer created and an item created last", [
            Self.create(secondSpace, .spacer, Self.toolbar, at: 2),
            L.node(pin, .toggle, Self.toolbar, [Self.label("Pin")]),
        ])
        try expect([18, 11, nil, 12, 13, nil, 15, 16, 17, 180], "a Spacer and an item created")

        try await Self.step(f, "an item and a Spacer deleted", [.deleteNode(id: Self.graphs), .deleteNode(id: Self.space)])
        try expect([18, 11, nil, 13, 15, 16, 17, 180], "an item and a Spacer deleted")

        // Items change place around the field, which stays where it is.
        try await Self.step(f, "an item moved among its siblings", [
            .moveNode(id: Self.pause, newParentID: Self.toolbar, newChildIndex: 7),
        ])
        try expect([18, nil, 13, 15, 16, 17, 180, 11], "an item moved among its siblings")
        try await Self.step(f, "the items reordered", [
            .reorderChildren(parentID: Self.toolbar, newOrder: [
                Self.mode, secondSpace, sample, Self.savedView, Self.search, Self.pause, Self.refresh, pin,
            ]),
        ])
        try expect([13, nil, 18, 15, 16, 11, 17, 180], "the items reordered")

        // More items are created before the field than stand in the toolbar: the field is still
        // not the one that is moved.
        try await Self.step(f, "the items around the field deleted", [
            .deleteNode(id: Self.mode), .deleteNode(id: secondSpace), .deleteNode(id: sample),
            .deleteNode(id: Self.savedView), .deleteNode(id: Self.pause), .deleteNode(id: Self.refresh),
        ])
        try expect([16, 180], "the items around the field deleted")
        try await Self.step(f, "three items created before the field", [
            Self.create(NodeId(181), .button, Self.toolbar, at: 0, [Self.label("One")]),
            Self.create(NodeId(182), .spacer, Self.toolbar, at: 1),
            Self.create(NodeId(183), .button, Self.toolbar, at: 2, [Self.label("Three")]),
        ])
        try expect([181, nil, 183, 16, 180], "three items created before the field")

        // Text typed and not sent yet, with the caret in the middle; then the field's own item
        // is moved: the same item and field, edited again where the caret was.
        adapter.compositionOverride = false
        field.stringValue = "ssh"
        adapter.notifyTextDidChangeForTests()
        // The composition is over and its text may go out; what is typed next is the draft.
        h.interactions.removeAll()
        field.stringValue = "sshd"
        adapter.notifyTextDidChangeForTests()
        text = "sshd"
        try #require(field.currentEditor()).selectedRange = NSRange(location: 2, length: 0)
        #expect(!session.isComposing(for: Self.search) && session.localValue(for: Self.search) == "sshd")
        #expect(h.interactions.isEmpty, "the draft is not sent yet")
        try await Self.step(f, "the search field moved first", [
            .moveNode(id: Self.search, newParentID: Self.toolbar, newChildIndex: 0),
        ], beforeLayout: {
            #expect(field.window === window && field.currentEditor() != nil, "the field is edited again when the commit returns")
        })
        try expect([16, 181, nil, 183, 180], "the search field moved first", composing: false)
        #expect(session.localValue(for: Self.search) == "sshd", "the unsent text is kept")
        #expect(field.currentEditor()?.selectedRange == NSRange(location: 2, length: 0), "the caret is where it was")

        // A hidden item is in the document order but not in the toolbar; it comes back at the
        // place the last commit gave it.
        try h.commit([.setProperty(id: pin, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        #expect(try f.nativeToolbarItems() == [16, 181, nil, 183])
        try await Self.step(f, "the items reordered around a hidden one", [
            .reorderChildren(parentID: Self.toolbar, newOrder: [Self.search, pin, NodeId(183), NodeId(182), NodeId(181)]),
        ])
        #expect(try f.nativeToolbarItems() == [16, 183, nil, 181])
        try h.commit([.clearProperty(id: pin, property: .visibility)])
        #expect(try f.nativeToolbarItems() == [16, 180, 183, nil, 181])
        try expect([16, 180, 183, nil, 181], "a hidden item shown at its new place", composing: false)
        try L.expectSameShape(h, size: nil, "a hidden item shown at its new place")
        await Task.yield()
        // A hidden item that is deleted takes no shown item with it.
        try h.commit([.setProperty(id: NodeId(183), property: .visibility, value: .enumToken(.visibilityCollapsed))])
        try await Self.step(f, "a hidden item deleted", [.deleteNode(id: NodeId(183))])
        try expect([16, 180, nil, 181], "a hidden item deleted", composing: false)

        // The field is deleted while it is being edited: no item of it stays, no responder dangles.
        try await Self.step(f, "the search field deleted", [.deleteNode(id: Self.search)])
        #expect(try f.nativeToolbarItems() == [180, nil, 181])
        #expect(controller.entries.allSatisfy { $0.nodeID != Self.search })
        #expect(window.firstResponder === window || (window.firstResponder as? NSView)?.window === window)
    }

    // MARK: - Between content and the shell

    @Test
    func aNodeMovedBetweenContentAndAMenuOrTheToolbarIsWhatAMountGives() async throws {
        await Self.whenTheMainActorIsQuiet()
        let f = try Fixture(Self.tree())
        defer { f.h.tearDown() }
        let h = f.h
        await Task.yield()
        let aside = try #require(try h.view(Self.aside) as? NSStackView)

        // A content Button becomes a menu command, and a content Button again.
        try await Self.step(f, "a Button moved into a Menu", [
            .moveNode(id: Self.prepare, newParentID: Self.viewMenu, newChildIndex: 0),
        ], rebuilt: [Self.prepare], frames: true)
        #expect(try f.handle(Self.prepare).shellPlacement == .menuItem(inMenuBar: true))
        #expect(try f.titles(Self.viewMenu).first == "Prepare action")
        #expect(!aside.arrangedSubviews.contains { $0 is NSButton && ($0 as? NSButton)?.title == "Prepare action" })
        #expect(try h.view(Self.prepare).window == nil, "a menu item has no view in the window")
        f.choose(try f.menuItem(Self.prepare))
        #expect(h.interactions == [.activate(nodeID: Self.prepare)])
        h.interactions.removeAll()
        let item = try f.menuItem(Self.prepare)
        try await Self.step(f, "a menu command moved into the content", [
            .moveNode(id: Self.prepare, newParentID: Self.aside, newChildIndex: 0),
        ], rebuilt: [Self.prepare], frames: true)
        #expect(try f.handle(Self.prepare).shellPlacement == nil && item.menu == nil)
        #expect(try aside.arrangedSubviews.first === h.view(Self.prepare) && h.view(Self.prepare) is NSButton)
        #expect(try f.titles(Self.viewMenu) == ["Refresh Now", "As Process Tree", "-", "Update Interval"])

        // A content Toggle becomes a toolbar item, and a checkbox again.
        try await Self.step(f, "a Toggle moved into the Toolbar", [
            .moveNode(id: Self.follow, newParentID: Self.toolbar, newChildIndex: 1),
        ], rebuilt: [Self.follow], frames: true)
        #expect(try f.handle(Self.follow).shellPlacement == .toolbarItem)
        #expect(try f.nativeToolbarItems() == [11, 302, 12, 13, nil, 15, 16, 17])
        #expect(try !h.view(Self.follow).isDescendant(of: aside))
        let followItem = try #require(try f.handle(Self.follow).toolbarItem)
        try await Self.step(f, "a toolbar Toggle moved into the content", [
            .moveNode(id: Self.follow, newParentID: Self.aside, newChildIndex: nil),
        ], rebuilt: [Self.follow], frames: true)
        #expect(try f.handle(Self.follow).shellPlacement == nil && f.handle(Self.follow).toolbarItem == nil)
        #expect(try f.nativeToolbarItems() == [11, 12, 13, nil, 15, 16, 17], "its item left the toolbar")
        #expect(try !f.toolbarController.toolbar.items.contains { $0 === followItem })
        #expect(try aside.arrangedSubviews.last === h.view(Self.follow))

        // A search-role field: a search field in the Toolbar, an ordinary field in the content.
        try await Self.step(f, "a search-role field moved into the Toolbar", [
            .moveNode(id: Self.find, newParentID: Self.toolbar, newChildIndex: 0),
        ], rebuilt: [Self.find], frames: true)
        #expect(try h.view(Self.find) is NSSearchField && f.handle(Self.find).toolbarItem is NSSearchToolbarItem)
        try await Self.step(f, "the Toolbar's search field moved into the content", [
            .moveNode(id: Self.search, newParentID: Self.aside, newChildIndex: nil),
        ], rebuilt: [Self.search], frames: true)
        #expect(try !(h.view(Self.search) is NSSearchField) && h.view(Self.search) is NSTextField)
        #expect(try h.view(Self.search).isDescendant(of: aside))
        #expect(try f.nativeToolbarItems() == [303, 11, 12, 13, nil, 15, 17])

        // The other item kinds, and one node straight from a Menu to the Toolbar.
        try await Self.step(f, "a ChoiceGroup, a Select and a Button moved out of the Toolbar", [
            .moveNode(id: Self.mode, newParentID: Self.aside, newChildIndex: 0),
            .moveNode(id: Self.savedView, newParentID: Self.root, newChildIndex: 1),
            .moveNode(id: Self.pause, newParentID: Self.aside, newChildIndex: nil),
        ], rebuilt: [Self.mode, Self.savedView, Self.pause], frames: true)
        #expect(try f.nativeToolbarItems() == [303, 12, nil, 17])
        #expect(try f.handle(Self.pause).shellPlacement == nil)
        try await Self.step(f, "a check item moved from a Menu to the Toolbar, and a separator into the content", [
            .moveNode(id: Self.asTree, newParentID: Self.toolbar, newChildIndex: nil),
            .moveNode(id: Self.viewSeparator, newParentID: Self.aside, newChildIndex: nil),
            .moveNode(id: Self.mode, newParentID: Self.toolbar, newChildIndex: 0),
        ], rebuilt: [Self.asTree, Self.viewSeparator, Self.mode], frames: true)
        #expect(try f.nativeToolbarItems() == [13, 303, 12, nil, 17, 42])
        #expect(try f.titles(Self.viewMenu) == ["Refresh Now", "Update Interval"])
        #expect(try f.handle(Self.asTree).shellPlacement == .toolbarItem)
        #expect(try f.handle(Self.viewSeparator).shellPlacement == nil && h.view(Self.viewSeparator).isDescendant(of: aside))
        let toggle = try #require(try h.view(Self.asTree) as? NSButton)
        toggle.state = .off
        toggle.sendAction(toggle.action, to: toggle.target)
        #expect(h.interactions == [.valueChanged(nodeID: Self.asTree, value: .bool(false))])

        // A Spacer is the Toolbar's flexible space there and an ordinary Spacer in the content.
        // (No frames while it is in the content: which of two Spacers takes a window's spare
        // height differs from one layout pass to the next, in a tree without a Toolbar too.)
        try await Self.step(f, "a Spacer moved out of the Toolbar", [
            .moveNode(id: Self.space, newParentID: Self.aside, newChildIndex: nil),
        ], rebuilt: [Self.space])
        #expect(try f.nativeToolbarItems() == [13, 303, 12, 17, 42])
        #expect(try f.handle(Self.space).shellPlacement == nil && h.view(Self.space).isDescendant(of: aside))
        try await Self.step(f, "a Spacer moved into the Toolbar", [
            .moveNode(id: Self.space, newParentID: Self.toolbar, newChildIndex: 1),
        ], rebuilt: [Self.space], frames: true)
        #expect(try f.nativeToolbarItems() == [13, nil, 303, 12, 17, 42])
        #expect(try f.handle(Self.space).shellPlacement == .toolbarItem && f.handle(Self.space).toolbarItem == nil)
    }

    // MARK: - Stale state and visibility

    @Test
    func whatACommitMountsInAStaleWindowIsDisabledAndVisibilityStillWorks() async throws {
        await Self.whenTheMainActorIsQuiet()
        let f = try Fixture(Self.tree())
        defer { f.h.tearDown() }
        let h = f.h
        await Task.yield()
        let tableView = try h.tableView(Self.table)
        h.renderer.setSessionWindowStatus(Self.stale)

        // Created, moved in and moved among their siblings while stale: nothing takes an action.
        let command = NodeId(45), toolbarButton = NodeId(18), contextCommand = NodeId(64), menu = NodeId(70)
        try h.commit([
            Self.create(command, .button, Self.viewMenu, at: 0, [Self.label("Sample Now")]),
            Self.create(toolbarButton, .button, Self.toolbar, at: 0, [Self.label("Sample")]),
            Self.create(NodeId(19), .textInput, Self.toolbar, [Self.label("Find"), Self.searchRole]),
            Self.create(contextCommand, .button, Self.contextMenu, at: 0, [Self.label("Inspect")]),
            Self.create(menu, .menu, Self.surface, [Self.label("Tools")]),
            L.button(NodeId(71), menu, "Collect"),
            .moveNode(id: Self.prepare, newParentID: Self.toolbar, newChildIndex: nil),
            .moveNode(id: Self.follow, newParentID: Self.processMenu, newChildIndex: 0),
            .moveNode(id: Self.graphs, newParentID: Self.toolbar, newChildIndex: 0),
            .reorderChildren(parentID: Self.interval, newOrder: [Self.otherInterval, Self.twoSeconds, Self.oneSecond]),
        ])
        h.layout()
        for id in [command, contextCommand, NodeId(71), Self.follow, Self.otherInterval, Self.refreshNow, Self.contextTag] {
            #expect(try f.menuItem(id).isEnabled == false, "menu item #\(id.value) is not enabled while stale")
        }
        for id in [toolbarButton, NodeId(19), Self.prepare, Self.graphs, Self.pause, Self.search] {
            #expect(try (h.view(id) as? NSControl)?.isEnabled == false, "toolbar item #\(id.value) is not enabled while stale")
            #expect(try f.handle(id).toolbarItem?.isEnabled == false, "toolbar item #\(id.value)'s native item")
        }
        f.choose(try f.menuItem(command))
        let prepare = try #require(try h.view(Self.prepare) as? NSButton)
        if prepare.isEnabled { prepare.sendAction(prepare.action, to: prepare.target) }
        #expect(h.interactions.isEmpty, "nothing is sent from a stale window")

        // Live again: each shows the `enabled` its node holds.
        h.renderer.setSessionWindowStatus(nil)
        for id in [command, contextCommand, NodeId(71), Self.follow, Self.refreshNow] {
            #expect(try f.menuItem(id).isEnabled, "menu item #\(id.value) is enabled again")
        }
        #expect(try f.menuItem(Self.terminate).isEnabled == false)
        for id in [toolbarButton, NodeId(19), Self.prepare, Self.graphs] {
            #expect(try (h.view(id) as? NSControl)?.isEnabled == true, "toolbar item #\(id.value) is enabled again")
        }
        #expect(try (h.view(Self.refresh) as? NSControl)?.isEnabled == false)
        try L.expectSameShape(h, size: Self.size, frames: true, "live again")
        await Task.yield()

        // Hidden things stay hidden through structural commits around and inside them, and come
        // back in place.
        let hidden: Value = .enumToken(.visibilityCollapsed)
        try h.commit([
            .setProperty(id: Self.graphs, property: .visibility, value: hidden),
            .setProperty(id: Self.refreshNow, property: .visibility, value: hidden),
            .setProperty(id: Self.contextMenu, property: .visibility, value: hidden),
            .setProperty(id: menu, property: .visibility, value: hidden),
        ])
        #expect(tableView.menu == nil, "a hidden context menu is not its table's menu")
        try await Self.step(f, "structural commits around hidden shell nodes", [
            .moveNode(id: Self.graphs, newParentID: Self.toolbar, newChildIndex: 3),
            Self.create(NodeId(46), .button, Self.viewMenu, at: 0, [Self.label("First")]),
            .moveNode(id: Self.refreshNow, newParentID: Self.viewMenu, newChildIndex: nil),
            Self.create(NodeId(67), .button, Self.contextMenu, [Self.label("Last")]),
            Self.create(NodeId(72), .button, menu, at: 0, [Self.label("Before")]),
            .moveNode(id: menu, newParentID: Self.surface, newChildIndex: 0),
        ])
        #expect(try !f.nativeToolbarItems().contains(12), "the hidden item is not in the toolbar")
        #expect(try f.menuItem(Self.refreshNow).isHidden && f.menuItem(menu).isHidden)
        #expect(tableView.menu == nil, "the hidden context menu is still detached")
        #expect(f.mainMenu.items.filter { !$0.isHidden }.map(\.title) == ["SRUI", "File", "Edit", "View", "Process", "Window"])
        try h.commit([
            .clearProperty(id: Self.graphs, property: .visibility),
            .clearProperty(id: Self.refreshNow, property: .visibility),
            .clearProperty(id: Self.contextMenu, property: .visibility),
            .clearProperty(id: menu, property: .visibility),
        ])
        let toolbarChildren = try #require(h.store.getNode(Self.toolbar)).orderedChildren
        #expect(try f.nativeToolbarItems() == toolbarChildren.map { id in
            h.store.getNode(id)?.nodeType == .spacer ? nil : id.value
        }, "the shown item is at the place the commit gave it")
        #expect(try f.titles(Self.viewMenu).last == "Refresh Now" && !f.menuItem(Self.refreshNow).isHidden)
        #expect(try tableView.menu === f.handle(Self.contextMenu).menu)
        #expect(try f.titles(Self.contextMenu).last == "Last")
        #expect(f.serverTitles == ["Tools", "View", "Process"])
        try L.expectSameShape(h, size: Self.size, frames: true, "shown again")
        await Task.yield()

        // The Toolbar itself, hidden: a commit inside it leaves it hidden.
        try h.commit([.setProperty(id: Self.toolbar, property: .visibility, value: hidden)])
        #expect(try !f.toolbarController.toolbar.isVisible)
        try await Self.step(f, "an item created in a hidden Toolbar", [L.button(NodeId(181), Self.toolbar, "Late")])
        #expect(try !f.toolbarController.toolbar.isVisible && f.nativeToolbarItems().last == 181)
    }

    // MARK: - Which items are moved

    @Test
    func onlyTheItemsThatChangePlaceAreTakenOutAndPutBack() async throws {
        await Self.whenTheMainActorIsQuiet()
        /// The ranks of the elements that are moved to put `ranks` in order.
        func moved(_ ranks: [Int]) -> [Int] {
            let kept = StableOrder.longestIncreasingRun(ranks)
            // What stays is in order already.
            let staying = ranks.indices.filter(kept.contains).map { ranks[$0] }
            #expect(staying == staying.sorted(), "\(ranks): \(staying) stays")
            return ranks.indices.filter { !kept.contains($0) }.map { ranks[$0] }
        }
        #expect(moved([]).isEmpty && moved([0]).isEmpty && moved([0, 1, 2, 3]).isEmpty)
        #expect(moved([3, 0, 1, 2]) == [3], "the first made the last: only it is moved")
        #expect(moved([1, 2, 3, 0]) == [0], "the last made the first: only it is moved")
        #expect(moved([0, 2, 1, 3]).count == 1 && moved([3, 2, 1, 0]).count == 3 && moved([1, 0, 3, 2, 5, 4]).count == 3)
        // Against the quadratic definition, over every order of up to seven elements.
        func longest(_ ranks: [Int]) -> Int {
            var best = [Int](repeating: 1, count: ranks.count)
            for i in ranks.indices {
                for j in 0..<i where ranks[j] < ranks[i] { best[i] = max(best[i], best[j] + 1) }
            }
            return best.max() ?? 0
        }
        func permutations(_ elements: [Int]) -> [[Int]] {
            guard elements.count > 1 else { return [elements] }
            return elements.indices.flatMap { index -> [[Int]] in
                var rest = elements
                let first = rest.remove(at: index)
                return permutations(rest).map { [first] + $0 }
            }
        }
        for count in 1...7 {
            for ranks in permutations(Array(0..<count)) where ranks.count - moved(ranks).count != longest(ranks) {
                Issue.record("\(ranks): \(moved(ranks)) moved, \(ranks.count - longest(ranks)) would do")
            }
        }

        // The toolbar's own entries: an item that is not shown and one that was just mounted
        // never make a shown item that kept its place move.
        await Task.yield()
        let f = try Fixture(Self.tree())
        defer { f.h.tearDown() }
        await Task.yield()
        let controller = try f.toolbarController
        let all = [Self.pause, Self.graphs, Self.mode, Self.space, Self.savedView, Self.search, Self.refresh]
        #expect(controller.displaced(by: all).isEmpty)
        #expect(controller.displaced(by: [Self.refresh] + all.dropLast()) == [Self.refresh])
        #expect(controller.displaced(by: all.dropFirst() + [Self.pause]) == [Self.pause])
        // A node the order does not name is being removed: it is not counted.
        #expect(controller.displaced(by: [Self.graphs, Self.pause]).count == 1)
        // The last two are just mounted, wanted first: they are moved, the five before them stay.
        #expect(Set(controller.displaced(by: [Self.search, Self.refresh] + all.dropLast(2), fresh: [Self.search, Self.refresh])) == [Self.search, Self.refresh])
        #expect(Set(controller.displaced(by: [Self.mode, Self.space, Self.savedView, Self.search, Self.refresh, Self.pause, Self.graphs], fresh: [Self.mode, Self.space, Self.savedView, Self.search, Self.refresh])) == [Self.mode, Self.space, Self.savedView, Self.search, Self.refresh], "though more are mounted than stay")
        // A hidden item is in no toolbar: it is never moved, and never makes another move.
        try f.h.commit([.setProperty(id: Self.mode, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        #expect(controller.displaced(by: [Self.pause, Self.graphs, Self.space, Self.savedView, Self.search, Self.refresh, Self.mode]).isEmpty)

        // An item that changed place is in its window again once the toolbar's items are
        // placed, which lays out no content view (§12.2: a commit is not a frame).
        try f.h.commit([.clearProperty(id: Self.mode, property: .visibility)])
        f.h.layout()
        let field = try f.h.view(Self.search)
        let inspector = try f.h.view(Self.aside)
        #expect(field.window === f.h.window)
        controller.reorder(to: [Self.search] + all.filter { $0 != Self.search })
        #expect(field.window == nil, "AppKit puts a moved item back at the window's next layout")
        inspector.needsLayout = true
        f.h.renderer.controlFactory.placeToolbarItems(of: f.h.window)
        #expect(field.window === f.h.window, "the moved item's control is in its window")
        #expect(inspector.needsLayout, "no content view was laid out")
        controller.reorder(to: all)

        // Should AppKit hold fewer items than the controller shows (here its last ones are
        // missing), removing and reordering address no item past the end.
        let toolbar = controller.toolbar
        toolbar.removeItem(at: toolbar.items.count - 1)
        toolbar.removeItem(at: toolbar.items.count - 1)
        controller.remove(nodeID: Self.refresh)
        // The search field's item is moved from a place AppKit holds nothing at.
        controller.reorder(to: [Self.search] + all.dropLast(2))
        #expect(try f.nativeToolbarItems() == [16, 11, 12, 13, nil, 15])
        toolbar.removeItem(at: toolbar.items.count - 1)
        toolbar.removeItem(at: toolbar.items.count - 1)
        // And the flexible space is put back after more items than AppKit holds.
        controller.reorder(to: [Self.search, Self.pause, Self.graphs, Self.mode, Self.savedView, Self.space])
        #expect(controller.entries.map(\.nodeID) == [Self.search, Self.pause, Self.graphs, Self.mode, Self.savedView, Self.space])
        #expect(try f.nativeToolbarItems() == [16, 11, 12, 13, nil])
    }

    // MARK: - A window that goes

    @Test
    func aWindowDeletedByACommitTakesItsMenusOutOfTheMenuBar() async throws {
        await Self.whenTheMainActorIsQuiet()
        let second = NodeId(500)
        let f = try Fixture(Self.tree() + [
            L.node(second, .surface, nil, [Self.label("Second")]),
            L.node(NodeId(501), .menu, second, [Self.label("Second Menu")]),
            L.button(NodeId(502), NodeId(501), "Command"),
            L.node(NodeId(503), .toolbar, second),
            L.button(NodeId(504), NodeId(503), "Item"),
        ])
        defer { f.h.tearDown() }
        let h = f.h
        await Task.yield()
        let first = h.window
        let other = try #require(try f.handle(second).window)
        #expect(f.menuBar.menus(for: other).map(\.title) == ["Second Menu"])
        // The second window is key: its menus are the ones in the menu bar.
        f.menuBar.keyWindow = { other }
        f.menuBar.reconcile()
        #expect(f.serverTitles == ["Second Menu"])

        try h.commit([.deleteNode(id: second)])
        #expect(f.menuBar.menus(for: other).isEmpty, "the closed window registers no menu")
        #expect(f.serverTitles == [], "its menus left the menu bar with it")
        #expect(h.window === first && f.menuBar.menus(for: first).map(\.title) == ["View", "Process"])
        f.menuBar.keyWindow = { first }
        f.menuBar.reconcile()
        #expect(f.serverTitles == ["View", "Process"])
        try L.expectSameShape(h, size: Self.size, "a window deleted")
        await Task.yield()

        // A window created by a commit registers its menus and shows its toolbar.
        let third = NodeId(600)
        try h.commit([
            L.node(third, .surface, nil, [Self.label("Third")]),
            L.node(NodeId(601), .menu, third, [Self.label("Third Menu")]),
            L.node(NodeId(602), .toolbar, third),
            L.button(NodeId(603), NodeId(602), "Item"),
        ])
        let created = try #require(try f.handle(third).window)
        #expect(f.menuBar.menus(for: created).map(\.title) == ["Third Menu"])
        #expect(created.toolbar != nil && h.window === first)
        try L.expectSameShape(h, size: Self.size, "a window created")
        await Task.yield()
    }
}
