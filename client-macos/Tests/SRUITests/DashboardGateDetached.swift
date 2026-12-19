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
// and consecutive points are one interval apart within the tolerance.
//
// With the metrics profile the times are the samples' exact milliseconds, so a lost sample leaves a
// spacing of two intervals and an invented one a spacing short of one, and the 0.25 s tolerance
// rejects either. A numeric-fallback row is timed only to the second (`format_clock` truncates),
// and srtop stamps a sample when its scan reads the clock, one tick (fixed rate, delayed after a
// late tick) plus the scan's own time: two rows one interval apart can read 0, 1 or 2 s apart, so
// at a 1 s interval no rule on those times can tell a lost row from rounding (PR #151 review). The
// fallback rows carry what can: their item ids, which the SDK issues from one counter per graph,
// one per row it appends (`SeriesTxn::next_row_id`), for every series of the graph. For those rows
// the series' rows from the one before the cut to the one after the reconnect must carry ids that
// rise with time, and every id between the first and the last must be a row the replica holds: a
// row lost in the replica leaves a hole, and a row the server did not issue has no id in order.
// A hole left by another series of the same graph fails too (a lost row all the same).
//

import Foundation

enum DashboardGateDetached {
    /// The fallback rows' ids across the cut: the series' rows' first and last id, the ids in
    /// between that no row of the graph holds, and whether the ids rise with time.
    struct Sequence {
        let first: UInt64
        let last: UInt64
        let missing: UInt64
        let holes: [ClosedRange<UInt64>]
        let ordered: Bool
        let unnumbered: Int
        let duplicated: Int
        var passed: Bool { missing == 0 && ordered && unnumbered == 0 && duplicated == 0 }
    }

    struct Verdict {
        let passed: Bool
        let count: Int
        let expected: Double
        let gaps: Int
        let spacing: [Double]
        /// Nil for a series without row ids (the metrics profile's native graph).
        let sequence: Sequence?
    }

    /// One series of `graph` across a cut from `cut` to `reconnect`, both on the box clock.
    static func judge(
        _ graph: [String: [GatePoint]], series label: String, cut: Double, reconnect: Double, interval: Double, tolerance: Double
    ) -> Verdict {
        let points = (graph[label] ?? []).sorted { ($0.at, $0.row ?? 0) < ($1.at, $1.row ?? 0) }
        let inside = points.indices.filter { points[$0].at > cut && points[$0].at < reconnect }
        let during = inside.map { points[$0] }
        let gaps = during.filter { $0.gap != nil }.count
        let expected = (reconnect - cut) / interval
        let spacing = zip(during.dropFirst(), during).map { $0.at - $1.at }
        var passed = abs(Double(during.count) - expected) <= 2 && gaps == 0 && spacing.allSatisfy { abs($0 - interval) <= tolerance }
        var sequence: Sequence?
        if graph.values.contains(where: { $0.contains { $0.row != nil } }), let low = inside.first, let high = inside.last {
            sequence = Self.sequence(graph, points[max(low - 1, 0)...min(high + 1, points.count - 1)])
            passed = passed && sequence?.passed == true
        }
        return Verdict(passed: passed, count: during.count, expected: expected, gaps: gaps, spacing: spacing, sequence: sequence)
    }

    /// O(n log n) in the graph's rows, whatever the ids: holes are found between the sorted ids the
    /// replica holds, never by walking the id range.
    static func sequence(_ graph: [String: [GatePoint]], _ span: ArraySlice<GatePoint>) -> Sequence {
        let numbered = span.compactMap(\.row)
        let all = graph.values.flatMap { $0 }.compactMap(\.row)
        let held = Set(all)
        let first = numbered.min() ?? 0, last = numbered.max() ?? 0
        let inRange = held.filter { $0 >= first && $0 <= last }.sorted()
        var holes: [ClosedRange<UInt64>] = []
        for (next, previous) in zip(inRange.dropFirst(), inRange) where next - previous > 1 {
            holes.append((previous + 1)...(next - 1))
        }
        let missing = holes.reduce(UInt64(0)) { $0 + ($1.upperBound - $1.lowerBound + 1) }
        return Sequence(
            first: first, last: last, missing: missing, holes: Array(holes.prefix(3)),
            ordered: zip(numbered.dropFirst(), numbered).allSatisfy { $0 > $1 },
            unnumbered: span.count - numbered.count, duplicated: all.count - held.count)
    }

    /// E4(e) as the ledger records it: `E4e` for the host CPU series and `E4e-history` for the
    /// selected process's drill-down history; the criterion passes only when both do.
    static func criterion(
        host: [String: [GatePoint]], history: [String: [GatePoint]], cut: Double, reconnect: Double, interval: Double, tolerance: Double
    ) -> [(id: String, passed: Bool, detail: String)] {
        func detail(_ series: String, _ verdict: Verdict) -> String {
            var text = String(format: "while detached %.1f s the %@ gained %d samples (about %.1f expected at the interval), %d gaps, spacing %.2f..%.2f s",
                              reconnect - cut, series, verdict.count, verdict.expected, verdict.gaps,
                              verdict.spacing.min() ?? 0, verdict.spacing.max() ?? 0)
            if let sequence = verdict.sequence {
                text += "; fallback row ids #\(sequence.first)..#\(sequence.last): \(sequence.missing) missing"
                    + (sequence.holes.isEmpty ? "" : " (\(sequence.holes.map { "#\($0.lowerBound)..#\($0.upperBound)" }.joined(separator: ", ")))")
                    + ", \(sequence.ordered ? "rising with time" : "NOT rising with time")"
                    + ", \(sequence.unnumbered) without an id, \(sequence.duplicated) duplicated"
            }
            return text
        }
        let hostVerdict = judge(host, series: "CPU busy", cut: cut, reconnect: reconnect, interval: interval, tolerance: tolerance)
        let historyVerdict = judge(history, series: "CPU", cut: cut, reconnect: reconnect, interval: interval, tolerance: tolerance)
        return [
            ("E4e", hostVerdict.passed, detail("host CPU series", hostVerdict)),
            ("E4e-history", historyVerdict.passed, detail("selected process's CPU history", historyVerdict)),
        ]
    }
}
