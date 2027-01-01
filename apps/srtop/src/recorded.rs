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
//! * **The page** is created once. Each recording has one of
//!   [`MAX_RECORDINGS`] entries while it is held; starting, stopping or
//!   removing one sets properties and moves that entry, and creates and
//!   deletes no node. Its text, its buttons and its lines come from the
//!   recording in that place, never from an event.
//! * **Nothing here touches a process.** The page's buttons act on a
//!   recording; no handler of it names a process or an action.

use crate::history::{RecordedState, MAX_RECORDINGS};
use crate::window;
use srui_sdk::metrics::format_clock;
use srui_sdk::{
    Column, EnumToken, NodeId, Operation, PaddingRole, PropertyRef, Size, SpacingRole, SplitAxis,
    TextRole, TypeRef, Value, Visibility,
};

/// The cell of a recorded process's row; every other row's is empty.
pub const MARK_CELL: &str = "🔴";
/// The mark column's heading while a process is being recorded; unnamed and
/// empty otherwise, so a client gives it no width.
pub const MARK_HEADING: &str = "Rec";

/// The sentence of an empty page, in the place of its list and graphs.
pub const RECORDED_EMPTY: NodeId = NodeId::new(577);
/// The page's `Split`: the recordings on the left, their graphs on the right.
pub const RECORDED_SPLIT: NodeId = NodeId::new(578);
pub const RECORDED_LIST: NodeId = NodeId::new(579);
pub const RECORDED_ENTRIES: NodeId = NodeId::new(580);
pub const RECORDED_GRAPHS: NodeId = NodeId::new(581);
pub const RECORDED_CPU_ROW: NodeId = NodeId::new(582);
pub const RECORDED_CPU_HEADING: NodeId = NodeId::new(583);
pub const RECORDED_CPU_CAPTION: NodeId = NodeId::new(584);
pub const RECORDED_CPU_GRAPH: NodeId = NodeId::new(585);
pub const RECORDED_CPU_FALLBACK: NodeId = NodeId::new(586);
pub const RECORDED_RESIDENT_HEADING: NodeId = NodeId::new(587);
pub const RECORDED_RESIDENT_GRAPH: NodeId = NodeId::new(588);
pub const RECORDED_RESIDENT_FALLBACK: NodeId = NodeId::new(589);
/// What is kept, for how long and where.
pub const RECORDED_NOTE: NodeId = NodeId::new(590);
const ENTRY_BASE: u64 = 591;
const NODES_PER_ENTRY: u64 = 7;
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
/// What holds each of the two graphs, which share the page's height: a graph
/// node takes no layout hint of its own (metrics-profile.md rule S2).
pub const RECORDED_CPU_BODY: NodeId = NodeId::new(629);
pub const RECORDED_RESIDENT_BODY: NodeId = NodeId::new(630);
/// The line of the second graph's title.
pub const RECORDED_RESIDENT_ROW: NodeId = NodeId::new(631);
/// The first and last node of this module's range, and how many it holds.
pub const FIRST_NODE: NodeId = RECORDED_EMPTY;
pub const LAST_NODE: NodeId = RECORDED_RESIDENT_ROW;
pub const NODE_COUNT: usize = (LAST_NODE.get() - FIRST_NODE.get() + 1) as usize;
const _: () = assert!(
    FIRST_NODE.get() == window::LAST_VISUAL_NODE.get() + 1
        && ENTRY_BASE + MAX_RECORDINGS as u64 * NODES_PER_ENTRY == HISTORY_HEADER.get()
        && LAST_NODE.get() < crate::actions::PANEL_RANGE_START
);

/// The four places of the recording control.
pub const RECORD_CONTROLS: [NodeId; 4] = [RECORD_BUTTON, MP_RECORD, CT_RECORD, CR_RECORD];

/// One entry of the page's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryIds {
    pub row: NodeId,
    pub text: NodeId,
    pub name: NodeId,
    /// `PID 4410 · running`.
    pub state: NodeId,
    /// The newest CPU share and resident memory, while it is recorded.
    pub figures: NodeId,
    pub stop: NodeId,
    pub remove: NodeId,
}

/// The entry of the recording in place `slot`.
pub const fn entry(slot: usize) -> EntryIds {
    let base = ENTRY_BASE + slot as u64 * NODES_PER_ENTRY;
    EntryIds {
        row: NodeId::new(base),
        text: NodeId::new(base + 1),
        name: NodeId::new(base + 2),
        state: NodeId::new(base + 3),
        figures: NodeId::new(base + 4),
        stop: NodeId::new(base + 5),
        remove: NodeId::new(base + 6),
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
        "{MAX_RECORDINGS} recordings are held, the most there can be: remove one on the Recorded \
         page to start another."
    )
}

pub const PAGE_DESCRIPTION: &str = "The processes you recorded: one entry each, and two graphs \
     with one line per recording on one time axis. Stopping or removing a recording never touches \
     its process.";
pub const EMPTY_TEXT: &str = "To record a process, select it and choose Start Recording above its \
     graphs, or right-click it in the list.";
pub const STOP_LABEL: &str = "Stop";
pub const STOP_DESCRIPTION: &str =
    "Stops this recording. What was recorded stays here. The process is not touched.";
pub const REMOVE_LABEL: &str = "Remove";
pub const REMOVE_DESCRIPTION: &str =
    "Removes this recording and its lines. The process is not touched.";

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

/// The line under the list and the graphs.
pub fn note(window_ms: u64) -> String {
    format!(
        "Keeps the last {} of up to {MAX_RECORDINGS} processes in srtop's memory. Nothing is \
         written to disk.",
        window_words(window_ms)
    )
}

/// The page's tab: its name, and how many recordings are held.
pub fn tab_title(held: usize) -> String {
    match held {
        0 => window::Page::Recorded.title().to_string(),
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

/// A recording's second line: which process, and whether it is recorded.
pub fn state_line(subject: &str, state: RecordedState, epoch_unix_ms: u64) -> String {
    let at = |offset: u64| format_clock(epoch_unix_ms.saturating_add(offset), 0);
    match state {
        RecordedState::Recording => format!("{subject} · running"),
        RecordedState::Stopped(offset) => format!("{subject} · stopped {} UTC", at(offset)),
        RecordedState::Ended(offset, _) => format!("{subject} · ended {} UTC", at(offset)),
    }
}

/// The PID part and the name of a history's subject (`PID 4410 · name`).
pub fn subject_parts(subject: &str) -> (&str, &str) {
    subject.split_once(" · ").unwrap_or((subject, subject))
}

/// The caption under the selected process's graphs. `ended` is when a process
/// that is not recorded ended.
pub fn caption(
    state: Option<RecordedState>,
    ended: Option<u64>,
    since_ms: u64,
    offer: &Offer,
    full: bool,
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
            None if full && offer.refusal.is_some() => format!(
                "Live: not recorded. {MAX_RECORDINGS} recordings are held: remove one to start \
                 another."
            ),
            None => "Live: not recorded.".to_string(),
        },
    }
}

/// A recording as the page's list states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryView {
    pub slot: usize,
    pub name: String,
    pub state: String,
    /// The newest figures; `None` once it is not recorded any more.
    pub figures: Option<String>,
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
        self.entries
            .iter()
            .filter(|entry| entry.figures.is_some())
            .count()
    }
}

/// The two figures of an entry: the values, or one word where both are gone.
pub fn figures(cpu: &str, resident: &str) -> String {
    if cpu == resident {
        cpu.to_string()
    } else {
        format!("{cpu} · {resident}")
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

/// The least width of the page's list, in points: a layout hint (§10).
const LIST_MIN_WIDTH: f64 = 268.0;
/// The least height of a graph, in points: two lines of its key, its scale
/// and a plot, twice in the height the process table keeps.
const GRAPH_MIN_HEIGHT: f64 = 88.0;
/// The graphs' `grow` beside the list's 1: the drawing's proportion.
const GRAPHS_SHARE: f64 = 4.0;

/// The operations that create the page's content under [`window::PAGE_RECORDED`]
/// and the control above the selected process's graphs; the two graphs and
/// their fallback tables are the dashboard's to create.
pub fn create_operations() -> Vec<Operation> {
    use srui_sdk::HorizontalAlignment::Fill;
    let node =
        |id: NodeId, kind: TypeRef, parent: NodeId, properties: Vec<(PropertyRef, Value)>| {
            Operation::create_node(id, kind, Some(parent), None, properties)
        };
    let label = |text: &str| (PropertyRef::LABEL, Value::from(text));
    let help = |text: &str| (PropertyRef::ACCESSIBLE_DESCRIPTION, Value::from(text));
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
    let mut operations = vec![
        text(RECORDED_EMPTY, page, EMPTY_TEXT, TextRole::Body),
        // It holds the page's height while there is nothing else on it.
        Operation::set_property(RECORDED_EMPTY, PropertyRef::GROW, 1.0),
        node(
            RECORDED_SPLIT,
            TypeRef::SPLIT,
            page,
            vec![
                label("Recordings and graphs"),
                help(
                    "The recordings on the left, their graphs on the right. Drag the divider to \
                     trade one for the other; its position stays on this computer.",
                ),
                (PropertyRef::SPLIT_AXIS, enum_value(SplitAxis::SideBySide)),
                grow(1.0),
                hidden(),
            ],
        ),
        node(
            RECORDED_LIST,
            TypeRef::SCROLL,
            RECORDED_SPLIT,
            vec![label("Recordings"), grow(1.0)],
        ),
        Column::op_set_minimum_size_for(RECORDED_LIST, Size::new(LIST_MIN_WIDTH, 0.0)),
        node(
            RECORDED_ENTRIES,
            TypeRef::COLUMN,
            RECORDED_LIST,
            vec![
                label("Recorded processes"),
                spacing(SpacingRole::Relaxed),
                fill(),
                (PropertyRef::PADDING_ROLE, enum_value(PaddingRole::Normal)),
            ],
        ),
        node(
            RECORDED_GRAPHS,
            TypeRef::COLUMN,
            RECORDED_SPLIT,
            vec![
                label("Graphs of the recordings"),
                spacing(SpacingRole::Tight),
                fill(),
                grow(GRAPHS_SHARE),
                // Plain lines without a frame, as in the inspector.
                (
                    PropertyRef::ROLE,
                    enum_value(srui_sdk::Importance::DeEmphasized),
                ),
                (PropertyRef::PADDING_ROLE, enum_value(PaddingRole::Normal)),
            ],
        ),
    ];
    // Each graph under the line of its title; the two share the height.
    for (body, row, heading, words) in [
        (
            RECORDED_CPU_BODY,
            RECORDED_CPU_ROW,
            RECORDED_CPU_HEADING,
            "CPU",
        ),
        (
            RECORDED_RESIDENT_BODY,
            RECORDED_RESIDENT_ROW,
            RECORDED_RESIDENT_HEADING,
            "Resident memory",
        ),
    ] {
        operations.push(node(
            row,
            TypeRef::ROW,
            RECORDED_GRAPHS,
            vec![spacing(SpacingRole::Tight)],
        ));
        operations.push(text(heading, row, words, TextRole::Body));
        operations.push(node(
            body,
            TypeRef::COLUMN,
            RECORDED_GRAPHS,
            vec![fill(), grow(1.0)],
        ));
        operations.push(Column::op_set_minimum_size_for(
            body,
            Size::new(0.0, GRAPH_MIN_HEIGHT),
        ));
    }
    operations.extend([
        text(
            RECORDED_CPU_CAPTION,
            RECORDED_CPU_ROW,
            "% of one CPU",
            TextRole::Caption,
        ),
        text(RECORDED_NOTE, page, "", TextRole::Caption),
    ]);
    for slot in 0..MAX_RECORDINGS {
        let ids = entry(slot);
        operations.push(node(
            ids.row,
            TypeRef::ROW,
            RECORDED_ENTRIES,
            vec![
                spacing(SpacingRole::Normal),
                (
                    PropertyRef::VERTICAL_ALIGNMENT,
                    enum_value(srui_sdk::VerticalAlignment::Center),
                ),
                hidden(),
            ],
        ));
        operations.push(node(
            ids.text,
            TypeRef::COLUMN,
            ids.row,
            vec![spacing(SpacingRole::None), fill(), grow(1.0)],
        ));
        operations.push(text(ids.name, ids.text, "", TextRole::Body));
        operations.push(text(ids.state, ids.text, "", TextRole::Caption));
        operations.push(text(ids.figures, ids.text, "", TextRole::Caption));
        for (button, words, described) in [
            (ids.stop, STOP_LABEL, STOP_DESCRIPTION),
            (ids.remove, REMOVE_LABEL, REMOVE_DESCRIPTION),
        ] {
            operations.push(node(
                button,
                TypeRef::BUTTON,
                ids.row,
                vec![label(words), help(described), hidden()],
            ));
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

/// Every property of this module's nodes that follows the recordings, with
/// its value now. Without a process history (`None`) the page has no tab and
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
        // A context menu opens before srtop knows its row: what its first
        // look says is of the row selected before, so it is never off for
        // that one's sake, and a choice that cannot be is refused in words.
        let of_its_row = [CT_RECORD, CR_RECORD].contains(&node);
        targets.push((
            node,
            PropertyRef::ENABLED,
            Value::Bool(of_its_row || view.offer.refusal.is_none()),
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
    targets.push(shown(RECORDED_SPLIT, held > 0));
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
        let Some(held) = held else {
            // A place nothing is in offers nothing, and keeps nothing of
            // the recording that was there.
            targets.push(shown(ids.stop, false));
            targets.push(shown(ids.remove, false));
            targets.push((ids.row, PropertyRef::LABEL, Value::from("")));
            for node in [ids.name, ids.state, ids.figures] {
                targets.push(text(node, ""));
            }
            continue;
        };
        targets.push((
            ids.row,
            PropertyRef::LABEL,
            Value::String(format!("{}, {}", held.name, held.state)),
        ));
        targets.push(text(ids.name, &held.name));
        targets.push(text(ids.state, &held.state));
        targets.push(text(
            ids.figures,
            held.figures.as_deref().unwrap_or_default(),
        ));
        targets.push(shown(ids.figures, held.figures.is_some()));
        targets.push(shown(ids.stop, held.figures.is_some()));
        targets.push(shown(ids.remove, held.figures.is_none()));
    }
    targets
}

/// The list's entries in the order the recordings were started, the free
/// places after them: what [`RECORDED_ENTRIES`]' children are.
pub fn entry_order(view: Option<&RecordedView>) -> Vec<NodeId> {
    let held: Vec<usize> = view.map_or_else(Vec::new, |view| {
        view.entries.iter().map(|entry| entry.slot).collect()
    });
    held.iter()
        .copied()
        .chain((0..MAX_RECORDINGS).filter(|slot| !held.contains(slot)))
        .map(|slot| entry(slot).row)
        .collect()
}
