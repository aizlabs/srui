//
// PlainGraphRenderingTests.swift
// RendererAppKitTests
//
// PX-073-G15 R6 (§10, §12.2, §22.4, §22.5, §22.8, §23): how a native metrics graph is drawn by
// its context. Real graphs from the metrics profile fixtures, mounted through AppKitRenderer.
//
//  - A graph is plain when the nearest Row or Column above it that holds an Importance `role`
//    holds `emphasized` or `de_emphasized`, and the full chart otherwise; the role is read at
//    mount and whenever it changes, in place.
//  - Plain: no value axis, no tick labels, at most two guide lines; one series has an area
//    fill and no legend, several have lines only and one headline row of label and value.
//  - A plain graph draws its lines from 24 pt up; its least height is 37 pt.
//  - The time axis says `15 min ago` and `now`, or a UTC time when the feed stopped: never a
//    local clock without its zone.
//  - The first two series have the renderer's own colours.
//  - A graph is not a Tab stop; it is focused by a click or the accessibility focus API, and
//    the arrow keys then step its samples.
//  - A plain graph's accessibility is the full chart's.
//

import AppKit
import Metrics
import MetricsFixtureSupport
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct PlainGraphRenderingTests {
    static let group = NodeId(900)
    static let graphID = NodeId(10)
    static let cpu = "01-negotiated-cpu-graph.json"
    static let network = "07-unsupported-client-fallback.json"

    /// A fixture's tree with its graph moved into a labelled Column holding `role`.
    static func harness(_ fixture: String, role: EnumToken? = .importanceEmphasized) throws -> MetricsHarness {
        var store = try MetricsFixtures.capableSetupState(fixture).0
        var properties: [(PropertyRef, Value)] = [
            (.label, .string("Card")), (.horizontalAlignment, .enumToken(.horizontalAlignmentFill)),
        ]
        if let role { properties.append((.role, .enumToken(role))) }
        try store.apply([
            .createNode(id: group, nodeType: .column, parentID: NodeId(1), properties: properties),
            .moveNode(id: graphID, newParentID: group, newChildIndex: nil),
        ])
        return try MetricsHarness(store: store, capable: true)
    }

    static func setRole(_ role: EnumToken?) -> [StoreOperation] {
        role.map { [.setProperty(id: group, property: .role, value: .enumToken($0))] }
            ?? [.clearProperty(id: group, property: .role)]
    }

    // MARK: - a: presentation by context

    @Test
    func aGraphIsPlainInAnEmphasizedOrDeEmphasizedGroupAndTheFullChartOtherwise() throws {
        let harness = try Self.harness(Self.cpu)
        let graph = try #require(harness.graph())
        #expect(graph.presentation == .plain, "read from the committed tree at mount")
        // In place: the same view follows the group's role.
        for (role, expected) in [
            (EnumToken.importanceNormal, MetricsGraphPresentation.full), (.importanceDeEmphasized, .plain),
            (nil, .full), (.importanceEmphasized, .plain),
        ] as [(EnumToken?, MetricsGraphPresentation)] {
            let classes = try harness.commit(Self.setRole(role))
            #expect(classes.allSatisfy { !$0.isStructureAffecting })
            #expect(harness.graph() === graph, "the same native view")
            #expect(graph.presentation == expected, "role \(String(describing: role))")
        }
        // Outside every such group it is the full chart it was.
        let full = try MetricsHarness(fixture: Self.cpu, capable: true)
        #expect(full.graph()?.presentation == .full)
        #expect(harness.sent == 0)
    }

    /// The nearest group that holds an Importance decides; a group without one is looked through.
    /// A card's figure is lower than the full chart and a secondary figure lower still; the
    /// same view follows its group's role.
    @Test
    func aGraphsNaturalHeightFollowsItsGroupsImportance() throws {
        let harness = try Self.harness(Self.cpu)
        let graph = try #require(harness.graph())
        #expect(graph.intrinsicContentSize.height == MetricsGraphView.emphasizedPlainHeight)
        for (role, expected) in [
            (EnumToken.importanceDeEmphasized, MetricsGraphView.deEmphasizedPlainHeight),
            (.importanceNormal, MetricsGraphView.fullHeight), (.importanceEmphasized, MetricsGraphView.emphasizedPlainHeight),
            (nil, MetricsGraphView.fullHeight),
        ] as [(EnumToken?, CGFloat)] {
            _ = try harness.commit(Self.setRole(role))
            #expect(harness.graph() === graph, "the same native view")
            #expect(graph.intrinsicContentSize.height == expected, "role \(String(describing: role))")
        }
        #expect(MetricsGraphView.deEmphasizedPlainHeight < MetricsGraphView.emphasizedPlainHeight
            && MetricsGraphView.emphasizedPlainHeight < MetricsGraphView.fullHeight)
        #expect(try MetricsHarness(fixture: Self.cpu, capable: true).graph()?.intrinsicContentSize.height == MetricsGraphView.fullHeight)        // A plain graph of several series is one headline row higher: its key is not taken
        // out of its plot. The full chart of the same series is not.
        let several = try Self.harness(Self.network, role: .importanceDeEmphasized)
        let keyed = try #require(several.graph())
        #expect((keyed.snapshot?.series.count ?? 0) > 1)
        #expect(keyed.intrinsicContentSize.height > MetricsGraphView.deEmphasizedPlainHeight + 12)
        _ = try several.commit(Self.setRole(.importanceNormal))
        #expect(keyed.intrinsicContentSize.height == MetricsGraphView.fullHeight)
    }

    @Test
    func theNearestGroupWithAnImportanceDecides() throws {
        func presentation(outer: EnumToken?, inner: EnumToken?) throws -> MetricsGraphPresentation {
            var store = SemanticStore()
            func role(_ token: EnumToken?) -> [(PropertyRef, Value)] { token.map { [(.role, .enumToken($0))] } ?? [] }
            try store.apply([
                .createNode(id: 1, nodeType: .surface),
                .createNode(id: 2, nodeType: .column, parentID: 1, properties: role(outer)),
                .createNode(id: 3, nodeType: .row, parentID: 2, properties: role(inner)),
                // Any node stands for the graph: only its ancestors are read.
                .createNode(id: 4, nodeType: .text, parentID: 3),
            ])
            return LayoutRenderer.metricsGraphPresentation(for: 4, in: store)
        }
        #expect(try presentation(outer: nil, inner: nil) == .full)
        #expect(try presentation(outer: .importanceEmphasized, inner: nil) == .plain)
        #expect(try presentation(outer: .importanceEmphasized, inner: .importanceNormal) == .full, "the nearer `normal` wins")
        #expect(try presentation(outer: .importanceNormal, inner: .importanceDeEmphasized) == .plain)
        // A role of another enum on a group is not an Importance.
        #expect(try presentation(outer: .importanceEmphasized, inner: .textRoleCaption) == .plain)
    }

    @Test
    func aPlainGraphOfOneSeriesDrawsItsLineAndAreaAndNothingAroundIt() throws {
        let harness = try Self.harness(Self.cpu)
        let graph = try #require(harness.graph())
        harness.place(NSSize(width: 720, height: 521))
        graph.display()
        #expect(graph.lastLayout != nil)
        #expect(graph.lastTickLabels.primary.isEmpty && graph.lastTickLabels.secondary.isEmpty, "no value axis")
        #expect(graph.lastLegend?.entries.isEmpty == true && graph.legendLayout().entries.isEmpty)
        #expect(graph.lastPlainLegend?.entries.isEmpty == true, "one series: no legend at all")
        #expect((1...2).contains(graph.lastGuideCount), "at most two guide lines")
        #expect(graph.lastAreaFillCount >= 1, "a fill under the single line")
        #expect(graph.plotRect.minX == 0 && graph.plotRect.width == graph.bounds.width, "edge to edge")
        #expect(graph.lastTimeAxisLabels == MetricsTimeAxisLabels(left: "15 min ago", right: "now"))

        // The same graph as the full chart keeps everything it had.
        _ = try harness.commit(Self.setRole(.importanceNormal))
        graph.display()
        #expect(!graph.lastTickLabels.primary.isEmpty)
        #expect(graph.lastLegend?.entries.map(\.shownLabel) == ["CPU busy"])
        #expect(graph.lastAreaFillCount == 0 && graph.lastGuideCount == 0 && graph.lastPlainLegend == nil)
        #expect(graph.plotRect.minX > 0)
    }

    @Test
    func aPlainGraphOfSeveralSeriesDrawsLinesAndOneHeadlineRow() throws {
        let harness = try Self.harness(Self.network)
        let graph = try #require(harness.graph())
        harness.place(NSSize(width: 720, height: 521))
        graph.display()
        let legend = try #require(graph.lastPlainLegend)
        #expect(legend.entries.map(\.label) == ["Receive", "br-4f1c2d3e5a6b rx"], "the series' own short labels")
        #expect(legend.entries.map(\.value) == ["1.2 MiB/s", "512 B/s"], "each series' newest value")
        try #require(legend.entries.count == 2)
        #expect(legend.rows == 1 && legend.entries.allSatisfy { $0.row == 0 }, "side by side on one line")
        #expect(legend.entries[1].rect.minX >= legend.entries[0].rect.maxX)
        #expect(legend.entries.allSatisfy { $0.rect.minY >= graph.plotRect.maxY }, "above the plot")
        #expect(legend.entries.map(\.style) == [.forSeries(at: 0), .forSeries(at: 1)], "each with its colour key")
        #expect(graph.lastAreaFillCount == 0, "lines only")
        #expect(graph.lastTickLabels.primary.isEmpty && (1...2).contains(graph.lastGuideCount))
        // The label is secondary and small, the value primary and emphasised.
        #expect(MetricsGraphView.plainLabelAttributes[.foregroundColor] as? NSColor === SemanticPalette.secondaryText)
        #expect((MetricsGraphView.plainLabelAttributes[.font] as? NSFont)?.pointSize == 11)
        #expect(MetricsGraphView.plainValueAttributes[.foregroundColor] as? NSColor == .labelColor)
        let valueFont = try #require(MetricsGraphView.plainValueAttributes[.font] as? NSFont)
        #expect(valueFont.pointSize == 15 && valueFont.fontDescriptor.symbolicTraits.contains(.bold))

        // Too narrow for one line: the second entry wraps to a second line, and only then.
        let needed = legend.entries[1].rect.maxX
        graph.setFrameSize(NSSize(width: needed - 20, height: graph.frame.height))
        let wrapped = graph.plainLegendLayout()
        #expect(wrapped.rows == 2 && wrapped.entries.map(\.row) == [0, 1])
        #expect(wrapped.height > legend.height)
        // A gap as the newest item is named by its word.
        _ = try harness.commit([.modelInsert(id: ModelId(101), index: 1, items: [
            ModelItem(itemID: ItemId(2000), value: .unsignedInt(GapReason.unavailable.rawValue)),
        ])])
        #expect(graph.plainLegendLayout().entries.first?.value == "unavailable")
    }

    /// The plain graph of the network fixture with one series per label, each of whose newest items
    /// are then `values` (bytes per second): detached, so that no layout resizes it.
    private func graph(labels: [String], width: CGFloat) throws -> (MetricsGraphView, ([Value]) throws -> Void) {
        let harness = try Self.harness(Self.network)
        let mounted = try #require(harness.graph())
        let node = try #require(harness.store.getNode(Self.graphID))
        let ns = MetricsFixtures.namespace
        let setID = try #require({ () -> ModelId? in
            guard case .unsignedInt(let id)? = node.getProperty(.modelRef) else { return nil }
            return ModelId(id)
        }())
        guard case .list(let slots)? = node.getProperty(ns.property(MetricsPropertyID.sampleModels)) else {
            throw MetricsFixtureError.malformed("slots")
        }
        let held = try #require(harness.store.getModel(setID))
        let template = try #require(held.iterCachedItems().first).1
        let used = UInt64(held.iterCachedItems().count)
        var models: [ModelId] = []
        var descriptors: [ModelItem] = []
        // Slots the fixture's own series do not use.
        for (place, label) in labels.enumerated() {
            guard case .unsignedInt(let slot) = slots[Int(used) + place] else { throw MetricsFixtureError.malformed("a slot") }
            models.append(ModelId(slot))
            var properties = template.properties
            properties[ns.property(MetricsPropertyID.seriesKey)] = .string("test/\(place)")
            properties[ns.property(MetricsPropertyID.seriesLabel)] = .string(label)
            properties[ns.property(MetricsPropertyID.samplesModel)] = .unsignedInt(slot)
            descriptors.append(ModelItem(itemID: ItemId(5000 + UInt64(place)), value: .null, properties: properties))
        }
        _ = try harness.commit([
            .modelDelete(id: setID, index: 0, count: used, itemIds: []),
            .modelInsert(id: setID, index: 0, items: descriptors),
        ])
        let graph = MetricsGraphView(frame: NSRect(x: 0, y: 0, width: width, height: 200))
        graph.presentation = .plain
        var at: UInt64 = 10_000, count: UInt64 = 0
        func show(_ values: [Value]) throws {
            at += 1000
            _ = try harness.commit(zip(models, values).map { model, value in
                .modelInsert(id: model, index: count, items: [ModelItem(itemID: ItemId(at), value: value)])
            })
            count += 1
            graph.update(snapshot: mounted.snapshot)
            #expect(graph.snapshot?.series.map(\.label) == labels)
        }
        return (graph, show)
    }

    /// PX-073-G20: what the figures say changes neither the lines of the headline row, and so the
    /// plot's height, nor where an entry stands, at any width; before, a figure that became a
    /// digit longer could take a second line, and give it back a second later.
    @Test
    func theHeadlineRowsLinesAndPlacesDoNotDependOnTheFigures() throws {
        let (graph, show) = try graph(labels: ["Read", "Written"], width: 400)
        let magnitudes: [Double] = [0, 7, 1023, 1024 * 9.9, 1024 * 1023.9, 1_048_576 * 88.8, 1_048_576 * 1023.9, 1e18]
        let figures: [Value] = magnitudes.map { .float64($0) } + GapReason.allCases.map { .unsignedInt($0.rawValue) }
        struct Shape: Equatable { var rows: Int, height: CGFloat, places: [CGFloat], plot: NSRect }
        var shapes: [CGFloat: Shape] = [:]
        for (index, figure) in figures.enumerated() {
            try show([figure, figures[(index * 5 + 3) % figures.count]])
            for width in stride(from: CGFloat(150), through: 400, by: 10) {
                graph.setFrameSize(NSSize(width: width, height: 200))
                let legend = graph.plainLegendLayout()
                let shape = Shape(rows: legend.rows, height: legend.height, places: legend.entries.map(\.rect.minX), plot: graph.plotRect)
                #expect(legend.entries.count == 2)
                #expect(shapes[width] == nil || shapes[width] == shape, "\(width) pt: \(legend.entries.map(\.value))")
                shapes[width] = shape
            }
        }
        #expect(Set(shapes.values.map(\.rows)) == [1, 2], "the widths tried have one line and two")
    }

    /// PX-073-G20: where two lines cannot hold every entry, each still has its key and a name that
    /// is told from the others, in equal columns; before, the third and the fourth had none.
    @Test
    func everySeriesHasItsKeyWhereTwoLinesCannotHoldThemAll() throws {
        let labels = ["WWWWWWWWWWWWWWWWWWWWWWWW 4410", "WWWWWWWWWWWWWWWWWWWWWWWW 4416", "WWWWWWWWWWWWWWWWWWWWWWWW 4332", "short"]
        let (graph, show) = try graph(labels: labels, width: 450)
        try show([.float64(5_000), .float64(1.05e9), .unsignedInt(GapReason.unavailable.rawValue), .float64(7)])
        var valued = Set<Bool>()
        for width in stride(from: CGFloat(600), through: 160, by: -10) {
            graph.setFrameSize(NSSize(width: width, height: 200))
            try Self.draw(graph)
            let entries = try #require(graph.lastPlainLegend?.entries)
            #expect(entries.map(\.seriesIndex) == [0, 1, 2, 3], "\(width) pt")
            #expect(Set(entries.map(\.shownLabel)).count == 4 && entries.allSatisfy { !$0.shownLabel.isEmpty }, "\(width) pt: \(entries.map(\.shownLabel))")
            #expect(entries.allSatisfy { $0.rect.maxX <= width + 0.01 && $0.row < 2 }, "\(width) pt")
            for (left, right) in zip(entries, entries.dropFirst()) where left.row == right.row {
                #expect(left.rect.maxX <= right.rect.minX, "\(width) pt")
            }
            valued.insert(entries.contains { $0.value.isEmpty })
        }
        #expect(valued == [true, false], "with their values, and in a graph too narrow for both without")
    }

    // MARK: - b: heights

    /// Draws a graph that is in no window (so no layout resizes it) at its current size.
    static func draw(_ graph: NSView) throws {
        let bitmap = try #require(graph.bitmapImageRepForCachingDisplay(in: graph.bounds))
        graph.cacheDisplay(in: graph.bounds, to: bitmap)
    }

    @Test
    func aPlainGraphDrawsItsLinesFromTwentyFourPointsAndTheFullChartKeepsItsCompactMode() throws {
        let harness = try Self.harness(Self.cpu)
        let mounted = try #require(harness.graph())
        #expect(mounted.leastHeightConstraint.isActive && mounted.leastHeightConstraint.constant == 37)
        // The same replica state in a graph of exactly the size asked for.
        let graph = MetricsGraphView(frame: NSRect(x: 0, y: 0, width: 300, height: 140))
        graph.update(snapshot: mounted.snapshot)
        graph.presentation = .plain
        for height in [CGFloat(24), 32, 48, 63] {
            graph.setFrameSize(NSSize(width: 300, height: height))
            let draws = graph.drawCount
            try Self.draw(graph)
            #expect(graph.drawCount > draws)
            #expect(!graph.isCompact && graph.lastLayout != nil, "lines at \(height) pt")
            #expect(graph.plotRect.height >= 20, "a plot of a useful height at \(height) pt: \(graph.plotRect)")
        }
        // Narrow too: the compact text mode is the full chart's.
        graph.setFrameSize(NSSize(width: 120, height: 40))
        try Self.draw(graph)
        #expect(!graph.isCompact && graph.lastLayout != nil)
        graph.setFrameSize(NSSize(width: 300, height: 23))
        try Self.draw(graph)
        #expect(graph.isCompact && graph.lastLayout == nil, "below 24 pt there is no room for a line")

        graph.presentation = .full
        graph.setFrameSize(NSSize(width: 300, height: 63))
        try Self.draw(graph)
        #expect(graph.isCompact && graph.lastLayout == nil, "the full chart is text below 64 pt, as before")
        graph.setFrameSize(NSSize(width: 120, height: 200))
        #expect(graph.isCompact)
        graph.setFrameSize(NSSize(width: 300, height: 64))
        try Self.draw(graph)
        #expect(!graph.isCompact && graph.lastLayout != nil)
        // The mounted graph's least height follows its presentation.
        _ = try harness.commit(Self.setRole(.importanceNormal))
        #expect(mounted.leastHeightConstraint.constant == 48)
    }

    // MARK: - c: the time axis

    @Test
    func theTimeAxisNeverShowsALocalClockWithoutItsZone() throws {
        #expect(MetricsTimeAxis.windowLabel(milliseconds: 900_000) == "15 min ago")
        #expect(MetricsTimeAxis.windowLabel(milliseconds: 45_000) == "45 s ago")
        #expect(MetricsTimeAxis.windowLabel(milliseconds: 7_200_000) == "2 h ago")
        #expect(MetricsTimeAxis.windowLabel(milliseconds: 90_000) == "90 s ago", "exact, never rounded")
        #expect(MetricsTimeAxis.windowLabel(milliseconds: 5_400_000) == "90 min ago")

        for role in [EnumToken.importanceEmphasized, .importanceNormal] {
            let harness = try Self.harness(Self.cpu, role: role)
            let graph = try #require(harness.graph())
            // A presentation zone five hours from UTC: it must not reach the axis.
            graph.utcOffsetSeconds = 5 * 3600
            harness.place(NSSize(width: 720, height: 521))
            graph.display()
            #expect(graph.lastTimeAxisLabels == MetricsTimeAxisLabels(left: "15 min ago", right: "now"), "current: \(role)")

            // The feed stops: the newest item is a `stale` gap at 08:00:05 UTC.
            _ = try harness.commit([.modelInsert(id: ModelId(101), index: 5, items: [
                ModelItem(itemID: ItemId(5000), value: .unsignedInt(GapReason.stale.rawValue)),
            ])])
            graph.display()
            #expect(graph.timeAxisLabels == MetricsTimeAxisLabels(left: "15 min ago", right: "08:00:05 UTC"))
            #expect(graph.lastTimeAxisLabels?.right == "08:00:05 UTC", "UTC and labelled, not 13:00:05: \(role)")
        }
        // So is one whose every series states nothing any more: the gap began then, and is not
        // repeated (PX-073-G20).
        let ended = try Self.harness(Self.cpu)
        _ = try ended.commit([.modelInsert(id: ModelId(101), index: 5, items: [
            ModelItem(itemID: ItemId(5000), value: .unsignedInt(GapReason.unavailable.rawValue)),
        ])])
        #expect(ended.graph()?.timeAxisLabels?.right == "08:00:05 UTC")
        // A gap that is not a stopped feed leaves the right end at `now` (fixture 04 ends in an error).
        let erring = try MetricsHarness(fixture: "04-gaps-and-staleness.json", capable: true)
        #expect(erring.graph()?.timeAxisLabels?.right == "now")
    }

    // MARK: - d: colours

    @Test
    func theFirstTwoSeriesHaveTheRenderersOwnColours() throws {
        #expect(MetricsSeriesStyle.forSeries(at: 0).color === SemanticPalette.seriesFirst)
        #expect(MetricsSeriesStyle.forSeries(at: 1).color === SemanticPalette.seriesSecond)
        #expect(MetricsSeriesStyle.forSeries(at: 2).color == NSColor.systemGreen, "the palette is kept from the third on")
        #expect(MetricsSeriesStyle.forSeries(at: 11).color == NSColor.systemYellow)
        let light = try #require(NSAppearance(named: .aqua))
        let dark = try #require(NSAppearance(named: .darkAqua))
        func hex(_ color: NSColor, _ appearance: NSAppearance) throws -> String {
            SemanticAppearanceTests.hex(try #require(SemanticPalette.resolved(color, in: appearance)))
        }
        #expect(try hex(SemanticPalette.seriesFirst, light) == "#257DE0" && hex(SemanticPalette.seriesFirst, dark) == "#338CED")
        #expect(try hex(SemanticPalette.seriesSecond, light) == "#F47230" && hex(SemanticPalette.seriesSecond, dark) == "#E76624")
        // Colour is still never the only channel: the series past the palette are dashed.
        #expect(MetricsSeriesStyle.forSeries(at: 0).dashPattern == nil)
        #expect(MetricsSeriesStyle.forSeries(at: 12).dashPattern == [4, 2])
        #expect(MetricsSeriesStyle.forSeries(at: 12).color === SemanticPalette.seriesFirst)
    }

    // MARK: - e: not a Tab stop

    @Test
    func aGraphIsNotATabStopButTakesFocusAndStepsItsSamples() throws {
        var store = try MetricsFixtures.capableSetupState(Self.cpu).0
        try store.apply([
            // Text fields: always key views, whatever the system's keyboard navigation setting.
            .createNode(id: 901, nodeType: .textInput, parentID: NodeId(1), properties: [(.label, .string("Before"))]),
            .moveNode(id: Self.graphID, newParentID: NodeId(1), newChildIndex: nil),
            .createNode(id: 902, nodeType: .textInput, parentID: NodeId(1), properties: [(.label, .string("After"))]),
        ])
        let harness = try MetricsHarness(store: store, capable: true)
        let graph = try #require(harness.graph())
        let before = try #require(harness.view(901))
        let after = try #require(harness.view(902))
        #expect(!graph.canBecomeKeyView, "out of the key-view loop")
        #expect(graph.acceptsFirstResponder)
        // Tab from the first button reaches the second without stopping on the graph.
        harness.window.recalculateKeyViewLoop()
        var stops: [NSView] = []
        var current: NSView? = before
        for _ in 0..<8 {
            guard let next = current?.nextValidKeyView, next !== before else { break }
            stops.append(next)
            current = next
        }
        #expect(stops.contains { $0 === after })
        #expect(!stops.contains { $0 === graph })

        // The accessibility focus API (VoiceOver, Full Keyboard Access) and a click focus it.
        #expect(harness.window.makeFirstResponder(before))
        graph.setAccessibilityFocused(true)
        #expect(harness.window.firstResponder === graph)
        #expect(graph.isAccessibilityFocused())
        #expect(harness.window.makeFirstResponder(before))
        #expect(harness.window.makeFirstResponder(graph), "what a click asks for")
        // Focused, the arrow keys step the samples and Escape leaves.
        func key(_ code: UInt16) throws -> NSEvent {
            try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: harness.window.windowNumber,
                context: nil, characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: code
            ))
        }
        graph.keyDown(with: try key(123))
        #expect(graph.crosshairOffset == 4000, "the newest sample first")
        graph.keyDown(with: try key(123))
        #expect(graph.crosshairOffset == 3000)
        graph.keyDown(with: try key(124))
        #expect(graph.crosshairOffset == 4000)
        graph.keyDown(with: try key(53))
        #expect(graph.crosshairOffset == nil)
        #expect(harness.sent == 0)
    }

    // MARK: - f: accessibility

    @Test
    func aPlainGraphHasTheFullChartsAccessibility() throws {
        let harnesses = (plain: try Self.harness(Self.network), full: try MetricsHarness(fixture: Self.network, capable: true))
        defer { withExtendedLifetime(harnesses) {} }
        let plain = try #require(harnesses.plain.graph())
        let full = try #require(harnesses.full.graph())
        #expect(plain.presentation == .plain && full.presentation == .full)
        #expect(plain.isAccessibilityElement() && plain.accessibilityRole() == .group)
        #expect(plain.accessibilityLabel() == full.accessibilityLabel() && plain.accessibilityLabel()?.isEmpty == false)
        #expect(plain.accessibilityValue() as? String == full.accessibilityValue() as? String)
        func described(_ graph: MetricsGraphView) -> [[String?]] {
            graph.accessibilityElements.map { [$0.identifier, $0.accessibilityLabel(), $0.accessibilityValue() as? String] }
        }
        #expect(described(plain) == described(full))
        #expect(described(plain).count == 3, "an axis and two series, each reachable")
        #expect((plain.accessibilityChildren() ?? []).count == 3)
        // The samples are stepped as in the full chart.
        plain.moveCrosshair(by: -1)
        full.moveCrosshair(by: -1)
        #expect(plain.crosshairDescription == full.crosshairDescription && plain.crosshairDescription != nil)
    }

    // MARK: - Narrow graphs

    /// The headline row of a narrow graph stays inside it: a long label is cut with an ellipsis
    /// or left out, a value never.
    @Test
    func aNarrowGraphCutsItsLabelsAndNeverItsValues() throws {
        let harness = try Self.harness(Self.network)
        let mounted = try #require(harness.graph())
        let graph = MetricsGraphView(frame: NSRect(x: 0, y: 0, width: 720, height: 200))
        graph.update(snapshot: mounted.snapshot)
        graph.presentation = .plain
        func width(_ text: String, _ attributes: [NSAttributedString.Key: Any]) -> CGFloat {
            ceil((text as NSString).size(withAttributes: attributes).width)
        }
        var cut = false, omitted = false
        for graphWidth in stride(from: CGFloat(240), through: 20, by: -5) {
            graph.setFrameSize(NSSize(width: graphWidth, height: 200))
            try Self.draw(graph)
            let legend = try #require(graph.lastPlainLegend)
            for entry in legend.entries {
                let end = entry.valueX + width(entry.value, MetricsGraphView.plainValueAttributes)
                #expect(end <= entry.rect.maxX + 0.01 && entry.rect.maxX <= graphWidth + 0.01, "\(graphWidth): \(entry)")
                if !entry.shownLabel.isEmpty {
                    let labelEnd = entry.rect.minX + MetricsGraphView.plainLegendKeyWidth + 4 + width(entry.shownLabel, MetricsGraphView.plainLabelAttributes)
                    #expect(labelEnd < entry.valueX, "\(graphWidth): the label ends before the value: \(entry)")
                }
                if entry.shownLabel != entry.label { cut = cut || entry.shownLabel.hasSuffix("\u{2026}"); omitted = omitted || entry.shownLabel.isEmpty }
            }
        }
        #expect(cut && omitted, "the widths tried cut a label and leave one out")
        #expect(graph.lastPlainLegend?.entries.isEmpty == true, "no room for a value: no entry")
    }

    /// The words at the two ends of the time axis never overlap: a plot too narrow for both shows
    /// the right one.
    @Test
    func aPlotTooNarrowForBothTimesShowsTheNewestOnly() throws {
        let harness = try Self.harness(Self.cpu)
        _ = try harness.commit([.modelInsert(id: ModelId(101), index: 5, items: [
            ModelItem(itemID: ItemId(5000), value: .unsignedInt(GapReason.stale.rawValue)),
        ])])
        let graph = MetricsGraphView(frame: NSRect(x: 0, y: 0, width: 300, height: 200))
        graph.update(snapshot: try #require(harness.graph()).snapshot)
        graph.presentation = .plain
        func labels(_ width: CGFloat) throws -> MetricsTimeAxisLabels? {
            graph.setFrameSize(NSSize(width: width, height: 200))
            try Self.draw(graph)
            return graph.lastTimeAxisLabels
        }
        #expect(try labels(300) == MetricsTimeAxisLabels(left: "15 min ago", right: "08:00:05 UTC"))
        #expect(try labels(90) == MetricsTimeAxisLabels(left: "", right: "08:00:05 UTC"))
        #expect(try labels(30) == nil)
    }
}
