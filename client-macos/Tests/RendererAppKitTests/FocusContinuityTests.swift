//
// FocusContinuityTests.swift
// RendererAppKitTests
//
// PX-073-G12 (§18, §22.5, §22.6, §22.8): keyboard focus across a stale session, a resume and a
// replacement, and the order Tab visits a window's controls in. Real windows of a shown renderer;
// AppKit gives a window that is ordered in its first text field, which is what the user was left
// in before.
//
//  - After a remount (a resume's or a replacement's snapshot, with the empty tree between) the
//    focus is in the control that had it, a text editor with its text and its selection.
//  - A control that is gone, or not shown or not enabled any more, leaves the focus to the
//    window's main collection: the first shown one with a selection, else the first shown one.
//    A text field the user was not in never gets it.
//  - A control a stale session holds back gets the focus back once the session is live, through a
//    remount too, unless the user moved the focus meanwhile.
//  - The same node id with another type of control behind it is not the control that had it.
//  - A rebuilt window is key only when the one it replaces was; no window takes the keyboard from
//    another session's.
//  - A Dialog's sheet keeps its own focus while it is up.
//  - Another renderer of the same saved connection takes the focus over.
//  - No scroller takes the focus; a Tabs' strip comes before its page.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct FocusContinuityTests {
    typealias Op = SemanticModel.Operation
    nonisolated static let surface = NodeId(1)
    nonisolated static let filter = NodeId(12), pause = NodeId(11), overview = NodeId(20)
    nonisolated static let find = NodeId(4), note = NodeId(8), go = NodeId(3), tabs = NodeId(30), page = NodeId(31), choice = NodeId(33)
    nonisolated static let table = NodeId(5)
    /// The one AppKit chooses by itself.
    nonisolated static let firstField = NodeId(7)
    nonisolated static let dialog = NodeId(40), dialogName = NodeId(41), dialogOther = NodeId(43), dialogList = NodeId(42)

    static func items(_ count: Int) -> (PropertyRef, Value) {
        (.items, .list((0..<count).map { .list([.string("row \($0)"), .string("x")]) }))
    }

    /// A toolbar with a search field, a row with a button and two text fields before the
    /// collections, an unselected table and the main one after it, a Tabs and a Dialog.
    static func tree(dialogShown: Bool = false) -> [Op] {
        let columns: (PropertyRef, Value) = (.columns, .list([.string("Name"), .string("State")]))
        return [
            // Wide enough for every toolbar item to be in the window.
            .createNode(id: surface, nodeType: .surface, properties: [
                (.label, .string("Window")), (.preferredSize, .size(Size(width: 900, height: 700))),
            ]),
            .createNode(id: 10, nodeType: .toolbar, parentID: surface),
            .createNode(id: pause, nodeType: .button, parentID: 10, properties: [(.label, .string("Pause"))]),
            .createNode(id: filter, nodeType: .textInput, parentID: 10, properties: [
                (.label, .string("Filter")), (.role, .enumToken(.inputRoleSearch)), (.value, .string("rdash")),
            ]),
            .createNode(id: 2, nodeType: .row, parentID: surface),
            .createNode(id: go, nodeType: .button, parentID: 2, properties: [(.label, .string("Go"))]),
            .createNode(id: firstField, nodeType: .textInput, parentID: 2, properties: [(.label, .string("Interval")), (.value, .string("1000"))]),
            .createNode(id: find, nodeType: .textInput, parentID: 2, properties: [(.label, .string("Find")), (.value, .string("worker"))]),
            .createNode(id: note, nodeType: .textArea, parentID: surface, properties: [(.label, .string("Note")), (.value, .string("some text"))]),
            .createNode(id: overview, nodeType: .table, parentID: surface, properties: [columns, items(2)]),
            .createModel(id: 50, modelType: .table, itemCount: 0),
            .modelInsert(id: 50, index: 0, items: (0..<40).map {
                ModelItem(itemID: ItemId($0 + 1), value: .list([.string("process \($0)"), .string("running")]))
            }),
            .createNode(id: table, nodeType: .table, parentID: surface, properties: [
                columns, (.modelRef, .unsignedInt(50)), (.selectionMode, .enumToken(.selectionModeSingle)),
            ]),
            .createNode(id: tabs, nodeType: .tabs, parentID: surface),
            .createNode(id: page, nodeType: .column, parentID: tabs, properties: [(.label, .string("First"))]),
            .createNode(id: choice, nodeType: .choiceGroup, parentID: page, properties: [
                (.label, .string("Mode")), (.items, ChoiceDialogTabsRenderingTests.choices([(1, "Live"), (2, "History")])),
            ]),
            .createNode(id: dialog, nodeType: .dialog, parentID: surface, properties: [
                (.label, .string("Sheet")), (.visibility, .enumToken(dialogShown ? .visibilityVisible : .visibilityHidden)),
            ]),
            .createNode(id: dialogOther, nodeType: .textInput, parentID: dialog, properties: [(.label, .string("Other")), (.value, .string("other"))]),
            .createNode(id: dialogName, nodeType: .textInput, parentID: dialog, properties: [(.label, .string("Name")), (.value, .string("view name"))]),
        ]
    }

    @MainActor
    final class Harness {
        var renderer: LayoutRenderer
        var store = SemanticStore()

        init(_ operations: [Op] = FocusContinuityTests.tree()) throws {
            renderer = LayoutRenderer(menuBar: ServerMenuBar())
            for op in operations { try op.apply(to: &store) }
            try renderer.mount(store: store)
            renderer.showWindows()
        }

        func window(_ owner: NodeId = surface) -> NSWindow {
            let handle = renderer.registry.handle(for: owner)!
            return handle.window ?? (handle.modelAdapter as! DialogSheetController).sheet
        }

        func handle(_ id: NodeId) -> RenderHandle { renderer.registry.handle(for: id)! }

        /// As a click or Tab gives it.
        func focus(_ id: NodeId, in owner: NodeId = surface) -> Bool {
            window(owner).contentView?.superview?.layoutSubtreeIfNeeded()
            return window(owner).makeFirstResponder(LayoutRenderer.focusView(of: handle(id)))
        }

        /// The node with the focus, and a text editor's text and selection.
        func focused(in owner: NodeId = surface) -> (node: NodeId?, text: String?, selection: NSRange?) {
            let editor = window(owner).firstResponder as? NSText
            return (renderer.currentFocus[owner]?.nodeID, editor?.string, editor?.selectedRange)
        }

        func select(row: Int) {
            (LayoutRenderer.focusView(of: handle(table)) as! NSTableView).selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        }

        /// The transport is lost, and later the session is live again.
        func cut() { renderer.setSessionWindowStatus("disconnected (stale)") }
        func live() { renderer.setSessionWindowStatus(nil) }

        /// A resume's snapshot of the same session.
        func resume() throws { try renderer.mount(store: store, preserveLocalText: true) }

        /// Another incarnation: the old replica goes, then the new one's snapshot arrives.
        func replace(with changes: [Op] = []) throws {
            var next = store
            for op in changes { try op.apply(to: &next) }
            try replace(by: next)
        }

        func replace(by next: SemanticStore) throws {
            try renderer.mount(store: SemanticStore())
            store = next
            try renderer.mount(store: store)
        }

        func close() {
            renderer.dismissDialogs(of: renderer.registry.allHandles)
            for handle in renderer.registry.surfaceHandles { handle.window?.close() }
        }
    }

    nonisolated enum Continuity: CaseIterable, Sendable { case resume, replacement }
    /// Each node through a resume, and the first through a replacement too: what differs between
    /// the two is the empty tree between, whatever had the focus.
    nonisolated static func each(_ nodes: [NodeId]) -> [(Continuity, NodeId)] {
        [(.replacement, nodes[0])] + nodes.map { (.resume, $0) }
    }

    static func reconnect(_ harness: Harness, _ how: Continuity, with changes: [Op] = []) throws {
        harness.cut()
        switch how {
        case .resume:
            for op in changes { try op.apply(to: &harness.store) }
            try harness.resume()
        case .replacement:
            harness.renderer.setSessionWindowStatus("session replaced — rebuilding")
            try harness.replace(with: changes)
        }
        harness.live()
    }

    // MARK: - The control that had it

    @Test(arguments: each([table, go, pause, tabs, choice]))
    func theFocusReturnsToItsControl(how: Continuity, node: NodeId) throws {
        let harness = try Harness()
        defer { harness.close() }
        harness.select(row: 4)
        #expect(harness.focus(node) && harness.focused().node == node)
        let before = harness.window()
        try Self.reconnect(harness, how)
        #expect(harness.window() !== before, "the window was rebuilt")
        #expect(harness.focused().node == node, "\(String(describing: harness.focused()))")
        if node == Self.table {
            // And again: what was given back is noted anew.
            try Self.reconnect(harness, how)
            #expect(harness.focused().node == node)
        }
    }

    @Test(arguments: each([firstField, find, filter, note]))
    func aTextEditorComesBackWithItsTextAndSelection(how: Continuity, node: NodeId) throws {
        let harness = try Harness()
        defer { harness.close() }
        #expect(harness.focus(node))
        let editor = try #require(harness.window().firstResponder as? NSText)
        editor.selectedRange = NSRange(location: 1, length: 3)
        let text = editor.string
        try Self.reconnect(harness, how)
        let focused = harness.focused()
        #expect(focused.node == node && focused.text == text, "\(focused)")
        #expect(focused.selection == NSRange(location: 1, length: 3), "\(focused)")
    }

    /// What is typed and not yet acknowledged stays, with the caret in it (§22.6).
    @Test
    func textBeingTypedStaysUnderItsCaretThroughAResume() throws {
        let harness = try Harness()
        defer { harness.close() }
        #expect(harness.focus(Self.find))
        let editor = try #require(harness.window().firstResponder as? NSTextView)
        editor.selectedRange = NSRange(location: 6, length: 0)
        editor.insertText("-7", replacementRange: editor.selectedRange)
        editor.selectedRange = NSRange(location: 3, length: 0)
        harness.cut()
        #expect(harness.window().firstResponder === editor, "a field that stays editable while stale is not touched")
        try harness.resume()
        harness.live()
        let focused = harness.focused()
        #expect(focused.node == Self.find && focused.text == "worker-7" && focused.selection == NSRange(location: 3, length: 0), "\(focused)")
    }

    // MARK: - The main collection

    @Test(arguments: [(Continuity.resume, true), (.resume, false), (.replacement, true)])
    func aControlThatIsGoneLeavesTheFocusToTheMainCollection(how: Continuity, selected: Bool) throws {
        let changes: [(NodeId, [Op])] = [
            (Self.find, [.deleteNode(id: Self.find)]),
            (Self.find, [.setProperty(id: Self.find, property: .visibility, value: .enumToken(.visibilityHidden))]),
            (Self.find, [.setProperty(id: 2, property: .visibility, value: .enumToken(.visibilityCollapsed))]),
            (Self.go, [.setProperty(id: Self.go, property: .enabled, value: .bool(false))]),
            (Self.filter, [.deleteNode(id: 10)]),
        ]
        // Every way to be gone once, and one way through the other combinations.
        for (node, change) in how == .resume && selected ? changes[...] : changes.prefix(1) {
            let harness = try Harness()
            defer { harness.close() }
            #expect(harness.focus(node))
            // Selected by the server, as a selection that survives a replacement is.
            let selection = Op.setProperty(id: Self.table, property: .value, value: .itemID(ItemId(5)))
            try Self.reconnect(harness, how, with: change + (selected ? [selection] : []))
            // The one with a selection, though another collection comes first.
            #expect(harness.focused().node == (selected ? Self.table : Self.overview), "#\(node.value): \(harness.focused())")
        }
    }

    /// A window in which nothing had the focus, and one without a collection: no text field
    /// gets it.
    @Test(arguments: Continuity.allCases)
    func noTextFieldIsChosenForTheUser(how: Continuity) throws {
        let harness = try Harness()
        defer { harness.close() }
        harness.window().makeFirstResponder(nil)
        try Self.reconnect(harness, how)
        #expect(harness.focused().node == Self.overview, "\(harness.focused())")

        let form = try Harness([
            .createNode(id: Self.surface, nodeType: .surface),
            .createNode(id: Self.find, nodeType: .textInput, parentID: Self.surface, properties: [(.value, .string("a"))]),
            .createNode(id: Self.go, nodeType: .button, parentID: Self.surface, properties: [(.label, .string("Go"))]),
        ])
        defer { form.close() }
        #expect(form.focus(Self.go))
        try Self.reconnect(form, how, with: [.deleteNode(id: Self.go)])
        #expect(form.focused().node == nil && form.focused().text == nil, "\(form.focused())")
    }

    /// A window that opens for the first time is AppKit's to focus, as before.
    @Test
    func aFirstWindowIsLeftToAppKit() throws {
        let harness = try Harness()
        defer { harness.close() }
        #expect(harness.renderer.focusMemory.isEmpty)
        #expect(harness.focused().node != Self.table && harness.focused().node != Self.overview)
    }

    // MARK: - While the session is stale

    @Test(arguments: [filter, go])
    func aControlTheStaleSessionHoldsBackGetsTheFocusBackWhenItIsLive(node: NodeId) throws {
        let harness = try Harness()
        defer { harness.close() }
        harness.select(row: 4)
        #expect(harness.focus(node))
        if node == Self.filter { (harness.window().firstResponder as? NSText)?.selectedRange = NSRange(location: 2, length: 0) }
        harness.cut()
        #expect(harness.focused().node == Self.table, "meanwhile: \(harness.focused())")
        // Resumed without a snapshot: the same window.
        harness.renderer.setSessionWindowStatus("connecting (stale)")
        harness.live()
        #expect(harness.focused().node == node, "\(harness.focused())")
        if node == Self.filter { #expect(harness.focused().selection == NSRange(location: 2, length: 0)) }
        // Moved by the user while stale: theirs stays, through a remount as well.
        for remounts in [false, true] {
            #expect(harness.focus(node))
            harness.cut()
            #expect(harness.focus(Self.find))
            if remounts { try harness.resume() }
            harness.live()
            #expect(harness.focused().node == Self.find, "\(harness.focused())")
        }
        // Moved away and back to where the focus was put: that is a choice too.
        for remounts in [false, true] {
            #expect(harness.focus(node))
            harness.cut()
            #expect(harness.focused().node == Self.table)
            #expect(harness.focus(Self.find) && harness.focus(Self.table))
            if remounts { try harness.resume() }
            harness.live()
            #expect(harness.focused().node == Self.table, "\(harness.focused())")
        }
    }

    /// A commit that takes the control with the focus out of the window moves the focus itself.
    @Test
    func aCommitWhileStaleIsNoMoveOfTheUsers() throws {
        let harness = try Harness()
        defer { harness.close() }
        #expect(harness.focus(Self.go))
        harness.cut()
        #expect(harness.focused().node == Self.overview)
        var next = harness.store
        let gone = [Op.deleteNode(id: Self.overview)]
        try next.apply(gone)
        try harness.renderer.apply(transaction: Transaction(baseRevision: harness.store.revision, operations: gone), newStore: next)
        harness.store = next
        harness.live()
        #expect(harness.focused().node == Self.go, "\(harness.focused())")
    }

    /// The transport is live while a replaced session's tree goes, and only then is it said to be
    /// replaced: a window in which nothing had the focus still does not end up in a text field.
    @Test
    func aWindowWithoutAFocusIsRememberedThroughALiveReplacement() throws {
        let harness = try Harness()
        defer { harness.close() }
        harness.window().makeFirstResponder(nil)
        try harness.renderer.mount(store: SemanticStore())
        harness.renderer.setSessionWindowStatus("session replaced — rebuilding")
        try harness.renderer.mount(store: harness.store)
        harness.live()
        #expect(harness.focused().node == Self.overview, "\(harness.focused())")
    }

    /// A node id is one node's only within a session (§6.2): another incarnation may give a
    /// button's to a text field, or an editable text's to one that is read only.
    @Test
    func anotherControlUnderTheSameNodeIDIsNotFocused() throws {
        func other(_ changed: NodeId, _ node: (TypeRef, [(PropertyRef, Value)])) throws -> SemanticStore {
            var store = SemanticStore()
            for op in Self.tree() {
                if case let .createNode(id, _, parent, _, _) = op, id == changed {
                    try store.createNode(id: id, nodeType: node.0, parentID: parent, properties: node.1)
                } else {
                    try op.apply(to: &store)
                }
            }
            return store
        }
        for (node, successor) in [
            (Self.go, try other(Self.go, (.textInput, [(.value, .string("a field"))]))),
            (Self.go, try other(Self.go, (.toggle, [(.label, .string("Go"))]))),
            (Self.note, try other(Self.note, (.textArea, [(.value, .string("some text")), (.readOnly, .bool(true))]))),
        ] {
            let harness = try Harness()
            defer { harness.close() }
            #expect(harness.focus(node))
            harness.cut()
            try harness.replace(by: successor)
            harness.live()
            #expect(harness.focused().node == Self.overview, "#\(node.value): \(harness.focused())")
        }
    }

    // MARK: - Which window is key

    /// What the renderers of one application do to its key window, without a real one: a test host
    /// has none.
    @MainActor
    final class Desktop {
        var key: NSWindow?
        /// The window that is key once the key one closes.
        var next: NSWindow?
        /// Each window presented, by the renderer's surface, and whether as key.
        var presented: [(node: NodeId, asKey: Bool)] = []

        func adopt(_ renderer: LayoutRenderer) {
            // A session's window that is closed is key no more: AppKit makes another one key.
            renderer.keyWindow = { [weak self] in
                guard let key = self?.key, key.isVisible || !(key.contentView is SurfaceContentView) else { return self?.next }
                return key
            }
            renderer.presentWindow = { [weak self, weak renderer] window, asKey in
                SurfacePresentation.concealed.present(window)
                if asKey { self?.key = window }
                let node = renderer?.registry.surfaceHandles.first { $0.window === window }?.nodeID
                if let node { self?.presented.append((node, asKey)) }
            }
        }

        func keyed() -> [NodeId] {
            defer { presented = [] }
            return presented.filter(\.asKey).map(\.node)
        }
    }

    static func session(_ desktop: Desktop, surfaces: [NodeId] = [1, 2]) throws -> (LayoutRenderer, SemanticStore) {
        var store = SemanticStore()
        for id in surfaces {
            try store.createNode(id: id, nodeType: .surface)
            try store.createNode(id: NodeId(id.value + 10), nodeType: .textInput, parentID: id)
        }
        let renderer = LayoutRenderer(menuBar: ServerMenuBar())
        desktop.adopt(renderer)
        try renderer.mount(store: store)
        renderer.showWindows()
        return (renderer, store)
    }

    @Test
    func aRebuiltWindowIsKeyOnlyWhenItsPredecessorWas() throws {
        let desktop = Desktop()
        let (a, store) = try Self.session(desktop)
        defer { for handle in a.registry.surfaceHandles { handle.window?.close() } }
        func window(_ renderer: LayoutRenderer, _ id: NodeId) -> NSWindow { renderer.registry.handle(for: id)!.window! }
        #expect(desktop.keyed() == [1], "one of the windows that open together")
        // As the session controller renders a snapshot: a mount, then its windows shown.
        func rebuild(_ renderer: LayoutRenderer, emptyFirst: Bool = false, betweenTrees: () -> Void = {}) throws {
            if emptyFirst {
                try renderer.mount(store: SemanticStore())
                betweenTrees()
            }
            try renderer.mount(store: store)
            renderer.showWindows()
        }
        for key in [NodeId(2), 1] {
            for emptyFirst in [false, true] {
                desktop.key = window(a, key)
                try rebuild(a, emptyFirst: emptyFirst)
                #expect(desktop.keyed() == [key], "the one that was, not the last: \(key), \(emptyFirst)")
                #expect(desktop.key === window(a, key))
            }
        }
        // Another session's window, where the user is typing, keeps the keyboard.
        let (b, _) = try Self.session(desktop, surfaces: [1])
        defer { for handle in b.registry.surfaceHandles { handle.window?.close() } }
        #expect(desktop.keyed().isEmpty, "nor does a first window take it from one")
        for typing in [window(b, 1), NSWindow()] {
            typing.isReleasedWhenClosed = false
            desktop.key = typing
            for emptyFirst in [false, true] { try rebuild(a, emptyFirst: emptyFirst) }
            #expect(desktop.keyed().isEmpty && desktop.key === typing)
        }
        // The user goes to another window between the two trees.
        desktop.key = window(a, 1)
        try rebuild(a, emptyFirst: true) { desktop.key = window(b, 1) }
        #expect(desktop.keyed().isEmpty && desktop.key === window(b, 1))
        // That AppKit makes the other session's window key meanwhile is not the user's doing;
        // going on from there is.
        desktop.next = window(b, 1)
        for emptyFirst in [false, true] {
            desktop.key = window(a, 1)
            try rebuild(a, emptyFirst: emptyFirst)
            #expect(desktop.keyed() == [1])
        }
        let elsewhere = NSWindow()
        elsewhere.isReleasedWhenClosed = false
        try rebuild(a, emptyFirst: true) { desktop.key = elsewhere }
        #expect(desktop.keyed().isEmpty && desktop.key === elsewhere)
        desktop.next = nil
        // The next tree has one more window, first: the key one is still the one to get it back.
        desktop.key = nil
        let (c, _) = try Self.session(desktop, surfaces: [2])
        defer { for handle in c.registry.surfaceHandles { handle.window?.close() } }
        #expect(desktop.keyed() == [2])
        try c.mount(store: store)
        c.showWindows()
        #expect(desktop.keyed() == [2])
        // Asked for, the session comes to the front, one window as key.
        a.bringWindowsToFront()
        #expect(desktop.keyed().count == 1)
    }

    // MARK: - Sheets, and another renderer

    @Test
    func aSheetKeepsItsOwnFocusWhileItIsUp() throws {
        let harness = try Harness(Self.tree(dialogShown: true))
        defer { harness.close() }
        harness.select(row: 4)
        #expect(harness.focus(Self.table))
        #expect(harness.focus(Self.dialogName, in: Self.dialog))
        try Self.reconnect(harness, .replacement)
        #expect(harness.focused(in: Self.dialog).node == Self.dialogName, "\(harness.focused(in: Self.dialog))")
        #expect(harness.focused().node == Self.table, "the window under it: \(harness.focused())")
        // The sheet is not up any more: the window has its own focus, nothing of the sheet's.
        try Self.reconnect(harness, .resume, with: [.setProperty(id: Self.dialog, property: .visibility, value: .enumToken(.visibilityHidden))])
        #expect(harness.window().attachedSheet == nil && harness.focused().node == Self.table)
        #expect(harness.renderer.focusMemory.isEmpty, "\(harness.renderer.focusMemory)")
    }

    @Test
    func anotherRendererOfTheConnectionTakesTheFocusOver() throws {
        let harness = try Harness()
        defer { harness.close() }
        for closesFirst in [false, true] {
            harness.select(row: 4)
            #expect(harness.focus(Self.filter))
            harness.cut()
            #expect(harness.focused().node == Self.table)
            let previous = harness.renderer
            // The connection manager closes the emptied context's windows, then hands them over.
            if closesFirst {
                previous.setSessionWindowStatus(nil)
                try previous.mount(store: SemanticStore())
            }
            let presentation = previous.localWindowPresentation
            #expect(presentation.focus[Self.surface]?.nodeID == Self.filter, "not its stand-in")
            for handle in previous.registry.surfaceHandles { handle.window?.close() }
            harness.renderer = LayoutRenderer(menuBar: ServerMenuBar())
            harness.renderer.adoptLocalWindowPresentation(presentation)
            harness.renderer.setSessionWindowStatus("connecting (stale)")
            try harness.renderer.mount(store: harness.store)
            harness.renderer.showWindows()
            harness.live()
            #expect(harness.focused().node == Self.filter, "\(harness.focused())")
        }
    }

    /// A replaced attempt that loses its replica before the snapshot goes on in a new renderer
    /// (`ConnectionManager.beginAttempt`): the window AppKit made key when the old one closed
    /// does not keep the keyboard, a window the user went to does.
    @Test
    func aNewRendererTakesTheKeyWindowBackUnlessTheUserWentElsewhere() throws {
        for userWent in [false, true] {
            let desktop = Desktop()
            let (a, store) = try Self.session(desktop, surfaces: [1])
            let (b, _) = try Self.session(desktop, surfaces: [1])
            let successor = LayoutRenderer(menuBar: ServerMenuBar())
            defer { for renderer in [a, b, successor] { for handle in renderer.registry.surfaceHandles { handle.window?.close() } } }
            let other = b.registry.handle(for: 1)!.window!
            desktop.key = a.registry.handle(for: 1)!.window
            desktop.next = other
            try a.mount(store: SemanticStore())
            let elsewhere = NSWindow()
            elsewhere.isReleasedWhenClosed = false
            if userWent { desktop.key = elsewhere }
            desktop.adopt(successor)
            successor.adoptLocalWindowPresentation(a.localWindowPresentation)
            _ = desktop.keyed()
            try successor.mount(store: store)
            successor.showWindows()
            #expect(desktop.keyed() == (userWent ? [] : [1]), "the user went elsewhere: \(userWent)")
        }
    }

    // MARK: - The order of the stops

    /// What Tab stops at with keyboard navigation for all controls on: AppKit asks each view of
    /// the key-view loop whether it takes the focus. (That system setting cannot be turned on for
    /// a test, so the answers are read from the views.)
    static func stops(from start: NSView) -> [NSView] {
        var stops: [NSView] = []
        var seen = Set<ObjectIdentifier>()
        var current: NSView? = start
        while let view = current, seen.insert(ObjectIdentifier(view)).inserted {
            if view is NSControl || view.canBecomeKeyView, view.acceptsFirstResponder, !view.isHiddenOrHasHiddenAncestor { stops.append(view) }
            current = view.nextKeyView
        }
        return stops
    }

    @Test
    func tabStopsAtEachControlInReadingOrderAndAtNoScroller() throws {
        let harness = try Harness()
        defer { harness.close() }
        for style in [NSScroller.Style.overlay, .legacy] { try expectStops(in: harness, style) }
    }

    /// PX-073-G18: a cell that leaves a table cuts the loop there, and macOS 15 does not mend it. The
    /// cut is made by hand, with AppKit's own rebuilding off, so the test is the same on every version.
    @Test
    func tabGoesOnWhereTheKeyViewLoopWasCut() throws {
        let harness = try Harness()
        defer { harness.close() }
        let window = harness.window()
        window.autorecalculatesKeyViewLoop = false
        // Text fields, editors and lists: what Tab stops at whatever the keyboard navigation setting is.
        func stop(_ id: NodeId) -> NSView { LayoutRenderer.focusView(of: harness.handle(id)) ?? harness.handle(id).view }
        func focused() -> NSView? {
            ((window.firstResponder as? NSTextView)?.isFieldEditor == true
                ? (window.firstResponder as? NSTextView)?.delegate as? NSView : window.firstResponder as? NSView)
        }
        func cut() {
            for handle in harness.renderer.registry.allHandles where handle.window == nil { stop(handle.nodeID).nextKeyView = nil }
        }
        let note = stop(Self.note), overview = stop(Self.overview)
        for (way, forward, back) in [
            ("selectNextKeyView", { window.selectNextKeyView(nil) }, { window.selectPreviousKeyView(nil) }),
            ("selectKeyView(following:)", { window.selectKeyView(following: note) }, { window.selectKeyView(preceding: overview) }),
        ] as [(String, () -> Void, () -> Void)] {
            #expect(window.makeFirstResponder(note))
            cut()
            forward()
            #expect(focused() === overview, "\(way) from the editor: \(String(describing: window.firstResponder))")
            cut()
            back()
            #expect(focused() === note, "\(way), back: \(String(describing: window.firstResponder))")
        }
    }

    private func expectStops(in harness: Harness, _ style: NSScroller.Style) throws {
        harness.window().setContentSize(NSSize(width: 360, height: 420))
        for id in [Self.table, Self.overview, Self.note] {
            let scroll = try #require(harness.handle(id).view as? NSScrollView)
            scroll.scrollerStyle = style
            scroll.hasHorizontalScroller = true
        }
        harness.window().contentView?.superview?.layoutSubtreeIfNeeded()
        let views = Self.stops(from: harness.handle(Self.go).view)
        #expect(!views.contains { $0 is NSScroller }, "\(views.map { type(of: $0) })")
        let nodes = views.compactMap { view in harness.renderer.registry.allHandles.first { LayoutRenderer.focusView(of: $0) === view }?.nodeID }
        #expect(nodes == [Self.go, 7, Self.find, Self.note, Self.overview, Self.table, Self.tabs, Self.choice], "\(nodes)")
        // Not even when asked: the arrow keys scroll what is focused.
        let scroller = try #require((harness.handle(Self.table).view as? NSScrollView)?.verticalScroller)
        #expect(!scroller.acceptsFirstResponder)
    }
}
