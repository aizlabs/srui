// HiddenPageTableTests.swift
// A model-backed table on a Tabs page that is not shown still follows its model (§8, §22.5): when
// the page is shown again its cells are the committed ones, before any later update.
import AppKit
import Testing
@testable import RendererAppKit
import SemanticModel

@Suite(.timeLimit(.minutes(1)))
@MainActor
struct HiddenPageTableTests {
    typealias L = LayoutChangeContinuityTests
    typealias Op = SemanticModel.Operation

    static func row(_ index: UInt64, _ round: Int) -> ModelItem {
        ModelItem(itemID: ItemId(index + 1), value: .list([.string("disk \(index)"), .string("\(round).\(index) MiB")]))
    }

    static func text(of view: NSView?) -> String? {
        guard let view else { return nil }
        if let field = view as? NSTextField { return field.stringValue }
        return view.subviews.lazy.compactMap { text(of: $0) }.first
    }

    static func cells(_ table: NSTableView) -> [[String]] {
        (0..<table.numberOfRows).map { row in
            (0..<table.numberOfColumns).map { column in
                // The view the table holds, not one made for the question.
                text(of: table.view(atColumn: column, row: row, makeIfNecessary: false)) ?? "?"
            }
        }
    }

    @Test
    func aTableOnAHiddenPageShowsTheCommittedCellsWhenItsPageIsShownAgain() async throws {
        let ops: [Op] = [
            L.node(1, .surface, nil),
            .createModel(id: 7, modelType: .table, itemCount: 0),
            .modelInsert(id: 7, index: 0, items: (0..<12).map { Self.row($0, 0) }),
            L.node(2, .tabs, 1, [(.value, .itemID(tabsPageItemID(4))), (.grow, .float64(1))]),
            L.node(3, .column, 2, [(.label, .string("Processes"))]),
            L.node(4, .column, 2, [(.label, .string("Disks"))]),
            L.node(5, .table, 4, [
                (.modelRef, .unsignedInt(7)), (.columns, .list([.string("Device"), .string("Read total")])),
                (.selectionMode, .enumToken(.selectionModeSingle)),
            ]),
        ]
        let h = try L.Harness(ops, size: NSSize(width: 700, height: 500), shown: true)
        defer { h.tearDown() }
        let tabs = try #require(try h.view(2) as? SemanticTabsView)
        let table = try #require(try h.scroll(5).documentView as? NSTableView)
        func expected(_ round: Int) -> [[String]] { (0..<12).map { ["disk \($0)", "\(round).\($0) MiB"] } }
        func update(_ round: Int) throws {
            try h.commit([.modelUpdate(id: 7, index: 0, items: (0..<12).map { Self.row($0, round) })])
            h.layout()
        }
        h.window.display()
        #expect(Self.cells(table) == expected(0))
        table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)

        tabs.setSelectedPage(3)
        h.layout()
        for round in 1...5 {
            try update(round)
            h.window.display()
            await Task.yield()
        }
        tabs.setSelectedPage(4)
        h.layout()
        h.window.display()
        #expect(Self.cells(table) == expected(5), "the page shown again")
        try update(6)
        h.window.display()
        #expect(Self.cells(table) == expected(6), "the first update after it")
    }
}
