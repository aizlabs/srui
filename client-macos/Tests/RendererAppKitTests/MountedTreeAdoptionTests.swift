//
// MountedTreeAdoptionTests.swift
// RendererAppKitTests
//
// The native tree a resumed session keeps (§18, §22.5; PX-073-G18): a mounted tree is kept exactly
// when it is the session's own, no window of it was closed, it shows the state the session
// resumes at, and no view of it lost what only a mount gives back; what the user changed without a live session is then what a mount would show.
//

import AppKit
import SemanticModel
import Testing

@testable import Collections
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct MountedTreeAdoptionTests {
    private typealias Op = SemanticModel.Operation

    private static let surface = NodeId(1), column = NodeId(2), text = NodeId(3), table = NodeId(4)
    private static let model = ModelId(1)
    private static let owner = "this session"

    /// A Surface with a Text, a half-cached Table and `extra`, committed as one transaction.
    private func committed(_ extra: [Op] = []) throws -> TransactionApplier {
        let applier = TransactionApplier()
        let rows = (0..<128).map { ModelItem(itemID: ItemId(UInt64($0) + 1), value: .list([.string("row \($0)")])) }
        let operations: [Op] = [
            .createModel(id: Self.model, modelType: .table, itemCount: 5000),
            .modelResetRange(id: Self.model, startIndex: 0, items: rows, totalCount: 5000),
            .createNode(id: Self.surface, nodeType: .surface),
            .createNode(id: Self.column, nodeType: .column, parentID: Self.surface),
            .createNode(id: Self.text, nodeType: .text, parentID: Self.column, properties: [(.text, .string("a"))]),
            .createNode(id: Self.table, nodeType: .table, parentID: Self.column, properties: [
                (.columns, .list([.string("Name")])), (.modelRef, .unsignedInt(Self.model.value)),
                (.selectionMode, .enumToken(.selectionModeSingle)),
            ]),
        ]
        _ = try applier.applyDelivered(record: Transaction(baseRevision: .initial, operations: operations + extra)).get()
        return applier
    }

    private func mounted(_ store: SemanticStore) throws -> AppKitRenderer {
        let renderer = AppKitRenderer()
        try renderer.attach(store: store, owner: Self.owner)
        renderer.showWindows()
        return renderer
    }

    private func nativeTable(_ renderer: AppKitRenderer) throws -> NSTableView {
        try #require((renderer.registry.view(for: Self.table) as? NSScrollView)?.documentView as? NSTableView)
    }

    @Test("a tree of this session that shows the resumed state is kept: window, views and selection")
    func theMountedTreeIsKept() throws {
        let applier = try committed()
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        let window = try #require(renderer.registry.handle(for: Self.surface)?.window)
        let views = renderer.registry.allHandles.map { ObjectIdentifier($0.view) }
        let native = try nativeTable(renderer)
        native.selectRowIndexes([4], byExtendingSelection: false)

        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner))
        #expect(renderer.registry.handle(for: Self.surface)?.window === window && window.isVisible)
        #expect(renderer.registry.allHandles.map { ObjectIdentifier($0.view) } == views)
        #expect(native.selectedRowIndexes == [4])

        // Rendering a commit keeps it this session's, at the new state.
        let before = applier.store
        let transaction = Transaction(baseRevision: applier.store.revision, operations: [
            .setProperty(id: Self.text, property: .text, value: .string("b"))])
        let next = try applier.applyDelivered(record: transaction).get()
        try renderer.apply(transaction: transaction, newStore: next.store)
        #expect(try renderer.adoptMountedTree(for: before, owner: Self.owner) == false)
        #expect(try renderer.adoptMountedTree(for: next.store, owner: Self.owner))
    }

    @Test("a tree of another session, of nobody, of another state or of other extension types is mounted")
    func anythingElseIsMounted() throws {
        let applier = try committed()
        let store = applier.store
        let renderer = AppKitRenderer()
        #expect(try renderer.adoptMountedTree(for: store, owner: Self.owner) == false, "nothing is mounted")
        try renderer.attach(store: store)
        defer { renderer.layoutRenderer.closeForTesting() }
        #expect(try renderer.adoptMountedTree(for: store, owner: Self.owner) == false, "mounted for nobody")
        try renderer.attach(store: store, owner: "another session")
        #expect(try renderer.adoptMountedTree(for: store, owner: Self.owner) == false, "another session's")
        try renderer.attach(store: store, owner: Self.owner)
        #expect(try renderer.adoptMountedTree(for: SemanticStore(), owner: Self.owner) == false, "another state")
        try renderer.registerTerminalType(TypeRef(namespaceID: 7, localID: 1))
        #expect(try renderer.adoptMountedTree(for: store, owner: Self.owner) == false, "other extension types")
        renderer.resetExtensionRegistry()
        #expect(try renderer.adoptMountedTree(for: store, owner: Self.owner))
    }

    @Test("a tree a failed commit left half changed is mounted")
    func aFailedCommitIsMounted() throws {
        let applier = try committed()
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        #expect(throws: LayoutRendererError.self) {
            try renderer.apply(
                transaction: Transaction(baseRevision: applier.store.revision, operations: [
                    .setProperty(id: NodeId(999), property: .text, value: .string("x"))]),
                newStore: applier.store)
        }
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner) == false)
    }

    @Test("a closed window is not brought back: its session mounts a new one; a hidden one stays as it is")
    func aClosedSurfaceIsMounted() throws {
        let applier = try committed()
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        let window = try #require(renderer.registry.handle(for: Self.surface)?.window)

        window.orderOut(nil)
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner), "hidden, not closed")
        #expect(!window.isVisible, "the user's hidden or minimized window stays so")

        window.orderBack(nil)
        window.close()
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner) == false)
        // Nor does a commit rendered into the closed window make it one to keep.
        let transaction = Transaction(baseRevision: applier.store.revision, operations: [
            .setProperty(id: Self.text, property: .text, value: .string("b"))])
        let next = try applier.applyDelivered(record: transaction).get()
        try renderer.apply(transaction: transaction, newStore: next.store)
        #expect(try renderer.adoptMountedTree(for: next.store, owner: Self.owner) == false)
        try renderer.attach(store: next.store, owner: Self.owner)
        let fresh = try #require(renderer.registry.handle(for: Self.surface)?.window)
        #expect(fresh !== window && fresh.isVisible)
        #expect(try renderer.adoptMountedTree(for: next.store, owner: Self.owner), "its own close is not the user's")
    }

    /// A control the user changed while no event could be sent, and what a mount shows for it.
    @Test("a kept control shows what a mount of the same state shows, whatever it was left at")
    func controlsGoBackToTheCommittedState() throws {
        func toggle(_ id: UInt64, _ properties: [(PropertyRef, Value)]) -> Op {
            .createNode(id: NodeId(id), nodeType: .toggle, parentID: Self.column, properties: properties)
        }
        let menu = NodeId(20), menuToggles = [NodeId(21), NodeId(22)]
        let applier = try committed([
            toggle(10, []),
            toggle(11, [(.value, .bool(true))]),
            toggle(12, [(.value, .bool(false))]),
            toggle(13, [(.selected, .bool(true))]),
            toggle(14, [(.selected, .bool(true)), (.value, .bool(false))]),
            toggle(15, [(.selected, .bool(false)), (.value, .bool(true))]),
            .createNode(id: menu, nodeType: .menu, parentID: Self.surface, properties: [(.label, .string("View"))]),
            .createNode(id: menuToggles[0], nodeType: .toggle, parentID: menu, properties: [(.label, .string("a")), (.value, .bool(true))]),
            .createNode(id: menuToggles[1], nodeType: .toggle, parentID: menu, properties: [(.label, .string("b"))]),
        ])
        let kept = try mounted(applier.store), fresh = try mounted(applier.store)
        defer { for renderer in [kept, fresh] { renderer.layoutRenderer.closeForTesting() } }
        func states(_ renderer: AppKitRenderer) -> [NSControl.StateValue] {
            (10...15).compactMap { (renderer.registry.view(for: NodeId($0)) as? NSButton)?.state }
                + menuToggles.compactMap { renderer.registry.handle(for: $0)?.menuItem?.state }
        }
        #expect(states(fresh) == [.off, .on, .off, .on, .off, .on, .on, .off])
        for left in [NSControl.StateValue.on, .off] {
            for id in 10...15 { (kept.registry.view(for: NodeId(UInt64(id))) as? NSButton)?.state = left }
            for id in menuToggles { kept.registry.handle(for: id)?.menuItem?.state = left }
            #expect(try kept.adoptMountedTree(for: applier.store, owner: Self.owner))
            #expect(states(kept) == states(fresh), "left at \(left.rawValue)")
        }
    }

    @Test("a page asked for while no connection could send it is asked for again")
    func staleRangeCoverageIsDropped() throws {
        let applier = try committed()
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        let adapter = try #require(renderer.registry.handle(for: Self.table)?.modelAdapter as? TableCollectionAdapter)
        // The connection is gone: the request goes nowhere, but its page counts as in flight.
        renderer.onCollectionRangeRequest = { _ in }
        renderer.clearCollectionRangeTrackers()
        adapter.noteVisibleRange(start: 2000, count: 20)

        var requests: [CollectionRangeRequest] = []
        renderer.onCollectionRangeRequest = { requests.append($0) }
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner))
        renderer.reissueCollectionRangeRequests()
        #expect(requests.map(\.startIndex) == [1920])
    }

    @Test("a kept Terminal tells the new connection its size, which has not changed")
    func aKeptTerminalReportsItsSizeAgain() async throws {
        let type = TypeRef(namespaceID: 7, localID: 1)
        let applier = try committed([.createNode(id: NodeId(30), nodeType: type, parentID: Self.surface)])
        let renderer = AppKitRenderer()
        defer { renderer.layoutRenderer.closeForTesting() }
        try renderer.registerTerminalType(type)
        var sizes: [[UInt32]] = []
        renderer.onTerminalResize = { _, columns, rows, width, height in sizes.append([columns, rows, width, height]) }
        try renderer.attach(store: applier.store, owner: Self.owner)
        func reported() async throws -> [UInt32] {
            for _ in 0..<500 where sizes.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
            return try #require(sizes.last)
        }
        let size = try await reported()
        sizes = []
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner))
        #expect(try await reported() == size)
    }

    // MARK: - What only a mount gives back

    /// Mounts as a resume does when it cannot keep the tree; that tree can be kept.
    private func remount(_ renderer: AppKitRenderer, _ store: SemanticStore) throws {
        try renderer.layoutRenderer.mount(store: store, preserveLocalText: true, owner: Self.owner)
        #expect(try renderer.adoptMountedTree(for: store, owner: Self.owner), "a fresh mount is kept")
    }

    @Test("an editor left with the text of a canceled edit is mounted; one with text to send is kept",
          arguments: [TypeRef.textInput, .textArea])
    func aCanceledEditIsMounted(type: TypeRef) throws {
        let id = NodeId(40)
        let applier = try committed([
            .createNode(id: id, nodeType: type, parentID: Self.column, properties: [(.value, .string("published"))])])
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        let session = renderer.textEditingSession
        func adapter() throws -> NativeTextEditorAdapter { try #require(renderer.registry.handle(for: id)?.textAdapter) }
        let view = try #require(renderer.registry.view(for: id))
        func write(_ text: String) throws {
            if let field = view as? NSTextField { field.stringValue = text }
            ((view as? NSScrollView)?.documentView as? NSTextView)?.string = text
            try adapter().notifyTextDidChangeForTests()
        }

        // A draft, one being composed on, then an edit in flight: still to be settled, it stays.
        try write("min")
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner))
        try adapter().compositionOverride = true
        try write("mine")
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner))
        try adapter().compositionOverride = false
        try write("mine")
        session.flushPending(nodeID: id)
        let edit = Event.textEdit(
            eventSeq: 1, eventId: EventId(string: "e1"), observedRevision: applier.store.revision,
            nodeId: id, text: "mine", editSeq: try #require(EditSeq(1)))
        session.noteAssigned(edit)
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner))
        #expect(try adapter().currentString == "mine")

        // A forced resync cancels it; its snapshot never came.
        session.noteCanceled(nodeID: id, eventId: edit.eventId)
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner) == false)
        try remount(renderer, applier.store)
        #expect(try adapter().currentString == "published")
    }

    @Test("what an ordinary reconnect finds is kept: a selected row, and a focused filter at any point of an edit")
    func anOrdinaryResumeIsKept() throws {
        let filter = NodeId(40)
        let applier = try committed([
            .createNode(id: filter, nodeType: .textInput, parentID: Self.column, properties: [(.value, .string(""))])])
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        let session = renderer.textEditingSession
        let field = try #require(renderer.registry.view(for: filter) as? NSTextField)
        let window = try #require(field.window)
        let table = try nativeTable(renderer)
        func isKept(_ text: String, _ comment: Comment) throws {
            #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner), comment)
            #expect(renderer.registry.view(for: filter) === field && field.stringValue == text, comment)
            #expect(window.firstResponder === field.currentEditor() && field.currentEditor() != nil, comment)
            #expect(table.selectedRowIndexes == [4], comment)
        }
        func render(_ operations: [Op]) throws {
            let transaction = Transaction(baseRevision: applier.store.revision, operations: operations)
            let next = try applier.applyDelivered(record: transaction).get()
            try renderer.apply(transaction: transaction, newStore: next.store)
        }
        table.selectRowIndexes([4], byExtendingSelection: false)
        window.makeFirstResponder(field)
        try isKept("", "a filter nobody typed in")
        try #require(field.currentEditor() as? NSTextView).insertText("cpu", replacementRange: NSRange(location: 0, length: 0))
        try isKept("cpu", "typed, not sent")
        session.flushPending(nodeID: filter)
        try isKept("cpu", "sent by no connection")
        let edit = Event.textEdit(
            eventSeq: 1, eventId: EventId(string: "e1"), observedRevision: applier.store.revision,
            nodeId: filter, text: "cpu", editSeq: try #require(EditSeq(1)))
        session.noteAssigned(edit)
        try isKept("cpu", "sent, not answered")
        try render([.setProperty(id: filter, property: .value, value: .string("cpu"))])
        try isKept("cpu", "published, not acknowledged")
        session.noteAcknowledged(edit)
        try isKept("cpu", "settled")
        try render([.setProperty(id: filter, property: .value, value: .string("CPU"))])
        try isKept("CPU", "corrected by the server")
        // The server answers a selection with the same row as its promotion.
        try render([.setProperty(id: Self.table, property: .value, value: .itemID(ItemId(5)))])
        try isKept("CPU", "the promoted row")
    }

    @Test("an editor whose canceled edit would hold back the same text typed again is mounted")
    func aCanceledEditWithoutATraceIsMounted() throws {
        let id = NodeId(40)
        let applier = try committed([
            .createNode(id: id, nodeType: .textInput, parentID: Self.column, properties: [(.value, .string(""))])])
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        let session = renderer.textEditingSession
        var sent: [String] = []
        renderer.onInteraction = { if case .textEdit(_, let text, _, _) = $0 { sent.append(text) } }
        func type(_ text: String) throws {
            try #require(renderer.registry.view(for: id) as? NSTextField).stringValue = text
            try #require(renderer.registry.handle(for: id)?.textAdapter).notifyTextDidChangeForTests()
        }
        try type("x")
        session.flushPending(nodeID: id)
        let edit = Event.textEdit(
            eventSeq: 1, eventId: EventId(string: "e1"), observedRevision: applier.store.revision,
            nodeId: id, text: "x", editSeq: try #require(EditSeq(1)))
        session.noteAssigned(edit)
        try type("")
        session.noteCanceled(nodeID: id, eventId: edit.eventId)
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner) == false)
        try remount(renderer, applier.store)
        try type("x")
        session.flushPending(nodeID: id)
        #expect(sent == ["x", "x"])
    }

    @Test("an editor whose published value is no string is mounted, without the user's text")
    func anInvalidPublicationIsMounted() throws {
        let id = NodeId(40)
        let applier = try committed([
            .createNode(id: id, nodeType: .textInput, parentID: Self.column, properties: [(.value, .null)])])
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        let field = try #require(renderer.registry.view(for: id) as? NSTextField)
        field.stringValue = "draft"
        try #require(renderer.registry.handle(for: id)?.textAdapter).notifyTextDidChangeForTests()
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner) == false)
        try renderer.layoutRenderer.mount(store: applier.store, preserveLocalText: true, owner: Self.owner)
        #expect((renderer.registry.view(for: id) as? NSTextField)?.stringValue == "")
        #expect(!renderer.textEditingSession.hasUnsentSuccessorDraft(for: id))
    }

    @Test("a promotion still to be revealed is mounted: its item opens no parent the user collapsed")
    func aPromotionToBeRevealedIsMounted() throws {
        let tree = NodeId(50), model = ModelId(5), parent = ItemId(1), child = ItemId(2)
        func item(_ id: ItemId, _ depth: UInt64, _ descendants: UInt64) -> ModelItem {
            ModelItem(itemID: id, value: .string("item"), properties: [
                .treeDepth: .unsignedInt(depth), .descendantCount: .unsignedInt(descendants)])
        }
        let applier = try committed([
            .createModel(id: model, modelType: .tree, itemCount: 0),
            .modelResetRange(id: model, startIndex: 0, items: [item(parent, 0, 1)], totalCount: 2),
            .createNode(id: tree, nodeType: .tree, parentID: Self.column, properties: [
                (.modelRef, .unsignedInt(model.value)), (.selectionMode, .enumToken(.selectionModeSingle))]),
        ])
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        func outline() throws -> OutlineCollectionAdapter {
            try #require(renderer.registry.handle(for: tree)?.modelAdapter as? OutlineCollectionAdapter)
        }
        func render(_ operations: [Op]) throws {
            let transaction = Transaction(baseRevision: applier.store.revision, operations: operations)
            let next = try applier.applyDelivered(record: transaction).get()
            try renderer.apply(transaction: transaction, newStore: next.store)
        }
        try render([.setProperty(id: tree, property: .value, value: .itemID(child))])
        #expect(try outline().pendingPromotion == CollectionPromotion(itemID: child, reveal: true))
        let native = try #require(renderer.registry.handle(for: tree).flatMap(renderer.controlFactory.outlineView(in:)))
        try outline().setExpanded(false, itemID: parent, outlineView: native)
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner) == false)
        try remount(renderer, applier.store)
        try render([.modelResetRange(id: model, startIndex: 1, items: [item(child, 1, 0)], totalCount: 2)])
        #expect(try !outline().isExpanded(parent))
    }

    @Test("a Terminal that a reorder took off its output is mounted")
    func aTerminalWithoutOutputIsMounted() throws {
        let type = TypeRef(namespaceID: 7, localID: 1), id = NodeId(30)
        let applier = try committed([.createNode(id: id, nodeType: type, parentID: Self.column)])
        let renderer = AppKitRenderer()
        defer { renderer.layoutRenderer.closeForTesting() }
        try renderer.registerTerminalType(type)
        try renderer.attach(store: applier.store, owner: Self.owner)
        let reorder = Transaction(baseRevision: applier.store.revision, operations: [
            .reorderChildren(parentID: Self.column, newOrder: [id, Self.text, Self.table])])
        let next = try applier.applyDelivered(record: reorder).get()
        try renderer.apply(transaction: reorder, newStore: next.store)
        #expect(try renderer.adoptMountedTree(for: next.store, owner: Self.owner) == false)
        try remount(renderer, next.store)
    }

    @Test("a Tree whose selected rows a local collapse took away is mounted, and shows them again")
    func aSelectionHiddenByACollapseIsMounted() throws {
        let tree = NodeId(50), model = ModelId(5), parent = ItemId(1), child = ItemId(2), other = ItemId(3)
        func item(_ id: ItemId, _ depth: UInt64, _ descendants: UInt64) -> ModelItem {
            ModelItem(itemID: id, value: .string("item"), properties: [
                .treeDepth: .unsignedInt(depth), .descendantCount: .unsignedInt(descendants)])
        }
        let applier = try committed([
            .createModel(id: model, modelType: .tree, itemCount: 0),
            .modelInsert(id: model, index: 0, items: [item(parent, 0, 1), item(child, 1, 0), item(other, 0, 0)]),
            .createNode(id: tree, nodeType: .tree, parentID: Self.column, properties: [
                (.modelRef, .unsignedInt(model.value)), (.selectionMode, .enumToken(.selectionModeSingle)),
                (.value, .itemID(child)),
            ]),
        ])
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        func outline() throws -> (OutlineCollectionAdapter, NSOutlineView) {
            let handle = try #require(renderer.registry.handle(for: tree))
            return (try #require(handle.modelAdapter as? OutlineCollectionAdapter), try #require(renderer.controlFactory.outlineView(in: handle)))
        }
        var (adapter, native) = try outline()
        #expect(native.selectedRowIndexes == [1])

        adapter.setExpanded(false, itemID: parent, outlineView: native)
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner) == false)
        try remount(renderer, applier.store)
        (adapter, native) = try outline()
        #expect(!adapter.isExpanded(parent) && native.selectedRowIndexes.isEmpty, "the user's collapse stays")
        adapter.setExpanded(true, itemID: parent, outlineView: native)
        #expect(native.selectedRowIndexes == [1])

        // The user's own later selection wins over the promoted one, and comes back the same way.
        native.selectRowIndexes([2], byExtendingSelection: false)
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner))
        #expect(native.selectedRowIndexes == [2])
        native.selectRowIndexes([1], byExtendingSelection: false)
        adapter.setExpanded(false, itemID: parent, outlineView: native)
        adapter.setExpanded(true, itemID: parent, outlineView: native)
        #expect(native.selectedRowIndexes.isEmpty)
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner) == false)
        try remount(renderer, applier.store)
        #expect(try outline().1.selectedRowIndexes == [1])
    }

    @Test("a Table whose promoted row left the replica is mounted once, and waits for it again")
    func aPromotedRowThatLeftIsMounted() throws {
        let applier = try committed()
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        func commit(_ operations: [Op]) throws {
            let transaction = Transaction(baseRevision: applier.store.revision, operations: operations)
            let next = try applier.applyDelivered(record: transaction).get()
            try renderer.apply(transaction: transaction, newStore: next.store)
        }
        try commit([.setProperty(id: Self.table, property: .value, value: .itemID(ItemId(6)))])
        #expect(try nativeTable(renderer).selectedRowIndexes == [5])
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner))
        try commit([.modelDelete(id: Self.model, index: 5, count: 1, itemIds: [])])
        #expect(try renderer.adoptMountedTree(for: applier.store, owner: Self.owner) == false)
        try remount(renderer, applier.store)
        try commit([.modelInsert(id: Self.model, index: 0, items: [ModelItem(itemID: ItemId(6), value: .list([.string("back")]))])])
        #expect(try nativeTable(renderer).selectedRowIndexes == [0])
    }

    @Test("a Dialog that opened while its window was hidden is presented by a mount")
    func aSheetThatNeverCameUpIsMounted() throws {
        let dialog = NodeId(60)
        let applier = try committed([
            .createNode(id: dialog, nodeType: .dialog, parentID: Self.surface, properties: [
                (.visibility, .enumToken(.visibilityCollapsed))])])
        let renderer = try mounted(applier.store)
        defer { renderer.layoutRenderer.closeForTesting() }
        func sheet() throws -> DialogSheetController {
            try #require(renderer.registry.handle(for: dialog).flatMap(renderer.controlFactory.dialogController(of:)))
        }
        let window = try #require(renderer.registry.handle(for: Self.surface)?.window)
        window.orderOut(nil)
        let shows = Transaction(baseRevision: applier.store.revision, operations: [
            .setProperty(id: dialog, property: .visibility, value: .enumToken(.visibilityVisible))])
        let next = try applier.applyDelivered(record: shows).get()
        try renderer.apply(transaction: shows, newStore: next.store)
        #expect(try renderer.adoptMountedTree(for: next.store, owner: Self.owner), "a hidden window stays hidden")
        window.orderBack(nil)
        #expect(try !sheet().isPresented)
        #expect(try renderer.adoptMountedTree(for: next.store, owner: Self.owner) == false)
        try remount(renderer, next.store)
        #expect(try sheet().isPresented)
    }
}

extension LayoutRenderer {
    /// Closes the windows a test mounted, whether it passed or threw.
    func closeForTesting() { try? mount(store: SemanticStore()) }
}
