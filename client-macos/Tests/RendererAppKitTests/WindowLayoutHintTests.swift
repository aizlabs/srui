//
// WindowLayoutHintTests.swift
// RendererAppKitTests
//
// PX-073-G16 (§10, §22.4, §22.5): four generic layout rules a window of stacked regions relies
// on. Nothing here is srtop-specific and nothing is sent.
//
//  - A `maximum_size` hint narrows a Progress bar below the renderer's default least width, so a
//    compact meter's bar sits beside its figure; without the hint the default still holds.
//  - A `Scroll`'s content starts at the top: a short document sits at the top of the scroll view
//    and a long one opens at its first line.
//  - A metrics graph gives its natural height up before a window refuses to get shorter, down
//    to its least height, and takes it back when the window is tall again.
//  - A wrapping Row's reported height does not hold a window's height, while its lines still
//    hold the row to what its controls need.
//

import AppKit
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct WindowLayoutHintTests {
    static let surface = SplitRenderingTests.surfaceID
    static let column = NodeId(5)

    static func node(
        _ id: NodeId, _ type: TypeRef, _ parent: NodeId, _ properties: [(PropertyRef, Value)] = []
    ) -> SemanticModel.Operation {
        LayoutFitTests.node(id, type, parent, properties)
    }

    static func tree(_ children: [SemanticModel.Operation]) -> [SemanticModel.Operation] {
        [
            .createNode(id: surface, nodeType: .surface),
            node(column, .column, surface, [LayoutFitTests.fill, (.grow, .float64(1))]),
        ] + children
    }

    @Test
    func aMaximumSizeHintNarrowsAProgressBarAndTheDefaultWidthHoldsWithoutOne() throws {
        let (hinted, plain) = (NodeId(10), NodeId(11))
        let (renderer, _, _) = try LayoutFitTests.mounted(Self.tree([
            Self.node(NodeId(6), .row, Self.column),
            Self.node(NodeId(7), .text, NodeId(6), [(.text, .string("CPU 26.1%"))]),
            Self.node(hinted, .progress, NodeId(6), [
                (.value, .float64(0.26)),
                (.minimumSize, .size(Size(width: 48, height: 0))),
                (.maximumSize, .size(Size(width: 48, height: 65_535))),
            ]),
            Self.node(NodeId(8), .row, Self.column),
            Self.node(plain, .progress, NodeId(8), [(.value, .float64(0.5))]),
        ]))
        let hintedBar = try #require(renderer.registry.view(for: hinted))
        let plainBar = try #require(renderer.registry.view(for: plain))
        #expect(abs(hintedBar.frame.width - 48) < 0.5, "the hint sets the bar's width: \(hintedBar.frame)")
        #expect(plainBar.frame.width >= 150 - 0.5, "the default least width holds: \(plainBar.frame)")
        #expect(LayoutFitTests.brokenRequiredConstraints(under: hintedBar.window!.contentView!).isEmpty)
    }

    @Test
    func aScrollsContentStartsAtTheTop() throws {
        let (short, long) = (NodeId(20), NodeId(30))
        var children = [
            Self.node(NodeId(9), .row, Self.column, [(.grow, .float64(1))]),
            Self.node(short, .scroll, NodeId(9), [(.grow, .float64(1)), (.minimumSize, .size(Size(width: 200, height: 300)))]),
            Self.node(NodeId(21), .text, short, [(.text, .string("The first line"))]),
            Self.node(long, .scroll, NodeId(9), [(.grow, .float64(1)), (.minimumSize, .size(Size(width: 200, height: 300)))]),
        ]
        for line in 0..<80 {
            children.append(Self.node(NodeId(100 + UInt64(line)), .text, long, [(.text, .string("Line \(line)"))]))
        }
        let (renderer, _, _) = try LayoutFitTests.mounted(Self.tree(children))
        // A short document sits at the top of its scroll view, not at its foot.
        let shortScroll = try #require(renderer.registry.view(for: short) as? NSScrollView)
        let first = try #require(renderer.registry.view(for: NodeId(21)))
        let scrollTop = shortScroll.convert(shortScroll.bounds, to: nil).maxY
        let firstTop = first.convert(first.bounds, to: nil).maxY
        #expect(shortScroll.contentView.isFlipped)
        #expect(scrollTop - firstTop < 12, "the first line is at the top: \(scrollTop) and \(firstTop)")
        // A long document opens at its first line.
        let longScroll = try #require(renderer.registry.view(for: long) as? NSScrollView)
        let lineZero = try #require(renderer.registry.view(for: NodeId(100)))
        #expect((longScroll.documentView?.frame.height ?? 0) > longScroll.contentView.bounds.height)
        #expect(abs(longScroll.contentView.bounds.origin.y) < 0.5, "not scrolled: \(longScroll.contentView.bounds)")
        let longTop = longScroll.convert(longScroll.bounds, to: nil).maxY
        let zeroTop = lineZero.convert(lineZero.bounds, to: nil).maxY
        #expect(lineZero.visibleRect.height > 0 && longTop - zeroTop < 12, "the first line is in view at the top")
    }

    @Test
    func aGraphAndAWrappingRowYieldHeightBeforeAWindowRefusesToShrink() {
        let stayPut = NSLayoutConstraint.Priority.windowSizeStayPut
        let graph = MetricsGraphView(frame: .zero)
        #expect(graph.contentCompressionResistancePriority(for: .vertical) < stayPut)
        #expect(graph.intrinsicContentSize.height == 140, "its natural height is unchanged")
        let row = WrappingRowView()
        #expect(row.contentCompressionResistancePriority(for: .vertical) < stayPut)
        #expect(
            row.contentCompressionResistancePriority(for: .horizontal) == WrappingRowView.rowCompressionPriority,
            "the single-line width's hold is unchanged"
        )
        // A control in a row keeps its own height: a button's resistance is above the window's.
        #expect(NSButton(title: "Done", target: nil, action: nil).contentCompressionResistancePriority(for: .vertical) > stayPut)
    }

    /// A graph under a wrapping Row of cards, over a list that must keep its rows: in a short
    /// window the graph gives its height up and the list keeps its own; in a tall one the graph
    /// has its natural height.
    @Test
    func aGraphInACardGivesItsHeightToAListThatMustKeepItsRows() throws {
        let (band, card, list) = (NodeId(40), NodeId(41), NodeId(50))
        let (renderer, _, _) = try LayoutFitTests.mounted(Self.tree([
            Self.node(band, .row, Self.column),
            Self.node(card, .column, band, [(.grow, .float64(1)), LayoutFitTests.fill]),
            Self.node(NodeId(42), .text, card, [(.text, .string("CPU"))]),
            Self.node(list, .scroll, Self.column, [(.grow, .float64(1)), (.minimumSize, .size(Size(width: 0, height: 270)))]),
            Self.node(NodeId(51), .text, list, [(.text, .string("A row"))]),
        ]))
        // A native graph view in the card, as a mounted metrics graph is: its natural height
        // and the mount's least height.
        let cardView = try #require(renderer.registry.view(for: card) as? NSStackView)
        let graph = MetricsGraphView(frame: .zero)
        graph.heightAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
        cardView.addArrangedSubview(graph)
        let window = try #require(cardView.window)
        let listView = try #require(renderer.registry.view(for: list))
        func layout(_ height: CGFloat) {
            window.setContentSize(NSSize(width: 760, height: height))
            window.contentView?.layoutSubtreeIfNeeded()
            window.contentView?.layoutSubtreeIfNeeded()
        }
        layout(900)
        #expect(abs(graph.frame.height - 140) < 0.5, "natural height in a tall window: \(graph.frame)")
        layout(400)
        #expect(abs((window.contentView?.frame.height ?? 0) - 400) < 0.5, "the window got as short as asked")
        #expect(listView.frame.height >= 270 - 0.5, "the list keeps its rows: \(listView.frame)")
        #expect(graph.frame.height < 140 - 0.5 && graph.frame.height >= 48 - 0.5, "the graph gave height up: \(graph.frame)")
        layout(900)
        #expect(abs(graph.frame.height - 140) < 0.5, "and takes it back: \(graph.frame)")
    }
}
