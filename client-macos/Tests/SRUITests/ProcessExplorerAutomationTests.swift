//
// ProcessExplorerAutomationTests.swift
// SRUITests
//
// PX-026: the Process Explorer driven through the in-process T35 semantic inspection and
// automation API (D1 §22.9, §7.7, §18.2; D2 T24, T35). Every test runs the real srtop server
// over a real localhost SSH subsystem into the unchanged generic client, and
//
//  - locates controls by semantic identity, role, label or text, never by an NSView, a screen
//    coordinate or a process-specific client path;
//  - invokes only harmless view actions (Pause view/Resume view, Refresh now, a row selection);
//    srtop has no process-changing action and none is added;
//  - proves at the wire that an automated action is the same `Event` frame, on the same logical
//    channel, in the same contiguous `event_seq` space and with the same `ServerEventAck`
//    settlement as a native click on the same control, and that a disabled or unsupported control
//    refuses automation exactly as it refuses a native click: the same refusal and no frame;
//  - writes a developer-only semantic inspection report (IDs, roles, labels, values, state and
//    advertised events/actions) that names no AppKit type, and checks with lsof that inspecting
//    and automating opens no listener in this process. T35 stays in-process: no XPC, TCP or
//    unix-socket automation endpoint exists (§22.9 "SHOULD be disabled ... by default").
//

import Accessibility
import AppKit
import Darwin
import Foundation
import Metrics
import Protocol
import RendererAppKit
import SemanticModel
@testable import Session
import Testing
import TransportSSH

extension ProcessExplorerShellTests {
    // Node identities the server publishes. Tests locate every control semantically and only then
    // check that the located node is the one expected.
    fileprivate static let automationPauseID = NodeId(62)
    fileprivate static let automationRefreshID = NodeId(63)
    fileprivate static let automationPauseLabel = "Pause view"
    fileprivate static let automationResumeLabel = "Resume view"
    fileprivate static let automationRefreshLabel = "Refresh now"
    /// The inspector's history line (PX-090).
    fileprivate static let automationHistoryID = NodeId(149)

    /// PX-026 acceptance 1, 2 and 5: Pause view and Resume view located through T35 by role and
    /// label while the native button is hidden and untitled, so neither a view lookup nor a
    /// coordinate could find it. Native, automated, automated, native: four `ACTIVATE` frames
    /// with one shape, on the same logical channel, with contiguous `event_seq`, each settled by a
    /// PROCESSED `ServerEventAck` of one shape, and the outbox left empty. Inspecting and
    /// automating opens no listener in this process.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func automationLocatesControlsSemanticallyAndTakesTheNativeClicksWireAndSettlementPath() async throws {
        try await Self.withAutomationExplorer(arguments: ["--fake-sequence", "--refresh-interval-ms", "300"]) { client in
            try await client.waitUntilReady(Self.automationPauseID, Self.automationRefreshID)
            let endpointsBefore = try await AutomationEndpoints.listing()
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector

            // Locate the control semantically; only the native comparison touches its view.
            let pause = try client.locate(role: .button, label: Self.automationPauseLabel)
            #expect(pause.id == Self.automationPauseID)
            #expect(pause.supportedEventTypes == [.EVENT_ACTIVATE])
            #expect(pause.node.state.enabled)
            let pauseButton = try #require(client.renderer.registry.view(for: pause.id) as? NSButton)

            var origins: [String] = []
            var nativeRevisions: [Int: ClosedRange<UInt64>] = [:]
            var automatedEvents: [Int: (handle: SemanticNodeHandle, event: Event)] = [:]
            var retention: [String] = []

            // Every action runs with the client's inbound stream held: once its frame is on the
            // wire and srtop's PROCESSED ack has reached the tap, but before the client applies
            // it, the outbox must still retain exactly that event (its seq allocated, nothing
            // acknowledged past the one before), so a reconnect could replay it (§18.2). The same
            // check applies to native and automated actions; releasing the stream settles it.
            @MainActor func whileSettlementIsHeld(_ origin: String, _ act: @MainActor () async throws -> Void) async throws {
                let seq = await client.outbox.eventSeq + 1
                client.tap.holdInbound()
                try await act()
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(origin) event \(seq) sent and acknowledged on the wire, ack held") {
                    client.tap.events.contains { $0.wire.eventSeq == seq } && client.tap.acknowledgement(settling: seq) != nil
                }
                let pending = await client.outbox.pendingCount
                let acked = await client.outbox.lastAckedEventSeq
                let allocated = await client.outbox.eventSeq
                #expect(pending == 1, "\(origin) event \(seq) is retained until its ack is applied")
                #expect(acked == seq - 1, "\(origin) event \(seq) is not settled before its ack is applied")
                #expect(allocated == seq)
                retention.append("\(origin) seq \(seq): pending=\(pending) lastAcked=\(acked) while held")
                client.tap.releaseInbound()
                try await AsyncTestSupport.eventuallyAsync(timeout: .seconds(15), description: "\(origin) event \(seq) settled once its ack is applied") {
                    let pending = await client.outbox.pendingCount
                    let acked = await client.outbox.lastAckedEventSeq
                    return pending == 0 && acked == seq
                }
            }
            @MainActor func clickNatively(expecting label: String) async throws {
                try await whileSettlementIsHeld("native") {
                    let low = client.applier.currentSnapshot.revision.value
                    NativeActivation.click(pauseButton)
                    let high = client.applier.currentSnapshot.revision.value
                    nativeRevisions[origins.count] = low...high
                }
                origins.append("native")
                try await client.waitForLabel(Self.automationPauseID, label)
            }
            @MainActor func activateSemantically(_ current: String, expecting label: String) async throws {
                let restore = client.concealNativeView(of: Self.automationPauseID)
                let handle = try client.locate(role: .button, label: current)
                #expect(handle.id == Self.automationPauseID, "\(current) is the same node")
                try await whileSettlementIsHeld("automation") {
                    let event = try await handle.activate()
                    automatedEvents[origins.count] = (handle, event)
                }
                restore()
                origins.append("automation")
                try await client.waitForLabel(Self.automationPauseID, label)
            }

            try await clickNatively(expecting: Self.automationResumeLabel)
            try await activateSemantically(Self.automationResumeLabel, expecting: Self.automationPauseLabel)
            try await activateSemantically(Self.automationPauseLabel, expecting: Self.automationResumeLabel)
            try await clickNatively(expecting: Self.automationPauseLabel)
            // The inspector reads the committed store, which advances before the controller renders
            // that commit natively (commits are not render frames, §12.2), so on a loaded runner the
            // button can still show the previous label here. Wait for the render; a renderer that
            // never applies the label still fails after the timeout.
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native button shows the server's label") {
                pauseButton.title == Self.automationPauseLabel
            }

            let settled = try await client.waitForSettlement(of: 4)
            let events = settled.map(\.event)
            let acks = settled.map(\.ack)
            #expect(origins == ["native", "automation", "automation", "native"])

            // One frame shape: every field but the per-event identity and observed revision.
            let eventShapes = events.map { AutomationWireTap.shape(of: $0.wire) }
            #expect(eventShapes.allSatisfy { $0 == eventShapes[0] }, "one Event shape: \(eventShapes)")
            #expect(events.allSatisfy { $0.wire.nodeID == Self.automationPauseID.value })
            #expect(events.allSatisfy { $0.wire.eventType == AutomationWireTap.wireType(.EVENT_ACTIVATE) })
            #expect(events.allSatisfy { $0.wire.arguments.isEmpty && $0.wire.editSeq == 0 })
            #expect(events.allSatisfy { $0.logicalClass == events[0].logicalClass })
            #expect(events.allSatisfy { !$0.wire.clientInstanceID.isEmpty && !$0.wire.eventID.isEmpty })
            #expect(Set(events.map(\.wire.eventID)).count == 4, "every event has its own event_id")
            let firstSeq = events[0].wire.eventSeq
            #expect(events.map(\.wire.eventSeq) == Array(firstSeq..<(firstSeq + 4)),
                    "native and automated events share one contiguous event_seq space")
            for (index, event) in events.enumerated() {
                if let range = nativeRevisions[index] {
                    #expect(range.contains(event.wire.observedRevision), "native observed_revision \(event.wire.observedRevision) in \(range)")
                }
                if let automated = automatedEvents[index] {
                    #expect(event.wire.observedRevision == automated.handle.observedRevision.value)
                    #expect(event.wire.eventSeq == automated.event.eventSeq)
                    #expect(event.wire.eventID == automated.event.eventId.bytes)
                }
            }

            // One settlement shape: PROCESSED, echoed identity, the session that produced it.
            let ackShapes = acks.map { AutomationWireTap.shape(of: $0) }
            #expect(ackShapes.allSatisfy { $0 == ackShapes[0] }, "one ServerEventAck shape: \(ackShapes)")
            for (event, ack) in zip(events, acks) {
                #expect(ack.status == .processed, "event \(event.wire.eventSeq) settled \(ack.status)")
                #expect(ack.eventID == event.wire.eventID)
                #expect(ack.clientInstanceID == event.wire.clientInstanceID)
                #expect(ack.revisionAfterEffect >= event.wire.observedRevision)
                #expect(ack.sessionID == client.controller.sessionId)
            }
            #expect(await client.outbox.pendingCount == 0)
            #expect(await client.outbox.lastAckedEventSeq == firstSeq + 3)

            // The developer-only report: semantic identity, values and advertised actions only.
            let tree = inspector.snapshot()
            let report = SemanticInspectionReport.render(tree)
            #expect(report.contains("#62 Button label=\"Pause view\" events=[ACTIVATE]"))
            #expect(report.contains("#5 Table label=\"Processes\" "))
            #expect(report.contains("events=[SELECTION_CHANGED]"))
            try client.expectNoNativeType(in: report, tree: tree)
            try SemanticInspectionReport.write(report, name: "px026-full-tree")

            // Inspecting and automating opened no listener in this process. A control listener of
            // each kind, opened and closed here, shows the listing would have seen one.
            let endpointsAfter = try await AutomationEndpoints.listing()
            try await AutomationEndpoints.expectListingDetectsAControlListener()
            // The diff is asserted only where nothing else shares this process: a full run's other
            // suites open their own listeners concurrently (ConnectionFakeSSHServerTests,
            // TransportTests). scripts/run-px026-isolated-endpoint-check.sh runs these tests alone
            // with SRUI_PX026_ISOLATED_ENDPOINT_CHECK=1 and checks that the run was isolated;
            // scripts/check-client-no-listener-api.sh is the static guarantee either way.
            let newListeners = endpointsAfter.listeners.subtracting(endpointsBefore.listeners)
            if ProcessInfo.processInfo.environment["SRUI_PX026_ISOLATED_ENDPOINT_CHECK"] == "1" {
                #expect(newListeners.isEmpty, "new listeners: \(newListeners.sorted())")
                print("PX-026 isolated endpoint check: strict process-wide listener diff asserted; new listeners=\(newListeners.sorted())")
            } else {
                print("PX-026 endpoint check: process-wide listener diff NOT asserted in a shared test process "
                    + "(run scripts/run-px026-isolated-endpoint-check.sh for the strict check); new listeners seen=\(newListeners.sorted())")
            }
            print("PX-026 wire evidence: origins=\(origins) seqs=\(events.map(\.wire.eventSeq)) observed=\(events.map(\.wire.observedRevision)) class=\(events.map { "\($0.logicalClass)" }) acks=\(acks.map { "\($0.settledEventSeq):\($0.status)@\($0.revisionAfterEffect)" }) session=\(client.controller.sessionId ?? "-")")
            print("PX-026 retention evidence: \(retention)")
            print("PX-026 endpoint evidence: listeners before=\(endpointsBefore.listeners.sorted()) after=\(endpointsAfter.listeners.sorted()); sockets before=\(endpointsBefore.socketCount) after=\(endpointsAfter.socketCount)")
            try SemanticInspectionReport.write(
                "# lsof -nP -a -p \(getpid()) -i / -U before inspection\n\(endpointsBefore.raw)\n# after\n\(endpointsAfter.raw)",
                name: "px026-lsof"
            )
        }
    }

    /// PX-026 acceptance 3: a disabled control refuses automation exactly as it refuses a native
    /// click, and so does a control that advertises no such event. Refresh now is disabled while
    /// the view is paused: AppKit sends no action, the same interaction delivered to the client is
    /// refused by the same check that refuses automation (`nodeDisabled`), and neither puts a
    /// frame on the wire or consumes an `event_seq`. A Text line activated natively and
    /// semantically reports the same `unsupportedAction`. The next allowed action takes the very
    /// next `event_seq`.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func aDisabledOrUnsupportedControlRefusesAutomationExactlyAsItRefusesANativeClick() async throws {
        try await Self.withAutomationExplorer(arguments: ["--fake-sequence", "--refresh-interval-ms", "300"]) { client in
            try await client.waitUntilReady(Self.automationPauseID, Self.automationRefreshID)
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let nativeErrors = AutomationErrorRecorder()
            client.controller.nativeSemanticActionErrorReportedForTesting = { nativeErrors.record($0) }

            let pauseButton = try #require(client.renderer.registry.view(for: Self.automationPauseID) as? NSButton)
            let refreshButton = try #require(client.renderer.registry.view(for: Self.automationRefreshID) as? NSButton)
            NativeActivation.click(pauseButton)
            try await client.waitForLabel(Self.automationPauseID, Self.automationResumeLabel)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Refresh now disabled while paused") {
                inspector.snapshot().node(Self.automationRefreshID)?.state.enabled == false && !refreshButton.isEnabled
            }
            let paused = try await client.waitForSettlement(of: 1)
            let seqBefore = await client.outbox.eventSeq
            #expect(seqBefore == paused[0].event.wire.eventSeq)

            // Automation: located semantically, disabled in the snapshot, refused by the client.
            let refresh = try client.locate(role: .button, label: Self.automationRefreshLabel)
            #expect(refresh.id == Self.automationRefreshID)
            #expect(!refresh.node.state.enabled)
            await #expect(throws: SemanticAutomationError.nodeDisabled(Self.automationRefreshID)) {
                try await refresh.activate()
            }
            // A native click: AppKit sends no action for a disabled control.
            NativeActivation.click(refreshButton)
            // The same interaction delivered to the client (a click on a stale native control)
            // reaches the same check, which refuses it silently: a disabled control is a race,
            // not a contract failure, so nothing is reported either way.
            client.renderer.onInteraction?(.activate(nodeID: Self.automationRefreshID))

            // A Text line advertises no ACTIVATE: the same unsupportedAction both ways.
            let tree = inspector.snapshot()
            let line = try #require(tree.nodes.first { $0.role == .text && $0.text?.hasPrefix("Selected process:") == true },
                                    "the inspector's first line, located by its text")
            #expect(line.supportedEventTypes.isEmpty)
            let lineHandle = try #require(inspector.handle(for: line.id, in: tree))
            var automatedError: SemanticAutomationError?
            do {
                try await lineHandle.activate()
            } catch let error as SemanticAutomationError {
                automatedError = error
            }
            #expect(automatedError == .unsupportedAction(nodeID: line.id, eventType: .EVENT_ACTIVATE))
            client.renderer.onInteraction?(.activate(nodeID: line.id))
            try await AsyncTestSupport.eventually(timeout: .seconds(5), description: "the native refusal reported") {
                !nativeErrors.errors().isEmpty
            }
            #expect(nativeErrors.errors() == [automatedError].compactMap { $0 },
                    "the native refusal is the automated one, and the disabled click reported nothing")

            // Nothing reached the wire, no event_seq was consumed, the server stayed paused.
            try await Task.sleep(for: .milliseconds(600))
            #expect(client.tap.events.count == 1, "refusals sent no frame: \(client.tap.events.map(\.wire.nodeID))")
            #expect(await client.outbox.eventSeq == seqBefore)
            #expect(await client.outbox.pendingCount == 0)
            #expect(inspector.snapshot().node(Self.automationPauseID)?.label == Self.automationResumeLabel)

            // The next allowed action takes the very next event_seq; Refresh now comes back.
            let resume = try client.locate(role: .button, label: Self.automationResumeLabel)
            let resumed = try await resume.activate()
            #expect(resumed.eventSeq == seqBefore + 1)
            try await client.waitForLabel(Self.automationPauseID, Self.automationPauseLabel)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Refresh now enabled again") {
                inspector.snapshot().node(Self.automationRefreshID)?.state.enabled == true && refreshButton.isEnabled
            }
            let enabledRefresh = try client.locate(role: .button, label: Self.automationRefreshLabel)
            let refreshed = try await enabledRefresh.activate()
            #expect(refreshed.eventSeq == seqBefore + 2)
            let settled = try await client.waitForSettlement(of: 3)
            #expect(settled.map(\.event.wire.nodeID) == [Self.automationPauseID.value, Self.automationPauseID.value, Self.automationRefreshID.value])
            #expect(settled.allSatisfy { $0.ack.status == .processed })
            print("PX-026 refusal evidence: disabled=\(SemanticAutomationError.nodeDisabled(Self.automationRefreshID)) unsupported=\(automatedError.map { "\($0)" } ?? "-") nativeReported=\(nativeErrors.errors()) frames=\(settled.map { "\($0.event.wire.eventSeq):#\($0.event.wire.nodeID):\($0.ack.status)" })")
        }
    }

    /// PX-026 acceptance 4 and 5: select a process row semantically and read the inspector's
    /// semantic content. The row's ItemId comes from the semantic model the table node binds; the
    /// selection is a `SELECTION_CHANGED` of the same shape as a native row selection; the
    /// inspector, found by its text and hierarchy, describes the selected process; the subtree
    /// report names no AppKit type and no object reachable from the snapshot is an NSObject.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func automationSelectsAProcessRowAndReadsTheInspectorSemantically() async throws {
        try await Self.withAutomationExplorer(arguments: ["--fake-source"]) { client in
            try await client.waitUntilReady(NodeId(5))
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector

            // The shell holds three standard tables (PX-055, PX-056): the process table, node 5,
            // labelled "Processes", the disk activity table, node 143, labelled "Block devices",
            // and the network activity table, node 148, labelled "Network interfaces". The
            // process table is located by its identity, never by its place in tree order.
            let tables = inspector.findAll(role: .table)
            #expect(tables.count == 3, "three tables: \(tables.map(\.id))")
            #expect(tables.contains { $0.id == NodeId(143) && $0.label == "Block devices" }, "the disk table: \(tables.map(\.id))")
            #expect(tables.contains { $0.id == NodeId(148) && $0.label == "Network interfaces" }, "the network table: \(tables.map(\.id))")
            let processTables = tables.filter { $0.label == "Processes" }
            try #require(processTables.count == 1, "one process table: \(tables.map(\.id))")
            let table = processTables[0]
            try #require(table.id == NodeId(5), "the process table is node 5: \(table.id)")
            #expect(table.supportedEventTypes.contains(.EVENT_SELECTION_CHANGED))
            // The rows the table binds, from the semantic replica (never from the native table).
            let rows = try client.semanticRows(of: table.id)
            let workerA = try #require(rows.first { $0.cells.first == "4101" }, "PID 4101: \(rows)")
            let workerB = try #require(rows.first { $0.cells.first == "4102" }, "PID 4102: \(rows)")

            @MainActor func inspectorLines() -> [String] {
                let tree = inspector.snapshot()
                guard let first = tree.nodes.first(where: { $0.role == .text && $0.text?.hasPrefix("Selected process:") == true }),
                      let parent = first.parentID.flatMap(tree.node) else { return [] }
                return parent.childIDs.compactMap { tree.node($0)?.text }
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "no selection yet") {
                inspectorLines().first == "Selected process: none · select a row to inspect it"
            }

            // A native selection of A, then a semantic selection of B.
            let nativeTable = try #require((client.renderer.registry.view(for: table.id) as? NSScrollView)?.documentView as? NSTableView)
            let rowA = try #require(rows.firstIndex { $0.itemID == workerA.itemID })
            nativeTable.selectRowIndexes(IndexSet(integer: rowA), byExtendingSelection: false)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "A inspected") {
                inspectorLines().first == "Selected process: PID 4101 · worker"
            }
            let fresh = try #require(inspector.findAll(role: .table, label: "Processes").first)
            try #require(fresh.id == NodeId(5), "the process table is node 5: \(fresh.id)")
            let selected = try await fresh.select(workerB.itemID)
            let expectedB = [
                "Selected process: PID 4102 · worker",
                "Name: worker · PID 4102 · Owner: UID 1001 (bob)",
                "State: R (running) · Parent: PID 4101 · Started: 2027-01-15 07:43:20 UTC (server clock)",
                "CPU: 0.0% · Resident: 0 B",
            ]
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "B inspected") {
                Array(inspectorLines().prefix(4)) == expectedB
            }

            let settled = try await client.waitForSettlement(of: 2)
            let native = settled[0].event.wire, automated = settled[1].event.wire
            #expect(AutomationWireTap.shape(of: native) == AutomationWireTap.shape(of: automated), "one SELECTION_CHANGED shape")
            #expect(native.eventType == AutomationWireTap.wireType(.EVENT_SELECTION_CHANGED))
            #expect(native.nodeID == table.id.value && automated.nodeID == table.id.value)
            #expect(native.arguments.map(\.property) == automated.arguments.map(\.property))
            #expect(native.arguments != automated.arguments, "each names its own item")
            #expect(automated.eventSeq == native.eventSeq + 1)
            #expect(automated.eventSeq == selected.eventSeq && automated.observedRevision == fresh.observedRevision.value)
            #expect(settled[0].event.logicalClass == settled[1].event.logicalClass)
            #expect(AutomationWireTap.shape(of: settled[0].ack) == AutomationWireTap.shape(of: settled[1].ack))
            #expect(settled.allSatisfy { $0.ack.status == .processed })

            // The developer-only report of the inspector's subtree after the semantic selection.
            let tree = inspector.snapshot()
            let line = try #require(tree.nodes.first { $0.text == expectedB[0] })
            let parentID = try #require(line.parentID)
            let report = SemanticInspectionReport.render(tree, under: parentID)
            #expect(report.contains("text=\"Selected process: PID 4102 · worker\""))
            try client.expectNoNativeType(in: report, tree: tree)
            try SemanticInspectionReport.write(report, name: "px026-inspector-after-selection")
            print(report)
            print("PX-026 selection evidence: table #\(table.id.value) item A=\(workerA.itemID.value) (native) item B=\(workerB.itemID.value) (automation) seqs=\(settled.map(\.event.wire.eventSeq)) observed=\(settled.map(\.event.wire.observedRevision)) acks=\(settled.map { "\($0.ack.status)" }) inspector=\(inspectorLines())")
        }
    }

    /// PX-090: with `--process-history`, the inspector's history line (node 149, a status text
    /// right after the metrics line) names this instance's recording, then says the selected
    /// process is being recorded. Read from the semantic replica over SSH like every other
    /// inspector line; the line carries no samples and no control.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func automationReadsTheSelectedProcessHistoryLine() async throws {
        try await Self.withAutomationExplorer(arguments: ["--fake-source", "--process-history", "60"]) { client in
            try await client.waitUntilReady(NodeId(5))
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            @MainActor func historyLine() -> String? {
                inspector.snapshot().node(Self.automationHistoryID)?.text
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the recording is named") {
                historyLine()?.hasPrefix("Process history: recording ") == true
                    && historyLine()?.hasSuffix("select a process to see what was recorded for it") == true
            }
            let table = try #require(inspector.findAll(role: .table, label: "Processes").first)
            try #require(table.id == NodeId(5), "the process table is node 5: \(table.id)")
            let rows = try client.semanticRows(of: table.id)
            let workerB = try #require(rows.first { $0.cells.first == "4102" }, "PID 4102: \(rows)")
            _ = try await table.select(workerB.itemID)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "B recorded") {
                historyLine()?.contains("PID 4102 · worker: recorded since ") == true
            }
            let tree = inspector.snapshot()
            let line = try #require(tree.node(Self.automationHistoryID))
            #expect(line.role == .text)
            let parent = try #require(line.parentID.flatMap(tree.node))
            let lines = parent.childIDs
            let metrics = try #require(lines.firstIndex(of: NodeId(59)), "the metrics line: \(lines)")
            #expect(lines.firstIndex(of: Self.automationHistoryID) == metrics + 1, "after the metrics line: \(lines)")
            print("PX-090 history line evidence: \(line.text ?? "")")
        }
    }

    // PX-091: the Live/History view's node identities (apps/srtop/src/history_view.rs).
    fileprivate static let historyLiveID = NodeId(206)
    fileprivate static let historyShowID = NodeId(207)
    fileprivate static let historyStatusID = NodeId(208)
    fileprivate static let historyTimeRowID = NodeId(209)
    fileprivate static let historyEarlierID = NodeId(211)
    fileprivate static let historyTableID = NodeId(214)
    fileprivate static let historyPrepareID = NodeId(84)

    /// PX-091: with `--process-history` the Live/History view is standard controls in the
    /// unchanged generic client over SSH. History, chosen by a native click, shows a read-only
    /// table of what was recorded at the chosen time (values with units, the time each was taken,
    /// the instance and the recording) and takes every process action off: the native Prepare
    /// button is disabled. Earlier sample (by the accessibility API) moves the chosen time; Live
    /// (a native click) empties and collapses the history table and gives Prepare back.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func historyViewInspectsRecordedSamplesReadOnlyAndLiveGivesActionsBack() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--process-history", "60", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await Self.exerciseHistoryView(client, actions: true, evidence: "px091-history-view")
        }
    }

    /// PX-091: a client that does not offer the metrics profile is a base client for it (§11.1):
    /// with `--dashboard` the drill-down and the panels arrive as their standard fallback tables,
    /// never as native graphs, and the Live/History view, which is standard controls and a
    /// standard table, works exactly as for a capable client.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func historyViewWorksForAClientWithoutTheMetricsProfileThroughTables() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--process-history", "60", "--dashboard", "--refresh-interval-ms", "250",
            ],
            clientCapabilities: [Profile.standardWidgetsV1, Profile.terminalV1]
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.historyShowID, Self.dashboardDrillGraphID)
            let registry = client.renderer.registry
            for graph in [Self.dashboardCPUGraphID, Self.dashboardDrillGraphID] {
                #expect(!(registry.view(for: graph) is MetricsGraphView), "#\(graph.value) is not a native graph")
            }
            #expect(registry.handle(for: NodeId(181)) != nil, "the drill-down's fallback table is mounted")
            try await Self.exerciseHistoryView(client, actions: false, evidence: "px091-history-view-base-client")
            let fallback = try client.semanticRows(of: NodeId(181))
            #expect(!fallback.isEmpty, "the drill-down's fallback table holds the recorded samples")
            print("PX-091 base client drill-down fallback rows: \(fallback.count), first \(fallback.first?.cells ?? [])")
        }
    }

    // PX-093: the threshold alerts list's node identities (apps/srtop/src/alerts_view.rs).
    fileprivate static let alertsStatusID = NodeId(221)
    fileprivate static let alertsRulesID = NodeId(222)
    fileprivate static let alertsTableID = NodeId(223)

    /// PX-093: with `--alert-rule` the unchanged generic client over SSH shows the rules and the
    /// alerts as read-only standard tables, located semantically by their labels: one alert per
    /// rule for the fixture's PID 4101 (250% of one CPU, 1,234,567 bytes resident), none for PID
    /// 4102 (known zeros), and the helper's unread figures counted as unknown, never as an alert.
    /// With `--actions dry-run` Prepare stays exactly as usable as without alerts.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func thresholdAlertsAreListedReadOnlyInTheGenericClient() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--actions", "dry-run", "--refresh-interval-ms", "250",
                "--alert-rule", "scope=process,metric=cpu,above=100,for=1s",
                "--alert-rule", "scope=process,metric=memory,above=1MiB",
            ]
        ) { client in
            try await Self.exerciseAlerts(client, evidence: "px093-alerts")
            #expect(
                (client.renderer.registry.view(for: Self.historyPrepareID) as? NSButton) != nil,
                "the action controls exist beside the alerts"
            )
        }
    }

    /// PX-093: a client without the metrics profile gets the same standard tables.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func thresholdAlertsWorkForAClientWithoutTheMetricsProfile() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--refresh-interval-ms", "250",
                "--alert-rule", "scope=process,metric=cpu,above=100,for=1s",
                "--alert-rule", "scope=process,metric=memory,above=1MiB",
            ],
            clientCapabilities: [Profile.standardWidgetsV1, Profile.terminalV1]
        ) { client in
            try await Self.exerciseAlerts(client, evidence: "px093-alerts-base-client")
        }
    }

    @MainActor
    fileprivate static func exerciseAlerts(_ client: AutomationClient, evidence: String) async throws {
        try await client.waitUntilReady(NodeId(5), Self.alertsRulesID, Self.alertsTableID)
        let inspector = client.controller.makeSemanticInspector()
        client.inspector = inspector
        let rulesTable = try client.locate(role: .table, label: "Threshold rules")
        let alertsTable = try client.locate(role: .table, label: "Alerts")
        #expect(rulesTable.id == Self.alertsRulesID && alertsTable.id == Self.alertsTableID)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "two alerts") {
            ((try? client.semanticRows(of: Self.alertsTableID)) ?? []).count == 2
        }
        let alerts = try client.semanticRows(of: Self.alertsTableID)
        for alert in alerts {
            #expect(alert.cells.count == 6, "\(alert.cells)")
            #expect(alert.cells[2] == "PID 4101 · worker", "\(alert.cells)")
            #expect(alert.cells[3].hasPrefix("instance "), "\(alert.cells)")
            #expect(alert.cells[4].hasPrefix("firing since ") && alert.cells[4].hasSuffix(" UTC"), "\(alert.cells)")
        }
        #expect(Set(alerts.map { $0.cells[1] }) == ["R1", "R2"], "\(alerts.map(\.cells))")
        #expect(alerts.contains { $0.cells[5].hasPrefix("250.0% at ") }, "\(alerts.map(\.cells))")
        #expect(alerts.contains { $0.cells[5].hasPrefix("1234567 B at ") }, "\(alerts.map(\.cells))")
        let rules = try client.semanticRows(of: Self.alertsRulesID)
        #expect(rules.count == 2)
        #expect(rules.first?.cells[2] == "2 of 3 processes read; unknown for 1 (warming up 1)", "\(rules.map(\.cells))")
        #expect(rules.last?.cells[2] == "2 of 3 processes read; unknown for 1 (permission denied 1)", "\(rules.map(\.cells))")
        let status = inspector.snapshot().node(Self.alertsStatusID)?.text ?? ""
        #expect(status.contains("; 2 firing, 0 unknown, 0 closed. Observations only: "), "\(status)")
        let registry = client.renderer.registry
        #expect(registry.handle(for: Self.alertsTableID) != nil && registry.handle(for: Self.alertsRulesID) != nil)
        print("PX-093 alerts evidence (\(evidence)): status \(status); rules \(rules.map(\.cells)); alerts \(alerts.map(\.cells))")
    }

    // PX-096: the explanations view's node identities (apps/srtop/src/explain_view.rs).
    fileprivate static let explainStatusID = NodeId(225)
    fileprivate static let explainDefinitionsID = NodeId(226)
    fileprivate static let explainSummariesID = NodeId(227)
    fileprivate static let explainObservationsID = NodeId(228)
    fileprivate static let explainGuideID = NodeId(229)

    /// PX-096: the guided demo followed through local semantic inspection (§22.9, T35) in the
    /// unchanged generic client over SSH. Every table is located by role and label; the guide's
    /// steps and the explanations are server-owned structured text. Selecting the fixture's PID
    /// 4101 (250% of one CPU every scan) records it; after five scans its summary is observed,
    /// with its window, formula and unknown conditions, and its number links exactly five rows of
    /// Recorded observations. Pause view (activated semantically, as the guide's step 5 says)
    /// turns it uncertain with the paused gap. The guide's optional action step goes through the
    /// ordinary Prepare, which only prepares: the dry-run intent waits for its own Confirm; the
    /// test cancels it, and no node of the explanations view accepts any event.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func guidedDemoIsFollowedThroughLocalSemanticInspection() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--process-history", "60", "--guided-demo", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await client.waitUntilReady(
                NodeId(5), Self.explainSummariesID, Self.explainObservationsID, Self.explainGuideID
            )
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let guide = try client.locate(role: .table, label: "Guided demo steps")
            let definitions = try client.locate(role: .table, label: "Metric definitions")
            let summaries = try client.locate(role: .table, label: "Observation summaries")
            let observations = try client.locate(role: .table, label: "Recorded observations")
            #expect(guide.id == Self.explainGuideID && definitions.id == Self.explainDefinitionsID)
            #expect(summaries.id == Self.explainSummariesID && observations.id == Self.explainObservationsID)
            for table in [guide, definitions, summaries, observations] {
                #expect(!table.supportedEventTypes.contains(.EVENT_ACTIVATE), "#\(table.id.value) is read-only")
            }
            let steps = try client.semanticRows(of: guide.id)
            #expect(steps.count == 7, "\(steps.map(\.cells))")
            #expect(steps.allSatisfy { $0.cells.count == 3 })
            #expect(steps[5].cells[2].contains("this guide prepares, confirms and sends nothing itself"))
            let metrics = try client.semanticRows(of: definitions.id).map { $0.cells[0] }
            #expect(metrics == ["CPU", "Resident", "Host CPU", "Host memory used", "Gap"], "\(metrics)")
            #expect(try client.semanticRows(of: summaries.id).isEmpty, "nothing is recorded before a selection")

            // Step 2: select the worker in Processes, semantically.
            let processes = try client.locate(role: .table, label: "Processes")
            let rows = try client.semanticRows(of: processes.id)
            let worker = try #require(rows.first { $0.cells.first == "4101" }, "PID 4101: \(rows)")
            _ = try await processes.select(worker.itemID)

            // Step 3: five scans later, the summary is observed and linked to its observations.
            @MainActor func cpuSummary() -> [String]? {
                ((try? client.semanticRows(of: Self.explainSummariesID)) ?? [])
                    .map(\.cells)
                    .first { $0.count == 8 && $0[1] == "PID 4101 · worker" && $0[3].contains("sustained high sampled CPU") }
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "observed") {
                cpuSummary()?[3].hasPrefix("observed: ") == true
            }
            let observed = try #require(cpuSummary())
            #expect(observed[3] == "observed: sustained high sampled CPU; 250.0% of one CPU to 250.0% of one CPU in 5 samples", "\(observed)")
            #expect(observed[2].hasPrefix("instance "))
            #expect(observed[4].contains("the newest 5 of the 5 items needed, recording "), "\(observed)")
            #expect(observed[5].hasPrefix("each of the newest 5 recorded CPU items is a sample of at least 80.0% of one CPU"))
            #expect(observed[6].contains("no cause is implied"), "\(observed)")
            #expect(observed[7] == "5 items in Recorded observations as \(observed[0])")
            let linked = try client.semanticRows(of: observations.id).map(\.cells).filter { $0.first == observed[0] }
            #expect(linked.count == 5, "\(linked)")
            #expect(linked.map { $0[1] } == (1...5).map { "\($0) of 5" }, "\(linked)")
            #expect(linked.allSatisfy { $0[3] == "CPU" && $0[4] == "250.0% of one CPU" && $0[2].hasSuffix(" UTC") }, "\(linked)")
            #expect(!(try client.semanticRows(of: summaries.id)).contains { $0.cells[1] == "PID 4102 · worker" }, "unrecorded: no summary")

            // Step 5: Pause view, activated semantically: uncertain with the paused gap.
            let pause = try client.locate(role: .button, label: Self.automationPauseLabel)
            _ = try await pause.activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "uncertain while paused") {
                cpuSummary()?[3].hasPrefix("uncertain: ") == true
            }
            let paused = try #require(cpuSummary())
            #expect(paused[6].hasPrefix("1 of the 5 items is a gap (paused): a gap is neither high nor low, rising nor zero"), "\(paused)")
            let gap = try client.semanticRows(of: observations.id).map(\.cells).filter { $0.first == paused[0] }.last
            #expect(gap?[4] == "gap: paused until the next item", "\(String(describing: gap))")
            let status = inspector.snapshot().node(Self.explainStatusID)?.text ?? ""
            #expect(status.contains("never a cause") && status.contains("Nothing here acts on a process."), "\(status)")
            try await client.waitForLabel(Self.automationPauseID, Self.automationResumeLabel)
            _ = try await client.locate(role: .button, label: Self.automationResumeLabel).activate()
            try await client.waitForLabel(Self.automationPauseID, Self.automationPauseLabel)

            // Step 6: the ordinary action controls. Prepare prepares a dry-run intent that waits
            // for its own Confirm; nothing is confirmed here, and Cancel discards it.
            @MainActor func actionStatus() -> String {
                inspector.snapshot().node(NodeId(ProcessExplorerShellTests.actionsStatusID))?.text ?? ""
            }
            // Until the resume's first scan is applied the rows are the frozen ones, and Prepare
            // stays disabled (PX-028).
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Prepare enabled after the resume's scan") {
                inspector.snapshot().node(NodeId(ProcessExplorerShellTests.actionPrepareID))?.state.enabled == true
            }
            let prepare = try client.locate(role: .button, label: "Prepare dry run: terminate selected")
            #expect(prepare.id == NodeId(ProcessExplorerShellTests.actionPrepareID))
            _ = try await prepare.activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "prepared, awaiting Confirm") {
                actionStatus().hasPrefix("Prepared #1: terminate PID 4101 · worker (dry run)")
            }
            #expect(ProcessExplorerShellTests.panelConfirm(client.renderer.registry, 0) != nil, "a Confirm of its own")
            _ = try await client.locate(role: .button, label: "Cancel").activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "cancelled") {
                actionStatus() == "Cancelled #1: nothing was requested"
            }
            let report = SemanticInspectionReport.render(inspector.snapshot(), under: NodeId(224))
            try client.expectNoNativeType(in: report, tree: inspector.snapshot())
            try SemanticInspectionReport.write(report, name: "px096-guided-demo")
            print("PX-096 guided demo evidence: observed \(observed); linked \(linked); paused \(paused); actions \(actionStatus())")
        }
    }

    @MainActor
    fileprivate static func exerciseHistoryView(_ client: AutomationClient, actions: Bool, evidence: String) async throws {
        try await client.waitUntilReady(NodeId(5), Self.historyShowID, Self.historyTableID)
        let inspector = client.controller.makeSemanticInspector()
        client.inspector = inspector
        let registry = client.renderer.registry
        @MainActor func status() -> String { inspector.snapshot().node(Self.historyStatusID)?.text ?? "" }
        @MainActor func button(_ id: NodeId) throws -> NSButton {
            try #require(registry.view(for: id) as? NSButton, "#\(id.value) is a native button")
        }
        @MainActor func hidden(_ id: NodeId) -> Bool { registry.view(for: id)?.isHiddenOrHasHiddenAncestor ?? true }

        // Live: located semantically, the Live button disabled, History usable, nothing recorded shown.
        let live = try client.locate(role: .button, label: "Live")
        let history = try client.locate(role: .button, label: "History")
        #expect(live.id == Self.historyLiveID && history.id == Self.historyShowID)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Live") {
            status().hasPrefix("Showing: Live · ")
        }
        #expect(!live.node.state.enabled && history.node.state.enabled)
        #expect(try !button(Self.historyLiveID).isEnabled && button(Self.historyShowID).isEnabled)
        #expect(hidden(Self.historyTimeRowID) && hidden(Self.historyTableID), "collapsed in Live")
        if actions {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Prepare usable in Live") {
                (registry.view(for: Self.historyPrepareID) as? NSButton)?.isEnabled == true
            }
        }

        // Record a process for a few samples.
        let table = try #require(inspector.findAll(role: .table, label: "Processes").first)
        let rows = try client.semanticRows(of: table.id)
        let worker = try #require(rows.first { $0.cells.first == "4102" }, "PID 4102: \(rows)")
        _ = try await table.select(worker.itemID)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID 4102 recorded") {
            inspector.snapshot().node(NodeId(149))?.text?.contains("PID 4102 · worker: recorded since ") == true
        }
        try await Task.sleep(for: .seconds(1.5))

        // History, by a native click.
        NativeActivation.click(try button(Self.historyShowID))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "History shown") {
            status().hasPrefix("Showing: History · recording ") && !hidden(Self.historyTableID)
                && ((try? client.semanticRows(of: Self.historyTableID)) ?? []).isEmpty == false
        }
        let shownAt = status()
        #expect(try button(Self.historyLiveID).isEnabled && !button(Self.historyShowID).isEnabled)
        #expect(!hidden(Self.historyTimeRowID))
        if actions {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Prepare off in History") {
                (registry.view(for: Self.historyPrepareID) as? NSButton)?.isEnabled == false
                    && inspector.snapshot().node(Self.historyPrepareID)?.state.enabled == false
            }
        }
        let recorded = try client.semanticRows(of: Self.historyTableID)
        let row = try #require(recorded.first { $0.cells.first == "PID 4102 · worker" }, "\(recorded)")
        #expect(row.cells.count == 7)
        #expect(row.cells[2].hasSuffix(" UTC"), "taken at: \(row.cells)")
        #expect(row.cells[3].hasSuffix("% of one CPU") || row.cells[3].hasPrefix("gap: "), "\(row.cells)")
        #expect(row.cells[5].hasPrefix("recording "), "\(row.cells)")
        // PX-092-G01: the run state the scans read, with when; the fixture's PID 4102 runs.
        #expect(
            row.cells[6].hasPrefix("running (R): read at ")
                && row.cells[6].hasSuffix(" UTC; every later scan up to this time read the same"),
            "run state: \(row.cells)"
        )
        // With `--dashboard` the history keeps no host summary (PX-090 hand-off (b)).
        if let host = recorded.first(where: { $0.cells.first == "Host summary" }) {
            #expect(host.cells[6] == "not recorded: a host has no run state", "\(host.cells)")
        }
        let historyTable = try #require(inspector.findAll(role: .table, label: "Recorded samples at the chosen time").first)
        #expect(historyTable.id == Self.historyTableID)

        // Earlier sample, through the accessibility API.
        let earlier = try client.locate(role: .button, label: "Earlier sample")
        #expect(earlier.id == Self.historyEarlierID && earlier.node.state.enabled)
        _ = try await earlier.activate()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "an earlier time") {
            status().hasPrefix("Showing: History · ") && status() != shownAt
        }
        let earlierAt = status()

        // Live again, by a native click: the history table empties and collapses.
        NativeActivation.click(try button(Self.historyLiveID))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Live again") {
            status().hasPrefix("Showing: Live · ") && hidden(Self.historyTableID)
                && (try? client.semanticRows(of: Self.historyTableID))?.isEmpty ?? true
        }
        if actions {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Prepare back in Live") {
                (registry.view(for: Self.historyPrepareID) as? NSButton)?.isEnabled == true
            }
        }
        print("PX-091 \(evidence): shown=\(shownAt) | earlier=\(earlierAt) | row=\(row.cells) | live=\(status())")
    }

    // PX-092: the comparison's node identities (apps/srtop/src/history_view.rs).
    fileprivate static let compareRowID = NodeId(215)
    fileprivate static let compareMarkID = NodeId(216)
    fileprivate static let compareClearID = NodeId(217)
    fileprivate static let compareStatusID = NodeId(218)
    fileprivate static let compareTableID = NodeId(219)

    /// PX-092: in History, Compare from this time (a native click) keeps the chosen time, a
    /// sample step (the accessibility API) chooses the other, and a read-only standard table in
    /// the unchanged generic client compares the two: one row per recorded instance with its
    /// change category, the formula of each difference and its coverage. Every process action
    /// stays disabled; Clear comparison and Live collapse and empty the table.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func historyComparisonComparesTwoRecordedTimesAndActsOnNothing() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--process-history", "60", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await Self.exerciseHistoryComparison(client, actions: true, evidence: "px092-comparison")
        }
    }

    /// PX-092: the comparison is standard controls and a standard table, so a client that does
    /// not offer the metrics profile (a base client for it, §11.1) gets exactly the same
    /// comparison while the dashboard's panels arrive as their fallback tables.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func historyComparisonWorksForAClientWithoutTheMetricsProfile() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--process-history", "60", "--dashboard", "--refresh-interval-ms", "250",
            ],
            clientCapabilities: [Profile.standardWidgetsV1, Profile.terminalV1]
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.compareTableID, Self.dashboardDrillGraphID)
            #expect(!(client.renderer.registry.view(for: Self.dashboardDrillGraphID) is MetricsGraphView))
            try await Self.exerciseHistoryComparison(client, actions: false, evidence: "px092-comparison-base-client")
        }
    }

    @MainActor
    fileprivate static func exerciseHistoryComparison(_ client: AutomationClient, actions: Bool, evidence: String) async throws {
        try await client.waitUntilReady(NodeId(5), Self.historyShowID, Self.compareTableID)
        let inspector = client.controller.makeSemanticInspector()
        client.inspector = inspector
        let registry = client.renderer.registry
        @MainActor func compareStatus() -> String { inspector.snapshot().node(Self.compareStatusID)?.text ?? "" }
        @MainActor func rows() -> [[String]] {
            ((try? client.semanticRows(of: Self.compareTableID)) ?? []).map(\.cells)
        }
        @MainActor func button(_ id: NodeId) throws -> NSButton {
            try #require(registry.view(for: id) as? NSButton, "#\(id.value) is a native button")
        }
        @MainActor func hidden(_ id: NodeId) -> Bool { registry.view(for: id)?.isHiddenOrHasHiddenAncestor ?? true }
        @MainActor func prepareOff() -> Bool {
            (registry.view(for: Self.historyPrepareID) as? NSButton)?.isEnabled == false
                && inspector.snapshot().node(Self.historyPrepareID)?.state.enabled == false
        }

        // Live: both comparison buttons located semantically, disabled, their row collapsed.
        let mark = try client.locate(role: .button, label: "Compare from this time")
        let clear = try client.locate(role: .button, label: "Clear comparison")
        #expect(mark.id == Self.compareMarkID && clear.id == Self.compareClearID)
        #expect(!mark.node.state.enabled && !clear.node.state.enabled)
        #expect(try !button(Self.compareMarkID).isEnabled && !button(Self.compareClearID).isEnabled)
        #expect(hidden(Self.compareRowID) && hidden(Self.compareTableID), "collapsed in Live")

        // Record a process for a few samples.
        let table = try #require(inspector.findAll(role: .table, label: "Processes").first)
        let processes = try client.semanticRows(of: table.id)
        let worker = try #require(processes.first { $0.cells.first == "4102" }, "PID 4102: \(processes)")
        _ = try await table.select(worker.itemID)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "PID 4102 recorded") {
            inspector.snapshot().node(NodeId(149))?.text?.contains("PID 4102 · worker: recorded since ") == true
        }
        try await Task.sleep(for: .seconds(1.5))

        // History (native click): the comparison row appears, its table not yet.
        NativeActivation.click(try button(Self.historyShowID))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "History with a comparison row") {
            compareStatus().hasPrefix("Compare: none · ") && !hidden(Self.compareRowID)
                && (try? button(Self.compareMarkID).isEnabled) == true
        }
        #expect(hidden(Self.compareTableID), "no table until a time is kept")
        if actions {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Prepare off") { prepareOff() }
        }

        // Earlier sample (accessibility API), then Compare from this time (native click).
        _ = try await client.locate(role: .button, label: "Earlier sample").activate()
        try await Task.sleep(for: .milliseconds(300))
        NativeActivation.click(try button(Self.compareMarkID))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "a kept time") {
            compareStatus().hasPrefix("Comparing from ") && !hidden(Self.compareTableID)
                && (try? button(Self.compareClearID).isEnabled) == true
        }
        let kept = compareStatus()
        #expect(try !button(Self.compareMarkID).isEnabled, "the kept time cannot be kept again")

        // Newest sample (accessibility API), once a later sample makes it usable: the two times
        // are compared.
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Newest sample usable") {
            inspector.snapshot().node(NodeId(213))?.state.enabled == true
        }
        _ = try await client.locate(role: .button, label: "Newest sample").activate()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "a comparison") {
            compareStatus().hasPrefix("Comparing recording ") && !rows().isEmpty
        }
        let status = compareStatus()
        #expect(status.contains("aligned by process instance (its whole key), never by PID or name"), "\(status)")
        #expect(status.contains("not its cause or a trend"), "\(status)")
        let compareTable = try #require(inspector.findAll(role: .table, label: "Differences between two recorded times").first)
        #expect(compareTable.id == Self.compareTableID)
        let compared = rows()
        let row = try #require(compared.first { $0.count > 1 && $0[1] == "PID 4102 · worker" }, "\(compared)")
        #expect(row.count == 7)
        let categories = [
            "added", "removed", "run state changed", "changed", "coverage changed", "unchanged", "not comparable",
            "not in either sample",
        ]
        #expect(categories.contains(row[0]), "\(row)")
        #expect(row[2].hasPrefix("instance "), "\(row)")
        for cell in row[3...4] {
            #expect(
                (cell.contains(" = ") && cell.contains(" UTC) - ") && cell.contains(" apart"))
                    || cell.hasPrefix("not compared: "),
                "a formula or a stated state: \(row)"
            )
        }
        #expect(!row[5].isEmpty, "\(row)")
        // PX-092-G01: the run state at both times, with when each was read. The fixture's PID 4102
        // runs at every scan, so the row is no run state change: one read in force at both times,
        // two reads of the same state (a `stale` gap between them when a loaded machine delayed
        // three scans), or a gap at one time, which is never compared as a state.
        #expect(
            (row[6].hasPrefix("running (R) at ")
                && (row[6].hasSuffix(" UTC; every later scan up to the later time read the same")
                    || row[6].contains(" UTC, then running (R) at ")))
                || row[6].hasPrefix("not compared: "),
            "run state: \(row)"
        )
        #expect(row[0] != "run state changed", "\(row)")
        if actions { #expect(prepareOff(), "every process action stays off while comparing") }

        // Clear comparison (accessibility API): the table empties and collapses.
        _ = try await client.locate(role: .button, label: "Clear comparison").activate()
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "cleared") {
            compareStatus().hasPrefix("Compare: none · ") && hidden(Self.compareTableID) && rows().isEmpty
        }

        // Kept again, then Live (native click): the comparison row collapses, nothing is kept.
        NativeActivation.click(try button(Self.compareMarkID))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "kept again") {
            compareStatus().hasPrefix("Comparing from ")
        }
        NativeActivation.click(try button(Self.historyLiveID))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Live again") {
            hidden(Self.compareRowID) && hidden(Self.compareTableID) && rows().isEmpty
                && compareStatus() == "Compare: choose History to compare two recorded times"
        }
        #expect(try !button(Self.compareMarkID).isEnabled && !button(Self.compareClearID).isEnabled)
        if actions {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Prepare back in Live") {
                (registry.view(for: Self.historyPrepareID) as? NSButton)?.isEnabled == true
            }
        }
        print("PX-092 \(evidence): kept=\(kept) | status=\(status) | row=\(row) | rows=\(compared.count)")
    }

    // PX-073-G01: the dashboard's node identities (apps/srtop/src/dashboard.rs).
    fileprivate static let dashboardSplitID = NodeId(150)
    fileprivate static let dashboardCPUPanelID = NodeId(156)
    fileprivate static let dashboardCPUGraphID = NodeId(160)
    fileprivate static let dashboardMemoryGraphID = NodeId(166)
    fileprivate static let dashboardDiskToggleID = NodeId(170)
    fileprivate static let dashboardDiskGraphID = NodeId(172)
    fileprivate static let dashboardNetworkToggleID = NodeId(176)
    fileprivate static let dashboardNetworkGraphID = NodeId(178)
    fileprivate static let dashboardDrillGraphID = NodeId(180)

    /// PX-073-G01: the dashboard renders natively in the unchanged generic client (the client
    /// offers the metrics profile, so every graph is a native `MetricsGraphView` inside one
    /// stacked `NSSplitView`), its presentation buttons are ordinary `ACTIVATE` clicks, the
    /// drill-down follows the selected process, and resizing the window or moving the divider
    /// sends no event at all while the server's sample traffic goes on at the sampling cadence.
    /// Also records whether a labelled `Column` (a panel) is exposed as a native accessibility
    /// group (dashboard.md §5).
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardRendersNativelyAndResizingSendsNoEvent() async throws {
        try await Self.withAutomationExplorer(
            arguments: ["--fake-source", "--process-history", "60", "--dashboard", "--refresh-interval-ms", "250"]
        ) { client in
            try await Self.exerciseDashboard(client, evidence: "px073g01-local")
        }
    }

    /// PX-073-G01 on Linux: the same exercise against srtop built for Linux and run with
    /// `--live-source` in a disposable container, reached by the client's unchanged SSH
    /// transport whose `ssh` binary is the wrapper `PX073G01_LINUX_SSH` names (it runs
    /// `srui-ssh-bridge` in the container). Opt-in: without the wrapper it is reported skipped,
    /// never passed.
    @Test(
        .timeLimit(.minutes(3)),
        .enabled(if: ProcessInfo.processInfo.environment["PX073G01_LINUX_SSH"] != nil)
    )
    @MainActor
    func dashboardOnLinuxRendersAllFourPanelsAndTheDrillDown() async throws {
        let wrapper = try #require(ProcessInfo.processInfo.environment["PX073G01_LINUX_SSH"])
        _ = NSApplication.shared
        let configuration = SSHConfiguration(
            host: "px073g01-linux", batchMode: true, sshBinaryPath: wrapper
        )
        let client = AutomationClient(transport: SSHTransport(configuration: configuration))
        var failure: (any Error)?
        do {
            try await client.controller.start()
            try await Self.exerciseDashboard(client, evidence: "px073g01-linux")
        } catch {
            failure = error
        }
        client.tap.releaseInbound()
        await client.controller.stop()
        client.closeWindows()
        if let failure { throw failure }
    }

    /// PX-070-G03: every line and graph PX-073-G02's tasks read is reachable inside its Split pane
    /// (`SplitPaneReach`: inside the pane, wrapped to it, or in a document that scrolls sideways) in
    /// a compact (760 x 560) and a wide (1500 x 1100) window, with the panels compact and expanded
    /// and a process inspected. Before PX-070-G03 a pane's content kept its widest line's width and
    /// the pane cut it off (PX-073-G02's `clippingCheck` measurement).
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardPaneContentFollowsThePaneWidth() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--process-history", "60", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.dashboardSplitID, Self.dashboardCPUGraphID)
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            let split = try #require(registry.view(for: Self.dashboardSplitID) as? SemanticSplitView)
            let table = try #require(inspector.findAll(role: .table, label: "Processes").first)
            let row = try #require(try client.semanticRows(of: table.id).last)
            _ = try await table.select(row.itemID)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the inspector and history line") {
                let tree = inspector.snapshot()
                return (tree.node(NodeId(56))?.text ?? "").hasPrefix("Selected process: PID ")
                    && !(tree.node(Self.automationHistoryID)?.text ?? "").isEmpty
            }
            // The nodes PX-073-G02's `clippingCheck` reads (ProcessExplorerDashboardGateTests).
            let nodes: [(String, UInt64)] = [
                ("inspector process line", 56), ("inspector details", 58), ("inspector metrics", 59),
                ("history line", 149), ("filter status", 27), ("actions status", 87), ("sampling status", 66),
                ("CPU graph", 160), ("memory graph", 166), ("disk graph", 172), ("network graph", 178),
                ("drill-down graph", 180), ("process table", 5),
            ]
            var report: [String] = []
            for layout in ["default", "expanded"] {
                if layout == "expanded" {
                    for (toggle, label) in [(Self.dashboardDiskToggleID, "Compact Disk panel"), (Self.dashboardNetworkToggleID, "Compact Network panel")] {
                        NativeActivation.click(try #require(registry.view(for: toggle) as? NSButton))
                        try await client.waitForLabel(toggle, label)
                    }
                }
                for (name, size) in [("compact", NSSize(width: 760, height: 560)), ("wide", NSSize(width: 1500, height: 1100)), ("full", NSSize(width: 1728, height: 1084))] {
                    Self.resizeDashboardWindow(window, split: split, to: size)
                    try await Task.sleep(for: .milliseconds(300))
                    let (checked, clipped) = SplitPaneReach.check(
                        split: split, nodes: nodes.map { (name: $0.0, view: registry.view(for: NodeId($0.1))) })
                    // PX-070-G04: no mounted node's view reaches past its pane sideways (a row, a
                    // status line, a meter caption), and the panes do not overlap.
                    let past = Self.nodesPastTheirPane(registry: registry, split: split)
                    let panes = split.arrangedSubviews.map { "\(Int($0.frame.width))x\(Int($0.frame.height))" }
                    let line = "\(name) \(layout): window \(Int(window.frame.width))x\(Int(window.frame.height)), panes \(panes); "
                        + "checked \(checked) nodes; clipped: \(clipped.isEmpty ? "none" : clipped.joined(separator: "; ")); "
                        + "nodes past their pane: \(past.outside.isEmpty ? "none" : past.outside.joined(separator: "; ")) of \(past.checked)"
                    report.append(line)
                    print("PX-070-G03 split clipping: \(line)")
                    // The disk and network graphs are shown only when their panels are expanded.
                    #expect(checked == (layout == "default" ? 11 : 13), "\(line)")
                    #expect(clipped.isEmpty, "\(line)")
                    #expect(past.outside.isEmpty && past.checked > 100, "\(line)")
                    let paneFrames = split.arrangedSubviews.map(\.frame)
                    #expect(paneFrames.count == 2 && paneFrames[0].intersection(paneFrames[1]).height < 0.5, "\(line)")
                    if let note = try DashboardEvidence.capture(window, name: "px070g03-\(name)-\(layout)") {
                        print("PX-070-G03 window image (\(name), \(layout)): \(note)")
                    }
                }
            }
            try DashboardEvidence.write(report.joined(separator: "\n") + "\n", name: "px070g03-split-clipping")
        }
    }

    @MainActor
    fileprivate static func exerciseDashboard(_ client: AutomationClient, evidence: String) async throws {
        try await client.waitUntilReady(NodeId(5), Self.dashboardSplitID, Self.dashboardCPUGraphID)
        let inspector = client.controller.makeSemanticInspector()
        client.inspector = inspector
        let window = try #require(client.renderer.registry.allHandles.compactMap(\.window).first)
        // One stacked split; native graphs because the client offers the profile.
        let split = try #require(client.renderer.registry.view(for: Self.dashboardSplitID) as? SemanticSplitView)
        Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: 1100))
        #expect(split.isVertical == false, "stacked: one horizontal divider")
        #expect(split.arrangedSubviews.count == 2)
        for graph in [Self.dashboardCPUGraphID, Self.dashboardMemoryGraphID, Self.dashboardDiskGraphID, Self.dashboardNetworkGraphID] {
            #expect(client.renderer.registry.view(for: graph) is MetricsGraphView, "#\(graph.value) is drawn natively")
        }
        // Accessibility grouping of a labelled panel column (dashboard.md §5).
        let panel = try #require(client.renderer.registry.view(for: Self.dashboardCPUPanelID))
        let grouping = "CPU panel column: isAccessibilityElement=\(panel.isAccessibilityElement()) "
            + "role=\(panel.accessibilityRole()?.rawValue ?? "nil") label=\(panel.accessibilityLabel() ?? "nil")"
        print("PX-073-G01 accessibility grouping: \(grouping)")
        // PX-073-G04: the labelled panel column is a native accessibility group.
        #expect(panel.isAccessibilityElement(), "\(grouping)")
        #expect(panel.accessibilityRole() == .group, "\(grouping)")
        #expect(panel.accessibilityLabel() == "CPU panel", "\(grouping)")

        // Expand the disk and network panels: two ordinary clicks.
        for (toggle, label) in [(Self.dashboardDiskToggleID, "Compact Disk panel"), (Self.dashboardNetworkToggleID, "Compact Network panel")] {
            let button = try #require(client.renderer.registry.view(for: toggle) as? NSButton)
            NativeActivation.click(button)
            try await client.waitForLabel(toggle, label)
        }
        // Select a process: the drill-down follows the inspector's target.
        let table = try #require(inspector.findAll(role: .table, label: "Processes").first)
        let rows = try client.semanticRows(of: table.id)
        let wanted = ProcessInfo.processInfo.environment["PX073G01_SELECT_PID"] ?? "4102"
        let row = try #require(rows.first { $0.cells.first == wanted } ?? rows.last, "a row: \(rows.count)")
        _ = try await table.select(row.itemID)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "drill-down samples") {
            let graph = client.renderer.registry.view(for: Self.dashboardDrillGraphID) as? MetricsGraphView
            return graph?.snapshot?.series.contains { !$0.samples.isEmpty } == true
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "every panel graph holds samples") {
            [Self.dashboardCPUGraphID, Self.dashboardMemoryGraphID, Self.dashboardDiskGraphID, Self.dashboardNetworkGraphID].allSatisfy {
                (client.renderer.registry.view(for: $0) as? MetricsGraphView)?.snapshot?.series.contains { !$0.samples.isEmpty } == true
            }
        }
        // At the split's default proportions, the process table, the inspector's history line and
        // the drill-down are reachable in the process pane: inside its visible rect, or after
        // scrolling the pane to them (verification round 1, B1).
        try Self.expectReachableInProcessPane(client, split: split, window: window, when: "default divider")
        let settledEvents = client.tap.events.count
        try await Task.sleep(for: .seconds(2))
        let before = client.tap.inboundTransactions
        try await Task.sleep(for: .seconds(3))
        let quiet = client.tap.inboundTransactions.dropFirst(before.count)

        // Resize the window and move the divider for three seconds.
        let resizingFrom = client.tap.inboundTransactions.count
        let start = Date()
        var step = 0
        while Date().timeIntervalSince(start) < 3 {
            step += 1
            let width = 900 + CGFloat(step % 5) * 120, height = 700 + CGFloat(step % 4) * 100
            window.setFrame(NSRect(x: 0, y: 0, width: width, height: height), display: true)
            // Relative to the split's actual height: the screen may clamp the window.
            split.layoutSubtreeIfNeeded()
            split.setPosition(split.bounds.height * (0.25 + CGFloat(step % 6) * 0.1), ofDividerAt: 0)
            split.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(50))
        }
        let resizing = client.tap.inboundTransactions.dropFirst(resizingFrom)
        #expect(client.tap.events.count == settledEvents, "resizing and the divider sent no event")
        let rate = { (frames: ArraySlice<(bytes: Int, at: Date)>, seconds: Double) in
            Double(frames.reduce(0) { $0 + $1.bytes }) / seconds
        }
        print("PX-073-G01 resize evidence: \(step) resizes and divider moves in 3 s; events sent while resizing: "
            + "\(client.tap.events.count - settledEvents); server transactions per second quiet=\(Double(quiet.count) / 3) "
            + "(\(Int(rate(quiet, 3))) B/s) resizing=\(Double(resizing.count) / 3) (\(Int(rate(resizing, 3))) B/s)")

        // A dragged divider and a divider dragged to the very bottom, in a tall window (which a
        // small screen clamps; the CI runner's does) and in a short one (650 pt, what the CI
        // runner's screen allowed): positions are relative to the split's actual height, never
        // absolute, so the geometry checked always exists. The process pane never collapses:
        // srtop gives it a minimum height (160 pt) that the split keeps.
        for height in [CGFloat(650), 1250] {
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: height))
            let leaving: CGFloat = 260
            let dragged = max(split.bounds.height * 0.3, split.bounds.height - leaving - split.dividerThickness)
            split.setPosition(split.bounds.height, ofDividerAt: 0)
            split.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(500))
            let bottom = try #require(split.arrangedSubviews.last).frame.height
            #expect(bottom >= 160 - 0.5, "window \(height) pt: a divider dragged to the bottom leaves the process pane \(bottom) pt")
            try Self.expectReachableInProcessPane(client, split: split, window: window, when: "window \(Int(height)) pt, divider at the bottom")
            split.setPosition(dragged, ofDividerAt: 0)
            split.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(500))
            try Self.expectReachableInProcessPane(
                client, split: split, window: window,
                when: "window \(Int(height)) pt, divider at \(Int(dragged)) (about \(Int(leaving)) pt left)")
        }
        try await Task.sleep(for: .seconds(1))
        if let note = try DashboardEvidence.capture(window, name: evidence) {
            print("PX-073-G01 window image (\(evidence)): \(note)")
        }
        // The panel pane scrolled to its top: the sampling controls, meters and panels.
        if let pane = client.renderer.registry.view(for: NodeId(151)) as? NSScrollView,
           let document = pane.documentView {
            let top = max(0, document.frame.height - pane.contentView.bounds.height)
            pane.contentView.scroll(to: NSPoint(x: 0, y: document.isFlipped ? 0 : top))
            pane.reflectScrolledClipView(pane.contentView)
            try await Task.sleep(for: .milliseconds(500))
            if let note = try DashboardEvidence.capture(window, name: "\(evidence)-top") {
                print("PX-073-G01 window image (\(evidence), panel pane at its top): \(note)")
            }
        }
        if let column = client.renderer.registry.view(for: NodeId(2)) as? NSStackView {
            let frames = column.arrangedSubviews.map {
                "\(type(of: $0)) \($0.frame) hug=\($0.contentHuggingPriority(for: .vertical).rawValue) "
                    + "cr=\($0.contentCompressionResistancePriority(for: .vertical).rawValue) "
                    + "hidden=\($0.isHidden) ambiguous=\($0.hasAmbiguousLayout)"
            }
            print("PX-073-G01 layout: column \(column.frame) dist=\(column.distribution.rawValue) "
                + "\(frames.joined(separator: " | ")) split=\(split.frame) panes=\(split.arrangedSubviews.map(\.frame))")
            let nodes: [(String, UInt64)] = [("group2", 155), ("diskColumn", 168), ("disks", 139), ("diskTable", 143), ("netColumn", 174), ("table", 5), ("processPane", 153), ("panels", 152)]
            let described = nodes.map { name, id -> String in
                guard let view = client.renderer.registry.view(for: NodeId(id)) else { return "\(name)=nil" }
                return "\(name)=\(type(of: view)) \(view.frame) inWindow=\(view.convert(view.bounds, to: nil)) hidden=\(view.isHiddenOrHasHiddenAncestor)"
            }
            if let pane = client.renderer.registry.view(for: NodeId(151)) as? NSScrollView {
                print("PX-073-G01 pane: clip=\(pane.contentView.bounds) doc=\(pane.documentView?.frame ?? .zero) flipped=\(pane.documentView?.isFlipped ?? false)")
            }
            print("PX-073-G01 nodes: " + described.joined(separator: " | "))
        }
        let tree = inspector.snapshot()
        let summaries = [Self.dashboardCPUGraphID, Self.dashboardMemoryGraphID, Self.dashboardDiskGraphID, Self.dashboardNetworkGraphID, Self.dashboardDrillGraphID]
            .map { "#\($0.value) \(tree.node($0)?.label ?? "?"): \(tree.node($0)?.valueDescription ?? "?")" }
        try DashboardEvidence.write(summaries.joined(separator: "\n") + "\n\(grouping)\n", name: "\(evidence)-summaries")
        print("PX-073-G01 panel summaries (\(evidence)):\n" + summaries.joined(separator: "\n"))
    }

    // PX-073-G03: the panel layout controls, the device panels' Show series buttons and the
    // device tables' focus shortcuts.
    fileprivate static let panelLayoutID = NodeId(183)
    fileprivate static let panelRestoreID = NodeId(200)
    fileprivate static let hiddenPanelsID = NodeId(201)
    fileprivate static let diskSeriesID = NodeId(202)
    fileprivate static let networkSeriesID = NodeId(203)
    fileprivate static let diskTableID = NodeId(143)
    fileprivate static let networkTableID = NodeId(148)
    /// The panels' columns and presentation buttons, in default order (CPU, Memory and swap,
    /// Disk, Network).
    fileprivate static let panelColumnIDs: [NodeId] = [156, 162, 168, 174].map { NodeId($0) }
    fileprivate static let panelToggleIDs: [NodeId] = [158, 164, 170, 176].map { NodeId($0) }
    fileprivate static let panelGroupIDs = [NodeId(154), NodeId(155)]
    /// A panel's Show/Hide, Move earlier and Move later buttons.
    fileprivate static func layoutButtonIDs(_ panel: Int) -> [NodeId] {
        (0..<3).map { NodeId(UInt64(188 + 3 * panel + $0)) }
    }

    /// PX-073-G03: the panel layout controls on a real window, keyboard-only and through the
    /// accessibility API VoiceOver uses, in the unchanged generic client.
    ///
    ///  - Every control is a native button announcing its label and its enabled state; a control
    ///    that would change nothing is announced disabled, and pressing it sends nothing.
    ///  - The device tables' focus shortcuts (⌥⌘I, ⌥⌘N) are bound, announced and move focus.
    ///  - The key-view loop reaches, from the filter field: the search field, the process table,
    ///    the inspector, the action controls, then the panel layout controls in panel order, the
    ///    panels' presentation buttons in panel order, and the device tables (dashboard.md §4).
    ///  - A layout button pressed with the space bar, and others pressed through the accessibility
    ///    API, each send one `ACTIVATE` and re-arrange the native panels: moved, hidden in the
    ///    collapsed container, restored.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardPanelsAreConfiguredFromTheKeyboardAndTheAccessibilityAPI() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--process-history", "60", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await client.waitUntilReady(
                NodeId(5), Self.dashboardSplitID, Self.panelRestoreID, Self.diskSeriesID, NodeId(84)
            )
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let split = try #require(registry.view(for: Self.dashboardSplitID) as? SemanticSplitView)
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: 1100))
            client.renderer.layoutRenderer.shortcutRouter.isWindowKey = { $0 === window }

            // The accessibility API: each control is located by role and label, is a native
            // button, and announces its label, its role, its enabled state and what it does.
            let announced: [(NodeId, String, Bool)] = [
                (Self.layoutButtonIDs(0)[0], "Hide CPU panel", true),
                (Self.layoutButtonIDs(0)[1], "Move CPU panel earlier", false),
                (Self.layoutButtonIDs(0)[2], "Move CPU panel later", true),
                (Self.layoutButtonIDs(1)[0], "Hide Memory and swap panel", true),
                (Self.layoutButtonIDs(3)[2], "Move Network panel later", false),
                (Self.panelRestoreID, "Restore default panels", false),
                (Self.panelToggleIDs[2], "Expand Disk panel", true),
                (Self.diskSeriesID, "Expand the Disk panel to show a disk's own series", false),
                (Self.networkSeriesID, "Expand the Network panel to show an interface's own series", false),
            ]
            var report: [String] = []
            for (id, label, enabled) in announced {
                let handle = try client.locate(role: .button, label: label)
                #expect(handle.id == id, "\(label)")
                #expect(handle.node.state.enabled == enabled, "\(label)")
                #expect(handle.supportedEventTypes == [.EVENT_ACTIVATE], "\(label)")
                let button = try #require(registry.view(for: id) as? NSButton, "\(label) is a native button")
                #expect(button.accessibilityLabel() == label)
                // AppKit exposes a button's role on the button or, as here, on its cell.
                #expect(button.accessibilityRole() == .button || button.cell?.accessibilityRole() == .button, "\(label)")
                #expect(button.isAccessibilityEnabled() == enabled, "\(label) is announced \(enabled ? "enabled" : "disabled")")
                #expect(button.accessibilityHelp()?.isEmpty == false, "\(label) says what it does")
                report.append("\(label): enabled=\(button.isAccessibilityEnabled()) help=\(button.accessibilityHelp() ?? "nil")")
            }
            print("PX-073-G03 accessibility:\n" + report.joined(separator: "\n"))

            // The device tables' focus shortcuts: bound, announced, and only moving focus.
            for (id, key, keyCode, display) in [
                (Self.diskTableID, "i", UInt16(34), "⌥⌘I"), (Self.networkTableID, "n", UInt16(45), "⌥⌘N"),
            ] {
                let handle = try #require(registry.handle(for: id))
                #expect(handle.shortcutDiagnostic == nil, "#\(id.value): \(String(describing: handle.shortcutDiagnostic))")
                #expect(handle.accessibilityMetadata.shortcut == display, "#\(id.value)")
                let table = try #require((handle.view as? NSScrollView)?.documentView as? NSTableView)
                #expect(table.accessibilityHelp()?.hasSuffix("Keyboard shortcut \(display)") == true,
                        "#\(id.value): \(table.accessibilityHelp() ?? "nil")")
                let sent = client.tap.events.count
                #expect(window.performKeyEquivalent(with: try Self.dashboardKeyEvent(key, [.command, .option], keyCode: keyCode, in: window)))
                #expect(window.firstResponder === table, "\(display) focuses #\(id.value)")
                #expect(client.tap.events.count == sent, "a focus shortcut sends nothing")
            }

            // The key-view loop, from the filter field around the window (dashboard.md §4).
            window.recalculateKeyViewLoop()
            @MainActor func nodeID(of view: NSView) -> UInt64? {
                registry.allHandles.first {
                    $0.view === view || ($0.view as? NSScrollView)?.documentView === view
                }?.nodeID.value
            }
            let filter = try #require(registry.view(for: NodeId(26)))
            var loop: [UInt64] = []
            var visited = Set<ObjectIdentifier>()
            var current: NSView = filter
            while let next = current.nextKeyView, next !== filter, visited.insert(ObjectIdentifier(next)).inserted {
                if let id = nodeID(of: next), loop.last != id { loop.append(id) }
                current = next
            }
            print("PX-073-G03 key-view loop from the filter (\(NSApp.isFullKeyboardAccessEnabled ? "full" : "text and lists") keyboard access): \(loop)")
            let layoutButtons = (0..<4).flatMap { Self.layoutButtonIDs($0) }.map(\.value) + [Self.panelRestoreID.value]
            let expectedOrder: [[UInt64]] = [
                [43],  // the search field
                [5],  // the process table
                [60],  // the inspector's command line
                [84],  // Prepare action
                layoutButtons,  // the panel layout controls, in panel order
                Self.panelToggleIDs.map(\.value),  // the panels' presentation buttons, in panel order
                [Self.diskTableID.value, Self.networkTableID.value],  // the device tables
            ]
            var positions: [Int] = []
            for group in expectedOrder {
                for id in group {
                    let at = try #require(loop.firstIndex(of: id), "#\(id) is in the key-view loop: \(loop)")
                    positions.append(at)
                }
            }
            #expect(positions == positions.sorted(), "key-view order \(positions) in \(loop)")

            // Keyboard: the focused button's own action. A button takes focus, as Tab or Full
            // Keyboard Access gives it; its space-bar press is AppKit's `performClick`, which this
            // suite never calls (it nests the main run loop, NativeActivationTestSupport.swift), so
            // the button's own target/action is dispatched, as that press would.
            let later = try #require(registry.view(for: Self.layoutButtonIDs(0)[2]) as? NSButton)
            #expect(loop.contains(Self.layoutButtonIDs(0)[2].value), "Move CPU panel later is in the key-view loop")
            #expect(window.makeFirstResponder(later))
            #expect(window.firstResponder === later, "Move CPU panel later takes keyboard focus")
            var sent = client.tap.events.count
            NativeActivation.click(later)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the CPU panel moved later") {
                client.tap.events.count == sent + 1
                    && inspector.snapshot().node(Self.panelGroupIDs[0])?.childIDs == [Self.panelColumnIDs[1], Self.panelColumnIDs[0]]
                    && inspector.snapshot().node(Self.layoutButtonIDs(0)[1])?.state.enabled == true
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native panels moved") {
                // A panel group is a Row in a Column: a wrapping row (PX-070-G04).
                let group = registry.view(for: Self.panelGroupIDs[0]) as? WrappingRowView
                return group?.arrangedSubviews.first === registry.view(for: Self.panelColumnIDs[1])
                    && (registry.view(for: Self.layoutButtonIDs(0)[1]) as? NSButton)?.isEnabled == true
            }

            // The semantic automation path (T35, the API an assistive client drives): hide the
            // Memory and swap panel, located by role and label.
            sent = client.tap.events.count
            _ = try await client.locate(role: .button, label: "Hide Memory and swap panel").activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the memory panel hidden") {
                let snapshot = inspector.snapshot()
                return client.tap.events.count == sent + 1
                    && snapshot.node(Self.panelColumnIDs[1])?.parentID == Self.hiddenPanelsID
                    && snapshot.node(Self.layoutButtonIDs(1)[0])?.label == "Show Memory and swap panel"
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native memory panel hidden") {
                let column = registry.view(for: Self.panelColumnIDs[1])
                let button = registry.view(for: Self.layoutButtonIDs(1)[0]) as? NSButton
                return column?.isHiddenOrHasHiddenAncestor == true
                    && button?.accessibilityLabel() == "Show Memory and swap panel"
                    && (registry.view(for: Self.layoutButtonIDs(1)[1]) as? NSButton)?.isAccessibilityEnabled() == false
            }
            // A control at its bound (a hidden panel's Move earlier) is announced disabled and
            // refuses automation and a native click alike: nothing is sent.
            sent = client.tap.events.count
            let earlierMemory = try client.locate(role: .button, label: "Move Memory and swap panel earlier")
            #expect(!earlierMemory.node.state.enabled)
            await #expect(throws: SemanticAutomationError.nodeDisabled(Self.layoutButtonIDs(1)[1])) {
                try await earlierMemory.activate()
            }
            NativeActivation.click(try #require(registry.view(for: Self.layoutButtonIDs(1)[1]) as? NSButton))
            try await Task.sleep(for: .milliseconds(300))
            #expect(client.tap.events.count == sent, "a disabled control sends nothing")
            // Expanding the disk panel: its device button now asks for a selection.
            NativeActivation.click(try #require(registry.view(for: Self.panelToggleIDs[2]) as? NSButton))
            try await client.waitForLabel(Self.diskSeriesID, "Select a disk in Block devices to show its own series")
            let restore = try #require(registry.view(for: Self.panelRestoreID) as? NSButton)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Restore default panels enabled") {
                restore.isAccessibilityEnabled()
            }
            sent = client.tap.events.count
            _ = try await client.locate(role: .button, label: "Restore default panels").activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the default panels") {
                let snapshot = inspector.snapshot()
                return client.tap.events.count == sent + 1
                    && snapshot.node(Self.panelGroupIDs[0])?.childIDs == Array(Self.panelColumnIDs[0...1])
                    && snapshot.node(Self.panelGroupIDs[1])?.childIDs == Array(Self.panelColumnIDs[2...3])
                    && snapshot.node(Self.hiddenPanelsID)?.childIDs.isEmpty == true
                    && snapshot.node(Self.panelRestoreID)?.state.enabled == false
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native default panels") {
                registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == false
                    && (registry.view(for: Self.panelRestoreID) as? NSButton)?.isEnabled == false
            }
            let settled = try await client.waitForSettlement(of: client.tap.events.count)
            #expect(settled.allSatisfy { $0.ack.status == .processed }, "every press was processed")
            print("PX-073-G03 native evidence: window \(window.frame.size); events sent \(client.tap.events.count), all processed")
        }
    }

    /// PX-073-G11 on a real window (PX-073-G06 checklist run 2, items 11 and 16): srtop's own
    /// panel layout transactions and a window resize, over the real SSH subsystem, in the
    /// unchanged generic client.
    ///
    ///  - `Hide Memory and swap panel` and `Restore default panels` (MOVE_NODEs into the panel
    ///    groups and the collapsed container) keep the same `NSWindow` (same window number and
    ///    frame), the same split view, panes and pane scroll views, and the same process table.
    ///  - The panels pane keeps the Network panel where the user scrolled it, although a panel's
    ///    height went from above it and came back; the process pane keeps the table where it was,
    ///    with its selection and keyboard focus.
    ///  - Resized from 1617 x 942 to 760 x 560, the process pane still shows table rows.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardLayoutChangesKeepTheWindowAndWhatEachPaneShows() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-source", "--process-history", "60", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await client.waitUntilReady(
                NodeId(5), Self.dashboardSplitID, Self.panelRestoreID, Self.diskSeriesID, NodeId(84)
            )
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let split = try #require(registry.view(for: Self.dashboardSplitID) as? SemanticSplitView)
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 760, height: 560))
            let number = window.windowNumber
            let frame = window.frame
            let panes = split.panes
            #expect(panes.count == 2)
            let paneScrolls = try panes.map { try #require(registry.view(for: $0.nodeID) as? NSScrollView) }
            let (panelScroll, processScroll) = (paneScrolls[0], paneScrolls[1])
            let tableScroll = try #require(registry.view(for: NodeId(5)) as? NSScrollView)
            let table = try #require(tableScroll.documentView as? NSTableView)

            @MainActor func layout() { window.contentView?.layoutSubtreeIfNeeded() }
            /// How far below the top of what `scroll` shows the top of `view` is.
            @MainActor func offset(of view: NSView, in scroll: NSScrollView) -> CGFloat {
                scroll.contentView.convert(scroll.contentView.bounds, to: nil).maxY - view.convert(view.bounds, to: nil).maxY
            }
            /// A user's scroll, as it lands on the clip view.
            @MainActor func scroll(_ scroll: NSScrollView, placing view: NSView, at wanted: CGFloat) {
                let clip = scroll.contentView
                var bounds = clip.bounds
                let delta = offset(of: view, in: scroll) - wanted
                bounds.origin.y += clip.isFlipped ? delta : -delta
                clip.scroll(to: clip.constrainBoundsRect(bounds).origin)
                scroll.reflectScrolledClipView(clip)
            }
            @MainActor func rowsInView() -> Int {
                let visible = table.visibleRect
                let range = table.rows(in: visible)
                guard range.length > 0 else { return 0 }
                return (range.location..<(range.location + range.length))
                    .filter { visible.insetBy(dx: 0, dy: -0.5).contains(table.rect(ofRow: $0)) }.count
            }

            // The user's place: the Network panel at the top of the panels pane, the process
            // table at the top of the process pane, a row selected, keyboard focus in the table.
            let networkToggle = try #require(registry.view(for: Self.panelToggleIDs[3]))
            #expect(table.numberOfRows >= 2)
            // A user's click on a row: AppKit delivers the selection change to the table's delegate.
            table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the selected process inspected") {
                (inspector.snapshot().node(NodeId(56))?.text ?? "").hasPrefix("Selected process: PID ")
            }
            layout()
            scroll(panelScroll, placing: networkToggle, at: 14)
            scroll(processScroll, placing: tableScroll, at: 8)
            layout()
            #expect(window.makeFirstResponder(table))
            let selection = table.selectedRowIndexes
            #expect(selection.count == 1)
            #expect(abs(offset(of: networkToggle, in: panelScroll) - 14) < 1.5 && abs(offset(of: tableScroll, in: processScroll) - 8) < 1.5)
            let panelTop = panelScroll.contentView.bounds.origin.y
            var report: [String] = []

            @MainActor func expectKept(_ step: String) throws {
                layout()
                let current = try #require(registry.allHandles.compactMap(\.window).first)
                #expect(current === window, "\(step): the same NSWindow")
                #expect(registry.surfaceHandles.count == 1)
                #expect(current.windowNumber == number, "\(step): window number \(current.windowNumber), was \(number)")
                #expect(current.frame == frame, "\(step): frame \(current.frame), was \(frame)")
                #expect(registry.view(for: Self.dashboardSplitID) === split, "\(step): the same split view")
                #expect(split.panes.elementsEqual(panes, by: ===), "\(step): the same panes")
                for (pane, scrollView) in zip(panes, paneScrolls) {
                    #expect(registry.view(for: pane.nodeID) === scrollView, "\(step): pane #\(pane.nodeID.value) is the same scroll view")
                }
                #expect(registry.view(for: NodeId(5)) === tableScroll, "\(step): the same process table")
                let network = offset(of: networkToggle, in: panelScroll), list = offset(of: tableScroll, in: processScroll)
                #expect(registry.view(for: Self.panelToggleIDs[3]) === networkToggle)
                #expect(abs(network - 14) < 1.5, "\(step): the Network panel is \(network) pt below the panels pane's top, was 14")
                #expect(abs(list - 8) < 1.5, "\(step): the table is \(list) pt below the process pane's top, was 8")
                #expect(table.selectedRowIndexes == selection, "\(step): the selection")
                #expect(window.firstResponder === table, "\(step): keyboard focus stays in the table")
                let line = "\(step): window number \(current.windowNumber) frame \(current.frame); Network panel \(network) pt and table \(list) pt "
                    + "below their panes' tops; panels pane origin \(panelScroll.contentView.bounds.origin.y) (was \(panelTop))"
                report.append(line)
                print("PX-073-G11 native evidence: \(line)")
            }
            try expectKept("placed")

            // Item 11: hide the Memory and swap panel. One panel per line at this width, so a
            // panel's height leaves the content above the Network panel.
            var sent = client.tap.events.count
            _ = try await client.locate(role: .button, label: "Hide Memory and swap panel").activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the memory panel hidden natively") {
                client.tap.events.count == sent + 1
                    && inspector.snapshot().node(Self.panelColumnIDs[1])?.parentID == Self.hiddenPanelsID
                    && registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == true
            }
            try expectKept("hidden")
            #expect(abs(panelScroll.contentView.bounds.origin.y - panelTop) > 100,
                    "the content above the Network panel is a panel shorter: origin \(panelScroll.contentView.bounds.origin.y), was \(panelTop)")
            // Samples keep arriving; the panes stay put.
            try await Task.sleep(for: .milliseconds(700))
            try expectKept("hidden, three samples later")

            sent = client.tap.events.count
            _ = try await client.locate(role: .button, label: "Restore default panels").activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the default panels natively") {
                client.tap.events.count == sent + 1
                    && inspector.snapshot().node(Self.hiddenPanelsID)?.childIDs.isEmpty == true
                    && registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == false
            }
            try expectKept("restored")
            #expect(abs(panelScroll.contentView.bounds.origin.y - panelTop) < 1.5, "the panel's height is back above the Network panel")

            // Item 16: from 1617 x 942 to 760 x 560 with the table in view.
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1617, height: 942))
            layout()
            scroll(processScroll, placing: tableScroll, at: 8)
            layout()
            let wideRows = rowsInView()
            #expect(wideRows >= 1, "wide: the table's rows are in view")
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 760, height: 560))
            layout()
            let compactRows = rowsInView()
            #expect(compactRows >= 1, "compact: \(compactRows) table rows in view; the table is \(offset(of: tableScroll, in: processScroll)) pt below the pane's top")
            #expect(registry.allHandles.compactMap(\.window).first === window && window.windowNumber == number)
            let line = "resized \(window.frame.size): \(compactRows) table rows in view (\(wideRows) at 1617 x 942); the table is "
                + "\(offset(of: tableScroll, in: processScroll)) pt below the process pane's top; pane \(processScroll.contentView.bounds.size)"
            report.append(line)
            print("PX-073-G11 native evidence: \(line)")
            try DashboardEvidence.write(report.joined(separator: "\n") + "\n", name: "px073g11-layout-change-continuity")
        }
    }

    /// PX-073-G04: the dashboard's accessibility names, by which VoiceOver announces each panel.
    fileprivate static let panelGroupNames = ["CPU panel", "Memory and swap panel", "Disk panel", "Network panel"]

    /// PX-073-G04 on a real window: srtop's four panel columns (with `--dashboard`) are native
    /// accessibility groups (`AXGroup`) named `CPU panel`, `Memory and swap panel`, `Disk panel`
    /// and `Network panel`, exposed in the window's accessibility tree with their children inside
    /// them; after moving a panel (MOVE_NODE, a remount, and the group rows relabelled in place),
    /// hiding one (it moves into the collapsed container and leaves the accessibility tree, still
    /// a group) and restoring the defaults, every panel is still its group. At each step every
    /// Row and Column the server publishes is audited: a native group exactly when it carries a
    /// non-empty label, with that label; the labelled ones are listed in the evidence.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardPanelsAreNativeAccessibilityGroups() async throws {
        try await Self.withAutomationExplorer(
            arguments: ["--fake-source", "--process-history", "60", "--dashboard", "--refresh-interval-ms", "250"]
        ) { client in
            try await client.waitUntilReady(
                NodeId(5), Self.dashboardSplitID, Self.panelRestoreID, Self.dashboardCPUGraphID
            )
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let split = try #require(registry.view(for: Self.dashboardSplitID) as? SemanticSplitView)
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: 1100))
            var evidence: [String] = []

            try Self.expectPanelGroups(client, hidden: [], when: "default layout")
            evidence.append(try Self.auditLabelledContainers(client, when: "default layout"))

            // Move the CPU panel later: a MOVE_NODE (remount) and the group rows relabelled.
            var sent = client.tap.events.count
            _ = try await client.locate(role: .button, label: "Move CPU panel later").activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the CPU panel moved later") {
                client.tap.events.count == sent + 1
                    && inspector.snapshot().node(Self.panelGroupIDs[0])?.childIDs == [Self.panelColumnIDs[1], Self.panelColumnIDs[0]]
                    && (registry.view(for: Self.panelGroupIDs[0]) as? WrappingRowView)?.arrangedSubviews.first
                        === registry.view(for: Self.panelColumnIDs[1])
            }
            try Self.expectPanelGroups(client, hidden: [], when: "CPU moved later")
            evidence.append(try Self.auditLabelledContainers(client, when: "CPU moved later"))

            // Hide the Memory and swap panel: into the collapsed container, out of the tree.
            sent = client.tap.events.count
            _ = try await client.locate(role: .button, label: "Hide Memory and swap panel").activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the memory panel hidden") {
                client.tap.events.count == sent + 1
                    && inspector.snapshot().node(Self.panelColumnIDs[1])?.parentID == Self.hiddenPanelsID
                    && registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == true
            }
            try Self.expectPanelGroups(client, hidden: [Self.panelColumnIDs[1]], when: "Memory and swap hidden")
            evidence.append(try Self.auditLabelledContainers(client, when: "Memory and swap hidden"))

            // Restore the default panels: every panel shown in its group again.
            sent = client.tap.events.count
            _ = try await client.locate(role: .button, label: "Restore default panels").activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the default panels") {
                let snapshot = inspector.snapshot()
                return client.tap.events.count == sent + 1
                    && snapshot.node(Self.panelGroupIDs[0])?.childIDs == Array(Self.panelColumnIDs[0...1])
                    && snapshot.node(Self.panelGroupIDs[1])?.childIDs == Array(Self.panelColumnIDs[2...3])
                    && registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == false
            }
            try Self.expectPanelGroups(client, hidden: [], when: "restored")
            evidence.append(try Self.auditLabelledContainers(client, when: "restored"))

            let settled = try await client.waitForSettlement(of: client.tap.events.count)
            #expect(settled.allSatisfy { $0.ack.status == .processed }, "every press was processed")
            try DashboardEvidence.write(evidence.joined(separator: "\n\n") + "\n", name: "px073g04-groups")
            print("PX-073-G04 labelled Row/Column audit:\n" + evidence.joined(separator: "\n\n"))
        }
    }

    /// PX-073-G04 without `--dashboard` (srtop's default shell): every Row and Column the server
    /// publishes is a native group exactly when it carries a non-empty label; the labelled ones
    /// are listed in the evidence.
    @Test(.timeLimit(.minutes(2)))
    @MainActor
    func shellLabelledRowsAndColumnsAreNativeAccessibilityGroups() async throws {
        try await Self.withAutomationExplorer(arguments: ["--fake-source", "--refresh-interval-ms", "250"]) { client in
            try await client.waitUntilReady(NodeId(5), Self.automationPauseID)
            client.inspector = client.controller.makeSemanticInspector()
            let audit = try Self.auditLabelledContainers(client, when: "default shell (no --dashboard)")
            try DashboardEvidence.write(audit + "\n", name: "px073g04-shell-groups")
            print("PX-073-G04 labelled Row/Column audit:\n" + audit)
        }
    }

    /// The view an accessibility element stands for: itself, or the control whose cell it is.
    @MainActor
    fileprivate static func accessibilityView(_ element: Any) -> NSView? {
        (element as? NSView) ?? (element as? NSCell)?.controlView
    }

    /// An accessibility element's children (views, cells and custom elements answer it).
    @MainActor
    fileprivate static func accessibilityChildren(of element: Any) -> [Any] {
        if let view = element as? NSView { return view.accessibilityChildren() ?? [] }
        if let cell = element as? NSCell { return cell.accessibilityChildren() ?? [] }
        if let custom = element as? NSAccessibilityElement { return custom.accessibilityChildren() ?? [] }
        return []
    }

    /// An accessibility element's parent, or `nil` at the window or an unknown element.
    @MainActor
    fileprivate static func accessibilityParent(of element: Any) -> Any? {
        if let view = element as? NSView { return view.accessibilityParent() }
        if let cell = element as? NSCell { return cell.accessibilityParent() }
        if let custom = element as? NSAccessibilityElement { return custom.accessibilityParent() }
        return nil
    }

    /// Every view the window exposes to assistive technology, walking `accessibilityChildren`
    /// from its content view (bounded; collections and graphs are leaves here, their rows and
    /// samples are not containers of panels).
    @MainActor
    fileprivate static func exposedViews(in window: NSWindow) throws -> [NSView] {
        let root = try #require(window.contentView)
        var queue: [Any] = root.accessibilityChildren() ?? []
        var views: [NSView] = []
        var visited = Set<ObjectIdentifier>()
        while !queue.isEmpty, visited.count < 50_000 {
            let element = queue.removeFirst()
            guard visited.insert(ObjectIdentifier(element as AnyObject)).inserted else { continue }
            if let view = accessibilityView(element) { views.append(view) }
            if element is NSTableView || element is NSOutlineView || element is MetricsGraphView { continue }
            queue.append(contentsOf: accessibilityChildren(of: element))
        }
        #expect(visited.count < 50_000, "the accessibility walk stayed within its bound")
        return views
    }

    /// The four panel columns are native groups with their names, their semantic description
    /// as help, and their shown children inside them; the ones in `hidden` keep their grouping
    /// but are absent from the window's accessibility tree, the others present.
    @MainActor
    fileprivate static func expectPanelGroups(
        _ client: AutomationClient, hidden: Set<NodeId>, when: String
    ) throws {
        let registry = client.renderer.registry
        // A structural commit (MOVE_NODE) remounts and so replaces the Surface's window.
        let window = try #require(registry.allHandles.compactMap(\.window).first, "\(when): the window")
        let snapshot = try #require(client.inspector).snapshot()
        window.contentView?.layoutSubtreeIfNeeded()
        let exposed = try exposedViews(in: window)
        for (id, name) in zip(panelColumnIDs, panelGroupNames) {
            let node = try #require(snapshot.node(id), "\(when): #\(id.value)")
            #expect(node.role == .column && node.label == name, "\(when): #\(id.value) is the Column \(name)")
            let view = try #require(registry.view(for: id), "\(when): \(name) is mounted")
            #expect(view.isAccessibilityElement(), "\(when): \(name) is an accessibility element")
            #expect(view.accessibilityRole() == .group, "\(when): \(name) role \(view.accessibilityRole()?.rawValue ?? "nil")")
            #expect(view.accessibilityLabel() == name, "\(when): \(name)")
            #expect(view.accessibilityHelp() == node.accessibleDescription, "\(when): \(name) help")
            let isExposed = exposed.contains { $0 === view }
            if hidden.contains(id) {
                #expect(view.isHiddenOrHasHiddenAncestor, "\(when): \(name) is hidden")
                #expect(!isExposed, "\(when): hidden \(name) is not in the accessibility tree")
                continue
            }
            #expect(isExposed, "\(when): \(name) is in the window's accessibility tree")
            // Every shown child is inside the group: the group is its nearest grouped ancestor
            // or an ancestor of that one.
            var inside = 0
            for childID in node.childIDs {
                guard let child = registry.view(for: childID), !child.isHiddenOrHasHiddenAncestor else { continue }
                var ancestors: [NSView] = []
                var current: Any? = child.accessibilityParent()
                while let element = current, ancestors.count < 64 {
                    if let ancestor = accessibilityView(element) { ancestors.append(ancestor) }
                    current = accessibilityParent(of: element)
                }
                #expect(ancestors.contains { $0 === view }, "\(when): #\(childID.value) is inside \(name)")
                inside += 1
            }
            #expect(inside > 0, "\(when): \(name) shows a child")
            let children = (view.accessibilityChildren() ?? []).count
            #expect(children > 0, "\(when): \(name) has accessibility children")
        }
    }

    /// Every Row and Column of the current tree: a native group with its label exactly when it
    /// carries a non-empty label, otherwise not an accessibility element. Returns the labelled
    /// ones, for the evidence.
    @MainActor
    fileprivate static func auditLabelledContainers(_ client: AutomationClient, when: String) throws -> String {
        let registry = client.renderer.registry
        let snapshot = try #require(client.inspector).snapshot()
        var lines: [String] = []
        var unlabelled = 0
        for node in snapshot.nodes where node.role == .row || node.role == .column {
            let view = try #require(registry.view(for: node.id), "\(when): #\(node.id.value) is mounted")
            let label = node.label ?? ""
            if label.isEmpty {
                unlabelled += 1
                #expect(!view.isAccessibilityElement(), "\(when): unlabelled #\(node.id.value) is not an element")
                #expect(view.accessibilityRole() != .group, "\(when): unlabelled #\(node.id.value)")
                continue
            }
            #expect(view.isAccessibilityElement(), "\(when): #\(node.id.value) \(label) is an element")
            #expect(view.accessibilityRole() == .group, "\(when): #\(node.id.value) \(label)")
            #expect(view.accessibilityLabel() == label, "\(when): #\(node.id.value)")
            let type = node.role == .row ? "Row" : "Column"
            let parent = node.parentID.map { "#\($0.value)" } ?? "root"
            let quote = SemanticInspectionReport.quote
            lines.append("#\(node.id.value) \(type) \(quote(label)) parent=\(parent) "
                + "hidden=\(view.isHiddenOrHasHiddenAncestor) help=\(node.accessibleDescription.map(quote) ?? "none")")
        }
        return "\(when): \(lines.count) labelled Row/Column groups, \(unlabelled) unlabelled (not elements)\n"
            + lines.joined(separator: "\n")
    }

    /// PX-073-G03 on Linux: a device's own series through the controls, against srtop built for
    /// Linux and run with `--live-source --dashboard` in a disposable container (real disks and
    /// interfaces), reached by the client's unchanged SSH transport whose `ssh` binary is the
    /// wrapper `PX073G03_LINUX_SSH` names. Keyboard: ⌥⌘I and ⌥⌘N focus the device tables and
    /// the arrow key selects a row natively; the Show series button (its own action, as the space
    /// bar's) then shows that device's two series in the panel's native graph, and Hide series
    /// removes them. Opt-in: without the wrapper it is reported skipped, never passed.
    @Test(
        .timeLimit(.minutes(3)),
        .enabled(if: ProcessInfo.processInfo.environment["PX073G03_LINUX_SSH"] != nil)
    )
    @MainActor
    func dashboardDeviceSeriesOnLinuxThroughTheControls() async throws {
        let wrapper = try #require(ProcessInfo.processInfo.environment["PX073G03_LINUX_SSH"])
        _ = NSApplication.shared
        let configuration = SSHConfiguration(host: "px073g03-linux", batchMode: true, sshBinaryPath: wrapper)
        let client = AutomationClient(transport: SSHTransport(configuration: configuration))
        var failure: (any Error)?
        do {
            try await client.controller.start()
            try await Self.exerciseDeviceSeries(client)
        } catch {
            failure = error
        }
        client.tap.releaseInbound()
        await client.controller.stop()
        client.closeWindows()
        if let failure { throw failure }
    }

    @MainActor
    fileprivate static func exerciseDeviceSeries(_ client: AutomationClient) async throws {
        try await client.waitUntilReady(NodeId(5), Self.diskSeriesID, Self.networkSeriesID, Self.diskTableID)
        let inspector = client.controller.makeSemanticInspector()
        client.inspector = inspector
        let registry = client.renderer.registry
        let window = try #require(registry.allHandles.compactMap(\.window).first)
        SurfacePresentation.forHostApplication().present(window)
        let split = try #require(registry.view(for: Self.dashboardSplitID) as? SemanticSplitView)
        Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: 1100))
        client.renderer.layoutRenderer.shortcutRouter.isWindowKey = { $0 === window }
        var evidence: [String] = []
        for (panel, toggle, table, button, graph, key, keyCode, noun, words) in [
            ("Disk", Self.panelToggleIDs[2], Self.diskTableID, Self.diskSeriesID, Self.dashboardDiskGraphID,
             "i", UInt16(34), "disk", ["read", "write"]),
            ("Network", Self.panelToggleIDs[3], Self.networkTableID, Self.networkSeriesID, Self.dashboardNetworkGraphID,
             "n", UInt16(45), "interface", ["rx", "tx"]),
        ] {
            NativeActivation.click(try #require(registry.view(for: toggle) as? NSButton))
            try await client.waitForLabel(toggle, "Compact \(panel) panel")
            let native = try #require((registry.view(for: table) as? NSScrollView)?.documentView as? NSTableView)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(panel) rows") {
                native.numberOfRows > 0
            }
            let rows = try client.semanticRows(of: table)
            let name = try #require(rows.first?.cells.first, "\(panel): a first row")
            // Keyboard: the table's focus shortcut, then the arrow key selects the first row.
            #expect(window.performKeyEquivalent(with: try Self.dashboardKeyEvent(key, [.command, .option], keyCode: keyCode, in: window)))
            #expect(window.firstResponder === native)
            native.keyDown(with: try Self.dashboardKeyEvent(
                String(Character(UnicodeScalar(UInt32(NSDownArrowFunctionKey))!)), [.numericPad, .function],
                keyCode: 125, in: window))
            try await client.waitForLabel(button, "Show series of \(noun) \(name)")
            let control = try #require(registry.view(for: button) as? NSButton)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(panel) button enabled") {
                control.isEnabled && control.accessibilityLabel() == "Show series of \(noun) \(name)"
            }
            #expect(window.makeFirstResponder(control))
            NativeActivation.click(control)
            try await client.waitForLabel(button, "Hide series of \(noun) \(name)")
            let labels = words.map { "\($0) \(name)" }
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(panel): \(labels) hold samples") {
                let series = (registry.view(for: graph) as? MetricsGraphView)?.snapshot?.series ?? []
                return labels.allSatisfy { label in series.contains { $0.label == label && !$0.samples.isEmpty } }
            }
            let shown = (registry.view(for: graph) as? MetricsGraphView)?.snapshot?.series.map(\.label) ?? []
            evidence.append("\(panel): selected \(name) with the keyboard; graph series \(shown)")
            // Hide series: the device's series leave the graph.
            NativeActivation.click(control)
            try await client.waitForLabel(button, "Show series of \(noun) \(name)")
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(panel): \(labels) removed") {
                let series = (registry.view(for: graph) as? MetricsGraphView)?.snapshot?.series ?? []
                return labels.allSatisfy { label in !series.contains { $0.label == label } }
            }
        }
        let settled = try await client.waitForSettlement(of: client.tap.events.count)
        #expect(settled.allSatisfy { $0.ack.status == .processed })
        print("PX-073-G03 Linux device series evidence:\n" + evidence.joined(separator: "\n")
            + "\nevents \(settled.count), all processed")
    }

    /// A real key event for the dashboard tests (the shell tests' helper is file-private).
    @MainActor
    fileprivate static func dashboardKeyEvent(
        _ characters: String, _ modifiers: NSEvent.ModifierFlags = [], keyCode: UInt16, in window: NSWindow
    ) throws -> NSEvent {
        try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0,
            windowNumber: window.windowNumber, context: nil, characters: characters,
            charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode
        ))
    }

    /// Asks for a window size and prints what the window and the split actually got: a screen
    /// smaller than the request clamps the window, and the checks that follow use the actual
    /// geometry rather than the requested one.
    @MainActor
    fileprivate static func resizeDashboardWindow(_ window: NSWindow, split: SemanticSplitView, to size: NSSize) {
        window.setFrame(NSRect(origin: .zero, size: size), display: true)
        window.contentView?.layoutSubtreeIfNeeded()
        let got = window.frame.size
        let clamped = got.width < size.width - 0.5 || got.height < size.height - 0.5
        print("PX-073-G01 window: requested \(size), got \(got)\(clamped ? " (clamped by the screen)" : ""); "
            + "screen \(window.screen?.visibleFrame.size ?? .zero); split \(split.bounds.size)")
    }

    /// PX-070-G04: every mounted, shown node under a pane of `split` whose view (its alignment
    /// rect) reaches past its pane's left or right edge; a table's own rows are the table's.
    @MainActor
    fileprivate static func nodesPastTheirPane(
        registry: RenderRegistry, split: SemanticSplitView
    ) -> (checked: Int, outside: [String]) {
        var checked = 0
        var outside: [String] = []
        for pane in split.arrangedSubviews {
            let paneRect = pane.convert(pane.bounds, to: nil)
            for handle in registry.allHandles where !handle.view.isHiddenOrHasHiddenAncestor
                && handle.view !== pane.subviews.first && handle.view.isDescendant(of: pane) {
                guard let superview = handle.view.superview else { continue }
                let r = superview.convert(handle.view.alignmentRect(forFrame: handle.view.frame), to: nil)
                checked += 1
                if r.minX < paneRect.minX - 0.5 || r.maxX > paneRect.maxX + 0.5 {
                    outside.append("#\(handle.nodeID.value) \(handle.nodeType) \(Int(r.minX))..\(Int(r.maxX)) in \(Int(paneRect.minX))..\(Int(paneRect.maxX))")
                }
            }
        }
        return (checked, outside)
    }

    /// The process table (node 5), the inspector's history line (149) and the drill-down graph
    /// (180) each lie inside the process pane's visible rect, or do after the pane is scrolled to
    /// them: the pane (a `Scroll`, node 153) never hides them for good.
    @MainActor
    fileprivate static func expectReachableInProcessPane(
        _ client: AutomationClient, split: SemanticSplitView, window: NSWindow, when: String
    ) throws {
        let pane = try #require(client.renderer.registry.view(for: NodeId(153)) as? NSScrollView)
        let paneSlot = try #require(split.arrangedSubviews.last)
        var report: [String] = []
        for (name, id) in [("process table", NodeId(5)), ("history line", Self.automationHistoryID), ("drill-down", Self.dashboardDrillGraphID)] {
            let view = try #require(client.renderer.registry.view(for: id), "\(name) is mounted")
            view.scrollToVisible(view.bounds)
            window.contentView?.layoutSubtreeIfNeeded()
            let visible = pane.contentView.convert(pane.contentView.bounds, to: nil)
                .intersection(paneSlot.convert(paneSlot.bounds, to: nil))
            let frame = view.convert(view.bounds, to: nil)
            let shown = visible.intersection(frame)
            report.append("\(name) \(frame) shown \(shown.height) pt")
            #expect(
                !shown.isNull && shown.height >= min(20, frame.height) && shown.width >= min(20, frame.width),
                "\(when): the \(name) at \(frame) is not reachable in the process pane \(visible)"
            )
        }
        print("PX-073-G01 process pane (\(when)): pane \(paneSlot.frame.size); " + report.joined(separator: "; "))
    }

    /// Starts srtop over SSH, a generic client with a wire tap and its own outbox, runs `body`,
    /// then stops the client and ends every fixture process on a dedicated thread, never on the
    /// main actor or the cooperative pool.
    @MainActor
    fileprivate static func withAutomationExplorer(
        arguments: [String],
        clientCapabilities: CapabilitySet = [Profile.standardWidgetsV1, Profile.terminalV1, MetricsProfile.profileV1],
        _ body: @MainActor (AutomationClient) async throws -> Void
    ) async throws {
        let harness = try await Self.launch(arguments: arguments)
        _ = NSApplication.shared
        let client = AutomationClient(
            transport: SSHTransport(configuration: harness.configuration),
            clientCapabilities: clientCapabilities
        )
        var failure: (any Error)?
        do {
            try await client.controller.start()
            try await body(client)
        } catch {
            failure = error
        }
        client.tap.releaseInbound()
        await client.controller.stop()
        client.closeWindows()
        let fixture = AutomationUnchecked(harness)
        await onAutomationThread { Self.shutDown(fixture.value) }
        if let failure { throw failure }
    }
}

/// The unchanged generic client (`genericClient`'s wiring), keeping its outbox and wire tap.
@MainActor
fileprivate final class AutomationClient {
    let tap: AutomationWireTap
    let outbox = EventOutbox()
    let applier = TransactionApplier()
    let renderer = AppKitRenderer()
    let controller: SessionController
    /// The T35 inspector a test made; `locate` only ever reads it.
    var inspector: SemanticInspector?

    init(
        transport: any Transport,
        clientCapabilities: CapabilitySet = [Profile.standardWidgetsV1, Profile.terminalV1, MetricsProfile.profileV1]
    ) {
        tap = AutomationWireTap(inner: transport)
        controller = SessionController(
            transport: tap, applier: applier, outbox: outbox, renderer: renderer,
            clientCapabilities: clientCapabilities
        )
        controller.attachRenderer(renderer)
    }

    func waitUntilReady(_ nodes: NodeId...) async throws {
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the explorer over SSH") {
            self.applier.lastAppliedRevision.value >= 1
                && self.controller.isEventDispatchEnabled
                && nodes.allSatisfy { self.renderer.registry.handle(for: $0) != nil }
        }
    }

    /// Exactly one node of `role` labelled `label` in one fresh semantic snapshot.
    func locate(role: TypeRef, label: String) throws -> SemanticNodeHandle {
        let inspector = try #require(self.inspector, "make the inspector first")
        let matches = inspector.findAll(role: role, label: label)
        try #require(matches.count == 1, "one \(role) labelled \(label): \(matches.map(\.id))")
        return matches[0]
    }

    func waitForLabel(_ id: NodeId, _ label: String) async throws {
        let inspector = try #require(self.inspector)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "#\(id.value) labelled \(label)") {
            inspector.snapshot().node(id)?.label == label
        }
    }

    /// Hides the node's native view and blanks its title, so only the semantic tree can still
    /// find the control; returns the undo. The renderer may retitle it meanwhile (a new label).
    func concealNativeView(of id: NodeId) -> () -> Void {
        guard let button = renderer.registry.view(for: id) as? NSButton else { return {} }
        let hidden = button.isHidden, title = button.title
        button.isHidden = true
        button.title = ""
        return {
            button.isHidden = hidden
            if button.title.isEmpty { button.title = title }
        }
    }

    /// The first `count` events this client sent, each with the acknowledgement that settled it.
    func waitForSettlement(of count: Int) async throws -> [(event: AutomationWireTap.SentEvent, ack: SRUIServerEventAck)] {
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(count) events sent and settled") {
            let events = self.tap.events
            return events.count >= count
                && events.prefix(count).allSatisfy { self.tap.acknowledgement(settling: $0.wire.eventSeq) != nil }
        }
        return try tap.events.prefix(count).map { event in
            (event, try #require(tap.acknowledgement(settling: event.wire.eventSeq)))
        }
    }

    /// The rows the table binds, from the semantic replica: item ID and cell text in model order.
    func semanticRows(of table: NodeId) throws -> [(itemID: ItemId, cells: [String])] {
        let model = try #require(applier.currentSnapshot.store.getModelForNode(table), "#\(table.value) binds a model")
        return model.items.sorted { $0.key < $1.key }.map { entry in
            guard case .list(let cells) = entry.value.value else { return (entry.value.itemID, []) }
            return (entry.value.itemID, cells.map { cell in
                switch cell {
                case .unsignedInt(let number): return String(number)
                case .string(let text): return text
                default: return String(describing: cell)
                }
            })
        }
    }

    /// Neither the report nor anything reachable from the snapshot names or holds an AppKit object.
    func expectNoNativeType(in report: String, tree: SemanticTreeSnapshot) throws {
        var nativeNames = Set(renderer.registry.allHandles.map { NSStringFromClass(type(of: $0.view)) })
        nativeNames.formUnion(renderer.registry.allHandles.compactMap { $0.window.map { NSStringFromClass(type(of: $0)) } })
        // Native views are there to be named (a Toggle is an NSButton subclass since PX-070-G04).
        let views = renderer.registry.allHandles.map(\.view)
        try #require(views.contains { $0 is NSButton } && views.contains { $0 is NSScrollView }, "native classes: \(nativeNames)")
        let named = nativeNames.filter { report.contains($0) }
        #expect(named.isEmpty, "the report names native classes \(named)")
        #expect(report.range(of: #"\bNS[A-Z][A-Za-z]+"#, options: .regularExpression) == nil, "an NS* type in the report")
        #expect(report.range(of: #"0x[0-9a-fA-F]{6,}"#, options: .regularExpression) == nil, "a pointer in the report")
        let reachable = try SemanticInspectionReport.reachableObjects(from: tree)
        #expect(reachable.nsObjects.isEmpty, "NSObjects reachable from the snapshot: \(reachable.nsObjects)")
    }

    func closeWindows() {
        for handle in renderer.registry.allHandles {
            handle.window?.orderOut(nil)
            handle.window?.close()
        }
    }
}

/// The developer-only semantic inspection output (PX-026 acceptance 5): one line per node with
/// its semantic ID, role, label, text, value, non-default state, advertised standard events and
/// server-advertised action names. It reads only the T35 snapshot, so it cannot name a view.
enum SemanticInspectionReport {
    static func render(_ tree: SemanticTreeSnapshot, under root: NodeId? = nil) -> String {
        var nodes = tree.nodes
        if let root {
            var subtree: [SemanticNodeSnapshot] = []
            func visit(_ id: NodeId) {
                guard let node = tree.node(id) else { return }
                subtree.append(node)
                node.childIDs.forEach(visit)
            }
            visit(root)
            nodes = subtree
        }
        let baseDepth = nodes.first?.depth ?? 1
        var lines = ["# Semantic inspection (developer-only test output, D1 §22.9): epoch \(tree.epoch.rawValue), "
            + "revision \(tree.revision.value), \(nodes.count) of \(tree.nodes.count) nodes"]
        for node in nodes {
            lines.append(String(repeating: "  ", count: max(0, node.depth - baseDepth)) + line(node))
        }
        return lines.joined(separator: "\n") + "\n"
    }

    static func line(_ node: SemanticNodeSnapshot) -> String {
        var parts = ["#\(node.id.value)", node.role.standardName ?? node.role.description]
        if let label = node.label { parts.append("label=\(quote(label))") }
        if let text = node.text { parts.append("text=\(quote(text))") }
        if let value = node.value { parts.append("value=\(quote(value.description))") }
        if let description = node.accessibleDescription { parts.append("description=\(quote(description))") }
        if !node.state.enabled { parts.append("disabled") }
        if node.state.selected { parts.append("selected") }
        if node.state.busy { parts.append("busy") }
        if node.state.readOnly { parts.append("read-only") }
        if let visibility = node.state.visibility, visibility != .visibilityVisible {
            parts.append("visibility=\(visibility.standardValueName ?? visibility.description)")
        }
        if !node.supportedEventTypes.isEmpty {
            parts.append("events=[" + node.supportedEventTypes.map { $0.standardEventName ?? $0.description }.joined(separator: ",") + "]")
        }
        if !node.actions.isEmpty { parts.append("actions=[" + node.actions.map(quote).joined(separator: ",") + "]") }
        if let actionKey = node.actionKey { parts.append("action_key=\(quote(actionKey))") }
        if let shortcut = node.shortcut { parts.append("shortcut=\(shortcut)") }
        if !node.childIDs.isEmpty { parts.append("children=\(node.childIDs.count)") }
        return parts.joined(separator: " ")
    }

    static func quote(_ text: String) -> String {
        "\"" + text.replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
            .replacingOccurrences(of: "\n", with: "\\n") + "\""
    }

    /// Every class instance reachable from `root` by reflection, and which of them are NSObjects.
    /// The walk is bounded; reaching the bound fails rather than passing on a partial walk.
    static func reachableObjects(from root: Any, limit: Int = 500_000) throws -> (classes: Set<String>, nsObjects: [String]) {
        var classes = Set<String>(), nsObjects: [String] = []
        var stack: [Any] = [root]
        var visited = 0
        while let value = stack.popLast() {
            visited += 1
            try #require(visited <= limit, "the reflection walk passed \(limit) values")
            let dynamicType = type(of: value)
            if let objectType = dynamicType as? AnyClass {
                classes.insert(String(reflecting: objectType))
                if objectType is NSObject.Type { nsObjects.append(NSStringFromClass(objectType)) }
            }
            stack.append(contentsOf: Mirror(reflecting: value).children.map(\.value))
        }
        return (classes, nsObjects)
    }

    /// Writes the report where `PX026_EVIDENCE_DIR` names a directory.
    static func write(_ text: String, name: String) throws {
        guard let directory = ProcessInfo.processInfo.environment["PX026_EVIDENCE_DIR"] else { return }
        let url = URL(fileURLWithPath: directory)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        try text.write(to: url.appendingPathComponent("\(name).txt"), atomically: true, encoding: .utf8)
    }
}

/// A pass-through transport that also decodes every `Event` the client sends, with its logical
/// class, and every `ServerEventAck` it receives. Chunks and acknowledgements are forwarded
/// unchanged, so flow control stays the inner transport's own.
fileprivate final class AutomationWireTap: Transport, @unchecked Sendable {
    struct SentEvent: Sendable {
        let wire: SRUIEvent
        let logicalClass: LogicalChannelClass
    }

    private let inner: any Transport
    private let lock = NSLock()
    private var sent: [SentEvent] = []
    private var acks: [SRUIServerEventAck] = []
    private var received: [(bytes: Int, at: Date)] = []
    private var pending = Data()
    private var holding = false
    private var held: [Data] = []
    private var heldContinuation: AsyncThrowingStream<Data, Error>.Continuation?

    init(inner: any Transport) {
        self.inner = inner
    }

    var events: [SentEvent] { lock.withLock { sent } }

    /// Every transaction frame the server sent, with its size and arrival (PX-073-G01).
    var inboundTransactions: [(bytes: Int, at: Date)] { lock.withLock { received } }

    func acknowledgement(settling seq: UInt64) -> SRUIServerEventAck? {
        lock.withLock { acks.first { $0.settledEventSeq == seq } }
    }

    /// The frame without its per-event identity (`event_seq`, `event_id`) and observed revision.
    static func shape(of event: SRUIEvent) -> SRUIEvent {
        var shape = event
        shape.eventSeq = 0
        shape.eventID = Data()
        shape.observedRevision = 0
        shape.arguments = shape.arguments.map { argument in
            var property = argument
            property.clearValue()
            return property
        }
        return shape
    }

    /// The acknowledgement without the identity and revision of the event it settles.
    static func shape(of ack: SRUIServerEventAck) -> SRUIServerEventAck {
        var shape = ack
        shape.eventID = Data()
        shape.lastProcessedEventSeq = 0
        shape.settledEventSeq = 0
        shape.revisionAfterEffect = 0
        return shape
    }

    static func wireType(_ type: TypeRef) -> Srui_Protocol_TypeRef {
        var wire = Srui_Protocol_TypeRef()
        wire.namespaceID = type.namespaceID
        wire.localID = type.localID
        return wire
    }

    func send(data: Data, logicalClass: LogicalChannelClass) async throws {
        try await inner.send(data: data, logicalClass: logicalClass)
        guard let message = try? decodeFramedMessage(from: data), case .event(let wire) = message.msg else { return }
        lock.withLock { sent.append(SentEvent(wire: wire, logicalClass: logicalClass)) }
    }

    func receiveStream() -> AsyncThrowingStream<Data, Error> {
        let inner = self.inner
        return AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    for try await chunk in inner.receiveStream() {
                        self.observe(chunk)
                        self.deliver(chunk, to: continuation)
                    }
                    self.releaseInbound()
                    continuation.finish()
                } catch {
                    self.releaseInbound()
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

    /// Holds every inbound chunk from the client while still decoding it here, so a test can see a
    /// `ServerEventAck` on the wire before the client has applied it. `releaseInbound` delivers the
    /// held chunks in order; the stream's end also releases them, and so does fixture teardown.
    func holdInbound() {
        lock.withLock { holding = true }
    }

    func releaseInbound() {
        lock.withLock {
            holding = false
            if let continuation = heldContinuation {
                for chunk in held { continuation.yield(chunk) }
            }
            held.removeAll()
        }
    }

    private func deliver(_ chunk: Data, to continuation: AsyncThrowingStream<Data, Error>.Continuation) {
        lock.withLock {
            heldContinuation = continuation
            if holding {
                held.append(chunk)
            } else {
                continuation.yield(chunk)
            }
        }
    }

    private func observe(_ chunk: Data) {
        lock.lock()
        defer { lock.unlock() }
        pending.append(chunk)
        while let prefix = Self.lengthPrefix(pending), pending.count >= prefix.header + prefix.length {
            let base = pending.startIndex
            let payload = pending.subdata(in: (base + prefix.header)..<(base + prefix.header + prefix.length))
            pending = pending.subdata(in: (base + prefix.header + prefix.length)..<pending.endIndex)
            if let message = try? SRUIMessage(serializedBytes: payload) {
                switch message.msg {
                case .serverEventAck(let ack): acks.append(ack)
                case .transaction: received.append((prefix.header + prefix.length, Date()))
                default: break
                }
            }
        }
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

/// This test process's own sockets as lsof reports them, and which of them listen: a TCP socket
/// in LISTEN, a bound UDP socket, or a unix socket bound to a path rather than connected (`->`).
/// lsof's field output (`-F`) is parsed, one record per file descriptor, so no column can shift.
fileprivate enum AutomationEndpoints {
    struct Listing: Sendable {
        let listeners: Set<String>
        let sockets: [String]
        var socketCount: Int { sockets.count }
        var raw: String { sockets.joined(separator: "\n") }
    }

    static func listing() async throws -> Listing {
        let pid = getpid()
        let network = try await lsof(["-nP", "-T", "s", "-F", "ftPnT", "-a", "-p", "\(pid)", "-i"])
        let unix = try await lsof(["-nP", "-F", "ftn", "-a", "-p", "\(pid)", "-U"])
        var records: [[Character: [String]]] = []
        for line in (network + "\n" + unix).split(separator: "\n") {
            guard let tag = line.first else { continue }
            let value = String(line.dropFirst())
            if tag == "p" { continue }
            if tag == "f" { records.append([:]) }
            guard !records.isEmpty else { continue }
            records[records.count - 1][tag, default: []].append(value)
        }
        var listeners = Set<String>(), sockets: [String] = []
        for record in records {
            let fd = record["f"]?.first ?? "?", type = record["t"]?.first ?? ""
            let proto = record["P"]?.first ?? "", name = record["n"]?.first ?? ""
            let states = record["T"] ?? []
            let summary = "\(fd) \(type) \(proto) \(name) \(states.joined(separator: ","))"
            sockets.append(summary)
            let listens = states.contains("ST=LISTEN") || proto == "UDP" || (type == "unix" && name.hasPrefix("/"))
            if listens { listeners.insert(summary) }
        }
        return Listing(listeners: listeners, sockets: sockets)
    }
    /// Positive control: a TCP listener on 127.0.0.1 and a unix listener this test opens, lists
    /// and closes at once, so an empty listing is a finding, not a blind lsof or parser. Test code
    /// only; nothing in the client listens.
    static func expectListingDetectsAControlListener() async throws {
        let tcp = socket(AF_INET, SOCK_STREAM, 0)
        try #require(tcp >= 0)
        defer { Darwin.close(tcp) }
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        address.sin_port = 0
        let tcpBound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(tcp, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
        }
        try #require(tcpBound == 0 && listen(tcp, 1) == 0, "control TCP listener: errno \(errno)")

        let path = "/tmp/px026-\(getpid())-\(UInt32.random(in: 0...UInt32.max)).sock"
        let unix = socket(AF_UNIX, SOCK_STREAM, 0)
        try #require(unix >= 0)
        defer {
            Darwin.close(unix)
            unlink(path)
        }
        var unixAddress = sockaddr_un()
        unixAddress.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &unixAddress.sun_path) { buffer in
            for (index, byte) in path.utf8.enumerated() where index < buffer.count - 1 { buffer[index] = byte }
        }
        unixAddress.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        let unixBound = withUnsafePointer(to: &unixAddress) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(unix, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        try #require(unixBound == 0 && listen(unix, 1) == 0, "control unix listener: errno \(errno)")

        let control = try await listing()
        print("PX-026 lsof positive control: \(control.listeners.sorted())")
        #expect(control.listeners.contains { $0.contains("TCP 127.0.0.1:") && $0.contains("ST=LISTEN") },
                "the control TCP listener is listed: \(control.raw)")
        #expect(control.listeners.contains { $0.contains(path) }, "the control unix listener is listed: \(control.raw)")
    }

    /// Runs lsof with its output in a file (no pipe to fill) and waits through its termination
    /// handler, never `waitUntilExit()`. Exit 1 only means nothing matched.
    private static func lsof(_ arguments: [String]) async throws -> String {
        let output = FileManager.default.temporaryDirectory
            .appendingPathComponent("px026-lsof-\(UUID().uuidString).txt")
        guard FileManager.default.createFile(atPath: output.path, contents: nil) else {
            throw CocoaError(.fileWriteUnknown)
        }
        defer { try? FileManager.default.removeItem(at: output) }
        let handle = try FileHandle(forWritingTo: output)
        defer { try? handle.close() }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/sbin/lsof")
        process.arguments = arguments
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = handle
        process.standardError = FileHandle.nullDevice
        let status: Int32 = try await withCheckedThrowingContinuation { continuation in
            process.terminationHandler = { continuation.resume(returning: $0.terminationStatus) }
            do {
                try process.run()
            } catch {
                process.terminationHandler = nil
                continuation.resume(throwing: error)
            }
        }
        try #require(status == 0 || status == 1, "lsof \(arguments) exited \(status)")
        return try String(contentsOf: output, encoding: .utf8)
    }
}

fileprivate final class AutomationErrorRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var recorded: [SemanticAutomationError] = []

    func record(_ error: SemanticAutomationError) {
        lock.withLock { recorded.append(error) }
    }

    func errors() -> [SemanticAutomationError] {
        lock.withLock { recorded }
    }
}

fileprivate struct AutomationUnchecked<Value>: @unchecked Sendable {
    let value: Value
    init(_ value: Value) { self.value = value }
}

/// Runs `body` on a dedicated thread: fixture teardown waits for processes, which must never
/// block the main actor or a cooperative-pool thread.
fileprivate func onAutomationThread(_ body: @escaping @Sendable () -> Void) async {
    await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
        Thread {
            body()
            continuation.resume()
        }.start()
    }
}

/// PX-073-G01's visual evidence, written only when `PX073G01_EVIDENCE_DIR` names a directory: the
/// client window alone, rendered by AppKit's own drawing of its frame view (a `swift test` host
/// never flushes its windows to the window server; see PX-008's `WindowEvidence`). Screenshots
/// are illustrations, not conformance criteria (D1 §32).
@MainActor
fileprivate enum DashboardEvidence {
    static var directory: URL? {
        ProcessInfo.processInfo.environment["PX073G01_EVIDENCE_DIR"].map { URL(fileURLWithPath: $0) }
    }

    static func write(_ text: String, name: String) throws {
        guard let directory else { return }
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try text.write(to: directory.appendingPathComponent("\(name).txt"), atomically: true, encoding: .utf8)
    }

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
        // The same window through AppKit's PDF drawing path, which draws views a cached
        // bitmap of their layers can leave blank (table views among them).
        var pdfNote = ""
        let pdf = frameView.dataWithPDF(inside: frameView.bounds)
        if let image = NSImage(data: pdf), let tiff = image.tiffRepresentation,
           let rendered = NSBitmapImageRep(data: tiff),
           let pdfPNG = rendered.representation(using: .png, properties: [:]) {
            let pdfURL = directory.appendingPathComponent("\(name)-pdf.png")
            try pdfPNG.write(to: pdfURL)
            pdfNote = "; \(pdfURL.path) (\(pdfPNG.count) B)"
        }
        return "\(url.path) (\(bitmap.pixelsWide)x\(bitmap.pixelsHigh) px, \(png.count) B)\(pdfNote)"
    }
}
