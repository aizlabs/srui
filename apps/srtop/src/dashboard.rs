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
//!   PX-090 [`History`] of the inspector's target through one more graph; the
//!   history keeps no host summary while the dashboard is installed, so the
//!   host CPU and memory series are kept once, here (PX-090 hand-off (b)).
//! * **Layout.** One standard `Split` (stacked) under the shell's column: the
//!   panel pane (a `Scroll` holding the meters, the memory detail, the meter
//!   controls and the panels in two groups) and the process pane (the filter,
//!   search, sort, column, follow, view, thread and tag controls, the table,
//!   the tree, the inspector, and the action and saved-view controls). The
//!   divider, window size and graph geometry are the client's (§22.5): nothing
//!   about them is sent, stored or read, so resizing cannot change sample
//!   traffic. The structure is created once ([`install`]); a sample is scalar
//!   `SET_PROPERTY`s and series appends only; a presentation change is one
//!   transaction of visibility and label sets and series added or removed.
//! * **Never zero.** Every read a collector could not state is a gap with its
//!   reason (warming up, unavailable, denied, not provided, none configured,
//!   collector error, stale, paused), in the graph, its fallback rows and the
//!   panel summary, never a 0. A rate series starts a new baseline after a
//!   pause (fixture 04). Staleness is the profile's (no successful read for
//!   three intervals), marked by the refresh loop's own deadline timer
//!   ([`Dashboard::stale_due`]) and, failing that, by the next read.
//! * **Bounds.** At most [`MAX_EXPANDED_DEVICES`] disks or interfaces per panel
//!   show their own series (two each), so a panel's graph never passes the
//!   profile's 18 series; at most 900 samples and 15 minutes per series and 60
//!   fallback rows per series (the profile's, enforced by the SDK); every
//!   summary is at most [`MAX_PANEL_SUMMARY_BYTES`]; five graphs per session
//!   of the profile's sixteen. A device that disappears releases its series.
//! * **Authority.** Nothing here is an action target or reads an event's
//!   arguments: a presentation button names only its panel, fixed when its
//!   handler is installed, and the drill-down binds to the inspector's
//!   server-resolved `ProcessKey`. Host disk and network figures never name a
//!   process.
//! * **Configuration (PX-073-G03).** Per panel Show/Hide, Move earlier and
//!   Move later, Restore default panels, and per device panel a Show
//!   series/Hide series button for the device selected in its table. Every
//!   control and every saved-view apply goes through one path,
//!   [`Dashboard::set_layout`]: one transaction of `MOVE_NODE`s into the two
//!   panel groups and a collapsed container ([`PANELS_HIDDEN`]), visibility,
//!   label and enablement sets and series added or removed, never a node
//!   created or deleted after the shell. A control that would change
//!   nothing is published disabled, so event validation refuses it. A saved
//!   device is named by its series key and shown again only when a sample
//!   lists that same instance ([`crate::panel_layout`]).

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use srui_sdk::metrics::{
    format_clock, format_value, props, series_cell, AxisSpec, GapReason, GraphIds, GraphSpec,
    MetricsNamespace, MetricsProfile, MetricsTxn, Reading, SampleKind, SeriesAxis, SeriesGraph,
    SeriesId, SeriesSpec, Unit, MAX_ABS_VALUE, MAX_SAMPLES_PER_SERIES, MAX_SERIES_LABEL_BYTES,
    MAX_SERIES_PER_GRAPH, MAX_SUBJECT_LABEL_BYTES, MAX_SUMMARY_BYTES, MAX_WINDOW_MS,
    STALE_AFTER_INTERVALS,
};
use srui_sdk::{
    Button, Column, EnumToken, ItemId, ModelId, ModelItem, NodeId, Operation, PropertyRef, Row,
    Scroll, SelectionMode, SpacingRole, Split, SplitAxis, Text, TextRole, TypeRef, UiTransaction,
    Value, Visibility, LABEL,
};
use srui_semantic_tree::{SemanticStore, StoreError};
use srui_sessiond::{Session, SessionError};

use crate::disks::DeviceKey;
use crate::history::{History, ProcessSeries};
use crate::network::{Identity, InterfaceKey};
use crate::panel_layout::{device_slot, PanelAction, PanelLayout};
use crate::source::{
    DiskFigure, DiskRate, NetFigure, NetRate, ProcessKey, SwapFigures, SystemSample,
};

/// The `Split` dividing the panel pane from the process pane, right under
/// the sampling controls in the shell's column.
pub const SPLIT: NodeId = NodeId::new(150);
/// The panel pane: a `Scroll`, so a short pane never clips a panel.
pub const PANEL_PANE: NodeId = NodeId::new(151);
/// The panel pane's content column.
pub const PANELS: NodeId = NodeId::new(152);
/// The process pane: a `Scroll`, so at any divider position every control,
/// the process table, the inspector and the drill-down stay reachable.
pub const PROCESS_PANE: NodeId = NodeId::new(153);
/// The first panel group: CPU and memory.
pub const PANEL_GROUP_1: NodeId = NodeId::new(154);
/// The second panel group: disk and network.
pub const PANEL_GROUP_2: NodeId = NodeId::new(155);
/// The first panel's first node; each panel takes [`NODES_PER_PANEL`].
const PANEL_BASE: u64 = 156;
/// A panel's column, heading, presentation button, body, graph and
/// fallback table.
pub const NODES_PER_PANEL: u64 = 6;
/// The panels' presentation buttons, each `ACTIVATE` handler bound to its
/// panel when it is installed ([`crate::install_dashboard`]).
pub const PANEL_TOGGLE_CPU: NodeId = Panel::Cpu.ids().toggle;
pub const PANEL_TOGGLE_MEMORY: NodeId = Panel::Memory.ids().toggle;
pub const PANEL_TOGGLE_DISK: NodeId = Panel::Disk.ids().toggle;
pub const PANEL_TOGGLE_NETWORK: NodeId = Panel::Network.ids().toggle;
/// The drill-down graph, under the inspector's history line.
pub const DRILL_GRAPH: NodeId = NodeId::new(180);
/// The drill-down graph's fallback table.
pub const DRILL_FALLBACK: NodeId = NodeId::new(181);
/// Every node the dashboard adds, numbered consecutively from [`SPLIT`]:
/// PX-073-G01's 33 and PX-073-G03's 21 panel layout controls.
pub const NODE_COUNT: usize = 54;
/// The process pane's content column: the process controls, the table (at
/// least [`PROCESS_TABLE_MIN_HEIGHT`] tall), the tree, the inspector and the
/// action and saved-view controls, each as wide as the column.
pub const PROCESS_COLUMN: NodeId = NodeId::new(182);
/// The panel layout controls (PX-073-G03): a `Column` in the panel pane right
/// before the panel groups, of one `Row` per panel (its Show/Hide, Move
/// earlier and Move later buttons), in panel order, then Restore default
/// panels.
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
/// The Disk panel's Show series/Hide series button, in its body.
pub const DISK_SERIES: NodeId = NodeId::new(202);
/// The Network panel's Show series/Hide series button, in its body.
pub const NETWORK_SERIES: NodeId = NodeId::new(203);
const _: () = assert!(
    PANEL_BASE + 4 * NODES_PER_PANEL == DRILL_GRAPH.get()
        && PROCESS_COLUMN.get() == DRILL_FALLBACK.get() + 1
        && PANEL_LAYOUT.get() == PROCESS_COLUMN.get() + 1
        && PANEL_CONTROL_ROW_BASE == PANEL_LAYOUT.get() + 1
        && PANEL_CONTROL_BUTTON_BASE == PANEL_CONTROL_ROW_BASE + 4
        && PANELS_RESTORE.get() == PANEL_CONTROL_BUTTON_BASE + 12
        && NETWORK_SERIES.get() - SPLIT.get() + 1 == NODE_COUNT as u64
        && SPLIT.get() == crate::INSPECTOR_HISTORY.get() + 1
        && NETWORK_SERIES.get() < crate::actions::PANEL_RANGE_START
);

/// Every panel layout button and the action it takes (PX-073-G03), with
/// PX-073-G01's presentation buttons: each `ACTIVATE` handler is bound to
/// its action when it is installed ([`crate::install_dashboard`]), and each
/// button's label and enablement follow the layout the server holds.
pub const PANEL_BUTTONS: [(NodeId, PanelAction); 17] = [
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
    (PANEL_TOGGLE_CPU, PanelAction::Presentation(Panel::Cpu)),
    (
        PANEL_TOGGLE_MEMORY,
        PanelAction::Presentation(Panel::Memory),
    ),
    (PANEL_TOGGLE_DISK, PanelAction::Presentation(Panel::Disk)),
    (
        PANEL_TOGGLE_NETWORK,
        PanelAction::Presentation(Panel::Network),
    ),
];

/// The focus shortcuts of the device tables (PX-073-G03; PX-016-G01's
/// grammar, `primary` required for a printable key): each only moves local
/// focus to its table and sends nothing (§22.5). Set while the dashboard is
/// installed, so srtop without `--dashboard` publishes the shortcuts it
/// always did.
pub const DEVICE_TABLE_SHORTCUTS: [(NodeId, &str); 2] = [
    (crate::disks::DISK_TABLE, "primary+alt+i"),
    (crate::network::NETWORK_TABLE, "primary+alt+n"),
];

/// What a device panel's Show series/Hide series button says to assistive
/// technology.
pub const DEVICE_SERIES_DESCRIPTION: &str = "Shows the own series of the device selected in \
     the device table (read and write for a disk, receive and transmit for an interface) in \
     this panel's graph from the next sample, or hides them; at most 8 devices per panel. \
     Changes nothing on the host.";
/// The most bytes of a device name a Show series/Hide series label quotes.
const MAX_LABEL_DEVICE_NAME_BYTES: usize = 64;

/// The first model the dashboard's graphs use; each graph takes
/// [`MODELS_PER_GRAPH`] (its `SeriesSet`, 18 slots and fallback model).
pub const FIRST_MODEL: u64 = 16;
/// Models per graph.
pub const MODELS_PER_GRAPH: u64 = 20;
/// Graphs this dashboard creates in a session: the four panels and the
/// drill-down, of the profile's sixteen. None is ever removed.
pub const GRAPHS: u64 = 5;

/// The most disks or interfaces of one panel that show their own series:
/// two each, beside the panel's two aggregate series, so a graph carries at
/// most 18 series (dashboard.md §6.3, §6.4).
pub const MAX_EXPANDED_DEVICES: usize = 8;
const _: () = assert!(2 + 2 * MAX_EXPANDED_DEVICES <= MAX_SERIES_PER_GRAPH);
/// The longest panel summary (`value_description`): the panel's aggregate
/// figures, sample time, interval and window. Bounded below the profile's
/// 512 so the summaries' share of the steady-state traffic is a constant
/// (dashboard.md §7, issue #128).
pub const MAX_PANEL_SUMMARY_BYTES: usize = 192;
/// What the dashboard's nodes and its four host graphs (every series, sample
/// and fallback row at its bound) are charged in every catch-up snapshot,
/// whether the panels are expanded or not (dashboard.md §7): 1,152 KiB.
/// The device tables are the disk and network sections' own, charged their
/// own reserves ([`crate::disks::DISKS_RESERVE_BYTES`],
/// [`crate::network::NETWORK_RESERVE_BYTES`]). Measured on the protocol's
/// encoder by `the_dashboard_reserves_cover_the_widest_dashboard`.
pub const DASHBOARD_RESERVE_BYTES: usize = 1_179_648;
/// What the drill-down's graph is charged in every catch-up snapshot: the
/// specification's allowance for four process histories of four series
/// (dashboard.md §7), 448 KiB, above the one graph of two series published
/// today.
pub const HISTORY_RESERVE_BYTES: usize = 458_752;
/// The narrowest a panel asks to be, in points: a layout hint (§10).
const PANEL_MIN_WIDTH: f64 = 440.0;
/// The height a device table keeps in the panel pane, in points: a hint.
const DEVICE_TABLE_HEIGHT: f64 = 150.0;
/// The height the process table and tree keep in the scrolling process
/// pane, at least, in points: a layout hint (§10).
const PROCESS_TABLE_MIN_HEIGHT: f64 = 280.0;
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
/// The time zone of the fallback tables' Time cells and the panels' own
/// sentences (`last read 08:00:01 UTC`): the server writes every time in
/// UTC, and the fallback's label says so, since its 8-byte Time cell cannot
/// (metrics-profile.md §8.2 F3; PX-073-G08).
pub const FALLBACK_TIME_ZONE_NOTE: &str = "times in UTC";
/// The lowest the process pane goes when the divider is dragged, in
/// points: the split keeps it on the pane (PX-070-G02's generic `Split`
/// child `minimum_size`), so a drag or a short window never collapses the
/// process list to nothing; it scrolls instead (§10, §22.4).
const PROCESS_PANE_MIN_HEIGHT: f64 = 160.0;
/// The host panels' window: the profile's 15 minutes.
pub const HOST_WINDOW_MS: u64 = MAX_WINDOW_MS;

/// What every presentation button says to assistive technology.
pub const TOGGLE_DESCRIPTION: &str = "Switches the panel between compact and expanded. \
     Expanded adds the panel's history graph and its samples table, recorded from when the \
     panel is expanded; compact keeps only the current figures and discards that history. \
     Changes nothing on the host.";

/// One of the four core panels, in default order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Panel {
    Cpu,
    Memory,
    Disk,
    Network,
}

/// A panel's presentation: the saved semantic choice, never geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Presentation {
    /// The current figures only: the meters, the memory detail or the
    /// device section.
    Compact,
    /// The current figures and the panel's history graph.
    Expanded,
}

/// The nodes and models of one panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelIds {
    pub column: NodeId,
    pub heading: NodeId,
    pub toggle: NodeId,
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
            toggle: NodeId::new(base + 2),
            body: NodeId::new(base + 3),
            graph: NodeId::new(base + 4),
            fallback: NodeId::new(base + 5),
            first_model: FIRST_MODEL + self.index() as u64 * MODELS_PER_GRAPH,
        }
    }

    /// The panel a presentation button belongs to.
    pub fn of_toggle(node: NodeId) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|panel| panel.ids().toggle == node)
    }

    const fn group(self) -> NodeId {
        match self {
            Self::Cpu | Self::Memory => PANEL_GROUP_1,
            Self::Disk | Self::Network => PANEL_GROUP_2,
        }
    }

    /// The default layout (dashboard.md §4): CPU and memory expanded, disk
    /// and network compact, no device expanded.
    pub const fn default_presentation(self) -> Presentation {
        match self {
            Self::Cpu | Self::Memory => Presentation::Expanded,
            Self::Disk | Self::Network => Presentation::Compact,
        }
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

    /// The section that holds the panel's compact figures, if it has one: the
    /// PX-055 disk section and the PX-056 network section (their lines and
    /// device tables), which the panel pane holds right under the panel
    /// groups, full width, so their long lines never widen a panel's graph.
    const fn section(self) -> Option<NodeId> {
        match self {
            Self::Disk => Some(crate::disks::DISKS),
            Self::Network => Some(crate::network::NETWORK),
            Self::Cpu | Self::Memory => None,
        }
    }

    fn toggle_label(self, presentation: Presentation) -> String {
        match presentation {
            Presentation::Compact => format!("Expand {} panel", self.name()),
            Presentation::Expanded => format!("Compact {} panel", self.name()),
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

    /// The panel's Show series/Hide series button: the Disk and Network
    /// panels' only (PX-073-G03).
    pub const fn device_button(self) -> Option<NodeId> {
        match self {
            Self::Disk => Some(DISK_SERIES),
            Self::Network => Some(NETWORK_SERIES),
            Self::Cpu | Self::Memory => None,
        }
    }

    /// The panel's word in a group's label.
    fn group_word(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "memory",
            Self::Disk => "disk",
            Self::Network => "network",
        }
    }

    /// What one of the panel's devices is called.
    fn device_noun(self) -> &'static str {
        match self {
            Self::Network => "interface",
            Self::Cpu | Self::Memory | Self::Disk => "disk",
        }
    }

    /// The label of the table the panel's devices are selected in.
    fn device_table_label(self) -> &'static str {
        match self {
            Self::Network => crate::network::TABLE_LABEL,
            Self::Cpu | Self::Memory | Self::Disk => crate::disks::TABLE_LABEL,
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

/// A panel group's label: the panels it holds, in order.
fn group_label(panels: &[Panel]) -> String {
    let text = match panels {
        [] => "No panels".to_string(),
        [one] => format!("{} panel", one.group_word()),
        many => format!(
            "{} panels",
            many.iter()
                .map(|panel| panel.group_word())
                .collect::<Vec<_>>()
                .join(" and ")
        ),
    };
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => text,
    }
}

/// What a device panel's Show series/Hide series button shows and does
/// (PX-073-G03): a refusal is worded in its label and the button is
/// disabled, so event validation refuses a click on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceControl {
    pub label: String,
    pub enabled: bool,
    pub change: Option<DeviceChange>,
}

/// The change an enabled Show series/Hide series button makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceChange {
    /// Show the series of the device with this series key.
    Show(String),
    /// Hide them.
    Hide(String),
}

/// The device control of `panel` for its layout state and the device
/// selected in its table: hidden or compact, nothing selected, no stable
/// identity, at the bound, or Show/Hide for the selected device. `keys` are
/// the series keys the panel shows or waits for, `waiting` how many of them
/// wait for their device to be listed (verification round 1, B1: a refusal
/// never says a waiting device is shown).
fn device_control_of(
    panel: Panel,
    shown: bool,
    presentation: Presentation,
    keys: &[String],
    waiting: usize,
    selected: Option<&DeviceRef>,
) -> DeviceControl {
    let noun = panel.device_noun();
    let a_noun = match noun {
        "interface" => "an interface",
        _ => "a disk",
    };
    let disabled = |label: String| DeviceControl {
        label,
        enabled: false,
        change: None,
    };
    if !shown {
        return disabled(format!(
            "Show the {} panel to show {a_noun}'s own series",
            panel.name()
        ));
    }
    if presentation == Presentation::Compact {
        return disabled(format!(
            "Expand the {} panel to show {a_noun}'s own series",
            panel.name()
        ));
    }
    let Some(device) = selected.filter(|device| device.panel() == panel) else {
        return disabled(format!(
            "Select {a_noun} in {} to show its own series",
            panel.device_table_label()
        ));
    };
    let name = crate::bounded(device.name(), MAX_LABEL_DEVICE_NAME_BYTES);
    let Some(key) = device.subject_key() else {
        return disabled(format!(
            "Interface {name} has no stable identity: its series cannot be shown"
        ));
    };
    if keys.contains(&key) {
        return DeviceControl {
            label: format!("Hide series of {noun} {name}"),
            enabled: true,
            change: Some(DeviceChange::Hide(key)),
        };
    }
    if keys.len() >= MAX_EXPANDED_DEVICES {
        return disabled(if waiting == 0 {
            format!(
                "Series of {name} not shown: {MAX_EXPANDED_DEVICES} {noun}s already show theirs; \
                 hide one first"
            )
        } else {
            format!(
                "Series of {name} not shown: {MAX_EXPANDED_DEVICES} {noun}s already show theirs \
                 or wait to be listed ({waiting} waiting); hide one or compact the panel first"
            )
        });
    }
    DeviceControl {
        label: format!("Show series of {noun} {name}"),
        enabled: true,
        change: Some(DeviceChange::Show(key)),
    }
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
            Self::MemoryUsed => "Memory used",
            Self::SwapUsed => "Swap used",
            Self::DiskRead => "Disk read",
            Self::DiskWrite => "Disk write",
            Self::NetReceive => "Receive",
            Self::NetTransmit => "Transmit",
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

    fn direction_words(&self) -> [&'static str; 2] {
        match self {
            Self::Disk(_) => ["read", "write"],
            Self::Interface(_) => ["rx", "tx"],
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
        }
    }

    fn wrote(&mut self, offset: u64, reading: Reading) {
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

#[derive(Debug, Clone)]
struct PanelState {
    panel: Panel,
    graph: SeriesGraph,
    presentation: Presentation,
    series: Vec<Tracked>,
    devices: Vec<DeviceRef>,
    summary: String,
}

/// The process the drill-down shows.
#[derive(Debug, Clone)]
struct Shown {
    key: ProcessKey,
    subject_label: String,
    cpu: SeriesId,
    resident: SeriesId,
}

#[derive(Debug, Clone)]
struct Drill {
    graph: SeriesGraph,
    shown: Option<Shown>,
    summary: String,
    /// The `(series, offset)` of each `stale` gap the timer wrote in the
    /// graph that the history has not read past yet (at most the two shown
    /// series): carried through every sync, and its series not due again.
    marked: Vec<(SeriesId, u64)>,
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
    drill: Option<Drill>,
    /// Set by a pause: the next accepted read of every rate series is a new
    /// baseline, never a mean across the pause (metrics-profile.md §5.2).
    rebaseline: bool,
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
    /// The device panels' Show series/Hide series buttons as published.
    controls: [DeviceControl; 2],
    /// The label and enablement of every [`PANEL_BUTTONS`] button as
    /// published, in that order: brought to the layout the dashboard holds
    /// on every path that changes it, a sample included.
    buttons: Vec<(String, bool)>,
    /// [`PANEL_LAYOUT`]'s accessible description as published: the layout
    /// shown ([`Self::description`]), never the one requested.
    description: String,
}

/// The node the process region's controls are created under: the process
/// pane once the dashboard is installed, the shell's column otherwise.
pub fn process_parent(session: &Session) -> NodeId {
    if session.with_store(|store| store.get_node(PROCESS_COLUMN).is_some()) {
        PROCESS_COLUMN
    } else {
        crate::COLUMN
    }
}

/// The nodes of the shell's column that move into the panel pane, in order.
/// The sampling controls lead it: they state the panels' interval and pause.
const PANEL_PANE_NODES: [NodeId; 4] = [
    crate::summary::SUMMARY,
    crate::summary::MEMORY_DETAIL,
    crate::METER_CONTROLS_ROW,
    crate::SAMPLING_ROW,
];
/// The nodes that stay in the shell's column above the `Split`: the title and
/// the status line, which hug their text, so the split takes the window's
/// remaining height.
const ABOVE_SPLIT: [NodeId; 2] = [crate::HEADING, crate::STATUS];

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
            rebaseline: false,
            order: Panel::ALL,
            hidden: [false; 4],
            pending: [Vec::new(), Vec::new()],
            controls: [Panel::Disk, Panel::Network].map(|panel| {
                device_control_of(panel, true, panel.default_presentation(), &[], 0, None)
            }),
            buttons: PANEL_BUTTONS
                .iter()
                .map(|(_, action)| {
                    let layout = PanelLayout::default();
                    (action.label(&layout), action.enabled(&layout))
                })
                .collect(),
            description: PanelLayout::default().describe(),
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
            .and_then(|drill| drill.shown.as_ref())
            .map(|shown| &shown.key)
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

    /// Creates the split, the panes, the panels and the graphs, moving the
    /// shell's host figures into the panel pane and its process controls
    /// into the process pane.
    fn create(
        &mut self,
        ui: &mut UiTransaction,
        history: Option<&History>,
    ) -> Result<(), StoreError> {
        let shell: Vec<NodeId> = ui
            .children_of(crate::COLUMN)
            .map(<[NodeId]>::to_vec)
            .unwrap_or_default();
        // The split fills the window: the shell's column fills the surface and the split fills
        // the column (the process table used to set the column's width; it is now in a pane).
        ui.apply_op(&Column::op_set_horizontal_alignment_for(
            crate::SURFACE,
            srui_sdk::HorizontalAlignment::Fill,
        ))?;
        ui.apply_op(&Column::op_set_horizontal_alignment_for(
            crate::COLUMN,
            srui_sdk::HorizontalAlignment::Fill,
        ))?;
        Split::builder(SPLIT)
            .parent(crate::COLUMN)
            .axis(SplitAxis::Stacked)
            .label("Host activity and processes")
            .accessible_description(
                "Host activity panels above, processes below. Drag the divider to trade one \
                 for the other; its position stays on this computer.",
            )
            .grow(1.0)
            .create(ui)?;
        Scroll::builder(PANEL_PANE).parent(SPLIT).create(ui)?;
        ui.set(PANEL_PANE, LABEL, "Host activity")?;
        Column::builder(PANELS)
            .parent(PANEL_PANE)
            .spacing_role(SpacingRole::Normal)
            .create(ui)?;
        ui.set(PANELS, LABEL, "Host activity panels")?;
        Scroll::builder(PROCESS_PANE)
            .parent(SPLIT)
            .grow(1.0)
            .create(ui)?;
        ui.set(PROCESS_PANE, LABEL, "Processes")?;
        Column::builder(PROCESS_COLUMN)
            .parent(PROCESS_PANE)
            .spacing_role(SpacingRole::Normal)
            .horizontal_alignment(srui_sdk::HorizontalAlignment::Fill)
            .create(ui)?;
        ui.set(PROCESS_COLUMN, LABEL, "Process list and inspector")?;
        ui.apply_op(&Operation::move_node(
            crate::SAMPLING_ROW,
            Some(PANELS),
            None,
        ))?;
        for node in shell
            .iter()
            .filter(|node| PANEL_PANE_NODES.contains(node) && **node != crate::SAMPLING_ROW)
        {
            ui.apply_op(&Operation::move_node(*node, Some(PANELS), None))?;
        }
        // The panel layout controls (PX-073-G03), right before the panels.
        let layout = PanelLayout::default();
        for operation in create_layout_controls(&layout) {
            ui.apply_op(&operation)?;
        }
        for (group, panels) in [PANEL_GROUP_1, PANEL_GROUP_2]
            .into_iter()
            .zip(layout.groups())
        {
            Row::builder(group)
                .parent(PANELS)
                .spacing_role(SpacingRole::Normal)
                .create(ui)?;
            ui.set(group, LABEL, group_label(&panels))?;
        }
        // Hidden panels are moved here, never deleted (§6.2).
        ui.apply_op(&Operation::create_node(
            PANELS_HIDDEN,
            TypeRef::COLUMN,
            Some(PANELS),
            None,
            [
                (PropertyRef::LABEL, Value::from("Hidden panels")),
                (
                    PropertyRef::VISIBILITY,
                    Value::from(EnumToken::from(Visibility::Collapsed)),
                ),
            ],
        ))?;
        for panel in Panel::ALL {
            let ids = panel.ids();
            let presentation = panel.default_presentation();
            Column::builder(ids.column)
                .parent(panel.group())
                .spacing_role(SpacingRole::Tight)
                .grow(1.0)
                .create(ui)?;
            ui.set(ids.column, LABEL, format!("{} panel", panel.name()))?;
            Text::builder(ids.heading)
                .parent(ids.column)
                .text(panel.name())
                .role(TextRole::Heading)
                .create(ui)?;
            Button::builder(ids.toggle)
                .parent(ids.column)
                .label(panel.toggle_label(presentation))
                .accessible_description(TOGGLE_DESCRIPTION)
                .create(ui)?;
            Column::builder(ids.body)
                .parent(ids.column)
                .spacing_role(SpacingRole::Tight)
                .visibility(visibility(presentation))
                .horizontal_alignment(srui_sdk::HorizontalAlignment::Fill)
                .create(ui)?;
            ui.set(ids.body, LABEL, panel.graph_label())?;
            // A device panel's Show series/Hide series button (PX-073-G03),
            // in the body above the graph: shown only while expanded.
            if let Some(button) = panel.device_button() {
                let slot = device_slot(panel).expect("a device panel");
                let control = &self.controls[slot];
                ui.apply_op(&Operation::create_node(
                    button,
                    TypeRef::BUTTON,
                    Some(ids.body),
                    None,
                    [
                        (PropertyRef::LABEL, Value::String(control.label.clone())),
                        (PropertyRef::ENABLED, Value::Bool(control.enabled)),
                        (
                            PropertyRef::ACCESSIBLE_DESCRIPTION,
                            Value::from(DEVICE_SERIES_DESCRIPTION),
                        ),
                    ],
                ))?;
            }
            // Layout hints only (§10): a graph has no natural width, so its body asks
            // for one; the client may give it more or clip it.
            ui.apply_op(&Column::op_set_minimum_size_for(
                ids.body,
                srui_sdk::Size::new(PANEL_MIN_WIDTH, 0.0),
            ))?;
            ui.apply_op(&Column::op_set_minimum_size_for(
                ids.column,
                srui_sdk::Size::new(PANEL_MIN_WIDTH, 0.0),
            ))?;
        }
        for section in Panel::ALL.iter().filter_map(|panel| panel.section()) {
            ui.apply_op(&Operation::move_node(section, Some(PANELS), None))?;
        }
        // The process table and tree keep rows to show inside the scrolling
        // process pane.
        for collection in [crate::TABLE, crate::TREE] {
            ui.apply_op(&Column::op_set_minimum_size_for(
                collection,
                srui_sdk::Size::new(0.0, PROCESS_TABLE_MIN_HEIGHT),
            ))?;
        }
        ui.apply_op(&Column::op_set_minimum_size_for(
            PROCESS_PANE,
            srui_sdk::Size::new(0.0, PROCESS_PANE_MIN_HEIGHT),
        ))?;
        // A device is selected in its table for its panel's Show series
        // button, and each table has a focus shortcut (PX-073-G03). The
        // selection is local presentation state the client reports (§22.5);
        // the server resolves it against the rows it published.
        for (table, shortcut) in DEVICE_TABLE_SHORTCUTS {
            ui.set(
                table,
                PropertyRef::SELECTION_MODE,
                Value::from(EnumToken::from(SelectionMode::Single)),
            )?;
            ui.set(table, PropertyRef::SHORTCUT, shortcut)?;
        }
        // The device tables keep a bounded height inside the scrolling panel pane.
        for table in [crate::disks::DISK_TABLE, crate::network::NETWORK_TABLE] {
            ui.apply_op(&Column::op_set_minimum_size_for(
                table,
                srui_sdk::Size::new(PANEL_MIN_WIDTH, DEVICE_TABLE_HEIGHT),
            ))?;
            ui.apply_op(&Column::op_set_maximum_size_for(
                table,
                srui_sdk::Size::new(f64::from(u16::MAX), DEVICE_TABLE_HEIGHT),
            ))?;
        }
        // Everything else under the column, below the sampling controls, is
        // the process region, in the order it was.
        for node in shell
            .iter()
            .filter(|node| !ABOVE_SPLIT.contains(node) && !PANEL_PANE_NODES.contains(node))
            .filter(|node| {
                Panel::ALL
                    .iter()
                    .all(|panel| panel.section() != Some(**node))
            })
        {
            ui.apply_op(&Operation::move_node(*node, Some(PROCESS_COLUMN), None))?;
        }
        let profile = Arc::clone(&self.profile);
        profile.transaction(ui, |m| {
            for panel in Panel::ALL {
                let graph = m.create_graph(self.graph_spec(panel))?;
                hint_fallback_height(m, panel.ids().fallback)?;
                self.panels.push(PanelState {
                    panel,
                    graph,
                    presentation: Presentation::Compact,
                    series: Vec::new(),
                    devices: Vec::new(),
                    summary: compact_summary(panel),
                });
                if panel.default_presentation() == Presentation::Expanded {
                    self.expand(m, panel)?;
                }
            }
            if let Some(history) = history {
                self.create_drill(m, history)?;
            }
            Ok(())
        })
    }

    /// Creates the drill-down graph under the inspector's history line, on
    /// the history recording's own timeline and window.
    fn create_drill(
        &mut self,
        m: &mut MetricsTxn<'_>,
        history: &History,
    ) -> Result<(), StoreError> {
        let Some(epoch_unix_ms) = history.recording().epoch_unix_ms() else {
            // A recording that began before 1970 has no profile epoch.
            return Ok(());
        };
        let index = m
            .store()
            .children_of(crate::INSPECTOR)
            .and_then(|children| {
                children
                    .iter()
                    .position(|node| *node == crate::INSPECTOR_HISTORY)
            })
            .map(|index| index + 1);
        let summary = drill_idle_summary(history);
        let graph = m.create_graph(GraphSpec {
            parent: crate::INSPECTOR,
            child_index: index,
            ids: GraphIds::sequential(
                DRILL_GRAPH,
                DRILL_FALLBACK,
                FIRST_MODEL + 4 * MODELS_PER_GRAPH,
            ),
            label: "Selected process history".to_string(),
            value_description: summary.clone(),
            fallback_label: format!("Selected process history samples, {FALLBACK_TIME_ZONE_NOTE}"),
            epoch_unix_ms,
            window_ms: history.window_ms(),
            primary_axis: AxisSpec::zero_based(Unit::Percent),
            secondary_axis: Some(AxisSpec::zero_based(Unit::Bytes)),
            utc_offset_seconds: 0,
        })?;
        hint_fallback_height(m, DRILL_FALLBACK)?;
        self.drill = Some(Drill {
            graph,
            shown: None,
            summary,
            marked: Vec::new(),
        });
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
        session.transaction(|ui| profile.transaction(ui, |m| staged.create_drill(m, history)))?;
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
        let specs: Vec<(Aggregate, SeriesSpec)> = panel
            .aggregates()
            .iter()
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
        for tracked in state.series.drain(..) {
            m.remove_series(&state.graph, tracked.id)?;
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
    /// control, every device control and every saved-view apply takes. One
    /// transaction of the panels' and their control rows' `MOVE_NODE`s into
    /// the two groups and the collapsed container, the groups', bodies' and
    /// buttons' visibility, label and enablement, and the series a
    /// presentation or device change adds or removes; never a node created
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
        selected: &[Option<DeviceRef>; 2],
    ) -> Result<bool, SessionError> {
        let from = self.layout();
        let target = self.reachable(target, system);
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
                for operation in staged.control_operations(selected) {
                    m.apply(operation)?;
                }
                Ok(())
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
        let mut taken: HashSet<String> = state
            .series
            .iter()
            .map(|tracked| series_cell(&tracked.spec.label))
            .collect();
        for (direction, word) in device.direction_words().into_iter().enumerate() {
            let spec = SeriesSpec {
                key: format!("{subject_key}/{word}"),
                label: free_label(word, name, &subject_key, &mut taken),
                axis: SeriesAxis::Primary,
                kind: SampleKind::Interval,
                interval_ms,
                subject_key: subject_key.clone(),
                subject_label: subject_label_of(name, &subject_key),
                unit: Unit::BytesPerSecond,
                denominator: None,
            };
            let id = m.add_series(&state.graph, spec.clone())?;
            state.series.push(Tracked::new(
                id,
                Source::Device(device.clone(), direction),
                spec,
            ));
        }
        state.devices.push(device);
        Ok(())
    }

    /// What `panel`'s Show series/Hide series button shows and does for the
    /// device `selected` in its table (PX-073-G03).
    pub fn device_control(&self, panel: Panel, selected: Option<&DeviceRef>) -> DeviceControl {
        device_control_of(
            panel,
            self.is_shown(panel),
            self.presentation(panel),
            &self.device_keys(panel),
            self.pending_devices(panel).len(),
            selected,
        )
    }

    /// The label, enablement and description sets that bring every control
    /// to the layout the dashboard holds and shows now, and both device
    /// buttons to the devices `selected` (by [`device_slot`]); nothing when
    /// they already say it. Every path that changes the layout held or shown
    /// (a control, a saved view, a sample that shows a waiting device or
    /// releases one, the safety net, the server API) ends with these, in its
    /// own transaction (verification round 1, B1).
    fn control_operations(&mut self, selected: &[Option<DeviceRef>; 2]) -> Vec<Operation> {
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
        for panel in [Panel::Disk, Panel::Network] {
            let slot = device_slot(panel).expect("a device panel");
            let node = panel.device_button().expect("a device panel");
            let control = self.device_control(panel, selected[slot].as_ref());
            let published = &self.controls[slot];
            if control.label != published.label {
                operations.push(Operation::set_property(
                    node,
                    PropertyRef::LABEL,
                    control.label.clone(),
                ));
            }
            if control.enabled != published.enabled {
                operations.push(Operation::set_property(
                    node,
                    PropertyRef::ENABLED,
                    control.enabled,
                ));
            }
            self.controls[slot] = control;
        }
        operations
    }

    /// Brings both device buttons to the device now `selected` in each
    /// table, in their own transaction (after a selection report); commits
    /// nothing when they already show it.
    pub fn publish_device_controls(
        &mut self,
        session: &Session,
        selected: &[Option<DeviceRef>; 2],
    ) -> Result<bool, SessionError> {
        let mut staged = self.clone();
        let operations = staged.control_operations(selected);
        if operations.is_empty() {
            return Ok(false);
        }
        session.transaction(|ui| {
            for operation in &operations {
                ui.apply_op(operation)?;
            }
            Ok(())
        })?;
        *self = staged;
        Ok(true)
    }

    /// Shows `device`'s own two series in its panel, from the next sample,
    /// bounded by [`MAX_EXPANDED_DEVICES`]; `system` is the latest accepted
    /// sample, which must list the device. A refusal changes nothing and
    /// commits nothing. The user's control is the device button, through
    /// [`Self::set_layout`]; this names the refusal for a server caller.
    pub fn show_device(
        &mut self,
        session: &Session,
        device: DeviceRef,
        system: Option<&SystemSample>,
        selected: &[Option<DeviceRef>; 2],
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
                for operation in staged.control_operations(selected) {
                    m.apply(operation)?;
                }
                Ok(())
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
        selected: &[Option<DeviceRef>; 2],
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
                for operation in staged.control_operations(selected) {
                    m.apply(operation)?;
                }
                Ok(())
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
        for tracked in state.series.drain(..) {
            match &tracked.source {
                Source::Device(shown, _) if shown == device => {
                    m.remove_series(&state.graph, tracked.id)?;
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
    /// one transaction, with the drill-down brought up to `history` and the
    /// device buttons to the devices `selected` in their tables.
    #[allow(clippy::too_many_arguments)]
    pub fn publish_sample(
        &mut self,
        session: &Session,
        now: Duration,
        interval: Duration,
        system: Option<&SystemSample>,
        history: Option<&History>,
        target: Option<DrillTarget<'_>>,
        selected: &[Option<DeviceRef>; 2],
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
                    // The device buttons follow the devices the sample
                    // listed, showed or released (PX-073-G03).
                    for operation in staged.control_operations(selected) {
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
                        return Err(retry);
                    }
                }
            }
            Err(error) => return Err(error),
        }
        *self = staged;
        Ok(())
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
        for state in &mut self.panels {
            if state.presentation == Presentation::Compact {
                continue;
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
                    for id in &ids {
                        m.remove_series(&state.graph, *id)?;
                    }
                    state.series.retain(|tracked| !ids.contains(&tracked.id));
                    state.devices.retain(|shown| *shown != device);
                }
            }
            // A renamed device keeps its identity and its series; its labels
            // follow the name, told apart from every other series' fallback
            // cell (D1) as `show_device` tells them apart.
            let labels = system.map_or_else(Vec::new, |system| device_labels(state, system));
            for (index, tracked) in state.series.iter_mut().enumerate() {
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
                        update_descriptor(m, &state.graph, tracked.id, &tracked.spec)?;
                    }
                }
                mark_due_stale(m, &state.graph, tracked, offset)?;
                let Some(at) = tracked.read_offset(offset) else {
                    continue;
                };
                m.record(&state.graph, tracked.id, at, reading)?;
                tracked.wrote(at, reading);
                tracked.last_read = Some(at);
            }
            let summary = panel_summary(state, epoch, interval_ms);
            if summary != state.summary {
                m.set_value_description(&state.graph, summary.clone())?;
                state.summary = summary;
            }
        }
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
            for tracked in &mut state.series {
                tracked.spec.interval_ms = interval_ms;
                update_descriptor(m, &state.graph, tracked.id, &tracked.spec)?;
            }
        }
        if let Some(drill) = &self.drill {
            for id in drill
                .shown
                .iter()
                .flat_map(|shown| [shown.cpu, shown.resident])
            {
                let mut spec = drill_spec_of(m.store(), &drill.graph, id)?;
                spec.interval_ms = interval_ms;
                update_descriptor(m, &drill.graph, id, &spec)?;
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
        session.transaction(|ui| {
            profile.transaction(ui, |m| {
                let offset = staged.offset(now);
                let (epoch, interval_ms) = (staged.epoch_unix_ms, staged.interval_ms);
                for state in &mut staged.panels {
                    for tracked in &mut state.series {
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
                        m.record(&state.graph, tracked.id, at, paused)?;
                        tracked.wrote(at, paused);
                    }
                    let summary = panel_summary(state, epoch, interval_ms);
                    if summary != state.summary && state.presentation == Presentation::Expanded {
                        m.set_value_description(&state.graph, summary.clone())?;
                        state.summary = summary;
                    }
                }
                staged.rebaseline = true;
                staged.sync_drill(m, interval, history, target)
            })?;
            staged.follow_newest_fallback_rows(ui)
        })?;
        *self = staged;
        Ok(())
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

    /// Shows exactly the samples the history recorded for the target's whole
    /// `ProcessKey`: a new target replaces the series (new series ids,
    /// metrics-profile.md §5.6: another subject is another series), the same
    /// target appends what was recorded since, and anything else rebuilds the
    /// series by delete-then-insert (PX-090's reuse plan).
    fn sync_drill(
        &mut self,
        m: &mut MetricsTxn<'_>,
        interval: Duration,
        history: Option<&History>,
        target: Option<DrillTarget<'_>>,
    ) -> Result<(), StoreError> {
        let Some(drill) = &mut self.drill else {
            return Ok(());
        };
        let Some(history) = history else {
            return Ok(());
        };
        let interval_ms = interval_ms(interval);
        let recorded =
            target.and_then(|target| history.get(target.key).map(|entry| (target, entry)));
        let same = matches!((&drill.shown, recorded), (Some(shown), Some((target, _))) if shown.key == *target.key);
        if !same {
            if let Some(shown) = drill.shown.take() {
                m.remove_series(&drill.graph, shown.cpu)?;
                m.remove_series(&drill.graph, shown.resident)?;
            }
            if let Some((target, _)) = recorded {
                let subject_key = format!("process:{:016x}", key_digest(target.key));
                let subject_label = drill_subject(target.subject);
                let [cpu, resident] =
                    [ProcessSeries::CpuShare, ProcessSeries::Resident].map(|series| SeriesSpec {
                        key: match series {
                            ProcessSeries::CpuShare => "process/cpu".to_string(),
                            ProcessSeries::Resident => "process/resident".to_string(),
                        },
                        label: series.label().to_string(),
                        axis: match series {
                            ProcessSeries::CpuShare => SeriesAxis::Primary,
                            ProcessSeries::Resident => SeriesAxis::Secondary,
                        },
                        kind: match series {
                            ProcessSeries::CpuShare => SampleKind::Interval,
                            ProcessSeries::Resident => SampleKind::Instant,
                        },
                        interval_ms,
                        subject_key: subject_key.clone(),
                        subject_label: subject_label.clone(),
                        unit: series.unit(),
                        denominator: match series {
                            ProcessSeries::CpuShare => Some("of one CPU".to_string()),
                            ProcessSeries::Resident => None,
                        },
                    });
                let cpu = m.add_series(&drill.graph, cpu)?;
                let resident = m.add_series(&drill.graph, resident)?;
                drill.marked.clear();
                drill.shown = Some(Shown {
                    key: target.key.clone(),
                    subject_label,
                    cpu,
                    resident,
                });
            }
        }
        let carried = if let (Some(shown), Some((target, entry))) = (&mut drill.shown, recorded) {
            // The label is the current row's (PX-090 hand-off (a)).
            let subject_label = drill_subject(target.subject);
            if subject_label != shown.subject_label {
                for id in [shown.cpu, shown.resident] {
                    let mut spec = drill_spec_of(m.store(), &drill.graph, id)?;
                    spec.subject_label = subject_label.clone();
                    update_descriptor(m, &drill.graph, id, &spec)?;
                }
                shown.subject_label = subject_label;
            }
            let mut figures = [None; 2];
            for (id, series) in [
                (shown.cpu, ProcessSeries::CpuShare),
                (shown.resident, ProcessSeries::Resident),
            ] {
                let mut want: Vec<(u64, Reading)> = entry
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
                // (Codex review of PR #139). `drill.marked` names exactly
                // the gaps the graph holds that the history does not.
                if let Some(position) = drill.marked.iter().position(|(series, _)| *series == id) {
                    let gap = drill.marked[position].1;
                    let read_since = want.iter().any(|(offset, reading)| {
                        *offset == gap
                            || (*offset > gap && *reading != Reading::Gap(GapReason::Paused))
                    });
                    if read_since {
                        drill.marked.swap_remove(position);
                    } else {
                        let at = want.partition_point(|(offset, _)| *offset < gap);
                        want.insert(at, (gap, Reading::Gap(GapReason::Stale)));
                    }
                }
                figures[series.index()] = want.last().map(|(_, reading)| *reading);
                mirror(m, &drill.graph, id, &want)?;
            }
            Some(figures)
        } else {
            None
        };
        let summary = match (&drill.shown, recorded, carried) {
            (Some(shown), Some((_, entry)), Some(figures)) => {
                drill_summary(history, &shown.subject_label, entry, figures, interval_ms)
            }
            _ => drill_idle_summary(history),
        };
        if summary != drill.summary {
            m.set_value_description(&drill.graph, summary.clone())?;
            drill.summary = summary;
        }
        Ok(())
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
        host.chain(drill).min()
    }

    fn drill_deadlines(&self, history: Option<&History>) -> Vec<(SeriesId, u64)> {
        let (Some(drill), Some(history)) = (&self.drill, history) else {
            return Vec::new();
        };
        let Some(shown) = &drill.shown else {
            return Vec::new();
        };
        let Some(entry) = history.get(&shown.key) else {
            return Vec::new();
        };
        [
            (shown.cpu, ProcessSeries::CpuShare),
            (shown.resident, ProcessSeries::Resident),
        ]
        .into_iter()
        .filter_map(|(id, series)| {
            entry
                .stale_deadline(series, self.interval_ms)
                .map(|deadline| (id, deadline))
        })
        .filter(|(id, _)| drill.marked.iter().all(|(series, _)| series != id))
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
        if !host_due && drill_due.is_empty() {
            return Ok(0);
        }
        let mut staged = self.clone();
        let profile = Arc::clone(&self.profile);
        let marked = session.transaction(|ui| {
            let marked = profile.transaction(ui, |m| {
                let mut marked = 0;
                let (epoch, interval_ms) = (staged.epoch_unix_ms, staged.interval_ms);
                for state in &mut staged.panels {
                    let before = marked;
                    for tracked in &mut state.series {
                        if mark_due_stale(m, &state.graph, tracked, offset.saturating_add(1))? {
                            marked += 1;
                        }
                    }
                    if marked > before {
                        let summary = panel_summary(state, epoch, interval_ms);
                        if summary != state.summary {
                            m.set_value_description(&state.graph, summary.clone())?;
                            state.summary = summary;
                        }
                    }
                }
                if let (Some(drill), Some(history)) = (&mut staged.drill, history) {
                    let before = marked;
                    for (id, deadline) in &drill_due {
                        let last_success = drill
                            .shown
                            .as_ref()
                            .and_then(|shown| history.get(&shown.key))
                            .and_then(|entry| {
                                let series = if *id == drill.shown.as_ref()?.cpu {
                                    ProcessSeries::CpuShare
                                } else {
                                    ProcessSeries::Resident
                                };
                                entry.series(series).last_success()
                            });
                        if m.mark_stale_if_due_after(&drill.graph, *id, *deadline, last_success)? {
                            marked += 1;
                        }
                        // Marked now, or found already marked: not due again
                        // until the history reads past the gap.
                        if let Some((gap, Reading::Gap(GapReason::Stale))) =
                            held(m.store(), &drill.graph, *id)?.last().copied()
                        {
                            drill.marked.retain(|(series, _)| series != id);
                            drill.marked.push((*id, gap));
                        }
                    }
                    // The graph's summary follows the stale gaps it now
                    // holds, as the host panels' do (Codex review of PR #139).
                    if marked > before {
                        if let Some((shown, entry)) = drill
                            .shown
                            .as_ref()
                            .and_then(|shown| history.get(&shown.key).map(|entry| (shown, entry)))
                        {
                            let newest = |id| {
                                held(m.store(), &drill.graph, id)
                                    .map(|items| items.last().map(|(_, reading)| *reading))
                            };
                            let figures = [newest(shown.cpu)?, newest(shown.resident)?];
                            let summary = drill_summary(
                                history,
                                &shown.subject_label,
                                entry,
                                figures,
                                interval_ms,
                            );
                            if summary != drill.summary {
                                m.set_value_description(&drill.graph, summary.clone())?;
                                drill.summary = summary;
                            }
                        }
                    }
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
            .map(|state| &state.graph)
            .chain(self.drill.as_ref().map(|drill| &drill.graph));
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

/// The items `id` holds in the store, oldest first.
fn held(
    store: &SemanticStore,
    graph: &SeriesGraph,
    id: SeriesId,
) -> Result<Vec<(u64, Reading)>, StoreError> {
    let ns = namespace_of(store, graph)?;
    let (_, item) = descriptor(store, graph, id)?;
    let slot = match property(&item, ns.prop(props::SAMPLES_MODEL)) {
        Some(Value::UnsignedInt(slot)) => ModelId::new(*slot),
        _ => return Err(inconsistent("a descriptor names no slot")),
    };
    let model = store
        .get_model(slot)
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
    let held_now = held(m.store(), graph, id)?;
    if held_now == want {
        return Ok(());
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

/// The operations that create the panel layout controls (PX-073-G03) at the
/// end of the panel pane's column: [`PANEL_LAYOUT`], one `Row` per panel in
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
        Some(PANELS),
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
/// (PX-073-G03): the panel columns moved into their groups (the first two
/// shown panels, then the rest) and the hidden ones into [`PANELS_HIDDEN`],
/// the control rows into panel order, and every group label and
/// visibility, body visibility, button label and enablement, and the layout
/// description that changes. Nothing already in place is moved or set.
fn arrange(ui: &mut UiTransaction, from: &PanelLayout, to: &PanelLayout) -> Result<(), StoreError> {
    let columns = |panels: &[Panel]| -> Vec<NodeId> {
        panels.iter().map(|panel| panel.ids().column).collect()
    };
    let [first, second] = to.groups();
    place(ui, PANEL_GROUP_1, &columns(&first))?;
    place(ui, PANEL_GROUP_2, &columns(&second))?;
    place(ui, PANELS_HIDDEN, &columns(&to.hidden()))?;
    place(
        ui,
        PANEL_LAYOUT,
        &to.order().map(|panel| panel.controls().row),
    )?;
    for ((group, now), before) in [PANEL_GROUP_1, PANEL_GROUP_2]
        .into_iter()
        .zip(to.groups())
        .zip(from.groups())
    {
        let label = group_label(&now);
        if label != group_label(&before) {
            ui.set(group, LABEL, label)?;
        }
        if now.is_empty() != before.is_empty() {
            let shown = if now.is_empty() {
                Visibility::Collapsed
            } else {
                Visibility::Visible
            };
            ui.set(
                group,
                PropertyRef::VISIBILITY,
                Value::from(EnumToken::from(shown)),
            )?;
        }
    }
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
    let mut taken: HashSet<String> = state
        .series
        .iter()
        .zip(&names)
        .filter(|(_, named)| named.is_none())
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
            let word = device.direction_words()[*direction];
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

fn drill_idle_summary(history: &History) -> String {
    cut(
        &format!(
            "No recorded process selected: select a process to see the samples recording {} took of it",
            history.recording().id()
        ),
        MAX_SUMMARY_BYTES,
    )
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
    cut(
        &format!(
            "{subject}: CPU {} of one CPU, resident {}{sampled}, every {}; recorded since {} UTC in recording {}{ended}",
            figure(ProcessSeries::CpuShare),
            figure(ProcessSeries::Resident),
            interval_text(interval_ms),
            format_clock(epoch.saturating_add(entry.since_ms()), 0),
            history.recording().id(),
        ),
        MAX_SUMMARY_BYTES,
    )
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
        let alpha_series = dashboard
            .drill
            .as_ref()
            .unwrap()
            .shown
            .as_ref()
            .unwrap()
            .cpu;
        dashboard
            .publish_drill(&session, interval, Some(&history), target(&beta))
            .unwrap();
        assert_eq!(dashboard.drill_key(), Some(&beta));
        let beta_series = dashboard
            .drill
            .as_ref()
            .unwrap()
            .shown
            .as_ref()
            .unwrap()
            .cpu;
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
        let none: [Option<DeviceRef>; 2] = [None, None];
        let expanded = PanelAction::Presentation(Panel::Network).apply(&dashboard.layout());
        assert!(dashboard
            .set_layout(&session, &expanded, None, &none)
            .unwrap());
        let eth = DeviceRef::Interface(crate::network::InterfaceKey {
            identity: crate::network::Identity::Indexed {
                ifindex: 2,
                instance: Some(100),
            },
            name: "eth0".into(),
        });
        let first = system("eth0");
        assert_eq!(
            dashboard
                .show_device(&session, eth, Some(&first), &none)
                .unwrap(),
            Ok(())
        );
        dashboard
            .publish_sample(
                &session,
                Duration::from_secs(1),
                interval,
                Some(&first),
                None,
                None,
                &none,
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
                &none,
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

    /// Verification round 1, B1: a refusal at the bound never says that a
    /// device waiting to be listed shows its series.
    #[test]
    fn the_refusal_at_the_bound_counts_waiting_devices_as_waiting() {
        let keys: Vec<String> = (0..MAX_EXPANDED_DEVICES)
            .map(|index| format!("disk:8:{index}"))
            .collect();
        let sdi = DeviceRef::Disk(DeviceKey {
            name: "sdi".into(),
            major: 8,
            minor: 128,
            diskseq: Some(9),
        });
        let at = |waiting| {
            device_control_of(
                Panel::Disk,
                true,
                Presentation::Expanded,
                &keys,
                waiting,
                Some(&sdi),
            )
        };
        assert_eq!(
            at(0).label,
            "Series of sdi not shown: 8 disks already show theirs; hide one first"
        );
        assert_eq!(
            at(2).label,
            "Series of sdi not shown: 8 disks already show theirs or wait to be listed \
             (2 waiting); hide one or compact the panel first"
        );
        assert!(!at(2).enabled && at(2).change.is_none());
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
