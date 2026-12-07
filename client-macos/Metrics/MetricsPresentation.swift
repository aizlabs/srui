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
// right edge is the graph's newest offset (no extrapolation, no client clock; spec 5.7); eviction
// is the server's, so the layout only decimates what it draws.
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

    /// Lays `graph` out in a `width` x `height` plot (y grows upward from 0). Each segment keeps at
    /// most four points per whole pixel column (first, lowest, highest, last), which keeps every
    /// extreme and never bridges a gap. `rightOffset` lets a scroll animation trail the newest
    /// offset; it is clamped to it, so nothing right of the newest sample is ever drawn.
    public init(graph: MetricsGraphSnapshot, width: Double, height: Double, rightOffset: UInt64? = nil) {
        self.width = Swift.max(0, width)
        self.height = Swift.max(0, height)
        let newest = graph.newestOffset ?? 0
        let right = Int64(Swift.min(rightOffset ?? newest, newest))
        let left = right - Int64(graph.windowMs)
        self.leftOffset = left
        self.rightOffset = right
        func visibleValues(_ axis: MetricsSeriesAxis) -> [Double] {
            graph.series.filter { $0.axis == axis }.flatMap { series -> [Double] in
                var shown = series.samples.compactMap { sample -> Double? in
                    if case .value(let offset, let v) = sample, Int64(offset) >= left, Int64(offset) <= right { return v }
                    return nil
                }
                // The interval value whose span crosses the right edge is drawn up to it, so it
                // also takes part in choosing the range.
                if let crossing = Self.intervalCrossing(series, right: right) { shown.append(crossing.value) }
                return shown
            }
        }
        let primaryRange = MetricsAxisRange.choose(for: graph.primaryAxis, shown: visibleValues(.primary))
        let secondaryRange = graph.secondaryAxis.map { MetricsAxisRange.choose(for: $0, shown: visibleValues(.secondary)) }
        self.primaryRange = primaryRange
        self.secondaryRange = secondaryRange
        let span = Double(Swift.max(1, right - left))
        let plotWidth = self.width
        let plotHeight = self.height
        func x(_ offset: UInt64) -> Double {
            (Double(Int64(offset) - left) / span) * plotWidth
        }
        self.series = graph.series.map { series in
            let range = series.axis == .secondary ? (secondaryRange ?? primaryRange) : primaryRange
            var segments: [[MetricsPlotPoint]] = []
            var current: [MetricsPlotPoint] = []
            var gaps: [MetricsGapSpan] = []
            let samples = series.samples
            for (index, sample) in samples.enumerated() {
                if Int64(sample.offset) > right {
                    // The first item beyond the right edge (the edge trails the newest offset during
                    // a scroll animation). An `interval` value covers (previous value, its offset]
                    // (spec 5.2), so the part of its span inside the window is drawn, clamped to
                    // the right edge. An `instant` value, a gap, and a value after a gap begin at
                    // their own offset and are not drawn yet.
                    if let crossing = Self.intervalCrossing(series, right: right) {
                        let y = range.fraction(crossing.value) * plotHeight
                        current.append(MetricsPlotPoint(x: Swift.max(0, x(crossing.start)), y: y))
                        current.append(MetricsPlotPoint(x: plotWidth, y: y))
                    }
                    break
                }
                switch sample {
                case .value(let offset, let v):
                    guard Int64(offset) >= left else { continue }
                    let y = range.fraction(v) * plotHeight
                    // An `interval` value is the mean over the interval that ends at its offset and
                    // starts at the previous item's offset (spec 5.2): it is held as a step over
                    // (previous, offset]. After a gap, or for the oldest retained item, the step
                    // starts at its own offset: the gap already covers that span until this item
                    // (5.2), and no step is ever drawn across a gap (section 11's worked example).
                    if series.kind == .interval, index > 0, case .value(let previous, _) = samples[index - 1] {
                        current.append(MetricsPlotPoint(x: Swift.max(0, x(previous)), y: y))
                    }
                    current.append(MetricsPlotPoint(x: x(offset), y: y))
                case .gap(let offset, let reason):
                    // A gap lasts from its offset until the next item of its series, or to the
                    // right edge while ongoing (spec 5.2): draw its intersection with the window,
                    // so a gap that began left of the window still covers the part inside it.
                    let next = index + 1 < samples.count ? Int64(samples[index + 1].offset) : nil
                    if let next, next <= left { continue }
                    if !current.isEmpty {
                        segments.append(current)
                        current = []
                    }
                    let start = Swift.max(0, x(offset))
                    let end = next.map { Swift.min(plotWidth, x(UInt64($0))) } ?? plotWidth
                    gaps.append(MetricsGapSpan(startX: start, endX: end, reason: reason))
                }
            }
            if !current.isEmpty { segments.append(current) }
            return MetricsPlotSeries(
                seriesID: series.seriesID,
                axis: series.axis,
                segments: segments.map { Self.decimate($0) },
                gaps: gaps
            )
        }
    }

    /// The `interval` value whose span (previous value's offset, its offset] crosses `right`: the
    /// first item beyond `right`, when it and the item before it are values and that earlier value
    /// lies strictly left of `right`. `nil` for an `instant` series, and when the item beyond the
    /// edge is a gap or follows a gap (no step is drawn across a gap).
    static func intervalCrossing(_ series: MetricsSeriesSnapshot, right: Int64) -> (start: UInt64, value: Double)? {
        guard series.kind == .interval,
              let before = series.sampleIndex(atOrBefore: right), before + 1 < series.samples.count,
              case .value(let start, _) = series.samples[before],
              case .value(_, let value) = series.samples[before + 1],
              Int64(start) < right else {
            return nil
        }
        return (start, value)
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
        let span = Double(rightOffset - leftOffset)
        guard width > 0 else { return rightOffset }
        return leftOffset + Int64((Swift.min(Swift.max(0, x), width) / width * span).rounded())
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
