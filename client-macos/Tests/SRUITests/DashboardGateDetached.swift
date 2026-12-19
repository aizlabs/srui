//
// DashboardGateDetached.swift
// SRUITests
//
// PX-073-G02, dashboard.md section 11.3 E4(e): "host series and history include the samples the
// server took while detached and no sample the server did not take". A pure judgement, so it is
// unit tested (DashboardGateDetachedTests) apart from the opt-in cloud run that applies it.
//
// Both halves are judged by the same rule (PR #151 review: the published runs read only the host
// CPU series, never the selected process's history): the points strictly between the relay's cut
// and the reconnect (box clock) number the detached time over the interval within 2, none is a gap,
// and consecutive points are one interval apart within the tolerance. A lost sample leaves a
// spacing of two intervals and an invented one a spacing short of one, so either fails.
//

import Foundation

enum DashboardGateDetached {
    struct Verdict {
        let passed: Bool
        let count: Int
        let expected: Double
        let gaps: Int
        let spacing: [Double]
    }

    /// One series across a cut from `cut` to `reconnect`, both on the box clock.
    static func judge(_ points: [GatePoint], cut: Double, reconnect: Double, interval: Double, tolerance: Double) -> Verdict {
        let during = points.filter { $0.at > cut && $0.at < reconnect }
        let gaps = during.filter { $0.gap != nil }.count
        let expected = (reconnect - cut) / interval
        let spacing = zip(during.dropFirst(), during).map { $0.at - $1.at }
        let passed = abs(Double(during.count) - expected) <= 2 && gaps == 0 && spacing.allSatisfy { abs($0 - interval) <= tolerance }
        return Verdict(passed: passed, count: during.count, expected: expected, gaps: gaps, spacing: spacing)
    }

    /// E4(e) as the ledger records it: `E4e` for the host CPU series and `E4e-history` for the
    /// selected process's drill-down history; the criterion passes only when both do.
    static func criterion(
        host: [GatePoint], history: [GatePoint], cut: Double, reconnect: Double, interval: Double, tolerance: Double
    ) -> [(id: String, passed: Bool, detail: String)] {
        func detail(_ series: String, _ verdict: Verdict) -> String {
            String(format: "while detached %.1f s the %@ gained %d samples (about %.1f expected at the interval), %d gaps, spacing %.2f..%.2f s",
                   reconnect - cut, series, verdict.count, verdict.expected, verdict.gaps,
                   verdict.spacing.min() ?? 0, verdict.spacing.max() ?? 0)
        }
        let hostVerdict = judge(host, cut: cut, reconnect: reconnect, interval: interval, tolerance: tolerance)
        let historyVerdict = judge(history, cut: cut, reconnect: reconnect, interval: interval, tolerance: tolerance)
        return [
            ("E4e", hostVerdict.passed, detail("host CPU series", hostVerdict)),
            ("E4e-history", historyVerdict.passed, detail("selected process's CPU history", historyVerdict)),
        ]
    }
}
