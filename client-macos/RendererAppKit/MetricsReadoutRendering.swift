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
//  - The newest reading has it: a pointer over one graph takes it from another graph's keyboard
//    reading, which has it back at once when the pointer left.
//  - Whether a graph has a reading is a function of the present (`MetricsGraphView`): the
//    pointer's place on the screen or the arrow keys' sample, and what can be seen. This file
//    only has the graphs ask again whenever something of that may have changed without an event
//    of theirs: a container scrolled, moved, hidden or shown, the window moved, covered, closed
//    or given a sheet, the application no longer or again the active one.
//

import AppKit
import Metrics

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
    /// under the crosshair and each value says its own.
    init(_ snapshot: MetricsGraphSnapshot, at offset: Int64, utcOffsetSeconds: Int32) {
        let indices = snapshot.series.map { $0.sampleIndex(covering: offset) }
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

/// What a graph's reading depends on outside the graph: the pointer, the application and the
/// window. The system's own unless a test pins them.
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

    /// Where the readout is shown; `nil`: the application's one panel.
    public var panel: MetricsReadoutPanel?

    public init() {}
}

/// The readout's panel: one for the application (`shared`), whatever shows it.
@MainActor
public final class MetricsReadoutPanel: NSPanel {
    public static let shared = MetricsReadoutPanel()

    /// The graph whose reading is shown.
    public private(set) weak var graph: MetricsGraphView?
    public var readout: MetricsReadout? { graph == nil ? nil : content.readout }
    /// How often the panel was put over a window; a reading that goes on is not a reason to.
    public private(set) var attachCount = 0
    private let content = MetricsReadoutView()
    /// The graphs that are in a window.
    private static let graphs = NSHashTable<MetricsGraphView>.weakObjects()
    private static var asksAgain = false
    private static let observers = observe()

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

    /// Shows `readout` beside `point` of the screen. `claims` is a reading somebody just asked for;
    /// a refresh of an older one leaves another graph's alone.
    func show(_ readout: MetricsReadout, at point: NSPoint, for graph: MetricsGraphView, claims: Bool) {
        guard claims || self.graph == nil || self.graph === graph, let window = graph.window else { return }
        self.graph = graph
        appearance = graph.effectiveAppearance
        content.readout = readout
        let screen = Self.visibleFrame(
            at: point, screens: NSScreen.screens.map { ($0.frame, $0.visibleFrame) }, otherwise: window.screen?.visibleFrame
        )
        let place = Self.frame(size: content.fittingSize, point: point, window: window.frame, screen: screen)
        if place != frame { setFrame(place, display: false) }
        // A window that is not on screen has no readout on screen either.
        guard window.isVisible else { return detach() }
        // Nor is it to be seen over a window that is not (`SurfacePresentation.concealed`).
        alphaValue = window.alphaValue
        if parent !== window {
            detach()
            window.addChildWindow(self, ordered: .above)
            attachCount += 1
        }
    }

    /// Takes the reading of `graph` away, at once; another graph that has one shows it.
    func dismiss(_ graph: MetricsGraphView) {
        guard self.graph === graph || self.graph == nil else { return }
        self.graph = nil
        for other in Self.graphs.allObjects where other !== graph && other.panel === self && other.readout != nil {
            other.refreshCrosshair()
            if self.graph != nil { return }
        }
        detach()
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

    // MARK: - When the graphs ask again

    /// `graph` came into a window or left one.
    static func follow(_ graph: MetricsGraphView) {
        guard graph.window != nil else { return graphs.remove(graph) }
        graphs.add(graph)
        _ = observers
        // A clip view says nothing of its scrolling unless it is asked to.
        var ancestor = graph.superview
        while let view = ancestor {
            (view as? NSClipView)?.postsBoundsChangedNotifications = true
            ancestor = view.superview
        }
        geometryDidChange()
    }

    /// Has every graph in `view` (without one: every graph) bring its reading up to date, now.
    static func refresh(in view: NSView? = nil) {
        for graph in graphs.allObjects where view.map(graph.isDescendant(of:)) ?? true { graph.refreshCrosshair() }
    }

    /// Has every graph ask again once the layout that is under way is done. Halfway through one
    /// the pointer may be over no graph, and the readout would blink.
    static func geometryDidChange() {
        guard !asksAgain, graphs.anyObject != nil else { return }
        asksAgain = true
        DispatchQueue.main.async {
            MainActor.assumeIsolated {
                asksAgain = false
                refresh()
            }
        }
    }

    /// What may change a reading without an event of its graph, observed from the first graph on for
    /// as long as the application runs.
    private static func observe() -> [NSObjectProtocol] {
        var observers: [NSObjectProtocol] = []
        func on(_ names: [Notification.Name], _ body: @escaping @MainActor (AnyObject?) -> Void) {
            for name in names {
                observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { note in
                    nonisolated(unsafe) let object = note.object as AnyObject?
                    MainActor.assumeIsolated { body(object) }
                })
            }
        }
        func graphs(of window: AnyObject?) -> [MetricsGraphView] { Self.graphs.allObjects.filter { $0.window === window } }
        // About to go: the window does not say so itself yet.
        on([NSWindow.willCloseNotification, NSWindow.willMiniaturizeNotification, NSWindow.willBeginSheetNotification]) {
            graphs(of: $0).forEach { $0.endReading() }
        }
        on([
            NSWindow.didMoveNotification, NSWindow.didDeminiaturizeNotification, NSWindow.didEndSheetNotification,
            NSWindow.didChangeOcclusionStateNotification, NSWindow.didBecomeKeyNotification,
        ]) {
            graphs(of: $0).forEach { $0.refreshCrosshair() }
        }
        on([NSApplication.didResignActiveNotification, NSApplication.didBecomeActiveNotification]) { _ in Self.refresh() }
        on([NSView.boundsDidChangeNotification]) { ($0 as? NSClipView).map { Self.refresh(in: $0) } }
        on([NSView.frameDidChangeNotification]) { object in
            // Most of these are of leaves, which hold no graph.
            guard !Self.asksAgain, let view = object as? NSView, view is MetricsGraphView || !view.subviews.isEmpty,
                  Self.graphs.allObjects.contains(where: { $0.isDescendant(of: view) }) else { return }
            Self.geometryDidChange()
        }
        return observers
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
    private var measured: (size: NSSize, nameWidth: CGFloat)?

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    private static func width(_ text: String, _ font: NSFont) -> CGFloat {
        ceil((text as NSString).size(withAttributes: [.font: font]).width)
    }

    private func measure() -> (size: NSSize, nameWidth: CGFloat) {
        if let measured { return measured }
        let rows = readout?.rows ?? []
        let names = min(Self.maxNameWidth, rows.map { Self.width($0.name, Self.nameFont) }.max() ?? 0)
        let values = rows.map { Self.width($0.value, Self.valueFont) }.max() ?? 0
        let body = Self.swatchWidth + 6 + names + Self.columnGap + values
        let size = NSSize(
            width: max(Self.width(readout?.title ?? "", Self.titleFont), rows.isEmpty ? 0 : body) + 2 * Self.padding,
            height: CGFloat(rows.count + 1) * Self.rowHeight + 2 * Self.padding - 2
        )
        measured = (size, names)
        return (size, names)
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
        let nameWidth = measure().nameWidth
        (readout.title as NSString).draw(
            at: NSPoint(x: Self.padding, y: Self.padding), withAttributes: [.font: Self.titleFont, .foregroundColor: NSColor.labelColor]
        )
        let cut = NSMutableParagraphStyle()
        cut.lineBreakMode = .byTruncatingTail
        for (index, row) in readout.rows.enumerated() {
            let y = Self.padding + CGFloat(index + 1) * Self.rowHeight
            row.style.drawSwatch(in: NSRect(x: Self.padding, y: y, width: Self.swatchWidth, height: Self.rowHeight - 2))
            (row.name as NSString).draw(
                in: NSRect(x: Self.padding + Self.swatchWidth + 6, y: y, width: nameWidth, height: Self.rowHeight),
                withAttributes: [
                    .font: Self.nameFont, .paragraphStyle: cut,
                    .foregroundColor: strong ? NSColor.labelColor : SemanticPalette.secondaryText,
                ]
            )
            (row.value as NSString).draw(
                at: NSPoint(x: bounds.maxX - Self.padding - Self.width(row.value, Self.valueFont), y: y),
                withAttributes: [.font: Self.valueFont, .foregroundColor: NSColor.labelColor]
            )
        }
    }
}
