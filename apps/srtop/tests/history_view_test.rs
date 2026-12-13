//! PX-091 acceptance in process: the Live/History view, driven through the
//! runtime's own event path (`Session::process_event`) with every commit
//! applied to a client replica, a fake clock and scripted scans (D1 §§6.3,
//! 11, 12, 18).
//!
//! * Choosing a past sample never rewinds the live revision: every History
//!   commit is a new authoritative commit (`new == base + 1`) that touches
//!   only the view's own nodes and model, while the live table, inspector
//!   and collection keep moving forward.
//! * History takes every process action off: a pending intent is withdrawn,
//!   Prepare and Confirm are published disabled and refused even when forged,
//!   and returning to Live brings no old intent back and executes nothing.
//! * A PID reused by a newer process is two visibly different rows, and the
//!   history being inspected is kept while History is shown.
//! * A choice or step that changes nothing commits nothing; an unchanging host
//!   stays an idle wire in History; a refused commit puts the choice back.
//!
//! The view's wording and bounds are tested in `src/history_view.rs`, the
//! reconnect labels at the wire in `continuity_test.rs`, and the native
//! client over SSH in `ProcessExplorerAutomationTests.swift`.

use srui_process_explorer::actions::{
    lock_actions, ActionGate, ActionMode, Authorized, DryRunExecutor, Execution, ProcessActions,
    Refusal, SharedActions,
};
use srui_process_explorer::history::{History, HistoryConfig, Recording, RecordingId};
use srui_process_explorer::history_view::{
    Mode, Step, HISTORY_EARLIER, HISTORY_LATER, HISTORY_LIVE, HISTORY_MODEL, HISTORY_NEWEST,
    HISTORY_OLDEST, HISTORY_SHOW, HISTORY_STATUS, HISTORY_TABLE, HISTORY_TIME_ROW, HISTORY_VIEW,
};
use srui_process_explorer::owner::Accounts;
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView};
use srui_process_explorer::source::*;
use srui_process_explorer::{
    install_actions, install_history_view, install_inspector, ACTION_PREPARE, INSPECTOR_METRICS,
    MODEL, TABLE,
};
use srui_sdk::{
    CommitValidator, EnumToken, ItemId, ModelId, NodeId, Operation, PropertyRef, TypeRef, Value,
    Visibility, ACTIVATE, ENABLED, TEXT,
};
use srui_semantic_tree::{Event as DomainEvent, SemanticStore, StoreError};
use srui_sessiond::{EventOutcome, Session};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

const CLIENT: &[u8] = b"px091-client";
const SOURCE: &str = "px091-fixture";
const ME: u32 = 1000;
const SECOND: u64 = 1000;

fn key(pid: u32, token: &str) -> ProcessKey {
    ProcessKey {
        source: SourceId(SOURCE.into()),
        host: Observed::Known(HostId("px091-host".into())),
        boot: Observed::Known(BootId("px091-boot".into())),
        pid_namespace: Observed::Known(PidNamespaceId(7)),
        pid: Observed::Known(pid),
        creation: CreationToken::Opaque(token.into()),
        thread: None,
    }
}

/// One record of mine; `ticks` of CPU in the source's one-second interval
/// (so 10 ticks at 100 per second is 10% of one CPU).
fn record(pid: u32, token: &str, name: &str, ticks: u64) -> ProcessRecord {
    ProcessRecord {
        kind: KIND_NOT_COLLECTED,
        lineage: Lineage::new(1, u64::from(pid)),
        owner: Observed::Known(ME),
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

fn usual(ticks: u64) -> Vec<ProcessRecord> {
    vec![record(1, "i", "init", 1), record(300, "w", "worker", ticks)]
}

/// Publishes `steps` in turn, then repeats the last.
struct Steps {
    steps: Vec<Vec<ProcessRecord>>,
    /// Steps whose scan cannot say what it missed: every absent row is kept,
    /// unconfirmed, and no exit is established.
    unenumerable: std::collections::BTreeSet<usize>,
    next: usize,
}

impl ProcessSource for Steps {
    fn status_text(&self) -> &str {
        "Read-only · PX-091 fixture"
    }

    fn accounts(&self) -> Accounts {
        Accounts::fixed(ME, &[(ME, "alice")])
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let index = self.next.min(self.steps.len() - 1);
        self.next += 1;
        ProcessSnapshot {
            source: SourceId(SOURCE.into()),
            sampled_at: SnapshotTime(
                UNIX_EPOCH + Duration::from_secs(1_800_000_000 + index as u64),
            ),
            records: self.steps[index].clone(),
            vanished: 0,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness: if self.unenumerable.contains(&index) {
                Completeness::from_scan(SkippedRecords::unenumerable(), Vec::new())
            } else {
                Completeness::Complete
            },
            system: SystemSample::not_provided(),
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

/// Every intent that reaches the executor.
#[derive(Default)]
struct Executed {
    reached: Mutex<usize>,
    dry_run: DryRunExecutor,
}

impl ProcessActions for Executed {
    fn supports(&self, operation: srui_process_explorer::actions::ActionOperation) -> bool {
        self.dry_run.supports(operation)
    }

    fn execute(&self, action: &Authorized<'_>) -> Execution {
        *self.reached.lock().unwrap() += 1;
        self.dry_run.execute(action)
    }
}

/// Refuses every commit that touches the history view's status while armed.
#[derive(Debug, Default)]
struct RefuseStatus(AtomicBool);

impl CommitValidator for RefuseStatus {
    fn check(
        &self,
        _: &SemanticStore,
        ops: &[Operation],
        _: &SemanticStore,
    ) -> Result<(), StoreError> {
        let touches = ops
            .iter()
            .any(|op| matches!(op, Operation::SetProperty { id, .. } if *id == HISTORY_STATUS));
        if touches && self.0.load(Ordering::SeqCst) {
            return Err(StoreError::OperationError("refused by the test".into()));
        }
        Ok(())
    }
}

struct Harness {
    session: Arc<Session>,
    view: SharedView,
    gate: SharedActions,
    executor: Arc<Executed>,
    source: Steps,
    clock: Arc<FakeClock>,
    refuse: Arc<RefuseStatus>,
    replica: SemanticStore,
    seq: u64,
}

impl Harness {
    /// srtop as `--process-history 900 --actions dry-run` wires it, over
    /// `steps`; monotonic 0 is 2027-01-15 08:00:00 UTC.
    fn new(steps: Vec<Vec<ProcessRecord>>) -> Self {
        Self::with_window(steps, HistoryConfig::default())
    }

    fn with_window(steps: Vec<Vec<ProcessRecord>>, config: HistoryConfig) -> Self {
        let session = Arc::new(Session::mint());
        let refuse = Arc::new(RefuseStatus::default());
        session.add_commit_validator(Arc::clone(&refuse) as Arc<dyn CommitValidator>);
        let mut source = Steps {
            steps,
            unenumerable: Default::default(),
            next: 0,
        };
        let clock = Arc::new(FakeClock(Mutex::new(Duration::ZERO)));
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
        view.enable_history_with(
            &session,
            History::new(
                config,
                Recording::new(
                    RecordingId::new(0x0091_0091),
                    UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                    Duration::ZERO,
                ),
            ),
        )
        .unwrap();
        let view: SharedView = Arc::new(Mutex::new(view));
        install_inspector(&session, &view, None);
        let executor = Arc::new(Executed::default());
        let gate: SharedActions = Arc::new(Mutex::new(ActionGate::new(
            ActionMode::DryRun,
            Arc::clone(&executor) as Arc<dyn ProcessActions>,
        )));
        install_actions(&session, &view, &gate).unwrap();
        install_history_view(&session, &view).unwrap();
        let mut harness = Self {
            session,
            view,
            gate,
            executor,
            source,
            clock,
            refuse,
            replica: SemanticStore::new(),
            seq: 0,
        };
        harness.sync();
        harness
    }

    fn revision(&self) -> u64 {
        self.session.current_revision()
    }

    /// Applies every commit since the replica's revision, as a client does:
    /// each must be an authoritative commit one revision on.
    fn sync(&mut self) {
        for transaction in self
            .session
            .collect_replayed_transactions(self.replica.revision().get())
            .expect("the journal holds this run")
        {
            assert_eq!(
                transaction.new_revision,
                transaction.base_revision + 1,
                "an authoritative commit advances exactly one revision"
            );
            assert_eq!(transaction.base_revision, self.replica.revision().get());
            let revision = transaction.new_revision;
            self.replica
                .apply_wire_transaction(transaction)
                .unwrap_or_else(|error| panic!("a client refuses revision {revision}: {error}"));
        }
        assert_eq!(self.replica.revision().get(), self.revision());
    }

    fn refresh_at(&mut self, ms: u64) {
        *self.clock.0.lock().unwrap() = Duration::from_millis(ms);
        lock_view(&self.view)
            .refresh(&self.session, &mut self.source)
            .unwrap();
        self.sync();
    }

    fn wire(
        &mut self,
        node: NodeId,
        event: TypeRef,
        arguments: Vec<(PropertyRef, Value)>,
    ) -> srui_protocol::Event {
        self.seq += 1;
        DomainEvent::new(
            None,
            self.seq,
            format!("px091-event-{}", self.seq),
            self.revision(),
            node,
            event,
            arguments,
        )
        .with_client_instance_id(CLIENT.to_vec())
        .to_wire()
    }

    fn deliver(&mut self, wire: &srui_protocol::Event) -> EventOutcome {
        let outcome = self.session.process_event(wire).expect("admitted");
        self.sync();
        outcome
    }

    fn click(&mut self, node: NodeId) -> EventOutcome {
        let wire = self.wire(node, ACTIVATE, Vec::new());
        self.deliver(&wire)
    }

    fn processed(&mut self, node: NodeId) {
        let outcome = self.click(node);
        assert!(
            matches!(outcome, EventOutcome::Processed { .. }),
            "{node:?}: {outcome:?}"
        );
    }

    /// The table row named `name` (each fixture instance has its own name).
    fn item(&self, name: &str) -> ItemId {
        let model = self.replica.get_model(MODEL).expect("the process model");
        model
            .items
            .values()
            .find(|row| matches!(&row.value, Value::List(cells) if cells[1] == Value::from(name)))
            .map(|row| row.item_id)
            .unwrap_or_else(|| panic!("{name} is shown"))
    }

    fn cell(&self, item: ItemId, column: usize) -> String {
        match self
            .replica
            .get_model(MODEL)
            .and_then(|model| model.get_item_by_id(item))
            .map(|row| &row.value)
        {
            Some(Value::List(cells)) => match &cells[column] {
                Value::String(text) => text.clone(),
                other => format!("{other:?}"),
            },
            other => panic!("no row {item:?}: {other:?}"),
        }
    }

    fn select(&mut self, name: &str) {
        let item = self.item(name);
        let wire = self.wire(
            TABLE,
            TypeRef::EVENT_SELECTION_CHANGED,
            vec![(PropertyRef::VALUE, Value::ItemId(item))],
        );
        assert!(matches!(
            self.deliver(&wire),
            EventOutcome::Processed { .. }
        ));
    }

    fn text(&self, node: NodeId) -> String {
        match self
            .replica
            .get_node(node)
            .and_then(|n| n.get_property(TEXT))
        {
            Some(Value::String(text)) => text.clone(),
            other => panic!("no text on {node:?}: {other:?}"),
        }
    }

    fn enabled(&self, node: NodeId) -> bool {
        !matches!(
            self.replica
                .get_node(node)
                .and_then(|n| n.get_property(ENABLED)),
            Some(Value::Bool(false))
        )
    }

    fn collapsed(&self, node: NodeId) -> bool {
        self.replica
            .get_node(node)
            .and_then(|n| n.get_property(PropertyRef::VISIBILITY))
            == Some(&Value::from(EnumToken::from(Visibility::Collapsed)))
    }

    /// The history table's rows, as the replica holds them.
    fn history_rows(&self) -> Vec<Vec<String>> {
        let model = self
            .replica
            .get_model(HISTORY_MODEL)
            .expect("the history model");
        (0..model.item_count)
            .filter_map(|index| model.get_item_by_index(index))
            .map(|item| match &item.value {
                Value::List(cells) => cells
                    .iter()
                    .map(|cell| match cell {
                        Value::String(text) => text.clone(),
                        other => format!("{other:?}"),
                    })
                    .collect(),
                other => panic!("a row is a list: {other:?}"),
            })
            .collect()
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

    fn prepare_status(&self) -> String {
        self.text(srui_process_explorer::ACTIONS_STATUS)
    }

    fn reached(&self) -> usize {
        *self.executor.reached.lock().unwrap()
    }
}

fn is_history_view_node(id: NodeId) -> bool {
    (HISTORY_VIEW.get()..=HISTORY_TABLE.get()).contains(&id.get())
}

fn node_of(op: &Operation) -> Option<NodeId> {
    match op {
        Operation::CreateNode { id, .. }
        | Operation::DeleteNode { id }
        | Operation::SetProperty { id, .. }
        | Operation::ClearProperty { id, .. }
        | Operation::MoveNode { id, .. }
        | Operation::BatchPropertySet { id, .. } => Some(*id),
        Operation::ReorderChildren { parent_id, .. } => Some(*parent_id),
        _ => None,
    }
}

fn model_of(op: &Operation) -> Option<ModelId> {
    match op {
        Operation::CreateModel { id, .. }
        | Operation::ModelInsert { id, .. }
        | Operation::ModelDelete { id, .. }
        | Operation::ModelUpdate { id, .. } => Some(*id),
        _ => None,
    }
}

/// Worker CPU 10%, 20%, 30%, 40% at 1–4 s (the start's scan is step 0).
fn rising() -> Vec<Vec<ProcessRecord>> {
    vec![
        usual(10),
        usual(10),
        usual(20),
        usual(30),
        usual(40),
        usual(50),
        usual(60),
    ]
}

#[test]
fn choosing_past_samples_never_rewinds_the_live_revision_or_touches_the_live_view() {
    let mut h = Harness::new(rising());
    assert_eq!(
        lock_view(&h.view).history_view().unwrap().mode(),
        Mode::Live
    );
    assert!(h.text(HISTORY_STATUS).starts_with("Showing: Live · "));
    assert!(h.collapsed(HISTORY_TIME_ROW) && h.collapsed(HISTORY_TABLE));
    assert!(!h.enabled(HISTORY_LIVE) && h.enabled(HISTORY_SHOW));
    h.select("worker");
    for second in 1..=4 {
        h.refresh_at(second * SECOND);
    }
    let live_cpu = h.cell(h.item("worker"), 3);
    let start = h.revision();
    h.processed(HISTORY_SHOW);
    assert!(h.text(HISTORY_STATUS).starts_with(
        "Showing: History · recording 00910091 at 2027-01-15 08:00:04.000 UTC · read-only"
    ));
    assert!(!h.collapsed(HISTORY_TIME_ROW) && !h.collapsed(HISTORY_TABLE));
    assert_eq!(h.history_rows()[0][3], "40.0% of one CPU");
    h.processed(HISTORY_EARLIER);
    h.processed(HISTORY_EARLIER);
    assert!(h
        .text(HISTORY_STATUS)
        .contains("at 2027-01-15 08:00:02.000 UTC"));
    assert_eq!(h.history_rows()[0][3], "20.0% of one CPU");
    assert_eq!(h.history_rows()[0][2], "08:00:02.000 UTC");
    // The past is shown beside the live view, never in it.
    assert_eq!(h.cell(h.item("worker"), 3), live_cpu);
    let during = h.revision();
    assert!(during > start, "every choice is a new commit");
    for op in h.operations_since(start) {
        let (node, model) = (node_of(&op), model_of(&op));
        let own = node.is_some_and(is_history_view_node) || model == Some(HISTORY_MODEL);
        let gate = node.is_some_and(|id| {
            id == ACTION_PREPARE
                || id == srui_process_explorer::ACTION_CANCEL
                || id == srui_process_explorer::ACTIONS_STATUS
        });
        assert!(own || gate, "History touched {op:?}");
        assert_ne!(model, Some(MODEL), "no live row is rewritten");
        assert_ne!(node, Some(INSPECTOR_METRICS));
    }
    // The live collection goes on: the next sample moves the live table and
    // the inspector forward while the chosen time stays.
    h.refresh_at(5 * SECOND);
    assert!(h.revision() > during);
    assert_ne!(
        h.cell(h.item("worker"), 3),
        live_cpu,
        "the live row moved on"
    );
    assert!(
        h.text(INSPECTOR_METRICS).contains("50.0%"),
        "{}",
        h.text(INSPECTOR_METRICS)
    );
    assert_eq!(h.history_rows()[0][3], "20.0% of one CPU");
    // Live again: the live view, current, and the history table emptied.
    h.processed(HISTORY_LIVE);
    assert!(h.text(HISTORY_STATUS).starts_with("Showing: Live · "));
    assert!(h.history_rows().is_empty());
    assert!(h.collapsed(HISTORY_TABLE));
    assert!(h.text(INSPECTOR_METRICS).contains("50.0%"));
    // Revisions only ever went forward (the replica asserted each one).
    assert!(h.revision() > during);
}

#[test]
fn history_takes_every_process_action_off_and_live_brings_none_back() {
    let mut h = Harness::new(rising());
    h.select("worker");
    h.refresh_at(SECOND);
    h.processed(ACTION_PREPARE);
    let panel = lock_actions(&h.gate).pending_panel().expect("prepared");
    assert!(h.enabled(panel.confirm));
    h.processed(HISTORY_SHOW);
    assert!(lock_actions(&h.gate).pending().is_none(), "withdrawn");
    assert_eq!(
        lock_actions(&h.gate)
            .withdrawn()
            .map(|(_, why)| why.clone()),
        Some(Refusal::History)
    );
    assert!(!h.enabled(ACTION_PREPARE), "Prepare is published disabled");
    assert!(h.replica.get_node(panel.confirm).is_none() || !h.enabled(panel.confirm));
    assert!(
        h.prepare_status().starts_with("Withdrawn #1"),
        "{}",
        h.prepare_status()
    );
    // A native click on the disabled Prepare is refused by event validation.
    assert!(!matches!(
        h.click(ACTION_PREPARE),
        EventOutcome::Processed { .. }
    ));
    // A forged one, as if the store had it enabled, reaches the gate and is
    // refused there: nothing is prepared.
    h.session
        .transaction(|ui| ui.set(ACTION_PREPARE, ENABLED, true))
        .unwrap();
    h.sync();
    h.processed(ACTION_PREPARE);
    assert!(lock_actions(&h.gate).pending().is_none());
    assert!(
        h.prepare_status().contains("recorded history"),
        "{}",
        h.prepare_status()
    );
    // Samples in History keep the gate off.
    h.refresh_at(2 * SECOND);
    assert!(!h.enabled(ACTION_PREPARE));
    // A click on the old Confirm, forged as enabled, is refused.
    if h.replica.get_node(panel.confirm).is_some() {
        h.session
            .transaction(|ui| ui.set(panel.confirm, ENABLED, true))
            .unwrap();
        h.sync();
        h.processed(panel.confirm);
    }
    assert_eq!(h.reached(), 0);
    // Live: Prepare is usable again; the old intent is gone for good.
    h.processed(HISTORY_LIVE);
    assert!(h.enabled(ACTION_PREPARE));
    assert!(
        lock_actions(&h.gate).pending().is_none(),
        "no intent came back"
    );
    h.refresh_at(3 * SECOND);
    assert_eq!(h.reached(), 0, "nothing old was replayed or executed");
    // A fresh intent, prepared and confirmed in Live, is the only one ever
    // executed.
    h.processed(ACTION_PREPARE);
    let confirm = lock_actions(&h.gate).pending_panel().unwrap().confirm;
    h.processed(confirm);
    assert_eq!(h.reached(), 1);
}

#[test]
fn a_reused_pid_is_two_distinct_rows_and_the_inspected_history_is_kept() {
    let newcomer = || vec![record(1, "i", "init", 1), record(300, "w2", "newcomer", 70)];
    let mut h = Harness::new(vec![
        usual(10),
        usual(10),
        usual(20),
        newcomer(),
        newcomer(),
        newcomer(),
        newcomer(),
    ]);
    h.select("worker");
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    // PID 300 now names a newer process: the worker exited.
    h.refresh_at(3 * SECOND);
    h.processed(HISTORY_SHOW);
    // The newcomer is selected in the live table while History is shown:
    // the worker's history stays, beside the newcomer's.
    h.select("newcomer");
    h.refresh_at(4 * SECOND);
    h.refresh_at(5 * SECOND);
    let history = lock_view(&h.view).history().unwrap().processes().len();
    assert_eq!(history, 2, "the inspected history is kept");
    h.processed(HISTORY_NEWEST);
    let rows = h.history_rows();
    assert_eq!(
        rows.len(),
        3,
        "two instances and the host summary: {rows:?}"
    );
    let (old, new) = (&rows[0], &rows[1]);
    assert_eq!(old[0], "PID 300 · worker");
    assert_eq!(new[0], "PID 300 · newcomer");
    assert_ne!(old[1], new[1]);
    assert!(old[1].contains("found it exited; read-only"), "{}", old[1]);
    assert!(
        old[1].ends_with("PID reused: instance 1 of 2 recorded under it"),
        "{}",
        old[1]
    );
    assert!(
        new[1].ends_with("PID reused: instance 2 of 2 recorded under it"),
        "{}",
        new[1]
    );
    assert_eq!(old[3], "exited");
    assert_eq!(new[3], "70.0% of one CPU");
    assert!(
        rows[2][3].starts_with("gap: not provided, since "),
        "{:?}",
        rows[2]
    );
    // Back at 2 s the worker was alive and the newcomer not yet recorded.
    h.processed(HISTORY_OLDEST);
    h.processed(HISTORY_LATER);
    let rows = h.history_rows();
    assert_eq!(rows[0][3], "20.0% of one CPU");
    assert!(rows[1][2].starts_with("not recorded yet"), "{:?}", rows[1]);
    // No historical target is re-enabled: History keeps Prepare off, and in
    // Live the exited worker stays refused.
    assert!(!h.enabled(ACTION_PREPARE));
    h.processed(HISTORY_LIVE);
    // Back in Live, the histories nobody watches are released at the next
    // sample (PX-090's rule).
    h.refresh_at(6 * SECOND);
    assert_eq!(lock_view(&h.view).history().unwrap().processes().len(), 1);
}

#[test]
fn a_choice_or_step_that_changes_nothing_commits_nothing() {
    let mut h = Harness::new(rising());
    h.select("worker");
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    let revision = h.revision();
    // Live while Live: the button is disabled, and the server does nothing
    // for it either way.
    assert!(!matches!(
        h.click(HISTORY_LIVE),
        EventOutcome::Processed { .. }
    ));
    assert!(!lock_view(&h.view)
        .choose_history_mode(&h.session, Mode::Live)
        .unwrap());
    // A step in Live, forged enabled, commits nothing.
    h.session
        .transaction(|ui| ui.set(HISTORY_EARLIER, ENABLED, true))
        .unwrap();
    h.sync();
    let forged = h.revision();
    h.processed(HISTORY_EARLIER);
    assert_eq!(h.revision(), forged, "no step in Live");
    assert_eq!(lock_view(&h.view).history_view().unwrap().at(), None);
    assert!(forged > revision);
    // History at the newest: Newest and Later lead nowhere.
    h.processed(HISTORY_SHOW);
    let shown = h.revision();
    assert!(!lock_view(&h.view)
        .choose_history_mode(&h.session, Mode::History)
        .unwrap());
    assert!(!lock_view(&h.view)
        .step_history(&h.session, Step::Newest)
        .unwrap());
    assert!(!lock_view(&h.view)
        .step_history(&h.session, Step::Later)
        .unwrap());
    assert_eq!(h.revision(), shown);
    // The history table has no handler: a selection on it changes nothing.
    let wire = h.wire(
        HISTORY_TABLE,
        TypeRef::EVENT_SELECTION_CHANGED,
        vec![(PropertyRef::VALUE, Value::ItemId(ItemId::new(1)))],
    );
    h.deliver(&wire);
    assert_eq!(h.revision(), shown);
}

#[test]
fn an_unchanging_host_stays_an_idle_wire_while_history_is_shown() {
    let mut h = Harness::new(vec![usual(10)]);
    h.select("worker");
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.processed(HISTORY_SHOW);
    assert!(!h.enabled(HISTORY_LATER) && !h.enabled(HISTORY_NEWEST));
    // The next sample is a later recorded time: Later and Newest become
    // usable, in one commit of those two buttons alone.
    let before = h.revision();
    h.refresh_at(3 * SECOND);
    assert_eq!(h.revision(), before + 1);
    for op in h.operations_since(before) {
        assert!(
            matches!(op, Operation::SetProperty { id, property, .. }
                if (id == HISTORY_LATER || id == HISTORY_NEWEST) && property == ENABLED),
            "{op:?}"
        );
    }
    assert!(h.enabled(HISTORY_LATER) && h.enabled(HISTORY_NEWEST));
    h.processed(HISTORY_OLDEST);
    // Each sample adds a recorded time: nothing changes for the chosen one,
    // and Later and Newest are already usable.
    let revision = h.revision();
    for second in 4..=20 {
        h.refresh_at(second * SECOND);
        assert_eq!(
            h.revision(),
            revision,
            "sample {second} opened a transaction: {:?}",
            h.operations_since(revision)
        );
    }
    assert!(h.enabled(HISTORY_LATER) && h.enabled(HISTORY_NEWEST));
    // The chosen time is the oldest: neither Oldest nor Earlier leads on.
    assert_eq!(
        lock_view(&h.view).history_view().unwrap().at(),
        Some(SECOND)
    );
    assert!(!h.enabled(HISTORY_OLDEST) && !h.enabled(HISTORY_EARLIER));
}

#[test]
fn a_refused_commit_puts_the_earlier_choice_back() {
    let mut h = Harness::new(rising());
    h.select("worker");
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.refuse.0.store(true, Ordering::SeqCst);
    let revision = h.revision();
    assert!(lock_view(&h.view)
        .choose_history_mode(&h.session, Mode::History)
        .is_err());
    h.sync();
    assert_eq!(
        lock_view(&h.view).history_view().unwrap().mode(),
        Mode::Live
    );
    assert!(h.text(HISTORY_STATUS).starts_with("Showing: Live"));
    // The gate was taken off first and given back: Prepare is usable.
    assert!(h.enabled(ACTION_PREPARE));
    assert!(h.revision() >= revision);
    h.refuse.0.store(false, Ordering::SeqCst);
    h.processed(HISTORY_SHOW);
    h.refuse.0.store(true, Ordering::SeqCst);
    let at = lock_view(&h.view).history_view().unwrap().at();
    assert!(lock_view(&h.view)
        .step_history(&h.session, Step::Earlier)
        .is_err());
    assert_eq!(lock_view(&h.view).history_view().unwrap().at(), at);
    assert!(lock_view(&h.view)
        .choose_history_mode(&h.session, Mode::Live)
        .is_err());
    assert_eq!(
        lock_view(&h.view).history_view().unwrap().mode(),
        Mode::History
    );
    h.sync();
    assert!(!h.enabled(ACTION_PREPARE), "still History: still off");
}

#[test]
fn a_pause_is_a_recorded_time_the_view_reaches_at_once() {
    let mut h = Harness::new(rising());
    h.select("worker");
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.processed(HISTORY_SHOW);
    assert!(!h.enabled(HISTORY_LATER));
    *h.clock.0.lock().unwrap() = Duration::from_millis(2500);
    lock_view(&h.view).pause_view(&h.session).unwrap();
    h.sync();
    assert!(h.enabled(HISTORY_LATER), "the pause gap is a later time");
    h.processed(HISTORY_LATER);
    let rows = h.history_rows();
    assert_eq!(rows[0][3], "gap: paused, since 08:00:02.500 UTC");
    assert_eq!(rows[0][2], "08:00:02.500 UTC");
}

/// A pause keeps aged samples in memory until resume (PX-090); History never
/// offers them: choosing it ages the history to the window first, so the
/// newest time is the pause kept at the window's edge, not a time already
/// older than the window.
#[test]
fn history_never_offers_a_time_older_than_the_window_while_paused() {
    let mut h = Harness::with_window(
        rising(),
        HistoryConfig::new(Duration::from_secs(60)).unwrap(),
    );
    h.select("worker");
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    *h.clock.0.lock().unwrap() = Duration::from_millis(2500);
    lock_view(&h.view).pause_view(&h.session).unwrap();
    *h.clock.0.lock().unwrap() = Duration::from_secs(120);
    h.processed(HISTORY_SHOW);
    let status = h.text(HISTORY_STATUS);
    assert!(
        status.starts_with("Showing: History · recording 00910091 at 2027-01-15 08:01:00.000 UTC"),
        "{status}"
    );
    let rows = h.history_rows();
    assert_eq!(
        rows[0][3], "gap: paused, began before the window",
        "{rows:?}"
    );
    assert!(!h.enabled(HISTORY_EARLIER));
    // A step ages it too: at 130 s the edge has moved on.
    *h.clock.0.lock().unwrap() = Duration::from_secs(130);
    assert!(lock_view(&h.view)
        .step_history(&h.session, Step::Oldest)
        .unwrap());
    h.sync();
    assert!(
        h.text(HISTORY_STATUS)
            .contains("at 2027-01-15 08:01:10.000 UTC"),
        "{}",
        h.text(HISTORY_STATUS)
    );
}

/// Resume ages the history at once (PX-090), and the History view says so at
/// once: a chosen time older than the window is reported evicted before the
/// next sample.
#[test]
fn resume_reports_a_chosen_time_that_aged_out_while_paused() {
    let mut h = Harness::with_window(
        rising(),
        HistoryConfig::new(Duration::from_secs(60)).unwrap(),
    );
    h.select("worker");
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.processed(HISTORY_SHOW);
    assert!(!h.history_rows().is_empty());
    *h.clock.0.lock().unwrap() = Duration::from_millis(2500);
    lock_view(&h.view).pause_view(&h.session).unwrap();
    *h.clock.0.lock().unwrap() = Duration::from_secs(120);
    lock_view(&h.view).resume_view(&h.session).unwrap();
    h.sync();
    assert!(
        h.text(HISTORY_STATUS)
            .contains("the chosen time 2027-01-15 08:00:02.000 UTC is older than the 1 min window"),
        "{}",
        h.text(HISTORY_STATUS)
    );
    assert!(h.history_rows().is_empty());
}

/// Codex review of PR #143: a history kept only because History is shown
/// still learns its process's established exit. The worker is recorded,
/// History is chosen, the user selects another process in the live table,
/// and then a complete scan no longer lists the worker (or lists a newer
/// process under its PID): History shows the worker exited, read-only, never
/// a gap or "still recorded". An incomplete scan establishes nothing.
#[test]
fn a_history_kept_by_history_learns_its_established_exit() {
    let spare = || record(400, "s", "spare", 5);
    let with = |worker: Option<ProcessRecord>| {
        let mut records = vec![record(1, "i", "init", 1), spare()];
        records.extend(worker);
        records
    };
    for (name, after) in [
        ("exit", with(None)),
        ("PID reuse", with(Some(record(300, "w2", "newcomer", 70)))),
    ] {
        let worker = || Some(record(300, "w", "worker", 10));
        let mut h = Harness::new(vec![
            with(worker()),
            with(worker()),
            with(worker()),
            after.clone(),
            after.clone(),
        ]);
        h.select("worker");
        h.refresh_at(SECOND);
        h.refresh_at(2 * SECOND);
        h.processed(HISTORY_SHOW);
        // The live selection moves on; the worker is kept only by History.
        h.select("spare");
        h.refresh_at(3 * SECOND);
        h.refresh_at(4 * SECOND);
        let view = lock_view(&h.view);
        let entry = view
            .history()
            .unwrap()
            .get(&key(300, "w"))
            .unwrap_or_else(|| panic!("{name}: the worker's history is kept"));
        assert!(
            entry
                .ended()
                .is_some_and(|(at, departure)| at == 3 * SECOND && departure.exited()),
            "{name}: {:?}",
            entry.ended()
        );
        // Its record is kept while History keeps it, a sample later too.
        assert!(
            view.last_seen().get(&key(300, "w")).is_some(),
            "{name}: the record is kept while History keeps the history"
        );
        drop(view);
        h.processed(HISTORY_NEWEST);
        let rows = h.history_rows();
        let row = rows
            .iter()
            .find(|row| row[0] == "PID 300 · worker")
            .unwrap_or_else(|| panic!("{name}: {rows:?}"));
        assert!(
            row[1].contains("found it exited; read-only"),
            "{name}: {row:?}"
        );
        assert_eq!(row[3], "exited", "{name}: {row:?}");
        // Back in Live the worker's history and its record are released.
        h.processed(HISTORY_LIVE);
        h.refresh_at(5 * SECOND);
        let view = lock_view(&h.view);
        assert!(
            view.history().unwrap().get(&key(300, "w")).is_none(),
            "{name}"
        );
        assert!(
            view.last_seen().get(&key(300, "w")).is_none(),
            "{name}: record released"
        );
    }
}

/// A scan that cannot account for every process establishes no exit, for a
/// history kept by History as for any other: the worker is unavailable, not
/// exited, and its history goes on.
#[test]
fn an_incomplete_scan_establishes_no_exit_for_a_kept_history() {
    let mut h = Harness::new(vec![
        vec![
            record(1, "i", "init", 1),
            record(300, "w", "worker", 10),
            record(400, "s", "spare", 5),
        ],
        vec![
            record(1, "i", "init", 1),
            record(300, "w", "worker", 10),
            record(400, "s", "spare", 5),
        ],
        vec![
            record(1, "i", "init", 1),
            record(300, "w", "worker", 10),
            record(400, "s", "spare", 5),
        ],
        vec![record(1, "i", "init", 1), record(400, "s", "spare", 5)],
    ]);
    h.source.unenumerable.insert(3);
    h.select("worker");
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.processed(HISTORY_SHOW);
    h.select("spare");
    h.refresh_at(3 * SECOND);
    h.refresh_at(4 * SECOND);
    let view = lock_view(&h.view);
    let entry = view.history().unwrap().get(&key(300, "w")).expect("kept");
    assert_eq!(
        entry.ended(),
        None,
        "an incomplete scan establishes no exit"
    );
    assert_eq!(
        entry
            .series(srui_process_explorer::history::ProcessSeries::CpuShare)
            .last(),
        // Unavailable from the scan at 3 s, recorded once while it lasts.
        Some((
            3 * SECOND,
            srui_sdk::metrics::Reading::Gap(srui_sdk::metrics::GapReason::Unavailable)
        ))
    );
}
