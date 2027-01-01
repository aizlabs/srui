//
// SpareHeightTests.swift
// RendererAppKitTests
//
// PX-073-G20 (§10, §22.4): where the height and the width of a Split's pane go. Two children of a
// Column that grow share the height left over by their weights, in every order, and a pane's Column
// is as wide as its pane although a Row in it wraps into less: before, AppKit's stack view gave
// the whole height to one of the two, and the Row held the Column at its widest line.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct SpareHeightTests {
    typealias Harness = RowBaselineAndLineHeightTests.Harness

    static let split = NodeId(40)
    static let list = NodeId(41)
    static let page = NodeId(42)
    static let figures = NodeId(43)
    static let upper = NodeId(50)
    static let lower = NodeId(60)

    /// A Split of a fixed list and a Column of [a Row of figures, two growing Columns].
    static func tree(weights: (Double, Double)) -> [SemanticModel.Operation] {
        let node = LayoutFitTests.node
        let surface = RowBaselineAndLineHeightTests.surface
        var ops: [SemanticModel.Operation] = [
            .createNode(id: surface, nodeType: .surface),
            node(NodeId(5), .column, surface, [LayoutFitTests.fill, (.grow, .float64(1))]),
            node(split, .split, NodeId(5), [(.grow, .float64(1)), (.splitAxis, .enumToken(.splitAxisSideBySide))]),
            node(list, .column, split, [LayoutFitTests.fill]),
            LayoutFitTests.text(NodeId(411), list, "An entry"),
            node(page, .column, split, [LayoutFitTests.fill, (.grow, .float64(4))]),
            node(figures, .row, page, []),
            LayoutFitTests.text(NodeId(431), figures, "CPU, % of one CPU"),
        ]
        for (id, weight) in [(upper, weights.0), (lower, weights.1)] {
            ops += [
                node(id, .column, page, [LayoutFitTests.fill, (.grow, .float64(weight))]),
                node(NodeId(id.value + 1), .row, id, []),
                LayoutFitTests.text(NodeId(id.value + 2), NodeId(id.value + 1), "Growing"),
                node(NodeId(id.value + 3), .spacer, id, []),
            ]
        }
        return ops
    }

    @Test(arguments: [(1.0, 1.0), (1.0, 2.0), (3.0, 1.0)], [CGFloat(500), 900])
    func growingChildrenShareTheHeightByTheirWeights(weights: (Double, Double), height: CGFloat) throws {
        let harness = try Harness(Self.tree(weights: weights))
        defer { harness.window.close() }
        for size in [height, height + 200, height] {
            harness.layout(width: 1000, height: size)
            let upper = try harness.rect(Self.upper), lower = try harness.rect(Self.lower), page = try harness.rect(Self.page)
            #expect(upper.height > 50 && lower.height > 50, "\(upper) \(lower)")
            #expect(abs(lower.height - upper.height * weights.1 / weights.0) <= 1.5, "\(size): \(upper.height) and \(lower.height)")
            #expect(abs(lower.minY - page.minY) <= 1, "to the pane's end: \(lower) in \(page)")
        }
        // One hidden: the other has it all.
        try harness.commit([.setProperty(id: Self.upper, property: .visibility, value: .enumToken(.visibilityCollapsed))])
        let lower = try harness.rect(Self.lower), figures = try harness.rect(Self.figures), page = try harness.rect(Self.page)
        #expect(abs(lower.minY - page.minY) <= 1 && figures.minY - lower.maxY < 20, "\(lower) under \(figures) in \(page)")
    }

    /// Two weights may be numbers and their quotient none, or next to nothing: the heavier child
    /// then has nearly all the height, and no constraint is made that AppKit refuses.
    @Test(arguments: [(1e-200, 1e200), (1e200, 1e-200), (5e-324, 1.7e308)])
    func weightsWhoseQuotientIsNoNumberStillShareTheHeight(weights: (Double, Double)) throws {
        let harness = try Harness(Self.tree(weights: weights))
        defer { harness.window.close() }
        harness.layout(width: 1000, height: 600)
        let upper = try harness.rect(Self.upper), lower = try harness.rect(Self.lower)
        let (heavy, light) = weights.0 > weights.1 ? (upper, lower) : (lower, upper)
        #expect(heavy.height > 300 && light.height < 100 && light.height > 0, "\(upper) \(lower)")
    }

    @Test(arguments: [CGFloat(760), 1145, 1728])
    func aPanesColumnIsAsWideAsItsPane(width: CGFloat) throws {
        let harness = try Harness(Self.tree(weights: (1, 1)))
        defer { harness.window.close() }
        harness.layout(width: width, height: 600)
        let split = try #require(try harness.view(Self.split) as? SemanticSplitView)
        let pane = try #require(split.pane(for: Self.page))
        let page = try harness.view(Self.page)
        #expect(abs(page.frame.width - pane.bounds.width) <= 1, "\(page.frame) in \(pane.bounds)")
        let row = try harness.rect(Self.figures), column = try harness.rect(Self.page)
        #expect(abs(row.width - column.width) <= 1, "the Row is as wide as its Column: \(row) in \(column)")
    }
}
