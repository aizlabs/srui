//
// DashboardGateDetachedTests.swift
// SRUITests
//
// PX-073-G02, PR #151 review: DashboardGateDetached's E4(e) judgement on synthetic series across a
// 10 s cut (cut 1000.3 s, reconnect 1010.5 s, box clock). With the metrics profile's exact times
// (tolerance 0.25 s): every sample passes; a lost one (also the first or last detached one), an
// invented one, a gap, a missing bracketing sample, or a loss masked by a stamping ramp fails, in
// the host series and in the process history. With the numeric fallback at 1 s (whole-second
// times, tolerance 1 s), where the times alone cannot see a lost row, the rows' ids decide.
//

import Foundation
import Testing

struct DashboardGateDetachedTests {
    static let cut = 1000.3, reconnect = 1010.5

    static func point(_ at: Double, row: UInt64? = nil) -> GatePoint {
        GatePoint(at: at, value: 25, gap: nil, text: "25.0%", row: row)
    }

    /// A sample every `interval` from 990 to 1020 s, exact times (the metrics profile), each
    /// stamped `stamp(k)` after its tick.
    static func series(interval: Double = 1, phase: Double = 0, stamp: (Int) -> Double = { _ in 0 }) -> [GatePoint] {
        stride(from: 990 + phase, through: 1020, by: interval).enumerated().map { point($1 + stamp($0)) }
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

    /// The fallback rows of a graph of two series sampled every `interval` as srtop does: tick k
    /// at `phase` + k I past 990 s, stamped when the scan reads the clock (up to `jitter` s later),
    /// shown to the second (`format_clock` truncates) and read as the second + 0.5 s. Each tick
    /// appends a row to "CPU busy" then to "CPU other", each taking the graph's next id.
    static func fallback(phase: Double, jitter: Double, interval: Double = 1, seed: UInt64 = 7) -> [String: [GatePoint]] {
        var random = Random(state: seed)
        var graph: [String: [GatePoint]] = [:]
        var id: UInt64 = 41
        for tick in 0...Int(30 / interval) {
            for label in ["CPU busy", "CPU other"] {
                let stamped = 990 + phase + Double(tick) * interval + jitter * random.next()
                graph[label, default: []].append(point(stamped.rounded(.down) + 0.5, row: id))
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

    /// The metrics profile: exact times, tolerance 0.25 s.
    static func metrics(_ points: [GatePoint], interval: Double = 1) -> DashboardGateDetached.Verdict {
        DashboardGateDetached.judge(["CPU busy": points], rows: nil, series: "CPU busy", cut: cut, reconnect: reconnect,
                                    interval: interval, tolerance: 0.25, uncertainty: 0)
    }

    /// The numeric fallback: whole-second rows, tolerance 1 s, judged with their ids unless `ids` is false.
    static func fallbackJudge(_ graph: [String: [GatePoint]], interval: Double = 1, ids: Bool = true) -> DashboardGateDetached.Verdict {
        DashboardGateDetached.judge(graph, rows: ids ? graph : nil, series: "CPU busy", cut: cut, reconnect: reconnect,
                                    interval: interval, tolerance: 1, uncertainty: 0.5)
    }

    static func checks(host: [GatePoint], history: [GatePoint], interval: Double = 1) -> [(id: String, passed: Bool, detail: String)] {
        DashboardGateDetached.criterion(host: ["CPU busy": host], hostRows: nil, history: ["CPU": history], historyRows: nil,
                                        cut: cut, reconnect: reconnect, interval: interval, tolerance: 0.25, uncertainty: 0)
    }

    static func passed(_ checks: [(id: String, passed: Bool, detail: String)], _ id: String) -> Bool? {
        checks.first { $0.id == id }?.passed
    }

    // MARK: The metrics profile

    @Test("every detached sample and both bracketing ones, nothing more, pass at 1 s and 2 s", arguments: [1.0, 2.0])
    func aCompleteSeriesPasses(_ interval: Double) {
        let points = Self.series(interval: interval)
        let checks = Self.checks(host: points, history: points, interval: interval)
        #expect(Self.passed(checks, "E4e") == true, "\(checks)")
        #expect(Self.passed(checks, "E4e-history") == true, "\(checks)")
    }

    @Test("stamping jitter and one late tick, nothing lost, pass")
    func jitterWithoutLossPasses() {
        var random = Random(state: 3)
        let jittered = Self.series { _ in 0.1 * random.next() }
        #expect(Self.metrics(jittered).passed, "\(Self.metrics(jittered))")
        // MissedTickBehavior::Delay: a tick 0.2 s late moves every later one.
        let delayed = Self.series { $0 >= 14 ? 0.2 : 0 }
        #expect(Self.metrics(delayed).passed, "\(Self.metrics(delayed))")
    }

    @Test("the review's case: the first or last detached sample lost fails, in the host series and the history",
          arguments: [1001.0, 1010.0])
    func aLostEdgeSampleFails(_ second: Double) {
        let host = Self.series()
        let lost = Self.without(host, at: second)
        #expect(lost.count == host.count - 1)
        #expect(!Self.metrics(lost).passed, "\(Self.metrics(lost))")
        let checks = Self.checks(host: host, history: lost)
        #expect(Self.passed(checks, "E4e") == true)
        #expect(Self.passed(checks, "E4e-history") == false, "\(checks)")
        #expect(Self.passed(Self.checks(host: lost, history: host), "E4e") == false)
    }

    @Test("at 2 s the first or last detached sample lost fails", arguments: [1002.0, 1010.0])
    func aLostEdgeSampleFailsAtTwoSeconds(_ second: Double) {
        let host = Self.series(interval: 2)
        let lost = Self.without(host, at: second)
        #expect(lost.count == host.count - 1)
        #expect(!Self.metrics(lost, interval: 2).passed, "\(Self.metrics(lost, interval: 2))")
        #expect(Self.passed(Self.checks(host: host, history: lost, interval: 2), "E4e-history") == false)
    }

    @Test("a lost interior sample, an invented one or a gap fails", arguments: [1.0, 2.0])
    func aDamagedSeriesFails(_ interval: Double) {
        let points = Self.series(interval: interval)
        let lost = Self.without(points, at: 1006)
        let invented = Self.with(points, Self.point(1006 + interval / 2))
        let inventedAtEdges = [Self.with(points, Self.point(1000.4)), Self.with(points, Self.point(1010.4))]
        let gapped = Self.without(points, at: 1006) + [GatePoint(at: 1006, value: nil, gap: "gap", text: "gap")]
        for damaged in [lost, invented, gapped.sorted { $0.at < $1.at }, []] + inventedAtEdges {
            let verdict = Self.metrics(damaged, interval: interval)
            #expect(!verdict.passed, "\(verdict)")
        }
    }

    @Test("a series without a sample at or before the cut, or at or after the reconnect, fails")
    func anUnbracketedSeriesFails() {
        let points = Self.series()
        let noBefore = points.filter { $0.at > Self.cut }
        let noAfter = points.filter { $0.at < Self.reconnect }
        for partial in [noBefore, noAfter] {
            let verdict = Self.metrics(partial)
            #expect(!verdict.bracketed && !verdict.passed, "\(verdict)")
        }
    }

    @Test("a loss masked by a stamping ramp passes every step but fails the telescoped count")
    func aMaskedLossFailsTheCount() {
        // Each sample stamped 0.24 s later than the one before, from 1001 to 1005; 1006 lost; the
        // next stamped 0.2 s after its tick: every step is within 0.25 s of 1 s.
        let ramp = Self.series { tick in
            let k = tick - 11 // 1001 s is tick 11
            return k < 0 ? 0 : (k <= 4 ? 0.24 * Double(k) : 0.2)
        }
        let lost = ramp.filter { abs($0.at - 1006.2) > 1e-9 }
        #expect(lost.count == ramp.count - 1)
        let verdict = Self.metrics(lost)
        #expect(verdict.spacing.allSatisfy { abs($0 - 1) <= 0.25 }, "\(verdict.spacing)")
        #expect(!verdict.passed, "\(verdict)")
        #expect(abs(verdict.drift) >= 0.5)
    }

    @Test("a slow scan just before the cut does not mask the lost first detached sample")
    func aSlowScanBeforeTheCutDoesNotMaskALoss() {
        // Ticks at 989.5 + k s: 999.5 stamped 0.79 s late (1000.29, just before the cut), 1000.5
        // lost, the rest 0.1 s late: the count telescopes to 0.31 s of drift, under half an interval,
        // and every step strictly inside is 1 s; only the bracket's first step (1.31 s) shows the loss.
        let points = Self.series(phase: -0.5) { tick in tick == 10 ? 0.79 : (tick > 10 ? 0.1 : 0) }
            .filter { abs($0.at - 1000.6) > 1e-9 }
        let verdict = Self.metrics(points)
        #expect(abs(verdict.drift) < 0.5, "\(verdict)")
        #expect(!verdict.passed, "\(verdict)")
    }

    // MARK: The numeric fallback, as the published runs were configured

    @Test("1 s fallback: scan-time jitter across a second boundary, nothing lost, passes",
          arguments: [(0.30, 0.05), (0.97, 0.08), (0.99, 0.30)])
    func fallbackJitterWithoutLossPasses(_ phase: Double, _ jitter: Double) {
        let graph = Self.fallback(phase: phase, jitter: jitter)
        let verdict = Self.fallbackJudge(graph)
        #expect(verdict.passed, "\(verdict)")
        #expect(verdict.sequence?.missing == 0)
        let checks = DashboardGateDetached.criterion(host: graph, hostRows: graph, history: Self.asHistory(graph),
                                                     historyRows: Self.asHistory(graph), cut: Self.cut, reconnect: Self.reconnect,
                                                     interval: 1, tolerance: 1, uncertainty: 0.5)
        let allPassed = checks.allSatisfy(\.passed)
        #expect(allPassed, "\(checks)")
    }

    @Test("1 s fallback: the rounding the rule must accept does occur (spacings of 0 and 2 s)")
    func fallbackJitterReallyRounds() {
        let verdict = Self.fallbackJudge(Self.fallback(phase: 0.97, jitter: 0.08))
        #expect(verdict.spacing.contains(0) || verdict.spacing.contains(2), "\(verdict.spacing)")
    }

    @Test("1 s fallback: one interior row lost fails, though its times alone pass", arguments: [1001.5, 1005.5, 1009.5])
    func fallbackLostRowFails(_ second: Double) {
        var graph = Self.fallback(phase: 0.30, jitter: 0.05)
        graph["CPU busy"] = Self.without(graph["CPU busy"] ?? [], at: second)
        #expect(Self.fallbackJudge(graph, ids: false).passed, "the times alone cannot see the loss")
        let verdict = Self.fallbackJudge(graph)
        #expect(!verdict.passed, "\(verdict)")
        #expect(verdict.sequence?.missing == 1)
        let host = Self.fallback(phase: 0.30, jitter: 0.05)
        let checks = DashboardGateDetached.criterion(host: host, hostRows: host, history: Self.asHistory(graph),
                                                     historyRows: Self.asHistory(graph), cut: Self.cut, reconnect: Self.reconnect,
                                                     interval: 1, tolerance: 1, uncertainty: 0.5)
        #expect(Self.passed(checks, "E4e") == true)
        #expect(Self.passed(checks, "E4e-history") == false, "\(checks)")
    }

    @Test("1 s and 2 s fallback: the first or last detached row lost fails", arguments: [1.0, 2.0])
    func fallbackLostEdgeRowFails(_ interval: Double) {
        let whole = Self.fallbackJudge(Self.fallback(phase: 0.30, jitter: 0.05, interval: interval), interval: interval)
        #expect(whole.passed, "\(whole)")
        for first in [true, false] {
            var graph = Self.fallback(phase: 0.30, jitter: 0.05, interval: interval)
            let busy = graph["CPU busy"] ?? []
            let inside = busy.filter { $0.at > Self.cut && $0.at < Self.reconnect }
            graph["CPU busy"] = Self.without(busy, at: first ? inside.first!.at : inside.last!.at)
            let verdict = Self.fallbackJudge(graph, interval: interval)
            #expect(!verdict.passed, "\(verdict)")
            #expect(verdict.sequence?.missing == 1)
        }
    }

    @Test("1 s fallback: a row the server did not issue fails")
    func fallbackInventedRowFails() {
        let graph = Self.fallback(phase: 0.30, jitter: 0.05)
        let busy = graph["CPU busy"] ?? []
        let invented: [GatePoint] = [
            Self.point(1005.5),                     // no id
            Self.point(1005.5, row: busy[15].row),  // an id already held
            Self.point(1005.5, row: 10_000),        // an id out of order
            Self.point(1005.5, row: 1),             // an id out of order
            Self.point(1000.5),                     // no id, first detached second
            Self.point(1010.5),                     // no id, the reconnect's second
        ]
        for extra in invented {
            var damaged = graph
            damaged["CPU busy"] = Self.with(busy, extra)
            let verdict = Self.fallbackJudge(damaged)
            #expect(!verdict.passed, "\(extra): \(verdict)")
        }
    }

    @Test("fallback rows that do not reach past the reconnect fail")
    func fallbackUnbracketedRowsFail() {
        var graph = Self.fallback(phase: 0.30, jitter: 0.05)
        graph = graph.mapValues { $0.filter { $0.at < 1010 } }
        let verdict = Self.fallbackJudge(graph)
        #expect(!verdict.passed)
        #expect(verdict.sequence?.bracketed == false)
    }

    @Test("1 s fallback: a row of another series of the graph lost in the span fails")
    func fallbackOtherSeriesHoleFails() {
        var graph = Self.fallback(phase: 0.30, jitter: 0.05)
        graph["CPU other"] = Self.without(graph["CPU other"] ?? [], at: 1004.5)
        #expect(!Self.fallbackJudge(graph).passed)
    }

    @Test("the metrics profile with its fallback rows: a row lost with its transaction fails")
    func metricsWithRowsJudgesTheIds() {
        let native = Self.series(phase: 0.3)
        var rows = Self.fallback(phase: 0.30, jitter: 0)
        let checks = { (rows: [String: [GatePoint]]) in
            DashboardGateDetached.criterion(host: ["CPU busy": native], hostRows: rows, history: ["CPU": native],
                                            historyRows: Self.asHistory(rows), cut: Self.cut, reconnect: Self.reconnect,
                                            interval: 1, tolerance: 0.25, uncertainty: 0)
        }
        let whole = checks(rows)
        let allPassed = whole.allSatisfy(\.passed)
        #expect(allPassed, "\(whole)")
        rows["CPU other"] = Self.without(rows["CPU other"] ?? [], at: 1004.5)
        let holed = checks(rows)
        #expect(Self.passed(holed, "E4e") == false && Self.passed(holed, "E4e-history") == false, "\(holed)")
    }

    @Test("ids far apart are judged without walking the range between them")
    func farApartIdsAreBounded() {
        var graph = Self.fallback(phase: 0.30, jitter: 0.05)
        var busy = graph["CPU busy"] ?? []
        // The last row is outside the span (past the reconnect's bracketing row), so this passes.
        busy[busy.count - 1] = Self.point(busy[busy.count - 1].at, row: UInt64.max)
        graph["CPU busy"] = busy
        #expect(Self.fallbackJudge(graph).passed)
        // Inside the span the hole is counted, not walked.
        let index = busy.firstIndex { $0.at == 1005.5 }!
        busy[index] = Self.point(1005.5, row: UInt64.max - 1)
        graph["CPU busy"] = busy
        let verdict = Self.fallbackJudge(graph)
        #expect(!verdict.passed)
        #expect((verdict.sequence?.missing ?? 0) > 1_000_000)
    }
}
