//! PX-073-G01 acceptance in process: the native host dashboard and the
//! sampled process-history drill-down, driven by a fake clock and scripted
//! scans (dashboard.md §§4–8, metrics-profile.md §§5, 8, 9; D1 §§6–8, 11.1,
//! 12, 18, 22, 26).
//!
//! * The window (PX-073-G16; `window_layout_test.rs` is its acceptance): the
//!   four cards in the graph band, the process table and tree beside the
//!   inspector on the Processes page, the two history graphs in the
//!   inspector, what the window does not show parked, and the metrics
//!   profile registered as the session's commit validator before any profile
//!   content.
//! * Units, intervals, independent timestamps, gaps and current values; a
//!   figure the collector could not state is a gap with its reason, never 0.
//! * Pause gaps and a new rate baseline after them; staleness by the timer at
//!   the deadline, and a series that keeps warming up is never stale.
//! * A device's own series are its page's inspector graph's, never the
//!   card's; the server API bounds them at eight devices per panel and the
//!   table's selection shows one; a vanished device releases its series;
//!   missing optional hardware never suppresses the core panels.
//! * Selection, filter and rows untouched by panel updates.
//! * The drill-down shows exactly what the history recorded for the target's
//!   whole `ProcessKey`, labelled from the current row; an exited process's
//!   history is read-only.
//! * Steady-state traffic of the default and fully expanded layouts (every
//!   card, the process history, one disk and one interface selected) against
//!   dashboard.md §7's bound, and the snapshot reserves against the widest
//!   dashboard the store can hold.

use srui_process_explorer::dashboard::{
    is_dashboard_node, DeviceRef, DeviceRefusal, Panel, Presentation, DASHBOARD_RESERVE_BYTES,
    DRILL_FALLBACK, DRILL_GRAPH, FIRST_MODEL, GRAPHS, HISTORY_RESERVE_BYTES, MAX_EXPANDED_DEVICES,
    MODELS_PER_GRAPH, PANELS_HIDDEN, PANEL_LAYOUT,
};
use srui_process_explorer::disks::{DeviceKey, DISK_MODEL, DISK_TABLE};
use srui_process_explorer::history::{
    History, HistoryConfig, ProcessSeries, Recording, RecordingId,
};
use srui_process_explorer::network::{Identity, InterfaceKey, NETWORK_MODEL, NETWORK_TABLE};
use srui_process_explorer::panel_layout::PanelAction;
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::recorded::{
    RECORDED_CPU_FALLBACK, RECORDED_CPU_GRAPH, RECORDED_RESIDENT_FALLBACK, RECORDED_RESIDENT_GRAPH,
};
use srui_process_explorer::refresh::ProcessView;
use srui_process_explorer::source::{
    BootId, CappedRecords, Completeness, CpuInterval, CpuUsage, CreationToken, DiskActivity,
    DiskCounters, DiskDevice, DiskInterval, DiskKind, DiskRate, DiskTopology, DisplayName,
    EnumerationIssue, FigureGap, HostId, IssueScope, Lineage, MemoryFigures, MissingReason,
    NetActivity, NetCounters, NetInterface, NetInterval, NetKind, NetRate, NetTopology, Observed,
    PidNamespaceId, ProcessKey, ProcessRecord, ProcessSnapshot, ProcessSource, SkippedRecords,
    SnapshotTime, SourceId, SwapFigures, SysfsCheck, SystemCpu, SystemCpuInterval, SystemSample,
    ThreadScan, KIND_NOT_COLLECTED, OWNER_NOT_COLLECTED,
};
use srui_process_explorer::window::{self, DRILL_RESIDENT_FALLBACK, DRILL_RESIDENT_GRAPH};
use srui_process_explorer::{
    COLUMN, FILTER_INPUT, HEADING, INSPECTOR, INSPECTOR_HISTORY, MODEL, SAMPLING_ROW, STATUS, TABLE,
};
use srui_sdk::metrics::{GapReason, Reading};
use srui_sdk::{ItemId, ModelId, NodeId, Operation, PropertyRef, TypeRef, Value};
use srui_sessiond::Session;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

const SOURCE: &str = "dashboard-fixture";
const CLIENT: &[u8] = b"dashboard-client-instance";
const EPOCH: u64 = 1_800_000_000;
const SECOND: u64 = 1000;

fn key(pid: u32, token: &str) -> ProcessKey {
    ProcessKey {
        source: SourceId(SOURCE.into()),
        host: Observed::Known(HostId("host".into())),
        boot: Observed::Known(BootId("boot".into())),
        pid_namespace: Observed::Known(PidNamespaceId(7)),
        pid: Observed::Known(pid),
        creation: CreationToken::Opaque(token.into()),
        thread: None,
    }
}

fn record(pid: u32, token: &str, name: &str, ticks: u64) -> ProcessRecord {
    ProcessRecord {
        state: srui_process_explorer::source::STATE_NOT_COLLECTED,
        kind: KIND_NOT_COLLECTED,
        lineage: Lineage::new(if pid == 1 { 0 } else { 1 }, u64::from(pid)),
        owner: OWNER_NOT_COLLECTED,
        key: key(pid, token),
        display_name: DisplayName::from(name),
        resident: Observed::Known(u64::from(pid) << 12),
        cpu: CpuUsage::Measured(CpuInterval {
            ticks,
            ticks_per_second: 100,
            elapsed: Duration::from_secs(1),
        }),
    }
}

fn processes() -> Vec<ProcessRecord> {
    vec![record(1, "i", "init", 1), record(300, "w", "worker", 25)]
}

fn disk(index: u32, read: u64, written: u64) -> DiskDevice {
    let name = format!("sd{}", char::from(b'a' + index as u8));
    DiskDevice {
        counters: DiskCounters {
            major: 8,
            minor: index * 16,
            name,
            reads: 1,
            sectors_read: read,
            writes: 1,
            sectors_written: written,
            in_flight: 0,
            io_ms: 1,
            discards: None,
            flushes: None,
        },
        topology: Ok(DiskTopology {
            kind: DiskKind::Disk,
            lower: Vec::new(),
            lower_omitted: 0,
            diskseq: Some(u64::from(index) + 1),
            stable_id: None,
            iostats: Some(true),
        }),
        rate: DiskRate::Measured(DiskInterval {
            elapsed: Duration::from_secs(1),
            reads: 10,
            sectors_read: read,
            writes: 10,
            sectors_written: written,
            io_ms: 5,
            discard_sectors: None,
            flushes: None,
        }),
    }
}

fn interface(index: u32, rx: u64, tx: u64) -> NetInterface {
    NetInterface {
        counters: NetCounters {
            name: format!("eth{index}"),
            rx_bytes: rx,
            rx_packets: 1,
            tx_bytes: tx,
            tx_packets: 1,
        },
        topology: Ok(NetTopology {
            kind: NetKind::Hardware { bus: None },
            ifindex: index + 2,
            iflink: index + 2,
            instance: Some(u64::from(index) + 100),
            lower: Vec::new(),
            lower_omitted: 0,
            master: None,
        }),
        rate: NetRate::Measured {
            interval: NetInterval {
                elapsed: Duration::from_secs(1),
                rx_bytes: rx,
                rx_packets: 10,
                tx_bytes: tx,
                tx_packets: 10,
            },
            renamed_from: None,
        },
    }
}

/// A measured host at step `n`: `devices` disks and interfaces whose rates
/// vary with `n`, so every sample is a new value of a typical width.
fn host(n: u64, devices: u32) -> SystemSample {
    let wobble = n % 7;
    SystemSample {
        cpu: SystemCpu::Measured(SystemCpuInterval {
            busy: 300 + wobble * 37,
            total: 1000,
            cpus: Some(4),
        }),
        memory: Ok(MemoryFigures {
            total: 8 << 30,
            available: (5 << 30) - wobble * (13 << 20),
        }),
        swap: Ok(SwapFigures {
            total: 2 << 30,
            free: (1 << 30) + wobble * (7 << 20),
        }),
        disks: Ok(DiskActivity {
            devices: (0..devices)
                .map(|index| {
                    disk(
                        index,
                        2048 + wobble * 311 + u64::from(index),
                        4096 + wobble * 97,
                    )
                })
                .collect(),
            not_read: 0,
            truncated: false,
        }),
        network: Ok(NetActivity {
            interfaces: (0..devices)
                .map(|index| interface(index, 1_250_000 + wobble * 4321, 85_000 + wobble * 17))
                .collect(),
            not_read: 0,
            truncated: false,
            sysfs: SysfsCheck::Matches,
        }),
        ..SystemSample::not_provided()
    }
}

/// One scan.
#[derive(Clone)]
struct Step {
    records: Vec<ProcessRecord>,
    completeness: Completeness,
    system: SystemSample,
}

fn measured(n: u64, devices: u32) -> Step {
    Step {
        records: processes(),
        completeness: Completeness::Complete,
        system: host(n, devices),
    }
}

fn unreadable_root() -> Step {
    Step {
        records: Vec::new(),
        completeness: Completeness::from_scan(
            SkippedRecords::unenumerable(),
            vec![EnumerationIssue {
                scope: IssueScope::Root,
                reason: MissingReason::Denied,
                detail: "the process list could not be read".into(),
            }],
        ),
        system: SystemSample::not_provided(),
    }
}

/// Publishes the next step, or a generated one after the script runs out.
struct Script {
    steps: Vec<Step>,
    next: usize,
    then: fn(u64) -> Step,
}

impl ProcessSource for Script {
    fn status_text(&self) -> &str {
        "Read-only · Dashboard fixture"
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let n = self.next as u64;
        let step = self
            .steps
            .get(self.next)
            .cloned()
            .unwrap_or_else(|| (self.then)(n));
        self.next += 1;
        ProcessSnapshot {
            source: SourceId(SOURCE.into()),
            sampled_at: SnapshotTime(UNIX_EPOCH + Duration::from_secs(EPOCH + n)),
            records: step.records,
            vanished: 0,
            capped: CappedRecords::none(),
            completeness: step.completeness,
            system: step.system,
            threads: ThreadScan::NotProvided,
        }
    }
}

#[derive(Debug)]
struct FakeClock(Mutex<Duration>);

impl MonotonicClock for FakeClock {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
}

struct Harness {
    session: Session,
    view: ProcessView,
    source: Script,
    clock: Arc<FakeClock>,
}

fn steady(n: u64) -> Step {
    measured(n, 2)
}

fn wide(n: u64) -> Step {
    measured(n, 10)
}

impl Harness {
    /// A view over `steps` (the first is the start's) with the dashboard
    /// installed, and the history on when `history` is.
    fn new(steps: Vec<Step>, then: fn(u64) -> Step, history: bool) -> Self {
        let session = Session::mint();
        let mut source = Script {
            steps,
            next: 0,
            then,
        };
        let clock = Arc::new(FakeClock(Mutex::new(Duration::ZERO)));
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
        if history {
            view.enable_history_with(
                &session,
                History::new(
                    HistoryConfig::default(),
                    Recording::new(
                        RecordingId::new(0xd001),
                        UNIX_EPOCH + Duration::from_secs(EPOCH),
                        Duration::ZERO,
                    ),
                ),
            )
            .unwrap();
        }
        view.install_dashboard(&session).unwrap();
        Self {
            session,
            view,
            source,
            clock,
        }
    }

    fn at(&self, ms: u64) {
        *self.clock.0.lock().unwrap() = Duration::from_millis(ms);
    }

    fn refresh_at(&mut self, ms: u64) {
        self.at(ms);
        self.view.refresh(&self.session, &mut self.source).unwrap();
    }

    fn item(&self, pid: u32) -> ItemId {
        self.session.with_store(|store| {
            store
                .get_model(MODEL)
                .unwrap()
                .items
                .values()
                .find(|item| {
                    matches!(&item.value, Value::List(cells)
                        if cells[0] == Value::UnsignedInt(u64::from(pid)))
                })
                .map(|item| item.item_id)
                .unwrap_or_else(|| panic!("PID {pid} is shown"))
        })
    }

    /// Starts recording the selected process, whose history then outlives the
    /// selection.
    fn record_selected(&mut self) {
        use srui_process_explorer::refresh::CommandOf;
        let revision = self.session.current_revision();
        assert!(self
            .view
            .request_recording(&self.session, CLIENT, revision, CommandOf::Inspector)
            .unwrap());
    }

    fn select(&mut self, pid: u32) {
        let item = self.item(pid);
        self.view
            .select_item(&self.session, CLIENT, Some(item))
            .unwrap();
    }

    /// Selects the row named `name` in a device table: what puts that
    /// device's own series in its page's inspector graph (PX-073-G16).
    fn select_device(&mut self, table: NodeId, model: ModelId, name: &str) {
        let item = self.session.with_store(|store| {
            store
                .get_model(model)
                .unwrap()
                .items
                .values()
                .find(|item| {
                    matches!(&item.value, Value::List(cells)
                        if cells.first() == Some(&Value::String(name.into())))
                })
                .map(|item| item.item_id)
                .unwrap_or_else(|| panic!("{name} is a row of {model:?}"))
        });
        self.view
            .select_device(&self.session, table, Some(item))
            .unwrap();
    }

    /// Every series of `graph` (its node), as `(series label, items)`.
    fn series(&self, graph: NodeId) -> Vec<(String, Vec<(u64, Reading)>)> {
        series_in(&self.session, graph)
    }

    /// The process history as the inspector shows it: the CPU graph's
    /// series, then the resident-memory graph's (PX-073-G16: two graphs on
    /// one time axis, one series each).
    fn drill(&self) -> Vec<(String, Vec<(u64, Reading)>)> {
        let mut series = self.series(DRILL_GRAPH);
        series.extend(self.series(DRILL_RESIDENT_GRAPH));
        series
    }
}

/// The Disks or the Network page's inspector graph and its fallback table:
/// where a device's own series are.
fn device_graph(panel: Panel) -> (NodeId, NodeId) {
    let page = window::device_page(panel).expect("a device panel");
    (page.graph, page.fallback)
}

/// The first model (the `SeriesSet`) of the graph whose node is `graph`:
/// the four cards', the two history graphs', then the two device
/// inspectors' (dashboard.rs's graph slots).
fn first_model(graph: NodeId) -> u64 {
    let card = Panel::ALL
        .iter()
        .position(|panel| panel.ids().graph == graph)
        .map(|slot| slot as u64);
    let history = [DRILL_GRAPH, DRILL_RESIDENT_GRAPH]
        .iter()
        .position(|node| *node == graph)
        .map(|slot| 4 + slot as u64);
    let recorded = [RECORDED_CPU_GRAPH, RECORDED_RESIDENT_GRAPH]
        .iter()
        .position(|node| *node == graph)
        .map(|slot| 8 + slot as u64);
    let device = [Panel::Disk, Panel::Network]
        .iter()
        .position(|panel| device_graph(*panel).0 == graph)
        .map(|slot| 6 + slot as u64);
    let slot = card
        .or(history)
        .or(device)
        .or(recorded)
        .unwrap_or_else(|| panic!("{graph} is a graph"));
    assert!(slot < GRAPHS);
    FIRST_MODEL + slot * MODELS_PER_GRAPH
}

/// Every series of `graph` (its node) in `session`, as `(series label, items)`.
fn series_in(session: &Session, graph: NodeId) -> Vec<(String, Vec<(u64, Reading)>)> {
    let this = SeriesReader { session };
    this.read(graph)
}

struct SeriesReader<'a> {
    session: &'a Session,
}

impl SeriesReader<'_> {
    fn read(&self, graph: NodeId) -> Vec<(String, Vec<(u64, Reading)>)> {
        let first = first_model(graph);
        self.session.with_store(|store| {
            let set = store.get_model(ModelId::new(first)).expect("a series set");
            (0..set.item_count())
                .map(|index| {
                    let item = set.get_item_by_index(index).unwrap();
                    let text = |local: u32| {
                        item.properties
                            .iter()
                            .find(|(property, _)| property.local_id == local)
                            .map(|(_, value)| value.clone())
                    };
                    let label = match text(srui_sdk::metrics::props::SERIES_LABEL) {
                        Some(Value::String(label)) => label,
                        other => panic!("a series label: {other:?}"),
                    };
                    // A device's series is labelled by its direction alone
                    // (`Read`; PX-073-G15), so it is named here by the
                    // direction its key ends with and its subject, the
                    // device: `read sda`. That tells the devices apart.
                    let label = match (
                        text(srui_sdk::metrics::props::SERIES_KEY),
                        text(srui_sdk::metrics::props::SUBJECT_LABEL),
                    ) {
                        (Some(Value::String(key)), Some(Value::String(subject)))
                            if key.starts_with("disk:") || key.starts_with("net:") =>
                        {
                            let direction = key.rsplit('/').next().unwrap_or_default();
                            format!("{direction} {subject}")
                        }
                        _ => label,
                    };
                    let slot = match text(srui_sdk::metrics::props::SAMPLES_MODEL) {
                        Some(Value::UnsignedInt(slot)) => slot,
                        other => panic!("a slot: {other:?}"),
                    };
                    let model = store.get_model(ModelId::new(slot)).unwrap();
                    let items = (0..model.item_count())
                        .map(|index| {
                            let item = model.get_item_by_index(index).unwrap();
                            let reading = match item.value {
                                Value::Float64(value) => Reading::Sample(value),
                                Value::UnsignedInt(code) => {
                                    Reading::Gap(GapReason::from_code(code).unwrap())
                                }
                                ref other => panic!("a sample value: {other:?}"),
                            };
                            (item.item_id.get(), reading)
                        })
                        .collect();
                    (label, items)
                })
                .collect()
        })
    }
}

impl Harness {
    /// A descriptor property of the graph's series, by series label.
    fn descriptor(&self, graph: NodeId, label: &str, local: u32) -> Option<Value> {
        let first = first_model(graph);
        self.session.with_store(|store| {
            let set = store.get_model(ModelId::new(first)).unwrap();
            (0..set.item_count())
                .map(|index| set.get_item_by_index(index).unwrap())
                .find(|item| {
                    item.properties.iter().any(|(property, value)| {
                        property.local_id == srui_sdk::metrics::props::SERIES_LABEL
                            && *value == Value::String(label.into())
                    })
                })
                .and_then(|item| {
                    item.properties
                        .iter()
                        .find(|(property, _)| property.local_id == local)
                        .map(|(_, value)| value.clone())
                })
        })
    }

    /// The fallback table's rows of the graph whose fallback is `fallback`.
    fn fallback(&self, fallback: NodeId) -> Vec<[String; 3]> {
        self.session.with_store(|store| {
            let model = match store
                .get_node(fallback)
                .and_then(|node| node.get_property(PropertyRef::MODEL_REF))
            {
                Some(Value::UnsignedInt(model)) => ModelId::new(*model),
                other => panic!("a fallback model: {other:?}"),
            };
            let model = store.get_model(model).unwrap();
            (0..model.item_count())
                .map(
                    |index| match &model.get_item_by_index(index).unwrap().value {
                        Value::List(cells) => {
                            let text = |cell: &Value| match cell {
                                Value::String(text) => text.clone(),
                                other => panic!("a cell: {other:?}"),
                            };
                            [text(&cells[0]), text(&cells[1]), text(&cells[2])]
                        }
                        other => panic!("a row: {other:?}"),
                    },
                )
                .collect()
        })
    }

    /// The labels of `graph`'s series as published, in legend order.
    fn labels(&self, graph: NodeId) -> Vec<String> {
        let first = first_model(graph);
        self.session.with_store(|store| {
            let set = store.get_model(ModelId::new(first)).unwrap();
            (0..set.item_count())
                .map(|index| {
                    set.get_item_by_index(index)
                        .unwrap()
                        .properties
                        .iter()
                        .find(|(property, _)| {
                            property.local_id == srui_sdk::metrics::props::SERIES_LABEL
                        })
                        .and_then(|(_, value)| value.as_string().map(str::to_string))
                        .expect("a series label")
                })
                .collect()
        })
    }

    fn description(&self, node: NodeId) -> String {
        self.session.with_store(|store| {
            match store
                .get_node(node)
                .and_then(|node| node.get_property(PropertyRef::VALUE_DESCRIPTION))
            {
                Some(Value::String(text)) => text.clone(),
                other => panic!("no summary on {node}: {other:?}"),
            }
        })
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.session
            .with_store(|store| store.get_node(node).and_then(|node| node.parent_id))
    }

    fn operations_since(&self, revision: u64) -> Vec<Operation> {
        self.session
            .collect_replayed_transactions(revision)
            .unwrap()
            .into_iter()
            .flat_map(|transaction| transaction.operations)
            .map(|op| Operation::try_from(op).unwrap())
            .collect()
    }
}

fn sample(value: f64) -> Reading {
    Reading::Sample(value)
}

fn gap(reason: GapReason) -> Reading {
    Reading::Gap(reason)
}

fn is_dashboard_model(id: ModelId) -> bool {
    (FIRST_MODEL..FIRST_MODEL + GRAPHS * MODELS_PER_GRAPH).contains(&id.get())
}

#[test]
fn the_window_holds_the_cards_the_process_page_and_the_history_and_parks_what_it_does_not_show() {
    use srui_process_explorer::summary::{MEMORY_DETAIL, METER_GROUPS, SUMMARY};
    let h = Harness::new(vec![steady(0)], steady, true);
    let collapsed = Value::from(srui_sdk::EnumToken::from(srui_sdk::Visibility::Collapsed));
    h.session.with_store(|store| {
        assert_eq!(
            store.children_of(COLUMN).unwrap()[..4],
            [
                window::METER_LINE,
                window::GRAPH_BAND,
                window::PAGES,
                window::STATUS_BAR
            ],
            "window-chrome.md §4's regions, top to bottom"
        );
        // The Processes page: the table or tree beside the inspector, the
        // two panes of one side-by-side `Split`.
        let split = store.get_node(window::PROCESS_SPLIT).unwrap();
        assert_eq!(split.node_type, TypeRef::SPLIT);
        assert_eq!(
            split.get_property(PropertyRef::SPLIT_AXIS),
            Some(&Value::from(srui_sdk::EnumToken::from(
                srui_sdk::SplitAxis::SideBySide
            )))
        );
        assert_eq!(
            store.children_of(window::PROCESS_SPLIT).unwrap(),
            [window::PROCESS_LIST, window::PROCESS_INSPECTOR].as_slice()
        );
        // The inspector pane scrolls one column. A divider drag never
        // collapses it: the split keeps its minimum.
        let pane = store.get_node(window::PROCESS_INSPECTOR).unwrap();
        assert_eq!(pane.node_type, TypeRef::SCROLL);
        assert!(matches!(
            pane.get_property(PropertyRef::MINIMUM_SIZE),
            Some(Value::Size(size)) if size.width >= 200.0
        ));
        assert_eq!(
            store.children_of(window::PROCESS_INSPECTOR).unwrap(),
            [INSPECTOR].as_slice()
        );
        // The table keeps rows to show in its pane.
        assert_eq!(
            store.get_node(TABLE).unwrap().parent_id,
            Some(window::PROCESS_LIST)
        );
        assert!(matches!(
            store
                .get_node(window::PROCESS_LIST)
                .unwrap()
                .get_property(PropertyRef::MINIMUM_SIZE),
            Some(Value::Size(size)) if size.height >= 200.0
        ));
    });
    // What the window does not show is moved, never deleted (§6.2): the
    // title, the PX-070 summary's sentences (the meter line says them) and
    // the process history's long line are parked, collapsed.
    for node in [HEADING, SUMMARY, INSPECTOR_HISTORY, PANELS_HIDDEN] {
        assert_eq!(h.parent(node), Some(window::PARKED), "{node}");
    }
    assert_eq!(h.parent(METER_GROUPS), Some(SUMMARY));
    assert_eq!(h.parent(window::PARKED), Some(window::PAGES));
    h.session.with_store(|store| {
        assert_eq!(
            store
                .get_node(window::PARKED)
                .unwrap()
                .get_property(PropertyRef::VISIBILITY),
            Some(&collapsed)
        );
    });
    // The shell's command rows are not shown either (PX-073-G14): the
    // toolbar, the menus and the sheets offer what they do. The panel layout
    // controls (PX-073-G03) are with them.
    for node in [
        STATUS,
        SAMPLING_ROW,
        srui_process_explorer::METER_CONTROLS_ROW,
        PANEL_LAYOUT,
    ] {
        assert_eq!(h.parent(node), Some(window::PARKED), "{node}");
    }
    // The paragraphs that explained a panel are its card's About dialog's
    // (window-chrome.md §6.3).
    for (panel, paragraphs) in [
        (Panel::Memory, MEMORY_DETAIL),
        (Panel::Disk, srui_process_explorer::disks::DISKS),
        (Panel::Network, srui_process_explorer::network::NETWORK),
    ] {
        assert_eq!(
            h.parent(paragraphs),
            Some(window::about(panel).dialog),
            "{panel:?}"
        );
    }
    // The process region is the Processes page, the table and inspector
    // included.
    assert_eq!(
        h.parent(FILTER_INPUT),
        Some(srui_process_explorer::chrome::TOOLBAR),
        "the filter field is the toolbar's search field (PX-073-G14)"
    );
    for node in [TABLE, INSPECTOR] {
        let mut parent = h.parent(node);
        while let Some(p) = parent.filter(|p| *p != window::PAGE_PROCESSES) {
            parent = h.parent(p);
        }
        assert_eq!(
            parent,
            Some(window::PAGE_PROCESSES),
            "{node} is on the Processes page"
        );
    }
    // The default layout: every card in the graph band, recording its
    // aggregates (decision D3: there is no compact presentation).
    h.session.with_store(|store| {
        assert_eq!(
            store.children_of(window::GRAPH_BAND).unwrap(),
            Panel::ALL.map(|panel| panel.ids().column).as_slice()
        );
    });
    let dashboard = h.view.dashboard().unwrap();
    // Memory starts with its one series: Swap joins it with the first
    // sample that says swap is configured (PX-073-G15).
    for (panel, series) in [
        (Panel::Cpu, 1),
        (Panel::Memory, 1),
        (Panel::Disk, 2),
        (Panel::Network, 2),
    ] {
        assert_eq!(dashboard.presentation(panel), Presentation::Expanded);
        assert_eq!(dashboard.series_count(panel), series);
        assert!(dashboard.devices(panel).is_empty());
        let ids = panel.ids();
        h.session.with_store(|store| {
            assert_ne!(
                store
                    .get_node(ids.body)
                    .unwrap()
                    .get_property(PropertyRef::VISIBILITY),
                Some(&collapsed),
                "{panel:?}: the card's graph is shown"
            );
            let heading = store.get_node(ids.heading).unwrap();
            assert_eq!(
                heading.get_property(srui_sdk::TEXT),
                Some(&Value::String(window::card_name(panel).into()))
            );
            assert_eq!(store.get_node(ids.graph).unwrap().parent_id, Some(ids.body));
            assert_eq!(
                store.get_node(ids.fallback).unwrap().node_type,
                TypeRef::TABLE
            );
        });
        assert_eq!(h.series(ids.graph).len(), series, "{panel:?}");
    }
    // A device's own series are its page's inspector graph's: none until a
    // row of its table is selected.
    for panel in [Panel::Disk, Panel::Network] {
        let page = window::device_page(panel).unwrap();
        assert_eq!(h.parent(page.graph), Some(page.activity));
        assert_eq!(h.parent(page.fallback), Some(page.graph));
        assert!(h.series(page.graph).is_empty(), "{panel:?}");
    }
    // The process history is two graphs on one time axis in the
    // inspector's History group, each under its label (decision D6).
    h.session.with_store(|store| {
        assert_eq!(
            store.get_node(window::HISTORY_GROUP).unwrap().parent_id,
            Some(INSPECTOR)
        );
        assert_eq!(
            store.children_of(window::HISTORY_GROUP).unwrap(),
            [
                srui_process_explorer::recorded::HISTORY_HEADER,
                window::HISTORY_CPU_ROW,
                DRILL_GRAPH,
                window::HISTORY_RESIDENT_ROW,
                DRILL_RESIDENT_GRAPH,
                window::HISTORY_CAPTION,
            ]
            .as_slice()
        );
        for (graph, fallback) in [
            (DRILL_GRAPH, DRILL_FALLBACK),
            (DRILL_RESIDENT_GRAPH, DRILL_RESIDENT_FALLBACK),
        ] {
            assert_eq!(store.get_node(fallback).unwrap().parent_id, Some(graph));
        }
    });
}

#[test]
fn the_profile_is_the_sessions_commit_validator_before_any_of_its_content() {
    let mut h = Harness::new(vec![steady(0)], steady, false);
    h.refresh_at(SECOND);
    let graph = h.view.dashboard().unwrap().graph(Panel::Cpu).clone();
    let revision = h.session.current_revision();
    // A raw profile write (an update of a published sample, T5, and an
    // append of a share above its axis' range, T3) is judged by the profile
    // on the session's own commit path and refused before it is journaled.
    // (The fallback rows are the writer's obligation, F1–F4; the profile's
    // check judges their shape, S1, not their contents.)
    let slot = graph.ids().slots[0];
    let refused = h.session.transaction(|ui| {
        ui.apply_op(&Operation::ModelUpdate {
            id: slot,
            index: Some(0),
            items: vec![srui_sdk::ModelItem::with_value(SECOND, Value::Float64(1.0))],
        })
    });
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(h.session.current_revision(), revision);
    let refused = h.session.transaction(|ui| {
        ui.apply_op(&Operation::model_insert(
            slot,
            1,
            vec![srui_sdk::ModelItem::with_value(
                2 * SECOND,
                Value::Float64(150.0),
            )],
        ))
    });
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(h.session.current_revision(), revision);
    // The namespace is the session's, advertised as optional.
    assert_ne!(h.view.dashboard().unwrap().namespace().id(), 0);
}

#[test]
fn samples_carry_units_intervals_times_and_gaps_never_zero() {
    let swapless = |n: u64| {
        let mut step = steady(n);
        step.system.swap = Ok(SwapFigures { total: 0, free: 0 });
        step.system.cpu = if n == 0 {
            SystemCpu::WarmingUp
        } else {
            step.system.cpu
        };
        step
    };
    let mut h = Harness::new(vec![swapless(0), swapless(1)], swapless, false);
    h.refresh_at(SECOND);
    // Disks unreadable and the network not provided by this source.
    h.source.then = |n| {
        let mut step = steady(n);
        step.system.swap = Ok(SwapFigures { total: 0, free: 0 });
        step.system.disks = Err(FigureGap::Unread(MissingReason::Denied).into());
        step.system.network = Err(FigureGap::NotProvided.into());
        step
    };
    h.source.steps.clear();
    h.refresh_at(2 * SECOND);
    h.source.steps = vec![unreadable_root()];
    h.source.next = 0;
    h.refresh_at(3 * SECOND);
    h.source.steps.clear();
    h.refresh_at(4 * SECOND);

    let cpu = h.series(Panel::Cpu.ids().graph);
    assert_eq!(cpu[0].0, "CPU busy");
    // One item per read: samples, and the failed scan a collector error.
    assert!(
        matches!(
            cpu[0].1[..],
            [
                (1000, Reading::Sample(a)),
                (2000, Reading::Sample(b)),
                (3000, Reading::Gap(GapReason::CollectorError)),
                (4000, Reading::Sample(c)),
            ] if a > 30.0 && b > 30.0 && c > 30.0
        ),
        "{:?}",
        cpu[0].1
    );
    // No swap is no Swap series (PX-073-G15), never 0 bytes of 0 and never
    // a band of gaps across the graph; the graph's summary still says so.
    let memory = h.series(Panel::Memory.ids().graph);
    assert_eq!(memory.len(), 1, "{memory:?}");
    assert_eq!(memory[0].0, "Used");
    assert!(
        h.description(Panel::Memory.ids().graph)
            .contains("Swap unconfigured"),
        "{}",
        h.description(Panel::Memory.ids().graph)
    );
    // Every card records from the start (decision D3): the disks were read
    // at 1 s, then denied.
    let disk = h.series(Panel::Disk.ids().graph);
    assert!(
        matches!(disk[0].1[0], (1000, Reading::Sample(rate)) if rate > 0.0),
        "{:?}",
        disk[0].1
    );
    assert_eq!(
        disk[0].1[1..],
        [
            (2 * SECOND, gap(GapReason::Denied)),
            (3 * SECOND, gap(GapReason::CollectorError)),
            (4 * SECOND, gap(GapReason::Denied)),
        ]
    );
    let network = h.series(Panel::Network.ids().graph);
    assert_eq!(network[1].0, "Out");
    assert!(matches!(network[1].1[0], (1000, Reading::Sample(_))));
    assert_eq!(network[1].1[1], (2 * SECOND, gap(GapReason::NotProvided)));
    // No fallback row of a gap reads as a number, and the units are named.
    for panel in Panel::ALL {
        for [series, time, value] in h.fallback(panel.ids().fallback) {
            assert_eq!(time.len(), 8, "{time}");
            assert!(
                value.ends_with('%')
                    || value.ends_with('B')
                    || value.ends_with("B/s")
                    || value.starts_with("warming up")
                    || value.starts_with("unconfigured")
                    || value.starts_with("error")
                    || value.starts_with("denied")
                    || value.starts_with("not provided"),
                "{series}: {value}"
            );
            assert_ne!(value, "0");
            assert!(
                !value.starts_with("0.0") && !value.starts_with("0 "),
                "{series}: {value}"
            );
        }
    }
    // The summaries state the figures, time, interval and window in words.
    let summary = h.description(Panel::Memory.ids().graph);
    assert!(summary.starts_with("Memory and swap: Used 3"), "{summary}");
    assert!(summary.contains("Swap unconfigured"), "{summary}");
    assert!(summary.contains("UTC, every 1 s; last 15 min"), "{summary}");
    let summary = h.description(Panel::Disk.ids().graph);
    assert_eq!(
        summary.split(", last read").next().unwrap(),
        "Disk: Read denied, Written denied"
    );
    // A state that continues (the disks denied at 2 s and again at 4 s, the
    // repeat suppressed) is still read at every sample: the summary states
    // the newest read, never the time the state began.
    let epoch = h.view.dashboard().unwrap().epoch_unix_ms();
    let at = |ms: u64| {
        format!(
            ", last read {} UTC",
            srui_sdk::metrics::format_clock(epoch + ms, 0)
        )
    };
    assert!(summary.contains(&at(4 * SECOND)), "{summary}");
    h.refresh_at(5 * SECOND);
    let summary = h.description(Panel::Disk.ids().graph);
    assert!(summary.contains(&at(5 * SECOND)), "{summary}");
    // The disks were read at 1 s (every card records from the start), so
    // the failure that persists is stale once, three intervals after that
    // read, and then keeps its own reason.
    assert_eq!(
        h.series(Panel::Disk.ids().graph)[0].1[3..],
        [
            (4 * SECOND, gap(GapReason::Denied)),
            (4 * SECOND + 1, gap(GapReason::Stale)),
            (5 * SECOND, gap(GapReason::Denied)),
        ]
    );
    // The network is not provided at 2 s, 4 s and 5 s: a state the source
    // states at every read, so the repeat is one item and the summary
    // states the newest read.
    assert_eq!(
        h.series(Panel::Network.ids().graph)[1].1.last(),
        Some(&(4 * SECOND, gap(GapReason::NotProvided))),
        "the repeat is one item"
    );
    let summary = h.description(Panel::Network.ids().graph);
    assert!(summary.contains(&at(5 * SECOND)), "{summary}");
    let summary = h.description(Panel::Memory.ids().graph);
    assert!(
        summary.contains(&at(5 * SECOND)),
        "no swap stays current: {summary}"
    );
    // Units and intervals are on every descriptor, and an interval change
    // reaches them (D3), so staleness and the words follow it.
    assert_eq!(
        h.descriptor(
            Panel::Cpu.ids().graph,
            "CPU busy",
            srui_sdk::metrics::props::INTERVAL_MS
        ),
        Some(Value::UnsignedInt(1000))
    );
    h.view
        .adopt_interval(&h.session, Duration::from_secs(2))
        .unwrap();
    h.refresh_at(6 * SECOND);
    assert_eq!(
        h.descriptor(
            Panel::Cpu.ids().graph,
            "CPU busy",
            srui_sdk::metrics::props::INTERVAL_MS
        ),
        Some(Value::UnsignedInt(2000))
    );
    assert_eq!(
        h.descriptor(
            Panel::Disk.ids().graph,
            "Read",
            srui_sdk::metrics::props::INTERVAL_MS
        ),
        Some(Value::UnsignedInt(2000))
    );
    assert!(h.description(Panel::Cpu.ids().graph).contains("every 2 s"));
}

#[test]
fn a_pause_is_a_gap_and_the_next_rate_is_a_new_baseline() {
    let mut h = Harness::new(vec![steady(0)], steady, false);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.at(2500);
    h.view.pause_view(&h.session).unwrap();
    // The pause gap is not a read: the summary keeps the last real read.
    let epoch = h.view.dashboard().unwrap().epoch_unix_ms();
    let paused = h.description(Panel::Cpu.ids().graph);
    assert!(
        paused.starts_with("CPU: CPU busy paused, last read ")
            && paused.contains(&format!(
                "last read {} UTC",
                srui_sdk::metrics::format_clock(epoch + 2 * SECOND, 0)
            )),
        "{paused}"
    );
    h.at(9 * SECOND);
    h.view.resume_view(&h.session).unwrap();
    h.refresh_at(9 * SECOND);
    h.refresh_at(10 * SECOND);
    let cpu = &h.series(Panel::Cpu.ids().graph)[0].1;
    assert!(
        matches!(
            cpu[..],
            [
                (1000, Reading::Sample(_)),
                (2000, Reading::Sample(_)),
                (2500, Reading::Gap(GapReason::Paused)),
                (9000, Reading::Gap(GapReason::WarmingUp)),
                (10000, Reading::Sample(_)),
            ]
        ),
        "the first rate after a pause is a new baseline, never a mean across the pause: \
         {cpu:?}"
    );
    let memory = &h.series(Panel::Memory.ids().graph)[0].1;
    assert!(
        matches!(memory[3], (9000, Reading::Sample(_))),
        "a level is read as is: {memory:?}"
    );
    let rows = h.fallback(Panel::Cpu.ids().fallback);
    assert!(
        rows.iter().any(|row| row[2] == "paused 6s"),
        "the pause gap's row says how long it lasted: {rows:?}"
    );
}

#[test]
fn staleness_is_marked_by_the_timer_at_the_deadline_and_never_while_warming_up() {
    let mut h = Harness::new(vec![steady(0)], steady, false);
    h.refresh_at(SECOND);
    // No read for a while: the deadline is three intervals after the last
    // successful read, and the timer is due exactly then.
    h.at(2 * SECOND);
    assert_eq!(h.view.dashboard_stale_due(), Some(Duration::from_secs(2)));
    assert_eq!(h.view.mark_dashboard_stale(&h.session).unwrap(), 0);
    h.at(4 * SECOND + 250);
    assert_eq!(h.view.dashboard_stale_due(), Some(Duration::ZERO));
    // Every card's aggregates: CPU busy, memory used and swap used, disk
    // read and write, receive and transmit.
    assert_eq!(h.view.mark_dashboard_stale(&h.session).unwrap(), 7);
    let cpu = &h.series(Panel::Cpu.ids().graph)[0].1;
    assert_eq!(*cpu.last().unwrap(), (4 * SECOND, gap(GapReason::Stale)));
    // The stale gap the timer wrote is not a read: the summary keeps the
    // time of the last real read, 1 s.
    let epoch = h.view.dashboard().unwrap().epoch_unix_ms();
    let summary = h.description(Panel::Cpu.ids().graph);
    assert!(
        summary.starts_with(&format!(
            "CPU: CPU busy stale, last read {} UTC",
            srui_sdk::metrics::format_clock(epoch + SECOND, 0)
        )),
        "{summary}"
    );
    assert_eq!(h.view.dashboard_stale_due(), None, "stale once per outage");
    assert_eq!(h.view.mark_dashboard_stale(&h.session).unwrap(), 0);
    // The refresh loop's timer wakes at least every second, so it may fire
    // before the deadline: an early firing changes nothing and leaves the
    // timer armed for the deadline (Codex review of PR #139), and the
    // firing at the deadline marks it.
    let mut early = Harness::new(vec![steady(0)], steady, false);
    early.refresh_at(SECOND);
    for (now, left) in [(2 * SECOND, 2 * SECOND), (3 * SECOND, SECOND)] {
        early.at(now);
        early.view.dashboard_timer_fired(&early.session);
        assert_eq!(
            early.view.dashboard_stale_due(),
            Some(Duration::from_millis(left)),
            "still armed after an early recheck at {now} ms"
        );
    }
    early.at(4 * SECOND);
    early.view.dashboard_timer_fired(&early.session);
    assert_eq!(
        *early.series(Panel::Cpu.ids().graph)[0].1.last().unwrap(),
        (4 * SECOND, gap(GapReason::Stale)),
        "a firing at the deadline marks it"
    );
    // The next read ends the gap.
    h.refresh_at(5 * SECOND);
    let cpu = &h.series(Panel::Cpu.ids().graph)[0].1;
    assert!(matches!(cpu.last().unwrap(), (5000, Reading::Sample(_))));

    // A host whose CPU counters keep re-baselining warms up at every read:
    // one gap item, repeats suppressed, and never stale.
    let warming = |n: u64| {
        let mut step = steady(n);
        step.system.cpu = SystemCpu::Interrupted;
        step
    };
    let mut w = Harness::new(vec![warming(0)], warming, false);
    for second in 1..=10 {
        w.refresh_at(second * SECOND);
        w.at(second * SECOND + 999);
        w.view.mark_dashboard_stale(&w.session).unwrap();
    }
    assert_eq!(
        w.series(Panel::Cpu.ids().graph)[0].1,
        vec![(SECOND, gap(GapReason::WarmingUp))],
        "a series that keeps warming up is read, so never stale"
    );
    // A read missed past the deadline is marked by the next read, at the
    // deadline, before the read's own item.
    let mut late = Harness::new(vec![steady(0)], steady, false);
    late.refresh_at(SECOND);
    late.refresh_at(9 * SECOND);
    let cpu = &late.series(Panel::Cpu.ids().graph)[0].1;
    assert_eq!(cpu[1], (4 * SECOND, gap(GapReason::Stale)));
    assert!(matches!(cpu[2], (9000, Reading::Sample(_))));
}

/// A state the source states every read (none configured, not provided) is
/// current, never stale; a failure that persists is stale once, at its
/// deadline, and then keeps its own reason (once per outage).
#[test]
fn a_persistent_state_is_never_stale_and_a_persistent_failure_is_stale_once() {
    let failing = |n: u64| {
        let mut step = steady(n);
        step.system.swap = Ok(SwapFigures { total: 0, free: 0 });
        step.system.network = Err(FigureGap::NotProvided.into());
        step.system.memory = Err(FigureGap::Unread(MissingReason::Denied));
        step
    };
    let mut h = Harness::new(vec![failing(0)], failing, false);
    for second in 1..=10 {
        h.refresh_at(second * SECOND);
        h.at(second * SECOND + 500);
        h.view.mark_dashboard_stale(&h.session).unwrap();
    }
    let memory = h.series(Panel::Memory.ids().graph);
    // No swap has no series at all (PX-073-G15); the state this source
    // states at every read is the network's.
    assert_eq!(memory.len(), 1, "{memory:?}");
    for (label, items) in h.series(Panel::Network.ids().graph) {
        assert_eq!(
            items,
            vec![(SECOND, gap(GapReason::NotProvided))],
            "{label}: not provided is stated at every read: one item, never stale"
        );
    }
    assert_eq!(
        memory[0].1,
        vec![
            (SECOND, gap(GapReason::Denied)),
            (4 * SECOND, gap(GapReason::Stale)),
            (5 * SECOND, gap(GapReason::Denied)),
        ],
        "stale once, three intervals after the first failed read, then denied again"
    );
    // The series read at 10 s (CPU busy and the disk and network rates)
    // have a deadline (13 s).
    assert_eq!(
        h.view.dashboard_stale_due(),
        Some(Duration::from_millis(2500))
    );
    // A successful read ends the outage; the next one may be stale again.
    h.source.then = |n| {
        let mut step = steady(n);
        step.system.cpu = SystemCpu::Missing(FigureGap::Unread(MissingReason::Denied));
        step
    };
    h.refresh_at(11 * SECOND);
    assert!(matches!(
        h.series(Panel::Memory.ids().graph)[0].1.last(),
        Some((11000, Reading::Sample(_)))
    ));
    h.at(14 * SECOND + 1);
    assert_eq!(
        h.view.mark_dashboard_stale(&h.session).unwrap(),
        7,
        "CPU, memory, swap and the disk and network rates: no success since"
    );
    h.at(15 * SECOND);
    assert_eq!(
        h.view.mark_dashboard_stale(&h.session).unwrap(),
        0,
        "stale once per outage"
    );
}

/// Codex review of PR #139: a pause longer than the 15-minute window, then a
/// resume into collector errors. The window then holds nothing but the
/// failure, and the stale gap is still due where it is after a short pause:
/// three intervals after the last successful read, so right after the
/// first failure. It is written there by the timer, once per outage, on the
/// host panels and on the drill-down.
#[test]
fn a_pause_past_the_window_then_errors_is_stale_once_at_its_deadline() {
    let mut h = Harness::new(vec![steady(0)], steady, true);
    h.select(300);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.at(2500);
    h.view.pause_view(&h.session).unwrap();
    let resumed = 1000 * SECOND;
    h.at(resumed);
    h.view.resume_view(&h.session).unwrap();
    h.source.steps = vec![unreadable_root(); 8];
    h.source.next = 0;
    let first = resumed + SECOND;
    h.refresh_at(first);
    let cpu = h.series(Panel::Cpu.ids().graph);
    assert_eq!(
        cpu[0].1,
        vec![(first, gap(GapReason::CollectorError))],
        "the window holds only the failure"
    );
    // Due right after the failure: the last success was at 2 s.
    assert_eq!(h.view.dashboard_stale_due(), Some(Duration::from_millis(1)));
    h.at(first + 500);
    h.view.dashboard_timer_fired(&h.session);
    let stale = (first + 1, gap(GapReason::Stale));
    assert_eq!(h.series(Panel::Cpu.ids().graph)[0].1.last(), Some(&stale));
    // The drill-down too: the history kept the pause at its window's edge,
    // the timer's gap evicts it, and its last success (2 s) sets the deadline.
    let outage = vec![(first, gap(GapReason::CollectorError)), stale];
    for (label, items) in h.drill() {
        assert_eq!(items, outage, "{label}");
    }
    assert!(h
        .description(Panel::Cpu.ids().graph)
        .contains("CPU busy stale"));
    // Repeated errors: never stale again in this outage, and nothing due.
    for n in 2..=6 {
        h.refresh_at(resumed + n * SECOND);
        h.at(resumed + n * SECOND + 500);
        h.view.dashboard_timer_fired(&h.session);
    }
    let cpu = &h.series(Panel::Cpu.ids().graph)[0].1;
    assert_eq!(
        cpu.iter()
            .filter(|(_, reading)| *reading == gap(GapReason::Stale))
            .count(),
        1,
        "stale once per outage: {cpu:?}"
    );
    assert_eq!(cpu.first(), Some(&(first, gap(GapReason::CollectorError))));
    assert_eq!(cpu.get(1), Some(&stale));
    for (label, items) in h.drill() {
        assert_eq!(
            items
                .iter()
                .filter(|(_, reading)| *reading == gap(GapReason::Stale))
                .count(),
            1,
            "{label}: stale once per outage: {items:?}"
        );
    }
    assert_eq!(
        h.view.dashboard_stale_due(),
        None,
        "nothing due in this outage"
    );
}

/// Codex review of PR #139: through the real refresh loop, a scan that
/// stalls for several of the timer's one-second rechecks before the stale
/// deadline still gets its `stale` gap at the deadline, while the scan is
/// still in flight: an early recheck never disarms the timer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_scan_is_marked_stale_at_its_deadline_by_the_loop_timer() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Stalling(Arc<AtomicUsize>);
    impl ProcessSource for Stalling {
        fn status_text(&self) -> &str {
            "Read-only \u{b7} Stalling fixture"
        }
        fn snapshot(&mut self) -> ProcessSnapshot {
            let n = self.0.fetch_add(1, Ordering::SeqCst);
            if n == 2 {
                // The second scan of the loop stalls well past the deadline.
                std::thread::sleep(Duration::from_millis(6500));
            }
            let step = steady(n as u64);
            ProcessSnapshot {
                source: SourceId(SOURCE.into()),
                sampled_at: SnapshotTime(UNIX_EPOCH + Duration::from_secs(EPOCH + n as u64)),
                records: step.records,
                vanished: 0,
                capped: CappedRecords::none(),
                completeness: step.completeness,
                system: step.system,
                threads: ThreadScan::NotProvided,
            }
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let session = Arc::new(Session::mint());
    let mut source = Stalling(Arc::clone(&calls));
    let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
    view.install_dashboard(&session).unwrap();
    let view = Arc::new(Mutex::new(view));
    let shutdown = tokio_util::sync::CancellationToken::new();
    let task = tokio::spawn(srui_process_explorer::refresh::poll(
        Arc::clone(&view),
        source,
        Arc::clone(&session),
        Duration::from_secs(1),
        shutdown.clone(),
    ));
    // One sample at about 1 s; the scan at about 2 s stalls until about
    // 8.5 s. The deadline is three intervals after that sample.
    tokio::time::sleep(Duration::from_millis(6200)).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "the stalled scan is still in flight"
    );
    let cpu = series_in(&session, Panel::Cpu.ids().graph).remove(0).1;
    let shutdown_and_wait = async {
        shutdown.cancel();
        tokio::time::timeout(Duration::from_secs(15), task)
            .await
            .expect("the loop ends once the stalled scan returns")
            .unwrap();
    };
    let sampled = match cpu.first() {
        Some((offset, Reading::Sample(_))) => *offset,
        other => {
            shutdown_and_wait.await;
            panic!("one sample before the stall: {cpu:?} ({other:?})")
        }
    };
    let marked = cpu.get(1).copied();
    shutdown_and_wait.await;
    assert_eq!(
        marked,
        Some((sampled + 3 * SECOND, gap(GapReason::Stale))),
        "stale at the deadline, while the scan was in flight: {cpu:?}"
    );
}

/// Codex review of PR #139: when the timer marks the drill-down's series
/// stale, the graph's summary (its accessibility value) says so in the same
/// commit, with the time of the last real read; the drill-down's deadline is
/// not due again; and the next read brings both back to numbers.
#[test]
fn the_drill_down_summary_follows_the_stale_gaps_the_timer_writes() {
    let mut h = Harness::new(vec![steady(0)], steady, true);
    h.select(300);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    assert!(h.description(DRILL_GRAPH).contains("CPU 25.0% of one CPU"));
    let revision = h.session.current_revision();
    h.at(5500);
    assert!(h.view.mark_dashboard_stale(&h.session).unwrap() >= 2);
    let drill = h.drill();
    assert_eq!(drill.len(), 2);
    for (label, items) in &drill {
        assert_eq!(
            items.last(),
            Some(&(5 * SECOND, gap(GapReason::Stale))),
            "{label}"
        );
    }
    let summary = h.description(DRILL_GRAPH);
    assert_eq!(
        h.description(DRILL_RESIDENT_GRAPH),
        summary,
        "both history graphs carry the one summary"
    );
    let epoch = h
        .view
        .history()
        .unwrap()
        .recording()
        .epoch_unix_ms()
        .unwrap();
    assert!(
        summary.starts_with(&format!(
            "PID 300 \u{b7} worker: CPU stale, resident stale, sampled {} UTC",
            srui_sdk::metrics::format_clock(epoch + 2 * SECOND, 0)
        )),
        "{summary}"
    );
    // In the same commit as the gaps, and in one more the window's own texts
    // and bars, which go stale with their graphs (PX-073-G15).
    let commits = h.session.collect_replayed_transactions(revision).unwrap();
    assert_eq!(commits.len(), 2);
    let operations = |index: usize| -> Vec<Operation> {
        commits[index]
            .operations
            .iter()
            .map(|op| Operation::try_from(op.clone()).unwrap())
            .collect()
    };
    let summarizes =
        |op: &Operation| matches!(op, Operation::SetProperty { id, .. } if *id == DRILL_GRAPH);
    assert!(operations(0).iter().any(summarizes));
    assert!(operations(1).iter().all(|op| matches!(
        op,
        Operation::SetProperty { id, .. } if is_dashboard_node(*id) && !summarizes(op)
    )));
    assert_eq!(h.view.dashboard_stale_due(), None, "not due again");
    assert_eq!(h.view.mark_dashboard_stale(&h.session).unwrap(), 0);
    h.refresh_at(6 * SECOND);
    assert!(h.description(DRILL_GRAPH).contains("CPU 25.0% of one CPU"));
    let worker = key(300, "w");
    assert_eq!(
        h.series(DRILL_GRAPH)[0].1,
        h.view
            .history()
            .unwrap()
            .get(&worker)
            .unwrap()
            .series(ProcessSeries::CpuShare)
            .readings(),
        "the history's own stale gap at the same deadline: still the same items"
    );
}

/// Codex review of PR #139: a sync of the drill-down that brings no new read
/// (here an interval change) keeps the `stale` gaps the timer wrote while
/// their deadline still holds, so the graph never shows the old figures
/// again during a stall; and when the deadline moves (a longer interval)
/// the gap goes with it and the timer marks the new deadline.
#[test]
fn a_sync_without_a_new_read_keeps_the_drill_downs_stale_gaps() {
    let mut h = Harness::new(vec![steady(0)], steady, true);
    h.select(300);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.at(5500);
    assert!(h.view.mark_dashboard_stale(&h.session).unwrap() >= 2);
    let stale_at_5 = Some((5 * SECOND, gap(GapReason::Stale)));
    // A shorter interval: the history keeps the deadline, so the gaps stay.
    h.view.set_interval_input(&h.session, "500").unwrap();
    assert_eq!(
        h.view.apply_interval(&h.session).unwrap(),
        Ok(Duration::from_millis(500))
    );
    let drill = h.drill();
    assert_eq!(drill[0].1.last().copied(), stale_at_5, "{drill:?}");
    assert_eq!(drill[1].1.last().copied(), stale_at_5, "{drill:?}");
    let summary = h.description(DRILL_GRAPH);
    assert!(summary.contains("CPU stale, resident stale"), "{summary}");
    assert!(summary.contains("every 500 ms"), "{summary}");
    assert_eq!(h.view.dashboard_stale_due(), None, "nothing left to mark");
    // A longer interval keeps the gap, as the host panels keep theirs: it
    // was stale by the interval in force, and there is still no read.
    h.view.set_interval_input(&h.session, "2000").unwrap();
    assert_eq!(
        h.view.apply_interval(&h.session).unwrap(),
        Ok(Duration::from_secs(2))
    );
    let drill = h.drill();
    assert_eq!(drill[0].1.last().copied(), stale_at_5, "{drill:?}");
    assert!(h.description(DRILL_GRAPH).contains("CPU stale"));
    assert_eq!(h.view.dashboard_stale_due(), None, "nothing left to mark");
    // A pause keeps it too, before the pause gap.
    h.at(6 * SECOND);
    h.view.pause_view(&h.session).unwrap();
    let drill = h.drill();
    assert_eq!(
        drill[0].1[drill[0].1.len() - 2..],
        [
            (5 * SECOND, gap(GapReason::Stale)),
            (6 * SECOND, gap(GapReason::Paused))
        ],
        "{drill:?}"
    );
    // The history's first read after the resume is past the gap: the graph
    // is the history's again (which never saw that outage's stale gap), and
    // nothing of the old outage is due.
    h.at(7 * SECOND);
    h.view.resume_view(&h.session).unwrap();
    h.refresh_at(8 * SECOND);
    let worker = key(300, "w");
    assert_eq!(
        h.series(DRILL_GRAPH)[0].1,
        h.view
            .history()
            .unwrap()
            .get(&worker)
            .unwrap()
            .series(ProcessSeries::CpuShare)
            .readings(),
    );
    assert!(h.description(DRILL_GRAPH).contains("CPU 25.0% of one CPU"));
}

/// Codex review of PR #139: a drill-down already at the profile's 900-sample
/// bound, plus the `stale` gap the timer wrote, is mirrored within the bound
/// (the oldest dropped, as the SDK's own eviction drops it), so an interval
/// change during the stall is adopted, never refused for 901 samples.
#[test]
fn a_full_drill_down_with_a_stale_gap_still_adopts_an_interval() {
    let mut h = Harness::new(vec![steady(0)], steady, true);
    h.view.set_interval_input(&h.session, "500").unwrap();
    assert_eq!(
        h.view.apply_interval(&h.session).unwrap(),
        Ok(Duration::from_millis(500))
    );
    h.select(300);
    let mut now = 0;
    for _ in 0..905 {
        now += 500;
        h.refresh_at(now);
    }
    let worker = key(300, "w");
    let recorded = h
        .view
        .history()
        .unwrap()
        .get(&worker)
        .unwrap()
        .series(ProcessSeries::CpuShare)
        .readings();
    assert_eq!(recorded.len(), 900, "the history is at the bound too");
    // The stall: the timer writes the gap 1.5 s after the last read.
    h.at(now + 1600);
    assert!(h.view.mark_dashboard_stale(&h.session).unwrap() >= 2);
    let before = h.drill();
    assert_eq!(before[0].1.len(), 900);
    assert_eq!(
        before[0].1.last(),
        Some(&(now + 1500, gap(GapReason::Stale)))
    );
    h.view.set_interval_input(&h.session, "250").unwrap();
    assert_eq!(
        h.view.apply_interval(&h.session).unwrap(),
        Ok(Duration::from_millis(250))
    );
    let interval = srui_sdk::metrics::props::INTERVAL_MS;
    assert_eq!(
        h.descriptor(Panel::Cpu.ids().graph, "CPU busy", interval),
        Some(Value::UnsignedInt(250)),
        "the host panels adopted the interval"
    );
    assert_eq!(
        h.descriptor(DRILL_GRAPH, "CPU", interval),
        Some(Value::UnsignedInt(250))
    );
    let after = h.drill();
    assert_eq!(after, before, "exactly what the incremental writes left");
    assert_eq!(after[0].1.len(), 900);
    let summary = h.description(DRILL_GRAPH);
    assert!(summary.contains("CPU stale, resident stale"), "{summary}");
    assert!(summary.contains("every 250 ms"), "{summary}");
}

/// Codex review of PR #139: an accepted interval reaches the dashboard at
/// once (descriptors, summaries, stale deadlines, the drill-down too), not
/// at the next sample, so a longer interval never earns false stale gaps.
#[test]
fn an_accepted_interval_retimes_the_dashboard_at_once() {
    let mut h = Harness::new(vec![steady(0)], steady, true);
    h.select(300);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.at(2500);
    h.view.set_interval_input(&h.session, "60000").unwrap();
    assert_eq!(
        h.view.apply_interval(&h.session).unwrap(),
        Ok(Duration::from_secs(60))
    );
    let interval = srui_sdk::metrics::props::INTERVAL_MS;
    assert_eq!(
        h.descriptor(Panel::Cpu.ids().graph, "CPU busy", interval),
        Some(Value::UnsignedInt(60_000))
    );
    assert_eq!(
        h.descriptor(DRILL_GRAPH, "CPU", interval),
        Some(Value::UnsignedInt(60_000))
    );
    assert!(h.description(Panel::Cpu.ids().graph).contains("every 60 s"));
    assert!(h.description(DRILL_GRAPH).contains("every 60 s"));
    // Past the old 3 s deadline, before the new 180 s one: nothing is stale.
    h.at(5500);
    assert_eq!(
        h.view.dashboard_stale_due(),
        Some(Duration::from_millis(176_500))
    );
    assert_eq!(h.view.mark_dashboard_stale(&h.session).unwrap(), 0);
    for (_, items) in h
        .series(Panel::Cpu.ids().graph)
        .into_iter()
        .chain(h.drill())
    {
        assert!(
            items
                .iter()
                .all(|(_, reading)| *reading != gap(GapReason::Stale)),
            "{items:?}"
        );
    }
}

/// Codex review of PR #139: a pause in the millisecond of the newest sample
/// is kept 1 ms after it, as the history's pause is, never dropped; and a
/// read in the millisecond of a gap the server wrote goes 1 ms after it.
#[test]
fn a_pause_in_the_millisecond_of_a_sample_is_kept() {
    let mut h = Harness::new(vec![steady(0)], steady, false);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.view.pause_view(&h.session).unwrap();
    let cpu = h.series(Panel::Cpu.ids().graph).remove(0).1;
    assert_eq!(cpu.last(), Some(&(2001, gap(GapReason::Paused))));
    assert!(h
        .description(Panel::Cpu.ids().graph)
        .starts_with("CPU: CPU busy paused"));
    // Paused, so never stale, however long.
    h.at(30 * SECOND);
    assert_eq!(h.view.mark_dashboard_stale(&h.session).unwrap(), 0);
    // Resumed and read in the pause's own millisecond: the read follows it.
    h.at(2001);
    h.view.resume_view(&h.session).unwrap();
    h.refresh_at(2001);
    let cpu = h.series(Panel::Cpu.ids().graph).remove(0).1;
    assert_eq!(
        cpu[cpu.len() - 2..],
        [
            (2001, gap(GapReason::Paused)),
            (2002, gap(GapReason::WarmingUp))
        ]
    );
}

/// Codex review of PR #139: a failed or incomplete disk or network listing
/// is not a device leaving. The shown device keeps its series, records the
/// gap its panel's aggregate records, and the next good listing continues
/// the same history; only a complete listing without it releases it.
#[test]
fn a_failed_listing_keeps_the_device_series_and_records_a_gap() {
    let mut h = Harness::new(vec![wide(0)], wide, false);
    h.refresh_at(SECOND);
    let sda = DeviceRef::Disk(DeviceKey {
        name: "sda".into(),
        major: 8,
        minor: 0,
        diskseq: Some(1),
    });
    assert_eq!(
        h.view.show_device_series(&h.session, sda.clone()).unwrap(),
        Ok(())
    );
    h.refresh_at(2 * SECOND);
    // The device's series are the Disks page's inspector graph's.
    let (disk_graph, _) = device_graph(Panel::Disk);
    let ids_before: Vec<String> = h
        .series(disk_graph)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    // The disk statistics could not be read at all.
    h.source.then = |n| {
        let mut step = wide(n);
        step.system.disks = Err(FigureGap::Unread(MissingReason::Denied).into());
        step
    };
    h.refresh_at(3 * SECOND);
    // The listing stopped at its bound before reaching the device.
    h.source.then = |n| {
        let mut step = wide(n);
        if let Ok(activity) = &mut step.system.disks {
            activity.devices.remove(0);
            activity.not_read = 1;
        }
        step
    };
    h.refresh_at(4 * SECOND);
    h.source.then = wide;
    h.refresh_at(5 * SECOND);
    let dashboard = h.view.dashboard().unwrap();
    assert_eq!(
        dashboard.devices(Panel::Disk),
        [sda].as_slice(),
        "the device is kept"
    );
    let series = h.series(disk_graph);
    let labels: Vec<String> = series.iter().map(|(label, _)| label.clone()).collect();
    assert_eq!(labels, ids_before);
    assert_eq!(labels, ["read sda", "write sda"]);
    let read_sda = &series
        .iter()
        .find(|(label, _)| label == "read sda")
        .unwrap()
        .1;
    assert!(
        matches!(
            read_sda[..],
            [
                (2000, Reading::Sample(_)),
                (3000, Reading::Gap(GapReason::Denied)),
                (4000, Reading::Gap(GapReason::Unavailable)),
                (5000, Reading::Sample(_)),
            ]
        ),
        "the same history continues through the failed listings: {read_sda:?}"
    );
    // The card's aggregate, read since 1 s, records the same reasons.
    let read = &h.series(Panel::Disk.ids().graph)[0].1;
    assert_eq!(read[2], (3 * SECOND, gap(GapReason::Denied)));
    assert_eq!(read[3], (4 * SECOND, gap(GapReason::Unavailable)));
}

/// Codex review of PR #139: a search jump or promotion changes the
/// inspector's target, and the drill-down follows it at once, paused or not:
/// never the previous process's samples beside the new one's inspector.
#[test]
fn the_drill_down_follows_a_search_jump_at_once_even_while_paused() {
    let mut h = Harness::new(vec![steady(0)], steady, true);
    h.select(300);
    h.record_selected();
    for second in 1..=3 {
        h.refresh_at(second * SECOND);
    }
    let worker = key(300, "w");
    assert_eq!(h.view.dashboard().unwrap().drill_key(), Some(&worker));
    h.at(3500);
    h.view.pause_view(&h.session).unwrap();
    // Jump to PID 1, which was never recorded: the drill-down empties.
    h.view.set_pid_input(&h.session, "1").unwrap();
    h.view.go_to_pid(&h.session).unwrap();
    assert!(
        h.view.inspector_view().process.contains("PID 1"),
        "{}",
        h.view.inspector_view().process
    );
    assert_eq!(h.view.dashboard().unwrap().drill_key(), None);
    assert!(h.drill().is_empty());
    assert!(h
        .description(DRILL_GRAPH)
        .starts_with("No process is selected"));
    // Jump back to PID 300, still recorded while paused: shown again at once.
    h.view.set_pid_input(&h.session, "300").unwrap();
    h.view.go_to_pid(&h.session).unwrap();
    assert_eq!(h.view.dashboard().unwrap().drill_key(), Some(&worker));
    assert_eq!(
        h.series(DRILL_GRAPH)[0].1,
        h.view
            .history()
            .unwrap()
            .get(&worker)
            .unwrap()
            .series(ProcessSeries::CpuShare)
            .readings()
    );
}

#[test]
fn device_series_are_bounded_and_a_vanished_device_releases_them() {
    let mut h = Harness::new(vec![wide(0)], wide, false);
    let (disk_graph, disk_fallback) = device_graph(Panel::Disk);
    let (network_graph, _) = device_graph(Panel::Network);
    // Every card records from the start (decision D3): before the first
    // sample its summary says its figures are not sampled yet, never the
    // compact text.
    let summary = h.description(Panel::Disk.ids().graph);
    assert!(
        summary.starts_with("Disk: Read not sampled yet, Written not sampled yet"),
        "{summary}"
    );
    h.refresh_at(SECOND);
    let disk = |index: u32| {
        DeviceRef::Disk(DeviceKey {
            name: format!("sd{}", char::from(b'a' + index as u8)),
            major: 8,
            minor: index * 16,
            diskseq: Some(u64::from(index) + 1),
        })
    };
    // A hidden panel shows no device's series (PX-073-G03).
    assert!(h
        .view
        .click_panel(&h.session, PanelAction::Visibility(Panel::Disk))
        .unwrap());
    assert_eq!(
        h.view.show_device_series(&h.session, disk(0)).unwrap(),
        Err(DeviceRefusal::PanelHidden)
    );
    assert!(h
        .view
        .click_panel(&h.session, PanelAction::Visibility(Panel::Disk))
        .unwrap());
    let revision = h.session.current_revision();
    for index in 0..MAX_EXPANDED_DEVICES as u32 {
        assert_eq!(
            h.view.show_device_series(&h.session, disk(index)).unwrap(),
            Ok(())
        );
    }
    assert_eq!(h.view.dashboard().unwrap().series_count(Panel::Disk), 18);
    // Past the bound, a device already shown, one the sample does not list.
    let before = h.session.current_revision();
    assert_eq!(
        h.view.show_device_series(&h.session, disk(8)).unwrap(),
        Err(DeviceRefusal::Limit)
    );
    assert_eq!(
        h.view.show_device_series(&h.session, disk(0)).unwrap(),
        Err(DeviceRefusal::AlreadyShown)
    );
    assert_eq!(
        h.session.current_revision(),
        before,
        "a refusal commits nothing"
    );
    // Showing a device's series adds series data, never nodes (§4).
    assert!(h.operations_since(revision).iter().all(|op| !matches!(
        op,
        Operation::CreateNode { .. } | Operation::DeleteNode { .. }
    )));
    h.refresh_at(2 * SECOND);
    // The devices' series are the Disks page's inspector graph's; the card
    // keeps its two aggregates.
    assert_eq!(h.series(Panel::Disk.ids().graph).len(), 2);
    let series = h.series(disk_graph);
    assert_eq!(series.len(), 16);
    assert_eq!(series[0].0, "read sda");
    assert_eq!(series[1].0, "write sda");
    // 2048 + 2 × 311 + 0 sectors of 512 bytes in one second.
    assert_eq!(
        series[0].1,
        vec![(2 * SECOND, sample(((2048 + 2 * 311) * 512) as f64))]
    );
    assert_eq!(
        // The first device's series are labelled by their direction alone.
        h.descriptor(disk_graph, "Read", srui_sdk::metrics::props::SUBJECT_KEY),
        Some(Value::String("disk:8:0:1".into()))
    );
    // Another panel's bound is its own; an interface known by name only
    // has no identity to bind a series to.
    let named = DeviceRef::Interface(InterfaceKey {
        identity: Identity::Named("eth0".into()),
        name: "eth0".into(),
    });
    assert_eq!(
        h.view.show_device_series(&h.session, named).unwrap(),
        Err(DeviceRefusal::NoStableIdentity)
    );
    let eth = |index: u32| {
        DeviceRef::Interface(InterfaceKey {
            identity: Identity::Indexed {
                ifindex: index + 2,
                instance: Some(u64::from(index) + 100),
            },
            name: format!("eth{index}"),
        })
    };
    assert_eq!(
        h.view.show_device_series(&h.session, eth(0)).unwrap(),
        Ok(())
    );
    assert_eq!(h.series(network_graph).len(), 2);
    assert_eq!(h.series(Panel::Network.ids().graph).len(), 2);
    let gone = DeviceRef::Interface(InterfaceKey {
        identity: Identity::Indexed {
            ifindex: 99,
            instance: Some(1),
        },
        name: "eth9".into(),
    });
    assert_eq!(
        h.view.show_device_series(&h.session, gone).unwrap(),
        Err(DeviceRefusal::NotListed)
    );
    // The disk sdc is removed (and sdb recreated under a new sequence
    // number): both release their series at the next sample, and a later
    // device with sdb's name is another device.
    h.source.then = |n| {
        let mut step = wide(n);
        if let Ok(activity) = &mut step.system.disks {
            activity.devices.remove(2);
            if let Ok(topology) = &mut activity.devices[1].topology {
                topology.diskseq = Some(77);
            }
        }
        step
    };
    h.refresh_at(3 * SECOND);
    let dashboard = h.view.dashboard().unwrap();
    assert_eq!(dashboard.series_count(Panel::Disk), 14);
    assert_eq!(dashboard.devices(Panel::Disk).len(), 6);
    assert!(!dashboard.devices(Panel::Disk).contains(&disk(1)));
    let labels: Vec<String> = h
        .series(disk_graph)
        .into_iter()
        .map(|(label, _)| label)
        .collect();
    assert_eq!(labels.len(), 12);
    assert!(!labels.contains(&"read sdb".to_string()) && !labels.contains(&"read sdc".to_string()));
    // Two devices whose labels cut to the same 14-byte fallback cell
    // (`read mm…oot0`) are both shown, the second told apart by a tag from
    // its identity, so their rows never read alike (D1; Codex review of
    // PR #139).
    let twins = |n: u64| {
        let mut step = wide(n);
        if let Ok(activity) = &mut step.system.disks {
            activity.devices[0].counters.name = "mmcblk0boot0".into();
            activity.devices[1].counters.name = "mmcblk1boot0".into();
        }
        step
    };
    let mut t = Harness::new(vec![twins(0)], twins, false);
    t.refresh_at(SECOND);
    let named = |index: u32, name: &str| {
        DeviceRef::Disk(DeviceKey {
            name: name.into(),
            major: 8,
            minor: index * 16,
            diskseq: Some(u64::from(index) + 1),
        })
    };
    // The first device shown is labelled by its directions alone
    // (PX-073-G15); every further one's labels carry its name.
    assert_eq!(
        t.view
            .show_device_series(&t.session, named(2, "sdc"))
            .unwrap(),
        Ok(())
    );
    assert_eq!(
        t.view
            .show_device_series(&t.session, named(0, "mmcblk0boot0"))
            .unwrap(),
        Ok(())
    );
    assert_eq!(
        t.view
            .show_device_series(&t.session, named(1, "mmcblk1boot0"))
            .unwrap(),
        Ok(())
    );
    let labels = t.labels(disk_graph);
    assert_eq!(labels[..2], ["Read", "Written"]);
    assert_eq!(labels[2..4], ["Read mmcblk0boot0", "Written mmcblk0boot0"]);
    for (label, word) in labels[4..6].iter().zip(["Read", "Written"]) {
        let tag = label
            .strip_prefix(&format!("{word} mmcblk1boot0~"))
            .unwrap_or_else(|| panic!("a tagged label: {label}"));
        assert!(
            tag.len() == 3 && tag.bytes().all(|b| b.is_ascii_hexdigit()),
            "{label}"
        );
    }
    let cells: std::collections::HashSet<String> = labels
        .iter()
        .map(|label| srui_sdk::metrics::series_cell(label))
        .collect();
    assert_eq!(
        cells.len(),
        labels.len(),
        "distinct fallback cells: {labels:?}"
    );
    let revision = t.session.current_revision();
    t.refresh_at(2 * SECOND);
    assert!(
        t.session.current_revision() > revision,
        "the next sample commits"
    );
    // The table's selection is the one layout path (PX-073-G16): the
    // selected row's device is the one its inspector shows, so the other
    // five are released and sda keeps the history it recorded.
    h.select_device(DISK_TABLE, DISK_MODEL, "sda");
    assert_eq!(h.view.dashboard().unwrap().devices(Panel::Disk), [disk(0)]);
    assert_eq!(h.view.dashboard().unwrap().series_count(Panel::Disk), 4);
    let series = h.series(disk_graph);
    assert_eq!(series.len(), 2);
    assert_eq!(series[0].0, "read sda");
    assert_eq!(
        series[0].1.len(),
        2,
        "read at 2 s and 3 s: {:?}",
        series[0].1
    );
    // Clearing the selection releases it too: the inspector graph holds no
    // series and no fallback row, and the card keeps its aggregates.
    h.view.select_device(&h.session, DISK_TABLE, None).unwrap();
    assert_eq!(h.view.dashboard().unwrap().series_count(Panel::Disk), 2);
    assert!(h.view.dashboard().unwrap().devices(Panel::Disk).is_empty());
    assert!(h.series(disk_graph).is_empty());
    assert!(h.fallback(disk_fallback).is_empty());
    let card = h.series(Panel::Disk.ids().graph);
    assert_eq!(card.len(), 2);
    assert_eq!(card[0].1.len(), 3, "the card's history is kept");
    // The other panel's device is untouched by the disk table's selection.
    assert_eq!(
        h.view.dashboard().unwrap().devices(Panel::Network),
        [eth(0)]
    );
}

/// Codex review of PR #139: an interface renamed so its label cuts to the
/// same fallback cell as another shown interface's is told apart (a tag
/// from its identity, as `show_device` does), never left to make the
/// validator refuse every later sample and freeze every graph.
#[test]
fn a_rename_that_would_collide_in_the_fallback_table_is_told_apart() {
    let named_like = |n: u64| {
        let mut step = wide(n);
        if let Ok(network) = &mut step.system.network {
            network.interfaces[1].counters.name = "vethaaaa1234".into();
            if n >= 2 {
                // eth2 is renamed: its labels would cut to `In veth…1234`.
                network.interfaces[2].counters.name = "vethbbbb1234".into();
            }
        }
        step
    };
    let mut h = Harness::new(vec![named_like(0)], named_like, false);
    h.refresh_at(SECOND);
    let (network_graph, _) = device_graph(Panel::Network);
    let eth = |index: u32, name: &str| {
        DeviceRef::Interface(InterfaceKey {
            identity: Identity::Indexed {
                ifindex: index + 2,
                instance: Some(u64::from(index) + 100),
            },
            name: name.into(),
        })
    };
    // The first interface's series are `In` and `Out` (PX-073-G15); every
    // further one's carry its name, which is where two can read alike.
    for (index, name) in [(0, "eth0"), (1, "vethaaaa1234"), (2, "eth2")] {
        assert_eq!(
            h.view
                .show_device_series(&h.session, eth(index, name))
                .unwrap(),
            Ok(())
        );
    }
    let revision = h.session.current_revision();
    h.refresh_at(2 * SECOND);
    assert!(
        h.session.current_revision() > revision,
        "the renaming sample commits"
    );
    let series = h.series(network_graph);
    let labels = h.labels(network_graph);
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    assert_eq!(
        labels[..4],
        ["In", "Out", "In vethaaaa1234", "Out vethaaaa1234"]
    );
    for (label, word) in labels[4..6].iter().zip(["In", "Out"]) {
        assert!(
            label.starts_with(&format!("{word} vethbbbb1234~")),
            "{labels:?}"
        );
    }
    let cells: std::collections::HashSet<String> = labels
        .iter()
        .map(|label| srui_sdk::metrics::series_cell(label))
        .collect();
    assert_eq!(
        cells.len(),
        labels.len(),
        "distinct fallback cells: {labels:?}"
    );
    // Every graph went on: the CPU panel and both interfaces hold the
    // renaming sample, and the next sample commits too.
    assert_eq!(series[4].1.last().map(|(at, _)| *at), Some(2 * SECOND));
    let cpu = h.series(Panel::Cpu.ids().graph);
    assert_eq!(cpu[0].1.last().map(|(at, _)| *at), Some(2 * SECOND));
    h.refresh_at(3 * SECOND);
    let cpu = h.series(Panel::Cpu.ids().graph);
    assert_eq!(cpu[0].1.last().map(|(at, _)| *at), Some(3 * SECOND));
    assert_eq!(h.labels(network_graph)[4], labels[4], "stable");
}

/// Audit (Codex review of PR #139): a row for the same device instance
/// under another name (no disk sequence number, so `major:minor` is the
/// identity) is the same series key, so it is refused as already shown
/// rather than refused by the validator (D1: a series key twice).
#[test]
fn the_same_instance_under_another_name_is_already_shown() {
    let unsequenced = |n: u64| {
        let mut step = wide(n);
        if let Ok(disks) = &mut step.system.disks {
            if let Ok(topology) = &mut disks.devices[1].topology {
                topology.diskseq = None;
            }
            if n >= 2 {
                // An incomplete listing names 8:16 otherwise: the shown
                // device is unread, not gone, and keeps its series.
                disks.devices[1].counters.name = "sdz".into();
                disks.truncated = true;
            }
        }
        step
    };
    let mut h = Harness::new(vec![unsequenced(0)], unsequenced, false);
    h.refresh_at(SECOND);
    let sd = |name: &str| {
        DeviceRef::Disk(DeviceKey {
            name: name.into(),
            major: 8,
            minor: 16,
            diskseq: None,
        })
    };
    assert_eq!(
        h.view.show_device_series(&h.session, sd("sdb")).unwrap(),
        Ok(())
    );
    h.refresh_at(2 * SECOND);
    let before = h.session.current_revision();
    assert_eq!(
        h.view
            .show_device_series(&h.session, sd("sdz"))
            .map_err(|error| error.to_string()),
        Ok(Err(DeviceRefusal::AlreadyShown))
    );
    assert_eq!(h.session.current_revision(), before);
}

#[test]
fn missing_optional_hardware_never_suppresses_the_core_dashboard() {
    // A container: no disk with hardware, only loopback, no swap.
    let bare = |n: u64| {
        let mut step = steady(n);
        step.system.swap = Ok(SwapFigures { total: 0, free: 0 });
        step.system.disks = Ok(DiskActivity {
            devices: Vec::new(),
            not_read: 0,
            truncated: false,
        });
        let mut lo = interface(0, 10, 10);
        lo.counters.name = "lo".into();
        if let Ok(topology) = &mut lo.topology {
            topology.kind = NetKind::Loopback;
        }
        step.system.network = Ok(NetActivity {
            interfaces: vec![lo],
            not_read: 0,
            truncated: false,
            sysfs: SysfsCheck::Matches,
        });
        step
    };
    let mut h = Harness::new(vec![bare(0)], bare, false);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    assert!(matches!(
        h.series(Panel::Cpu.ids().graph)[0].1[..],
        [(1000, Reading::Sample(_)), (2000, Reading::Sample(_))]
    ));
    assert_eq!(
        h.series(Panel::Disk.ids().graph)[0].1,
        vec![(SECOND, gap(GapReason::NoneConfigured))]
    );
    assert_eq!(
        h.series(Panel::Network.ids().graph)[0].1,
        vec![(SECOND, gap(GapReason::NoneConfigured))]
    );
    // A source that provides no system figure at all.
    let mut none = Harness::new(
        vec![Step {
            records: processes(),
            completeness: Completeness::Complete,
            system: SystemSample::not_provided(),
        }],
        |_| Step {
            records: processes(),
            completeness: Completeness::Complete,
            system: SystemSample::not_provided(),
        },
        true,
    );
    none.refresh_at(SECOND);
    for panel in Panel::ALL {
        none.session
            .with_store(|store| assert!(store.get_node(panel.ids().graph).is_some()));
    }
    assert_eq!(
        none.series(Panel::Cpu.ids().graph)[0].1,
        vec![(SECOND, gap(GapReason::NotProvided))]
    );
}

#[test]
fn panel_updates_leave_the_selection_filter_and_rows_alone() {
    let mut h = Harness::new(vec![steady(0)], steady, true);
    h.select(300);
    h.view.set_filter(&h.session, "worker").unwrap();
    h.refresh_at(SECOND);
    let rows = h
        .session
        .with_store(|store| store.get_model(MODEL).unwrap().item_count());
    let filter = h.session.with_store(|store| {
        store
            .get_node(FILTER_INPUT)
            .unwrap()
            .get_property(srui_sdk::VALUE)
            .cloned()
    });
    let selected = h.view.inspector_view().process.clone();
    let revision = h.session.current_revision();
    // An interface selected in its table (its series added to its page's
    // inspector graph), samples, and the selection cleared (the series
    // removed).
    h.select_device(NETWORK_TABLE, NETWORK_MODEL, "eth1");
    assert_eq!(h.view.dashboard().unwrap().series_count(Panel::Network), 4);
    for second in 2..=6 {
        h.refresh_at(second * SECOND);
    }
    h.view
        .select_device(&h.session, NETWORK_TABLE, None)
        .unwrap();
    assert_eq!(h.view.dashboard().unwrap().series_count(Panel::Network), 2);
    // Panel work touches only the dashboard's own nodes and models; the
    // rows, the table, the filter and the inspector's selection are
    // untouched by it.
    let operations = h.operations_since(revision);
    assert!(operations
        .iter()
        .any(|op| op.model_id().is_some_and(is_dashboard_model)));
    for op in operations {
        assert_ne!(op.model_id(), Some(MODEL), "no row changed: {op:?}");
        match &op {
            Operation::SetProperty { id, property, .. }
            | Operation::ClearProperty { id, property } => {
                assert!(
                    *id != TABLE || *property != srui_sdk::VALUE,
                    "no selection change: {op:?}"
                );
                assert_ne!(*id, FILTER_INPUT, "{op:?}");
            }
            Operation::MoveNode { .. }
            | Operation::CreateNode { .. }
            | Operation::DeleteNode { .. } => panic!("no structure changed: {op:?}"),
            _ => {}
        }
    }
    assert_eq!(
        h.session
            .with_store(|store| store.get_model(MODEL).unwrap().item_count()),
        rows
    );
    assert_eq!(
        h.session.with_store(|store| store
            .get_node(FILTER_INPUT)
            .unwrap()
            .get_property(srui_sdk::VALUE)
            .cloned()),
        filter
    );
    assert_eq!(h.view.inspector_view().process, selected);
    assert_eq!(h.view.committed_filter().raw(), "worker");
}

#[test]
fn the_drill_down_shows_only_what_was_recorded_for_the_process_key() {
    let mut h = Harness::new(vec![steady(0)], steady, true);
    // The host CPU and memory series are kept once: in the panels, not
    // also in the history (PX-090 hand-off (b)).
    assert!(!h.view.history().unwrap().keeps_host_summary());
    // Nothing selected: no series, and the summary says so.
    assert!(h.drill().is_empty());
    assert!(h
        .description(DRILL_GRAPH)
        .starts_with("No process is selected"));
    h.select(300);
    // Recording starts with the next sample: nothing yet.
    assert!(h.drill().is_empty());
    for second in 1..=3 {
        h.refresh_at(second * SECOND);
    }
    let worker = key(300, "w");
    let history = h.view.history().unwrap().get(&worker).unwrap();
    let drill = h.drill();
    assert_eq!(drill.len(), 2);
    assert_eq!(drill[0].0, "CPU");
    assert_eq!(
        drill[0].1,
        history.series(ProcessSeries::CpuShare).readings()
    );
    assert_eq!(
        drill[1].1,
        history.series(ProcessSeries::Resident).readings()
    );
    assert_eq!(
        drill[0].1[0],
        (SECOND, sample(25.0)),
        "from the first recorded sample"
    );
    assert_eq!(
        h.descriptor(DRILL_GRAPH, "CPU", srui_sdk::metrics::props::SUBJECT_LABEL),
        Some(Value::String("PID 300 · worker".into()))
    );
    let summary = h.description(DRILL_GRAPH);
    assert!(
        summary.starts_with("PID 300 · worker: CPU 25.0% of one CPU, resident 1.2 MiB, sampled"),
        "{summary}"
    );
    assert!(
        summary.contains("live since 08:00:01 UTC, not recorded"),
        "{summary}"
    );
    // The same instance renamed: its series keep their ids and samples, and
    // the label follows the current row (PX-090 hand-off (a)).
    h.source.then = |n| {
        let mut step = steady(n);
        step.records[1].display_name = DisplayName::from("renamed");
        step
    };
    h.refresh_at(4 * SECOND);
    assert_eq!(
        h.descriptor(DRILL_GRAPH, "CPU", srui_sdk::metrics::props::SUBJECT_LABEL),
        Some(Value::String("PID 300 · renamed".into()))
    );
    assert_eq!(h.series(DRILL_GRAPH)[0].1.len(), 4);
    // The process exits and its PID is reused: the old history ends
    // read-only and the drill-down never mixes the newcomer's samples in.
    h.source.then = |n| Step {
        records: vec![record(1, "i", "init", 1), record(300, "w2", "newcomer", 50)],
        completeness: Completeness::Complete,
        system: host(n, 2),
    };
    h.refresh_at(5 * SECOND);
    let summary = h.description(DRILL_GRAPH);
    let drill = h.drill();
    if h.view.dashboard().unwrap().drill_key() == Some(&worker) {
        assert!(
            summary.contains("exited: read-only, no action applies to it"),
            "{summary}"
        );
        assert!(
            drill[0]
                .1
                .iter()
                .all(|(_, reading)| *reading != sample(50.0)),
            "{drill:?}"
        );
    } else {
        assert!(
            drill
                .iter()
                .all(|(_, items)| items.iter().all(|(_, r)| *r != sample(25.0))),
            "{drill:?}"
        );
    }
    // The newcomer under the reused PID, selected: another instance, so
    // another pair of series (another subject key), never the old ones.
    let old_subject = h.descriptor(DRILL_GRAPH, "CPU", srui_sdk::metrics::props::SUBJECT_KEY);
    h.select(300);
    h.refresh_at(6 * SECOND);
    let newcomer = key(300, "w2");
    assert_eq!(h.view.dashboard().unwrap().drill_key(), Some(&newcomer));
    let new_subject = h.descriptor(DRILL_GRAPH, "CPU", srui_sdk::metrics::props::SUBJECT_KEY);
    assert!(
        new_subject.is_some() && new_subject != old_subject,
        "{old_subject:?} {new_subject:?}"
    );
    assert_eq!(
        h.series(DRILL_GRAPH)[0].1,
        h.view
            .history()
            .unwrap()
            .get(&newcomer)
            .unwrap()
            .series(ProcessSeries::CpuShare)
            .readings()
    );
    // The drill-down is two graphs and their tables: nothing in it is a
    // control.
    h.session.with_store(|store| {
        for node in [
            DRILL_GRAPH,
            DRILL_FALLBACK,
            DRILL_RESIDENT_GRAPH,
            DRILL_RESIDENT_FALLBACK,
        ] {
            assert_ne!(store.get_node(node).unwrap().node_type, TypeRef::BUTTON);
        }
    });
}

/// Two instances under one PID in two PID namespaces (a container's and the
/// host's) are two processes: switching the selection from one to the other
/// replaces the drill-down's series, never relabels or extends them.
#[test]
fn the_drill_down_never_takes_one_instance_for_another_under_the_same_pid() {
    fn twin(namespace: u64, name: &str) -> ProcessRecord {
        let mut record = record(300, name, name, 10 * namespace);
        record.key.pid_namespace = Observed::Known(PidNamespaceId(namespace));
        record
    }
    let step = |n: u64| Step {
        records: vec![record(1, "i", "init", 1), twin(7, "alpha"), twin(8, "beta")],
        completeness: Completeness::Complete,
        system: host(n, 2),
    };
    let mut h = Harness::new(vec![step(0)], step, true);
    let by_name = |h: &Harness, name: &str| {
        h.session.with_store(|store| {
            store
                .get_model(MODEL)
                .unwrap()
                .items
                .values()
                .find(|item| matches!(&item.value, Value::List(cells) if cells[2] == Value::String(name.into())))
                .map(|item| item.item_id)
                .unwrap()
        })
    };
    let alpha = by_name(&h, "alpha");
    h.view.select_item(&h.session, CLIENT, Some(alpha)).unwrap();
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    let alpha_subject = h.descriptor(DRILL_GRAPH, "CPU", srui_sdk::metrics::props::SUBJECT_KEY);
    assert_eq!(h.series(DRILL_GRAPH)[0].1.len(), 2);
    // Selecting beta clears the drill-down at once (beta has no samples
    // yet), and its first sample starts beta's own series.
    let beta = by_name(&h, "beta");
    h.view.select_item(&h.session, CLIENT, Some(beta)).unwrap();
    assert_eq!(h.view.dashboard().unwrap().drill_key(), None);
    assert!(h.drill().is_empty());
    h.refresh_at(3 * SECOND);
    let mut beta_key = key(300, "beta");
    beta_key.pid_namespace = Observed::Known(PidNamespaceId(8));
    assert_eq!(h.view.dashboard().unwrap().drill_key(), Some(&beta_key));
    let beta_subject = h.descriptor(DRILL_GRAPH, "CPU", srui_sdk::metrics::props::SUBJECT_KEY);
    assert!(beta_subject.is_some() && beta_subject != alpha_subject);
    assert_eq!(
        h.series(DRILL_GRAPH)[0].1,
        h.view
            .history()
            .unwrap()
            .get(&beta_key)
            .unwrap()
            .series(ProcessSeries::CpuShare)
            .readings(),
        "only beta's samples"
    );
    assert_eq!(
        h.descriptor(DRILL_GRAPH, "CPU", srui_sdk::metrics::props::SUBJECT_LABEL),
        Some(Value::String("PID 300 · beta".into()))
    );
}

/// Bytes of the committed transactions from `revision` on: the dashboard's
/// (those that touch its models or nodes) and how many, the disk and network
/// sections' (PX-055, PX-056: their lines and device tables), and all of
/// them.
fn traffic_since(session: &Session, revision: u64) -> (usize, usize, usize, usize) {
    let mut dashboard = (0, 0);
    let mut sections = 0;
    let mut all = 0;
    for transaction in session.collect_replayed_transactions(revision).unwrap() {
        let operations: Vec<Operation> = transaction
            .operations
            .iter()
            .cloned()
            .map(|op| Operation::try_from(op).unwrap())
            .collect();
        let bytes = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(transaction)),
        });
        all += bytes;
        let touches = operations.iter().any(|op| match op {
            Operation::ModelInsert { id, .. }
            | Operation::ModelDelete { id, .. }
            | Operation::ModelUpdate { id, .. }
            | Operation::ModelResetRange { id, .. } => is_dashboard_model(*id),
            Operation::SetProperty { id, .. } => is_dashboard_node(*id),
            _ => false,
        });
        if touches {
            dashboard.0 += bytes;
            dashboard.1 += 1;
        }
        if operations.iter().any(|op| {
            op.model_id().is_some_and(|id| {
                id == srui_process_explorer::disks::DISK_MODEL
                    || id == srui_process_explorer::network::NETWORK_MODEL
            })
        }) {
            sections += bytes;
        }
    }
    (dashboard.0, dashboard.1, sections, all)
}

/// The bound dashboard.md §7 states for the steady-state panel payload at
/// the 1 s default (amended by PX-073-G01, issue #128). It was stated for
/// every panel expanded with 8 disks' and 8 interfaces' series; the window
/// (PX-073-G16) shows every card, the process history and one selected
/// disk and interface, and is held to the same bound.
const STEADY_STATE_BOUND: usize = 8 * 1024;

/// The disk and the interface `index` of [`host`], as the server API takes
/// them.
fn devices(index: u32) -> (DeviceRef, DeviceRef) {
    (
        DeviceRef::Disk(DeviceKey {
            name: format!("sd{}", char::from(b'a' + index as u8)),
            major: 8,
            minor: index * 16,
            diskseq: Some(u64::from(index) + 1),
        }),
        DeviceRef::Interface(InterfaceKey {
            identity: Identity::Indexed {
                ifindex: index + 2,
                instance: Some(u64::from(index) + 100),
            },
            name: format!("eth{index}"),
        }),
    )
}

#[test]
fn steady_state_traffic_stays_within_the_bound_in_the_default_and_fully_expanded_layouts() {
    // Run past the 900-sample retention so every append also evicts, and the
    // fallback past 60 rows, at the 1 s default.
    let mut h = Harness::new(vec![wide(0)], wide, true);
    h.select(300);
    let warm = 905;
    for second in 1..=warm {
        h.refresh_at(second * SECOND);
    }
    let measured = 30;
    let revision = h.session.current_revision();
    for second in warm + 1..=warm + measured {
        h.refresh_at(second * SECOND);
    }
    let (default_dashboard, transactions, _, default_all) = traffic_since(&h.session, revision);
    let default_per_second = default_dashboard / measured as usize;
    // The dashboard's own transactions (those that touch its models or its
    // nodes): the sample's, and the window's texts that follow it (the
    // meter line, the cards' figures and the status bar; PX-073-G16).
    assert_eq!(
        transactions,
        2 * measured as usize,
        "the sample's transaction and the window's texts, per sample"
    );

    // Fully expanded (PX-073-G16): every card, the process history, and one
    // disk and one interface selected, each showing its own two series in
    // its page's inspector graph.
    h.select_device(DISK_TABLE, DISK_MODEL, "sda");
    h.select_device(NETWORK_TABLE, NETWORK_MODEL, "eth0");
    let (sda, eth0) = devices(0);
    assert_eq!(h.view.selected_devices(), [Some(sda), Some(eth0)]);
    let start = warm + measured;
    for second in start + 1..=start + warm {
        h.refresh_at(second * SECOND);
    }
    let revision = h.session.current_revision();
    for second in start + warm + 1..=start + warm + measured {
        h.refresh_at(second * SECOND);
    }
    let (expanded_dashboard, transactions, sections, expanded_all) =
        traffic_since(&h.session, revision);
    assert_eq!(transactions, 2 * measured as usize);
    let expanded_per_second = expanded_dashboard / measured as usize;
    let host_series: usize = Panel::ALL
        .iter()
        .map(|panel| h.view.dashboard().unwrap().series_count(*panel))
        .sum();
    assert_eq!(
        host_series,
        1 + 2 + 4 + 4,
        "7 aggregates and 4 device series"
    );
    println!(
        "PX-073-G16 steady-state traffic at 1 s over {measured} samples: default layout \
         dashboard={default_per_second} B/s (all transactions {} B/s); fully expanded \
         ({host_series} host series + process history 2) dashboard={expanded_per_second} \
         B/s (all transactions {} B/s, of which the PX-055/PX-056 sections' lines and \
         device tables for 10 disks and 10 interfaces {} B/s); bound={STEADY_STATE_BOUND} B/s",
        default_all / measured as usize,
        expanded_all / measured as usize,
        sections / measured as usize
    );
    assert!(
        expanded_per_second <= STEADY_STATE_BOUND,
        "{expanded_per_second}"
    );
    assert!(default_per_second < expanded_per_second);

    // The snapshot reserves: the dashboard's share of a fresh client's
    // catch-up snapshot in this layout, every series at its 900-sample
    // bound. `the_dashboard_reserves_cover_the_widest_dashboard` measures
    // the widest one.
    let host_graphs = dashboard_snapshot_bytes(&h.session, false);
    let drill = dashboard_snapshot_bytes(&h.session, true);
    println!(
        "PX-073-G16 snapshot share, fully expanded: dashboard nodes and host graphs=\
         {host_graphs} reserve={DASHBOARD_RESERVE_BYTES}; process history graphs={drill} \
         reserve={HISTORY_RESERVE_BYTES}"
    );
    assert!(host_graphs <= DASHBOARD_RESERVE_BYTES);
    assert!(drill <= HISTORY_RESERVE_BYTES);
    for graph in [Panel::Network.ids().graph, device_graph(Panel::Network).0] {
        let series = h.series(graph);
        assert_eq!(series.len(), 2);
        assert!(
            series.iter().all(|(_, items)| items.len() == 900),
            "at the bound"
        );
    }
}

/// [`crowded`], and every process renames itself every second.
fn crowded_and_renamed(n: u64) -> Step {
    let mut step = crowded(n);
    for (index, record) in step.records.iter_mut().enumerate() {
        record.display_name = DisplayName::from(format!("renamed-{index}-{n}").as_str());
    }
    step
}

/// Seven processes whose shares and memory change every second.
fn crowded(n: u64) -> Step {
    let mut step = wide(n);
    step.records = (0..7)
        .map(|index| {
            let pid = 300 + index;
            let mut record = record(
                pid,
                "w",
                &format!("recorded-{pid}"),
                10 + (n * 7 + u64::from(pid)) % 80,
            );
            record.resident = Observed::Known((20 << 20) + (n % 97 + u64::from(pid)) * 40_961);
            record
        })
        .collect();
    step
}

/// dashboard.md §7, amended 2027-01-01 (PX-073-G20): with four recordings and
/// a fifth process selected, in the widest window it reaches, the dashboard's
/// transactions stay within the steady-state bound, the process graphs within
/// their reserve, and the store within its memory bound.
#[test]
fn four_recordings_and_a_selected_process_stay_within_every_bound() {
    for (what, step) in [
        ("with names that stay", crowded as fn(u64) -> Step),
        ("each with a new name every second", crowded_and_renamed),
    ] {
        four_recordings_stay_within_every_bound(what, step);
    }
}

fn four_recordings_stay_within_every_bound(what: &str, step: fn(u64) -> Step) {
    use srui_process_explorer::history::{MAX_HISTORY_BYTES, MAX_RECORDINGS_BYTES};
    let mut h = Harness::new(vec![step(0)], step, true);
    h.select_device(DISK_TABLE, DISK_MODEL, "sda");
    h.select_device(NETWORK_TABLE, NETWORK_MODEL, "eth0");
    for pid in 300..304 {
        h.select(pid);
        h.record_selected();
    }
    h.select(304);
    let warm = 905;
    for second in 1..=warm {
        h.refresh_at(second * SECOND);
    }
    let measured = 30;
    let revision = h.session.current_revision();
    for second in warm + 1..=warm + measured {
        h.refresh_at(second * SECOND);
    }
    let (bytes, transactions, _, _) = traffic_since(&h.session, revision);
    assert_eq!(transactions, 2 * measured as usize);
    let per_second = bytes / measured as usize;
    let mut series = h.drill();
    for graph in [RECORDED_CPU_GRAPH, RECORDED_RESIDENT_GRAPH] {
        let recorded = h.series(graph);
        assert_eq!(recorded.len(), 4);
        series.extend(recorded);
    }
    assert_eq!(series.len(), 10);
    // A recording's line keeps the last of its places for the gap it ends in.
    let lengths: Vec<usize> = series.iter().map(|(_, items)| items.len()).collect();
    assert_eq!(lengths[..2], [900; 2]);
    assert_eq!(lengths[2..], [899; 8]);
    let graphs = dashboard_snapshot_bytes(&h.session, true);
    let rest = dashboard_snapshot_bytes(&h.session, false);
    let held = h.view.history().unwrap().bytes();
    println!(
        "PX-073-G20 four recordings and a selected process, {what}: {per_second} B/s (bound \
         {STEADY_STATE_BOUND}); process graphs {graphs} (reserve {HISTORY_RESERVE_BYTES}), \
         the rest {rest} (reserve {DASHBOARD_RESERVE_BYTES}); store {held} (bound \
         {MAX_RECORDINGS_BYTES}, R1's {MAX_HISTORY_BYTES})"
    );
    assert!(per_second <= STEADY_STATE_BOUND, "{per_second}");
    assert!(graphs <= HISTORY_RESERVE_BYTES, "{graphs}");
    assert!(rest <= DASHBOARD_RESERVE_BYTES, "{rest}");
    assert!(held <= MAX_RECORDINGS_BYTES, "{held}");
    // Stopped recordings cost no traffic while they are held: what a sample
    // sends is what the others changed.
    h.at((warm + measured) * SECOND + 1);
    for slot in 0..4 {
        let revision = h.session.current_revision();
        assert!(h.view.stop_recording(&h.session, slot, revision).unwrap());
    }
    let revision = h.session.current_revision();
    for second in warm + measured + 1..=warm + 2 * measured {
        h.refresh_at(second * SECOND);
    }
    let (stopped, _, _, _) = traffic_since(&h.session, revision);
    assert!(
        stopped / (measured as usize) < per_second - 800,
        "{} of {per_second}",
        stopped / measured as usize
    );
}

/// dashboard.md §7: the snapshot reserves cover the widest dashboard the
/// store can hold. The window shows one device per panel, but the server
/// API still bounds a panel at [`MAX_EXPANDED_DEVICES`] devices, so the
/// widest is every card, eight disks' and eight interfaces' own series (39
/// host series) and the two process history graphs, every series at its
/// 900-sample bound and every fallback table at its 60 rows per series.
#[test]
fn the_dashboard_reserves_cover_the_widest_dashboard() {
    let mut h = Harness::new(vec![wide(0)], wide, true);
    h.select(300);
    h.refresh_at(SECOND);
    for index in 0..MAX_EXPANDED_DEVICES as u32 {
        let (disk, eth) = devices(index);
        assert_eq!(h.view.show_device_series(&h.session, disk).unwrap(), Ok(()));
        assert_eq!(h.view.show_device_series(&h.session, eth).unwrap(), Ok(()));
    }
    for second in 2..=906 {
        h.refresh_at(second * SECOND);
    }
    let mut host_series = 0;
    for (graph, series) in [
        (Panel::Cpu.ids().graph, 1),
        (Panel::Memory.ids().graph, 2),
        (Panel::Disk.ids().graph, 2),
        (Panel::Network.ids().graph, 2),
        (device_graph(Panel::Disk).0, 2 * MAX_EXPANDED_DEVICES),
        (device_graph(Panel::Network).0, 2 * MAX_EXPANDED_DEVICES),
    ] {
        let held = h.series(graph);
        assert_eq!(held.len(), series, "#{graph}");
        assert!(
            held.iter().all(|(_, items)| items.len() == 900),
            "#{graph}: every series at the bound"
        );
        host_series += held.len();
    }
    assert_eq!(host_series, 1 + 2 + 18 + 18, "39 host series");
    let drill = h.drill();
    assert_eq!(drill.len(), 2);
    assert!(drill.iter().all(|(_, items)| items.len() == 900));
    let host_graphs = dashboard_snapshot_bytes(&h.session, false);
    let history = dashboard_snapshot_bytes(&h.session, true);
    println!(
        "PX-073-G16 snapshot share, widest: dashboard nodes and host graphs={host_graphs} \
         reserve={DASHBOARD_RESERVE_BYTES}; process history graphs={history} \
         reserve={HISTORY_RESERVE_BYTES}"
    );
    assert!(host_graphs <= DASHBOARD_RESERVE_BYTES, "{host_graphs}");
    assert!(history <= HISTORY_RESERVE_BYTES, "{history}");
}

/// The encoded bytes of the operations a catch-up snapshot carries for the
/// dashboard's nodes and the host graphs' models (or the drill-down's), as
/// the session's own snapshot exporter emits them.
fn dashboard_snapshot_bytes(session: &Session, drill: bool) -> usize {
    let hello = srui_protocol::ClientHello {
        core_version: "0.5.0".to_string(),
        profiles: vec!["org.srui.standard-widgets/1".to_string()],
        limits: None,
        client_instance_id: vec![9, 9, 9],
        client_metadata: Default::default(),
        known_resource_hashes: vec![],
    };
    let snapshot = session
        .bootstrap_fresh_client(&hello)
        .expect("a fresh client attaches")
        .snapshot
        .expect("a catch-up snapshot");
    // The processes' four graphs' models and nodes: the selected one's
    // (PX-073-G16) and the recordings' (PX-073-G20).
    let slots = |from: u64| {
        FIRST_MODEL + from * MODELS_PER_GRAPH..FIRST_MODEL + (from + 2) * MODELS_PER_GRAPH
    };
    let is_drill_model = |id: &u64| slots(4).contains(id) || slots(8).contains(id);
    let is_drill_node = |id: NodeId| {
        [
            DRILL_GRAPH,
            DRILL_FALLBACK,
            DRILL_RESIDENT_GRAPH,
            DRILL_RESIDENT_FALLBACK,
            RECORDED_CPU_GRAPH,
            RECORDED_CPU_FALLBACK,
            RECORDED_RESIDENT_GRAPH,
            RECORDED_RESIDENT_FALLBACK,
        ]
        .contains(&id)
    };
    let framed = |operations| {
        srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(
                srui_protocol::Transaction {
                    base_revision: 0,
                    new_revision: 0,
                    priority: 0,
                    operations,
                },
            )),
        })
    };
    // What one operation adds to a transaction: its bytes in
    // `Transaction.operations` (the envelope's own prefixes may grow by a
    // byte or two, which only over-counts).
    let empty = framed(Vec::new());
    snapshot
        .operations
        .into_iter()
        .filter(|op| {
            let op = Operation::try_from(op.clone()).unwrap();
            let model = match &op {
                Operation::CreateModel { id, .. }
                | Operation::ModelResetRange { id, .. }
                | Operation::ModelInsert { id, .. } => Some(id.get()),
                _ => None,
            };
            let node = match &op {
                Operation::CreateNode { id, .. } => Some(*id),
                _ => None,
            };
            if drill {
                model.is_some_and(|id| is_drill_model(&id)) || node.is_some_and(is_drill_node)
            } else {
                model.is_some_and(|id| {
                    (is_dashboard_model(ModelId::new(id)) && !is_drill_model(&id))
                        // The Customize Layout sheet's list is the window's too.
                        || id == srui_process_explorer::chrome::CUSTOMIZE_MODEL.get()
                }) || node.is_some_and(|id| is_dashboard_node(id) && !is_drill_node(id))
            }
        })
        .map(|op| framed(vec![op]) - empty)
        .sum()
}

/// PX-073-G08 (checklist run 1, item 17): a client without the metrics
/// profile reads each graph as its Standard Widget fallback table. The
/// profile fixes the rows oldest first, series-major (F2), so the table asks
/// to keep at least eight rows in view (a `minimum_size` hint) and names the
/// first series' newest row as `keep_visible` after every sample, pause and
/// selection; its label names the time zone of its Time cells, which are the
/// graph's sample times in UTC.
#[test]
fn fallback_tables_keep_eight_rows_and_the_newest_sample_in_view_and_name_their_time_zone() {
    use srui_process_explorer::dashboard::{
        FALLBACK_TABLE_MIN_HEIGHT, FALLBACK_TABLE_MIN_ROWS, FALLBACK_TIME_ZONE_NOTE,
    };
    let mut h = Harness::new(vec![steady(0)], steady, true);
    h.select(300);
    // Every graph of the window: the four cards', the two history graphs'
    // and, with a row selected in each device table, the two inspectors'.
    h.select_device(DISK_TABLE, DISK_MODEL, "sda");
    h.select_device(NETWORK_TABLE, NETWORK_MODEL, "eth0");
    let graphs: Vec<(NodeId, NodeId)> = Panel::ALL
        .iter()
        .map(|panel| (panel.ids().graph, panel.ids().fallback))
        .chain([
            (DRILL_GRAPH, DRILL_FALLBACK),
            (DRILL_RESIDENT_GRAPH, DRILL_RESIDENT_FALLBACK),
            device_graph(Panel::Disk),
            device_graph(Panel::Network),
        ])
        .collect();
    // And the Recorded page's two, whose tables share the page and grow with
    // it (`recording_test.rs`).
    assert_eq!(graphs.len() as u64 + 2, GRAPHS);
    let property = |node: NodeId, property: PropertyRef| {
        h.session.with_store(|store| {
            store
                .get_node(node)
                .and_then(|node| node.get_property(property))
                .cloned()
        })
    };
    // Eight rows: a header of up to 28 points and rows of up to 26.
    const { assert!(FALLBACK_TABLE_MIN_ROWS >= 8) };
    const { assert!(FALLBACK_TABLE_MIN_HEIGHT >= 28.0 + 8.0 * 26.0) };
    for (_, fallback) in &graphs {
        assert_eq!(
            property(*fallback, PropertyRef::MINIMUM_SIZE),
            Some(Value::Size(srui_sdk::Size::new(
                0.0,
                FALLBACK_TABLE_MIN_HEIGHT
            ))),
            "#{fallback} keeps eight rows in view"
        );
        match property(*fallback, PropertyRef::LABEL) {
            Some(Value::String(label)) => {
                assert!(label.ends_with(FALLBACK_TIME_ZONE_NOTE), "{label}");
                assert!(label.contains("UTC"), "{label}");
            }
            other => panic!("a fallback label: {other:?}"),
        }
    }

    // Past the 60-row bound, so every sample also drops the oldest row.
    let check = |h: &Harness, when: &str| {
        for (graph, fallback) in &graphs {
            let series = h.series(*graph);
            let Some((first_label, first_items)) = series.first() else {
                panic!("#{graph} {when}: a first series");
            };
            let rows = h.fallback(*fallback);
            assert!(rows.len() >= 8, "#{fallback} {when}: {} rows", rows.len());
            // The first series' block is the leading rows with its cell.
            let block = rows.iter().take_while(|row| row[0] == rows[0][0]).count();
            assert_eq!(block, first_items.len().min(60), "#{fallback} {when}");
            let newest_row = h.session.with_store(|store| {
                let model = match store
                    .get_node(*fallback)
                    .and_then(|node| node.get_property(PropertyRef::MODEL_REF))
                {
                    Some(Value::UnsignedInt(model)) => ModelId::new(*model),
                    other => panic!("a fallback model: {other:?}"),
                };
                store
                    .get_model(model)
                    .unwrap()
                    .get_item_by_index(block as u64 - 1)
                    .unwrap()
                    .item_id
            });
            assert_eq!(
                h.session
                    .with_store(|store| store.get_node(*fallback).unwrap().keep_visible()),
                Some(newest_row),
                "#{fallback} {when}: the first series' ({first_label}) newest row is kept in view"
            );
            // That row is the newest sample, at its time in UTC.
            let epoch = match h.session.with_store(|store| {
                store
                    .get_node(*graph)
                    .unwrap()
                    .properties
                    .iter()
                    .find(|(p, _)| p.local_id == srui_sdk::metrics::props::EPOCH_UNIX_MS)
                    .map(|(_, value)| value.clone())
            }) {
                Some(Value::UnsignedInt(epoch)) => epoch,
                other => panic!("an epoch: {other:?}"),
            };
            let (newest_offset, _) = *first_items.last().unwrap();
            assert_eq!(
                rows[block - 1][1],
                srui_sdk::metrics::format_clock(epoch + newest_offset, 0),
                "#{fallback} {when}"
            );
        }
    };
    for second in 1..=70 {
        h.refresh_at(second * SECOND);
    }
    check(&h, "after 70 samples");
    // A pause appends gap rows; the hint follows them, and the gap row's
    // later duration update keeps it.
    h.at(70 * SECOND + 500);
    h.view.pause_view(&h.session).unwrap();
    check(&h, "after a pause");
    h.at(72 * SECOND);
    h.view.resume_view(&h.session).unwrap();
    h.refresh_at(72 * SECOND);
    h.refresh_at(73 * SECOND);
    check(&h, "after the pause ended");
    // A selection replaces the drill-down's series at once, from what the
    // history recorded (no sample in between); the hint follows.
    h.select(1);
    h.record_selected();
    for second in 74..=85 {
        h.refresh_at(second * SECOND);
    }
    check(&h, "after samples of a new selection");
    h.select(300);
    h.select(1);
    check(&h, "after selecting init again");
    // No read past the deadline: the timer's stale gaps; the hint follows.
    h.at(90 * SECOND);
    assert!(h.view.mark_dashboard_stale(&h.session).unwrap() > 0);
    check(&h, "after the stale gaps");
}

// PX-073-G15, second round.

/// A measured host whose memory and swap totals are the ones given; half of
/// each is used.
fn with_totals(n: u64, memory: u64, swap: u64) -> Step {
    let mut step = measured(n, 2);
    step.system.memory = Ok(MemoryFigures {
        total: memory,
        available: memory / 2,
    });
    step.system.swap = Ok(SwapFigures {
        total: swap,
        free: swap / 2,
    });
    step
}

/// The Memory card's graph: a share axis over the host's totals, which the
/// metrics profile admits for bytes used (metrics-profile.md §5.4), and a
/// Swap series only while swap is configured. No node is created or deleted
/// by any of it.
#[test]
fn the_memory_graph_is_scaled_to_the_hosts_totals_and_shows_swap_only_while_configured() {
    use srui_sdk::metrics::{props, AxisSpec, Unit};
    const GIB: u64 = 1 << 30;
    let mut h = Harness::new(
        vec![
            with_totals(0, 8 * GIB, 0),
            with_totals(1, 8 * GIB, 0),
            with_totals(2, 8 * GIB, 2 * GIB),
            with_totals(3, 8 * GIB, 16 * GIB),
            with_totals(4, 4 * GIB, 0),
            // Swap could not be read: nothing is added for it.
            {
                let mut step = with_totals(5, 4 * GIB, 0);
                step.system.swap = Err(FigureGap::Unusable);
                step
            },
        ],
        steady,
        false,
    );
    let graph = Panel::Memory.ids().graph;
    let namespace = h.view.dashboard().unwrap().namespace();
    let labels = |h: &Harness| -> Vec<String> {
        h.series(graph)
            .into_iter()
            .map(|(label, _)| label)
            .collect()
    };
    let axis = |h: &Harness| {
        h.session.with_store(|store| {
            store
                .get_node(graph)
                .unwrap()
                .get_property(namespace.prop(props::PRIMARY_AXIS))
                .cloned()
        })
    };
    let share = |top: u64| Some(AxisSpec::share(Unit::Bytes, top as f64).to_value(namespace));
    let nodes = h.session.node_count();
    // Installed, before a sample states the totals: one series on the axis
    // the graph was created with.
    assert_eq!(labels(&h), ["Used"]);
    assert_eq!(
        axis(&h),
        Some(AxisSpec::zero_based(Unit::Bytes).to_value(namespace))
    );

    // No swap: one series, and the axis is 0 to the memory total.
    h.refresh_at(SECOND);
    assert_eq!(labels(&h), ["Used"]);
    assert_eq!(axis(&h), share(8 * GIB));
    assert_eq!(
        h.series(graph)[0].1.last(),
        Some(&(SECOND, sample((4 * GIB) as f64)))
    );
    let summary = h.description(graph);
    assert!(
        summary.contains("Used 4.0 GiB") && summary.contains("Swap unconfigured"),
        "{summary}"
    );

    // Swap configured: its series joins, and the top holds both: the
    // larger of the two totals.
    h.refresh_at(2 * SECOND);
    assert_eq!(labels(&h), ["Used", "Swap"]);
    assert_eq!(axis(&h), share(8 * GIB));
    assert_eq!(
        h.series(graph)[1].1,
        [(2 * SECOND, sample(GIB as f64))],
        "its history starts with the sample that configured it"
    );
    h.refresh_at(3 * SECOND);
    assert_eq!(labels(&h), ["Used", "Swap"]);
    assert_eq!(axis(&h), share(16 * GIB));
    assert!(h.description(graph).contains("Swap 8.0 GiB"));

    // Swap gone and less memory: the series leaves with its history, and
    // the top never shrinks under the samples the graph still holds.
    h.refresh_at(4 * SECOND);
    assert_eq!(labels(&h), ["Used"]);
    assert_eq!(axis(&h), share(16 * GIB));
    assert!(h.description(graph).contains("Swap unconfigured"));
    // An unreadable swap adds no series and says why in the summary.
    h.refresh_at(5 * SECOND);
    assert_eq!(labels(&h), ["Used"]);
    assert!(!h.description(graph).contains("Swap unconfigured"));
    assert!(h.description(graph).contains("Swap "));
    // Back, as the fixture's steady host has it.
    h.refresh_at(6 * SECOND);
    assert_eq!(labels(&h), ["Used", "Swap"]);
    assert_eq!(h.series(graph)[1].1.len(), 1);

    // Series are items of the graph's own model: no node came or went.
    assert_eq!(h.session.node_count(), nodes);
    assert_eq!(h.view.dashboard().unwrap().series_count(Panel::Memory), 2);
    // The CPU graph's axis, which this follows, is untouched.
    assert_eq!(
        h.session.with_store(|store| store
            .get_node(Panel::Cpu.ids().graph)
            .unwrap()
            .get_property(namespace.prop(props::PRIMARY_AXIS))
            .cloned()),
        Some(AxisSpec::share(Unit::Percent, 100.0).to_value(namespace))
    );
}

/// PX-073-G19 (the owner's review): the scale of a process's CPU graph is a
/// statement, not the process's own largest value. It is the whole of one CPU
/// for a process that uses less, the next doubling for one that uses more,
/// it holds every sample the graph shows, and it starts again for another
/// process and once the larger samples have left the window. Resident memory
/// has no total of its own: it is scaled from zero to its data.
#[test]
fn a_process_cpu_graph_is_scaled_to_one_cpu_and_grows_in_doublings() {
    use srui_sdk::metrics::{props, AxisSpec, Unit};
    let using = |n: u64, percent: u64| {
        let mut step = measured(n, 2);
        step.records = vec![
            record(1, "i", "init", 1),
            record(300, "w", "worker", percent),
        ];
        step
    };
    let idle = |n: u64| {
        let mut step = measured(n, 2);
        step.records = vec![record(1, "i", "init", 1), record(300, "w", "worker", 0)];
        step
    };
    let steps = [0, 0, 100, 150, 201, 30]
        .into_iter()
        .enumerate()
        .map(|(n, percent)| using(n as u64, percent))
        .collect();
    let mut h = Harness::new(steps, idle, true);
    let namespace = h.view.dashboard().unwrap().namespace();
    let axis = |h: &Harness, graph: NodeId| {
        h.session.with_store(|store| {
            store
                .get_node(graph)
                .unwrap()
                .get_property(namespace.prop(props::PRIMARY_AXIS))
                .cloned()
                .unwrap()
        })
    };
    let percent = |top: f64| AxisSpec::share(Unit::Percent, top).to_value(namespace);
    assert_eq!(axis(&h, DRILL_GRAPH), percent(100.0), "before a selection");
    h.select(300);
    h.record_selected();
    for (second, top) in [(1, 100.0), (2, 100.0), (3, 200.0), (4, 400.0), (5, 400.0)] {
        h.refresh_at(second * SECOND);
        assert_eq!(axis(&h, DRILL_GRAPH), percent(top), "after second {second}");
    }
    assert_eq!(
        axis(&h, DRILL_RESIDENT_GRAPH),
        AxisSpec::zero_based(Unit::Bytes).to_value(namespace)
    );
    // Another process is another scale, and the first one's comes back whole.
    h.select(1);
    assert_eq!(axis(&h, DRILL_GRAPH), percent(100.0));
    h.select(300);
    assert_eq!(axis(&h, DRILL_GRAPH), percent(400.0));
    // The samples over one CPU leave the recording: the scale comes down.
    let mut second = 6;
    while h.series(DRILL_GRAPH)[0]
        .1
        .iter()
        .any(|(_, reading)| matches!(reading, Reading::Sample(value) if *value > 100.0))
    {
        assert_ne!(axis(&h, DRILL_GRAPH), percent(100.0), "second {second}");
        h.refresh_at(second * SECOND);
        second += 1;
        assert!(second < 2000, "a recording is bounded");
    }
    assert_eq!(axis(&h, DRILL_GRAPH), percent(100.0));
}

/// PX-073-G19: the scale is that of the samples the graph keeps. The timer's
/// `stale` gap evicts the graph's oldest item while the history, which has no
/// such gap, still holds it: when that was the one sample over one CPU, the
/// scale comes down with it, at once, and no later sync puts it back.
#[test]
fn the_cpu_scale_follows_the_samples_the_graph_keeps_not_the_historys() {
    use srui_sdk::metrics::{props, AxisSpec, Unit};
    let using = |n: u64, percent: u64| {
        let mut step = measured(n, 2);
        step.records = vec![
            record(1, "i", "init", 1),
            record(300, "w", "worker", percent),
        ];
        step
    };
    let idle = |n: u64| {
        let mut step = measured(n, 2);
        step.records = vec![record(1, "i", "init", 1), record(300, "w", "worker", 0)];
        step
    };
    let mut h = Harness::new(
        vec![using(0, 0), using(1, 0), using(2, 0), using(3, 201)],
        idle,
        true,
    );
    let namespace = h.view.dashboard().unwrap().namespace();
    let axis = |h: &Harness| {
        h.session.with_store(|store| {
            store
                .get_node(DRILL_GRAPH)
                .unwrap()
                .get_property(namespace.prop(props::PRIMARY_AXIS))
                .cloned()
                .unwrap()
        })
    };
    let percent = |top: f64| AxisSpec::share(Unit::Percent, top).to_value(namespace);
    h.view.set_interval_input(&h.session, "500").unwrap();
    assert_eq!(
        h.view.apply_interval(&h.session).unwrap(),
        Ok(Duration::from_millis(500))
    );
    h.select(300);
    // As many reads as it takes for the large one to be the oldest of 900.
    for read in 1..=902 {
        h.refresh_at(read * 500);
    }
    let large = |readings: &[(u64, Reading)]| {
        readings
            .iter()
            .position(|(_, reading)| matches!(reading, Reading::Sample(value) if *value > 100.0))
    };
    let recorded = |h: &Harness| {
        h.view
            .history()
            .unwrap()
            .get(&key(300, "w"))
            .unwrap()
            .series(ProcessSeries::CpuShare)
            .readings()
    };
    assert_eq!(large(&recorded(&h)), Some(0), "the history's oldest");
    assert_eq!(large(&h.drill()[0].1), Some(0), "and the graph's");
    assert_eq!(axis(&h), percent(400.0));
    h.at(902 * 500 + 1600);
    assert!(h.view.mark_dashboard_stale(&h.session).unwrap() >= 2);
    assert_eq!(large(&recorded(&h)), Some(0), "still the history's");
    assert_eq!(large(&h.drill()[0].1), None, "the graph's no more");
    assert_eq!(axis(&h), percent(100.0), "the scale went with it");
    h.view.set_interval_input(&h.session, "250").unwrap();
    assert_eq!(
        h.view.apply_interval(&h.session).unwrap(),
        Ok(Duration::from_millis(250))
    );
    assert_eq!(large(&recorded(&h)), Some(0));
    assert_eq!(axis(&h), percent(100.0), "nor does a sync put it back");
}

/// PX-073-G19: the cards' widths are no function of their figures: each asks
/// for a width of its own, and says nothing of its height.
#[test]
fn every_card_asks_for_a_width_that_no_figure_changes() {
    let mut h = Harness::new(vec![steady(0)], steady, true);
    let hints = |h: &Harness| {
        Panel::ALL.map(|panel| {
            h.session.with_store(|store| {
                store
                    .get_node(panel.ids().column)
                    .unwrap()
                    .get_property(PropertyRef::PREFERRED_SIZE)
                    .cloned()
            })
        })
    };
    let first = hints(&h);
    for (panel, hint) in Panel::ALL.iter().zip(&first) {
        assert!(
            matches!(hint, Some(Value::Size(size)) if size.width >= 150.0 && size.height == 0.0),
            "{panel:?}: {hint:?}"
        );
    }
    for second in 1..=3 {
        h.refresh_at(second * SECOND);
    }
    assert_eq!(hints(&h), first);
}

/// `--prefill-history` (the fake host fixture's only): the scans it takes
/// are one interval apart on the view's clock, and the process, the disk
/// and the interface it selects record their own histories from the first.
#[test]
fn a_prefill_records_scans_an_interval_apart_and_what_it_selected() {
    let mut h = Harness::new(vec![measured(0, 2)], steady, true);
    let clock = Arc::clone(&h.clock);
    let scans = 60;
    h.view
        .prefill(
            &h.session,
            &mut h.source,
            &|step| *clock.0.lock().unwrap() += step,
            (scans, Duration::from_millis(SECOND)),
            (300, "sda", "eth0"),
            &[],
        )
        .unwrap();
    let span = |items: &[(u64, Reading)]| items.last().unwrap().0 - items.first().unwrap().0;
    // Every card holds one item per scan, a second apart.
    for panel in Panel::ALL {
        for (label, items) in h.series(panel.ids().graph) {
            assert_eq!(items.len(), scans as usize, "{panel:?} {label}");
            assert_eq!(span(&items), u64::from(scans - 1) * SECOND, "{label}");
            assert_eq!(items[0].0, SECOND, "{label}");
        }
    }
    // The selected process's history, from the first scan on.
    assert_eq!(h.view.inspector().selected(), Some(h.item(300)));
    // A client that attaches now is told the three selected rows, in the
    // tables themselves and not only by what the inspectors say.
    let hello = srui_protocol::ClientHello {
        core_version: "0.5.0".to_string(),
        profiles: vec!["org.srui.standard-widgets/1".to_string()],
        client_instance_id: vec![9, 9, 9],
        ..Default::default()
    };
    let snapshot = h
        .session
        .bootstrap_fresh_client(&hello)
        .unwrap()
        .snapshot
        .expect("a catch-up snapshot");
    let created: Vec<Operation> = snapshot
        .operations
        .into_iter()
        .map(|op| Operation::try_from(op).unwrap())
        .collect();
    let device = |model: ModelId, name: &str| {
        h.session.with_store(|store| {
            store
                .get_model(model)
                .unwrap()
                .items
                .values()
                .find(|item| {
                    matches!(&item.value, Value::List(cells) if cells[0] == Value::from(name))
                })
                .map(|item| item.item_id)
                .unwrap()
        })
    };
    for (table, item) in [
        (srui_process_explorer::TABLE, h.item(300)),
        (DISK_TABLE, device(DISK_MODEL, "sda")),
        (NETWORK_TABLE, device(NETWORK_MODEL, "eth0")),
    ] {
        let selected = created.iter().any(|op| match op {
            Operation::CreateNode { id, properties, .. } if *id == table => {
                properties.iter().any(|(property, value)| {
                    *property == PropertyRef::VALUE && *value == Value::ItemId(item)
                })
            }
            Operation::SetProperty {
                id,
                property,
                value,
            } => *id == table && *property == PropertyRef::VALUE && *value == Value::ItemId(item),
            _ => false,
        });
        assert!(selected, "{table:?} selects {item:?} in the snapshot");
    }
    let drill = h.drill();
    assert_eq!(drill.len(), 2);
    for (label, items) in &drill {
        assert!(
            items.len() >= scans as usize - 1,
            "{label}: {}",
            items.len()
        );
        assert!(span(items) >= u64::from(scans - 2) * SECOND, "{label}");
    }
    // And the selected disk's and interface's own series.
    for (panel, name) in [(Panel::Disk, "sda"), (Panel::Network, "eth0")] {
        assert_eq!(
            h.view
                .dashboard()
                .unwrap()
                .devices(panel)
                .iter()
                .map(DeviceRef::name)
                .collect::<Vec<_>>(),
            [name]
        );
        let series = h.series(device_graph(panel).0);
        assert_eq!(series.len(), 2, "{panel:?}");
        for (label, items) in &series {
            assert!(
                items.len() >= scans as usize - 1,
                "{label}: {}",
                items.len()
            );
            assert!(span(items) >= u64::from(scans - 2) * SECOND, "{label}");
        }
    }

    // A user's own selection takes the pre-fill's place: a client that
    // attaches later is not told the old row.
    let promoted = |h: &Harness| {
        h.session.with_store(|store| {
            store
                .get_node(srui_process_explorer::TABLE)
                .unwrap()
                .promoted_selection()
        })
    };
    h.view
        .select_item(&h.session, b"a-user", Some(h.item(300)))
        .unwrap();
    assert_eq!(promoted(&h), Some(h.item(300)), "the same row");
    h.view.clear_selection(&h.session).unwrap();
    assert_eq!(promoted(&h), None);
}

/// Recording other processes during a pre-fill selects each of them for a
/// moment; the table still tells the first client the process the inspector
/// describes, after the last of them.
#[test]
fn a_prefill_with_recordings_keeps_its_selection_in_the_table() {
    let mut h = Harness::new(vec![measured(0, 2)], steady, true);
    let clock = Arc::clone(&h.clock);
    h.view
        .prefill(
            &h.session,
            &mut h.source,
            &|step| *clock.0.lock().unwrap() += step,
            (20, Duration::from_millis(SECOND)),
            (300, "sda", "eth0"),
            &[(300, 0), (1, 9)],
        )
        .unwrap();
    assert_eq!(h.view.history().unwrap().recordings().len(), 2);
    assert_eq!(h.view.inspector().selected(), Some(h.item(300)));
    assert_eq!(h.view.promoted_selection(), Some(h.item(300)));
}

/// `--prefill-history` is refused with any source but the fake host
/// fixture, and without the dashboard, before anything is opened.
#[test]
fn a_prefill_is_refused_with_any_real_source() {
    use std::process::{Command, Stdio};
    for arguments in [
        vec!["--live-source", "--dashboard", "--prefill-history", "60"],
        vec!["--fake-source", "--dashboard", "--prefill-history", "60"],
        vec!["--fake-host", "--prefill-history", "60"],
        vec!["--prefill-history", "60"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_srtop"))
            .args(["--socket", "/nonexistent/px073g15/srtop.sock"])
            .args(&arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert!(!output.status.success(), "{arguments:?}");
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(
            said.contains("--prefill-history needs --fake-host and --dashboard"),
            "{arguments:?}: {said}"
        );
    }
    // And a window it could never fill is refused too, never clamped.
    let output = Command::new(env!("CARGO_BIN_EXE_srtop"))
        .args(["--socket", "/nonexistent/px073g15/srtop.sock"])
        .args(["--fake-host", "--dashboard", "--prefill-history", "901"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("whole seconds from 1 to 900"));
    // So are recordings it has too few scans for (PX-073-G20).
    let output = Command::new(env!("CARGO_BIN_EXE_srtop"))
        .args([
            "--socket",
            "/nonexistent/px073g20/srtop.sock",
            "--fake-host",
        ])
        .args(["--dashboard", "--process-history", "60"])
        .args(["--prefill-history", "1", "--prefill-recordings", "3"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("needs a longer --prefill-history"));
}
