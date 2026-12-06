//
// MetricsPresentationTests.swift
// MetricsTests
//
// AppKit-free presentation edge cases raised in PR #132 review (`metrics-profile.md` 5.1, 5.2, 8.3,
// 9; G1/T1): an epoch near 2^64 is legal content whose sample times overflow, so every wording
// path degrades to a defined text instead of trapping; a gap lasts until the next item of its
// series, so one that began left of the visible window still covers the part inside it.
//

import Foundation
import Metrics
import MetricsFixtureSupport
import SemanticModel
import Testing

private let ns = MetricsFixtures.namespace

private func graph(_ store: SemanticStore, _ id: UInt64 = 10) throws -> MetricsGraphSnapshot {
    let node = try #require(store.getNode(NodeId(id)))
    return try #require(MetricsGraphSnapshot(node: node, store: store, namespace: ns))
}

@Suite("Metrics presentation edge cases (PX-073 review)")
struct MetricsPresentationTests {
    @Test("An epoch near 2^64 is accepted (as by Rust, G1 bounds it only below) and no sample time traps")
    func maximalEpochsNeverTrap() throws {
        // Fixture 01's samples sit at offsets 0, 1000, 2000, 3000 and 4000.
        for epoch in [UInt64.max, UInt64.max - 2500, UInt64.max - 4000] {
            let store = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json", graphEpoch: epoch)
            let snapshot = try graph(store)
            #expect(snapshot.epochUnixMs == epoch)
            let series = try #require(snapshot.series.first)
            for index in series.samples.indices {
                let offset = series.samples[index].offset
                let representable = epoch.addingReportingOverflow(offset).overflow == false
                let text = MetricsAccessibility.itemText(series, at: index, epochUnixMs: epoch, utcOffsetSeconds: 0)
                let clock = MetricsFormat.sampleClock(epochUnixMs: epoch, offset: Int64(offset))
                #expect((clock != nil) == representable, "epoch \(epoch) offset \(offset)")
                if representable {
                    #expect(text.contains(clock!), "\(text)")
                } else {
                    #expect(text.hasSuffix("time unknown"), "\(text)")
                }
            }
            _ = MetricsAccessibility.seriesValue(series, epochUnixMs: epoch, utcOffsetSeconds: 0)
            let layout = MetricsPlotLayout(graph: snapshot, width: 300, height: 100)
            #expect(layout.rightOffset == 4000)
            // The local zone offset is added after the overflow check and never traps either.
            for zone: Int32 in [-50_400, 0, 50_400] {
                _ = MetricsFormat.sampleClock(epochUnixMs: epoch, offset: layout.rightOffset, utcOffsetSeconds: zone)
            }
        }
        #expect(MetricsFormat.sampleClock(epochUnixMs: .max, offset: 1) == nil)
        #expect(MetricsFormat.sampleClock(epochUnixMs: .max, offset: 0) != nil)
        #expect(MetricsFormat.sampleClock(epochUnixMs: 1, offset: -2) == nil, "before the zero of Unix time")
        #expect(MetricsFormat.sampleClock(epochUnixMs: 1_800_000_000_000, offset: 1000) == "08:00:01")
    }

    /// Fixture 07's graph, made a 1,000 ms window, with series A (slot 101) and B (slot 102) given
    /// `aItems` and `bItems`. Built with the generic store: this tests layout, not validation.
    private func windowedGraph(a aItems: [ModelItem], b bItems: [ModelItem]) throws -> MetricsGraphSnapshot {
        var store = try MetricsFixtures.capableSetupState("07-unsupported-client-fallback.json").0
        try store.apply([
            .setProperty(id: NodeId(10), property: ns.property(MetricsPropertyID.windowMs), value: .unsignedInt(1000)),
            .modelDelete(id: ModelId(101), index: 0, count: 1, itemIds: []),
            .modelDelete(id: ModelId(102), index: 0, count: 1, itemIds: []),
            .modelInsert(id: ModelId(101), index: 0, items: aItems),
            .modelInsert(id: ModelId(102), index: 0, items: bItems),
        ])
        return try graph(store)
    }

    private func value(_ offset: UInt64, _ v: Double) -> ModelItem {
        ModelItem(itemID: ItemId(offset), value: .float64(v))
    }

    private func gap(_ offset: UInt64, _ reason: GapReason) -> ModelItem {
        ModelItem(itemID: ItemId(offset), value: .unsignedInt(reason.rawValue))
    }

    // MARK: Interval steps (round 3)

    /// Fixture 01's CPU graph (an `interval` series: warming_up at 0, then 12.5, 37.4, 100.0 and
    /// 0.0 at 1000-4000) with a 5,000 ms window: left edge -1000, 80 points per second at 400 wide.
    private func cpuGraph(window: UInt64 = 5000, extra: [StoreOperation] = []) throws -> MetricsGraphSnapshot {
        var store = try MetricsFixtures.capableSetupState("01-negotiated-cpu-graph.json").0
        try store.apply([.setProperty(id: NodeId(10), property: ns.property(MetricsPropertyID.windowMs), value: .unsignedInt(window))] + extra)
        return try graph(store)
    }

    @Test("An interval series is drawn as steps held over (previous, offset]; after a gap it starts at its own offset")
    func intervalSeriesAreSteps() throws {
        let snapshot = try cpuGraph()
        #expect(snapshot.series.first?.kind == .interval)
        let layout = MetricsPlotLayout(graph: snapshot, width: 400, height: 100)
        let line = try #require(layout.series.first)
        let points = try #require(line.segments.first).map { [$0.x, $0.y] }
        #expect(points == [[160, 12.5], [160, 37.4], [240, 37.4], [240, 100], [320, 100], [320, 0], [400, 0]])
        #expect(line.gaps.count == 1 && line.gaps[0].startX == 80 && line.gaps[0].endX == 160, "warming_up holds until 1000")

        // A 2,500 ms window (left edge 1500): 37.4 covers (1000, 2000], so its step starts at the
        // left edge although the 1000 sample itself is outside the window.
        let narrow = MetricsPlotLayout(graph: try cpuGraph(window: 2500), width: 400, height: 100)
        let clipped = try #require(narrow.series.first?.segments.first).map { [$0.x, $0.y] }
        #expect(clipped == [[0, 37.4], [80, 37.4], [80, 100], [240, 100], [240, 0], [400, 0]])
    }

    @Test("No step is ever drawn across a gap")
    func stepsNeverCrossAGap() throws {
        // 12.5 at 1000, then a collector_error gap at 1500, then 37.4 at 2000 and 100 at 3000.
        let snapshot = try cpuGraph(extra: [
            .modelDelete(id: ModelId(101), index: 0, count: 5, itemIds: []),
            .modelInsert(id: ModelId(101), index: 0, items: [
                ModelItem(itemID: ItemId(1000), value: .float64(12.5)),
                ModelItem(itemID: ItemId(1500), value: .unsignedInt(GapReason.collectorError.rawValue)),
                ModelItem(itemID: ItemId(2000), value: .float64(37.4)),
                ModelItem(itemID: ItemId(3000), value: .float64(100)),
            ]),
        ])
        let layout = MetricsPlotLayout(graph: snapshot, width: 400, height: 100)
        let line = try #require(layout.series.first)
        #expect(line.segments.map { $0.map { [$0.x, $0.y] } } == [
            [[240, 12.5]],
            [[320, 37.4], [320, 100], [400, 100]],
        ])
        // The right edge is the newest offset, 3000: left edge -2000.
        let gap = try #require(line.gaps.first)
        #expect(gap.startX == 280 && gap.endX == 320)
        #expect(!line.segments.joined().contains { $0.x > gap.startX && $0.x < gap.endX }, "nothing drawn inside the gap")
    }

    @Test("An instant series stays one point per sample")
    func instantSeriesAreUnchanged() throws {
        let store = try MetricsFixtures.capableSetupState("02-units-and-axes.json").0
        let snapshot = try graph(store)
        let instant = try #require(snapshot.series.first)
        #expect(instant.kind == .instant)
        let layout = MetricsPlotLayout(graph: snapshot, width: 400, height: 100)
        #expect(layout.series[0].segments.map(\.count) == [instant.samples.count])
        for offset: Int64 in [-1, 0, 500, 1000, 5000] {
            #expect(instant.sampleIndex(covering: offset) == instant.sampleIndex(atOrBefore: offset))
        }
    }

    @Test("A crosshair reading is the item whose span covers the offset")
    func crosshairCoversIntervals() throws {
        let series = try #require(try cpuGraph().series.first)
        // Items: 0 gap, 1 @1000, 2 @2000, 3 @3000, 4 @4000.
        #expect(series.sampleIndex(covering: -1) == nil)
        #expect(series.sampleIndex(covering: 0) == 0)
        #expect(series.sampleIndex(covering: 500) == 0, "inside the gap: the gap, not the value after it")
        #expect(series.sampleIndex(covering: 1000) == 1)
        #expect(series.sampleIndex(covering: 1001) == 2, "(1000, 2000] belongs to the 2000 value")
        #expect(series.sampleIndex(atOrBefore: 1001) == 1)
        #expect(series.sampleIndex(covering: 2000) == 2)
        #expect(series.sampleIndex(covering: 3999) == 4)
        #expect(series.sampleIndex(covering: 9999) == 4)
    }

    @Test("A gauge's detail line carries its denominator and its (last good) sample time")
    func gaugeDetailText() throws {
        let fixture = try MetricsFixtures.load("04-gaps-and-staleness.json")
        let store = try MetricsFixtures.capableSetupState("04-gaps-and-staleness.json").0
        // Warming up: no figure, so no sample time; the denominator still completes the meaning.
        let warming = try #require(store.getNode(NodeId(40)).flatMap { MetricsGaugeSnapshot(node: $0, namespace: ns) })
        #expect(warming.detailText(utcOffsetSeconds: 0) == "of 8 logical CPUs")
        for (state, words) in [("stale", "last good value sampled"), ("collector_error", "last good value sampled"), ("ok", "sampled")] {
            var ops = try MetricsFixtures.operations(try MetricsFixtures.caseNamed(fixture, "gauge-stale-keeps-last-good-value")["ops"])
            ops[0] = .setProperty(id: NodeId(40), property: ns.property(MetricsPropertyID.metricState), value: .string(state))
            var next = store
            try next.apply(ops)
            let gauge = try #require(next.getNode(NodeId(40)).flatMap { MetricsGaugeSnapshot(node: $0, namespace: ns) })
            #expect(gauge.detailText(utcOffsetSeconds: 0) == "of 8 logical CPUs, \(words) 08:00:04", "\(state)")
            #expect(gauge.detailText(utcOffsetSeconds: 3600) == "of 8 logical CPUs, \(words) 09:00:04", "\(state), local zone")
        }
    }

    @Test("An ongoing gap that began before the window covers the whole visible window")
    func ongoingGapFromBeforeTheWindow() throws {
        let snapshot = try windowedGraph(a: [gap(0, .collectorError)], b: [value(5000, 512)])
        let layout = MetricsPlotLayout(graph: snapshot, width: 400, height: 100)
        #expect(layout.leftOffset == 4000 && layout.rightOffset == 5000)
        let a = try #require(layout.series.first)
        #expect(a.segments.isEmpty)
        #expect(a.gaps.count == 1, "spans [4000, 5000]")
        #expect(a.gaps.first?.startX == 0 && a.gaps.first?.endX == 400 && a.gaps.first?.reason == .collectorError)
    }

    @Test("A closed gap that straddles the left edge is clamped to it; one that ended before is not drawn")
    func closedGapsAreIntersectedWithTheWindow() throws {
        let snapshot = try windowedGraph(
            a: [gap(1000, .paused), value(3000, 1024), gap(3500, .stale), value(4500, 2048)],
            b: [value(5000, 512)]
        )
        let layout = MetricsPlotLayout(graph: snapshot, width: 400, height: 100)
        let a = try #require(layout.series.first)
        // The paused gap ended at 3000 (left of 4000) and the 3000 sample is outside: neither is drawn.
        #expect(a.gaps.map(\.reason) == [.stale])
        #expect(a.gaps.first?.startX == 0, "clamped to the left edge")
        #expect(a.gaps.first?.endX == 200, "ends at its next item, 4500")
        #expect(a.segments.map(\.count) == [1])
        #expect(a.segments.first?.first?.x == 200)
    }
}
