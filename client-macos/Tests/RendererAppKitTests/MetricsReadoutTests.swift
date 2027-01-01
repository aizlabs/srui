//
// MetricsReadoutTests.swift
// RendererAppKitTests
//
// PX-073-G19, the owner's review (§4 inv. 3, §12.2, §22.5, §22.8; `metrics-profile.md` 5.2, 8.3):
// what a graph says under the pointer. Real graphs from the metrics profile fixtures; the pointer
// is the events AppKit sends, given to the graph directly. Nothing comes in front of anybody: the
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

@Suite(.timeLimit(.minutes(2)))
@MainActor
struct MetricsReadoutTests {
    static let cpu = PlainGraphRenderingTests.cpu
    static let network = PlainGraphRenderingTests.network
    /// This test's own panel: whatever another test left standing has no part in it.
    let panel = MetricsReadoutPanel()

    func make(_ fixture: String) throws -> MetricsHarness {
        let harness = try PlainGraphRenderingTests.harness(fixture)
        try #require(harness.graph()).surroundings.panel = panel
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
        graph.surroundings = .pinned()
        graph.surroundings.panel = panel
        graph.utcOffsetSeconds = 0
        graph.presentation = .plain
        parent.addSubview(graph)
        graph.update(snapshot: try #require(harness.graph()?.snapshot))
        return graph
    }

    /// Everything that was put off until the present layout is done.
    static func settle() async { await withCheckedContinuation { done in DispatchQueue.main.async { done.resume() } } }

    // MARK: - While the pointer is there

    @Test
    func theFirstPointerEventShowsTheTimeAndEverySeriesAndTheReadoutFollowsThePointer() throws {
        let harness = try make(Self.network)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        try Self.enter(graph, NSPoint(x: graph.plotRect.maxX, y: graph.plotRect.midY))
        #expect(panel.graph === graph, "with the first event, no rest and no delay")
        let first = try #require(panel.readout)
        #expect(first == graph.readout)
        #expect(first.rows.map(\.name) == ["Receive", "br-4f1c2d3e5a6b rx"], "the names of the graph's own key")
        #expect(first.rows.map(\.style) == [.forSeries(at: 0), .forSeries(at: 1)])
        #expect(first.rows.map(\.value) == ["1.2 MiB/s", "512 B/s"], "each value with its unit")
        #expect(graph.toolTip == nil, "no reading is in the system tooltip")

        var places: [CGFloat] = []
        for x in stride(from: graph.plotRect.minX, through: graph.plotRect.maxX, by: graph.plotRect.width / 20) {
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
        let x = graph.plotRect.maxX
        try Self.enter(graph, NSPoint(x: x, y: graph.plotRect.midY))
        let (place, offset) = (panel.frame.origin, try #require(graph.crosshairOffset))
        var titles: Set<String> = []
        for read in 5...12 {
            now += 1
            _ = try harness.commit(Self.append(Double(read), at: UInt64(read) * 1000))
            #expect(panel.graph === graph, "read \(read): shown as the sample arrives")
            while graph.isAnimating {
                now += 0.05
                graph.animationTick()
                #expect(panel.graph === graph && panel.readout == graph.readout, "read \(read): and while the axis moves")
            }
            let readout = try #require(panel.readout)
            #expect(readout.rows.map(\.value) == ["\(MetricsFormat.value(Double(read), unit: .percent)) of 8 logical CPUs"], "what has come under the pointer")
            titles.insert(readout.title)
            graph.display()
            #expect(graph.lastCrosshairX == x, "the line is under the pointer")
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
                NotificationCenter.default.post(name: NSWindow.willBeginSheetNotification, object: harness.window)
            }),
            ("another application is the active one", { _, graph in
                graph.surroundings.applicationIsActive = { false }
                NotificationCenter.default.post(name: NSApplication.didResignActiveNotification, object: NSApplication.shared)
            }),
        ]
        for end in ends {
            let harness = try make(Self.cpu)
            let window = harness.window
            defer { window.close() }
            let graph = try #require(harness.graph())
            try Self.enter(graph, Self.middle(graph))
            try #require(panel.graph === graph && graph.crosshairOffset != nil)
            try end.body(harness, graph)
            #expect(panel.graph == nil && panel.readout == nil && !panel.isVisible && panel.parent == nil, "\(end.name)")
            #expect(graph.crosshairOffset == nil && graph.readout == nil && graph.crosshairDescription == nil, "\(end.name): the line goes too")
            graph.surroundings.windowIsSeen = { _ in false }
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
        #expect(panel.graph == nil && graph.crosshairOffset == nil, "scrolled out of sight")
        scroll.contentView.scroll(to: .zero)
        #expect(panel.graph === graph && graph.crosshairOffset == offset, "under the pointer again, with no new sample and no event")
        // The arrow keys' reading is not left behind over what is there instead, and is back with
        // the graph.
        try Self.exit(graph)
        graph.moveCrosshair(by: -1)
        graph.moveCrosshair(by: -1)
        #expect(panel.graph === graph && graph.crosshairOffset == 3000)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 500))
        #expect(panel.graph == nil && graph.readout == nil)
        graph.update(snapshot: graph.snapshot)
        #expect(panel.graph == nil, "nor does a sample bring it over other content")
        scroll.contentView.scroll(to: .zero)
        #expect(panel.graph === graph && graph.crosshairOffset == 3000)
        graph.setCrosshair(offset: nil)
    }

    /// The pointer rests; what is under it changes: the graph's card moves, its window moves, a
    /// group is hidden and shown, another window is over it. The reading is that of the place the
    /// pointer is at now, without an event and without a new sample.
    @Test
    func theReadingFollowsWhatComesUnderAPointerThatRests() async throws {
        let harness = try make(Self.cpu)
        defer { harness.window.close() }
        let window = harness.window
        let content = try #require(window.contentView)
        let card = NSView(frame: NSRect(x: 10, y: 10, width: 300, height: 100))
        content.addSubview(card)
        defer { card.removeFromSuperview() }
        let graph = try place(harness, in: card, card.bounds)
        await Self.settle()
        graph.point(at: Self.middle(graph))
        #expect(panel.graph !== graph)
        // The graph has had no event of the pointer: only the card moved, and back.
        card.setFrameOrigin(NSPoint(x: 11, y: 10))
        await Self.settle()
        #expect(panel.graph === graph, "a graph that comes under the pointer reads at once")
        let offset = try #require(graph.crosshairOffset)
        card.setFrameOrigin(NSPoint(x: 71, y: 10))
        await Self.settle()
        #expect(try #require(graph.crosshairOffset) < offset, "another place of it is under the pointer now")
        #expect(panel.readout == graph.readout)
        card.setFrameOrigin(NSPoint(x: 400, y: 10))
        await Self.settle()
        #expect(panel.graph == nil && graph.crosshairOffset == nil)
        card.setFrameOrigin(NSPoint(x: 11, y: 10))
        await Self.settle()
        #expect(panel.graph === graph && graph.crosshairOffset == offset)

        let origin = window.frame.origin
        window.setFrameOrigin(NSPoint(x: origin.x + 60, y: origin.y))
        NotificationCenter.default.post(name: NSWindow.didMoveNotification, object: window)
        #expect(try #require(graph.crosshairOffset) < offset, "the window moved under the pointer")
        window.setFrameOrigin(origin)
        NotificationCenter.default.post(name: NSWindow.didMoveNotification, object: window)
        #expect(graph.crosshairOffset == offset)

        card.isHidden = true
        #expect(panel.graph == nil)
        card.isHidden = false
        await Self.settle()
        #expect(panel.graph === graph, "shown again under the pointer")
        graph.surroundings.windowIsUnderPointer = { _, _ in false }
        graph.update(snapshot: graph.snapshot)
        #expect(panel.graph == nil, "another window is over the graph: a sample puts nothing over that")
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
        graph.surroundings.applicationIsActive = { false }
        NotificationCenter.default.post(name: NSApplication.didResignActiveNotification, object: NSApplication.shared)
        #expect(panel.graph == nil && graph.readout == nil)
        _ = try harness.commit(Self.append(7, at: 5000))
        #expect(panel.graph == nil && graph.readout == nil, "nor with a sample")
        graph.surroundings.applicationIsActive = { true }
        NotificationCenter.default.post(name: NSApplication.didBecomeActiveNotification, object: NSApplication.shared)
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
        #expect(panel.graph == nil && graph.crosshairOffset == nil && graph.crosshairDescription == nil)
        graph.moveCrosshair(by: -1)
        #expect(graph.crosshairOffset == 5000, "the keys start from the newest again")
        graph.setCrosshair(offset: nil)
    }

    /// A reading needs the ends of the time axis, not the plot: no move of the pointer, no frame of
    /// motion and no commit lays the samples out for it.
    @Test
    func aReadingLaysOutNoPlot() throws {
        let harness = try make(Self.network)
        defer { harness.window.close() }
        let graph = try #require(harness.graph())
        let layout = try #require(graph.currentLayout())
        let count = graph.plotLayoutCount
        for x in stride(from: graph.plotRect.minX, through: graph.plotRect.maxX, by: 7) {
            try Self.move(graph, NSPoint(x: x, y: graph.plotRect.midY))
            #expect(graph.crosshairOffset == layout.offset(atX: Double(x - graph.plotRect.minX)), "the place the plot draws there")
            graph.update(snapshot: graph.snapshot)
            graph.animationTick()
        }
        graph.moveCrosshair(by: -1)
        #expect(graph.plotLayoutCount == count)
        graph.setCrosshair(offset: nil)
        try Self.exit(graph)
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
        let attached = panel.attachCount
        for read in 5...9 {
            now += 1
            _ = try harness.commit(Self.append(Double(read), at: UInt64(read) * 1000))
            #expect(panel.parent === window && panel.isVisible && panel.graph === graph, "read \(read)")
            while graph.isAnimating {
                now += 0.05
                graph.animationTick()
                #expect(panel.parent === window && panel.isVisible && panel.graph === graph, "read \(read), in motion")
            }
        }
        #expect(panel.attachCount == attached, "it was never taken off and put back")
        window.close()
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
        #expect(graph.crosshairOffset == 3000 && panel.readout?.rows.map(\.value) == ["100.0% of 8 logical CPUs"])
        // A pointer that passes over and leaves takes its own reading with it, not this one.
        try Self.exit(graph)
        #expect(graph.crosshairOffset == 3000 && panel.graph === graph)
        graph.setCrosshair(offset: nil)
        #expect(panel.graph == nil)
        graph.moveCrosshair(by: 1)
        #expect(panel.graph === graph)
        // Escape over a graph that the pointer rests on: that is read again, at once.
        graph.point(at: Self.middle(graph))
        graph.setCrosshair(offset: nil)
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
        #expect(panel.graph === hovered, "a sample of the other graph takes nothing")
        try Self.exit(hovered)
        #expect(panel.graph === read && read.crosshairOffset == 4000, "at once")
        read.setCrosshair(offset: nil)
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
