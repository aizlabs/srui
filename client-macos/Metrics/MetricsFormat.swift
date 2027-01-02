//
// MetricsFormat.swift
// Metrics
//
// Normative formatting of the metrics profile (spec 8.2 F3/F4, 8.3), byte-identical to the Rust
// SDK's `srui_sdk::metrics::format`: the same table produces fallback Value cells, the server's
// sentences and the values a capable client reads aloud, so a VoiceOver user hears the same text
// with or without the profile. Fixture 02 holds the parity tables; fixture 07 the Series cells.
// Axis tick labels are local presentation and are not formatted here.
//
// Normative requirement: this target must NEVER import AppKit or Cocoa.
//

import Foundation

public enum MetricsFormat {
    private static let si = ["k", "M", "G", "T", "P", "E"]
    private static let iec = ["Ki", "Mi", "Gi", "Ti", "Pi", "Ei"]

    /// `%.Nf` of the exact binary value: printf rounds the exact value, so a tie (an exactly
    /// representable midpoint such as 0.25) goes to even, as Rust's `format!("{:.N}")` does.
    private static func fixed(_ value: Double, decimals: Int) -> String {
        String(format: "%.\(decimals)f", value)
    }

    /// Rounds |v| to `baseDecimals` and, when the rounded result reaches `baseLimit`, scales by whole
    /// powers of `step` until the one-decimal result is below `step` (spec 8.3).
    private static func scaled(
        _ v: Double,
        step: Double,
        prefixes: [String],
        baseLimit: Double,
        baseDecimals: Int
    ) -> (number: String, prefix: String) {
        let magnitude = Swift.abs(v)
        var text = fixed(magnitude, decimals: baseDecimals)
        var prefix = ""
        if (Double(text) ?? 0) >= baseLimit {
            var divisor = 1.0
            for (index, candidate) in prefixes.enumerated() {
                // Exact: every power of 1000 and 1024 up to the sixth is representable.
                divisor *= step
                text = fixed(magnitude / divisor, decimals: 1)
                prefix = candidate
                if (Double(text) ?? 0) < step || index == prefixes.count - 1 {
                    break
                }
            }
        }
        // A value that rounds to zero has no sign (`-0.0` and `-0.04` give `0.0`).
        let sign = v < 0 && (Double(text) ?? 0) != 0 ? "-" : ""
        return (sign + text, prefix)
    }

    /// Formats a sample value with its unit (spec 8.3). At most 17 bytes for |v| <= 10^18.
    public static func value(_ v: Double, unit: MetricsUnit) -> String {
        switch unit {
        case .bytes, .bytesPerSecond:
            let (number, prefix) = scaled(v, step: 1024, prefixes: iec, baseLimit: 1024, baseDecimals: 0)
            return "\(number) \(prefix)B\(unit == .bytesPerSecond ? "/s" : "")"
        case .hertz, .watts:
            let (number, prefix) = scaled(v, step: 1000, prefixes: si, baseLimit: 1000, baseDecimals: 1)
            return "\(number) \(prefix)\(unit == .hertz ? "Hz" : "W")"
        case .count:
            let (number, prefix) = scaled(v, step: 1000, prefixes: si, baseLimit: 10_000, baseDecimals: 0)
            return number + prefix
        case .percent, .operationsPerSecond, .packetsPerSecond, .seconds, .degreesCelsius:
            let (number, prefix) = scaled(v, step: 1000, prefixes: si, baseLimit: 10_000, baseDecimals: 1)
            let suffix: String
            switch unit {
            case .percent: suffix = "%"
            case .operationsPerSecond: suffix = " ops/s"
            case .packetsPerSecond: suffix = " packets/s"
            case .seconds: suffix = " s"
            default: suffix = " \u{00B0}C"
            }
            return number + prefix + suffix
        }
    }

    /// The widest texts `value` has for a figure of `unit` at any magnitude up to its largest
    /// prefix, as far as digits are as wide as one another: one per prefix, to be measured in the
    /// font they are drawn in. A figure on a `share` axis is never above `rangeMax`.
    public static func widestValues(unit: MetricsUnit, rangeMax: Double? = nil) -> [String] {
        switch unit {
        case .bytes, .bytesPerSecond:
            return [value(1023, unit: unit)]
                + (1...iec.count).map { value(1023.9 * pow(1024, Double($0)), unit: unit) }
        case .percent:
            return [value(rangeMax ?? 9999.9, unit: unit)]
        default:
            return [value(9999, unit: unit), value(9999.9, unit: unit)]
                + (1...si.count).map { value(999.9 * pow(1000, Double($0)), unit: unit) }
        }
    }

    /// A gap duration, truncated to whole units (spec 8.2 F4): `Ns` below a minute, `Nm` below an
    /// hour, `Nh` below 100 hours, otherwise `>99h`.
    public static func duration(milliseconds ms: UInt64) -> String {
        let seconds = ms / 1000
        if seconds < 60 { return "\(seconds)s" }
        if seconds < 3600 { return "\(seconds / 60)m" }
        if seconds < 100 * 3600 { return "\(seconds / 3600)h" }
        return ">99h"
    }

    /// `HH:MM:SS` of a Unix-millisecond instant at a fixed offset from UTC (spec 8.2 F3 Time cell).
    public static func clock(unixMilliseconds: UInt64, utcOffsetSeconds: Int32 = 0) -> String {
        let seconds = Int64(unixMilliseconds / 1000) + Int64(utcOffsetSeconds)
        let ofDay = ((seconds % 86_400) + 86_400) % 86_400
        return String(format: "%02lld:%02lld:%02lld", ofDay / 3600, (ofDay / 60) % 60, ofDay % 60)
    }

    /// Drawn in place of a time that is not a representable instant (see `sampleClock`).
    public static let unknownClock = "--:--:--"

    /// `HH:MM:SS` of `epoch_unix_ms + offset`, or `nil` when that sum is not a representable
    /// uint64 instant (or lies before the epoch's zero). The profile bounds the epoch only below
    /// (G1: > 0) and the offset only to [0, 2^40) (T1), so a server may legally publish an epoch
    /// near 2^64 whose sample times overflow; presentation never traps on it.
    public static func sampleClock(epochUnixMs: UInt64, offset: Int64, utcOffsetSeconds: Int32 = 0) -> String? {
        guard offset >= 0 else {
            let (instant, underflow) = epochUnixMs.subtractingReportingOverflow(offset.magnitude)
            return underflow ? nil : clock(unixMilliseconds: instant, utcOffsetSeconds: utcOffsetSeconds)
        }
        let (instant, overflow) = epochUnixMs.addingReportingOverflow(UInt64(offset))
        return overflow ? nil : clock(unixMilliseconds: instant, utcOffsetSeconds: utcOffsetSeconds)
    }

    /// The fallback Series cell (spec 8.2 F3): the label when it is at most 14 bytes, otherwise the
    /// longest prefix of whole Unicode scalars of at most 7 UTF-8 bytes, `…`, and the longest
    /// suffix of whole scalars of at most 4 bytes. Scalar boundaries, not graphemes (decision A9).
    public static func seriesCell(_ label: String) -> String {
        let scalars = Array(label.unicodeScalars)
        let total = label.utf8.count
        if total <= MetricsProfile.maxSeriesCellBytes {
            return label
        }
        var prefix = String.UnicodeScalarView()
        var prefixBytes = 0
        for scalar in scalars {
            let width = String(scalar).utf8.count
            if prefixBytes + width > 7 { break }
            prefix.append(scalar)
            prefixBytes += width
        }
        var suffix: [Unicode.Scalar] = []
        var suffixBytes = 0
        for scalar in scalars.reversed() {
            let width = String(scalar).utf8.count
            if suffixBytes + width > 4 { break }
            suffix.insert(scalar, at: 0)
            suffixBytes += width
        }
        var out = String(prefix)
        out.append("\u{2026}")
        out.unicodeScalars.append(contentsOf: suffix)
        return out
    }

    /// A gap's words (spec 8.2 F4): the word alone while the gap is ongoing, else word and duration.
    public static func gap(_ reason: GapReason, durationMilliseconds: UInt64?) -> String {
        guard let ms = durationMilliseconds else { return reason.word }
        return "\(reason.word) \(duration(milliseconds: ms))"
    }
}
