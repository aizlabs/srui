//
// MetricsRendering.swift
// RendererAppKit
//
// Native retained gauges and history graphs for `io.github.aizlabs.srui.metrics/1` (PX-073;
// PX-071 `metrics-profile.md` sections 4-6, 8.3, 9; D1 §11, §12.2, §22, §22.8). A fixed, trusted
// renderer: the server sends sampled values and their meaning, never geometry or drawing code.
// Everything drawn here is local presentation recomputed from the replica at the view's own size
// and cadence, so resizing, density, axis ticks, the crosshair, tooltips and motion send nothing
// (§12.2: commits are not frames). Gaps are drawn as gaps, never as zero and never bridged; the
// right edge is the newest sample, never a client clock (spec 5.7). Reduced motion turns the one
// animation (the time axis scrolling to a new sample) into a jump.
//
// Accessibility (A2): a graph is one container labelled `label` with value `value_description`,
// holding one element per value axis (unit and share range) and one per series (label, newest
// value or gap word with its sample time). It is keyboard focusable; the arrow keys move a local
// crosshair whose reading is announced. A gauge is one element, `label` / `value_description`.
//
// The validation half lives in the AppKit-free `Metrics` target; nothing here interprets
// process-specific meaning.
//

import AppKit
import Metrics
import SemanticModel

/// The presentation time zone for sample times read aloud and in tooltips: the client's current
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
/// so colour is never the only channel. The trace, its legend swatch and its crosshair-readout
/// swatch all use the same style (local presentation; spec 5.4 leaves colour to the client).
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
    /// The style in words, for the plain-text system tooltip.
    public var name: String { "\(Self.colorNames[colorIndex]) \(dashed ? "dashed" : "solid")" }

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

/// One row of the drawn crosshair readout: the series' style swatch and its reading.
public struct MetricsCrosshairRow: Equatable, Sendable {
    public let style: MetricsSeriesStyle
    public let text: String
}

/// The native `SeriesGraph`.
@MainActor
public final class MetricsGraphView: NSView {
    /// Below these sizes the graph shows each series' newest value as text (compact mode).
    public static let compactWidth: CGFloat = 160
    public static let compactHeight: CGFloat = 64
    static let palette: [NSColor] = [
        .systemBlue, .systemOrange, .systemGreen, .systemPink, .systemPurple, .systemTeal,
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
        .foregroundColor: NSColor.labelColor,
    ]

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
    public private(set) var crosshairOffset: Int64?
    public private(set) var crosshairDescription: String?
    /// The drawn crosshair readout: one row per series with its style swatch.
    public private(set) var crosshairRows: [MetricsCrosshairRow] = []
    /// The legend, tick labels and trace styles of the last full draw (local presentation).
    public private(set) var lastLegend: MetricsLegendLayout?
    public private(set) var lastTickLabels: (primary: [String], secondary: [String]) = ([], [])
    public private(set) var lastTraceStyles: [MetricsSeriesStyle] = []
    private var animation: (from: UInt64, to: UInt64, start: TimeInterval)?
    private var timer: Timer?
    private var elements: [MetricsAccessibilityElement] = []

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        setAccessibilityElement(true)
        setAccessibilityRole(.group)
        setContentHuggingPriority(.defaultLow, for: .horizontal)
        setContentHuggingPriority(.defaultLow, for: .vertical)
        // The natural height yields before a window refuses to get shorter (PX-073-G16): below
        // the priority AppKit holds a window's size at (500), so in a short window a graph gives
        // its height to what must keep its own (a table's rows) down to the mount's least
        // height, where it draws its compact form.
        setContentCompressionResistancePriority(Self.heightCompressionPriority, for: .vertical)
    }

    /// Vertical compression resistance of a graph: below `windowSizeStayPut`.
    static let heightCompressionPriority = NSLayoutConstraint.Priority(rawValue: 480)

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    public override var isFlipped: Bool { false }
    public override var acceptsFirstResponder: Bool { true }
    public override var canBecomeKeyView: Bool { true }
    public override var intrinsicContentSize: NSSize { NSSize(width: NSView.noIntrinsicMetric, height: 140) }

    /// Compact numeric mode, chosen locally from the view's size.
    public var isCompact: Bool {
        bounds.width < Self.compactWidth || bounds.height < Self.compactHeight
    }

    /// The right edge currently drawn: the newest offset, or trailing it during a scroll animation.
    public var displayedRightOffset: UInt64? {
        guard let newest = snapshot?.newestOffset else { return nil }
        guard let animation else { return newest }
        let progress = scrollAnimationDuration > 0
            ? Swift.min(1, Swift.max(0, (clock() - animation.start) / scrollAnimationDuration))
            : 1
        let shown = animation.from + UInt64(Double(animation.to - animation.from) * progress)
        return Swift.min(newest, shown)
    }

    public var isAnimating: Bool { animation != nil }

    /// Shows a new replica state. Called after every commit that touches the graph's node or models.
    public func update(snapshot: MetricsGraphSnapshot?) {
        let shownRight = displayedRightOffset
        self.snapshot = snapshot
        if let from = shownRight, let to = snapshot?.newestOffset, to > from,
           !reduceMotionProvider(), scrollAnimationDuration > 0 {
            animation = (from: from, to: to, start: clock())
            startTimer()
        } else {
            animation = nil
            stopTimer()
        }
        setAccessibilityLabel(snapshot?.label)
        setAccessibilityValue(snapshot?.summary)
        rebuildAccessibilityElements()
        if let crosshairOffset { setCrosshair(offset: crosshairOffset) }
        needsDisplay = true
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

    /// One local animation frame. Public so tests can step frames without waiting on a run loop.
    public func animationTick() {
        guard let animation else {
            stopTimer()
            return
        }
        animationFrameCount += 1
        if clock() - animation.start >= scrollAnimationDuration {
            self.animation = nil
            stopTimer()
        }
        needsDisplay = true
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil { stopTimer() }
    }

    /// The plot rectangle inside the view: axes and labels sit around it, the legend above it, and
    /// a secondary axis's tick labels to its right.
    public var plotRect: NSRect {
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
        guard let snapshot, !snapshot.series.isEmpty, !isCompact else { return MetricsLegendLayout() }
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
        let rect = plotRect
        return MetricsPlotLayout(
            graph: snapshot,
            width: Double(rect.width),
            height: Double(rect.height),
            rightOffset: displayedRightOffset
        )
    }

    public override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        rebuildAccessibilityElements()
    }

    public override func draw(_ dirtyRect: NSRect) {
        drawCount += 1
        NSColor.controlBackgroundColor.setFill()
        bounds.fill()
        guard let snapshot else { return }
        if isCompact {
            lastLayout = nil
            drawCompact(snapshot)
            return
        }
        guard let layout = currentLayout() else { return }
        lastLayout = layout
        let rect = plotRect
        drawAxes(layout, snapshot: snapshot, in: rect)
        drawLegend()
        NSGraphicsContext.saveGraphicsState()
        NSBezierPath(rect: rect).addClip()
        var traceStyles: [MetricsSeriesStyle] = []
        for (index, series) in layout.series.enumerated() {
            let style = MetricsSeriesStyle.forSeries(at: index)
            traceStyles.append(style)
            let color = style.color
            for gap in series.gaps {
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
                    let dot = NSRect(x: rect.minX + point.x - 2, y: rect.minY + point.y - 2, width: 4, height: 4)
                    NSBezierPath(ovalIn: dot).fill()
                    continue
                }
                let path = NSBezierPath()
                path.lineWidth = 1.5
                if let dash = style.dashPattern {
                    path.setLineDash(dash, count: dash.count, phase: 0)
                }
                for (pointIndex, point) in segment.enumerated() {
                    let p = NSPoint(x: rect.minX + point.x, y: rect.minY + point.y)
                    if pointIndex == 0 { path.move(to: p) } else { path.line(to: p) }
                }
                path.stroke()
            }
        }
        if let crosshairOffset, layout.rightOffset > layout.leftOffset {
            let x = rect.minX + CGFloat(Double(crosshairOffset - layout.leftOffset) / Double(layout.rightOffset - layout.leftOffset)) * rect.width
            let line = NSBezierPath()
            line.move(to: NSPoint(x: x, y: rect.minY))
            line.line(to: NSPoint(x: x, y: rect.maxY))
            NSColor.secondaryLabelColor.setStroke()
            line.stroke()
            drawCrosshairReadout(in: rect)
        }
        lastTraceStyles = traceStyles
        NSGraphicsContext.restoreGraphicsState()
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

    /// The crosshair readout drawn inside the plot: each series' swatch and reading, as many rows
    /// as fit (the system tooltip and the announcement carry every row).
    private func drawCrosshairReadout(in rect: NSRect) {
        guard !crosshairRows.isEmpty else { return }
        let rowHeight = Self.legendRowHeight
        let fitting = Swift.min(crosshairRows.count, Swift.max(0, Int((rect.height - 4) / rowHeight)))
        guard fitting > 0 else { return }
        let width = Swift.min(rect.width - 4, 260)
        let panel = NSRect(x: rect.minX + 2, y: rect.maxY - 2 - CGFloat(fitting) * rowHeight, width: width, height: CGFloat(fitting) * rowHeight)
        NSColor.windowBackgroundColor.withAlphaComponent(0.85).setFill()
        panel.fill()
        for (index, row) in crosshairRows.prefix(fitting).enumerated() {
            let y = panel.maxY - CGFloat(index + 1) * rowHeight
            row.style.drawSwatch(in: NSRect(x: panel.minX + 2, y: y, width: Self.legendSwatchWidth, height: rowHeight))
            (row.text as NSString).draw(
                in: NSRect(x: panel.minX + Self.legendSwatchWidth + 6, y: y + 1, width: panel.width - Self.legendSwatchWidth - 8, height: rowHeight),
                withAttributes: Self.legendAttributes
            )
        }
    }

    private func drawAxes(_ layout: MetricsPlotLayout, snapshot: MetricsGraphSnapshot, in rect: NSRect) {
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 9, weight: .regular),
            .foregroundColor: NSColor.secondaryLabelColor,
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
            NSColor.separatorColor.withAlphaComponent(0.4).setStroke()
            grid.stroke()
        }
        let right = (MetricsFormat.sampleClock(
            epochUnixMs: snapshot.epochUnixMs,
            offset: layout.rightOffset,
            utcOffsetSeconds: utcOffsetSeconds
        ) ?? MetricsFormat.unknownClock) as NSString
        let size = right.size(withAttributes: attributes)
        right.draw(at: NSPoint(x: rect.maxX - size.width, y: 2), withAttributes: attributes)
        let window = MetricsFormat.duration(milliseconds: snapshot.windowMs) as NSString
        window.draw(at: NSPoint(x: rect.minX, y: 2), withAttributes: attributes)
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
            ("\(series.label) \(newest)" as NSString).draw(at: NSPoint(x: 12, y: y), withAttributes: attributes)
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

    // MARK: Crosshair, tooltip and keyboard (local only)

    /// Places the crosshair at an offset of the graph's timeline and words what it covers.
    public func setCrosshair(offset: Int64?) {
        crosshairOffset = offset
        guard let offset, let snapshot else {
            crosshairDescription = nil
            crosshairRows = []
            toolTip = nil
            needsDisplay = true
            return
        }
        let time = MetricsFormat.sampleClock(
            epochUnixMs: snapshot.epochUnixMs,
            offset: offset,
            utcOffsetSeconds: utcOffsetSeconds
        ) ?? MetricsFormat.unknownClock
        let lines = snapshot.series.map { series -> String in
            guard let index = series.sampleIndex(covering: offset) else {
                return "\(MetricsAccessibility.seriesLabel(series)): no sample"
            }
            let text = MetricsAccessibility.itemText(series, at: index, epochUnixMs: snapshot.epochUnixMs, utcOffsetSeconds: utcOffsetSeconds)
            return "\(MetricsAccessibility.seriesLabel(series)): \(text)"
        }
        crosshairDescription = ([time] + lines).joined(separator: "\n")
        crosshairRows = lines.enumerated().map { MetricsCrosshairRow(style: .forSeries(at: $0.offset), text: $0.element) }
        // The plain-text system tooltip names each row's trace style; the announcement does not.
        toolTip = ([time] + crosshairRows.map { "[\($0.style.name)] \($0.text)" }).joined(separator: "\n")
        needsDisplay = true
    }

    /// Places the crosshair under a point in view coordinates.
    public func setCrosshair(atViewX x: CGFloat) {
        guard let layout = currentLayout() else { return }
        setCrosshair(offset: layout.offset(atX: Double(x - plotRect.minX)))
    }

    public override func updateTrackingAreas() {
        super.updateTrackingAreas()
        for area in trackingAreas { removeTrackingArea(area) }
        addTrackingArea(NSTrackingArea(
            rect: .zero,
            options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
            owner: self,
            userInfo: nil
        ))
    }

    public override func mouseMoved(with event: NSEvent) {
        setCrosshair(atViewX: convert(event.locationInWindow, from: nil).x)
    }

    public override func mouseExited(with event: NSEvent) {
        setCrosshair(offset: nil)
    }

    /// Every item offset of every series, ascending (the stops of keyboard navigation).
    private var itemOffsets: [Int64] {
        Array(Set(snapshot?.series.flatMap { $0.samples.map { Int64($0.offset) } } ?? [])).sorted()
    }

    /// Moves the crosshair to the previous (-1) or next (+1) item of any series.
    public func moveCrosshair(by step: Int) {
        let stops = itemOffsets
        guard !stops.isEmpty else { return }
        let target: Int64
        if let current = crosshairOffset {
            if step < 0 {
                target = stops.last { $0 < current } ?? stops[0]
            } else {
                target = stops.first { $0 > current } ?? stops[stops.count - 1]
            }
        } else {
            target = stops[stops.count - 1]
        }
        setCrosshair(offset: target)
        if let crosshairDescription {
            NSAccessibility.post(
                element: self,
                notification: .announcementRequested,
                userInfo: [.announcement: crosshairDescription, .priority: NSAccessibilityPriorityLevel.medium.rawValue]
            )
        }
    }

    public override func keyDown(with event: NSEvent) {
        switch event.keyCode {
        case 123: moveCrosshair(by: -1) // left arrow
        case 124: moveCrosshair(by: 1) // right arrow
        case 53: setCrosshair(offset: nil) // escape
        default: super.keyDown(with: event)
        }
    }
}

/// The native `Gauge`: a segmented level for a `share` gauge with a figure, a number otherwise.
@MainActor
public final class MetricsGaugeView: NSView {
    public static let segments = 10
    public static let compactWidth: CGFloat = 120

    public private(set) var snapshot: MetricsGaugeSnapshot?
    public private(set) var drawCount = 0
    /// Segments drawn filled at the last draw (`nil` when no level was drawn).
    public private(set) var lastFilledSegments: Double?
    /// The secondary line drawn at the last draw: denominator and sample time (`detailText`).
    public private(set) var lastDetailText: String?
    /// Presentation offset from UTC for the sample time (local; never sent).
    public var utcOffsetSeconds: Int32 = MetricsPresentationClock.currentUTCOffsetSeconds() {
        didSet { refreshToolTip() }
    }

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
        refreshToolTip()
        needsDisplay = true
    }

    /// The figure with its denominator and sample time, also when compact mode or a narrow view
    /// cuts the drawn lines short. The accessibility value stays the server's summary (A2).
    private func refreshToolTip() {
        guard let snapshot else {
            toolTip = nil
            return
        }
        let first = "\(snapshot.label) \(snapshot.displayText)"
        toolTip = snapshot.detailText(utcOffsetSeconds: utcOffsetSeconds).map { "\(first)\n\($0)" } ?? first
    }

    public override func draw(_ dirtyRect: NSRect) {
        drawCount += 1
        lastFilledSegments = nil
        guard let snapshot else { return }
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .regular),
            .foregroundColor: snapshot.state == .ok ? NSColor.labelColor : NSColor.secondaryLabelColor,
        ]
        let text = "\(snapshot.label) \(snapshot.displayText)" as NSString
        text.draw(at: NSPoint(x: 0, y: bounds.maxY - 14), withAttributes: attributes)
        // Secondary line: the denominator and the figure's sample time (spec 5.4, 6), which the
        // suppressed fallback sentence would otherwise have carried.
        let detail = snapshot.detailText(utcOffsetSeconds: utcOffsetSeconds)
        lastDetailText = nil
        if let detail {
            lastDetailText = detail
            let detailAttributes: [NSAttributedString.Key: Any] = [
                .font: NSFont.systemFont(ofSize: 10),
                .foregroundColor: NSColor.secondaryLabelColor,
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
