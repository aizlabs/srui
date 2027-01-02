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
import Collections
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
            var nativeRevisions: [Int: UInt64] = [:]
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
                    // What the button showed, which the replica can be ahead of (§12.2).
                    nativeRevisions[origins.count] = client.controller.nativeRenderedRevisionForTesting.value
                    NativeActivation.click(pauseButton)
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
                if let rendered = nativeRevisions[index] {
                    #expect(event.wire.observedRevision == rendered, "native observed_revision")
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

    /// PX-091: the Live/History view is standard controls and a standard table, so a client that
    /// does not offer the metrics profile (a base client for it, §11.1) uses it exactly as a
    /// capable one does.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func historyViewWorksForAClientWithoutTheMetricsProfile() async throws {
        try await Self.withAutomationExplorer(
            arguments: ["--fake-source", "--process-history", "60", "--refresh-interval-ms", "250"],
            clientCapabilities: [Profile.standardWidgetsV1, Profile.terminalV1]
        ) { client in
            try await Self.exerciseHistoryView(client, actions: false, evidence: "px091-history-view-base-client")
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

        // The view is the shell's (without `--dashboard`): the dashboard's window records the
        // processes its user starts instead (PX-073-G20, `exerciseRecording`).

        // Live: located semantically, Live chosen, History usable, nothing recorded shown.
        let live = try client.locate(role: .button, label: "Live")
        let history = try client.locate(role: .button, label: "History")
        #expect(live.id == Self.historyLiveID && history.id == Self.historyShowID)
        #expect(!live.node.state.enabled && history.node.state.enabled)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Live") {
            status().hasPrefix("Showing: Live · ") && Self.modeControlsShow(client, history: false)
        }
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
                && Self.modeControlsShow(client, history: true)
        }
        let shownAt = status()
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
                && Self.modeControlsShow(client, history: false)
        }
        if actions {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Prepare back in Live") {
                (registry.view(for: Self.historyPrepareID) as? NSButton)?.isEnabled == true
            }
        }
        print("PX-091 \(evidence): shown=\(shownAt) | earlier=\(earlierAt) | row=\(row.cells) | live=\(status())")
    }

    /// Whether the shell's two buttons say that History (or Live) is chosen: the chosen one is
    /// disabled.
    @MainActor
    fileprivate static func modeControlsShow(_ client: AutomationClient, history: Bool) -> Bool {
        let registry = client.renderer.registry
        return (registry.view(for: historyLiveID) as? NSButton)?.isEnabled == history
            && (registry.view(for: historyShowID) as? NSButton)?.isEnabled == !history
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
    /// comparison.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func historyComparisonWorksForAClientWithoutTheMetricsProfile() async throws {
        try await Self.withAutomationExplorer(
            arguments: ["--fake-source", "--process-history", "60", "--refresh-interval-ms", "250"],
            clientCapabilities: [Profile.standardWidgetsV1, Profile.terminalV1]
        ) { client in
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

    // PX-073-G01: the dashboard's node identities (apps/srtop/src/dashboard.rs). The cards' graphs
    // and the inspector's CPU history graph keep the ids PX-073-G01 gave them. PX-073-G16's window
    // (apps/srtop/src/window.rs) retired the stacked Split (150), its two panes and the per-panel
    // Compact/Expand buttons, and added the nodes named `window…` below.
    fileprivate static let dashboardCPUPanelID = NodeId(156)
    fileprivate static let dashboardCPUGraphID = NodeId(160)
    fileprivate static let dashboardMemoryGraphID = NodeId(166)
    fileprivate static let dashboardDiskGraphID = NodeId(172)
    fileprivate static let dashboardNetworkGraphID = NodeId(178)
    fileprivate static let dashboardDrillGraphID = NodeId(180)
    /// The four cards' graphs, in default order, each with the aggregate series it always records
    /// and the ones it records only while the host has them. The Memory card has a Swap series
    /// only while swap is configured (PX-073-G15: without swap the card is one headline over one
    /// area scaled to the host's memory; the fixtures state no swap, a Linux box may).
    fileprivate static let dashboardCardGraphs: [(id: NodeId, series: [String], whenConfigured: [String])] = [
        (NodeId(160), ["CPU busy"], []), (NodeId(166), ["Used"], ["Swap"]),
        (NodeId(172), ["Read", "Written"], []), (NodeId(178), ["In", "Out"], []),
    ]
    fileprivate static let windowHistoryCaptionID = NodeId(281)

    /// One device page (`window::device_page` in apps/srtop/src/window.rs): its tab page, its
    /// side-by-side Split, its table, its inspector's lines, the graph that shows the selected
    /// device's two series, the card that keeps the host's aggregates, and the View menu's command
    /// that shows the page with its shortcut (`chrome::MV_DISKS`, `MV_NETWORK`: before PX-073-G14
    /// the shortcut was the table's own and moved focus to it).
    fileprivate struct DevicePage {
        let name: String
        let page: NodeId
        let split: NodeId
        let table: NodeId
        /// The inspector's title: the selected device's name, or that none is selected.
        let nameLine: NodeId
        /// The one line under the title (PX-073-G15): what the device is and whether it is
        /// counted in the host total (`Disk · counted in the host total`).
        let subtitle: NodeId
        /// The Column of label and value rows, each a Row of a label and a value, and the labels.
        let fields: NodeId
        let fieldLabels: [String]
        /// The Activity group: its heading and the graph.
        let activity: NodeId
        /// The lines the shell's inspector states the same facts in (kind, identity, totals, rate
        /// baseline, current rates). They stay in the tree with their texts, parked and never
        /// shown (PX-073-G15): the rows above are what a reader sees.
        let parked: [NodeId]
        /// The summary Text at the right of the tab strip's line, and the page's first Row that
        /// holds it.
        let summaryRow: NodeId
        let summary: NodeId
        let graph: NodeId
        let card: NodeId
        /// The labels of the selected device's two series. The device is each series' subject:
        /// the label no longer names it (PX-073-G15), so the card's and the inspector's are alike.
        let seriesLabels: [String]
        let menuItem: NodeId
        let key: String
        let keyCode: UInt16
        let shortcut: String

        var identityLine: NodeId { parked[1] }
    }

    fileprivate static let devicePages = [
        DevicePage(
            name: "Disks", page: NodeId(262), split: NodeId(284), table: NodeId(143),
            nameLine: NodeId(287), subtitle: NodeId(526), fields: NodeId(527),
            fieldLabels: ["Device", "Sequence", "WWID", "Read total", "Written total", "Measured"], activity: NodeId(292),
            parked: [288, 289, 290, 291, 294].map { NodeId($0) }, summaryRow: NodeId(524), summary: NodeId(283),
            graph: NodeId(295), card: NodeId(172),
            seriesLabels: ["Read", "Written"], menuItem: NodeId(410), key: "i", keyCode: 34, shortcut: "⌥⌘I"),
        DevicePage(
            name: "Network", page: NodeId(263), split: NodeId(298), table: NodeId(148),
            nameLine: NodeId(301), subtitle: NodeId(546), fields: NodeId(547),
            fieldLabels: ["Index", "Link", "Received total", "Sent total", "Measured"], activity: NodeId(306),
            parked: [302, 303, 304, 305, 308].map { NodeId($0) }, summaryRow: NodeId(525), summary: NodeId(297),
            graph: NodeId(309), card: NodeId(178),
            seriesLabels: ["In", "Out"], menuItem: NodeId(411), key: "n", keyCode: 45, shortcut: "⌥⌘N"),
    ]

    /// The rows of `page`'s inspector as a reader sees them: each row's label and value Texts, in
    /// order, read from the tree (`fields` is a Column of Rows of a label and a value).
    @MainActor
    fileprivate static func deviceFields(_ tree: SemanticTreeSnapshot, _ page: DevicePage) -> [(row: NodeId, label: NodeId, value: NodeId, name: String, text: String)] {
        (tree.node(page.fields)?.childIDs ?? []).compactMap { row in
            guard let cells = tree.node(row)?.childIDs, cells.count == 2 else { return nil }
            return (row, cells[0], cells[1], tree.node(cells[0])?.text ?? "", tree.node(cells[1])?.text ?? "")
        }
    }

    /// Whether `page`'s inspector shows `name`: its title names it, its subtitle says what it is,
    /// and every row has its label and a value. (The shell's identity line is still stated, parked.)
    @MainActor
    fileprivate static func deviceInspectorShows(_ client: AutomationClient, _ tree: SemanticTreeSnapshot, _ page: DevicePage, _ name: String) -> Bool {
        let registry = client.renderer.registry
        let fields = deviceFields(tree, page)
        return tree.node(page.nameLine)?.text == name && !(tree.node(page.subtitle)?.text ?? "").isEmpty
            && fields.map(\.name) == page.fieldLabels && fields.allSatisfy { !$0.text.isEmpty }
            && (tree.node(page.identityLine)?.text ?? "").hasPrefix("Identity: ")
            && [page.subtitle, page.fields, page.activity].allSatisfy { registry.view(for: $0)?.isHidden == false }
    }

    /// Shows `page` of the window's pages (PX-073-G16) as a click on its tab does: the strip's
    /// segment is selected and its action sent. It returns once the page is shown and the server
    /// has recorded it, so the one `SELECTION_CHANGED` the click sends is on the wire and a caller
    /// may count the events that follow. Without `--dashboard` srtop publishes no pages and this
    /// does nothing.
    @MainActor
    fileprivate static func showPage(_ client: AutomationClient, _ page: NodeId) async throws {
        let registry = client.renderer.registry
        guard let tabs = registry.view(for: Self.windowPagesID) as? SemanticTabsView, tabs.shownPageID != page else { return }
        let index = try #require(tabs.tabPageIDs.firstIndex(of: page), "page #\(page.value) has a tab")
        tabs.strip.selectedSegment = index
        _ = tabs.strip.sendAction(tabs.strip.action, to: tabs.strip.target)
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "page #\(page.value) shown") {
            (registry.view(for: Self.windowPagesID) as? SemanticTabsView)?.shownPageID == page
                && client.applier.currentSnapshot.store.getNode(Self.windowPagesID)?.properties[.value] == .itemID(ItemId(page.value))
        }
    }

    /// Selects row `row` of `page`'s table natively (`NSTableView.selectRowIndexes`, which is what a
    /// click does: the semantic `select` does not move the native highlight) and waits until the
    /// page's inspector names that device and states its identity. Returns the device's name.
    @MainActor
    fileprivate static func selectDevice(_ client: AutomationClient, _ page: DevicePage, row: Int) async throws -> String {
        let inspector = try #require(client.inspector, "make the inspector first")
        let native = try #require(
            (client.renderer.registry.view(for: page.table) as? NSScrollView)?.documentView as? NSTableView,
            "\(page.name): a native table")
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(page.name): row \(row)") {
            native.numberOfRows > row && ((try? client.semanticRows(of: page.table)) ?? []).count > row
        }
        let name = try #require(try client.semanticRows(of: page.table)[row].cells.first, "\(page.name): row \(row) names a device")
        native.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the \(page.name) inspector names \(name)") {
            Self.deviceInspectorShows(client, inspector.snapshot(), page, name)
        }
        return name
    }

    /// PX-073-G01, in PX-073-G16's window: the dashboard renders natively in the unchanged generic
    /// client (the client offers the metrics profile, so every graph is a native
    /// `MetricsGraphView`; the pages are one `Tabs` whose Processes, Disks and Network pages are
    /// each one side-by-side `NSSplitView` of a table and its inspector), every card records its
    /// aggregates with no button to expand it, the process history's two graphs follow the
    /// selected process, and resizing the window or moving a page's divider sends no event at all
    /// while the server's sample traffic goes on at the sampling cadence. Also records whether a
    /// labelled `Column` (a card) is exposed as a native accessibility group (dashboard.md §5).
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

    /// PX-070-G03, on PX-073-G16's pages: every line and graph a page's Split holds is reachable
    /// inside its pane (`SplitPaneReach`: inside the pane, wrapped to it, or in a document that
    /// scrolls sideways) in a compact (760 x 560), a wide (1500 x 1100) and a full (1728 x 1084)
    /// window, on each page in turn: Processes (the table, and the inspector with a process
    /// inspected and its Tag and Terminate… buttons) and Disks and Network (the device table, and
    /// the inspector with a device selected). The cards are in no Split;
    /// `windowRegionsMatchTheApprovedLayoutAtBothSizes` checks that nothing of them is cut. The
    /// shell's command rows and status lines are in no pane any more: their commands are in the
    /// toolbar, the menus and the sheets (PX-073-G14), and the action status line is in the
    /// Terminate sheet, whose width `windowCommandsAreInTheToolbarTheMenusAndTheSheets` checks.
    /// Before PX-070-G03 a pane's content kept its widest line's width and the pane cut it off
    /// (PX-073-G02's `clippingCheck` measurement).
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardPaneContentFollowsThePaneWidth() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "60", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.windowPagesID, Self.windowProcessSplitID, Self.dashboardCPUGraphID)
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            let table = try #require(inspector.findAll(role: .table, label: "Processes").first)
            let row = try #require(try client.semanticRows(of: table.id).last)
            _ = try await table.select(row.itemID)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the inspector and the history caption") {
                let tree = inspector.snapshot()
                return (tree.node(NodeId(56))?.text ?? "").hasPrefix("Selected process: PID ")
                    && (tree.node(Self.windowHistoryCaptionID)?.text ?? "") == "Live: not recorded."
            }
            // A device selected on each device page, so its inspector holds its lines and series.
            for page in Self.devicePages {
                try await Self.showPage(client, page.page)
                _ = try await Self.selectDevice(client, page, row: 0)
            }
            // Each page's Split, its panes, and the nodes a reader of that page reads (the
            // Processes page's are the ones PX-073-G02's `clippingCheck` reads there).
            var pages: [(name: String, page: NodeId, split: NodeId, panes: Int, nodes: [(String, UInt64)])] = [
                ("processes", Self.windowProcessesPageID, Self.windowProcessSplitID, 2, [
                    ("inspector title", 487), ("inspector subtitle", 488), ("inspector rows", 489),
                    ("history caption", 281), ("Start Recording", 621), ("inspector Tag", 79), ("inspector Terminate…", 328),
                    ("CPU history graph", 180), ("resident memory history graph", 329), ("process table", 5),
                ]),
            ]
            for page in Self.devicePages {
                // The inspector's shown lines (PX-073-G15): its title, its subtitle and each row's
                // label and value. The shell's lines are parked and in no pane.
                let fields = Self.deviceFields(inspector.snapshot(), page)
                #expect(fields.map(\.name) == page.fieldLabels, "\(page.name): rows \(fields.map(\.name))")
                pages.append((page.name.lowercased(), page.page, page.split, 2,
                              [("\(page.name) table", page.table.value), ("\(page.name) activity graph", page.graph.value),
                               ("\(page.name) name", page.nameLine.value), ("\(page.name) subtitle", page.subtitle.value)]
                                + fields.flatMap { [("\(page.name) \($0.name) label", $0.label.value), ("\(page.name) \($0.name) value", $0.value.value)] }))
                for parked in page.parked {
                    #expect(registry.view(for: parked)?.isHiddenOrHasHiddenAncestor != false, "\(page.name): the shell's line #\(parked.value) is not shown")
                }
            }
            var report: [String] = []
            for (name, size) in [("compact", NSSize(width: 760, height: 560)), ("wide", NSSize(width: 1500, height: 1100)), ("full", NSSize(width: 1728, height: 1084))] {
                var mounted = 0
                for page in pages {
                    try await Self.showPage(client, page.page)
                    let split = try #require(registry.view(for: page.split) as? SemanticSplitView, "#\(page.split.value) is a native split")
                    Self.resizeDashboardWindow(window, split: split, to: size)
                    try await Task.sleep(for: .milliseconds(300))
                    let (checked, clipped) = SplitPaneReach.check(
                        split: split, nodes: page.nodes.map { (name: $0.0, view: registry.view(for: NodeId($0.1))) })
                    // PX-070-G04: no mounted node's view reaches past its pane sideways (a row, a
                    // status line, a caption), and the panes do not overlap.
                    let past = Self.nodesPastTheirPane(registry: registry, split: split)
                    mounted += past.checked
                    let paneFrames = split.arrangedSubviews.map(\.frame)
                    let panes = paneFrames.map { "\(Int($0.width))x\(Int($0.height))" }
                    let line = "\(name) \(page.name): window \(Int(window.frame.width))x\(Int(window.frame.height)), panes \(panes); "
                        + "checked \(checked) nodes; clipped: \(clipped.isEmpty ? "none" : clipped.joined(separator: "; ")); "
                        + "nodes past their pane: \(past.outside.isEmpty ? "none" : past.outside.joined(separator: "; ")) of \(past.checked)"
                    report.append(line)
                    print("PX-070-G03 split clipping: \(line)")
                    // Every node listed for the page is shown in one of its panes.
                    #expect(checked == page.nodes.count, "\(line)")
                    #expect(clipped.isEmpty, "\(line)")
                    #expect(past.outside.isEmpty, "\(line)")
                    #expect(paneFrames.count == page.panes, "\(line)")
                    if paneFrames.count == 2 {
                        // Side by side: the panes share no width.
                        #expect(paneFrames[0].intersection(paneFrames[1]).width < 0.5, "\(line)")
                    }
                    if let note = try DashboardEvidence.capture(window, name: "px070g03-\(name)-\(page.name)") {
                        print("PX-070-G03 window image (\(name), \(page.name)): \(note)")
                    }
                }
                // The three pages' panes hold their tables and their inspectors' lines, graphs and
                // buttons. (Before PX-073-G14 a fourth page held the shell's command rows, about a
                // hundred more nodes; those are in no pane now.)
                #expect(mounted >= 30, "\(name): \(mounted) mounted nodes checked against their panes")
            }
            try DashboardEvidence.write(report.joined(separator: "\n") + "\n", name: "px070g03-split-clipping")
        }
    }

    @MainActor
    fileprivate static func exerciseDashboard(_ client: AutomationClient, evidence: String) async throws {
        try await client.waitUntilReady(NodeId(5), Self.windowPagesID, Self.windowProcessSplitID, Self.dashboardCPUGraphID)
        let inspector = client.controller.makeSemanticInspector()
        client.inspector = inspector
        let registry = client.renderer.registry
        let window = try #require(registry.allHandles.compactMap(\.window).first)
        // The pages are one Tabs; Processes, shown first, and Disks and Network are each one
        // side-by-side split of a table and its inspector. Native graphs because the client offers
        // the profile.
        // In Live, with no alert rules and no explanations, the tabs are those three: History,
        // Alerts and Explanations have a tab only when chosen or installed, and the page that
        // holds the shell's own command rows never has one (PX-073-G14).
        let tabs = try #require(registry.view(for: Self.windowPagesID) as? SemanticTabsView)
        #expect(tabs.tabPageIDs == [Self.windowProcessesPageID, Self.windowDisksPageID, Self.windowNetworkPageID, Self.recordedPageID])
        #expect(tabs.shownPageID == Self.windowProcessesPageID, "Processes is shown first")
        let split = try #require(registry.view(for: Self.windowProcessSplitID) as? SemanticSplitView)
        Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: 1100))
        for id in [Self.windowProcessSplitID] + Self.devicePages.map(\.split) {
            let pageSplit = try #require(registry.view(for: id) as? SemanticSplitView, "#\(id.value) is a native split")
            #expect(pageSplit.isVertical, "#\(id.value) is side by side: one vertical divider")
            #expect(pageSplit.arrangedSubviews.count == 2, "#\(id.value): a table and its inspector")
        }
        let cardGraphs = Self.dashboardCardGraphs.map(\.id)
        let historyGraphs = [Self.dashboardDrillGraphID, Self.windowDriveResidentGraphID]
        for graph in cardGraphs + historyGraphs + Self.devicePages.map(\.graph) {
            #expect(registry.view(for: graph) is MetricsGraphView, "#\(graph.value) is drawn natively")
        }
        // Accessibility grouping of a labelled card column (dashboard.md §5).
        let panel = try #require(registry.view(for: Self.dashboardCPUPanelID))
        let grouping = "CPU card column: isAccessibilityElement=\(panel.isAccessibilityElement()) "
            + "role=\(panel.accessibilityRole()?.rawValue ?? "nil") label=\(panel.accessibilityLabel() ?? "nil")"
        print("PX-073-G01 accessibility grouping: \(grouping)")
        // PX-073-G04: the labelled card column is a native accessibility group.
        #expect(panel.isAccessibilityElement(), "\(grouping)")
        #expect(panel.accessibilityRole() == .group, "\(grouping)")
        #expect(panel.accessibilityLabel() == "CPU", "\(grouping)")

        // Select a process: the history graphs follow the inspector's target.
        let table = try #require(inspector.findAll(role: .table, label: "Processes").first)
        let rows = try client.semanticRows(of: table.id)
        let wanted = ProcessInfo.processInfo.environment["PX073G01_SELECT_PID"] ?? "4102"
        let row = try #require(rows.first { $0.cells.first == wanted } ?? rows.last, "a row: \(rows.count)")
        _ = try await table.select(row.itemID)
        @MainActor func series(_ graph: NodeId) -> [(label: String, samples: Int)] {
            ((registry.view(for: graph) as? MetricsGraphView)?.snapshot?.series ?? []).map { ($0.label, $0.samples.count) }
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "history samples in both graphs") {
            historyGraphs.allSatisfy { graph in series(graph).contains { $0.samples > 0 } }
        }
        // PX-073-G16: the history is two graphs, CPU and resident memory, each of one series on
        // one value axis, and both say the same of the process they show.
        for graph in historyGraphs {
            let snapshot = try #require((registry.view(for: graph) as? MetricsGraphView)?.snapshot)
            #expect(snapshot.series.count == 1 && snapshot.secondaryAxis == nil, "#\(graph.value): one series, one value axis")
        }
        let historyTree = inspector.snapshot()
        let historySummaries = historyGraphs.map { historyTree.node($0)?.valueDescription ?? "" }
        #expect(!historySummaries[0].isEmpty && historySummaries[0] == historySummaries[1],
                "both history graphs carry one value description: \(historySummaries)")
        // Every card records its aggregates with no button to expand it (window-chrome.md D3).
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "every card's graph holds samples of its aggregate series") {
            Self.dashboardCardGraphs.allSatisfy { card in
                let shown = series(card.id)
                let labels = Set(shown.map(\.label))
                return labels.count == shown.count && labels.isSuperset(of: card.series)
                    && labels.subtracting(card.series).isSubset(of: card.whenConfigured) && shown.contains { $0.samples > 0 }
            }
        }
        // At the split's default proportions, the process table, the inspector's History caption
        // and its two graphs are reachable in their panes: inside the visible rect, or after
        // scrolling the inspector to them (verification round 1, B1).
        try Self.expectReachableInProcessPane(client, split: split, window: window, when: "default divider")
        let settledEvents = client.tap.events.count
        try await Task.sleep(for: .seconds(2))
        let before = client.tap.inboundTransactions
        try await Task.sleep(for: .seconds(3))
        let quiet = client.tap.inboundTransactions.dropFirst(before.count)

        // Resize the window and move the page's divider for three seconds.
        let resizingFrom = client.tap.inboundTransactions.count
        let start = Date()
        var step = 0
        while Date().timeIntervalSince(start) < 3 {
            step += 1
            let width = 900 + CGFloat(step % 5) * 120, height = 700 + CGFloat(step % 4) * 100
            window.setFrame(NSRect(x: 0, y: 0, width: width, height: height), display: true)
            // Relative to the split's actual width: the screen may clamp the window.
            split.layoutSubtreeIfNeeded()
            split.setPosition(split.bounds.width * (0.25 + CGFloat(step % 6) * 0.1), ofDividerAt: 0)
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

        // A dragged divider and a divider dragged to the far right, in a tall window (which a
        // small screen clamps; the CI runner's does) and in a short one (650 pt, what the CI
        // runner's screen allowed): positions are relative to the split's actual width, never
        // absolute, so the geometry checked always exists. The inspector never collapses: srtop
        // gives it a least width (240 pt, `INSPECTOR_MIN_WIDTH`) that the split keeps, as it gave
        // the stacked layout's process pane a least height.
        for height in [CGFloat(650), 1250] {
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: height))
            let leaving: CGFloat = 260
            let dragged = max(split.bounds.width * 0.3, split.bounds.width - leaving - split.dividerThickness)
            split.setPosition(split.bounds.width, ofDividerAt: 0)
            split.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(500))
            let kept = try #require(split.arrangedSubviews.last).frame.width
            #expect(kept >= 240 - 0.5, "window \(height) pt: a divider dragged to the far right leaves the inspector \(kept) pt")
            try Self.expectReachableInProcessPane(client, split: split, window: window, when: "window \(Int(height)) pt, divider at the far right")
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
        // Where the window's regions and the Processes page's panes are, for the evidence.
        let regions: [(String, NodeId)] = [
            ("meter line", Self.windowMeterLineID), ("graph band", Self.windowGraphBandID), ("pages", Self.windowPagesID),
            ("process split", Self.windowProcessSplitID), ("process table", NodeId(5)),
            ("inspector", Self.windowProcessInspectorID), ("status bar", Self.windowStatusBarID),
        ]
        let described = regions.map { name, id -> String in
            guard let view = registry.view(for: id) else { return "\(name)=nil" }
            return "\(name)=\(type(of: view)) inWindow=\(view.convert(view.bounds, to: nil)) hidden=\(view.isHiddenOrHasHiddenAncestor)"
        }
        print("PX-073-G01 layout: " + described.joined(separator: " | ") + " panes=\(split.arrangedSubviews.map(\.frame))")
        let tree = inspector.snapshot()
        let summaries = (cardGraphs + historyGraphs)
            .map { "#\($0.value) \(tree.node($0)?.label ?? "?"): \(tree.node($0)?.valueDescription ?? "?")" }
        try DashboardEvidence.write(summaries.joined(separator: "\n") + "\n\(grouping)\n", name: "\(evidence)-summaries")
        print("PX-073-G01 panel summaries (\(evidence)):\n" + summaries.joined(separator: "\n"))
    }

    // PX-073-G03: the graph cards' layout. The device panels' Show series buttons (nodes 202, 203),
    // the per-panel Compact/Expand buttons and the two panel groups (154, 155) are gone (PX-073-G16;
    // window-chrome.md decision D3): the cards are the children of the graph band. Since PX-073-G14
    // the layout is changed from the View menu's Graphs items and the Customize Layout sheet; the
    // shell's own layout buttons (183...200) stay in the tree, never shown, as the state those mirror.
    fileprivate static let hiddenPanelsID = NodeId(201)
    fileprivate static let diskTableID = NodeId(143)
    fileprivate static let networkTableID = NodeId(148)
    /// The cards' columns, in default order (CPU, Memory and swap, Disk, Network).
    fileprivate static let panelColumnIDs: [NodeId] = [156, 162, 168, 174].map { NodeId($0) }
    /// The cards' info buttons, in default order.
    fileprivate static let panelInfoIDs: [NodeId] = [246, 250, 254, 258].map { NodeId($0) }
    /// The Customize Layout sheet (`chrome::CUSTOMIZE`): its Dialog, the choice of what to arrange
    /// (Meters, Graphs, Columns), its list, Move Up, Move Down and Done; and the View menu's
    /// command that opens it.
    fileprivate static let customizeSheetID = NodeId(447)
    fileprivate static let customizeSectionID = NodeId(448)
    fileprivate static let customizeListID = NodeId(449)
    fileprivate static let customizeMoveUpID = NodeId(453)
    fileprivate static let customizeMoveDownID = NodeId(454)
    fileprivate static let customizeDoneID = NodeId(458)
    fileprivate static let chromeMenuCustomizeID = NodeId(408)

    /// A click on choice `index` of a ChoiceGroup: on its segment, or on its radio button where the
    /// client shows the choices as radio buttons.
    @MainActor
    fileprivate static func clickChoice(_ group: SemanticChoiceGroupView, _ index: Int) throws {
        if let segmented = group.segmentedControl {
            clickSegment(segmented, index)
            return
        }
        let radio = try #require(group.radioButtons.dropFirst(index).first, "choice \(index) of \(group.radioButtons.count)")
        radio.state = .on
        NativeActivation.click(radio)
    }

    /// PX-073-G03, in the window of PX-073-G16 and PX-073-G14: the graph cards are configured from
    /// the keyboard and through the accessibility API VoiceOver uses, in the unchanged generic
    /// client, with the controls the window offers for it: the View menu's Graphs items and the
    /// Customize Layout sheet.
    ///
    ///  - ⌥⌘P is the key equivalent of the View menu's Pause Updates item: whatever page is shown, a
    ///    press goes past the window's own shortcut routing to the main menu and sends exactly one
    ///    `ACTIVATE` for that item (node 343); the toolbar's Pause then reads Resume and the menu
    ///    item Resume Updates. The shell's own Pause view button is not shown and has no shortcut.
    ///  - The key-view loop of the content is window-chrome.md §7's: the Graphs button, the cards'
    ///    info buttons, the tab strip, the Find field, Previous, Next and the filter-bar toggle, the
    ///    process table, then the inspector's command line, Tag and Terminate…; no scroll bar, no
    ///    text and no graph is a stop.
    ///  - ⌥⌘I and ⌥⌘N are the key equivalents of Show Disks and Show Network: each sends one
    ///    `ACTIVATE` for its menu item and the server shows the page (the pages' `value`), whose
    ///    device table is then in the key-view loop. The tables themselves carry no shortcut.
    ///  - Every layout control announces its role, its title, its state and whether it is enabled;
    ///    one that would change nothing (Restore Default Graphs in the default layout) is announced
    ///    not enabled, and neither choosing it nor T35 sends anything.
    ///  - In the Customize Layout sheet, opened from the View menu, the Graphs list's first row is
    ///    selected with the arrow key, and Move Down, focused as Tab focuses it, sends one
    ///    `ACTIVATE` that moves the native card. Through T35 (the API an assistive client drives)
    ///    the View menu's Graphs › Memory check item hides the Memory card, into the collapsed
    ///    container, and Restore Default Graphs restores the layout, each with one event.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardPanelsAreConfiguredFromTheKeyboardAndTheAccessibilityAPI() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "60", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await client.waitUntilReady(
                NodeId(5), Self.windowPagesID, Self.windowProcessSplitID, Self.chromeToolbarID, Self.chromeViewMenuID,
                Self.customizeDoneID, NodeId(84)
            )
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let split = try #require(registry.view(for: Self.windowProcessSplitID) as? SemanticSplitView)
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: 1100))
            client.renderer.layoutRenderer.shortcutRouter.isWindowKey = { $0 === window }
            let menuBar = MenuBarSeam(keyWindow: window)
            defer { menuBar.restore() }
            let tabs = try #require(registry.view(for: Self.windowPagesID) as? SemanticTabsView)
            @MainActor func menuItem(_ id: NodeId) throws -> NSMenuItem {
                try #require(registry.handle(for: id)?.menuItem, "#\(id.value) is a native menu item")
            }
            /// One press of an Option-Command key: the window's own shortcut routing does not take
            /// it, the main menu fires it, and exactly one `ACTIVATE` for `node` is sent.
            @MainActor func press(_ key: String, keyCode: UInt16, sends node: NodeId, _ what: String) async throws {
                let sent = client.tap.events.count
                let pressed = try Self.pressKey(key, [.command, .option], keyCode: keyCode, in: window, mainMenu: menuBar.main)
                #expect(!pressed.window, "\(what): the window's own shortcut routing does not take it")
                #expect(pressed.menu, "\(what): the main menu fires it")
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(what): an event") {
                    client.tap.events.count > sent
                }
                try await Task.sleep(for: .milliseconds(200))
                #expect(client.tap.events.count == sent + 1, "\(what) sent \(client.tap.events.count - sent) events")
                #expect(client.tap.events.last?.wire.nodeID == node.value, "\(what): the event names #\(node.value)")
                #expect(client.tap.events.last?.wire.eventType == AutomationWireTap.wireType(.EVENT_ACTIVATE), "\(what)")
            }

            // ⌥⌘P: the key equivalent of View › Pause Updates, on any page. The shell's own Pause
            // view button, which had the shortcut before PX-073-G14, is not shown and has none.
            let pauseItem = try menuItem(Self.chromeMenuPauseID)
            #expect(pauseItem.title == "Pause Updates" && Self.keyEquivalentDisplay(pauseItem) == "⌥⌘P", "\(pauseItem.title)")
            let pauseToolbarItem = try #require(registry.handle(for: Self.chromeToolbarPauseID)?.toolbarItem)
            #expect(pauseToolbarItem.label == "Pause")
            #expect(inspector.snapshot().node(Self.automationPauseID)?.shortcut == nil, "the shell's Pause view carries no shortcut")
            #expect(registry.view(for: Self.automationPauseID)?.isHiddenOrHasHiddenAncestor != false, "the shell's Pause view is not shown")
            for (page, name, paused) in [(Self.windowProcessesPageID, "Processes", true), (Self.windowDisksPageID, "Disks", false)] {
                try await Self.showPage(client, page)
                try await press("p", keyCode: 35, sends: Self.chromeMenuPauseID, "⌥⌘P on the \(name) page")
                try await client.waitForLabel(Self.chromeToolbarPauseID, paused ? "Resume" : "Pause")
                try await client.waitForLabel(Self.chromeMenuPauseID, paused ? "Resume Updates" : "Pause Updates")
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native Pause item and menu item follow") {
                    pauseToolbarItem.label == (paused ? "Resume" : "Pause") && pauseItem.title == (paused ? "Resume Updates" : "Pause Updates")
                }
                print("PX-073-G14 ⌥⌘P on the \(name) page: one ACTIVATE for #\(Self.chromeMenuPauseID.value); toolbar \"\(pauseToolbarItem.label)\", "
                    + "menu item \"\(pauseItem.title)\"")
            }
            try await Self.showPage(client, Self.windowProcessesPageID)
            // With nothing selected the inspector is a title and one caption (PX-073-G15): its
            // command line, Tag and Terminate… are collapsed and in no key-view loop. A process is
            // selected as a click selects it, so the loop is the one §7 describes.
            let processTable = try #require((registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
            #expect([60, 79, 328].allSatisfy { registry.view(for: NodeId($0))?.isHiddenOrHasHiddenAncestor != false },
                    "with nothing selected the command line, Tag and Terminate… are not shown")
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "a process row") { processTable.numberOfRows > 0 }
            processTable.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the selected process's command line, Tag and Terminate…") {
                [60, 79, 328].allSatisfy { registry.view(for: NodeId($0))?.isHiddenOrHasHiddenAncestor == false }
            }
            var sent = client.tap.events.count

            // The key-view loop from the Graphs button around the window, of the views shown.
            @MainActor func nodeID(of view: NSView) -> UInt64? {
                if view === tabs.strip { return Self.windowPagesID.value }
                // The Tabs' own view is no stop: only its strip says where the Tabs comes.
                if view === tabs { return nil }
                return registry.allHandles.first {
                    $0.view === view || ($0.view as? NSScrollView)?.documentView === view
                }?.nodeID.value
            }
            @MainActor func keyViews() throws -> [NSView] {
                // As Tab finds it: the window rebuilds the loop first (`KeyViewLoopWindow`, PX-073-G18).
                window.contentView?.superview?.layoutSubtreeIfNeeded()
                window.recalculateKeyViewLoop()
                let start = try #require(registry.view(for: Self.windowGraphsToggleID))
                var views: [NSView] = [start]
                var visited: Set<ObjectIdentifier> = [ObjectIdentifier(start)]
                var current: NSView = start
                while let next = current.nextKeyView, visited.insert(ObjectIdentifier(next)).inserted {
                    if !next.isHiddenOrHasHiddenAncestor { views.append(next) }
                    current = next
                }
                return views
            }
            @MainActor func keyViewLoop(_ page: String) throws -> [UInt64] {
                var loop: [UInt64] = []
                for view in try keyViews() {
                    if let id = nodeID(of: view), loop.last != id { loop.append(id) }
                }
                print("PX-073-G03 key-view loop from the Graphs button, \(page) page "
                    + "(\(NSApp.isFullKeyboardAccessEnabled ? "full" : "text and lists") keyboard access): \(loop)")
                return loop
            }
            @MainActor func expectOrder(_ expected: [[UInt64]], in loop: [UInt64], _ page: String) throws {
                var positions: [Int] = []
                for id in expected.flatMap({ $0 }) {
                    positions.append(try #require(loop.firstIndex(of: id), "\(page): #\(id) is in the key-view loop: \(loop)"))
                }
                #expect(positions == positions.sorted(), "\(page): key-view order \(positions) in \(loop)")
            }
            /// What Tab stops at (PX-073-G12): with `allControls` what it stops at while keyboard
            /// navigation for all controls is on, every shown control that takes the focus;
            /// without, what it stops at on this Mac, whose setting a test cannot change.
            @MainActor func stops(allControls: Bool) throws -> [UInt64] {
                let views = try keyViews().filter {
                    $0.canBecomeKeyView || (allControls && $0 is NSControl && $0.acceptsFirstResponder)
                }
                #expect(!views.contains { $0 is NSScroller }, "a scroll bar is a tab stop")
                return try views.map { try #require(nodeID(of: $0), "a stop that is no node's: \($0)") }
            }
            /// Exactly these stops, in order, from the Graphs button to the end of the content.
            @MainActor func expectStops(_ expected: [UInt64], _ page: String) throws {
                let all = try stops(allControls: true)
                #expect(all == expected, "\(page): \(all)")
                let here = try stops(allControls: false)
                let full = NSApp.isFullKeyboardAccessEnabled
                #expect(here == (full ? expected : expected.filter { [43, 5, 60, 143, 148].contains($0) }),
                        "\(page), \(full ? "all controls" : "text fields and lists only"): \(here)")
                print("PX-073-G12 tab stops, \(page): all controls \(all); on this Mac (\(full ? "all controls" : "text fields and lists")) \(here)")
            }
            let beforePages = [Self.windowGraphsToggleID.value] + Self.panelInfoIDs.map(\.value) + [Self.windowPagesID.value]
            // The Processes page (window-chrome.md §7). The filter field is a toolbar item now.
            try expectOrder([
                [Self.windowGraphsToggleID.value],  // the Graphs disclosure button
                Self.panelInfoIDs.map(\.value),  // the cards' info buttons, in card order
                [Self.windowPagesID.value],  // the tab strip
                [43, 44, 45, Self.windowFilterBarToggleID.value],  // the Find field, Previous, Next, the filter-bar toggle
                [5],  // the process table
                [79, 328],  // Tag, Terminate…, under the inspector's name
                [60],  // the inspector's command line
                [Self.recordButtonID.value],  // Start Recording, over the graphs
            ], in: try keyViewLoop("Processes"), "Processes")
            // The strip, then what it shows (PX-073-G12). Previous and Next are not enabled while
            // the Find field is empty, and a control that is not enabled is no stop.
            try expectStops(beforePages + [43, Self.windowFilterBarToggleID.value, 5, 79, 328, 60, Self.recordButtonID.value], "Processes")
            // The filter bar shown: its fields and buttons between its toggle and the table.
            let filterToggle = try #require(registry.view(for: Self.windowFilterBarToggleID) as? NSButton)
            Self.clickToggle(filterToggle)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the filter bar shown") {
                registry.view(for: Self.windowFilterBarID)?.isHiddenOrHasHiddenAncestor == false
            }
            let bar = try stops(allControls: true)
            let toggleAt = try #require(bar.firstIndex(of: Self.windowFilterBarToggleID.value)), tableAt = try #require(bar.firstIndex(of: 5))
            #expect(tableAt - toggleAt > 3, "the bar's fields and its buttons: \(bar)")
            for id in bar[(toggleAt + 1)..<tableAt] {
                let view = try #require(registry.view(for: NodeId(id)))
                #expect(view.isDescendant(of: try #require(registry.view(for: Self.windowFilterBarID))), "#\(id) is the filter bar's")
            }
            #expect(bar.filter { !bar[(toggleAt + 1)..<tableAt].contains($0) } == beforePages + [43, Self.windowFilterBarToggleID.value, 5, 79, 328, 60, Self.recordButtonID.value])
            print("PX-073-G12 tab stops, Processes with the filter bar: \(bar)")
            Self.clickToggle(filterToggle)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the filter bar hidden") {
                registry.view(for: Self.windowFilterBarID)?.isHiddenOrHasHiddenAncestor == true
            }
            sent = client.tap.events.count
            // What Tab stops at with macOS Keyboard navigation on is each view of that loop that can
            // become a key view (`nextValidKeyView`): no scroll bar, no text and no graph.
            let stops = try keyViews().filter(\.canBecomeKeyView)
            let textViews = Set(registry.allHandles.filter { $0.nodeType == .text }.map { ObjectIdentifier($0.view) })
            let scrollBarStops = stops.filter { $0 is NSScroller }
            let textStops = stops.filter { textViews.contains(ObjectIdentifier($0)) }
            let graphStops = stops.filter { $0 is MetricsGraphView }
            print("PX-073-G14 tab stops on the Processes page: \(stops.count) (\(stops.compactMap(nodeID(of:)))); scroll bars \(scrollBarStops.count), "
                + "texts \(textStops.compactMap(nodeID(of:))), graphs \(graphStops.compactMap(nodeID(of:)))")
            #expect(scrollBarStops.isEmpty, "a scroll bar is a tab stop")
            #expect(textStops.isEmpty, "texts that are tab stops: \(textStops.compactMap(nodeID(of:)))")
            // No graph is a tab stop (window-chrome.md §7, §10 check 6; PX-073-G15): a graph takes
            // keyboard focus by a click or an accessibility focus, and its arrow keys then step
            // through its samples, but Tab passes it.
            #expect(graphStops.isEmpty, "graphs that are tab stops: \(graphStops.compactMap(nodeID(of:)))")

            // ⌥⌘I and ⌥⌘N: the key equivalents of Show Disks and Show Network. Each shows its page
            // (the server sets the pages' `value`), whose device table is in that page's key-view
            // loop; the table itself has no shortcut any more.
            for page in Self.devicePages {
                try await Self.showPage(client, Self.windowProcessesPageID)
                let item = try menuItem(page.menuItem)
                #expect(Self.keyEquivalentDisplay(item) == page.shortcut, "\(item.title): \(Self.keyEquivalentDisplay(item))")
                let handle = try #require(registry.handle(for: page.table))
                #expect(handle.shortcutBinding == nil && handle.accessibilityMetadata.shortcut == nil, "#\(page.table.value) carries no shortcut")
                try await press(page.key, keyCode: page.keyCode, sends: page.menuItem, page.shortcut)
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(page.shortcut) shows the \(page.name) page") {
                    tabs.shownPageID == page.page
                        && client.applier.currentSnapshot.store.getNode(Self.windowPagesID)?.properties[.value] == .itemID(ItemId(page.page.value))
                }
                try expectOrder([[Self.windowPagesID.value], [page.table.value]], in: try keyViewLoop(page.name), page.name)
                // A device's inspector holds values and a graph: nothing to stop at, selected or not.
                let native = try #require((registry.view(for: page.table) as? NSScrollView)?.documentView as? NSTableView)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(page.name) rows") { native.numberOfRows > 0 }
                try expectStops(beforePages + [page.table.value], page.name)
                native.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(page.name): the inspector's graph") {
                    registry.view(for: page.graph)?.isHiddenOrHasHiddenAncestor == false
                }
                try expectStops(beforePages + [page.table.value], "\(page.name), a device selected")
            }
            // The Recorded page (PX-073-G20): nothing to stop at while it is empty, then its entries'
            // buttons, a running one's Stop and a stopped one's Remove.
            try await Self.showPage(client, Self.recordedPageID)
            try expectStops(beforePages, "Recorded, empty")
            try await Self.showPage(client, Self.windowProcessesPageID)
            NativeActivation.click(try #require(registry.view(for: Self.recordButtonID) as? NSButton))
            try await client.waitForLabel(Self.recordButtonID, "Stop Recording")
            try await Self.showPage(client, Self.recordedPageID)
            // A button of this page is enabled once it has stood there for 0.6 s.
            @MainActor func enabled(_ id: NodeId) async throws {
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "#\(id.value) is shown and enabled") {
                    (registry.view(for: id) as? NSButton).map { $0.isEnabled && !$0.isHiddenOrHasHiddenAncestor } == true
                }
            }
            try await enabled(Self.recordedStopID(0))
            try expectStops(beforePages + [Self.recordedStopID(0).value], "Recorded")
            NativeActivation.click(try #require(registry.view(for: Self.recordedStopID(0)) as? NSButton))
            try await client.waitForLabel(Self.recordButtonID, "Start Recording")
            try await enabled(Self.recordedRemoveID(0))
            try expectStops(beforePages + [Self.recordedRemoveID(0).value], "Recorded, stopped")
            try await Self.showPage(client, Self.windowProcessesPageID)

            // The accessibility API: each layout control is a native menu item that states its
            // role, its title, its check mark and whether it is enabled, and the semantic tree
            // says the same of its node.
            let announced: [(id: NodeId, role: TypeRef, title: String, enabled: Bool, checked: Bool?)] = [
                (NodeId(399), .toggle, "CPU", true, true),
                (Self.chromeMenuGraphMemoryID, .toggle, "Memory", true, true),
                (NodeId(402), .toggle, "Network", true, true),
                (Self.chromeMenuGraphsRestoreID, .button, "Restore Default Graphs", false, nil),
                (Self.chromeMenuGraphsID, .button, "Hide Graphs", true, nil),
                (Self.chromeMenuCustomizeID, .button, "Customize Layout…", true, nil),
            ]
            var report: [String] = []
            for control in announced {
                let handle = try #require(inspector.node(id: control.id), "#\(control.id.value)")
                #expect(handle.role == control.role && handle.label == control.title, "\(control.title)")
                #expect(handle.node.state.enabled == control.enabled, "\(control.title)")
                #expect(handle.supportedEventTypes == [control.role == .toggle ? .EVENT_VALUE_CHANGED : .EVENT_ACTIVATE], "\(control.title)")
                let item = try menuItem(control.id)
                #expect(item.accessibilityRole() == .menuItem, "\(control.title)")
                #expect(item.accessibilityTitle() == control.title, "\(control.title): \(item.accessibilityTitle() ?? "nil")")
                #expect(item.isAccessibilityEnabled() == control.enabled, "\(control.title) is announced \(control.enabled ? "enabled" : "not enabled")")
                if let checked = control.checked {
                    #expect(item.state == (checked ? .on : .off), "\(control.title) is checked: \(checked)")
                    #expect(handle.node.value == .bool(checked), "\(control.title)")
                }
                report.append("\(control.title): menu item, enabled=\(item.isAccessibilityEnabled()) checked=\(item.state == .on) help=\(item.toolTip ?? "nil")")
            }
            // The Graphs disclosure button, in the content: a native button with its label and help.
            let graphs = try client.locate(role: .button, label: "Hide graphs")
            #expect(graphs.id == Self.windowGraphsToggleID && graphs.node.state.enabled && graphs.supportedEventTypes == [.EVENT_ACTIVATE])
            let graphsButton = try #require(registry.view(for: Self.windowGraphsToggleID) as? NSButton, "Hide graphs is a native button")
            #expect(!graphsButton.isHiddenOrHasHiddenAncestor && graphsButton.accessibilityLabel() == "Hide graphs")
            // AppKit exposes a button's role on the button or, as here, on its cell.
            #expect(graphsButton.accessibilityRole() == .button || graphsButton.cell?.accessibilityRole() == .button)
            #expect(graphsButton.isAccessibilityEnabled() && graphsButton.accessibilityHelp()?.isEmpty == false)
            report.append("Hide graphs: button, enabled=\(graphsButton.isAccessibilityEnabled()) help=\(graphsButton.accessibilityHelp() ?? "nil")")
            print("PX-073-G03 accessibility:\n" + report.joined(separator: "\n"))

            // A control that would change nothing (Restore Default Graphs in the default layout) is
            // announced not enabled and refuses automation and a choice alike: nothing is sent.
            sent = client.tap.events.count
            let restoreItem = try menuItem(Self.chromeMenuGraphsRestoreID)
            let disabledRestore = try #require(inspector.node(id: Self.chromeMenuGraphsRestoreID))
            await #expect(throws: SemanticAutomationError.nodeDisabled(Self.chromeMenuGraphsRestoreID)) {
                try await disabledRestore.activate()
            }
            // AppKit sends no action for an item that is not enabled; delivered anyway, the item's
            // own action refuses it.
            if let action = restoreItem.action { _ = NSApp.sendAction(action, to: restoreItem.target, from: restoreItem) }
            try await Task.sleep(for: .milliseconds(300))
            #expect(client.tap.events.count == sent, "a control that is not enabled sends nothing")

            // Keyboard, in the Customize Layout sheet (View › Customize Layout…): the Graphs list,
            // its first row selected with the arrow key, then Move Down. The button takes focus, as
            // Tab or Full Keyboard Access gives it; its space-bar press is AppKit's `performClick`,
            // which this suite never calls (it nests the main run loop,
            // NativeActivationTestSupport.swift), so the button's own target/action is dispatched,
            // as that press would.
            try Self.chooseMenuItem(client, Self.chromeMenuCustomizeID)
            let sheetController = try #require(registry.handle(for: Self.customizeSheetID)?.modelAdapter as? DialogSheetController)
            let sheet = sheetController.sheet
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the Customize Layout sheet") {
                sheetController.isPresented && sheet.sheetParent === window
            }
            try Self.clickChoice(try #require(registry.view(for: Self.customizeSectionID) as? SemanticChoiceGroupView), 1)
            let list = try #require((registry.view(for: Self.customizeListID) as? NSScrollView)?.documentView as? NSTableView)
            @MainActor func listed() -> [String] {
                ((try? client.semanticRows(of: Self.customizeListID)) ?? []).compactMap(\.cells.first)
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the Graphs list") {
                listed() == Self.panelGroupNames && list.numberOfRows == 4
            }
            let moveDown = try #require(registry.view(for: Self.customizeMoveDownID) as? NSButton, "Move Down is a native button")
            let moveUp = try #require(registry.view(for: Self.customizeMoveUpID) as? NSButton, "Move Up is a native button")
            #expect(moveDown.window === sheet && !moveDown.isEnabled && !moveUp.isEnabled, "no row is selected yet")
            #expect(sheet.makeFirstResponder(list))
            list.keyDown(with: try Self.dashboardKeyEvent(
                String(Character(UnicodeScalar(UInt32(NSDownArrowFunctionKey))!)), [.numericPad, .function], keyCode: 125, in: sheet))
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the CPU row selected: Move Down enabled, Move Up not") {
                list.selectedRow == 0 && moveDown.isEnabled && !moveUp.isEnabled && moveDown.isAccessibilityEnabled()
            }
            #expect(moveDown.accessibilityLabel() == "Move Down")
            #expect(sheet.makeFirstResponder(moveDown))
            #expect(sheet.firstResponder === moveDown, "Move Down takes keyboard focus")
            sent = client.tap.events.count
            NativeActivation.click(moveDown)
            let movedLater = [Self.panelColumnIDs[1], Self.panelColumnIDs[0], Self.panelColumnIDs[2], Self.panelColumnIDs[3]]
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the CPU card moved later") {
                client.tap.events.count == sent + 1
                    && inspector.snapshot().node(Self.windowGraphBandID)?.childIDs == movedLater
                    && listed() == ["Memory", "CPU", "Disk", "Network"]
            }
            #expect(client.tap.events.last?.wire.nodeID == Self.customizeMoveDownID.value)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native cards moved") {
                // The graph band is a Row in a Column: a wrapping row (PX-070-G04).
                let band = registry.view(for: Self.windowGraphBandID) as? WrappingRowView
                return band?.arrangedSubviews.first === registry.view(for: Self.panelColumnIDs[1]) && moveUp.isEnabled
            }
            NativeActivation.click(try #require(registry.view(for: Self.customizeDoneID) as? NSButton, "Done is a native button"))
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the sheet dismissed") {
                !sheetController.isPresented && window.attachedSheet == nil
            }

            // The semantic automation path (T35, the API an assistive client drives): the View
            // menu's Graphs › Memory check item, by its identity, hides the Memory card.
            sent = client.tap.events.count
            let memoryItem = try menuItem(Self.chromeMenuGraphMemoryID)
            _ = try await #require(inspector.node(id: Self.chromeMenuGraphMemoryID)).setValue(.bool(false))
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the memory card hidden") {
                let snapshot = inspector.snapshot()
                return client.tap.events.count == sent + 1
                    && snapshot.node(Self.panelColumnIDs[1])?.parentID == Self.hiddenPanelsID
                    && snapshot.node(Self.windowGraphBandID)?.childIDs == [Self.panelColumnIDs[0], Self.panelColumnIDs[2], Self.panelColumnIDs[3]]
                    && snapshot.node(Self.chromeMenuGraphMemoryID)?.value == .bool(false)
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native memory card hidden, its item unchecked") {
                registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == true
                    && registry.view(for: Self.panelColumnIDs[0])?.isHiddenOrHasHiddenAncestor == false
                    && memoryItem.state == .off && restoreItem.isEnabled && restoreItem.isAccessibilityEnabled()
            }
            // Restore Default Graphs, enabled now: every card back in the default order.
            sent = client.tap.events.count
            _ = try await #require(inspector.node(id: Self.chromeMenuGraphsRestoreID)).activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the default cards") {
                let snapshot = inspector.snapshot()
                return client.tap.events.count == sent + 1
                    && snapshot.node(Self.windowGraphBandID)?.childIDs == Self.panelColumnIDs
                    && snapshot.node(Self.hiddenPanelsID)?.childIDs.isEmpty == true
                    && snapshot.node(Self.chromeMenuGraphsRestoreID)?.state.enabled == false
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native default cards") {
                registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == false
                    && memoryItem.state == .on && !restoreItem.isEnabled
            }
            let settled = try await client.waitForSettlement(of: client.tap.events.count)
            #expect(settled.allSatisfy { $0.ack.status == .processed }, "every press was processed")
            print("PX-073-G03 native evidence: window \(window.frame.size); events sent \(client.tap.events.count), all processed")
        }
    }

    /// PX-073-G11 on a real window, in PX-073-G16's window (PX-073-G06 checklist run 2, items 11
    /// and 16; window-chrome.md section 4): srtop's own layout transactions and a window resize,
    /// over the real SSH subsystem, in the unchanged generic client.
    ///
    ///  - The View menu's Graphs › Memory check item and Restore Default Graphs command, each
    ///    chosen as a menu choice sends it (MOVE_NODEs between the graph band and the collapsed
    ///    container), and one press of Graphs (one visibility set) keep the same `NSWindow` (same
    ///    window number and frame), the same pages, split, panes, inspector scroll view and process
    ///    table.
    ///  - The inspector keeps the History caption where the user scrolled it, and the process
    ///    table keeps its first shown row, its selection and keyboard focus.
    ///  - Resized from 1617 x 942 to 760 x 560, the page still shows table rows.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardLayoutChangesKeepTheWindowAndWhatEachPaneShows() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "60", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await client.waitUntilReady(
                NodeId(5), Self.windowProcessSplitID, Self.chromeMenuGraphMemoryID, Self.chromeMenuGraphsRestoreID,
                Self.windowHistoryCaptionID, NodeId(84)
            )
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let split = try #require(registry.view(for: Self.windowProcessSplitID) as? SemanticSplitView)
            let inspectorScroll = try #require(registry.view(for: Self.windowProcessInspectorID) as? NSScrollView)
            let tableScroll = try #require(registry.view(for: NodeId(5)) as? NSScrollView)
            let table = try #require(tableScroll.documentView as? NSTableView)
            let band = try #require(registry.view(for: Self.windowGraphBandID))
            // A user's click on a row: AppKit delivers the selection change to the table's delegate.
            #expect(table.numberOfRows >= 30)
            table.selectRowIndexes(IndexSet(integer: 13), byExtendingSelection: false)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the selected process inspected") {
                (inspector.snapshot().node(NodeId(56))?.text ?? "").hasPrefix("Selected process: PID ")
            }
            // 1100 by 560: wide enough that each card's key stays on one line with three cards
            // or four, so hiding a card changes no card's height and the inspector's pane keeps
            // its height; and short enough that the inspector still has to scroll once the
            // graphs are hidden and its pane has their height too (a document that fits its
            // pane cannot stay scrolled). How far it can then stay scrolled is measured below:
            // since PX-073-G15 the inspector is a title, six rows and a command line as high as
            // its text, about a hundred points shorter than the lines it replaced.
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1100, height: 560))
            let number = window.windowNumber
            let frame = window.frame
            let panes = split.panes
            #expect(panes.count == 2)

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
            /// The first row wholly in view: where the user scrolled the table.
            @MainActor func firstRowInView() -> Int {
                let visible = table.visibleRect
                let range = table.rows(in: visible)
                return (range.location..<(range.location + range.length))
                    .first { visible.insetBy(dx: 0, dy: -0.5).contains(table.rect(ofRow: $0)) } ?? -1
            }

            // The user's place: the History caption near the top of the inspector, the table
            // scrolled to its twelfth row, a row selected there, keyboard focus in the table.
            let caption = try #require(registry.view(for: Self.windowHistoryCaptionID))
            layout()
            // How deep a scroll of the inspector survives one press of Graphs and the next: its
            // pane has the band's height too while the graphs are hidden (and, for a moment,
            // more: the meter line gets its second line, the rates, a layout pass later), and a
            // document cannot stay scrolled past its end. Measured, not assumed: scrolled to its
            // end, the graphs hidden and shown again, what is left of the offset is what the
            // user's place may be, at most 60 points.
            @MainActor func scrolled() -> CGFloat {
                let clip = inspectorScroll.contentView
                return clip.isFlipped ? clip.bounds.minY : (inspectorScroll.documentView?.frame.height ?? 0) - clip.bounds.maxY
            }
            // The selected process's inspector is rendered a moment after its commit (§12.2).
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the selected process's inspector, taller than its pane") {
                layout()
                return !caption.isHiddenOrHasHiddenAncestor
                    && (inspectorScroll.documentView?.frame.height ?? 0) > inspectorScroll.contentView.bounds.height + 60
            }
            scroll(inspectorScroll, placing: caption, at: -100_000)
            layout()
            let reach = scrolled()
            for label in ["Show graphs", "Hide graphs"] {
                NativeActivation.click(try #require(registry.view(for: Self.windowGraphsToggleID) as? NSButton))
                try await client.waitForLabel(Self.windowGraphsToggleID, label)
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native band follows \(label)") {
                    band.isHiddenOrHasHiddenAncestor == (label == "Show graphs")
                }
                layout()
            }
            let survives = scrolled()
            scroll(inspectorScroll, placing: caption, at: 100_000)
            layout()
            #expect(scrolled() < 0.5, "the inspector is at its top again")
            let depth = min(60, survives - 4)
            print("PX-073-G11 native evidence: the inspector scrolls \(reach) pt to its end; \(survives) pt of that survive hiding and showing the graphs")
            try #require(depth >= 24, "of \(reach) pt to the inspector's end, \(survives) pt survive hiding and showing the graphs")
            #expect(window.frame == frame, "hiding and showing the graphs left the window's frame: \(window.frame)")
            let unscrolled = offset(of: caption, in: inspectorScroll)
            scroll(inspectorScroll, placing: caption, at: unscrolled - depth)
            table.scroll(NSPoint(x: 0, y: table.rect(ofRow: 12).minY))
            tableScroll.reflectScrolledClipView(tableScroll.contentView)
            layout()
            #expect(window.makeFirstResponder(table))
            let selection = table.selectedRowIndexes
            #expect(selection.count == 1)
            let firstRow = firstRowInView()
            #expect(firstRow >= 11, "the table was scrolled to row \(firstRow)")
            // Where the scroll landed (the document's end may clamp it): the user's place.
            let place = offset(of: caption, in: inspectorScroll)
            #expect(unscrolled - place > depth - 1.5, "the inspector scrolled \(depth) pt: the caption is \(place) pt below its top, was \(unscrolled)")
            #expect(unscrolled - place > 20, "the inspector scrolled: the caption is \(place) pt below its top, was \(unscrolled)")
            var report: [String] = []

            @MainActor func expectKept(_ step: String) throws {
                layout()
                let current = try #require(registry.allHandles.compactMap(\.window).first)
                #expect(current === window, "\(step): the same NSWindow")
                #expect(registry.surfaceHandles.count == 1)
                #expect(current.windowNumber == number, "\(step): window number \(current.windowNumber), was \(number)")
                #expect(current.frame == frame, "\(step): frame \(current.frame), was \(frame)")
                #expect(registry.view(for: Self.windowProcessSplitID) === split, "\(step): the same split view")
                #expect(split.panes.elementsEqual(panes, by: ===), "\(step): the same panes")
                #expect(registry.view(for: Self.windowProcessInspectorID) === inspectorScroll, "\(step): the same inspector")
                #expect(registry.view(for: NodeId(5)) === tableScroll, "\(step): the same process table")
                #expect(registry.view(for: Self.windowGraphBandID) === band, "\(step): the same graph band")
                let placed = offset(of: caption, in: inspectorScroll)
                #expect(registry.view(for: Self.windowHistoryCaptionID) === caption)
                #expect(abs(placed - place) < 1.5, "\(step): the History caption is \(placed) pt below the inspector's top, was \(place)")
                #expect(firstRowInView() == firstRow, "\(step): the table shows row \(firstRowInView()) first, was \(firstRow)")
                #expect(table.selectedRowIndexes == selection, "\(step): the selection")
                #expect(window.firstResponder === table, "\(step): keyboard focus stays in the table")
                let line = "\(step): window number \(current.windowNumber) frame \(current.frame); History caption \(placed) pt below the "
                    + "inspector's top (its document is \(inspectorScroll.documentView?.frame.height ?? 0) pt in a pane of "
                    + "\(inspectorScroll.contentView.bounds.height) pt); first table row in view \(firstRowInView()); \(rowsInView()) rows in view"
                report.append(line)
                print("PX-073-G11 native evidence: \(line)")
            }
            try expectKept("placed")

            // Item 11: hide the Memory card, then restore the default graphs, from the View menu's
            // Graphs submenu (PX-073-G14): each native menu item's own action, as a choice sends it.
            var sent = client.tap.events.count
            try Self.chooseMenuItem(client, Self.chromeMenuGraphMemoryID)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the memory card hidden natively") {
                client.tap.events.count == sent + 1
                    && inspector.snapshot().node(Self.panelColumnIDs[1])?.parentID == Self.hiddenPanelsID
                    && registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == true
            }
            #expect(client.tap.events.last?.wire.nodeID == Self.chromeMenuGraphMemoryID.value)
            try expectKept("hidden")
            // Samples keep arriving; the panes stay put.
            try await Task.sleep(for: .milliseconds(700))
            try expectKept("hidden, three samples later")

            sent = client.tap.events.count
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Restore Default Graphs enabled") {
                registry.handle(for: Self.chromeMenuGraphsRestoreID)?.menuItem?.isEnabled == true
            }
            try Self.chooseMenuItem(client, Self.chromeMenuGraphsRestoreID)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the default panels natively") {
                client.tap.events.count == sent + 1
                    && inspector.snapshot().node(Self.hiddenPanelsID)?.childIDs.isEmpty == true
                    && registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == false
            }
            #expect(client.tap.events.last?.wire.nodeID == Self.chromeMenuGraphsRestoreID.value)
            try expectKept("restored")

            // One press of Graphs hides the band and one shows it again: the table's height
            // changes, its first row, selection and focus do not.
            for label in ["Show graphs", "Hide graphs"] {
                NativeActivation.click(try #require(registry.view(for: Self.windowGraphsToggleID) as? NSButton))
                try await client.waitForLabel(Self.windowGraphsToggleID, label)
                // The label is read from the committed store, which advances before the commit is
                // rendered (§12.2): the native band follows with that render.
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the native band follows \(label)") {
                    band.isHiddenOrHasHiddenAncestor == (label == "Show graphs")
                }
                try expectKept(label == "Show graphs" ? "graphs hidden" : "graphs shown again")
            }

            // Item 16: from 1617 x 942 to 760 x 560 with the table in view.
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1617, height: 942))
            layout()
            let wideRows = rowsInView()
            #expect(wideRows >= 1, "wide: the table's rows are in view")
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 760, height: 560))
            layout()
            let compactRows = rowsInView()
            #expect(compactRows >= 1, "compact: \(compactRows) table rows in view")
            #expect(registry.allHandles.compactMap(\.window).first === window && window.windowNumber == number)
            let line = "resized \(window.frame.size): \(compactRows) table rows in view (\(wideRows) at 1617 x 942)"
            report.append(line)
            print("PX-073-G11 native evidence: \(line)")
            try DashboardEvidence.write(report.joined(separator: "\n") + "\n", name: "px073g11-layout-change-continuity")
        }
    }

    /// PX-073-G04, in PX-073-G16's window: the names by which VoiceOver announces each card
    /// (`window::card_name`: the panel's, in one word), which are also the titles of the View menu's
    /// Graphs items and the rows of the Customize Layout sheet's Graphs list.
    fileprivate static let panelGroupNames = ["CPU", "Memory", "Disk", "Network"]
    /// The View menu's Graphs items that show and hide them, in card order.
    fileprivate static let cardItemIDs = [NodeId(399), NodeId(400), NodeId(401), NodeId(402)]
    /// The labelled groups of the approved regions (window-chrome.md §§4, 7).
    fileprivate static let windowGroupNames = [
        "Host summary", "Graphs", "CPU", "Memory", "Disk", "Network", "Filter bar", "Selected process", "Last 1 minute",
        "Selected disk", "Selected interface", "Activity", "Status",
    ]

    /// PX-073-G04 on a real window: srtop's four cards (with `--dashboard`) are native
    /// accessibility groups (`AXGroup`) named `CPU`, `Memory`, `Disk` and `Network`, exposed in the
    /// window's accessibility tree with their children inside them; after moving a card (MOVE_NODE;
    /// from the Customize Layout sheet), hiding one (the View menu's Graphs › Memory: it moves into
    /// the collapsed container and leaves the accessibility tree, still a group) and restoring the
    /// defaults (Restore Default Graphs), every card is still its group. The controls are driven
    /// through T35, by node identity, as an assistive client drives them (PX-073-G14). At each
    /// step every Row and Column the server publishes is audited: a native group exactly when it
    /// carries a non-empty label, with that label; the labelled ones are listed in the evidence,
    /// the approved regions' groups are among them under their names, and no group the window
    /// exposes is named like its only child group (window-chrome.md §10 check 7).
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardPanelsAreNativeAccessibilityGroups() async throws {
        try await Self.withAutomationExplorer(
            arguments: ["--fake-host", "--process-history", "60", "--dashboard", "--refresh-interval-ms", "250"]
        ) { client in
            try await client.waitUntilReady(
                NodeId(5), Self.windowPagesID, Self.windowProcessSplitID, Self.chromeMenuGraphsRestoreID, Self.customizeDoneID,
                Self.dashboardCPUGraphID
            )
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let split = try #require(registry.view(for: Self.windowProcessSplitID) as? SemanticSplitView)
            Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: 1100))
            var evidence: [String] = []
            @MainActor func audit(hidden: Set<NodeId>, when: String) throws {
                try Self.expectPanelGroups(client, hidden: hidden, when: when)
                try Self.expectWindowGroups(client, when: when)
                evidence.append(try Self.auditLabelledContainers(client, when: when))
            }

            try audit(hidden: [], when: "default layout")

            @MainActor func control(_ id: NodeId) throws -> SemanticNodeHandle {
                try #require(inspector.node(id: id), "#\(id.value) is in the tree")
            }
            // Move the CPU card later: a MOVE_NODE in the graph band, from the Customize Layout
            // sheet (View › Customize Layout…, the Graphs list, the CPU row, Move Down, Done): five
            // events, each through T35.
            var sent = client.tap.events.count
            _ = try await control(Self.chromeMenuCustomizeID).activate()
            _ = try await control(Self.customizeSectionID).select(ItemId(2))
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the Graphs list") {
                ((try? client.semanticRows(of: Self.customizeListID)) ?? []).compactMap(\.cells.first) == Self.panelGroupNames
            }
            let cpuRow = try #require(try client.semanticRows(of: Self.customizeListID).first { $0.cells.first == "CPU" })
            _ = try await control(Self.customizeListID).select(cpuRow.itemID)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "Move Down enabled for the CPU row") {
                inspector.snapshot().node(Self.customizeMoveDownID)?.state.enabled == true
            }
            _ = try await control(Self.customizeMoveDownID).activate()
            let movedLater = [Self.panelColumnIDs[1], Self.panelColumnIDs[0], Self.panelColumnIDs[2], Self.panelColumnIDs[3]]
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the CPU card moved later") {
                inspector.snapshot().node(Self.windowGraphBandID)?.childIDs == movedLater
                    && (registry.view(for: Self.windowGraphBandID) as? WrappingRowView)?.arrangedSubviews.first
                        === registry.view(for: Self.panelColumnIDs[1])
            }
            _ = try await control(Self.customizeDoneID).activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the sheet dismissed") {
                client.tap.events.count == sent + 5 && window.attachedSheet == nil
                    && inspector.snapshot().node(Self.customizeSheetID)?.state.visibility == .visibilityHidden
            }
            try audit(hidden: [], when: "CPU moved later")

            // Hide the Memory card (View › Graphs › Memory): into the collapsed container, out of
            // the tree.
            sent = client.tap.events.count
            _ = try await control(Self.chromeMenuGraphMemoryID).setValue(.bool(false))
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the memory card hidden") {
                client.tap.events.count == sent + 1
                    && inspector.snapshot().node(Self.panelColumnIDs[1])?.parentID == Self.hiddenPanelsID
                    && registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == true
            }
            try audit(hidden: [Self.panelColumnIDs[1]], when: "Memory and swap hidden")

            // Restore the default graphs (View › Graphs › Restore Default Graphs): every card shown
            // in the band again.
            sent = client.tap.events.count
            _ = try await control(Self.chromeMenuGraphsRestoreID).activate()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the default cards") {
                let snapshot = inspector.snapshot()
                return client.tap.events.count == sent + 1
                    && snapshot.node(Self.windowGraphBandID)?.childIDs == Self.panelColumnIDs
                    && registry.view(for: Self.panelColumnIDs[1])?.isHiddenOrHasHiddenAncestor == false
            }
            try audit(hidden: [], when: "restored")

            // PX-073-G10 (checklist run 2, item 11): every set of shown cards there is, one item of
            // the View menu's Graphs changed at a time (a Gray code), down to one card and to
            // none. No group is named like its only child group in any of them, and each shown card
            // is the group it was.
            var hiddenCards: Set<Int> = []
            for step in 1...16 {
                let card = step == 16 ? 3 : step.trailingZeroBitCount
                let hide = hiddenCards.insert(card).inserted
                if !hide { hiddenCards.remove(card) }
                _ = try await control(Self.cardItemIDs[card]).setValue(.bool(!hide))
                let column = Self.panelColumnIDs[card]
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(Self.panelGroupNames[card]) \(hide ? "hidden" : "shown")") {
                    registry.view(for: column)?.isHiddenOrHasHiddenAncestor == hide
                        && inspector.snapshot().node(Self.cardItemIDs[card])?.value == .bool(!hide)
                }
                let shown = (0..<4).filter { !hiddenCards.contains($0) }.map { Self.panelGroupNames[$0] }
                try audit(hidden: Set(hiddenCards.map { Self.panelColumnIDs[$0] }), when: "cards shown: \(shown)")
            }
            #expect(hiddenCards.isEmpty, "every set was visited, and the default one again")
            // The three pages and their inspectors, with and without a selection.
            for (name, page, table) in Self.windowFirstRows.map({ ($0.name, $0.page, $0.table) }) {
                try await Self.showPage(client, page)
                let native = try #require((registry.view(for: table) as? NSScrollView)?.documentView as? NSTableView)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(name) rows") { native.numberOfRows > 0 }
                let emptyTitle = Self.devicePages.first { $0.table == table }?.nameLine ?? Self.windowInspectorTitleID
                #expect((registry.view(for: emptyTitle) as? NSTextField)?.stringValue.hasPrefix("No ") == true, "\(name): nothing selected")
                try Self.expectWindowGroups(client, when: "\(name), nothing selected")
                native.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
                // The acknowledgement is on the wire before the window follows it: the inspector's
                // own title and rows are what says that the window shows the selection.
                let device = Self.devicePages.first { $0.table == table }
                let titleID = device?.nameLine ?? Self.windowInspectorTitleID
                let detailID = device?.fields ?? NodeId(60)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(name): the inspector of what is selected") {
                    let title = (registry.view(for: titleID) as? NSTextField)?.stringValue ?? ""
                    return !title.isEmpty && !title.hasPrefix("No ") && registry.view(for: detailID)?.isHiddenOrHasHiddenAncestor == false
                }
                try Self.expectWindowGroups(client, when: "\(name), a row selected")
            }

            let settled = try await client.waitForSettlement(of: client.tap.events.count)
            #expect(settled.allSatisfy { $0.ack.status == .processed }, "every press was processed")
            try DashboardEvidence.write(evidence.joined(separator: "\n\n") + "\n", name: "px073g04-groups")
            print("PX-073-G04 labelled Row/Column audit:\n" + evidence.joined(separator: "\n\n"))
        }
    }

    /// The approved regions' groups are published under their names (window-chrome.md §§4, 7), and
    /// no group the window exposes to assistive technology is named like its only child group
    /// (§10 check 7).
    @MainActor
    fileprivate static func expectWindowGroups(_ client: AutomationClient, when: String) throws {
        let snapshot = try #require(client.inspector).snapshot()
        let labelled = Set(snapshot.nodes.filter { $0.role == .row || $0.role == .column }.compactMap(\.label))
        let missing = windowGroupNames.filter { !labelled.contains($0) }
        #expect(missing.isEmpty, "\(when): no Row or Column is labelled \(missing)")
        // A structural commit (MOVE_NODE) remounts and so replaces the Surface's window.
        let window = try #require(client.renderer.registry.allHandles.compactMap(\.window).first, "\(when): the window")
        window.contentView?.layoutSubtreeIfNeeded()
        let groups = try exposedViews(in: window).filter { $0.accessibilityRole() == .group }
        #expect(groups.count >= panelGroupNames.count, "\(when): the window exposes its groups: \(groups.count)")
        let twins = groups.compactMap { group -> String? in
            let children = accessibilityChildren(of: group).compactMap(accessibilityView)
                .filter { $0.accessibilityRole() == .group }
            guard children.count == 1, let label = group.accessibilityLabel(), !label.isEmpty,
                  children[0].accessibilityLabel() == label else { return nil }
            return label
        }
        #expect(twins.isEmpty, "\(when): groups named like their only child group: \(twins)")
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

    /// The four cards' columns are native groups with their names, their semantic description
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

    /// PX-073-G03's device series, as PX-073-G16 shows them (window-chrome.md decision D3; the
    /// Show series buttons are gone), on Linux: against srtop built for Linux and run with
    /// `--live-source --dashboard` in a disposable container (real disks and interfaces), reached
    /// by the client's unchanged SSH transport whose `ssh` binary is the wrapper
    /// `PX073G03_LINUX_SSH` names. Keyboard: ⌥⌘I and ⌥⌘N (the View menu's Show Disks and Show
    /// Network) show the device page, and in its table the arrow key selects a row natively; that
    /// device's two series are then in the page's inspector graph, and another row's replace them.
    /// Opt-in: without the wrapper it is reported skipped, never passed.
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

    /// The same exercise on this machine, over the deterministic host fixture (`--fake-host`:
    /// twelve block devices and three interfaces; every other fixture states none).
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func dashboardDeviceSeriesFollowTheRowSelectedOnItsPage() async throws {
        try await Self.withAutomationExplorer(
            arguments: ["--fake-host", "--process-history", "60", "--dashboard", "--refresh-interval-ms", "250"]
        ) { client in
            try await Self.exerciseDeviceSeries(client)
            // Both devices' series go on recording while neither page is shown: a page that is not
            // shown is not paused (the R-Dashboard gate reads the two inspectors' series together).
            try await Self.showPage(client, Self.windowProcessesPageID)
            let registry = client.renderer.registry
            @MainActor func samples() -> [Int] {
                Self.devicePages.map { page in
                    ((registry.view(for: page.graph) as? MetricsGraphView)?.snapshot?.series ?? []).reduce(0) { $0 + $1.samples.count }
                }
            }
            let before = samples()
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "more samples of both devices while Processes is shown") {
                zip(samples(), before).allSatisfy { $0 > $1 }
            }
        }
    }

    /// On each device page: no device's series is shown before a row is selected; the page is
    /// shown with the key equivalent of the View menu's Show Disks or Show Network (⌥⌘I, ⌥⌘N: one
    /// `ACTIVATE` for the menu item, and the server shows the page; since PX-073-G14 the shortcut
    /// no longer moves keyboard focus), its table takes focus as Tab gives it and its first row is
    /// selected with the arrow key, natively; the page's inspector then names that device and
    /// states its identity, and its graph shows exactly that device's two series, while the card
    /// keeps the host's two aggregates and no device's. Selecting another row
    /// (`NSTableView.selectRowIndexes`, which is what a click does) replaces the series: one
    /// device per page, where PX-073-G03's buttons showed up to eight per panel.
    @MainActor
    fileprivate static func exerciseDeviceSeries(_ client: AutomationClient) async throws {
        try await client.waitUntilReady(NodeId(5), Self.windowPagesID, Self.diskTableID, Self.networkTableID)
        let inspector = client.controller.makeSemanticInspector()
        client.inspector = inspector
        let registry = client.renderer.registry
        let window = try #require(registry.allHandles.compactMap(\.window).first)
        SurfacePresentation.forHostApplication().present(window)
        let split = try #require(registry.view(for: Self.windowProcessSplitID) as? SemanticSplitView)
        Self.resizeDashboardWindow(window, split: split, to: NSSize(width: 1500, height: 1100))
        client.renderer.layoutRenderer.shortcutRouter.isWindowKey = { $0 === window }
        let menuBar = MenuBarSeam(keyWindow: window)
        defer { menuBar.restore() }
        let tabs = try #require(registry.view(for: Self.windowPagesID) as? SemanticTabsView)
        @MainActor func series(_ graph: NodeId) -> [(label: String, samples: Int)] {
            ((registry.view(for: graph) as? MetricsGraphView)?.snapshot?.series ?? []).map { ($0.label, $0.samples.count) }
        }
        /// The device each series of `graph` is a series of (its subject), by label.
        @MainActor func subjects(_ graph: NodeId) -> [String: String] {
            Dictionary(((registry.view(for: graph) as? MetricsGraphView)?.snapshot?.series ?? []).map { ($0.label, $0.subjectLabel) }) { first, _ in first }
        }
        /// The page's graph shows exactly `name`'s two series, both with samples, and the
        /// inspector names it, says what it is and states its rows. The series are labelled
        /// by direction alone (`Read`, `Written`; `In`, `Out`) and `name` is their subject.
        @MainActor func shows(_ page: DevicePage, _ name: String) -> Bool {
            let shown = series(page.graph)
            return shown.map(\.label) == page.seriesLabels
                && shown.allSatisfy { $0.samples > 0 }
                && subjects(page.graph).values.allSatisfy { $0 == name }
                && Self.deviceInspectorShows(client, inspector.snapshot(), page, name)
        }
        var evidence: [String] = []
        // Keyboard focus starts in the process table, where ⌘L (the table's own focus shortcut,
        // taken by the window's shortcut routing) puts it.
        let processTable = try #require((registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
        #expect(window.performKeyEquivalent(with: try Self.dashboardKeyEvent("l", [.command], keyCode: 37, in: window)), "⌘L focuses the process table")
        #expect(window.firstResponder === processTable)
        for page in Self.devicePages {
            #expect(series(page.graph).isEmpty, "\(page.name): no device's series before a row is selected: \(series(page.graph))")
            // Keyboard: the key equivalent of the View menu's command shows the page.
            let sent = client.tap.events.count
            let pressed = try Self.pressKey(page.key, [.command, .option], keyCode: page.keyCode, in: window, mainMenu: menuBar.main)
            #expect(!pressed.window && pressed.menu, "\(page.shortcut): window \(pressed.window), menu \(pressed.menu)")
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(page.shortcut) shows the \(page.name) page") {
                tabs.shownPageID == page.page && client.tap.events.count == sent + 1
            }
            #expect(client.tap.events.last?.wire.nodeID == page.menuItem.value, "\(page.shortcut) is the menu item's")
            let focusAfterShortcut = window.firstResponder
            let native = try #require((registry.view(for: page.table) as? NSScrollView)?.documentView as? NSTableView)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(page.name) rows") {
                native.numberOfRows > 0
            }
            let rows = try client.semanticRows(of: page.table)
            let name = try #require(rows.first?.cells.first, "\(page.name): a first row")
            // The table takes keyboard focus, as Tab gives it from the tab strip (the key-view
            // order `dashboardPanelsAreConfiguredFromTheKeyboardAndTheAccessibilityAPI` checks), then
            // the arrow key selects the first row. Where focus was left by the shortcut is recorded.
            let focusNote = (focusAfterShortcut as? NSView).map { view -> String in
                let node = registry.allHandles.first { $0.view === view || ($0.view as? NSScrollView)?.documentView === view }?.nodeID.value
                return "\(type(of: view)) #\(node.map(String.init) ?? "?")\(view.isHiddenOrHasHiddenAncestor ? ", which is not shown" : "")"
            } ?? "\(focusAfterShortcut.map { "\(type(of: $0))" } ?? "nothing")"
            print("PX-073-G14 focus after \(page.shortcut): \(focusNote)")
            #expect(window.makeFirstResponder(native))
            #expect(window.firstResponder === native)
            native.keyDown(with: try Self.dashboardKeyEvent(
                String(Character(UnicodeScalar(UInt32(NSDownArrowFunctionKey))!)), [.numericPad, .function],
                keyCode: 125, in: window))
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(page.name): the series and identity of \(name)") {
                shows(page, name)
            }
            // The card keeps the host's aggregates: no device's series is added to it.
            let card = series(page.card).map(\.label)
            let cardSubjects = Set(subjects(page.card).values)
            #expect(card.count == 2 && !cardSubjects.contains(name) && cardSubjects.count == 1,
                    "\(page.name): the card's series \(card) of \(cardSubjects)")
            let fields = Self.deviceFields(inspector.snapshot(), page).map { "\($0.name) \($0.text)" }
            evidence.append("\(page.name): selected \(name) with the keyboard; inspector graph series \(series(page.graph).map(\.label)) of "
                + "\(Set(subjects(page.graph).values).sorted()); subtitle \"\(inspector.snapshot().node(page.subtitle)?.text ?? "")\"; "
                + "rows \(fields); card series \(card) of \(cardSubjects.sorted())")
            // Another row, as a click selects it: its series replace the first device's.
            guard let other = rows.firstIndex(where: { $0.cells.first != name }), let otherName = rows[other].cells.first else {
                evidence.append("\(page.name): one device only, a replacement was not exercised")
                continue
            }
            native.selectRowIndexes(IndexSet(integer: other), byExtendingSelection: false)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(page.name): \(otherName) replaces \(name)") {
                shows(page, otherName)
            }
            evidence.append("\(page.name): selected \(otherName); inspector graph series \(series(page.graph).map(\.label))")
        }
        let settled = try await client.waitForSettlement(of: client.tap.events.count)
        #expect(settled.allSatisfy { $0.ack.status == .processed })
        print("PX-073-G03 device series evidence:\n" + evidence.joined(separator: "\n")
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

    /// The process table (node 5) lies inside the Processes page's list pane, and the inspector's
    /// History caption (281) and its two graphs (180, 329) each lie inside the inspector pane's
    /// visible rect, or do after the inspector (a `Scroll`, node 276) is scrolled to them: no pane
    /// hides them for good. The caption stands where the long history line (149) stood: PX-073-G16
    /// keeps that line's text in the tree and shows the caption.
    @MainActor
    fileprivate static func expectReachableInProcessPane(
        _ client: AutomationClient, split: SemanticSplitView, window: NSWindow, when: String
    ) throws {
        let registry = client.renderer.registry
        let inspectorPane = try #require(registry.view(for: Self.windowProcessInspectorID) as? NSScrollView)
        let listSlot = try #require(split.arrangedSubviews.first)
        let inspectorSlot = try #require(split.arrangedSubviews.last)
        var report: [String] = []
        for (name, id, inInspector) in [
            ("process table", NodeId(5), false), ("history caption", Self.windowHistoryCaptionID, true),
            ("CPU history graph", Self.dashboardDrillGraphID, true),
            ("resident memory history graph", Self.windowDriveResidentGraphID, true),
        ] {
            let view = try #require(registry.view(for: id), "\(name) is mounted")
            let slot = inInspector ? inspectorSlot : listSlot
            #expect(view.isDescendant(of: slot), "\(when): the \(name) is in its pane")
            view.scrollToVisible(view.bounds)
            window.contentView?.layoutSubtreeIfNeeded()
            var visible = slot.convert(slot.bounds, to: nil)
            if inInspector {
                visible = visible.intersection(inspectorPane.contentView.convert(inspectorPane.contentView.bounds, to: nil))
            }
            let frame = view.convert(view.bounds, to: nil)
            let shown = visible.intersection(frame)
            report.append("\(name) \(frame) shown \(shown.height) pt")
            #expect(
                !shown.isNull && shown.height >= min(20, frame.height) && shown.width >= min(20, frame.width),
                "\(when): the \(name) at \(frame) is not reachable in its pane \(visible)"
            )
        }
        print("PX-073-G01 process panes (\(when)): list \(listSlot.frame.size), inspector \(inspectorSlot.frame.size); "
            + report.joined(separator: "; "))
    }

    // PX-073-G16: the window's regions (apps/srtop/src/window.rs).
    fileprivate static let windowMeterLineID = NodeId(230)
    fileprivate static let windowGraphsToggleID = NodeId(231)
    fileprivate static let windowGraphBandID = NodeId(243)
    fileprivate static let windowPagesID = NodeId(260)
    fileprivate static let windowProcessesPageID = NodeId(261)
    fileprivate static let windowDisksPageID = NodeId(262)
    fileprivate static let windowNetworkPageID = NodeId(263)
    fileprivate static let windowFindRowID = NodeId(267)
    fileprivate static let windowFilterBarToggleID = NodeId(270)
    fileprivate static let windowFilterBarID = NodeId(271)
    fileprivate static let windowProcessSplitID = NodeId(274)
    fileprivate static let windowProcessInspectorID = NodeId(276)
    fileprivate static let windowStatusBarID = NodeId(311)
    fileprivate static let windowDriveResidentGraphID = NodeId(329)
    /// PX-073-G15, second round: the meter line's groups, each a Row of a label, its value and,
    /// for CPU and Memory, a bar (`window::METER_GROUP_*`); the Graphs group holds the disclosure
    /// button and the word Graphs.
    fileprivate static let windowGraphsLabelID = NodeId(232)
    fileprivate static let windowMeterGroups: [(name: String, group: NodeId, label: NodeId, value: NodeId)] = [
        ("CPU", NodeId(516), NodeId(479), NodeId(233)), ("Memory", NodeId(517), NodeId(480), NodeId(235)),
        ("Swap", NodeId(518), NodeId(481), NodeId(237)), ("Load", NodeId(519), NodeId(482), NodeId(238)),
    ]
    /// The first Row of each page that has a tab in Live: the Find row, and the two summary rows.
    fileprivate static let windowFirstRows: [(name: String, page: NodeId, row: NodeId, table: NodeId)] = [
        ("Processes", NodeId(261), NodeId(267), NodeId(5)), ("Disks", NodeId(262), NodeId(524), NodeId(143)),
        ("Network", NodeId(263), NodeId(525), NodeId(148)),
    ]
    fileprivate static let windowInspectorTitleID = NodeId(487)
    fileprivate static let windowInspectorCaptionID = NodeId(488)
    fileprivate static let windowMemoryCaptionID = NodeId(523)
    fileprivate static let chromeToolbarTagID = NodeId(337)
    fileprivate static let chromeToolbarTerminateID = NodeId(338)
    fileprivate static let chromeToolbarSavedViewID = NodeId(339)
    fileprivate static let chromeMenuSortCPUID = NodeId(380)
    fileprivate static let chromeMenuFilterBarID = NodeId(430)

    /// A view's alignment rect in window coordinates (y grows upward).
    @MainActor
    fileprivate static func windowRect(_ view: NSView) throws -> NSRect {
        try #require(view.superview, "the view is in a window").convert(view.alignmentRect(forFrame: view.frame), to: nil)
    }

    /// Where a Text's first baseline is, in window coordinates.
    @MainActor
    fileprivate static func firstBaseline(_ view: NSView) throws -> CGFloat {
        try windowRect(view).maxY - view.firstBaselineOffsetFromTop
    }

    /// The headings and the cells of `table`'s rows in view whose text is wider than the column
    /// gives it: what a reader sees cut, with an ellipsis (item 16). Every column is measured,
    /// also one scrolled out of sight sideways: a table too narrow for its columns scrolls, and a
    /// cell is drawn in full where its column is as wide as its text. With `figures`, the rows of
    /// the table's model, only the columns that hold figures there are measured, whatever the
    /// renderer made of them; one that is missing, not shown, not shown as figures
    /// (right-aligned), or none of whose cells could be measured, is reported too. `checked`
    /// counts cells, not headings; `wholeRows` the rows every shown column of which was measured.
    @MainActor
    fileprivate static func cutCells(
        of table: NSTableView, figures rowsHeld: [[String]]? = nil
    ) -> (checked: Int, wholeRows: Int, cut: [String]) {
        var checked = 0
        var cut: [String] = []
        let rows = table.rows(in: table.visibleRect)
        let figureColumns = rowsHeld.map(figureColumns(of:))
        if let figureColumns, figureColumns.isEmpty { cut.append("the model has no column of figures") }
        // No column was dragged here, so a native column stands at its declared place.
        for missing in (figureColumns ?? []).sorted() where missing >= table.numberOfColumns || table.tableColumns[missing].isHidden {
            cut.append("column \(missing) holds figures and is not shown")
        }
        var measuredInRow: [Int: Int] = [:]
        for (index, column) in table.tableColumns.enumerated() where !column.isHidden {
            if let figureColumns {
                guard figureColumns.contains(index) else { continue }
                if column.headerCell.alignment != .right { cut.append("\"\(column.title)\" holds figures and is shown as text") }
            }
            var measured = 0
            defer {
                checked += measured
                if figureColumns != nil, measured == 0 { cut.append("no cell of \"\(column.title)\" was measured") }
            }
            let heading = column.headerCell.cellSize.width
            if heading > column.width + 0.5 {
                cut.append("heading \"\(column.title)\" needs \(heading) pt of \(column.width)")
            }
            for row in rows.location..<(rows.location + rows.length) {
                guard let cell = table.view(atColumn: index, row: row, makeIfNecessary: true) else { continue }
                guard let field = (cell as? NSTextField) ?? (cell as? NSTableCellView)?.textField, let text = field.cell else { continue }
                measured += 1
                measuredInRow[row, default: 0] += 1
                let needed = text.cellSize(forBounds: NSRect(x: 0, y: 0, width: 100_000, height: field.bounds.height)).width
                if needed > field.frame.width + 0.5 {
                    cut.append("\(column.title) row \(row) \"\(field.stringValue)\" needs \(needed) pt of \(field.frame.width)")
                }
            }
        }
        let shown = table.tableColumns.filter { !$0.isHidden }.count
        return (checked, measuredInRow.values.filter { $0 == shown }.count, cut)
    }

    /// The columns of `rows` that hold figures: every cell is a number, with a unit or without, a
    /// dash or empty, and at least one is a number. Read from the model, never from the renderer.
    fileprivate static func figureColumns(of rows: [[String]]) -> Set<Int> {
        let columns = rows.map(\.count).max() ?? 0
        return Set((0..<columns).filter { column in
            let shown = rows.compactMap { column < $0.count ? $0[column] : nil }.filter { !["", "—", "–", "-"].contains($0) }
            return !shown.isEmpty && shown.allSatisfy { cell in
                let word = cell.split(separator: " ", omittingEmptySubsequences: false)
                let number = word[0].prefix { $0.isNumber || ".,-−+".contains($0) }
                let unit = word[0].dropFirst(number.count)
                return word.count <= 2 && number.contains(where: \.isNumber) && (unit.isEmpty || unit.first == "%" || unit.first == "/")
                    && !number.dropFirst().contains(where: { "-−+".contains($0) })
                    && (word.count == 1 || (!word[1].isEmpty && !word[1].contains(where: \.isNumber) || word[1] == "%"))
            }
        })
    }

    /// PX-073-G16 native acceptance (window-chrome.md §4, §10 checks 7 and 9): in the unchanged
    /// generic client the window's regions are, from the top, the meter line, the graph band, the
    /// pages and the status bar, at 1728 by 1084 and at 760 points wide; at 760 wide nothing a shown
    /// region holds is clipped sideways and the process table shows at least ten rows with the
    /// graphs shown, in a window whose least height is then at most 600 points (the toolbar of
    /// PX-073-G14 is in its title bar; the measured height goes into the report), and with the
    /// graphs collapsed the window is 760 by 560; hiding the graphs is one click that rebuilds nothing; a page keeps its table
    /// selection while another is shown; and no accessibility group is named like its only child
    /// group. With `PX073G16_CAPTURE_DIR` set it also writes images of this window alone
    /// (`captureWindowImage`).
    ///
    /// PX-073-G15, second round (the reviewer's items 2, 4, 5, 6, 9, 12, 16, 17 and 18), in the
    /// same window:
    ///
    ///  - with nothing selected the inspector shows its title and one caption and nothing else, and
    ///    the toolbar's Tag and Terminate… are not enabled (the Process menu's commands for them
    ///    are, and say in words that nothing is selected);
    ///  - a run with a settings file shows the Saved view pop-up in the toolbar, titled `Default`;
    ///  - on each of Processes, Disks and Network the tab strip and the page's first Row are one
    ///    line wherever both fit (at 1280, 1728 and 760 points wide here), the Row's content right
    ///    of the strip; the regions are 8 points apart; in the meter line the Texts of every group
    ///    share one baseline and a label is nearer its value than a group is to the next;
    ///  - no cell of the three tables is cut at the default size or at 1728 wide, and no figure at
    ///    760 wide (`cutCells`); the sorted column's heading carries its arrow, uncut;
    ///  - the Memory card's graph is one series drawn from 0 to the host's total;
    ///  - a click on the filter-bar toggle sent right after a click on the Processes tab opens the
    ///    bar, with the toggle, Process › Show Filter Bar and the bar agreeing;
    ///  - no cell of the History page's table is cut.
    ///
    /// For the images the server starts with fifteen minutes of history (`--prefill-history`), so
    /// every graph shows a trace; that run has a process selected on the server, which is
    /// selected and deselected here, as a click does, before the checks of nothing selected.
    @Test(.timeLimit(.minutes(5)))
    @MainActor
    func windowRegionsMatchTheApprovedLayoutAtBothSizes() async throws {
        // Saved views exist only with a settings store: a fresh one, removed with its directory.
        let settings = try TestFixtureDirectory.make(prefix: "px073g16")
        defer { TestFixtureDirectory.release(settings) }
        let prefilled = ProcessInfo.processInfo.environment["PX073G16_CAPTURE_DIR"] != nil
        // A prefilled srtop publishes its socket only once the history is filled (900 scans).
        let sampling = prefilled ? ["--refresh-interval-ms", "1000", "--prefill-history", "900"] : ["--refresh-interval-ms", "500"]
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "900", "--dashboard", "--actions", "dry-run",
                "--settings-path", settings.appendingPathComponent("srtop/settings").path,
            ] + sampling,
            socketTimeout: prefilled ? .seconds(120) : .seconds(5)
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.windowPagesID, Self.dashboardCPUGraphID, Self.chromeToolbarID)
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            @MainActor func view(_ id: NodeId) throws -> NSView {
                try #require(registry.view(for: id), "#\(id.value) is mounted")
            }
            /// A node's alignment rect in window coordinates.
            @MainActor func rect(_ id: NodeId) throws -> NSRect {
                try Self.windowRect(try view(id))
            }
            var report: [String] = []
            // The window as it opens, nothing selected: the Surface's `preferred_size` (1280 by
            // 800 of content) capped to the screen, under the title bar and toolbar (PX-073-G15).
            window.contentView?.layoutSubtreeIfNeeded()
            let opened = window.frame.size, openedContent = window.contentView?.bounds.size ?? .zero
            #expect(openedContent.width <= 1280.5 && openedContent.height <= 800.5, "the window opens no larger than asked: \(openedContent)")
            report.append("opens at \(opened.width) x \(opened.height) pt (content \(openedContent.width) x \(openedContent.height) pt)")
            let table = try #require(inspector.findAll(role: .table, label: "Processes").first)
            let tableView = try #require((try view(NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
            let tabs = try #require(try view(Self.windowPagesID) as? SemanticTabsView)
            @MainActor func show(_ page: NodeId) async throws {
                guard tabs.shownPageID != page else { return }
                let index = try #require(tabs.tabPageIDs.firstIndex(of: page))
                tabs.strip.selectedSegment = index
                _ = tabs.strip.sendAction(tabs.strip.action, to: tabs.strip.target)
                try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "page #\(page.value) shown") {
                    tabs.shownPageID == page
                }
            }
            @MainActor func settle(_ size: NSSize) async throws {
                window.setFrame(NSRect(origin: NSPoint(x: 40, y: 40), size: size), display: true)
                window.contentView?.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(700))
                window.contentView?.layoutSubtreeIfNeeded()
            }
            /// The regions' frames in window coordinates, top to bottom.
            @MainActor func regions() throws -> [(String, NSRect)] {
                try [("meter line", Self.windowMeterLineID), ("graph band", Self.windowGraphBandID),
                     ("pages", Self.windowPagesID), ("status bar", Self.windowStatusBarID)].compactMap { name, id in
                    let region = try view(id)
                    return region.isHiddenOrHasHiddenAncestor ? nil : (name, region.convert(region.bounds, to: nil))
                }
            }
            /// Shown node views a shown ancestor cuts off sideways.
            @MainActor func clipped() -> [String] {
                registry.allHandles.compactMap { handle -> String? in
                    let v = handle.view
                    guard v.window === window, !v.isHiddenOrHasHiddenAncestor, v.bounds.width > 0 else { return nil }
                    // A table's and a text view's own document scrolls inside its scroll view.
                    guard v.enclosingScrollView == nil || v is NSScrollView else { return nil }
                    // A view scrolled wholly out of sight has an empty visible rect: not cut sideways.
                    let shown = v.visibleRect
                    guard shown.height > 0 else { return nil }
                    return shown.width < v.bounds.width - 0.5
                        ? "#\(handle.nodeID.value) \(Int(shown.width)) of \(Int(v.bounds.width)) pt" : nil
                }
            }
            @MainActor func tableRows() throws -> Int {
                let scroll = try #require(try view(NodeId(5)) as? NSScrollView)
                let table = try #require(scroll.documentView as? NSTableView)
                let rows = table.rows(in: table.visibleRect)
                // Only rows whose whole height is in view count; a table wider than its pane
                // scrolls sideways, which hides no row.
                let visible = table.visibleRect
                return (rows.location..<rows.location + rows.length).map(table.rect(ofRow:)).filter {
                    $0.minY >= visible.minY - 0.5 && $0.maxY <= visible.maxY + 0.5
                }.count
            }
            /// Item 5: each region is 8 points under the one above it.
            @MainActor func expectRegionGaps(_ frames: [(String, NSRect)], _ when: String) {
                for (above, below) in zip(frames, frames.dropFirst()) {
                    let gap = above.1.minY - below.1.maxY
                    #expect(abs(gap - SemanticSpacing.normal) < 0.5, "\(when): \(below.0) is \(gap) pt under \(above.0)")
                }
            }
            /// Item 4, for the shown page: the tab strip, the first line of the page's first Row,
            /// whether that line is on the strip's line, and whether both fit side by side there
            /// (the strip, 8 points and the Row's single-line width within the pages' width).
            @MainActor func firstLine(_ row: NodeId) throws -> (strip: NSRect, content: NSRect, shares: Bool, fits: Bool) {
                window.contentView?.layoutSubtreeIfNeeded()
                let strip = try Self.windowRect(tabs.strip)
                let rowView = try #require(try view(row) as? WrappingRowView, "#\(row.value) is a wrapping Row")
                let first = (rowView.lines.first ?? []).filter { !$0.isHidden && $0.frame.width > 0.5 }
                let content = try first.reduce(NSRect.null) { $0.union(try Self.windowRect($1)) }
                let fits = strip.width + SemanticSpacing.normal + rowView.singleLineNaturalWidth <= tabs.bounds.width + 0.5
                let shares = !content.isNull && content.minY < strip.maxY - 1 && content.maxY > strip.minY + 1
                return (strip, content, shares, fits)
            }
            /// Items 4 and 16 on each of Processes, Disks and Network at the window's present size:
            /// the strip and the page's first Row are one line exactly when both fit, and no cell
            /// of the page's table (at a narrow window, no figure) is cut.
            @MainActor func checkPages(_ size: String, everyCell: Bool) async throws {
                for page in Self.windowFirstRows {
                    try await show(page.page)
                    let native = try #require((try view(page.table) as? NSScrollView)?.documentView as? NSTableView)
                    try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(page.name) rows") { native.numberOfRows > 0 }
                    let line = try firstLine(page.row)
                    let cells = Self.cutCells(of: native, figures: everyCell ? nil : try client.semanticRows(of: page.table).map(\.cells))
                    let scroll = try #require(native.enclosingScrollView)
                    let sideways = native.frame.width > scroll.contentView.bounds.width + 0.5
                    let text = "\(size) \(page.name): tab strip x \(Int(line.strip.minX))..\(Int(line.strip.maxX)) y \(Int(line.strip.minY))..\(Int(line.strip.maxY)); "
                        + "first Row's content x \(Int(line.content.minX))..\(Int(line.content.maxX)) y \(Int(line.content.minY))..\(Int(line.content.maxY)), "
                        + (line.shares ? "on the strip's line" : "under the strip") + " (both fit side by side: \(line.fits)); "
                        + "\(cells.checked) \(everyCell ? "cells" : "figure cells") measured, cut: \(cells.cut.isEmpty ? "none" : cells.cut.joined(separator: "; ")); "
                        + "table \(Int(native.frame.width)) pt in \(Int(scroll.contentView.bounds.width)) pt\(sideways ? ", scrolls sideways" : "")"
                    report.append(text)
                    print("PX-073-G15 page: \(text)")
                    #expect(line.shares == line.fits, "the strip and the first Row are one line exactly when both fit: \(text)")
                    if line.shares {
                        #expect(line.content.minX >= line.strip.maxX + SemanticSpacing.normal - 0.5, "the Row's content is right of the strip: \(text)")
                        #expect(abs(line.content.midY - line.strip.midY) <= line.strip.height / 2, "the Row's line is level with the strip: \(text)")
                    } else {
                        #expect(line.content.maxY <= line.strip.minY + 0.5, "the Row is under the strip: \(text)")
                    }
                    if window.frame.width >= 1279.5 {
                        #expect(line.shares, "from 1280 points wide the strip and the Row are one line: \(text)")
                    }
                    #expect(cells.checked > 0 && cells.cut.isEmpty, "\(text)")
                    #expect(sideways == scroll.hasHorizontalScroller, "a table scrolls sideways exactly while it is wider than its pane: \(text)")
                }
                try await show(Self.windowProcessesPageID)
            }
            /// Item 5: the meter line's label and value Texts share one first baseline, the word
            /// Graphs is on it, and a label is nearer its value than a group is to the next.
            @MainActor func expectMeterLine(_ size: String) throws {
                let groups = Self.windowMeterGroups
                let baselines = try groups.flatMap { [$0.label, $0.value] }.map { try Self.firstBaseline(try view($0)) }
                let spread = (baselines.max() ?? 0) - (baselines.min() ?? 0)
                let graphs = try Self.firstBaseline(try view(Self.windowGraphsLabelID)) - baselines[0]
                let inner = try groups.map { try rect($0.value).minX - rect($0.label).maxX }
                // A label is as wide as its word: a group that took its line's spare width gave it
                // to its label, and the value then stood far from the word it belongs to.
                let stretched = try groups.filter { group in
                    let field = try #require(try view(group.label) as? NSTextField)
                    let word = NSTextField(labelWithString: field.stringValue)
                    word.font = field.font
                    return try rect(group.label).width > word.intrinsicContentSize.width + 1
                }.map(\.name)
                #expect(stretched.isEmpty, "\(size): labels wider than their word: \(stretched)")
                let between = try zip(groups, groups.dropFirst()).map { try rect($1.group).minX - rect($0.group).maxX }
                let heights = try groups.map { try rect($0.group).height }
                let text = "\(size) meter line: label and value baselines \(baselines) (within \(spread) pt of each other), the word Graphs \(graphs) pt off the first; "
                    + "label to value \(inner) pt, group to group \(between) pt; groups \(heights) pt high"
                report.append(text)
                print("PX-073-G15 meter line: \(text)")
                #expect(spread <= 0.5, "\(text)")
                #expect(abs(graphs) <= 1, "\(text)")
                #expect((inner.max() ?? 0) <= SemanticSpacing.normal && (inner.max() ?? 0) < (between.min() ?? 0) - 4, "\(text)")
            }
            /// The leaves the process inspector shows: everything in its pane but the containers.
            let inspectorPane = try view(Self.windowProcessInspectorID)
            @MainActor func inspectorLeaves() -> [UInt64] {
                let containers: [TypeRef] = [.column, .row, .scroll, .grid, .spacer, .separator]
                return registry.allHandles.filter { handle in
                    handle.view !== inspectorPane && handle.view.isDescendant(of: inspectorPane)
                        && !handle.view.isHiddenOrHasHiddenAncestor && !containers.contains(handle.nodeType)
                }.map(\.nodeID.value).sorted()
            }
            /// Whether each control that acts on the selected process is enabled: the toolbar's Tag
            /// and Terminate… (the node and its native control), then the Process menu's Tag or
            /// Untag Selected, Tag Selected and Descendants and Terminate….
            @MainActor func processCommandsEnabled() -> [Bool] {
                let tree = inspector.snapshot()
                let toolbar = [Self.chromeToolbarTagID, Self.chromeToolbarTerminateID].flatMap { id -> [Bool] in
                    [tree.node(id)?.state.enabled ?? true, (registry.view(for: id) as? NSControl)?.isEnabled ?? true]
                }
                return toolbar + [432, 433, 436].map { registry.handle(for: NodeId($0))?.menuItem?.isEnabled ?? true }
            }

            /// For an image only: every shown Scroll back at its top, as a user scrolls it. A Scroll
            /// keeps its largest visible leaf in view when a resize moves it (PX-073-G11), so the
            /// inspector of a window made small shows its graph and not its title. How far each
            /// Scroll was from its top goes into the report.
            @MainActor func scrollsToTheirTops(_ when: String) {
                for handle in registry.allHandles where handle.nodeType == .scroll && !handle.view.isHiddenOrHasHiddenAncestor {
                    guard let scroll = handle.view as? NSScrollView, let document = scroll.documentView else { continue }
                    let clip = scroll.contentView
                    let visible = clip.convert(clip.bounds, to: document)
                    let top = document.isFlipped ? visible.minY - document.bounds.minY : document.bounds.maxY - visible.maxY
                    guard top > 0.5 else { continue }
                    report.append("\(when): Scroll #\(handle.nodeID.value) showed its content from \(top) pt below its top after the resize "
                        + "(it keeps its largest leaf in view); scrolled back to its top for the image")
                    var bounds = clip.bounds
                    bounds.origin.y += clip.isFlipped ? -top : top
                    clip.scroll(to: clip.constrainBoundsRect(bounds).origin)
                    scroll.reflectScrolledClipView(clip)
                }
            }
            /// Item 9: with nothing selected the inspector is a title and one caption, and no
            /// button that acts on a process is enabled. (A menu's command is never off for the
            /// sake of the selection: window-chrome.md section 12, R9.)
            @MainActor func expectNothingSelected() async throws {
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "nothing selected: the inspector is a title and one caption") {
                    let tree = inspector.snapshot()
                    return tree.node(Self.windowInspectorTitleID)?.text == "No process selected"
                        && tree.node(Self.windowInspectorCaptionID)?.text == "Select a row to see its details."
                        && inspectorLeaves() == [Self.windowInspectorTitleID.value, Self.windowInspectorCaptionID.value]
                }
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "Tag and Terminate… are not enabled with nothing selected") {
                    processCommandsEnabled() == [false, false, false, false, true, true, true]
                }
                // The content's Buttons then: without the inspector's Tag and Terminate… (79, 328).
                let unselectedButtons = try Self.contentButtons(client, in: window).sorted()
                #expect(unselectedButtons == Self.chromeContentButtonIDs.filter { ![79, 328, 621].contains($0) }.sorted(), "content buttons with nothing selected: \(unselectedButtons)")
                report.append("nothing selected: the inspector shows nodes \(inspectorLeaves()); Tag and Terminate… enabled (toolbar node, control; menu items): "
                    + "\(processCommandsEnabled()); content buttons \(unselectedButtons)")
            }
            // The window opens with nothing selected. A capture run's server has the busy worker
            // selected instead (its history is prefilled for it, and clearing the selection drops
            // that history): there the selection is cleared, and this checked, at the end.
            if !prefilled {
                try await expectNothingSelected()
            }

            // Item 12: with a settings file the Saved view pop-up is in the toolbar, titled Default.
            let savedView = try #require(try view(Self.chromeToolbarSavedViewID) as? SemanticSelectButton)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the Saved view pop-up shows Default") {
                !savedView.isHiddenOrHasHiddenAncestor && savedView.titleOfSelectedItem == "Default"
            }
            let toolbarItems = (window.toolbar?.visibleItems ?? []).map(\.itemIdentifier)
            if opened.width >= 1279.5 {
                #expect(toolbarItems.contains(ToolbarController.itemIdentifier(for: Self.chromeToolbarSavedViewID)),
                        "at \(opened.width) pt wide the toolbar shows the Saved view pop-up: \(toolbarItems.map(\.rawValue))")
                #expect(savedView.window === window && savedView.frame.width >= 40, "the pop-up is drawn in the title bar: \(savedView.frame)")
            }
            report.append("saved views: the toolbar's pop-up shows \"\(savedView.titleOfSelectedItem ?? "")\", \(savedView.frame.width) pt wide, "
                + "among \(toolbarItems.count) shown toolbar items at \(opened.width) pt")
            // Item 6: the Default view sorts by CPU (PX-073-G17), and the sorted column's heading says so.
            @MainActor func headings() -> [String] { tableView.tableColumns.filter { !$0.isHidden && !$0.title.isEmpty }.map(\.title) }
            #expect(headings().contains("CPU ↓"), "the sorted column's heading carries its direction: \(headings())")

            // At the default size (items 4, 5 and 16).
            let openedSize = "default \(Int(opened.width))x\(Int(opened.height))"
            try await checkPages(openedSize, everyCell: true)
            expectRegionGaps(try regions(), openedSize)
            try expectMeterLine(openedSize)

            // Select the busy worker: the inspector and both history graphs follow it.
            // A native selection, as a click makes it: the highlight is the client's own.
            let processRows = try client.semanticRows(of: table.id)
            let busy = try #require(processRows.firstIndex { $0.cells.contains("rdash-busy") })
            tableView.selectRowIndexes(IndexSet(integer: busy), byExtendingSelection: false)
            try await AsyncTestSupport.eventually(timeout: .seconds(30), description: "both history graphs hold samples") {
                [Self.dashboardDrillGraphID, Self.windowDriveResidentGraphID].allSatisfy {
                    (registry.view(for: $0) as? MetricsGraphView)?.snapshot?.series.contains { !$0.samples.isEmpty } == true
                }
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "Tag and Terminate… enabled for the selected process") {
                processCommandsEnabled().allSatisfy { $0 }
            }
            // From View › Sort By: PID, then CPU again, as the window opened and the mock is. The
            // heading carries the arrow; choosing the sort key again would reverse it.
            try Self.chooseMenuItem(client, NodeId(377))
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the PID heading carries its direction") {
                headings().contains("PID ↑") && !headings().contains { $0.hasPrefix("CPU") && $0.hasSuffix("↓") }
            }
            try Self.chooseMenuItem(client, Self.chromeMenuSortCPUID)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the CPU heading carries its direction") {
                headings().contains { $0.hasPrefix("CPU") && $0.hasSuffix("↓") } && !headings().contains("PID ↑")
            }
            report.append("sorted by CPU: headings \(headings())")

            // Item 2: the Memory card's graph is one series on an axis with a declared top, the
            // host's total, and is drawn from 0 to it: 2.9 of 7.4 GiB is not a full plot.
            let memoryGraph = try #require(try view(Self.dashboardMemoryGraphID) as? MetricsGraphView)
            @MainActor func memoryUsed() -> Double? {
                memoryGraph.snapshot?.series.first?.samples.reversed().lazy.compactMap { sample -> Double? in
                    if case .value(_, let value) = sample { return value }
                    return nil
                }.first
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the Memory card's graph on the host's total") {
                memoryGraph.snapshot?.primaryAxis.intent == .share && memoryUsed() != nil
            }
            let memory = try #require(memoryGraph.snapshot)
            let memoryTop = try #require(memory.primaryAxis.rangeMax)
            let used = try #require(memoryUsed())
            let memoryCaption = inspector.snapshot().node(Self.windowMemoryCaptionID)?.text ?? ""
            let statedTotal = GateSeries.number(String(memoryCaption.dropFirst("of ".count).prefix { $0 != "·" }).trimmingCharacters(in: .whitespaces))
            #expect(memory.series.map(\.label) == ["Used"] && memory.secondaryAxis == nil, "one series: \(memory.series.map(\.label))")
            #expect(try #require(memoryGraph.drawnValueRange(for: .primary)) == 0...memoryTop, "drawn from 0 to the declared top \(memoryTop)")
            #expect(memoryCaption.hasPrefix("of ") && abs((statedTotal ?? 0) - memoryTop) <= memoryTop * 0.02,
                    "the top is the total the card states: \(memoryCaption), top \(memoryTop)")
            #expect(used / memoryTop > 0.05 && used / memoryTop < 0.75, "\(used) of \(memoryTop) is not drawn full height")
            report.append("Memory card: series \(memory.series.map(\.label)), axis \(memory.primaryAxis.intent.rawValue) with top \(memoryTop) "
                + "(\"\(memoryCaption)\"), drawn range \(memoryGraph.drawnValueRange(for: .primary).map { "\($0)" } ?? "none"), "
                + "newest value \(used) at \(Int(used / memoryTop * 100))% of the height")

            for (name, size) in [("1728x1084", NSSize(width: 1728, height: 1084)), ("760x560", NSSize(width: 760, height: 560))] {
                try await settle(size)
                // Items 4 and 16 on each page at this size, then Processes again.
                try await checkPages(name, everyCell: size.width > 760)
                try expectMeterLine(name)
                let got = window.frame.size
                let frames = try regions()
                expectRegionGaps(frames, name)
                let rows = try tableRows()
                let cut = clipped()
                let line = "\(name): window \(Int(got.width))x\(Int(got.height)); "
                    + frames.map { "\($0.0) y \(Int($0.1.minY))..\(Int($0.1.maxY)) x \(Int($0.1.minX))..\(Int($0.1.maxX))" }.joined(separator: "; ")
                    + "; table rows in view \(rows); clipped sideways: \(cut.isEmpty ? "none" : cut.joined(separator: ", "))"
                report.append(line)
                print("PX-073-G16 window: \(line)")
                #expect(frames.map(\.0) == ["meter line", "graph band", "pages", "status bar"], "\(line)")
                // Top to bottom: each region is under the one before it (window coordinates grow up).
                for (above, below) in zip(frames, frames.dropFirst()) {
                    #expect(below.1.maxY <= above.1.minY + 0.5, "\(below.0) is under \(above.0): \(line)")
                }
                let content = window.contentView?.bounds.width ?? 0
                for (region, frame) in frames {
                    #expect(frame.minX >= -0.5 && frame.maxX <= content + 0.5, "\(region) is inside the window: \(line)")
                }
                // The inspector is beside the table, to its right, inside the pages.
                let processes = try view(NodeId(5)).convert(try view(NodeId(5)).bounds, to: nil)
                let inspectorPane = try view(Self.windowProcessInspectorID)
                let beside = inspectorPane.convert(inspectorPane.bounds, to: nil)
                #expect(beside.minX >= processes.maxX - 0.5, "the inspector is right of the table: \(line)")
                if size.width <= 760 || got.width <= 760.5 {
                    // window-chrome.md §10 check 9: at 760 by 560, with the toolbar and the graphs
                    // shown, the window is as small as asked and still shows ten table rows
                    // (PX-073-G15: one-line meter line and status bar, compact rows, four cards
                    // on one line).
                    #expect(got.height <= 560.5, "the window fits 760 by 560 with the graphs shown: \(line)")
                    #expect(cut.isEmpty, "nothing is clipped sideways at 760 wide: \(line)")
                    #expect(rows >= 10, "ten table rows with the graphs shown at 760 wide: \(line)")
                    let least = "760 wide, graphs shown: asked for \(Int(size.height)) pt high, the window's least height is "
                        + "\(got.height) pt (content \(window.contentView?.bounds.height ?? 0) pt under a title bar and toolbar of "
                        + "\(got.height - (window.contentView?.bounds.height ?? 0)) pt), with \(rows) table rows in view"
                    report.append(least)
                    print("PX-073-G16 window: \(least)")
                }
                if prefilled { scrollsToTheirTops(name) }
                if let note = try Self.captureWindowImage(window, name: "window-\(name)-graphs-shown") {
                    print("PX-073-G16 image: \(note)")
                }
            }
            // No accessibility group is named like its only child group (window-chrome.md §10 check 7).
            let exposed = try Self.exposedViews(in: window)
            let twins = exposed.filter { $0.accessibilityRole() == .group }.compactMap { group -> String? in
                let children = Self.accessibilityChildren(of: group).compactMap(Self.accessibilityView)
                    .filter { $0.accessibilityRole() == .group }
                guard children.count == 1, let label = group.accessibilityLabel(), !label.isEmpty,
                      children[0].accessibilityLabel() == label else { return nil }
                return label
            }
            #expect(twins.isEmpty, "groups named like their only child group: \(twins)")
            report.append("accessibility groups named like their only child group: \(twins.isEmpty ? "none" : twins.joined(separator: ", "))")

            // One click hides the graphs: one visibility commit, nothing rebuilt, the selection kept.
            let selected = tableView.selectedRow
            let bandView = try view(Self.windowGraphBandID)
            let handlesBefore = registry.allHandles.count
            for (name, size) in [("760x560", NSSize(width: 760, height: 560)), ("1728x1084", NSSize(width: 1728, height: 1084))] {
                try await settle(size)
                let shownRows = try tableRows()
                NativeActivation.click(try #require(try view(Self.windowGraphsToggleID) as? NSButton))
                try await client.waitForLabel(Self.windowGraphsToggleID, "Show graphs")
                try await settle(size)
                #expect(bandView.isHiddenOrHasHiddenAncestor, "the band is hidden")
                #expect(try view(Self.windowGraphBandID) === bandView && registry.allHandles.count == handlesBefore, "nothing was rebuilt")
                #expect(tableView.selectedRow == selected && selected >= 0, "the table keeps its selection")
                let collapsedRows = try tableRows()
                #expect(collapsedRows > shownRows, "hiding the graphs gives the table rows: \(shownRows) then \(collapsedRows)")
                if size.width <= 760 {
                    // With the graphs collapsed the window is as small as asked, and nothing is cut.
                    let fitted = window.frame.size
                    let cut = clipped()
                    #expect(fitted.width <= 760.5 && fitted.height <= 560.5, "with the graphs collapsed the window fits 760 by 560: \(fitted)")
                    #expect(cut.isEmpty, "nothing is clipped sideways at 760 by 560 with the graphs collapsed: \(cut)")
                    report.append("760x560 graphs hidden: window \(fitted.width) x \(fitted.height) pt; clipped sideways: \(cut.isEmpty ? "none" : cut.joined(separator: ", "))")
                }
                // Each rate is a label and a value on the meter line (PX-073-G15).
                let rates = [(NodeId(483), NodeId(241)), (NodeId(484), NodeId(242))].map { name, value in
                    "\(inspector.snapshot().node(name)?.text ?? "") \(inspector.snapshot().node(value)?.text ?? "")"
                }
                #expect(rates[0].hasPrefix("Disk ") && rates[0].hasSuffix(" written")
                    && rates[1].hasPrefix("Network ") && rates[1].hasSuffix(" out"), "the meter line carries the rates: \(rates)")
                report.append("\(name) graphs hidden: table rows in view \(collapsedRows) (were \(shownRows)); meter line \(rates)")
                if prefilled { scrollsToTheirTops("\(name) graphs hidden") }
                if let note = try Self.captureWindowImage(window, name: "window-\(name)-graphs-collapsed") {
                    print("PX-073-G16 image: \(note)")
                }
                NativeActivation.click(try #require(try view(Self.windowGraphsToggleID) as? NSButton))
                try await client.waitForLabel(Self.windowGraphsToggleID, "Hide graphs")
            }

            // The filter bar, then the Disks and Network pages; Processes keeps its selection.
            try await settle(NSSize(width: 1728, height: 1084))
            // A click flips a push-on/push-off toggle, then sends its action.
            let filterToggle = try #require(try view(Self.windowFilterBarToggleID) as? NSButton)
            filterToggle.state = .on
            NativeActivation.click(filterToggle)
            try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the filter bar is shown") {
                registry.view(for: Self.windowFilterBarID)?.isHiddenOrHasHiddenAncestor == false
            }
            try await settle(NSSize(width: 1728, height: 1084))
            if let note = try Self.captureWindowImage(window, name: "window-1728x1084-filter-bar") {
                print("PX-073-G16 image: \(note)")
            }
            NativeActivation.click(try #require(try view(NodeId(273)) as? NSButton))
            try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the filter bar is hidden") {
                registry.view(for: Self.windowFilterBarID)?.isHiddenOrHasHiddenAncestor == true
            }

            // Item 18: a click on the filter-bar toggle sent right after a click on the Processes
            // tab, with nothing awaited between the two, opens the bar; the bar, the toggle and
            // Process › Show Filter Bar agree, also once the server has answered both clicks.
            // First with Processes already shown, then coming from the Disks page.
            let filterItem = try #require(registry.handle(for: Self.chromeMenuFilterBarID)?.menuItem, "Process › Show Filter Bar is a native menu item")
            @MainActor func filterBarAgrees(shown: Bool) -> Bool {
                registry.view(for: Self.windowFilterBarID)?.isHiddenOrHasHiddenAncestor == !shown
                    && filterToggle.state == (shown ? .on : .off)
                    && inspector.snapshot().node(Self.windowFilterBarToggleID)?.value == .bool(shown)
                    && filterItem.title == (shown ? "Hide Filter Bar" : "Show Filter Bar")
            }
            try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the bar, its toggle and the menu item agree that it is hidden") {
                filterBarAgrees(shown: false)
            }
            let processesTab = try #require(tabs.tabPageIDs.firstIndex(of: Self.windowProcessesPageID))
            for from in [Self.windowProcessesPageID, Self.windowDisksPageID] {
                try await show(from)
                let origin = from == Self.windowProcessesPageID ? "with Processes shown" : "coming from Disks"
                let sent = client.tap.events.count
                Self.clickSegment(tabs.strip, processesTab)
                Self.clickToggle(filterToggle)
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the filter bar opened by a click right after the Processes tab's, \(origin)") {
                    tabs.shownPageID == Self.windowProcessesPageID && filterBarAgrees(shown: true)
                }
                let answered = try await client.waitForSettlement(of: client.tap.events.count)
                #expect(answered.allSatisfy { $0.ack.status == .processed }, "\(origin): every event was processed")
                let clicks = client.tap.events.dropFirst(sent).map(\.wire.nodeID)
                #expect(clicks.last == Self.windowFilterBarToggleID.value, "\(origin): the toggle's click was sent last: \(clicks)")
                #expect(filterBarAgrees(shown: true) && tabs.shownPageID == Self.windowProcessesPageID,
                        "\(origin): the bar is still shown once both clicks are answered")
                report.append("filter bar by a click right after the Processes tab's, \(origin): events for nodes \(clicks), all processed; bar shown "
                    + "\(registry.view(for: Self.windowFilterBarID)?.isHiddenOrHasHiddenAncestor == false), toggle \(filterToggle.state == .on ? "on" : "off"), "
                    + "menu item \"\(filterItem.title)\"")
                NativeActivation.click(try #require(try view(NodeId(273)) as? NSButton))
                try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "the filter bar hidden again, \(origin)") {
                    filterBarAgrees(shown: false)
                }
            }

            for page in Self.devicePages {
                let device = page.table == Self.diskTableID ? "nvme0n1" : "ens5"
                try await show(page.page)
                let deviceRow = try #require(try client.semanticRows(of: page.table).firstIndex { $0.cells.first == device })
                let deviceTable = try #require((try view(page.table) as? NSScrollView)?.documentView as? NSTableView)
                deviceTable.selectRowIndexes(IndexSet(integer: deviceRow), byExtendingSelection: false)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the \(device) inspector") {
                    Self.deviceInspectorShows(client, inspector.snapshot(), page, device)
                }
                // The page's summary, at the right of the tab strip's line.
                let summary = inspector.snapshot().node(page.summary)?.text ?? ""
                #expect(summary.contains(" counted in the host total · rates over "), "\(page.name): \(summary)")
                try await settle(NSSize(width: 1728, height: 1084))
                // No label of the inspector's rows is broken onto two lines (`Written total` was,
                // in a label column as wide as the process inspector's).
                for field in Self.deviceFields(inspector.snapshot(), page) {
                    let label = try #require(try view(field.label) as? NSTextField, "\(page.name): the label \(field.name) is a native label")
                    let oneLine = NSTextField(labelWithString: label.stringValue)
                    oneLine.font = label.font
                    #expect(label.frame.height <= oneLine.intrinsicContentSize.height + 0.5,
                            "\(page.name): the label \"\(field.name)\" is one line: \(label.frame.height) pt high in \(label.frame.width) pt")
                }
                if let note = try Self.captureWindowImage(window, name: "window-1728x1084-\(page.name.lowercased())") {
                    print("PX-073-G16 image: \(note)")
                }
            }
            // The Disks page at 760 by 560: its table scrolls sideways there, and no figure is cut
            // (`checkPages` above measured it at this size).
            try await show(Self.windowDisksPageID)
            try await settle(NSSize(width: 760, height: 560))
            let disksAt760 = Self.cutCells(
                of: try #require((try view(Self.diskTableID) as? NSScrollView)?.documentView as? NSTableView),
                figures: try client.semanticRows(of: Self.diskTableID).map(\.cells)
            )
            #expect(disksAt760.checked > 0 && disksAt760.cut.isEmpty, "Disks at 760 wide with a device selected: \(disksAt760.cut)")
            if prefilled { scrollsToTheirTops("760x560 Disks") }
            if let note = try Self.captureWindowImage(window, name: "window-760x560-disks") {
                print("PX-073-G15 image: \(note)")
            }
            try await settle(NSSize(width: 1728, height: 1084))
            try await show(Self.windowProcessesPageID)
            #expect(tableView.selectedRow == selected, "the Processes page kept its selection while another was shown")

            // The Recorded page (PX-073-G20) with the selected process recorded: its row with its
            // two graphs, and no text of the page cut.
            let record = try #require(try view(Self.recordButtonID) as? NSButton)
            NativeActivation.click(record)
            try await client.waitForLabel(Self.recordButtonID, "Stop Recording")
            try await show(Self.recordedPageID)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the Recorded page with one line in each graph") {
                Self.recordedGraphIDs(0).allSatisfy {
                    (registry.view(for: $0) as? MetricsGraphView)?.snapshot?.series.first?.samples.isEmpty == false
                }
            }
            try await settle(NSSize(width: 1728, height: 1084))
            let recordedCut = clipped()
            #expect(recordedCut.isEmpty, "the Recorded page: \(recordedCut)")
            report.append("Recorded page: \(Self.recordedEntries(client)); clipped sideways: \(recordedCut.isEmpty ? "none" : recordedCut.joined(separator: ", "))")
            if let note = try Self.captureWindowImage(window, name: "window-1728x1084-recorded") {
                print("PX-073-G20 image: \(note)")
            }
            NativeActivation.click(try #require(try view(Self.recordedStopID(0)) as? NSButton))
            try await client.waitForLabel(Self.recordButtonID, "Start Recording")
            try await show(Self.windowProcessesPageID)

            // The image of the window as it opens, at its default size with nothing selected. In
            // a capture run that state is made here: sorted by CPU again, as the Default view
            // sorts, and the selection cleared as a click on the empty part of the table clears it.
            if prefilled {
                for _ in 0..<2 where !headings().contains("CPU ↓") {
                    let shown = headings()
                    try Self.chooseMenuItem(client, Self.chromeMenuSortCPUID)
                    try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "sorted by CPU") {
                        headings() != shown && headings().contains { $0.hasPrefix("CPU ") }
                    }
                }
                #expect(headings().contains("CPU ↓"), "sorted by CPU as the window opened: \(headings())")
                tableView.deselectAll(nil)
                try await expectNothingSelected()
                try await settle(opened)
            }
            if let note = try Self.captureWindowImage(window, name: "window-default-nothing-selected") {
                print("PX-073-G15 image: \(note)")
            }
            try DashboardEvidence.write(report.joined(separator: "\n") + "\n", name: "px073g16-window")
            if let directory = ProcessInfo.processInfo.environment["PX073G16_CAPTURE_DIR"] {
                try (report.joined(separator: "\n") + "\n").write(toFile: "\(directory)/window-report.txt", atomically: true, encoding: .utf8)
            }
        }
    }

    /// Where PX-073-G19's images go, when set.
    fileprivate static let readoutCaptureVariable = "PX073G19_CAPTURE_DIR"

    /// PX-073-G19, the owner's review of the window, in the unchanged generic client over srtop:
    ///
    ///  - every graph of the window (the four cards, the process details' two and the two device
    ///    graphs) says under the pointer what its samples are, each figure with its unit; the
    ///    readout is there while new samples arrive, and gone when the pointer is;
    ///  - each of them states the value of its top line, and the CPU graph of a nearly idle process
    ///    is drawn to the whole of one CPU;
    ///  - no Text of the window is cut, at every width from 760 to 2560 points.
    ///
    /// With `PX073G19_CAPTURE_DIR` set it also writes images of the window with the readout over
    /// it, at several sizes (`PX073_CAPTURE_APPEARANCE` as for the other captures).
    @Test(.timeLimit(.minutes(5)))
    @MainActor
    func everyGraphReadsUnderThePointerAndStatesItsScaleAndNoTextIsCut() async throws {
        let capturing = ProcessInfo.processInfo.environment[Self.readoutCaptureVariable] != nil
        // Enough history for the small graphs to have a line to look at.
        let sampling = capturing ? ["--refresh-interval-ms", "1000", "--prefill-history", "900"]
            : ["--refresh-interval-ms", "500", "--prefill-history", "300"]
        try await Self.withAutomationExplorer(
            arguments: ["--fake-host", "--process-history", "900", "--dashboard", "--actions", "dry-run", "--prefill-recordings", "2"] + sampling,
            socketTimeout: .seconds(120)
        ) { client in
            let residentGraph = NodeId(329)
            client.inspector = client.controller.makeSemanticInspector()
            try await client.waitUntilReady(NodeId(5), Self.windowPagesID, Self.dashboardCPUGraphID, Self.dashboardDrillGraphID)
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let tabs = try #require(registry.view(for: Self.windowPagesID) as? SemanticTabsView)
            // The test process is not the active application and its window is concealed: both are
            // pinned, and so is the pointer. The panel is this test's own, which no graph of
            // another suite can take between two awaits.
            let panel = MetricsReadoutPanel()
            panel.surroundings.applicationIsActive = { true }
            panel.surroundings.windowIsSeen = { _ in true }
            panel.surroundings.windowIsUnderPointer = { _, _ in true }
            @MainActor func graph(_ id: NodeId) throws -> MetricsGraphView {
                try #require(registry.view(for: id) as? MetricsGraphView, "#\(id.value) is a native graph")
            }
            @MainActor func settle(_ size: NSSize) async throws {
                window.setFrame(NSRect(origin: NSPoint(x: 40, y: 40), size: size), display: true)
                window.contentView?.layoutSubtreeIfNeeded()
                try await Task.sleep(for: .milliseconds(400))
                window.contentView?.layoutSubtreeIfNeeded()
            }
            @MainActor func show(_ page: NodeId) async throws {
                guard tabs.shownPageID != page else { return }
                tabs.strip.selectedSegment = try #require(tabs.tabPageIDs.firstIndex(of: page))
                _ = tabs.strip.sendAction(tabs.strip.action, to: tabs.strip.target)
                try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "page #\(page.value) shown") { tabs.shownPageID == page }
            }
            /// The pointer comes to `fraction` of the plot, rests while samples arrive, and leaves.
            /// A part of a larger figure states no scale: a Text over it does.
            @MainActor func read(_ id: NodeId, at fraction: CGFloat, _ name: String, isPart: Bool = false) async throws {
                let view = try graph(id)
                view.scrollToVisible(view.bounds)
                window.contentView?.layoutSubtreeIfNeeded()
                let plot = view.plotRect
                // Inside the graph: its right end itself is not its own.
                let place = view.convert(NSPoint(x: min(plot.minX + fraction * plot.width, plot.maxX - 0.5), y: plot.midY), to: nil)
                let screen = window.convertPoint(toScreen: place)
                @MainActor func event(_ type: NSEvent.EventType) throws -> NSEvent {
                    try #require(NSEvent.enterExitEvent(
                        with: type, location: place, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
                        context: nil, eventNumber: 0, trackingNumber: 0, userData: nil
                    ))
                }
                view.readoutPanel = panel
                panel.surroundings.pointer = { screen }
                view.mouseEntered(with: try event(.mouseEntered))
                let newest = try #require(view.snapshot?.newestOffset)
                #expect(panel.graph === view && panel.parent === window && panel.isVisible, "\(name): at once")
                let (attached, width) = (panel.attachCount, view.bounds.width)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(name): two more samples") {
                    (view.snapshot?.newestOffset ?? 0) >= newest + 1000
                }
                // No event since the first: the panel never left the window, and says what has come.
                let readout = try #require(view.readout, "\(name): still there after new samples")
                #expect(panel.graph === view && panel.parent === window && panel.isVisible && panel.readout == readout, "\(name): in the panel")
                #expect(panel.attachCount == attached, "\(name): it was never taken off the window")
                #expect(view.bounds.width == width, "\(name): new figures move no card")
                #expect(readout.title.hasSuffix("UTC") || readout.title.hasSuffix("UTC)"), "\(name): \(readout.title)")
                #expect(readout.rows.map(\.name) == view.snapshot?.series.map(\.label), "\(name): every line by its name")
                for row in readout.rows {
                    let stated = row.value.range(of: #"^[0-9.]+(%| [KMGT]?i?B(/s)?)( of .+)?$"#, options: .regularExpression)
                    #expect(stated != nil, "\(name): \(row.name) \(row.value)")
                }
                view.display()
                #expect((view.lastScaleLabels?.primary?.contains(where: \.isNumber) == true) == !isPart, "\(name) states its scale: \(String(describing: view.lastScaleLabels))")
                print("PX-073-G19 readout: \(name): \(readout.title); \(readout.rows.map { "\($0.name) \($0.value)" }); scale \(view.lastScaleLabels?.primary ?? "none")")
                if let note = try Self.captureWindowImage(window, name: "readout-\(name)", variable: Self.readoutCaptureVariable) {
                    print("PX-073-G19 image: \(note)")
                }
                panel.surroundings.pointer = { nil }
                view.mouseExited(with: try event(.mouseExited))
                #expect(panel.graph == nil && panel.parent == nil && !panel.isVisible, "\(name): gone with the pointer")
            }
            @MainActor func select(_ name: String) async throws {
                let row = try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells.contains(name) }, "\(name) is listed")
                let table = try #require((registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
                table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the history of \(name)") {
                    (registry.view(for: NodeId(487)) as? NSTextField)?.stringValue == name
                        && ((registry.view(for: Self.dashboardDrillGraphID) as? MetricsGraphView)?.snapshot?.series.first?.samples.count ?? 0) > 2
                }
            }

            try await settle(NSSize(width: 1280, height: 852))
            // A nearly idle process: drawn to one whole CPU, not to its own 0.4%.
            try await select("srtop")
            let idle = try graph(Self.dashboardDrillGraphID)
            #expect(idle.drawnValueRange(for: .primary) == 0...100)
            #expect(try graph(residentGraph).drawnValueRange(for: .primary)?.lowerBound == 0)
            for (id, name) in [(Self.dashboardDrillGraphID, "1280-srtop-cpu"), (residentGraph, "1280-srtop-memory")] {
                try await read(id, at: 1, name)
            }
            #expect(idle.lastScaleLabels?.primary == "100%")
            try await select("rdash-busy")
            #expect(idle.drawnValueRange(for: .primary) == 0...100)

            let cards = [
                (Self.dashboardCPUGraphID, "cpu"), (Self.dashboardMemoryGraphID, "memory"),
                (Self.dashboardDiskGraphID, "disk"), (Self.dashboardNetworkGraphID, "network"),
            ]
            for (size, graphs) in [
                (NSSize(width: 1145, height: 875), cards + [(Self.dashboardDrillGraphID, "process-cpu")]),
                (NSSize(width: 760, height: 600), cards), (NSSize(width: 1728, height: 1084), Array(cards.suffix(1))),
            ] {
                try await settle(size)
                for (id, name) in graphs { try await read(id, at: 1, "\(Int(size.width))-\(name)") }
            }
            for page in Self.devicePages {
                try await show(page.page)
                _ = try await Self.selectDevice(client, page, row: 0)
                try await settle(NSSize(width: 1145, height: 875))
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(page.name): samples") {
                    ((registry.view(for: page.graph) as? MetricsGraphView)?.snapshot?.newestOffset ?? 0) > 0
                }
                try await read(page.graph, at: 1, "1145-\(page.name.lowercased())-device")
            }
            // The Recorded page's graphs (PX-073-G20): each of one process, whose name and PID its
            // accessible name says, drawn to the scale that stands over it.
            try await show(Self.recordedPageID)
            try await settle(NSSize(width: 1145, height: 875))
            for (slot, process) in ["rdash-busy, PID 4410", "rdash-disk, PID 4416"].enumerated() {
                for (id, name) in zip(Self.recordedGraphIDs(slot), ["CPU", "Resident memory"]) {
                    try await read(id, at: 0.85, "1145-recorded-\(slot)-\(name)", isPart: true)
                    let drawn = try graph(id), top = (registry.view(for: NodeId(id.value - 1)) as? NSTextField)?.stringValue
                    #expect(drawn.isPart && drawn.snapshot?.series.count == 1)
                    #expect(drawn.accessibilityLabel() == "\(name) of \(process)", "\(drawn.accessibilityLabel() ?? "nil")")
                    let scale = try #require(drawn.drawnValueRange(for: .primary)).upperBound
                    let stated = top.flatMap { Double($0.prefix { $0.isNumber || $0 == "." }) }
                    #expect(stated == (name == "CPU" ? scale : scale / 1_048_576), "\(name): the text over the graph, \(top ?? "nil"), is its scale, \(scale)")
                }
            }
            // Every Text of the window at the width of its frame needs no more height than it has,
            // with the Recorded page shown and with the Processes page.
            var cut: [String] = []
            let content = try #require(window.contentView)
            for page in [Self.recordedPageID, Self.windowProcessesPageID] {
                try await show(page)
                var laidOut: [CGFloat] = []
                for width in stride(from: CGFloat(760), through: 2560, by: 20) {
                    // The content itself, so that no display clamps the width to its own.
                    content.setFrameSize(NSSize(width: width, height: content.frame.height))
                    content.layoutSubtreeIfNeeded()
                    laidOut.append(tabs.convert(tabs.bounds, to: content).width)
                    for handle in registry.allHandles {
                        guard let field = handle.view as? NSTextField, !field.isEditable, field.window === window,
                              !field.isHiddenOrHasHiddenAncestor, !field.stringValue.isEmpty, let cell = field.cell else { continue }
                        let needed = cell.cellSize(forBounds: NSRect(x: 0, y: 0, width: field.bounds.width, height: 10_000)).height
                        if needed > field.bounds.height + 0.5 { cut.append("\(Int(width)) wide: #\(handle.nodeID.value) '\(field.stringValue)'") }
                    }
                }
                #expect(laidOut.count == 91 && zip(laidOut, laidOut.dropFirst()).allSatisfy { $1 - $0 == 20 } && laidOut[0] > 700 && laidOut[0] <= 760, "every width was laid out: \(laidOut)")
            }
            #expect(cut.isEmpty, "\(cut.count) cut, such as \(cut.prefix(5))")
            for width in [CGFloat(760), 900, 1145, 1280, 1728, 2560] where capturing {
                try await settle(NSSize(width: width, height: width < 1000 ? 600 : 875))
                _ = try Self.captureWindowImage(window, name: "window-\(Int(width))", variable: Self.readoutCaptureVariable)
            }
        }
    }

    // PX-073-G14: the window's commands (apps/srtop/src/chrome.rs): the toolbar and its items, the
    // View and Process menus, the process table's context menu and the sheets.
    fileprivate static let chromeToolbarID = NodeId(331)
    /// The toolbar's items, left to right, with their labels (window-chrome.md §5.1). Node 336 is
    /// the flexible space; node 26 is the filter field, a search field.
    fileprivate static let chromeToolbarItems: [(id: NodeId, label: String)] = [
        (NodeId(332), "Pause"), (NodeId(333), "Refresh"),
        (NodeId(335), "Whose processes"), (NodeId(336), ""), (NodeId(337), "Tag"), (NodeId(338), "Terminate…"),
        (NodeId(339), "Saved view"), (NodeId(340), "Graphs"), (NodeId(341), "Inspector"), (NodeId(26), "Filter processes"),
    ]
    fileprivate static let chromeToolbarSpacerID = NodeId(336)
    fileprivate static let chromeToolbarPauseID = NodeId(332)
    fileprivate static let chromeToolbarGraphsID = NodeId(340)
    fileprivate static let chromeToolbarInspectorID = NodeId(341)
    fileprivate static let chromeFilterFieldID = NodeId(26)
    fileprivate static let chromeViewMenuID = NodeId(342)
    fileprivate static let chromeProcessMenuID = NodeId(427)
    fileprivate static let chromeMenuPauseID = NodeId(343)
    fileprivate static let chromeMenuGraphMemoryID = NodeId(400)
    fileprivate static let chromeMenuGraphsRestoreID = NodeId(404)
    fileprivate static let chromeMenuGraphsID = NodeId(406)
    fileprivate static let chromeMenuInspectorID = NodeId(407)
    fileprivate static let chromeContextMenuID = NodeId(437)
    /// The Buttons of the content area in the default state (the filter bar hidden, four cards): the
    /// Graphs disclosure button, the cards' info buttons, Previous and Next beside the Find field,
    /// and the inspector's Tag, Terminate… and Start Recording (window-chrome.md §10 check 1, §12).
    fileprivate static let chromeContentButtonIDs: [UInt64] = [231, 246, 250, 254, 258, 44, 45, 79, 328, 621]

    /// The titles of the shown items of the two menus and of their submenus, a separator as "-", in
    /// the default state of `--fake-host --dashboard --process-history --actions dry-run` with saved
    /// views (window-chrome.md §5.2; `chrome::create_operations`). A Sort By item's title carries
    /// its direction while it is the sort key, so those are compared without it.
    fileprivate static let chromeMenuTitles: [(menu: NodeId, titles: [String])] = [
        (NodeId(342), [
            "Pause Updates", "Refresh Now", "Update Interval", "-",
            "My Processes Only", "All Users", "-", "As Process Tree", "Show User Threads",
            "Show Kernel Threads", "-", "Sort By", "Columns", "Meters", "Graphs", "-", "Hide Graphs", "Hide Inspector",
            "Customize Layout…", "-", "Show Disks", "Show Network", "Show Recorded", "-", "Saved Views",
        ]),
        (NodeId(345), ["250 ms", "500 ms", "1 s", "2 s", "5 s", "10 s", "30 s", "60 s", "-", "Other…"]),
        (NodeId(376), ["PID", "Name", "Resident", "CPU"]),
        (NodeId(381), ["PID", "Name", "Resident", "CPU", "-", "Restore Default Columns"]),
        (NodeId(388), ["CPU", "Memory", "Swap", "Load", "Uptime", "Processes", "-", "Hide All Meters", "Restore Default Meters"]),
        (NodeId(398), ["CPU", "Memory", "Disk", "Network", "-", "Restore Default Graphs"]),
        (NodeId(413), ["Default", "-", "Save as New View…", "Rename Active View…", "Delete Active View", "Restore Default Views"]),
        (NodeId(427), [
            "Find Next", "Find Previous", "Show Filter Bar", "-", "Start Recording", "-", "Tag or Untag Selected", "Tag Selected and Descendants",
            "Clear All Tags", "-", "Terminate…",
        ]),
    ]

    /// Each command's shortcut with the menu item that holds it (`chrome::SHORTCUTS`;
    /// window-chrome.md §5), and the key that produces it on the US layout.
    fileprivate static let chromeShortcuts: [(item: NodeId, display: String, key: String, modifiers: NSEvent.ModifierFlags, keyCode: UInt16)] = [
        (NodeId(343), "⌥⌘P", "p", [.command, .option], 35), (NodeId(344), "⌘R", "r", [.command], 15),
        (NodeId(369), "⌥⌘U", "u", [.command, .option], 32), (NodeId(371), "⌘T", "t", [.command], 17),
        (NodeId(377), "⌘1", "1", [.command], 18), (NodeId(378), "⌘2", "2", [.command], 19),
        (NodeId(379), "⌘3", "3", [.command], 20), (NodeId(380), "⌘4", "4", [.command], 21),
        (NodeId(387), "⌥⌘R", "r", [.command, .option], 15),
        (NodeId(410), "⌥⌘I", "i", [.command, .option], 34), (NodeId(411), "⌥⌘N", "n", [.command, .option], 45),
        (NodeId(428), "⌘G", "g", [.command], 5), (NodeId(429), "⇧⌘G", "g", [.command, .shift], 5),
        (NodeId(432), "⇧⌘T", "t", [.command, .shift], 17), (NodeId(433), "⇧⌘D", "d", [.command, .shift], 2),
    ]
    /// The shortcuts that move keyboard focus stay on their field or collection
    /// (`chrome::FOCUS_SHORTCUTS`): the filter field, the Find field, the process table and the
    /// inspector's command line.
    fileprivate static let chromeFocusShortcuts: [(node: NodeId, display: String)] = [
        (NodeId(26), "⌥⌘F"), (NodeId(43), "⌘F"), (NodeId(5), "⌘L"), (NodeId(60), "⌘I"),
    ]

    /// The session window's menu bar in a test host (PX-016-G02). A test host has no main menu and
    /// its windows are never key, so the client's one `ServerMenuBar` (the shared one: the
    /// `AppKitRenderer` of the unchanged generic client takes no other) is given a main menu shaped
    /// like the client's and told that `window` is key, through the seams it has for exactly this,
    /// until `restore()`. This suite is serialized, so no other test of it holds the seams
    /// meanwhile; the windows of other suites are never key and so never own the menu bar.
    @MainActor
    fileprivate final class MenuBarSeam {
        /// The main menu: the application's, File, Edit and Window menus, and the server's menus
        /// after Edit while the window is key.
        let main = NSMenu()
        private let previousMain: @MainActor () -> NSMenu?
        private let previousKey: (@MainActor () -> NSWindow?)?

        init(keyWindow window: NSWindow) {
            for title in ["SRUI", "File", "Edit", "Window"] {
                let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
                item.submenu = NSMenu(title: title)
                if title == "Edit" { item.identifier = SRUIMenuBar.editMenuIdentifier }
                main.addItem(item)
            }
            let bar = ServerMenuBar.shared
            previousMain = bar.mainMenu
            previousKey = bar.keyWindow
            let main = self.main
            bar.mainMenu = { main }
            bar.keyWindow = { [weak window] in window }
            bar.reconcile()
        }

        func restore() {
            let bar = ServerMenuBar.shared
            // No window is key first, so the server's items leave this menu before it is dropped.
            bar.keyWindow = { nil }
            bar.reconcile()
            bar.mainMenu = previousMain
            bar.keyWindow = previousKey
            bar.reconcile()
        }
    }

    /// A key-down as the keyboard produces it, for a key equivalent of the menu bar. AppKit's menus
    /// match a key equivalent against the event the system made for the key (its key code under the
    /// keyboard layout): an event built by `NSEvent.keyEvent(with:)` with Shift held matches no menu
    /// item, or the item without Shift, though the same press on a keyboard matches. So the event is
    /// made from a Core Graphics keyboard event of the key code, which is only ever handed to the
    /// window and the menu in this process and never posted to the system. Under another keyboard
    /// layout the key code is another character: a key without Shift is then given by its
    /// characters, as this suite's other key events are.
    @MainActor
    fileprivate static func keyboardEvent(
        _ key: String, _ modifiers: NSEvent.ModifierFlags, keyCode: UInt16, in window: NSWindow
    ) throws -> NSEvent {
        var flags: CGEventFlags = []
        if modifiers.contains(.command) { flags.insert(.maskCommand) }
        if modifiers.contains(.option) { flags.insert(.maskAlternate) }
        if modifiers.contains(.shift) { flags.insert(.maskShift) }
        if modifiers.contains(.control) { flags.insert(.maskControl) }
        if let made = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(keyCode), keyDown: true) {
            made.flags = flags
            // With Shift, a layout of another script (a Ukrainian or a Greek one) names the key by
            // its own letter, and by the Latin one with Command held, which is the one AppKit's menus
            // match there too.
            if let event = NSEvent(cgEvent: made),
               event.charactersIgnoringModifiers?.lowercased() == key
                   || (modifiers.isSuperset(of: [.command, .shift])
                       && event.characters(byApplyingModifiers: .command)?.lowercased() == key) {
                return event
            }
        }
        try #require(!modifiers.contains(.shift), "a key equivalent with Shift needs the keyboard's own event for \(key) (key code \(keyCode))")
        return try dashboardKeyEvent(key, modifiers, keyCode: keyCode, in: window)
    }

    /// A key press as the application delivers one: to the key window's view hierarchy first, where
    /// the Surface's content view asks the `ShortcutRouter`, then, if nothing there consumed it, to
    /// the main menu. Returns which of the two consumed it.
    @MainActor
    fileprivate static func pressKey(
        _ key: String, _ modifiers: NSEvent.ModifierFlags, keyCode: UInt16, in window: NSWindow, mainMenu: NSMenu
    ) throws -> (window: Bool, menu: Bool) {
        let event = try keyboardEvent(key, modifiers, keyCode: keyCode, in: window)
        if window.performKeyEquivalent(with: event) { return (true, false) }
        return (false, mainMenu.performKeyEquivalent(with: event))
    }

    /// What choosing a menu item sends: its own action to its own target, as AppKit sends it, and
    /// only while the item is enabled and shown (a disabled or hidden item cannot be chosen).
    @MainActor
    fileprivate static func chooseMenuItem(
        _ client: AutomationClient, _ id: NodeId, sourceLocation: SourceLocation = #_sourceLocation
    ) throws {
        let item = try #require(
            client.renderer.registry.handle(for: id)?.menuItem, "#\(id.value) is a native menu item", sourceLocation: sourceLocation)
        try #require(
            item.isEnabled && !item.isHiddenOrHasHiddenAncestor, "menu item #\(id.value) \(item.title) can be chosen",
            sourceLocation: sourceLocation)
        let action = try #require(item.action, "menu item #\(id.value) has an action", sourceLocation: sourceLocation)
        #expect(
            NSApp.sendAction(action, to: item.target, from: item), "menu item #\(id.value) delivered its action",
            sourceLocation: sourceLocation)
    }

    /// What a click on a push-on/push-off button sends: the state flips first, then its action.
    @MainActor
    fileprivate static func clickToggle(_ button: NSButton) {
        guard button.isEnabled else { return }
        button.state = button.state == .on ? .off : .on
        NativeActivation.click(button)
    }

    /// What a click on a segment sends: the segment is selected, then the control's action sent.
    @MainActor
    fileprivate static func clickSegment(_ control: NSSegmentedControl, _ index: Int) {
        guard control.isEnabled, index < control.segmentCount else { return }
        control.selectedSegment = index
        NativeActivation.click(control)
    }

    /// A key equivalent as the menu bar shows it: the modifiers, then the key in upper case.
    @MainActor
    fileprivate static func keyEquivalentDisplay(_ item: NSMenuItem) -> String {
        guard !item.keyEquivalent.isEmpty else { return "" }
        let mask = item.keyEquivalentModifierMask
        return (mask.contains(.control) ? "⌃" : "") + (mask.contains(.option) ? "⌥" : "")
            + (mask.contains(.shift) ? "⇧" : "") + (mask.contains(.command) ? "⌘" : "") + item.keyEquivalent.uppercased()
    }

    /// The titles of `menu`'s shown items, a separator as "-".
    @MainActor
    fileprivate static func shownTitles(_ menu: NSMenu) -> [String] {
        menu.items.filter { !$0.isHidden }.map { $0.isSeparatorItem ? "-" : $0.title }
    }

    /// Every command and check item of `menu` and its submenus: not a separator, not a submenu's
    /// own title item.
    @MainActor
    fileprivate static func leafItems(_ menu: NSMenu) -> [NSMenuItem] {
        menu.items.flatMap { item -> [NSMenuItem] in
            if item.isSeparatorItem { return [] }
            if let submenu = item.submenu { return leafItems(submenu) }
            return [item]
        }
    }

    /// One line per item of `menu` and its submenus, read from the native `NSMenuItem`s: its check
    /// mark, title, key equivalent, and whether it is enabled and shown.
    @MainActor
    fileprivate static func describeMenu(_ menu: NSMenu, depth: Int = 1) -> [String] {
        menu.items.flatMap { item -> [String] in
            let indent = String(repeating: "  ", count: depth)
            if item.isSeparatorItem { return ["\(indent)  ----\(item.isHidden ? " (not shown)" : "")"] }
            let key = keyEquivalentDisplay(item)
            let line = "\(indent)\(item.state == .on ? "✓" : " ") \(item.title)\(key.isEmpty ? "" : "  [\(key)]")"
                + "  \(item.isEnabled ? "enabled" : "not enabled")\(item.isHidden ? ", not shown" : "")"
                + (item.submenu == nil ? "" : "  (submenu)")
            return [line] + (item.submenu.map { describeMenu($0, depth: depth + 1) } ?? [])
        }
    }

    /// The Buttons assistive technology reaches in the window's content (everything under the
    /// toolbar): each node of type Button whose native button the content view's accessibility
    /// tree exposes, in that tree's order. A sheet is another window and a menu or toolbar item is
    /// outside the content view, so none of theirs is counted.
    @MainActor
    fileprivate static func contentButtons(_ client: AutomationClient, in window: NSWindow) throws -> [UInt64] {
        let handles = Dictionary(client.renderer.registry.allHandles.map { (ObjectIdentifier($0.view), $0) }) { first, _ in first }
        return try exposedViews(in: window).compactMap { view -> UInt64? in
            guard let handle = handles[ObjectIdentifier(view)], handle.nodeType == .button else { return nil }
            return handle.nodeID.value
        }
    }

    /// PX-073-G14 native acceptance (window-chrome.md §§5, 6 and §10 checks 1, 2, 3, 5, 7 and 10), in
    /// the unchanged generic client over the real SSH subsystem:
    ///
    ///  - the window has an `NSToolbar` whose items are, in order, the eleven of §5.1, each the
    ///    control of its node, the last one the filter field's search field;
    ///  - the menu bar holds View and Process after the client's Edit menu, with the item titles
    ///    the server publishes; each command shortcut is the key equivalent of its menu item and of
    ///    nothing else, the focus shortcuts stay on their field or table, and ⌘R, ⌘4 and ⇧⌘T pressed
    ///    through the menu each send one event for the menu item's node;
    ///  - the process table's context menu holds Tag or Untag, Tag with Descendants and Terminate…;
    ///  - the content area's accessibility tree reaches exactly nine Buttons in the default state;
    ///  - each of the three Graphs controls (the disclosure button, the toolbar toggle, the View
    ///    menu's command) hides or shows the band with one event and leaves all three in step, and
    ///    so do the two Inspector controls;
    ///  - each sheet (Customize Layout, Terminate, the view name, Update Interval, one About) is a
    ///    sheet of the window between 400 and 500 points wide, the Terminate sheet still with the
    ///    prepared request's confirmation in it, and its Cancel or Done dismisses it and leaves
    ///    keyboard focus where it was;
    ///  - while the session is stale every toolbar item and every item of the two menus and of the
    ///    context menu is not enabled, and each shows its published state again afterwards.
    ///
    /// With `PX073G14_CAPTURE_DIR` set it also writes images of the window and of each sheet (AppKit's
    /// own drawing, never the screen), and `menus.txt` and `toolbar.txt`: a menu has no view to draw
    /// until it is opened on screen, which this test never does, and an off-screen drawing of the
    /// title bar leaves the toolbar items blank, so both are listed from their native objects.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func windowCommandsAreInTheToolbarTheMenusAndTheSheets() async throws {
        // Saved views exist only with a settings store: a fresh one, removed with its directory.
        let settings = try TestFixtureDirectory.make(prefix: "px073g14")
        defer { TestFixtureDirectory.release(settings) }
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "900", "--dashboard", "--actions", "dry-run",
                "--settings-path", settings.appendingPathComponent("srtop/settings").path,
                "--refresh-interval-ms", "500",
            ]
        ) { client in
            try await Self.exerciseWindowCommands(client)
        }
    }

    /// PX-073-G21's images, and only where `PX073G21_CAPTURE_DIR` is set (it waits out the 30 s of
    /// one question): the Terminate sheet over the window it belongs to, in a small and a large
    /// window, as a test run asks, as a real run asks (the same sheet without the test line), with a
    /// refusal and after the question expired, each in AppKit's own drawing and never the screen.
    /// The expired sheet offers Ask Again, and the question it brings is a new one.
    @Test(
        .enabled(if: ProcessInfo.processInfo.environment["PX073G21_CAPTURE_DIR"] != nil),
        .timeLimit(.minutes(4)))
    @MainActor
    func terminateSheetInEveryState() async throws {
        let variable = "PX073G21_CAPTURE_DIR"
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "900", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "500",
            ]
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.windowPagesID, NodeId(436))
            let inspector = client.controller.makeSemanticInspector()
            client.inspector = inspector
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let controller = try #require(registry.handle(for: NodeId(459))?.modelAdapter as? DialogSheetController)
            let sheet = controller.sheet
            let table = try #require((registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
            @MainActor func shownNote() -> String {
                let note = registry.view(for: NodeId(514)) as? NSTextField
                return note?.isHiddenOrHasHiddenAncestor == false ? note?.stringValue ?? "" : ""
            }
            @MainActor func select(_ pid: String) async throws {
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "PID \(pid) listed") {
                    ((try? client.semanticRows(of: NodeId(5))) ?? []).contains { $0.cells.first == pid }
                }
                let row = try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells.first == pid })
                table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "PID \(pid) inspected") {
                    (inspector.snapshot().node(NodeId(56))?.text ?? "").hasPrefix("Selected process: PID \(pid) ")
                }
            }
            @MainActor func open() async throws {
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "Terminate… offered") {
                    registry.handle(for: NodeId(436))?.menuItem?.isEnabled == true
                }
                try Self.chooseMenuItem(client, NodeId(436))
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the sheet") { controller.isPresented }
            }
            @MainActor func close() async throws {
                NativeActivation.click(try #require(registry.view(for: NodeId(464)) as? NSButton))
                try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the sheet closed") { !controller.isPresented }
            }
            /// The window with its sheet over it, in both appearances and two sizes.
            @MainActor func capture(_ name: String) async throws {
                guard let directory = ProcessInfo.processInfo.environment[variable] else { return }
                for (size, width, height) in [("small", 900.0, 600.0), ("large", 1728.0, 1084.0)] {
                    window.setFrame(NSRect(x: 40, y: 40, width: width, height: height), display: true)
                    try await Task.sleep(for: .milliseconds(300))
                    for (appearance, native) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
                        @MainActor func drawing(_ target: NSWindow) throws -> NSBitmapImageRep {
                            target.appearance = NSAppearance(named: native)
                            target.contentView?.layoutSubtreeIfNeeded()
                            target.display()
                            let frame = try #require(target.contentView?.superview)
                            let bitmap = try #require(frame.bitmapImageRepForCachingDisplay(in: frame.bounds))
                            frame.cacheDisplay(in: frame.bounds, to: bitmap)
                            return bitmap
                        }
                        let (back, front) = (try drawing(window), try drawing(sheet))
                        let image = NSImage(size: back.size)
                        image.lockFocus()
                        back.draw(in: NSRect(origin: .zero, size: back.size))
                        NSColor.black.withAlphaComponent(0.25).setFill()
                        NSRect(origin: .zero, size: back.size).fill(using: .sourceOver)
                        front.draw(
                            in: NSRect(
                                x: ((back.size.width - front.size.width) / 2).rounded(),
                                y: ((back.size.height - front.size.height) / 2).rounded(),
                                width: front.size.width, height: front.size.height),
                            from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: false, hints: nil)
                        image.unlockFocus()
                        let data = image.tiffRepresentation.flatMap(NSBitmapImageRep.init(data:))?
                            .representation(using: .png, properties: [:])
                        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
                        try data?.write(to: URL(fileURLWithPath: "\(directory)/\(name)-\(size)-\(appearance).png"))
                        try front.representation(using: .png, properties: [:])?
                            .write(to: URL(fileURLWithPath: "\(directory)/sheet-\(name)-\(appearance).png"))
                    }
                }
            }

            // Asked, in a test run.
            try await select("4410")
            try await open()
            try await capture("question-test")
            // Asked, in a real run: the sheet the server publishes then is this one without the
            // test line (`the_terminate_sheet_opens_with_one_question`), which needs Linux to ask.
            let aside = try #require(registry.view(for: NodeId(575)))
            let asked = sheet.frame
            aside.isHidden = true
            sheet.contentView?.layoutSubtreeIfNeeded()
            if let content = sheet.contentView { sheet.setContentSize(content.fittingSize) }
            try await capture("question")
            aside.isHidden = false
            sheet.setFrame(asked, display: true)
            // Left alone until it expires; then asked again.
            let first = try #require(ProcessExplorerShellTests.panelConfirm(registry, 0))
            try await AsyncTestSupport.eventually(timeout: .seconds(45), description: "the question expired") {
                ProcessExplorerShellTests.panelConfirm(registry, 0) == nil
            }
            let again = try #require(registry.view(for: NodeId(84)) as? NSButton)
            try await AsyncTestSupport.eventually(timeout: .seconds(5), description: "Ask Again") {
                !again.isHiddenOrHasHiddenAncestor && again.isEnabled
            }
            #expect(shownNote() == "You did not answer within 30 seconds, so nothing was sent.")
            #expect(controller.isPresented && first.window == nil)
            try await capture("expired")
            // Where the pointer is during a double-click on Ask Again, on the screen.
            let pressed = again.convert(again.bounds, to: nil)
            let pressedOnScreen = sheet.convertToScreen(pressed)
            NativeActivation.click(again)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "asked again") {
                ProcessExplorerShellTests.panelConfirm(registry, 1)?.isEnabled == true && again.isHiddenOrHasHiddenAncestor
            }
            #expect(shownNote().isEmpty)
            // Its second click is over no part of the Terminate that came: the two are at the two
            // ends of the row.
            sheet.contentView?.layoutSubtreeIfNeeded()
            let confirm = try #require(ProcessExplorerShellTests.panelConfirm(registry, 1))
            let confirmOnScreen = sheet.convertToScreen(confirm.convert(confirm.bounds, to: nil))
            #expect(pressedOnScreen.maxX < confirmOnScreen.minX, "Ask Again \(pressedOnScreen), Terminate \(confirmOnScreen)")
            print("PX-073-G21 native: Ask Again was at \(pressedOnScreen), Terminate is at \(confirmOnScreen)")
            NativeActivation.click(confirm)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "answered") { !controller.isPresented }
            let outcome = try #require(registry.view(for: NodeId(88)) as? NSTextField)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector's line") {
                !outcome.isHiddenOrHasHiddenAncestor && outcome.stringValue.hasPrefix("Test: rdash-busy (PID 4410) ")
            }
            window.setFrame(NSRect(x: 40, y: 40, width: 1728, height: 1084), display: true)
            try await Task.sleep(for: .milliseconds(300))
            _ = try Self.captureWindowImage(window, name: "outcome-in-the-inspector", variable: variable)
            // Refused.
            try await select("1")
            try await open()
            #expect(shownNote() == "This process belongs to another user (UID 0); this server only terminates those of its own account (UID 1001).")
            try await capture("refused")
            try await close()
        }
    }

    /// The body of `windowCommandsAreInTheToolbarTheMenusAndTheSheets`.
    @MainActor
    fileprivate static func exerciseWindowCommands(_ client: AutomationClient) async throws {
        try await client.waitUntilReady(
            NodeId(5), Self.windowPagesID, Self.chromeToolbarID, Self.chromeViewMenuID, Self.chromeProcessMenuID, NodeId(474))
        let inspector = client.controller.makeSemanticInspector()
        client.inspector = inspector
        let registry = client.renderer.registry
        let window = try #require(registry.allHandles.compactMap(\.window).first)
        SurfacePresentation.forHostApplication().present(window)
        client.renderer.layoutRenderer.shortcutRouter.isWindowKey = { $0 === window }
        let capturing = ProcessInfo.processInfo.environment[Self.chromeCaptureVariable] != nil
        var report: [String] = []
        @MainActor func note(_ line: String) {
            report.append(line)
            print("PX-073-G14 native: \(line)")
        }
        @MainActor func settle(_ size: NSSize) async throws {
            window.setFrame(NSRect(origin: NSPoint(x: 40, y: 40), size: size), display: true)
            window.contentView?.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(200))
            window.contentView?.layoutSubtreeIfNeeded()
        }
        @MainActor func capture(_ target: NSWindow, _ name: String) throws {
            if let image = try Self.captureWindowImage(target, name: name, variable: Self.chromeCaptureVariable) {
                print("PX-073-G14 image: \(image)")
            }
        }
        @MainActor func view(_ id: NodeId) throws -> NSView {
            try #require(registry.view(for: id), "#\(id.value) is mounted")
        }
        @MainActor func button(_ id: NodeId) throws -> NSButton {
            try #require(registry.view(for: id) as? NSButton, "#\(id.value) is a native button")
        }
        @MainActor func menuItem(_ id: NodeId) throws -> NSMenuItem {
            try #require(registry.handle(for: id)?.menuItem, "#\(id.value) is a native menu item")
        }
        @MainActor func label(_ id: NodeId) -> String { inspector.snapshot().node(id)?.label ?? "" }
        /// Waits for `count` more events than `sent`, then checks that no further one follows.
        @MainActor func expectEvents(_ count: Int, after sent: Int, _ what: String) async throws {
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "\(what): \(count) event(s)") {
                client.tap.events.count >= sent + count
            }
            try await Task.sleep(for: .milliseconds(100))
            #expect(client.tap.events.count == sent + count, "\(what) sent \(client.tap.events.count - sent) event(s)")
        }
        try await settle(NSSize(width: 1728, height: 1084))

        // The busy worker selected, as a click selects it: Tag and Terminate… apply to it.
        let tableView = try #require((try view(NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "PID 4410 listed") {
            ((try? client.semanticRows(of: NodeId(5))) ?? []).contains { $0.cells.first == "4410" }
        }
        let busy = try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells.first == "4410" })
        tableView.selectRowIndexes(IndexSet(integer: busy), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "PID 4410 inspected, Terminate… offered") {
            let tree = inspector.snapshot()
            return (tree.node(NodeId(56))?.text ?? "").hasPrefix("Selected process: PID 4410 ")
                && tree.node(NodeId(436))?.state.enabled == true && tree.node(NodeId(432))?.state.enabled == true
                // The inspector's buttons are shown by the window's own commit, which follows.
                && registry.view(for: NodeId(328))?.isHiddenOrHasHiddenAncestor == false
        }

        // 1. The toolbar: the window's `NSToolbar`, its items the nodes' controls, in order.
        let toolbarController = try #require(registry.handle(for: Self.chromeToolbarID)?.modelAdapter as? ToolbarController)
        let toolbar = toolbarController.toolbar
        #expect(window.toolbar === toolbar, "the window's toolbar is the Toolbar node's")
        #expect(toolbar.isVisible)
        #expect(toolbarController.shownNodeIDs == Self.chromeToolbarItems.map(\.id), "\(toolbarController.shownNodeIDs)")
        let identifiers = Self.chromeToolbarItems.map {
            $0.id == Self.chromeToolbarSpacerID ? NSToolbarItem.Identifier.flexibleSpace : ToolbarController.itemIdentifier(for: $0.id)
        }
        try #require(toolbar.items.map(\.itemIdentifier) == identifiers, "toolbar items \(toolbar.items.map(\.itemIdentifier.rawValue))")
        #expect(toolbar.visibleItems?.isEmpty == false, "the toolbar shows items at \(window.frame.width) pt")
        var toolbarLines: [String] = []
        for (index, entry) in Self.chromeToolbarItems.enumerated() {
            let item = toolbar.items[index]
            guard entry.id != Self.chromeToolbarSpacerID else {
                toolbarLines.append("\(index + 1). flexible space")
                continue
            }
            let handle = try #require(registry.handle(for: entry.id), "#\(entry.id.value) is mounted")
            #expect(handle.toolbarItem === item, "item \(index) is node #\(entry.id.value)'s")
            #expect(handle.shellPlacement == .toolbarItem, "#\(entry.id.value)")
            #expect(item.label == entry.label, "item \(index): \(item.label)")
            // An item AppKit has no room for is in the overflow menu, by its own entry there, and
            // its control may then be in no window (a screen narrower than the window asked for).
            if toolbar.visibleItems?.contains(item) == true {
                #expect(handle.view.window === window, "#\(entry.id.value)'s control is in the window's title bar")
            } else {
                let overflow = item.menuFormRepresentation
                #expect(overflow?.title == entry.label && (overflow?.action != nil || overflow?.submenu != nil),
                        "#\(entry.id.value) is in the overflow menu: \(overflow?.title ?? "no entry")")
            }
            #expect(window.contentView.map { !handle.view.isDescendant(of: $0) } == true, "#\(entry.id.value) is not in the content")
            toolbarLines.append(
                "\(index + 1). #\(entry.id.value) \"\(item.label)\" \(item.isEnabled ? "enabled" : "not enabled"); "
                    + "item \(type(of: item)), control \(type(of: handle.view)); tooltip \"\(item.toolTip ?? "")\"")
        }
        let search = try #require(toolbar.items.last as? NSSearchToolbarItem, "the last item is a search item")
        #expect(search.searchField === registry.view(for: Self.chromeFilterFieldID), "the search field is node 26's editor")
        #expect(try view(NodeId(335)) is SemanticChoiceGroupView)
        #expect(try view(NodeId(339)) is SemanticSelectButton)
        note("toolbar: \(toolbar.items.count) items in order \(toolbarController.shownNodeIDs.map(\.value)); search field is node 26's")

        // 4 (before anything is changed). The content area's Buttons, in the default state.
        let contentButtons = try Self.contentButtons(client, in: window)
        #expect(contentButtons.sorted() == Self.chromeContentButtonIDs.sorted(), "content buttons \(contentButtons)")
        #expect(contentButtons.count == 10, "\(contentButtons.count) buttons in the content area")
        note("content area buttons reachable in the accessibility tree: \(contentButtons.count) \(contentButtons)")

        // 2. The menu bar: View and Process after the client's Edit menu.
        let menuBar = MenuBarSeam(keyWindow: window)
        defer { menuBar.restore() }
        #expect(menuBar.main.items.map(\.title) == ["SRUI", "File", "Edit", "View", "Process", "Window"])
        let viewMenu = try #require(registry.handle(for: Self.chromeViewMenuID)?.menu)
        let processMenu = try #require(registry.handle(for: Self.chromeProcessMenuID)?.menu)
        #expect(menuBar.main.item(at: 3)?.submenu === viewMenu && menuBar.main.item(at: 4)?.submenu === processMenu)
        for (id, titles) in Self.chromeMenuTitles {
            let menu = try #require(registry.handle(for: id)?.menu, "#\(id.value) is a native menu")
            var shown = Self.shownTitles(menu)
            if id == NodeId(376) {
                // Sort By: one item is checked, and it is the one whose title carries a direction.
                let marked = menu.items.filter { $0.title.hasSuffix("↑") || $0.title.hasSuffix("↓") }
                #expect(marked.count <= 1 && menu.items.filter { $0.state == .on } == marked, "Sort By: \(shown)")
                shown = shown.map { $0.replacingOccurrences(of: " ↑", with: "").replacingOccurrences(of: " ↓", with: "") }
            }
            #expect(shown == titles, "menu #\(id.value) \(menu.title): \(shown)")
        }
        // A Toggle is a check item, a Button a command: the checked ones in the default state.
        // (Update Interval: this srtop samples every 500 ms.)
        for (id, checked) in [(347, true), (348, false), (369, true), (371, false), (400, true), (414, true)] {
            #expect(try menuItem(NodeId(UInt64(id))).state == (checked ? .on : .off), "#\(id) checked: \(checked)")
        }
        // Each command shortcut is its menu item's key equivalent, shown by the menu, and no
        // other item of the two menus has one.
        for shortcut in Self.chromeShortcuts {
            let item = try menuItem(shortcut.item)
            #expect(item.keyEquivalent.lowercased() == shortcut.key, "#\(shortcut.item.value) \(item.title): \(item.keyEquivalent)")
            #expect(
                item.keyEquivalentModifierMask.intersection([.command, .option, .shift, .control]) == shortcut.modifiers,
                "#\(shortcut.item.value) \(item.title)")
            #expect(registry.handle(for: shortcut.item)?.menuKeyEquivalent?.displayString == shortcut.display, "#\(shortcut.item.value)")
            #expect(inspector.snapshot().node(shortcut.item)?.shortcutDisplay == shortcut.display, "#\(shortcut.item.value)")
        }
        let withKeys = (Self.leafItems(viewMenu) + Self.leafItems(processMenu)).filter { !$0.keyEquivalent.isEmpty }
        #expect(withKeys.count == Self.chromeShortcuts.count, "items with a key equivalent: \(withKeys.map(\.title))")
        // The focus shortcuts stay on their field or table, and the shell's controls, which are
        // not shown, carry none.
        let tree = inspector.snapshot()
        for focus in Self.chromeFocusShortcuts {
            #expect(tree.node(focus.node)?.shortcutDisplay == focus.display, "#\(focus.node.value)")
        }
        let menuItems = Set(Self.chromeShortcuts.map(\.item)), focusNodes = Set(Self.chromeFocusShortcuts.map(\.node))
        let dialogKeys = Set(["return", "escape"])
        let others = tree.nodes.filter { node in
            guard let shortcut = node.shortcut else { return false }
            return !menuItems.contains(node.id) && !focusNodes.contains(node.id) && !dialogKeys.contains(shortcut)
        }
        #expect(others.isEmpty, "other nodes with a shortcut: \(others.map { "#\($0.id.value) \($0.shortcut ?? "")" })")

        // The window opens sorted by CPU (PX-073-G17), so ⌘4 reverses that order.
        #expect(try menuItem(NodeId(380)).title == "CPU ↓")
        // ⌘R, ⌘4 and ⇧⌘T through the menu bar: the window's own shortcut routing takes none of
        // them, the main menu fires each, and each sends one event for its menu item's node.
        let presses: [(String, NSEvent.ModifierFlags, UInt16, NodeId, TypeRef)] = [
            ("r", [.command], 15, NodeId(344), .EVENT_ACTIVATE),
            ("4", [.command], 21, NodeId(380), .EVENT_VALUE_CHANGED),
            ("t", [.command, .shift], 17, NodeId(432), .EVENT_ACTIVATE),
        ]
        for (key, modifiers, keyCode, node, type) in presses {
            let sent = client.tap.events.count
            let pressed = try Self.pressKey(key, modifiers, keyCode: keyCode, in: window, mainMenu: menuBar.main)
            #expect(!pressed.window && pressed.menu, "\(key): window \(pressed.window), menu \(pressed.menu)")
            try await expectEvents(1, after: sent, "the key equivalent of #\(node.value)")
            #expect(client.tap.events.last?.wire.nodeID == node.value, "the event names #\(node.value)")
            #expect(client.tap.events.last?.wire.eventType == AutomationWireTap.wireType(type), "#\(node.value)")
        }
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "sorted by CPU, the Sort By item checked") {
            (try? menuItem(NodeId(380)))?.state == .on && (try? menuItem(NodeId(380)))?.title == "CPU ↑"
                && (try? menuItem(NodeId(377)))?.state == .off
        }
        note("menus: \(Self.chromeShortcuts.count) key equivalents \(Self.chromeShortcuts.map(\.display)); "
            + "⌘R, ⌘4 and ⇧⌘T each sent one event for nodes 344, 380 and 432 through the main menu")

        // The focus shortcuts are still their field's or table's own: the window's shortcut routing
        // takes each, keyboard focus moves there, and nothing is sent.
        let focusKeys: [(NodeId, String, NSEvent.ModifierFlags, UInt16)] = [
            (NodeId(26), "f", [.command, .option], 3), (NodeId(43), "f", [.command], 3),
            (NodeId(5), "l", [.command], 37), (NodeId(60), "i", [.command], 34),
        ]
        for (node, key, modifiers, keyCode) in focusKeys {
            let sent = client.tap.events.count
            let pressed = try Self.pressKey(key, modifiers, keyCode: keyCode, in: window, mainMenu: menuBar.main)
            #expect(pressed.window && !pressed.menu, "#\(node.value): window \(pressed.window), menu \(pressed.menu)")
            let target = try view(node)
            let responder = window.firstResponder
            let inTarget = (responder as? NSView).map { $0 === target || $0.isDescendant(of: target) } == true
            let editsTarget = ((responder as? NSText)?.delegate as? NSView) === target
            #expect(inTarget || editsTarget, "#\(node.value) has keyboard focus after its shortcut: \(String(describing: responder))")
            #expect(client.tap.events.count == sent, "the focus shortcut of #\(node.value) sends nothing")
        }
        note("focus shortcuts \(Self.chromeFocusShortcuts.map(\.display)) each moved keyboard focus to nodes \(focusKeys.map(\.0.value)) and sent nothing")

        // 3. The process table's context menu: the recording command and the three others.
        let context = try #require(tableView.menu, "the process table has a context menu")
        #expect(context === registry.handle(for: Self.chromeContextMenuID)?.menu)
        #expect(Self.shownTitles(context) == ["Start Recording", "-", "Tag or Untag", "Tag with Descendants", "-", "Terminate…"])
        #expect(Self.leafItems(context).allSatisfy { $0.isEnabled && $0.keyEquivalent.isEmpty })

        // 5. The three Graphs controls, each used once: one event, the band hidden or shown,
        // nothing rebuilt, and all three in step.
        let band = try view(Self.windowGraphBandID)
        let disclosure = try button(Self.windowGraphsToggleID)
        let graphsToggle = try button(Self.chromeToolbarGraphsID)
        let handles = registry.allHandles.count
        @MainActor func graphsInStep(_ shown: Bool) -> Bool {
            label(Self.windowGraphsToggleID) == (shown ? "Hide graphs" : "Show graphs")
                && disclosure.accessibilityLabel() == (shown ? "Hide graphs" : "Show graphs")
                && inspector.snapshot().node(Self.chromeToolbarGraphsID)?.value == .bool(shown)
                && graphsToggle.state == (shown ? .on : .off)
                && registry.handle(for: Self.chromeMenuGraphsID)?.menuItem?.title == (shown ? "Hide Graphs" : "Show Graphs")
                && band.isHiddenOrHasHiddenAncestor == !shown
        }
        #expect(graphsInStep(true), "the graphs are shown at first")
        var shown = true
        for control in ["the disclosure button", "the toolbar toggle", "the View menu's command", "the toolbar toggle"] {
            let sent = client.tap.events.count
            switch control {
            case "the disclosure button": NativeActivation.click(disclosure)
            case "the toolbar toggle": Self.clickToggle(graphsToggle)
            default: try Self.chooseMenuItem(client, Self.chromeMenuGraphsID)
            }
            shown.toggle()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "graphs \(shown ? "shown" : "hidden") by \(control), all three controls in step") {
                graphsInStep(shown)
            }
            try await expectEvents(1, after: sent, "Graphs by \(control)")
            #expect(try view(Self.windowGraphBandID) === band && registry.allHandles.count == handles, "\(control) rebuilt nothing")
            note("graphs \(shown ? "shown" : "hidden") by \(control): button \"\(label(Self.windowGraphsToggleID))\", toolbar toggle "
                + "\(graphsToggle.state == .on ? "on" : "off"), menu item \"\((try? menuItem(Self.chromeMenuGraphsID))?.title ?? "")\"")
        }
        #expect(shown, "the graphs are shown again")

        // The two Inspector controls likewise.
        let inspectorPane = try view(Self.windowProcessInspectorID)
        let inspectorToggle = try button(Self.chromeToolbarInspectorID)
        @MainActor func inspectorInStep(_ shown: Bool) -> Bool {
            inspector.snapshot().node(Self.chromeToolbarInspectorID)?.value == .bool(shown)
                && inspectorToggle.state == (shown ? .on : .off)
                && registry.handle(for: Self.chromeMenuInspectorID)?.menuItem?.title == (shown ? "Hide Inspector" : "Show Inspector")
                && inspectorPane.isHiddenOrHasHiddenAncestor == !shown
        }
        #expect(inspectorInStep(true), "the inspector is shown at first")
        for control in ["the toolbar toggle", "the View menu's command"] {
            let sent = client.tap.events.count
            if control == "the toolbar toggle" {
                Self.clickToggle(inspectorToggle)
            } else {
                try Self.chooseMenuItem(client, Self.chromeMenuInspectorID)
            }
            shown.toggle()
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "inspector \(shown ? "shown" : "hidden") by \(control), both controls in step") {
                inspectorInStep(shown)
            }
            try await expectEvents(1, after: sent, "Inspector by \(control)")
            note("inspector \(shown ? "shown" : "hidden") by \(control): toolbar toggle \(inspectorToggle.state == .on ? "on" : "off"), "
                + "menu item \"\((try? menuItem(Self.chromeMenuInspectorID))?.title ?? "")\"")
        }
        #expect(shown, "the inspector is shown again")

        if capturing {
            // A few samples more, so the graphs have a trace to show.
            try await Task.sleep(for: .seconds(4))
            try await settle(NSSize(width: 1728, height: 1084))
            try capture(window, "window-1728x1084-toolbar")
        }

        // 6. The sheets. Keyboard focus is in the table when each opens and when it has closed.
        #expect(window.makeFirstResponder(tableView))
        @MainActor func controller(_ dialog: NodeId) throws -> DialogSheetController {
            try #require(registry.handle(for: dialog)?.modelAdapter as? DialogSheetController, "#\(dialog.value) is a sheet")
        }
        /// Waits until `dialog` is presented as a sheet of the window and returns its window.
        @MainActor func presented(_ name: String, _ dialog: NodeId) async throws -> NSWindow {
            let sheet = try controller(dialog).sheet
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the \(name) sheet is presented on the window") {
                (try? controller(dialog).isPresented) == true && sheet.sheetParent === window
            }
            #expect(window.attachedSheet === sheet, "\(name) is the window's sheet")
            return sheet
        }
        /// The width of the sheet's content (its alignment rect), which is what a reader sees.
        @MainActor func expectWidth(_ name: String, _ sheet: NSWindow) throws {
            let content = try #require(sheet.contentView)
            content.layoutSubtreeIfNeeded()
            let size = content.alignmentRect(forFrame: content.frame).size
            #expect(Self.chromeSheetWidths.contains(size.width), "\(name): the sheet is \(size.width) pt wide, not in \(Self.chromeSheetWidths)")
            note("sheet \(name): content \(size.width) x \(size.height) pt; sheet window \(sheet.frame.width) x \(sheet.frame.height) pt")
        }
        /// Presses the sheet's own Cancel or Done button and waits until the sheet has ended.
        @MainActor func dismiss(_ name: String, _ dialog: NodeId, by closing: NodeId) async throws {
            let sheet = try controller(dialog).sheet
            let control = try button(closing)
            #expect(control.window === sheet, "\(name): #\(closing.value) is in the sheet")
            NativeActivation.click(control)
            try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the \(name) sheet is dismissed") {
                (try? controller(dialog).isPresented) == false && window.attachedSheet == nil
            }
            #expect(window.firstResponder === tableView, "\(name): keyboard focus is in the table after the sheet: \(String(describing: window.firstResponder))")
            #expect(inspector.snapshot().node(dialog)?.state.visibility == .visibilityHidden, "\(name): the Dialog is dismissed")
        }

        /// The sheet's buttons that carry a dialog key answer it natively: the one with `return` is
        /// the sheet window's default button, the one with `escape` has Escape as its key
        /// equivalent. (AppKit takes the Return key equivalent off a default button while its window
        /// is not key, as a test host's never is, so the window's default button cell is what says
        /// which button Return presses.)
        @MainActor func expectDialogKeys(_ name: String, _ sheet: NSWindow, _ buttons: [(NodeId, String)]) throws {
            for (id, key) in buttons {
                let native = try button(id)
                #expect(inspector.snapshot().node(id)?.shortcut == key, "\(name): #\(id.value)")
                #expect(registry.handle(for: id)?.dialogKey == (key == "return" ? .return : .escape), "\(name): #\(id.value)")
                if key == "return" {
                    #expect(sheet.defaultButtonCell === native.cell, "\(name): #\(id.value) \(native.title) is the sheet's default button")
                } else {
                    #expect(native.keyEquivalent == "\u{1b}", "\(name): #\(id.value) \(native.title) answers Escape")
                }
            }
        }

        // Customize Layout…: the Meters list; a row selected enables its controls.
        try Self.chooseMenuItem(client, NodeId(408))
        var sheet = try await presented("Customize Layout", NodeId(447))
        let layoutList = try #require((try view(NodeId(449)) as? NSScrollView)?.documentView as? NSTableView)
        #expect(layoutList.window === sheet)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the Meters list") { layoutList.numberOfRows == 6 }
        layoutList.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the selected row's controls") {
            let tree = inspector.snapshot()
            return [451, 453, 454].allSatisfy { tree.node(NodeId($0))?.state.enabled == true }
                && tree.node(NodeId(451))?.value == .bool(true)
        }
        try expectDialogKeys("Customize Layout", sheet, [(NodeId(458), "escape")])
        try expectWidth("Customize Layout", sheet)
        try capture(sheet, "sheet-customize-layout")
        try await dismiss("Customize Layout", NodeId(447), by: NodeId(458))

        // Terminate…: one question with Cancel and Terminate (PX-073-G21). Opening it prepares;
        // Return answers nothing in it, and Escape is Cancel's.
        try Self.chooseMenuItem(client, NodeId(436))
        sheet = try await presented("Terminate", NodeId(459))
        @MainActor func actionStatus() -> String { inspector.snapshot().node(NodeId(87))?.text ?? "" }
        let askAgain = try button(NodeId(84))
        #expect(askAgain.window === sheet && askAgain.isHiddenOrHasHiddenAncestor && askAgain.title == "Ask Again", "\(askAgain.title)")
        let confirm = try #require(ProcessExplorerShellTests.panelConfirm(registry, 0), "the question is there at once")
        let cancel = try button(NodeId(464))
        #expect(confirm.window === sheet && confirm.isEnabled && confirm.title == "Terminate", "\(confirm.title)")
        #expect(confirm.superview === cancel.superview, "Cancel and Terminate are one button row")
        #expect(cancel.title == "Cancel" && cancel.isEnabled)
        #expect(actionStatus().hasPrefix("Prepared #1: terminate PID 4410 · rdash-busy (dry run)"))
        try expectDialogKeys("Terminate", sheet, [(NodeId(464), "escape")])
        // Marked as destructive, by the standard role, and said so to assistive technology's user
        // by its title and help.
        #expect(confirm.hasDestructiveAction, "the destructive role is shown as AppKit shows it")
        #expect(confirm.accessibilityHelp() == "This is a test: nothing is sent to the process.")
        // Return as a user presses it, the sheet being the key window.
        let router = client.renderer.layoutRenderer.shortcutRouter
        router.isWindowKey = { [sheet] in $0 === sheet }
        @MainActor func pressReturn() throws -> Bool {
            sheet.performKeyEquivalent(with: try Self.keyboardEvent("\r", [], keyCode: 36, in: sheet))
        }
        let waiting = actionStatus(), confirmSent = client.tap.events.count
        #expect(try !pressReturn(), "nothing in the Terminate sheet takes Return")
        // Nor does AppKit's own default button, which Return presses where no view sees the key.
        #expect(sheet.defaultButtonCell == nil || sheet.defaultButtonCell !== confirm.cell, "Terminate is not the default button")
        #expect(confirm.keyEquivalent != "\r", "Terminate does not answer Return itself")
        try await expectEvents(0, after: confirmSent, "Return while the question waits")
        #expect(actionStatus() == waiting && ProcessExplorerShellTests.panelConfirm(registry, 0) === confirm,
                "the question still waits: \(actionStatus())")
        try expectWidth("Terminate", sheet)
        // The sheet says it once: the title, whose process it is and what Terminate does, and that
        // this is a test. The reason (514) and the status line (87) are not shown.
        @MainActor func sheetTexts() -> [UInt64: String] {
            let texts = registry.allHandles.filter { handle in
                handle.nodeType == .text && handle.view.window === sheet && !handle.view.isHiddenOrHasHiddenAncestor
                    && !((handle.view as? NSTextField)?.stringValue ?? "").isEmpty
            }
            return Dictionary(uniqueKeysWithValues: texts.map { ($0.nodeID.value, ($0.view as? NSTextField)?.stringValue ?? "") })
        }
        let question = ProcessExplorerShellTests.panelQuestion(registry, 0)
        #expect(question == "Owned by srui (UID 1001). Terminate asks it to quit (SIGTERM); it may take a moment, or refuse.", "\(question)")
        #expect(sheetTexts().values.sorted() == [
            "Terminate rdash-busy (PID 4410)?", question, "This is a test: nothing is sent to the process.",
        ].sorted(), "the sheet's texts: \(sheetTexts())")
        #expect(sheetTexts()[460] != nil && sheetTexts()[575] != nil && sheetTexts()[514] == nil && sheetTexts()[87] == nil)
        note("Terminate: the sheet shows \(sheetTexts().values.sorted()); Terminate's key equivalent \"\(confirm.keyEquivalent)\"")
        try capture(sheet, "sheet-terminate")
        // Escape is Cancel: the question is withdrawn and nothing was asked of the process.
        let escapeSent = client.tap.events.count
        #expect(try sheet.performKeyEquivalent(with: Self.keyboardEvent("\u{1b}", [], keyCode: 53, in: sheet)), "Escape is Cancel's")
        try await expectEvents(1, after: escapeSent, "Escape in the Terminate sheet")
        #expect(client.tap.events.last?.wire.nodeID == 464)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the question withdrawn and the sheet dismissed") {
            actionStatus() == "Cancelled #1: nothing was requested" && window.attachedSheet == nil
                && ProcessExplorerShellTests.panelConfirm(registry, 0) == nil
        }
        router.isWindowKey = { $0 === window }

        // The context menu's Terminate… on a row that was not the selected one: the menu, opened by
        // a right-click as AppKit opens it, selects that row, and the command that follows at once
        // asks about it. Terminate closes the sheet, and the inspector says what came of it.
        @MainActor func openContextMenu(on pid: String) throws {
            let row = try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells.first == pid }, "PID \(pid) is listed")
            #expect(!tableView.selectedRowIndexes.contains(row), "PID \(pid) is not the selected row")
            tableView.scrollRowToVisible(row)
            let rect = tableView.rect(ofRow: row)
            let click = try #require(NSEvent.mouseEvent(
                with: .rightMouseDown, location: tableView.convert(NSPoint(x: rect.minX + 20, y: rect.midY), to: nil),
                modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                clickCount: 1, pressure: 1))
            // AppKit names the clicked row, then asks the menu's delegate before it shows the menu.
            #expect(tableView.menu(for: click) === context && tableView.clickedRow == row)
            context.delegate?.menuNeedsUpdate?(context)
            #expect(tableView.selectedRowIndexes == IndexSet(integer: row), "the menu selected the row it opened on")
        }
        try openContextMenu(on: "4401")
        try Self.chooseMenuItem(client, NodeId(441))
        sheet = try await presented("Terminate, another row", NodeId(459))
        #expect(inspector.snapshot().node(NodeId(460))?.text == "Terminate bash (PID 4401)?")
        NativeActivation.click(try #require(ProcessExplorerShellTests.panelConfirm(registry, 1), "a question about the clicked row"))
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the answered sheet is dismissed") {
            (try? controller(NodeId(459)).isPresented) == false && window.attachedSheet == nil
        }
        let outcome = try #require(try view(NodeId(88)) as? NSTextField)
        try await AsyncTestSupport.eventually(timeout: .seconds(15), description: "the inspector's line") {
            outcome.stringValue == "Test: bash (PID 4401) would have been asked to quit. Nothing was sent."
                && !outcome.isHiddenOrHasHiddenAncestor && outcome.window === window
        }
        note("Terminate, answered: \"\(outcome.stringValue)\"")
        // A row that cannot be terminated: the reason, and only the way out.
        try openContextMenu(on: "1")
        try Self.chooseMenuItem(client, NodeId(441))
        sheet = try await presented("Terminate, refused", NodeId(459))
        let refusedTitle = inspector.snapshot().node(NodeId(460))?.text ?? ""
        #expect(refusedTitle.hasPrefix("Cannot terminate ") && refusedTitle.hasSuffix("(PID 1)"), "\(refusedTitle)")
        #expect(cancel.title == "Close" && !sheetTexts()[514, default: ""].isEmpty)
        #expect(ProcessExplorerShellTests.panelConfirm(registry, 2) == nil && askAgain.isHiddenOrHasHiddenAncestor)
        try capture(sheet, "sheet-terminate-refused")
        try await dismiss("Terminate, refused", NodeId(459), by: NodeId(464))
        tableView.selectRowIndexes(
            IndexSet(integer: try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells.first == "4410" })),
            byExtendingSelection: false)
        #expect(window.makeFirstResponder(tableView))
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "PID 4410 inspected again") {
            (inspector.snapshot().node(NodeId(56))?.text ?? "").hasPrefix("Selected process: PID 4410 ")
        }

        // Save as New View…, Update Interval › Other… and one About, each opened and cancelled.
        let otherSheets: [(String, NodeId, NodeId, String, NodeId, [(NodeId, String)], String)] = [
            ("view name", NodeId(423), NodeId(465), "Save as New View", NodeId(468),
             [(NodeId(469), "return"), (NodeId(468), "escape")], "sheet-view-name"),
            ("Update Interval", NodeId(355), NodeId(470), "Update Interval", NodeId(473),
             [(NodeId(474), "return"), (NodeId(473), "escape")], "sheet-update-interval"),
            ("About the CPU figures", NodeId(246), NodeId(316), "About the CPU figures", NodeId(318),
             [(NodeId(318), "return")], "sheet-about-cpu"),
        ]
        for (name, opener, dialog, title, done, keys, file) in otherSheets {
            if registry.handle(for: opener)?.menuItem != nil {
                try Self.chooseMenuItem(client, opener)
            } else {
                NativeActivation.click(try button(opener))
            }
            sheet = try await presented(name, dialog)
            #expect(label(dialog) == title, "\(name): \(label(dialog))")
            try expectDialogKeys(name, sheet, keys)
            try expectWidth(name, sheet)
            if dialog == NodeId(316) {
                // PX-073-G15, second round (item 14): an About sheet opens with its title, and its
                // Done is at the right of its button row, after a Spacer, like every other sheet's.
                let children = inspector.snapshot().node(dialog)?.childIDs ?? []
                let titleText = try #require(try view(NodeId(563)) as? NSTextField, "the About sheet's title is a Text")
                let doneButton = try button(done)
                let content = try #require(sheet.contentView)
                #expect(children.first == NodeId(563) && children.last == NodeId(564), "\(name): children \(children.map(\.value))")
                #expect(inspector.snapshot().node(NodeId(564))?.childIDs == [NodeId(565), done], "\(name): the button row is a Spacer, then Done")
                #expect(titleText.stringValue == title && titleText.window === sheet && !titleText.isHiddenOrHasHiddenAncestor, "\(name): \(titleText.stringValue)")
                let (titleFrame, doneFrame) = (titleText.convert(titleText.bounds, to: content), doneButton.convert(doneButton.bounds, to: content))
                let insideWidth = content.alignmentRect(forFrame: content.frame).width
                #expect(doneFrame.midX > content.bounds.midX && content.bounds.maxX - doneFrame.maxX < insideWidth / 4,
                        "\(name): Done is at the right: \(doneFrame) in \(content.bounds)")
                #expect(content.isFlipped ? titleFrame.minY < doneFrame.minY : titleFrame.minY > doneFrame.maxY, "\(name): the title is above Done")
                note("sheet \(name): title \"\(titleText.stringValue)\" at x \(Int(titleFrame.minX))..\(Int(titleFrame.maxX)); Done at x \(Int(doneFrame.minX))..\(Int(doneFrame.maxX)) of \(Int(content.bounds.width))")
            }
            try capture(sheet, file)
            try await dismiss(name, dialog, by: done)
        }

        // 7. While the session is stale (the client's own status line, as a lost transport sets
        // it), every toolbar item and every item of the menus is not enabled; live again, each
        // shows what the server published.
        let leaves = Self.leafItems(viewMenu) + Self.leafItems(processMenu) + Self.leafItems(context)
        // Every command and check item is wired: it has an action and a target of its own.
        let unwired = leaves.filter { $0.action == nil || $0.target == nil }.map(\.title)
        #expect(unwired.isEmpty, "menu items with no action or target: \(unwired)")
        let toolbarHandles = try Self.chromeToolbarItems.filter { $0.id != Self.chromeToolbarSpacerID }.map {
            try #require(registry.handle(for: $0.id))
        }
        @MainActor func controlEnabled(_ handle: RenderHandle) -> Bool {
            (handle.view as? NSControl)?.isEnabled ?? (handle.view as? SemanticChoiceGroupView)?.isEnabled ?? true
        }
        let publishedItems = leaves.map(\.isEnabled), publishedControls = toolbarHandles.map(controlEnabled)
        #expect(publishedItems.contains(true) && publishedControls.allSatisfy { $0 }, "live: \(publishedControls)")
        client.renderer.setSessionWindowStatus("disconnected — showing data from revision \(client.applier.lastAppliedRevision.value) (stale)")
        let staleItems = leaves.filter(\.isEnabled).map(\.title)
        let staleControls = toolbarHandles.filter { controlEnabled($0) || $0.toolbarItem?.isEnabled != false }.map(\.nodeID.value)
        let staleSent = client.tap.events.count
        NativeActivation.click(try button(Self.chromeToolbarPauseID))
        let stalePress = try Self.pressKey("r", [.command], keyCode: 15, in: window, mainMenu: menuBar.main)
        try await Task.sleep(for: .milliseconds(300))
        let sentWhileStale = client.tap.events.count - staleSent
        client.renderer.setSessionWindowStatus(nil)
        #expect(staleItems.isEmpty, "menu items enabled while stale: \(staleItems)")
        #expect(staleControls.isEmpty, "toolbar items enabled while stale: \(staleControls)")
        #expect(sentWhileStale == 0 && !stalePress.window, "a click and ⌘R while stale sent \(sentWhileStale) event(s)")
        #expect(leaves.map(\.isEnabled) == publishedItems && toolbarHandles.map(controlEnabled) == publishedControls,
                "live again, every item shows its published state")
        note("stale: \(leaves.count) menu items and \(toolbarHandles.count) toolbar items not enabled, a click and ⌘R sent nothing; "
            + "live again \(publishedItems.filter { $0 }.count) menu items enabled as published")

        let settled = try await client.waitForSettlement(of: client.tap.events.count)
        #expect(settled.allSatisfy { $0.ack.status == .processed }, "every event was processed")

        // The evidence: the report, and the menus and the toolbar as their native objects state them.
        var menus: [String] = ["View"]
        menus += Self.describeMenu(viewMenu)
        menus.append("Process")
        menus += Self.describeMenu(processMenu)
        menus.append("Process table context menu")
        menus += Self.describeMenu(context)
        // At 760 points wide: the window's least height here, and what the toolbar still shows (AppKit
        // puts the items that do not fit in its overflow menu). Recorded, not asserted: the layout
        // at this size is `windowRegionsMatchTheApprovedLayoutAtBothSizes`'s.
        try await settle(NSSize(width: 760, height: 560))
        let visibleItems = (toolbar.visibleItems ?? []).map { $0.label.isEmpty ? "(space)" : $0.label }
        note("asked for 760 x 560: window \(window.frame.width) x \(window.frame.height) pt; the toolbar shows "
            + "\(visibleItems.count) of its \(toolbar.items.count) items: \(visibleItems)")
        try capture(window, "window-760x560-toolbar")
        let text = report.joined(separator: "\n") + "\n"
        try DashboardEvidence.write(text, name: "px073g14-window-commands")
        try DashboardEvidence.write(menus.joined(separator: "\n") + "\n", name: "px073g14-menus")
        if let directory = ProcessInfo.processInfo.environment[Self.chromeCaptureVariable] {
            try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
            try text.write(toFile: "\(directory)/commands-report.txt", atomically: true, encoding: .utf8)
            try (menus.joined(separator: "\n") + "\n").write(toFile: "\(directory)/menus.txt", atomically: true, encoding: .utf8)
            try (toolbarLines.joined(separator: "\n") + "\n").write(toFile: "\(directory)/toolbar.txt", atomically: true, encoding: .utf8)
        }
    }

    /// How wide a sheet of the window is to be, in points: its lines wrap at 420 points
    /// (`chrome::SHEET_TEXT_WIDTH`), so with the client's margins a sheet is a little wider than
    /// that and never as wide as its longest line.
    fileprivate static let chromeSheetWidths: ClosedRange<CGFloat> = 400...500

    /// Where PX-073-G14's images and listings go, when set.
    fileprivate static let chromeCaptureVariable = "PX073G14_CAPTURE_DIR"

    /// Writes an image of `window` alone to the directory `variable` names (`PX073G16_CAPTURE_DIR`
    /// unless said otherwise): AppKit's own drawing of the
    /// window's frame view, title bar included (never the screen). With `PX073G16_SCREENCAPTURE`
    /// set it also asks the window server for the same window (`screencapture -l`), which needs
    /// the window on screen (it is ordered behind every other window of an accessory application
    /// that is never activated) and a Screen Recording grant for the process that runs the tests;
    /// without the grant that file is blank, which is why the drawing is the default.
    @MainActor
    fileprivate static func captureWindowImage(
        _ window: NSWindow, name: String, variable: String = "PX073G16_CAPTURE_DIR"
    ) throws -> String? {
        guard let directory = ProcessInfo.processInfo.environment[variable] else { return nil }
        try FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        // `PX073_CAPTURE_APPEARANCE=dark` (or `light`) draws the window in that appearance,
        // whatever this Mac's is: every colour the renderer uses is resolved at draw time.
        switch ProcessInfo.processInfo.environment["PX073_CAPTURE_APPEARANCE"] {
        case "dark": window.appearance = NSAppearance(named: .darkAqua)
        case "light": window.appearance = NSAppearance(named: .aqua)
        default: break
        }
        window.contentView?.layoutSubtreeIfNeeded()
        window.display()
        let path = "\(directory)/\(name).png"
        guard let frameView = window.contentView?.superview,
              let bitmap = frameView.bitmapImageRepForCachingDisplay(in: frameView.bounds) else {
            return "no image: the window has no frame view to draw"
        }
        frameView.cacheDisplay(in: frameView.bounds, to: bitmap)
        // A graph's readout is a window of its own, over this one.
        let readout = window.childWindows?.first { $0 is MetricsReadoutPanel }
        if let readout, let panel = readout.contentView,
           let context = NSGraphicsContext(bitmapImageRep: bitmap) {
            // Drawn into the image itself: a view cached on its own has no transparent corners.
            context.cgContext.translateBy(x: readout.frame.minX - window.frame.minX, y: readout.frame.minY - window.frame.minY)
            panel.displayIgnoringOpacity(panel.bounds, in: context)
            context.flushGraphics()
        }
        try bitmap.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
        let note = "\(path) (\(bitmap.pixelsWide)x\(bitmap.pixelsHigh) px, the window's own drawing)"
        return note
    }

    /// Starts srtop over SSH, a generic client with a wire tap and its own outbox, runs `body`,
    /// then stops the client and ends every fixture process on a dedicated thread, never on the
    /// main actor or the cooperative pool. `socketTimeout` is how long srtop has to publish its
    /// socket: longer for a run that fills its history first (`--prefill-history`).
    @MainActor
    fileprivate static func withAutomationExplorer(
        arguments: [String],
        clientCapabilities: CapabilitySet = [Profile.standardWidgetsV1, Profile.terminalV1, MetricsProfile.profileV1],
        socketTimeout: Duration = .seconds(5),
        _ body: @MainActor (AutomationClient) async throws -> Void
    ) async throws {
        let harness = try await Self.launch(arguments: arguments, socketTimeout: socketTimeout)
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

// MARK: - Recording a process (PX-073-G20)

extension ProcessExplorerShellTests {
    // The Recorded page and the recording control (apps/srtop/src/recorded.rs).
    fileprivate static let recordedPageID = NodeId(264)
    fileprivate static let recordButtonID = NodeId(621)
    fileprivate static let recordedEmptyID = NodeId(577)
    /// The Scroll of its rows, what stands over and under it, and the time axis's right end.
    fileprivate static let recordedListID = NodeId(585), recordedHeadingsID = NodeId(579), recordedAxisID = NodeId(587)
    fileprivate static let recordedAxisEndID = NodeId(592)
    fileprivate static let recordedHeadingIDs = [NodeId(580), NodeId(581), NodeId(582)]
    fileprivate static let recordedAxisCellIDs = [NodeId(588), NodeId(589), NodeId(593)]
    fileprivate static let recordMenuItems = (process: NodeId(622), table: NodeId(624), show: NodeId(628))
    /// The symbol a recorded process's row has before its name, and the word over its column.
    fileprivate static let recordedMark = "🔴"
    fileprivate static let recordedMarkHeading = "Rec"

    /// The nodes of the row in place `slot` (`recorded::entry`): 0 the row, 2 its first column, 5 to
    /// 7 name, PID and state, 8 Stop, 9 Remove, 11 and 19 the columns of its graphs: each with the
    /// newest value (+2), average and peak (+3), the scale (+5), the graph (+6) and its table (+7).
    fileprivate static func recordedEntryID(_ slot: Int, _ part: Int) -> NodeId { NodeId(629 + UInt64(slot) * 27 + UInt64(part)) }
    fileprivate static func recordedStopID(_ slot: Int) -> NodeId { recordedEntryID(slot, 8) }
    fileprivate static func recordedRemoveID(_ slot: Int) -> NodeId { recordedEntryID(slot, 9) }
    /// CPU, then resident memory.
    fileprivate static func recordedGraphIDs(_ slot: Int) -> [NodeId] { [recordedEntryID(slot, 17), recordedEntryID(slot, 25)] }

    /// The Recorded page's shown entries as a user reads them, each with the button it has.
    @MainActor
    fileprivate static func recordedEntries(_ client: AutomationClient) -> [String] {
        let registry = client.renderer.registry
        @MainActor func shown(_ id: NodeId) -> Bool { registry.view(for: id)?.isHidden == false }
        return (0..<4).filter { shown(recordedEntryID($0, 0)) }.map { slot in
            let texts = [5, 6, 7, 13, 14, 21, 22]
                .compactMap { (registry.view(for: recordedEntryID(slot, $0)) as? NSTextField)?.stringValue }
                .filter { !$0.isEmpty }
            let buttons = [recordedStopID(slot), recordedRemoveID(slot)].filter(shown)
                .compactMap { (registry.view(for: $0) as? NSButton)?.title }
            return (texts + buttons).joined(separator: " | ")
        }
    }

    /// PX-073-G20 on a real window over SSH: a selected process is live and not recorded; Start
    /// Recording in its row's context menu, above its graphs or in the Process menu records it, the
    /// same command then says Stop Recording everywhere, its row has the mark before its name, in a
    /// column with a word over it (not only a colour), and the Recorded page holds its entry and its line, whatever is
    /// selected. Stop takes the mark away and keeps the entry; Remove, the only other thing the
    /// page can do, takes it off the page. The process actions stay enabled throughout.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func aProcessIsRecordedFromItsMenuStoppedAndRemovedOnTheRecordedPage() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "60", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ]
        ) { client in
            try await Self.exerciseRecording(client, metrics: true)
        }
    }

    /// The ordinary way: a right-click on a row that is not selected, and the command at once,
    /// before srtop has answered the selection. It is for that row; where what the menu said was
    /// of the row before and does not apply to this one, the status bar says so.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func aCommandChosenAtOnceIsForTheRowRightClicked() async throws {
        try await Self.withAutomationExplorer(
            arguments: ["--fake-host", "--process-history", "60", "--dashboard", "--actions", "dry-run"]
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.recordButtonID, Self.recordMenuItems.show)
            let inspector = client.controller.makeSemanticInspector()
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let table = try #require((registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "process rows") { table.numberOfRows > 1 }
            @MainActor func rightClick(_ name: String) throws {
                let row = try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells.count > 2 && $0.cells[2] == name }, "\(name) is listed")
                table.scrollRowToVisible(row)
                let rect = table.rect(ofRow: row)
                let click = try #require(NSEvent.mouseEvent(
                    with: .rightMouseDown, location: table.convert(NSPoint(x: rect.minX + 20, y: rect.midY), to: nil),
                    modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                    clickCount: 1, pressure: 1))
                let menu = try #require(table.menu(for: click))
                menu.delegate?.menuNeedsUpdate?(menu)
                #expect(table.selectedRowIndexes == IndexSet(integer: row), "the menu selected the row it opened on")
            }
            // What AppKit shows, not what the replica holds: a commit is published, then rendered.
            @MainActor func marked() -> [String] {
                (0..<table.numberOfRows).compactMap { row in
                    let cells = (table.dataSource as? TableCollectionAdapter)?.rowContent(at: row)?.cells ?? []
                    return cells.count > 2 && cells[1] == Self.recordedMark ? cells[2] : nil
                }
            }
            @MainActor func shownColumns() -> [String] {
                Array(table.tableColumns.filter { !$0.isHidden }.map(\.title).prefix(3))
            }
            /// The window says of `name`, the selected process, that `word` applies to it.
            @MainActor func says(_ word: String, of name: String) -> Bool {
                (registry.view(for: NodeId(487)) as? NSTextField)?.stringValue == name
                    && registry.handle(for: Self.recordMenuItems.table)?.menuItem?.title == word
                    && (registry.view(for: Self.recordButtonID) as? NSButton)?.title == word
            }
            // Nothing is selected yet, and then a row that is not recorded.
            for name in ["rdash-busy", "sshd"] {
                try rightClick(name)
                try Self.chooseMenuItem(client, Self.recordMenuItems.table)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(name) is recorded") {
                    marked().contains(name) && shownColumns() == ["PID", "Rec", "Name"] && says("Stop Recording", of: name)
                }
                // The next one is chosen over Start Recording again.
                try rightClick("systemd")
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the word of a row that is not recorded") {
                    says("Start Recording", of: "systemd")
                }
            }
            try rightClick("sshd")
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the word of a recorded one") {
                says("Stop Recording", of: "sshd")
            }
            try rightClick("rdash-net")
            try Self.chooseMenuItem(client, Self.recordMenuItems.table)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the reason in the status bar") {
                inspector.snapshot().node(NodeId(312))?.text == "Nothing stopped: rdash-net (PID 4421) is not being recorded."
            }
            #expect(marked().sorted() == ["rdash-busy", "sshd"])
        }
    }

    /// The same for a client without the metrics profile: the graphs are their fallback tables,
    /// with a row for every kept sample of every recording, and everything else is the same.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func recordingWorksForAClientWithoutTheMetricsProfile() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "60", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "250",
            ],
            clientCapabilities: [Profile.standardWidgetsV1, Profile.terminalV1]
        ) { client in
            try await Self.exerciseRecording(client, metrics: false)
        }
    }

    @MainActor
    fileprivate static func exerciseRecording(_ client: AutomationClient, metrics: Bool) async throws {
        try await client.waitUntilReady(NodeId(5), windowPagesID, recordedPageID, recordButtonID, recordMenuItems.show)
        let inspector = client.controller.makeSemanticInspector()
        client.inspector = inspector
        let registry = client.renderer.registry
        let window = try #require(registry.allHandles.compactMap(\.window).first)
        SurfacePresentation.forHostApplication().present(window)
        let tabs = try #require(registry.view(for: windowPagesID) as? SemanticTabsView)
        let table = try #require((registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
        @MainActor func text(_ id: NodeId) -> String { inspector.snapshot().node(id)?.text ?? "" }
        @MainActor func button(_ id: NodeId) throws -> NSButton { try #require(registry.view(for: id) as? NSButton, "#\(id.value)") }
        /// Clicks a button of the page once it is shown and enabled: it is not for the first 0.6 s.
        @MainActor func clickSettled(_ id: NodeId) async throws {
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "#\(id.value) is enabled") {
                (registry.view(for: id) as? NSButton).map { $0.isEnabled && !$0.isHiddenOrHasHiddenAncestor } == true
            }
            NativeActivation.click(try button(id))
        }
        /// The command in its four places: the button, the Process menu and the context menu agree.
        @MainActor func commandSays(_ title: String) -> Bool {
            (registry.view(for: recordButtonID) as? NSButton)?.title == title
                && [recordMenuItems.process, recordMenuItems.table].allSatisfy { registry.handle(for: $0)?.menuItem?.title == title }
        }
        @MainActor func marked() -> [String] {
            ((try? client.semanticRows(of: NodeId(5))) ?? []).filter { $0.cells.count > 2 && $0.cells[1] == recordedMark }.map { $0.cells[2] }
        }
        @MainActor func select(_ name: String) throws {
            let row = try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells.count > 2 && $0.cells[2] == name }, "\(name) is listed")
            table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
        }
        /// The name in each shown row of the Recorded page with its items, in both graphs: each one's
        /// own, and not their number, which a table's 60 rows or the window keep the same.
        @MainActor func lines() -> [[String: [String]]] {
            [0, 1].map { column in
                let shown = (0..<4).filter { registry.view(for: recordedEntryID($0, 0))?.isHidden == false }
                return Dictionary(uniqueKeysWithValues: shown.map { slot in
                    let graph = recordedGraphIDs(slot)[column]
                    let series = (registry.view(for: graph) as? MetricsGraphView)?.snapshot?.series ?? []
                    let items = metrics ? (series.first?.samples ?? []).map { "\($0)" }
                        : ((try? client.semanticRows(of: NodeId(graph.value + 1))) ?? []).map { "\($0.itemID.value) \($0.cells)" }
                    return (text(recordedEntryID(slot, 5)), items)
                })
            }
        }
        let prepare = NodeId(84)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "process rows") { table.numberOfRows > 1 }
        #expect(tabs.tabPageIDs.last == recordedPageID, "the page always has its tab, the last")
        #expect(inspector.snapshot().node(recordedPageID)?.label == "Recorded", "no number at zero")

        // The page says how to start before anything is recorded.
        try await showPage(client, recordedPageID)
        #expect(registry.view(for: recordedEmptyID)?.isHiddenOrHasHiddenAncestor == false)
        #expect(text(recordedEmptyID).contains("Start Recording"), "\(text(recordedEmptyID))")
        #expect(recordedEntries(client).isEmpty)
        try await showPage(client, windowProcessesPageID)

        // Live: from the selection on, not recorded.
        try select("rdash-busy")
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "a live process") {
            text(windowHistoryCaptionID) == "Live: not recorded." && commandSays("Start Recording")
                && (registry.view(for: recordButtonID) as? NSButton)?.isEnabled == true
                && (registry.view(for: prepare) as? NSButton)?.isEnabled == true
        }
        #expect(marked().isEmpty && recordedEntries(client).isEmpty)
        // Tag and Terminate… are whole in the pane without scrolling, in a low window too.
        for size in [NSSize(width: 760, height: 560), NSSize(width: 1145, height: 800), NSSize(width: 1145, height: 875)] {
            window.setFrame(NSRect(origin: NSPoint(x: 40, y: 40), size: size), display: false)
            window.contentView?.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(300))
            window.contentView?.layoutSubtreeIfNeeded()
            // A Scroll keeps its largest leaf in view through a resize: back to its top.
            let pane = try #require(try button(NodeId(79)).enclosingScrollView?.documentView)
            pane.scroll(pane.isFlipped ? .zero : NSPoint(x: 0, y: pane.bounds.maxY))
            for id in [NodeId(79), NodeId(328)] {
                let button = try button(id)
                #expect(!button.isHiddenOrHasHiddenAncestor && button.visibleRect.contains(button.bounds), "\(size): #\(id.value) \(button.visibleRect) of \(button.bounds)")
            }
        }

        // Started in its row's context menu.
        let context = try #require(table.menu, "the process table has a context menu")
        #expect(shownTitles(context).first == "Start Recording")
        try chooseMenuItem(client, recordMenuItems.table)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "recorded") {
            commandSays("Stop Recording") && marked() == ["rdash-busy"]
                && text(windowHistoryCaptionID).hasPrefix("Recording since ")
                && inspector.snapshot().node(recordedPageID)?.label == "Recorded 1"
        }
        // The mark is read out: the cell's symbol (VoiceOver says "red circle") in the column whose
        // heading is the word for it.
        let markedRow = try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells[1] == recordedMark })
        let markField = try #require(table.view(atColumn: 1, row: markedRow, makeIfNecessary: true) as? NSTextField)
        #expect(markField.stringValue == recordedMark && markField.accessibilityValue() as? String == recordedMark)
        #expect(markField.cell.map { $0.cellSize.width } ?? .infinity <= markField.frame.width + 0.5, "the mark is whole")
        // The mark's column takes no room from the names: it is as wide as its mark needs.
        let markColumn = table.tableColumns[1]
        #expect(markColumn.width < 50, "the mark's column is \(markColumn.width) pt wide")
        #expect(markColumn.title == recordedMarkHeading && markColumn.headerCell.accessibilityTitle() == recordedMarkHeading)
        #expect(table.tableColumns[2].title == "Name" && table.tableColumns[2].width > 4 * markColumn.width, "the names keep the spare width")

        // Another process is selected: the first goes on, the second is not recorded until started.
        try select("sshd")
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the second is live") {
            text(windowHistoryCaptionID) == "Live: not recorded." && commandSays("Start Recording")
        }
        NativeActivation.click(try button(recordButtonID))
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "two recordings") {
            marked().sorted() == ["rdash-busy", "sshd"] && commandSays("Stop Recording")
        }
        try chooseMenuItem(client, recordMenuItems.show)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "both on the page with their lines") {
            tabs.shownPageID == recordedPageID && recordedEntries(client).count == 2
                && lines().allSatisfy { $0.count == 2 && $0.values.allSatisfy { $0.count > 2 } }
        }
        let running = recordedEntries(client)
        #expect(running.allSatisfy { $0.contains(" | \(recordedMark) Recording since ") && $0.contains("UTC | ") && $0.hasSuffix(" | Stop") }, "\(running)")
        #expect(running.allSatisfy { $0.contains("% | average ") && $0.contains("% · peak ") && $0.contains("iB | peak ") }, "\(running)")
        #expect((registry.view(for: recordedGraphIDs(0)[0]) is MetricsGraphView) == metrics)
        #expect((registry.view(for: recordedStopID(0)) as? NSButton)?.accessibilityHelp()?.hasPrefix("Stops recording rdash-busy (PID 4410).") == true)
        #expect(registry.view(for: recordedEntryID(0, 0))?.accessibilityLabel()?.hasPrefix("rdash-busy, PID 4410, recording since ") == true)
        for slot in 0..<2 {
            window.contentView?.layoutSubtreeIfNeeded()
            if metrics {
                for graph in recordedGraphIDs(slot) {
                    let native = try #require(registry.view(for: graph) as? MetricsGraphView)
                    #expect(native.drawnValueRange(for: .primary)?.lowerBound == 0, "a shown scale from 0")
                    #expect(native.bounds.height >= 62, "\(native.bounds)")
                }
            } else {
                let table = try #require(registry.view(for: NodeId(recordedGraphIDs(slot)[0].value + 1)))
                #expect(table.frame.height >= 80, "the header and two rows: \(table.frame)")
            }
        }

        // Stopped on the page: nothing more is added, the entry stays, the mark goes.
        try await clickSettled(recordedStopID(0))
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the first is stopped") {
            recordedEntries(client).first?.contains(" | Stopped ") == true && marked() == ["sshd"]
        }
        let stopped = lines()
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "only the other goes on") {
            zip(lines(), stopped).allSatisfy { Set($0["sshd"] ?? []).subtracting($1["sshd"] ?? []).count > 2 }
        }
        #expect(stopped.allSatisfy { ($0["rdash-busy"] ?? []).count > 2 })
        #expect(lines().map { $0["rdash-busy"] } == stopped.map { $0["rdash-busy"] }, "no value is added after Stop, and none goes")
        #expect(text(recordedEntryID(0, 13)).isEmpty && text(recordedEntryID(0, 14)).hasPrefix("average "), "no present value; what it came to stays")
        #expect((registry.view(for: prepare) as? NSButton)?.isEnabled == true, "no page switches a process action off")
        // Nothing on the page is a process action: its buttons are Stop and Remove.
        #expect(recordedEntries(client).compactMap { $0.components(separatedBy: " | ").last } == ["Remove", "Stop"])

        // Removed, past the moment in which a double click's second press would reach it.
        try await clickSettled(recordedRemoveID(0))
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the first is gone") {
            recordedEntries(client).count == 1 && lines().allSatisfy { Array($0.keys) == ["sshd"] }
                && inspector.snapshot().node(recordedPageID)?.label == "Recorded 1"
        }
        // Stopped in the Process menu: the command is the selected process's on every page.
        try chooseMenuItem(client, recordMenuItems.process)
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the second is stopped") {
            marked().isEmpty && commandSays("Start Recording") && recordedEntries(client).first?.contains(" | Stopped ") == true
        }
        try await clickSettled(recordedRemoveID(1))
        try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the page is empty again") {
            registry.view(for: recordedEmptyID)?.isHiddenOrHasHiddenAncestor == false
                && inspector.snapshot().node(recordedPageID)?.label == "Recorded"
        }
        print("PX-073-G20 \(metrics ? "native graphs" : "fallback tables"): running \(running); at the stop \(stopped.map { $0.mapValues(\.count) })")
    }

    /// Where Start Recording is off the window says why, right there: in the line under the button,
    /// over the graphs, in sight without scrolling from a window 630 points high on, and in the
    /// button's tooltip, which AppKit shows over a disabled button as well. (In the least window, 560
    /// points high, the button itself is cut: one scroll brings both.) The tab says that there is no
    /// room too. The line keeps its room where it says other words of one line: the graphs stay.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func whyStartRecordingIsOffStandsUnderTheButton() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "900", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "500", "--prefill-history", "60", "--prefill-recordings", "4",
            ],
            socketTimeout: .seconds(120)
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.windowPagesID, Self.recordButtonID, Self.windowHistoryCaptionID)
            client.inspector = client.controller.makeSemanticInspector()
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            let table = try #require((registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
            let tabs = try #require(registry.view(for: Self.windowPagesID) as? SemanticTabsView)
            let button = try #require(registry.view(for: Self.recordButtonID) as? NSButton)
            let caption = try #require(registry.view(for: Self.windowHistoryCaptionID) as? NSTextField)
            let pane = try #require(registry.view(for: Self.windowProcessInspectorID) as? NSScrollView)
            let graph = try #require(registry.view(for: Self.dashboardDrillGraphID))
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "process rows") { table.numberOfRows > 1 }
            @MainActor func select(_ name: String) throws {
                let row = try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells.count > 2 && $0.cells[2] == name })
                table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
            }
            @MainActor func rect(_ view: NSView) -> NSRect { view.convert(view.bounds, to: nil) }
            @MainActor func settle(_ size: NSSize) async throws {
                window.setFrame(NSRect(origin: NSPoint(x: 40, y: 40), size: size), display: true)
                try await Task.sleep(for: .milliseconds(300))
                window.contentView?.layoutSubtreeIfNeeded()
                // A Scroll keeps its largest leaf in view through a resize: back to its top.
                let document = try #require(pane.documentView)
                document.scroll(document.isFlipped ? .zero : NSPoint(x: 0, y: document.bounds.maxY))
            }
            let full = "4 of 4 recordings in use. Remove one on the Recorded page to record this process."
            try select("sshd")
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "no room for another") {
                caption.stringValue == full && !button.isEnabled && button.title == "Start Recording"
            }
            let recordedTab = try #require(tabs.tabPageIDs.firstIndex(of: Self.recordedPageID))
            #expect(tabs.strip.label(forSegment: recordedTab) == "Recorded 4 of 4")
            for size in [NSSize(width: 1145, height: 792), NSSize(width: 760, height: 630), NSSize(width: 760, height: 560)] {
                try await settle(size)
                // The screen may have made the window lower.
                if window.frame.height < 630 {
                    caption.scrollToVisible(caption.bounds)
                    window.contentView?.layoutSubtreeIfNeeded()
                }
                let seen = pane.contentView.convert(pane.contentView.bounds, to: nil).insetBy(dx: -0.5, dy: -0.5)
                let (reason, over, under) = (rect(caption), rect(button), rect(graph))
                #expect(seen.contains(reason) && seen.contains(over), "\(window.frame.size): \(over) and \(reason) in \(seen)")
                #expect(reason.maxY <= over.minY + 0.5 && reason.minY >= under.maxY - 0.5, "\(size): under the button and over the graphs")
                let needed = try #require(caption.cell).cellSize(forBounds: NSRect(x: 0, y: 0, width: caption.bounds.width, height: 10_000)).height
                #expect(needed <= caption.bounds.height + 0.5, "\(size): whole")
                #expect(button.toolTip == full)
                let tracked = button.trackingAreas.filter { String(describing: $0.owner.map { type(of: $0) }).contains("ToolTip") }
                #expect(tracked.contains { $0.rect.insetBy(dx: -1, dy: -1).contains(NSPoint(x: button.bounds.midX, y: button.bounds.midY)) }, "the pointer over it is waited for")
            }

            // One goes: there is room, and the words change in their place.
            try await settle(NSSize(width: 1145, height: 792))
            try await Self.showPage(client, Self.recordedPageID)
            let ended = try #require((0..<4).first { registry.view(for: Self.recordedRemoveID($0))?.isHidden == false })
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "Remove is enabled") {
                (registry.view(for: Self.recordedRemoveID(ended)) as? NSButton)?.isEnabled == true
            }
            NativeActivation.click(try #require(registry.view(for: Self.recordedRemoveID(ended)) as? NSButton))
            try await Self.showPage(client, Self.windowProcessesPageID)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "room for one") {
                caption.stringValue == "Live: not recorded." && button.isEnabled && tabs.strip.label(forSegment: recordedTab) == "Recorded 3"
            }
            window.contentView?.layoutSubtreeIfNeeded()
            let place = rect(graph)
            NativeActivation.click(button)
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "recorded") {
                caption.stringValue.hasPrefix("Recording since ") && button.title == "Stop Recording"
                    && tabs.strip.label(forSegment: recordedTab) == "Recorded 4 of 4"
            }
            window.contentView?.layoutSubtreeIfNeeded()
            #expect(rect(graph) == place, "the graphs stay where they are")
        }
    }

    /// The Recorded page over srtop, in its four rows and with fewer (PX-073-G20): at the window's
    /// least size the rows are at their least height and they alone scroll; in a larger one they
    /// fill the page where they fit what the screen allows of it, which two and one always do; the columns stand under their
    /// headings and over the axis; no text is cut; and a Stop moves no row and no column.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func theRecordedRowsFillThePageAndScrollAloneWhereTheyDoNotFit() async throws {
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "900", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "500", "--prefill-history", "300", "--prefill-recordings", "4",
            ],
            socketTimeout: .seconds(120)
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.windowPagesID, Self.recordedPageID)
            client.inspector = client.controller.makeSemanticInspector()
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            try await Self.showPage(client, Self.recordedPageID)
            let list = try #require(registry.view(for: Self.recordedListID) as? NSScrollView)
            @MainActor func settle(_ size: NSSize) async throws {
                window.setFrame(NSRect(origin: NSPoint(x: 40, y: 40), size: size), display: true)
                try await Task.sleep(for: .milliseconds(300))
                window.contentView?.layoutSubtreeIfNeeded()
                list.contentView.scroll(to: .zero)
                list.reflectScrolledClipView(list.contentView)
            }
            @MainActor func rect(_ id: NodeId) throws -> NSRect {
                let view = try #require(registry.view(for: id))
                return try #require(view.superview).convert(view.alignmentRect(forFrame: view.frame), to: nil)
            }
            @MainActor func rows() -> [Int] { (0..<4).filter { registry.view(for: Self.recordedEntryID($0, 0))?.isHidden == false } }
            @MainActor func check(_ size: NSSize, _ when: String) throws {
                let lines = [Self.recordedHeadingIDs, Self.recordedAxisCellIDs] + rows().map { slot in [2, 11, 19].map { Self.recordedEntryID(slot, $0) } }
                let columns = try lines.map { try $0.map(rect) }
                for line in columns {
                    for (cell, over) in zip(line, columns[2]) {
                        #expect(abs(cell.minX - over.minX) <= 1 && abs(cell.maxX - over.maxX) <= 1, "\(when): \(line) and \(columns[2])")
                    }
                }
                for handle in registry.allHandles {
                    guard let field = handle.view as? NSTextField, !field.isEditable, !field.isHiddenOrHasHiddenAncestor,
                          field.isDescendant(of: try #require(registry.view(for: Self.recordedPageID))), let cell = field.cell else { continue }
                    let needed = cell.cellSize(forBounds: NSRect(x: 0, y: 0, width: field.bounds.width, height: 10_000)).height
                    #expect(needed <= field.bounds.height + 0.5, "\(when): #\(handle.nodeID.value) '\(field.stringValue)' is cut")
                }
            }
            let small = NSSize(width: 760, height: 560)
            try await settle(small)
            #expect(window.frame.size == small, "the page lets the window be as small as it may: \(window.frame.size)")
            #expect(rows().count == 4)
            try check(small, "four at the least size")
            let document = try #require(list.documentView)
            #expect(document.frame.height > list.contentView.bounds.height + 50, "the rows scroll")
            for graph in rows().flatMap(Self.recordedGraphIDs) { #expect(registry.view(for: graph)?.bounds.height == 62) }
            let fixed = [Self.recordedHeadingsID, Self.recordedAxisID, NodeId(597)]
            let (before, top) = (try fixed.map(rect), try rect(Self.recordedEntryID(0, 0)))
            list.contentView.scroll(to: NSPoint(x: 0, y: document.frame.height - list.contentView.bounds.height))
            list.reflectScrolledClipView(list.contentView)
            #expect(try fixed.map(rect) == before, "the headings, the axis and the note stay")
            #expect(try rect(Self.recordedEntryID(0, 0)).minY > top.minY + 50)
            let last = try rect(Self.recordedEntryID(3, 0))
            #expect(list.convert(list.contentView.frame, to: nil).insetBy(dx: -1, dy: -1).contains(last), "the last row is whole at the end")

            // A Stop, where each row is as high as it has to be: nothing else has moved.
            try await settle(small)
            let least = document.frame.height, step = try rect(Self.recordedEntryID(0, 0)).minY - rect(Self.recordedEntryID(1, 0)).minY
            let places = try rows().flatMap { slot in try [0, 2, 11, 19, 17].map { try rect(Self.recordedEntryID(slot, $0)) } }
            NativeActivation.click(try #require(registry.view(for: Self.recordedStopID(1)) as? NSButton))
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the second is stopped") {
                Self.recordedEntries(client)[1].hasSuffix("| Remove")
            }
            window.contentView?.layoutSubtreeIfNeeded()
            #expect(try rows().flatMap { slot in try [0, 2, 11, 19, 17].map { try rect(Self.recordedEntryID(slot, $0)) } } == places, "no row has moved")

            let usual = NSSize(width: 1280, height: 852)
            @MainActor func fills(_ when: String) async throws {
                try await settle(usual)
                try check(usual, when)
                // A screen may be lower than the window asked for (AppKit then cuts it: about 650
                // points on a CI machine): rows that do not fit what there is scroll, as above.
                let needed = least - CGFloat(4 - rows().count) * step, room = list.contentView.bounds.height
                guard needed <= room else {
                    #expect(rows().count > 2, "\(when): two rows fit every window: \(needed) in \(room)")
                    #expect(abs(document.frame.height - needed) <= 1, "\(when): \(document.frame.height), not \(needed)")
                    for graph in rows().flatMap(Self.recordedGraphIDs) { #expect(registry.view(for: graph)?.bounds.height == 62, "\(when)") }
                    return
                }
                #expect(document.frame.height <= list.contentView.bounds.height + 1, "\(when): nothing to scroll")
                let heights = try rows().map { try rect(Self.recordedEntryID($0, 0)).height }
                #expect(heights.max()! - heights.min()! <= 1.5, "\(when): \(heights)")
                #expect(heights.reduce(0, +) > list.contentView.bounds.height - 30, "\(when): \(heights) of \(list.contentView.bounds.height)")
                for slot in rows() {
                    for graph in Self.recordedGraphIDs(slot) { #expect((registry.view(for: graph)?.bounds.height ?? 0) > heights[0] - 30, "\(when)") }
                }
            }
            try await fills("four")
            // Every line ends where its recording does, on one axis that ends now.
            let graphs = rows().flatMap(Self.recordedGraphIDs).compactMap { registry.view(for: $0) as? MetricsGraphView }
            #expect(graphs.count == 8 && Set(graphs.map { $0.displayedRightOffset }).count == 1)
            #expect(graphs[4].snapshot?.newestOffset ?? .max < graphs[4].displayedRightOffset ?? 0, "the third ended before")
            #expect((registry.view(for: Self.recordedAxisEndID) as? NSTextField)?.stringValue == "now")
            /// Each button waits for a moment where it has come up or moved.
            @MainActor func press(_ id: NodeId) async throws {
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "#\(id.value) is enabled") {
                    (registry.view(for: id) as? NSButton).map { $0.isEnabled && !$0.isHidden } == true
                }
                NativeActivation.click(try #require(registry.view(for: id) as? NSButton))
            }
            for (slot, left) in [(1, 3), (2, 2), (3, 1)] {
                if registry.view(for: Self.recordedStopID(slot))?.isHidden == false { try await press(Self.recordedStopID(slot)) }
                try await press(Self.recordedRemoveID(slot))
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "\(left) left") { rows().count == left }
                try await fills("\(left) left")
            }
        }
    }

    /// Images of the window for a look (PX-073-G20): nothing without `PX073G20_CAPTURE_DIR`. The
    /// fixture pre-fills fifteen minutes with `PX073G20_RECORDINGS` recordings (0 to 4; of three
    /// and more the third has ended). Window widths 760, 1280 and 1728, and what each size shows:
    /// the Processes page with the selected process's graphs, and the Recorded page.
    @Test(.timeLimit(.minutes(3)))
    @MainActor
    func recordingWindowImages() async throws {
        let environment = ProcessInfo.processInfo.environment
        guard environment["PX073G20_CAPTURE_DIR"] != nil else { return }
        let count = environment["PX073G20_RECORDINGS"] ?? "0"
        let name = environment["PX073G20_NAME"] ?? "recorded-\(count)"
        let capabilities: CapabilitySet = environment["PX073G20_BASE_CLIENT"] == nil
            ? [Profile.standardWidgetsV1, Profile.terminalV1, MetricsProfile.profileV1]
            : [Profile.standardWidgetsV1, Profile.terminalV1]
        try await Self.withAutomationExplorer(
            arguments: [
                "--fake-host", "--process-history", "900", "--dashboard", "--actions", "dry-run",
                "--refresh-interval-ms", "1000", "--prefill-history", "900",
            ] + (count == "0" ? [] : ["--prefill-recordings", count]),
            clientCapabilities: capabilities,
            socketTimeout: .seconds(120)
        ) { client in
            try await client.waitUntilReady(NodeId(5), Self.windowPagesID, Self.recordedPageID)
            client.inspector = client.controller.makeSemanticInspector()
            let registry = client.renderer.registry
            let window = try #require(registry.allHandles.compactMap(\.window).first)
            SurfacePresentation.forHostApplication().present(window)
            if let select = environment["PX073G20_SELECT"] {
                let table = try #require((registry.view(for: NodeId(5)) as? NSScrollView)?.documentView as? NSTableView)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "rows") { table.numberOfRows > 0 }
                let row = try #require(try client.semanticRows(of: NodeId(5)).firstIndex { $0.cells.contains(select) })
                table.selectRowIndexes(IndexSet(integer: row), byExtendingSelection: false)
                try await Task.sleep(for: .seconds(3))
            }
            for (size, frame) in [("760", NSSize(width: 760, height: 560)), ("1280", NSSize(width: 1280, height: 852)), ("1728", NSSize(width: 1728, height: 1084))] {
                window.setFrame(NSRect(origin: NSPoint(x: 40, y: 40), size: frame), display: true)
                window.contentView?.layoutSubtreeIfNeeded()
                for (page, title) in [(Self.windowProcessesPageID, "processes"), (Self.recordedPageID, "page")] {
                    try await Self.showPage(client, page)
                    try await Task.sleep(for: .milliseconds(900))
                    window.contentView?.layoutSubtreeIfNeeded()
                    // A Scroll keeps its largest leaf in view through a resize: back to its top.
                    for handle in registry.allHandles where handle.nodeType == .scroll {
                        guard let document = (handle.view as? NSScrollView)?.documentView else { continue }
                        document.scroll(document.isFlipped ? .zero : NSPoint(x: 0, y: document.bounds.maxY))
                    }
                    print(try Self.captureWindowImage(window, name: "\(name)-\(title)-\(size)", variable: "PX073G20_CAPTURE_DIR") ?? "")
                }
            }
        }
    }
}
