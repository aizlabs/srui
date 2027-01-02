//
// MetricsPresentation.swift
// Metrics
//
// Toolkit-free presentation of `io.github.aizlabs.srui.metrics/1` content (PX-071
// `metrics-profile.md` sections 5, 6, 8.3, 9): reads a `SeriesGraph` or `Gauge` from the replica,
// lays a graph out into plot geometry for any local size, and words the A2 accessibility
// elements. Everything here is local presentation (§12.2: commits are not frames): the same
// replica lays out at any size and density, and nothing is sent.
//
// Rules: a gap is never a zero, never interpolated across, and the line never crosses it; the
// right edge is the graph's newest offset (no extrapolation, no client clock; spec 5.7); each
// series draws exactly the part of its trace inside the window, cut at either edge, and the axis
// range follows what is drawn; eviction is the server's, so the layout only decimates what it draws.
//
// Normative requirement: this target must NEVER import AppKit or Cocoa.
//

import Foundation
import SemanticModel

/// One retained item of a `SampleSeries` (spec 5.2).
public enum MetricsSample: Equatable, Sendable {
    case value(offset: UInt64, Double)
    case gap(offset: UInt64, GapReason)

    public var offset: UInt64 {
        switch self {
        case .value(let offset, _), .gap(let offset, _): return offset
        }
    }
}

public enum MetricsSeriesAxis: String, Sendable {
    case primary
    case secondary
}

/// A series descriptor with its samples, in `SeriesSet` order (spec 4.2, 5.6).
public struct MetricsSeriesSnapshot: Equatable, Sendable {
    public let seriesID: ItemId
    public let key: String
    public let label: String
    public let subjectLabel: String
    public let unit: MetricsUnit
    public let axis: MetricsSeriesAxis
    public let kind: MetricsSampleKind
    public let denominator: String?
    public let intervalMs: UInt64
    public let samples: [MetricsSample]

    /// Index of the newest item at or before `offset` (a crosshair reads the item that covers it:
    /// a gap lasts until the next item, spec 5.2).
    public func sampleIndex(atOrBefore offset: Int64) -> Int? {
        var lo = 0
        var hi = samples.count
        while lo < hi {
            let mid = (lo + hi) / 2
            if Int64(samples[mid].offset) <= offset { lo = mid + 1 } else { hi = mid }
        }
        return lo == 0 ? nil : lo - 1
    }

    /// Index of the item whose span covers `offset`, for a crosshair reading (spec 5.2).
    ///
    /// - An `interval` value covers (previous item's offset, its offset] when the previous item is a
    ///   value, so inside that interval the reading is the later value, not the earlier one.
    /// - A gap covers [its offset, the next item's offset); a value after a gap, an `instant` value
    ///   and the oldest retained item cover only from their own offset (`sampleIndex(atOrBefore:)`).
    public func sampleIndex(covering offset: Int64) -> Int? {
        let atOrBefore = sampleIndex(atOrBefore: offset)
        guard kind == .interval else { return atOrBefore }
        let next = atOrBefore.map { $0 + 1 } ?? 0
        guard next < samples.count, next > 0,
              case .value = samples[next], case .value = samples[next - 1],
              Int64(samples[next - 1].offset) < offset else {
            return atOrBefore
        }
        return next
    }

    /// The offsets of the first and the last value: what a part of a figure draws of the series
    /// (PX-073-G20), the gaps between them included, and nothing before or after. `nil` without a
    /// value.
    public var line: ClosedRange<Int64>? {
        func isValue(_ sample: MetricsSample) -> Bool { if case .value = sample { true } else { false } }
        guard let first = samples.first(where: isValue), let last = samples.last(where: isValue) else { return nil }
        return Int64(clamping: first.offset)...Int64(clamping: last.offset)
    }

    /// Index of the item read at `offset` of a time axis that may go on past this series' end
    /// (PX-073-G20): the one that covers it, but none where the series is over. Its newest value
    /// covers no more than the three intervals after which one that goes on would be stale
    /// (spec 5.7): where its line has ended it has no value. In a part of a figure whose time axis
    /// is `figure` there is one where something is drawn, and only there (`line`).
    public func sampleIndex(readAt offset: Int64, in figure: ClosedRange<Int64>? = nil) -> Int? {
        if let figure {
            guard figure.contains(offset), line?.contains(offset) == true else { return nil }
        } else if intervalMs > 0, case .value(let newest, _)? = samples.last,
           offset > Int64(clamping: newest) + 3 * Int64(clamping: intervalMs) {
            return nil
        }
        return sampleIndex(covering: offset)
    }
}

/// A `SeriesGraph` as the replica holds it.
public struct MetricsGraphSnapshot: Equatable, Sendable {
    public let nodeID: NodeId
    public let label: String
    public let summary: String
    public let epochUnixMs: UInt64
    public let windowMs: UInt64
    public let primaryAxis: MetricsAxis
    public let secondaryAxis: MetricsAxis?
    public let series: [MetricsSeriesSnapshot]

    /// The newest offset of any series: the graph's right edge (spec 5.1, 13 "no extrapolation").
    public var newestOffset: UInt64? {
        series.compactMap { $0.samples.last?.offset }.max()
    }

    /// The newest offset at which any series has a value: where the last line ends.
    public var newestValueOffset: UInt64? {
        series.compactMap(\.line?.upperBound).max().map(UInt64.init)
    }

    /// Reads a graph node; `nil` when it is not a well-formed graph of this namespace (a capable
    /// client's validator refuses such content before it reaches the replica).
    public init?(node: Node, store: SemanticStore, namespace ns: MetricsNamespace) {
        typealias P = MetricsPropertyID
        guard node.nodeType == ns.seriesGraph,
              let epoch = metricsUInt(node.getProperty(ns.property(P.epochUnixMs))),
              let window = metricsUInt(node.getProperty(ns.property(P.windowMs))),
              let primaryValue = node.getProperty(ns.property(P.primaryAxis)),
              let primary = try? parseMetricsAxis(ns, primaryValue),
              let setID = metricsUInt(node.getProperty(.modelRef)),
              let set = store.getModel(ModelId(setID)) else {
            return nil
        }
        let secondary = node.getProperty(ns.property(P.secondaryAxis)).flatMap { try? parseMetricsAxis(ns, $0) }
        var series: [MetricsSeriesSnapshot] = []
        for (_, descriptor) in set.iterCachedItems() {
            func get(_ local: UInt32) -> Value? { descriptor.getProperty(ns.property(local)) }
            guard let key = metricsString(get(P.seriesKey)),
                  let label = metricsString(get(P.seriesLabel)),
                  let unit = metricsString(get(P.unit)).flatMap(MetricsUnit.init(rawValue:)),
                  let axis = metricsString(get(P.seriesAxis)).flatMap(MetricsSeriesAxis.init(rawValue:)),
                  let kind = metricsString(get(P.sampleKind)).flatMap(MetricsSampleKind.init(rawValue:)),
                  let slot = metricsUInt(get(P.samplesModel)) else {
                continue
            }
            let samples: [MetricsSample] = MetricsStoreAccess.heldItems(store, ModelId(slot)).compactMap { item in
                switch item.value {
                case .float64(let v): return .value(offset: item.itemID.value, v)
                case .unsignedInt(let code): return GapReason(rawValue: code).map { .gap(offset: item.itemID.value, $0) }
                default: return nil
                }
            }
            series.append(MetricsSeriesSnapshot(
                seriesID: descriptor.itemID,
                key: key,
                label: label,
                subjectLabel: metricsString(get(P.subjectLabel)) ?? "",
                unit: unit,
                axis: axis,
                kind: kind,
                denominator: metricsString(get(P.denominator)),
                intervalMs: metricsUInt(get(P.intervalMs)) ?? 0,
                samples: samples
            ))
        }
        self.nodeID = node.id
        self.label = metricsString(node.getProperty(.label)) ?? ""
        self.summary = metricsString(node.getProperty(.valueDescription)) ?? ""
        self.epochUnixMs = epoch
        self.windowMs = window
        self.primaryAxis = primary
        self.secondaryAxis = secondary
        self.series = series
    }

    /// The models whose content this graph shows: its `SeriesSet` and its 18 slots.
    public static func modelIDs(of node: Node, namespace ns: MetricsNamespace) -> Set<ModelId> {
        var ids = Set<ModelId>()
        if let set = metricsUInt(node.getProperty(.modelRef)) { ids.insert(ModelId(set)) }
        if case .list(let slots)? = node.getProperty(ns.property(MetricsPropertyID.sampleModels)) {
            for slot in slots {
                if let id = metricsUInt(slot) { ids.insert(ModelId(id)) }
            }
        }
        return ids
    }
}

/// A `Gauge` as the replica holds it (spec 6).
public struct MetricsGaugeSnapshot: Equatable, Sendable {
    public let nodeID: NodeId
    public let label: String
    public let summary: String
    public let axis: MetricsAxis
    public let state: MetricsState
    /// Present only when the server published a figure (`ok`, or the last good one of `stale` and
    /// `collector_error`). An unknown figure is never zero (spec 6, fixture 04).
    public let value: Double?
    public let sampleUnixMs: UInt64?
    public let denominator: String?
    public let subjectLabel: String

    public init?(node: Node, namespace ns: MetricsNamespace) {
        typealias P = MetricsPropertyID
        guard node.nodeType == ns.gauge,
              let axisValue = node.getProperty(ns.property(P.primaryAxis)),
              let axis = try? parseMetricsAxis(ns, axisValue),
              let state = metricsString(node.getProperty(ns.property(P.metricState))).flatMap(MetricsState.init(rawValue:)) else {
            return nil
        }
        self.nodeID = node.id
        self.label = metricsString(node.getProperty(.label)) ?? ""
        self.summary = metricsString(node.getProperty(.valueDescription)) ?? ""
        self.axis = axis
        self.state = state
        self.value = metricsFloat(node.getProperty(ns.property(P.metricValue)))
        self.sampleUnixMs = metricsUInt(node.getProperty(ns.property(P.sampleUnixMs)))
        self.denominator = metricsString(node.getProperty(ns.property(P.denominator)))
        self.subjectLabel = metricsString(node.getProperty(ns.property(P.subjectLabel))) ?? ""
    }

    /// The value formatted per spec 8.3, or the state in words; never a zero for an unknown figure.
    public var displayText: String {
        guard let value else { return state.word }
        let text = MetricsFormat.value(value, unit: axis.unit)
        return state == .ok ? text : "\(text) (\(state.word))"
    }

    /// The words that complete the figure on screen (spec 5.4, 6): the server's `denominator`, and
    /// the figure's own sample time, named as the last good value while the gauge is `stale` or
    /// `collector_error`. `nil` when there is neither. The sample time is the source read time,
    /// never a client clock.
    public func detailText(utcOffsetSeconds: Int32) -> String? {
        var parts: [String] = []
        if let denominator { parts.append(denominator) }
        if value != nil, let sampleUnixMs {
            let time = MetricsFormat.clock(unixMilliseconds: sampleUnixMs, utcOffsetSeconds: utcOffsetSeconds)
            parts.append(state == .ok ? "sampled \(time)" : "last good value sampled \(time)")
        }
        return parts.isEmpty ? nil : parts.joined(separator: ", ")
    }

    /// Filled share of a `share` gauge in [0, 1], or `nil` when there is no figure or the axis is
    /// not a share (a non-share gauge is drawn as a number, spec 6).
    public var shareFraction: Double? {
        guard let value, let max = axis.rangeMax, axis.intent == .share, max > 0 else { return nil }
        return Swift.min(1, Swift.max(0, value / max))
    }
}

// MARK: - Plot geometry

public struct MetricsPlotPoint: Equatable, Sendable {
    public var x: Double
    public var y: Double

    public init(x: Double, y: Double) {
        self.x = x
        self.y = y
    }
}

/// A gap's horizontal span: from its own offset to the next item of its series, or to the right
/// edge while it is ongoing (spec 5.2).
public struct MetricsGapSpan: Equatable, Sendable {
    public var startX: Double
    public var endX: Double
    public var reason: GapReason
    /// Whether the series has a value before the gap and one after it.
    public var isInLine = false
}

public struct MetricsPlotSeries: Equatable, Sendable {
    public let seriesID: ItemId
    public let axis: MetricsSeriesAxis
    /// Polylines; consecutive segments are separated by at least one gap (or by the left edge).
    public var segments: [[MetricsPlotPoint]]
    public var gaps: [MetricsGapSpan]
}

/// A value axis's local range (spec 5.4: intent is meaning, the range is the client's).
public struct MetricsAxisRange: Equatable, Sendable {
    public let lower: Double
    public let upper: Double

    /// `share`: its stated range; `zero_based`: zero to the largest shown value (never below it);
    /// `signed`: a range that includes zero and every shown value.
    public static func choose(for axis: MetricsAxis, shown: [Double]) -> MetricsAxisRange {
        switch axis.intent {
        case .share:
            return MetricsAxisRange(lower: 0, upper: axis.rangeMax ?? 1)
        case .zeroBased:
            let top = shown.max() ?? 0
            return MetricsAxisRange(lower: 0, upper: top > 0 ? top : 1)
        case .signed:
            let low = Swift.min(0, shown.min() ?? 0)
            let high = Swift.max(0, shown.max() ?? 0)
            return low == high ? MetricsAxisRange(lower: -1, upper: 1) : MetricsAxisRange(lower: low, upper: high)
        }
    }

    /// Normalized height in [0, 1] of `value` (0 at `lower`).
    public func fraction(_ value: Double) -> Double {
        upper > lower ? (value - lower) / (upper - lower) : 0
    }
}

public struct MetricsPlotLayout: Equatable, Sendable {
    public let width: Double
    public let height: Double
    /// Offset at the left and right edges of the plot (right = the graph's newest offset).
    public let leftOffset: Int64
    public let rightOffset: Int64
    public let primaryRange: MetricsAxisRange
    public let secondaryRange: MetricsAxisRange?
    public let series: [MetricsPlotSeries]

    /// Lays `graph` out in a `width` x `height` plot (y grows upward from 0). `rightOffset` lets a
    /// scroll animation trail the newest offset; it is clamped to it, so nothing right of the newest
    /// sample is ever drawn. `axisEnd` is where the time axis of the figure ends that this graph is
    /// a part of, in place of its own newest offset.
    ///
    /// One clipping rule for both edges: each series draws the part of its trace that lies inside
    /// the window [left, right] (`trace(_:left:right:)`), and each axis range is chosen from exactly
    /// those drawn values. Each segment then keeps at most four points per whole pixel column
    /// (first, lowest, highest, last), which keeps every extreme and both edge points and never
    /// bridges a gap.
    public init(graph: MetricsGraphSnapshot, width: Double, height: Double, rightOffset: UInt64? = nil, axisEnd: UInt64? = nil) {
        self.width = Swift.max(0, width)
        self.height = Swift.max(0, height)
        let (left, right) = Self.edges(of: graph, rightOffset: rightOffset, axisEnd: axisEnd)
        self.leftOffset = left
        self.rightOffset = right
        let traces = graph.series.map { Self.trace($0, left: left, right: right) }
        // The range follows the drawn geometry: values inside the window and the values at the
        // edges where a segment is clipped, never a raw value outside the window.
        func shownValues(_ axis: MetricsSeriesAxis) -> [Double] {
            zip(graph.series, traces).filter { $0.0.axis == axis }.flatMap { $0.1.segments.flatMap { $0.map(\.value) } }
        }
        let primaryRange = MetricsAxisRange.choose(for: graph.primaryAxis, shown: shownValues(.primary))
        let secondaryRange = graph.secondaryAxis.map { MetricsAxisRange.choose(for: $0, shown: shownValues(.secondary)) }
        self.primaryRange = primaryRange
        self.secondaryRange = secondaryRange
        let span = Double(Swift.max(1, right - left))
        let plotWidth = self.width
        let plotHeight = self.height
        // Edge offsets map to exactly 0 and `plotWidth` (d / d is exactly 1).
        func x(_ offset: Int64) -> Double {
            (Double(offset - left) / span) * plotWidth
        }
        self.series = zip(graph.series, traces).map { series, trace in
            let range = series.axis == .secondary ? (secondaryRange ?? primaryRange) : primaryRange
            return MetricsPlotSeries(
                seriesID: series.seriesID,
                axis: series.axis,
                segments: trace.segments.map { segment in
                    Self.decimate(segment.map { MetricsPlotPoint(x: x($0.offset), y: range.fraction($0.value) * plotHeight) })
                },
                gaps: trace.gaps.map { MetricsGapSpan(startX: x($0.start), endX: x($0.end), reason: $0.reason, isInLine: $0.inLine) }
            )
        }
    }

    /// A point of a series' trace on the timeline, before scaling.
    struct TracePoint: Equatable {
        var offset: Int64
        var value: Double
    }

    /// A series' trace inside [left, right], on the timeline.
    struct Trace {
        /// Polylines; consecutive ones are separated by at least one gap.
        var segments: [[TracePoint]] = []
        var gaps: [(start: Int64, end: Int64, reason: GapReason, inLine: Bool)] = []
    }

    /// The part of `series`' trace inside the window [left, right]: the clip shared by both edges.
    ///
    /// - A segment joins two consecutive values; after a gap, and for the oldest retained item, a
    ///   value has no segment before it, so nothing is ever drawn across a gap (spec 5.2, section
    ///   11's worked example).
    /// - `instant` (a level at its offset, spec 5.2): a straight line between consecutive values. A
    ///   segment crossing the left or right edge is cut there at the linearly interpolated height,
    ///   and one spanning the whole window is drawn edge to edge. That is the same line clipped to
    ///   the plot; the edge value is geometry only, never a reading.
    /// - `interval` (the mean over (previous item's offset, its offset], spec 5.2): a step held at
    ///   the value over (previous value's offset, its offset], cut at either edge, including a step
    ///   that spans the whole window.
    /// - A gap lasts from its offset until the next item, or to the right edge while ongoing (spec
    ///   5.2): its intersection with the window is drawn, never bridged and never a zero.
    /// - Spans keep their spec-5.2 ends at both edges: a value exactly at either edge is drawn, a
    ///   gap [its offset, next item) that ends exactly at the left edge is not, an `interval` step
    ///   (previous, offset] that starts exactly at the right edge is not, and nothing beyond the
    ///   right edge is drawn.
    static func trace(_ series: MetricsSeriesSnapshot, left: Int64, right: Int64) -> Trace {
        var trace = Trace()
        var current: [TracePoint] = []
        let samples = series.samples
        items: for (index, sample) in samples.enumerated() {
            let offset = Int64(sample.offset)
            switch sample {
            case .value(_, let v):
                // The span of a value ends at its offset: one left of the window shows nothing.
                guard offset >= left else { continue }
                var previous: TracePoint?
                if index > 0, case .value(let p, let pv) = samples[index - 1] {
                    previous = TracePoint(offset: Int64(p), value: pv)
                }
                if offset > right {
                    // The first item beyond the right edge (the edge trails the newest offset during
                    // a scroll animation): only the part of its segment left of the edge is drawn.
                    guard let previous, previous.offset < right else { break items }
                }
                let point = TracePoint(offset: offset, value: v)
                switch series.kind {
                case .interval:
                    if let previous { current.append(TracePoint(offset: Swift.max(left, previous.offset), value: v)) }
                    current.append(TracePoint(offset: Swift.min(offset, right), value: v))
                case .instant:
                    if let previous, previous.offset < left, offset > left {
                        current.append(TracePoint(offset: left, value: Self.interpolate(previous, point, at: left)))
                    }
                    if offset <= right {
                        current.append(point)
                    } else if let previous {
                        current.append(TracePoint(offset: right, value: Self.interpolate(previous, point, at: right)))
                    }
                }
                if offset > right { break items }
            case .gap(_, let reason):
                if offset > right { break items }
                let next = index + 1 < samples.count ? Int64(samples[index + 1].offset) : nil
                if let next, next <= left { continue }
                if !current.isEmpty {
                    trace.segments.append(current)
                    current = []
                }
                trace.gaps.append((start: Swift.max(left, offset), end: Swift.min(next ?? right, right), reason: reason, inLine: series.line?.contains(offset) == true))
            }
        }
        if !current.isEmpty { trace.segments.append(current) }
        return trace
    }

    /// The height at `offset` of the straight line from `a` to `b` (`a.offset < offset < b.offset`).
    static func interpolate(_ a: TracePoint, _ b: TracePoint, at offset: Int64) -> Double {
        a.value + (b.value - a.value) * (Double(offset - a.offset) / Double(b.offset - a.offset))
    }

    /// Keeps the first, lowest, highest and last point of each whole pixel column.
    static func decimate(_ points: [MetricsPlotPoint]) -> [MetricsPlotPoint] {
        guard points.count > 4 else { return points }
        var out: [MetricsPlotPoint] = []
        var column: [MetricsPlotPoint] = []
        var columnIndex = Int.min
        func flush() {
            guard let first = column.first, let last = column.last else { return }
            if column.count <= 4 {
                out.append(contentsOf: column)
            } else {
                let low = column.min { $0.y < $1.y }!
                let high = column.max { $0.y < $1.y }!
                let extremes = [low, high].sorted { $0.x < $1.x }
                out.append(first)
                for point in extremes where point != first && point != last { out.append(point) }
                out.append(last)
            }
            column = []
        }
        for point in points {
            let index = Int(point.x.rounded(.down))
            if index != columnIndex {
                flush()
                columnIndex = index
            }
            column.append(point)
        }
        flush()
        return out
    }

    /// The offset under a local crosshair at `x` (nothing is sent).
    public func offset(atX x: Double) -> Int64 {
        Self.offset(atX: x, width: width, edges: (leftOffset, rightOffset))
    }

    /// The offsets at a plot's two edges, without laying anything out: all a crosshair needs of
    /// the time axis (PX-073-G19).
    public static func edges(
        of graph: MetricsGraphSnapshot, rightOffset: UInt64? = nil, axisEnd: UInt64? = nil
    ) -> (left: Int64, right: Int64) {
        let newest = axisEnd ?? graph.newestOffset ?? 0
        let right = Int64(Swift.min(rightOffset ?? newest, newest))
        return (right - Int64(graph.windowMs), right)
    }

    /// The offset at `x` of a plot `width` wide whose time axis ends at `edges`.
    public static func offset(atX x: Double, width: Double, edges: (left: Int64, right: Int64)) -> Int64 {
        guard width > 0 else { return edges.right }
        return edges.left + Int64((Swift.min(Swift.max(0, x), width) / width * Double(edges.right - edges.left)).rounded())
    }
}

// MARK: - Accessibility wording (A2)

public enum MetricsAccessibility {
    /// A2 series element label: `series_label`, with `subject_label` where it adds information.
    public static func seriesLabel(_ series: MetricsSeriesSnapshot) -> String {
        let subject = series.subjectLabel
        if subject.isEmpty || subject == "host" || series.label.localizedCaseInsensitiveContains(subject) {
            return series.label
        }
        return "\(series.label), \(subject)"
    }

    /// The words for one item: a value per spec 8.3 (with its denominator), or a gap's word and
    /// duration (the word alone while it is ongoing), followed by its sample time.
    public static func itemText(
        _ series: MetricsSeriesSnapshot,
        at index: Int,
        epochUnixMs: UInt64,
        utcOffsetSeconds: Int32
    ) -> String {
        let sample = series.samples[index]
        let time = MetricsFormat.sampleClock(
            epochUnixMs: epochUnixMs, offset: Int64(sample.offset), utcOffsetSeconds: utcOffsetSeconds
        )
        switch sample {
        case .value(_, let v):
            let text = MetricsFormat.value(v, unit: series.unit)
            let complete = series.denominator.map { "\(text) \($0)" } ?? text
            return time.map { "\(complete), sampled \($0)" } ?? "\(complete), sample time unknown"
        case .gap(let offset, let reason):
            let next = index + 1 < series.samples.count ? series.samples[index + 1].offset : nil
            let words = MetricsFormat.gap(reason, durationMilliseconds: next.map { $0 - offset })
            return time.map { "\(words), since \($0)" } ?? "\(words), start time unknown"
        }
    }

    /// A2 series element value: its newest item, or `no samples`.
    public static func seriesValue(_ series: MetricsSeriesSnapshot, epochUnixMs: UInt64, utcOffsetSeconds: Int32) -> String {
        guard !series.samples.isEmpty else { return "no samples" }
        return itemText(series, at: series.samples.count - 1, epochUnixMs: epochUnixMs, utcOffsetSeconds: utcOffsetSeconds)
    }

    /// A2 axis element: its unit and, for `share`, its range.
    public static func axisText(_ axis: MetricsAxis) -> String {
        switch axis.intent {
        case .share:
            let top = MetricsFormat.value(axis.rangeMax ?? 0, unit: axis.unit)
            let bottom = MetricsFormat.value(0, unit: axis.unit)
            return "\(axis.unit.spokenName), \(bottom) to \(top)"
        case .zeroBased:
            return "\(axis.unit.spokenName), from zero"
        case .signed:
            return "\(axis.unit.spokenName), signed"
        }
    }
}
