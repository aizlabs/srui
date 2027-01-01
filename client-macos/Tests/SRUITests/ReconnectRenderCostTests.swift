//
// ReconnectRenderCostTests.swift
// SRUITests
//
// What a same-session reconnect costs the native window, counted in renders and rebuilt views, not
// in time (§12.2, §18, §22.5; PX-073-G18): a resume keeps the tree the last connection left when it
// is this session's, and every replayed commit is still rendered on its own, in revision order.
//

import AppKit
import Foundation
import Protocol
import SemanticModel
import Testing
import TransportSSH

@testable import Collections
@testable import RendererAppKit
@testable import Session

@Suite("Reconnect render cost (§12.2, §18)", .timeLimit(.minutes(2)))
@MainActor
struct ReconnectRenderCostTests {
    private typealias Op = SemanticModel.Operation

    private static let sessionID = "reconnect-cost"
    private static let surface = NodeId(1), column = NodeId(2), text = NodeId(3), table = NodeId(4)
    private static let model = ModelId(1)

    private static let tree: [Op] = [
        .createModel(id: model, modelType: .table, itemCount: 5000),
        .modelResetRange(
            id: model, startIndex: 0,
            items: (0..<128).map { ModelItem(itemID: ItemId($0 + 1), value: .list([.string("row \($0)")])) }, totalCount: 5000),
        .createNode(id: surface, nodeType: .surface),
        .createNode(id: column, nodeType: .column, parentID: surface),
        .createNode(id: text, nodeType: .text, parentID: column, properties: [(.text, .string("before"))]),
        .createNode(id: table, nodeType: .table, parentID: column, properties: [
            (.columns, .list([.string("Name")])), (.modelRef, .unsignedInt(model.value)),
        ]),
    ]

    private static func message(_ base: UInt64, _ operations: [Op]) -> SRUIMessage {
        var message = SRUIMessage()
        message.transaction = Transaction(baseRevision: Revision(base), operations: operations).toWire()
        return message
    }

    /// What outlives one connection of a saved entry, as the connection manager keeps it.
    @MainActor
    private struct Entry {
        let applier = TransactionApplier(), outbox = EventOutbox()
        var renderer = AppKitRenderer(), continuity = SessionContinuityContext()
    }

    /// Runs `body` on one connection of `entry`, which ends whether `body` returns or throws.
    private func connected(
        _ entry: Entry, resuming sessionID: String? = nil,
        _ body: @MainActor (SessionController, PipeTransport) async throws -> Void
    ) async throws {
        let (client, server) = await PipeTransport.createPair()
        let controller = SessionController(
            transport: client, applier: entry.applier, outbox: entry.outbox, renderer: entry.renderer,
            sessionId: sessionID, clientCapabilities: [.standardWidgetsV1, .richtextV1], continuityContext: entry.continuity)
        controller.attachRenderer(entry.renderer)
        let result: Result<Void, any Error>
        do {
            try await controller.start()
            result = .success(try await body(controller, server))
        } catch {
            result = .failure(error)
        }
        await controller.stop()
        await server.close()
        try result.get()
    }

    private func send(_ messages: [SRUIMessage], on server: PipeTransport) async throws {
        try await server.send(data: messages.reduce(into: Data()) { $0 += try SRUIFraming.encodeFramed($1) })
    }

    private static func text(in renderer: AppKitRenderer) -> String? {
        (renderer.registry.view(for: text) as? NSTextField)?.stringValue
    }

    /// The first connection of an entry: a fresh session whose tree is mounted at revision 1.
    private func firstConnection(_ entry: Entry, sessionID: String = Self.sessionID) async throws {
        try await connected(entry) { controller, server in
            try await send([HandshakeFixtures.welcomeMessage(sessionId: sessionID), Self.message(0, Self.tree)], on: server)
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "the first tree") {
                Self.text(in: entry.renderer) == "before" && controller.queuedTransactionCountForTesting == 0
            }
        }
    }

    /// Accepts the resume, negotiating `profiles` again when given, and waits until it is live.
    private func accept(_ controller: SessionController, on server: PipeTransport, profiles: [String] = []) async throws {
        var resumeOK = SRUIMessage()
        resumeOK.serverResumeOk.sessionID = Self.sessionID
        resumeOK.serverResumeOk.requiredProfiles = profiles
        try await send([resumeOK], on: server)
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "the session resumed") {
            controller.isEventDispatchEnabled
        }
    }

    private func close(_ renderer: AppKitRenderer) { try? renderer.attach(store: SemanticStore()) }

    @Test("a resume at the state the window shows rebuilds nothing, and its replay is rendered commit by commit")
    func aResumeKeepsTheMountedTree() async throws {
        let entry = Entry()
        defer { close(entry.renderer) }
        try await firstConnection(entry)
        let views = entry.renderer.registry.allHandles.map { ObjectIdentifier($0.view) }
        let window = try #require(entry.renderer.registry.handle(for: Self.surface)?.window)

        try await connected(entry, resuming: Self.sessionID) { controller, server in
            try await accept(controller, on: server, profiles: ["org.srui.standard-widgets/1"])
            #expect(entry.renderer.registry.allHandles.map { ObjectIdentifier($0.view) } == views)
            #expect(entry.renderer.registry.handle(for: Self.surface)?.window === window && window.isVisible)

            // Sixty commits in one piece, as a server replays them.
            let shown = ManagedAtomic<[String]>([])
            controller.rendererDidRenderInterceptorForTesting = { [renderer = entry.renderer] in
                let text = await Self.text(in: renderer) ?? "-"
                shown.store(shown.load() + [text])
            }
            try await send((1...60).map {
                Self.message($0, [.setProperty(id: Self.text, property: .text, value: .string("sample \($0)"))])
            }, on: server)
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "the replay is shown") {
                Self.text(in: entry.renderer) == "sample 60" && controller.queuedTransactionCountForTesting == 0
            }
            #expect(shown.load() == (1...60).map { "sample \($0)" })
            #expect(entry.applier.lastAppliedRevision == Revision(61))
            #expect(entry.renderer.registry.allHandles.map { ObjectIdentifier($0.view) } == views)
        }
    }

    @Test("a renderer that shows another connection's session is mounted again, however equal the replica")
    func anotherConnectionsTreeIsNotAdopted() async throws {
        let shown = Entry()
        defer { close(shown.renderer) }
        try await firstConnection(shown)
        let view = try #require(shown.renderer.registry.view(for: Self.text))

        // Another saved connection, to a session of the same name and state, takes the renderer over.
        var other = Entry()
        let own = other.renderer
        defer { close(own) }
        try await firstConnection(other)
        #expect(other.applier.store == shown.applier.store)
        other.renderer = shown.renderer
        try await connected(other, resuming: Self.sessionID) { controller, server in
            try await accept(controller, on: server)
            #expect(shown.renderer.registry.view(for: Self.text) !== view)
            #expect(Self.text(in: shown.renderer) == "before")
        }
    }

    @Test("another session of the same connection is mounted again, however equal the replica")
    func anotherSessionsTreeIsNotAdopted() async throws {
        let entry = Entry()
        defer { close(entry.renderer) }
        try await firstConnection(entry, sessionID: "another session")
        let view = try #require(entry.renderer.registry.view(for: Self.text))
        try await connected(entry, resuming: Self.sessionID) { controller, server in
            try await accept(controller, on: server)
            #expect(entry.renderer.registry.view(for: Self.text) !== view)
        }
    }

    @Test("a session that resumes with another negotiation is mounted again")
    func anotherNegotiationIsMounted() async throws {
        let entry = Entry()
        defer { close(entry.renderer) }
        try await firstConnection(entry)
        let view = try #require(entry.renderer.registry.view(for: Self.text))
        try await connected(entry, resuming: Self.sessionID) { controller, server in
            try await accept(controller, on: server, profiles: [Profile.standardWidgetsV1, .richtextV1].map(\.description))
            #expect(entry.renderer.registry.view(for: Self.text) !== view)
        }
    }

    @Test("a page scrolled to while disconnected is requested by the resumed connection (§8, §22.7)")
    func aPageScrolledToWhileDisconnectedIsRequested() async throws {
        let entry = Entry()
        defer { close(entry.renderer) }
        try await firstConnection(entry)
        let adapter = try #require(entry.renderer.registry.handle(for: Self.table)?.modelAdapter as? TableCollectionAdapter)
        adapter.noteVisibleRange(start: 2000, count: 20)

        try await connected(entry, resuming: Self.sessionID) { controller, server in
            let requested = ManagedAtomic<[UInt64]>([])
            let reader = Task {
                var decoder = SRUIMessageStreamDecoder()
                for try await chunk in await server.receiveStream() {
                    for message in try decoder.appendAndExtract(incoming: chunk) {
                        guard case .clientModelRangeRequest(let request)? = message.msg else { continue }
                        requested.store(requested.load() + [request.startIndex])
                    }
                }
            }
            defer { reader.cancel() }
            try await accept(controller, on: server)
            #expect(entry.renderer.registry.handle(for: Self.table)?.modelAdapter === adapter, "the tree was kept")
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "the page is requested") {
                requested.load().contains(1920)
            }
        }
    }
}
