//
// DashboardGatePredicates.swift
// SRUITests
//
// PX-073-G02, dashboard.md section 11.3: the live gate's judgements that read collections, as pure
// functions so they are unit tested (DashboardGatePredicatesTests) apart from the opt-in cloud run.
// PR #151 review: none passes on an empty input, none accepts "any" where the criterion says
// "every", and each requires the thing it judges to be present.
//

import Foundation

/// Points kept across polls (a fallback table holds only the last 60 rows of each series). A
/// fallback row is one sample whatever its time: two rows can share a whole second when sampling
/// jitter crosses the truncation, so a point with a row id is kept by that id (PR #151 review: keyed
/// by time, one of the two was overwritten). A native sample has its exact millisecond time, which
/// is its identity. Points are ordered by time, then by row id (the order the server issued them).
final class GateAccumulator {
    enum Key: Hashable {
        case row(UInt64)
        case time(Double)
    }

    private(set) var series: [String: [Key: GatePoint]] = [:]

    static func key(_ point: GatePoint) -> Key {
        point.row.map(Key.row) ?? .time(point.at)
    }

    static func ordered(_ points: [GatePoint]) -> [GatePoint] {
        points.sorted { ($0.at, $0.row ?? 0) < ($1.at, $1.row ?? 0) }
    }

    func add(_ read: [String: [GatePoint]]) {
        for (label, points) in read {
            for point in points { series[label, default: [:]][Self.key(point)] = point }
        }
    }

    func points(_ label: String) -> [GatePoint] {
        Self.ordered(Array((series[label] ?? [:]).values))
    }
}

/// A bounded wait on a box workload's log (PR #151 review): it ends at the workload's `end`, at an
/// `error` the helper logs when the workload fails, or at a deadline derived from the workload, so
/// a transfer that dies after `start` produces failure evidence promptly instead of polling until
/// the test's own time limit.
enum GatePoll {
    enum Step: Equatable {
        case pending
        case done(Double)
        case failed(String)
    }

    enum Outcome: Equatable {
        case done(Double)
        case failed(String)
        case expired
    }

    /// The lines of one helper invocation: those tagged `run=TOKEN` (the helper tags each line of
    /// an invocation started with `--run TOKEN`), or every line when no token is given. A log name
    /// is shared by every invocation on its box (the peer box is never reset between runs), so a
    /// reader that took all lines would see an earlier invocation's `start`, `end` or `error`
    /// (PR #151 review).
    static func scoped(_ log: [(word: String, at: Double, rest: [String])], run: String?) -> [(word: String, at: Double, rest: [String])] {
        guard let run else { return log }
        return log.filter { $0.rest.contains("run=\(run)") }
    }

    /// A helper log's state: its first `error` line (words after it) or its `end` time.
    static func step(_ log: [(word: String, at: Double, rest: [String])]) -> Step {
        if let error = log.first(where: { $0.word == "error" }) {
            return .failed(error.rest.joined(separator: " "))
        }
        if let end = log.first(where: { $0.word == "end" }) { return .done(end.at) }
        return .pending
    }

    /// Polls until done or failed, or until `deadline` on `now`'s clock, sleeping `every`
    /// seconds between polls; one last poll is made at the deadline.
    static func until(
        isolation: isolated (any Actor)? = #isolation,
        deadline: Double, every: Double, now: () -> Double, sleep: (Double) async throws -> Void,
        poll: () async -> Step
    ) async throws -> Outcome {
        while true {
            switch await poll() {
            case .done(let at): return .done(at)
            case .failed(let reason): return .failed(reason)
            case .pending: break
            }
            let left = deadline - now()
            if left <= 0 { return .expired }
            try await sleep(min(every, left))
        }
    }
}

/// E4(c) "every panel showing a sample newer than the reconnect": the four host panels a compact
/// presentation leaves without series (dashboard.md section 4: "A compact panel's graph exists with
/// no series"), so the panels to wait for are the ones that showed series before the cut, each with
/// every series it showed then.
enum DashboardGateCurrency {
    /// Panel name -> the labels of the series it showed.
    typealias Panels = [String: Set<String>]

    /// The panels that showed at least one series with at least one sample, and those series.
    static func expanded(_ graphs: [String: [String: [GatePoint]]]) -> Panels {
        var panels: Panels = [:]
        for (panel, series) in graphs {
            let shown = Set(series.filter { !$0.value.isEmpty }.keys)
            if !shown.isEmpty { panels[panel] = shown }
        }
        return panels
    }

    struct Verdict {
        let current: Bool
        /// `panel` or `panel/series` entries: gone, or without a sample newer than the reconnect.
        let missing: [String]
        let behind: [String]
    }

    /// The states a read states successfully and srtop records once, while they last, rather than
    /// once per read (dashboard.md A10: `none configured` and `not provided` are current, never
    /// stale; `dashboard.rs` `Tracked::wrote` appends an ongoing gap only once). On the EC2 boxes
    /// Swap used is `unconfigured` (no swap), so it never gains an item after a reconnect
    /// (PX-073-G06, found on the first live run of this rule).
    static func isDefinitiveOngoing(_ point: GatePoint?) -> Bool {
        guard let gap = point?.gap, point?.value == nil else { return false }
        return gap.hasPrefix("unconfigured") || gap.hasPrefix("not provided")
    }

    /// One series is current after `after` when it has an item newer than `after`, or when its
    /// newest item is a definitive state that continues and another series of the same panel, from
    /// the same read, has a sample newer than `after` (srtop reads every series of a panel at once).
    static func seriesCurrent(panel: [String: [GatePoint]], label: String, after: Double) -> Bool {
        guard let points = panel[label], !points.isEmpty else { return false }
        if points.contains(where: { $0.at > after }) { return true }
        let newest = points.max { ($0.at, $0.row ?? 0) < ($1.at, $1.row ?? 0) }
        return isDefinitiveOngoing(newest)
            && panel.contains { $0.key != label && $0.value.contains { $0.at > after && $0.value != nil } }
    }

    /// Current only when every expected panel and every one of its series is still shown and has a
    /// sample after `after` (box clock), or holds a definitive state that continues beside a series
    /// of its panel that does (`seriesCurrent`); an empty expectation (nothing captured before the
    /// cut) is never current.
    static func judge(expected: Panels, observed: [String: [String: [GatePoint]]], after: Double) -> Verdict {
        var missing: [String] = [], behind: [String] = []
        for panel in expected.keys.sorted() {
            guard let shown = observed[panel], !shown.isEmpty else {
                missing.append(panel)
                continue
            }
            for label in expected[panel]!.sorted() {
                guard let points = shown[label], !points.isEmpty else {
                    missing.append("\(panel)/\(label)")
                    continue
                }
                if !seriesCurrent(panel: shown, label: label, after: after) { behind.append("\(panel)/\(label)") }
            }
        }
        return Verdict(current: !expected.isEmpty && missing.isEmpty && behind.isEmpty, missing: missing, behind: behind)
    }

    /// Polls of one reconnect: the time each expected series began to show, without interruption,
    /// a sample newer than the reconnect (a series that goes missing starts again); complete at the
    /// later of those times, once every one is current at once.
    final class Tracker {
        let expected: Panels
        let after: Double
        private(set) var firstCurrent: [String: Double] = [:]
        private(set) var completedAt: Double?
        private(set) var last: Verdict?

        init(expected: Panels, after: Double) {
            self.expected = expected
            self.after = after
        }

        /// One poll at `time` (any clock the caller measures completion on); true once complete.
        @discardableResult
        func observe(_ observed: [String: [String: [GatePoint]]], at time: Double) -> Bool {
            if completedAt != nil { return true }
            for (panel, labels) in expected {
                for label in labels {
                    let key = "\(panel)/\(label)"
                    if DashboardGateCurrency.seriesCurrent(panel: observed[panel] ?? [:], label: label, after: after) {
                        if firstCurrent[key] == nil { firstCurrent[key] = time }
                    } else {
                        firstCurrent[key] = nil
                    }
                }
            }
            let verdict = DashboardGateCurrency.judge(expected: expected, observed: observed, after: after)
            last = verdict
            if verdict.current { completedAt = firstCurrent.values.max() }
            return completedAt != nil
        }

        var detail: String {
            let panels = expected.keys.sorted().map { "\($0) [\(expected[$0]!.sorted().joined(separator: ", "))]" }
            return "panels expanded before the cut: \(panels.isEmpty ? "NONE captured" : panels.joined(separator: "; "))"
                + (completedAt != nil ? "" : "; never all current: missing \(last?.missing ?? []), no newer sample \(last?.behind ?? [])")
        }
    }
}

enum DashboardGatePredicates {
    /// E1(d): every local feedback time within the budget, and at least one measured.
    static func localFeedback(_ milliseconds: [Double], budget: Double) -> Bool {
        !milliseconds.isEmpty && milliseconds.allSatisfy { $0 <= budget }
    }

    /// E2(b), metrics profile: each fallback row claims a distinct published sample of its second
    /// with the same text (two rows of one second cannot both match one sample); `published` gives a
    /// second's sample texts. Returns the rows compared, those whose second published nothing, and
    /// the indices of those that found no unclaimed sample with their text.
    static func matchByClock(_ rows: [(clock: String, text: String)], published: (String) -> [String])
        -> (compared: Int, unmatched: Int, mismatched: [Int]) {
        var remaining: [String: [String]] = [:]
        var compared = 0, unmatched = 0
        var mismatched: [Int] = []
        for (index, row) in rows.enumerated() {
            if remaining[row.clock] == nil { remaining[row.clock] = published(row.clock) }
            guard !(published(row.clock).isEmpty) else {
                unmatched += 1
                continue
            }
            compared += 1
            if let claimed = remaining[row.clock]!.firstIndex(of: row.text) {
                remaining[row.clock]!.remove(at: claimed)
            } else {
                mismatched.append(index)
            }
        }
        return (compared, unmatched, mismatched)
    }

    /// E2(b), metrics profile: every fallback row matched a published sample of its second, and
    /// at least one was compared.
    static func fallbackMatchesPublished(compared: Int, unmatched: Int, exact: Bool) -> Bool {
        exact && compared > 0 && unmatched == 0
    }

    /// A gap row's duration in whole seconds (`paused 3s`); nil for any other form.
    static func gapSeconds(_ text: String) -> Double? {
        guard let last = text.split(separator: " ").last, last.hasSuffix("s") else { return nil }
        return Double(last.dropLast())
    }

    /// E2(c): the pause is shown as labelled gap rows, every one with a duration within an interval
    /// and 1 s of the pause; with the metrics profile the native series holds a paused gap too; no
    /// zero and no value inside the pause.
    static func pauseShown(fallbackGaps: [String], nativeGaps: Int?, pause: Double, interval: Double, zeros: Int, interpolated: Int) -> Bool {
        let durations = fallbackGaps.compactMap(gapSeconds)
        return !fallbackGaps.isEmpty && durations.count == fallbackGaps.count
            && durations.allSatisfy { abs($0 - pause) <= interval + 1 }
            && (nativeGaps.map { $0 > 0 } ?? true) && zeros == 0 && interpolated == 0
    }

    /// E2(e): every series within its cap, and the CPU panel's among them.
    static func retainedWithinCaps(_ counts: [(graph: UInt64, count: Int, cap: Int)], required graph: UInt64) -> Bool {
        counts.contains { $0.graph == graph && $0.count > 0 } && counts.allSatisfy { $0.count <= $0.cap }
    }

    /// E3(c): a series whose first item is 0 B/s is a false zero when the harness's reads moved at
    /// least 1 KiB/s then, and unsettled when no read covers its interval (never a pass).
    /// `ambiguous`: the item's time is known only to the second (a fallback row), and some
    /// placements of its interval within that second moved at least 1 KiB/s while others did not
    /// (PX-073-G06, `full-fallback-0-r2`); neither a pass nor a proven false zero.
    enum FirstZero: Equatable { case settled, falseZero(Double), unsettled, ambiguous(low: Double, high: Double) }

    static func firstZero(moved: Double?) -> FirstZero {
        guard let moved else { return .unsettled }
        return moved >= 1024 ? .falseZero(moved) : .settled
    }

    /// srtop stamps a series item when it publishes the sample (`refresh.rs`
    /// `publish_dashboard_sample`: the clock after the scan and its commits), so its counters were
    /// read up to this long before the item's time (PX-073-G06: `full-metrics-0-long`'s first
    /// `write nvme0n1` item sat 0.0-0.1 s after 48 KiB the harness saw written, which the
    /// interpolated reference called a false zero). The same 0.25 s E4(e) allows for a scan's time.
    static let readBeforeStamp = 0.25

    /// Bytes the harness's reads (`count` cumulative, at box time `at`, in time order) certainly and
    /// possibly moved in the interval an item at `time` (known within `uncertainty`) states:
    /// certainly, the read steps wholly inside `[time - interval + slack, time - slack]`; possibly,
    /// those overlapping `[time - interval - slack, time + slack]`, with slack the item time's
    /// uncertainty plus `readBeforeStamp`. Nil when the reads do not cover the wider span or a count
    /// is missing there (never read as no bytes moved).
    static func movedBounds(_ reads: [(at: Double, count: Double?)], time: Double, interval: Double,
                            uncertainty: Double) -> (certain: Double, possible: Double)? {
        let slack = uncertainty + readBeforeStamp
        let low = time - interval - slack, high = time + slack
        let certainLow = time - interval + slack, certainHigh = time - slack
        guard let first = reads.first, let last = reads.last, first.at <= low, last.at >= high else { return nil }
        var certain = 0.0, possible = 0.0
        for (a, b) in zip(reads, reads.dropFirst()) where b.at > low && a.at < high {
            guard let from = a.count, let to = b.count, to >= from else { return nil }
            possible += to - from
            if a.at >= certainLow && b.at <= certainHigh { certain += to - from }
        }
        return (certain, possible)
    }

    /// A first 0 B/s item judged on those bounds: a false zero only if at least 1 KiB/s certainly
    /// moved in its interval, settled only if not even 1 KiB/s possibly did, otherwise ambiguous
    /// (the reads cannot place the bytes on either side of srtop's read); unsettled without reads.
    static func firstZero(bounds: (certain: Double, possible: Double)?, interval: Double) -> FirstZero {
        guard let bounds else { return .unsettled }
        let low = bounds.certain / interval, high = bounds.possible / interval
        if low >= 1024 { return .falseZero(low) }
        return high < 1024 ? .settled : .ambiguous(low: low, high: high)
    }

    /// E3(c) observed live (PX-073-G06): the item right after a series' last `paused` gap, the first
    /// sample of the new baseline srtop starts after a Resume (`dashboard.rs` `record`, `rebaseline`);
    /// nil while the series has no paused gap or nothing after it yet.
    static func firstAfterPause(_ points: [GatePoint]) -> GatePoint? {
        guard let paused = points.lastIndex(where: { $0.gap?.hasPrefix("paused") == true }),
              paused + 1 < points.count else { return nil }
        return points[paused + 1]
    }

    /// E3(c) observed live: every rate series read begins its new baseline with a `warming up` gap
    /// (in a fallback row with its duration once the next sample exists), never a value or a zero.
    /// No series read is not a pass.
    static func warmingUpAfterPause(_ firsts: [String: GatePoint?]) -> Bool {
        !firsts.isEmpty && firsts.values.allSatisfy { $0?.gap?.hasPrefix("warming up") == true && $0?.value == nil }
    }

    /// E3(d): no panel summary or section line names a process, and there are lines to read.
    static func namesNoProcess(summaries: [String], lines: [String], words: [String]) -> Bool {
        !summaries.isEmpty && summaries.allSatisfy { !$0.isEmpty } && !lines.isEmpty
            && !(summaries + lines).contains { line in words.contains { line.contains($0) } }
    }

    /// E3(e): each structural change made exactly one structural transaction, and the dashboard's
    /// own traffic was measured and is within the bound.
    static func structureAndTraffic(changes: [Int], dashboardRate: Double, bound: Double) -> Bool {
        !changes.isEmpty && changes.allSatisfy { $0 == 1 } && dashboardRate > 0 && dashboardRate <= bound
    }

    /// E4(b)'s values: the panels' summaries were read before the cut and none changed while stale
    /// (nothing is applied while detached, so no value can become zero).
    static func valuesKept(before: [String], stale: [String]) -> Bool {
        !before.isEmpty && before.allSatisfy { !$0.isEmpty } && before == stale
    }

    /// Isolation: B's worker never listed in A, while A was connected and applying B-independent
    /// commits, so its listing could have shown a leak.
    static func isolatedListing(seenInA: Bool, aConnected: Bool, revisionBefore: UInt64, revisionAfter: UInt64) -> Bool {
        !seenInA && aConnected && revisionAfter > revisionBefore
    }
}
