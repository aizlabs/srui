//
// DashboardGateTransitionTests.swift
// SRUITests
//
// PX-073-G02 verification round 4: DashboardGateTransitions' E2(a) judgement on synthetic
// interval series. A correct series passes whatever the transitions' phase within a sample's
// window (5%, 50%, 90%, 99%), with and without noise; a series late by 1, 1.5 or 2 intervals
// fails, and so does one that moves early.
//

import Foundation
import Testing

struct DashboardGateTransitionTests {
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
        mutating func gaussian() -> Double {
            let u = max(next(), 1e-12), v = next()
            return (-2 * log(u)).squareRoot() * cos(2 * .pi * v)
        }
    }

    /// A trend worker (10 s busy, 10 s idle, eight transitions) sampled every `interval`, the
    /// first transition at `offset` (a fraction of the window) into a sample's window; each sample
    /// is the busy share of its window, shifted later by `delay` seconds, scaled to `amplitude`
    /// over `base`, plus Gaussian noise of `sigma` and, at `spikes` probability, up to `spike`.
    static func series(
        offset: Double, delay: Double = 0, interval: Double = 1, amplitude: Double = 25, base: Double = 2,
        sigma: Double = 0, spikes: Double = 0, spike: Double = 0, seed: UInt64 = 1
    ) -> (points: [(at: Double, value: Double?)], logged: [(word: String, at: Double)]) {
        var random = Random(state: seed)
        let start = 1000.0 + 5 * interval + offset * interval
        let logged = (0..<8).map { (word: $0 % 2 == 0 ? "busy" : "idle", at: start + Double($0) * 10) }
        func busy(_ a: Double, _ b: Double) -> Double {
            var total = 0.0
            for (index, entry) in logged.enumerated() where entry.word == "busy" {
                let end = index + 1 < logged.count ? logged[index + 1].at : .infinity
                total += max(0, min(b, end) - max(a, entry.at))
            }
            return total / (b - a)
        }
        var points: [(at: Double, value: Double?)] = []
        var t = 1000.0
        while t < start + 90 {
            var value = base + amplitude * busy(t - interval - delay, t - delay) + sigma * random.gaussian()
            if random.next() < spikes { value += spike * random.next() }
            points.append((at: t, value: max(0, value)))
            t += interval
        }
        return (points, logged)
    }

    static let offsets = [0.05, 0.50, 0.90, 0.99]

    @Test("a correct series shows every transition at any phase within its window", arguments: offsets)
    func aTimelySeriesPassesAtEveryOffset(_ offset: Double) {
        for (amplitude, sigma, spikes, spike) in [(25.0, 0.0, 0.0, 0.0), (100.0, 0.0, 0.0, 0.0), (25.0, 0.5, 0.0, 0.0), (25.0, 1.0, 0.05, 3.0)] {
            for seed: UInt64 in 1...20 {
                let (points, logged) = Self.series(offset: offset, amplitude: amplitude, sigma: sigma, spikes: spikes, spike: spike, seed: seed)
                let outcome = DashboardGateTransitions.judge(points, logged: logged, interval: 1, uncertainty: 0)
                #expect(outcome.tried >= 6 && outcome.seen >= 3, "offset \(offset) sigma \(sigma) spikes \(spikes) seed \(seed): \(outcome.seen) of \(outcome.tried); \(outcome.detail)")
                if sigma == 0 {
                    #expect(outcome.seen == outcome.tried, "noise-free, offset \(offset): every transition shown; \(outcome.detail)")
                }
            }
        }
    }

    @Test("a correct series passes at a 2 s interval too", arguments: offsets)
    func aTimelySeriesPassesAtTwoSeconds(_ offset: Double) {
        let (points, logged) = Self.series(offset: offset, interval: 2, sigma: 0.5)
        let outcome = DashboardGateTransitions.judge(points, logged: logged, interval: 2, uncertainty: 0)
        #expect(outcome.seen >= 3, "\(outcome.seen) of \(outcome.tried); \(outcome.detail)")
    }

    @Test("a series late by 1, 1.5 or 2 intervals fails at every offset", arguments: [1.0, 1.5, 2.0])
    func aLateSeriesFails(_ delay: Double) {
        for offset in Self.offsets {
            for (amplitude, sigma) in [(25.0, 0.0), (100.0, 0.0), (25.0, 0.5), (25.0, 1.0)] {
                for seed: UInt64 in 1...20 {
                    let (points, logged) = Self.series(offset: offset, delay: delay, amplitude: amplitude, sigma: sigma, seed: seed)
                    let outcome = DashboardGateTransitions.judge(points, logged: logged, interval: 1, uncertainty: 0)
                    #expect(outcome.seen < 3, "delay \(delay) offset \(offset) sigma \(sigma) seed \(seed): \(outcome.seen) of \(outcome.tried) passed; \(outcome.detail)")
                }
            }
        }
    }

    @Test("a series half an interval late or early fails", arguments: [0.5, -0.5])
    func aShiftedSeriesFails(_ delay: Double) {
        for offset in Self.offsets {
            let (points, logged) = Self.series(offset: offset, delay: delay)
            let outcome = DashboardGateTransitions.judge(points, logged: logged, interval: 1, uncertainty: 0)
            #expect(outcome.seen < 3, "shift \(delay) offset \(offset): \(outcome.seen) of \(outcome.tried); \(outcome.detail)")
        }
    }

    @Test("a series that never changes, or has too few samples, shows nothing")
    func aFlatSeriesShowsNothing() {
        let (points, logged) = Self.series(offset: 0.5, amplitude: 0, sigma: 0.5)
        #expect(DashboardGateTransitions.judge(points, logged: logged, interval: 1, uncertainty: 0).seen == 0)
        #expect(DashboardGateTransitions.judge(Array(points.prefix(3)), logged: logged, interval: 1, uncertainty: 0).seen == 0)
    }

    /// The numeric fallback with sampling jitter: sample k stamped at 1000 + `phase` + k s plus up to
    /// `jitter` s, its value the busy share of its own true window, shown to the second (two rows can
    /// share one, the next then 2 s on) and read as the second + 0.5 s, in the accumulator's order.
    static func jittered(offset: Double, phase: Double, jitter: Double, seed: UInt64, delay: Double = 0) -> (points: [(at: Double, value: Double?)], logged: [(word: String, at: Double)], ties: Int) {
        let logged = Self.series(offset: offset).logged
        var random = Random(state: seed)
        func busy(_ a: Double, _ b: Double) -> Double {
            var total = 0.0
            for (index, entry) in logged.enumerated() where entry.word == "busy" {
                let end = index + 1 < logged.count ? logged[index + 1].at : .infinity
                total += max(0, min(b, end) - max(a, entry.at))
            }
            return total / (b - a)
        }
        var stamped: [Double] = []
        for k in 0..<100 { stamped.append(1000 + phase + Double(k) + jitter * random.next()) }
        var rows: [GatePoint] = []
        for k in 1..<stamped.count {
            let value = ((2 + 25 * busy(stamped[k - 1] - delay, stamped[k] - delay)) * 10).rounded() / 10
            rows.append(GatePoint(at: stamped[k].rounded(.down) + 0.5, value: value, gap: nil, text: "", row: UInt64(k)))
        }
        let accumulator = GateAccumulator()
        accumulator.add(["CPU busy": rows.shuffled()])
        let ordered = accumulator.points("CPU busy")
        let ties = zip(ordered.dropFirst(), ordered).filter { $0.at == $1.at }.count
        return (ordered.map { (at: $0.at, value: $0.value) }, logged, ties)
    }

    @Test("whole-second times with jitter across the truncation: rows sharing a second are all judged", arguments: offsets)
    func fallbackRowsSharingASecond(_ offset: Double) {
        for (phase, jitter) in [(0.97, 0.06), (0.95, 0.10)] {
          for seed: UInt64 in 1...10 {
            let (points, logged, ties) = Self.jittered(offset: offset, phase: phase, jitter: jitter, seed: seed)
            #expect(points.count == 99, "no row lost to a shared second")
            #expect(ties > 0, "the case occurs")
            let outcome = DashboardGateTransitions.judge(points, logged: logged, interval: 1, uncertainty: 0.5)
            #expect(outcome.seen >= 3 && outcome.tolerance.isFinite, "offset \(offset) phase \(phase) seed \(seed): \(outcome.seen) of \(outcome.tried); \(outcome.detail)")
            // A shared second is no free pass: neither row of it may read as the other's time.
            for delay in [1.0, 1.5, 2.0] {
                let late = Self.jittered(offset: offset, phase: phase, jitter: jitter, seed: seed, delay: delay)
                let lateOutcome = DashboardGateTransitions.judge(late.points, logged: late.logged, interval: 1, uncertainty: 0.5)
                #expect(lateOutcome.seen < 3, "late by \(delay) s, offset \(offset) phase \(phase) seed \(seed): \(lateOutcome.seen) of \(lateOutcome.tried)")
            }
          }
        }
    }

    @Test("whole-second times (the numeric fallback) are judged within the time they allow", arguments: offsets)
    func fallbackTimesAreJudgedWithTheirUncertainty(_ offset: Double) {
        let (exact, logged) = Self.series(offset: offset, sigma: 0.3)
        // A fallback row gives the second; the harness reads it as the second + 0.5 s.
        let rounded = exact.map { (at: $0.at.rounded(.down) + 0.5, value: $0.value.map { ($0 * 10).rounded() / 10 }) }
        let timely = DashboardGateTransitions.judge(rounded, logged: logged, interval: 1, uncertainty: 0.5)
        #expect(timely.seen >= 3, "\(timely.seen) of \(timely.tried); \(timely.detail)")
        for delay in [1.0, 1.5, 2.0] {
            let (late, _) = Self.series(offset: offset, delay: delay, sigma: 0.3)
            let lateRounded = late.map { (at: $0.at.rounded(.down) + 0.5, value: $0.value.map { ($0 * 10).rounded() / 10 }) }
            let outcome = DashboardGateTransitions.judge(lateRounded, logged: logged, interval: 1, uncertainty: 0.5)
            #expect(outcome.seen < 3, "late by \(delay) s: \(outcome.seen) of \(outcome.tried); \(outcome.detail)")
        }
    }
}
