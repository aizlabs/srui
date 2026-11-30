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
