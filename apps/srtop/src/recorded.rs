//! Recording a process in the dashboard's window (PX-073-G20;
//! window-chrome.md §§4, 5, 7; dashboard.md §§6.5, 7; D1 §§7, 10, 11, 12,
//! 20.4, 22).
//!
//! A process is recorded only if the user started it. This module names the
//! nodes of the **Recorded** page, of the recording control above the
//! selected process's graphs and of its menu items, creates them, and words
//! everything the window says of a recording. What is recorded is
//! [`crate::history`]'s ([`crate::history::History::by_hand`]); the graphs
//! are [`crate::dashboard`]'s; [`crate::refresh`] says when.
//!
//! * **One control in four places.** [`RECORD_BUTTON`], [`MP_RECORD`],
//!   [`CT_RECORD`] and [`CR_RECORD`] show the same [`Offer`]: what applies to
//!   the selected process now, or why nothing does.
//! * **The mark.** A recorded process's row has [`MARK_CELL`] in a narrow
//!   column of its own before the name: a standard text cell, since a `Table`
//!   cell has no colour and no description of its own. The character is red by
//!   itself; its column's heading, [`MARK_HEADING`], says what it means, to
//!   the eye and to VoiceOver.
//! * **The page** is one row per recording over the page's whole width: who it
//!   is and its one button at the left, then its two graphs, each under a line
//!   of its figures. One line of column headings stands over the rows and one
//!   time axis under them; only the rows scroll. It is created once. Each
//!   recording has one of [`MAX_RECORDINGS`] rows, with two graphs of its own,
//!   while it is held: starting, stopping or removing one sets properties,
//!   moves at most the row that comes up, and creates and deletes no node. Its
//!   texts, its buttons and its lines come from the recording in that place,
//!   never from an event.
//! * **Nothing here touches a process.** The page's buttons act on a
//!   recording; no handler of it names a process or an action.

use crate::history::{RecordedState, MAX_RECORDINGS};
use crate::window;
use srui_sdk::metrics::format_clock;
use srui_sdk::{
    Column, EnumToken, NodeId, Operation, PropertyRef, Size, SpacingRole, TextRole, TypeRef, Value,
    Visibility,
};

/// The cell of a recorded process's row; every other row's is empty.
pub const MARK_CELL: &str = "🔴";
/// The mark column's heading while a process is being recorded; unnamed and
/// empty otherwise, so a client gives it no width.
pub const MARK_HEADING: &str = "Rec";

/// The sentence of an empty page, in the place of its rows.
pub const RECORDED_EMPTY: NodeId = NodeId::new(577);
/// The headings, the rows and the time axis: one figure, whose graphs are its
/// parts. A client draws a graph in a de-emphasized group of a de-emphasized
/// group without a scale and a time axis of its own, and gives all those of one
/// timeline one right edge.
pub const RECORDED_FIGURE: NodeId = NodeId::new(578);
pub const RECORDED_HEADINGS: NodeId = NodeId::new(579);
pub const RECORDED_PROCESS_HEADING: NodeId = NodeId::new(580);
pub const RECORDED_CPU_HEADING: NodeId = NodeId::new(581);
pub const RECORDED_RESIDENT_HEADING: NodeId = NodeId::new(582);
/// The lines over and under the rows, where one that scrolls may be cut.
pub const RECORDED_RULE_ABOVE: NodeId = NodeId::new(583);
pub const RECORDED_RULE_BELOW: NodeId = NodeId::new(584);
/// The `Scroll` of the rows, and the column of them in it.
pub const RECORDED_LIST: NodeId = NodeId::new(585);
pub const RECORDED_ENTRIES: NodeId = NodeId::new(586);
/// The time axis under the rows: its two ends under each column of graphs.
pub const RECORDED_AXIS: NodeId = NodeId::new(587);
/// What stands under the rows' first column.
pub const RECORDED_AXIS_SPACER: NodeId = NodeId::new(588);
pub const RECORDED_CPU_AXIS: AxisIds = axis_ids(589);
pub const RECORDED_RESIDENT_AXIS: AxisIds = axis_ids(593);
/// What is kept, for how long and where.
pub const RECORDED_NOTE: NodeId = NodeId::new(597);
/// Above the selected process's graphs: their title, and the recording
/// control at the right.
pub const HISTORY_HEADER: NodeId = NodeId::new(619);
pub const HISTORY_HEADER_SPACER: NodeId = NodeId::new(620);
pub const RECORD_BUTTON: NodeId = NodeId::new(621);
/// The same control in the Process menu and in the two context menus, each
/// with the separator after it.
pub const MP_RECORD: NodeId = NodeId::new(622);
pub const MP_RECORD_SEPARATOR: NodeId = NodeId::new(623);
pub const CT_RECORD: NodeId = NodeId::new(624);
pub const CT_RECORD_SEPARATOR: NodeId = NodeId::new(625);
pub const CR_RECORD: NodeId = NodeId::new(626);
pub const CR_RECORD_SEPARATOR: NodeId = NodeId::new(627);
/// Shows the page, as Show Disks and Show Network show theirs.
pub const MV_RECORDED: NodeId = NodeId::new(628);
/// The first node of the first row: the rows follow the controls.
const ENTRY_BASE: u64 = 629;
const NODES_PER_ENTRY: u64 = 27;
/// The three runs of this module's nodes: the page's own, the recording
/// control's, and the rows'.
const RUNS: [(NodeId, NodeId); 3] = [
    (RECORDED_EMPTY, RECORDED_NOTE),
    (HISTORY_HEADER, MV_RECORDED),
    (NodeId::new(ENTRY_BASE), LAST_NODE),
];
pub const FIRST_NODE: NodeId = RECORDED_EMPTY;
pub const LAST_NODE: NodeId = NodeId::new(ENTRY_BASE + MAX_RECORDINGS as u64 * NODES_PER_ENTRY - 1);
pub const NODE_COUNT: usize = {
    let (mut count, mut run) = (0, 0);
    while run < RUNS.len() {
        count += RUNS[run].1.get() - RUNS[run].0.get() + 1;
        run += 1;
    }
    count as usize
};
const _: () = assert!(
    FIRST_NODE.get() == window::LAST_VISUAL_NODE.get() + 1
        && RECORDED_NOTE.get() < HISTORY_HEADER.get()
        && ENTRY_BASE == MV_RECORDED.get() + 1
        && LAST_NODE.get() < crate::actions::PANEL_RANGE_START
);

/// Whether `node` is one of this module's.
pub fn is_node(node: NodeId) -> bool {
    RUNS.iter()
        .any(|(first, last)| (first.get()..=last.get()).contains(&node.get()))
}

/// The four places of the recording control.
pub const RECORD_CONTROLS: [NodeId; 4] = [RECORD_BUTTON, MP_RECORD, CT_RECORD, CR_RECORD];

/// The time axis under one column of graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisIds {
    pub row: NodeId,
    /// `15 min ago`.
    pub start: NodeId,
    pub spacer: NodeId,
    /// `now`, or when nothing is recorded any more the time of the last sample.
    pub end: NodeId,
}

const fn axis_ids(base: u64) -> AxisIds {
    AxisIds {
        row: NodeId::new(base),
        start: NodeId::new(base + 1),
        spacer: NodeId::new(base + 2),
        end: NodeId::new(base + 3),
    }
}

/// One graph of a row, under the line of its figures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellIds {
    pub column: NodeId,
    pub line: NodeId,
    /// The newest value, while the process is recorded.
    pub now: NodeId,
    /// `average 97% · peak 99%`.
    pub summary: NodeId,
    pub spacer: NodeId,
    /// The value of the graph's top line.
    pub top: NodeId,
    pub graph: NodeId,
    pub fallback: NodeId,
}

const fn cell_ids(base: u64) -> CellIds {
    CellIds {
        column: NodeId::new(base),
        line: NodeId::new(base + 1),
        now: NodeId::new(base + 2),
        summary: NodeId::new(base + 3),
        spacer: NodeId::new(base + 4),
        top: NodeId::new(base + 5),
        graph: NodeId::new(base + 6),
        fallback: NodeId::new(base + 7),
    }
}

/// One row of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryIds {
    pub row: NodeId,
    /// The line between this row and the one before it, which the first row
    /// does not show.
    pub rule: NodeId,
    /// Who it is and its button, in the middle of the row's height.
    pub side: NodeId,
    pub above: NodeId,
    pub text: NodeId,
    pub name: NodeId,
    /// `PID 4410`.
    pub process: NodeId,
    /// `🔴 Recording since 14:36 UTC`.
    pub state: NodeId,
    pub stop: NodeId,
    pub remove: NodeId,
    pub below: NodeId,
    pub cpu: CellIds,
    pub resident: CellIds,
}

/// The row of the recording in place `slot`.
pub const fn entry(slot: usize) -> EntryIds {
    let base = ENTRY_BASE + slot as u64 * NODES_PER_ENTRY;
    EntryIds {
        row: NodeId::new(base),
        rule: NodeId::new(base + 1),
        side: NodeId::new(base + 2),
        above: NodeId::new(base + 3),
        text: NodeId::new(base + 4),
        name: NodeId::new(base + 5),
        process: NodeId::new(base + 6),
        state: NodeId::new(base + 7),
        stop: NodeId::new(base + 8),
        remove: NodeId::new(base + 9),
        below: NodeId::new(base + 10),
        cpu: cell_ids(base + 11),
        resident: cell_ids(base + 19),
    }
}

/// Every entry's buttons by name: an `ACTIVATE` handler is registered on a
/// named constant, which is the shape the no-process-control audit reads
/// (`tests/no_process_control_test.rs`).
pub const RECORDED_STOP_1: NodeId = entry(0).stop;
pub const RECORDED_STOP_2: NodeId = entry(1).stop;
pub const RECORDED_STOP_3: NodeId = entry(2).stop;
pub const RECORDED_STOP_4: NodeId = entry(3).stop;
pub const RECORDED_REMOVE_1: NodeId = entry(0).remove;
pub const RECORDED_REMOVE_2: NodeId = entry(1).remove;
pub const RECORDED_REMOVE_3: NodeId = entry(2).remove;
pub const RECORDED_REMOVE_4: NodeId = entry(3).remove;

/// What the recording control offers for the selected process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// Whether it is Stop Recording; Start Recording otherwise.
    pub stop: bool,
    /// Why Start Recording does not apply, if it does not. Stop always does.
    pub refusal: Option<String>,
}

impl Offer {
    pub const fn label(&self) -> &'static str {
        if self.stop {
            "Stop Recording"
        } else {
            "Start Recording"
        }
    }

    pub fn help(&self) -> &str {
        match &self.refusal {
            Some(why) => why,
            None if self.stop => STOP_HELP,
            None => START_HELP,
        }
    }
}

const START_HELP: &str = "Records the selected process's CPU share and resident memory, starting \
     with what its graphs show. It goes on whatever is selected, until you stop it. Changes \
     nothing on the host.";
const STOP_HELP: &str = "Stops recording the selected process. What was recorded stays on the \
     Recorded page. The process is not touched.";
pub const NOTHING_SELECTED: &str = "Select a process to record it.";
pub const PROCESS_ENDED: &str = "The process has ended: only a running process can be recorded.";
pub const TOO_LARGE: &str = "What identifies this process takes more memory than srtop keeps for \
     a recording.";
pub const MEMORY_FULL: &str = "The memory for recordings is full: remove one on the Recorded page \
     to start another.";

/// Why Start Recording is off while every place is taken, and what to do.
pub fn all_held() -> String {
    format!(
        "{MAX_RECORDINGS} of {MAX_RECORDINGS} recordings in use. Remove one on the Recorded page \
         to record this process."
    )
}

pub const PAGE_DESCRIPTION: &str =
    "The processes you recorded: one row each, with its CPU and its \
     resident memory over the same time. Stopping or removing a recording never touches its \
     process.";
pub const EMPTY_TEXT: &str = "To record a process, select it and choose Start Recording above its \
     graphs, or right-click it in the list.";
pub const STOP_LABEL: &str = "Stop";
pub const REMOVE_LABEL: &str = "Remove";

/// The help of a row's Stop or Remove: which process it is about, and that the
/// process is not.
fn button_help(stop: bool, who: &str) -> String {
    if stop {
        format!("Stops recording {who}. What was recorded stays here. The process is not touched.")
    } else {
        format!("Removes the recording of {who}. The process is not touched.")
    }
}

/// A window length in words: `15 minutes`, `45 seconds`.
pub fn window_words(window_ms: u64) -> String {
    let (count, unit) = if window_ms >= 60_000 && window_ms.is_multiple_of(60_000) {
        (window_ms / 60_000, "minute")
    } else {
        (window_ms / 1000, "second")
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// The title above the selected process's graphs.
pub fn graphs_title(window_ms: u64) -> String {
    format!("Last {}", window_words(window_ms))
}

/// The line under the rows.
pub fn note(window_ms: u64) -> String {
    format!(
        "Keeps the last {} of up to {MAX_RECORDINGS} processes in srtop's memory. Nothing is \
         written to disk.",
        window_words(window_ms)
    )
}

/// The page's tab: its name, and how many recordings are held, of how many
/// where there is no room for another.
pub fn tab_title(held: usize) -> String {
    match held {
        0 => window::Page::Recorded.title().to_string(),
        MAX_RECORDINGS => format!(
            "{} {MAX_RECORDINGS} of {MAX_RECORDINGS}",
            window::Page::Recorded.title()
        ),
        held => format!("{} {held}", window::Page::Recorded.title()),
    }
}

/// The status bar's left side while the page is shown.
pub fn page_status(held: usize, recording: usize) -> String {
    match held {
        0 => "No recordings".to_string(),
        1 => format!("1 of {MAX_RECORDINGS} recordings · {recording} running"),
        held => format!("{held} of {MAX_RECORDINGS} recordings · {recording} running"),
    }
}

/// Since when a recording goes on, or when it was stopped or its process
/// ended.
pub fn state_line(state: RecordedState, since_ms: u64, epoch_unix_ms: u64) -> String {
    let at = |offset: u64| format_clock(epoch_unix_ms.saturating_add(offset), 0);
    match state {
        // To the minute: `14:36`.
        RecordedState::Recording => format!("Recording since {} UTC", &at(since_ms)[..5]),
        RecordedState::Stopped(offset) => format!("Stopped {} UTC", at(offset)),
        RecordedState::Ended(offset, _) => format!("Ended {} UTC", at(offset)),
    }
}

/// The words at the two ends of the time axis, in the client's own for a graph
/// that has one (`15 min ago`, `now`). `until` is when the last sample was where
/// none of the graphs goes on: they then end there, not now.
pub fn axis_words(window_ms: u64, until: Option<u64>, epoch_unix_ms: u64) -> [String; 2] {
    let seconds = window_ms / 1000;
    let length = if seconds >= 60 && seconds.is_multiple_of(60) {
        format!("{} min", seconds / 60)
    } else {
        format!("{seconds} s")
    };
    match until {
        None => [format!("{length} ago"), "now".to_string()],
        Some(offset) => [
            format!("{length} before"),
            format!(
                "{} UTC",
                format_clock(epoch_unix_ms.saturating_add(offset), 0)
            ),
        ],
    }
}

/// The PID part and the name of a history's subject (`PID 4410 · name`).
pub fn subject_parts(subject: &str) -> (&str, &str) {
    subject.split_once(" · ").unwrap_or((subject, subject))
}

/// The caption under the title of the selected process's graphs and the
/// button: what the graphs are, or why Start Recording is off. `ended` is when
/// a process that is not recorded ended.
pub fn caption(
    state: Option<RecordedState>,
    ended: Option<u64>,
    since_ms: u64,
    offer: &Offer,
    epoch_unix_ms: u64,
) -> String {
    let at = |offset: u64| format_clock(epoch_unix_ms.saturating_add(offset), 0);
    match state {
        Some(RecordedState::Recording) => format!("Recording since {} UTC.", at(since_ms)),
        Some(RecordedState::Ended(offset, _)) => {
            format!("Recorded until {} UTC, when the process ended.", at(offset))
        }
        // A recording of it that was stopped is the Recorded page's.
        Some(RecordedState::Stopped(_)) | None => match ended {
            // First: no place made free would let one start that has ended.
            Some(offset) => format!("Not recorded. The process ended at {} UTC.", at(offset)),
            None => match &offer.refusal {
                Some(why) => why.clone(),
                None => "Live: not recorded.".to_string(),
            },
        },
    }
}

/// What stands over one graph of a row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Figures {
    /// The newest value; empty once nothing is recorded any more.
    pub now: String,
    pub summary: String,
    pub top: String,
}

/// A recording as its row states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryView {
    pub slot: usize,
    pub name: String,
    /// `PID 4410`.
    pub process: String,
    pub recording: bool,
    /// Whether its button has stood long enough to be enabled
    /// ([`crate::refresh::MOVED_GUARD`]).
    pub ready: bool,
}

/// What the window says of the recordings; `None` in [`window::Chrome`]
/// where srtop keeps no process history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedView {
    pub offer: Offer,
    pub caption: String,
    pub title: String,
    pub help: String,
    pub note: String,
    /// In the order they were started.
    pub entries: Vec<EntryView>,
}

impl RecordedView {
    pub fn recording(&self) -> usize {
        self.entries.iter().filter(|entry| entry.recording).count()
    }
}

fn enum_value<T>(token: T) -> Value
where
    EnumToken: From<T>,
{
    Value::from(EnumToken::from(token))
}

fn visibility(shown: bool) -> Value {
    enum_value(if shown {
        Visibility::Visible
    } else {
        Visibility::Collapsed
    })
}

/// The width of the rows' first column, in points: a layout hint (§10), and
/// fixed, so that no text of a row moves its graphs. It fits `🔴 Recording since
/// 14:36 UTC`.
const SIDE_WIDTH: f64 = 168.0;
/// The width each column of graphs asks for, in points: the same basis for
/// all, so that what the page has over makes them equally wide whatever their
/// texts say.
const CELL_WIDTH: f64 = 200.0;
/// The least height of the rows' `Scroll`, in points: one row.
const LIST_MIN_HEIGHT: f64 = 96.0;

/// The operations that create the page's content under [`window::PAGE_RECORDED`]
/// and the control above the selected process's graphs; the graphs and their
/// fallback tables are the dashboard's to create.
pub fn create_operations() -> Vec<Operation> {
    use srui_sdk::HorizontalAlignment::Fill;
    let node =
        |id: NodeId, kind: TypeRef, parent: NodeId, properties: Vec<(PropertyRef, Value)>| {
            Operation::create_node(id, kind, Some(parent), None, properties)
        };
    let label = |text: &str| (PropertyRef::LABEL, Value::from(text));
    let spacing = |role: SpacingRole| (PropertyRef::SPACING_ROLE, enum_value(role));
    let grow = |share: f64| (PropertyRef::GROW, Value::Float64(share));
    let fill = || (PropertyRef::HORIZONTAL_ALIGNMENT, enum_value(Fill));
    let hidden = || (PropertyRef::VISIBILITY, visibility(false));
    let text = |id: NodeId, parent: NodeId, words: &str, role: TextRole| {
        node(
            id,
            TypeRef::TEXT,
            parent,
            vec![
                (PropertyRef::TEXT, Value::from(words)),
                (PropertyRef::ROLE, enum_value(role)),
            ],
        )
    };
    let page = window::PAGE_RECORDED;
    // A graph in one of these within another is a part of that figure.
    let part = || {
        (
            PropertyRef::ROLE,
            enum_value(srui_sdk::Importance::DeEmphasized),
        )
    };
    let filled = || {
        (
            PropertyRef::VERTICAL_ALIGNMENT,
            enum_value(srui_sdk::VerticalAlignment::Fill),
        )
    };
    // One fixed column and two that share the rest alike: in the headings, in
    // every row and in the time axis.
    let fixed = |id: NodeId| {
        [
            Column::op_set_minimum_size_for(id, Size::new(SIDE_WIDTH, 0.0)),
            Column::op_set_maximum_size_for(id, Size::new(SIDE_WIDTH, f64::from(u16::MAX))),
        ]
    };
    let shares = |id: NodeId| {
        [
            Column::op_set_preferred_size_for(id, Size::new(CELL_WIDTH, 0.0)),
            Operation::set_property(id, PropertyRef::GROW, 1.0),
        ]
    };
    let mut operations = vec![
        text(RECORDED_EMPTY, page, EMPTY_TEXT, TextRole::Body),
        // It holds the page's height while there is nothing else on it.
        Operation::set_property(RECORDED_EMPTY, PropertyRef::GROW, 1.0),
        node(
            RECORDED_FIGURE,
            TypeRef::COLUMN,
            page,
            vec![
                label("Recordings"),
                spacing(SpacingRole::Tight),
                fill(),
                grow(1.0),
                part(),
                hidden(),
            ],
        ),
        node(
            RECORDED_HEADINGS,
            TypeRef::ROW,
            RECORDED_FIGURE,
            vec![spacing(SpacingRole::Relaxed)],
        ),
        text(
            RECORDED_PROCESS_HEADING,
            RECORDED_HEADINGS,
            "Process",
            TextRole::Caption,
        ),
        text(
            RECORDED_CPU_HEADING,
            RECORDED_HEADINGS,
            "CPU, % of one CPU",
            TextRole::Caption,
        ),
        text(
            RECORDED_RESIDENT_HEADING,
            RECORDED_HEADINGS,
            "Resident memory",
            TextRole::Caption,
        ),
        node(
            RECORDED_RULE_ABOVE,
            TypeRef::SEPARATOR,
            RECORDED_FIGURE,
            Vec::new(),
        ),
        // Only the rows scroll. Where they need less than there is, they share
        // all of it (`grow`).
        node(
            RECORDED_LIST,
            TypeRef::SCROLL,
            RECORDED_FIGURE,
            vec![label("Recorded processes"), grow(1.0)],
        ),
        Column::op_set_minimum_size_for(RECORDED_LIST, Size::new(0.0, LIST_MIN_HEIGHT)),
        node(
            RECORDED_ENTRIES,
            TypeRef::COLUMN,
            RECORDED_LIST,
            vec![spacing(SpacingRole::Tight), fill(), grow(1.0)],
        ),
        node(
            RECORDED_RULE_BELOW,
            TypeRef::SEPARATOR,
            RECORDED_FIGURE,
            Vec::new(),
        ),
        node(
            RECORDED_AXIS,
            TypeRef::ROW,
            RECORDED_FIGURE,
            vec![spacing(SpacingRole::Relaxed)],
        ),
        node(
            RECORDED_AXIS_SPACER,
            TypeRef::SPACER,
            RECORDED_AXIS,
            Vec::new(),
        ),
    ];
    for axis in [RECORDED_CPU_AXIS, RECORDED_RESIDENT_AXIS] {
        operations.push(node(
            axis.row,
            TypeRef::ROW,
            RECORDED_AXIS,
            vec![label("Time axis"), spacing(SpacingRole::Tight)],
        ));
        operations.push(text(axis.start, axis.row, "", TextRole::Caption));
        operations.push(node(
            axis.spacer,
            TypeRef::SPACER,
            axis.row,
            vec![grow(1.0)],
        ));
        operations.push(text(axis.end, axis.row, "", TextRole::Caption));
    }
    for id in [RECORDED_PROCESS_HEADING, RECORDED_AXIS_SPACER] {
        operations.extend(fixed(id));
    }
    for id in [
        RECORDED_CPU_HEADING,
        RECORDED_RESIDENT_HEADING,
        RECORDED_CPU_AXIS.row,
        RECORDED_RESIDENT_AXIS.row,
    ] {
        operations.extend(shares(id));
    }
    operations.push(text(RECORDED_NOTE, page, "", TextRole::Caption));
    for slot in 0..MAX_RECORDINGS {
        let ids = entry(slot);
        operations.extend([
            node(
                ids.rule,
                TypeRef::SEPARATOR,
                RECORDED_ENTRIES,
                vec![hidden()],
            ),
            node(
                ids.row,
                TypeRef::ROW,
                RECORDED_ENTRIES,
                vec![spacing(SpacingRole::Relaxed), filled(), grow(1.0), hidden()],
            ),
            node(
                ids.side,
                TypeRef::COLUMN,
                ids.row,
                vec![spacing(SpacingRole::Tight)],
            ),
            node(ids.above, TypeRef::SPACER, ids.side, vec![grow(1.0)]),
            node(
                ids.text,
                TypeRef::COLUMN,
                ids.side,
                vec![spacing(SpacingRole::None), fill()],
            ),
            node(
                ids.name,
                TypeRef::TEXT,
                ids.text,
                vec![
                    (PropertyRef::TEXT, Value::from("")),
                    (
                        PropertyRef::ROLE,
                        enum_value(srui_sdk::Importance::Emphasized),
                    ),
                ],
            ),
            text(ids.process, ids.text, "", TextRole::Caption),
            text(ids.state, ids.text, "", TextRole::Caption),
        ]);
        for (button, words) in [(ids.stop, STOP_LABEL), (ids.remove, REMOVE_LABEL)] {
            operations.push(node(
                button,
                TypeRef::BUTTON,
                ids.side,
                vec![label(words), hidden()],
            ));
        }
        operations.push(node(ids.below, TypeRef::SPACER, ids.side, vec![grow(1.0)]));
        operations.extend(fixed(ids.side));
        for cell in [ids.cpu, ids.resident] {
            operations.extend([
                node(
                    cell.column,
                    TypeRef::COLUMN,
                    ids.row,
                    vec![spacing(SpacingRole::Tight), fill(), part()],
                ),
                node(
                    cell.line,
                    TypeRef::ROW,
                    cell.column,
                    vec![spacing(SpacingRole::Normal)],
                ),
                node(
                    cell.now,
                    TypeRef::TEXT,
                    cell.line,
                    vec![
                        (PropertyRef::TEXT, Value::from("")),
                        (
                            PropertyRef::ROLE,
                            enum_value(srui_sdk::Importance::Emphasized),
                        ),
                    ],
                ),
                text(cell.summary, cell.line, "", TextRole::Caption),
                node(cell.spacer, TypeRef::SPACER, cell.line, vec![grow(1.0)]),
                text(cell.top, cell.line, "", TextRole::Caption),
            ]);
            operations.extend(shares(cell.column));
        }
    }
    // The title of the selected process's graphs, with the control at the
    // right of its line.
    operations.push(Operation::create_node(
        HISTORY_HEADER,
        TypeRef::ROW,
        Some(window::HISTORY_GROUP),
        Some(0),
        // The two fit one line of the narrowest inspector.
        vec![spacing(SpacingRole::Tight)],
    ));
    operations.push(Operation::set_property(
        window::HISTORY_HEADING,
        PropertyRef::ROLE,
        enum_value(TextRole::Body),
    ));
    operations.push(Operation::move_node(
        window::HISTORY_HEADING,
        Some(HISTORY_HEADER),
        None,
    ));
    operations.push(node(
        HISTORY_HEADER_SPACER,
        TypeRef::SPACER,
        HISTORY_HEADER,
        vec![grow(1.0)],
    ));
    operations.push(node(
        RECORD_BUTTON,
        TypeRef::BUTTON,
        HISTORY_HEADER,
        vec![label("Start Recording"), hidden()],
    ));
    operations
}

/// The operations that put the recording control into the menus: first in
/// the two context menus, and before the tags in the Process menu. (Show
/// Recorded is [`crate::chrome`]'s to create, among the View menu's items.)
pub fn create_menu_items() -> Vec<Operation> {
    use crate::chrome;
    let mut operations = Vec::new();
    let mut item = |id: NodeId, menu: NodeId, index: usize, separator: NodeId| {
        operations.push(Operation::create_node(
            id,
            TypeRef::BUTTON,
            Some(menu),
            Some(index),
            vec![
                (PropertyRef::LABEL, Value::from("Start Recording")),
                (PropertyRef::VISIBILITY, visibility(false)),
            ],
        ));
        operations.push(Operation::create_node(
            separator,
            TypeRef::SEPARATOR,
            Some(menu),
            Some(index + 1),
            vec![(PropertyRef::VISIBILITY, visibility(false))],
        ));
    };
    item(CT_RECORD, chrome::CM_TABLE, 0, CT_RECORD_SEPARATOR);
    item(CR_RECORD, chrome::CM_TREE, 0, CR_RECORD_SEPARATOR);
    // After Find Next, Find Previous, the filter bar's item and a separator.
    item(MP_RECORD, chrome::MENU_PROCESS, 4, MP_RECORD_SEPARATOR);
    operations
}

/// Every property of this module's nodes that follows the recordings, but for
/// what states the graphs ([`graph_targets`]), with its value now. Without a process history (`None`) the page has no tab and
/// the controls are not shown.
pub fn targets(view: Option<&RecordedView>) -> Vec<(NodeId, PropertyRef, Value)> {
    let mut targets = Vec::new();
    let text = |node: NodeId, words: &str| {
        (
            node,
            PropertyRef::TEXT,
            Value::String(window::cut_chars(words, window::MAX_VISIBLE_TEXT_CHARS)),
        )
    };
    let shown = |node: NodeId, on: bool| (node, PropertyRef::VISIBILITY, visibility(on));
    for node in RECORD_CONTROLS.into_iter().chain([
        MP_RECORD_SEPARATOR,
        CT_RECORD_SEPARATOR,
        CR_RECORD_SEPARATOR,
        MV_RECORDED,
    ]) {
        targets.push(shown(node, view.is_some()));
    }
    let Some(view) = view else {
        return targets;
    };
    for node in RECORD_CONTROLS {
        targets.push((node, PropertyRef::LABEL, Value::from(view.offer.label())));
        // A menu's item is never off for the selected process's sake, and a
        // choice that cannot be is refused in words, as the other commands of
        // the menus that act on one process.
        let in_a_menu = node != RECORD_BUTTON;
        targets.push((
            node,
            PropertyRef::ENABLED,
            Value::Bool(in_a_menu || view.offer.refusal.is_none()),
        ));
        targets.push((
            node,
            PropertyRef::ACCESSIBLE_DESCRIPTION,
            Value::from(view.offer.help()),
        ));
    }
    let held = view.entries.len();
    targets.push((
        window::PAGE_RECORDED,
        PropertyRef::LABEL,
        Value::String(tab_title(held)),
    ));
    targets.push(shown(RECORDED_EMPTY, held == 0));
    targets.push(shown(RECORDED_FIGURE, held > 0));
    targets.push(text(RECORDED_NOTE, &view.note));
    for slot in 0..MAX_RECORDINGS {
        let ids = entry(slot);
        let held = view.entries.iter().find(|entry| entry.slot == slot);
        // Disabled while it has only just come up or moved.
        let ready = held.is_some_and(|held| held.ready);
        for button in [ids.stop, ids.remove] {
            targets.push((button, PropertyRef::ENABLED, Value::Bool(ready)));
        }
        targets.push(shown(ids.row, held.is_some()));
        let first = view.entries.first().map(|first| first.slot);
        targets.push(shown(ids.rule, held.is_some() && first != Some(slot)));
        targets.push(shown(ids.stop, held.is_some_and(|held| held.recording)));
        targets.push(shown(ids.remove, held.is_some_and(|held| !held.recording)));
        // A place nothing is in says nothing, and keeps nothing of the
        // recording that was there.
        let who = held.map_or_else(String::new, |held| {
            let name = window::cut_chars(&held.name, window::MAX_VISIBLE_TEXT_CHARS / 2);
            format!("{name} ({})", held.process)
        });
        for (button, stop) in [(ids.stop, true), (ids.remove, false)] {
            let help = held.map_or_else(String::new, |_| button_help(stop, &who));
            targets.push((
                button,
                PropertyRef::ACCESSIBLE_DESCRIPTION,
                Value::String(help),
            ));
        }
        targets.push(text(ids.name, held.map_or("", |held| &held.name)));
        targets.push(text(ids.process, held.map_or("", |held| &held.process)));
    }
    targets
}

/// What the page says of the two graphs in a place: who they are of and since
/// when or until when, and the line over each. Empty where nothing is recorded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowWords {
    /// The history's subject ([`subject_parts`]).
    pub subject: String,
    /// [`state_line`].
    pub state: String,
    pub recording: bool,
    /// CPU, then resident memory.
    pub figures: [Figures; 2],
}

/// Every text that states what the page's graphs hold, with its value: `axis`
/// under all of them ([`axis_words`]), and `rows` by their places. The
/// dashboard publishes them in the commit that changes the graphs.
pub fn graph_targets(
    axis: &[String; 2],
    rows: impl Iterator<Item = RowWords>,
) -> Vec<(NodeId, PropertyRef, Value)> {
    let text = |node: NodeId, words: &str| {
        let words = window::cut_chars(words, window::MAX_VISIBLE_TEXT_CHARS);
        (node, PropertyRef::TEXT, Value::String(words))
    };
    let mut targets = Vec::new();
    for ends in [RECORDED_CPU_AXIS, RECORDED_RESIDENT_AXIS] {
        targets.push(text(ends.start, &axis[0]));
        targets.push(text(ends.end, &axis[1]));
    }
    for (slot, row) in rows.enumerate() {
        let ids = entry(slot);
        let (mut named, mut state) = (String::new(), String::new());
        if !row.state.is_empty() {
            let (process, name) = subject_parts(&row.subject);
            let (first, rest) = row.state.split_at(1);
            named = format!("{name}, {process}, {}{rest}", first.to_lowercase());
            state = if row.recording {
                format!("{MARK_CELL} {}", row.state)
            } else {
                row.state
            };
        }
        targets.push((ids.row, PropertyRef::LABEL, Value::String(named)));
        targets.push(text(ids.state, &state));
        for (cell, figures) in [ids.cpu, ids.resident].into_iter().zip(&row.figures) {
            targets.push(text(cell.now, &figures.now));
            targets.push(text(cell.summary, &figures.summary));
            targets.push(text(cell.top, &figures.top));
        }
    }
    targets
}

/// The moves that put the rows of `view` in the order their recordings were
/// started, `children` being what [`RECORDED_ENTRIES`] holds now: the rows
/// that stand before an older one go to the end. No other row is touched, so
/// starting one moves that one alone, and stopping or removing one none: the
/// rows nothing is in are not shown wherever they stand.
pub fn row_moves(view: Option<&RecordedView>, children: &[NodeId]) -> Vec<Operation> {
    let wanted: Vec<usize> = view.map_or_else(Vec::new, |view| {
        view.entries.iter().map(|held| held.slot).collect()
    });
    let place = |slot: &usize| children.iter().position(|child| *child == entry(*slot).row);
    let settled = wanted
        .windows(2)
        .take_while(|pair| place(&pair[0]) < place(&pair[1]))
        .count()
        + 1;
    wanted
        .into_iter()
        .skip(settled)
        .flat_map(|slot| [entry(slot).rule, entry(slot).row])
        .map(|node| Operation::move_node(node, Some(RECORDED_ENTRIES), None))
        .collect()
}
