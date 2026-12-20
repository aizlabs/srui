//
// DashboardGateDetached.swift
// SRUITests
//
// PX-073-G02, dashboard.md section 11.3 E4(e): "host series and history include the samples the
// server took while detached and no sample the server did not take". A pure judgement, so it is
// unit tested (DashboardGateDetachedTests) apart from the opt-in cloud run that applies it.
//
// Both halves, the host CPU series (`E4e`) and the selected process's drill-down history
// (`E4e-history`), are judged by the same rules (PR #151 review), and E4(e) passes only when both
// do. Each series is judged on its bracket: the last sample at or before the relay's cut, every
// sample strictly between the cut and the reconnect, and the first sample at or after the
// reconnect (box clock). Without both bracketing samples the series fails: the harness reads it
// after the resume completed, which E4(c) defines as every panel showing a sample newer than the
// reconnect, and after 15 s of sampling before the cut, so a missing one is a lost one.
//
// The model. srtop samples on one ticker (fixed rate; `MissedTickBehavior::Delay` moves the later
// ticks after a late one, never earlier) and stamps a sample when its scan reads the clock, so
// sample j is at t_j = T0 + j I + e_j, with e_j the tick's accumulated delay (never decreasing)
// plus the scan's time. A time known only as `uncertainty` around the true one (a fallback row's
// truncated second, read as the second + 0.5 s: u = 0.5 s) adds up to u at each end.
//
// 1. Spacing: every step of the bracket is one interval within the tolerance. The bracket closes the
//    edges (PR #151 review: with only the samples strictly inside, losing the first or last
//    detached sample left no step to see). A lost sample makes a step of 2 I + (e_{k+2} - e_k); an
//    invented one splits a step of about I in two, one of them at most about I / 2. With exact
//    times (tolerance 0.25 s, below I / 2) an invented sample fails, and a lost one passes only if
//    its earlier neighbour was stamped I - tol later after its tick than the sample two ticks on
//    (a scan 0.75 s slower at 1 s).
// 2. The bracket's count, telescoped: over m steps with nothing lost the span is
//    m I + (e_after - e_before); one lost sample adds I, one invented removes I. The rule
//    |span - m I| < I / 2 + 2u therefore accepts any series whose stamping drift across the window
//    is under half an interval and rejects one lost or invented sample unless the drift is at
//    least half an interval the other way. Together with 1, an undetected loss with exact times
//    needs a drop of I - tol at the lost step and of I / 2 across the window. The former count rule
//    (within 2 of the detached time over the interval) is kept as well.
// 3. Row ids, which decide what the times cannot: the fallback rows' item ids, issued by the SDK
//    from one counter per graph, one per row it appends to any series of that graph
//    (`SeriesTxn::next_row_id`); the fallback table is published in both profiles, in the same
//    transactions as the native samples. From the series' last row certainly at or before the cut
//    (its second + 1 s at or before it) to its first row certainly at or after the reconnect, the
//    ids must rise with time, every row must have one, none may be duplicated, and every id in
//    between must be a row of the graph the replica holds: a row lost in the replica (with its
//    transaction, so with its native sample) leaves a hole, and a row the server did not issue has
//    no id in order. At a 1 s interval, whole-second times read 0, 1 or 2 s apart for one interval,
//    so rules 1 and 2 alone cannot see one lost or invented fallback row (PR #151 review); rule 3
//    does, in either profile.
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
        let bracketed: Bool
        var passed: Bool { bracketed && missing == 0 && ordered && unnumbered == 0 && duplicated == 0 }
    }

    struct Verdict {
        let passed: Bool
        let count: Int
        let expected: Double
        let gaps: Int
        /// Whether the samples bracketing the cut and the reconnect both exist.
        let bracketed: Bool
        /// The bracket's steps, from the sample before the cut to the one after the reconnect.
        let spacing: [Double]
        /// The bracket's span less its steps times the interval.
        let drift: Double
        /// Nil when no fallback rows were given.
        let sequence: Sequence?
    }

    /// One series of `graph` across a cut from `cut` to `reconnect`, both on the box clock, its
    /// times known within `uncertainty`; `rows`, the graph's fallback rows with their ids (the
    /// same dictionary in the numeric fallback).
    static func judge(
        _ graph: [String: [GatePoint]], rows: [String: [GatePoint]]?, series label: String,
        cut: Double, reconnect: Double, interval: Double, tolerance: Double, uncertainty: Double
    ) -> Verdict {
        let points = sorted(graph[label] ?? [])
        let inside = points.filter { $0.at > cut && $0.at < reconnect }
        let before = points.last { $0.at <= cut }, after = points.first { $0.at >= reconnect }
        let bracket = (before.map { [$0] } ?? []) + inside + (after.map { [$0] } ?? [])
        let bracketed = before != nil && after != nil
        let gaps = inside.filter { $0.gap != nil }.count
        let expected = (reconnect - cut) / interval
        let spacing = zip(bracket.dropFirst(), bracket).map { $0.at - $1.at }
        let drift = bracketed ? (after!.at - before!.at) - Double(inside.count + 1) * interval : .infinity
        var passed = bracketed && abs(Double(inside.count) - expected) <= 2 && gaps == 0
            && spacing.allSatisfy { abs($0 - interval) <= tolerance }
            && abs(drift) < interval / 2 + 2 * uncertainty
        var sequence: Sequence?
        if let rows {
            sequence = Self.sequence(rows, series: label, cut: cut, reconnect: reconnect)
            passed = passed && sequence?.passed == true
        }
        return Verdict(passed: passed, count: inside.count, expected: expected, gaps: gaps, bracketed: bracketed,
                       spacing: spacing, drift: drift, sequence: sequence)
    }

    static func sorted(_ points: [GatePoint]) -> [GatePoint] {
        points.sorted { ($0.at, $0.row ?? 0) < ($1.at, $1.row ?? 0) }
    }

    /// Rule 3 on the graph's fallback rows (whole seconds read as the second + 0.5 s). O(n log n)
    /// in the graph's rows, whatever the ids: holes are found between the sorted ids the replica
    /// holds, never by walking the id range.
    static func sequence(_ rows: [String: [GatePoint]], series label: String, cut: Double, reconnect: Double) -> Sequence {
        let points = sorted(rows[label] ?? [])
        let low = points.lastIndex { $0.at + 0.5 <= cut }, high = points.firstIndex { $0.at - 0.5 >= reconnect }
        let span = (low != nil && high != nil && low! < high!) ? points[low!...high!] : ArraySlice(points)
        let numbered = span.compactMap(\.row)
        let all = rows.values.flatMap { $0 }.compactMap(\.row)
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
            unnumbered: span.count - numbered.count, duplicated: all.count - held.count,
            bracketed: low != nil && high != nil && !numbered.isEmpty)
    }

    /// E4(e) as the ledger records it: `E4e` for the host CPU series and `E4e-history` for the
    /// selected process's drill-down history; the criterion passes only when both do.
    static func criterion(
        host: [String: [GatePoint]], hostRows: [String: [GatePoint]]?,
        history: [String: [GatePoint]], historyRows: [String: [GatePoint]]?,
        cut: Double, reconnect: Double, interval: Double, tolerance: Double, uncertainty: Double
    ) -> [(id: String, passed: Bool, detail: String)] {
        func detail(_ series: String, _ verdict: Verdict) -> String {
            var text = String(format: "while detached %.1f s the %@ gained %d samples (about %.1f expected at the interval), %d gaps; ",
                              reconnect - cut, series, verdict.count, verdict.expected, verdict.gaps)
            text += verdict.bracketed
                ? String(format: "bracketed by the samples before the cut and after the reconnect: spacing %.2f..%.2f s, span less steps x interval %.2f s",
                         verdict.spacing.min() ?? 0, verdict.spacing.max() ?? 0, verdict.drift)
                : "NOT bracketed (no sample at or before the cut, or none at or after the reconnect)"
            if let sequence = verdict.sequence {
                text += "; fallback row ids #\(sequence.first)..#\(sequence.last)"
                    + (sequence.bracketed ? "" : " (NOT bracketed)")
                    + ": \(sequence.missing) missing"
                    + (sequence.holes.isEmpty ? "" : " (\(sequence.holes.map { "#\($0.lowerBound)..#\($0.upperBound)" }.joined(separator: ", ")))")
                    + ", \(sequence.ordered ? "rising with time" : "NOT rising with time")"
                    + ", \(sequence.unnumbered) without an id, \(sequence.duplicated) duplicated"
            }
            return text
        }
        let hostVerdict = judge(host, rows: hostRows, series: "CPU busy", cut: cut, reconnect: reconnect,
                                interval: interval, tolerance: tolerance, uncertainty: uncertainty)
        let historyVerdict = judge(history, rows: historyRows, series: "CPU", cut: cut, reconnect: reconnect,
                                   interval: interval, tolerance: tolerance, uncertainty: uncertainty)
        return [
            ("E4e", hostVerdict.passed, detail("host CPU series", hostVerdict)),
            ("E4e-history", historyVerdict.passed, detail("selected process's CPU history", historyVerdict)),
        ]
    }

    /// A graph's points around the cut, kept so E4(e) can be re-judged from the record:
    /// `series|time|value-or-gap|#row` tokens, spaces as underscores.
    static func record(_ graph: [String: [GatePoint]], cut: Double, reconnect: Double, interval: Double) -> String {
        graph.keys.sorted().flatMap { label in
            sorted(graph[label] ?? []).filter { $0.at >= cut - 3 * interval && $0.at <= reconnect + 3 * interval }.map { point in
                let value = point.value.map { String(format: "%.2f", $0) } ?? "gap=" + (point.gap ?? "gap")
                return [label, String(format: "%.3f", point.at), value, point.row.map { "#\($0)" } ?? "-"]
                    .joined(separator: "|").replacingOccurrences(of: " ", with: "_")
            }
        }.joined(separator: " ")
    }
}
