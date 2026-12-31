//
// ColumnMetadataRenderingTests.swift
// RendererAppKitTests
//
// Native AppKit evidence for per-column units and sensitivity (`column_units`,
// `column_sensitivities`; PX-094-G01, §8, §22, §23): setting, changing and clearing them in a
// live NSTableView or NSOutlineView rebuilds no view and changes no cell text, heading text,
// column identity, selection or scroll position, and a collection mounted with them holds the
// same rows, cells and headings as one mounted without them. `column_sensitivities` is
// replica-only metadata. `column_units` is presentation since PX-073-G15: a column whose unit is
// not `none` is right-aligned with tabular figures, restyled in place, which can change a
// column's width; so is a column without a unit whose cells are figures
// (`TableColumnPresentationTests` covers the rule). Suites 10 and 12 run this file.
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

            /// Everything but the columns' widths, which a unit may change (PX-073-G15).
            var withoutWidths: Observed {
                Observed(
                    scrollView: scrollView, tableView: tableView, adapter: adapter, headings: headings,
                    identifiers: identifiers, widths: [], rows: rows, cells: cells, selection: selection,
                    scrollOrigin: scrollOrigin
                )
            }
        }

        /// The alignment of each column's heading.
        var headingAlignments: [NSTextAlignment] {
            tableView.tableColumns.map(\.headerCell.alignment)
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
    func settingChangingAndClearingTheListsRebuildsNothingAndChangesNoCellHeadingSelectionOrScroll(nodeType: TypeRef) throws {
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
                    (.columnUnits, Self.units(["count", "count", "percent"])),
                    (.columnSensitivities, Self.sensitivities([.sensitive, .sensitive, .public])),
                ]),
            ],
            // Clear them.
            [
                .clearProperty(id: Self.collectionID, property: .columnUnits),
                .clearProperty(id: Self.collectionID, property: .columnSensitivities),
            ],
        ]
        // PX-073-G15: the PID and CPU columns hold figure strings (`100`, `3.0`) and are numeric
        // whatever their unit; the Command column holds names and is numeric only while its unit
        // is `count`.
        let expectedAlignments: [[NSTextAlignment]] = [
            [.right, .left, .right], [.right, .right, .right], [.right, .left, .right],
        ]
        for (operations, alignments) in zip(commits, expectedAlignments) {
            try harness.commit(operations)
            #expect(harness.classifications.allSatisfy { !$0.isStructureAffecting }, "no remount")
            #expect(harness.classifications.allSatisfy {
                switch $0 {
                case .metadataOnly(Self.collectionID, .columnSensitivities): true
                case .appearanceRole(Self.collectionID, .columnUnits): true
                default: false
                }
            })
            #expect(
                harness.observe().withoutWidths == before.withoutWidths,
                "no view rebuilt; cells, headings, identities, selection, scroll unchanged"
            )
            #expect(harness.headingAlignments == alignments, "a unit right-aligns its column, in place")
            #expect(harness.interactions == interactions, "no event")
            #expect(harness.rangeRequests.count == requests, "nothing requested")
        }
        // The replica kept the declared values for local client commands.
        #expect(columnMetadata(of: try #require(harness.store.getNode(Self.collectionID))).allSatisfy {
            $0 == ColumnMetadata(unit: .undeclared, sensitivity: .undeclared)
        })
    }

    @Test(arguments: [TypeRef.table, .tree])
    func aCollectionMountedWithTheListsHoldsTheSameRowsCellsAndHeadingsAsOneWithout(nodeType: TypeRef) throws {
        let plain = try Harness(store: Self.store(nodeType, metadata: false))
        defer { plain.tearDown() }
        let declared = try Harness(store: Self.store(nodeType, metadata: true))
        defer { declared.tearDown() }
        let a = plain.observe()
        let b = declared.observe()
        #expect(a.headings == b.headings)
        #expect(a.identifiers == b.identifiers)
        // PX-073-G15: the figure columns are right-aligned by their cells with or without the
        // declared `percent`; nothing differs.
        #expect(plain.headingAlignments == [.right, .left, .right])
        #expect(declared.headingAlignments == [.right, .left, .right])
        #expect(a.rows == b.rows)
        #expect(a.cells == b.cells)
        #expect(a.selection == b.selection)
    }

    @Test
    func everyOperationKindClassifiesSensitivitiesAsMetadataAndUnitsAsAppearance() {
        let id = Self.collectionID
        // PX-073-G15: `column_units` restyles its columns in place (§23 appearance); the
        // sensitivities stay replica-only metadata. Neither is ever structural.
        let expected: [(PropertyRef, DirtyClassification)] = [
            (.columnUnits, .appearanceRole(nodeID: id, property: .columnUnits)),
            (.columnSensitivities, .metadataOnly(nodeID: id, property: .columnSensitivities)),
        ]
        for (property, classification) in expected {
            #expect(DirtyClassifier.classify(.setProperty(id: id, property: property, value: .list([])))
                == [classification])
            #expect(DirtyClassifier.classify(.clearProperty(id: id, property: property))
                == [classification])
            #expect(DirtyClassifier.classify(.batch(id: id, properties: [(property, .list([]))]))
                == [classification])
        }
        // `columns` itself keeps its existing in-place refresh path.
        #expect(DirtyClassifier.classify(.setProperty(id: id, property: .columns, value: .list([])))
            == [.contentOnly(nodeID: id, property: .columns)])
    }
}
