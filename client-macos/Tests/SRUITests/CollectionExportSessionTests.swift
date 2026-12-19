//
// CollectionExportSessionTests.swift
// SRUITests
//
// PX-094: the export command over a live session pipe (§6.3, §8, §26). An all-rows export fetches
// the windows the replica lacks with the normal `ClientModelRangeRequest`, one bounded window at a
// time and never past the row bound; a server that does not answer leaves the rest listed as
// missing within the window bound; a loaded-rows export and a cancelled command send nothing and
// write nothing; and the command writes only the destination the user chose.
//

import AppKit
@testable import ConnectionManager
import Export
import Foundation
import Protocol
import SemanticModel
@testable import Session
import Testing
import TransportSSH

/// A transport that records every `ClientModelRangeRequest` the client sends and lets the test
/// answer it as the server would.
actor RangeAnsweringTransport: Transport {
    let inner: PipeTransport
    private let stream: AsyncThrowingStream<Data, Error>
    private(set) var requests: [SRUIClientModelRangeRequest] = []
    private(set) var uiFrames = 0
    private var answer: (@Sendable (SRUIClientModelRangeRequest) async -> Void)?
    private var holdingUI = false
    private var heldUI: [CheckedContinuation<Void, Never>] = []

    init(inner: PipeTransport) {
        self.inner = inner
        self.stream = inner.receiveStream()
    }

    func onRangeRequest(_ answer: @escaping @Sendable (SRUIClientModelRangeRequest) async -> Void) {
        self.answer = answer
    }

    /// Every later `.ui` send blocks until `releaseUI()`, as a stalled transport would.
    func holdUISends() {
        holdingUI = true
    }

    private var failingUI = false

    /// Every later `.ui` send throws, as a transport whose write side broke would.
    func failUISends() {
        failingUI = true
    }

    struct UISendFailed: Error {}

    func releaseUI() {
        holdingUI = false
        let held = heldUI
        heldUI.removeAll()
        for continuation in held { continuation.resume() }
    }

    func send(data: Data, logicalClass: LogicalChannelClass) async throws {
        if logicalClass == .ui, holdingUI {
            await withCheckedContinuation { heldUI.append($0) }
        }
        if logicalClass == .ui, failingUI {
            throw UISendFailed()
        }
        if logicalClass == .ui {
            uiFrames += 1
            if let message = try? SRUIFraming.decodeFramed(SRUIMessage.self, from: data),
               case .clientModelRangeRequest(let request)? = message.msg {
                requests.append(request)
                if let answer {
                    Task { await answer(request) }
                }
            }
        }
        try await inner.send(data: data, logicalClass: logicalClass)
    }

    nonisolated func receiveStream() -> AsyncThrowingStream<Data, Error> {
        stream
    }

    func close() async {
        releaseUI()
        await inner.close()
    }
}

/// The user, scripted: what they pick in the options dialog and the Save panel.
@MainActor
final class ScriptedExportInteraction: CollectionExportInteraction {
    var choose: ([ExportableCollection]) -> CollectionExportSelection?
    var destination: URL?
    private(set) var offered: [ExportableCollection] = []
    private(set) var suggestedNames: [String] = []
    private(set) var destinationAsked = false

    init(destination: URL?, choose: @escaping ([ExportableCollection]) -> CollectionExportSelection?) {
        self.destination = destination
        self.choose = choose
    }

    func chooseSelection(from collections: [ExportableCollection], preferred: NodeId?) async -> CollectionExportSelection? {
        offered = collections
        return choose(collections)
    }

    func chooseDestination(suggestedName: String, format: CollectionExportFormat) async -> URL? {
        destinationAsked = true
        suggestedNames.append(suggestedName)
        return destination
    }
}

/// A fresh, empty folder under the temporary directory.
func makeExportFolder() throws -> URL {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("px094-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: false)
    return url
}

@Suite("Collection export over a session (PX-094)", .serialized)
struct CollectionExportSessionTests {
    static let tableID = NodeId(12)
    static let modelID = ModelId(99)
    static let itemCount: UInt64 = 1_000

    /// Set once, read many times, from the range-answering task.
    final class DeletionFlag: @unchecked Sendable {
        private let lock = NSLock()
        private var set = false

        /// Sets the flag; `true` only for the call that set it.
        func markOnce() -> Bool {
            lock.lock()
            defer { lock.unlock() }
            if set { return false }
            set = true
            return true
        }

        var isSet: Bool {
            lock.lock()
            defer { lock.unlock() }
            return set
        }
    }

    /// A session with one 1,000-row table (`Name`, public) whose replica holds no row.
    final class Fixture: @unchecked Sendable {
        /// The surface, the 1,000-row model and the table, as the mount and a replacement send them.
        static let mountOperations: [StoreOperation] = [
            .createModel(id: CollectionExportSessionTests.modelID, modelType: .table,
                         itemCount: CollectionExportSessionTests.itemCount),
            .createNode(id: NodeId(1), nodeType: .surface),
            .createNode(
                id: CollectionExportSessionTests.tableID,
                nodeType: .table,
                parentID: NodeId(1),
                properties: [
                    Property(property: .label, value: .string("Rows")),
                    Property(property: .modelRef, value: .unsignedInt(CollectionExportSessionTests.modelID.value)),
                    Property(property: .columns, value: .list([.string("Name")])),
                    Property(property: .columnSensitivities,
                             value: .list([.enumToken(StandardColumnSensitivity.public.enumToken)])),
                ]
            ),
        ]

        let server: PipeTransport
        let transport: RangeAnsweringTransport
        let applier = TransactionApplier()
        let controller: SessionController
        private let lock = NSLock()
        private var revision: UInt64 = 1

        init() async throws {
            let (client, server) = await PipeTransport.createPair()
            self.server = server
            transport = RangeAnsweringTransport(inner: client)
            controller = SessionController(transport: transport, applier: applier)
            try await controller.start()
            var welcome = SRUIServerWelcome()
            welcome.coreVersion = SRUICoreVersion
            welcome.sessionID = "export-session"
            welcome.requiredProfiles = ["org.srui.standard-widgets/1"]
            var welcomeMessage = SRUIMessage()
            welcomeMessage.serverWelcome = welcome
            try await server.send(data: try SRUIFraming.encodeFramed(welcomeMessage))
            let mount = Transaction(
                baseRevision: .initial,
                newRevision: Revision(1),
                operations: Self.mountOperations
            )
            var mountMessage = SRUIMessage()
            mountMessage.transaction = mount.toWire()
            try await server.send(data: try SRUIFraming.encodeFramed(mountMessage))
            let applier = self.applier
            let controller = self.controller
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "table mounted") {
                applier.lastAppliedRevision == Revision(1) && controller.isEventDispatchEnabled
            }
        }

        /// Answers every range request with its rows, as a server with a range provider does.
        func answerEveryRequest() async {
            await transport.onRangeRequest { [self] request in
                let items = (request.startIndex..<(request.startIndex + request.count)).map { index in
                    ModelItem(itemID: ItemId(index + 1), value: .list([.string("row \(index)")]))
                }
                let next = self.nextRevision()
                let reset = Transaction(
                    baseRevision: Revision(next - 1),
                    newRevision: Revision(next),
                    operations: [.modelResetRange(id: CollectionExportSessionTests.modelID,
                                                  startIndex: request.startIndex, items: items, totalCount: nil)]
                )
                var message = SRUIMessage()
                message.transaction = reset.toWire()
                try? await self.server.send(data: try SRUIFraming.encodeFramed(message))
            }
        }

        /// Sends one transaction at the next revision.
        func commit(_ operations: [StoreOperation]) async {
            let next = nextRevision()
            var message = SRUIMessage()
            message.transaction = Transaction(
                baseRevision: Revision(next - 1), newRevision: Revision(next), operations: operations
            ).toWire()
            try? await server.send(data: try SRUIFraming.encodeFramed(message))
        }

        func nextRevision() -> UInt64 {
            lock.lock()
            defer { lock.unlock() }
            revision += 1
            return revision
        }

        func selection(scope: CollectionExportScope, format: CollectionExportFormat = .json) throws -> CollectionExportSelection {
            let collection = try #require(controller.exportableCollections().first { $0.nodeID == CollectionExportSessionTests.tableID })
            return CollectionExportSelection(collection: collection, scope: scope, format: format)
        }

        func stop() async {
            await transport.releaseUI()
            await controller.stop()
            await server.close()
        }
    }

    /// Bounds for the tests a server answers: a window bound far above a loaded machine's latency.
    static let answeredLimits = CollectionExportLimits(
        maxRows: 600, maxBytes: 1 << 20, pageSize: 256, pageTimeout: .seconds(15), totalTimeout: .seconds(60)
    )
    /// Bounds for the tests nobody answers: a short window bound, so the wait is measurable.
    static let limits = CollectionExportLimits(
        maxRows: 600, maxBytes: 1 << 20, pageSize: 256, pageTimeout: .milliseconds(500), totalTimeout: .seconds(20)
    )

    @Test("All rows are fetched by normal range requests, one bounded window at a time, never past the row bound")
    @MainActor
    func allRowsUseBoundedRangeRequests() async throws {
        let fixture = try await Fixture()
        await fixture.answerEveryRequest()
        let capture = try await fixture.controller.captureCollectionForExport(
            try fixture.selection(scope: .allRows), limits: Self.answeredLimits
        )
        let requests = await fixture.transport.requests
        #expect(requests.map { [$0.startIndex, $0.count] } == [[0, 256], [256, 256], [512, 88]])
        #expect(requests.allSatisfy { $0.nodeID == Self.tableID.value && $0.modelID == Self.modelID.value })
        #expect(requests.allSatisfy { $0.startIndex + $0.count <= 600 && $0.count <= 256 })
        #expect(capture.rows.count == 600 && capture.rows.map(\.index) == Array(0..<600))
        #expect(capture.missing == [CollectionExportMissingRange(start: 600, count: 400, reason: .rowLimit)])
        #expect(capture.firstRevision == 1 && capture.lastRevision == 4)
        await fixture.stop()
    }

    @Test("A server that does not answer leaves the rest missing within the window bound")
    @MainActor
    func unansweredWindowsAreListedMissing() async throws {
        let fixture = try await Fixture()
        let clock = ContinuousClock()
        let started = clock.now
        let capture = try await fixture.controller.captureCollectionForExport(
            try fixture.selection(scope: .allRows), limits: Self.limits
        )
        let elapsed = clock.now - started
        #expect(elapsed >= .milliseconds(500) && elapsed < .seconds(5), "\(elapsed)")
        #expect(await fixture.transport.requests.count == 1, "retrieval stops at the first unanswered window")
        #expect(capture.rows.isEmpty && !capture.isComplete)
        #expect(capture.missing == [
            CollectionExportMissingRange(start: 0, count: 600, reason: .notDelivered),
            CollectionExportMissingRange(start: 600, count: 400, reason: .rowLimit),
        ])
        // At a total bound of zero nothing is requested at all.
        var none = Self.limits
        none.totalTimeout = .zero
        let timed = try await fixture.controller.captureCollectionForExport(
            try fixture.selection(scope: .allRows), limits: none
        )
        #expect(await fixture.transport.requests.count == 1)
        #expect(timed.missing.first == CollectionExportMissingRange(start: 0, count: 600, reason: .timeLimit))
        await fixture.stop()
    }

    /// Verification F1, end to end (the verifier's shift probe): the server deletes index 0 before
    /// it answers the second window. The export re-places every row by its item, asks again for the
    /// index left empty, and is complete with exactly the rows the server now holds.
    @Test("A row deleted between windows is not exported and the shifted row is fetched again")
    @MainActor
    func deletionBetweenWindowsIsReconciled() async throws {
        let fixture = try await Fixture()
        let deleted = DeletionFlag()
        await fixture.transport.onRangeRequest { [fixture] request in
            if request.startIndex > 0, deleted.markOnce() {
                await fixture.commit([.modelDelete(id: Self.modelID, index: 0, count: 1, itemIds: [])])
            }
            // Index i holds item i + 1 before the deletion and item i + 2 after it.
            let offset: UInt64 = deleted.isSet ? 2 : 1
            let total: UInt64 = deleted.isSet ? 999 : 1_000
            let end = min(request.startIndex + request.count, total)
            let items = (request.startIndex..<end).map { ModelItem(itemID: ItemId($0 + offset), value: .list([.string("row")])) }
            await fixture.commit([.modelResetRange(id: Self.modelID, startIndex: request.startIndex, items: items, totalCount: nil)])
        }
        var limits = Self.answeredLimits
        limits.maxRows = 2_000
        let capture = try await fixture.controller.captureCollectionForExport(
            try fixture.selection(scope: .allRows), limits: limits
        )
        let ids = capture.rows.map(\.itemID.value)
        let requests = await fixture.transport.requests.map { [$0.startIndex, $0.count] }
        #expect(capture.isComplete && capture.itemCount == 999 && capture.missing.isEmpty, "\(capture.missing)")
        #expect(ids == Array(2...1_000), "deleted item 1 excluded, item 257 included")
        #expect(capture.rows.map(\.index) == Array(0..<999))
        #expect(capture.structuralChanges >= 1)
        #expect(requests.last == [255, 1], "\(requests)")
        await fixture.stop()
    }

    /// Verification F2 over the wire: a replacement resync during the export, with the same node and
    /// model IDs and other items, refuses the export; the command writes nothing. Round 3 (F3r): the
    /// replacement snapshot arrives at once or 300 ms after REPLACED, which empties the replica and
    /// sets the new session ID first; the follow-up capture waits for the snapshot itself.
    @Test("A replacement resync during an export refuses it and writes nothing", arguments: [0, 300])
    @MainActor
    func replacementDuringExportWritesNothing(snapshotDelayMilliseconds: Int) async throws {
        let fixture = try await Fixture()
        let replaced = DeletionFlag()
        await fixture.transport.onRangeRequest { [fixture] request in
            // On the last window (512+88 of 600), so the pin on each snapshot read, not the check
            // before the next send, is what must notice the replacement.
            if request.startIndex >= 512, replaced.markOnce() {
                var resync = SRUIServerResyncRequired()
                resync.sessionID = "export-replacement"
                // A revision above the old session's, so only the session pin can tell them apart.
                resync.snapshotRevision = 50
                resync.reason = "replacement during export"
                resync.continuity = .replaced
                resync.lastProcessedEventSeq = 0
                resync.requiredProfiles = ["org.srui.standard-widgets/1"]
                var resyncMessage = SRUIMessage()
                resyncMessage.serverResyncRequired = resync
                try? await fixture.server.send(data: try SRUIFraming.encodeFramed(resyncMessage))
                if snapshotDelayMilliseconds > 0 {
                    try? await Task.sleep(for: .milliseconds(snapshotDelayMilliseconds))
                }
                var snapshot = SRUIMessage()
                snapshot.transaction = Transaction(
                    baseRevision: .initial, newRevision: Revision(50),
                    operations: Fixture.mountOperations + [.modelResetRange(
                        id: Self.modelID, startIndex: 0,
                        // The same item IDs at the same indices, as a restarted deterministic app
                        // (srtop) would publish: nothing structural tells the two sessions apart.
                        items: (0..<1_000).map { ModelItem(itemID: ItemId($0 + 1), value: .list([.string("other")])) },
                        totalCount: nil
                    )]
                ).toWire()
                try? await fixture.server.send(data: try SRUIFraming.encodeFramed(snapshot))
                return
            }
            let end = request.startIndex + request.count
            let items = (request.startIndex..<end).map { ModelItem(itemID: ItemId($0 + 1), value: .list([.string("row")])) }
            await fixture.commit([.modelResetRange(id: Self.modelID, startIndex: request.startIndex, items: items, totalCount: nil)])
        }
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let selection = try fixture.selection(scope: .allRows)
        let interaction = ScriptedExportInteraction(destination: folder.appendingPathComponent("rows.json")) { _ in selection }
        let outcome = await CollectionExportCommand.run(
            controller: fixture.controller, endpoint: "alice@host", interaction: interaction, limits: Self.answeredLimits
        )
        #expect(outcome == .failed(CollectionExportError.sessionChanged.description), "\(outcome)")
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)
        // Not the session ID alone: REPLACED sets it and empties the replica before the snapshot.
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "replacement snapshot applied") {
            fixture.controller.sessionId == "export-replacement"
                && fixture.applier.lastAppliedRevision == Revision(50)
                && fixture.controller.isEventDispatchEnabled
        }
        // A capture started after the replacement is pinned to the new session.
        let after = try await fixture.controller.captureCollectionForExport(
            try fixture.selection(scope: .loadedRows), limits: Self.answeredLimits
        )
        #expect(after.sessionID == "export-replacement" && after.rows.first?.value == .list([.string("other")]))
        await fixture.stop()
    }

    /// Verification round 3, W4: a connection lost during an all-rows export refuses it with its own
    /// reason, never called a replacement, and writes nothing.
    @Test("A connection lost during an export refuses it as a lost connection and writes nothing")
    @MainActor
    func connectionLostDuringExport() async throws {
        let fixture = try await Fixture()
        let dropped = DeletionFlag()
        await fixture.transport.onRangeRequest { [fixture] request in
            if request.startIndex > 0, dropped.markOnce() {
                await fixture.server.close()
                return
            }
            let end = request.startIndex + request.count
            let items = (request.startIndex..<end).map { ModelItem(itemID: ItemId($0 + 1), value: .list([.string("row")])) }
            await fixture.commit([.modelResetRange(id: Self.modelID, startIndex: request.startIndex, items: items, totalCount: nil)])
        }
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let selection = try fixture.selection(scope: .allRows)
        let interaction = ScriptedExportInteraction(destination: folder.appendingPathComponent("rows.json")) { _ in selection }
        let outcome = await CollectionExportCommand.run(
            controller: fixture.controller, endpoint: "alice@host", interaction: interaction, limits: Self.answeredLimits
        )
        #expect(outcome == .failed(CollectionExportError.connectionLost.description), "\(outcome)")
        #expect(CollectionExportError.connectionLost.description != CollectionExportError.sessionChanged.description)
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)
        await fixture.stop()
    }

    /// Verification round 4, F4: a same-session resync on a live connection during an all-rows
    /// export is labelled as a resynchronized session, never as a lost connection, whether its
    /// snapshot arrives at once, 50 ms or 300 ms later, or never (`-1`); nothing is written.
    @Test("A same-session resync during an export refuses it as a resynchronized session", arguments: [0, 50, 300, -1])
    @MainActor
    func sameSessionResyncDuringExport(snapshotDelayMilliseconds: Int) async throws {
        let fixture = try await Fixture()
        let resynced = DeletionFlag()
        await fixture.transport.onRangeRequest { [fixture] request in
            if request.startIndex >= 512, resynced.markOnce() {
                var resync = SRUIServerResyncRequired()
                resync.sessionID = "export-session"
                resync.snapshotRevision = 50
                resync.reason = "outbound queue overflow during export"
                resync.continuity = .sameSession
                var resyncMessage = SRUIMessage()
                resyncMessage.serverResyncRequired = resync
                try? await fixture.server.send(data: try SRUIFraming.encodeFramed(resyncMessage))
                guard snapshotDelayMilliseconds >= 0 else { return }
                if snapshotDelayMilliseconds > 0 {
                    try? await Task.sleep(for: .milliseconds(snapshotDelayMilliseconds))
                }
                var snapshot = SRUIMessage()
                snapshot.transaction = Transaction(
                    baseRevision: .initial, newRevision: Revision(50),
                    operations: Fixture.mountOperations + [.modelResetRange(
                        id: Self.modelID, startIndex: 0,
                        items: (0..<1_000).map { ModelItem(itemID: ItemId($0 + 1), value: .list([.string("row")])) },
                        totalCount: nil
                    )]
                ).toWire()
                try? await fixture.server.send(data: try SRUIFraming.encodeFramed(snapshot))
                return
            }
            let end = request.startIndex + request.count
            let items = (request.startIndex..<end).map { ModelItem(itemID: ItemId($0 + 1), value: .list([.string("row")])) }
            await fixture.commit([.modelResetRange(id: Self.modelID, startIndex: request.startIndex, items: items, totalCount: nil)])
        }
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let selection = try fixture.selection(scope: .allRows)
        let interaction = ScriptedExportInteraction(destination: folder.appendingPathComponent("rows.json")) { _ in selection }
        let outcome = await CollectionExportCommand.run(
            controller: fixture.controller, endpoint: "alice@host", interaction: interaction, limits: Self.answeredLimits
        )
        #expect(outcome == .failed(CollectionExportError.sessionChanged.description), "\(outcome)")
        #expect(CollectionExportError.sessionChanged.description.contains("resynchronized"))
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)
        await fixture.stop()
    }

    /// Verification round 4: a local stop while the Save panel is open is a lost connection.
    @Test("A local stop during an export refuses it as a lost connection")
    @MainActor
    func localStopDuringSaveIsALostConnection() async throws {
        let fixture = try await Fixture()
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let interaction = ReconnectDuringChoice(
            step: .save, destination: folder.appendingPathComponent("rows.json")
        ) { [fixture] in
            await fixture.controller.stop()
        }
        let outcome = await CollectionExportCommand.run(
            controller: fixture.controller, endpoint: "alice@host", interaction: interaction, limits: Self.answeredLimits
        )
        #expect(outcome == .failed(CollectionExportError.connectionLost.description), "\(outcome)")
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)
        await fixture.stop()
    }

    /// Verification round 5, W7: a `stop()` the capture does not await (a window close or a
    /// disconnect during an all-rows capture) is checked while it is still in progress. The stop is
    /// started from a detached task while the capture polls for an unanswered window, and parked at
    /// its mount-retire hook for 0, 200 or 600 ms, so `isRunning` and `isStopping` are both true
    /// for the poll. It is a lost connection, never a resynchronized session, and nothing is written.
    @Test("A stop still in progress during an export refuses it as a lost connection", arguments: [0, 200, 600])
    @MainActor
    func concurrentStopDuringExportIsALostConnection(holdMilliseconds: Int) async throws {
        let fixture = try await Fixture()
        if holdMilliseconds > 0 {
            fixture.controller.stopWillRetireMountForTesting = {
                try? await Task.sleep(for: .milliseconds(holdMilliseconds))
            }
        }
        let stopped = DeletionFlag()
        await fixture.transport.onRangeRequest { [fixture] request in
            if request.startIndex > 0, stopped.markOnce() {
                Task.detached { await fixture.controller.stop() }
                return
            }
            let end = request.startIndex + request.count
            let items = (request.startIndex..<end).map { ModelItem(itemID: ItemId($0 + 1), value: .list([.string("row")])) }
            await fixture.commit([.modelResetRange(id: Self.modelID, startIndex: request.startIndex, items: items, totalCount: nil)])
        }
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let selection = try fixture.selection(scope: .allRows)
        let interaction = ScriptedExportInteraction(destination: folder.appendingPathComponent("rows.json")) { _ in selection }
        let outcome = await CollectionExportCommand.run(
            controller: fixture.controller, endpoint: "alice@host", interaction: interaction, limits: Self.answeredLimits
        )
        #expect(outcome == .failed(CollectionExportError.connectionLost.description), "hold \(holdMilliseconds) ms: \(outcome)")
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)
        // Let the parked stop finish before the fixture's own stop.
        try? await Task.sleep(for: .milliseconds(holdMilliseconds + 100))
        fixture.controller.stopWillRetireMountForTesting = nil
        await fixture.stop()
    }

    /// Verification round 3, W4: a range request whose send fails while the session is still the
    /// pinned one is a lost connection too, not a replacement.
    @Test("A failed range-request send refuses the export as a lost connection")
    @MainActor
    func failedSendIsALostConnection() async throws {
        let fixture = try await Fixture()
        await fixture.transport.failUISends()
        await #expect(throws: CollectionExportError.connectionLost) {
            _ = try await fixture.controller.captureCollectionForExport(
                try fixture.selection(scope: .allRows), limits: Self.answeredLimits
            )
        }
        await fixture.stop()
    }

    /// Verification round 3, W5: a fresh attempt whose WELCOME has not arrived holds the previous
    /// session's rows in the shared replica and has no session of its own, so it cannot pin and its
    /// export writes nothing; once its session is established, the file names that session.
    @Test("No export before the attempt's session is established")
    @MainActor
    func noExportBeforeWelcome() async throws {
        let applier = TransactionApplier()
        let outbox = EventOutbox()
        let continuity = SessionContinuityContext()
        let (clientA, serverA) = await PipeTransport.createPair()
        let a = SessionController(transport: clientA, applier: applier, outbox: outbox, continuityContext: continuity)
        try await a.start()
        try await Self.welcomeAndMount(serverA, sessionID: "session-one", text: "one")
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "A mounted") {
            applier.lastAppliedRevision == Revision(1) && a.isEventDispatchEnabled
        }
        await a.stop()
        await serverA.close()
        let (clientB, serverB) = await PipeTransport.createPair()
        let b = SessionController(transport: clientB, applier: applier, outbox: outbox, continuityContext: continuity)
        try await b.start()
        #expect(b.sessionId == nil)
        #expect(throws: CollectionExportError.sessionInactive) { _ = try b.pinForExport() }
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let destination = folder.appendingPathComponent("rows.json")
        let early = ScriptedExportInteraction(destination: destination) { collections in
            collections.first.map { CollectionExportSelection(collection: $0, scope: .loadedRows, format: .json) }
        }
        let refused = await CollectionExportCommand.run(
            controller: b, endpoint: "alice@host", interaction: early, limits: Self.answeredLimits
        )
        #expect(refused == .failed(CollectionExportError.sessionInactive.description), "\(refused)")
        #expect(early.offered.isEmpty && !early.destinationAsked)
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)
        // Once B's own session is established, the export names it.
        try await Self.welcomeAndMount(serverB, sessionID: "session-two", text: "two")
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "B established") {
            b.isEventDispatchEnabled && b.sessionId == "session-two"
                && applier.currentSnapshot.store.getModel(Self.modelID)?.getItemByIndex(0)?.value == .list([.string("two")])
        }
        let later = ScriptedExportInteraction(destination: destination) { collections in
            collections.first { $0.nodeID == Self.tableID }.map {
                CollectionExportSelection(collection: $0, scope: .loadedRows, format: .json)
            }
        }
        let written = await CollectionExportCommand.run(
            controller: b, endpoint: "alice@host", interaction: later, limits: Self.answeredLimits
        )
        #expect({ if case .exported = written { return true }; return false }(), "\(written)")
        let document = try CollectionExportEncoding.decodeJSON(Data(contentsOf: destination))
        #expect(document.identityScope.sessionID == "session-two" && document.source.sessionID == "session-two")
        #expect(document.rows.first?.cells == [.text("two")])
        await b.stop()
        await serverB.close()
    }

    /// Verification minor note: a send that never completes is bounded by the window's bound.
    @Test("A range request whose send stalls is bounded by the window bound", .timeLimit(.minutes(1)))
    @MainActor
    func stalledSendIsBounded() async throws {
        let fixture = try await Fixture()
        await fixture.transport.holdUISends()
        let clock = ContinuousClock()
        let started = clock.now
        let capture = try await fixture.controller.captureCollectionForExport(
            try fixture.selection(scope: .allRows), limits: Self.limits
        )
        let elapsed = clock.now - started
        #expect(elapsed >= .milliseconds(500) && elapsed < .seconds(5), "\(elapsed)")
        #expect(capture.missing.first == CollectionExportMissingRange(start: 0, count: 600, reason: .notDelivered))
        await fixture.stop()
    }

    /// Where the reconnect happens in the stale-controller tests.
    enum ChoiceStep: String, CaseIterable, Sendable {
        case options
        case save
        /// During the Save step, attempt B takes over the context while A is never stopped.
        case saveTakeoverWithoutStop
    }

    /// The user, scripted, while the connection is replaced during one of the two choices.
    @MainActor
    final class ReconnectDuringChoice: CollectionExportInteraction {
        let step: ChoiceStep
        let destination: URL
        let reconnect: @MainActor () async throws -> Void
        private(set) var reconnectError: (any Error)?

        init(step: ChoiceStep, destination: URL, reconnect: @escaping @MainActor () async throws -> Void) {
            self.step = step
            self.destination = destination
            self.reconnect = reconnect
        }

        func chooseSelection(from collections: [ExportableCollection], preferred: NodeId?) async -> CollectionExportSelection? {
            if step == .options { await run() }
            return collections.first { $0.nodeID == CollectionExportSessionTests.tableID }.map {
                CollectionExportSelection(collection: $0, scope: .loadedRows, format: .json)
            }
        }

        func chooseDestination(suggestedName: String, format: CollectionExportFormat) async -> URL? {
            if step != .options { await run() }
            return destination
        }

        private func run() async {
            do { try await reconnect() } catch { reconnectError = error }
        }
    }

    /// A WELCOME for `sessionID` and a mount of the fixture's table with ten rows reading `text`,
    /// items 1 to 10: a restarted app reusing every node, model and item ID.
    static func welcomeAndMount(_ server: PipeTransport, sessionID: String, text: String) async throws {
        var welcome = SRUIServerWelcome()
        welcome.coreVersion = SRUICoreVersion
        welcome.sessionID = sessionID
        welcome.requiredProfiles = ["org.srui.standard-widgets/1"]
        var welcomeMessage = SRUIMessage()
        welcomeMessage.serverWelcome = welcome
        try await server.send(data: try SRUIFraming.encodeFramed(welcomeMessage))
        var mount = SRUIMessage()
        mount.transaction = Transaction(
            baseRevision: .initial, newRevision: Revision(1),
            operations: Fixture.mountOperations + [.modelResetRange(
                id: modelID, startIndex: 0,
                items: (0..<10).map { ModelItem(itemID: ItemId($0 + 1), value: .list([.string(text)])) },
                totalCount: nil
            )]
        ).toWire()
        try await server.send(data: try SRUIFraming.encodeFramed(mount))
    }

    /// Verification F2r (the verifier's `staleControllerAfterReconnect` probe): the export starts
    /// on attempt A's controller; while a choice is open, A stops and attempt B takes over the same
    /// applier, outbox and continuity context with a fresh WELCOME for another session reusing every
    /// ID. A's export is refused and writes nothing; B's own export names B's session.
    @Test("A reconnect during a choice refuses the stale controller's export", arguments: ChoiceStep.allCases)
    @MainActor
    func staleControllerAfterReconnect(step: ChoiceStep) async throws {
        let applier = TransactionApplier()
        let outbox = EventOutbox()
        let continuity = SessionContinuityContext()
        let (clientA, serverA) = await PipeTransport.createPair()
        let a = SessionController(transport: clientA, applier: applier, outbox: outbox, continuityContext: continuity)
        try await a.start()
        try await Self.welcomeAndMount(serverA, sessionID: "session-one", text: "one")
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "A mounted") {
            applier.lastAppliedRevision == Revision(1) && a.isEventDispatchEnabled
        }
        var b: SessionController?
        var serverB: PipeTransport?
        let reconnect: @MainActor () async throws -> Void = {
            if step != .saveTakeoverWithoutStop {
                await a.stop()
                await serverA.close()
            }
            let (clientB, newServer) = await PipeTransport.createPair()
            let controller = SessionController(transport: clientB, applier: applier, outbox: outbox, continuityContext: continuity)
            b = controller
            serverB = newServer
            try await controller.start()
            try await Self.welcomeAndMount(newServer, sessionID: "session-two", text: "two")
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "B mounted") {
                controller.isEventDispatchEnabled && controller.sessionId == "session-two"
                    && applier.currentSnapshot.store.getModel(Self.modelID)?.getItemByIndex(0)?.value
                        == .list([.string("two")])
            }
        }
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let destination = folder.appendingPathComponent("rows.json")
        let interaction = ReconnectDuringChoice(step: step, destination: destination, reconnect: reconnect)
        let outcome = await CollectionExportCommand.run(
            controller: a, endpoint: "alice@host", interaction: interaction, limits: Self.answeredLimits
        )
        #expect(interaction.reconnectError == nil, "\(String(describing: interaction.reconnectError))")
        #expect(outcome == .failed(CollectionExportError.sessionChanged.description), "\(outcome)")
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)
        // The replaced controller can no longer pin or capture, in either scope.
        #expect(throws: CollectionExportError.sessionInactive) { _ = try a.pinForExport() }
        let table = try #require(a.exportableCollections().first { $0.nodeID == Self.tableID })
        for scope in CollectionExportScope.allCases {
            await #expect(throws: CollectionExportError.sessionInactive) {
                _ = try await a.captureCollectionForExport(
                    CollectionExportSelection(collection: table, scope: scope, format: .json), limits: Self.answeredLimits
                )
            }
        }
        // The current controller exports its own session.
        let current = try #require(b)
        let after = try await current.captureCollectionForExport(
            CollectionExportSelection(collection: table, scope: .loadedRows, format: .json), limits: Self.answeredLimits
        )
        #expect(after.sessionID == "session-two" && after.rows.first?.value == .list([.string("two")]))
        await current.stop()
        await serverB?.close()
        if step == .saveTakeoverWithoutStop {
            await a.stop()
            await serverA.close()
        }
    }

    @Test("A loaded-rows export sends nothing")
    @MainActor
    func loadedRowsSendNothing() async throws {
        let fixture = try await Fixture()
        await fixture.answerEveryRequest()
        let before = await fixture.transport.uiFrames
        let capture = try await fixture.controller.captureCollectionForExport(
            try fixture.selection(scope: .loadedRows), limits: Self.limits
        )
        #expect(await fixture.transport.uiFrames == before)
        #expect(capture.rows.isEmpty)
        #expect(capture.missing.first == CollectionExportMissingRange(start: 0, count: 600, reason: .notLoaded))
        await fixture.stop()
    }

    @Test("Cancelling either step sends nothing and writes nothing; completing writes only the chosen file")
    @MainActor
    func cancelWritesNothing() async throws {
        let fixture = try await Fixture()
        await fixture.answerEveryRequest()
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let destination = folder.appendingPathComponent("rows.json")
        let framesBefore = await fixture.transport.uiFrames

        let cancelOptions = ScriptedExportInteraction(destination: destination) { _ in nil }
        let first = await CollectionExportCommand.run(
            controller: fixture.controller, endpoint: "alice@host", interaction: cancelOptions, limits: Self.limits
        )
        #expect(first == .cancelled && !cancelOptions.destinationAsked)
        #expect(cancelOptions.offered.map(\.nodeID) == [Self.tableID])

        let selection = try fixture.selection(scope: .allRows)
        let cancelSave = ScriptedExportInteraction(destination: nil) { _ in selection }
        let second = await CollectionExportCommand.run(
            controller: fixture.controller, endpoint: "alice@host", interaction: cancelSave, limits: Self.limits
        )
        #expect(second == .cancelled && cancelSave.suggestedNames == ["Rows-export.json"])
        #expect(await fixture.transport.uiFrames == framesBefore, "a cancelled export requests nothing")
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty)

        let save = ScriptedExportInteraction(destination: destination) { _ in selection }
        let third = await CollectionExportCommand.run(
            controller: fixture.controller, endpoint: "alice@host", interaction: save, limits: Self.answeredLimits
        )
        #expect(third == .exported(destination: destination, rows: 600, complete: false, missingRanges: 1))
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path) == ["rows.json"])
        let document = try CollectionExportEncoding.decodeJSON(Data(contentsOf: destination))
        #expect(document.source.endpoint == "alice@host" && document.source.sessionID == "export-session")
        #expect(document.identityScope.sessionID == "export-session")
        #expect(document.scope.requested == .allRows && document.scope.rowLimit == 600)
        #expect(document.columns.map(\.sensitivity) == ["public"] && document.columns.map(\.unit) == ["undeclared"])
        #expect(document.rows.first?.cells == [.text("row 0")])
        await fixture.stop()
    }

    @Test("A session window must be chosen; without one the manager asks nothing")
    @MainActor
    func managerNeedsASessionWindow() async throws {
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let manager = ConnectionManager(store: SavedConnectionStore(url: folder.appendingPathComponent("c.json")))
        let interaction = ScriptedExportInteraction(destination: folder.appendingPathComponent("x.csv")) { _ in nil }
        let outcome = await manager.exportCollection(from: nil, interaction: interaction)
        #expect(outcome == .failed("Choose a window of a connected session first."))
        #expect(interaction.offered.isEmpty && !interaction.destinationAsked)
        #expect(!manager.isExporting)
    }

    /// Codex review (PR #149): two collections with the same label and type, and a third. The
    /// chooser lists all three under distinct titles, and choosing each one exports exactly that
    /// collection.
    @Test("Collections sharing a label stay distinct in the chooser and each exports itself")
    @MainActor
    func duplicateLabelsExportTheChosenCollection() async throws {
        let (client, server) = await PipeTransport.createPair()
        let applier = TransactionApplier()
        let controller = SessionController(transport: client, applier: applier)
        try await controller.start()
        var welcome = SRUIServerWelcome()
        welcome.coreVersion = SRUICoreVersion
        welcome.sessionID = "duplicate-labels"
        welcome.requiredProfiles = ["org.srui.standard-widgets/1"]
        var welcomeMessage = SRUIMessage()
        welcomeMessage.serverWelcome = welcome
        try await server.send(data: try SRUIFraming.encodeFramed(welcomeMessage))
        // (node, model, label, cell text)
        let tables: [(UInt64, UInt64, String, String)] = [
            (12, 99, "Processes", "first"), (13, 100, "Processes", "second"), (14, 101, "Alerts", "third"),
        ]
        var operations: [StoreOperation] = [.createNode(id: NodeId(1), nodeType: .surface)]
        for (node, model, label, text) in tables {
            operations += [
                .createModel(id: ModelId(model), modelType: .table, itemCount: 2),
                .createNode(id: NodeId(node), nodeType: .table, parentID: NodeId(1), properties: [
                    Property(property: .label, value: .string(label)),
                    Property(property: .modelRef, value: .unsignedInt(model)),
                    Property(property: .columns, value: .list([.string("Name")])),
                    Property(property: .columnSensitivities,
                             value: .list([.enumToken(StandardColumnSensitivity.public.enumToken)])),
                ]),
                .modelResetRange(id: ModelId(model), startIndex: 0, items: (0..<2).map {
                    ModelItem(itemID: ItemId($0 + 1), value: .list([.string(text)]))
                }, totalCount: nil),
            ]
        }
        var mount = SRUIMessage()
        mount.transaction = Transaction(baseRevision: .initial, newRevision: Revision(1), operations: operations).toWire()
        try await server.send(data: try SRUIFraming.encodeFramed(mount))
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "three tables mounted") {
            applier.lastAppliedRevision == Revision(1) && controller.isEventDispatchEnabled
        }
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        for (position, (node, model, _, text)) in tables.enumerated() {
            var titles: [String] = []
            let destination = folder.appendingPathComponent("choice-\(position).json")
            let interaction = ScriptedExportInteraction(destination: destination) { collections in
                let form = CollectionExportOptionsForm(collections: collections, preferred: nil)
                titles = form.collectionPopUp.itemTitles
                form.chooseCollection(at: position)
                form.formatPopUp.selectItem(at: 1)
                return form.selection
            }
            let outcome = await CollectionExportCommand.run(
                controller: controller, endpoint: "alice@host", interaction: interaction, limits: Self.answeredLimits
            )
            #expect({ if case .exported = outcome { return true }; return false }(), "\(outcome)")
            #expect(titles == [
                "Processes (table) — 1 of 2", "Processes (table) — 2 of 2", "Alerts (table)",
            ], "\(titles)")
            let document = try CollectionExportEncoding.decodeJSON(Data(contentsOf: destination))
            #expect(document.source.nodeID == node && document.source.modelID == model, "choice \(position)")
            #expect(document.rows.map(\.cells) == [[.text(text)], [.text(text)]], "choice \(position)")
        }
        await controller.stop()
        await server.close()
    }

    /// When the server rebinds the chosen table to another model (columns unchanged), and the
    /// export's scope.
    enum RebindCase: String, CaseIterable, Sendable {
        case duringOptionsLoaded, duringOptionsAll, duringSaveLoaded, duringSaveAll, betweenWindowsAll
        case unchangedLoaded, unchangedAll

        var scope: CollectionExportScope {
            rawValue.hasSuffix("Loaded") ? .loadedRows : .allRows
        }
    }

    /// Codex review (PR #149, second thread): a rebind of the chosen collection's `model_ref` to
    /// another model with the same columns, during the options step, during the Save step or
    /// between all-rows windows, refuses the export with `collectionRebound` and writes nothing;
    /// with the binding unchanged the export is written and names the chosen model.
    @Test("A collection rebound to another model after the choice refuses the export", arguments: RebindCase.allCases)
    @MainActor
    func reboundCollectionRefusesTheExport(rebind: RebindCase) async throws {
        let fixture = try await Fixture()
        // The chosen model's replica holds 600 rows reading `chosen` (the export's row bound), or
        // only the first 256 when the rebind happens between windows, so rows are requested.
        let seeded = rebind == .betweenWindowsAll ? 256 : 600
        await fixture.commit([.modelResetRange(id: Self.modelID, startIndex: 0, items: (0..<seeded).map {
            ModelItem(itemID: ItemId(UInt64($0) + 1), value: .list([.string("chosen")]))
        }, totalCount: nil)])
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "rows seeded") {
            fixture.applier.currentSnapshot.store.getModel(Self.modelID)?.cachedItemCount == seeded
        }
        let rebound = DeletionFlag()
        let rebindNow: @Sendable () async -> Void = { [fixture] in
            guard rebound.markOnce() else { return }
            await fixture.commit([
                .createModel(id: ModelId(200), modelType: .table, itemCount: 600),
                .modelResetRange(id: ModelId(200), startIndex: 0, items: (0..<600).map {
                    ModelItem(itemID: ItemId($0 + 1), value: .list([.string("other model")]))
                }, totalCount: nil),
                .setProperty(id: Self.tableID, property: .modelRef, value: .unsignedInt(200)),
            ])
        }
        let applier = fixture.applier
        let waitForRebind: @MainActor () async throws -> Void = {
            await rebindNow()
            try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "rebound") {
                applier.currentSnapshot.store.getNode(Self.tableID)?.modelRef == ModelId(200)
            }
        }
        await fixture.transport.onRangeRequest { [fixture] request in
            if rebind == .betweenWindowsAll {
                await rebindNow()
                return
            }
            let items = (request.startIndex..<(request.startIndex + request.count)).map {
                ModelItem(itemID: ItemId($0 + 1), value: .list([.string("chosen")]))
            }
            await fixture.commit([.modelResetRange(id: Self.modelID, startIndex: request.startIndex, items: items, totalCount: nil)])
        }
        let folder = try makeExportFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let destination = folder.appendingPathComponent("rows.json")
        let interaction = RebindingInteraction(destination: destination, scope: rebind.scope) { step in
            switch (rebind, step) {
            case (.duringOptionsLoaded, .options), (.duringOptionsAll, .options),
                 (.duringSaveLoaded, .save), (.duringSaveAll, .save):
                try await waitForRebind()
            default:
                break
            }
        }
        var limits = Self.answeredLimits
        if rebind == .betweenWindowsAll { limits.pageTimeout = .seconds(5) }
        let outcome = await CollectionExportCommand.run(
            controller: fixture.controller, endpoint: "alice@host", interaction: interaction, limits: limits
        )
        #expect(interaction.error == nil, "\(String(describing: interaction.error))")
        switch rebind {
        case .unchangedLoaded, .unchangedAll:
            #expect({ if case .exported = outcome { return true }; return false }(), "\(outcome)")
            let document = try CollectionExportEncoding.decodeJSON(Data(contentsOf: destination))
            #expect(document.source.modelID == Self.modelID.value && document.identityScope.modelID == Self.modelID.value)
            #expect(document.rows.allSatisfy { $0.cells == [.text("chosen")] } && document.rows.count == 600)
        default:
            #expect(outcome == .failed(CollectionExportError.collectionRebound(Self.tableID).description), "\(rebind): \(outcome)")
            #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).isEmpty, "\(rebind)")
        }
        await fixture.stop()
    }

    /// The user, scripted: chooses the fixture's table in `scope` as JSON, running `during` at each
    /// of the two choices.
    @MainActor
    final class RebindingInteraction: CollectionExportInteraction {
        let destination: URL
        let scope: CollectionExportScope
        let during: @MainActor (ChoiceStep) async throws -> Void
        private(set) var error: (any Error)?

        init(destination: URL, scope: CollectionExportScope, during: @escaping @MainActor (ChoiceStep) async throws -> Void) {
            self.destination = destination
            self.scope = scope
            self.during = during
        }

        func chooseSelection(from collections: [ExportableCollection], preferred: NodeId?) async -> CollectionExportSelection? {
            let chosen = collections.first { $0.nodeID == CollectionExportSessionTests.tableID }
            do { try await during(.options) } catch { self.error = error }
            return chosen.map { CollectionExportSelection(collection: $0, scope: scope, format: .json) }
        }

        func chooseDestination(suggestedName: String, format: CollectionExportFormat) async -> URL? {
            do { try await during(.save) } catch { self.error = error }
            return destination
        }
    }

    @Test("The options form starts with every sensitive and undeclared column unticked")
    @MainActor
    func optionsFormDefaults() throws {
        let collections = [
            ExportableCollection(
                nodeID: NodeId(5), nodeType: .table, label: "Processes", modelID: ModelId(1), itemCount: 2,
                cachedRowCount: 2,
                columns: [
                    CollectionExportColumn(index: 0, heading: "PID", unit: .declared(.none), sensitivity: .public),
                    CollectionExportColumn(index: 1, heading: "Command", unit: .declared(.none), sensitivity: .sensitive),
                ]
            ),
            ExportableCollection(
                nodeID: NodeId(7), nodeType: .table, label: "Alerts", modelID: ModelId(2), itemCount: 1,
                cachedRowCount: 1,
                columns: [CollectionExportColumn(index: 0, heading: "Subject", unit: .undeclared, sensitivity: .undeclared)]
            ),
        ]
        let form = CollectionExportOptionsForm(collections: collections, preferred: NodeId(7))
        #expect(form.chosenCollection?.nodeID == NodeId(7))
        #expect(form.columnCheckboxes.map(\.state) == [.off])
        #expect(form.selection?.includeUndeclared == [])
        form.chooseCollection(at: 0)
        #expect(form.columnCheckboxes.map(\.state) == [.on, .off])
        #expect(form.columnCheckboxes.map(\.isEnabled) == [false, true])
        #expect(form.columnCheckboxes[1].title.contains("sensitive"))
        #expect(form.selection?.includeSensitive == [] && form.selection?.scope == .loadedRows && form.selection?.format == .csv)
        form.columnCheckboxes[1].state = .on
        form.scopePopUp.selectItem(at: 1)
        form.formatPopUp.selectItem(at: 1)
        let chosen = try #require(form.selection)
        #expect(chosen.includeSensitive == [1] && chosen.includeUndeclared.isEmpty)
        #expect(chosen.scope == .allRows && chosen.format == .json)
        // Choosing another collection starts its columns unticked again.
        form.chooseCollection(at: 1)
        form.chooseCollection(at: 0)
        #expect(form.selection?.includeSensitive == [])

        let panel = NSSavePanel()
        CollectionExportSavePanel.configure(panel, suggestedName: "Processes-export.csv", format: .csv)
        #expect(panel.nameFieldStringValue == "Processes-export.csv")
        #expect(panel.allowedContentTypes == [.commaSeparatedText])
        CollectionExportSavePanel.configure(panel, suggestedName: "Processes-export.json", format: .json)
        #expect(panel.allowedContentTypes == [.json])
    }
}
