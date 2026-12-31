//! The Live/History view (PX-091; design §§6.3, 11, 12, 18): an explicit
//! choice between the live view and a read-only look at what the process
//! history (PX-090) recorded at a chosen time.
//!
//! * **Standard controls only.** A labelled `Column` under the process
//!   region holds a Row of two `Button`s, Live and History, and the status
//!   line, which is the view's source label: `Showing: Live` or
//!   `Showing: History · recording <id> at <time>`. A second Row holds the
//!   time selection, Oldest sample, Earlier sample, Later sample and Newest
//!   sample, and a read-only standard `Table` shows, for the chosen time,
//!   every recorded process instance and the host summary: what each series
//!   stated then (a sample with its unit, or a gap with its reason, never a
//!   zero), when that item was taken, the instance and the recording it came
//!   from. The table is the presentation every client gets, whether or not it
//!   negotiated the metrics profile (§11.1): the profile has no way to mark
//!   one instant of a graph, so a capable client sees the whole recorded
//!   series in the dashboard's drill-down graph (PX-073-G01) and the chosen
//!   instant here, and a base client sees the drill-down's fallback table and
//!   this one.
//! * **A separate projection.** History never touches the live rows, the
//!   inspector, the panels or any other node: it publishes only this view's
//!   nodes and its own model, in new authoritative commits. The live
//!   SemanticStore revision only ever advances (§12.1); no earlier revision,
//!   commit or journal entry is replayed to show the past, and the history
//!   store is not the §18.1 journal. The live collection goes on under its
//!   policy: every sample is applied, recorded and published as in Live.
//! * **Read-only.** While History is shown the action gate refuses Prepare
//!   and Confirm and publishes them disabled ([`crate::actions::gate_of`]),
//!   and an intent prepared before is withdrawn, so returning to Live never
//!   brings an old action back. No history row is a target: the table has
//!   no selection and no handler, and nothing in it names a row of the
//!   process table.
//! * **Kept while inspected.** While History is shown, no recorded history
//!   is dropped for being unwatched: every history that exists stays watched
//!   (so a PID reuse can be inspected side by side), within the store's own
//!   bounds (4 processes, 256 KiB). Choosing Live releases them to PX-090's
//!   rule: one nobody watches is dropped at the next sample.
//! * **Bounded state.** The mode, one chosen offset, and the published
//!   controls and at most [`MAX_ROWS`] rows of [`COLUMNS`] cells of at most
//!   [`MAX_CELL_BYTES`] bytes. Nothing is persisted: a restarted srtop is a
//!   new recording and starts in Live. Choosing Live empties the table.
//! * **Comparison (PX-092).** In History a second Row holds Compare from
//!   this time, which keeps the chosen time, Clear comparison and a status,
//!   and a second read-only `Table` over its own model compares the kept
//!   time with the chosen one ([`crate::history_compare`]). It is part of
//!   the view: the same commit as the step that changes it, the same
//!   session-wide state, collapsed in Live. Live and Clear forget the kept
//!   time; one older than the window shows no rows. Its buttons name only
//!   themselves, its table has no handler, and History keeps every process
//!   action refused, so no comparison can act on a process.
//! * **Run state (PX-092-G01).** The table's last column is the run state
//!   the history's change log holds at the chosen time: the state with the
//!   time of the scan that read it (every later scan up to the chosen time
//!   read the same), or a gap with its reason, never a state. An instance
//!   whose exit a scan established reads as that exit, never as its last
//!   state. The time steps reach every run-state item too.
//! * **Idle wire.** The status names the chosen time, not a sample count, so
//!   while the chosen time stays within the window an unchanging host still
//!   publishes nothing; a commit happens only when something shown changes
//!   (a button becomes usable, the chosen time ages out of the window).

use std::hash::{Hash, Hasher};

use srui_sdk::metrics::{format_value, Reading, Unit};
use srui_sdk::{
    Button, Column, EnumToken, ItemId, ModelId, NodeId, Operation, PropertyRef, Row, SpacingRole,
    Table, Text, TextRole, TypeRef, Value, Visibility, ENABLED, LABEL,
};
use srui_semantic_tree::ModelItem;
use srui_sessiond::{Session, SessionError};

use crate::history::{
    gap_phrase, window_text, History, HostSeries, ProcessHistory, ProcessSeries, RunState,
    RunStateLog, Series,
};
use crate::inspector::ProcessState;
use crate::source::{Observed, ProcessKey};

/// The view's column.
pub const HISTORY_VIEW: NodeId = NodeId::new(204);
/// The Row of the Live and History buttons and the status line.
pub const HISTORY_MODE_ROW: NodeId = NodeId::new(205);
pub const HISTORY_LIVE: NodeId = NodeId::new(206);
pub const HISTORY_SHOW: NodeId = NodeId::new(207);
/// The source label: which view is shown, and in History the recording and
/// the chosen time.
pub const HISTORY_STATUS: NodeId = NodeId::new(208);
/// The Row of the time selection buttons, collapsed in Live.
pub const HISTORY_TIME_ROW: NodeId = NodeId::new(209);
pub const HISTORY_OLDEST: NodeId = NodeId::new(210);
pub const HISTORY_EARLIER: NodeId = NodeId::new(211);
pub const HISTORY_LATER: NodeId = NodeId::new(212);
pub const HISTORY_NEWEST: NodeId = NodeId::new(213);
/// The recorded samples at the chosen time, collapsed in Live.
pub const HISTORY_TABLE: NodeId = NodeId::new(214);
/// The Row of the comparison's buttons and its status, collapsed in Live
/// (PX-092).
pub const COMPARE_ROW: NodeId = NodeId::new(215);
/// Keeps the chosen time as one side of a comparison.
pub const COMPARE_MARK: NodeId = NodeId::new(216);
/// Forgets the time kept for comparison.
pub const COMPARE_CLEAR: NodeId = NodeId::new(217);
/// The comparison's status: what is compared, or what to do next.
pub const COMPARE_STATUS: NodeId = NodeId::new(218);
/// The differences between the kept time and the chosen time, collapsed
/// unless a time is kept.
pub const COMPARE_TABLE: NodeId = NodeId::new(219);
pub const NODE_COUNT: usize = 16;
/// The table's model.
pub const HISTORY_MODEL: ModelId = ModelId::new(5);
/// The comparison table's model (PX-092).
pub const COMPARE_MODEL: ModelId = ModelId::new(6);

// Numbered right after the dashboard's nodes, below the action panels'
// range; the models sit between the shell's sections and the dashboard's.
const _: () = assert!(
    HISTORY_VIEW.get() == crate::dashboard::PANELS_HIDDEN.get() + 3
        && COMPARE_ROW.get() == HISTORY_TABLE.get() + 1
        && COMPARE_TABLE.get() - HISTORY_VIEW.get() + 1 == NODE_COUNT as u64
        && COMPARE_TABLE.get() < crate::actions::PANEL_RANGE_START
        && HISTORY_MODEL.get() == crate::network::NETWORK_MODEL.get() + 1
        && COMPARE_MODEL.get() == HISTORY_MODEL.get() + 1
        && COMPARE_MODEL.get() < crate::dashboard::FIRST_MODEL
);

pub const VIEW_LABEL: &str = "History view";
pub const LIVE_LABEL: &str = "Live";
pub const LIVE_DESCRIPTION: &str = "Shows the latest scan: the process table, inspector, actions and panels are live. Leaves the recorded history; nothing recorded is replayed.";
pub const HISTORY_LABEL: &str = "History";
pub const HISTORY_DESCRIPTION: &str = "Shows what the process history recorded at a chosen time, in its own read-only table. Every process action is disabled while it is shown; the live table keeps updating.";
pub const TABLE_LABEL: &str = "Recorded samples at the chosen time";
pub const TABLE_DESCRIPTION: &str = "Read-only: one row per recorded process instance and the host summary, with the value each series held at the chosen time, when it was taken, the instance and the recording, and the run state the latest scan up to then read, with when it was read. A gap is named with its reason, never shown as zero or as a state. Nothing here can be acted on.";
pub const MARK_LABEL: &str = "Compare from this time";
pub const MARK_DESCRIPTION: &str = "Keeps the chosen recorded time as one side of a comparison; then choose another recorded time to see what differs between the two. Nothing is acted on.";
pub const CLEAR_LABEL: &str = "Clear comparison";
pub const CLEAR_DESCRIPTION: &str =
    "Forgets the time kept for comparison and empties the comparison table.";
pub const COMPARE_TABLE_LABEL: &str = "Differences between two recorded times";
pub const COMPARE_TABLE_DESCRIPTION: &str = "Read-only: one row per recorded process instance and the host summary, matched by the whole process key, never by PID or name: added, removed (a scan established its exit), run state changed (a state read at both times differs; both are named with when each was read), changed, coverage changed, unchanged or not comparable. Each difference is the later reading minus the earlier, with when each was taken; a gap is missing data, never an exit or a zero. Two observations show no cause, trend or leak. Nothing here can be acted on.";

/// The table's headings.
pub const COLUMNS: [&str; 7] = [
    "Process",
    "Instance",
    "Taken at",
    "CPU",
    "Memory",
    "Source",
    "Run state",
];
/// Whether the dashboard window's History page shows the fact alone in
/// each cell ([`WINDOW_COLUMNS`]) where the shell's table shows sentences.
const WINDOW_SHORT_CELLS: bool = true;
/// The most rows: every process history and the host summary.
pub const MAX_ROWS: usize = crate::history::MAX_HISTORY_PROCESSES + 1;
/// The longest cell, cut mark included.
pub const MAX_CELL_BYTES: usize = 192;
/// The longest status, cut mark included.
pub const MAX_STATUS_BYTES: usize = 512;

/// Which view is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Live,
    History,
}

/// One time selection button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Oldest,
    Earlier,
    Later,
    Newest,
}

impl Step {
    pub const ALL: [Self; 4] = [Self::Oldest, Self::Earlier, Self::Later, Self::Newest];

    pub const fn node(self) -> NodeId {
        match self {
            Self::Oldest => HISTORY_OLDEST,
            Self::Earlier => HISTORY_EARLIER,
            Self::Later => HISTORY_LATER,
            Self::Newest => HISTORY_NEWEST,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Oldest => "Oldest sample",
            Self::Earlier => "Earlier sample",
            Self::Later => "Later sample",
            Self::Newest => "Newest sample",
        }
    }

    const fn description(self) -> &'static str {
        match self {
            Self::Oldest => "Chooses the oldest time the history still keeps.",
            Self::Earlier => "Chooses the recorded time just before the one shown.",
            Self::Later => "Chooses the recorded time just after the one shown.",
            Self::Newest => {
                "Chooses the newest recorded time. It stays chosen as later samples arrive."
            }
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

/// Everything the view's nodes show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub status: String,
    pub live_enabled: bool,
    pub history_enabled: bool,
    /// Each [`Step`]'s button, in [`Step::ALL`] order.
    pub steps: [bool; 4],
    /// Whether the time row and the table are shown (History) or collapsed.
    pub expanded: bool,
    /// The table's rows, each [`COLUMNS`] cells.
    pub rows: Vec<Vec<String>>,
    /// The comparison's status (PX-092).
    pub compare_status: String,
    /// Compare from this time and Clear comparison.
    pub mark_enabled: bool,
    pub clear_enabled: bool,
    /// Whether the comparison table is shown: in History, with a kept time.
    pub compare_expanded: bool,
    /// The comparison table's rows, each
    /// [`crate::history_compare::COLUMNS`] cells.
    pub compare_rows: Vec<Vec<String>>,
}

/// `text` cut to at most `limit` encoded bytes, cut mark included.
fn cut(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        text.to_string()
    } else {
        crate::bounded(text, limit - '…'.len_utf8())
    }
}

fn series_of(history: &History) -> impl Iterator<Item = &Series> {
    history
        .processes()
        .iter()
        .flat_map(|entry| ProcessSeries::ALL.into_iter().map(|s| entry.series(s)))
        .chain(HostSeries::ALL.into_iter().filter_map(|s| history.host(s)))
}

/// Every process history's run-state log (PX-092-G01).
fn state_logs(history: &History) -> impl Iterator<Item = &RunStateLog> {
    history.processes().iter().map(ProcessHistory::run_state)
}

/// The time `step` chooses from `at`, if there is one: always an offset at
/// which some series or run-state log holds an item.
pub fn step_target(history: &History, at: Option<u64>, step: Step) -> Option<u64> {
    match (step, at) {
        (Step::Oldest, _) => series_of(history)
            .filter_map(|s| s.first().map(|(o, _)| o))
            .chain(state_logs(history).filter_map(|s| s.first().map(|(o, _)| o)))
            .min(),
        (Step::Newest, _) => series_of(history)
            .filter_map(|s| s.last().map(|(o, _)| o))
            .chain(state_logs(history).filter_map(|s| s.last().map(|(o, _)| o)))
            .max(),
        (Step::Earlier, Some(at)) => series_of(history)
            .filter_map(|s| s.offset_before(at))
            .chain(state_logs(history).filter_map(|s| s.offset_before(at)))
            .max(),
        (Step::Later, Some(at)) => series_of(history)
            .filter_map(|s| s.offset_after(at))
            .chain(state_logs(history).filter_map(|s| s.offset_after(at)))
            .min(),
        (Step::Earlier | Step::Later, None) => None,
    }
}

/// The wall-clock time of `offset`, to the millisecond: `08:00:12.250 UTC`,
/// or with the date when `dated`.
pub(crate) fn clock(history: &History, offset: u64, dated: bool) -> String {
    clock_at(history.recording(), offset, dated)
}

/// [`clock`] on any recording's timeline (PX-093's alerts have their own).
pub(crate) fn clock_at(recording: &crate::history::Recording, offset: u64, dated: bool) -> String {
    let time = recording.time_at(offset);
    let millis = time
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.subsec_millis());
    match crate::metric::format_utc(time) {
        Some(text) => {
            let text = text.trim_end_matches(" UTC");
            let text = if dated {
                text
            } else {
                text.split_once(' ').map_or(text, |(_, time)| time)
            };
            format!("{text}.{millis:03} UTC")
        }
        None => "before 1970".to_string(),
    }
}

const READ_ONLY_CLAUSE: &str = "read-only: every process action is disabled while History is shown · live collection continues · choose Live for current data";

/// Whether Compare from this time may keep the chosen time (PX-092): in
/// History, at a chosen time still within the window and not already kept.
/// The one rule for the button's state and for its handler, so a forged
/// click is refused exactly where the button is disabled.
pub fn can_mark(
    history: &History,
    mode: Mode,
    at: Option<u64>,
    baseline: Option<u64>,
    now_ms: u64,
) -> bool {
    let cutoff = now_ms.saturating_sub(history.window_ms());
    mode == Mode::History && at.is_some_and(|at| at >= cutoff && Some(at) != baseline)
}

/// What the view shows in `mode` at the chosen offset `at`, with the time
/// kept for comparison `baseline`, for a history whose newest instant is
/// `now_ms` on its recording's timeline.
pub fn shown(
    history: &History,
    mode: Mode,
    at: Option<u64>,
    baseline: Option<u64>,
    now_ms: u64,
) -> Shown {
    let recording = history.recording();
    let window = window_text(history.window_ms());
    if mode == Mode::Live {
        return Shown {
            status: cut(
                &format!(
                    "Showing: Live · the process table, inspector, actions and panels show the latest scan · History shows what recording {} kept (up to {window}), read-only",
                    recording.id()
                ),
                MAX_STATUS_BYTES,
            ),
            live_enabled: false,
            history_enabled: true,
            steps: [false; 4],
            expanded: false,
            rows: Vec::new(),
            compare_status: LIVE_COMPARE_STATUS.to_string(),
            mark_enabled: false,
            clear_enabled: false,
            compare_expanded: false,
            compare_rows: Vec::new(),
        };
    }
    let mut steps = [false; 4];
    for step in Step::ALL {
        steps[step.index()] =
            step_target(history, at, step).is_some_and(|target| Some(target) != at);
    }
    let cutoff = now_ms.saturating_sub(history.window_ms());
    let (status, rows) = match at {
        None => (
            format!(
                "Showing: History · recording {} · nothing has been recorded yet · {READ_ONLY_CLAUSE}",
                recording.id()
            ),
            Vec::new(),
        ),
        Some(at) if at < cutoff => (
            format!(
                "Showing: History · recording {} · the chosen time {} is older than the {window} window, so its samples were evicted · choose Oldest sample or Newest sample · {READ_ONLY_CLAUSE}",
                recording.id(),
                clock(history, at, true)
            ),
            Vec::new(),
        ),
        Some(at) => (
            format!(
                "Showing: History · recording {} at {} · {READ_ONLY_CLAUSE}",
                recording.id(),
                clock(history, at, true)
            ),
            rows(history, at),
        ),
    };
    let (compare_status, compare_rows) =
        crate::history_compare::compared(history, at, baseline, now_ms);
    Shown {
        status: cut(&status, MAX_STATUS_BYTES),
        live_enabled: true,
        history_enabled: false,
        steps,
        expanded: true,
        rows,
        compare_status: cut(&compare_status, MAX_STATUS_BYTES),
        mark_enabled: can_mark(history, mode, at, baseline, now_ms),
        clear_enabled: baseline.is_some(),
        compare_expanded: baseline.is_some(),
        compare_rows: cut_rows(compare_rows),
    }
}

/// The host summary's run-state cell: a host has none.
pub(crate) const HOST_STATE: &str = "not recorded: a host has no run state";

/// The comparison's status in Live, where its row is collapsed.
const LIVE_COMPARE_STATUS: &str = "Compare: choose History to compare two recorded times";

/// Every cell cut to [`MAX_CELL_BYTES`].
fn cut_rows(rows: Vec<Vec<String>>) -> Vec<Vec<String>> {
    rows.into_iter()
        .map(|row| {
            row.into_iter()
                .map(|cell| cut(&cell, MAX_CELL_BYTES))
                .collect()
        })
        .collect()
}

/// ` · PID reused: instance N of M recorded under it` when another recorded
/// instance has `key`'s source, host, boot, PID namespace and PID (or TID),
/// ordered by recording start; `None` otherwise.
pub(crate) fn reuse_clause(processes: &[ProcessHistory], key: &ProcessKey) -> Option<String> {
    let identity = reuse_identity(key)?;
    let mut same: Vec<_> = processes
        .iter()
        .filter(|other| reuse_identity(other.key()).is_some_and(|id| id == identity))
        .collect();
    if same.len() < 2 {
        return None;
    }
    same.sort_by_key(|other| (other.since_ms(), other.ended().is_none()));
    let rank = same
        .iter()
        .position(|other| other.key() == key)
        .map_or(0, |index| index + 1);
    let what = if key.thread.is_some() { "TID" } else { "PID" };
    Some(format!(
        " · {what} reused: instance {rank} of {} recorded under it",
        same.len()
    ))
}

/// A key's identity without its creation token: two keys equal here and
/// different as wholes are two instances under one reused PID (or TID).
fn reuse_identity(key: &ProcessKey) -> Option<impl PartialEq + '_> {
    match key.pid {
        Observed::Known(pid) => Some((
            &key.source,
            &key.host,
            &key.boot,
            &key.pid_namespace,
            pid,
            key.thread.as_ref().map(|thread| thread.tid),
        )),
        Observed::Missing(_) => None,
    }
}

/// A short, fixed label of one process instance: the same key always reads
/// the same, and two instances under one PID read differently.
pub fn instance_tag(key: &ProcessKey) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    format!("{:08x}", hasher.finish() as u32)
}

/// What `series` held at `at`, in words: a sample with its unit and `what`,
/// or a gap with its reason and start.
fn reading_cell(
    history: &History,
    series: &Series,
    at: u64,
    unit: Unit,
    what: &str,
) -> (Option<u64>, String) {
    match series.at_or_before(at) {
        Some((offset, Reading::Sample(value))) => (
            Some(offset),
            format!("{} {what}", format_value(unit, value)),
        ),
        Some((offset, Reading::Gap(reason))) => {
            let since = if series.first().map(|(first, _)| first) == Some(offset)
                && series.began_before_window()
            {
                "began before the window".to_string()
            } else {
                format!("since {}", clock(history, offset, false))
            };
            (
                Some(offset),
                format!("gap: {}, {since}", gap_phrase(reason)),
            )
        }
        None => (None, "no sample kept at this time".to_string()),
    }
}

/// A run state in words, with its code: `sleeping (S)`, `stopped (T)`, or
/// `unrecognized state (Q)` for a code `proc_pid_stat(5)` does not
/// document (PX-092-G01).
pub(crate) fn state_words(state: ProcessState) -> String {
    match state.meaning() {
        Some(meaning) => format!("{meaning} ({})", state.code()),
        None => format!("unrecognized state ({})", state.code()),
    }
}

/// When a run-state item was read: `at 08:00:02.000 UTC`, or `before the
/// window` for the item kept at the window's edge, whose read time is gone.
pub(crate) fn state_read(history: &History, log: &RunStateLog, offset: u64) -> String {
    if log.first().map(|(first, _)| first) == Some(offset) && log.began_before_window() {
        "before the window".to_string()
    } else {
        format!("at {}", clock(history, offset, false))
    }
}

/// A run-state gap with its reason and start, as a figure's gap reads.
pub(crate) fn state_gap(
    history: &History,
    log: &RunStateLog,
    offset: u64,
    reason: srui_sdk::metrics::GapReason,
) -> String {
    let since = if log.first().map(|(first, _)| first) == Some(offset) && log.began_before_window()
    {
        "began before the window".to_string()
    } else {
        format!("since {}", clock(history, offset, false))
    };
    format!("gap: {}, {since}", gap_phrase(reason))
}

/// What the run-state log holds at `at`, in words (PX-092-G01): the state
/// with when the scan that read it ran, or a gap with its reason, never a
/// state.
fn run_state_cell(history: &History, log: &RunStateLog, at: u64) -> String {
    match log.at_or_before(at) {
        Some((offset, RunState::Read(state))) => format!(
            "{}: read {}; every later scan up to this time read the same",
            state_words(state),
            state_read(history, log, offset)
        ),
        Some((offset, RunState::Gap(reason))) => state_gap(history, log, offset, reason),
        None => "no run state kept at this time".to_string(),
    }
}

/// The table's rows at `at`: every process history in admission order, then
/// the host summary when the history keeps it.
fn rows(history: &History, at: u64) -> Vec<Vec<String>> {
    let recording = history.recording().id();
    let processes = history.processes();
    let mut rows = Vec::with_capacity(MAX_ROWS);
    for entry in processes {
        let key = entry.key();
        let since = clock(history, entry.since_ms(), false);
        let mut instance = format!("instance {} · recorded from {since}", instance_tag(key));
        match entry.ended() {
            Some((end, departure)) => instance.push_str(&format!(
                " until a scan at {} found it {}; read-only",
                clock(history, end, false),
                departure.verdict()
            )),
            None => instance.push_str(" · still recorded"),
        }
        // A PID (or TID) reused by another recorded instance: say which of
        // them this one is, oldest recording first.
        if let Some(clause) = reuse_clause(processes, key) {
            instance.push_str(&clause);
        }
        let cells = match entry.ended() {
            _ if at < entry.since_ms() => {
                let text = format!("not recorded yet: its recording began {since}");
                [
                    text.clone(),
                    "not recorded yet".into(),
                    "not recorded yet".into(),
                    "not recorded yet".into(),
                ]
            }
            // An established exit, never its last run state.
            Some((end, departure)) if at >= end => [
                format!(
                    "after a scan at {} found it {}",
                    clock(history, end, false),
                    departure.verdict()
                ),
                departure.verdict().to_string(),
                departure.verdict().to_string(),
                departure.verdict().to_string(),
            ],
            _ => {
                let (cpu_at, cpu) = reading_cell(
                    history,
                    entry.series(ProcessSeries::CpuShare),
                    at,
                    Unit::Percent,
                    "of one CPU",
                );
                let (memory_at, memory) = reading_cell(
                    history,
                    entry.series(ProcessSeries::Resident),
                    at,
                    Unit::Bytes,
                    "resident",
                );
                let taken = cpu_at
                    .max(memory_at)
                    .map_or("no sample kept at this time".to_string(), |offset| {
                        clock(history, offset, false)
                    });
                [
                    taken,
                    cpu,
                    memory,
                    run_state_cell(history, entry.run_state(), at),
                ]
            }
        };
        let [taken, cpu, memory, state] = cells;
        rows.push(vec![
            entry.subject().to_string(),
            instance,
            taken,
            cpu,
            memory,
            format!("recording {recording} · {}", key.source.0),
            state,
        ]);
    }
    if let (Some(cpu), Some(memory)) = (
        history.host(HostSeries::CpuBusy),
        history.host(HostSeries::MemoryUsed),
    ) {
        let (cpu_at, cpu) = reading_cell(history, cpu, at, Unit::Percent, "busy, all CPUs");
        let (memory_at, memory) = reading_cell(history, memory, at, Unit::Bytes, "used");
        let taken = cpu_at
            .max(memory_at)
            .map_or("no sample kept at this time".to_string(), |offset| {
                clock(history, offset, false)
            });
        rows.push(vec![
            "Host summary".to_string(),
            format!("this host · recorded from {}", clock(history, 0, false)),
            taken,
            cpu,
            memory,
            format!("recording {recording} · host summary"),
            HOST_STATE.to_string(),
        ]);
    }
    cut_rows(rows)
}

/// The table's headings in the dashboard's window (PX-073-G15, second
/// round): each cell there is the fact alone, so no cell is cut in a page
/// that has the room.
pub const WINDOW_COLUMNS: [&str; 10] = [
    "PID",
    "Process",
    "CPU",
    "Memory",
    "Run state",
    "Taken at",
    "State read",
    "Instance",
    "Recorded from",
    "Note",
];
/// What the window's table says where there is no figure, state or time to
/// state at the chosen time; its Note cell says why.
pub const WINDOW_NO_FIGURE: &str = "—";
/// The longest cell of the window's table, and the longest Note, cut mark
/// included: together never more than a shell row's cells.
const MAX_WINDOW_CELL_BYTES: usize = 64;
const MAX_WINDOW_NOTE_BYTES: usize = MAX_CELL_BYTES;
const _: () = assert!(
    (WINDOW_COLUMNS.len() - 1) * MAX_WINDOW_CELL_BYTES + MAX_WINDOW_NOTE_BYTES
        <= COLUMNS.len() * MAX_CELL_BYTES
);
/// What the short cells leave out, as the window's table says it in its
/// help: every explanation that was in a cell.
pub const WINDOW_TABLE_HELP: &str = " In this window each cell is the fact alone. CPU is a \
     share of one CPU for a process and the busy share of all logical CPUs for the host. \
     Memory is resident memory for a process and memory used for the host. Run state is the \
     state the latest scan up to the chosen time read; State read says when, and every later \
     scan up to the chosen time read the same. Instance tells apart the instances recorded \
     under one PID. A dash is a figure, state or time not stated at the chosen time: Note \
     says why, and what else is known of the row.";

/// The window's help for its table: the shell's, what the short cells
/// leave out, and which recording every row is of (the source is the one
/// the status bar names).
pub fn window_table_description(history: &History) -> String {
    format!(
        "{TABLE_DESCRIPTION}{WINDOW_TABLE_HELP} Every row is of recording {}, of the source \
         the status bar names.",
        history.recording().id()
    )
}

/// A reading as the window's cell and, for anything but a sample, as a
/// clause of the row's Note.
fn window_reading(
    history: &History,
    series: &Series,
    at: u64,
    unit: Unit,
    what: &str,
    notes: &mut Vec<String>,
) -> (Option<u64>, String) {
    match series.at_or_before(at) {
        Some((offset, Reading::Sample(value))) => (Some(offset), format_value(unit, value)),
        Some((offset, Reading::Gap(_))) => {
            let (_, words) = reading_cell(history, series, at, unit, what);
            notes.push(format!("{what} {words}"));
            (Some(offset), WINDOW_NO_FIGURE.to_string())
        }
        None => {
            notes.push(format!("no {what} sample kept at this time"));
            (None, WINDOW_NO_FIGURE.to_string())
        }
    }
}

/// The window's rows at `at`: the same rows as [`rows`], in the same
/// order, each cell the fact alone ([`WINDOW_COLUMNS`]).
fn window_rows(history: &History, at: u64) -> Vec<Vec<String>> {
    let none = || WINDOW_NO_FIGURE.to_string();
    let taken_at =
        |offset: Option<u64>| offset.map_or_else(none, |offset| clock(history, offset, false));
    let processes = history.processes();
    let mut rows = Vec::with_capacity(MAX_ROWS);
    for entry in processes {
        let key = entry.key();
        let pid = match (&key.pid, &key.thread) {
            (Observed::Known(pid), Some(thread)) => format!("{pid}/{}", thread.tid),
            (Observed::Known(pid), None) => pid.to_string(),
            (Observed::Missing(_), _) => none(),
        };
        // The subject is `PID 4421 · rdash-net`: the name is its own cell.
        let name = match entry.subject().split_once(" · ") {
            Some((_, name)) => name,
            None => entry.subject(),
        };
        let since = clock(history, entry.since_ms(), false);
        let mut notes = Vec::new();
        let [cpu, memory, state, taken, state_at] = match entry.ended() {
            _ if at < entry.since_ms() => {
                notes.push("not recorded yet at this time".to_string());
                [none(), none(), none(), none(), none()]
            }
            // An established exit, never its last run state.
            Some((end, departure)) if at >= end => {
                notes.push(format!(
                    "a scan at {} found it {}; read-only",
                    clock(history, end, false),
                    departure.verdict()
                ));
                [
                    none(),
                    none(),
                    departure.verdict().to_string(),
                    none(),
                    none(),
                ]
            }
            ended => {
                let (cpu_at, cpu) = window_reading(
                    history,
                    entry.series(ProcessSeries::CpuShare),
                    at,
                    Unit::Percent,
                    "CPU",
                    &mut notes,
                );
                let (memory_at, memory) = window_reading(
                    history,
                    entry.series(ProcessSeries::Resident),
                    at,
                    Unit::Bytes,
                    "memory",
                    &mut notes,
                );
                let log = entry.run_state();
                let (state, state_at) = match log.at_or_before(at) {
                    Some((offset, RunState::Read(state))) => {
                        let read = state_read(history, log, offset);
                        (
                            match state.meaning() {
                                Some(meaning) => meaning.to_string(),
                                None => state_words(state),
                            },
                            read.strip_prefix("at ").unwrap_or(&read).to_string(),
                        )
                    }
                    Some((offset, RunState::Gap(reason))) => {
                        notes.push(format!(
                            "run state {}",
                            state_gap(history, log, offset, reason)
                        ));
                        (none(), none())
                    }
                    None => {
                        notes.push("no run state kept at this time".to_string());
                        (none(), none())
                    }
                };
                if let Some((end, departure)) = ended {
                    notes.push(format!(
                        "recorded until a scan at {} found it {}; read-only",
                        clock(history, end, false),
                        departure.verdict()
                    ));
                }
                [
                    cpu,
                    memory,
                    state,
                    taken_at(cpu_at.max(memory_at)),
                    state_at,
                ]
            }
        };
        // A PID (or TID) reused by another recorded instance.
        if let Some(clause) = reuse_clause(processes, key) {
            notes.push(clause.trim_start_matches(" · ").to_string());
        }
        rows.push(vec![
            pid,
            name.to_string(),
            cpu,
            memory,
            state,
            taken,
            state_at,
            instance_tag(key),
            since,
            notes.join(" · "),
        ]);
    }
    if let (Some(cpu), Some(memory)) = (
        history.host(HostSeries::CpuBusy),
        history.host(HostSeries::MemoryUsed),
    ) {
        let mut notes = Vec::new();
        let (cpu_at, cpu) = window_reading(history, cpu, at, Unit::Percent, "CPU", &mut notes);
        let (memory_at, memory) =
            window_reading(history, memory, at, Unit::Bytes, "memory", &mut notes);
        rows.push(vec![
            none(),
            "Host".to_string(),
            cpu,
            memory,
            none(),
            taken_at(cpu_at.max(memory_at)),
            none(),
            "this host".to_string(),
            clock(history, 0, false),
            notes.join(" · "),
        ]);
    }
    rows.into_iter()
        .map(|row| {
            let last = row.len() - 1;
            row.into_iter()
                .enumerate()
                .map(|(column, cell)| {
                    cut(
                        &cell,
                        if column == last {
                            MAX_WINDOW_NOTE_BYTES
                        } else {
                            MAX_WINDOW_CELL_BYTES
                        },
                    )
                })
                .collect()
        })
        .collect()
}

/// [`shown`] as the dashboard's window shows it: the same view with the
/// table's rows as [`WINDOW_COLUMNS`] cells.
pub fn shown_in_window(
    history: &History,
    mode: Mode,
    at: Option<u64>,
    baseline: Option<u64>,
    now_ms: u64,
) -> Shown {
    let mut target = shown(history, mode, at, baseline, now_ms);
    if let (false, Some(at)) = (target.rows.is_empty(), at) {
        target.rows = window_rows(history, at);
    }
    target
}

fn row_value(cells: &[String]) -> Value {
    Value::List(
        cells
            .iter()
            .map(|cell| Value::from(cell.as_str()))
            .collect(),
    )
}

fn visibility(expanded: bool) -> Value {
    Value::from(EnumToken::from(if expanded {
        Visibility::Visible
    } else {
        Visibility::Collapsed
    }))
}

/// The view: its mode and chosen time, and what the client holds.
#[derive(Debug, Clone)]
pub struct HistoryView {
    mode: Mode,
    at: Option<u64>,
    /// The time kept by Compare from this time (PX-092): History only.
    baseline: Option<u64>,
    published: Shown,
    /// The published rows' item IDs, in table order.
    items: Vec<ItemId>,
    /// The comparison table's item IDs, in table order.
    compare_items: Vec<ItemId>,
    /// The next free item ID, shared by both models.
    next_item: u64,
    /// Whether the view is the History page of the dashboard's window,
    /// whose table shows [`WINDOW_COLUMNS`].
    window: bool,
}

/// What a failed change puts back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub mode: Mode,
    pub at: Option<u64>,
    pub baseline: Option<u64>,
}

/// The operations of one publication and the item IDs after it.
struct Planned {
    operations: Vec<Operation>,
    items: Vec<ItemId>,
    compare_items: Vec<ItemId>,
    next_item: u64,
}

/// Turns `held` rows of `model` into `target` rows: updated in place when
/// their count is the same, otherwise replaced whole with fresh item IDs.
pub(crate) fn plan_rows(
    model: ModelId,
    held: &[Vec<String>],
    target: &[Vec<String>],
    items: &mut Vec<ItemId>,
    next_item: &mut u64,
    operations: &mut Vec<Operation>,
) {
    if held == target {
        return;
    }
    if held.len() == target.len() {
        // The same subjects in the same order: update in place.
        let changed: Vec<ModelItem> = items
            .iter()
            .zip(held.iter().zip(target))
            .filter(|(_, (was, now))| was != now)
            .map(|(item, (_, now))| ModelItem::with_value(*item, row_value(now)))
            .collect();
        operations.push(Operation::model_update(model, None, changed));
        return;
    }
    if !items.is_empty() {
        operations.push(Operation::model_delete_items(model, items.iter().copied()));
    }
    *items = (0..target.len() as u64)
        .map(|offset| ItemId::new(*next_item + offset))
        .collect();
    *next_item += target.len() as u64;
    if !target.is_empty() {
        operations.push(Operation::model_insert(
            model,
            0,
            items
                .iter()
                .zip(target)
                .map(|(item, row)| ModelItem::with_value(*item, row_value(row))),
        ));
    }
}

impl HistoryView {
    /// Creates the view's nodes and model under `parent`, in Live, in one
    /// transaction.
    pub fn create(
        session: &Session,
        parent: NodeId,
        history: &History,
        now_ms: u64,
    ) -> Result<Self, SessionError> {
        let shown = shown(history, Mode::Live, None, None, now_ms);
        let window = WINDOW_SHORT_CELLS && crate::dashboard::is_installed(session);
        session.transaction(|ui| {
            ui.apply_op(&Operation::create_model(HISTORY_MODEL, TypeRef::TABLE, 0))?;
            ui.apply_op(&Operation::create_model(COMPARE_MODEL, TypeRef::TABLE, 0))?;
            Column::builder(HISTORY_VIEW)
                .parent(parent)
                .spacing_role(SpacingRole::Tight)
                .create(ui)?;
            ui.set(HISTORY_VIEW, LABEL, VIEW_LABEL)?;
            Row::builder(HISTORY_MODE_ROW)
                .parent(HISTORY_VIEW)
                .spacing_role(SpacingRole::Normal)
                .create(ui)?;
            for (button, label, description, enabled) in [
                (
                    HISTORY_LIVE,
                    LIVE_LABEL,
                    LIVE_DESCRIPTION,
                    shown.live_enabled,
                ),
                (
                    HISTORY_SHOW,
                    HISTORY_LABEL,
                    HISTORY_DESCRIPTION,
                    shown.history_enabled,
                ),
            ] {
                Button::builder(button)
                    .parent(HISTORY_MODE_ROW)
                    .label(label)
                    .accessible_description(description)
                    .create(ui)?;
                ui.set(button, ENABLED, enabled)?;
            }
            Text::builder(HISTORY_STATUS)
                .parent(HISTORY_MODE_ROW)
                .text(shown.status.as_str())
                .role(TextRole::Status)
                .create(ui)?;
            ui.apply_op(&Operation::create_node(
                HISTORY_TIME_ROW,
                TypeRef::ROW,
                Some(HISTORY_VIEW),
                None,
                [
                    (PropertyRef::LABEL, Value::from("Choose a recorded time")),
                    (PropertyRef::VISIBILITY, visibility(shown.expanded)),
                ],
            ))?;
            for step in Step::ALL {
                Button::builder(step.node())
                    .parent(HISTORY_TIME_ROW)
                    .label(step.label())
                    .accessible_description(step.description())
                    .create(ui)?;
                ui.set(step.node(), ENABLED, shown.steps[step.index()])?;
            }
            ui.apply_op(
                &Table::builder(HISTORY_TABLE)
                    .parent(HISTORY_VIEW)
                    .model_ref(HISTORY_MODEL)
                    .columns(COLUMNS.iter().map(|c| Value::from(*c)).collect::<Vec<_>>())
                    .label(TABLE_LABEL)
                    .accessible_description(TABLE_DESCRIPTION)
                    .property(PropertyRef::READ_ONLY, true)
                    .property(PropertyRef::VISIBILITY, visibility(shown.expanded))
                    .into_operation(),
            )?;
            // In the dashboard's window each cell is the fact alone, and
            // the table's help says what the long cells said.
            if window {
                ui.apply_op(
                    &Table::new(HISTORY_TABLE).op_set_columns(
                        WINDOW_COLUMNS
                            .iter()
                            .map(|c| Value::from(*c))
                            .collect::<Vec<_>>(),
                    ),
                )?;
                ui.apply_op(&Operation::set_property(
                    HISTORY_TABLE,
                    PropertyRef::ACCESSIBLE_DESCRIPTION,
                    window_table_description(history),
                ))?;
            }
            // The comparison (PX-092): a Row of two buttons and its status,
            // collapsed in Live, and its table, collapsed until a time is
            // kept.
            ui.apply_op(&Operation::create_node(
                COMPARE_ROW,
                TypeRef::ROW,
                Some(HISTORY_VIEW),
                None,
                [
                    (
                        PropertyRef::LABEL,
                        Value::from("Compare two recorded times"),
                    ),
                    (PropertyRef::VISIBILITY, visibility(shown.expanded)),
                ],
            ))?;
            for (button, label, description, enabled) in [
                (
                    COMPARE_MARK,
                    MARK_LABEL,
                    MARK_DESCRIPTION,
                    shown.mark_enabled,
                ),
                (
                    COMPARE_CLEAR,
                    CLEAR_LABEL,
                    CLEAR_DESCRIPTION,
                    shown.clear_enabled,
                ),
            ] {
                Button::builder(button)
                    .parent(COMPARE_ROW)
                    .label(label)
                    .accessible_description(description)
                    .create(ui)?;
                ui.set(button, ENABLED, enabled)?;
            }
            Text::builder(COMPARE_STATUS)
                .parent(COMPARE_ROW)
                .text(shown.compare_status.as_str())
                .role(TextRole::Status)
                .create(ui)?;
            ui.apply_op(
                &Table::builder(COMPARE_TABLE)
                    .parent(HISTORY_VIEW)
                    .model_ref(COMPARE_MODEL)
                    .columns(
                        crate::history_compare::COLUMNS
                            .iter()
                            .map(|c| Value::from(*c))
                            .collect::<Vec<_>>(),
                    )
                    .label(COMPARE_TABLE_LABEL)
                    .accessible_description(COMPARE_TABLE_DESCRIPTION)
                    .property(PropertyRef::READ_ONLY, true)
                    .property(PropertyRef::VISIBILITY, visibility(shown.compare_expanded))
                    .into_operation(),
            )?;
            Ok(())
        })?;
        Ok(Self {
            mode: Mode::Live,
            at: None,
            baseline: None,
            published: shown,
            items: Vec::new(),
            compare_items: Vec::new(),
            next_item: 1,
            window,
        })
    }

    /// What the view should show now: [`shown`], with the window's short
    /// cells where the view is the dashboard window's History page.
    fn target(&self, history: &History, now_ms: u64) -> Shown {
        if self.window {
            shown_in_window(history, self.mode, self.at, self.baseline, now_ms)
        } else {
            shown(history, self.mode, self.at, self.baseline, now_ms)
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The chosen time on the recording's timeline, in History.
    pub fn at(&self) -> Option<u64> {
        self.at
    }

    /// What the client holds.
    pub fn published(&self) -> &Shown {
        &self.published
    }

    /// The time kept for comparison, in History (PX-092).
    pub fn baseline(&self) -> Option<u64> {
        self.baseline
    }

    pub fn choice(&self) -> Choice {
        Choice {
            mode: self.mode,
            at: self.at,
            baseline: self.baseline,
        }
    }

    /// Puts back a choice a failed publication did not show.
    pub fn restore(&mut self, choice: Choice) {
        self.mode = choice.mode;
        self.at = choice.at;
        self.baseline = choice.baseline;
    }

    /// Chooses `mode`: History starts at the newest recorded time, Live
    /// forgets the chosen time and the time kept for comparison. `false`
    /// when `mode` is already shown.
    pub fn choose(&mut self, history: &History, mode: Mode) -> bool {
        if self.mode == mode {
            return false;
        }
        self.mode = mode;
        self.at = match mode {
            Mode::History => step_target(history, None, Step::Newest),
            Mode::Live => None,
        };
        self.baseline = None;
        true
    }

    /// Keeps the chosen time for comparison (PX-092), by [`can_mark`]: in
    /// History, a time within the window that is not already kept. `false`
    /// otherwise, changing nothing.
    pub fn mark(&mut self, history: &History, now_ms: u64) -> bool {
        if !can_mark(history, self.mode, self.at, self.baseline, now_ms) {
            return false;
        }
        self.baseline = self.at;
        true
    }

    /// Forgets the time kept for comparison (PX-092). `false` in Live or
    /// when none is kept.
    pub fn clear(&mut self) -> bool {
        self.mode == Mode::History && self.baseline.take().is_some()
    }

    /// Takes one time step in History. `false` in Live, or when the step
    /// leads nowhere new.
    pub fn step(&mut self, history: &History, step: Step) -> bool {
        if self.mode != Mode::History {
            return false;
        }
        match step_target(history, self.at, step) {
            Some(target) if Some(target) != self.at => {
                self.at = Some(target);
                true
            }
            _ => false,
        }
    }

    /// Publishes what the view should show now, in one transaction, or
    /// nothing when the client already holds it. Returns whether it
    /// committed. On failure the view still records what the client holds.
    pub fn publish(
        &mut self,
        session: &Session,
        history: &History,
        now_ms: u64,
    ) -> Result<bool, SessionError> {
        let target = self.target(history, now_ms);
        let planned = self.plan(&target);
        if planned.operations.is_empty() {
            return Ok(false);
        }
        session.transaction(|ui| {
            for operation in &planned.operations {
                ui.apply_op(operation)?;
            }
            Ok(())
        })?;
        self.published = target;
        self.items = planned.items;
        self.compare_items = planned.compare_items;
        self.next_item = planned.next_item;
        Ok(true)
    }

    /// The operations that turn what the client holds into `target`, the
    /// rows' item IDs after them, and the next free item ID.
    fn plan(&self, target: &Shown) -> Planned {
        let held = &self.published;
        let mut operations = Vec::new();
        for (node, was, now) in [
            (HISTORY_STATUS, &held.status, &target.status),
            (COMPARE_STATUS, &held.compare_status, &target.compare_status),
        ] {
            if was != now {
                operations.push(Operation::set_property(
                    node,
                    PropertyRef::TEXT,
                    Value::from(now.as_str()),
                ));
            }
        }
        let buttons = [
            (HISTORY_LIVE, held.live_enabled, target.live_enabled),
            (HISTORY_SHOW, held.history_enabled, target.history_enabled),
            (COMPARE_MARK, held.mark_enabled, target.mark_enabled),
            (COMPARE_CLEAR, held.clear_enabled, target.clear_enabled),
        ]
        .into_iter()
        .chain(Step::ALL.into_iter().map(|step| {
            (
                step.node(),
                held.steps[step.index()],
                target.steps[step.index()],
            )
        }));
        for (node, was, now) in buttons {
            if was != now {
                operations.push(Operation::set_property(node, ENABLED, Value::Bool(now)));
            }
        }
        if held.expanded != target.expanded {
            for node in [HISTORY_TIME_ROW, HISTORY_TABLE, COMPARE_ROW] {
                operations.push(Operation::set_property(
                    node,
                    PropertyRef::VISIBILITY,
                    visibility(target.expanded),
                ));
            }
        }
        if held.compare_expanded != target.compare_expanded {
            operations.push(Operation::set_property(
                COMPARE_TABLE,
                PropertyRef::VISIBILITY,
                visibility(target.compare_expanded),
            ));
        }
        let mut items = self.items.clone();
        let mut compare_items = self.compare_items.clone();
        let mut next_item = self.next_item;
        plan_rows(
            HISTORY_MODEL,
            &held.rows,
            &target.rows,
            &mut items,
            &mut next_item,
            &mut operations,
        );
        plan_rows(
            COMPARE_MODEL,
            &held.compare_rows,
            &target.compare_rows,
            &mut compare_items,
            &mut next_item,
            &mut operations,
        );
        Planned {
            operations,
            items,
            compare_items,
            next_item,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{HistoryConfig, Observation, Recording, RecordingId, Watched};
    use crate::lastseen::{Departure, Exit};
    use crate::source::{BootId, CreationToken, HostId, PidNamespaceId, SourceId};
    use srui_sdk::metrics::GapReason;
    use std::time::{Duration, UNIX_EPOCH};

    const SECOND: Duration = Duration::from_secs(1);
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

    fn read(key: &ProcessKey, cpu: f64, resident: f64) -> Watched {
        Watched {
            key: key.clone(),
            subject: "PID 300 · worker".into(),
            observation: Observation::Read {
                cpu: Reading::Sample(cpu),
                resident: Reading::Sample(resident),
                state: crate::history::RunState::Read(
                    crate::inspector::ProcessState::from_code(b'S').unwrap(),
                ),
            },
        }
    }

    fn left(key: &ProcessKey) -> Watched {
        Watched {
            key: key.clone(),
            subject: "PID 300 · worker".into(),
            observation: Observation::Left(Departure::Exited(Exit::Replaced)),
        }
    }

    /// An old instance of PID 300 recorded at 0 and 1 s, exited at 2 s,
    /// while a newer instance under the same PID is recorded from 2 s; a
    /// pause at 3.5 s and a sample at 5 s.
    fn reused() -> (History, ProcessKey, ProcessKey) {
        let mut history = history(900);
        let (old, new) = (key(300, 7), key(300, 99));
        history.record(at(0), SECOND, HOST, &[read(&old, 1.5, 4096.0)]);
        history.record(at(1), SECOND, HOST, &[read(&old, 2.5, 8192.0)]);
        history.record(at(2), SECOND, HOST, &[left(&old), read(&new, 50.0, 1024.0)]);
        history.record(at(3), SECOND, HOST, &[left(&old), read(&new, 0.0, 1024.0)]);
        history.pause(Duration::from_millis(103_500));
        history.record(at(5), SECOND, HOST, &[left(&old), read(&new, 51.0, 2048.0)]);
        (history, old, new)
    }

    #[test]
    fn the_time_steps_reach_every_recorded_instant_and_stop_at_the_ends() {
        let (history, _, _) = reused();
        assert_eq!(step_target(&history, None, Step::Oldest), Some(0));
        assert_eq!(step_target(&history, None, Step::Newest), Some(5000));
        assert_eq!(step_target(&history, None, Step::Earlier), None);
        assert_eq!(step_target(&history, None, Step::Later), None);
        let mut at = Some(5000);
        let mut visited = vec![5000];
        while let Some(earlier) = step_target(&history, at, Step::Earlier) {
            visited.push(earlier);
            at = Some(earlier);
        }
        assert_eq!(visited, vec![5000, 3500, 3000, 2000, 1000, 0]);
        assert_eq!(step_target(&history, Some(3000), Step::Later), Some(3500));
        assert_eq!(step_target(&history, Some(5000), Step::Later), None);
        // Between two instants, the neighbours are the instants around it.
        assert_eq!(step_target(&history, Some(2500), Step::Earlier), Some(2000));
        assert_eq!(step_target(&history, Some(2500), Step::Later), Some(3000));
    }

    #[test]
    fn live_shows_no_record_and_offers_only_history() {
        let (history, _, _) = reused();
        let live = shown(&history, Mode::Live, None, None, 5000);
        assert!(
            live.status.starts_with("Showing: Live · "),
            "{}",
            live.status
        );
        assert!(live.status.contains("recording 00c0ffee"));
        assert!(!live.live_enabled && live.history_enabled);
        assert_eq!(live.steps, [false; 4]);
        assert!(!live.expanded && live.rows.is_empty());
    }

    #[test]
    fn a_chosen_time_shows_values_times_sources_and_gaps_never_zero() {
        let (history, old, new) = reused();
        let at_1 = shown(&history, Mode::History, Some(1000), None, 5000);
        assert_eq!(
            at_1.status,
            format!(
                "Showing: History · recording 00c0ffee at 2027-01-15 08:00:01.000 UTC · {READ_ONLY_CLAUSE}"
            )
        );
        assert!(at_1.live_enabled && !at_1.history_enabled && at_1.expanded);
        assert_eq!(at_1.steps, [true, true, true, true]);
        assert_eq!(
            at_1.rows.len(),
            3,
            "two instances and the host: {:?}",
            at_1.rows
        );
        let [old_row, new_row, host] = [&at_1.rows[0], &at_1.rows[1], &at_1.rows[2]];
        assert_eq!(old_row[0], "PID 300 · worker");
        assert_eq!(old_row[2], "08:00:01.000 UTC");
        assert_eq!(old_row[3], "2.5% of one CPU");
        assert_eq!(old_row[4], "8.0 KiB resident");
        assert_eq!(old_row[5], "recording 00c0ffee · fixture");
        // The newer instance was not recorded yet at 1 s.
        assert_eq!(
            new_row[2],
            "not recorded yet: its recording began 08:00:02.000 UTC"
        );
        assert_eq!(new_row[3], "not recorded yet");
        assert_eq!(host[0], "Host summary");
        assert_eq!(host[3], "30.0% busy, all CPUs");
        assert_eq!(host[4], "3.0 MiB used");
        // PID reuse is told apart: distinct instance labels, the old one
        // ended read-only, both marked as instances under one PID.
        let (old_tag, new_tag) = (instance_tag(&old), instance_tag(&new));
        assert_ne!(old_tag, new_tag);
        assert!(old_row[1].starts_with(&format!("instance {old_tag} · recorded from 08:00:00.000 UTC until a scan at 08:00:02.000 UTC found it exited; read-only")), "{}", old_row[1]);
        assert!(
            old_row[1].ends_with("PID reused: instance 1 of 2 recorded under it"),
            "{}",
            old_row[1]
        );
        assert!(
            new_row[1].starts_with(&format!(
                "instance {new_tag} · recorded from 08:00:02.000 UTC · still recorded"
            )),
            "{}",
            new_row[1]
        );
        assert!(
            new_row[1].ends_with("PID reused: instance 2 of 2 recorded under it"),
            "{}",
            new_row[1]
        );

        // At exactly 2 s the scan that found the old instance exited is the
        // time shown: it is no longer described by its last sample.
        let at_2 = shown(&history, Mode::History, Some(2000), None, 5000);
        assert_eq!(at_2.rows[0][3], "exited");
        assert_eq!(at_2.rows[1][3], "50.0% of one CPU");
        // At 3 s: a known zero stays a zero; the old instance has exited.
        let at_3 = shown(&history, Mode::History, Some(3000), None, 5000);
        assert_eq!(
            at_3.rows[0][2],
            "after a scan at 08:00:02.000 UTC found it exited"
        );
        assert_eq!(at_3.rows[0][3], "exited");
        assert_eq!(at_3.rows[1][3], "0.0% of one CPU");
        // At 4 s the view was paused: a gap with its reason and start.
        let at_4 = shown(&history, Mode::History, Some(4000), None, 5000);
        assert_eq!(at_4.rows[1][2], "08:00:03.500 UTC");
        assert_eq!(at_4.rows[1][3], "gap: paused, since 08:00:03.500 UTC");
        assert_eq!(at_4.rows[2][4], "gap: paused, since 08:00:03.500 UTC");
        // The newest: no later step.
        let newest = shown(&history, Mode::History, Some(5000), None, 5000);
        assert_eq!(newest.steps, [true, true, false, false]);
        assert_eq!(newest.rows[1][3], "51.0% of one CPU");
        for row in [at_1.rows, at_3.rows, at_4.rows, newest.rows].concat() {
            for cell in &row[2..5] {
                assert!(
                    !cell.starts_with("0 ") && cell != "0",
                    "never a bare zero: {row:?}"
                );
            }
        }
    }

    #[test]
    fn every_unread_figure_is_named_and_never_a_number() {
        let mut history = history(900);
        let pid = key(400, 1);
        for (second, reason) in [
            (0, GapReason::WarmingUp),
            (1, GapReason::Denied),
            (2, GapReason::CollectorError),
            (3, GapReason::Unavailable),
        ] {
            history.record(
                at(second),
                SECOND,
                [Reading::Gap(reason), Reading::Gap(reason)],
                &[Watched {
                    key: pid.clone(),
                    subject: "PID 400 · w".into(),
                    observation: Observation::Read {
                        cpu: Reading::Gap(reason),
                        resident: Reading::Gap(reason),
                        state: crate::history::RunState::Gap(reason),
                    },
                }],
            );
            let row = &shown(
                &history,
                Mode::History,
                Some(second * 1000),
                None,
                second * 1000,
            )
            .rows[0];
            let phrase = gap_phrase(reason);
            assert_eq!(
                row[3],
                format!("gap: {phrase}, since 08:00:0{second}.000 UTC")
            );
            assert_eq!(row[4], row[3]);
        }
    }

    #[test]
    fn a_time_older_than_the_window_shows_no_record_and_says_why() {
        let mut history = history(60);
        let pid = key(500, 1);
        for second in 0..=70 {
            history.record(at(second), SECOND, HOST, &[read(&pid, 1.0, 1.0)]);
        }
        let aged = shown(&history, Mode::History, Some(5000), None, 70_000);
        assert!(aged.rows.is_empty());
        assert!(
            aged.status.contains("the chosen time 2027-01-15 08:00:05.000 UTC is older than the 1 min window, so its samples were evicted"),
            "{}",
            aged.status
        );
        assert_eq!(aged.steps, [true, false, true, true]);
        // Exactly at the window's edge it is still shown.
        let edge = shown(&history, Mode::History, Some(10_000), None, 70_000);
        assert_eq!(edge.rows.len(), 2);
        assert_eq!(edge.rows[0][3], "1.0% of one CPU");
    }

    #[test]
    fn cells_and_status_stay_within_their_bounds() {
        let mut history = history(900);
        let pid = key(600, 1);
        let mut wide = read(&pid, 1.0, 1.0);
        wide.subject = "\u{20000}".repeat(100);
        history.record(at(0), SECOND, HOST, &[wide]);
        let shown = shown(&history, Mode::History, Some(0), None, 0);
        assert!(shown.status.len() <= MAX_STATUS_BYTES);
        assert!(shown.rows.len() <= MAX_ROWS);
        for row in &shown.rows {
            assert_eq!(row.len(), COLUMNS.len());
            assert!(
                row.iter().all(|cell| cell.len() <= MAX_CELL_BYTES),
                "{row:?}"
            );
        }
        assert!(shown.rows[0][0].ends_with('…'));
        assert_eq!(
            cut(&"a".repeat(MAX_CELL_BYTES), MAX_CELL_BYTES).len(),
            MAX_CELL_BYTES
        );
        assert_eq!(
            cut(&"a".repeat(MAX_CELL_BYTES + 1), MAX_CELL_BYTES).len(),
            MAX_CELL_BYTES
        );
    }

    /// The widest view a client can hold fits the reserve the row ceiling
    /// charges for it, measured on the protocol's encoder: every node as a
    /// snapshot `CREATE_NODE`, both models, and every row of both tables and
    /// both statuses at their widest (PX-091, PX-092).
    #[test]
    fn the_widest_history_view_fits_its_reserve() {
        let session = Session::mint();
        let (history, _, _) = reused();
        session
            .transaction(|ui| {
                Column::builder(crate::COLUMN).create(ui)?;
                Ok(())
            })
            .unwrap();
        let mut view = HistoryView::create(&session, crate::COLUMN, &history, 0).unwrap();
        let wide = |limit: usize| cut(&"\u{20000}".repeat(limit / 4 + 1), limit);
        let mut target = shown(&history, Mode::History, Some(0), Some(5000), 5000);
        target.status = wide(MAX_STATUS_BYTES);
        target.rows = vec![vec![wide(MAX_CELL_BYTES); COLUMNS.len()]; MAX_ROWS];
        target.compare_status = wide(MAX_STATUS_BYTES);
        target.compare_rows =
            vec![vec![wide(MAX_CELL_BYTES); crate::history_compare::COLUMNS.len()]; MAX_ROWS];
        let planned = view.plan(&target);
        session
            .transaction(|ui| {
                for operation in &planned.operations {
                    ui.apply_op(operation)?;
                }
                Ok(())
            })
            .unwrap();
        view.published = target;
        view.items = planned.items;
        view.compare_items = planned.compare_items;
        view.next_item = planned.next_item;
        let framed = |operations: Vec<Operation>| {
            srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                msg: Some(srui_protocol::srui_message::Msg::Transaction(
                    srui_protocol::Transaction {
                        base_revision: 0,
                        new_revision: 0,
                        priority: 0,
                        operations: operations.iter().map(Operation::to_wire).collect(),
                    },
                )),
            })
        };
        let encoded: usize = session.with_store(|store| {
            let nodes: usize = (HISTORY_VIEW.get()..=COMPARE_TABLE.get())
                .map(|id| {
                    let id = NodeId::new(id);
                    let node = store.get_node(id).unwrap();
                    framed(vec![Operation::create_node(
                        id,
                        node.node_type,
                        node.parent_id,
                        None,
                        node.properties
                            .iter()
                            .map(|(property, value)| (*property, value.clone())),
                    )])
                })
                .sum();
            let rows: usize = [HISTORY_MODEL, COMPARE_MODEL]
                .into_iter()
                .map(|id| {
                    let model = store.get_model(id).unwrap();
                    assert_eq!(model.item_count, MAX_ROWS as u64, "{id:?} at its widest");
                    framed(vec![
                        Operation::create_model(id, TypeRef::TABLE, 0),
                        Operation::model_insert(
                            id,
                            0,
                            (0..model.item_count)
                                .filter_map(|index| model.get_item_by_index(index).cloned()),
                        ),
                    ])
                })
                .sum();
            nodes + rows
        });
        let reserve = crate::refresh::HISTORY_VIEW_RESERVE_BYTES;
        assert!(
            encoded <= reserve,
            "the widest view encodes to {encoded} bytes"
        );
        assert!(
            encoded > reserve / 2,
            "measured on a really wide view: {encoded}"
        );
        println!("PX-092 history view and comparison at their widest: encoded={encoded} reserve={reserve}");
    }

    #[test]
    fn choosing_and_stepping_changes_state_only_when_something_changes() {
        let (history, _, _) = reused();
        let mut view = HistoryView {
            mode: Mode::Live,
            at: None,
            baseline: None,
            published: shown(&history, Mode::Live, None, None, 5000),
            items: Vec::new(),
            compare_items: Vec::new(),
            next_item: 1,
            window: false,
        };
        assert!(!view.choose(&history, Mode::Live), "already Live");
        for step in Step::ALL {
            assert!(!view.step(&history, step), "no {step:?} in Live");
        }
        assert_eq!(view.at(), None);
        assert!(view.choose(&history, Mode::History));
        assert_eq!(view.at(), Some(5000), "History starts at the newest time");
        assert!(!view.choose(&history, Mode::History), "already History");
        assert!(!view.step(&history, Step::Newest), "already the newest");
        assert!(!view.step(&history, Step::Later));
        assert!(view.step(&history, Step::Earlier));
        assert_eq!(view.at(), Some(3500));
        assert!(view.step(&history, Step::Oldest));
        assert_eq!(view.at(), Some(0));
        assert!(!view.step(&history, Step::Earlier));
        // PX-092: a time is kept once, a kept time is cleared once, and a
        // time older than the window is never kept.
        assert!(!view.clear(), "nothing kept yet");
        assert!(!view.mark(&history, 900_001), "0 is older than the window");
        assert_eq!(view.baseline(), None);
        assert!(view.mark(&history, 5000));
        assert_eq!(view.baseline(), Some(0));
        assert!(!view.mark(&history, 5000), "already kept");
        assert!(view.step(&history, Step::Later));
        assert!(view.mark(&history, 5000), "another time replaces it");
        assert_eq!(view.baseline(), Some(1000));
        assert!(view.clear());
        assert!(!view.clear());
        assert!(view.mark(&history, 5000));
        assert!(view.choose(&history, Mode::Live));
        assert_eq!(view.at(), None, "Live forgets the chosen time");
        assert_eq!(view.baseline(), None, "and the kept one");
        assert!(!view.mark(&history, 5000), "nothing is kept in Live");
        assert!(!view.clear());
        assert_eq!(view.baseline(), None);
        // History again starts with nothing kept.
        assert!(view.choose(&history, Mode::History));
        assert_eq!(view.baseline(), None);
    }

    /// The comparison's rules do not lean on Live having forgotten its
    /// times (Mutation testing, M13/M14): in Live nothing is kept or
    /// cleared, whatever the view holds.
    #[test]
    fn nothing_is_kept_or_cleared_in_live_whatever_the_view_holds() {
        let (history, _, _) = reused();
        assert!(!can_mark(&history, Mode::Live, Some(1000), None, 5000));
        assert!(can_mark(&history, Mode::History, Some(1000), None, 5000));
        let mut view = HistoryView {
            mode: Mode::Live,
            at: Some(1000),
            baseline: Some(0),
            published: shown(&history, Mode::Live, None, None, 5000),
            items: Vec::new(),
            compare_items: Vec::new(),
            next_item: 1,
            window: false,
        };
        assert!(!view.mark(&history, 5000));
        assert!(!view.clear());
        assert_eq!(view.baseline(), Some(0));
    }

    /// PX-092-G01: the run state column states what the latest scan up to
    /// the chosen time read, with when; a pause is a gap; after an
    /// established exit it is the exit, never the last state.
    #[test]
    fn the_run_state_column_shows_the_state_at_the_chosen_time_and_never_after_an_exit() {
        let (history, _, _) = reused();
        let rows_at = |at| shown(&history, Mode::History, Some(at), None, 5000).rows;
        let at_1 = rows_at(1000);
        assert_eq!(
            at_1[0][6],
            "sleeping (S): read at 08:00:00.000 UTC; every later scan up to this time read the same"
        );
        assert_eq!(at_1[1][6], "not recorded yet");
        assert_eq!(at_1[2][6], HOST_STATE);
        let at_3 = rows_at(3000);
        assert_eq!(at_3[0][6], "exited", "never its last state");
        assert!(at_3[1][6].starts_with("sleeping (S): read at 08:00:02.000 UTC"));
        assert_eq!(rows_at(4000)[1][6], "gap: paused, since 08:00:03.500 UTC");
        assert!(rows_at(5000)[1][6].starts_with("sleeping (S): read at 08:00:05.000 UTC"));
    }

    /// PX-092-G01: the time steps reach a run-state item even where no
    /// series holds one (both figures a repeated gap, which a series does
    /// not repeat), so every recorded state can be chosen.
    #[test]
    fn the_time_steps_reach_a_run_state_change_no_figure_records() {
        let mut history = history(900).without_host_summary();
        let pid = key(300, 7);
        for (second, code) in [(0, b'S'), (1, b'S'), (2, b'T')] {
            history.record(
                at(second),
                SECOND,
                HOST,
                &[Watched {
                    key: pid.clone(),
                    subject: "PID 300 · worker".into(),
                    observation: Observation::Read {
                        cpu: Reading::Gap(GapReason::Denied),
                        resident: Reading::Gap(GapReason::Denied),
                        state: RunState::Read(ProcessState::from_code(code).unwrap()),
                    },
                }],
            );
        }
        assert_eq!(step_target(&history, Some(0), Step::Later), Some(2000));
        assert_eq!(step_target(&history, None, Step::Newest), Some(2000));
        assert_eq!(step_target(&history, Some(2000), Step::Earlier), Some(0));
        let rows = shown(&history, Mode::History, Some(2000), None, 2000).rows;
        assert!(
            rows[0][6].starts_with("stopped (T): read at 08:00:02.000 UTC"),
            "{rows:?}"
        );
    }
    /// PX-073-G15, second round: the dashboard window's rows state each
    /// fact alone, the same rows in the same order as the shell's, and
    /// whatever is not a figure, a state or a time is a dash with its
    /// reason in Note.
    #[test]
    fn the_windows_rows_are_the_fact_alone_and_note_what_is_missing() {
        let (history, old, new) = reused();
        let rows_at = |at| shown_in_window(&history, Mode::History, Some(at), None, 5000).rows;
        for at in [0, 1000, 2000, 3000, 3500, 5000] {
            let rows = rows_at(at);
            let shell = shown(&history, Mode::History, Some(at), None, 5000).rows;
            assert_eq!(rows.len(), shell.len(), "the same rows at {at}");
            for row in &rows {
                assert_eq!(row.len(), WINDOW_COLUMNS.len());
                // No cell but Note is a sentence.
                for cell in &row[..WINDOW_COLUMNS.len() - 1] {
                    assert!(cell.len() <= MAX_WINDOW_CELL_BYTES, "{cell}");
                    for words in ["of one CPU", "recording ", "resident", "read at", "gap:"] {
                        assert!(!cell.contains(words), "{cell}");
                    }
                }
            }
        }
        // The old instance at 1 s: every fact in its own cell, and the
        // reused PID in Note.
        let at_1 = rows_at(1000);
        assert_eq!(
            at_1[0],
            [
                "300",
                "worker",
                "2.5%",
                "8.0 KiB",
                "sleeping",
                "08:00:01.000 UTC",
                "08:00:00.000 UTC",
                instance_tag(&old).as_str(),
                "08:00:00.000 UTC",
                "recorded until a scan at 08:00:02.000 UTC found it exited; read-only \u{b7} PID \
                 reused: instance 1 of 2 recorded under it",
            ]
        );
        // The new one is not recorded yet: dashes, and Note says why.
        assert_eq!(at_1[1][..2], ["300", "worker"]);
        assert_eq!(at_1[1][2..7], ["\u{2014}"; 5]);
        assert_eq!(at_1[1][7], instance_tag(&new));
        assert!(
            at_1[1][9].starts_with("not recorded yet at this time"),
            "{}",
            at_1[1][9]
        );
        // The host summary: no PID and no run state.
        assert_eq!(at_1[2][..2], ["\u{2014}", "Host"]);
        assert_eq!(at_1[2][2], "30.0%");
        assert_eq!(at_1[2][4], "\u{2014}");
        assert_eq!(at_1[2][9], "");
        // After its exit the old instance reads as that exit, never as
        // its last state or figures.
        let at_3 = rows_at(3000);
        assert_eq!(
            at_3[0][2..7],
            ["\u{2014}", "\u{2014}", "exited", "\u{2014}", "\u{2014}"]
        );
        assert!(
            at_3[0][9].starts_with("a scan at 08:00:02.000 UTC found it exited"),
            "{}",
            at_3[0][9]
        );
        // A pause: no figure and no state, and each gap is named in Note.
        let paused = &rows_at(4000)[1];
        assert_eq!(paused[2..5], ["\u{2014}"; 3]);
        for gap in [
            "CPU gap: paused, since 08:00:03.500 UTC",
            "memory gap: paused, since 08:00:03.500 UTC",
            "run state gap: paused, since 08:00:03.500 UTC",
        ] {
            assert!(paused[9].contains(gap), "{gap}: {}", paused[9]);
        }
        // The help says what the cells no longer say.
        let help = window_table_description(&history);
        assert!(help.starts_with(TABLE_DESCRIPTION));
        assert!(
            help.contains("share of one CPU") && help.contains("recording 00c0ffee"),
            "{help}"
        );
        // Live shows no row either way.
        assert!(shown_in_window(&history, Mode::Live, None, None, 5000)
            .rows
            .is_empty());
    }
}
