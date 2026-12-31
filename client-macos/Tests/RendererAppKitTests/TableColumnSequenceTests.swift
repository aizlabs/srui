//
// TableColumnSequenceTests.swift
// RendererAppKitTests
//
// PX-073-G15 R3 (§8, §10, §22.4, §22.5, §23): the columns of a Table and a Tree through long
// random sequences of what a server commits and what a user does. A server inserts, removes,
// renames and reorders columns, empties and fills them and updates rows; a user drags columns,
// sizes them, scrolls and resizes the window. After every step:
//
//  - every column has its declared heading and, in every row in view, its own cell, styled as
//    its kind; the columns are in declared order, or in the user's until the declaration changes;
//  - a column is hidden only when it has no heading and nothing to read;
//  - while nobody sized a column no figure in view is cut;
//  - once the user has, every column keeps the width it had (a changed heading may widen its
//    own), and a new column is wide enough for its heading and its figures;
//  - every so often, while there is no order or width of the user's, a fresh mount scrolled to
//    the same place has the same columns, and none that is shown, or read as figures, only
//    there (a mount has read less than a table that was scrolled, so it may know less).
//
// The seeds are fixed, so a failure names a step that can be run again.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit
@testable import Collections

@Suite(.timeLimit(.minutes(1)))
@MainActor
struct TableColumnSequenceTests {
    typealias Harness = TableColumnPresentationTests.Harness
    static let node = TableColumnPresentationTests.collectionID
    static let model = TableColumnPresentationTests.modelID
    static let rowCount = 90

    struct Generator: RandomNumberGenerator {
        var state: UInt64
        mutating func next() -> UInt64 {
            state &+= 0x9E37_79B9_7F4A_7C15
            var z = state
            z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
            z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
            return z ^ (z >> 31)
        }
    }

    /// One column as the server means it.
    struct Column {
        var title: String
        var figures: Bool
        var cells: [String]
    }

    /// The collection as the server means it, with what the user did to it.
    @MainActor
    final class Sequence {
        var random: Generator
        let inline: Bool
        var columns: [Column] = []
        var serial = 0
        var harness: Harness!
        /// The user's order, and the widths each column had once the user sized one: by the
        /// identifier the client knows a column by.
        var order: [NSUserInterfaceItemIdentifier]?
        var widths: [NSUserInterfaceItemIdentifier: CGFloat]?
        var log: [String] = []

        init(_ nodeType: TypeRef, inline: Bool, seed: UInt64) throws {
            random = Generator(state: seed)
            self.inline = inline
            columns = (0..<4).map { made(figures: $0 != 0) }
            harness = try Harness(store: store(nodeType), width: 700)
        }

        var identifiers: [NSUserInterfaceItemIdentifier] { TableCollectionAdapter.columnIdentifiers(for: columns.map(\.title)) }

        func below(_ count: Int) -> Int { Int(random.next() % UInt64(count)) }

        func cell(figures: Bool) -> String {
            serial += 1
            let filler = below(12) == 0 ? 1 + below(14) : 1
            return figures ? (below(9) == 0 ? "\u{2014}" : String(repeating: "7", count: filler) + "\(serial).0 MiB") : "t\(serial)" + String(repeating: "x", count: filler)
        }

        func made(figures: Bool) -> Column {
            serial += 1
            return Column(title: "H\(serial)" + (below(5) == 0 ? " with a longer heading" : ""), figures: figures,
                          cells: (0..<TableColumnSequenceTests.rowCount).map { _ in cell(figures: figures) })
        }

        var declaration: Value { .list(columns.map { .string($0.title) }) }
        func row(_ row: Int) -> Value { .list(columns.map { .string($0.cells[row]) }) }
        func item(_ index: Int) -> ModelItem { ModelItem(itemID: ItemId(UInt64(index) + 1), value: row(index)) }

        func store(_ nodeType: TypeRef) throws -> SemanticStore {
            var store = SemanticStore()
            try store.createNode(id: TableColumnPresentationTests.surfaceID, nodeType: .surface, properties: [
                (.paddingRole, .enumToken(.paddingRoleNone)), (.horizontalAlignment, .enumToken(.horizontalAlignmentFill)),
            ])
            var properties: [(PropertyRef, Value)] = [(.columns, declaration), (.grow, .float64(1))]
            if inline {
                properties.append((.items, .list((0..<TableColumnSequenceTests.rowCount).map(row))))
            } else {
                try store.createModel(id: model, modelType: nodeType, itemCount: 0)
                try store.modelInsert(id: model, index: 0, items: (0..<TableColumnSequenceTests.rowCount).map(item))
                properties.append((.modelRef, .unsignedInt(model.value)))
            }
            try store.createNode(id: node, nodeType: nodeType, parentID: TableColumnPresentationTests.surfaceID, properties: properties)
            return store
        }

        func commit(declaration changed: Bool, rows: Bool = true) throws {
            var operations: [SemanticModel.Operation] = []
            if changed {
                operations.append(.setProperty(id: node, property: .columns, value: declaration))
                // Headings that are what they were leave the user's order alone.
                if harness.store.getNode(node)?.getProperty(.columns) != declaration { order = nil }
            }
            if rows, inline {
                operations.append(.setProperty(id: node, property: .items, value: .list((0..<TableColumnSequenceTests.rowCount).map(row))))
            } else if rows {
                operations.append(.modelUpdate(id: model, index: 0, items: (0..<TableColumnSequenceTests.rowCount).map(item)))
            }
            try harness.commit(operations)
        }

        /// One step: a commit, or something the user does, and the layout pass that follows.
        func step() throws {
            let index = below(columns.count)
            let before = identifiers
            switch below(12) {
            case 0 where columns.count < 8:
                let place = below(columns.count + 1)
                log.append("insert at \(place)")
                columns.insert(made(figures: below(3) != 0), at: place)
                try commit(declaration: true)
            case 1 where columns.count > 2:
                log.append("remove \(index)")
                columns.remove(at: index)
                try commit(declaration: true)
            case 2, 3:
                // A sort arrow comes or goes, or the heading is another one, or none.
                let title = columns[index].title
                serial += 1
                columns[index].title = below(4) == 0 ? "" : title.hasSuffix(" \u{2193}") ? "N\(serial)" : title + " \u{2193}"
                guard columns.filter({ $0.title.isEmpty }).count <= 1 else {
                    columns[index].title = title
                    return
                }
                log.append("rename \(index) `\(title)` to `\(columns[index].title)`")
                try commit(declaration: true, rows: false)
                if let width = widths?.removeValue(forKey: before[index]) {
                    let native = harness.tableView.tableColumn(withIdentifier: identifiers[index])!
                    widths?[identifiers[index]] = max(width, ceil(native.headerCell.cellSize.width))
                }
            case 4:
                // The same cells under headings that changed places.
                let other = below(columns.count)
                log.append("swap the headings \(index) and \(other)")
                let title = columns[index].title
                columns[index].title = columns[other].title
                columns[other].title = title
                try commit(declaration: true, rows: false)
            case 5:
                let empty = columns[index].cells.contains { !$0.isEmpty }
                log.append(empty ? "empty \(index)" : "fill \(index)")
                columns[index].cells = columns[index].cells.map { _ in empty ? "" : cell(figures: columns[index].figures) }
                try commit(declaration: false)
            case 6:
                let row = below(TableColumnSequenceTests.rowCount)
                log.append("one cell of \(index), row \(row)")
                columns[index].cells[row] = cell(figures: columns[index].figures)
                try commit(declaration: false)
            case 7:
                let table = harness.tableView, target = below(columns.count)
                log.append("drag \(index) to \(target)")
                table.moveColumn(index, toColumn: target)
                order = table.tableColumns.map(\.identifier)
            case 8 where widths != nil || below(3) == 0:
                let table = harness.tableView
                let shown = table.tableColumns.indices.filter { !table.tableColumns[$0].isHidden }
                let place = shown[below(shown.count)], delta = CGFloat(below(200)) - 90
                log.append("size \(place) by \(delta)")
                TableColumnPresentationTests.resizeByHand(harness, column: place, by: delta)
                // The first time every width becomes the user's; then only the one that is resized.
                if widths == nil {
                    widths = Dictionary(uniqueKeysWithValues: shown.map { (table.tableColumns[$0].identifier, table.tableColumns[$0].width) })
                }
                widths?[table.tableColumns[place].identifier] = table.tableColumns[place].width
            case 9:
                let width = CGFloat(420 + below(700))
                log.append("window \(width)")
                harness.layout(width: width)
            default:
                let row = below(TableColumnSequenceTests.rowCount)
                log.append("scroll to \(row)")
                harness.tableView.scrollRowToVisible(row)
            }
            harness.window.contentView?.layoutSubtreeIfNeeded()
            // Which columns the widths are of: those that are still declared.
            widths = widths?.filter { identifiers.contains($0.key) }
        }

        var rowsInView: Range<Int> {
            let range = harness.tableView.rows(in: harness.tableView.visibleRect)
            return range.location..<min(harness.tableView.numberOfRows, range.location + range.length)
        }

        /// What is wrong now; empty when nothing is.
        func faults() throws -> [String] {
            var faults: [String] = []
            let table = harness.tableView, identifiers = identifiers
            let native = table.tableColumns
            guard native.map(\.identifier) == order ?? identifiers else {
                return ["order \(native.map(\.title)), declared \(columns.map(\.title)), the user's \(order != nil)"]
            }
            let rows = rowsInView
            guard rows.count > 3 else { return ["rows in view \(rows)"] }
            for (place, column) in native.enumerated() {
                let index = identifiers.firstIndex(of: column.identifier)!
                let meant = columns[index], numeric = harness.columnLayout.numericColumns[index]
                let name = "#\(index) `\(meant.title)`"
                if column.title != meant.title { faults.append("\(name) is titled `\(column.title)`") }
                let readable = !meant.title.isEmpty || rows.contains { !meant.cells[$0].isEmpty }
                if column.isHidden {
                    if readable { faults.append("\(name) is hidden") }
                    continue
                }
                let heading = ceil(column.headerCell.cellSize.width)
                // A user's width is the user's; any other is wide enough.
                let users = widths?[column.identifier]
                if let users {
                    let expected = max(users, column.minWidth)
                    if abs(column.width - expected) > 0.5 { faults.append("\(name) is \(column.width) wide, the user's \(expected)") }
                } else if column.width < heading {
                    faults.append("\(name): the heading needs \(heading) of \(column.width)")
                }
                if meant.figures, !numeric, rows.contains(where: { meant.cells[$0].hasSuffix("MiB") }) { faults.append("\(name) is not numeric") }
                if !meant.figures, numeric, rows.contains(where: { !meant.cells[$0].isEmpty }) { faults.append("\(name) is numeric") }
                for row in rows {
                    let cell = try harness.cell(row: row, column: place)
                    if cell.stringValue != meant.cells[row] {
                        faults.append("\(name) row \(row) shows `\(cell.stringValue)`, not `\(meant.cells[row])`")
                        break
                    }
                    if cell.alignment != (numeric ? .right : .natural) { faults.append("\(name) row \(row) is not styled as its kind") }
                    // In a table nobody sized, and for a column the user's table shows first now.
                    if users == nil, numeric, !cell.stringValue.isEmpty, column.width < TableColumnPresentationTests.needed(cell) {
                        faults.append("\(name) row \(row) `\(cell.stringValue)` is cut: \(column.width)")
                    }
                }
                if widths != nil, users == nil { widths![column.identifier] = column.width }
            }
            if harness.scrollView.hasHorizontalScroller != harness.columnLayout.columnsOverflow(table) {
                faults.append("the horizontal scroller is \(harness.scrollView.hasHorizontalScroller)")
            }
            return faults
        }

        /// How the columns differ from those of a fresh mount scrolled to the same row.
        func differences(from nodeType: TypeRef) throws -> [String] {
            let fresh = try Harness(store: harness.store, width: harness.window.contentView!.bounds.width)
            defer { fresh.window.close() }
            fresh.tableView.scroll(NSPoint(x: 0, y: harness.tableView.visibleRect.minY))
            fresh.window.contentView?.layoutSubtreeIfNeeded()
            var differences: [String] = []
            guard harness.tableView.tableColumns.map(\.title) == fresh.tableView.tableColumns.map(\.title) else { return ["the headings"] }
            for (place, (mine, theirs)) in zip(harness.tableView.tableColumns, fresh.tableView.tableColumns).enumerated() {
                if mine.isHidden, !theirs.isHidden { differences.append("`\(mine.title)` is hidden") }
                if fresh.columnLayout.numericColumns[place], !harness.columnLayout.numericColumns[place] {
                    differences.append("`\(mine.title)` is not numeric")
                }
            }
            return differences
        }
    }

    @Test(arguments: [TypeRef.table, .tree], [false, true])
    func columnsStayRightThroughRandomSequences(nodeType: TypeRef, inline: Bool) throws {
        for seed in [UInt64(2), 4] {
            let sequence = try Sequence(nodeType, inline: inline, seed: seed)
            defer { sequence.harness.window.close() }
            for step in 0..<40 {
                try sequence.step()
                var faults = try sequence.faults()
                if faults.isEmpty, step % 6 == 0, sequence.order == nil, sequence.widths == nil {
                    faults = try sequence.differences(from: nodeType).map { "a fresh mount: " + $0 }
                }
                guard faults.isEmpty else {
                    Issue.record("seed \(seed) step \(step): \(faults.prefix(4)); after \(sequence.log.suffix(8))")
                    break
                }
            }
        }
    }
}
