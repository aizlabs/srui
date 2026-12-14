//! PX-073-G03 acceptance in process: the dashboard's panel configuration,
//! its device series controls and its saved layout (dashboard.md §§4, 7;
//! D1 §§6.2–6.3, 7.4, 12.1, 22.5, 26).
//!
//! * Every panel control (Show/Hide, Move earlier, Move later, Compact or
//!   Expand, Restore default panels) and the device panels' Show series and
//!   Hide series buttons are standard `ACTIVATE` buttons whose clicks travel
//!   the runtime's event path (`Session::process_event`); a control that
//!   would change nothing is published disabled and event validation refuses
//!   a forged click on it.
//! * Each change is one transaction of moves and property sets (and series
//!   added or removed), never a node created or deleted, and keeps the
//!   selection, the filter, the collections and every series of a panel
//!   whose presentation it does not change.
//! * Device series are bounded at eight per panel through the controls; the
//!   ninth is refused in words.
//! * The layout is saved in a saved view (settings version 4): applying it
//!   takes the controls' path, a device is restored only when the same
//!   instance is listed again, a version 3 file opens as the default layout.
//! * The fully expanded layout, reached through the controls, stays within
//!   dashboard.md §7's steady-state bound.
//!
//! Every settings file lives in a fresh temporary directory.

use srui_process_explorer::dashboard::{
    DeviceRef, Panel, Presentation, DEVICE_TABLE_SHORTCUTS, DISK_SERIES, FIRST_MODEL, GRAPHS,
    MAX_EXPANDED_DEVICES, MODELS_PER_GRAPH, NETWORK_SERIES, NODE_COUNT, PANELS, PANELS_HIDDEN,
    PANELS_RESTORE, PANEL_BUTTONS, PANEL_GROUP_1, PANEL_GROUP_2, PANEL_LAYOUT, PANEL_TOGGLE_DISK,
    PANEL_TOGGLE_NETWORK, SPLIT,
};
use srui_process_explorer::disks::{DISKS, DISK_MODEL, DISK_TABLE};
use srui_process_explorer::history::{History, HistoryConfig, Recording, RecordingId};
use srui_process_explorer::network::{NETWORK, NETWORK_MODEL, NETWORK_TABLE};
use srui_process_explorer::panel_layout::{AddRefusal, PanelAction, PanelLayout};
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView};
use srui_process_explorer::saved_views::{lock_saved_views, SavedViews, SharedSavedViews};
use srui_process_explorer::settings::fnv1a64;
use srui_process_explorer::settings_file::SettingsStore;
use srui_process_explorer::source::*;
use srui_process_explorer::{
    install_dashboard, install_inspector, install_saved_views, FILTER_INPUT, MODEL,
    SAVED_VIEW_CREATE, SAVED_VIEW_NAME_INPUT, SAVED_VIEW_SLOTS, TABLE, TREE, TREE_MODEL,
};
use srui_sdk::metrics::Reading;
use srui_sdk::{
    EnumToken, ItemId, ModelId, NodeId, Operation, PropertyRef, SelectionMode, TypeRef, Value,
    Visibility, ACTIVATE, ENABLED, LABEL,
};
use srui_semantic_tree::{EditSeq, Event as DomainEvent, EventValidationError};
use srui_sessiond::{EventOutcome, Session};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SOURCE: &str = "px073g03-fixture";
const CLIENT: &[u8] = b"px073g03-client";
const EPOCH: u64 = 1_800_000_000;
const SECOND: u64 = 1000;

/// A fresh private directory under the system's temporary directory,
/// removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "px073g03-{label}-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self(path)
    }

    fn settings(&self) -> PathBuf {
        self.0.join("srtop").join("settings")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

fn disk(index: u32, read: u64, written: u64) -> DiskDevice {
    DiskDevice {
        counters: DiskCounters {
            major: 8,
            minor: index * 16,
            name: format!("sd{}", char::from(b'a' + index as u8)),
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

/// A measured host at step `n` with `devices` disks and interfaces whose
/// rates vary with `n`.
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

type System = Box<dyn Fn(u64) -> SystemSample + Send>;

/// `init` (1) and `worker` (300), and the host `system` states at each step.
struct Host {
    next: u64,
    system: System,
}

impl ProcessSource for Host {
    fn status_text(&self) -> &str {
        "Read-only · PX-073-G03 fixture"
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let n = self.next;
        self.next += 1;
        ProcessSnapshot {
            source: SourceId(SOURCE.into()),
            sampled_at: SnapshotTime(UNIX_EPOCH + Duration::from_secs(EPOCH + n)),
            records: vec![record(1, "i", "init", 1), record(300, "w", "worker", 25)],
            vanished: 0,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: (self.system)(n),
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

/// One srtop started as `main` starts it with `--dashboard`: the dashboard
/// and its handlers, the inspector, and the saved views when given a store.
struct Explorer {
    session: Arc<Session>,
    view: SharedView,
    saved: Option<SharedSavedViews>,
    source: Host,
    clock: Arc<FakeClock>,
    seq: u64,
}

impl Explorer {
    fn start(
        system: impl Fn(u64) -> SystemSample + Send + 'static,
        store: Option<SettingsStore>,
        history: bool,
    ) -> Self {
        let session = Arc::new(Session::mint());
        let mut source = Host {
            next: 0,
            system: Box::new(system),
        };
        let clock = Arc::new(FakeClock(Mutex::new(Duration::ZERO)));
        let (view, snapshot) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
        if history {
            view.enable_history_with(
                &session,
                History::new(
                    HistoryConfig::default(),
                    Recording::new(
                        RecordingId::new(0x0703),
                        UNIX_EPOCH + Duration::from_secs(EPOCH),
                        Duration::ZERO,
                    ),
                ),
            )
            .unwrap();
        }
        let view: SharedView = Arc::new(Mutex::new(view));
        install_dashboard(&session, &view).unwrap();
        install_inspector(&session, &view, None);
        let saved = store.map(|store| {
            let saved: SharedSavedViews =
                Arc::new(Mutex::new(SavedViews::open(store, &snapshot.source.0)));
            install_saved_views(&session, &view, &saved).unwrap();
            saved
        });
        Self {
            session,
            view,
            saved,
            source,
            clock,
            seq: 0,
        }
    }

    fn refresh_at(&mut self, ms: u64) {
        *self.clock.0.lock().unwrap() = Duration::from_millis(ms);
        lock_view(&self.view)
            .refresh(&self.session, &mut self.source)
            .unwrap();
    }

    fn event(
        &mut self,
        node: NodeId,
        event: TypeRef,
        arguments: Vec<(PropertyRef, Value)>,
    ) -> srui_protocol::Event {
        self.seq += 1;
        DomainEvent::new(
            None,
            self.seq,
            format!("px073g03-event-{}", self.seq),
            self.session.current_revision(),
            node,
            event,
            arguments,
        )
        .with_client_instance_id(CLIENT.to_vec())
        .to_wire()
    }

    fn click(&mut self, node: NodeId) -> EventOutcome {
        let wire = self.event(node, ACTIVATE, Vec::new());
        self.session.process_event(&wire).expect("admitted")
    }

    fn processed(&mut self, node: NodeId) {
        let outcome = self.click(node);
        assert!(
            matches!(outcome, EventOutcome::Processed { .. }),
            "{node:?}: {outcome:?}"
        );
    }

    /// A forged click on a disabled control: refused by event validation,
    /// nothing committed.
    fn refused(&mut self, node: NodeId) {
        let revision = self.session.current_revision();
        let outcome = self.click(node);
        assert!(
            matches!(
                outcome,
                EventOutcome::Rejected {
                    error: EventValidationError::NodeDisabled(_),
                    ..
                }
            ),
            "{node:?}: {outcome:?}"
        );
        assert_eq!(self.session.current_revision(), revision, "{node:?}");
    }

    fn select_item(&mut self, table: NodeId, item: ItemId) {
        let wire = self.event(
            table,
            TypeRef::EVENT_SELECTION_CHANGED,
            vec![(PropertyRef::VALUE, Value::ItemId(item))],
        );
        let outcome = self.session.process_event(&wire).expect("admitted");
        assert!(
            matches!(outcome, EventOutcome::Processed { .. }),
            "{outcome:?}"
        );
    }

    /// The item of the row whose first cell is `name` in `model`.
    fn row(&self, model: ModelId, name: &str) -> ItemId {
        self.session.with_store(|store| {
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
        })
    }

    fn select_disk(&mut self, name: &str) {
        let item = self.row(DISK_MODEL, name);
        self.select_item(DISK_TABLE, item);
    }

    fn select_interface(&mut self, name: &str) {
        let item = self.row(NETWORK_MODEL, name);
        self.select_item(NETWORK_TABLE, item);
    }

    fn select_process(&mut self, pid: u32) {
        let item = self.session.with_store(|store| {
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
        });
        self.select_item(TABLE, item);
    }

    fn layout(&self) -> PanelLayout {
        lock_view(&self.view).panel_layout()
    }

    fn property(&self, node: NodeId, property: PropertyRef) -> Option<Value> {
        self.session.with_store(|store| {
            store
                .get_node(node)
                .and_then(|node| node.get_property(property))
                .cloned()
        })
    }

    fn label(&self, node: NodeId) -> String {
        match self.property(node, LABEL) {
            Some(Value::String(text)) => text,
            other => panic!("no label on {node:?}: {other:?}"),
        }
    }

    fn enabled(&self, node: NodeId) -> bool {
        self.property(node, ENABLED) != Some(Value::Bool(false))
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.session.with_store(|store| {
            store
                .children_of(node)
                .map(<[NodeId]>::to_vec)
                .unwrap_or_default()
        })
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

    /// Every series of `panel`'s graph, as `(series label, items)`.
    fn series(&self, panel: Panel) -> Vec<(String, Vec<(u64, Reading)>)> {
        let first = FIRST_MODEL + panel.index() as u64 * MODELS_PER_GRAPH;
        self.session.with_store(|store| {
            let set = store.get_model(ModelId::new(first)).expect("a series set");
            (0..set.item_count())
                .map(|index| {
                    let item = set.get_item_by_index(index).unwrap();
                    let local = |local: u32| {
                        item.properties
                            .iter()
                            .find(|(property, _)| property.local_id == local)
                            .map(|(_, value)| value.clone())
                    };
                    let Some(Value::String(label)) = local(srui_sdk::metrics::props::SERIES_LABEL)
                    else {
                        panic!("a series label");
                    };
                    let Some(Value::UnsignedInt(slot)) =
                        local(srui_sdk::metrics::props::SAMPLES_MODEL)
                    else {
                        panic!("a slot");
                    };
                    let model = store.get_model(ModelId::new(slot)).unwrap();
                    let items = (0..model.item_count())
                        .map(|index| {
                            let item = model.get_item_by_index(index).unwrap();
                            let reading = match item.value {
                                Value::Float64(value) => Reading::Sample(value),
                                Value::UnsignedInt(code) => Reading::Gap(
                                    srui_sdk::metrics::GapReason::from_code(code).unwrap(),
                                ),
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

    fn series_labels(&self, panel: Panel) -> Vec<String> {
        self.series(panel)
            .into_iter()
            .map(|(label, _)| label)
            .collect()
    }

    fn type_view_name(&mut self, text: &str) {
        self.seq += 1;
        let wire = DomainEvent::text_edit(
            self.seq,
            format!("px073g03-edit-{}", self.seq),
            self.session.current_revision(),
            SAVED_VIEW_NAME_INPUT.get(),
            text,
            EditSeq::new(self.seq).unwrap(),
        )
        .with_client_instance_id(CLIENT.to_vec())
        .to_wire();
        assert!(matches!(
            self.session.process_event(&wire).expect("admitted"),
            EventOutcome::Processed { .. }
        ));
    }

    fn views_status(&self) -> String {
        lock_saved_views(self.saved.as_ref().expect("saved views")).status()
    }
}

fn button(action: PanelAction) -> NodeId {
    PANEL_BUTTONS
        .iter()
        .find(|(_, held)| *held == action)
        .map(|(node, _)| *node)
        .unwrap_or_else(|| panic!("a button for {action:?}"))
}

fn columns(panels: &[Panel]) -> Vec<NodeId> {
    panels.iter().map(|panel| panel.ids().column).collect()
}

/// The structure, labels and enablement `layout` calls for, as published.
fn assert_published(e: &Explorer, layout: &PanelLayout) {
    let [first, second] = layout.groups();
    assert_eq!(e.children(PANEL_GROUP_1), columns(&first));
    assert_eq!(e.children(PANEL_GROUP_2), columns(&second));
    assert_eq!(e.children(PANELS_HIDDEN), columns(&layout.hidden()));
    assert_eq!(
        e.children(PANEL_LAYOUT)[..4],
        layout.order().map(|panel| panel.controls().row)
    );
    assert_eq!(e.children(PANEL_LAYOUT)[4], PANELS_RESTORE);
    for (node, action) in PANEL_BUTTONS {
        assert_eq!(e.label(node), action.label(layout), "{action:?}");
        assert_eq!(e.enabled(node), action.enabled(layout), "{action:?}");
    }
    for panel in Panel::ALL {
        assert_eq!(
            e.property(panel.ids().body, PropertyRef::VISIBILITY),
            Some(Value::from(EnumToken::from(
                match layout.presentation(panel) {
                    Presentation::Expanded => Visibility::Visible,
                    Presentation::Compact => Visibility::Collapsed,
                }
            ))),
            "{panel:?}"
        );
    }
    for (group, panels) in [(PANEL_GROUP_1, &first), (PANEL_GROUP_2, &second)] {
        let collapsed = Some(Value::from(EnumToken::from(Visibility::Collapsed)));
        assert_eq!(
            e.property(group, PropertyRef::VISIBILITY) == collapsed,
            panels.is_empty(),
            "{group:?}"
        );
    }
}

/// The published layout description says what is shown (verification
/// round 1, B1): it is the dashboard's [`description`], every device key of
/// the shown layout is a device whose two series the graph holds, and with
/// nothing waiting it is exactly the shown layout's words.
fn assert_described(e: &Explorer) {
    let (description, shown, waiting) = {
        let view = lock_view(&e.view);
        let dashboard = view.dashboard().unwrap();
        (
            dashboard.description(),
            dashboard.shown_layout(),
            dashboard.pending_devices(Panel::Disk).len()
                + dashboard.pending_devices(Panel::Network).len(),
        )
    };
    assert_eq!(
        e.property(PANEL_LAYOUT, PropertyRef::ACCESSIBLE_DESCRIPTION),
        Some(Value::String(description.clone())),
        "the published description is the shown layout's"
    );
    for panel in [Panel::Disk, Panel::Network] {
        let series = e.series(panel).len();
        let devices = if series == 0 { 0 } else { (series - 2) / 2 };
        assert_eq!(
            shown.devices(panel).len(),
            devices,
            "{panel:?}: {description}"
        );
    }
    // The whole text, in every case: the shown layout's words, then the
    // waiting count (verification round 2, W1).
    if waiting == 0 {
        assert_eq!(description, shown.describe());
    } else {
        assert_eq!(
            description,
            format!(
                "{}; {waiting} device series wait for their device to be listed",
                shown.describe()
            )
        );
    }
}

fn is_dashboard_node(id: NodeId) -> bool {
    (SPLIT.get()..SPLIT.get() + NODE_COUNT as u64).contains(&id.get())
}

fn is_dashboard_model(id: ModelId) -> bool {
    (FIRST_MODEL..FIRST_MODEL + GRAPHS * MODELS_PER_GRAPH).contains(&id.get())
}

/// The controls are standard buttons in panel order, beside PX-073-G01's
/// presentation buttons; the device tables take a single selection and a
/// focus shortcut; a control whose action would change nothing is disabled,
/// and a forged click on it is refused by event validation.
#[test]
fn the_layout_controls_are_standard_buttons_disabled_where_they_would_change_nothing() {
    let mut e = Explorer::start(|n| host(n, 2), None, false);
    e.refresh_at(SECOND);
    let layout = PanelLayout::default();
    assert_eq!(e.layout(), layout);
    assert_eq!(
        e.children(PANELS)[4..],
        [
            PANEL_LAYOUT,
            PANEL_GROUP_1,
            PANEL_GROUP_2,
            PANELS_HIDDEN,
            DISKS,
            NETWORK
        ]
    );
    assert_eq!(
        e.property(PANELS_HIDDEN, PropertyRef::VISIBILITY),
        Some(Value::from(EnumToken::from(Visibility::Collapsed)))
    );
    for panel in Panel::ALL {
        let controls = panel.controls();
        assert_eq!(
            e.children(controls.row),
            [controls.visibility, controls.earlier, controls.later]
        );
        assert_eq!(
            e.label(controls.row),
            format!("{} panel layout", panel.name())
        );
    }
    for (node, action) in PANEL_BUTTONS {
        e.session.with_store(|store| {
            let node = store.get_node(node).unwrap();
            assert_eq!(node.node_type, TypeRef::BUTTON, "{action:?}");
            assert!(
                matches!(
                    node.get_property(PropertyRef::ACCESSIBLE_DESCRIPTION),
                    Some(Value::String(text)) if text.ends_with("Changes nothing on the host.")
                ),
                "{action:?}"
            );
        });
    }
    assert_published(&e, &layout);
    assert_eq!(e.label(PANELS_RESTORE), "Restore default panels");
    assert_eq!(
        e.label(button(PanelAction::Visibility(Panel::Disk))),
        "Hide Disk panel"
    );
    // The device buttons sit in their panels' bodies, above the graphs, and
    // say why they cannot act yet.
    for (panel, node, label) in [
        (
            Panel::Disk,
            DISK_SERIES,
            "Expand the Disk panel to show a disk's own series",
        ),
        (
            Panel::Network,
            NETWORK_SERIES,
            "Expand the Network panel to show an interface's own series",
        ),
    ] {
        assert_eq!(
            e.children(panel.ids().body),
            [node, panel.ids().graph],
            "{panel:?}"
        );
        assert_eq!(e.label(node), label);
        assert!(!e.enabled(node));
    }
    for (table, shortcut) in DEVICE_TABLE_SHORTCUTS {
        assert_eq!(
            e.property(table, PropertyRef::SELECTION_MODE),
            Some(Value::from(EnumToken::from(SelectionMode::Single)))
        );
        assert_eq!(
            e.property(table, PropertyRef::SHORTCUT),
            Some(Value::String(shortcut.into()))
        );
    }
    // Forged clicks on every control that would change nothing.
    for node in [
        button(PanelAction::Earlier(Panel::Cpu)),
        button(PanelAction::Later(Panel::Network)),
        PANELS_RESTORE,
        DISK_SERIES,
        NETWORK_SERIES,
    ] {
        e.refused(node);
    }
    // The client may select a device row while the panel is compact: the
    // button stays disabled and says why.
    e.select_disk("sda");
    assert_eq!(
        e.label(DISK_SERIES),
        "Expand the Disk panel to show a disk's own series"
    );
    e.refused(DISK_SERIES);
}

/// Without `--dashboard` srtop publishes none of this: no layout control, no
/// selection mode or shortcut on the device tables (the R1 shell).
#[test]
fn without_the_dashboard_the_shell_is_unchanged() {
    let session = Session::mint();
    let mut source = Host {
        next: 0,
        system: Box::new(|n| host(n, 2)),
    };
    ProcessView::start(&session, &mut source).unwrap();
    session.with_store(|store| {
        for node in [PANEL_LAYOUT, PANELS_HIDDEN, DISK_SERIES, NETWORK_SERIES] {
            assert!(store.get_node(node).is_none(), "{node:?}");
        }
        for (table, _) in DEVICE_TABLE_SHORTCUTS {
            let table = store.get_node(table).unwrap();
            assert_eq!(table.get_property(PropertyRef::SHORTCUT), None);
            assert_eq!(table.get_property(PropertyRef::SELECTION_MODE), None);
        }
    });
}

/// Every control through the event path: one transaction per change, of
/// moves and property sets and the series a presentation change adds or
/// removes, never a node created or deleted; the inspector's selection, the
/// filter, the process collections and every series of a panel whose
/// presentation the change keeps are untouched. A control at its bound is
/// disabled and its forged click refused.
#[test]
fn every_layout_change_is_one_transaction_that_keeps_the_selection_filter_and_series() {
    let mut e = Explorer::start(|n| host(n, 3), None, false);
    e.refresh_at(SECOND);
    e.select_process(300);
    lock_view(&e.view).set_filter(&e.session, "worker").unwrap();
    e.processed(PANEL_TOGGLE_DISK);
    e.processed(PANEL_TOGGLE_NETWORK);
    e.refresh_at(2 * SECOND);
    e.select_disk("sdb");
    e.processed(DISK_SERIES);
    e.select_interface("eth1");
    e.processed(NETWORK_SERIES);
    for second in 3..=5 {
        e.refresh_at(second * SECOND);
    }
    let nodes = e.session.node_count();
    let inspector = lock_view(&e.view).inspector_view().process.clone();
    assert!(!inspector.is_empty());
    use Panel::{Cpu, Disk, Memory, Network};
    use PanelAction::{Earlier, Later, Presentation, RestoreDefaults};
    let shown = PanelAction::Visibility;
    let script = [
        Later(Cpu),
        shown(Memory),
        Earlier(Disk),
        Earlier(Disk),
        Later(Network),
        shown(Network),
        Earlier(Network),
        Later(Network),
        Presentation(Network),
        shown(Disk),
        shown(Cpu),
        Earlier(Cpu),
        shown(Memory),
        shown(Network),
        shown(Disk),
        shown(Cpu),
        Presentation(Cpu),
        Presentation(Cpu),
        Later(Memory),
        RestoreDefaults,
        RestoreDefaults,
    ];
    let mut refused = 0;
    for (step, action) in script.into_iter().enumerate() {
        let before = e.layout();
        let expected = action.apply(&before);
        let series: Vec<_> = Panel::ALL.iter().map(|panel| e.series(*panel)).collect();
        // The containers the panels and their control rows live in, as held
        // before the change: every move of the change is replayed on them.
        let mut held: Vec<(NodeId, Vec<NodeId>)> =
            [PANEL_GROUP_1, PANEL_GROUP_2, PANELS_HIDDEN, PANEL_LAYOUT]
                .into_iter()
                .map(|container| (container, e.children(container)))
                .collect();
        let revision = e.session.current_revision();
        if expected == before {
            e.refused(button(action));
            refused += 1;
            continue;
        }
        e.processed(button(action));
        assert_eq!(
            e.session.current_revision(),
            revision + 1,
            "step {step} {action:?}: one transaction"
        );
        assert_eq!(e.layout(), expected, "step {step} {action:?}");
        assert_published(&e, &expected);
        assert_described(&e);
        // A node already where it belongs is never moved (W1): replayed in
        // order, every move changes its node's parent or its index there.
        for op in e.operations_since(revision) {
            let Operation::MoveNode {
                id,
                new_parent_id,
                new_child_index,
            } = op
            else {
                continue;
            };
            let parent = new_parent_id.expect("a panel moves under a container");
            let before = held
                .iter()
                .find_map(|(container, children)| {
                    children
                        .iter()
                        .position(|child| *child == id)
                        .map(|index| (*container, index))
                })
                .expect("a moved node is in a container");
            for (_, children) in &mut held {
                children.retain(|child| *child != id);
            }
            let children = &mut held
                .iter_mut()
                .find(|(container, _)| *container == parent)
                .expect("a known container")
                .1;
            let index = new_child_index
                .unwrap_or(children.len())
                .min(children.len());
            children.insert(index, id);
            assert_ne!(
                before,
                (parent, index),
                "step {step} {action:?}: {id:?} was moved where it already was"
            );
        }
        for (container, children) in &held {
            assert_eq!(&e.children(*container), children, "step {step}: the replay");
        }
        if step == 0 {
            // Move CPU panel later from the default: one move in the first
            // group and one among the control rows, nothing else.
            let moves = e
                .operations_since(revision)
                .into_iter()
                .filter(|op| matches!(op, Operation::MoveNode { .. }))
                .count();
            assert_eq!(moves, 2, "step 0: only the panels whose position changes");
        }
        for op in e.operations_since(revision) {
            match &op {
                Operation::CreateNode { .. } | Operation::DeleteNode { .. } => {
                    panic!("step {step} {action:?}: no node created or deleted: {op:?}")
                }
                Operation::MoveNode { id, .. } => assert!(
                    Panel::ALL
                        .iter()
                        .any(|panel| *id == panel.ids().column || *id == panel.controls().row),
                    "step {step}: only panels and their control rows move: {op:?}"
                ),
                Operation::SetProperty { id, .. } | Operation::ClearProperty { id, .. } => {
                    assert!(
                        is_dashboard_node(*id),
                        "step {step}: only the dashboard's nodes change: {op:?}"
                    );
                }
                _ => {}
            }
            if let Some(model) = op.model_id() {
                assert!(
                    model != MODEL && model != TREE_MODEL && is_dashboard_model(model),
                    "step {step}: only the dashboard's graphs change: {op:?}"
                );
            }
            assert!(
                !matches!(&op, Operation::SetProperty { id, .. } if *id == TABLE || *id == TREE || *id == FILTER_INPUT),
                "{op:?}"
            );
        }
        for (panel, held) in Panel::ALL.iter().zip(&series) {
            if before.presentation(*panel) == expected.presentation(*panel) {
                assert_eq!(
                    &e.series(*panel),
                    held,
                    "step {step} {action:?}: {panel:?}'s series are kept"
                );
            }
        }
        assert_eq!(e.session.node_count(), nodes, "step {step}");
        assert_eq!(lock_view(&e.view).inspector_view().process, inspector);
        assert_eq!(lock_view(&e.view).committed_filter().raw(), "worker");
        // The panels go on sampling after each change.
        e.refresh_at((6 + step as u64) * SECOND);
        assert_published(&e, &e.layout());
        assert_described(&e);
    }
    assert!(refused >= 5, "controls at their bounds were exercised");
    // Restore default panels dropped the device series with the expansion.
    assert_eq!(e.layout(), PanelLayout::default());
    assert!(e.series(Disk).is_empty() && e.series(Network).is_empty());
}

/// Device series through the controls: the device selected in a table, at
/// most eight per panel; the ninth is refused in words, and its forged click
/// by event validation. A row that leaves deselects; a row of the other
/// table is no selection.
#[test]
fn device_series_through_the_controls_are_bounded_and_the_ninth_is_refused_in_words() {
    let mut e = Explorer::start(|n| host(n, 10), None, false);
    e.refresh_at(SECOND);
    e.processed(PANEL_TOGGLE_DISK);
    assert_eq!(
        e.label(DISK_SERIES),
        "Select a disk in Block devices to show its own series"
    );
    e.refused(DISK_SERIES);
    let names: Vec<String> = (0..10)
        .map(|index| format!("sd{}", char::from(b'a' + index as u8)))
        .collect();
    for (index, name) in names.iter().take(MAX_EXPANDED_DEVICES).enumerate() {
        e.select_disk(name);
        assert_eq!(e.label(DISK_SERIES), format!("Show series of disk {name}"));
        let revision = e.session.current_revision();
        e.processed(DISK_SERIES);
        assert_eq!(e.session.current_revision(), revision + 1, "{name}");
        assert_eq!(e.label(DISK_SERIES), format!("Hide series of disk {name}"));
        assert_eq!(e.series(Panel::Disk).len(), 2 + 2 * (index + 1));
        assert_described(&e);
    }
    // The ninth: refused in words, disabled, its forged click refused, and
    // the layout refuses it too.
    e.select_disk(&names[8]);
    assert_eq!(
        e.label(DISK_SERIES),
        "Series of sdi not shown: 8 disks already show theirs; hide one first"
    );
    assert!(!e.enabled(DISK_SERIES));
    e.refused(DISK_SERIES);
    assert_eq!(
        e.layout().with_device(Panel::Disk, "disk:8:128:9"),
        Err(AddRefusal::Limit)
    );
    assert_eq!(e.series(Panel::Disk).len(), 18);
    // Hiding one frees a place.
    e.select_disk("sdc");
    e.processed(DISK_SERIES);
    assert_eq!(e.series(Panel::Disk).len(), 16);
    assert!(!e
        .series_labels(Panel::Disk)
        .contains(&"read sdc".to_string()));
    e.select_disk(&names[8]);
    assert!(e.enabled(DISK_SERIES));
    e.processed(DISK_SERIES);
    assert_eq!(e.series(Panel::Disk).len(), 18);
    e.refresh_at(2 * SECOND);
    let read_sdi = e
        .series(Panel::Disk)
        .into_iter()
        .find(|(label, _)| label == "read sdi")
        .unwrap();
    assert_eq!(read_sdi.1.len(), 1, "sdi is read from the next sample");
    // An item the disk table does not hold is no selection.
    e.select_item(DISK_TABLE, ItemId::new(9_999));
    assert_eq!(
        e.label(DISK_SERIES),
        "Select a disk in Block devices to show its own series"
    );
    // Compacting drops every device; a hidden panel says so.
    e.processed(PANEL_TOGGLE_DISK);
    assert!(e.layout().devices(Panel::Disk).is_empty());
    assert!(e.series(Panel::Disk).is_empty());
    e.processed(button(PanelAction::Visibility(Panel::Disk)));
    assert_eq!(
        e.label(DISK_SERIES),
        "Show the Disk panel to show a disk's own series"
    );
    e.refused(DISK_SERIES);
}

/// An interface known by name only has no identity to bind a series to;
/// the button says so. A selected row that leaves selects nothing.
#[test]
fn an_interface_without_a_stable_identity_is_refused_in_words() {
    let mut e = Explorer::start(
        |n| {
            let mut system = host(n, 2);
            if let Ok(network) = &mut system.network {
                network.interfaces[0].topology = Err(InterfaceGap::NotProvided);
                if n >= 2 {
                    network.interfaces.pop();
                }
            }
            system
        },
        None,
        false,
    );
    e.refresh_at(SECOND);
    e.processed(PANEL_TOGGLE_NETWORK);
    e.select_interface("eth0");
    assert_eq!(
        e.label(NETWORK_SERIES),
        "Interface eth0 has no stable identity: its series cannot be shown"
    );
    e.refused(NETWORK_SERIES);
    e.select_interface("eth1");
    assert_eq!(e.label(NETWORK_SERIES), "Show series of interface eth1");
    e.refresh_at(2 * SECOND);
    assert_eq!(
        e.label(NETWORK_SERIES),
        "Select an interface in Network interfaces to show its own series",
        "the selected row left"
    );
}

/// The layout is saved in a saved view (settings version 4) and applied
/// through the controls' path; after a restart a device is restored only
/// when the same instance is listed again: a disk recreated under a new
/// sequence number is gone, a renamed interface is the same one, and a
/// device whose listing failed waits for the next sample.
#[test]
fn a_saved_layout_survives_a_restart_and_restores_only_the_same_device_instances() {
    let dir = TempDir::new("layout");
    let store = SettingsStore::new(dir.settings());
    let mut e = Explorer::start(|n| host(n, 3), Some(store.clone()), false);
    e.refresh_at(SECOND);
    for action in [
        PanelAction::Later(Panel::Cpu),
        PanelAction::Visibility(Panel::Memory),
        PanelAction::Presentation(Panel::Disk),
        PanelAction::Presentation(Panel::Network),
    ] {
        e.processed(button(action));
    }
    e.select_disk("sda");
    e.processed(DISK_SERIES);
    e.select_disk("sdb");
    e.processed(DISK_SERIES);
    e.select_interface("eth1");
    e.processed(NETWORK_SERIES);
    let saved = e.layout();
    assert_eq!(saved.devices(Panel::Disk), ["disk:8:0:1", "disk:8:16:2"]);
    assert_eq!(saved.devices(Panel::Network), ["net:if3:101"]);
    e.type_view_name("Layout");
    e.processed(SAVED_VIEW_CREATE);
    let text = std::fs::read_to_string(store.path()).unwrap();
    assert!(text.starts_with("srtop-settings 4\n"), "{text}");
    assert!(
        text.contains(
            "\npanels memory:expanded:hidden,cpu:expanded:shown,disk:expanded:shown,\
             network:expanded:shown\ndisk-series disk:8:0:1,disk:8:16:2\n\
             network-series net:if3:101\nend-view -\n"
        ),
        "{text}"
    );
    // Nothing about geometry, the divider, colours or the theme.
    for absent in [
        "width", "height", "divider", "position", "colo", "theme", "size",
    ] {
        assert!(!text.contains(absent), "{absent}: {text}");
    }

    // The default view, then the saved one: each panel layout is one
    // transaction through the controls' path.
    for (slot, expected) in [(0, PanelLayout::default()), (1, saved.clone())] {
        let revision = e.session.current_revision();
        e.processed(SAVED_VIEW_SLOTS[slot]);
        assert_eq!(e.layout(), expected, "slot {slot}");
        assert_published(&e, &expected);
        let layouts = e
            .session
            .collect_replayed_transactions(revision)
            .unwrap()
            .into_iter()
            .filter(|transaction| {
                transaction.operations.iter().any(|op| {
                    matches!(
                        Operation::try_from(op.clone()).unwrap(),
                        Operation::MoveNode { .. }
                    )
                })
            })
            .count();
        assert_eq!(layouts, 1, "slot {slot}: one layout transaction");
    }
    // Applying the view already shown changes no panel, and the layout path
    // commits nothing for the layout it already shows.
    let revision = e.session.current_revision();
    e.processed(SAVED_VIEW_SLOTS[1]);
    assert!(e
        .operations_since(revision)
        .iter()
        .all(|op| !matches!(op, Operation::MoveNode { .. })));
    let revision = e.session.current_revision();
    assert!(!lock_view(&e.view)
        .set_panel_layout(&e.session, saved.clone())
        .unwrap());
    assert_eq!(e.session.current_revision(), revision);
    drop(e);

    // Restart: sda is the same instance, sdb was recreated (another
    // sequence number: another device), eth1 was renamed lan1 (the same
    // index and instance: the same interface).
    let changed = |n: u64| {
        let mut system = host(n, 3);
        if let Ok(disks) = &mut system.disks {
            if let Ok(topology) = &mut disks.devices[1].topology {
                topology.diskseq = Some(77);
            }
        }
        if let Ok(network) = &mut system.network {
            network.interfaces[1].counters.name = "lan1".into();
        }
        system
    };
    let mut e = Explorer::start(changed, Some(store.clone()), false);
    let restored = e.layout();
    assert_eq!(restored.devices(Panel::Disk), ["disk:8:0:1"], "sdb is gone");
    assert_eq!(restored.devices(Panel::Network), ["net:if3:101"]);
    assert_eq!(restored.order(), saved.order());
    assert!(!restored.is_shown(Panel::Memory));
    e.refresh_at(SECOND);
    let disks = e.series_labels(Panel::Disk);
    assert_eq!(disks[2..], ["read sda", "write sda"], "{disks:?}");
    let network = e.series_labels(Panel::Network);
    assert_eq!(network[2..], ["rx lan1", "tx lan1"], "{network:?}");
    drop(e);

    // Restart while the disk listing fails: the disks wait for a sample that
    // lists them; sda is shown then, sdb (now another instance) never.
    let failing = move |n: u64| {
        let mut system = changed(n);
        if n == 0 {
            system.disks = Err(FigureGap::Unread(MissingReason::Denied).into());
        }
        system
    };
    // Compacting the panel forgets the devices it waits for: a later sample
    // that lists them shows nothing.
    let mut compacted = Explorer::start(failing, Some(store.clone()), false);
    assert_eq!(
        compacted.layout().devices(Panel::Disk),
        ["disk:8:0:1", "disk:8:16:2"]
    );
    compacted.processed(PANEL_TOGGLE_DISK);
    assert!(compacted.layout().devices(Panel::Disk).is_empty());
    compacted.refresh_at(SECOND);
    assert!(compacted.series(Panel::Disk).is_empty());
    assert!(compacted.layout().devices(Panel::Disk).is_empty());
    drop(compacted);
    let mut e = Explorer::start(failing, Some(store), false);
    let waiting = lock_view(&e.view)
        .dashboard()
        .unwrap()
        .pending_devices(Panel::Disk)
        .to_vec();
    assert_eq!(waiting, ["disk:8:0:1", "disk:8:16:2"]);
    assert_eq!(e.series(Panel::Disk).len(), 2, "only the aggregates yet");
    // The description says the disks wait, never that they are shown.
    assert_described(&e);
    assert!(e.label(PANEL_LAYOUT).eq("Panel layout"));
    e.refresh_at(SECOND);
    assert_eq!(e.series_labels(Panel::Disk)[2..], ["read sda", "write sda"]);
    assert_eq!(e.layout().devices(Panel::Disk), ["disk:8:0:1"]);
    assert_described(&e);
    assert_published(&e, &e.layout());
    assert!(lock_view(&e.view)
        .dashboard()
        .unwrap()
        .pending_devices(Panel::Disk)
        .is_empty());
    // The saved view still names the recreated sdb: applying it again
    // changes no dashboard node and no series.
    let revision = e.session.current_revision();
    e.processed(SAVED_VIEW_SLOTS[1]);
    for op in e.operations_since(revision) {
        match &op {
            Operation::MoveNode { .. } => panic!("{op:?}"),
            Operation::SetProperty { id, .. } => {
                assert!(!is_dashboard_node(*id), "a dashboard node changed: {op:?}")
            }
            _ => assert!(
                op.model_id().is_none_or(|model| !is_dashboard_model(model)),
                "{op:?}"
            ),
        }
    }
    assert_described(&e);
}

/// Verification round 1, B1: the layout description and the no-op check
/// follow the devices shown, not the ones requested. A request naming a
/// gone device shows the rest and says so, and applying it again commits
/// nothing; a device a complete listing drops is no longer described.
#[test]
fn the_description_and_the_no_op_follow_the_devices_shown() {
    let mut e = Explorer::start(
        |n| {
            let mut system = host(n, 3);
            if n >= 3 {
                if let Ok(disks) = &mut system.disks {
                    disks.devices.remove(1);
                }
            }
            system
        },
        None,
        false,
    );
    e.refresh_at(SECOND);
    e.processed(PANEL_TOGGLE_DISK);
    assert_described(&e);
    let request = e
        .layout()
        .with_device(Panel::Disk, "disk:8:0:1")
        .and_then(|layout| layout.with_device(Panel::Disk, "disk:8:999:42"))
        .unwrap();
    let revision = e.session.current_revision();
    assert!(lock_view(&e.view)
        .set_panel_layout(&e.session, request.clone())
        .unwrap());
    assert_eq!(e.session.current_revision(), revision + 1);
    assert_eq!(e.layout().devices(Panel::Disk), ["disk:8:0:1"]);
    assert_eq!(e.series_labels(Panel::Disk)[2..], ["read sda", "write sda"]);
    assert!(
        e.layout()
            .describe()
            .contains("Disk (expanded, 1 device series)"),
        "{}",
        e.layout().describe()
    );
    assert_described(&e);
    // The same request again, three times: the layout it leads to is the one
    // held, so nothing is committed.
    for _ in 0..3 {
        assert!(!lock_view(&e.view)
            .set_panel_layout(&e.session, request.clone())
            .unwrap());
    }
    assert_eq!(e.session.current_revision(), revision + 1);
    // sdb shown through its button, then dropped from a complete listing:
    // its series leave and the description follows in that sample.
    e.select_disk("sdb");
    e.processed(DISK_SERIES);
    assert!(e.layout().describe().contains("2 device series"));
    assert_described(&e);
    e.refresh_at(2 * SECOND);
    assert_described(&e);
    let revision = e.session.current_revision();
    e.refresh_at(3 * SECOND);
    assert_eq!(e.layout().devices(Panel::Disk), ["disk:8:0:1"]);
    assert_eq!(e.series(Panel::Disk).len(), 4);
    assert_described(&e);
    assert_published(&e, &e.layout());
    assert!(
        e.operations_since(revision).iter().any(|op| matches!(
            op,
            Operation::SetProperty { id, property, .. }
                if *id == PANEL_LAYOUT && *property == PropertyRef::ACCESSIBLE_DESCRIPTION
        )),
        "the description follows in the sample's transactions"
    );
}

/// A version 3 settings file (PX-070) opens with the default panel layout,
/// says it was upgraded, and the next save writes version 4, which reads
/// back to the same layout; the version 3 file is kept as the backup.
#[test]
fn a_version_3_settings_file_opens_as_the_default_layout_and_round_trips_as_version_4() {
    let dir = TempDir::new("v3");
    let store = SettingsStore::new(dir.settings());
    std::fs::create_dir_all(dir.settings().parent().unwrap()).unwrap();
    let body = format!(
        "srtop-settings 3\napp srtop\nsource {SOURCE}\nactive 0\nview Old\n\
         columns process.pid,process.name\nsort none\nfilter -\nowner all\ntree off\n\
         user-threads off\nkernel-threads on\nmeters on\nmeter-group system.cpu_busy:bar\n\
         meter-group -\nend-view -\n"
    );
    let v3 = format!("{body}checksum {:016x}\n", fnv1a64(body.as_bytes()));
    std::fs::write(store.path(), &v3).unwrap();
    let mut e = Explorer::start(|n| host(n, 2), Some(store.clone()), false);
    assert_eq!(e.layout(), PanelLayout::default());
    assert!(
        e.views_status().contains("version 3"),
        "{}",
        e.views_status()
    );
    e.processed(button(PanelAction::Later(Panel::Memory)));
    e.processed(PANEL_TOGGLE_NETWORK);
    e.refresh_at(SECOND);
    e.select_interface("eth0");
    e.processed(NETWORK_SERIES);
    let layout = e.layout();
    e.type_view_name("New");
    e.processed(SAVED_VIEW_CREATE);
    assert!(std::fs::read_to_string(store.path())
        .unwrap()
        .starts_with("srtop-settings 4\n"));
    assert_eq!(std::fs::read_to_string(store.backup_path()).unwrap(), v3);
    drop(e);
    let e = Explorer::start(|n| host(n, 2), Some(store), false);
    assert_eq!(e.layout(), layout);
    assert_published(&e, &layout);
    assert_eq!(e.series_labels(Panel::Network)[2..], ["rx eth0", "tx eth0"]);
}

fn traffic_since(session: &Session, revision: u64) -> (usize, usize) {
    let mut dashboard = (0, 0);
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
    }
    dashboard
}

/// dashboard.md §7: the steady-state payload of the dashboard's own
/// per-sample transaction (decision A12) at the 1 s default, every panel
/// expanded and eight disks and eight interfaces showing series, here
/// reached through the controls: the presentation buttons, a selection in
/// each device table and the Show series buttons.
#[test]
fn the_fully_expanded_layout_reached_through_the_controls_stays_within_the_bound() {
    const BOUND: usize = 8 * 1024;
    let mut e = Explorer::start(|n| host(n, 10), None, true);
    e.refresh_at(SECOND);
    e.select_process(300);
    e.processed(PANEL_TOGGLE_DISK);
    e.processed(PANEL_TOGGLE_NETWORK);
    for index in 0..MAX_EXPANDED_DEVICES as u32 {
        e.select_disk(&format!("sd{}", char::from(b'a' + index as u8)));
        e.processed(DISK_SERIES);
        e.select_interface(&format!("eth{index}"));
        e.processed(NETWORK_SERIES);
    }
    let dashboard_series: usize = Panel::ALL.iter().map(|panel| e.series(*panel).len()).sum();
    assert_eq!(dashboard_series, 1 + 2 + 18 + 18, "39 host series");
    // Past the 900-sample retention, so every append also evicts.
    let warm = 905;
    for second in 2..=warm {
        e.refresh_at(second * SECOND);
    }
    let measured = 30;
    let revision = e.session.current_revision();
    for second in warm + 1..=warm + measured {
        e.refresh_at(second * SECOND);
    }
    let (bytes, transactions) = traffic_since(&e.session, revision);
    assert_eq!(
        transactions, measured as usize,
        "one dashboard transaction per sample"
    );
    let per_second = bytes / measured as usize;
    println!(
        "PX-073-G03 steady-state traffic, fully expanded through the controls (39 host series \
         + drill-down 2), 1 s, over {measured} samples: dashboard={per_second} B/s, \
         bound={BOUND} B/s"
    );
    assert!(per_second <= BOUND, "{per_second}");
    assert!(lock_view(&e.view)
        .dashboard()
        .unwrap()
        .devices(Panel::Network)
        .iter()
        .all(|device| matches!(device, DeviceRef::Interface(_))));
}

/// The disk `index` of [`host`] as a device the server API takes.
fn disk_ref(index: u32) -> DeviceRef {
    DeviceRef::Disk(srui_process_explorer::disks::DeviceKey {
        name: format!("sd{}", char::from(b'a' + index as u8)),
        major: 8,
        minor: index * 16,
        diskseq: Some(u64::from(index) + 1),
    })
}

/// Verification round 2, W2a: the bound counts the devices that wait. Six
/// disks shown and two waiting (an incomplete listing does not hold them)
/// leave no room: the server API, the layout and the button all refuse a
/// seventh listed disk, and the button says how many wait.
#[test]
fn the_bound_counts_waiting_devices_on_every_path() {
    let mut e = Explorer::start(
        |n| {
            let mut system = host(n, 10);
            if let Ok(disks) = &mut system.disks {
                // sda..sdg listed, the rest left out of a truncated read.
                disks.devices.truncate(7);
                disks.truncated = true;
            }
            system
        },
        None,
        false,
    );
    e.refresh_at(SECOND);
    e.processed(PANEL_TOGGLE_DISK);
    let keys =
        [0, 1, 2, 3, 4, 5, 7, 8].map(|index: u32| format!("disk:8:{}:{}", index * 16, index + 1));
    let request = keys
        .iter()
        .try_fold(e.layout(), |layout, key| {
            layout.with_device(Panel::Disk, key)
        })
        .unwrap();
    assert!(lock_view(&e.view)
        .set_panel_layout(&e.session, request)
        .unwrap());
    let waiting = lock_view(&e.view)
        .dashboard()
        .unwrap()
        .pending_devices(Panel::Disk)
        .to_vec();
    assert_eq!(waiting, ["disk:8:112:8", "disk:8:128:9"]);
    assert_eq!(e.series(Panel::Disk).len(), 2 + 2 * 6, "six shown");
    assert_described(&e);
    let revision = e.session.current_revision();
    assert_eq!(
        lock_view(&e.view)
            .show_device_series(&e.session, disk_ref(6))
            .unwrap(),
        Err(srui_process_explorer::dashboard::DeviceRefusal::Limit),
        "the server API counts the waiting devices"
    );
    assert_eq!(
        e.session.current_revision(),
        revision,
        "a refusal commits nothing"
    );
    assert_eq!(
        e.layout().with_device(Panel::Disk, "disk:8:96:7"),
        Err(AddRefusal::Limit)
    );
    e.select_disk("sdg");
    assert_eq!(
        e.label(DISK_SERIES),
        "Series of sdg not shown: 8 disks already show theirs or wait to be listed \
         (2 waiting); hide one or compact the panel first"
    );
    e.refused(DISK_SERIES);
    assert_eq!(e.series(Panel::Disk).len(), 2 + 2 * 6);
}

/// Verification round 2, W2b: a waiting device waits until the same
/// instance is listed, through repeated failed listings and an incomplete
/// one that does not hold it, and is shown at the first that does.
#[test]
fn a_waiting_device_survives_failed_and_incomplete_listings() {
    let mut e = Explorer::start(
        |n| {
            let mut system = host(n, 3);
            match n {
                1 | 2 => system.disks = Err(FigureGap::Unread(MissingReason::Denied).into()),
                3 => {
                    if let Ok(disks) = &mut system.disks {
                        disks.devices.remove(1);
                        disks.not_read = 1;
                    }
                }
                _ => {}
            }
            system
        },
        None,
        false,
    );
    e.refresh_at(SECOND);
    e.processed(PANEL_TOGGLE_DISK);
    let request = e.layout().with_device(Panel::Disk, "disk:8:16:2").unwrap();
    assert!(lock_view(&e.view)
        .set_panel_layout(&e.session, request)
        .unwrap());
    let waiting = |e: &Explorer| {
        lock_view(&e.view)
            .dashboard()
            .unwrap()
            .pending_devices(Panel::Disk)
            .to_vec()
    };
    assert_eq!(waiting(&e), ["disk:8:16:2"], "the listing failed: it waits");
    assert_described(&e);
    for (second, what) in [
        (2, "a second failed listing"),
        (3, "an incomplete listing without it"),
    ] {
        e.refresh_at(second * SECOND);
        assert_eq!(waiting(&e), ["disk:8:16:2"], "{what}: it still waits");
        assert_eq!(e.layout().devices(Panel::Disk), ["disk:8:16:2"], "{what}");
        assert_eq!(e.series(Panel::Disk).len(), 2, "{what}: nothing shown yet");
        assert_described(&e);
    }
    e.refresh_at(4 * SECOND);
    assert!(waiting(&e).is_empty());
    assert_eq!(e.series_labels(Panel::Disk)[2..], ["read sdb", "write sdb"]);
    assert_described(&e);
}

/// Verification round 2, W3: a sample re-sends no control whose value did
/// not change. Over idle samples, in the default layout and fully expanded
/// with devices shown and selected, the samples' transactions set no
/// layout or presentation button, no device button and no description.
#[test]
fn idle_samples_resend_no_unchanged_control() {
    let mut controls: Vec<NodeId> = PANEL_BUTTONS.iter().map(|(node, _)| *node).collect();
    controls.extend([PANEL_LAYOUT, DISK_SERIES, NETWORK_SERIES]);
    let assert_idle = |e: &mut Explorer, from: u64, layout: &str| {
        let revision = e.session.current_revision();
        for second in from..from + 5 {
            e.refresh_at(second * SECOND);
        }
        assert!(
            e.session.current_revision() > revision,
            "{layout}: the samples commit"
        );
        for op in e.operations_since(revision) {
            if let Operation::SetProperty { id, .. } = &op {
                assert!(
                    !controls.contains(id),
                    "{layout}: a sample re-sent an unchanged control: {op:?}"
                );
            }
        }
        assert_described(e);
    };
    let mut e = Explorer::start(|n| host(n, 10), None, false);
    e.refresh_at(SECOND);
    assert_idle(&mut e, 2, "default");
    e.processed(PANEL_TOGGLE_DISK);
    e.processed(PANEL_TOGGLE_NETWORK);
    for index in 0..2 {
        e.select_disk(&format!("sd{}", char::from(b'a' + index as u8)));
        e.processed(DISK_SERIES);
        e.select_interface(&format!("eth{index}"));
        e.processed(NETWORK_SERIES);
    }
    e.select_disk("sdc");
    assert_idle(&mut e, 10, "fully expanded");
}
