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
//!   with the time each was taken and the time between them, in the figure's
//!   unit. Anything else is `not compared`, with both states named.
//! * **No claims.** Two observations show a difference; they say nothing of
//!   its cause, a trend or a leak, and the status line says so.
//! * **Pure and bounded.** A function of the history, the two times and the
//!   window; at most [`crate::history_view::MAX_ROWS`] rows of
//!   [`COLUMNS`] cells, each cut to [`crate::history_view::MAX_CELL_BYTES`]
//!   by the view, and the status to
//!   [`crate::history_view::MAX_STATUS_BYTES`]. No handler, no target.

use srui_sdk::metrics::{format_value, Reading, Unit};

use crate::history::{gap_phrase, window_text, History, HostSeries, ProcessSeries, Series};
use crate::history_view::{clock, instance_tag, reuse_clause};

/// The comparison table's headings.
pub const COLUMNS: [&str; 6] = ["Change", "Process", "Instance", "CPU", "Memory", "Coverage"];

/// What a row says changed between the two times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Recorded at the later time and not at the earlier one.
    Added,
    /// Recorded at the earlier time; a scan established its exit before the
    /// later one.
    Removed,
    /// A figure read at both times differs.
    Changed,
    /// No figure read at both times differs, but what a figure states does
    /// (a sample and a gap, or two different gaps).
    StateChanged,
    /// Every figure was read at both times, with equal values.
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
            Self::Changed => "changed",
            Self::StateChanged => "state changed",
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

fn state_text(history: &History, figure: Figure<'_>, state: Stated) -> String {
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

/// `later − earlier` in the figure's unit, signed: `+48.5 percentage points
/// of one CPU`, `-4.0 KiB resident`, `0 B resident`.
fn difference_text(figure: Figure<'_>, difference: f64) -> String {
    let sign = if difference > 0.0 {
        "+"
    } else if difference < 0.0 {
        "-"
    } else {
        ""
    };
    let size = difference.abs();
    match figure.unit {
        Unit::Percent => format!("{sign}{size:.1} percentage points {}", figure.noun),
        unit => format!("{sign}{} {}", format_value(unit, size), figure.noun),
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
            let difference = now_value - was_value;
            (
                Some(difference != 0.0),
                false,
                format!(
                    "{} = {} ({}) - {} ({}), taken {} apart",
                    difference_text(figure, difference),
                    format_value(figure.unit, now_value),
                    clock(history, now_at, false),
                    format_value(figure.unit, was_value),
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
                state_text(history, figure, was),
                state_text(history, figure, now)
            ),
        ),
    }
}

/// A row for a subject recorded at both times.
fn both_times(
    history: &History,
    figures: [Figure<'_>; 2],
    earlier: u64,
    later: u64,
) -> (Change, [String; 2], String) {
    let [cpu, memory] = figures.map(|figure| figure_cell(history, figure, earlier, later));
    let compared = [cpu.0, memory.0];
    let change = if compared.contains(&Some(true)) {
        Change::Changed
    } else if cpu.1 || memory.1 {
        Change::StateChanged
    } else if compared.iter().all(|c| *c == Some(false)) {
        Change::Unchanged
    } else {
        Change::NotComparable
    };
    let coverage = if compared.iter().all(Option::is_some) {
        "read at both times".to_string()
    } else {
        "recorded at both times; a figure not read at one of them is missing data, not an exit"
            .to_string()
    };
    (change, [cpu.2, memory.2], coverage)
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
        let (change, [cpu, memory], coverage) = match (alive(earlier), alive(later), end) {
            (true, true, _) => both_times(history, figures, earlier, later),
            (true, false, Some((end, departure))) => {
                let exit = clock(history, end, false);
                let cells = figures.map(|figure| {
                    format!(
                        "not compared: {}, then a scan at {exit} found it {}",
                        state_text(history, figure, stated(figure.series, earlier)),
                        departure.verdict()
                    )
                });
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
                let cells = figures.map(|figure| {
                    format!(
                        "not compared: not recorded at the earlier time, then {}",
                        state_text(history, figure, stated(figure.series, later))
                    )
                });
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
                (Change::Neither, [cell.clone(), cell], coverage)
            }
        };
        rows.push(vec![
            change.label().to_string(),
            entry.subject().to_string(),
            instance,
            cpu,
            memory,
            coverage,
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
        let (change, [cpu, memory], coverage) = both_times(history, figures, earlier, later);
        rows.push(vec![
            change.label().to_string(),
            "Host summary".to_string(),
            "this host".to_string(),
            cpu,
            memory,
            coverage,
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
        return (
            format!(
                "Compare: the time {} is older than the {} window, so its samples were evicted · Clear comparison, or Compare from this time to start again",
                clock(history, earlier, true),
                window_text(history.window_ms())
            ),
            Vec::new(),
        );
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
                cpu: Reading::Sample(cpu),
                resident: Reading::Sample(resident),
            },
        )
    }

    fn denied(key: &ProcessKey) -> Watched {
        watched(
            key,
            Observation::Read {
                cpu: Reading::Gap(GapReason::Denied),
                resident: Reading::Gap(GapReason::Denied),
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
        assert_eq!(other[0], "state changed");
        assert_eq!(
            other[3],
            "not compared: 3.0% at 08:00:01.000 UTC, then gap: collector error, since 08:00:05.000 UTC"
        );
        assert_eq!(
            other[5],
            "recorded at both times; a figure not read at one of them is missing data, not an exit"
        );
        // Never readable: recorded at both times, nothing to compare, and
        // nothing stated differently.
        let hidden = &rows[2];
        assert_eq!(hidden[0], "not comparable");
        assert_eq!(
            hidden[3],
            "not compared: gap: permission denied, since 08:00:00.000 UTC, then gap: permission denied, since 08:00:00.000 UTC"
        );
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
            "0 B resident = 4.0 KiB (08:00:06.000 UTC) - 4.0 KiB (08:00:00.000 UTC), taken 6.000 s apart"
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

    /// Two different gaps are a change of state; the same gap at both times
    /// is not (Mutation testing, M8).
    #[test]
    fn two_different_gaps_are_a_state_change_and_the_same_gap_is_not() {
        let mut history = history(900);
        let pid = key(700, 1);
        let gap = |reason| {
            watched(
                &pid,
                Observation::Read {
                    cpu: Reading::Gap(reason),
                    resident: Reading::Gap(reason),
                },
            )
        };
        let second = Duration::from_secs(1);
        history.record(at(0), second, HOST, &[gap(GapReason::WarmingUp)]);
        history.record(at(1), second, HOST, &[gap(GapReason::Denied)]);
        history.record(at(2), second, HOST, &[gap(GapReason::Denied)]);
        let rows = super::rows(&history, 0, 1000);
        assert_eq!(rows[0][0], "state changed");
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
    }
}
