//! PX-073-G03 acceptance in process, as PX-073-G16 left it: the dashboard's
//! panel configuration, its device series and its saved layout
//! (dashboard.md §§4, 7; window-chrome.md §4, decision D3; D1 §§6.2–6.3,
//! 7.4, 12.1, 22.5, 26).
//!
//! * Every panel control (Show/Hide, Move earlier, Move later, Restore
//!   default panels) is a standard `ACTIVATE` button whose clicks travel the
//!   runtime's event path (`Session::process_event`); a control that would
//!   change nothing is published disabled and event validation refuses a
//!   forged click on it. There is no Compact/Expand button and no Show
//!   series button: every card records its history.
//! * Each change is one transaction of moves and property sets (and series
//!   added or removed), never a node created or deleted, and keeps the
//!   selection, the filter, the collections and every card's series; at
//!   most one transaction of the window's own texts follows it.
//! * A device's own series are driven by its table's selection: the
//!   selected row's device is the one its page's inspector graph shows, and
//!   another row replaces it. A layout may still name eight devices per
//!   panel (the settings format's bound); the window shows the first.
//! * The layout is saved in a saved view (settings version 5): applying it
//!   takes the controls' path, a device is restored only when the same
//!   instance is listed again, a version 3 file opens as the default layout,
//!   and a version 4 file that says `compact` or names several devices is
//!   shown expanded with one.
//! * The fully expanded layout, reached through the controls, stays within
//!   dashboard.md §7's steady-state bound.
//!
//! Every settings file lives in a fresh temporary directory.

use srui_process_explorer::dashboard::{
    is_dashboard_node, DeviceRef, Panel, Presentation, FIRST_MODEL, GRAPHS, MAX_EXPANDED_DEVICES,
    MODELS_PER_GRAPH, PANELS_HIDDEN, PANELS_RESTORE, PANEL_BUTTONS, PANEL_LAYOUT,
};
use srui_process_explorer::disks::{DISKS, DISK_MODEL, DISK_TABLE};
use srui_process_explorer::history::{History, HistoryConfig, Recording, RecordingId};
use srui_process_explorer::network::{NETWORK, NETWORK_MODEL, NETWORK_TABLE};
use srui_process_explorer::panel_layout::{device_slot, AddRefusal, PanelAction, PanelLayout};
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView};
use srui_process_explorer::saved_views::{lock_saved_views, SavedViews, SharedSavedViews};
use srui_process_explorer::settings::fnv1a64;
use srui_process_explorer::settings_file::SettingsStore;
use srui_process_explorer::source::*;
use srui_process_explorer::window;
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
        self.transactions_since(revision)
            .into_iter()
            .flatten()
            .collect()
    }

    /// The transactions committed after `revision`, each as its operations.
    fn transactions_since(&self, revision: u64) -> Vec<Vec<Operation>> {
        self.session
            .collect_replayed_transactions(revision)
            .unwrap()
            .into_iter()
            .map(|transaction| {
                transaction
                    .operations
                    .into_iter()
                    .map(|op| Operation::try_from(op).unwrap())
                    .collect()
            })
            .collect()
    }

    /// A layout change committed after `revision`: the layout's one
    /// transaction, then at most one more of the window's own texts (the
    /// device inspectors' lines follow the devices now shown; PX-073-G16)
    /// and of the commands that mirror the layout's controls (the View
    /// menu's Graphs items, the Customize Layout sheet's list; PX-073-G14):
    /// scalar properties and that list's rows, nothing structural. A layout
    /// that names another device than the one a table has selected also
    /// promotes that device's row there, or withdraws the promotion, in a
    /// transaction of its own (PX-073-G15).
    /// Returns the layout transaction's operations.
    fn layout_transaction(&self, revision: u64, what: &str) -> Vec<Operation> {
        let mut transactions = self.transactions_since(revision);
        let selects = |operations: &Vec<Operation>| {
            operations.iter().any(|op| matches!(
                op,
                Operation::SetProperty { id, property, .. }
                    | Operation::ClearProperty { id, property }
                    if (*id == DISK_TABLE || *id == NETWORK_TABLE) && *property == PropertyRef::VALUE
            ))
        };
        transactions.retain(|operations| {
            let selection = selects(operations);
            assert!(
                !selection || operations.len() <= 2,
                "{what}: a promotion is its row and its value, a withdrawal one clear"
            );
            !selection
        });
        assert!(
            (1..=2).contains(&transactions.len()),
            "{what}: {} transactions",
            transactions.len()
        );
        for op in transactions.get(1).into_iter().flatten() {
            let chrome = |id: &NodeId| {
                (srui_process_explorer::chrome::FIRST_NODE.get()
                    ..=srui_process_explorer::chrome::LAST_NODE.get())
                    .contains(&id.get())
            };
            assert!(
                match op {
                    // A device inspector's texts, and the visibility of its
                    // rows and Activity, which are collapsed without a
                    // device (PX-073-G15).
                    Operation::SetProperty { id, property, .. } =>
                        (is_window_node(*id)
                            && (*property == srui_sdk::TEXT
                                || *property == PropertyRef::VISIBILITY))
                            || chrome(id),
                    Operation::ModelDelete { id, .. }
                    | Operation::ModelInsert { id, .. }
                    | Operation::ModelUpdate { id, .. } =>
                        *id == srui_process_explorer::chrome::CUSTOMIZE_MODEL,
                    _ => false,
                },
                "{what}: only the window's texts and commands follow the layout's transaction: {op:?}"
            );
        }
        transactions.swap_remove(0)
    }

    /// Every series of `panel`'s card graph (its aggregates), as `(series
    /// label, items)`.
    fn series(&self, panel: Panel) -> Vec<(String, Vec<(u64, Reading)>)> {
        self.graph_series(FIRST_MODEL + panel.index() as u64 * MODELS_PER_GRAPH)
    }

    /// Every series of the Disks or the Network page's inspector graph: the
    /// own two series of each device `panel` shows. Its graph slot follows
    /// the four cards' and the two history graphs'.
    fn device_series(&self, panel: Panel) -> Vec<(String, Vec<(u64, Reading)>)> {
        let slot = device_slot(panel).expect("a device panel") as u64;
        self.graph_series(FIRST_MODEL + (6 + slot) * MODELS_PER_GRAPH)
    }

    /// Every series of the graph whose `SeriesSet` model is `first`.
    fn graph_series(&self, first: u64) -> Vec<(String, Vec<(u64, Reading)>)> {
        assert!(is_dashboard_model(ModelId::new(first)));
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
                    // A device's series is labelled by its direction alone
                    // (`Read`; PX-073-G15), so it is named here by the
                    // direction its key ends with and its subject, the
                    // device: `read sda`. That tells the devices apart.
                    let label = match (
                        local(srui_sdk::metrics::props::SERIES_KEY),
                        local(srui_sdk::metrics::props::SUBJECT_LABEL),
                    ) {
                        (Some(Value::String(key)), Some(Value::String(subject)))
                            if key.starts_with("disk:") || key.starts_with("net:") =>
                        {
                            let direction = key.rsplit('/').next().unwrap_or_default();
                            format!("{direction} {subject}")
                        }
                        _ => label,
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

    /// The labels of the device series `panel`'s inspector graph shows.
    fn device_labels(&self, panel: Panel) -> Vec<String> {
        self.device_series(panel)
            .into_iter()
            .map(|(label, _)| label)
            .collect()
    }

    fn text(&self, node: NodeId) -> String {
        match self.property(node, srui_sdk::TEXT) {
            Some(Value::String(text)) => text,
            other => panic!("no text on {node:?}: {other:?}"),
        }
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

fn collapsed() -> Option<Value> {
    Some(Value::from(EnumToken::from(Visibility::Collapsed)))
}

/// The structure, labels and enablement `layout` calls for, as published:
/// the shown panels' cards in the graph band in order, the hidden ones in
/// the collapsed container, the control rows in panel order, and every
/// card recording its history (there is no compact presentation).
fn assert_published(e: &Explorer, layout: &PanelLayout) {
    assert_eq!(e.children(window::GRAPH_BAND), columns(&layout.shown()));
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
            layout.presentation(panel),
            Presentation::Expanded,
            "{panel:?}"
        );
        assert_ne!(
            e.property(panel.ids().body, PropertyRef::VISIBILITY),
            collapsed(),
            "{panel:?}: the card's graph is shown"
        );
        assert_eq!(
            e.children(panel.ids().body),
            [panel.ids().graph],
            "{panel:?}: a card's body holds its graph and no button"
        );
    }
    // The band's own visibility is the Graphs toggle's, never the layout's.
    assert_ne!(
        e.property(window::GRAPH_BAND, PropertyRef::VISIBILITY),
        collapsed()
    );
}

/// The published layout description says what is shown (verification
/// round 1, B1): it is the dashboard's [`description`], every device key of
/// the shown layout is a device whose two series its page's inspector graph
/// holds, each card's graph holds its aggregates only, and with nothing
/// waiting it is exactly the shown layout's words.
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
        assert_eq!(
            e.series(panel).len(),
            2,
            "{panel:?}: the card holds its two aggregates only"
        );
        assert_eq!(
            2 * shown.devices(panel).len(),
            e.device_series(panel).len(),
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

/// Whether `id` is one of the window's own nodes ([`window`]).
fn is_window_node(id: NodeId) -> bool {
    (window::FIRST_NODE.get()..=window::LAST_NODE.get()).contains(&id.get())
        || (window::FIRST_VISUAL_NODE.get()..=window::LAST_VISUAL_NODE.get()).contains(&id.get())
}

fn is_dashboard_model(id: ModelId) -> bool {
    (FIRST_MODEL..FIRST_MODEL + GRAPHS * MODELS_PER_GRAPH).contains(&id.get())
}

/// The controls are standard buttons in panel order on the temporary
/// Commands page; no card has a presentation or a device button; the device
/// tables take a single selection and a focus shortcut; a control whose
/// action would change nothing is disabled, and a forged click on it is
/// refused by event validation.
#[test]
fn the_layout_controls_are_standard_buttons_disabled_where_they_would_change_nothing() {
    let mut e = Explorer::start(|n| host(n, 2), None, false);
    e.refresh_at(SECOND);
    let layout = PanelLayout::default();
    assert_eq!(e.layout(), layout);
    // The controls are not shown (PX-073-G14: the View menu's Graphs items
    // and the Customize Layout sheet take their state and call their
    // handlers); the hidden panels' container is with them, collapsed; the
    // disk and network sections' paragraphs are their cards' About dialogs'.
    assert!(e.children(window::PARKED).contains(&PANEL_LAYOUT));
    assert!(e.children(window::PARKED).contains(&PANELS_HIDDEN));
    assert_eq!(
        e.property(PANELS_HIDDEN, PropertyRef::VISIBILITY),
        collapsed()
    );
    assert_eq!(e.children(window::GRAPH_BAND), columns(&Panel::ALL));
    for (panel, section) in [(Panel::Disk, DISKS), (Panel::Network, NETWORK)] {
        assert!(
            e.children(window::about(panel).dialog).contains(&section),
            "{panel:?}"
        );
    }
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
    assert_eq!(PANEL_BUTTONS.len(), 13, "three per panel and Restore");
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
    // Decision D3: no Compact/Expand button and no Show series button. Their
    // nodes (each panel's third, and 202–203) are never created, so no ID is
    // reused, and a card's body holds its graph alone.
    e.session.with_store(|store| {
        for retired in [158, 164, 170, 176, 202, 203] {
            assert!(store.get_node(NodeId::new(retired)).is_none(), "{retired}");
        }
    });
    for panel in [Panel::Disk, Panel::Network] {
        assert_eq!(e.children(panel.ids().body), [panel.ids().graph]);
        assert!(e.device_series(panel).is_empty(), "{panel:?}");
    }
    // Each device table takes a single selection. Its shortcut is its
    // page's View menu command now (PX-073-G14): a shortcut has one node,
    // and a table's own could only focus a table that is shown.
    for (table, command, shortcut) in [
        (
            DISK_TABLE,
            srui_process_explorer::chrome::MV_DISKS,
            "primary+alt+i",
        ),
        (
            NETWORK_TABLE,
            srui_process_explorer::chrome::MV_NETWORK,
            "primary+alt+n",
        ),
    ] {
        assert_eq!(
            e.property(table, PropertyRef::SELECTION_MODE),
            Some(Value::from(EnumToken::from(SelectionMode::Single)))
        );
        assert_eq!(e.property(table, PropertyRef::SHORTCUT), None);
        assert_eq!(
            e.property(command, PropertyRef::SHORTCUT),
            Some(Value::String(shortcut.into()))
        );
    }
    // Forged clicks on every control that would change nothing.
    for node in [
        button(PanelAction::Earlier(Panel::Cpu)),
        button(PanelAction::Later(Panel::Network)),
        PANELS_RESTORE,
    ] {
        e.refused(node);
    }
    // A device row is selected in its table: that device's own series are
    // its page's inspector graph's, with no button in between.
    e.select_disk("sda");
    assert_eq!(e.layout().devices(Panel::Disk), ["disk:8:0:1"]);
    assert_eq!(e.device_labels(Panel::Disk), ["read sda", "write sda"]);
    assert_eq!(
        e.text(window::device_page(Panel::Disk).unwrap().name),
        "sda"
    );
    assert_published(&e, &e.layout());
    assert_described(&e);
}

/// Without `--dashboard` srtop publishes none of this: no layout control, no
/// window region, no selection mode or shortcut on the device tables (the R1
/// shell).
#[test]
fn without_the_dashboard_the_shell_is_unchanged() {
    let session = Session::mint();
    let mut source = Host {
        next: 0,
        system: Box::new(|n| host(n, 2)),
    };
    ProcessView::start(&session, &mut source).unwrap();
    session.with_store(|store| {
        for node in [
            PANEL_LAYOUT,
            PANELS_HIDDEN,
            window::GRAPH_BAND,
            window::PAGES,
            window::device_page(Panel::Disk).unwrap().graph,
            window::device_page(Panel::Network).unwrap().graph,
        ] {
            assert!(store.get_node(node).is_none(), "{node:?}");
        }
        for table in [DISK_TABLE, NETWORK_TABLE] {
            let table = store.get_node(table).unwrap();
            assert_eq!(table.get_property(PropertyRef::SHORTCUT), None);
            assert_eq!(table.get_property(PropertyRef::SELECTION_MODE), None);
        }
    });
}

/// Every one of the thirteen panel layout buttons has its own handler, bound
/// to its own action: from a layout in which it is enabled, a click through
/// the event path leads to exactly the layout its action names.
#[test]
fn every_panel_button_takes_its_own_action_through_the_event_path() {
    let mut e = Explorer::start(|n| host(n, 2), None, false);
    e.refresh_at(SECOND);
    let default = PanelLayout::default();
    // The layouts to start from: the default, and each panel moved later or
    // earlier in it.
    let mut starts = vec![default.clone()];
    for panel in Panel::ALL {
        starts.push(default.moving_later(panel));
        starts.push(default.moving_earlier(panel));
    }
    assert_eq!(PANEL_BUTTONS.len(), 13);
    for (node, action) in PANEL_BUTTONS {
        let start = starts
            .iter()
            .find(|layout| action.enabled(layout))
            .unwrap_or_else(|| panic!("a layout in which {action:?} is enabled"));
        lock_view(&e.view)
            .set_panel_layout(&e.session, start.clone())
            .unwrap();
        assert_eq!(e.layout(), *start, "{action:?}");
        assert!(e.enabled(node), "{action:?}");
        e.processed(node);
        assert_eq!(e.layout(), action.apply(start), "{action:?}");
        assert_published(&e, &e.layout());
    }
}

/// Every card's info button and its About dialog's Done button has its own
/// handler (PX-073-G16): the info button presents that card's dialog and no
/// other, a second is not presented over it, and Done dismisses it. Each is
/// one scalar visibility commit.
#[test]
fn every_info_button_presents_its_own_about_dialog_and_done_dismisses_it() {
    let mut e = Explorer::start(|n| host(n, 2), None, false);
    e.refresh_at(SECOND);
    let visible = Some(Value::from(EnumToken::from(Visibility::Visible)));
    let presented = |e: &Explorer| -> Vec<Panel> {
        Panel::ALL
            .into_iter()
            .filter(|panel| {
                e.property(window::about(*panel).dialog, PropertyRef::VISIBILITY) == visible
            })
            .collect()
    };
    for panel in Panel::ALL {
        assert!(presented(&e).is_empty(), "{panel:?}");
        let revision = e.session.current_revision();
        e.processed(window::card(panel).info);
        assert_eq!(presented(&e), [panel]);
        let operations = e.operations_since(revision);
        assert!(
            matches!(
                operations.as_slice(),
                [Operation::SetProperty { id, property, .. }]
                    if *id == window::about(panel).dialog && *property == PropertyRef::VISIBILITY
            ),
            "{panel:?}: {operations:?}"
        );
        // Another card's info button presents nothing over it.
        let other = Panel::ALL[(panel.index() + 1) % Panel::ALL.len()];
        e.processed(window::card(other).info);
        assert_eq!(presented(&e), [panel]);
        e.processed(window::about(panel).done);
        assert!(presented(&e).is_empty(), "{panel:?}: Done dismisses it");
        assert_eq!(
            lock_view(&e.view).dashboard().unwrap().about(),
            None,
            "{panel:?}"
        );
    }
}

/// Every control through the event path: one transaction per change, of
/// moves and property sets, never a node created or deleted; the
/// inspector's selection, the filter, the process collections and every
/// card's series are untouched, and so are the device series of a panel
/// whose device the change keeps. A control at its bound is disabled and
/// its forged click refused.
#[test]
fn every_layout_change_is_one_transaction_that_keeps_the_selection_filter_and_series() {
    let mut e = Explorer::start(|n| host(n, 3), None, false);
    e.refresh_at(SECOND);
    e.select_process(300);
    lock_view(&e.view).set_filter(&e.session, "worker").unwrap();
    e.refresh_at(2 * SECOND);
    e.select_disk("sdb");
    e.select_interface("eth1");
    for second in 3..=5 {
        e.refresh_at(second * SECOND);
    }
    assert_eq!(e.device_labels(Panel::Disk), ["read sdb", "write sdb"]);
    assert_eq!(e.device_labels(Panel::Network), ["rx eth1", "tx eth1"]);
    let nodes = e.session.node_count();
    let inspector = lock_view(&e.view).inspector_view().process.clone();
    assert!(!inspector.is_empty());
    use Panel::{Cpu, Disk, Memory, Network};
    use PanelAction::{Earlier, Later, RestoreDefaults};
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
        shown(Disk),
        shown(Cpu),
        Earlier(Cpu),
        shown(Memory),
        shown(Network),
        shown(Disk),
        shown(Cpu),
        Later(Memory),
        RestoreDefaults,
        RestoreDefaults,
    ];
    let mut refused = 0;
    for (step, action) in script.into_iter().enumerate() {
        let before = e.layout();
        let expected = action.apply(&before);
        let cards: Vec<_> = Panel::ALL.iter().map(|panel| e.series(*panel)).collect();
        let devices: Vec<_> = [Disk, Network]
            .iter()
            .map(|panel| e.device_series(*panel))
            .collect();
        // The containers the panels and their control rows live in, as held
        // before the change: every move of the change is replayed on them.
        let mut held: Vec<(NodeId, Vec<NodeId>)> =
            [window::GRAPH_BAND, PANELS_HIDDEN, PANEL_LAYOUT]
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
        // One layout transaction; only the window's texts may follow it.
        let layout_operations = e.layout_transaction(revision, &format!("step {step} {action:?}"));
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
            // Move CPU panel later from the default: one move in the graph
            // band and one among the control rows, nothing else.
            let moves = layout_operations
                .iter()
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
        // Every card keeps its series, shown or hidden, at every change.
        for (panel, held) in Panel::ALL.iter().zip(&cards) {
            assert_eq!(
                &e.series(*panel),
                held,
                "step {step} {action:?}: {panel:?}'s series are kept"
            );
        }
        // A device's series are kept by every change that keeps the device.
        for (panel, held) in [Disk, Network].iter().zip(&devices) {
            if before.devices(*panel) == expected.devices(*panel) {
                assert_eq!(
                    &e.device_series(*panel),
                    held,
                    "step {step} {action:?}: {panel:?}'s device series are kept"
                );
            } else {
                assert!(expected.devices(*panel).is_empty());
                assert!(e.device_series(*panel).is_empty(), "step {step}");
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
    // Restore default panels brought the cards back in order and kept the
    // device each page's inspector shows: that is the tables' selection,
    // not an arrangement. Every card kept its aggregates and their history.
    let restored = e.layout();
    assert_eq!(restored.order(), PanelLayout::default().order());
    assert!(Panel::ALL.iter().all(|panel| restored.is_shown(*panel)));
    assert_eq!(e.device_labels(Disk), ["read sdb", "write sdb"]);
    assert_eq!(e.device_labels(Network), ["rx eth1", "tx eth1"]);
    for panel in Panel::ALL {
        assert!(
            e.series(panel).iter().all(|(_, items)| items.len() > 5),
            "{panel:?}"
        );
    }
}

/// A device's own series through its table's selection (PX-073-G16): the
/// selected row's device is the one its page's inspector shows, its two
/// series in that graph and never in the card's; another row replaces it in
/// one transaction that adds series data and never nodes. A layout may
/// still name eight devices per panel (a view saved before PX-073-G16); the
/// ninth is refused by the layout, and the window shows the first. A
/// selection the table does not hold shows no device.
#[test]
fn a_device_selection_shows_that_one_device_in_its_inspector_and_another_row_replaces_it() {
    let mut e = Explorer::start(|n| host(n, 10), None, false);
    e.refresh_at(SECOND);
    let page = window::device_page(Panel::Disk).unwrap();
    assert_eq!(e.text(page.name), "No disk selected");
    assert!(e.device_series(Panel::Disk).is_empty());
    let names: Vec<String> = (0..10)
        .map(|index| format!("sd{}", char::from(b'a' + index as u8)))
        .collect();
    for (index, name) in names.iter().enumerate() {
        let revision = e.session.current_revision();
        e.select_disk(name);
        let operations = e.layout_transaction(revision, name);
        assert!(
            operations.iter().all(|op| !matches!(
                op,
                Operation::CreateNode { .. }
                    | Operation::DeleteNode { .. }
                    | Operation::MoveNode { .. }
            )),
            "{name}: series data, never nodes"
        );
        assert_eq!(
            e.layout().devices(Panel::Disk),
            [format!("disk:8:{}:{}", index * 16, index + 1)],
            "{name} replaced the device shown before"
        );
        assert_eq!(
            e.device_labels(Panel::Disk),
            [format!("read {name}"), format!("write {name}")]
        );
        assert_eq!(
            e.series(Panel::Disk).len(),
            2,
            "the card keeps its aggregates only"
        );
        assert_eq!(e.text(page.name), *name);
        assert_described(&e);
    }
    // The device is read from the next sample.
    e.refresh_at(2 * SECOND);
    let read_sdj = e
        .device_series(Panel::Disk)
        .into_iter()
        .find(|(label, _)| label == "read sdj")
        .unwrap();
    assert_eq!(read_sdj.1.len(), 1, "sdj is read from the next sample");
    // A layout may still name eight devices; the ninth is refused by the
    // layout, and the window shows the first of them.
    let mut request = PanelLayout::default();
    for index in 0..MAX_EXPANDED_DEVICES {
        request = request
            .with_device(Panel::Disk, &format!("disk:8:{}:{}", index * 16, index + 1))
            .unwrap();
    }
    assert_eq!(request.devices(Panel::Disk).len(), MAX_EXPANDED_DEVICES);
    assert_eq!(
        request.with_device(Panel::Disk, "disk:8:128:9"),
        Err(AddRefusal::Limit)
    );
    assert!(lock_view(&e.view)
        .set_panel_layout(&e.session, request)
        .unwrap());
    assert_eq!(e.layout().devices(Panel::Disk), ["disk:8:0:1"]);
    assert_eq!(e.device_labels(Panel::Disk), ["read sda", "write sda"]);
    assert_eq!(e.text(page.name), "sda");
    assert_described(&e);
    // An item the disk table does not hold is no selection: no device.
    e.select_item(DISK_TABLE, ItemId::new(9_999));
    assert!(e.layout().devices(Panel::Disk).is_empty());
    assert!(e.device_series(Panel::Disk).is_empty());
    assert_eq!(e.text(page.name), "No disk selected");
    assert_eq!(e.series(Panel::Disk).len(), 2);
    assert_described(&e);
}

/// An interface known by name only has no identity to bind a series to:
/// selecting its row shows no series. A selected row that leaves selects
/// nothing, and its device's series leave with it.
#[test]
fn an_interface_without_a_stable_identity_shows_no_series_and_a_row_that_leaves_selects_nothing() {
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
    let page = window::device_page(Panel::Network).unwrap();
    e.select_interface("eth0");
    assert!(lock_view(&e.view).selected_devices()[1]
        .as_ref()
        .is_some_and(|device| device.series_key().is_none()));
    assert!(e.layout().devices(Panel::Network).is_empty());
    assert!(e.device_series(Panel::Network).is_empty());
    // Its inspector still states the selected row's figures: only the
    // series need a stable identity.
    assert_eq!(e.text(page.name), "eth0");
    assert!(e.text(page.identity).starts_with("Identity: "));
    assert!(e.text(page.figures).starts_with("In "));
    assert_described(&e);
    e.select_interface("eth1");
    assert_eq!(e.layout().devices(Panel::Network), ["net:if3:101"]);
    assert_eq!(e.device_labels(Panel::Network), ["rx eth1", "tx eth1"]);
    assert_eq!(e.text(page.name), "eth1");
    e.refresh_at(2 * SECOND);
    assert_eq!(
        lock_view(&e.view).selected_devices()[1],
        None,
        "the selected row left"
    );
    assert!(e.layout().devices(Panel::Network).is_empty());
    assert!(e.device_series(Panel::Network).is_empty());
    assert_eq!(e.text(page.name), "No interface selected");
    assert_described(&e);
}

/// The layout is saved in a saved view (settings version 5) and applied
/// through the controls' path; after a restart a device is restored only
/// when the same instance is listed again: a renamed interface is the same
/// one, a disk recreated under a new sequence number is gone, and a device
/// whose listing failed waits for the next sample.
#[test]
fn a_saved_layout_survives_a_restart_and_restores_only_the_same_device_instances() {
    let dir = TempDir::new("layout");
    let store = SettingsStore::new(dir.settings());
    let mut e = Explorer::start(|n| host(n, 3), Some(store.clone()), false);
    e.refresh_at(SECOND);
    for action in [
        PanelAction::Later(Panel::Cpu),
        PanelAction::Visibility(Panel::Memory),
    ] {
        e.processed(button(action));
    }
    // The last row selected in each table is the device its page shows.
    e.select_disk("sda");
    e.select_disk("sdb");
    e.select_interface("eth1");
    let saved = e.layout();
    assert_eq!(saved.devices(Panel::Disk), ["disk:8:16:2"]);
    assert_eq!(saved.devices(Panel::Network), ["net:if3:101"]);
    e.type_view_name("Layout");
    e.processed(SAVED_VIEW_CREATE);
    let text = std::fs::read_to_string(store.path()).unwrap();
    assert!(text.starts_with("srtop-settings 5\n"), "{text}");
    assert!(
        text.contains(
            "\npanels memory:expanded:hidden,cpu:expanded:shown,disk:expanded:shown,\
             network:expanded:shown\ndisk-series disk:8:16:2\n\
             network-series net:if3:101\ngraphs on\ninspector on\nend-view -\n"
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
        assert_described(&e);
        let layouts = e
            .transactions_since(revision)
            .into_iter()
            .filter(|operations| {
                operations
                    .iter()
                    .any(|op| matches!(op, Operation::MoveNode { .. }))
            })
            .count();
        assert_eq!(layouts, 1, "slot {slot}: one layout transaction");
    }
    assert_eq!(e.device_labels(Panel::Disk), ["read sdb", "write sdb"]);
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

    // Restart: sdb is the same instance, and eth1 was renamed lan1 (the
    // same index and instance: the same interface).
    let renamed = |n: u64| {
        let mut system = host(n, 3);
        if let Ok(network) = &mut system.network {
            network.interfaces[1].counters.name = "lan1".into();
        }
        system
    };
    let mut e = Explorer::start(renamed, Some(store.clone()), false);
    let restored = e.layout();
    assert_eq!(restored.devices(Panel::Disk), ["disk:8:16:2"]);
    assert_eq!(restored.devices(Panel::Network), ["net:if3:101"]);
    assert_eq!(restored.order(), saved.order());
    assert!(!restored.is_shown(Panel::Memory));
    e.refresh_at(SECOND);
    assert_eq!(e.device_labels(Panel::Disk), ["read sdb", "write sdb"]);
    assert_eq!(e.device_labels(Panel::Network), ["rx lan1", "tx lan1"]);
    assert_described(&e);
    drop(e);

    // Restart after sdb was recreated (another sequence number: another
    // device): it is gone, and the interface is restored all the same.
    let recreated = move |n: u64| {
        let mut system = renamed(n);
        if let Ok(disks) = &mut system.disks {
            if let Ok(topology) = &mut disks.devices[1].topology {
                topology.diskseq = Some(77);
            }
        }
        system
    };
    let mut e = Explorer::start(recreated, Some(store.clone()), false);
    assert!(e.layout().devices(Panel::Disk).is_empty(), "sdb is gone");
    assert_eq!(e.layout().devices(Panel::Network), ["net:if3:101"]);
    e.refresh_at(SECOND);
    assert!(e.device_series(Panel::Disk).is_empty());
    assert_eq!(e.device_labels(Panel::Network), ["rx lan1", "tx lan1"]);
    assert_described(&e);
    assert_published(&e, &e.layout());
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
    drop(e);

    // Restart while the disk listing fails: the disk waits for a sample
    // that lists it.
    let failing = move |n: u64| {
        let mut system = renamed(n);
        if n == 0 {
            system.disks = Err(FigureGap::Unread(MissingReason::Denied).into());
        }
        system
    };
    // A selection of nothing forgets the device it waits for: a later
    // sample that lists it shows nothing.
    let mut cleared = Explorer::start(failing, Some(store.clone()), false);
    assert_eq!(cleared.layout().devices(Panel::Disk), ["disk:8:16:2"]);
    cleared.select_item(DISK_TABLE, ItemId::new(9_999));
    assert!(cleared.layout().devices(Panel::Disk).is_empty());
    cleared.refresh_at(SECOND);
    assert!(cleared.device_series(Panel::Disk).is_empty());
    assert!(cleared.layout().devices(Panel::Disk).is_empty());
    drop(cleared);
    let mut e = Explorer::start(failing, Some(store), false);
    let waiting = lock_view(&e.view)
        .dashboard()
        .unwrap()
        .pending_devices(Panel::Disk)
        .to_vec();
    assert_eq!(waiting, ["disk:8:16:2"]);
    assert!(e.device_series(Panel::Disk).is_empty(), "nothing shown yet");
    // The description and the inspector say the disk waits, never that it
    // is shown.
    assert_described(&e);
    assert_eq!(
        e.text(window::device_page(Panel::Disk).unwrap().name),
        "Waiting for disk disk:8:16:2"
    );
    assert!(e.label(PANEL_LAYOUT).eq("Panel layout"));
    e.refresh_at(SECOND);
    assert_eq!(e.device_labels(Panel::Disk), ["read sdb", "write sdb"]);
    assert_eq!(e.layout().devices(Panel::Disk), ["disk:8:16:2"]);
    assert_eq!(
        e.text(window::device_page(Panel::Disk).unwrap().name),
        "sdb"
    );
    assert_described(&e);
    assert_published(&e, &e.layout());
    assert!(lock_view(&e.view)
        .dashboard()
        .unwrap()
        .pending_devices(Panel::Disk)
        .is_empty());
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
    assert_described(&e);
    // A request naming sda and a device no listing holds, as a view saved
    // before PX-073-G16 may: the window shows the first, sda.
    let request = e
        .layout()
        .with_device(Panel::Disk, "disk:8:0:1")
        .and_then(|layout| layout.with_device(Panel::Disk, "disk:8:999:42"))
        .unwrap();
    let revision = e.session.current_revision();
    assert!(lock_view(&e.view)
        .set_panel_layout(&e.session, request.clone())
        .unwrap());
    e.layout_transaction(revision, "the request");
    assert_eq!(e.layout().devices(Panel::Disk), ["disk:8:0:1"]);
    assert_eq!(e.device_labels(Panel::Disk), ["read sda", "write sda"]);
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
    let revision = e.session.current_revision();
    for _ in 0..3 {
        assert!(!lock_view(&e.view)
            .set_panel_layout(&e.session, request.clone())
            .unwrap());
    }
    assert_eq!(e.session.current_revision(), revision);
    // A request naming only a device no listing holds leads to the layout
    // without it: once committed, again a no-op.
    let gone = e
        .layout()
        .selecting_device(Panel::Disk, Some("disk:8:999:42"));
    assert_eq!(gone.devices(Panel::Disk), ["disk:8:999:42"]);
    assert!(lock_view(&e.view)
        .set_panel_layout(&e.session, gone.clone())
        .unwrap());
    assert!(e.layout().devices(Panel::Disk).is_empty());
    assert_described(&e);
    let revision = e.session.current_revision();
    assert!(!lock_view(&e.view)
        .set_panel_layout(&e.session, gone)
        .unwrap());
    assert_eq!(e.session.current_revision(), revision);
    // sdb selected in its table, then dropped from a complete listing: its
    // series leave and the description follows in that sample.
    e.select_disk("sdb");
    assert!(e.layout().describe().contains("1 device series"));
    assert_described(&e);
    e.refresh_at(2 * SECOND);
    assert_eq!(e.device_labels(Panel::Disk), ["read sdb", "write sdb"]);
    assert_described(&e);
    let revision = e.session.current_revision();
    e.refresh_at(3 * SECOND);
    assert!(e.layout().devices(Panel::Disk).is_empty());
    assert!(e.device_series(Panel::Disk).is_empty());
    assert_eq!(e.series(Panel::Disk).len(), 2);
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
/// says it was upgraded, and the next save writes the current version (5),
/// which reads back to the same layout; the version 3 file is kept as the
/// backup.
#[test]
fn a_version_3_settings_file_opens_as_the_default_layout_and_round_trips_as_the_current_version() {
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
    e.refresh_at(SECOND);
    e.select_interface("eth0");
    let layout = e.layout();
    assert_eq!(layout.devices(Panel::Network), ["net:if2:100"]);
    e.type_view_name("New");
    e.processed(SAVED_VIEW_CREATE);
    assert!(std::fs::read_to_string(store.path())
        .unwrap()
        .starts_with("srtop-settings 5\n"));
    assert_eq!(std::fs::read_to_string(store.backup_path()).unwrap(), v3);
    drop(e);
    let e = Explorer::start(|n| host(n, 2), Some(store), false);
    assert_eq!(e.layout(), layout);
    assert_published(&e, &layout);
    assert_eq!(e.device_labels(Panel::Network), ["rx eth0", "tx eth0"]);
}

/// A view saved before PX-073-G16 (settings version 4) may say `compact`
/// and name several devices per panel. The window has no compact
/// presentation and shows one device per panel, so through the one layout
/// path every panel is shown expanded with the first device it names
/// (`PanelLayout::as_shown`); the view itself is kept as the file holds it,
/// and a view saved now holds what is shown.
#[test]
fn a_version_4_layout_that_says_compact_and_names_several_devices_is_shown_expanded_with_one() {
    let dir = TempDir::new("v4");
    let store = SettingsStore::new(dir.settings());
    std::fs::create_dir_all(dir.settings().parent().unwrap()).unwrap();
    let body = format!(
        "srtop-settings 4\napp srtop\nsource {SOURCE}\nactive 0\nview Old\n\
         columns process.pid,process.name\nsort none\nfilter -\nowner all\ntree off\n\
         user-threads off\nkernel-threads on\nmeters on\nmeter-group system.cpu_busy:bar\n\
         meter-group -\npanels network:expanded:shown,cpu:compact:shown,\
         memory:compact:hidden,disk:expanded:shown\ndisk-series disk:8:16:2,disk:8:0:1\n\
         network-series net:if2:100,net:if3:101\nend-view -\n"
    );
    let v4 = format!("{body}checksum {:016x}\n", fnv1a64(body.as_bytes()));
    std::fs::write(store.path(), &v4).unwrap();
    let mut e = Explorer::start(|n| host(n, 3), Some(store.clone()), false);
    let layout = e.layout();
    assert_eq!(
        layout.order(),
        [Panel::Network, Panel::Cpu, Panel::Memory, Panel::Disk]
    );
    assert!(!layout.is_shown(Panel::Memory));
    for panel in Panel::ALL {
        assert_eq!(
            layout.presentation(panel),
            Presentation::Expanded,
            "{panel:?}: a file's `compact` is shown expanded"
        );
    }
    assert_eq!(layout.devices(Panel::Disk), ["disk:8:0:1"], "the first");
    assert_eq!(layout.devices(Panel::Network), ["net:if2:100"]);
    assert_eq!(layout, layout.as_shown());
    assert_published(&e, &layout);
    assert_described(&e);
    e.refresh_at(SECOND);
    assert_eq!(e.device_labels(Panel::Disk), ["read sda", "write sda"]);
    assert_eq!(e.device_labels(Panel::Network), ["rx eth0", "tx eth0"]);
    // Every card records, the one the file calls compact and the hidden one
    // included.
    for (panel, series) in [(Panel::Cpu, 1), (Panel::Memory, 2)] {
        let held = e.series(panel);
        assert_eq!(held.len(), series, "{panel:?}");
        assert!(held.iter().all(|(_, items)| items.len() == 1), "{panel:?}");
    }
    // A view saved now holds the layout shown; the old view is written as
    // the file held it; the version 4 file is the backup.
    e.type_view_name("New");
    e.processed(SAVED_VIEW_CREATE);
    let text = std::fs::read_to_string(store.path()).unwrap();
    assert!(text.starts_with("srtop-settings 5\n"), "{text}");
    assert!(
        text.contains(
            "\npanels network:expanded:shown,cpu:compact:shown,memory:compact:hidden,\
             disk:expanded:shown\ndisk-series disk:8:0:1,disk:8:16:2\n\
             network-series net:if2:100,net:if3:101\ngraphs on\ninspector on\nend-view -\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "\npanels network:expanded:shown,cpu:expanded:shown,memory:expanded:hidden,\
             disk:expanded:shown\ndisk-series disk:8:0:1\nnetwork-series net:if2:100\n\
             graphs on\ninspector on\nend-view -\n"
        ),
        "{text}"
    );
    assert_eq!(std::fs::read_to_string(store.backup_path()).unwrap(), v4);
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
/// per-sample transactions (decision A12) at the 1 s default in the fully
/// expanded window (PX-073-G16): every card, the process history, and one
/// disk and one interface showing their own series, here reached through
/// the controls: a selection in the process table and in each device table.
#[test]
fn the_fully_expanded_layout_reached_through_the_controls_stays_within_the_bound() {
    const BOUND: usize = 8 * 1024;
    let mut e = Explorer::start(|n| host(n, 10), None, true);
    e.refresh_at(SECOND);
    e.select_process(300);
    e.select_disk("sda");
    e.select_interface("eth0");
    let card_series: usize = Panel::ALL.iter().map(|panel| e.series(*panel).len()).sum();
    assert_eq!(card_series, 1 + 2 + 2 + 2, "7 aggregates");
    let device_series = e.device_series(Panel::Disk).len() + e.device_series(Panel::Network).len();
    assert_eq!(device_series, 2 + 2, "4 device series");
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
    // The dashboard's own transactions: the sample's, and the window's
    // texts that follow it (PX-073-G16).
    assert_eq!(
        transactions,
        2 * measured as usize,
        "the sample's transaction and the window's texts, per sample"
    );
    let per_second = bytes / measured as usize;
    println!(
        "PX-073-G16 steady-state traffic, fully expanded through the controls (11 host series \
         + process history 2), 1 s, over {measured} samples: dashboard={per_second} B/s, \
         bound={BOUND} B/s"
    );
    assert!(per_second <= BOUND, "{per_second}");
    assert!(lock_view(&e.view)
        .dashboard()
        .unwrap()
        .devices(Panel::Network)
        .iter()
        .all(|device| matches!(device, DeviceRef::Interface(_))));
    assert!(e
        .device_series(Panel::Network)
        .iter()
        .all(|(_, items)| items.len() == 900));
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

/// Verification round 2, W2a: the bound counts the device that waits. Seven
/// disks shown through the server API and one waiting (an incomplete
/// listing does not hold it) leave no room: the server API and the layout
/// both refuse an eighth listed disk.
#[test]
fn the_bound_counts_a_waiting_device_on_every_path() {
    let mut e = Explorer::start(
        |n| {
            let mut system = host(n, 10);
            if let Ok(disks) = &mut system.disks {
                // sda..sdh listed, the rest left out of a truncated read.
                disks.devices.truncate(8);
                disks.truncated = true;
            }
            system
        },
        None,
        false,
    );
    e.refresh_at(SECOND);
    // sdi is asked for through the layout path: the listing is incomplete,
    // so it waits.
    let request = e.layout().with_device(Panel::Disk, "disk:8:128:9").unwrap();
    assert!(lock_view(&e.view)
        .set_panel_layout(&e.session, request)
        .unwrap());
    let waiting = lock_view(&e.view)
        .dashboard()
        .unwrap()
        .pending_devices(Panel::Disk)
        .to_vec();
    assert_eq!(waiting, ["disk:8:128:9"]);
    assert!(e.device_series(Panel::Disk).is_empty(), "none shown yet");
    assert_described(&e);
    for index in 0..7 {
        assert_eq!(
            lock_view(&e.view)
                .show_device_series(&e.session, disk_ref(index))
                .unwrap(),
            Ok(()),
            "disk {index}"
        );
    }
    assert_eq!(e.device_series(Panel::Disk).len(), 2 * 7, "seven shown");
    assert_described(&e);
    let revision = e.session.current_revision();
    assert_eq!(
        lock_view(&e.view)
            .show_device_series(&e.session, disk_ref(7))
            .unwrap(),
        Err(srui_process_explorer::dashboard::DeviceRefusal::Limit),
        "the server API counts the waiting device"
    );
    assert_eq!(
        e.session.current_revision(),
        revision,
        "a refusal commits nothing"
    );
    assert_eq!(e.layout().devices(Panel::Disk).len(), MAX_EXPANDED_DEVICES);
    assert_eq!(
        e.layout().with_device(Panel::Disk, "disk:8:112:8"),
        Err(AddRefusal::Limit)
    );
    assert_eq!(e.device_series(Panel::Disk).len(), 2 * 7);
    assert_eq!(e.series(Panel::Disk).len(), 2);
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
        assert!(
            e.device_series(Panel::Disk).is_empty(),
            "{what}: nothing shown yet"
        );
        assert_eq!(e.series(Panel::Disk).len(), 2, "{what}: the aggregates");
        assert_described(&e);
    }
    e.refresh_at(4 * SECOND);
    assert!(waiting(&e).is_empty());
    assert_eq!(e.device_labels(Panel::Disk), ["read sdb", "write sdb"]);
    assert_described(&e);
}

/// Verification round 2, W3: a sample re-sends no control whose value did
/// not change. Over idle samples, in the default layout and fully expanded
/// with a device selected in each table, the samples' transactions set no
/// layout button, no window control and no description.
#[test]
fn idle_samples_resend_no_unchanged_control() {
    let mut controls: Vec<NodeId> = PANEL_BUTTONS.iter().map(|(node, _)| *node).collect();
    controls.extend([
        PANEL_LAYOUT,
        window::GRAPHS_TOGGLE,
        srui_process_explorer::chrome::TB_GRAPHS,
        srui_process_explorer::chrome::TB_INSPECTOR,
        srui_process_explorer::chrome::MV_INSPECTOR,
        window::FILTER_BAR_TOGGLE,
        window::FILTER_BAR_DONE,
    ]);
    controls.extend(Panel::ALL.map(|panel| window::card(panel).info));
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
    e.select_disk("sda");
    e.select_interface("eth0");
    assert_eq!(e.device_series(Panel::Disk).len(), 2);
    assert_eq!(e.device_series(Panel::Network).len(), 2);
    assert_idle(&mut e, 10, "fully expanded");
}
