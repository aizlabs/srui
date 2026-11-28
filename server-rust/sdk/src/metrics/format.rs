//! Normative formatting of the metrics profile (spec 8.2 F3/F4, 8.3).
//!
//! The same functions produce the fallback `Value` cells, the server's sentences and the values a
//! capable client reads aloud, so a VoiceOver user hears the same text with or without the
//! profile. Fixture 02 holds the parity tables; fixture 07 the Series-cell table.

use super::{GapReason, Unit, MAX_SERIES_CELL_BYTES};

const SI: [&str; 6] = ["k", "M", "G", "T", "P", "E"];
const IEC: [&str; 6] = ["Ki", "Mi", "Gi", "Ti", "Pi", "Ei"];

/// Rounds `|v|` to `base_decimals` (ties to even on the exact binary value) and, when the rounded
/// result reaches `base_limit`, scales by whole powers of `step` until the one-decimal result is
/// below `step` (spec 8.3). Returns the signed number text and the prefix.
fn scaled(
    v: f64,
    step: f64,
    prefixes: &[&'static str; 6],
    base_limit: f64,
    base_decimals: usize,
) -> (String, &'static str) {
    let magnitude = v.abs();
    let mut text = format!("{magnitude:.base_decimals$}");
    let mut prefix = "";
    if parse(&text) >= base_limit {
        let mut divisor = 1.0_f64;
        for (index, candidate) in prefixes.iter().enumerate() {
            // Exact: every power of 1000 and 1024 up to the sixth is representable.
            divisor *= step;
            text = format!("{:.1}", magnitude / divisor);
            prefix = candidate;
            if parse(&text) < step || index == prefixes.len() - 1 {
                break;
            }
        }
    }
    // A value that rounds to zero has no sign (`-0.0` and `-0.04` give `0.0`).
    let sign = if v < 0.0 && parse(&text) != 0.0 {
        "-"
    } else {
        ""
    };
    (format!("{sign}{text}"), prefix)
}

fn parse(text: &str) -> f64 {
    text.parse().expect("formatted float parses")
}

/// Formats a sample value with its unit (spec 8.3). At most 17 bytes for |v| ≤ 10^18.
pub fn format_value(unit: Unit, v: f64) -> String {
    match unit {
        Unit::Bytes | Unit::BytesPerSecond => {
            let (number, prefix) = scaled(v, 1024.0, &IEC, 1024.0, 0);
            let per_second = if unit == Unit::BytesPerSecond {
                "/s"
            } else {
                ""
            };
            format!("{number} {prefix}B{per_second}")
        }
        Unit::Hertz | Unit::Watts => {
            let (number, prefix) = scaled(v, 1000.0, &SI, 1000.0, 1);
            let symbol = if unit == Unit::Hertz { "Hz" } else { "W" };
            format!("{number} {prefix}{symbol}")
        }
        Unit::Count => {
            let (number, prefix) = scaled(v, 1000.0, &SI, 10_000.0, 0);
            format!("{number}{prefix}")
        }
        Unit::Percent
        | Unit::OperationsPerSecond
        | Unit::PacketsPerSecond
        | Unit::Seconds
        | Unit::DegreesCelsius => {
            let (number, prefix) = scaled(v, 1000.0, &SI, 10_000.0, 1);
            let suffix = match unit {
                Unit::Percent => "%",
                Unit::OperationsPerSecond => " ops/s",
                Unit::PacketsPerSecond => " packets/s",
                Unit::Seconds => " s",
                _ => " °C",
            };
            format!("{number}{prefix}{suffix}")
        }
    }
}

/// Formats a gap duration, truncated to whole units (spec 8.2 F4): `Ns` below a minute, `Nm` below
/// an hour, `Nh` below 100 hours, otherwise `>99h`.
pub fn format_duration(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 100 * 3600 {
        format!("{}h", seconds / 3600)
    } else {
        ">99h".to_string()
    }
}

/// Formats `HH:MM:SS` of a Unix-millisecond instant in a fixed presentation offset from UTC
/// (spec 8.2 F3 Time cell: the panel freshness line's time zone).
pub fn format_clock(unix_ms: u64, utc_offset_seconds: i32) -> String {
    let seconds = (unix_ms / 1000) as i64 + i64::from(utc_offset_seconds);
    let of_day = seconds.rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}",
        of_day / 3600,
        (of_day / 60) % 60,
        of_day % 60
    )
}

/// The fallback Series cell (spec 8.2 F3): the label when it is at most 14 bytes, otherwise the
/// longest prefix of whole Unicode scalars of at most 7 UTF-8 bytes, `…`, and the longest suffix of
/// whole scalars of at most 4 bytes. Scalar boundaries, not grapheme clusters (decision A9).
pub fn series_cell(label: &str) -> String {
    if label.len() <= MAX_SERIES_CELL_BYTES {
        return label.to_string();
    }
    let mut prefix_end = 0;
    for (index, ch) in label.char_indices() {
        if index + ch.len_utf8() > 7 {
            break;
        }
        prefix_end = index + ch.len_utf8();
    }
    let mut suffix_start = label.len();
    for (index, _) in label.char_indices().rev() {
        if label.len() - index > 4 {
            break;
        }
        suffix_start = index;
    }
    format!("{}\u{2026}{}", &label[..prefix_end], &label[suffix_start..])
}

/// A gap row's Value cell (spec 8.2 F4): the word alone while the gap is ongoing, else the word
/// and its duration.
pub fn gap_cell(reason: GapReason, duration_ms: Option<u64>) -> String {
    match duration_ms {
        Some(ms) => format!("{} {}", reason.word(), format_duration(ms)),
        None => reason.word().to_string(),
    }
}
