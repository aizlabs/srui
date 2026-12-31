//
// PaddedColumnTextTests.swift
// RendererAppKitTests
//
// PX-073-G15 (§10, §22.4): a Column's padding holds for a Text too long for it.
//
// A stack view keeps an arranged view inside its bounds, not inside its insets. A Text longer
// than the padded width of its Column used to wrap at the Column's full width and sit in the
// padding on both sides, 8 points left of the lines above and below it. No child of a Column
// is wider than the Column less its `padding_role`.
//
//  - A long Text and a short one in a padded Column in a Scroll in a Split's pane: both start at the padding and
//    the long one ends inside it, wrapped onto more lines.
//  - Changing `padding_role` moves both to the new padding.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct PaddedColumnTextTests {
    static let surface = SplitRenderingTests.surfaceID
    static let split = NodeId(2), left = NodeId(3)
    static let scroll = NodeId(4), column = NodeId(5), long = NodeId(6), short = NodeId(7)
    static let sentence = String(repeating: "Selected process: none, select a row to inspect it. ", count: 6)

    @Test
    func aLongTextWrapsInsideItsColumnsPadding() throws {
        let (renderer, store, layout) = try LayoutFitTests.mounted([
            .createNode(id: Self.surface, nodeType: .surface),
            // A Split's panes do not widen the window for their Text, as an inspector's does not.
            LayoutFitTests.node(Self.split, .split, Self.surface, [(.grow, .float64(1))]),
            LayoutFitTests.node(Self.left, .column, Self.split),
            LayoutFitTests.text(NodeId(30), Self.left, "Table"),
            LayoutFitTests.node(Self.scroll, .scroll, Self.split),
            LayoutFitTests.node(Self.column, .column, Self.scroll, [(.paddingRole, .enumToken(.paddingRoleNormal))]),
            LayoutFitTests.text(Self.long, Self.column, Self.sentence),
            LayoutFitTests.text(Self.short, Self.column, "History"),
        ])
        defer { renderer.registry.handle(for: Self.surface)?.window?.close() }
        func expectInside(_ padding: CGFloat, _ what: String) throws {
            let column = try #require(renderer.registry.view(for: Self.column))
            let long = try #require(renderer.registry.view(for: Self.long) as? NSTextField)
            let short = try #require(renderer.registry.view(for: Self.short) as? NSTextField)
            let longRect = long.alignmentRect(forFrame: long.frame), shortRect = short.alignmentRect(forFrame: short.frame)
            #expect(column.bounds.width > 100 && column.bounds.width < 760, "\(what): the column has its pane's width: \(column.bounds.width)")
            #expect(abs(longRect.minX - padding) < 0.75, "\(what): the long Text starts at the padding: \(longRect)")
            #expect(abs(shortRect.minX - padding) < 0.75, "\(what): the short Text starts at the padding: \(shortRect)")
            #expect(longRect.maxX <= column.bounds.width - padding + 0.75, "\(what): the long Text ends inside the padding: \(longRect) of \(column.bounds.width)")
            // It wrapped: more than one line high.
            #expect(longRect.height > shortRect.height * 1.5, "\(what): the long Text wraps: \(longRect.height) against \(shortRect.height)")
        }
        try expectInside(SemanticSpacing.normal, "normal padding")
        var next = store
        let op = SemanticModel.Operation.setProperty(id: Self.column, property: .paddingRole, value: .enumToken(.paddingRoleRelaxed))
        try op.apply(to: &next)
        _ = try renderer.apply(transaction: Transaction(baseRevision: store.revision, operations: [op]), newStore: next)
        layout()
        try expectInside(SemanticSpacing.relaxed, "relaxed padding")
    }
}
