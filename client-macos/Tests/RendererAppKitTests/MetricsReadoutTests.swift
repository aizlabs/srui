//
// MetricsReadoutTests.swift
// RendererAppKitTests
//
// PX-073-G19, the owner's review (§4 inv. 3, §12.2, §22.5, §22.8; `metrics-profile.md` 5.2, 8.3):
// what a graph says under the pointer. Real graphs from the metrics profile fixtures; the pointer
// and what is over the windows are pinned, and a turn of the run loop ends where a test says so
// (`reconcile`) or does so by itself (`turn`). Nothing comes in front of anybody: the
// windows are not shown, and the one that is stands far outside every screen.
//
//  - With the pointer's first event over the graph a readout says the samples' time and each
//    series' swatch, name and value with its unit, or a gap's reason; it follows the pointer, and
//    it is there through every new sample and every frame of the axis's motion, with the crosshair
//    under the pointer. None of it is in the system tooltip.
//  - It ends at once when the pointer leaves, when the graph is collapsed or its window closes or
//    gets a sheet, and when the application is no longer the active one.
//  - It is cut by nothing, takes no click and no focus, and is no accessibility element.
//  - The arrow keys show the same readout at the sample.
//

import AppKit
@testable import Metrics
import MetricsFixtureSupport
import SemanticModel
import Testing
@testable import RendererAppKit

@Suite(.timeLimit(.minutes(5)))
@MainActor
struct MetricsReadoutTests {
    static let cpu = PlainGraphRenderingTests.cpu
    static let network = PlainGraphRenderingTests.network
    /// This test's own panel: whatever another test left standing has no part in it.
    let panel = MetricsReadoutPanel.pinned()

    func make(_ fixture: String) throws -> MetricsHarness {
        let harness = try PlainGraphRenderingTests.harness(fixture)
        try #require(harness.graph()).readoutPanel = panel
        return harness
    }

    /// One more read of fixture 01's CPU series.
    static func append(_ value: Double, at offset: UInt64) -> [StoreOperation] {
        [.modelInsert(id: ModelId(101), index: offset / 1000, items: [ModelItem(itemID: ItemId(offset), value: .float64(value))])]
    }

    static func event(_ type: NSEvent.EventType, _ graph: MetricsGraphView, _ point: NSPoint) throws -> NSEvent {
        let place = graph.convert(point, to: nil)
        let window = graph.window?.windowNumber ?? 0
        if type == .mouseEntered || type == .mouseExited {
            return try #require(NSEvent.enterExitEvent(
                with: type, location: place, modifierFlags: [], timestamp: 0, windowNumber: window,
                context: nil, eventNumber: 0, trackingNumber: 0, userData: nil
            ))
        }
        return try #require(NSEvent.mouseEvent(
            with: type, location: place, modifierFlags: [], timestamp: 0, windowNumber: window,
            context: nil, eventNumber: 0, clickCount: 0, pressure: 0
        ))
    }

    static func enter(_ graph: MetricsGraphView, _ point: NSPoint) throws {
        graph.point(at: point)
        graph.mouseEntered(with: try event(.mouseEntered, graph, point))
    }
    static func move(_ graph: MetricsGraphView, _ point: NSPoint) throws {
        graph.point(at: point)
        graph.mouseMoved(with: try event(.mouseMoved, graph, point))
    }
    static func exit(_ graph: MetricsGraphView) throws {
        let point = NSPoint(x: graph.bounds.midX, y: graph.bounds.maxY + 5)
        graph.point(at: point)
        graph.mouseExited(with: try event(.mouseExited, graph, point))
    }

    static func middle(_ graph: MetricsGraphView) -> NSPoint { NSPoint(x: graph.plotRect.midX, y: graph.plotRect.midY) }

    /// A plain graph of `harness`'s samples at `frame` of `parent`.
    func place(_ harness: MetricsHarness, in parent: NSView, _ frame: NSRect) throws -> MetricsGraphView {
        let graph = MetricsGraphView(frame: frame)
        graph.readoutPanel = panel
        graph.utcOffsetSeconds = 0
        graph.presentation = .plain
        parent.addSubview(graph)
        graph.update(snapshot: try #require(harness.graph()?.snapshot))
        return graph
    }

    /// Lets the run loop take turns of its own.
    static func turn() async throws { try await Task.sleep(for: .milliseconds(30)) }

    /// The pointer's last place in a graph, which reads the plot's right end: that end itself is
    /// what is beside the graph.
    static func rightEnd(_ graph: MetricsGraphView) -> NSPoint { NSPoint(x: graph.plotRect.maxX - 0.5, y: graph.plotRect.midY) }

    // MARK: - While the pointer is there

    @Test
    func theFirstPointerEventShowsTheTimeAndEverySeriesAndTheReadoutFollowsThePointer() throws {
        let harness = try make(Self.network)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        try Self.enter(graph, Self.rightEnd(graph))
        #expect(panel.graph === graph, "with the first event, no rest and no delay")
        let first = try #require(panel.readout)
        #expect(first == graph.readout)
        #expect(first.rows.map(\.name) == ["Receive", "br-4f1c2d3e5a6b rx"], "the names of the graph's own key")
        #expect(first.rows.map(\.style) == [.forSeries(at: 0), .forSeries(at: 1)])
        #expect(first.rows.map(\.value) == ["1.2 MiB/s", "512 B/s"], "each value with its unit")
        #expect(graph.toolTip == nil, "no reading is in the system tooltip")

        var places: [CGFloat] = []
        for x in stride(from: graph.plotRect.minX, to: graph.plotRect.maxX, by: graph.plotRect.width / 20) {
            let point = NSPoint(x: x, y: graph.plotRect.midY)
            try Self.move(graph, point)
            #expect(panel.graph === graph && panel.readout == graph.readout, "at \(x)")
            let screen = harness.window.convertPoint(toScreen: graph.convert(point, to: nil))
            #expect(!panel.frame.contains(screen), "beside the pointer, not under it: \(panel.frame), \(screen)")
            #expect(harness.window.frame.insetBy(dx: -1, dy: -1).contains(panel.frame), "inside the window where it has room")
            places.append(panel.frame.minX)
        }
        #expect(Set(places).count > 10, "it follows: \(places)")
        #expect(harness.sent == 0)
    }

    /// The defect: the time was in the system tooltip, which every new sample took away again.
    @Test
    func theReadoutStaysThroughNewSamplesWithTheLineUnderAPointerThatRests() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        let x = graph.plotRect.maxX
        try Self.enter(graph, Self.rightEnd(graph))
        let (place, offset) = (panel.frame.origin, try #require(graph.crosshairOffset))
        var titles: Set<String> = []
        for read in 5...12 {
            now += 1
            _ = try harness.commit(Self.append(Double(read), at: UInt64(read) * 1000))
            panel.reconcile()
            #expect(panel.graph === graph, "read \(read): shown as the sample arrives")
            while graph.isAnimating {
                now += 0.05
                graph.animationTick()
                panel.reconcile()
                #expect(panel.graph === graph && panel.readout == graph.readout, "read \(read): and while the axis moves")
            }
            let readout = try #require(panel.readout)
            #expect(readout.rows.map(\.value) == ["\(MetricsFormat.value(Double(read), unit: .percent)) of 8 logical CPUs"], "what has come under the pointer")
            titles.insert(readout.title)
            graph.display()
            #expect(abs(try #require(graph.lastCrosshairX) - x) < 0.001, "the line is under the pointer")
            #expect(graph.toolTip == nil)
        }
        #expect(titles.count == 8, "the time read moves on with the axis: \(titles)")
        #expect(try #require(graph.crosshairOffset) == offset + 8000, "the pointer's place, not a sample's")
        #expect(abs(panel.frame.minY - place.y) < 1, "the readout stays beside the pointer")
    }

    /// Every height down to the least one a plain graph has, with more rows than it could hold.
    @Test(arguments: [CGFloat(24), 32, 48, 64, 110])
    func aLowGraphCutsNoRowOfItsReadout(height: CGFloat) throws {
        let harness = try make(Self.network)
        defer { harness.window.close() }
        let content = try #require(harness.window.contentView)
        let graph = try place(harness, in: content, NSRect(x: 20, y: 20, width: 236, height: height))
        defer { graph.removeFromSuperview() }
        try Self.enter(graph, Self.middle(graph))
        #expect(panel.graph === graph && panel.readout?.rows.count == 2)
        #expect(panel.frame.height >= 3 * MetricsReadoutView.rowHeight + 2 * MetricsReadoutView.padding - 2, "a title and two rows: \(panel.frame)")
        #expect(panel.contentView?.frame.size == panel.frame.size)
    }

    // MARK: - When it ends

    @Test
    func theReadoutEndsAtOnceWithThePointerTheGraphTheWindowAndTheActiveApplication() throws {
        typealias End = (name: String, body: (MetricsHarness, MetricsGraphView) throws -> Void)
        let ends: [End] = [
            ("the pointer leaves", { _, graph in try Self.exit(graph) }),
            ("the group is collapsed", { harness, _ in
                _ = try harness.commit([.setProperty(id: PlainGraphRenderingTests.group, property: .visibility, value: .enumToken(.visibilityCollapsed))])
            }),
            // `hidden` keeps the group's place (§7.4): its graph is where it was, and not seen.
            ("the group is hidden", { harness, _ in
                _ = try harness.commit([.setProperty(id: PlainGraphRenderingTests.group, property: .visibility, value: .enumToken(.visibilityHidden))])
            }),
            ("the graph is hidden", { harness, _ in
                _ = try harness.commit([.setProperty(id: PlainGraphRenderingTests.graphID, property: .visibility, value: .enumToken(.visibilityHidden))])
            }),
            ("the graph is deleted", { harness, _ in _ = try harness.commit([.deleteNode(id: PlainGraphRenderingTests.graphID)]) }),
            ("the window closes", { harness, _ in harness.window.close() }),
            ("a sheet comes up", { harness, _ in
                let sheet = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 50, height: 50), styleMask: .titled, backing: .buffered, defer: true)
                sheet.isReleasedWhenClosed = false
                sheet.alphaValue = 0
                harness.window.beginSheet(sheet)
            }),
            ("another window comes over it", { [panel] _, _ in panel.surroundings.windowIsUnderPointer = { _, _ in false } }),
            ("another application is the active one", { [panel] _, _ in panel.surroundings.applicationIsActive = { false } }),
            // The place right beside the graph is not the graph's, whatever event says so.
            ("the pointer is at the graph's very end", { _, graph in try Self.move(graph, NSPoint(x: graph.bounds.maxX, y: graph.bounds.midY)) }),
            ("the pointer is just below it", { _, graph in try Self.move(graph, NSPoint(x: graph.bounds.midX, y: -0.25)) }),
        ]
        panel.surroundings.windowIsSeen = { $0.isVisible }
        for end in ends {
            let harness = try make(Self.cpu)
            let window = harness.window
            window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
            window.alphaValue = 0
            window.orderBack(nil)
            defer {
                window.attachedSheet.map { window.endSheet($0) }
                window.close()
            }
            panel.surroundings.applicationIsActive = { true }
            let graph = try #require(harness.graph())
            try Self.enter(graph, Self.middle(graph))
            try #require(panel.graph === graph && graph.crosshairOffset != nil)
            try #require(panel.parent === window && panel.isVisible)
            try end.body(harness, graph)
            panel.reconcile()
            #expect(panel.graph == nil && panel.readout == nil && !panel.isVisible && panel.parent == nil, "\(end.name)")
            #expect(graph.crosshairOffset == nil && graph.readout == nil && graph.crosshairDescription == nil, "\(end.name): the line goes too")
        }
    }

    /// Another window's end is not this graph's.
    @Test
    func anotherWindowsEndLeavesTheReadout() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let other = try make(Self.cpu)
        let graph = try #require(harness.graph())
        try Self.enter(graph, Self.middle(graph))
        other.window.close()
        panel.reconcile()
        #expect(panel.graph === graph)
        try Self.exit(graph)
    }

    /// A graph scrolled away from under a pointer that rests shows nothing; back under it, it does.
    @Test
    func aGraphScrolledAwayUnderThePointerHasNoReadoutUntilItIsBack() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let content = try #require(harness.window.contentView)
        let scroll = NSScrollView(frame: NSRect(x: 10, y: 10, width: 300, height: 120))
        let document = NSView(frame: NSRect(x: 0, y: 0, width: 300, height: 900))
        scroll.documentView = document
        content.addSubview(scroll)
        defer { scroll.removeFromSuperview() }
        let graph = try place(harness, in: document, NSRect(x: 0, y: 0, width: 300, height: 100))
        scroll.contentView.scroll(to: .zero)
        try Self.enter(graph, Self.middle(graph))
        #expect(panel.graph === graph)
        let offset = graph.crosshairOffset
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 500))
        panel.reconcile()
        #expect(panel.graph == nil && graph.crosshairOffset == nil, "scrolled out of sight")
        scroll.contentView.scroll(to: .zero)
        panel.reconcile()
        #expect(panel.graph === graph && graph.crosshairOffset == offset, "under the pointer again, with no new sample and no event")
        // The arrow keys' reading is not left behind over what is there instead, and is back with
        // the graph.
        try Self.exit(graph)
        graph.moveCrosshair(by: -1)
        graph.moveCrosshair(by: -1)
        #expect(panel.graph === graph && graph.crosshairOffset == 3000)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 500))
        panel.reconcile()
        #expect(panel.graph == nil && graph.readout == nil)
        graph.update(snapshot: graph.snapshot)
        panel.reconcile()
        #expect(panel.graph == nil, "nor does a sample bring it over other content")
        scroll.contentView.scroll(to: .zero)
        panel.reconcile()
        #expect(panel.graph === graph && graph.crosshairOffset == 3000)
        panel.leaveSample(of: graph)
    }

    /// The pointer rests; what is under it changes: the graph's card moves, its window moves, a
    /// group is hidden and shown, another window is over it. The reading is that of the place the
    /// pointer is at now. Nobody tells the panel: the run loop's own turns are enough.
    @Test
    func theReadingFollowsWhatComesUnderAPointerThatRests() async throws {
        let harness = try PlainGraphRenderingTests.harness(Self.cpu)
        defer { harness.window.close() }
        let window = harness.window
        let content = try #require(window.contentView)
        let card = NSView(frame: NSRect(x: 10, y: 10, width: 300, height: 100))
        content.addSubview(card)
        defer { card.removeFromSuperview() }
        let graph = try place(harness, in: card, card.bounds)
        try await Self.turn()
        #expect(panel.graph == nil)
        graph.point(at: Self.middle(graph))
        try await Self.turn()
        #expect(panel.graph === graph, "a graph that is under the pointer reads, though it had no event")
        let offset = try #require(graph.crosshairOffset)
        for (x, what) in [(CGFloat(71), "another place of it"), (400, "none"), (10, "the first place again")] {
            card.setFrameOrigin(NSPoint(x: x, y: 10))
            try await Self.turn()
            switch x {
            case 71: #expect(try #require(graph.crosshairOffset) < offset, "\(what)")
            case 400: #expect(panel.graph == nil && graph.crosshairOffset == nil, "\(what)")
            default: #expect(panel.graph === graph && graph.crosshairOffset == offset, "\(what)")
            }
            #expect(panel.readout == graph.readout)
        }
        let origin = window.frame.origin
        window.setFrameOrigin(NSPoint(x: origin.x + 60, y: origin.y))
        try await Self.turn()
        #expect(try #require(graph.crosshairOffset) < offset, "the window moved under the pointer")
        window.setFrameOrigin(origin)
        card.isHidden = true
        try await Self.turn()
        #expect(panel.graph == nil)
        card.isHidden = false
        try await Self.turn()
        #expect(panel.graph === graph && graph.crosshairOffset == offset, "shown again under the pointer")
        // The window of another session, with no graph in it, moves over the pointer and away.
        panel.surroundings.windowIsUnderPointer = { _, _ in false }
        try await Self.turn()
        #expect(panel.graph == nil, "another window is over the graph")
        panel.surroundings.windowIsUnderPointer = { _, _ in true }
        try await Self.turn()
        #expect(panel.graph === graph, "and is not any more")
        // A turn in which nothing changed does nothing.
        let draws = graph.drawCount
        #expect(!panel.reconcile())
        window.displayIfNeeded()
        #expect(graph.drawCount <= draws + 1)
    }

    /// What a commit adds above the graph moves it, and its Scroll puts it back in the same layout:
    /// halfway through, the pointer is over something else, and nobody is to see that.
    @Test
    func aRelayoutThatKeepsTheGraphInPlaceNeverTakesTheReadoutAway() async throws {
        var store = try MetricsFixtures.capableSetupState(Self.cpu).0
        let (scroll, column, above, between, below) = (NodeId(900), NodeId(901), NodeId(902), NodeId(903), NodeId(904))
        func lines(_ count: Int) -> Value { .string(Array(repeating: "a line", count: count).joined(separator: "\n")) }
        try store.apply([
            .createNode(id: scroll, nodeType: .scroll, parentID: NodeId(1), properties: [(.grow, .float64(1))]),
            .createNode(id: column, nodeType: .column, parentID: scroll, properties: [
                (.role, .enumToken(.importanceEmphasized)), (.horizontalAlignment, .enumToken(.horizontalAlignmentFill)),
            ]),
            .createNode(id: above, nodeType: .text, parentID: column, properties: [(.text, lines(30))]),
            .createNode(id: between, nodeType: .text, parentID: column, properties: [(.text, lines(10))]),
            .moveNode(id: PlainGraphRenderingTests.graphID, newParentID: column, newChildIndex: nil),
            .createNode(id: below, nodeType: .text, parentID: column, properties: [(.text, lines(60))]),
        ])
        let harness = try MetricsHarness(store: store, capable: true)
        let window = harness.window
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        window.alphaValue = 0
        window.orderBack(nil)
        defer { window.close() }
        let graph = try #require(harness.graph())
        graph.readoutPanel = panel
        let view = try #require(graph.enclosingScrollView)
        window.contentView?.layoutSubtreeIfNeeded()
        // The text between the one that changes and the graph is the first in view: the anchor.
        view.contentView.scroll(to: NSPoint(x: 0, y: graph.convert(graph.bounds, to: view.contentView).minY - 40))
        try await Self.turn()
        try #require(graph.visibleRect.contains(graph.bounds), "\(graph.visibleRect)")
        try Self.enter(graph, Self.middle(graph))
        let (attached, offset, place) = (panel.attachCount, graph.crosshairOffset, graph.convert(graph.bounds, to: nil))
        try #require(panel.parent === window)
        let scrolled = view.contentView.bounds.minY
        for count in [55, 31, 90] {
            _ = try harness.commit([.setProperty(id: above, property: .text, value: lines(count))])
            window.contentView?.layoutSubtreeIfNeeded()
            try await Self.turn()
            #expect(view.contentView.bounds.minY != scrolled, "the Scroll followed: \(count) lines")
            #expect(abs(graph.convert(graph.bounds, to: nil).minY - place.minY) < 1, "and the graph stayed")
            #expect(panel.graph === graph && panel.parent === window && graph.crosshairOffset == offset)
        }
        #expect(panel.attachCount == attached, "the readout was never taken off the window")
    }

    /// Both kinds of reading end when the application is no longer the active one, no sample that
    /// arrives meanwhile brings one back, and both are there again with the application.
    @Test(arguments: [true, false])
    func noReadingIsShownWhileAnotherApplicationIsActive(keyboard: Bool) throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        if keyboard { graph.moveCrosshair(by: -1) } else { try Self.enter(graph, Self.middle(graph)) }
        try #require(panel.graph === graph)
        panel.surroundings.applicationIsActive = { false }
        panel.reconcile()
        #expect(panel.graph == nil && graph.readout == nil)
        _ = try harness.commit(Self.append(7, at: 5000))
        panel.reconcile()
        #expect(panel.graph == nil && graph.readout == nil, "nor with a sample")
        panel.surroundings.applicationIsActive = { true }
        panel.reconcile()
        #expect(panel.graph === graph)
        if keyboard { #expect(graph.crosshairOffset == 4000) }
    }

    /// A sample the arrow keys stand at leaves the history: so does its reading.
    @Test
    func aSampleThatIsEvictedIsReadNoMore() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        for _ in 0..<5 { graph.moveCrosshair(by: -1) }
        #expect(graph.crosshairOffset == 0 && panel.graph === graph, "the oldest sample")
        _ = try harness.commit([
            .modelDelete(id: ModelId(101), index: 0, count: 1, itemIds: []),
            .modelInsert(id: ModelId(101), index: 4, items: [ModelItem(itemID: ItemId(5000), value: .float64(7))]),
        ])
        panel.reconcile()
        #expect(panel.graph == nil && graph.crosshairOffset == nil && graph.crosshairDescription == nil)
        graph.moveCrosshair(by: -1)
        #expect(graph.crosshairOffset == 5000, "the keys start from the newest again")
        panel.leaveSample(of: graph)
    }

    /// The sample itself is what the arrow keys stand at: not its time, which another process's
    /// series, or another series of the graph, may span.
    @Test
    func aStopIsASampleOfItsSeriesNotATimeThatIsCovered() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        let snapshot = try #require(graph.snapshot)
        for _ in 0..<2 { graph.moveCrosshair(by: -1) }
        #expect(graph.crosshairOffset == 3000)
        let id = snapshot.series[0].seriesID
        #expect(graph.holds(3000, of: [id]) && !graph.holds(3000, of: [ItemId(77)]), "another series' sample is another sample")
        #expect(!graph.holds(2500, of: [id]), "a time between two samples is none")
        // The sample goes; those before and after it stay, and cover its time.
        _ = try harness.commit([.modelDelete(id: ModelId(101), index: 3, count: 1, itemIds: [])])
        #expect(graph.snapshot?.series[0].sampleIndex(covering: 3000) != nil)
        panel.reconcile()
        #expect(panel.graph == nil && graph.crosshairOffset == nil)
    }

    /// The line at the sample is what has to be seen: not its graph's headline row, and not its
    /// window's part on no screen.
    @Test
    func aSampleWhoseLineCannotBeSeenIsNotShown() throws {
        let harness = try make(Self.network)
        defer { harness.window.close() }
        let content = try #require(harness.window.contentView)
        let scroll = NSScrollView(frame: NSRect(x: 10, y: 10, width: 300, height: 120))
        let document = NSView(frame: NSRect(x: 0, y: 0, width: 300, height: 900))
        scroll.documentView = document
        content.addSubview(scroll)
        defer { scroll.removeFromSuperview() }
        let graph = try place(harness, in: document, NSRect(x: 0, y: 200, width: 300, height: 110))
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 195))
        graph.moveCrosshair(by: -1)
        try #require(panel.graph === graph && graph.plainLegendLayout().height > 20)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 200 + graph.plotRect.maxY + 2))
        panel.reconcile()
        #expect(!graph.visibleRect.isEmpty && panel.graph == nil, "only the headline row is in view")
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 200 + graph.plotRect.maxY - 10))
        panel.reconcile()
        #expect(panel.graph === graph, "some of the line is in view")

        let (line, whole) = (try #require(graph.crosshairOffset), NSRect(x: -100_000, y: -100_000, width: 200_000, height: 200_000))
        let window = harness.window.frame
        let left = NSRect(x: whole.minX, y: whole.minY, width: window.minX + 30 - whole.minX, height: whole.height)
        panel.surroundings.screens = { [(left, left)] }
        panel.reconcile()
        #expect(panel.graph == nil, "the sample's part of the window is on no screen")
        panel.surroundings.screens = { [(left, left), (whole, whole)] }
        panel.reconcile()
        #expect(panel.graph === graph && graph.crosshairOffset == line, "and the keys stand where they stood")
    }

    /// A reading needs the ends of the time axis, not the plot: no move of the pointer, no frame of
    /// motion and no commit lays the samples out for it.
    @Test
    func aReadingLaysOutNoPlot() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        let layout = try #require(graph.currentLayout())
        graph.display()
        let (count, draws) = (graph.plotLayoutCount, graph.drawCount)
        for x in stride(from: graph.plotRect.minX, to: graph.plotRect.maxX, by: 7) {
            try Self.move(graph, NSPoint(x: x, y: graph.plotRect.midY))
            #expect(graph.crosshairOffset == layout.offset(atX: Double((x >= graph.plotRect.maxX - 1 ? graph.plotRect.maxX : x) - graph.plotRect.minX)), "the place the plot draws there")
            #expect(!graph.needsDisplay, "only the line moves")
            harness.window.displayIfNeeded()
            graph.displayIfNeeded()
        }
        #expect(graph.plotLayoutCount == count && graph.drawCount == draws, "nor does displaying it, pointer move by pointer move")
        for read in 5...9 {
            now += 1
            _ = try harness.commit(Self.append(Double(read), at: UInt64(read) * 1000))
            try #require(graph.isAnimating)
            var offsets: Set<Int64> = []
            while graph.isAnimating {
                now += 0.05
                graph.animationTick()
                panel.reconcile()
                offsets.insert(try #require(graph.crosshairOffset))
            }
            #expect(offsets.count > 3, "read in motion: \(offsets)")
        }
        graph.moveCrosshair(by: -1)
        #expect(graph.plotLayoutCount == count)
    }

    /// A pointer that rests on a graph in motion is read again with each frame of the motion, by the
    /// run loop's own turn, and with nothing between two frames however long that is: no reading
    /// asks for the next one.
    @Test
    func aGraphInMotionIsReadOnceAFrame() async throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        // Time goes on with every look at the clock, and there is far to go: a place read from the
        // clock would be another one in every turn. The graph's own timer fires once a second.
        var now: TimeInterval = 100
        graph.clock = { now += 0.01; return now }
        graph.displayCadenceHz = 1
        graph.scrollAnimationDuration = 1_000
        try Self.enter(graph, Self.middle(graph))
        try await Self.turn()
        /// Waits for `done`, however long a loaded machine takes to come to it.
        func until(_ done: () -> Bool) async throws {
            let deadline = ContinuousClock.now + .seconds(30)
            while !done(), ContinuousClock.now < deadline { try await Self.turn() }
        }
        let before = panel.showCount
        _ = try harness.commit([.modelInsert(id: ModelId(101), index: 5, items: [ModelItem(itemID: ItemId(500_000), value: .float64(5))])])
        try #require(graph.isAnimating)
        try await until { panel.showCount > before }
        for _ in 0..<3 {
            var (shows, turns, frames) = (panel.showCount, panel.turnsAsked, graph.animationFrameCount)
            for _ in 0..<10 { try await Self.turn() }
            let drawn = graph.animationFrameCount - frames
            // (One more: a frame just before these turns, read in the first of them.)
            #expect(panel.graph === graph && panel.showCount - shows <= drawn + 1 && panel.turnsAsked - turns <= drawn + 1,
                    "\(panel.showCount - shows) readings and \(panel.turnsAsked - turns) turns in \(drawn) frames")
            // One frame, a good part of the way on. Nothing here asks for a reading.
            let read = try #require(graph.crosshairOffset)
            now += 200
            (shows, turns, frames) = (panel.showCount, panel.turnsAsked, graph.animationFrameCount)
            graph.animationTick()
            try await until { graph.crosshairOffset != read && panel.turnsAsked > turns }
            #expect(try #require(graph.crosshairOffset) > read, "the frame was read")
            #expect(panel.showCount > shows && panel.turnsAsked > turns && graph.animationFrameCount > frames)
        }
    }

    /// A graph is taken off its window and put back, as a container does that is laid out anew,
    /// during its last motion: it stands at its newest sample, and so does the reading.
    @Test
    func aMotionIsOverWhereTheGraphLeavesItsWindow() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        try Self.enter(graph, Self.rightEnd(graph))
        _ = try harness.commit(Self.append(5, at: 5000))
        now += 0.1
        graph.animationTick()
        panel.reconcile()
        try #require(graph.isAnimating)
        #expect(try #require(graph.crosshairOffset) < 5000)
        let container = try #require(graph.superview), frame = graph.frame
        graph.removeFromSuperview()
        #expect(graph.timer == nil)
        container.addSubview(graph)
        graph.frame = frame
        #expect(!graph.isAnimating && graph.displayedRightOffset == 5000)
        panel.reconcile()
        #expect(panel.graph === graph && graph.crosshairOffset == 5000)
        graph.display()
        #expect(graph.lastLayout?.rightOffset == 5000)
    }

    /// Commits without a newer sample, faster than the frames, neither begin a motion again nor
    /// keep its timer from firing.
    @Test
    func aCommitWithoutANewerSampleLeavesTheMotionAlone() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        _ = try harness.commit(Self.append(5, at: 5000))
        let timer = try #require(graph.timer)
        for step in 1...20 {
            now += 0.01
            _ = try harness.commit([.setProperty(id: NodeId(10), property: .valueDescription, value: .string("CPU busy, \(step)"))])
            #expect(graph.timer === timer, "the same timer, whose first frame is still to come")
        }
        graph.animationTick()
        // 200 of 250 ms, 4000 to 5000.
        #expect((4750...4850).contains(try #require(graph.displayedRightOffset)))
        now += 0.06
        graph.animationTick()
        #expect(!graph.isAnimating && graph.displayedRightOffset == 5000)
    }

    /// A sample that moves the plot by less than can be seen is drawn where it belongs at once, and
    /// a pointer that rests at the right end reads it.
    @Test
    func aSampleThatJumpsToItsPlaceIsDrawnAndRead() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        graph.reduceMotionProvider = { false }
        // A second of a quarter of an hour is less than half a point here.
        try #require(graph.leastScrollDistance == 2 && graph.plotRect.width * 1000 / CGFloat(try #require(graph.snapshot).windowMs) < 1)
        try Self.enter(graph, Self.rightEnd(graph))
        graph.display()
        #expect(graph.lastLayout?.rightOffset == 4000 && graph.crosshairOffset == 4000)
        _ = try harness.commit(Self.append(37.5, at: 5000))
        #expect(!graph.isAnimating)
        harness.window.displayIfNeeded()
        graph.displayIfNeeded()
        #expect(graph.lastLayout?.rightOffset == 5000, "drawn because of the commit alone")
        let newest = try #require(graph.lastLayout?.series.first?.segments.last?.last)
        #expect(newest.x == graph.lastLayout?.width, "the newest sample is at the right end: \(newest)")
        panel.reconcile()
        #expect(panel.graph === graph && graph.crosshairOffset == 5000)
        #expect(panel.readout?.rows.first?.value.hasPrefix("37.5%") == true, "\(panel.readout?.rows ?? [])")
    }

    /// A graph that became too small for its plot states its newest values, and the arrow keys'
    /// reading has no place on it until the plot is back.
    @Test
    func aKeyboardReadingIsNotShownOverACompactGraph() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        graph.presentation = .full
        harness.place(NSSize(width: 400, height: 300))
        graph.moveCrosshair(by: -1)
        let offset = try #require(graph.crosshairOffset)
        #expect(panel.graph === graph && graph.lastCrosshairX != nil)
        harness.place(NSSize(width: 150, height: 300))
        try #require(graph.isCompact && !graph.plotRect.isEmpty)
        panel.reconcile()
        #expect(panel.graph == nil && graph.lastCrosshairX == nil)
        harness.place(NSSize(width: 400, height: 300))
        panel.reconcile()
        #expect(panel.graph === graph && graph.crosshairOffset == offset, "at the same sample again")
    }

    /// The Dock moves, or a display is changed, while nothing else does: the readout stays whole.
    @Test
    func theReadoutFollowsAChangeOfTheScreenAlone() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        let whole = harness.window.frame.insetBy(dx: -300, dy: -300)
        panel.surroundings.screens = { [(whole, whole)] }
        try Self.enter(graph, Self.middle(graph))
        let before = panel.frame
        #expect(!panel.reconcile())
        // What the readout covers is not usable any more.
        let left = NSRect(x: whole.minX, y: whole.minY, width: before.maxX - 20 - whole.minX, height: whole.height)
        panel.surroundings.screens = { [(whole, left)] }
        #expect(panel.reconcile())
        #expect(left.contains(panel.frame) && panel.frame != before, "\(panel.frame) in \(left)")
        #expect(!panel.reconcile())
    }

    /// The axis moved on since the reading, and the line is where the plot drawn has the sample.
    @Test
    func aSamplesLineIsDrawnWhereThePlotHasTheSample() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        graph.moveCrosshair(by: -1)
        graph.display()
        #expect(graph.lastCrosshairX == graph.plotRect.maxX, "the newest sample, at the right end")
        now += 1
        _ = try harness.commit(Self.append(7, at: 400_000).map { _ in
            .modelInsert(id: ModelId(101), index: 5, items: [ModelItem(itemID: ItemId(400_000), value: .float64(7))])
        })
        try #require(graph.isAnimating)
        now += 0.125
        graph.animationTick()
        now += 0.05
        graph.display()
        let layout = try #require(graph.lastLayout)
        let expected = Double(graph.plotRect.minX) + Double(4000 - layout.leftOffset) / Double(layout.rightOffset - layout.leftOffset) * layout.width
        #expect(expected < Double(graph.plotRect.maxX) - 20, "the axis is on its way")
        #expect(abs(Double(try #require(graph.lastCrosshairX)) - expected) < 0.01)
    }

    // MARK: - What it never does

    @Test
    func theReadoutTakesNoClickNoFocusAndIsNoAccessibilityElement() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        let focused = harness.window.firstResponder
        try Self.enter(graph, Self.middle(graph))
        #expect(panel.ignoresMouseEvents && !panel.canBecomeKey && !panel.canBecomeMain)
        #expect(panel.styleMask.contains(.nonactivatingPanel))
        #expect(panel.contentView?.hitTest(NSPoint(x: 5, y: 5)) == nil)
        #expect(!panel.isAccessibilityElement() && panel.isAccessibilityHidden())
        #expect(harness.window.firstResponder === focused, "the focus stays where it was")
        #expect(panel.isExcludedFromWindowsMenu)
        try Self.exit(graph)
    }

    /// The graph's own tracking area serves every window of the active application, and the graph
    /// leaves the areas AppKit put there alone.
    @Test
    func theGraphTracksThePointerInTheActiveApplicationAndRemovesNoOtherArea() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        let own = try #require(graph.trackingAreas.first { ($0.owner as? NSView) === graph })
        #expect(own.options.isSuperset(of: [.mouseMoved, .mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect]))
        let other = NSTrackingArea(rect: NSRect(x: 0, y: 0, width: 5, height: 5), options: [.mouseEnteredAndExited, .activeAlways], owner: NSObject())
        graph.addTrackingArea(other)
        for _ in 0..<3 { graph.updateTrackingAreas() }
        #expect(graph.trackingAreas.contains(other))
        #expect(graph.trackingAreas.filter { ($0.owner as? NSView) === graph }.count == 1)
    }

    /// On a window that is on screen the readout is its child, and it goes off screen with the
    /// reading. The window stands outside every screen and behind every other window.
    @Test
    func theReadoutIsAChildOfAWindowThatIsOnScreen() throws {
        let harness = try make(Self.cpu)
        let window = harness.window
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        window.alphaValue = 0
        window.orderBack(nil)
        defer { window.close() }
        try #require(window.isVisible)
        let graph = try #require(harness.graph())
        let key = NSApplication.shared.keyWindow
        try Self.enter(graph, Self.middle(graph))
        #expect(panel.parent === window && panel.isVisible)
        #expect(panel.alphaValue == 0, "over a concealed window it is concealed too")
        #expect(NSApplication.shared.keyWindow === key)
        try Self.exit(graph)
        #expect(panel.parent == nil && !panel.isVisible)
        try Self.move(graph, Self.middle(graph))
        #expect(panel.parent === window && panel.isVisible, "and comes back")
        // It stays where it is put: no sample and no frame of motion takes it off the window.
        var now: TimeInterval = 100
        graph.clock = { now }
        graph.reduceMotionProvider = { false }
        graph.leastScrollDistance = 0
        let attached = panel.attachCount
        for read in 5...9 {
            now += 1
            _ = try harness.commit(Self.append(Double(read), at: UInt64(read) * 1000))
            panel.reconcile()
            #expect(panel.parent === window && panel.isVisible && panel.graph === graph, "read \(read)")
            while graph.isAnimating {
                now += 0.05
                graph.animationTick()
                panel.reconcile()
                #expect(panel.parent === window && panel.isVisible && panel.graph === graph, "read \(read), in motion")
            }
        }
        #expect(panel.attachCount == attached, "it was never taken off and put back")
        panel.surroundings.windowIsSeen = { $0.isVisible }
        window.close()
        panel.reconcile()
        #expect(panel.parent == nil && !panel.isVisible && panel.graph == nil)
    }

    // MARK: - The arrow keys

    @Test
    func theArrowKeysShowTheSameReadoutAtTheSampleUntilEscapeOrTheFocusGoes() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        #expect(harness.window.makeFirstResponder(graph))
        graph.moveCrosshair(by: -1)
        graph.moveCrosshair(by: -1)
        #expect(panel.graph === graph && graph.crosshairOffset == 3000)
        #expect(panel.readout == MetricsReadout(
            title: "08:00:03 UTC", rows: [.init(style: .forSeries(at: 0), name: "CPU busy", value: "100.0% of 8 logical CPUs")]
        ))
        // A sample's crosshair stays at the sample, whatever arrives.
        _ = try harness.commit(Self.append(7, at: 5000))
        panel.reconcile()
        #expect(graph.crosshairOffset == 3000 && panel.readout?.rows.map(\.value) == ["100.0% of 8 logical CPUs"])
        // A pointer that passes over and leaves takes its own reading with it, not this one.
        try Self.exit(graph)
        #expect(graph.crosshairOffset == 3000 && panel.graph === graph)
        panel.leaveSample(of: graph)
        #expect(panel.graph == nil)
        graph.moveCrosshair(by: 1)
        #expect(panel.graph === graph)
        // Escape over a graph that the pointer rests on: that is read again, at once.
        graph.point(at: Self.middle(graph))
        panel.leaveSample(of: graph)
        #expect(panel.graph === graph && graph.crosshairOffset != nil)
        graph.point(at: nil)
        graph.moveCrosshair(by: 1)
        #expect(harness.window.makeFirstResponder(nil))
        #expect(panel.graph == nil && graph.crosshairOffset == nil, "the focus went")
    }

    /// One readout: the pointer's graph has it, and a keyboard reading elsewhere has it back.
    @Test
    func thePointerTakesTheReadoutFromAKeyboardReadingAndLeavesItBack() throws {
        let (keyboard, pointer) = (try make(Self.cpu), try make(Self.network))
        defer { keyboard.window.close(); pointer.window.close() }
        let (read, hovered) = (try #require(keyboard.graph()), try #require(pointer.graph()))
        read.moveCrosshair(by: -1)
        #expect(panel.graph === read)
        try Self.enter(hovered, Self.middle(hovered))
        #expect(panel.graph === hovered)
        _ = try keyboard.commit(Self.append(7, at: 5000))
        panel.reconcile()
        #expect(panel.graph === hovered, "a sample of the other graph takes nothing")
        try Self.exit(hovered)
        #expect(panel.graph === read && read.crosshairOffset == 4000, "at once")
        // While the pointer rests on a graph, the keys used later have the readout, until it moves.
        try Self.enter(hovered, Self.middle(hovered))
        read.moveCrosshair(by: -1)
        panel.reconcile()
        #expect(panel.graph === read && read.crosshairOffset == 3000 && hovered.readout == nil)
        try Self.move(hovered, NSPoint(x: hovered.plotRect.midX + 5, y: hovered.plotRect.midY))
        #expect(panel.graph === hovered && read.crosshairOffset == nil)
        // There is one such reading, the last: not one of each graph the keys ever were in.
        let later = try make(Self.cpu)
        defer { later.window.close() }
        let last = try #require(later.graph())
        last.moveCrosshair(by: -1)
        try Self.enter(hovered, Self.middle(hovered))
        try Self.exit(hovered)
        #expect(panel.graph === last && read.readout == nil)
        panel.leaveSample(of: last)
        #expect(panel.graph == nil)
    }

    // MARK: - Words, place and colours

    @Test
    func theTitleIsTheSamplesTimeAndAGapSaysWhyAndSinceWhen() throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let snapshot = try #require(harness.graph()?.snapshot)
        func read(_ offset: Int64, zone: Int32 = 0) -> MetricsReadout { MetricsReadout(snapshot, at: offset, utcOffsetSeconds: zone) }
        // Inside (1000, 2000] the value is the one that interval ends with, taken at 2000.
        #expect(read(1500).title == "08:00:02 UTC" && read(1500).rows.map(\.value) == ["37.4% of 8 logical CPUs"])
        #expect(read(1500, zone: 7200).title == "10:00:02 local (08:00:02 UTC)", "this Mac's time, named, and the window's")
        #expect(read(500).title == "08:00:00 UTC" && read(500).rows.map(\.value) == ["warming up 1s, since 08:00:00 UTC"])
        #expect(read(500, zone: 7200).rows.map(\.value) == ["warming up 1s, since 08:00:00 UTC"], "a row's own time names its zone")
        #expect(read(-60_000).title == "07:59:00 UTC" && read(-60_000).rows.map(\.value) == ["no sample"], "before the recording")
    }

    @Test
    func seriesReadAtDifferentTimesSayTheirOwn() throws {
        let harness = try make(Self.network)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        let newest = try #require(graph.snapshot?.newestOffset)
        _ = try harness.commit([.modelInsert(id: ModelId(101), index: UInt64(try #require(graph.snapshot).series[0].samples.count), items: [
            ModelItem(itemID: ItemId(newest + 1000), value: .float64(2048)),
        ])])
        let readout = MetricsReadout(try #require(graph.snapshot), at: Int64(newest + 1000), utcOffsetSeconds: 7200)
        #expect(readout.rows.map(\.value).allSatisfy { $0.contains(" at 08:") && $0.hasSuffix(" UTC") }, "\(readout)")
        #expect(readout.rows[0].value.hasPrefix("2.0 KiB/s at ") && readout.rows[1].value.hasPrefix("512 B/s at "))
    }

    /// Nowhere in a window, of any size, on no, one or a partly covered screen, is a side cut off;
    /// and it stands clear of the pointer wherever the window has room for that.
    @Test
    func theReadoutIsWholeAtEveryPlaceOfAWindow() {
        let screen = NSRect(x: 0, y: 0, width: 1728, height: 1084)
        for window in [NSRect(x: 100, y: 100, width: 760, height: 560), NSRect(x: 1200, y: -200, width: 1145, height: 875), screen, NSRect(x: 50, y: 50, width: 200, height: 80)] {
            for size in [NSSize(width: 190, height: 62), NSSize(width: 420, height: 318)] {
                for x in stride(from: max(window.minX, screen.minX), through: min(window.maxX, screen.maxX), by: 31) {
                    for y in stride(from: max(window.minY, screen.minY), through: min(window.maxY, screen.maxY), by: 29) {
                        let point = NSPoint(x: x, y: y)
                        let frame = MetricsReadoutPanel.frame(size: size, point: point, window: window, screen: screen)
                        #expect(frame.size == size && screen.contains(frame), "\(frame) at \(point) in \(window)")
                        let visible = window.intersection(screen)
                        if visible.width >= size.width, visible.height >= size.height {
                            #expect(visible.contains(frame), "\(frame) at \(point) in \(window)")
                        }
                        if visible.width >= 2 * size.width + 60 {
                            #expect(frame.minX > x || frame.maxX < x, "\(frame) is not beside \(point)")
                        }
                    }
                }
            }
        }
        let alone = MetricsReadoutPanel.frame(size: NSSize(width: 190, height: 62), point: NSPoint(x: -29_500, y: -29_500), window: NSRect(x: -30_000, y: -30_000, width: 760, height: 560), screen: nil)
        #expect(alone == NSRect(x: -29_486, y: -29_580, width: 190, height: 62), "below and right of the pointer: \(alone)")
    }

    /// The longest names and denominators the profile allows, on a small display: the names give way
    /// first, then the values go on in further lines; no side is cut off.
    @Test
    func theWidestReadoutFitsASmallDisplay() throws {
        let view = MetricsReadoutView()
        let denominator = "of " + Array(repeating: "logical", count: 8).joined(separator: " ").prefix(61)
        let row = MetricsReadout.Row(
            style: .forSeries(at: 0), name: String(repeating: "Receive, ", count: 7), value: "1023.9 packets/s \(denominator) at 08:00:02 UTC"
        )
        let short = MetricsReadout.Row(style: .forSeries(at: 1), name: "Out", value: "512 B/s")
        view.readout = MetricsReadout(title: "10:00:02 local (08:00:02 UTC)", rows: [row, short])
        let free = view.fittingSize
        #expect(free.width > 640, "wider than the display below: \(free)")
        for width in [CGFloat(640), 480, 320] {
            view.greatestSize = NSSize(width: width, height: 800)
            let size = view.fittingSize
            #expect(size.width <= width && (width > 600 || size.height > free.height), "\(size) for \(width)")
            #expect(size.height < 220, "and not a column of letters: \(size)")
        }
        // The most series the profile permits, each with a time of its own: higher than the
        // display in further lines, so each keeps to one, and every series has its row.
        view.readout = MetricsReadout(title: "10:00:02 local (08:00:02 UTC)", rows: Array(repeating: row, count: 18))
        view.greatestSize = NSSize(width: 480, height: 1_000)
        #expect(view.fittingSize.height > 500)
        view.greatestSize = NSSize(width: 480, height: 500)
        let size = view.fittingSize
        #expect(size.width <= 480 && size.height < 340, "\(size)")
        view.appearance = NSAppearance(named: .aqua)
        view.setFrameSize(size)
        let bitmap = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: bitmap)
        let scale = bitmap.pixelsWide / Int(view.bounds.width)
        for index in 0..<18 {
            // Ink of the name and of the value, in the row's own height.
            let y = Int(MetricsReadoutView.padding + MetricsReadoutView.rowHeight * CGFloat(index + 1))
            for columns in [26..<100, 240..<470] {
                let dark = columns.contains { x in
                    (y..<(y + 14)).contains { (bitmap.colorAt(x: x * scale, y: $0 * scale)?.usingColorSpace(.sRGB)?.brightnessComponent ?? 1) < 0.5 }
                }
                #expect(dark, "row \(index) at \(columns)")
            }
        }
        // The panel takes the display it stands on.
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        let whole = harness.window.convertToScreen(graph.convert(graph.bounds, to: nil))
        let screen = NSRect(x: whole.maxX - 180, y: whole.minY, width: 180, height: whole.height)
        panel.surroundings.screens = { [(screen, screen)] }
        try Self.enter(graph, Self.rightEnd(graph))
        #expect(panel.graph === graph && panel.frame.width <= screen.width, "\(panel.frame) on \(screen)")
    }

    /// A window across two displays: the readout belongs to the one the point read is on.
    @Test
    func theReadoutIsOnTheDisplayOfThePointRead() {
        let (left, right) = (NSRect(x: 0, y: 0, width: 1000, height: 800), NSRect(x: 1000, y: 0, width: 1000, height: 800))
        let visible = left.insetBy(dx: 0, dy: 20)
        let screens = [(frame: left, visible: visible), (frame: right, visible: right)]
        #expect(MetricsReadoutPanel.visibleFrame(at: NSPoint(x: 900, y: 400), screens: screens, otherwise: right) == visible)
        #expect(MetricsReadoutPanel.visibleFrame(at: NSPoint(x: 1100, y: 400), screens: screens, otherwise: visible) == right)
        #expect(MetricsReadoutPanel.visibleFrame(at: NSPoint(x: -50, y: 400), screens: screens, otherwise: right) == right, "on none: the window's")
    }

    @Test
    func theReadoutIsLegibleInEveryAppearance() throws {
        for name in [NSAppearance.Name.aqua, .darkAqua] {
            let appearance = try #require(NSAppearance(named: name))
            for text in [NSColor.labelColor, SemanticPalette.secondaryText] {
                let ratio = try #require(SemanticPalette.contrastRatio(text, on: MetricsReadoutView.background, in: appearance))
                #expect(ratio >= 4.5, "\(name.rawValue): \(ratio):1")
            }
            for index in 0..<2 {
                let ratio = try #require(SemanticPalette.contrastRatio(MetricsSeriesStyle.forSeries(at: index).color, on: MetricsReadoutView.background, in: appearance))
                #expect(ratio >= 2.5, "\(name.rawValue): series \(index) \(ratio):1")
            }
            // The border: a hairline, and with increased contrast a line that is plainly seen.
            let view = MetricsReadoutView()
            view.appearance = appearance
            view.readout = MetricsReadout(title: "08:00:03 UTC", rows: [.init(style: .forSeries(at: 0), name: "CPU busy", value: "100.0%")])
            view.setFrameSize(view.fittingSize)
            func border(strong: Bool) throws -> CGFloat {
                view.increasesContrast = { strong }
                let bitmap = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
                if let data = bitmap.bitmapData { memset(data, 0, bitmap.bytesPerPlane) }
                view.cacheDisplay(in: view.bounds, to: bitmap)
                let scale = bitmap.pixelsWide / Int(view.bounds.width)
                let edge = try #require(bitmap.colorAt(x: bitmap.pixelsWide / 2, y: scale - 1)?.usingColorSpace(.sRGB))
                let inside = try #require(bitmap.colorAt(x: bitmap.pixelsWide / 2, y: 4 * scale)?.usingColorSpace(.sRGB))
                let (a, b) = (SemanticPalette.relativeLuminance(edge), SemanticPalette.relativeLuminance(inside))
                return (max(a, b) + 0.05) / (min(a, b) + 0.05)
            }
            let (faint, strong) = (try border(strong: false), try border(strong: true))
            #expect(strong > 3 && strong > faint, "\(name.rawValue): \(faint):1, with increased contrast \(strong):1")
        }
    }
}
