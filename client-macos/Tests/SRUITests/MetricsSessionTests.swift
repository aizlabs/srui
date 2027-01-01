//
// MetricsSessionTests.swift
// SRUITests
//
// PX-073 on the real generic client (SessionController + TransactionApplier + AppKitRenderer)
// against an in-process server over a PipeTransport (`metrics-profile.md` 3.2 N2/N3, 8, 10.2, 12;
// D1 §11.1, §12.2, §15). A client that offers `io.github.aizlabs.srui.metrics/1` in
// `ClientHello.profiles` and gets it negotiated and mapped renders the profile natively, suppresses
// the fallback and refuses rule breaks fail-closed; a client that does not offer it (or offers only
// `/2`) mounts the Standard Widget fallback and refuses nothing. The same series streams with the
// same frames and bytes whatever the window size and display cadence, and local resizing, the
// crosshair and animation send nothing.
//

import AppKit
import Foundation
import Metrics
import MetricsFixtureSupport
import Protocol
import RendererAppKit
import SemanticModel
@testable import Session
import Testing
import TransportSSH

/// Every message the client sent, in order, re-encoded as framed bytes.
actor MetricsClientFrameCapture {
    private(set) var frames: [Data] = []
    private(set) var messages: [SRUIMessage] = []
    private var task: Task<Void, Never>?

    func start(draining transport: any Transport) {
        let stream = transport.receiveStream()
        task = Task { [weak self] in
            var decoder = SRUIMessageStreamDecoder()
            do {
                for try await chunk in stream {
                    for message in try decoder.appendAndExtract(incoming: chunk) {
                        await self?.append(message, try SRUIFraming.encodeFramed(message))
                    }
                }
            } catch {
                // Teardown closes the transport.
            }
        }
    }

    private func append(_ message: SRUIMessage, _ frame: Data) {
        messages.append(message)
        frames.append(frame)
    }

    func stop() { task?.cancel() }
}

@Suite(.timeLimit(.minutes(2)))
@MainActor
struct MetricsSessionTests {
    static let offeringV1: CapabilitySet = [Profile.standardWidgetsV1, Profile.terminalV1, MetricsProfile.profileV1]
    static let notOffering: CapabilitySet = [Profile.standardWidgetsV1, Profile.terminalV1]
    static let offeringOnlyV2: CapabilitySet = [Profile.standardWidgetsV1, Profile(uncheckedName: MetricsProfile.name, version: 2)]

    struct Run {
        let controller: SessionController
        let applier: TransactionApplier
        let renderer: AppKitRenderer
        let capture: MetricsClientFrameCapture
        let client: PipeTransport
        let server: PipeTransport
        var serverFrames: [Data] = []

        mutating func send(_ transaction: Transaction) async throws {
            var message = SRUIMessage()
            message.transaction = transaction.toWire()
            let frame = try SRUIFraming.encodeFramed(message)
            serverFrames.append(frame)
            try await server.send(data: frame)
        }

        func stop() async {
            await controller.stop()
            await capture.stop()
            await client.close()
            await server.close()
            await MainActor.run { renderer.registry.handle(for: NodeId(1))?.window?.close() }
        }
    }

    /// Connects a client, negotiates (the server advertises `/1` with `mapping` when given) and
    /// streams `fixture`'s setup transactions.
    private func connect(
        offering capabilities: CapabilitySet?,
        mapping namespaceID: UInt32? = MetricsFixtures.namespaceID,
        fixture: String = "01-negotiated-cpu-graph.json"
    ) async throws -> Run {
        let (clientTransport, serverTransport) = await PipeTransport.createPair()
        let applier = TransactionApplier()
        let renderer = AppKitRenderer()
        renderer.controlFactory.metricsUTCOffsetSeconds = 0
        let controller = capabilities.map {
            SessionController(transport: clientTransport, applier: applier, renderer: renderer, clientCapabilities: $0)
        } ?? SessionController(transport: clientTransport, applier: applier, renderer: renderer)
        controller.attachRenderer(renderer)
        let capture = MetricsClientFrameCapture()
        await capture.start(draining: serverTransport)
        try await controller.start()

        var welcome = SRUIServerWelcome()
        welcome.coreVersion = SRUICoreVersion
        welcome.sessionID = "metrics-session"
        welcome.requiredProfiles = ["org.srui.standard-widgets/1"]
        welcome.optionalProfiles = [MetricsProfile.uri]
        if let namespaceID {
            var mapping = Srui_Protocol_ExtensionNamespaceMapping()
            mapping.extensionUri = MetricsProfile.uri
            mapping.namespaceID = namespaceID
            welcome.extensionNamespaces = [mapping]
        }
        var welcomeMessage = SRUIMessage()
        welcomeMessage.serverWelcome = welcome
        try await serverTransport.send(data: try SRUIFraming.encodeFramed(welcomeMessage))

        var run = Run(controller: controller, applier: applier, renderer: renderer, capture: capture,
                      client: clientTransport, server: serverTransport)
        guard namespaceID != nil || capabilities?.contains(MetricsProfile.profileV1) == false else {
            return run
        }
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "handshake") {
            controller.isHandshakeComplete
        }
        var revision = Revision.initial
        for ops in try MetricsFixtures.setupTransactions(try MetricsFixtures.load(fixture)) {
            try await run.send(Transaction(baseRevision: revision, newRevision: revision.next, operations: ops))
            revision = revision.next
        }
        let target = revision
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "fixture mounted") {
            applier.lastAppliedRevision == target && renderer.registry.handle(for: NodeId(10)) != nil
        }
        return run
    }

    private func hello(_ run: Run) async throws -> SRUIClientHello {
        try await AsyncTestSupport.eventuallyAsync(timeout: .roundTrip, description: "CLIENT_HELLO") {
            await run.capture.messages.contains { if case .clientHello = $0.msg { return true }; return false }
        }
        for message in await run.capture.messages {
            if case .clientHello(let hello) = message.msg { return hello }
        }
        throw MetricsFixtureError.malformed("no hello")
    }

    @Test("Offering the profile renders natively and suppresses the fallback; not offering mounts it")
    func nativeOrFallbackFollowsTheOffer() async throws {
        for (offer, native) in [(Optional<CapabilitySet>.none, true), (Self.offeringV1, true), (Self.notOffering, false), (Self.offeringOnlyV2, false)] {
            let run = try await connect(offering: offer)
            let hello = try await hello(run)
            #expect(hello.profiles.contains(MetricsProfile.uri) == native, "ClientHello.profiles offers /1 exactly when the client implements it")
            let graph = run.renderer.registry.handle(for: NodeId(10))?.view
            if native {
                #expect(run.controller.negotiatedCapabilities?.contains(MetricsProfile.profileV1) == true)
                #expect(graph is MetricsGraphView)
                #expect(run.renderer.registry.handle(for: NodeId(11)) == nil, "the fallback Table is suppressed")
                #expect((run.applier.stagingValidator as? MetricsStagingValidator)?.namespace == MetricsFixtures.namespace)
            } else {
                #expect(run.controller.negotiatedCapabilities?.contains(MetricsProfile.profileV1) == false)
                #expect(!(graph is MetricsGraphView))
                #expect(run.renderer.registry.handle(for: NodeId(11)) != nil, "the fallback Table is mounted")
                #expect(run.applier.stagingValidator == nil, "a base client refuses nothing (N3)")
            }
            #expect(!run.controller.isDiverged)
            await run.stop()
        }
    }

    @Test("The namespace is the session's: a capable client registers whatever extension_namespaces maps")
    func namespaceIsNeverAssumed() async throws {
        let run = try await connect(offering: Self.offeringV1, mapping: 7, fixture: "01-negotiated-cpu-graph.json")
        defer { Task { await run.stop() } }
        // The fixture uses namespace 2, which this session never mapped: its graph is an unknown
        // extension here and mounts its fallback, while namespace 7 holds the native kinds.
        let factory = run.renderer.controlFactory
        #expect(factory.extensionKind(for: TypeRef(namespaceID: 7, localID: MetricsTypeID.seriesGraph)) == .metricsSeriesGraph)
        #expect(factory.extensionKind(for: TypeRef(namespaceID: 7, localID: MetricsTypeID.gauge)) == .metricsGauge)
        #expect(factory.extensionKind(for: TypeRef(namespaceID: 2, localID: MetricsTypeID.seriesGraph)) == nil)
        #expect((run.applier.stagingValidator as? MetricsStagingValidator)?.namespace.id == 7)
        #expect(run.renderer.registry.handle(for: NodeId(11)) != nil)
    }

    @Test("A negotiated profile without a namespace mapping fails the handshake (fixture 06)")
    func unmappedProfileFailsTheHandshake() async throws {
        let failure = ManagedAtomic<SessionFailure?>(nil)
        let run = try await connect(offering: Self.offeringV1, mapping: nil)
        run.controller.onFailure = { failure.store($0) }
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "unmapped profile refused") {
            run.controller.isDiverged
        }
        #expect(!run.controller.isHandshakeComplete)
        await run.stop()
    }

    @Test("A rule break fails the capable client closed with the rule ID; the base client applies it")
    func ruleBreaksFailClosedOnlyOnTheCapableClient() async throws {
        let fixture = try MetricsFixtures.load("04-gaps-and-staleness.json")
        let repeated = try MetricsFixtures.operations(try MetricsFixtures.caseNamed(fixture, "repeated-gap-reason")["ops"])
        for capable in [true, false] {
            let failure = ManagedAtomic<SessionFailure?>(nil)
            var run = try await connect(offering: capable ? Self.offeringV1 : Self.notOffering, fixture: "04-gaps-and-staleness.json")
            run.controller.onFailure = { failure.store($0) }
            let before = run.applier.currentSnapshot
            try await run.send(Transaction(baseRevision: before.revision, newRevision: before.revision.next, operations: repeated))
            if capable {
                try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "capable refusal") {
                    run.controller.isDiverged && failure.load() != nil
                }
                guard case .replicaDiverged(.opFailed(_, .operationError(let message)))? = failure.load() else {
                    Issue.record("expected a fail-closed apply failure, got \(String(describing: failure.load()))")
                    await run.stop()
                    continue
                }
                #expect(message.hasPrefix("metrics_profile_violation:T4"), "\(message)")
                #expect(run.applier.currentSnapshot == before, "the refused transaction left no trace")
                let graph = try #require(run.renderer.registry.handle(for: NodeId(10))?.view as? MetricsGraphView)
                #expect(graph.snapshot?.newestOffset == 7000, "the window keeps the last applied revision")
            } else {
                try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "base apply") {
                    run.applier.lastAppliedRevision == before.revision.next
                }
                #expect(!run.controller.isDiverged)
            }
            await run.stop()
        }
    }

    // MARK: Renegotiation on RESUME_OK (validator replaced or cleared, ledger seeded from the replica)

    /// An applier holding `fixture`'s setup at its committed revisions, as a client's replica does
    /// when it reconnects (applied without a validator, as the earlier session's base path).
    private func populatedApplier(_ fixture: String) throws -> TransactionApplier {
        let applier = TransactionApplier()
        for ops in try MetricsFixtures.setupTransactions(try MetricsFixtures.load(fixture)) {
            guard case .success = applier.apply(baseRevision: applier.lastAppliedRevision, operations: ops) else {
                throw MetricsFixtureError.malformed("\(fixture) setup")
            }
        }
        return applier
    }

    struct Resumed {
        let controller: SessionController
        let client: PipeTransport
        let server: PipeTransport
        let capture: MetricsClientFrameCapture
        let failure: ManagedAtomic<SessionFailure?>

        func send(_ ops: [StoreOperation], on applier: TransactionApplier) async throws {
            let base = applier.lastAppliedRevision
            var message = SRUIMessage()
            message.transaction = Transaction(baseRevision: base, newRevision: base.next, operations: ops).toWire()
            try await server.send(data: try SRUIFraming.encodeFramed(message))
        }

        func stop() async {
            await controller.stop()
            await capture.stop()
            await client.close()
            await server.close()
        }
    }

    /// Resumes a session over `applier`'s replica; the server answers RESUME_OK advertising the
    /// metrics profile mapped to `metricsNamespace`, or not advertising it at all.
    private func resume(applier: TransactionApplier, metricsNamespace: UInt32?) async throws -> Resumed {
        let (clientTransport, serverTransport) = await PipeTransport.createPair()
        let controller = SessionController(
            transport: clientTransport, applier: applier, sessionId: "metrics-resume", clientCapabilities: Self.offeringV1
        )
        let failure = ManagedAtomic<SessionFailure?>(nil)
        controller.onFailure = { failure.store($0) }
        let capture = MetricsClientFrameCapture()
        await capture.start(draining: serverTransport)
        try await controller.start()
        try await AsyncTestSupport.eventuallyAsync(timeout: .roundTrip, description: "CLIENT_RESUME") {
            await capture.messages.contains { if case .clientResume = $0.msg { return true }; return false }
        }
        var resumeOk = SRUIServerResumeOk()
        resumeOk.sessionID = "metrics-resume"
        resumeOk.requiredProfiles = ["org.srui.standard-widgets/1"]
        if let metricsNamespace {
            resumeOk.optionalProfiles = [MetricsProfile.uri]
            var mapping = Srui_Protocol_ExtensionNamespaceMapping()
            mapping.extensionUri = MetricsProfile.uri
            mapping.namespaceID = metricsNamespace
            resumeOk.extensionNamespaces = [mapping]
        }
        var message = SRUIMessage()
        message.serverResumeOk = resumeOk
        try await serverTransport.send(data: try SRUIFraming.encodeFramed(message))
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "resume handshake") {
            controller.isHandshakeComplete
        }
        return Resumed(controller: controller, client: clientTransport, server: serverTransport, capture: capture, failure: failure)
    }

    @Test("Renegotiation replaces or clears the validator: no stale namespace ever refuses content")
    func renegotiationReplacesOrClearsTheValidator() async throws {
        // Namespace 2 held the metrics profile in an earlier negotiation on this shared applier.
        // The resumed session maps nothing (or maps the profile to 7), so a node of type (2, 1)
        // is an unknown extension with a fallback child, which every client accepts.
        let unknownExtension: [StoreOperation] = [
            StoreOperation.createNode(id: NodeId(500), nodeType: TypeRef(namespaceID: 2, localID: 1), parentID: NodeId(1), childIndex: nil, properties: [Property]()),
            StoreOperation.createNode(id: NodeId(501), nodeType: .text, parentID: NodeId(500), childIndex: nil,
                                      properties: [Property(property: .text, value: .string("fallback"))]),
        ]
        for remapped in [Optional<UInt32>.none, 7] {
            let applier = try populatedApplier("01-negotiated-cpu-graph.json")
            let stale = MetricsStagingValidator(namespace: MetricsFixtures.namespace, seededFrom: applier.store)
            applier.stagingValidator = stale
            let session = try await resume(applier: applier, metricsNamespace: remapped)
            if let remapped {
                let current = try #require(applier.stagingValidator as? MetricsStagingValidator)
                #expect(current !== stale)
                #expect(current.namespace.id == remapped, "the validator follows the session's mapping")
            } else {
                #expect(applier.stagingValidator == nil, "a session without the profile runs no validator")
            }
            let target = applier.lastAppliedRevision.next
            try await session.send(unknownExtension, on: applier)
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "unknown extension applied") {
                applier.lastAppliedRevision == target || session.controller.isDiverged
            }
            #expect(!session.controller.isDiverged, "no false failure: \(String(describing: session.failure.load()))")
            #expect(applier.lastAppliedRevision == target)
            await session.stop()
        }
    }

    @Test("After RESUME_OK the ledger starts from the held replica: series-id reuse (D1) and a 17th graph (S4) are refused")
    func resumedLedgerIsSeededFromTheReplica() async throws {
        // D1: fixture 01's replica holds series 1. Removing it is accepted; re-adding id 1 is reuse.
        let applier = try populatedApplier("01-negotiated-cpu-graph.json")
        let session = try await resume(applier: applier, metricsNamespace: MetricsFixtures.namespaceID)
        let validator = try #require(applier.stagingValidator as? MetricsStagingValidator)
        #expect(validator.ledger.graphsCreated == 1 && validator.ledger.usedSeriesIDs.contains(1))
        let removed = applier.lastAppliedRevision.next
        try await session.send([
            .modelDelete(id: ModelId(100), index: 0, count: 1, itemIds: []),
            .modelDelete(id: ModelId(101), index: 0, count: 5, itemIds: []),
            .modelDelete(id: ModelId(119), index: 0, count: 5, itemIds: []),
        ], on: applier)
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "series removed") {
            applier.lastAppliedRevision == removed
        }
        let p = { (local: UInt32) in MetricsFixtures.namespace.property(local) }
        let reused = ModelItem(itemID: ItemId(1), value: .null, properties: [
            (p(17), .string("host/cpu/busy")), (p(18), .string("CPU busy")), (p(19), .string("primary")),
            (p(20), .unsignedInt(101)), (p(21), .string("interval")), (p(9), .unsignedInt(1000)),
            (p(10), .string("host")), (p(11), .string("host")), (p(1), .string("percent")),
        ])
        try await session.send([.modelInsert(id: ModelId(100), index: 0, items: [reused])], on: applier)
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "series-id reuse refused") {
            session.controller.isDiverged && session.failure.load() != nil
        }
        if case .replicaDiverged(.opFailed(_, .operationError(let message)))? = session.failure.load() {
            #expect(message.hasPrefix("metrics_profile_violation:D1"), "\(message)")
        } else {
            Issue.record("expected a D1 refusal, got \(String(describing: session.failure.load()))")
        }
        #expect(applier.lastAppliedRevision == removed)
        await session.stop()

        // S4: fixture 05's replica holds 3 graphs; its 17th-graph case creates 14 more.
        let graphs = try populatedApplier("05-window-bounds.json")
        let graphSession = try await resume(applier: graphs, metricsNamespace: MetricsFixtures.namespaceID)
        let before = graphs.lastAppliedRevision
        let seventeenth = try MetricsFixtures.operations(
            try MetricsFixtures.caseNamed(try MetricsFixtures.load("05-window-bounds.json"), "seventeenth-graph-in-a-session")["ops"]
        )
        try await graphSession.send(seventeenth, on: graphs)
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "17th graph refused") {
            graphSession.controller.isDiverged && graphSession.failure.load() != nil
        }
        if case .replicaDiverged(.opFailed(_, .operationError(let message)))? = graphSession.failure.load() {
            #expect(message.hasPrefix("metrics_profile_violation:S4"), "\(message)")
        } else {
            Issue.record("expected an S4 refusal, got \(String(describing: graphSession.failure.load()))")
        }
        #expect(graphs.lastAppliedRevision == before)
        await graphSession.stop()
    }

    // MARK: Ledger continuity across reconnects (PR #132 review)

    private static let removeSeriesOne: [StoreOperation] = [
        .modelDelete(id: ModelId(100), index: 0, count: 1, itemIds: []),
        .modelDelete(id: ModelId(101), index: 0, count: 5, itemIds: []),
        .modelDelete(id: ModelId(119), index: 0, count: 5, itemIds: []),
    ]

    private static func seriesOneDescriptor() -> ModelItem {
        let p = { (local: UInt32) in MetricsFixtures.namespace.property(local) }
        return ModelItem(itemID: ItemId(1), value: .null, properties: [
            (p(17), .string("host/cpu/busy")), (p(18), .string("CPU busy")), (p(19), .string("primary")),
            (p(20), .unsignedInt(101)), (p(21), .string("interval")), (p(9), .unsignedInt(1000)),
            (p(10), .string("host")), (p(11), .string("host")), (p(1), .string("percent")),
        ])
    }

    /// Sends `ops` on a live session and waits for the commit.
    private func commit(_ run: inout Run, _ ops: [StoreOperation]) async throws {
        let base = run.applier.lastAppliedRevision
        try await run.send(Transaction(baseRevision: base, newRevision: base.next, operations: ops))
        let applier = run.applier
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "commit \(base.next)") {
            applier.lastAppliedRevision == base.next
        }
    }

    private func expectRefusal(_ session: Resumed, _ rule: String) async throws {
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "\(rule) refusal") {
            session.controller.isDiverged && session.failure.load() != nil
        }
        if case .replicaDiverged(.opFailed(_, .operationError(let message)))? = session.failure.load() {
            #expect(message.hasPrefix("metrics_profile_violation:\(rule)"), "\(message)")
        } else {
            Issue.record("expected a \(rule) refusal, got \(String(describing: session.failure.load()))")
        }
    }

    @Test("Resuming the same session keeps the observed history: a removed series id and a removed graph still count")
    func sameSessionResumeKeepsTheObservedLedger() async throws {
        // D1: the client watched series 1 being removed; after the reconnect its id is still used.
        var run = try await connect(offering: Self.offeringV1)
        let applier = run.applier
        let observed = try #require(applier.stagingValidator as? MetricsStagingValidator)
        try await commit(&run, Self.removeSeriesOne)
        await run.stop()
        let session = try await resume(applier: applier, metricsNamespace: MetricsFixtures.namespaceID)
        #expect(applier.stagingValidator === observed, "same session, same namespace: the validator is kept")
        #expect(observed.continuesSessionHistory)
        #expect(observed.ledger.usedSeriesIDs.contains(1), "a replica-seeded ledger would have forgotten it")
        let before = applier.lastAppliedRevision
        try await session.send([.modelInsert(id: ModelId(100), index: 0, items: [Self.seriesOneDescriptor()])], on: applier)
        try await expectRefusal(session, "D1")
        #expect(applier.lastAppliedRevision == before)
        await session.stop()

        // S4: the client watched 16 graphs being created and one removed; a 17th is still refused.
        let fixture = try MetricsFixtures.load("05-window-bounds.json")
        let seventeenth = try MetricsFixtures.operations(try MetricsFixtures.caseNamed(fixture, "seventeenth-graph-in-a-session")["ops"])
        let sixteenth = try MetricsFixtures.operations(try MetricsFixtures.caseNamed(fixture, "sixteenth-graph-in-a-session")["ops"])
        #expect(Array(seventeenth.prefix(sixteenth.count)) == sixteenth, "the 17th case is the 16th plus one graph")
        var graphs = try await connect(offering: Self.offeringV1, fixture: "05-window-bounds.json")
        let graphApplier = graphs.applier
        try await commit(&graphs, sixteenth)
        try await commit(&graphs, [.deleteNode(id: NodeId(2024))])
        #expect((graphApplier.stagingValidator as? MetricsStagingValidator)?.ledger.graphsCreated == 16)
        await graphs.stop()
        let graphSession = try await resume(applier: graphApplier, metricsNamespace: MetricsFixtures.namespaceID)
        let graphsBefore = graphApplier.lastAppliedRevision
        try await graphSession.send(Array(seventeenth.dropFirst(sixteenth.count)), on: graphApplier)
        try await expectRefusal(graphSession, "S4")
        #expect(graphApplier.lastAppliedRevision == graphsBefore)
        await graphSession.stop()
    }

    @Test("A fresh session (WELCOME) starts a new ledger instead of continuing the previous session's")
    func freshSessionStartsANewLedger() async throws {
        var run = try await connect(offering: Self.offeringV1)
        let applier = run.applier
        let observed = try #require(applier.stagingValidator as? MetricsStagingValidator)
        try await commit(&run, Self.removeSeriesOne)
        await run.stop()

        let (clientTransport, serverTransport) = await PipeTransport.createPair()
        let controller = SessionController(transport: clientTransport, applier: applier, clientCapabilities: Self.offeringV1)
        let capture = MetricsClientFrameCapture()
        await capture.start(draining: serverTransport)
        try await controller.start()
        var welcome = SRUIServerWelcome()
        welcome.coreVersion = SRUICoreVersion
        welcome.sessionID = "metrics-session-2"
        welcome.requiredProfiles = ["org.srui.standard-widgets/1"]
        welcome.optionalProfiles = [MetricsProfile.uri]
        var mapping = Srui_Protocol_ExtensionNamespaceMapping()
        mapping.extensionUri = MetricsProfile.uri
        mapping.namespaceID = MetricsFixtures.namespaceID
        welcome.extensionNamespaces = [mapping]
        var message = SRUIMessage()
        message.serverWelcome = welcome
        try await serverTransport.send(data: try SRUIFraming.encodeFramed(message))
        // WELCOME sets the phase, and with it `isHandshakeComplete`, before the controller applies the
        // extension namespaces and installs the new session's validator (the receive loop handles no
        // further message until it has). Wait for that last step, not only for the phase: the poll
        // otherwise sometimes reads the previous session's validator.
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "fresh session's validator installed") {
            controller.isHandshakeComplete && applier.stagingValidator !== observed
        }
        let fresh = try #require(applier.stagingValidator as? MetricsStagingValidator)
        #expect(fresh !== observed, "a new session gets a new validator")
        #expect(!fresh.continuesSessionHistory, "its first snapshot replaces the ledger")
        #expect(!fresh.ledger.usedSeriesIDs.contains(1), "the previous session's history is not carried over")
        await controller.stop()
        await capture.stop()
        await clientTransport.close()
        await serverTransport.close()
    }

    /// Streams ten reads of fixture 01's CPU series while the window takes `sizes` and the graph
    /// redraws at `cadence`; returns every frame each side sent after the mount.
    private func stream(sizes: [NSSize], cadence: Double) async throws -> (server: [Data], client: [Data], duringLocal: Int) {
        var run = try await connect(offering: Self.offeringV1)
        let window = try #require(run.renderer.registry.handle(for: NodeId(1))?.window)
        let graph = try #require(run.renderer.registry.handle(for: NodeId(10))?.view as? MetricsGraphView)
        graph.displayCadenceHz = cadence
        let panel = MetricsReadoutPanel()
        panel.surroundings.applicationIsActive = { true }
        panel.surroundings.windowIsSeen = { _ in true }
        panel.surroundings.windowIsUnderPointer = { _, _ in true }
        graph.readoutPanel = panel
        try await Task.sleep(for: .milliseconds(200))
        let clientAfterMount = await run.capture.frames.count
        let serverAfterMount = run.serverFrames.count
        var revision = run.applier.lastAppliedRevision
        var localChanges = 0
        for read in 0..<10 {
            let offset = UInt64(5000 + read * 1000)
            let value = Double(10 + read)
            let time = MetricsFormat.clock(unixMilliseconds: 1_800_000_000_000 + offset)
            try await run.send(Transaction(baseRevision: revision, newRevision: revision.next, operations: [
                .modelInsert(id: ModelId(101), index: UInt64(5 + read), items: [ModelItem(itemID: ItemId(offset), value: .float64(value))]),
                .modelInsert(id: ModelId(119), index: UInt64(5 + read), items: [ModelItem(
                    itemID: ItemId(UInt64(6 + read)),
                    value: .list([.string("CPU busy"), .string(time), .string(MetricsFormat.value(value, unit: .percent))])
                )]),
            ]))
            revision = revision.next
            let target = revision
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "read \(read) rendered") {
                run.applier.lastAppliedRevision == target && graph.snapshot?.newestOffset == offset
            }
            // Local presentation only: resize, redraw, move the crosshair.
            window.setContentSize(sizes[read % sizes.count])
            window.contentView?.layoutSubtreeIfNeeded()
            graph.display()
            let pointer = window.convertPoint(toScreen: graph.convert(NSPoint(x: graph.plotRect.midX, y: graph.plotRect.midY), to: nil))
            panel.surroundings.pointer = { pointer }
            graph.mouseMoved(with: try #require(NSEvent.mouseEvent(
                with: .mouseMoved, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
                context: nil, eventNumber: 0, clickCount: 0, pressure: 0
            )))
            #expect(graph.isCompact || graph.readout != nil)
            graph.moveCrosshair(by: -1)
            localChanges += 1
        }
        #expect(run.renderer.registry.handle(for: NodeId(10))?.view === graph, "every read updated the same native view")
        #expect(graph.snapshot?.series.first?.samples.count == 15)
        #expect(localChanges == 10)
        try await Task.sleep(for: .milliseconds(300))
        let client = Array(await run.capture.frames.dropFirst(clientAfterMount))
        let server = Array(run.serverFrames.dropFirst(serverAfterMount))
        #expect(!run.controller.isDiverged)
        await run.stop()
        return (server, client, client.count)
    }

    @Test("The same series at different window sizes and cadences has identical protocol traffic")
    func trafficIsIndependentOfSizeAndCadence() async throws {
        let small = try await stream(sizes: [NSSize(width: 360, height: 260), NSSize(width: 200, height: 120)], cadence: 30)
        let large = try await stream(sizes: [NSSize(width: 1400, height: 900), NSSize(width: 980, height: 700)], cadence: 120)
        #expect(small.server.count == 10 && large.server.count == 10, "one frame per read")
        #expect(small.server == large.server, "server frames are byte-identical")
        #expect(small.client == large.client, "client frames are byte-identical")
        #expect(small.client.isEmpty, "local resizing, redraws and the crosshair sent \(small.client.count) frame(s)")
        let bytes = small.server.reduce(0) { $0 + $1.count }
        print("metrics traffic: reads=10 serverFrames=\(small.server.count) serverBytes=\(bytes) "
            + "clientFrames(small)=\(small.client.count) clientFrames(large)=\(large.client.count)")
    }
}
