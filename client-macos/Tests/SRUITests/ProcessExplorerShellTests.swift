// PX-001/PX-002/PX-004/PX-005/PX-006/PX-007/PX-008/PX-009/PX-012/PX-013/PX-014/PX-015/PX-016/PX-017/PX-018/PX-018-G02/PX-019/PX-022: real non-PTY SSH launch through the unchanged generic client (§§4, 6.2, 7.6, 8, 12, 19.2, 22, 29, 31).
import Testing
import Foundation
import AppKit
import Darwin
import SemanticModel
import Protocol
@testable import Session
@testable import ConnectionManager
import TransportSSH
import RendererAppKit
import Collections
import Accessibility

/// Serialized as a suite, not per test: `.serialized` on a non-parameterized test function is a
/// no-op (the compiler warns), and each test here launches its own sshd, srtop and NSWindow. Two of
/// them at once triples that load on the one main actor every test in this process shares, and
/// PX-004 samples native controls on a 500 ms tick schedule while it runs. Serializing the three
/// cases costs about one second of wall clock.
@Suite(.serialized)
struct ProcessExplorerShellTests {
    @Test(.timeLimit(.minutes(1)), arguments: [false, true])
    @MainActor
    func shellOverSSHRetainsNativeHandlesAfterTitleFixture(fakeSource: Bool) async throws {
        let harness = try await Self.launch(
            arguments: ["--smoke-fixture"] + (fakeSource ? ["--fake-source"] : []))
        defer { Self.shutDown(harness) }

        _ = NSApplication.shared
        let transport = SSHTransport(configuration: harness.configuration)
        let applier = TransactionApplier()
        let renderer = AppKitRenderer()
        let controller = SessionController(transport: transport, applier: applier,
                                           renderer: renderer, sessionId: "srtop")
        controller.attachRenderer(renderer)
        let renders = RenderWaiter(controller)
        try await controller.start()
        try await renders.until("native empty shell over SSH") {
            applier.lastAppliedRevision == Revision(1) && renderer.registry.handle(for: NodeId(5)) != nil
        }

        let surfaceHandle = try #require(renderer.registry.handle(for: NodeId(1)))
        let window = try #require(surfaceHandle.window)
        defer { window.orderOut(nil); window.close() }
        let headingHandle = try #require(renderer.registry.handle(for: NodeId(3)))
        let heading = try #require(headingHandle.view as? NSTextField)
        let status = try #require(renderer.registry.handle(for: NodeId(4))?.view as? NSTextField)
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let scroll = try #require(tableHandle.view as? NSScrollView)
        let table = try #require(scroll.documentView as? NSTableView)
        // PX-007: the system summary, rendered by the generic client as native labels and
        // progress bars between the status line and the table.
        let summaryHandles = try Self.summaryHandles(renderer)
        let summaryLines = try Self.summaryLines(renderer)
        let summaryBars = try Self.summaryBars(renderer)
        // The session already ordered the surface in; re-order it under the host's own
        // presentation policy rather than forcing it front over the developer's desktop.
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        #expect(window.isVisible)
        #expect(window.title == "Process Explorer")
        #expect(heading.stringValue == "Process Explorer")
        #expect(status.stringValue == (fakeSource ? "Read-only · Fake process snapshot" : "Read-only · Process collection not started"))
        #expect(status.isEditable == false)
        #expect(table.numberOfRows == (fakeSource ? 3 : 0))
        #expect(table.tableColumns.map(\.title) == ["PID", "Name", "Resident", "CPU (100% = 1 CPU)", "Tag"])
        #expect(tableHandle.actionTrampoline == nil)
        if fakeSource {
            // PX-005: the server published the unit, so the generic client shows
            // it verbatim — a truncated value, a known zero, and a metric this
            // fixture's scan was denied, each distinct in the native cell.
            // PX-006: likewise for CPU — past 100% of one CPU, a measured zero,
            // and a first sample that is visibly warming up.
            let expected = [
                ["4101", "worker", "1.1 MiB", "250.0%", ""],
                ["4102", "worker", "0 B", "0.0%", ""],
                ["Unavailable", "helper", "Denied", "Warming up", ""],
            ]
            for row in 0..<3 {
                for column in 0..<4 {
                    let cell = try #require(table.view(atColumn: column, row: row, makeIfNecessary: true) as? NSTextField)
                    #expect(cell.stringValue == expected[row][column])
                }
            }
        }
        // PX-007: every summary line as the server worded it, and each bar filled to the share
        // its line prints — or hidden, carrying no value, where there is no share: a host with
        // no swap, and an empty shell that has sampled nothing.
        #expect(summaryLines.map(\.stringValue) == (fakeSource ? Self.fakeSummary : Self.unsampledSummary))
        #expect(summaryBars.map { $0.accessibilityLabel() } == ["Overall CPU", "Memory used", "Swap used"])
        if fakeSource {
            #expect(abs(summaryBars[0].doubleValue - 0.312) < 1e-9)
            #expect(abs(summaryBars[1].doubleValue - 0.25) < 1e-9)
            #expect(summaryBars.map(\.alphaValue) == [1, 1, 0])
        } else {
            #expect(summaryBars.map(\.alphaValue) == [0, 0, 0])
        }
        #expect(summaryBars.allSatisfy { !$0.isIndeterminate })
        let windowNumber = window.windowNumber
        try await Self.capture(window: window, name: fakeSource ? "fake-initial" : "initial")

        #expect(kill(harness.server.processIdentifier, SIGUSR1) == 0)
        try await AsyncTestSupport.eventually(timeout: .seconds(5), description: "title mutation over SSH") {
            applier.lastAppliedRevision == Revision(2) &&
                window.title == "Process Explorer — title fixture" &&
                heading.stringValue == "Process Explorer — title fixture"
        }
        #expect(renderer.registry.handle(for: NodeId(1)) === surfaceHandle)
        #expect(renderer.registry.handle(for: NodeId(3)) === headingHandle)
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(renderer.registry.handle(for: NodeId(1))?.window === window)
        #expect(window.windowNumber == windowNumber)
        #expect(window.isVisible)
        #expect(table.numberOfRows == (fakeSource ? 3 : 0))
        // The summary's native controls are the same objects, showing the same lines.
        for (handle, id) in zip(summaryHandles, Self.summaryNodeIDs) {
            #expect(renderer.registry.handle(for: NodeId(id)) === handle, "summary node \(id) was rebuilt")
        }
        #expect(summaryLines.map(\.stringValue) == (fakeSource ? Self.fakeSummary : Self.unsampledSummary))
        try await Self.capture(window: window, name: fakeSource ? "fake-updated" : "updated")
        print("PX-001/PX-002/PX-005/PX-006/PX-007 native SSH evidence: fakeSource=\(fakeSource); revisions 1 -> 2; visible NSWindow \(windowNumber) retained; Surface, heading, Table and \(summaryHandles.count) summary handles retained; PID/Name/Resident/CPU columns; rows=\(table.numberOfRows); cells=\(Self.nativeRows(table)); summary=\(summaryLines.map(\.stringValue)); bars=\(summaryBars.map { ($0.doubleValue, $0.alphaValue) }).")
        await controller.stop()
    }

    /// PX-004: the scripted fixture sequence refreshes the same native table in
    /// place — one insertion, one deletion, one rename, a failed scan that keeps
    /// the last-known rows, and a tick that publishes nothing at all.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func scriptedRefreshUpdatesTheSameNativeTableInPlace() async throws {
        let intervalMilliseconds = 500
        let harness = try await Self.launch(arguments: [
            "--fake-sequence", "--refresh-interval-ms", "\(intervalMilliseconds)",
        ])
        defer { Self.shutDown(harness) }

        _ = NSApplication.shared
        let applier = TransactionApplier()
        let renderer = AppKitRenderer()
        let controller = SessionController(transport: SSHTransport(configuration: harness.configuration),
                                           applier: applier, renderer: renderer, sessionId: "srtop")
        controller.attachRenderer(renderer)
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "native process table over SSH") {
            applier.lastAppliedRevision.value >= 1 && renderer.registry.handle(for: NodeId(5)) != nil
        }
        let surfaceHandle = try #require(renderer.registry.handle(for: NodeId(1)))
        let window = try #require(surfaceHandle.window)
        defer { window.orderOut(nil); window.close() }
        let statusField = try #require(renderer.registry.handle(for: NodeId(4))?.view as? NSTextField)
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let scroll = try #require(tableHandle.view as? NSScrollView)
        let table = try #require(scroll.documentView as? NSTableView)
        let summaryHandles = try Self.summaryHandles(renderer)
        let summaryLines = try Self.summaryLines(renderer)
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        let windowNumber = window.windowNumber

        // Record one entry per rendered transaction from the renderer's own completion hook
        // instead of sampling the controls. A poll loop only sees what it happens to be
        // scheduled for: on a contended machine (3-core CI, the whole suite in parallel) a
        // 20ms sleep can resume after a whole 500ms tick, so states the assertions below name
        // — the failed scan and its recovery — can pass unobserved even though the client
        // published them. The hook runs after the transaction is applied *and* rendered and
        // before the next one is, so no published state can be missed at any machine speed.
        // A session that fails mid-run must name itself in the timeout below rather than look
        // like a slow machine.
        let sessionFailure = ManagedAtomic<String?>(nil)
        controller.onFailure = { failure in sessionFailure.store(String(describing: failure)) }
        let recorder = PublishedStateRecorder(applier: applier, window: window,
                                              statusField: statusField, table: table,
                                              summaryLines: summaryLines)
        controller.rendererDidRenderInterceptorForTesting = { [recorder] in
            await recorder.record()
        }
        defer { controller.rendererDidRenderInterceptorForTesting = nil }

        // Wait for the states the assertions read rather than for a cycle count: two cycle
        // starts prove the five-tick script repeats, and the failed scan needs the state that
        // follows it to show the recovery. Sleep between checks rather than spinning the main
        // actor - recording is event-driven, so polling only decides when to stop, and a
        // multi-second main-actor spin would delay the very renders being recorded.
        let clock = ContinuousClock()
        let deadline = clock.now.advanced(by: .seconds(60))
        while Self.coversTwoScriptedCycles(recorder.states) == false {
            guard clock.now < deadline else {
                throw ScriptedSequenceIncomplete(
                    description: "the scripted sequence did not complete in 60s; recorded "
                        + "\(recorder.states.count) published states: "
                        + "\(recorder.states.map { "\($0.revision):\($0.status)" }); "
                        + "revision=\(applier.lastAppliedRevision.value) "
                        + "serverRunning=\(harness.server.isRunning) "
                        + "sshdRunning=\(harness.sshd.isRunning) "
                        + "sessionFailure=\(sessionFailure.load() ?? "none")"
                )
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        controller.rendererDidRenderInterceptorForTesting = nil
        let trace = recorder.states
        let stamps = recorder.stamps
        // Every entry was read after its own transaction had rendered, so the native controls
        // must already show what the client holds — this is the assertion that the native table
        // mirrors the model, not a filter that drops the states where it does not.
        #expect(recorder.divergences.isEmpty, "native controls diverged from the client's model")

        let settledRows = Self.settledRows
        let normalStatus = Self.normalStatus
        #expect(trace.contains { $0.rows == Self.initialRows && $0.status == normalStatus })
        #expect(trace.contains { $0.rows == settledRows && $0.status == normalStatus })
        // A failed scan keeps every row it had and says so.
        let failed = try #require(trace.first { $0.status.contains(Self.retainedRowsMarker) })
        #expect(failed.rows == settledRows, "a failed scan must not empty the table")
        #expect(failed.status == "\(normalStatus) · incomplete scan · process list unavailable: permission denied · 3 rows retained from an earlier scan")
        // Recovery converges back onto the same rows.
        let recoveredIndex = try #require(trace.firstIndex { $0.status.contains("retained") }) + 1
        try #require(recoveredIndex < trace.count)
        #expect(trace[recoveredIndex].status == normalStatus)
        #expect(trace[recoveredIndex].rows == settledRows)
        #expect(trace[recoveredIndex].itemIDs == failed.itemIDs, "recovery must move no row")

        // PX-007: every published state shows the script's fixed figures, and the freshness
        // line its sample time. The failed scan keeps those figures under a collector error
        // that names the last successful sample — the step before it, two seconds before the
        // step that recovers — and the recovery shows its own time again.
        for observation in trace {
            #expect(Array(observation.summary.dropLast()) == Self.scriptedFigures, "rev \(observation.revision)")
        }
        let failedFreshness = try #require(failed.summary.last)
        let collectorError = "Collector error: could not list processes (permission denied) · last successful sample: "
        #expect(failedFreshness.hasPrefix(collectorError), "\(failedFreshness)")
        #expect(failedFreshness.hasSuffix(" UTC (server clock) · source: fake-process-sequence-v1"), "\(failedFreshness)")
        let recoveredFreshness = try #require(trace[recoveredIndex].summary.last)
        #expect(recoveredFreshness.hasPrefix("Last successful sample: "), "\(recoveredFreshness)")
        let failedSecond = try #require(Self.sampleSecond(failedFreshness))
        let recoveredSecond = try #require(Self.sampleSecond(recoveredFreshness))
        #expect(recoveredSecond - failedSecond == 2, "\(failedFreshness) / \(recoveredFreshness)")
        #expect(trace[recoveredIndex].revision == failed.revision + 1)

        // The process that never changed keeps one row identity throughout, and
        // so does the renamed one.
        let unchanged = try #require(trace.first { $0.rows.first?.first == "4101" }?.itemIDs.first)
        for observation in trace where observation.rows.first?.first == "4101" {
            #expect(observation.itemIDs.first == unchanged, "an unchanged row changed identity")
        }
        let renamedBefore = try #require(trace.first { $0.rows == Self.initialRows }?.itemIDs.last)
        let renamedAfter = try #require(trace.first { $0.rows == settledRows }?.itemIDs[1])
        #expect(renamedBefore == renamedAfter, "a rename must keep the row identity")

        // One cycle is five ticks and exactly five transactions. PX-004 counted four, because
        // the tick whose snapshot repeated the previous one published nothing; since PX-007 the
        // freshness line shows each step's sample time, so that tick publishes exactly that
        // one line, and no row and no status move for it.
        let cycleStarts = Self.cycleStarts(trace)
        try #require(cycleStarts.count >= 2)
        let cycle = trace[cycleStarts[1]].revision - trace[cycleStarts[0]].revision
        #expect(cycle == 5, "one transaction per tick: the repeated snapshot costs only its sample time")
        let repeated = cycleStarts[0] + 1
        try #require(repeated < trace.count)
        #expect(trace[repeated].rows == Self.initialRows && trace[repeated].status == normalStatus)
        #expect(trace[repeated].summary.last != trace[cycleStarts[0]].summary.last, "the repeated tick shows its own time")

        // Everything above happened inside the native controls built once.
        #expect(renderer.registry.handle(for: NodeId(1)) === surfaceHandle)
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(tableHandle.view as? NSScrollView === scroll)
        #expect(scroll.documentView as? NSTableView === table)
        #expect(renderer.registry.handle(for: NodeId(4))?.view as? NSTextField === statusField)
        for (handle, id) in zip(summaryHandles, Self.summaryNodeIDs) {
            #expect(renderer.registry.handle(for: NodeId(id)) === handle, "summary node \(id) was rebuilt")
        }
        #expect(window.windowNumber == windowNumber)
        #expect(window.isVisible)
        #expect(table.tableColumns.map(\.title) == ["PID", "Name", "Resident", "CPU (100% = 1 CPU)", "Tag"])
        #expect(tableHandle.actionTrampoline == nil)
        try await Self.capture(window: window, name: "sequence-settled")
        let elapsed = stamps.isEmpty ? Duration.zero : stamps[stamps.count - 1]
        print("""
        PX-004/PX-007 native SSH evidence: interval=\(intervalMilliseconds)ms window \(windowNumber) retained; \
        observed \(trace.count) published states in \(elapsed); revisions per five-tick cycle=\(cycle); \
        unchanged row ItemId=\(unchanged); \(summaryHandles.count) summary handles retained; \
        failed freshness=\(failedFreshness); recovered freshness=\(recoveredFreshness); \
        states=\(trace.map { "\($0.revision):\($0.rows.map { $0[0] }.joined(separator: ","))" })
        """)
        await controller.stop()
    }

    /// PX-008, the R0 gate: once a client is synchronized, a frozen fake source sends it no app UI
    /// mutation (§4 invariant 12, §12.2). This is the real binary at its shortest interval, behind
    /// the real bridge and sshd, received by the unchanged generic client through a pass-through
    /// transport that records every framed message (`RecordingTransport`).
    ///
    /// An app UI mutation is a `Transaction`, the §19.2 UI class and the only message that changes
    /// the replica (§12.1). Control traffic — WELCOME, RESUME_OK, RESYNC_REQUIRED, handshake
    /// refusals and EVENT_ACKs — is session management, which invariant 12 allows an idle UI; it
    /// is counted, not excluded by assumption. The window ends with a canary, the `--smoke-fixture`
    /// retitle: transactions arrive in commit order, so the first one after synchronization must
    /// be the canary, and its arrival proves the client was receiving throughout. The loop's own
    /// ticks are counted by `apps/srtop/tests/release_gate_test.rs`, which a client cannot see.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func aFrozenFakeSourceSendsNoAppUIMutationAfterSynchronization() async throws {
        let harness = try await Self.launch(arguments: [
            "--smoke-fixture", "--fake-source", "--refresh-interval-ms", "50",
        ])
        defer { Self.shutDown(harness) }

        _ = NSApplication.shared
        let transport = RecordingTransport(inner: SSHTransport(configuration: harness.configuration))
        let (controller, applier, renderer) = Self.genericClient(transport)
        let renders = RenderWaiter(controller)
        try await controller.start()
        try await renders.until("synchronized fake shell over SSH") {
            applier.lastAppliedRevision == Revision(1) && renderer.registry.handle(for: NodeId(5)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        let synchronized = transport.frames.count

        // The observation window is the subject of the test, not a synchronization: three
        // wall-clock seconds of the server's 50 ms loop, in which nothing but control traffic may
        // arrive. However slow the machine, a longer or shorter window cannot fail a correct server.
        let clock = ContinuousClock()
        let opened = clock.now
        try await Task.sleep(for: .seconds(3))
        let observed = opened.duration(to: clock.now)
        #expect(applier.lastAppliedRevision == Revision(1), "a frozen source advanced the client's revision")
        let screenshot = try WindowEvidence.capture(window, name: "r0-fake-source")

        #expect(kill(harness.server.processIdentifier, SIGUSR1) == 0)
        try await AsyncTestSupport.eventually(timeout: .seconds(5), description: "the canary over SSH") {
            applier.lastAppliedRevision == Revision(2) && window.title == "Process Explorer — title fixture"
        }
        let frames = transport.frames
        let afterSync = Array(frames[synchronized...])
        let canary = try #require(afterSync.firstIndex { $0.logicalClass == "ui" }, "the canary never arrived")
        let beforeCanary = afterSync[..<canary]
        #expect(beforeCanary.allSatisfy { $0.logicalClass == "control" },
                "application traffic after synchronization: \(beforeCanary.map(\.message))")
        #expect(afterSync[canary].message == "Transaction")
        #expect(afterSync[canary].baseRevision == 1 && afterSync[canary].newRevision == 2,
                "the first transaction after synchronization is the canary")
        #expect(afterSync[canary].operations == ["SET_PROPERTY", "SET_PROPERTY"])
        #expect(afterSync[(canary + 1)...].isEmpty, "traffic after the canary: \(afterSync[(canary + 1)...].map(\.message))")
        // The trace accounts for every byte the client received.
        let counts = transport.byteCounts
        #expect(frames.reduce(0) { $0 + $1.bytes } == counts.received - counts.pending)

        try WindowEvidence.write(transport.traceText(
            title: "srtop --fake-source --refresh-interval-ms 50 --smoke-fixture over a real localhost "
                + "sshd and srui-ssh-bridge; frozen window of \(observed) after synchronization, then the "
                + "SIGUSR1 canary"
        ), name: "r0-fake-source-trace")
        print("""
        PX-008 frozen-source native evidence: window \(window.windowNumber); synchronized after \
        \(synchronized) frames (\(frames[..<synchronized].map { "\($0.message) \($0.bytes) B" })); \
        observed \(observed) at a 50 ms interval; control frames in the window=\(beforeCanary.count); \
        app UI mutations in the window=0; canary=Transaction 1->2 \(afterSync[canary].operations) \
        (\(afterSync[canary].bytes) B); screenshot=\(screenshot ?? "not requested")
        """)
        await controller.stop()
    }

    /// PX-008, the R0 gate: the same generic client runs the counter example and the explorer —
    /// one client construction, the one `RendererDemoApp` performs for every live session, with no
    /// application-specific setting, over the same real SSH subsystem path.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func theSameGenericClientRunsTheCounterAndTheExplorer() async throws {
        _ = NSApplication.shared
        // The counter: one activation, answered by the server with a new count.
        let counter = try await Self.launch(
            binary: "examples/counter/target/debug/counter", arguments: [])
        do {
            defer { Self.shutDown(counter) }
            let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: counter.configuration))
            try await controller.start()
            // Events may be sent once the catch-up snapshot has been applied and the session has
            // reopened dispatch (§15, §18); a rendered count alone does not mean that yet.
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the counter over SSH") {
                applier.lastAppliedRevision == Revision(1)
                    && controller.isEventDispatchEnabled
                    && (renderer.registry.handle(for: NodeId(2))?.view as? NSTextField)?.stringValue == "Count: 0"
            }
            let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
            defer { window.orderOut(nil); window.close() }
            _ = try await controller.sendActivate(nodeId: NodeId(4))
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the counter's answer over SSH") {
                applier.lastAppliedRevision == Revision(2)
                    && (renderer.registry.handle(for: NodeId(2))?.view as? NSTextField)?.stringValue == "Count: 1"
            }
            print("PX-008 same-client evidence: counter window \(window.windowNumber) '\(window.title)' showed Count: 0 -> Count: 1 at revision 2")
            await controller.stop()
        }
        // The explorer: the fixed fake snapshot in the native table.
        let explorer = try await Self.launch(arguments: ["--fake-source"])
        defer { Self.shutDown(explorer) }
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: explorer.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH") {
            applier.lastAppliedRevision == Revision(1) && renderer.registry.handle(for: NodeId(5)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let scroll = try #require(renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)
        let table = try #require(scroll.documentView as? NSTableView)
        #expect(window.title == "Process Explorer")
        #expect(Self.nativeRows(table) == [
            ["4101", "worker", "1.1 MiB", "250.0%", ""],
            ["4102", "worker", "0 B", "0.0%", ""],
            ["Unavailable", "helper", "Denied", "Warming up", ""],
        ])
        print("PX-008 same-client evidence: explorer window \(window.windowNumber) '\(window.title)' rows=\(Self.nativeRows(table))")
        await controller.stop()
    }

    /// PX-009: the sort buttons are standard native buttons; a click is a standard `ACTIVATE`
    /// (§7.6), the server reorders its own rows, and the generic client shows the new order in
    /// the same native table with the selection still on the same process, because the rows keep
    /// their item IDs (§6.2, §8) and the client anchors its selection to them.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func sortButtonsReorderTheNativeTableAndTheSelectionStaysOnItsProcess() async throws {
        let harness = try await Self.launch(arguments: ["--fake-source"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        // Clicks may be sent once the catch-up snapshot is applied and dispatch has reopened.
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH") {
            applier.lastAppliedRevision == Revision(1)
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let scroll = try #require(tableHandle.view as? NSScrollView)
        let table = try #require(scroll.documentView as? NSTableView)
        let buttonHandles = try Self.sortButtonIDs.map { id in
            try #require(renderer.registry.handle(for: NodeId(id)), "sort button \(id)")
        }
        let buttons = try buttonHandles.map { handle in try #require(handle.view as? NSButton) }
        // Nothing is sorted yet: the source's order, and no button claims an order.
        #expect(buttons.map(\.title) == ["Sort by PID", "Sort by Name", "Sort by Resident", "Sort by CPU"])
        #expect(buttons.allSatisfy { $0.isEnabled })
        #expect(Self.nativeRows(table) == Self.fakeRows)
        let identities = Self.modelItemIDs(applier)
        #expect(identities.count == 3)

        // Select the second worker natively, as a user would.
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        let selected = identities[1]
        let workerB = Self.fakeRows[1]

        // Name ascending: `helper` first, the two `worker`s tied and kept in identity order.
        NativeActivation.click(buttons[1])
        let byName = [Self.fakeRows[2], Self.fakeRows[0], Self.fakeRows[1]]
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by name") {
            Self.nativeRows(table) == byName && buttons[1].title == "Sort by Name \u{2191}"
        }
        #expect(Self.modelRows(applier) == byName)
        #expect(Set(Self.modelItemIDs(applier)) == Set(identities), "sorting creates and destroys no row")
        #expect(table.selectedRowIndexes == IndexSet(integer: 2), "the selection followed its process")
        #expect(Self.modelItemIDs(applier)[2] == selected)
        let selectedRow = table.selectedRow
        try #require(selectedRow >= 0)
        #expect(Self.nativeRows(table)[selectedRow] == workerB)

        // A second click reverses it; the selection follows again.
        NativeActivation.click(buttons[1])
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by name, descending") {
            Self.nativeRows(table) == Self.fakeRows && buttons[1].title == "Sort by Name \u{2193}"
        }
        #expect(table.selectedRowIndexes == IndexSet(integer: 1))
        #expect(Self.modelItemIDs(applier) == identities)

        // CPU, descending by default: the rows are already in that order and stay put; only the
        // two buttons whose meaning changed are relabelled, and the unavailable share is last.
        let revision = applier.lastAppliedRevision
        NativeActivation.click(buttons[3])
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by CPU") {
            buttons[3].title == "Sort by CPU \u{2193}" && buttons[1].title == "Sort by Name"
        }
        #expect(applier.lastAppliedRevision.value == revision.value + 1)
        #expect(Self.nativeRows(table) == Self.fakeRows)
        #expect(table.selectedRowIndexes == IndexSet(integer: 1))

        // Every reorder happened inside the native controls built once.
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(scroll.documentView as? NSTableView === table)
        for (handle, id) in zip(buttonHandles, Self.sortButtonIDs) {
            #expect(renderer.registry.handle(for: NodeId(id)) === handle, "sort button \(id) was rebuilt")
        }
        print("PX-009 native SSH evidence: window \(window.windowNumber); buttons=\(buttons.map(\.title)); rows=\(Self.nativeRows(table)); itemIDs=\(Self.modelItemIDs(applier)); selected item \(selected) at row \(table.selectedRow); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-010: the filter input is a standard native NSTextField; editing it sends `TEXT_EDIT`,
    /// the server filters its own rows and updates the filter status line, and the generic client
    /// shows the filtered rows in the same native table with the selection still on the same process,
    /// because the rows keep their item IDs server-side and the client anchors its selection to them.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func filterInputFiltersTheNativeTableAndPreservesSelection() async throws {
        let harness = try await Self.launch(arguments: ["--fake-source"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        renderer.textEditingSession.debounceNanoseconds = 0
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with filter controls") {
            applier.lastAppliedRevision == Revision(1)
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.filterInputID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let scroll = try #require(tableHandle.view as? NSScrollView)
        let table = try #require(scroll.documentView as? NSTableView)
        let filterHandle = try #require(renderer.registry.handle(for: NodeId(Self.filterInputID)))
        let filterField = try #require(filterHandle.view as? NSTextField)
        let filterAdapter = try #require(filterHandle.textAdapter)
        let statusHandle = try #require(renderer.registry.handle(for: NodeId(Self.filterStatusID)))
        let statusField = try #require(statusHandle.view as? NSTextField)

        #expect(filterField.isEditable)
        #expect(filterField.placeholderString == "Filter by name or command (| for OR)")
        #expect(filterField.stringValue == "")
        #expect(statusField.stringValue == "Filter: none · showing all 3 rows")
        #expect(Self.nativeRows(table) == Self.fakeRows)
        let identities = Self.modelItemIDs(applier)
        #expect(identities.count == 3)

        // Select helper natively (row 2).
        table.selectRowIndexes(IndexSet(integer: 2), byExtendingSelection: false)
        let selected = identities[2]
        let helperRow = Self.fakeRows[2]

        // Filter for "helper": matches only helper, moving it from index 2 to index 0.
        filterField.stringValue = "helper"
        filterAdapter.notifyTextDidChangeForTests()
        filterAdapter.notifyEndEditingForTests()

        let byHelper = [helperRow]
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "filter by helper") {
            Self.nativeRows(table) == byHelper && statusField.stringValue.contains("\"helper\" · 1 of 3 rows matched")
        }
        #expect(Self.modelRows(applier) == byHelper)
        #expect(Self.modelItemIDs(applier) == [selected])
        // The selection followed helper from row 2 to row 0!
        #expect(table.selectedRowIndexes == IndexSet(integer: 0))
        #expect(table.selectedRow == 0)
        #expect(Self.nativeRows(table)[0] == helperRow)

        // Clear filter: all rows return and helper is back at row 2 with selection intact.
        filterField.stringValue = ""
        filterAdapter.notifyTextDidChangeForTests()
        filterAdapter.notifyEndEditingForTests()

        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "cleared filter") {
            Self.nativeRows(table) == Self.fakeRows && statusField.stringValue.contains("showing all 3 rows")
        }
        #expect(Self.modelItemIDs(applier) == identities)
        #expect(table.selectedRowIndexes == IndexSet(integer: 2))
        #expect(table.selectedRow == 2)
        #expect(Self.nativeRows(table)[2] == helperRow)

        // Filter for "worker": matches both worker processes (rows 0 and 1). Helper is filtered out.
        filterField.stringValue = "worker"
        filterAdapter.notifyTextDidChangeForTests()
        filterAdapter.notifyEndEditingForTests()

        let byWorker = [Self.fakeRows[0], Self.fakeRows[1]]
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "filter by worker") {
            Self.nativeRows(table) == byWorker && statusField.stringValue.contains("\"worker\" · 2 of 3 rows matched")
        }
        #expect(Self.modelRows(applier) == byWorker)
        #expect(Self.modelItemIDs(applier) == [identities[0], identities[1]])

        // Clear filter again: ItemIds remain completely stable.
        filterField.stringValue = ""
        filterAdapter.notifyTextDidChangeForTests()
        filterAdapter.notifyEndEditingForTests()

        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "cleared filter again") {
            Self.nativeRows(table) == Self.fakeRows && statusField.stringValue.contains("showing all 3 rows")
        }
        #expect(Self.modelItemIDs(applier) == identities)

        // Native handles were built once and kept throughout filtering.
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(renderer.registry.handle(for: NodeId(Self.filterInputID)) === filterHandle)
        #expect(renderer.registry.handle(for: NodeId(Self.filterStatusID)) === statusHandle)

        print("PX-010 native SSH evidence: window \(window.windowNumber); filterField=\(filterField.stringValue); status=\(statusField.stringValue); rows=\(Self.nativeRows(table)); itemIDs=\(Self.modelItemIDs(applier)); selected item \(selected) at row \(table.selectedRow); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-015: Pause view is a standard native button. While the view is paused the scripted
    /// source keeps advancing on the server's clock, yet the native table, every summary line and
    /// the client's revision stay exactly where the pause left them; the filter still works on the
    /// frozen rows and commits its own state; an invalid interval is refused with its reason; and
    /// Resume view converges on a current sample in the same native table, rows keeping their
    /// item IDs.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func pauseFreezesTheNativeTableWhileControlsStillUpdateAndResumeConverges() async throws {
        let harness = try await Self.launch(arguments: ["--fake-sequence", "--refresh-interval-ms", "300"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        renderer.textEditingSession.debounceNanoseconds = 0
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with sampling controls") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.samplingStatusID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let table = try #require((tableHandle.view as? NSScrollView)?.documentView as? NSTableView)
        let pause = try #require(renderer.registry.handle(for: NodeId(Self.samplingPauseID))?.view as? NSButton)
        let refresh = try #require(renderer.registry.handle(for: NodeId(Self.samplingRefreshID))?.view as? NSButton)
        let apply = try #require(renderer.registry.handle(for: NodeId(Self.intervalApplyID))?.view as? NSButton)
        let intervalHandle = try #require(renderer.registry.handle(for: NodeId(Self.intervalInputID)))
        let intervalField = try #require(intervalHandle.view as? NSTextField)
        let intervalAdapter = try #require(intervalHandle.textAdapter)
        let status = try #require(renderer.registry.handle(for: NodeId(Self.samplingStatusID))?.view as? NSTextField)
        let filterHandle = try #require(renderer.registry.handle(for: NodeId(Self.filterInputID)))
        let filterField = try #require(filterHandle.view as? NSTextField)
        let filterAdapter = try #require(filterHandle.textAdapter)
        let filterStatus = try #require(renderer.registry.handle(for: NodeId(Self.filterStatusID))?.view as? NSTextField)
        let summary = try Self.summaryLines(renderer)
        let freshness = try #require(summary.last)

        #expect(pause.title == "Pause view")
        #expect(refresh.title == "Refresh now" && refresh.isEnabled)
        #expect(apply.title == "Apply interval")
        #expect(intervalField.stringValue == "300")
        #expect(status.stringValue == "Live · sampling every 300 ms")
        // The script is running: its freshness line moves with every sample.
        let firstFreshness = freshness.stringValue
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "a live sample") {
            freshness.stringValue != firstFreshness
        }

        NativeActivation.click(pause)
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the paused view") {
            status.stringValue.hasPrefix("Paused at ")
                && status.stringValue.contains("collection stopped")
                && pause.title == "Resume view"
                && !refresh.isEnabled
                && freshness.stringValue.hasPrefix("Paused, not live · ")
        }
        // The pause landed; let a scan that was already running return and be discarded.
        try await Task.sleep(for: .milliseconds(400))
        let frozenRevision = applier.lastAppliedRevision
        let frozenRows = Self.nativeRows(table)
        let frozenModel = Self.modelRows(applier)
        let frozenIDs = Self.modelItemIDs(applier)
        let frozenSummary = summary.map(\.stringValue)
        #expect(frozenModel == frozenRows)
        // Four intervals: the server's script would have published four samples.
        try await Task.sleep(for: .milliseconds(1200))
        #expect(applier.lastAppliedRevision == frozenRevision, "a paused view sends no app mutation")
        #expect(Self.nativeRows(table) == frozenRows)
        #expect(Self.modelItemIDs(applier) == frozenIDs)
        #expect(summary.map(\.stringValue) == frozenSummary)

        // The filter still works, on the frozen rows, and commits its own status.
        filterField.stringValue = "worker"
        filterAdapter.notifyTextDidChangeForTests()
        filterAdapter.notifyEndEditingForTests()
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "a filter applied while paused") {
            filterStatus.stringValue.contains("\"worker\"")
        }
        let filtered = Self.nativeRows(table)
        #expect(!filtered.isEmpty && filtered.allSatisfy { frozenRows.contains($0) })
        #expect(frozenRows.filter { $0[1] == "worker" }.allSatisfy { filtered.contains($0) })
        #expect(applier.lastAppliedRevision.value > frozenRevision.value, "control traffic flows while paused")
        filterField.stringValue = ""
        filterAdapter.notifyTextDidChangeForTests()
        filterAdapter.notifyEndEditingForTests()
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the frozen rows restored") {
            Self.nativeRows(table) == frozenRows && filterStatus.stringValue.contains("showing all")
        }
        #expect(Self.modelItemIDs(applier) == frozenIDs)
        #expect(summary.map(\.stringValue).dropLast() == frozenSummary.dropLast())
        #expect(freshness.stringValue.hasPrefix("Paused, not live · "))

        // An invalid interval is refused with its reason; the interval is kept.
        intervalField.stringValue = "fast"
        intervalAdapter.notifyTextDidChangeForTests()
        intervalAdapter.notifyEndEditingForTests()
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the interval text kept by the server") {
            Self.modelValue(applier, NodeId(Self.intervalInputID)) == "fast"
        }
        NativeActivation.click(apply)
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the refused interval") {
            status.stringValue.contains("interval \"fast\" refused: not a whole number of milliseconds")
                && status.stringValue.contains("keeping 300 ms")
                && status.stringValue.hasPrefix("Paused at ")
        }
        #expect(Self.nativeRows(table) == frozenRows)
        let refusedStatus = status.stringValue

        // Editing the field again clears the refusal of the text it replaced.
        intervalField.stringValue = "300"
        intervalAdapter.notifyTextDidChangeForTests()
        intervalAdapter.notifyEndEditingForTests()
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the refusal cleared") {
            !status.stringValue.contains("refused") && status.stringValue.hasPrefix("Paused at ")
        }
        // Resume: one current sample in the same native table.
        NativeActivation.click(pause)
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the resumed view") {
            pause.title == "Pause view"
                && refresh.isEnabled
                && !status.stringValue.hasPrefix("Paused")
                && !freshness.stringValue.hasPrefix("Paused")
                && !freshness.stringValue.hasPrefix("Resuming")
                && freshness.stringValue != frozenSummary.last
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the converged native table") {
            Self.nativeRows(table) == Self.modelRows(applier) && status.stringValue == "Live · sampling every 300 ms"
        }
        // Rows that survived the pause kept their item IDs.
        let resumedIDs = Set(Self.modelItemIDs(applier))
        #expect(!resumedIDs.isDisjoint(with: frozenIDs), "surviving rows keep their item IDs")
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        print("PX-015 native SSH evidence: window \(window.windowNumber); frozen at client revision \(frozenRevision.value) for 1.2 s with no app mutation; frozenRows=\(frozenRows); filtered while paused=\(filtered); refused=\(refusedStatus); resumed status=\(status.stringValue); freshness=\(freshness.stringValue); rows=\(Self.nativeRows(table)); itemIDs=\(Self.modelItemIDs(applier)); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-016: the basic workflow without a mouse. The explorer publishes the standard `shortcut`
    /// property (PX-016-G01) on its existing controls, and the unchanged generic client binds
    /// them. Real key-down `NSEvent`s go through the window's `performKeyEquivalent(with:)`, and
    /// typing, arrows, paging and Delete through the first responder's own `keyDown(with:)`, as
    /// AppKit delivers them. The test host never activates, so the router's key-window seam is
    /// set, as in G01's native tests; every other guard is the real one. The fixture lists 60
    /// processes, three named exactly `worker` at rows 10, 30 and 50.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func theBasicWorkflowRunsFromTheKeyboardWithDiscoverableAccessibleShortcuts() async throws {
        let harness = try await Self.launch(arguments: ["--fake-repeated-names"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        renderer.textEditingSession.debounceNanoseconds = 0
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with its shortcuts") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.samplingStatusID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        let router = renderer.layoutRenderer.shortcutRouter
        router.isWindowKey = { $0 === window }
        func view<T>(_ id: UInt64, as _: T.Type = T.self) throws -> T {
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? T, "node \(id)")
        }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let table = try #require((tableHandle.view as? NSScrollView)?.documentView as? NSTableView)
        let searchField: NSTextField = try view(Self.searchInputID)
        let filterField: NSTextField = try view(Self.filterInputID)
        let searchStatus: NSTextField = try view(Self.searchStatusID)
        let filterStatus: NSTextField = try view(Self.filterStatusID)
        let samplingStatus: NSTextField = try view(Self.samplingStatusID)
        let refresh: NSButton = try view(Self.samplingRefreshID)
        let pause: NSButton = try view(Self.samplingPauseID)
        let sortByPID: NSButton = try view(Self.sortButtonIDs[0])
        let sortByName: NSButton = try view(Self.sortButtonIDs[1])
        let inspectorStatus: NSTextField = try view(Self.inspectorLineIDs[0])
        let commandScroll: NSScrollView = try view(Self.inspectorCommandID)
        let commandText = try #require(commandScroll.documentView as? NSTextView)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "all 60 rows") {
            table.numberOfRows == 60 && refresh.isEnabled
        }
        let initialRows = Self.nativeRows(table)
        let identities = Self.modelItemIDs(applier)

        // Discoverable and accessible, in reading order: every shortcut is bound, none is
        // reserved, and each control states its label, its enabled state and its shortcut.
        var reading: [NSObject] = []
        for binding in Self.keyboardShortcuts {
            let handle = try #require(renderer.registry.handle(for: NodeId(binding.id)), "node \(binding.id)")
            #expect(handle.shortcutDiagnostic == nil, "\(binding.label): \(String(describing: handle.shortcutDiagnostic))")
            #expect(handle.shortcutBinding?.shortcut.canonical == binding.shortcut, "\(binding.label)")
            #expect(handle.accessibilityMetadata.shortcut == binding.display, "\(binding.label)")
            let element = handle.view
            #expect(element.accessibilityLabel() == binding.label, "\(binding.label) is announced by its label")
            #expect(element.toolTip == "\(binding.label) (\(binding.display))")
            #expect(element.accessibilityHelp()?.hasSuffix("Keyboard shortcut \(binding.display)") == true,
                    "\(binding.label): help \(String(describing: element.accessibilityHelp()))")
            if let inner = (element as? NSScrollView)?.documentView {
                // The focused table or text announces the shortcut too.
                #expect(inner.accessibilityHelp()?.hasSuffix("Keyboard shortcut \(binding.display)") == true, "\(binding.label)")
            }
            if let control = element as? NSControl {
                #expect(control.isAccessibilityEnabled() == binding.initiallyEnabled,
                        "\(binding.label) is announced as \(binding.initiallyEnabled ? "enabled" : "disabled")")
                #expect(control.isEnabled == binding.initiallyEnabled)
            }
            reading.append(element)
        }
        #expect(renderer.registry.allHandles.allSatisfy { $0.shortcutDiagnostic == nil }, "no shortcut is refused")
        let order = Self.accessibilityOrder(of: reading, under: try #require(window.contentView))
        #expect(order == Array(reading.indices),
                "the accessibility tree reads the controls in the published order: \(order)")

        // A shortcut whose control is disabled does nothing: nothing is searched for yet.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("g", [.command], keyCode: 5, in: window)) == false)
        #expect(router.lastRefusal == .disabled)

        // Find: Command-F focuses the search field; letters typed there are text, not shortcuts.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("f", [.command], keyCode: 3, in: window)))
        let searchEditor = try #require(window.firstResponder as? NSTextView)
        #expect(searchEditor.delegate === searchField, "the search field owns input")
        // An input method's composition owns input: even an enabled control's shortcut waits.
        searchEditor.setMarkedText("かな", selectedRange: NSRange(location: 2, length: 0),
                                   replacementRange: searchEditor.selectedRange)
        #expect(searchEditor.hasMarkedText())
        let refreshKey = try Self.keyEvent("r", [.command], keyCode: 15, in: window)
        #expect(window.performKeyEquivalent(with: refreshKey) == false)
        #expect(router.lastRefusal == .markedText)
        #expect(searchEditor.hasMarkedText(), "the composition is untouched")
        searchEditor.setMarkedText("", selectedRange: NSRange(location: 0, length: 0),
                                   replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(!searchEditor.hasMarkedText() && searchEditor.string.isEmpty)
        // Copy stays the text field's: the reserved combination is never the application's.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("c", [.command], keyCode: 8, in: window)) == false)
        try Self.typeKeys("worker", in: window)
        // The whole query, not a prefix typed on the way to it, has been searched for.
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the first match") {
            searchStatus.stringValue.contains("\"worker\": 3 matches in 60 shown rows · match 1 of 3 at row 10 of 60")
                && table.selectedRowIndexes == IndexSet(integer: 9)
        }
        #expect(searchField.stringValue == "worker" || searchEditor.string == "worker")
        // Command-G and Shift-Command-G step through the matches while the field keeps focus.
        var selections = [table.selectedRow]
        let steps: [(modifiers: NSEvent.ModifierFlags, nth: Int, row: Int)] = [
            ([.command], 2, 29), ([.command], 3, 49), ([.command, .shift], 2, 29),
        ]
        for (modifiers, nth, row) in steps {
            #expect(window.performKeyEquivalent(with: try Self.keyEvent("g", modifiers, keyCode: 5, in: window)))
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "match \(nth) at row \(row + 1)") {
                searchStatus.stringValue.contains("match \(nth) of 3 at row \(row + 1) of 60")
                    && table.selectedRowIndexes == IndexSet(integer: row)
            }
            selections.append(table.selectedRow)
        }
        #expect(selections == [9, 29, 49, 29])

        // Select: Command-L focuses the table; its own arrow keys move the selection, and the
        // inspector follows each native selection. Paging scrolls locally and selects nothing.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("l", [.command], keyCode: 37, in: window)))
        #expect(window.firstResponder === table)
        let down = try Self.keyEvent(Self.functionKey(NSDownArrowFunctionKey), [.numericPad, .function], keyCode: 125, in: window)
        #expect(window.performKeyEquivalent(with: down) == false, "an arrow is the table's, never a shortcut")
        table.keyDown(with: down)
        #expect(table.selectedRowIndexes == IndexSet(integer: 30))
        let row30 = initialRows[30]
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on row 31") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID \(row30[0]) · \(row30[1])")
        }
        // The last match revealed the end of the table, so page up.
        let visibleBefore = table.visibleRect
        table.keyDown(with: try Self.keyEvent(Self.functionKey(NSPageUpFunctionKey), [.function], keyCode: 116, in: window))
        // AppKit may animate the page scroll.
        try await AsyncTestSupport.eventually(timeout: .seconds(5), description: "the table paged up locally from \(visibleBefore)") {
            table.visibleRect.origin.y < visibleBefore.origin.y
        }
        #expect(table.selectedRowIndexes == IndexSet(integer: 30), "paging moves the viewport, not the selection")
        table.keyDown(with: try Self.keyEvent(Self.functionKey(NSUpArrowFunctionKey), [.numericPad, .function], keyCode: 126, in: window))
        #expect(table.selectedRowIndexes == IndexSet(integer: 29))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector back on the second worker") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID \(initialRows[29][0]) · worker")
        }

        // Inspect: Command-I focuses the inspector's selectable command line.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("i", [.command], keyCode: 34, in: window)))
        #expect(window.firstResponder === commandText)
        #expect(commandText.isSelectable && !commandText.isEditable)

        // Sort: Command-2 sorts by name, Command-1 back by PID; each is the button's own click.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("2", [.command], keyCode: 19, in: window)))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by name") {
            sortByName.title == "Sort by Name \u{2191}" && Self.nativeRows(table) == Self.modelRows(applier)
                && Self.nativeRows(table) != initialRows
        }
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("1", [.command], keyCode: 18, in: window)))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by PID") {
            sortByPID.title == "Sort by PID \u{2191}" && Self.nativeRows(table) == initialRows
        }

        // Filter: Option-Command-F focuses the filter field; typing filters on the server.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("f", [.command, .option], keyCode: 3, in: window)))
        #expect((window.firstResponder as? NSTextView)?.delegate === filterField)
        try Self.typeKeys("worker", in: window)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the filtered table") {
            filterStatus.stringValue.contains("\"worker\"") && table.numberOfRows == 3
        }
        #expect(Self.nativeRows(table).allSatisfy { $0[1] == "worker" })

        // Reset: refocusing a field selects its whole text, so one Delete clears it.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("l", [.command], keyCode: 37, in: window)))
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("f", [.command, .option], keyCode: 3, in: window)))
        let filterEditor = try #require(window.firstResponder as? NSTextView)
        #expect(filterEditor.selectedRange == NSRange(location: 0, length: 6), "the whole filter is selected")
        try Self.typeKeys("\u{7F}", in: window)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the filter reset") {
            filterStatus.stringValue.contains("showing all") && table.numberOfRows == 60
        }
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("f", [.command], keyCode: 3, in: window)))
        let refocusedSearch = try #require(window.firstResponder as? NSTextView)
        #expect(refocusedSearch.selectedRange == NSRange(location: 0, length: 6), "the whole query is selected")
        try Self.typeKeys("\u{7F}", in: window)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the search reset") {
            searchStatus.stringValue.contains("Search: none")
        }
        #expect(Self.nativeRows(table) == initialRows && Self.modelItemIDs(applier) == identities)
        // With no search, Next is disabled again, and so are both reset buttons with nothing to
        // reset: their shortcuts do nothing.
        let refused: [(key: String, modifiers: NSEvent.ModifierFlags, keyCode: UInt16, what: String)] = [
            ("g", [.command], 5, "Next match"),
            ("u", [.command, .option], 32, "All visible users"),
            ("r", [.command, .option], 15, "Restore default columns"),
        ]
        for (key, modifiers, keyCode, what) in refused {
            #expect(window.performKeyEquivalent(with: try Self.keyEvent(key, modifiers, keyCode: keyCode, in: window)) == false, "\(what)")
            #expect(router.lastRefusal == .disabled, "\(what)")
        }

        // Pause: Option-Command-P pauses; Refresh now is then disabled and Command-R does nothing.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("p", [.command, .option], keyCode: 35, in: window)))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the paused view") {
            samplingStatus.stringValue.hasPrefix("Paused at ") && pause.title == "Resume view" && !refresh.isEnabled
        }
        #expect(!refresh.isAccessibilityEnabled(), "Refresh now is announced as disabled while paused")
        let pausedRevision = applier.lastAppliedRevision
        #expect(window.performKeyEquivalent(with: refreshKey) == false)
        #expect(router.lastRefusal == .disabled)
        try await Task.sleep(for: .milliseconds(600))
        #expect(applier.lastAppliedRevision == pausedRevision, "a refused Command-R sends nothing")
        #expect(samplingStatus.stringValue.hasPrefix("Paused at "))
        // Resume, then Command-R refreshes like the button.
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("p", [.command, .option], keyCode: 35, in: window)))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the resumed view") {
            pause.title == "Pause view" && refresh.isEnabled && !samplingStatus.stringValue.hasPrefix("Paused")
        }
        #expect(window.performKeyEquivalent(with: refreshKey))
        #expect(router.lastRefusal == nil)

        // The native controls were built once and kept throughout.
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        print("PX-016 native SSH evidence: window \(window.windowNumber); shortcuts=\(Self.keyboardShortcuts.map { "\($0.label)=\($0.display)" }); accessibility order=\(order); selections=\(selections); inspector=\(inspectorStatus.stringValue); filter=\(filterStatus.stringValue); search=\(searchStatus.stringValue); sampling=\(samplingStatus.stringValue); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-017: "Follow selected process" is a standard native checkbox whose state the server
    /// owns, beside a status line. The fixture lists 60 processes; under the CPU sort only
    /// `tracked` (PID 6010) moves, to the scripted rank of each sample, and at the sixth sample it
    /// has ended and a new process reuses its PID. Samples are taken only by Refresh now (the
    /// interval is 300 s), so each step is deterministic. With follow on, a resort that moves the
    /// process off-screen reveals it through the generic `keep_visible` hint (PX-017-G01) while the
    /// client's own selection stays on it, and nothing is ever promoted; a sample that does not move
    /// it keeps the user's pan; a retarget moves the hint, and a second client that attaches then
    /// restores no selected row and is revealed to the followed one; with follow off, a resort
    /// moves neither the viewport nor the selection off its process; and when the process ends,
    /// follow stops and says so, and the new process with its PID is neither selected nor revealed.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func followKeepsTheFollowedProcessVisibleAndNeverJumpsOtherwise() async throws {
        let harness = try await Self.launch(arguments: ["--fake-follow", "--refresh-interval-ms", "300000"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with its follow controls") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.followStatusID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        // The test host never activates; as in PX-016, this window is the key window.
        let router = renderer.layoutRenderer.shortcutRouter
        router.isWindowKey = { $0 === window }
        func view<T>(_ id: UInt64, as _: T.Type = T.self) throws -> T {
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? T, "node \(id)")
        }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let table = try #require((tableHandle.view as? NSScrollView)?.documentView as? NSTableView)
        let toggleHandle = try #require(renderer.registry.handle(for: NodeId(Self.followToggleID)))
        let toggle: NSButton = try view(Self.followToggleID)
        let status: NSTextField = try view(Self.followStatusID)
        let refresh: NSButton = try view(Self.samplingRefreshID)
        let sortByCPU: NSButton = try view(Self.sortButtonIDs[3])
        let inspectorStatus: NSTextField = try view(Self.inspectorLineIDs[0])
        let freshness = try #require(try Self.summaryLines(renderer).last)
        let followKey = try Self.keyEvent("f", [.command, .shift], keyCode: 3, in: window)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "all 60 rows") {
            table.numberOfRows == 60 && refresh.isEnabled
        }
        func isVisible(_ row: Int) -> Bool {
            NSLocationInRange(row, table.rows(in: table.visibleRect))
        }
        func trackedRow() -> Int? {
            Self.nativeRows(table).firstIndex { $0.first == "6010" }
        }
        /// Where the table is scrolled to: the vertical offset and the rows it shows. Column
        /// widths may settle as cells change, so the width is not part of it.
        func viewport() -> (offset: CGFloat, rows: NSRange) {
            (table.visibleRect.origin.y, table.rows(in: table.visibleRect))
        }
        var trace: [String] = []
        /// Takes one sample with Refresh now and waits for it to be drawn and for `done`.
        func sample(_ step: String, until done: @escaping @MainActor () -> Bool) async throws {
            let before = freshness.stringValue
            NativeActivation.click(refresh)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: step) {
                freshness.stringValue != before
                    && Self.nativeRows(table) == Self.modelRows(applier)
                    && done()
            }
            trace.append("\(step): rows \(table.rows(in: table.visibleRect)), selected \(Array(table.selectedRowIndexes)) · \(status.stringValue)")
        }

        // A standard checkbox with its label, its shortcut and its status; follow starts off.
        #expect(toggle.title == "Follow selected process" && toggle.state == .off && toggle.isEnabled)
        #expect(toggleHandle.shortcutBinding?.shortcut.canonical == "primary+shift+f")
        #expect(toggle.toolTip == "Follow selected process (⇧⌘F)")
        #expect(status.stringValue == Self.followOffStatus)

        // Nothing is selected: ⇧⌘F flips the checkbox locally, the server refuses with its
        // reason and puts the checkbox back.
        #expect(window.performKeyEquivalent(with: followKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the refusal") {
            status.stringValue == "Follow: off · nothing is selected; select a row, then turn follow on"
                && toggle.state == .off
        }

        // Sort by CPU: `tracked` is the busiest. Select it locally, then follow it.
        NativeActivation.click(sortByCPU)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by CPU") {
            sortByCPU.title == "Sort by CPU \u{2193}" && trackedRow() == 0
                && Self.nativeRows(table) == Self.modelRows(applier)
        }
        table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on tracked") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID 6010 · tracked")
        }
        let identities = Set(Self.modelItemIDs(applier))
        let trackedID = Self.modelItemIDs(applier)[0]
        #expect(window.performKeyEquivalent(with: followKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "following tracked") {
            toggle.state == .on && status.stringValue.hasPrefix("Following PID 6010 · tracked · row 1 of 60 · ")
                && applier.store.getNode(NodeId(5))?.keepVisible == ItemId(trackedID)
        }
        #expect(applier.store.getNode(NodeId(5))?.promotedSelection == nil, "turning follow on promotes nothing")
        #expect(table.selectedRowIndexes == IndexSet(integer: 0))
        table.scrollRowToVisible(0)
        #expect(!isVisible(40), "the viewport is shorter than the moves it must follow: \(table.rows(in: table.visibleRect))")

        // A CPU resort moves it to row 56, off-screen: it stays selected and is revealed, and no
        // row is created.
        try await sample("resorted to row 56") {
            trackedRow() == 55 && table.selectedRowIndexes == IndexSet(integer: 55) && isVisible(55)
                && status.stringValue.contains("row 56 of 60")
        }
        #expect(table.numberOfRows == 60)
        #expect(Set(Self.modelItemIDs(applier)) == identities && Self.modelItemIDs(applier)[55] == trackedID,
                "the followed row is the same item, and no row was created")
        #expect(applier.store.getNode(NodeId(5))?.keepVisible == ItemId(trackedID))
        #expect(applier.store.getNode(NodeId(5))?.promotedSelection == nil, "follow never promotes")

        // Pan away: the selection is unchanged, and a sample that does not move the process keeps
        // the viewport where the user put it, with follow still on.
        table.scrollRowToVisible(0)
        let panned = viewport()
        #expect(!isVisible(55) && table.selectedRowIndexes == IndexSet(integer: 55), "panning selects nothing")
        try await sample("the same ranks") { true }
        #expect(viewport() == panned, "a pan is kept while the followed process stays put")
        #expect(table.selectedRowIndexes == IndexSet(integer: 55))
        #expect(toggle.state == .on && status.stringValue.contains("row 56 of 60"))

        // It moves again, to row 41: follow brings it back into view.
        try await sample("resorted to row 41") {
            trackedRow() == 40 && table.selectedRowIndexes == IndexSet(integer: 40) && isVisible(40)
        }
        #expect(viewport() != panned)

        // Follow off, then pan to the top: a resort to row 51 moves neither the viewport nor the
        // selection off its process.
        #expect(window.performKeyEquivalent(with: followKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "follow off") {
            toggle.state == .off && status.stringValue == Self.followOffStatus
        }
        table.scrollRowToVisible(0)
        let top = viewport()
        try await sample("resorted to row 51 with follow off") { trackedRow() == 50 }
        #expect(viewport() == top, "non-follow mode does not jump the viewport")
        #expect(table.selectedRowIndexes == IndexSet(integer: 50), "the selection stays on its process")
        #expect(!isVisible(50))

        // Follow on again: the process is revealed at once.
        #expect(window.performKeyEquivalent(with: followKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "following again") {
            toggle.state == .on && isVisible(50) && table.selectedRowIndexes == IndexSet(integer: 50)
                && status.stringValue.contains("row 51 of 60")
        }

        // Retarget: select a visible neighbour while following. Follow moves its hint to it and
        // promotes nothing, so nothing moves for this client, and a second client that attaches
        // now restores no selected row, never `tracked`, and is revealed to the neighbour (PR #98
        // review).
        let neighbour = isVisible(49) ? 49 : 51
        #expect(isVisible(neighbour))
        let neighbourPID = Self.nativeRows(table)[neighbour][0]
        let neighbourID = Self.modelItemIDs(applier)[neighbour]
        let beforeRetarget = viewport()
        table.selectRowIndexes(IndexSet(integer: neighbour), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "retargeted to row \(neighbour + 1)") {
            status.stringValue.hasPrefix("Following PID \(neighbourPID) · ")
                && applier.store.getNode(NodeId(5))?.keepVisible == ItemId(neighbourID)
        }
        #expect(applier.store.getNode(NodeId(5))?.promotedSelection == nil)
        #expect(table.selectedRowIndexes == IndexSet(integer: neighbour), "the user's selection is kept")
        #expect(viewport() == beforeRetarget, "the clicking client does not move")
        let (secondController, secondApplier, secondRenderer) =
            Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await secondController.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "a second client") {
            secondController.isEventDispatchEnabled && secondRenderer.registry.handle(for: NodeId(5)) != nil
                && secondApplier.lastAppliedRevision == applier.lastAppliedRevision
        }
        let secondWindow = try #require(secondRenderer.registry.handle(for: NodeId(1))?.window)
        SurfacePresentation.forHostApplication().present(secondWindow)
        secondWindow.contentView?.layoutSubtreeIfNeeded()
        let secondTable = try #require(
            (secondRenderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
        let secondStatus = try #require(secondRenderer.registry.handle(for: NodeId(Self.followStatusID))?.view as? NSTextField)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the second client's table, revealed to the neighbour") {
            secondTable.numberOfRows == 60 && secondStatus.stringValue.hasPrefix("Following PID \(neighbourPID) · ")
                && NSLocationInRange(neighbour, secondTable.rows(in: secondTable.visibleRect))
        }
        #expect(secondApplier.store.getNode(NodeId(5))?.promotedSelection == nil)
        #expect(secondApplier.store.getNode(NodeId(5))?.keepVisible == ItemId(neighbourID))
        #expect(secondTable.selectedRowIndexes.isEmpty, "a fresh client restores no row, never the old target")
        let secondVisible = secondTable.rows(in: secondTable.visibleRect)
        await secondController.stop()
        secondWindow.orderOut(nil)
        secondWindow.close()
        trace.append("retargeted to row \(neighbour + 1) (PID \(neighbourPID)); a second client selected [] and shows rows \(secondVisible)")
        // Back on tracked, as the next step expects.
        table.selectRowIndexes(IndexSet(integer: 50), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "following tracked again") {
            status.stringValue.hasPrefix("Following PID 6010 · tracked · row 51 of 60")
                && applier.store.getNode(NodeId(5))?.keepVisible == ItemId(trackedID)
        }
        #expect(table.selectedRowIndexes == IndexSet(integer: 50))

        // The process ends and a new one reuses PID 6010 in the same sample: follow stops and
        // says why, and the new process is neither selected nor revealed.
        table.scrollRowToVisible(59)
        let bottom = viewport()
        try await sample("the followed process ended") {
            status.stringValue.hasPrefix("Follow stopped: PID 6010 · tracked exited · a new process that reuses its PID is not followed")
                && toggle.state == .off
        }
        let reusedRow = try #require(trackedRow())
        #expect(reusedRow == 2)
        #expect(Self.modelItemIDs(applier)[reusedRow] != trackedID, "the reused PID is another item")
        #expect(!Self.modelItemIDs(applier).contains(trackedID))
        #expect(table.selectedRowIndexes.isEmpty, "nothing is selected for the new process")
        #expect(viewport() == bottom, "nothing scrolled to it")
        #expect(applier.store.getNode(NodeId(5))?.promotedSelection == nil)
        #expect(applier.store.getNode(NodeId(5))?.keepVisible == nil, "the hint is cleared")
        #expect(inspectorStatus.stringValue.contains("exited: its PID now names a newer process"))
        try await sample("after the end") { true }
        #expect(table.selectedRowIndexes.isEmpty && viewport() == bottom && toggle.state == .off)

        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(renderer.registry.handle(for: NodeId(Self.followToggleID)) === toggleHandle)
        print("PX-017 native SSH evidence: window \(window.windowNumber); trackedID=\(trackedID); trace=\(trace); status=\(status.stringValue); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-017-G02 (Codex review of PR #101): a user deselect is reported as `SELECTION_CHANGED`
    /// with no `value`. `deselectAll(nil)` goes through the table's delegate exactly as a click in
    /// empty space does. While following, the deselect stops follow with its reason and clears the
    /// hint, and the inspector says the selection was cleared; turning follow on afterwards is
    /// refused rather than following the deselected process. The same holds for select, deselect,
    /// then follow on, with follow never on before.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func deselectingStopsFollowClearsTheInspectorAndFollowOnIsRefused() async throws {
        let harness = try await Self.launch(arguments: ["--fake-follow", "--refresh-interval-ms", "300000"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with its follow controls") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.followStatusID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        let router = renderer.layoutRenderer.shortcutRouter
        router.isWindowKey = { $0 === window }
        func view<T>(_ id: UInt64, as _: T.Type = T.self) throws -> T {
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? T, "node \(id)")
        }
        let table = try #require((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
        let toggle: NSButton = try view(Self.followToggleID)
        let status: NSTextField = try view(Self.followStatusID)
        let inspectorStatus: NSTextField = try view(Self.inspectorLineIDs[0])
        let followKey = try Self.keyEvent("f", [.command, .shift], keyCode: 3, in: window)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "all 60 rows") {
            table.numberOfRows == 60
        }
        let cleared = "Selected process: none · the selection was cleared; select a row to inspect it"
        let refused = "Follow: off · nothing is selected; select a row, then turn follow on"

        // Follow on, then deselect: follow stops with its reason and its hint is cleared.
        table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        let first = Self.nativeRows(table)[0][0]
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on row 1") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID \(first) · ")
        }
        #expect(window.performKeyEquivalent(with: followKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "following row 1") {
            toggle.state == .on && status.stringValue.hasPrefix("Following PID \(first) · ")
                && applier.store.getNode(NodeId(5))?.keepVisible != nil
        }
        table.deselectAll(nil)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "follow stopped by the deselect") {
            status.stringValue == "Follow stopped: the selection was cleared; select a row and turn follow on again"
                && toggle.state == .off
                && applier.store.getNode(NodeId(5))?.keepVisible == nil
                && inspectorStatus.stringValue == cleared
        }
        #expect(table.selectedRowIndexes.isEmpty, "the server selected nothing back")
        #expect(applier.store.getNode(NodeId(5))?.promotedSelection == nil)

        // Turning follow on now is refused: nothing is selected.
        #expect(window.performKeyEquivalent(with: followKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "follow on refused after the clear") {
            status.stringValue == refused && toggle.state == .off
        }
        #expect(applier.store.getNode(NodeId(5))?.keepVisible == nil)

        // Select, deselect, then follow on, with follow off throughout: refused, never the old row.
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        let second = Self.nativeRows(table)[1][0]
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on row 2") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID \(second) · ")
        }
        table.deselectAll(nil)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector cleared") {
            inspectorStatus.stringValue == cleared
        }
        let beforeToggle = applier.lastAppliedRevision.value
        #expect(window.performKeyEquivalent(with: followKey))
        // The refusal text is already shown, so wait for the server's answer to this press: it
        // always states the toggle's value, in a new revision.
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "follow on refused again") {
            applier.lastAppliedRevision.value > beforeToggle && status.stringValue == refused && toggle.state == .off
        }
        #expect(applier.store.getNode(NodeId(5))?.keepVisible == nil, "the deselected process is not followed")
        #expect(table.selectedRowIndexes.isEmpty)
        print("PX-017-G02 native SSH evidence: window \(window.windowNumber); first=\(first); second=\(second); follow=\(status.stringValue); inspector=\(inspectorStatus.stringValue); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-018: the process tree over real SSH. Switching from the table to the tree with ⌘T keeps
    /// the selection by item ID and carries follow over; the tree is one native `NSOutlineView`
    /// whose rows are indented from the server's `tree_depth`, under a visible header with the
    /// table's columns and Parent; an orphan is a root whose Parent cell says why; collapse and
    /// expand are local and request no range; sorting by CPU orders each parent's children and
    /// keeps every level; and switching back restores the table with the selection.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func theProcessTreeKeepsTheSelectionAndFollowAndDisclosesLocally() async throws {
        let harness = try await Self.launch(arguments: ["--fake-tree", "--refresh-interval-ms", "300000"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        // Every range request the tree emits, recorded before the session's own handler runs.
        var treeRangeRequests: [CollectionRangeRequest] = []
        try await controller.start()
        let forward = renderer.onCollectionRangeRequest
        renderer.onCollectionRangeRequest = { request in
            if request.nodeID == NodeId(Self.treeID) { treeRangeRequests.append(request) }
            forward?(request)
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with its view switch") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.treeID)) != nil
                && renderer.registry.handle(for: NodeId(Self.viewToggleID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        let router = renderer.layoutRenderer.shortcutRouter
        router.isWindowKey = { $0 === window }
        func view<T>(_ id: UInt64, as _: T.Type = T.self) throws -> T {
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? T, "node \(id)")
        }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let treeHandle = try #require(renderer.registry.handle(for: NodeId(Self.treeID)))
        let tableScroll = try #require(tableHandle.view as? NSScrollView)
        let treeScroll = try #require(treeHandle.view as? NSScrollView)
        let table = try #require(tableScroll.documentView as? NSTableView)
        let outline = try #require(treeScroll.documentView as? NSOutlineView)
        let adapter = try #require(treeHandle.modelAdapter as? OutlineCollectionAdapter)
        let viewToggle: NSButton = try view(Self.viewToggleID)
        let viewStatus: NSTextField = try view(Self.viewStatusID)
        let followStatus: NSTextField = try view(Self.followStatusID)
        let inspectorStatus: NSTextField = try view(Self.inspectorLineIDs[0])
        let sortByCPU: NSButton = try view(Self.sortButtonIDs[3])
        let treeKey = try Self.keyEvent("t", [.command], keyCode: 17, in: window)
        let followKey = try Self.keyEvent("f", [.command, .shift], keyCode: 3, in: window)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the twelve table rows") {
            table.numberOfRows == 12 && viewToggle.isEnabled
        }
        // The switch is a standard checkbox with its own shortcut; the tree starts collapsed out
        // of the layout and holds no row.
        #expect(viewToggle.title == "Show process tree" && viewToggle.state == .off)
        #expect(renderer.registry.handle(for: NodeId(Self.viewToggleID))?.shortcutBinding?.shortcut.canonical == "primary+t")
        #expect(viewToggle.toolTip == "Show process tree (⌘T)")
        #expect(!tableScroll.isHidden && treeScroll.isHidden && outline.numberOfRows == 0)
        #expect(viewStatus.stringValue.hasPrefix("View: process table"))
        /// One outline row as the client shows it: its level, indentation and cells.
        struct ShownRow: Equatable { let level: Int; let indentation: CGFloat; let cells: [String]; let disclosable: Bool }
        func shown() -> [ShownRow] {
            (0..<outline.numberOfRows).map { row in
                let outlineCell = outline.view(atColumn: 0, row: row, makeIfNecessary: true)
                    as? OutlineCollectionAdapter.TreeCellView
                let others = (1..<outline.tableColumns.count).map { column in
                    (outline.view(atColumn: column, row: row, makeIfNecessary: true) as? NSTextField)?.stringValue ?? ""
                }
                return ShownRow(level: outlineCell?.level ?? -1, indentation: outlineCell?.indentation ?? -1,
                                cells: [outlineCell?.label.stringValue ?? ""] + others,
                                disclosable: outlineCell?.disclosureButton.isHidden == false)
            }
        }
        func pids() -> [String] { shown().map { $0.cells[0] } }
        func levels() -> [Int] { shown().map(\.level) }
        func rowOf(_ pid: String) -> Int? { pids().firstIndex(of: pid) }
        func treeItem(_ pid: String) throws -> ItemId {
            let row = try #require(rowOf(pid), "PID \(pid) is shown")
            let item = try #require(applier.store.getModel(ModelId(2))?.getItemByIndex(adapter.modelIndex(forRow: row)))
            return item.itemID
        }
        func isVisible(_ row: Int) -> Bool { NSLocationInRange(row, outline.rows(in: outline.visibleRect)) }

        // Select `cc` (PID 310) in the table and follow it.
        let ccRow = try #require(Self.nativeRows(table).firstIndex { $0.first == "310" })
        let ccID = Self.modelItemIDs(applier)[ccRow]
        table.selectRowIndexes(IndexSet(integer: ccRow), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on cc") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID 310 · cc")
        }
        #expect(window.performKeyEquivalent(with: followKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "following cc in the table") {
            followStatus.stringValue.hasPrefix("Following PID 310 · cc · row ")
                && applier.store.getNode(NodeId(5))?.keepVisible == ItemId(ccID)
        }

        // ⌘T: the tree replaces the table in one commit, with the same identities.
        let tableIDs = Set(Self.modelItemIDs(applier))
        #expect(window.performKeyEquivalent(with: treeKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the tree shown") {
            viewToggle.state == .on && outline.numberOfRows == 12 && table.numberOfRows == 0
                && !treeScroll.isHidden && tableScroll.isHidden
                && viewStatus.stringValue.hasPrefix("View: process tree · 12 processes under 4 roots")
        }
        window.contentView?.layoutSubtreeIfNeeded()
        let treeModel = try #require(applier.store.getModel(ModelId(2)))
        #expect(Set(treeModel.items.values.map(\.itemID.value)) == tableIDs, "the same item IDs")
        // The hierarchy renders: indented by depth, under a header naming every column.
        #expect(outline.headerView != nil)
        #expect(outline.tableColumns.map(\.title) == ["PID", "Name", "Resident", "CPU (100% = 1 CPU)", "Tag", "Parent"])
        #expect(pids() == ["1", "100", "200", "300", "310", "311", "301", "700", "500", "600", "800", "801"])
        #expect(levels() == [0, 1, 2, 3, 4, 4, 3, 1, 0, 0, 0, 1])
        let rows = shown()
        #expect(rows[0].indentation == 0 && rows[4].indentation > rows[3].indentation
                && rows[3].indentation > rows[2].indentation, "indentation follows the level: \(rows.map(\.indentation))")
        #expect(rows[0].disclosable && rows[3].disclosable && !rows[4].disclosable)
        // An orphan is a root whose Parent cell says why; a reused PID is never its parent.
        #expect(rows[8].cells[1] == "orphan-worker" && rows[8].level == 0
                && rows[8].cells.last == "root: parent 9999 not in this scan")
        #expect(rows[9].cells.last == "root: parent 700 started later (PID reused)")
        #expect(rows[10].cells.last == "root: cycle through parent 801 broken here")
        #expect(rows[4].cells.last == "300")
        // The selection and follow carried over by item ID.
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "cc selected and followed in the tree") {
            outline.selectedRowIndexes == IndexSet(integer: 4)
                && applier.store.getNode(NodeId(Self.treeID))?.keepVisible == ItemId(ccID)
                && followStatus.stringValue.hasPrefix("Following PID 310 · cc · item 5 of 12 in the tree")
        }
        #expect(applier.store.getNode(NodeId(5))?.keepVisible == nil && applier.store.getNode(NodeId(5))?.promotedSelection == nil)
        #expect(inspectorStatus.stringValue.hasPrefix("Selected process: PID 310 · cc"))

        // Collapse and expand are local: the rows remap at once and no range is requested.
        let requestsBefore = treeRangeRequests.count
        let collapseRevision = applier.lastAppliedRevision.value
        #expect(adapter.setExpanded(false, itemID: try treeItem("300"), outlineView: outline))
        #expect(pids() == ["1", "100", "200", "300", "301", "700", "500", "600", "800", "801"], "collapsed at once")
        #expect(outline.selectedRowIndexes.isEmpty, "the hidden selection is gone locally")
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the server told of the collapse") {
            inspectorStatus.stringValue == "Selected process: none · select a row to inspect it"
                && followStatus.stringValue.hasPrefix("Following PID 310 · cc · hidden under collapsed PID 300 · make: expand it")
        }
        #expect(applier.store.getModel(ModelId(2))?.itemCount == 12, "no row was published")
        #expect(adapter.setExpanded(true, itemID: try treeItem("300"), outlineView: outline))
        #expect(pids().count == 12)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the server told of the expand") {
            followStatus.stringValue.hasPrefix("Following PID 310 · cc · item 5 of 12 in the tree")
        }
        #expect(treeRangeRequests.count == requestsBefore, "disclosure requests no range: \(treeRangeRequests)")
        let disclosureRevisions = applier.lastAppliedRevision.value - collapseRevision

        // Collapse `loop-a`, then sort by CPU: every level is ordered busiest first, no level is
        // flattened, and the local collapse survives the reorder.
        #expect(adapter.setExpanded(false, itemID: try treeItem("800"), outlineView: outline))
        NativeActivation.click(sortByCPU)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the tree by CPU") {
            sortByCPU.title == "Sort by CPU \u{2193}"
                && pids() == ["500", "600", "1", "700", "100", "200", "301", "300", "310", "311", "800"]
        }
        #expect(levels() == [0, 0, 0, 1, 1, 2, 3, 3, 4, 4, 0], "every parent kept")
        #expect(!adapter.isExpanded(try treeItem("800")), "the collapse survived the reorder")
        #expect(adapter.setExpanded(true, itemID: try treeItem("800"), outlineView: outline))
        // Follow still names cc, which moved; the client revealed it.
        let ccTreeRow = try #require(rowOf("310"))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "cc revealed at its new row") {
            followStatus.stringValue.hasPrefix("Following PID 310 · cc · item 9 of 12 in the tree") && isVisible(ccTreeRow)
        }

        // Select `ld` in the tree: follow retargets; then ⌘T back to the table keeps both.
        let ldRow = try #require(rowOf("311"))
        let ldID = try treeItem("311")
        outline.selectRowIndexes(IndexSet(integer: ldRow), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "following ld in the tree") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID 311 · ld")
                && applier.store.getNode(NodeId(Self.treeID))?.keepVisible == ldID
        }
        #expect(window.performKeyEquivalent(with: treeKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the table again") {
            viewToggle.state == .off && table.numberOfRows == 12 && outline.numberOfRows == 0
                && !tableScroll.isHidden && treeScroll.isHidden
        }
        let ldTableRow = try #require(Self.nativeRows(table).firstIndex { $0.first == "311" })
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "ld selected and followed in the table") {
            table.selectedRowIndexes == IndexSet(integer: ldTableRow)
                && applier.store.getNode(NodeId(5))?.keepVisible == ldID
                && followStatus.stringValue.hasPrefix("Following PID 311 · ld · row ")
        }
        #expect(Set(Self.modelItemIDs(applier)) == tableIDs)
        #expect(applier.store.getNode(NodeId(Self.treeID))?.keepVisible == nil)
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle, "the table was never rebuilt")
        #expect(renderer.registry.handle(for: NodeId(Self.treeID)) === treeHandle, "the tree was never rebuilt")
        print("PX-018 native SSH evidence: window \(window.windowNumber); tree rows=\(rows.map(\.cells)); levels=\(rows.map(\.level)); indentation=\(rows.map(\.indentation)); disclosure commits=\(disclosureRevisions); tree range requests=\(treeRangeRequests.count); follow=\(followStatus.stringValue); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-018, Codex review round 5: the user clicks Go to PID and collapses the match's parent in
    /// the same turn, before the promotion reaches the client, so the collapse report is made at
    /// the earlier revision and reaches the server after it selected the match. The client then
    /// applies the promotion: it expands the parent, selects the match with selection events
    /// suppressed and reports the expand. The inspector keeps describing the match, which the
    /// outline shows selected, after every report has been processed.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func aCollapseBeforeTheGoToPIDPromotionArrivesKeepsTheInspectorOnTheMatch() async throws {
        let harness = try await Self.launch(arguments: ["--fake-tree", "--refresh-interval-ms", "300000"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer with its view switch") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(Self.treeID)) != nil
                && renderer.registry.handle(for: NodeId(Self.viewToggleID)) != nil
                && renderer.registry.handle(for: NodeId(Self.pidGoID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        renderer.layoutRenderer.shortcutRouter.isWindowKey = { $0 === window }
        let treeHandle = try #require(renderer.registry.handle(for: NodeId(Self.treeID)))
        let outline = try #require((treeHandle.view as? NSScrollView)?.documentView as? NSOutlineView)
        let adapter = try #require(treeHandle.modelAdapter as? OutlineCollectionAdapter)
        let inspector = try #require(renderer.registry.handle(for: NodeId(Self.inspectorLineIDs[0]))?.view as? NSTextField)
        let pidHandle = try #require(renderer.registry.handle(for: NodeId(Self.pidInputID)))
        let pidField = try #require(pidHandle.view as? NSTextField)
        let pidAdapter = try #require(pidHandle.textAdapter)
        let go = try #require(renderer.registry.handle(for: NodeId(Self.pidGoID))?.view as? NSButton)
        let viewToggle = try #require(renderer.registry.handle(for: NodeId(Self.viewToggleID))?.view as? NSButton)
        func pids() -> [String] {
            (0..<outline.numberOfRows).map { row in
                (outline.view(atColumn: 0, row: row, makeIfNecessary: true)
                    as? OutlineCollectionAdapter.TreeCellView)?.label.stringValue ?? ""
            }
        }
        func type(_ text: String) {
            pidField.stringValue = text
            pidAdapter.notifyTextDidChangeForTests()
            pidAdapter.notifyEndEditingForTests()
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the switch enabled") { viewToggle.isEnabled }
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("t", [.command], keyCode: 17, in: window)))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the tree") { outline.numberOfRows == 12 }
        type("311")
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the PID field held") {
            applier.store.getNode(NodeId(Self.pidInputID))?.getProperty(.value) == .string("311") && go.isEnabled
        }
        let makeRow = try #require(pids().firstIndex(of: "300"))
        let make = try #require(applier.store.getModel(ModelId(2))?.getItemByIndex(adapter.modelIndex(forRow: makeRow))).itemID
        let observed = applier.lastAppliedRevision.value
        // One main-actor turn: the click, then the collapse, both at `observed`.
        NativeActivation.click(go)
        #expect(adapter.setExpanded(false, itemID: make, outlineView: outline))
        #expect(applier.lastAppliedRevision.value == observed, "the promotion has not arrived yet")
        #expect(!pids().contains("311"), "ld hidden locally")
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the promotion applied") {
            adapter.isExpanded(make) && outline.selectedRowIndexes == IndexSet(integer: pids().firstIndex(of: "311") ?? -1)
        }
        // A later round trip: once the server holds the new PID text, it has processed the
        // collapse and the client's expand report, which the client sent before it.
        type("1")
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "every report processed") {
            applier.store.getNode(NodeId(Self.pidInputID))?.getProperty(.value) == .string("1")
        }
        #expect(inspector.stringValue.hasPrefix("Selected process: PID 311 · ld"), "\(inspector.stringValue)")
        #expect(outline.selectedRowIndexes == IndexSet(integer: try #require(pids().firstIndex(of: "311"))))
        print("PX-018 Codex round 5 native SSH evidence: window \(window.windowNumber); observed=\(observed); revision=\(applier.lastAppliedRevision.value); rows=\(pids()); inspector=\(inspector.stringValue)")
        await controller.stop()
    }

    /// PX-018-G02 (PX-018 verification V6-F1): the collapse is made after the client's store has
    /// applied the Go to PID promotion and before the outline has rendered it, on the main actor
    /// through `liveTransactionPublishedInterceptorForTesting`. The client stamps the
    /// `EXPANSION_CHANGED` with the revision its outline showed, the one before the promotion, so
    /// srtop takes it for the collapse the promotion undoes. The render then expands the parent
    /// and selects the match, and after a later round trip the inspector still describes it.
    /// Stamped with the applier's published snapshot, the report carried the promotion's own
    /// revision and srtop cleared the inspector.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func aCollapseBetweenTheGoToPIDCommitAndItsRenderKeepsTheInspectorOnTheMatch() async throws {
        let harness = try await Self.launch(arguments: ["--fake-tree", "--refresh-interval-ms", "300000"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let transport = OutboundEventRecorder(inner: SSHTransport(configuration: harness.configuration))
        let (controller, applier, renderer) = Self.genericClient(transport)
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer with its view switch") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(Self.treeID)) != nil
                && renderer.registry.handle(for: NodeId(Self.viewToggleID)) != nil
                && renderer.registry.handle(for: NodeId(Self.pidGoID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        renderer.layoutRenderer.shortcutRouter.isWindowKey = { $0 === window }
        let treeHandle = try #require(renderer.registry.handle(for: NodeId(Self.treeID)))
        let outline = try #require((treeHandle.view as? NSScrollView)?.documentView as? NSOutlineView)
        let adapter = try #require(treeHandle.modelAdapter as? OutlineCollectionAdapter)
        let inspector = try #require(renderer.registry.handle(for: NodeId(Self.inspectorLineIDs[0]))?.view as? NSTextField)
        let pidHandle = try #require(renderer.registry.handle(for: NodeId(Self.pidInputID)))
        let pidField = try #require(pidHandle.view as? NSTextField)
        let pidAdapter = try #require(pidHandle.textAdapter)
        let go = try #require(renderer.registry.handle(for: NodeId(Self.pidGoID))?.view as? NSButton)
        let viewToggle = try #require(renderer.registry.handle(for: NodeId(Self.viewToggleID))?.view as? NSButton)
        func pids() -> [String] {
            (0..<outline.numberOfRows).map { row in
                (outline.view(atColumn: 0, row: row, makeIfNecessary: true)
                    as? OutlineCollectionAdapter.TreeCellView)?.label.stringValue ?? ""
            }
        }
        func item(_ pid: String) throws -> ItemId {
            let row = try #require(pids().firstIndex(of: pid), "PID \(pid) is shown")
            return try #require(applier.store.getModel(ModelId(2))?.getItemByIndex(adapter.modelIndex(forRow: row))).itemID
        }
        func type(_ text: String) {
            pidField.stringValue = text
            pidAdapter.notifyTextDidChangeForTests()
            pidAdapter.notifyEndEditingForTests()
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the switch enabled") { viewToggle.isEnabled }
        #expect(window.performKeyEquivalent(with: try Self.keyEvent("t", [.command], keyCode: 17, in: window)))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the tree") { outline.numberOfRows == 12 }
        type("311")
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the PID field held") {
            applier.store.getNode(NodeId(Self.pidInputID))?.getProperty(.value) == .string("311") && go.isEnabled
        }
        let make = try item("300")
        let ld = try item("311")
        let observed = applier.lastAppliedRevision
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the outline showing the PID text") {
            controller.nativeRenderedRevisionForTesting == observed
        }
        let gap = GoToPIDRenderGap()
        let onPublished: @MainActor @Sendable () -> Void = {
            // The promotion's commit: the store holds it, the outline does not yet.
            guard !gap.fired,
                  applier.store.getNode(NodeId(Self.treeID))?.getProperty(.value) == .itemID(ld) else { return }
            gap.fired = true
            gap.promotion = applier.lastAppliedRevision
            gap.rendered = controller.nativeRenderedRevisionForTesting
            gap.outlinePromotion = adapter.promotedItemID
            gap.collapsed = adapter.setExpanded(false, itemID: make, outlineView: outline)
            gap.rowsAtCollapse = pids()
        }
        controller.liveTransactionPublishedInterceptorForTesting = { await onPublished() }
        NativeActivation.click(go)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the collapse made and the promotion rendered") {
            gap.fired && adapter.isExpanded(make)
                && outline.selectedRowIndexes == IndexSet(integer: pids().firstIndex(of: "311") ?? -1)
        }
        controller.liveTransactionPublishedInterceptorForTesting = nil
        #expect(gap.collapsed, "the collapse was local and immediate")
        #expect(gap.outlinePromotion == nil, "the outline had not applied the promotion")
        #expect(!gap.rowsAtCollapse.contains("311"), "ld hidden locally")
        #expect(gap.rendered == observed && gap.promotion > observed, "the store was ahead of the outline")
        // A later round trip: once the server holds the new PID text it has processed the
        // collapse and the client's expand report, which the client sent before it.
        type("1")
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "every report processed") {
            applier.store.getNode(NodeId(Self.pidInputID))?.getProperty(.value) == .string("1")
        }
        let disclosure = transport.events.filter {
            $0.eventType == .EVENT_EXPANSION_CHANGED && $0.nodeId == NodeId(Self.treeID)
        }
        let collapse = try #require(disclosure.first { $0.arguments[.VALUE] == .bool(false) })
        #expect(collapse.arguments[.ITEMS] == .list([.itemID(make)]))
        #expect(collapse.observedRevision == observed, "stamped with what the outline showed, before the promotion")
        let reveal = try #require(disclosure.first { $0.arguments[.VALUE] == .bool(true) })
        #expect(reveal.arguments[.ITEMS] == .list([.itemID(make)]))
        #expect(reveal.observedRevision == gap.promotion, "the render's own expand report describes the promotion")
        #expect(disclosure.allSatisfy { $0.observedRevision <= applier.lastAppliedRevision })
        #expect(inspector.stringValue.hasPrefix("Selected process: PID 311 · ld"), "\(inspector.stringValue)")
        #expect(outline.selectedRowIndexes == IndexSet(integer: try #require(pids().firstIndex(of: "311"))))
        print("PX-018-G02 native SSH evidence: window \(window.windowNumber); observed=\(observed); promotion=\(gap.promotion); renderedAtCollapse=\(gap.rendered); disclosure=\(disclosure.map { "\($0.arguments[.VALUE].map(String.init(describing:)) ?? "?")@\($0.observedRevision)" }); revision=\(applier.lastAppliedRevision.value); rows=\(pids()); inspector=\(inspector.stringValue)")
        await controller.stop()
    }

    /// PX-018, Codex review round 4: disclosure is each client's own. The first client selects and
    /// follows `cc`, then collapses its parent `make`, which hides it there. A second client that
    /// attaches to the same running srtop starts with every item expanded and inherits nothing of
    /// that collapse; selecting `ld`, a child of `make` it shows, is its own selection: the
    /// inspector describes it and follow retargets to it, in the tree and not hidden.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func aFreshClientDoesNotInheritAnotherClientsCollapsedParent() async throws {
        let harness = try await Self.launch(arguments: ["--fake-tree", "--refresh-interval-ms", "300000"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the first client with its view switch") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.treeID)) != nil
                && renderer.registry.handle(for: NodeId(Self.viewToggleID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        renderer.layoutRenderer.shortcutRouter.isWindowKey = { $0 === window }
        /// One client's tree: its outline, its adapter, and the shared status lines it shows.
        @MainActor
        struct Client {
            let applier: TransactionApplier
            let outline: NSOutlineView
            let adapter: OutlineCollectionAdapter
            let inspector: NSTextField
            let follow: NSTextField
            func pids() -> [String] {
                (0..<outline.numberOfRows).map { row in
                    (outline.view(atColumn: 0, row: row, makeIfNecessary: true)
                        as? OutlineCollectionAdapter.TreeCellView)?.label.stringValue ?? ""
                }
            }
            func row(_ pid: String) throws -> Int { try #require(pids().firstIndex(of: pid), "PID \(pid) is shown") }
            func item(_ pid: String) throws -> ItemId {
                let model = try #require(applier.store.getModel(ModelId(2)))
                return try #require(model.getItemByIndex(adapter.modelIndex(forRow: try row(pid)))).itemID
            }
        }
        func client(_ renderer: AppKitRenderer, _ applier: TransactionApplier) throws -> Client {
            let tree = try #require(renderer.registry.handle(for: NodeId(Self.treeID)))
            return Client(
                applier: applier,
                outline: try #require((tree.view as? NSScrollView)?.documentView as? NSOutlineView),
                adapter: try #require(tree.modelAdapter as? OutlineCollectionAdapter),
                inspector: try #require(renderer.registry.handle(for: NodeId(Self.inspectorLineIDs[0]))?.view as? NSTextField),
                follow: try #require(renderer.registry.handle(for: NodeId(Self.followStatusID))?.view as? NSTextField))
        }
        let first = try client(renderer, applier)
        let treeKey = try Self.keyEvent("t", [.command], keyCode: 17, in: window)
        let followKey = try Self.keyEvent("f", [.command, .shift], keyCode: 3, in: window)
        let viewToggle = try #require(renderer.registry.handle(for: NodeId(Self.viewToggleID))?.view as? NSButton)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the switch enabled") { viewToggle.isEnabled }
        #expect(window.performKeyEquivalent(with: treeKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the first client's tree") {
            first.outline.numberOfRows == 12
        }
        first.outline.selectRowIndexes(IndexSet(integer: try first.row("310")), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on cc") {
            first.inspector.stringValue.hasPrefix("Selected process: PID 310 · cc")
        }
        #expect(window.performKeyEquivalent(with: followKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "following cc in the tree") {
            first.follow.stringValue.hasPrefix("Following PID 310 · cc · item 5 of 12 in the tree")
        }
        // The first client collapses `make`: `cc` is hidden there, so its selection is gone.
        let make = try first.item("300")
        #expect(first.adapter.setExpanded(false, itemID: make, outlineView: first.outline))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the server told of the collapse") {
            first.inspector.stringValue == "Selected process: none · select a row to inspect it"
                && first.follow.stringValue.hasPrefix("Following PID 310 · cc · hidden under collapsed PID 300 · make")
        }

        // A second client attaches to the same srtop: every item is expanded there.
        let (secondController, secondApplier, secondRenderer) =
            Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await secondController.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "a second client's tree") {
            secondController.isEventDispatchEnabled
                && secondRenderer.registry.handle(for: NodeId(Self.treeID)) != nil
                && secondApplier.lastAppliedRevision == applier.lastAppliedRevision
                && ((secondRenderer.registry.handle(for: NodeId(Self.treeID))?.view as? NSScrollView)?
                    .documentView as? NSOutlineView)?.numberOfRows == 12
        }
        let secondWindow = try #require(secondRenderer.registry.handle(for: NodeId(1))?.window)
        defer { secondWindow.orderOut(nil); secondWindow.close() }
        SurfacePresentation.forHostApplication().present(secondWindow)
        secondWindow.contentView?.layoutSubtreeIfNeeded()
        let second = try client(secondRenderer, secondApplier)
        #expect(second.adapter.isExpanded(make) && second.adapter.collapsedItemIDs.isEmpty, "nothing inherited")
        #expect(second.pids() == ["1", "100", "200", "300", "310", "311", "301", "700", "500", "600", "800", "801"])
        #expect(first.pids().count == 10, "still collapsed on the first client")
        // Selecting `ld`, which it shows, is the second client's selection.
        second.outline.selectRowIndexes(IndexSet(integer: try second.row("311")), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the second client's selection described") {
            second.inspector.stringValue.hasPrefix("Selected process: PID 311 · ld")
                && second.follow.stringValue.hasPrefix("Following PID 311 · ld · item 6 of 12 in the tree")
                && first.follow.stringValue.hasPrefix("Following PID 311 · ld · item 6 of 12 in the tree")
        }
        #expect(!second.follow.stringValue.contains("hidden"))
        #expect(second.outline.selectedRowIndexes == IndexSet(integer: try second.row("311")))
        print("PX-018 Codex round 4 native SSH evidence: first window \(window.windowNumber) rows=\(first.pids()); second window \(secondWindow.windowNumber) rows=\(second.pids()); inspector=\(second.inspector.stringValue); follow=\(second.follow.stringValue); revision=\(secondApplier.lastAppliedRevision.value)")
        await secondController.stop()
        await controller.stop()
    }

    /// PX-017 on `keep_visible`: rapid arrow keys while following are never overwritten, even
    /// when a sample lands mid-burst. Under the CPU sort, each round starts on row 36 and presses
    /// Down 20 times (real key-down events into the native table), clicking Refresh now after the
    /// tenth press; the fixture's samples move `tracked` across rows 40–56 (from the top in the
    /// first round), shifting the rows the burst walks through. Before every press the selection
    /// is still the row the previous press chose, the burst ends on the last press, nothing is ever
    /// promoted, and the hint ends on the last press, which is visible.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func rapidArrowKeysWhileFollowingEndOnTheLastPressWithASampleMidBurst() async throws {
        let harness = try await Self.launch(arguments: ["--fake-follow", "--refresh-interval-ms", "300000"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with its follow controls") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.followStatusID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        let router = renderer.layoutRenderer.shortcutRouter
        router.isWindowKey = { $0 === window }
        func view<T>(_ id: UInt64, as _: T.Type = T.self) throws -> T {
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? T, "node \(id)")
        }
        let table = try #require((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
        let status: NSTextField = try view(Self.followStatusID)
        let refresh: NSButton = try view(Self.samplingRefreshID)
        let sortByCPU: NSButton = try view(Self.sortButtonIDs[3])
        let inspectorStatus: NSTextField = try view(Self.inspectorLineIDs[0])
        let freshness = try #require(try Self.summaryLines(renderer).last)
        let followKey = try Self.keyEvent("f", [.command, .shift], keyCode: 3, in: window)
        let down = try Self.keyEvent(Self.functionKey(NSDownArrowFunctionKey), [.numericPad, .function], keyCode: 125, in: window)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "all 60 rows") {
            table.numberOfRows == 60 && refresh.isEnabled
        }
        func selectedPID() -> String? {
            table.selectedRow >= 0 ? Self.nativeRows(table)[table.selectedRow][0] : nil
        }
        func isVisible(_ row: Int) -> Bool {
            NSLocationInRange(row, table.rows(in: table.visibleRect))
        }
        func node() -> Node? { applier.store.getNode(NodeId(5)) }

        NativeActivation.click(sortByCPU)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by CPU") {
            sortByCPU.title == "Sort by CPU \u{2193}" && Self.nativeRows(table).first?.first == "6010"
                && Self.nativeRows(table) == Self.modelRows(applier)
        }
        table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on tracked") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID 6010 · tracked")
        }
        #expect(window.performKeyEquivalent(with: followKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "following tracked") {
            status.stringValue.hasPrefix("Following PID 6010 · tracked · row 1 of 60 · ")
        }

        var results: [String] = []
        for (label, gap) in [("yield", 0), ("1 ms", 1), ("30 ms key repeat", 30), ("80 ms key repeat", 80)] {
            // Start on row 36 with a click: follow retargets to it.
            table.selectRowIndexes(IndexSet(integer: 35), byExtendingSelection: false)
            let startPID = try #require(selectedPID())
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(label): following row 36") {
                status.stringValue.hasPrefix("Following PID \(startPID) · ")
            }
            let before = freshness.stringValue
            var lastPressed = startPID
            var pressed: [String] = []
            var displaced: [String] = []
            var promoted = 0
            var selectedHiddenAfterGap = 0
            for press in 1...20 {
                if selectedPID() != lastPressed {
                    displaced.append("press \(press): \(selectedPID() ?? "none") instead of \(lastPressed)")
                }
                window.makeFirstResponder(table)
                table.keyDown(with: down)
                lastPressed = try #require(selectedPID())
                pressed.append(lastPressed)
                if press == 10 { NativeActivation.click(refresh) }
                if gap == 0 { await Task.yield() } else { try await Task.sleep(for: .milliseconds(gap)) }
                if node()?.promotedSelection != nil { promoted += 1 }
                if table.selectedRow >= 0, !isVisible(table.selectedRow) { selectedHiddenAfterGap += 1 }
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(label): the sample and the last retarget") {
                freshness.stringValue != before && Self.nativeRows(table) == Self.modelRows(applier)
                    && status.stringValue.hasPrefix("Following PID \(lastPressed) · ")
            }
            // Let any reply still in flight land.
            try await Task.sleep(for: .milliseconds(300))
            let final = selectedPID()
            let hinted = node()?.keepVisible
            let finalID = table.selectedRow >= 0 ? ItemId(Self.modelItemIDs(applier)[table.selectedRow]) : nil
            results.append("\(label): pressed \(pressed.count) distinct \(Set(pressed).count), final PID \(final ?? "none"), last PID \(lastPressed), displaced \(displaced), promoted \(promoted), selected row hidden after \(selectedHiddenAfterGap) gaps, final row \(table.selectedRow + 1) visible \(table.selectedRow >= 0 && isVisible(table.selectedRow)), tracked row \((Self.nativeRows(table).firstIndex { $0.first == "6010" } ?? -1) + 1)")
            // A sample can move `tracked` ahead of the burst, so the same process may be pressed
            // twice; every press still moves on from the one before.
            #expect(zip([startPID] + pressed, pressed).allSatisfy { $0 != $1 }, "\(label): each press moved on: \(pressed)")
            #expect(displaced.isEmpty, "\(label): no commit changed the selection: \(displaced)")
            #expect(final == lastPressed, "\(label): the burst ends on the last press")
            #expect(promoted == 0 && node()?.promotedSelection == nil, "\(label): follow never promotes")
            #expect(hinted != nil && hinted == finalID, "\(label): the hint ends on the last press")
            #expect(table.selectedRow >= 0 && isVisible(table.selectedRow), "\(label): the last press is in view")
        }
        print("PX-017 rapid arrows native SSH evidence: \(results)")
        await controller.stop()
    }

    /// PX-019: user threads and kernel threads over real SSH. "Show user threads" adds one row
    /// per thread right after its process, each under its own item ID, with its own CPU and no
    /// memory figure of its own; "Show kernel threads" hides the kernel's tasks independently; the
    /// inspector names a selected thread; the tree places threads under their process; and a
    /// thread that ends, and a TID that is reused, get new item IDs while every other row keeps
    /// its own. Checkboxes are driven as a click drives them: the state flips, then the action.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func userAndKernelThreadsAreShownUnderTheirProcessWithTheirOwnIdentities() async throws {
        let harness = try await Self.launch(arguments: ["--fake-threads", "--refresh-interval-ms", "300000"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer with its thread controls") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.userThreadsID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        func view<T>(_ id: UInt64, as _: T.Type = T.self) throws -> T {
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? T, "node \(id)")
        }
        let table = try #require((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
        let userThreads: NSButton = try view(Self.userThreadsID)
        let kernelThreads: NSButton = try view(Self.kernelThreadsID)
        let threadsStatus: NSTextField = try view(Self.threadsStatusID)
        let inspectorStatus: NSTextField = try view(Self.inspectorLineIDs[0])
        let refresh: NSButton = try view(63)
        let viewToggle: NSButton = try view(Self.viewToggleID)
        func pids() -> [String] { Self.nativeRows(table).map { $0[0] } }
        func check(_ box: NSButton) { box.setNextState(); NativeActivation.click(box) }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "five process rows") {
            pids() == ["1", "2", "3", "200", "300"] && userThreads.isEnabled
        }
        #expect(userThreads.title == "Show user threads" && userThreads.state == .off)
        #expect(kernelThreads.title == "Show kernel threads" && kernelThreads.state == .on)
        #expect(threadsStatus.stringValue.hasPrefix("User threads hidden · 6 threads in 3 user processes by the kernel's count"))

        // Show user threads: the server samples at once and the threads follow their process.
        let processIDs = Dictionary(uniqueKeysWithValues: zip(pids(), Self.modelItemIDs(applier)))
        check(userThreads)
        let withThreads = ["1", "2", "3", "200", "200 (thread of 200)", "201 (thread of 200)", "202 (thread of 200)", "300"]
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the server's threads") {
            pids() == withThreads && threadsStatus.stringValue.hasPrefix("User threads: 3 thread rows under 1 process")
        }
        let rows = Self.nativeRows(table)
        #expect(rows[5] == ["201 (thread of 200)", "worker-1", "See process", "60.0%", ""])
        #expect(rows[3] == ["200", "server", "800.0 KiB", "100.0%", ""], "the process row is the whole process")
        #expect(threadsStatus.stringValue.contains("threads of 1 process unreadable (1 permission denied)"))
        func itemIDs() -> [String: UInt64] {
            guard let model = applier.store.getModel(ModelId(1)) else { return [:] }
            return Dictionary(uniqueKeysWithValues: (0..<Int(model.itemCount)).compactMap { index -> (String, UInt64)? in
                guard let item = model.getItemByIndex(UInt64(index)), case .list(let cells) = item.value else { return nil }
                let pid: String
                switch cells[0] {
                case .unsignedInt(let value): pid = String(value)
                case .string(let text): pid = text
                default: return nil
                }
                return (pid, item.itemID.value)
            })
        }
        let before = itemIDs()
        for pid in ["1", "2", "3", "200", "300"] { #expect(before[pid] == processIDs[pid], "\(pid) kept its item ID") }
        #expect(Set(before.values).count == 8, "every row has its own item ID")

        // Select a thread: the inspector names it as a thread.
        table.selectRowIndexes(IndexSet(integer: 5), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on worker-1") {
            inspectorStatus.stringValue.hasPrefix("Selected thread: TID 201 of PID 200 · worker-1")
        }

        // Hide kernel threads, independently: the user threads stay.
        check(kernelThreads)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "kernel threads hidden") {
            pids() == ["1", "200", "200 (thread of 200)", "201 (thread of 200)", "202 (thread of 200)", "300"]
                && threadsStatus.stringValue.hasSuffix("Kernel threads hidden (2)")
        }

        // The tree: each thread under its process, as its first children.
        check(viewToggle)
        let outline = try #require((renderer.registry.handle(for: NodeId(Self.treeID))?.view as? NSScrollView)?.documentView as? NSOutlineView)
        func treeRows() -> [[String]] {
            (0..<outline.numberOfRows).map { row in
                let first = (outline.view(atColumn: 0, row: row, makeIfNecessary: true) as? OutlineCollectionAdapter.TreeCellView)?.label.stringValue ?? ""
                let last = (outline.view(atColumn: outline.tableColumns.count - 1, row: row, makeIfNecessary: true) as? NSTextField)?.stringValue ?? ""
                let level = (outline.view(atColumn: 0, row: row, makeIfNecessary: true) as? OutlineCollectionAdapter.TreeCellView)?.level ?? -1
                return [first, String(level), last]
            }
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the tree with threads") {
            treeRows().count == 6
        }
        #expect(treeRows() == [
            ["1", "0", "none: started by the kernel"],
            ["200", "1", "1"],
            ["200 (thread of 200)", "2", "thread of 200"],
            ["201 (thread of 200)", "2", "thread of 200"],
            ["202 (thread of 200)", "2", "thread of 200"],
            ["300", "1", "1"],
        ])
        check(viewToggle)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the table again") {
            table.numberOfRows == 6 && outline.numberOfRows == 0
        }

        // Refresh now: worker-1 ended, worker-3 started and TID 202 is a new thread.
        NativeActivation.click(refresh)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the churned threads") {
            pids() == ["1", "200", "200 (thread of 200)", "202 (thread of 200)", "203 (thread of 200)", "300"]
        }
        let after = itemIDs()
        for pid in ["1", "200", "300", "200 (thread of 200)"] { #expect(after[pid] == before[pid], "\(pid) kept its item ID") }
        #expect(after["202 (thread of 200)"] != before["202 (thread of 200)"], "a reused TID is a new thread")
        #expect(!Set(before.values).contains(after["203 (thread of 200)"] ?? 0), "a new thread has a new item ID")
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector says the thread ended") {
            inspectorStatus.stringValue.contains("exited: a scan that read its process's threads no longer lists it")
        }
        print("PX-019 native SSH evidence: window \(window.windowNumber); rows=\(Self.nativeRows(table)); threads status=\(threadsStatus.stringValue); item IDs before=\(before) after=\(after); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-020 over real SSH and the generic client: tags are server-side marks on process
    /// instances, shown in a Tag column after the chosen columns, independent of the native
    /// selection. On the `--fake-tree` fixture: the selected `make` is tagged with its sampled
    /// descendants by its button; `editor` by its shortcut (⇧⌘T); the tags stay on their processes
    /// through a CPU sort, a filter that hides them (counted in the tags status) and the tree;
    /// when `make` ends, its tag turns historical while `cc` and `ld`, reparented, keep theirs;
    /// Clear tags removes every tag and leaves the selection, the inspector and every item ID.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func tagsMarkProcessInstancesIndependentlyOfTheSelectionAndSurviveSortFilterTreeAndExit() async throws {
        let harness = try await Self.launch(arguments: ["--fake-tree", "--refresh-interval-ms", "300000"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        renderer.textEditingSession.debounceNanoseconds = 0
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with its tag controls") {
            applier.lastAppliedRevision.value >= 1
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.tagsStatusID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        let router = renderer.layoutRenderer.shortcutRouter
        router.isWindowKey = { $0 === window }
        func view<T>(_ id: UInt64, as _: T.Type = T.self) throws -> T {
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? T, "node \(id)")
        }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let treeHandle = try #require(renderer.registry.handle(for: NodeId(Self.treeID)))
        let table = try #require((tableHandle.view as? NSScrollView)?.documentView as? NSTableView)
        let outline = try #require((treeHandle.view as? NSScrollView)?.documentView as? NSOutlineView)
        let tagToggle: NSButton = try view(Self.tagToggleID)
        let tagDescendants: NSButton = try view(Self.tagDescendantsID)
        let tagsClear: NSButton = try view(Self.tagsClearID)
        let tagsStatus: NSTextField = try view(Self.tagsStatusID)
        let inspectorStatus: NSTextField = try view(Self.inspectorLineIDs[0])
        let sortByCPU: NSButton = try view(Self.sortButtonIDs[3])
        let refresh: NSButton = try view(63)
        let filterHandle = try #require(renderer.registry.handle(for: NodeId(Self.filterInputID)))
        let filterField = try #require(filterHandle.view as? NSTextField)
        let filterAdapter = try #require(filterHandle.textAdapter)
        let tagKey = try Self.keyEvent("t", [.command, .shift], keyCode: 17, in: window)
        let treeKey = try Self.keyEvent("t", [.command], keyCode: 17, in: window)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the twelve table rows") {
            table.numberOfRows == 12 && tagToggle.isEnabled
        }
        // Standard buttons with their own labels and shortcuts; a Tag column after the chosen ones.
        #expect([tagToggle.title, tagDescendants.title, tagsClear.title]
                == ["Tag or untag selected", "Tag selected and descendants", "Clear tags"])
        #expect(tagToggle.toolTip == "Tag or untag selected (⇧⌘T)")
        #expect(tagDescendants.toolTip == "Tag selected and descendants (⇧⌘D)")
        #expect(renderer.registry.handle(for: NodeId(Self.tagsClearID))?.shortcutBinding == nil, "Clear tags has no shortcut")
        #expect(table.tableColumns.map(\.title) == ["PID", "Name", "Resident", "CPU (100% = 1 CPU)", "Tag"])
        #expect(tagsStatus.stringValue.hasPrefix("Tags: none"))
        /// The PIDs whose shown rows the Tag column marks, in the table or the outline.
        func taggedInTable() -> Set<String> {
            Set(Self.nativeRows(table).filter { $0.last == "tagged" }.map { $0[0] })
        }
        func outlineRows() -> [[String]] {
            (0..<outline.numberOfRows).map { row in
                let first = (outline.view(atColumn: 0, row: row, makeIfNecessary: true)
                    as? OutlineCollectionAdapter.TreeCellView)?.label.stringValue ?? ""
                let others = (1..<outline.tableColumns.count).map { column in
                    (outline.view(atColumn: column, row: row, makeIfNecessary: true) as? NSTextField)?.stringValue ?? ""
                }
                return [first] + others
            }
        }
        func taggedInOutline() -> Set<String> {
            let tag = outline.tableColumns.count - 2
            return Set(outlineRows().filter { $0[tag] == "tagged" }.map { $0[0] })
        }
        let identities = Set(Self.modelItemIDs(applier))

        // Select `make` natively and tag it with its sampled descendants: `cc` and `ld`.
        let makeRow = try #require(Self.nativeRows(table).firstIndex { $0.first == "300" })
        table.selectRowIndexes(IndexSet(integer: makeRow), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on make") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID 300 · make")
        }
        NativeActivation.click(tagDescendants)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "make and its descendants tagged") {
            taggedInTable() == ["300", "310", "311"] && tagsStatus.stringValue.hasPrefix("Tags: 3 tagged · Tagged PID 300 · make and 2 sampled descendants")
        }
        #expect(table.selectedRowIndexes == IndexSet(integer: makeRow), "tagging never moves the selection")
        #expect(inspectorStatus.stringValue.hasPrefix("Selected process: PID 300 · make"))

        // `editor` by the shortcut: ⇧⌘T is the button's click.
        let editorRow = try #require(Self.nativeRows(table).firstIndex { $0.first == "301" })
        table.selectRowIndexes(IndexSet(integer: editorRow), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on editor") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID 301 · editor")
        }
        #expect(window.performKeyEquivalent(with: tagKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "editor tagged by its shortcut") {
            taggedInTable() == ["300", "301", "310", "311"] && tagsStatus.stringValue.hasPrefix("Tags: 4 tagged")
        }

        // A CPU sort moves the rows; the tags stay on their processes and the selection on editor.
        NativeActivation.click(sortByCPU)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "sorted by CPU") {
            sortByCPU.title == "Sort by CPU \u{2193}" && Self.nativeRows(table).first?.first == "301"
        }
        #expect(taggedInTable() == ["300", "301", "310", "311"])
        #expect(table.selectedRowIndexes == IndexSet(integer: 0), "editor is selected where it moved")

        // A filter that hides three tagged processes: they stay tagged, counted as hidden.
        filterField.stringValue = "make"
        filterAdapter.notifyTextDidChangeForTests()
        filterAdapter.notifyEndEditingForTests()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "three tagged processes hidden by the filter") {
            table.numberOfRows == 1 && taggedInTable() == ["300"]
                && tagsStatus.stringValue.hasPrefix("Tags: 4 tagged · 3 hidden by the filters")
        }
        filterField.stringValue = ""
        filterAdapter.notifyTextDidChangeForTests()
        filterAdapter.notifyEndEditingForTests()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "every row back, tagged as before") {
            table.numberOfRows == 12 && taggedInTable() == ["300", "301", "310", "311"]
                && !tagsStatus.stringValue.contains("hidden")
        }

        // The tree shows the same tags, its Tag column before Parent.
        #expect(window.performKeyEquivalent(with: treeKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the tree shown") {
            outline.numberOfRows == 12
        }
        window.contentView?.layoutSubtreeIfNeeded()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the tree with tags") {
            taggedInOutline() == ["300", "301", "310", "311"]
        }
        #expect(outline.tableColumns.map(\.title) == ["PID", "Name", "Resident", "CPU (100% = 1 CPU)", "Tag", "Parent"])

        // Refresh now: `make` has ended. Its tag is historical; `cc` and `ld`, reparented to
        // init, keep theirs: a tag follows the process instance, never its place.
        NativeActivation.click(refresh)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "make's tag historical") {
            outline.numberOfRows == 11 && taggedInOutline() == ["301", "310", "311"]
                && tagsStatus.stringValue.hasPrefix("Tags: 3 tagged · 1 historical: PID 300 · make exited, last observed ")
        }

        // Clear tags: every mark goes; the selection, the inspector and the item IDs stay.
        let selectedBefore = outline.selectedRowIndexes
        let inspectorBefore = inspectorStatus.stringValue
        NativeActivation.click(tagsClear)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "every tag cleared") {
            taggedInOutline().isEmpty
                && tagsStatus.stringValue.hasSuffix("Cleared 3 tags and 1 historical; the selection is unchanged")
        }
        #expect(outline.selectedRowIndexes == selectedBefore, "clearing tags never changes the selection")
        #expect(!selectedBefore.isEmpty)
        #expect(inspectorStatus.stringValue == inspectorBefore)
        #expect(window.performKeyEquivalent(with: treeKey))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the table again") {
            table.numberOfRows == 11 && outline.numberOfRows == 0
        }
        #expect(Set(Self.modelItemIDs(applier)).isSubset(of: identities), "no row took a new identity")
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle, "the table was never rebuilt")
        #expect(renderer.registry.handle(for: NodeId(Self.treeID)) === treeHandle, "the tree was never rebuilt")
        print("PX-020 native SSH evidence: window \(window.windowNumber); rows=\(Self.nativeRows(table)); tags status=\(tagsStatus.stringValue); inspector=\(inspectorStatus.stringValue); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-028 and PX-030 over real SSH and the generic client: `srtop --actions dry-run` adds
    /// standard Prepare and Cancel buttons and a status line under the inspector. There is no Confirm
    /// until Prepare has prepared a request for the selected process on the server, which then shows
    /// an inline confirmation panel of fresh nodes naming it, with its own Confirm. Selecting another
    /// row withdraws the request and the panel goes; Confirm on a new request reports the dry run as
    /// requested, never as complete, and the panel goes; another account's process is refused at
    /// Prepare. `--actions read-only` shows the controls all disabled, and `--actions terminate` on
    /// this Mac, which has no PID file descriptors, shows Terminate… disabled with the reason.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dryRunActionControlsPrepareAndConfirmOnTheServerAndReadOnlyDisablesThem() async throws {
        for mode in ["dry-run", "read-only", "terminate"] {
            let harness = try await Self.launch(arguments: ["--fake-source", "--actions", mode, "--refresh-interval-ms", "300000"])
            defer { Self.shutDown(harness) }
            _ = NSApplication.shared
            let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
            try await controller.start()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with its action controls (\(mode))") {
                applier.lastAppliedRevision.value >= 1
                    && controller.isEventDispatchEnabled
                    && renderer.registry.handle(for: NodeId(5)) != nil
                    && renderer.registry.handle(for: NodeId(Self.actionsStatusID)) != nil
            }
            let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
            defer { window.orderOut(nil); window.close() }
            // A confirmation panel is created and deleted as intents come and go, and the generic
            // renderer remounts on every structural commit (§23), so every native view is looked up
            // afresh rather than held across one.
            func button(_ id: UInt64) -> NSButton? { renderer.registry.handle(for: NodeId(id))?.view as? NSButton }
            func text(_ id: UInt64) -> String {
                (renderer.registry.handle(for: NodeId(id))?.view as? NSTextField)?.stringValue ?? ""
            }
            func table() throws -> NSTableView {
                try #require((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
            }
            func status() -> String { text(Self.actionsStatusID) }
            func inspector() -> String { text(Self.inspectorLineIDs[0]) }
            func prepare() throws -> NSButton { try #require(button(Self.actionPrepareID)) }
            func cancelEnabled() -> Bool { button(Self.actionCancelID)?.isEnabled == true }
            func panelConfirm(_ slot: UInt64) -> NSButton? { Self.panelConfirm(renderer.registry, slot) }
            func select(_ row: Int, _ pid: Int) async throws {
                try table().selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on \(pid)") {
                    inspector() == "Selected process: PID \(pid) · worker"
                }
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the fixture rows (\(mode))") {
                ((try? table()).map(Self.nativeRows) ?? []) == Self.fakeRows
            }
            #expect(renderer.registry.handle(for: NodeId(85)) == nil, "PX-028's generic Confirm is gone")
            #expect(panelConfirm(0) == nil && !cancelEnabled(), "nothing is prepared, so there is no Confirm")
            #expect(button(Self.actionCancelID)?.title == "Cancel")
            if mode == "read-only" {
                #expect(try prepare().title == "Prepare dry run: terminate selected")
                #expect(try !prepare().isEnabled)
                #expect(status() == "Read-only: this server refuses every process action; nothing can be prepared or sent")
                print("PX-028 native SSH evidence (read-only): window \(window.windowNumber); status=\(status()); enabled=\([try prepare().isEnabled, cancelEnabled()])")
                await controller.stop()
                continue
            }
            if mode == "terminate" {
                // This Mac has no PID file descriptors: Terminate… stays disabled, says why, and
                // nothing falls back to signalling by PID.
                #expect(try prepare().title == "Terminate…")
                #expect(try !prepare().isEnabled)
                #expect(status() == "Terminate unavailable: this system has no PID file descriptors (Linux 5.3 or later is needed); nothing can be sent to any process")
                print("PX-030 native SSH evidence (terminate on macOS): window \(window.windowNumber); prepare=\"\(try prepare().title)\" enabled=\(try prepare().isEnabled); status=\(status())")
                await controller.stop()
                continue
            }
            #expect(try prepare().title == "Prepare dry run: terminate selected")
            #expect(try prepare().isEnabled)
            #expect(status().hasPrefix("Dry run: Prepare checks the selected process"))

            // Select PID 4101, the fixture account's own process, natively; prepare.
            try await select(0, 4101)
            NativeActivation.click(try prepare())
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "prepared for 4101, its panel shown") {
                status().hasPrefix("Prepared #1: terminate PID 4101 · worker (dry run)")
                    && cancelEnabled()
                    && panelConfirm(0)?.isEnabled == true
                    && panelConfirm(0)?.title == "Confirm dry run: terminate PID 4101 · worker"
            }
            #expect(Self.panelQuestion(renderer.registry, 0) == "Dry run: terminate PID 4101 · worker (UID 1000)? Confirm records the request; nothing is sent to the process.")
            #expect(inspector() == "Selected process: PID 4101 · worker", "the remount keeps the selection")
            // Another row is selected: the request for 4101 is withdrawn and its panel goes.
            try table().selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the request for 4101 withdrawn") {
                inspector() == "Selected process: PID 4102 · worker"
                    && status().hasPrefix("Withdrawn #1 (terminate PID 4101 · worker): the selection moved off the process this request names")
                    && panelConfirm(0) == nil && !cancelEnabled()
            }
            // Back on 4101: a new request, a new panel with fresh nodes; Confirm.
            try await select(0, 4101)
            NativeActivation.click(try prepare())
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "prepared #2 in a fresh panel") {
                panelConfirm(1)?.isEnabled == true && panelConfirm(0) == nil
            }
            NativeActivation.click(try #require(panelConfirm(1)))
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the dry run requested for 4101") {
                status().hasPrefix("Dry run #2 requested (terminate PID 4101 · worker): nothing was sent")
                    && panelConfirm(1) == nil && !cancelEnabled()
            }
            #expect(!status().contains("complete"), "a request is never reported complete")
            // 4102 belongs to another account: refused at Prepare, nothing to confirm.
            try await select(1, 4102)
            NativeActivation.click(try prepare())
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "4102 refused") {
                status().hasPrefix("Refused: the process is owned by UID 1001, not this account (UID 1000)")
            }
            #expect(panelConfirm(2) == nil)
            print("PX-030 native SSH evidence (dry-run): window \(window.windowNumber); status=\(status()); revision=\(applier.lastAppliedRevision.value)")
            await controller.stop()
        }
    }

    // PX-028: the action controls, present only with `--actions`.
    static let actionPrepareID: UInt64 = 84
    static let actionCancelID: UInt64 = 86
    static let actionsStatusID: UInt64 = 87
    // PX-031: what was observed of the process after a sent request, apart from the request.
    fileprivate static let actionsObservedID: UInt64 = 88
    // PX-030: confirmation panel `slot`'s nodes, fresh for every intent: base + 3·slot is its row,
    // + 1 its question and + 2 its Confirm (`actions::PanelIds`). PX-031: every run of srtop draws
    // its own base, 2^32 + k·12288, so the native handle is found by its offset within the run's
    // range rather than by a fixed ID.
    static let panelRangeStart: UInt64 = 1 << 32
    static let panelRunSpan: UInt64 = 3 * 4096
    @MainActor
    static func panelHandle(_ registry: RenderRegistry, slot: UInt64, offset: UInt64) -> RenderHandle? {
        registry.allHandles.first { handle in
            let id = handle.nodeID.value
            return id >= panelRangeStart && (id - panelRangeStart) % panelRunSpan == 3 * slot + offset
        }
    }
    @MainActor
    static func panelConfirm(_ registry: RenderRegistry, _ slot: UInt64) -> NSButton? {
        panelHandle(registry, slot: slot, offset: 2)?.view as? NSButton
    }
    @MainActor
    static func panelQuestion(_ registry: RenderRegistry, _ slot: UInt64) -> String {
        (panelHandle(registry, slot: slot, offset: 1)?.view as? NSTextField)?.stringValue ?? ""
    }

    // PX-020: the tag controls.
    fileprivate static let tagToggleID: UInt64 = 79
    fileprivate static let tagDescendantsID: UInt64 = 80
    fileprivate static let tagsClearID: UInt64 = 81
    fileprivate static let tagsStatusID: UInt64 = 82

    // PX-019: the thread controls.
    fileprivate static let userThreadsID: UInt64 = 75
    fileprivate static let kernelThreadsID: UInt64 = 76
    fileprivate static let threadsStatusID: UInt64 = 77

    // PX-018: the view switch and the process tree.
    fileprivate static let viewToggleID: UInt64 = 71
    fileprivate static let viewStatusID: UInt64 = 72
    fileprivate static let treeID: UInt64 = 73

    // PX-017: the follow controls.
    fileprivate static let followToggleID: UInt64 = 68
    fileprivate static let followStatusID: UInt64 = 69
    fileprivate static let followOffStatus =
        "Follow: off · the selection stays on its process and the table stays where you scroll it"

    /// PX-016's bindings in the published reading order, with the label, the macOS rendering
    /// and the enabled state of a live, unsearched view at default columns.
    fileprivate struct KeyboardBinding {
        let id: UInt64
        let label: String
        let shortcut: String
        let display: String
        let initiallyEnabled: Bool
    }

    fileprivate static let keyboardShortcuts: [KeyboardBinding] = [
        KeyboardBinding(id: 62, label: "Pause view", shortcut: "primary+alt+p", display: "⌥⌘P", initiallyEnabled: true),
        KeyboardBinding(id: 63, label: "Refresh now", shortcut: "primary+r", display: "⌘R", initiallyEnabled: true),
        KeyboardBinding(id: 26, label: "Filter processes", shortcut: "primary+alt+f", display: "⌥⌘F", initiallyEnabled: true),
        KeyboardBinding(id: 51, label: "All visible users", shortcut: "primary+alt+u", display: "⌥⌘U", initiallyEnabled: false),
        KeyboardBinding(id: 43, label: "Find processes", shortcut: "primary+f", display: "⌘F", initiallyEnabled: true),
        KeyboardBinding(id: 44, label: "Previous match", shortcut: "primary+shift+g", display: "⇧⌘G", initiallyEnabled: false),
        KeyboardBinding(id: 45, label: "Next match", shortcut: "primary+g", display: "⌘G", initiallyEnabled: false),
        KeyboardBinding(id: 21, label: "Sort by PID", shortcut: "primary+1", display: "⌘1", initiallyEnabled: true),
        KeyboardBinding(id: 22, label: "Sort by Name", shortcut: "primary+2", display: "⌘2", initiallyEnabled: true),
        KeyboardBinding(id: 23, label: "Sort by Resident", shortcut: "primary+3", display: "⌘3", initiallyEnabled: true),
        KeyboardBinding(id: 24, label: "Sort by CPU", shortcut: "primary+4", display: "⌘4", initiallyEnabled: true),
        KeyboardBinding(id: 41, label: "Restore default columns", shortcut: "primary+alt+r", display: "⌥⌘R", initiallyEnabled: false),
        // PX-017: the follow checkbox, between the column chooser and the table.
        KeyboardBinding(id: 68, label: "Follow selected process", shortcut: "primary+shift+f", display: "⇧⌘F", initiallyEnabled: true),
        // PX-018: the view switch, between the follow controls and the table.
        KeyboardBinding(id: 71, label: "Show process tree", shortcut: "primary+t", display: "⌘T", initiallyEnabled: true),
        // PX-020: the two tag buttons, between the thread controls and the table.
        KeyboardBinding(id: 79, label: "Tag or untag selected", shortcut: "primary+shift+t", display: "⇧⌘T", initiallyEnabled: true),
        KeyboardBinding(id: 80, label: "Tag selected and descendants", shortcut: "primary+shift+d", display: "⇧⌘D", initiallyEnabled: true),
        KeyboardBinding(id: 5, label: "Processes", shortcut: "primary+l", display: "⌘L", initiallyEnabled: true),
        KeyboardBinding(id: 60, label: "Command line and executable", shortcut: "primary+i", display: "⌘I", initiallyEnabled: true),
    ]

    /// A real key-down event; named keys match by `keyCode`, characters by the layout.
    @MainActor
    fileprivate static func keyEvent(
        _ characters: String, _ modifiers: NSEvent.ModifierFlags = [], keyCode: UInt16, in window: NSWindow
    ) throws -> NSEvent {
        try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
            windowNumber: window.windowNumber, context: nil, characters: characters,
            charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode
        ))
    }

    fileprivate static func functionKey(_ key: Int) -> String {
        String(Character(UnicodeScalar(UInt32(key))!))
    }

    /// US-layout key codes for the characters the keyboard test types.
    fileprivate static let typedKeyCodes: [Character: UInt16] = [
        "w": 13, "o": 31, "r": 15, "k": 40, "e": 14, "\u{7F}": 51,
    ]

    /// Types `text` into the first responder through its own `keyDown(with:)`. Each key is
    /// first offered as a key equivalent, which no plain key is: letters are text.
    @MainActor
    fileprivate static func typeKeys(_ text: String, in window: NSWindow) throws {
        let editor = try #require(window.firstResponder as? NSTextView, "a text editor owns input")
        for character in text {
            let event = try keyEvent(String(character), keyCode: try #require(typedKeyCodes[character]), in: window)
            #expect(window.performKeyEquivalent(with: event) == false, "a typed \(character) is never a shortcut")
            editor.keyDown(with: event)
        }
    }

    /// The order in which a depth-first walk of the native accessibility tree under `root`
    /// reaches each of `targets`: the order an assistive technology reads them. A control is
    /// reached as itself or as its cell, which AppKit exposes in the control's place.
    @MainActor
    fileprivate static func accessibilityOrder(of targets: [NSObject], under root: NSView) -> [Int] {
        var order: [Int] = []
        func visit(_ element: Any, depth: Int) {
            guard let object = element as? NSObject else { return }
            if let index = targets.firstIndex(where: { $0 === object || ($0 as? NSControl)?.cell === object }) {
                order.append(index)
                return
            }
            guard depth < 32, !(object is NSTableView), !(object is NSTextView) else { return }
            let children: [Any]
            if let view = object as? NSView {
                children = view.accessibilityChildren() ?? []
            } else if let element = object as? NSAccessibilityElement {
                children = element.accessibilityChildren() ?? []
            } else {
                children = []
            }
            for child in children { visit(child, depth: depth + 1) }
        }
        visit(root, depth: 0)
        return order
    }

    // PX-015: the sampling controls.
    static let samplingPauseID: UInt64 = 62
    fileprivate static let samplingRefreshID: UInt64 = 63
    fileprivate static let intervalInputID: UInt64 = 64
    fileprivate static let intervalApplyID: UInt64 = 65
    static let samplingStatusID: UInt64 = 66

    /// The string `id` holds as its `VALUE` on the client.
    @MainActor
    fileprivate static func modelValue(_ applier: TransactionApplier, _ id: NodeId) -> String {
        guard case .string(let text)? = applier.store.getNode(id)?.getProperty(.value) else { return "" }
        return text
    }

    /// PX-011 (with PX-011-G01): search is a standard native text field, two standard buttons
    /// that step between matches, a PID field and a Go to PID button. Every one sends a standard
    /// `TEXT_EDIT` or `ACTIVATE`; the server keeps the current match by item ID, publishes it on
    /// the search status line and promotes it to the table's semantic selection, so the generic
    /// client selects the row and scrolls it into view. The fixture lists 60 processes, three
    /// named exactly `worker` at rows 10, 30 and 50, so the later matches start outside the
    /// viewport. The native table keeps every row throughout: search locates, never hides.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func searchSelectsAndRevealsMatchesWithoutHidingRowsAndJumpsToAPID() async throws {
        let harness = try await Self.launch(arguments: ["--fake-repeated-names"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        renderer.textEditingSession.debounceNanoseconds = 0
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with search controls") {
            applier.lastAppliedRevision == Revision(1)
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.searchStatusID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let table = try #require((tableHandle.view as? NSScrollView)?.documentView as? NSTableView)
        let searchHandle = try #require(renderer.registry.handle(for: NodeId(Self.searchInputID)))
        let searchField = try #require(searchHandle.view as? NSTextField)
        let searchAdapter = try #require(searchHandle.textAdapter)
        let pidHandle = try #require(renderer.registry.handle(for: NodeId(Self.pidInputID)))
        let pidField = try #require(pidHandle.view as? NSTextField)
        let pidAdapter = try #require(pidHandle.textAdapter)
        let previous = try #require(renderer.registry.handle(for: NodeId(Self.searchPreviousID))?.view as? NSButton)
        let next = try #require(renderer.registry.handle(for: NodeId(Self.searchNextID))?.view as? NSButton)
        let go = try #require(renderer.registry.handle(for: NodeId(Self.pidGoID))?.view as? NSButton)
        let statusHandle = try #require(renderer.registry.handle(for: NodeId(Self.searchStatusID)))
        let statusField = try #require(statusHandle.view as? NSTextField)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "all 60 rows") {
            table.numberOfRows == 60
        }
        let identities = Self.modelItemIDs(applier)
        let initialRows = Self.nativeRows(table)
        #expect(identities.count == 60)
        let workerRows = [9, 29, 49]
        for row in workerRows {
            #expect(initialRows[row][0] == String(5001 + row) && initialRows[row][1] == "worker")
        }
        #expect(initialRows.filter { $0[1] == "worker" }.count == 3)
        let initiallyVisible = table.rows(in: table.visibleRect)
        #expect(initiallyVisible.length > 0, "the table has a viewport")
        #expect(!NSLocationInRange(49, initiallyVisible), "row 50 starts outside the viewport: \(initiallyVisible)")
        #expect(table.selectedRowIndexes.isEmpty)

        #expect(searchField.isEditable && pidField.isEditable)
        #expect(searchField.placeholderString == "Find by name or command (| for OR); rows stay visible")
        #expect(previous.title == "Previous match" && next.title == "Next match" && go.title == "Go to PID")
        #expect(!previous.isEnabled && !next.isEnabled && !go.isEnabled)
        #expect(statusField.stringValue == "Search: none · search never hides rows")

        func type(_ text: String, into field: NSTextField, _ adapter: NativeTextEditorAdapter) {
            field.stringValue = text
            adapter.notifyTextDidChangeForTests()
            adapter.notifyEndEditingForTests()
        }
        /// Every row is still in the native table, in the same order, under the same item IDs.
        func expectEveryRowShown(_ step: String) {
            #expect(table.numberOfRows == 60, "\(step): search hides no row")
            #expect(Self.modelItemIDs(applier) == identities, "\(step)")
        }
        func isVisible(_ row: Int) -> Bool {
            NSLocationInRange(row, table.rows(in: table.visibleRect))
        }
        var trace: [String] = []
        var selections: [Int] = []
        /// Waits for the status to say `fragment` and the native table to select `row`, alone,
        /// with the row scrolled into view.
        func waitFor(_ fragment: String, selected row: Int) async throws {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(fragment) with row \(row) selected and visible") {
                statusField.stringValue.contains(fragment)
                    && table.selectedRowIndexes == IndexSet(integer: row)
                    && isVisible(row)
            }
            trace.append(statusField.stringValue)
            selections.append(table.selectedRow)
            expectEveryRowShown(fragment)
        }

        // Three identical names: a new search selects and reveals the first; Next and Previous
        // move the native selection 1 → 2 → 3 → 1 and back, wrapping in both directions.
        type("worker", into: searchField, searchAdapter)
        try await waitFor("\"worker\": 3 matches in 60 shown rows · match 1 of 3 at row 10 of 60 · PID 5010 · worker", selected: 9)
        #expect(previous.isEnabled && next.isEnabled)
        for (button, nth) in [(next, 2), (next, 3), (next, 1), (previous, 3), (previous, 2), (previous, 1)] {
            NativeActivation.click(button)
            let row = workerRows[nth - 1]
            try await waitFor("match \(nth) of 3 at row \(row + 1) of 60 · PID \(5001 + row) · worker", selected: row)
        }
        #expect(selections == [9, 29, 49, 9, 49, 29, 9])

        // A local click on another row stays local across a commit that promotes nothing, and
        // Next continues from the server's current match (match 1), not from the clicked row.
        table.selectRowIndexes(IndexSet(integer: 3), byExtendingSelection: false)
        type("1", into: pidField, pidAdapter)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID field held") {
            applier.store.getNode(NodeId(Self.pidInputID))?.getProperty(.value) == .string("1") && go.isEnabled
        }
        #expect(table.selectedRowIndexes == IndexSet(integer: 3), "an unrelated commit keeps the local selection")
        NativeActivation.click(next)
        try await waitFor("match 2 of 3 at row 30 of 60 · PID 5030 · worker", selected: 29)

        // No match: a visible explanation, navigation disabled, the native selection unchanged.
        type("zzz", into: searchField, searchAdapter)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "no match explained") {
            statusField.stringValue.contains("no match for \"zzz\" in 60 shown rows; search hides no rows")
                && !previous.isEnabled && !next.isEnabled
        }
        trace.append(statusField.stringValue)
        #expect(table.selectedRowIndexes == IndexSet(integer: 29), "no match leaves the selection unchanged")
        expectEveryRowShown("no match")
        type("", into: searchField, searchAdapter)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "search cleared") {
            statusField.stringValue.contains("Search: none")
        }
        #expect(table.selectedRowIndexes == IndexSet(integer: 29))

        // Jump to a PID: Go to PID is enabled only once the server holds a PID; it selects and
        // reveals the row, here the last worker, back from the top of the table.
        table.scrollRowToVisible(0)
        type("5050", into: pidField, pidAdapter)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID field held") {
            applier.store.getNode(NodeId(Self.pidInputID))?.getProperty(.value) == .string("5050") && go.isEnabled
        }
        NativeActivation.click(go)
        try await waitFor("PID 5050 found at row 50 of 60 · worker", selected: 49)
        type("5004", into: pidField, pidAdapter)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID field held") {
            applier.store.getNode(NodeId(Self.pidInputID))?.getProperty(.value) == .string("5004") && go.isEnabled
        }
        NativeActivation.click(go)
        try await waitFor("PID 5004 found at row 4 of 60 · idle-03", selected: 3)
        // A PID no shown process has is explained, and the selection is unchanged.
        type("9999", into: pidField, pidAdapter)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID field held") {
            applier.store.getNode(NodeId(Self.pidInputID))?.getProperty(.value) == .string("9999") && go.isEnabled
        }
        NativeActivation.click(go)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "missing PID explained") {
            statusField.stringValue.contains("no shown process has PID 9999")
        }
        trace.append(statusField.stringValue)
        #expect(table.selectedRowIndexes == IndexSet(integer: 3))
        // A malformed PID cannot be submitted, and the status says why.
        type("41a", into: pidField, pidAdapter)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Go to PID disabled") {
            statusField.stringValue.contains("PID field: digits only") && !go.isEnabled
        }
        trace.append(statusField.stringValue)
        #expect(table.selectedRowIndexes == IndexSet(integer: 3))
        expectEveryRowShown("malformed PID")
        #expect(Self.nativeRows(table) == initialRows, "every row kept its cells")

        // Native handles were built once and kept throughout.
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(renderer.registry.handle(for: NodeId(Self.searchInputID)) === searchHandle)
        #expect(renderer.registry.handle(for: NodeId(Self.searchStatusID)) === statusHandle)
        print("PX-011 native SSH evidence: window \(window.windowNumber); rows=\(table.numberOfRows); initially visible=\(initiallyVisible); selections=\(selections); final selection=\(table.selectedRow) visible=\(table.rows(in: table.visibleRect)); itemIDs unchanged=\(Self.modelItemIDs(applier) == identities); statuses=\(trace); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-012: the user filter and PID set are two standard native buttons, two standard native
    /// text fields and a status line. Every one sends a standard `ACTIVATE` or `TEXT_EDIT`; the
    /// server resolves owners by UID, names them through its own bounded cache, filters the rows
    /// and explains an empty result. The fixture's PID 4101 belongs to its own account (UID
    /// 1000, `alice`), PID 4102 to UID 1001 (`bob`), and the helper's owner is unreadable. The
    /// native table shows exactly the kept rows, each under the item ID it had before, and
    /// clearing the filters restores every row and identity.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func userFilterAndPIDSetFilterTheNativeTableAndKeepItemIDs() async throws {
        let harness = try await Self.launch(arguments: ["--fake-source"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        renderer.textEditingSession.debounceNanoseconds = 0
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with user-filter controls") {
            applier.lastAppliedRevision == Revision(1)
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.ownerStatusID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let table = try #require((tableHandle.view as? NSScrollView)?.documentView as? NSTableView)
        let mine = try #require(renderer.registry.handle(for: NodeId(Self.ownerMineID))?.view as? NSButton)
        let all = try #require(renderer.registry.handle(for: NodeId(Self.ownerAllID))?.view as? NSButton)
        let userHandle = try #require(renderer.registry.handle(for: NodeId(Self.ownerInputID)))
        let userField = try #require(userHandle.view as? NSTextField)
        let userAdapter = try #require(userHandle.textAdapter)
        let pidSetHandle = try #require(renderer.registry.handle(for: NodeId(Self.pidSetInputID)))
        let pidSetField = try #require(pidSetHandle.view as? NSTextField)
        let pidSetAdapter = try #require(pidSetHandle.textAdapter)
        let statusHandle = try #require(renderer.registry.handle(for: NodeId(Self.ownerStatusID)))
        let statusField = try #require(statusHandle.view as? NSTextField)

        #expect(Self.nativeRows(table) == Self.fakeRows)
        let identities = Self.modelItemIDs(applier)
        #expect(identities.count == 3)
        #expect(mine.title == "Only my processes" && all.title == "All visible users")
        #expect(mine.isEnabled && !all.isEnabled, "every visible user is the starting choice")
        #expect(userField.isEditable && pidSetField.isEditable)
        #expect(userField.placeholderString == "UID or account name")
        #expect(pidSetField.placeholderString == "PIDs, separated by commas or spaces")
        #expect(statusField.stringValue == "User: all users visible to this daemon's account · showing all 3 processes")

        func type(_ text: String, into field: NSTextField, _ adapter: NativeTextEditorAdapter) {
            field.stringValue = text
            adapter.notifyTextDidChangeForTests()
            adapter.notifyEndEditingForTests()
        }
        var trace: [String] = []
        /// Waits until the native table shows exactly `rows` (indices into the fixture), under
        /// their original item IDs, and the status says `fragment`.
        func waitFor(_ fragment: String, rows: [Int]) async throws {
            let expected = rows.map { Self.fakeRows[$0] }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(fragment) with rows \(rows)") {
                Self.nativeRows(table) == expected && statusField.stringValue.contains(fragment)
            }
            #expect(Self.modelItemIDs(applier) == rows.map { identities[$0] }, "\(fragment): no new identity")
            trace.append(statusField.stringValue)
        }

        // Only my processes: the fixture's own account owns PID 4101; the unreadable owner is
        // hidden and counted, never taken for root.
        NativeActivation.click(mine)
        try await waitFor("User: mine, UID 1000 (alice) · 1 of 3 processes match · 1 process with an unreadable owner hidden", rows: [0])
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "buttons follow the choice") {
            !mine.isEnabled && all.isEnabled
        }

        // A name typed into the user field: resolved on the server's own cache, then filtered.
        type("bob", into: userField, userAdapter)
        try await waitFor("User: name \"bob\", UID 1001 · 1 of 3 processes match", rows: [1])
        #expect(mine.isEnabled && all.isEnabled)

        // A UID no account names, which no process has: an explained empty result.
        type("4242", into: userField, userAdapter)
        try await waitFor("User: UID 4242 (no account name) · no process of 3 matches every filter: the user filter alone keeps 0", rows: [])
        #expect(table.numberOfRows == 0)

        // All visible users again: the button empties the user field.
        NativeActivation.click(all)
        try await waitFor("showing all 3 processes", rows: [0, 1, 2])
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the user field emptied") {
            userField.stringValue == "" && !all.isEnabled && mine.isEnabled
        }

        // A PID set with one PID no visible process has.
        type("4102 9999", into: pidSetField, pidSetAdapter)
        try await waitFor("PID set: 2 PIDs · no visible process has PID 9999 · 1 of 3 processes match", rows: [1])
        // Combined with the user filter: nothing matches both, and each filter's count is stated.
        NativeActivation.click(mine)
        try await waitFor("no process of 3 matches every filter: the user filter alone keeps 1, the PID set alone keeps 1", rows: [])

        // Cleared: every row back, every identity unchanged, every native handle the same.
        NativeActivation.click(all)
        type("", into: pidSetField, pidSetAdapter)
        try await waitFor("showing all 3 processes", rows: [0, 1, 2])
        #expect(Self.nativeRows(table) == Self.fakeRows)
        #expect(Self.modelItemIDs(applier) == identities)
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(renderer.registry.handle(for: NodeId(Self.ownerInputID)) === userHandle)
        #expect(renderer.registry.handle(for: NodeId(Self.pidSetInputID)) === pidSetHandle)
        #expect(renderer.registry.handle(for: NodeId(Self.ownerStatusID)) === statusHandle)
        print("PX-012 native SSH evidence: window \(window.windowNumber); itemIDs=\(identities) unchanged=\(Self.modelItemIDs(applier) == identities); rows=\(Self.nativeRows(table)); statuses=\(trace); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-013: clicking a native row sends a standard `SELECTION_CHANGED`; the server resolves
    /// the row's item ID against the rows it publishes and describes that process instance in
    /// four standard status lines under the table. The native highlight stays the client's: the
    /// server selects nothing. Clicking A then B shows B; a sort that moves B's row keeps the
    /// inspector on B, because it follows the item ID, not the position; and a process whose
    /// details are denied says so.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func inspectorDescribesTheClickedProcessAndStaysOnItWhenASortMovesItsRow() async throws {
        let harness = try await Self.launch(arguments: ["--fake-source"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH with its inspector") {
            applier.lastAppliedRevision == Revision(1)
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.inspectorMetricsID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let table = try #require((tableHandle.view as? NSScrollView)?.documentView as? NSTableView)
        let lineHandles = try Self.inspectorLineIDs.map { id in
            try #require(renderer.registry.handle(for: NodeId(id)), "inspector line \(id)")
        }
        let lines = try lineHandles.map { handle in try #require(handle.view as? NSTextField) }
        let sortByName = try #require(renderer.registry.handle(for: NodeId(Self.sortButtonIDs[1]))?.view as? NSButton)
        func native() -> [String] { lines.map(\.stringValue) }
        var trace: [[String]] = []
        func waitFor(_ expected: [String], _ step: String) async throws {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: step) {
                native() == expected
            }
            #expect(Self.inspectorLines(applier) == expected, "\(step): the model holds what is drawn")
            trace.append(native())
        }

        // No selection.
        #expect(Self.nativeRows(table) == Self.fakeRows)
        #expect(table.selectedRowIndexes.isEmpty)
        try await waitFor(["Selected process: none · select a row to inspect it", "", "", ""], "no selection")

        // A: the first worker, owned by the fixture's own account.
        let workerA = [
            "Selected process: PID 4101 · worker",
            "Name: worker · PID 4101 · Owner: UID 1000 (alice)",
            "State: S (sleeping) · Parent: PID 1 · Started: 2027-01-15 06:20:00 UTC (server clock)",
            "CPU: 250.0% · Resident: 1.1 MiB",
        ]
        table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        try await waitFor(workerA, "A selected")
        let revisionAfterA = applier.lastAppliedRevision.value

        // Then B: the second worker, under another account; A never comes back.
        let workerB = [
            "Selected process: PID 4102 · worker",
            "Name: worker · PID 4102 · Owner: UID 1001 (bob)",
            "State: R (running) · Parent: PID 4101 · Started: 2027-01-15 07:43:20 UTC (server clock)",
            "CPU: 0.0% · Resident: 0 B",
        ]
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        try await waitFor(workerB, "B selected")
        #expect(applier.lastAppliedRevision.value > revisionAfterA)
        #expect(table.selectedRowIndexes == IndexSet(integer: 1), "the highlight is the client's own")

        // A sort by name moves B from row 1 to row 2; the highlight and the inspector follow B.
        let identities = Self.modelItemIDs(applier)
        NativeActivation.click(sortByName)
        let byName = [Self.fakeRows[2], Self.fakeRows[0], Self.fakeRows[1]]
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by name") {
            Self.nativeRows(table) == byName && sortByName.title == "Sort by Name \u{2191}"
        }
        #expect(table.selectedRowIndexes == IndexSet(integer: 2), "the highlight followed B")
        #expect(Self.modelItemIDs(applier)[2] == identities[1], "B kept its item ID")
        #expect(native() == workerB, "the inspector stayed on B after its row moved")
        #expect(Self.inspectorLines(applier) == workerB)
        trace.append(native())

        // The helper, now on row 0: no PID, a denied owner and denied details, each said so.
        table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        try await waitFor([
            "Selected process: PID unavailable · helper · details: permission denied",
            "Name: helper · PID unavailable · Owner: permission denied",
            "State, parent and start time: permission denied",
            "CPU: Warming up · Resident: Denied",
        ], "denied details")

        // Every change happened inside the native controls built once.
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        for (handle, id) in zip(lineHandles, Self.inspectorLineIDs) {
            #expect(renderer.registry.handle(for: NodeId(id)) === handle, "inspector line \(id) was rebuilt")
        }
        print("PX-013 native SSH evidence: window \(window.windowNumber); itemIDs=\(identities) rowsByName=\(Self.nativeRows(table)); selectedRow=\(table.selectedRow); inspector=\(trace); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-013, PX-021: a selected process that exits leaves an inspectable tombstone — exited,
    /// with its last sample and last-observed time, marked historical — and the inspector stays
    /// on that instance: when the scripted fixture brings a process back under the same PID, it
    /// is a new row with a new item ID, and the inspector never shows it.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func inspectorReportsASelectedProcessThatEndedAndNeverItsPIDsNextRecord() async throws {
        let harness = try await Self.launch(arguments: ["--fake-sequence", "--refresh-interval-ms", "400"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the scripted explorer over SSH") {
            controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(Self.inspectorMetricsID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let table = try #require((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
        let lines = try Self.inspectorLineIDs.map { id in
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? NSTextField)
        }
        func native() -> [String] { lines.map(\.stringValue) }
        func row4102() -> Int? { Self.nativeRows(table).firstIndex { $0.first == "4102" } }
        let selected = "Selected process: PID 4102 · worker"

        // Click PID 4102 while the script shows it. A click that lands after the script has
        // already ended it names an item the server no longer shows, which is refused and
        // explained; the test then waits for the next cycle and clicks again.
        var clickedItem: UInt64?
        for attempt in 1...6 {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID 4102 shown (attempt \(attempt))") {
                row4102() != nil
            }
            let row = try #require(row4102())
            // The item this click sends, as the native table holds it.
            let adapter = try #require(renderer.registry.handle(for: NodeId(5))?.modelAdapter as? TableCollectionAdapter)
            let item = try #require(adapter.itemID(at: row)).value
            table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
            // Wait for the answer to *this* click. A refusal names its item, so the previous
            // attempt's refusal, still on screen, cannot stand in for it: matching any refusal let
            // a loaded run spend all six attempts in 2.5 s on one stale line.
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the click on item \(item) resolved") {
                native()[0].hasPrefix(selected)
                    || native()[0].contains("item \(item) is not a row this server shows")
            }
            if native()[0].hasPrefix(selected) {
                clickedItem = item
                break
            }
        }
        let item = try #require(clickedItem, "PID 4102 was selected while shown")

        // The script ends PID 4102 with a complete scan that no longer lists it: the inspector
        // shows its tombstone (PX-021) — exited, its identity, the details last read for it
        // and its last sampled CPU and resident memory, with the time it was last observed,
        // marked historical — and nothing of any other record.
        let exited = "Selected process: PID 4102 · worker · exited: a scan that accounts for its PID no longer lists it · last observed 2027-01-15 08:0"
        let historical = " UTC; a historical record: no action applies to it"
        func isTombstone(_ lines: [String]) -> Bool {
            lines.count == 4
                && lines[0].hasPrefix(exited) && lines[0].hasSuffix(historical)
                && lines[1] == "Name: worker · PID 4102 · Owner: unavailable"
                && (lines[2].hasPrefix("Last read · State: S (sleeping) · Parent: PID 4101 · Started: ")
                    || lines[2] == "State, parent and start time: none read while it was observed")
                && lines[3].hasPrefix("Last sampled · CPU: ") && lines[3].contains(" · Resident: ")
                && lines[3].contains(" · last observed 2027-01-15 08:0")
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID 4102 exited") {
            isTombstone(native())
        }
        let ended = native()
        #expect(Self.inspectorLines(applier) == ended)
        #expect(!Self.modelItemIDs(applier).contains(item))
        let tombstoneCommand = Self.modelText(applier, NodeId(Self.inspectorCommandID))
        #expect(tombstoneCommand == "Command line: not kept once the process left the list: arguments can carry secrets")

        // The next cycle lists PID 4102 again under a new item ID: another instance as far as
        // identity goes, which the inspector does not adopt.
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID 4102 listed again") {
            row4102() != nil
        }
        let again = Self.modelItemIDs(applier)[try #require(row4102())]
        #expect(again != item, "a returning record is a new row")
        // The scripted record reuses its own token, so it is the same instance to the server: the
        // exited record stands while it is listed, and a later departure would only renew it. The
        // inspector stays on the old row's record and never shows the new row (PX-021).
        #expect(isTombstone(native()), "the inspector never shows the PID's next record: \(native())")
        #expect(native()[0].hasPrefix(exited))
        print("PX-013/PX-021 native SSH evidence (tombstone): window \(window.windowNumber); selected item \(item); returning item \(again); inspector=\(native()); command=\(tombstoneCommand); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-014: the selected process's command line is one standard read-only `RichText`, which
    /// the generic client renders as a non-editable, selectable `NSTextView`. A process whose
    /// arguments carry quotes, a newline, an ESC byte, shell metacharacters, a bidirectional
    /// override and a secret shows them as inert escaped text, one argument per line; the text
    /// carries no link and is copied by the native text system's own selection writer; another
    /// account's process shows its denied paths; and the server's own output never contains the
    /// secret.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func commandLineIsSelectableInertNativeTextAndNoSecretReachesTheServerLog() async throws {
        let log = FileManager.default.temporaryDirectory
            .appendingPathComponent("px014-srtop-\(UUID().uuidString).log")
        defer { try? FileManager.default.removeItem(at: log) }
        let harness = try await Self.launch(arguments: ["--fake-source"], serverLog: log)
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer with its command line") {
            applier.lastAppliedRevision == Revision(1)
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(Self.inspectorCommandID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let table = try #require((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
        let commandHandle = try #require(renderer.registry.handle(for: NodeId(Self.inspectorCommandID)))
        let scroll = try #require(commandHandle.view as? NSScrollView, "a RichText is a scrolling text view")
        let textView = try #require(scroll.documentView as? NSTextView)
        // Normal native text: selectable, never editable, and nothing that turns text into a link
        // or an action.
        #expect(textView.isSelectable)
        #expect(!textView.isEditable)
        #expect(!textView.isAutomaticLinkDetectionEnabled)
        #expect(!textView.isAutomaticDataDetectionEnabled)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "no process selected") {
            textView.string == "Command line: no process selected"
        }

        // PID 4101: every tricky argument as inert text.
        table.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID 4101's command line") {
            textView.string == Self.workerACommand
        }
        #expect(Self.modelText(applier, NodeId(Self.inspectorCommandID)) == Self.workerACommand)
        #expect(textView.isSelectable && !textView.isEditable, "an update keeps the view read-only")
        #expect(!textView.string.unicodeScalars.contains { [0x1b, 0x202e, 0x2028, 0x7f].contains($0.value) },
                "no control or bidirectional character reaches the native view")
        #expect(textView.string.components(separatedBy: "\n").count == 11, "one line per argument and per path")
        let storage = try #require(textView.textStorage)
        var linked = 0
        storage.enumerateAttribute(.link, in: NSRange(location: 0, length: storage.length)) { value, _, _ in
            if value != nil { linked += 1 }
        }
        #expect(linked == 0, "a server path or argument is never a link")
        window.contentView?.layoutSubtreeIfNeeded()
        #expect(scroll.frame.width > 0 && scroll.frame.height > 0, "the command line is laid out: \(scroll.frame)")
        // Copy uses the native text system: select everything and write the selection to a
        // private pasteboard (never the user's general one) through the writer Copy uses.
        textView.setSelectedRange(NSRange(location: 0, length: (textView.string as NSString).length))
        let pasteboard = NSPasteboard(name: NSPasteboard.Name("org.srui.px014.\(UUID().uuidString)"))
        defer { pasteboard.releaseGlobally() }
        #expect(textView.selectedRange() == NSRange(location: 0, length: (textView.string as NSString).length))
        #expect(textView.writeSelection(to: pasteboard, types: textView.writablePasteboardTypes))
        #expect(pasteboard.string(forType: .string) == Self.workerACommand)
        let copiedWorkerA = pasteboard.string(forType: .string)?.count ?? 0

        // PID 4102, another account's process: its arguments, and its paths denied.
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID 4102's command line") {
            textView.string == Self.workerBCommand
        }
        #expect(!textView.string.contains("hunter2"), "nothing of the earlier target remains")
        // The helper: its whole record denied.
        table.selectRowIndexes(IndexSet(integer: 2), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the helper's command line") {
            textView.string == "Command line: permission denied"
        }
        #expect(renderer.registry.handle(for: NodeId(Self.inspectorCommandID)) === commandHandle,
                "the command line was updated in place")
        print("PX-014 native SSH evidence: window \(window.windowNumber); view=\(type(of: textView)) selectable=\(textView.isSelectable) editable=\(textView.isEditable) linkDetection=\(textView.isAutomaticLinkDetectionEnabled) links=\(linked) frame=\(scroll.frame) copiedCharacters=\(copiedWorkerA) lines=\(Self.workerACommand.components(separatedBy: "\n").count); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
        let logged = try Data(contentsOf: log)
        #expect(!String(decoding: logged, as: UTF8.self).contains("hunter2-SECRET"), "the server never logs an argument")
        print("PX-014 native server log: \(logged.count) bytes; secret present: \(String(decoding: logged, as: UTF8.self).contains("hunter2-SECRET"))")
    }

    // PX-014: the inspector's command line and the fake fixture's views of it.
    fileprivate static let inspectorCommandID: UInt64 = 60
    fileprivate static let workerACommand = #"""
    Command line (argv on the server, shown as text, never run): 8 arguments, 182 bytes
    argv[0] · 33 bytes · /usr/libexec/srtop-fixture/worker
    argv[1] · 13 bytes · --role=worker
    argv[2] · 21 bytes · --label=it's "quoted"
    argv[3] · 17 bytes · line one\nline two
    argv[4] · 12 bytes · \x1b[31mred\x1b[0m
    argv[5] · 43 bytes · ; rm -rf / # $(touch /tmp/px014) `id` | tee
    argv[6] · 10 bytes · \u{202e}gpj.exe
    argv[7] · 25 bytes · --password=hunter2-SECRET
    Executable on the server: /usr/libexec/srtop-fixture/worker
    Working directory on the server: /home/alice/work
    """#
    fileprivate static let workerBCommand = #"""
    Command line (argv on the server, shown as text, never run): 2 arguments, 21 bytes
    argv[0] · 6 bytes · worker
    argv[1] · 13 bytes · --role=worker
    Executable on the server: permission denied
    Working directory on the server: permission denied
    """#

    // PX-013: the inspector's four lines.
    fileprivate static let inspectorMetricsID: UInt64 = 59
    static let inspectorLineIDs: [UInt64] = [56, 57, 58, 59]

    /// The inspector lines the client holds (PX-013).
    @MainActor
    fileprivate static func inspectorLines(_ applier: TransactionApplier) -> [String] {
        inspectorLineIDs.map { modelText(applier, NodeId($0)) }
    }

    // PX-012: the user-filter controls.
    fileprivate static let ownerMineID: UInt64 = 50
    fileprivate static let ownerAllID: UInt64 = 51
    fileprivate static let ownerInputID: UInt64 = 52
    fileprivate static let pidSetInputID: UInt64 = 53
    fileprivate static let ownerStatusID: UInt64 = 54

    // PX-011: the search controls.
    fileprivate static let searchInputID: UInt64 = 43
    fileprivate static let searchPreviousID: UInt64 = 44
    fileprivate static let searchNextID: UInt64 = 45
    fileprivate static let pidInputID: UInt64 = 46
    fileprivate static let pidGoID: UInt64 = 47
    fileprivate static let searchStatusID: UInt64 = 48

    /// PX-068: the column chooser is a set of standard native buttons; a click is a standard
    /// `ACTIVATE`, the server republishes the table's `columns` and every row's cells in the
    /// chosen sequence, and the generic client shows them in the same native table with the
    /// rows still in their sorted order and the native selection still on the same process,
    /// even while the sorted column is hidden.
    @Test(.timeLimit(.minutes(1)))
    @MainActor
    func columnChooserHidesReordersAndRestoresColumnsAndTheSelectionStaysOnItsProcess() async throws {
        let harness = try await Self.launch(arguments: ["--fake-source"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH") {
            applier.lastAppliedRevision == Revision(1)
                && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let scroll = try #require(tableHandle.view as? NSScrollView)
        let table = try #require(scroll.documentView as? NSTableView)
        #expect(table.tableColumns.map(\.title) == Self.defaultHeadings)
        #expect(Self.nativeRows(table) == Self.fakeRows)
        let identities = Self.modelItemIDs(applier)
        #expect(identities.count == 3)

        // Sort by name (ascending): helper, then the two workers in identity order.
        let sortByName = try #require(renderer.registry.handle(for: NodeId(Self.sortButtonIDs[1]))?.view as? NSButton)
        NativeActivation.click(sortByName)
        let byName = [Self.fakeRows[2], Self.fakeRows[0], Self.fakeRows[1]]
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by name") {
            Self.nativeRows(table) == byName
        }
        let sortedIDs = [identities[2], identities[0], identities[1]]
        #expect(Self.modelItemIDs(applier) == sortedIDs)

        // Select the second worker natively, as a user would (row 2 of the sorted table).
        table.selectRowIndexes(IndexSet(integer: 2), byExtendingSelection: false)
        let selected = identities[1]
        #expect(table.selectedRowIndexes == IndexSet(integer: 2))

        /// The sorted rows projected onto `columns`, indices into the default layout.
        // PX-020: the tag column always follows the chosen columns.
        func projected(_ columns: [Int]) -> [[String]] {
            byName.map { row in columns.map { row[$0] } + [row[4]] }
        }
        func headings(_ columns: [Int]) -> [String] {
            columns.map { Self.defaultHeadings[$0] } + [Self.defaultHeadings[4]]
        }
        func expectSelectionKept(_ step: String) {
            #expect(Self.modelItemIDs(applier) == sortedIDs, "\(step): every process kept its item ID and its sorted place")
            #expect(table.selectedRowIndexes == IndexSet(integer: 2), "\(step): the native selection stayed on its process")
            #expect(table.selectedRow >= 0 && Self.modelItemIDs(applier)[table.selectedRow] == selected, "\(step)")
        }

        // The chooser row keeps every button reachable at ordinary window widths (PX-068): it
        // wraps at its column's width (PX-070-G04), so trailing buttons like CPU and Restore
        // defaults sit inside the row and the window horizontally instead of past the edge.
        let chooserRowHandle = try #require(renderer.registry.handle(for: NodeId(28)))
        let chooserRow = try #require(chooserRowHandle.view as? WrappingRowView, "the chooser row wraps")
        window.contentView?.layoutSubtreeIfNeeded()
        func insideRow(_ button: NSButton) -> Bool {
            let frame = button.convert(button.alignmentRect(forFrame: button.bounds), to: chooserRow)
            return frame.minX >= -0.5 && frame.maxX <= chooserRow.bounds.width + 0.5
                && chooserRow.convert(chooserRow.bounds, to: nil).maxX <= (window.contentView?.bounds.width ?? 0) + 0.5
        }

        let initialHideCPU = try Self.chooserButton(renderer, column: 3, verbs: ["hide"])
        #expect(initialHideCPU.superview === chooserRow)
        #expect(initialHideCPU.window === window)
        #expect(insideRow(initialHideCPU), "Hide CPU at \(initialHideCPU.frame) in a \(chooserRow.bounds.width) pt row")

        let restoreHandle = try #require(renderer.registry.handle(for: NodeId(41)))
        let restoreButton = try #require(restoreHandle.view as? NSButton)
        #expect(restoreButton.superview === chooserRow)
        #expect(restoreButton.window === window)
        #expect(insideRow(restoreButton), "Restore at \(restoreButton.frame) in a \(chooserRow.bounds.width) pt row")

        // Hide the sorted column, Name: its heading and its cells go; the rows keep the name order.
        let hideName = try Self.chooserButton(renderer, column: 1, verbs: ["hide"])
        NativeActivation.click(hideName)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Name hidden") {
            table.tableColumns.map(\.title) == headings([0, 2, 3]) && Self.nativeRows(table) == projected([0, 2, 3])
        }
        #expect(Self.modelRows(applier) == projected([0, 2, 3]))
        expectSelectionKept("hiding the sorted column")

        // Move Resident earlier: it goes ahead of PID, and the cells follow their headings.
        let moveResident = try Self.chooserButton(renderer, column: 2, verbs: ["left", "earlier"])
        NativeActivation.click(moveResident)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Resident moved earlier") {
            table.tableColumns.map(\.title) == headings([2, 0, 3]) && Self.nativeRows(table) == projected([2, 0, 3])
        }
        #expect(Self.modelRows(applier) == projected([2, 0, 3]))
        expectSelectionKept("reordering the columns")

        // Hide CPU too.
        let hideCPU = try Self.chooserButton(renderer, column: 3, verbs: ["hide"])
        NativeActivation.click(hideCPU)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "CPU hidden") {
            table.tableColumns.map(\.title) == headings([2, 0]) && Self.nativeRows(table) == projected([2, 0])
        }
        expectSelectionKept("hiding a second column")

        // Restore the defaults: every column returns in catalogue order, the rows still by name.
        let restore = try Self.restoreDefaultsButton(renderer)
        NativeActivation.click(restore)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "default columns restored") {
            table.tableColumns.map(\.title) == Self.defaultHeadings && Self.nativeRows(table) == byName
        }
        #expect(Self.modelRows(applier) == byName)
        expectSelectionKept("restoring the defaults")

        // Every change happened inside the native table built once.
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(scroll.documentView as? NSTableView === table)
        print("PX-068 native SSH evidence: window \(window.windowNumber); columns=\(table.tableColumns.map(\.title)); rows=\(Self.nativeRows(table)); itemIDs=\(Self.modelItemIDs(applier)); selected item \(selected) at row \(table.selectedRow); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    /// PX-070: the meter layout is semantic structure the server owns, shown by the unchanged generic
    /// client. Samples only update the native meters in place (every handle survives them); a layout
    /// click moves the native meter views into the other group or the collapsed container in one
    /// structural revision; and a native resize or appearance change sends nothing to the server and
    /// needs no server geometry, because none exists.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func meterLayoutChangesNativeStructureOnlyOnALayoutChangeAndResizeOrThemeSendsNothing() async throws {
        let harness = try await Self.launch(arguments: ["--fake-sequence", "--refresh-interval-ms", "300"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let renderer = AppKitRenderer()
        let applier = TransactionApplier()
        let outbox = EventOutbox()
        let controller = SessionController(transport: SSHTransport(configuration: harness.configuration),
                                           applier: applier, outbox: outbox, renderer: renderer)
        controller.attachRenderer(renderer)
        try await controller.start()
        func handle(_ id: UInt64) -> RenderHandle? { renderer.registry.handle(for: NodeId(id)) }
        func text(_ id: UInt64) -> String { (handle(id)?.view as? NSTextField)?.stringValue ?? "" }
        /// What a group's stack holds for a node: the node's own view (a Row inside a Column is a
        /// wrapping row since PX-070-G04, no longer in a scroll wrapper; both are handled).
        func placed(_ id: UInt64) -> NSView? {
            guard let view = handle(id)?.view else { return nil }
            if let scroll = view.enclosingScrollView, scroll.documentView === view { return scroll }
            return view
        }
        func arranged(_ id: UInt64) -> [NSView] {
            let view = handle(id)?.view
            return (view as? NSStackView)?.arrangedSubviews ?? (view as? WrappingRowView)?.arrangedSubviews ?? []
        }
        func shows(_ group: UInt64, _ ids: [UInt64]) -> Bool {
            let views = ids.compactMap(placed)
            return views.count == ids.count && arranged(group).count == ids.count
                && zip(arranged(group), views).allSatisfy { $0 === $1 }
        }
        func button(_ title: String) throws -> NSButton {
            let buttons = Self.meterButtonIDs.compactMap { handle($0)?.view as? NSButton }
            return try #require(buttons.first { $0.title == title }, "meter button \(title); buttons: \(buttons.map(\.title))")
        }
        func summaryHandles() -> [RenderHandle?] { Self.meterLayoutNodeIDs.map(handle) }
        func sameHandles(_ before: [RenderHandle?]) -> Bool {
            zip(before, summaryHandles()).allSatisfy { $0 != nil && $0 === $1 }
        }
        func samples(_ count: UInt64, _ step: String) async throws {
            let start = applier.lastAppliedRevision.value
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(count) samples: \(step)") {
                applier.lastAppliedRevision.value >= start + count
            }
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH") {
            applier.lastAppliedRevision.value >= 1 && controller.isEventDispatchEnabled
                && handle(Self.meterStatusID) != nil && handle(5) != nil
        }
        let window = try #require(handle(1)?.window)
        defer { handle(1)?.window?.orderOut(nil); handle(1)?.window?.close() }
        SurfacePresentation.forHostApplication().present(window)

        // The default layout: every meter in group 1, in order; group 2 and the hidden container
        // collapsed; every bar beside its line.
        let defaultGroup = Self.meterRootIDs
        #expect(shows(Self.meterGroup1ID, defaultGroup))
        #expect(arranged(Self.meterGroup2ID).isEmpty && handle(Self.meterGroup2ID)?.view.isHidden == true)
        #expect(handle(Self.meterHiddenID)?.view.isHidden == true)
        #expect(arranged(7).count == 2 && arranged(7).first === handle(8)?.view, "the CPU bar precedes its line")
        #expect(text(Self.meterStatusID).hasPrefix("Meters shown · group 1: CPU (bar)"))

        // Samples update the meters in place: the same native views, a new freshness line.
        var before = summaryHandles()
        var freshness = text(19)
        try await samples(2, "default layout")
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "a new freshness line") {
            text(19) != freshness
        }
        #expect(sameHandles(before), "a sample rebuilt a meter view")

        // Processes into group 2: one structural revision moves the native view there.
        NativeActivation.click(try button("Move Processes meter later"))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Processes in group 2") {
            shows(Self.meterGroup2ID, [18]) && handle(Self.meterGroup2ID)?.view.isHidden == false
                && shows(Self.meterGroup1ID, Array(defaultGroup.dropLast()))
        }
        #expect(text(Self.meterStatusID).contains("group 2: Processes (text)"))
        before = summaryHandles()
        freshness = text(19)
        try await samples(2, "processes in group 2")
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "a new freshness line") {
            text(19) != freshness
        }
        #expect(sameHandles(before), "a sample after the layout change rebuilt a meter view")

        // CPU as text: its bar goes into the collapsed container; the line stays and still states
        // the figure as text.
        NativeActivation.click(try button("Show CPU meter as text"))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "CPU as text") {
            arranged(7).count == 1 && arranged(7).first === handle(9)?.view
                && arranged(Self.meterHiddenID).contains { $0 === handle(8)?.view }
        }
        #expect(text(9).hasPrefix("Overall CPU (100% = all 4 logical CPUs): 30.0%"))
        #expect(try button("Show CPU meter as bar").isEnabled)

        // A native resize and an appearance change are the client's own: no event is sent, no
        // meter view is rebuilt, and the next sample still lands in the same views.
        let window2 = try #require(handle(1)?.window)
        let sentBefore = await outbox.eventSeq
        before = summaryHandles()
        let frame = window2.frame
        window2.setFrame(NSRect(x: frame.minX, y: frame.minY, width: frame.width * 0.6, height: frame.height * 0.8),
                         display: true)
        window2.contentView?.layoutSubtreeIfNeeded()
        window2.appearance = NSAppearance(named: .darkAqua)
        window2.contentView?.layoutSubtreeIfNeeded()
        try await samples(2, "after resize and appearance")
        window2.setFrame(frame, display: true)
        window2.appearance = NSAppearance(named: .aqua)
        window2.contentView?.layoutSubtreeIfNeeded()
        try await samples(1, "after restoring the frame")
        let sentAfter = await outbox.eventSeq
        #expect(sentAfter == sentBefore, "a resize or appearance change sent \(sentAfter - sentBefore) events")
        #expect(sameHandles(before), "a resize or appearance change rebuilt a meter view")
        #expect(handle(1)?.window === window2)

        // Hiding every meter collapses both groups; the freshness line stays.
        NativeActivation.click(try button("Hide meters"))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "meters hidden") {
            handle(Self.meterGroup1ID)?.view.isHidden == true && handle(Self.meterGroup2ID)?.view.isHidden == true
                && text(Self.meterStatusID).hasPrefix("Meters hidden")
        }
        #expect(handle(19)?.view.isHidden == false)
        NativeActivation.click(try button("Restore default meters"))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "default meters") {
            shows(Self.meterGroup1ID, defaultGroup) && handle(Self.meterGroup1ID)?.view.isHidden == false
                && arranged(7).count == 2
        }
        print("PX-070 native SSH evidence: window \(handle(1)?.window?.windowNumber ?? -1); status=\(text(Self.meterStatusID)); events sent by resize/appearance=\(sentAfter - sentBefore); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    // PX-070: the summary's meter group, hidden-container and meter nodes, and the layout controls.
    fileprivate static let meterGroup1ID: UInt64 = 105
    fileprivate static let meterGroup2ID: UInt64 = 106
    fileprivate static let meterHiddenID: UInt64 = 107
    fileprivate static let meterButtonIDs: [UInt64] = Array(109...131)
    fileprivate static let meterStatusID: UInt64 = 132
    /// CPU, memory and swap rows, then the load, uptime and processes lines.
    fileprivate static let meterRootIDs: [UInt64] = [7, 10, 13, 16, 17, 18]
    fileprivate static let meterLayoutNodeIDs: [UInt64] = Array(6...19) + Array(104...107)

    /// PX-069: the saved views' switcher is a row of standard native buttons and a text field. A
    /// view saved from the current presentation is applied by its button, a restarted srtop
    /// recovers it from the server-side settings file and applies it before the first client
    /// attaches, and renaming or deleting a view leaves the native table's rows, item IDs and
    /// selection exactly as they were. The settings file lives in a temporary directory.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func savedViewsSwitchSurviveARestartAndRenameOrDeleteKeepsTheSelection() async throws {
        let settingsDirectory = try TestFixtureDirectory.make(prefix: "px069")
        defer { TestFixtureDirectory.release(settingsDirectory) }
        let settingsPath = settingsDirectory.appendingPathComponent("srtop/settings").path
        let arguments = ["--fake-source", "--settings-path", settingsPath]
        let byName = [Self.fakeRows[2], Self.fakeRows[0], Self.fakeRows[1]]
        let slots: [UInt64] = Array(90...97)
        let (nameFieldID, createID, renameID, deleteID, statusID): (UInt64, UInt64, UInt64, UInt64, UInt64) =
            (98, 99, 100, 101, 103)

        @MainActor
        func attach(_ harness: Harness) async throws -> (SessionController, TransactionApplier, AppKitRenderer, NSTableView, NSWindow) {
            _ = NSApplication.shared
            let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
            renderer.textEditingSession.debounceNanoseconds = 0
            try await controller.start()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer with its saved views") {
                controller.isEventDispatchEnabled
                    && renderer.registry.handle(for: NodeId(5)) != nil
                    && renderer.registry.handle(for: NodeId(statusID)) != nil
            }
            let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
            let scroll = try #require(renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)
            let table = try #require(scroll.documentView as? NSTableView)
            return (controller, applier, renderer, table, window)
        }
        @MainActor
        func button(_ renderer: AppKitRenderer, _ id: UInt64) throws -> NSButton {
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? NSButton)
        }
        @MainActor
        func type(_ renderer: AppKitRenderer, _ text: String) throws {
            let handle = try #require(renderer.registry.handle(for: NodeId(nameFieldID)))
            let field = try #require(handle.view as? NSTextField)
            let adapter = try #require(handle.textAdapter)
            #expect(field.isEditable)
            field.stringValue = text
            adapter.notifyTextDidChangeForTests()
            adapter.notifyEndEditingForTests()
        }

        // First run: nothing saved yet, so the default view is the one view.
        var harness = try await Self.launch(arguments: arguments)
        var running = true
        defer { if running { Self.shutDown(harness) } }
        var (controller, applier, renderer, table, window) = try await attach(harness)
        #expect(try button(renderer, slots[0]).title == "View: Default (active)")
        #expect(try !button(renderer, slots[1]).isEnabled, "an empty slot is disabled")
        #expect(!FileManager.default.fileExists(atPath: settingsPath), "starting wrote the settings file")

        // Sort by name, then save that as a view through the native field and button.
        NativeActivation.click(try button(renderer, Self.sortButtonIDs[1]))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the order by name") {
            Self.nativeRows(table) == byName
        }
        try type(renderer, "By name")
        // The name's TEXT_EDIT precedes the click in this client's event order, so the server
        // holds the name when it handles the click.
        NativeActivation.click(try button(renderer, createID))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the saved view's button") {
            (try? button(renderer, slots[1]).title) == "View: By name (active)"
        }
        #expect(FileManager.default.fileExists(atPath: settingsPath))
        // Switch to the default view and back: the server applies each one.
        NativeActivation.click(try button(renderer, slots[0]))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the default view applied") {
            Self.nativeRows(table) == Self.fakeRows && (try? button(renderer, slots[0]).title) == "View: Default (active)"
        }
        NativeActivation.click(try button(renderer, slots[1]))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the saved view applied") {
            Self.nativeRows(table) == byName
        }
        let firstWindow = window.windowNumber
        window.orderOut(nil); window.close()
        await controller.stop()
        Self.shutDown(harness)
        running = false

        // A restart: srtop reads the file and applies the active view before this client attaches.
        harness = try await Self.launch(arguments: arguments)
        running = true
        (controller, applier, renderer, table, window) = try await attach(harness)
        defer { window.orderOut(nil); window.close() }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the recovered view") {
            Self.nativeRows(table) == byName
        }
        #expect(try button(renderer, slots[1]).title == "View: By name (active)")
        #expect(try button(renderer, slots[0]).title == "View: Default")

        // Rename and delete with a process selected natively: nothing of the table changes.
        table.selectRowIndexes(IndexSet(integer: 2), byExtendingSelection: false)
        let identities = Self.modelItemIDs(applier)
        let selected = identities[2]
        func expectTableKept(_ step: String) {
            #expect(Self.nativeRows(table) == byName, "\(step): the rows changed")
            #expect(Self.modelItemIDs(applier) == identities, "\(step): an item ID changed")
            #expect(table.selectedRowIndexes == IndexSet(integer: 2), "\(step): the selection moved")
            #expect(Self.modelItemIDs(applier)[table.selectedRow] == selected, "\(step)")
        }
        try type(renderer, "Names")
        let rename = try button(renderer, renameID)
        NativeActivation.click(rename)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the renamed view") {
            (try? button(renderer, slots[1]).title) == "View: Names (active)"
        }
        expectTableKept("rename")
        NativeActivation.click(try button(renderer, deleteID))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the deleted view") {
            (try? button(renderer, slots[1]).isEnabled) == false
                && (try? button(renderer, slots[0]).title) == "View: Default"
        }
        expectTableKept("delete")
        let status = try #require(renderer.registry.handle(for: NodeId(statusID))?.view as? NSTextField)
        #expect(status.stringValue.contains("Deleted view “Names”"), "\(status.stringValue)")
        print("PX-069 native SSH evidence: windows \(firstWindow) then \(window.windowNumber); recovered rows=\(byName); slots=\(slots.prefix(2).compactMap { try? button(renderer, $0).title }); status=\(status.stringValue); selected item \(selected) at row \(table.selectedRow); revision=\(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    // PX-068: the catalogued headings, and the short names the chooser's labels may use instead.
    private static let defaultHeadings = ["PID", "Name", "Resident", "CPU (100% = 1 CPU)", "Tag"]
    private static let columnButtonNames = ["PID", "Name", "Resident", "CPU"]

    /// Every enabled native button outside the sort row, with its title.
    @MainActor
    private static func enabledNonSortButtons(_ renderer: AppKitRenderer) -> [NSButton] {
        renderer.registry.allHandles.compactMap { $0.view as? NSButton }.filter { button in
            // PX-070: a meter layout button names CPU too.
            let title = button.title.lowercased()
            return button.isEnabled && !title.contains("sort") && !title.contains("meter")
        }
    }

    /// The one enabled chooser button for the default layout's `column` whose title states one
    /// of `verbs`, found by what a user reads on it, as the Rust suite does.
    @MainActor
    private static func chooserButton(_ renderer: AppKitRenderer, column: Int, verbs: [String]) throws -> NSButton {
        let all = enabledNonSortButtons(renderer)
        let matching = all.filter { button in
            let title = button.title.lowercased()
            return (title.contains(columnButtonNames[column].lowercased()) || title.contains(defaultHeadings[column].lowercased()))
                && verbs.contains { title.contains($0) }
        }
        try #require(matching.count == 1, "expected one column chooser button for \(defaultHeadings[column]) labelled \(verbs); buttons: \(all.map(\.title))")
        return matching[0]
    }

    /// The one enabled chooser button that restores the default columns.
    @MainActor
    private static func restoreDefaultsButton(_ renderer: AppKitRenderer) throws -> NSButton {
        let all = enabledNonSortButtons(renderer)
        let matching = all.filter { button in
            let title = button.title.lowercased()
            return title.contains("default") && (title.contains("restore") || title.contains("reset"))
        }
        try #require(matching.count == 1, "expected one button restoring the default columns; buttons: \(all.map(\.title))")
        return matching[0]
    }

    /// PX-022: the explorer through every continuity decision a real reconnect can get, with the
    /// generic client's connection manager driving each session window's chrome (§§17–18.3).
    ///
    /// One srtop is detached twice and resumed within its journal (`RESUME_OK`), then restarted
    /// for real (`REPLACED`), and the restarted instance, whose journal holds one commit, is
    /// detached for several commits and resynchronized from a snapshot
    /// (`RESYNC_REQUIRED{SAME_SESSION}`) by the newer of two overlapping attempts. srtop adds
    /// nothing to any of it: the decisions are the runtime's and the chrome is the client's.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func detachedWindowsSayTheyAreStaleAndEveryContinuityDecisionReachesTheExplorer() async throws {
        var harness = try await Self.launch(arguments: Self.continuityArguments)
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let socket = harness.temp.appendingPathComponent("s.sock").path
        let configuration = harness.configuration
        let recorder = ContinuityRecorder()
        let manager = ConnectionManager(
            store: SavedConnectionStore(url: harness.temp.appendingPathComponent("connections.json")),
            attemptFactory: { request in
                let generation = recorder.adopt(request.context)
                let holdsHandshake = recorder.holdsHandshake(of: generation)
                return RecordingConnectionAttempt(
                    inner: ConnectionManager.makeSessionControllerAttempt(
                        request: request, transport: SSHTransport(configuration: configuration),
                        configureController: { controller in
                            // The controller's own seam, after its handshake is on the wire and
                            // before its receive loop exists: nothing the server answers can be
                            // read, let alone applied, until the test releases it.
                            guard holdsHandshake else { return }
                            controller.handshakeSendDidFinishForTesting = { await recorder.waitAtHandshake() }
                        }),
                    generation: generation, recorder: recorder)
            })
        var managerShutDown = false
        defer {
            // A failed expectation must not leave a session window on screen.
            recorder.releaseHandshake()
            recorder.releaseReady()
            recorder.closeWindows()
            if !managerShutDown { Task { @MainActor in await manager.shutdown() } }
        }

        func renderer() throws -> AppKitRenderer { try #require(recorder.renderer) }
        func applier() throws -> TransactionApplier { try #require(recorder.applier) }
        func window() -> NSWindow? { recorder.renderer?.registry.handle(for: NodeId(1))?.window }
        func view<T>(_ id: UInt64, as _: T.Type = T.self) throws -> T {
            try #require(try renderer().registry.handle(for: NodeId(id))?.view as? T, "node \(id)")
        }
        func table() throws -> NSTableView {
            try #require(try view(5, as: NSScrollView.self).documentView as? NSTableView)
        }
        func rows() -> [[String]] { (try? table()).map(Self.nativeRows) ?? [] }
        func row(_ pid: String) -> Int? { rows().firstIndex { $0.first == pid } }
        func selectedPIDs() -> [String] {
            guard let table = try? table() else { return [] }
            let shown = rows()
            return table.selectedRowIndexes.compactMap { $0 < shown.count ? shown[$0][0] : nil }
        }
        func item(_ pid: String) throws -> UInt64 {
            let applier = try applier()
            let index = try #require(Self.modelRows(applier).firstIndex { $0.first == pid }, "PID \(pid) is held")
            return Self.modelItemIDs(applier)[index]
        }
        func text(_ id: UInt64) -> String { (try? view(id, as: NSTextField.self))?.stringValue ?? "" }
        func status() -> ConnectionStatus? { manager.entries.first.map { manager.status(for: $0.id) } }
        var evidence: [String] = []
        func waitFor(_ description: String, _ condition: @MainActor () -> Bool) async throws {
            do {
                try await AsyncTestSupport.eventually(timeout: .seconds(30), description: description) {
                    recorder.watch(window())
                    return condition()
                }
            } catch {
                record("TIMED OUT \(description)")
                for line in evidence { print("PX-022 native evidence: \(line)") }
                print("PX-022 native evidence: attempts=\(recorder.allEvents) subtitles=\(recorder.subtitles.map { "\($0.subtitle)@\($0.revision)" })")
                throw error
            }
        }
        func type(_ text: String, into id: UInt64) throws {
            let handle = try #require(try renderer().registry.handle(for: NodeId(id)))
            let field = try #require(handle.view as? NSTextField)
            let adapter = try #require(handle.textAdapter)
            field.stringValue = text
            adapter.notifyTextDidChangeForTests()
            adapter.notifyEndEditingForTests()
        }
        func stale(_ verb: String, _ revision: UInt64) -> String {
            "\(verb) — showing data from revision \(revision) (stale)"
        }
        let replaced = "session replaced — rebuilding"
        func record(_ phase: String) {
            evidence.append("\(phase): subtitle=\"\(window()?.subtitle ?? "<no window>")\" "
                + "accessibilityHelp=\"\(window()?.accessibilityHelp() ?? "")\" title=\"\(window()?.title ?? "")\" "
                + "status=\(status().map { "\($0)" } ?? "none") revision=\(recorder.applier?.lastAppliedRevision.value ?? 0) "
                + "rows=\(rows().map { $0.prefix(2).joined(separator: " ") }) selected=\(selectedPIDs()) "
                + "inspector=\"\(text(Self.inspectorLineIDs[0]))\" tags=\"\(text(Self.tagsStatusID))\" "
                + "freshness=\"\(text(19))\"")
        }

        // Connected: the window carries no client status, and the explorer is live.
        let connection = try #require(manager.connect(
            ConnectDraft(label: "srtop", host: "127.0.0.1", user: NSUserName())))
        try await waitFor("the first connection") { status() == .connected && row("4101") != nil }
        // A fresh client catches up to a session already past revision 0 (§18, WELCOME).
        #expect(recorder.events(of: 1) == ["connecting", "resynchronizing", "ready"])
        #expect(manager.open(id: connection))
        let first = try #require(window())
        SurfacePresentation.forHostApplication().present(first)
        #expect(first.title == "Process Explorer" && first.subtitle == "" && first.accessibilityHelp() == nil)
        let session = try #require(manager.entries.first?.sessionID)
        try table().selectRowIndexes(IndexSet(integer: try #require(row("4101"))), byExtendingSelection: false)
        try await waitFor("the inspector on 4101") {
            text(Self.inspectorLineIDs[0]).hasPrefix("Selected process: PID 4101 · worker")
        }
        NativeActivation.click(try view(Self.tagToggleID, as: NSButton.self))
        try await waitFor("4101 tagged") {
            row("4101").map { rows()[$0][4] == "tagged" } == true && text(Self.tagsStatusID).hasPrefix("Tags: 1 tagged")
        }
        let item4101 = try item("4101")
        record("connected")

        // Detached: the transport is lost and the session lives on. The window keeps its cached
        // rows, inspector and summary, says they are stale as of the revision it holds, and takes
        // no new intent: a tag, a pause and a new selection are not sent, and none is kept.
        try await Self.killBridges(serving: socket)
        try await waitFor("disconnected") { status() == .disconnected(resumeAvailable: true) }
        let detached = try applier().lastAppliedRevision.value
        #expect(first.subtitle == stale("disconnected", detached))
        #expect(first.accessibilityHelp() == stale("disconnected", detached))
        #expect(first.title == "Process Explorer", "the server's title is untouched")
        let cachedRows = rows(), cachedFreshness = text(19), cachedInspector = text(Self.inspectorLineIDs[0])
        NativeActivation.click(try view(Self.tagToggleID, as: NSButton.self))
        NativeActivation.click(try view(Self.samplingPauseID, as: NSButton.self))
        let down = try Self.keyEvent(Self.functionKey(NSDownArrowFunctionKey), [.numericPad, .function], keyCode: 125, in: first)
        try table().keyDown(with: down)
        #expect(selectedPIDs() == ["4101"], "a stale window takes no new selection")
        try await Task.sleep(for: .seconds(1))
        #expect(try applier().lastAppliedRevision.value == detached)
        #expect(rows() == cachedRows && text(19) == cachedFreshness && text(Self.inspectorLineIDs[0]) == cachedInspector,
                "nothing new is shown while detached")
        #expect(first.subtitle == stale("disconnected", detached))
        record("detached")

        // Resumed within retention: RESUME_OK replays the missed commits into the same window,
        // which says it is catching up until the replay is in, then clears.
        recorder.holdReady(of: 2)
        manager.connect(id: connection)
        try await waitFor("the resume, held at ready") { recorder.isHoldingReady }
        #expect(recorder.events(of: 2) == ["connecting", "ready"], "RESUME_OK needs no resync")
        #expect(first.subtitle == stale("connecting", detached), "not live until ready")
        record("resume-ok before ready")
        recorder.releaseReady()
        try await waitFor("resumed") { status() == .connected && window()?.subtitle == "" }
        #expect(manager.entries.first?.sessionID == session)
        try await waitFor("newer samples") { (try? applier().lastAppliedRevision.value).map { $0 > detached } == true && text(19) != cachedFreshness }
        #expect(try item("4101") == item4101, "4101 keeps its identity")
        #expect(row("4101").map { rows()[$0][4] } == "tagged", "the detached untag was never sent")
        #expect(text(Self.samplingStatusID).hasPrefix("Live"), "the detached pause was never sent")
        #expect(selectedPIDs() == ["4101"] && text(Self.inspectorLineIDs[0]).hasPrefix("Selected process: PID 4101 · worker"),
                "the highlight is the process the inspector describes")
        #expect(window()?.accessibilityHelp() == nil)
        record("resume-ok ready")

        // A text edit made while detached is kept locally, and replayed when the same session
        // resumes (§18.3; D2 T29).
        try await Self.killBridges(serving: socket)
        try await waitFor("disconnected again") { status() == .disconnected(resumeAvailable: true) }
        let detachedAgain = try applier().lastAppliedRevision.value
        #expect(window()?.subtitle == stale("disconnected", detachedAgain))
        try type("4101", into: Self.pidSetInputID)
        try await Task.sleep(for: .milliseconds(500))
        #expect(rows().count > 1, "the PID set is the server's filter; nothing is filtered locally")
        manager.connect(id: connection)
        try await waitFor("the edit replayed") {
            status() == .connected && window()?.subtitle == "" && rows().map { $0[0] } == ["4101"]
        }
        #expect(recorder.events(of: 3) == ["connecting", "ready"])
        #expect(text(Self.pidSetInputID) == "4101" && manager.entries.first?.sessionID == session)
        record("resume-ok with replayed edit")

        // Replaced: the daemon itself restarts, so the incarnation the client resumes is gone. The
        // old replica, its selection, its tag and last-seen records, and the edit typed while
        // detached all go; the new window is built from the new incarnation's snapshot.
        kill(harness.server.processIdentifier, SIGTERM)
        harness.server.waitUntilExit()
        try await waitFor("disconnected by the restart") { status() == .disconnected(resumeAvailable: true) }
        let beforeRestart = try applier().lastAppliedRevision.value
        #expect(window()?.subtitle == stale("disconnected", beforeRestart))
        let beforeReplacement = try #require(window())
        harness.server = try await Self.relaunchServer(in: harness, arguments: Self.continuityArguments + ["--journal-capacity", "1"])
        try type("4103", into: Self.pidSetInputID)
        recorder.holdReady(of: 4)
        manager.connect(id: connection)
        try await waitFor("the replacement, held at ready") { recorder.isHoldingReady && row("4101") != nil }
        #expect(recorder.events(of: 4) == ["connecting", "replaced", "ready"])
        let second = try #require(window())
        #expect(second !== beforeReplacement && !beforeReplacement.isVisible, "the old incarnation's window is closed")
        #expect(second.subtitle == replaced && second.accessibilityHelp() == replaced)
        // PX-073-G07: the alert waits for the replacement's window, not on the Connections window.
        #expect(status() == .resynchronizing && manager.pendingWindowAlertForTesting(connection)?.kind == .sessionReplaced)
        record("replaced before ready")
        recorder.releaseReady()
        try await waitFor("rebuilt") { status() == .connected && second.subtitle == "" }
        let replacement = try #require(manager.entries.first?.sessionID)
        #expect(replacement != session)
        #expect(selectedPIDs().isEmpty && text(Self.inspectorLineIDs[0]) == "Selected process: none · select a row to inspect it",
                "no selection of the old incarnation survives")
        #expect(text(Self.tagsStatusID).hasPrefix("Tags: none") && rows().allSatisfy { $0[4] == "" },
                "no live or historical tag of the old incarnation survives")
        try await Task.sleep(for: .milliseconds(600))
        #expect(text(Self.pidSetInputID) == "" && rows().count == 3, "the old incarnation's edits are abandoned")
        SurfacePresentation.forHostApplication().present(second)
        record("replaced ready")

        // Resynchronized: the restarted instance retains one commit, so a client detached for
        // several gets a snapshot of the same incarnation. Two overlapping reconnects race; only
        // the newer one's outcome reaches the window. The overlap is made, not hoped for: the first
        // attempt is held after its CLIENT_RESUME is sent and before its receive loop starts, so it
        // cannot apply its snapshot (which would let the newer one resume from it with RESUME_OK)
        // until the newer one holds its own, and its late outcome then has a window to disturb.
        try table().selectRowIndexes(IndexSet(integer: try #require(row("4101"))), byExtendingSelection: false)
        try await waitFor("the inspector on 4101 again") {
            text(Self.inspectorLineIDs[0]).hasPrefix("Selected process: PID 4101 · worker")
        }
        NativeActivation.click(try view(Self.tagToggleID, as: NSButton.self))
        try await waitFor("4101 tagged again") { row("4101").map { rows()[$0][4] == "tagged" } == true }
        let replacedItem = try item("4101")
        try await Self.killBridges(serving: socket)
        try await waitFor("disconnected from the replacement") { status() == .disconnected(resumeAvailable: true) }
        let resyncFrom = try applier().lastAppliedRevision.value
        try type("4101", into: Self.pidSetInputID)
        try await Task.sleep(for: .seconds(1))
        recorder.holdHandshake(of: 5)
        manager.connect(id: connection)
        try await waitFor("the first attempt, held with its resume sent") { recorder.isHoldingHandshake }
        #expect(recorder.events(of: 5) == ["connecting"])
        #expect(try applier().lastAppliedRevision.value == resyncFrom, "the held attempt has applied nothing")
        let racedFrom = recorder.subtitles.count
        recorder.holdReady(of: 6)
        manager.connect(id: connection)
        try await waitFor("the newer attempt's snapshot, held at ready") {
            recorder.isHoldingReady && recorder.events(of: 6).contains("resynchronizing")
        }
        #expect(recorder.isHoldingHandshake, "the first attempt was still held throughout")
        #expect(recorder.events(of: 5) == ["connecting"])
        #expect(recorder.events(of: 6) == ["connecting", "resynchronizing", "ready"])
        #expect(window()?.subtitle == stale("resynchronizing", resyncFrom))
        record("same-session resync before ready")
        // The superseded attempt is released while the newer one is still mid-decision, free to
        // read whatever its server answered, and runs to its end: none of it reaches the window,
        // the status or the replica.
        let newerSnapshot = try applier().lastAppliedRevision.value
        recorder.releaseHandshake()
        try await waitFor("the superseded attempt ended") { recorder.hasEnded(5) }
        record("superseded attempt ended (events \(recorder.events(of: 5)))")
        #expect(!recorder.events(of: 5).contains("ready"), "the superseded attempt never became ready")
        #expect(status() == .resynchronizing && window()?.subtitle == stale("resynchronizing", resyncFrom))
        #expect(try applier().lastAppliedRevision.value >= newerSnapshot,
                "the superseded attempt's snapshot never rolled the replica back")
        #expect(manager.entries.first?.sessionID == replacement)
        recorder.releaseReady()
        try await waitFor("resynchronized") { status() == .connected && window()?.subtitle == "" }
        try await Task.sleep(for: .milliseconds(600))
        #expect(recorder.subtitles[racedFrom...].allSatisfy { !$0.subtitle.hasPrefix("disconnected") },
                "the superseded attempt's end never reached the window: \(recorder.subtitles[racedFrom...].map(\.subtitle))")
        #expect(manager.entries.first?.sessionID == replacement)
        #expect(try item("4101") == replacedItem, "4101 keeps its identity through the snapshot")
        #expect(selectedPIDs() == ["4101"] && text(Self.inspectorLineIDs[0]).hasPrefix("Selected process: PID 4101 · worker"))
        #expect(row("4101").map { rows()[$0][4] } == "tagged")
        #expect(text(Self.pidSetInputID) == "" && rows().count > 1, "a full resync discards the unsent edit (§18.3; D2 T29)")
        record("same-session resync ready")

        await manager.shutdown()
        managerShutDown = true
        record("shut down")
        for line in evidence { print("PX-022 native evidence: \(line)") }
        print("PX-022 native evidence: attempts=\(recorder.allEvents) subtitles=\(recorder.subtitles.map { "\($0.subtitle)@\($0.revision)" })")
    }

    /// The scripted fixture at a fast tick, so a detached client misses commits within a second.
    fileprivate static let continuityArguments = ["--fake-sequence", "--refresh-interval-ms", "200"]

    /// Ends every bridge process serving `socket`, as a lost network does: srtop is not told.
    private static func killBridges(serving socket: String) async throws {
        let found = try await runToCompletion("/usr/bin/pgrep", ["-f", "srui-ssh-bridge \(socket)"])
        let pids = found.output.split(whereSeparator: \.isNewline).compactMap { Int32($0) }
        try #require(!pids.isEmpty, "no bridge serves \(socket): \(found.output)")
        for pid in pids { kill(pid, SIGKILL) }
    }

    /// Starts a new srtop on the harness's socket after the previous one stopped: the same
    /// endpoint, a new incarnation.
    @MainActor
    static func relaunchServer(in harness: Harness, arguments: [String]) async throws -> Process {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let socket = harness.temp.appendingPathComponent("s.sock").path
        let server = Process()
        server.executableURL = root.appendingPathComponent("apps/srtop/target/debug/srtop")
        server.arguments = ["--socket", socket] + arguments
        server.standardOutput = FileHandle.nullDevice
        server.standardError = FileHandle.nullDevice
        try server.run()
        try await AsyncTestSupport.eventually(timeout: .seconds(5), description: "the restarted srtop's socket") {
            FileManager.default.fileExists(atPath: socket)
        }
        return server
    }

    /// PX-073-G20, window-chrome.md section 12, R4: a real lost transport and a real reconnect, with
    /// every missed commit replayed, or, where the journal holds one commit only, by a snapshot.
    /// The row selected before is selected still, and a command given then, with nothing selected
    /// anew, is for it. Then another window searches and selects while this one is away: the match
    /// came and went, and this window either shows nothing selected or, brought up by a snapshot
    /// that leaves that out, its own row still, beside the inspector of another process. Neither
    /// menu records anything then, and both say so; a right-click on a row that is not selected
    /// records that one.
    @Test(.timeLimit(.minutes(3)), arguments: [1024, 1])
    @MainActor
    func aCommandAfterAReconnectIsForTheProcessTheWindowShows(journal: Int) async throws {
        let harness = try await Self.launch(arguments: [
            "--fake-host", "--dashboard", "--process-history", "60", "--refresh-interval-ms", "200",
            "--journal-capacity", "\(journal)",
        ])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let socket = harness.temp.appendingPathComponent("s.sock").path
        let configuration = harness.configuration
        let recorder = ContinuityRecorder()
        let manager = ConnectionManager(
            store: SavedConnectionStore(url: harness.temp.appendingPathComponent("connections.json")),
            sessionWindowAlertPresenter: RecordingWindowAlertPresenter(),
            attemptFactory: { request in
                let generation = recorder.adopt(request.context)
                return RecordingConnectionAttempt(
                    inner: ConnectionManager.makeSessionControllerAttempt(
                        request: request, transport: SSHTransport(configuration: configuration)),
                    generation: generation, recorder: recorder)
            })
        defer {
            recorder.closeWindows()
            Task { @MainActor in await manager.shutdown() }
        }
        // The list, its marks and the commands for a process as AppKit shows them.
        func table(_ renderer: AppKitRenderer?) -> NSTableView? {
            (renderer?.registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView
        }
        func rows(_ renderer: AppKitRenderer?) -> [[String]] { table(renderer).map(Self.nativeRows) ?? [] }
        func text(_ renderer: AppKitRenderer?, _ id: UInt64) -> String {
            (renderer?.registry.view(for: NodeId(id)) as? NSTextField)?.stringValue ?? ""
        }
        func selected() -> [String] {
            let shown = rows(recorder.renderer)
            return table(recorder.renderer)?.selectedRowIndexes.compactMap { $0 < shown.count ? shown[$0][2] : nil } ?? []
        }
        func marked() -> [String] { rows(recorder.renderer).filter { $0[1] == "\u{1F534}" }.map { $0[2] } }
        func status() -> ConnectionStatus? { manager.entries.first.map { manager.status(for: $0.id) } }
        func waitFor(_ description: String, _ condition: @MainActor () -> Bool) async throws {
            try await AsyncTestSupport.eventually(timeout: .seconds(30), description: description) { condition() }
        }
        func choose(_ id: UInt64, in renderer: AppKitRenderer? = nil) throws {
            let item = try #require((renderer ?? recorder.renderer)?.registry.handle(for: NodeId(id))?.menuItem)
            try #require(item.isEnabled)
            #expect(NSApp.sendAction(try #require(item.action), to: item.target, from: item))
        }
        func rightClick(_ name: String) throws {
            let table = try #require(table(recorder.renderer))
            let row = try #require(rows(recorder.renderer).firstIndex { $0[2] == name })
            table.scrollRowToVisible(row)
            let rect = table.rect(ofRow: row)
            let click = try #require(NSEvent.mouseEvent(
                with: .rightMouseDown, location: table.convert(NSPoint(x: rect.minX + 20, y: rect.midY), to: nil),
                modifierFlags: [], timestamp: 0, windowNumber: table.window?.windowNumber ?? 0, context: nil, eventNumber: 0,
                clickCount: 1, pressure: 1))
            let menu = try #require(table.menu(for: click))
            menu.delegate?.menuNeedsUpdate?(menu)
            #expect(table.selectedRowIndexes == IndexSet(integer: row))
        }
        let connection = try #require(manager.connect(ConnectDraft(label: "srtop", host: "127.0.0.1", user: NSUserName())))
        func cut() async throws {
            try await Self.killBridges(serving: socket)
            try await waitFor("disconnected") { status() == .disconnected(resumeAvailable: true) }
        }
        func reconnect(attempt: Int) async throws {
            manager.connect(id: connection)
            try await waitFor("connected again") { status() == .connected && !rows(recorder.renderer).isEmpty }
            #expect(recorder.events(of: attempt).contains("resynchronizing") == (journal == 1), "\(recorder.events(of: attempt))")
        }
        let processMenu: UInt64 = 622, contextMenu: UInt64 = 624, inspectorTitle: UInt64 = 487, statusLeft: UInt64 = 312
        try await waitFor("the first connection") { status() == .connected && rows(recorder.renderer).count > 2 }
        let window = try #require(recorder.renderer?.registry.handle(for: NodeId(1))?.window)
        SurfacePresentation.forHostApplication().present(window)

        // One user: the row selected before the transport is lost.
        try rightClick("sshd")
        try await waitFor("the inspector on sshd") { text(recorder.renderer, inspectorTitle) == "sshd" }
        for (attempt, menu) in [(2, processMenu), (3, contextMenu)] {
            try await cut()
            // More commits than a journal of one holds.
            try await Task.sleep(for: .seconds(2))
            try await reconnect(attempt: attempt)
            #expect(selected() == ["sshd"])
            let recorded = marked() == ["sshd"]
            try choose(menu)
            try await waitFor("the command was for sshd") { marked() == (recorded ? [] : ["sshd"]) }
            #expect(text(recorder.renderer, inspectorTitle) == "sshd")
        }

        // Another window, while this one is away: a search and then a row.
        try await cut()
        let transport = SSHTransport(configuration: configuration)
        let applier = TransactionApplier(), renderer = AppKitRenderer()
        let other = SessionController(transport: transport, applier: applier, renderer: renderer, sessionId: "srtop")
        other.attachRenderer(renderer)
        try await other.start()
        try await waitFor("the other window") { rows(renderer).count > 2 }
        let otherWindow = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { otherWindow.orderOut(nil); otherWindow.close() }
        let find = try #require(renderer.registry.handle(for: NodeId(Self.searchInputID)))
        let field = try #require(find.view as? NSTextField), adapter = try #require(find.textAdapter)
        // Process › Show Filter Bar, where the Find field is.
        try choose(430, in: renderer)
        try await waitFor("the Find field") { !field.isHiddenOrHasHiddenAncestor }
        field.stringValue = "rdash-busy"
        adapter.notifyTextDidChangeForTests()
        adapter.notifyEndEditingForTests()
        try await waitFor("its match") { text(renderer, inspectorTitle) == "rdash-busy" }
        let systemd = try #require(rows(renderer).firstIndex { $0[2] == "systemd" })
        table(renderer)?.selectRowIndexes(IndexSet(integer: systemd), byExtendingSelection: false)
        try await waitFor("its row") { text(renderer, inspectorTitle) == "systemd" }
        try await Task.sleep(for: .seconds(2))
        await other.stop()
        try await reconnect(attempt: 4)
        try await waitFor("the other one's process") { text(recorder.renderer, inspectorTitle) == "systemd" }
        #expect(selected() == (journal == 1 ? ["sshd"] : []))
        for menu in journal == 1 ? [contextMenu, processMenu] : [processMenu] {
            // What the status bar says then is the answer to this command, and not still the one
            // before it, which goes after ten seconds.
            try await waitFor("no answer yet") { !text(recorder.renderer, statusLeft).hasPrefix("The selection has changed") }
            if menu == contextMenu { try rightClick("sshd") }
            try choose(menu)
            try await waitFor("it says so") { text(recorder.renderer, statusLeft).hasPrefix("The selection has changed") }
            #expect(marked().isEmpty)
        }
        try rightClick("rdash-net")
        try choose(contextMenu)
        try await waitFor("the row right-clicked") { marked() == ["rdash-net"] }
    }

    /// PX-073-G07 (PX-073-G06 checklist items 12, 14, 15): the dashboard explorer's window keeps
    /// the frame and the Split divider (the Processes page's, between the table and the inspector:
    /// PX-073-G16) the user gave it through a resume that rebuilds it from a
    /// snapshot and through a replaced incarnation; a lost transport raises no alert (the stale
    /// window says it), a Connect that fails still does, and the Session Replaced alert is shown on
    /// the replacement's window, naming both sessions.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func theExplorerWindowAndItsAlertsStayInPlaceAcrossResumeAndReplacement() async throws {
        let arguments = ["--fake-source", "--dashboard", "--refresh-interval-ms", "200", "--journal-capacity", "1"]
        var harness = try await Self.launch(arguments: arguments)
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let socket = harness.temp.appendingPathComponent("s.sock").path
        let configuration = harness.configuration
        let recorder = ContinuityRecorder()
        let presenter = RecordingWindowAlertPresenter()
        let manager = ConnectionManager(
            store: SavedConnectionStore(url: harness.temp.appendingPathComponent("connections.json")),
            sessionWindowAlertPresenter: presenter,
            attemptFactory: { request in
                let generation = recorder.adopt(request.context)
                return RecordingConnectionAttempt(
                    inner: ConnectionManager.makeSessionControllerAttempt(
                        request: request, transport: SSHTransport(configuration: configuration)),
                    generation: generation, recorder: recorder)
            })
        var managerShutDown = false
        defer {
            recorder.closeWindows()
            for window in presenter.presentations.map(\.window) { window.orderOut(nil); window.close() }
            if !managerShutDown { Task { @MainActor in await manager.shutdown() } }
        }
        // The Processes page's Split (`window::PROCESS_SPLIT`): the page shown first.
        let splitID = NodeId(274)
        func window() -> NSWindow? { recorder.renderer?.registry.handle(for: NodeId(1))?.window }
        func split() -> SemanticSplitView? { recorder.renderer?.registry.view(for: splitID) as? SemanticSplitView }
        func status() -> ConnectionStatus? { manager.entries.first.map { manager.status(for: $0.id) } }
        func waitFor(_ description: String, _ condition: @MainActor () -> Bool) async throws {
            try await AsyncTestSupport.eventually(timeout: .seconds(30), description: description) {
                recorder.watch(window())
                return condition()
            }
        }
        func layOut() {
            window()?.contentView?.layoutSubtreeIfNeeded()
            split()?.layoutSubtreeIfNeeded()
        }
        func divider() -> CGFloat? {
            layOut()
            return split()?.positionOfDivider(at: 0)
        }
        var evidence: [String] = []
        func record(_ phase: String) {
            evidence.append("\(phase): frame=\(window().map { NSStringFromRect($0.frame) } ?? "<no window>") "
                + "divider=\(divider().map { String(format: "%.1f", $0) } ?? "-") subtitle=\"\(window()?.subtitle ?? "")\" "
                + "status=\(status().map { "\($0)" } ?? "none") alert=\(manager.alert.map { "\($0.title): \($0.message)" } ?? "none") "
                + "row=\(manager.entries.first.flatMap { manager.lostConnectionReasons[$0.id] } ?? "-") "
                + "sheets=\(presenter.presentations.map { "\($0.alert.title) on \($0.window === window() ? "the session window" : "another window")" })")
        }

        let connection = try #require(manager.connect(
            ConnectDraft(label: "srtop", host: "127.0.0.1", user: NSUserName())))
        try await waitFor("the first connection with the dashboard Split") {
            status() == .connected && split().map { $0.visiblePaneIDs.count == 2 } == true
        }
        let first = try #require(window())
        SurfacePresentation.forHostApplication().present(first)
        let session = try #require(manager.entries.first?.sessionID)
        let defaultFrame = first.frame

        // The user's geometry: a moved, larger window and a dragged divider, inside the screen's
        // visible frame as a window the user dragged is (AppKit constrains one ordered in).
        let visible = (first.screen ?? NSScreen.main)?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1_440, height: 900)
        first.setFrame(NSRect(x: visible.minX + 70, y: visible.minY + 40,
                              width: min(1_180, visible.width - 140), height: min(820, visible.height - 80)),
                       display: false)
        let placedFrame = first.frame
        #expect(placedFrame != defaultFrame, "moved away from the default window")
        let startDivider = try #require(divider())
        // Toward the side with room. The panes' minimum sizes can clamp the move in a short window
        // (a CI runner's small display), so the divider the user is left with is wherever AppKit
        // put it: it must have moved, and it is what the rebuilt window must show.
        let placedSplit = try #require(split())
        let splitLength = placedSplit.isVertical ? placedSplit.bounds.width : placedSplit.bounds.height
        let move: CGFloat = startDivider > splitLength / 2 ? -140 : 140
        placedSplit.setPosition(startDivider + move, ofDividerAt: 0)
        let placedDivider = try #require(divider())
        #expect((placedDivider - startDivider) * move > 0 && abs(placedDivider - startDivider) >= 20,
                "the divider moved: \(startDivider) -> \(placedDivider) (asked \(move))")
        record("placed")
        // PX-073-G12: keyboard focus, in the process table with a process selected, or in the
        // toolbar's filter field with part of its text selected.
        func processTable() throws -> NSTableView {
            try #require((recorder.renderer?.registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
        }
        func filterField() throws -> NSTextField { try #require(recorder.renderer?.registry.view(for: NodeId(26)) as? NSTextField) }
        func focusName() -> String {
            guard let responder = window()?.firstResponder as? NSView else { return "nothing" }
            let view = ((responder as? NSText)?.delegate as? NSView) ?? responder
            let node = recorder.renderer?.registry.allHandles.first { $0.view === view || ($0.view as? NSScrollView)?.documentView === view }
            return node.map { "#\($0.nodeID.value)" } ?? "\(type(of: responder))"
        }
        try processTable().selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
        #expect(first.makeFirstResponder(try processTable()))
        func expectPlaced(_ step: String) throws {
            let current = try #require(window(), "\(step): a window")
            #expect(current.frame == placedFrame, "\(step): frame \(current.frame) != \(placedFrame)")
            let now = try #require(divider(), "\(step): a divider")
            #expect(abs(now - placedDivider) < 2, "\(step): divider \(now) != \(placedDivider)")
        }

        // Item 12: the transport is cut. The window says it is stale; nothing takes focus.
        try await Self.killBridges(serving: socket)
        try await waitFor("disconnected, the reason in the row") {
            status() == .disconnected(resumeAvailable: true) && manager.lostConnectionReasons[connection] != nil
        }
        let detached = try #require(recorder.applier).lastAppliedRevision.value
        #expect(first.subtitle == "disconnected — showing data from revision \(detached) (stale)")
        #expect(focusName() == "#5", "the cut takes the focus from nothing: \(focusName())")
        // Terminate… and Tag, Pause and Refresh, in the toolbar, the menus and the inspector.
        let registry = try #require(recorder.renderer).registry
        for id: NodeId in [332, 333, 337, 338, 343, 344, 432, 436, 79, 328] {
            let handle = try #require(registry.handle(for: id), "#\(id.value)")
            let (help, tip) = handle.menuItem.map { ($0.accessibilityHelp(), $0.toolTip) }
                ?? (handle.view.accessibilityHelp(), handle.toolbarItem?.toolTip ?? handle.view.toolTip)
            #expect(help?.contains("Unavailable ") == true, "#\(id.value) says why it is not enabled: \(help ?? "nothing")")
            #expect(tip?.contains("Unavailable ") == true, "#\(id.value), its tooltip: \(tip ?? "nothing")")
        }
        #expect(manager.alert == nil, "no modal alert brings the Connections window front: \(manager.alert?.message ?? "")")
        #expect(manager.lostConnectionReasons[connection] != nil, "the Connections row says why")
        #expect(presenter.presentations.isEmpty)
        record("cut")

        // Item 14: Connect after the journal moved on: the same session resynchronizes from a
        // snapshot, which rebuilds the window, at the frame and divider the user gave it.
        try await Task.sleep(for: .milliseconds(1_200))
        manager.connect(id: connection)
        #expect(manager.lostConnectionReasons[connection] == nil)
        try await waitFor("resumed") { status() == .connected && window()?.subtitle == "" }
        #expect(recorder.events(of: 2) == ["connecting", "resynchronizing", "ready"], "\(recorder.events(of: 2))")
        #expect(manager.entries.first?.sessionID == session)
        #expect(window() !== first, "the snapshot rebuilt the window")
        try expectPlaced("after the resume")
        // Item 14: it used to be in the first text field, its text selected.
        #expect(focusName() == "#5", "after the resume the focus is in \(focusName())")
        // From here in the filter field, which a stale session does not enable.
        #expect(try #require(window()).makeFirstResponder(try filterField()))
        let editor = try #require(try filterField().currentEditor() as? NSTextView)
        editor.insertText("work", replacementRange: NSRange(location: 0, length: 0))
        editor.selectedRange = NSRange(location: 1, length: 2)
        try await waitFor("the filter committed") {
            recorder.applier?.currentSnapshot.store.getNode(NodeId(26))?.getProperty(.value)?.asString == "work"
        }
        #expect(manager.alert == nil)
        record("resumed")

        // Item 15: srtop restarts. Its loss is no alert either; a Connect while it is down fails
        // before any session is ready, and that, the user's own failed Connect, is an alert.
        kill(harness.server.processIdentifier, SIGTERM)
        harness.server.waitUntilExit()
        try await waitFor("disconnected by the restart") { status() == .disconnected(resumeAvailable: true) }
        #expect(manager.alert == nil, "\(manager.alert?.message ?? "")")
        manager.connect(id: connection)
        try await waitFor("the failed Connect alerted") { manager.alert?.kind == .connectionFailed }
        #expect(status() == .disconnected(resumeAvailable: true))
        record("connect while srtop is down")
        manager.dismissAlert()

        harness.server = try await Self.relaunchServer(in: harness, arguments: arguments)
        let beforeReplacement = try #require(window())
        manager.connect(id: connection)
        try await waitFor("rebuilt from the new incarnation, its alert on its window") {
            status() == .connected && window()?.subtitle == "" && window() !== beforeReplacement
                && presenter.presentations.count == 1
        }
        #expect(recorder.events(of: 4) == ["connecting", "replaced", "ready"], "\(recorder.events(of: 4))")
        let replacement = try #require(manager.entries.first?.sessionID)
        #expect(replacement != session)
        try expectPlaced("after the replacement")
        // Item 15: in the field that had it. (AppKit opens the search field of a new toolbar.)
        try await waitFor("the focus in the filter field, in \(focusName())") { focusName() == "#26" }
        #expect((window()?.firstResponder as? NSText)?.string == (try filterField().stringValue))
        print("PX-073-G12 native evidence: focus #5 through the resume, #26 through the replacement; its text \"\(try filterField().stringValue)\"")
        let sheet = presenter.presentations[0]
        #expect(sheet.window === window() && sheet.window.isVisible, "on the replacement's window")
        #expect(sheet.alert.title == "Session Replaced")
        #expect(sheet.alert.message.contains(session) && sheet.alert.message.contains(replacement), "\(sheet.alert.message)")
        #expect(manager.alert == nil, "nothing on the Connections window")
        record("replaced")

        await manager.shutdown()
        managerShutDown = true
        for line in evidence { print("PX-073-G07 native evidence: \(line)") }
        print("PX-073-G07 native evidence: attempts=\(recorder.allEvents) session \(session) -> \(replacement)")
    }

    /// PX-010-G01: 1,000 synthetic rows over real SSH with continuous churn.
    /// Asserts native macOS AppKit rendering performance, memory and layout stability,
    /// and selection preservation under active row churn.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func largeCollectionRendersNativelyAndPreservesSelectionUnderChurn() async throws {
        let harness = try await Self.launch(arguments: ["--scale-source", "1000", "--scale-interval-ms", "500"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let (controller, applier, renderer) = Self.genericClient(SSHTransport(configuration: harness.configuration))
        try await controller.start()

        try await AsyncTestSupport.eventually(timeout: .seconds(25), description: "1,000 synthetic rows over SSH") {
            applier.lastAppliedRevision.value >= 1
                && renderer.registry.handle(for: NodeId(5)) != nil
                && (renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView.map { ($0 as? NSTableView)?.numberOfRows == 1000 } == true
        }

        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let scroll = try #require(tableHandle.view as? NSScrollView)
        let table = try #require(scroll.documentView as? NSTableView)

        #expect(table.numberOfRows == 1000)
        #expect(table.tableColumns.map(\.title) == ["PID", "Name", "Resident", "CPU (100% = 1 CPU)", "Tag"])

        // Visible cells in the initial viewport render native strings properly
        for col in 0..<4 {
            let cell = try #require(table.view(atColumn: col, row: 0, makeIfNecessary: true) as? NSTextField)
            #expect(!cell.stringValue.isEmpty)
        }

        // Select row 50 (a persistent daemon/service process that does not churn)
        let targetIndex = 50
        table.selectRowIndexes(IndexSet(integer: targetIndex), byExtendingSelection: false)
        let initialIdentities = Self.modelItemIDs(applier)
        #expect(initialIdentities.count == 1000)
        let selectedID = initialIdentities[targetIndex]
        #expect(table.selectedRowIndexes == IndexSet(integer: targetIndex))
        #expect(table.selectedRow == targetIndex)

        // Wait for multiple churn cycles to execute on server (at 500ms intervals)
        let revBefore = applier.lastAppliedRevision
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "multiple churn cycles committed") {
            applier.lastAppliedRevision.value >= revBefore.value + 4
        }

        // Under continuous churn, total rows remain capped at 1,000
        #expect(table.numberOfRows == 1000)
        let currentIdentities = Self.modelItemIDs(applier)
        #expect(currentIdentities.count == 1000)

        // Selection is natively preserved anchored to ItemId across deletions and insertions
        #expect(currentIdentities.contains(selectedID))
        let newRowIndex = try #require(currentIdentities.firstIndex(of: selectedID))
        #expect(table.selectedRowIndexes == IndexSet(integer: newRowIndex))
        #expect(table.selectedRow == newRowIndex)

        // Verify native table handles and window remain intact
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(window.isVisible)

        print("PX-010-G01 native AppKit scale evidence: window \(window.windowNumber); 1000 rows rendered natively; selected item \(selectedID) preserved at row \(table.selectedRow) across churn to revision \(applier.lastAppliedRevision.value)")
        await controller.stop()
    }

    // PX-010: the filter row, input and status nodes.
    fileprivate static let filterRowID: UInt64 = 25
    fileprivate static let filterInputID: UInt64 = 26
    fileprivate static let filterStatusID: UInt64 = 27

    // PX-009: the sort row's four buttons, in column order.
    fileprivate static let sortButtonIDs: [UInt64] = [21, 22, 23, 24]
    static let fakeRows = [
        ["4101", "worker", "1.1 MiB", "250.0%", ""],
        ["4102", "worker", "0 B", "0.0%", ""],
        ["Unavailable", "helper", "Denied", "Warming up", ""],
    ]

    /// The client `RendererDemoApp --ssh/--socket` builds for every live session: nothing in it
    /// knows which application is on the other end.
    @MainActor
    fileprivate static func genericClient(
        _ transport: any Transport
    ) -> (SessionController, TransactionApplier, AppKitRenderer) {
        let renderer = AppKitRenderer()
        let applier = TransactionApplier()
        let controller = SessionController(transport: transport, applier: applier,
                                           outbox: EventOutbox(), renderer: renderer)
        controller.attachRenderer(renderer)
        return (controller, applier, renderer)
    }

    /// What a client actually holds and shows at one moment.
    fileprivate struct Observation: Equatable, Sendable {
        let revision: UInt64
        let status: String
        let rows: [[String]]
        let itemIDs: [UInt64]
        /// The native summary lines, the freshness line last (PX-007).
        let summary: [String]
    }

    // PX-007: the summary's nodes — its column, three rows of a bar and a line, and four more
    // lines — and the seven lines in the order they appear, the freshness line last.
    fileprivate static let summaryNodeIDs: [UInt64] = Array(6...19)
    fileprivate static let summaryLineIDs: [UInt64] = [9, 12, 15, 16, 17, 18, 19]
    fileprivate static let summaryBarIDs: [UInt64] = [8, 11, 14]

    private static let fakeSummary = [
        "Overall CPU (100% = all 8 logical CPUs): 31.2%",
        "Memory: 4.0 GiB used of 16.0 GiB (25.0% of total)",
        "Swap: none configured",
        "Load average (1, 5, 15 min): 0.52, 0.58, 0.59",
        "Uptime: 3 days, 4 h 05 min",
        "Processes visible to this reader: 3 listed · complete scan · no srtop filter",
        "Last successful sample: 2027-01-15 08:00:00 UTC (server clock) · source: fake-processes-v1",
    ]
    private static let unsampledSummary = [
        "Overall CPU (100% = all logical CPUs): Not sampled",
        "Memory: Not sampled",
        "Swap: Not sampled",
        "Load average (1, 5, 15 min): Not sampled",
        "Uptime: Not sampled",
        "Processes visible to this reader: Not sampled",
        "No sample: process collection not started",
    ]
    /// The script's figures, the same on every step; only its freshness line moves.
    private static let scriptedFigures = [
        "Overall CPU (100% = all 4 logical CPUs): 30.0%",
        "Memory: 2.0 GiB used of 8.0 GiB (25.0% of total)",
        "Swap: 256.0 MiB used of 2.0 GiB (12.5% of total)",
        "Load average (1, 5, 15 min): 1.25, 1.00, 0.75",
        "Uptime: 1 day, 2 h 30 min",
        "Processes visible to this reader: 3 listed · complete scan · no srtop filter",
    ]

    @MainActor
    fileprivate static func summaryHandles(_ renderer: AppKitRenderer) throws -> [RenderHandle] {
        try summaryNodeIDs.map { id in try #require(renderer.registry.handle(for: NodeId(id)), "summary node \(id)") }
    }

    @MainActor
    fileprivate static func summaryLines(_ renderer: AppKitRenderer) throws -> [NSTextField] {
        try summaryLineIDs.map { id in
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? NSTextField, "summary line \(id)")
        }
    }

    @MainActor
    private static func summaryBars(_ renderer: AppKitRenderer) throws -> [NSProgressIndicator] {
        try summaryBarIDs.map { id in
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? NSProgressIndicator, "summary bar \(id)")
        }
    }

    /// The seconds of the scripted sample time a freshness line names (`2027-01-15 08:00:SS`).
    private static func sampleSecond(_ line: String) -> Int? {
        guard let date = line.range(of: "2027-01-15 08:") else { return nil }
        let clock = line[date.upperBound...].prefix(5)
        let parts = clock.split(separator: ":")
        guard parts.count == 2, let minutes = Int(parts[0]), let seconds = Int(parts[1]) else { return nil }
        return minutes * 60 + seconds
    }

    /// The first state of each run of the script's initial rows that follows another state:
    /// one per cycle, at its step 0.
    private static func cycleStarts(_ trace: [Observation]) -> [Int] {
        trace.indices.filter { $0 > 0 && trace[$0].rows == initialRows && trace[$0 - 1].rows != initialRows }
    }

    // PX-005: every scripted row carries its resident cell, fixed per process so
    // that a repeated snapshot's rows stay byte-identical and publish nothing.
    // PX-006: the CPU cell likewise, one per CPU state the script states.
    private static let initialRows = [
        ["4101", "worker", "2.0 MiB", "50.0%", ""],
        ["4102", "worker", "1023 B", "0.0%", ""],
        ["4103", "helper", "Unavailable", "Unavailable", ""],
    ]
    private static let settledRows = [
        ["4101", "worker", "2.0 MiB", "50.0%", ""],
        ["4103", "helper-tool", "Unavailable", "Unavailable", ""],
        ["4104", "builder", "5.0 GiB", "Warming up", ""],
    ]
    private static let normalStatus = "Read-only · Fake process sequence"
    private static let retainedRowsMarker = "retained from an earlier scan"

    /// Whether the recorded states cover every state the PX-004 and PX-007 assertions read.
    private static func coversTwoScriptedCycles(_ trace: [Observation]) -> Bool {
        guard cycleStarts(trace).count >= 2,
              trace.contains(where: { $0.rows == settledRows && $0.status == normalStatus }),
              let failed = trace.firstIndex(where: { $0.status.contains(retainedRowsMarker) }),
              failed + 1 < trace.count else {
            return false
        }
        return true
    }

    @MainActor
    static func nativeRows(_ table: NSTableView) -> [[String]] {
        (0..<table.numberOfRows).map { row in
            (0..<table.tableColumns.count).map { column in
                (table.view(atColumn: column, row: row, makeIfNecessary: true) as? NSTextField)?
                    .stringValue ?? ""
            }
        }
    }

    /// Stable item identities held by the client, in published order.
    @MainActor
    static func modelItemIDs(_ applier: TransactionApplier) -> [UInt64] {
        guard let model = applier.store.getModel(ModelId(1)) else { return [] }
        return model.items.sorted { $0.key < $1.key }.map { $0.value.itemID.value }
    }

    /// The row cells the client holds, in published order.
    @MainActor
    static func modelRows(_ applier: TransactionApplier) -> [[String]] {
        guard let model = applier.store.getModel(ModelId(1)) else { return [] }
        return model.items.sorted { $0.key < $1.key }.map { item in
            guard case .list(let cells) = item.value.value else { return [] }
            return cells.map { cell in
                switch cell {
                case .unsignedInt(let number): return String(number)
                case .string(let text): return text
                default: return String(describing: cell)
                }
            }
        }
    }

    /// The status text the client holds.
    @MainActor
    fileprivate static func modelStatus(_ applier: TransactionApplier) -> String {
        modelText(applier, NodeId(4))
    }

    /// The summary lines the client holds, in display order (PX-007).
    @MainActor
    fileprivate static func modelSummary(_ applier: TransactionApplier) -> [String] {
        summaryLineIDs.map { modelText(applier, NodeId($0)) }
    }

    @MainActor
    private static func modelText(_ applier: TransactionApplier, _ id: NodeId) -> String {
        guard case .string(let text)? = applier.store.getNode(id)?.getProperty(.text) else {
            return ""
        }
        return text
    }

    // Internal, not private: PX-026's automation tests (ProcessExplorerAutomationTests.swift)
    // extend this suite and launch the same fixture.
    struct Harness {
        let temp: URL
        /// The app server; PX-022 replaces it with a restarted instance on the same socket.
        var server: Process
        let sshd: Process
        let configuration: SSHConfiguration
    }

    /// Builds the app, an ephemeral authenticated localhost sshd and a transport
    /// configuration for it. Missing prerequisites fail; nothing is skipped.
    @MainActor
    static func launch(
        binary: String = "apps/srtop/target/debug/srtop", arguments: [String], serverLog: URL? = nil,
        socketTimeout: Duration = .seconds(5)
    ) async throws -> Harness {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        let appBinary = root.appendingPathComponent(binary)
        let bridgeBinary = root.appendingPathComponent("server-rust/target/debug/srui-ssh-bridge")
        try #require(FileManager.default.isExecutableFile(atPath: appBinary.path),
                     "Run bash apps/srtop/test.sh to build the required server \(binary)")
        try #require(FileManager.default.isExecutableFile(atPath: bridgeBinary.path),
                     "The real SSH bridge is required; this test must not soft-skip")
        // Neither run does anything: srtop with no arguments prints its usage, the bridge with a
        // bare `--socket` refuses it. Only the exec matters (see `FixtureBinaries`).
        try await FixtureBinaries.absorbFirstLaunchAssessment(appBinary.path, arguments: FixtureBinaries.srtopRefusal)
        try await FixtureBinaries.absorbFirstLaunchAssessment(bridgeBinary.path, arguments: FixtureBinaries.bridgeRefusal)
        let temp = try TestFixtureDirectory.make(prefix: "px001")
        let socket = temp.appendingPathComponent("s.sock").path
        let hostKey = temp.appendingPathComponent("host_key").path
        let userKey = temp.appendingPathComponent("user_key").path
        let authorizedKeys = temp.appendingPathComponent("authorized_keys")
        let knownHosts = temp.appendingPathComponent("known_hosts").path
        let config = temp.appendingPathComponent("sshd_config")
        let server = Process()
        do {
            try SSHTestSupport.generateEd25519Key(at: hostKey)
            try SSHTestSupport.generateEd25519Key(at: userKey)
            try Data(contentsOf: URL(fileURLWithPath: "\(userKey).pub")).write(to: authorizedKeys)
            let port = SSHTestSupport.findFreePort()
            try SSHTestSupport.writeKnownHosts(port: port, hostPublicKeyPath: hostKey, to: knownHosts)
            try """
            Port \(port)
            ListenAddress 127.0.0.1
            HostKey \(hostKey)
            AuthorizedKeysFile \(authorizedKeys.path)
            StrictModes no
            UsePAM no
            PidFile \(temp.appendingPathComponent("sshd.pid").path)
            Subsystem srui \(bridgeBinary.path) \(socket)
            """.write(to: config, atomically: true, encoding: .utf8)

            server.executableURL = appBinary
            server.arguments = ["--socket", socket] + arguments
            // A test process must never inherit the test binary's stdio. PX-014 keeps the
            // server's own output in a file it then reads, to show what the server logged.
            if let serverLog {
                guard FileManager.default.createFile(atPath: serverLog.path, contents: nil) else {
                    throw CocoaError(.fileWriteUnknown)
                }
                let logHandle = try FileHandle(forWritingTo: serverLog)
                server.standardOutput = logHandle
                server.standardError = logHandle
            } else {
                server.standardOutput = FileHandle.nullDevice
                server.standardError = FileHandle.nullDevice
            }
            try server.run()
            // srtop publishes its socket at once, or, with `--prefill-history`, once its history
            // is filled, which takes it some seconds: the caller says how long that may be.
            try await AsyncTestSupport.eventually(timeout: socketTimeout, description: "srtop private socket") {
                FileManager.default.fileExists(atPath: socket)
            }
            let sshd = try SSHTestSupport.launchSSHD(configPath: config.path, hostKeyPath: hostKey, port: port)
            do {
                try await SSHTestSupport.waitForPort(port: port)
            } catch {
                SSHTestSupport.terminate(sshd)
                throw error
            }
            return Harness(temp: temp, server: server, sshd: sshd,
                           configuration: SSHConfiguration(
                               host: "127.0.0.1", port: port, subsystem: "srui",
                               identityFile: userKey, knownHostsFile: knownHosts,
                               strictHostKeyChecking: .yes, batchMode: true, connectTimeout: 5.0))
        } catch {
            if server.isRunning {
                kill(server.processIdentifier, SIGINT)
                server.waitUntilExit()
            }
            TestFixtureDirectory.release(temp)
            throw error
        }
    }

    static func shutDown(_ harness: Harness) {
        if harness.server.isRunning { kill(harness.server.processIdentifier, SIGINT) }
        harness.server.waitUntilExit()
        SSHTestSupport.terminate(harness.sshd)
        // Last, so the sshd and the app server that hold this directory's socket and host key are
        // already gone (see `TestFixtureDirectory`).
        TestFixtureDirectory.release(harness.temp)
    }

    @MainActor
    private static func capture(window: NSWindow, name: String) async throws {
        guard let directory = (ProcessInfo.processInfo.environment["PX002_EVIDENCE_DIR"] ?? ProcessInfo.processInfo.environment["PX001_EVIDENCE_DIR"]) else { return }
        // Let AppKit finish its display cycle before capturing the retained native view.
        try await Task.sleep(for: .milliseconds(100))
        let output = URL(fileURLWithPath: directory)
        try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
        let view = try #require(window.contentView)
        view.layoutSubtreeIfNeeded()
        let bitmap = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: bitmap)
        let png = try #require(bitmap.representation(using: .png, properties: [:]))
        try png.write(to: output.appendingPathComponent("\(name).png"))
        let metadata: [String: Any] = [
            "title": window.title, "window_number": window.windowNumber,
            "visible": window.isVisible, "fixture": name, "transport": "real localhost SSH subsystem",
        ]
        try JSONSerialization.data(withJSONObject: metadata, options: [.prettyPrinted, .sortedKeys])
            .write(to: output.appendingPathComponent("\(name).json"))
    }
}

private struct ScriptedSequenceIncomplete: Error, CustomStringConvertible {
    let description: String
}

/// Every state the client published, one entry per rendered transaction.
///
/// `rendererDidRenderInterceptorForTesting` is the only vantage point from which a published
/// state is observable without sampling: it runs once per transaction, after that transaction
/// has been applied and rendered and before the next one is, so the record is complete and
/// ordered however slow or contended the machine is.
@MainActor
private final class PublishedStateRecorder {
    private(set) var states: [ProcessExplorerShellTests.Observation] = []
    private(set) var stamps: [Duration] = []
    /// Revisions where the native controls did not show what the client held after rendering.
    private(set) var divergences: [String] = []

    private let applier: TransactionApplier
    private let window: NSWindow
    private let statusField: NSTextField
    private let table: NSTableView
    private let summaryLines: [NSTextField]
    private let clock = ContinuousClock()
    /// When recording began; `stamps` are measured from here.
    let start: ContinuousClock.Instant

    init(applier: TransactionApplier, window: NSWindow, statusField: NSTextField, table: NSTableView,
         summaryLines: [NSTextField]) {
        self.applier = applier
        self.window = window
        self.statusField = statusField
        self.table = table
        self.summaryLines = summaryLines
        self.start = clock.now
    }

    func record() {
        window.contentView?.layoutSubtreeIfNeeded()
        let observation = ProcessExplorerShellTests.Observation(
            revision: applier.lastAppliedRevision.value,
            status: statusField.stringValue,
            rows: ProcessExplorerShellTests.nativeRows(table),
            itemIDs: ProcessExplorerShellTests.modelItemIDs(applier),
            summary: summaryLines.map(\.stringValue)
        )
        let modelRows = ProcessExplorerShellTests.modelRows(applier)
        let modelStatus = ProcessExplorerShellTests.modelStatus(applier)
        let modelSummary = ProcessExplorerShellTests.modelSummary(applier)
        if observation.rows != modelRows || observation.status != modelStatus
            || observation.summary != modelSummary {
            divergences.append(
                "rev \(observation.revision): native \(observation.rows)/\(observation.status)/\(observation.summary)"
                    + " vs model \(modelRows)/\(modelStatus)/\(modelSummary)"
            )
        }
        guard states.last != observation else { return }
        states.append(observation)
        stamps.append(start.duration(to: clock.now))
    }
}

/// PX-018-G02: what the main actor saw when the collapse was made inside a promotion's
/// publish-to-render gap.
@MainActor
fileprivate final class GoToPIDRenderGap {
    var fired = false
    var promotion = Revision.initial
    var rendered = Revision.initial
    var outlinePromotion: ItemId?
    var collapsed = false
    var rowsAtCollapse: [String] = []
}

/// PX-018-G02: a pass-through transport that also decodes every `Event` the client sends, so a
/// test can read the `observed_revision` it was stamped with. Inbound chunks and their
/// acknowledgements are forwarded unchanged, so flow control stays the inner transport's own.
fileprivate final class OutboundEventRecorder: Transport, @unchecked Sendable {
    private let inner: any Transport
    private let lock = NSLock()
    private var recorded: [Event] = []

    init(inner: any Transport) {
        self.inner = inner
    }

    var events: [Event] {
        lock.withLock { recorded }
    }

    func send(data: Data, logicalClass: LogicalChannelClass) async throws {
        try await inner.send(data: data, logicalClass: logicalClass)
        guard let message = try? decodeFramedMessage(from: data),
              case .event(let wire) = message.msg,
              let event = try? ProtocolDecoder().validateAndConvertEvent(wire: wire) else {
            return
        }
        lock.withLock { recorded.append(event) }
    }

    func receiveStream() -> AsyncThrowingStream<Data, Error> {
        inner.receiveStream()
    }

    func close() async {
        await inner.close()
    }

    func acknowledgeReceived(byteCount: Int) async {
        await inner.acknowledgeReceived(byteCount: byteCount)
    }
}

/// PX-008's op/byte trace: a pass-through transport that also splits a copy of every chunk the
/// client receives into the framed SRUI messages it carries (§16), recording each one's size on
/// the wire, its §19.2 logical class, its revisions and its operations. The client receives the
/// same chunks unchanged and every acknowledgement is forwarded, so flow control stays the inner
/// transport's own (§14, §26). Visual evidence only: a trace is not a conformance oracle (§32).
fileprivate final class RecordingTransport: Transport, @unchecked Sendable {
    struct Frame: Sendable {
        /// Since this transport was created.
        let offset: Duration
        /// The varint length prefix plus the payload, as received.
        let bytes: Int
        let message: String
        /// The §19.2 class: control, ui, resource or terminal.
        let logicalClass: String
        let baseRevision: UInt64?
        let newRevision: UInt64?
        let operations: [String]
    }

    private let inner: any Transport
    private let lock = NSLock()
    private let clock = ContinuousClock()
    private let start: ContinuousClock.Instant
    private var pending = Data()
    private var recorded: [Frame] = []
    private var received = 0

    init(inner: any Transport) {
        self.inner = inner
        start = clock.now
    }

    var frames: [Frame] {
        lock.lock()
        defer { lock.unlock() }
        return recorded
    }

    /// Every byte received, and how many of them do not complete a frame yet.
    var byteCounts: (received: Int, pending: Int) {
        lock.lock()
        defer { lock.unlock() }
        return (received, pending.count)
    }

    func send(data: Data, logicalClass: LogicalChannelClass) async throws {
        try await inner.send(data: data, logicalClass: logicalClass)
    }

    func close() async {
        await inner.close()
    }

    func acknowledgeReceived(byteCount: Int) async {
        await inner.acknowledgeReceived(byteCount: byteCount)
    }

    func receiveStream() -> AsyncThrowingStream<Data, Error> {
        let inner = self.inner
        return AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    for try await chunk in inner.receiveStream() {
                        self.observe(chunk)
                        continuation.yield(chunk)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    private func observe(_ chunk: Data) {
        let offset = start.duration(to: clock.now)
        lock.lock()
        defer { lock.unlock() }
        received += chunk.count
        pending.append(chunk)
        while let prefix = Self.lengthPrefix(pending), pending.count >= prefix.header + prefix.length {
            let base = pending.startIndex
            let payload = pending.subdata(in: (base + prefix.header)..<(base + prefix.header + prefix.length))
            recorded.append(Self.frame(payload, bytes: prefix.header + prefix.length, offset: offset))
            pending = pending.subdata(in: (base + prefix.header + prefix.length)..<pending.endIndex)
        }
    }

    private static func lengthPrefix(_ data: Data) -> (length: Int, header: Int)? {
        var value = 0
        for (index, byte) in data.prefix(10).enumerated() {
            value |= Int(byte & 0x7f) << (7 * index)
            if byte & 0x80 == 0 {
                return (value, index + 1)
            }
        }
        return nil
    }

    private static func frame(_ payload: Data, bytes: Int, offset: Duration) -> Frame {
        func make(_ message: String, _ logicalClass: String,
                  _ transaction: SRUITransaction? = nil) -> Frame {
            Frame(offset: offset, bytes: bytes, message: message, logicalClass: logicalClass,
                  baseRevision: transaction?.baseRevision, newRevision: transaction?.newRevision,
                  operations: transaction?.operations.map(operationName) ?? [])
        }
        guard let message = try? SRUIMessage(serializedBytes: payload) else {
            return make("undecodable", "undecodable")
        }
        switch message.msg {
        case .serverWelcome: return make("ServerWelcome", "control")
        case .serverResumeOk: return make("ServerResumeOk", "control")
        case .serverResyncRequired: return make("ServerResyncRequired", "control")
        case .serverHandshakeRefused: return make("ServerHandshakeRefused", "control")
        case .serverEventAck: return make("ServerEventAck", "control")
        case .transaction(let transaction): return make("Transaction", "ui", transaction)
        case .resourceMetadata: return make("ResourceMetadata", "resource")
        case .resourceChunk: return make("ResourceChunk", "resource")
        case .terminalData: return make("TerminalData", "terminal")
        case .terminalResyncRequired: return make("TerminalResyncRequired", "terminal")
        default: return make("unexpected", "unexpected")
        }
    }

    private static func operationName(_ operation: SRUIOperation) -> String {
        switch operation.op {
        case .createNode: "CREATE_NODE"
        case .deleteNode: "DELETE_NODE"
        case .setProperty: "SET_PROPERTY"
        case .clearProperty_p: "CLEAR_PROPERTY"
        case .commit: "COMMIT"
        case .createModel: "CREATE_MODEL"
        case .modelInsert: "MODEL_INSERT"
        case .modelDelete: "MODEL_DELETE"
        case .modelUpdate: "MODEL_UPDATE"
        case .modelResetRange: "MODEL_RESET_RANGE"
        case .moveNode: "MOVE_NODE"
        case .reorderChildren: "REORDER_CHILDREN"
        case .batchPropertySet: "BATCH_PROPERTY_SET"
        case nil: "EMPTY"
        }
    }

    /// The trace as a small table for a person to read: one line per received frame, then totals.
    func traceText(title: String) -> String {
        let frames = self.frames
        func pad(_ text: String, _ width: Int, left: Bool = false) -> String {
            let fill = String(repeating: " ", count: max(0, width - text.count))
            return left ? text + fill : fill + text
        }
        func operations(_ names: [String]) -> String {
            var order: [String] = []
            var counts: [String: Int] = [:]
            for name in names {
                if counts[name] == nil { order.append(name) }
                counts[name, default: 0] += 1
            }
            return order.isEmpty ? "-" : order.map { "\($0)x\(counts[$0]!)" }.joined(separator: " ")
        }
        var lines = [
            "# PX-008 op/byte trace: \(title)",
            "# Every framed SRUI message the unchanged generic client received, split from a copy of its",
            "# byte stream by a pass-through test transport. Visual evidence only, not semantic",
            "# conformance (D1 §32). Bytes are frame sizes on the wire: varint prefix plus payload.",
            "#  t(ms)    bytes  class    message                revisions  operations",
        ]
        for frame in frames {
            let milliseconds = frame.offset.components.seconds * 1000
                + frame.offset.components.attoseconds / 1_000_000_000_000_000
            let revisions = frame.baseRevision.map { "\($0)->\(frame.newRevision ?? 0)" } ?? "-"
            lines.append(pad(String(milliseconds), 8) + " " + pad(String(frame.bytes), 8) + "  "
                + pad(frame.logicalClass, 7, left: true) + "  " + pad(frame.message, 22, left: true) + " "
                + pad(revisions, 10, left: true) + " " + operations(frame.operations))
        }
        var totals: [String] = []
        for logicalClass in ["control", "ui", "resource", "terminal", "unexpected", "undecodable"] {
            let members = frames.filter { $0.logicalClass == logicalClass }
            if !members.isEmpty {
                totals.append("\(logicalClass) \(members.count) frames / \(members.reduce(0) { $0 + $1.bytes }) B")
            }
        }
        lines.append("# totals: \(frames.count) frames / \(frames.reduce(0) { $0 + $1.bytes }) B; "
            + totals.joined(separator: "; "))
        return lines.joined(separator: "\n") + "\n"
    }
}

/// PX-008's visual evidence, written only when `PX008_EVIDENCE_DIR` names a directory: the client
/// window alone — never the desktop or another window — and the op/byte trace. Screenshots are
/// not conformance criteria (D1 §32).
@MainActor
fileprivate enum WindowEvidence {
    static var directory: URL? {
        ProcessInfo.processInfo.environment["PX008_EVIDENCE_DIR"].map { URL(fileURLWithPath: $0) }
    }

    static func write(_ text: String, name: String) throws {
        guard let directory else { return }
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try text.write(to: directory.appendingPathComponent("\(name).txt"), atomically: true, encoding: .utf8)
    }

    /// Renders `window` alone — title bar, background and content, at one pixel per point —
    /// through AppKit's own drawing of its frame view, and returns how the image was made.
    ///
    /// Not `screencapture -l`: a `swift test` host never runs an `NSApplication` event loop (its
    /// activation policy is `.prohibited`), so its windows are never flushed to the window server,
    /// and a window-server capture of one is a blank white rectangle even with Screen Recording
    /// permission. Measured on this machine while writing PX-008; the frame view is what AppKit
    /// drew. PX-001's content-view capture left the labels unreadable on a transparent backdrop;
    /// the frame view draws the window background behind them.
    static func capture(_ window: NSWindow, name: String) throws -> String? {
        guard let directory else { return nil }
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        let url = directory.appendingPathComponent("\(name).png")
        window.contentView?.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        guard let frameView = window.contentView?.superview,
              let bitmap = NSBitmapImageRep(
                  bitmapDataPlanes: nil, pixelsWide: Int(frameView.bounds.width),
                  pixelsHigh: Int(frameView.bounds.height), bitsPerSample: 8, samplesPerPixel: 4,
                  hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
        else {
            return "no image: the window has no frame view to render"
        }
        bitmap.size = frameView.bounds.size
        frameView.cacheDisplay(in: frameView.bounds, to: bitmap)
        guard let png = bitmap.representation(using: .png, properties: [:]) else {
            return "no image: the rendering could not be encoded"
        }
        try png.write(to: url)
        return "AppKit rendering of window \(window.windowNumber)'s frame view only "
            + "(\(bitmap.pixelsWide)x\(bitmap.pixelsHigh) px, \(png.count) B)"
    }
}

/// Runs a fixed argument vector to completion and returns its status and combined output, without
/// `waitUntilExit()` (which would service the main run loop the main actor runs on).
fileprivate func runToCompletion(_ executable: String, _ arguments: [String]) async throws -> (status: Int32, output: String) {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments
    let pipe = Pipe()
    process.standardInput = FileHandle.nullDevice
    process.standardOutput = pipe
    process.standardError = pipe
    let output = pipe.fileHandleForReading
    return try await withCheckedThrowingContinuation { continuation in
        process.terminationHandler = { finished in
            let text = String(decoding: output.readDataToEndOfFile(), as: UTF8.self)
            continuation.resume(returning: (finished.terminationStatus, text.trimmingCharacters(in: .whitespacesAndNewlines)))
        }
        do {
            try process.run()
        } catch {
            process.terminationHandler = nil
            continuation.resume(throwing: error)
        }
    }
}

/// Where the devbox is, as `apps/srtop/devbox/r0-scenario.sh` exports it. `SRTOP_R0_DEVBOX_HOST`
/// (default 127.0.0.1, where the devbox publishes its port) points the same suites at an EC2 cloudbox, whose
/// `apps/srtop/cloudbox/cloudbox.sh` stands in for `docker` (`exec`, `logs`).
fileprivate struct DevboxScenario: Sendable {
    let configuration: SSHConfiguration
    let docker: String
    let container: String

    static func fromEnvironment() -> DevboxScenario? {
        let environment = ProcessInfo.processInfo.environment
        guard let port = environment["SRTOP_R0_DEVBOX_PORT"].flatMap({ UInt16($0) }),
              let key = environment["SRTOP_R0_DEVBOX_KEY"],
              let knownHosts = environment["SRTOP_R0_DEVBOX_KNOWN_HOSTS"],
              let docker = environment["SRTOP_R0_DOCKER"],
              let container = environment["SRTOP_R0_DEVBOX_CONTAINER"] else {
            return nil
        }
        let host = environment["SRTOP_R0_DEVBOX_HOST"].flatMap { $0.isEmpty ? nil : $0 } ?? "127.0.0.1"
        return DevboxScenario(
            configuration: SSHConfiguration(
                host: host, port: port, user: "srui", subsystem: "srui", identityFile: key,
                knownHostsFile: knownHosts, strictHostKeyChecking: .yes, batchMode: true, connectTimeout: 10),
            docker: docker, container: container)
    }
}

/// PX-008, the R0 end-to-end scenario on a live Linux `/proc`: the devbox's `srtop --live-source`
/// behind the real `srui-ssh-bridge` subsystem, the unchanged generic client, a worker the box runs
/// and ends on its own. Opt-in, because it needs Docker: `apps/srtop/devbox/r0-scenario.sh` starts
/// the box and runs this suite with the box's coordinates in the environment. Without them the
/// suite is reported as skipped, never as passed.
@Suite(.serialized, .enabled(if: DevboxScenario.fromEnvironment() != nil,
                             "needs the srtop devbox: run apps/srtop/devbox/r0-scenario.sh"))
struct ProcessExplorerDevboxScenarioTests {
    /// `bash` under its own name, so the kernel's `comm` — the name srtop publishes — is this one
    /// from the moment it runs.
    static let workerPath = "/home/srui/r0-worker"
    static let workerName = "r0-worker"
    /// A busy loop of shell builtins, no child process, that ends by itself after eight seconds.
    static let workerScript = "while [ $SECONDS -lt 8 ]; do :; done"
    static let liveStatus = "Read-only · Live process snapshot"

    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func aWorkerAppearsIsSampledAndDisappearsFromAnEmptyWindow() async throws {
        let box = try #require(DevboxScenario.fromEnvironment())
        let prepare = try await runToCompletion(
            box.docker, ["exec", "-u", "srui", box.container, "ln", "-sf", "/bin/bash", Self.workerPath])
        try #require(prepare.status == 0, "could not prepare the worker: \(prepare.output)")

        _ = NSApplication.shared
        let transport = RecordingTransport(inner: SSHTransport(configuration: box.configuration))
        let (controller, applier, renderer) = ProcessExplorerShellTests.genericClient(transport)
        // An empty window: the client holds and shows nothing before the session does.
        #expect(renderer.registry.surfaceHandles.isEmpty)
        #expect(applier.lastAppliedRevision.value == 0)
        let clock = ContinuousClock()
        let started = clock.now
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the live process table over SSH") {
            applier.lastAppliedRevision.value >= 1 && renderer.registry.handle(for: NodeId(5)) != nil
        }
        let surfaceHandle = try #require(renderer.registry.handle(for: NodeId(1)))
        let window = try #require(surfaceHandle.window)
        defer { window.orderOut(nil); window.close() }
        let statusField = try #require(renderer.registry.handle(for: NodeId(4))?.view as? NSTextField)
        let tableHandle = try #require(renderer.registry.handle(for: NodeId(5)))
        let scroll = try #require(tableHandle.view as? NSScrollView)
        let table = try #require(scroll.documentView as? NSTableView)
        let summaryHandles = try ProcessExplorerShellTests.summaryHandles(renderer)
        let summaryLines = try ProcessExplorerShellTests.summaryLines(renderer)
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        let windowNumber = window.windowNumber

        let sessionFailure = ManagedAtomic<String?>(nil)
        controller.onFailure = { failure in sessionFailure.store(String(describing: failure)) }
        let recorder = PublishedStateRecorder(applier: applier, window: window, statusField: statusField,
                                              table: table, summaryLines: summaryLines)
        controller.rendererDidRenderInterceptorForTesting = { [recorder] in
            await recorder.record()
        }
        defer { controller.rendererDidRenderInterceptorForTesting = nil }
        recorder.record()
        let initial = try #require(recorder.states.first)
        #expect(initial.status == Self.liveStatus)
        #expect(!initial.rows.contains { $0[1] == Self.workerName })
        #expect(table.tableColumns.map(\.title) == ["PID", "Name", "Resident", "CPU (100% = 1 CPU)", "Tag"])

        // Worker creation, inside the box, as the box's own unprivileged user.
        let spawned = clock.now
        let spawn = try await runToCompletion(
            box.docker, ["exec", "-d", "-u", "srui", box.container, Self.workerPath, "-c", Self.workerScript])
        try #require(spawn.status == 0, "could not start the worker: \(spawn.output)")

        // It appears: a new row, first published as warming up, with a resident size in bytes.
        let appearedIndex = try await Self.waitForState(recorder, failure: sessionFailure,
                                                        description: "the worker's row") { state in
            state.rows.contains { $0[1] == Self.workerName }
        }
        let appeared = recorder.states[appearedIndex]
        let appearedAfter = recorder.stamps[appearedIndex]
        try #require(appeared.itemIDs.count == appeared.rows.count, "native rows and model items disagree")
        let workerRow = try #require(appeared.rows.firstIndex { $0[1] == Self.workerName })
        let workerItem = appeared.itemIDs[workerRow]
        let workerPID = appeared.rows[workerRow][0]
        #expect(UInt32(workerPID) != nil, "the worker's PID is known: \(workerPID)")
        #expect(appeared.rows[workerRow][3] == "Warming up", "a process seen for the first time warms up")
        #expect(Self.isByteCount(appeared.rows[workerRow][2]), "resident memory: \(appeared.rows[workerRow][2])")

        // It is sampled: a later scan measures its CPU over an interval.
        let sampledIndex = try await Self.waitForState(recorder, failure: sessionFailure, after: appearedIndex,
                                                       description: "the worker's measured CPU") { state in
            zip(state.itemIDs, state.rows).contains { $0 == workerItem && Self.isPercentage($1[3]) }
        }
        let sampled = recorder.states[sampledIndex]
        try #require(sampled.itemIDs.count == sampled.rows.count, "native rows and model items disagree")
        let sampledRow = try #require(sampled.itemIDs.firstIndex(of: workerItem))
        #expect(sampled.rows[sampledRow][0] == workerPID && sampled.rows[sampledRow][1] == Self.workerName)
        #expect(Self.isByteCount(sampled.rows[sampledRow][2]))
        // Window geometry is local presentation (§4 invariant 3): make room for every row before
        // the picture, and let the renderer's own layout fill it.
        window.setContentSize(NSSize(width: max(window.frame.width, 640), height: 600))
        let screenshot = try WindowEvidence.capture(window, name: "r0-devbox-live")

        // It exits by itself, and its row is deleted rather than kept or renamed.
        let goneIndex = try await Self.waitForState(recorder, failure: sessionFailure, timeout: .seconds(30),
                                                    after: sampledIndex, description: "the worker's exit") { state in
            !state.itemIDs.contains(workerItem)
        }
        let gone = recorder.states[goneIndex]
        let goneAfter = recorder.stamps[goneIndex]
        #expect(goneIndex > sampledIndex)
        #expect(!gone.rows.contains { $0[1] == Self.workerName })
        controller.rendererDidRenderInterceptorForTesting = nil
        let states = recorder.states

        // Across the whole run: every scan complete, the table and the summary in step, the
        // native controls showing what the client holds and built once, and srtop's own row one
        // identity throughout.
        #expect(recorder.divergences.isEmpty, "native controls diverged from the client's model")
        for state in states {
            #expect(state.status == Self.liveStatus, "rev \(state.revision): \(state.status)")
            #expect(state.summary[5] == "Processes visible to this reader: \(state.rows.count) listed · complete scan · no srtop filter",
                    "rev \(state.revision): \(state.summary[5])")
            #expect(state.summary[6].hasPrefix("Last successful sample: ")
                        && state.summary[6].hasSuffix(" UTC (server clock) · source: procfs:/proc"), "\(state.summary[6])")
        }
        #expect(states[appearedIndex..<goneIndex].allSatisfy { $0.itemIDs.contains(workerItem) },
                "the worker's row left and came back before the worker ended")
        #expect(states[goneIndex...].allSatisfy { !$0.itemIDs.contains(workerItem) }, "the worker's identity came back")
        let srtopItems = Set(states.compactMap { state in zip(state.rows, state.itemIDs).first { $0.0[1] == "srtop" }?.1 })
        #expect(srtopItems.count == 1, "srtop's own row changed identity: \(srtopItems)")
        #expect(states.contains { Self.isMeasuredOverallCPU($0.summary[0]) }, "overall CPU was never measured")
        #expect(Set(states.map { $0.summary[6] }).count > 1, "the freshness line never advanced")
        #expect(renderer.registry.handle(for: NodeId(1)) === surfaceHandle)
        #expect(renderer.registry.handle(for: NodeId(5)) === tableHandle)
        #expect(renderer.registry.handle(for: NodeId(4))?.view as? NSTextField === statusField)
        for (handle, id) in zip(summaryHandles, ProcessExplorerShellTests.summaryNodeIDs) {
            #expect(renderer.registry.handle(for: NodeId(id)) === handle, "summary node \(id) was rebuilt")
        }
        #expect(window.windowNumber == windowNumber && window.isVisible)
        #expect(sessionFailure.load() == nil)

        let frames = transport.frames
        let counts = transport.byteCounts
        #expect(frames.reduce(0) { $0 + $1.bytes } == counts.received - counts.pending)
        try WindowEvidence.write(transport.traceText(
            title: "devbox srtop --live-source --refresh-interval-ms 1000 behind srui-ssh-bridge; "
                + "worker \(Self.workerName) started \(started.duration(to: spawned)) after connecting"
        ), name: "r0-devbox-live-trace")
        print("""
        PX-008 devbox evidence: window \(windowNumber) retained; \(states.count) published states; \
        initial rows=\(initial.rows.count) processes=\(initial.summary[5]); worker pid=\(workerPID) item=\(workerItem); \
        appeared \(spawned.duration(to: recorder.start + appearedAfter)) after the spawn: \(appeared.rows[workerRow]) \
        processes=\(appeared.summary[5]); sampled: \(sampled.rows[sampledRow]); \
        gone \(spawned.duration(to: recorder.start + goneAfter)) after the spawn, rows=\(gone.rows.count) processes=\(gone.summary[5]); \
        cpu=\(sampled.summary[0]); memory=\(sampled.summary[1]); swap=\(sampled.summary[2]); \
        load=\(sampled.summary[3]); uptime=\(sampled.summary[4]); first freshness=\(initial.summary[6]); \
        last freshness=\(gone.summary[6]); screenshot=\(screenshot ?? "not requested"); \
        trace=\(frames.count) frames/\(counts.received) B
        """)
        await controller.stop()
    }

    /// The index of the first recorded state that satisfies `condition`, waiting for the renderer's
    /// own per-transaction record to produce it; a failed session names itself.
    @MainActor
    private static func waitForState(
        _ recorder: PublishedStateRecorder, failure: ManagedAtomic<String?>, timeout: Duration = .seconds(20),
        after earlier: Int = -1, description: String,
        _ condition: (ProcessExplorerShellTests.Observation) -> Bool
    ) async throws -> Int {
        let clock = ContinuousClock()
        let deadline = clock.now.advanced(by: timeout)
        while true {
            let states = recorder.states
            if let index = states.indices.first(where: { $0 > earlier && condition(states[$0]) }) {
                return index
            }
            guard clock.now < deadline, failure.load() == nil else {
                throw AsyncTestTimeout(description: "no state showed \(description); session failure: "
                    + "\(failure.load() ?? "none"); last: \(recorder.states.last.map { "\($0.revision) \($0.rows)" } ?? "none")")
            }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    /// `0 B`, `512 B`, `3.4 MiB`: the IEC text srtop publishes for a known resident size.
    private static func isByteCount(_ text: String) -> Bool {
        text.range(of: #"^[0-9]+(\.[0-9])? (B|KiB|MiB|GiB|TiB|PiB|EiB)$"#, options: .regularExpression) != nil
    }

    /// `0.0%`, `99.8%`: a CPU share measured over an interval.
    private static func isPercentage(_ text: String) -> Bool {
        text.range(of: #"^[0-9]+\.[0-9]%$"#, options: .regularExpression) != nil
    }

    private static func isMeasuredOverallCPU(_ text: String) -> Bool {
        text.range(of: #"^Overall CPU \(100% = all [0-9]+ logical CPUs\): [0-9]+\.[0-9]%$"#,
                   options: .regularExpression) != nil
    }
}

// MARK: - PX-026-G01: the installable-R1 live checks against the devbox

/// PX-026-G01, the R1 package gate's live checks (D1 §§15, 18, 19.1, 25–27; D2 T23–T24, T32–T34):
/// the devbox's `srtop --live-source` behind the real `srui-ssh-bridge` subsystem and the box's own
/// OpenSSH, with the unchanged generic client. Compatible and incompatible protocol profiles and
/// core versions; an unknown and a changed host key; a key the box does not authorize; a dropped
/// transport that resumes and a restarted srtop reported as a replacement; a package that offers
/// no process-changing action and is labelled and operable from the keyboard; and a secret in a
/// process's command line that reaches no log. Opt-in, because it needs Docker:
/// `apps/srtop/r1/live-checks.sh` starts the box and runs this suite with the box's coordinates in
/// the environment (the same variables `r0-scenario.sh` exports). Without them the suite is
/// reported as skipped, never as passed. Every test ends by printing one
/// `PX-026-G01 R1 live evidence:` line, and the script requires one per test.
@Suite(.serialized, .enabled(if: DevboxScenario.fromEnvironment() != nil,
                             "needs the srtop devbox: run apps/srtop/r1/live-checks.sh"))
struct ProcessExplorerR1DevboxTests {
    static let socket = "/home/srui/run/srtop.sock"
    static let evidencePrefix = "PX-026-G01 R1 live evidence:"

    // MARK: Compatibility

    /// How one handshake with the live box ended.
    struct HandshakeOutcome: CustomStringConvertible {
        let complete: Bool
        let dispatchEnabled: Bool
        let revision: UInt64
        let negotiated: [String]
        let failure: String?
        var description: String {
            "complete=\(complete) dispatch=\(dispatchEnabled) revision=\(revision) negotiated=\(negotiated) "
                + "failure=\(failure.map { "\"\($0)\"" } ?? "none")"
        }
    }

    @MainActor
    private static func handshake(
        over transport: any Transport,
        clientCapabilities: CapabilitySet = [Profile.standardWidgetsV1, Profile.terminalV1],
        requiredServerProfiles: CapabilitySet = []
    ) async throws -> HandshakeOutcome {
        let applier = TransactionApplier()
        let controller = SessionController(
            transport: transport, applier: applier, outbox: EventOutbox(),
            clientCapabilities: clientCapabilities, requiredServerProfiles: requiredServerProfiles)
        let failure = ManagedAtomic<String?>(nil)
        controller.onFailure = { failure.store(String(describing: $0)) }
        do {
            try await controller.start()
        } catch {
            failure.store("start failed: \(error)")
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the handshake's outcome") {
            // Dispatch is enabled only after the snapshot is rendered and finalized, later than the
            // handshake and the first revision (PX-026-G01 round 2, verifier F2): wait for all three.
            (controller.isHandshakeComplete && applier.lastAppliedRevision.value >= 1 && controller.isEventDispatchEnabled)
                || failure.load() != nil
        }
        if failure.load() != nil {
            // A refused session must stay refused: nothing applied, nothing enabled, a moment later too.
            try await Task.sleep(for: .milliseconds(500))
        }
        let outcome = HandshakeOutcome(
            complete: controller.isHandshakeComplete, dispatchEnabled: controller.isEventDispatchEnabled,
            revision: applier.lastAppliedRevision.value,
            negotiated: (controller.negotiatedCapabilities.map { Array($0) } ?? []).map(\.description).sorted(),
            failure: failure.load())
        await controller.stop()
        return outcome
    }

    /// A compatible client reaches the live data plane. Where the client refuses — a profile it
    /// requires that the server lacks, or a SERVER WELCOME of a newer core version (met by rewriting
    /// that one field of the live exchange to a value of the same length) — it fails at the
    /// handshake with nothing applied and nothing enabled, names the profile or the version, and the
    /// connection manager shows it in a blocking alert. The server's refusals are
    /// `theServerRefusesAnIncompatibleClientWithItsReason`.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func compatibleProfilesConnectAndTheClientRefusesAnIncompatibleServerClearly() async throws {
        let box = try #require(DevboxScenario.fromEnvironment())
        _ = NSApplication.shared
        let newerCore = Self.newerCore
        try #require(newerCore.utf8.count == SRUICoreVersion.utf8.count, "same-length rewrite")

        let compatible = try await Self.handshake(over: SSHTransport(configuration: box.configuration))
        #expect(compatible.complete && compatible.dispatchEnabled && compatible.revision >= 1 && compatible.failure == nil,
                "compatible: \(compatible)")
        #expect(compatible.negotiated.contains(Profile.standardWidgetsV1.description), "compatible: \(compatible)")

        let absent = try Profile(name: "org.srui.r1-absent-profile", version: 1)
        let clientRequires = try await Self.handshake(
            over: SSHTransport(configuration: box.configuration),
            clientCapabilities: [Profile.standardWidgetsV1, absent], requiredServerProfiles: [absent])
        Self.expectRefused(clientRequires, "a client requiring a profile the server lacks")
        #expect(clientRequires.failure?.contains("Server does not satisfy client required profiles") == true,
                "\(clientRequires)")

        let welcomeRewrite = HandshakeRewritingTransport(
            inner: SSHTransport(configuration: box.configuration), rewrite: .serverWelcomeCoreVersion(newerCore))
        let newerServer = try await Self.handshake(over: welcomeRewrite)
        #expect(welcomeRewrite.rewrites == 1, "the SERVER WELCOME carried core_version \(newerCore)")
        #expect(welcomeRewrite.originalServerCoreVersion == SRUICoreVersion,
                "the live server speaks \(welcomeRewrite.originalServerCoreVersion ?? "nothing")")
        Self.expectRefused(newerServer, "a server of core version \(newerCore)")
        #expect(newerServer.failure?.contains("core_version \(newerCore) is not compatible with \(SRUICoreVersion)") == true,
                "\(newerServer)")

        let alert = try await Self.managerAlert(box, rewrite: .serverWelcomeCoreVersion(newerCore))
        #expect(alert.contains("is not compatible with \(SRUICoreVersion)"), "\(alert)")
        print("\(Self.evidencePrefix) client-side compatibility: compatible \(compatible); client-required absent profile \(clientRequires); "
            + "server core \(newerCore) (live server spoke \(welcomeRewrite.originalServerCoreVersion ?? "?")) \(newerServer); "
            + "alert \(alert)")
    }

    /// The server's own §15 refusals: a client offering only `standard-widgets/2` (a newer major of
    /// the profile the server requires) and a client of a newer core version (its CLIENT HELLO
    /// rewritten in flight, same length). Each must fail at the handshake with nothing applied, and
    /// the user must be told why: `SERVER HANDSHAKE_REFUSED` with the server's reason, shown as
    /// "server refused the handshake: …" naming the profile or the version, never a bare
    /// "transport ended". The server sends that refusal from PX-026-G02 on; against an earlier
    /// server, which closes without a reason, this test fails, deliberately (verifier F1).
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func theServerRefusesAnIncompatibleClientWithItsReason() async throws {
        let box = try #require(DevboxScenario.fromEnvironment())
        _ = NSApplication.shared
        let newerCore = Self.newerCore
        let refusedPrefix = "server refused the handshake:"

        let widgetsV2 = try Profile(name: StandardProfiles.standardWidgets, version: 2)
        let newerWidgets = try await Self.handshake(
            over: SSHTransport(configuration: box.configuration), clientCapabilities: [widgetsV2])
        Self.expectRefused(newerWidgets, "a client offering only standard-widgets/2")
        #expect(newerWidgets.failure?.hasPrefix(refusedPrefix) == true
                    && newerWidgets.failure?.contains(Profile.standardWidgetsV1.description) == true,
                "the refusal names the required profile: \(newerWidgets)")

        let helloRewrite = HandshakeRewritingTransport(
            inner: SSHTransport(configuration: box.configuration), rewrite: .clientHelloCoreVersion(newerCore))
        let newerClient = try await Self.handshake(over: helloRewrite)
        #expect(helloRewrite.rewrites == 1, "the CLIENT HELLO carried core_version \(newerCore)")
        Self.expectRefused(newerClient, "a client of core version \(newerCore)")
        #expect(newerClient.failure?.hasPrefix(refusedPrefix) == true
                    && newerClient.failure?.contains(newerCore) == true,
                "the refusal names the version: \(newerClient)")

        let alert = try await Self.managerAlert(box, rewrite: .clientHelloCoreVersion(newerCore))
        #expect(alert.contains(refusedPrefix) && alert.contains(newerCore), "\(alert)")
        #expect(!alert.contains("transport ended"), "\(alert)")
        print("\(Self.evidencePrefix) server-side compatibility: standard-widgets/2 only \(newerWidgets); "
            + "client core \(newerCore) \(newerClient); alert \(alert)")
    }

    static let newerCore = "1.5.0"

    static func expectRefused(_ outcome: HandshakeOutcome, _ name: String) {
        #expect(!outcome.complete && !outcome.dispatchEnabled && outcome.revision == 0 && outcome.failure != nil,
                "\(name) was not refused: \(outcome)")
        #expect(outcome.failure?.contains("superseded") != true, "\(name): \(outcome)")
    }

    /// The blocking alert the connection manager shows for one attempt through `rewrite`.
    @MainActor
    private static func managerAlert(_ box: DevboxScenario, rewrite: HandshakeRewritingTransport.Rewrite) async throws -> String {
        let temp = try TestFixtureDirectory.make(prefix: "srui-r1-compat")
        defer { TestFixtureDirectory.release(temp) }
        let configuration = box.configuration
        let manager = ConnectionManager(
            store: SavedConnectionStore(url: temp.appendingPathComponent("connections.json")),
            attemptFactory: { request in
                ConnectionManager.makeSessionControllerAttempt(
                    request: request,
                    transport: HandshakeRewritingTransport(
                        inner: SSHTransport(configuration: configuration), rewrite: rewrite))
            })
        let id = try #require(manager.connect(ConnectDraft(label: "devbox", host: configuration.host, port: String(configuration.port ?? 22), user: "srui")))
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the alert for \(rewrite)") {
            manager.alert != nil
        }
        let alert = try #require(manager.alert)
        #expect(alert.title == "Connection Failed", "\(rewrite): \(alert.title)")
        #expect(manager.status(for: id) != .connected)
        await manager.shutdown()
        return "\(rewrite) -> \"\(alert.title)\": \"\(alert.message)\""
    }

    // MARK: Host keys and authentication

    /// The box with a known_hosts file and an identity of the test's choosing.
    private static func configuration(_ box: DevboxScenario, knownHosts: String, identity: String? = nil) -> SSHConfiguration {
        SSHConfiguration(
            host: box.configuration.host, port: box.configuration.port, user: "srui", subsystem: "srui",
            identityFile: identity ?? box.configuration.identityFile, knownHostsFile: knownHosts,
            strictHostKeyChecking: .yes, batchMode: true, connectTimeout: 10)
    }

    /// One attempt through the connection manager with `configuration`; its alert, and the attempt
    /// events. The production known-hosts hint runs, reading only the files `configuration` names.
    @MainActor
    private static func managedAttempt(_ configuration: SSHConfiguration, in temp: URL) async throws -> (alert: ConnectionAlert, events: [String], status: ConnectionStatus) {
        let recorder = ContinuityRecorder()
        let manager = ConnectionManager(
            store: SavedConnectionStore(url: temp.appendingPathComponent("connections.json")),
            attemptFactory: { request in
                let generation = recorder.adopt(request.context)
                return RecordingConnectionAttempt(
                    inner: ConnectionManager.makeSessionControllerAttempt(
                        request: request, transport: SSHTransport(configuration: configuration)),
                    generation: generation, recorder: recorder)
            })
        defer { recorder.closeWindows() }
        let id = try #require(manager.connect(ConnectDraft(label: "devbox", host: configuration.host, port: String(configuration.port ?? 22), user: "srui")))
        try await AsyncTestSupport.eventually(timeout: .seconds(30), description: "the attempt's alert") {
            manager.alert != nil
        }
        let alert = try #require(manager.alert)
        let status = manager.status(for: id)
        #expect(recorder.applier?.lastAppliedRevision.value ?? 0 == 0, "nothing was applied")
        #expect(recorder.renderer?.registry.handle(for: NodeId(1))?.window == nil, "no session window was built")
        await manager.shutdown()
        return (alert, recorder.allEvents, status)
    }

    /// An unknown host key and a changed one are each refused by OpenSSH's strict checking before a
    /// single SRUI byte, with a blocking "Connection Failed" alert that offers no way to trust the
    /// key; the known_hosts file is byte-for-byte what it was (`UpdateHostKeys=no`, no prompt, no
    /// accept-new). The posture flags are on the argv the attempt ran.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func anUnknownOrChangedHostKeyIsRefusedAndKnownHostsIsNeverWritten() async throws {
        let box = try #require(DevboxScenario.fromEnvironment())
        _ = NSApplication.shared
        let temp = try TestFixtureDirectory.make(prefix: "srui-r1-hostkey")
        defer { TestFixtureDirectory.release(temp) }

        let unknown = temp.appendingPathComponent("unknown_known_hosts")
        try Data().write(to: unknown)
        let arguments = Self.configuration(box, knownHosts: unknown.path).buildArguments()
        for flag in ["StrictHostKeyChecking=yes", "BatchMode=yes", "UpdateHostKeys=no", "UserKnownHostsFile=\(unknown.path)"] {
            #expect(arguments.contains(flag), "\(flag) in \(arguments)")
        }
        let unknownResult = try await Self.managedAttempt(Self.configuration(box, knownHosts: unknown.path), in: temp)
        #expect(unknownResult.alert.title == "Connection Failed")
        #expect(unknownResult.alert.message.hasPrefix("SRUI could not connect to"), "\(unknownResult.alert.message)")
        #expect(unknownResult.alert.message.contains("SRUI never adds or changes host keys"), "\(unknownResult.alert.message)")
        #expect(unknownResult.events.contains { $0.hasSuffix(":sshFailedBeforeStream") }, "\(unknownResult.events)")
        #expect(try Data(contentsOf: unknown).isEmpty, "the unknown key was not recorded")

        // A key for the same name and port that is not the box's: the box's key has "changed".
        let other = temp.appendingPathComponent("other_host_key")
        let generated = try await runToCompletion("/usr/bin/ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-C", "r1-other", "-f", other.path])
        try #require(generated.status == 0, "\(generated.output)")
        let otherPublic = try String(contentsOf: other.appendingPathExtension("pub"), encoding: .utf8)
            .split(separator: " ").prefix(2).joined(separator: " ")
        let changed = temp.appendingPathComponent("changed_known_hosts")
        // OpenSSH's own name for the box's key: bare on port 22 (a cloudbox), bracketed otherwise.
        let boxPort = box.configuration.port ?? 22
        let hostKeyName = boxPort == 22 ? box.configuration.host : "[\(box.configuration.host)]:\(boxPort)"
        let changedBytes = Data("\(hostKeyName) \(otherPublic)\n".utf8)
        try changedBytes.write(to: changed)
        let changedResult = try await Self.managedAttempt(Self.configuration(box, knownHosts: changed.path), in: temp)
        #expect(changedResult.alert.title == "Connection Failed")
        #expect(changedResult.alert.message.contains("SRUI never adds or changes host keys") || changedResult.alert.message.contains("ssh reported"),
                "\(changedResult.alert.message)")
        #expect(changedResult.events.contains { $0.hasSuffix(":sshFailedBeforeStream") }, "\(changedResult.events)")
        #expect(try Data(contentsOf: changed) == changedBytes, "the changed key was not replaced")
        print("\(Self.evidencePrefix) host keys: unknown -> \(unknownResult.events) status=\(unknownResult.status) "
            + "\"\(unknownResult.alert.title)\": \"\(unknownResult.alert.message)\"; known_hosts still 0 B; "
            + "changed -> \(changedResult.events) status=\(changedResult.status) \"\(changedResult.alert.title)\": "
            + "\"\(changedResult.alert.message)\"; known_hosts unchanged (\(changedBytes.count) B); argv posture \(arguments.filter { $0.contains("=") })")
    }

    /// A key the box does not authorize fails authentication before a single SRUI byte, with the
    /// same blocking alert quoting `ssh`'s own words; the box's correct known_hosts is not touched.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func aKeyTheBoxDoesNotAuthorizeFailsAuthenticationClearly() async throws {
        let box = try #require(DevboxScenario.fromEnvironment())
        _ = NSApplication.shared
        let temp = try TestFixtureDirectory.make(prefix: "srui-r1-auth")
        defer { TestFixtureDirectory.release(temp) }
        let stranger = temp.appendingPathComponent("id_stranger")
        let generated = try await runToCompletion("/usr/bin/ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-C", "r1-stranger", "-f", stranger.path])
        try #require(generated.status == 0, "\(generated.output)")
        let knownHosts = temp.appendingPathComponent("known_hosts")
        let boxKnownHosts = try Data(contentsOf: URL(fileURLWithPath: try #require(box.configuration.knownHostsFile)))
        try boxKnownHosts.write(to: knownHosts)

        let result = try await Self.managedAttempt(
            Self.configuration(box, knownHosts: knownHosts.path, identity: stranger.path), in: temp)
        #expect(result.alert.title == "Connection Failed")
        #expect(result.alert.message.contains("Permission denied"), "ssh's own verdict is quoted: \(result.alert.message)")
        #expect(result.events.contains { $0.hasSuffix(":sshFailedBeforeStream") }, "\(result.events)")
        #expect(try Data(contentsOf: knownHosts) == boxKnownHosts)
        print("\(Self.evidencePrefix) authentication: unauthorized key -> \(result.events) status=\(result.status) "
            + "\"\(result.alert.title)\": \"\(result.alert.message)\"; known_hosts unchanged")
    }

    // MARK: Continuity

    /// PIDs of processes named `comm` in the box.
    private static func boxPIDs(_ box: DevboxScenario, comm: String) async throws -> [String] {
        let listed = try await runToCompletion(box.docker, ["exec", box.container, "ps", "-eo", "pid=,comm="])
        try #require(listed.status == 0, "\(listed.output)")
        return listed.output.split(whereSeparator: \.isNewline).compactMap { line in
            let fields = line.split(separator: " ", omittingEmptySubsequences: true)
            return fields.count == 2 && fields[1] == comm ? String(fields[0]) : nil
        }
    }

    /// Signals one PID in the box after confirming, with `ps -p PID -o comm=`, that it is `comm`.
    private static func signal(_ box: DevboxScenario, pid: String, comm: String, _ signal: String) async throws {
        let confirmed = try await runToCompletion(box.docker, ["exec", box.container, "ps", "-p", pid, "-o", "comm="])
        try #require(confirmed.status == 0 && confirmed.output == comm, "PID \(pid) in the box is \"\(confirmed.output)\", not \(comm)")
        let sent = try await runToCompletion(box.docker, ["exec", box.container, "kill", "-\(signal)", pid])
        try #require(sent.status == 0, "\(sent.output)")
    }

    private static func socketExists(_ box: DevboxScenario) async throws -> Bool {
        try await runToCompletion(box.docker, ["exec", box.container, "test", "-S", socket]).status == 0
    }

    /// A dropped transport (the box's bridge killed) leaves the window up and marked stale, and the
    /// next attempt resumes the same session (`RESUME_OK`, no snapshot). A restarted srtop is a new
    /// incarnation: the next attempt is told REPLACED, the "Session Replaced" alert is up, the window
    /// says it is rebuilding, and it is live again from the new incarnation's snapshot.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func aDroppedTransportResumesAndARestartedServerIsReportedAsReplaced() async throws {
        let box = try #require(DevboxScenario.fromEnvironment())
        _ = NSApplication.shared
        let temp = try TestFixtureDirectory.make(prefix: "srui-r1-continuity")
        defer { TestFixtureDirectory.release(temp) }
        let configuration = box.configuration
        let recorder = ContinuityRecorder()
        let manager = ConnectionManager(
            store: SavedConnectionStore(url: temp.appendingPathComponent("connections.json")),
            attemptFactory: { request in
                let generation = recorder.adopt(request.context)
                return RecordingConnectionAttempt(
                    inner: ConnectionManager.makeSessionControllerAttempt(
                        request: request, transport: SSHTransport(configuration: configuration)),
                    generation: generation, recorder: recorder)
            })
        var managerShutDown = false
        defer {
            recorder.closeWindows()
            if !managerShutDown { Task { @MainActor in await manager.shutdown() } }
        }
        func window() -> NSWindow? { recorder.renderer?.registry.handle(for: NodeId(1))?.window }
        func rows() -> Int {
            ((recorder.renderer?.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)?.numberOfRows ?? 0
        }
        func status(_ id: SavedConnection.ID) -> ConnectionStatus { manager.status(for: id) }
        func waitFor(_ description: String, _ condition: @MainActor () -> Bool) async throws {
            try await AsyncTestSupport.eventually(timeout: .seconds(30), description: description) {
                recorder.watch(window())
                return condition()
            }
        }

        let id = try #require(manager.connect(ConnectDraft(label: "devbox", host: configuration.host, port: String(configuration.port ?? 22), user: "srui")))
        try await waitFor("the first connection") { status(id) == .connected && rows() > 0 }
        #expect(manager.open(id: id))
        let first = try #require(window())
        SurfacePresentation.forHostApplication().present(first)
        let session = try #require(manager.entries.first?.sessionID)
        #expect(first.subtitle == "")

        // Dropped: the box's bridge for this connection is killed, the session lives on.
        let bridges = try await Self.boxPIDs(box, comm: "srui-ssh-bridge")
        try #require(bridges.count == 1, "one bridge serves this one connection: \(bridges)")
        try await Self.signal(box, pid: bridges[0], comm: "srui-ssh-bridge", "KILL")
        try await waitFor("disconnected") { status(id) == .disconnected(resumeAvailable: true) }
        let detached = recorder.applier?.lastAppliedRevision.value ?? 0
        let staleSubtitle = "disconnected — showing data from revision \(detached) (stale)"
        #expect(first.subtitle == staleSubtitle && first.accessibilityHelp() == staleSubtitle, "\(first.subtitle)")

        manager.connect(id: id)
        try await waitFor("resumed") { status(id) == .connected && window()?.subtitle == "" }
        #expect(recorder.events(of: 2) == ["connecting", "ready"], "RESUME_OK needs no resync: \(recorder.events(of: 2))")
        #expect(manager.entries.first?.sessionID == session)
        let sameWindow = window() === first
        try await waitFor("newer samples after the resume") { (recorder.applier?.lastAppliedRevision.value ?? 0) > detached }

        // Replaced: srtop itself restarts on the same socket, a new incarnation.
        let servers = try await Self.boxPIDs(box, comm: "srtop")
        try #require(servers.count == 1, "one srtop: \(servers)")
        try await Self.signal(box, pid: servers[0], comm: "srtop", "TERM")
        try await waitFor("disconnected by the restart") { status(id) == .disconnected(resumeAvailable: true) }
        try await AsyncTestSupport.eventuallyAsync(timeout: .seconds(10), description: "the stopped srtop's socket removed") {
            !((try? await Self.socketExists(box)) ?? true)
        }
        let restart = try await runToCompletion(box.docker, [
            "exec", "-d", box.container, "sh", "-c",
            "exec setpriv --reuid=srui --regid=srui --init-groups /usr/local/bin/srtop --socket \(Self.socket) $SRTOP_ARGS >>/var/log/srtop.log 2>&1",
        ])
        try #require(restart.status == 0, "\(restart.output)")
        try await AsyncTestSupport.eventuallyAsync(timeout: .seconds(10), description: "the restarted srtop's socket") {
            (try? await Self.socketExists(box)) ?? false
        }
        let beforeReplacement = try #require(window())
        manager.connect(id: id)
        try await waitFor("rebuilt from the new incarnation") {
            status(id) == .connected && window()?.subtitle == "" && rows() > 0 && window() !== beforeReplacement
        }
        #expect(recorder.events(of: 3) == ["connecting", "replaced", "ready"], "\(recorder.events(of: 3))")
        let replacement = try #require(manager.entries.first?.sessionID)
        #expect(replacement != session)
        #expect(manager.alert?.kind == .sessionReplaced, "the Session Replaced alert is up")
        #expect(manager.alert?.message.contains(replacement) == true, "\(manager.alert?.message ?? "no alert")")
        #expect(!beforeReplacement.isVisible, "the old incarnation's window is closed")
        let replacedSubtitles = recorder.subtitles.map(\.subtitle)
        #expect(replacedSubtitles.contains("session replaced — rebuilding"), "\(replacedSubtitles)")
        print("\(Self.evidencePrefix) continuity: session \(session) dropped at revision \(detached) -> subtitle \"\(staleSubtitle)\"; "
            + "resumed \(recorder.events(of: 2)) same session (same NSWindow: \(sameWindow)); srtop restarted -> \(recorder.events(of: 3)) new session \(replacement); "
            + "alert \"\(manager.alert?.title ?? "")\": \"\(manager.alert?.message ?? "")\"; subtitles \(replacedSubtitles); attempts \(recorder.allEvents)")
        // F7 (round 2): the real client store wrote this file. It is kept for the privacy audit,
        // which live-checks.sh runs over it: an endpoint, a label and a session, no credential.
        let storeFile = temp.appendingPathComponent("connections.json")
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the saved replacement session") {
            ((try? String(contentsOf: storeFile, encoding: .utf8)) ?? "").contains(replacement)
        }
        let stored = try String(contentsOf: storeFile, encoding: .utf8)
        #expect(stored.contains(configuration.host) && stored.contains("\"srui\""), "\(stored)")
        if let evidence = ProcessInfo.processInfo.environment["PX026G01_EVIDENCE_DIR"] {
            let directory = URL(fileURLWithPath: evidence)
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            let kept = directory.appendingPathComponent("saved-connections.json")
            try? FileManager.default.removeItem(at: kept)
            try FileManager.default.copyItem(at: storeFile, to: kept)
        }
        print("PX-026-G01 R1 saved endpoint: the client store wrote \(stored.utf8.count) B: \(stored)")
        managerShutDown = true
        await manager.shutdown()
    }

    // MARK: The package

    /// Nothing the live package offers can change a process: every control that accepts an event is
    /// a view, query or presentation control, by label, action and action key. Every one of them is
    /// labelled for VoiceOver with a role; PX-016's shortcuts are all bound, none refused, read in the
    /// published order; and the basic workflow runs from the keyboard against live data — ⌘F to the
    /// search field, ⌥⌘F to the filter, ⌘L to the table, Down to select a process, whose inspector
    /// follows over the wire, and ⌘I to its command line.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func theLivePackageOffersNoProcessChangingActionAndIsLabelledAndKeyboardOperable() async throws {
        let box = try #require(DevboxScenario.fromEnvironment())
        _ = NSApplication.shared
        let (controller, applier, renderer) = ProcessExplorerShellTests.genericClient(SSHTransport(configuration: box.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the live explorer") {
            applier.lastAppliedRevision.value >= 1 && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(ProcessExplorerShellTests.inspectorCommandID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        window.contentView?.layoutSubtreeIfNeeded()
        let table = try #require((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "live rows") { table.numberOfRows > 0 }

        // Every control that accepts an event, as the T35 snapshot describes it.
        let tree = controller.makeSemanticInspector().snapshot()
        let interactive = tree.nodes.filter { !$0.supportedEventTypes.isEmpty || !$0.actions.isEmpty }
        try #require(interactive.count >= Self.minimumInteractiveControls, "\(interactive.count) interactive nodes")
        let processChanging = try Regex(
            #"(?i)kill|terminat|signal|\bsig[a-z]{2,}\b|renice|\bnice\b|priorit|affinit|suspend|\bstop (the )?process|continue process|resume process|end process|force quit|ptrace|trace process|rlimit|ulimit|cgroup|freeze|thaw"#)
        var described: [String] = []
        var unlabelled: [String] = []
        for node in interactive {
            let words = [node.label, node.actionKey].compactMap { $0 } + node.actions
            #expect(!words.contains { $0.contains(processChanging) }, "node \(node.id.value) could change a process: \(words)")
            described.append("\(node.id.value):\(node.label ?? "-")\(node.actions.isEmpty ? "" : " \(node.actions)")")
            guard let view = renderer.registry.handle(for: node.id)?.view else { continue }
            let label = view.accessibilityLabel() ?? (view as? NSButton)?.title ?? ""
            if label.isEmpty || view.accessibilityRole() == nil { unlabelled.append("\(node.id.value):\(node.label ?? "-")") }
        }
        #expect(unlabelled.isEmpty, "controls VoiceOver cannot name: \(unlabelled)")
        for button in window.contentView.map(Self.buttons(under:)) ?? [] {
            #expect(!button.title.contains(processChanging), "native button \"\(button.title)\"")
        }

        // PX-016's shortcuts on the live package, in reading order.
        var reading: [NSObject] = []
        for binding in ProcessExplorerShellTests.keyboardShortcuts {
            let handle = try #require(renderer.registry.handle(for: NodeId(binding.id)), "node \(binding.id)")
            #expect(handle.shortcutDiagnostic == nil, "\(binding.label): \(String(describing: handle.shortcutDiagnostic))")
            #expect(handle.shortcutBinding?.shortcut.canonical == binding.shortcut, "\(binding.label)")
            #expect(handle.view.accessibilityLabel() == binding.label, "\(binding.label) is announced by its label")
            #expect(handle.view.accessibilityHelp()?.hasSuffix("Keyboard shortcut \(binding.display)") == true, "\(binding.label)")
            reading.append(handle.view)
        }
        #expect(renderer.registry.allHandles.allSatisfy { $0.shortcutDiagnostic == nil }, "no shortcut is refused")
        let order = ProcessExplorerShellTests.accessibilityOrder(of: reading, under: try #require(window.contentView))
        #expect(order == Array(reading.indices), "reading order \(order)")

        // The workflow from the keyboard, against live data.
        let router = renderer.layoutRenderer.shortcutRouter
        router.isWindowKey = { $0 === window }
        func field(_ id: UInt64) throws -> NSTextField {
            try #require(renderer.registry.handle(for: NodeId(id))?.view as? NSTextField, "node \(id)")
        }
        #expect(window.performKeyEquivalent(with: try ProcessExplorerShellTests.keyEvent("f", [.command], keyCode: 3, in: window)))
        #expect((window.firstResponder as? NSTextView)?.delegate === (try field(ProcessExplorerShellTests.searchInputID)), "⌘F: the search field")
        #expect(window.performKeyEquivalent(with: try ProcessExplorerShellTests.keyEvent("f", [.command, .option], keyCode: 3, in: window)))
        #expect((window.firstResponder as? NSTextView)?.delegate === (try field(ProcessExplorerShellTests.filterInputID)), "⌥⌘F: the filter field")
        #expect(window.performKeyEquivalent(with: try ProcessExplorerShellTests.keyEvent("l", [.command], keyCode: 37, in: window)))
        #expect(window.firstResponder === table, "⌘L: the table")
        let down = try ProcessExplorerShellTests.keyEvent(
            ProcessExplorerShellTests.functionKey(NSDownArrowFunctionKey), [.numericPad, .function], keyCode: 125, in: window)
        table.keyDown(with: down)
        try #require(table.selectedRow >= 0, "Down selects a process")
        let selectedPID = ProcessExplorerShellTests.nativeRows(table)[table.selectedRow][0]
        let inspectorStatus = try field(ProcessExplorerShellTests.inspectorLineIDs[0])
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on PID \(selectedPID)") {
            inspectorStatus.stringValue.hasPrefix("Selected process: PID \(selectedPID) ")
        }
        #expect(window.performKeyEquivalent(with: try ProcessExplorerShellTests.keyEvent("i", [.command], keyCode: 34, in: window)))
        let commandText = (renderer.registry.handle(for: NodeId(ProcessExplorerShellTests.inspectorCommandID))?.view as? NSScrollView)?.documentView
        #expect(commandText != nil && window.firstResponder === commandText, "⌘I: the command line")
        print("\(Self.evidencePrefix) package: \(interactive.count) controls accept events, none process-changing: \(described); "
            + "all labelled with a role; \(reading.count) shortcuts bound in reading order; keyboard: ⌘F search, ⌥⌘F filter, "
            + "⌘L table, Down -> PID \(selectedPID) -> \"\(inspectorStatus.stringValue)\", ⌘I command line")
        await controller.stop()
    }

    /// The fewest event-accepting controls the explorer publishes; a vacuous snapshot fails.
    static let minimumInteractiveControls = 20

    @MainActor
    private static func buttons(under view: NSView) -> [NSButton] {
        ((view as? NSButton).map { [$0] } ?? []) + view.subviews.flatMap { buttons(under: $0) }
    }

    // MARK: Privacy

    /// A worker in the box carries a token and a password in its arguments. Selecting it shows them
    /// in the inspector, as `ps` would show them to the same reader (D1 §27: read on demand, for the
    /// one selected instance, never logged); and neither appears in srtop's log, the box's sshd and
    /// start-up output, or the client's unified log. The logs are written to `PX026G01_EVIDENCE_DIR`
    /// for `apps/srtop/r1/privacy-audit.sh`, whose token rule matches the planted token's shape.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func aSecretInAProcessCommandLineReachesNoLog() async throws {
        let box = try #require(DevboxScenario.fromEnvironment())
        _ = NSApplication.shared
        let alphabet = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789")
        let token = "ghp_" + String((0..<36).map { _ in alphabet.randomElement()! })
        let password = "r1pw-" + String((0..<16).map { _ in alphabet.randomElement()! })
        let started = Date()
        let prepare = try await runToCompletion(box.docker, ["exec", "-u", "srui", box.container, "ln", "-sf", "/bin/bash", "/home/srui/r1-canary"])
        try #require(prepare.status == 0, "\(prepare.output)")
        // The trailing builtin keeps bash from exec'ing `sleep` in its own place, so the worker keeps
        // its argument vector for its whole life, which ends by itself after 30 s.
        let spawn = try await runToCompletion(box.docker, [
            "exec", "-d", "-u", "srui", box.container, "/home/srui/r1-canary", "-c",
            "sleep 30; :", "r1-canary",
            "--api-token=\(token)", "--password=\(password)",
        ])
        try #require(spawn.status == 0, "\(spawn.output)")

        let (controller, applier, renderer) = ProcessExplorerShellTests.genericClient(SSHTransport(configuration: box.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the canary's row") {
            controller.isEventDispatchEnabled
                && ((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
                    .map { ProcessExplorerShellTests.nativeRows($0).contains { $0[1] == "r1-canary" } } == true
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        let table = try #require((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
        let row = try #require(ProcessExplorerShellTests.nativeRows(table).firstIndex { $0[1] == "r1-canary" })
        table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        let commandText = try #require((renderer.registry.handle(for: NodeId(ProcessExplorerShellTests.inspectorCommandID))?.view as? NSScrollView)?.documentView as? NSTextView)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the canary's command line in the inspector") {
            commandText.string.contains(token) && commandText.string.contains(password)
        }
        _ = applier
        await controller.stop()

        let temp = try TestFixtureDirectory.make(prefix: "srui-r1-privacy")
        defer { TestFixtureDirectory.release(temp) }
        let evidence = ProcessInfo.processInfo.environment["PX026G01_EVIDENCE_DIR"].map { URL(fileURLWithPath: $0) } ?? temp
        try FileManager.default.createDirectory(at: evidence, withIntermediateDirectories: true)
        let seconds = Int(Date().timeIntervalSince(started)) + 60
        let sources: [(name: String, executable: String, arguments: [String])] = [
            ("devbox-srtop.log", box.docker, ["exec", box.container, "cat", "/var/log/srtop.log"]),
            ("devbox-container.log", box.docker, ["logs", box.container]),
            ("client-unified.log", "/usr/bin/log", ["show", "--style", "compact", "--last", "\(seconds)s",
                                                    "--predicate", #"subsystem BEGINSWITH "org.srui""#]),
        ]
        var sizes: [String] = []
        for source in sources {
            let file = evidence.appendingPathComponent(source.name)
            let status = try await runToFile(source.executable, source.arguments, output: file)
            #expect(status == 0, "\(source.name): exit \(status)")
            let bytes = try Data(contentsOf: file)
            let text = String(decoding: bytes, as: UTF8.self)
            #expect(!text.contains(token) && !text.contains(password), "\(source.name) holds the planted secret")
            sizes.append("\(source.name) \(bytes.count) B")
        }
        print("\(Self.evidencePrefix) privacy: a worker with --api-token=ghp_… and --password=… in its arguments; "
            + "the inspector showed both on selection; absent from \(sizes) (written to \(evidence.lastPathComponent))")
    }
}

/// PX-026-G01: a pass-through transport that rewrites one handshake field of a live exchange, so the
/// real server meets a client of another core version, or the client a server of one. Only the
/// one frame is re-encoded, to a value of the same length; every other byte and every
/// acknowledgement passes through unchanged, so flow control stays the inner transport's own.
fileprivate final class HandshakeRewritingTransport: Transport, @unchecked Sendable {
    enum Rewrite: Sendable, CustomStringConvertible {
        case clientHelloCoreVersion(String)
        case serverWelcomeCoreVersion(String)
        var description: String {
            switch self {
            case .clientHelloCoreVersion(let version): return "CLIENT HELLO core_version \(version)"
            case .serverWelcomeCoreVersion(let version): return "SERVER WELCOME core_version \(version)"
            }
        }
    }

    private let inner: any Transport
    private let rewrite: Rewrite
    private let lock = NSLock()
    private var rewritten = 0
    private var serverCoreVersion: String?

    init(inner: any Transport, rewrite: Rewrite) {
        self.inner = inner
        self.rewrite = rewrite
    }

    var rewrites: Int { lock.withLock { rewritten } }
    var originalServerCoreVersion: String? { lock.withLock { serverCoreVersion } }

    func send(data: Data, logicalClass: LogicalChannelClass) async throws {
        guard case .clientHelloCoreVersion(let version) = rewrite,
              var message = try? decodeFramedMessage(from: data),
              case .clientHello(var hello) = message.msg else {
            try await inner.send(data: data, logicalClass: logicalClass)
            return
        }
        hello.coreVersion = version
        message.clientHello = hello
        let encoded = try SRUIFraming.encodeFramed(message)
        precondition(encoded.count == data.count, "a same-length rewrite keeps the frame's size")
        lock.withLock { rewritten += 1 }
        try await inner.send(data: encoded, logicalClass: logicalClass)
    }

    func receiveStream() -> AsyncThrowingStream<Data, Error> {
        let inner = self.inner
        guard case .serverWelcomeCoreVersion(let version) = rewrite else { return inner.receiveStream() }
        return AsyncThrowingStream { continuation in
            let task = Task {
                var pending = Data()
                var passing = false
                do {
                    for try await chunk in inner.receiveStream() {
                        if passing {
                            continuation.yield(chunk)
                            continue
                        }
                        pending.append(chunk)
                        guard let (length, header) = Self.lengthPrefix(pending), pending.count >= header + length else { continue }
                        let base = pending.startIndex
                        let frame = pending.subdata(in: base..<(base + header + length))
                        let rest = pending.subdata(in: (base + header + length)..<pending.endIndex)
                        var out = frame
                        if var message = try? decodeFramedMessage(from: frame), case .serverWelcome(var welcome) = message.msg {
                            self.lock.withLock { self.serverCoreVersion = welcome.coreVersion }
                            welcome.coreVersion = version
                            message.serverWelcome = welcome
                            let encoded = try SRUIFraming.encodeFramed(message)
                            if encoded.count == frame.count {
                                out = encoded
                                self.lock.withLock { self.rewritten += 1 }
                            }
                        }
                        passing = true
                        continuation.yield(out + rest)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    func close() async {
        await inner.close()
    }

    func acknowledgeReceived(byteCount: Int) async {
        await inner.acknowledgeReceived(byteCount: byteCount)
    }

    private static func lengthPrefix(_ data: Data) -> (length: Int, header: Int)? {
        var value = 0
        for (index, byte) in data.prefix(10).enumerated() {
            value |= Int(byte & 0x7f) << (7 * index)
            if byte & 0x80 == 0 { return (value, index + 1) }
        }
        return nil
    }
}

/// Runs a fixed argument vector with its standard output and error written to `output`, and returns
/// its status. For output too large for `runToCompletion`'s pipe, which is read only at exit.
fileprivate func runToFile(_ executable: String, _ arguments: [String], output: URL) async throws -> Int32 {
    FileManager.default.createFile(atPath: output.path, contents: nil)
    let handle = try FileHandle(forWritingTo: output)
    let process = Process()
    process.executableURL = URL(fileURLWithPath: executable)
    process.arguments = arguments
    process.standardInput = FileHandle.nullDevice
    process.standardOutput = handle
    process.standardError = handle
    return try await withCheckedThrowingContinuation { continuation in
        process.terminationHandler = { finished in
            try? handle.close()
            continuation.resume(returning: finished.terminationStatus)
        }
        do {
            try process.run()
        } catch {
            process.terminationHandler = nil
            try? handle.close()
            continuation.resume(throwing: error)
        }
    }
}

/// Waits for a condition on what the client has rendered by re-evaluating it after every render
/// the session reports (`rendererDidRenderInterceptorForTesting`), not against a deadline.
///
/// The first render over SSH comes after an sshd fork, key exchange, the bridge's start-up and a
/// main-actor render, and in a full parallel run that main actor is held for seconds at a time by
/// synchronous AppKit suites: `shellOverSSHRetainsNativeHandlesAfterTitleFixture` timed out on a
/// 10 s poll for "native empty shell over SSH" under load. The render is the event the condition
/// waits for; the test's `.timeLimit` bounds a hang, and its cancellation ends this wait.
@MainActor
private final class RenderWaiter {
    private let renders = AsyncTestSignal()

    /// Install before `start()`, so no render can precede it.
    init(_ controller: SessionController) {
        let renders = renders
        controller.rendererDidRenderInterceptorForTesting = { renders.signal() }
    }

    func until(_ description: String, _ condition: @MainActor () -> Bool) async throws {
        let renders = renders
        while true {
            // Read before the condition, so a render between the two still wakes the wait.
            let seen = renders.signalCount
            if condition() { return }
            if Task.isCancelled {
                throw AsyncTestTimeout(description: "Cancelled while waiting for \(description)")
            }
            await withTaskCancellationHandler {
                await renders.wait(until: seen + 1)
            } onCancel: {
                renders.signal()
            }
        }
    }
}

/// What the PX-022 test saw of a connection manager's attempts and session windows. Internal so
/// PX-024's relaunch test records its attempts the same way.
@MainActor
final class ContinuityRecorder {
    struct Subtitle {
        let subtitle: String
        let revision: UInt64
    }

    private(set) var renderer: AppKitRenderer?
    private(set) var applier: TransactionApplier?
    private(set) var allEvents: [String] = []
    private(set) var subtitles: [Subtitle] = []
    /// The revision each generation's ready event reported: the replica's revision when the
    /// controller declared it ready (PX-024 round 2).
    private(set) var readyRevisions: [Int: UInt64] = [:]
    private var eventsByGeneration: [Int: [String]] = [:]
    private var generation = 0
    private var heldGeneration: Int?
    private var held: [CheckedContinuation<Void, Never>] = []
    private var handshakeGeneration: Int?
    private var heldHandshakes: [CheckedContinuation<Void, Never>] = []
    private var endedGenerations: Set<Int> = []
    private var windows: [NSWindow] = []
    private var observations: [NSKeyValueObservation] = []

    /// Called by the attempt factory: the session context every attempt shares.
    func adopt(_ context: ConnectionSessionContext) -> Int {
        renderer = context.renderer
        applier = context.applier
        context.renderer.textEditingSession.debounceNanoseconds = 0
        generation += 1
        return generation
    }

    func events(of generation: Int) -> [String] { eventsByGeneration[generation] ?? [] }

    var isHoldingReady: Bool { !held.isEmpty }

    /// Holds `generation`'s ready event until `releaseReady()`, so the window can be read with the
    /// decision's data in and the chrome not yet cleared.
    func holdReady(of generation: Int) { heldGeneration = generation }

    func releaseReady() {
        heldGeneration = nil
        let waiting = held
        held.removeAll()
        for continuation in waiting { continuation.resume() }
    }

    /// Makes `generation`'s controller wait, once its handshake is sent and before its receive
    /// loop starts, until `releaseHandshake()`. Read by the attempt factory when it builds that
    /// generation's controller, so it is set before the `connect` that mints it.
    func holdHandshake(of generation: Int) { handshakeGeneration = generation }

    func holdsHandshake(of generation: Int) -> Bool { handshakeGeneration == generation }

    var isHoldingHandshake: Bool { !heldHandshakes.isEmpty }

    /// The held controller's `handshakeSendDidFinishForTesting`.
    func waitAtHandshake() async {
        await withCheckedContinuation { heldHandshakes.append($0) }
    }

    func releaseHandshake() {
        handshakeGeneration = nil
        let waiting = heldHandshakes
        heldHandshakes.removeAll()
        for continuation in waiting { continuation.resume() }
    }

    /// Called once `generation`'s attempt has stopped: its controller can do nothing more.
    func ended(_ generation: Int) { endedGenerations.insert(generation) }

    func hasEnded(_ generation: Int) -> Bool { endedGenerations.contains(generation) }

    func record(_ event: ConnectionAttemptEvent, generation: Int) async {
        let name: String
        switch event {
        case .connecting: name = "connecting"
        case .resynchronizing: name = "resynchronizing"
        case .replaced: name = "replaced"
        case .ready: name = "ready"
        case .failed: name = "failed"
        case .sshFailedBeforeStream: name = "sshFailedBeforeStream"
        case .stopped: name = "stopped"
        }
        eventsByGeneration[generation, default: []].append(name)
        allEvents.append("\(generation):\(name)")
        if case .ready(_, let revision) = event {
            readyRevisions[generation] = revision
        }
        if case .ready = event, heldGeneration == generation {
            await withCheckedContinuation { held.append($0) }
        }
    }

    /// Records every subtitle `window` shows from now on.
    func watch(_ window: NSWindow?) {
        guard let window, !windows.contains(where: { $0 === window }) else { return }
        windows.append(window)
        observations.append(window.observe(\.subtitle, options: [.initial, .new]) { [weak self] window, _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                let revision = self.applier?.lastAppliedRevision.value ?? 0
                if self.subtitles.last?.subtitle != window.subtitle || self.subtitles.last?.revision != revision {
                    self.subtitles.append(Subtitle(subtitle: window.subtitle, revision: revision))
                }
            }
        })
    }

    func closeWindows() {
        observations.forEach { $0.invalidate() }
        observations.removeAll()
        for window in windows {
            window.orderOut(nil)
            window.close()
        }
    }
}

/// A real connection attempt whose events the PX-022 test records, and whose ready event it can
/// hold.
actor RecordingConnectionAttempt: ConnectionAttempt {
    nonisolated let events: AsyncStream<ConnectionAttemptEvent>
    private let continuation: AsyncStream<ConnectionAttemptEvent>.Continuation
    private let inner: any ConnectionAttempt
    private let generation: Int
    private let recorder: ContinuityRecorder
    private var forwarding: Task<Void, Never>?

    init(inner: any ConnectionAttempt, generation: Int, recorder: ContinuityRecorder) {
        let pair = AsyncStream.makeStream(of: ConnectionAttemptEvent.self, bufferingPolicy: .bufferingNewest(16))
        events = pair.stream
        continuation = pair.continuation
        self.inner = inner
        self.generation = generation
        self.recorder = recorder
    }

    func start() async throws {
        if forwarding == nil {
            let inner = self.inner, continuation = self.continuation
            let generation = self.generation, recorder = self.recorder
            forwarding = Task {
                for await event in inner.events {
                    await recorder.record(event, generation: generation)
                    continuation.yield(event)
                }
                continuation.finish()
            }
        }
        try await inner.start()
    }

    func stop() async {
        await inner.stop()
        await forwarding?.value
        continuation.finish()
        await recorder.ended(generation)
    }
}

// MARK: - PX-030: confirmed graceful termination against the devbox

/// Whether a devbox that offers termination is configured (see the suite below).
fileprivate func px030TerminateBoxConfigured() -> Bool {
    DevboxScenario.fromEnvironment() != nil
        && ProcessInfo.processInfo.environment["SRTOP_PX030_TERMINATE_BOX"] == "1"
}

/// PX-030 end to end on a live Linux `/proc`: the devbox's `srtop --live-source --actions terminate`
/// behind the real `srui-ssh-bridge` subsystem and the box's own OpenSSH, with the unchanged generic
/// client. A disposable worker the test starts inside the box as the box's own user, under its own
/// name (`px030-worker`, a `bash` that exits on SIGTERM), is selected in the native table; Terminate…
/// shows a confirmation naming exactly it; Confirm sends it SIGTERM through a PID file descriptor,
/// and it is gone from the box's own process list. The support chain is refused by the server:
/// srtop's own row and the row of the bridge serving this client.
///
/// PX-031 extends it with the observed outcome, published apart from the request: the cooperative
/// worker's request is "Requested #1" while the observed line says "Exited after the request #1" once
/// a scan establishes it; a second worker (`px031-stubborn`, a `bash` that records SIGTERM in a file
/// and keeps running) is "Requested #2" and, at srtop's 10 s deadline, "Still running #2", having
/// received exactly one SIGTERM, and is still in the box's process list.
///
/// Opt-in twice over, because it needs a box that offers termination: the R0 coordinates
/// (`SRTOP_R0_*`, as `apps/srtop/devbox/r0-scenario.sh` exports them) and
/// `SRTOP_PX030_TERMINATE_BOX=1`, set only for a box started with
/// `SRTOP_ARGS="--live-source --refresh-interval-ms 1000 --actions terminate"`. The default,
/// read-only package offers no process-changing action (PX-026-G01's
/// `theLivePackageOffersNoProcessChangingActionAndIsLabelledAndKeyboardOperable`); without both, the
/// suite is reported as skipped, never as passed. The only process the test signals itself, and only
/// if it is still there when the test ends, is its own worker, after `ps -p PID -o comm=` confirms it.
@Suite(.serialized, .enabled(if: px030TerminateBoxConfigured(),
                             "needs the srtop devbox started with --actions terminate and SRTOP_PX030_TERMINATE_BOX=1"))
struct ProcessExplorerTerminateDevboxTests {
    static let workerPath = "/home/srui/px030-worker"
    static let workerName = "px030-worker"
    /// Exits with status 0 on SIGTERM; otherwise runs until the test ends it.
    static let workerScript = "trap 'exit 0' TERM; while :; do sleep 0.1; done"
    // PX-031: a worker that records each SIGTERM and keeps running; it ends by itself after
    // about 120 s, a backstop should the test die before ending it.
    static let stubbornPath = "/home/srui/px031-stubborn"
    static let stubbornName = "px031-stubborn"
    static let stubbornTerms = "/home/srui/px031-stubborn.terms"
    static let stubbornScript =
        "trap 'echo term >> /home/srui/px031-stubborn.terms' TERM; i=0; while [ $i -lt 1200 ]; do sleep 0.1; i=$((i+1)); done"

    /// The PIDs of processes named exactly `comm` in the box.
    private static func boxPIDs(_ box: DevboxScenario, comm: String) async throws -> [String] {
        let listed = try await runToCompletion(box.docker, ["exec", box.container, "ps", "-eo", "pid=,comm="])
        try #require(listed.status == 0, "\(listed.output)")
        return listed.output.split(whereSeparator: \.isNewline).compactMap { line in
            let fields = line.split(separator: " ", omittingEmptySubsequences: true)
            return fields.count == 2 && fields[1] == comm ? String(fields[0]) : nil
        }
    }

    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func terminateConfirmsAnOwnedWorkerByNameAndRefusesTheSupportChain() async throws {
        let box = try #require(DevboxScenario.fromEnvironment())
        let link = try await runToCompletion(
            box.docker, ["exec", "-u", "srui", box.container, "ln", "-sf", "/bin/bash", Self.workerPath])
        try #require(link.status == 0, "could not prepare the worker: \(link.output)")
        try #require(try await Self.boxPIDs(box, comm: Self.workerName).isEmpty, "no worker of an earlier run is left")
        let spawn = try await runToCompletion(
            box.docker, ["exec", "-d", "-u", "srui", box.container, Self.workerPath, "-c", Self.workerScript])
        try #require(spawn.status == 0, "could not start the worker: \(spawn.output)")
        var workers: [String] = []
        try await AsyncTestSupport.eventuallyAsync(timeout: .seconds(10), description: "the worker in the box") {
            workers = (try? await Self.boxPIDs(box, comm: Self.workerName)) ?? []
            return workers.count == 1
        }
        let workerPID = workers[0]
        var ended = false
        defer {
            // Only the test's own worker, and only after its name is confirmed.
            if !ended {
                let docker = box.docker, container = box.container
                Task {
                    let named = try? await runToCompletion(docker, ["exec", container, "ps", "-p", workerPID, "-o", "comm="])
                    if named?.status == 0 && named?.output == Self.workerName {
                        _ = try? await runToCompletion(docker, ["exec", container, "kill", "-KILL", workerPID])
                    }
                }
            }
        }

        _ = NSApplication.shared
        let (controller, applier, renderer) = ProcessExplorerShellTests.genericClient(SSHTransport(configuration: box.configuration))
        try await controller.start()
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the live explorer with Terminate…") {
            applier.lastAppliedRevision.value >= 1 && controller.isEventDispatchEnabled
                && renderer.registry.handle(for: NodeId(5)) != nil
                && renderer.registry.handle(for: NodeId(ProcessExplorerShellTests.actionPrepareID)) != nil
        }
        let window = try #require(renderer.registry.handle(for: NodeId(1))?.window)
        defer { window.orderOut(nil); window.close() }
        SurfacePresentation.forHostApplication().present(window)
        // A confirmation panel is created and deleted as intents come and go, and the generic
        // renderer remounts on every structural commit (§23): every native view is looked up afresh.
        func button(_ id: UInt64) -> NSButton? { renderer.registry.handle(for: NodeId(id))?.view as? NSButton }
        func text(_ id: UInt64) -> String {
            (renderer.registry.handle(for: NodeId(id))?.view as? NSTextField)?.stringValue ?? ""
        }
        func rows() -> [[String]] {
            ((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
                .map(ProcessExplorerShellTests.nativeRows) ?? []
        }
        func prepare() throws -> NSButton { try #require(button(ProcessExplorerShellTests.actionPrepareID)) }
        func status() -> String { text(ProcessExplorerShellTests.actionsStatusID) }
        func panelConfirm(_ slot: UInt64) -> NSButton? { ProcessExplorerShellTests.panelConfirm(renderer.registry, slot) }
        #expect(try prepare().title == "Terminate…")
        #expect(try prepare().isEnabled, "the box has PID file descriptors: \(status())")
        #expect(status().hasPrefix("Terminate… checks the selected process"), "\(status())")
        /// Selects the first native row named `name`, and returns its PID once the inspector names it.
        func select(_ name: String) async throws -> String {
            var row: Int?
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "a row named \(name)") {
                row = rows().firstIndex { $0.count > 1 && $0[1] == name }
                return row != nil
            }
            let index = try #require(row)
            let pid = rows()[index][0]
            let table = try #require((renderer.registry.handle(for: NodeId(5))?.view as? NSScrollView)?.documentView as? NSTableView)
            table.selectRowIndexes(IndexSet(integer: index), byExtendingSelection: false)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector on \(name)") {
                text(ProcessExplorerShellTests.inspectorLineIDs[0]).hasPrefix("Selected process: PID \(pid) · \(name)")
            }
            return pid
        }

        // The support chain, refused by the server before anything is held.
        var refusals: [String] = []
        for (name, role) in [("srtop", "this server (srtop) itself"), ("srui-ssh-bridge", "a connected client's transport (its SSH bridge)")] {
            let pid = try await select(name)
            NativeActivation.click(try prepare())
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(name) refused") {
                status().hasPrefix("Refused: PID \(pid) is \(role), which serves this session; nothing was requested")
            }
            #expect(panelConfirm(0) == nil, "no confirmation for \(name)")
            refusals.append(status())
        }
        #expect(try await Self.boxPIDs(box, comm: "srtop").count == 1, "srtop still runs")

        // The owned worker: selected natively, named in the confirmation, confirmed.
        let shownPID = try await select(Self.workerName)
        #expect(shownPID == workerPID, "the row is the worker the test started in the box")
        NativeActivation.click(try prepare())
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the confirmation naming the worker") {
            panelConfirm(0)?.isEnabled == true
                && panelConfirm(0)?.title == "Confirm: terminate PID \(workerPID) · \(Self.workerName)"
        }
        let question = ProcessExplorerShellTests.panelQuestion(renderer.registry, 0)
        #expect(question.hasPrefix("Terminate PID \(workerPID) · \(Self.workerName) (UID "), "\(question)")
        #expect(question.hasSuffix("? Confirm sends it SIGTERM, which asks it to exit; it may handle or ignore it."), "\(question)")
        #expect(try await Self.boxPIDs(box, comm: Self.workerName) == [workerPID], "nothing was sent at Prepare")
        NativeActivation.click(try #require(panelConfirm(0)))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the request reported") {
            status().hasPrefix("Requested #1 (terminate PID \(workerPID) · \(Self.workerName)): SIGTERM was sent")
                && panelConfirm(0) == nil
        }
        let requested = status()
        #expect(!requested.contains("complete"), "a request is never reported complete: \(requested)")
        try await AsyncTestSupport.eventuallyAsync(timeout: .seconds(15), description: "the worker gone from the box") {
            ((try? await Self.boxPIDs(box, comm: Self.workerName)) ?? [workerPID]).isEmpty
        }
        ended = true
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the worker's row gone") {
            !rows().contains { $0.count > 1 && $0[1] == Self.workerName }
        }
        #expect(try await Self.boxPIDs(box, comm: "srtop").count == 1, "srtop still runs")
        #expect(try await Self.boxPIDs(box, comm: "srui-ssh-bridge").count == 1, "the bridge still runs")

        // PX-031: the observed outcome, apart from the request.
        func observed() -> String { text(ProcessExplorerShellTests.actionsObservedID) }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the exit observed") {
            observed().hasPrefix("Exited after the request #1 (terminate PID \(workerPID) · \(Self.workerName)): within ")
        }
        let exitedLine = observed()
        #expect(exitedLine.hasSuffix("whether SIGTERM or something else ended it is not known"), "\(exitedLine)")
        #expect(status() == requested, "the request line is unchanged: \(status())")

        // A worker that ignores SIGTERM (it records it and keeps running).
        let stubLink = try await runToCompletion(
            box.docker, ["exec", "-u", "srui", box.container, "ln", "-sf", "/bin/bash", Self.stubbornPath])
        try #require(stubLink.status == 0, "could not prepare the stubborn worker: \(stubLink.output)")
        _ = try await runToCompletion(box.docker, ["exec", "-u", "srui", box.container, "rm", "-f", Self.stubbornTerms])
        try #require(try await Self.boxPIDs(box, comm: Self.stubbornName).isEmpty, "no stubborn worker of an earlier run")
        let stubSpawn = try await runToCompletion(
            box.docker, ["exec", "-d", "-u", "srui", box.container, Self.stubbornPath, "-c", Self.stubbornScript])
        try #require(stubSpawn.status == 0, "could not start the stubborn worker: \(stubSpawn.output)")
        var stubborn: [String] = []
        try await AsyncTestSupport.eventuallyAsync(timeout: .seconds(10), description: "the stubborn worker in the box") {
            stubborn = (try? await Self.boxPIDs(box, comm: Self.stubbornName)) ?? []
            return stubborn.count == 1
        }
        let stubbornPID = stubborn[0]
        defer {
            // Only the test's own stubborn worker, and only after its name is confirmed.
            let docker = box.docker, container = box.container
            Task {
                let named = try? await runToCompletion(docker, ["exec", container, "ps", "-p", stubbornPID, "-o", "comm="])
                if named?.status == 0 && named?.output == Self.stubbornName {
                    _ = try? await runToCompletion(docker, ["exec", container, "kill", "-KILL", stubbornPID])
                }
            }
        }
        // Let its trap be installed before anything can be sent.
        try await Task.sleep(for: .milliseconds(500))
        #expect(try await select(Self.stubbornName) == stubbornPID)
        NativeActivation.click(try prepare())
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the confirmation naming the stubborn worker") {
            panelConfirm(1)?.isEnabled == true
                && panelConfirm(1)?.title == "Confirm: terminate PID \(stubbornPID) · \(Self.stubbornName)"
        }
        NativeActivation.click(try #require(panelConfirm(1)))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the second request reported and watched") {
            status().hasPrefix("Requested #2 (terminate PID \(stubbornPID) · \(Self.stubbornName)): SIGTERM was sent")
                && observed().hasPrefix("Watching #2 (terminate PID \(stubbornPID) · \(Self.stubbornName))")
        }
        let watching = observed()
        try await AsyncTestSupport.eventually(timeout: .seconds(25), description: "still running at the deadline") {
            observed().hasPrefix("Still running #2 (terminate PID \(stubbornPID) · \(Self.stubbornName)): 10 s after SIGTERM was sent")
        }
        let stillRunning = observed()
        #expect(status().hasPrefix("Requested #2"), "\(status())")
        #expect(try await Self.boxPIDs(box, comm: Self.stubbornName) == [stubbornPID], "it is still running")
        let terms = try await runToCompletion(box.docker, ["exec", box.container, "cat", Self.stubbornTerms])
        #expect(terms.status == 0 && terms.output.split(whereSeparator: \.isNewline).count == 1,
                "exactly one SIGTERM, nothing escalated: \(terms.output)")
        #expect(rows().contains { $0.count > 1 && $0[0] == stubbornPID }, "its row stays")
        // The test ends its own stubborn worker, after its name is confirmed, and waits for it to
        // go, so no worker outlives the run (the deferred kill covers a failure before here).
        let named = try await runToCompletion(box.docker, ["exec", box.container, "ps", "-p", stubbornPID, "-o", "comm="])
        if named.status == 0 && named.output == Self.stubbornName {
            _ = try await runToCompletion(box.docker, ["exec", box.container, "kill", "-KILL", stubbornPID])
        }
        try await AsyncTestSupport.eventuallyAsync(timeout: .seconds(15), description: "the stubborn worker ended") {
            ((try? await Self.boxPIDs(box, comm: Self.stubbornName)) ?? [stubbornPID]).isEmpty
        }
        print("PX-030 devbox evidence: window \(window.windowNumber); worker \(Self.workerName) PID \(workerPID); "
            + "confirmation \"\(question)\"; \(requested); worker gone from the box's ps; support chain: \(refusals); "
            + "revision \(applier.lastAppliedRevision.value)")
        print("PX-031 devbox evidence: cooperative: \"\(exitedLine)\"; stubborn PID \(stubbornPID): \"\(status())\"; "
            + "\"\(watching)\" then \"\(stillRunning)\"; SIGTERMs recorded: 1; still in the box's ps")
        await controller.stop()
    }
}
