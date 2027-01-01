//! Read-only Process Explorer shell using existing SRUI widgets and transactions
//! (design §§6–8, 12, 22, 29; PX-001/PX-002/PX-003/PX-004, PX-007 system
//! summary, PX-009 server-authoritative sorting, PX-010 filtering, PX-068
//! column chooser, PX-011 find-next/find-previous and jump to PID, PX-015
//! sampling interval, Pause view/Resume view and manual refresh, PX-016
//! keyboard shortcuts, PX-017 follow selected process, PX-018 parent/child
//! process tree, PX-019 threads, PX-020 tags, PX-021 last-observed records,
//! PX-069 saved views, §§6.3, 26–27; PX-070 meter layout, §§7.4, 10–12;
//! PX-054 host memory detail; PX-055 disk activity, §§6–8, 12, 22, 29;
//! PX-090 opt-in history of the watched processes, §§17–18, 20.4–20.5, 26;
//! PX-093 threshold observations, §§6–8, 12, 22, 29).
//! No process
//! is ever opened for control: the only client-input handlers are the sort
//! buttons', the filter input's, the column chooser buttons', the search
//! controls', the sampling controls', the follow toggle's, the view switch's,
//! the tree's selection and disclosure reports, the thread checkboxes', the
//! tag buttons', the saved views controls' and the meter layout buttons',
//! which reorder, filter, re-lay out, locate, freeze, re-sample, follow,
//! re-arrange, mark or save the presentation of the published rows or the
//! summary and touch no process. A
//! keyboard shortcut (design §§7.4, 7.6, 22.5; PX-016-G01's standard
//! `shortcut` property) sends the same event its control's click sends, or
//! only moves local focus; it adds no handler.

pub mod actions;
pub mod alerts;
pub mod alerts_view;
pub mod catalogue;
pub mod chrome;
pub mod command;
pub mod dashboard;
pub mod devtable;
pub mod diskio;
pub mod disks;
pub mod explain;
pub mod explain_view;
pub mod filter;
pub mod follow;
pub mod handle;
pub mod history;
pub mod history_compare;
pub mod history_view;
pub mod hostfixture;
pub mod hostmem;
pub mod inspector;
pub mod lastseen;
pub mod meters;
pub mod metric;
pub mod netio;
pub mod network;
pub mod on_demand;
pub mod owner;
pub mod panel_layout;
pub mod procfs;
mod projection;
pub mod question;
pub mod recorded;
pub mod refresh;
pub mod sampling;
pub mod saved_views;
pub mod search;
pub mod settings;
pub mod settings_file;
pub mod sort;
pub mod source;
pub mod summary;
pub mod support;
pub mod tags;
pub mod terminate;
pub mod threads;
pub mod tree;
pub mod window;

use refresh::CommandOf;
use srui_sdk::*;
use srui_sessiond::{Session, SessionError};

pub const SURFACE: NodeId = NodeId::new(1);
pub const COLUMN: NodeId = NodeId::new(2);
pub const HEADING: NodeId = NodeId::new(3);
pub const STATUS: NodeId = NodeId::new(4);
pub const TABLE: NodeId = NodeId::new(5);
/// The filter controls' row, between the system summary and the sort controls (PX-010).
pub const FILTER_ROW: NodeId = NodeId::new(25);
/// The native filter text field (PX-010).
pub const FILTER_INPUT: NodeId = NodeId::new(26);
/// The filter pending/committed status caption (PX-010).
pub const FILTER_STATUS: NodeId = NodeId::new(27);
pub const FILTER_LABEL: &str = "Filter processes";
pub const FILTER_PLACEHOLDER: &str = "Filter by name or command (| for OR)";
pub const FILTER_DESCRIPTION: &str =
    "Filters visible table rows on the server by process name or available command text. Separate OR terms with |.";
pub const UNCOLLECTED_FILTER_STATUS: &str = "Filter disabled: process collection not started";
pub const FILTER_NODE_COUNT: usize = 3;
/// The sort controls' row, between the system summary and the table (PX-009).
pub const SORT_ROW: NodeId = NodeId::new(20);
/// One sort button per catalogued column, in column order.
pub const SORT_PID: NodeId = NodeId::new(21);
pub const SORT_NAME: NodeId = NodeId::new(22);
pub const SORT_RESIDENT: NodeId = NodeId::new(23);
pub const SORT_CPU: NodeId = NodeId::new(24);
/// Every sort button with the column it orders, in column order (PX-009).
pub const SORT_BUTTONS: [(NodeId, catalogue::ProcessField); 4] = [
    (SORT_PID, catalogue::ProcessField::Pid),
    (SORT_NAME, catalogue::ProcessField::Name),
    (SORT_RESIDENT, catalogue::ProcessField::Resident),
    (SORT_CPU, catalogue::ProcessField::Cpu),
];
/// The column chooser's row, between the sort controls and the table (PX-068).
pub const COLUMN_CHOOSER_ROW: NodeId = NodeId::new(28);
/// Per catalogued column, in column order: one button that hides or shows it,
/// and two that move it one place earlier or later among the visible columns.
pub const COLUMN_TOGGLE_PID: NodeId = NodeId::new(29);
pub const COLUMN_EARLIER_PID: NodeId = NodeId::new(30);
pub const COLUMN_LATER_PID: NodeId = NodeId::new(31);
pub const COLUMN_TOGGLE_NAME: NodeId = NodeId::new(32);
pub const COLUMN_EARLIER_NAME: NodeId = NodeId::new(33);
pub const COLUMN_LATER_NAME: NodeId = NodeId::new(34);
pub const COLUMN_TOGGLE_RESIDENT: NodeId = NodeId::new(35);
pub const COLUMN_EARLIER_RESIDENT: NodeId = NodeId::new(36);
pub const COLUMN_LATER_RESIDENT: NodeId = NodeId::new(37);
pub const COLUMN_TOGGLE_CPU: NodeId = NodeId::new(38);
pub const COLUMN_EARLIER_CPU: NodeId = NodeId::new(39);
pub const COLUMN_LATER_CPU: NodeId = NodeId::new(40);
/// The button that restores the default columns (PX-068).
pub const COLUMNS_RESTORE: NodeId = NodeId::new(41);
/// The search controls' row, between the filter controls and the sort controls
/// (PX-011).
pub const SEARCH_ROW: NodeId = NodeId::new(42);
/// The native search text field: locates rows, hides none (PX-011).
pub const SEARCH_INPUT: NodeId = NodeId::new(43);
/// The buttons that move to the previous and the next match (PX-011).
pub const SEARCH_PREVIOUS: NodeId = NodeId::new(44);
pub const SEARCH_NEXT: NodeId = NodeId::new(45);
/// The native PID text field and the button that resolves it (PX-011).
pub const PID_INPUT: NodeId = NodeId::new(46);
pub const PID_GO: NodeId = NodeId::new(47);
/// The search status line: matches, current match and every explanation
/// (PX-011).
pub const SEARCH_STATUS: NodeId = NodeId::new(48);
pub const SEARCH_LABEL: &str = "Find processes";
pub const SEARCH_PLACEHOLDER: &str = "Find by name or command (| for OR); rows stay visible";
pub const SEARCH_DESCRIPTION: &str =
    "Locates matching rows on the server without hiding any row. A new search, Previous match and Next match select the match in the process table and scroll it into view.";
pub const SEARCH_PREVIOUS_LABEL: &str = "Previous match";
pub const SEARCH_NEXT_LABEL: &str = "Next match";
pub const PID_LABEL: &str = "PID to find";
pub const PID_PLACEHOLDER: &str = "PID";
pub const PID_DESCRIPTION: &str =
    "Digits only. Go to PID selects and scrolls to the shown row the latest scan confirmed with this PID; a row kept from an earlier scan, a hidden row or a missing PID is explained on the search status instead.";
pub const PID_GO_LABEL: &str = "Go to PID";
pub const SEARCH_NODE_COUNT: usize = 7;
/// The user filter and PID set (PX-012): a Row holding two buttons, two text
/// fields and one status line, between the filter row and the search row.
pub const OWNER_ROW: NodeId = NodeId::new(49);
pub const OWNER_MINE: NodeId = NodeId::new(50);
pub const OWNER_ALL: NodeId = NodeId::new(51);
pub const OWNER_INPUT: NodeId = NodeId::new(52);
pub const PID_SET_INPUT: NodeId = NodeId::new(53);
pub const OWNER_STATUS: NodeId = NodeId::new(54);
pub const OWNER_MINE_LABEL: &str = "Only my processes";
pub const OWNER_ALL_LABEL: &str = "All visible users";
pub const OWNER_LABEL: &str = "User";
pub const OWNER_PLACEHOLDER: &str = "UID or account name";
pub const OWNER_DESCRIPTION: &str =
    "Shows only processes owned by this UID, or by every UID whose account name is exactly this; empty shows every user visible to this daemon's account. A row is shown only when the user filter, the PID set and the text filter all keep it.";
pub const PID_SET_LABEL: &str = "PID set";
pub const PID_SET_PLACEHOLDER: &str = "PIDs, separated by commas or spaces";
pub const PID_SET_DESCRIPTION: &str =
    "Shows only processes with one of these PIDs, at most 64; empty shows every PID. A PID no visible process has is named on the user filter status.";
pub const OWNER_NODE_COUNT: usize = 6;
/// The selected-process inspector (PX-013): a Column under the table holding
/// four status lines — what is selected and whether its details are loaded,
/// its name, PID and owner, its state, parent and start time, and its current
/// CPU share and resident memory.
pub const INSPECTOR: NodeId = NodeId::new(55);
pub const INSPECTOR_STATUS: NodeId = NodeId::new(56);
pub const INSPECTOR_PROCESS: NodeId = NodeId::new(57);
pub const INSPECTOR_DETAILS: NodeId = NodeId::new(58);
pub const INSPECTOR_METRICS: NodeId = NodeId::new(59);
/// The selected process's command line, executable and working directory
/// (PX-014): one standard read-only `RichText`, selectable and copyable with
/// the platform's own text behavior, under the four lines.
pub const INSPECTOR_COMMAND: NodeId = NodeId::new(60);
pub const INSPECTOR_DESCRIPTION: &str =
    "Describes the process selected in the table: the server resolves the selected row, reads its state, parent and start time, and shows its current CPU share and resident memory.";
pub const INSPECTOR_COMMAND_LABEL: &str = "Command line and executable";
pub const INSPECTOR_COMMAND_DESCRIPTION: &str =
    "The selected process's arguments, one per line, then its executable and working directory, as the server reads them. Text only: nothing here is run, opened or resolved on this computer.";
pub const INSPECTOR_NODE_COUNT: usize = 6;
/// The selected process's recorded history (PX-090): one status `Text` under
/// the metrics line, which names this instance's recording — its identifier,
/// start and window — and what was recorded for the target, or that the
/// history is off ([`history::OFF_LINE`]). It has no handler and no event:
/// watching a process authorizes nothing. Numbered after the network activity
/// section, below the action panels' range.
pub const INSPECTOR_HISTORY: NodeId = NodeId::new(149);
pub const INSPECTOR_HISTORY_NODE_COUNT: usize = 1;
/// The sampling controls (PX-015): a Row under the system summary holding the
/// Pause view/Resume view and Refresh now buttons, the interval field with its
/// Apply interval button, and the sampling status, which states whether the
/// view is live or paused, since when, at which revision, and whether
/// collection continues.
pub const SAMPLING_ROW: NodeId = NodeId::new(61);
pub const SAMPLING_PAUSE: NodeId = NodeId::new(62);
pub const SAMPLING_REFRESH: NodeId = NodeId::new(63);
pub const INTERVAL_INPUT: NodeId = NodeId::new(64);
pub const INTERVAL_APPLY: NodeId = NodeId::new(65);
pub const SAMPLING_STATUS: NodeId = NodeId::new(66);
pub const SAMPLING_NODE_COUNT: usize = 6;
/// The follow controls (PX-017): a Row between the column chooser and the
/// table holding the "Follow selected process" checkbox `Toggle` and its
/// status line, which says whom follow is on, or why it is off.
pub const FOLLOW_ROW: NodeId = NodeId::new(67);
pub const FOLLOW_TOGGLE: NodeId = NodeId::new(68);
pub const FOLLOW_STATUS: NodeId = NodeId::new(69);
pub const FOLLOW_NODE_COUNT: usize = 3;
/// The view switch (PX-018): a Row between the follow controls and the
/// collections holding the "Show process tree" checkbox `Toggle` and the view
/// status, which says which collection shows the processes and, in the tree,
/// how many have no shown parent.
pub const VIEW_ROW: NodeId = NodeId::new(70);
pub const VIEW_TOGGLE: NodeId = NodeId::new(71);
pub const VIEW_STATUS: NodeId = NodeId::new(72);
/// The process tree (PX-018): a standard `Tree` over [`TREE_MODEL`], under
/// the table and collapsed out of the layout while the table is shown. Its
/// headings are the table's and a parent column, set when the shell is
/// created, so the generic client mounts it with its columns.
pub const TREE: NodeId = NodeId::new(73);
pub const VIEW_NODE_COUNT: usize = 4;
/// The thread controls (PX-019): a Row between the view switch and the
/// collections holding the "Show user threads" and "Show kernel threads"
/// checkbox `Toggle`s and the threads status, which says what each shows, how
/// many threads there are, and every way they could not be read.
pub const THREADS_ROW: NodeId = NodeId::new(74);
pub const USER_THREADS_TOGGLE: NodeId = NodeId::new(75);
pub const KERNEL_THREADS_TOGGLE: NodeId = NodeId::new(76);
pub const THREADS_STATUS: NodeId = NodeId::new(77);
pub const THREADS_NODE_COUNT: usize = 4;
/// The tag controls (PX-020): a Row between the thread controls and the
/// collections holding the "Tag or untag selected", "Tag selected and
/// descendants" and "Clear tags" buttons and the tags status, which counts
/// the tagged processes, says how many the filters hide, and names the
/// historical tags of tagged processes that left the collection (PX-021).
pub const TAGS_ROW: NodeId = NodeId::new(78);
pub const TAG_TOGGLE: NodeId = NodeId::new(79);
pub const TAG_DESCENDANTS: NodeId = NodeId::new(80);
pub const TAGS_CLEAR: NodeId = NodeId::new(81);
pub const TAGS_STATUS: NodeId = NodeId::new(82);
pub const TAGS_NODE_COUNT: usize = 5;
/// The action controls (PX-028, PX-030): a Row under the inspector holding
/// the prepare button ("Prepare dry run: terminate selected", or
/// "Terminate…" with `--actions terminate`), Cancel and the actions status.
/// Created only when an instance is started with `--actions`
/// ([`install_actions`]), so they are not part of the shell; the row ceiling
/// charges their reserve whether they exist or not. A prepared intent's
/// confirmation panel takes fresh node IDs of its own
/// ([`actions::PanelIds`]). Node 85 was PX-028's generic Confirm, which a
/// panel's own Confirm replaced in PX-030; it is never created. In the
/// dashboard's window Prepare is the Terminate sheet's Ask Again and the
/// status is not shown (PX-073-G21).
pub const ACTIONS_ROW: NodeId = NodeId::new(83);
pub const ACTION_PREPARE: NodeId = NodeId::new(84);
pub const ACTION_CANCEL: NodeId = NodeId::new(86);
/// What the server did with the latest request: refused, requested (the OS
/// accepted the signal), failed, and so on.
pub const ACTIONS_STATUS: NodeId = NodeId::new(87);
/// What was observed of the process after a sent request (PX-031), kept
/// apart from [`ACTIONS_STATUS`]: a signal requested is not a process
/// exited. In the dashboard's window the line under the process inspector's
/// Tag and Terminate….
pub const ACTIONS_OBSERVED: NodeId = NodeId::new(88);
/// The saved views' switcher and controls (PX-069): a Row under the shell's
/// column holding one Button per view slot, the view name field, the Save as
/// new view, Rename active view, Delete active view and Restore default
/// views buttons, and the views status. Created only when an instance has a
/// settings store ([`install_saved_views`]), so they are not part of the
/// shell; the row ceiling charges their reserve whether they exist or not.
pub const SAVED_VIEWS_ROW: NodeId = NodeId::new(89);
pub const SAVED_VIEW_SLOT_1: NodeId = NodeId::new(90);
pub const SAVED_VIEW_SLOT_2: NodeId = NodeId::new(91);
pub const SAVED_VIEW_SLOT_3: NodeId = NodeId::new(92);
pub const SAVED_VIEW_SLOT_4: NodeId = NodeId::new(93);
pub const SAVED_VIEW_SLOT_5: NodeId = NodeId::new(94);
pub const SAVED_VIEW_SLOT_6: NodeId = NodeId::new(95);
pub const SAVED_VIEW_SLOT_7: NodeId = NodeId::new(96);
pub const SAVED_VIEW_SLOT_8: NodeId = NodeId::new(97);
/// Every view slot's button, in switcher order (PX-069).
pub const SAVED_VIEW_SLOTS: [NodeId; settings::MAX_VIEWS] = [
    SAVED_VIEW_SLOT_1,
    SAVED_VIEW_SLOT_2,
    SAVED_VIEW_SLOT_3,
    SAVED_VIEW_SLOT_4,
    SAVED_VIEW_SLOT_5,
    SAVED_VIEW_SLOT_6,
    SAVED_VIEW_SLOT_7,
    SAVED_VIEW_SLOT_8,
];
pub const SAVED_VIEW_NAME_INPUT: NodeId = NodeId::new(98);
pub const SAVED_VIEW_CREATE: NodeId = NodeId::new(99);
pub const SAVED_VIEW_RENAME: NodeId = NodeId::new(100);
pub const SAVED_VIEW_DELETE: NodeId = NodeId::new(101);
pub const SAVED_VIEWS_RESTORE: NodeId = NodeId::new(102);
pub const SAVED_VIEWS_STATUS: NodeId = NodeId::new(103);
/// The nodes the saved views' controls take (PX-069): the row, the slots,
/// the name field, the four buttons and the status, numbered consecutively
/// from [`SAVED_VIEWS_ROW`] to [`SAVED_VIEWS_STATUS`], all below the action
/// panels' range.
pub const SAVED_VIEWS_NODE_COUNT: usize = 1 + SAVED_VIEW_SLOTS.len() + 1 + 4 + 1;
const _: () = assert!(
    SAVED_VIEWS_STATUS.get() - SAVED_VIEWS_ROW.get() + 1 == SAVED_VIEWS_NODE_COUNT as u64
        && SAVED_VIEWS_ROW.get() == ACTIONS_OBSERVED.get() + 1
        && SAVED_VIEWS_STATUS.get() < actions::PANEL_RANGE_START
);
/// The meter layout controls (PX-070): a Row under the system summary holding,
/// per meter, Hide/Show, Move earlier and Move later buttons and, for CPU,
/// memory and swap, a bar/text button; then Hide/Show meters, Restore
/// default meters and the layout status. The summary's own group nodes are
/// [`summary::METER_GROUPS`], [`summary::METER_GROUP_1`] and
/// [`summary::METER_GROUP_2`], with [`summary::METER_HIDDEN`] (104–107).
pub const METER_CONTROLS_ROW: NodeId = NodeId::new(108);
pub const METER_TOGGLE_CPU: NodeId = NodeId::new(109);
pub const METER_EARLIER_CPU: NodeId = NodeId::new(110);
pub const METER_LATER_CPU: NodeId = NodeId::new(111);
pub const METER_MODE_CPU: NodeId = NodeId::new(112);
pub const METER_TOGGLE_MEMORY: NodeId = NodeId::new(113);
pub const METER_EARLIER_MEMORY: NodeId = NodeId::new(114);
pub const METER_LATER_MEMORY: NodeId = NodeId::new(115);
pub const METER_MODE_MEMORY: NodeId = NodeId::new(116);
pub const METER_TOGGLE_SWAP: NodeId = NodeId::new(117);
pub const METER_EARLIER_SWAP: NodeId = NodeId::new(118);
pub const METER_LATER_SWAP: NodeId = NodeId::new(119);
pub const METER_MODE_SWAP: NodeId = NodeId::new(120);
pub const METER_TOGGLE_LOAD: NodeId = NodeId::new(121);
pub const METER_EARLIER_LOAD: NodeId = NodeId::new(122);
pub const METER_LATER_LOAD: NodeId = NodeId::new(123);
pub const METER_TOGGLE_UPTIME: NodeId = NodeId::new(124);
pub const METER_EARLIER_UPTIME: NodeId = NodeId::new(125);
pub const METER_LATER_UPTIME: NodeId = NodeId::new(126);
pub const METER_TOGGLE_PROCESSES: NodeId = NodeId::new(127);
pub const METER_EARLIER_PROCESSES: NodeId = NodeId::new(128);
pub const METER_LATER_PROCESSES: NodeId = NodeId::new(129);
pub const METERS_HEADER: NodeId = NodeId::new(130);
pub const METERS_RESTORE: NodeId = NodeId::new(131);
pub const METERS_STATUS: NodeId = NodeId::new(132);
/// The meter layout controls' nodes (PX-070): the row, the buttons and the
/// status, numbered consecutively from [`METER_CONTROLS_ROW`].
pub const METER_CONTROLS_NODE_COUNT: usize = 1 + meters::METER_BUTTONS.len() + 1;
const _: () = assert!(
    METERS_STATUS.get() - METER_CONTROLS_ROW.get() + 1 == METER_CONTROLS_NODE_COUNT as u64
        && METER_CONTROLS_ROW.get() == summary::METER_HIDDEN.get() + 1
        && summary::METER_GROUPS.get() == SAVED_VIEWS_STATUS.get() + 1
        && METERS_STATUS.get() < actions::PANEL_RANGE_START
);
/// The shell's nodes numbered from 1 without a gap: everything up to the tag
/// controls (PX-020). The meter groups and controls (PX-070) and the memory
/// detail (PX-054) are numbered after the action and saved views nodes, so
/// [`SHELL_NODE_COUNT`] is this plus [`SHELL_METER_NODE_COUNT`] plus
/// [`summary::MEMORY_DETAIL_NODE_COUNT`].
pub const SHELL_CONTIGUOUS_NODE_COUNT: usize = SHELL_NODE_COUNT
    - SHELL_METER_NODE_COUNT
    - summary::MEMORY_DETAIL_NODE_COUNT
    - disks::NODE_COUNT
    - network::NODE_COUNT
    - INSPECTOR_HISTORY_NODE_COUNT;
// The memory detail (PX-054) is numbered right after the meter layout
// controls, 133 to 138, below the action panels' range.
const _: () = assert!(
    summary::MEMORY_DETAIL.get() == METERS_STATUS.get() + 1
        && summary::MEMORY_DETAIL_HUGE_PAGES.get() < actions::PANEL_RANGE_START
);
// The disk activity section (PX-055) is numbered right after the memory
// detail, 139 to 143, below the action panels' range.
const _: () = assert!(
    disks::DISKS.get() == summary::MEMORY_DETAIL_HUGE_PAGES.get() + 1
        && disks::DISK_TABLE.get() < actions::PANEL_RANGE_START
);
// The network activity section (PX-056) is numbered right after the disk
// activity section, 144 to 148, below the action panels' range.
const _: () = assert!(
    network::NETWORK.get() == disks::DISK_TABLE.get() + 1
        && network::NETWORK_TABLE.get() < actions::PANEL_RANGE_START
);
// The inspector's history line (PX-090) is numbered right after the network
// activity section, 149, below the action panels' range.
const _: () = assert!(
    INSPECTOR_HISTORY.get() == network::NETWORK_TABLE.get() + 1
        && INSPECTOR_HISTORY.get() < actions::PANEL_RANGE_START
);
/// The shell's meter nodes (PX-070), 104 to 132: the row of groups, the two
/// group columns and the hidden meters' container of the summary, and the
/// meter layout controls.
pub const SHELL_METER_NODE_COUNT: usize = 4 + METER_CONTROLS_NODE_COUNT;
/// Every shell node ID, in ascending order (PX-070): 1 to
/// [`SHELL_CONTIGUOUS_NODE_COUNT`], then [`summary::METER_GROUPS`] to
/// [`METERS_STATUS`], then the memory detail's (PX-054), the disk activity
/// section's (PX-055), the network activity section's (PX-056) and the
/// inspector's history line (PX-090), which follow them without a gap, to
/// [`INSPECTOR_HISTORY`].
pub fn shell_node_ids() -> impl Iterator<Item = NodeId> {
    (1..=SHELL_CONTIGUOUS_NODE_COUNT as u64)
        .chain(summary::METER_GROUPS.get()..=INSPECTOR_HISTORY.get())
        .map(NodeId::new)
}
pub const VIEW_LABEL: &str = "Show process tree";
pub const VIEW_DESCRIPTION: &str =
    "When on, the same processes are shown as a tree under their parents instead of the table. The server resolves each parent from the latest scan and never guesses one: a process whose parent is not in the scan, unreadable, a newer process reusing its PID, hidden by the filters, or caught in a cycle is shown at the top, and its Parent column says why. Expanding and collapsing are local; sorting orders each parent's children. The selection and follow carry over.";
/// The process tree's model (PX-018): empty while the table is shown.
pub const TREE_MODEL: ModelId = ModelId::new(2);
/// The shortcut that moves local focus to the shown collection (PX-016,
/// PX-018): held by the table or the tree, whichever is shown, never both.
pub const LIST_SHORTCUT: &str = "primary+l";

/// The keyboard shortcuts (PX-016), in the shell's reading order: the
/// standard `shortcut` property (31, PX-016-G01) on existing controls, in its
/// platform-neutral grammar, where `primary` is Command on macOS.
///
/// - A button's shortcut is the click: the client sends the same `ACTIVATE`
///   through the same target and action, so a disabled button's shortcut does
///   nothing and event validation refuses a forged one (§7.4). The follow
///   toggle's (PX-017) is its click too: the client flips it and sends the
///   same `VALUE_CHANGED`.
/// - A text field's, the table's and the command line's shortcut only moves
///   local focus and sends nothing (§22.5). Native table movement, paging,
///   scrolling and text selection stay the client's own.
/// - Every key carries `primary`, so no shortcut competes with typing or an
///   input method, and none is in a client's reserved table (copy, paste,
///   select all, undo, quit, close, hide, minimize).
///
/// The sort shortcuts follow the sort buttons, which keep their order when
/// the column chooser moves a column: Command-1 is always PID. The two
/// resets are the existing "All visible users" and "Restore default columns"
/// buttons; a text filter resets by deleting its text, which its focus
/// shortcut selects whole. No node, handler or event is added. The view
/// switch's (PX-018)
/// is its click, like the follow toggle's; the list-focus shortcut moves to
/// the tree while the tree is shown. The two tag buttons' (PX-020) are their
/// clicks; "Clear tags" has none, so clearing every tag takes a deliberate
/// click.
pub const KEYBOARD_SHORTCUTS: [(NodeId, &str); 18] = [
    (SAMPLING_PAUSE, "primary+alt+p"),
    (SAMPLING_REFRESH, "primary+r"),
    (FILTER_INPUT, "primary+alt+f"),
    (OWNER_ALL, "primary+alt+u"),
    (SEARCH_INPUT, "primary+f"),
    (SEARCH_PREVIOUS, "primary+shift+g"),
    (SEARCH_NEXT, "primary+g"),
    (SORT_PID, "primary+1"),
    (SORT_NAME, "primary+2"),
    (SORT_RESIDENT, "primary+3"),
    (SORT_CPU, "primary+4"),
    (COLUMNS_RESTORE, "primary+alt+r"),
    (FOLLOW_TOGGLE, "primary+shift+f"),
    (VIEW_TOGGLE, "primary+t"),
    (TAG_TOGGLE, "primary+shift+t"),
    (TAG_DESCENDANTS, "primary+shift+d"),
    (TABLE, LIST_SHORTCUT),
    (INSPECTOR_COMMAND, "primary+i"),
];

/// What one column chooser button does (PX-068). Each is resolved against the
/// layout the server holds when the click is applied, never against anything
/// the client supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnAction {
    /// Hide the column when it is shown, show it when it is hidden.
    Toggle(catalogue::ProcessField),
    /// Swap the column with the visible column before it.
    Earlier(catalogue::ProcessField),
    /// Swap the column with the visible column after it.
    Later(catalogue::ProcessField),
    /// Bring back the catalogued default layout.
    RestoreDefaults,
}

impl ColumnAction {
    /// The layout this action turns `layout` into.
    pub fn apply(self, layout: &catalogue::ColumnLayout) -> catalogue::ColumnLayout {
        match self {
            Self::Toggle(field) if layout.shows(field) => layout.hiding(field),
            Self::Toggle(field) => layout.showing(field),
            Self::Earlier(field) => layout.moving_earlier(field),
            Self::Later(field) => layout.moving_later(field),
            Self::RestoreDefaults => catalogue::ColumnLayout::default(),
        }
    }

    /// The button's label under `layout`: what a click would do, naming the
    /// column by its short name.
    pub fn label(self, layout: &catalogue::ColumnLayout) -> String {
        match self {
            Self::Toggle(field) if layout.shows(field) => {
                format!("Hide {} column", field.button_name())
            }
            Self::Toggle(field) => format!("Show {} column", field.button_name()),
            Self::Earlier(field) => format!("Move {} column left", field.button_name()),
            Self::Later(field) => format!("Move {} column right", field.button_name()),
            Self::RestoreDefaults => "Restore default columns".to_string(),
        }
    }

    /// Whether a click would change `layout`: a control that cannot is
    /// disabled, so event validation refuses it (§7.4).
    pub fn enabled(self, layout: &catalogue::ColumnLayout) -> bool {
        match self {
            Self::Toggle(field) => !layout.shows(field) || layout.can_hide(field),
            Self::Earlier(field) => layout.can_move_earlier(field),
            Self::Later(field) => layout.can_move_later(field),
            Self::RestoreDefaults => !layout.is_default(),
        }
    }
}

/// Every column chooser button with what it does, in published order (PX-068).
pub const COLUMN_CHOOSER_BUTTONS: [(NodeId, ColumnAction); 13] = {
    use catalogue::ProcessField::*;
    use ColumnAction::*;
    [
        (COLUMN_TOGGLE_PID, Toggle(Pid)),
        (COLUMN_EARLIER_PID, Earlier(Pid)),
        (COLUMN_LATER_PID, Later(Pid)),
        (COLUMN_TOGGLE_NAME, Toggle(Name)),
        (COLUMN_EARLIER_NAME, Earlier(Name)),
        (COLUMN_LATER_NAME, Later(Name)),
        (COLUMN_TOGGLE_RESIDENT, Toggle(Resident)),
        (COLUMN_EARLIER_RESIDENT, Earlier(Resident)),
        (COLUMN_LATER_RESIDENT, Later(Resident)),
        (COLUMN_TOGGLE_CPU, Toggle(Cpu)),
        (COLUMN_EARLIER_CPU, Earlier(Cpu)),
        (COLUMN_LATER_CPU, Later(Cpu)),
        (COLUMNS_RESTORE, RestoreDefaults),
    ]
};
pub const COLUMN_CHOOSER_NODE_COUNT: usize = 1 + COLUMN_CHOOSER_BUTTONS.len();

pub const MODEL: ModelId = ModelId::new(1);
pub const TITLE: &str = "Process Explorer";
pub const FIXTURE_TITLE: &str = "Process Explorer — title fixture";
pub const STATUS_TEXT: &str = "Read-only · Process collection not started";
/// Every node of the shell: the five above, the fourteen of the system summary
/// (PX-007), which sits between the status line and the filter controls, the three
/// of the filter bar (PX-010), the sort row with its four buttons (PX-009),
/// the column chooser's row with its buttons (PX-068), the seven search
/// controls (PX-011), the six user-filter controls (PX-012), the six of
/// the inspector (PX-013, PX-014), the six sampling controls (PX-015) and the
/// three follow controls (PX-017), the view switch and tree (PX-018), the
/// four thread controls (PX-019) and the five tag controls (PX-020), and the
/// meter layout controls (PX-070), the six of the memory detail (PX-054),
/// the five of the disk activity section (PX-055), the five of the
/// network activity section (PX-056) and the inspector's history line
/// (PX-090). Rows are model items, never nodes.
/// The summary's count is the default meter layout's, which shows every
/// meter.
pub const SHELL_NODE_COUNT: usize = 5
    + summary::NODE_COUNT
    + summary::MEMORY_DETAIL_NODE_COUNT
    + disks::NODE_COUNT
    + network::NODE_COUNT
    + METER_CONTROLS_NODE_COUNT
    + SAMPLING_NODE_COUNT
    + FILTER_NODE_COUNT
    + 1
    + SORT_BUTTONS.len()
    + COLUMN_CHOOSER_NODE_COUNT
    + SEARCH_NODE_COUNT
    + OWNER_NODE_COUNT
    + INSPECTOR_NODE_COUNT
    + INSPECTOR_HISTORY_NODE_COUNT
    + FOLLOW_NODE_COUNT
    + VIEW_NODE_COUNT
    + THREADS_NODE_COUNT
    + TAGS_NODE_COUNT;

/// The sort button that orders `field`.
pub fn sort_button_of(field: catalogue::ProcessField) -> NodeId {
    match field {
        catalogue::ProcessField::Pid => SORT_PID,
        catalogue::ProcessField::Name => SORT_NAME,
        catalogue::ProcessField::Resident => SORT_RESIDENT,
        catalogue::ProcessField::Cpu => SORT_CPU,
    }
}

/// Installs the four sort buttons' `ACTIVATE` handlers (§7.6, PX-009).
///
/// A click is applied before the event is acknowledged: the handler reorders
/// `view` and publishes the result, so the acknowledgement's revision already
/// holds the new order (§18.2). Clicks are applied one at a time, in the order
/// the session dispatches them, each against the order the previous one left,
/// and the refresh loop publishes every later sample in that order. Nothing
/// here reads a PID, a row or any argument the client supplied: the column is
/// the button's, fixed when the handler is installed. These are the only
/// client-input handlers srtop installs.
pub fn install_sort_handlers(session: &Session, view: &refresh::SharedView) {
    let pid = std::sync::Arc::clone(view);
    session.on(SORT_PID, ACTIVATE, move |session, _| {
        sort_clicked(&pid, session, catalogue::ProcessField::Pid);
    });
    let name = std::sync::Arc::clone(view);
    session.on(SORT_NAME, ACTIVATE, move |session, _| {
        sort_clicked(&name, session, catalogue::ProcessField::Name);
    });
    let resident = std::sync::Arc::clone(view);
    session.on(SORT_RESIDENT, ACTIVATE, move |session, _| {
        sort_clicked(&resident, session, catalogue::ProcessField::Resident);
    });
    let cpu = std::sync::Arc::clone(view);
    session.on(SORT_CPU, ACTIVATE, move |session, _| {
        sort_clicked(&cpu, session, catalogue::ProcessField::Cpu);
    });
}

/// Installs the column chooser buttons' `ACTIVATE` handlers (§7.6, PX-068).
///
/// Like a sort click, a chooser click is applied before the event is
/// acknowledged, so the acknowledgement's revision already holds the new
/// headings and cells. The action is the button's, fixed here; nothing the
/// client sent is read, no process is touched, and the rows keep their item
/// IDs, order and active sort.
pub fn install_column_handlers(session: &Session, view: &refresh::SharedView) {
    use catalogue::ProcessField::*;
    use ColumnAction::*;
    let handler = |action: ColumnAction| {
        let view = std::sync::Arc::clone(view);
        move |session: &Session, _: &srui_protocol::Event| column_clicked(&view, session, action)
    };
    session.on(COLUMN_TOGGLE_PID, ACTIVATE, handler(Toggle(Pid)));
    session.on(COLUMN_EARLIER_PID, ACTIVATE, handler(Earlier(Pid)));
    session.on(COLUMN_LATER_PID, ACTIVATE, handler(Later(Pid)));
    session.on(COLUMN_TOGGLE_NAME, ACTIVATE, handler(Toggle(Name)));
    session.on(COLUMN_EARLIER_NAME, ACTIVATE, handler(Earlier(Name)));
    session.on(COLUMN_LATER_NAME, ACTIVATE, handler(Later(Name)));
    session.on(COLUMN_TOGGLE_RESIDENT, ACTIVATE, handler(Toggle(Resident)));
    session.on(
        COLUMN_EARLIER_RESIDENT,
        ACTIVATE,
        handler(Earlier(Resident)),
    );
    session.on(COLUMN_LATER_RESIDENT, ACTIVATE, handler(Later(Resident)));
    session.on(COLUMN_TOGGLE_CPU, ACTIVATE, handler(Toggle(Cpu)));
    session.on(COLUMN_EARLIER_CPU, ACTIVATE, handler(Earlier(Cpu)));
    session.on(COLUMN_LATER_CPU, ACTIVATE, handler(Later(Cpu)));
    session.on(COLUMNS_RESTORE, ACTIVATE, handler(RestoreDefaults));
}

/// Installs the meter layout buttons' `ACTIVATE` handlers (§7.6, PX-070).
///
/// A click is applied before the event is acknowledged, so the
/// acknowledgement's revision already holds the new layout. The action is
/// the button's, fixed here; nothing the client sent is read, and no row or
/// process is touched: only the summary's structure and the controls change.
pub fn install_meter_handlers(session: &Session, view: &refresh::SharedView) {
    use meters::Meter::*;
    use meters::MeterAction::*;
    let handler = |action: meters::MeterAction| {
        let view = std::sync::Arc::clone(view);
        move |session: &Session, _: &srui_protocol::Event| meter_clicked(&view, session, action)
    };
    session.on(METER_TOGGLE_CPU, ACTIVATE, handler(Toggle(Cpu)));
    session.on(METER_EARLIER_CPU, ACTIVATE, handler(Earlier(Cpu)));
    session.on(METER_LATER_CPU, ACTIVATE, handler(Later(Cpu)));
    session.on(METER_MODE_CPU, ACTIVATE, handler(Presentation(Cpu)));
    session.on(METER_TOGGLE_MEMORY, ACTIVATE, handler(Toggle(Memory)));
    session.on(METER_EARLIER_MEMORY, ACTIVATE, handler(Earlier(Memory)));
    session.on(METER_LATER_MEMORY, ACTIVATE, handler(Later(Memory)));
    session.on(METER_MODE_MEMORY, ACTIVATE, handler(Presentation(Memory)));
    session.on(METER_TOGGLE_SWAP, ACTIVATE, handler(Toggle(Swap)));
    session.on(METER_EARLIER_SWAP, ACTIVATE, handler(Earlier(Swap)));
    session.on(METER_LATER_SWAP, ACTIVATE, handler(Later(Swap)));
    session.on(METER_MODE_SWAP, ACTIVATE, handler(Presentation(Swap)));
    session.on(METER_TOGGLE_LOAD, ACTIVATE, handler(Toggle(Load)));
    session.on(METER_EARLIER_LOAD, ACTIVATE, handler(Earlier(Load)));
    session.on(METER_LATER_LOAD, ACTIVATE, handler(Later(Load)));
    session.on(METER_TOGGLE_UPTIME, ACTIVATE, handler(Toggle(Uptime)));
    session.on(METER_EARLIER_UPTIME, ACTIVATE, handler(Earlier(Uptime)));
    session.on(METER_LATER_UPTIME, ACTIVATE, handler(Later(Uptime)));
    session.on(METER_TOGGLE_PROCESSES, ACTIVATE, handler(Toggle(Processes)));
    session.on(
        METER_EARLIER_PROCESSES,
        ACTIVATE,
        handler(Earlier(Processes)),
    );
    session.on(METER_LATER_PROCESSES, ACTIVATE, handler(Later(Processes)));
    session.on(METERS_HEADER, ACTIVATE, handler(Header));
    session.on(METERS_RESTORE, ACTIVATE, handler(RestoreDefaults));
}

/// Installs the host dashboard, its window (PX-073-G16) and its drill-down
/// (PX-073-G01), and the `ACTIVATE` handlers of the panel layout buttons and
/// of the window's own controls.
///
/// Registers the metrics profile and its commit validator before writing any
/// profile content, so call it before the socket is served (§15,
/// PX-072-G01), after the process history is turned on (if it is) and before
/// the saved views and action controls, which it places on the temporary
/// Commands page and in the inspector. A click names only its control, fixed
/// here; nothing the client sent is read but a tab report's page and the
/// filter-bar toggle's boolean, and no row, selection, filter or process is
/// touched.
pub fn install_dashboard(
    session: &Session,
    view: &refresh::SharedView,
) -> Result<(), SessionError> {
    use chrome::Sheet;
    use dashboard::{
        Panel, WindowChange, PANELS_RESTORE, PANEL_EARLIER_CPU, PANEL_EARLIER_DISK,
        PANEL_EARLIER_MEMORY, PANEL_EARLIER_NETWORK, PANEL_LATER_CPU, PANEL_LATER_DISK,
        PANEL_LATER_MEMORY, PANEL_LATER_NETWORK, PANEL_VISIBILITY_CPU, PANEL_VISIBILITY_DISK,
        PANEL_VISIBILITY_MEMORY, PANEL_VISIBILITY_NETWORK,
    };
    use disks::DISK_TABLE;
    use network::NETWORK_TABLE;
    use panel_layout::PanelAction::{self, Earlier, Later, RestoreDefaults};
    use window::{
        ABOUT_DONE_CPU, ABOUT_DONE_DISK, ABOUT_DONE_MEMORY, ABOUT_DONE_NETWORK, CARD_INFO_CPU,
        CARD_INFO_DISK, CARD_INFO_MEMORY, CARD_INFO_NETWORK, FILTER_BAR_DONE, FILTER_BAR_TOGGLE,
        GRAPHS_TOGGLE, PAGES,
    };
    refresh::lock_view(view).install_dashboard(session)?;
    // PX-073-G03's layout buttons: each click names only its action, fixed
    // here, and goes through the one layout path
    // (`ProcessView::click_panel`). Every registration names its node by a
    // constant and its event type, which is the shape the no-process-control
    // audit reads (`tests/no_process_control_test.rs`): one line per button
    // of `dashboard::PANEL_BUTTONS`.
    let handler = |action: PanelAction| {
        let view = std::sync::Arc::clone(view);
        move |session: &Session, _: &srui_protocol::Event| {
            if let Err(error) = refresh::lock_view(&view).click_panel(session, action) {
                eprintln!("srtop: panel layout not published: {error}");
            }
        }
    };
    session.on(
        PANEL_VISIBILITY_CPU,
        ACTIVATE,
        handler(PanelAction::Visibility(Panel::Cpu)),
    );
    session.on(PANEL_EARLIER_CPU, ACTIVATE, handler(Earlier(Panel::Cpu)));
    session.on(PANEL_LATER_CPU, ACTIVATE, handler(Later(Panel::Cpu)));
    session.on(
        PANEL_VISIBILITY_MEMORY,
        ACTIVATE,
        handler(PanelAction::Visibility(Panel::Memory)),
    );
    session.on(
        PANEL_EARLIER_MEMORY,
        ACTIVATE,
        handler(Earlier(Panel::Memory)),
    );
    session.on(PANEL_LATER_MEMORY, ACTIVATE, handler(Later(Panel::Memory)));
    session.on(
        PANEL_VISIBILITY_DISK,
        ACTIVATE,
        handler(PanelAction::Visibility(Panel::Disk)),
    );
    session.on(PANEL_EARLIER_DISK, ACTIVATE, handler(Earlier(Panel::Disk)));
    session.on(PANEL_LATER_DISK, ACTIVATE, handler(Later(Panel::Disk)));
    session.on(
        PANEL_VISIBILITY_NETWORK,
        ACTIVATE,
        handler(PanelAction::Visibility(Panel::Network)),
    );
    session.on(
        PANEL_EARLIER_NETWORK,
        ACTIVATE,
        handler(Earlier(Panel::Network)),
    );
    session.on(
        PANEL_LATER_NETWORK,
        ACTIVATE,
        handler(Later(Panel::Network)),
    );
    session.on(PANELS_RESTORE, ACTIVATE, handler(RestoreDefaults));
    // The window's own controls (PX-073-G16): the Graphs disclosure button,
    // each card's info button and its About dialog's Done, the filter bar's
    // toggle and Done, and the temporary inspector button. Each change is
    // resolved against the state the server holds when the click is applied.
    let window = |change: fn(&dashboard::Dashboard) -> WindowChange| {
        let view = std::sync::Arc::clone(view);
        move |session: &Session, _: &srui_protocol::Event| {
            let mut view = refresh::lock_view(&view);
            let Some(change) = view.dashboard().map(change) else {
                return;
            };
            if let Err(error) = view.set_window(session, change) {
                eprintln!("srtop: window not published: {error}");
            }
        }
    };
    session.on(
        GRAPHS_TOGGLE,
        ACTIVATE,
        window(|dashboard| WindowChange::Graphs(!dashboard.graphs_shown())),
    );
    session.on(
        FILTER_BAR_DONE,
        ACTIVATE,
        window(|_| WindowChange::FilterBar(false)),
    );
    // Each card's info button presents its About dialog; each dialog's Done
    // dismisses the one presented.
    session.on(
        CARD_INFO_CPU,
        ACTIVATE,
        window(|_| WindowChange::Sheet(Some(Sheet::About(Panel::Cpu)))),
    );
    session.on(
        CARD_INFO_MEMORY,
        ACTIVATE,
        window(|_| WindowChange::Sheet(Some(Sheet::About(Panel::Memory)))),
    );
    session.on(
        CARD_INFO_DISK,
        ACTIVATE,
        window(|_| WindowChange::Sheet(Some(Sheet::About(Panel::Disk)))),
    );
    session.on(
        CARD_INFO_NETWORK,
        ACTIVATE,
        window(|_| WindowChange::Sheet(Some(Sheet::About(Panel::Network)))),
    );
    session.on(
        ABOUT_DONE_CPU,
        ACTIVATE,
        window(|_| WindowChange::Sheet(None)),
    );
    session.on(
        ABOUT_DONE_MEMORY,
        ACTIVATE,
        window(|_| WindowChange::Sheet(None)),
    );
    session.on(
        ABOUT_DONE_DISK,
        ACTIVATE,
        window(|_| WindowChange::Sheet(None)),
    );
    session.on(
        ABOUT_DONE_NETWORK,
        ACTIVATE,
        window(|_| WindowChange::Sheet(None)),
    );
    // The toggle reports the state the client flipped it to; the server
    // always publishes the state it holds, so a refused or repeated report
    // puts the control back (§6.3).
    let filter_bar = std::sync::Arc::clone(view);
    session.on(FILTER_BAR_TOGGLE, VALUE_CHANGED, move |session, event| {
        let shown = srui_semantic_tree::Event::try_from(event.clone())
            .ok()
            .and_then(|event| event.bool_arg());
        let mut view = refresh::lock_view(&filter_bar);
        let shown = shown.unwrap_or_else(|| {
            !view
                .dashboard()
                .is_some_and(dashboard::Dashboard::filter_bar_shown)
        });
        let change = WindowChange::FilterBar(shown);
        toggle_window(&mut view, session, change, FILTER_BAR_TOGGLE);
    });
    // The shown page is local presentation state the client reports
    // (§22.5): the server records a page of this `Tabs` (the SDK refuses
    // any other node) so the status bar names what that page lists.
    let pages = std::sync::Arc::clone(view);
    session.on(PAGES, SELECTION_CHANGED, move |session, event| {
        let page = srui_semantic_tree::Event::try_from(event.clone())
            .ok()
            .and_then(|event| event.selection_change())
            .and_then(|change| match change {
                SelectionChange::Item(item) => window::Page::of_node(NodeId::new(item.get())),
                SelectionChange::Cleared => None,
            });
        let Some(page) = page else {
            return;
        };
        if let Err(error) = refresh::lock_view(&pages).set_window(session, WindowChange::Page(page))
        {
            eprintln!("srtop: page not published: {error}");
        }
    });
    // The device selected in a page's table is the one its inspector shows:
    // only the report's `ItemId` is read, and only a row the server
    // published in that table is kept.
    let disk_selection = std::sync::Arc::clone(view);
    session.on(DISK_TABLE, SELECTION_CHANGED, move |session, event| {
        refresh::device_selected(&disk_selection, session, event);
    });
    let network_selection = std::sync::Arc::clone(view);
    session.on(NETWORK_TABLE, SELECTION_CHANGED, move |session, event| {
        refresh::device_selected(&network_selection, session, event);
    });
    install_window_commands(session, view);
    Ok(())
}

/// What a window command's handler calls: the dispatch function of the
/// shell control it stands for, given that control's view and the event.
type Dispatch = fn(&refresh::SharedView, &Session, &srui_protocol::Event);

/// The `ItemId` a `SELECTION_CHANGED` report carries, if it carries one.
fn selected_item(event: &srui_protocol::Event) -> Option<ItemId> {
    match srui_semantic_tree::Event::try_from(event.clone())
        .ok()?
        .selection_change()?
    {
        SelectionChange::Item(item) => Some(item),
        SelectionChange::Cleared => None,
    }
}

/// Applies one change to the window's own state, logging a failure.
fn change_window(view: &refresh::SharedView, session: &Session, change: dashboard::WindowChange) {
    if let Err(error) = refresh::lock_view(view).set_window(session, change) {
        eprintln!("srtop: window not published: {error}");
    }
}

/// Installs the handlers of the toolbar, the View and Process menus, the
/// context menus and the sheets (PX-073-G14; window-chrome.md §§5, 6).
///
/// Every command is the one a shell control already offers: its handler
/// calls that control's dispatch function (`refresh::pause_toggled`,
/// [`sort_clicked`], `ProcessView::click_meter` and so on) and nothing of
/// its own, so the enabled rule, the refusal text and the effect are the
/// shell control's. A check item and a choice control then send the value
/// the server holds, which puts a refused or repeated change back (§6.3).
/// What is read from an event is what the shell's own handlers read: a
/// boolean, a choice of the control's own, or nothing. A choice names a
/// fixed alternative (mine or all, a list of the Customize
/// Layout sheet, one of its rows), never a PID, a row of the process list
/// or a path; no handler touches a process.
fn install_window_commands(session: &Session, view: &refresh::SharedView) {
    use catalogue::ProcessField;
    use chrome::*;
    use dashboard::{Panel, WindowChange};
    use meters::{Meter, MeterAction};
    use owner::OwnerChoice;
    use panel_layout::PanelAction;
    use recorded::*;
    use window::{Page, INSPECTOR_TERMINATE};

    // A command: the shell control's dispatch function.
    let command = |dispatch: Dispatch| {
        let view = std::sync::Arc::clone(view);
        move |session: &Session, event: &srui_protocol::Event| {
            dispatch(&view, session, event);
            refresh::lock_view(&view).retry_window(session);
        }
    };
    // A check item or a choice control: the same, then its value as the
    // server holds it.
    let stated = |item: NodeId, dispatch: Dispatch| {
        let view = std::sync::Arc::clone(view);
        move |session: &Session, event: &srui_protocol::Event| {
            dispatch(&view, session, event);
            let mut view = refresh::lock_view(&view);
            view.retry_window(session);
            view.sync_chrome(session, Some(item));
        }
    };

    // Sampling.
    session.on(
        TB_PAUSE,
        ACTIVATE,
        command(|view, session, _| refresh::pause_toggled(view, session)),
    );
    session.on(
        MV_PAUSE,
        ACTIVATE,
        command(|view, session, _| refresh::pause_toggled(view, session)),
    );
    session.on(
        TB_REFRESH,
        ACTIVATE,
        command(|view, session, _| refresh::refresh_requested(view, session)),
    );
    session.on(
        MV_REFRESH,
        ACTIVATE,
        command(|view, session, _| refresh::refresh_requested(view, session)),
    );
    session.on(
        MV_INTERVAL_250,
        VALUE_CHANGED,
        stated(MV_INTERVAL_250, |view, session, _| {
            interval_preset(view, session, 250)
        }),
    );
    session.on(
        MV_INTERVAL_500,
        VALUE_CHANGED,
        stated(MV_INTERVAL_500, |view, session, _| {
            interval_preset(view, session, 500)
        }),
    );
    session.on(
        MV_INTERVAL_1000,
        VALUE_CHANGED,
        stated(MV_INTERVAL_1000, |view, session, _| {
            interval_preset(view, session, 1_000)
        }),
    );
    session.on(
        MV_INTERVAL_2000,
        VALUE_CHANGED,
        stated(MV_INTERVAL_2000, |view, session, _| {
            interval_preset(view, session, 2_000)
        }),
    );
    session.on(
        MV_INTERVAL_5000,
        VALUE_CHANGED,
        stated(MV_INTERVAL_5000, |view, session, _| {
            interval_preset(view, session, 5_000)
        }),
    );
    session.on(
        MV_INTERVAL_10000,
        VALUE_CHANGED,
        stated(MV_INTERVAL_10000, |view, session, _| {
            interval_preset(view, session, 10_000)
        }),
    );
    session.on(
        MV_INTERVAL_30000,
        VALUE_CHANGED,
        stated(MV_INTERVAL_30000, |view, session, _| {
            interval_preset(view, session, 30_000)
        }),
    );
    session.on(
        MV_INTERVAL_60000,
        VALUE_CHANGED,
        stated(MV_INTERVAL_60000, |view, session, _| {
            interval_preset(view, session, 60_000)
        }),
    );
    session.on(
        MV_INTERVAL_OTHER,
        ACTIVATE,
        command(|view, session, _| {
            change_window(view, session, WindowChange::Sheet(Some(Sheet::Interval)))
        }),
    );
    // Apply is Apply interval: an accepted interval closes the sheet, a
    // refused one stays with its reason on the status line.
    session.on(
        INTERVAL_OK,
        ACTIVATE,
        command(|view, session, _| {
            let mut view = refresh::lock_view(view);
            match view.apply_interval(session) {
                Ok(Ok(_)) => {
                    if let Err(error) = view.set_window(session, WindowChange::Sheet(None)) {
                        eprintln!("srtop: window not published: {error}");
                    }
                }
                Ok(Err(_)) => {}
                Err(error) => eprintln!("srtop: interval not published: {error}"),
            }
        }),
    );
    session.on(
        INTERVAL_CANCEL,
        ACTIVATE,
        command(|view, session, _| {
            let mut view = refresh::lock_view(view);
            if let Err(error) = view.reset_interval_input(session) {
                eprintln!("srtop: interval field not published: {error}");
            }
            if let Err(error) = view.set_window(session, WindowChange::Sheet(None)) {
                eprintln!("srtop: window not published: {error}");
            }
        }),
    );

    // The recording control of the selected process, in its four places, and
    // the Recorded page's buttons (PX-073-G20). Each click names only its
    // control, fixed here; of the event only its client and the revision it
    // was made at are read, and no process is touched.
    session.on(RECORD_BUTTON, ACTIVATE, command(record_requested));
    session.on(MP_RECORD, ACTIVATE, command(record_chosen));
    session.on(CT_RECORD, ACTIVATE, command(record_chosen));
    session.on(CR_RECORD, ACTIVATE, command(record_chosen));
    session.on(
        RECORDED_STOP_1,
        ACTIVATE,
        command(|view, session, event| recording_stopped(view, session, 0, event)),
    );
    session.on(
        RECORDED_STOP_2,
        ACTIVATE,
        command(|view, session, event| recording_stopped(view, session, 1, event)),
    );
    session.on(
        RECORDED_STOP_3,
        ACTIVATE,
        command(|view, session, event| recording_stopped(view, session, 2, event)),
    );
    session.on(
        RECORDED_STOP_4,
        ACTIVATE,
        command(|view, session, event| recording_stopped(view, session, 3, event)),
    );
    session.on(
        RECORDED_REMOVE_1,
        ACTIVATE,
        command(|view, session, event| recording_removed(view, session, 0, event)),
    );
    session.on(
        RECORDED_REMOVE_2,
        ACTIVATE,
        command(|view, session, event| recording_removed(view, session, 1, event)),
    );
    session.on(
        RECORDED_REMOVE_3,
        ACTIVATE,
        command(|view, session, event| recording_removed(view, session, 2, event)),
    );
    session.on(
        RECORDED_REMOVE_4,
        ACTIVATE,
        command(|view, session, event| recording_removed(view, session, 3, event)),
    );
    session.on(
        MV_RECORDED,
        ACTIVATE,
        command(|view, session, _| {
            change_window(view, session, WindowChange::ShowPage(Page::Recorded))
        }),
    );

    // Whose processes.
    session.on(
        TB_SCOPE,
        SELECTION_CHANGED,
        stated(TB_SCOPE, |view, session, event| {
            match selected_item(event) {
                Some(SCOPE_MINE) => refresh::owner_chosen(view, session, OwnerChoice::Current),
                Some(SCOPE_ALL) => refresh::owner_chosen(view, session, OwnerChoice::AllVisible),
                _ => {}
            }
        }),
    );
    session.on(
        MV_MINE,
        VALUE_CHANGED,
        stated(MV_MINE, |view, session, _| {
            refresh::owner_chosen(view, session, OwnerChoice::Current)
        }),
    );
    session.on(
        MV_ALL,
        VALUE_CHANGED,
        stated(MV_ALL, |view, session, _| {
            refresh::owner_chosen(view, session, OwnerChoice::AllVisible)
        }),
    );

    // The checkboxes.
    session.on(
        MV_TREE,
        VALUE_CHANGED,
        stated(MV_TREE, |view, session, event| {
            refresh::view_toggled(view, session, event)
        }),
    );
    session.on(
        MV_USER_THREADS,
        VALUE_CHANGED,
        stated(MV_USER_THREADS, |view, session, event| {
            refresh::user_threads_toggled(view, session, event)
        }),
    );
    session.on(
        MV_KERNEL_THREADS,
        VALUE_CHANGED,
        stated(MV_KERNEL_THREADS, |view, session, event| {
            refresh::kernel_threads_toggled(view, session, event)
        }),
    );

    // Sort By: choosing the checked column again reverses the order.
    session.on(
        MV_SORT_PID,
        VALUE_CHANGED,
        stated(MV_SORT_PID, |view, session, _| {
            sort_clicked(view, session, ProcessField::Pid)
        }),
    );
    session.on(
        MV_SORT_NAME,
        VALUE_CHANGED,
        stated(MV_SORT_NAME, |view, session, _| {
            sort_clicked(view, session, ProcessField::Name)
        }),
    );
    session.on(
        MV_SORT_RESIDENT,
        VALUE_CHANGED,
        stated(MV_SORT_RESIDENT, |view, session, _| {
            sort_clicked(view, session, ProcessField::Resident)
        }),
    );
    session.on(
        MV_SORT_CPU,
        VALUE_CHANGED,
        stated(MV_SORT_CPU, |view, session, _| {
            sort_clicked(view, session, ProcessField::Cpu)
        }),
    );

    // Columns, Meters and Graphs: each item is its Show/Hide button.
    session.on(
        MV_COLUMN_PID,
        VALUE_CHANGED,
        stated(MV_COLUMN_PID, |view, session, _| {
            column_clicked(view, session, ColumnAction::Toggle(ProcessField::Pid))
        }),
    );
    session.on(
        MV_COLUMN_NAME,
        VALUE_CHANGED,
        stated(MV_COLUMN_NAME, |view, session, _| {
            column_clicked(view, session, ColumnAction::Toggle(ProcessField::Name))
        }),
    );
    session.on(
        MV_COLUMN_RESIDENT,
        VALUE_CHANGED,
        stated(MV_COLUMN_RESIDENT, |view, session, _| {
            column_clicked(view, session, ColumnAction::Toggle(ProcessField::Resident))
        }),
    );
    session.on(
        MV_COLUMN_CPU,
        VALUE_CHANGED,
        stated(MV_COLUMN_CPU, |view, session, _| {
            column_clicked(view, session, ColumnAction::Toggle(ProcessField::Cpu))
        }),
    );
    session.on(
        MV_COLUMNS_RESTORE,
        ACTIVATE,
        command(|view, session, _| column_clicked(view, session, ColumnAction::RestoreDefaults)),
    );
    session.on(
        MV_METER_CPU,
        VALUE_CHANGED,
        stated(MV_METER_CPU, |view, session, _| {
            meter_clicked(view, session, MeterAction::Toggle(Meter::Cpu))
        }),
    );
    session.on(
        MV_METER_MEMORY,
        VALUE_CHANGED,
        stated(MV_METER_MEMORY, |view, session, _| {
            meter_clicked(view, session, MeterAction::Toggle(Meter::Memory))
        }),
    );
    session.on(
        MV_METER_SWAP,
        VALUE_CHANGED,
        stated(MV_METER_SWAP, |view, session, _| {
            meter_clicked(view, session, MeterAction::Toggle(Meter::Swap))
        }),
    );
    session.on(
        MV_METER_LOAD,
        VALUE_CHANGED,
        stated(MV_METER_LOAD, |view, session, _| {
            meter_clicked(view, session, MeterAction::Toggle(Meter::Load))
        }),
    );
    session.on(
        MV_METER_UPTIME,
        VALUE_CHANGED,
        stated(MV_METER_UPTIME, |view, session, _| {
            meter_clicked(view, session, MeterAction::Toggle(Meter::Uptime))
        }),
    );
    session.on(
        MV_METER_PROCESSES,
        VALUE_CHANGED,
        stated(MV_METER_PROCESSES, |view, session, _| {
            meter_clicked(view, session, MeterAction::Toggle(Meter::Processes))
        }),
    );
    session.on(
        MV_METERS_HIDE,
        ACTIVATE,
        command(|view, session, _| meter_clicked(view, session, MeterAction::Header)),
    );
    session.on(
        MV_METERS_RESTORE,
        ACTIVATE,
        command(|view, session, _| meter_clicked(view, session, MeterAction::RestoreDefaults)),
    );
    session.on(
        MV_GRAPH_CPU,
        VALUE_CHANGED,
        stated(MV_GRAPH_CPU, |view, session, _| {
            panel_clicked(view, session, PanelAction::Visibility(Panel::Cpu))
        }),
    );
    session.on(
        MV_GRAPH_MEMORY,
        VALUE_CHANGED,
        stated(MV_GRAPH_MEMORY, |view, session, _| {
            panel_clicked(view, session, PanelAction::Visibility(Panel::Memory))
        }),
    );
    session.on(
        MV_GRAPH_DISK,
        VALUE_CHANGED,
        stated(MV_GRAPH_DISK, |view, session, _| {
            panel_clicked(view, session, PanelAction::Visibility(Panel::Disk))
        }),
    );
    session.on(
        MV_GRAPH_NETWORK,
        VALUE_CHANGED,
        stated(MV_GRAPH_NETWORK, |view, session, _| {
            panel_clicked(view, session, PanelAction::Visibility(Panel::Network))
        }),
    );
    session.on(
        MV_GRAPHS_RESTORE,
        ACTIVATE,
        command(|view, session, _| panel_clicked(view, session, PanelAction::RestoreDefaults)),
    );

    // The window's own state: the graph band, the inspectors, the filter
    // bar and the pages. A toolbar toggle reports the state it was flipped
    // to; a menu command flips the state the server holds.
    session.on(
        TB_GRAPHS,
        VALUE_CHANGED,
        command(|view, session, event| {
            let mut view = refresh::lock_view(view);
            let shown = reported_bool(event).unwrap_or_else(|| !view.window_shown().0);
            toggle_window(&mut view, session, WindowChange::Graphs(shown), TB_GRAPHS);
        }),
    );
    session.on(
        TB_INSPECTOR,
        VALUE_CHANGED,
        command(|view, session, event| {
            let mut view = refresh::lock_view(view);
            let shown = reported_bool(event).unwrap_or_else(|| !view.window_shown().1);
            toggle_window(
                &mut view,
                session,
                WindowChange::Inspector(shown),
                TB_INSPECTOR,
            );
        }),
    );
    session.on(
        MV_GRAPHS,
        ACTIVATE,
        command(|view, session, _| {
            let mut view = refresh::lock_view(view);
            let shown = !view.window_shown().0;
            if let Err(error) = view.set_window(session, WindowChange::Graphs(shown)) {
                eprintln!("srtop: window not published: {error}");
            }
        }),
    );
    session.on(
        MV_INSPECTOR,
        ACTIVATE,
        command(|view, session, _| {
            let mut view = refresh::lock_view(view);
            let shown = !view.window_shown().1;
            if let Err(error) = view.set_window(session, WindowChange::Inspector(shown)) {
                eprintln!("srtop: window not published: {error}");
            }
        }),
    );
    session.on(
        MP_FILTER_BAR,
        ACTIVATE,
        command(|view, session, _| {
            let mut view = refresh::lock_view(view);
            let shown = !view
                .dashboard()
                .is_some_and(dashboard::Dashboard::filter_bar_shown);
            if let Err(error) = view.set_window(session, WindowChange::FilterBar(shown)) {
                eprintln!("srtop: window not published: {error}");
            }
        }),
    );
    session.on(
        MV_DISKS,
        ACTIVATE,
        command(|view, session, _| {
            change_window(view, session, WindowChange::ShowPage(Page::Disks))
        }),
    );
    session.on(
        MV_NETWORK,
        ACTIVATE,
        command(|view, session, _| {
            change_window(view, session, WindowChange::ShowPage(Page::Network))
        }),
    );

    // Find, tags and the Terminate sheet.
    session.on(
        MP_FIND_NEXT,
        ACTIVATE,
        command(|view, session, event| {
            refresh::search_stepped(view, session, event, search::SearchStep::Next)
        }),
    );
    session.on(
        MP_FIND_PREVIOUS,
        ACTIVATE,
        command(|view, session, event| {
            refresh::search_stepped(view, session, event, search::SearchStep::Previous)
        }),
    );
    session.on(
        TB_TAG,
        ACTIVATE,
        command(|view, session, event| {
            selected_tags(view, session, event, refresh::TagRequest::Toggle)
        }),
    );
    session.on(
        MP_TAG,
        ACTIVATE,
        command(|view, session, event| {
            selected_tags(view, session, event, refresh::TagRequest::Toggle)
        }),
    );
    session.on(
        CT_TAG,
        ACTIVATE,
        command(|view, session, event| {
            selected_tags(view, session, event, refresh::TagRequest::Toggle)
        }),
    );
    session.on(
        CR_TAG,
        ACTIVATE,
        command(|view, session, event| {
            selected_tags(view, session, event, refresh::TagRequest::Toggle)
        }),
    );
    session.on(
        MP_TAG_DESCENDANTS,
        ACTIVATE,
        command(|view, session, event| {
            selected_tags(view, session, event, refresh::TagRequest::Descendants)
        }),
    );
    session.on(
        CT_TAG_DESCENDANTS,
        ACTIVATE,
        command(|view, session, event| {
            selected_tags(view, session, event, refresh::TagRequest::Descendants)
        }),
    );
    session.on(
        CR_TAG_DESCENDANTS,
        ACTIVATE,
        command(|view, session, event| {
            selected_tags(view, session, event, refresh::TagRequest::Descendants)
        }),
    );
    session.on(
        MP_TAGS_CLEAR,
        ACTIVATE,
        command(|view, session, event| {
            selected_tags(view, session, event, refresh::TagRequest::Clear)
        }),
    );
    // Each Terminate… asks its one question at once (PX-073-G21).
    session.on(
        TB_TERMINATE,
        ACTIVATE,
        command(|view, session, event| actions::question_requested(view, session, event)),
    );
    session.on(
        MP_TERMINATE,
        ACTIVATE,
        command(|view, session, event| actions::question_requested(view, session, event)),
    );
    session.on(
        CT_TERMINATE,
        ACTIVATE,
        command(|view, session, event| actions::question_requested(view, session, event)),
    );
    session.on(
        CR_TERMINATE,
        ACTIVATE,
        command(|view, session, event| actions::question_requested(view, session, event)),
    );
    session.on(
        INSPECTOR_TERMINATE,
        ACTIVATE,
        command(|view, session, event| actions::question_requested(view, session, event)),
    );

    // The Customize Layout sheet. Its list's selection is local presentation
    // state the client reports (§22.5): only a row of the shown list is kept.
    session.on(
        MV_CUSTOMIZE,
        ACTIVATE,
        command(|view, session, _| {
            change_window(view, session, WindowChange::Sheet(Some(Sheet::Customize)))
        }),
    );
    session.on(
        CUSTOMIZE_SECTION,
        SELECTION_CHANGED,
        stated(CUSTOMIZE_SECTION, |view, session, event| {
            if let Some(section) = selected_item(event).and_then(Section::of_item) {
                change_window(view, session, WindowChange::Section(section));
            }
        }),
    );
    session.on(
        CUSTOMIZE_TABLE,
        SELECTION_CHANGED,
        command(|view, session, event| {
            let mut view = refresh::lock_view(view);
            let section = view.dashboard().map(|dashboard| dashboard.customizing().0);
            let item = selected_item(event)
                .and_then(Item::of_item)
                .filter(|item| Some(item.section()) == section);
            if let Err(error) = view.set_window(session, WindowChange::Select(item)) {
                eprintln!("srtop: window not published: {error}");
            }
        }),
    );
    session.on(
        CUSTOMIZE_SHOWN,
        VALUE_CHANGED,
        stated(CUSTOMIZE_SHOWN, |view, session, _| {
            customize(view, session, Arrange::Shown)
        }),
    );
    // The style is chosen, not flipped: choosing the one in force does
    // nothing.
    session.on(
        CUSTOMIZE_STYLE,
        SELECTION_CHANGED,
        stated(CUSTOMIZE_STYLE, |view, session, event| {
            let chosen = selected_item(event);
            let held = session.with_store(|store| {
                store
                    .get_node(CUSTOMIZE_STYLE)
                    .and_then(|node| node.get_property(PropertyRef::VALUE))
                    .and_then(Value::as_item_id)
            });
            if chosen.is_some() && chosen != held && matches!(chosen, Some(STYLE_BAR | STYLE_TEXT))
            {
                customize(view, session, Arrange::Style);
            }
        }),
    );
    session.on(
        CUSTOMIZE_UP,
        ACTIVATE,
        command(|view, session, _| customize(view, session, Arrange::Up)),
    );
    session.on(
        CUSTOMIZE_DOWN,
        ACTIVATE,
        command(|view, session, _| customize(view, session, Arrange::Down)),
    );
    session.on(
        CUSTOMIZE_RESTORE,
        ACTIVATE,
        command(|view, session, _| {
            if let Err(error) = refresh::lock_view(view).customize_restore(session) {
                eprintln!("srtop: layout not published: {error}");
            }
        }),
    );
    session.on(
        CUSTOMIZE_DONE,
        ACTIVATE,
        command(|view, session, _| change_window(view, session, WindowChange::Sheet(None))),
    );
}

/// Applies `change`, which the user made by flipping `toggle`. The commit
/// that applies it says the toggle's value too; a change that did not commit,
/// or changed nothing, has the value the server holds sent back (§6.3).
fn toggle_window(
    view: &mut refresh::ProcessView,
    session: &Session,
    change: dashboard::WindowChange,
    toggle: NodeId,
) {
    match view.set_window(session, change) {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => eprintln!("srtop: window not published: {error}"),
    }
    view.restate_toggle(session, toggle);
}

/// The boolean a `VALUE_CHANGED` report carries, if it carries one.
fn reported_bool(event: &srui_protocol::Event) -> Option<bool> {
    srui_semantic_tree::Event::try_from(event.clone())
        .ok()
        .and_then(|event| event.bool_arg())
}

/// One Update Interval preset: the interval field's own path.
fn interval_preset(view: &refresh::SharedView, session: &Session, milliseconds: u64) {
    if let Err(error) = refresh::lock_view(view).apply_interval_preset(session, milliseconds) {
        eprintln!("srtop: interval not published: {error}");
    }
}

/// One tag command of the toolbar or a menu.
fn selected_tags(
    view: &refresh::SharedView,
    session: &Session,
    event: &srui_protocol::Event,
    request: refresh::TagRequest,
) {
    refresh::tag_requested(view, session, event, request, CommandOf::Row);
}

/// One activation of the recording control on the button above the selected
/// process's graphs.
fn record_requested(view: &refresh::SharedView, session: &Session, event: &srui_protocol::Event) {
    request_recording(view, session, event, CommandOf::Inspector);
}

/// The same in the Process menu or in a row's context menu, which are about
/// the row their client shows selected.
fn record_chosen(view: &refresh::SharedView, session: &Session, event: &srui_protocol::Event) {
    request_recording(view, session, event, CommandOf::Row);
}

fn request_recording(
    view: &refresh::SharedView,
    session: &Session,
    event: &srui_protocol::Event,
    of: CommandOf,
) {
    let (client, observed) = (&event.client_instance_id, event.observed_revision);
    let changed = refresh::lock_view(view).request_recording(session, client, observed, of);
    if let Err(error) = changed {
        eprintln!("srtop: recording not published: {error}");
    }
}

/// Stop, on one of the Recorded page's entries.
fn recording_stopped(
    view: &refresh::SharedView,
    session: &Session,
    slot: usize,
    event: &srui_protocol::Event,
) {
    let observed = event.observed_revision;
    if let Err(error) = refresh::lock_view(view).stop_recording(session, slot, observed) {
        eprintln!("srtop: recording not published: {error}");
    }
}

/// Remove, on one of the Recorded page's entries.
fn recording_removed(
    view: &refresh::SharedView,
    session: &Session,
    slot: usize,
    event: &srui_protocol::Event,
) {
    let observed = event.observed_revision;
    if let Err(error) = refresh::lock_view(view).remove_recording(session, slot, observed) {
        eprintln!("srtop: recording not published: {error}");
    }
}

/// One click on a panel layout button, or on what stands for it.
fn panel_clicked(view: &refresh::SharedView, session: &Session, action: panel_layout::PanelAction) {
    if let Err(error) = refresh::lock_view(view).click_panel(session, action) {
        eprintln!("srtop: panel layout not published: {error}");
    }
}

/// One control of the Customize Layout sheet.
fn customize(view: &refresh::SharedView, session: &Session, arrange: chrome::Arrange) {
    if let Err(error) = refresh::lock_view(view).customize(session, arrange) {
        eprintln!("srtop: layout not published: {error}");
    }
}

// The alerts list's nodes stay below the action panels' range (PX-093);
// checked here because the alerts modules name nothing of the actions.
const _: () = assert!(alerts_view::ALERTS_TABLE.get() < actions::PANEL_RANGE_START);

/// Installs the threshold rules and their read-only list (PX-093) under the
/// process region. No handler is installed: the list has no control, a rule
/// is numbers and fixed words, and evaluating one touches no process.
pub fn install_alerts(
    session: &Session,
    view: &refresh::SharedView,
    rules: Vec<alerts::Rule>,
) -> Result<(), SessionError> {
    refresh::lock_view(view).install_alerts(session, rules)
}

// The explanations view's nodes stay below the action panels' range
// (PX-096); checked here because the explanation modules name nothing of the
// actions.
const _: () = assert!(explain_view::GUIDE_TABLE.get() < actions::PANEL_RANGE_START);

/// Installs the explanations view (PX-096) under the process region, with
/// the guided demo's steps when `guide`. No handler is installed: the view
/// has no control, its rules are fixed, and the guide acts on nothing; a
/// step that suggests an action names the ordinary action controls.
pub fn install_explanations(
    session: &Session,
    view: &refresh::SharedView,
    guide: bool,
) -> Result<(), SessionError> {
    refresh::lock_view(view).install_explanations(session, guide)
}

/// Installs the Live/History view (PX-091) under the process region, in
/// Live, and its buttons' `ACTIVATE` handlers. Needs the process history;
/// call it after the action controls exist, so the view follows them.
///
/// Each click names only its button, fixed here: Live, History, or one time
/// step. Nothing the client sent is read, no row, selection, filter or
/// process is touched, and the history view's table has no handler: no
/// recorded sample can be selected or acted on. History takes every process
/// action off ([`actions::gate_of`]); Live gives them back without bringing
/// back an intent prepared before.
pub fn install_history_view(
    session: &Session,
    view: &refresh::SharedView,
) -> Result<(), SessionError> {
    use history_view::{
        Mode, Step, COMPARE_CLEAR, COMPARE_MARK, HISTORY_EARLIER, HISTORY_LATER, HISTORY_LIVE,
        HISTORY_NEWEST, HISTORY_OLDEST, HISTORY_SHOW,
    };
    refresh::lock_view(view).install_history_view(session)?;
    let mode = |mode: Mode| {
        let view = std::sync::Arc::clone(view);
        move |session: &Session, _: &srui_protocol::Event| {
            if let Err(error) = refresh::lock_view(&view).choose_history_mode(session, mode) {
                eprintln!("srtop: history view not published: {error}");
            }
        }
    };
    let step = |step: Step| {
        let view = std::sync::Arc::clone(view);
        move |session: &Session, _: &srui_protocol::Event| {
            if let Err(error) = refresh::lock_view(&view).step_history(session, step) {
                eprintln!("srtop: history view not published: {error}");
            }
        }
    };
    session.on(HISTORY_LIVE, ACTIVATE, mode(Mode::Live));
    session.on(HISTORY_SHOW, ACTIVATE, mode(Mode::History));
    session.on(HISTORY_OLDEST, ACTIVATE, step(Step::Oldest));
    session.on(HISTORY_EARLIER, ACTIVATE, step(Step::Earlier));
    session.on(HISTORY_LATER, ACTIVATE, step(Step::Later));
    session.on(HISTORY_NEWEST, ACTIVATE, step(Step::Newest));
    // The comparison (PX-092): each click names only its button.
    let compare = |mark: bool| {
        let view = std::sync::Arc::clone(view);
        move |session: &Session, _: &srui_protocol::Event| {
            let mut view = refresh::lock_view(&view);
            let published = if mark {
                view.mark_comparison(session)
            } else {
                view.clear_comparison(session)
            };
            if let Err(error) = published {
                eprintln!("srtop: history comparison not published: {error}");
            }
        }
    };
    session.on(COMPARE_MARK, ACTIVATE, compare(true));
    session.on(COMPARE_CLEAR, ACTIVATE, compare(false));
    Ok(())
}

/// One click on a meter layout button.
fn meter_clicked(
    view: &std::sync::Mutex<refresh::ProcessView>,
    session: &Session,
    action: meters::MeterAction,
) {
    if let Err(error) = refresh::lock_view(view).click_meter(session, action) {
        // As for a column click: the view still holds what committed.
        eprintln!("srtop: meter layout not published: {error}");
    }
}

/// One click on a column chooser button.
fn column_clicked(
    view: &std::sync::Mutex<refresh::ProcessView>,
    session: &Session,
    action: ColumnAction,
) {
    if let Err(error) = refresh::lock_view(view).click_column(session, action) {
        // As for a sort click: the view still holds what committed, and the
        // next click applies against that.
        eprintln!("srtop: column layout not published: {error}");
    }
}

/// Installs the filter input's `TEXT_EDIT` handler (§7.6, §22.6, PX-010).
pub fn install_filter_handlers(session: &Session, view: &refresh::SharedView) {
    let view = std::sync::Arc::clone(view);
    session.on(FILTER_INPUT, TEXT_EDIT, move |session, event| {
        refresh::filter_edited(&view, session, event);
    });
}

/// Alias for [`install_filter_handlers`].
pub fn register_filter_handlers(session: &Session, view: &refresh::SharedView) {
    install_filter_handlers(session, view);
}

/// Installs the search controls' handlers (§7.6, §22.6, PX-011): the search
/// and PID fields' `TEXT_EDIT`, and the Previous match, Next match and Go to
/// PID buttons' `ACTIVATE`. Each is applied before the event is acknowledged.
/// The PID is read from the text the server kept for the PID field, never from
/// a click; a click names only which button it was. No row is hidden or
/// changed and no process is touched: a search only locates published rows.
pub fn install_search_handlers(session: &Session, view: &refresh::SharedView) {
    let edited = std::sync::Arc::clone(view);
    session.on(SEARCH_INPUT, TEXT_EDIT, move |session, event| {
        refresh::search_edited(&edited, session, event);
    });
    let previous = std::sync::Arc::clone(view);
    session.on(SEARCH_PREVIOUS, ACTIVATE, move |session, event| {
        refresh::search_stepped(&previous, session, event, search::SearchStep::Previous);
    });
    let next = std::sync::Arc::clone(view);
    session.on(SEARCH_NEXT, ACTIVATE, move |session, event| {
        refresh::search_stepped(&next, session, event, search::SearchStep::Next);
    });
    let pid = std::sync::Arc::clone(view);
    session.on(PID_INPUT, TEXT_EDIT, move |session, event| {
        refresh::pid_edited(&pid, session, event);
    });
    let go = std::sync::Arc::clone(view);
    session.on(PID_GO, ACTIVATE, move |session, event| {
        refresh::pid_requested(&go, session, event);
    });
}

/// Installs the user filter's handlers (§7.6, §22.6, PX-012): the "Only my
/// processes" and "All visible users" buttons' `ACTIVATE`, and the user and
/// PID-set fields' `TEXT_EDIT`. Each is applied before the event is
/// acknowledged. A click names only which button it was; the choice is the
/// button's, fixed here. No process is touched: the filters only choose which
/// published rows are shown.
pub fn install_owner_handlers(session: &Session, view: &refresh::SharedView) {
    let mine = std::sync::Arc::clone(view);
    session.on(OWNER_MINE, ACTIVATE, move |session, _| {
        refresh::owner_chosen(&mine, session, owner::OwnerChoice::Current);
    });
    let all = std::sync::Arc::clone(view);
    session.on(OWNER_ALL, ACTIVATE, move |session, _| {
        refresh::owner_chosen(&all, session, owner::OwnerChoice::AllVisible);
    });
    let user = std::sync::Arc::clone(view);
    session.on(OWNER_INPUT, TEXT_EDIT, move |session, event| {
        refresh::owner_edited(&user, session, event);
    });
    let pids = std::sync::Arc::clone(view);
    session.on(PID_SET_INPUT, TEXT_EDIT, move |session, event| {
        refresh::pid_set_edited(&pids, session, event);
    });
}

/// Starts the inspector (PX-013): the detail worker over `details`, when the
/// source provides them, and the table's `SELECTION_CHANGED` handler.
///
/// The handler reads only the event's `ItemId` argument, resolves it against
/// the rows the server publishes, and refuses any other item without reading
/// anything (see [`inspector`]). It never selects a row: the native highlight
/// stays local (§22.5). Returns an observer of the detail worker, for tests;
/// `None` when the source provides no details.
pub fn install_inspector(
    session: &std::sync::Arc<Session>,
    view: &refresh::SharedView,
    details: Option<std::sync::Arc<dyn inspector::DetailSource>>,
) -> Option<inspector::DetailReadsIdle> {
    let idle = details.and_then(|details| refresh::start_inspector(session, view, details));
    let selected = std::sync::Arc::clone(view);
    session.on(TABLE, SELECTION_CHANGED, move |session, event| {
        refresh::selection_changed(&selected, session, event);
    });
    // The tree's selection is the same input (PX-018): only the shown
    // collection's is read.
    let selected = std::sync::Arc::clone(view);
    session.on(TREE, SELECTION_CHANGED, move |session, event| {
        refresh::selection_changed(&selected, session, event);
    });
    idle
}

/// Installs the view switch's handler and the tree's disclosure reports
/// (§7.6, §22.5, PX-018): the "Show process tree" toggle's `VALUE_CHANGED`,
/// whose boolean chooses the collection that shows the processes, and the
/// tree's `EXPANSION_CHANGED`, which only records what the client already
/// expanded or collapsed locally. Neither reads a PID or touches a process:
/// the switch republishes the same rows in the other collection, and a
/// disclosure report names one published item ID.
pub fn install_view_handlers(session: &Session, view: &refresh::SharedView) {
    let switch = std::sync::Arc::clone(view);
    session.on(VIEW_TOGGLE, VALUE_CHANGED, move |session, event| {
        refresh::view_toggled(&switch, session, event);
    });
    let disclosure = std::sync::Arc::clone(view);
    session.on(TREE, EXPANSION_CHANGED, move |session, event| {
        refresh::expansion_reported(&disclosure, session, event);
    });
}

/// Installs the thread controls' handlers (§7.6, PX-019): each checkbox's
/// `VALUE_CHANGED`, whose boolean says whether that kind of task is shown.
/// Only that boolean is read. Neither touches a process: showing user threads
/// asks the next sample to read them, and the checkboxes choose which rows
/// the collection holds.
pub fn install_thread_handlers(session: &Session, view: &refresh::SharedView) {
    let user = std::sync::Arc::clone(view);
    session.on(USER_THREADS_TOGGLE, VALUE_CHANGED, move |session, event| {
        refresh::user_threads_toggled(&user, session, event);
    });
    let kernel = std::sync::Arc::clone(view);
    session.on(
        KERNEL_THREADS_TOGGLE,
        VALUE_CHANGED,
        move |session, event| {
            refresh::kernel_threads_toggled(&kernel, session, event);
        },
    );
}

/// Installs the tag buttons' handlers (§7.6, PX-020): "Tag or untag
/// selected", "Tag selected and descendants" and "Clear tags", each an
/// `ACTIVATE` applied before the event is acknowledged. A click names only
/// which button it was: the process is the server's own resolved selection
/// and the descendants the latest sample's, never anything the event names.
/// None touches a process: a tag only marks published rows.
pub fn install_tag_handlers(session: &Session, view: &refresh::SharedView) {
    let toggle = std::sync::Arc::clone(view);
    session.on(TAG_TOGGLE, ACTIVATE, move |session, event| {
        let request = refresh::TagRequest::Toggle;
        refresh::tag_requested(&toggle, session, event, request, CommandOf::Inspector);
    });
    let descendants = std::sync::Arc::clone(view);
    session.on(TAG_DESCENDANTS, ACTIVATE, move |session, event| {
        let request = refresh::TagRequest::Descendants;
        refresh::tag_requested(&descendants, session, event, request, CommandOf::Inspector);
    });
    let clear = std::sync::Arc::clone(view);
    session.on(TAGS_CLEAR, ACTIVATE, move |session, event| {
        let request = refresh::TagRequest::Clear;
        refresh::tag_requested(&clear, session, event, request, CommandOf::Inspector);
    });
}

/// Installs the sampling controls' handlers (§7.6, §22.6, PX-015): the Pause
/// view/Resume view, Refresh now and Apply interval buttons' `ACTIVATE`, and
/// the interval field's `TEXT_EDIT`. Each is applied before the event is
/// acknowledged. A click names only which button it was; the interval is read
/// from the text the server kept for the field, never from a click. None
/// starts a timer or a thread: each records a request on the view and wakes
/// the one refresh loop, which owns the one ticker. No process is touched.
pub fn install_sampling_handlers(session: &Session, view: &refresh::SharedView) {
    let pause = std::sync::Arc::clone(view);
    session.on(SAMPLING_PAUSE, ACTIVATE, move |session, _| {
        refresh::pause_toggled(&pause, session);
    });
    let now = std::sync::Arc::clone(view);
    session.on(SAMPLING_REFRESH, ACTIVATE, move |session, _| {
        refresh::refresh_requested(&now, session);
    });
    let interval = std::sync::Arc::clone(view);
    session.on(INTERVAL_INPUT, TEXT_EDIT, move |session, event| {
        refresh::interval_edited(&interval, session, event);
    });
    let apply = std::sync::Arc::clone(view);
    session.on(INTERVAL_APPLY, ACTIVATE, move |session, _| {
        refresh::interval_requested(&apply, session);
    });
}

/// Installs the follow toggle's handler (§7.6, PX-017): its `VALUE_CHANGED`,
/// whose boolean argument turns follow on for the process the inspector
/// describes, or off. Only that boolean is read; the target is the server's
/// own resolved selection, never anything the event names. The handler always
/// publishes the value the server holds, so a refused request puts the
/// client's checkbox back (§6.3). Follow names the followed row's item ID in
/// the table's `keep_visible` hint (PX-017-G01), never promotes a selection,
/// and touches no process.
pub fn install_follow_handlers(session: &Session, view: &refresh::SharedView) {
    let follow = std::sync::Arc::clone(view);
    session.on(FOLLOW_TOGGLE, VALUE_CHANGED, move |session, event| {
        refresh::follow_toggled(&follow, session, event);
    });
}

/// Creates the action controls (PX-028, PX-030) under the shell's column, as
/// `gate`'s mode calls for, and installs their `ACTIVATE` handlers: Prepare,
/// Cancel, and one Confirm per confirmation panel the gate may show.
///
/// Prepare builds an immutable intent for the process the server resolved as
/// selected and the gate shows it in a panel of fresh nodes; that panel's
/// Confirm hands it, re-checked in full, to the gate's executor; Cancel
/// discards it. The runtime cannot remove a handler, so every panel's
/// Confirm handler is registered here, once, bound to its slot
/// ([`actions::PanelIds`]): the handler table never grows afterwards, and a
/// slot's handler confirms only the intent shown in that slot. Each click
/// names only its button: no handler reads an event argument, and the gate
/// refuses every action in read-only mode whatever the store says about the
/// buttons. While the view is paused, or resumed and not yet sampled,
/// Prepare and Confirm are refused and published disabled: its rows are not
/// the latest scan. The executor is the gate's: the dry-run executor, or the
/// PID file descriptor terminator of `--actions terminate`.
pub fn install_actions(
    session: &Session,
    view: &refresh::SharedView,
    gate: &actions::SharedActions,
) -> Result<(), SessionError> {
    let window = dashboard::is_installed(session);
    if window {
        // First: in the sheet Prepare waits for a selection, so the gate has
        // to know where it is before the view tells it what is selected.
        actions::lock_actions(gate)
            .place_in_sheet(chrome::SHEET_TEXT_WIDTH, chrome::TERMINATE_BUTTONS);
    }
    // The view tells the gate when its rows stop or start being the latest
    // scan (paused, resuming, current), so the controls follow it.
    refresh::ProcessView::attach_actions(view, session, gate);
    // This run's panel range (PX-031): every slot's Confirm is registered at
    // its node in that range, which no other run of srtop uses.
    let (slots, base) = {
        let mut gate = actions::lock_actions(gate);
        // In the Terminate sheet once the dashboard's window is installed
        // (PX-073-G14): a prepared intent's confirmation, and Prepare, which
        // is Ask Again there and shown only under an expired question
        // (PX-073-G21). Each keeps its node and enabled rule. What was
        // observed of a sent request is the inspector's line under its
        // Terminate…. The shell's Cancel and its status line, which keeps its
        // published text, are not shown.
        let parent = if window {
            chrome::TERMINATE_BODY
        } else {
            COLUMN
        };
        gate.create_controls(session, parent)?;
        if window {
            session.transaction(|ui| {
                ui.apply_op(&Operation::move_node(
                    ACTIONS_OBSERVED,
                    Some(INSPECTOR),
                    // Right under Tag and Terminate… (PX-073-G20).
                    Some(window::INSPECTOR_ACTIONS_PLACE + 1),
                ))?;
                ui.apply_op(&Operation::move_node(
                    ACTION_PREPARE,
                    Some(chrome::TERMINATE_BUTTONS),
                    // First, before the spacer: at the row's leading end,
                    // while the question's Terminate, which takes its place,
                    // is at the trailing one. So the second click of a
                    // double-click on it never lands on Terminate.
                    Some(0),
                ))?;
                ui.set(
                    ACTION_PREPARE,
                    PropertyRef::SHORTCUT,
                    Dialog::DEFAULT_SHORTCUT,
                )?;
                ui.set(ACTION_PREPARE, LABEL, question::ASK_AGAIN)?;
                ui.apply_op(&Operation::move_node(
                    ACTIONS_ROW,
                    Some(window::PARKED),
                    None,
                ))
            })?;
        }
        (gate.panel_slots(), gate.panel_base())
    };
    let (prepare_gate, prepare_view) = (std::sync::Arc::clone(gate), std::sync::Arc::clone(view));
    session.on(ACTION_PREPARE, ACTIVATE, move |session, event| {
        if window {
            actions::question_repeated(&prepare_gate, &prepare_view, session, event);
        } else {
            actions::prepare_requested(&prepare_gate, &prepare_view, session, event);
        }
    });
    for slot in 0..slots {
        let panel_confirm = actions::PanelIds::at(base, slot).confirm;
        let (confirm_gate, confirm_view) =
            (std::sync::Arc::clone(gate), std::sync::Arc::clone(view));
        session.on(panel_confirm, ACTIVATE, move |session, event| {
            if window {
                actions::question_answered(&confirm_gate, &confirm_view, session, event, slot);
            } else {
                actions::confirm_requested(&confirm_gate, &confirm_view, session, event, slot);
            }
        });
    }
    let (cancel_gate, cancel_view) = (std::sync::Arc::clone(gate), std::sync::Arc::clone(view));
    session.on(ACTION_CANCEL, ACTIVATE, move |session, event| {
        if window {
            // Not shown there: what it would leave is the sheet.
            actions::question_left(&cancel_gate, &cancel_view, session, event);
            return;
        }
        actions::cancel_requested(&cancel_gate, &cancel_view, session);
        refresh::lock_view(&cancel_view).sync_chrome(session, None);
    });
    if window {
        // The Terminate sheet's Cancel or Close (PX-073-G14, PX-073-G21).
        use chrome::TERMINATE_CANCEL;
        let (cancel_gate, cancel_view) = (std::sync::Arc::clone(gate), std::sync::Arc::clone(view));
        session.on(TERMINATE_CANCEL, ACTIVATE, move |session, event| {
            actions::question_left(&cancel_gate, &cancel_view, session, event);
        });
        // Terminate… follows Prepare from the first publication.
        refresh::lock_view(view).sync_chrome(session, None);
    }
    Ok(())
}

/// Creates the saved views' controls (PX-069) under the shell's column,
/// applies the active saved view to `view`, and installs the controls'
/// handlers: each slot's and each button's `ACTIVATE` and the name field's
/// `TEXT_EDIT`.
///
/// A slot's click names only its slot, fixed here; the view it applies is the
/// one the server holds there. The name is the text the server kept for the
/// name field. Rename and Delete are handed the saved views alone, never the
/// process view or an action gate, so neither can change what the process
/// list shows, a selection, an identity or an intent. No handler reads a PID,
/// a row or a path, and none touches a process.
pub fn install_saved_views(
    session: &Session,
    view: &refresh::SharedView,
    saved: &saved_views::SharedSavedViews,
) -> Result<(), SessionError> {
    {
        let mut views = saved_views::lock_saved_views(saved);
        // Not shown once the dashboard's window is installed: the
        // toolbar's pop-up and the Saved Views menu take the slots' state
        // and call their handlers (PX-073-G14). The name field and the
        // status line are the view-name sheet's.
        views.create_controls(session, dashboard::process_parent(session))?;
        if dashboard::is_installed(session) {
            session.transaction(|ui| {
                for (index, line) in [SAVED_VIEW_NAME_INPUT, SAVED_VIEWS_STATUS]
                    .into_iter()
                    .enumerate()
                {
                    // Under the sheet's first line, above its buttons.
                    ui.apply_op(&Operation::move_node(
                        line,
                        Some(chrome::VIEW_NAME),
                        Some(index + 1),
                    ))?;
                }
                ui.apply_op(&chrome::sheet_text_width(SAVED_VIEWS_STATUS))
            })?;
        }
        views.apply_active(session, &mut refresh::lock_view(view))?;
    }
    let slot = |index: usize| {
        let (saved, view) = (std::sync::Arc::clone(saved), std::sync::Arc::clone(view));
        move |session: &Session, _: &srui_protocol::Event| {
            let mut views = saved_views::lock_saved_views(&saved);
            let mut view = refresh::lock_view(&view);
            let applied = views.apply_slot(session, &mut view, index);
            if let Err(error) = applied {
                eprintln!("srtop: saved view not applied: {error}");
            }
            view.sync_chrome(session, None);
        }
    };
    session.on(SAVED_VIEW_SLOT_1, ACTIVATE, slot(0));
    session.on(SAVED_VIEW_SLOT_2, ACTIVATE, slot(1));
    session.on(SAVED_VIEW_SLOT_3, ACTIVATE, slot(2));
    session.on(SAVED_VIEW_SLOT_4, ACTIVATE, slot(3));
    session.on(SAVED_VIEW_SLOT_5, ACTIVATE, slot(4));
    session.on(SAVED_VIEW_SLOT_6, ACTIVATE, slot(5));
    session.on(SAVED_VIEW_SLOT_7, ACTIVATE, slot(6));
    session.on(SAVED_VIEW_SLOT_8, ACTIVATE, slot(7));
    let named = std::sync::Arc::clone(saved);
    session.on(SAVED_VIEW_NAME_INPUT, TEXT_EDIT, move |session, event| {
        let text = srui_semantic_tree::Event::try_from(event.clone())
            .ok()
            .and_then(|event| event.text_arg().map(str::to_string));
        let mut views = saved_views::lock_saved_views(&named);
        let text = text.unwrap_or_else(|| views.name_input().to_string());
        if let Err(error) = views.set_name_input(session, &text) {
            eprintln!("srtop: view name not published: {error}");
        }
    });
    let (created, read) = (std::sync::Arc::clone(saved), std::sync::Arc::clone(view));
    session.on(SAVED_VIEW_CREATE, ACTIVATE, move |session, _| {
        let mut views = saved_views::lock_saved_views(&created);
        let view = refresh::lock_view(&read);
        if let Err(error) = views.create(session, &view) {
            eprintln!("srtop: saved view not created: {error}");
        }
        view.sync_chrome(session, None);
    });
    // Rename and Delete are handed the saved views alone, which publish
    // the window's pop-up and menu with their own controls (PX-073-G14).
    let renamed = std::sync::Arc::clone(saved);
    session.on(SAVED_VIEW_RENAME, ACTIVATE, move |session, _| {
        if let Err(error) = saved_views::lock_saved_views(&renamed).rename(session) {
            eprintln!("srtop: saved view not renamed: {error}");
        }
    });
    let deleted = std::sync::Arc::clone(saved);
    session.on(SAVED_VIEW_DELETE, ACTIVATE, move |session, _| {
        if let Err(error) = saved_views::lock_saved_views(&deleted).delete(session) {
            eprintln!("srtop: saved view not deleted: {error}");
        }
    });
    let (restored, reset) = (std::sync::Arc::clone(saved), std::sync::Arc::clone(view));
    session.on(SAVED_VIEWS_RESTORE, ACTIVATE, move |session, _| {
        let mut views = saved_views::lock_saved_views(&restored);
        let mut view = refresh::lock_view(&reset);
        if let Err(error) = views.restore_defaults(session, &mut view) {
            eprintln!("srtop: default views not restored: {error}");
        }
        view.sync_chrome(session, None);
    });
    if dashboard::is_installed(session) {
        install_saved_view_commands(session, view, saved);
    }
    Ok(())
}

/// Installs the saved views' window commands (PX-073-G14): the toolbar's
/// pop-up, the Saved Views menu and the view-name sheet. Each calls the
/// function its shell button calls ([`install_saved_views`]) on the same
/// saved views; a slot is named by the control, never by the client, and a
/// pop-up choice is one of the slots the server listed.
fn install_saved_view_commands(
    session: &Session,
    view: &refresh::SharedView,
    saved: &saved_views::SharedSavedViews,
) {
    use chrome::*;
    use dashboard::WindowChange;
    // The saved views, then the view: the order every holder takes them.
    let apply = |saved: &saved_views::SharedSavedViews,
                 view: &refresh::SharedView,
                 session: &Session,
                 index: usize,
                 item: NodeId| {
        let mut views = saved_views::lock_saved_views(saved);
        let mut view = refresh::lock_view(view);
        if let Err(error) = views.apply_slot(session, &mut view, index) {
            eprintln!("srtop: saved view not applied: {error}");
        }
        if let Err(error) = views.restate(session, item) {
            eprintln!("srtop: window commands not published: {error}");
        }
        view.sync_chrome(session, None);
    };
    let slot = |index: usize, item: NodeId| {
        let (saved, view) = (std::sync::Arc::clone(saved), std::sync::Arc::clone(view));
        move |session: &Session, _: &srui_protocol::Event| {
            apply(&saved, &view, session, index, item);
        }
    };
    session.on(MV_SAVED_1, VALUE_CHANGED, slot(0, MV_SAVED_1));
    session.on(MV_SAVED_2, VALUE_CHANGED, slot(1, MV_SAVED_2));
    session.on(MV_SAVED_3, VALUE_CHANGED, slot(2, MV_SAVED_3));
    session.on(MV_SAVED_4, VALUE_CHANGED, slot(3, MV_SAVED_4));
    session.on(MV_SAVED_5, VALUE_CHANGED, slot(4, MV_SAVED_5));
    session.on(MV_SAVED_6, VALUE_CHANGED, slot(5, MV_SAVED_6));
    session.on(MV_SAVED_7, VALUE_CHANGED, slot(6, MV_SAVED_7));
    session.on(MV_SAVED_8, VALUE_CHANGED, slot(7, MV_SAVED_8));
    let (chosen_saved, chosen_view) = (std::sync::Arc::clone(saved), std::sync::Arc::clone(view));
    session.on(
        TB_SAVED_VIEW,
        SELECTION_CHANGED,
        move |session, event| match selected_item(event).and_then(saved_slot) {
            Some(index) => apply(&chosen_saved, &chosen_view, session, index, TB_SAVED_VIEW),
            None => {
                let restated =
                    saved_views::lock_saved_views(&chosen_saved).restate(session, TB_SAVED_VIEW);
                if let Err(error) = restated {
                    eprintln!("srtop: window commands not published: {error}");
                }
            }
        },
    );
    // Save as New View… and Rename Active View… open the view-name sheet
    // with an empty name; its Save is the shell's Save as new view or
    // Rename active view, by which of the two opened it.
    let open = |name_use: NameUse| {
        let (saved, view) = (std::sync::Arc::clone(saved), std::sync::Arc::clone(view));
        move |session: &Session, _: &srui_protocol::Event| {
            let mut views = saved_views::lock_saved_views(&saved);
            if let Err(error) = views.set_name_input(session, "") {
                eprintln!("srtop: view name not published: {error}");
            }
            change_window(
                &view,
                session,
                WindowChange::Sheet(Some(Sheet::ViewName(name_use))),
            );
        }
    };
    session.on(MV_SAVED_SAVE, ACTIVATE, open(NameUse::Save));
    session.on(MV_SAVED_RENAME, ACTIVATE, open(NameUse::Rename));
    let (named_saved, named_view) = (std::sync::Arc::clone(saved), std::sync::Arc::clone(view));
    session.on(VIEW_NAME_SAVE, ACTIVATE, move |session, _| {
        let mut views = saved_views::lock_saved_views(&named_saved);
        let mut view = refresh::lock_view(&named_view);
        let name_use = match view.dashboard().and_then(dashboard::Dashboard::sheet) {
            Some(Sheet::ViewName(name_use)) => name_use,
            _ => return,
        };
        // A name that was taken is cleared from the field; a refused one
        // stays, with the reason on the status line, and so does the sheet.
        // It also stays when the settings were saved and not published: Save
        // then only publishes them, and closes it.
        let taken = views.publication_due() || !views.name_input().is_empty();
        let published = match name_use {
            NameUse::Save => views.create(session, &view),
            NameUse::Rename => views.rename(session),
        };
        if let Err(error) = &published {
            eprintln!("srtop: saved view not published: {error}");
        }
        if published.is_ok() && taken && views.name_input().is_empty() {
            if let Err(error) = view.set_window(session, WindowChange::Sheet(None)) {
                eprintln!("srtop: window not published: {error}");
            }
        }
        view.sync_chrome(session, None);
    });
    let (cancelled_saved, cancelled_view) =
        (std::sync::Arc::clone(saved), std::sync::Arc::clone(view));
    session.on(VIEW_NAME_CANCEL, ACTIVATE, move |session, _| {
        let mut views = saved_views::lock_saved_views(&cancelled_saved);
        if let Err(error) = views.set_name_input(session, "") {
            eprintln!("srtop: view name not published: {error}");
        }
        change_window(&cancelled_view, session, WindowChange::Sheet(None));
    });
    // Delete is handed the saved views alone, as the shell's is.
    let deleted_saved = std::sync::Arc::clone(saved);
    session.on(MV_SAVED_DELETE, ACTIVATE, move |session, _| {
        if let Err(error) = saved_views::lock_saved_views(&deleted_saved).delete(session) {
            eprintln!("srtop: saved view not deleted: {error}");
        }
    });
    let (restored_saved, restored_view) =
        (std::sync::Arc::clone(saved), std::sync::Arc::clone(view));
    session.on(MV_SAVED_RESTORE, ACTIVATE, move |session, _| {
        let mut views = saved_views::lock_saved_views(&restored_saved);
        let mut view = refresh::lock_view(&restored_view);
        if let Err(error) = views.restore_defaults(session, &mut view) {
            eprintln!("srtop: default views not restored: {error}");
        }
        view.sync_chrome(session, None);
    });
    // The pop-up and the menu list the views since their controls were
    // published; the view-name sheet's Save follows them.
    refresh::lock_view(view).sync_chrome(session, None);
}

/// One click on `field`'s sort button.
fn sort_clicked(
    view: &std::sync::Mutex<refresh::ProcessView>,
    session: &Session,
    field: catalogue::ProcessField,
) {
    if let Err(error) = refresh::lock_view(view).click_sort(session, field) {
        // A failed transaction leaves the store unchanged and the view holding
        // what the store holds; the click is acknowledged and the next one
        // applies against the order that did commit.
        eprintln!("srtop: sort not published: {error}");
    }
}

/// Creates the complete empty shell in one authoritative commit. It has no
/// source, so its summary says that nothing was sampled and its sort buttons
/// are disabled: there is no collection for them to order.
pub fn initialize(session: &Session) -> Result<(), SessionError> {
    let summary = meters::MeterLayout::default().properties(
        &summary::properties(&summary::summarize(&summary::State::NotStarted)),
        &summary::Properties::new(),
    );
    // No disk or network figure either (PX-055, PX-056): the sections say
    // nothing was sampled.
    let (_, disk_model, disk_nodes) = disks::DiskView::start(disks::unsampled(), 1);
    let (_, network_model, network_nodes) = network::NetworkView::start(network::unsampled(), 1);
    initialize_rows(
        session,
        vec![],
        0,
        STATUS_TEXT,
        &summary,
        &owner::OwnerView::uncollected(),
        false,
        None,
        threads::UNCOLLECTED_STATUS,
        tags::UNCOLLECTED_STATUS,
        (
            &[disk_model, network_model].concat(),
            &[disk_nodes, network_nodes].concat(),
        ),
    )
}

/// Samples the injected source once and publishes its model rows atomically with the shell,
/// labeling the status with the source's own truthful description rather than a fixed
/// fixture string. No process actions are installed.
///
/// The returned view is what a later refresh diffs against; a caller that only
/// wants the one-shot publication can use [`initialize_from_source`].
pub fn start_from_source(
    session: &Session,
    source: &mut impl source::ProcessSource,
) -> Result<(refresh::ProcessView, source::ProcessSnapshot), Box<dyn std::error::Error>> {
    refresh::ProcessView::start(session, source)
}

/// Publishes one snapshot and discards the refresh state.
pub fn initialize_from_source(
    session: &Session,
    source: &mut impl source::ProcessSource,
) -> Result<source::ProcessSnapshot, Box<dyn std::error::Error>> {
    start_from_source(session, source).map(|(_, snapshot)| snapshot)
}

/// The published status line: the source's own truthful description, plus an
/// explicit clause for each way the scan fell short. A complete snapshot is
/// labeled exactly as the source describes itself, so an authoritative empty
/// result and a degraded scan are never the same text and a partial list is
/// never presented as the whole picture (§22.1).
///
/// Each degradation states what actually happened rather than one fixed clause.
/// A root that could not be listed publishes its reason and no record count,
/// because "0 unreadable" there would claim the opposite of the truth: nothing
/// was readable. A scan degraded only in its identity files says that, instead
/// of reporting an unreadable count of zero.
pub fn published_status(source_status: &str, snapshot: &source::ProcessSnapshot) -> String {
    published_status_from(source_status, &ScanReport::of(snapshot))
}

/// Everything about one scan that can reach the status line: counts and fixed
/// categories, never a record's own text (PX-004 review round 7).
///
/// The status is built from exactly this, so the longest status this app can
/// publish is a property of these fields at their widest — which is what
/// [`crate::refresh`] reserves snapshot-frame space for before it chooses how
/// many rows fit. Extracting the report from a snapshot is therefore separate
/// from wording it, so that reserve can be measured against the real builder
/// with every count at `usize::MAX`, instead of against the largest count a test
/// happens to be able to construct.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// Whether this scan fell short at all. A complete scan publishes no clause.
    pub degraded: bool,
    /// Why the enumeration root itself could not be listed, when it could not.
    /// No record count is then published: "0 unreadable" beside an empty table
    /// would claim the opposite of the truth.
    pub root: Option<source::MissingReason>,
    /// Records this scan listed.
    pub listed: usize,
    /// Records that existed and could not be read.
    pub unreadable: usize,
    /// Entries this scan listed but never read, its own record bound reached.
    pub capped: usize,
    /// Whether a global identity file could not be read.
    pub identity_incomplete: bool,
}

impl ScanReport {
    /// What `snapshot` says about its own shortfalls.
    pub fn of(snapshot: &source::ProcessSnapshot) -> Self {
        let source::Completeness::Incomplete { skipped, issues } = &snapshot.completeness else {
            return Self::default();
        };
        Self {
            degraded: true,
            root: issues
                .iter()
                .find(|issue| issue.scope == source::IssueScope::Root)
                .map(|issue| issue.reason),
            listed: snapshot.records.len(),
            unreadable: skipped.count(),
            // Records omitted by the collector's own bound were never read:
            // publishing them as unreadable would claim a read failure or a
            // permission problem that never happened.
            capped: snapshot.capped.count(),
            identity_incomplete: issues.iter().any(|issue| {
                matches!(
                    issue.scope,
                    source::IssueScope::HostIdentity
                        | source::IssueScope::BootIdentity
                        | source::IssueScope::PidNamespace
                )
            }),
        }
    }
}

/// The published status of a scan that reported `scan`.
pub fn published_status_from(source_status: &str, scan: &ScanReport) -> String {
    let label = bounded(source_status, MAX_SOURCE_STATUS_BYTES);
    if !scan.degraded {
        return label;
    }
    let mut clauses = vec!["incomplete scan".to_string()];
    if let Some(root) = scan.root {
        clauses.push(format!("process list unavailable: {}", root.describe()));
    } else {
        let listed = scan.listed;
        clauses.push(format!("{listed} {} listed", plural(listed)));
        if scan.unreadable > 0 {
            clauses.push(format!("{} unreadable", scan.unreadable));
        }
    }
    if scan.capped > 0 {
        clauses.push(format!("{} beyond the record limit", scan.capped));
    }
    if scan.identity_incomplete {
        clauses.push("host identity incomplete".to_string());
    }
    format!("{label} · {}", clauses.join(" · "))
}

/// The most of a source's own status label the published status carries, in
/// encoded bytes (PX-004 review round 7).
///
/// A label is source-owned text of no fixed length, and the published status is
/// charged against the catch-up snapshot frame *before* the rows are, so an
/// unbounded label would be an unbounded charge against the row budget — the
/// same defect as charging a degraded scan's own clauses against it. Bounding
/// the label is what makes the longest status this app can publish a constant.
pub const MAX_SOURCE_STATUS_BYTES: usize = 256;

/// The widest label [`published_status`] can emit: [`MAX_SOURCE_STATUS_BYTES`]
/// plus the ellipsis that marks a label as cut.
pub const MAX_PUBLISHED_LABEL_BYTES: usize = MAX_SOURCE_STATUS_BYTES + ELLIPSIS.len_utf8();

/// Marks text this app had to cut. Never a character a source supplied.
const ELLIPSIS: char = '…';

/// `text`, cut to at most `limit` encoded bytes at a character boundary and
/// marked with [`ELLIPSIS`] when it was cut.
///
/// Cutting is marked rather than silent, and the mark is this app's own
/// character. The cut is by encoded bytes because the budget it protects is a
/// byte budget, and it lands on a character boundary because a `String` may not
/// hold half a code point.
pub(crate) fn bounded(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut cut = String::with_capacity(end + ELLIPSIS.len_utf8());
    cut.push_str(&text[..end]);
    cut.push(ELLIPSIS);
    cut
}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        "process"
    } else {
        "processes"
    }
}

/// Publishes the shell, its system summary, its sort controls and `items` in
/// one transaction.
///
/// `sort_enabled` enables the sort buttons, which a shell with a source does
/// and an uncollected one does not: sorting a table that samples nothing has
/// no meaning, and a disabled control is refused by event validation (§7.4)
/// rather than merely discouraged. No button is marked active: until the first
/// click the rows are in their source's order, as before sorting existed.
///
/// `items` must already be bounded to what one catch-up snapshot of the
/// resulting model can carry: this is the start path, and a client that
/// attaches to this session at any later moment is brought up by a single
/// snapshot transaction of exactly this model (§18, §26). The bound is applied
/// where the rows are chosen, by `refresh::ProcessView::start`, because only
/// there can the status honestly say how many rows were left out.
///
/// `collected` is how many rows were projected before that bound (PX-018),
/// so the first filter status says how many of them are shown, worded exactly
/// as the view states it later.
///
/// `sampling` is the collecting view's sampling state (PX-015), or `None` for
/// the shell that collects nothing, whose sampling controls are disabled.
///
/// `threads_status` is the threads status (PX-019) for `items`, and
/// `tags_status` the tags status (PX-020).
///
/// `sections` are the operations [`disks::DiskView::start`] (PX-055) and
/// [`network::NetworkView::start`] (PX-056) returned, in that order: those
/// that create the device tables' models with their rows, and those that
/// create the disk and network activity sections' nodes.
// One commit's worth of shell state; each argument is a separate part of it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn initialize_rows(
    session: &Session,
    items: Vec<srui_semantic_tree::ModelItem>,
    collected: usize,
    status: &str,
    summary: &summary::Properties,
    owner: &owner::OwnerView,
    sort_enabled: bool,
    sampling: Option<&sampling::Sampling>,
    threads_status: &str,
    tags_status: &str,
    sections: (&[Operation], &[Operation]),
) -> Result<(), SessionError> {
    let (sampling_view, interval_text) = match sampling {
        Some(sampling) => (sampling.view(), sampling.input().to_string()),
        None => (sampling::SamplingView::uncollected(), String::new()),
    };
    let sampling_enabled = sampling.is_some();
    // §26 bounds the items in a single model mutation batch, and a live host can
    // hold more processes than that bound. The rows are therefore published as
    // consecutive bounded batches inside the one transaction that creates the
    // shell, so a large snapshot still arrives atomically instead of aborting
    // initialization.
    //
    // The batch must satisfy both bounds: this store's own limit, read before the
    // transaction opens because the session lock is held for the closure's
    // duration, and the wire default every conforming decoder enforces. A
    // session minted with a raised local limit would otherwise emit a
    // MODEL_INSERT that every client rejects at decode.
    let batch = session
        .with_store(|store| store.limits().max_items_per_model_operation)
        .clamp(1, srui_semantic_tree::DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION);
    session.transaction(|ui| {
        ui.apply_op(&Operation::create_model(MODEL, TypeRef::TABLE, 0))?;
        // The process tree's model starts empty: the table shows the rows
        // until the view switch moves them (PX-018).
        ui.apply_op(&Operation::create_model(TREE_MODEL, TypeRef::TREE, 0))?;
        // The device tables' models and their rows (PX-055, PX-056).
        for operation in sections.0 {
            ui.apply_op(operation)?;
        }
        for (batch_index, chunk) in items.chunks(batch).enumerate() {
            ui.apply_op(&Operation::model_insert(
                MODEL,
                (batch_index * batch) as u64,
                chunk.to_vec(),
            ))?;
        }
        Surface::builder(SURFACE).label(TITLE).create(ui)?;
        Column::builder(COLUMN)
            .parent(SURFACE)
            .spacing_role(SpacingRole::Normal)
            .padding_role(PaddingRole::Normal)
            .grow(1.0)
            .create(ui)?;
        Text::builder(HEADING)
            .parent(COLUMN)
            .text(TITLE)
            .role(TextRole::Heading)
            .create(ui)?;
        Text::builder(STATUS)
            .parent(COLUMN)
            .text(status)
            .role(TextRole::Status)
            .create(ui)?;
        ui.set(STATUS, READ_ONLY, true)?;
        // The system summary, between the status line and the filter controls:
        // standard Text and Progress nodes only (PX-007), in the default
        // meter layout (PX-070), then the memory detail's Column of Text
        // lines (PX-054), and the meter layout controls under them.
        // `summary` is already that layout's properties, the detail's
        // lines among them. The disk activity section (PX-055) and the
        // network activity section (PX-056) follow the memory detail.
        let meter_layout = meters::MeterLayout::default();
        for operation in meters::create_operations(&meter_layout, summary)
            .into_iter()
            .chain(summary::memory_detail_create_operations(summary))
            .chain(sections.1.iter().cloned())
            .chain(meters::create_control_operations(
                &meter_layout,
                sort_enabled,
            ))
        {
            ui.apply_op(&operation)?;
        }
        // The sampling controls, under the summary whose freshness they
        // govern: standard Buttons, a TextInput and a status Text in a Row
        // (PX-015). The status says whether the view is live or paused.
        Row::builder(SAMPLING_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        Button::builder(SAMPLING_PAUSE)
            .parent(SAMPLING_ROW)
            .label(sampling_view.pause_label.as_str())
            .create(ui)?;
        ui.set(SAMPLING_PAUSE, ENABLED, sampling_enabled)?;
        Button::builder(SAMPLING_REFRESH)
            .parent(SAMPLING_ROW)
            .label(sampling::REFRESH_LABEL)
            .create(ui)?;
        ui.set(
            SAMPLING_REFRESH,
            ENABLED,
            sampling_enabled && sampling_view.refresh_enabled,
        )?;
        TextInput::builder(INTERVAL_INPUT)
            .parent(SAMPLING_ROW)
            .label(sampling::INTERVAL_LABEL)
            .placeholder(sampling::INTERVAL_PLACEHOLDER)
            .value(interval_text.as_str())
            .role(InputRole::Plain)
            .accessible_description(sampling::INTERVAL_DESCRIPTION)
            .create(ui)?;
        ui.set(INTERVAL_INPUT, ENABLED, sampling_enabled)?;
        Button::builder(INTERVAL_APPLY)
            .parent(SAMPLING_ROW)
            .label(sampling::INTERVAL_APPLY_LABEL)
            .create(ui)?;
        ui.set(INTERVAL_APPLY, ENABLED, sampling_enabled)?;
        Text::builder(SAMPLING_STATUS)
            .parent(SAMPLING_ROW)
            .text(sampling_view.status.as_str())
            .role(if sampling_enabled {
                TextRole::Status
            } else {
                TextRole::Caption
            })
            .create(ui)?;
        // The filter controls: standard TextInput and Text caption in a Row,
        // between the system summary and the sort controls (PX-010).
        Row::builder(FILTER_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        TextInput::builder(FILTER_INPUT)
            .parent(FILTER_ROW)
            .label(FILTER_LABEL)
            .placeholder(FILTER_PLACEHOLDER)
            .value("")
            .role(InputRole::Search)
            .accessible_description(FILTER_DESCRIPTION)
            .create(ui)?;
        ui.set(FILTER_INPUT, ENABLED, sort_enabled)?;
        // `collected` rows were projected and `items` are those the
        // publishable ceiling kept, worded exactly as the view states it
        // (PX-018).
        let initial_filter_status = if sort_enabled {
            filter::FilterQuery::default().format_committed_status(
                filter::FilterGeneration::INITIAL,
                items.len(),
                collected.max(items.len()),
                collected.max(items.len()),
            )
        } else {
            UNCOLLECTED_FILTER_STATUS.to_string()
        };
        Text::builder(FILTER_STATUS)
            .parent(FILTER_ROW)
            .text(initial_filter_status)
            .role(if sort_enabled {
                TextRole::Status
            } else {
                TextRole::Caption
            })
            .create(ui)?;
        // The user filter and PID set: standard Buttons, TextInputs and a
        // status Text in a Row, between the filter controls and the search
        // controls (PX-012). Every visible user is shown until one is chosen,
        // so "All visible users" starts disabled.
        Row::builder(OWNER_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        for (button, label, enabled) in [
            (OWNER_MINE, OWNER_MINE_LABEL, sort_enabled && owner.mine),
            (OWNER_ALL, OWNER_ALL_LABEL, sort_enabled && owner.all),
        ] {
            Button::builder(button)
                .parent(OWNER_ROW)
                .label(label)
                .create(ui)?;
            ui.set(button, ENABLED, enabled)?;
        }
        for (input, label, placeholder, description) in [
            (
                OWNER_INPUT,
                OWNER_LABEL,
                OWNER_PLACEHOLDER,
                OWNER_DESCRIPTION,
            ),
            (
                PID_SET_INPUT,
                PID_SET_LABEL,
                PID_SET_PLACEHOLDER,
                PID_SET_DESCRIPTION,
            ),
        ] {
            TextInput::builder(input)
                .parent(OWNER_ROW)
                .label(label)
                .placeholder(placeholder)
                .value("")
                .role(InputRole::Plain)
                .accessible_description(description)
                .create(ui)?;
            ui.set(input, ENABLED, sort_enabled)?;
        }
        Text::builder(OWNER_STATUS)
            .parent(OWNER_ROW)
            .text(owner.status.as_str())
            .role(if sort_enabled {
                TextRole::Status
            } else {
                TextRole::Caption
            })
            .create(ui)?;
        // The search controls: standard TextInputs, Buttons and a status Text in
        // a Row, between the filter controls and the sort controls (PX-011).
        // Search locates rows and hides none; its buttons start disabled
        // because nothing has been searched for yet.
        let search = search::SearchView::initial(sort_enabled);
        Row::builder(SEARCH_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        TextInput::builder(SEARCH_INPUT)
            .parent(SEARCH_ROW)
            .label(SEARCH_LABEL)
            .placeholder(SEARCH_PLACEHOLDER)
            .value("")
            .role(InputRole::Search)
            .accessible_description(SEARCH_DESCRIPTION)
            .create(ui)?;
        ui.set(SEARCH_INPUT, ENABLED, sort_enabled)?;
        for (button, label, enabled) in [
            (SEARCH_PREVIOUS, SEARCH_PREVIOUS_LABEL, search.previous),
            (SEARCH_NEXT, SEARCH_NEXT_LABEL, search.next),
        ] {
            Button::builder(button)
                .parent(SEARCH_ROW)
                .label(label)
                .create(ui)?;
            ui.set(button, ENABLED, enabled)?;
        }
        TextInput::builder(PID_INPUT)
            .parent(SEARCH_ROW)
            .label(PID_LABEL)
            .placeholder(PID_PLACEHOLDER)
            .value("")
            .role(InputRole::Plain)
            .accessible_description(PID_DESCRIPTION)
            .create(ui)?;
        ui.set(PID_INPUT, ENABLED, sort_enabled)?;
        Button::builder(PID_GO)
            .parent(SEARCH_ROW)
            .label(PID_GO_LABEL)
            .create(ui)?;
        ui.set(PID_GO, ENABLED, search.go)?;
        Text::builder(SEARCH_STATUS)
            .parent(SEARCH_ROW)
            .text(search.status)
            .role(if sort_enabled {
                TextRole::Status
            } else {
                TextRole::Caption
            })
            .create(ui)?;
        // The sort controls: standard Buttons in a Row, one per catalogued
        // column, whose labels state the active order and whose activation is
        // the only client input this app handles (PX-009).
        Row::builder(SORT_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        for (button, field) in SORT_BUTTONS {
            Button::builder(button)
                .parent(SORT_ROW)
                .label(sort::sort_button_label(field, None))
                .create(ui)?;
            ui.set(button, ENABLED, sort_enabled)?;
        }
        // The column chooser: standard Buttons in a Row, whose labels state
        // what a click does to the default layout the table starts with
        // (PX-068). Like the sort buttons, they are disabled while nothing is
        // collected.
        let layout = catalogue::ColumnLayout::default();
        Row::builder(COLUMN_CHOOSER_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        for (button, action) in COLUMN_CHOOSER_BUTTONS {
            Button::builder(button)
                .parent(COLUMN_CHOOSER_ROW)
                .label(action.label(&layout))
                .create(ui)?;
            ui.set(button, ENABLED, sort_enabled && action.enabled(&layout))?;
        }
        // The follow controls (PX-017): a standard checkbox Toggle and a
        // status Text in a Row above the table they act on. Follow starts off.
        let follow = follow::FollowView::initial(sort_enabled);
        Row::builder(FOLLOW_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        Toggle::checkbox(FOLLOW_TOGGLE)
            .parent(FOLLOW_ROW)
            .label(follow::FOLLOW_LABEL)
            .value(follow.checked)
            .accessible_description(follow::FOLLOW_DESCRIPTION)
            .create(ui)?;
        ui.set(FOLLOW_TOGGLE, ENABLED, sort_enabled)?;
        Text::builder(FOLLOW_STATUS)
            .parent(FOLLOW_ROW)
            .text(follow.status.as_str())
            .role(if sort_enabled {
                TextRole::Status
            } else {
                TextRole::Caption
            })
            .create(ui)?;
        // The view switch (PX-018): a standard checkbox Toggle and a status
        // Text in a Row above the collections. The table is shown first.
        Row::builder(VIEW_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        Toggle::checkbox(VIEW_TOGGLE)
            .parent(VIEW_ROW)
            .label(VIEW_LABEL)
            .value(false)
            .accessible_description(VIEW_DESCRIPTION)
            .create(ui)?;
        ui.set(VIEW_TOGGLE, ENABLED, sort_enabled)?;
        Text::builder(VIEW_STATUS)
            .parent(VIEW_ROW)
            .text(if sort_enabled {
                refresh::TABLE_VIEW_STATUS
            } else {
                refresh::UNCOLLECTED_VIEW_STATUS
            })
            .role(if sort_enabled {
                TextRole::Status
            } else {
                TextRole::Caption
            })
            .create(ui)?;
        // The thread controls (PX-019): two standard checkbox Toggles and a
        // status Text in a Row above the collections. User threads start
        // hidden and kernel threads shown, the collection as it was before.
        let settings = threads::ThreadSettings::default();
        Row::builder(THREADS_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        for (toggle, label, description, value) in [
            (
                USER_THREADS_TOGGLE,
                threads::USER_THREADS_LABEL,
                threads::USER_THREADS_DESCRIPTION,
                settings.user,
            ),
            (
                KERNEL_THREADS_TOGGLE,
                threads::KERNEL_THREADS_LABEL,
                threads::KERNEL_THREADS_DESCRIPTION,
                settings.kernel,
            ),
        ] {
            Toggle::checkbox(toggle)
                .parent(THREADS_ROW)
                .label(label)
                .value(value)
                .accessible_description(description)
                .create(ui)?;
            ui.set(toggle, ENABLED, sort_enabled)?;
        }
        Text::builder(THREADS_STATUS)
            .parent(THREADS_ROW)
            .text(threads_status)
            .role(if sort_enabled {
                TextRole::Status
            } else {
                TextRole::Caption
            })
            .create(ui)?;
        // The tag controls (PX-020): three standard Buttons and a status Text
        // in a Row above the collections. Nothing starts tagged.
        Row::builder(TAGS_ROW)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        for (button, label, description) in [
            (
                TAG_TOGGLE,
                tags::TAG_TOGGLE_LABEL,
                tags::TAG_TOGGLE_DESCRIPTION,
            ),
            (
                TAG_DESCENDANTS,
                tags::TAG_DESCENDANTS_LABEL,
                tags::TAG_DESCENDANTS_DESCRIPTION,
            ),
            (
                TAGS_CLEAR,
                tags::TAGS_CLEAR_LABEL,
                tags::TAGS_CLEAR_DESCRIPTION,
            ),
        ] {
            Button::builder(button)
                .parent(TAGS_ROW)
                .label(label)
                .accessible_description(description)
                .create(ui)?;
            ui.set(button, ENABLED, sort_enabled)?;
        }
        Text::builder(TAGS_STATUS)
            .parent(TAGS_ROW)
            .text(tags_status)
            .role(if sort_enabled {
                TextRole::Status
            } else {
                TextRole::Caption
            })
            .create(ui)?;
        Table::builder(TABLE)
            .parent(COLUMN)
            .model_ref(MODEL)
            // Headings come from the same catalogued column list the cells
            // are built from, so a column cannot be labeled as something other
            // than what the server published into it (PX-005, PX-042).
            .columns(refresh::column_headings(&layout))
            // Each column's catalogued unit and sensitivity, parallel to the
            // headings (PX-094): what a client export labels and redacts by.
            .column_units(refresh::column_units(&layout))
            .column_sensitivities(refresh::column_sensitivities(&layout))
            // A native selection, local presentation state (§22.5) the client
            // anchors to item IDs, so it follows its process when the rows are
            // reordered (PX-009). A user's selection is reported to the
            // inspector (PX-013), which describes the row and never selects
            // one. An explicit search promotes its match to the table's
            // semantic selection (PX-011, PX-011-G01), which the client
            // selects and reveals; a later user click stays local. While
            // follow is on (PX-017), the followed row is promoted again each
            // time it changes row, and only then.
            .selection_mode(SelectionMode::Single)
            .label("Processes")
            .grow(1.0)
            .create(ui)?;
        ui.set(TABLE, READ_ONLY, true)?;
        // The process tree (PX-018): the same rows as a forest, over its own
        // model, collapsed out of the layout until the view switch shows it.
        // Its headings are created with it, so a client mounts it with every
        // column, the outline column first and the parent column last.
        Tree::builder(TREE)
            .parent(COLUMN)
            .model_ref(TREE_MODEL)
            .columns(refresh::tree_headings(&layout))
            .column_units(refresh::tree_column_units(&layout))
            .column_sensitivities(refresh::tree_column_sensitivities(&layout))
            .selection_mode(SelectionMode::Single)
            .label("Process tree")
            .grow(1.0)
            .visibility(Visibility::Collapsed)
            .create(ui)?;
        ui.set(TREE, READ_ONLY, true)?;
        // The inspector: standard status Texts in a Column under the table
        // (PX-013). It starts with nothing selected.
        let inspector = inspector::InspectorView::initial(sort_enabled);
        Column::builder(INSPECTOR)
            .parent(COLUMN)
            .spacing_role(SpacingRole::Tight)
            .accessible_description(INSPECTOR_DESCRIPTION)
            .create(ui)?;
        for (node, text) in [
            (INSPECTOR_STATUS, &inspector.status),
            (INSPECTOR_PROCESS, &inspector.process),
            (INSPECTOR_DETAILS, &inspector.details),
            (INSPECTOR_METRICS, &inspector.metrics),
        ] {
            Text::builder(node)
                .parent(INSPECTOR)
                .text(text.as_str())
                .role(if sort_enabled && node == INSPECTOR_STATUS {
                    TextRole::Status
                } else {
                    TextRole::Caption
                })
                .create(ui)?;
        }
        // The recorded history (PX-090): off until the instance turns it on.
        Text::builder(INSPECTOR_HISTORY)
            .parent(INSPECTOR)
            .text(history::OFF_LINE)
            .role(TextRole::Caption)
            .create(ui)?;
        // The command line (PX-014): the standard selectable text, read-only,
        // which the generic client renders as a non-editable, selectable
        // native text view (§22.4). Its text is plain: no annotation, link or
        // action, so a server path is never a local file action (§26).
        RichText::builder(INSPECTOR_COMMAND)
            .parent(INSPECTOR)
            .text(inspector.command.as_str())
            .label(INSPECTOR_COMMAND_LABEL)
            .accessible_description(INSPECTOR_COMMAND_DESCRIPTION)
            .read_only(true)
            .create(ui)?;
        // The keyboard shortcuts (PX-016), on controls created above, in the
        // same commit, so no client ever sees the shell without them.
        for (node, shortcut) in KEYBOARD_SHORTCUTS {
            ui.set(node, PropertyRef::SHORTCUT, shortcut)?;
        }
        Ok(())
    })?;
    Ok(())
}

/// Deterministic fixture mutation: scalar properties only, preserving every node ID.
pub fn update_title(session: &Session, title: &str) -> Result<(), SessionError> {
    session.transaction(|ui| {
        ui.set(SURFACE, LABEL, title)?;
        ui.set(HEADING, TEXT, title)?;
        Ok(())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use source::{
        Completeness, EnumerationIssue, IssueScope, MissingReason, ProcessSource, SkippedRecords,
    };

    /// The completeness of a scan that could not read `pids`, naming each one,
    /// exactly as a real scan records them.
    fn denied(pids: &[u32]) -> Completeness {
        let mut skipped = SkippedRecords::with_limit(pids.len());
        let mut issues = Vec::new();
        for pid in pids {
            skipped.record(*pid);
            issues.push(EnumerationIssue {
                scope: IssueScope::Process(*pid),
                reason: MissingReason::Denied,
                detail: "denied".into(),
            });
        }
        Completeness::from_scan(skipped, issues)
    }

    fn empty_snapshot(completeness: Completeness) -> source::ProcessSnapshot {
        let mut snapshot = source::FakeProcessSource.snapshot();
        snapshot.records.clear();
        snapshot.completeness = completeness;
        snapshot
    }

    #[test]
    fn authoritative_empty_and_incomplete_scans_are_distinct_states() {
        let label = source::FAKE_STATUS_TEXT;
        // A complete scan is labeled exactly as the source describes itself.
        assert_eq!(
            published_status(label, &empty_snapshot(Completeness::Complete)),
            label
        );
        assert_eq!(
            published_status(label, &source::FakeProcessSource.snapshot()),
            label
        );
        let degraded = denied(&[7, 8, 9, 10]);
        // An empty degraded scan never reads like an authoritative empty result.
        let empty_but_degraded = published_status(label, &empty_snapshot(degraded.clone()));
        assert_eq!(
            empty_but_degraded,
            format!("{label} · incomplete scan · 0 processes listed · 4 unreadable")
        );
        assert_ne!(
            empty_but_degraded,
            published_status(label, &empty_snapshot(Completeness::Complete))
        );
        let mut partial = source::FakeProcessSource.snapshot();
        partial.completeness = degraded;
        assert_eq!(
            published_status(label, &partial),
            format!("{label} · incomplete scan · 3 processes listed · 4 unreadable")
        );
        let mut single = empty_snapshot(denied(&[7]));
        single.records = source::FakeProcessSource.snapshot().records;
        single.records.truncate(1);
        assert_eq!(
            published_status(label, &single),
            format!("{label} · incomplete scan · 1 process listed · 1 unreadable")
        );
    }

    #[test]
    fn a_scan_that_read_nothing_never_publishes_a_count_of_zero_unreadable() {
        let label = source::FAKE_STATUS_TEXT;
        // The root itself could not be listed: no record was even reached, so
        // `skipped` is legitimately 0 and "0 unreadable" would read as "every
        // process was readable" beside an empty table.
        let unlistable = empty_snapshot(Completeness::from_scan(
            SkippedRecords::unenumerable(),
            vec![EnumerationIssue {
                scope: IssueScope::Root,
                reason: MissingReason::Unavailable,
                detail: "/proc: No such file or directory (os error 2)".into(),
            }],
        ));
        let published = published_status(label, &unlistable);
        assert_eq!(
            published,
            format!("{label} · incomplete scan · process list unavailable: unavailable")
        );
        assert!(!published.contains("unreadable"), "{published}");
        let denied_root = empty_snapshot(Completeness::from_scan(
            SkippedRecords::unenumerable(),
            vec![EnumerationIssue {
                scope: IssueScope::Root,
                reason: MissingReason::Denied,
                detail: "/proc: Permission denied (os error 13)".into(),
            }],
        ));
        assert_eq!(
            published_status(label, &denied_root),
            format!("{label} · incomplete scan · process list unavailable: permission denied")
        );
        // Only the identity files were unreadable: every listed record is real,
        // and nothing was skipped, so no unreadable count is published either.
        let mut identity_only = source::FakeProcessSource.snapshot();
        identity_only.completeness = Completeness::from_scan(
            SkippedRecords::none(),
            vec![EnumerationIssue {
                scope: IssueScope::BootIdentity,
                reason: MissingReason::Unavailable,
                detail: "sys/kernel/random/boot_id: unavailable".into(),
            }],
        );
        let published = published_status(label, &identity_only);
        assert_eq!(
            published,
            format!("{label} · incomplete scan · 3 processes listed · host identity incomplete")
        );
        assert!(!published.contains("unreadable"), "{published}");
    }

    #[test]
    fn empty_shell_has_exact_structure_and_no_action_or_terminal_nodes() {
        let session = Session::mint();
        initialize(&session).unwrap();
        assert_eq!(session.current_revision(), 1);
        session.with_store(|store| {
            // The five shell nodes, the fourteen of the system summary
            // (PX-007), the three of the filter bar (PX-010), the sort row
            // with its four buttons (PX-009), the column chooser's row with
            // its thirteen buttons (PX-068), the seven search controls
            // (PX-011), the six user-filter controls (PX-012) and the six of
            // the inspector (PX-013, and its command line since PX-014) and
            // the six sampling controls (PX-015) and the three follow
            // controls (PX-017) and the view switch's row, toggle and
            // status and the process tree (PX-018) and the thread controls'
            // row, two toggles and status (PX-019) and the tag controls' row,
            // three buttons and status (PX-020).
            // PX-070: the summary's row of meter groups, two group columns
            // and hidden meters' container, and the meter layout controls'
            // row, twenty-three buttons and status.
            // PX-054: the memory detail's column and its five lines.
            // PX-055: the disk activity section's column, three lines and
            // device table.
            // PX-056: the network activity section's column, three lines
            // and interface table.
            // PX-090: the inspector's history line.
            assert_eq!(store.node_count(), 128);
            assert_eq!(SHELL_NODE_COUNT, 128);
            assert_eq!(shell_node_ids().count(), SHELL_NODE_COUNT);
            assert!(shell_node_ids().all(|id| store.get_node(id).is_some()));
            // A shell that samples nothing has nothing to tag, and says so
            // (PX-020).
            assert_eq!(
                store.children_of(TAGS_ROW),
                Some([TAG_TOGGLE, TAG_DESCENDANTS, TAGS_CLEAR, TAGS_STATUS].as_slice())
            );
            for (button, label) in [
                (TAG_TOGGLE, tags::TAG_TOGGLE_LABEL),
                (TAG_DESCENDANTS, tags::TAG_DESCENDANTS_LABEL),
                (TAGS_CLEAR, tags::TAGS_CLEAR_LABEL),
            ] {
                let node = store.get_node(button).unwrap();
                assert_eq!(node.node_type, TypeRef::BUTTON);
                assert_eq!(node.get_property(LABEL), Some(&Value::String(label.into())));
                assert_eq!(node.get_property(ENABLED), Some(&Value::Bool(false)));
            }
            assert_eq!(
                store.get_node(TAGS_STATUS).unwrap().get_property(TEXT),
                Some(&Value::String(tags::UNCOLLECTED_STATUS.into()))
            );
            // A shell that samples nothing has no tasks to choose, and says
            // so (PX-019).
            assert_eq!(
                store.children_of(THREADS_ROW),
                Some([USER_THREADS_TOGGLE, KERNEL_THREADS_TOGGLE, THREADS_STATUS].as_slice())
            );
            for (toggle, label, value) in [
                (USER_THREADS_TOGGLE, threads::USER_THREADS_LABEL, false),
                (KERNEL_THREADS_TOGGLE, threads::KERNEL_THREADS_LABEL, true),
            ] {
                let node = store.get_node(toggle).unwrap();
                assert_eq!(node.get_property(LABEL), Some(&Value::String(label.into())));
                assert_eq!(node.get_property(VALUE), Some(&Value::Bool(value)));
                assert_eq!(node.get_property(ENABLED), Some(&Value::Bool(false)));
            }
            assert_eq!(
                store.get_node(THREADS_STATUS).unwrap().get_property(TEXT),
                Some(&Value::String(threads::UNCOLLECTED_STATUS.into()))
            );
            // A shell that samples nothing has nothing to follow, and says so
            // (PX-017).
            assert_eq!(
                store.children_of(FOLLOW_ROW),
                Some([FOLLOW_TOGGLE, FOLLOW_STATUS].as_slice())
            );
            let toggle = store.get_node(FOLLOW_TOGGLE).unwrap();
            assert_eq!(
                toggle.get_property(LABEL),
                Some(&Value::String(follow::FOLLOW_LABEL.into()))
            );
            assert_eq!(toggle.get_property(VALUE), Some(&Value::Bool(false)));
            assert_eq!(toggle.get_property(ENABLED), Some(&Value::Bool(false)));
            assert_eq!(
                store.get_node(FOLLOW_STATUS).unwrap().get_property(TEXT),
                Some(&Value::String(follow::UNCOLLECTED_FOLLOW_STATUS.into()))
            );
            assert_eq!(
                store.children_of(SAMPLING_ROW),
                Some(
                    [
                        SAMPLING_PAUSE,
                        SAMPLING_REFRESH,
                        INTERVAL_INPUT,
                        INTERVAL_APPLY,
                        SAMPLING_STATUS
                    ]
                    .as_slice()
                )
            );
            // A shell that samples nothing has no sampling to pause, refresh
            // or retime, and says so (PX-015).
            for node in [
                SAMPLING_PAUSE,
                SAMPLING_REFRESH,
                INTERVAL_INPUT,
                INTERVAL_APPLY,
            ] {
                assert_eq!(
                    store.get_node(node).unwrap().get_property(ENABLED),
                    Some(&Value::Bool(false))
                );
            }
            assert_eq!(
                store.get_node(SAMPLING_STATUS).unwrap().get_property(TEXT),
                Some(&Value::String(sampling::UNCOLLECTED_SAMPLING_STATUS.into()))
            );
            assert_eq!(
                store.children_of(INSPECTOR),
                Some(
                    [
                        INSPECTOR_STATUS,
                        INSPECTOR_PROCESS,
                        INSPECTOR_DETAILS,
                        INSPECTOR_METRICS,
                        INSPECTOR_HISTORY,
                        INSPECTOR_COMMAND
                    ]
                    .as_slice()
                )
            );
            let command = store.get_node(INSPECTOR_COMMAND).unwrap();
            assert_eq!(command.node_type, TypeRef::RICHTEXT);
            assert_eq!(command.get_property(READ_ONLY), Some(&Value::Bool(true)));
            assert_eq!(store.root_ids(), &[SURFACE]);
            assert_eq!(store.children_of(SURFACE), Some([COLUMN].as_slice()));
            assert_eq!(
                store.children_of(COLUMN),
                Some(
                    [
                        HEADING,
                        STATUS,
                        summary::SUMMARY,
                        summary::MEMORY_DETAIL,
                        disks::DISKS,
                        network::NETWORK,
                        crate::METER_CONTROLS_ROW,
                        SAMPLING_ROW,
                        FILTER_ROW,
                        OWNER_ROW,
                        SEARCH_ROW,
                        SORT_ROW,
                        COLUMN_CHOOSER_ROW,
                        FOLLOW_ROW,
                        VIEW_ROW,
                        THREADS_ROW,
                        TAGS_ROW,
                        TABLE,
                        TREE,
                        INSPECTOR
                    ]
                    .as_slice()
                )
            );
            // PX-055: the disk activity section is a Column of three Text
            // lines and a read-only Table over its own empty model, whose
            // headings are the catalogued device columns; nothing was
            // sampled, so neither line states a figure.
            assert_eq!(
                store.children_of(disks::DISKS),
                Some(
                    [
                        disks::DISK_SCOPE,
                        disks::DISK_TOTAL,
                        disks::DISK_DEVICES,
                        disks::DISK_TABLE
                    ]
                    .as_slice()
                )
            );
            assert_eq!(
                store.get_node(disks::DISKS).unwrap().node_type,
                TypeRef::COLUMN
            );
            for line in [disks::DISK_TOTAL, disks::DISK_DEVICES] {
                let node = store.get_node(line).unwrap();
                assert_eq!(node.node_type, TypeRef::TEXT);
                let Some(Value::String(text)) = node.get_property(TEXT) else {
                    panic!("disk line {line:?} carries no text")
                };
                assert!(text.ends_with(": Not sampled"), "{text}");
                assert!(!text.chars().any(|c| c.is_ascii_digit()), "{text}");
            }
            let disk_table = store.get_node(disks::DISK_TABLE).unwrap();
            assert_eq!(disk_table.node_type, TypeRef::TABLE);
            assert_eq!(disk_table.model_ref(), Some(disks::DISK_MODEL));
            assert_eq!(disk_table.get_property(READ_ONLY), Some(&Value::Bool(true)));
            assert_eq!(
                disk_table.get_property(COLUMNS),
                Some(&Value::List(disks::headings()))
            );
            assert_eq!(store.get_model(disks::DISK_MODEL).unwrap().item_count, 0);
            // PX-056: the network activity section likewise: three lines that
            // state nothing and a read-only Table over its own empty model,
            // headed by the catalogued interface columns.
            assert_eq!(
                store.children_of(network::NETWORK),
                Some(
                    [
                        network::NETWORK_SCOPE,
                        network::NETWORK_TOTAL,
                        network::NETWORK_INTERFACES,
                        network::NETWORK_TABLE
                    ]
                    .as_slice()
                )
            );
            for line in [network::NETWORK_TOTAL, network::NETWORK_INTERFACES] {
                let node = store.get_node(line).unwrap();
                assert_eq!(node.node_type, TypeRef::TEXT);
                let Some(Value::String(text)) = node.get_property(TEXT) else {
                    panic!("network line {line:?} carries no text")
                };
                assert!(text.ends_with(": Not sampled"), "{text}");
                assert!(!text.chars().any(|c| c.is_ascii_digit()), "{text}");
            }
            let network_table = store.get_node(network::NETWORK_TABLE).unwrap();
            assert_eq!(network_table.node_type, TypeRef::TABLE);
            assert_eq!(network_table.model_ref(), Some(network::NETWORK_MODEL));
            assert_eq!(
                network_table.get_property(READ_ONLY),
                Some(&Value::Bool(true))
            );
            assert_eq!(
                network_table.get_property(COLUMNS),
                Some(&Value::List(network::headings()))
            );
            assert_eq!(
                store.get_model(network::NETWORK_MODEL).unwrap().item_count,
                0
            );
            // PX-054: the memory detail is a Column of five Text lines, each
            // saying that nothing was sampled, and nothing else.
            assert_eq!(
                store.children_of(summary::MEMORY_DETAIL),
                Some(summary::MEMORY_DETAIL_LINES.as_slice())
            );
            assert_eq!(
                store.get_node(summary::MEMORY_DETAIL).unwrap().node_type,
                TypeRef::COLUMN
            );
            for line in summary::MEMORY_DETAIL_LINES {
                let node = store.get_node(line).unwrap();
                assert_eq!(node.node_type, TypeRef::TEXT);
                let Some(Value::String(text)) = node.get_property(TEXT) else {
                    panic!("memory detail line {line:?} carries no text")
                };
                assert!(text.ends_with(": Not sampled"), "{text}");
                assert!(!text.chars().any(|c| c.is_ascii_digit()), "{text}");
            }
            assert_eq!(
                store.children_of(FILTER_ROW),
                Some([FILTER_INPUT, FILTER_STATUS].as_slice())
            );
            assert_eq!(
                store.children_of(OWNER_ROW),
                Some(
                    [
                        OWNER_MINE,
                        OWNER_ALL,
                        OWNER_INPUT,
                        PID_SET_INPUT,
                        OWNER_STATUS
                    ]
                    .as_slice()
                )
            );
            assert_eq!(
                store.children_of(SEARCH_ROW),
                Some(
                    [
                        SEARCH_INPUT,
                        SEARCH_PREVIOUS,
                        SEARCH_NEXT,
                        PID_INPUT,
                        PID_GO,
                        SEARCH_STATUS
                    ]
                    .as_slice()
                )
            );
            assert_eq!(
                store.children_of(SORT_ROW),
                Some([SORT_PID, SORT_NAME, SORT_RESIDENT, SORT_CPU].as_slice())
            );
            assert_eq!(
                store.children_of(COLUMN_CHOOSER_ROW),
                Some(COLUMN_CHOOSER_BUTTONS.map(|(button, _)| button).as_slice())
            );
            assert_eq!(
                store.children_of(summary::SUMMARY),
                Some(
                    [
                        summary::METER_GROUPS,
                        summary::FRESHNESS_TEXT,
                        summary::METER_HIDDEN
                    ]
                    .as_slice()
                )
            );
            assert_eq!(
                store.children_of(summary::METER_HIDDEN),
                Some([].as_slice())
            );
            assert_eq!(
                store.children_of(summary::METER_GROUPS),
                Some([summary::METER_GROUP_1, summary::METER_GROUP_2].as_slice())
            );
            assert_eq!(
                store.children_of(summary::METER_GROUP_2),
                Some([].as_slice())
            );
            assert_eq!(
                store
                    .get_node(summary::METER_GROUP_2)
                    .unwrap()
                    .get_property(VISIBILITY),
                Some(&Value::from(EnumToken::from(Visibility::Collapsed)))
            );
            assert_eq!(
                store.children_of(summary::METER_GROUP_1),
                Some(
                    [
                        summary::CPU_ROW,
                        summary::MEMORY_ROW,
                        summary::SWAP_ROW,
                        summary::LOAD_TEXT,
                        summary::UPTIME_TEXT,
                        summary::PROCESSES_TEXT,
                    ]
                    .as_slice()
                )
            );
            // The meter layout controls of a shell that samples nothing are
            // disabled (PX-070).
            let mut controls = vec![METER_CONTROLS_ROW];
            controls.extend(meters::METER_BUTTONS.map(|(button, _)| button));
            controls.push(METERS_STATUS);
            assert_eq!(store.children_of(METER_CONTROLS_ROW), Some(&controls[1..]));
            for (button, _) in meters::METER_BUTTONS {
                let node = store.get_node(button).unwrap();
                assert_eq!(node.node_type, TypeRef::BUTTON);
                assert_eq!(node.get_property(ENABLED), Some(&Value::Bool(false)));
            }
            // Each bar precedes its line in its row.
            for (row, bar, line) in [
                (summary::CPU_ROW, summary::CPU_BAR, summary::CPU_TEXT),
                (
                    summary::MEMORY_ROW,
                    summary::MEMORY_BAR,
                    summary::MEMORY_TEXT,
                ),
                (summary::SWAP_ROW, summary::SWAP_BAR, summary::SWAP_TEXT),
            ] {
                assert_eq!(store.children_of(row), Some([bar, line].as_slice()));
            }
            let shell = [
                (SURFACE, TypeRef::SURFACE),
                (COLUMN, TypeRef::COLUMN),
                (HEADING, TypeRef::TEXT),
                (STATUS, TypeRef::TEXT),
                (FILTER_ROW, TypeRef::ROW),
                (FILTER_INPUT, TypeRef::TEXT_INPUT),
                (FILTER_STATUS, TypeRef::TEXT),
                (SORT_ROW, TypeRef::ROW),
                (SORT_PID, TypeRef::BUTTON),
                (SORT_NAME, TypeRef::BUTTON),
                (SORT_RESIDENT, TypeRef::BUTTON),
                (SORT_CPU, TypeRef::BUTTON),
                (COLUMN_CHOOSER_ROW, TypeRef::ROW),
                (TABLE, TypeRef::TABLE),
                (SEARCH_ROW, TypeRef::ROW),
                (SEARCH_INPUT, TypeRef::TEXT_INPUT),
                (SEARCH_PREVIOUS, TypeRef::BUTTON),
                (SEARCH_NEXT, TypeRef::BUTTON),
                (PID_INPUT, TypeRef::TEXT_INPUT),
                (PID_GO, TypeRef::BUTTON),
                (SEARCH_STATUS, TypeRef::TEXT),
                (OWNER_ROW, TypeRef::ROW),
                (OWNER_MINE, TypeRef::BUTTON),
                (OWNER_ALL, TypeRef::BUTTON),
                (OWNER_INPUT, TypeRef::TEXT_INPUT),
                (PID_SET_INPUT, TypeRef::TEXT_INPUT),
                (OWNER_STATUS, TypeRef::TEXT),
                (SAMPLING_ROW, TypeRef::ROW),
                (SAMPLING_PAUSE, TypeRef::BUTTON),
                (SAMPLING_REFRESH, TypeRef::BUTTON),
                (INTERVAL_INPUT, TypeRef::TEXT_INPUT),
                (INTERVAL_APPLY, TypeRef::BUTTON),
                (SAMPLING_STATUS, TypeRef::TEXT),
                (FOLLOW_ROW, TypeRef::ROW),
                (FOLLOW_TOGGLE, TypeRef::TOGGLE),
                (FOLLOW_STATUS, TypeRef::TEXT),
            ];
            let summary_nodes = summary::LAYOUT.map(|(id, node_type, _)| (id, node_type));
            let chooser = COLUMN_CHOOSER_BUTTONS.map(|(id, _)| (id, TypeRef::BUTTON));
            for (id, expected_type) in shell.into_iter().chain(summary_nodes).chain(chooser) {
                let node = store.get_node(id).unwrap();
                assert_eq!(node.node_type, expected_type);
                assert!(!node.has_property(ACTIONS));
                assert!(!node.has_property(ACTION_KEY));
            }
            // The user-filter controls of a shell that samples nothing are
            // disabled, and say why (PX-012).
            for node in [OWNER_MINE, OWNER_ALL, OWNER_INPUT, PID_SET_INPUT] {
                assert_eq!(
                    store.get_node(node).unwrap().get_property(ENABLED),
                    Some(&Value::Bool(false))
                );
            }
            assert_eq!(
                store.get_node(OWNER_STATUS).unwrap().get_property(TEXT),
                Some(&Value::String(owner::UNCOLLECTED_STATUS.into()))
            );
            // The filter controls of a shell that samples nothing are disabled:
            let filter_input = store.get_node(FILTER_INPUT).unwrap();
            assert_eq!(
                filter_input.get_property(LABEL),
                Some(&Value::String(FILTER_LABEL.into()))
            );
            assert_eq!(
                filter_input.get_property(PLACEHOLDER),
                Some(&Value::String(FILTER_PLACEHOLDER.into()))
            );
            assert_eq!(
                filter_input.get_property(ENABLED),
                Some(&Value::Bool(false))
            );
            let filter_status = store.get_node(FILTER_STATUS).unwrap();
            assert_eq!(
                filter_status.get_property(TEXT),
                Some(&Value::String(UNCOLLECTED_FILTER_STATUS.into()))
            );
            // So are the search controls, and their status says why (PX-011).
            for (node, label) in [
                (SEARCH_INPUT, SEARCH_LABEL),
                (SEARCH_PREVIOUS, SEARCH_PREVIOUS_LABEL),
                (SEARCH_NEXT, SEARCH_NEXT_LABEL),
                (PID_INPUT, PID_LABEL),
                (PID_GO, PID_GO_LABEL),
            ] {
                let node = store.get_node(node).unwrap();
                assert_eq!(node.get_property(LABEL), Some(&Value::String(label.into())));
                assert_eq!(node.get_property(ENABLED), Some(&Value::Bool(false)));
            }
            assert_eq!(
                store.get_node(SEARCH_STATUS).unwrap().get_property(TEXT),
                Some(&Value::String(search::UNCOLLECTED_STATUS.into()))
            );
            // The sort buttons of a shell that samples nothing are disabled:
            // there is no collection for them to order, and a disabled control
            // is refused by event validation rather than merely discouraged.
            // No button is marked active: nothing is sorted yet (PX-009).
            for (button, label) in [
                (SORT_PID, "Sort by PID"),
                (SORT_NAME, "Sort by Name"),
                (SORT_RESIDENT, "Sort by Resident"),
                (SORT_CPU, "Sort by CPU"),
            ] {
                let node = store.get_node(button).unwrap();
                assert_eq!(node.get_property(LABEL), Some(&Value::String(label.into())));
                assert_eq!(node.get_property(ENABLED), Some(&Value::Bool(false)));
            }
            // So are the column chooser's, labelled for the default layout
            // (PX-068).
            for (button, label) in [
                (COLUMN_TOGGLE_PID, "Hide PID column"),
                (COLUMN_EARLIER_PID, "Move PID column left"),
                (COLUMN_LATER_PID, "Move PID column right"),
                (COLUMN_TOGGLE_NAME, "Hide Name column"),
                (COLUMN_EARLIER_NAME, "Move Name column left"),
                (COLUMN_LATER_NAME, "Move Name column right"),
                (COLUMN_TOGGLE_RESIDENT, "Hide Resident column"),
                (COLUMN_EARLIER_RESIDENT, "Move Resident column left"),
                (COLUMN_LATER_RESIDENT, "Move Resident column right"),
                (COLUMN_TOGGLE_CPU, "Hide CPU column"),
                (COLUMN_EARLIER_CPU, "Move CPU column left"),
                (COLUMN_LATER_CPU, "Move CPU column right"),
                (COLUMNS_RESTORE, "Restore default columns"),
            ] {
                let node = store.get_node(button).unwrap();
                assert_eq!(node.get_property(LABEL), Some(&Value::String(label.into())));
                assert_eq!(node.get_property(ENABLED), Some(&Value::Bool(false)));
            }
            // An empty shell has sampled nothing and says so in every line.
            assert_eq!(
                store
                    .get_node(summary::FRESHNESS_TEXT)
                    .unwrap()
                    .get_property(TEXT),
                Some(&Value::String(
                    "No sample: process collection not started".into()
                ))
            );
            assert_eq!(
                store
                    .get_node(summary::MEMORY_TEXT)
                    .unwrap()
                    .get_property(TEXT),
                Some(&Value::String("Memory: Not sampled".into()))
            );
            for bar in [summary::CPU_BAR, summary::MEMORY_BAR, summary::SWAP_BAR] {
                let node = store.get_node(bar).unwrap();
                assert_eq!(
                    node.get_property(VISIBILITY),
                    Some(&Value::from(EnumToken::from(Visibility::Hidden)))
                );
                assert!(!node.has_property(VALUE), "no sample, so no bar value");
            }
            assert_eq!(
                store.get_node(STATUS).unwrap().get_property(READ_ONLY),
                Some(&Value::Bool(true))
            );
            assert_eq!(
                store.get_node(TABLE).unwrap().get_property(READ_ONLY),
                Some(&Value::Bool(true))
            );
            assert_eq!(store.get_node(TABLE).unwrap().model_ref(), Some(MODEL));
            assert_eq!(store.get_model(MODEL).unwrap().item_count, 0);
            assert_eq!(
                store.get_node(TABLE).unwrap().get_property(COLUMNS),
                Some(&Value::List(vec![
                    Value::String("PID".into()),
                    Value::String("Name".into()),
                    Value::String("Resident".into()),
                    Value::String("CPU (100% = 1 CPU)".into()),
                    // The tag column follows the chosen columns (PX-020).
                    Value::String(tags::TAG_HEADING.into())
                ]))
            );
        });
    }

    #[test]
    fn chooser_controls_state_what_a_click_does_and_disable_what_it_cannot() {
        use crate::catalogue::{ColumnLayout, ProcessField::*};
        let default = ColumnLayout::default();
        let enabled: Vec<bool> = COLUMN_CHOOSER_BUTTONS
            .iter()
            .map(|(_, action)| action.enabled(&default))
            .collect();
        // Every column can be hidden; the first cannot move left, the last
        // cannot move right, and the defaults are already shown.
        assert_eq!(
            enabled,
            [true, false, true, true, true, true, true, true, true, true, true, false, false]
        );
        let hidden = ColumnAction::Toggle(Resident).apply(&default);
        assert_eq!(hidden.fields(), [Pid, Name, Cpu]);
        assert_eq!(
            ColumnAction::Toggle(Resident).label(&hidden),
            "Show Resident column"
        );
        assert!(ColumnAction::Toggle(Resident).enabled(&hidden));
        assert!(!ColumnAction::Earlier(Resident).enabled(&hidden));
        assert!(!ColumnAction::Later(Resident).enabled(&hidden));
        assert!(ColumnAction::RestoreDefaults.enabled(&hidden));
        assert_eq!(ColumnAction::RestoreDefaults.apply(&hidden), default);
        assert_eq!(
            ColumnAction::Toggle(Resident).apply(&hidden).fields(),
            [Pid, Name, Cpu, Resident]
        );
        // The last visible column cannot be hidden.
        let single = ColumnLayout::new(&[Cpu]).unwrap();
        assert!(!ColumnAction::Toggle(Cpu).enabled(&single));
        assert_eq!(ColumnAction::Toggle(Cpu).apply(&single), single);
        // No chooser label reads as a sort control.
        for (_, action) in COLUMN_CHOOSER_BUTTONS {
            assert!(!action.label(&default).to_lowercase().contains("sort"));
        }
    }

    #[test]
    fn title_fixture_preserves_nodes_and_empty_model() {
        let session = Session::mint();
        initialize(&session).unwrap();
        update_title(&session, FIXTURE_TITLE).unwrap();
        assert_eq!(session.current_revision(), 2);
        session.with_store(|store| {
            assert_eq!(store.node_count(), SHELL_NODE_COUNT);
            assert_eq!(
                store.get_node(SURFACE).unwrap().get_property(LABEL),
                Some(&Value::String(FIXTURE_TITLE.into()))
            );
            assert_eq!(
                store.get_node(HEADING).unwrap().get_property(TEXT),
                Some(&Value::String(FIXTURE_TITLE.into()))
            );
            assert_eq!(
                store.children_of(COLUMN),
                Some(
                    [
                        HEADING,
                        STATUS,
                        summary::SUMMARY,
                        summary::MEMORY_DETAIL,
                        disks::DISKS,
                        network::NETWORK,
                        crate::METER_CONTROLS_ROW,
                        SAMPLING_ROW,
                        FILTER_ROW,
                        OWNER_ROW,
                        SEARCH_ROW,
                        SORT_ROW,
                        COLUMN_CHOOSER_ROW,
                        FOLLOW_ROW,
                        VIEW_ROW,
                        THREADS_ROW,
                        TAGS_ROW,
                        TABLE,
                        TREE,
                        INSPECTOR
                    ]
                    .as_slice()
                )
            );
            assert_eq!(store.get_model(MODEL).unwrap().item_count, 0);
        });
    }

    /// PX-016: every shortcut is canonical in the standard grammar, carries
    /// `primary` (so no letter competes with a text editor or an input
    /// method), is unique in the window, and sits on a control whose node type
    /// admits one. Exactly those controls carry one, in the uncollected shell
    /// and in a collecting one, and a shortcut is the only property PX-016
    /// adds to them.
    #[test]
    fn keyboard_shortcuts_are_canonical_unique_modified_and_on_admitted_controls() {
        let mut values = std::collections::BTreeSet::new();
        let mut nodes = std::collections::BTreeSet::new();
        for (node, value) in KEYBOARD_SHORTCUTS {
            let parsed = Shortcut::parse(value).unwrap_or_else(|error| panic!("{value}: {error}"));
            assert_eq!(parsed.canonical(), value, "{value} is not canonical");
            assert!(parsed.primary, "{value} must carry primary");
            assert!(value.len() <= MAX_SHORTCUT_BYTES);
            assert!(values.insert(value), "{value} is bound twice");
            assert!(nodes.insert(node), "{node:?} has two shortcuts");
        }
        let uncollected = Session::mint();
        initialize(&uncollected).unwrap();
        let collecting = Session::mint();
        start_from_source(&collecting, &mut source::FakeProcessSource).unwrap();
        for session in [&uncollected, &collecting] {
            session.with_store(|store| {
                let mut seen = 0;
                for id in 1..=u64::try_from(4 * SHELL_NODE_COUNT).unwrap() {
                    let Some(node) = store.get_node(NodeId::new(id)) else {
                        continue;
                    };
                    seen += 1;
                    let expected = KEYBOARD_SHORTCUTS
                        .iter()
                        .find(|(bound, _)| *bound == node.id)
                        .map(|(_, value)| Value::String((*value).into()));
                    assert_eq!(
                        node.get_property(PropertyRef::SHORTCUT),
                        expected.as_ref(),
                        "node {id}"
                    );
                    if expected.is_some() {
                        let behavior = shortcut_behavior(node.node_type);
                        assert!(behavior.is_some(), "node {id} does not admit a shortcut");
                        // Buttons send their click's ACTIVATE, the one Toggle
                        // (follow, PX-017) its click's VALUE_CHANGED;
                        // everything else only takes focus.
                        assert_eq!(
                            behavior == Some(ShortcutBehavior::Activate),
                            node.node_type == TypeRef::BUTTON,
                            "node {id}"
                        );
                        assert_eq!(
                            behavior == Some(ShortcutBehavior::Toggle),
                            node.id == FOLLOW_TOGGLE || node.id == VIEW_TOGGLE,
                            "node {id}"
                        );
                    }
                }
                assert_eq!(seen, store.node_count());
                assert_eq!(seen, SHELL_NODE_COUNT);
            });
        }
    }

    #[test]
    fn fixture_before_initialization_is_rejected_without_partial_state() {
        let session = Session::mint();
        assert!(update_title(&session, FIXTURE_TITLE).is_err());
        assert_eq!(session.current_revision(), 0);
        assert_eq!(session.node_count(), 0);
    }

    #[test]
    fn repeated_initialization_is_rejected_without_changing_existing_shell() {
        let session = Session::mint();
        initialize(&session).unwrap();
        update_title(&session, FIXTURE_TITLE).unwrap();
        assert!(initialize(&session).is_err());
        assert_eq!(session.current_revision(), 2);
        session.with_store(|store| {
            assert_eq!(
                store.get_node(SURFACE).unwrap().get_property(LABEL),
                Some(&Value::String(FIXTURE_TITLE.into()))
            );
            assert_eq!(store.node_count(), SHELL_NODE_COUNT);
        });
    }
}
