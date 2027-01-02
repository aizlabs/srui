//
// MetricsRendering.swift
// RendererAppKit
//
// Native retained gauges and history graphs for `io.github.aizlabs.srui.metrics/1` (PX-073;
// PX-071 `metrics-profile.md` sections 4-6, 8.3, 9; D1 §11, §12.2, §22, §22.8). A fixed, trusted
// renderer: the server sends sampled values and their meaning, never geometry or drawing code.
// Everything drawn here is local presentation recomputed from the replica at the view's own size
// and cadence, so resizing, density, axis ticks, the crosshair, its readout and motion send nothing
// (§12.2: commits are not frames). Gaps are drawn as gaps, never as zero and never bridged; the
// right edge is the newest sample, never a client clock (spec 5.7). Reduced motion turns the one
// animation (the time axis scrolling to a new sample) into a jump.
//
// Accessibility (A2): a graph is one container labelled `label` with value `value_description`,
// holding one element per value axis (unit and share range) and one per series (label, newest
// value or gap word with its sample time). A gauge is one element, `label` / `value_description`.
//
// Keyboard (PX-073-G15): a graph is NOT a Tab stop. It is out of the key-view loop
// (`canBecomeKeyView` is false), so Tab moves between the controls of a window without stopping
// on every chart of a dashboard. It still accepts first responder: a click focuses it, and so
// do VoiceOver and Full Keyboard Access through the accessibility focus API (AppKit maps a
// view's accessibility focus to first responder). Once focused, the arrow keys step a local
// crosshair through the samples and each reading is announced, and Escape removes it.
//
// Reading a graph with the pointer (PX-073-G19): while the pointer is over the graph, the
// crosshair is the vertical line under it and a readout beside it says what the samples there are
// (`MetricsReadoutRendering.swift`, whose panel decides which graph is read and where). The
// crosshair stays at the pointer's place, not at a sample:
// as the time axis moves on under a pointer that rests, the line stays under the pointer and the
// readout follows what has come there. A crosshair placed with the arrow keys stays at its sample,
// with the same readout beside it, until Escape, until the focus goes or until the sample is
// evicted; while the graph cannot be seen there is no readout. The line is a view of its own over
// the plot (`MetricsCrosshairView`), so moving it draws no sample again. No reading is ever in the
// system tooltip. Like every hover effect of macOS it works in each window of the active
// application, the key window or not, and not while another application is active.
//
// Presentation by context (PX-073-G15): a graph is drawn *plain* when the nearest ancestor
// group (Row or Column) that holds an Importance `role` holds `emphasized` or `de_emphasized`
// (a card, a detail pane), and as the full chart otherwise (`LayoutRenderer` reads the role
// from the committed tree at mount and whenever an ancestor's role changes, in place). Plain
// means no value axis, no tick or grid labels and no background of its own: at most two faint
// guide lines, the line with a soft area fill under it for one series and lines only for
// several. The one figure it states is its scale (PX-073-G19): the value of its top line, with
// its unit, small, on that line at the left (at the right for a secondary axis), in a band of its
// own so that no trace crosses it. A scale that is not stated makes a nearly idle subject look
// busy; a low graph gives up its time axis before it gives up its scale. A guide line is the system separator colour as it is, barely there on a card in
// either appearance; so are the full chart's grid lines. An axis that declares its bounds (a
// `share` axis) is drawn between exactly those; an auto-scaled one (`zero_based`, `signed`) is
// drawn in a plain graph up to a nice number at least a tenth above its largest shown value, so
// a trace never lies on the plot's top edge (`plainValueRange`; the full chart's range and tick
// labels are the layout's own, unchanged). The nice number is nice in the unit it is stated in
// (`5 MiB/s`, not 5,000,000 bytes), and never below what its unit can state. One series has no legend (the server states the figure in a Text beside the
// graph); several have one headline row above the plot, an entry per series: colour key, the
// series' short label in the secondary colour, its newest value emphasised. The compact text
// mode belongs to the full chart only: a plain graph draws its lines at any height of 24 pt or
// more, and its least height is 37 pt (that plot and its scale; the full chart's is 48).
//
// A plain graph is a *part* of a larger figure (PX-073-G20) when its de-emphasized group is itself
// in a de-emphasized group (`LayoutRenderer.metricsFigure(for:in:)`): rows of small graphs under
// one line of headings and over one time axis, all of which the server's own widgets state. A part
// draws its lines, and three guide lines (top, middle and floor), edge to edge, and states neither
// its scale nor a time axis; every part of one figure with the same timeline (`epoch_unix_ms` and
// `window_ms`) ends at the newest value of any of them, so that one instant is at one place in all
// (`axisEnd`, still a sample's time and never a client clock). A series that is over therefore
// simply ends: nothing is drawn before its first value or after its last one, no band for a gap
// there either, and a readout there says `no sample` (`MetricsSeriesSnapshot.line`).
// A graph that cannot be seen, or has nothing to draw, does not move: it stands at its newest
// sample at once, without a frame.
//
// The time-axis ends never show this Mac's local clock unlabelled, in either presentation. The
// left end is the window's length (`15 min ago`). The right end is `now` while the graph is
// current, and otherwise (every series ends in a `stale` or `paused` gap, the graph's own words
// for a feed that stopped) the newest item's clock time in UTC, suffixed ` UTC`.
//
// The first two series are drawn in the renderer's own blue and orange
// (`SemanticPalette.seriesFirst`, `.seriesSecond`); further series keep the system palette, and
// the dash distinction of series beyond the palette stays, so colour is never the only channel.
//
// The validation half lives in the AppKit-free `Metrics` target; nothing here interprets
// process-specific meaning.
//

import AppKit
import Metrics
import SemanticModel

/// The presentation time zone for sample times read aloud and in readouts: the client's current
/// offset from UTC, as fixed for the view's lifetime (tests pin it).
enum MetricsPresentationClock {
    static func currentUTCOffsetSeconds() -> Int32 {
        Int32(TimeZone.current.secondsFromGMT())
    }
}

/// One A2 accessibility element (an axis or a series) of a native metrics view.
@MainActor
public final class MetricsAccessibilityElement: NSAccessibilityElement {
    public let identifier: String

    init(identifier: String, label: String, value: String, parent: NSView) {
        self.identifier = identifier
        super.init()
        setAccessibilityRole(.staticText)
        setAccessibilityLabel(label)
        setAccessibilityValue(value)
        setAccessibilityParent(parent)
        setAccessibilityIdentifier(identifier)
    }
}

/// How one series is drawn: a palette colour, solid for the first twelve series and dashed after,
/// so colour is never the only channel. The trace, its legend swatch and its readout swatch all
/// use the same style (local presentation; spec 5.4 leaves colour to the client).
public struct MetricsSeriesStyle: Equatable, Sendable {
    public let colorIndex: Int
    public let dashed: Bool

    static let colorNames = [
        "blue", "orange", "green", "pink", "purple", "teal",
        "brown", "indigo", "red", "mint", "cyan", "yellow",
    ]

    public static func forSeries(at index: Int) -> MetricsSeriesStyle {
        MetricsSeriesStyle(
            colorIndex: index % colorNames.count,
            dashed: index >= colorNames.count
        )
    }

    @MainActor public var color: NSColor { MetricsGraphView.palette[colorIndex] }
    public var dashPattern: [CGFloat]? { dashed ? [4, 2] : nil }

    /// Strokes a short sample of the trace style ending at `rect`'s right edge.
    @MainActor func drawSwatch(in rect: NSRect) {
        let path = NSBezierPath()
        path.lineWidth = 2
        if let dashPattern { path.setLineDash(dashPattern, count: dashPattern.count, phase: 0) }
        path.move(to: NSPoint(x: rect.minX, y: rect.midY))
        path.line(to: NSPoint(x: rect.maxX, y: rect.midY))
        color.setStroke()
        path.stroke()
    }
}

/// One legend item of a native graph: a series' style swatch and its label, laid out locally.
public struct MetricsLegendEntry: Equatable, Sendable {
    public let seriesIndex: Int
    /// The series label (A2 wording), and the text drawn: that label, marked `(right)` when the
    /// series is on the secondary axis, truncated with `…` to fit.
    public let fullLabel: String
    public let shownLabel: String
    public let style: MetricsSeriesStyle
    public let axis: MetricsSeriesAxis
    public let rect: NSRect
}

/// The legend band above the plot. It holds at most `maxRows` rows (about a third of the view's
/// height); series that do not fit are counted in `hiddenCount` and named by a `+N more` item.
/// It is drawn only: the series' A2 elements already carry the same labels, so the legend adds no
/// accessibility elements and nothing is announced twice.
public struct MetricsLegendLayout: Equatable, Sendable {
    public var entries: [MetricsLegendEntry] = []
    public var hiddenCount = 0
    public var moreRect: NSRect?
    public var height: CGFloat = 0
}

/// How a graph is drawn (PX-073-G15): the full chart, or the plain line a card holds.
public enum MetricsGraphPresentation: Equatable, Sendable {
    case full
    case plain
}

/// One entry of a plain graph's headline row: a series' colour key, its short label and its
/// newest value (a gap's word while the newest item is a gap).
public struct MetricsPlainLegendEntry: Equatable, Sendable {
    public let seriesIndex: Int
    public let label: String
    /// The label as drawn: cut with `…`, or empty, where the graph is too narrow for all of it
    /// beside the value.
    public let shownLabel: String
    /// Empty where the entry has room for its label alone.
    public let value: String
    /// Where the value is drawn; it ends inside `rect`.
    public let valueX: CGFloat
    public let style: MetricsSeriesStyle
    /// The line the entry is on (0 is the first).
    public let row: Int
    public let rect: NSRect
}

/// The headline row of a plain graph with several series: one line when the entries fit, two
/// when they do not. Empty for one series and when the graph is too short to hold it. Each entry
/// has room for the widest text its unit can have, so neither the lines nor an entry's place
/// depends on the figures shown (PX-073-G20). Entries that two lines cannot hold so share them in
/// equal columns, their labels cut in the middle, and without their values where the columns are
/// too narrow for both: every line of the plot has its key for as long as a key fits. A value is
/// never cut.
public struct MetricsPlainLegendLayout: Equatable, Sendable {
    public var entries: [MetricsPlainLegendEntry] = []
    public var rows = 0
    public var height: CGFloat = 0
}

/// One line of a name and a figure, as a compact graph and a gauge draw it (PX-073-G19): where
/// the two do not fit the name is cut with `…`, then left out; the figure keeps its unit and its
/// qualifier (`12.5% (stale)`). A view narrower than the figure alone draws it in smaller type,
/// whole, and one too narrow even for that says `…`: that there is a figure it cannot show.
struct MetricsFigureLine {
    let text: String
    let attributes: [NSAttributedString.Key: Any]
    /// The smallest type a figure is drawn in.
    static let leastPointSize: CGFloat = 7

    init(name: String, figure: String, width: CGFloat, attributes: [NSAttributedString.Key: Any]) {
        func fits(_ text: String) -> Bool { Self.width(text, attributes) <= width }
        let whole = "\(name) \(figure)"
        var (text, drawn) = (figure, attributes)
        if fits(whole) {
            text = whole
        } else if fits(figure) {
            var characters = Array(name)
            while characters.count > 1 {
                characters.removeLast()
                let line = "\(String(characters))\u{2026} \(figure)"
                if fits(line) { text = line; break }
            }
        } else if let font = attributes[.font] as? NSFont {
            var size = font.pointSize
            repeat {
                size -= 0.5
                drawn[.font] = NSFont(descriptor: font.fontDescriptor, size: size) ?? font
            } while size > Self.leastPointSize && Self.width(figure, drawn) > width
            if Self.width(figure, drawn) > width { text = "\u{2026}" }
        }
        self.text = text
        self.attributes = drawn
    }

    var width: CGFloat { Self.width(text, attributes) }

    private static func width(_ text: String, _ attributes: [NSAttributedString.Key: Any]) -> CGFloat {
        (text as NSString).size(withAttributes: attributes).width
    }

    func draw(at point: NSPoint) { (text as NSString).draw(at: point, withAttributes: attributes) }
}

/// The words at the two ends of a graph's time axis.
public struct MetricsTimeAxisLabels: Equatable, Sendable {
    /// The window's length: `15 min ago`.
    public let left: String
    /// `now`, or the newest item's time in UTC (`08:00:04 UTC`) when the graph is not current.
    public let right: String
}

/// The stated scale of a plain graph: the value of its top line on each value axis, or `nil`
/// where it is not stated (PX-073-G19).
public struct MetricsScaleLabels: Equatable, Sendable {
    public var primary: String?
    public var secondary: String?
}

/// The wording of a graph's time axis (PX-073-G15): never a local clock without its zone.
public enum MetricsTimeAxis {
    /// A window length in the largest unit that states it exactly: `45 s ago`, `15 min ago`,
    /// `2 h ago`.
    public static func windowLabel(milliseconds: UInt64) -> String {
        let seconds = milliseconds / 1000
        if seconds >= 3600, seconds % 3600 == 0 { return "\(seconds / 3600) h ago" }
        if seconds >= 60, seconds % 60 == 0 { return "\(seconds / 60) min ago" }
        return "\(seconds) s ago"
    }

    /// Whether the graph's right edge is the present: not when every series that has items
    /// ends in a `stale`, `paused` or `unavailable` gap, the profile's own words for a feed that
    /// stopped or states nothing: an ongoing gap is not repeated (T4), so the newest offset is
    /// when it began.
    public static func isCurrent(_ snapshot: MetricsGraphSnapshot) -> Bool {
        let newest = snapshot.series.compactMap(\.samples.last)
        guard !newest.isEmpty else { return true }
        return !newest.allSatisfy { sample in
            if case .gap(_, let reason) = sample { return [.stale, .paused, .unavailable].contains(reason) }
            return false
        }
    }

    public static func labels(for snapshot: MetricsGraphSnapshot) -> MetricsTimeAxisLabels {
        let left = windowLabel(milliseconds: snapshot.windowMs)
        guard !isCurrent(snapshot), let newest = snapshot.newestOffset else {
            return MetricsTimeAxisLabels(left: left, right: "now")
        }
        let clock = MetricsFormat.sampleClock(
            epochUnixMs: snapshot.epochUnixMs, offset: Int64(clamping: newest), utcOffsetSeconds: 0
        ) ?? MetricsFormat.unknownClock
        return MetricsTimeAxisLabels(left: left, right: "\(clock) UTC")
    }

    /// A series' newest item as its legend shows it: the value in its unit, a gap's word.
    public static func newestText(_ series: MetricsSeriesSnapshot) -> String {
        switch series.samples.last {
        case .value(_, let value)?: MetricsFormat.value(value, unit: series.unit)
        case .gap(_, let reason)?: reason.word
        case nil: noSamples
        }
    }

    static let noSamples = "no samples"
}

/// The native `SeriesGraph`.
@MainActor
public final class MetricsGraphView: NSView {
    /// Below these sizes the graph shows each series' newest value as text (compact mode).
    public static let compactWidth: CGFloat = 160
    public static let compactHeight: CGFloat = 64
    /// A plain graph draws its plot from this height up, and is never asked to be shorter than
    /// `plainLeastHeight`, which is that plot and the scale over it; the full chart's least height is `fullLeastHeight`.
    public static let plainPlotHeight: CGFloat = 24
    public static let plainLeastHeight: CGFloat = plainPlotHeight + plainScaleHeight
    public static let fullLeastHeight: CGFloat = 48
    static let palette: [NSColor] = [
        SemanticPalette.seriesFirst, SemanticPalette.seriesSecond, .systemGreen, .systemPink, .systemPurple, .systemTeal,
        .systemBrown, .systemIndigo, .systemRed, .systemMint, .systemCyan, .systemYellow,
    ]
    static let leftMargin: CGFloat = 52
    static let bottomMargin: CGFloat = 18
    static let topMargin: CGFloat = 6
    static let rightMargin: CGFloat = 8
    /// Right margin when a secondary axis puts its tick labels on the right edge.
    static let secondaryAxisMargin: CGFloat = 52
    static let legendRowHeight: CGFloat = 14
    static let legendSwatchWidth: CGFloat = 16
    static let legendSpacing: CGFloat = 10
    static let legendMaxLabelWidth: CGFloat = 140
    static let legendAttributes: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: 10),
        .foregroundColor: SemanticPalette.secondaryText,
    ]
    /// A plain graph's headline row: the label small and secondary, the value emphasised.
    static let plainLabelAttributes: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: 11),
        .foregroundColor: SemanticPalette.secondaryText,
    ]
    static let plainValueAttributes: [NSAttributedString.Key: Any] = [
        .font: NSFont.monospacedDigitSystemFont(ofSize: 15, weight: .semibold),
        .foregroundColor: NSColor.labelColor,
    ]
    static let plainLegendRowHeight: CGFloat = 20
    static let plainLegendKeyWidth: CGFloat = 10
    static let plainLegendSpacing: CGFloat = 16
    /// The least of a label an entry that shares its line in columns keeps: a few letters.
    static let plainLeastLabelWidth: CGFloat = 40
    static let plainTimeAxisHeight: CGFloat = 14
    /// The band over a plain plot's top line that states its value.
    static let plainScaleHeight: CGFloat = 13
    /// The least room between the words at the two ends of the time axis.
    static let timeAxisLeastGap: CGFloat = 8
    static let timeAxisAttributes: [NSAttributedString.Key: Any] = [
        .font: NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .regular),
        .foregroundColor: SemanticPalette.secondaryText,
    ]

    /// How the graph is drawn: the full chart, or plain inside an emphasized or de-emphasized
    /// group. Set by `LayoutRenderer` from the committed tree; changing it redraws the same view.
    public var presentation: MetricsGraphPresentation = .full {
        didSet {
            guard presentation != oldValue else { return }
            leastHeightConstraint.constant = presentation == .plain ? Self.plainLeastHeight : Self.fullLeastHeight
            refreshIntrinsicLegendHeight()
            rebuildAccessibilityElements()
            placeCrosshair()
            needsDisplay = true
        }
    }

    /// Whether the graph is a part of a larger figure, which states its scale and its time axis
    /// (see the file header). Set by `LayoutRenderer` with `presentation`.
    public var isPart = false {
        didSet {
            guard isPart != oldValue else { return }
            if !isPart { axisEnd = nil }
            placeCrosshair()
            needsDisplay = true
        }
    }
    /// Where the time axis of the figure ends that the graph is a part of, in place of its own
    /// newest item. Set by `LayoutRenderer` after every commit.
    public var axisEnd: UInt64? {
        didSet {
            guard axisEnd != oldValue else { return }
            let before = oldValue ?? snapshot?.newestOffset
            guard before != newestOffset else { return }
            // A graph that has just come into the figure is where the others are at once.
            advance(from: oldValue == nil ? nil : animation?.shown ?? before)
            placeCrosshair()
            needsDisplay = true
        }
    }
    /// The time axis of the figure the graph is a part of, where its motion ends.
    var figureBounds: ClosedRange<Int64>? {
        guard isPart, let snapshot else { return nil }
        let edges = MetricsPlotLayout.edges(of: snapshot, axisEnd: axisEnd)
        return edges.left...edges.right
    }
    /// Where the time axis ends.
    private var newestOffset: UInt64? { axisEnd ?? snapshot?.newestOffset }

    /// The graph's least height for its presentation; `ControlFactory` activates it at mount.
    public private(set) lazy var leastHeightConstraint: NSLayoutConstraint =
        heightAnchor.constraint(greaterThanOrEqualToConstant: Self.fullLeastHeight)

    public private(set) var snapshot: MetricsGraphSnapshot?
    /// Presentation offset from UTC for sample times (local; never sent).
    public var utcOffsetSeconds: Int32 = MetricsPresentationClock.currentUTCOffsetSeconds()
    /// Whether to replace motion with jumps; the system setting unless a test pins it (§22.8).
    public var reduceMotionProvider: () -> Bool = {
        NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
    }
    /// Local redraw cadence of the scroll animation, in frames per second (§12.2: the renderer
    /// paces drawing; the server has no cadence concept).
    public var displayCadenceHz: Double = 60 {
        didSet { if animation != nil { startTimer() } }
    }
    public var scrollAnimationDuration: TimeInterval = 0.25
    /// Monotonic local clock (seconds); injectable for deterministic animation tests.
    public var clock: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }

    public private(set) var drawCount = 0
    public private(set) var animationFrameCount = 0
    public private(set) var lastLayout: MetricsPlotLayout?
    /// How often the whole plot was laid out; a reading never is a reason to, shown or not.
    public private(set) var plotLayoutCount = 0
    public private(set) var crosshairOffset: Int64?
    /// What the readout beside the crosshair says; `nil` without a crosshair.
    public private(set) var readout: MetricsReadout?
    /// Where the crosshair's line stands over the plot, or `nil` when there is none.
    public private(set) var lastCrosshairX: CGFloat?
    private let crosshair = MetricsCrosshairView()
    /// What shows the graph's reading and decides when it has one; `nil`: the application's own.
    public var readoutPanel: MetricsReadoutPanel? {
        didSet { if let window { panel.follow(window) } }
    }
    var panel: MetricsReadoutPanel { readoutPanel ?? .shared }
    /// Counts the replica states shown, for the panel to know when to read again.
    private(set) var snapshotVersion = 0
    /// Where the pointer's line stands; `nil` for a sample's, whose place is the plot's own.
    private var pointerX: CGFloat?
    /// The legend, tick labels and trace styles of the last full draw (local presentation).
    public private(set) var lastLegend: MetricsLegendLayout?
    public private(set) var lastTickLabels: (primary: [String], secondary: [String]) = ([], [])
    public private(set) var lastTraceStyles: [MetricsSeriesStyle] = []
    /// What the last draw put at the ends of the time axis (an empty left end where only the
    /// right one had room), or `nil` when it drew none.
    public private(set) var lastTimeAxisLabels: MetricsTimeAxisLabels?
    /// The scale the last plain draw stated over its top line, or `nil` when it drew none.
    public private(set) var lastScaleLabels: MetricsScaleLabels?
    /// The headline row, the guide lines and the area fills of the last plain draw.
    public private(set) var lastPlainLegend: MetricsPlainLegendLayout?
    public private(set) var lastGuideCount = 0
    public private(set) var lastAreaFillCount = 0
    /// `shown`: the right edge of the last frame.
    private var animation: (from: UInt64, to: UInt64, start: TimeInterval, shown: UInt64)?
    /// Newer samples that follow the last ones sooner than this jump to their place. A reconnect's
    /// replay brings seconds of history in milliseconds: scrolling each in would redraw the whole
    /// graph in every frame for states nobody can follow (PX-073-G18; §12.2).
    static let leastScrollInterval: TimeInterval = 0.1
    /// Newer samples that move the plot by less than this many points jump to their place too: a
    /// second of a quarter of an hour is a third of a point in a small graph, a movement nobody
    /// sees, and every frame of it draws the whole plot again (PX-073-G20).
    public var leastScrollDistance: CGFloat = 2
    private var lastAdvance: TimeInterval = -.infinity
    private(set) var timer: Timer?
    private var elements: [MetricsAccessibilityElement] = []

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        // Stretched by its container from its natural height, a Split's pane included, whose fill
        // is weaker than an ordinary view's hugging (PX-073-G20; `SplitPaneView.fillPriority`).
        setContentHuggingPriority(SplitPaneView.flexibleHuggingPriority, for: .horizontal)
        setContentHuggingPriority(SplitPaneView.flexibleHuggingPriority, for: .vertical)
        // The natural height yields before a window refuses to get shorter (PX-073-G16): below
        // the priority AppKit holds a window's size at (500), so in a short window a graph gives
        // its height to what must keep its own (a table's rows) down to the mount's least
        // height, where it draws its compact form.
        setContentCompressionResistancePriority(Self.heightCompressionPriority, for: .vertical)
        crosshair.isHidden = true
        addSubview(crosshair)
        // `.inVisibleRect`: AppKit keeps the area at what is seen of the graph.
        addTrackingArea(NSTrackingArea(
            rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect],
            owner: self, userInfo: nil
        ))
    }

    /// Vertical compression resistance of a graph: below `windowSizeStayPut`.
    static let heightCompressionPriority = NSLayoutConstraint.Priority(rawValue: 480)

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    public override var isFlipped: Bool { false }
    /// Focusable by a click and by the accessibility focus API, but not a Tab stop (see the
    /// file header).
    public override var acceptsFirstResponder: Bool { true }
    public override var canBecomeKeyView: Bool { false }
    /// The natural height, and above a plain graph of several series the height of one headline
    /// row: the key that names them is part of the figure, not taken out of its plot. It follows
    /// the number of series only, never a figure's width, so a refreshing value moves nothing.
    public override var intrinsicContentSize: NSSize {
        NSSize(width: NSView.noIntrinsicMetric, height: naturalHeight + intrinsicLegendHeight)
    }
    private var intrinsicLegendHeight: CGFloat = 0

    private func refreshIntrinsicLegendHeight() {
        let keyed = presentation == .plain && (snapshot?.series.count ?? 0) > 1
        let height = keyed ? Self.plainLegendRowHeight + 2 : 0
        guard height != intrinsicLegendHeight else { return }
        intrinsicLegendHeight = height
        invalidateIntrinsicContentSize()
    }

    /// The natural heights: the full chart with its axis labels and legend; a plain graph in an
    /// emphasized group (a card's figure); a plain graph in a de-emphasized group (a secondary
    /// figure, as in an inspector). A graph is stretched or squeezed from there by its container,
    /// never below its least height.
    public static let fullHeight: CGFloat = 140
    public static let emphasizedPlainHeight: CGFloat = 110
    public static let deEmphasizedPlainHeight: CGFloat = 77
    /// Of a part of a larger figure: several of them stand over one another.
    public static let partHeight: CGFloat = 62
    /// The height the graph takes when nothing gives it another; set by `LayoutRenderer` with
    /// `presentation`.
    public var naturalHeight: CGFloat = MetricsGraphView.fullHeight {
        didSet {
            guard naturalHeight != oldValue else { return }
            invalidateIntrinsicContentSize()
        }
    }

    public override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        super.mouseDown(with: event)
    }

    /// Accessibility focus is keyboard focus: VoiceOver and Full Keyboard Access reach the graph
    /// through it although Tab does not.
    public override func isAccessibilityFocused() -> Bool {
        window?.firstResponder === self
    }

    public override func setAccessibilityFocused(_ accessibilityFocused: Bool) {
        if accessibilityFocused {
            window?.makeFirstResponder(self)
        } else if window?.firstResponder === self {
            window?.makeFirstResponder(nil)
        }
    }

    /// Compact numeric mode, chosen locally from the view's size. It replaces the full chart's
    /// plot below `compactWidth` or `compactHeight`; a plain graph keeps its lines down to
    /// `plainPlotHeight`.
    public var isCompact: Bool {
        switch presentation {
        case .full: bounds.width < Self.compactWidth || bounds.height < Self.compactHeight
        case .plain: bounds.height < Self.plainPlotHeight
        }
    }

    /// The words at the ends of the time axis for the replica state shown.
    public var timeAxisLabels: MetricsTimeAxisLabels? {
        snapshot.map(MetricsTimeAxis.labels(for:))
    }

    /// The right edge currently drawn: the newest offset, or trailing it during a scroll
    /// animation. It moves on with each frame of the animation (`animationTick`) and not between
    /// two, whatever reads it: a reading that changed by itself would ask for the next turn of the
    /// run loop, and so for the next reading, without end.
    public var displayedRightOffset: UInt64? {
        guard let newest = newestOffset else { return nil }
        return Swift.min(newest, animation?.shown ?? newest)
    }

    public var isAnimating: Bool { animation != nil }

    /// Shows a new replica state. Called after every commit that touches the graph's node or models.
    public func update(snapshot: MetricsGraphSnapshot?) {
        let shownRight = displayedRightOffset
        // The first sample of an empty graph counts too; what a graph is mounted with does not.
        let (wasShown, before) = (self.snapshot != nil, newestOffset)
        self.snapshot = snapshot
        snapshotVersion += 1
        plainLegend = nil
        fullLegend = nil
        refreshIntrinsicLegendHeight()
        advance(from: shownRight, isNewer: wasShown && newestOffset != nil && newestOffset != before)
        setAccessibilityLabel(snapshot?.label)
        setAccessibilityValue(snapshot?.summary)
        rebuildAccessibilityElements()
        placeCrosshair()
        needsDisplay = true
    }

    /// Whether anybody can see the graph move: it is shown, a part of it at least is in sight, and
    /// it has something to draw.
    private var isSeen: Bool {
        isShown && visibleRect.intersects(bounds) && snapshot?.series.contains { !$0.samples.isEmpty } == true
    }

    /// Moves the right edge on from `shownRight` to the newest offset: in a scroll, or at once.
    private func advance(from shownRight: UInt64?, isNewer: Bool = true) {
        if let animation, animation.to == newestOffset, !reduceMotionProvider() {
            // No newer sample: the motion goes on to where it was going, at its own pace. Commits
            // that come faster than its frames would otherwise begin it again and again.
            return
        }
        let now = clock()
        let catchesUp = isNewer && now - lastAdvance < Self.leastScrollInterval
        if isNewer { lastAdvance = now }
        if let from = shownRight, let to = newestOffset, to > from,
           !reduceMotionProvider(), scrollAnimationDuration > 0, !catchesUp, scrollDistance(to - from) >= leastScrollDistance, isSeen {
            animation = (from: from, to: to, start: now, shown: from)
            startTimer()
        } else {
            finishMotion()
        }
    }

    /// How far the plot moves when its right edge moves on by `milliseconds`.
    private func scrollDistance(_ milliseconds: UInt64) -> CGFloat {
        guard let snapshot, snapshot.windowMs > 0 else { return 0 }
        return CGFloat(Double(milliseconds) / Double(snapshot.windowMs)) * plotRect.width
    }

    private func startTimer() {
        timer?.invalidate()
        let interval = 1 / Swift.max(1, displayCadenceHz)
        timer = Timer.scheduledTimer(withTimeInterval: interval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.animationTick() }
        }
    }

    private func stopTimer() {
        timer?.invalidate()
        timer = nil
    }

    /// The plot stands at its newest sample.
    private func finishMotion() {
        animation = nil
        stopTimer()
    }

    /// One local animation frame. Public so tests can step frames without waiting on a run loop.
    public func animationTick() {
        guard let animation else {
            stopTimer()
            return
        }
        animationFrameCount += 1
        let progress = (clock() - animation.start) / scrollAnimationDuration
        if progress >= 1 {
            finishMotion()
        } else {
            self.animation?.shown = animation.from + UInt64(Double(animation.to - animation.from) * Swift.max(0, progress))
        }
        placeCrosshair()
        needsDisplay = true
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if let window { return panel.follow(window) }
        // Nobody sees the rest of a motion out of a window, and the graph may come back into one
        // with no newer sample to follow (a container laid out anew).
        standStill()
    }

    public override func viewDidHide() {
        super.viewDidHide()
        standStill()
    }

    private func standStill() {
        guard isAnimating else { return }
        finishMotion()
        placeCrosshair()
        needsDisplay = true
    }

    /// The plot rectangle inside the view: axes and labels sit around it, the legend above it, and
    /// a secondary axis's tick labels to its right.
    public var plotRect: NSRect {
        if presentation == .plain {
            // Edge to edge: under the headline row and the scale, over the time axis when there
            // is room.
            let legend = plainLegendLayout().height
            let axis = plainShowsTimeAxis ? Self.plainTimeAxisHeight : 0
            let scale = plainShowsScale ? Self.plainScaleHeight : 1
            return NSRect(x: 0, y: axis, width: bounds.width, height: Swift.max(0, bounds.height - axis - legend - scale))
        }
        let right = snapshot?.secondaryAxis == nil ? Self.rightMargin : Self.secondaryAxisMargin
        return NSRect(
            x: Self.leftMargin,
            y: Self.bottomMargin,
            width: Swift.max(0, bounds.width - Self.leftMargin - right),
            height: Swift.max(0, bounds.height - Self.bottomMargin - Self.topMargin - legendLayout().height)
        )
    }

    /// Lays the legend out for the current size: rows of swatch + label above the plot, wrapping
    /// at the view's width, at most a third of its height; overflow becomes a `+N more` item.
    public func legendLayout() -> MetricsLegendLayout {
        if let fullLegend, fullLegend.size == bounds.size, fullLegend.presentation == presentation { return fullLegend.layout }
        let layout = makeLegendLayout()
        fullLegend = (bounds.size, presentation, layout)
        return layout
    }

    /// The last legend and what it was laid out for: a drawing asks for it three times and every
    /// reading once, and each layout measures, and cuts, every label.
    private var fullLegend: (size: NSSize, presentation: MetricsGraphPresentation, layout: MetricsLegendLayout)?
    /// How often a legend was laid out, its words measured.
    private(set) var legendLayoutCount = 0

    private func makeLegendLayout() -> MetricsLegendLayout {
        legendLayoutCount += 1
        guard let snapshot, !snapshot.series.isEmpty, !isCompact, presentation == .full else {
            return MetricsLegendLayout()
        }
        let attributes = Self.legendAttributes
        let minX: CGFloat = 4
        let maxX = bounds.width - 4
        let maxRows = Swift.max(1, Int((bounds.height / 3) / Self.legendRowHeight))
        func width(_ text: String) -> CGFloat { (text as NSString).size(withAttributes: attributes).width }
        func truncated(_ text: String) -> String {
            guard width(text) > Self.legendMaxLabelWidth else { return text }
            var characters = Array(text)
            while !characters.isEmpty, width(String(characters) + "\u{2026}") > Self.legendMaxLabelWidth {
                characters.removeLast()
            }
            return String(characters) + "\u{2026}"
        }
        func rowY(_ row: Int) -> CGFloat {
            bounds.maxY - Self.topMargin - CGFloat(row + 1) * Self.legendRowHeight
        }
        let marksAxes = snapshot.secondaryAxis != nil
        var entries: [MetricsLegendEntry] = []
        var row = 0
        var x = minX
        for (index, series) in snapshot.series.enumerated() {
            let full = MetricsAccessibility.seriesLabel(series)
            let marked = marksAxes && series.axis == .secondary ? "\(full) (right)" : full
            let shown = truncated(marked)
            let itemWidth = Self.legendSwatchWidth + 4 + width(shown)
            if x > minX, x + itemWidth > maxX {
                row += 1
                x = minX
            }
            if row >= maxRows { break }
            entries.append(MetricsLegendEntry(
                seriesIndex: index,
                fullLabel: full,
                shownLabel: shown,
                style: MetricsSeriesStyle.forSeries(at: index),
                axis: series.axis,
                rect: NSRect(x: x, y: rowY(row), width: Swift.min(itemWidth, maxX - x), height: Self.legendRowHeight)
            ))
            x += itemWidth + Self.legendSpacing
        }
        var layout = MetricsLegendLayout()
        var hidden = snapshot.series.count - entries.count
        if hidden > 0 {
            // Make room for the overflow item on the last row.
            while true {
                let text = "+\(hidden) more"
                let last = entries.last
                let start = last.map { $0.rect.maxX + Self.legendSpacing } ?? minX
                let lastRow = last.map { Int((((bounds.maxY - Self.topMargin) - $0.rect.maxY) / Self.legendRowHeight).rounded()) } ?? 0
                if start + width(text) <= maxX || entries.isEmpty {
                    layout.moreRect = NSRect(
                        x: start, y: rowY(lastRow), width: Swift.min(width(text), maxX - start), height: Self.legendRowHeight
                    )
                    break
                }
                entries.removeLast()
                hidden += 1
            }
        }
        layout.entries = entries
        layout.hiddenCount = hidden
        let rows = (entries.map { Int((((bounds.maxY - Self.topMargin) - $0.rect.maxY) / Self.legendRowHeight).rounded()) }.max() ?? 0) + 1
        layout.height = CGFloat(rows) * Self.legendRowHeight + 2
        return layout
    }

    /// Whether a plain graph has room for its time axis under a plot of a useful height (and its
    /// scale over it, which has the first claim).
    private var plainShowsTimeAxis: Bool {
        !isPart && bounds.height - plainLegendLayout().height >= Self.plainPlotHeight + 2 * Self.plainTimeAxisHeight
    }

    /// Whether a plain graph has room to state its scale over a plot of a useful height.
    private var plainShowsScale: Bool {
        !isPart && bounds.height - plainLegendLayout().height >= Self.plainLeastHeight
    }

    /// What a plain graph states over its top line: the value drawn there on each axis. An
    /// auto-scaled axis that shows no value yet has no scale to state.
    func scaleLabels(_ layout: MetricsPlotLayout) -> MetricsScaleLabels {
        func text(_ axis: MetricsSeriesAxis, _ spec: MetricsAxis?, _ range: MetricsAxisRange?) -> String? {
            guard let spec, let range else { return nil }
            let drawn = layout.series.contains { $0.axis == axis && !$0.segments.isEmpty }
            guard spec.intent == .share || drawn else { return nil }
            return Self.scaleText(Self.plainValueRange(range, axis: spec).upperBound, unit: spec.unit)
        }
        return MetricsScaleLabels(
            primary: text(.primary, snapshot?.primaryAxis, layout.primaryRange),
            secondary: text(.secondary, snapshot?.secondaryAxis, layout.secondaryRange)
        )
    }

    /// A scale's figure in the words of `MetricsFormat`, without a decimal that says nothing:
    /// `100%`, `5 MiB/s`, `7.4 GiB`.
    static func scaleText(_ value: Double, unit: MetricsUnit) -> String {
        let text = MetricsFormat.value(value, unit: unit)
        guard let decimal = text.range(of: ".0") else { return text }
        return text.replacingCharacters(in: decimal, with: "")
    }

    /// The headline row of a plain graph with several series, for the current size: the entries
    /// side by side on one line, on a second only when they do not fit. One series has none (its
    /// figure is a Text beside the graph), and neither has a graph too short to keep its plot.
    public func plainLegendLayout() -> MetricsPlainLegendLayout {
        if let plainLegend, plainLegend.size == bounds.size, plainLegend.presentation == presentation {
            return plainLegend.layout
        }
        let layout = makePlainLegendLayout()
        plainLegend = (bounds.size, presentation, layout)
        return layout
    }

    /// The last headline row and what it was laid out for: one drawing asks for it six times, and
    /// each layout measures every string.
    private var plainLegend: (size: NSSize, presentation: MetricsGraphPresentation, layout: MetricsPlainLegendLayout)?

    private static func textWidth(_ text: String, _ attributes: [NSAttributedString.Key: Any]) -> CGFloat {
        ceil((text as NSString).size(withAttributes: attributes).width)
    }

    /// The room an entry of the headline row keeps for its value: that of the widest figure of
    /// its unit and of every word a gap has.
    private func plainValueRoom(_ series: MetricsSeriesSnapshot) -> CGFloat {
        let axis = series.axis == .secondary ? snapshot?.secondaryAxis : snapshot?.primaryAxis
        let top = axis?.intent == .share ? axis?.rangeMax : nil
        let key = "\(series.unit.rawValue) \(top.map { "\($0)" } ?? "")"
        if let known = Self.plainValueRooms[key] { return known }
        let words = MetricsFormat.widestValues(unit: series.unit, rangeMax: top)
            + GapReason.allCases.map(\.word) + [MetricsTimeAxis.noSamples]
        let width = words.map { Self.textWidth($0, Self.plainValueAttributes) }.max() ?? 0
        if Self.plainValueRooms.count >= 64 { Self.plainValueRooms = [:] }
        Self.plainValueRooms[key] = width
        return width
    }
    private static var plainValueRooms: [String: CGFloat] = [:]

    /// `label` cut in its middle to `room`: names that differ at their ends, as those with a
    /// number behind them do, stay apart.
    private static func cutLabel(_ label: String, to room: CGFloat) -> String {
        guard textWidth(label, plainLabelAttributes) > room else { return label }
        let characters = Array(label)
        for tail in [5, 3, 0] where tail * 2 < characters.count {
            var head = characters.count - tail - 1
            while head > 0 {
                let cut = String(characters[..<head]) + "\u{2026}" + String(characters.suffix(tail))
                if textWidth(cut, plainLabelAttributes) <= room { return cut }
                head -= 1
            }
        }
        return ""
    }

    private func makePlainLegendLayout() -> MetricsPlainLegendLayout {
        legendLayoutCount += 1
        guard presentation == .plain, let snapshot, snapshot.series.count > 1, !isCompact else {
            return MetricsPlainLegendLayout()
        }
        let keyWidth = Self.plainLegendKeyWidth + 4
        /// What one entry asks for: its value, the room that keeps, and the label beside it.
        @MainActor struct Item {
            let index: Int
            let series: MetricsSeriesSnapshot
            var value: String
            var valueRoom: CGFloat
            var shown: String
            var labelWidth: CGFloat { shown.isEmpty ? 0 : MetricsGraphView.textWidth(shown, MetricsGraphView.plainLabelAttributes) + 5 }
        }
        var items = snapshot.series.enumerated().compactMap { index, series -> Item? in
            let value = MetricsTimeAxis.newestText(series)
            let width = Self.textWidth(value, Self.plainValueAttributes)
            guard keyWidth + width <= bounds.width else { return nil }
            return Item(index: index, series: series, value: value, valueRoom: Swift.max(width, plainValueRoom(series)), shown: series.label)
        }
        /// The entries of each line, side by side.
        var lines: [[Item]] = [[]]
        var x: CGFloat = 0
        for item in items {
            let width = keyWidth + item.labelWidth + item.valueRoom
            if x > 0, x + width > bounds.width {
                lines.append([])
                x = 0
            }
            lines[lines.count - 1].append(item)
            x += width + Self.plainLegendSpacing
        }
        var column: CGFloat?
        if lines.count > 2 {
            // Two lines at most: equal columns, as many as every entry needs.
            let perLine = (items.count + 1) / 2
            let width = ((bounds.width + Self.plainLegendSpacing) / CGFloat(perLine) - Self.plainLegendSpacing).rounded(.down)
            let beside = items.allSatisfy { width - keyWidth - $0.valueRoom - 5 >= Self.plainLeastLabelWidth }
            if width - keyWidth >= Self.plainLeastLabelWidth {
                for index in items.indices {
                    if !beside { (items[index].value, items[index].valueRoom) = ("", 0) }
                    items[index].shown = Self.cutLabel(items[index].series.label, to: width - keyWidth - items[index].valueRoom - 5)
                }
                lines = [Array(items.prefix(perLine)), Array(items.dropFirst(perLine))]
                column = width + Self.plainLegendSpacing
            }
        }
        if column == nil {
            // An entry too wide for a line has one alone: there its label gives way to its value.
            for (row, line) in lines.enumerated() where line.count == 1 && keyWidth + line[0].labelWidth + line[0].valueRoom > bounds.width {
                let value = Self.textWidth(line[0].value, Self.plainValueAttributes)
                lines[row][0].shown = Self.cutLabel(line[0].series.label, to: bounds.width - keyWidth - value - 5)
            }
        }
        var entries: [MetricsPlainLegendEntry] = []
        // Where not even a key and a few letters fit each, a series on neither line is still
        // drawn and still read by its accessibility element.
        for (row, line) in lines.prefix(2).enumerated() {
            var x: CGFloat = 0
            for item in line {
                let width = keyWidth + item.labelWidth + Self.textWidth(item.value, Self.plainValueAttributes)
                entries.append(MetricsPlainLegendEntry(
                    seriesIndex: item.index,
                    label: item.series.label,
                    shownLabel: item.shown,
                    value: item.value,
                    valueX: x + keyWidth + item.labelWidth,
                    style: MetricsSeriesStyle.forSeries(at: item.index),
                    row: row,
                    rect: NSRect(
                        x: x, y: bounds.maxY - CGFloat(row + 1) * Self.plainLegendRowHeight,
                        width: width, height: Self.plainLegendRowHeight
                    )
                ))
                x += column ?? (keyWidth + item.labelWidth + item.valueRoom + Self.plainLegendSpacing)
            }
        }
        guard let last = entries.last else { return MetricsPlainLegendLayout() }
        let rows = last.row + 1
        let height = CGFloat(rows) * Self.plainLegendRowHeight + 2
        // The plot and its scale come first: a graph too short for all three keeps its lines and
        // says what they are drawn to, so that a little more height never takes the scale away.
        guard bounds.height - height >= Self.plainLeastHeight else { return MetricsPlainLegendLayout() }
        return MetricsPlainLegendLayout(entries: entries, rows: rows, height: height)
    }

    /// The tick labels of each value axis for `ticks` intervals: values evenly spaced over the
    /// axis's local range, formatted per spec 8.3 in that axis's unit.
    public func tickLabels(_ layout: MetricsPlotLayout, ticks: Int) -> (primary: [String], secondary: [String]) {
        guard let snapshot else { return ([], []) }
        func labels(_ range: MetricsAxisRange, _ unit: MetricsUnit) -> [String] {
            (0...ticks).map { tick in
                let fraction = Double(tick) / Double(ticks)
                return MetricsFormat.value(range.lower + fraction * (range.upper - range.lower), unit: unit)
            }
        }
        let primary = labels(layout.primaryRange, snapshot.primaryAxis.unit)
        guard let range = layout.secondaryRange, let axis = snapshot.secondaryAxis else { return (primary, []) }
        return (primary, labels(range, axis.unit))
    }

    /// The layout for the current size and right edge (pure; nothing is sent).
    public func currentLayout() -> MetricsPlotLayout? {
        guard let snapshot else { return nil }
        plotLayoutCount += 1
        let rect = plotRect
        return MetricsPlotLayout(
            graph: snapshot,
            width: Double(rect.width),
            height: Double(rect.height),
            rightOffset: displayedRightOffset,
            axisEnd: axisEnd
        )
    }

    /// How far above its largest shown value an auto-scaled axis of a plain graph reaches, at
    /// least: a tenth.
    static let plainHeadroom = 1.1
    /// The leading figures of a nice bound, per decade.
    static let niceSteps: [Double] = [1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10]

    /// The smallest nice number (a step of `niceSteps` times a power of ten) that is at least
    /// `value`; `value` itself when it is not positive and finite.
    static func niceBound(atLeast value: Double) -> Double {
        guard value > 0, value.isFinite else { return value }
        let magnitude = pow(10, floor(log10(value)))
        guard magnitude > 0, magnitude.isFinite else { return value }
        let leading = value / magnitude
        let step = niceSteps.first { $0 >= leading - 1e-9 } ?? 10
        return step * magnitude
    }

    /// The smallest bound of an auto-scaled axis that is at least `value`, nice in the unit it is
    /// stated in and stated exactly by `MetricsFormat`: bytes in binary steps and no smaller than
    /// 1 KiB, a count in whole numbers, every other unit in tenths, and none of them zero: a bound
    /// of zero would leave the trace at its own scale under a top line stated as nothing.
    static func niceBound(atLeast value: Double, unit: MetricsUnit) -> Double {
        guard value > 0, value.isFinite else { return value }
        switch unit {
        case .bytes, .bytesPerSecond:
            guard value > 1024 else { return 1024 }
            let scale = pow(1024, floor(log2(value) / 10))
            let bound = niceBound(atLeast: value / scale)
            return (bound >= 1000 ? 1024 : bound) * scale
        case .count:
            return Swift.max(1, ceil(niceBound(atLeast: value) - 1e-9))
        default:
            return Swift.max(0.1, ceil(niceBound(atLeast: value) * 10 - 1e-6) / 10)
        }
    }

    /// The values a plain graph draws between its plot's bottom and top edge for an axis whose
    /// layout range is `range` (PX-073-G15). A `share` axis declares its bounds and keeps them
    /// exactly. An auto-scaled axis (`zero_based`, `signed`), whose layout range ends at its
    /// largest shown value, gets headroom: a nice number at least `plainHeadroom` times that
    /// value, and the same below zero for a `signed` axis that shows negative values. The bound
    /// is nice so that it holds still while samples arrive under it, and can be stated.
    public static func plainValueRange(_ range: MetricsAxisRange, axis: MetricsAxis) -> ClosedRange<Double> {
        guard axis.intent != .share, range.upper > range.lower else {
            return range.lower...Swift.max(range.lower, range.upper)
        }
        let upper = range.upper > 0 ? niceBound(atLeast: range.upper * plainHeadroom, unit: axis.unit) : range.upper
        let lower = range.lower < 0 ? -niceBound(atLeast: -range.lower * plainHeadroom, unit: axis.unit) : range.lower
        return lower...upper
    }

    /// The values drawn at the plot's bottom and top edge for `axis` now: the layout's range for
    /// the full chart, `plainValueRange` for a plain graph. `nil` without a snapshot or for a
    /// secondary axis the graph does not have.
    public func drawnValueRange(for axis: MetricsSeriesAxis) -> ClosedRange<Double>? {
        guard let snapshot, let layout = currentLayout() else { return nil }
        let range: MetricsAxisRange
        let spec: MetricsAxis
        switch axis {
        case .primary:
            (range, spec) = (layout.primaryRange, snapshot.primaryAxis)
        case .secondary:
            guard let secondary = layout.secondaryRange, let secondarySpec = snapshot.secondaryAxis else { return nil }
            (range, spec) = (secondary, secondarySpec)
        }
        guard presentation == .plain else { return range.lower...Swift.max(range.lower, range.upper) }
        return Self.plainValueRange(range, axis: spec)
    }

    /// Maps a layout height (0 at the layout range's lower bound, `height` at its upper) to the
    /// height drawn for `drawn`: `offset + scale * y`.
    private static func verticalMap(
        from range: MetricsAxisRange, to drawn: ClosedRange<Double>, height: Double
    ) -> (offset: CGFloat, scale: CGFloat) {
        let span = drawn.upperBound - drawn.lowerBound
        guard span > 0, range.upper > range.lower else { return (0, 1) }
        return (
            CGFloat((range.lower - drawn.lowerBound) / span * height),
            CGFloat((range.upper - range.lower) / span)
        )
    }

    public override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        rebuildAccessibilityElements()
        placeCrosshair()
    }

    public override func draw(_ dirtyRect: NSRect) {
        drawCount += 1
        lastTimeAxisLabels = nil
        lastPlainLegend = nil
        lastScaleLabels = nil
        lastGuideCount = 0
        lastAreaFillCount = 0
        // The full chart has a background of its own; a plain graph shows what it sits on.
        if presentation == .full {
            NSColor.controlBackgroundColor.setFill()
            bounds.fill()
        }
        guard let snapshot else { return }
        if isCompact {
            lastLayout = nil
            drawCompact(snapshot)
            return
        }
        guard let layout = currentLayout() else { return }
        lastLayout = layout
        let rect = plotRect
        switch presentation {
        case .full:
            drawAxes(layout, snapshot: snapshot, in: rect)
            drawLegend()
        case .plain:
            drawPlainChrome(layout, snapshot: snapshot, in: rect)
        }
        // One series in a plain graph: a soft fill under its line.
        let fillsArea = presentation == .plain && layout.series.count == 1
        // A plain graph leaves headroom above an auto-scaled axis's largest value.
        var primaryMap: (offset: CGFloat, scale: CGFloat) = (0, 1)
        var secondaryMap: (offset: CGFloat, scale: CGFloat) = (0, 1)
        if presentation == .plain {
            primaryMap = Self.verticalMap(
                from: layout.primaryRange,
                to: Self.plainValueRange(layout.primaryRange, axis: snapshot.primaryAxis), height: layout.height
            )
            if let range = layout.secondaryRange, let axis = snapshot.secondaryAxis {
                secondaryMap = Self.verticalMap(
                    from: range, to: Self.plainValueRange(range, axis: axis), height: layout.height
                )
            } else {
                secondaryMap = primaryMap
            }
        }
        NSGraphicsContext.saveGraphicsState()
        NSBezierPath(rect: rect).addClip()
        var traceStyles: [MetricsSeriesStyle] = []
        for (index, series) in layout.series.enumerated() {
            let style = MetricsSeriesStyle.forSeries(at: index)
            traceStyles.append(style)
            let color = style.color
            let map = series.axis == .secondary ? secondaryMap : primaryMap
            func drawnY(_ y: Double) -> CGFloat { map.offset + map.scale * CGFloat(y) }
            for gap in series.gaps where !isPart || gap.isInLine {
                let span = NSRect(x: rect.minX + gap.startX, y: rect.minY, width: Swift.max(1, gap.endX - gap.startX), height: rect.height)
                color.withAlphaComponent(0.08).setFill()
                span.fill()
                let marker = NSBezierPath()
                marker.move(to: NSPoint(x: span.minX, y: rect.minY))
                marker.line(to: NSPoint(x: span.minX, y: rect.maxY))
                marker.setLineDash([2, 3], count: 2, phase: 0)
                color.withAlphaComponent(0.5).setStroke()
                marker.stroke()
            }
            color.setStroke()
            color.setFill()
            for segment in series.segments {
                if segment.count == 1, let point = segment.first {
                    let dot = NSRect(x: rect.minX + point.x - 2, y: rect.minY + drawnY(point.y) - 2, width: 4, height: 4)
                    NSBezierPath(ovalIn: dot).fill()
                    continue
                }
                let path = NSBezierPath()
                path.lineWidth = 1.5
                if let dash = style.dashPattern {
                    path.setLineDash(dash, count: dash.count, phase: 0)
                }
                for (pointIndex, point) in segment.enumerated() {
                    let p = NSPoint(x: rect.minX + point.x, y: rect.minY + drawnY(point.y))
                    if pointIndex == 0 { path.move(to: p) } else { path.line(to: p) }
                }
                if fillsArea, let first = segment.first, let last = segment.last {
                    // Down to the plot's floor under this segment only: a gap stays a gap.
                    let area = NSBezierPath()
                    for (pointIndex, point) in segment.enumerated() {
                        let p = NSPoint(x: rect.minX + point.x, y: rect.minY + drawnY(point.y))
                        if pointIndex == 0 { area.move(to: p) } else { area.line(to: p) }
                    }
                    area.line(to: NSPoint(x: rect.minX + last.x, y: rect.minY))
                    area.line(to: NSPoint(x: rect.minX + first.x, y: rect.minY))
                    area.close()
                    color.withAlphaComponent(0.16).setFill()
                    area.fill()
                    color.setFill()
                    lastAreaFillCount += 1
                }
                path.stroke()
            }
        }
        lastTraceStyles = traceStyles
        NSGraphicsContext.restoreGraphicsState()
    }

    /// What a plain graph draws around its lines: at most two faint guide lines, the headline
    /// row of several series, the scale on the top line, and the time axis's ends when there is
    /// room. No value axis, no tick labels, no frame.
    private func drawPlainChrome(_ layout: MetricsPlotLayout, snapshot: MetricsGraphSnapshot, in rect: NSRect) {
        lastLegend = MetricsLegendLayout()
        lastTickLabels = ([], [])
        let guides: [CGFloat] = (isPart ? [0] : []) + (rect.height >= 40 ? [0.5, 1] : [1])
        // The system colour as it is: a guide is barely there (PX-073-G15).
        NSColor.separatorColor.setStroke()
        for fraction in guides {
            // Inside the plot, so the upper line is not clipped away.
            let y = Swift.max(rect.minY, (rect.minY + fraction * rect.height - 0.5).rounded(.down)) + 0.5
            let guide = NSBezierPath()
            guide.lineWidth = 1
            guide.move(to: NSPoint(x: rect.minX, y: y))
            guide.line(to: NSPoint(x: rect.maxX, y: y))
            guide.stroke()
        }
        lastGuideCount = guides.count
        let legend = plainLegendLayout()
        lastPlainLegend = legend
        for entry in legend.entries {
            let key = NSRect(x: entry.rect.minX, y: entry.rect.minY, width: Self.plainLegendKeyWidth, height: entry.rect.height)
            entry.style.drawSwatch(in: key)
            // The two fonts share a baseline: the smaller label sits lower in its line.
            (entry.shownLabel as NSString).draw(
                at: NSPoint(x: key.maxX + 4, y: entry.rect.minY + 3), withAttributes: Self.plainLabelAttributes
            )
            (entry.value as NSString).draw(
                at: NSPoint(x: entry.valueX, y: entry.rect.minY + 1),
                withAttributes: Self.plainValueAttributes
            )
        }
        if plainShowsScale { drawScale(scaleLabels(layout), over: rect) }
        if plainShowsTimeAxis {
            drawTimeAxis(snapshot: snapshot, in: rect, baseline: 1)
        }
    }

    /// The value of the top line, on that line: the primary axis's at the left, away from the
    /// headline figure a server puts at the right over a small graph, the secondary's at the
    /// right. A figure the graph is too narrow for is left out, never cut.
    private func drawScale(_ labels: MetricsScaleLabels, over rect: NSRect) {
        var labels = labels
        func width(_ text: String) -> CGFloat { (text as NSString).size(withAttributes: Self.timeAxisAttributes).width }
        let primaryWidth = labels.primary.map(width) ?? 0
        if primaryWidth > rect.width { labels.primary = nil }
        if let secondary = labels.secondary, primaryWidth + Self.timeAxisLeastGap + width(secondary) > rect.width {
            labels.secondary = nil
        }
        if let text = labels.primary {
            (text as NSString).draw(at: NSPoint(x: rect.minX, y: rect.maxY), withAttributes: Self.timeAxisAttributes)
        }
        if let text = labels.secondary {
            (text as NSString).draw(at: NSPoint(x: rect.maxX - width(text), y: rect.maxY), withAttributes: Self.timeAxisAttributes)
        }
        lastScaleLabels = labels
    }

    /// The two ends of the time axis under the plot: the window's length, and `now` or a UTC
    /// time (`MetricsTimeAxis`). Where the plot is too narrow for both, only the right end is
    /// drawn, which says how current the graph is; where it is too narrow for that, neither.
    private func drawTimeAxis(snapshot: MetricsGraphSnapshot, in rect: NSRect, baseline: CGFloat) {
        let labels = MetricsTimeAxis.labels(for: snapshot)
        let (left, right) = (labels.left as NSString, labels.right as NSString)
        let rightWidth = right.size(withAttributes: Self.timeAxisAttributes).width
        guard rightWidth <= rect.width else { return }
        right.draw(at: NSPoint(x: rect.maxX - rightWidth, y: baseline), withAttributes: Self.timeAxisAttributes)
        let bothFit = left.size(withAttributes: Self.timeAxisAttributes).width + Self.timeAxisLeastGap + rightWidth <= rect.width
        if bothFit { left.draw(at: NSPoint(x: rect.minX, y: baseline), withAttributes: Self.timeAxisAttributes) }
        lastTimeAxisLabels = MetricsTimeAxisLabels(left: bothFit ? labels.left : "", right: labels.right)
    }

    private func drawLegend() {
        let legend = legendLayout()
        lastLegend = legend
        for entry in legend.entries {
            let swatch = NSRect(x: entry.rect.minX, y: entry.rect.minY, width: Self.legendSwatchWidth, height: entry.rect.height)
            entry.style.drawSwatch(in: swatch)
            (entry.shownLabel as NSString).draw(
                at: NSPoint(x: swatch.maxX + 4, y: entry.rect.minY + 1),
                withAttributes: Self.legendAttributes
            )
        }
        if let more = legend.moreRect {
            ("+\(legend.hiddenCount) more" as NSString).draw(at: NSPoint(x: more.minX, y: more.minY + 1), withAttributes: Self.legendAttributes)
        }
    }

    private func drawAxes(_ layout: MetricsPlotLayout, snapshot: MetricsGraphSnapshot, in rect: NSRect) {
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 9, weight: .regular),
            .foregroundColor: SemanticPalette.secondaryText,
        ]
        NSColor.separatorColor.setStroke()
        NSBezierPath(rect: rect).stroke()
        let ticks = Swift.max(1, Swift.min(4, Int(rect.height / 28)))
        let labels = tickLabels(layout, ticks: ticks)
        var drawn: (primary: [String], secondary: [String]) = ([], [])
        for tick in 0...ticks {
            let fraction = Double(tick) / Double(ticks)
            let y = rect.minY + CGFloat(fraction) * rect.height
            (labels.primary[tick] as NSString).draw(at: NSPoint(x: 2, y: y - 5), withAttributes: attributes)
            drawn.primary.append(labels.primary[tick])
            if tick < labels.secondary.count {
                // The secondary axis's own ticks and unit, on the right edge (spec 5.4).
                (labels.secondary[tick] as NSString).draw(at: NSPoint(x: rect.maxX + 4, y: y - 5), withAttributes: attributes)
                drawn.secondary.append(labels.secondary[tick])
            }
            let grid = NSBezierPath()
            grid.move(to: NSPoint(x: rect.minX, y: y))
            grid.line(to: NSPoint(x: rect.maxX, y: y))
            NSColor.separatorColor.setStroke()
            grid.stroke()
        }
        // Never this Mac's clock without its zone: the window's length, and `now` or a UTC time.
        drawTimeAxis(snapshot: snapshot, in: rect, baseline: 2)
        lastTickLabels = drawn
    }

    private func drawCompact(_ snapshot: MetricsGraphSnapshot) {
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular),
            .foregroundColor: NSColor.labelColor,
        ]
        var y = bounds.maxY - 14
        for (index, series) in snapshot.series.enumerated() where y > -14 {
            MetricsSeriesStyle.forSeries(at: index).drawSwatch(in: NSRect(x: 0, y: y, width: 10, height: 12))
            let newest = series.samples.last.map { sample -> String in
                switch sample {
                case .value(_, let v): return MetricsFormat.value(v, unit: series.unit)
                case .gap(_, let reason): return reason.word
                }
            } ?? "no samples"
            MetricsFigureLine(name: series.label, figure: newest, width: bounds.width - 12, attributes: attributes)
                .draw(at: NSPoint(x: 12, y: y))
            y -= 14
        }
    }

    // MARK: Accessibility (A2)

    private func rebuildAccessibilityElements() {
        guard let snapshot else {
            elements = []
            return
        }
        var out: [MetricsAccessibilityElement] = []
        out.append(MetricsAccessibilityElement(
            identifier: "axis.primary",
            label: "Primary axis",
            value: MetricsAccessibility.axisText(snapshot.primaryAxis),
            parent: self
        ))
        if let secondary = snapshot.secondaryAxis {
            out.append(MetricsAccessibilityElement(
                identifier: "axis.secondary",
                label: "Secondary axis",
                value: MetricsAccessibility.axisText(secondary),
                parent: self
            ))
        }
        for series in snapshot.series {
            out.append(MetricsAccessibilityElement(
                identifier: "series.\(series.key)",
                label: MetricsAccessibility.seriesLabel(series),
                value: MetricsAccessibility.seriesValue(series, epochUnixMs: snapshot.epochUnixMs, utcOffsetSeconds: utcOffsetSeconds),
                parent: self
            ))
        }
        let rowHeight = bounds.height / CGFloat(Swift.max(1, out.count))
        for (index, element) in out.enumerated() {
            element.setAccessibilityFrameInParentSpace(NSRect(
                x: 0, y: bounds.height - CGFloat(index + 1) * rowHeight, width: bounds.width, height: rowHeight
            ))
        }
        elements = out
    }

    public override func accessibilityChildren() -> [Any]? {
        elements
    }

    /// The A2 elements, axes first, then series in legend order.
    public var accessibilityElements: [MetricsAccessibilityElement] { elements }

    // MARK: Crosshair, readout and keyboard (local only)

    /// The reading for a pointer at `point` of the graph, which it is over: every place of the
    /// graph reads, the headline row and the axes as the nearest of the plot. It lays out nothing.
    func reading(under point: NSPoint) -> (offset: Int64, x: CGFloat)? {
        guard let snapshot, !isCompact else { return nil }
        let plot = plotRect
        let edges = MetricsPlotLayout.edges(of: snapshot, rightOffset: displayedRightOffset, axisEnd: axisEnd)
        guard plot.width > 0, edges.right > edges.left else { return nil }
        // The plot's right end, the newest sample, is no place of the graph any more but of what is
        // beside it: the last point of the plot reads it.
        let x = point.x >= plot.maxX - 1 ? plot.maxX : Swift.max(point.x, plot.minX)
        return (MetricsPlotLayout.offset(atX: Double(x - plot.minX), width: Double(plot.width), edges: edges), x)
    }

    /// The line at the sample at `offset`, as far as the plot can be seen there; none where the
    /// graph states its newest values in place of a plot.
    func line(at offset: Int64) -> (x: CGFloat, line: NSRect)? {
        guard let snapshot, !isCompact else { return nil }
        let plot = plotRect
        let edges = MetricsPlotLayout.edges(of: snapshot, rightOffset: displayedRightOffset, axisEnd: axisEnd)
        guard let x = plotX(of: offset, edges: edges, in: plot) else { return nil }
        let line = Self.lineRect(atX: x, in: plot).intersection(visibleRect)
        return line.width > 0 && line.height >= 1 ? (x, line) : nil
    }

    /// The crosshair's line at `x`: a point wide, inside the plot at either of its ends.
    private static func lineRect(atX x: CGFloat, in plot: NSRect) -> NSRect {
        NSRect(x: Swift.min(Swift.max(x - 0.5, plot.minX), plot.maxX - 1), y: plot.minY, width: 1, height: plot.height)
    }

    /// Puts the line where the reading is: under the pointer, or where the plot, whose axis may
    /// have moved on since, has the sample. The plot is not drawn for it.
    private func placeCrosshair() {
        lastCrosshairX = nil
        defer { crosshair.isHidden = lastCrosshairX == nil }
        guard let crosshairOffset, let snapshot, !isCompact else { return }
        let plot = plotRect
        let edges = MetricsPlotLayout.edges(of: snapshot, rightOffset: displayedRightOffset, axisEnd: axisEnd)
        guard plot.width >= 1, let x = pointerX ?? plotX(of: crosshairOffset, edges: edges, in: plot) else { return }
        lastCrosshairX = x
        crosshair.frame = Self.lineRect(atX: x, in: plot)
    }

    /// Where a plot at `plot` whose time axis ends at `edges` has `offset`: at its right end while
    /// the axis still moves on to a new sample, nowhere once it is left of the window.
    private func plotX(of offset: Int64, edges: (left: Int64, right: Int64), in plot: NSRect) -> CGFloat? {
        guard edges.right > edges.left, offset >= edges.left else { return nil }
        let fraction = Double(offset - edges.left) / Double(edges.right - edges.left)
        return plot.minX + CGFloat(Swift.min(fraction, 1)) * plot.width
    }

    /// Whether the graph is neither collapsed nor hidden, itself or in something that is. A node
    /// that is `hidden` keeps its place and is drawn with no opacity (§7.4).
    var isShown: Bool {
        guard !isHiddenOrHasHiddenAncestor else { return false }
        var view: NSView? = self
        while let current = view {
            guard current.alphaValue > 0 else { return false }
            view = current.superview
        }
        return true
    }

    /// Whether one of `series` still has the sample at `offset`.
    func holds(_ offset: Int64, of series: Set<ItemId>) -> Bool {
        snapshot?.series.contains { series.contains($0.seriesID) && Self.hasSample($0, at: offset) } ?? false
    }

    private static func hasSample(_ series: MetricsSeriesSnapshot, at offset: Int64) -> Bool {
        series.sampleIndex(atOrBefore: offset).map { Int64(series.samples[$0].offset) == offset } ?? false
    }

    /// The panel reads the graph at `place`, or no longer does.
    func show(_ place: MetricsReadoutPanel.Place?, _ readout: MetricsReadout?) {
        (crosshairOffset, self.readout) = (place?.offset, readout)
        pointerX = place.flatMap { $0.isSample ? nil : $0.x }
        placeCrosshair()
    }

    public override func mouseEntered(with event: NSEvent) { panel.reconcile() }
    public override func mouseMoved(with event: NSEvent) { panel.reconcile() }
    public override func mouseDragged(with event: NSEvent) { panel.reconcile() }
    public override func mouseExited(with event: NSEvent) { panel.reconcile() }

    /// A reading made with the arrow keys goes with the keyboard focus.
    public override func resignFirstResponder() -> Bool {
        panel.leaveSample(of: self)
        return super.resignFirstResponder()
    }

    /// The crosshair's reading in full words, as the arrow keys announce it.
    public var crosshairDescription: String? { crosshairOffset.flatMap(description(at:)) }

    func description(at offset: Int64) -> String? {
        guard let snapshot else { return nil }
        let time = MetricsFormat.sampleClock(
            epochUnixMs: snapshot.epochUnixMs, offset: offset, utcOffsetSeconds: utcOffsetSeconds
        ) ?? MetricsFormat.unknownClock
        let lines = snapshot.series.map { series -> String in
            guard let index = series.sampleIndex(readAt: offset, in: figureBounds) else {
                return "\(MetricsAccessibility.seriesLabel(series)): no sample"
            }
            let text = MetricsAccessibility.itemText(series, at: index, epochUnixMs: snapshot.epochUnixMs, utcOffsetSeconds: utcOffsetSeconds)
            return "\(MetricsAccessibility.seriesLabel(series)): \(text)"
        }
        return ([time] + lines).joined(separator: "\n")
    }

    /// Every item offset of every series, ascending (the stops of keyboard navigation); in a part of
    /// a figure of those that are drawn.
    private var itemOffsets: [Int64] {
        let figure = figureBounds
        return Array(Set(snapshot?.series.flatMap { series in
            series.samples.map { Int64($0.offset) }.filter { figure == nil || series.sampleIndex(readAt: $0, in: figure) != nil }
        } ?? [])).sorted()
    }

    /// Moves the crosshair to the previous (-1) or next (+1) item of any series.
    public func moveCrosshair(by step: Int) {
        let stops = itemOffsets
        guard !stops.isEmpty else { return }
        let target: Int64
        if let current = crosshairOffset ?? panel.sample(in: self) {
            if step < 0 {
                target = stops.last { $0 < current } ?? stops[0]
            } else {
                target = stops.first { $0 > current } ?? stops[stops.count - 1]
            }
        } else {
            target = stops[stops.count - 1]
        }
        let series = snapshot?.series.filter { Self.hasSample($0, at: target) }.map(\.seriesID) ?? []
        panel.stand(at: target, of: Set(series), in: self)
        if let words = description(at: target) {
            NSAccessibility.post(
                element: self,
                notification: .announcementRequested,
                userInfo: [.announcement: words, .priority: NSAccessibilityPriorityLevel.medium.rawValue]
            )
        }
    }

    public override func keyDown(with event: NSEvent) {
        switch event.keyCode {
        case 123: moveCrosshair(by: -1) // left arrow
        case 124: moveCrosshair(by: 1) // right arrow
        case 53: panel.leaveSample(of: self) // escape
        default: super.keyDown(with: event)
        }
    }
}

/// The crosshair's line over a graph's plot. It takes no click and is no accessibility element.
@MainActor
private final class MetricsCrosshairView: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override func isAccessibilityElement() -> Bool { false }

    override func draw(_ dirtyRect: NSRect) {
        SemanticPalette.secondaryText.setFill()
        bounds.fill()
    }
}

/// The native `Gauge`: a segmented level for a `share` gauge with a figure, a number otherwise.
@MainActor
public final class MetricsGaugeView: NSView, NSViewToolTipOwner {
    public static let segments = 10
    public static let compactWidth: CGFloat = 120

    public private(set) var snapshot: MetricsGaugeSnapshot?
    public private(set) var drawCount = 0
    /// Segments drawn filled at the last draw (`nil` when no level was drawn).
    public private(set) var lastFilledSegments: Double?
    /// The secondary line drawn at the last draw: denominator and sample time (`detailText`).
    public private(set) var lastDetailText: String?
    /// The name and the figure as the last draw wrote them (`MetricsFigureLine`).
    private(set) var lastFigureLine: MetricsFigureLine?
    /// Presentation offset from UTC for the sample time (local; never sent).
    public var utcOffsetSeconds: Int32 = MetricsPresentationClock.currentUTCOffsetSeconds()

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setAccessibilityElement(true)
        setAccessibilityRole(.staticText)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    public override var intrinsicContentSize: NSSize { NSSize(width: NSView.noIntrinsicMetric, height: 48) }

    public var isCompact: Bool { bounds.width < Self.compactWidth }

    public func update(snapshot: MetricsGaugeSnapshot?) {
        self.snapshot = snapshot
        setAccessibilityLabel(snapshot?.label)
        setAccessibilityValue(snapshot?.summary)
        needsDisplay = true
    }

    /// The figure with its denominator and sample time, also when compact mode or a narrow view
    /// cuts the drawn lines short. The accessibility value stays the server's summary (A2).
    public var fullReading: String? {
        guard let snapshot else { return nil }
        let first = "\(snapshot.label) \(snapshot.displayText)"
        return snapshot.detailText(utcOffsetSeconds: utcOffsetSeconds).map { "\(first)\n\($0)" } ?? first
    }

    /// The gauge's tooltip is asked for when it is shown (PX-073-G19): set with every sample, as
    /// `toolTip` was, its words took it away again before the pointer had rested.
    public func view(_ view: NSView, stringForToolTip tag: NSView.ToolTipTag, point: NSPoint, userData data: UnsafeMutableRawPointer?) -> String {
        fullReading ?? ""
    }

    public override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        removeAllToolTips()
        addToolTip(bounds, owner: self, userData: nil)
    }

    public override func draw(_ dirtyRect: NSRect) {
        drawCount += 1
        lastFilledSegments = nil
        guard let snapshot else { return }
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular),
            .foregroundColor: snapshot.state == .ok ? NSColor.labelColor : SemanticPalette.secondaryText,
        ]
        let line = MetricsFigureLine(
            name: snapshot.label, figure: snapshot.displayText, width: bounds.width, attributes: attributes
        )
        lastFigureLine = line
        line.draw(at: NSPoint(x: 0, y: bounds.maxY - 14))
        // Secondary line: the denominator and the figure's sample time (spec 5.4, 6), which the
        // suppressed fallback sentence would otherwise have carried.
        let detail = snapshot.detailText(utcOffsetSeconds: utcOffsetSeconds)
        lastDetailText = nil
        if let detail {
            lastDetailText = detail
            // One line, cut with `…` where it does not fit: wrapped, its last words would be gone.
            let cut = NSMutableParagraphStyle()
            cut.lineBreakMode = .byTruncatingTail
            let detailAttributes: [NSAttributedString.Key: Any] = [
                .paragraphStyle: cut,
                .font: NSFont.systemFont(ofSize: 10),
                .foregroundColor: SemanticPalette.secondaryText,
            ]
            (detail as NSString).draw(
                in: NSRect(x: 0, y: bounds.maxY - 28, width: bounds.width, height: 14),
                withAttributes: detailAttributes
            )
        }
        guard !isCompact, snapshot.axis.intent == .share else { return }
        let top: CGFloat = detail == nil ? 20 : 32
        let bar = NSRect(x: 0, y: 2, width: bounds.width, height: Swift.max(4, bounds.height - top))
        let gap: CGFloat = 2
        let width = (bar.width - gap * CGFloat(Self.segments - 1)) / CGFloat(Self.segments)
        let filled = snapshot.shareFraction.map { $0 * Double(Self.segments) }
        lastFilledSegments = filled
        for index in 0..<Self.segments {
            let segment = NSRect(x: bar.minX + CGFloat(index) * (width + gap), y: bar.minY, width: width, height: bar.height)
            let outline = NSBezierPath(rect: segment)
            guard let filled else {
                // No figure: an outlined, dashed level, never an empty (zero) one.
                outline.setLineDash([2, 2], count: 2, phase: 0)
                NSColor.tertiaryLabelColor.setStroke()
                outline.stroke()
                continue
            }
            NSColor.separatorColor.setStroke()
            outline.stroke()
            let portion = Swift.min(1, Swift.max(0, filled - Double(index)))
            if portion > 0 {
                (snapshot.state == .ok ? NSColor.controlAccentColor : NSColor.systemGray).setFill()
                NSRect(x: segment.minX, y: segment.minY, width: segment.width * CGFloat(portion), height: segment.height).fill()
            }
        }
    }
}
