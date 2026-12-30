//! Stable node, model, item, and action-key identifiers grouped by gallery section (§6.2, §7.7, §8).
//!
//! # Architecture & Design Invariants
//!
//! - **§6.2 Stable identity**: every id here is a compile-time constant. Nothing in the gallery
//!   allocates a node id at runtime except [`TRANSIENT_BADGE`], which the structure scene creates
//!   and deletes, and the trace item ids, which are model item ids rather than node ids.
//! - **Section ranges**: each section owns one 100-wide block. A new section takes the next free
//!   block; a new widget inside a section takes the next free id in that block. Ids are never
//!   reused across sections, so a stale client handle can never alias a different widget.
//!   Blocks in use: frame 1..99, hero 100, typography 200, controls 300, layout 400, collections
//!   500, inspector 600, connection 700, choices and dialogs 800, window shell 900 (toolbar,
//!   menus, context menu; PX-016-G02), icons 1000. The next free block is 1100. Transient nodes
//!   start at [`TRANSIENT_ID_BASE`], far above every block.
//! - **§7.7 `action_key` is opaque data**: the keys below are transported as metadata for the
//!   client and for logs. The server never parses, dispatches, or executes them; every handler is
//!   bound to a `(NodeId, TypeRef)` pair through [`srui_sessiond::Session::on`].

use srui_sdk::{ItemId, ModelId, NodeId};

// =============================================================================
// Frame and scene toolbar (1..99)
// =============================================================================

/// Root surface hosting the whole gallery (§7.2).
pub const SURFACE: NodeId = NodeId::new(1);
/// Outermost column: toolbar above, scrolling gallery below.
pub const ROOT_COLUMN: NodeId = NodeId::new(2);
/// Fixed scene toolbar row.
pub const TOOLBAR: NodeId = NodeId::new(3);
/// Scroll container holding every gallery section.
pub const ROOT_SCROLL: NodeId = NodeId::new(4);
/// Column inside the scroll view; direct parent of every section column.
pub const GALLERY_COLUMN: NodeId = NodeId::new(5);

pub const BTN_PREV: NodeId = NodeId::new(10);
pub const BTN_NEXT: NodeId = NodeId::new(11);
pub const BTN_RESET: NodeId = NodeId::new(12);
pub const TOGGLE_AUTOPLAY: NodeId = NodeId::new(13);
pub const TOOLBAR_SPACER: NodeId = NodeId::new(14);
pub const SCENE_LABEL: NodeId = NodeId::new(15);

// =============================================================================
// Hero (100..199)
// =============================================================================

pub const HERO_COLUMN: NodeId = NodeId::new(100);
pub const HERO_HEADING: NodeId = NodeId::new(101);
pub const HERO_SEPARATOR: NodeId = NodeId::new(102);
pub const HERO_ROW: NodeId = NodeId::new(103);
pub const HERO_IMAGE: NodeId = NodeId::new(104);
pub const HERO_IMAGE_PLACEHOLDER: NodeId = NodeId::new(105);
pub const HERO_TEXT_COLUMN: NodeId = NodeId::new(106);
pub const HERO_TITLE: NodeId = NodeId::new(107);
pub const HERO_BLURB: NodeId = NodeId::new(108);
pub const HERO_CAPTION: NodeId = NodeId::new(109);
pub const HERO_STATUS: NodeId = NodeId::new(110);

// =============================================================================
// Typography (200..299) — one node per standard text role (§7.5)
// =============================================================================

pub const TYPO_COLUMN: NodeId = NodeId::new(200);
pub const TYPO_HEADING: NodeId = NodeId::new(201);
pub const TYPO_SEPARATOR: NodeId = NodeId::new(202);
pub const TYPO_TITLE: NodeId = NodeId::new(210);
pub const TYPO_SUBHEADING: NodeId = NodeId::new(211);
pub const TYPO_BODY: NodeId = NodeId::new(212);
pub const TYPO_CAPTION: NodeId = NodeId::new(213);
pub const TYPO_CODE: NodeId = NodeId::new(214);
pub const TYPO_STATUS: NodeId = NodeId::new(215);
pub const TYPO_WARNING: NodeId = NodeId::new(216);
pub const TYPO_ERROR: NodeId = NodeId::new(217);
pub const TYPO_RICH: NodeId = NodeId::new(218);

/// The eight standard text roles, in registry order, paired with their demo node.
pub const TYPO_ROLE_NODES: [NodeId; 8] = [
    TYPO_TITLE,
    TYPO_SUBHEADING,
    TYPO_BODY,
    TYPO_CAPTION,
    TYPO_CODE,
    TYPO_STATUS,
    TYPO_WARNING,
    TYPO_ERROR,
];

// =============================================================================
// Controls (300..399)
// =============================================================================

pub const CTRL_COLUMN: NodeId = NodeId::new(300);
pub const CTRL_HEADING: NodeId = NodeId::new(301);
pub const CTRL_SEPARATOR: NodeId = NodeId::new(302);

pub const CTRL_BUTTON_ROW: NodeId = NodeId::new(310);
pub const BTN_NORMAL: NodeId = NodeId::new(311);
pub const BTN_PRIMARY: NodeId = NodeId::new(312);
pub const BTN_DESTRUCTIVE: NodeId = NodeId::new(313);
pub const BTN_QUIET: NodeId = NodeId::new(314);

/// Baseline child order of [`CTRL_BUTTON_ROW`]; the structure scene reverses it.
pub const CTRL_BUTTON_ORDER: [NodeId; 4] = [BTN_NORMAL, BTN_PRIMARY, BTN_DESTRUCTIVE, BTN_QUIET];

pub const CTRL_TOGGLE_ROW: NodeId = NodeId::new(320);
pub const TOGGLE_CHECKBOX: NodeId = NodeId::new(321);
pub const TOGGLE_SWITCH: NodeId = NodeId::new(322);
pub const TOGGLE_AUTOMATIC: NodeId = NodeId::new(323);

pub const CTRL_INPUT_GRID: NodeId = NodeId::new(330);
pub const INPUT_PLAIN: NodeId = NodeId::new(331);
pub const INPUT_SEARCH: NodeId = NodeId::new(332);
pub const INPUT_SECURE: NodeId = NodeId::new(333);
pub const INPUT_COMMAND: NodeId = NodeId::new(334);
pub const INPUT_READ_ONLY: NodeId = NodeId::new(335);
pub const INPUT_INVALID: NodeId = NodeId::new(336);

pub const TEXT_AREA: NodeId = NodeId::new(340);
pub const TEXT_AREA_NOTE: NodeId = NodeId::new(341);

pub const CTRL_PROGRESS_ROW: NodeId = NodeId::new(350);
pub const PROGRESS_DETERMINATE: NodeId = NodeId::new(351);
pub const PROGRESS_BUSY: NodeId = NodeId::new(352);

pub const CTRL_STATUS: NodeId = NodeId::new(360);

// =============================================================================
// Layout (400..499)
// =============================================================================

pub const LAYOUT_COLUMN: NodeId = NodeId::new(400);
pub const LAYOUT_HEADING: NodeId = NodeId::new(401);
pub const LAYOUT_SEPARATOR: NodeId = NodeId::new(402);

pub const LAYOUT_ROW: NodeId = NodeId::new(410);
pub const LAYOUT_ROW_A: NodeId = NodeId::new(411);
pub const LAYOUT_ROW_B: NodeId = NodeId::new(412);
pub const LAYOUT_SPACER: NodeId = NodeId::new(413);
pub const LAYOUT_ROW_C: NodeId = NodeId::new(414);

pub const LAYOUT_GRID: NodeId = NodeId::new(420);
pub const LAYOUT_GRID_CELLS: [NodeId; 6] = [
    NodeId::new(421),
    NodeId::new(422),
    NodeId::new(423),
    NodeId::new(424),
    NodeId::new(425),
    NodeId::new(426),
];

pub const LAYOUT_NESTED_ROW: NodeId = NodeId::new(430);
pub const LAYOUT_NESTED_LEFT: NodeId = NodeId::new(431);
pub const LAYOUT_NESTED_LEFT_A: NodeId = NodeId::new(432);
pub const LAYOUT_NESTED_LEFT_B: NodeId = NodeId::new(433);
pub const LAYOUT_NESTED_SEPARATOR: NodeId = NodeId::new(434);
pub const LAYOUT_NESTED_RIGHT: NodeId = NodeId::new(435);
pub const LAYOUT_NESTED_RIGHT_A: NodeId = NodeId::new(436);
pub const LAYOUT_NESTED_RIGHT_B: NodeId = NodeId::new(437);

pub const LAYOUT_SIZE_ROW: NodeId = NodeId::new(440);
pub const LAYOUT_SIZE_PREFERRED: NodeId = NodeId::new(441);
pub const LAYOUT_SIZE_MINIMUM: NodeId = NodeId::new(442);
pub const LAYOUT_SIZE_MAXIMUM: NodeId = NodeId::new(443);

pub const LAYOUT_ALIGN_ROW: NodeId = NodeId::new(450);
pub const LAYOUT_ALIGN_LEADING: NodeId = NodeId::new(451);
pub const LAYOUT_ALIGN_CENTER: NodeId = NodeId::new(452);
pub const LAYOUT_ALIGN_TRAILING: NodeId = NodeId::new(453);

// =============================================================================
// Collections (500..599)
// =============================================================================

pub const COLL_COLUMN: NodeId = NodeId::new(500);
pub const COLL_HEADING: NodeId = NodeId::new(501);
pub const COLL_SEPARATOR: NodeId = NodeId::new(502);

pub const LIST: NodeId = NodeId::new(510);
pub const LIST_CAPTION: NodeId = NodeId::new(511);
pub const TABLE: NodeId = NodeId::new(520);
pub const TABLE_CAPTION: NodeId = NodeId::new(521);
pub const TREE: NodeId = NodeId::new(530);
pub const TREE_NOTE: NodeId = NodeId::new(531);
pub const COLL_SELECTION: NodeId = NodeId::new(540);

// =============================================================================
// Protocol inspector (600..699)
// =============================================================================

pub const INSPECT_COLUMN: NodeId = NodeId::new(600);
pub const INSPECT_HEADING: NodeId = NodeId::new(601);
pub const INSPECT_SEPARATOR: NodeId = NodeId::new(602);
pub const TRACE_TABLE: NodeId = NodeId::new(610);
pub const TRACE_NOTE: NodeId = NodeId::new(611);
pub const INSPECT_LAST_EVENT: NodeId = NodeId::new(620);
pub const INSPECT_REVISION: NodeId = NodeId::new(621);
pub const INSPECT_SCENE: NodeId = NodeId::new(622);

// =============================================================================
// Connection statistics (700..799)
// =============================================================================

pub const CONN_COLUMN: NodeId = NodeId::new(700);
pub const CONN_HEADING: NodeId = NodeId::new(701);
pub const CONN_SEPARATOR: NodeId = NodeId::new(702);
pub const CONN_CLIENTS: NodeId = NodeId::new(710);
pub const CONN_REVISION: NodeId = NodeId::new(711);
pub const CONN_QUEUE: NodeId = NodeId::new(712);
pub const CONN_RETAINED: NodeId = NodeId::new(713);
pub const CONN_THROUGHPUT: NodeId = NodeId::new(714);
pub const CONN_RESOURCE: NodeId = NodeId::new(715);
pub const CONN_LATENCY: NodeId = NodeId::new(716);
pub const CONN_LAG: NodeId = NodeId::new(717);

pub const CONN_HIST_HEADING: NodeId = NodeId::new(720);
pub const CONN_HIST_COLUMN: NodeId = NodeId::new(721);
/// One `Progress` bar per transaction-size bucket; see [`crate::stats::SIZE_BUCKETS`].
pub const CONN_HIST_BARS: [NodeId; 5] = [
    NodeId::new(722),
    NodeId::new(723),
    NodeId::new(724),
    NodeId::new(725),
    NodeId::new(726),
];
pub const CONN_NOTE: NodeId = NodeId::new(730);

/// Node ids in `TELEMETRY_ID_FLOOR..TELEMETRY_ID_CEILING` carry live telemetry, not gallery
/// content.
///
/// Telemetry counters advance monotonically with traffic, so a baseline comparison across a scene
/// cycle must exclude them. Tests use this range instead of enumerating individual ids.
pub const TELEMETRY_ID_FLOOR: u64 = 600;
/// Exclusive upper bound of the telemetry range: the inspector and connection blocks only. The
/// block above it is gallery content again.
pub const TELEMETRY_ID_CEILING: u64 = 800;

/// Whether `id` names a telemetry node rather than gallery content.
pub fn is_telemetry(id: NodeId) -> bool {
    (TELEMETRY_ID_FLOOR..TELEMETRY_ID_CEILING).contains(&id.get())
}

// =============================================================================
// Choices and dialogs (800..899) — ChoiceGroup, Select, Tabs, Dialog (PX-016-G03)
// =============================================================================

pub const CHOICE_COLUMN: NodeId = NodeId::new(800);
pub const CHOICE_HEADING: NodeId = NodeId::new(801);
pub const CHOICE_SEPARATOR: NodeId = NodeId::new(802);

/// Two-choice `ChoiceGroup`: Live or History.
pub const CHOICE_MODE: NodeId = NodeId::new(810);
/// Seven-choice `ChoiceGroup` with longer titles: the refresh interval.
pub const CHOICE_REFRESH: NodeId = NodeId::new(811);
/// `Select`: the saved view.
pub const SELECT_VIEW: NodeId = NodeId::new(812);

pub const TABS: NodeId = NodeId::new(820);
pub const TABS_PAGE_PROCESSES: NodeId = NodeId::new(821);
pub const TABS_PAGE_DISKS: NodeId = NodeId::new(822);
pub const TABS_PAGE_NETWORK: NodeId = NodeId::new(823);
/// The pages of [`TABS`], in tab order. Each is a child of the `Tabs` titled by its own `label`.
pub const TABS_PAGES: [NodeId; 3] = [TABS_PAGE_PROCESSES, TABS_PAGE_DISKS, TABS_PAGE_NETWORK];
pub const TABS_PROCESS_TABLE: NodeId = NodeId::new(824);
pub const TABS_PROCESS_CAPTION: NodeId = NodeId::new(825);
pub const TABS_DISKS_TEXT: NodeId = NodeId::new(826);
pub const TABS_DISKS_CAPTION: NodeId = NodeId::new(827);
pub const TABS_NETWORK_TEXT: NodeId = NodeId::new(828);
pub const TABS_NETWORK_CAPTION: NodeId = NodeId::new(829);

pub const BTN_OPEN_DIALOG: NodeId = NodeId::new(830);
/// Reports the last choice, page or dialog action the server committed.
pub const CHOICE_STATUS: NodeId = NodeId::new(831);

/// The "Save view" `Dialog`. It exists from the start, collapsed, and is presented and dismissed
/// in place: creating or deleting it would be a structural commit (§23).
pub const DIALOG: NodeId = NodeId::new(840);
pub const DIALOG_TEXT: NodeId = NodeId::new(841);
pub const DIALOG_INPUT: NodeId = NodeId::new(842);
pub const DIALOG_BUTTON_ROW: NodeId = NodeId::new(843);
pub const DIALOG_CANCEL: NodeId = NodeId::new(844);
pub const DIALOG_SAVE: NodeId = NodeId::new(845);

// =============================================================================
// Window shell (900..999) — Toolbar, menu-bar Menus, context Menu (PX-016-G02)
// =============================================================================

/// The window's `Toolbar`: a direct child of [`SURFACE`], the one a window has. Named apart from
/// [`TOOLBAR`], which is the scene navigation `Row` inside the content.
pub const WINDOW_TOOLBAR: NodeId = NodeId::new(900);
/// `Button`, icon `pause`: "Pause", swapped in place to "Resume" / `resume` while paused.
pub const TOOL_PAUSE: NodeId = NodeId::new(901);
/// `Button`, icon `refresh`: "Refresh"; disabled while paused.
pub const TOOL_REFRESH: NodeId = NodeId::new(902);
/// Two-choice `ChoiceGroup`: Live or History.
pub const TOOL_MODE: NodeId = NodeId::new(903);
/// `Spacer`: the toolbar's flexible space.
pub const TOOL_SPACER: NodeId = NodeId::new(904);
/// `Button`, icon `tag`: "Tag".
pub const TOOL_TAG: NodeId = NodeId::new(905);
/// `Button`, icon `stop`: "Terminate…".
pub const TOOL_TERMINATE: NodeId = NodeId::new(906);
/// `Select`: the saved view.
pub const TOOL_VIEW: NodeId = NodeId::new(907);
/// `Toggle`, icon `top_pane`: "Graphs".
pub const TOOL_GRAPHS: NodeId = NodeId::new(908);
/// `Toggle`, icon `trailing_sidebar`: "Inspector".
pub const TOOL_INSPECTOR: NodeId = NodeId::new(909);
/// Search `TextInput`: "Filter".
pub const TOOL_FILTER: NodeId = NodeId::new(910);
/// The items of [`WINDOW_TOOLBAR`], in toolbar order.
pub const TOOL_ITEMS: [NodeId; 10] = [
    TOOL_PAUSE,
    TOOL_REFRESH,
    TOOL_MODE,
    TOOL_SPACER,
    TOOL_TAG,
    TOOL_TERMINATE,
    TOOL_VIEW,
    TOOL_GRAPHS,
    TOOL_INSPECTOR,
    TOOL_FILTER,
];

/// Menu-bar `Menu` "View": a direct child of [`SURFACE`].
pub const MENU_VIEW: NodeId = NodeId::new(920);
/// Command "Pause Updates" / "Resume Updates": the same command as [`TOOL_PAUSE`].
pub const MENU_VIEW_PAUSE: NodeId = NodeId::new(921);
/// Command "Refresh Now": the same command as [`TOOL_REFRESH`]; disabled while paused.
pub const MENU_VIEW_REFRESH: NodeId = NodeId::new(922);
pub const MENU_VIEW_SEPARATOR_MODE: NodeId = NodeId::new(923);
/// Check item "Live": one of many with [`MENU_VIEW_HISTORY`], in step with [`TOOL_MODE`].
pub const MENU_VIEW_LIVE: NodeId = NodeId::new(924);
/// Check item "History": one of many with [`MENU_VIEW_LIVE`], in step with [`TOOL_MODE`].
pub const MENU_VIEW_HISTORY: NodeId = NodeId::new(925);
pub const MENU_VIEW_SEPARATOR_PANES: NodeId = NodeId::new(926);
/// Independent check item "Show Graphs": in step with [`TOOL_GRAPHS`].
pub const MENU_VIEW_GRAPHS: NodeId = NodeId::new(927);
/// Independent check item "Show Inspector": in step with [`TOOL_INSPECTOR`].
pub const MENU_VIEW_INSPECTOR: NodeId = NodeId::new(928);
pub const MENU_VIEW_SEPARATOR_INTERVAL: NodeId = NodeId::new(929);
/// Submenu "Update Interval" of [`MENU_VIEW`].
pub const MENU_INTERVAL: NodeId = NodeId::new(930);
/// The three one-of-many check items of [`MENU_INTERVAL`], in menu order.
pub const MENU_INTERVAL_ITEMS: [NodeId; 3] = [NodeId::new(931), NodeId::new(932), NodeId::new(933)];
/// The one-of-many mode check items, parallel to [`crate::ui::MODE_CHOICES`].
pub const MENU_VIEW_MODE_ITEMS: [NodeId; 2] = [MENU_VIEW_LIVE, MENU_VIEW_HISTORY];
/// The items of [`MENU_VIEW`], in menu order.
pub const MENU_VIEW_ITEMS: [NodeId; 10] = [
    MENU_VIEW_PAUSE,
    MENU_VIEW_REFRESH,
    MENU_VIEW_SEPARATOR_MODE,
    MENU_VIEW_LIVE,
    MENU_VIEW_HISTORY,
    MENU_VIEW_SEPARATOR_PANES,
    MENU_VIEW_GRAPHS,
    MENU_VIEW_INSPECTOR,
    MENU_VIEW_SEPARATOR_INTERVAL,
    MENU_INTERVAL,
];

/// Menu-bar `Menu` "Process": a direct child of [`SURFACE`].
pub const MENU_PROCESS: NodeId = NodeId::new(940);
/// Command "Tag Selected": disabled until a row of [`TABLE`] is selected.
pub const MENU_PROCESS_TAG: NodeId = NodeId::new(941);
/// Command "Terminate…".
pub const MENU_PROCESS_TERMINATE: NodeId = NodeId::new(942);

/// Context `Menu` of [`TABLE`]: a direct child of that `Table`.
pub const CONTEXT_MENU: NodeId = NodeId::new(950);
pub const CONTEXT_TAG: NodeId = NodeId::new(951);
pub const CONTEXT_INFO: NodeId = NodeId::new(952);
pub const CONTEXT_SEPARATOR: NodeId = NodeId::new(953);
pub const CONTEXT_TERMINATE: NodeId = NodeId::new(954);
/// The items of [`CONTEXT_MENU`], in menu order.
pub const CONTEXT_ITEMS: [NodeId; 4] = [
    CONTEXT_TAG,
    CONTEXT_INFO,
    CONTEXT_SEPARATOR,
    CONTEXT_TERMINATE,
];

/// Names the last toolbar, menu, context-menu or icon event the server committed. It stands in
/// [`ROOT_COLUMN`] above the scroll view, so it stays in view whatever section is scrolled to.
pub const SHELL_STATUS: NodeId = NodeId::new(960);

// =============================================================================
// Icons (1000..1099) — the `icon` of a Button or Toggle in content (PX-016-G02)
// =============================================================================

pub const ICON_COLUMN: NodeId = NodeId::new(1000);
pub const ICON_HEADING: NodeId = NodeId::new(1001);
pub const ICON_SEPARATOR: NodeId = NodeId::new(1002);
pub const ICON_ROW: NodeId = NodeId::new(1010);
/// One `Button` per value of the registry's `Icon` enum, in registry order; see
/// [`crate::ui::ICON_SAMPLES`].
pub const ICON_BUTTONS: [NodeId; 13] = [
    NodeId::new(1011),
    NodeId::new(1012),
    NodeId::new(1013),
    NodeId::new(1014),
    NodeId::new(1015),
    NodeId::new(1016),
    NodeId::new(1017),
    NodeId::new(1018),
    NodeId::new(1019),
    NodeId::new(1020),
    NodeId::new(1021),
    NodeId::new(1022),
    NodeId::new(1023),
];
/// A `Toggle` that carries an icon.
pub const ICON_TOGGLE: NodeId = NodeId::new(1030);
pub const ICON_CAPTION: NodeId = NodeId::new(1031);

// =============================================================================
// Transient nodes created by scenes (10 000 and upward)
// =============================================================================

/// First id in the transient block used by scenes that create nodes.
///
/// The block grows upward and ids are never reused: `DELETE_NODE` retires a node id permanently
/// for the session incarnation, and the store rejects a `CREATE_NODE` that resurrects one (§6.2).
/// A scene that creates a node therefore allocates a fresh id every time it is applied.
///
/// It starts far above the section blocks because it has no upper bound: a block placed after it
/// would be reached by a long enough autoplay run. New sections take the next free 100-wide
/// block below it.
pub const TRANSIENT_ID_BASE: u64 = 10_000;

// =============================================================================
// Models (§8)
// =============================================================================

pub const LIST_MODEL: ModelId = ModelId::new(1);
pub const TABLE_MODEL: ModelId = ModelId::new(2);
pub const TRACE_MODEL: ModelId = ModelId::new(3);
/// Rows of the table on the Processes page of [`TABS`].
pub const TABS_PROCESS_MODEL: ModelId = ModelId::new(4);

/// Baseline list item ids, in baseline index order.
pub const LIST_ITEMS: [ItemId; 5] = [
    ItemId::new(1),
    ItemId::new(2),
    ItemId::new(3),
    ItemId::new(4),
    ItemId::new(5),
];
/// Baseline table item ids, in baseline index order.
pub const TABLE_ITEMS: [ItemId; 4] = [
    ItemId::new(101),
    ItemId::new(102),
    ItemId::new(103),
    ItemId::new(104),
];
/// Item ids the model scene inserts into [`LIST_MODEL`] and removes again on revert.
pub const LIST_SCENE_ITEMS: [ItemId; 2] = [ItemId::new(90), ItemId::new(91)];
/// Item id the model scene inserts into [`TABLE_MODEL`] and removes again on revert.
pub const TABLE_SCENE_ITEM: ItemId = ItemId::new(190);
/// First item id handed out by the protocol inspector; trace ids only ever increase.
pub const TRACE_ITEM_BASE: u64 = 1_000;

// =============================================================================
// Action keys (§7.7 — opaque client metadata, never dispatched server-side)
// =============================================================================

pub const ACTION_PREV_SCENE: &str = "gallery.scene.previous";
pub const ACTION_NEXT_SCENE: &str = "gallery.scene.next";
pub const ACTION_RESET: &str = "gallery.scene.reset";
pub const ACTION_AUTOPLAY: &str = "gallery.scene.autoplay";
pub const ACTION_BUTTON_NORMAL: &str = "gallery.button.normal";
pub const ACTION_BUTTON_PRIMARY: &str = "gallery.button.primary";
pub const ACTION_BUTTON_DESTRUCTIVE: &str = "gallery.button.destructive";
pub const ACTION_BUTTON_QUIET: &str = "gallery.button.quiet";
pub const ACTION_TOGGLE_CHECKBOX: &str = "gallery.toggle.checkbox";
pub const ACTION_TOGGLE_SWITCH: &str = "gallery.toggle.switch";
pub const ACTION_TOGGLE_AUTOMATIC: &str = "gallery.toggle.automatic";
pub const ACTION_DIALOG_OPEN: &str = "gallery.dialog.open";
pub const ACTION_DIALOG_CANCEL: &str = "gallery.dialog.cancel";
pub const ACTION_DIALOG_SAVE: &str = "gallery.dialog.save";
// One key per shell command, shared by every item that offers it (toolbar, menu, context menu).
pub const ACTION_SHELL_PAUSE: &str = "gallery.shell.pause";
pub const ACTION_SHELL_REFRESH: &str = "gallery.shell.refresh";
pub const ACTION_SHELL_TAG: &str = "gallery.shell.tag";
pub const ACTION_SHELL_INFO: &str = "gallery.shell.info";
pub const ACTION_SHELL_TERMINATE: &str = "gallery.shell.terminate";
