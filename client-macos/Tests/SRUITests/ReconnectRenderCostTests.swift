//
// ReconnectRenderCostTests.swift
// SRUITests
//
// What a same-session reconnect costs the native window, counted in renders and rebuilt views, not
// in time (§12.2, §18, §22.5; PX-073-G18): a resume keeps the tree the last connection left, and
// the replayed commits that are queued behind one another are rendered together.
//

import AppKit
import Foundation
import Protocol
import SemanticModel
import Testing
import TransportSSH

@testable import RendererAppKit
@testable import Session

@Suite("Reconnect render cost (§12.2, §18)", .timeLimit(.minutes(2)))
@MainActor
struct ReconnectRenderCostTests {
    private static let surface = NodeId(1), text = NodeId(2)

    /// Counts the lane's renders and holds it after the one that first shows `heldRevision`, so a
    /// test decides what is queued behind it.
    @MainActor
    private final class RenderLog {
        private(set) var shown: [UInt64] = []
        private var held = false
        private var released = false
        let heldRevision: UInt64
        var isHeld: Bool { held && !released }

        init(holdAt revision: UInt64) { heldRevision = revision }

        func record(_ revision: UInt64) async {
            shown.append(revision)
            guard revision == heldRevision, !held else { return }
            held = true
            while !released { try? await Task.sleep(for: .milliseconds(1)) }
        }

        func release() { released = true }
    }

    private static func message(_ base: UInt64, _ operations: [SemanticModel.Operation]) -> SRUIMessage {
        var message = SRUIMessage()
        message.transaction = Transaction(baseRevision: Revision(base), operations: operations).toWire()
        return message
    }

    private static func setText(_ base: UInt64, _ value: String) -> SRUIMessage {
        message(base, [.setProperty(id: text, property: .text, value: .string(value))])
    }

    private static func text(in renderer: AppKitRenderer, _ node: NodeId = text) -> String? {
        (renderer.registry.view(for: node) as? NSTextField)?.stringValue
    }

    /// A session at revision 1 whose connection ended, resumed by a new controller over the same
    /// replica, outbox and renderer, as a reconnect does; the resumed lane's renders are logged.
    private struct Resumed {
        let controller: SessionController
        let server: PipeTransport
        let applier: TransactionApplier
        let renderer: AppKitRenderer
        let log: RenderLog
        let viewBefore: NSView
        let windowBefore: NSWindow

        /// Sends the first message of `burst`, holds the lane after its render, and lets it go on
        /// once the rest, sent in one piece, is queued behind it.
        @MainActor
        func replay(_ burst: [SRUIMessage]) async throws {
            try await server.send(data: try SRUIFraming.encodeFramed(burst[0]))
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "the first render") { log.isHeld }
            try await server.send(data: burst.dropFirst().reduce(into: Data()) { $0 += try SRUIFraming.encodeFramed($1) })
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "the rest is queued behind it") {
                controller.queuedTransactionCountForTesting == burst.count
            }
            log.release()
            try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "the lane is empty") {
                controller.queuedTransactionCountForTesting == 0
            }
        }

        @MainActor
        func stop() async {
            await controller.stop()
            await server.close()
        }
    }

    private func resume(
        coalescing nanoseconds: UInt64? = .max,
        limits: TransactionRateLimits = .standard
    ) async throws -> Resumed {
        let applier = TransactionApplier(), outbox = EventOutbox(), renderer = AppKitRenderer()
        let sessionID = "reconnect-cost"
        let (firstClient, firstServer) = await PipeTransport.createPair()
        let first = SessionController(transport: firstClient, applier: applier, outbox: outbox, renderer: renderer)
        first.attachRenderer(renderer)
        try await first.start()
        try await firstServer.send(data: try SRUIFraming.encodeFramed(HandshakeFixtures.welcomeMessage(sessionId: sessionID)))
        try await firstServer.send(data: try SRUIFraming.encodeFramed(Self.message(0, [
            .createNode(id: Self.surface, nodeType: .surface),
            .createNode(id: Self.text, nodeType: .text, parentID: Self.surface, properties: [(.text, .string("before"))]),
        ])))
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "the first tree") {
            Self.text(in: renderer) == "before" && first.queuedTransactionCountForTesting == 0
        }
        let view = try #require(renderer.registry.view(for: Self.text))
        let window = try #require(renderer.registry.handle(for: Self.surface)?.window)
        await first.stop()
        await firstServer.close()

        let (client, server) = await PipeTransport.createPair()
        let second = SessionController(
            transport: client, applier: applier, outbox: outbox, renderer: renderer, sessionId: sessionID,
            transactionIngressGate: TransactionIngressGate(limits: limits))
        second.attachRenderer(renderer)
        second.renderCoalescingNanosecondsForTesting = nanoseconds
        let log = RenderLog(holdAt: 2)
        second.rendererDidRenderInterceptorForTesting = { [applier] in await log.record(applier.lastAppliedRevision.value) }
        try await second.start()
        var decision = SRUIServerResumeOk()
        decision.sessionID = sessionID
        var resumeOK = SRUIMessage()
        resumeOK.serverResumeOk = decision
        try await server.send(data: try SRUIFraming.encodeFramed(resumeOK))
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "the session resumed") {
            second.isEventDispatchEnabled
        }
        return Resumed(controller: second, server: server, applier: applier, renderer: renderer, log: log,
                       viewBefore: view, windowBefore: window)
    }

    @Test("a resume at the state the window shows rebuilds nothing")
    func aResumeKeepsTheMountedTree() async throws {
        let session = try await resume()
        #expect(session.renderer.registry.view(for: Self.text) === session.viewBefore)
        #expect(session.renderer.registry.handle(for: Self.surface)?.window === session.windowBefore)
        #expect(session.windowBefore.isVisible)

        // The kept tree is the new connection's: its next commit is rendered in place.
        try await session.server.send(data: try SRUIFraming.encodeFramed(Self.setText(1, "after")))
        try await AsyncTestSupport.eventually(timeout: .roundTrip, description: "a commit of the new connection") {
            Self.text(in: session.renderer) == "after"
        }
        session.log.release()
        #expect(session.renderer.registry.view(for: Self.text) === session.viewBefore)
        await session.stop()
    }

    @Test("sixty replayed commits queued together are applied one by one and rendered together")
    func aReplayIsOneRender() async throws {
        let session = try await resume()
        try await session.replay((1...60).map { Self.setText($0, "sample \($0)") })
        #expect(session.applier.lastAppliedRevision == Revision(61))
        #expect(Self.text(in: session.renderer) == "sample 60")
        // The resume itself (revision 1), the commit the lane was held at, and the other 59.
        #expect(session.log.shown == [1, 2, 61])
        await session.stop()
    }

    @Test("past the coalescing window every commit is rendered, so a busy server cannot hold the window back")
    func theCoalescingWindowBoundsTheDelay() async throws {
        let session = try await resume(coalescing: 0)
        try await session.replay((1...8).map { Self.setText($0, "sample \($0)") })
        #expect(Self.text(in: session.renderer) == "sample 8")
        // Zero delay: a commit is held for no successor.
        #expect(session.log.shown == [1, 2, 3, 4, 5, 6, 7, 8, 9])
        await session.stop()
    }

    @Test("the operations held for one render are bounded (§26)")
    func theHeldOperationsAreBounded() async throws {
        let session = try await resume()
        let large = { (base: UInt64) in
            Self.message(base, (0..<2000).map { .setProperty(id: Self.text, property: .text, value: .string("\(base).\($0)")) })
        }
        try await session.replay((1...6).map(large))
        #expect(Self.text(in: session.renderer) == "6.1999")
        // 4,000 operations wait at revision 4; the 2,000 of revision 5 would pass 4,096.
        #expect(session.log.shown == [1, 2, 5, 7])
        await session.stop()
    }

    @Test("a commit does not wait out a slow rate-limit refill for its successor (§26)")
    func aCommitIsShownBeforeALongAdmissionWait() async throws {
        // Three commits are admitted at once, then one each second.
        let limits = try #require(TransactionRateLimits(sustainedTransactionsPerSecond: 1, burstCapacity: 3))
        let session = try await resume(coalescing: 100_000_000, limits: limits)
        try await session.replay((1...6).map { Self.setText($0, "sample \($0)") })
        #expect(Self.text(in: session.renderer) == "sample 6")
        // From revision 5 on each commit is a second behind the one before, which is shown meanwhile.
        #expect(session.log.shown.suffix(3) == [5, 6, 7])
        await session.stop()
    }

    @Test("a structural commit is rendered at its own boundary, with the commits before it")
    func aStructuralCommitEndsTheRun() async throws {
        let session = try await resume()
        let added = NodeId(3)
        try await session.replay([
            Self.setText(1, "a"), Self.setText(2, "b"), Self.setText(3, "c"),
            Self.message(4, [.createNode(id: added, nodeType: .text, parentID: Self.surface, properties: [(.text, .string("new"))])]),
            Self.setText(5, "d"), Self.setText(6, "e"),
        ])
        #expect(Self.text(in: session.renderer) == "e")
        #expect(Self.text(in: session.renderer, added) == "new")
        #expect(session.renderer.registry.view(for: Self.text) === session.viewBefore)
        #expect(session.log.shown == [1, 2, 5, 7])
        await session.stop()
    }

    @Test("commits waiting for a transaction that is refused are shown")
    func commitsBeforeARefusedTransactionAreShown() async throws {
        let session = try await resume()
        try await session.replay([
            Self.setText(1, "a"), Self.setText(2, "b"), Self.setText(3, "c"),
            Self.setText(9, "a gap in the revisions"),
        ])
        #expect(session.applier.lastAppliedRevision == Revision(4))
        #expect(Self.text(in: session.renderer) == "c")
        #expect(session.controller.isDiverged)
        #expect(session.log.shown == [1, 2, 4])
        await session.stop()
    }
}
