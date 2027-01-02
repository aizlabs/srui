//! A comparison of two recorded times (PX-092; design §§6.3, 7, 8, 12): what
//! the process history (PX-090) states at an earlier and a later time, side
//! by side, for the History view's comparison table (PX-091).
//!
//! * **Aligned by identity.** One row per recorded process instance, keyed by
//!   its whole [`crate::source::ProcessKey`], never by PID or name: a PID
//!   reused by a newer process is two rows (the older one `removed`, the
//!   newer one `added`), and two processes with one name stay two rows.
//! * **Absence is established, never inferred.** An instance is `removed`
//!   only when a scan established its exit between the two times (the
//!   history ends only then). A figure the history holds as a gap — a failed
//!   or unenumerable scan, a denied or unavailable read, a pause, warming
//!   up — is missing data, shown as a state, never as an exit and never as a
//!   zero. An instance first recorded after the earlier time is `added` to
//!   the recording, and the row says that whether it was running before is
//!   not known: the history records only watched processes.
//! * **Transparent formulas.** A difference is computed only between two
//!   samples, and its cell states the later value minus the earlier value,
//!   with the time each was taken and the time between them. The three
//!   numbers share one unit and precision, fine enough to resolve the
//!   difference, and the printed difference is the printed operands'
//!   difference, so the arithmetic can be checked from the cell; a change is
//!   a difference that prints. Anything else is `not compared`, with both
//!   states named.
//! * **Run state (PX-092-G01).** The run state each time's latest scan read
//!   ([`crate::history::RunStateLog`]) is compared too: two different states
//!   read at the two times are `run state changed`, and the cell names both
//!   states and when each was read (`sleeping (S) at 08:00:02.000 UTC, then
//!   stopped (T) at 08:00:04.000 UTC`), claiming nothing about the time
//!   between scans. It is listed before every other change: a stopped or
//!   continued process usually changes its figures too. A state not read at
//!   one of the times (a gap: unavailable, denied, failed or incomplete
//!   scan, paused, stale) is never compared as a state; it counts toward
//!   `coverage changed`, as a figure's gap does.
//! * **No claims.** Two observations show a difference; they say nothing of
//!   its cause, a trend or a leak, and the status line says so.
//! * **Pure and bounded.** A function of the history, the two times and the
//!   window; at most [`crate::history_view::MAX_ROWS`] rows of
//!   [`COLUMNS`] cells, each cut to [`crate::history_view::MAX_CELL_BYTES`]
//!   by the view, and the status to
//!   [`crate::history_view::MAX_STATUS_BYTES`]. No handler, no target.

use srui_sdk::metrics::{format_value, Reading, Unit};

use crate::history::{
    gap_phrase, window_text, History, HostSeries, ProcessSeries, RunState, RunStateLog, Series,
};
use crate::history_view::{
    clock, instance_tag, reuse_clause, state_gap, state_read, state_words, HOST_STATE,
};

/// The comparison table's headings.
pub const COLUMNS: [&str; 7] = [
    "Change",
    "Process",
    "Instance",
    "CPU",
    "Memory",
    "Coverage",
    "Run state",
];

/// What a row says changed between the two times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Recorded at the later time and not at the earlier one.
    Added,
    /// Recorded at the earlier time; a scan established its exit before the
    /// later one.
    Removed,
    /// The run states read at the two times differ (PX-092-G01).
    RunStateChanged,
    /// A figure read at both times differs, and the run state did not
    /// change.
    Changed,
    /// No figure or run state read at both times differs, but whether one
    /// was read does: a sample (or state) and a gap, two different gap
    /// reasons, or nothing kept at one time. An exit is
    /// [`Change::Removed`].
    CoverageChanged,
    /// Every figure and the run state were read at both times, with equal
    /// values.
    Unchanged,
    /// Recorded at both times, no figure read at both, and nothing stated
    /// differently.
    NotComparable,
    /// Recorded at neither time.
    Neither,
}

impl Change {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::RunStateChanged => "run state changed",
            Self::Changed => "changed",
            Self::CoverageChanged => "coverage changed",
            Self::Unchanged => "unchanged",
            Self::NotComparable => "not comparable",
            Self::Neither => "not in either sample",
        }
    }
}

/// One figure of a row: its series, its unit and how its values read.
#[derive(Debug, Clone, Copy)]
struct Figure<'a> {
    series: &'a Series,
    unit: Unit,
    /// What a difference is a difference of: `of one CPU`, `resident`.
    noun: &'static str,
}

/// What one figure states at one time.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stated {
    Sample(u64, f64),
    Gap(u64, srui_sdk::metrics::GapReason),
    /// Nothing kept at or before the time.
    Nothing,
}

fn stated(series: &Series, at: u64) -> Stated {
    match series.at_or_before(at) {
        Some((offset, Reading::Sample(value))) => Stated::Sample(offset, value),
        Some((offset, Reading::Gap(reason))) => Stated::Gap(offset, reason),
        None => Stated::Nothing,
    }
}

/// Whether two states say the same kind of thing: two samples, the same
/// gap, or nothing at both.
fn same_state(earlier: Stated, later: Stated) -> bool {
    match (earlier, later) {
        (Stated::Sample(..), Stated::Sample(..)) | (Stated::Nothing, Stated::Nothing) => true,
        (Stated::Gap(_, a), Stated::Gap(_, b)) => a == b,
        _ => false,
    }
}

/// The span between two offsets: `4.000 s`.
fn span(ms: u64) -> String {
    format!("{}.{:03} s", ms / 1000, ms % 1000)
}

fn reading_text(history: &History, figure: Figure<'_>, state: Stated) -> String {
    match state {
        Stated::Sample(offset, value) => format!(
            "{} at {}",
            format_value(figure.unit, value),
            clock(history, offset, false)
        ),
        Stated::Gap(offset, reason) => {
            let since = if figure.series.first().map(|(first, _)| first) == Some(offset)
                && figure.series.began_before_window()
            {
                "began before the window".to_string()
            } else {
                format!("since {}", clock(history, offset, false))
            };
            format!("gap: {}, {since}", gap_phrase(reason))
        }
        Stated::Nothing => "no sample kept".to_string(),
    }
}

/// The IEC byte units a formula may use, smallest first.
const BYTE_UNITS: [&str; 7] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
/// The most decimals a percentage formula prints.
const MAX_PERCENT_DECIMALS: u32 = 6;

/// A formula's three numbers in one unit at one precision: the operands
/// rounded to it, and their difference computed from the rounded operands,
/// so the printed equation is exact arithmetic (PX-092 verification W1).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Formula {
    /// The later operand minus the earlier, signed: `+0.2 MiB`.
    difference: String,
    later: String,
    earlier: String,
    /// Whether the printed difference is not zero.
    changed: bool,
}

/// `scaled` (a count of `10^-decimals` units) as a decimal number.
fn fixed(scaled: i128, decimals: u32) -> String {
    let digits = scaled.unsigned_abs().to_string();
    let sign = if scaled < 0 { "-" } else { "" };
    if decimals == 0 {
        return format!("{sign}{digits}");
    }
    let width = decimals as usize + 1;
    let digits = format!("{digits:0>width$}");
    let (whole, fraction) = digits.split_at(digits.len() - decimals as usize);
    format!("{sign}{whole}.{fraction}")
}

/// `value / unit` in `10^-decimals` units, rounded half away from zero.
fn scale(value: f64, unit: f64, decimals: u32) -> i128 {
    (value / unit * 10f64.powi(decimals as i32)).round() as i128
}

/// The coarsest unit and precision at which the two values print as
/// different (the coarsest when they are equal, the finest offered when
/// they differ by less than it): for bytes, one decimal of the larger
/// operand's IEC unit, stepping down a unit at a time to whole bytes; for a
/// percentage, one decimal, then up to [`MAX_PERCENT_DECIMALS`].
fn formula(unit: Unit, earlier: f64, later: f64) -> Formula {
    let build = |earlier: i128, later: i128, decimals: u32, suffix: &str| {
        let difference = later - earlier;
        let sign = if difference > 0 { "+" } else { "" };
        Formula {
            difference: format!("{sign}{}{suffix}", fixed(difference, decimals)),
            later: format!("{}{suffix}", fixed(later, decimals)),
            earlier: format!("{}{suffix}", fixed(earlier, decimals)),
            changed: difference != 0,
        }
    };
    match unit {
        Unit::Bytes => {
            let largest = earlier.abs().max(later.abs());
            let mut top = 0;
            while top + 1 < BYTE_UNITS.len() && largest >= 1024f64.powi(top as i32 + 1) {
                top += 1;
            }
            for index in (0..=top).rev() {
                let size = 1024f64.powi(index as i32);
                let decimals = u32::from(index > 0);
                let (was, now) = (scale(earlier, size, decimals), scale(later, size, decimals));
                // Equal values print at the larger operand's unit.
                if was != now || index == 0 || earlier == later {
                    return build(was, now, decimals, &format!(" {}", BYTE_UNITS[index]));
                }
            }
            unreachable!("index 0 always returns")
        }
        _ => {
            let suffix = if unit == Unit::Percent { "%" } else { "" };
            for decimals in 1..=MAX_PERCENT_DECIMALS {
                let (was, now) = (scale(earlier, 1.0, decimals), scale(later, 1.0, decimals));
                if was != now || decimals == MAX_PERCENT_DECIMALS || earlier == later {
                    return build(was, now, decimals, suffix);
                }
            }
            unreachable!("the last precision always returns")
        }
    }
}

/// The difference's words after its number: `percentage points of one
/// CPU`, `resident`.
fn difference_words(figure: Figure<'_>) -> String {
    match figure.unit {
        Unit::Percent => format!("percentage points {}", figure.noun),
        _ => figure.noun.to_string(),
    }
}

/// How one figure compares, and its cell.
fn figure_cell(
    history: &History,
    figure: Figure<'_>,
    earlier: u64,
    later: u64,
) -> (Option<bool>, bool, String) {
    let (was, now) = (stated(figure.series, earlier), stated(figure.series, later));
    match (was, now) {
        (Stated::Sample(was_at, was_value), Stated::Sample(now_at, now_value)) => {
            // The printed operands subtract exactly to the printed
            // difference, and a change is one that prints.
            let printed = formula(figure.unit, was_value, now_value);
            let difference = printed.difference.trim_end_matches('%');
            (
                Some(printed.changed),
                false,
                format!(
                    "{difference} {} = {} ({}) - {} ({}), taken {} apart",
                    difference_words(figure),
                    printed.later,
                    clock(history, now_at, false),
                    printed.earlier,
                    clock(history, was_at, false),
                    span(now_at.saturating_sub(was_at)),
                ),
            )
        }
        _ => (
            None,
            !same_state(was, now),
            format!(
                "not compared: {}, then {}",
                reading_text(history, figure, was),
                reading_text(history, figure, now)
            ),
        ),
    }
}

/// The run state one time's latest scan read, from `log`, in words: the
/// state and when it was read, a gap with its reason, or nothing kept.
fn state_text(history: &History, log: &RunStateLog, at: u64) -> String {
    match log.at_or_before(at) {
        Some((offset, RunState::Read(state))) => format!(
            "{} {}",
            state_words(state),
            state_read(history, log, offset)
        ),
        Some((offset, RunState::Gap(reason))) => state_gap(history, log, offset, reason),
        None => "no run state kept".to_string(),
    }
}

/// How the run state compares (PX-092-G01), as [`figure_cell`] does a
/// figure: whether the states read at both times differ (`None` unless a
/// state was read at both), whether what was read differs in kind (a state
/// and a gap, two gap reasons, nothing kept at one), and its cell.
fn state_cell(
    history: &History,
    log: &RunStateLog,
    earlier: u64,
    later: u64,
) -> (Option<bool>, bool, String) {
    let (was, now) = (log.at_or_before(earlier), log.at_or_before(later));
    match (was, now) {
        (Some((was_at, RunState::Read(was))), Some((now_at, RunState::Read(now)))) => {
            let text = if was_at == now_at {
                // One item in force at both: a single read.
                format!(
                    "{} {}; every later scan up to the later time read the same",
                    state_words(was),
                    state_read(history, log, was_at)
                )
            } else {
                format!(
                    "{} {}, then {} {}",
                    state_words(was),
                    state_read(history, log, was_at),
                    state_words(now),
                    state_read(history, log, now_at)
                )
            };
            (Some(was != now), false, text)
        }
        _ => {
            let kind = |stated: Option<(u64, RunState)>| match stated {
                Some((_, RunState::Read(_))) => Some(None),
                Some((_, RunState::Gap(reason))) => Some(Some(reason)),
                None => None,
            };
            (
                None,
                kind(was) != kind(now),
                format!(
                    "not compared: {}, then {}",
                    state_text(history, log, earlier),
                    state_text(history, log, later)
                ),
            )
        }
    }
}

/// A row for a subject recorded at both times; `state` is a process's
/// run-state log, `None` for the host summary.
fn both_times(
    history: &History,
    figures: [Figure<'_>; 2],
    state: Option<&RunStateLog>,
    earlier: u64,
    later: u64,
) -> (Change, [String; 3], String) {
    let [cpu, memory] = figures.map(|figure| figure_cell(history, figure, earlier, later));
    let state = state.map(|log| state_cell(history, log, earlier, later));
    let mut compared = vec![cpu.0, memory.0];
    let mut coverage_changed = cpu.1 || memory.1;
    if let Some((changed, coverage, _)) = &state {
        compared.push(*changed);
        coverage_changed |= *coverage;
    }
    let change = if state
        .as_ref()
        .is_some_and(|(changed, ..)| *changed == Some(true))
    {
        Change::RunStateChanged
    } else if compared.contains(&Some(true)) {
        Change::Changed
    } else if coverage_changed {
        Change::CoverageChanged
    } else if compared.iter().all(|c| *c == Some(false)) {
        Change::Unchanged
    } else {
        Change::NotComparable
    };
    let what = if state.is_some() {
        "a figure or run state"
    } else {
        "a figure"
    };
    let coverage = if compared.iter().all(Option::is_some) {
        "read at both times".to_string()
    } else {
        format!(
            "recorded at both times; {what} not read at one of them is missing data, not an exit"
        )
    };
    let state = state.map_or_else(|| HOST_STATE.to_string(), |(_, _, text)| text);
    (change, [cpu.2, memory.2, state], coverage)
}

/// The comparison's rows between `earlier` and `later` (`earlier < later`):
/// every process history in admission order, then the host summary when the
/// history keeps it. Cells are not cut here.
pub fn rows(history: &History, earlier: u64, later: u64) -> Vec<Vec<String>> {
    let processes = history.processes();
    let mut rows = Vec::with_capacity(crate::history_view::MAX_ROWS);
    for entry in processes {
        let key = entry.key();
        let mut instance = format!("instance {}", instance_tag(key));
        if let Some(clause) = reuse_clause(processes, key) {
            instance.push_str(&clause);
        }
        let since = entry.since_ms();
        let end = entry.ended();
        // Recorded and not yet established as exited at `at`, as the
        // History table states it (an exit is shown from its scan on).
        let alive = |at: u64| since <= at && end.is_none_or(|(end, _)| at < end);
        let figures = [
            Figure {
                series: entry.series(ProcessSeries::CpuShare),
                unit: Unit::Percent,
                noun: "of one CPU",
            },
            Figure {
                series: entry.series(ProcessSeries::Resident),
                unit: Unit::Bytes,
                noun: "resident",
            },
        ];
        let noun = if key.thread.is_some() {
            "thread"
        } else {
            "process"
        };
        let log = entry.run_state();
        let (change, [cpu, memory, state], coverage) = match (alive(earlier), alive(later), end) {
            (true, true, _) => both_times(history, figures, Some(log), earlier, later),
            (true, false, Some((end, departure))) => {
                let exit = clock(history, end, false);
                let [cpu, memory] = figures.map(|figure| {
                    format!(
                        "not compared: {}, then a scan at {exit} found it {}",
                        reading_text(history, figure, stated(figure.series, earlier)),
                        departure.verdict()
                    )
                });
                // An established exit, never a run state.
                let state = format!(
                    "not compared: {}, then a scan at {exit} found it {}",
                    state_text(history, log, earlier),
                    departure.verdict()
                );
                let cells = [cpu, memory, state];
                (
                    Change::Removed,
                    cells,
                    format!(
                        "recorded at the earlier time; {}, established by a scan at {exit}",
                        departure.explained(noun)
                    ),
                )
            }
            (false, true, _) => {
                let [cpu, memory] = figures.map(|figure| {
                    format!(
                        "not compared: not recorded at the earlier time, then {}",
                        reading_text(history, figure, stated(figure.series, later))
                    )
                });
                let state = format!(
                    "not compared: not recorded at the earlier time, then {}",
                    state_text(history, log, later)
                );
                let cells = [cpu, memory, state];
                (
                    Change::Added,
                    cells,
                    format!(
                        "first recorded at {}, after the earlier time: not recorded then, so whether it was running then is not known",
                        clock(history, since, false)
                    ),
                )
            }
            // Recorded at neither time (`alive` can only stop at an end).
            (_, _, end) => {
                let coverage = match end {
                    _ if since > later => format!(
                        "first recorded at {}, after both times",
                        clock(history, since, false)
                    ),
                    Some((end, departure)) if end <= earlier => format!(
                        "a scan at {}, before both times, found it {}",
                        clock(history, end, false),
                        departure.verdict()
                    ),
                    Some((end, departure)) => format!(
                        "recorded only between the two times: from {} until a scan at {} found it {}",
                        clock(history, since, false),
                        clock(history, end, false),
                        departure.verdict()
                    ),
                    // Unreachable: a history recorded at the earlier time and
                    // not at the later one has ended.
                    None => "not recorded at either time".to_string(),
                };
                let cell = "not recorded at either time".to_string();
                (
                    Change::Neither,
                    [cell.clone(), cell.clone(), cell],
                    coverage,
                )
            }
        };
        rows.push(vec![
            change.label().to_string(),
            entry.subject().to_string(),
            instance,
            cpu,
            memory,
            coverage,
            state,
        ]);
    }
    if let (Some(cpu), Some(memory)) = (
        history.host(HostSeries::CpuBusy),
        history.host(HostSeries::MemoryUsed),
    ) {
        let figures = [
            Figure {
                series: cpu,
                unit: Unit::Percent,
                noun: "of all CPUs busy",
            },
            Figure {
                series: memory,
                unit: Unit::Bytes,
                noun: "used",
            },
        ];
        let (change, [cpu, memory, state], coverage) =
            both_times(history, figures, None, earlier, later);
        rows.push(vec![
            change.label().to_string(),
            "Host summary".to_string(),
            "this host".to_string(),
            cpu,
            memory,
            coverage,
            state,
        ]);
    }
    rows
}

/// The comparison status and rows in History, at the chosen time `at`, with
/// the time kept by Compare from this time `baseline`, for a history whose
/// newest instant is `now_ms`. Uncut.
pub fn compared(
    history: &History,
    at: Option<u64>,
    baseline: Option<u64>,
    now_ms: u64,
) -> (String, Vec<Vec<String>>) {
    let cutoff = now_ms.saturating_sub(history.window_ms());
    let Some(baseline) = baseline else {
        return (
            "Compare: none · Compare from this time keeps the chosen time; then choose another recorded time to see what differs between the two".to_string(),
            Vec::new(),
        );
    };
    let aged = |time: u64| {
        (
            format!(
                "Compare: the time {} is older than the {} window, so its samples were evicted · Clear comparison, or Compare from this time to start again",
                clock(history, time, true),
                window_text(history.window_ms())
            ),
            Vec::new(),
        )
    };
    // A kept time that aged out says so, whether or not another time is
    // chosen (PX-092 verification W3).
    if baseline < cutoff {
        return aged(baseline);
    }
    let Some(at) = at.filter(|at| *at != baseline) else {
        return (
            format!(
                "Comparing from {}: choose another recorded time to compare it with",
                clock(history, baseline, true)
            ),
            Vec::new(),
        );
    };
    let (earlier, later) = (baseline.min(at), baseline.max(at));
    if earlier < cutoff {
        return aged(earlier);
    }
    (
        format!(
            "Comparing recording {}: {} to {} ({} later) · aligned by process instance (its whole key), never by PID or name · each difference is the later reading minus the earlier, with when each was taken · two observations show a difference, not its cause or a trend",
            history.recording().id(),
            clock(history, earlier, true),
            clock(history, later, false),
            span(later - earlier)
        ),
        rows(history, earlier, later),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{HistoryConfig, Observation, Recording, RecordingId, Watched};
    use crate::lastseen::{Departure, Exit};
    use crate::source::{
        BootId, CreationToken, HostId, Observed, PidNamespaceId, ProcessKey, SourceId,
    };
    use srui_sdk::metrics::GapReason;
    use std::time::{Duration, UNIX_EPOCH};

    const HOST: [Reading; 2] = [
        Reading::Sample(30.0),
        Reading::Sample(3.0 * 1024.0 * 1024.0),
    ];

    fn key(pid: u32, creation: u64) -> ProcessKey {
        ProcessKey {
            source: SourceId("fixture".into()),
            host: Observed::Known(HostId("host-a".into())),
            boot: Observed::Known(BootId("boot-a".into())),
            pid_namespace: Observed::Known(PidNamespaceId(1)),
            pid: Observed::Known(pid),
            creation: CreationToken::LinuxBootTicks(creation),
            thread: None,
        }
    }

    /// Offset 0 is 2027-01-15 08:00:00 UTC; the monotonic clock starts at 100 s.
    fn history(window_seconds: u64) -> History {
        History::new(
            HistoryConfig::new(Duration::from_secs(window_seconds)).unwrap(),
            Recording::new(
                RecordingId::new(0x00c0_ffee),
                UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                Duration::from_secs(100),
            ),
        )
    }

    fn at(seconds: u64) -> Duration {
        Duration::from_secs(100 + seconds)
    }

    /// Every fixture process has the same name: rows are matched by key.
    fn watched(key: &ProcessKey, observation: Observation) -> Watched {
        Watched {
            key: key.clone(),
            subject: "worker".into(),
            observation,
        }
    }

    fn read(key: &ProcessKey, cpu: f64, resident: f64) -> Watched {
        watched(
            key,
            Observation::Read {
                cpu_over_ms: 1_000,
                cpu: Reading::Sample(cpu),
                resident: Reading::Sample(resident),
                state: crate::history::RunState::Read(
                    crate::inspector::ProcessState::from_code(b'S').unwrap(),
                ),
            },
        )
    }

    fn denied(key: &ProcessKey) -> Watched {
        watched(
            key,
            Observation::Read {
                cpu_over_ms: 1_000,
                cpu: Reading::Gap(GapReason::Denied),
                resident: Reading::Gap(GapReason::Denied),
                state: crate::history::RunState::Gap(GapReason::Denied),
            },
        )
    }

    /// Four instances named `worker`, sampled at unequal intervals (0, 1, 5
    /// and 6 s):
    /// * `old` (PID 300) runs until the scan at 5 s finds its PID naming a
    ///   newer process, `new` (PID 300 again), recorded from 5 s;
    /// * `other` (PID 301) is read at 0, 1 and 6 s, and the scan at 5 s
    ///   failed for it (collector error);
    /// * `hidden` (PID 400) is never readable (permission denied).
    struct Fixture {
        history: History,
        old: ProcessKey,
        other: ProcessKey,
        new: ProcessKey,
    }

    fn fixture() -> Fixture {
        let mut history = history(900);
        let (old, other, hidden, new) = (key(300, 7), key(301, 8), key(400, 9), key(300, 99));
        let second = Duration::from_secs(1);
        history.record(
            at(0),
            second,
            HOST,
            &[
                read(&old, 2.5, 8192.0),
                read(&other, 1.0, 4096.0),
                denied(&hidden),
            ],
        );
        history.record(
            at(1),
            second,
            HOST,
            &[
                read(&old, 2.5, 8192.0),
                read(&other, 3.0, 4096.0),
                denied(&hidden),
            ],
        );
        history.record(
            at(5),
            Duration::from_secs(4),
            [Reading::Sample(35.0), HOST[1]],
            &[
                watched(&old, Observation::Left(Departure::Exited(Exit::Replaced))),
                watched(&other, Observation::Missing(GapReason::CollectorError)),
                denied(&hidden),
                read(&new, 50.0, 1024.0),
            ],
        );
        history.record(
            at(6),
            second,
            [Reading::Sample(35.0), HOST[1]],
            &[
                watched(&old, Observation::Left(Departure::Exited(Exit::Replaced))),
                read(&other, 3.0, 4096.0),
                denied(&hidden),
                read(&new, 50.0, 2048.0),
            ],
        );
        assert_eq!(history.processes().len(), 4);
        Fixture {
            history,
            old,
            other,
            new,
        }
    }

    fn row<'a>(rows: &'a [Vec<String>], key: &ProcessKey) -> &'a Vec<String> {
        let tag = instance_tag(key);
        rows.iter()
            .find(|row| row[2].starts_with(&format!("instance {tag}")))
            .unwrap_or_else(|| panic!("no row for {tag}: {rows:?}"))
    }

    #[test]
    fn rows_are_matched_by_instance_never_by_pid_or_name() {
        let f = fixture();
        let rows = super::rows(&f.history, 1000, 5000);
        assert_eq!(rows.len(), 5, "four instances and the host: {rows:?}");
        // Same name everywhere, two instances under PID 300: never merged.
        assert!(rows[..4].iter().all(|row| row[1] == "worker"));
        let (old, new) = (row(&rows, &f.old), row(&rows, &f.new));
        assert_ne!(old[2], new[2]);
        assert_eq!(old[0], "removed");
        assert!(
            old[2].ends_with("PID reused: instance 1 of 2 recorded under it"),
            "{}",
            old[2]
        );
        assert_eq!(
            old[3],
            "not compared: 2.5% at 08:00:01.000 UTC, then a scan at 08:00:05.000 UTC found it exited"
        );
        assert_eq!(
            old[5],
            "recorded at the earlier time; exited: its PID now names a newer process, established by a scan at 08:00:05.000 UTC"
        );
        assert_eq!(new[0], "added");
        assert!(
            new[2].ends_with("PID reused: instance 2 of 2 recorded under it"),
            "{}",
            new[2]
        );
        assert_eq!(
            new[3],
            "not compared: not recorded at the earlier time, then 50.0% at 08:00:05.000 UTC"
        );
        assert_eq!(
            new[4],
            "not compared: not recorded at the earlier time, then 1.0 KiB at 08:00:05.000 UTC"
        );
        assert_eq!(
            new[5],
            "first recorded at 08:00:05.000 UTC, after the earlier time: not recorded then, so whether it was running then is not known"
        );
    }

    /// A failed scan is missing data: the instance is not removed, nothing
    /// is subtracted, and no zero stands in for the unread figure.
    #[test]
    fn a_missing_sample_is_a_state_never_an_exit_or_a_zero() {
        let f = fixture();
        let rows = super::rows(&f.history, 1000, 5000);
        let other = row(&rows, &f.other);
        assert_eq!(other[0], "coverage changed");
        assert_eq!(
            other[3],
            "not compared: 3.0% at 08:00:01.000 UTC, then gap: collector error, since 08:00:05.000 UTC"
        );
        assert_eq!(
            other[5],
            "recorded at both times; a figure or run state not read at one of them is missing data, not an exit"
        );
        // The run state read at 0 s is in force at 1 s; the failed scan is a
        // gap, never a state.
        assert_eq!(
            other[6],
            "not compared: sleeping (S) at 08:00:00.000 UTC, then gap: collector error, since 08:00:05.000 UTC"
        );
        // Never readable: recorded at both times, nothing to compare, and
        // nothing stated differently.
        let hidden = &rows[2];
        assert_eq!(hidden[0], "not comparable");
        assert_eq!(
            hidden[3],
            "not compared: gap: permission denied, since 08:00:00.000 UTC, then gap: permission denied, since 08:00:00.000 UTC"
        );
        assert_eq!(hidden[6], hidden[3], "an unread state is a gap");
        // No process row has a figure read at both times: nothing is
        // subtracted, so no difference (and no zero) is stated.
        for row in &rows[..4] {
            for cell in &row[3..5] {
                assert!(
                    cell.starts_with("not compared: ") && !cell.contains(" = "),
                    "{row:?}"
                );
            }
        }
    }

    /// Unequal intervals: each difference states both values, the time each
    /// was taken and the time between them, in the figure's unit.
    #[test]
    fn a_difference_states_what_was_subtracted_and_over_what_interval() {
        let f = fixture();
        let rows = super::rows(&f.history, 0, 6000);
        let other = row(&rows, &f.other);
        assert_eq!(other[0], "changed");
        assert_eq!(
            other[3],
            "+2.0 percentage points of one CPU = 3.0% (08:00:06.000 UTC) - 1.0% (08:00:00.000 UTC), taken 6.000 s apart"
        );
        // A known zero difference is a stated zero with its operands.
        assert_eq!(
            other[4],
            "0.0 KiB resident = 4.0 KiB (08:00:06.000 UTC) - 4.0 KiB (08:00:00.000 UTC), taken 6.000 s apart"
        );
        assert_eq!(other[5], "read at both times");
        let host = &rows[4];
        assert_eq!(host[1], "Host summary");
        assert_eq!(host[0], "changed");
        assert_eq!(
            host[3],
            "+5.0 percentage points of all CPUs busy = 35.0% (08:00:06.000 UTC) - 30.0% (08:00:00.000 UTC), taken 6.000 s apart"
        );
        // A time between two samples compares the samples in force then,
        // each with the time it was actually taken.
        let between = rows_at(&f, 500, 3000);
        let other = row(&between, &f.other);
        assert_eq!(
            other[3],
            "+2.0 percentage points of one CPU = 3.0% (08:00:01.000 UTC) - 1.0% (08:00:00.000 UTC), taken 1.000 s apart"
        );
        // Negative differences keep their sign and unit.
        let new = row(&super::rows(&f.history, 5000, 6000), &f.new).clone();
        assert_eq!(new[0], "changed");
        assert_eq!(new[3], "0.0 percentage points of one CPU = 50.0% (08:00:06.000 UTC) - 50.0% (08:00:05.000 UTC), taken 1.000 s apart");
        let grew = row(&super::rows(&f.history, 5000, 6000), &f.new)[4].clone();
        assert!(grew.starts_with("+1.0 KiB resident = 2.0 KiB"), "{grew}");
        let rows = super::rows(&f.history, 0, 1000);
        assert_eq!(row(&rows, &f.old)[0], "unchanged");
        assert_eq!(row(&rows, &f.old)[3], "0.0 percentage points of one CPU = 2.5% (08:00:01.000 UTC) - 2.5% (08:00:00.000 UTC), taken 1.000 s apart");
        assert_eq!(row(&rows, &f.other)[3].chars().next(), Some('+'));
    }

    fn rows_at(f: &Fixture, earlier: u64, later: u64) -> Vec<Vec<String>> {
        super::rows(&f.history, earlier, later)
    }

    #[test]
    fn a_decrease_keeps_its_sign_and_unit() {
        let mut history = history(900);
        let pid = key(500, 1);
        history.record(
            at(0),
            Duration::from_secs(1),
            HOST,
            &[read(&pid, 40.0, 8192.0)],
        );
        history.record(
            at(2),
            Duration::from_secs(2),
            HOST,
            &[read(&pid, 10.5, 4096.0)],
        );
        let rows = super::rows(&history, 0, 2000);
        assert_eq!(rows[0][0], "changed");
        assert_eq!(
            rows[0][3],
            "-29.5 percentage points of one CPU = 10.5% (08:00:02.000 UTC) - 40.0% (08:00:00.000 UTC), taken 2.000 s apart"
        );
        assert_eq!(
            rows[0][4],
            "-4.0 KiB resident = 4.0 KiB (08:00:02.000 UTC) - 8.0 KiB (08:00:00.000 UTC), taken 2.000 s apart"
        );
    }

    #[test]
    fn an_instance_recorded_at_neither_time_says_when_it_was() {
        let f = fixture();
        // Both times before the newer instance was recorded.
        let rows = super::rows(&f.history, 0, 1000);
        let new = row(&rows, &f.new);
        assert_eq!(new[0], "not in either sample");
        assert_eq!(new[3], "not recorded at either time");
        assert_eq!(
            new[5],
            "first recorded at 08:00:05.000 UTC, after both times"
        );
        // Both times after the old instance's exit.
        let rows = rows_at(&f, 5000, 6000);
        let old = row(&rows, &f.old);
        assert_eq!(old[0], "not in either sample");
        assert_eq!(
            old[5],
            "a scan at 08:00:05.000 UTC, before both times, found it exited"
        );
    }

    #[test]
    fn an_instance_recorded_only_between_the_two_times_is_neither_added_nor_removed() {
        let mut history = history(900);
        let (stays, brief) = (key(600, 1), key(601, 1));
        let second = Duration::from_secs(1);
        history.record(at(0), second, HOST, &[read(&stays, 1.0, 1.0)]);
        history.record(
            at(1),
            second,
            HOST,
            &[read(&stays, 1.0, 1.0), read(&brief, 1.0, 1.0)],
        );
        history.record(
            at(2),
            second,
            HOST,
            &[
                read(&stays, 1.0, 1.0),
                watched(&brief, Observation::Left(Departure::Exited(Exit::Unlisted))),
            ],
        );
        history.record(
            at(3),
            second,
            HOST,
            &[
                read(&stays, 1.0, 1.0),
                watched(&brief, Observation::Left(Departure::Exited(Exit::Unlisted))),
            ],
        );
        let rows = super::rows(&history, 0, 3000);
        assert_eq!(rows[0][0], "unchanged");
        assert_eq!(rows[1][0], "not in either sample");
        assert_eq!(
            rows[1][5],
            "recorded only between the two times: from 08:00:01.000 UTC until a scan at 08:00:02.000 UTC found it exited"
        );
    }

    /// Two different gaps are a change of coverage; the same gap at both times
    /// is not (Mutation testing, M8).
    #[test]
    fn two_different_gaps_are_a_coverage_change_and_the_same_gap_is_not() {
        let mut history = history(900);
        let pid = key(700, 1);
        let gap = |reason| {
            watched(
                &pid,
                Observation::Read {
                    cpu_over_ms: 1_000,
                    cpu: Reading::Gap(reason),
                    resident: Reading::Gap(reason),
                    state: crate::history::RunState::Gap(reason),
                },
            )
        };
        let second = Duration::from_secs(1);
        history.record(at(0), second, HOST, &[gap(GapReason::WarmingUp)]);
        history.record(at(1), second, HOST, &[gap(GapReason::Denied)]);
        history.record(at(2), second, HOST, &[gap(GapReason::Denied)]);
        let rows = super::rows(&history, 0, 1000);
        assert_eq!(rows[0][0], "coverage changed");
        assert_eq!(
            rows[0][3],
            "not compared: gap: warming up, since 08:00:00.000 UTC, then gap: permission denied, since 08:00:01.000 UTC"
        );
        assert_eq!(super::rows(&history, 1000, 2000)[0][0], "not comparable");
    }

    #[test]
    fn without_the_host_summary_there_is_no_host_row() {
        let f = fixture();
        let history = f.history.without_host_summary();
        let rows = super::rows(&history, 0, 6000);
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|row| row[1] != "Host summary"));
    }

    #[test]
    fn the_status_names_both_times_and_claims_no_cause() {
        let f = fixture();
        let (none, rows) = compared(&f.history, Some(6000), None, 6000);
        assert!(none.starts_with("Compare: none · "), "{none}");
        assert!(rows.is_empty());
        let (same, rows) = compared(&f.history, Some(1000), Some(1000), 6000);
        assert_eq!(
            same,
            "Comparing from 2027-01-15 08:00:01.000 UTC: choose another recorded time to compare it with"
        );
        assert!(rows.is_empty());
        // The kept time may be the later one: earlier and later by time.
        let (status, rows) = compared(&f.history, Some(1000), Some(5000), 6000);
        assert_eq!(
            status,
            "Comparing recording 00c0ffee: 2027-01-15 08:00:01.000 UTC to 08:00:05.000 UTC (4.000 s later) · aligned by process instance (its whole key), never by PID or name · each difference is the later reading minus the earlier, with when each was taken · two observations show a difference, not its cause or a trend"
        );
        assert_eq!(rows, super::rows(&f.history, 1000, 5000));
        assert_eq!(compared(&f.history, Some(5000), Some(1000), 6000).1, rows);
        for text in [&status, &rows.concat().join(" ")] {
            for claim in ["leak", "because", "caused", "trend of", "growing"] {
                assert!(!text.contains(claim), "{claim}: {text}");
            }
        }
        // A time older than the window: its samples were evicted, nothing
        // is compared.
        let (aged, rows) = compared(&f.history, Some(6000), Some(1000), 901_001);
        assert_eq!(
            aged,
            "Compare: the time 2027-01-15 08:00:01.000 UTC is older than the 15 min window, so its samples were evicted · Clear comparison, or Compare from this time to start again"
        );
        assert!(rows.is_empty());
        // Exactly at the window's edge it is still compared.
        assert_eq!(
            compared(&f.history, Some(6000), Some(1000), 901_000)
                .1
                .len(),
            5
        );
        // A kept time that is also the chosen time and has aged out says it
        // aged out, not "choose another" (verification W3).
        let (status, rows) = compared(&f.history, Some(1000), Some(1000), 901_001);
        assert_eq!(status, aged);
        assert!(rows.is_empty());
        let (status, _) = compared(&f.history, None, Some(1000), 901_001);
        assert_eq!(status, aged);
        // At the edge it is still the kept time awaiting another.
        assert!(compared(&f.history, Some(1000), Some(1000), 901_000)
            .0
            .starts_with("Comparing from 2027-01-15 08:00:01.000 UTC: "));
    }

    /// `"+12.3 KiB"`, `"12.30%"`, `"-4 B"` as a count of `10^-decimals`
    /// units, its decimals and its unit.
    fn parse(text: &str) -> (i128, u32, String) {
        let (number, unit) = match text.split_once(' ') {
            Some((number, unit)) => (number, unit.to_string()),
            None => (text.strip_suffix('%').expect("a percentage"), "%".into()),
        };
        let number = number.strip_prefix('+').unwrap_or(number);
        let decimals = number.split_once('.').map_or(0, |(_, f)| f.len() as u32);
        let digits = number.replace('.', "");
        (digits.parse().expect("a number"), decimals, unit)
    }

    fn unit_bytes(unit: &str) -> f64 {
        let index = BYTE_UNITS.iter().position(|u| *u == unit).expect(unit);
        1024f64.powi(index as i32)
    }

    /// Every printed formula is checkable arithmetic (verification W1): its
    /// three numbers share one unit and precision, the printed operands
    /// subtract exactly to the printed difference, the printed difference is
    /// within one unit of the last printed place of the true one, a change
    /// is a printed non-zero difference, and a real difference of a whole
    /// byte or of 10^-6 percentage points is always resolved.
    #[test]
    fn every_formula_is_self_consistent_arithmetic() {
        let mut seed: u64 = 0x5eed_0092;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            seed >> 11
        };
        let mut pairs: Vec<(Unit, f64, f64)> = Vec::new();
        // Bytes at and around every unit boundary, and the verifier's case.
        for power in 0..6 {
            let edge = 1u64 << (10 * power);
            for (a, b) in [
                (edge - 1, edge),
                (edge, edge + 1),
                (edge.saturating_sub(1), edge.saturating_sub(1)),
                (edge * 1023, edge * 1024),
                (0, edge),
            ] {
                pairs.push((Unit::Bytes, a as f64, b as f64));
                pairs.push((Unit::Bytes, b as f64, a as f64));
            }
        }
        pairs.push((Unit::Bytes, 12.1 * 1048576.0, 12.3 * 1048576.0));
        pairs.push((Unit::Bytes, 12_681_216.0, 12_812_288.0));
        pairs.push((
            Unit::Bytes,
            ((1u64 << 53) - 2) as f64,
            ((1u64 << 53) - 1) as f64,
        ));
        // Percentages: whole tenths, and differences below a tenth down to
        // below the finest printed place.
        pairs.push((Unit::Percent, 0.3, 0.3004));
        pairs.push((Unit::Percent, 0.3, 0.30000001));
        pairs.push((Unit::Percent, 99.95, 100.05));
        pairs.push((Unit::Percent, 6399.999999, 6400.0));
        for _ in 0..4000 {
            let magnitude = 1u64 << (next() % 51);
            let a = next() % magnitude;
            let b = match next() % 3 {
                0 => next() % magnitude,
                1 => a + next() % 4096,
                _ => a.saturating_sub(next() % 2),
            };
            pairs.push((Unit::Bytes, a as f64, b as f64));
            let a = (next() % 64_000) as f64 / 10.0;
            let b = match next() % 3 {
                0 => (next() % 64_000) as f64 / 10.0,
                1 => a + (next() % 1000) as f64 / 1e6,
                _ => a,
            };
            pairs.push((Unit::Percent, a, b));
        }
        for (unit, earlier, later) in pairs {
            let printed = formula(unit, earlier, later);
            let (difference, dd, du) = parse(&printed.difference);
            let (now, ld, lu) = parse(&printed.later);
            let (was, ed, eu) = parse(&printed.earlier);
            let context = format!("{unit:?} {earlier} -> {later}: {printed:?}");
            assert!(dd == ld && ld == ed && du == lu && lu == eu, "{context}");
            assert_eq!(now - was, difference, "{context}");
            assert_eq!(printed.changed, difference != 0, "{context}");
            let size = if unit == Unit::Bytes {
                unit_bytes(&du)
            } else {
                1.0
            };
            let place = size / 10f64.powi(dd as i32);
            let shown = difference as f64 * place;
            assert!(
                (shown - (later - earlier)).abs() <= place * 1.000_001,
                "{context}"
            );
            if unit == Unit::Bytes && earlier != later {
                assert!(printed.changed, "a whole byte resolves: {context}");
            }
            if unit == Unit::Percent && (later - earlier).abs() >= 1.5e-6 {
                assert!(printed.changed, "10^-6 points resolve: {context}");
            }
            if earlier == later {
                assert!(!printed.changed && !printed.difference.starts_with('-'));
            }
        }
        // The verifier's live case reads as arithmetic now.
        let live = formula(Unit::Bytes, 12_681_216.0, 12_890_112.0);
        assert_eq!(
            (
                live.difference.as_str(),
                live.later.as_str(),
                live.earlier.as_str()
            ),
            ("+0.2 MiB", "12.3 MiB", "12.1 MiB")
        );
        // A difference below the larger unit's tenth steps down a unit.
        let step = formula(Unit::Bytes, 12_582_912.0, 12_587_008.0);
        assert_eq!(
            (
                step.difference.as_str(),
                step.later.as_str(),
                step.earlier.as_str()
            ),
            ("+4.0 KiB", "12292.0 KiB", "12288.0 KiB")
        );
        let small = formula(Unit::Percent, 0.3, 0.3004);
        assert_eq!(
            (
                small.difference.as_str(),
                small.later.as_str(),
                small.earlier.as_str()
            ),
            ("+0.0004%", "0.3004%", "0.3000%")
        );
    }

    /// A difference too small to print is no change: nothing is called
    /// `changed` with a printed zero (verification W1).
    #[test]
    fn a_difference_too_small_to_print_is_unchanged() {
        let mut history = history(900);
        let pid = key(800, 1);
        let second = Duration::from_secs(1);
        history.record(at(0), second, HOST, &[read(&pid, 0.3, 4096.0)]);
        history.record(at(1), second, HOST, &[read(&pid, 0.300_000_01, 4096.0)]);
        history.record(at(2), second, HOST, &[read(&pid, 0.3004, 4096.0)]);
        let rows = super::rows(&history, 0, 1000);
        assert_eq!(rows[0][0], "unchanged", "{rows:?}");
        let rows = super::rows(&history, 0, 2000);
        assert_eq!(rows[0][0], "changed");
        assert_eq!(
            rows[0][3],
            "+0.0004 percentage points of one CPU = 0.3004% (08:00:02.000 UTC) - 0.3000% (08:00:00.000 UTC), taken 2.000 s apart"
        );
    }

    /// The widest formulas fit a cell uncut: the longest nouns, the finest
    /// precision, the largest exact byte counts, the longest span.
    #[test]
    fn the_widest_formula_fits_a_cell_uncut() {
        let mut history = history(900);
        let pid = key(900, 1);
        let host = |cpu: f64, bytes: u64| [Reading::Sample(cpu), Reading::Sample(bytes as f64)];
        let big = (1u64 << 53) - 1;
        history.record(
            at(0),
            Duration::from_secs(1),
            host(6399.999999, big - 1),
            &[read(&pid, 6399.999999, (big - 1) as f64)],
        );
        history.record(
            at(900),
            Duration::from_secs(1),
            host(6400.0, big),
            &[read(&pid, 6400.0, big as f64)],
        );
        let rows = super::rows(&history, 0, 900_000);
        assert_eq!(rows.len(), 2);
        for row in &rows {
            for cell in &row[3..5] {
                assert!(cell.contains(" = "), "{row:?}");
                assert!(
                    cell.len() <= crate::history_view::MAX_CELL_BYTES,
                    "{} bytes: {cell}",
                    cell.len()
                );
            }
        }
        assert_eq!(
            rows[1][3],
            "+0.000001 percentage points of all CPUs busy = 6400.000000% (08:15:00.000 UTC) - 6399.999999% (08:00:00.000 UTC), taken 900.000 s apart"
        );
        assert_eq!(
            rows[1][4],
            "+1 B used = 9007199254740991 B (08:15:00.000 UTC) - 9007199254740990 B (08:00:00.000 UTC), taken 900.000 s apart"
        );
    }

    fn sleeping_or(key: &ProcessKey, code: u8, cpu: f64) -> Watched {
        watched(
            key,
            Observation::Read {
                cpu_over_ms: 1_000,
                cpu: Reading::Sample(cpu),
                resident: Reading::Sample(4096.0),
                state: crate::history::RunState::Read(
                    crate::inspector::ProcessState::from_code(code).unwrap(),
                ),
            },
        )
    }

    /// PX-092-G01: two different run states read at the two times are `run
    /// state changed`, before any figure's change, and the cell names both
    /// states and when each was read; the same state read at both is not,
    /// whatever happened between the two times.
    #[test]
    fn a_run_state_change_names_both_states_and_when_each_was_read() {
        let mut history = history(900);
        let pid = key(800, 1);
        // Unequal intervals: 0, 2, 4, 5, 9 s; a pause at 6 s.
        let second = Duration::from_secs(1);
        history.record(at(0), second, HOST, &[sleeping_or(&pid, b'S', 1.0)]);
        history.record(
            at(2),
            Duration::from_secs(2),
            HOST,
            &[sleeping_or(&pid, b'S', 1.0)],
        );
        history.record(
            at(4),
            Duration::from_secs(2),
            HOST,
            &[sleeping_or(&pid, b'T', 0.0)],
        );
        history.record(at(5), second, HOST, &[sleeping_or(&pid, b'T', 0.0)]);
        history.pause(at(6));
        history.record(
            at(9),
            Duration::from_secs(3),
            HOST,
            &[sleeping_or(&pid, b'S', 0.0)],
        );
        // Sleeping, then stopped: the figure changed too, the state first.
        let rows = super::rows(&history, 2000, 5000);
        assert_eq!(rows[0][0], "run state changed");
        assert_eq!(
            rows[0][6],
            "sleeping (S) at 08:00:00.000 UTC, then stopped (T) at 08:00:04.000 UTC"
        );
        assert!(
            rows[0][3].starts_with("-1.0 percentage points"),
            "{:?}",
            rows[0]
        );
        assert_eq!(rows[0][5], "read at both times");
        // The same item in force at both times: one read, unchanged.
        let rows = super::rows(&history, 4000, 5000);
        assert_eq!(rows[0][0], "unchanged");
        assert_eq!(
            rows[0][6],
            "stopped (T) at 08:00:04.000 UTC; every later scan up to the later time read the same"
        );
        // Sleeping at both, a stop and a pause between: two observations of
        // one state, not a change.
        let rows = super::rows(&history, 2000, 9000);
        assert_eq!(rows[0][0], "changed", "only the CPU figure: {:?}", rows[0]);
        assert_eq!(
            rows[0][6],
            "sleeping (S) at 08:00:00.000 UTC, then sleeping (S) at 08:00:09.000 UTC"
        );
        // Stopped, then the pause: a gap, never compared as a state.
        let rows = super::rows(&history, 5000, 7000);
        assert_eq!(rows[0][0], "coverage changed");
        assert_eq!(
            rows[0][6],
            "not compared: stopped (T) at 08:00:04.000 UTC, then gap: paused, since 08:00:06.000 UTC"
        );
        // The host has no run state, and its category ignores it.
        let rows = super::rows(&history, 2000, 5000);
        let host = rows.last().unwrap();
        assert_eq!(host[1], "Host summary");
        assert_eq!(host[6], crate::history_view::HOST_STATE);
        assert_eq!(host[5], "read at both times");
    }

    /// PX-092-G01: an unread (denied, unavailable) state, a failed or
    /// incomplete scan and a pause are gaps: never compared as a state,
    /// never `run state changed`, and a change between a state and a gap,
    /// or between two gap reasons, is a change of coverage.
    #[test]
    fn an_unread_run_state_is_a_gap_and_never_a_run_state_change() {
        let second = Duration::from_secs(1);
        let unread = |key: &ProcessKey, reason| {
            watched(
                key,
                Observation::Read {
                    cpu_over_ms: 1_000,
                    cpu: Reading::Sample(1.0),
                    resident: Reading::Sample(4096.0),
                    state: crate::history::RunState::Gap(reason),
                },
            )
        };
        let pid = key(900, 1);
        for later in [
            unread(&pid, GapReason::Denied),
            unread(&pid, GapReason::Unavailable),
            watched(&pid, Observation::Missing(GapReason::CollectorError)),
            watched(&pid, Observation::Missing(GapReason::Unavailable)),
            watched(
                &pid,
                Observation::Left(Departure::NotObserved(crate::lastseen::Unobserved::Evicted)),
            ),
        ] {
            let mut history = history(900);
            history.record(at(0), second, HOST, &[sleeping_or(&pid, b'R', 1.0)]);
            history.record(at(1), second, HOST, std::slice::from_ref(&later));
            let rows = super::rows(&history, 0, 1000);
            assert_eq!(rows[0][0], "coverage changed", "{later:?}: {:?}", rows[0]);
            assert!(
                rows[0][6].starts_with("not compared: running (R) at 08:00:00.000 UTC, then gap: "),
                "{:?}",
                rows[0]
            );
            assert!(!rows[0][6].contains("then running"), "{:?}", rows[0]);
        }
        // The same gap at both times compares as nothing stated
        // differently; a different one is a coverage change.
        let mut history = history(900);
        history.record(at(0), second, HOST, &[unread(&pid, GapReason::Denied)]);
        history.record(at(1), second, HOST, &[unread(&pid, GapReason::Denied)]);
        history.record(at(2), second, HOST, &[unread(&pid, GapReason::Unavailable)]);
        let same = super::rows(&history, 0, 1000);
        assert_eq!(same[0][0], "not comparable", "{:?}", same[0]);
        assert_eq!(
            same[0][5],
            "recorded at both times; a figure or run state not read at one of them is missing data, not an exit"
        );
        let other = super::rows(&history, 0, 2000);
        assert_eq!(other[0][0], "coverage changed");
    }

    /// PX-092-G01: two instances under one PID keep separate run states:
    /// the older one stopped and exited, the newer one running, compare as
    /// `removed` and `added`, never as a run state change; a zombie reads as
    /// a zombie and an exited instance as its exit, never as running.
    #[test]
    fn pid_reuse_and_exits_are_never_a_run_state_change() {
        let mut history = history(900);
        let (old, new) = (key(300, 7), key(300, 99));
        let second = Duration::from_secs(1);
        history.record(at(0), second, HOST, &[sleeping_or(&old, b'T', 0.0)]);
        history.record(at(1), second, HOST, &[sleeping_or(&old, b'Z', 0.0)]);
        history.record(
            at(2),
            second,
            HOST,
            &[
                watched(&old, Observation::Left(Departure::Exited(Exit::Replaced))),
                sleeping_or(&new, b'R', 1.0),
            ],
        );
        let rows = super::rows(&history, 1000, 2000);
        let (old_row, new_row) = (row(&rows, &old), row(&rows, &new));
        assert_eq!(old_row[0], "removed");
        assert_eq!(
            old_row[6],
            "not compared: zombie (Z) at 08:00:01.000 UTC, then a scan at 08:00:02.000 UTC found it exited"
        );
        assert_eq!(new_row[0], "added");
        assert_eq!(
            new_row[6],
            "not compared: not recorded at the earlier time, then running (R) at 08:00:02.000 UTC"
        );
        // Stopped then zombie: a run state change of one instance.
        let rows = super::rows(&history, 0, 1000);
        assert_eq!(row(&rows, &old)[0], "run state changed");
        assert_eq!(
            row(&rows, &old)[6],
            "stopped (T) at 08:00:00.000 UTC, then zombie (Z) at 08:00:01.000 UTC"
        );
        for row in super::rows(&history, 0, 2000)
            .iter()
            .chain(&super::rows(&history, 1000, 2000))
        {
            if row[2].starts_with(&format!("instance {}", instance_tag(&old))) {
                assert!(!row[6].contains("running"), "{row:?}");
            }
        }
        // A code proc_pid_stat(5) does not document is named as such.
        let mut history = super::tests::history(900);
        history.record(at(0), second, HOST, &[sleeping_or(&new, b'Q', 1.0)]);
        history.record(at(1), second, HOST, &[sleeping_or(&new, b'R', 1.0)]);
        assert_eq!(
            super::rows(&history, 0, 1000)[0][6],
            "unrecognized state (Q) at 08:00:00.000 UTC, then running (R) at 08:00:01.000 UTC"
        );
    }

    /// PX-092-G01: a state read before the window and kept at its edge
    /// says so instead of a read time the window no longer holds.
    #[test]
    fn a_run_state_read_before_the_window_says_so() {
        let mut history = history(60);
        let pid = key(950, 1);
        let second = Duration::from_secs(1);
        for at_second in 0..=100 {
            history.record(at(at_second), second, HOST, &[sleeping_or(&pid, b'S', 1.0)]);
        }
        history.record(at(101), second, HOST, &[sleeping_or(&pid, b'T', 1.0)]);
        let rows = super::rows(&history, 41_000, 101_000);
        assert_eq!(rows[0][0], "run state changed");
        assert_eq!(
            rows[0][6],
            "sleeping (S) before the window, then stopped (T) at 08:01:41.000 UTC"
        );
    }

    /// PX-092-G01: every run-state cell, for every documented state, an
    /// undocumented one and every gap reason at either time, fits a cell
    /// uncut, so both states and both times are always readable.
    #[test]
    fn every_run_state_cell_fits_uncut() {
        let codes = b"RSDZTtXxKWPIQ";
        let second = Duration::from_secs(1);
        let mut stated: Vec<crate::history::RunState> = codes
            .iter()
            .map(|code| {
                crate::history::RunState::Read(
                    crate::inspector::ProcessState::from_code(*code).unwrap(),
                )
            })
            .collect();
        stated.extend(GapReason::ALL.map(crate::history::RunState::Gap));
        let pid = key(990, 1);
        let mut widest = 0;
        for earlier in &stated {
            for later in &stated {
                let mut history = history(900);
                for (at_second, state) in [(0, *earlier), (1, *later)] {
                    history.record(
                        at(at_second),
                        second,
                        HOST,
                        &[watched(
                            &pid,
                            Observation::Read {
                                cpu_over_ms: 1_000,
                                cpu: Reading::Sample(1.0),
                                resident: Reading::Sample(1.0),
                                state,
                            },
                        )],
                    );
                }
                for (from, to) in [(0, 1000), (1000, 1000), (0, 0)] {
                    for row in super::rows(&history, from, to) {
                        widest = widest.max(row[6].len());
                        assert!(
                            row[6].len() <= crate::history_view::MAX_CELL_BYTES,
                            "{row:?}"
                        );
                    }
                }
                let shown = crate::history_view::shown(
                    &history,
                    crate::history_view::Mode::History,
                    Some(1000),
                    None,
                    1000,
                );
                for row in &shown.rows {
                    assert!(!row[6].ends_with('…'), "{row:?}");
                }
            }
        }
        println!("PX-092-G01 widest run-state cell: {widest} bytes");
    }
}
