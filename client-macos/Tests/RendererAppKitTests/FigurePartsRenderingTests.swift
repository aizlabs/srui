//
// FigurePartsRenderingTests.swift
// RendererAppKitTests
//
// PX-073-G20 (§10, §12.2, §22.4, §22.5, §23): rows of small graphs under one line of headings and
// over one time axis, built from standard nodes, in a window that is on screen.
//
//  - Graphs in a de-emphasized group of a de-emphasized group are parts of one figure: each draws
//    its lines edge to edge and states neither a scale nor a time axis, and all of one timeline end
//    at the newest value of any of them. A series that is over simply ends, and nothing is read
//    where nothing is drawn. A graph nobody can see, or with nothing in it, takes no frames.
//  - Rows that grow share the height of the Scroll they are in; from their least height on they
//    scroll, and what stands over and under the Scroll does not.
//  - The columns of the rows, the headings and the axis stay in line at every width, whatever the
//    texts say and also where the system's scroll bar takes room.
//  - A Text whose role is an Importance is body text with that emphasis.
//  - A button that a commit replaces, disables or takes away leaves the keyboard focus in its place,
//    also while the focus waits for it.
//

import AppKit
import Metrics
import MetricsFixtureSupport
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct FigurePartsRenderingTests {
    nonisolated static let figure = NodeId(3), headings = NodeId(4), list = NodeId(5), rows = NodeId(6), axis = NodeId(7)
    nonisolated static let headingCells = [NodeId(41), NodeId(42), NodeId(43)], axisCells = [NodeId(71), NodeId(72), NodeId(73)]
    static let epoch: UInt64 = 1_800_000_000_000, window: UInt64 = 900_000
    typealias Op = StoreOperation

    /// The nodes of row `index`.
    struct Row {
        let base: UInt64
        init(_ index: Int) { base = 1000 + UInt64(index) * 100 }
        func id(_ part: UInt64) -> NodeId { NodeId(base + part) }
        var row: NodeId { id(0) }
        var side: NodeId { id(1) }
        var name: NodeId { id(3) }
        var state: NodeId { id(4) }
        var stop: NodeId { id(5) }
        var remove: NodeId { id(6) }
        func cell(_ column: UInt64) -> NodeId { id(10 + column * 10) }
        func now(_ column: UInt64) -> NodeId { id(12 + column * 10) }
        func top(_ column: UInt64) -> NodeId { id(14 + column * 10) }
        func graph(_ column: UInt64) -> NodeId { id(15 + column * 10) }
        /// The model of the one series of the graph of `column`.
        func samples(_ column: UInt64) -> ModelId { ModelId(base * 10 + column * 40 + 1) }
    }

    static func role(_ token: EnumToken) -> (PropertyRef, Value) { (.role, .enumToken(token)) }
    static let deEmphasized = role(.importanceDeEmphasized)
    static let fill: (PropertyRef, Value) = (.horizontalAlignment, .enumToken(.horizontalAlignmentFill))
    static let grow: (PropertyRef, Value) = (.grow, .float64(1))
    static func spacing(_ token: EnumToken) -> (PropertyRef, Value) { (.spacingRole, .enumToken(token)) }
    static let fixed: [(PropertyRef, Value)] = [
        (.minimumSize, .size(Size(width: 160, height: 0))), (.maximumSize, .size(Size(width: 160, height: 65_535))),
    ]
    static let share: [(PropertyRef, Value)] = [(.preferredSize, .size(Size(width: 200, height: 0))), grow]

    static func text(_ id: NodeId, _ parent: NodeId, _ words: String, _ token: EnumToken = .textRoleCaption, _ more: [(PropertyRef, Value)] = []) -> Op {
        .createNode(id: id, nodeType: .text, parentID: parent, properties: [(.text, .string(words)), role(token)] + more)
    }

    /// A graph of one series whose values are `values`, a second apart up to `newest`.
    static func graph(_ row: Row, _ column: UInt64, newest: UInt64, values: [Double], top: Double) -> [Op] {
        let ns = MetricsFixtures.namespace, first = row.samples(column).value - 1
        typealias P = MetricsPropertyID
        let models = (1...18).map { Value.unsignedInt(first + $0) }
        var ops: [Op] = [.createModel(id: ModelId(first), modelType: ns.type(MetricsTypeID.seriesSet), itemCount: 0)]
        ops += (1...18).map { .createModel(id: ModelId(first + $0), modelType: ns.type(MetricsTypeID.sampleSeries), itemCount: 0) }
        ops += [
            .createModel(id: ModelId(first + 19), modelType: .table, itemCount: 0),
            .createNode(id: row.graph(column), nodeType: ns.seriesGraph, parentID: row.cell(column), properties: [
                (.label, .string("Graph")), (.valueDescription, .string("words")), (.modelRef, .unsignedInt(first)),
                (ns.property(P.epochUnixMs), .unsignedInt(epoch)), (ns.property(P.windowMs), .unsignedInt(window)),
                (ns.property(P.primaryAxis), share(top: top)), (ns.property(P.sampleModels), .list(models)),
            ]),
            .createNode(id: row.id(16 + column * 10), nodeType: .table, parentID: row.graph(column), properties: [
                (.columns, .list([.string("Series"), .string("Time"), .string("Value")])), (.modelRef, .unsignedInt(first + 19)),
            ]),
            .modelInsert(id: ModelId(first), index: 0, items: [ModelItem(itemID: ItemId(first), value: .null, properties: [
                ns.property(P.seriesKey): .string("cpu"), ns.property(P.seriesLabel): .string("CPU"),
                ns.property(P.unit): .string("percent"), ns.property(P.seriesAxis): .string("primary"),
                ns.property(P.sampleKind): .string("instant"), ns.property(P.samplesModel): .unsignedInt(first + 1),
                ns.property(P.intervalMs): .unsignedInt(1000), ns.property(P.subjectLabel): .string("one"),
            ])]),
        ]
        if !values.isEmpty { ops.append(append(row, column, at: 0, newest: newest, values.map { .float64($0) })) }
        return ops
    }

    static func share(top: Double) -> Value {
        let ns = MetricsFixtures.namespace
        typealias P = MetricsPropertyID
        return .record(SmallRecord(typeRef: ns.type(MetricsTypeID.axisSpec), properties: [
            Property(property: ns.property(P.unit), value: .string("percent")),
            Property(property: ns.property(P.axisIntent), value: .string("share")),
            Property(property: ns.property(P.rangeMin), value: .float64(0)),
            Property(property: ns.property(P.rangeMax), value: .float64(top)),
        ]))
    }

    static func append(_ row: Row, _ column: UInt64, at index: UInt64, newest: UInt64, _ values: [Value]) -> Op {
        .modelInsert(id: row.samples(column), index: index, items: values.enumerated().map { place, value in
            ModelItem(itemID: ItemId(newest - UInt64(values.count - 1 - place) * 1000), value: value)
        })
    }

    /// `count` rows, each ending 100 s before the one over it, in a figure of headings, a Scroll
    /// and an axis, over a closing line.
    static func tree(_ count: Int, names: [String] = []) -> [Op] {
        var ops: [Op] = [
            .createNode(id: 1, nodeType: .surface, properties: [(.paddingRole, .enumToken(.paddingRoleNormal))]),
            .createNode(id: 2, nodeType: .column, parentID: 1, properties: [fill, grow, spacing(.spacingRoleTight)]),
            .createNode(id: figure, nodeType: .column, parentID: 2, properties: [fill, grow, deEmphasized, spacing(.spacingRoleTight)]),
            .createNode(id: headings, nodeType: .row, parentID: figure, properties: [spacing(.spacingRoleRelaxed)]),
            text(headingCells[0], headings, "Process", .textRoleCaption, fixed),
            text(headingCells[1], headings, "CPU, % of one CPU", .textRoleCaption, share),
            text(headingCells[2], headings, "Memory", .textRoleCaption, share),
            .createNode(id: list, nodeType: .scroll, parentID: figure, properties: [grow, (.minimumSize, .size(Size(width: 0, height: 96)))]),
            .createNode(id: rows, nodeType: .column, parentID: list, properties: [fill, grow, spacing(.spacingRoleTight)]),
            .createNode(id: axis, nodeType: .row, parentID: figure, properties: [spacing(.spacingRoleRelaxed)]),
            .createNode(id: axisCells[0], nodeType: .spacer, parentID: axis, properties: fixed),
            .createNode(id: axisCells[1], nodeType: .row, parentID: axis, properties: share + [spacing(.spacingRoleTight)]),
            .createNode(id: axisCells[2], nodeType: .row, parentID: axis, properties: share + [spacing(.spacingRoleTight)]),
            text(NodeId(80), 2, "What is kept"),
        ]
        for (cell, base) in zip(axisCells.dropFirst(), [UInt64(74), 77]) {
            ops += [
                text(NodeId(base), cell, "15 min ago"), .createNode(id: NodeId(base + 1), nodeType: .spacer, parentID: cell, properties: [grow]),
                text(NodeId(base + 2), cell, "now"),
            ]
        }
        for index in 0..<count {
            let row = Row(index)
            ops += [
                .createNode(id: row.row, nodeType: .row, parentID: rows, properties: [
                    grow, spacing(.spacingRoleRelaxed), (.verticalAlignment, .enumToken(.verticalAlignmentFill)),
                ]),
                .createNode(id: row.side, nodeType: .column, parentID: row.row, properties: fixed + [spacing(.spacingRoleTight)]),
                .createNode(id: row.id(2), nodeType: .spacer, parentID: row.side, properties: [grow]),
                text(row.name, row.side, index < names.count ? names[index] : "process \(index)", .importanceEmphasized),
                text(row.state, row.side, "Recording since 14:36 UTC"),
                .createNode(id: row.stop, nodeType: .button, parentID: row.side, properties: [(.label, .string("Stop"))]),
                .createNode(id: row.remove, nodeType: .button, parentID: row.side, properties: [
                    (.label, .string("Remove")), (.visibility, .enumToken(.visibilityCollapsed)),
                ]),
                .createNode(id: row.id(7), nodeType: .spacer, parentID: row.side, properties: [grow]),
            ]
            for column in UInt64(0)...1 {
                ops += [
                    .createNode(id: row.cell(column), nodeType: .column, parentID: row.row, properties: share + [fill, deEmphasized, spacing(.spacingRoleTight)]),
                    .createNode(id: row.id(11 + column * 10), nodeType: .row, parentID: row.cell(column)),
                    text(row.now(column), row.id(11 + column * 10), "97.8%", .importanceEmphasized),
                    .createNode(id: row.id(13 + column * 10), nodeType: .spacer, parentID: row.id(11 + column * 10), properties: [grow]),
                    text(row.top(column), row.id(11 + column * 10), "100%"),
                ]
                ops += graph(row, column, newest: 2_000_000 - UInt64(index) * 100_000, values: (0..<300).map { Double(20 + $0 % 50) }, top: 100)
            }
        }
        return ops
    }

    /// The harness of the metrics tests with the tree of `count` rows, on screen.
    static func harness(_ count: Int, size: NSSize, names: [String] = []) throws -> MetricsHarness {
        var store = SemanticStore()
        try store.apply(tree(count, names: names))
        let harness = try MetricsHarness(store: store, capable: true)
        SurfacePresentation.forHostApplication().present(harness.window)
        harness.place(size)
        // Whatever the system says of motion: what moves here is the tests' own.
        for handle in harness.renderer.registry.allHandles { (handle.view as? MetricsGraphView)?.reduceMotionProvider = { false } }
        return harness
    }

    /// The alignment rect of a node's view in the window.
    static func rect(_ harness: MetricsHarness, _ id: NodeId) throws -> NSRect {
        let view = try #require(harness.view(id.value))
        return try #require(view.superview).convert(view.alignmentRect(forFrame: view.frame), to: nil)
    }

    static func graphs(_ harness: MetricsHarness, _ count: Int) throws -> [[MetricsGraphView]] {
        try (0..<count).map { row in try [0, 1].map { try #require(harness.graph(Row(row).graph($0).value)) } }
    }

    static func scroll(_ harness: MetricsHarness) throws -> NSScrollView { try #require(harness.view(list.value) as? NSScrollView) }

    // MARK: - The height

    /// However few rows there are, they fill what is between the headings and the axis, alike.
    @Test(arguments: [1, 2], [NSSize(width: 760, height: 560), NSSize(width: 1900, height: 1100)])
    func rowsShareTheWholeHeight(count: Int, size: NSSize) throws {
        let harness = try Self.harness(count, size: size)
        defer { harness.window.close() }
        for size in [size, NSSize(width: size.width, height: size.height + 120), size] {
            harness.place(size)
            let scroll = try Self.scroll(harness)
            #expect(abs((scroll.documentView?.frame.height ?? 0) - scroll.contentView.bounds.height) <= 1, "nothing to scroll")
            let heights = try (0..<count).map { try Self.rect(harness, Row($0).row).height }
            #expect(heights.max()! - heights.min()! <= 1.5, "\(heights)")
            #expect(abs(heights.reduce(0, +) + CGFloat(count - 1) * SemanticSpacing.tight - scroll.contentView.bounds.height) <= 2)
            for graph in try Self.graphs(harness, count).joined() {
                #expect(graph.bounds.height > heights[0] - 30, "the graph takes its row's height: \(graph.bounds.height) of \(heights[0])")
            }
            let content = try #require(harness.window.contentView).bounds.height
            #expect(scroll.frame.height > content - 140, "the page is full: \(scroll.frame.height)")
        }
    }

    /// Four rows that do not fit are as high as they can be at the least, and only they scroll.
    @Test
    func rowsScrollFromTheirLeastHeightOnUnderWhatStays() throws {
        let harness = try Self.harness(4, size: NSSize(width: 760, height: 330))
        defer { harness.window.close() }
        let scroll = try Self.scroll(harness), document = try #require(scroll.documentView)
        #expect(document.frame.height > scroll.contentView.bounds.height + 50)
        for graph in try Self.graphs(harness, 4).joined() {
            #expect(graph.bounds.height == MetricsGraphView.partHeight && graph.bounds.height == 62)
        }
        for row in 0..<4 { #expect((80...100).contains(try Self.rect(harness, Row(row).row).height)) }
        let fixed = [Self.headings, Self.axis, NodeId(80)]
        let before = try fixed.map { try Self.rect(harness, $0) }, top = try Self.rect(harness, Row(0).row)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: document.frame.height - scroll.contentView.bounds.height))
        scroll.reflectScrolledClipView(scroll.contentView)
        #expect(try fixed.map { try Self.rect(harness, $0) } == before, "the headings and the axis stay")
        #expect(try Self.rect(harness, Row(0).row).minY > top.minY + 50, "the rows do not")
        let last = try Self.rect(harness, Row(3).row), seen = scroll.convert(scroll.contentView.frame, to: nil)
        #expect(seen.insetBy(dx: -1, dy: -1).contains(last), "the last row whole at the end: \(last) in \(seen)")
        // A row that is taken away gives its height to the others once all fit.
        _ = try harness.commit((1...3).map { .setProperty(id: Row($0).row, property: .visibility, value: .enumToken(.visibilityCollapsed)) })
        harness.place(NSSize(width: 760, height: 330))
        #expect(abs(try Self.rect(harness, Row(0).row).height - scroll.contentView.bounds.height) <= 1)
    }

    /// Without a child that grows, a Scroll's short document keeps its own height at the top.
    @Test
    func aScrollWhoseContentDoesNotGrowStretchesNothing() throws {
        let harness = try Self.harness(1, size: NSSize(width: 760, height: 560))
        defer { harness.window.close() }
        let scroll = try Self.scroll(harness)
        _ = try harness.commit([.clearProperty(id: Self.rows, property: .grow)])
        harness.place(NSSize(width: 760, height: 560))
        #expect((scroll.documentView?.frame.height ?? 0) < scroll.contentView.bounds.height / 2)
        _ = try harness.commit([.setProperty(id: Self.rows, property: .grow, value: .float64(1))])
        harness.place(NSSize(width: 760, height: 560))
        #expect(abs((scroll.documentView?.frame.height ?? 0) - scroll.contentView.bounds.height) <= 1)
    }

    // MARK: - The columns

    /// The left edges and the widths of the three columns are the same in the headings, in each row
    /// and in the axis, whatever the texts say, and with either kind of scroll bar.
    @Test(arguments: [CGFloat(760), 1280], [NSScroller.Style.overlay, .legacy])
    func theColumnsStandInLine(width: CGFloat, style: NSScroller.Style) throws {
        let harness = try Self.harness(4, size: NSSize(width: width, height: 330), names: ["a"])
        defer { harness.window.close() }
        let scroll = try Self.scroll(harness)
        scroll.scrollerStyle = style
        func columns() throws -> [[NSRect]] {
            harness.place(NSSize(width: width, height: 330))
            return try ([Self.headingCells, Self.axisCells] + (0..<4).map { [Row($0).side, Row($0).cell(0), Row($0).cell(1)] })
                .map { try $0.map { try Self.rect(harness, $0) } }
        }
        func check(_ columns: [[NSRect]], _ when: String) {
            for line in columns {
                for (cell, first) in zip(line, columns[2]) {
                    #expect(abs(cell.minX - first.minX) <= 1 && abs(cell.maxX - first.maxX) <= 1, "\(when): \(line) under \(columns[2])")
                }
                #expect(abs(line[1].width - line[2].width) <= 1, "\(when): two columns of graphs, as wide as each other")
                #expect(line[0].width == 160, "\(when)")
            }
        }
        let first = try columns()
        check(first, "as mounted")
        #expect((scroll.contentView.bounds.width < scroll.bounds.width) == (style == .legacy), "a bar that takes room")
        _ = try harness.commit([
            .setProperty(id: Row(1).name, property: .text, value: .string("a-process-with-a-very-long-name-that-goes-on")),
            .setProperty(id: Row(1).state, property: .text, value: .string("Stopped 14:49:30 UTC")),
            .setProperty(id: Row(1).now(0), property: .text, value: .string("")),
            .setProperty(id: Row(2).now(0), property: .text, value: .string("12800.0%")),
            .setProperty(id: Row(1).stop, property: .visibility, value: .enumToken(.visibilityCollapsed)),
            .setProperty(id: Row(1).remove, property: .visibility, value: .enumToken(.visibilityVisible)),
        ])
        let second = try columns()
        check(second, "after the texts changed")
        #expect(second[2] == first[2], "the row over it has not moved")
    }

    /// A scroll bar that takes room is there only where there is something to scroll.
    @Test
    func aScrollBarThatTakesRoomIsThereWhenItIsNeeded() throws {
        let harness = try Self.harness(2, size: NSSize(width: 760, height: 560))
        defer { harness.window.close() }
        let scroll = try Self.scroll(harness)
        scroll.scrollerStyle = .legacy
        harness.place(NSSize(width: 760, height: 560))
        #expect(scroll.contentView.bounds.width == scroll.bounds.width)
        harness.place(NSSize(width: 760, height: 220))
        #expect(scroll.contentView.bounds.width < scroll.bounds.width)
    }

    /// A client without the graphs has a table in the place of each: as wide as its column, however
    /// narrow that is, never over the column beside it.
    @Test(arguments: [CGFloat(760), 1280])
    func theTablesInPlaceOfTheGraphsStayInTheirColumns(width: CGFloat) throws {
        var store = SemanticStore()
        try store.apply(Self.tree(2))
        let harness = try MetricsHarness(store: store, capable: false)
        defer { harness.window.close() }
        harness.place(NSSize(width: width, height: 560))
        for row in [Row(0), Row(1)] {
            let cells = try [row.cell(0), row.cell(1)].map { try Self.rect(harness, $0) }
            let tables = try [row.id(16), row.id(26)].map { try Self.rect(harness, $0) }
            #expect(harness.view(row.id(16).value) is NSScrollView)
            #expect(cells[0].maxX < cells[1].minX && abs(cells[0].width - cells[1].width) <= 1, "\(cells)")
            for (cell, table) in zip(cells, tables) { #expect(abs(table.maxX - cell.maxX) <= 1 && abs(table.minX - cell.minX) <= 1, "\(table) in \(cell)") }
        }
    }

    /// No Text of a row is cut or over another, at the least size too.
    @Test(arguments: [NSSize(width: 760, height: 330), NSSize(width: 1280, height: 852)])
    func nothingIsClipped(size: NSSize) throws {
        let harness = try Self.harness(4, size: size)
        defer { harness.window.close() }
        for handle in harness.renderer.registry.allHandles {
            guard let field = handle.view as? NSTextField, !field.isHiddenOrHasHiddenAncestor, !field.stringValue.isEmpty,
                  let container = field.superview else { continue }
            let needed = try #require(field.cell).cellSize(forBounds: NSRect(x: 0, y: 0, width: field.bounds.width, height: 1000))
            #expect(needed.height <= field.bounds.height + 0.5, "'\(field.stringValue)' is cut in \(field.bounds)")
            #expect(container.bounds.insetBy(dx: -3, dy: -1).contains(field.frame), "'\(field.stringValue)' is in its container")
        }
        for row in 0..<4 {
            let now = try Self.rect(harness, Row(row).now(0)), plot = try Self.rect(harness, Row(row).graph(0))
            #expect(now.minY >= plot.maxY, "the value is over the graph")
            let value = try #require(harness.view(Row(row).now(0).value) as? NSTextField), top = try #require(harness.view(Row(row).top(0).value) as? NSTextField)
            let baselines = [value, top].map { $0.convert(NSPoint(x: 0, y: $0.isFlipped ? $0.firstBaselineOffsetFromTop : $0.bounds.maxY - $0.firstBaselineOffsetFromTop), to: nil).y }
            #expect(abs(baselines[0] - baselines[1]) <= 0.5, "the value and the scale on one baseline: \(baselines)")
        }
    }

    // MARK: - The graphs

    @Test
    func aPartStatesNoScaleAndNoAxisAndDrawsEdgeToEdge() throws {
        let harness = try Self.harness(1, size: NSSize(width: 1280, height: 852))
        defer { harness.window.close() }
        let graph = try Self.graphs(harness, 1)[0][0]
        #expect(graph.isPart && graph.presentation == .plain)
        graph.display()
        #expect(graph.lastScaleLabels == nil && graph.lastTimeAxisLabels == nil && graph.lastPlainLegend?.entries.isEmpty == true)
        #expect(graph.lastGuideCount == 3 && graph.lastAreaFillCount == 1)
        #expect(graph.plotRect == NSRect(x: 0, y: 0, width: graph.bounds.width, height: graph.bounds.height - 1))
        // The same graph in a group that is in no other is a plain graph with both, in place.
        _ = try harness.commit([.clearProperty(id: Self.figure, property: .role)])
        #expect(!graph.isPart && graph.presentation == .plain && graph.naturalHeight == MetricsGraphView.deEmphasizedPlainHeight)
        graph.display()
        #expect(graph.lastScaleLabels?.primary == "100%" && graph.lastTimeAxisLabels != nil && graph.axisEnd == nil)
        _ = try harness.commit([.setProperty(id: Self.figure, property: .role, value: .enumToken(.importanceEmphasized))])
        #expect(!graph.isPart, "in a card it is the card's own")
        _ = try harness.commit([.setProperty(id: Self.figure, property: .role, value: .enumToken(.importanceDeEmphasized))])
        #expect(graph.isPart && graph.axisEnd == 2_000_000)
    }

    /// One instant is at one place in every graph of the figure, and stays there as one goes on.
    @Test
    func thePartsOfAFigureHaveOneTimeAxis() throws {
        let harness = try Self.harness(3, size: NSSize(width: 1280, height: 852))
        defer { harness.window.close() }
        let graphs = try Self.graphs(harness, 3)
        func edges() -> [[Int64]] {
            graphs.joined().compactMap { $0.currentLayout() }.map { [$0.leftOffset, $0.rightOffset] }
        }
        #expect(edges() == Array(repeating: [1_100_000, 2_000_000], count: 6))
        // The second row ended 100 s ago: its line ends there, and nothing is drawn after it.
        let layout = try #require(graphs[1][0].currentLayout()), width = Double(graphs[1][0].plotRect.width)
        let end = try #require(layout.series[0].segments.last?.last?.x)
        #expect(abs(end - width * 800 / 900) <= 1, "\(end) of \(width)")
        // Only the first goes on: the others' axes go with it, and their lines move.
        _ = try harness.commit([
            Self.append(Row(0), 0, at: 300, newest: 2_090_000, [.float64(50)]), Self.append(Row(0), 1, at: 300, newest: 2_090_000, [.float64(50)]),
        ])
        for graph in graphs.joined() { while graph.isAnimating { graph.animationTick() } }
        #expect(edges() == Array(repeating: [1_190_000, 2_090_000], count: 6))
        let later = try #require(graphs[1][0].currentLayout()?.series[0].segments.last?.last?.x)
        #expect(abs(end - later - width * 90 / 900) <= 1)
        // A graph of another timeline keeps its own.
        let other = NodeId(Row(2).graph(0).value)
        _ = try harness.commit([.setProperty(id: other, property: MetricsFixtures.namespace.property(MetricsPropertyID.windowMs), value: .unsignedInt(600_000))])
        #expect(graphs[2][0].currentLayout()?.rightOffset == 1_800_000)
    }

    /// No band, no marker: where a series is over there is nothing but the guide lines, also where
    /// it says why; a gap in the middle is drawn as in every graph. A reading there is `no sample`.
    @Test
    func aSeriesThatIsOverSimplyEnds() throws {
        let harness = try Self.harness(2, size: NSSize(width: 1280, height: 852))
        defer { harness.window.close() }
        let graph = try Self.graphs(harness, 2)[1][0]
        func colours(from: CGFloat, to: CGFloat) throws -> Set<String> {
            let image = try #require(graph.bitmapImageRepForCachingDisplay(in: graph.bounds))
            graph.cacheDisplay(in: graph.bounds, to: image)
            let y = image.pixelsHigh / 4
            return Set((Int(from * CGFloat(image.pixelsWide))..<Int(to * CGFloat(image.pixelsWide))).map { x in
                let colour = image.colorAt(x: x, y: y)?.usingColorSpace(.sRGB)
                return [colour?.redComponent, colour?.greenComponent, colour?.blueComponent, colour?.alphaComponent]
                    .map { "\(Int((($0 ?? 0) * 255).rounded()))" }.joined(separator: " ")
            })
        }
        #expect(try colours(from: 0.9, to: 0.99).count == 1 && colours(from: 0.9, to: 0.99) == colours(from: 0.01, to: 0.1))
        _ = try harness.commit([Self.append(Row(1), 0, at: 300, newest: 1_901_000, [.unsignedInt(GapReason.paused.rawValue)])])
        #expect(graph.currentLayout()?.series[0].gaps.map(\.isInLine) == [false])
        #expect(try colours(from: 0.9, to: 0.99) == colours(from: 0.01, to: 0.1), "a gap nothing follows is not shaded")
        _ = try harness.commit([Self.append(Row(1), 0, at: 301, newest: 1_990_000, [.float64(10)])])
        #expect(try colours(from: 0.91, to: 0.97) != colours(from: 0.01, to: 0.1), "one in the middle is")

        let over = try Self.graphs(harness, 2)[1][1]
        func read(_ fraction: CGFloat) throws -> MetricsReadout {
            let place = over.convert(NSPoint(x: fraction * over.bounds.width, y: over.bounds.midY), to: nil)
            harness.panel.surroundings.pointer = { harness.window.convertPoint(toScreen: place) }
            harness.panel.reconcile()
            return try #require(over.readout)
        }
        let last = try read(0.8)
        #expect(last.rows.map(\.name) == ["CPU"] && last.rows[0].value.hasSuffix("%"))
        let beyond = try read(0.95)
        #expect(beyond.rows[0].value == "no sample", "\(beyond)")
        #expect(beyond.title != last.title && over.lastCrosshairX != nil, "the line and the time under the pointer are there")
        harness.panel.surroundings.pointer = { nil }
        harness.panel.reconcile()
    }

    /// Where nothing is drawn nothing is read: from right after the newest value on, and where a
    /// series says why it is over. A graph that is no part of a figure says for three intervals what
    /// its newest value was, and a gap for as long as it lasts.
    @Test
    func nothingIsReadWhereNothingIsDrawn() throws {
        let harness = try Self.harness(2, size: NSSize(width: 1280, height: 852))
        defer { harness.window.close() }
        let over = try Self.graphs(harness, 2)[1][0]
        func read(_ offset: Int64, isPart: Bool) throws -> String {
            let snapshot = try #require(over.snapshot), figure = isPart ? try #require(over.figureBounds) : nil
            return try #require(MetricsReadout(snapshot, at: offset, utcOffsetSeconds: 0, figure: figure).rows.first).value
        }
        for offset in [Int64(1_900_001), 1_902_000, 1_903_000] {
            #expect(try read(offset, isPart: true) == "no sample")
            #expect(try read(offset, isPart: false).hasSuffix("%"))
        }
        #expect(try read(1_900_000, isPart: true).hasSuffix("%"), "the newest value itself")
        // The pointer and the arrow keys.
        func pointed(_ offset: Int64) throws -> String {
            let edges = try #require(over.currentLayout())
            over.movePointer(toViewX: CGFloat(offset - edges.leftOffset) / CGFloat(edges.rightOffset - edges.leftOffset) * over.plotRect.width)
            return try #require(over.readout?.rows.first).value
        }
        #expect(try pointed(1_895_000).hasSuffix("%") && pointed(1_903_500) == "no sample")
        // It ends with one gap after another: from the last value on, before the first gap too.
        for (index, reason) in [GapReason.collectorError, .stale, .collectorError].enumerated() {
            _ = try harness.commit([Self.append(Row(1), 0, at: 300 + UInt64(index), newest: 1_910_000 + UInt64(index) * 20_000, [.unsignedInt(reason.rawValue)])])
            for offset in [Int64(1_904_000), 1_915_000, 1_935_000, 1_990_000] { #expect(try pointed(offset) == "no sample") }
            #expect(try pointed(1_895_000).hasSuffix("%") && read(1_904_000, isPart: true) == "no sample")
            #expect(over.currentLayout()?.series[0].gaps.contains(where: \.isInLine) == false, "and none of them is drawn")
        }
        #expect(try read(1_990_000, isPart: false) != "no sample", "a gap lasts in every other graph")
        #expect(over.description(at: 1_990_000)?.hasSuffix(": no sample") == true)
        over.point(at: nil)
        harness.panel.reconcile()
        for _ in 0..<2 {
            over.moveCrosshair(by: 1)
            #expect(over.crosshairOffset == 1_900_000, "the keys stop at what is drawn")
        }
        harness.panel.leaveSample(of: over)
    }

    /// The arrow keys stop at what the figure draws: from the first value of a line, whatever gap is
    /// before it, or from the axis's left end, to the last one, whatever is after it and where the
    /// axis ends before that.
    @Test
    func theKeysStopAtWhatIsDrawnOnly() throws {
        let harness = try Self.harness(2, size: NSSize(width: 1280, height: 852))
        defer { harness.window.close() }
        let graphs = try Self.graphs(harness, 2).joined().map { $0 }
        func replace(_ row: Int, _ items: [(UInt64, Value)]) -> [Op] {
            [0, 1].flatMap { column -> [Op] in [
                .modelDelete(id: Row(row).samples(column), index: 0, count: UInt64(graphs[row * 2].snapshot?.series.first?.samples.count ?? 0), itemIds: []),
                .modelInsert(id: Row(row).samples(column), index: 0, items: items.map { ModelItem(itemID: ItemId($0.0), value: $0.1) }),
            ] }
        }
        func gap(_ reason: GapReason) -> Value { .unsignedInt(reason.rawValue) }
        // What repeated failures leave: the axis ends at 5,000,000, and three gaps are after it.
        _ = try harness.commit(
            replace(0, [(4_000_000, .float64(10)), (4_990_000, .float64(20)), (5_000_000, .float64(30)),
                        (5_001_000, gap(.collectorError)), (5_003_000, gap(.stale)), (5_004_000, gap(.collectorError))])
                + replace(1, [(4_500_000, gap(.warmingUp)), (4_510_000, .float64(1)), (4_520_000, gap(.paused)), (4_600_000, .float64(2)), (4_601_000, gap(.denied))])
        )
        #expect(graphs[0].figureBounds == 4_100_000...5_000_000)
        for graph in graphs { while graph.isAnimating { graph.clock = { .infinity }; graph.animationTick() } }
        func stops(_ graph: MetricsGraphView) -> [Int64] {
            defer { harness.panel.leaveSample(of: graph) }
            var stops: [Int64] = []
            for _ in 0..<8 {
                graph.moveCrosshair(by: -1)
                guard let at = graph.crosshairOffset, stops.first != at else { break }
                stops.insert(at, at: 0)
                #expect(graph.description(at: at)?.hasSuffix("no sample") == false)
            }
            return stops
        }
        #expect(stops(graphs[0]) == [4_990_000, 5_000_000], "what is left of the axis is not drawn either")
        #expect(stops(graphs[2]) == [4_510_000, 4_520_000, 4_600_000], "a gap inside the line is")
        #expect(graphs[2].currentLayout()?.series[0].gaps.map(\.isInLine) == [false, true, false])
    }

    /// The axis ends at the newest value of any line, whatever gaps there are after it, and goes on
    /// with the next one.
    @Test
    func theFigureEndsAtItsNewestValue() throws {
        let harness = try Self.harness(2, size: NSSize(width: 1280, height: 852))
        defer { harness.window.close() }
        let graphs = try Self.graphs(harness, 2).joined()
        func ends() -> Set<UInt64?> { Set(graphs.flatMap { [$0.axisEnd, $0.displayedRightOffset] }) }
        for (index, reason) in [GapReason.collectorError, .stale, .collectorError].enumerated() {
            let at = UInt64(index)
            _ = try harness.commit([0, 1].map {
                Self.append(Row(0), $0, at: 300 + at, newest: 2_010_000 + 60_000 * at, [.unsignedInt(reason.rawValue)])
            })
            #expect(ends() == [2_000_000], "\(reason)")
        }
        _ = try harness.commit([Self.append(Row(0), 1, at: 303, newest: 2_200_000, [.float64(50)])])
        for graph in graphs { while graph.isAnimating { graph.animationTick() } }
        #expect(ends() == [2_200_000])
    }

    /// A graph that is hidden, scrolled out of sight or empty goes to its newest sample without a
    /// frame, and has it when it comes into sight.
    @Test
    func aGraphNobodySeesTakesNoFrames() throws {
        let size = NSSize(width: 760, height: 300)
        let harness = try Self.harness(4, size: size)
        defer { harness.window.close() }
        let graphs = try Self.graphs(harness, 4)
        let mounted = ProcessInfo.processInfo.systemUptime
        var at: UInt64 = 300
        func goOn() throws {
            for graph in graphs.joined() { graph.clock = { [now = mounted + Double(at)] in now } }
            _ = try harness.commit([Self.append(Row(0), 0, at: at, newest: 2_000_000 + (at - 299) * 60_000, [.float64(50)])])
            at += 1
        }
        func moving() -> [[Bool]] { graphs.map { $0.map(\.isAnimating) } }
        func show(_ id: NodeId, _ on: Bool) throws {
            _ = try harness.commit([.setProperty(id: id, property: .visibility, value: .enumToken(on ? .visibilityVisible : .visibilityCollapsed))])
            harness.place(size)
        }
        _ = try harness.commit([.modelDelete(id: Row(1).samples(0), index: 0, count: 300, itemIds: [])])
        try goOn()
        #expect(moving() == [[true, true], [false, true], [true, true], [false, false]], "what is seen, and has a line")
        // What is scrolled out of sight in the middle of its motion is at its end with its next
        // frame, and so is what is hidden; what is still seen goes on.
        let scroll = try Self.scroll(harness), document = try #require(scroll.documentView)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: document.frame.height - scroll.contentView.bounds.height))
        scroll.reflectScrolledClipView(scroll.contentView)
        for graph in graphs.joined() { graph.animationTick() }
        #expect(moving() == [[false, false], [false, true], [true, true], [false, false]])
        #expect(graphs[0].allSatisfy { $0.displayedRightOffset == 2_060_000 && $0.timer == nil }, "its newest sample, however soon it is back")
        try show(Self.figure, false)
        for graph in graphs.joined() { graph.animationTick() }
        #expect(graphs.joined().allSatisfy { !$0.isAnimating && $0.timer == nil && $0.displayedRightOffset == 2_060_000 })
        scroll.contentView.scroll(to: .zero)
        let frames = graphs.joined().map(\.animationFrameCount)
        try goOn()
        #expect(graphs.joined().allSatisfy { !$0.isAnimating && $0.timer == nil }, "a page that is not in front")
        #expect(graphs.joined().map(\.animationFrameCount) == frames)
        try show(Self.figure, true)
        #expect(graphs.joined().allSatisfy { $0.displayedRightOffset == 2_120_000 }, "at its newest sample at once")
        try goOn()
        #expect(graphs[0][0].isAnimating)
        for graph in graphs.joined() { while graph.isAnimating { graph.clock = { .infinity }; graph.animationTick() } }
    }

    // MARK: - Texts and focus

    @Test
    func anImportanceOnATextIsTheEmphasisOfBodyText() throws {
        let harness = try Self.harness(1, size: NSSize(width: 760, height: 560))
        defer { harness.window.close() }
        let name = try #require(harness.view(Row(0).name.value) as? NSTextField)
        func look() -> (CGFloat?, Bool?, NSColor?) { (name.font?.pointSize, name.font?.fontDescriptor.symbolicTraits.contains(.bold), name.textColor) }
        #expect(look() == (13, true, .labelColor))
        for (token, bold, colour) in [
            (EnumToken.importanceDeEmphasized, false, SemanticPalette.secondaryText), (.importanceNormal, false, .labelColor),
            (.importanceEmphasized, true, .labelColor), (.textRoleBody, false, .labelColor),
        ] {
            _ = try harness.commit([.setProperty(id: Row(0).name, property: .role, value: .enumToken(token))])
            #expect(look() == (13, bold, colour), "\(token)")
        }
    }

    /// Stop becomes Remove, which waits a moment; a row under another that is taken away waits too;
    /// and a row that is taken away itself leaves the focus to the next, or to the one before it.
    @Test
    func theFocusStaysInItsRow() throws {
        let harness = try Self.harness(3, size: NSSize(width: 1280, height: 852))
        defer { harness.window.close() }
        harness.renderer.showWindows()
        func set(_ id: NodeId, _ property: PropertyRef, _ value: Value) -> Op { .setProperty(id: id, property: property, value: value) }
        func shown(_ id: NodeId, _ on: Bool) -> Op { set(id, .visibility, .enumToken(on ? .visibilityVisible : .visibilityCollapsed)) }
        func enabled(_ id: NodeId, _ on: Bool) -> Op { set(id, .enabled, .bool(on)) }
        func focused() -> NodeId? {
            harness.renderer.registry.allHandles.first { $0.view === harness.window.firstResponder && $0.nodeType == .button }?.nodeID
        }
        @discardableResult func focus(_ id: NodeId) -> Bool { harness.window.makeFirstResponder(harness.view(id.value)) }
        let (first, second, third) = (Row(0), Row(1), Row(2))
        #expect(focus(first.stop))
        _ = try harness.commit([shown(first.stop, false), shown(first.remove, true), enabled(first.remove, false)])
        #expect(focused() == nil && !(harness.window.firstResponder is NSText), "not in another row, nor in a field")
        _ = try harness.commit([enabled(first.remove, true)])
        #expect(focused() == first.remove)
        // Another row ends: nothing of this one changes.
        _ = try harness.commit([shown(third.stop, false), shown(third.remove, true), enabled(third.remove, false)])
        #expect(focused() == first.remove)
        // The row over the focused one goes, and its button waits.
        #expect(focus(second.stop))
        _ = try harness.commit([shown(first.row, false), enabled(second.stop, false)])
        #expect(focused() == nil)
        _ = try harness.commit([enabled(second.stop, true)])
        #expect(focused() == second.stop)
        // Its own row goes: the next one's button, and where there is none the one before.
        _ = try harness.commit([shown(second.row, false), enabled(third.remove, true)])
        #expect(focused() == third.remove)
        _ = try harness.commit([shown(second.row, true)])
        _ = try harness.commit([shown(third.row, false)])
        #expect(focused() == second.stop)
        // The user's own choice ends a wait.
        _ = try harness.commit([shown(first.row, true), enabled(second.stop, false)])
        #expect(focused() == nil && focus(first.remove))
        _ = try harness.commit([enabled(second.stop, true)])
        #expect(focused() == first.remove)
    }

    /// The focus that waits for a button follows what becomes of it: to the one that replaces it or,
    /// where its row goes, to the next row's. Where there is none the wait is over, and a button that
    /// comes up in that place later, of something else, does not take it.
    @Test
    func aWaitingFocusFollowsWhatBecomesOfItsButton() throws {
        let harness = try Self.harness(3, size: NSSize(width: 1280, height: 852))
        defer { harness.window.close() }
        harness.renderer.showWindows()
        func set(_ id: NodeId, _ property: PropertyRef, _ value: Value) -> Op { .setProperty(id: id, property: property, value: value) }
        func shown(_ id: NodeId, _ on: Bool) -> Op { set(id, .visibility, .enumToken(on ? .visibilityVisible : .visibilityCollapsed)) }
        func enabled(_ id: NodeId, _ on: Bool) -> Op { set(id, .enabled, .bool(on)) }
        func focused() -> NodeId? {
            harness.renderer.registry.allHandles.first { $0.view === harness.window.firstResponder && $0.nodeType == .button }?.nodeID
        }
        let (first, second, third) = (Row(0), Row(1), Row(2))
        _ = try harness.commit([shown(first.stop, false), shown(first.remove, true)])
        try #require(harness.window.makeFirstResponder(harness.view(first.remove.value)))
        // The first row is removed; the next one's button has moved, and waits.
        _ = try harness.commit([shown(first.row, false), enabled(second.stop, false)])
        #expect(focused() == nil)
        // Its process ends before that is over: another button stands there, which waits too.
        _ = try harness.commit([shown(second.stop, false), shown(second.remove, true), enabled(second.remove, false)])
        #expect(focused() == nil && !(harness.window.firstResponder is NSText))
        _ = try harness.commit([enabled(second.remove, true)])
        #expect(focused() == second.remove)
        // Another window's user removes the row while the focus waits: the next row's button, which
        // has moved too. A recording that comes up in the free place meanwhile is another one.
        _ = try harness.commit([enabled(second.remove, false)])
        _ = try harness.commit([shown(second.row, false), enabled(third.stop, false)])
        _ = try harness.commit([shown(second.row, true), enabled(second.remove, true), set(second.name, .text, .string("another"))])
        #expect(focused() == nil)
        _ = try harness.commit([enabled(third.stop, true)])
        #expect(focused() == third.stop)
        _ = try harness.commit([shown(second.row, false)])
        // The last one goes: nothing is left to wait for, whatever comes up there.
        _ = try harness.commit([enabled(third.stop, false)])
        #expect(focused() == nil)
        _ = try harness.commit([shown(third.row, false)])
        _ = try harness.commit([shown(third.row, true), enabled(third.stop, true), set(third.name, .text, .string("another"))])
        #expect(focused() == nil, "not in another recording's row")
    }
}
