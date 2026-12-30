//
// TableColumnPresentationTests.swift
// RendererAppKitTests
//
// PX-073-G15 R3 (§8, §10, §22.4, §22.5, §23): how a standard Table, and a Tree with columns,
// look. Real NSTableView and NSOutlineView mounted through LayoutRenderer and driven by commits.
//
//  - Rows are 22 pt high and alternate; a List is untouched.
//  - A column is numeric when its `column_units` entry names a unit, or, without one, when the
//    cells the collection holds are numbers. Its cells and heading are right-aligned and its
//    cells use tabular figures; other columns stay left-aligned. A change of the units or of
//    the rows restyles the same cell views.
//  - Each column is as wide as its heading and content; the first column that is not numeric
//    takes the spare width (the last one when all are numeric); no heading is cut while the
//    table is wide enough for all headings. Widths follow rows and headings, never while the
//    user drags a divider and never after the user sized a column.
//
// Widths are compared by relation (to a heading's own measure, to each other, to the table's
// width), never to a number of points.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit
@testable import Collections

@Suite(.timeLimit(.minutes(1)))
@MainActor
struct TableColumnPresentationTests {
    static let surfaceID = NodeId(1)
    static let collectionID = NodeId(2)
    static let modelID = ModelId(7)
    static let columns = ["PID", "Name", "Resident", "CPU"]

    @MainActor
    final class Harness {
        let renderer = LayoutRenderer()
        var store: SemanticStore

        init(store: SemanticStore, width: CGFloat = 900) throws {
            self.store = store
            try renderer.mount(store: store)
            layout(width: width)
        }

        var window: NSWindow { renderer.registry.handle(for: surfaceID)!.window! }
        var handle: RenderHandle { renderer.registry.handle(for: collectionID)! }
        var scrollView: NSScrollView { handle.view as! NSScrollView }
        var tableView: NSTableView { scrollView.documentView as! NSTableView }
        var columnLayout: TableColumnLayout { (tableView as! ColumnPresentingTable).columnLayout }
        var widths: [CGFloat] { tableView.tableColumns.map(\.width) }
        var headingWidths: [CGFloat] { tableView.tableColumns.map { ceil($0.headerCell.cellSize.width) } }

        func layout(width: CGFloat) {
            window.setContentSize(NSSize(width: width, height: 480))
            window.contentView?.layoutSubtreeIfNeeded()
        }

        func commit(_ operations: [SemanticModel.Operation]) throws {
            var next = store
            try next.apply(operations)
            let classes = try renderer.apply(
                transaction: Transaction(baseRevision: store.revision, operations: operations), newStore: next
            )
            #expect(classes.allSatisfy { !$0.isStructureAffecting }, "applied in place")
            store = next
            window.contentView?.layoutSubtreeIfNeeded()
        }

        /// The label of a cell AppKit holds (or makes) a view for.
        func cell(row: Int, column: Int) throws -> NSTextField {
            let view = try #require(tableView.view(atColumn: column, row: row, makeIfNecessary: true))
            if let field = view as? NSTextField { return field }
            return try #require((view as? NSTableCellView)?.textField)
        }
    }

    static func row(_ i: UInt64, name: String? = nil, pid: Value? = nil) -> ModelItem {
        ModelItem(itemID: ItemId(i + 1), value: .list([
            pid ?? .unsignedInt(4400 + i), .string(name ?? "process-\(i)"),
            .string("\(i + 1).2 MiB"), .string("\(i % 9).\(i % 7)%"),
        ]))
    }

    static func units(_ items: [String]) -> Value { .list(items.map { .string($0) }) }

    static func store(
        _ nodeType: TypeRef = .table,
        columns: [String] = columns,
        units unitTokens: [String]? = ["none", "none", "bytes", "percent"],
        rows: Int = 30
    ) throws -> SemanticStore {
        var store = SemanticStore()
        try store.createNode(id: surfaceID, nodeType: .surface, properties: [
            (.paddingRole, .enumToken(.paddingRoleNone)),
            (.horizontalAlignment, .enumToken(.horizontalAlignmentFill)),
        ])
        try store.createModel(id: modelID, modelType: nodeType, itemCount: 0)
        if rows > 0 {
            try store.modelInsert(id: modelID, index: 0, items: (0..<UInt64(rows)).map { row($0) })
        }
        var properties: [(PropertyRef, Value)] = [
            (.modelRef, .unsignedInt(modelID.value)),
            (.selectionMode, .enumToken(.selectionModeSingle)),
            (.columns, .list(columns.map { .string($0) })),
            (.grow, .float64(1)),
        ]
        if let unitTokens { properties.append((.columnUnits, units(unitTokens))) }
        try store.createNode(id: collectionID, nodeType: nodeType, parentID: surfaceID, properties: properties)
        return store
    }

    // MARK: - a, b

    @Test(arguments: [TypeRef.table, .tree])
    func rowsAreTwentyTwoPointsHighAndAlternate(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.store(nodeType))
        defer { harness.window.close() }
        let table = harness.tableView
        #expect(TablePresentation.rowHeight == 22)
        #expect(table.rowHeight == TablePresentation.rowHeight)
        #expect(table.usesAlternatingRowBackgroundColors)
        // Two neighbouring rows are one row height (and AppKit's own gap) apart.
        #expect(table.rect(ofRow: 1).minY - table.rect(ofRow: 0).minY == 22 + table.intercellSpacing.height)
        #expect(table.headerView != nil, "the header is AppKit's")
        // The column identities are the adapters' (PX-094): unchanged by presentation.
        #expect(table.tableColumns.map(\.identifier) == TableCollectionAdapter.columnIdentifiers(for: Self.columns))

        // A List is the plain one-column table it was.
        let factory = ControlFactory()
        let list = try factory.makeHandle(for: Node(id: 9, nodeType: .list))
        let listTable = try #require((list.view as? NSScrollView)?.documentView as? NSTableView)
        #expect(type(of: listTable) == NSTableView.self && !listTable.usesAlternatingRowBackgroundColors)
    }

    // MARK: - c

    @Test(arguments: [TypeRef.table, .tree])
    func aNumericColumnIsRightAlignedWithTabularFiguresAndATextColumnIsNot(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.store(nodeType))
        defer { harness.window.close() }
        // PID: no unit, integer cells. Name: text. Resident, CPU: a unit (their cells are strings).
        #expect(harness.columnLayout.numericColumns == [true, false, true, true])
        #expect(harness.tableView.tableColumns.map(\.headerCell.alignment) == [.right, .left, .right, .right])
        for column in 0..<4 {
            let numeric = column != 1
            let cell = try harness.cell(row: 2, column: column)
            #expect(cell.alignment == (numeric ? .right : .natural), "column \(column)")
            #expect(cell.font == (numeric ? TablePresentation.numericFont : TablePresentation.textFont), "column \(column)")
        }
        // Tabular figures: every digit is as wide as every other.
        let attributes: [NSAttributedString.Key: Any] = [.font: TablePresentation.numericFont]
        #expect(("1111" as NSString).size(withAttributes: attributes).width == ("0000" as NSString).size(withAttributes: attributes).width)
        #expect(TablePresentation.numericFont.pointSize == 13 && TablePresentation.textFont.pointSize == 13)
        #expect(try harness.cell(row: 2, column: 0).stringValue == "4402")

        // In place (§23): other units restyle the same cell views and the same table.
        let table = harness.tableView
        let name = try harness.cell(row: 2, column: 1)
        let resident = try harness.cell(row: 2, column: 2)
        try harness.commit([.setProperty(id: Self.collectionID, property: .columnUnits, value: Self.units(["none", "count", "none", "percent"]))])
        #expect(harness.tableView === table)
        #expect(harness.columnLayout.numericColumns == [true, true, false, true])
        #expect(name.alignment == .right && name.font == TablePresentation.numericFont, "a unit makes the column numeric")
        #expect(resident.alignment == .natural && resident.font == TablePresentation.textFont, "`none` over string cells is text")
        #expect(table.tableColumns.map(\.headerCell.alignment) == [.right, .right, .left, .right])
        // Cleared: only the cells' own values decide.
        try harness.commit([.clearProperty(id: Self.collectionID, property: .columnUnits)])
        #expect(harness.columnLayout.numericColumns == [true, false, false, false])
        #expect(name.alignment == .natural && table.tableColumns.map(\.headerCell.alignment) == [.right, .left, .left, .left])
    }

    @Test
    func aColumnWithoutRowsOrUnitIsTextUntilNumbersArrive() throws {
        let harness = try Harness(store: Self.store(units: nil, rows: 0))
        defer { harness.window.close() }
        #expect(harness.columnLayout.numericColumns == [false, false, false, false])
        try harness.commit([.modelInsert(id: Self.modelID, index: 0, items: (0..<5).map { Self.row($0) })])
        #expect(harness.columnLayout.numericColumns == [true, false, false, false], "integer cells make PID numeric")
        #expect(try harness.cell(row: 0, column: 0).alignment == .right)
        // A float column is numeric too; one text cell among the numbers makes the column text.
        try harness.commit([.modelInsert(id: Self.modelID, index: 5, items: [Self.row(5, pid: .float64(1.5))])])
        #expect(harness.columnLayout.numericColumns.first == true)
        try harness.commit([.modelInsert(id: Self.modelID, index: 6, items: [Self.row(6, pid: .string("n/a"))])])
        #expect(harness.columnLayout.numericColumns.first == false)
    }

    // MARK: - d

    @Test(arguments: [TypeRef.table, .tree])
    func theFirstTextColumnTakesTheSpareWidthAndNoHeadingIsCut(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.store(nodeType))
        defer { harness.window.close() }
        let table = harness.tableView
        func expectFitted(_ what: String) {
            let widths = harness.widths
            let headings = harness.headingWidths
            for (index, width) in widths.enumerated() {
                #expect(width >= headings[index], "\(what): heading \(index) is whole: \(width) for \(headings[index])")
            }
            // The columns fill the table's width: the spare went to a column, not to a gap.
            let filled = widths.reduce(0, +) + CGFloat(widths.count) * table.intercellSpacing.width
            let clip = harness.scrollView.contentView.bounds.width
            #expect(filled <= clip + 0.5 && filled >= clip - 2 * table.rect(ofColumn: 0).minX - 2, "\(what): \(filled) of \(clip)")
        }
        expectFitted("wide")
        let wide = harness.widths
        #expect(harness.columnLayout.flexibleColumn(of: 4) == 1, "Name is the first column that is not numeric")
        #expect(wide[1] > wide[0] && wide[1] > wide[2] && wide[1] > wide[3], "Name took the spare width: \(wide)")

        // Wider: only the text column grows. Narrower: it gives the width back.
        harness.layout(width: 1300)
        expectFitted("wider")
        #expect(harness.widths[0] == wide[0] && harness.widths[2] == wide[2] && harness.widths[3] == wide[3])
        #expect(harness.widths[1] > wide[1])
        harness.layout(width: 900)
        #expect(harness.widths == wide, "the same widths at the same table width")

        // A table too narrow for its content, but wide enough for every heading: none is cut.
        let headings = harness.headingWidths.reduce(0, +)
        harness.layout(width: headings + 60)
        for (index, width) in harness.widths.enumerated() {
            #expect(width >= harness.headingWidths[index], "narrow: heading \(index): \(width)")
        }
    }

    @Test
    func whenEveryColumnIsNumericTheLastTakesTheSpareWidth() throws {
        let harness = try Harness(store: Self.store(units: ["count", "count", "bytes", "percent"]))
        defer { harness.window.close() }
        #expect(harness.columnLayout.numericColumns == [true, true, true, true])
        #expect(harness.columnLayout.flexibleColumn(of: 4) == 3)
        let widths = harness.widths
        #expect(widths[3] > widths[0] && widths[3] > widths[1] && widths[3] > widths[2], "\(widths)")
    }

    @Test
    func widthsFollowRowsAndHeadingsButNeverTheUsersOwn() throws {
        let harness = try Harness(store: Self.store())
        defer { harness.window.close() }
        let before = harness.widths
        // A longer cell widens its column (PID is not the flexible one).
        try harness.commit([.modelUpdate(id: Self.modelID, index: 0, items: [
            Self.row(0, pid: .unsignedInt(123_456_789_012)),
        ])])
        #expect(harness.widths[0] > before[0], "a wider figure widens its column: \(harness.widths[0])")
        #expect(harness.widths[1] < before[1], "and the text column gives that width up")
        // A new heading starts its column over, and is whole.
        let widened = harness.widths
        try harness.commit([
            .batch(id: Self.collectionID, properties: [
                (.columns, .list(["PID", "Name", "Resident set size (physical)", "CPU"].map { .string($0) })),
                (.columnUnits, Self.units(["none", "none", "bytes", "percent"])),
            ]),
        ])
        #expect(harness.widths[2] > widened[2] && harness.widths[2] >= harness.headingWidths[2])

        // While the user drags a divider nothing is computed; the drag makes the widths the user's.
        harness.columnLayout.isUserResizing = { _ in true }
        let dragged = harness.widths[0] + 37
        harness.tableView.tableColumns[0].width = dragged
        #expect(harness.columnLayout.userSized)
        harness.columnLayout.isUserResizing = { _ in false }
        try harness.commit([.modelUpdate(id: Self.modelID, index: 1, items: [
            Self.row(1, name: String(repeating: "a-very-long-process-name ", count: 4), pid: .unsignedInt(1)),
        ])])
        harness.layout(width: 1200)
        #expect(harness.tableView.tableColumns[0].width == dragged, "the user's width stays")
        #expect(harness.widths[2] >= harness.headingWidths[2])
        // Alignment still follows the rows: a hand-sized table is restyled, not resized.
        try harness.commit([.setProperty(id: Self.collectionID, property: .columnUnits, value: Self.units(["none", "count", "bytes", "percent"]))])
        #expect(harness.columnLayout.numericColumns == [true, true, true, true])
        #expect(harness.tableView.tableColumns[0].width == dragged)
    }

    /// A column with no heading and no content is not shown, and returns with its heading.
    @Test
    func aColumnWithNoHeadingAndNoContentIsHiddenUntilItHasOne() throws {
        var store = try Self.store(
            columns: Self.columns + [""], units: ["none", "none", "bytes", "percent", "none"], rows: 0
        )
        try store.modelInsert(id: Self.modelID, index: 0, items: (0..<12).map { i in
            ModelItem(itemID: ItemId(i + 1), value: .list([
                .unsignedInt(4400 + i), .string("process-\(i)"), .string("\(i + 1).2 MiB"), .string("\(i).0%"), .string(""),
            ]))
        })
        let harness = try Harness(store: store)
        defer { harness.window.close() }
        let columns = harness.tableView.tableColumns
        #expect(columns.count == 5, "the column is still the table's")
        #expect(columns.map(\.isHidden) == [false, false, false, false, true])
        // The shown columns fill the table as if it were not there.
        let clip = harness.scrollView.contentView.bounds.width
        let shownWidth = columns.filter { !$0.isHidden }.map(\.width).reduce(0, +) + 4 * harness.tableView.intercellSpacing.width
        #expect(abs(shownWidth - clip) <= 2 * max(0, harness.tableView.rect(ofColumn: 0).minX) + 1.5, "\(shownWidth) of \(clip)")
        // A heading brings it back, wide enough for the heading.
        let operations: [SemanticModel.Operation] = [.batchPropertySet(id: Self.collectionID, properties: [
            (.columns, .list((Self.columns + ["Tag"]).map { .string($0) })),
            (.columnUnits, Self.units(["none", "none", "bytes", "percent", "none"])),
        ])]
        var next = harness.store
        try next.apply(operations)
        _ = try harness.renderer.apply(
            transaction: Transaction(baseRevision: harness.store.revision, operations: operations), newStore: next
        )
        harness.store = next
        harness.window.contentView?.layoutSubtreeIfNeeded()
        let after = harness.tableView.tableColumns
        #expect(after.map(\.title) == Self.columns + ["Tag"])
        #expect(after.allSatisfy { !$0.isHidden })
        #expect(after[4].width >= ceil(after[4].headerCell.cellSize.width) - 0.5)
    }

    /// The pure rule: content gives way before any heading is cut, and the flexible column
    /// keeps a readable part of its content.
    @Test
    func contentGivesWayBeforeAHeading() {
        let headings: [CGFloat] = [40, 50, 70, 40]
        let contents: [CGFloat] = [60, 300, 90, 55]
        let readable = TablePresentation.readableTextWidth
        // Room for everything: the flexible column takes the rest.
        #expect(TableColumnLayout.distribute(headings: headings, contents: contents, flexible: 1, available: 600)
            == [60, 395, 90, 55])
        // Room for some of the content: every column gives some up, none below its heading,
        // and the flexible one is not squeezed to its heading while the others keep theirs.
        let tight = TableColumnLayout.distribute(headings: headings, contents: contents, flexible: 1, available: 400)
        #expect(zip(tight, headings).allSatisfy { $0 >= $1 }, "\(tight)")
        #expect(tight.reduce(0, +) <= 400 && tight.reduce(0, +) > 395, "\(tight)")
        #expect(tight[1] > readable && tight[0] < 60 && tight[2] < 90 && tight[3] < 55, "\(tight)")
        // No room: the headings, and the flexible column's readable width.
        #expect(TableColumnLayout.distribute(headings: headings, contents: contents, flexible: 1, available: 200)
            == [40, readable, 70, 40])
        // A flexible column whose content is short keeps no more than its content.
        #expect(TableColumnLayout.distribute(headings: headings, contents: [60, 64, 90, 55], flexible: 1, available: 100)
            == [40, 64, 70, 40])
        // A cell wider than the bound does not widen its column past it.
        #expect(TableColumnLayout.distribute(headings: [40, 40], contents: [5000, 10], flexible: 1, available: 2000)[0]
            == TablePresentation.maximumMeasuredWidth)
    }
}
