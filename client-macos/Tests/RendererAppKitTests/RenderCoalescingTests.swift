//
// RenderCoalescingTests.swift
// RendererAppKitTests
//
// One render for several commits, and the tree kept across a resume (§12.2, §18, §22.5, §23;
// PX-073-G18): a coalesced render leaves every native view as rendering each commit would, and a
// mounted tree is kept exactly when it shows the state the session resumes at.
//

import AppKit
import SemanticModel
import Testing

@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct RenderCoalescingTests {
    private typealias Op = SemanticModel.Operation

    private static let surface = NodeId(1), column = NodeId(2)
    private static let texts = [NodeId(3), NodeId(4), NodeId(5)]
    private static let progress = NodeId(6), toggle = NodeId(7), button = NodeId(8), table = NodeId(9)
    private static let model = ModelId(1)

    private static let base: [Op] = {
        var operations: [Op] = [
            .createModel(id: model, modelType: .table, itemCount: 0),
            .modelInsert(id: model, index: 0, items: (0..<6).map { item(UInt64($0 + 1), "row \($0)") }),
            .createNode(id: surface, nodeType: .surface),
            .createNode(id: column, nodeType: .column, parentID: surface),
        ]
        for text in texts {
            operations.append(.createNode(id: text, nodeType: .text, parentID: column, properties: [(.text, .string("-"))]))
        }
        operations.append(.createNode(id: progress, nodeType: .progress, parentID: column, properties: [(.value, .float64(0))]))
        operations.append(.createNode(id: toggle, nodeType: .toggle, parentID: column, properties: [
            (.label, .string("t")), (.value, .bool(false))]))
        operations.append(.createNode(id: button, nodeType: .button, parentID: column, properties: [(.label, .string("b"))]))
        operations.append(.createNode(id: table, nodeType: .table, parentID: column, properties: [
            (.columns, .list([.string("Name")])), (.modelRef, .unsignedInt(model.value)),
            (.selectionMode, .enumToken(.selectionModeSingle)),
        ]))
        return operations
    }()

    private static func item(_ id: UInt64, _ text: String) -> ModelItem {
        ModelItem(itemID: ItemId(id), value: .list([.string(text)]))
    }

    private func committed(_ operations: [Op], on store: SemanticStore) throws -> SemanticStore {
        var next = store
        for operation in operations { try operation.apply(to: &next) }
        return next
    }

    /// What the native views show, node by node.
    private func shown(_ renderer: AppKitRenderer) -> [String] {
        renderer.registry.allHandles.sorted { $0.nodeID < $1.nodeID }.map { handle in
            var line = "\(handle.nodeID) hidden=\(handle.view.isHidden) label=\(handle.view.accessibilityLabel() ?? "")"
            if let button = handle.view as? NSButton {
                line += " title=\(button.title) state=\(button.state.rawValue) enabled=\(button.isEnabled)"
            } else if let control = handle.view as? NSControl {
                line += " string=\(control.stringValue)"
            } else if let indicator = handle.view as? NSProgressIndicator {
                line += " value=\(indicator.doubleValue) indeterminate=\(indicator.isIndeterminate)"
            }
            if let adapter = handle.modelAdapter as? TableCollectionAdapter,
               let native = (handle.view as? NSScrollView)?.documentView as? NSTableView {
                line += " rows=\(adapter.rows.map { "\($0.itemID.map { "\($0)" } ?? "-")\($0.cells)" })"
                line += " native=\(native.numberOfRows) selected=\(Array(native.selectedRowIndexes))"
            }
            return line
        }
    }

    /// One random commit on `store`, which it also updates.
    private func randomCommit(_ store: inout SemanticStore, _ random: inout SeededGenerator, next: inout UInt64) throws -> Transaction {
        var operations: [Op] = []
        for _ in 0..<Int.random(in: 1...5, using: &random) {
            let count = Int(store.getModel(Self.model)?.itemCount ?? 0)
            let word = "v\(UInt64.random(in: 0..<1000, using: &random))"
            let text = Self.texts.randomElement(using: &random)!
            let operation: Op
            switch Int.random(in: 0..<11, using: &random) {
            case 0, 1: operation = .setProperty(id: text, property: .text, value: .string(word))
            case 2: operation = .clearProperty(id: text, property: .text)
            case 3: operation = .batchPropertySet(id: text, properties: [
                Property(property: .text, value: .string(word)), Property(property: .visibility, value: .enumToken(
                    Bool.random(using: &random) ? .visibilityVisible : .visibilityCollapsed))])
            case 4: operation = .setProperty(id: Self.progress, property: .value, value: .float64(Double.random(in: 0...1, using: &random)))
            case 5: operation = .setProperty(id: Self.toggle, property: .value, value: .bool(Bool.random(using: &random)))
            case 6: operation = .setProperty(id: Self.button, property: .enabled, value: .bool(Bool.random(using: &random)))
            case 7: operation = .setProperty(id: Self.button, property: .label, value: .string(word))
            case 8 where count > 2:
                operation = .modelDelete(id: Self.model, index: UInt64(Int.random(in: 0..<count, using: &random)), count: 1, itemIds: [])
            case 9 where count > 0:
                let index = Int.random(in: 0..<count, using: &random)
                let id = try #require(store.getModel(Self.model)?.getItemByIndex(UInt64(index))?.itemID)
                operation = .modelUpdate(id: Self.model, index: UInt64(index), items: [Self.item(id.value, word)])
            default:
                next += 1
                operation = .modelInsert(
                    id: Self.model, index: UInt64(Int.random(in: 0...count, using: &random)), items: [Self.item(next, word)])
            }
            try operation.apply(to: &store)
            operations.append(operation)
        }
        return Transaction(baseRevision: store.revision, operations: operations)
    }

    @Test("one render of many commits shows what rendering each of them shows", arguments: 0..<25)
    func coalescedRenderAgreesWithRenderingEachCommit(seed: Int) throws {
        var random = SeededGenerator(seed: UInt64(seed))
        let start = try committed(Self.base, on: SemanticStore())
        let each = AppKitRenderer(), once = AppKitRenderer()
        for renderer in [each, once] {
            try renderer.attach(store: start)
            let native = (renderer.registry.view(for: Self.table) as? NSScrollView)?.documentView as? NSTableView
            try #require(native).selectRowIndexes([3], byExtendingSelection: false)
        }
        let views = once.registry.allHandles.map { ObjectIdentifier($0.view) }

        var store = start, next: UInt64 = 100
        var transactions: [Transaction] = []
        for _ in 0..<12 {
            let transaction = try randomCommit(&store, &random, next: &next)
            try each.apply(transaction: transaction, newStore: store)
            transactions.append(transaction)
        }
        // Half the seeds end the run with the commit that closes one: a structural one.
        if seed % 2 == 0 {
            let structural: [Op] = [
                .deleteNode(id: Self.texts[1]),
                .createNode(id: NodeId(50), nodeType: .text, parentID: Self.column, properties: [(.text, .string("new"))]),
                .moveNode(id: Self.progress, newParentID: Self.column, newChildIndex: 0),
            ]
            store = try committed(structural, on: store)
            let transaction = Transaction(baseRevision: store.revision, operations: structural)
            try each.apply(transaction: transaction, newStore: store)
            transactions.append(transaction)
        }
        try once.apply(transactions: transactions, newStore: store)

        #expect(shown(once) == shown(each))
        if seed % 2 == 1 {
            #expect(once.registry.allHandles.map { ObjectIdentifier($0.view) } == views, "every view keeps its identity")
        }
    }

    @Test("a coalesced render touches each property and model once, however many commits wrote it")
    func mergedOperationsNameEachWriteOnce() throws {
        let transactions = (0..<60).map { step in
            Transaction(baseRevision: Revision(UInt64(step)), operations: [
                .setProperty(id: Self.texts[0], property: .text, value: .string("\(step)")),
                .batchPropertySet(id: Self.texts[1], properties: [
                    Property(property: .text, value: .string("\(step)")), Property(property: .label, value: .string("\(step)"))]),
                .modelUpdate(id: Self.model, index: 0, items: [Self.item(1, "\(step)")]),
            ])
        }
        let merged = try #require(RenderCoalescing.merged(transactions))
        #expect(merged.operations == transactions[59].operations)
        #expect(merged.baseRevision == Revision(0) && merged.newRevision == Revision(60))
        #expect(RenderCoalescing.merged([transactions[3]]) == transactions[3])
        #expect(RenderCoalescing.merged([]) == nil)
    }

    // MARK: - The tree kept across a resume

    @Test("a tree that shows the resumed state is kept: window, views, selection; a local toggle goes back")
    func theMountedTreeIsKeptForTheStateItShows() throws {
        let store = try committed(Self.base, on: SemanticStore())
        let renderer = AppKitRenderer()
        try renderer.attach(store: store)
        renderer.showWindows()
        let window = try #require(renderer.registry.handle(for: Self.surface)?.window)
        let views = renderer.registry.allHandles.map { ObjectIdentifier($0.view) }
        let native = try #require((renderer.registry.view(for: Self.table) as? NSScrollView)?.documentView as? NSTableView)
        native.selectRowIndexes([4], byExtendingSelection: false)
        // The user's click on a Toggle whose event found no live session.
        let toggle = try #require(renderer.registry.view(for: Self.toggle) as? NSButton)
        toggle.state = .on

        #expect(try renderer.adoptMountedTree(for: store))

        #expect(renderer.registry.handle(for: Self.surface)?.window === window && window.isVisible)
        #expect(renderer.registry.allHandles.map { ObjectIdentifier($0.view) } == views)
        #expect(native.selectedRowIndexes == [4])
        #expect(toggle.state == .off, "the committed value")
    }

    @Test("a tree that shows another state, or was drawn with other extension types, must be mounted")
    func anotherStateIsMounted() throws {
        let store = try committed(Self.base, on: SemanticStore())
        let renderer = AppKitRenderer()
        #expect(try renderer.adoptMountedTree(for: store) == false, "nothing is mounted yet")
        try renderer.attach(store: store)

        let ahead = try committed([.setProperty(id: Self.texts[0], property: .text, value: .string("ahead"))], on: store)
        #expect(try renderer.adoptMountedTree(for: ahead) == false)
        #expect(try renderer.adoptMountedTree(for: store))

        try renderer.registerTerminalType(TypeRef(namespaceID: 7, localID: 1))
        #expect(try renderer.adoptMountedTree(for: store) == false, "a type this tree was not drawn with")
        renderer.resetExtensionRegistry()
        #expect(try renderer.adoptMountedTree(for: store))

        // A render that fails may leave the tree half changed: it is not one to keep.
        #expect(throws: (any Error).self) {
            try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: [
                    .setProperty(id: NodeId(999), property: .text, value: .string("x"))]),
                newStore: store)
        }
        #expect(try renderer.adoptMountedTree(for: store) == false)
        try renderer.attach(store: store)
        #expect(try renderer.adoptMountedTree(for: store))
    }

    @Test("a kept Terminal tells the new connection its size, which has not changed")
    func aKeptTerminalReportsItsSizeAgain() async throws {
        let type = TypeRef(namespaceID: 7, localID: 1)
        let store = try committed([
            .createNode(id: Self.surface, nodeType: .surface),
            .createNode(id: Self.column, nodeType: type, parentID: Self.surface),
        ], on: SemanticStore())
        let renderer = AppKitRenderer()
        try renderer.registerTerminalType(type)
        var sizes: [[UInt32]] = []
        renderer.onTerminalResize = { _, columns, rows, width, height in sizes.append([columns, rows, width, height]) }
        try renderer.attach(store: store)
        func reports(atLeast count: Int) async throws {
            for _ in 0..<500 where sizes.count < count { try await Task.sleep(for: .milliseconds(10)) }
        }
        try await reports(atLeast: 1)
        let size = try #require(sizes.last)
        sizes = []
        #expect(try renderer.adoptMountedTree(for: store))
        try await reports(atLeast: 1)
        #expect(sizes.last == size)
    }

    @Test("a window the user closed comes back with the resumed session")
    func aClosedWindowIsShownAgain() throws {
        let store = try committed(Self.base, on: SemanticStore())
        let renderer = AppKitRenderer()
        try renderer.attach(store: store)
        renderer.showWindows()
        let window = try #require(renderer.registry.handle(for: Self.surface)?.window)
        window.orderOut(nil)
        #expect(try renderer.adoptMountedTree(for: store))
        #expect(window.isVisible)
        window.orderOut(nil)
    }
}

/// SplitMix64: the same commits for the same seed.
private struct SeededGenerator: RandomNumberGenerator {
    var state: UInt64
    init(seed: UInt64) { state = seed &+ 0x9E37_79B9_7F4A_7C15 }
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
