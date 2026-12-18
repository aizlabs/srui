//! PX-093 acceptance in process: threshold rules evaluated on the scans the
//! view accepts, the alerts list published as new authoritative commits to a
//! client replica, a fake clock and scripted scans (D1 §§6.3, 7, 8, 12, 22).
//!
//! * Fake samples prove duration, hysteresis and cooldown through the real
//!   refresh path, and that nothing fires while a subject is unknown: an
//!   incomplete scan that does not list it, a failed scan, a pause.
//! * An alert of one process instance never attaches to a newer process under
//!   the same PID: the old one ends when a scan establishes its exit, the
//!   newcomer's breach is its own alert, with its own instance.
//! * No rule invokes a process action: a prepared intent stays exactly as it
//!   was, nothing reaches the executor, and no alerts commit touches anything
//!   but the list's own nodes and models. The alerts modules name no process
//!   action, executor, handler or process-control item (read as tokens).
//! * An unchanging host stays an idle wire; a rule argument outside the
//!   grammar is refused before a socket exists (in `continuity_test.rs`).

use srui_process_explorer::actions::{
    lock_actions, ActionGate, ActionMode, Authorized, DryRunExecutor, Execution, ProcessActions,
    SharedActions,
};
use srui_process_explorer::alerts::{parse_rules, Alerts};
use srui_process_explorer::alerts_view::{
    ALERTS_MODEL, ALERTS_STATUS, ALERTS_TABLE, ALERTS_VIEW, RULES_MODEL,
};
use srui_process_explorer::history::{Recording, RecordingId};
use srui_process_explorer::history_view::instance_tag;
use srui_process_explorer::owner::Accounts;
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView};
use srui_process_explorer::source::*;
use srui_process_explorer::{install_actions, install_inspector, ACTION_PREPARE, MODEL, TABLE};
use srui_sdk::{ItemId, ModelId, NodeId, Operation, PropertyRef, TypeRef, Value, ACTIVATE, TEXT};
use srui_semantic_tree::{Event as DomainEvent, SemanticStore};
use srui_sessiond::{EventOutcome, Session};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

const CLIENT: &[u8] = b"px093-client";
const SOURCE: &str = "px093-fixture";
const ME: u32 = 1000;
const SECOND: u64 = 1000;

fn key(pid: u32, token: &str) -> ProcessKey {
    ProcessKey {
        source: SourceId(SOURCE.into()),
        host: Observed::Known(HostId("px093-host".into())),
        boot: Observed::Known(BootId("px093-boot".into())),
        pid_namespace: Observed::Known(PidNamespaceId(7)),
        pid: Observed::Known(pid),
        creation: CreationToken::Opaque(token.into()),
        thread: None,
    }
}

/// One record of mine at `percent` of one CPU; its command carries a secret.
fn record(pid: u32, token: &str, name: &str, percent: u64) -> ProcessRecord {
    ProcessRecord {
        state: STATE_NOT_COLLECTED,
        kind: KIND_NOT_COLLECTED,
        lineage: Lineage::new(1, u64::from(pid)),
        owner: Observed::Known(ME),
        key: key(pid, token),
        display_name: DisplayName::from(name).with_command(b"worker --token=PX093-SECRET"),
        resident: Observed::Known(u64::from(pid) << 12),
        cpu: CpuUsage::Measured(CpuInterval {
            ticks: percent,
            ticks_per_second: 100,
            elapsed: Duration::from_secs(1),
        }),
    }
}

fn worker(percent: u64) -> Vec<ProcessRecord> {
    vec![
        record(1, "i", "init", 1),
        record(300, "w", "worker", percent),
    ]
}

/// Publishes `steps` in turn, then repeats the last.
struct Steps {
    steps: Vec<Vec<ProcessRecord>>,
    /// Steps whose scan cannot say what it missed: no exit is established.
    unenumerable: std::collections::BTreeSet<usize>,
    next: usize,
}

impl ProcessSource for Steps {
    fn status_text(&self) -> &str {
        "Read-only · PX-093 fixture"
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

struct Harness {
    session: Arc<Session>,
    view: SharedView,
    gate: SharedActions,
    executor: Arc<Executed>,
    source: Steps,
    clock: Arc<FakeClock>,
    replica: SemanticStore,
    seq: u64,
}

impl Harness {
    /// srtop as `--actions dry-run --alert-rule …` wires it, over `steps`;
    /// monotonic 0 is 2027-01-15 08:00:00 UTC.
    fn new(rules: &[&str], steps: Vec<Vec<ProcessRecord>>) -> Self {
        let session = Arc::new(Session::mint());
        let mut source = Steps {
            steps,
            unenumerable: Default::default(),
            next: 0,
        };
        let clock = Arc::new(FakeClock(Mutex::new(Duration::ZERO)));
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let view = view.with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
        let view: SharedView = Arc::new(Mutex::new(view));
        install_inspector(&session, &view, None);
        let executor = Arc::new(Executed::default());
        let gate: SharedActions = Arc::new(Mutex::new(ActionGate::new(
            ActionMode::DryRun,
            Arc::clone(&executor) as Arc<dyn ProcessActions>,
        )));
        install_actions(&session, &view, &gate).unwrap();
        let alerts = Alerts::new(
            parse_rules(rules.iter().copied()).unwrap(),
            Recording::new(
                RecordingId::new(0x0093_0093),
                UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                Duration::ZERO,
            ),
        )
        .unwrap();
        lock_view(&view)
            .install_alerts_with(&session, alerts)
            .unwrap();
        let mut harness = Self {
            session,
            view,
            gate,
            executor,
            source,
            clock,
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
            assert_eq!(transaction.new_revision, transaction.base_revision + 1);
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

    fn deliver(
        &mut self,
        node: NodeId,
        event: TypeRef,
        arguments: Vec<(PropertyRef, Value)>,
    ) -> EventOutcome {
        self.seq += 1;
        let wire = DomainEvent::new(
            None,
            self.seq,
            format!("px093-event-{}", self.seq),
            self.revision(),
            node,
            event,
            arguments,
        )
        .with_client_instance_id(CLIENT.to_vec())
        .to_wire();
        let outcome = self.session.process_event(&wire).expect("admitted");
        self.sync();
        outcome
    }

    fn select(&mut self, name: &str) {
        let model = self.replica.get_model(MODEL).expect("the process model");
        let item: ItemId = model
            .items
            .values()
            .find(|row| matches!(&row.value, Value::List(cells) if cells[1] == Value::from(name)))
            .map(|row| row.item_id)
            .unwrap_or_else(|| panic!("{name} is shown"));
        let outcome = self.deliver(
            TABLE,
            TypeRef::EVENT_SELECTION_CHANGED,
            vec![(PropertyRef::VALUE, Value::ItemId(item))],
        );
        assert!(matches!(outcome, EventOutcome::Processed { .. }));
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

    fn rows_of(&self, model: ModelId) -> Vec<Vec<String>> {
        let model = self.replica.get_model(model).expect("the list's model");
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

    fn alerts(&self) -> Vec<Vec<String>> {
        self.rows_of(ALERTS_MODEL)
    }

    fn rules(&self) -> Vec<Vec<String>> {
        self.rows_of(RULES_MODEL)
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

    fn reached(&self) -> usize {
        *self.executor.reached.lock().unwrap()
    }
}

fn is_alerts_operation(op: &Operation) -> bool {
    match op {
        Operation::SetProperty { id, .. } => {
            (ALERTS_VIEW.get()..=ALERTS_TABLE.get()).contains(&id.get())
        }
        Operation::ModelInsert { id, .. }
        | Operation::ModelDelete { id, .. }
        | Operation::ModelUpdate { id, .. } => *id == RULES_MODEL || *id == ALERTS_MODEL,
        _ => false,
    }
}

#[test]
fn duration_and_hysteresis_fire_and_resolve_through_the_refresh_path() {
    // Worker CPU at 1–7 s: 60, 60, 60, 45, 41, 40, 40.
    let mut h = Harness::new(
        &["scope=process,metric=cpu,above=50,for=2s,hysteresis=10"],
        vec![
            worker(10),
            worker(60),
            worker(60),
            worker(60),
            worker(45),
            worker(41),
            worker(40),
        ],
    );
    assert!(h.text(ALERTS_STATUS).starts_with(
        "Threshold alerts: 1 rule, evaluated on every scan srtop accepts; 0 firing, 0 unknown, 0 closed."
    ));
    assert_eq!(h.rules()[0][2], "not evaluated yet");
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    assert!(h.alerts().is_empty(), "above for 1 s of 2");
    assert_eq!(h.rules()[0][2], "2 of 2 processes read");
    h.refresh_at(3 * SECOND);
    let rows = h.alerts();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][..3], ["#1", "R1", "PID 300 · worker"]);
    assert_eq!(
        rows[0][3],
        format!("instance {}", instance_tag(&key(300, "w")))
    );
    assert_eq!(rows[0][4], "firing since 08:00:03.000 UTC");
    assert_eq!(
        rows[0][5],
        "60.0% at 08:00:03.000 UTC, above 50.0% since 08:00:01.000 UTC"
    );
    // 45% and 41% are above the clear level of 40%: still firing.
    h.refresh_at(4 * SECOND);
    h.refresh_at(5 * SECOND);
    assert_eq!(h.alerts()[0][4], "firing since 08:00:03.000 UTC");
    h.refresh_at(6 * SECOND);
    assert_eq!(
        h.alerts()[0][4],
        "resolved at 08:00:06.000 UTC: 40.0% is at or below 40.0%"
    );
    assert_eq!(h.rules()[0][3], "0 firing, 0 unknown, 1 closed");
    // No command text anywhere in the list.
    let shown = format!("{:?}{:?}{}", h.alerts(), h.rules(), h.text(ALERTS_STATUS));
    assert!(!shown.contains("PX093-SECRET"));
}

#[test]
fn cooldown_counts_no_breach_until_it_ends() {
    let mut steps = vec![worker(10), worker(90), worker(10)];
    steps.extend(std::iter::repeat_n(worker(90), 10));
    let mut h = Harness::new(&["scope=process,metric=cpu,above=50,cooldown=4s"], steps);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    assert!(h.alerts()[0][4].starts_with("resolved at 08:00:02.000 UTC"));
    // 3–5 s above, in cooldown until 6 s.
    for second in 3..6 {
        h.refresh_at(second * SECOND);
        assert_eq!(h.alerts().len(), 1, "{second} s is in cooldown");
    }
    h.refresh_at(6 * SECOND);
    let rows = h.alerts();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][..2], ["#2", "R1"], "newest first");
    assert_eq!(rows[0][4], "firing since 08:00:06.000 UTC");
}

#[test]
fn nothing_fires_or_resolves_while_a_subject_is_unknown() {
    // 1–2 s above; 3 s an incomplete scan without the worker; 4 s a failed
    // scan; 5 s above again; 6 s paused; 8 s and 9 s above.
    let mut h = Harness::new(
        &["scope=process,metric=cpu,above=50,for=2s"],
        vec![
            worker(10),
            worker(90),
            worker(90),
            vec![record(1, "i", "init", 1)],
            Vec::new(),
            worker(90),
            worker(90),
            worker(90),
            worker(90),
        ],
    );
    h.source.unenumerable.insert(3);
    h.source.unenumerable.insert(4);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.refresh_at(3 * SECOND);
    assert_eq!(h.rules()[0][2], "1 of 1 process read");
    h.refresh_at(4 * SECOND);
    assert_eq!(
        h.rules()[0][2],
        "unknown: the last scan failed (collector error)"
    );
    h.refresh_at(5 * SECOND);
    *h.clock.0.lock().unwrap() = Duration::from_millis(6 * SECOND);
    lock_view(&h.view).pause_view(&h.session).unwrap();
    h.sync();
    assert_eq!(h.rules()[0][2], "not evaluated: the view is paused");
    assert!(h
        .text(ALERTS_STATUS)
        .contains("(not while the view is paused)"));
    lock_view(&h.view).resume_view(&h.session).unwrap();
    h.sync();
    h.refresh_at(8 * SECOND);
    h.refresh_at(9 * SECOND);
    assert!(
        h.alerts().is_empty(),
        "above at 1, 2, 5, 8 and 9 s, but never for 2 s without a gap: {:?}",
        h.alerts()
    );
    h.refresh_at(10 * SECOND);
    assert_eq!(
        h.alerts()[0][5],
        "90.0% at 08:00:10.000 UTC, above 50.0% since 08:00:08.000 UTC"
    );

    // A firing alert across the same gaps is unknown, never resolved.
    let mut h = Harness::new(
        &["scope=process,metric=cpu,above=50"],
        vec![
            worker(10),
            worker(90),
            vec![record(1, "i", "init", 1)],
            Vec::new(),
            worker(90),
        ],
    );
    h.source.unenumerable.insert(2);
    h.source.unenumerable.insert(3);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    assert_eq!(
        h.alerts()[0][4],
        "unknown since 08:00:02.000 UTC: unavailable; firing since 08:00:01.000 UTC, not taken as below or above"
    );
    h.refresh_at(3 * SECOND);
    assert!(h.alerts()[0][4].starts_with("unknown since 08:00:02.000 UTC: unavailable"));
    assert!(h
        .text(ALERTS_STATUS)
        .contains("; 0 firing, 1 unknown, 0 closed."));
    h.refresh_at(4 * SECOND);
    let rows = h.alerts();
    assert_eq!(rows.len(), 1, "the same alert, not a new one");
    assert_eq!(rows[0][4], "firing since 08:00:01.000 UTC");
    assert!(
        rows[0][5].ends_with(
            "; 1 unknown span, the last 08:00:02.000 UTC to 08:00:04.000 UTC (unavailable)"
        ),
        "{}",
        rows[0][5]
    );
}

/// One global identity component of a key: the host, the boot or the PID
/// namespace.
#[derive(Clone, Copy, Debug)]
enum Component {
    Host,
    Boot,
    Namespace,
}

const COMPONENTS: [Component; 3] = [Component::Host, Component::Boot, Component::Namespace];

impl Component {
    /// Sets this component of `key` to unread, or to a different value read.
    fn set(self, key: &mut ProcessKey, read: bool) {
        let reason = MissingReason::Unavailable;
        match self {
            Self::Host => {
                key.host = if read {
                    Observed::Known(HostId("px093-host-2".into()))
                } else {
                    Observed::Missing(reason)
                }
            }
            Self::Boot => {
                key.boot = if read {
                    Observed::Known(BootId("px093-boot-2".into()))
                } else {
                    Observed::Missing(reason)
                }
            }
            Self::Namespace => {
                key.pid_namespace = if read {
                    Observed::Known(PidNamespaceId(8))
                } else {
                    Observed::Missing(reason)
                }
            }
        }
    }

    /// `records` as a scan that could not read this component (`read`
    /// false) or read a different value for it (`read` true).
    fn scan(self, mut records: Vec<ProcessRecord>, read: bool) -> Vec<ProcessRecord> {
        for record in &mut records {
            self.set(&mut record.key, read);
        }
        records
    }
}

/// Codex review of PR #147 (and V2-F2 for the host and PID namespace): a
/// scan that briefly cannot read the host, boot ID or PID namespace names
/// the same instances under the identity the projection anchors for the
/// table: a firing alert stays firing with no duplicate, and a pending
/// breach keeps its start.
#[test]
fn a_scan_that_cannot_read_a_global_identity_keeps_every_alert_subject() {
    for component in COMPONENTS {
        let mut h = Harness::new(
            &[
                "scope=process,metric=cpu,above=50",
                "scope=process,metric=cpu,above=50,for=2s",
            ],
            vec![
                worker(10),
                worker(90),
                component.scan(worker(90), false),
                worker(90),
            ],
        );
        h.refresh_at(SECOND);
        assert_eq!(h.alerts().len(), 1, "{component:?}");
        h.refresh_at(2 * SECOND);
        let rows = h.alerts();
        assert_eq!(rows.len(), 1, "{component:?}: no duplicate: {rows:?}");
        assert_eq!(rows[0][4], "firing since 08:00:01.000 UTC", "{component:?}");
        assert_eq!(
            rows[0][3],
            format!("instance {}", instance_tag(&key(300, "w"))),
            "{component:?}"
        );
        h.refresh_at(3 * SECOND);
        let rows = h.alerts();
        assert_eq!(rows.len(), 2, "{component:?}: {rows:?}");
        assert_eq!(rows[0][..2], ["#2", "R2"], "{component:?}");
        assert_eq!(
            rows[0][5], "90.0% at 08:00:03.000 UTC, above 50.0% since 08:00:01.000 UTC",
            "{component:?}: the pending breach kept its start"
        );
        assert_eq!(rows[0][3], rows[1][3], "{component:?}: one instance");
        assert_eq!(rows[1][4], "firing since 08:00:01.000 UTC", "{component:?}");
    }
}

/// The negative of the above: a host, boot ID or PID namespace read as a
/// different value is a different source, so its records are different
/// instances. The alert of the instance under the old identity is not
/// resumed by them, and the newcomer fires as its own alert under its own
/// instance.
#[test]
fn a_global_identity_that_changes_is_a_different_instance() {
    for component in COMPONENTS {
        let mut h = Harness::new(
            &["scope=process,metric=cpu,above=50"],
            vec![worker(10), worker(90), component.scan(worker(90), true)],
        );
        h.refresh_at(SECOND);
        h.refresh_at(2 * SECOND);
        let rows = h.alerts();
        assert_eq!(rows.len(), 2, "{component:?}: {rows:?}");
        assert_eq!(rows[0][4], "firing since 08:00:02.000 UTC", "{component:?}");
        assert_ne!(rows[0][3], rows[1][3], "{component:?}: two instances");
        let mut moved = key(300, "w");
        component.set(&mut moved, true);
        assert_eq!(
            rows[0][3],
            format!("instance {}", instance_tag(&moved)),
            "{component:?}"
        );
        assert!(
            !rows[1][4].starts_with("firing"),
            "{component:?}: the old instance's alert is not resumed: {}",
            rows[1][4]
        );
    }
}
#[test]
fn an_alert_never_attaches_to_a_pid_replacement() {
    // PID 300 is `w` at 1–2 s, then `w2`, a newer process, also above.
    let mut h = Harness::new(
        &["scope=process,metric=cpu,above=50,for=1s"],
        vec![
            worker(10),
            worker(90),
            worker(90),
            vec![record(1, "i", "init", 1), record(300, "w2", "worker", 90)],
        ],
    );
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    let old = format!("instance {}", instance_tag(&key(300, "w")));
    let new = format!("instance {}", instance_tag(&key(300, "w2")));
    assert_ne!(old, new);
    assert_eq!(h.alerts()[0][3], old);
    h.refresh_at(3 * SECOND);
    let rows = h.alerts();
    assert_eq!(rows.len(), 1, "the newcomer has not been above for 1 s");
    assert_eq!(
        rows[0][4],
        "ended at 08:00:03.000 UTC: a scan established that the instance exited"
    );
    h.refresh_at(4 * SECOND);
    let rows = h.alerts();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (rows[0][3].as_str(), rows[1][3].as_str()),
        (new.as_str(), old.as_str())
    );
    assert_eq!(rows[0][4], "firing since 08:00:04.000 UTC");
    assert_eq!(
        rows[0][5],
        "90.0% at 08:00:04.000 UTC, above 50.0% since 08:00:03.000 UTC"
    );
    assert!(
        rows[1][4].starts_with("ended at 08:00:03.000 UTC"),
        "the old alert stays ended"
    );
}

#[test]
fn an_alert_invokes_no_process_action_and_commits_only_the_list() {
    let mut steps = vec![worker(10)];
    steps.extend(std::iter::repeat_n(worker(90), 6));
    let mut h = Harness::new(
        &[
            "scope=process,metric=cpu,above=50,for=1s",
            "scope=process,metric=memory,above=4KiB",
        ],
        steps,
    );
    h.select("worker");
    let outcome = h.deliver(ACTION_PREPARE, ACTIVATE, Vec::new());
    assert!(matches!(outcome, EventOutcome::Processed { .. }));
    let pending = lock_actions(&h.gate).pending().cloned().expect("prepared");
    let mut alert_commits = 0;
    for second in 1..=5 {
        let before = h.revision();
        let alerts_before = h.alerts();
        h.refresh_at(second * SECOND);
        // The alerts list's operations stay within its own nodes and models.
        let ops = h.operations_since(before);
        if h.alerts() != alerts_before {
            alert_commits += 1;
            assert!(ops.iter().any(is_alerts_operation));
        }
        for op in &ops {
            if let Operation::SetProperty { id, .. } = op {
                assert!(
                    !(ALERTS_VIEW.get()..=ALERTS_TABLE.get()).contains(&id.get())
                        || is_alerts_operation(op)
                );
            }
        }
        // The intent prepared before is untouched, and nothing executed.
        assert_eq!(
            lock_actions(&h.gate).pending().cloned(),
            Some(pending.clone())
        );
        assert_eq!(h.reached(), 0);
    }
    assert!(alert_commits >= 2, "both rules fired");
    let rows = h.alerts();
    // init's 4 KiB is exactly the threshold, which is not above it.
    assert_eq!(rows.len(), 2, "worker over 4 KiB and over 50%: {rows:?}");
    assert!(rows.iter().all(|row| row[4].starts_with("firing since ")));
}

#[test]
fn an_unchanging_host_stays_an_idle_wire() {
    let mut h = Harness::new(
        &[
            "scope=process,metric=cpu,above=50",
            "scope=host,metric=cpu,above=50",
        ],
        vec![worker(10), worker(90)],
    );
    h.refresh_at(SECOND);
    assert_eq!(h.alerts().len(), 1);
    assert_eq!(h.rules()[1][2], "unknown: not provided");
    let revision = h.revision();
    for second in 2..=20 {
        h.refresh_at(second * SECOND);
        assert_eq!(
            h.revision(),
            revision,
            "sample {second} opened a transaction: {:?}",
            h.operations_since(revision)
        );
    }
}

/// Evaluation cost at the scan's record ceiling (`procfs::MAX_RECORDS`) and
/// the rule bound, every record breaching every rule: exactly one comparison
/// per rule and record, at most `MAX_TRACKED` subjects tracked, the rest
/// counted, inside PX-010-G01's 3 s step budget even in a debug build.
#[test]
fn evaluation_cost_is_one_pass_bounded_by_rules_and_records() {
    use srui_process_explorer::alerts::{Evaluation, Scan, MAX_ALERT_RULES, MAX_TRACKED};
    use srui_process_explorer::procfs::MAX_RECORDS;
    let texts = [
        "scope=process,metric=cpu,above=1",
        "scope=process,metric=memory,above=1KiB",
        "scope=process,metric=cpu,above=2,for=1s",
        "scope=process,metric=memory,above=2KiB,for=1s",
        "scope=process,metric=cpu,above=3,cooldown=1s",
        "scope=process,metric=memory,above=3KiB,hysteresis=1KiB",
        "scope=host,metric=cpu,above=4",
        "scope=host,metric=memory,above=4KiB",
    ];
    assert_eq!(texts.len(), MAX_ALERT_RULES);
    let mut alerts = Alerts::new(
        parse_rules(texts).unwrap(),
        Recording::new(RecordingId::new(9), UNIX_EPOCH, Duration::ZERO),
    )
    .unwrap();
    let records: Vec<ProcessRecord> = (0..MAX_RECORDS as u32)
        .map(|pid| record(pid + 2, "r", "busy", 99))
        .collect();
    let departure = |_: &ProcessKey| {
        srui_process_explorer::lastseen::Departure::Exited(
            srui_process_explorer::lastseen::Exit::Unlisted,
        )
    };
    let mut slowest = Duration::ZERO;
    for second in 0..3u64 {
        let before = alerts.evaluations();
        let started = std::time::Instant::now();
        alerts.evaluate(
            Duration::from_secs(second),
            Duration::from_secs(1),
            Scan::Read {
                host: [
                    srui_sdk::metrics::Reading::Sample(50.0),
                    srui_sdk::metrics::Reading::Sample(1e9),
                ],
                records: &records,
                departure: &departure,
            },
        );
        slowest = slowest.max(started.elapsed());
        assert_eq!(
            alerts.evaluations() - before,
            (6 * MAX_RECORDS + 2) as u64,
            "one comparison per process rule and record, one per host rule"
        );
        assert!(alerts.tracked() <= MAX_TRACKED);
        assert!(alerts.alerts().len() <= srui_process_explorer::alerts::MAX_ALERTS);
    }
    let Evaluation::Read(tally) = alerts.evaluation(0) else {
        panic!("read")
    };
    assert_eq!(tally.read as usize, MAX_RECORDS);
    assert!(alerts.counters().untracked > 0, "the excess is counted");
    println!(
        "PX-093 evaluation at {MAX_RECORDS} records and {MAX_ALERT_RULES} rules: slowest {slowest:?}"
    );
    assert!(slowest < Duration::from_secs(3), "{slowest:?}");
}

/// PX-008's tokenizer over the two alerts modules: outside `#[cfg(test)]`
/// they name no process action, executor, gate, handler, signal or process
/// creation, and no network or notification facility.
#[test]
fn the_alerts_modules_name_no_process_action_or_handler() {
    use proc_macro2::{TokenStream, TokenTree};
    fn idents(stream: TokenStream, out: &mut Vec<String>) {
        let mut skip_next_group = false;
        let tokens: Vec<TokenTree> = stream.into_iter().collect();
        let mut index = 0;
        while index < tokens.len() {
            match &tokens[index] {
                TokenTree::Punct(punct) if punct.as_char() == '#' => {
                    if let Some(TokenTree::Group(group)) = tokens.get(index + 1) {
                        let text = group.stream().to_string().replace(' ', "");
                        skip_next_group = text == "[cfg(test)]";
                        index += 2;
                        continue;
                    }
                }
                TokenTree::Ident(ident) => {
                    if skip_next_group && ident == "mod" {
                        // `#[cfg(test)] mod tests { … }`: skip to its group.
                        index += 1;
                        while !matches!(tokens.get(index), Some(TokenTree::Group(_)) | None) {
                            index += 1;
                        }
                        skip_next_group = false;
                        index += 1;
                        continue;
                    }
                    out.push(ident.to_string());
                }
                TokenTree::Group(group) => idents(group.stream(), out),
                _ => {}
            }
            index += 1;
        }
    }
    let forbidden = [
        "actions",
        "ProcessActions",
        "ActionGate",
        "Authorized",
        "execute",
        "terminate",
        "handle",
        "kill",
        "Command",
        "Child",
        "spawn",
        "signal",
        "on",
        "on_result",
        "ACTIVATE",
        "TEXT_EDIT",
        "Button",
        "TextField",
        "TcpStream",
        "UdpSocket",
        "UnixStream",
        "connect",
        "notify",
        "Notification",
        "fs",
        "File",
        "env",
        "unsafe",
        "extern",
        "libc",
    ];
    for file in ["src/alerts.rs", "src/alerts_view.rs"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let source = std::fs::read_to_string(&path).unwrap();
        let stream: TokenStream = source.parse().expect("tokenizes");
        let mut names = Vec::new();
        idents(stream, &mut names);
        assert!(names.len() > 200, "{file} was read: {}", names.len());
        for name in &names {
            assert!(
                !forbidden.contains(&name.as_str()),
                "{file} names `{name}` outside its tests"
            );
        }
    }
}
