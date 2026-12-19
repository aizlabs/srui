//
// DashboardGateDetachedTests.swift
// SRUITests
//
// PX-073-G02, PR #151 review: DashboardGateDetached's E4(e) judgement on synthetic series across a
// 10 s cut. A series with every detached sample passes; one that lost a sample, gained one the
// server did not take, or shows a gap fails, and a correct host series does not carry a process
// history that lost or invented samples. The numeric fallback at 1 s (whole-second times,
// tolerance 1 s), where the times alone cannot see a lost row, is judged by the rows' ids.
//

import Foundation
import Testing

struct DashboardGateDetachedTests {
    static let cut = 1000.3, reconnect = 1010.5

    /// A sample every `interval` from 990 to 1020 s (box clock), exact times (the metrics profile).
    static func series(interval: Double = 1, phase: Double = 0) -> [GatePoint] {
        stride(from: 990 + phase, through: 1020, by: interval).map {
            GatePoint(at: $0, value: 25, gap: nil, text: "25.0%")
        }
    }

    /// SplitMix64, so every case is the same on every run.
    struct Random {
        var state: UInt64
        mutating func next() -> Double {
            state &+= 0x9E37_79B9_7F4A_7C15
            var z = state
            z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
            z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
            return Double((z ^ (z >> 31)) >> 11) / Double(1 << 53)
        }
    }

    /// The numeric fallback's view of a graph of two series sampled every 1 s as srtop does: tick
    /// k at `phase` + k s past 990 s, stamped when the scan reads the clock (up to `jitter` s later),
    /// shown to the second (`format_clock` truncates) and read as the second + 0.5 s. Each tick
    /// appends a row to "CPU busy" then to "CPU other", each taking the graph's next id.
    static func fallback(phase: Double, jitter: Double, seed: UInt64 = 7) -> [String: [GatePoint]] {
        var random = Random(state: seed)
        var graph: [String: [GatePoint]] = [:]
        var id: UInt64 = 41
        for tick in 0...30 {
            for label in ["CPU busy", "CPU other"] {
                let stamped = 990 + phase + Double(tick) + jitter * random.next()
                graph[label, default: []].append(GatePoint(
                    at: stamped.rounded(.down) + 0.5, value: 25, gap: nil, text: "25.0%", row: id))
                id += 1
            }
        }
        return graph
    }

    /// The same graph as a drill-down's: its "CPU busy" series named "CPU".
    static func asHistory(_ graph: [String: [GatePoint]]) -> [String: [GatePoint]] {
        Dictionary(uniqueKeysWithValues: graph.map { ($0.key == "CPU busy" ? "CPU" : $0.key, $0.value) })
    }

    static func without(_ points: [GatePoint], at: Double) -> [GatePoint] {
        points.filter { abs($0.at - at) > 1e-9 }
    }

    static func with(_ points: [GatePoint], _ extra: GatePoint) -> [GatePoint] {
        (points + [extra]).sorted { $0.at < $1.at }
    }

    static func judge(_ graph: [String: [GatePoint]], interval: Double = 1, tolerance: Double = 0.25) -> DashboardGateDetached.Verdict {
        DashboardGateDetached.judge(graph, series: "CPU busy", cut: cut, reconnect: reconnect, interval: interval, tolerance: tolerance)
    }

    static func passes(_ host: [GatePoint], _ history: [GatePoint], interval: Double = 1, tolerance: Double = 0.25) -> Bool {
        DashboardGateDetached.criterion(host: ["CPU busy": host], history: ["CPU": history], cut: cut, reconnect: reconnect,
                                        interval: interval, tolerance: tolerance).allSatisfy(\.passed)
    }

    @Test("every detached sample, and none more, passes at 1 s and 2 s", arguments: [1.0, 2.0])
    func aCompleteSeriesPasses(_ interval: Double) {
        let points = Self.series(interval: interval)
        #expect(Self.passes(points, points, interval: interval))
    }

    @Test("a lost, an invented or a gap sample while detached fails")
    func aDamagedSeriesFails() {
        let points = Self.series()
        let lost = Self.without(points, at: 1005)
        let invented = Self.with(points, GatePoint(at: 1005.5, value: 25, gap: nil, text: "25.0%"))
        let gapped = Self.without(points, at: 1005) + [GatePoint(at: 1005, value: nil, gap: "gap", text: "gap")]
        for damaged in [lost, invented, gapped.sorted { $0.at < $1.at }, []] {
            let verdict = Self.judge(["CPU busy": damaged])
            #expect(!verdict.passed, "\(verdict)")
        }
    }

    @Test("a correct host series does not carry a process history that lost or invented a detached sample")
    func theProcessHistoryIsJudgedToo() {
        let host = Self.series()
        let lost = Self.without(host, at: 1005)
        let invented = Self.with(host, GatePoint(at: 1005.5, value: 25, gap: nil, text: "25.0%"))
        for history in [lost, invented, []] {
            let checks = DashboardGateDetached.criterion(host: ["CPU busy": host], history: ["CPU": history], cut: Self.cut,
                                                         reconnect: Self.reconnect, interval: 1, tolerance: 0.25)
            #expect(checks.map(\.id) == ["E4e", "E4e-history"])
            #expect(checks.first { $0.id == "E4e" }?.passed == true)
            #expect(checks.first { $0.id == "E4e-history" }?.passed == false, "\(checks)")
            #expect(!Self.passes(host, history))
        }
        // And the other way round: the history cannot carry a damaged host series.
        #expect(!Self.passes(lost, host))
    }

    @Test("whole-second fallback times at a 2 s interval: a lost sample still fails")
    func fallbackTimesAtTwoSeconds() {
        // A fallback row's second + 0.5 s, so the spacing is the interval within 1 s.
        let points = Self.series(interval: 2, phase: 0.37).map {
            GatePoint(at: $0.at.rounded(.down) + 0.5, value: $0.value, gap: nil, text: $0.text)
        }
        #expect(Self.passes(points, points, interval: 2, tolerance: 1))
        let lost = points.filter { abs($0.at - 1004.5) > 1e-9 }
        #expect(lost.count == points.count - 1)
        #expect(!Self.passes(points, lost, interval: 2, tolerance: 1))
    }

    // MARK: The numeric fallback at 1 s, as the published runs were configured (tolerance 1 s)

    @Test("1 s fallback: scan-time jitter across a second boundary, nothing lost, passes",
          arguments: [(0.30, 0.05), (0.97, 0.08), (0.99, 0.30)])
    func fallbackJitterWithoutLossPasses(_ phase: Double, _ jitter: Double) {
        let graph = Self.fallback(phase: phase, jitter: jitter)
        let verdict = Self.judge(graph, tolerance: 1)
        #expect(verdict.passed, "\(verdict)")
        #expect(verdict.sequence?.missing == 0)
        let checks = DashboardGateDetached.criterion(host: graph, history: Self.asHistory(graph), cut: Self.cut,
                                                     reconnect: Self.reconnect, interval: 1, tolerance: 1)
        let allPassed = checks.allSatisfy(\.passed)
        #expect(allPassed, "\(checks)")
    }

    @Test("1 s fallback: the rounding the rule must accept does occur (spacings of 0 and 2 s)")
    func fallbackJitterReallyRounds() {
        let verdict = Self.judge(Self.fallback(phase: 0.97, jitter: 0.08), tolerance: 1)
        #expect(verdict.spacing.contains(0) || verdict.spacing.contains(2), "\(verdict.spacing)")
    }

    @Test("1 s fallback: one interior row lost fails, though its times alone pass", arguments: [1001.5, 1005.5, 1009.5])
    func fallbackLostRowFails(_ second: Double) {
        var graph = Self.fallback(phase: 0.30, jitter: 0.05)
        graph["CPU busy"] = Self.without(graph["CPU busy"] ?? [], at: second)
        // The review's case: ten whole-second points with one interior point removed.
        let timesOnly = graph.mapValues { $0.map { GatePoint(at: $0.at, value: $0.value, gap: $0.gap, text: $0.text) } }
        #expect(Self.judge(timesOnly, tolerance: 1).passed, "the times alone cannot see the loss")
        let verdict = Self.judge(graph, tolerance: 1)
        #expect(!verdict.passed, "\(verdict)")
        #expect(verdict.sequence?.missing == 1)
        // In the process history too.
        let checks = DashboardGateDetached.criterion(host: Self.fallback(phase: 0.30, jitter: 0.05), history: Self.asHistory(graph),
                                                     cut: Self.cut, reconnect: Self.reconnect, interval: 1, tolerance: 1)
        #expect(checks.first { $0.id == "E4e" }?.passed == true)
        #expect(checks.first { $0.id == "E4e-history" }?.passed == false, "\(checks)")
    }

    @Test("1 s fallback: the first or last detached row lost fails")
    func fallbackLostEdgeRowFails() {
        for first in [true, false] {
            var graph = Self.fallback(phase: 0.30, jitter: 0.05)
            let busy = graph["CPU busy"] ?? []
            let inside = busy.filter { $0.at > Self.cut && $0.at < Self.reconnect }
            #expect(inside.first?.at == 1000.5 && inside.last?.at == 1009.5)
            graph["CPU busy"] = Self.without(busy, at: first ? 1000.5 : 1009.5)
            let verdict = Self.judge(graph, tolerance: 1)
            #expect(!verdict.passed, "\(verdict)")
            #expect(verdict.sequence?.missing == 1)
        }
    }

    @Test("1 s fallback: a row the server did not issue fails")
    func fallbackInventedRowFails() {
        let graph = Self.fallback(phase: 0.30, jitter: 0.05)
        let busy = graph["CPU busy"] ?? []
        let invented: [GatePoint] = [
            GatePoint(at: 1005.5, value: 25, gap: nil, text: "25.0%"),                // no id
            GatePoint(at: 1005.5, value: 25, gap: nil, text: "25.0%", row: busy[15].row), // an id already held
            GatePoint(at: 1005.5, value: 25, gap: nil, text: "25.0%", row: 10_000),    // an id out of order
            GatePoint(at: 1005.5, value: 25, gap: nil, text: "25.0%", row: 1),         // an id out of order
        ]
        for extra in invented {
            var damaged = graph
            damaged["CPU busy"] = Self.with(busy, extra)
            let verdict = Self.judge(damaged, tolerance: 1)
            #expect(!verdict.passed, "\(extra): \(verdict)")
        }
    }

    @Test("1 s fallback: a row of another series of the graph lost in the span fails")
    func fallbackOtherSeriesHoleFails() {
        var graph = Self.fallback(phase: 0.30, jitter: 0.05)
        graph["CPU other"] = Self.without(graph["CPU other"] ?? [], at: 1004.5)
        #expect(!Self.judge(graph, tolerance: 1).passed)
    }

    @Test("ids far apart are judged without walking the range between them")
    func farApartIdsAreBounded() {
        var graph = Self.fallback(phase: 0.30, jitter: 0.05)
        var busy = graph["CPU busy"] ?? []
        busy[busy.count - 1] = GatePoint(at: busy[busy.count - 1].at, value: 25, gap: nil, text: "25.0%", row: UInt64.max)
        graph["CPU busy"] = busy
        // The last row is outside the span (after the reconnect's neighbour), so this still passes;
        // put the huge id inside it and the hole is counted, not walked.
        #expect(Self.judge(graph, tolerance: 1).passed)
        let index = busy.firstIndex { $0.at == 1005.5 }!
        busy[index] = GatePoint(at: 1005.5, value: 25, gap: nil, text: "25.0%", row: UInt64.max - 1)
        graph["CPU busy"] = busy
        let verdict = Self.judge(graph, tolerance: 1)
        #expect(!verdict.passed)
        #expect((verdict.sequence?.missing ?? 0) > 1_000_000)
    }
}
