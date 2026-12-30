//
// ProcessExplorerDeclinedProfileTests.swift
// SRUITests
//
// PX-073-G05: the shipped client's `--decline-profile io.github.aizlabs.srui.metrics/1` against the
// real srtop `--dashboard` over a real localhost SSH subsystem, through the production
// `ConnectionManager` attempt path (D1 §11.1, §15; dashboard.md §11.3). Declined, the client's
// CLIENT_HELLO and CLIENT_RESUME do not offer the profile, WELCOME's negotiation leaves it out, and
// every graph (the four cards', the process history's two, and the Disks and Network inspectors':
// PX-073-G16's window) is rendered as its Standard Widget fallback table: a native `NSTableView`,
// never a `MetricsGraphView`. Without the option the same path offers the profile and draws every
// graph natively with no fallback table mounted.
//

import AppKit
@testable import ConnectionManager
import Foundation
import Metrics
import Protocol
import RendererAppKit
import SemanticModel
@testable import Session
import Testing
import TransportSSH

extension ProcessExplorerShellTests {
    /// The dashboard's graphs (apps/srtop/src/dashboard.rs, window.rs): the cards' (CPU, Memory
    /// and swap, Disk, Network), which record from the start; the inspector's CPU and resident
    /// memory history, which record the selected process; and the Disks and Network inspectors'
    /// activity, which record the device selected in the page's table. Each one's fallback table
    /// is the next node.
    fileprivate static let declinedProfilePanelGraphIDs: [NodeId] = [160, 166, 172, 178].map { NodeId($0) }
    fileprivate static let declinedProfileHistoryGraphIDs = [NodeId(180), NodeId(329)]
    /// The Disks and Network pages: the tab page, its device table and its inspector's graph.
    fileprivate static let declinedProfileDevicePages: [(page: NodeId, table: NodeId, graph: NodeId)] = [
        (NodeId(262), NodeId(143), NodeId(295)), (NodeId(263), NodeId(148), NodeId(309)),
    ]
    fileprivate static let declinedProfileGraphIDs =
        declinedProfilePanelGraphIDs + declinedProfileHistoryGraphIDs + declinedProfileDevicePages.map(\.graph)
    /// The pages (`Tabs`) and the Processes page, which is shown first.
    fileprivate static let declinedProfilePagesID = NodeId(260)
    fileprivate static let declinedProfileProcessesPageID = NodeId(261)

    /// Shows `page` as a click on its tab does (the strip's segment selected, its action sent).
    @MainActor
    fileprivate static func declinedProfileShow(_ registry: RenderRegistry, _ page: NodeId) async throws {
        let tabs = try #require(registry.view(for: declinedProfilePagesID) as? SemanticTabsView, "the pages are native tabs")
        guard tabs.shownPageID != page else { return }
        tabs.strip.selectedSegment = try #require(tabs.tabPageIDs.firstIndex(of: page), "page #\(page.value) has a tab")
        _ = tabs.strip.sendAction(tabs.strip.action, to: tabs.strip.target)
        try await AsyncTestSupport.eventually(timeout: .seconds(10), description: "page #\(page.value) shown") {
            (registry.view(for: declinedProfilePagesID) as? SemanticTabsView)?.shownPageID == page
        }
    }

    /// The tab page a graph is on, or `nil` for a card's (the graph band is above the pages).
    fileprivate static func declinedProfilePage(of graph: NodeId) -> NodeId? {
        if declinedProfileHistoryGraphIDs.contains(graph) { return declinedProfileProcessesPageID }
        return declinedProfileDevicePages.first { $0.graph == graph }?.page
    }

    @Test(.timeLimit(.minutes(3)), arguments: [true, false])
    @MainActor
    func declinedMetricsProfileRendersEveryDashboardGraphAsItsFallbackTable(declined: Bool) async throws {
        let harness = try await Self.launch(
            // The host fixture: the only fake source that states disks and interfaces.
            arguments: ["--fake-host", "--process-history", "60", "--dashboard", "--refresh-interval-ms", "250"])
        defer { Self.shutDown(harness) }
        _ = NSApplication.shared
        let temp = try TestFixtureDirectory.make(prefix: "px073g05")
        defer { TestFixtureDirectory.release(temp) }

        // What the shipped client does with its launch arguments (RendererDemoApp/main.swift).
        let launch = ["srui-client"] + (declined ? ["--decline-profile", "io.github.aizlabs.srui.metrics/1"] : [])
        let offer = try ClientProfileOffer.fromLaunchArguments(launch)
        let expected = declined
            ? ["org.srui.standard-widgets/1", "org.srui.terminal/1"]
            : ["io.github.aizlabs.srui.metrics/1", "org.srui.standard-widgets/1", "org.srui.terminal/1"]
        let configuration = harness.configuration
        let attempts = DeclinedProfileAttempts()
        let manager = ConnectionManager(
            store: SavedConnectionStore(url: temp.appendingPathComponent("connections.json")),
            clientCapabilities: offer,
            attemptFactory: { request in
                let tap = HandshakeProfileTap(inner: SSHTransport(configuration: configuration))
                attempts.taps.append(tap)
                attempts.contexts.append(request.context)
                return ConnectionManager.makeSessionControllerAttempt(
                    request: request, transport: tap, configureController: { attempts.controllers.append($0) })
            })
        let id = try #require(manager.connect(ConnectDraft(
            label: "srtop", host: "127.0.0.1", port: String(configuration.port ?? 22), user: NSUserName())))
        var failure: (any Error)?
        do {
            let context = try #require(attempts.contexts.first)
            let registry = context.renderer.registry
            try await AsyncTestSupport.eventually(timeout: .seconds(30), description: "the dashboard's pages") {
                manager.status(for: id) == .connected && registry.view(for: Self.declinedProfilePagesID) is SemanticTabsView
            }
            // A window that holds the four cards side by side, each with its fallback table.
            let window = try #require(registry.handle(for: NodeId(1))?.window)
            window.setFrame(NSRect(x: 0, y: 0, width: 1500, height: 1100), display: true)
            // Every card samples from the start: no button expands one (PX-073-G16).
            try await Self.expectDashboard(manager, id, context, declined: declined, graphs: Self.declinedProfilePanelGraphIDs,
                                           when: "after CLIENT_HELLO")
            // Select a device on each device page natively (what a click does), so its inspector's
            // graph samples it, and a process through T35, so the history graphs sample it too.
            for page in Self.declinedProfileDevicePages {
                try await Self.declinedProfileShow(registry, page.page)
                let devices = try #require((registry.view(for: page.table) as? NSScrollView)?.documentView as? NSTableView)
                try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "#\(page.table.value) lists devices") {
                    devices.numberOfRows > 0
                }
                devices.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false)
            }
            try await Self.declinedProfileShow(registry, Self.declinedProfileProcessesPageID)
            let inspector = try #require(attempts.controllers.first).makeSemanticInspector()
            let table = try #require(inspector.findAll(role: .table, label: "Processes").first)
            let model = try #require(context.applier.currentSnapshot.store.getModelForNode(table.id))
            let items = model.items.sorted { $0.key < $1.key }.map(\.value)
            let row = try #require(items.first {
                if case .list(let cells) = $0.value, case .unsignedInt(4102)? = cells.first { return true }
                return false
            } ?? items.last, "a process row")
            _ = try await table.select(row.itemID)
            try await Self.expectDashboard(manager, id, context, declined: declined, graphs: Self.declinedProfileGraphIDs,
                                           when: "after a selection")
            let hello = try #require(attempts.taps.first?.handshakes.first)
            #expect(hello.kind == "CLIENT_HELLO" && hello.profiles == expected, "\(hello)")
            let negotiated = try #require(attempts.controllers.first?.negotiatedCapabilities)
            #expect(negotiated.contains(MetricsProfile.profileV1) == !declined, "negotiated \(negotiated.toStringArray())")

            // Drop the transport and reconnect: the same context resumes with CLIENT_RESUME.
            await attempts.taps.first?.close()
            try await AsyncTestSupport.eventually(timeout: .seconds(20), description: "the first attempt released") {
                !manager.hasActiveAttemptForTesting(id)
            }
            manager.connect(id: id)
            try await Self.expectDashboard(manager, id, context, declined: declined, graphs: Self.declinedProfileGraphIDs,
                                           when: "after CLIENT_RESUME")
            #expect(attempts.contexts.count == 2 && attempts.contexts.last === context, "the warm context resumed")
            let resume = try #require(attempts.taps.last?.handshakes.first)
            #expect(resume.kind == "CLIENT_RESUME" && resume.profiles == expected, "\(resume)")
            let renegotiated = try #require(attempts.controllers.last?.negotiatedCapabilities)
            #expect(renegotiated.contains(MetricsProfile.profileV1) == !declined, "renegotiated \(renegotiated.toStringArray())")
            print("PX-073-G05 evidence (declined=\(declined)): \(hello.kind) \(hello.profiles); \(resume.kind) "
                + "\(resume.profiles); negotiated \(negotiated.toStringArray()); "
                + Self.describeGraphs(context))
        } catch {
            failure = error
        }
        await manager.shutdown()
        for context in attempts.contexts {
            for window in context.renderer.registry.allHandles.compactMap(\.window) {
                window.orderOut(nil)
                window.close()
            }
        }
        if let failure { throw failure }
    }

    /// Connected, every graph mounted, and each one rendered as `declined` says: its fallback
    /// table, or a native graph with no fallback table. Each of `graphs` (the history's and the
    /// device inspectors' only after a selection) holds data: fallback rows, or samples.
    @MainActor
    fileprivate static func expectDashboard(
        _ manager: ConnectionManager, _ id: SavedConnection.ID, _ context: ConnectionSessionContext,
        declined: Bool, graphs: [NodeId], when: String
    ) async throws {
        let registry = context.renderer.registry
        try await AsyncTestSupport.eventually(timeout: .seconds(30), description: "the dashboard \(when)") {
            manager.status(for: id) == .connected
                && Self.declinedProfileGraphIDs.allSatisfy { registry.handle(for: $0) != nil }
        }
        if declined {
            do {
                try await AsyncTestSupport.eventually(timeout: .seconds(30), description: "fallback rows \(when)") {
                    graphs.allSatisfy { (Self.fallbackTable(registry, $0)?.numberOfRows ?? 0) > 0 }
                }
            } catch {
                Issue.record("\(error): \(Self.describeGraphs(context))")
                throw error
            }
            for graph in Self.declinedProfileGraphIDs {
                #expect(!(registry.view(for: graph) is MetricsGraphView), "#\(graph.value) is not drawn natively \(when)")
                #expect(Self.fallbackTable(registry, graph) != nil, "#\(graph.value)'s fallback table is a native table \(when)")
            }
            #expect(!registry.allHandles.contains { $0.view is MetricsGraphView }, "no native graph anywhere \(when)")
            try await expectReadableFallbacks(context, graphs: graphs, when: when)
        } else {
            do {
                try await AsyncTestSupport.eventually(timeout: .seconds(30), description: "graph samples \(when)") {
                    graphs.allSatisfy {
                        (registry.view(for: $0) as? MetricsGraphView)?.snapshot?.series.contains { !$0.samples.isEmpty } == true
                    }
                }
            } catch {
                Issue.record("\(error): \(Self.describeGraphs(context))")
                throw error
            }
            for graph in Self.declinedProfileGraphIDs {
                #expect(registry.view(for: graph) is MetricsGraphView, "#\(graph.value) is drawn natively \(when)")
                #expect(registry.handle(for: NodeId(graph.value + 1)) == nil, "#\(graph.value + 1), the fallback, is suppressed \(when)")
            }
        }
    }

    /// PX-073-G08 (PX-073-G06 checklist run 1, item 17): each fallback table of `graphs` is at
    /// least as tall as the server's `minimum_size` hint, shows the newest row of its first series
    /// (the server's `keep_visible`; the profile fixes the rows oldest first), and its
    /// accessibility label names the zone of its Time cells, UTC. The CPU and Memory cards, which
    /// record every 250 ms read, must hold eight rows and keep eight in view. A fallback on a tab
    /// page is read with that page shown, as a user reads it; Processes is shown again afterwards.
    @MainActor
    fileprivate static func expectReadableFallbacks(
        _ context: ConnectionSessionContext, graphs: [NodeId], when: String
    ) async throws {
        let registry = context.renderer.registry
        var problems: [String] = []
        func problem(_ graph: NodeId) -> String? {
            let fallback = NodeId(graph.value + 1)
            guard let table = fallbackTable(registry, graph),
                  let scroll = registry.view(for: fallback) as? NSScrollView else { return "no table" }
            scroll.window?.layoutIfNeeded()
            let store = context.applier.currentSnapshot.store
            guard let model = store.getModelForNode(fallback) else { return "no model" }
            let rows = model.items.sorted { $0.key < $1.key }.map(\.value)
            let busy = Self.declinedProfileGraphIDs.prefix(2).contains(graph)
            guard !busy || rows.count >= 8 else { return "\(rows.count) rows" }
            guard !rows.isEmpty else { return "no rows" }
            guard let hint = store.getNode(fallback)?.properties[.minimumSize]?.asSize, hint.height >= 230 else {
                return "no eight-row minimum_size hint"
            }
            guard scroll.frame.height >= CGFloat(hint.height) - 0.5 else {
                return "\(scroll.frame.height) pt tall, below the \(hint.height) pt hint"
            }
            func series(_ item: ModelItem) -> Value? {
                if case .list(let cells) = item.value { return cells.first }
                return nil
            }
            let block = rows.prefix { series($0) == series(rows[0]) }.count
            let newest = rows[block - 1].itemID
            let hinted = store.getNode(fallback)?.keepVisible
            guard hinted == newest else {
                return "keep_visible \(String(describing: hinted)) is not the first series' newest row \(newest)"
            }
            let visible = table.rows(in: scroll.contentView.documentVisibleRect)
            guard visible.length >= min(8, rows.count) else {
                return "\(visible.length) rows in view in \(scroll.frame.height) pt"
            }
            guard NSLocationInRange(block - 1, visible) else {
                return "newest row \(block - 1) of the first series is not in view \(NSStringFromRange(visible))"
            }
            let label = scroll.accessibilityLabel() ?? ""
            guard label.contains("UTC") else { return "label \"\(label)\" names no time zone" }
            return nil
        }
        var evidence: [String] = []
        // The cards' (on no page) first, then each page's, with that page shown.
        let pages: [NodeId?] = [nil, declinedProfileProcessesPageID] + declinedProfileDevicePages.map(\.page)
        for page in pages {
            let shown = graphs.filter { declinedProfilePage(of: $0) == page }
            guard !shown.isEmpty else { continue }
            if let page { try await declinedProfileShow(registry, page) }
            do {
                try await AsyncTestSupport.eventually(timeout: .seconds(30), description: "readable fallbacks \(when)") {
                    problems = shown.compactMap { graph in problem(graph).map { "#\(graph.value + 1): \($0)" } }
                    return problems.isEmpty
                }
            } catch {
                Issue.record("\(error): \(problems.joined(separator: "; "))")
                throw error
            }
            evidence += shown.map { graph -> String in
                let fallback = NodeId(graph.value + 1)
                let scroll = registry.view(for: fallback) as? NSScrollView
                let visible = fallbackTable(registry, graph).flatMap { table in
                    scroll.map { table.rows(in: $0.contentView.documentVisibleRect) }
                }
                return "#\(fallback.value) \(scroll?.frame.height ?? 0) pt, rows in view "
                    + "\(visible.map(NSStringFromRange) ?? "none"), label \"\(scroll?.accessibilityLabel() ?? "")\""
            }
        }
        try await declinedProfileShow(registry, declinedProfileProcessesPageID)
        print("PX-073-G08 evidence \(when): " + evidence.joined(separator: "; "))
    }

    @MainActor
    fileprivate static func fallbackTable(_ registry: RenderRegistry, _ graph: NodeId) -> NSTableView? {
        (registry.view(for: NodeId(graph.value + 1)) as? NSScrollView)?.documentView as? NSTableView
    }

    @MainActor
    fileprivate static func describeGraphs(_ context: ConnectionSessionContext) -> String {
        let registry = context.renderer.registry
        return declinedProfileGraphIDs.map { graph in
            let view = registry.view(for: graph).map { String(describing: type(of: $0)) } ?? "nil"
            let rows = fallbackTable(registry, graph).map { "\($0.numberOfRows) fallback rows" } ?? "no fallback table"
            let samples = (registry.view(for: graph) as? MetricsGraphView)?.snapshot.map {
                ", \($0.series.reduce(0) { $0 + $1.samples.count }) samples"
            } ?? ""
            return "#\(graph.value) \(view)\(samples), \(rows)"
        }.joined(separator: "; ")
    }
}

@MainActor
private final class DeclinedProfileAttempts {
    var taps: [HandshakeProfileTap] = []
    var contexts: [ConnectionSessionContext] = []
    var controllers: [SessionController] = []
}

/// A pass-through transport that records the `profiles` of every CLIENT_HELLO and CLIENT_RESUME
/// the client sends. It forwards every frame unchanged: the client alone decides the offer.
private final class HandshakeProfileTap: Transport, @unchecked Sendable {
    struct Handshake: Sendable, CustomStringConvertible {
        let kind: String
        let profiles: [String]
        var description: String { "\(kind) profiles=\(profiles)" }
    }

    private let inner: any Transport
    private let lock = NSLock()
    private var recorded: [Handshake] = []

    init(inner: any Transport) {
        self.inner = inner
    }

    var handshakes: [Handshake] { lock.withLock { recorded } }

    func send(data: Data, logicalClass: LogicalChannelClass) async throws {
        if let message = try? decodeFramedMessage(from: data) {
            switch message.msg {
            case .clientHello(let hello):
                lock.withLock { recorded.append(Handshake(kind: "CLIENT_HELLO", profiles: hello.profiles)) }
            case .clientResume(let resume):
                lock.withLock { recorded.append(Handshake(kind: "CLIENT_RESUME", profiles: resume.profiles)) }
            default:
                break
            }
        }
        try await inner.send(data: data, logicalClass: logicalClass)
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
