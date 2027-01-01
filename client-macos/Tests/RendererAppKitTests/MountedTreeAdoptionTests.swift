//
// MountedTreeAdoptionTests.swift
// RendererAppKitTests
//
// The native tree a resumed session keeps (§18, §22.5; PX-073-G18): a mounted tree is kept exactly
// when it is the session's own, no window of it was closed, and it shows the state the session
// resumes at; what the user changed without a live session is then what a mount would show.
//

import AppKit
import SemanticModel
import Testing

@testable import Collections
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(2)))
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
}

extension LayoutRenderer {
    /// Closes the windows a test mounted, whether it passed or threw.
    func closeForTesting() { try? mount(store: SemanticStore()) }
}
