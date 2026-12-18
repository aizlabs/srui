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

    init(inner: PipeTransport) {
        self.inner = inner
        self.stream = inner.receiveStream()
    }

    func onRangeRequest(_ answer: @escaping @Sendable (SRUIClientModelRangeRequest) async -> Void) {
        self.answer = answer
    }

    func send(data: Data, logicalClass: LogicalChannelClass) async throws {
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

    /// A session with one 1,000-row table (`Name`, public) whose replica holds no row.
    final class Fixture: @unchecked Sendable {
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
                operations: [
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

        private func nextRevision() -> UInt64 {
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
