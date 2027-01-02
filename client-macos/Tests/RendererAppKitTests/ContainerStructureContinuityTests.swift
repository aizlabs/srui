//
// ContainerStructureContinuityTests.swift
// RendererAppKitTests
//
// PX-073-G11 on PX-016-G03's containers (§7.2, §22.4, §22.5, §23): a structural commit is
// applied in place to Tabs, Dialog, ChoiceGroup and Select too.
//
// - Tabs: pages are added, removed, reordered and moved in and out as the same views; the
//   selected page stays the shown one, a hidden page keeps its table's selection and scroll
//   position, and a commit inside one page or outside the Tabs leaves the pages alone.
// - Dialog: creating one presents its sheet and deleting one ends it, without touching the window
//   or a sibling; a structural commit elsewhere leaves a presented sheet, the text typed in it
//   and its keyboard focus alone; a commit inside it changes its content in place.
// - ChoiceGroup and Select are leaves: the same views, with the choice the user made.
//
// Every result is compared with a mount of the committed store.
//

import AppKit
import SemanticModel
import Testing
import Text
@testable import RendererAppKit
@testable import Collections

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct ContainerStructureContinuityTests {
    typealias L = LayoutChangeContinuityTests
    typealias Op = SemanticModel.Operation

    static let surface = L.surface
    static let root = NodeId(2)
    static let filter = NodeId(4)
    static let group = NodeId(5)
    static let select = NodeId(6)
    static let tabs = NodeId(10)
    static let processes = NodeId(20)
    static let disks = NodeId(21)
    static let network = NodeId(22)
    static let processTable = NodeId(200)
    static let diskTable = NodeId(210)
    static let aside = NodeId(30)
    static let dialog = NodeId(70)
    static let viewName = NodeId(72)
    static let cancel = NodeId(73)
    static let save = NodeId(74)
    static let size = NSSize(width: 760, height: 620)

    static func choices(_ entries: [(UInt64, String)]) -> Value {
        .list(entries.map { Choice(itemID: ItemId($0.0), title: $0.1).value })
    }

    static func table(_ id: NodeId, _ parent: NodeId, rows: Int, _ name: String) -> Op {
        L.node(id, .table, parent, [
            (.items, .list((0..<rows).map { .string("\(name) \($0)") })),
            (.selectionMode, .enumToken(.selectionModeSingle)),
            (.minimumSize, .size(Size(width: 200, height: 160))),
            (.maximumSize, .size(Size(width: 2000, height: 160))),
        ])
    }

    static func page(_ id: NodeId, _ label: String, parent: NodeId = tabs, index: Int? = nil) -> Op {
        .createNode(id: id, nodeType: .column, parentID: parent, childIndex: index, properties: [(.label, .string(label))])
    }

    /// A window with a filter field, the two choice controls, a Tabs of three pages (two with a
    /// table) whose `value` selects the second page, and a Column beside it.
    static func tree() -> [Op] {
        [
            L.node(surface, .surface, nil, [(.label, .string("Process Explorer"))]),
            L.node(root, .column, surface, [L.fill, L.spacing, (.grow, .float64(1))]),
            L.text(NodeId(3), root, "Process Explorer"),
            L.node(filter, .textInput, root, [(.label, .string("Filter"))]),
            L.node(group, .choiceGroup, root, [
                (.label, .string("Mode")), (.items, choices([(1, "Live"), (2, "History")])), (.value, .itemID(ItemId(1))),
            ]),
            L.node(select, .select, root, [
                (.label, .string("Saved view")), (.items, choices([(10, "Default"), (11, "Busy"), (12, "Mine")])),
                (.value, .itemID(ItemId(10))),
            ]),
            L.node(tabs, .tabs, root, [(.label, .string("Tables")), (.value, .itemID(tabsPageItemID(disks)))]),
            page(processes, "Processes"),
            table(processTable, processes, rows: 200, "process"),
            page(disks, "Disks"),
            table(diskTable, disks, rows: 60, "disk"),
            page(network, "Network"),
            L.text(NodeId(220), network, "two interfaces"),
            L.node(aside, .column, root, [(.label, .string("Inspector"))]),
            L.text(NodeId(300), aside, "Selected process"),
            // Takes the spare height, so the window keeps the size it is given.
            L.node(NodeId(31), .spacer, root, [(.grow, .float64(1))]),
        ]
    }

    /// A "Save view" Dialog: a line, a field and the Buttons that carry the two dialog keys.
    static func dialogOps(parent: NodeId = surface, index: Int? = nil, presented: Bool = true) -> [Op] {
        [
            .createNode(id: dialog, nodeType: .dialog, parentID: parent, childIndex: index, properties:
                [(.label, .string("Save view"))] + (presented ? [] : [L.collapsed])),
            L.text(NodeId(71), dialog, "Name the view"),
            L.node(viewName, .textInput, dialog, [(.label, .string("View name"))]),
            L.node(cancel, .button, dialog, [(.label, .string("Cancel")), (.shortcut, .string("escape"))]),
            L.node(save, .button, dialog, [(.label, .string("Save")), (.shortcut, .string("return"))]),
        ]
    }

    static func harness(_ operations: [Op], renderer configure: (LayoutRenderer) -> Void = { _ in }) throws -> L.Harness {
        try L.Harness(operations, size: size, shown: true, renderer: configure)
    }

    static func tabsView(_ h: L.Harness) throws -> SemanticTabsView {
        try #require(try h.view(tabs) as? SemanticTabsView)
    }

    static func controller(_ h: L.Harness) throws -> DialogSheetController {
        let handle = try #require(h.renderer.registry.handle(for: dialog))
        return try #require(h.renderer.controlFactory.dialogController(of: handle))
    }

    /// Waits until a presented sheet has slid into place: its frame holds still for 200 ms.
    static func settleFrame(of sheet: NSWindow) async {
        var frame = sheet.frame, still = 0
        let deadline = Date().addingTimeInterval(3)
        while still < 10, Date() < deadline {
            try? await Task.sleep(for: .milliseconds(20))
            still = sheet.frame == frame ? still + 1 : 0
            frame = sheet.frame
        }
    }

    /// Lets AppKit finish a sheet's attach or detach (an `await`, never a nested run loop).
    static func settle(until done: () -> Bool) async {
        let deadline = Date().addingTimeInterval(3)
        while !done(), Date() < deadline {
            try? await Task.sleep(for: .milliseconds(20))
        }
    }

    // MARK: - Tabs

    @Test
    func tabsPagesAreAddedRemovedReorderedAndMovedAsTheSameViews() async throws {
        let h = try Self.harness(Self.tree())
        defer { h.tearDown() }
        let window = h.window
        let tabsView = try Self.tabsView(h)
        #expect(tabsView.shownPageID == Self.disks, "the server's value selects Disks")
        // The hidden Processes page: a row selected and its table scrolled. The shown Disks page:
        // a row selected and keyboard focus in its table.
        let processTable = try h.tableView(Self.processTable)
        let processScroll = try #require(processTable.enclosingScrollView)
        processTable.selectRowIndexes(IndexSet(integer: 150), byExtendingSelection: false)
        processTable.scrollRowToVisible(150)
        processScroll.reflectScrolledClipView(processScroll.contentView)
        let processOrigin = processScroll.contentView.bounds.origin
        #expect(processOrigin.y > 100, "the hidden page's table is scrolled: \(processOrigin)")
        let diskTable = try h.tableView(Self.diskTable)
        diskTable.selectRowIndexes(IndexSet(integer: 7), byExtendingSelection: false)
        #expect(window.makeFirstResponder(diskTable))
        let interactions = h.interactions.count
        var known = h.views

        func titles() -> [String] {
            (0..<tabsView.strip.segmentCount).map { tabsView.strip.label(forSegment: $0) ?? "" }
        }
        let alerts = NodeId(23), history = NodeId(24)
        let steps: [(String, [Op], [String], Set<NodeId>, Set<NodeId>)] = [
            ("a page added last", [Self.page(alerts, "Alerts"), L.text(NodeId(230), alerts, "no alerts")],
             ["Processes", "Disks", "Network", "Alerts"], [alerts, NodeId(230)], []),
            ("a page added first", [Self.page(history, "History", index: 0), L.text(NodeId(240), history, "recorded")],
             ["History", "Processes", "Disks", "Network", "Alerts"], [history, NodeId(240)], []),
            ("pages reordered", [.reorderChildren(parentID: Self.tabs, newOrder: [Self.disks, Self.processes, history, alerts, Self.network])],
             ["Disks", "Processes", "History", "Alerts", "Network"], [], []),
            ("a page moved among the pages", [.moveNode(id: Self.network, newParentID: Self.tabs, newChildIndex: 0)],
             ["Network", "Disks", "Processes", "History", "Alerts"], [], []),
            ("a page removed", [.deleteNode(id: history)],
             ["Network", "Disks", "Processes", "Alerts"], [], [history, NodeId(240)]),
            ("a page moved out", [.moveNode(id: alerts, newParentID: Self.aside, newChildIndex: nil)],
             ["Network", "Disks", "Processes"], [alerts, NodeId(230)], []),
            ("a column moved in as a page", [.moveNode(id: alerts, newParentID: Self.tabs, newChildIndex: 1)],
             ["Network", "Alerts", "Disks", "Processes"], [alerts, NodeId(230)], []),
        ]
        for (name, operations, expected, rebuilt, deleted) in steps {
            let classifications = try h.commit(operations)
            h.layout()
            #expect(classifications.contains { $0.isStructureAffecting })
            #expect(h.window === window, "\(name): the same window")
            #expect(try Self.tabsView(h) === tabsView, "\(name): the same Tabs view")
            #expect(titles() == expected, "\(name): the tab strip")
            #expect(tabsView.shownPageID == Self.disks, "\(name): the selected page is still the one shown")
            #expect(tabsView.strip.selectedSegment == expected.firstIndex(of: "Disks"))
            // Every page's content is the view it was; only a page that came from, or went to,
            // another parent was mounted again.
            for (id, view) in h.views where !rebuilt.contains(id) {
                #expect(known[id] === view, "\(name): #\(id.value) kept its view")
            }
            for id in rebuilt {
                #expect(known[id] !== h.views[id], "\(name): #\(id.value) was mounted")
            }
            #expect(Set(h.views.keys) == Set(known.keys).union(rebuilt).subtracting(deleted))
            known = h.views
            // The hidden page kept its table's local state; the shown one its focus.
            #expect(tabsView.pageView(for: Self.processes)?.isHidden == true)
            #expect(processTable.selectedRowIndexes == IndexSet(integer: 150), "\(name): the hidden page's selection")
            #expect(processScroll.contentView.bounds.origin == processOrigin, "\(name): the hidden page's scroll position")
            #expect(diskTable.selectedRowIndexes == IndexSet(integer: 7), "\(name): the shown page's selection")
            #expect(window.firstResponder === diskTable, "\(name): keyboard focus stays in the shown page's table")
            #expect(h.interactions.count == interactions, "\(name): nothing is sent")
            try L.expectSameShape(h, size: Self.size, frames: true, name)
            await Task.yield()
        }

        // The selected page itself is deleted: the first page shows, as in a mount.
        try h.commit([.deleteNode(id: Self.disks)])
        h.layout()
        #expect(titles() == ["Network", "Alerts", "Processes"])
        #expect(tabsView.shownPageID == Self.network)
        #expect(try h.view(Self.processTable) === processScroll)
        #expect(processTable.selectedRowIndexes == IndexSet(integer: 150))
        try L.expectSameShape(h, size: Self.size, frames: true, "the selected page deleted")
    }

    @Test
    func aCommitInsideOnePageOrOutsideTheTabsLeavesThePagesAlone() async throws {
        let h = try Self.harness(Self.tree())
        defer { h.tearDown() }
        let window = h.window
        let tabsView = try Self.tabsView(h)
        // The user's own tab choice, which no commit has echoed as `value` yet.
        tabsView.strip.selectedSegment = 0
        tabsView.strip.sendAction(tabsView.strip.action, to: tabsView.strip.target)
        #expect(tabsView.shownPageID == Self.processes)
        #expect(h.interactions == [.selectionChanged(nodeID: Self.tabs, itemID: tabsPageItemID(Self.processes))])
        let processTable = try h.tableView(Self.processTable)
        let processScroll = try #require(processTable.enclosingScrollView)
        processTable.selectRowIndexes(IndexSet(integer: 90), byExtendingSelection: false)
        processTable.scrollRowToVisible(90)
        processScroll.reflectScrolledClipView(processScroll.contentView)
        let origin = processScroll.contentView.bounds.origin
        let pages = [Self.processes, Self.disks, Self.network].map { tabsView.pageView(for: $0) }
        let interactions = h.interactions.count
        var known = h.views
        let diskTableView = known[Self.diskTable]

        let steps: [(String, [Op], Set<NodeId>)] = [
            ("inside a hidden page", [L.text(NodeId(211), Self.disks, "one disk is read-only")], [NodeId(211)]),
            ("inside the shown page", [.createNode(id: NodeId(201), nodeType: .text, parentID: Self.processes, childIndex: 0, properties: [(.text, .string("200 processes"))])], [NodeId(201)]),
            ("outside the Tabs", [L.button(NodeId(301), Self.aside, "Prepare action")], [NodeId(301)]),
            ("a sibling before the Tabs", [.createNode(id: NodeId(7), nodeType: .text, parentID: Self.root, childIndex: 1, properties: [(.text, .string("Live"))])], [NodeId(7)]),
            ("the Tabs moved among its siblings", [.moveNode(id: Self.tabs, newParentID: Self.root, newChildIndex: 0)], []),
            ("a child deleted in a hidden page", [.deleteNode(id: NodeId(211))], []),
        ]
        for (name, operations, created) in steps {
            try h.commit(operations)
            h.layout()
            #expect(h.window === window, "\(name): the same window")
            #expect(try Self.tabsView(h) === tabsView, "\(name): the same Tabs view")
            for (id, view) in h.views where !created.contains(id) {
                #expect(known[id] === view, "\(name): #\(id.value) kept its view")
            }
            known = h.views
            // The same page views, in the same order: no page was taken out and put back.
            #expect([Self.processes, Self.disks, Self.network].map { tabsView.pageView(for: $0) }.elementsEqual(pages, by: ===), "\(name): the same pages")
            #expect(tabsView.shownPageID == Self.processes, "\(name): the user's tab is still the one shown")
            #expect(tabsView.pageView(for: Self.disks)?.isHidden == true && tabsView.pageView(for: Self.network)?.isHidden == true)
            #expect(processTable.selectedRowIndexes == IndexSet(integer: 90), "\(name): the selection")
            #expect(processScroll.contentView.bounds.origin == origin, "\(name): the table's scroll position")
            #expect(h.interactions.count == interactions, "\(name): nothing is sent")
            await Task.yield()
        }
        // Hidden pages' tables were never rebuilt either.
        #expect(try h.view(Self.diskTable) === diskTableView)
    }

    // MARK: - Dialog

    @Test
    func creatingAndDeletingADialogPresentsAndEndsItsSheetWithoutTouchingTheWindow() async throws {
        let h = try Self.harness(Self.tree()) { renderer in
            renderer.controlFactory.textEditingSession.debounceNanoseconds = 60_000_000_000
        }
        defer { h.tearDown() }
        let window = h.window
        let number = window.windowNumber
        // The window's own state: text typed in its filter field, which holds the focus, and a
        // composition in it.
        let filterHandle = try #require(h.renderer.registry.handle(for: Self.filter))
        let filterField = try #require(filterHandle.view as? NSTextField)
        let adapter = try #require(filterHandle.textAdapter)
        #expect(window.makeFirstResponder(filterField))
        let editor = try #require(window.firstResponder as? NSText)
        adapter.compositionOverride = true
        filterField.stringValue = "ss"
        adapter.notifyTextDidChangeForTests()
        let session = h.renderer.controlFactory.textEditingSession
        #expect(session.isComposing(for: Self.filter))
        let before = h.views

        // The Dialog is created as the Surface's first child: no sibling moves for it.
        let classifications = try h.commit(Self.dialogOps(index: 0))
        #expect(classifications.contains { $0.isStructureAffecting })
        let controller = try Self.controller(h)
        await Self.settle { window.attachedSheet != nil }
        #expect(window.attachedSheet === controller.sheet, "the created Dialog's sheet is up on its window")
        #expect(controller.isPresented && controller.parentWindow === window)
        #expect(try h.view(Self.dialog).window === controller.sheet, "its content is in the sheet, not in the window's layout")
        #expect(controller.sheet.frame.width >= DialogSheetController.minimumWidth)
        // Focus is in the dialog: its field.
        let nameField = try #require(try h.view(Self.viewName) as? NSTextField)
        let focused = try #require(controller.sheet.firstResponder)
        #expect(focused === nameField || (focused as? NSText)?.delegate === nameField)

        func expectWindowUntouched(_ when: String) throws {
            #expect(h.window === window && window.windowNumber == number && window.isVisible, "\(when): the same window")
            for (id, view) in before {
                #expect(h.views[id] === view, "\(when): #\(id.value) kept its view")
            }
            #expect(window.firstResponder === editor, "\(when): the window's own first responder")
            #expect(session.isComposing(for: Self.filter) && filterField.stringValue == "ss", "\(when): the text being typed")
            #expect(h.interactions.isEmpty, "\(when): nothing is sent")
        }
        try expectWindowUntouched("created")
        try L.expectSameShape(h, size: Self.size, frames: true, "a Dialog created")

        // Deleting it ends the sheet and nothing else.
        try h.commit([.deleteNode(id: Self.dialog)])
        #expect(!controller.isPresented && !controller.sheet.isVisible, "the deleted Dialog's sheet ended")
        await Self.settle { window.attachedSheet == nil }
        #expect(window.attachedSheet == nil)
        #expect(h.renderer.registry.handle(for: Self.dialog) == nil && h.renderer.registry.handle(for: Self.viewName) == nil)
        try expectWindowUntouched("deleted")
        try L.expectSameShape(h, size: Self.size, frames: true, "the Dialog deleted")

        // A Dialog created collapsed is mounted and not presented; its `visibility` presents it.
        try h.commit([
            .createNode(id: NodeId(80), nodeType: .dialog, parentID: Self.aside, properties: [(.label, .string("Confirm")), L.collapsed]),
            L.button(NodeId(81), NodeId(80), "OK"),
        ])
        let secondHandle = try #require(h.renderer.registry.handle(for: NodeId(80)))
        let second = try #require(h.renderer.controlFactory.dialogController(of: secondHandle))
        #expect(!second.isPresented && window.attachedSheet == nil)
        try expectWindowUntouched("created collapsed")
        try h.commit([.setProperty(id: NodeId(80), property: .visibility, value: .enumToken(.visibilityVisible))])
        await Self.settle { window.attachedSheet != nil }
        #expect(window.attachedSheet === second.sheet)
    }

    @Test
    func aStructuralCommitElsewhereLeavesAPresentedSheetItsTextAndItsFocusAlone() async throws {
        let h = try Self.harness(Self.tree() + Self.dialogOps()) { renderer in
            renderer.controlFactory.textEditingSession.debounceNanoseconds = 60_000_000_000
        }
        defer { h.tearDown() }
        let window = h.window
        let controller = try Self.controller(h)
        await Self.settle { window.attachedSheet != nil }
        #expect(window.attachedSheet === controller.sheet)
        let sheet = controller.sheet
        await Self.settleFrame(of: sheet)
        // Text typed in the sheet's field, not sent yet, with the caret in the middle.
        let handle = try #require(h.renderer.registry.handle(for: Self.viewName))
        let field = try #require(handle.view as? NSTextField)
        #expect(sheet.makeFirstResponder(field))
        let editor = try #require(sheet.firstResponder as? NSText)
        field.stringValue = "busy hosts"
        try #require(handle.textAdapter).notifyTextDidChangeForTests()
        editor.selectedRange = NSRange(location: 4, length: 0)
        let session = h.renderer.controlFactory.textEditingSession
        let sheetFrame = sheet.frame
        let dialogViews = [Self.dialog, NodeId(71), Self.viewName, Self.cancel, Self.save].map { h.views[$0] }

        let steps: [(String, [Op])] = [
            ("a node created", [L.text(NodeId(8), Self.root, "added")]),
            ("a sibling created before the Dialog", [.createNode(id: NodeId(9), nodeType: .text, parentID: Self.surface, childIndex: 0, properties: [(.text, .string("first"))])]),
            ("the window's children reordered", [.reorderChildren(parentID: Self.surface, newOrder: [Self.dialog, Self.root, NodeId(9)])]),
            ("a page added and one moved", [Self.page(NodeId(23), "Alerts"), .moveNode(id: Self.network, newParentID: Self.tabs, newChildIndex: 0)]),
            ("a node moved to another parent", [.moveNode(id: Self.select, newParentID: Self.aside, newChildIndex: nil)]),
            ("nodes deleted", [.deleteNode(id: NodeId(8)), .deleteNode(id: Self.processes)]),
        ]
        for (name, operations) in steps {
            let classifications = try h.commit(operations)
            h.layout()
            #expect(classifications.contains { $0.isStructureAffecting })
            #expect(h.window === window, "\(name): the same window")
            #expect(try Self.controller(h) === controller, "\(name): the same sheet controller")
            #expect(controller.isPresented && controller.parentWindow === window && window.attachedSheet === sheet, "\(name): the sheet is still up")
            #expect(sheet.frame == sheetFrame, "\(name): the sheet did not move or resize")
            #expect([Self.dialog, NodeId(71), Self.viewName, Self.cancel, Self.save].map { h.views[$0] }.elementsEqual(dialogViews, by: ===), "\(name): the sheet's views")
            #expect(sheet.firstResponder === editor, "\(name): the sheet's field is still being edited")
            #expect(editor.selectedRange == NSRange(location: 4, length: 0), "\(name): the caret")
            #expect(field.stringValue == "busy hosts" && session.localValue(for: Self.viewName) == "busy hosts", "\(name): the typed text")
            #expect(h.interactions.isEmpty, "\(name): no TEXT_EDIT is flushed, nothing is sent")
            try L.expectSameShape(h, size: Self.size, name)
            await Task.yield()
        }
    }

    @Test
    func aStructuralCommitInsideAPresentedDialogChangesItsSheetInPlace() async throws {
        let h = try Self.harness(Self.tree() + Self.dialogOps()) { renderer in
            renderer.controlFactory.textEditingSession.debounceNanoseconds = 60_000_000_000
        }
        defer { h.tearDown() }
        let window = h.window
        let controller = try Self.controller(h)
        await Self.settle { window.attachedSheet != nil }
        let sheet = controller.sheet
        await Self.settleFrame(of: sheet)
        let handle = try #require(h.renderer.registry.handle(for: Self.viewName))
        let field = try #require(handle.view as? NSTextField)
        #expect(sheet.makeFirstResponder(field))
        field.stringValue = "busy"
        try #require(handle.textAdapter).notifyTextDidChangeForTests()
        try #require(field.currentEditor()).selectedRange = NSRange(location: 2, length: 0)
        let height = sheet.frame.height
        // AppKit centers a sheet on its window.
        #expect(abs(sheet.frame.midX - window.frame.midX) < 1 && abs(sheet.frame.midY - window.frame.midY) < 1)
        let before = h.views

        // An error line above the field: the field and the Buttons after it are attached again.
        try h.commit([
            .createNode(id: NodeId(75), nodeType: .text, parentID: Self.dialog, childIndex: 1, properties: [
                (.text, .string("A view named \"busy\" exists already. Choose another name.")),
            ]),
            L.text(NodeId(76), Self.dialog, "Views are kept on this host."),
        ])
        h.layout()
        #expect(try Self.controller(h) === controller, "the same sheet controller")
        #expect(controller.isPresented && window.attachedSheet === sheet, "the sheet is still up")
        for (id, view) in before {
            #expect(h.views[id] === view, "#\(id.value) kept its view")
        }
        #expect(try h.view(NodeId(75)).window === sheet)
        #expect(field.currentEditor() != nil && sheet.firstResponder === field.currentEditor(), "the field is being edited again")
        #expect(field.currentEditor()?.selectedRange == NSRange(location: 2, length: 0), "the caret is where it was")
        #expect(field.stringValue == "busy" && h.interactions.isEmpty)
        // The sheet grew for its two new lines and is still centered on its window.
        #expect(sheet.frame.height > height + 30, "the sheet fits its new content: \(sheet.frame.height), was \(height)")
        #expect(abs(sheet.frame.midX - window.frame.midX) < 1 && abs(sheet.frame.midY - window.frame.midY) < 1,
                "sheet \(sheet.frame) on window \(window.frame)")
        try L.expectSameShape(h, size: Self.size, frames: true, "two lines created in the Dialog")

        // And shrinks back when they go.
        try h.commit([.deleteNode(id: NodeId(75)), .deleteNode(id: NodeId(76))])
        h.layout()
        #expect(controller.isPresented && abs(sheet.frame.height - height) < 0.5, "\(sheet.frame.height), was \(height)")
        try L.expectSameShape(h, size: Self.size, frames: true, "the lines deleted")
    }

    // MARK: - ChoiceGroup and Select

    @Test
    func aScrollInAPresentedSheetKeepsWhatItShowsAcrossACommit() async throws {
        let dialog = NodeId(70), scroll = NodeId(71), column = NodeId(72)
        func line(_ index: Int) -> NodeId { NodeId(UInt64(100 + index)) }
        var ops: [L.Op] = [
            L.node(L.surface, .surface, nil),
            L.node(dialog, .dialog, L.surface, [(.label, .string("Details"))]),
            // A fixed size: nothing below resizes the Scroll, so only the commit's own capture
            // can keep its place.
            L.node(scroll, .scroll, dialog, [
                (.minimumSize, .size(Size(width: 320, height: 200))),
                (.maximumSize, .size(Size(width: 320, height: 200))),
            ]),
            L.node(column, .column, scroll),
        ]
        for index in 0..<40 {
            ops.append(L.node(line(index), .text, column, [(.text, .string("line \(index)"))]))
        }
        let h = try L.Harness(ops, size: L.compact, shown: true)
        defer { h.tearDown() }
        let window = h.window
        await Self.settle { window.attachedSheet != nil }
        h.layout()
        let sheetScroll = try h.scroll(scroll)
        #expect(sheetScroll.window === window.attachedSheet)
        let shown = try h.view(line(30))
        L.userScroll(sheetScroll, placing: shown, at: 12)
        h.layout()
        #expect(abs(L.offset(of: shown, in: sheetScroll) - 12) < 1)
        let size = sheetScroll.frame.size

        // Ten lines above what is shown collapse: the line that was 12 pt below the top stays.
        try h.commit((0..<10).map {
            .setProperty(id: line($0), property: .visibility, value: .enumToken(.visibilityCollapsed))
        })
        h.layout()
        #expect(sheetScroll.frame.size == size, "the Scroll itself did not resize")
        #expect(abs(L.offset(of: shown, in: sheetScroll) - 12) < 1,
                "line 30 is \(L.offset(of: shown, in: sheetScroll)) pt below the sheet Scroll's top, was 12")
        // The same for a structural commit above it.
        try h.commit([.deleteNode(id: line(12)), .deleteNode(id: line(13))])
        h.layout()
        #expect(abs(L.offset(of: shown, in: sheetScroll) - 12) < 1)
    }

    @Test
    func aScrollThatChangesPlaceAmongItsSiblingsKeepsWhatItShows() async throws {
        let stack = NodeId(80), first = NodeId(81), second = NodeId(82)
        func line(_ scroll: NodeId, _ index: Int) -> NodeId { NodeId(scroll.value * 100 + UInt64(index)) }
        let fixed: [(PropertyRef, Value)] = [
            (.minimumSize, .size(Size(width: 320, height: 160))),
            (.maximumSize, .size(Size(width: 320, height: 160))),
        ]
        var ops: [L.Op] = [L.node(L.surface, .surface, nil), L.node(stack, .column, L.surface)]
        for scroll in [first, second] {
            let column = NodeId(scroll.value + 10)
            ops += [L.node(scroll, .scroll, stack, fixed), L.node(column, .column, scroll)]
            for index in 0..<40 {
                ops.append(L.node(line(scroll, index), .text, column, [(.text, .string("line \(index)"))]))
            }
        }
        let h = try L.Harness(ops, size: NSSize(width: 640, height: 480))
        defer { h.tearDown() }
        let scrollView = try h.scroll(second)
        let other = try h.scroll(first)
        let shown = try h.view(line(second, 30))
        let otherShown = try h.view(line(first, 20))
        L.userScroll(scrollView, placing: shown, at: 12)
        L.userScroll(other, placing: otherShown, at: 8)
        h.layout()
        let size = scrollView.frame.size

        // One commit moves the second Scroll before the first (its view is taken out and put
        // back), deletes two lines above what it shows and collapses ten lines above what each
        // shows: structure and properties both move the content under the same offset.
        var commit: [L.Op] = [
            .moveNode(id: second, newParentID: stack, newChildIndex: 0),
            .deleteNode(id: line(second, 14)), .deleteNode(id: line(second, 15)),
        ]
        for scroll in [first, second] {
            commit += (0..<10).map {
                .setProperty(id: line(scroll, $0), property: .visibility, value: .enumToken(.visibilityCollapsed))
            }
        }
        let classifications = try h.commit(commit)
        #expect(classifications.contains { $0.isStructureAffecting })
        h.layout()
        #expect(try h.scroll(second) === scrollView && h.scroll(first) === other, "the same views, in place")
        #expect(scrollView.frame.minY > other.frame.minY || scrollView.frame.maxY > other.frame.maxY,
                "the second Scroll is now above the first")
        #expect(scrollView.frame.size == size, "the Scroll itself did not resize")
        #expect(abs(L.offset(of: shown, in: scrollView) - 12) < 1,
                "line 30 is \(L.offset(of: shown, in: scrollView)) pt below the moved Scroll's top, was 12")
        #expect(abs(L.offset(of: otherShown, in: other) - 8) < 1)

        // A later commit that moves nothing leaves it there.
        try h.commit([.setProperty(id: line(first, 39), property: .text, value: .string("last"))])
        h.layout()
        #expect(abs(L.offset(of: shown, in: scrollView) - 12) < 1)
    }

    /// A Scroll that holds Tabs anchors on a control inside the shown page, not on the page area,
    /// whose own top does not move when content inside the page goes.
    @Test
    func aScrollAroundTabsKeepsWhatTheShownPageShows() async throws {
        let scroll = NodeId(20), column = NodeId(21), tabs = NodeId(22), shownPage = NodeId(23)
        func line(_ page: NodeId, _ index: Int) -> NodeId { NodeId(page.value * 100 + UInt64(index)) }
        var ops: [L.Op] = [
            L.node(Self.surface, .surface, nil),
            L.node(scroll, .scroll, Self.surface),
            L.node(column, .column, scroll),
            L.node(tabs, .tabs, column),
            Self.page(shownPage, "Shown", parent: tabs),
        ]
        for index in 0..<60 {
            ops.append(L.node(line(shownPage, index), .text, shownPage, [(.text, .string("line \(index)"))]))
        }
        let h = try L.Harness(ops, size: NSSize(width: 640, height: 300))
        defer { h.tearDown() }
        let scrollView = try h.scroll(scroll)
        let shown = try h.view(line(shownPage, 40))
        L.userScroll(scrollView, placing: shown, at: 12)
        h.layout()
        #expect(abs(L.offset(of: shown, in: scrollView) - 12) < 1)

        // Two lines above are deleted and ten are collapsed, all inside the shown page.
        try h.commit([.deleteNode(id: line(shownPage, 14)), .deleteNode(id: line(shownPage, 15))]
            + (0..<10).map {
                .setProperty(id: line(shownPage, $0), property: .visibility, value: .enumToken(.visibilityCollapsed))
            })
        h.layout()
        #expect(abs(L.offset(of: shown, in: scrollView) - 12) < 1,
                "line 40 is \(L.offset(of: shown, in: scrollView)) pt below the Scroll's top, was 12")
    }

    @Test
    func choiceControlsAreTheSameViewsWithTheUsersChoiceAcrossStructuralCommits() throws {
        let h = try Self.harness(Self.tree())
        defer { h.tearDown() }
        let groupView = try #require(try h.view(Self.group) as? SemanticChoiceGroupView)
        let selectView = try #require(try h.view(Self.select) as? SemanticSelectButton)
        let segments = try #require(groupView.segmentedControl)
        // The user's choices, which no commit has echoed as `value` yet.
        segments.selectedSegment = 1
        segments.sendAction(segments.action, to: segments.target)
        selectView.selectItem(at: 2)
        selectView.sendAction(selectView.action, to: selectView.target)
        #expect(h.interactions == [
            .selectionChanged(nodeID: Self.group, itemID: 2), .selectionChanged(nodeID: Self.select, itemID: 12),
        ])

        for (name, operations) in [
            ("a node created elsewhere", [L.text(NodeId(8), Self.aside, "added")]),
            ("a sibling created before them", [.createNode(id: NodeId(9), nodeType: .text, parentID: Self.root, childIndex: 0, properties: [(.text, .string("first"))])]),
            ("the two swapped", [.moveNode(id: Self.select, newParentID: Self.root, newChildIndex: 3)]),
            ("their siblings reordered", [.reorderChildren(parentID: Self.root, newOrder: [Self.tabs, Self.aside, NodeId(31), Self.group, Self.select, NodeId(9), NodeId(3), Self.filter])]),
            ("a sibling deleted", [.deleteNode(id: NodeId(9))]),
        ] as [(String, [Op])] {
            try h.commit(operations)
            h.layout()
            #expect(try h.view(Self.group) === groupView, "\(name): the same ChoiceGroup view")
            #expect(groupView.segmentedControl === segments)
            #expect(try h.view(Self.select) === selectView, "\(name): the same Select view")
            #expect(segments.selectedSegment == 1 && groupView.selectedID == 2, "\(name): the user's choice")
            #expect(selectView.indexOfSelectedItem == 2, "\(name): the user's selection")
            #expect(h.interactions.count == 2, "\(name): nothing is sent")
        }
        // Their choices still change in place, and a structural commit may carry the change.
        try h.commit([
            L.text(NodeId(11), Self.root, "sorted"),
            .batch(id: Self.group, properties: [(.items, Self.choices([(5, "CPU"), (6, "Memory"), (7, "Disk")])), (.value, .itemID(ItemId(7)))]),
        ])
        #expect(try h.view(Self.group) === groupView)
        #expect(segments.segmentCount == 3 && segments.selectedSegment == 2)
        try L.expectSameShape(h, size: Self.size, "after the commits")
    }
}
