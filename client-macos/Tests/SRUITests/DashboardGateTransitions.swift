//
// DashboardGateTransitions.swift
// SRUITests
//
// PX-073-G02, dashboard.md section 11.3 E2(a): whether a sampled series shows the trend worker's
// busy/idle transitions "at the harness's times ±1 interval". A pure judgement, so it is unit
// tested (DashboardGateTransitionTests) apart from the opt-in cloud run that applies it.
//
// An interval sample at time t_k covers (t_{k-1}, t_k]. For a transition at T (the worker's own
// logged time, on the same clock as the samples), the containing sample is the first with
// t_k >= T; its timestamp is within one interval after T. A series shows the transition there
// when, within the tolerance:
//
//  - the sample before the containing one still shows the old level (nothing moved early);
//  - the containing sample shows the old level moved by the overlap it should: expected
//    old + f * (new - old), with f = (t_k - T) / (t_k - t_{k-1}) the share of its window after T;
//  - the next sample shows the new level fully.
//
// A late series fails (a containing sample that should have moved has not, or the full change
// arrives only after the next sample), whatever the transition's phase within its window, so a
// transition in the last tenth of a window no longer reads as late (verification round 4, F1).
//
// The tolerance is derived, not tuned: 4 robust standard deviations of the measured noise of
// the fully-in-phase samples (1.4826 x their median absolute deviation from their phase's
// median), plus the CPU accounting's own quantization at each window edge (one 10 ms clock tick
// per edge: 2 x 100 x 0.01 / interval percentage points), plus half the 0.1 display step. A sample
// time known only to `uncertainty` seconds (a fallback row's whole second) widens f to the range
// that time allows, narrowed by consecutive samples being at least 0.75 intervals apart (two rows
// can share a second: the first lies early in it, the second late), takes the interval as its
// window's width, and widens the gap threshold by twice the uncertainty. The levels are the
// medians of the fully-old and fully-new samples. The lag to the first sample that left the old
// level by more than the tolerance is reported, as information.
// A transition whose levels differ by no more than twice the tolerance, or in the wrong direction,
// is not shown.
//

import Foundation

enum DashboardGateTransitions {
    struct Outcome: Sendable {
        let seen: Int
        let tried: Int
        let tolerance: Double
        let detail: String
    }

    /// `points`: (box time, value or nil for a gap), in time order. `logged`: ("busy" or "idle",
    /// box time) of each transition. `uncertainty`: how far a sample's time may be from its true
    /// time, in seconds.
    static func judge(
        _ points: [(at: Double, value: Double?)], logged: [(word: String, at: Double)],
        interval: Double, uncertainty: Double
    ) -> Outcome {
        let samples = points.compactMap { point in point.value.map { (at: point.at, value: $0) } }
        guard samples.count > 4 else { return Outcome(seen: 0, tried: 0, tolerance: .nan, detail: "no samples") }
        let times = logged.map(\.at)
        // A gap: neighbours further apart than one and a half intervals plus what their times'
        // uncertainty allows (whole seconds read 0, 1 or 2 s apart for one interval at 1 s).
        let gapAfter = 1.5 * interval + 2 * uncertainty
        // Each sample's true time lies within its time's uncertainty (a fallback row: its whole
        // second). Consecutive samples are truly at least three quarters of an interval apart (one
        // tick each, srtop's ticker never firing early, the scans' times differing by far less), so
        // a row that shares its second with the one before lies late in it and that one early
        // (PR #151 review: keeping both rows of a shared second must not let either read as the
        // other's time). The bounds only narrow; with exact times they are the times themselves.
        var low = samples.map { $0.at - uncertainty }, high = samples.map { $0.at + uncertainty }
        if uncertainty > 0 {
            let step = 0.75 * interval
            for index in samples.indices.dropFirst() where samples[index].at - samples[index - 1].at <= gapAfter {
                low[index] = max(low[index], low[index - 1] + step)
            }
            for index in samples.indices.dropLast().reversed() where samples[index + 1].at - samples[index].at <= gapAfter {
                high[index] = min(high[index], high[index + 1] - step)
            }
        }
        func middle(_ index: Int) -> Double { (low[index] + high[index]) / 2 }
        // The phase a sample's whole window lies in, or nil when its window holds a transition.
        func phase(_ index: Int) -> Int? {
            guard index > 0 else { return nil }
            let start = samples[index - 1].at, end = samples[index].at
            if end - start > gapAfter { return nil }
            let inside = times.filter { $0 > start - uncertainty && $0 <= end + uncertainty }
            guard inside.isEmpty else { return nil }
            return times.filter { $0 <= start }.count
        }
        var byPhase: [Int: [Double]] = [:]
        for index in samples.indices {
            if let p = phase(index) { byPhase[p, default: []].append(samples[index].value) }
        }
        let medians = byPhase.mapValues(median)
        let residuals = byPhase.flatMap { p, values in values.map { abs($0 - medians[p]!) } }
        let sigma = residuals.isEmpty ? 0 : 1.4826 * median(residuals)
        let quantization = 2 * 100 * 0.01 / interval
        let tolerance = 4 * sigma + quantization + 0.05

        var seen = 0, tried = 0
        var notes: [String] = [], lags: [String] = []
        for (position, (word, at)) in logged.enumerated() {
            // The old phase holds the samples before T, the new one those after it.
            let oldPhase = position, newPhase = position + 1
            guard let old = medians[oldPhase], let new = medians[newPhase],
                  (byPhase[oldPhase]?.count ?? 0) >= 2, (byPhase[newPhase]?.count ?? 0) >= 2,
                  let k = samples.indices.first(where: { middle($0) >= at }), k >= 2, k + 1 < samples.count else { continue }
            let swing = new - old
            tried += 1
            // The change itself must be visible: in the logged direction and more than twice the
            // tolerance, so the new level and the old one cannot both fall within it.
            guard (word == "busy") == (swing > 0), abs(swing) > 2 * tolerance else {
                notes.append(String(format: "%@ at %.1f: levels %.1f to %.1f do not show it", word,
                                    at.truncatingRemainder(dividingBy: 1000), old, new))
                continue
            }
            func expected(_ index: Int) -> ClosedRange<Double> {
                // A sample's window: its exact width, or with uncertain times (two whole-second
                // rows can share a second; PR #151 review) the interval, never zero.
                let measured = samples[index].at - samples[index - 1].at
                let width = uncertainty > 0 || measured <= 0 ? interval : measured
                let lo = min(max((low[index] - at) / width, 0), 1)
                let hi = min(max((high[index] - at) / width, 0), 1)
                let a = old + lo * swing, b = old + hi * swing
                return min(a, b)...max(a, b)
            }
            func within(_ index: Int) -> Bool {
                let range = expected(index)
                let value = samples[index].value
                return value >= range.lowerBound - tolerance && value <= range.upperBound + tolerance
            }
            // Bounds that cross (three rows in two seconds) are no sampler's: not shown.
            let consistent = (k - 1...k + 1).allSatisfy { low[$0] <= high[$0] }
            let gaps = samples[k].at - samples[k - 1].at > gapAfter || samples[k + 1].at - samples[k].at > gapAfter
            let ok = consistent && !gaps && within(k - 1) && within(k) && within(k + 1)
            if let first = samples.first(where: { $0.at >= at - uncertainty && abs($0.value - old) > tolerance }) {
                lags.append(String(format: "%.2f", first.at - at))
            }
            if ok { seen += 1 } else {
                let show = { (index: Int) -> String in
                    let range = expected(index)
                    return String(format: "%.1f (expected %.1f-%.1f)", samples[index].value, range.lowerBound, range.upperBound)
                }
                notes.append(String(format: "%@ at %.1f: before %@, containing %@, next %@%@", word,
                                    at.truncatingRemainder(dividingBy: 1000), show(k - 1), show(k), show(k + 1),
                                    gaps ? ", a gap beside it" : ""))
            }
        }
        let detail = String(format: "tolerance %.2f (noise sigma %.2f); lags to the first moved sample [%@]", tolerance, sigma,
                            lags.joined(separator: ", ")) + (notes.isEmpty ? "" : "; missed: " + notes.joined(separator: "; "))
        return Outcome(seen: seen, tried: tried, tolerance: tolerance, detail: detail)
    }

    static func median(_ values: [Double]) -> Double {
        let sorted = values.sorted()
        guard !sorted.isEmpty else { return .nan }
        let middle = sorted.count / 2
        return sorted.count % 2 == 1 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2
    }
}
