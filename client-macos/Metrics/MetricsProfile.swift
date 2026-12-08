//
// MetricsProfile.swift
// Metrics
//
// Client side of the retained metrics-visualization profile `io.github.aizlabs.srui.metrics/1`
// (PX-071 `docs/process-explorer/design/metrics-profile.md` sections 3-7, 10; D1 §6.4, §6.5, §11,
// §11.1, §15, §26): the canonical name, the section 7.1 limits, the type and property local IDs,
// the closed token sets and the rule IDs a capable client reports as
// `metrics_profile_violation:<rule>`.
//
// Normative requirement: this target must NEVER import AppKit or Cocoa (spec 10.4). Every rule is
// a closed check over SRUI values, so a capable client runs it in tests without a window.
//

import Foundation
import SemanticModel

/// The profile's identity and limits (spec 3.1, 7.1). Raising a limit is a new major (N3).
public enum MetricsProfile {
    /// Canonical profile name without the major version (spec 3.1, decision A1).
    public static let name = "io.github.aizlabs.srui.metrics"
    /// The one major this client implements (spec 3.2 N3).
    public static let version: UInt32 = 1
    /// Canonical profile URI, as offered in `ClientHello.profiles` and mapped in
    /// `extension_namespaces` (spec 3.1, 3.2 N2).
    public static let uri = "io.github.aizlabs.srui.metrics/1"
    /// `io.github.aizlabs.srui.metrics/1`.
    public static let profileV1 = Profile(uncheckedName: name, version: version)

    /// D1: descriptors per `SeriesSet`.
    public static let maxSeriesPerGraph = 18
    /// S3: `SampleSeries` slots per graph, fixed at creation.
    public static let slotsPerGraph = 18
    /// T6: items per `SampleSeries` at every operation boundary.
    public static let maxSamplesPerSeries: UInt64 = 900
    /// G1: `window_ms` bounds.
    public static let minWindowMs: UInt64 = 1_000
    public static let maxWindowMs: UInt64 = 900_000
    /// D1/U1: `interval_ms` bounds.
    public static let minIntervalMs: UInt64 = 50
    public static let maxIntervalMs: UInt64 = 300_000
    /// T1: sample offsets are below 2^40.
    public static let maxOffset: UInt64 = 1 << 40
    /// T2: largest sample magnitude.
    public static let maxAbsValue: Double = 1e18
    /// S4: `SeriesGraph` nodes created over a session's lifetime.
    public static let maxGraphsPerSession = 16
    /// S4: live `Gauge` nodes.
    public static let maxGauges = 64
    /// G1, S2, D1, U1 string bounds in UTF-8 bytes.
    public static let maxLabelBytes = 64
    public static let maxSummaryBytes = 512
    public static let maxSeriesLabelBytes = 32
    public static let maxSubjectLabelBytes = 64
    public static let maxDenominatorBytes = 64
    /// F3: Series cell bytes.
    public static let maxSeriesCellBytes = 14
    /// F3: Value cell bytes.
    public static let maxValueCellBytes = 17
    /// Most disjoint series-id intervals a client ledger keeps (D1 history); the Rust SDK's
    /// `MAX_LEDGER_INTERVALS`. Beyond it a transaction is refused fail-closed as a generic limit.
    public static let maxLedgerIntervals = 65_536
}

/// Profile type local IDs (spec 4.1). Type and property local IDs are separate spaces.
public enum MetricsTypeID {
    public static let gauge: UInt32 = 1
    public static let seriesGraph: UInt32 = 2
    public static let seriesSet: UInt32 = 3
    public static let sampleSeries: UInt32 = 4
    public static let axisSpec: UInt32 = 5
}

/// Profile property local IDs (spec 4.2).
public enum MetricsPropertyID {
    public static let unit: UInt32 = 1
    public static let metricState: UInt32 = 2
    public static let metricValue: UInt32 = 3
    public static let axisIntent: UInt32 = 4
    public static let rangeMin: UInt32 = 5
    public static let rangeMax: UInt32 = 6
    public static let denominator: UInt32 = 7
    public static let sampleUnixMs: UInt32 = 8
    public static let intervalMs: UInt32 = 9
    public static let subjectKey: UInt32 = 10
    public static let subjectLabel: UInt32 = 11
    public static let epochUnixMs: UInt32 = 12
    public static let windowMs: UInt32 = 13
    public static let primaryAxis: UInt32 = 14
    public static let secondaryAxis: UInt32 = 15
    public static let sampleModels: UInt32 = 16
    public static let seriesKey: UInt32 = 17
    public static let seriesLabel: UInt32 = 18
    public static let seriesAxis: UInt32 = 19
    public static let samplesModel: UInt32 = 20
    public static let sampleKind: UInt32 = 21
}

/// The session-assigned namespace of the profile (§6.4). A client never assumes the number; it is
/// whatever `ServerWelcome.extension_namespaces` maps the URI to (spec 3.2 N1, fixture 06).
public struct MetricsNamespace: Hashable, Sendable, CustomStringConvertible {
    public let id: UInt32

    /// Wraps a session-assigned namespace; `nil` for 0, the Standard Widget Profile (§6.4).
    public init?(_ id: UInt32) {
        guard id != 0 else { return nil }
        self.id = id
    }

    public func type(_ localID: UInt32) -> TypeRef {
        TypeRef(namespaceID: id, localID: localID)
    }

    public func property(_ localID: UInt32) -> PropertyRef {
        PropertyRef(namespaceID: id, localID: localID)
    }

    public var gauge: TypeRef { type(MetricsTypeID.gauge) }
    public var seriesGraph: TypeRef { type(MetricsTypeID.seriesGraph) }
    public var seriesSet: TypeRef { type(MetricsTypeID.seriesSet) }
    public var sampleSeries: TypeRef { type(MetricsTypeID.sampleSeries) }
    public var axisSpec: TypeRef { type(MetricsTypeID.axisSpec) }

    public var description: String { "MetricsNamespace(\(id))" }
}

/// Units (spec 5.4, D2/G2). Bits per second do not exist; an unknown unit is refused, never guessed.
public enum MetricsUnit: String, CaseIterable, Sendable {
    case percent
    case bytes
    case bytesPerSecond = "bytes_per_second"
    case operationsPerSecond = "operations_per_second"
    case packetsPerSecond = "packets_per_second"
    case count
    case seconds
    case hertz
    case degreesCelsius = "degrees_celsius"
    case watts

    /// Words a screen reader speaks for the unit (A2 axis unit), independent of the locale.
    public var spokenName: String {
        switch self {
        case .percent: return "percent"
        case .bytes: return "bytes"
        case .bytesPerSecond: return "bytes per second"
        case .operationsPerSecond: return "operations per second"
        case .packetsPerSecond: return "packets per second"
        case .count: return "count"
        case .seconds: return "seconds"
        case .hertz: return "hertz"
        case .degreesCelsius: return "degrees Celsius"
        case .watts: return "watts"
        }
    }
}

/// `sample_kind` (spec 5.2).
public enum MetricsSampleKind: String, Sendable {
    case instant
    case interval
}

/// `axis_intent` (spec 5.4, G2).
public enum MetricsAxisIntent: String, Sendable {
    case share
    case zeroBased = "zero_based"
    case signed
}

/// `metric_state` of a `Gauge` (spec 6, U1).
public enum MetricsState: String, CaseIterable, Sendable {
    case ok
    case warmingUp = "warming_up"
    case unavailable
    case denied
    case notProvided = "not_provided"
    case noneConfigured = "none_configured"
    case collectorError = "collector_error"
    case stale
    case paused

    /// The state in words (spec 8.2 gap words, decision A6), so a gauge reads like a graph gap.
    public var word: String {
        switch self {
        case .ok: return "ok"
        case .warmingUp: return GapReason.warmingUp.word
        case .unavailable: return GapReason.unavailable.word
        case .denied: return GapReason.denied.word
        case .notProvided: return GapReason.notProvided.word
        case .noneConfigured: return GapReason.noneConfigured.word
        case .collectorError: return GapReason.collectorError.word
        case .stale: return GapReason.stale.word
        case .paused: return GapReason.paused.word
        }
    }
}

/// A gap reason: a `SampleSeries` item whose value is this uint64 code (spec 5.2, T2).
public enum GapReason: UInt64, CaseIterable, Sendable {
    case warmingUp = 1
    case unavailable = 2
    case denied = 3
    case notProvided = 4
    case noneConfigured = 5
    case collectorError = 6
    case stale = 7
    case paused = 8

    /// The fallback word (spec 5.2 table, decision A6).
    public var word: String {
        switch self {
        case .warmingUp: return "warming up"
        case .unavailable: return "unavailable"
        case .denied: return "denied"
        case .notProvided: return "not provided"
        case .noneConfigured: return "unconfigured"
        case .collectorError: return "error"
        case .stale: return "stale"
        case .paused: return "paused"
        }
    }
}

/// A rule ID of spec 10.1, reported as `metrics_profile_violation:<rule>`.
public enum MetricsRule: String, CaseIterable, Sendable {
    case N1, S1, S2, S3, S4, G1, G2, D1, D2, D3, D4, T1, T2, T3, T4, T5, T6, T7, U1, U2
}

/// A refused profile rule (spec 10.2). The rule is the contract; the detail is not.
public struct MetricsViolation: Error, Equatable, Sendable, CustomStringConvertible {
    public let rule: MetricsRule
    public let detail: String

    public init(_ rule: MetricsRule, _ detail: String) {
        self.rule = rule
        self.detail = detail
    }

    /// `metrics_profile_violation:<rule>: <detail>`, the Rust SDK's exact prefix.
    public var description: String {
        "metrics_profile_violation:\(rule.rawValue): \(detail)"
    }
}
