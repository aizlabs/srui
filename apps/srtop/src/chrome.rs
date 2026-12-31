//! The Process Explorer window's commands: its toolbar, its View and Process
//! menus, the process list's context menus and its sheets (PX-073-G14;
//! window-chrome.md §§3, 5, 6, 7, 10; D1 §§7.2, 7.4, 7.6, 7.7, 22.4, 23).
//!
//! Every command the shell offers as a button, a checkbox or a field in its
//! column is offered here instead, in the place window-chrome.md §6 gives
//! it. A new control is another way to reach the same handler: each
//! registration in [`crate::install_dashboard`] and its siblings calls the
//! function the shell's control calls, with nothing of its own.
//!
//! **State is mirrored, never restated.** The shell's controls are still in
//! the tree, in [`crate::window::PARKED`], which is never shown, and the
//! server keeps publishing their label, value and `enabled` by the rules it
//! always had. [`targets`] reads those nodes from the store and says what
//! each toolbar item, menu item and sheet control shows: `enabled` and the
//! help text are the shell control's own, a check mark is its state, and an
//! item whose shell control does not exist (no `--actions`, no saved views,
//! no process history) is collapsed, never created or deleted. [`apply`]
//! commits the difference from what the store holds, so it can run after any
//! publication, any number of times.
//!
//! lc-debt: the parked shell controls stay in the published tree only as the
//! source this module mirrors; to delete them, have each owner (`refresh`,
//! `meters`, `saved_views`, `actions`, `history_view`) publish these nodes
//! from its own control view instead of the shell's.
//!
//! A shortcut belongs to one node of the window (§7.7), so each command's
//! moves from its shell control to its menu item ([`SHORTCUTS`]), where
//! AppKit's menu bar shows and fires it. The shortcuts that move keyboard
//! focus stay on their field or table: a menu item cannot focus anything.

use crate::dashboard::{Panel, PANEL_BUTTONS};
use crate::meters::{Meter, MeterAction, METER_BUTTONS};
use crate::panel_layout::PanelAction;
use crate::window;
use crate::ColumnAction;
use srui_sdk::{
    Choice, Column, EnumToken, Icon, ItemId, NodeId, Operation, PropertyRef, SemanticStore, Size,
    SpacingRole, TextRole, TypeRef, Value, Visibility,
};
use srui_semantic_tree::choices_value;
use srui_sessiond::{Session, SessionError};

use crate::catalogue::ProcessField;

/// The window's toolbar (window-chrome.md §5.1), left to right.
pub const TOOLBAR: NodeId = NodeId::new(331);
pub const TB_PAUSE: NodeId = NodeId::new(332);
pub const TB_REFRESH: NodeId = NodeId::new(333);
/// Live or History: a two-segment `ChoiceGroup`.
pub const TB_MODE: NodeId = NodeId::new(334);
/// My processes or All users: a two-segment `ChoiceGroup`.
pub const TB_SCOPE: NodeId = NodeId::new(335);
pub const TB_SPACER: NodeId = NodeId::new(336);
pub const TB_TAG: NodeId = NodeId::new(337);
pub const TB_TERMINATE: NodeId = NodeId::new(338);
/// The saved views: a `Select` whose selection is the active view.
pub const TB_SAVED_VIEW: NodeId = NodeId::new(339);
pub const TB_GRAPHS: NodeId = NodeId::new(340);
pub const TB_INSPECTOR: NodeId = NodeId::new(341);
/// The View menu (§5.2).
pub const MENU_VIEW: NodeId = NodeId::new(342);
pub const MV_PAUSE: NodeId = NodeId::new(343);
pub const MV_REFRESH: NodeId = NodeId::new(344);
pub const MV_INTERVAL: NodeId = NodeId::new(345);
pub const MV_INTERVAL_250: NodeId = NodeId::new(346);
pub const MV_INTERVAL_500: NodeId = NodeId::new(347);
pub const MV_INTERVAL_1000: NodeId = NodeId::new(348);
pub const MV_INTERVAL_2000: NodeId = NodeId::new(349);
pub const MV_INTERVAL_5000: NodeId = NodeId::new(350);
pub const MV_INTERVAL_10000: NodeId = NodeId::new(351);
pub const MV_INTERVAL_30000: NodeId = NodeId::new(352);
pub const MV_INTERVAL_60000: NodeId = NodeId::new(353);
pub const MV_INTERVAL_SEPARATOR: NodeId = NodeId::new(354);
pub const MV_INTERVAL_OTHER: NodeId = NodeId::new(355);
pub const MV_SEPARATOR_1: NodeId = NodeId::new(356);
pub const MV_LIVE: NodeId = NodeId::new(357);
pub const MV_HISTORY: NodeId = NodeId::new(358);
/// History's recorded-time and comparison commands, also on its page.
pub const MV_HISTORY_TIME: NodeId = NodeId::new(359);
pub const MV_HISTORY_OLDEST: NodeId = NodeId::new(360);
pub const MV_HISTORY_EARLIER: NodeId = NodeId::new(361);
pub const MV_HISTORY_LATER: NodeId = NodeId::new(362);
pub const MV_HISTORY_NEWEST: NodeId = NodeId::new(363);
pub const MV_HISTORY_SEPARATOR: NodeId = NodeId::new(364);
pub const MV_COMPARE_MARK: NodeId = NodeId::new(365);
pub const MV_COMPARE_CLEAR: NodeId = NodeId::new(366);
pub const MV_SEPARATOR_2: NodeId = NodeId::new(367);
pub const MV_MINE: NodeId = NodeId::new(368);
pub const MV_ALL: NodeId = NodeId::new(369);
pub const MV_SEPARATOR_3: NodeId = NodeId::new(370);
pub const MV_TREE: NodeId = NodeId::new(371);
pub const MV_FOLLOW: NodeId = NodeId::new(372);
pub const MV_USER_THREADS: NodeId = NodeId::new(373);
pub const MV_KERNEL_THREADS: NodeId = NodeId::new(374);
pub const MV_SEPARATOR_4: NodeId = NodeId::new(375);
pub const MV_SORT: NodeId = NodeId::new(376);
pub const MV_SORT_PID: NodeId = NodeId::new(377);
pub const MV_SORT_NAME: NodeId = NodeId::new(378);
pub const MV_SORT_RESIDENT: NodeId = NodeId::new(379);
pub const MV_SORT_CPU: NodeId = NodeId::new(380);
pub const MV_COLUMNS: NodeId = NodeId::new(381);
pub const MV_COLUMN_PID: NodeId = NodeId::new(382);
pub const MV_COLUMN_NAME: NodeId = NodeId::new(383);
pub const MV_COLUMN_RESIDENT: NodeId = NodeId::new(384);
pub const MV_COLUMN_CPU: NodeId = NodeId::new(385);
pub const MV_COLUMNS_SEPARATOR: NodeId = NodeId::new(386);
pub const MV_COLUMNS_RESTORE: NodeId = NodeId::new(387);
pub const MV_METERS: NodeId = NodeId::new(388);
pub const MV_METER_CPU: NodeId = NodeId::new(389);
pub const MV_METER_MEMORY: NodeId = NodeId::new(390);
pub const MV_METER_SWAP: NodeId = NodeId::new(391);
pub const MV_METER_LOAD: NodeId = NodeId::new(392);
pub const MV_METER_UPTIME: NodeId = NodeId::new(393);
pub const MV_METER_PROCESSES: NodeId = NodeId::new(394);
pub const MV_METERS_SEPARATOR: NodeId = NodeId::new(395);
pub const MV_METERS_HIDE: NodeId = NodeId::new(396);
pub const MV_METERS_RESTORE: NodeId = NodeId::new(397);
pub const MV_GRAPHS_MENU: NodeId = NodeId::new(398);
pub const MV_GRAPH_CPU: NodeId = NodeId::new(399);
pub const MV_GRAPH_MEMORY: NodeId = NodeId::new(400);
pub const MV_GRAPH_DISK: NodeId = NodeId::new(401);
pub const MV_GRAPH_NETWORK: NodeId = NodeId::new(402);
pub const MV_GRAPHS_SEPARATOR: NodeId = NodeId::new(403);
pub const MV_GRAPHS_RESTORE: NodeId = NodeId::new(404);
pub const MV_SEPARATOR_5: NodeId = NodeId::new(405);
pub const MV_GRAPHS: NodeId = NodeId::new(406);
pub const MV_INSPECTOR: NodeId = NodeId::new(407);
pub const MV_CUSTOMIZE: NodeId = NodeId::new(408);
pub const MV_SEPARATOR_6: NodeId = NodeId::new(409);
/// Show the Disks or the Network page (⌥⌘I, ⌥⌘N).
pub const MV_DISKS: NodeId = NodeId::new(410);
pub const MV_NETWORK: NodeId = NodeId::new(411);
pub const MV_SEPARATOR_7: NodeId = NodeId::new(412);
pub const MV_SAVED: NodeId = NodeId::new(413);
pub const MV_SAVED_1: NodeId = NodeId::new(414);
pub const MV_SAVED_2: NodeId = NodeId::new(415);
pub const MV_SAVED_3: NodeId = NodeId::new(416);
pub const MV_SAVED_4: NodeId = NodeId::new(417);
pub const MV_SAVED_5: NodeId = NodeId::new(418);
pub const MV_SAVED_6: NodeId = NodeId::new(419);
pub const MV_SAVED_7: NodeId = NodeId::new(420);
pub const MV_SAVED_8: NodeId = NodeId::new(421);
pub const MV_SAVED_SEPARATOR: NodeId = NodeId::new(422);
pub const MV_SAVED_SAVE: NodeId = NodeId::new(423);
pub const MV_SAVED_RENAME: NodeId = NodeId::new(424);
pub const MV_SAVED_DELETE: NodeId = NodeId::new(425);
pub const MV_SAVED_RESTORE: NodeId = NodeId::new(426);
/// The Process menu (§5.2).
pub const MENU_PROCESS: NodeId = NodeId::new(427);
pub const MP_FIND_NEXT: NodeId = NodeId::new(428);
pub const MP_FIND_PREVIOUS: NodeId = NodeId::new(429);
pub const MP_FILTER_BAR: NodeId = NodeId::new(430);
pub const MP_SEPARATOR_1: NodeId = NodeId::new(431);
pub const MP_TAG: NodeId = NodeId::new(432);
pub const MP_TAG_DESCENDANTS: NodeId = NodeId::new(433);
pub const MP_TAGS_CLEAR: NodeId = NodeId::new(434);
pub const MP_SEPARATOR_2: NodeId = NodeId::new(435);
pub const MP_TERMINATE: NodeId = NodeId::new(436);
/// The process table's context menu (§5.3).
pub const CM_TABLE: NodeId = NodeId::new(437);
pub const CT_TAG: NodeId = NodeId::new(438);
pub const CT_TAG_DESCENDANTS: NodeId = NodeId::new(439);
pub const CT_SEPARATOR: NodeId = NodeId::new(440);
pub const CT_TERMINATE: NodeId = NodeId::new(441);
/// The process tree's context menu: the same commands.
pub const CM_TREE: NodeId = NodeId::new(442);
pub const CR_TAG: NodeId = NodeId::new(443);
pub const CR_TAG_DESCENDANTS: NodeId = NodeId::new(444);
pub const CR_SEPARATOR: NodeId = NodeId::new(445);
pub const CR_TERMINATE: NodeId = NodeId::new(446);
/// The Customize Layout sheet (§5.4).
pub const CUSTOMIZE: NodeId = NodeId::new(447);
pub const CUSTOMIZE_SECTION: NodeId = NodeId::new(448);
pub const CUSTOMIZE_TABLE: NodeId = NodeId::new(449);
pub const CUSTOMIZE_ITEM: NodeId = NodeId::new(450);
pub const CUSTOMIZE_SHOWN: NodeId = NodeId::new(451);
pub const CUSTOMIZE_STYLE: NodeId = NodeId::new(452);
pub const CUSTOMIZE_UP: NodeId = NodeId::new(453);
pub const CUSTOMIZE_DOWN: NodeId = NodeId::new(454);
pub const CUSTOMIZE_BUTTONS: NodeId = NodeId::new(455);
pub const CUSTOMIZE_RESTORE: NodeId = NodeId::new(456);
pub const CUSTOMIZE_SPACER: NodeId = NodeId::new(457);
pub const CUSTOMIZE_DONE: NodeId = NodeId::new(458);
/// The Terminate sheet. It holds the action controls themselves: the
/// status lines, a prepared request's confirmation and Prepare.
pub const TERMINATE: NodeId = NodeId::new(459);
pub const TERMINATE_TARGET: NodeId = NodeId::new(460);
pub const TERMINATE_BODY: NodeId = NodeId::new(461);
pub const TERMINATE_BUTTONS: NodeId = NodeId::new(462);
pub const TERMINATE_SPACER: NodeId = NodeId::new(463);
pub const TERMINATE_CANCEL: NodeId = NodeId::new(464);
/// The view-name sheet of Save as New View… and Rename Active View…. It
/// holds the view name field and the saved views' status line.
pub const VIEW_NAME: NodeId = NodeId::new(465);
pub const VIEW_NAME_BUTTONS: NodeId = NodeId::new(466);
pub const VIEW_NAME_SPACER: NodeId = NodeId::new(467);
pub const VIEW_NAME_CANCEL: NodeId = NodeId::new(468);
pub const VIEW_NAME_SAVE: NodeId = NodeId::new(469);
/// The Update Interval sheet of Other…. It holds the interval field and
/// the sampling status line.
pub const INTERVAL: NodeId = NodeId::new(470);
pub const INTERVAL_BUTTONS: NodeId = NodeId::new(471);
pub const INTERVAL_SPACER: NodeId = NodeId::new(472);
pub const INTERVAL_CANCEL: NodeId = NodeId::new(473);
pub const INTERVAL_OK: NodeId = NodeId::new(474);
/// The filter bar's status line: what the search says of Go to PID and of
/// the PID field (`no shown process has PID 7`, `PID field: digits only`),
/// which the shell states on its search status line. In the filter bar,
/// beside the fields it is about.
pub const FILTER_BAR_STATUS: NodeId = NodeId::new(475);
/// A sheet has no title bar, so each of these three says what it is in its
/// first line: Customize Layout, Save as New View or Rename Active View,
/// and Update Interval with its unit.
pub const CUSTOMIZE_HEADING: NodeId = NodeId::new(476);
pub const VIEW_NAME_HEADING: NodeId = NodeId::new(477);
pub const INTERVAL_HEADING: NodeId = NodeId::new(478);

/// Every node of this module, in ID order.
pub const NODES: [NodeId; 148] = [
    TOOLBAR,
    TB_PAUSE,
    TB_REFRESH,
    TB_MODE,
    TB_SCOPE,
    TB_SPACER,
    TB_TAG,
    TB_TERMINATE,
    TB_SAVED_VIEW,
    TB_GRAPHS,
    TB_INSPECTOR,
    MENU_VIEW,
    MV_PAUSE,
    MV_REFRESH,
    MV_INTERVAL,
    MV_INTERVAL_250,
    MV_INTERVAL_500,
    MV_INTERVAL_1000,
    MV_INTERVAL_2000,
    MV_INTERVAL_5000,
    MV_INTERVAL_10000,
    MV_INTERVAL_30000,
    MV_INTERVAL_60000,
    MV_INTERVAL_SEPARATOR,
    MV_INTERVAL_OTHER,
    MV_SEPARATOR_1,
    MV_LIVE,
    MV_HISTORY,
    MV_HISTORY_TIME,
    MV_HISTORY_OLDEST,
    MV_HISTORY_EARLIER,
    MV_HISTORY_LATER,
    MV_HISTORY_NEWEST,
    MV_HISTORY_SEPARATOR,
    MV_COMPARE_MARK,
    MV_COMPARE_CLEAR,
    MV_SEPARATOR_2,
    MV_MINE,
    MV_ALL,
    MV_SEPARATOR_3,
    MV_TREE,
    MV_FOLLOW,
    MV_USER_THREADS,
    MV_KERNEL_THREADS,
    MV_SEPARATOR_4,
    MV_SORT,
    MV_SORT_PID,
    MV_SORT_NAME,
    MV_SORT_RESIDENT,
    MV_SORT_CPU,
    MV_COLUMNS,
    MV_COLUMN_PID,
    MV_COLUMN_NAME,
    MV_COLUMN_RESIDENT,
    MV_COLUMN_CPU,
    MV_COLUMNS_SEPARATOR,
    MV_COLUMNS_RESTORE,
    MV_METERS,
    MV_METER_CPU,
    MV_METER_MEMORY,
    MV_METER_SWAP,
    MV_METER_LOAD,
    MV_METER_UPTIME,
    MV_METER_PROCESSES,
    MV_METERS_SEPARATOR,
    MV_METERS_HIDE,
    MV_METERS_RESTORE,
    MV_GRAPHS_MENU,
    MV_GRAPH_CPU,
    MV_GRAPH_MEMORY,
    MV_GRAPH_DISK,
    MV_GRAPH_NETWORK,
    MV_GRAPHS_SEPARATOR,
    MV_GRAPHS_RESTORE,
    MV_SEPARATOR_5,
    MV_GRAPHS,
    MV_INSPECTOR,
    MV_CUSTOMIZE,
    MV_SEPARATOR_6,
    MV_DISKS,
    MV_NETWORK,
    MV_SEPARATOR_7,
    MV_SAVED,
    MV_SAVED_1,
    MV_SAVED_2,
    MV_SAVED_3,
    MV_SAVED_4,
    MV_SAVED_5,
    MV_SAVED_6,
    MV_SAVED_7,
    MV_SAVED_8,
    MV_SAVED_SEPARATOR,
    MV_SAVED_SAVE,
    MV_SAVED_RENAME,
    MV_SAVED_DELETE,
    MV_SAVED_RESTORE,
    MENU_PROCESS,
    MP_FIND_NEXT,
    MP_FIND_PREVIOUS,
    MP_FILTER_BAR,
    MP_SEPARATOR_1,
    MP_TAG,
    MP_TAG_DESCENDANTS,
    MP_TAGS_CLEAR,
    MP_SEPARATOR_2,
    MP_TERMINATE,
    CM_TABLE,
    CT_TAG,
    CT_TAG_DESCENDANTS,
    CT_SEPARATOR,
    CT_TERMINATE,
    CM_TREE,
    CR_TAG,
    CR_TAG_DESCENDANTS,
    CR_SEPARATOR,
    CR_TERMINATE,
    CUSTOMIZE,
    CUSTOMIZE_SECTION,
    CUSTOMIZE_TABLE,
    CUSTOMIZE_ITEM,
    CUSTOMIZE_SHOWN,
    CUSTOMIZE_STYLE,
    CUSTOMIZE_UP,
    CUSTOMIZE_DOWN,
    CUSTOMIZE_BUTTONS,
    CUSTOMIZE_RESTORE,
    CUSTOMIZE_SPACER,
    CUSTOMIZE_DONE,
    TERMINATE,
    TERMINATE_TARGET,
    TERMINATE_BODY,
    TERMINATE_BUTTONS,
    TERMINATE_SPACER,
    TERMINATE_CANCEL,
    VIEW_NAME,
    VIEW_NAME_BUTTONS,
    VIEW_NAME_SPACER,
    VIEW_NAME_CANCEL,
    VIEW_NAME_SAVE,
    INTERVAL,
    INTERVAL_BUTTONS,
    INTERVAL_SPACER,
    INTERVAL_CANCEL,
    INTERVAL_OK,
    FILTER_BAR_STATUS,
    CUSTOMIZE_HEADING,
    VIEW_NAME_HEADING,
    INTERVAL_HEADING,
];

/// The first and last node of this module's range, and how many it holds.
pub const FIRST_NODE: NodeId = TOOLBAR;
pub const LAST_NODE: NodeId = INTERVAL_HEADING;
pub const NODE_COUNT: usize = (LAST_NODE.get() - FIRST_NODE.get() + 1) as usize;
const _: () = assert!(
    FIRST_NODE.get() == window::LAST_NODE.get() + 1
        && NODES.len() == NODE_COUNT
        && LAST_NODE.get() < crate::actions::PANEL_RANGE_START
);

/// The Customize Layout sheet's list: its model, of at most six rows.
pub const CUSTOMIZE_MODEL: srui_sdk::ModelId = srui_sdk::ModelId::new(13);

/// Prepare's title as the Terminate sheet's default button, where the
/// shell's says "Prepare dry run: terminate selected".
pub const PREPARE_TITLE: &str = "Prepare Dry Run";
/// The Update Interval sheet's first line: what the field is, and its unit.
pub const INTERVAL_TITLE: &str = "Update interval, in milliseconds";
/// The headings of the Customize Layout sheet's list.
pub const CUSTOMIZE_HEADINGS: [&str; 3] = ["Item", "Shown", "Style"];
/// The list's least height: a header and six rows (a layout hint, §10).
const CUSTOMIZE_TABLE_HEIGHT: f64 = 28.0 + 6.0 * 24.0 + 2.0;

/// The width a sheet's lines wrap at, in points: a layout hint (§10) on
/// every `Text` and `RichText` of a sheet, which otherwise is as wide as its
/// longest line. With the client's padding it makes a sheet about 460 points
/// wide.
pub const SHEET_TEXT_WIDTH: f64 = 420.0;
/// A sheet's least width, in points: a layout hint (§10) on every `Dialog`,
/// so a sheet of a field and two buttons is as wide as one of wrapped
/// lines. The text width and the client's padding.
pub const SHEET_WIDTH: f64 = 440.0;

/// The Update Interval presets, in milliseconds, with their items and titles.
pub const INTERVAL_PRESETS: [(NodeId, u64, &str); 8] = [
    (MV_INTERVAL_250, 250, "250 ms"),
    (MV_INTERVAL_500, 500, "500 ms"),
    (MV_INTERVAL_1000, 1_000, "1 s"),
    (MV_INTERVAL_2000, 2_000, "2 s"),
    (MV_INTERVAL_5000, 5_000, "5 s"),
    (MV_INTERVAL_10000, 10_000, "10 s"),
    (MV_INTERVAL_30000, 30_000, "30 s"),
    (MV_INTERVAL_60000, 60_000, "60 s"),
];

/// The saved views' menu items, by slot.
pub const SAVED_ITEMS: [NodeId; 8] = [
    MV_SAVED_1, MV_SAVED_2, MV_SAVED_3, MV_SAVED_4, MV_SAVED_5, MV_SAVED_6, MV_SAVED_7, MV_SAVED_8,
];

/// Each command shortcut with the item that holds it in this window and the
/// shell control that holds it without one (`crate::KEYBOARD_SHORTCUTS`,
/// `dashboard::DEVICE_TABLE_SHORTCUTS`). ⌥⌘I and ⌥⌘N were the device
/// tables' focus shortcuts; here they show the table's page.
pub const SHORTCUTS: [(NodeId, NodeId, &str); 16] = [
    (MV_PAUSE, crate::SAMPLING_PAUSE, "primary+alt+p"),
    (MV_REFRESH, crate::SAMPLING_REFRESH, "primary+r"),
    (MV_ALL, crate::OWNER_ALL, "primary+alt+u"),
    (MP_FIND_PREVIOUS, crate::SEARCH_PREVIOUS, "primary+shift+g"),
    (MP_FIND_NEXT, crate::SEARCH_NEXT, "primary+g"),
    (MV_SORT_PID, crate::SORT_PID, "primary+1"),
    (MV_SORT_NAME, crate::SORT_NAME, "primary+2"),
    (MV_SORT_RESIDENT, crate::SORT_RESIDENT, "primary+3"),
    (MV_SORT_CPU, crate::SORT_CPU, "primary+4"),
    (MV_COLUMNS_RESTORE, crate::COLUMNS_RESTORE, "primary+alt+r"),
    (MV_FOLLOW, crate::FOLLOW_TOGGLE, "primary+shift+f"),
    (MV_TREE, crate::VIEW_TOGGLE, "primary+t"),
    (MP_TAG, crate::TAG_TOGGLE, "primary+shift+t"),
    (
        MP_TAG_DESCENDANTS,
        crate::TAG_DESCENDANTS,
        "primary+shift+d",
    ),
    (MV_DISKS, crate::disks::DISK_TABLE, "primary+alt+i"),
    (MV_NETWORK, crate::network::NETWORK_TABLE, "primary+alt+n"),
];

/// The shortcuts that stay on the field or collection they focus: a menu
/// item cannot move keyboard focus, and a shortcut has one node (§7.7).
pub const FOCUS_SHORTCUTS: [(NodeId, &str); 4] = [
    (crate::FILTER_INPUT, "primary+alt+f"),
    (crate::SEARCH_INPUT, "primary+f"),
    (crate::TABLE, crate::LIST_SHORTCUT),
    (crate::INSPECTOR_COMMAND, "primary+i"),
];

/// A sheet of the window. A window presents one at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    /// What a card's figures mean.
    About(Panel),
    Customize,
    Terminate,
    /// Save as New View… or Rename Active View….
    ViewName(NameUse),
    Interval,
}

impl Sheet {
    pub const ALL: [Self; 9] = [
        Self::About(Panel::Cpu),
        Self::About(Panel::Memory),
        Self::About(Panel::Disk),
        Self::About(Panel::Network),
        Self::Customize,
        Self::Terminate,
        Self::ViewName(NameUse::Save),
        Self::ViewName(NameUse::Rename),
        Self::Interval,
    ];

    /// The sheet's `Dialog`.
    pub fn node(self) -> NodeId {
        match self {
            Self::About(panel) => window::about(panel).dialog,
            Self::Customize => CUSTOMIZE,
            Self::Terminate => TERMINATE,
            Self::ViewName(_) => VIEW_NAME,
            Self::Interval => INTERVAL,
        }
    }
}

/// What the view-name sheet's Save does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameUse {
    Save,
    Rename,
}

impl NameUse {
    pub const fn title(self) -> &'static str {
        match self {
            Self::Save => "Save as New View",
            Self::Rename => "Rename Active View",
        }
    }

    /// The shell button whose handler and enabled rule Save takes.
    pub const fn source(self) -> NodeId {
        match self {
            Self::Save => crate::SAVED_VIEW_CREATE,
            Self::Rename => crate::SAVED_VIEW_RENAME,
        }
    }
}

/// A list of the Customize Layout sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Meters,
    Graphs,
    Columns,
}

impl Default for Section {
    /// The list the sheet opens on.
    fn default() -> Self {
        Self::Meters
    }
}

impl Section {
    pub const ALL: [Self; 3] = [Self::Meters, Self::Graphs, Self::Columns];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Meters => "Meters",
            Self::Graphs => "Graphs",
            Self::Columns => "Columns",
        }
    }

    /// The section's choice in [`CUSTOMIZE_SECTION`].
    pub const fn item(self) -> ItemId {
        ItemId::new(self as u64 + 1)
    }

    pub fn of_item(item: ItemId) -> Option<Self> {
        Self::ALL.into_iter().find(|section| section.item() == item)
    }

    /// The shell button that restores this section's default layout.
    pub const fn restore(self) -> NodeId {
        match self {
            Self::Meters => crate::METERS_RESTORE,
            Self::Graphs => crate::dashboard::PANELS_RESTORE,
            Self::Columns => crate::COLUMNS_RESTORE,
        }
    }
}

/// One row of the Customize Layout sheet's list: a meter, a graph card or a
/// process column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Meter(Meter),
    Graph(Panel),
    Column(ProcessField),
}

/// What a control of the Customize Layout sheet does to the selected row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrange {
    /// Show the item or hide it.
    Shown,
    /// One place up the list.
    Up,
    /// One place down the list.
    Down,
    /// A meter's bar or text.
    Style,
}

impl Item {
    pub const fn section(self) -> Section {
        match self {
            Self::Meter(_) => Section::Meters,
            Self::Graph(_) => Section::Graphs,
            Self::Column(_) => Section::Columns,
        }
    }

    /// The row's item in [`CUSTOMIZE_MODEL`]: stable for the item, whatever
    /// its place.
    pub fn item(self) -> ItemId {
        let index = |found: Option<usize>| found.unwrap_or(0) as u64;
        ItemId::new(match self {
            Self::Meter(meter) => 1 + index(crate::meters::METERS.iter().position(|m| *m == meter)),
            Self::Graph(panel) => 11 + index(Panel::ALL.iter().position(|p| *p == panel)),
            Self::Column(field) => {
                21 + index(
                    crate::catalogue::PROCESS_LIST
                        .iter()
                        .position(|f| *f == field),
                )
            }
        })
    }

    pub fn of_item(item: ItemId) -> Option<Self> {
        let meters = crate::meters::METERS.into_iter().map(Self::Meter);
        let graphs = Panel::ALL.into_iter().map(Self::Graph);
        let columns = crate::catalogue::PROCESS_LIST
            .iter()
            .copied()
            .map(Self::Column);
        meters
            .chain(graphs)
            .chain(columns)
            .find(|candidate| candidate.item() == item)
    }

    /// The item's name in the list.
    pub fn name(self) -> &'static str {
        match self {
            Self::Meter(meter) => meter.name(),
            Self::Graph(panel) => window::card_name(panel),
            Self::Column(field) => field.button_name(),
        }
    }

    /// The meter, panel or column action `arrange` is for this item: the
    /// one its shell button takes.
    pub fn action(self, arrange: Arrange) -> Option<Action> {
        Some(match (self, arrange) {
            (Self::Meter(meter), Arrange::Shown) => Action::Meter(MeterAction::Toggle(meter)),
            (Self::Meter(meter), Arrange::Up) => Action::Meter(MeterAction::Earlier(meter)),
            (Self::Meter(meter), Arrange::Down) => Action::Meter(MeterAction::Later(meter)),
            (Self::Meter(meter), Arrange::Style) if meter.supports_bar() => {
                Action::Meter(MeterAction::Presentation(meter))
            }
            (Self::Graph(panel), Arrange::Shown) => Action::Panel(PanelAction::Visibility(panel)),
            (Self::Graph(panel), Arrange::Up) => Action::Panel(PanelAction::Earlier(panel)),
            (Self::Graph(panel), Arrange::Down) => Action::Panel(PanelAction::Later(panel)),
            (Self::Column(field), Arrange::Shown) => Action::Column(ColumnAction::Toggle(field)),
            (Self::Column(field), Arrange::Up) => Action::Column(ColumnAction::Earlier(field)),
            (Self::Column(field), Arrange::Down) => Action::Column(ColumnAction::Later(field)),
            (_, Arrange::Style) => return None,
        })
    }
}

/// A layout action of one of the three kinds the Customize Layout sheet
/// arranges, as the shell's layout buttons name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Meter(MeterAction),
    Panel(PanelAction),
    Column(ColumnAction),
}

impl Action {
    /// The shell button that takes this action: the node whose `enabled`
    /// and label say whether and what it would do.
    pub fn source(self) -> Option<NodeId> {
        match self {
            Self::Meter(action) => METER_BUTTONS
                .iter()
                .find(|(_, candidate)| *candidate == action)
                .map(|(node, _)| *node),
            Self::Panel(action) => PANEL_BUTTONS
                .iter()
                .find(|(_, candidate)| *candidate == action)
                .map(|(node, _)| *node),
            Self::Column(action) => crate::COLUMN_CHOOSER_BUTTONS
                .iter()
                .find(|(_, candidate)| *candidate == action)
                .map(|(node, _)| *node),
        }
    }
}

/// The choices of the two-segment controls and of the bar-or-text choice.
pub const MODE_LIVE: ItemId = ItemId::new(1);
pub const MODE_HISTORY: ItemId = ItemId::new(2);
pub const SCOPE_MINE: ItemId = ItemId::new(1);
pub const SCOPE_ALL: ItemId = ItemId::new(2);
pub const STYLE_BAR: ItemId = ItemId::new(1);
pub const STYLE_TEXT: ItemId = ItemId::new(2);

/// The saved view in `slot` as a choice of [`TB_SAVED_VIEW`].
pub const fn saved_item(slot: usize) -> ItemId {
    ItemId::new(slot as u64 + 1)
}

/// The slot a choice of [`TB_SAVED_VIEW`] names.
pub fn saved_slot(item: ItemId) -> Option<usize> {
    let slot = usize::try_from(item.get()).ok()?.checked_sub(1)?;
    (slot < SAVED_ITEMS.len()).then_some(slot)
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

const CUSTOMIZE_DESCRIPTION: &str = "Chooses which meters, graphs and process columns the \
     window shows and in what order. Select a row, then show or hide it or move it. Changes \
     nothing on the host.";
const TERMINATE_DESCRIPTION: &str = "Prepares a request for the process selected in the \
     table and shows exactly what it would do before anything is sent. Cancel discards a \
     prepared request.";
const MODE_DESCRIPTION: &str = "Live shows the latest scan. History shows what the process \
     history recorded at a chosen time, on its own page; every process action is off while it \
     is shown.";
const SCOPE_DESCRIPTION: &str = "My processes shows only the processes of the account this \
     server runs as. All users shows every process this server can see.";
const SAVED_VIEW_DESCRIPTION: &str = "Applies a saved view: its columns, sort, filters, table \
     or tree, thread controls, meters and graphs. It changes no process.";
const TB_GRAPHS_DESCRIPTION: &str = "Shows or hides the graphs of CPU, memory, disk and network \
     activity. Changes nothing on the host and keeps every graph's history.";
const TB_INSPECTOR_DESCRIPTION: &str = "Shows or hides the inspector beside the table of every \
     page. Changes nothing on the host.";

/// The operations that create the toolbar, the two menus, the context menus
/// and the sheets, every item as it is before the first [`apply`]. The shell
/// nodes a sheet or the toolbar holds are moved in by the caller.
pub fn create_operations() -> Vec<Operation> {
    let mut operations = Vec::new();
    let label = |text: &str| (PropertyRef::LABEL, Value::from(text));
    let help = |text: &str| (PropertyRef::ACCESSIBLE_DESCRIPTION, Value::from(text));
    let shortcut_of = |node: NodeId| {
        SHORTCUTS
            .iter()
            .find(|(item, _, _)| *item == node)
            .map(|(_, _, shortcut)| (PropertyRef::SHORTCUT, Value::from(*shortcut)))
    };
    let mut node =
        |id: NodeId, kind: TypeRef, parent: NodeId, mut properties: Vec<(PropertyRef, Value)>| {
            properties.extend(shortcut_of(id));
            operations.push(Operation::create_node(
                id,
                kind,
                Some(parent),
                None,
                properties,
            ));
        };
    let choices = |choices: &[(ItemId, &str)]| {
        (
            PropertyRef::ITEMS,
            choices_value(
                &choices
                    .iter()
                    .map(|(item, title)| Choice::new(*item, *title))
                    .collect::<Vec<_>>(),
            ),
        )
    };
    let icon = |icon: Icon| (PropertyRef::ICON, enum_value(icon));
    let off = (PropertyRef::VALUE, Value::Bool(false));
    // A toolbar item's importance is its place in the overflow order
    // (PX-073-G15): where the toolbar is too narrow, Tag, Terminate… and the
    // saved view pop-up go to the overflow menu first, and Pause, Refresh,
    // Live | History and the two toggles stay; the filter field stays as a
    // search field does.
    let kept = (
        PropertyRef::ROLE,
        enum_value(srui_sdk::Importance::Emphasized),
    );
    let first_out = (
        PropertyRef::ROLE,
        enum_value(srui_sdk::Importance::DeEmphasized),
    );

    // The toolbar.
    node(
        TOOLBAR,
        TypeRef::TOOLBAR,
        crate::SURFACE,
        vec![label("Process Explorer")],
    );
    node(
        TB_PAUSE,
        TypeRef::BUTTON,
        TOOLBAR,
        vec![label("Pause"), icon(Icon::Pause), kept.clone()],
    );
    node(
        TB_REFRESH,
        TypeRef::BUTTON,
        TOOLBAR,
        vec![label("Refresh"), icon(Icon::Refresh), kept.clone()],
    );
    node(
        TB_MODE,
        TypeRef::CHOICE_GROUP,
        TOOLBAR,
        vec![
            label("Live or History"),
            help(MODE_DESCRIPTION),
            choices(&[(MODE_LIVE, "Live"), (MODE_HISTORY, "History")]),
            (PropertyRef::VALUE, Value::ItemId(MODE_LIVE)),
            kept.clone(),
        ],
    );
    node(
        TB_SCOPE,
        TypeRef::CHOICE_GROUP,
        TOOLBAR,
        vec![
            label("Whose processes"),
            help(SCOPE_DESCRIPTION),
            choices(&[(SCOPE_MINE, "My processes"), (SCOPE_ALL, "All users")]),
        ],
    );
    node(TB_SPACER, TypeRef::SPACER, TOOLBAR, Vec::new());
    node(
        TB_TAG,
        TypeRef::BUTTON,
        TOOLBAR,
        vec![label("Tag"), icon(Icon::Tag), first_out.clone()],
    );
    node(
        TB_TERMINATE,
        TypeRef::BUTTON,
        TOOLBAR,
        vec![label("Terminate…"), icon(Icon::Stop), first_out.clone()],
    );
    node(
        TB_SAVED_VIEW,
        TypeRef::SELECT,
        TOOLBAR,
        vec![
            label("Saved view"),
            help(SAVED_VIEW_DESCRIPTION),
            first_out.clone(),
        ],
    );
    node(
        TB_GRAPHS,
        TypeRef::TOGGLE,
        TOOLBAR,
        vec![
            label("Graphs"),
            help(TB_GRAPHS_DESCRIPTION),
            icon(Icon::TopPane),
            (PropertyRef::VALUE, Value::Bool(true)),
            kept.clone(),
        ],
    );
    node(
        TB_INSPECTOR,
        TypeRef::TOGGLE,
        TOOLBAR,
        vec![
            label("Inspector"),
            help(TB_INSPECTOR_DESCRIPTION),
            icon(Icon::TrailingSidebar),
            (PropertyRef::VALUE, Value::Bool(true)),
            kept.clone(),
        ],
    );

    // The View menu.
    let command = |title: &str| vec![label(title)];
    let check = |title: &str| vec![label(title), off.clone()];
    node(MENU_VIEW, TypeRef::MENU, crate::SURFACE, command("View"));
    node(
        MV_PAUSE,
        TypeRef::BUTTON,
        MENU_VIEW,
        command("Pause Updates"),
    );
    node(
        MV_REFRESH,
        TypeRef::BUTTON,
        MENU_VIEW,
        command("Refresh Now"),
    );
    node(
        MV_INTERVAL,
        TypeRef::MENU,
        MENU_VIEW,
        command("Update Interval"),
    );
    for (item, _, title) in INTERVAL_PRESETS {
        node(item, TypeRef::TOGGLE, MV_INTERVAL, check(title));
    }
    node(
        MV_INTERVAL_SEPARATOR,
        TypeRef::SEPARATOR,
        MV_INTERVAL,
        Vec::new(),
    );
    node(
        MV_INTERVAL_OTHER,
        TypeRef::BUTTON,
        MV_INTERVAL,
        command("Other…"),
    );
    node(MV_SEPARATOR_1, TypeRef::SEPARATOR, MENU_VIEW, Vec::new());
    node(MV_LIVE, TypeRef::TOGGLE, MENU_VIEW, check("Live"));
    node(MV_HISTORY, TypeRef::TOGGLE, MENU_VIEW, check("History"));
    node(
        MV_HISTORY_TIME,
        TypeRef::MENU,
        MENU_VIEW,
        command("History Time"),
    );
    for (item, title) in [
        (MV_HISTORY_OLDEST, "Oldest Sample"),
        (MV_HISTORY_EARLIER, "Earlier Sample"),
        (MV_HISTORY_LATER, "Later Sample"),
        (MV_HISTORY_NEWEST, "Newest Sample"),
    ] {
        node(item, TypeRef::BUTTON, MV_HISTORY_TIME, command(title));
    }
    node(
        MV_HISTORY_SEPARATOR,
        TypeRef::SEPARATOR,
        MV_HISTORY_TIME,
        Vec::new(),
    );
    node(
        MV_COMPARE_MARK,
        TypeRef::BUTTON,
        MV_HISTORY_TIME,
        command("Compare from This Time"),
    );
    node(
        MV_COMPARE_CLEAR,
        TypeRef::BUTTON,
        MV_HISTORY_TIME,
        command("Clear Comparison"),
    );
    node(MV_SEPARATOR_2, TypeRef::SEPARATOR, MENU_VIEW, Vec::new());
    node(
        MV_MINE,
        TypeRef::TOGGLE,
        MENU_VIEW,
        check("My Processes Only"),
    );
    node(MV_ALL, TypeRef::TOGGLE, MENU_VIEW, check("All Users"));
    node(MV_SEPARATOR_3, TypeRef::SEPARATOR, MENU_VIEW, Vec::new());
    node(
        MV_TREE,
        TypeRef::TOGGLE,
        MENU_VIEW,
        check("As Process Tree"),
    );
    node(
        MV_FOLLOW,
        TypeRef::TOGGLE,
        MENU_VIEW,
        check("Follow Selected Process"),
    );
    node(
        MV_USER_THREADS,
        TypeRef::TOGGLE,
        MENU_VIEW,
        check("Show User Threads"),
    );
    node(
        MV_KERNEL_THREADS,
        TypeRef::TOGGLE,
        MENU_VIEW,
        check("Show Kernel Threads"),
    );
    node(MV_SEPARATOR_4, TypeRef::SEPARATOR, MENU_VIEW, Vec::new());
    node(MV_SORT, TypeRef::MENU, MENU_VIEW, command("Sort By"));
    for (item, field) in SORT_ITEMS {
        node(item, TypeRef::TOGGLE, MV_SORT, check(field.button_name()));
    }
    node(MV_COLUMNS, TypeRef::MENU, MENU_VIEW, command("Columns"));
    for (item, field) in COLUMN_ITEMS {
        node(
            item,
            TypeRef::TOGGLE,
            MV_COLUMNS,
            check(field.button_name()),
        );
    }
    node(
        MV_COLUMNS_SEPARATOR,
        TypeRef::SEPARATOR,
        MV_COLUMNS,
        Vec::new(),
    );
    node(
        MV_COLUMNS_RESTORE,
        TypeRef::BUTTON,
        MV_COLUMNS,
        command("Restore Default Columns"),
    );
    node(MV_METERS, TypeRef::MENU, MENU_VIEW, command("Meters"));
    for (item, meter) in METER_ITEMS {
        node(item, TypeRef::TOGGLE, MV_METERS, check(meter.name()));
    }
    node(
        MV_METERS_SEPARATOR,
        TypeRef::SEPARATOR,
        MV_METERS,
        Vec::new(),
    );
    node(
        MV_METERS_HIDE,
        TypeRef::BUTTON,
        MV_METERS,
        command("Hide All Meters"),
    );
    node(
        MV_METERS_RESTORE,
        TypeRef::BUTTON,
        MV_METERS,
        command("Restore Default Meters"),
    );
    node(MV_GRAPHS_MENU, TypeRef::MENU, MENU_VIEW, command("Graphs"));
    for (item, panel) in GRAPH_ITEMS {
        node(
            item,
            TypeRef::TOGGLE,
            MV_GRAPHS_MENU,
            check(window::card_name(panel)),
        );
    }
    node(
        MV_GRAPHS_SEPARATOR,
        TypeRef::SEPARATOR,
        MV_GRAPHS_MENU,
        Vec::new(),
    );
    node(
        MV_GRAPHS_RESTORE,
        TypeRef::BUTTON,
        MV_GRAPHS_MENU,
        command("Restore Default Graphs"),
    );
    node(MV_SEPARATOR_5, TypeRef::SEPARATOR, MENU_VIEW, Vec::new());
    node(
        MV_GRAPHS,
        TypeRef::BUTTON,
        MENU_VIEW,
        command("Hide Graphs"),
    );
    node(
        MV_INSPECTOR,
        TypeRef::BUTTON,
        MENU_VIEW,
        command("Hide Inspector"),
    );
    node(
        MV_CUSTOMIZE,
        TypeRef::BUTTON,
        MENU_VIEW,
        command("Customize Layout…"),
    );
    node(MV_SEPARATOR_6, TypeRef::SEPARATOR, MENU_VIEW, Vec::new());
    node(MV_DISKS, TypeRef::BUTTON, MENU_VIEW, command("Show Disks"));
    node(
        MV_NETWORK,
        TypeRef::BUTTON,
        MENU_VIEW,
        command("Show Network"),
    );
    node(MV_SEPARATOR_7, TypeRef::SEPARATOR, MENU_VIEW, Vec::new());
    node(MV_SAVED, TypeRef::MENU, MENU_VIEW, command("Saved Views"));
    for (slot, item) in SAVED_ITEMS.into_iter().enumerate() {
        node(
            item,
            TypeRef::TOGGLE,
            MV_SAVED,
            check(&format!("View {}", slot + 1)),
        );
    }
    node(MV_SAVED_SEPARATOR, TypeRef::SEPARATOR, MV_SAVED, Vec::new());
    for (item, title) in [
        (MV_SAVED_SAVE, "Save as New View…"),
        (MV_SAVED_RENAME, "Rename Active View…"),
        (MV_SAVED_DELETE, "Delete Active View"),
        (MV_SAVED_RESTORE, "Restore Default Views"),
    ] {
        node(item, TypeRef::BUTTON, MV_SAVED, command(title));
    }

    // The Process menu.
    node(
        MENU_PROCESS,
        TypeRef::MENU,
        crate::SURFACE,
        command("Process"),
    );
    node(
        MP_FIND_NEXT,
        TypeRef::BUTTON,
        MENU_PROCESS,
        command("Find Next"),
    );
    node(
        MP_FIND_PREVIOUS,
        TypeRef::BUTTON,
        MENU_PROCESS,
        command("Find Previous"),
    );
    node(
        MP_FILTER_BAR,
        TypeRef::BUTTON,
        MENU_PROCESS,
        command("Show Filter Bar"),
    );
    node(MP_SEPARATOR_1, TypeRef::SEPARATOR, MENU_PROCESS, Vec::new());
    node(
        MP_TAG,
        TypeRef::BUTTON,
        MENU_PROCESS,
        command("Tag or Untag Selected"),
    );
    node(
        MP_TAG_DESCENDANTS,
        TypeRef::BUTTON,
        MENU_PROCESS,
        command("Tag Selected and Descendants"),
    );
    node(
        MP_TAGS_CLEAR,
        TypeRef::BUTTON,
        MENU_PROCESS,
        command("Clear All Tags"),
    );
    node(MP_SEPARATOR_2, TypeRef::SEPARATOR, MENU_PROCESS, Vec::new());
    node(
        MP_TERMINATE,
        TypeRef::BUTTON,
        MENU_PROCESS,
        command("Terminate…"),
    );

    // The context menu of the process table and of the process tree.
    for (menu, collection, tag, descendants, separator, terminate) in [
        (
            CM_TABLE,
            crate::TABLE,
            CT_TAG,
            CT_TAG_DESCENDANTS,
            CT_SEPARATOR,
            CT_TERMINATE,
        ),
        (
            CM_TREE,
            crate::TREE,
            CR_TAG,
            CR_TAG_DESCENDANTS,
            CR_SEPARATOR,
            CR_TERMINATE,
        ),
    ] {
        node(menu, TypeRef::MENU, collection, command("Process"));
        node(tag, TypeRef::BUTTON, menu, command("Tag or Untag"));
        node(
            descendants,
            TypeRef::BUTTON,
            menu,
            command("Tag with Descendants"),
        );
        node(separator, TypeRef::SEPARATOR, menu, Vec::new());
        node(terminate, TypeRef::BUTTON, menu, command("Terminate…"));
    }

    // The sheets: in the tree from the start and not presented, so opening
    // one is a scalar visibility commit.
    let dismissed = (PropertyRef::VISIBILITY, enum_value(Visibility::Hidden));
    let spacing = |role: SpacingRole| (PropertyRef::SPACING_ROLE, enum_value(role));
    let grow = (PropertyRef::GROW, Value::Float64(1.0));
    let default_key = (
        PropertyRef::SHORTCUT,
        Value::from(srui_sdk::Dialog::DEFAULT_SHORTCUT),
    );
    let cancel_key = (
        PropertyRef::SHORTCUT,
        Value::from(srui_sdk::Dialog::CANCEL_SHORTCUT),
    );
    node(
        CUSTOMIZE,
        TypeRef::DIALOG,
        crate::COLUMN,
        vec![
            label("Customize Layout"),
            help(CUSTOMIZE_DESCRIPTION),
            dismissed.clone(),
        ],
    );
    node(
        CUSTOMIZE_SECTION,
        TypeRef::CHOICE_GROUP,
        CUSTOMIZE,
        vec![
            label("What to arrange"),
            choices(&Section::ALL.map(|section| (section.item(), section.title()))),
            (PropertyRef::VALUE, Value::ItemId(Section::Meters.item())),
        ],
    );
    operations.push(Operation::create_model(CUSTOMIZE_MODEL, TypeRef::TABLE, 0));
    operations.push(
        srui_sdk::Table::builder(CUSTOMIZE_TABLE)
            .parent(CUSTOMIZE)
            .model_ref(CUSTOMIZE_MODEL)
            .columns(CUSTOMIZE_HEADINGS.map(Value::from).to_vec())
            .label("Items, in the order shown")
            .accessible_description(
                "One row per item, in the order the window shows them; hidden items are last. \
                 Select a row to show, hide or move it.",
            )
            .property(PropertyRef::READ_ONLY, true)
            .property(
                PropertyRef::SELECTION_MODE,
                enum_value(srui_sdk::SelectionMode::Single),
            )
            .into_operation(),
    );
    operations.push(Column::op_set_minimum_size_for(
        CUSTOMIZE_TABLE,
        Size::new(0.0, CUSTOMIZE_TABLE_HEIGHT),
    ));
    let mut node =
        |id: NodeId, kind: TypeRef, parent: NodeId, properties: Vec<(PropertyRef, Value)>| {
            operations.push(Operation::create_node(
                id,
                kind,
                Some(parent),
                None,
                properties,
            ));
        };
    node(
        CUSTOMIZE_ITEM,
        TypeRef::ROW,
        CUSTOMIZE,
        vec![label("Selected item"), spacing(SpacingRole::Normal)],
    );
    node(
        CUSTOMIZE_SHOWN,
        TypeRef::TOGGLE,
        CUSTOMIZE_ITEM,
        vec![
            label("Shown"),
            off.clone(),
            help("Shows the selected item in the window, or hides it."),
        ],
    );
    node(
        CUSTOMIZE_STYLE,
        TypeRef::CHOICE_GROUP,
        CUSTOMIZE_ITEM,
        vec![
            label("Meter style"),
            help("Shows the selected meter as a bar beside its figure, or as its figure alone."),
            choices(&[(STYLE_BAR, "Bar"), (STYLE_TEXT, "Text")]),
        ],
    );
    node(
        CUSTOMIZE_UP,
        TypeRef::BUTTON,
        CUSTOMIZE_ITEM,
        vec![label("Move Up")],
    );
    node(
        CUSTOMIZE_DOWN,
        TypeRef::BUTTON,
        CUSTOMIZE_ITEM,
        vec![label("Move Down")],
    );
    node(
        CUSTOMIZE_BUTTONS,
        TypeRef::ROW,
        CUSTOMIZE,
        vec![spacing(SpacingRole::Normal)],
    );
    node(
        CUSTOMIZE_RESTORE,
        TypeRef::BUTTON,
        CUSTOMIZE_BUTTONS,
        vec![label("Restore Defaults")],
    );
    node(
        CUSTOMIZE_SPACER,
        TypeRef::SPACER,
        CUSTOMIZE_BUTTONS,
        vec![grow.clone()],
    );
    node(
        CUSTOMIZE_DONE,
        TypeRef::BUTTON,
        CUSTOMIZE_BUTTONS,
        // Every change of this sheet applies at once, so leaving it is all
        // Done does, and Escape is the key that leaves a sheet. A client
        // falls back to a sheet's Return button only where that is its one
        // button.
        vec![label("Done"), cancel_key.clone()],
    );

    node(
        TERMINATE,
        TypeRef::DIALOG,
        crate::COLUMN,
        vec![
            label("Terminate"),
            help(TERMINATE_DESCRIPTION),
            dismissed.clone(),
        ],
    );
    node(
        TERMINATE_TARGET,
        TypeRef::TEXT,
        TERMINATE,
        vec![
            (PropertyRef::TEXT, Value::from("")),
            (PropertyRef::ROLE, enum_value(TextRole::Heading)),
        ],
    );
    node(
        TERMINATE_BODY,
        TypeRef::COLUMN,
        TERMINATE,
        vec![label("Request"), spacing(SpacingRole::Normal)],
    );
    node(
        TERMINATE_BUTTONS,
        TypeRef::ROW,
        TERMINATE,
        vec![spacing(SpacingRole::Normal)],
    );
    node(
        TERMINATE_SPACER,
        TypeRef::SPACER,
        TERMINATE_BUTTONS,
        vec![grow.clone()],
    );
    node(
        TERMINATE_CANCEL,
        TypeRef::BUTTON,
        TERMINATE_BUTTONS,
        vec![
            label("Cancel"),
            help("Closes this sheet and discards a prepared request without acting on it."),
            cancel_key.clone(),
        ],
    );

    node(
        VIEW_NAME,
        TypeRef::DIALOG,
        crate::COLUMN,
        vec![label(NameUse::Save.title()), dismissed.clone()],
    );
    node(
        VIEW_NAME_BUTTONS,
        TypeRef::ROW,
        VIEW_NAME,
        vec![spacing(SpacingRole::Normal)],
    );
    node(
        VIEW_NAME_SPACER,
        TypeRef::SPACER,
        VIEW_NAME_BUTTONS,
        vec![grow.clone()],
    );
    node(
        VIEW_NAME_CANCEL,
        TypeRef::BUTTON,
        VIEW_NAME_BUTTONS,
        vec![label("Cancel"), cancel_key.clone()],
    );
    node(
        VIEW_NAME_SAVE,
        TypeRef::BUTTON,
        VIEW_NAME_BUTTONS,
        vec![label("Save"), default_key.clone()],
    );

    node(
        INTERVAL,
        TypeRef::DIALOG,
        crate::COLUMN,
        vec![label("Update Interval"), dismissed.clone()],
    );
    node(
        INTERVAL_BUTTONS,
        TypeRef::ROW,
        INTERVAL,
        vec![spacing(SpacingRole::Normal)],
    );
    node(
        INTERVAL_SPACER,
        TypeRef::SPACER,
        INTERVAL_BUTTONS,
        vec![grow.clone()],
    );
    node(
        INTERVAL_CANCEL,
        TypeRef::BUTTON,
        INTERVAL_BUTTONS,
        vec![label("Cancel"), cancel_key],
    );
    node(
        INTERVAL_OK,
        TypeRef::BUTTON,
        INTERVAL_BUTTONS,
        vec![label("Apply"), default_key],
    );
    // The filter bar's status line, after its fields.
    for sheet in [CUSTOMIZE, TERMINATE, VIEW_NAME, INTERVAL] {
        operations.push(sheet_width(sheet));
    }
    // Each sheet's first line says what the sheet is.
    for (heading, sheet, words) in [
        (CUSTOMIZE_HEADING, CUSTOMIZE, "Customize Layout"),
        (VIEW_NAME_HEADING, VIEW_NAME, NameUse::Save.title()),
        (INTERVAL_HEADING, INTERVAL, INTERVAL_TITLE),
    ] {
        operations.push(Operation::create_node(
            heading,
            TypeRef::TEXT,
            Some(sheet),
            Some(0),
            vec![
                (PropertyRef::TEXT, Value::from(words)),
                (PropertyRef::ROLE, enum_value(TextRole::Heading)),
            ],
        ));
        operations.push(sheet_text_width(heading));
    }
    operations.push(Operation::create_node(
        FILTER_BAR_STATUS,
        TypeRef::TEXT,
        Some(window::FILTER_BAR),
        Some(4),
        vec![
            (PropertyRef::TEXT, Value::from("")),
            (PropertyRef::ROLE, enum_value(TextRole::Status)),
        ],
    ));
    operations
}

/// The hint that holds `sheet`, a `Dialog`, to [`SHEET_WIDTH`] at least.
pub fn sheet_width(sheet: NodeId) -> Operation {
    Column::op_set_minimum_size_for(sheet, Size::new(SHEET_WIDTH, 0.0))
}

/// The hint that wraps a sheet's `text` node at [`SHEET_TEXT_WIDTH`].
pub fn sheet_text_width(text: NodeId) -> Operation {
    Column::op_set_maximum_size_for(text, Size::new(SHEET_TEXT_WIDTH, f64::from(u16::MAX)))
}

/// The Sort By items with the column each orders by.
pub const SORT_ITEMS: [(NodeId, ProcessField); 4] = [
    (MV_SORT_PID, ProcessField::Pid),
    (MV_SORT_NAME, ProcessField::Name),
    (MV_SORT_RESIDENT, ProcessField::Resident),
    (MV_SORT_CPU, ProcessField::Cpu),
];

/// The Columns items with the column each shows or hides.
pub const COLUMN_ITEMS: [(NodeId, ProcessField); 4] = [
    (MV_COLUMN_PID, ProcessField::Pid),
    (MV_COLUMN_NAME, ProcessField::Name),
    (MV_COLUMN_RESIDENT, ProcessField::Resident),
    (MV_COLUMN_CPU, ProcessField::Cpu),
];

/// The Meters items with the meter each shows or hides.
pub const METER_ITEMS: [(NodeId, Meter); 6] = [
    (MV_METER_CPU, Meter::Cpu),
    (MV_METER_MEMORY, Meter::Memory),
    (MV_METER_SWAP, Meter::Swap),
    (MV_METER_LOAD, Meter::Load),
    (MV_METER_UPTIME, Meter::Uptime),
    (MV_METER_PROCESSES, Meter::Processes),
];

/// The Graphs items with the card each shows or hides.
pub const GRAPH_ITEMS: [(NodeId, Panel); 4] = [
    (MV_GRAPH_CPU, Panel::Cpu),
    (MV_GRAPH_MEMORY, Panel::Memory),
    (MV_GRAPH_DISK, Panel::Disk),
    (MV_GRAPH_NETWORK, Panel::Network),
];

/// Each item that only follows one shell control: the item, the control
/// whose `enabled` and help it takes and without which it is collapsed.
/// Items with a state of their own are added to these in [`targets`].
pub const FOLLOWERS: [(NodeId, NodeId); 35] = [
    (TB_PAUSE, crate::SAMPLING_PAUSE),
    (MV_PAUSE, crate::SAMPLING_PAUSE),
    (TB_REFRESH, crate::SAMPLING_REFRESH),
    (MV_REFRESH, crate::SAMPLING_REFRESH),
    (MV_INTERVAL_OTHER, crate::INTERVAL_APPLY),
    (INTERVAL_OK, crate::INTERVAL_APPLY),
    (MV_HISTORY_OLDEST, crate::history_view::HISTORY_OLDEST),
    (MV_HISTORY_EARLIER, crate::history_view::HISTORY_EARLIER),
    (MV_HISTORY_LATER, crate::history_view::HISTORY_LATER),
    (MV_HISTORY_NEWEST, crate::history_view::HISTORY_NEWEST),
    (MV_COMPARE_MARK, crate::history_view::COMPARE_MARK),
    (MV_COMPARE_CLEAR, crate::history_view::COMPARE_CLEAR),
    (MV_TREE, crate::VIEW_TOGGLE),
    (MV_FOLLOW, crate::FOLLOW_TOGGLE),
    (MV_USER_THREADS, crate::USER_THREADS_TOGGLE),
    (MV_KERNEL_THREADS, crate::KERNEL_THREADS_TOGGLE),
    (MV_SORT_PID, crate::SORT_PID),
    (MV_SORT_NAME, crate::SORT_NAME),
    (MV_SORT_RESIDENT, crate::SORT_RESIDENT),
    (MV_SORT_CPU, crate::SORT_CPU),
    (MV_COLUMNS_RESTORE, crate::COLUMNS_RESTORE),
    (MV_METERS_HIDE, crate::METERS_HEADER),
    (MV_METERS_RESTORE, crate::METERS_RESTORE),
    (MV_GRAPHS_RESTORE, crate::dashboard::PANELS_RESTORE),
    (MP_FIND_NEXT, crate::SEARCH_NEXT),
    (MP_FIND_PREVIOUS, crate::SEARCH_PREVIOUS),
    (TB_TAG, crate::TAG_TOGGLE),
    (MP_TAG, crate::TAG_TOGGLE),
    (CT_TAG, crate::TAG_TOGGLE),
    (CR_TAG, crate::TAG_TOGGLE),
    (MP_TAG_DESCENDANTS, crate::TAG_DESCENDANTS),
    (CT_TAG_DESCENDANTS, crate::TAG_DESCENDANTS),
    (CR_TAG_DESCENDANTS, crate::TAG_DESCENDANTS),
    (MP_TAGS_CLEAR, crate::TAGS_CLEAR),
    (window::INSPECTOR_TERMINATE, crate::ACTION_PREPARE),
];

/// The Saved Views menu's commands, each with the shell button it follows.
pub const SAVED_FOLLOWERS: [(NodeId, NodeId); 4] = [
    (MV_SAVED_SAVE, crate::SAVED_VIEW_CREATE),
    (MV_SAVED_RENAME, crate::SAVED_VIEW_RENAME),
    (MV_SAVED_DELETE, crate::SAVED_VIEW_DELETE),
    (MV_SAVED_RESTORE, crate::SAVED_VIEWS_RESTORE),
];

/// The other items that open the Terminate sheet: each follows Prepare.
pub const TERMINATE_ITEMS: [NodeId; 4] = [TB_TERMINATE, MP_TERMINATE, CT_TERMINATE, CR_TERMINATE];

/// What [`targets`] cannot read from the store: the view's own state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    /// The sampling interval, in milliseconds.
    pub interval_ms: u64,
    /// Whose processes are listed, when it is one of the two segments.
    pub scope: Option<ItemId>,
    /// Whether History is chosen; `None` without the Live/History view.
    pub history: Option<bool>,
    /// The Customize Layout sheet's list and its selected row.
    pub section: Section,
    pub selected: Option<Item>,
    /// What the view-name sheet's Save does.
    pub name_use: Option<NameUse>,
    /// The process list's columns, in order.
    pub columns: Vec<ProcessField>,
    /// Whether the tree shows the processes.
    pub tree: bool,
    /// Whether any process is tagged.
    pub any_tagged: bool,
}

/// One property a chrome node should hold: `None` is no such property.
pub type Target = (NodeId, PropertyRef, Option<Value>);

/// Reads the shell's controls.
struct Shell<'a>(&'a SemanticStore);

impl Shell<'_> {
    fn exists(&self, node: NodeId) -> bool {
        self.0.get_node(node).is_some()
    }

    /// Whether `node` exists and is not published disabled.
    fn enabled(&self, node: NodeId) -> bool {
        self.0.get_node(node).is_some_and(|node| {
            node.get_property(PropertyRef::ENABLED) != Some(&Value::Bool(false))
        })
    }

    fn string(&self, node: NodeId, property: PropertyRef) -> Option<String> {
        self.0
            .get_node(node)?
            .get_property(property)?
            .as_string()
            .map(str::to_string)
    }

    fn label(&self, node: NodeId) -> String {
        self.string(node, PropertyRef::LABEL).unwrap_or_default()
    }

    /// Whether `node`'s label offers to hide: what it controls is shown.
    fn offers_hide(&self, node: NodeId) -> bool {
        self.label(node).starts_with("Hide ")
    }

    fn checked(&self, node: NodeId) -> bool {
        self.0
            .get_node(node)
            .and_then(|node| node.get_property(PropertyRef::VALUE))
            == Some(&Value::Bool(true))
    }

    /// `item` follows `source`: enabled when it is, collapsed when there is
    /// none, and with its help text.
    fn follow(&self, targets: &mut Vec<Target>, item: NodeId, source: NodeId) {
        targets.push((
            item,
            PropertyRef::ENABLED,
            Some(Value::Bool(self.enabled(source))),
        ));
        targets.push((
            item,
            PropertyRef::VISIBILITY,
            Some(visibility(self.exists(source))),
        ));
        if let Some(help) = self.string(source, PropertyRef::ACCESSIBLE_DESCRIPTION) {
            targets.push((
                item,
                PropertyRef::ACCESSIBLE_DESCRIPTION,
                Some(Value::String(help)),
            ));
        }
    }
}

/// What every mirrored property of this module's nodes should be now, from
/// the shell controls `store` holds and from `model`.
pub fn targets(store: &SemanticStore, model: &Model) -> Vec<Target> {
    let shell = Shell(store);
    let mut targets: Vec<Target> = Vec::new();
    let follow = |targets: &mut Vec<Target>, item: NodeId, source: NodeId| {
        shell.follow(targets, item, source);
    };
    let label = |item: NodeId, text: &str| (item, PropertyRef::LABEL, Some(Value::from(text)));
    let check = |item: NodeId, on: bool| (item, PropertyRef::VALUE, Some(Value::Bool(on)));
    let enabled = |item: NodeId, on: bool| (item, PropertyRef::ENABLED, Some(Value::Bool(on)));
    let shown = |item: NodeId, on: bool| (item, PropertyRef::VISIBILITY, Some(visibility(on)));
    let choice = |item: NodeId, chosen: Option<ItemId>| {
        (item, PropertyRef::VALUE, chosen.map(Value::ItemId))
    };

    for (item, source) in FOLLOWERS {
        follow(&mut targets, item, source);
    }
    for item in TERMINATE_ITEMS {
        follow(&mut targets, item, crate::ACTION_PREPARE);
    }

    // Sampling.
    let paused = shell.label(crate::SAMPLING_PAUSE) == crate::sampling::RESUME_LABEL;
    targets.push(label(TB_PAUSE, if paused { "Resume" } else { "Pause" }));
    targets.push((
        TB_PAUSE,
        PropertyRef::ICON,
        Some(enum_value(if paused { Icon::Resume } else { Icon::Pause })),
    ));
    targets.push(label(
        MV_PAUSE,
        if paused {
            "Resume Updates"
        } else {
            "Pause Updates"
        },
    ));
    let interval = shell.enabled(crate::INTERVAL_APPLY);
    for (item, preset, _) in INTERVAL_PRESETS {
        targets.push(enabled(item, interval));
        targets.push(check(item, model.interval_ms == preset));
    }

    // Live or History.
    let modes = [
        crate::history_view::HISTORY_LIVE,
        crate::history_view::HISTORY_SHOW,
    ];
    let has_history = model.history.is_some() && shell.exists(modes[0]);
    let mode_enabled = modes.into_iter().any(|node| shell.enabled(node));
    let in_history = model.history == Some(true);
    for item in [TB_MODE, MV_LIVE, MV_HISTORY, MV_HISTORY_TIME] {
        targets.push(shown(item, has_history));
    }
    for item in [TB_MODE, MV_LIVE, MV_HISTORY] {
        targets.push(enabled(item, mode_enabled));
    }
    targets.push(choice(
        TB_MODE,
        Some(if in_history { MODE_HISTORY } else { MODE_LIVE }),
    ));
    targets.push(check(MV_LIVE, has_history && !in_history));
    targets.push(check(MV_HISTORY, in_history));

    // Whose processes.
    let scope_enabled = shell.enabled(crate::OWNER_MINE) || shell.enabled(crate::OWNER_ALL);
    for item in [TB_SCOPE, MV_MINE, MV_ALL] {
        targets.push(enabled(item, scope_enabled));
    }
    targets.push(choice(TB_SCOPE, model.scope));
    targets.push(check(MV_MINE, model.scope == Some(SCOPE_MINE)));
    targets.push(check(MV_ALL, model.scope == Some(SCOPE_ALL)));

    // The checkboxes.
    for (item, source) in [
        (MV_TREE, crate::VIEW_TOGGLE),
        (MV_FOLLOW, crate::FOLLOW_TOGGLE),
        (MV_USER_THREADS, crate::USER_THREADS_TOGGLE),
        (MV_KERNEL_THREADS, crate::KERNEL_THREADS_TOGGLE),
    ] {
        targets.push(check(item, shell.checked(source)));
    }

    // Sort By: the column's name with the direction while it is the key.
    for ((item, _), (source, _)) in SORT_ITEMS.into_iter().zip(crate::SORT_BUTTONS) {
        let title = shell.label(source);
        let title = title.strip_prefix("Sort by ").unwrap_or(&title).to_string();
        targets.push(check(item, title.ends_with('↑') || title.ends_with('↓')));
        targets.push(label(item, &title));
    }

    // Columns, Meters, Graphs: checked while shown.
    for (item, field) in COLUMN_ITEMS {
        if let Some(source) = Action::Column(ColumnAction::Toggle(field)).source() {
            follow(&mut targets, item, source);
            targets.push(check(item, shell.offers_hide(source)));
        }
    }
    for (item, meter) in METER_ITEMS {
        if let Some(source) = Action::Meter(MeterAction::Toggle(meter)).source() {
            follow(&mut targets, item, source);
            targets.push(check(item, shell.offers_hide(source)));
        }
    }
    targets.push(label(
        MV_METERS_HIDE,
        if shell.offers_hide(crate::METERS_HEADER) {
            "Hide All Meters"
        } else {
            "Show Meters"
        },
    ));
    for (item, panel) in GRAPH_ITEMS {
        if let Some(source) = Action::Panel(PanelAction::Visibility(panel)).source() {
            follow(&mut targets, item, source);
            targets.push(check(item, shell.offers_hide(source)));
        }
    }

    // The saved views publish their own pop-up and menu with their controls
    // ([`saved_view_targets`]); without them there is none.
    if !shell.exists(crate::SAVED_VIEW_SLOTS[0]) {
        targets.extend(saved_view_targets(store, None));
    }

    // The Customize Layout sheet's controls act on its selected row.
    let selected = model
        .selected
        .filter(|item| item.section() == model.section);
    let source = |arrange: Arrange| {
        selected
            .and_then(|item| item.action(arrange))
            .and_then(Action::source)
    };
    for (control, arrange) in [
        (CUSTOMIZE_SHOWN, Arrange::Shown),
        (CUSTOMIZE_UP, Arrange::Up),
        (CUSTOMIZE_DOWN, Arrange::Down),
        (CUSTOMIZE_STYLE, Arrange::Style),
    ] {
        targets.push(enabled(
            control,
            source(arrange).is_some_and(|source| shell.enabled(source)),
        ));
    }
    targets.push(check(
        CUSTOMIZE_SHOWN,
        source(Arrange::Shown).is_some_and(|source| shell.offers_hide(source)),
    ));
    targets.push(shown(CUSTOMIZE_STYLE, model.section == Section::Meters));
    // A bar-capable meter's shell button offers the other style.
    targets.push(choice(
        CUSTOMIZE_STYLE,
        source(Arrange::Style).map(|source| {
            if shell.label(source).ends_with("as text") {
                STYLE_BAR
            } else {
                STYLE_TEXT
            }
        }),
    ));
    targets.push(enabled(
        CUSTOMIZE_RESTORE,
        shell.enabled(model.section.restore()),
    ));

    // The process list's headings (PX-073-G15): each column's short name,
    // with the direction on the sort key, where the shell's say the unit in
    // words (`CPU (100% = 1 CPU)`; the inspector and About the CPU figures
    // say that now). The tag column is named only while something is
    // tagged: unnamed and empty, a client gives it no width.
    let sorted = |field: ProcessField| {
        crate::SORT_BUTTONS
            .iter()
            .find(|(_, sorted)| *sorted == field)
            .map(|(button, _)| shell.label(*button))
            .and_then(|title| title.chars().last())
            .filter(|arrow| *arrow == '↑' || *arrow == '↓')
    };
    let mut headings: Vec<Value> = model
        .columns
        .iter()
        .map(|field| {
            Value::String(match sorted(*field) {
                Some(arrow) => format!("{} {arrow}", field.button_name()),
                None => field.button_name().to_string(),
            })
        })
        .collect();
    headings.push(Value::from(if model.any_tagged {
        crate::tags::TAG_HEADING
    } else {
        ""
    }));
    let listed = |node: NodeId| {
        shell
            .0
            .get_node(node)
            .and_then(|node| node.get_property(PropertyRef::COLUMNS))
            .and_then(|columns| match columns {
                Value::List(columns) => Some(columns.len()),
                _ => None,
            })
    };
    // Only where the shell's own list has as many columns: its units and
    // sensitivities are per column.
    if listed(crate::TABLE) == Some(headings.len()) {
        targets.push((
            crate::TABLE,
            PropertyRef::COLUMNS,
            Some(Value::List(headings.clone())),
        ));
    }
    headings.push(Value::from(crate::tree::PARENT_HEADING));
    if listed(crate::TREE) == Some(headings.len()) {
        targets.push((
            crate::TREE,
            PropertyRef::COLUMNS,
            Some(Value::List(headings)),
        ));
    }

    // The Terminate sheet shows the observation line only while a sent
    // request is being watched.
    if let Some(observed) = shell.string(crate::ACTIONS_OBSERVED, PropertyRef::TEXT) {
        targets.push(shown(
            crate::ACTIONS_OBSERVED,
            observed != crate::actions::OBSERVED_IDLE,
        ));
    }
    // A prepared request waits for Confirm exactly while the shell's Cancel
    // is enabled. The sheet then shows its title, the request's one
    // question and one secondary line, and nothing that restates them
    // (PX-073-G15, second round).
    let waiting = shell.enabled(crate::ACTION_CANCEL);
    // The status line shows only once it says more than the sheet's own
    // lines do: a refusal, a request on hold, an outcome. Its text is
    // published whatever the sheet shows.
    if let Some(status) = shell.string(crate::ACTIONS_STATUS, PropertyRef::TEXT) {
        let idle = [
            crate::actions::DRY_RUN_STATUS,
            crate::actions::TERMINATE_STATUS,
            crate::actions::READ_ONLY_STATUS,
        ]
        .contains(&status.as_str());
        let restated = waiting && crate::actions::restates_prepared(&status);
        targets.push(shown(crate::ACTIONS_STATUS, !idle && !restated));
    }
    // In the Terminate sheet, Prepare gives its place to a prepared
    // request's Confirm button: the button row holds Cancel and one action.
    // The opening body line gives its place to the question, and the
    // deadline line is shown under it.
    if shell.exists(crate::ACTION_PREPARE) {
        targets.push(shown(crate::ACTION_PREPARE, !waiting));
        targets.push(shown(window::TERMINATE_NOTE, !waiting));
        targets.push(shown(window::TERMINATE_DEADLINE, waiting));
    }

    // The view-name sheet's Save is the shell's Save as new view or Rename
    // active view.
    let name_use = model.name_use.unwrap_or(NameUse::Save);
    targets.push(enabled(VIEW_NAME_SAVE, shell.enabled(name_use.source())));
    targets
}

/// The saved views as their pop-up and menu state them: the server's own
/// list, never read back from a button's words, since a view may be named
/// anything (`Work (active)`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedCommands {
    /// The views' names, by slot.
    pub names: Vec<String>,
    /// The active view's slot.
    pub active: Option<usize>,
    /// Whether Save as New View…, Rename Active View…, Delete Active View
    /// and Restore Default Views apply, in [`SAVED_FOLLOWERS`]' order.
    pub enabled: [bool; 4],
}

/// The saved views' pop-up and menu: one choice and one check item per
/// view, and the menu's commands. `None` without saved views: all collapsed.
pub fn saved_view_targets(store: &SemanticStore, saved: Option<&SavedCommands>) -> Vec<Target> {
    let shell = Shell(store);
    let mut targets: Vec<Target> = Vec::new();
    let enabled = |item: NodeId, on: bool| (item, PropertyRef::ENABLED, Some(Value::Bool(on)));
    let shown = |item: NodeId, on: bool| (item, PropertyRef::VISIBILITY, Some(visibility(on)));
    let installed = saved.is_some();
    let none = SavedCommands::default();
    let saved = saved.unwrap_or(&none);
    for ((item, source), applies) in SAVED_FOLLOWERS.into_iter().zip(saved.enabled) {
        targets.push(enabled(item, applies));
        targets.push(shown(item, installed));
        if let Some(help) = shell.string(source, PropertyRef::ACCESSIBLE_DESCRIPTION) {
            targets.push((
                item,
                PropertyRef::ACCESSIBLE_DESCRIPTION,
                Some(Value::String(help)),
            ));
        }
    }
    targets.push(shown(MV_SAVED, installed));
    targets.push(shown(TB_SAVED_VIEW, installed));
    let mut views = Vec::new();
    for (slot, item) in SAVED_ITEMS.into_iter().enumerate() {
        let name = saved.names.get(slot);
        targets.push(shown(item, name.is_some()));
        targets.push(enabled(item, name.is_some()));
        targets.push((
            item,
            PropertyRef::VALUE,
            Some(Value::Bool(name.is_some() && saved.active == Some(slot))),
        ));
        if let Some(name) = name {
            targets.push((item, PropertyRef::LABEL, Some(Value::from(name.as_str()))));
            views.push(Choice::new(saved_item(slot), name));
        }
    }
    targets.push(enabled(TB_SAVED_VIEW, !views.is_empty()));
    targets.push((
        TB_SAVED_VIEW,
        PropertyRef::ITEMS,
        Some(choices_value(&views)),
    ));
    targets.push((
        TB_SAVED_VIEW,
        PropertyRef::VALUE,
        saved
            .active
            .filter(|slot| *slot < views.len())
            .map(|slot| Value::ItemId(saved_item(slot))),
    ));
    targets
}

/// Commits what differs between `targets` and the store, in one transaction;
/// nothing when nothing differs. Every target of `reassert` is committed
/// whether it differs or not: a check item or a choice the user just changed
/// already shows what was asked, so the value the server holds has to be
/// sent to put a refused or repeated change back (§6.3). Returns whether
/// anything was committed.
pub fn apply(
    session: &Session,
    targets: &[Target],
    reassert: Option<NodeId>,
) -> Result<bool, SessionError> {
    let operations = session.with_store(|store| operations(store, targets, reassert));
    if operations.is_empty() {
        return Ok(false);
    }
    session.transaction(|ui| {
        for operation in &operations {
            ui.apply_op(operation)?;
        }
        Ok(())
    })?;
    Ok(true)
}

/// The operations [`apply`] commits: what differs between `targets` and
/// `store`, and every target of `reassert`.
pub fn operations(
    store: &SemanticStore,
    targets: &[Target],
    reassert: Option<NodeId>,
) -> Vec<Operation> {
    // One node's targets, together and in first-seen order.
    let mut nodes: Vec<(NodeId, Vec<&Target>)> = Vec::new();
    for target in targets {
        match nodes.iter_mut().find(|(node, _)| *node == target.0) {
            Some((_, own)) => own.push(target),
            None => nodes.push((target.0, vec![target])),
        }
    }
    let mut operations = Vec::new();
    for (id, own) in &nodes {
        let Some(held) = store.get_node(*id) else {
            continue;
        };
        let changed: Vec<&Target> = own
            .iter()
            .copied()
            .filter(|target| {
                reassert == Some(*id) || held.get_property(target.1) != target.2.as_ref()
            })
            .collect();
        // A choice control's choices and selection change together: its
        // selection must name one of its choices at every step (§7.4).
        let items = changed
            .iter()
            .find(|target| target.1 == PropertyRef::ITEMS)
            .and_then(|target| target.2.clone());
        let replaced = items.is_some();
        if let Some(items) = items {
            let selection = own
                .iter()
                .find(|target| target.1 == PropertyRef::VALUE)
                .and_then(|target| target.2.clone());
            match selection {
                Some(selection) => operations.push(Operation::batch_property_set(
                    *id,
                    [(PropertyRef::ITEMS, items), (PropertyRef::VALUE, selection)],
                )),
                None => {
                    if held.has_property(PropertyRef::VALUE) {
                        operations.push(Operation::clear_property(*id, PropertyRef::VALUE));
                    }
                    operations.push(Operation::set_property(*id, PropertyRef::ITEMS, items));
                }
            }
        }
        // A collection's headings change with its per-column lists in one
        // operation: the store holds the three to each other (PX-094).
        let headings = changed
            .iter()
            .find(|target| target.1 == PropertyRef::COLUMNS)
            .and_then(|target| target.2.clone());
        let renamed = headings.is_some();
        if let Some(headings) = headings {
            let mut together = vec![(PropertyRef::COLUMNS, headings)];
            for property in [PropertyRef::COLUMN_UNITS, PropertyRef::COLUMN_SENSITIVITIES] {
                if let Some(value) = held.get_property(property) {
                    together.push((property, value.clone()));
                }
            }
            operations.push(Operation::batch_property_set(*id, together));
        }
        for (_, property, value) in changed {
            if replaced && (*property == PropertyRef::ITEMS || *property == PropertyRef::VALUE) {
                continue;
            }
            if renamed && *property == PropertyRef::COLUMNS {
                continue;
            }
            match value {
                Some(value) => {
                    operations.push(Operation::set_property(*id, *property, value.clone()));
                }
                None if held.has_property(*property) => {
                    operations.push(Operation::clear_property(*id, *property));
                }
                None => {}
            }
        }
    }
    operations
}

#[cfg(test)]
mod tests {
    use super::*;
    use srui_sdk::Shortcut;
    use std::collections::BTreeSet;

    #[test]
    fn the_nodes_are_one_range_and_every_follower_is_one_of_them() {
        for (index, node) in NODES.iter().enumerate() {
            assert_eq!(node.get(), FIRST_NODE.get() + index as u64);
        }
        let mut items = BTreeSet::new();
        for (item, _) in FOLLOWERS.into_iter().chain(SAVED_FOLLOWERS) {
            assert!(
                NODES.contains(&item) || item == window::INSPECTOR_TERMINATE,
                "{item:?}"
            );
            assert!(items.insert(item), "{item:?} follows two controls");
        }
        for item in TERMINATE_ITEMS {
            assert!(items.insert(item), "{item:?} follows two controls");
        }
    }

    /// The window binds exactly the shortcuts the shell binds, and the two
    /// the device tables had: each once, canonical, and with Command.
    #[test]
    fn the_shortcuts_are_the_shells_each_on_one_node() {
        let mut bound = BTreeSet::new();
        let mut nodes = BTreeSet::new();
        for (node, shortcut) in SHORTCUTS
            .iter()
            .map(|(item, _, shortcut)| (*item, *shortcut))
            .chain(FOCUS_SHORTCUTS)
        {
            let parsed = Shortcut::parse(shortcut).unwrap();
            assert_eq!(parsed.canonical(), shortcut);
            assert!(parsed.primary, "{shortcut}");
            assert!(bound.insert(shortcut), "{shortcut} is bound twice");
            assert!(nodes.insert(node), "{node:?} has two shortcuts");
        }
        let mut shells: BTreeSet<&str> = crate::KEYBOARD_SHORTCUTS
            .iter()
            .map(|(_, shortcut)| *shortcut)
            .collect();
        shells.extend(["primary+alt+i", "primary+alt+n"]);
        assert_eq!(bound, shells, "no shortcut is added and none is dropped");
        // A command's shortcut comes from the shell control that held it.
        for (_, control, shortcut) in SHORTCUTS {
            let held = crate::KEYBOARD_SHORTCUTS
                .iter()
                .find(|(node, _)| *node == control)
                .map(|(_, shortcut)| *shortcut);
            assert!(
                held == Some(shortcut)
                    || control == crate::disks::DISK_TABLE
                    || control == crate::network::NETWORK_TABLE,
                "{control:?} {shortcut}"
            );
        }
    }

    #[test]
    fn a_customize_row_names_its_item_and_its_shell_buttons() {
        let mut items = BTreeSet::new();
        for section in Section::ALL {
            assert_eq!(Section::of_item(section.item()), Some(section));
        }
        let all = crate::meters::METERS
            .into_iter()
            .map(Item::Meter)
            .chain(Panel::ALL.into_iter().map(Item::Graph))
            .chain(
                crate::catalogue::PROCESS_LIST
                    .iter()
                    .copied()
                    .map(Item::Column),
            );
        for item in all {
            assert!(items.insert(item.item()), "{item:?}");
            assert_eq!(Item::of_item(item.item()), Some(item));
            for arrange in [Arrange::Shown, Arrange::Up, Arrange::Down] {
                let action = item.action(arrange).unwrap();
                assert!(action.source().is_some(), "{item:?} {arrange:?}");
            }
            let styled = matches!(item, Item::Meter(meter) if meter.supports_bar());
            assert_eq!(
                item.action(Arrange::Style)
                    .and_then(Action::source)
                    .is_some(),
                styled,
                "{item:?}"
            );
        }
        assert_eq!(Item::of_item(ItemId::new(99)), None);
        assert_eq!(saved_slot(saved_item(7)), Some(7));
        assert_eq!(saved_slot(ItemId::new(9)), None);
        assert_eq!(saved_slot(ItemId::new(0)), None);
    }
}
