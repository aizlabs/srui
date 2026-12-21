//
// DashboardGatePredicatesTests.swift
// SRUITests
//
// PX-073-G02, PR #151 review: the live gate's collection judgements (DashboardGatePredicates and
// DashboardGateCurrency) never pass on an empty input, never accept "any" for "every", and require
// what they judge to be present.
//

import Foundation
import Testing

extension GatePoint {
    /// The same point with a value: no longer a gap.
    func withValue(_ value: Double) -> GatePoint { GatePoint(at: at, value: value, gap: nil, text: text, row: row) }
}

struct DashboardGatePredicatesTests {
    static let reconnect = 1000.0

    static func samples(_ times: [Double]) -> [GatePoint] {
        times.map { GatePoint(at: $0, value: 1, gap: nil, text: "1") }
    }

    /// CPU and Memory expanded (one and two series), Disk and Network compact.
    static let before: [String: [String: [GatePoint]]] = [
        "CPU": ["CPU busy": samples([998, 999])],
        "Memory": ["Memory used": samples([998, 999]), "Swap used": samples([998, 999])],
        "Disk": [:], "Network": [:],
    ]

    static var expected: DashboardGateCurrency.Panels { DashboardGateCurrency.expanded(before) }

    static func current(cpu: [Double] = [999, 1001], memory: [Double]? = [999, 1001], swap: [Double]? = [999, 1001]) -> [String: [String: [GatePoint]]] {
        var memoryPanel: [String: [GatePoint]] = [:]
        if let memory { memoryPanel["Memory used"] = samples(memory) }
        if let swap { memoryPanel["Swap used"] = samples(swap) }
        return ["CPU": ["CPU busy": samples(cpu)], "Memory": memoryPanel, "Disk": [:], "Network": [:]]
    }

    // MARK: E4(c) currency

    @Test("the panels expanded before the cut are the ones with series, each with all of them")
    func expandedPanels() {
        #expect(Self.expected == ["CPU": ["CPU busy"], "Memory": ["Memory used", "Swap used"]])
    }

    @Test("every expanded panel and every series with a newer sample is current")
    func allCurrentPasses() {
        #expect(DashboardGateCurrency.judge(expected: Self.expected, observed: Self.current(), after: Self.reconnect).current)
    }

    @Test("an empty observation, or nothing captured before the cut, is never current")
    func emptyIsNotCurrent() {
        #expect(!DashboardGateCurrency.judge(expected: Self.expected, observed: [:], after: Self.reconnect).current)
        #expect(!DashboardGateCurrency.judge(expected: Self.expected, observed: ["CPU": [:], "Memory": [:]], after: Self.reconnect).current)
        #expect(!DashboardGateCurrency.judge(expected: [:], observed: Self.current(), after: Self.reconnect).current)
        #expect(DashboardGateCurrency.expanded(["CPU": [:], "Memory": ["Memory used": []]]).isEmpty)
    }

    @Test("one of a panel's two series current is not enough")
    func oneOfTwoSeriesFails() {
        let verdict = DashboardGateCurrency.judge(expected: Self.expected, observed: Self.current(swap: [999]), after: Self.reconnect)
        #expect(!verdict.current)
        #expect(verdict.behind == ["Memory/Swap used"])
    }

    @Test("a panel or a series gone after the reconnect is not current")
    func missingPanelOrSeriesFails() {
        var noMemory = Self.current()
        noMemory["Memory"] = [:]
        let panel = DashboardGateCurrency.judge(expected: Self.expected, observed: noMemory, after: Self.reconnect)
        #expect(!panel.current && panel.missing == ["Memory"])
        noMemory.removeValue(forKey: "Memory")
        #expect(!DashboardGateCurrency.judge(expected: Self.expected, observed: noMemory, after: Self.reconnect).current)
        let series = DashboardGateCurrency.judge(expected: Self.expected, observed: Self.current(swap: nil), after: Self.reconnect)
        #expect(!series.current && series.missing == ["Memory/Swap used"])
    }

    @Test("a definitive state that continues (no swap: unconfigured) is current beside a newer sample of its panel")
    func definitiveOngoingStateIsCurrent() {
        func gap(_ at: Double, _ word: String) -> GatePoint { GatePoint(at: at, value: nil, gap: word, text: word) }
        func memory(_ swap: [GatePoint], used: [Double] = [999, 1001]) -> [String: [String: [GatePoint]]] {
            var observed = Self.current(memory: used, swap: nil)
            observed["Memory"]?["Swap used"] = swap
            return observed
        }
        // The EC2 boxes: Swap used holds one `unconfigured` gap from before the cut (and a pause).
        let noSwap = [gap(900, "unconfigured"), gap(950, "paused"), gap(951, "unconfigured")]
        #expect(DashboardGateCurrency.judge(expected: Self.expected, observed: memory(noSwap), after: Self.reconnect).current)
        #expect(DashboardGateCurrency.judge(expected: Self.expected, observed: memory([gap(900, "not provided")]), after: Self.reconnect).current)
        // Not while its panel's other series is behind, nor when it is the panel's only series.
        let behind = DashboardGateCurrency.judge(expected: Self.expected, observed: memory(noSwap, used: [999]), after: Self.reconnect)
        #expect(!behind.current && behind.behind.sorted() == ["Memory/Memory used", "Memory/Swap used"])
        var alone = memory(noSwap)
        alone["Memory"]?.removeValue(forKey: "Memory used")
        #expect(!DashboardGateCurrency.judge(expected: ["Memory": ["Swap used"]], observed: alone, after: Self.reconnect).current)
        // A failed or paused state, or a definitive state that has since ended, is not current.
        for newest in [gap(990, "stale"), gap(990, "paused"), gap(990, "unavailable"), gap(990, "unconfigured 5s").withValue(0)] {
            let verdict = DashboardGateCurrency.judge(expected: Self.expected, observed: memory([gap(900, "unconfigured"), newest]), after: Self.reconnect)
            #expect(!verdict.current && verdict.behind == ["Memory/Swap used"], "\(newest)")
        }
        #expect(!DashboardGateCurrency.judge(expected: Self.expected, observed: memory([gap(900, "unconfigured"), GatePoint(at: 990, value: 0, gap: nil, text: "0 B")]), after: Self.reconnect).current)
        // The tracker completes when the panel's sample arrives.
        let tracker = DashboardGateCurrency.Tracker(expected: Self.expected, after: Self.reconnect)
        #expect(!tracker.observe(memory(noSwap, used: [999]), at: 1.0))
        #expect(tracker.observe(memory(noSwap, used: [999, 1002]), at: 2.0))
        #expect(tracker.completedAt == 2.0 && tracker.firstCurrent["Memory/Swap used"] == 2.0)
    }

    @Test("a sample at the reconnect itself is not newer than it")
    func atTheReconnectIsNotNewer() {
        #expect(!DashboardGateCurrency.judge(expected: Self.expected, observed: Self.current(cpu: [999, 1000]), after: Self.reconnect).current)
    }

    @Test("completion is the later of the series' first current times, once all are current")
    func completionIsTheLaterTime() {
        let tracker = DashboardGateCurrency.Tracker(expected: Self.expected, after: Self.reconnect)
        #expect(!tracker.observe(Self.current(cpu: [999], memory: [999], swap: [999]), at: 1.0))
        #expect(!tracker.observe(Self.current(cpu: [999, 1001], memory: [999], swap: [999]), at: 2.0))
        #expect(!tracker.observe(Self.current(cpu: [999, 1001], memory: [999, 1002], swap: [999]), at: 3.0))
        #expect(tracker.completedAt == nil)
        #expect(tracker.observe(Self.current(cpu: [999, 1001], memory: [999, 1002], swap: [999, 1003]), at: 4.5))
        #expect(tracker.completedAt == 4.5)
        #expect(tracker.firstCurrent == ["CPU/CPU busy": 2.0, "Memory/Memory used": 3.0, "Memory/Swap used": 4.5])
        // A series current early does not end the wait while another panel lags.
        let lagging = DashboardGateCurrency.Tracker(expected: Self.expected, after: Self.reconnect)
        #expect(!lagging.observe(Self.current(cpu: [1001], memory: [1001], swap: [999]), at: 1.0))
        #expect(!lagging.observe(Self.current(cpu: [1001], memory: nil, swap: [1003]), at: 2.0))
        #expect(lagging.observe(Self.current(cpu: [1001], memory: [1001], swap: [1003]), at: 3.0))
        // Memory used went missing at 2.0, so its current time starts again at 3.0.
        #expect(lagging.completedAt == 3.0 && lagging.firstCurrent["Memory/Memory used"] == 3.0)
        #expect(lagging.detail.hasPrefix("panels expanded before the cut: CPU [CPU busy]; Memory [Memory used, Swap used]"))
    }

    @Test("a tracker with nothing captured never completes, and says so")
    func emptyTrackerNeverCompletes() {
        let tracker = DashboardGateCurrency.Tracker(expected: [:], after: Self.reconnect)
        #expect(!tracker.observe(Self.current(), at: 1))
        #expect(tracker.completedAt == nil)
        #expect(tracker.detail.contains("NONE captured"))
    }

    // MARK: Bounded waits on box workloads

    @Test("a helper log's state: end is done, error is failed (whatever else it holds), else pending")
    func logStep() {
        #expect(GatePoll.step([]) == .pending)
        #expect(GatePoll.step([("start", 1, []), ("listening", 2, ["port=47300"])]) == .pending)
        #expect(GatePoll.step([("start", 1, []), ("end", 9, ["bytes=268435456"])]) == .done(9))
        #expect(GatePoll.step([("start", 1, []), ("error", 5, ["reason=TimeoutError"])]) == .failed("reason=TimeoutError"))
        #expect(GatePoll.step([("error", 5, ["reason=OSError"]), ("end", 9, [])]) == .failed("reason=OSError"))
    }

    /// The peer's `net-send` log after an earlier run's sender failed and this run's started.
    static let sharedLog: [(word: String, at: Double, rest: [String])] = [
        ("start", 100, ["run=aaaa"]), ("error", 105, ["reason=BrokenPipeError", "run=aaaa"]),
        ("start", 900, ["run=bbbb"]),
    ]

    @Test("a log read for one invocation holds only that invocation's lines")
    func scopedToTheInvocation() {
        #expect(GatePoll.scoped(Self.sharedLog, run: "bbbb").map(\.at) == [900])
        #expect(GatePoll.scoped(Self.sharedLog, run: "aaaa").map(\.at) == [100, 105])
        #expect(GatePoll.scoped(Self.sharedLog, run: "bbb").isEmpty, "a token's prefix is another token")
        #expect(GatePoll.scoped(Self.sharedLog, run: nil).count == 3)
    }

    @Test("an earlier invocation's error does not fail this one; this one's does")
    func earlierErrorIsIgnored() {
        #expect(GatePoll.step(GatePoll.scoped(Self.sharedLog, run: "bbbb")) == .pending)
        let ended = Self.sharedLog + [("end", 930, ["bytes=1", "run=bbbb"])]
        #expect(GatePoll.step(GatePoll.scoped(ended, run: "bbbb")) == .done(930))
        let failed = Self.sharedLog + [("error", 910, ["reason=TimeoutError", "run=bbbb"])]
        #expect(GatePoll.step(GatePoll.scoped(failed, run: "bbbb")) == .failed("reason=TimeoutError run=bbbb"))
        // Unscoped, the earlier failure would have ended this run's wait.
        #expect(GatePoll.step(Self.sharedLog) == .failed("reason=BrokenPipeError run=aaaa"))
    }

    /// A clock that advances only by the waits' sleeps; a runaway wait is cut off after 1,000 polls.
    static func run(deadline: Double, every: Double = 1, steps: (Int) -> GatePoll.Step) async throws -> (outcome: GatePoll.Outcome, polls: Int, clock: Double) {
        var clock = 0.0, polls = 0
        let outcome = try await GatePoll.until(deadline: deadline, every: every, now: { clock }, sleep: { clock += $0 }) {
            polls += 1
            return polls > 1000 ? .failed("runaway") : steps(polls)
        }
        return (outcome, polls, clock)
    }

    @Test("a workload that ends is done at its end time")
    func pollDone() async throws {
        let result = try await Self.run(deadline: 54) { $0 == 3 ? .done(1234.5) : .pending }
        #expect(result.outcome == .done(1234.5) && result.polls == 3 && result.clock == 2)
    }

    @Test("a workload that logs error ends the wait at once")
    func pollFailedEarly() async throws {
        let result = try await Self.run(deadline: 54) { $0 == 2 ? .failed("reason=TimeoutError") : .pending }
        #expect(result.outcome == .failed("reason=TimeoutError") && result.polls == 2 && result.clock == 1)
    }

    @Test("a workload that neither ends nor fails expires at the deadline, polled once more there")
    func pollExpires() async throws {
        let result = try await Self.run(deadline: 54) { _ in .pending }
        #expect(result.outcome == .expired)
        #expect(result.polls == 55 && result.clock == 54)
        let fractional = try await Self.run(deadline: 2.5) { _ in .pending }
        #expect(fractional.outcome == .expired && fractional.clock == 2.5 && fractional.polls == 4)
    }

    // MARK: The accumulator and matching by second

    @Test("two fallback rows of one second with different ids are both kept, in id order")
    func rowsSharingASecondAreKept() {
        let accumulator = GateAccumulator()
        let a = GatePoint(at: 1000.5, value: 1, gap: nil, text: "1.0%", row: 41)
        let b = GatePoint(at: 1000.5, value: 2, gap: nil, text: "2.0%", row: 43)
        let c = GatePoint(at: 999.5, value: 3, gap: nil, text: "3.0%", row: 39)
        accumulator.add(["CPU busy": [b, a]])
        accumulator.add(["CPU busy": [c, a, b]])
        #expect(accumulator.points("CPU busy").map(\.row) == [39, 41, 43])
    }

    @Test("a re-read of the same row is one point, its latest reading kept")
    func reReadRowIsNotDuplicated() {
        let accumulator = GateAccumulator()
        accumulator.add(["CPU busy": [GatePoint(at: 1000.5, value: nil, gap: "paused", text: "paused", row: 41)]])
        accumulator.add(["CPU busy": [GatePoint(at: 1000.5, value: nil, gap: "paused 3s", text: "paused 3s", row: 41)]])
        #expect(accumulator.points("CPU busy").map(\.text) == ["paused 3s"])
    }

    @Test("native samples (no row id) are one point per exact time")
    func nativeSamplesDedupeByTime() {
        let accumulator = GateAccumulator()
        accumulator.add(["CPU busy": Self.samples([1000.123, 1001.124])])
        accumulator.add(["CPU busy": Self.samples([1001.124, 1002.125])])
        #expect(accumulator.points("CPU busy").map(\.at) == [1000.123, 1001.124, 1002.125])
    }

    @Test("E2(b): two rows of one second cannot both match one published sample")
    func matchByClockClaimsEachSampleOnce() {
        let rows: [(clock: String, text: String)] = [("10:00:00", "5.0%"), ("10:00:00", "5.0%"), ("10:00:01", "6.0%")]
        let one = DashboardGatePredicates.matchByClock(rows) { ["10:00:00": ["5.0%"], "10:00:01": ["6.0%"]][$0] ?? [] }
        #expect(one.compared == 3 && one.unmatched == 0 && one.mismatched == [1])
        let two = DashboardGatePredicates.matchByClock(rows) { ["10:00:00": ["5.0%", "5.0%"], "10:00:01": ["6.0%"]][$0] ?? [] }
        #expect(two.mismatched.isEmpty)
        let gapAndValue = DashboardGatePredicates.matchByClock([("10:00:00", "paused 3s")]) { _ in ["5.0%", "paused 3s"] }
        #expect(gapAndValue.mismatched.isEmpty && gapAndValue.compared == 1)
        let none = DashboardGatePredicates.matchByClock(rows) { $0 == "10:00:01" ? ["6.0%"] : [] }
        #expect(none.unmatched == 2 && none.compared == 1 && none.mismatched.isEmpty)
    }

    // MARK: The other predicates

    @Test("E1(d): no feedback measured is not within the budget")
    func localFeedback() {
        #expect(!DashboardGatePredicates.localFeedback([], budget: 50))
        #expect(DashboardGatePredicates.localFeedback([1, 49.9], budget: 50))
        #expect(!DashboardGatePredicates.localFeedback([1, 50.1], budget: 50))
    }

    @Test("E2(b): a fallback row without a published sample fails; nothing compared fails")
    func fallbackMatches() {
        #expect(DashboardGatePredicates.fallbackMatchesPublished(compared: 60, unmatched: 0, exact: true))
        #expect(!DashboardGatePredicates.fallbackMatchesPublished(compared: 59, unmatched: 1, exact: true))
        #expect(!DashboardGatePredicates.fallbackMatchesPublished(compared: 0, unmatched: 0, exact: true))
        #expect(!DashboardGatePredicates.fallbackMatchesPublished(compared: 60, unmatched: 0, exact: false))
    }

    @Test("E2(c): every gap row needs a duration near the pause; metrics needs a native gap")
    func pauseShown() {
        func shown(_ rows: [String], native: Int? = 1, zeros: Int = 0, inside: Int = 0) -> Bool {
            DashboardGatePredicates.pauseShown(fallbackGaps: rows, nativeGaps: native, pause: 3, interval: 1, zeros: zeros, interpolated: inside)
        }
        #expect(shown(["paused 3s"]))
        #expect(shown(["paused 3s"], native: nil))
        #expect(!shown([]))
        #expect(!shown(["paused 3s", "paused"]), "a gap row without a duration")
        #expect(!shown(["paused 1m"]), "a duration not in seconds")
        #expect(!shown(["paused 6s"]))
        #expect(!shown(["paused 3s"], native: 0), "no native gap with the metrics profile")
        #expect(!shown(["paused 3s"], zeros: 1))
        #expect(!shown(["paused 3s"], inside: 1))
    }

    @Test("E2(e): nothing retained is not within the caps; the CPU panel's series must be there")
    func retained() {
        #expect(!DashboardGatePredicates.retainedWithinCaps([], required: 160))
        #expect(!DashboardGatePredicates.retainedWithinCaps([(166, 60, 60)], required: 160))
        #expect(!DashboardGatePredicates.retainedWithinCaps([(160, 0, 60)], required: 160))
        #expect(DashboardGatePredicates.retainedWithinCaps([(160, 60, 60), (160, 900, 900)], required: 160))
        #expect(!DashboardGatePredicates.retainedWithinCaps([(160, 60, 60), (166, 61, 60)], required: 160))
    }

    @Test("E3(c): a first zero with no harness read of its interval is unsettled, not a pass")
    func firstZero() {
        #expect(DashboardGatePredicates.firstZero(moved: nil) == .unsettled)
        #expect(DashboardGatePredicates.firstZero(moved: 100) == .settled)
        #expect(DashboardGatePredicates.firstZero(moved: 4096) == .falseZero(4096))
    }

    @Test("E3(c): a first zero is judged on the bytes certainly and possibly in its interval (PX-073-G06)")
    func firstZeroBounds() {
        // Reads every 0.1 s from 110 to 125; `writes` are (time, bytes) completed in the step ending then.
        func reads(_ writes: [(Double, Double)]) -> [(at: Double, count: Double?)] {
            var total = 0.0
            return (1100...1250).map { tenth in
                let at = Double(tenth) / 10
                for (when, bytes) in writes where abs(when - at) < 0.001 { total += bytes }
                return (at: at, count: total)
            }
        }
        func judge(_ writes: [(Double, Double)], time: Double = 121.1, uncertainty: Double = 0) -> DashboardGatePredicates.FirstZero {
            DashboardGatePredicates.firstZero(bounds: DashboardGatePredicates.movedBounds(reads(writes), time: time, interval: 1, uncertainty: uncertainty), interval: 1)
        }
        // The live case: 48 KiB written 0.0-0.1 s after the previous item's interval began.
        #expect(judge([(120.1, 24576), (120.2, 24576)]) == .ambiguous(low: 0, high: 49152))
        // Bytes well inside the interval are a false zero; none near it is settled.
        #expect(judge([(120.6, 4096)]) == .falseZero(4096))
        #expect(judge([(118.0, 4096), (123.0, 4096)]) == .settled)
        #expect(judge([(120.6, 512)]) == .settled)
        // Bytes just after the item's time could have been read before it (the stamp follows the read).
        #expect(judge([(121.2, 4096)]) == .ambiguous(low: 0, high: 4096))
        // A fallback row's second: nothing is certain at 1 s.
        #expect(judge([(120.6, 4096)], uncertainty: 0.5) == .ambiguous(low: 0, high: 4096))
        // Reads that do not cover the span, or a missing count, settle nothing.
        #expect(judge([], time: 110.5) == .unsettled)
        #expect(judge([], time: 125.2) == .unsettled)
        var gapped = reads([])
        gapped[105] = (at: gapped[105].at, count: nil)
        #expect(DashboardGatePredicates.firstZero(bounds: DashboardGatePredicates.movedBounds(gapped, time: 111.1, interval: 1, uncertainty: 0), interval: 1) == .unsettled)
    }

    @Test("E3(c) live: the first item after a pause is warming up in every series, or it is not a pass")
    func warmingUpAfterPause() {
        func point(_ at: Double, _ value: Double?, _ gap: String?) -> GatePoint {
            GatePoint(at: at, value: value, gap: gap, text: gap ?? "\(value ?? 0)")
        }
        let warming = [point(1, 10, nil), point(2, nil, "paused 1s"), point(3, nil, "warming up 1s"), point(4, 20, nil)]
        let native = [point(1, 10, nil), point(2, nil, "paused"), point(3, nil, "warming up"), point(4, 20, nil)]
        #expect(DashboardGatePredicates.firstAfterPause(warming)?.at == 3)
        #expect(DashboardGatePredicates.firstAfterPause([point(1, 10, nil)]) == nil)
        #expect(DashboardGatePredicates.firstAfterPause(Array(warming.prefix(2))) == nil)
        // The last pause counts: an earlier pause's baseline is not this one's.
        let twice = warming + [point(5, nil, "paused 1s"), point(6, 0, nil)]
        #expect(DashboardGatePredicates.firstAfterPause(twice)?.at == 6)
        let ok = ["Disk read": DashboardGatePredicates.firstAfterPause(warming),
                  "Receive": DashboardGatePredicates.firstAfterPause(native)]
        #expect(DashboardGatePredicates.warmingUpAfterPause(ok))
        // A value (a zero, or a rate spanning the pause), a missing item, or nothing read fails.
        #expect(!DashboardGatePredicates.warmingUpAfterPause(ok.merging(["Transmit": DashboardGatePredicates.firstAfterPause(twice)]) { $1 }))
        #expect(!DashboardGatePredicates.warmingUpAfterPause(ok.merging(["Transmit": point(3, 512, nil)]) { $1 }))
        #expect(!DashboardGatePredicates.warmingUpAfterPause(ok.merging(["Transmit": nil]) { $1 }))
        #expect(!DashboardGatePredicates.warmingUpAfterPause(ok.merging(["Transmit": point(3, nil, "stale")]) { $1 }))
        #expect(!DashboardGatePredicates.warmingUpAfterPause([:]))
    }

    @Test("E3(d): no lines read is not a pass")
    func namesNoProcess() {
        let words = ["python3", "rdash", "PID "]
        #expect(DashboardGatePredicates.namesNoProcess(summaries: ["Disk: 1 B/s", "Network: 2 B/s"], lines: ["Disks: 1 read"], words: words))
        #expect(!DashboardGatePredicates.namesNoProcess(summaries: [], lines: [], words: words))
        #expect(!DashboardGatePredicates.namesNoProcess(summaries: ["Disk: 1 B/s", ""], lines: ["Disks: 1 read"], words: words))
        #expect(!DashboardGatePredicates.namesNoProcess(summaries: ["Disk: 1 B/s", "Network: 2 B/s"], lines: [], words: words))
        #expect(!DashboardGatePredicates.namesNoProcess(summaries: ["Disk: 1 B/s", "Network: 2 B/s"], lines: ["rdash-d writes"], words: words))
    }

    @Test("E3(e): no change measured, or no dashboard traffic measured, is not a pass")
    func structureAndTraffic() {
        #expect(DashboardGatePredicates.structureAndTraffic(changes: [1, 1], dashboardRate: 700, bound: 8192))
        #expect(!DashboardGatePredicates.structureAndTraffic(changes: [], dashboardRate: 700, bound: 8192))
        #expect(!DashboardGatePredicates.structureAndTraffic(changes: [1, 2], dashboardRate: 700, bound: 8192))
        #expect(!DashboardGatePredicates.structureAndTraffic(changes: [1, 1], dashboardRate: 0, bound: 8192))
        #expect(!DashboardGatePredicates.structureAndTraffic(changes: [1, 1], dashboardRate: 9000, bound: 8192))
    }

    @Test("E4(b): summaries not read before the cut, or changed while stale, are not kept")
    func valuesKept() {
        #expect(DashboardGatePredicates.valuesKept(before: ["CPU: 3%", "Memory: 1 GiB"], stale: ["CPU: 3%", "Memory: 1 GiB"]))
        #expect(!DashboardGatePredicates.valuesKept(before: ["", ""], stale: ["", ""]))
        #expect(!DashboardGatePredicates.valuesKept(before: [], stale: []))
        #expect(!DashboardGatePredicates.valuesKept(before: ["CPU: 3%", "Memory: 1 GiB"], stale: ["CPU: 0.0%", "Memory: 1 GiB"]))
    }

    @Test("isolation: an A that applied nothing meanwhile shows nothing either way")
    func isolatedListing() {
        #expect(DashboardGatePredicates.isolatedListing(seenInA: false, aConnected: true, revisionBefore: 10, revisionAfter: 20))
        #expect(!DashboardGatePredicates.isolatedListing(seenInA: false, aConnected: true, revisionBefore: 10, revisionAfter: 10))
        #expect(!DashboardGatePredicates.isolatedListing(seenInA: false, aConnected: false, revisionBefore: 10, revisionAfter: 20))
        #expect(!DashboardGatePredicates.isolatedListing(seenInA: true, aConnected: true, revisionBefore: 10, revisionAfter: 20))
    }
}
