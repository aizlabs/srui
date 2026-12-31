//
// PlainGraphGuideAndHeadroomTests.swift
// RendererAppKitTests
//
// PX-073-G15, second round (§10, §12.2, §22.4): two things a metrics graph draws, measured on
// rendered pixels. Real graphs from the metrics profile fixtures, drawn into a bitmap on the
// card background in the light and in the dark appearance.
//
//  - A guide line of a plain graph, and a grid line of the full chart, is the system separator
//    colour as it is: its contrast with what it is drawn on is above 1 (it is drawn) and below
//    1.5:1 (it is barely there) in both appearances.
//  - An auto-scaled axis (`zero_based`, `signed`) of a plain graph is drawn up to a nice number
//    at least a tenth above its largest shown value, so no trace reaches the plot's top edge.
//    An axis that declares its bounds (`share`) keeps them exactly, and the full chart's range
//    is the layout's own.
//
// Contrast is compared with a pixel of the same bitmap, never with a colour's published value.
//

import AppKit
@testable import Metrics
import MetricsFixtureSupport
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct PlainGraphGuideAndHeadroomTests {
    static let size = NSSize(width: 320, height: 150)

    /// A graph in no window, showing a fixture's replica state at `size`.
    static func graph(
        _ fixture: String, _ presentation: MetricsGraphPresentation
    ) throws -> MetricsGraphView {
        let harness = try PlainGraphRenderingTests.harness(fixture)
        defer { harness.window.close() }
        let mounted = try #require(harness.graph())
        let graph = MetricsGraphView(frame: NSRect(origin: .zero, size: size))
        graph.utcOffsetSeconds = 0
        graph.update(snapshot: mounted.snapshot)
        graph.presentation = presentation
        return graph
    }

    /// The graph drawn at one pixel per point on `background`, in `appearance`.
    static func render(
        _ graph: MetricsGraphView, on background: NSColor, in appearance: NSAppearance
    ) throws -> NSBitmapImageRep {
        let bitmap = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: Int(graph.bounds.width), pixelsHigh: Int(graph.bounds.height),
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ))
        let context = try #require(NSGraphicsContext(bitmapImageRep: bitmap))
        appearance.performAsCurrentDrawingAppearance {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = context
            background.setFill()
            graph.bounds.fill()
            graph.draw(graph.bounds)
            context.flushGraphics()
            NSGraphicsContext.restoreGraphicsState()
        }
        return bitmap
    }

    /// Relative luminance (WCAG 2) of the pixel at `x`, `y` points from the view's bottom left.
    static func luminance(_ bitmap: NSBitmapImageRep, x: Int, y: Int) throws -> CGFloat {
        let color = try #require(bitmap.colorAt(x: x, y: bitmap.pixelsHigh - 1 - y))
        func linear(_ channel: CGFloat) -> CGFloat {
            channel <= 0.04045 ? channel / 12.92 : pow((channel + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linear(color.redComponent) + 0.7152 * linear(color.greenComponent)
            + 0.0722 * linear(color.blueComponent)
    }

    static func contrast(_ a: CGFloat, _ b: CGFloat) -> CGFloat {
        (max(a, b) + 0.05) / (min(a, b) + 0.05)
    }

    /// The contrast with `ground` of each pixel of row `y`, over `columns`.
    static func rowContrasts(
        _ bitmap: NSBitmapImageRep, y: Int, columns: Range<Int>, ground: CGFloat
    ) throws -> [CGFloat] {
        try columns.map { contrast(try luminance(bitmap, x: $0, y: y), ground) }
    }

    static func median(_ values: [CGFloat]) -> CGFloat {
        values.sorted()[values.count / 2]
    }

    static var appearances: [(String, NSAppearance)] {
        get throws {
            [("light", try #require(NSAppearance(named: .aqua))), ("dark", try #require(NSAppearance(named: .darkAqua)))]
        }
    }

    // MARK: - Guide lines

    @Test
    func aPlainGraphsGuideLineIsBarelyThereOnACardInLightAndInDark() throws {
        let graph = try Self.graph(PlainGraphRenderingTests.network, .plain)
        let plot = graph.plotRect
        try #require(plot.height >= 40, "both guide lines are drawn: \(plot)")
        // The upper guide lies on the last pixel row of the plot; headroom keeps the traces off it.
        let guideRow = Int((plot.maxY - 0.5).rounded(.down))
        let columns = Int(plot.minX) + 2..<Int(plot.maxX) - 2
        for (name, appearance) in try Self.appearances {
            let bitmap = try Self.render(graph, on: SemanticPalette.cardBackground, in: appearance)
            #expect(graph.lastGuideCount == 2)
            // The card itself: the time axis's band, between its two labels.
            let card = try Self.luminance(bitmap, x: Int(plot.midX), y: 4)
            let line = Self.median(try Self.rowContrasts(bitmap, y: guideRow, columns: columns, ground: card))
            #expect(line > 1.02, "\(name): the guide line is drawn (\(line):1)")
            #expect(line < 1.5, "\(name): the guide line is faint (\(line):1)")
            // The row under it is the card again, so the line is one pixel of that colour.
            let under = Self.median(try Self.rowContrasts(bitmap, y: guideRow - 2, columns: columns, ground: card))
            #expect(under < 1.02, "\(name): \(under):1 two rows under the guide")
        }
    }

    @Test
    func theFullChartsGridLinesAreTheSeparatorColourToo() throws {
        let graph = try Self.graph(PlainGraphRenderingTests.network, .full)
        let plot = graph.plotRect
        let ticks = max(1, min(4, Int(plot.height / 28)))
        try #require(ticks >= 2, "a grid line inside the plot: \(plot)")
        // The first grid line above the plot's floor, wherever in its pixel rows it falls.
        let gridY = plot.minY + plot.height / CGFloat(ticks)
        let rows = Int(gridY.rounded(.down)) - 1...Int(gridY.rounded(.down)) + 1
        let columns = Int(plot.minX) + 3..<Int(plot.maxX) - 3
        for (name, appearance) in try Self.appearances {
            // The full chart fills its own background, whatever it sits on.
            let bitmap = try Self.render(graph, on: SemanticPalette.cardBackground, in: appearance)
            // Between two grid lines, clear of the legend: the chart's own background.
            let ground = Self.median(try (0..<8).map { step in
                try Self.luminance(bitmap, x: Int(plot.minX) + 6 + step, y: Int(gridY + plot.height / CGFloat(2 * ticks)))
            })
            let line = try rows.map { row in
                Self.median(try Self.rowContrasts(bitmap, y: row, columns: columns, ground: ground))
            }.max() ?? 0
            #expect(line > 1.02, "\(name): the grid line is drawn (\(line):1)")
            #expect(line < 1.5, "\(name): the grid line is faint (\(line):1)")
        }
    }

    // MARK: - Headroom

    @Test
    func niceBoundsAreTheNextStepOfTheirDecade() {
        #expect(MetricsGraphView.niceBound(atLeast: 1) == 1)
        #expect(MetricsGraphView.niceBound(atLeast: 1.01) == 1.2)
        #expect(MetricsGraphView.niceBound(atLeast: 7.3) == 8)
        #expect(MetricsGraphView.niceBound(atLeast: 8.1) == 10)
        #expect(MetricsGraphView.niceBound(atLeast: 1_384_120) == 1_500_000)
        #expect(abs(MetricsGraphView.niceBound(atLeast: 0.0021) - 0.0025) < 1e-12)
        #expect(MetricsGraphView.niceBound(atLeast: 0) == 0)
        for value in stride(from: 0.37, through: 9_000, by: 13.7) {
            let bound = MetricsGraphView.niceBound(atLeast: value)
            #expect(bound >= value && bound <= value * 1.34, "\(value) -> \(bound)")
        }
    }

    @Test
    func anAutoScaledPlainGraphLeavesHeadroomAboveItsLargestValue() throws {
        let graph = try Self.graph(PlainGraphRenderingTests.network, .plain)
        let snapshot = try #require(graph.snapshot)
        #expect(snapshot.primaryAxis.intent == .zeroBased, "the fixture's axis is auto-scaled")
        let layout = try #require(graph.currentLayout())
        let largest = layout.primaryRange.upper
        let drawn = try #require(graph.drawnValueRange(for: .primary))
        #expect(drawn.lowerBound == 0, "a zero-based axis still starts at zero")
        #expect(drawn.upperBound >= largest * 1.1, "at least a tenth above \(largest): \(drawn.upperBound)")
        #expect(drawn.upperBound <= largest * 1.5, "and not a plot that is mostly headroom: \(drawn.upperBound)")
        #expect(drawn.upperBound == MetricsGraphView.niceBound(atLeast: largest * 1.1), "a nice number")

        // On pixels: no trace in the top fourteenth of the plot, and a trace below it.
        let plot = graph.plotRect
        let guideRow = Int((plot.maxY - 0.5).rounded(.down))
        let columns = Int(plot.minX)..<Int(plot.maxX)
        let appearance = try #require(NSAppearance(named: .aqua))
        let bitmap = try Self.render(graph, on: SemanticPalette.cardBackground, in: appearance)
        let card = try Self.luminance(bitmap, x: Int(plot.midX), y: 4)
        let clear = Int((plot.height / 14).rounded(.down))
        try #require(clear >= 4, "a band worth looking at: \(plot)")
        for row in guideRow - clear..<guideRow {
            let strongest = try Self.rowContrasts(bitmap, y: row, columns: columns, ground: card).max() ?? 0
            #expect(strongest < 1.5, "row \(row) under the top edge holds a trace (\(strongest):1)")
        }
        let traced = try (Int(plot.minY) + 1..<guideRow - clear).contains { row in
            try Self.rowContrasts(bitmap, y: row, columns: columns, ground: card).contains { $0 > 1.5 }
        }
        #expect(traced, "the traces are drawn below the headroom")

        // The full chart's range is the layout's own: its tick labels did not move.
        let full = try Self.graph(PlainGraphRenderingTests.network, .full)
        let fullLayout = try #require(full.currentLayout())
        #expect(try #require(full.drawnValueRange(for: .primary)) == fullLayout.primaryRange.lower...fullLayout.primaryRange.upper)
    }

    /// A `primary_axis` committed on a mounted graph (srtop's Memory card learns the host's
    /// total from its first sample and sets a `share` axis on the graph it already published)
    /// refreshes the view's snapshot: the same series are then drawn from 0 to the stated top.
    @Test
    func anAxisSetOnAMountedGraphIsDrawnAtItsNewBounds() throws {
        let harness = try PlainGraphRenderingTests.harness(PlainGraphRenderingTests.network)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        let before = try #require(graph.snapshot)
        try #require(before.primaryAxis.intent == .zeroBased, "the fixture's axis is auto-scaled")
        let largest = try #require(graph.currentLayout()).primaryRange.upper
        let top = (largest * 4).rounded(.up)
        let ns = MetricsFixtures.namespace
        typealias P = MetricsPropertyID
        let axis = Value.record(SmallRecord(typeRef: ns.axisSpec, properties: [
            Property(property: ns.property(P.unit), value: .string(before.primaryAxis.unit.rawValue)),
            Property(property: ns.property(P.axisIntent), value: .string(MetricsAxisIntent.share.rawValue)),
            Property(property: ns.property(P.rangeMin), value: .float64(0)),
            Property(property: ns.property(P.rangeMax), value: .float64(top)),
        ]))
        _ = try harness.commit([.setProperty(id: before.nodeID, property: ns.property(P.primaryAxis), value: axis)])
        let after = try #require(graph.snapshot)
        #expect(after.primaryAxis == MetricsAxis(unit: before.primaryAxis.unit, intent: .share, rangeMax: top))
        #expect(after.series.map(\.samples) == before.series.map(\.samples), "the samples are the same")
        #expect(try #require(graph.drawnValueRange(for: .primary)) == 0...top, "drawn from 0 to the stated top")
        #expect(try #require(graph.currentLayout()).primaryRange.fraction(largest) <= 0.26, "the largest value is a quarter of the height")
    }

    @Test
    func anAxisThatDeclaresItsBoundsKeepsThemExactly() throws {
        let graph = try Self.graph(PlainGraphRenderingTests.cpu, .plain)
        let snapshot = try #require(graph.snapshot)
        #expect(snapshot.primaryAxis.intent == .share)
        let top = try #require(snapshot.primaryAxis.rangeMax)
        #expect(try #require(graph.drawnValueRange(for: .primary)) == 0...top, "0 to \(top), no headroom")
        // The rule itself, for each intent.
        func range(_ lower: Double, _ upper: Double) -> MetricsAxisRange {
            MetricsAxisRange(lower: lower, upper: upper)
        }
        let share = MetricsAxis(unit: snapshot.primaryAxis.unit, intent: .share, rangeMax: 100)
        let signed = MetricsAxis(unit: snapshot.primaryAxis.unit, intent: .signed, rangeMax: nil)
        let zeroBased = MetricsAxis(unit: snapshot.primaryAxis.unit, intent: .zeroBased, rangeMax: nil)
        #expect(MetricsGraphView.plainValueRange(MetricsAxisRange.choose(for: share, shown: [100]), axis: share) == 0...100)
        #expect(MetricsGraphView.plainValueRange(range(0, 73), axis: zeroBased) == 0...100)
        #expect(MetricsGraphView.plainValueRange(range(-40, 73), axis: signed) == -50...100)
        #expect(MetricsGraphView.plainValueRange(range(-40, 0), axis: signed) == -50...0, "no headroom above zero when nothing is above it")
    }
}
