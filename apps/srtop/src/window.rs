//! The Process Explorer window's regions (PX-073-G16; window-chrome.md §§3,
//! 4, 6.2, 6.3, 7, 10; dashboard.md §§4–7; D1 §§7, 10, 12, 22, 23).
//!
//! With the dashboard installed the shell's column holds, from the top:
//!
//! 1. the **meter line** ([`METER_LINE`], a `Row` named Host summary): the
//!    Graphs disclosure `Button` with its `Text`, one compact meter per shown
//!    meter, and, while the graphs are collapsed, the disk and network rates;
//! 2. the **graph band** ([`GRAPH_BAND`], a labelled `Row`): one card per
//!    shown panel. Showing or hiding it is one `visibility` set on that one
//!    node;
//! 3. the **pages** ([`PAGES`], `Tabs`): Processes, Disks and Network, each a
//!    `Split` of its table and its inspector under one row (the Find row or
//!    the table's status line); the Recorded page ([`crate::recorded`],
//!    PX-073-G20), and Alerts and Explanations pages that have a tab only
//!    where srtop was started with them;
//! 4. the **status bar** ([`STATUS_BAR`]).
//!
//! The server sends no geometry: every size here is a layout hint (§10).
//! This module names the nodes and words the texts; [`crate::dashboard`]
//! creates the nodes and publishes them, and [`crate::refresh`] says when.
//!
//! Every command is in the toolbar, the two menus and the dialogs
//! ([`crate::chrome`], PX-073-G14). The shell's own command rows are not
//! shown: they are in [`PARKED`], a page of [`PAGES`] that never has a tab.

use crate::dashboard::Panel;
use crate::meters::Meter;
use crate::metric::{format_cpu_tenths, format_hundredths, format_iec_bytes, format_uptime};
use crate::source::{FigureGap, SwapFigures, SystemCpu, SystemSample};
use srui_sdk::metrics::{GapReason, Reading};
use srui_sdk::NodeId;

/// The meter line: a `Row` named Host summary.
pub const METER_LINE: NodeId = NodeId::new(230);
/// The Graphs disclosure `Button`: an icon, so its label is its accessible
/// name and tooltip, and [`GRAPHS_LABEL`] is the word beside it.
pub const GRAPHS_TOGGLE: NodeId = NodeId::new(231);
pub const GRAPHS_LABEL: NodeId = NodeId::new(232);
/// The CPU and memory meters: a phrase and a small bar, both children of
/// the meter line itself, so a client lays the bar right beside its phrase.
pub const METER_CPU_TEXT: NodeId = NodeId::new(233);
pub const METER_CPU_BAR: NodeId = NodeId::new(234);
pub const METER_MEMORY_TEXT: NodeId = NodeId::new(235);
pub const METER_MEMORY_BAR: NodeId = NodeId::new(236);
pub const METER_SWAP: NodeId = NodeId::new(237);
pub const METER_LOAD: NodeId = NodeId::new(238);
pub const METER_UPTIME: NodeId = NodeId::new(239);
pub const METER_PROCESSES: NodeId = NodeId::new(240);
/// The disk and network rates on the meter line: shown only while the
/// graph band is collapsed, so no current figure is lost with it.
pub const METER_DISK: NodeId = NodeId::new(241);
pub const METER_NETWORK: NodeId = NodeId::new(242);
/// The graph band: one labelled `Row` holding the shown panels' cards.
pub const GRAPH_BAND: NodeId = NodeId::new(243);
const CARD_BASE: u64 = 244;
const NODES_PER_CARD: u64 = 4;
/// The pages.
pub const PAGES: NodeId = NodeId::new(260);
pub const PAGE_PROCESSES: NodeId = NodeId::new(261);
pub const PAGE_DISKS: NodeId = NodeId::new(262);
pub const PAGE_NETWORK: NodeId = NodeId::new(263);
/// The Recorded page (PX-073-G20): the recordings the user started. It
/// replaces the History page PX-073-G14 had in this place.
pub const PAGE_RECORDED: NodeId = NodeId::new(264);
/// The Alerts (PX-093) and Explanations (PX-096) pages: read-only lists,
/// with a tab only where srtop was started with them.
pub const PAGE_ALERTS: NodeId = NodeId::new(265);
pub const PAGE_EXPLANATIONS: NodeId = NodeId::new(266);
/// The first row of the Processes page: the match count, the Find field,
/// Previous, Next and the filter-bar toggle. It is aligned to its trailing
/// edge and is its page's first child, which is how a client knows to draw
/// it at the right of the tab strip's line (PX-073-G15, second round).
pub const FIND_ROW: NodeId = NodeId::new(267);
/// The spacer that led the Find row before it was aligned by its own
/// `horizontal_alignment`: kept, never shown, in [`PARKED`].
pub const FIND_SPACER: NodeId = NodeId::new(268);
pub const FIND_COUNT: NodeId = NodeId::new(269);
pub const FILTER_BAR_TOGGLE: NodeId = NodeId::new(270);
/// The filter bar: Go to PID with its Go button, User, PIDs, Done.
pub const FILTER_BAR: NodeId = NodeId::new(271);
pub const FILTER_BAR_SPACER: NodeId = NodeId::new(272);
pub const FILTER_BAR_DONE: NodeId = NodeId::new(273);
/// The Processes page's `Split`: the table or tree, and the inspector.
pub const PROCESS_SPLIT: NodeId = NodeId::new(274);
pub const PROCESS_LIST: NodeId = NodeId::new(275);
pub const PROCESS_INSPECTOR: NodeId = NodeId::new(276);
/// The inspector's graphs of the selected process: their title with the
/// recording control at its right (PX-073-G20), two graphs on one time axis,
/// each under its own label, and one caption (not recorded, or since when).
pub const HISTORY_GROUP: NodeId = NodeId::new(277);
pub const HISTORY_HEADING: NodeId = NodeId::new(278);
pub const HISTORY_CPU_LABEL: NodeId = NodeId::new(279);
pub const HISTORY_RESIDENT_LABEL: NodeId = NodeId::new(280);
pub const HISTORY_CAPTION: NodeId = NodeId::new(281);
/// The inspector's Tag and Terminate… row.
pub const INSPECTOR_ACTIONS: NodeId = NodeId::new(282);
const DEVICE_PAGE_BASE: u64 = 283;
const NODES_PER_DEVICE_PAGE: u64 = 14;
/// The status bar.
pub const STATUS_BAR: NodeId = NodeId::new(311);
pub const STATUS_LEFT: NodeId = NodeId::new(312);
pub const STATUS_SPACER: NodeId = NodeId::new(313);
pub const STATUS_RIGHT: NodeId = NodeId::new(314);
/// Shell nodes the approved window does not show: the title text, the
/// sentences of the PX-070 summary, the process history's long line and,
/// since PX-073-G14, the shell's command rows, whose state the toolbar,
/// menus and dialogs mirror ([`crate::chrome`]). A collapsed page of
/// [`PAGES`]: it has no tab, is never shown and sizes nothing. Nothing is
/// deleted, so no node ID is ever reused.
pub const PARKED: NodeId = NodeId::new(315);
const ABOUT_BASE: u64 = 316;
const NODES_PER_ABOUT: u64 = 3;
/// The inspector's Terminate… `Button`: opens the Terminate sheet
/// (PX-073-G14). Collapsed where srtop runs without `--actions`.
pub const INSPECTOR_TERMINATE: NodeId = NodeId::new(328);
/// The resident-memory history graph and its fallback: the second of the
/// inspector's two graphs ([`crate::dashboard::DRILL_GRAPH`] is the CPU one).
pub const DRILL_RESIDENT_GRAPH: NodeId = NodeId::new(329);
pub const DRILL_RESIDENT_FALLBACK: NodeId = NodeId::new(330);
/// The first and last node of this module's range, and how many it holds.
pub const FIRST_NODE: NodeId = METER_LINE;
pub const LAST_NODE: NodeId = DRILL_RESIDENT_FALLBACK;
pub const NODE_COUNT: usize = (LAST_NODE.get() - FIRST_NODE.get() + 1) as usize;
const _: () = assert!(
    CARD_BASE + 4 * NODES_PER_CARD == PAGES.get()
        && DEVICE_PAGE_BASE + 2 * NODES_PER_DEVICE_PAGE == STATUS_BAR.get()
        && ABOUT_BASE + 4 * NODES_PER_ABOUT == INSPECTOR_TERMINATE.get()
        && FIRST_NODE.get() > crate::explain_view::GUIDE_TABLE.get()
        && LAST_NODE.get() < crate::actions::PANEL_RANGE_START
);

/// The nodes of the visual pass (PX-073-G15), after [`crate::chrome`]'s: a
/// label beside each compact meter's value, the CPU card's headline row,
/// the process inspector's title, subtitle and label/value rows, the
/// current value beside each history graph's caption, and the Terminate
/// sheet's one body line; then the second round's ([`METER_GROUP_GRAPHS`]
/// on).
pub const METER_CPU_LABEL: NodeId = NodeId::new(479);
pub const METER_MEMORY_LABEL: NodeId = NodeId::new(480);
pub const METER_SWAP_LABEL: NodeId = NodeId::new(481);
pub const METER_LOAD_LABEL: NodeId = NodeId::new(482);
pub const METER_DISK_LABEL: NodeId = NodeId::new(483);
pub const METER_NETWORK_LABEL: NodeId = NodeId::new(484);
/// The CPU card's headline: the figure, large, and beside it a small
/// caption saying of what (`26.1%` `of 4 logical CPUs`). The other cards
/// have several series, so their headline is their graph's own key.
pub const CARD_CPU_HEADLINE: NodeId = NodeId::new(485);
pub const CARD_CPU_CAPTION: NodeId = NodeId::new(486);
/// The process inspector's head: the selected process's name, and its PID
/// with its state.
pub const INSPECTOR_TITLE: NodeId = NodeId::new(487);
pub const INSPECTOR_SUBTITLE: NodeId = NodeId::new(488);
/// The label/value rows: Owner, Parent, Started, CPU, Resident, Tags.
pub const INSPECTOR_FIELDS: NodeId = NodeId::new(489);
const INSPECTOR_FIELD_BASE: u64 = 490;
/// How many label/value rows the inspector has, and their labels.
pub const INSPECTOR_FIELD_LABELS: [&str; 6] =
    ["Owner", "Parent", "Started", "CPU", "Resident", "Tags"];
/// Each history graph's caption row: its caption, and at the right the
/// newest value.
pub const HISTORY_CPU_ROW: NodeId = NodeId::new(508);
pub const HISTORY_CPU_SPACER: NodeId = NodeId::new(509);
pub const HISTORY_CPU_VALUE: NodeId = NodeId::new(510);
pub const HISTORY_RESIDENT_ROW: NodeId = NodeId::new(511);
pub const HISTORY_RESIDENT_SPACER: NodeId = NodeId::new(512);
pub const HISTORY_RESIDENT_VALUE: NodeId = NodeId::new(513);
/// The Terminate sheet's one body line.
pub const TERMINATE_NOTE: NodeId = NodeId::new(514);
/// The visual pass's second round. Each compact meter is a `Row` of its
/// label, its value and its bar, a tight step apart, in a meter line whose
/// own step is relaxed: the gap between two meters is clearly larger than
/// the gap inside one. The Graphs disclosure and its word are one such
/// group, and so is each of the two rates the line states while the graphs
/// are hidden.
pub const METER_GROUP_GRAPHS: NodeId = NodeId::new(515);
pub const METER_GROUP_CPU: NodeId = NodeId::new(516);
pub const METER_GROUP_MEMORY: NodeId = NodeId::new(517);
pub const METER_GROUP_SWAP: NodeId = NodeId::new(518);
pub const METER_GROUP_LOAD: NodeId = NodeId::new(519);
pub const METER_GROUP_DISK: NodeId = NodeId::new(520);
pub const METER_GROUP_NETWORK: NodeId = NodeId::new(521);
/// The Memory card's headline, like the CPU card's: the memory used, large,
/// and a caption saying of what and what swap is (`2.9 GiB` `of 7.4 GiB ·
/// swap none`).
pub const CARD_MEMORY_HEADLINE: NodeId = NodeId::new(522);
pub const CARD_MEMORY_CAPTION: NodeId = NodeId::new(523);
/// The first `Row` of the Disks and of the Network page, aligned to its
/// trailing edge: it holds the page's one summary line, which a client
/// draws at the right of the tab strip's line.
pub const DISKS_SUMMARY_ROW: NodeId = NodeId::new(524);
pub const NETWORK_SUMMARY_ROW: NodeId = NodeId::new(525);
const DEVICE_INSPECTOR_BASE: u64 = 526;
/// The label/value rows of the Disks and of the Network inspector.
pub const DISK_FIELD_LABELS: [&str; 6] = [
    "Device",
    "Sequence",
    "WWID",
    "Read total",
    "Written total",
    "Measured",
];
pub const NETWORK_FIELD_LABELS: [&str; 5] =
    ["Index", "Link", "Received total", "Sent total", "Measured"];
const ABOUT_EXTRA_BASE: u64 = 563;
const NODES_PER_ABOUT_EXTRA: u64 = 3;
/// The Terminate sheet's secondary line while a prepared request waits: how
/// long Confirm stays open and what it sends.
pub const TERMINATE_DEADLINE: NodeId = NodeId::new(575);
/// The Swap meter's bar, shown while the meter layout shows Swap as a bar
/// and the host has swap configured.
pub const METER_SWAP_BAR: NodeId = NodeId::new(576);
/// The first and last node of the visual pass's range, and how many.
pub const FIRST_VISUAL_NODE: NodeId = METER_CPU_LABEL;
pub const LAST_VISUAL_NODE: NodeId = METER_SWAP_BAR;
pub const VISUAL_NODE_COUNT: usize =
    (LAST_VISUAL_NODE.get() - FIRST_VISUAL_NODE.get() + 1) as usize;
const _: () = assert!(
    FIRST_VISUAL_NODE.get() == crate::chrome::LAST_NODE.get() + 1
        && INSPECTOR_FIELD_BASE + 3 * INSPECTOR_FIELD_LABELS.len() as u64 == HISTORY_CPU_ROW.get()
        && DEVICE_INSPECTOR_BASE
            + 4
            + 3 * (DISK_FIELD_LABELS.len() + NETWORK_FIELD_LABELS.len()) as u64
            == ABOUT_EXTRA_BASE
        && ABOUT_EXTRA_BASE + 4 * NODES_PER_ABOUT_EXTRA == TERMINATE_DEADLINE.get()
        && TERMINATE_DEADLINE.get() + 1 == METER_SWAP_BAR.get()
);

/// What the second round adds to a device page: the first `Row` that holds
/// its summary line, and its inspector's subtitle and label/value rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInspectorIds {
    pub summary_row: NodeId,
    /// `Disk · counted in the host total`.
    pub subtitle: NodeId,
    /// The `Column` of the label/value rows.
    pub fields: NodeId,
    first_row: u64,
    /// The rows' labels.
    pub labels: &'static [&'static str],
}

impl DeviceInspectorIds {
    /// The `index`th label/value row.
    pub const fn field(&self, index: usize) -> FieldIds {
        let base = self.first_row + 3 * index as u64;
        FieldIds {
            row: NodeId::new(base),
            label: NodeId::new(base + 1),
            value: NodeId::new(base + 2),
        }
    }
}

/// The second round's nodes of the Disks page for [`Panel::Disk`], of the
/// Network page for [`Panel::Network`].
pub const fn device_inspector(panel: Panel) -> Option<DeviceInspectorIds> {
    let disk_rows = 3 * DISK_FIELD_LABELS.len() as u64;
    match panel {
        Panel::Disk => Some(DeviceInspectorIds {
            summary_row: DISKS_SUMMARY_ROW,
            subtitle: NodeId::new(DEVICE_INSPECTOR_BASE),
            fields: NodeId::new(DEVICE_INSPECTOR_BASE + 1),
            first_row: DEVICE_INSPECTOR_BASE + 2,
            labels: &DISK_FIELD_LABELS,
        }),
        Panel::Network => Some(DeviceInspectorIds {
            summary_row: NETWORK_SUMMARY_ROW,
            subtitle: NodeId::new(DEVICE_INSPECTOR_BASE + 2 + disk_rows),
            fields: NodeId::new(DEVICE_INSPECTOR_BASE + 3 + disk_rows),
            first_row: DEVICE_INSPECTOR_BASE + 4 + disk_rows,
            labels: &NETWORK_FIELD_LABELS,
        }),
        Panel::Cpu | Panel::Memory => None,
    }
}

/// What the second round adds to an About dialog: its title, and the `Row`
/// that holds its Done button at the right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AboutExtraIds {
    pub title: NodeId,
    pub buttons: NodeId,
    pub spacer: NodeId,
}

pub const fn about_extra(panel: Panel) -> AboutExtraIds {
    let base = ABOUT_EXTRA_BASE + panel.index() as u64 * NODES_PER_ABOUT_EXTRA;
    AboutExtraIds {
        title: NodeId::new(base),
        buttons: NodeId::new(base + 1),
        spacer: NodeId::new(base + 2),
    }
}

/// The `Row` that groups a compact meter's label, value and bar on the
/// meter line, for the meters the line shows.
pub const fn meter_group(meter: Meter) -> Option<NodeId> {
    match meter {
        Meter::Cpu => Some(METER_GROUP_CPU),
        Meter::Memory => Some(METER_GROUP_MEMORY),
        Meter::Swap => Some(METER_GROUP_SWAP),
        Meter::Load => Some(METER_GROUP_LOAD),
        Meter::Uptime | Meter::Processes => None,
    }
}

/// What an inspector says while no row of its table is selected: a title
/// and one caption, and nothing else.
pub const NO_PROCESS_TITLE: &str = "No process selected";
pub const NO_SELECTION_CAPTION: &str = "Select a row to see its details.";

/// One label/value row of the process inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldIds {
    pub row: NodeId,
    pub label: NodeId,
    pub value: NodeId,
}

/// The `index`th label/value row ([`INSPECTOR_FIELD_LABELS`]).
pub const fn inspector_field(index: usize) -> FieldIds {
    let base = INSPECTOR_FIELD_BASE + 3 * index as u64;
    FieldIds {
        row: NodeId::new(base),
        label: NodeId::new(base + 1),
        value: NodeId::new(base + 2),
    }
}

/// The label node beside a compact meter's value, for the meters the meter
/// line shows.
pub const fn meter_label(meter: Meter) -> Option<NodeId> {
    match meter {
        Meter::Cpu => Some(METER_CPU_LABEL),
        Meter::Memory => Some(METER_MEMORY_LABEL),
        Meter::Swap => Some(METER_SWAP_LABEL),
        Meter::Load => Some(METER_LOAD_LABEL),
        Meter::Uptime | Meter::Processes => None,
    }
}

/// A meter phrase's value alone: `CPU 26.1%` is `26.1%`.
pub fn meter_value(phrase: &str) -> &str {
    phrase.split_once(' ').map_or("", |(_, value)| value)
}

/// What the process inspector's head and label/value rows say of the
/// selected process ([`crate::inspector::Inspector::summary`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProcessSummary {
    /// The process's name.
    pub title: String,
    /// `PID 4410 · running`.
    pub subtitle: String,
    /// The values of [`INSPECTOR_FIELD_LABELS`] but the last: Owner, Parent,
    /// Started, CPU, Resident.
    pub fields: [String; 5],
    /// Whether the inspector's own status line says more than the head
    /// does (an exit, a record no longer kept, a row not shown) and so is
    /// shown under it.
    pub noted: bool,
}

/// The window nodes one graph card adds to its panel's column: the `Row` of
/// its name and its info button, and its current figures. The time axis's
/// ends are the graph's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardIds {
    pub header: NodeId,
    pub header_spacer: NodeId,
    pub info: NodeId,
    pub figures: NodeId,
}

/// The About dialog of one card: the explanation paragraphs that were
/// visible text (window-chrome.md §6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AboutIds {
    pub dialog: NodeId,
    pub text: NodeId,
    pub done: NodeId,
}

pub const fn card(panel: Panel) -> CardIds {
    let base = CARD_BASE + panel.index() as u64 * NODES_PER_CARD;
    CardIds {
        header: NodeId::new(base),
        header_spacer: NodeId::new(base + 1),
        info: NodeId::new(base + 2),
        figures: NodeId::new(base + 3),
    }
}

pub const fn about(panel: Panel) -> AboutIds {
    let base = ABOUT_BASE + panel.index() as u64 * NODES_PER_ABOUT;
    AboutIds {
        dialog: NodeId::new(base),
        text: NodeId::new(base + 1),
        done: NodeId::new(base + 2),
    }
}

/// Each card's info button ([`card`]) and its About dialog's Done button
/// ([`about`]), by name: an `ACTIVATE` handler is registered on a named
/// constant, which is the shape the no-process-control audit reads
/// (`tests/no_process_control_test.rs`).
pub const CARD_INFO_CPU: NodeId = card(Panel::Cpu).info;
pub const CARD_INFO_MEMORY: NodeId = card(Panel::Memory).info;
pub const CARD_INFO_DISK: NodeId = card(Panel::Disk).info;
pub const CARD_INFO_NETWORK: NodeId = card(Panel::Network).info;
pub const ABOUT_DONE_CPU: NodeId = about(Panel::Cpu).done;
pub const ABOUT_DONE_MEMORY: NodeId = about(Panel::Memory).done;
pub const ABOUT_DONE_DISK: NodeId = about(Panel::Disk).done;
pub const ABOUT_DONE_NETWORK: NodeId = about(Panel::Network).done;

/// The nodes of the Disks or the Network page beside its table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DevicePageIds {
    pub page: NodeId,
    /// The page's one status line, under the tab strip.
    pub status: NodeId,
    pub split: NodeId,
    /// The inspector: a `Scroll` and its `Column`.
    pub inspector: NodeId,
    pub column: NodeId,
    /// The selected device's name, kind, identity, totals and rate baseline.
    pub name: NodeId,
    pub kind: NodeId,
    pub identity: NodeId,
    pub totals: NodeId,
    pub baseline: NodeId,
    /// The Activity group: its heading, the current rates and the graph
    /// with its fallback.
    pub activity: NodeId,
    pub heading: NodeId,
    pub figures: NodeId,
    pub graph: NodeId,
    pub fallback: NodeId,
}

/// The Disks page's nodes for [`Panel::Disk`], the Network page's for
/// [`Panel::Network`]; `None` for a panel with no device table.
pub const fn device_page(panel: Panel) -> Option<DevicePageIds> {
    let (page, slot) = match panel {
        Panel::Disk => (PAGE_DISKS, 0),
        Panel::Network => (PAGE_NETWORK, 1),
        Panel::Cpu | Panel::Memory => return None,
    };
    let base = DEVICE_PAGE_BASE + slot * NODES_PER_DEVICE_PAGE;
    Some(DevicePageIds {
        page,
        status: NodeId::new(base),
        split: NodeId::new(base + 1),
        inspector: NodeId::new(base + 2),
        column: NodeId::new(base + 3),
        name: NodeId::new(base + 4),
        kind: NodeId::new(base + 5),
        identity: NodeId::new(base + 6),
        totals: NodeId::new(base + 7),
        baseline: NodeId::new(base + 8),
        activity: NodeId::new(base + 9),
        heading: NodeId::new(base + 10),
        figures: NodeId::new(base + 11),
        graph: NodeId::new(base + 12),
        fallback: NodeId::new(base + 13),
    })
}

/// A page of [`PAGES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Processes,
    Disks,
    Network,
    /// The processes the user recorded (PX-073-G20).
    Recorded,
    /// PX-093's threshold alerts, where srtop was started with rules.
    Alerts,
    /// PX-096's explanations, where srtop was started with them.
    Explanations,
}

impl Page {
    pub const ALL: [Self; 6] = [
        Self::Processes,
        Self::Disks,
        Self::Network,
        Self::Recorded,
        Self::Alerts,
        Self::Explanations,
    ];

    pub const fn node(self) -> NodeId {
        match self {
            Self::Processes => PAGE_PROCESSES,
            Self::Disks => PAGE_DISKS,
            Self::Network => PAGE_NETWORK,
            Self::Recorded => PAGE_RECORDED,
            Self::Alerts => PAGE_ALERTS,
            Self::Explanations => PAGE_EXPLANATIONS,
        }
    }

    /// The page's tab title.
    pub const fn title(self) -> &'static str {
        match self {
            Self::Processes => "Processes",
            Self::Disks => "Disks",
            Self::Network => "Network",
            Self::Recorded => "Recorded",
            Self::Alerts => "Alerts",
            Self::Explanations => "Explanations",
        }
    }

    pub fn of_node(node: NodeId) -> Option<Self> {
        Self::ALL.into_iter().find(|page| page.node() == node)
    }
}

/// The longest visible text of the approved regions, in characters
/// (window-chrome.md §10 check 4): a value, a label or a status line.
pub const MAX_VISIBLE_TEXT_CHARS: usize = 120;

pub const GRAPHS_DESCRIPTION: &str = "Shows or hides the graphs of CPU, memory, disk and \
     network activity. While they are hidden the host summary also states the disk and network \
     rates. Changes nothing on the host and keeps every graph's history.";
pub const METER_LINE_DESCRIPTION: &str = "The host's current figures, one phrase per meter: \
     CPU busy share of all logical CPUs, memory and swap used of their totals, the load \
     averages over 1, 5 and 15 minutes, the time since boot, and the processes this reader \
     lists. Which meters are shown, and their order, follow the meter layout.";
pub const GRAPH_BAND_DESCRIPTION: &str = "One card per shown graph, in the panel layout's \
     order: its name, its current figures, its graph of the last 15 minutes and an info \
     button that opens what its figures mean. Times are UTC, the server's clock.";
pub const PAGES_DESCRIPTION: &str = "Processes shows the process table or tree and the \
     selected process; Disks the block devices and the selected device; Network the \
     interfaces and the selected interface; Recorded the processes you recorded. Each page keeps \
     its selection and scroll position while another is shown.";
pub const FILTER_BAR_DESCRIPTION: &str = "Go to PID selects a shown process by its PID. User \
     and PIDs filter the process list on the server; while either is set and this bar is \
     hidden, the status bar names the filter.";
pub const FILTER_BAR_TOGGLE_LABEL: &str = "Filter bar";
pub const FILTER_BAR_TOGGLE_DESCRIPTION: &str = "Shows or hides the filter bar: Go to PID, User \
     and PIDs.";
pub const FILTER_BAR_DONE_LABEL: &str = "Done";
pub const STATUS_BAR_DESCRIPTION: &str = "Left: what the shown page lists, what is selected \
     and which filter is active. Right: when the figures were last sampled (UTC, the server's \
     clock), how often, and from which source.";
/// The title above the selected process's graphs, and the caption under
/// them, where srtop keeps no process history.
pub const HISTORY_HEADING_TEXT: &str = "Graphs";
pub const HISTORY_OFF: &str = "Process history is off.";
pub const HISTORY_CPU_TEXT: &str = "CPU, % of one CPU";
pub const HISTORY_RESIDENT_TEXT: &str = "Resident memory";

/// What a card's info button and its About dialog are called.
pub fn about_label(panel: Panel) -> String {
    format!("About the {} figures", card_name(panel))
}

/// A card's name: the panel's, in the mock's one word where it has one.
pub const fn card_name(panel: Panel) -> &'static str {
    match panel {
        Panel::Cpu => "CPU",
        Panel::Memory => "Memory",
        Panel::Disk => "Disk",
        Panel::Network => "Network",
    }
}

/// What a card says to assistive technology, and the first paragraph of its
/// About dialog: what its figures mean (window-chrome.md §6.3). The live
/// detail lines that were visible paragraphs follow it in the dialog.
pub const fn card_description(panel: Panel) -> &'static str {
    match panel {
        Panel::Cpu => {
            "CPU busy share of all logical CPUs over the last interval: user, nice, system, \
             interrupt and steal time over busy plus idle time, from /proc/stat. 100% is every \
             logical CPU busy; a process's own CPU column counts 100% as one CPU. The graph \
             shows the last 15 minutes; a gap is a time nothing was sampled, never zero."
        }
        Panel::Memory => {
            "Memory used is the host's total minus what the kernel reports as available, and \
             swap used is total minus free, from /proc/meminfo, for the whole host: a container \
             or cgroup limit is a separate limit and is not applied. About the Memory figures \
             lists memory by kind, the swap detail and the huge pages."
        }
        Panel::Disk => {
            "Bytes read and written per second between two reads of /proc/diskstats, for the \
             host: each physical disk once, without partitions, stacked devices, loop, zram and \
             RAM disks, so nothing is counted twice. No process is named: these are host \
             figures. The Disks page lists every device; About the Disk figures says which \
             are in the total."
        }
        Panel::Network => {
            "Bytes received and sent per second between two reads of /proc/net/dev, for the \
             host's hardware interfaces: loopback, stacked and virtual interfaces are not \
             added, so nothing is counted twice. No process is named: these are host figures. \
             The Network page lists every interface; About the Network figures says which are \
             in the total."
        }
    }
}

/// A figure a sample could not state, in a word or two and never a number.
fn gap_word(gap: FigureGap) -> &'static str {
    match gap {
        FigureGap::NotProvided => "not provided",
        FigureGap::Unread(crate::source::MissingReason::Denied) => "denied",
        FigureGap::Unread(_) | FigureGap::Unusable => "unavailable",
    }
}

/// `text` capitalised, for a line that starts with a figure's state.
pub fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `text` in at most `limit` characters, cut with a mark.
pub fn cut_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(limit.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// The share a compact meter's bar fills and the words of its phrase.
#[derive(Debug, Clone, PartialEq)]
pub struct MeterFigure {
    /// The meter's phrase: its name and its value or state, `CPU 26.1%`.
    pub text: String,
    /// The bar's fraction in `0.0..=1.0`; `None` hides the bar, so a figure
    /// that could not be stated is never an empty bar that reads as 0%.
    pub fraction: Option<f64>,
    /// The value alone, with its denominator, for a card: `26.1% of 4
    /// logical CPUs`.
    pub figure: String,
}

impl MeterFigure {
    /// This figure of the meter `name` as `reading`, its graph's, has it: the
    /// figure while that is a sample, and otherwise the word for the gap with
    /// no bar, whatever word the sample gave. A swap that is not configured is
    /// `none`.
    pub fn read_as(self, name: &str, reading: Reading) -> Self {
        let reason = match reading {
            Reading::Sample(_) | Reading::Gap(GapReason::NoneConfigured) => return self,
            Reading::Gap(reason) => reason,
        };
        let word = reason.word();
        Self {
            text: format!("{name} {word}"),
            fraction: None,
            // Swap's figure names itself: it is stated beside memory's.
            figure: if self.figure.starts_with("swap ") {
                format!("swap {word}")
            } else {
                capitalized(word)
            },
        }
    }
}

pub(crate) const NOT_SAMPLED: &str = "not sampled";

/// The CPU meter of `system` (`None`: nothing sampled yet).
pub fn cpu_figure(system: Option<&SystemSample>) -> MeterFigure {
    let state = |word: &str| MeterFigure {
        text: format!("CPU {word}"),
        fraction: None,
        figure: capitalized(word),
    };
    match system.map(|system| &system.cpu) {
        None => state(NOT_SAMPLED),
        Some(SystemCpu::Measured(interval)) => {
            match crate::metric::share_tenths(interval.busy, interval.total) {
                Some(tenths) => {
                    let share = format_cpu_tenths(tenths);
                    let of = match interval.cpus {
                        Some(1) => "of 1 logical CPU".to_string(),
                        Some(count) if count > 1 => format!("of {count} logical CPUs"),
                        _ => "of all logical CPUs".to_string(),
                    };
                    MeterFigure {
                        text: format!("CPU {share}"),
                        fraction: Some(tenths as f64 / 1_000.0),
                        figure: format!("{share} {of}"),
                    }
                }
                None => state("unavailable"),
            }
        }
        Some(SystemCpu::WarmingUp) => state("warming up"),
        Some(SystemCpu::Interrupted) => state("unavailable"),
        Some(SystemCpu::Missing(gap)) => state(gap_word(*gap)),
    }
}

/// `used of total` in IEC bytes with its share, or `None` where that share
/// is not defined (a part above its total, or a total of 0).
fn usage(used: Option<u64>, total: u64) -> Option<(String, f64)> {
    let used = used?;
    let tenths = crate::metric::share_tenths(used, total)?;
    Some((
        format!("{} of {}", format_iec_bytes(used), format_iec_bytes(total)),
        tenths as f64 / 1_000.0,
    ))
}

/// The memory meter of `system`.
pub fn memory_figure(system: Option<&SystemSample>) -> MeterFigure {
    let state = |word: &str| MeterFigure {
        text: format!("Memory {word}"),
        fraction: None,
        figure: capitalized(word),
    };
    match system.map(|system| &system.memory) {
        None => state(NOT_SAMPLED),
        Some(Ok(figures)) => {
            match usage(figures.total.checked_sub(figures.available), figures.total) {
                Some((text, fraction)) => MeterFigure {
                    text: format!("Memory {text}"),
                    fraction: Some(fraction),
                    figure: text,
                },
                None => state("unavailable"),
            }
        }
        Some(Err(gap)) => state(gap_word(*gap)),
    }
}

/// The swap meter of `system`: `none` for a host with no swap, never 0% of 0.
pub fn swap_figure(system: Option<&SystemSample>) -> MeterFigure {
    let state = |word: &str| MeterFigure {
        text: format!("Swap {word}"),
        fraction: None,
        figure: format!("swap {word}"),
    };
    match system.map(|system| &system.swap) {
        None => state(NOT_SAMPLED),
        Some(Ok(SwapFigures { total: 0, free: 0 })) => state("none"),
        Some(Ok(figures)) => match usage(figures.total.checked_sub(figures.free), figures.total) {
            Some((text, fraction)) => MeterFigure {
                text: format!("Swap {text}"),
                fraction: Some(fraction),
                figure: format!("swap {text}"),
            },
            None => state("unavailable"),
        },
        Some(Err(gap)) => state(gap_word(*gap)),
    }
}

/// The Memory card's headline: the memory used, and the caption beside it
/// saying of what and what swap is (`2.9 GiB`, `of 7.4 GiB · swap none`). A
/// memory figure that could not be stated is its word, with swap alone in
/// the caption.
pub fn memory_headline(memory: &MeterFigure, swap: &MeterFigure) -> (String, String) {
    match memory.figure.split_once(" of ") {
        Some((used, total)) => (used.to_string(), format!("of {total} · {}", swap.figure)),
        None => (memory.figure.clone(), swap.figure.clone()),
    }
}

/// The load meter's phrase.
pub fn load_text(system: Option<&SystemSample>) -> String {
    match system.map(|system| &system.load) {
        None => format!("Load {NOT_SAMPLED}"),
        Some(Ok(load)) => format!(
            "Load {} {} {}",
            format_hundredths(load.one),
            format_hundredths(load.five),
            format_hundredths(load.fifteen)
        ),
        Some(Err(gap)) => format!("Load {}", gap_word(*gap)),
    }
}

/// The uptime meter's phrase.
pub fn uptime_text(system: Option<&SystemSample>) -> String {
    match system.map(|system| &system.uptime) {
        None => format!("Uptime {NOT_SAMPLED}"),
        Some(Ok(seconds)) => format!("Uptime {}", format_uptime(*seconds)),
        Some(Err(gap)) => format!("Uptime {}", gap_word(*gap)),
    }
}

/// The compact meter's nodes on the meter line, in order: what the meter
/// layout shows, hides and orders. The first is its phrase.
pub const fn meter_nodes(meter: Meter) -> &'static [NodeId] {
    match meter {
        Meter::Cpu => &[METER_CPU_TEXT, METER_CPU_BAR],
        Meter::Memory => &[METER_MEMORY_TEXT, METER_MEMORY_BAR],
        Meter::Swap => &[METER_SWAP, METER_SWAP_BAR],
        Meter::Load => &[METER_LOAD],
        Meter::Uptime => &[METER_UPTIME],
        Meter::Processes => &[METER_PROCESSES],
    }
}

/// What [`crate::refresh::ProcessView`] states for the window, beside the
/// host figures the dashboard reads from the sample itself: everything is
/// already resolved on the server, and nothing here is geometry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Chrome {
    /// The shown meters in the meter layout's order, each with whether it is
    /// shown as a bar; empty while the meters are hidden.
    pub meters: Vec<(Meter, bool)>,
    /// The processes meter's phrase.
    pub processes: String,
    /// The match count beside the Find field; empty while nothing is searched.
    pub find_count: String,
    /// The Processes page's status bar text: row count, selection, filters.
    pub processes_status: String,
    /// The status bar's right side, after the sampling state: the time of the sample whose figures the window
    /// states (UTC), the interval and the source.
    pub sampled: String,
    /// Whether the summary reports a collector error: before the dashboard
    /// has taken a scan, only it knows of one.
    pub collector_error: bool,
    /// The recordings, the recording control and the caption under the
    /// selected process's graphs; `None` where srtop keeps no history.
    pub recorded: Option<crate::recorded::RecordedView>,
    /// The Disks and the Network page's summary line: how many devices are
    /// listed, how many the host total counts and what the rates were
    /// measured over.
    pub device_status: [String; 2],
    /// Whether the section's own device line warns (an incomplete listing,
    /// a device of unknown stacking): the summary then points to About.
    pub device_status_warning: [bool; 2],
    /// The disks and interfaces the two device tables list, each as its own
    /// table's committed sample has them: what a device is, where the graphs'
    /// sample says what it measured.
    pub listing: Option<SystemSample>,
    /// The rows of the disk and the interface table, and whether a row of
    /// each is selected.
    pub device_rows: [usize; 2],
    pub device_selected: [bool; 2],
    /// The device the server resolved as selected in each table, whose
    /// figures an inspector states when no device shows series there.
    pub selected_devices: [Option<crate::dashboard::DeviceRef>; 2],
    /// Whether the alerts and the explanations are installed: their pages
    /// have a tab only then.
    pub alerts: bool,
    pub explanations: bool,
    /// The process the Terminate sheet is about: the selected one's name
    /// and PID, or that none is selected.
    pub terminate_target: String,
    /// The Terminate sheet's one body line: what Prepare does.
    pub terminate_note: String,
    /// The Terminate sheet's secondary line while a prepared request waits:
    /// how long Confirm stays open and what it sends.
    pub terminate_deadline: String,
    /// The rows of the Customize Layout sheet's lists, every section's in
    /// its layout's order: the item's name, whether it is shown, and a
    /// meter's style.
    pub customize: Vec<(crate::chrome::Item, [String; 3])>,
    /// What the toolbar, the menus and the sheets read from the view; the
    /// window fills in its own part (the Customize Layout sheet's list and
    /// selection, and what the view-name sheet's Save does).
    pub commands: crate::chrome::Model,
    /// The filter bar's status line: what the search says, or nothing while
    /// nothing is searched.
    pub filter_bar_status: String,
    /// The selected process's instance: which history its values follow.
    pub inspected: Option<crate::source::ProcessKey>,
    /// The selected process for the inspector's head and rows; `None` with
    /// no process selected.
    pub inspector: Option<ProcessSummary>,
    /// The selected process's tag state for the Tags row and the Tag button:
    /// `None` with nothing selected.
    pub tagged: Option<bool>,
    /// Whether any process is tagged: the table shows its Tag column then.
    pub any_tagged: bool,
    /// The newest value of the selected process's two history series.
    pub history_values: [String; 2],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_fixed_explanation_is_help_text_not_a_visible_line() {
        for panel in Panel::ALL {
            assert!(card_description(panel).chars().count() > MAX_VISIBLE_TEXT_CHARS);
            assert!(about_label(panel).chars().count() <= MAX_VISIBLE_TEXT_CHARS);
        }
    }

    #[test]
    fn a_figure_that_cannot_be_stated_is_a_word_and_never_a_zero_bar() {
        for figure in [cpu_figure(None), memory_figure(None), swap_figure(None)] {
            assert_eq!(figure.fraction, None);
            assert!(figure.text.ends_with("not sampled"), "{}", figure.text);
        }
        let none = SystemSample::not_provided();
        assert_eq!(cpu_figure(Some(&none)).text, "CPU not provided");
        assert_eq!(load_text(Some(&none)), "Load not provided");
        assert_eq!(uptime_text(Some(&none)), "Uptime not provided");
        let mut no_swap = SystemSample::not_provided();
        no_swap.swap = Ok(SwapFigures { total: 0, free: 0 });
        let swap = swap_figure(Some(&no_swap));
        assert_eq!((swap.text.as_str(), swap.fraction), ("Swap none", None));
    }
}
