//! The explanations view and the opt-in guided demo (PX-096; design §§4
//! inv. 10 and 18, 7, 8, 12, 22.8, 22.9, 29).
//!
//! * **Standard controls only, none of them input.** A labelled `Column`
//!   under the process region holds a status `Text` and read-only standard
//!   `Table`s over their own models: **Metric definitions** (fixed),
//!   **Observation summaries** ([`crate::explain::summaries`] in words) and
//!   **Recorded observations** (every item each summary was computed from),
//!   and, with `--guided-demo`, **Guided demo steps** (fixed). There is no
//!   button, field or handler: nothing a client sends reaches this view, and
//!   none of it is the target of a process action. A step that suggests an
//!   action names the ordinary controls, which keep their own server-side
//!   checks and confirmation; the guide acts on nothing itself.
//! * **Linked evidence.** Each summary row is numbered (`S1`, …) and its
//!   observations are the rows of Recorded observations carrying the same
//!   number, each with the time it was taken and its reading (a gap with its
//!   reason). The numbers and the rows change in the same commit, so a
//!   client never holds a summary without its observations.
//! * **Local semantic inspection.** Every table is located by its label and
//!   role through the client's in-process semantic inspection (§22.9, T35),
//!   which is how the guide's steps name what to look at; the server ships
//!   text, never code (inv. 10, 18).
//! * **Idle wire.** No cell names the current time: a commit happens only
//!   when a summary, its window or the status changes, so a history whose
//!   series hold no summary publishes nothing per sample (§12.2). While a
//!   summary is listed its window moves with each recorded sample, and that
//!   is published.
//! * **Bounded.** [`crate::explain::MAX_SUMMARIES`] summary rows and
//!   [`crate::explain::MAX_OBSERVATIONS`] observation rows, cells at
//!   [`MAX_CELL_BYTES`] and [`MAX_OBSERVATION_CELL_BYTES`], the status at
//!   [`MAX_STATUS_BYTES`]; [`crate::refresh::EXPLAIN_VIEW_RESERVE_BYTES`] is
//!   charged in the row ceiling once the view exists.

use srui_sdk::metrics::Reading;
use srui_sdk::{
    Column, ItemId, ModelId, NodeId, Operation, PropertyRef, SpacingRole, Table, Text, TextRole,
    TypeRef, Value, LABEL,
};
use srui_sessiond::{Session, SessionError};

use crate::explain::{
    summaries, Finding, Subject, Summary, DEFINITIONS, MAX_OBSERVATIONS, MAX_SUMMARIES,
    WINDOW_ITEMS,
};
use crate::history::{gap_phrase, History};
use crate::history_view::{clock, instance_tag, plan_rows};

pub const EXPLAIN_VIEW: NodeId = NodeId::new(224);
pub const EXPLAIN_STATUS: NodeId = NodeId::new(225);
pub const DEFINITIONS_TABLE: NodeId = NodeId::new(226);
pub const SUMMARIES_TABLE: NodeId = NodeId::new(227);
pub const OBSERVATIONS_TABLE: NodeId = NodeId::new(228);
/// Created only with `--guided-demo`.
pub const GUIDE_TABLE: NodeId = NodeId::new(229);
pub const NODE_COUNT: usize = 6;
pub const DEFINITIONS_MODEL: ModelId = ModelId::new(9);
pub const SUMMARIES_MODEL: ModelId = ModelId::new(10);
pub const OBSERVATIONS_MODEL: ModelId = ModelId::new(11);
pub const GUIDE_MODEL: ModelId = ModelId::new(12);
const _: () = assert!(
    EXPLAIN_VIEW.get() == crate::alerts_view::ALERTS_TABLE.get() + 1
        && GUIDE_TABLE.get() - EXPLAIN_VIEW.get() + 1 == NODE_COUNT as u64
        && DEFINITIONS_MODEL.get() == crate::alerts_view::ALERTS_MODEL.get() + 1
        && SUMMARIES_MODEL.get() == DEFINITIONS_MODEL.get() + 1
        && OBSERVATIONS_MODEL.get() == SUMMARIES_MODEL.get() + 1
        && GUIDE_MODEL.get() == OBSERVATIONS_MODEL.get() + 1
        && GUIDE_MODEL.get() < crate::dashboard::FIRST_MODEL
);

pub const VIEW_LABEL: &str = "Explanations";
pub const DEFINITIONS_LABEL: &str = "Metric definitions";
pub const DEFINITIONS_DESCRIPTION: &str = "Read-only: what each recorded series measures, in fixed words, with the catalogue entry that holds its exact source and caveats.";
pub const SUMMARIES_LABEL: &str = "Observation summaries";
pub const SUMMARIES_DESCRIPTION: &str = "Read-only: fixed rules applied to the newest recorded items of each series the process history keeps. Each names its window, its formula and what is unknown, and its observations carry the same number in Recorded observations. Uncertain when items are missing or are gaps; gone when the rule does not hold. Never a cause or a diagnosis. Nothing here can be acted on.";
pub const OBSERVATIONS_LABEL: &str = "Recorded observations";
pub const OBSERVATIONS_DESCRIPTION: &str = "Read-only: every recorded item a summary was computed from, under the summary's number, with when it was taken and its reading; a gap is named with its reason, never shown as a zero.";
pub const GUIDE_LABEL: &str = "Guided demo steps";
pub const GUIDE_DESCRIPTION: &str = "Read-only: the opt-in guided demo, step by step. The steps name controls and tables by their labels; the guide itself prepares, confirms and sends nothing.";
pub const DEFINITION_COLUMNS: [&str; 4] = ["Metric", "Definition", "Unit", "Catalogue"];
pub const SUMMARY_COLUMNS: [&str; 8] = [
    "Summary",
    "Subject",
    "Instance",
    "Finding",
    "Window",
    "Formula",
    "Unknown conditions",
    "Observations",
];
pub const OBSERVATION_COLUMNS: [&str; 5] = ["Summary", "Item", "Taken at", "Series", "Reading"];
pub const GUIDE_COLUMNS: [&str; 3] = ["Step", "Do", "Look for"];
pub const MAX_CELL_BYTES: usize = 320;
pub const MAX_OBSERVATION_CELL_BYTES: usize = 64;
pub const MAX_STATUS_BYTES: usize = 512;

/// The most bytes of a task's name Linux keeps (`TASK_COMM_LEN` 16, less
/// its terminating NUL): what `/proc/<pid>/stat`'s `comm`, and so srtop's
/// procfs name column, shows of a longer executable name.
pub const LINUX_COMM_BYTES: usize = 15;

/// What the guide has the user type in 'Filter processes' to find the demo's
/// workers (PX-096, Codex review of PR #150): the worker binary
/// `srtop-demo-worker` as Linux shows it, cut to [`LINUX_COMM_BYTES`]. The
/// procfs source attaches no command text, so the full binary name matches
/// nothing there; the filter is a substring match, so this also matches a
/// source that shows the full name. The demo's tests check that it is the
/// worker binary's name cut by that rule.
pub const GUIDE_WORKER_FILTER: &str = "srtop-demo-work";
const _: () = assert!(GUIDE_WORKER_FILTER.len() <= LINUX_COMM_BYTES);

/// Where [`guide_rows`] puts [`GUIDE_WORKER_FILTER`] in a step.
const FILTER_PLACEHOLDER: &str = "{filter}";

/// The guided demo (`--guided-demo`): fixed steps over the disposable
/// workers of `srtop-demo guided` (apps/srtop/demo) and this view, on a
/// Linux host, where srtop reads live processes. Every name in quotes is a
/// semantic label a local inspection client can find. Both workers show
/// the same name, so a row is told apart by the PID the demo printed.
pub const GUIDE_STEPS: [[&str; 3]; 7] = [
    [
        "1",
        "On the srtop host (Linux) run srtop-demo guided. It starts two disposable workers it owns: one spins one CPU thread, one grows to 64 MiB resident. Each ends by itself within 60 s.",
        "Its output names the owner token and each worker's PID.",
    ],
    [
        "2",
        "Type {filter} in 'Filter processes' (Linux shows a name cut to 15 bytes), then select in 'Processes' the row with the cpu worker's PID.",
        "The inspector names that PID, and its process history line says it is being recorded.",
    ],
    [
        "3",
        "Wait for five scans.",
        "'Observation summaries' lists sustained high sampled CPU for that PID with its window, formula and unknown conditions; its items are the rows with the same S number in 'Recorded observations'.",
    ],
    [
        "4",
        "Select the row with the memory-ramp worker's PID and wait for five scans.",
        "Increasing sampled resident memory, while the worker grows; once it holds 64 MiB the rise stops and the summary disappears.",
    ],
    [
        "5",
        "Choose 'Pause view', then 'Resume view'.",
        "While paused the newest item is a paused gap: each summary becomes uncertain, never normal or zero.",
    ],
    [
        "6",
        "Optional, only where srtop runs with --actions: select a worker and use the action controls as for any process.",
        "The ordinary request and its confirmation, checked on the server; this guide prepares, confirms and sends nothing itself.",
    ],
    [
        "7",
        "Let srtop-demo guided finish, or interrupt it.",
        "It stops and reaps its workers and reports how many are left (none); the history ends each worker's record at its exit.",
    ],
];

fn cut(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        text.to_string()
    } else {
        crate::bounded(text, limit - '…'.len_utf8())
    }
}

/// What the view shows besides its fixed tables.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shown {
    pub status: String,
    pub summaries: Vec<Vec<String>>,
    pub observations: Vec<Vec<String>>,
}

/// The span between two offsets: `4.000 s`.
fn span(ms: u64) -> String {
    format!("{}.{:03} s", ms / 1000, ms % 1000)
}

fn reasons(summary: &Summary) -> String {
    summary
        .gaps()
        .into_iter()
        .map(gap_phrase)
        .collect::<Vec<_>>()
        .join(", ")
}

fn finding_text(summary: &Summary) -> String {
    let samples: Vec<(u64, f64)> = summary.samples().collect();
    let kind = summary.kind;
    let (Some(first), Some(last)) = (samples.first(), samples.last()) else {
        unreachable!("a summary holds a sample")
    };
    let evidence = if kind == crate::explain::Kind::IncreasingResident
        || kind == crate::explain::Kind::IncreasingHostMemory
    {
        format!(
            "{} to {}, a rise of {:.0} B over {}, in {} samples",
            kind.amount(first.1),
            kind.amount(last.1),
            last.1 - first.1,
            span(last.0 - first.0),
            samples.len()
        )
    } else {
        let low = samples.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
        let high = samples
            .iter()
            .map(|s| s.1)
            .fold(f64::NEG_INFINITY, f64::max);
        format!(
            "{} to {} in {} samples",
            kind.amount(low),
            kind.amount(high),
            samples.len()
        )
    };
    match summary.finding {
        Finding::Observed => format!("observed: {}; {evidence}", kind.title()),
        Finding::Uncertain => format!(
            "uncertain: {} holds for the samples recorded ({evidence}), but the window is incomplete",
            kind.title()
        ),
    }
}

fn window_text(history: &History, summary: &Summary) -> String {
    let (Some((from, _)), Some((to, _))) =
        (summary.observations.first(), summary.observations.last())
    else {
        unreachable!("a summary holds an item")
    };
    let mut text = format!(
        "{} to {} ({}), the newest {} of the {} items needed, recording {}",
        clock(history, *from, false),
        clock(history, *to, false),
        span(to - from),
        summary.observations.len(),
        WINDOW_ITEMS,
        history.recording().id()
    );
    if summary.began_before_window {
        text.push_str("; the oldest gap began before the history window");
    }
    if let Some((at, _)) = summary.ended {
        text.push_str(&format!(
            "; recorded until a scan at {} established the instance's exit",
            clock(history, at, false)
        ));
    }
    text
}

fn unknown_text(summary: &Summary) -> String {
    let mut parts = Vec::new();
    if summary.observations.len() < WINDOW_ITEMS {
        parts.push(format!(
            "only {} of the {WINDOW_ITEMS} items needed are recorded",
            summary.observations.len()
        ));
    }
    let gaps = summary.gap_items();
    if gaps > 0 {
        parts.push(format!(
            "{gaps} of the {} items {} ({}): a gap is neither high nor low, rising nor zero",
            summary.observations.len(),
            if gaps == 1 { "is a gap" } else { "are gaps" },
            reasons(summary)
        ));
    }
    let mut text = parts.join("; ");
    if !text.is_empty() {
        text.push_str(". ");
    }
    text.push_str(summary.kind.limits());
    text
}

fn reading_text(summary: &Summary, index: usize, reading: Reading) -> String {
    match reading {
        Reading::Sample(value) => summary.kind.amount(value),
        Reading::Gap(reason) if index == 0 && summary.began_before_window => {
            format!("gap: {}, began before the window", gap_phrase(reason))
        }
        Reading::Gap(reason) => format!("gap: {} until the next item", gap_phrase(reason)),
    }
}

/// What the view should show for `history` now.
pub fn shown(history: &History) -> Shown {
    let found = summaries(history);
    let observed = found
        .iter()
        .filter(|s| s.finding == Finding::Observed)
        .count();
    let uncertain = found.len() - observed;
    let status = format!(
        "Explanations: {observed} observed, {uncertain} uncertain, by fixed rules over the newest {WINDOW_ITEMS} recorded items of each series in recording {}. A summary states what the samples show and its formula, never a cause; a window with missing items or gaps is uncertain. Nothing here acts on a process.",
        history.recording().id()
    );
    let mut summary_rows = Vec::with_capacity(found.len());
    let mut observation_rows = Vec::new();
    for (index, summary) in found.iter().enumerate() {
        let number = format!("S{}", index + 1);
        summary_rows.push(vec![
            number.clone(),
            summary.name.clone(),
            match &summary.subject {
                Subject::Host => "host".to_string(),
                Subject::Process(key) => format!("instance {}", instance_tag(key)),
            },
            finding_text(summary),
            window_text(history, summary),
            summary.kind.formula().to_string(),
            unknown_text(summary),
            format!(
                "{} items in {OBSERVATIONS_LABEL} as {number}",
                summary.observations.len()
            ),
        ]);
        let count = summary.observations.len();
        for (item, (at, reading)) in summary.observations.iter().enumerate() {
            observation_rows.push(vec![
                number.clone(),
                format!("{} of {count}", item + 1),
                clock(history, *at, false),
                summary.kind.series().to_string(),
                reading_text(summary, item, *reading),
            ]);
        }
    }
    debug_assert!(
        summary_rows.len() <= MAX_SUMMARIES && observation_rows.len() <= MAX_OBSERVATIONS
    );
    let cells = |rows: Vec<Vec<String>>, limit: usize| {
        rows.into_iter()
            .map(|row| row.iter().map(|cell| cut(cell, limit)).collect())
            .collect()
    };
    Shown {
        status: cut(&status, MAX_STATUS_BYTES),
        summaries: cells(summary_rows, MAX_CELL_BYTES),
        observations: cells(observation_rows, MAX_OBSERVATION_CELL_BYTES),
    }
}

/// The fixed rows of Metric definitions.
pub fn definition_rows() -> Vec<Vec<String>> {
    DEFINITIONS
        .iter()
        .map(|d| {
            [d.metric, d.definition, d.unit, d.reference]
                .iter()
                .map(|cell| cut(cell, MAX_CELL_BYTES))
                .collect()
        })
        .collect()
}

/// The fixed rows of Guided demo steps, with [`GUIDE_WORKER_FILTER`] in
/// place of its placeholder.
pub fn guide_rows() -> Vec<Vec<String>> {
    GUIDE_STEPS
        .iter()
        .map(|row| {
            row.iter()
                .map(|cell| {
                    cut(
                        &cell.replace(FILTER_PLACEHOLDER, GUIDE_WORKER_FILTER),
                        MAX_CELL_BYTES,
                    )
                })
                .collect()
        })
        .collect()
}

fn row_value(cells: &[String]) -> Value {
    Value::List(
        cells
            .iter()
            .map(|cell| Value::from(cell.as_str()))
            .collect(),
    )
}

/// The view as the client holds it.
#[derive(Debug, Clone)]
pub struct ExplainView {
    published: Shown,
    guide: bool,
    summary_items: Vec<ItemId>,
    observation_items: Vec<ItemId>,
    next_item: u64,
}

/// The operations of one publication and the item IDs after it.
struct Planned {
    operations: Vec<Operation>,
    summary_items: Vec<ItemId>,
    observation_items: Vec<ItemId>,
    next_item: u64,
}

impl ExplainView {
    /// Creates the view's nodes and models under `parent` with what
    /// `history` supports now, and the guide's table when `guide`, in one
    /// transaction.
    pub fn create(
        session: &Session,
        parent: NodeId,
        history: &History,
        guide: bool,
    ) -> Result<Self, SessionError> {
        let mut view = Self {
            published: Shown::default(),
            guide,
            summary_items: Vec::new(),
            observation_items: Vec::new(),
            next_item: 1,
        };
        let target = shown(history);
        let planned = view.plan(&target);
        let mut tables = vec![
            (
                DEFINITIONS_TABLE,
                DEFINITIONS_MODEL,
                &DEFINITION_COLUMNS[..],
                DEFINITIONS_LABEL,
                DEFINITIONS_DESCRIPTION,
            ),
            (
                SUMMARIES_TABLE,
                SUMMARIES_MODEL,
                &SUMMARY_COLUMNS[..],
                SUMMARIES_LABEL,
                SUMMARIES_DESCRIPTION,
            ),
            (
                OBSERVATIONS_TABLE,
                OBSERVATIONS_MODEL,
                &OBSERVATION_COLUMNS[..],
                OBSERVATIONS_LABEL,
                OBSERVATIONS_DESCRIPTION,
            ),
        ];
        if guide {
            tables.push((
                GUIDE_TABLE,
                GUIDE_MODEL,
                &GUIDE_COLUMNS[..],
                GUIDE_LABEL,
                GUIDE_DESCRIPTION,
            ));
        }
        // The fixed tables' rows, in their own models, published once.
        let fixed = |model: ModelId, rows: Vec<Vec<String>>| {
            Operation::model_insert(
                model,
                0,
                rows.iter().enumerate().map(|(index, row)| {
                    srui_semantic_tree::ModelItem::with_value(
                        ItemId::new(index as u64 + 1),
                        row_value(row),
                    )
                }),
            )
        };
        session.transaction(|ui| {
            for (_, model, ..) in &tables {
                ui.apply_op(&Operation::create_model(*model, TypeRef::TABLE, 0))?;
            }
            Column::builder(EXPLAIN_VIEW)
                .parent(parent)
                .spacing_role(SpacingRole::Tight)
                .create(ui)?;
            ui.set(EXPLAIN_VIEW, LABEL, VIEW_LABEL)?;
            Text::builder(EXPLAIN_STATUS)
                .parent(EXPLAIN_VIEW)
                .text("")
                .role(TextRole::Status)
                .create(ui)?;
            for (table, model, columns, label, description) in &tables {
                ui.apply_op(
                    &Table::builder(*table)
                        .parent(EXPLAIN_VIEW)
                        .model_ref(*model)
                        .columns(columns.iter().map(|c| Value::from(*c)).collect::<Vec<_>>())
                        .label(*label)
                        .accessible_description(*description)
                        .property(PropertyRef::READ_ONLY, true)
                        .into_operation(),
                )?;
            }
            ui.apply_op(&fixed(DEFINITIONS_MODEL, definition_rows()))?;
            if guide {
                ui.apply_op(&fixed(GUIDE_MODEL, guide_rows()))?;
            }
            for operation in &planned.operations {
                ui.apply_op(operation)?;
            }
            Ok(())
        })?;
        view.commit(target, planned);
        Ok(view)
    }

    /// What the client holds.
    pub fn published(&self) -> &Shown {
        &self.published
    }

    /// Whether the guide's table exists.
    pub fn guide(&self) -> bool {
        self.guide
    }

    /// Publishes what the view should show now, in one transaction, or
    /// nothing when the client already holds it. Returns whether it
    /// committed. On failure the view still records what the client holds.
    pub fn publish(&mut self, session: &Session, history: &History) -> Result<bool, SessionError> {
        let target = shown(history);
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
        self.commit(target, planned);
        Ok(true)
    }

    fn commit(&mut self, target: Shown, planned: Planned) {
        self.published = target;
        self.summary_items = planned.summary_items;
        self.observation_items = planned.observation_items;
        self.next_item = planned.next_item;
    }

    fn plan(&self, target: &Shown) -> Planned {
        let held = &self.published;
        let mut operations = Vec::new();
        if held.status != target.status {
            operations.push(Operation::set_property(
                EXPLAIN_STATUS,
                PropertyRef::TEXT,
                Value::from(target.status.as_str()),
            ));
        }
        let mut summary_items = self.summary_items.clone();
        let mut observation_items = self.observation_items.clone();
        let mut next_item = self.next_item;
        plan_rows(
            SUMMARIES_MODEL,
            &held.summaries,
            &target.summaries,
            &mut summary_items,
            &mut next_item,
            &mut operations,
        );
        plan_rows(
            OBSERVATIONS_MODEL,
            &held.observations,
            &target.observations,
            &mut observation_items,
            &mut next_item,
            &mut operations,
        );
        Planned {
            operations,
            summary_items,
            observation_items,
            next_item,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{
        HistoryConfig, Observation, Recording, RecordingId, RunState, Watched,
        MAX_HISTORY_PROCESSES, MAX_SUBJECT_BYTES,
    };
    use crate::source::{
        BootId, CreationToken, HostId, Observed, PidNamespaceId, ProcessKey, SourceId,
    };
    use srui_sdk::metrics::GapReason;
    use std::time::{Duration, UNIX_EPOCH};

    fn key(pid: u32) -> ProcessKey {
        ProcessKey {
            source: SourceId("fixture".into()),
            host: Observed::Known(HostId("host-a".into())),
            boot: Observed::Known(BootId("boot-a".into())),
            pid_namespace: Observed::Known(PidNamespaceId(1)),
            pid: Observed::Known(pid),
            creation: CreationToken::LinuxBootTicks(7),
            thread: None,
        }
    }

    /// Offset 0 is 2027-01-15 08:00:00 UTC.
    fn history() -> History {
        History::new(
            HistoryConfig::new(Duration::from_secs(900)).unwrap(),
            Recording::new(
                RecordingId::new(0x0096_0096),
                UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                Duration::ZERO,
            ),
        )
    }

    fn read(key: &ProcessKey, subject: &str, cpu: f64, resident: f64) -> Watched {
        Watched {
            key: key.clone(),
            subject: subject.into(),
            observation: Observation::Read {
                cpu_over_ms: 1_000,
                cpu: Reading::Sample(cpu),
                resident: Reading::Sample(resident),
                state: RunState::Gap(GapReason::NotProvided),
            },
        }
    }

    #[test]
    fn each_summary_states_its_window_formula_unknowns_and_linked_observations() {
        let worker = key(300);
        let mut h = history();
        for second in 0..5u64 {
            h.record(
                Duration::from_secs(second),
                Duration::from_secs(1),
                [Reading::Sample(10.0), Reading::Gap(GapReason::Denied)],
                &[read(
                    &worker,
                    "PID 300 · worker",
                    90.0 + second as f64,
                    1_048_576.0 * (second + 1) as f64,
                )],
            );
        }
        let view = shown(&h);
        assert_eq!(view.summaries.len(), 2);
        let cpu = &view.summaries[0];
        assert_eq!(cpu[0], "S1");
        assert_eq!(cpu[1], "PID 300 · worker");
        assert_eq!(cpu[2], format!("instance {}", instance_tag(&worker)));
        assert_eq!(
            cpu[3],
            "observed: sustained high sampled CPU; 90.0% of one CPU to 94.0% of one CPU in 5 samples"
        );
        assert_eq!(
            cpu[4],
            "08:00:00.000 UTC to 08:00:04.000 UTC (4.000 s), the newest 5 of the 5 items needed, recording 00960096"
        );
        assert_eq!(cpu[5], crate::explain::Kind::SustainedHighCpu.formula());
        assert!(
            cpu[6].starts_with("Nothing is known between reads"),
            "{}",
            cpu[6]
        );
        assert!(cpu[6].contains("no cause is implied"));
        assert_eq!(cpu[7], "5 items in Recorded observations as S1");
        let resident = &view.summaries[1];
        assert_eq!(
            resident[3],
            "observed: increasing sampled resident memory; 1048576 B to 5242880 B, a rise of 4194304 B over 4.000 s, in 5 samples"
        );
        assert!(resident[6].contains("A rise is not a leak"));
        // The observations: five rows per summary, linked by number.
        assert_eq!(view.observations.len(), 10);
        assert_eq!(
            view.observations[0],
            [
                "S1",
                "1 of 5",
                "08:00:00.000 UTC",
                "CPU",
                "90.0% of one CPU"
            ]
        );
        assert_eq!(
            view.observations[9],
            ["S2", "5 of 5", "08:00:04.000 UTC", "Resident", "5242880 B"]
        );
        assert!(view
            .status
            .starts_with("Explanations: 2 observed, 0 uncertain, "));
        // Paused: the paused gap is the newest item, named with its reason.
        h.pause(Duration::from_millis(4500));
        let view = shown(&h);
        assert!(view
            .summaries
            .iter()
            .all(|row| row[3].starts_with("uncertain: ")));
        assert_eq!(
            view.summaries[0][6].split(". ").next(),
            Some("1 of the 5 items is a gap (paused): a gap is neither high nor low, rising nor zero")
        );
        assert_eq!(
            view.observations[4],
            [
                "S1",
                "5 of 5",
                "08:00:04.500 UTC",
                "CPU",
                "gap: paused until the next item"
            ]
        );
        assert!(view
            .status
            .starts_with("Explanations: 0 observed, 2 uncertain, "));
    }

    #[test]
    fn fixed_rows_and_every_real_cell_fit_uncut() {
        for row in definition_rows().iter().chain(&guide_rows()) {
            for cell in row {
                assert!(
                    cell.len() <= MAX_CELL_BYTES && !cell.ends_with('…'),
                    "{cell}"
                );
            }
        }
        // The widest real summaries: the longest subject, the widest
        // values, three gap reasons in one window.
        let mut h = history();
        let prefix = "PID 4294967295 · ";
        let long = prefix.to_string() + &"n".repeat(MAX_SUBJECT_BYTES - prefix.len());
        let keys: Vec<ProcessKey> = (0..MAX_HISTORY_PROCESSES as u32)
            .map(|p| key(4_000_000 + p))
            .collect();
        let watched = |cpu: Reading, resident: Reading| -> Vec<Watched> {
            keys.iter()
                .map(|k| Watched {
                    key: k.clone(),
                    subject: long.clone(),
                    observation: Observation::Read {
                        cpu_over_ms: 1_000,
                        cpu,
                        resident,
                        state: RunState::Gap(GapReason::NotProvided),
                    },
                })
                .collect()
        };
        let mut second = 1_000_000u64;
        let mut at = |h: &mut History, host: [Reading; 2], w: Vec<Watched>| {
            h.record(
                Duration::from_secs(second),
                Duration::from_secs(1),
                host,
                &w,
            );
            second += 1;
        };
        at(
            &mut h,
            [Reading::Sample(102_400.0), Reading::Sample(1e15)],
            watched(Reading::Sample(102_400.0), Reading::Sample(1e15)),
        );
        for reason in [
            GapReason::WarmingUp,
            GapReason::CollectorError,
            GapReason::NotProvided,
        ] {
            at(
                &mut h,
                [Reading::Gap(reason); 2],
                watched(Reading::Gap(reason), Reading::Gap(reason)),
            );
        }
        at(
            &mut h,
            [Reading::Sample(102_400.0), Reading::Sample(2e15)],
            watched(Reading::Sample(102_400.0), Reading::Sample(2e15)),
        );
        let view = shown(&h);
        assert_eq!(view.summaries.len(), MAX_SUMMARIES, "{:?}", view.summaries);
        for cell in view.summaries.iter().flatten() {
            assert!(!cell.ends_with('…'), "cut: {cell}");
        }
        for cell in view.observations.iter().flatten() {
            assert!(!cell.ends_with('…'), "cut: {cell}");
        }
        assert!(view.status.len() <= MAX_STATUS_BYTES && !view.status.ends_with('…'));
    }

    /// The widest view: every node as a snapshot `CREATE_NODE`, every model
    /// at its row bound with every cell at its bound, the status at its
    /// bound, encoded on the wire.
    #[test]
    fn the_widest_explanations_view_fits_its_reserve() {
        let session = Session::mint();
        session
            .transaction(|ui| {
                Column::builder(crate::COLUMN).create(ui)?;
                Ok(())
            })
            .unwrap();
        let h = history();
        let mut view = ExplainView::create(&session, crate::COLUMN, &h, true).unwrap();
        let wide = |limit: usize| cut(&"\u{20000}".repeat(limit / 4 + 1), limit);
        let target = Shown {
            status: wide(MAX_STATUS_BYTES),
            summaries: vec![vec![wide(MAX_CELL_BYTES); SUMMARY_COLUMNS.len()]; MAX_SUMMARIES],
            observations: vec![
                vec![wide(MAX_OBSERVATION_CELL_BYTES); OBSERVATION_COLUMNS.len()];
                MAX_OBSERVATIONS
            ],
        };
        let planned = view.plan(&target);
        session
            .transaction(|ui| {
                for operation in &planned.operations {
                    ui.apply_op(operation)?;
                }
                Ok(())
            })
            .unwrap();
        view.commit(target, planned);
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
            let nodes: usize = (EXPLAIN_VIEW.get()..=GUIDE_TABLE.get())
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
            let rows: usize = [
                (DEFINITIONS_MODEL, DEFINITIONS.len()),
                (SUMMARIES_MODEL, MAX_SUMMARIES),
                (OBSERVATIONS_MODEL, MAX_OBSERVATIONS),
                (GUIDE_MODEL, GUIDE_STEPS.len()),
            ]
            .into_iter()
            .map(|(id, bound)| {
                let model = store.get_model(id).unwrap();
                assert_eq!(model.item_count, bound as u64, "{id:?} at its widest");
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
        let reserve = crate::refresh::EXPLAIN_VIEW_RESERVE_BYTES;
        assert!(
            encoded <= reserve,
            "the widest view encodes to {encoded} bytes"
        );
        assert!(
            encoded > reserve / 2,
            "measured on a really wide view: {encoded}"
        );
        println!("PX-096 explanations view at its widest: encoded={encoded} reserve={reserve}");
    }
}
