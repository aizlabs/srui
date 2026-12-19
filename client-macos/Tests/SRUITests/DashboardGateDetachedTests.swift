//
// DashboardGateDetachedTests.swift
// SRUITests
//
// PX-073-G02, PR #151 review: DashboardGateDetached's E4(e) judgement on synthetic series across a
// 10 s cut. A series with every detached sample passes; one that lost a sample, gained one the
// server did not take, or shows a gap fails, and a correct host series does not carry a process
// history that lost or invented samples.
//

import Foundation
import Testing

struct DashboardGateDetachedTests {
    static let cut = 1000.3, reconnect = 1010.5

    /// A sample every `interval` from 990 to 1020 s (box clock).
    static func series(interval: Double = 1, phase: Double = 0) -> [GatePoint] {
        stride(from: 990 + phase, through: 1020, by: interval).map {
            GatePoint(at: $0, value: 25, gap: nil, text: "25.0%")
        }
    }

    static func without(_ points: [GatePoint], at: Double) -> [GatePoint] {
        points.filter { abs($0.at - at) > 1e-9 }
    }

    static func with(_ points: [GatePoint], _ extra: GatePoint) -> [GatePoint] {
        (points + [extra]).sorted { $0.at < $1.at }
    }

    static func passes(_ host: [GatePoint], _ history: [GatePoint], interval: Double = 1, tolerance: Double = 0.25) -> Bool {
        DashboardGateDetached.criterion(host: host, history: history, cut: cut, reconnect: reconnect,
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
            let verdict = DashboardGateDetached.judge(damaged, cut: Self.cut, reconnect: Self.reconnect, interval: 1, tolerance: 0.25)
            #expect(!verdict.passed, "\(verdict)")
        }
    }

    @Test("a correct host series does not carry a process history that lost or invented a detached sample")
    func theProcessHistoryIsJudgedToo() {
        let host = Self.series()
        let lost = Self.without(host, at: 1005)
        let invented = Self.with(host, GatePoint(at: 1005.5, value: 25, gap: nil, text: "25.0%"))
        for history in [lost, invented, []] {
            let checks = DashboardGateDetached.criterion(host: host, history: history, cut: Self.cut, reconnect: Self.reconnect,
                                                         interval: 1, tolerance: 0.25)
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
}
