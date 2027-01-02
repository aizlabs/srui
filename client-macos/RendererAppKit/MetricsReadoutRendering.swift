//
// MetricsReadoutRendering.swift
// RendererAppKit
//
// The readout of a metrics graph's crosshair (PX-073-G19; §4 inv. 3, §12.2, §22.5, §22.8;
// `metrics-profile.md` sections 5.2, 8.3): the time of the sample read and, per series, its
// swatch, its name and its value with its unit, or a gap with its reason. Local presentation,
// recomputed from the replica; nothing here is sent.
//
// It is one small panel for the whole application, a child window of the graph's window, because
// there is one pointer and because a child window is cut by nothing: not by a low graph, not by a
// card or a scroll view, not by the window's edge. It is not the system tooltip: that one appears
// only after the pointer has rested and is cancelled whenever its words change, which a graph's
// do with every sample.
//
//  - It lets every click through and never becomes the key or the main window, so the keyboard
//    focus stays where it is. It is no accessibility element: what a VoiceOver user steps through
//    with the arrow keys is announced (`MetricsGraphView.moveCrosshair(by:)`).
//  - It stands below and right of the point read, and on its other side where the window ends
//    there; where the window is too small for it, it may reach past the window but not past the
//    screen's visible part.
//  - There is one reading at a time, and the panel decides which (`reconcile`): a function of the
//    present, computed anew at the end of every turn of the run loop, when all layout of the turn
//    is done, as well as with every event of the pointer over a graph and every step of the arrow
//    keys. It is the graph under the pointer, or the sample the arrow keys stand at; of the two
//    the keys while the pointer has not moved since they were used. No notification is observed
//    and nothing is told to it: whatever scrolls, moves, covers, hides, closes or deactivates
//    does so in some turn. A turn in which nothing of the reading changed costs the pointer's
//    place, one hit test in the window it is over and, over a graph, one question to the window
//    server; it looks through no list of graphs.
//

import AppKit
import Metrics
import SemanticModel

/// What a graph's crosshair reads at one place of its time axis.
public struct MetricsReadout: Equatable, Sendable {
    public struct Row: Equatable, Sendable {
        public let style: MetricsSeriesStyle
        public let name: String
        /// The value with its unit and its denominator, a gap's reason, or `no sample`.
        public let value: String
    }

    /// When the samples read were taken (`time(_:)`).
    public let title: String
    public let rows: [Row]

    public init(title: String, rows: [Row]) {
        self.title = title
        self.rows = rows
    }

    /// The reading of `snapshot` at `offset`. The time is that of the samples: every value covers
    /// the offset, and when all of them were taken at one time the title is that time. When they
    /// were not (each series keeps its own), or nothing but gaps is there, the title is the time
    /// under the crosshair and each value says its own. In a part of a figure whose time axis
    /// is `figure` a series has a sample where something of it is drawn.
    init(_ snapshot: MetricsGraphSnapshot, at offset: Int64, utcOffsetSeconds: Int32, figure: ClosedRange<Int64>? = nil) {
        let indices = snapshot.series.map { $0.sampleIndex(readAt: offset, in: figure) }
        let taken = Set(zip(snapshot.series, indices).compactMap { series, index -> UInt64? in
            guard let index, case .value(let at, _) = series.samples[index] else { return nil }
            return at
        })
        // A row's own time is in the window's zone, named: the title has both clocks already.
        func clock(_ at: UInt64) -> String {
            MetricsFormat.sampleClock(epochUnixMs: snapshot.epochUnixMs, offset: Int64(clamping: at))
                .map { "\($0) UTC" } ?? MetricsFormat.unknownClock
        }
        let shared = taken.count == 1 ? taken.first.map { Int64(clamping: $0) } : nil
        title = Self.time(epochUnixMs: snapshot.epochUnixMs, offset: shared ?? offset, utcOffsetSeconds: utcOffsetSeconds)
        // The short name a graph's own key uses; the subject too where two series share it.
        let labels = snapshot.series.map(\.label)
        rows = zip(snapshot.series, indices).enumerated().map { position, entry in
            let (series, index) = entry
            let value: String
            switch index.map({ series.samples[$0] }) {
            case .value(let at, let figure)?:
                // A share says of what, in the server's words: `37.4% of 8 logical CPUs`.
                let text = ([MetricsFormat.value(figure, unit: series.unit)] + [series.denominator].compactMap { $0 })
                    .joined(separator: " ")
                value = taken.count > 1 ? "\(text) at \(clock(at))" : text
            case .gap(let at, let reason)?:
                let next = index.flatMap { $0 + 1 < series.samples.count ? series.samples[$0 + 1].offset : nil }
                value = "\(MetricsFormat.gap(reason, durationMilliseconds: next.map { $0 - at })), since \(clock(at))"
            case nil:
                value = "no sample"
            }
            let shared = labels.filter { $0 == series.label }.count > 1
            return Row(style: .forSeries(at: position), name: shared ? MetricsAccessibility.seriesLabel(series) : series.label, value: value)
        }
    }

    /// A time on this Mac's clock, named, and in UTC, which is what every other time of a server's
    /// window is in: `15:08:24 local (13:08:24 UTC)`; the UTC time alone where the two are one.
    static func time(epochUnixMs: UInt64, offset: Int64, utcOffsetSeconds: Int32) -> String {
        guard let utc = MetricsFormat.sampleClock(epochUnixMs: epochUnixMs, offset: offset),
              let local = MetricsFormat.sampleClock(epochUnixMs: epochUnixMs, offset: offset, utcOffsetSeconds: utcOffsetSeconds)
        else { return "sample time unknown" }
        return utcOffsetSeconds == 0 ? "\(utc) UTC" : "\(local) local (\(utc) UTC)"
    }
}

/// What a reading depends on outside the graphs. The system's own unless a test pins it.
@MainActor
public struct MetricsSurroundings {
    /// The pointer's place on the screen, whether or not it has just moved.
    public var pointer: () -> NSPoint? = { NSEvent.mouseLocation }
    /// Hover effects are the active application's, as everywhere in macOS.
    public var applicationIsActive: () -> Bool = { NSApplication.shared.isActive }
    public var windowIsSeen: (NSWindow) -> Bool = { window in
        window.isVisible && !window.isMiniaturized && window.occlusionState.contains(.visible)
    }
    /// Whether a click at the point would reach the window: no other window, of this application
    /// or another, is over it there. The readout panel itself lets clicks through.
    public var windowIsUnderPointer: (NSWindow, NSPoint) -> Bool = { window, point in
        NSWindow.windowNumber(at: point, belowWindowWithWindowNumber: 0) == window.windowNumber
    }
    public var screens: () -> [(frame: NSRect, visible: NSRect)] = { NSScreen.screens.map { ($0.frame, $0.visibleFrame) } }

    public init() {}
}

/// The readout's panel, and who has it: one for the application (`shared`).
@MainActor
public final class MetricsReadoutPanel: NSPanel {
    public static let shared = MetricsReadoutPanel()

    /// A place on a graph's time axis that is read.
    struct Place: Equatable {
        let graph: MetricsGraphView
        let offset: Int64
        /// In the graph, and on the screen.
        let x: CGFloat
        let screen: NSPoint
        let isSample: Bool
    }

    /// The sample the arrow keys stand at, and the series it is a sample of.
    private struct Stop {
        weak var graph: MetricsGraphView?
        let offset: Int64
        let series: Set<ItemId>
    }

    public var surroundings = MetricsSurroundings()
    /// The graph whose reading is shown.
    public private(set) weak var graph: MetricsGraphView?
    public var readout: MetricsReadout? { graph == nil ? nil : content.readout }
    /// How often the panel was put over a window; a reading that goes on is not a reason to.
    public private(set) var attachCount = 0
    private let content = MetricsReadoutView()
    /// The windows that have, or had, a graph.
    private let windows = NSHashTable<NSWindow>.weakObjects()
    private var turns: CFRunLoopObserver?
    private var stop: Stop?
    /// Whether the arrow keys were used since the pointer last moved, and where it was then.
    private var keysLead = false
    private var pointerAtKeys: NSPoint?
    private var shown: (place: Place, version: Int, window: NSRect, screen: NSRect?)?
    /// How often the reading shown was made anew: nothing between two frames of a graph's motion,
    /// two events or two commits is a reason to.
    private(set) var showCount = 0
    /// How often the run loop was asked to take another turn, so that what changed is drawn.
    private(set) var turnsAsked = 0

    public init() {
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: 10, height: 10),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true
        )
        contentView = content
        ignoresMouseEvents = true
        isReleasedWhenClosed = false
        hidesOnDeactivate = false
        isExcludedFromWindowsMenu = true
        animationBehavior = .none
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        collectionBehavior = [.transient, .ignoresCycle, .fullScreenAuxiliary]
        setAccessibilityElement(false)
        setAccessibilityHidden(true)
    }

    public override var canBecomeKey: Bool { false }
    public override var canBecomeMain: Bool { false }

    // MARK: - Who is read

    /// A graph came into `window`: from now on the reading is brought up to date once a turn.
    func follow(_ window: NSWindow) {
        windows.add(window)
        guard turns == nil else { return }
        // After every other observer of the turn: AppKit lays out and Core Animation commits in
        // theirs, and both run at these two points as well.
        let activities = CFRunLoopActivity([.beforeWaiting, .exit]).rawValue
        turns = CFRunLoopObserverCreateWithHandler(nil, activities, true, .max) { [weak self] observer, _ in
            MainActor.assumeIsolated {
                // What changed is drawn in the next turn, which must not wait for an event.
                if self?.reconcile() == true { self?.askForTurn() }
                guard self?.windows.anyObject == nil else { return }
                self?.turns = nil
                CFRunLoopObserverInvalidate(observer)
            }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), turns, .commonModes)
    }

    /// The one thing here that wakes the run loop, and so is counted whether or not it was for a
    /// reading.
    private func askForTurn() {
        turnsAsked += 1
        CFRunLoopWakeUp(CFRunLoopGetMain())
    }

    /// The arrow keys went to the sample at `offset`, which is one of each of `series`.
    func stand(at offset: Int64, of series: Set<ItemId>, in graph: MetricsGraphView) {
        stop = Stop(graph: graph, offset: offset, series: series)
        (keysLead, pointerAtKeys) = (true, surroundings.pointer())
        reconcile()
    }

    /// Where the arrow keys stand in `graph`, whether or not it can be seen.
    func sample(in graph: MetricsGraphView) -> Int64? { stop?.graph === graph ? stop?.offset : nil }

    /// The arrow keys' reading of `graph` is over.
    func leaveSample(of graph: MetricsGraphView) {
        guard stop?.graph === graph else { return }
        stop = nil
        reconcile()
    }

    /// Brings the one reading up to date with the present. Whether anything changed.
    @discardableResult
    public func reconcile() -> Bool {
        if let stop, stop.graph?.window == nil || stop.graph?.holds(stop.offset, of: stop.series) != true { self.stop = nil }
        guard surroundings.applicationIsActive() else { return show(nil) }
        let pointer = surroundings.pointer()
        if pointer != pointerAtKeys { keysLead = false }
        let sample = samplePlace()
        if keysLead, let sample { return show(sample) }
        return show(pointer.flatMap(pointerPlace) ?? sample)
    }

    private func canBeRead(_ window: NSWindow) -> Bool {
        surroundings.windowIsSeen(window) && window.attachedSheet == nil
    }

    /// The place of the graph that a click at `pointer` would reach: AppKit's own hit test, which
    /// knows each view's edges and what clips it.
    private func pointerPlace(_ pointer: NSPoint) -> Place? {
        for window in windows.allObjects where NSMouseInRect(pointer, window.frame, false) && canBeRead(window) {
            guard let content = window.contentView else { continue }
            let point = window.convertPoint(fromScreen: pointer)
            var hit = content.hitTest(content.superview?.convert(point, from: nil) ?? point)
            // An overlay scroller comes and goes by itself over what it scrolls.
            if let scroller = hit as? NSScroller, scroller.scrollerStyle == .overlay, let scroll = scroller.superview as? NSScrollView {
                hit = scroll.contentView.hitTest(scroll.convert(point, from: nil))
            }
            guard let graph = hit as? MetricsGraphView, graph.panel === self, graph.isShown,
                  let read = graph.reading(under: graph.convert(point, from: nil)),
                  surroundings.windowIsUnderPointer(window, pointer) else { continue }
            return Place(graph: graph, offset: read.offset, x: read.x, screen: pointer, isSample: false)
        }
        return nil
    }

    /// The place of the arrow keys' sample, when its line in the plot can be seen: in what its
    /// containers show of the graph, and on a screen.
    private func samplePlace() -> Place? {
        guard let stop, let graph = stop.graph, let window = graph.window, canBeRead(window), graph.isShown,
              let (x, line) = graph.line(at: stop.offset) else { return nil }
        let onScreen = window.convertToScreen(graph.convert(line, to: nil))
        guard let seen = surroundings.screens().map({ $0.frame.intersection(onScreen) }).first(where: { $0.height >= 1 && $0.width > 0 })
        else { return nil }
        let y = Swift.min(Swift.max(onScreen.midY, seen.minY), seen.maxY)
        return Place(graph: graph, offset: stop.offset, x: x, screen: NSPoint(x: onScreen.midX, y: y), isSample: true)
    }

    // MARK: - Showing it

    @discardableResult
    private func show(_ place: Place?) -> Bool {
        guard let place, let window = place.graph.window, let snapshot = place.graph.snapshot else {
            guard shown != nil || graph != nil else { return false }
            graph?.show(nil, nil)
            shown = nil
            graph = nil
            detach()
            return true
        }
        let version = place.graph.snapshotVersion
        // The Dock and a change of displays move the usable part, whatever the graph does.
        let screen = Self.visibleFrame(at: place.screen, screens: surroundings.screens(), otherwise: window.screen?.visibleFrame)
        if let shown, shown.place == place, shown.version == version, shown.window == window.frame, shown.screen == screen,
           parent === window || !window.isVisible { return false }
        shown = (place, version, window.frame, screen)
        showCount += 1
        if graph !== place.graph { graph?.show(nil, nil) }
        graph = place.graph
        let readout = MetricsReadout(snapshot, at: place.offset, utcOffsetSeconds: place.graph.utcOffsetSeconds, figure: place.graph.figureBounds)
        place.graph.show(place, readout)
        appearance = place.graph.effectiveAppearance
        content.greatestSize = (screen ?? window.frame).size
        content.readout = readout
        let frame = Self.frame(size: content.fittingSize, point: place.screen, window: window.frame, screen: screen)
        if frame != self.frame { setFrame(frame, display: false) }
        // A window that is not on screen has no readout on screen either.
        guard window.isVisible else {
            detach()
            return true
        }
        // Nor is it to be seen over a window that is not (`SurfacePresentation.concealed`).
        alphaValue = window.alphaValue
        if parent !== window {
            detach()
            window.addChildWindow(self, ordered: .above)
            attachCount += 1
        }
        return true
    }

    private func detach() {
        guard parent != nil || isVisible else { return }
        parent?.removeChildWindow(self)
        if isVisible { orderOut(nil) }
    }

    /// The visible part of the screen that holds `point`: a window may stand on two, and its own
    /// screen is the one that has more of it.
    static func visibleFrame(at point: NSPoint, screens: [(frame: NSRect, visible: NSRect)], otherwise: NSRect?) -> NSRect? {
        screens.first { NSMouseInRect(point, $0.frame, false) }?.visible ?? otherwise
    }

    /// The panel's place for a reading at `point` in a window at `window` on a screen whose visible
    /// part is `screen` (`nil`: none), all in screen coordinates.
    static func frame(size: NSSize, point: NSPoint, window: NSRect, screen: NSRect?) -> NSRect {
        let inside = screen.map { window.intersection($0) } ?? window
        let fits = inside.width >= size.width && inside.height >= size.height
        let bounds = fits ? inside : (screen ?? window)
        var origin = NSPoint(x: point.x + 14, y: point.y - 18 - size.height)
        if origin.x + size.width > bounds.maxX { origin.x = point.x - 14 - size.width }
        if origin.y < bounds.minY { origin.y = point.y + 10 }
        origin.x = max(bounds.minX, min(origin.x, bounds.maxX - size.width))
        origin.y = max(bounds.minY, min(origin.y, bounds.maxY - size.height))
        return NSRect(origin: NSPoint(x: origin.x.rounded(), y: origin.y.rounded()), size: size)
    }
}

/// What the readout panel draws.
@MainActor
final class MetricsReadoutView: NSView {
    static let background = SemanticPalette.dynamic("srui.readoutBackground", light: 0xFFFFFF, dark: 0x38383A)
    static let padding: CGFloat = 8
    static let rowHeight: CGFloat = 16
    static let swatchWidth: CGFloat = 12
    static let columnGap: CGFloat = 12
    /// A longer name is cut with `…`; a value never is.
    static let maxNameWidth: CGFloat = 220
    static let titleFont = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .semibold)
    static let nameFont = NSFont.systemFont(ofSize: 11)
    static let valueFont = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .medium)

    var readout: MetricsReadout? {
        didSet {
            guard readout != oldValue else { return }
            measured = nil
            needsDisplay = true
        }
    }
    /// The size of the screen it is for. Where the columns are wider, the names give way first,
    /// cut with `…`; then the values go on in further lines. Where those make it higher than the
    /// screen, every value keeps to one line and is cut at its end: the figure and its unit come
    /// first, what it is a share of and when it was taken after them, and no series is left out.
    var greatestSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: .greatestFiniteMagnitude) {
        didSet { if greatestSize != oldValue { measured = nil } }
    }
    static let leastNameWidth: CGFloat = 80
    private struct Measures {
        var size: NSSize
        var nameWidth: CGFloat
        var valueWidth: CGFloat
        var rowHeights: [CGFloat]
    }
    private var measured: Measures?

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    private static func width(_ text: String, _ font: NSFont) -> CGFloat {
        ceil((text as NSString).size(withAttributes: [.font: font]).width)
    }

    private func measure() -> Measures {
        if let measured { return measured }
        let rows = readout?.rows ?? []
        var names = min(Self.maxNameWidth, rows.map { Self.width($0.name, Self.nameFont) }.max() ?? 0)
        var values = rows.map { Self.width($0.value, Self.valueFont) }.max() ?? 0
        let fixed = 2 * Self.padding + Self.swatchWidth + 6 + Self.columnGap
        let room = max(0, greatestSize.width - fixed)
        if names + values > room {
            names = min(names, max(Self.leastNameWidth, room - values))
            values = min(values, max(0, room - names))
        }
        var heights = rows.map { row -> CGFloat in
            let needed = (row.value as NSString).boundingRect(
                with: NSSize(width: values, height: .greatestFiniteMagnitude), options: [.usesLineFragmentOrigin],
                attributes: [.font: Self.valueFont]
            ).height
            return max(Self.rowHeight, ceil(needed) + 2)
        }
        let title = Self.width(readout?.title ?? "", Self.titleFont) + 2 * Self.padding
        let around = Self.rowHeight + 2 * Self.padding - 2
        if around + heights.reduce(0, +) > greatestSize.height {
            heights = rows.map { _ in Self.rowHeight }
        }
        let measures = Measures(
            size: NSSize(
                width: max(title, rows.isEmpty ? 0 : fixed + names + values),
                height: around + heights.reduce(0, +)
            ),
            nameWidth: names, valueWidth: values, rowHeights: heights
        )
        measured = measures
        return measures
    }

    override var fittingSize: NSSize { measure().size }

    /// Whether the person asked for more contrast: a full border, and no secondary text. The
    /// system setting unless a test pins it (§22.8).
    var increasesContrast: () -> Bool = { NSWorkspace.shared.accessibilityDisplayShouldIncreaseContrast }

    override func draw(_ dirtyRect: NSRect) {
        guard let readout else { return }
        let strong = increasesContrast()
        let shape = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 6, yRadius: 6)
        Self.background.setFill()
        shape.fill()
        (strong ? NSColor.labelColor : .separatorColor).setStroke()
        shape.stroke()
        let measures = measure()
        (readout.title as NSString).draw(
            at: NSPoint(x: Self.padding, y: Self.padding), withAttributes: [.font: Self.titleFont, .foregroundColor: NSColor.labelColor]
        )
        let cut = NSMutableParagraphStyle()
        cut.lineBreakMode = .byTruncatingTail
        let right = NSMutableParagraphStyle()
        right.alignment = .right
        let rightCut = NSMutableParagraphStyle()
        rightCut.alignment = .right
        rightCut.lineBreakMode = .byTruncatingTail
        var y = Self.padding + Self.rowHeight
        for (row, height) in zip(readout.rows, measures.rowHeights) {
            defer { y += height }
            row.style.drawSwatch(in: NSRect(x: Self.padding, y: y, width: Self.swatchWidth, height: Self.rowHeight - 2))
            (row.name as NSString).draw(
                in: NSRect(x: Self.padding + Self.swatchWidth + 6, y: y, width: measures.nameWidth, height: Self.rowHeight),
                withAttributes: [
                    .font: Self.nameFont, .paragraphStyle: cut,
                    .foregroundColor: strong ? NSColor.labelColor : SemanticPalette.secondaryText,
                ]
            )
            (row.value as NSString).draw(
                // A point of room over what was measured, so that rounding breaks no line.
                in: NSRect(x: bounds.maxX - Self.padding - measures.valueWidth - 1, y: y, width: measures.valueWidth + 1, height: height),
                withAttributes: [
                    .font: Self.valueFont, .paragraphStyle: height > Self.rowHeight ? right : rightCut,
                    .foregroundColor: NSColor.labelColor,
                ]
            )
        }
    }
}
