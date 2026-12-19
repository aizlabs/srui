//
// ColumnMetadataRenderingTests.swift
// RendererAppKitTests
//
// Native AppKit evidence that per-column units and sensitivity (`column_units`,
// `column_sensitivities`; PX-094-G01, §8, §22, §23) are replica-only metadata: setting, changing
// and clearing them in a live NSTableView or NSOutlineView rebuilds no view and changes no cell,
// heading, selection or scroll position, and a collection mounted with them renders exactly like
// one mounted without them. Suites 10 and 12 run this file.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit
@testable import Collections

@MainActor
struct ColumnMetadataRenderingTests {
    private static let surfaceID = NodeId(1)
    private static let collectionID = NodeId(2)
    private static let modelID = ModelId(7)
    private static let columns = ["PID", "Command", "CPU"]

    @MainActor
    final class Harness {
        let renderer = LayoutRenderer()
        var store: SemanticStore
        var interactions: [SemanticInteraction] = []
        var rangeRequests: [CollectionRangeRequest] = []
        var classifications: [DirtyClassification] = []

        init(store: SemanticStore) throws {
            self.store = store
            renderer.controlFactory.onInteraction = { [weak self] in self?.interactions.append($0) }
            renderer.controlFactory.onCollectionRangeRequest = { [weak self] in
                self?.rangeRequests.append($0)
            }
            try renderer.mount(store: store)
        }

        var handle: RenderHandle { renderer.registry.handle(for: collectionID)! }
        var tableView: NSTableView { (handle.view as! NSScrollView).documentView as! NSTableView }

        func commit(_ operations: [SemanticModel.Operation]) throws {
            var next = store
            try next.apply(operations)
            classifications = try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations),
                newStore: next
            )
            store = next
        }

        /// Everything a user can see or has done locally, plus the identities a rebuild replaces.
        struct Observed: Equatable {
            let scrollView: ObjectIdentifier
            let tableView: ObjectIdentifier
            let adapter: ObjectIdentifier?
            let headings: [String]
            let identifiers: [NSUserInterfaceItemIdentifier]
            let widths: [CGFloat]
            let rows: Int
            let cells: [[String]]
            let selection: IndexSet
            let scrollOrigin: NSPoint
        }

        func observe() -> Observed {
            let table = tableView
            let cells: [[String]] = (0..<min(table.numberOfRows, 5)).map { row in
                table.tableColumns.map { column in
                    let view: NSView?
                    if let outline = table as? NSOutlineView, let adapter = handle.modelAdapter as? OutlineCollectionAdapter {
                        let item = outline.item(atRow: row)
                        view = adapter.outlineView(outline, viewFor: column, item: item)
                    } else if let adapter = handle.modelAdapter as? TableCollectionAdapter {
                        view = adapter.tableView(table, viewFor: column, row: row)
                    } else {
                        view = nil
                    }
                    if let field = view as? NSTextField { return field.stringValue }
                    if let cell = view as? OutlineCollectionAdapter.TreeCellView { return cell.label.stringValue }
                    return "<none>"
                }
            }
            return Observed(
                scrollView: ObjectIdentifier(handle.view),
                tableView: ObjectIdentifier(table),
                adapter: handle.modelAdapter.map { ObjectIdentifier($0 as AnyObject) },
                headings: table.tableColumns.map(\.title),
                identifiers: table.tableColumns.map(\.identifier),
                widths: table.tableColumns.map(\.width),
                rows: table.numberOfRows,
                cells: cells,
                selection: table.selectedRowIndexes,
                scrollOrigin: table.enclosingScrollView?.contentView.bounds.origin ?? .zero
            )
        }

        func tearDown() {
            renderer.registry.handle(for: surfaceID)?.window?.close()
        }
    }

    private static func row(_ i: UInt64) -> ModelItem {
        ModelItem(
            itemID: ItemId(i + 1),
            value: .list([.string("\(100 + i)"), .string("process \(i)"), .string("\(i % 7).0")])
        )
    }

    private static func units(_ items: [String]) -> Value { .list(items.map { .string($0) }) }

    private static func sensitivities(_ items: [StandardColumnSensitivity]) -> Value {
        .list(items.map { .enumToken($0.enumToken) })
    }

    private static func store(_ nodeType: TypeRef, metadata: Bool) throws -> SemanticStore {
        var store = SemanticStore()
        try store.createNode(id: surfaceID, nodeType: .surface, properties: [(.label, .string("Processes"))])
        try store.createModel(id: modelID, modelType: nodeType, itemCount: 0)
        try store.modelInsert(id: modelID, index: 0, items: (0..<200).map(row))
        var properties: [(PropertyRef, Value)] = [
            (.modelRef, .unsignedInt(modelID.value)),
            (.selectionMode, .enumToken(.selectionModeSingle)),
            (.columns, .list(columns.map { .string($0) })),
        ]
        if metadata {
            properties.append((.columnUnits, units(["none", "none", "percent"])))
            properties.append((.columnSensitivities, sensitivities([.public, .sensitive, .public])))
        }
        try store.createNode(id: collectionID, nodeType: nodeType, parentID: surfaceID, properties: properties)
        return store
    }

    @Test(arguments: [TypeRef.table, .tree])
    func settingChangingAndClearingTheListsRebuildsNothingAndChangesNothingVisible(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.store(nodeType, metadata: false))
        defer { harness.tearDown() }
        harness.tableView.selectRowIndexes(IndexSet(integer: 3), byExtendingSelection: false)
        harness.tableView.scrollRowToVisible(150)
        let interactions = harness.interactions
        let requests = harness.rangeRequests.count
        let before = harness.observe()
        #expect(before.scrollOrigin.y > 0, "the local pan moved the viewport")

        let commits: [[SemanticModel.Operation]] = [
            // Set both lists.
            [
                .setProperty(id: Self.collectionID, property: .columnUnits, value: Self.units(["none", "none", "percent"])),
                .setProperty(id: Self.collectionID, property: .columnSensitivities,
                             value: Self.sensitivities([.public, .sensitive, .public])),
            ],
            // Change them in one batch.
            [
                .batch(id: Self.collectionID, properties: [
                    (.columnUnits, Self.units(["count", "none", "percent"])),
                    (.columnSensitivities, Self.sensitivities([.sensitive, .sensitive, .public])),
                ]),
            ],
            // Clear them.
            [
                .clearProperty(id: Self.collectionID, property: .columnUnits),
                .clearProperty(id: Self.collectionID, property: .columnSensitivities),
            ],
        ]
        for operations in commits {
            try harness.commit(operations)
            #expect(harness.classifications.allSatisfy { !$0.isStructureAffecting }, "no remount")
            #expect(harness.classifications.allSatisfy {
                if case .metadataOnly(Self.collectionID, let property) = $0 {
                    return isColumnMetadataProperty(property)
                }
                return false
            })
            #expect(harness.observe() == before, "no view rebuilt; cells, headings, selection, scroll unchanged")
            #expect(harness.interactions == interactions, "no event")
            #expect(harness.rangeRequests.count == requests, "nothing requested")
        }
        // The replica kept the declared values for local client commands.
        #expect(columnMetadata(of: try #require(harness.store.getNode(Self.collectionID))).allSatisfy {
            $0 == ColumnMetadata(unit: .undeclared, sensitivity: .undeclared)
        })
    }

    @Test(arguments: [TypeRef.table, .tree])
    func aCollectionMountedWithTheListsRendersLikeOneWithout(nodeType: TypeRef) throws {
        let plain = try Harness(store: Self.store(nodeType, metadata: false))
        defer { plain.tearDown() }
        let declared = try Harness(store: Self.store(nodeType, metadata: true))
        defer { declared.tearDown() }
        let a = plain.observe()
        let b = declared.observe()
        #expect(a.headings == b.headings)
        #expect(a.identifiers == b.identifiers)
        #expect(a.widths == b.widths)
        #expect(a.rows == b.rows)
        #expect(a.cells == b.cells)
        #expect(a.selection == b.selection)
    }

    @Test
    func everyOperationKindClassifiesTheListsAsMetadataOnly() {
        let id = Self.collectionID
        for property in [PropertyRef.columnUnits, .columnSensitivities] {
            #expect(DirtyClassifier.classify(.setProperty(id: id, property: property, value: .list([])))
                == [.metadataOnly(nodeID: id, property: property)])
            #expect(DirtyClassifier.classify(.clearProperty(id: id, property: property))
                == [.metadataOnly(nodeID: id, property: property)])
            #expect(DirtyClassifier.classify(.batch(id: id, properties: [(property, .list([]))]))
                == [.metadataOnly(nodeID: id, property: property)])
        }
        // `columns` itself keeps its existing in-place refresh path.
        #expect(DirtyClassifier.classify(.setProperty(id: id, property: .columns, value: .list([])))
            == [.contentOnly(nodeID: id, property: .columns)])
    }
}
