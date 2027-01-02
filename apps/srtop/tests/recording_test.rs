//! PX-073-G20 acceptance in process: recording the processes the user chose,
//! in the dashboard's window (window-chrome.md §12; dashboard.md §§6.5, 7), on
//! a scripted host under a fake clock. Every command goes the way a client's
//! does: an event of a control, admitted by the session.

use srui_process_explorer::actions::{ActionGate, ActionMode, DryRunExecutor, ProcessActions};
use srui_process_explorer::chrome::{
    Sheet, CM_TABLE, CM_TREE, MENU_PROCESS, MV_COLUMN_CPU, MV_COLUMN_PID, MV_USER_THREADS,
    TERMINATE_ITEMS,
};
use srui_process_explorer::dashboard::{DRILL_GRAPH, FIRST_MODEL, MODELS_PER_GRAPH};
use srui_process_explorer::history::{
    History, HistoryConfig, Recording, RecordingId, MAX_RECORDINGS, MAX_RECORDINGS_BYTES,
};
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::recorded::{self, *};
use srui_process_explorer::refresh::{lock_view, CommandOf, ProcessView, SharedView, MOVED_GUARD};
use srui_process_explorer::saved_views::{SavedViews, SharedSavedViews};
use srui_process_explorer::settings_file::SettingsStore;
use srui_process_explorer::source::*;
use srui_process_explorer::window::{self, Page};
use srui_process_explorer::*;
use srui_sdk::metrics::{GapReason, Reading};
use srui_sdk::{
    CommitValidator, EnumToken, ItemId, ModelId, NodeId, Operation, PropertyRef, TypeRef, Value,
    Visibility, ACTIVATE, TEXT, VALUE_CHANGED,
};
use srui_semantic_tree::{EditSeq, Event as DomainEvent, SemanticStore, StoreError};
use srui_sessiond::{EventOutcome, Session};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

const SOURCE: &str = "recording-fixture";
const ALICE: &[u8] = b"px073g20-alice";
const BOB: &[u8] = b"px073g20-bob";
/// 14:00:00 UTC.
const EPOCH: u64 = 1_800_021_600;
const SECOND: u64 = 1_000;

#[derive(Debug)]
struct FakeClock(Mutex<Duration>);

impl MonotonicClock for FakeClock {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
}

/// Refuses every commit with an operation on one of these nodes or models.
#[derive(Debug, Default)]
struct Refuse(Mutex<Vec<u64>>);

impl CommitValidator for Refuse {
    fn check(
        &self,
        _: &SemanticStore,
        ops: &[Operation],
        _: &SemanticStore,
    ) -> Result<(), StoreError> {
        let refused = self.0.lock().unwrap();
        let named = |op: &Operation| match op {
            Operation::SetProperty { id, .. } => Some(id.get()),
            Operation::ModelInsert { id, .. } | Operation::ModelUpdate { id, .. } => Some(id.get()),
            _ => None,
        };
        if ops.iter().filter_map(named).any(|id| refused.contains(&id)) {
            return Err(StoreError::OperationError("refused by the test".into()));
        }
        Ok(())
    }
}

/// Every move of a node, and under which parent.
#[derive(Debug, Default)]
struct Moves(Mutex<Vec<(NodeId, Option<NodeId>)>>);

impl CommitValidator for Moves {
    fn check(
        &self,
        _: &SemanticStore,
        ops: &[Operation],
        _: &SemanticStore,
    ) -> Result<(), StoreError> {
        for op in ops {
            if let Operation::MoveNode {
                id, new_parent_id, ..
            } = op
            {
                self.0.lock().unwrap().push((*id, *new_parent_id));
            }
        }
        Ok(())
    }
}

/// Every node of the Recorded page.
fn recorded_nodes() -> impl Iterator<Item = NodeId> {
    (FIRST_NODE.get()..=LAST_NODE.get())
        .map(NodeId::new)
        .filter(|node| recorded::is_node(*node))
}

/// The processes running now: PID, creation token, name.
#[derive(Default)]
struct Host {
    running: BTreeMap<u32, (String, String)>,
    /// Threads: the PID of each one's process, its TID and its name.
    threads: Vec<(u32, u32, String)>,
    collect: bool,
    scans: u64,
    unreadable: bool,
    /// Whether the scans cannot read which host this is.
    nameless: bool,
    /// The CPU ticks of a second of these processes, whatever the scan.
    ticks: BTreeMap<u32, u64>,
    /// How many seconds a share is measured over, where that is not one.
    measured: Option<u64>,
    /// Whether a scan only reads the counters a share is measured from.
    warming: bool,
    /// The resident bytes of these processes.
    resident: BTreeMap<u32, u64>,
}

impl Host {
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

    fn start(&mut self, pid: u32, token: &str, name: &str) {
        self.running.insert(pid, (token.into(), name.into()));
    }

    fn end(&mut self, pid: u32) {
        self.running.remove(&pid);
    }
}

impl ProcessSource for Host {
    fn status_text(&self) -> &str {
        "Read-only · Recording fixture"
    }

    fn accounts(&self) -> srui_process_explorer::owner::Accounts {
        srui_process_explorer::owner::Accounts::fixed(1001, &[(0, "root"), (1001, "alice")])
    }

    fn collect_threads(&mut self, on: bool) {
        self.collect = on;
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let scan = self.scans;
        self.scans += 1;
        let measured = self.measured.unwrap_or(1);
        let mut records: Vec<ProcessRecord> = if self.unreadable {
            Vec::new()
        } else {
            self.running
                .iter()
                .map(|(pid, (token, name))| ProcessRecord {
                    state: STATE_NOT_COLLECTED,
                    kind: KIND_NOT_COLLECTED,
                    lineage: Lineage::new(u32::from(*pid != 1), u64::from(*pid)),
                    owner: Observed::Known(if *pid < 400 { 1001 } else { 0 }),
                    key: Self::key(*pid, token),
                    display_name: DisplayName::from(name.as_str()),
                    resident: Observed::Known(
                        self.resident
                            .get(pid)
                            .copied()
                            .unwrap_or(u64::from(*pid) << 12),
                    ),
                    cpu: if self.warming {
                        CpuUsage::WarmingUp
                    } else {
                        CpuUsage::Measured(CpuInterval {
                            ticks: measured
                                * self
                                    .ticks
                                    .get(pid)
                                    .copied()
                                    .unwrap_or((u64::from(*pid) + scan) % 60),
                            ticks_per_second: 100,
                            elapsed: Duration::from_secs(measured),
                        })
                    },
                })
                .collect()
        };
        let mut read = ThreadRecords::with_limit(16);
        for (pid, tid, name) in &self.threads {
            let Some(process) = records
                .iter()
                .find(|record| record.key.pid == Observed::Known(*pid))
            else {
                continue;
            };
            let mut thread = process.clone();
            thread.key.thread = Some(ThreadIdentity {
                tid: *tid,
                creation: CreationToken::Opaque(format!("t{tid}")),
            });
            thread.kind = Observed::Known(TaskKind::Thread);
            thread.display_name = DisplayName::from(name.as_str());
            read.records.push(thread);
        }
        if self.nameless {
            for record in records.iter_mut().chain(&mut read.records) {
                record.key.host = Observed::Missing(MissingReason::Unavailable);
            }
        }
        ProcessSnapshot {
            source: SourceId(SOURCE.into()),
            sampled_at: SnapshotTime(UNIX_EPOCH + Duration::from_secs(EPOCH + scan)),
            records,
            vanished: 0,
            threads: if self.threads.is_empty() {
                ThreadScan::NotProvided
            } else if self.collect {
                ThreadScan::Read(read)
            } else {
                ThreadScan::NotRequested
            },
            capped: CappedRecords::none(),
            completeness: if self.unreadable {
                Completeness::from_scan(
                    SkippedRecords::unenumerable(),
                    vec![EnumerationIssue {
                        scope: IssueScope::Root,
                        reason: MissingReason::Denied,
                        detail: "the process list could not be read".into(),
                    }],
                )
            } else {
                Completeness::Complete
            },
            system: SystemSample::not_provided(),
        }
    }
}

struct Explorer {
    session: Arc<Session>,
    view: SharedView,
    host: Host,
    clock: Arc<FakeClock>,
    refuse: Arc<Refuse>,
    moves: Arc<Moves>,
    seq: BTreeMap<Vec<u8>, u64>,
    at: u64,
}

impl Explorer {
    /// The window with the processes 1 (init) and 300 to 305 (`worker-300` …)
    /// and a history window of `seconds`.
    fn with_window(seconds: u64) -> Self {
        let mut host = Host::default();
        host.start(1, "i", "init");
        for pid in 300..306 {
            host.start(pid, "first", &format!("worker-{pid}"));
        }
        Self::on(host, seconds)
    }

    /// The window on `host`.
    fn on(mut host: Host, seconds: u64) -> Self {
        let session = Arc::new(Session::mint());
        let refuse = Arc::new(Refuse::default());
        session.add_commit_validator(Arc::clone(&refuse) as Arc<dyn CommitValidator>);
        let moves = Arc::new(Moves::default());
        session.add_commit_validator(Arc::clone(&moves) as Arc<dyn CommitValidator>);
        let clock = Arc::new(FakeClock(Mutex::new(Duration::ZERO)));
        let (view, _) = ProcessView::start(&session, &mut host).unwrap();
        let mut view = view.with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
        view.enable_history_with(
            &session,
            History::new(
                HistoryConfig::new(Duration::from_secs(seconds)).unwrap(),
                Recording::new(
                    RecordingId::new(0x0720),
                    UNIX_EPOCH + Duration::from_secs(EPOCH),
                    Duration::ZERO,
                ),
            ),
        )
        .unwrap();
        let view: SharedView = Arc::new(Mutex::new(view));
        install_dashboard(&session, &view).unwrap();
        install_sort_handlers(&session, &view);
        install_filter_handlers(&session, &view);
        install_sampling_handlers(&session, &view);
        install_view_handlers(&session, &view);
        install_owner_handlers(&session, &view);
        install_thread_handlers(&session, &view);
        install_tag_handlers(&session, &view);
        install_inspector(&session, &view, None);
        let gate = ActionGate::new(
            ActionMode::DryRun,
            Arc::new(DryRunExecutor::default()) as Arc<dyn ProcessActions>,
        );
        install_actions(&session, &view, &Arc::new(Mutex::new(gate))).unwrap();
        Self {
            session,
            view,
            host,
            clock,
            refuse,
            moves,
            seq: BTreeMap::new(),
            at: 0,
        }
    }

    fn start() -> Self {
        Self::with_window(900)
    }

    fn set_clock(&mut self, ms: u64) {
        self.at = ms;
        *self.clock.0.lock().unwrap() = Duration::from_millis(ms);
    }

    /// One scan at `second`.
    fn scan(&mut self, second: u64) {
        self.set_clock(second * SECOND);
        lock_view(&self.view)
            .refresh(&self.session, &mut self.host)
            .unwrap();
    }

    /// The time is `ms` and no sample comes: the refresh loop's deadline timer
    /// fires, as it does where [`ProcessView::dashboard_stale_due`] is over.
    fn tick(&mut self, ms: u64) {
        self.set_clock(ms);
        let mut view = lock_view(&self.view);
        assert!(view.dashboard_stale_due().is_some(), "the timer is armed");
        view.dashboard_timer_fired(&self.session);
    }

    /// Long enough for a button that came up or moved to be enabled, by the
    /// refresh loop's timer.
    fn settle(&mut self) {
        self.set_clock(self.at + u64::try_from(MOVED_GUARD.as_millis()).unwrap());
        lock_view(&self.view).dashboard_timer_fired(&self.session);
    }

    /// An activation by a client that had applied `observed`.
    fn press(&mut self, observed: u64, node: NodeId) {
        self.event(ALICE, observed, node, ACTIVATE, Vec::new())
            .expect("admitted");
    }

    fn scans(&mut self, seconds: std::ops::RangeInclusive<u64>) {
        for second in seconds {
            self.scan(second);
        }
    }

    /// An event of `client`, who had applied `observed`.
    fn event(
        &mut self,
        client: &[u8],
        observed: u64,
        node: NodeId,
        event: TypeRef,
        arguments: Vec<(PropertyRef, Value)>,
    ) -> Result<EventOutcome, String> {
        let seq = self.seq.entry(client.to_vec()).or_default();
        *seq += 1;
        let wire = DomainEvent::new(
            None,
            *seq,
            format!("px073g20-{}-{seq}", String::from_utf8_lossy(client)),
            observed,
            node,
            event,
            arguments,
        )
        .with_client_instance_id(client.to_vec())
        .to_wire();
        self.session
            .process_event(&wire)
            .map_err(|error| format!("{error:?}"))
    }

    fn click_as(&mut self, client: &[u8], node: NodeId) {
        let observed = self.session.current_revision();
        let outcome = self
            .event(client, observed, node, ACTIVATE, Vec::new())
            .expect("admitted");
        assert!(
            matches!(outcome, EventOutcome::Processed { .. }),
            "{node:?}: {outcome:?}"
        );
    }

    fn click(&mut self, node: NodeId) {
        self.click_as(ALICE, node);
    }

    /// Whether an activation of `node` is refused before any handler.
    fn refused(&mut self, node: NodeId) -> bool {
        let observed = self.session.current_revision();
        !matches!(
            self.event(ALICE, observed, node, ACTIVATE, Vec::new()),
            Ok(EventOutcome::Processed { .. })
        )
    }

    fn select_in(&mut self, collection: NodeId, item: ItemId) {
        let observed = self.session.current_revision();
        self.select_as(ALICE, observed, collection, item);
    }

    fn select_as(&mut self, client: &[u8], observed: u64, collection: NodeId, item: ItemId) {
        self.event(
            client,
            observed,
            collection,
            TypeRef::EVENT_SELECTION_CHANGED,
            vec![(PropertyRef::VALUE, Value::ItemId(item))],
        )
        .expect("admitted");
    }

    fn select(&mut self, pid: u32) {
        self.select_by(ALICE, pid);
    }

    /// `client`, whose window shows everything there is, selects `pid`.
    fn select_by(&mut self, client: &[u8], pid: u32) {
        let (table, tree) = (self.row(MODEL, pid), self.row(TREE_MODEL, pid));
        let (collection, row) = match (table, tree) {
            (Some(row), _) => (TABLE, row),
            (None, Some(row)) => (TREE, row),
            (None, None) => panic!("PID {pid} is listed"),
        };
        let observed = self.session.current_revision();
        self.select_as(client, observed, collection, row.0);
    }

    /// Alice has the list show only what matches `text`, in the next words she
    /// types.
    fn filter(&mut self, text: &str) {
        let observed = self.session.current_revision();
        let seq = self.seq.entry(ALICE.to_vec()).or_default();
        *seq += 1;
        let edit = DomainEvent::text_edit(
            *seq,
            format!("px073g20-filter-{seq}"),
            observed,
            FILTER_INPUT.get(),
            text,
            EditSeq::new(*seq).unwrap(),
        )
        .with_client_instance_id(ALICE.to_vec())
        .to_wire();
        self.session.process_event(&edit).unwrap();
    }

    /// `client` collapses or expands `pid` in the tree.
    fn disclose(&mut self, client: &[u8], pid: u32, expanded: bool) {
        let item = self.row(TREE_MODEL, pid).expect("it is in the tree").0;
        lock_view(&self.view)
            .expansion_changed(&self.session, client, TREE, item, expanded)
            .unwrap();
    }

    fn headings(&self, node: NodeId) -> Vec<Value> {
        match self.property(node, PropertyRef::COLUMNS) {
            Some(Value::List(headings)) => headings,
            other => panic!("{other:?}"),
        }
    }

    fn said(&self) -> String {
        self.text(window::STATUS_LEFT)
    }

    /// Selects `pid` and starts recording it above its graphs.
    fn record(&mut self, pid: u32) {
        self.select(pid);
        assert_eq!(self.label(RECORD_BUTTON), "Start Recording");
        self.click(RECORD_BUTTON);
        assert_eq!(self.label(RECORD_BUTTON), "Stop Recording", "PID {pid}");
    }

    /// The row of `pid` in `model`: its item and its cells.
    fn row(&self, model: ModelId, pid: u32) -> Option<(ItemId, Vec<Value>)> {
        self.session.with_store(|store| {
            store
                .get_model(model)
                .unwrap()
                .items
                .values()
                .find_map(|item| match &item.value {
                    Value::List(cells) if cells[0] == Value::UnsignedInt(u64::from(pid)) => {
                        Some((item.item_id, cells.clone()))
                    }
                    _ => None,
                })
        })
    }

    /// The PIDs whose row in `model` has the recording mark, with every other
    /// row's mark empty and every mark in its place before the name.
    fn marked(&self, model: ModelId) -> Vec<u32> {
        let rows: Vec<Vec<Value>> = self.session.with_store(|store| {
            store
                .get_model(model)
                .unwrap()
                .items
                .values()
                .map(|item| match &item.value {
                    Value::List(cells) => cells.clone(),
                    other => panic!("{other:?}"),
                })
                .collect()
        });
        assert!(!rows.is_empty());
        let mut marked = Vec::new();
        for cells in rows {
            let pid = match cells[0] {
                Value::UnsignedInt(pid) => pid as u32,
                ref other => panic!("{other:?}"),
            };
            match cells[1].as_string() {
                Some(MARK_CELL) => marked.push(pid),
                Some("") => {}
                other => panic!("PID {pid}: {other:?}"),
            }
        }
        marked.sort_unstable();
        marked
    }

    fn property(&self, node: NodeId, property: PropertyRef) -> Option<Value> {
        self.session.with_store(|store| {
            store
                .get_node(node)
                .unwrap_or_else(|| panic!("{node:?} exists"))
                .get_property(property)
                .cloned()
        })
    }

    fn string(&self, node: NodeId, property: PropertyRef) -> String {
        match self.property(node, property) {
            Some(Value::String(text)) => text,
            other => panic!("{node:?} {property:?}: {other:?}"),
        }
    }

    fn text(&self, node: NodeId) -> String {
        self.string(node, TEXT)
    }

    fn label(&self, node: NodeId) -> String {
        self.string(node, PropertyRef::LABEL)
    }

    fn help(&self, node: NodeId) -> String {
        self.string(node, PropertyRef::ACCESSIBLE_DESCRIPTION)
    }

    fn enabled(&self, node: NodeId) -> bool {
        self.property(node, PropertyRef::ENABLED) != Some(Value::Bool(false))
    }

    fn visible(&self, node: NodeId) -> bool {
        self.property(node, PropertyRef::VISIBILITY)
            != Some(Value::from(EnumToken::from(Visibility::Collapsed)))
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.session.with_store(|store| {
            store
                .children_of(node)
                .map(<[NodeId]>::to_vec)
                .unwrap_or_default()
        })
    }

    /// The Recorded page's rows as they are shown: of each its place, name,
    /// state, newest values (empty: not shown) and the one button it has.
    fn entries(&self) -> Vec<(usize, String, String, String, &'static str)> {
        self.slots()
            .into_iter()
            .map(|slot| {
                let ids = recorded::entry(slot);
                let button = match (self.visible(ids.stop), self.visible(ids.remove)) {
                    (true, false) => "Stop",
                    (false, true) => "Remove",
                    both => panic!("{both:?}"),
                };
                let (cpu, resident) = (self.text(ids.cpu.now), self.text(ids.resident.now));
                (
                    slot,
                    self.text(ids.name),
                    self.text(ids.state),
                    if cpu == resident {
                        cpu
                    } else {
                        format!("{cpu} · {resident}")
                    },
                    button,
                )
            })
            .collect()
    }

    /// The places whose rows are shown, from the top.
    fn slots(&self) -> Vec<usize> {
        self.children(RECORDED_ENTRIES)
            .into_iter()
            .filter(|row| self.visible(*row))
            .filter_map(|row| (0..MAX_RECORDINGS).find(|slot| recorded::entry(*slot).row == row))
            .collect()
    }

    /// The graphs' slots of place `slot`: CPU, resident memory.
    fn graph_slots(slot: usize) -> [u64; 2] {
        [8, 9].map(|first| first + 2 * slot as u64)
    }

    /// The lines of the graph in `slot` of the dashboard's: each one's label
    /// and items.
    fn lines(&self, slot: u64) -> Vec<(String, Vec<(u64, Reading)>)> {
        self.session.with_store(|store| Self::lines_in(store, slot))
    }

    fn lines_in(store: &SemanticStore, slot: u64) -> Vec<(String, Vec<(u64, Reading)>)> {
        use srui_sdk::metrics::props;
        let first = FIRST_MODEL + slot * MODELS_PER_GRAPH;
        {
            let set = store.get_model(ModelId::new(first)).unwrap();
            (0..set.item_count())
                .map(|index| {
                    let item = set.get_item_by_index(index).unwrap();
                    let held = |local: u32| {
                        item.properties
                            .iter()
                            .find(|(property, _)| property.local_id == local)
                            .map(|(_, value)| value.clone())
                    };
                    let label = match held(props::SERIES_LABEL) {
                        Some(Value::String(label)) => label,
                        other => panic!("{other:?}"),
                    };
                    let model = match held(props::SAMPLES_MODEL) {
                        Some(Value::UnsignedInt(model)) => ModelId::new(model),
                        other => panic!("{other:?}"),
                    };
                    let samples = store.get_model(model).unwrap();
                    let items = (0..samples.item_count())
                        .map(|index| {
                            let item = samples.get_item_by_index(index).unwrap();
                            let reading = match item.value {
                                Value::Float64(value) => Reading::Sample(value),
                                Value::UnsignedInt(code) => {
                                    Reading::Gap(GapReason::from_code(code).unwrap())
                                }
                                ref other => panic!("{other:?}"),
                            };
                            (item.item_id.get(), reading)
                        })
                        .collect();
                    (label, items)
                })
                .collect()
        }
    }

    /// The CPU line of each row of the Recorded page, by its process's name.
    fn recorded(&self) -> Vec<(String, Vec<(u64, Reading)>)> {
        self.slots()
            .into_iter()
            .filter_map(|slot| {
                let [mut cpu, mut resident] =
                    Self::graph_slots(slot).map(|graph| self.lines(graph));
                assert!(
                    cpu.len() <= 1 && resident.len() == cpu.len(),
                    "one line in each graph"
                );
                let ((cpu, a), (resident, b)) = (cpu.pop()?, resident.pop()?);
                assert_eq!([&*cpu, &*resident], ["CPU", "Resident"]);
                let name = self.text(recorded::entry(slot).name);
                assert_eq!(
                    a.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
                    b.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
                    "{name}: on one time axis"
                );
                Some((name, a))
            })
            .collect()
    }

    /// The rows of the table that stands in for a graph.
    fn rows(&self, fallback: NodeId) -> Vec<Vec<String>> {
        let model = match self.property(fallback, PropertyRef::MODEL_REF) {
            Some(Value::UnsignedInt(model)) => ModelId::new(model),
            other => panic!("{other:?}"),
        };
        self.session.with_store(|store| {
            let model = store.get_model(model).unwrap();
            (0..model.item_count())
                .map(
                    |index| match &model.get_item_by_index(index).unwrap().value {
                        Value::List(cells) => cells
                            .iter()
                            .map(|cell| cell.as_string().unwrap().to_string())
                            .collect(),
                        other => panic!("{other:?}"),
                    },
                )
                .collect()
        })
    }

    /// The top of a graph's `share` axis.
    fn axis_top(&self, graph: NodeId) -> f64 {
        use srui_sdk::metrics::props;
        let ns = lock_view(&self.view).dashboard().unwrap().namespace();
        match self.property(graph, ns.prop(props::PRIMARY_AXIS)) {
            Some(Value::Record(axis)) => axis
                .properties
                .iter()
                .find(|held| held.property.local_id == props::RANGE_MAX)
                .and_then(|held| match held.value {
                    Value::Float64(top) => Some(top),
                    _ => None,
                })
                .expect("a stated top"),
            other => panic!("{other:?}"),
        }
    }

    /// The selected process's CPU line, if it has one.
    fn live(&self) -> Option<Vec<(u64, Reading)>> {
        let mut lines = self.lines(4);
        assert!(lines.len() <= 1);
        lines.pop().map(|(_, items)| items)
    }
}

/// The offsets of the samples of `items`, in seconds.
fn sampled(items: &[(u64, Reading)]) -> Vec<u64> {
    items
        .iter()
        .filter(|(_, reading)| matches!(reading, Reading::Sample(_)))
        .map(|(at, _)| at / SECOND)
        .collect()
}

/// Rule 1: selecting a process shows its graphs from then on, and records
/// nothing; selecting another ends them.
#[test]
fn a_selected_process_is_shown_live_and_is_not_recorded() {
    let mut e = Explorer::start();
    assert!(e.live().is_none());
    e.scans(1..=3);
    e.select(300);
    e.scans(4..=6);
    assert_eq!(
        sampled(&e.live().unwrap()),
        [4, 5, 6],
        "from the selection on"
    );
    assert_eq!(e.text(window::HISTORY_HEADING), "Last 15 minutes");
    assert_eq!(e.text(window::HISTORY_CAPTION), "Live: not recorded.");
    assert_eq!(e.label(RECORD_BUTTON), "Start Recording");
    assert!(e.enabled(RECORD_BUTTON));
    assert!(lock_view(&e.view)
        .history()
        .unwrap()
        .recordings()
        .is_empty());
    assert!(e.marked(MODEL).is_empty());
    assert_eq!(
        e.label(window::PAGE_RECORDED),
        "Recorded",
        "no number at zero"
    );
    assert!(e.visible(window::PAGE_RECORDED) && e.visible(RECORDED_EMPTY));
    assert!(!e.visible(RECORDED_FIGURE) && e.recorded().is_empty());

    // The graphs' own words say the same.
    let words = |e: &Explorer| e.string(DRILL_GRAPH, PropertyRef::VALUE_DESCRIPTION);
    assert!(
        words(&e).ends_with("live since 14:00:04 UTC, not recorded"),
        "{}",
        words(&e)
    );

    // Another: the first one's graphs end, and coming back starts anew.
    e.select(301);
    e.scan(7);
    assert_eq!(sampled(&e.live().unwrap()), [7]);
    e.select(300);
    e.scan(8);
    assert_eq!(sampled(&e.live().unwrap()), [8]);
    let view = lock_view(&e.view);
    let history = view.history().unwrap();
    assert_eq!(history.processes().len(), 1, "one live process");
    assert!(history.recordings().is_empty());
    drop(view);
    // It ends: nothing of it was recorded, and "live" is no longer said.
    e.host.end(300);
    e.scan(9);
    assert_eq!(
        e.text(window::HISTORY_CAPTION),
        "Not recorded. The process ended at 14:00:09 UTC."
    );
    assert!(!e.enabled(RECORD_BUTTON));
    assert!(e.entries().is_empty());
    assert!(words(&e).contains("exited"));
}

/// Rules 2, 3 and 5: starting keeps what the live graphs show, marks the
/// process in the list and the tree, and puts it on the page; the one control
/// says the same in its four places.
#[test]
fn starting_keeps_the_live_graphs_marks_the_row_and_fills_the_page() {
    let mut e = Explorer::start();
    e.select(300);
    e.scans(1..=5);
    let live = e.live().unwrap();
    for control in RECORD_CONTROLS {
        assert_eq!(e.label(control), "Start Recording", "{control:?}");
        assert!(e.enabled(control) && e.visible(control), "{control:?}");
    }
    assert!(e.children(CM_TABLE).first() == Some(&CT_RECORD));
    assert!(e.children(CM_TREE).first() == Some(&CR_RECORD));
    assert!(e.children(MENU_PROCESS).contains(&MP_RECORD));
    // From the row's context menu.
    e.click(CT_RECORD);
    assert_eq!(e.recorded(), [("worker-300".to_string(), live.clone())]);
    assert_eq!(
        e.live().unwrap(),
        live,
        "nothing of the live graphs is lost"
    );
    assert!(e
        .string(DRILL_GRAPH, PropertyRef::VALUE_DESCRIPTION)
        .ends_with("recorded since 14:00:01 UTC"));
    for control in RECORD_CONTROLS {
        assert_eq!(e.label(control), "Stop Recording", "{control:?}");
        assert!(e.enabled(control));
    }
    assert_eq!(
        e.text(window::HISTORY_CAPTION),
        "Recording since 14:00:01 UTC."
    );
    assert_eq!(e.marked(MODEL), [300]);
    assert_eq!(e.label(window::PAGE_RECORDED), "Recorded 1");
    assert!(!e.visible(RECORDED_EMPTY) && e.visible(RECORDED_FIGURE));
    assert_eq!(
        e.entries(),
        [(
            0,
            "worker-300".to_string(),
            "🔴 Recording since 14:00 UTC".to_string(),
            "5.0% · 1.2 MiB".to_string(),
            "Stop"
        )]
    );
    // The mark column is named while something is in it, like the tag column:
    // the cell is a symbol, and its heading is the word for it.
    assert_eq!(e.headings(TABLE)[1], Value::from(MARK_HEADING));
    assert!(!MARK_CELL.chars().any(char::is_alphanumeric));
    assert!(MARK_HEADING.chars().all(char::is_alphabetic));
    // The tree shows the same.
    let observed = e.session.current_revision();
    e.event(
        ALICE,
        observed,
        srui_process_explorer::chrome::MV_TREE,
        VALUE_CHANGED,
        vec![(PropertyRef::VALUE, Value::Bool(true))],
    )
    .unwrap();
    assert_eq!(e.marked(TREE_MODEL), [300]);
    assert_eq!(e.headings(TREE)[1], Value::from(MARK_HEADING));
    // Stopped, from the Process menu: the heading and the mark go together.
    e.click(MP_RECORD);
    assert!(e.marked(TREE_MODEL).is_empty());
    assert_eq!(e.headings(TREE)[1], Value::from(""));
    assert_eq!(e.headings(TABLE)[1], Value::from(""));
}

/// Rule 4: a recording goes on whatever is selected, sorted, filtered or shown,
/// and with no client attached: nothing here knows of one.
#[test]
fn a_recording_goes_on_whatever_is_selected_sorted_or_filtered() {
    let mut e = Explorer::start();
    e.record(300);
    e.scan(1);
    e.select(301);
    e.scan(2);
    e.click(SORT_NAME);
    e.scan(3);
    // Filtered out of the list altogether.
    e.filter("worker-30[1]");
    e.scan(4);
    assert!(e.row(MODEL, 300).is_none(), "filtered out");
    e.click(srui_process_explorer::OWNER_MINE);
    e.scans(5..=8);
    assert_eq!(sampled(&e.recorded()[0].1), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(e.entries()[0].2, "🔴 Recording since 14:00 UTC");
    // A scan that fails is a gap of the recording too, never a value.
    e.host.unreadable = true;
    e.scan(9);
    assert_eq!(
        e.recorded()[0].1.last(),
        Some(&(9_000, Reading::Gap(GapReason::CollectorError)))
    );
    assert_eq!(e.entries()[0].3, "Error");
    e.host.unreadable = false;
    e.scan(10);
    assert_eq!(sampled(&e.recorded()[0].1).last(), Some(&10));
}

/// Rule 4: Stop adds no more values and removes the dot; what was recorded
/// stays. The live graphs of a process still selected go on without a break,
/// and starting again continues its recording after the time nothing was.
#[test]
fn stopping_keeps_what_was_recorded_and_starting_again_continues_it() {
    let mut e = Explorer::start();
    e.record(300);
    e.scans(1..=3);
    e.click(RECORD_BUTTON);
    assert_eq!(e.label(RECORD_BUTTON), "Start Recording");
    assert_eq!(e.text(window::HISTORY_CAPTION), "Live: not recorded.");
    assert!(e.marked(MODEL).is_empty());
    assert_eq!(
        e.entries(),
        [(
            0,
            "worker-300".to_string(),
            "Stopped 14:00:03 UTC".to_string(),
            String::new(),
            "Remove"
        )]
    );
    e.scans(4..=6);
    let stopped = e.recorded()[0].1.clone();
    assert_eq!(sampled(&stopped), [1, 2, 3]);
    // Its line ends with its last sample.
    assert_eq!(stopped.last().map(|(at, _)| *at), Some(3_000));
    assert_eq!(sampled(&e.live().unwrap()), [1, 2, 3, 4, 5, 6], "no break");
    assert_eq!(e.text(window::STATUS_LEFT), "7 processes · 1 selected");

    // Another is selected, and 300 again later: its live view is from then on.
    e.select(301);
    e.scans(7..=8);
    e.select(300);
    e.scans(9..=10);
    assert_eq!(sampled(&e.live().unwrap()), [9, 10]);
    e.click(RECORD_BUTTON);
    e.scan(11);
    let lines = e.recorded();
    assert_eq!(lines.len(), 1, "one recording of one process");
    assert_eq!(sampled(&lines[0].1), [1, 2, 3, 9, 10, 11]);
    assert!(
        lines[0]
            .1
            .contains(&(3_001, Reading::Gap(GapReason::Paused))),
        "the time nothing was recorded is a gap: {:?}",
        lines[0].1
    );
    assert_eq!(e.entries()[0].4, "Stop");
    assert_eq!(
        e.text(window::HISTORY_CAPTION),
        "Recording since 14:00:00 UTC."
    );
    // Stopped and started at once: no gap is invented.
    e.click(RECORD_BUTTON);
    e.click(RECORD_BUTTON);
    e.scan(12);
    assert_eq!(
        e.recorded()[0].1[6..],
        e.lines(4)[0].1[6..],
        "what the live graphs held"
    );
}

/// Rules 4 and 7: a process that ends stays, with the time it ended; a new
/// process under its PID is another instance and is not recorded.
#[test]
fn an_ended_process_stays_and_its_reused_pid_is_not_recorded() {
    let mut e = Explorer::start();
    e.record(300);
    e.scans(1..=3);
    // Ended and replaced between two scans.
    e.host.end(300);
    e.host.start(300, "second", "worker-300");
    e.scans(4..=6);
    assert_eq!(
        e.entries(),
        [(
            0,
            "worker-300".to_string(),
            "Ended 14:00:04 UTC".to_string(),
            String::new(),
            "Remove"
        )]
    );
    let ended = e.recorded()[0].1.clone();
    assert_eq!(sampled(&ended), [1, 2, 3], "nothing of the newcomer");
    assert_eq!(ended.last().map(|(at, _)| *at), Some(3_000));
    assert!(e.marked(MODEL).is_empty(), "the newcomer has no dot");
    // The ended one is still the selection: only a running process can be
    // recorded, and the control says so.
    assert!(!e.enabled(RECORD_BUTTON) && e.refused(RECORD_BUTTON));
    assert_eq!(e.help(RECORD_BUTTON), PROCESS_ENDED);
    assert_eq!(
        e.text(window::HISTORY_CAPTION),
        "Recorded until 14:00:04 UTC, when the process ended."
    );
    // The newcomer is recorded when the user starts it, in a row of its own.
    e.record(300);
    e.scan(7);
    assert_eq!(e.marked(MODEL), [300]);
    let lines = e.recorded();
    assert_eq!(lines.len(), 2);
    assert_eq!(sampled(&lines[0].1), [1, 2, 3]);
    assert_eq!(sampled(&lines[1].1), [7]);
    assert_eq!(e.label(window::PAGE_RECORDED), "Recorded 2");
}

/// What the window says at the limit: at the button, its help and the menus.
const FULL: &str =
    "4 of 4 recordings in use. Remove one on the Recorded page to record this process.";

/// Rule 6: at most four, stopped and ended ones included; the fifth is refused
/// with the reason and what to do, and nothing is dropped to make room. The
/// reason is the line under the button, in the same words.
#[test]
fn a_fifth_recording_is_refused_and_nothing_is_dropped() {
    let mut e = Explorer::start();
    for pid in 300..304 {
        e.record(pid);
    }
    e.scans(1..=2);
    e.select(300);
    e.click(RECORD_BUTTON);
    e.host.end(301);
    e.scan(3);
    e.select(304);
    e.scan(4);
    let held = |e: &Explorer| -> Vec<(String, &'static str)> {
        e.entries()
            .into_iter()
            .map(|(_, name, _, _, button)| (name, button))
            .collect()
    };
    let four = [
        ("worker-300".to_string(), "Remove"),
        ("worker-301".to_string(), "Remove"),
        ("worker-302".to_string(), "Stop"),
        ("worker-303".to_string(), "Stop"),
    ];
    assert_eq!(held(&e), four);
    assert_eq!(e.label(window::PAGE_RECORDED), "Recorded 4 of 4");
    for control in RECORD_CONTROLS {
        assert_eq!(e.label(control), "Start Recording");
        if control != RECORD_BUTTON {
            // What a menu says first may be of the process selected before.
            assert!(e.enabled(control), "{control:?}");
            e.click(control);
            assert_eq!(e.text(window::STATUS_LEFT), all_held(), "{control:?}");
        } else {
            assert!(!e.enabled(control) && e.refused(control), "{control:?}");
        }
        assert_eq!(e.help(control), FULL, "{control:?}");
    }
    assert_eq!(e.text(window::HISTORY_CAPTION), FULL);
    // Asked past the control: still refused.
    let revision = e.session.current_revision();
    assert!(!lock_view(&e.view)
        .request_recording(&e.session, ALICE, revision, CommandOf::Inspector)
        .unwrap());
    assert_eq!(held(&e), four);
    // Three minutes on nothing has gone either.
    e.scans(5..=180);
    e.settle();
    assert_eq!(held(&e), four);
    // One removed: there is room, and the others keep their order.
    e.click(recorded::entry(1).remove);
    assert_eq!(e.label(window::PAGE_RECORDED), "Recorded 3");
    assert_eq!(e.text(window::HISTORY_CAPTION), "Live: not recorded.");
    assert_eq!(
        held(&e),
        [four[0].clone(), four[2].clone(), four[3].clone()]
    );
    assert!(e.enabled(RECORD_BUTTON));
    e.click(RECORD_BUTTON);
    assert_eq!(
        held(&e).last(),
        Some(&("worker-304".to_string(), "Stop")),
        "the newest is last, in the place that was free"
    );
    assert_eq!(e.entries().last().unwrap().0, 1);
    let names: Vec<String> = e.recorded().into_iter().map(|(label, _)| label).collect();
    assert_eq!(
        names,
        ["worker-300", "worker-302", "worker-303", "worker-304"],
        "each row's line is its own"
    );
}

/// Rule 4: a stopped or ended recording is kept whole until its end is older
/// than the window, at the edge and past it; one that goes on keeps the last
/// window of its samples.
#[test]
fn a_recording_leaves_once_its_end_is_older_than_the_window() {
    let mut e = Explorer::with_window(60);
    assert_eq!(
        e.text(RECORDED_NOTE),
        "Keeps the last 1 minute of up to 4 processes in srtop's memory. Nothing is written to \
         disk."
    );
    e.record(300);
    e.record(301);
    e.record(302);
    e.scans(1..=10);
    e.select(300);
    e.click(RECORD_BUTTON);
    e.host.end(301);
    e.scans(11..=70);
    // Stopped at 10 s, ended at the scan at 11 s. At 70 s the first is exactly
    // a window old.
    assert_eq!(e.entries().len(), 3);
    assert_eq!(sampled(&e.recorded()[0].1), (1..=10).collect::<Vec<_>>());
    assert_eq!(
        sampled(&e.recorded()[2].1).first(),
        Some(&10),
        "the one that goes on holds the last minute"
    );
    e.scan(71);
    assert_eq!(e.entries().len(), 2, "one second past the window");
    e.scan(72);
    let left = e.entries();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].1, "worker-302");
    assert_eq!(e.recorded().len(), 1);
    assert_eq!(e.label(window::PAGE_RECORDED), "Recorded 1");
}

/// A pause records a gap and no value, and the controls work in it; the place
/// of a recording that has grown too old meanwhile is free at once.
#[test]
fn recording_can_be_started_and_stopped_while_paused() {
    let mut e = Explorer::with_window(60);
    e.record(300);
    e.scans(1..=3);
    e.click(SAMPLING_PAUSE);
    assert_eq!(
        e.recorded()[0].1.last(),
        Some(&(3_001, Reading::Gap(GapReason::Paused)))
    );
    assert_eq!(
        e.entries()[0].3,
        "3.0% · 1.2 MiB",
        "a pause keeps the figures"
    );
    for pid in 301..304 {
        e.record(pid);
    }
    assert_eq!(e.marked(MODEL), [300, 301, 302, 303]);
    assert_eq!(e.entries()[3].3, "Not sampled", "no value is invented");
    e.select(300);
    e.click(RECORD_BUTTON);
    e.select(304);
    assert!(!e.enabled(RECORD_BUTTON));
    // Stopped at 3 s. Exactly a window later it is still there, and past it
    // the clock alone takes it from the list and the graphs and has Start
    // Recording offered again, with no sample.
    e.tick(63 * SECOND);
    assert_eq!(e.entries().len(), 4);
    assert!(!e.enabled(RECORD_BUTTON));
    e.tick(63 * SECOND + 1);
    let names: Vec<String> = e.entries().into_iter().map(|entry| entry.1).collect();
    assert_eq!(names, ["worker-301", "worker-302", "worker-303"]);
    assert_eq!(e.label(window::PAGE_RECORDED), "Recorded 3");
    assert_eq!(e.recorded().len(), 3);
    assert!(e.enabled(RECORD_BUTTON));
    e.click(RECORD_BUTTON);
    assert_eq!(e.marked(MODEL), [301, 302, 303, 304]);
    e.click(SAMPLING_PAUSE);
    e.scan(124);
    assert_eq!(sampled(&e.recorded()[0].1), [124]);
}

/// The second click of a double click: where Stop was there is now Remove, and
/// where a removed entry was the next one. It changes nothing.
#[test]
fn a_remove_that_has_only_just_come_up_is_not_applied() {
    let mut e = Explorer::start();
    e.record(300);
    e.record(301);
    e.scans(1..=2);
    e.settle();
    e.click(recorded::entry(0).stop);
    // Until it has stood long enough it is disabled, and says so like any
    // disabled button: no enabled one ignores a click.
    assert!(!e.enabled(recorded::entry(0).remove));
    assert!(e.refused(recorded::entry(0).remove));
    assert_eq!(e.entries().len(), 2, "the recording is still there");
    let guard = u64::try_from(MOVED_GUARD.as_millis()).unwrap();
    let stopped = e.at;
    e.tick(stopped + guard - 1);
    assert!(e.refused(recorded::entry(0).remove));
    assert_eq!(
        lock_view(&e.view).dashboard_stale_due(),
        Some(Duration::from_millis(1))
    );
    e.tick(stopped + guard);
    assert!(e.enabled(recorded::entry(0).remove));
    e.click(recorded::entry(0).remove);
    assert_eq!(e.entries().len(), 1);
    // Likewise where a process ended under the pointer.
    e.host.end(301);
    e.scan(3);
    assert!(e.refused(recorded::entry(1).remove));
    assert_eq!(e.entries().len(), 1);
    e.scan(4);
    e.click(recorded::entry(1).remove);
    assert!(e.entries().is_empty());
    assert!(e.visible(RECORDED_EMPTY));
}

/// And where a removed entry was, the next one's Stop comes up: the second
/// click of a double click on Remove does not stop it, whatever the client had
/// applied by then.
#[test]
fn a_stop_that_has_only_just_moved_is_not_applied() {
    let mut e = Explorer::start();
    e.record(300);
    e.record(301);
    e.scans(1..=2);
    e.click(recorded::entry(0).stop);
    e.scan(3);
    e.click(recorded::entry(0).remove);
    assert!(e.refused(recorded::entry(1).stop));
    assert_eq!(e.entries()[0].4, "Stop", "worker-301 is still recorded");
    e.settle();
    e.click(recorded::entry(1).stop);
    assert_eq!(e.entries()[0].4, "Remove");
}

/// The ordinary way to a process, over a slow connection: a right-click
/// selects its row, and the command is chosen before the window has srtop's
/// answer. Its report always comes first, so the command is for that row, in
/// each place, if the word it was chosen under is what applies to it; where it
/// is not, or the row cannot be recorded, the status bar says why.
#[test]
fn a_command_chosen_at_once_on_another_row_is_for_that_row() {
    let said = |e: &Explorer| e.text(window::STATUS_LEFT);
    for control in RECORD_CONTROLS {
        let mut e = Explorer::start();
        // Row 300 is selected; 301 is right-clicked and Start chosen.
        e.select(300);
        let seen = e.session.current_revision();
        let next = e.row(MODEL, 301).unwrap().0;
        e.select_as(ALICE, seen, TABLE, next);
        e.press(seen, control);
        assert_eq!(e.marked(MODEL), [301], "{control:?}");
        assert_eq!(said(&e), "7 processes · 1 selected");
        // Both recorded: Stop, chosen on the other one, is for it.
        e.record(300);
        let seen = e.session.current_revision();
        e.select_as(ALICE, seen, TABLE, next);
        e.press(seen, control);
        assert_eq!(e.marked(MODEL), [300], "{control:?}");
        // The word said of the row before does not apply to this one.
        e.select(300);
        let seen = e.session.current_revision();
        e.select_as(ALICE, seen, TABLE, next);
        e.press(seen, control);
        assert_eq!(e.marked(MODEL), [300], "{control:?}");
        assert_eq!(
            said(&e),
            "Nothing stopped: worker-301 (PID 301) is not being recorded."
        );
        let seen = e.session.current_revision();
        e.select(300);
        e.press(seen, control);
        assert_eq!(e.marked(MODEL), [300], "{control:?}");
        assert_eq!(said(&e), "worker-300 (PID 300) is being recorded already.");
    }
    // With nothing selected before, the menus offer it too.
    let mut e = Explorer::start();
    let seen = e.session.current_revision();
    for control in RECORD_CONTROLS {
        assert_eq!(e.enabled(control), control != RECORD_BUTTON, "{control:?}");
    }
    let first = e.row(MODEL, 300).unwrap().0;
    e.select_as(ALICE, seen, TABLE, first);
    e.press(seen, CT_RECORD);
    assert_eq!(e.marked(MODEL), [300]);
    // And beside the rows, where there is none to record, it says so.
    lock_view(&e.view)
        .select_item(&e.session, ALICE, None)
        .unwrap();
    e.click(CT_RECORD);
    assert_eq!(said(&e), NOTHING_SELECTED);
    // For ten seconds, by the clock, and until the next command that is
    // carried out.
    let refused = e.at;
    e.tick(refused + 9_999);
    assert_eq!(said(&e), NOTHING_SELECTED);
    e.tick(refused + 10_000);
    assert_eq!(said(&e), "7 processes · none selected");
    assert!(lock_view(&e.view).dashboard_stale_due().is_none());
    e.click(CT_RECORD);
    e.select(301);
    e.click(CT_RECORD);
    assert_eq!(said(&e), "7 processes · 1 selected");
}

/// Tags likewise: the command of a menu is for the row its window shows, and
/// what cannot be tagged is said in the status bar.
#[test]
fn a_tag_chosen_at_once_on_another_row_is_for_that_row() {
    use srui_process_explorer::chrome::{CT_TAG, CT_TAG_DESCENDANTS, TB_TAG};
    let tagged = |e: &Explorer| -> Vec<u32> {
        let tagged = |pid: &u32| match e.row(MODEL, *pid).unwrap().1.last() {
            Some(Value::String(cell)) => !cell.is_empty(),
            other => panic!("{other:?}"),
        };
        (300..306).filter(tagged).collect()
    };
    for control in [CT_TAG, TB_TAG, TAG_TOGGLE, CT_TAG_DESCENDANTS] {
        let mut e = Explorer::start();
        e.select(300);
        let seen = e.session.current_revision();
        let next = e.row(MODEL, 301).unwrap().0;
        e.select_as(ALICE, seen, TABLE, next);
        e.press(seen, control);
        assert_eq!(tagged(&e), [301], "{control:?}");
    }
    // Another client has selected another row since: still her own row.
    let mut e = Explorer::start();
    e.select(300);
    let others = e.row(MODEL, 301).unwrap().0;
    e.select_as(BOB, e.session.current_revision(), TABLE, others);
    e.click(CT_TAG);
    assert_eq!(tagged(&e), [300]);
    // The inspector's button says Untag of one process and not of the next.
    assert_eq!(e.label(TAG_TOGGLE), "Untag");
    let seen = e.session.current_revision();
    e.select(302);
    e.press(seen, TAG_TOGGLE);
    assert_eq!(tagged(&e), [300]);
    assert_eq!(
        e.text(window::STATUS_LEFT),
        "worker-302 (PID 302) is not tagged."
    );
    // A thread has no tag.
    e.host.threads.push((303, 3031, "helper".into()));
    lock_view(&e.view)
        .set_user_threads(&e.session, Some(true))
        .unwrap();
    e.scan(1);
    let thread = lock_view(&e.view).item_ids()[..]
        .iter()
        .copied()
        .find(|item| {
            let pid = |pid: u32| e.row(MODEL, pid).map(|row| row.0);
            ![1, 300, 301, 302, 303, 304, 305]
                .into_iter()
                .any(|known| pid(known) == Some(*item))
        })
        .expect("the thread is listed");
    e.select_in(TABLE, thread);
    e.click(CT_TAG);
    assert_eq!(tagged(&e), [300]);
    assert!(
        e.text(window::STATUS_LEFT).contains("is a thread"),
        "{}",
        e.text(window::STATUS_LEFT)
    );
}

/// What a client was told counts from the very commit that told it: with
/// another thread committing without pause, a click made on exactly the
/// revision that named the process, or that brought the button, is carried
/// out.
#[test]
fn what_a_control_says_counts_from_its_own_commit() {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    /// The revisions that last changed the control's label and the inspector's
    /// title, and that last enabled the first entry's Stop and its Remove.
    #[derive(Debug, Default)]
    struct Told([AtomicU64; 4]);
    impl CommitValidator for Told {
        fn check(
            &self,
            before: &SemanticStore,
            ops: &[Operation],
            _: &SemanticStore,
        ) -> Result<(), StoreError> {
            let watched = [
                (RECORD_BUTTON, PropertyRef::LABEL),
                (window::INSPECTOR_TITLE, TEXT),
                (recorded::entry(0).stop, PropertyRef::ENABLED),
                (recorded::entry(0).remove, PropertyRef::ENABLED),
            ];
            for op in ops {
                let Operation::SetProperty {
                    id,
                    property,
                    value,
                } = op
                else {
                    continue;
                };
                for (told, control) in self.0.iter().zip(watched) {
                    if (*id, *property) == control && *value != Value::Bool(false) {
                        told.store(before.revision().get() + 1, Ordering::SeqCst);
                    }
                }
            }
            Ok(())
        }
    }
    let mut e = Explorer::start();
    let told = Arc::new(Told::default());
    e.session
        .add_commit_validator(Arc::clone(&told) as Arc<dyn CommitValidator>);
    let stop = Arc::new(AtomicBool::new(false));
    let (session, stopped) = (Arc::clone(&e.session), Arc::clone(&stop));
    let busy = std::thread::spawn(move || {
        let mut title = 0_u64;
        while !stopped.load(Ordering::SeqCst) {
            title += 1;
            session
                .transaction(|ui| ui.set(HEADING, TEXT, format!("{title}").as_str()))
                .unwrap();
            std::thread::sleep(Duration::from_micros(20));
        }
    });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let at = |which: usize| told.0[which].load(Ordering::SeqCst);
        let (one, other) = (e.row(MODEL, 300).unwrap().0, e.row(MODEL, 301).unwrap().0);
        for round in 0..100 {
            e.select_as(BOB, e.session.current_revision(), TABLE, one);
            e.select_as(BOB, e.session.current_revision(), TABLE, other);
            // Alice has selected nothing: what she means is what she reads.
            e.press(at(1), RECORD_BUTTON);
            assert_eq!(e.marked(MODEL), [301], "{round}: Start as named");
            e.press(at(0), RECORD_BUTTON);
            assert!(e.marked(MODEL).is_empty(), "{round}: Stop as offered");
            e.press(at(0), RECORD_BUTTON);
            e.settle();
            let (stop, remove) = (recorded::entry(0).stop, recorded::entry(0).remove);
            e.press(at(2), stop);
            assert!(e.marked(MODEL).is_empty(), "{round}: the entry's Stop");
            e.settle();
            e.press(at(3), remove);
            assert!(e.entries().is_empty(), "{round}: the entry's Remove");
        }
    }));
    stop.store(true, Ordering::SeqCst);
    busy.join().unwrap();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

/// The refresh loop itself, paused with four recordings and so waiting for
/// nothing: a Stop tells it that there is a deadline now. It enables the
/// button, and takes the recording off once its time is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_refresh_loop_learns_of_a_recording_stopped_while_paused() {
    use tokio_util::sync::CancellationToken;
    let mut e = Explorer::with_window(60);
    for pid in 300..304 {
        e.record(pid);
    }
    e.scan(1);
    e.settle();
    let stop = CancellationToken::new();
    let mut host = Host::default();
    host.start(300, "first", "worker-300");
    let polling = tokio::spawn(srui_process_explorer::refresh::poll(
        Arc::clone(&e.view),
        host,
        Arc::clone(&e.session),
        Duration::from_secs(300),
        stop.clone(),
    ));
    e.click(SAMPLING_PAUSE);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(lock_view(&e.view).dashboard_stale_due().is_none());
    // The loop has read that and waits for none.
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let until = |what: &'static str, done: Box<dyn Fn(&Explorer) -> bool>| {
        let e = &e;
        async move {
            let waited = tokio::time::timeout(Duration::from_secs(10), async {
                while !done(e) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
            assert!(waited.await.is_ok(), "{what}");
        }
    };
    let stop_entry = |e: &Explorer, slot: usize| {
        let stopping = DomainEvent::new(
            None,
            slot as u64 + 1,
            format!("px073g20-loop-{slot}"),
            e.session.current_revision(),
            recorded::entry(slot).stop,
            ACTIVATE,
            Vec::new(),
        )
        .with_client_instance_id(BOB.to_vec())
        .to_wire();
        // A refused publication is an error of the handler.
        let _ = e.session.process_event(&stopping).unwrap();
    };
    let at = e.at;
    stop_entry(&e, 0);
    assert!(!e.enabled(recorded::entry(0).remove));
    *e.clock.0.lock().unwrap() = Duration::from_millis(at + 600);
    until(
        "Remove is enabled",
        Box::new(|e| e.enabled(recorded::entry(0).remove)),
    )
    .await;
    // Waiting for its end, which is then a minute away.
    *e.clock.0.lock().unwrap() = Duration::from_millis(at + 60_001);
    until("its time is over", Box::new(|e| e.entries().len() == 3)).await;
    // And it tries again what could not be published. (The others moved up, so
    // their buttons come back a moment later.)
    *e.clock.0.lock().unwrap() = Duration::from_millis(at + 61_000);
    until(
        "the next one's Stop is enabled",
        Box::new(|e| e.enabled(recorded::entry(1).stop)),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    *e.refuse.0.lock().unwrap() = vec![recorded::entry(1).stop.get()];
    stop_entry(&e, 1);
    assert_eq!(e.entries()[0].4, "Stop");
    e.refuse.0.lock().unwrap().clear();
    until(
        "it is tried again",
        Box::new(|e| e.entries()[0].4 == "Remove"),
    )
    .await;
    stop.cancel();
    polling.await.unwrap();
}

/// Rules 1 and 4: selecting another process ends the live view at once, also
/// where the first is selected again before the next sample. So nothing read
/// before that is brought back, and everything read since is kept at a Start.
#[test]
fn a_selection_between_two_samples_ends_the_live_view() {
    let mut e = Explorer::start();
    e.select(300);
    e.scans(1..=3);
    e.select(301);
    e.select(300);
    assert!(e.live().is_none_or(|live| live.is_empty()));
    e.scan(4);
    assert_eq!(sampled(&e.live().unwrap()), [4]);
    // The same after a Stop, whose live view goes on only while selected.
    e.click(RECORD_BUTTON);
    e.scan(5);
    e.click(RECORD_BUTTON);
    e.select(301);
    e.select(300);
    e.scans(6..=8);
    e.click(RECORD_BUTTON);
    e.scan(9);
    assert_eq!(sampled(&e.recorded()[0].1), [4, 5, 6, 7, 8, 9]);
}

/// No commit shows cells under headings that are not theirs, in the table or
/// the tree: the column of the marks, and that of the tags, is named in every
/// commit that has one in it and in no other, and the window's headings are
/// its own in each, whatever brings or takes the column.
#[test]
fn headings_and_cells_change_in_one_commit() {
    use srui_process_explorer::chrome::{CT_TAG, MV_COLUMNS_RESTORE, MV_COLUMN_RESIDENT, MV_TREE};
    #[derive(Debug, Default)]
    struct Headings {
        commits: std::sync::atomic::AtomicU64,
        wrong: Mutex<Vec<String>>,
    }
    impl CommitValidator for Headings {
        fn check(
            &self,
            before: &SemanticStore,
            _: &[Operation],
            after: &SemanticStore,
        ) -> Result<(), StoreError> {
            let list = |store: &SemanticStore, node: NodeId| match store
                .get_node(node)
                .and_then(|node| node.get_property(PropertyRef::COLUMNS))
            {
                Some(Value::List(headings)) => headings.clone(),
                other => panic!("{other:?}"),
            };
            for (node, model, behind) in [(TABLE, MODEL, 0), (TREE, TREE_MODEL, 1)] {
                let headings = list(after, node);
                if headings != list(before, node) {
                    self.commits
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                let at = |heading: &str| {
                    headings
                        .iter()
                        .position(|held| held.as_string() == Some(heading))
                };
                let tags = headings.len() - 1 - behind;
                let marks = at("Name").expect("the names") - 1;
                let holds = |column: usize| {
                    let items = &after.get_model(model).unwrap().items;
                    let mut cells = items.values().map(|item| match &item.value {
                        Value::List(cells) => &cells[column],
                        other => panic!("{other:?}"),
                    });
                    cells.any(|cell| cell.as_string().is_some_and(|text| !text.is_empty()))
                };
                let empty = after.get_model(model).unwrap().items.is_empty();
                for (column, heading) in [(marks, MARK_HEADING), (tags, "Tag")] {
                    let named = headings[column].as_string() == Some(heading);
                    if !empty && named != holds(column) {
                        self.wrong.lock().unwrap().push(format!(
                            "{node:?} at {}: {heading} over column {column} of {headings:?}",
                            after.revision().get()
                        ));
                    }
                }
                if headings
                    .iter()
                    .any(|held| held.as_string().is_some_and(|text| text.contains('(')))
                {
                    let revision = after.revision().get();
                    let what = format!("{node:?} at {revision}: the shell's {headings:?}");
                    self.wrong.lock().unwrap().push(what);
                }
            }
            Ok(())
        }
    }
    let mut e = Explorer::start();
    let seen = Arc::new(Headings::default());
    e.session
        .add_commit_validator(Arc::clone(&seen) as Arc<dyn CommitValidator>);
    let right = |what: &str| {
        let wrong = std::mem::take(&mut *seen.wrong.lock().unwrap());
        assert!(wrong.is_empty(), "{what}: {wrong:#?}");
        seen.commits.swap(0, std::sync::atomic::Ordering::SeqCst)
    };
    fn select(e: &mut Explorer, tree: bool, pid: u32) {
        let (collection, model) = if tree {
            (TREE, TREE_MODEL)
        } else {
            (TABLE, MODEL)
        };
        let item = e.row(model, pid).expect("the process is listed").0;
        e.select_in(collection, item);
    }
    for tree in [false, true] {
        select(&mut e, tree, 300);
        e.click(RECORD_BUTTON);
        assert_eq!(right("the first recording"), 2);
        select(&mut e, tree, 301);
        e.click(RECORD_BUTTON);
        assert_eq!(right("the second"), 0);
        e.click(RECORD_BUTTON);
        select(&mut e, tree, 300);
        e.click(RECORD_BUTTON);
        assert_eq!(right("the last one stopped"), 2);
        for toggle in [MV_COLUMN_RESIDENT, MV_COLUMNS_RESTORE] {
            if toggle == MV_COLUMNS_RESTORE {
                e.click(toggle);
            } else {
                let observed = e.session.current_revision();
                let hidden = vec![(PropertyRef::VALUE, Value::Bool(false))];
                e.event(ALICE, observed, toggle, VALUE_CHANGED, hidden)
                    .expect("admitted");
            }
            assert_eq!(right("another layout"), 2, "{toggle:?}");
        }
        e.click(CT_TAG);
        assert_eq!(right("the first tag"), 2);
        e.click(CT_TAG);
        assert_eq!(right("and no tag"), 2);
        // The recorded, tagged process ends.
        let second = 10 * (1 + u64::from(tree));
        e.scan(second);
        e.click(RECORD_BUTTON);
        e.click(CT_TAG);
        assert_eq!(right("both"), 4);
        e.host.end(300);
        e.scan(second + 1);
        assert_eq!(right("its end"), 2);
        e.host
            .start(300, if tree { "third" } else { "second" }, "worker-300");
        e.scan(second + 2);
        if !tree {
            let observed = e.session.current_revision();
            let on = vec![(PropertyRef::VALUE, Value::Bool(true))];
            e.event(ALICE, observed, MV_TREE, VALUE_CHANGED, on)
                .expect("admitted");
            right("the other view");
        }
        // The stopped and ended recordings would fill the page.
        e.settle();
        for slot in [0, 1] {
            e.click(recorded::entry(slot).remove);
            e.settle();
        }
    }
}

/// At four recordings held, the caption of a process that has ended says
/// that, as its button does: removing one would not let it start.
#[test]
fn an_exit_comes_before_the_want_of_a_place() {
    let mut e = Explorer::start();
    for pid in 300..304 {
        e.record(pid);
    }
    e.scan(1);
    e.select(304);
    e.host.end(304);
    e.scan(2);
    assert_eq!(e.help(RECORD_BUTTON), PROCESS_ENDED);
    assert_eq!(
        e.text(window::HISTORY_CAPTION),
        "Not recorded. The process ended at 14:00:02 UTC."
    );
}

/// A button does what its label said to the user who pressed it: an activation
/// from before the control offered something else is not applied.
#[test]
fn an_activation_of_the_control_as_it_was_does_nothing() {
    let mut e = Explorer::start();
    e.record(300);
    let before = e.session.current_revision();
    // 301 is selected, which is not recorded: the client still shows Stop.
    e.select(301);
    assert_eq!(e.label(RECORD_BUTTON), "Start Recording");
    e.event(ALICE, before, CT_RECORD, ACTIVATE, Vec::new())
        .expect("admitted");
    assert_eq!(e.marked(MODEL), [300], "301 was not started by a Stop");
    // The same label for a process another client has selected meanwhile is
    // another offer: not applied, and said.
    let before = e.session.current_revision();
    let others = e.row(MODEL, 302).unwrap().0;
    e.select_as(BOB, before, TABLE, others);
    e.press(before, RECORD_BUTTON);
    assert_eq!(e.marked(MODEL), [300], "302 was not chosen by that user");
    assert_eq!(
        e.text(window::STATUS_LEFT),
        srui_process_explorer::refresh::CHANGED_MEANWHILE
    );
    // Likewise Stop, where both are recorded.
    e.click_as(BOB, RECORD_BUTTON);
    let before = e.session.current_revision();
    let others = e.row(MODEL, 300).unwrap().0;
    e.select_as(BOB, before, TABLE, others);
    assert_eq!(e.label(RECORD_BUTTON), "Stop Recording");
    e.press(before, RECORD_BUTTON);
    assert_eq!(e.marked(MODEL), [300, 302]);
    let now = e.session.current_revision();
    e.press(now, RECORD_BUTTON);
    assert_eq!(e.marked(MODEL), [302]);
}

/// A button of the Recorded page acts on the recording its user saw in that
/// place: not on another one that took the place since, nor on the same one
/// started again.
#[test]
fn an_entry_s_button_is_for_the_recording_that_was_there() {
    let mut e = Explorer::start();
    e.record(300);
    e.settle();
    let (stop, remove) = (recorded::entry(0).stop, recorded::entry(0).remove);
    let running = e.session.current_revision();
    e.click_as(BOB, stop);
    let stopped = e.session.current_revision();
    e.settle();
    e.click_as(BOB, remove);
    e.record(301);
    e.settle();
    assert_eq!(e.entries()[0].0, 0, "301 is in the place 300 had");
    e.press(running, stop);
    assert_eq!(e.marked(MODEL), [301], "Alice's Stop was for 300");
    assert_eq!(
        e.text(window::STATUS_LEFT),
        srui_process_explorer::refresh::ENTRY_CHANGED_MEANWHILE
    );
    e.click_as(BOB, stop);
    e.settle();
    e.press(stopped, remove);
    assert_eq!(e.entries().len(), 1, "Alice's Remove was for 300");
    // The same process started again is another recording of it.
    let stopped = e.session.current_revision();
    e.click(RECORD_BUTTON);
    e.settle();
    e.click_as(BOB, stop);
    e.settle();
    e.press(stopped, remove);
    assert_eq!(e.entries().len(), 1);
    let now = e.session.current_revision();
    e.press(now, remove);
    assert!(e.entries().is_empty());
}

/// A second client sees and controls the same recordings, and one that
/// attaches later is sent them: the server holds them, not a client.
#[test]
fn the_recordings_are_every_clients() {
    let mut e = Explorer::start();
    e.record(300);
    e.scans(1..=3);
    let hello = srui_protocol::ClientHello {
        core_version: "0.5.0".to_string(),
        profiles: vec!["org.srui.standard-widgets/1".to_string()],
        limits: None,
        client_instance_id: BOB.to_vec(),
        client_metadata: Default::default(),
        known_resource_hashes: vec![],
    };
    let snapshot = e
        .session
        .bootstrap_fresh_client(&hello)
        .expect("a fresh client attaches")
        .snapshot
        .expect("a catch-up snapshot");
    let sent = format!("{:?}", snapshot.operations);
    for words in ["Recorded 1", "worker-300", "Recording since 14:00:00 UTC."] {
        assert!(
            sent.contains(words),
            "{words}: {}",
            e.text(window::HISTORY_CAPTION)
        );
    }
    e.click_as(BOB, recorded::entry(0).stop);
    assert_eq!(e.entries()[0].4, "Remove");
    assert_eq!(e.label(RECORD_BUTTON), "Start Recording");
    assert!(e.marked(MODEL).is_empty());
    // A new srtop holds none: nothing is written anywhere.
    let fresh = Explorer::start();
    assert!(fresh.entries().is_empty());
    assert_eq!(fresh.label(window::PAGE_RECORDED), "Recorded");
}

/// Nothing on the Recorded page acts on a process, and no page and no
/// recording takes the process actions off.
#[test]
fn recording_changes_no_process_action() {
    let mut e = Explorer::start();
    e.select(300);
    e.scans(1..=2);
    let offered = |e: &Explorer| {
        assert!(e.enabled(ACTION_PREPARE));
        for item in TERMINATE_ITEMS {
            assert!(e.enabled(item), "{item:?}");
        }
    };
    offered(&e);
    e.click(RECORD_BUTTON);
    offered(&e);
    e.select_in(window::PAGES, ItemId::new(Page::Recorded.node().get()));
    offered(&e);
    e.settle();
    e.click(recorded::entry(0).stop);
    offered(&e);
    e.scan(4);
    e.click(recorded::entry(0).remove);
    offered(&e);
    // The question is the user's until they answer it: a recording another
    // client starts does not withdraw it, also not on the page Recorded.
    e.click(window::INSPECTOR_TERMINATE);
    assert!(e.enabled(ACTION_CANCEL), "{}", e.text(ACTIONS_STATUS));
    e.click_as(BOB, RECORD_BUTTON);
    assert_eq!(e.marked(MODEL), [300]);
    assert!(e.enabled(ACTION_CANCEL));
    assert!(lock_view(&e.view)
        .dashboard()
        .is_some_and(|dashboard| dashboard.sheet() == Some(Sheet::Terminate)));
}

/// Rule 8: the window has no follow, and nothing brings one: not an earlier
/// toggle, not a saved view, not a direct request.
#[test]
fn follow_cannot_be_on_in_the_window() {
    let session = Arc::new(Session::mint());
    let mut host = Host::default();
    host.start(1, "i", "init");
    host.start(300, "first", "worker");
    let (mut view, _) = ProcessView::start(&session, &mut host).unwrap();
    let item = session.with_store(|store| {
        store
            .get_model(MODEL)
            .unwrap()
            .items
            .values()
            .last()
            .unwrap()
            .item_id
    });
    view.select_item(&session, ALICE, Some(item)).unwrap();
    view.set_follow(&session, Some(true)).unwrap();
    assert!(view.follow().following().is_some());
    let view: SharedView = Arc::new(Mutex::new(view));
    install_dashboard(&session, &view).unwrap();
    let off = |view: &SharedView| {
        assert!(lock_view(view).follow().following().is_none());
        for collection in [TABLE, TREE] {
            let hint = session.with_store(|store| {
                store
                    .get_node(collection)
                    .unwrap()
                    .get_property(PropertyRef::KEEP_VISIBLE)
                    .cloned()
            });
            assert_eq!(hint, None, "{collection:?} is not held to a row");
        }
    };
    off(&view);
    lock_view(&view).set_follow(&session, Some(true)).unwrap();
    off(&view);
    for node in [FOLLOW_ROW, FOLLOW_TOGGLE, FOLLOW_STATUS] {
        assert!(
            session.with_store(|store| store.get_node(node).is_none()),
            "{node:?}"
        );
    }
    // A saved view, applied and saved again.
    let directory = std::env::temp_dir().join(format!("px073g20-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    let saved: SharedSavedViews = Arc::new(Mutex::new(SavedViews::open(
        SettingsStore::new(directory.join("srtop").join("settings")),
        SOURCE,
    )));
    install_saved_views(&session, &view, &saved).unwrap();
    for (seq, node) in [(1, SAVED_VIEWS_RESTORE), (2, SAVED_VIEW_SLOT_1)] {
        let wire = DomainEvent::new(
            None,
            seq,
            format!("px073g20-saved-{seq}"),
            session.current_revision(),
            node,
            ACTIVATE,
            Vec::new(),
        )
        .with_client_instance_id(ALICE.to_vec())
        .to_wire();
        let _ = session.process_event(&wire);
        lock_view(&view).refresh(&session, &mut host).unwrap();
        off(&view);
    }
    std::fs::remove_dir_all(&directory).unwrap();
}

/// The Live/History view is R1's: the window refuses it, so no mode can take
/// its process actions off.
#[test]
fn the_window_refuses_the_history_view() {
    let e = Explorer::start();
    assert!(install_history_view(&e.session, &e.view).is_err());
    assert!(!lock_view(&e.view).inspecting_history());
    assert!(e
        .session
        .with_store(|store| store.get_node(history_view::HISTORY_VIEW).is_none()));
}

/// A client without the metrics profile reads the same in each graph's fallback
/// table: a row for each of the newest 60 samples, with the time and the value,
/// under a label that says whose they are; and the graphs' own sentences say
/// what stands over them.
#[test]
fn the_page_says_the_same_in_tables_and_sentences() {
    let mut e = Explorer::start();
    e.record(300);
    e.record(301);
    e.scans(1..=100);
    e.click(recorded::entry(0).stop);
    e.scan(101);
    for (slot, count, newest, words) in [
        (0, 100, "14:01:40", ["stopped 14:01:40 UTC", "peak 1.2 MiB"]),
        (1, 101, "14:01:41", ["every 1 s", "1.2 MiB, peak 1.2 MiB"]),
    ] {
        let ids = recorded::entry(slot);
        let name = e.text(ids.name);
        for (cell, graph, what) in [
            (ids.cpu, Explorer::graph_slots(slot)[0], "CPU"),
            (
                ids.resident,
                Explorer::graph_slots(slot)[1],
                "Resident memory",
            ),
        ] {
            let rows = e.rows(cell.fallback);
            assert_eq!(
                e.lines(graph)[0].1.len(),
                count,
                "the graph keeps every sample"
            );
            assert_eq!(rows.len(), 60, "the table the newest of them");
            assert_eq!(rows.last().unwrap()[1], newest);
            assert!(
                rows.iter().all(|row| !row[2].starts_with("paused")),
                "no gap at its end"
            );
            let label = format!("{what} of {name}, PID 30{slot}");
            assert_eq!(e.label(cell.graph), label);
            assert_eq!(
                e.label(cell.fallback),
                format!("{label}: samples, times in UTC")
            );
            let summary = e.string(cell.graph, PropertyRef::VALUE_DESCRIPTION);
            assert!(summary.ends_with(words[0]), "{summary}");
            if what != "CPU" {
                assert!(summary.starts_with(words[1]), "{summary}");
            }
        }
        let cpu = e.string(ids.cpu.graph, PropertyRef::VALUE_DESCRIPTION);
        assert!(
            cpu.contains(&e.text(ids.cpu.summary).replace(" · ", ", ")),
            "{cpu}"
        );
        assert_eq!(
            cpu.contains("of one CPU"),
            slot == 1,
            "a value only while it goes on"
        );
    }
}

/// A long name is cut, never the PID; two processes of one name are told apart
/// by it in every label. What is renamed is called what it is called now.
#[test]
fn every_graph_and_button_says_whose_it_is() {
    let mut e = Explorer::start();
    let long = "a-very-long-process-name-that-goes-on-and-on-until-it-is-cut";
    for (pid, name) in [(401, long), (402, long), (403, "sleep"), (404, "sleep")] {
        e.host.start(pid, "first", name);
    }
    e.scan(1);
    for pid in 401..405 {
        e.record(pid);
    }
    e.scan(2);
    for slot in 0..4 {
        let (ids, pid) = (recorded::entry(slot), format!("PID {}", 401 + slot));
        assert_eq!(e.text(ids.process), pid);
        for cell in [ids.cpu, ids.resident] {
            let label = e.label(cell.graph);
            assert!(
                label.ends_with(&format!(", {pid}")) && label.len() <= 64,
                "{label}"
            );
        }
        assert!(e.label(ids.row).contains(&pid));
        assert!(e.help(ids.stop).contains(&pid), "{}", e.help(ids.stop));
        assert!(e.text(ids.name).chars().count() <= window::MAX_VISIBLE_TEXT_CHARS);
    }
    assert_eq!(
        e.label(recorded::entry(2).row),
        "sleep, PID 403, recording since 14:00 UTC"
    );
    assert_eq!(
        e.help(recorded::entry(2).stop),
        "Stops recording sleep (PID 403). What was recorded stays here. The process is not \
         touched."
    );
    e.host.start(404, "first", "cat");
    e.scan(3);
    assert_eq!(e.entries()[3].1, "cat");
    assert_eq!(e.label(recorded::entry(3).cpu.graph), "CPU of cat, PID 404");
    e.click(recorded::entry(3).stop);
    assert_eq!(
        e.label(recorded::entry(3).row),
        "cat, PID 404, stopped 14:00:03 UTC"
    );
    assert_eq!(
        e.help(recorded::entry(3).remove),
        "Removes the recording of cat (PID 404). The process is not touched."
    );
}

/// A thread is told from every other by two numbers, and a graph's label has
/// both whole, however long they and its name are.
#[test]
fn a_recorded_thread_is_called_by_its_whole_numbers() {
    for [tid, pid] in [[1_234_567, 1_234_560], [u32::MAX, u32::MAX - 1]] {
        let mut host = Host::default();
        host.start(1, "i", "init");
        host.start(pid, "first", "postgres");
        let long = "background-writer-of-postgres";
        host.threads = vec![(pid, tid, long.into())];
        let mut e = Explorer::on(host, 900);
        lock_view(&e.view)
            .set_user_threads(&e.session, Some(true))
            .unwrap();
        e.scan(1);
        let thread = e.session.with_store(|store| {
            let named = |value: &Value| match value {
                Value::List(cells) => cells.contains(&Value::from(long)),
                _ => false,
            };
            let model = store.get_model(MODEL).unwrap();
            let row = model.items.values().find(|item| named(&item.value));
            row.expect("the thread is listed").item_id
        });
        e.select_in(TABLE, thread);
        e.click(RECORD_BUTTON);
        e.scan(2);
        let ids = recorded::entry(0);
        let whose = format!("TID {tid} of PID {pid}");
        assert_eq!(e.text(ids.process), whose);
        for (cell, what) in [(ids.cpu, "CPU"), (ids.resident, "Resident memory")] {
            let label = e.label(cell.graph);
            assert!(
                label.starts_with(&format!("{what} of backgrou"))
                    && label.ends_with(&format!(", {whose}"))
                    && label.len() <= 64,
                "{label}"
            );
            let table = e.label(cell.fallback);
            assert_eq!(table, format!("{label}: samples, times in UTC"));
        }
    }
}

/// What stands over the graphs: the newest value, average and peak, and the
/// value of the top line, which is what the graph is drawn to; for a process
/// with no sample yet, over 100% of one CPU, and when its recording is over.
#[test]
fn each_graph_states_its_figures_and_its_scale() {
    let mut e = Explorer::start();
    e.scan(1);
    e.host.ticks.insert(300, 40);
    e.click(SAMPLING_PAUSE);
    e.record(300);
    let ids = recorded::entry(0);
    let over =
        |e: &Explorer, cell: CellIds| [cell.now, cell.summary, cell.top].map(|node| e.text(node));
    assert_eq!(
        over(&e, ids.cpu),
        ["Not sampled", "", "100%"],
        "no data yet"
    );
    assert_eq!(over(&e, ids.resident), ["Not sampled", "", ""]);
    e.click(SAMPLING_PAUSE);
    e.scans(2..=4);
    assert_eq!(
        over(&e, ids.cpu),
        ["40.0%", "average 40% · peak 40%", "100%"]
    );
    assert_eq!(
        over(&e, ids.resident),
        ["1.2 MiB", "peak 1.2 MiB", "1.5 MiB"]
    );
    let top = |e: &Explorer, cell: CellIds| e.axis_top(cell.graph);
    assert_eq!(top(&e, ids.cpu), 100.0);
    assert_eq!(top(&e, ids.resident), 1.5 * 1024.0 * 1024.0);
    // More than one CPU: the scale doubles until it holds it, in one commit.
    for (ticks, now, scale) in [
        (250, "250.0%", "400%"),
        (400, "400.0%", "400%"),
        (401, "401.0%", "800%"),
    ] {
        e.host.ticks.insert(300, ticks);
        let revision = e.session.current_revision();
        let before = e.at / SECOND;
        e.scan(before + 1);
        assert!(e.session.current_revision() > revision);
        let [newest, _, stated] = over(&e, ids.cpu);
        assert_eq!([&*newest, &*stated], [now, scale]);
        assert_eq!(format!("{}%", top(&e, ids.cpu)), scale);
    }
    assert_eq!(over(&e, ids.cpu)[1], "average 195% · peak 401%");
    // A small share keeps its decimal.
    e.record(301);
    e.host.ticks.insert(301, 3);
    e.scans(8..=9);
    assert_eq!(
        e.text(recorded::entry(1).cpu.summary),
        "average 3.0% · peak 3.0%"
    );
    // Over: the value goes, what it came to stays.
    e.select(300);
    e.click(RECORD_BUTTON);
    let [now, summary, stated] = over(&e, ids.cpu);
    assert_eq!([&*now, &*stated], ["", "800%"]);
    assert!(
        summary.starts_with("average ") && summary.ends_with(" · peak 401%"),
        "{summary}"
    );
    assert_eq!(over(&e, ids.resident), ["", "peak 1.2 MiB", "1.5 MiB"]);
}

/// An average is of the time, not of the samples: of a second at 90% and two
/// at 10% it is 37%.
#[test]
fn an_average_weighs_each_sample_by_its_time() {
    let mut e = Explorer::start();
    e.record(300);
    e.host.ticks.insert(300, 90);
    e.scan(1);
    e.host.ticks.insert(300, 10);
    e.host.measured = Some(2);
    e.scan(3);
    assert_eq!(
        e.text(recorded::entry(0).cpu.summary),
        "average 37% · peak 90%"
    );
}

/// The time nothing was recorded in counts for nothing: neither where the
/// recording was stopped, nor in a pause, which the first share after it was
/// measured across, nor where no scan came.
#[test]
fn an_average_leaves_out_the_time_nothing_was_recorded() {
    let over = |e: &Explorer| e.text(recorded::entry(0).cpu.summary);
    let begun = || {
        let mut e = Explorer::start();
        e.record(300);
        e.host.ticks.insert(300, 10);
        e.scans(1..=3);
        e.host.ticks.insert(300, 90);
        e
    };
    let equal = "average 30% · peak 90%";
    // Stopped for a minute while its process is read on.
    let mut e = begun();
    e.click(RECORD_BUTTON);
    e.scans(4..=63);
    e.click(RECORD_BUTTON);
    e.scan(64);
    assert_eq!(over(&e), equal, "stopped");
    // The same, and what was read since its process was selected anew is kept.
    let mut e = begun();
    e.click(RECORD_BUTTON);
    e.select(301);
    e.scan(4);
    e.select(300);
    e.scan(63);
    e.click(RECORD_BUTTON);
    assert_eq!(over(&e), equal, "selected anew");
    // Paused for a minute: the collector measures across it.
    let mut e = begun();
    e.click(SAMPLING_PAUSE);
    e.set_clock(63 * SECOND);
    e.click(SAMPLING_PAUSE);
    e.host.measured = Some(61);
    e.scan(64);
    assert_eq!(over(&e), equal, "paused");
    // From a baseline on the time was measured, however long it was: a scan
    // came late.
    let mut e = Explorer::start();
    e.host.warming = true;
    e.record(300);
    e.scan(1);
    e.host.warming = false;
    e.host.ticks.insert(300, 90);
    e.host.measured = Some(2);
    e.scan(3);
    e.host.ticks.insert(300, 0);
    e.host.measured = None;
    e.scan(4);
    assert_eq!(over(&e), "average 60% · peak 90%", "a baseline");
    // No scan for a minute.
    let mut e = begun();
    e.host.measured = Some(61);
    e.scan(64);
    assert_eq!(over(&e), equal, "stale");
}

/// Another refresh interval changes what comes, and nothing of what is there.
#[test]
fn another_interval_leaves_an_average_as_it_is() {
    let mut e = Explorer::start();
    e.record(300);
    e.host.ticks.insert(300, 90);
    e.scan(1);
    e.host.ticks.insert(300, 10);
    e.scan(2);
    let over = |e: &Explorer| e.text(recorded::entry(0).cpu.summary);
    assert_eq!(over(&e), "average 50% · peak 90%");
    lock_view(&e.view)
        .adopt_interval(&e.session, Duration::from_secs(10))
        .unwrap();
    assert_eq!(over(&e), "average 50% · peak 90%", "at once");
    e.host.measured = Some(8);
    e.scan(10);
    assert_eq!(over(&e), "average 18% · peak 90%", "ten seconds of them");
}

/// What one commit leaves of the first place of the page and of the time axis:
/// what the two graphs hold and are drawn to, and every text that states them.
#[derive(Debug, Clone, PartialEq)]
struct Said {
    items: [Vec<(u64, Reading)>; 2],
    tops: [f64; 2],
    /// Over each graph: the newest value, what the samples come to, the scale.
    over: [[String; 3]; 2],
    /// A graph's sentence, the state beside it and the row's name.
    said: [String; 3],
    axis: [String; 2],
}

/// Every [`Said`] there was, as the commits left it.
#[derive(Debug)]
struct Pages {
    axis: PropertyRef,
    seen: Mutex<Vec<Said>>,
}

impl CommitValidator for Pages {
    fn check(
        &self,
        _: &SemanticStore,
        _: &[Operation],
        after: &SemanticStore,
    ) -> Result<(), StoreError> {
        use srui_sdk::metrics::props;
        let held = |node, property| after.get_node(node).unwrap().get_property(property);
        let string = |node, property| {
            let held = held(node, property).and_then(Value::as_string);
            held.unwrap_or_default().to_string()
        };
        let ids = recorded::entry(0);
        let cells = [ids.cpu, ids.resident];
        let page = Said {
            items: Explorer::graph_slots(0).map(|slot| {
                let line = Explorer::lines_in(after, slot).pop();
                line.map(|(_, items)| items).unwrap_or_default()
            }),
            tops: cells.map(|cell| match held(cell.graph, self.axis) {
                Some(Value::Record(axis)) => axis
                    .properties
                    .iter()
                    .find(|held| held.property.local_id == props::RANGE_MAX)
                    .map_or(0.0, |held| held.value.as_float64().unwrap()),
                other => panic!("{other:?}"),
            }),
            over: cells
                .map(|cell| [cell.now, cell.summary, cell.top].map(|node| string(node, TEXT))),
            said: [
                string(ids.cpu.graph, PropertyRef::VALUE_DESCRIPTION),
                string(ids.state, TEXT),
                string(ids.row, PropertyRef::LABEL),
            ],
            axis: [RECORDED_CPU_AXIS.end, RECORDED_RESIDENT_AXIS.end]
                .map(|node| string(node, TEXT)),
        };
        let mut seen = self.seen.lock().unwrap();
        if seen.last() != Some(&page) {
            seen.push(page);
        }
        Ok(())
    }
}

/// A value as the page says it: of CPU a share, of memory MiB.
fn stated(series: usize, value: f64) -> String {
    match series {
        0 => format!("{value:.1}%"),
        _ => format!("{:.1} MiB", value / f64::from(1 << 20)),
    }
}

/// What the page says of its graphs changes in the commit that changes them,
/// whatever it is: a sample, a peak that comes and one that leaves the window
/// with a sample or with a gap, a scan that fails and the next that does not, a
/// pause, a Stop, an exit. No client ever shows a graph beside the value, the
/// average, the peak, the scale, the time axis or the state of another.
#[test]
fn the_page_says_what_its_graphs_hold_in_every_commit() {
    const MIB: u64 = 1 << 20;
    for stale in [false, true] {
        for exit in [false, true] {
            let mut e = Explorer::with_window(10);
            let namespace = lock_view(&e.view).dashboard().unwrap().namespace();
            let pages = Arc::new(Pages {
                axis: namespace.prop(srui_sdk::metrics::props::PRIMARY_AXIS),
                seen: Mutex::default(),
            });
            e.session
                .add_commit_validator(Arc::clone(&pages) as Arc<dyn CommitValidator>);
            e.host.ticks.insert(300, 40);
            e.host.resident.insert(300, 2 * MIB);
            e.record(300);
            e.scans(1..=2);
            e.host.ticks.insert(300, 250);
            e.host.resident.insert(300, 88 * MIB);
            e.scan(3);
            e.host.ticks.insert(300, 40);
            e.host.resident.insert(300, 2 * MIB);
            e.scans(4..=11);
            if stale {
                e.tick(15 * SECOND);
            } else {
                e.scans(12..=14);
            }
            e.host.unreadable = true;
            e.scans(16..=17);
            e.host.unreadable = false;
            e.scans(18..=19);
            e.click(SAMPLING_PAUSE);
            e.click(SAMPLING_PAUSE);
            e.scans(20..=21);
            if exit {
                e.host.end(300);
                e.scan(22);
            } else {
                e.click(RECORD_BUTTON);
            }
            let pages = pages.seen.lock().unwrap().clone();
            // The bare page before the first sample, then what was done.
            assert!(pages.len() > 20, "{}", pages.len());
            let mut peaks = Vec::new();
            for page in &pages {
                let Some((_, newest)) = page.items[0].last() else {
                    continue;
                };
                let [sentence, state, named] = &page.said;
                let over = [" stopped ", " ended "]
                    .into_iter()
                    .find(|word| sentence.contains(word));
                let word = over.unwrap_or(" recording since ");
                assert!(
                    named.contains(word) && state.to_lowercase().contains(word.trim_ascii()),
                    "{page:#?}"
                );
                for (series, items) in page.items.iter().enumerate() {
                    let samples = || {
                        items.iter().filter_map(|(at, reading)| match reading {
                            Reading::Sample(value) => Some((*at, *value)),
                            Reading::Gap(_) => None,
                        })
                    };
                    let [now, summary, scale] = &page.over[series];
                    // A pause keeps the value it found.
                    let read = items
                        .iter()
                        .rev()
                        .find(|(_, reading)| *reading != Reading::Gap(GapReason::Paused));
                    let value = match read.unwrap().1 {
                        _ if over.is_some() => String::new(),
                        Reading::Sample(value) => stated(series, value),
                        Reading::Gap(GapReason::Stale) => "Stale".to_string(),
                        Reading::Gap(GapReason::CollectorError) => "Error".to_string(),
                        other => panic!("{other:?}"),
                    };
                    assert_eq!(*now, value, "{page:#?}");
                    let peak = samples().map(|(_, value)| value).fold(0.0, f64::max);
                    let peak = stated(series, peak);
                    let peak = if series == 0 {
                        peak.replace(".0", "")
                    } else {
                        peak
                    };
                    assert!(summary.ends_with(&format!("peak {peak}")), "{page:#?}");
                    let top = stated(series, page.tops[series]).replace(".0", "");
                    assert_eq!(*scale, top, "{page:#?}");
                    let last = samples().next_back().unwrap().0 / SECOND;
                    let goes_on = over.is_none() && matches!(newest, Reading::Sample(_));
                    let end = if goes_on {
                        "now".to_string()
                    } else {
                        format!("14:00:{last:02} UTC")
                    };
                    assert_eq!(page.axis[series], end, "{page:#?}");
                    if series == 0 && peaks.last() != Some(&peak) {
                        peaks.push(peak);
                    }
                }
            }
            assert_eq!(peaks, ["40%", "250%", "40%"]);
        }
    }
}

/// The time axis ends now while something is read, and where the last line ends
/// once nothing is recorded any more.
#[test]
fn the_time_axis_says_where_it_ends() {
    let mut e = Explorer::start();
    let axis = |e: &Explorer| {
        let [cpu, resident] = [RECORDED_CPU_AXIS, RECORDED_RESIDENT_AXIS]
            .map(|axis| [e.text(axis.start), e.text(axis.end)]);
        assert_eq!(cpu, resident);
        cpu
    };
    e.record(300);
    assert_eq!(axis(&e), ["15 min ago", "now"], "nothing is there yet");
    e.record(301);
    e.scans(1..=5);
    e.click(recorded::entry(0).stop);
    e.scan(6);
    assert_eq!(axis(&e), ["15 min ago", "now"], "one goes on");
    e.host.end(301);
    e.scans(7..=9);
    assert_eq!(axis(&e), ["15 min before", "14:00:06 UTC"]);
    e.select(302);
    e.click(RECORD_BUTTON);
    assert_eq!(
        axis(&e),
        ["15 min before", "14:00:06 UTC"],
        "the graphs still end there"
    );
    e.scan(10);
    assert_eq!(axis(&e), ["15 min ago", "now"]);
    assert_eq!(recorded::axis_words(45_000, None, 0), ["45 s ago", "now"]);
}

/// Where nothing can be read the graphs stand still, whatever the reason and
/// however often it changes: the axis then says when the last sample was, and
/// `now` again with the next one.
#[test]
fn a_time_axis_that_stands_still_never_says_now() {
    let end = |e: &Explorer| e.text(RECORDED_CPU_AXIS.end);
    let mut e = Explorer::start();
    e.record(300);
    e.record(301);
    e.scans(1..=5);
    e.host.unreadable = true;
    for second in 6..=20 {
        e.scan(second);
        assert_eq!(end(&e), "14:00:05 UTC", "a scan failed at {second} s");
    }
    e.host.unreadable = false;
    e.scan(21);
    assert_eq!(end(&e), "now");
    e.tick(30 * SECOND);
    assert_eq!(end(&e), "14:00:21 UTC", "no scan comes");
    e.scan(31);
    assert_eq!(end(&e), "now");
    e.click(SAMPLING_PAUSE);
    assert_eq!(end(&e), "14:00:31 UTC", "paused");
    // Another recording that has read nothing yet moves nothing either.
    e.record(302);
    assert_eq!(end(&e), "14:00:31 UTC", "paused");
    e.click(SAMPLING_PAUSE);
    e.scan(40);
    assert_eq!(end(&e), "now");
}

/// Starting, stopping or an exit moves no other row, and neither does a
/// removal: the one that comes up in a free place is the only one moved.
#[test]
fn no_row_moves_but_the_one_that_comes_up() {
    let mut e = Explorer::start();
    for pid in 300..304 {
        e.record(pid);
    }
    e.scans(1..=2);
    let order = |e: &Explorer| e.children(RECORDED_ENTRIES);
    let before = order(&e);
    e.click(recorded::entry(2).stop);
    e.host.end(301);
    e.scan(3);
    assert_eq!(order(&e), before, "a stop and an exit");
    e.settle();
    e.click(recorded::entry(1).remove);
    assert_eq!(order(&e), before, "a removal");
    assert_eq!(e.slots(), [0, 2, 3]);
    let moved = |e: &Explorer| {
        e.moves
            .0
            .lock()
            .unwrap()
            .drain(..)
            .filter(|(_, parent)| *parent == Some(RECORDED_ENTRIES))
            .map(|(node, _)| node)
            .collect::<Vec<_>>()
    };
    moved(&e);
    e.record(304);
    assert_eq!(e.slots(), [0, 2, 3, 1], "the newest is last");
    let row = recorded::entry(1);
    assert_eq!(moved(&e), [row.rule, row.row]);
    // The first row has no line over it, whichever it is.
    let ruled = |e: &Explorer| {
        e.slots()
            .into_iter()
            .map(|slot| e.visible(recorded::entry(slot).rule))
            .collect::<Vec<_>>()
    };
    assert_eq!(ruled(&e), [false, true, true, true]);
    e.click(recorded::entry(0).stop);
    e.settle();
    e.click(recorded::entry(0).remove);
    assert_eq!(ruled(&e), [false, true, true]);
}

/// Every place has its two graphs from the start, and never another: recording
/// again and again, to the last, uses the same sixteen graphs of the session.
#[test]
fn a_place_keeps_its_two_graphs_for_every_recording() {
    let graphs = |e: &Explorer| {
        let view = lock_view(&e.view);
        let ty = view
            .dashboard()
            .unwrap()
            .namespace()
            .ty(srui_sdk::metrics::types::SERIES_GRAPH);
        e.session.with_store(|store| {
            (1..1_000)
                .map(NodeId::new)
                .filter(|node| {
                    store
                        .get_node(*node)
                        .is_some_and(|node| node.node_type == ty)
                })
                .collect::<Vec<_>>()
        })
    };
    let mut e = Explorer::start();
    let installed = graphs(&e);
    assert_eq!(installed.len(), 16);
    for slot in 0..MAX_RECORDINGS {
        let ids = recorded::entry(slot);
        assert!(installed.contains(&ids.cpu.graph) && installed.contains(&ids.resident.graph));
    }
    let mut second = 0;
    for round in 0..6 {
        for pid in 300..304 {
            e.record(pid);
        }
        second += 1;
        e.scan(second);
        assert_eq!(e.recorded().len(), 4, "round {round}");
        for pid in 300..304 {
            e.select(pid);
            e.click(RECORD_BUTTON);
        }
        e.settle();
        for slot in 0..MAX_RECORDINGS {
            assert_eq!(e.recorded().len(), 4 - slot);
            e.click(recorded::entry(slot).remove);
            e.settle();
        }
        second += 4;
    }
    assert_eq!(graphs(&e), installed);
}

/// The store's own rules, whatever a control offers: one that still records is
/// stopped before it can be removed, an ended one cannot be started again, and
/// one is not started twice.
#[test]
fn the_store_refuses_what_no_control_offers() {
    use srui_process_explorer::history::{RecordedState, StartRefusal};
    let mut e = Explorer::start();
    e.record(300);
    e.scans(1..=2);
    assert!(!lock_view(&e.view)
        .remove_recording(&e.session, 0, u64::MAX)
        .unwrap());
    assert_eq!(e.entries()[0].4, "Stop");
    let key = Host::key(300, "first");
    let refusal =
        |e: &Explorer, key: &ProcessKey| lock_view(&e.view).history().unwrap().start_refusal(key);
    assert_eq!(refusal(&e, &key), Some(StartRefusal::Recording));
    // Not the selection when it ends.
    e.select(301);
    e.host.end(300);
    e.scan(3);
    assert_eq!(refusal(&e, &key), Some(StartRefusal::Ended));
    let view = lock_view(&e.view);
    let held = view.history().unwrap().recorded(&key).unwrap();
    assert!(matches!(held.state(), RecordedState::Ended(3_000, _)));
}

/// A mark follows its row whatever is republished: started and stopped while
/// paused, then the columns changed.
#[test]
fn a_mark_survives_another_column_layout() {
    let mut e = Explorer::start();
    e.scan(1);
    e.click(SAMPLING_PAUSE);
    e.record(300);
    let toggle = |e: &mut Explorer, node: NodeId, on: bool| {
        let observed = e.session.current_revision();
        e.event(
            ALICE,
            observed,
            node,
            VALUE_CHANGED,
            vec![(PropertyRef::VALUE, Value::Bool(on))],
        )
        .unwrap();
    };
    toggle(&mut e, MV_COLUMN_CPU, false);
    assert_eq!(e.marked(MODEL), [300]);
    e.click(RECORD_BUTTON);
    toggle(&mut e, MV_COLUMN_CPU, true);
    assert!(e.marked(MODEL).is_empty());
    // Every row has a cell for every heading.
    toggle(&mut e, MV_COLUMN_PID, false);
    let cells: Vec<usize> = e.session.with_store(|store| {
        let model = store.get_model(MODEL).unwrap();
        let count = |value: &Value| match value {
            Value::List(cells) => cells.len(),
            other => panic!("{other:?}"),
        };
        model
            .items
            .values()
            .map(|item| count(&item.value))
            .collect()
    });
    let headings = match e.property(TABLE, PropertyRef::COLUMNS) {
        Some(Value::List(headings)) => headings.len(),
        other => panic!("{other:?}"),
    };
    assert!(cells.iter().all(|count| *count == headings), "{cells:?}");
}

/// Rule 4: what the live graphs read while a recording was stopped is not part
/// of it, also where its process stayed selected all along.
#[test]
fn the_time_a_recording_was_stopped_is_a_gap_of_it() {
    let mut e = Explorer::start();
    e.record(300);
    e.scans(1..=3);
    e.click(RECORD_BUTTON);
    e.scans(4..=6);
    assert_eq!(sampled(&e.live().unwrap()), [1, 2, 3, 4, 5, 6]);
    e.click(RECORD_BUTTON);
    e.scans(7..=8);
    let line = e.recorded().remove(0).1;
    assert_eq!(sampled(&line), [1, 2, 3, 7, 8]);
    assert_eq!(line[3], (3_001, Reading::Gap(GapReason::Paused)));
    let view = lock_view(&e.view);
    let held = view.history().unwrap();
    let states: Vec<u64> = held.recordings()[0]
        .history()
        .run_state()
        .iter()
        .map(|(at, _)| at)
        .collect();
    assert!(states.contains(&3_001), "the run state too: {states:?}");
}

/// Rule 4: an exit ends a recording however many other processes left with it,
/// though srtop remembers only so many that did.
#[test]
fn an_exit_among_many_ends_the_recording() {
    let mut host = Host::default();
    host.start(1, "i", "init");
    for pid in 300..400 {
        host.start(pid, "first", &format!("worker-{pid}"));
    }
    let mut e = Explorer::on(host, 900);
    // The busiest: the first of the list, and the first record to go.
    e.record(358);
    // Every process is tagged, so srtop keeps a record of each that leaves.
    e.select(1);
    e.click(TAG_DESCENDANTS);
    e.scan(1);
    for pid in 300..400 {
        e.host.end(pid);
    }
    e.scan(2);
    assert!(lock_view(&e.view)
        .last_seen()
        .get(&Host::key(358, "first"))
        .is_none());
    assert_eq!(e.entries()[0].2, "Ended 14:00:02 UTC");
    assert_eq!(e.entries()[0].4, "Remove");
}

/// An exit stays known for as long as its process is selected: after the
/// record of it has aged out, and after its recording was removed or has.
#[test]
fn an_ended_process_is_not_offered_again_while_it_stays_selected() {
    for removed in [true, false] {
        let mut e = Explorer::start();
        e.record(300);
        e.scans(1..=2);
        e.host.end(300);
        e.scan(3);
        e.settle();
        if removed {
            e.click(recorded::entry(0).remove);
            assert!(e.entries().is_empty());
            assert!(!e.enabled(RECORD_BUTTON));
        }
        for second in [500, 700, 1_000, 1_001] {
            e.scan(second);
        }
        assert!(e.entries().is_empty());
        assert!(!e.enabled(RECORD_BUTTON), "removed: {removed}");
        assert_eq!(e.help(RECORD_BUTTON), PROCESS_ENDED);
        assert_eq!(
            e.text(window::HISTORY_CAPTION),
            "Not recorded. The process ended at 14:00:03 UTC."
        );
    }
}

/// Rule 4 and R5: a thread goes on being recorded while user threads are
/// hidden, and its exit is seen.
#[test]
fn a_recorded_thread_is_read_while_threads_are_hidden() {
    let mut host = Host::default();
    host.start(1, "i", "init");
    host.start(300, "first", "worker");
    host.threads = vec![(300, 301, "helper".into()), (300, 302, "other".into())];
    let mut e = Explorer::on(host, 900);
    let observed = e.session.current_revision();
    let show = |e: &mut Explorer, observed: u64, on: bool| {
        e.event(
            ALICE,
            observed,
            MV_USER_THREADS,
            VALUE_CHANGED,
            vec![(PropertyRef::VALUE, Value::Bool(on))],
        )
        .unwrap();
    };
    show(&mut e, observed, true);
    e.scan(1);
    let item = e.session.with_store(|store| {
        let model = store.get_model(MODEL).unwrap();
        let helper = |value: &Value| match value {
            Value::List(cells) => cells.contains(&Value::from("helper")),
            _ => false,
        };
        let row = model.items.values().find(|item| helper(&item.value));
        row.expect("the thread is listed").item_id
    });
    e.select_in(TABLE, item);
    e.click(RECORD_BUTTON);
    e.scan(2);
    let observed = e.session.current_revision();
    show(&mut e, observed, false);
    e.scans(3..=5);
    assert_eq!(
        e.session
            .with_store(|store| store.get_model(MODEL).unwrap().item_count()),
        2
    );
    assert_eq!(sampled(&e.recorded()[0].1), [2, 3, 4, 5]);
    e.host.threads.remove(0);
    e.scan(6);
    assert!(
        e.entries()[0].2.contains("Ended 14:00:06 UTC"),
        "{:?}",
        e.entries()
    );
    // Nothing recorded needs them any more.
    assert!(!lock_view(&e.view).threads_requested());
}

/// A scan that could not read which host it is on still lists the same
/// processes: the table says so, and so does a recording.
#[test]
fn a_scan_without_the_host_s_name_is_recorded() {
    let mut e = Explorer::start();
    e.record(300);
    e.scans(1..=2);
    e.host.nameless = true;
    e.scans(3..=4);
    assert_eq!(e.marked(MODEL), [300]);
    assert_eq!(sampled(&e.recorded()[0].1), [1, 2, 3, 4]);
    // And no exit is concluded from a scan that cannot say whose PIDs it has.
    e.host.end(300);
    e.scan(5);
    assert_eq!(e.entries()[0].4, "Stop");
    e.host.nameless = false;
    e.scan(6);
    assert_eq!(e.entries()[0].2, "Ended 14:00:06 UTC");
}

/// A recording that is as long as one can be loses nothing of what its graph
/// showed when it is stopped or its process ends, at either bound: the number
/// of samples, and their age.
#[test]
fn closing_a_full_recording_drops_no_sample() {
    for (interval, samples) in [(500, 903), (1_000, 903), (2_000, 452)] {
        let mut e = Explorer::start();
        e.record(300);
        e.record(301);
        for step in 1..=samples {
            e.set_clock(step * interval);
            lock_view(&e.view).refresh(&e.session, &mut e.host).unwrap();
        }
        let shown = e.recorded();
        e.click(recorded::entry(0).stop);
        e.host.end(301);
        e.set_clock((samples + 1) * interval);
        lock_view(&e.view).refresh(&e.session, &mut e.host).unwrap();
        for ((_, before), (_, after)) in shown.iter().zip(e.recorded()) {
            assert!(before.len() >= 450, "{interval}: {}", before.len());
            assert_eq!(after, *before, "every {interval} ms");
        }
    }
}

/// The store stays within its bound when a Stop leaves the live view behind,
/// and a process it has no room for is refused before its control is pressed,
/// with the reason.
#[test]
fn what_identifies_a_process_counts_against_the_memory_bound() {
    let mut host = Host::default();
    host.start(1, "i", "init");
    for (pid, bytes) in [(300, 60 << 10), (301, 60 << 10), (302, 150 << 10)] {
        host.start(pid, &"x".repeat(bytes), &format!("worker-{pid}"));
    }
    let mut e = Explorer::on(host, 900);
    let held = |e: &Explorer| lock_view(&e.view).history().unwrap().bytes();
    e.select(302);
    assert!(
        !e.enabled(RECORD_BUTTON),
        "refused at once, without a sample"
    );
    assert_eq!(e.help(RECORD_BUTTON), TOO_LARGE);
    assert_eq!(e.text(window::HISTORY_CAPTION), TOO_LARGE);
    e.record(300);
    e.scans(1..=2);
    assert!(held(&e) <= MAX_RECORDINGS_BYTES);
    e.select(301);
    assert!(!e.enabled(RECORD_BUTTON));
    assert_eq!(e.help(RECORD_BUTTON), MEMORY_FULL);
    assert_eq!(e.text(window::HISTORY_CAPTION), MEMORY_FULL);
    // The room for it was kept when the recording was started.
    e.select(300);
    e.click(RECORD_BUTTON);
    e.scan(3);
    assert_eq!(sampled(&e.live().unwrap()), [1, 2, 3]);
    assert!(held(&e) <= MAX_RECORDINGS_BYTES, "{}", held(&e));
    e.settle();
    e.click(recorded::entry(0).remove);
    e.record(301);
}

/// A process that renames itself at every sample: the page and its graphs say
/// the newest name, at most once in ten seconds, and the two agree.
#[test]
fn a_recording_takes_a_new_name_at_most_every_ten_seconds() {
    let mut e = Explorer::start();
    e.record(300);
    let mut names = Vec::new();
    for second in 1..=30 {
        e.host.start(300, "first", &format!("name-{second}"));
        e.scan(second);
        let name = e.entries()[0].1.clone();
        assert_eq!(e.recorded()[0].0, name);
        if names.last() != Some(&name) {
            names.push(name);
        }
    }
    assert_eq!(names, ["name-1", "name-11", "name-21"]);
    e.scans(31..=32);
    assert_eq!(e.entries()[0].1, "name-30", "the last one is not missed");
}

/// What is stopped or ended is not read again at every sample.
#[test]
fn a_closed_recording_costs_no_work_per_sample() {
    let mut e = Explorer::start();
    for pid in 300..304 {
        e.record(pid);
    }
    e.scans(1..=5);
    let compared = |e: &Explorer| {
        let view = lock_view(&e.view);
        view.dashboard().unwrap().recorded_series_compared()
    };
    let before = compared(&e);
    e.scan(6);
    assert_eq!(compared(&e) - before, 8, "two series of each that goes on");
    for slot in 0..3 {
        e.click(recorded::entry(slot).stop);
    }
    let closed = e.recorded();
    let before = compared(&e);
    e.scans(7..=16);
    assert_eq!(compared(&e) - before, 20, "the two of the one that goes on");
    assert_eq!(e.recorded()[..3], closed[..3]);
}

/// A change whose rows, graphs or texts a commit refused is not lost: it is
/// tried again, also while no sample comes.
#[test]
fn a_refused_publication_of_a_recording_is_tried_again_while_paused() {
    let model = |slot: u64| FIRST_MODEL + slot * MODELS_PER_GRAPH;
    for refused in [model(8), MODEL.get(), RECORDED_FIGURE.get()] {
        let mut e = Explorer::start();
        e.scans(1..=2);
        e.click(SAMPLING_PAUSE);
        e.select(300);
        *e.refuse.0.lock().unwrap() = vec![refused];
        e.click(RECORD_BUTTON);
        let shown = |e: &Explorer| {
            let marked = e.marked(MODEL) == [300];
            marked && e.recorded().len() == 1 && e.visible(RECORDED_FIGURE)
        };
        assert!(!shown(&e), "{refused}: refused");
        // Nothing but the commit of the cells writes their headings.
        let marked = !e.marked(MODEL).is_empty();
        let heading = Value::from(if marked { MARK_HEADING } else { "" });
        assert_eq!(e.headings(TABLE)[1], heading, "{refused}");
        e.tick(3 * SECOND);
        assert!(!shown(&e), "{refused}: refused again");
        e.refuse.0.lock().unwrap().clear();
        e.tick(4 * SECOND);
        assert!(shown(&e), "{refused}");
        e.settle();
        assert!(
            lock_view(&e.view).dashboard_stale_due().is_none(),
            "{refused}: and then nothing is due"
        );
    }
}

/// Nothing of a recording is left in the window once it has left the page:
/// not for a client that attaches later either.
#[test]
fn a_removed_recording_leaves_nothing_in_the_tree() {
    let mut e = Explorer::start();
    e.host.start(301, "first", "secretive");
    e.scan(1);
    e.record(301);
    e.scan(2);
    e.select(302);
    e.settle();
    e.click(recorded::entry(0).stop);
    e.settle();
    e.click(recorded::entry(0).remove);
    let ids = recorded::entry(0);
    for node in [ids.name, ids.process, ids.state] {
        assert_eq!(e.text(node), "", "{node:?}");
    }
    let left = e.session.with_store(|store| {
        recorded_nodes()
            .filter_map(|node| store.get_node(node))
            .map(|node| format!("{node:?}"))
            .filter(|node| node.contains("secretive") || node.contains("PID 301"))
            .collect::<Vec<_>>()
    });
    assert!(left.is_empty(), "{left:?}");
    for graph in Explorer::graph_slots(0) {
        assert!(e.lines(graph).is_empty());
    }
}

/// A command of a context menu is about the row its window shows selected:
/// where another client has selected another process since, it brings the
/// inspector back to that row first, as a right-click on a row not selected
/// does. The button stands over the graphs of the process it is for, which
/// every window shows.
#[test]
fn a_context_menu_s_command_is_about_the_row_its_window_shows() {
    for menu in [CT_RECORD, CR_RECORD] {
        let mut e = Explorer::start();
        let others = e.row(MODEL, 301).unwrap().0;
        e.select(300);
        let now = e.session.current_revision();
        e.select_as(BOB, now, TABLE, others);
        // Alice still has 300 selected: her right-click on it reports nothing.
        e.click(menu);
        assert_eq!(e.marked(MODEL), [300], "{menu:?}");
        assert_eq!(e.text(window::INSPECTOR_TITLE), "worker-300");
        // Bob still has 301 selected. The word is of Alice's row now.
        e.click_as(BOB, menu);
        assert_eq!(e.marked(MODEL), [300], "{menu:?}");
        assert_eq!(
            e.text(window::STATUS_LEFT),
            "Nothing stopped: worker-301 (PID 301) is not being recorded."
        );
        e.click_as(BOB, menu);
        assert_eq!(e.marked(MODEL), [300, 301], "{menu:?}");
        // The button is for the process the inspector names, whoever selected
        // it.
        e.click(RECORD_BUTTON);
        assert_eq!(e.marked(MODEL), [300], "{menu:?}");
        e.select(300);
        e.click(menu);
        assert!(e.marked(MODEL).is_empty(), "{menu:?}");
        // What she selects then is hers again.
        e.select(302);
        e.click(menu);
        assert_eq!(e.marked(MODEL), [302], "{menu:?}");
    }
}

/// A selection that a search replaced before it arrived is no selection: it
/// starts and stops nothing, and neither does the command sent with it.
#[test]
fn a_selection_a_search_has_replaced_records_nothing() {
    let mut e = Explorer::start();
    e.record(302);
    e.select(300);
    let before = e.session.current_revision();
    let late = e.row(MODEL, 303).unwrap().0;
    lock_view(&e.view)
        .set_search_from(&e.session, ALICE, "worker-302")
        .unwrap();
    assert_eq!(e.label(RECORD_BUTTON), "Stop Recording", "the match");
    e.select_as(ALICE, before, TABLE, late);
    assert_eq!(e.label(RECORD_BUTTON), "Stop Recording", "still the match");
    for control in RECORD_CONTROLS {
        e.press(before, control);
        assert_eq!(e.marked(MODEL), [302], "{control:?}");
        assert_eq!(
            e.text(window::STATUS_LEFT),
            srui_process_explorer::refresh::CHANGED_MEANWHILE,
            "{control:?}"
        );
    }
    // Once her window shows the match, the command is about it.
    e.click(CT_RECORD);
    assert!(e.marked(MODEL).is_empty());
}

const MENUS: [NodeId; 3] = [MP_RECORD, CT_RECORD, CR_RECORD];

/// The inspector's commands are about the process it named to the client that
/// gave them. An older selection of that client's own says nothing else, also
/// where the inspector has come back to it.
#[test]
fn a_command_in_the_inspector_is_about_the_process_it_named() {
    for control in [RECORD_BUTTON, TAG_TOGGLE, MP_RECORD] {
        let mut e = Explorer::start();
        e.select(300);
        e.select_by(BOB, 301);
        // Alice reads of 301 and presses the button; 300 is there again before
        // that arrives.
        let seen = e.session.current_revision();
        e.select_by(BOB, 300);
        let (marked, tags) = (e.marked(MODEL), e.label(TAG_TOGGLE));
        e.press(seen, control);
        assert_eq!(
            (e.marked(MODEL), e.label(TAG_TOGGLE)),
            (marked, tags),
            "{control:?}"
        );
        assert_eq!(e.said(), refresh::CHANGED_MEANWHILE, "{control:?}");
        // One she gives when it names 300 to her is about 300, and a row she
        // selects herself is meant at once, before the inspector names it.
        let seen = e.session.current_revision();
        e.press(seen, control);
        let seen = e.session.current_revision();
        let next = e.row(MODEL, 302).unwrap().0;
        e.select_as(ALICE, seen, TABLE, next);
        if control == TAG_TOGGLE {
            assert_eq!(e.label(control), "Tag", "302 is not tagged");
        } else {
            assert_eq!(e.marked(MODEL), [300]);
            e.press(seen, control);
            // (It said Stop, of 300.)
            assert_eq!(
                e.said(),
                "Nothing stopped: worker-302 (PID 302) is not being recorded."
            );
        }
    }
}

/// A row selected before the match of a search came is replaced by it in that
/// window. A command given on that row is not for the match, also where the
/// letters typed before had the same one.
#[test]
fn a_command_on_a_row_a_match_replaced_is_for_no_process() {
    let mut e = Explorer::start();
    let search = |e: &Explorer, text: &str| {
        lock_view(&e.view)
            .set_search_from(&e.session, ALICE, text)
            .unwrap();
    };
    search(&e, "r-302");
    let first = e.session.current_revision();
    search(&e, "worker-302");
    let other = e.row(MODEL, 303).unwrap().0;
    e.select_as(ALICE, first, TABLE, other);
    for control in RECORD_CONTROLS {
        if control != RECORD_BUTTON {
            e.press(first, control);
            assert!(e.marked(MODEL).is_empty(), "{control:?}");
            assert_eq!(e.said(), refresh::CHANGED_MEANWHILE, "{control:?}");
        }
    }
    // Her window shows the match now.
    e.click(CT_RECORD);
    assert_eq!(e.marked(MODEL), [302]);
}

/// A row that leaves the list, or a branch its window has collapsed, is not
/// selected there any more, and comes back without being selected. A command
/// that no selection precedes is then not for it where another client has
/// selected another one.
#[test]
fn a_selection_its_window_has_dropped_is_not_acted_on() {
    for tree in [false, true] {
        for menu in MENUS {
            let mut e = Explorer::start();
            lock_view(&e.view).set_view(&e.session, Some(tree)).unwrap();
            e.select(300);
            e.select_by(BOB, 301);
            if tree {
                e.disclose(ALICE, 1, false);
                e.disclose(ALICE, 1, true);
            } else {
                e.filter("worker-301");
                e.filter("");
            }
            e.click(menu);
            let model = if tree { TREE_MODEL } else { MODEL };
            assert!(e.marked(model).is_empty(), "{menu:?}, tree {tree}");
            assert_eq!(e.said(), refresh::CHANGED_MEANWHILE);
            // A right-click on the row reports it again, and then it is meant.
            e.select(300);
            e.click(menu);
            assert_eq!(e.marked(model), [300], "{menu:?}, tree {tree}");
        }
    }
}

/// With one user no command is ever refused for what another could have done:
/// each ordinary way to a process, and the command at once, in every place.
#[test]
fn one_user_s_command_is_always_carried_out() {
    type Way = (&'static str, fn(&mut Explorer) -> u64);
    let ways: [Way; 8] = [
        ("a click on another row, and at once", |e| {
            e.select(301);
            let seen = e.session.current_revision();
            let row = e.row(MODEL, 300).unwrap().0;
            e.select_as(ALICE, seen, TABLE, row);
            seen
        }),
        ("the same over samples and exits", |e| {
            e.select(301);
            let seen = e.session.current_revision();
            e.host.end(305);
            e.scan(1);
            let row = e.row(MODEL, 300).unwrap().0;
            e.select_as(ALICE, seen, TABLE, row);
            e.host.end(304);
            e.scan(2);
            seen
        }),
        ("a search, letter by letter", |e| {
            e.select(301);
            let mut seen = 0;
            for text in ["r-300", "er-300", "worker-300"] {
                seen = e.session.current_revision();
                lock_view(&e.view)
                    .set_search_from(&e.session, ALICE, text)
                    .unwrap();
            }
            // The match of the first letters, which is that of the last.
            seen
        }),
        ("a row selected after a search", |e| {
            lock_view(&e.view)
                .set_search_from(&e.session, ALICE, "301")
                .unwrap();
            e.select(300);
            e.session.current_revision()
        }),
        ("a filter that hides its row, and shows it", |e| {
            e.select(300);
            e.filter("worker-301");
            e.filter("");
            e.session.current_revision()
        }),
        ("the tree and back", |e| {
            e.select(300);
            for tree in [true, false] {
                lock_view(&e.view).set_view(&e.session, Some(tree)).unwrap();
            }
            e.session.current_revision()
        }),
        ("three rows in a row, over a slow connection", |e| {
            e.select(302);
            let seen = e.session.current_revision();
            let mut answered = seen;
            for pid in [303, 301, 300] {
                // The window shows srtop's answer to the one before.
                answered = e.session.current_revision();
                let row = e.row(MODEL, pid).unwrap().0;
                e.select_as(ALICE, seen, TABLE, row);
            }
            answered
        }),
        ("a command that is forty samples late", |e| {
            e.select(300);
            let seen = e.session.current_revision();
            e.scans(1..=40);
            seen
        }),
    ];
    for (way, go) in ways {
        for control in RECORD_CONTROLS {
            let mut e = Explorer::start();
            let seen = go(&mut e);
            e.press(seen, control);
            assert_eq!(e.marked(MODEL), [300], "{way}: {control:?}");
        }
    }
    // A window opened anew shows nothing selected, and the inspector's process.
    for searched in [false, true] {
        for control in RECORD_CONTROLS {
            let mut e = Explorer::start();
            if searched {
                lock_view(&e.view)
                    .set_search_from(&e.session, BOB, "301")
                    .unwrap();
            }
            e.select_by(BOB, 300);
            e.click(control);
            assert_eq!(e.marked(MODEL), [300], "{control:?}");
            let promoted = e.property(TABLE, PropertyRef::VALUE);
            assert_eq!(promoted, None, "the match is not selected in a new window");
        }
    }
    // A branch collapsed over the selected row: nothing is selected, as the
    // window shows, and each menu says so.
    let mut e = Explorer::start();
    lock_view(&e.view).set_view(&e.session, Some(true)).unwrap();
    e.select(300);
    e.disclose(ALICE, 1, false);
    e.disclose(ALICE, 1, true);
    for menu in MENUS {
        e.click(menu);
        assert_eq!(e.said(), NOTHING_SELECTED, "{menu:?}");
    }
    e.select(300);
    e.click(MP_RECORD);
    assert_eq!(e.marked(TREE_MODEL), [300]);
}

/// Stop is for the recording that was there when it was chosen: not for a new
/// one of the same process, begun before it arrives.
#[test]
fn a_stop_is_not_for_a_recording_begun_since() {
    for control in RECORD_CONTROLS {
        let mut e = Explorer::start();
        e.record(300);
        let seen = e.session.current_revision();
        e.click_as(BOB, recorded::RECORD_BUTTON);
        e.settle();
        e.click_as(BOB, recorded::entry(0).remove);
        e.click_as(BOB, recorded::RECORD_BUTTON);
        assert_eq!(e.marked(MODEL), [300]);
        e.press(seen, control);
        assert_eq!(e.marked(MODEL), [300], "{control:?}");
        assert_eq!(
            e.said(),
            "Nothing stopped: the recording of worker-300 (PID 300) was started again meanwhile."
        );
        e.click(control);
        assert!(e.marked(MODEL).is_empty(), "{control:?}");
    }
}

/// A command of a menu is never lost for what another client selected while it
/// was on its way: it is carried out on its own row, or refused in words.
#[test]
fn a_menu_s_command_never_goes_unanswered() {
    for menu in MENUS {
        let mut e = Explorer::start();
        for pid in 300..304 {
            e.record(pid);
        }
        e.select(300);
        let seen = e.session.current_revision();
        // At four recordings held, none can be started of this one.
        e.select_by(BOB, 304);
        assert!(!e.enabled(RECORD_BUTTON));
        let outcome = e.event(ALICE, seen, menu, ACTIVATE, Vec::new());
        assert!(
            matches!(outcome, Ok(EventOutcome::Processed { .. })),
            "{menu:?}: {outcome:?}"
        );
        if menu == MP_RECORD {
            assert_eq!(e.marked(MODEL), [300, 301, 302, 303]);
            assert_eq!(e.said(), refresh::CHANGED_MEANWHILE);
        } else {
            assert_eq!(e.marked(MODEL), [301, 302, 303], "{menu:?}");
        }
    }
}

/// A tag whose commit was refused was put back, and the status bar says that:
/// not what an earlier request was refused for, and not nothing.
#[test]
fn a_tag_that_could_not_be_published_is_said() {
    use srui_process_explorer::chrome::CT_TAG;
    for paused in [false, true] {
        for refused_before in [false, true] {
            let mut e = Explorer::start();
            if refused_before {
                lock_view(&e.view)
                    .request_tags(&e.session, refresh::TagRequest::Toggle)
                    .unwrap();
            }
            e.select(300);
            if paused {
                e.click(SAMPLING_PAUSE);
            }
            *e.refuse.0.lock().unwrap() = vec![MODEL.get()];
            e.press(e.session.current_revision(), CT_TAG);
            assert_eq!(e.label(TAG_TOGGLE), "Tag");
            assert_eq!(e.said(), refresh::TAGS_NOT_PUBLISHED);
            e.refuse.0.lock().unwrap().clear();
            e.click(CT_TAG);
            assert_eq!(e.label(TAG_TOGGLE), "Untag");
            assert_ne!(e.said(), refresh::TAGS_NOT_PUBLISHED);
        }
    }
}

/// What the status bar says for ten seconds goes also where the commit that
/// takes it back is refused: that is tried again, once a second, with no sample
/// and nothing else due.
#[test]
fn a_notice_that_could_not_be_taken_back_is_tried_again() {
    let mut e = Explorer::start();
    e.click(SAMPLING_PAUSE);
    e.click(CT_RECORD);
    assert_eq!(e.said(), NOTHING_SELECTED);
    *e.refuse.0.lock().unwrap() = vec![window::STATUS_LEFT.get()];
    for second in 10..13 {
        e.tick(second * SECOND);
        assert_eq!(e.said(), NOTHING_SELECTED, "refused");
        assert_eq!(
            lock_view(&e.view).dashboard_stale_due(),
            Some(refresh::OBSERVATION_RECHECK),
            "due again, and not at once"
        );
    }
    e.refuse.0.lock().unwrap().clear();
    e.tick(13 * SECOND);
    assert_eq!(e.said(), "7 processes · none selected");
    assert!(lock_view(&e.view).dashboard_stale_due().is_none());
}

/// Every way two users have been found to cross (the reviews of PX-073-G20 and
/// G21), with the process a Start is then for in each place: the one its user
/// was shown or chose, or none, which is said. (What the word Stop is for, and
/// a control that is disabled meanwhile, have tests of their own.)
#[test]
fn a_command_is_for_the_process_its_user_means_or_for_none() {
    /// What happened, and the revision Alice's window shows when she gives the
    /// command.
    type Crossing = fn(&mut Explorer) -> u64;
    /// For the button, the Process menu and a context menu.
    type Meant = [Option<u32>; 3];
    fn search(e: &Explorer, client: &[u8], pid: u32) -> u64 {
        let before = e.session.current_revision();
        lock_view(&e.view)
            .set_search_from(&e.session, client, &format!("worker-{pid}"))
            .unwrap();
        before
    }
    fn select_at(e: &mut Explorer, client: &[u8], seen: u64, pid: u32) {
        let row = e.row(MODEL, pid).unwrap().0;
        e.select_as(client, seen, TABLE, row);
    }
    fn clear(e: &mut Explorer, seen: u64) {
        let cleared = TypeRef::EVENT_SELECTION_CHANGED;
        e.event(ALICE, seen, TABLE, cleared, Vec::new())
            .expect("admitted");
    }
    fn switch(e: &Explorer, tree: bool) {
        lock_view(&e.view).set_view(&e.session, Some(tree)).unwrap();
    }
    /// Alice had 300 selected and tagged it in its context menu, which `other`
    /// has Bob take the inspector from just before that arrives. Her window
    /// then shows what Bob did, and not yet that the inspector is back at 300.
    fn brought_back(e: &mut Explorer, other: fn(&mut Explorer)) -> u64 {
        e.select(300);
        let seen = e.session.current_revision();
        other(e);
        let shown = e.session.current_revision();
        e.press(seen, srui_process_explorer::chrome::CT_TAG);
        assert_eq!(e.text(window::INSPECTOR_TITLE), "worker-300");
        shown
    }
    let crossings: [(&str, Crossing, Meant); 23] = [
        (
            "a command brought the inspector back, and the other's match is selected here",
            |e| {
                brought_back(e, |e| {
                    search(e, BOB, 302);
                })
            },
            [None, None, Some(302)],
        ),
        (
            "the same, and the other's process is read",
            |e| brought_back(e, |e| e.select_by(BOB, 302)),
            [None, None, Some(300)],
        ),
        (
            "the other user's process is read, and gone again",
            |e| {
                e.select(300);
                e.select_by(BOB, 301);
                let seen = e.session.current_revision();
                e.select_by(BOB, 300);
                seen
            },
            [None, None, Some(300)],
        ),
        (
            "the other user's process is read",
            |e| {
                e.select(300);
                e.select_by(BOB, 301);
                e.session.current_revision()
            },
            [Some(301), None, Some(300)],
        ),
        (
            "the other user's search in between, and the same process again",
            |e| {
                e.select_by(BOB, 300);
                let seen = e.session.current_revision();
                search(e, BOB, 302);
                e.select_by(BOB, 300);
                seen
            },
            [Some(300); 3],
        ),
        (
            "nothing is selected here, and the other user's process is read",
            |e| {
                e.select_by(BOB, 301);
                e.session.current_revision()
            },
            [Some(301); 3],
        ),
        (
            "and it is another one by then",
            |e| {
                e.select_by(BOB, 301);
                let seen = e.session.current_revision();
                e.select_by(BOB, 302);
                seen
            },
            [None; 3],
        ),
        (
            "a row selected between two equal matches of one's own search",
            |e| {
                search(e, ALICE, 302);
                let seen = search(e, ALICE, 302);
                select_at(e, ALICE, seen, 303);
                seen
            },
            [None; 3],
        ),
        (
            "the same, once the window shows the match",
            |e| {
                search(e, ALICE, 302);
                let seen = search(e, ALICE, 302);
                select_at(e, ALICE, seen, 303);
                e.session.current_revision()
            },
            [Some(302); 3],
        ),
        (
            "one's own search at once, where the window shows the row alone",
            |e| {
                e.select(300);
                search(e, ALICE, 302) + 1
            },
            [Some(302); 3],
        ),
        (
            "one's own search for another process, not shown yet",
            |e| {
                search(e, ALICE, 301);
                search(e, ALICE, 302)
            },
            [None, None, Some(301)],
        ),
        (
            "the other user's search, where the window shows the row alone",
            |e| {
                e.select_by(BOB, 300);
                search(e, BOB, 302) + 1
            },
            [None, None, Some(302)],
        ),
        (
            "a row selected between two equal matches of the other user's search",
            |e| {
                search(e, BOB, 300);
                let seen = search(e, BOB, 300);
                select_at(e, ALICE, seen, 301);
                seen
            },
            [None; 3],
        ),
        (
            "the selected row was filtered away and is back",
            |e| {
                e.select(300);
                e.select_by(BOB, 301);
                e.filter("worker-301");
                e.filter("");
                e.session.current_revision()
            },
            [Some(301), None, None],
        ),
        (
            "the selected row was collapsed away and is back",
            |e| {
                switch(e, true);
                e.select(300);
                e.select_by(BOB, 301);
                e.disclose(ALICE, 1, false);
                e.disclose(ALICE, 1, true);
                e.session.current_revision()
            },
            [Some(301), None, None],
        ),
        (
            "a row of the list selected after the other user switched to the tree",
            |e| {
                e.select(300);
                let seen = e.session.current_revision();
                let row = e.row(MODEL, 301).unwrap().0;
                switch(e, true);
                e.select_as(ALICE, seen, TABLE, row);
                seen
            },
            [None; 3],
        ),
        (
            "the same, once the window shows the tree",
            |e| {
                e.select(300);
                let seen = e.session.current_revision();
                let row = e.row(MODEL, 301).unwrap().0;
                switch(e, true);
                e.select_as(ALICE, seen, TABLE, row);
                e.session.current_revision()
            },
            [Some(300); 3],
        ),
        (
            "a match that came and went, which a snapshot leaves out",
            |e| {
                e.select(300);
                search(e, BOB, 301);
                e.select_by(BOB, 302);
                e.session.current_revision()
            },
            [Some(302), None, None],
        ),
        (
            "a row selected after reading another, which the other user selects again",
            |e| {
                e.select_by(BOB, 300);
                let seen = e.session.current_revision();
                select_at(e, ALICE, seen, 301);
                e.select_by(BOB, 300);
                seen
            },
            [None, None, Some(301)],
        ),
        (
            "nothing selected any more after reading, and the same again",
            |e| {
                e.select_by(BOB, 300);
                let seen = e.session.current_revision();
                clear(e, seen);
                select_at(e, BOB, e.session.current_revision(), 300);
                seen
            },
            [None; 3],
        ),
        (
            "three rows under one revision, the answer to the second shown",
            |e| {
                let seen = e.session.current_revision();
                select_at(e, ALICE, seen, 300);
                select_at(e, ALICE, seen, 301);
                let answered = e.session.current_revision();
                select_at(e, ALICE, seen, 302);
                answered
            },
            [Some(302); 3],
        ),
        (
            "the same with the other user's selection after them",
            |e| {
                let seen = e.session.current_revision();
                select_at(e, ALICE, seen, 300);
                select_at(e, ALICE, seen, 301);
                let answered = e.session.current_revision();
                select_at(e, ALICE, seen, 302);
                e.select_by(BOB, 303);
                answered
            },
            [None, None, Some(302)],
        ),
        (
            "both selected the same row",
            |e| {
                e.select(300);
                e.select_by(BOB, 300);
                e.session.current_revision()
            },
            [Some(300); 3],
        ),
    ];
    for (what, cross, meant) in crossings {
        let places = [
            (RECORD_BUTTON, meant[0]),
            (MP_RECORD, meant[1]),
            (CT_RECORD, meant[2]),
            (CR_RECORD, meant[2]),
        ];
        for (control, meant) in places {
            let mut e = Explorer::start();
            let seen = cross(&mut e);
            e.press(seen, control);
            let in_tree = e.row(MODEL, 300).is_none();
            let marked = e.marked(if in_tree { TREE_MODEL } else { MODEL });
            assert_eq!(marked, Vec::from_iter(meant), "{what}: {control:?}");
            if meant.is_none() {
                assert_eq!(e.said(), refresh::CHANGED_MEANWHILE, "{what}: {control:?}");
            }
        }
    }
}
