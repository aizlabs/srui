//! The native host dashboard and the sampled process-history drill-down
//! (PX-073-G01; dashboard.md §§4–8; metrics-profile.md §§5, 8, 9; D1 §§6–8,
//! 11.1, 12, 18, 22, 25–26).
//!
//! * **Composition, not a second subsystem.** The four core panels (CPU,
//!   memory and swap, disk, network) are built from what srtop already
//!   publishes: the PX-070 meters and the PX-054 memory detail are the
//!   compact CPU and memory presentation, the PX-055 and PX-056 sections are
//!   the compact disk and network presentation, and the expanded presentation
//!   adds one `io.github.aizlabs.srui.metrics/1` `SeriesGraph` per panel
//!   (PX-071/PX-072) with its Standard Widget fallback `Table`. Samples come
//!   from the one refresh loop's scan ([`crate::summary::Sample`]): no second
//!   sampler, timer for collection, or transport. The drill-down shows the
//!   PX-090 [`History`] of the inspector's target through two more graphs;
//!   the history keeps no host summary while the dashboard is installed, so
//!   the host CPU and memory series are kept once, here (PX-090 hand-off (b)).
//! * **Layout (PX-073-G16, window-chrome.md §4).** Under the shell's column,
//!   from the top: the meter line, the graph band (one card per shown panel:
//!   its name, current figures, graph and an info button), the `Tabs` pages
//!   Processes, Disks and Network (each a `Split` of its table and its
//!   inspector) and the status bar; [`crate::window`] names the nodes. The
//!   dividers, window size and graph geometry are the client's (§22.5):
//!   nothing about them is sent, stored or read, so resizing cannot change
//!   sample traffic. The structure is created once ([`install`]); a sample is
//!   scalar `SET_PROPERTY`s and series appends only; showing or hiding the
//!   graphs is one `visibility` set on the band; a layout change is one
//!   transaction of moves, visibility and label sets.
//! * **Never zero.** Every read a collector could not state is a gap with its
//!   reason (warming up, unavailable, denied, not provided, none configured,
//!   collector error, stale, paused), in the graph, its fallback rows and the
//!   panel summary, never a 0. A rate series starts a new baseline after a
//!   pause (fixture 04). Staleness is the profile's (no successful read for
//!   three intervals), marked by the refresh loop's own deadline timer
//!   ([`Dashboard::stale_due`]) and, failing that, by the next read.
//! * **Bounds.** At most [`MAX_EXPANDED_DEVICES`] disks or interfaces per panel
//!   show their own series (two each) in their page's inspector graph, so no
//!   graph ever passes the profile's 18 series; at most 900 samples and 15
//!   minutes per series and 60 fallback rows per series (the profile's,
//!   enforced by the SDK); every summary is at most
//!   [`MAX_PANEL_SUMMARY_BYTES`]; eight graphs per session ([`GRAPHS`]) of
//!   the profile's sixteen. A device that disappears releases its series.
//! * **Authority.** Nothing here is an action target or reads an event's
//!   arguments: a panel layout button names only its action, fixed when its
//!   handler is installed, and the drill-down binds to the inspector's
//!   server-resolved `ProcessKey`. Host disk and network figures never name a
//!   process.
//! * **Configuration (PX-073-G03, as PX-073-G16 left it).** Per panel
//!   Show/Hide, Move earlier and Move later, and Restore default panels.
//!   Every control and every saved-view apply goes through one path,
//!   [`Dashboard::set_layout`]: one transaction of `MOVE_NODE`s into the
//!   graph band and a collapsed container ([`PANELS_HIDDEN`]), visibility,
//!   label and enablement sets and series added or removed, never a node
//!   created or deleted after the shell. A control that would change
//!   nothing is published disabled, so event validation refuses it. The
//!   per-panel Compact/Expanded buttons and the per-device Show series
//!   buttons are gone (window-chrome.md decision D3): every shown card
//!   records its history, and the device selected in the Disks or Network
//!   table shows its own series in that page's inspector, named by its
//!   series key and shown again only when a sample lists that same instance
//!   ([`crate::panel_layout`]).
use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use srui_sdk::metrics::{
    format_clock, format_value, props, series_cell, AxisSpec, GapReason, GraphIds, GraphSpec,
    MetricsNamespace, MetricsProfile, MetricsTxn, Reading, SampleKind, SeriesAxis, SeriesGraph,
    SeriesId, SeriesSpec, Unit, MAX_ABS_VALUE, MAX_FALLBACK_SAMPLES, MAX_LABEL_BYTES,
    MAX_SAMPLES_PER_SERIES, MAX_SERIES_LABEL_BYTES, MAX_SERIES_PER_GRAPH, MAX_SUBJECT_LABEL_BYTES,
    MAX_SUMMARY_BYTES, MAX_WINDOW_MS, STALE_AFTER_INTERVALS,
};
use srui_sdk::{
    Column, EnumToken, Icon, ItemId, ModelId, ModelItem, NodeId, Operation, PropertyRef,
    SelectionMode, SpacingRole, SplitAxis, Tabs, TextRole, Toggle, TypeRef, UiTransaction, Value,
    Visibility,
};
use srui_semantic_tree::{SemanticStore, StoreError};
use srui_sessiond::{Session, SessionError};

use crate::chrome::{self, Item, Section, Sheet};
use crate::disks::DeviceKey;
use crate::history::{History, ProcessSeries, RecordedState, MAX_RECORDINGS};
use crate::network::{Identity, InterfaceKey};
use crate::panel_layout::{device_slot, PanelAction, PanelLayout};
use crate::source::{
    DiskFigure, DiskRate, NetFigure, NetRate, ProcessKey, SwapFigures, SystemSample,
};
use crate::window::{self, Chrome, Page};

// Node IDs 150–155 (PX-073-G01's `Split`, its two panes, their columns and the
// two panel groups), 182 (the process pane's column), each panel's third
// node (its Compact/Expanded button) and 202–203 (the device panels' Show
// series buttons) belonged to the two-pane layout. PX-073-G16 creates none
// of them and never reuses their IDs (§6.2).
/// The first panel's first node; each panel takes [`NODES_PER_PANEL`].
const PANEL_BASE: u64 = 156;
/// A panel's card column, name, (retired) presentation button, body, graph
/// and fallback table.
pub const NODES_PER_PANEL: u64 = 6;
/// The inspector's CPU history graph (the first of its two; the second is
/// [`window::DRILL_RESIDENT_GRAPH`]).
pub const DRILL_GRAPH: NodeId = NodeId::new(180);
/// The CPU history graph's fallback table.
pub const DRILL_FALLBACK: NodeId = NodeId::new(181);
/// Every node the dashboard adds to the shell (PX-073-G16): 20 of the four
/// cards, 2 of the CPU history graph, 19 panel layout controls and the
/// collapsed container (all in 156–201), [`window::NODE_COUNT`] of
/// [`crate::window`] (230–330) and [`chrome::NODE_COUNT`] of
/// [`crate::chrome`] (332 on): the toolbar, the menus and the sheets.
/// `the_dashboard_adds_exactly_its_node_count` measures it on the store.
pub const NODE_COUNT: usize = 20
    + 2
    + 19
    + window::NODE_COUNT
    + chrome::NODE_COUNT
    + window::VISUAL_NODE_COUNT
    + crate::recorded::NODE_COUNT;
/// The panel layout controls (PX-073-G03): a `Column` of one `Row` per panel
/// (its Show/Hide, Move earlier and Move later buttons), in panel order,
/// then Restore default panels. Not shown since PX-073-G14
/// ([`window::PARKED`]): the View menu's Graphs items and the Customize
/// Layout sheet take their state and call their handler.
pub const PANEL_LAYOUT: NodeId = NodeId::new(183);
/// The first panel's controls `Row`; each panel has one ([`Panel::controls`]).
const PANEL_CONTROL_ROW_BASE: u64 = 184;
/// The first panel's Show/Hide button; each panel has three.
const PANEL_CONTROL_BUTTON_BASE: u64 = 188;
pub const PANEL_VISIBILITY_CPU: NodeId = Panel::Cpu.controls().visibility;
pub const PANEL_EARLIER_CPU: NodeId = Panel::Cpu.controls().earlier;
pub const PANEL_LATER_CPU: NodeId = Panel::Cpu.controls().later;
pub const PANEL_VISIBILITY_MEMORY: NodeId = Panel::Memory.controls().visibility;
pub const PANEL_EARLIER_MEMORY: NodeId = Panel::Memory.controls().earlier;
pub const PANEL_LATER_MEMORY: NodeId = Panel::Memory.controls().later;
pub const PANEL_VISIBILITY_DISK: NodeId = Panel::Disk.controls().visibility;
pub const PANEL_EARLIER_DISK: NodeId = Panel::Disk.controls().earlier;
pub const PANEL_LATER_DISK: NodeId = Panel::Disk.controls().later;
pub const PANEL_VISIBILITY_NETWORK: NodeId = Panel::Network.controls().visibility;
pub const PANEL_EARLIER_NETWORK: NodeId = Panel::Network.controls().earlier;
pub const PANEL_LATER_NETWORK: NodeId = Panel::Network.controls().later;
/// Restore default panels.
pub const PANELS_RESTORE: NodeId = NodeId::new(200);
/// The collapsed container hidden panels are moved into (the PX-070
/// `METER_HIDDEN` pattern): no node is created or deleted to hide one.
pub const PANELS_HIDDEN: NodeId = NodeId::new(201);
const _: () = assert!(
    PANEL_BASE + 4 * NODES_PER_PANEL == DRILL_GRAPH.get()
        && PANEL_LAYOUT.get() == DRILL_FALLBACK.get() + 2
        && PANEL_CONTROL_ROW_BASE == PANEL_LAYOUT.get() + 1
        && PANEL_CONTROL_BUTTON_BASE == PANEL_CONTROL_ROW_BASE + 4
        && PANELS_RESTORE.get() == PANEL_CONTROL_BUTTON_BASE + 12
        && PANEL_BASE > crate::INSPECTOR_HISTORY.get()
        && PANELS_HIDDEN.get() < crate::history_view::HISTORY_VIEW.get()
);

/// Whether `node` is one the dashboard creates ([`NODE_COUNT`] of them): a
/// card's, the CPU history graph's, a panel layout control's, or one of
/// [`crate::window`]'s.
pub fn is_dashboard_node(node: NodeId) -> bool {
    let id = node.get();
    let retired_toggle =
        (PANEL_BASE..DRILL_GRAPH.get()).contains(&id) && (id - PANEL_BASE) % NODES_PER_PANEL == 2;
    ((PANEL_BASE..=DRILL_FALLBACK.get()).contains(&id) && !retired_toggle)
        || (PANEL_LAYOUT.get()..=PANELS_HIDDEN.get()).contains(&id)
        || (window::FIRST_NODE.get()..=window::LAST_NODE.get()).contains(&id)
        || chrome::NODES.contains(&node)
        || crate::recorded::is_node(node)
        || (window::FIRST_VISUAL_NODE.get()..=window::LAST_VISUAL_NODE.get()).contains(&id)
}

/// Every panel layout button and the action it takes (PX-073-G03): each
/// `ACTIVATE` handler is bound to its action when it is installed
/// ([`crate::install_dashboard`]), and each button's label and enablement
/// follow the layout the server holds.
pub const PANEL_BUTTONS: [(NodeId, PanelAction); 13] = [
    (PANEL_VISIBILITY_CPU, PanelAction::Visibility(Panel::Cpu)),
    (PANEL_EARLIER_CPU, PanelAction::Earlier(Panel::Cpu)),
    (PANEL_LATER_CPU, PanelAction::Later(Panel::Cpu)),
    (
        PANEL_VISIBILITY_MEMORY,
        PanelAction::Visibility(Panel::Memory),
    ),
    (PANEL_EARLIER_MEMORY, PanelAction::Earlier(Panel::Memory)),
    (PANEL_LATER_MEMORY, PanelAction::Later(Panel::Memory)),
    (PANEL_VISIBILITY_DISK, PanelAction::Visibility(Panel::Disk)),
    (PANEL_EARLIER_DISK, PanelAction::Earlier(Panel::Disk)),
    (PANEL_LATER_DISK, PanelAction::Later(Panel::Disk)),
    (
        PANEL_VISIBILITY_NETWORK,
        PanelAction::Visibility(Panel::Network),
    ),
    (PANEL_EARLIER_NETWORK, PanelAction::Earlier(Panel::Network)),
    (PANEL_LATER_NETWORK, PanelAction::Later(Panel::Network)),
    (PANELS_RESTORE, PanelAction::RestoreDefaults),
];

/// The first model the dashboard's graphs use; each graph takes
/// [`MODELS_PER_GRAPH`] (its `SeriesSet`, 18 slots and fallback model).
pub const FIRST_MODEL: u64 = 16;
/// Models per graph.
pub const MODELS_PER_GRAPH: u64 = 20;
/// Graphs this dashboard creates in a session, of the profile's sixteen:
/// the four cards, the inspector's CPU and resident-memory history, the
/// Disks and Network inspectors' activity, and two for each place of the
/// Recorded page (PX-073-G20): all sixteen. None is ever removed, and a place
/// keeps its two for every recording that is ever in it.
pub const GRAPHS: u64 = 16;
/// The graph slots (each [`MODELS_PER_GRAPH`] models from [`FIRST_MODEL`])
/// after the four cards'.
const DRILL_SLOT: u64 = 4;
const DRILL_RESIDENT_SLOT: u64 = 5;
const DEVICE_SLOT_BASE: u64 = 6;
/// The first place's CPU graph; its resident-memory graph is the next one.
const RECORDED_SLOT_BASE: u64 = 8;
const _: () = assert!(
    RECORDED_SLOT_BASE + 2 * MAX_RECORDINGS as u64 == GRAPHS
        && GRAPHS <= srui_sdk::metrics::MAX_GRAPHS_PER_SESSION as u64
);

/// The most disks or interfaces a saved panel layout may name per panel
/// (the settings format's bound, PX-073-G03). The window shows one at a
/// time: the device selected in its page's table, in that page's inspector
/// ([`PanelLayout::as_shown`]).
pub const MAX_EXPANDED_DEVICES: usize = 8;
const _: () = assert!(2 + 2 * MAX_EXPANDED_DEVICES <= MAX_SERIES_PER_GRAPH);
/// The longest panel summary (`value_description`): the panel's aggregate
/// figures, sample time, interval and window. Bounded below the profile's
/// 512 so the summaries' share of the steady-state traffic is a constant
/// (dashboard.md §7, issue #128).
pub const MAX_PANEL_SUMMARY_BYTES: usize = 192;
/// What the dashboard's nodes and its host graphs (every series, sample
/// and fallback row at its bound) are charged in every catch-up snapshot
/// (dashboard.md §7): 1,152 KiB.
/// The device tables are the disk and network sections' own, charged their
/// own reserves ([`crate::disks::DISKS_RESERVE_BYTES`],
/// [`crate::network::NETWORK_RESERVE_BYTES`]). Measured on the protocol's
/// encoder by `the_dashboard_reserves_cover_the_widest_dashboard`.
pub const DASHBOARD_RESERVE_BYTES: usize = 1_179_648;
/// What the process history's graphs are charged in every catch-up
/// snapshot: the specification's allowance for four process histories of
/// four series (dashboard.md §7), 448 KiB, above the two graphs of one
/// series each published today.
pub const HISTORY_RESERVE_BYTES: usize = 458_752;
/// The narrowest a card asks to be, in points: a layout hint (§10). Four
/// cards and their spacing fit a 760-point window.
const CARD_MIN_WIDTH: f64 = 150.0;
/// The width each card asks for, in points: a layout hint (§10), and the
/// basis the cards share their line by. It is the room a usual headline
/// needs, and a constant: a card sized by its words would change its width,
/// and with it its neighbours' places, with every sample.
const fn card_width(panel: Panel) -> f64 {
    match panel {
        Panel::Cpu => 170.0,
        Panel::Memory => 200.0,
        Panel::Disk | Panel::Network => CARD_MIN_WIDTH,
    }
}
/// The greatest width of the Find field, in points: a layout hint (§10).
const FIND_FIELD_WIDTH: f64 = 200.0;
/// The most the filter bar's fields are wide, in points: a PID, an account
/// name or UID, and a list of PIDs (each fits its placeholder).
pub const FILTER_PID_WIDTH: f64 = 96.0;
pub const FILTER_OWNER_WIDTH: f64 = 170.0;
pub const FILTER_PID_SET_WIDTH: f64 = 250.0;
/// The window's first content size, in points: a hint (§10) a client caps to
/// its screen; the user's own frame, once there is one, wins.
const WINDOW_WIDTH: f64 = 1280.0;
const WINDOW_HEIGHT: f64 = 800.0;
/// The width of the inspector's label column, in points: a layout hint.
const FIELD_LABEL_WIDTH: f64 = 64.0;
/// The same of the Disks and Network inspectors, whose labels are two words
/// (`Written total`, `Received total`): in the process inspector's column
/// they broke onto two lines (PX-073-G15, second round).
const DEVICE_FIELD_LABEL_WIDTH: f64 = 88.0;
/// The step between the window's regions (meter line, graph band, pages,
/// status bar): a role, never points (PX-073-G15, second round).
const REGION_SPACING: SpacingRole = SpacingRole::Normal;
/// The step between two meters of the meter line, and the step between a
/// meter's label, value and bar: the first is clearly the larger.
const METER_SPACING: SpacingRole = SpacingRole::Relaxed;
const METER_INNER_SPACING: SpacingRole = SpacingRole::Tight;
/// How a page's first row is aligned for a client to draw it on the tab
/// strip's line: at its trailing edge.
const STRIP_ROW_ALIGNMENT: srui_sdk::HorizontalAlignment = srui_sdk::HorizontalAlignment::Trailing;
/// The role of an About sheet's first line, its title.
const ABOUT_TITLE_ROLE: TextRole = TextRole::Heading;
/// The least width an inspector keeps, in points: a layout hint (§10) the
/// `Split` holds its pane to. The divider is the client's.
const INSPECTOR_MIN_WIDTH: f64 = 240.0;
/// A table's `grow` beside its inspector's 1: the table takes four fifths
/// of the page (the inspector about 340 points of a 1728-point window).
const TABLE_SHARE: f64 = 4.0;
/// The height a page's table keeps, at least, in points: a layout hint
/// (§10) for a header of up to 28 points and ten of the generic client's
/// compact 22-point rows (PX-073-G15), and the 2-point bezel.
const PROCESS_TABLE_MIN_HEIGHT: f64 = 28.0 + 10.0 * 22.0 + 2.0;
/// The rows a graph's Standard Widget fallback table keeps in view, at
/// least, for a client without the metrics profile (PX-073-G08): enough to
/// read a busy/idle phase. Checklist run 1 found three.
pub const FALLBACK_TABLE_MIN_ROWS: u32 = 8;
/// The height, in points, that keeps [`FALLBACK_TABLE_MIN_ROWS`] rows in view:
/// a header of up to 28 points and rows of up to 26 (the AppKit table's
/// default 24-point row and its 2-point spacing), plus the 2-point bezel. A
/// layout hint on the fallback `Table` (§10); a client with the profile
/// suppresses the fallback and never lays it out.
pub const FALLBACK_TABLE_MIN_HEIGHT: f64 = 28.0 + FALLBACK_TABLE_MIN_ROWS as f64 * 26.0 + 2.0;
/// The height each fallback table of the Recorded page keeps, in points: a
/// header and two rows. It stands in for the graph of a row, and the rows
/// scroll.
const RECORDED_FALLBACK_MIN_HEIGHT: f64 = 28.0 + 2.0 * 26.0 + 2.0;
/// The time zone of the fallback tables' Time cells and the panels' own
/// sentences (`last read 08:00:01 UTC`): the server writes every time in
/// UTC, and the fallback's label says so, since its 8-byte Time cell cannot
/// (metrics-profile.md §8.2 F3; PX-073-G08).
pub const FALLBACK_TIME_ZONE_NOTE: &str = "times in UTC";
/// The host panels' window: the profile's 15 minutes.
pub const HOST_WINDOW_MS: u64 = MAX_WINDOW_MS;

/// One of the four core panels, in default order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Panel {
    Cpu,
    Memory,
    Disk,
    Network,
}

/// Whether a panel's graph records its series. Since PX-073-G16 every card
/// is [`Presentation::Expanded`]: the Compact/Expanded control is gone
/// (window-chrome.md decision D3), a settings file that says `compact` is
/// shown expanded ([`PanelLayout::as_shown`]), and `Compact` remains only as
/// the state a graph is created in and as that file's word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Presentation {
    /// No series: the graph records nothing.
    Compact,
    /// The panel's aggregate series are recorded and shown.
    Expanded,
}

/// The nodes and models of one panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelIds {
    pub column: NodeId,
    pub heading: NodeId,
    pub body: NodeId,
    pub graph: NodeId,
    pub fallback: NodeId,
    pub first_model: u64,
}

impl Panel {
    pub const ALL: [Self; 4] = [Self::Cpu, Self::Memory, Self::Disk, Self::Network];

    pub const fn index(self) -> usize {
        self as usize
    }

    /// The panel's heading.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory and swap",
            Self::Disk => "Disk",
            Self::Network => "Network",
        }
    }

    pub const fn ids(self) -> PanelIds {
        let base = PANEL_BASE + self.index() as u64 * NODES_PER_PANEL;
        PanelIds {
            column: NodeId::new(base),
            heading: NodeId::new(base + 1),
            body: NodeId::new(base + 3),
            graph: NodeId::new(base + 4),
            fallback: NodeId::new(base + 5),
            first_model: FIRST_MODEL + self.index() as u64 * MODELS_PER_GRAPH,
        }
    }

    /// The default layout (window-chrome.md §4): every card records its
    /// history; no device selected.
    pub const fn default_presentation(self) -> Presentation {
        Presentation::Expanded
    }

    fn graph_label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU history",
            Self::Memory => "Memory and swap history",
            Self::Disk => "Disk history",
            Self::Network => "Network history",
        }
    }

    fn axis(self) -> AxisSpec {
        match self {
            Self::Cpu => AxisSpec::share(Unit::Percent, 100.0),
            Self::Memory => AxisSpec::zero_based(Unit::Bytes),
            Self::Disk | Self::Network => AxisSpec::zero_based(Unit::BytesPerSecond),
        }
    }

    /// What the panel's aggregate series are, in legend order.
    const fn aggregates(self) -> &'static [Aggregate] {
        match self {
            Self::Cpu => &[Aggregate::CpuBusy],
            Self::Memory => &[Aggregate::MemoryUsed, Aggregate::SwapUsed],
            Self::Disk => &[Aggregate::DiskRead, Aggregate::DiskWrite],
            Self::Network => &[Aggregate::NetReceive, Aggregate::NetTransmit],
        }
    }

    /// The PX-055 disk section and the PX-056 network section: the column
    /// of the three explanation lines that were visible paragraphs, which
    /// the panel's About dialog now holds (window-chrome.md §6.3). Their
    /// device tables are the Disks and Network pages'.
    const fn section(self) -> Option<NodeId> {
        match self {
            Self::Disk => Some(crate::disks::DISKS),
            Self::Network => Some(crate::network::NETWORK),
            Self::Cpu | Self::Memory => None,
        }
    }

    /// The panel's key in a settings file (PX-073-G03).
    pub const fn key(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Disk => "disk",
            Self::Network => "network",
        }
    }

    /// The panel a settings key names.
    pub fn of_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|panel| panel.key() == key)
    }

    /// The panel's layout controls (PX-073-G03).
    pub const fn controls(self) -> PanelControlIds {
        let button = PANEL_CONTROL_BUTTON_BASE + 3 * self.index() as u64;
        PanelControlIds {
            row: NodeId::new(PANEL_CONTROL_ROW_BASE + self.index() as u64),
            visibility: NodeId::new(button),
            earlier: NodeId::new(button + 1),
            later: NodeId::new(button + 2),
        }
    }
}

/// A panel's layout controls (PX-073-G03): its `Row` in [`PANEL_LAYOUT`] and
/// its Show/Hide, Move earlier and Move later buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelControlIds {
    pub row: NodeId,
    pub visibility: NodeId,
    pub earlier: NodeId,
    pub later: NodeId,
}

/// Where a saved device's series key stands in one sample (PX-073-G03).
enum Lookup {
    /// Listed: the device and its current name.
    Listed(DeviceRef, String),
    /// The listing failed or is incomplete: it may still be there.
    Unread,
    /// A complete listing does not hold that instance.
    Gone,
}

/// The device of `panel` whose series key is `key` in `system`.
fn lookup(panel: Panel, key: &str, system: &SystemSample) -> Lookup {
    let matches = |device: &DeviceRef| device.subject_key().as_deref() == Some(key);
    let (found, complete) = match panel {
        Panel::Disk => match &system.disks {
            Err(_) => return Lookup::Unread,
            Ok(activity) => (
                activity
                    .devices
                    .iter()
                    .map(|device| {
                        (
                            DeviceRef::Disk(crate::disks::device_key(device)),
                            device.counters.name.clone(),
                        )
                    })
                    .find(|(device, _)| matches(device)),
                activity.complete(),
            ),
        },
        Panel::Network => match &system.network {
            Err(_) => return Lookup::Unread,
            Ok(activity) => (
                activity
                    .interfaces
                    .iter()
                    .map(|interface| {
                        (
                            DeviceRef::Interface(crate::network::interface_key(interface)),
                            interface.counters.name.clone(),
                        )
                    })
                    .find(|(device, _)| matches(device)),
                activity.complete(),
            ),
        },
        Panel::Cpu | Panel::Memory => return Lookup::Gone,
    };
    match found {
        Some((device, name)) => Lookup::Listed(device, name),
        None if complete => Lookup::Gone,
        None => Lookup::Unread,
    }
}

/// A panel's host-wide series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Aggregate {
    CpuBusy,
    MemoryUsed,
    SwapUsed,
    DiskRead,
    DiskWrite,
    NetReceive,
    NetTransmit,
}

impl Aggregate {
    fn key(self) -> &'static str {
        match self {
            Self::CpuBusy => "host/cpu/busy",
            Self::MemoryUsed => "host/memory/used",
            Self::SwapUsed => "host/swap/used",
            Self::DiskRead => "host/disk/read",
            Self::DiskWrite => "host/disk/write",
            Self::NetReceive => "host/net/receive",
            Self::NetTransmit => "host/net/transmit",
        }
    }

    /// The series label, also its fallback rows' Series cell.
    pub fn label(self) -> &'static str {
        match self {
            Self::CpuBusy => "CPU busy",
            Self::MemoryUsed => "Used",
            Self::SwapUsed => "Swap",
            // One word: a card's graph names each series beside its figure
            // (PX-073-G15), and the card says Disk or Network.
            Self::DiskRead => "Read",
            Self::DiskWrite => "Written",
            Self::NetReceive => "In",
            Self::NetTransmit => "Out",
        }
    }

    fn unit(self) -> Unit {
        match self {
            Self::CpuBusy => Unit::Percent,
            Self::MemoryUsed | Self::SwapUsed => Unit::Bytes,
            _ => Unit::BytesPerSecond,
        }
    }

    /// A rate or share between two reads, which a pause re-baselines.
    fn is_rate(self) -> bool {
        !matches!(self, Self::MemoryUsed | Self::SwapUsed)
    }

    fn subject(self) -> (&'static str, &'static str) {
        match self {
            Self::CpuBusy | Self::MemoryUsed | Self::SwapUsed => ("host", "host"),
            Self::DiskRead | Self::DiskWrite => ("host/disks", "host, physical disks"),
            Self::NetReceive | Self::NetTransmit => {
                ("host/interfaces", "host, non-loopback hardware interfaces")
            }
        }
    }

    fn denominator(self) -> Option<&'static str> {
        match self {
            Self::CpuBusy => Some("of all logical CPUs"),
            Self::MemoryUsed => Some("of total memory"),
            Self::SwapUsed => Some("of total swap"),
            _ => None,
        }
    }

    /// This aggregate's reading in one scan's system figures.
    pub fn reading(self, system: &SystemSample) -> Reading {
        match self {
            Self::CpuBusy => crate::history::host_readings(system)[0],
            Self::MemoryUsed => crate::history::host_readings(system)[1],
            Self::SwapUsed => swap_reading(&system.swap),
            Self::DiskRead | Self::DiskWrite => disk_total(&system.disks, self == Self::DiskRead),
            Self::NetReceive | Self::NetTransmit => {
                net_total(&system.network, self == Self::NetReceive)
            }
        }
    }
}

/// A disk or an interface whose own series a panel shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DeviceRef {
    Disk(DeviceKey),
    Interface(InterfaceKey),
}

impl DeviceRef {
    fn panel(&self) -> Panel {
        match self {
            Self::Disk(_) => Panel::Disk,
            Self::Interface(_) => Panel::Network,
        }
    }

    /// The device's name as its row shows it.
    pub fn name(&self) -> &str {
        match self {
            Self::Disk(key) => &key.name,
            Self::Interface(key) => &key.name,
        }
    }

    /// The stable subject key (metrics-profile.md §5.6): the device's
    /// `major:minor` and sequence number, or the interface's index and sysfs
    /// instance; never a name alone. `None` for an interface known by name
    /// only, which cannot be told apart from a later one of the same name.
    pub fn series_key(&self) -> Option<String> {
        self.subject_key()
    }

    fn subject_key(&self) -> Option<String> {
        match self {
            Self::Disk(key) => Some(match key.diskseq {
                Some(seq) => format!("disk:{}:{}:{seq}", key.major, key.minor),
                None => format!("disk:{}:{}", key.major, key.minor),
            }),
            Self::Interface(key) => match key.identity {
                Identity::Indexed {
                    ifindex,
                    instance: Some(instance),
                } => Some(format!("net:if{ifindex}:{instance}")),
                Identity::Indexed {
                    ifindex,
                    instance: None,
                } => Some(format!("net:if{ifindex}")),
                Identity::Named(_) => None,
            },
        }
    }

    /// The two directions as a series key ends with them.
    fn direction_words(&self) -> [&'static str; 2] {
        match self {
            Self::Disk(_) => ["read", "write"],
            Self::Interface(_) => ["rx", "tx"],
        }
    }

    /// The two directions as a series is labelled: the words of the Disk
    /// and the Network card, so the inspector graph's own key names each
    /// series beside its figure (PX-073-G15, second round). The device is
    /// the inspector's title and the series' subject.
    fn label_words(&self) -> [&'static str; 2] {
        match self {
            Self::Disk(_) => [Aggregate::DiskRead.label(), Aggregate::DiskWrite.label()],
            Self::Interface(_) => [
                Aggregate::NetReceive.label(),
                Aggregate::NetTransmit.label(),
            ],
        }
    }

    /// This device's current name and its two rates in `system`, or `None`
    /// when the sample no longer lists this device instance.
    fn readings(&self, system: &SystemSample) -> Option<(String, [Reading; 2])> {
        match self.read(system) {
            DeviceRead::Read(name, readings) => Some((name, readings)),
            DeviceRead::Unread(_) | DeviceRead::Gone => None,
        }
    }

    /// What `system` says of this device: its name and rates, why it could
    /// not say (the listing failed, or stopped before every device was read:
    /// the reason the panel's aggregate gives), or that a complete listing no
    /// longer holds this instance. Only the last releases its series; a
    /// failed listing is a gap and the next good one continues the history
    /// (Codex review of PR #139).
    fn read(&self, system: &SystemSample) -> DeviceRead {
        match self {
            Self::Disk(key) => {
                let activity = match &system.disks {
                    Ok(activity) => activity,
                    Err(gap) => return DeviceRead::Unread(crate::history::figure_gap(gap.gap)),
                };
                let Some(device) = activity
                    .devices
                    .iter()
                    .find(|device| &crate::disks::device_key(device) == key)
                else {
                    return if activity.complete() {
                        DeviceRead::Gone
                    } else {
                        DeviceRead::Unread(GapReason::Unavailable)
                    };
                };
                let readings = match device.rate {
                    DiskRate::Measured(interval) => [
                        rate(
                            interval.sectors_read,
                            crate::diskio::SECTOR_BYTES.into(),
                            interval.elapsed,
                        ),
                        rate(
                            interval.sectors_written,
                            crate::diskio::SECTOR_BYTES.into(),
                            interval.elapsed,
                        ),
                    ],
                    DiskRate::WarmingUp(_) => [Reading::Gap(GapReason::WarmingUp); 2],
                };
                DeviceRead::Read(device.counters.name.clone(), readings)
            }
            Self::Interface(key) => {
                let activity = match &system.network {
                    Ok(activity) => activity,
                    Err(gap) => return DeviceRead::Unread(crate::history::figure_gap(gap.gap)),
                };
                let Some(interface) = activity
                    .interfaces
                    .iter()
                    .find(|interface| &crate::network::interface_key(interface) == key)
                else {
                    return if activity.complete() {
                        DeviceRead::Gone
                    } else {
                        DeviceRead::Unread(GapReason::Unavailable)
                    };
                };
                let readings = match &interface.rate {
                    NetRate::Measured { interval, .. } => [
                        rate(interval.rx_bytes, 1, interval.elapsed),
                        rate(interval.tx_bytes, 1, interval.elapsed),
                    ],
                    NetRate::WarmingUp(_) => [Reading::Gap(GapReason::WarmingUp); 2],
                };
                DeviceRead::Read(interface.counters.name.clone(), readings)
            }
        }
    }
}

/// What one sample says of a shown device ([`DeviceRef::read`]).
#[derive(Debug, Clone, PartialEq)]
enum DeviceRead {
    /// Listed: its current name and its two rates.
    Read(String, [Reading; 2]),
    /// The listing failed or is incomplete: a gap with this reason.
    Unread(GapReason),
    /// A complete listing no longer holds this device instance.
    Gone,
}

/// Why a device's series was not shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceRefusal {
    /// The panel is compact: expand it first.
    PanelCompact,
    /// The panel is hidden: show it first (PX-073-G03).
    PanelHidden,
    /// [`MAX_EXPANDED_DEVICES`] devices already show series in this panel.
    Limit,
    /// The latest sample does not list this device instance.
    NotListed,
    /// The device already shows its series.
    AlreadyShown,
    /// An interface known by name only has no stable identity to bind a
    /// series to.
    NoStableIdentity,
}

/// Where a series' readings come from.
#[derive(Debug, Clone, PartialEq)]
enum Source {
    Aggregate(Aggregate),
    /// A device's first (read, receive) or second (write, transmit) rate.
    Device(DeviceRef, usize),
}

impl Source {
    fn is_rate(&self) -> bool {
        match self {
            Self::Aggregate(aggregate) => aggregate.is_rate(),
            Self::Device(..) => true,
        }
    }
}

/// What the dashboard remembers of one published series: its identity and
/// spec, and the newest item and successful read it wrote. Metadata only:
/// the samples live in the store's models (PX-072).
#[derive(Debug, Clone)]
struct Tracked {
    id: SeriesId,
    source: Source,
    spec: SeriesSpec,
    last: Option<(u64, Reading)>,
    /// The newest successful read (see [`is_success`]), recorded or
    /// suppressed, or the first item while none succeeded: where the stale
    /// deadline counts from.
    last_success: Option<u64>,
    /// Whether a `stale` gap was written since that read: once per outage,
    /// as PX-090's history does, so a failure that persists is stale once
    /// and then keeps its own reason.
    stale_marked: bool,
    /// The offset of the newest read of this series, recorded or suppressed
    /// (a state that continues is still read at every sample): the time the
    /// panel summary states, so it never freezes while the panel is read.
    last_read: Option<u64>,
    /// The item a pause gap followed: the figure the window keeps while
    /// paused.
    before_pause: Option<Reading>,
}

/// Whether a read succeeded for staleness: it stated the figure (a sample),
/// a new baseline (`warming up`), or a definitive state of the source
/// (`none configured`, `not provided`), so the panel is current. A failed
/// read (`unavailable`, `denied`, `collector error`) is not, and three
/// intervals of them make the series `stale` (dashboard.md §5).
fn is_success(reading: Reading) -> bool {
    matches!(
        reading,
        Reading::Sample(_)
            | Reading::Gap(
                GapReason::WarmingUp | GapReason::NoneConfigured | GapReason::NotProvided
            )
    )
}

impl Tracked {
    fn new(id: SeriesId, source: Source, spec: SeriesSpec) -> Self {
        Self {
            id,
            source,
            spec,
            last: None,
            last_success: None,
            stale_marked: false,
            last_read: None,
            before_pause: None,
        }
    }

    /// The newest reading, whether or not a pause gap followed it.
    fn newest_reading(&self) -> Option<Reading> {
        match self.last {
            Some((_, Reading::Gap(GapReason::Paused))) => self.before_pause,
            last => last.map(|(_, reading)| reading),
        }
    }

    fn wrote(&mut self, offset: u64, reading: Reading) {
        if reading == Reading::Gap(GapReason::Paused) {
            self.before_pause = self.newest_reading();
        }
        if is_success(reading) {
            self.last_success = Some(offset);
            self.stale_marked = false;
        } else if reading == Reading::Gap(GapReason::Stale) {
            self.stale_marked = true;
        } else {
            self.last_success.get_or_insert(offset);
        }
        // A suppressed repeated gap keeps the item that began it.
        match self.last {
            Some((_, Reading::Gap(ongoing))) if reading == Reading::Gap(ongoing) => {}
            _ => self.last = Some((offset, reading)),
        }
    }

    /// The offset a read taken at `offset` is recorded at, or `None` when it
    /// cannot be (a read not after the last real read). A read in the
    /// millisecond of a gap the server wrote (a pause moved 1 ms after the
    /// sample it shares a millisecond with, or a stale gap at its deadline)
    /// goes 1 ms after that gap, so neither the gap nor the read is lost.
    fn read_offset(&self, offset: u64) -> Option<u64> {
        if self.last_read.is_some_and(|read| offset <= read) {
            return None;
        }
        match self.last {
            Some((last, _)) if offset > last => Some(offset),
            Some((last, Reading::Gap(GapReason::Paused | GapReason::Stale))) => Some(last + 1),
            Some(_) => None,
            None => Some(offset),
        }
    }

    /// Where a `stale` gap is due: three intervals after the last successful
    /// read, after the newest item, unless the ongoing item is already
    /// stale or paused.
    fn stale_deadline(&self) -> Option<u64> {
        let (last, ongoing) = self.last?;
        if self.stale_marked
            || matches!(ongoing, Reading::Gap(GapReason::Stale | GapReason::Paused))
        {
            return None;
        }
        let after = self.spec.interval_ms.saturating_mul(STALE_AFTER_INTERVALS);
        Some(self.last_success?.saturating_add(after).max(last + 1))
    }
}

/// Whether a pause holds the window's figures, by what the dashboard itself
/// published and not by what the sampler was last asked: a resumed scan that
/// reached no graph has replaced nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hold {
    Paused,
    /// Resumed at this offset, and no scan recorded since.
    Resuming(u64),
}

impl Hold {
    fn label(self) -> &'static str {
        match self {
            Self::Paused => "Paused",
            Self::Resuming(_) => "Resuming",
        }
    }
}

/// Whether the host figures the window states are current: the newest scan's
/// outcome for every figure at once, by the rule each series' own newest item
/// follows ([`Tracked`]). It answers for the figures no series records (the
/// load, a swap with no series, a device's totals).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Freshness {
    /// Why no figure is current (`stale`, or a failed scan); `None` while the
    /// newest scan was accepted.
    outage: Option<GapReason>,
    /// Whether a pause holds the figures. The person paused to read them, so
    /// they stay what they were, the word for an outage included; the status
    /// bar says so and dates them.
    hold: Option<Hold>,
    /// The offset of the newest accepted scan, and of the newest scan.
    last_good: Option<u64>,
    last_scan: u64,
    /// Whether `stale` was stated since that scan: once per outage, as a
    /// series is.
    stale_marked: bool,
    /// Whether that scan was the first after a pause: its rates span the
    /// pause, so every graph records them as `warming up`.
    rebaselined: bool,
}

impl Freshness {
    /// One scan at `offset`: accepted, or failed.
    fn scanned(&mut self, offset: u64, accepted: bool, rebaselined: bool) {
        if accepted {
            *self = Self {
                outage: None,
                hold: None,
                last_good: Some(offset),
                last_scan: offset,
                stale_marked: false,
                rebaselined,
            };
        } else {
            self.outage = Some(GapReason::CollectorError);
            self.hold = None;
            self.last_scan = offset;
        }
    }

    /// Where the figures go stale: three intervals after the newest
    /// accepted scan and after any scan since, as a series does
    /// ([`Tracked::stale_deadline`]), unless they are stale or held by a pause.
    fn stale_deadline(&self, interval_ms: u64) -> Option<u64> {
        if self.stale_marked {
            return None;
        }
        let after = interval_ms.saturating_mul(STALE_AFTER_INTERVALS);
        let deadline = self
            .last_good?
            .saturating_add(after)
            .max(self.last_scan + 1);
        Some(deadline.max(self.earliest_stale(interval_ms)?))
    }

    /// Before which offset nothing goes stale, graphs included, or `None`
    /// while nothing does: never while paused, and after a resume not before
    /// three intervals had room for a scan.
    fn earliest_stale(&self, interval_ms: u64) -> Option<u64> {
        match self.hold {
            None => Some(0),
            Some(Hold::Paused) => None,
            Some(Hold::Resuming(at)) => {
                Some(at.saturating_add(interval_ms.saturating_mul(STALE_AFTER_INTERVALS)))
            }
        }
    }

    /// Why a rate is not current: the outage, or the first scan after a
    /// pause.
    fn rate_gap(&self) -> Option<GapReason> {
        self.outage
            .or(self.rebaselined.then_some(GapReason::WarmingUp))
    }
}

#[derive(Debug, Clone)]
struct PanelState {
    panel: Panel,
    graph: SeriesGraph,
    presentation: Presentation,
    series: Vec<Tracked>,
    devices: Vec<DeviceRef>,
    summary: String,
    /// The Disks or the Network inspector's graph, which carries the series
    /// of this panel's devices ([`Source::Device`]); `None` for CPU and
    /// memory. The panel's own graph carries its aggregates only.
    device_graph: Option<SeriesGraph>,
    /// The device graph's summary (`value_description`) as published.
    device_summary: String,
    /// The Memory graph's axis top, in bytes, once a sample stated the
    /// host's totals ([`shape_memory_graph`]); `None` while the axis is the
    /// one the graph was created with.
    axis_top: Option<f64>,
    /// What the newest sample said of swap, for the Memory panel's summary
    /// while swap has no series.
    swap: Option<Reading>,
}

impl PanelState {
    /// The graph that carries `source`'s series.
    fn graph_of(&self, source: &Source) -> &SeriesGraph {
        match (source, &self.device_graph) {
            (Source::Device(..), Some(graph)) => graph,
            _ => &self.graph,
        }
    }
}

/// A process two graphs show, one series in each.
#[derive(Debug, Clone)]
struct Shown {
    key: ProcessKey,
    subject_label: String,
    /// The labels of its two series.
    labels: [String; 2],
    cpu: SeriesId,
    resident: SeriesId,
    /// The newest CPU and resident items the two graphs hold: what the
    /// window's values follow, so a value never reads as current beside a
    /// graph that ends in a gap.
    figures: [Option<Reading>; 2],
    /// The newest item of each of its two series.
    ends: [Option<(u64, Reading)>; 2],
    /// What the samples of each of its two graphs come to.
    spans: [Option<Span>; 2],
    /// The scale its samples need in each graph ([`series_top`]).
    tops: [Option<f64>; 2],
    /// Which closed recording the two series hold whole, by its generation
    /// and its end: nothing of it is read again until either changes.
    settled: Option<(u64, u64)>,
}

impl Shown {
    fn id(&self, series: ProcessSeries) -> SeriesId {
        match series {
            ProcessSeries::CpuShare => self.cpu,
            ProcessSeries::Resident => self.resident,
        }
    }
}

/// What the samples a graph holds of one series come to.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Span {
    /// The average over the time they measured; `None` of what is no rate.
    average: Option<f64>,
    peak: f64,
    /// The offset of the newest.
    newest: u64,
}

/// Whose histories a pair of graphs shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subjects {
    /// The selected process's, in its inspector: the drill-down.
    Selected,
    /// The recording in this place of the Recorded page (PX-073-G20).
    Recorded(usize),
}

/// One series of a process graph to write, and every item it should hold.
type SeriesWrite = (ProcessSeries, SeriesId, Vec<(u64, Reading)>);

/// Two graphs of processes' histories on one time axis, each with one value
/// axis (window-chrome.md decision D6): CPU share, and resident memory.
#[derive(Debug, Clone)]
struct ProcessGraphs {
    subjects: Subjects,
    graph: SeriesGraph,
    resident_graph: SeriesGraph,
    shown: Vec<Shown>,
    /// The two graphs' summaries as published.
    summaries: [String; 2],
    /// The `(series, offset)` of each `stale` gap the timer wrote in a
    /// graph that the history has not read past yet (at most the shown
    /// series): carried through every sync, and its series not due again.
    marked: Vec<(SeriesId, u64)>,
    /// The top of each graph's value axis as published; `None` while the
    /// client chooses it ([`series_top`]).
    tops: [Option<f64>; 2],
    /// Who the two graphs are said to be of, as published: a recording's.
    who: Option<String>,
    /// A recording's state as the page says it ([`crate::recorded::state_line`]),
    /// and whether it goes on.
    state: (String, bool),
    /// How many series were compared with their history so far: what a sample
    /// costs, which a test bounds.
    compared: u64,
}

/// A process as its graphs should show it.
struct Wanted<'a> {
    key: &'a ProcessKey,
    subject_label: String,
    labels: [String; 2],
    series_keys: [String; 2],
    entry: &'a crate::history::ProcessHistory,
    /// The generation and the end of a recording that takes no more samples.
    /// Its lines end with their last sample.
    closed: Option<(u64, u64)>,
}

/// The inspector's target as the drill-down needs it: its whole key and how
/// the current row names it (PX-090 hand-off (a): never the name the
/// history started with).
#[derive(Debug, Clone, Copy)]
pub struct DrillTarget<'a> {
    pub key: &'a ProcessKey,
    pub subject: &'a str,
}

/// The dashboard's state: its graphs, the series each shows and the panel
/// presentations. Cloned before a transaction and kept only when it commits,
/// so it always describes what the store holds.
#[derive(Debug, Clone)]
pub struct Dashboard {
    profile: Arc<MetricsProfile>,
    /// The monotonic instant of offset 0 of every host panel's timeline.
    epoch_mono: Duration,
    epoch_unix_ms: u64,
    interval_ms: u64,
    panels: Vec<PanelState>,
    drill: Option<ProcessGraphs>,
    /// The Recorded page's graphs (PX-073-G20), two for each place, with the
    /// process history.
    recorded: Vec<ProcessGraphs>,
    /// The words at the two ends of their time axis.
    recorded_axis: [String; 2],
    /// Set by a pause: the next accepted read of every rate series is a new
    /// baseline, never a mean across the pause (metrics-profile.md §5.2).
    rebaseline: bool,
    /// Whether the figures of the newest scan are current, for the window.
    freshness: Freshness,
    /// The panels in order, hidden ones where they stand (PX-073-G03).
    order: [Panel; 4],
    /// Which panels are in the collapsed container, by [`Panel::index`].
    hidden: [bool; 4],
    /// Per device panel ([`device_slot`]): the series keys a layout asked
    /// for that no sample has listed yet, nor a complete listing ruled out.
    /// Shown when a sample lists the same instance, dropped when a complete
    /// listing does not hold it; with the shown devices, at most
    /// [`MAX_EXPANDED_DEVICES`].
    pending: [Vec<String>; 2],
    /// The label and enablement of every [`PANEL_BUTTONS`] button as
    /// published, in that order: brought to the layout the dashboard holds
    /// on every path that changes it, a sample included.
    buttons: Vec<(String, bool)>,
    /// [`PANEL_LAYOUT`]'s accessible description as published: the layout
    /// shown ([`Self::description`]), never the one requested.
    description: String,
    /// Whether the graph band is shown: one `visibility` on
    /// [`window::GRAPH_BAND`], part of a saved view.
    graphs_shown: bool,
    /// Whether the three pages' inspectors are shown, part of a saved view.
    inspector_shown: bool,
    /// Whether the filter bar is shown. Never saved: it starts hidden.
    filter_bar_shown: bool,
    /// The page a client last reported shown, which the status bar follows.
    page: Page,
    /// The sheet presented, if any: a window presents one at a time.
    sheet: Option<Sheet>,
    /// The revision of the commit that presented it (PX-073-G21).
    sheet_from: Option<u64>,
    /// The Customize Layout sheet's list and its selected row.
    section: Section,
    selected: Option<Item>,
    /// The rows of the Customize Layout sheet's list as published.
    customize: Vec<(Item, [String; 3])>,
    /// The window texts and states as published ([`Self::publish_window`]).
    window: WindowState,
}

/// What the window's texts and states are as published.
type WindowState = std::collections::BTreeMap<(NodeId, PropertyRef), Value>;

impl ProcessGraphs {
    /// The graph that carries `series`.
    fn graph_of(&self, series: ProcessSeries) -> &SeriesGraph {
        match series {
            ProcessSeries::CpuShare => &self.graph,
            ProcessSeries::Resident => &self.resident_graph,
        }
    }

    /// The history `key`'s lines are of.
    fn entry<'h>(
        &self,
        history: &'h History,
        key: &ProcessKey,
    ) -> Option<&'h crate::history::ProcessHistory> {
        match self.subjects {
            Subjects::Selected => history.get(key),
            Subjects::Recorded(_) => history.recorded(key).map(|recorded| recorded.history()),
        }
    }

    fn drop_series(&self, m: &mut MetricsTxn<'_>, shown: &Shown) -> Result<(), StoreError> {
        for series in ProcessSeries::ALL {
            m.remove_series(self.graph_of(series), shown.id(series))?;
        }
        Ok(())
    }

    /// Shows exactly the samples the histories of `wanted` hold, one series
    /// per process in each graph and in `wanted`'s order: a process that is
    /// not wanted loses its series, a new one gets series of its own (new
    /// series ids, metrics-profile.md §5.6: another subject is another
    /// series), and one that is shown appends what was recorded since, or is
    /// rebuilt by delete-then-insert where its history is another
    /// (PX-090's reuse plan). Returns the newest item of every series.
    fn sync(
        &mut self,
        m: &mut MetricsTxn<'_>,
        wanted: &[Wanted<'_>],
        interval_ms: u64,
        namespace: MetricsNamespace,
    ) -> Result<Vec<[Option<Reading>; 2]>, StoreError> {
        let mut kept = Vec::with_capacity(wanted.len());
        for shown in std::mem::take(&mut self.shown) {
            if wanted.iter().any(|wanted| *wanted.key == shown.key) {
                kept.push(shown);
            } else {
                self.drop_series(m, &shown)?;
            }
        }
        // A new process's series follows the others. Should the order ever
        // be another one, every series is made again: a series' place is its
        // colour and its place in the key.
        if !kept
            .iter()
            .zip(wanted)
            .all(|(shown, wanted)| shown.key == *wanted.key)
        {
            for shown in std::mem::take(&mut kept) {
                self.drop_series(m, &shown)?;
            }
        }
        self.marked.retain(|(id, _)| {
            kept.iter()
                .any(|shown| shown.cpu == *id || shown.resident == *id)
        });
        // What each series should hold.
        let mut writes: Vec<SeriesWrite> = Vec::with_capacity(2 * wanted.len());
        for (index, wanted) in wanted.iter().enumerate() {
            if let Some(shown) = kept.get_mut(index) {
                // The label is the current row's (PX-090 hand-off (a)).
                for series in ProcessSeries::ALL {
                    let at = series.index();
                    let relabelled = shown.labels[at] != wanted.labels[at];
                    if relabelled || shown.subject_label != wanted.subject_label {
                        let graph = self.graph_of(series);
                        let mut spec = drill_spec_of(m.store(), graph, shown.id(series))?;
                        spec.label.clone_from(&wanted.labels[at]);
                        spec.subject_label.clone_from(&wanted.subject_label);
                        update_descriptor(m, graph, shown.id(series), &spec)?;
                    }
                    if relabelled {
                        relabel_fallback(m, self.graph_of(series), shown.id(series))?;
                    }
                }
                shown.labels.clone_from(&wanted.labels);
                shown.subject_label.clone_from(&wanted.subject_label);
            } else {
                let subject_key = format!("process:{:016x}", key_digest(wanted.key));
                let spec = |series: ProcessSeries| SeriesSpec {
                    key: wanted.series_keys[series.index()].clone(),
                    label: wanted.labels[series.index()].clone(),
                    axis: SeriesAxis::Primary,
                    kind: match series {
                        ProcessSeries::CpuShare => SampleKind::Interval,
                        ProcessSeries::Resident => SampleKind::Instant,
                    },
                    interval_ms,
                    subject_key: subject_key.clone(),
                    subject_label: wanted.subject_label.clone(),
                    unit: series.unit(),
                    denominator: match series {
                        ProcessSeries::CpuShare => Some("of one CPU".to_string()),
                        ProcessSeries::Resident => None,
                    },
                };
                let cpu = m.add_series(&self.graph, spec(ProcessSeries::CpuShare))?;
                let resident = m.add_series(&self.resident_graph, spec(ProcessSeries::Resident))?;
                kept.push(Shown {
                    key: wanted.key.clone(),
                    subject_label: wanted.subject_label.clone(),
                    labels: wanted.labels.clone(),
                    cpu,
                    resident,
                    figures: [None; 2],
                    ends: [None; 2],
                    spans: [None; 2],
                    tops: [None; 2],
                    settled: None,
                });
            }
            let shown = &mut kept[index];
            let settled = wanted.closed;
            if settled.is_some() && settled == shown.settled {
                continue;
            }
            for series in ProcessSeries::ALL {
                let id = shown.id(series);
                let mut want: Vec<(u64, Reading)> = wanted
                    .entry
                    .series(series)
                    .iter()
                    .map(|(offset, reading)| (offset, publishable(reading)))
                    .collect();
                // A `stale` gap the timer wrote is not in the history until
                // its next read, so a sync that brings no read (an interval
                // change, a selection, a pause) carries it through: the graph
                // never drops it and never shows the old figures again
                // during a stall, whatever the interval became (the host
                // panels keep theirs too). The history's next read past the
                // gap writes its own `stale` gap by the same rule, so the gap
                // is then forgotten and the graph is the history's again
                // (Codex review of PR #139). `marked` names exactly the gaps
                // the graph holds that the history does not.
                if let Some(position) = self.marked.iter().position(|(series, _)| *series == id) {
                    let gap = self.marked[position].1;
                    let read_since = want.iter().any(|(offset, reading)| {
                        *offset == gap
                            || (*offset > gap && *reading != Reading::Gap(GapReason::Paused))
                    });
                    if read_since {
                        self.marked.swap_remove(position);
                    } else {
                        let at = want.partition_point(|(offset, _)| *offset < gap);
                        want.insert(at, (gap, Reading::Gap(GapReason::Stale)));
                    }
                }
                let graph = self.graph_of(series);
                want.drain(..want.len() - retained(&want, graph.window_ms()).len());
                shown.ends[series.index()] = want.last().copied();
                shown.figures[series.index()] = newest_reading(&want);
                let from = want.first().map_or(0, |(offset, _)| *offset);
                shown.spans[series.index()] = span(wanted.entry.series(series), from);
                shown.tops[series.index()] = series_top(series, self.subjects, &want);
                writes.push((series, id, want));
            }
            shown.settled = settled;
        }
        self.compared += writes.len() as u64;
        self.shown = kept;
        // A graph's scale is a step that holds every sample it keeps (the
        // history may still hold one the graph has evicted): raised before a
        // larger sample is published (a share above its range is refused),
        // lowered once the larger ones have left the graph.
        self.scale(m, namespace, |new, held| new > held)?;
        for (series, id, want) in &writes {
            mirror(m, self.graph_of(*series), *id, want)?;
        }
        self.scale(m, namespace, |new, held| new < held)?;
        Ok(self
            .shown
            .iter()
            .map(|shown| shown.ends.map(|end| end.map(|(_, reading)| reading)))
            .collect())
    }

    /// Publishes the scale the shown samples need of each graph whose one
    /// differs as `change` says (the new one, the published one).
    fn scale(
        &mut self,
        m: &mut MetricsTxn<'_>,
        namespace: MetricsNamespace,
        change: impl Fn(f64, f64) -> bool,
    ) -> Result<(), StoreError> {
        for series in ProcessSeries::ALL {
            let at = series.index();
            let needed = self.shown.iter().filter_map(|shown| shown.tops[at]);
            let Some(top) = needed
                .reduce(f64::max)
                .or((series == ProcessSeries::CpuShare).then_some(ONE_CPU_PERCENT))
            else {
                continue;
            };
            if self.tops[at].is_none_or(|held| change(top, held)) {
                set_process_top(m, self.graph_of(series), namespace, series.unit(), top)?;
                self.tops[at] = Some(top);
            }
        }
        Ok(())
    }

    /// The value of a graph's top line, as the Text over a recording's graph
    /// says it: empty while nothing is drawn to it.
    fn scale_text(&self, series: ProcessSeries) -> String {
        let at = series.index();
        let drawn = self.shown.iter().any(|shown| shown.tops[at].is_some());
        let top = self.tops[at].filter(|_| drawn);
        top.map(|top| scale_text(series.unit(), top))
            .unwrap_or_default()
    }

    /// Says whose the two graphs of a place of the Recorded page are: a
    /// process's whole name and PID, in the graphs' and the tables' labels.
    fn name(&mut self, m: &mut MetricsTxn<'_>, subject: Option<&str>) -> Result<(), StoreError> {
        if self.who.as_deref() == subject {
            return Ok(());
        }
        for series in ProcessSeries::ALL {
            let graph = self.graph_of(series);
            let label = recorded_graph_label(series, subject);
            let table = recorded_table_label(&label);
            let (graph, table_node) = (graph.node(), graph.ids().fallback_node);
            m.apply(Operation::set_property(graph, PropertyRef::LABEL, label))?;
            m.apply(Operation::set_property(
                table_node,
                PropertyRef::LABEL,
                table,
            ))?;
        }
        self.who = subject.map(str::to_string);
        Ok(())
    }

    /// Publishes the two graphs' summaries where they changed.
    fn summarize(
        &mut self,
        m: &mut MetricsTxn<'_>,
        summaries: [String; 2],
    ) -> Result<(), StoreError> {
        for (series, summary) in ProcessSeries::ALL.into_iter().zip(summaries) {
            if summary != self.summaries[series.index()] {
                m.set_value_description(self.graph_of(series), summary.clone())?;
                self.summaries[series.index()] = summary;
            }
        }
        Ok(())
    }

    /// What the two graphs say in words, `newest` being each shown series'
    /// newest item.
    fn summaries(
        &self,
        history: &History,
        newest: &[[Option<Reading>; 2]],
        interval_ms: u64,
    ) -> [String; 2] {
        let epoch = history.recording().epoch_unix_ms().unwrap_or(0);
        match self.subjects {
            Subjects::Selected => {
                let summary = match (self.shown.first(), newest.first()) {
                    (Some(shown), Some(figures)) => match history.get(&shown.key) {
                        Some(entry) => drill_summary(
                            history,
                            &shown.subject_label,
                            entry,
                            *figures,
                            interval_ms,
                        ),
                        None => drill_idle_summary(),
                    },
                    _ => drill_idle_summary(),
                };
                // Both graphs say the whole sentence: each is complete alone.
                [summary.clone(), summary]
            }
            Subjects::Recorded(_) => ProcessSeries::ALL.map(|series| {
                let at = series.index();
                let line = self
                    .shown
                    .first()
                    .zip(newest.first())
                    .map(|(shown, newest)| {
                        let state = history.recorded(&shown.key).map(|entry| entry.state());
                        (newest[at], shown.spans[at], state)
                    });
                recorded_summary(series, line, interval_ms, epoch)
            }),
        }
    }

    /// The `stale` deadlines of the shown series on the history's timeline.
    fn stale_deadlines(&self, history: &History, interval_ms: u64) -> Vec<(SeriesId, u64)> {
        self.shown
            .iter()
            .filter_map(|shown| {
                // A recording the user stopped is not read and never stale.
                if matches!(self.subjects, Subjects::Recorded(_))
                    && !history.is_recording(&shown.key)
                {
                    return None;
                }
                Some((shown, self.entry(history, &shown.key)?))
            })
            .flat_map(|(shown, entry)| {
                ProcessSeries::ALL.into_iter().filter_map(move |series| {
                    entry
                        .stale_deadline(series, interval_ms)
                        .map(|deadline| (shown.id(series), deadline))
                })
            })
            .filter(|(id, _)| self.marked.iter().all(|(series, _)| series != id))
            .collect()
    }

    /// Writes the `stale` gaps `due`, at their deadlines; returns how many.
    fn mark_stale(
        &mut self,
        m: &mut MetricsTxn<'_>,
        history: &History,
        due: &[(SeriesId, u64)],
        interval_ms: u64,
        namespace: MetricsNamespace,
    ) -> Result<usize, StoreError> {
        let mut marked = 0;
        for (id, deadline) in due {
            let Some((index, series)) = self.shown.iter().enumerate().find_map(|(index, shown)| {
                ProcessSeries::ALL
                    .into_iter()
                    .find(|series| shown.id(*series) == *id)
                    .map(|series| (index, series))
            }) else {
                continue;
            };
            let last_success = self
                .entry(history, &self.shown[index].key)
                .and_then(|entry| entry.series(series).last_success());
            let graph = self.graph_of(series).clone();
            if m.mark_stale_if_due_after(&graph, *id, *deadline, last_success)? {
                marked += 1;
            }
            // Marked now, or found already marked: not due again until the
            // history reads past the gap.
            if let Some((gap, Reading::Gap(GapReason::Stale))) =
                held(m.store(), &graph, *id)?.last().copied()
            {
                self.marked.retain(|(series, _)| series != id);
                self.marked.push((*id, gap));
                self.shown[index].figures[series.index()] = Some(Reading::Gap(GapReason::Stale));
                self.shown[index].ends[series.index()] =
                    Some((gap, Reading::Gap(GapReason::Stale)));
            }
        }
        // A gap may have evicted the sample a scale was raised for.
        for index in 0..self.shown.len() {
            for series in ProcessSeries::ALL {
                let id = self.shown[index].id(series);
                if due.iter().any(|(marked, _)| *marked == id) {
                    let items = held(m.store(), self.graph_of(series), id)?;
                    let from = items.first().map_or(0, |(offset, _)| *offset);
                    let entry = self.entry(history, &self.shown[index].key);
                    let samples = entry.and_then(|entry| span(entry.series(series), from));
                    self.shown[index].spans[series.index()] = samples;
                    self.shown[index].tops[series.index()] =
                        series_top(series, self.subjects, &items);
                }
            }
        }
        self.scale(m, namespace, |new, held| new != held)?;
        // The summaries follow the stale gaps the graphs now hold, as the
        // host panels' do (Codex review of PR #139).
        if marked > 0 {
            let newest: Vec<_> = self
                .shown
                .iter()
                .map(|shown| shown.ends.map(|end| end.map(|(_, reading)| reading)))
                .collect();
            let summaries = self.summaries(history, &newest, interval_ms);
            self.summarize(m, summaries)?;
        }
        Ok(marked)
    }
}

/// The node controls installed after the dashboard are created under: once
/// the dashboard is installed, [`window::PARKED`], which is never shown (the
/// toolbar, the menus and the sheets offer what they do, PX-073-G14); the
/// shell's column otherwise.
pub fn process_parent(session: &Session) -> NodeId {
    if is_installed(session) {
        window::PARKED
    } else {
        crate::COLUMN
    }
}

/// The node a read-only view installed after the dashboard is created
/// under: its own page of the window, or the shell's column without one.
pub fn page_parent(session: &Session, page: Page) -> NodeId {
    if is_installed(session) {
        page.node()
    } else {
        crate::COLUMN
    }
}

/// Whether the dashboard's window is installed in `session`.
pub fn is_installed(session: &Session) -> bool {
    session.with_store(|store| store.get_node(window::PAGES).is_some())
}

/// The shell nodes the approved window does not show and gives no other
/// place, moved into [`window::PARKED`] first: the title text (the window's
/// title is the application's), the PX-070 summary's sentences (the meter
/// line is the list), its layout status and the process history's long line
/// (the History group's help says it). The shell's command rows follow them.
const PARKED_NODES: [NodeId; 4] = [
    crate::HEADING,
    crate::summary::SUMMARY,
    crate::METERS_STATUS,
    crate::INSPECTOR_HISTORY,
];

fn enum_value<T>(token: T) -> Value
where
    EnumToken: From<T>,
{
    Value::from(EnumToken::from(token))
}

fn collapsed(shown: bool) -> Value {
    enum_value(if shown {
        Visibility::Visible
    } else {
        Visibility::Collapsed
    })
}

impl Dashboard {
    /// Registers the metrics profile and its commit validator, then creates
    /// the dashboard in one commit (PX-072-G01: the validator is registered
    /// before any profile content is written, on every path). `now` is the
    /// view's monotonic clock; `history` the process history, if on.
    ///
    /// The session must not have a client yet: profiles are registered before
    /// any client negotiates (§15).
    pub fn install(
        session: &Session,
        now: Duration,
        interval: Duration,
        history: Option<&History>,
    ) -> Result<Self, SessionError> {
        let namespace = session.register_metrics_profile()?;
        let profile = Arc::new(MetricsProfile::new(namespace));
        session.add_commit_validator(Arc::clone(&profile) as _);
        let epoch_unix_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|since| u64::try_from(since.as_millis()).ok())
            .unwrap_or(0);
        let mut dashboard = Self {
            profile,
            epoch_mono: now,
            epoch_unix_ms,
            interval_ms: interval_ms(interval),
            panels: Vec::with_capacity(Panel::ALL.len()),
            drill: None,
            recorded: Vec::new(),
            recorded_axis: Default::default(),
            rebaseline: false,
            freshness: Freshness::default(),
            order: Panel::ALL,
            hidden: [false; 4],
            pending: [Vec::new(), Vec::new()],
            buttons: PANEL_BUTTONS
                .iter()
                .map(|(_, action)| {
                    let layout = PanelLayout::default();
                    (action.label(&layout), action.enabled(&layout))
                })
                .collect(),
            description: PanelLayout::default().describe(),
            graphs_shown: true,
            inspector_shown: true,
            filter_bar_shown: false,
            page: Page::Processes,
            sheet: None,
            sheet_from: None,
            section: Section::default(),
            selected: None,
            customize: Vec::new(),
            window: WindowState::new(),
        };
        let mut staged = dashboard.clone();
        session.transaction(|ui| staged.create(ui, history))?;
        dashboard = staged;
        Ok(dashboard)
    }

    /// The wall-clock instant (Unix ms) of offset 0 of every host panel's
    /// timeline.
    pub fn epoch_unix_ms(&self) -> u64 {
        self.epoch_unix_ms
    }

    /// The profile namespace the session assigned.
    pub fn namespace(&self) -> MetricsNamespace {
        self.profile.namespace()
    }

    /// The profile, which the session also runs as a commit validator.
    pub fn profile(&self) -> &Arc<MetricsProfile> {
        &self.profile
    }

    pub fn presentation(&self, panel: Panel) -> Presentation {
        self.panels[panel.index()].presentation
    }

    /// The devices whose own series `panel` shows, in the order shown.
    pub fn devices(&self, panel: Panel) -> &[DeviceRef] {
        &self.panels[panel.index()].devices
    }

    /// How many series `panel`'s graph shows.
    pub fn series_count(&self, panel: Panel) -> usize {
        self.panels[panel.index()].series.len()
    }

    /// The panel's graph.
    pub fn graph(&self, panel: Panel) -> &SeriesGraph {
        &self.panels[panel.index()].graph
    }

    /// The drill-down graph, while the process history is on.
    pub fn drill_graph(&self) -> Option<&SeriesGraph> {
        self.drill.as_ref().map(|drill| &drill.graph)
    }

    /// The process the drill-down shows, if any.
    pub fn drill_key(&self) -> Option<&ProcessKey> {
        self.drill
            .as_ref()
            .and_then(|drill| drill.shown.first())
            .map(|shown| &shown.key)
    }

    /// The two graphs of place `slot` of the Recorded page, CPU then resident
    /// memory, while the process history is on.
    pub fn recorded_graphs(&self, slot: usize) -> Option<[&SeriesGraph; 2]> {
        self.recorded
            .get(slot)
            .map(|recorded| [&recorded.graph, &recorded.resident_graph])
    }

    /// How many series of the Recorded page were compared with their history
    /// so far: a closed recording's only when it closes.
    pub fn recorded_series_compared(&self) -> u64 {
        self.recorded.iter().map(|recorded| recorded.compared).sum()
    }

    /// What stands over the two graphs of place `slot` of the Recorded page:
    /// the newest value, or a word where it is not current and nothing where
    /// nothing is recorded any more, what the samples come to, and the value
    /// of the top line.
    pub fn recorded_figures(&self, slot: usize) -> [crate::recorded::Figures; 2] {
        let Some((graphs, shown)) = self
            .recorded
            .get(slot)
            .and_then(|graphs| graphs.shown.first().map(|shown| (graphs, shown)))
        else {
            return Default::default();
        };
        ProcessSeries::ALL.map(|series| {
            let at = series.index();
            let outage = self.freshness.outage.map(Reading::Gap);
            let now = match outage.or(shown.figures[at]) {
                _ if shown.settled.is_some() => String::new(),
                Some(Reading::Sample(value)) => format_value(series.unit(), value),
                Some(Reading::Gap(reason)) => window::capitalized(reason.word()),
                None => window::capitalized(window::NOT_SAMPLED),
            };
            crate::recorded::Figures {
                now,
                summary: shown.spans[at]
                    .map(|span| span_text(series, span).join(" · "))
                    .unwrap_or_default(),
                top: graphs.scale_text(series),
            }
        })
    }

    /// Where the Recorded page's graphs end, if that is not now: at the newest
    /// sample (or the newest gap, without any) while none of them goes on. One
    /// does while a sample of a recording is the last thing read of it: no gap
    /// is written twice, whatever its reason, so a graph that ends in one
    /// stands still, and one that is empty has not begun.
    pub fn recorded_until(&self) -> Option<u64> {
        let shown = || self.recorded.iter().flat_map(|graphs| &graphs.shown);
        let goes_on = shown().any(|shown| {
            let read = |end: &Option<(u64, Reading)>| matches!(end, Some((_, Reading::Sample(_))));
            shown.settled.is_none() && shown.ends.iter().any(read)
        });
        if goes_on {
            return None;
        }
        let samples = shown().flat_map(|shown| shown.spans).flatten();
        samples.map(|span| span.newest).max().or_else(|| {
            let ends = shown().flat_map(|shown| shown.ends).flatten();
            ends.map(|(offset, _)| offset).max()
        })
    }

    fn offset(&self, now: Duration) -> u64 {
        u64::try_from(now.saturating_sub(self.epoch_mono).as_millis()).unwrap_or(u64::MAX)
    }

    fn graph_spec(&self, panel: Panel) -> GraphSpec {
        let ids = panel.ids();
        GraphSpec {
            parent: ids.body,
            child_index: None,
            ids: GraphIds::sequential(ids.graph, ids.fallback, ids.first_model),
            label: panel.graph_label().to_string(),
            value_description: compact_summary(panel),
            fallback_label: format!("{} samples, {FALLBACK_TIME_ZONE_NOTE}", panel.graph_label()),
            epoch_unix_ms: self.epoch_unix_ms,
            window_ms: HOST_WINDOW_MS,
            primary_axis: panel.axis(),
            secondary_axis: None,
            utc_offset_seconds: 0,
        }
    }

    /// The Disks or the Network inspector's graph: the selected device's
    /// two rates on the host panels' timeline.
    fn device_graph_spec(&self, panel: Panel) -> Option<GraphSpec> {
        let page = window::device_page(panel)?;
        let slot = device_slot(panel)? as u64;
        let label = device_graph_label(panel);
        Some(GraphSpec {
            parent: page.activity,
            child_index: None,
            ids: GraphIds::sequential(
                page.graph,
                page.fallback,
                FIRST_MODEL + (DEVICE_SLOT_BASE + slot) * MODELS_PER_GRAPH,
            ),
            label: label.to_string(),
            value_description: device_idle_summary(panel),
            fallback_label: format!("{label} samples, {FALLBACK_TIME_ZONE_NOTE}"),
            epoch_unix_ms: self.epoch_unix_ms,
            window_ms: HOST_WINDOW_MS,
            primary_axis: AxisSpec::zero_based(Unit::BytesPerSecond),
            secondary_axis: None,
            utc_offset_seconds: 0,
        })
    }

    /// Creates the window's regions (PX-073-G16; window-chrome.md §4) and
    /// the graphs, and moves the shell's nodes into them: the meter line,
    /// the graph band, the pages and the status bar, in that order, under
    /// the shell's column. Every node the approved window does not show is
    /// moved, never deleted (§6.2).
    fn create(
        &mut self,
        ui: &mut UiTransaction,
        history: Option<&History>,
    ) -> Result<(), StoreError> {
        use srui_sdk::HorizontalAlignment::Fill;
        let shell: Vec<NodeId> = ui
            .children_of(crate::COLUMN)
            .map(<[NodeId]>::to_vec)
            .unwrap_or_default();
        let node =
            |id: NodeId, kind: TypeRef, parent: NodeId, properties: Vec<(PropertyRef, Value)>| {
                Operation::create_node(id, kind, Some(parent), None, properties)
            };
        let label = |text: &str| (PropertyRef::LABEL, Value::from(text));
        let help = |text: &str| (PropertyRef::ACCESSIBLE_DESCRIPTION, Value::from(text));
        let spacing = |role: SpacingRole| (PropertyRef::SPACING_ROLE, enum_value(role));
        let grow = (PropertyRef::GROW, Value::Float64(1.0));
        // A table takes four fifths of its page's `Split`, its inspector one.
        let table_share = (PropertyRef::GROW, Value::Float64(TABLE_SHARE));
        let fill = (PropertyRef::HORIZONTAL_ALIGNMENT, enum_value(Fill));
        let trailing = (
            PropertyRef::HORIZONTAL_ALIGNMENT,
            enum_value(STRIP_ROW_ALIGNMENT),
        );
        let hidden = (PropertyRef::VISIBILITY, collapsed(false));
        let text = |id: NodeId, parent: NodeId, role: TextRole| {
            node(
                id,
                TypeRef::TEXT,
                parent,
                vec![
                    (PropertyRef::TEXT, Value::from("")),
                    (PropertyRef::ROLE, enum_value(role)),
                ],
            )
        };
        let move_to = |node: NodeId, parent: NodeId| Operation::move_node(node, Some(parent), None);
        // The regions fill the window inside one margin, the scale's relaxed
        // step, and a normal step apart: the Find row is on the tab
        // strip's line (below), which gives back the height a 560-point
        // window needs for ten table rows under the graphs (PX-073-G15,
        // second round). The window opens at a size that shows them: a hint
        // for a client's first frame (§10).
        let mut operations = vec![
            Column::op_set_preferred_size_for(
                crate::SURFACE,
                srui_sdk::Size::new(WINDOW_WIDTH, WINDOW_HEIGHT),
            ),
            Column::op_set_horizontal_alignment_for(crate::SURFACE, Fill),
            Column::op_set_horizontal_alignment_for(crate::COLUMN, Fill),
            Operation::set_property(
                crate::COLUMN,
                PropertyRef::SPACING_ROLE,
                enum_value(REGION_SPACING),
            ),
            Operation::set_property(
                crate::COLUMN,
                PropertyRef::PADDING_ROLE,
                enum_value(srui_sdk::PaddingRole::None),
            ),
            Operation::set_property(
                crate::SURFACE,
                PropertyRef::PADDING_ROLE,
                enum_value(srui_sdk::PaddingRole::Relaxed),
            ),
            Operation::set_property(
                crate::SURFACE,
                PropertyRef::SPACING_ROLE,
                enum_value(SpacingRole::Normal),
            ),
        ];
        let quiet = (PropertyRef::ROLE, enum_value(srui_sdk::ActionRole::Quiet));
        let importance = |role: srui_sdk::Importance| (PropertyRef::ROLE, enum_value(role));

        // 1. The meter line. Its children are groups a relaxed step apart;
        // inside a group a label, its value and its bar are a tight step
        // apart, so two meters never read as one (PX-073-G15, second round).
        operations.push(node(
            window::METER_LINE,
            TypeRef::ROW,
            crate::COLUMN,
            vec![
                label("Host summary"),
                help(window::METER_LINE_DESCRIPTION),
                spacing(METER_SPACING),
            ],
        ));
        let group = |id: NodeId| {
            node(
                id,
                TypeRef::ROW,
                window::METER_LINE,
                vec![spacing(METER_INNER_SPACING)],
            )
        };
        operations.push(group(window::METER_GROUP_GRAPHS));
        operations.push(node(
            window::GRAPHS_TOGGLE,
            TypeRef::BUTTON,
            window::METER_GROUP_GRAPHS,
            vec![
                label(graphs_toggle_label(true)),
                help(window::GRAPHS_DESCRIPTION),
                (PropertyRef::ICON, enum_value(Icon::DisclosureOpen)),
                // A small chevron without a bezel.
                quiet.clone(),
            ],
        ));
        operations.push(node(
            window::GRAPHS_LABEL,
            TypeRef::TEXT,
            window::METER_GROUP_GRAPHS,
            vec![
                (PropertyRef::TEXT, Value::from("Graphs")),
                (PropertyRef::ROLE, enum_value(TextRole::Body)),
            ],
        ));
        // A meter is its name, small and secondary, then its value, and for
        // CPU, memory and swap a small bar.
        let caption = |id: NodeId, parent: NodeId, words: &str| {
            node(
                id,
                TypeRef::TEXT,
                parent,
                vec![
                    (PropertyRef::TEXT, Value::from(words)),
                    (PropertyRef::ROLE, enum_value(TextRole::Caption)),
                ],
            )
        };
        for (parent, name, line, bar, described) in [
            (
                window::METER_GROUP_CPU,
                window::METER_CPU_LABEL,
                window::METER_CPU_TEXT,
                Some(window::METER_CPU_BAR),
                "CPU busy share",
            ),
            (
                window::METER_GROUP_MEMORY,
                window::METER_MEMORY_LABEL,
                window::METER_MEMORY_TEXT,
                Some(window::METER_MEMORY_BAR),
                "Memory used share",
            ),
            (
                window::METER_GROUP_SWAP,
                window::METER_SWAP_LABEL,
                window::METER_SWAP,
                Some(window::METER_SWAP_BAR),
                "Swap used share",
            ),
            (
                window::METER_GROUP_LOAD,
                window::METER_LOAD_LABEL,
                window::METER_LOAD,
                None,
                "",
            ),
        ] {
            let words = match name {
                window::METER_CPU_LABEL => "CPU",
                window::METER_MEMORY_LABEL => "Memory",
                window::METER_SWAP_LABEL => "Swap",
                _ => "Load",
            };
            operations.push(group(parent));
            operations.push(caption(name, parent, words));
            operations.push(text(line, parent, TextRole::Body));
            let Some(bar) = bar else { continue };
            operations.push(node(
                bar,
                TypeRef::PROGRESS,
                parent,
                vec![label(described), hidden.clone()],
            ));
            // A small bar beside its figure: a layout hint (§10).
            operations.push(Column::op_set_minimum_size_for(
                bar,
                srui_sdk::Size::new(METER_BAR_WIDTH, 0.0),
            ));
            operations.push(Column::op_set_maximum_size_for(
                bar,
                srui_sdk::Size::new(METER_BAR_WIDTH, f64::from(u16::MAX)),
            ));
        }
        // Uptime and the process count are the status bar's (PX-073-G15):
        // the meter line stays one line in a 760-point window. Their nodes
        // stay, never shown.
        for line in [window::METER_UPTIME, window::METER_PROCESSES] {
            operations.push(node(
                line,
                TypeRef::TEXT,
                window::METER_LINE,
                vec![
                    (PropertyRef::TEXT, Value::from("")),
                    (PropertyRef::ROLE, enum_value(TextRole::Body)),
                    hidden.clone(),
                ],
            ));
        }
        // The disk and network rates, while the graphs are collapsed: each
        // a group like a meter's, whose two texts are empty while the
        // graphs are shown.
        for (parent, name, line, words) in [
            (
                window::METER_GROUP_DISK,
                window::METER_DISK_LABEL,
                window::METER_DISK,
                "Disk",
            ),
            (
                window::METER_GROUP_NETWORK,
                window::METER_NETWORK_LABEL,
                window::METER_NETWORK,
                "Network",
            ),
        ] {
            operations.push(group(parent));
            operations.push(caption(name, parent, words));
            operations.push(text(line, parent, TextRole::Body));
        }

        // 2. The graph band: one labelled group of the shown panels' cards.
        operations.push(node(
            window::GRAPH_BAND,
            TypeRef::ROW,
            crate::COLUMN,
            vec![
                label("Graphs"),
                help(window::GRAPH_BAND_DESCRIPTION),
                spacing(SpacingRole::Normal),
                // Cards of one height, whatever each holds.
                (
                    PropertyRef::VERTICAL_ALIGNMENT,
                    enum_value(srui_sdk::VerticalAlignment::Fill),
                ),
            ],
        ));
        for panel in Panel::ALL {
            let ids = panel.ids();
            let card = window::card(panel);
            operations.push(node(
                ids.column,
                TypeRef::COLUMN,
                window::GRAPH_BAND,
                vec![
                    label(window::card_name(panel)),
                    help(window::card_description(panel)),
                    spacing(SpacingRole::Tight),
                    grow.clone(),
                    fill.clone(),
                    // A card: a labelled group a client draws with a
                    // background, a border and this padding, and whose graph
                    // it draws plain (PX-073-G15).
                    importance(srui_sdk::Importance::Emphasized),
                    (
                        PropertyRef::PADDING_ROLE,
                        enum_value(srui_sdk::PaddingRole::Normal),
                    ),
                ],
            ));
            operations.push(Column::op_set_minimum_size_for(
                ids.column,
                srui_sdk::Size::new(CARD_MIN_WIDTH, 0.0),
            ));
            operations.push(Column::op_set_preferred_size_for(
                ids.column,
                srui_sdk::Size::new(card_width(panel), 0.0),
            ));

            operations.push(node(
                card.header,
                TypeRef::ROW,
                ids.column,
                vec![spacing(SpacingRole::Tight)],
            ));
            operations.push(node(
                ids.heading,
                TypeRef::TEXT,
                card.header,
                vec![
                    (PropertyRef::TEXT, Value::from(window::card_name(panel))),
                    (PropertyRef::ROLE, enum_value(TextRole::Caption)),
                ],
            ));
            operations.push(node(
                card.header_spacer,
                TypeRef::SPACER,
                card.header,
                vec![grow.clone()],
            ));
            operations.push(node(
                card.info,
                TypeRef::BUTTON,
                card.header,
                vec![
                    (
                        PropertyRef::LABEL,
                        Value::String(window::about_label(panel)),
                    ),
                    help("Opens what this card's figures mean and how they are measured."),
                    (PropertyRef::ICON, enum_value(Icon::Info)),
                    quiet.clone(),
                ],
            ));
            // The headline. CPU and Memory state one figure, large, with a
            // small caption saying of what (and, for Memory, what swap is).
            // Disk and Network have two series, so their headline is the
            // graph's own key (colour, name, value), which a Text cannot
            // draw; their figures line keeps its node, empty and not shown.
            match panel {
                Panel::Cpu | Panel::Memory => {
                    let (headline, of) = match panel {
                        Panel::Cpu => (window::CARD_CPU_HEADLINE, window::CARD_CPU_CAPTION),
                        _ => (window::CARD_MEMORY_HEADLINE, window::CARD_MEMORY_CAPTION),
                    };
                    operations.push(node(
                        headline,
                        TypeRef::ROW,
                        ids.column,
                        vec![spacing(SpacingRole::Tight)],
                    ));
                    operations.push(text(card.figures, headline, TextRole::Heading));
                    operations.push(caption(of, headline, ""));
                }
                Panel::Disk | Panel::Network => {
                    operations.push(node(
                        card.figures,
                        TypeRef::TEXT,
                        ids.column,
                        vec![
                            (PropertyRef::TEXT, Value::from("")),
                            (PropertyRef::ROLE, enum_value(TextRole::Body)),
                            hidden.clone(),
                        ],
                    ));
                }
            }
            // The graph and its fallback table are created under the body.
            operations.push(node(
                ids.body,
                TypeRef::COLUMN,
                ids.column,
                vec![spacing(SpacingRole::Tight), fill.clone()],
            ));
        }

        // 3. The pages.
        operations.push(node(
            window::PAGES,
            TypeRef::TABS,
            crate::COLUMN,
            vec![
                label("Views"),
                help(window::PAGES_DESCRIPTION),
                grow.clone(),
            ],
        ));
        // Processes: the Find row, the filter bar, and the table beside the
        // inspector.
        operations.push(node(
            window::PAGE_PROCESSES,
            TypeRef::COLUMN,
            window::PAGES,
            vec![
                label(Page::Processes.title()),
                spacing(SpacingRole::Tight),
                fill.clone(),
            ],
        ));
        // The page's first child, aligned to its trailing edge: a client
        // draws such a row at the right of the tab strip's line (PX-073-G15,
        // second round). It has no leading spacer: the alignment is its own.
        operations.push(node(
            window::FIND_ROW,
            TypeRef::ROW,
            window::PAGE_PROCESSES,
            vec![spacing(SpacingRole::Normal), trailing.clone()],
        ));
        operations.push(text(window::FIND_COUNT, window::FIND_ROW, TextRole::Status));
        for control in [
            crate::SEARCH_INPUT,
            crate::SEARCH_PREVIOUS,
            crate::SEARCH_NEXT,
        ] {
            operations.push(move_to(control, window::FIND_ROW));
        }
        // The Find field keeps a field's width beside its buttons now that
        // the filter field is the toolbar's (PX-073-G14): a layout hint.
        operations.push(Column::op_set_maximum_size_for(
            crate::SEARCH_INPUT,
            srui_sdk::Size::new(FIND_FIELD_WIDTH, f64::from(u16::MAX)),
        ));
        // Short placeholders: what each field does is its label and help.
        for (field, words) in [
            (crate::SEARCH_INPUT, "Find"),
            (crate::FILTER_INPUT, "Filter"),
        ] {
            operations.push(Operation::set_property(
                field,
                PropertyRef::PLACEHOLDER,
                words,
            ));
        }
        operations.push(Operation::set_property(
            crate::SEARCH_PREVIOUS,
            PropertyRef::ICON,
            enum_value(Icon::Previous),
        ));
        operations.push(Operation::set_property(
            crate::SEARCH_NEXT,
            PropertyRef::ICON,
            enum_value(Icon::Next),
        ));
        operations.push(
            Toggle::checkbox(window::FILTER_BAR_TOGGLE)
                .parent(window::FIND_ROW)
                .label(window::FILTER_BAR_TOGGLE_LABEL)
                .value(false)
                .accessible_description(window::FILTER_BAR_TOGGLE_DESCRIPTION)
                .into_operation(),
        );
        operations.push(Operation::set_property(
            window::FILTER_BAR_TOGGLE,
            PropertyRef::ICON,
            enum_value(Icon::Filter),
        ));
        operations.push(node(
            window::FILTER_BAR,
            TypeRef::ROW,
            window::PAGE_PROCESSES,
            vec![
                label("Filter bar"),
                help(window::FILTER_BAR_DESCRIPTION),
                spacing(SpacingRole::Normal),
                hidden.clone(),
            ],
        ));
        for control in [
            crate::PID_INPUT,
            crate::PID_GO,
            crate::OWNER_INPUT,
            crate::PID_SET_INPUT,
        ] {
            operations.push(move_to(control, window::FILTER_BAR));
        }
        // Each field is as wide as what is typed into it, not a third of the
        // window (PX-073-G15): layout hints, like the Find field's.
        for (field, width) in [
            (crate::PID_INPUT, FILTER_PID_WIDTH),
            (crate::OWNER_INPUT, FILTER_OWNER_WIDTH),
            (crate::PID_SET_INPUT, FILTER_PID_SET_WIDTH),
        ] {
            operations.push(Column::op_set_maximum_size_for(
                field,
                srui_sdk::Size::new(width, f64::from(u16::MAX)),
            ));
        }
        operations.push(node(
            window::FILTER_BAR_SPACER,
            TypeRef::SPACER,
            window::FILTER_BAR,
            vec![grow.clone()],
        ));
        operations.push(node(
            window::FILTER_BAR_DONE,
            TypeRef::BUTTON,
            window::FILTER_BAR,
            vec![
                label(window::FILTER_BAR_DONE_LABEL),
                help("Hides the filter bar. The filters it set stay in force."),
            ],
        ));
        operations.push(node(
            window::PROCESS_SPLIT,
            TypeRef::SPLIT,
            window::PAGE_PROCESSES,
            vec![
                label("Processes and inspector"),
                help(SPLIT_DESCRIPTION),
                (PropertyRef::SPLIT_AXIS, enum_value(SplitAxis::SideBySide)),
                grow.clone(),
            ],
        ));
        operations.push(node(
            window::PROCESS_LIST,
            TypeRef::COLUMN,
            window::PROCESS_SPLIT,
            vec![fill.clone(), table_share.clone()],
        ));
        for collection in [crate::TABLE, crate::TREE] {
            operations.push(move_to(collection, window::PROCESS_LIST));
        }
        // The list keeps a header and ten rows to show (§10): the hint is
        // on the pane's own node, which the `Split` holds its pane to.
        operations.push(Column::op_set_minimum_size_for(
            window::PROCESS_LIST,
            srui_sdk::Size::new(0.0, PROCESS_TABLE_MIN_HEIGHT),
        ));
        operations.push(node(
            window::PROCESS_INSPECTOR,
            TypeRef::SCROLL,
            window::PROCESS_SPLIT,
            vec![label("Inspector"), grow.clone()],
        ));
        operations.push(Column::op_set_minimum_size_for(
            window::PROCESS_INSPECTOR,
            srui_sdk::Size::new(INSPECTOR_MIN_WIDTH, 0.0),
        ));
        operations.push(move_to(crate::INSPECTOR, window::PROCESS_INSPECTOR));
        // The inspector's lines stand off the divider and the window's edge.
        operations.push(Operation::set_property(
            crate::INSPECTOR,
            PropertyRef::PADDING_ROLE,
            enum_value(srui_sdk::PaddingRole::Normal),
        ));
        operations.push(Operation::set_property(
            crate::INSPECTOR,
            PropertyRef::LABEL,
            "Selected process",
        ));
        // The inspector, top to bottom (PX-073-G15): the process's name and
        // its PID with its state; Tag and, with `--actions`, Terminate…,
        // where no window is too low for them and no line that comes or goes
        // moves them (PX-073-G20); the inspector's own status line, shown
        // only while it says more than the first two (an exit, a row not
        // shown); the label/value rows; the command line; then the two plain
        // graphs on one time axis, each with its newest value beside its
        // caption. The shell's three sentences are not shown: the rows state
        // what they state.
        let head = |id: NodeId, role: TextRole, index: usize| {
            Operation::create_node(
                id,
                TypeRef::TEXT,
                Some(crate::INSPECTOR),
                Some(index),
                vec![
                    (PropertyRef::TEXT, Value::from("")),
                    (PropertyRef::ROLE, enum_value(role)),
                    hidden.clone(),
                ],
            )
        };
        operations.push(head(window::INSPECTOR_TITLE, TextRole::Heading, 0));
        operations.push(head(window::INSPECTOR_SUBTITLE, TextRole::Caption, 1));
        operations.push(Operation::create_node(
            window::INSPECTOR_ACTIONS,
            TypeRef::ROW,
            Some(crate::INSPECTOR),
            Some(window::INSPECTOR_ACTIONS_PLACE),
            vec![spacing(SpacingRole::Normal)],
        ));
        // After the status line, before the command line.
        operations.push(Operation::create_node(
            window::INSPECTOR_FIELDS,
            TypeRef::COLUMN,
            Some(crate::INSPECTOR),
            Some(4),
            vec![
                label("Details"),
                spacing(SpacingRole::Tight),
                fill.clone(),
                hidden.clone(),
            ],
        ));
        // One label/value row of an inspector: the label small, secondary
        // and right-aligned in a column of one width, then the value.
        let field_row = |field: window::FieldIds, parent: NodeId, words: &str, width: f64| {
            vec![
                node(
                    field.row,
                    TypeRef::ROW,
                    parent,
                    vec![
                        spacing(SpacingRole::Normal),
                        (
                            PropertyRef::VERTICAL_ALIGNMENT,
                            enum_value(srui_sdk::VerticalAlignment::Top),
                        ),
                    ],
                ),
                node(
                    field.label,
                    TypeRef::TEXT,
                    field.row,
                    vec![
                        (PropertyRef::TEXT, Value::from(words)),
                        (PropertyRef::ROLE, enum_value(TextRole::Caption)),
                        (
                            PropertyRef::HORIZONTAL_ALIGNMENT,
                            enum_value(srui_sdk::HorizontalAlignment::Trailing),
                        ),
                    ],
                ),
                // One column of labels, right-aligned to their values.
                Column::op_set_minimum_size_for(field.label, srui_sdk::Size::new(width, 0.0)),
                Column::op_set_maximum_size_for(
                    field.label,
                    srui_sdk::Size::new(width, f64::from(u16::MAX)),
                ),
                text(field.value, field.row, TextRole::Body),
            ]
        };
        for (index, words) in window::INSPECTOR_FIELD_LABELS.into_iter().enumerate() {
            operations.extend(field_row(
                window::inspector_field(index),
                window::INSPECTOR_FIELDS,
                words,
                FIELD_LABEL_WIDTH,
            ));
        }
        operations.push(node(
            window::HISTORY_GROUP,
            TypeRef::COLUMN,
            crate::INSPECTOR,
            vec![
                label(window::HISTORY_HEADING_TEXT),
                spacing(SpacingRole::Tight),
                fill.clone(),
                // A secondary group: its graphs are plain trend lines.
                importance(srui_sdk::Importance::DeEmphasized),
            ],
        ));
        operations.push(caption(
            window::HISTORY_HEADING,
            window::HISTORY_GROUP,
            window::HISTORY_HEADING_TEXT,
        ));
        // Over the graphs, under the title's line with the button: where that
        // is off, why is right there.
        operations.push(caption(window::HISTORY_CAPTION, window::HISTORY_GROUP, ""));
        for (row, line, words, spacer, value) in [
            (
                window::HISTORY_CPU_ROW,
                window::HISTORY_CPU_LABEL,
                window::HISTORY_CPU_TEXT,
                window::HISTORY_CPU_SPACER,
                window::HISTORY_CPU_VALUE,
            ),
            (
                window::HISTORY_RESIDENT_ROW,
                window::HISTORY_RESIDENT_LABEL,
                window::HISTORY_RESIDENT_TEXT,
                window::HISTORY_RESIDENT_SPACER,
                window::HISTORY_RESIDENT_VALUE,
            ),
        ] {
            operations.push(node(
                row,
                TypeRef::ROW,
                window::HISTORY_GROUP,
                vec![spacing(SpacingRole::Tight)],
            ));
            operations.push(caption(line, row, words));
            operations.push(node(spacer, TypeRef::SPACER, row, vec![grow.clone()]));
            operations.push(text(value, row, TextRole::Body));
        }
        // Filled, with the line of their title, by `recorded`, below.
        operations.push(move_to(crate::TAG_TOGGLE, window::INSPECTOR_ACTIONS));
        // Terminate… opens the Terminate sheet: collapsed until the action
        // controls exist, and then enabled exactly when Prepare is.
        operations.push(node(
            window::INSPECTOR_TERMINATE,
            TypeRef::BUTTON,
            window::INSPECTOR_ACTIONS,
            vec![
                label("Terminate…"),
                (PropertyRef::ENABLED, Value::Bool(false)),
                hidden.clone(),
            ],
        ));

        // Disks and Network: one summary line in the page's first row, and
        // the table beside the inspector of the selected device.
        let mut parked_lines = Vec::new();
        for panel in [Panel::Disk, Panel::Network] {
            let page = window::device_page(panel).expect("a device panel");
            let extra = window::device_inspector(panel).expect("a device panel");
            let (title, table, noun) = match panel {
                Panel::Network => (
                    Page::Network.title(),
                    crate::network::NETWORK_TABLE,
                    "interface",
                ),
                _ => (Page::Disks.title(), crate::disks::DISK_TABLE, "disk"),
            };
            operations.push(node(
                page.page,
                TypeRef::COLUMN,
                window::PAGES,
                vec![label(title), spacing(SpacingRole::Tight), fill.clone()],
            ));
            // The page's first child, aligned to its trailing edge, as the
            // Find row is: a client draws it on the tab strip's line.
            operations.push(node(
                extra.summary_row,
                TypeRef::ROW,
                page.page,
                vec![spacing(SpacingRole::Normal), trailing.clone()],
            ));
            operations.push(text(page.status, extra.summary_row, TextRole::Status));
            operations.push(node(
                page.split,
                TypeRef::SPLIT,
                page.page,
                vec![
                    (
                        PropertyRef::LABEL,
                        Value::String(format!("{title} and inspector")),
                    ),
                    help(SPLIT_DESCRIPTION),
                    (PropertyRef::SPLIT_AXIS, enum_value(SplitAxis::SideBySide)),
                    grow.clone(),
                ],
            ));
            operations.push(move_to(table, page.split));
            operations.push(node(
                page.inspector,
                TypeRef::SCROLL,
                page.split,
                vec![
                    (
                        PropertyRef::LABEL,
                        Value::String(format!("{} inspector", window::capitalized(noun))),
                    ),
                    grow.clone(),
                ],
            ));
            operations.push(Column::op_set_minimum_size_for(
                page.inspector,
                srui_sdk::Size::new(INSPECTOR_MIN_WIDTH, 0.0),
            ));
            operations.push(node(
                page.column,
                TypeRef::COLUMN,
                page.inspector,
                vec![
                    (
                        PropertyRef::LABEL,
                        Value::String(format!("Selected {noun}")),
                    ),
                    help(device_inspector_description(panel)),
                    spacing(SpacingRole::Tight),
                    fill.clone(),
                    (
                        PropertyRef::PADDING_ROLE,
                        enum_value(srui_sdk::PaddingRole::Normal),
                    ),
                ],
            ));
            // The inspector, like the process inspector (PX-073-G15, second
            // round): the device's name, what it is and whether the host
            // total counts it, label/value rows, then Activity: a heading
            // and the graph, whose own key names each series beside its
            // figure. The sentences that said the same are not shown.
            operations.push(text(page.name, page.column, TextRole::Heading));
            operations.push(caption(extra.subtitle, page.column, ""));
            operations.push(node(
                extra.fields,
                TypeRef::COLUMN,
                page.column,
                vec![
                    label("Details"),
                    spacing(SpacingRole::Tight),
                    fill.clone(),
                    hidden.clone(),
                ],
            ));
            for (index, words) in extra.labels.iter().enumerate() {
                operations.extend(field_row(
                    extra.field(index),
                    extra.fields,
                    words,
                    DEVICE_FIELD_LABEL_WIDTH,
                ));
            }
            for line in [page.kind, page.identity, page.totals, page.baseline] {
                parked_lines.push(text(line, window::PARKED, TextRole::Caption));
            }
            parked_lines.push(text(page.figures, window::PARKED, TextRole::Body));
            operations.push(node(
                page.activity,
                TypeRef::COLUMN,
                page.column,
                vec![
                    label("Activity"),
                    spacing(SpacingRole::Tight),
                    fill.clone(),
                    importance(srui_sdk::Importance::DeEmphasized),
                    hidden.clone(),
                ],
            ));
            operations.push(caption(page.heading, page.activity, "Activity"));
            // A device is selected in its table for its page's inspector,
            // and each table has a focus shortcut (PX-073-G03). The
            // selection is local presentation state the client reports
            // (§22.5); the server resolves it against the rows it published.
            operations.push(Operation::set_property(
                table,
                PropertyRef::SELECTION_MODE,
                enum_value(SelectionMode::Single),
            ));
            operations.push(Operation::set_property(
                table,
                PropertyRef::GROW,
                TABLE_SHARE,
            ));
            // What a dash in a cell is (`devtable::NOT_REPORTED_CELL`).
            let described = ui
                .get_node(table)
                .and_then(|node| node.get_property(PropertyRef::ACCESSIBLE_DESCRIPTION))
                .and_then(Value::as_string)
                .unwrap_or_default()
                .to_string();
            operations.push(Operation::set_property(
                table,
                PropertyRef::ACCESSIBLE_DESCRIPTION,
                format!("{described}{}", crate::devtable::NOT_REPORTED_HELP),
            ));
            operations.push(Column::op_set_minimum_size_for(
                table,
                srui_sdk::Size::new(0.0, PROCESS_TABLE_MIN_HEIGHT),
            ));
        }
        // Recorded (PX-073-G20), Alerts and Explanations: pages that have a
        // tab where srtop was started with what they show.
        for page in [Page::Recorded, Page::Alerts, Page::Explanations] {
            operations.push(node(
                page.node(),
                TypeRef::COLUMN,
                window::PAGES,
                vec![
                    label(page.title()),
                    spacing(SpacingRole::Tight),
                    fill.clone(),
                    hidden.clone(),
                ],
            ));
        }
        // What the window does not show, and the hidden panels' container:
        // a page that never has a tab. A collapsed page is never shown and
        // sizes nothing, where a collapsed child of the shell's column would
        // hold that column to its longest line.
        operations.push(node(
            window::PARKED,
            TypeRef::COLUMN,
            window::PAGES,
            vec![label("Not shown in this window"), hidden.clone()],
        ));
        for parked in PARKED_NODES {
            operations.push(move_to(parked, window::PARKED));
        }
        // The Find row's old leading spacer, and the device inspectors'
        // sentences, which their rows state now: kept for what reads them
        // by node (assistive technology, the release gate), never shown.
        operations.push(node(
            window::FIND_SPACER,
            TypeRef::SPACER,
            window::PARKED,
            Vec::new(),
        ));
        operations.extend(parked_lines);
        // The inspector's three sentences: its rows state what they state.
        for sentence in [
            crate::INSPECTOR_PROCESS,
            crate::INSPECTOR_DETAILS,
            crate::INSPECTOR_METRICS,
        ] {
            operations.push(move_to(sentence, window::PARKED));
        }
        operations.push(node(
            PANELS_HIDDEN,
            TypeRef::COLUMN,
            window::PARKED,
            vec![label("Hidden panels"), hidden.clone()],
        ));

        // 4. The status bar.
        operations.push(node(
            window::STATUS_BAR,
            TypeRef::ROW,
            crate::COLUMN,
            vec![
                label("Status"),
                help(window::STATUS_BAR_DESCRIPTION),
                spacing(SpacingRole::Normal),
            ],
        ));
        operations.push(text(
            window::STATUS_LEFT,
            window::STATUS_BAR,
            TextRole::Status,
        ));
        operations.push(node(
            window::STATUS_SPACER,
            TypeRef::SPACER,
            window::STATUS_BAR,
            vec![grow.clone()],
        ));
        operations.push(text(
            window::STATUS_RIGHT,
            window::STATUS_BAR,
            TextRole::Status,
        ));

        // The About dialogs: each card's explanation, and under it the
        // paragraphs that were visible text (window-chrome.md §6.3). In the
        // tree from the start and not presented, so opening one is a scalar
        // visibility commit.
        for panel in Panel::ALL {
            let about = window::about(panel);
            let extra = window::about_extra(panel);
            operations.push(node(
                about.dialog,
                TypeRef::DIALOG,
                crate::COLUMN,
                vec![
                    (
                        PropertyRef::LABEL,
                        Value::String(window::about_label(panel)),
                    ),
                    (PropertyRef::VISIBILITY, enum_value(Visibility::Hidden)),
                ],
            ));
            // A sheet has no title bar: its first line says what it is.
            operations.push(node(
                extra.title,
                TypeRef::TEXT,
                about.dialog,
                vec![
                    (PropertyRef::TEXT, Value::String(window::about_label(panel))),
                    (PropertyRef::ROLE, enum_value(ABOUT_TITLE_ROLE)),
                ],
            ));
            operations.push(chrome::sheet_text_width(extra.title));
            operations.push(node(
                about.text,
                TypeRef::TEXT,
                about.dialog,
                vec![
                    (
                        PropertyRef::TEXT,
                        Value::from(window::card_description(panel)),
                    ),
                    (PropertyRef::ROLE, enum_value(TextRole::Body)),
                ],
            ));
            let paragraphs = match panel {
                Panel::Memory => Some(crate::summary::MEMORY_DETAIL),
                other => other.section(),
            };
            if let Some(paragraphs) = paragraphs {
                operations.push(move_to(paragraphs, about.dialog));
                // A sheet is as wide as its longest line unless the line
                // has a width to wrap at (§10).
                for line in ui.children_of(paragraphs).unwrap_or_default() {
                    if ui.get_node(*line).map(|node| node.node_type) == Some(TypeRef::TEXT) {
                        operations.push(chrome::sheet_text_width(*line));
                    }
                }
            }
            operations.push(chrome::sheet_text_width(about.text));
            operations.push(chrome::sheet_width(about.dialog));
            // Done at the right of the sheet's last row, as in every sheet.
            operations.push(node(
                extra.buttons,
                TypeRef::ROW,
                about.dialog,
                vec![spacing(SpacingRole::Normal)],
            ));
            operations.push(node(
                extra.spacer,
                TypeRef::SPACER,
                extra.buttons,
                vec![grow.clone()],
            ));
            operations.push(node(
                about.done,
                TypeRef::BUTTON,
                extra.buttons,
                vec![
                    label("Done"),
                    (
                        PropertyRef::SHORTCUT,
                        Value::from(srui_sdk::Dialog::DEFAULT_SHORTCUT),
                    ),
                ],
            ));
        }

        operations.extend(crate::recorded::create_operations());
        operations.push(Operation::set_property(
            window::PAGE_RECORDED,
            PropertyRef::ACCESSIBLE_DESCRIPTION,
            crate::recorded::PAGE_DESCRIPTION,
        ));

        for operation in &operations {
            ui.apply_op(operation)?;
        }
        // Follow selected process is not part of this window (PX-073-G20):
        // its controls are deleted, so nothing can turn it on unseen.
        for control in [
            crate::FOLLOW_TOGGLE,
            crate::FOLLOW_STATUS,
            crate::FOLLOW_ROW,
        ] {
            ui.apply_op(&Operation::delete_node(control))?;
        }
        // Everything else the shell's column still holds is a command row
        // or a status line the toolbar, the menus and the sheets replace:
        // not shown, in the order it was, and then the panel layout
        // controls (PX-073-G03).
        let placed = |node: &NodeId| {
            PARKED_NODES.contains(node)
                || [
                    crate::summary::MEMORY_DETAIL,
                    crate::disks::DISKS,
                    crate::network::NETWORK,
                    crate::TABLE,
                    crate::TREE,
                    crate::INSPECTOR,
                ]
                .contains(node)
        };
        for node in shell
            .iter()
            .filter(|node| !placed(node) && **node != crate::FOLLOW_ROW)
        {
            ui.apply_op(&move_to(*node, window::PARKED))?;
        }
        let layout = PanelLayout::default();
        for operation in create_layout_controls(&layout) {
            ui.apply_op(&operation)?;
        }
        // The toolbar, the menus and the sheets (PX-073-G14). Each command's
        // shortcut moves to its menu item first: a shortcut has one node.
        for (_, control, _) in chrome::SHORTCUTS {
            let held = ui
                .get_node(control)
                .is_some_and(|node| node.has_property(PropertyRef::SHORTCUT));
            if held {
                ui.apply_op(&Operation::clear_property(control, PropertyRef::SHORTCUT))?;
            }
        }
        for operation in chrome::create_operations()
            .into_iter()
            .chain(crate::recorded::create_menu_items())
        {
            ui.apply_op(&operation)?;
        }
        // The fields keep their node, handler and text: the filter field is
        // the toolbar's search field, and the interval field with its status
        // line is the Update Interval sheet's.
        ui.apply_op(&Operation::set_property(
            crate::FILTER_INPUT,
            PropertyRef::ROLE,
            enum_value(srui_sdk::InputRole::Search),
        ))?;
        ui.apply_op(&move_to(crate::FILTER_INPUT, chrome::TOOLBAR))?;
        for (index, line) in [crate::INTERVAL_INPUT, crate::SAMPLING_STATUS]
            .into_iter()
            .enumerate()
        {
            // Under the sheet's first line, above its buttons.
            ui.apply_op(&Operation::move_node(
                line,
                Some(chrome::INTERVAL),
                Some(index + 1),
            ))?;
        }
        ui.apply_op(&chrome::sheet_text_width(crate::SAMPLING_STATUS))?;
        ui.apply_op(&chrome::sheet_text_width(chrome::TERMINATE_TARGET))?;
        // The Terminate sheet's reason, under its title (PX-073-G21): the
        // action gate says it, and shows it while there is one.
        ui.apply_op(&Operation::create_node(
            window::TERMINATE_NOTE,
            TypeRef::TEXT,
            Some(chrome::TERMINATE),
            Some(1),
            vec![
                (PropertyRef::TEXT, Value::from("")),
                (PropertyRef::ROLE, enum_value(TextRole::Body)),
                (PropertyRef::VISIBILITY, collapsed(false)),
            ],
        ))?;
        ui.apply_op(&chrome::sheet_text_width(window::TERMINATE_NOTE))?;
        // Its line under the question and above the buttons: that this is a
        // test, or why Terminate waits.
        ui.apply_op(&Operation::create_node(
            window::TERMINATE_ASIDE,
            TypeRef::TEXT,
            Some(chrome::TERMINATE),
            Some(3),
            vec![
                (PropertyRef::TEXT, Value::from("")),
                (PropertyRef::ROLE, enum_value(TextRole::Body)),
                (PropertyRef::VISIBILITY, collapsed(false)),
            ],
        ))?;
        ui.apply_op(&chrome::sheet_text_width(window::TERMINATE_ASIDE))?;
        // The Processes page is shown first.
        Tabs::new(window::PAGES).select_page(ui, window::PAGE_PROCESSES)?;

        let profile = Arc::clone(&self.profile);
        profile.transaction(ui, |m| {
            for panel in Panel::ALL {
                let graph = m.create_graph(self.graph_spec(panel))?;
                hint_fallback_height(m, panel.ids().fallback)?;
                let device_graph = match self.device_graph_spec(panel) {
                    Some(spec) => {
                        let fallback = spec.ids.fallback_node;
                        let graph = m.create_graph(spec)?;
                        hint_fallback_height(m, fallback)?;
                        Some(graph)
                    }
                    None => None,
                };
                self.panels.push(PanelState {
                    panel,
                    graph,
                    presentation: Presentation::Compact,
                    series: Vec::new(),
                    devices: Vec::new(),
                    summary: compact_summary(panel),
                    device_graph,
                    device_summary: device_idle_summary(panel),
                    axis_top: None,
                    swap: None,
                });
                self.expand(m, panel)?;
                // Expanded from the start: the summary says its figures are
                // not sampled yet, never the compact text, in this commit.
                self.refresh_summary(m, panel)?;
            }
            if let Some(history) = history {
                self.create_drill(m, history)?;
                self.create_recorded(m, history)?;
            }
            Ok(())
        })
    }

    /// Counts the sample the window's first figures are of as taken at
    /// installation, so they go stale if no scan follows, though no graph
    /// holds an item yet.
    pub(crate) fn adopt_first_sample(&mut self) {
        self.freshness.scanned(0, true, false);
    }

    /// A scan failed and nothing of it was published here.
    pub(crate) fn missed_scan(&mut self, now: Duration) {
        self.unpublished_scan(now, None);
    }

    /// Creates the two history graphs in the inspector's History group,
    /// each under its label, on the history recording's own timeline and
    /// window: CPU share, then resident memory.
    fn create_drill(
        &mut self,
        m: &mut MetricsTxn<'_>,
        history: &History,
    ) -> Result<(), StoreError> {
        let Some(epoch_unix_ms) = history.recording().epoch_unix_ms() else {
            // A recording that began before 1970 has no profile epoch.
            return Ok(());
        };
        let after = |m: &MetricsTxn<'_>, line: NodeId| {
            m.store()
                .children_of(window::HISTORY_GROUP)
                .and_then(|children| children.iter().position(|node| *node == line))
                .map(|index| index + 1)
        };
        let summary = drill_idle_summary();
        let spec =
            |label: &str, ids: GraphIds, child_index: Option<usize>, axis: AxisSpec| GraphSpec {
                parent: window::HISTORY_GROUP,
                child_index,
                ids,
                label: label.to_string(),
                value_description: summary.clone(),
                fallback_label: format!("{label} samples, {FALLBACK_TIME_ZONE_NOTE}"),
                epoch_unix_ms,
                window_ms: history.window_ms(),
                primary_axis: axis,
                secondary_axis: None,
                utc_offset_seconds: 0,
            };
        let index = after(m, window::HISTORY_CPU_ROW);
        let graph = m.create_graph(spec(
            "Selected process CPU history",
            GraphIds::sequential(
                DRILL_GRAPH,
                DRILL_FALLBACK,
                FIRST_MODEL + DRILL_SLOT * MODELS_PER_GRAPH,
            ),
            index,
            process_cpu_axis(ONE_CPU_PERCENT),
        ))?;
        hint_fallback_height(m, DRILL_FALLBACK)?;
        let index = after(m, window::HISTORY_RESIDENT_ROW);
        let resident_graph = m.create_graph(spec(
            "Selected process resident memory history",
            GraphIds::sequential(
                window::DRILL_RESIDENT_GRAPH,
                window::DRILL_RESIDENT_FALLBACK,
                FIRST_MODEL + DRILL_RESIDENT_SLOT * MODELS_PER_GRAPH,
            ),
            index,
            // A process has no total of its own: from zero to its data.
            AxisSpec::zero_based(Unit::Bytes),
        ))?;
        hint_fallback_height(m, window::DRILL_RESIDENT_FALLBACK)?;
        self.drill = Some(ProcessGraphs {
            subjects: Subjects::Selected,
            graph,
            resident_graph,
            shown: Vec::new(),
            summaries: [summary.clone(), summary],
            marked: Vec::new(),
            tops: [Some(ONE_CPU_PERCENT), None],
            who: None,
            state: Default::default(),
            compared: 0,
        });
        Ok(())
    }

    /// Creates the two graphs of every place of the Recorded page (PX-073-G20)
    /// in its row, on the history recording's own timeline and window, and
    /// empty. They are never removed: what is recorded there next is another
    /// series of the same two.
    fn create_recorded(
        &mut self,
        m: &mut MetricsTxn<'_>,
        history: &History,
    ) -> Result<(), StoreError> {
        let Some(epoch_unix_ms) = history.recording().epoch_unix_ms() else {
            return Ok(());
        };
        let summaries = ProcessSeries::ALL.map(|series| recorded_summary(series, None, 0, 0));
        for slot in 0..MAX_RECORDINGS {
            let ids = crate::recorded::entry(slot);
            let mut create = |series: ProcessSeries| {
                let cell = match series {
                    ProcessSeries::CpuShare => ids.cpu,
                    ProcessSeries::Resident => ids.resident,
                };
                let label = recorded_graph_label(series, None);
                let model = RECORDED_SLOT_BASE + (2 * slot + series.index()) as u64;
                let graph = m.create_graph(GraphSpec {
                    parent: cell.column,
                    child_index: None,
                    ids: GraphIds::sequential(
                        cell.graph,
                        cell.fallback,
                        FIRST_MODEL + model * MODELS_PER_GRAPH,
                    ),
                    value_description: summaries[series.index()].clone(),
                    fallback_label: recorded_table_label(&label),
                    label,
                    epoch_unix_ms,
                    window_ms: history.window_ms(),
                    primary_axis: match series {
                        ProcessSeries::CpuShare => process_cpu_axis(ONE_CPU_PERCENT),
                        ProcessSeries::Resident => AxisSpec::zero_based(Unit::Bytes),
                    },
                    secondary_axis: None,
                    utc_offset_seconds: 0,
                })?;
                m.apply(Column::op_set_minimum_size_for(
                    cell.fallback,
                    srui_sdk::Size::new(0.0, RECORDED_FALLBACK_MIN_HEIGHT),
                ))?;
                Ok::<_, StoreError>(graph)
            };
            let graph = create(ProcessSeries::CpuShare)?;
            let resident_graph = create(ProcessSeries::Resident)?;
            self.recorded.push(ProcessGraphs {
                subjects: Subjects::Recorded(slot),
                graph,
                resident_graph,
                shown: Vec::new(),
                summaries: summaries.clone(),
                marked: Vec::new(),
                tops: [Some(ONE_CPU_PERCENT), None],
                who: None,
                state: Default::default(),
                compared: 0,
            });
        }
        Ok(())
    }

    /// Creates the drill-down when the history was turned on after the
    /// dashboard was installed.
    pub fn enable_drill(
        &mut self,
        session: &Session,
        history: &History,
    ) -> Result<(), SessionError> {
        if self.drill.is_some() {
            return Ok(());
        }
        let mut staged = self.clone();
        let profile = Arc::clone(&self.profile);
        session.transaction(|ui| {
            profile.transaction(ui, |m| {
                staged.create_drill(m, history)?;
                staged.create_recorded(m, history)
            })
        })?;
        *self = staged;
        Ok(())
    }

    fn aggregate_spec(&self, aggregate: Aggregate) -> SeriesSpec {
        let (subject_key, subject_label) = aggregate.subject();
        SeriesSpec {
            key: aggregate.key().to_string(),
            label: aggregate.label().to_string(),
            axis: SeriesAxis::Primary,
            kind: if aggregate.is_rate() {
                SampleKind::Interval
            } else {
                SampleKind::Instant
            },
            interval_ms: self.interval_ms,
            subject_key: subject_key.to_string(),
            subject_label: subject_label.to_string(),
            unit: aggregate.unit(),
            denominator: aggregate.denominator().map(str::to_string),
        }
    }

    /// Adds the panel's aggregate series (empty: a history starts when the
    /// panel is expanded) and shows its body.
    fn expand(&mut self, m: &mut MetricsTxn<'_>, panel: Panel) -> Result<(), StoreError> {
        // Swap joins the Memory graph with the first sample that says swap
        // is configured ([`shape_memory_graph`]), never before.
        let specs: Vec<(Aggregate, SeriesSpec)> = panel
            .aggregates()
            .iter()
            .filter(|aggregate| {
                !(SWAP_SERIES_ONLY_WHEN_CONFIGURED && **aggregate == Aggregate::SwapUsed)
            })
            .map(|aggregate| (*aggregate, self.aggregate_spec(*aggregate)))
            .collect();
        let state = &mut self.panels[panel.index()];
        for (aggregate, spec) in specs {
            let id = m.add_series(&state.graph, spec.clone())?;
            state
                .series
                .push(Tracked::new(id, Source::Aggregate(aggregate), spec));
        }
        state.presentation = Presentation::Expanded;
        Ok(())
    }

    /// Removes every series of the panel (its history is discarded) and its
    /// devices, shown or pending.
    fn compact(&mut self, m: &mut MetricsTxn<'_>, panel: Panel) -> Result<(), StoreError> {
        if let Some(slot) = device_slot(panel) {
            self.pending[slot].clear();
        }
        let state = &mut self.panels[panel.index()];
        let (graph, device_graph) = (&state.graph, &state.device_graph);
        for tracked in state.series.drain(..) {
            m.remove_series(
                series_graph(graph, device_graph, &tracked.source),
                tracked.id,
            )?;
        }
        state.devices.clear();
        state.presentation = Presentation::Compact;
        state.summary = compact_summary(panel);
        m.set_value_description(&state.graph, state.summary.clone())
    }

    /// Republishes `panel`'s summary when it changed: after an expansion it
    /// says the panel is expanded and not read yet, never the compact text
    /// (audit, Codex review of PR #139).
    fn refresh_summary(&mut self, m: &mut MetricsTxn<'_>, panel: Panel) -> Result<(), StoreError> {
        let (epoch, interval_ms) = (self.epoch_unix_ms, self.interval_ms);
        let state = &mut self.panels[panel.index()];
        let summary = panel_summary(state, epoch, interval_ms);
        if summary != state.summary {
            m.set_value_description(&state.graph, summary.clone())?;
            state.summary = summary;
        }
        Ok(())
    }

    /// The layout the dashboard holds (PX-073-G03): the panels' order,
    /// visibility and presentation, and the series keys of the devices each
    /// device panel shows or waits to show. What a saved view keeps, and
    /// what the controls act on.
    pub fn layout(&self) -> PanelLayout {
        let presentation = Panel::ALL.map(|panel| self.panels[panel.index()].presentation);
        let devices = [Panel::Disk, Panel::Network].map(|panel| self.device_keys(panel));
        PanelLayout::assembled(self.order, self.hidden, presentation, devices)
    }

    /// The layout the dashboard shows: [`Self::layout`] without the devices
    /// that wait to be listed, so its device keys are exactly the device
    /// series the graphs hold.
    pub fn shown_layout(&self) -> PanelLayout {
        let presentation = Panel::ALL.map(|panel| self.panels[panel.index()].presentation);
        let devices = [Panel::Disk, Panel::Network].map(|panel| {
            self.panels[panel.index()]
                .devices
                .iter()
                .filter_map(DeviceRef::subject_key)
                .collect()
        });
        PanelLayout::assembled(self.order, self.hidden, presentation, devices)
    }

    /// What [`PANEL_LAYOUT`]'s accessible description says: the layout shown,
    /// and how many device series wait for their device to be listed
    /// (verification round 1, B1).
    pub fn description(&self) -> String {
        let mut text = self.shown_layout().describe();
        let waiting: usize = self.pending.iter().map(Vec::len).sum();
        if waiting > 0 {
            text.push_str(&format!(
                "; {waiting} device series wait for their device to be listed"
            ));
        }
        text
    }

    /// `target` as it can be shown now: without the device keys `system`'s
    /// complete listing does not hold and the dashboard does not already show
    /// or wait for, which would only be dropped (verification round 1, B1:
    /// a request naming a gone device is the layout it leads to, so applying
    /// it again commits nothing).
    fn reachable(&self, target: &PanelLayout, system: Option<&SystemSample>) -> PanelLayout {
        let Some(system) = system else {
            return target.clone();
        };
        let mut reachable = target.clone();
        for panel in [Panel::Disk, Panel::Network] {
            let held = self.device_keys(panel);
            for key in target.devices(panel) {
                if !held.contains(key) && matches!(lookup(panel, key, system), Lookup::Gone) {
                    reachable = reachable.without_device(panel, key);
                }
            }
        }
        reachable
    }

    /// The series keys of the devices `panel` shows, then those it waits
    /// for.
    fn device_keys(&self, panel: Panel) -> Vec<String> {
        let shown = self.panels[panel.index()]
            .devices
            .iter()
            .filter_map(DeviceRef::subject_key);
        let pending = device_slot(panel)
            .map(|slot| self.pending[slot].clone())
            .unwrap_or_default();
        shown.chain(pending).collect()
    }

    /// Whether `panel` is shown (not in the collapsed container).
    pub fn is_shown(&self, panel: Panel) -> bool {
        !self.hidden[panel.index()]
    }

    /// The series keys a layout asked `panel` to show that no sample has
    /// listed yet (PX-073-G03).
    pub fn pending_devices(&self, panel: Panel) -> &[String] {
        device_slot(panel).map_or(&[], |slot| self.pending[slot].as_slice())
    }

    /// Makes `target` the layout (PX-073-G03): the one path every panel
    /// control, every device table's selection and every saved-view apply
    /// takes, as the window shows it ([`PanelLayout::as_shown`]). One
    /// transaction of the panels' and their control rows' `MOVE_NODE`s into
    /// the graph band and the collapsed container, the bodies' and buttons'
    /// visibility, label and enablement, and the series a device change
    /// adds or removes; never a node created
    /// or deleted, and nothing about the selection, the filter, the rows or
    /// any series another panel shows. A device `target` names is shown when
    /// `system` (the latest accepted sample) lists that instance, waits for
    /// a sample when the listing failed or none was taken yet, and is
    /// dropped when a complete listing does not hold it. Returns whether
    /// anything was committed: a target that leads to the layout already
    /// held (a gone device's key dropped) commits nothing.
    pub fn set_layout(
        &mut self,
        session: &Session,
        target: &PanelLayout,
        system: Option<&SystemSample>,
    ) -> Result<bool, SessionError> {
        let from = self.layout();
        // A device a complete listing no longer holds is dropped before the
        // one shown is chosen, so a saved second device is not lost to a
        // gone first one.
        let target = self.reachable(target, system).as_shown();
        if target == from {
            return Ok(false);
        }
        let mut staged = self.clone();
        let profile = Arc::clone(&self.profile);
        session.transaction(|ui| {
            arrange(ui, &from, &target)?;
            staged.order = target.order();
            staged.hidden = Panel::ALL.map(|panel| !target.is_shown(panel));
            profile.transaction(ui, |m| {
                for panel in Panel::ALL {
                    match (staged.presentation(panel), target.presentation(panel)) {
                        (Presentation::Compact, Presentation::Expanded) => {
                            staged.expand(m, panel)?;
                            staged.refresh_summary(m, panel)?;
                        }
                        (Presentation::Expanded, Presentation::Compact) => {
                            staged.compact(m, panel)?;
                        }
                        _ => {}
                    }
                }
                for panel in [Panel::Disk, Panel::Network] {
                    staged.adopt_devices(m, panel, target.devices(panel), system)?;
                }
                // The buttons and the description follow the layout now
                // held and shown, after the devices were adopted.
                for operation in staged.control_operations() {
                    m.apply(operation)?;
                }
                staged.refresh_device_summaries(m)
            })
        })?;
        *self = staged;
        Ok(true)
    }

    /// Makes `panel` show exactly the devices `wanted` names: releases the
    /// others, shows each listed one, and waits for the rest (see
    /// [`Self::set_layout`]).
    fn adopt_devices(
        &mut self,
        m: &mut MetricsTxn<'_>,
        panel: Panel,
        wanted: &[String],
        system: Option<&SystemSample>,
    ) -> Result<(), StoreError> {
        let slot = device_slot(panel).expect("a device panel");
        let unwanted: Vec<DeviceRef> = self.panels[panel.index()]
            .devices
            .iter()
            .filter(|device| {
                device
                    .subject_key()
                    .is_none_or(|key| !wanted.contains(&key))
            })
            .cloned()
            .collect();
        for device in &unwanted {
            self.release(m, panel, device)?;
        }
        self.pending[slot].retain(|key| wanted.contains(key));
        for key in wanted {
            if self.device_keys(panel).contains(key) {
                continue;
            }
            match system.map(|system| lookup(panel, key, system)) {
                Some(Lookup::Listed(device, name)) => self.add_device(m, device, &name)?,
                Some(Lookup::Gone) => {}
                Some(Lookup::Unread) | None => self.pending[slot].push(key.clone()),
            }
        }
        Ok(())
    }

    /// Shows the devices a layout is waiting for that `system` lists, and
    /// forgets those a complete listing does not hold (PX-073-G03): a saved
    /// device is restored only when the same instance is listed again.
    fn resolve_pending(
        &mut self,
        m: &mut MetricsTxn<'_>,
        system: &SystemSample,
    ) -> Result<(), StoreError> {
        for panel in [Panel::Disk, Panel::Network] {
            let slot = device_slot(panel).expect("a device panel");
            if self.pending[slot].is_empty() {
                continue;
            }
            for key in std::mem::take(&mut self.pending[slot]) {
                match lookup(panel, &key, system) {
                    Lookup::Listed(device, name) => self.add_device(m, device, &name)?,
                    Lookup::Gone => {}
                    Lookup::Unread => self.pending[slot].push(key),
                }
            }
        }
        Ok(())
    }

    /// Adds `device`'s two series (named `name` now) to its panel's graph.
    /// Labels whose fallback cells would read like another series' are told
    /// apart by a tag from the device's identity, as a rename's are
    /// ([`free_label`]; Codex review of PR #139).
    fn add_device(
        &mut self,
        m: &mut MetricsTxn<'_>,
        device: DeviceRef,
        name: &str,
    ) -> Result<(), StoreError> {
        let panel = device.panel();
        let subject_key = device
            .subject_key()
            .ok_or_else(|| inconsistent("a device series without a stable identity"))?;
        let interval_ms = self.interval_ms;
        let state = &mut self.panels[panel.index()];
        // The cells of the graph the device's series join: the page
        // inspector's, which holds device series only.
        let apart = state.device_graph.is_some();
        let mut taken: HashSet<String> = state
            .series
            .iter()
            .filter(|tracked| !apart || matches!(tracked.source, Source::Device(..)))
            .map(|tracked| series_cell(&tracked.spec.label))
            .collect();
        let labels = device.label_words();
        for (direction, word) in device.direction_words().into_iter().enumerate() {
            let spec = SeriesSpec {
                key: format!("{subject_key}/{word}"),
                label: free_label(labels[direction], name, &subject_key, &mut taken),
                axis: SeriesAxis::Primary,
                kind: SampleKind::Interval,
                interval_ms,
                subject_key: subject_key.clone(),
                subject_label: subject_label_of(name, &subject_key),
                unit: Unit::BytesPerSecond,
                denominator: None,
            };
            let source = Source::Device(device.clone(), direction);
            let id = m.add_series(state.graph_of(&source), spec.clone())?;
            state.series.push(Tracked::new(id, source, spec));
        }
        state.devices.push(device);
        Ok(())
    }

    /// The label, enablement and description sets that bring every control
    /// to the layout the dashboard holds and shows now; nothing when they
    /// already say it. Every path that changes the layout held or shown
    /// (a control, a saved view, a sample that shows a waiting device or
    /// releases one, the safety net, the server API) ends with these, in its
    /// own transaction (verification round 1, B1).
    fn control_operations(&mut self) -> Vec<Operation> {
        let mut operations = Vec::new();
        let layout = self.layout();
        for ((node, action), published) in PANEL_BUTTONS.iter().zip(self.buttons.iter_mut()) {
            let label = action.label(&layout);
            if label != published.0 {
                operations.push(Operation::set_property(
                    *node,
                    PropertyRef::LABEL,
                    label.clone(),
                ));
            }
            let enabled = action.enabled(&layout);
            if enabled != published.1 {
                operations.push(Operation::set_property(
                    *node,
                    PropertyRef::ENABLED,
                    enabled,
                ));
            }
            *published = (label, enabled);
        }
        let description = self.description();
        if description != self.description {
            operations.push(Operation::set_property(
                PANEL_LAYOUT,
                PropertyRef::ACCESSIBLE_DESCRIPTION,
                description.clone(),
            ));
            self.description = description;
        }
        operations
    }

    /// Republishes each device graph's summary when it changed: after its
    /// device was replaced it names the new one, never the last.
    fn refresh_device_summaries(&mut self, m: &mut MetricsTxn<'_>) -> Result<(), StoreError> {
        let (epoch, interval_ms) = (self.epoch_unix_ms, self.interval_ms);
        for state in &mut self.panels {
            refresh_device_summary(m, state, epoch, interval_ms)?;
        }
        Ok(())
    }

    /// Shows `device`'s own two series in its page's inspector, from the
    /// next sample, bounded by [`MAX_EXPANDED_DEVICES`]; `system` is the
    /// latest accepted sample, which must list the device. A refusal changes
    /// nothing and commits nothing. The user's control is the table's
    /// selection, through [`Self::set_layout`]; this names the refusal for a
    /// server caller.
    pub fn show_device(
        &mut self,
        session: &Session,
        device: DeviceRef,
        system: Option<&SystemSample>,
    ) -> Result<Result<(), DeviceRefusal>, SessionError> {
        let panel = device.panel();
        let slot = device_slot(panel).expect("a device panel");
        let state = &self.panels[panel.index()];
        if state.presentation == Presentation::Compact {
            return Ok(Err(DeviceRefusal::PanelCompact));
        }
        if !self.is_shown(panel) {
            return Ok(Err(DeviceRefusal::PanelHidden));
        }
        // The same instance under another name (a renamed interface, or a
        // row from before the rename) is the same series key (D1).
        if state.devices.contains(&device)
            || state.devices.iter().any(|shown| {
                shown.subject_key().is_some() && shown.subject_key() == device.subject_key()
            })
        {
            return Ok(Err(DeviceRefusal::AlreadyShown));
        }
        let waiting = device
            .subject_key()
            .is_some_and(|key| self.pending[slot].contains(&key));
        if !waiting && state.devices.len() + self.pending[slot].len() >= MAX_EXPANDED_DEVICES {
            return Ok(Err(DeviceRefusal::Limit));
        }
        let Some(subject_key) = device.subject_key() else {
            return Ok(Err(DeviceRefusal::NoStableIdentity));
        };
        let Some((name, _)) = system.and_then(|system| device.readings(system)) else {
            return Ok(Err(DeviceRefusal::NotListed));
        };
        let mut staged = self.clone();
        let profile = Arc::clone(&self.profile);
        session.transaction(|ui| {
            profile.transaction(ui, |m| {
                staged.pending[slot].retain(|key| *key != subject_key);
                staged.add_device(m, device.clone(), &name)?;
                for operation in staged.control_operations() {
                    m.apply(operation)?;
                }
                staged.refresh_device_summaries(m)
            })
        })?;
        *self = staged;
        Ok(Ok(()))
    }

    /// Stops showing `device`'s series and discards them. `false` when it
    /// was not shown.
    pub fn hide_device(
        &mut self,
        session: &Session,
        device: &DeviceRef,
    ) -> Result<bool, SessionError> {
        let panel = device.panel();
        if !self.panels[panel.index()].devices.contains(device) {
            return Ok(false);
        }
        let mut staged = self.clone();
        let profile = Arc::clone(&self.profile);
        session.transaction(|ui| {
            profile.transaction(ui, |m| {
                staged.release(m, panel, device)?;
                for operation in staged.control_operations() {
                    m.apply(operation)?;
                }
                staged.refresh_device_summaries(m)
            })
        })?;
        *self = staged;
        Ok(true)
    }
    fn release(
        &mut self,
        m: &mut MetricsTxn<'_>,
        panel: Panel,
        device: &DeviceRef,
    ) -> Result<(), StoreError> {
        let state = &mut self.panels[panel.index()];
        let mut kept = Vec::with_capacity(state.series.len());
        let (graph, device_graph) = (&state.graph, &state.device_graph);
        for tracked in state.series.drain(..) {
            match &tracked.source {
                Source::Device(shown, _) if shown == device => {
                    m.remove_series(
                        series_graph(graph, device_graph, &tracked.source),
                        tracked.id,
                    )?;
                }
                _ => kept.push(tracked),
            }
        }
        state.series = kept;
        state.devices.retain(|shown| shown != device);
        Ok(())
    }

    /// Applies one read of the host taken at `now` (`system` is `None` for a
    /// scan that produced no sample: a collector error for every series) in
    /// one transaction, with the drill-down brought up to `history`.
    pub fn publish_sample(
        &mut self,
        session: &Session,
        now: Duration,
        interval: Duration,
        system: Option<&SystemSample>,
        history: Option<&History>,
        target: Option<DrillTarget<'_>>,
    ) -> Result<(), SessionError> {
        let profile = Arc::clone(&self.profile);
        let attempt = |staged: &mut Self, release_devices: bool| {
            session.transaction(|ui| {
                profile.transaction(ui, |m| {
                    if release_devices {
                        for panel in Panel::ALL {
                            for device in staged.panels[panel.index()].devices.clone() {
                                staged.release(m, panel, &device)?;
                            }
                        }
                        staged.pending = [Vec::new(), Vec::new()];
                    }
                    staged.record(m, now, interval, system)?;
                    staged.sync_drill(m, interval, history, target)?;
                    // The layout description follows the devices the
                    // sample listed, showed or released (PX-073-G03).
                    for operation in staged.control_operations() {
                        m.apply(operation)?;
                    }
                    Ok(())
                })?;
                staged.follow_newest_fallback_rows(ui)
            })
        };
        let mut staged = self.clone();
        match attempt(&mut staged, false) {
            Ok(()) => {}
            // A refused sample would freeze every graph until it changed.
            // Device series are the only ones whose descriptors follow the
            // host's listing, so a refusal sheds them, with the reason on
            // stderr, and the aggregates and the drill-down go on; the user
            // can show a device again (Codex review of PR #139). Every rule
            // is also kept by construction (completion note's audit table),
            // so this is the net, not the mechanism.
            // lc-debt: sheds every device series, not only the offending
            // one; narrow it if a refusal is ever traced to one device.
            Err(error)
                if self.panels.iter().any(|state| !state.devices.is_empty())
                    || self.pending.iter().any(|keys| !keys.is_empty()) =>
            {
                staged = self.clone();
                match attempt(&mut staged, true) {
                    // Said only once the retry committed (PX-073-G01
                    // verification round 3, W1).
                    Ok(()) => {
                        eprintln!("srtop: device series released after a refused sample: {error}")
                    }
                    Err(retry) => {
                        eprintln!("srtop: sample refused even without device series: {error}");
                        self.unpublished_scan(now, system);
                        return Err(retry);
                    }
                }
            }
            Err(error) => {
                self.unpublished_scan(now, system);
                return Err(error);
            }
        }
        *self = staged;
        Ok(())
    }

    /// A scan whose graphs could not be published: a failed one is one for
    /// the window's figures all the same. An accepted one leaves them as
    /// they were: paused or stale until one is recorded.
    fn unpublished_scan(&mut self, now: Duration, system: Option<&SystemSample>) {
        if system.is_none() {
            let offset = self.offset(now);
            self.freshness.scanned(offset, false, false);
        }
    }

    fn record(
        &mut self,
        m: &mut MetricsTxn<'_>,
        now: Duration,
        interval: Duration,
        system: Option<&SystemSample>,
    ) -> Result<(), StoreError> {
        let offset = self.offset(now);
        self.retime(m, interval_ms(interval))?;
        // A device a saved layout asked for is shown once a sample lists the
        // same instance, and read from this sample on (PX-073-G03).
        if let Some(system) = system {
            self.resolve_pending(m, system)?;
        }
        let rebaseline = self.rebaseline;
        let (epoch, interval_ms) = (self.epoch_unix_ms, self.interval_ms);
        let swap_spec = self.aggregate_spec(Aggregate::SwapUsed);
        let namespace = self.profile.namespace();
        for state in &mut self.panels {
            if state.presentation == Presentation::Compact {
                continue;
            }
            // The Memory card's graph is scaled to the host's memory, and
            // shows swap only where swap is configured.
            if let (Panel::Memory, Some(system)) = (state.panel, system) {
                shape_memory_graph(m, state, system, &swap_spec, namespace)?;
            }
            // A device a complete listing no longer holds releases its
            // series; a failed or incomplete listing keeps them (a gap).
            if let Some(system) = system {
                let gone: Vec<DeviceRef> = state
                    .devices
                    .iter()
                    .filter(|device| device.read(system) == DeviceRead::Gone)
                    .cloned()
                    .collect();
                for device in gone {
                    let ids: Vec<SeriesId> = state
                        .series
                        .iter()
                        .filter(|tracked| {
                            matches!(&tracked.source, Source::Device(shown, _) if *shown == device)
                        })
                        .map(|tracked| tracked.id)
                        .collect();
                    let gone_graph = state.device_graph.as_ref().unwrap_or(&state.graph);
                    for id in &ids {
                        m.remove_series(gone_graph, *id)?;
                    }
                    state.series.retain(|tracked| !ids.contains(&tracked.id));
                    state.devices.retain(|shown| *shown != device);
                }
            }
            // A renamed device keeps its identity and its series; its labels
            // follow the name, told apart from every other series' fallback
            // cell (D1) as `show_device` tells them apart.
            let labels = system.map_or_else(Vec::new, |system| device_labels(state, system));
            let (graph, device_graph) = (&state.graph, &state.device_graph);
            for (index, tracked) in state.series.iter_mut().enumerate() {
                let graph = series_graph(graph, device_graph, &tracked.source);
                if tracked.read_offset(offset).is_none() {
                    continue;
                }
                let reading = match (system, &tracked.source) {
                    (None, _) => Reading::Gap(GapReason::CollectorError),
                    (Some(system), Source::Aggregate(aggregate)) => aggregate.reading(system),
                    (Some(system), Source::Device(device, direction)) => {
                        match device.read(system) {
                            DeviceRead::Read(_, readings) => readings[*direction],
                            DeviceRead::Unread(reason) => Reading::Gap(reason),
                            DeviceRead::Gone => continue,
                        }
                    }
                };
                let reading = match reading {
                    Reading::Sample(_) if rebaseline && tracked.source.is_rate() => {
                        Reading::Gap(GapReason::WarmingUp)
                    }
                    reading => publishable(reading),
                };
                if let Some(Some((label, subject_label))) = labels.get(index) {
                    if *label != tracked.spec.label || *subject_label != tracked.spec.subject_label
                    {
                        tracked.spec.label = label.clone();
                        tracked.spec.subject_label = subject_label.clone();
                        update_descriptor(m, graph, tracked.id, &tracked.spec)?;
                    }
                }
                mark_due_stale(m, graph, tracked, offset)?;
                let Some(at) = tracked.read_offset(offset) else {
                    continue;
                };
                m.record(graph, tracked.id, at, reading)?;
                tracked.wrote(at, reading);
                tracked.last_read = Some(at);
            }
            let summary = panel_summary(state, epoch, interval_ms);
            if summary != state.summary {
                m.set_value_description(&state.graph, summary.clone())?;
                state.summary = summary;
            }
            refresh_device_summary(m, state, epoch, interval_ms)?;
        }
        self.freshness.scanned(offset, system.is_some(), rebaseline);
        if system.is_some() {
            self.rebaseline = false;
        }
        Ok(())
    }

    /// Updates every series' interval when the sampling interval changed
    /// (D3), so staleness and the fallback words follow it.
    fn retime(&mut self, m: &mut MetricsTxn<'_>, interval_ms: u64) -> Result<(), StoreError> {
        if interval_ms == self.interval_ms {
            return Ok(());
        }
        self.interval_ms = interval_ms;
        for state in &mut self.panels {
            let (graph, device_graph) = (&state.graph, &state.device_graph);
            for tracked in &mut state.series {
                tracked.spec.interval_ms = interval_ms;
                let graph = series_graph(graph, device_graph, &tracked.source);
                update_descriptor(m, graph, tracked.id, &tracked.spec)?;
            }
        }
        for graphs in self.drill.iter().chain(&self.recorded) {
            for shown in &graphs.shown {
                for series in ProcessSeries::ALL {
                    let (graph, id) = (graphs.graph_of(series), shown.id(series));
                    let mut spec = drill_spec_of(m.store(), graph, id)?;
                    spec.interval_ms = interval_ms;
                    update_descriptor(m, graph, id, &spec)?;
                }
            }
        }
        Ok(())
    }

    /// Adopts a new sampling interval at once (Codex review of PR #139):
    /// every descriptor's `interval_ms` (D3), the panel and drill-down
    /// summaries, and so every stale deadline, follow the interval the
    /// refresh loop now samples at, not the next sample. Commits nothing
    /// when the interval is unchanged.
    pub fn adopt_interval(
        &mut self,
        session: &Session,
        interval: Duration,
        history: Option<&History>,
        target: Option<DrillTarget<'_>>,
    ) -> Result<(), SessionError> {
        if interval_ms(interval) == self.interval_ms {
            return Ok(());
        }
        let mut staged = self.clone();
        let profile = Arc::clone(&self.profile);
        session.transaction(|ui| {
            profile.transaction(ui, |m| {
                staged.retime(m, interval_ms(interval))?;
                let (epoch, interval_ms) = (staged.epoch_unix_ms, staged.interval_ms);
                for state in &mut staged.panels {
                    let summary = panel_summary(state, epoch, interval_ms);
                    if summary != state.summary {
                        m.set_value_description(&state.graph, summary.clone())?;
                        state.summary = summary;
                    }
                    refresh_device_summary(m, state, epoch, interval_ms)?;
                }
                staged.sync_drill(m, interval, history, target)
            })?;
            staged.follow_newest_fallback_rows(ui)
        })?;
        *self = staged;
        Ok(())
    }

    /// The view paused at `now` (PX-015): every series that records gets a
    /// `paused` gap, and the next read of a rate is a new baseline. The
    /// drill-down takes the history's own pause gaps.
    pub fn pause(
        &mut self,
        session: &Session,
        now: Duration,
        interval: Duration,
        history: Option<&History>,
        target: Option<DrillTarget<'_>>,
    ) -> Result<(), SessionError> {
        let mut staged = self.clone();
        let profile = Arc::clone(&self.profile);
        let published = session.transaction(|ui| {
            profile.transaction(ui, |m| {
                let offset = staged.offset(now);
                let (epoch, interval_ms) = (staged.epoch_unix_ms, staged.interval_ms);
                for state in &mut staged.panels {
                    let (graph, device_graph) = (&state.graph, &state.device_graph);
                    for tracked in &mut state.series {
                        let graph = series_graph(graph, device_graph, &tracked.source);
                        // Strictly after the newest item, as the history's
                        // pause is: a pause in the millisecond of a sample
                        // goes 1 ms after it, never dropped (Codex review of
                        // PR #139). An ongoing pause is not paused again.
                        let at = match tracked.last {
                            Some((_, Reading::Gap(GapReason::Paused))) => continue,
                            Some((last, _)) => offset.max(last + 1),
                            None => offset,
                        };
                        let paused = Reading::Gap(GapReason::Paused);
                        m.record(graph, tracked.id, at, paused)?;
                        tracked.wrote(at, paused);
                    }
                    let summary = panel_summary(state, epoch, interval_ms);
                    if summary != state.summary && state.presentation == Presentation::Expanded {
                        m.set_value_description(&state.graph, summary.clone())?;
                        state.summary = summary;
                    }
                    refresh_device_summary(m, state, epoch, interval_ms)?;
                }
                staged.rebaseline = true;
                staged.freshness.hold = Some(Hold::Paused);
                staged.sync_drill(m, interval, history, target)
            })?;
            staged.follow_newest_fallback_rows(ui)
        });
        if let Err(error) = published {
            // The pause stands though its gaps were refused: nothing goes
            // stale in it, and the next rates span it.
            self.rebaseline = true;
            self.freshness.hold = Some(Hold::Paused);
            return Err(error);
        }
        *self = staged;
        Ok(())
    }

    /// The view was resumed at `now`: the figures stay the ones the pause
    /// held, under `Resuming`, until a scan is recorded here, and go stale if
    /// none is in three intervals.
    pub(crate) fn resume(&mut self, now: Duration) {
        if self.freshness.hold == Some(Hold::Paused) {
            self.freshness.hold = Some(Hold::Resuming(self.offset(now)));
        }
    }

    /// Brings the drill-down up to the history and the inspector's target,
    /// in its own transaction: after a selection changes.
    pub fn publish_drill(
        &mut self,
        session: &Session,
        interval: Duration,
        history: Option<&History>,
        target: Option<DrillTarget<'_>>,
    ) -> Result<(), SessionError> {
        if self.drill.is_none() {
            return Ok(());
        }
        let mut staged = self.clone();
        let profile = Arc::clone(&self.profile);
        session.transaction(|ui| {
            profile.transaction(ui, |m| staged.sync_drill(m, interval, history, target))?;
            staged.follow_newest_fallback_rows(ui)
        })?;
        *self = staged;
        Ok(())
    }

    /// Brings the two pairs of process graphs up to the history: the
    /// selected process's, of its whole `ProcessKey`, and the recordings'.
    fn sync_drill(
        &mut self,
        m: &mut MetricsTxn<'_>,
        interval: Duration,
        history: Option<&History>,
        target: Option<DrillTarget<'_>>,
    ) -> Result<(), StoreError> {
        let Some(history) = history else {
            return Ok(());
        };
        let interval_ms = interval_ms(interval);
        let namespace = self.namespace();
        let epoch = history.recording().epoch_unix_ms().unwrap_or(0);
        if let Some(drill) = &mut self.drill {
            let wanted: Vec<Wanted<'_>> = target
                .and_then(|target| history.get(target.key).map(|entry| (target, entry)))
                .map(|(target, entry)| Wanted {
                    key: target.key,
                    subject_label: drill_subject(target.subject),
                    labels: ProcessSeries::ALL.map(|series| series.label().to_string()),
                    series_keys: ["process/cpu", "process/resident"].map(str::to_string),
                    entry,
                    closed: None,
                })
                .into_iter()
                .collect();
            let newest = drill.sync(m, &wanted, interval_ms, namespace)?;
            let summaries = drill.summaries(history, &newest, interval_ms);
            drill.summarize(m, summaries)?;
        }
        for (slot, graphs) in self.recorded.iter_mut().enumerate() {
            let entry = history
                .recordings()
                .iter()
                .find(|entry| entry.slot() == slot);
            graphs.name(m, entry.map(|entry| entry.history().subject()))?;
            graphs.state = entry.map_or_else(Default::default, |entry| {
                let (state, since) = (entry.state(), entry.history().since_ms());
                let words = crate::recorded::state_line(state, since, epoch);
                (words, entry.is_recording())
            });
            let wanted: Vec<Wanted<'_>> = entry
                .map(|entry| Wanted {
                    key: entry.key(),
                    subject_label: drill_subject(entry.history().subject()),
                    labels: ProcessSeries::ALL.map(|series| series.label().to_string()),
                    series_keys: ["cpu", "resident"]
                        .map(|series| format!("recorded/{}/{series}", slot + 1)),
                    entry: entry.history(),
                    closed: match entry.state() {
                        RecordedState::Recording => None,
                        RecordedState::Stopped(at) | RecordedState::Ended(at, _) => {
                            Some((entry.generation(), at))
                        }
                    },
                })
                .into_iter()
                .collect();
            let newest = graphs.sync(m, &wanted, interval_ms, namespace)?;
            let summaries = graphs.summaries(history, &newest, interval_ms);
            graphs.summarize(m, summaries)?;
        }
        self.state_recorded(m, history)
    }

    /// Has the Recorded page say what its graphs hold, in the commit `m` that
    /// changes them: no client ever shows a graph beside the words for
    /// another. The window's own commits find nothing left to change.
    fn state_recorded(
        &mut self,
        m: &mut MetricsTxn<'_>,
        history: &History,
    ) -> Result<(), StoreError> {
        if self.recorded.is_empty() {
            return Ok(());
        }
        let epoch = history.recording().epoch_unix_ms().unwrap_or(0);
        let until = self.recorded_until();
        self.recorded_axis = crate::recorded::axis_words(history.window_ms(), until, epoch);
        for (node, property, value) in self.recorded_words() {
            if self.window.get(&(node, property)) != Some(&value) {
                m.apply(Operation::set_property(node, property, value.clone()))?;
                self.window.insert((node, property), value);
            }
        }
        Ok(())
    }

    /// Every text of the Recorded page that states its graphs, with its value
    /// for what they hold.
    fn recorded_words(&self) -> Vec<(NodeId, PropertyRef, Value)> {
        let rows = self.recorded.iter().enumerate().map(|(slot, graphs)| {
            let (state, recording) = graphs.state.clone();
            crate::recorded::RowWords {
                subject: graphs.who.clone().unwrap_or_default(),
                state,
                recording,
                figures: self.recorded_figures(slot),
            }
        });
        crate::recorded::graph_targets(&self.recorded_axis, rows)
    }

    /// How long until the earliest `stale` deadline of any series the
    /// dashboard shows, from `now` on the view's monotonic clock: what the
    /// refresh loop's own deadline timer waits for (dashboard.md §5, the
    /// PX-031 pattern). `None` while nothing can go stale.
    pub fn stale_due(&self, now: Duration, history: Option<&History>) -> Option<Duration> {
        self.stale_due_at(history)
            .map(|due| due.saturating_sub(now))
    }

    /// The monotonic instant of the earliest `stale` deadline of any series
    /// the dashboard shows, or `None` while nothing can go stale.
    pub fn stale_due_at(&self, history: Option<&History>) -> Option<Duration> {
        let earliest = self.epoch_mono
            + Duration::from_millis(self.freshness.earliest_stale(self.interval_ms)?);
        let host = self
            .panels
            .iter()
            .flat_map(|state| state.series.iter())
            .filter_map(Tracked::stale_deadline)
            .map(|deadline| self.epoch_mono + Duration::from_millis(deadline));
        let drill = self
            .drill_deadlines(history)
            .into_iter()
            .filter_map(|(_, deadline)| {
                history.map(|history| {
                    history.recording().started_mono() + Duration::from_millis(deadline)
                })
            });
        let figures = self
            .freshness
            .stale_deadline(self.interval_ms)
            .map(|deadline| self.epoch_mono + Duration::from_millis(deadline));
        host.chain(drill)
            .chain(figures)
            .min()
            .map(|due| due.max(earliest))
    }

    /// Whether the figures, and the rows beside them, are out of date at
    /// `now`: `stale` was stated since the newest accepted scan, or is due
    /// ([`Freshness::stale_deadline`]). A failed scan since does not make
    /// them current.
    pub fn figures_stale(&self, now: Duration) -> bool {
        self.freshness.stale_marked
            || self
                .freshness
                .stale_deadline(self.interval_ms)
                .is_some_and(|deadline| deadline <= self.offset(now))
    }

    fn drill_deadlines(&self, history: Option<&History>) -> Vec<(SeriesId, u64)> {
        let Some(history) = history else {
            return Vec::new();
        };
        self.drill
            .iter()
            .chain(&self.recorded)
            .flat_map(|graphs| graphs.stale_deadlines(history, self.interval_ms))
            .collect()
    }

    /// Writes the `stale` gaps due by `now`, at their deadlines, in one
    /// transaction. Returns how many series were marked; a timer that fires
    /// with nothing due commits nothing.
    pub fn mark_stale(
        &mut self,
        session: &Session,
        now: Duration,
        history: Option<&History>,
    ) -> Result<usize, SessionError> {
        let offset = self.offset(now);
        // A series whose pause gap was refused still ends in its last sample:
        // a pause holds it all the same.
        if self
            .freshness
            .earliest_stale(self.interval_ms)
            .is_none_or(|earliest| offset < earliest)
        {
            return Ok(0);
        }
        let host_due = self
            .panels
            .iter()
            .flat_map(|state| state.series.iter())
            .filter_map(Tracked::stale_deadline)
            .any(|deadline| deadline <= offset);
        let drill_now = history.map(|history| history.recording().offset_ms(now));
        let drill_due: Vec<(SeriesId, u64)> = self
            .drill_deadlines(history)
            .into_iter()
            .filter(|(_, deadline)| drill_now.is_some_and(|now| *deadline <= now))
            .collect();
        let figures_due = self
            .freshness
            .stale_deadline(self.interval_ms)
            .is_some_and(|deadline| deadline <= offset);
        if figures_due {
            // Whether or not the graphs' gaps commit: the figures are old.
            self.freshness.outage = Some(GapReason::Stale);
            self.freshness.stale_marked = true;
        }
        if !host_due && drill_due.is_empty() {
            return Ok(0);
        }
        let mut staged = self.clone();
        let namespace = self.namespace();
        let profile = Arc::clone(&self.profile);
        let marked = session.transaction(|ui| {
            let marked = profile.transaction(ui, |m| {
                let mut marked = 0;
                let (epoch, interval_ms) = (staged.epoch_unix_ms, staged.interval_ms);
                for state in &mut staged.panels {
                    let before = marked;
                    let (graph, device_graph) = (&state.graph, &state.device_graph);
                    for tracked in &mut state.series {
                        let graph = series_graph(graph, device_graph, &tracked.source);
                        if mark_due_stale(m, graph, tracked, offset.saturating_add(1))? {
                            marked += 1;
                        }
                    }
                    if marked > before {
                        let summary = panel_summary(state, epoch, interval_ms);
                        if summary != state.summary {
                            m.set_value_description(&state.graph, summary.clone())?;
                            state.summary = summary;
                        }
                        refresh_device_summary(m, state, epoch, interval_ms)?;
                    }
                }
                if let Some(history) = history {
                    for graphs in staged.drill.iter_mut().chain(&mut staged.recorded) {
                        marked +=
                            graphs.mark_stale(m, history, &drill_due, interval_ms, namespace)?;
                    }
                    staged.state_recorded(m, history)?;
                }
                Ok(marked)
            })?;
            staged.follow_newest_fallback_rows(ui)?;
            Ok(marked)
        })?;
        *self = staged;
        Ok(marked)
    }

    /// Keeps each graph's Standard Widget fallback table (metrics-profile.md
    /// §8.2) showing the newest row of its first series (PX-073-G08). The
    /// profile fixes the rows oldest first, series-major (F2), so a client
    /// without the profile would open the table at the oldest sample; the
    /// standard `keep_visible` hint (§6.3) on the fallback `Table` names the
    /// first series' newest row, which the generic renderer scrolls to on
    /// mount and again whenever a commit names a new row. The first series is
    /// the panel's headline figure (CPU busy, memory used, read, receive, the
    /// process's CPU share); later series are one scroll away. A row the hint
    /// already names writes nothing, and a client with the profile suppresses
    /// the fallback, so it never scrolls there.
    ///
    /// The hint is a plain `SET_PROPERTY` naming a row that every replica
    /// holds (the fallback model is never windowed), so it adds no
    /// `MODEL_RESET_RANGE` to the sample's commit.
    fn follow_newest_fallback_rows(&self, ui: &mut UiTransaction) -> Result<(), StoreError> {
        let graphs = self
            .panels
            .iter()
            .flat_map(|state| std::iter::once(&state.graph).chain(&state.device_graph))
            .chain(
                self.drill
                    .iter()
                    .chain(&self.recorded)
                    .flat_map(|graphs| [&graphs.graph, &graphs.resident_graph]),
            );
        for graph in graphs {
            let ids = graph.ids();
            let Some(newest) = ui.get_model(ids.fallback_model).and_then(|model| {
                first_series_newest_row(model.item_count(), |index| model.get_item_by_index(index))
            }) else {
                continue;
            };
            if ui.keep_visible(ids.fallback_node) != Some(newest) {
                ui.set(
                    ids.fallback_node,
                    PropertyRef::KEEP_VISIBLE,
                    Value::ItemId(newest),
                )?;
            }
        }
        Ok(())
    }
}

/// Asks the fallback `Table` of a graph to keep [`FALLBACK_TABLE_MIN_ROWS`]
/// rows in view (PX-073-G08): a standard `minimum_size` layout hint (§10),
/// in the transaction that creates the graph. The profile (S1) fixes the
/// fallback's shape, not its layout hints.
fn hint_fallback_height(m: &mut MetricsTxn<'_>, fallback: NodeId) -> Result<(), StoreError> {
    m.apply(Column::op_set_minimum_size_for(
        fallback,
        srui_sdk::Size::new(0.0, FALLBACK_TABLE_MIN_HEIGHT),
    ))
}

/// The newest row of the first series in a fallback table of `count` rows:
/// the last row of the leading block whose Series cell (F3) is row 0's.
/// Series cells are distinct within a graph (D1), so a block ends exactly where
/// the cell changes. `None` for an empty table or a row that is not the
/// profile's three cells.
fn first_series_newest_row<'a>(
    count: u64,
    row: impl Fn(u64) -> Option<&'a ModelItem>,
) -> Option<ItemId> {
    let series = |item: &'a ModelItem| match &item.value {
        Value::List(cells) => cells.first(),
        _ => None,
    };
    let first = series(row(0)?)?;
    let mut newest = None;
    for index in 0..count {
        let item = row(index)?;
        if series(item)? != first {
            break;
        }
        newest = Some(item.item_id);
    }
    newest
}

/// Writes `tracked`'s `stale` gap at its deadline when the deadline is
/// before `before` (a read at `before`, or the timer at `before - 1`).
fn mark_due_stale(
    m: &mut MetricsTxn<'_>,
    graph: &SeriesGraph,
    tracked: &mut Tracked,
    before: u64,
) -> Result<bool, StoreError> {
    let Some(deadline) = tracked.stale_deadline() else {
        return Ok(false);
    };
    if deadline >= before {
        return Ok(false);
    }
    let marked = m.mark_stale_if_due_after(graph, tracked.id, deadline, tracked.last_success)?;
    // The SDK's deadline is this one by construction: `last_success` is at
    // or after every success held (the writer wrote them all), the interval
    // is the descriptor's (`retime` updates both), and `last` is the newest
    // held item, so the SDK counts from the same success and accepts this
    // offset (Codex review of PR #139). A refusal here is a divergence.
    debug_assert!(marked, "the SDK refused a due stale gap at {deadline}");
    if marked {
        tracked.wrote(deadline, Reading::Gap(GapReason::Stale));
    }
    Ok(marked)
}

/// The descriptor item of `id` and its index in the graph's `SeriesSet`.
fn descriptor(
    store: &SemanticStore,
    graph: &SeriesGraph,
    id: SeriesId,
) -> Result<(u64, ModelItem), StoreError> {
    let model = store
        .get_model(graph.ids().series_set)
        .ok_or_else(|| inconsistent("the series set is missing"))?;
    (0..model.item_count())
        .find_map(|index| {
            model
                .get_item_by_index(index)
                .filter(|item| item.item_id.get() == id.0)
                .map(|item| (index, item.clone()))
        })
        .ok_or_else(|| inconsistent("a shown series has no descriptor"))
}

fn inconsistent(detail: &str) -> StoreError {
    StoreError::OperationError(format!("dashboard state is inconsistent: {detail}"))
}

fn property(item: &ModelItem, property: PropertyRef) -> Option<&Value> {
    item.properties.get(&property)
}

/// The spec a drill-down descriptor holds now: its labels and interval,
/// read back so an update changes only what D3 allows.
fn drill_spec_of(
    store: &SemanticStore,
    graph: &SeriesGraph,
    id: SeriesId,
) -> Result<SeriesSpec, StoreError> {
    let ns = namespace_of(store, graph)?;
    let (_, item) = descriptor(store, graph, id)?;
    let text = |local: u32| match property(&item, ns.prop(local)) {
        Some(Value::String(text)) => Ok(text.clone()),
        _ => Err(inconsistent("a descriptor lacks a string property")),
    };
    let token = |local: u32| match property(&item, ns.prop(local)) {
        Some(Value::EnumToken(token)) => Ok(token.to_string()),
        Some(Value::String(token)) => Ok(token.clone()),
        _ => Err(inconsistent("a descriptor lacks a token")),
    };
    let interval_ms = match property(&item, ns.prop(props::INTERVAL_MS)) {
        Some(Value::UnsignedInt(ms)) => *ms,
        _ => return Err(inconsistent("a descriptor lacks its interval")),
    };
    Ok(SeriesSpec {
        key: text(props::SERIES_KEY)?,
        label: text(props::SERIES_LABEL)?,
        axis: SeriesAxis::from_token(&token(props::SERIES_AXIS)?)
            .ok_or_else(|| inconsistent("axis"))?,
        kind: SampleKind::from_token(&token(props::SAMPLE_KIND)?)
            .ok_or_else(|| inconsistent("kind"))?,
        interval_ms,
        subject_key: text(props::SUBJECT_KEY)?,
        subject_label: text(props::SUBJECT_LABEL)?,
        unit: Unit::from_token(&token(props::UNIT)?).ok_or_else(|| inconsistent("unit"))?,
        denominator: text(props::DENOMINATOR).ok(),
    })
}

/// The profile namespace a graph's node types are in.
fn namespace_of(
    store: &SemanticStore,
    graph: &SeriesGraph,
) -> Result<MetricsNamespace, StoreError> {
    let node = store
        .get_node(graph.node())
        .ok_or_else(|| inconsistent("the graph node is missing"))?;
    Ok(MetricsNamespace::new(node.node_type.namespace_id))
}

/// Rewrites `id`'s descriptor with `spec`'s labels, denominator and
/// interval: a `MODEL_UPDATE` of the series set, which rule D3 admits only
/// when nothing else changes (the series id, key, unit, axis, kind, subject
/// and slot stay).
fn update_descriptor(
    m: &mut MetricsTxn<'_>,
    graph: &SeriesGraph,
    id: SeriesId,
    spec: &SeriesSpec,
) -> Result<(), StoreError> {
    let ns = namespace_of(m.store(), graph)?;
    let (index, mut item) = descriptor(m.store(), graph, id)?;
    let updates = [
        (props::SERIES_LABEL, Some(Value::String(spec.label.clone()))),
        (
            props::SUBJECT_LABEL,
            Some(Value::String(spec.subject_label.clone())),
        ),
        (
            props::INTERVAL_MS,
            Some(Value::UnsignedInt(spec.interval_ms)),
        ),
        (
            props::DENOMINATOR,
            spec.denominator.clone().map(Value::String),
        ),
    ];
    let before = item.properties.clone();
    for (local, value) in updates {
        match value {
            Some(value) => item.properties.insert(ns.prop(local), value),
            None => item.properties.remove(&ns.prop(local)),
        };
    }
    if before == item.properties {
        return Ok(());
    }
    m.apply(Operation::ModelUpdate {
        id: graph.ids().series_set,
        index: Some(index),
        items: vec![item],
    })
}

/// The model that holds the samples of `id`.
fn samples_of(
    store: &SemanticStore,
    graph: &SeriesGraph,
    id: SeriesId,
) -> Result<ModelId, StoreError> {
    let ns = namespace_of(store, graph)?;
    let (_, item) = descriptor(store, graph, id)?;
    match property(&item, ns.prop(props::SAMPLES_MODEL)) {
        Some(Value::UnsignedInt(slot)) => Ok(ModelId::new(*slot)),
        _ => Err(inconsistent("a descriptor names no slot")),
    }
}

/// Where the fallback rows of `id` begin and how many it has: the newest
/// [`MAX_FALLBACK_SAMPLES`] items of each series, one series after the other
/// in the descriptors' order (F2).
fn fallback_block(
    store: &SemanticStore,
    graph: &SeriesGraph,
    id: SeriesId,
) -> Result<(u64, u64), StoreError> {
    let (at, _) = descriptor(store, graph, id)?;
    let set = store
        .get_model(graph.ids().series_set)
        .ok_or_else(|| inconsistent("the series set is missing"))?;
    let rows = |index: u64| {
        let series = set
            .get_item_by_index(index)
            .ok_or_else(|| inconsistent("the series set is not dense"))?;
        let model = samples_of(store, graph, SeriesId(series.item_id.get()))?;
        let samples = store.get_model(model).map_or(0, |model| model.item_count());
        Ok::<u64, StoreError>(samples.min(MAX_FALLBACK_SAMPLES as u64))
    };
    let start = (0..at).map(rows).sum::<Result<u64, _>>()?;
    Ok((start, rows(at)?))
}

/// Gives the fallback rows of `id` the name its descriptor has now (F3): the
/// at most [`MAX_FALLBACK_SAMPLES`] rows, in place, and none of the samples.
fn relabel_fallback(
    m: &mut MetricsTxn<'_>,
    graph: &SeriesGraph,
    id: SeriesId,
) -> Result<(), StoreError> {
    let ns = namespace_of(m.store(), graph)?;
    let (_, item) = descriptor(m.store(), graph, id)?;
    let cell = match property(&item, ns.prop(props::SERIES_LABEL)) {
        Some(Value::String(label)) => Value::String(series_cell(label)),
        _ => return Err(inconsistent("a descriptor has no label")),
    };
    let (start, count) = fallback_block(m.store(), graph, id)?;
    let rows = m
        .store()
        .get_model(graph.ids().fallback_model)
        .ok_or_else(|| inconsistent("the fallback model is missing"))?;
    let mut items = Vec::with_capacity(count as usize);
    for index in start..start + count {
        let mut row = rows
            .get_item_by_index(index)
            .ok_or_else(|| inconsistent("a fallback row is missing"))?
            .clone();
        match &mut row.value {
            Value::List(cells) if !cells.is_empty() => cells[0] = cell.clone(),
            _ => return Err(inconsistent("a fallback row has no cells")),
        }
        items.push(row);
    }
    if items.is_empty() {
        return Ok(());
    }
    m.apply(Operation::ModelUpdate {
        id: graph.ids().fallback_model,
        index: Some(start),
        items,
    })
}

/// The items `id` holds in the store, oldest first.
fn held(
    store: &SemanticStore,
    graph: &SeriesGraph,
    id: SeriesId,
) -> Result<Vec<(u64, Reading)>, StoreError> {
    let model = store
        .get_model(samples_of(store, graph, id)?)
        .ok_or_else(|| inconsistent("a slot is missing"))?;
    (0..model.item_count())
        .map(|index| {
            let item = model
                .get_item_by_index(index)
                .ok_or_else(|| inconsistent("a slot is not dense"))?;
            let reading = match item.value {
                Value::Float64(value) => Reading::Sample(value),
                Value::UnsignedInt(code) => Reading::Gap(
                    GapReason::from_code(code).ok_or_else(|| inconsistent("a gap code"))?,
                ),
                _ => return Err(inconsistent("a sample value")),
            };
            Ok((item.item_id.get(), reading))
        })
        .collect()
}

/// Makes `id` hold exactly `want`, bounded as the series' own writes bound
/// it: appends what follows the newest held item when `want` still holds
/// it, and otherwise (or when retention differs) rebuilds the series by
/// delete-then-insert.
fn mirror(
    m: &mut MetricsTxn<'_>,
    graph: &SeriesGraph,
    id: SeriesId,
    want: &[(u64, Reading)],
) -> Result<(), StoreError> {
    let want = retained(want, graph.window_ms());
    let mut held_now = held(m.store(), graph, id)?;
    if held_now == want {
        return Ok(());
    }
    // What `want` no longer holds goes first, with its fallback rows: `want`
    // can be held to a tighter bound than the SDK's own eviction knows.
    if let Some((first, _)) = want.first() {
        let older = held_now.partition_point(|(offset, _)| offset < first);
        if older > 0 && older < held_now.len() {
            let (start, rows) = fallback_block(m.store(), graph, id)?;
            held_now.drain(..older);
            let fewer = rows - rows.min(held_now.len() as u64);
            for (model, index, count) in [
                (samples_of(m.store(), graph, id)?, 0, older as u64),
                (graph.ids().fallback_model, start, fewer),
            ] {
                if count > 0 {
                    m.apply(Operation::ModelDelete {
                        id: model,
                        index: Some(index),
                        count: Some(count),
                        item_ids: Vec::new(),
                    })?;
                }
            }
        }
    }
    if let Some(newest) = held_now.last() {
        if let Some(position) = want.iter().position(|item| item == newest) {
            for (offset, reading) in &want[position + 1..] {
                m.record(graph, id, *offset, *reading)?;
            }
            if held(m.store(), graph, id)? == want {
                return Ok(());
            }
        }
    }
    m.replace_series(graph, id, want)
}

/// The newest part of the ascending `items` a series keeps, by the SDK's own
/// eviction (`MetricsTxn::record`, T6): nothing older than the newest
/// offset less `window_ms`, and at most [`MAX_SAMPLES_PER_SERIES`], the
/// oldest dropped first. The history and a carried `stale` gap together can
/// exceed the bound by the gap; bounded here, a rebuild equals what the
/// incremental writes left and is never refused (Codex review of PR #139).
fn retained(items: &[(u64, Reading)], window_ms: u64) -> &[(u64, Reading)] {
    let Some((newest, _)) = items.last() else {
        return items;
    };
    let mut first = newest.checked_sub(window_ms).map_or(0, |cutoff| {
        items.partition_point(|(offset, _)| *offset < cutoff)
    });
    let cap = usize::try_from(MAX_SAMPLES_PER_SERIES).unwrap_or(usize::MAX);
    first = first.max(items.len().saturating_sub(cap));
    &items[first..]
}

/// The newest of `items` that is no pause gap: the figure a pause holds.
fn newest_reading(items: &[(u64, Reading)]) -> Option<Reading> {
    items
        .iter()
        .rev()
        .map(|(_, reading)| *reading)
        .find(|reading| *reading != Reading::Gap(GapReason::Paused))
}

/// A reading the profile can carry: a non-finite, negative or out-of-range
/// value is not a value at all.
fn publishable(reading: Reading) -> Reading {
    match reading {
        Reading::Sample(value)
            if !value.is_finite() || value.is_sign_negative() || value > MAX_ABS_VALUE =>
        {
            Reading::Gap(GapReason::Unavailable)
        }
        reading => reading,
    }
}

fn rate(count: u64, scale: u128, elapsed: Duration) -> Reading {
    match crate::diskio::per_second_scaled(count, scale, elapsed) {
        Some(per_second) => publishable(Reading::Sample(per_second as f64)),
        None => Reading::Gap(GapReason::Unavailable),
    }
}

/// Brings the Memory card's graph to what `system` says of the host
/// (PX-073-G15, second round), ahead of this sample's reads:
///
/// * **Its series.** Swap has a series only while swap is configured: it is
///   added by the first sample that states a swap total above zero and
///   removed, with its history, by one that states none (a sample that
///   could not read swap changes nothing). A host without swap shows one
///   series, and its graph has no band of `none configured`.
/// * **Its axis.** From the first sample that states the memory total the
///   graph's value axis is the profile's `share` axis over 0 to that total
///   (metrics-profile.md §5.4: "total memory for bytes used"), so 2.9 of
///   7.4 GiB is drawn as two fifths, not against its own maximum. With
///   swap configured the top is the larger of the two totals, which holds
///   both series. The top only grows while srtop runs: every retained
///   sample stays within it (T3), whatever a later total says.
///
/// Series are items of the graph's `SeriesSet` model; no node is created or
/// deleted.
fn shape_memory_graph(
    m: &mut MetricsTxn<'_>,
    state: &mut PanelState,
    system: &SystemSample,
    swap_spec: &SeriesSpec,
    namespace: MetricsNamespace,
) -> Result<(), StoreError> {
    let swap_source = Source::Aggregate(Aggregate::SwapUsed);
    let shown = state
        .series
        .iter()
        .position(|tracked| tracked.source == swap_source);
    let swap = swap_reading(&system.swap);
    let configured = matches!(&system.swap, Ok(swap) if swap.total > 0);
    match (shown, configured) {
        (None, true) if SWAP_SERIES_ONLY_WHEN_CONFIGURED => {
            let id = m.add_series(&state.graph, swap_spec.clone())?;
            state
                .series
                .push(Tracked::new(id, swap_source, swap_spec.clone()));
        }
        (Some(index), false)
            if SWAP_SERIES_ONLY_WHEN_CONFIGURED
                && swap == Reading::Gap(GapReason::NoneConfigured) =>
        {
            let tracked = state.series.remove(index);
            m.remove_series(&state.graph, tracked.id)?;
        }
        _ => {}
    }
    state.swap = Some(swap);
    let totals = [
        system.memory.as_ref().ok().map(|memory| memory.total),
        system
            .swap
            .as_ref()
            .ok()
            .map(|swap| swap.total)
            .filter(|_| configured),
    ];
    let top = totals.into_iter().flatten().max().map(|bytes| bytes as f64);
    if let Some(top) = top.filter(|top| *top > 0.0 && *top <= MAX_ABS_VALUE) {
        if state.axis_top.is_none_or(|held| top > held) {
            m.apply(Operation::set_property(
                state.graph.node(),
                namespace.prop(props::PRIMARY_AXIS),
                memory_axis(top).to_value(namespace),
            ))?;
            state.axis_top = Some(top);
        }
    }
    Ok(())
}

/// Whether the Memory card's graph holds a Swap series only while swap is
/// configured (and from the first sample that says so), never from the
/// start.
const SWAP_SERIES_ONLY_WHEN_CONFIGURED: bool = true;

/// The Memory graph's value axis once the host's totals are known: a share
/// of `top` bytes.
fn memory_axis(top: f64) -> AxisSpec {
    AxisSpec::share(Unit::Bytes, top)
}

/// The whole of one CPU, in the unit of a process's CPU share.
const ONE_CPU_PERCENT: f64 = 100.0;

/// The value axis of a process's CPU graph (PX-073-G19, the owner's review):
/// a share of `top` percent of one CPU.
fn process_cpu_axis(top: f64) -> AxisSpec {
    AxisSpec::share(Unit::Percent, top)
}

/// The top of a process's CPU graph for the items it shows: the whole of one
/// CPU, so that a nearly idle process looks nearly idle, and for a process
/// that used more the next doubling that holds its largest sample (200%,
/// 400%, 800%, …).
fn process_cpu_top(items: &[(u64, Reading)]) -> f64 {
    let largest = items
        .iter()
        .fold(0.0, |largest: f64, (_, reading)| match reading {
            Reading::Sample(value) => largest.max(*value),
            Reading::Gap(_) => largest,
        });
    let mut top = ONE_CPU_PERCENT;
    while top < largest {
        top *= 2.0;
    }
    top.min(MAX_ABS_VALUE)
}

/// The top of a graph of `series` for the items it shows, where this server
/// chooses it: a process's CPU always, and the resident memory of a recording,
/// whose scale is a text of its row. `None`: the client's choice.
fn series_top(series: ProcessSeries, subjects: Subjects, items: &[(u64, Reading)]) -> Option<f64> {
    match (series, subjects) {
        (ProcessSeries::CpuShare, _) => Some(process_cpu_top(items)),
        (ProcessSeries::Resident, Subjects::Selected) => None,
        (ProcessSeries::Resident, Subjects::Recorded(_)) => items
            .iter()
            .filter_map(|(_, reading)| match reading {
                Reading::Sample(value) => Some(*value),
                Reading::Gap(_) => None,
            })
            .reduce(f64::max)
            .map(round_bytes_above),
    }
}

/// A round number of bytes at least a tenth above `largest`, in the unit it is
/// stated in: 4 MiB over 3.2 MiB, 100 MiB over 88 MiB.
fn round_bytes_above(largest: f64) -> f64 {
    const STEPS: [f64; 10] = [1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0];
    let wanted = largest * 1.1;
    let mut unit = 1024.0;
    while wanted > unit * 800.0 && unit < MAX_ABS_VALUE / 1024.0 / 1024.0 {
        unit *= 1024.0;
    }
    [1.0, 10.0, 100.0]
        .into_iter()
        .flat_map(|tens| STEPS.map(|step| step * tens * unit))
        .find(|top| *top >= wanted)
        .unwrap_or(MAX_ABS_VALUE)
}

fn set_process_top(
    m: &mut MetricsTxn<'_>,
    graph: &SeriesGraph,
    namespace: MetricsNamespace,
    unit: Unit,
    top: f64,
) -> Result<(), StoreError> {
    m.apply(Operation::set_property(
        graph.node(),
        namespace.prop(props::PRIMARY_AXIS),
        AxisSpec::share(unit, top).to_value(namespace),
    ))
}

/// What the samples of `series` from `from` on come to, as its graph shows
/// them; `None` without one. Each counts for the time it measured, which its
/// history keeps with it, and a gap for none.
fn span(series: &crate::history::Series, from: u64) -> Option<Span> {
    let (mut sum, mut time) = (0.0, 0.0);
    let mut span: Option<Span> = None;
    for (offset, value, over_ms) in series.measured().filter(|(offset, ..)| *offset >= from) {
        if !matches!(publishable(Reading::Sample(value)), Reading::Sample(_)) {
            continue;
        }
        sum += value * f64::from(over_ms);
        time += f64::from(over_ms);
        span = Some(Span {
            average: None,
            peak: span.map_or(value, |span| span.peak.max(value)),
            newest: offset,
        });
    }
    span.map(|span| Span {
        average: (time > 0.0).then_some(sum / time),
        ..span
    })
}

/// A scale's value without a decimal that says nothing: `100%`, `4 MiB`.
fn scale_text(unit: Unit, top: f64) -> String {
    format_value(unit, top).replacen(".0", "", 1)
}

/// What the samples of a line come to, in words: `average 97%`, `peak 99%`;
/// of resident memory the peak alone.
fn span_text(series: ProcessSeries, span: Span) -> Vec<String> {
    match series {
        ProcessSeries::CpuShare => {
            // Two figures say enough of an average.
            let percent = |value: f64| {
                if (9.95..10_000.0).contains(&value) {
                    format!("{value:.0}%")
                } else {
                    format_value(Unit::Percent, value)
                }
            };
            let average = span.average.map(|average| ("average", average));
            average
                .into_iter()
                .chain([("peak", span.peak)])
                .map(|(what, value)| format!("{what} {}", percent(value)))
                .collect()
        }
        ProcessSeries::Resident => vec![format!("peak {}", format_value(Unit::Bytes, span.peak))],
    }
}

fn swap_reading(swap: &crate::source::Figure<SwapFigures>) -> Reading {
    match swap {
        Ok(swap) if swap.total == 0 => Reading::Gap(GapReason::NoneConfigured),
        Ok(swap) if swap.free <= swap.total => {
            publishable(Reading::Sample((swap.total - swap.free) as f64))
        }
        Ok(_) => Reading::Gap(GapReason::Unavailable),
        Err(gap) => Reading::Gap(crate::history::figure_gap(*gap)),
    }
}

/// The PX-055 host total's read or write rate.
fn disk_total(disks: &DiskFigure, read: bool) -> Reading {
    use crate::diskio::Total;
    match disks {
        Err(gap) => Reading::Gap(crate::history::figure_gap(gap.gap)),
        Ok(activity) => match crate::diskio::total(activity) {
            Total::Measured { sum, .. } => rate(
                if read {
                    sum.sectors_read
                } else {
                    sum.sectors_written
                },
                crate::diskio::SECTOR_BYTES.into(),
                sum.elapsed,
            ),
            Total::WarmingUp { .. } => Reading::Gap(GapReason::WarmingUp),
            Total::NoDisks => Reading::Gap(GapReason::NoneConfigured),
            Total::Unavailable(_) => Reading::Gap(GapReason::Unavailable),
        },
    }
}

/// The PX-056 host total's receive or transmit rate.
fn net_total(network: &NetFigure, receive: bool) -> Reading {
    use crate::netio::Total;
    match network {
        Err(gap) => Reading::Gap(crate::history::figure_gap(gap.gap)),
        Ok(activity) => match crate::netio::total(activity) {
            Total::Measured { sum, .. } => rate(
                if receive { sum.rx_bytes } else { sum.tx_bytes },
                1,
                sum.elapsed,
            ),
            Total::WarmingUp { .. } => Reading::Gap(GapReason::WarmingUp),
            Total::NoHardware { .. } => Reading::Gap(GapReason::NoneConfigured),
            Total::Unavailable(_) => Reading::Gap(GapReason::Unavailable),
        },
    }
}

/// The operations that create the panel layout controls (PX-073-G03) in
/// [`window::PARKED`]: [`PANEL_LAYOUT`], one `Row` per panel in
/// `layout`'s order with its Show/Hide, Move earlier and Move later
/// buttons, then Restore default panels; every label and enablement
/// `layout`'s.
fn create_layout_controls(layout: &PanelLayout) -> Vec<Operation> {
    let button = |node: NodeId, parent: NodeId, action: PanelAction| {
        Operation::create_node(
            node,
            TypeRef::BUTTON,
            Some(parent),
            None,
            [
                (PropertyRef::LABEL, Value::String(action.label(layout))),
                (PropertyRef::ENABLED, Value::Bool(action.enabled(layout))),
                (
                    PropertyRef::ACCESSIBLE_DESCRIPTION,
                    Value::from(action.description()),
                ),
            ],
        )
    };
    let mut operations = vec![Operation::create_node(
        PANEL_LAYOUT,
        TypeRef::COLUMN,
        Some(window::PARKED),
        None,
        [
            (PropertyRef::LABEL, Value::from("Panel layout")),
            (
                PropertyRef::SPACING_ROLE,
                Value::from(EnumToken::from(SpacingRole::Tight)),
            ),
            (
                PropertyRef::ACCESSIBLE_DESCRIPTION,
                Value::String(layout.describe()),
            ),
        ],
    )];
    for panel in layout.order() {
        let ids = panel.controls();
        operations.push(Operation::create_node(
            ids.row,
            TypeRef::ROW,
            Some(PANEL_LAYOUT),
            None,
            [
                (
                    PropertyRef::LABEL,
                    Value::String(format!("{} panel layout", panel.name())),
                ),
                (
                    PropertyRef::SPACING_ROLE,
                    Value::from(EnumToken::from(SpacingRole::Normal)),
                ),
            ],
        ));
        for (node, action) in [
            (ids.visibility, PanelAction::Visibility(panel)),
            (ids.earlier, PanelAction::Earlier(panel)),
            (ids.later, PanelAction::Later(panel)),
        ] {
            operations.push(button(node, ids.row, action));
        }
    }
    operations.push(button(
        PANELS_RESTORE,
        PANEL_LAYOUT,
        PanelAction::RestoreDefaults,
    ));
    operations
}

/// The structure and control properties that turn `from` into `to`
/// (PX-073-G03): the shown panels' cards moved into the graph band in order
/// and the hidden ones into [`PANELS_HIDDEN`], the control rows into panel
/// order, and every body visibility that changes. Nothing already in place
/// is moved or set.
fn arrange(ui: &mut UiTransaction, from: &PanelLayout, to: &PanelLayout) -> Result<(), StoreError> {
    let columns = |panels: &[Panel]| -> Vec<NodeId> {
        panels.iter().map(|panel| panel.ids().column).collect()
    };
    place(ui, window::GRAPH_BAND, &columns(&to.shown()))?;
    place(ui, PANELS_HIDDEN, &columns(&to.hidden()))?;
    place(
        ui,
        PANEL_LAYOUT,
        &to.order().map(|panel| panel.controls().row),
    )?;
    for panel in Panel::ALL {
        if from.presentation(panel) != to.presentation(panel) {
            ui.apply_op(&Column::op_set_visibility_for(
                panel.ids().body,
                visibility(to.presentation(panel)),
            ))?;
        }
    }
    Ok(())
}

/// Moves `wanted` to the front of `container`'s children, in order, moving
/// only a node that is not already where it belongs.
fn place(ui: &mut UiTransaction, container: NodeId, wanted: &[NodeId]) -> Result<(), StoreError> {
    for (index, node) in wanted.iter().enumerate() {
        let here = ui
            .children_of(container)
            .and_then(|children| children.get(index).copied());
        if here != Some(*node) {
            ui.apply_op(&Operation::move_node(*node, Some(container), Some(index)))?;
        }
    }
    Ok(())
}

fn visibility(presentation: Presentation) -> Visibility {
    match presentation {
        Presentation::Expanded => Visibility::Visible,
        Presentation::Compact => Visibility::Collapsed,
    }
}

fn interval_ms(interval: Duration) -> u64 {
    u64::try_from(interval.as_millis())
        .unwrap_or(u64::MAX)
        .clamp(
            srui_sdk::metrics::MIN_INTERVAL_MS,
            srui_sdk::metrics::MAX_INTERVAL_MS,
        )
}

/// A device series' label: the direction first, then the name, cut so the
/// whole label stays within the profile's 32 bytes (D1) whatever the
/// direction word (a 25-byte disk name once made `write …` 33 bytes).
fn device_label(direction: &str, name: &str) -> String {
    bounded_label(direction, name, "")
}

/// `direction name tag`, the name cut (at a character boundary, with its
/// cut mark) so the label is at most `MAX_SERIES_LABEL_BYTES`.
fn bounded_label(direction: &str, name: &str, tag: &str) -> String {
    let room = MAX_SERIES_LABEL_BYTES - direction.len() - 1 - tag.len();
    let name = if name.len() <= room {
        name.to_string()
    } else {
        crate::bounded(name, room - '…'.len_utf8())
    };
    format!("{direction} {name}{tag}")
}

/// The label for a device's `direction` series whose fallback cell no other
/// series of the graph uses (`taken`, which receives it): the plain
/// [`device_label`] when its cell is free, and otherwise the label with a tag
/// derived from the device's `subject_key` (`~` and three hex digits, the
/// end of the label, so the cell keeps it). The same device, name and taken
/// cells always give the same label. `show_device` and a rename both label
/// through here, so neither can make two series read alike in the fallback
/// table, which the profile's validator refuses (D1; Codex review of PR
/// #139).
fn free_label(
    direction: &str,
    name: &str,
    subject_key: &str,
    taken: &mut HashSet<String>,
) -> String {
    // The direction alone names the series while no other series of the
    // graph is called that: the window shows one device at a time, and its
    // inspector's title names it. A second device's series carry its name.
    if !taken.contains(&series_cell(direction)) {
        taken.insert(series_cell(direction));
        return direction.to_string();
    }
    let plain = device_label(direction, name);
    let label = if taken.contains(&series_cell(&plain)) {
        // The 4,096 tags, from the device's own: distinct tags end distinct
        // cells, and a graph holds at most 18 series, so one is free.
        let start = fnv1a(subject_key);
        (0..=0xfff_u64)
            .map(|step| {
                let tag = format!("~{:03x}", start.wrapping_add(step) & 0xfff);
                bounded_label(direction, name, &tag)
            })
            .find(|label| !taken.contains(&series_cell(label)))
            .unwrap_or(plain)
    } else {
        plain
    };
    taken.insert(series_cell(&label));
    label
}

/// A stable 64-bit FNV-1a of `text`: the same on every run and every
/// build, unlike `DefaultHasher`.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A device series' subject label: its name, cut to the profile's 64 bytes,
/// or its identity when the listing gave an empty name (U1/D1: 1..64 bytes).
fn subject_label_of(name: &str, subject_key: &str) -> String {
    let name = if name.is_empty() { subject_key } else { name };
    crate::bounded(name, MAX_SUBJECT_LABEL_BYTES - '…'.len_utf8())
}

/// The labels every device series of `state` takes from `system`'s names:
/// `(label, subject label)` by series position, `None` for an aggregate or
/// a device `system` does not name. Series it does not relabel keep their
/// cells first; the others are labelled in shown order through
/// [`free_label`].
fn device_labels(state: &PanelState, system: &SystemSample) -> Vec<Option<(String, String)>> {
    let names: Vec<Option<(String, String)>> = state
        .series
        .iter()
        .map(|tracked| match &tracked.source {
            Source::Device(device, _) => match (device.read(system), device.subject_key()) {
                (DeviceRead::Read(name, _), Some(key)) => Some((name, key)),
                _ => None,
            },
            Source::Aggregate(_) => None,
        })
        .collect();
    let apart = state.device_graph.is_some();
    let mut taken: HashSet<String> = state
        .series
        .iter()
        .zip(&names)
        .filter(|(tracked, named)| {
            named.is_none() && (!apart || matches!(tracked.source, Source::Device(..)))
        })
        .map(|(tracked, _)| series_cell(&tracked.spec.label))
        .collect();
    state
        .series
        .iter()
        .zip(names)
        .map(|(tracked, named)| {
            let (name, key) = named?;
            let Source::Device(device, direction) = &tracked.source else {
                return None;
            };
            let word = device.label_words()[*direction];
            Some((
                free_label(word, &name, &key, &mut taken),
                subject_label_of(&name, &key),
            ))
        })
        .collect()
}

fn interval_text(interval_ms: u64) -> String {
    if interval_ms.is_multiple_of(1000) {
        format!("{} s", interval_ms / 1000)
    } else {
        format!("{interval_ms} ms")
    }
}

fn reading_text(unit: Unit, reading: Reading) -> String {
    match reading {
        Reading::Sample(value) => format_value(unit, value),
        Reading::Gap(reason) => reason.word().to_string(),
    }
}

/// A compact panel's summary: no history is recorded.
fn compact_summary(panel: Panel) -> String {
    format!(
        "{}: compact, no history recorded; expand the panel to record its history",
        panel.name()
    )
}

/// An expanded panel's summary (A1): each aggregate's newest item in words,
/// the newest sample time, the interval and the window, at most
/// [`MAX_PANEL_SUMMARY_BYTES`].
fn panel_summary(state: &PanelState, epoch_unix_ms: u64, interval_ms: u64) -> String {
    if state.presentation == Presentation::Compact {
        return compact_summary(state.panel);
    }
    let mut figures = Vec::new();
    let mut newest = None;
    for tracked in &state.series {
        let Source::Aggregate(aggregate) = tracked.source else {
            continue;
        };
        match tracked.last {
            Some((_, reading)) => {
                // The time of the newest real read (a suppressed repeat
                // included), never of an item the stale timer or a pause
                // wrote: those are not reads.
                newest = newest.max(tracked.last_read);
                figures.push(format!(
                    "{} {}",
                    aggregate.label(),
                    reading_text(aggregate.unit(), reading)
                ));
            }
            None => figures.push(format!("{} not sampled yet", aggregate.label())),
        }
    }
    // Swap is stated whether or not it has a series: a host without swap
    // has none (`shape_memory_graph`), and the summary still says so.
    let swap = Source::Aggregate(Aggregate::SwapUsed);
    if state.panel == Panel::Memory && state.series.iter().all(|tracked| tracked.source != swap) {
        figures.push(match state.swap {
            Some(reading) => format!(
                "{} {}",
                Aggregate::SwapUsed.label(),
                reading_text(Unit::Bytes, reading)
            ),
            None => format!("{} not sampled yet", Aggregate::SwapUsed.label()),
        });
    }
    let time = newest.map_or_else(String::new, |offset| {
        format!(
            ", last read {} UTC",
            format_clock(epoch_unix_ms.saturating_add(offset), 0)
        )
    });
    let text = format!(
        "{}: {}{time}, every {}; last 15 min",
        state.panel.name(),
        figures.join(", "),
        interval_text(interval_ms)
    );
    cut(&text, MAX_PANEL_SUMMARY_BYTES)
}

fn cut(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        text.to_string()
    } else {
        crate::bounded(text, limit - '…'.len_utf8())
    }
}

fn drill_subject(subject: &str) -> String {
    cut(subject, MAX_SUBJECT_LABEL_BYTES)
}

fn key_digest(key: &ProcessKey) -> u64 {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

fn drill_idle_summary() -> String {
    "No process is selected: select one to see its graphs".to_string()
}

/// The longest summary of a graph of the Recorded page.
pub const MAX_RECORDED_SUMMARY_BYTES: usize = 120;

/// A recording's line: its newest item, what its samples come to, and whether
/// it goes on.
type RecordedLine = (Option<Reading>, Option<Span>, Option<RecordedState>);

/// What a graph of the Recorded page says in words; whose it is, its label
/// says.
fn recorded_summary(
    series: ProcessSeries,
    line: Option<RecordedLine>,
    interval_ms: u64,
    epoch_unix_ms: u64,
) -> String {
    let Some((reading, span, state)) = line else {
        return "No process is recorded here".to_string();
    };
    let at = |offset: u64| format_clock(epoch_unix_ms.saturating_add(offset), 0);
    let over = match state {
        Some(RecordedState::Stopped(offset)) => Some(format!("stopped {} UTC", at(offset))),
        Some(RecordedState::Ended(offset, _)) => Some(format!("ended {} UTC", at(offset))),
        _ => None,
    };
    let mut said = Vec::new();
    if over.is_none() {
        said.push(match (series, reading) {
            (ProcessSeries::CpuShare, Some(Reading::Sample(value))) => {
                format!("{} of one CPU", format_value(series.unit(), value))
            }
            (_, Some(reading)) => reading_text(series.unit(), reading),
            (_, None) => "not sampled yet".to_string(),
        });
    }
    said.extend(span.into_iter().flat_map(|span| span_text(series, span)));
    said.push(over.unwrap_or_else(|| format!("every {}", interval_text(interval_ms))));
    cut(&said.join(", "), MAX_RECORDED_SUMMARY_BYTES)
}

/// The longest a process is told from the others by.
const LONGEST_PROCESS: &str = "TID 4294967295 of PID 4294967295";

/// The label of a graph of the Recorded page: what it shows, and of which
/// process: in the profile's 64 bytes the name is cut, and what tells it from
/// every other, `TID 1234567 of PID 1234560`, never.
fn recorded_graph_label(series: ProcessSeries, subject: Option<&str>) -> String {
    let what = match series {
        ProcessSeries::CpuShare => "CPU",
        ProcessSeries::Resident => "Resident memory",
    };
    let Some(subject) = subject else {
        return format!("{what} of a recorded process");
    };
    let (process, name) = crate::recorded::subject_parts(subject);
    let process = cut(process, LONGEST_PROCESS.len());
    let room = MAX_LABEL_BYTES - what.len() - " of , ".len() - process.len();
    format!("{what} of {}, {process}", cut(name, room))
}

/// The label of the table that stands in for such a graph.
fn recorded_table_label(graph: &str) -> String {
    format!("{graph}: samples, {FALLBACK_TIME_ZONE_NOTE}")
}

/// The drill-down's summary: `figures` are the newest CPU and resident items
/// the graph shows (the history's, or a stale gap the timer wrote), and the
/// time is the newest real read of the history, never a gap the server wrote.
fn drill_summary(
    history: &History,
    subject: &str,
    entry: &crate::history::ProcessHistory,
    figures: [Option<Reading>; 2],
    interval_ms: u64,
) -> String {
    let epoch = history.recording().epoch_unix_ms().unwrap_or(0);
    let figure = |series: ProcessSeries| match figures[series.index()] {
        Some(reading) => reading_text(series.unit(), reading),
        None => "not sampled yet".to_string(),
    };
    let sampled = entry
        .series(ProcessSeries::CpuShare)
        .iter()
        .rev()
        .find(|(_, reading)| !matches!(reading, Reading::Gap(GapReason::Stale | GapReason::Paused)))
        .map_or_else(String::new, |(offset, _)| {
            format!(
                ", sampled {} UTC",
                format_clock(epoch.saturating_add(offset), 0)
            )
        });
    let ended = if entry.ended().is_some() {
        "; exited: read-only, no action applies to it"
    } else {
        ""
    };
    // Live is not recorded (PX-073-G20), and the words say which it is.
    let since = format_clock(epoch.saturating_add(entry.since_ms()), 0);
    let kept = if history
        .recorded(entry.key())
        .is_some_and(|kept| !matches!(kept.state(), crate::history::RecordedState::Stopped(_)))
    {
        format!("recorded since {since} UTC")
    } else {
        format!("live since {since} UTC, not recorded")
    };
    // A share is "of one CPU"; a state (paused, stale, warming up) is not
    // (checklist run 2 read "CPU paused of one CPU").
    let cpu = match figures[ProcessSeries::CpuShare.index()] {
        Some(Reading::Sample(_)) => format!("{} of one CPU", figure(ProcessSeries::CpuShare)),
        _ => figure(ProcessSeries::CpuShare),
    };
    cut(
        &format!(
            "{subject}: CPU {cpu}, resident {}{sampled}, every {}; {kept}{ended}",
            figure(ProcessSeries::Resident),
            interval_text(interval_ms),
        ),
        MAX_SUMMARY_BYTES,
    )
}

/// The width of a compact meter's bar, in points: a layout hint (§10).
const METER_BAR_WIDTH: f64 = 48.0;
/// What a page's `Split` says to assistive technology.
const SPLIT_DESCRIPTION: &str = "The table on the left, the inspector of its selected row on \
     the right. Drag the divider to trade one for the other; its position stays on this \
     computer.";

/// The Graphs disclosure button's accessible name and tooltip: what a click
/// does. Its icon says which state it is in.
fn graphs_toggle_label(shown: bool) -> &'static str {
    if shown {
        "Hide graphs"
    } else {
        "Show graphs"
    }
}

/// The View menu's item for the pages' inspectors: what choosing it does.
fn inspector_toggle_label(shown: bool) -> &'static str {
    if shown {
        "Hide Inspector"
    } else {
        "Show Inspector"
    }
}

fn device_graph_label(panel: Panel) -> &'static str {
    match panel {
        Panel::Network => "Selected interface activity",
        _ => "Selected disk activity",
    }
}

fn device_noun(panel: Panel) -> &'static str {
    match panel {
        Panel::Network => "interface",
        _ => "disk",
    }
}

/// A device graph's summary while no device shows its series.
fn device_idle_summary(panel: Panel) -> String {
    match panel {
        Panel::Network => {
            "No interface selected: select a row in Network interfaces to see its received \
             and sent rates"
        }
        _ => "No disk selected: select a row in Block devices to see its read and written rates",
    }
    .to_string()
}

fn device_inspector_description(panel: Panel) -> &'static str {
    match panel {
        Panel::Network => {
            "The interface selected in the table: its kind and whether the host total adds \
             it, its identity (interface index and instance), the bytes received and sent \
             since it appeared, what its rates were measured over, and its received and sent \
             rates over the last 15 minutes, recorded from when it is selected."
        }
        _ => {
            "The block device selected in the table: its kind and whether the host total \
             adds it, its identity (device numbers, sequence number and stable identifier), \
             the bytes read and written since boot, what its rates were measured over, and \
             its read and written rates over the last 15 minutes, recorded from when it is \
             selected."
        }
    }
}

/// The graph that carries `source`'s series: the panel's own for an
/// aggregate, the page inspector's for a device.
fn series_graph<'a>(
    graph: &'a SeriesGraph,
    device_graph: &'a Option<SeriesGraph>,
    source: &Source,
) -> &'a SeriesGraph {
    match (source, device_graph) {
        (Source::Device(..), Some(device_graph)) => device_graph,
        _ => graph,
    }
}

/// A device graph's summary (A1): each shown device series' newest item in
/// words, the newest read's time, the interval and the window.
fn device_summary(state: &PanelState, epoch_unix_ms: u64, interval_ms: u64) -> String {
    let mut figures = Vec::new();
    let mut newest = None;
    let mut subject: Option<&str> = None;
    for tracked in &state.series {
        if !matches!(tracked.source, Source::Device(..)) {
            continue;
        }
        newest = newest.max(tracked.last_read);
        // A series is labelled by its direction alone, so each device is
        // named once, ahead of its figures.
        let named = if subject == Some(tracked.spec.subject_label.as_str()) {
            String::new()
        } else {
            subject = Some(tracked.spec.subject_label.as_str());
            format!("{}: ", tracked.spec.subject_label)
        };
        figures.push(match tracked.last {
            Some((_, reading)) => format!(
                "{named}{} {}",
                tracked.spec.label,
                reading_text(Unit::BytesPerSecond, reading)
            ),
            None => format!("{named}{} not sampled yet", tracked.spec.label),
        });
    }
    if figures.is_empty() {
        return device_idle_summary(state.panel);
    }
    let time = newest.map_or_else(String::new, |offset| {
        format!(
            ", last read {} UTC",
            format_clock(epoch_unix_ms.saturating_add(offset), 0)
        )
    });
    cut(
        &format!(
            "{}{time}, every {}; last 15 min",
            figures.join(", "),
            interval_text(interval_ms)
        ),
        MAX_PANEL_SUMMARY_BYTES,
    )
}

/// Republishes `state`'s device graph summary when it changed.
fn refresh_device_summary(
    m: &mut MetricsTxn<'_>,
    state: &mut PanelState,
    epoch_unix_ms: u64,
    interval_ms: u64,
) -> Result<(), StoreError> {
    let Some(graph) = state.device_graph.clone() else {
        return Ok(());
    };
    let summary = device_summary(state, epoch_unix_ms, interval_ms);
    if summary != state.device_summary {
        m.set_value_description(&graph, summary.clone())?;
        state.device_summary = summary;
    }
    Ok(())
}

/// What a device inspector shows ([`Dashboard::device_view`]).
struct DeviceView {
    title: String,
    subtitle: String,
    /// The values of the label/value rows; `None` collapses the rows.
    fields: Option<Vec<String>>,
    /// Whether a device is shown: without one Activity is collapsed too.
    device: bool,
}

/// A device's In host total cell, `counted`, where the total may be
/// `withheld`: nothing is added to a total that is not stated.
fn counted_cell(counted: &str, withheld: bool) -> String {
    if withheld && counted == crate::devtable::ADDED {
        crate::devtable::NOT_SUMMED.to_string()
    } else {
        counted.to_string()
    }
}

/// A device inspector's subtitle: what the device is and whether the host
/// total counts it, with the reason where it does not (`Disk · counted in
/// the host total`), from its table row's Kind and In host total cells.
fn device_subtitle(kind: &str, counted: &str) -> String {
    let counted = if counted == crate::devtable::ADDED {
        "counted in the host total".to_string()
    } else if let Some(why) = counted.strip_prefix(crate::devtable::NOT_ADDED) {
        format!("not counted in the host total{why}")
    } else {
        let mut words = counted.chars();
        match words.next() {
            Some(first) => format!("host total: {}{}", first.to_lowercase(), words.as_str()),
            None => "host total: unknown".to_string(),
        }
    };
    format!("{} · {counted}", window::capitalized(kind))
}

/// What the process inspector collapses while no process is selected: its
/// label/value rows, the command line box, History and the Tag and
/// Terminate… buttons. Its title and caption remain.
pub const NO_SELECTION_COLLAPSED: [NodeId; 4] = [
    window::INSPECTOR_FIELDS,
    crate::INSPECTOR_COMMAND,
    window::HISTORY_GROUP,
    window::INSPECTOR_ACTIONS,
];

/// `text` as a visible line of the window: at most
/// [`window::MAX_VISIBLE_TEXT_CHARS`] characters, cut with a mark, never
/// dropped (window-chrome.md §10 check 4).
fn visible(text: &str) -> String {
    window::cut_chars(text, window::MAX_VISIBLE_TEXT_CHARS)
}

/// `value`, a figure of the inspected process, or the word for `gap` where
/// the figure is not current. A value that is a word already keeps it, unless
/// the word is an outage's.
fn current(value: &str, gap: Option<GapReason>) -> String {
    let is_figure = value.starts_with(|first: char| first.is_ascii_digit());
    match gap {
        Some(reason)
            if is_figure
                || (!value.is_empty()
                    && matches!(reason, GapReason::Stale | GapReason::CollectorError)) =>
        {
            window::capitalized(reason.word())
        }
        _ => value.to_string(),
    }
}

fn cell_text(cell: &Value) -> String {
    match cell {
        Value::String(text) => text.clone(),
        Value::UnsignedInt(number) => number.to_string(),
        other => format!("{other:?}"),
    }
}

/// The meter line's children in order: the Graphs button and its word, the
/// shown meters in the meter layout's order, the hidden ones, and the disk
/// and network rates.
fn meter_line_order(chrome: &Chrome) -> Vec<NodeId> {
    // A meter is its group, or, for the two the status bar states, its one
    // text, which is never shown.
    let node = |meter: crate::meters::Meter| {
        window::meter_group(meter).unwrap_or_else(|| window::meter_nodes(meter)[0])
    };
    let shown: Vec<NodeId> = chrome
        .meters
        .iter()
        .map(|(meter, _)| node(*meter))
        .collect();
    let hidden = crate::meters::METERS
        .into_iter()
        .map(node)
        .filter(|node| !shown.contains(node));
    [window::METER_GROUP_GRAPHS]
        .into_iter()
        .chain(shown.iter().copied())
        .chain(hidden)
        .chain([window::METER_GROUP_DISK, window::METER_GROUP_NETWORK])
        .collect()
}

/// The model operations that bring the Customize Layout sheet's list from
/// `published` to `rows`: an update where the same items are in the same
/// order, otherwise every row deleted and inserted again (at most six).
fn customize_operations(
    published: &[(Item, [String; 3])],
    rows: &[(Item, [String; 3])],
) -> Vec<Operation> {
    if published == rows {
        return Vec::new();
    }
    let item = |(item, cells): &(Item, [String; 3])| {
        srui_sdk::ModelItem::with_value(
            item.item(),
            Value::List(
                cells
                    .iter()
                    .map(|cell| Value::from(cell.as_str()))
                    .collect(),
            ),
        )
    };
    let same_order = published.len() == rows.len()
        && published.iter().zip(rows).all(|(was, now)| was.0 == now.0);
    if same_order {
        let changed: Vec<_> = published
            .iter()
            .zip(rows)
            .filter(|(was, now)| was != now)
            .map(|(_, now)| item(now))
            .collect();
        return vec![Operation::model_update(
            chrome::CUSTOMIZE_MODEL,
            None,
            changed,
        )];
    }
    let mut operations = Vec::new();
    if !published.is_empty() {
        operations.push(Operation::model_delete_items(
            chrome::CUSTOMIZE_MODEL,
            published.iter().map(|(item, _)| item.item()),
        ));
    }
    if !rows.is_empty() {
        operations.push(Operation::model_insert(
            chrome::CUSTOMIZE_MODEL,
            0,
            rows.iter().map(item),
        ));
    }
    operations
}

/// Whether a window change that publishes nothing is kept as the window's
/// state all the same ([`Dashboard::update_window`]).
const KEEP_UNPUBLISHED_WINDOW_STATE: bool = true;

/// A change to the window's own state ([`Dashboard::update_window`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowChange {
    /// Nothing but what the texts say: after a sample or a publication.
    Refresh,
    /// Show or hide the graph band.
    Graphs(bool),
    /// Show or hide every page's inspector.
    Inspector(bool),
    /// Show or hide the filter bar.
    FilterBar(bool),
    /// The page a client reported shown.
    Page(Page),
    /// Show a page: what a menu command asks for. Refused for a page that
    /// has no tab.
    ShowPage(Page),
    /// Present a sheet, or dismiss the one presented. Presenting one while
    /// another is presented changes nothing: a window presents one sheet.
    Sheet(Option<Sheet>),
    /// The list the Customize Layout sheet shows.
    Section(Section),
    /// The row selected in the Customize Layout sheet's list.
    Select(Option<Item>),
}

impl Dashboard {
    /// Whether the graph band is shown (PX-073-G16): part of a saved view.
    pub fn graphs_shown(&self) -> bool {
        self.graphs_shown
    }

    /// Whether the pages' inspectors are shown: part of a saved view.
    pub fn inspector_shown(&self) -> bool {
        self.inspector_shown
    }

    pub fn filter_bar_shown(&self) -> bool {
        self.filter_bar_shown
    }

    /// The page a client last reported shown.
    pub fn page(&self) -> Page {
        self.page
    }

    /// The sheet presented, if any.
    pub fn sheet(&self) -> Option<Sheet> {
        self.sheet
    }

    /// The revision of the commit that presented that sheet: what a client
    /// shows from there on.
    pub fn sheet_from(&self) -> Option<u64> {
        self.sheet_from
    }

    /// The card whose About dialog is presented, if any.
    pub fn about(&self) -> Option<Panel> {
        match self.sheet {
            Some(Sheet::About(panel)) => Some(panel),
            _ => None,
        }
    }

    /// The list the Customize Layout sheet shows, and its selected row.
    pub fn customizing(&self) -> (Section, Option<Item>) {
        (
            self.section,
            self.selected.filter(|item| item.section() == self.section),
        )
    }

    /// Applies `change` to the window's state and brings every window text
    /// and state to it, to `system` (the latest accepted sample's figures)
    /// and to `chrome`, in one transaction of scalar `SET_PROPERTY`s and,
    /// when the meter layout reordered the meter line, its `MOVE_NODE`s.
    /// Showing or hiding the graphs is one `visibility` set on
    /// [`window::GRAPH_BAND`] with the disclosure button's icon and label and
    /// the meter line's two rate texts: nothing is created, deleted or
    /// moved. Commits nothing when the window already says all of it.
    /// Returns the revision of that commit, if there was one.
    pub fn update_window(
        &mut self,
        session: &Session,
        change: WindowChange,
        system: Option<&SystemSample>,
        chrome: &Chrome,
    ) -> Result<Option<u64>, SessionError> {
        let mut staged = self.clone();
        match change {
            WindowChange::Refresh => {}
            WindowChange::Graphs(shown) => staged.graphs_shown = shown,
            WindowChange::Inspector(shown) => staged.inspector_shown = shown,
            WindowChange::FilterBar(shown) => staged.filter_bar_shown = shown,
            WindowChange::Page(page) | WindowChange::ShowPage(page) => {
                if !staged.has_tab(page, chrome) {
                    return Ok(None);
                }
                staged.page = page;
            }
            // One sheet at a time (the stores refuse a second presented
            // Dialog): one is presented only while none is.
            WindowChange::Sheet(Some(_)) if staged.sheet.is_some() => return Ok(None),
            WindowChange::Sheet(sheet) => staged.sheet = sheet,
            WindowChange::Section(section) => staged.section = section,
            WindowChange::Select(item) => staged.selected = item,
        }
        if !staged.has_tab(staged.page, chrome) {
            staged.page = Page::Processes;
        }
        let operations = staged.window_operations(system, chrome);
        let order = meter_line_order(chrome);
        let ordered = session.with_store(|store| {
            store
                .children_of(window::METER_LINE)
                .is_some_and(|children| children == order.as_slice())
        });
        let rows = staged.customize_rows(chrome);
        let list = customize_operations(&staged.customize, &rows);
        // The commands follow in the same commit (PX-073-G14): what the
        // shell's controls and this window say now.
        let model = staged.commands(chrome);
        let commands = session
            .with_store(|store| chrome::operations(store, &chrome::targets(store, &model), None));
        let moves = session.with_store(|store| {
            crate::recorded::row_moves(
                chrome.recorded.as_ref(),
                store
                    .children_of(crate::recorded::RECORDED_ENTRIES)
                    .unwrap_or_default(),
            )
        });
        if operations.is_empty()
            && ordered
            && moves.is_empty()
            && list.is_empty()
            && commands.is_empty()
        {
            // Nothing a client holds changes, but the window's own state
            // may have: the Customize Layout sheet's selected row, when the
            // row chosen looks like the one chosen before (two hidden
            // meters), is still the row its controls act on next.
            if KEEP_UNPUBLISHED_WINDOW_STATE {
                *self = staged;
            }
            return Ok(None);
        }
        let selected = staged.customizing().1;
        let committed = session.transaction_with_result(|ui, _| {
            for operation in operations
                .iter()
                .chain(&moves)
                .chain(&list)
                .chain(&commands)
            {
                ui.apply_op(operation)?;
            }
            // The rows were replaced: the selected one is selected again.
            if let Some(item) = selected.filter(|_| !list.is_empty()) {
                if rows.iter().any(|(row, _)| *row == item) {
                    ui.promote_selection(chrome::CUSTOMIZE_TABLE, item.item())?;
                }
            }
            place(ui, window::METER_LINE, &order)
        })?;
        staged.customize = rows;
        let revision = committed.transaction.new_revision;
        if staged.sheet != self.sheet {
            staged.sheet_from = staged.sheet.map(|_| revision);
        }
        *self = staged;
        Ok(Some(revision))
    }

    /// What the toolbar, the menus and the sheets read that is not in the
    /// store: the view's part, and this window's.
    pub fn commands(&self, chrome: &Chrome) -> chrome::Model {
        let (section, selected) = self.customizing();
        chrome::Model {
            section,
            selected,
            name_use: match self.sheet {
                Some(Sheet::ViewName(name_use)) => Some(name_use),
                _ => None,
            },
            ..chrome.commands.clone()
        }
    }

    /// The reading the window states for `aggregate`, of the committed sample
    /// `system`: an outage's gap, or its graph's newest reading, or, before
    /// its series holds one or where it has no series, the sample's own.
    fn effective(&self, aggregate: Aggregate, system: &SystemSample) -> Reading {
        if let Some(reason) = self.freshness.outage {
            return Reading::Gap(reason);
        }
        self.panels
            .iter()
            .flat_map(|state| &state.series)
            .find(|tracked| tracked.source == Source::Aggregate(aggregate))
            .and_then(Tracked::newest_reading)
            .unwrap_or_else(|| publishable(aggregate.reading(system)))
    }

    /// Why the inspected process's CPU share and resident memory are not
    /// current: an outage, the gap its history graph ends in, or, with no
    /// history of it, the first scan after a pause for the share.
    fn process_gaps(&self, inspected: Option<&ProcessKey>) -> [Option<GapReason>; 2] {
        let figures = self
            .drill
            .as_ref()
            .and_then(|drill| drill.shown.first())
            .filter(|shown| Some(&shown.key) == inspected)
            .map(|shown| shown.figures);
        [ProcessSeries::CpuShare, ProcessSeries::Resident].map(|series| {
            self.freshness
                .outage
                .or(match figures.and_then(|figures| figures[series.index()]) {
                    Some(Reading::Gap(reason)) => Some(reason),
                    Some(Reading::Sample(_)) => None,
                    None if series == ProcessSeries::CpuShare => self.freshness.rate_gap(),
                    None => None,
                })
        })
    }

    /// The series keys of the devices `panel`'s inspector shows or waits
    /// for: the device the page is about, which the table's selection
    /// follows.
    pub(crate) fn inspected_devices(&self, panel: Panel) -> Vec<String> {
        self.device_keys(panel)
    }

    /// Has the next publication send `node`'s `property` whether or not it
    /// changed: a control the user just changed shows what was asked, so the
    /// value the server holds has to be sent to put it back (§6.3).
    pub(crate) fn restate(&mut self, node: NodeId, property: PropertyRef) {
        self.window.remove(&(node, property));
    }

    /// Whether `page` has a tab now.
    fn has_tab(&self, page: Page, chrome: &Chrome) -> bool {
        match page {
            Page::Processes | Page::Disks | Page::Network => true,
            Page::Recorded => chrome.recorded.is_some(),
            Page::Alerts => chrome.alerts,
            Page::Explanations => chrome.explanations,
        }
    }

    /// The rows of the Customize Layout sheet's list: the shown section's.
    fn customize_rows(&self, chrome: &Chrome) -> Vec<(Item, [String; 3])> {
        chrome
            .customize
            .iter()
            .filter(|(item, _)| item.section() == self.section)
            .cloned()
            .collect()
    }

    /// The `SET_PROPERTY`s that bring the window from what it last published
    /// to its targets now, recorded as published.
    fn window_operations(
        &mut self,
        system: Option<&SystemSample>,
        chrome: &Chrome,
    ) -> Vec<Operation> {
        let mut operations = Vec::new();
        for (node, property, value) in self.window_targets(system, chrome) {
            if self.window.get(&(node, property)) != Some(&value) {
                operations.push(Operation::set_property(node, property, value.clone()));
                self.window.insert((node, property), value);
            }
        }
        operations
    }

    /// Every window property the server maintains, with the value it has
    /// now: what [`Self::window_operations`] diffs against what it published.
    fn window_targets(
        &self,
        system: Option<&SystemSample>,
        chrome: &Chrome,
    ) -> Vec<(NodeId, PropertyRef, Value)> {
        use crate::meters::Meter;
        let mut targets: Vec<(NodeId, PropertyRef, Value)> = Vec::new();
        let text =
            |node: NodeId, words: &str| (node, PropertyRef::TEXT, Value::String(visible(words)));
        let shown = self.graphs_shown;
        targets.push((
            window::GRAPHS_TOGGLE,
            PropertyRef::LABEL,
            Value::from(graphs_toggle_label(shown)),
        ));
        targets.push((
            window::GRAPHS_TOGGLE,
            PropertyRef::ICON,
            enum_value(if shown {
                Icon::DisclosureOpen
            } else {
                Icon::DisclosureClosed
            }),
        ));
        targets.push((
            window::GRAPH_BAND,
            PropertyRef::VISIBILITY,
            collapsed(shown),
        ));

        // The compact meters: the meter layout's shown meters, each its name
        // and its value. Uptime and the process count are the status bar's.
        //
        // Each figure is the one its graph holds: the sample's while the
        // graph's newest reading is one, and otherwise the word for its gap
        // (`stale`, `error`, `warming up`), without a bar.
        let outage = self.freshness.outage;
        let effective = |name: &str, figure: window::MeterFigure, aggregate: Aggregate| match system
        {
            Some(system) => figure.read_as(name, self.effective(aggregate, system)),
            None => figure,
        };
        let cpu = effective("CPU", window::cpu_figure(system), Aggregate::CpuBusy);
        let memory = effective(
            "Memory",
            window::memory_figure(system),
            Aggregate::MemoryUsed,
        );
        let swap = effective("Swap", window::swap_figure(system), Aggregate::SwapUsed);
        let load = match outage {
            Some(reason) => format!("Load {}", reason.word()),
            None => window::load_text(system),
        };
        let shows = |meter: Meter| chrome.meters.iter().any(|(shown, _)| *shown == meter);
        for (meter, value, phrase) in [
            (Meter::Cpu, window::METER_CPU_TEXT, cpu.text.as_str()),
            (
                Meter::Memory,
                window::METER_MEMORY_TEXT,
                memory.text.as_str(),
            ),
            (Meter::Swap, window::METER_SWAP, swap.text.as_str()),
            (Meter::Load, window::METER_LOAD, load.as_str()),
        ] {
            // A meter the layout hides is its group collapsed: one node.
            if let Some(group) = window::meter_group(meter) {
                targets.push((group, PropertyRef::VISIBILITY, collapsed(shows(meter))));
            }
            targets.push(text(value, window::meter_value(phrase)));
        }
        for (meter, bar, figure) in [
            (Meter::Cpu, window::METER_CPU_BAR, &cpu),
            (Meter::Memory, window::METER_MEMORY_BAR, &memory),
            (Meter::Swap, window::METER_SWAP_BAR, &swap),
        ] {
            let as_bar = chrome
                .meters
                .iter()
                .any(|(shown, bar)| *shown == meter && *bar);
            // A figure that could not be stated has no bar: never an empty
            // bar that reads as 0%.
            match figure.fraction.filter(|_| as_bar) {
                Some(fraction) => {
                    targets.push((bar, PropertyRef::VALUE, Value::Float64(fraction)));
                    targets.push((bar, PropertyRef::VISIBILITY, collapsed(true)));
                }
                None => targets.push((bar, PropertyRef::VISIBILITY, collapsed(false))),
            }
            targets.push((
                bar,
                PropertyRef::VALUE_DESCRIPTION,
                Value::String(visible(&figure.figure)),
            ));
        }

        // The cards' current figures; the disk and network rates are on the
        // meter line too while the band is collapsed.
        let rate = |aggregate: Aggregate| match system {
            Some(system) => reading_text(Unit::BytesPerSecond, self.effective(aggregate, system)),
            None => "not sampled".to_string(),
        };
        let (read, written) = (rate(Aggregate::DiskRead), rate(Aggregate::DiskWrite));
        let (received, sent) = (rate(Aggregate::NetReceive), rate(Aggregate::NetTransmit));
        // A card's headline: the figure, and in a caption what it is of.
        let (cpu_figure, cpu_of) = match cpu.figure.split_once(" of ") {
            Some((figure, of)) => (figure.to_string(), format!("of {of}")),
            None => (cpu.figure.clone(), String::new()),
        };
        targets.push(text(window::card(Panel::Cpu).figures, &cpu_figure));
        targets.push(text(window::CARD_CPU_CAPTION, &cpu_of));
        // Memory likewise: the memory used, and in the caption of what and
        // what swap is (`2.9 GiB` `of 7.4 GiB · swap none`).
        let (memory_figure, memory_of) = window::memory_headline(&memory, &swap);
        targets.push(text(window::card(Panel::Memory).figures, &memory_figure));
        targets.push(text(window::CARD_MEMORY_CAPTION, &memory_of));
        // The Disk and Network cards' figures are their graph's key and its
        // accessibility value. Their figures line stays empty: a client
        // holds a column to the width of every child, a collapsed one's
        // text included, and four cards have to fit one line.
        for panel in [Panel::Disk, Panel::Network] {
            targets.push(text(window::card(panel).figures, ""));
        }
        // While the band is collapsed the meter line states the two rates.
        for (name, value, words) in [
            (
                window::METER_DISK_LABEL,
                window::METER_DISK,
                format!("{read} read · {written} written"),
            ),
            (
                window::METER_NETWORK_LABEL,
                window::METER_NETWORK,
                format!("{received} in · {sent} out"),
            ),
        ] {
            // Texts, not visibilities: showing or hiding the graphs sets one
            // node's visibility (window-chrome.md §10 check 5), and an empty
            // Text takes no room on the line.
            let named = match name {
                window::METER_DISK_LABEL => "Disk",
                _ => "Network",
            };
            targets.push(text(name, if shown { "" } else { named }));
            targets.push(text(value, if shown { "" } else { words.as_str() }));
        }

        // The process inspector's head and rows. With no process selected
        // it is a title and one caption and nothing else: the rows, the
        // command line, History and the Tag and Terminate… buttons are
        // collapsed (PX-073-G15, second round).
        let summary = chrome.inspector.as_ref();
        for node in [window::INSPECTOR_TITLE, window::INSPECTOR_SUBTITLE] {
            targets.push((node, PropertyRef::VISIBILITY, collapsed(true)));
        }
        for node in NO_SELECTION_COLLAPSED {
            targets.push((node, PropertyRef::VISIBILITY, collapsed(summary.is_some())));
        }
        // The inspector's status line says what the head cannot: the
        // process exited, its row is not shown.
        targets.push((
            crate::INSPECTOR_STATUS,
            PropertyRef::VISIBILITY,
            collapsed(summary.is_some_and(|summary| summary.noted)),
        ));
        let blank = window::ProcessSummary {
            title: window::NO_PROCESS_TITLE.to_string(),
            subtitle: window::NO_SELECTION_CAPTION.to_string(),
            ..window::ProcessSummary::default()
        };
        let summary = summary.unwrap_or(&blank);
        targets.push(text(window::INSPECTOR_TITLE, &summary.title));
        targets.push(text(window::INSPECTOR_SUBTITLE, &summary.subtitle));
        let tags = match chrome.tagged {
            Some(true) => "Tagged",
            Some(false) => "None",
            None => "",
        };
        // The process's CPU and memory, here and beside its two graphs, are
        // current only while its graphs' newest items are samples.
        let [cpu_gap, resident_gap] = self.process_gaps(chrome.inspected.as_ref());
        let [owner, parent, started, cpu_field, resident_field] = &summary.fields;
        for (index, value) in [
            owner.clone(),
            parent.clone(),
            started.clone(),
            current(cpu_field, cpu_gap),
            current(resident_field, resident_gap),
            tags.to_string(),
        ]
        .iter()
        .enumerate()
        {
            targets.push(text(window::inspector_field(index).value, value));
        }
        targets.push((
            crate::TAG_TOGGLE,
            PropertyRef::LABEL,
            Value::from(if chrome.tagged == Some(true) {
                "Untag"
            } else {
                "Tag"
            }),
        ));
        for (node, value, gap) in [
            (
                window::HISTORY_CPU_VALUE,
                &chrome.history_values[0],
                cpu_gap,
            ),
            (
                window::HISTORY_RESIDENT_VALUE,
                &chrome.history_values[1],
                resident_gap,
            ),
        ] {
            targets.push(text(node, &current(value, gap)));
        }

        // The Find row, the filter bar and the inspectors.
        targets.push(text(window::FIND_COUNT, &chrome.find_count));
        targets.push(text(chrome::FILTER_BAR_STATUS, &chrome.filter_bar_status));
        targets.push((
            window::FILTER_BAR,
            PropertyRef::VISIBILITY,
            collapsed(self.filter_bar_shown),
        ));
        targets.push((
            window::FILTER_BAR_TOGGLE,
            PropertyRef::VALUE,
            Value::Bool(self.filter_bar_shown),
        ));
        let pages = [Panel::Disk, Panel::Network]
            .map(|panel| window::device_page(panel).expect("a device panel"));
        for inspector in [
            window::PROCESS_INSPECTOR,
            pages[0].inspector,
            pages[1].inspector,
        ] {
            targets.push((
                inspector,
                PropertyRef::VISIBILITY,
                collapsed(self.inspector_shown),
            ));
        }
        // The three Graphs controls and the two Inspector controls say the
        // same thing in the commit that changes it (window-chrome.md §10
        // check 5), and so do the filter bar's two.
        targets.push((chrome::TB_GRAPHS, PropertyRef::VALUE, Value::Bool(shown)));
        targets.push((
            chrome::MV_GRAPHS,
            PropertyRef::LABEL,
            Value::from(if shown { "Hide Graphs" } else { "Show Graphs" }),
        ));
        targets.push((
            chrome::TB_INSPECTOR,
            PropertyRef::VALUE,
            Value::Bool(self.inspector_shown),
        ));
        targets.push((
            chrome::MV_INSPECTOR,
            PropertyRef::LABEL,
            Value::from(inspector_toggle_label(self.inspector_shown)),
        ));
        targets.push((
            chrome::MP_FILTER_BAR,
            PropertyRef::LABEL,
            Value::from(if self.filter_bar_shown {
                "Hide Filter Bar"
            } else {
                "Show Filter Bar"
            }),
        ));
        // A page has a tab before it is selected.
        for page in [Page::Recorded, Page::Alerts, Page::Explanations] {
            targets.push((
                page.node(),
                PropertyRef::VISIBILITY,
                collapsed(self.has_tab(page, chrome)),
            ));
        }
        targets.push((
            window::PAGES,
            PropertyRef::VALUE,
            Value::ItemId(ItemId::new(self.page.node().get())),
        ));
        let recorded = chrome.recorded.as_ref();
        targets.push(text(
            window::HISTORY_CAPTION,
            recorded.map_or(window::HISTORY_OFF, |view| &view.caption),
        ));
        targets.push(text(
            window::HISTORY_HEADING,
            recorded.map_or(window::HISTORY_HEADING_TEXT, |view| &view.title),
        ));
        for (property, words) in [
            (
                PropertyRef::LABEL,
                recorded.map_or(window::HISTORY_HEADING_TEXT, |view| &view.title),
            ),
            (
                PropertyRef::ACCESSIBLE_DESCRIPTION,
                recorded.map_or(crate::history::OFF_LINE, |view| &view.help),
            ),
        ] {
            targets.push((window::HISTORY_GROUP, property, Value::from(words)));
        }
        targets.extend(crate::recorded::targets(recorded));
        if recorded.is_some() {
            targets.extend(self.recorded_words());
        }

        // The Disks and Network pages: the status line and the inspector of
        // the device whose series the page's graph shows.
        for (slot, panel) in [Panel::Disk, Panel::Network].into_iter().enumerate() {
            let page = pages[slot];
            let extra = window::device_inspector(panel).expect("a device panel");
            targets.push(text(page.status, &chrome.device_status[slot]));
            targets.push((
                page.status,
                PropertyRef::ROLE,
                enum_value(if chrome.device_status_warning[slot] {
                    TextRole::Warning
                } else {
                    TextRole::Status
                }),
            ));
            let selected = chrome.selected_devices[slot].as_ref();
            let listing = chrome.listing.as_ref();
            let view = self.device_view(panel, listing, system, selected);
            targets.push(text(page.name, &view.title));
            targets.push(text(extra.subtitle, &view.subtitle));
            // With no device selected the inspector is its title and one
            // caption: the rows and Activity are collapsed.
            targets.push((
                extra.fields,
                PropertyRef::VISIBILITY,
                collapsed(view.fields.is_some()),
            ));
            targets.push((
                page.activity,
                PropertyRef::VISIBILITY,
                collapsed(view.device),
            ));
            for index in 0..extra.labels.len() {
                let value = view
                    .fields
                    .as_ref()
                    .and_then(|fields| fields.get(index))
                    .map_or("", String::as_str);
                targets.push(text(extra.field(index).value, value));
            }
            // The sentences the rows replaced, where they were read by node.
            let lines = self.device_lines(panel, listing, system, selected);
            for (node, line) in [
                page.kind,
                page.identity,
                page.totals,
                page.baseline,
                page.figures,
            ]
            .into_iter()
            .zip(&lines[1..])
            {
                targets.push(text(node, line));
            }
        }

        // The status bar: the shown page's rows on the left, the sample on
        // the right.
        let listed = |slot: usize, one: &str, many: &str| {
            let rows = chrome.device_rows[slot];
            format!(
                "{rows} {} · {}",
                if rows == 1 { one } else { many },
                if chrome.device_selected[slot] {
                    "1 selected"
                } else {
                    "none selected"
                }
            )
        };
        let left = match self.page {
            _ if chrome.notice.is_some() => chrome.notice.clone().unwrap_or_default(),
            Page::Disks => listed(0, "device", "devices"),
            Page::Network => listed(1, "interface", "interfaces"),
            Page::Recorded => recorded.map_or_else(String::new, |view| {
                crate::recorded::page_status(view.entries.len(), view.recording())
            }),
            Page::Processes | Page::Alerts | Page::Explanations => chrome.processes_status.clone(),
        };
        targets.push(text(window::STATUS_LEFT, &left));
        // Why a command was not carried out is told apart from what is always
        // there.
        targets.push((
            window::STATUS_LEFT,
            PropertyRef::ROLE,
            enum_value(if chrome.notice.is_some() {
                TextRole::Warning
            } else {
                TextRole::Status
            }),
        ));
        // The right side also says how long the host has been up, while
        // the Uptime meter is shown: its place since the meter line holds
        // four meters (PX-073-G15).
        // It starts with the sampling state and why the figures are not
        // current, in the warning role, and then dates the sample they are of.
        let trouble = match outage {
            Some(GapReason::Stale) => "Stale",
            Some(_) => "Collector error",
            None if chrome.collector_error => "Collector error",
            None => "",
        };
        let mut right = [
            self.freshness.hold.map_or("", Hold::label),
            trouble,
            &chrome.sampled,
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        if shows(Meter::Uptime) {
            let uptime = window::uptime_text(system);
            right.push_str(&format!(" · up {}", window::meter_value(&uptime)));
        }
        targets.push(text(window::STATUS_RIGHT, &right));
        targets.push((
            window::STATUS_RIGHT,
            PropertyRef::ROLE,
            enum_value(if !trouble.is_empty() {
                TextRole::Warning
            } else {
                TextRole::Status
            }),
        ));
        // The sheets: the one presented, and what it says of itself. A
        // sheet is dismissed before another is presented.
        let mut sheets: Vec<NodeId> = Vec::new();
        for sheet in Sheet::ALL {
            if !sheets.contains(&sheet.node()) {
                sheets.push(sheet.node());
            }
        }
        let presented = self.sheet.map(Sheet::node);
        sheets.sort_by_key(|node| Some(*node) == presented);
        for node in sheets {
            targets.push((
                node,
                PropertyRef::VISIBILITY,
                enum_value(if Some(node) == presented {
                    Visibility::Visible
                } else {
                    Visibility::Hidden
                }),
            ));
        }
        if let Some(Sheet::ViewName(name_use)) = self.sheet {
            targets.push((
                chrome::VIEW_NAME,
                PropertyRef::LABEL,
                Value::from(name_use.title()),
            ));
            targets.push(text(chrome::VIEW_NAME_HEADING, name_use.title()));
        }
        targets.push((
            chrome::CUSTOMIZE_SECTION,
            PropertyRef::VALUE,
            Value::ItemId(self.section.item()),
        ));
        targets
    }

    /// The Disks or Network inspector for the device whose series its graph
    /// shows, or the row `selected` in the table where none does: its name;
    /// what it is and whether the host total counts it; and its label/value
    /// rows (identity, totals, what its rates were measured over). With no
    /// device, a title and one caption. What the device is comes from
    /// `listing`, the sample its table's rows are of, and its measurements
    /// from `system`, the one the graphs hold.
    fn device_view(
        &self,
        panel: Panel,
        listing: Option<&SystemSample>,
        system: Option<&SystemSample>,
        selected: Option<&DeviceRef>,
    ) -> DeviceView {
        let noun = device_noun(panel);
        let shown = self.panels[panel.index()].devices.first();
        let Some(device) = shown.or(selected.filter(|device| device.panel() == panel)) else {
            let (title, subtitle) = match self.pending_devices(panel).first() {
                Some(key) => (
                    format!("Waiting for {noun} {key}"),
                    format!("The saved {noun} is shown once a sample lists it again."),
                ),
                None => (
                    format!("No {noun} selected"),
                    window::NO_SELECTION_CAPTION.to_string(),
                ),
            };
            return DeviceView {
                title,
                subtitle,
                fields: None,
                device: false,
            };
        };
        let or_word = |value: Option<String>| value.unwrap_or_else(|| "not reported".to_string());
        let text =
            |cells: &[Value], index: usize| cells.get(index).map(cell_text).unwrap_or_default();
        // The totals and what the rates were measured over are the newest
        // scan's: a word where that scan is not current.
        let total = |text: String| current(&text, self.freshness.outage);
        let measured = |baseline: String| match self.freshness.rate_gap() {
            Some(reason) => window::capitalized(reason.word()),
            None => baseline
                .strip_prefix("Measured ")
                .map_or(baseline.clone(), str::to_string),
        };
        let read = |system: &SystemSample| match device {
            DeviceRef::Disk(key) => {
                let listed = system
                    .disks
                    .as_ref()
                    .ok()?
                    .devices
                    .iter()
                    .find(|listed| &crate::disks::device_key(listed) == key)?;
                let cells = crate::diskio::cells(listed);
                let (sequence, wwid) = match &listed.topology {
                    Ok(topology) => (
                        or_word(topology.diskseq.map(|sequence| sequence.to_string())),
                        or_word(topology.stable_id.clone()),
                    ),
                    Err(_) => ("not read".to_string(), "not read".to_string()),
                };
                Some((
                    text(&cells, 0),
                    device_subtitle(
                        &text(&cells, 1),
                        &counted_cell(&text(&cells, 2), crate::diskio::withheld(&system.disks)),
                    ),
                    vec![
                        format!("{}:{}", listed.counters.major, listed.counters.minor),
                        sequence,
                        wwid,
                        total(text(&cells, 11)),
                        total(text(&cells, 12)),
                        measured(text(&cells, 13)),
                    ],
                ))
            }
            DeviceRef::Interface(key) => {
                let listed = system
                    .network
                    .as_ref()
                    .ok()?
                    .interfaces
                    .iter()
                    .find(|listed| &crate::network::interface_key(listed) == key)?;
                let cells = crate::netio::cells(listed);
                let (index, link) = match &listed.topology {
                    Ok(topology) if topology.iflink != topology.ifindex => (
                        topology.ifindex.to_string(),
                        format!("index {}", topology.iflink),
                    ),
                    Ok(topology) => (topology.ifindex.to_string(), "itself".to_string()),
                    Err(_) => ("not read".to_string(), "not read".to_string()),
                };
                Some((
                    text(&cells, 0),
                    device_subtitle(
                        &text(&cells, 1),
                        &counted_cell(&text(&cells, 2), crate::netio::withheld(&system.network)),
                    ),
                    vec![
                        index,
                        link,
                        total(text(&cells, 7)),
                        total(text(&cells, 8)),
                        measured(text(&cells, 9)),
                    ],
                ))
            }
        };
        // The rows from the first total on are measurements.
        let first_measured = match panel {
            Panel::Network => 2,
            _ => 3,
        };
        let figures = system.and_then(read).map(|(_, _, fields)| fields);
        let listed = listing.and_then(read).map(|(name, subtitle, mut fields)| {
            for (index, field) in fields.iter_mut().enumerate().skip(first_measured) {
                *field = match &figures {
                    Some(figures) => figures[index].clone(),
                    None => window::capitalized(window::NOT_SAMPLED),
                };
            }
            (name, subtitle, fields)
        });
        match listed {
            // A renamed device is the same instance: its name is the one the
            // sample lists it under, as the table's row and the graph say.
            Some((name, subtitle, fields)) => DeviceView {
                title: name,
                subtitle,
                fields: Some(fields),
                device: true,
            },
            None => DeviceView {
                title: device.name().to_string(),
                subtitle: "Not read by the latest sample: its figures are those last read."
                    .to_string(),
                fields: None,
                device: true,
            },
        }
    }

    /// The sentences the device inspectors showed before their rows
    /// (PX-073-G16), which [`window::PARKED`] still holds for what reads
    /// them by node: the device's name; its kind and whether the host total
    /// adds it; its identity; its totals; its rate baseline; its current
    /// rates.
    ///
    /// The device is the one whose series the graph shows; where none does
    /// (an interface known by name only has no series key, and a layout
    /// change may have dropped the series), it is the row `selected` in the
    /// table, whose figures are shown without series.
    fn device_lines(
        &self,
        panel: Panel,
        listing: Option<&SystemSample>,
        system: Option<&SystemSample>,
        selected: Option<&DeviceRef>,
    ) -> [String; 6] {
        let noun = device_noun(panel);
        let blank = String::new;
        let shown = self.panels[panel.index()].devices.first();
        let Some(device) = shown.or(selected.filter(|device| device.panel() == panel)) else {
            return match self.pending_devices(panel).first() {
                Some(key) => [
                    format!("Waiting for {noun} {key}"),
                    format!("The saved {noun} is shown once a sample lists it again."),
                    blank(),
                    blank(),
                    blank(),
                    blank(),
                ],
                None => [
                    format!("No {noun} selected"),
                    "Select a row to see its identity, totals and activity.".to_string(),
                    blank(),
                    blank(),
                    blank(),
                    blank(),
                ],
            };
        };
        let read = |system: &SystemSample| match device {
            DeviceRef::Disk(key) => system
                .disks
                .as_ref()
                .ok()?
                .devices
                .iter()
                .find(|listed| &crate::disks::device_key(listed) == key)
                .map(crate::diskio::cells),
            DeviceRef::Interface(key) => system
                .network
                .as_ref()
                .ok()?
                .interfaces
                .iter()
                .find(|listed| &crate::network::interface_key(listed) == key)
                .map(crate::netio::cells),
        };
        let Some(cells) = listing.and_then(read) else {
            return [
                device.name().to_string(),
                "Not read by the latest sample: its figures are those last read.".to_string(),
                blank(),
                blank(),
                blank(),
                blank(),
            ];
        };
        let cell = |index: usize| cells.get(index).map(cell_text).unwrap_or_default();
        let figures = system.and_then(read);
        let figure = |index: usize| match &figures {
            Some(cells) => cells.get(index).map(cell_text).unwrap_or_default(),
            None => window::NOT_SAMPLED.to_string(),
        };
        let (totals, baseline, identity, words) = match panel {
            Panel::Network => ([7, 8], 9, 10, ["Received", "Sent", "In", "Out"]),
            _ => ([11, 12], 13, 14, ["Read", "Written", "Read", "Written"]),
        };
        let withheld = listing.is_some_and(|system| match panel {
            Panel::Network => crate::netio::withheld(&system.network),
            _ => crate::diskio::withheld(&system.disks),
        });
        [
            cell(0),
            format!(
                "{} · in host total: {}",
                cell(1),
                counted_cell(&cell(2), withheld)
            ),
            format!("Identity: {}", cell(identity)),
            format!(
                "{} total {} · {} total {}",
                words[0],
                figure(totals[0]),
                words[1],
                figure(totals[1])
            ),
            format!("Rate baseline: {}", figure(baseline)),
            match self.freshness.rate_gap() {
                Some(reason) => {
                    let word = window::capitalized(reason.word());
                    format!("{} {word} · {} {word}", words[2], words[3])
                }
                None => format!("{} {} · {} {}", words[2], figure(3), words[3], figure(4)),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value the profile cannot carry on a zero-based axis is not a value
    /// at all: a gap, never a refused transaction and never a zero.
    #[test]
    fn a_value_the_profile_cannot_carry_is_unavailable() {
        for value in [-1.0, -0.0, f64::NAN, f64::INFINITY, 2e18] {
            assert_eq!(
                publishable(Reading::Sample(value)),
                Reading::Gap(GapReason::Unavailable),
                "{value}"
            );
        }
        assert_eq!(publishable(Reading::Sample(0.0)), Reading::Sample(0.0));
        assert_eq!(publishable(Reading::Sample(1e18)), Reading::Sample(1e18));
        assert_eq!(
            publishable(Reading::Gap(GapReason::Denied)),
            Reading::Gap(GapReason::Denied)
        );
    }

    /// Two recorded instances under one PID (two PID namespaces): a switch
    /// from one to the other replaces the drill-down's series with the other
    /// instance's own, under another subject key, never relabels or extends
    /// the first's. Driven on the dashboard itself, since the view clears
    /// the drill-down at a selection whose instance has no samples yet.
    #[test]
    fn a_switch_between_instances_under_one_pid_replaces_the_series() {
        use crate::history::{HistoryConfig, Observation, Recording, RecordingId, Watched};
        use crate::source::{BootId, CreationToken, HostId, Observed, PidNamespaceId, SourceId};
        let session = Session::mint();
        crate::initialize(&session).unwrap();
        let start = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let mut history = History::new(
            HistoryConfig::default(),
            Recording::new(RecordingId::new(1), start, Duration::ZERO),
        )
        .without_host_summary();
        let key = |namespace: u64, token: &str| ProcessKey {
            source: SourceId("twins".into()),
            host: Observed::Known(HostId("host".into())),
            boot: Observed::Known(BootId("boot".into())),
            pid_namespace: Observed::Known(PidNamespaceId(namespace)),
            pid: Observed::Known(300),
            creation: CreationToken::Opaque(token.into()),
            thread: None,
        };
        let (alpha, beta) = (key(7, "alpha"), key(8, "beta"));
        let watched = |key: &ProcessKey, cpu: f64| Watched {
            key: key.clone(),
            subject: "PID 300".into(),
            observation: Observation::Read {
                cpu_over_ms: 1_000,
                cpu: Reading::Sample(cpu),
                resident: Reading::Sample(4096.0),
                state: crate::history::RunState::Read(
                    crate::inspector::ProcessState::from_code(b'S').unwrap(),
                ),
            },
        };
        for second in 1..=3 {
            history.record(
                Duration::from_secs(second),
                Duration::from_secs(1),
                crate::history::FAILED_HOST_READINGS,
                &[watched(&alpha, 10.0), watched(&beta, 20.0)],
            );
        }
        let interval = Duration::from_secs(1);
        let mut dashboard =
            Dashboard::install(&session, Duration::ZERO, interval, Some(&history)).unwrap();
        let target = |key| {
            Some(DrillTarget {
                key,
                subject: "PID 300 · twin",
            })
        };
        dashboard
            .publish_drill(&session, interval, Some(&history), target(&alpha))
            .unwrap();
        let graph = dashboard.drill_graph().unwrap().clone();
        let alpha_series = dashboard.drill.as_ref().unwrap().shown[0].cpu;
        dashboard
            .publish_drill(&session, interval, Some(&history), target(&beta))
            .unwrap();
        assert_eq!(dashboard.drill_key(), Some(&beta));
        let beta_series = dashboard.drill.as_ref().unwrap().shown[0].cpu;
        assert_ne!(
            alpha_series, beta_series,
            "another instance is another series"
        );
        let held = session.with_store(|store| held(store, &graph, beta_series).unwrap());
        assert_eq!(
            held,
            vec![
                (1000, Reading::Sample(20.0)),
                (2000, Reading::Sample(20.0)),
                (3000, Reading::Sample(20.0)),
            ]
        );
        assert!(session.with_store(|store| descriptor(store, &graph, alpha_series).is_err()));
    }

    /// The net under the construction (Codex review of PR #139): whatever
    /// makes the profile refuse a sample, a device series must not freeze
    /// every graph. Here a device descriptor is corrupted (an empty
    /// denominator, which D1 refuses) so its relabel is refused: the sample
    /// is published without the device series, and the CPU panel goes on.
    #[test]
    fn a_refused_sample_sheds_its_device_series_and_the_panels_go_on() {
        use crate::source::{
            NetActivity, NetCounters, NetInterface, NetInterval, NetKind, NetRate, NetTopology,
            SysfsCheck, SystemCpu, SystemCpuInterval,
        };
        let session = Session::mint();
        crate::initialize(&session).unwrap();
        let interval = Duration::from_secs(1);
        let mut dashboard = Dashboard::install(&session, Duration::ZERO, interval, None).unwrap();
        let system = |name: &str| SystemSample {
            cpu: SystemCpu::Measured(SystemCpuInterval {
                busy: 300,
                total: 1000,
                cpus: Some(4),
            }),
            network: Ok(NetActivity {
                interfaces: vec![NetInterface {
                    counters: NetCounters {
                        name: name.into(),
                        rx_bytes: 1000,
                        rx_packets: 1,
                        tx_bytes: 1000,
                        tx_packets: 1,
                    },
                    topology: Ok(NetTopology {
                        kind: NetKind::Hardware { bus: None },
                        ifindex: 2,
                        iflink: 2,
                        instance: Some(100),
                        lower: Vec::new(),
                        lower_omitted: 0,
                        master: None,
                    }),
                    rate: NetRate::Measured {
                        interval: NetInterval {
                            elapsed: interval,
                            rx_bytes: 1000,
                            rx_packets: 1,
                            tx_bytes: 1000,
                            tx_packets: 1,
                        },
                        renamed_from: None,
                    },
                }],
                not_read: 0,
                truncated: false,
                sysfs: SysfsCheck::Matches,
            }),
            ..SystemSample::not_provided()
        };
        assert_eq!(
            dashboard.presentation(Panel::Network),
            Presentation::Expanded
        );
        let eth = DeviceRef::Interface(crate::network::InterfaceKey {
            identity: crate::network::Identity::Indexed {
                ifindex: 2,
                instance: Some(100),
            },
            name: "eth0".into(),
        });
        let first = system("eth0");
        assert_eq!(
            dashboard.show_device(&session, eth, Some(&first)).unwrap(),
            Ok(())
        );
        assert_eq!(dashboard.series_count(Panel::Network), 2 + 2);
        dashboard
            .publish_sample(
                &session,
                Duration::from_secs(1),
                interval,
                Some(&first),
                None,
                None,
            )
            .unwrap();
        // Corrupt the device's descriptor-to-be, then rename it so the
        // sample rewrites the descriptor.
        let network = &mut dashboard.panels[Panel::Network.index()];
        let device = network
            .series
            .iter_mut()
            .find(|tracked| matches!(tracked.source, Source::Device(..)))
            .unwrap();
        device.spec.denominator = Some(String::new());
        let renamed = system("eth9");
        dashboard
            .publish_sample(
                &session,
                Duration::from_secs(2),
                interval,
                Some(&renamed),
                None,
                None,
            )
            .unwrap();
        assert!(
            dashboard.devices(Panel::Network).is_empty(),
            "the device series were shed"
        );
        assert_eq!(dashboard.series_count(Panel::Network), 2);
        let cpu = &dashboard.panels[Panel::Cpu.index()];
        let held = session.with_store(|store| held(store, &cpu.graph, cpu.series[0].id).unwrap());
        assert_eq!(
            held.last().map(|(at, _)| *at),
            Some(2000),
            "the CPU panel went on"
        );
    }

    #[test]
    fn summaries_and_labels_stay_within_their_bounds() {
        let long = "x".repeat(400);
        // Every direction word, a long name (a 25-byte disk name once made
        // `write …` 33 bytes, which D1 refuses), a multi-byte name cut at a
        // character boundary, and a tagged label.
        for word in ["read", "write", "rx", "tx"] {
            for name in [long.as_str(), "dm-0123456789abcdef012345", &"é".repeat(40)] {
                let label = device_label(word, name);
                assert!(label.len() <= MAX_SERIES_LABEL_BYTES, "{label}");
                let mut taken = HashSet::from([series_cell(&label)]);
                let tagged = free_label(word, name, "disk:8:16:2", &mut taken);
                assert!(tagged.len() <= MAX_SERIES_LABEL_BYTES, "{tagged}");
                assert_ne!(series_cell(&tagged), series_cell(&label));
            }
        }
        // An empty name still gives a 1..64-byte subject label.
        assert_eq!(subject_label_of("", "net:if3:7"), "net:if3:7");
        // Tags are stable, and every series of a full graph gets its own
        // cell even when every plain label cuts to the same one.
        let mut taken = HashSet::new();
        let first: Vec<String> = (0..MAX_SERIES_PER_GRAPH)
            .map(|index| free_label("rx", "vethaaaa1234", &format!("net:if{index}"), &mut taken))
            .collect();
        assert_eq!(taken.len(), MAX_SERIES_PER_GRAPH);
        let mut again = HashSet::new();
        let second: Vec<String> = (0..MAX_SERIES_PER_GRAPH)
            .map(|index| free_label("rx", "vethaaaa1234", &format!("net:if{index}"), &mut again))
            .collect();
        assert_eq!(first, second);
        assert!(drill_subject(&long).len() <= MAX_SUBJECT_LABEL_BYTES);
        assert!(cut(&long, MAX_PANEL_SUMMARY_BYTES).len() <= MAX_PANEL_SUMMARY_BYTES);
        assert_eq!(interval_text(50), "50 ms");
        assert_eq!(interval_text(300_000), "300 s");
    }
}
