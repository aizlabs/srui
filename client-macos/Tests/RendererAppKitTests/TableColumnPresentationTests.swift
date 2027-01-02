//
// TableColumnPresentationTests.swift
// RendererAppKitTests
//
// PX-073-G15 R3 (§8, §10, §22.4, §22.5, §23): how a standard Table, and a Tree with columns,
// look. Real NSTableView and NSOutlineView mounted through LayoutRenderer and driven by commits.
//
//  - Rows are 22 pt high and alternate; a List is untouched.
//  - A column is numeric when its `column_units` entry names a unit, or, without one, when the
//    cells the collection holds are numbers or figure strings (`12.0/s`, `18.4%`; a dash says
//    nothing, a name or a date makes it text). Its cells and heading are right-aligned and its
//    cells use tabular figures; other columns stay left-aligned. A change of the units or of
//    the rows restyles the same cell views.
//  - Each column is as wide as its heading and content; the first column that is not numeric
//    takes the spare width (the last one when all are numeric); no heading is cut while the
//    table is wide enough for all headings. Widths follow rows and headings, never while the
//    user drags a divider and never after the user sized a column.
//  - No figure is ever cut (second round): a numeric column gives up no width however narrow
//    the table and keeps a digit of headroom; text columns give up padding, then content;
//    what does not fit scrolls sideways under a horizontal scroller that is there exactly
//    while the columns are wider than the table. A column of dashes is as wide as its heading.
//  - A heading that gains or loses a sort arrow (`CPU`, `CPU ↓`) is never cut, also in a table
//    the user has sized: there only that column is widened.
//
// Widths are compared by relation (to a heading's own measure, to each other, to the table's
// width), never to a number of points.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit
@testable import Collections

@Suite(.timeLimit(.minutes(5)))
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
        #expect(harness.columnLayout.numericColumns == [true, true, true, true])
        #expect(name.alignment == .right && name.font == TablePresentation.numericFont, "a unit makes the column numeric")
        #expect(resident.alignment == .right && resident.font == TablePresentation.numericFont, "`none` over figure strings is numeric by its cells")
        #expect(table.tableColumns.map(\.headerCell.alignment) == [.right, .right, .right, .right])
        // Cleared: only the cells' own values decide. Names are text, figure strings are figures.
        try harness.commit([.clearProperty(id: Self.collectionID, property: .columnUnits)])
        #expect(harness.columnLayout.numericColumns == [true, false, true, true])
        #expect(name.alignment == .natural && table.tableColumns.map(\.headerCell.alignment) == [.right, .left, .right, .right])
    }

    @Test
    func aColumnWithoutRowsOrUnitIsTextUntilNumbersArrive() throws {
        let harness = try Harness(store: Self.store(units: nil, rows: 0))
        defer { harness.window.close() }
        #expect(harness.columnLayout.numericColumns == [false, false, false, false])
        try harness.commit([.modelInsert(id: Self.modelID, index: 0, items: (0..<5).map { Self.row($0) })])
        #expect(harness.columnLayout.numericColumns == [true, false, true, true], "number cells and figure strings make a column numeric")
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

    /// PX-073-G20: a narrow column of marks (its cells symbols or empty, whatever its heading is)
    /// before the names stays as wide as its heading and its marks need; the spare width is the
    /// column's that holds words.
    @Test(arguments: ["Rec", "\u{25CF}", ""])
    func aColumnOfMarksNeverTakesTheSpareWidth(heading: String) throws {
        // As a server adds a mark: the column is there with empty cells, then it is named and one
        // row has its symbol.
        var store = try Self.store(columns: ["", "Name", "Resident", "CPU"], units: nil, rows: 0)
        try store.modelInsert(id: Self.modelID, index: 0, items: (0..<30).map { Self.row($0, pid: .string("")) })
        let harness = try Harness(store: store)
        defer { harness.window.close() }
        try harness.commit([
            .setProperty(id: Self.collectionID, property: .columns, value: .list([heading, "Name", "Resident", "CPU"].map { .string($0) })),
            .modelUpdate(id: Self.modelID, index: 0, items: [Self.row(0, pid: .string("\u{1F534}"))]),
        ])
        #expect(harness.columnLayout.numericColumns.prefix(2) == [false, false])
        #expect(harness.columnLayout.flexibleColumn(of: 4) == 1)
        let widths = harness.widths
        #expect(widths[0] < 60 && widths[1] > 3 * widths[0], "\(widths)")
        // Also where no row in view has the mark.
        try harness.commit([.modelUpdate(id: Self.modelID, index: 0, items: [Self.row(0, pid: .string(""))])])
        #expect(harness.columnLayout.flexibleColumn(of: 4) == 1)
    }

    /// Two columns without a heading side by side, as where the names are not shown: the first is
    /// named and unnamed again. Each keeps its native column and the width the user gave it.
    @Test(arguments: [TypeRef.table, .tree])
    func adjacentUnnamedColumnsKeepTheirPlaces(nodeType: TypeRef) throws {
        func item(_ i: UInt64, mark: String, tag: String) -> ModelItem {
            ModelItem(itemID: ItemId(i + 1), value: .list([.string("process-\(i)"), .unsignedInt(4400 + i), .string(mark), .string(tag)]))
        }
        var store = try Self.store(nodeType, columns: ["Command", "PID", "Rec", "Tag"], units: nil, rows: 0)
        try store.modelInsert(id: Self.modelID, index: 0, items: (0..<20).map { item($0, mark: "\u{1F534}", tag: "Tagged") })
        let harness = try Harness(store: store)
        defer { harness.window.close() }
        let native = harness.tableView.tableColumns
        Self.resizeByHand(harness, column: 2, by: 23)
        Self.resizeByHand(harness, column: 3, by: 71)
        let widths = harness.widths
        try #require(harness.columnLayout.userSized && widths[2] != widths[3])
        func headings(_ titles: [String]) -> SemanticModel.Operation {
            .setProperty(id: Self.collectionID, property: .columns, value: .list(titles.map { .string($0) }))
        }
        for titles in [["Rec", ""], ["", ""], ["", "Tag"], ["", ""], ["Rec", ""], ["Rec", "Tag"]] {
            try harness.commit([headings(["Command", "PID"] + titles)])
            #expect(harness.tableView.tableColumns == native, "\(titles)")
            #expect(harness.widths == widths, "\(titles): \(harness.widths) for \(widths)")
        }
    }

    /// Another layout in which the column of marks stands elsewhere, with nothing in it: its own
    /// width goes with it, and not that of the column whose place it takes.
    @Test(arguments: [TypeRef.table, .tree])
    func anUnnamedColumnKeepsItsWidthInAnotherLayout(nodeType: TypeRef) throws {
        func item(_ i: UInt64, _ cells: [String]) -> ModelItem {
            ModelItem(itemID: ItemId(i + 1), value: .list([.unsignedInt(4400 + i)] + cells.map { .string($0) }))
        }
        var store = try Self.store(nodeType, columns: ["PID", "Rec", "Name", "Tag"], units: nil, rows: 0)
        try store.modelInsert(id: Self.modelID, index: 0, items: (0..<20).map { item($0, ["\u{1F534}", "process-\($0)", "Tagged"]) })
        let harness = try Harness(store: store)
        defer { harness.window.close() }
        Self.resizeByHand(harness, column: 1, by: 23)
        Self.resizeByHand(harness, column: 2, by: 60)
        Self.resizeByHand(harness, column: 3, by: 41)
        let (marks, names, tags) = (harness.widths[1], harness.widths[2], harness.widths[3])
        try #require(harness.columnLayout.userSized && Set([marks, names, tags]).count == 3)
        for titles in [["PID", "", "Name", ""], ["PID", "Resident", "", ""], ["PID", "Resident", "Rec", "Tag"]] {
            try harness.commit([.setProperty(id: Self.collectionID, property: .columns, value: .list(titles.map { .string($0) }))])
        }
        #expect(harness.widths[2] == marks && harness.widths[3] == tags, "\(harness.widths) for \(marks), \(names), \(tags)")
    }

    /// The pairing by itself: by name, then by place between the same neighbours, with the work of
    /// one walk. The widest table would otherwise hold the main thread for minutes.
    @Test
    func columnsArePairedByNameAndThenByPlace() {
        func paired(_ new: [String], with old: [String]) -> [Int?] {
            func names(_ titles: [String]) -> [NSUserInterfaceItemIdentifier?] {
                titles.map { $0.isEmpty ? nil : NSUserInterfaceItemIdentifier($0) }
            }
            return TableCollectionAdapter.pairedColumns(names(new), with: names(old))
        }
        #expect(paired(["PID", "", ""], with: ["PID", "Rec", ""]) == [0, 1, 2])
        #expect(paired(["PID", "Rec", ""], with: ["PID", "", ""]) == [0, 1, 2])
        #expect(paired(["PID", "CPU \u{2193}"], with: ["PID", "CPU"]) == [0, 1], "a heading that changed")
        #expect(paired(["PID", "Resident", "", "Name"], with: ["PID", "", "Name"]) == [0, nil, 1, 2], "one that came")
        #expect(paired(["PID", "", "Name"], with: ["PID", "Resident", "", "Name"]) == [0, 2, 3], "one that went")
        #expect(paired(["PID", "CPU", "", "Name"], with: ["PID", "", "Name", "CPU"]) == [0, 3, 1, 2], "one that moved with its neighbour")
        #expect(paired(["PID", "Resident", "", ""], with: ["PID", "", "Name", ""]) == [0, 2, 1, 3], "the unnamed ones moved up, another one is named")
        #expect(paired(["PID", "", "Name", ""], with: ["PID", "Resident", "", ""]) == [0, 2, 1, 3], "and back")
        #expect(paired(["", "", "A"], with: []) == [nil, nil, nil])
        let many = [String](repeating: "", count: 20_000)
        let clock = ContinuousClock()
        let taken = clock.measure { #expect(paired(["B"] + many, with: ["A"] + many) == Array(0...20_000)) }
        #expect(taken < .seconds(20), "\(taken)")
    }

    /// A column of marks that is named when its first mark comes, beside another column without a
    /// name: no native column changes places, the flexible column gives exactly what the marks
    /// take and has it back with the last one, and the column that still has nothing in it is
    /// not shown. In one commit, and cells first.
    @Test(arguments: [TypeRef.table, .tree], [true, false])
    func anUnnamedColumnIsKnownByItsPlace(nodeType: TypeRef, atOnce: Bool) throws {
        let names = ["PID", "", "Name", "Resident", "CPU", ""]
        func item(_ i: UInt64, mark: String = "", tag: String = "") -> ModelItem {
            ModelItem(itemID: ItemId(i + 1), value: .list([
                .unsignedInt(4400 + i), .string(mark), .string("process-\(i)"), .string("\(i + 1).2 MiB"), .string("\(i % 9).0%"), .string(tag),
            ]))
        }
        var store = try Self.store(nodeType, columns: names, units: nil, rows: 0)
        try store.modelInsert(id: Self.modelID, index: 0, items: (0..<30).map { item($0) })
        let harness = try Harness(store: store)
        defer { harness.window.close() }
        let native = harness.tableView.tableColumns
        func shown() -> [String] { harness.tableView.tableColumns.filter { !$0.isHidden }.map(\.title) }
        /// What the columns leave free beside them.
        func spare() -> CGFloat {
            let shown = harness.tableView.tableColumns.filter { !$0.isHidden }
            let taken = shown.map { $0.width + harness.tableView.intercellSpacing.width }.reduce(0, +)
            return harness.scrollView.contentView.bounds.width - 2 * harness.tableView.rect(ofColumn: 0).minX - taken
        }
        func commit(_ titles: [String], _ row: ModelItem) throws {
            let cells = SemanticModel.Operation.modelUpdate(id: Self.modelID, index: 0, items: [row])
            let headings = SemanticModel.Operation.setProperty(id: Self.collectionID, property: .columns, value: .list(titles.map { .string($0) }))
            if atOnce {
                try harness.commit([cells, headings])
            } else {
                try harness.commit([cells])
                try harness.commit([headings])
            }
            #expect(harness.tableView.tableColumns == native, "no column changes places for \(titles)")
            #expect((0..<1.001).contains(spare()), "\(spare()) points free beside \(shown())")
        }
        let before = harness.widths
        #expect(shown() == ["PID", "Name", "Resident", "CPU"])
        for _ in 0..<2 {
            try commit(["PID", "Rec", "Name", "Resident", "CPU", ""], item(0, mark: "\u{1F534}"))
            #expect(shown() == ["PID", "Rec", "Name", "Resident", "CPU"])
            let marked = harness.widths
            #expect(before[2] - marked[2] == marked[1] + harness.tableView.intercellSpacing.width, "\(before) \(marked)")
            #expect([0, 3, 4].allSatisfy { before[$0] == marked[$0] })
            #expect(try harness.cell(row: 0, column: 1).stringValue == "\u{1F534}" && harness.cell(row: 0, column: 2).stringValue == "process-0")
            try commit(["PID", "Rec", "Name", "Resident", "CPU", "Tag"], item(0, mark: "\u{1F534}", tag: "Tagged"))
            #expect(shown() == ["PID", "Rec", "Name", "Resident", "CPU", "Tag"])
            try commit(["PID", "", "Name", "Resident", "CPU", "Tag"], item(0, tag: "Tagged"))
            #expect(shown() == ["PID", "Name", "Resident", "CPU", "Tag"])
            try commit(names, item(0))
            #expect(shown() == ["PID", "Name", "Resident", "CPU"])
            #expect([0, 2, 3, 4].allSatisfy { harness.widths[$0] == before[$0] }, "\(harness.widths) was \(before)")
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

    // MARK: - e: the pure width rule (PX-073-G15, second round)

    static func text(_ heading: CGFloat, _ content: CGFloat, flexible: Bool = false) -> TableColumnLayout.ColumnDemand {
        .column(heading: heading, content: content, figure: content, numeric: false, flexible: flexible)
    }

    static func figures(_ heading: CGFloat, _ figure: CGFloat) -> TableColumnLayout.ColumnDemand {
        .column(heading: heading, content: figure, figure: figure, numeric: true, flexible: false)
    }

    /// Text columns: padding gives way first, then the flexible column's content, down to a
    /// readable part of it; no other text column gives up content, and no heading is cut.
    @Test
    func paddingThenContentGivesWayBeforeAHeading() {
        let padding = TablePresentation.cellPadding, least = TablePresentation.leastCellPadding
        let readable = TablePresentation.readableTextWidth
        let demands = [Self.text(40, 60 - padding), Self.text(50, 300 - padding, flexible: true), Self.text(70, 90 - padding), Self.text(40, 55 - padding)]
        #expect(demands.map(\.natural) == [60, 300, 90, 55])
        let tights = demands.map(\.tight)
        #expect(tights == [60, 300, 90, 55].map { $0 - (padding - least) })
        #expect(demands.map(\.floor) == [tights[0], readable, tights[2], tights[3]], "only the flexible column gives up content")
        func widths(_ available: CGFloat) -> [CGFloat] {
            TableColumnLayout.distribute(demands, flexible: 1, available: available)
        }
        // Room for everything: the flexible column takes the rest.
        #expect(widths(600) == [60, 395, 90, 55])
        // Just short: only padding is given up, and all of it before any content.
        let barely = widths(tights.reduce(0, +) + 6)
        #expect(zip(barely, tights).allSatisfy { $0 >= $1 }, "\(barely)")
        #expect(widths(tights.reduce(0, +)) == tights)
        // Room for some of the content: the flexible column gives some up, the others none.
        let tight = widths(400)
        #expect(zip(tight, demands).allSatisfy { $0 >= $1.floor } && tight[1] < tights[1], "\(tight)")
        #expect([0, 2, 3].allSatisfy { tight[$0] == tights[$0] }, "a text column that is not the flexible one keeps its content: \(tight)")
        #expect(tight.reduce(0, +) <= 400 && tight.reduce(0, +) > 395, "\(tight)")
        #expect(tight[1] > readable, "\(tight)")
        // No room: every text column's content, and the flexible column's readable width. The
        // table overflows, and scrolls sideways.
        #expect(widths(200) == [tights[0], readable, tights[2], tights[3]])
        #expect(widths(0) == [tights[0], readable, tights[2], tights[3]])
        // A flexible column whose content is short keeps no more than its content.
        let short = [Self.text(40, 52), Self.text(50, 60, flexible: true)]
        #expect(TableColumnLayout.distribute(short, flexible: 1, available: 10) == [52 + least, 60 + least])
        // A cell wider than the bound does not widen its column past it.
        #expect(TableColumnLayout.distribute([Self.text(40, 5000), Self.text(40, 10, flexible: true)], flexible: 1, available: 2000)[0]
            == TablePresentation.maximumMeasuredWidth)
    }

    /// A numeric column is rigid at every table width, and the text columns are at their floors
    /// before the columns are wider than the table.
    @Test
    func aNumericColumnGivesUpNoWidthHoweverNarrowTheTable() {
        let digit = TablePresentation.digitWidth, padding = TablePresentation.cellPadding
        #expect(digit > 0)
        // A figure wider than its heading, a heading wider than its figure, dashes only.
        let wideFigure = Self.figures(40, 90), wideHeading = Self.figures(80, 30)
        let dashes = TableColumnLayout.ColumnDemand.column(heading: 64, content: 13, figure: 0, numeric: true, flexible: false)
        #expect(wideFigure == .init(natural: 90 + digit + padding, tight: 90 + digit + padding, floor: 90 + digit + padding))
        #expect(wideHeading.natural == 80 && wideHeading.floor == 80)
        #expect(dashes.natural == 64 && dashes.floor == 64, "dashes only: as wide as its heading, no wider")
        // A heading shorter than a dash still shows the dash whole.
        #expect(TableColumnLayout.ColumnDemand.column(heading: 6, content: 13, figure: 0, numeric: true, flexible: false).natural == 13 + padding)

        let demands = [wideFigure, Self.text(50, 300, flexible: true), Self.text(70, 120), wideHeading, dashes]
        let rigid = [0, 3, 4]
        let floors = demands.map(\.floor).reduce(0, +)
        var previous: [CGFloat]?
        for available in stride(from: CGFloat(1000), through: 0, by: -7) {
            let widths = TableColumnLayout.distribute(demands, flexible: 1, available: available)
            for index in rigid {
                #expect(widths[index] == demands[index].natural, "numeric column \(index) at \(available): \(widths)")
            }
            #expect(zip(widths, demands).allSatisfy { $0 >= $1.floor }, "\(available): \(widths)")
            let total = widths.reduce(0, +)
            if total > available + 0.5 {
                // Wider than the table only once nothing more can be given up.
                #expect(available < floors && widths == demands.map(\.floor), "\(available): \(widths)")
            } else {
                #expect(available >= floors)
                #expect(total > available - 5, "the columns fill the table: \(total) of \(available)")
            }
            if let previous {
                #expect(zip(widths, previous).allSatisfy { $0 <= $1 }, "narrower table, no wider column")
            }
            previous = widths
        }
        // When every column is numeric the last takes the spare width, and still gives none up.
        let all = [wideFigure, wideHeading]
        #expect(TableColumnLayout.distribute(all, flexible: 1, available: 500) == [wideFigure.natural, 500 - wideFigure.natural])
        #expect(TableColumnLayout.distribute(all, flexible: 1, available: 20) == all.map(\.natural))
    }

    // MARK: - f: mounted, no figure is cut

    /// A Table (or Tree) of `rows` under `columns`.
    static func collection(
        _ nodeType: TypeRef = .table, columns: [String], units unitTokens: [String]? = nil, rows: [[Value]]
    ) throws -> SemanticStore {
        var store = try Self.store(nodeType, columns: columns, units: unitTokens, rows: 0)
        try store.modelInsert(id: modelID, index: 0, items: rows.enumerated().map { index, cells in
            ModelItem(itemID: ItemId(UInt64(index) + 1), value: .list(cells))
        })
        return store
    }

    static let deviceColumns = ["Device", "Kind", "Read", "Written", "Reads", "Writes", "Busy", "Queue", "Updated"]

    static func deviceRow(_ i: Int, read: String? = nil) -> [Value] {
        [
            .string(i % 3 == 0 ? "nvme0n1" : i % 3 == 1 ? "3proxy-volume-\(i)" : "loop\(i)"),
            .string(i % 2 == 0 ? "partition" : "whole disk"),
            .string(read ?? "\(300 + i).0 KiB/s"), .string("\(4 + i).1 MiB/s"),
            .string(i % 4 == 0 ? "\u{2014}" : "\(18 + i).\(i)/s"), .string("\(1_200 + i * 37)/s"),
            .string("\(i * 7 % 100).4%"), .unsignedInt(UInt64(i)), .string("2026-12-\(10 + i)"),
        ]
    }

    /// The rule for a column without a unit, over the cells of successive rows.
    static func holdsFigures(_ cells: [Value]) -> Bool {
        var evidence = TableColumnLayout.Evidence()
        for (row, cell) in cells.enumerated() { evidence.note(cell, in: .inline(row)) }
        return evidence.holdsFigures
    }

    /// The width a cell's text needs to be drawn whole in its font.
    static func needed(_ cell: NSTextField) -> CGFloat {
        let font = cell.font ?? TablePresentation.textFont
        return ceil((cell.stringValue as NSString).size(withAttributes: [.font: font]).width) + TablePresentation.leastCellPadding
    }

    @Test(arguments: [TypeRef.table, .tree])
    func aColumnOfFigureStringsIsNumericWithoutAUnit(nodeType: TypeRef) throws {
        // The pure rule, in both directions.
        for figure in ["2", "12.0/s", "18.4%", "460.0 KiB/s", "0 B", "-3.5", "\u{2212}3.5 %", "+1,024", "7/s"] {
            #expect(TablePresentation.cellKind(of: .string(figure)) == .figure, "\(figure)")
        }
        for text in ["3proxy", "nvme0n1", "2026-12-30", "loop0", "1.5 GiB of 8", "12:30", "KiB", " 2", "2 ", "n/a", "/s"] {
            #expect(TablePresentation.cellKind(of: .string(text)) == .text, "\(text)")
        }
        for blank in ["", "\u{2014}", "-", "\u{2013}"] {
            #expect(TablePresentation.cellKind(of: .string(blank)) == .blank, "\(blank)")
        }
        #expect(TablePresentation.cellKind(of: .unsignedInt(3)) == .figure && TablePresentation.cellKind(of: .bool(true)) == .text)
        #expect(Self.holdsFigures([.string("\u{2014}"), .string("12.0/s"), .float64(2)]))
        #expect(!Self.holdsFigures([.string("\u{2014}"), .string("")]), "dashes only: no figure makes it numeric")
        #expect(!Self.holdsFigures([]))
        #expect(!Self.holdsFigures([.string("12.0/s"), .string("3proxy")]), "one name among the figures: text")

        // Mounted, with no `column_units` at all, and with every unit `none`.
        for units in [nil, Array(repeating: "none", count: Self.deviceColumns.count)] as [[String]?] {
            let harness = try Harness(store: Self.collection(
                nodeType, columns: Self.deviceColumns, units: units, rows: (0..<12).map { Self.deviceRow($0) }
            ), width: 1300)
            defer { harness.window.close() }
            let expected = [false, false, true, true, true, true, true, true, false]
            #expect(harness.columnLayout.numericColumns == expected)
            #expect(harness.tableView.tableColumns.map(\.headerCell.alignment) == expected.map { $0 ? .right : .left })
            #expect(try harness.cell(row: 1, column: 2).alignment == .right)
            #expect(try harness.cell(row: 1, column: 2).font == TablePresentation.numericFont)
            #expect(try harness.cell(row: 1, column: 8).alignment == .natural, "a date is text")
            // In place: a name among the figures makes the column text, and its leaving numeric again.
            // (An outline reloads the rows of a model update, so the cell is asked for again.)
            try harness.commit([.modelUpdate(id: Self.modelID, index: 3, items: [
                ModelItem(itemID: ItemId(4), value: .list(Self.deviceRow(3, read: "3proxy"))),
            ])])
            #expect(harness.columnLayout.numericColumns[2] == false)
            let asText = try harness.cell(row: 1, column: 2)
            #expect(asText.alignment == .natural && asText.font == TablePresentation.textFont)
            #expect(harness.tableView.tableColumns[2].headerCell.alignment == .left)
            try harness.commit([.modelUpdate(id: Self.modelID, index: 3, items: [
                ModelItem(itemID: ItemId(4), value: .list(Self.deviceRow(3, read: "\u{2014}"))),
            ])])
            #expect(harness.columnLayout.numericColumns[2] == true, "a dash among the figures says nothing either way")
            #expect(try harness.cell(row: 1, column: 2).alignment == .right)
        }
    }

    @Test(arguments: [TypeRef.table, .tree])
    func noFigureIsCutInATableNarrowerThanItsNumericColumns(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.collection(
            nodeType, columns: Self.deviceColumns, rows: (0..<12).map { Self.deviceRow($0) }
        ), width: 1500)
        defer { harness.window.close() }
        let table = harness.tableView
        let numeric = harness.columnLayout.numericColumns.indices.filter { harness.columnLayout.numericColumns[$0] }
        try #require(numeric == [2, 3, 4, 5, 6, 7])
        func clipWidth() -> CGFloat { harness.scrollView.contentView.bounds.width }
        func expectFiguresWhole(_ what: String) throws {
            for column in numeric {
                let width = table.tableColumns[column].width
                #expect(width >= harness.headingWidths[column], "\(what): heading \(column)")
                for row in 0..<table.numberOfRows {
                    let cell = try harness.cell(row: row, column: column)
                    #expect(width >= Self.needed(cell), "\(what): `\(cell.stringValue)` needs \(Self.needed(cell)) of \(width)")
                    #expect(cell.frame.width >= Self.needed(cell) - 0.5, "\(what): the cell view itself: \(cell.frame)")
                }
            }
        }
        // Wide: everything fits, and there is no horizontal scroller.
        try expectFiguresWhole("wide")
        let wide = harness.widths
        #expect(!harness.columnLayout.columnsOverflow(table) && !harness.scrollView.hasHorizontalScroller)
        #expect(table.frame.width <= clipWidth() + 0.5)
        // A numeric column keeps a digit of headroom over its widest figure.
        for column in numeric where column != 7 {
            let widest = try (0..<table.numberOfRows).map { try harness.cell(row: $0, column: column).stringValue }
                .filter { !TablePresentation.isBlank($0) }
                .map { ceil(($0 + "0" as NSString).size(withAttributes: [.font: TablePresentation.numericFont]).width) }.max() ?? 0
            #expect(wide[column] >= widest + TablePresentation.leastCellPadding, "column \(column): a digit of headroom")
        }

        // Narrower than the numeric columns alone need: they keep their widths, the text columns
        // are down to their floors, and what does not fit scrolls sideways.
        let figuresWidth = numeric.map { wide[$0] }.reduce(0, +)
        harness.layout(width: max(340, figuresWidth - 80))
        try #require(clipWidth() < figuresWidth, "the fixture is narrower than its figures: \(clipWidth()) for \(figuresWidth)")
        try expectFiguresWhole("narrow")
        for column in numeric {
            #expect(harness.widths[column] == wide[column], "numeric column \(column) gave up no width")
        }
        for column in [0, 1, 8] {
            #expect(harness.widths[column] < wide[column] || column != 0, "text column \(column)")
            #expect(harness.widths[column] >= harness.headingWidths[column], "text heading \(column) is whole")
        }
        #expect(harness.columnLayout.columnsOverflow(table))
        #expect(harness.scrollView.hasHorizontalScroller, "what does not fit scrolls sideways")
        #expect(table.frame.width > clipWidth() + 0.5, "the table is wider than its clip view: \(table.frame.width) in \(clipWidth())")
        // The header is as wide as the columns and scrolls with them.
        let header = try #require(table.headerView)
        #expect(abs(header.frame.width - table.frame.width) < 0.5)
        // The way a scroll wheel and the scroller scroll: through the scroll view.
        table.scroll(NSPoint(x: 40, y: 0))
        let headingX = header.convert(header.headerRect(ofColumn: 4), to: nil).minX
        let columnX = table.convert(table.rect(ofColumn: 4), to: nil).minX
        #expect(abs(headingX - columnX) < 0.5, "the header scrolled with the columns: \(headingX) over \(columnX)")
        #expect(abs(harness.scrollView.contentView.bounds.minX - 40) < 0.5)

        // Wide again: the scroller goes, the same widths come back.
        harness.layout(width: 1500)
        #expect(!harness.scrollView.hasHorizontalScroller && harness.widths == wide)

        // A figure that gains a digit after the first measure is not cut.
        let grown = "1" + (try harness.cell(row: 0, column: 2).stringValue)
        try harness.commit([.modelUpdate(id: Self.modelID, index: 11, items: [
            ModelItem(itemID: ItemId(12), value: .list(Self.deviceRow(11, read: "1" + "311.0 KiB/s"))),
        ])])
        #expect(try harness.cell(row: 11, column: 2).stringValue.count == grown.count)
        try expectFiguresWhole("a digit more")
    }

    /// A numeric column that holds dashes only is as wide as its heading, no wider: a dash gets
    /// no digit of headroom. (A heading shorter than the dash still shows the dash whole.)
    @Test
    func aColumnOfDashesIsAsWideAsItsHeading() throws {
        let rows: [[Value]] = (0..<6).map {
            [.string("disk-\($0)"), .string("\u{2014}"), .string("\u{2014}"), .string("\($0 + 1).5 MiB/s")]
        }
        let harness = try Harness(store: Self.collection(
            columns: ["Device", "Written", "W", "Read"],
            units: ["none", "bytes_per_second", "bytes_per_second", "bytes_per_second"], rows: rows
        ))
        defer { harness.window.close() }
        #expect(harness.columnLayout.numericColumns == [false, true, true, true])
        #expect(harness.widths[1] == harness.headingWidths[1], "dashes only: \(harness.widths[1]) for a heading of \(harness.headingWidths[1])")
        let dash = ceil(("\u{2014}" as NSString).size(withAttributes: [.font: TablePresentation.numericFont]).width)
        #expect(harness.widths[2] == max(harness.headingWidths[2], dash + TablePresentation.cellPadding), "a one-letter heading: \(harness.widths[2])")
        #expect(harness.widths[2] < dash + TablePresentation.cellPadding + TablePresentation.digitWidth, "no digit of headroom for a dash")
        #expect(harness.widths[3] > harness.headingWidths[3], "figures widen theirs")
    }

    /// Once the user has sized a column the widths are the user's at every table width; only the
    /// horizontal scroller still follows them.
    @Test
    func nothingIsComputedOnceTheUserHasSizedAColumn() throws {
        let harness = try Harness(store: Self.collection(
            columns: Self.deviceColumns, rows: (0..<12).map { Self.deviceRow($0) }
        ), width: 1500)
        defer { harness.window.close() }
        harness.columnLayout.isUserResizing = { _ in true }
        harness.tableView.tableColumns[2].width = harness.widths[2] + 31
        #expect(harness.columnLayout.userSized)
        harness.columnLayout.isUserResizing = { _ in false }
        let users = harness.widths
        harness.layout(width: 500)
        #expect(harness.widths == users, "no width moves, the flexible column's included")
        #expect(harness.scrollView.hasHorizontalScroller == harness.columnLayout.columnsOverflow(harness.tableView))
        #expect(harness.scrollView.hasHorizontalScroller, "the user's columns are wider than 500 pt")
        harness.layout(width: 1700)
        #expect(harness.widths == users)
        #expect(harness.scrollView.hasHorizontalScroller == harness.columnLayout.columnsOverflow(harness.tableView))
    }

    // MARK: - g: a heading that changes is never cut

    @Test(arguments: [TypeRef.table, .tree])
    func aHeadingThatGainsOrLosesASortArrowIsNeverCut(nodeType: TypeRef) throws {
        func columns(_ cpu: String) -> [SemanticModel.Operation] {
            [.batchPropertySet(id: Self.collectionID, properties: [
                (.columns, .list(["PID", "Name", "Resident", cpu].map { .string($0) })),
                (.columnUnits, Self.units(["none", "none", "bytes", "percent"])),
            ])]
        }
        func commit(_ harness: Harness, _ cpu: String) throws {
            let operations = columns(cpu)
            var next = harness.store
            try next.apply(operations)
            _ = try harness.renderer.apply(
                transaction: Transaction(baseRevision: harness.store.revision, operations: operations), newStore: next
            )
            harness.store = next
            harness.window.contentView?.layoutSubtreeIfNeeded()
        }
        func needed(_ title: String) -> CGFloat {
            let cell = NSTableHeaderCell(textCell: title)
            cell.alignment = .right
            return ceil(cell.cellSize.width)
        }
        try #require(needed("CPU \u{2193}") > needed("CPU"), "the arrow needs room")

        // A table nobody sized: the column is measured again for its new heading.
        let plain = try Harness(store: Self.store(nodeType, rows: 4))
        defer { plain.window.close() }
        for title in ["CPU \u{2193}", "CPU \u{2191}", "CPU", "CPU \u{2193}"] {
            try commit(plain, title)
            let column = try #require(plain.tableView.tableColumns.last)
            #expect(column.title == title && column.headerCell.alignment == .right)
            #expect(column.width >= needed(title), "\(title): \(column.width) for \(needed(title))")
            #expect(column.width >= ceil(column.headerCell.cellSize.width))
        }

        // A table the user sized, with the CPU column exactly as wide as `CPU`: only that column
        // is widened, to its new heading; the others keep the user's widths.
        let sized = try Harness(store: Self.store(nodeType, rows: 4))
        defer { sized.window.close() }
        sized.columnLayout.isUserResizing = { _ in true }
        try #require(sized.tableView.tableColumns.count == 4)
        sized.tableView.tableColumns[0].width = sized.widths[0] + 23
        sized.tableView.tableColumns[3].width = needed("CPU")
        #expect(sized.columnLayout.userSized)
        sized.columnLayout.isUserResizing = { _ in false }
        let users = sized.widths
        try commit(sized, "CPU \u{2193}")
        #expect(sized.tableView.tableColumns[3].title == "CPU \u{2193}")
        #expect(sized.widths[3] >= needed("CPU \u{2193}"), "the arrow is not cut: \(sized.widths[3])")
        #expect(sized.widths[0] == users[0] && sized.widths[2] == users[2], "the user's other widths stay")
        // Losing the arrow narrows nothing, and an unchanged heading moves nothing.
        let withArrow = sized.widths
        try commit(sized, "CPU")
        #expect(sized.widths[3] == withArrow[3] && sized.widths[0] == users[0])
        sized.columnLayout.isUserResizing = { _ in true }
        sized.tableView.tableColumns[3].width = 12
        sized.columnLayout.isUserResizing = { _ in false }
        try sized.commit([.modelUpdate(id: Self.modelID, index: 0, items: [Self.row(0, pid: .unsignedInt(7))])])
        #expect(sized.widths[3] == 12, "a heading that did not change is the user's to cut")
    }

    // MARK: - Review findings on #169

    /// Rows already in the model are measured when they are scrolled to: no commit arrives, yet a
    /// longer figure further down is whole and a column whose first cells are empty appears.
    @Test(arguments: [TypeRef.table, .tree])
    func aRowScrolledToIsMeasuredWithoutACommit(nodeType: TypeRef) throws {
        let columns = ["PID", "Name", "Resident", ""]
        var store = try Self.store(nodeType, columns: columns, units: ["none", "none", "bytes", "none"], rows: 0)
        var items: [ModelItem] = []
        for index in 0..<200 {
            let figure = index == 150 ? "123456789012.5 MiB" : "\(index % 9).2 MiB"
            let cells: [Value] = [
                .unsignedInt(UInt64(index)), .string("process-\(index)"), .string(figure), .string(index == 150 ? "tagged" : ""),
            ]
            items.append(ModelItem(itemID: ItemId(UInt64(index) + 1), value: .list(cells)))
        }
        try store.modelInsert(id: Self.modelID, index: 0, items: items)
        let harness = try Harness(store: store, width: 700)
        defer { harness.window.close() }
        let table = harness.tableView
        let before = harness.widths
        #expect(table.tableColumns[3].isHidden, "nothing in the rows in view, and no heading")

        table.scrollRowToVisible(150)
        harness.window.contentView?.layoutSubtreeIfNeeded()
        let figure = try harness.cell(row: 150, column: 2)
        #expect(figure.stringValue == "123456789012.5 MiB")
        #expect(harness.widths[2] >= Self.needed(figure), "\(harness.widths[2]) for \(Self.needed(figure))")
        #expect(harness.widths[2] > before[2])
        #expect(!table.tableColumns[3].isHidden, "its first cell is in view")

        // Scrolling back narrows nothing, so the columns do not move about.
        let after = harness.widths
        table.scrollRowToVisible(0)
        harness.window.contentView?.layoutSubtreeIfNeeded()
        #expect(harness.widths == after)
    }

    /// A refresh of the rows leaves the sideways scroller of a table that is too narrow.
    @Test(arguments: [TypeRef.table, .tree])
    func aRefreshKeepsTheSidewaysScrollerWhileTheColumnsOverflow(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.store(nodeType), width: 900)
        defer { harness.window.close() }
        // Figures alone wider than the least width of a Table's view (320 pt).
        let wide: [Value] = [.unsignedInt(1), .string("wide"), .string("12345678901234567890.5 MiB"), .string("1234567890.5%")]
        try harness.commit([.modelUpdate(id: Self.modelID, index: 1, items: [ModelItem(itemID: ItemId(2), value: .list(wide))])])
        harness.layout(width: 160)
        try #require(harness.columnLayout.columnsOverflow(harness.tableView))
        #expect(harness.scrollView.hasHorizontalScroller)
        for round in 0..<3 {
            try harness.commit([.modelUpdate(id: Self.modelID, index: 0, items: [Self.row(0, name: "renamed-\(round)")])])
            #expect(harness.scrollView.hasHorizontalScroller, "refresh \(round)")
        }
        let headings: Value = .list(["PID", "Name", "Resident", "CPU ↓"].map { .string($0) })
        try harness.commit([.batchPropertySet(id: Self.collectionID, properties: [
            (.columns, headings), (.columnUnits, Self.units(["none", "none", "bytes", "percent"])),
        ])])
        #expect(harness.scrollView.hasHorizontalScroller, "a changed heading")
        harness.layout(width: 900)
        #expect(!harness.scrollView.hasHorizontalScroller, "everything fits again")
    }

    // MARK: - Second review of #169

    /// The native columns by declared identifier: the same whatever order the user gave them.
    static func shape(_ harness: Harness) -> [String: String] {
        Dictionary(uniqueKeysWithValues: harness.tableView.tableColumns.map { column in
            (column.identifier.rawValue, "width \(column.width) hidden \(column.isHidden) heading \(column.headerCell.alignment.rawValue)")
        })
    }

    static func resizeByHand(_ harness: Harness, column: Int, by delta: CGFloat) {
        harness.columnLayout.isUserResizing = { _ in true }
        harness.tableView.tableColumns[column].width += delta
        harness.columnLayout.isUserResizing = { _ in false }
    }

    /// A column hidden for being empty shows its first cell also in a table the user has sized,
    /// whether the cell comes with a commit or is scrolled to; no width of the user's changes.
    @Test(arguments: [TypeRef.table, .tree], [false, true])
    func aHiddenColumnAppearsWithItsFirstCellInATableTheUserSized(nodeType: TypeRef, scrolled: Bool) throws {
        func cells(_ index: Int, _ tag: String) -> [Value] { [.string("process-\(index)"), .string(tag)] }
        let harness = try Harness(store: Self.collection(
            nodeType, columns: ["Name", ""], rows: (0..<200).map { cells($0, scrolled && $0 == 150 ? "tagged" : "") }
        ))
        defer { harness.window.close() }
        let tag = harness.tableView.tableColumns[1]
        try #require(tag.isHidden)
        Self.resizeByHand(harness, column: 0, by: -200)
        try #require(harness.columnLayout.userSized)
        let name = harness.widths[0]
        if scrolled {
            harness.tableView.scrollRowToVisible(150)
            harness.window.contentView?.layoutSubtreeIfNeeded()
        } else {
            try harness.commit([.modelUpdate(id: Self.modelID, index: 1, items: [
                ModelItem(itemID: ItemId(2), value: .list(cells(1, "tagged"))),
            ])])
        }
        #expect(!tag.isHidden, "its first cell is there to read")
        let cell = try harness.cell(row: scrolled ? 150 : 1, column: 1)
        #expect(cell.stringValue == "tagged" && tag.width >= Self.needed(cell), "\(tag.width) for \(Self.needed(cell))")
        #expect(harness.widths[0] == name, "the user's width stays")
    }

    /// A column of dashes whose first figure is far down becomes numeric when that row comes
    /// into view, and stays so: later refreshes, wherever the table is scrolled, do not turn it
    /// back. A text cell that is seen makes it text for as long as its row holds it.
    @Test(arguments: [TypeRef.table, .tree])
    func aFigureBelowManyDashesMakesItsColumnNumericForGood(nodeType: TypeRef) throws {
        let long = "123456789012345678901234567890.5 MiB"
        func cells(_ index: Int, _ rate: String? = nil) -> [Value] {
            [.string(rate ?? (index == 150 ? long : "\u{2014}")), .string("process-\(index)")]
        }
        func update(_ index: Int, _ rate: String?) -> SemanticModel.Operation {
            .modelUpdate(id: Self.modelID, index: UInt64(index), items: [
                ModelItem(itemID: ItemId(UInt64(index) + 1), value: .list(cells(index, rate))),
            ])
        }
        let harness = try Harness(store: Self.collection(nodeType, columns: ["Rate", "Name"], rows: (0..<200).map { cells($0) }), width: 340)
        defer { harness.window.close() }
        func show(_ row: Int) {
            harness.tableView.scrollRowToVisible(row)
            harness.window.contentView?.layoutSubtreeIfNeeded()
        }
        func expectFigure(_ what: String) throws {
            #expect(harness.columnLayout.numericColumns == [true, false], "\(what)")
            #expect(harness.tableView.tableColumns[0].headerCell.alignment == .right, "\(what)")
            let shown = harness.tableView.rows(in: harness.tableView.visibleRect).location
            let cell = try harness.cell(row: shown, column: 0)
            #expect(cell.alignment == .right && cell.font == TablePresentation.numericFont, "\(what)")
        }
        #expect(harness.columnLayout.numericColumns == [false, false], "dashes only: text")
        show(150)
        try expectFigure("in view")
        let figure = try harness.cell(row: 150, column: 0)
        #expect(figure.stringValue == long && harness.widths[0] >= Self.needed(figure), "not cut: \(harness.widths[0]) for \(Self.needed(figure))")
        #expect(harness.scrollView.hasHorizontalScroller, "the rest scrolls sideways")
        for row in [150, 0, 150, 0] {
            show(row)
            try harness.commit([update(3, "\u{2014}")])
            try expectFigure("refreshed at row \(row)")
        }
        // A name among the figures, off the first rows: text once seen, on every refresh.
        try harness.commit([update(120, "3proxy")])
        show(120)
        #expect(harness.columnLayout.numericColumns[0] == false)
        for row in [0, 150] {
            show(row)
            try harness.commit([update(3, "\u{2014}")])
            #expect(harness.columnLayout.numericColumns[0] == false, "still held at row 120, refreshed at row \(row)")
        }
        try harness.commit([update(120, "7.0 MiB")])
        try expectFigure("the name is gone")
    }

    /// The user may drag columns into another order: each keeps its own cells, alignment, font
    /// and width, and the order stays, through a refresh and for a row that is scrolled to. A
    /// changed declaration puts its own order back.
    @Test(arguments: [TypeRef.table, .tree])
    func draggedColumnsKeepTheirCellsKindWidthAndPlace(nodeType: TypeRef) throws {
        let columns = ["Name", "Kind", "Resident"]
        func cells(_ index: Int, _ resident: String? = nil) -> [Value] {
            [.string("process-\(index)"), .string("a kind of process"), .string(resident ?? (index == 150 ? "123456789012.5 MiB" : "\(index % 9).2 MiB"))]
        }
        let rows = (0..<200).map { cells($0) }
        let harness = try Harness(store: Self.collection(nodeType, columns: columns, rows: rows))
        defer { harness.window.close() }
        let table = harness.tableView
        let mounted = Self.shape(harness)
        table.moveColumn(2, toColumn: 0)
        #expect(table.tableColumns.map(\.title) == ["Resident", "Name", "Kind"])
        try harness.commit([.modelUpdate(id: Self.modelID, index: 1, items: [ModelItem(itemID: ItemId(2), value: .list(cells(1, "3.0 MiB")))])])
        #expect(table.tableColumns.map(\.title) == ["Resident", "Name", "Kind"], "the user's order")
        #expect(Self.shape(harness) == mounted, "each column as it was mounted")
        #expect(harness.columnLayout.numericColumns == [false, false, true], "in declared order")
        func expectCells(_ row: Int) throws {
            let resident = try harness.cell(row: row, column: 0), kind = try harness.cell(row: row, column: 2)
            #expect(resident.stringValue.hasSuffix("MiB") && resident.alignment == .right && resident.font == TablePresentation.numericFont)
            #expect(kind.stringValue == "a kind of process" && kind.alignment == .natural && kind.font == TablePresentation.textFont)
        }
        try expectCells(1)
        table.scrollRowToVisible(150)
        harness.window.contentView?.layoutSubtreeIfNeeded()
        try expectCells(150)
        let figure = try harness.cell(row: 150, column: 0)
        #expect(table.tableColumns[0].width >= Self.needed(figure), "the longer figure widened its own column")
        #expect(Self.shape(harness)["srui.column.Kind"] == mounted["srui.column.Kind"], "and no other text column")
        #expect(try harness.cell(row: 150, column: 1).stringValue == "process-150")
        try harness.commit([.setProperty(id: Self.collectionID, property: .columns, value: .list(["Name", "Kind", "Resident \u{2193}"].map { .string($0) }))])
        #expect(table.tableColumns.map(\.title) == ["Name", "Kind", "Resident \u{2193}"])
        #expect(try harness.cell(row: 150, column: 2).stringValue == "123456789012.5 MiB")
    }

    /// A Tree whose `columns` are cleared looks as one mounted without them.
    @Test(arguments: [false, true])
    func aTreeThatLosesItsHeadingsLooksAsOneMountedWithoutThem(sizedByHand: Bool) throws {
        let store = try Self.collection(.tree, columns: Self.deviceColumns, rows: (0..<12).map { Self.deviceRow($0) })
        let harness = try Harness(store: store, width: 400)
        defer { harness.window.close() }
        if sizedByHand { Self.resizeByHand(harness, column: 0, by: 300) }
        try #require(harness.scrollView.hasHorizontalScroller)
        harness.tableView.scroll(NSPoint(x: 60, y: 0))
        try harness.commit([.clearProperty(id: Self.collectionID, property: .columns)])
        let fresh = try Harness(store: harness.store, width: 400)
        defer { fresh.window.close() }
        func look(_ harness: Harness) -> [String] {
            let table = harness.tableView, scroll = harness.scrollView
            return [
                "header \(table.headerView != nil)", "scroller \(scroll.hasHorizontalScroller)", "hand \(harness.columnLayout.userSized)",
                "style \(table.columnAutoresizingStyle.rawValue)", "masks \(table.tableColumns.map(\.resizingMask.rawValue))",
                "hidden \(table.tableColumns.map(\.isHidden))", "widths \(harness.widths)", "table \(table.frame.width)", "x \(scroll.contentView.bounds.minX)",
            ]
        }
        #expect(look(harness) == look(fresh))
        // Its one column follows the window, as the fresh one's does.
        harness.layout(width: 700)
        fresh.layout(width: 700)
        #expect(look(harness) == look(fresh))
    }

    /// Without `columns` a Table's heading is its label: a label that changes or is cleared
    /// measures it again.
    @Test
    func aTableWithoutColumnsIsMeasuredForItsLabel() throws {
        var store = SemanticStore()
        try store.createNode(id: Self.surfaceID, nodeType: .surface, properties: [
            (.paddingRole, .enumToken(.paddingRoleNone)), (.horizontalAlignment, .enumToken(.horizontalAlignmentFill)),
        ])
        try store.createNode(id: Self.collectionID, nodeType: .table, parentID: Self.surfaceID, properties: [
            (.label, .string("Kind")), (.items, .list([.string("a"), .string("b")])), (.grow, .float64(1)),
        ])
        let harness = try Harness(store: store, width: 330)
        defer { harness.window.close() }
        #expect(!harness.scrollView.hasHorizontalScroller)
        let long = "A label that is much longer than the narrow pane the table stands in is wide"
        for operation in [
            SemanticModel.Operation.setProperty(id: Self.collectionID, property: .label, value: .string(long)),
            .clearProperty(id: Self.collectionID, property: .label),
        ] {
            try harness.commit([operation])
            let fresh = try Harness(store: harness.store, width: 330)
            defer { fresh.window.close() }
            #expect(harness.tableView.tableColumns.map(\.title) == fresh.tableView.tableColumns.map(\.title))
            #expect(harness.widths == fresh.widths && harness.widths[0] >= harness.headingWidths[0], "\(harness.widths)")
            #expect(harness.scrollView.hasHorizontalScroller == fresh.scrollView.hasHorizontalScroller)
        }
    }

    /// An inline table inside a Scroll is as high as its rows; a horizontal scroller that takes
    /// room of its own ("always show scroll bars") adds its height, so it covers no row.
    @Test(arguments: [TypeRef.table, .tree])
    func anInlineTableMakesRoomForAScrollerThatTakesRoom(nodeType: TypeRef) throws {
        let scrollID = NodeId(5), columnID = NodeId(6)
        var store = SemanticStore()
        try store.createNode(id: Self.surfaceID, nodeType: .surface)
        try store.createNode(id: scrollID, nodeType: .scroll, parentID: Self.surfaceID)
        try store.createNode(id: columnID, nodeType: .column, parentID: scrollID, properties: [
            (.horizontalAlignment, .enumToken(.horizontalAlignmentFill)),
        ])
        let figure = "123456789012345678901234567890"
        try store.createNode(id: Self.collectionID, nodeType: nodeType, parentID: columnID, properties: [
            (.columns, .list(["Name", "Read", "Written"].map { .string($0) })),
            (.items, .list((0..<4).map { .list([.string("disk-\($0)"), .string(figure), .string(figure)]) })),
        ])
        let harness = try Harness(store: store, width: 1000)
        defer { harness.window.close() }
        let scroll = harness.scrollView, table = harness.tableView
        scroll.scrollerStyle = .legacy
        func layout(_ width: CGFloat) {
            harness.layout(width: width)
            harness.window.contentView?.layoutSubtreeIfNeeded()
        }
        func rowsWhole() -> Bool {
            let last = table.convert(table.rect(ofRow: 3), to: scroll.contentView)
            return scroll.contentView.bounds.maxY >= last.maxY - 0.5
        }
        layout(1000)
        #expect(!scroll.hasHorizontalScroller && rowsWhole())
        let height = scroll.frame.height
        layout(400)
        try #require(scroll.hasHorizontalScroller)
        #expect(rowsWhole(), "the scroller covers no row: clip \(scroll.contentView.bounds), last row \(table.rect(ofRow: 3))")
        #expect(abs(scroll.frame.height - height - NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)) < 0.5)
        layout(1000)
        #expect(!scroll.hasHorizontalScroller && abs(scroll.frame.height - height) < 0.5, "and gives the room back")
        scroll.scrollerStyle = .overlay
        layout(400)
        #expect(scroll.hasHorizontalScroller && abs(scroll.frame.height - height) < 0.5, "an overlay scroller takes none")
    }

    // MARK: - Third review of #169

    /// Every name that was seen among a column's figures counts, not only the first: the column
    /// is text until the last of them is gone.
    @Test(arguments: [TypeRef.table, .tree])
    func aColumnIsTextWhileAnyNameThatWasSeenIsHeld(nodeType: TypeRef) throws {
        func item(_ index: Int, _ rate: String) -> ModelItem {
            ModelItem(itemID: ItemId(UInt64(index) + 1), value: .list([.string("process-\(index)"), .string(rate)]))
        }
        let harness = try Harness(store: Self.collection(nodeType, columns: ["Name", "Rate"], rows: (0..<200).map {
            [.string("process-\($0)"), .string($0 == 120 || $0 == 150 ? "3proxy" : "\($0).0 MiB")]
        }))
        defer { harness.window.close() }
        #expect(harness.columnLayout.numericColumns == [false, true], "the names are far down")
        for row in [120, 150, 0] {
            harness.tableView.scrollRowToVisible(row)
            harness.window.contentView?.layoutSubtreeIfNeeded()
        }
        #expect(harness.columnLayout.numericColumns == [false, false])
        try harness.commit([.modelUpdate(id: Self.modelID, index: 120, items: [item(120, "1.0 MiB")])])
        #expect(harness.columnLayout.numericColumns == [false, false], "row 150 still holds a name")
        try harness.commit([.modelUpdate(id: Self.modelID, index: 150, items: [item(150, "1.0 MiB")])])
        #expect(harness.columnLayout.numericColumns == [false, true])
    }

    /// A commit that changes the units, the columns and the rows is read as a whole: no width
    /// comes from the old rows under the new declarations.
    @Test(arguments: [TypeRef.table, .tree])
    func aCommitOfColumnsUnitsAndRowsIsMeasuredAsAFreshMountIs(nodeType: TypeRef) throws {
        let long = "123456789012345678901234567890"
        func rows(_ reversed: Bool) -> [[Value]] {
            (0..<8).map { [.string("disk-\($0)")] + (reversed ? [.string(long), .string("\($0)")] : [.string("\($0)"), .string(long)]) }
        }
        // The long figures stay in their place in the row; the headings over them change places.
        let harness = try Harness(store: Self.collection(
            nodeType, columns: ["Device", "Queue", "Written"], units: ["none", "count", "bytes"], rows: rows(false)
        ))
        defer { harness.window.close() }
        try harness.commit([
            .setProperty(id: Self.collectionID, property: .columnUnits, value: Self.units(["none", "bytes", "count"])),
            .setProperty(id: Self.collectionID, property: .columns, value: .list(["Device", "Written", "Queue"].map { .string($0) })),
            .modelUpdate(id: Self.modelID, index: 0, items: rows(true).enumerated().map { ModelItem(itemID: ItemId(UInt64($0.offset) + 1), value: .list($0.element)) }),
        ])
        let fresh = try Harness(store: harness.store)
        defer { fresh.window.close() }
        #expect(Self.shape(harness) == Self.shape(fresh))
    }

    /// In a table the user has sized a column that comes back has the width it had: hidden for
    /// losing its heading and its cells, or read as another kind while its cells are out of view.
    @Test(arguments: [TypeRef.table, .tree])
    func aColumnThatIsShownAgainKeepsTheUsersWidth(nodeType: TypeRef) throws {
        func columns(_ tag: String) -> SemanticModel.Operation {
            .setProperty(id: Self.collectionID, property: .columns, value: .list(["Name", tag].map { .string($0) }))
        }
        func item(_ tag: String) -> SemanticModel.Operation {
            .modelUpdate(id: Self.modelID, index: 1, items: [ModelItem(itemID: ItemId(2), value: .list([.string("one"), .string(tag)]))])
        }
        let harness = try Harness(store: Self.collection(nodeType, columns: ["Name", "Tag"], rows: (0..<200).map {
            [.string("process-\($0)"), .string($0 == 1 ? "7" : "")]
        }))
        defer { harness.window.close() }
        let tag = harness.tableView.tableColumns[1]
        Self.resizeByHand(harness, column: 1, by: 90)
        let width = tag.width
        try harness.commit([columns(""), item("")])
        #expect(tag.isHidden, "nothing to read")
        try harness.commit([item("8")])
        #expect(!tag.isHidden && tag.width == width, "\(tag.width), the user gave it \(width)")
    }

    /// A column that changes its kind while the cells it is shown for are out of view keeps the
    /// user's width, and is still shown.
    @Test(arguments: [TypeRef.table, .tree])
    func aColumnThatChangesItsKindOutOfViewKeepsTheUsersWidth(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.collection(nodeType, columns: ["Name", ""], rows: (0..<200).map {
            [.string("process-\($0)"), .string($0 == 120 ? "tagged" : "")]
        }))
        defer { harness.window.close() }
        let tag = harness.tableView.tableColumns[1]
        func show(_ row: Int) {
            harness.tableView.scrollRowToVisible(row)
            harness.window.contentView?.layoutSubtreeIfNeeded()
        }
        show(120)
        try #require(!tag.isHidden)
        Self.resizeByHand(harness, column: 1, by: 90)
        let width = tag.width
        show(0)
        for (units, numeric) in [(["none", "count"], true), (["none", "none"], false)] {
            try harness.commit([.setProperty(id: Self.collectionID, property: .columnUnits, value: Self.units(units))])
            #expect(harness.columnLayout.numericColumns == [false, numeric], "another kind")
            #expect(!tag.isHidden && tag.width == width, "out of view: \(tag.width) for \(width)")
            show(120)
            #expect(!tag.isHidden && tag.width == width, "in view: \(tag.width) for \(width)")
            show(0)
        }
    }

    // MARK: - Fourth review of #169

    /// Any list of headings is one a server may send, also one that spells out what a repeated
    /// heading is told apart by.
    @Test(arguments: [TypeRef.table, .tree])
    func headingsThatLookLikeRepeatedOnesAreColumnsOfTheirOwn(nodeType: TypeRef) throws {
        for headings in [["Rate", "Rate", "Rate.2"], ["Rate.2", "Rate", "Rate"], ["Rate", "Rate.2", "Rate", "Rate.2", "Rate.2.2"], ["", "column", "", "column.2"]] {
            #expect(Set(TableCollectionAdapter.columnIdentifiers(for: headings)).count == headings.count, "\(headings)")
            let harness = try Harness(store: Self.collection(nodeType, columns: headings, rows: [headings.indices.map { .string("cell-\($0)") }]))
            defer { harness.window.close() }
            for index in headings.indices {
                #expect(harness.tableView.tableColumns[index].title == headings[index])
                #expect(try harness.cell(row: 0, column: index).stringValue == "cell-\(index)")
            }
        }
        #expect(TableCollectionAdapter.columnIdentifiers(for: ["CPU", "CPU"]).map(\.rawValue) == ["srui.column.CPU", "srui.column#2.CPU"])
    }

    /// A heading that reads like a numbered repeat keeps its column, its width and its cells when
    /// such a repeat is declared beside it; the new column is measured for its own.
    @Test(arguments: [TypeRef.table, .tree])
    func aRepeatedHeadingTakesNothingFromOneThatLooksLikeIt(nodeType: TypeRef) throws {
        let figure = "123456789012345678901.5 MiB"
        for literal in ["Rate.2", "Rate#2"] {
            let harness = try Harness(store: Self.collection(nodeType, columns: ["Rate", literal], rows: [[.string("1.0 MiB"), .string("2.0 MiB")]]))
            defer { harness.window.close() }
            Self.resizeByHand(harness, column: 1, by: 71)
            let before = harness.widths
            try harness.commit([
                .setProperty(id: Self.collectionID, property: .columns, value: .list(["Rate", "Rate", literal].map { .string($0) })),
                .modelUpdate(id: Self.modelID, index: 0, items: [
                    ModelItem(itemID: ItemId(1), value: .list([.string("1.0 MiB"), .string(figure), .string("2.0 MiB")])),
                ]),
            ])
            #expect([harness.widths[0], harness.widths[2]] == before, "\(literal): \(harness.widths), before \(before)")
            let cell = try harness.cell(row: 0, column: 1)
            #expect(cell.stringValue == figure && harness.widths[1] >= Self.needed(cell), "\(literal): \(harness.widths)")
        }
    }

    /// A Tree's outline column has a least width of its own: a narrower column that is shown
    /// there for a while has the user's width again elsewhere, also when another one was resized
    /// meanwhile.
    @Test
    func aWidthTheOutlineColumnCannotHaveIsNotForgotten() throws {
        func declare(_ headings: [String]) -> [SemanticModel.Operation] {
            [.setProperty(id: Self.collectionID, property: .columns, value: .list(headings.map { .string($0) }))]
        }
        let harness = try Harness(store: Self.collection(.tree, columns: ["Name", "CPU", "Read"], rows: [[.string("a"), .string("b"), .string("c")]]))
        defer { harness.window.close() }
        Self.resizeByHand(harness, column: 1, by: 60 - harness.widths[1])
        try harness.commit(declare(["CPU", "Name", "Read"]))
        try #require(harness.widths[0] > 100, "the outline column's least width: \(harness.widths)")
        Self.resizeByHand(harness, column: 2, by: 25)
        let read = harness.widths[2]
        try harness.commit(declare(["Name", "CPU", "Read"]))
        #expect(harness.widths[1] == 60 && harness.widths[2] == read, "\(harness.widths)")
    }

    /// A heading that only reads differently reloads no cell of an inline Table's rows; columns
    /// that change places reload those AppKit holds.
    @Test
    func onlyColumnsThatChangePlacesReloadTheRowsOfAnInlineTable() throws {
        func items(_ rows: [[String]]) -> Value { .list(rows.map { .list($0.map { .string($0) }) }) }
        func headings(_ titles: [String]) -> SemanticModel.Operation {
            .setProperty(id: Self.collectionID, property: .columns, value: .list(titles.map { .string($0) }))
        }
        var store = SemanticStore()
        try store.createNode(id: Self.surfaceID, nodeType: .surface)
        try store.createNode(id: Self.collectionID, nodeType: .table, parentID: Self.surfaceID, properties: [
            (.columns, .list([.string("Name"), .string("Jobs (1)")])), (.items, items([["a", "1"], ["b", "2"]])),
        ])
        let harness = try Harness(store: store)
        defer { harness.window.close() }
        let adapter = try #require(harness.handle.modelAdapter as? TableCollectionAdapter)
        try harness.commit([headings(["Name", "Jobs (2)"])])
        #expect(adapter.lastRowUpdate == .none, "\(adapter.lastRowUpdate)")
        try harness.commit([headings(["Name", "Jobs (3)"]), .setProperty(id: Self.collectionID, property: .items, value: items([["a", "1"], ["b", "3"]]))])
        #expect(adapter.lastRowUpdate == .contentReload([1]), "the row that changed: \(adapter.lastRowUpdate)")
        try harness.commit([headings(["Jobs (3)", "Name"])])
        #expect(adapter.lastRowUpdate == .contentReload([0, 1]))
        #expect(try harness.cell(row: 1, column: 0).stringValue == "b" && harness.cell(row: 1, column: 1).stringValue == "3")
    }

    /// An untitled column is shown for a cell above the rows in view: it is wide enough for it.
    @Test(arguments: [TypeRef.table, .tree])
    func aColumnShownForACellOutOfViewIsWideEnoughForIt(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.collection(nodeType, columns: ["Name", ""], rows: (0..<200).map { [.string("p-\($0)"), .string("")] }))
        defer { harness.window.close() }
        Self.resizeByHand(harness, column: 0, by: -300)
        try #require(harness.columnLayout.userSized)
        harness.tableView.scrollRowToVisible(150)
        harness.window.contentView?.layoutSubtreeIfNeeded()
        func rowTenIsOutOfView() -> Bool {
            let rows = harness.tableView.rows(in: harness.tableView.visibleRect)
            return rows.location > 100 && NSLocationInRange(150, rows)
        }
        try #require(rowTenIsOutOfView() && harness.tableView.tableColumns[1].isHidden)
        try harness.commit([.modelUpdate(id: Self.modelID, index: 10, items: [
            ModelItem(itemID: ItemId(11), value: .list([.string("p-10"), .string("a rather long tag for one row")])),
        ])])
        #expect(rowTenIsOutOfView(), "the commit scrolled nothing")
        #expect(!harness.tableView.tableColumns[1].isHidden)
        let revealed = harness.widths[1]
        harness.tableView.scrollRowToVisible(10)
        harness.window.contentView?.layoutSubtreeIfNeeded()
        let cell = try harness.cell(row: 10, column: 1)
        #expect(revealed >= Self.needed(cell), "\(revealed) when it was shown, for \(Self.needed(cell))")
        #expect(harness.widths[1] == revealed)
    }

    /// A column added to a table the user has sized is wide enough for its heading and its
    /// figures, wherever it is inserted, and every other column keeps the user's width.
    @Test(arguments: [TypeRef.table, .tree], ["A long heading of a new column", "New"])
    func aColumnAddedToATableTheUserSizedGetsItsOwnWidth(nodeType: TypeRef, title: String) throws {
        let harness = try Harness(store: Self.collection(nodeType, columns: ["Name", "Read", "Written"], rows: (0..<8).map {
            [.string("disk-\($0)"), .string("\($0).0 MiB"), .string("\($0).0 MiB")]
        }))
        defer { harness.window.close() }
        Self.resizeByHand(harness, column: 1, by: 40)
        let before = harness.widths
        let figure = "123456789012345678901.5 MiB"
        try harness.commit([
            .setProperty(id: Self.collectionID, property: .columns, value: .list(["Name", title, "Read", "Written"].map { .string($0) })),
            .modelUpdate(id: Self.modelID, index: 0, items: (0..<8).map {
                ModelItem(itemID: ItemId($0 + 1), value: .list([.string("disk-\($0)"), .string(figure), .string("\($0).0 MiB"), .string("\($0).0 MiB")]))
            }),
        ])
        #expect([0, 2, 3].map { harness.widths[$0] } == before, "the user's widths: \(harness.widths), before \(before)")
        let cell = try harness.cell(row: 0, column: 1)
        #expect(cell.stringValue == figure && harness.widths[1] >= Self.needed(cell) && harness.widths[1] >= harness.headingWidths[1], "\(harness.widths)")
        // Its width is given once: later figures do not move it.
        let given = harness.widths
        try harness.commit([.modelUpdate(id: Self.modelID, index: 0, items: [
            ModelItem(itemID: ItemId(1), value: .list([.string("disk-0"), .string("9" + figure), .string("0"), .string("0")])),
        ])])
        #expect(harness.widths == given)
    }

    /// Once every column has the user's width no cell is measured any more, in a refresh or a
    /// scroll, while a column's kind still follows the cells.
    @Test(arguments: [TypeRef.table, .tree])
    func noCellIsMeasuredForAWidthThatIsTheUsers(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.collection(nodeType, columns: ["Name", "Read"], rows: (0..<200).map {
            [.string("disk-\($0)"), .string("\u{2014}")]
        }))
        defer { harness.window.close() }
        Self.resizeByHand(harness, column: 0, by: -50)
        let measured = harness.columnLayout.measuredCellCount
        #expect(measured > 0)
        harness.tableView.scrollRowToVisible(150)
        harness.window.contentView?.layoutSubtreeIfNeeded()
        try harness.commit([.modelUpdate(id: Self.modelID, index: 150, items: [
            ModelItem(itemID: ItemId(151), value: .list([.string("disk-150"), .string("7.0 MiB")])),
        ])])
        #expect(harness.columnLayout.numericColumns == [false, true])
        #expect(harness.columnLayout.measuredCellCount == measured)
    }

    /// A narrow column that was hidden comes back with a longer heading: the heading is whole,
    /// and a user's width that has room for it stays.
    @Test(arguments: [TypeRef.table, .tree], [CGFloat(-200), 150])
    func aHeadingThatReturnsLongerIsNotCut(nodeType: TypeRef, delta: CGFloat) throws {
        func commit(_ harness: Harness, _ title: String, _ cell: String) throws {
            try harness.commit([
                .setProperty(id: Self.collectionID, property: .columns, value: .list(["Name", title].map { .string($0) })),
                .modelUpdate(id: Self.modelID, index: 0, items: [ModelItem(itemID: ItemId(1), value: .list([.string("one"), .string(cell)]))]),
            ])
        }
        let harness = try Harness(store: Self.collection(nodeType, columns: ["Name", "CPU"], rows: [[.string("one"), .string("7%")]]))
        defer { harness.window.close() }
        let cpu = harness.tableView.tableColumns[1]
        Self.resizeByHand(harness, column: 1, by: delta)
        let width = cpu.width
        try commit(harness, "", "")
        try #require(cpu.isHidden)
        try commit(harness, "CPU usage \u{2193}", "7%")
        #expect(!cpu.isHidden && cpu.width == max(width, harness.headingWidths[1]), "\(cpu.width), was \(width)")
    }

    /// A column inserted before the first one: every other keeps the user's width, a Tree's old
    /// first one too although its outline column now shows the new one.
    @Test(arguments: [TypeRef.table, .tree])
    func aColumnInsertedFirstLeavesTheUsersWidths(nodeType: TypeRef) throws {
        let harness = try Harness(store: Self.collection(nodeType, columns: ["Name", "Read"], rows: [[.string("one"), .string("7.0 MiB")]]))
        defer { harness.window.close() }
        Self.resizeByHand(harness, column: 0, by: -310)
        Self.resizeByHand(harness, column: 1, by: 45)
        let before = harness.widths
        let figure = "123456789012345678901234567890"
        try harness.commit([
            .setProperty(id: Self.collectionID, property: .columns, value: .list(["PID", "Name", "Read"].map { .string($0) })),
            .modelUpdate(id: Self.modelID, index: 0, items: [ModelItem(itemID: ItemId(1), value: .list([.string(figure), .string("one"), .string("7.0 MiB")]))]),
        ])
        #expect(Array(harness.widths.dropFirst()) == before, "\(harness.widths), before \(before)")
        #expect(harness.widths[0] >= Self.needed(try harness.cell(row: 0, column: 0)))
    }
}
