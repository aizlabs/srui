//! PX-096 acceptance in process: observation summaries computed on the server
//! from the process history, published as authoritative commits to a client
//! replica, over a fake clock and scripted scans (D1 §§4, 7, 8, 12, 22.9, 29).
//!
//! * Every summary links to its recorded observations: the rows of Recorded
//!   observations under its number are exactly the history's newest items of
//!   that series, with the times they were taken.
//! * A summary becomes uncertain when the window has missing items or gaps (a
//!   scan that could not list the process, a pause) and disappears when the
//!   rule no longer holds or the process is no longer recorded; a gap is
//!   never taken as a value.
//! * The explanations and the guided demo act on nothing: no handler exists
//!   on their nodes, their commits touch only their own nodes and models, an
//!   intent prepared by the guide's suggested step still waits for Confirm
//!   and reaches no executor, and the modules name no process action (read
//!   as tokens).

use srui_process_explorer::actions::{
    lock_actions, ActionGate, ActionMode, Authorized, DryRunExecutor, Execution, ProcessActions,
    SharedActions,
};
use srui_process_explorer::explain_view::{
    DEFINITIONS_MODEL, EXPLAIN_STATUS, EXPLAIN_VIEW, GUIDE_MODEL, GUIDE_STEPS, GUIDE_TABLE,
    OBSERVATIONS_MODEL, SUMMARIES_MODEL,
};
use srui_process_explorer::history::{
    History, HistoryConfig, ProcessSeries, Recording, RecordingId,
};
use srui_process_explorer::history_view::instance_tag;
use srui_process_explorer::owner::Accounts;
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView};
use srui_process_explorer::source::*;
use srui_process_explorer::{
    install_actions, install_explanations, install_inspector, ACTION_PREPARE, MODEL, TABLE,
};
use srui_sdk::metrics::Reading;
use srui_sdk::{ItemId, ModelId, NodeId, Operation, PropertyRef, TypeRef, Value, ACTIVATE, TEXT};
use srui_semantic_tree::{Event as DomainEvent, SemanticStore};
use srui_sessiond::{EventOutcome, Session};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

const CLIENT: &[u8] = b"px096-client";
const SOURCE: &str = "px096-fixture";
const ME: u32 = 1000;
const SECOND: u64 = 1000;
const MIB: u64 = 1 << 20;

fn key(pid: u32, token: &str) -> ProcessKey {
    ProcessKey {
        source: SourceId(SOURCE.into()),
        host: Observed::Known(HostId("px096-host".into())),
        boot: Observed::Known(BootId("px096-boot".into())),
        pid_namespace: Observed::Known(PidNamespaceId(7)),
        pid: Observed::Known(pid),
        creation: CreationToken::Opaque(token.into()),
        thread: None,
    }
}

/// One record of mine at `percent` of one CPU and `resident` bytes; its
/// command carries a secret.
fn record(pid: u32, token: &str, name: &str, percent: u64, resident: u64) -> ProcessRecord {
    ProcessRecord {
        state: STATE_NOT_COLLECTED,
        kind: KIND_NOT_COLLECTED,
        lineage: Lineage::new(1, u64::from(pid)),
        owner: Observed::Known(ME),
        key: key(pid, token),
        display_name: DisplayName::from(name).with_command(b"worker --token=PX096-SECRET"),
        resident: Observed::Known(resident),
        cpu: CpuUsage::Measured(CpuInterval {
            ticks: percent,
            ticks_per_second: 100,
            elapsed: Duration::from_secs(1),
        }),
    }
}

/// init, and the worker at `percent` with `mib` MiB resident.
fn scan(percent: u64, mib: u64) -> Vec<ProcessRecord> {
    vec![
        record(1, "i", "init", 1, 4096),
        record(300, "w", "worker", percent, mib * MIB),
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
        "Read-only · PX-096 fixture"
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
    /// srtop as `--actions dry-run --process-history 900 --guided-demo`
    /// wires it, over `steps`; monotonic 0 is 2027-01-15 08:00:00 UTC.
    fn new(steps: Vec<Vec<ProcessRecord>>, unenumerable: &[usize]) -> Self {
        let session = Arc::new(Session::mint());
        let mut source = Steps {
            steps,
            unenumerable: unenumerable.iter().copied().collect(),
            next: 0,
        };
        let clock = Arc::new(FakeClock(Mutex::new(Duration::ZERO)));
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
        view.enable_history_with(
            &session,
            History::new(
                HistoryConfig::default(),
                Recording::new(
                    RecordingId::new(0x0096_0096),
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
        install_explanations(&session, &view, true).unwrap();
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
            format!("px096-event-{}", self.seq),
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
        let model = self.replica.get_model(model).expect("the view's model");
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

    fn summaries(&self) -> Vec<Vec<String>> {
        self.rows_of(SUMMARIES_MODEL)
    }

    fn observations(&self) -> Vec<Vec<String>> {
        self.rows_of(OBSERVATIONS_MODEL)
    }

    /// The summary row about `what` for the worker, if listed.
    fn worker_summary(&self, what: &str) -> Option<Vec<String>> {
        let instance = format!("instance {}", instance_tag(&key(300, "w")));
        self.summaries()
            .into_iter()
            .find(|row| row[2] == instance && row[3].contains(what))
    }

    /// The newest recorded items of one of the worker's series, as the
    /// history holds them: the evidence a summary must link to.
    fn recorded(&self, series: ProcessSeries) -> Vec<(u64, Reading)> {
        let view = lock_view(&self.view);
        let history = view.history().expect("the history is on");
        let items: Vec<(u64, Reading)> = history
            .get(&key(300, "w"))
            .expect("the worker is recorded")
            .series(series)
            .iter()
            .collect();
        items[items.len().saturating_sub(5)..].to_vec()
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

fn is_explain_operation(op: &Operation) -> bool {
    match op {
        Operation::SetProperty { id, .. } => {
            (EXPLAIN_VIEW.get()..=GUIDE_TABLE.get()).contains(&id.get())
        }
        Operation::ModelInsert { id, .. }
        | Operation::ModelDelete { id, .. }
        | Operation::ModelUpdate { id, .. } => {
            (DEFINITIONS_MODEL.get()..=GUIDE_MODEL.get()).contains(&id.get())
        }
        _ => false,
    }
}

/// `08:00:SS.000 UTC` for whole seconds of the fixture's recording.
fn clock(ms: u64) -> String {
    format!(
        "08:{:02}:{:02}.{:03} UTC",
        ms / 60_000,
        ms / 1000 % 60,
        ms % 1000
    )
}

#[test]
fn each_explanation_links_to_the_recorded_observations_it_was_computed_from() {
    let steps: Vec<_> = (0..10).map(|step| scan(90 + step, 1 + step)).collect();
    let mut h = Harness::new(steps, &[]);
    assert!(
        h.summaries().is_empty(),
        "nothing is recorded before a selection"
    );
    assert_eq!(h.rows_of(DEFINITIONS_MODEL).len(), 5);
    assert_eq!(h.rows_of(GUIDE_MODEL).len(), GUIDE_STEPS.len());
    h.select("worker");
    for second in 1..=4 {
        h.refresh_at(second * SECOND);
        let cpu = h
            .worker_summary("sampled CPU")
            .expect("listed as soon as read");
        assert!(cpu[3].starts_with("uncertain: "), "{cpu:?}");
        assert!(
            cpu[6].starts_with(&format!("only {second} of the 5 items needed are recorded")),
            "{cpu:?}"
        );
    }
    h.refresh_at(5 * SECOND);
    let summaries = h.summaries();
    assert_eq!(summaries.len(), 2, "{summaries:?}");
    let observations = h.observations();
    for (row, series) in summaries.iter().zip(ProcessSeries::ALL) {
        assert!(row[3].starts_with("observed: "), "{row:?}");
        assert_eq!(row[1], "PID 300 · worker");
        assert!(row[4].ends_with("recording 00960096"), "{row:?}");
        assert_eq!(
            row[7],
            format!("5 items in Recorded observations as {}", row[0])
        );
        // The linked rows are exactly the history's newest five items of the
        // series, with the times they were taken.
        let linked: Vec<&Vec<String>> = observations.iter().filter(|o| o[0] == row[0]).collect();
        let recorded = h.recorded(series);
        assert_eq!(linked.len(), recorded.len());
        for ((index, observation), (at, reading)) in linked.iter().enumerate().zip(&recorded) {
            assert_eq!(observation[1], format!("{} of 5", index + 1));
            assert_eq!(observation[2], clock(*at));
            let Reading::Sample(value) = reading else {
                panic!("a sample: {reading:?}")
            };
            match series {
                ProcessSeries::CpuShare => {
                    assert_eq!(observation[4], format!("{value:.1}% of one CPU"))
                }
                ProcessSeries::Resident => assert_eq!(observation[4], format!("{value:.0} B")),
            }
        }
    }
    assert_eq!(
        summaries[0][3],
        "observed: sustained high sampled CPU; 91.0% of one CPU to 95.0% of one CPU in 5 samples"
    );
    assert_eq!(
        summaries[1][3],
        format!(
            "observed: increasing sampled resident memory; {} B to {} B, a rise of {} B over 4.000 s, in 5 samples",
            2 * MIB,
            6 * MIB,
            4 * MIB
        )
    );
    assert!(h
        .text(EXPLAIN_STATUS)
        .starts_with("Explanations: 2 observed, 0 uncertain, "));
    // No cell holds command text.
    assert!(!format!("{:?}{:?}", h.summaries(), h.observations()).contains("PX096-SECRET"));
}

#[test]
fn an_explanation_becomes_uncertain_or_disappears_when_data_is_insufficient() {
    // Steps 1–5 high and rising; 6 cannot list the worker (an incomplete
    // scan: unknown, not an exit); 7–12 high and rising again; 13 low CPU and
    // flat memory.
    let mut steps: Vec<_> = (0..13).map(|step| scan(90, 1 + step)).collect();
    steps[6] = vec![record(1, "i", "init", 1, 4096)];
    steps.push(scan(10, 13));
    let mut h = Harness::new(steps, &[6]);
    h.select("worker");
    for second in 1..=5 {
        h.refresh_at(second * SECOND);
    }
    assert!(h
        .summaries()
        .iter()
        .all(|row| row[3].starts_with("observed: ")));
    // Not read: an unavailable gap is the newest item; nothing is taken as
    // high, low or zero.
    h.refresh_at(6 * SECOND);
    let rows = h.summaries();
    assert_eq!(rows.len(), 2, "{rows:?}");
    for row in &rows {
        assert!(row[3].starts_with("uncertain: "), "{row:?}");
        assert!(
            row[6].starts_with("1 of the 5 items is a gap (unavailable): a gap is neither high nor low, rising nor zero"),
            "{row:?}"
        );
    }
    assert!(h
        .observations()
        .iter()
        .any(|o| o[2] == clock(6 * SECOND) && o[4] == "gap: unavailable until the next item"));
    // Read again: the gap stays in the window until five samples follow it.
    for second in 7..=11 {
        h.refresh_at(second * SECOND);
        let observed = h
            .summaries()
            .iter()
            .all(|row| row[3].starts_with("observed: "));
        assert_eq!(observed, second == 11, "at {second} s: {:?}", h.summaries());
    }
    // Pause: the paused gap makes both uncertain at once.
    let before = h.revision();
    lock_view(&h.view).pause_view(&h.session).unwrap();
    h.sync();
    assert!(h.revision() > before);
    for row in h.summaries() {
        assert!(row[3].starts_with("uncertain: "), "{row:?}");
        assert!(row[6].contains("(paused)"), "{row:?}");
    }
    lock_view(&h.view).resume_view(&h.session).unwrap();
    h.sync();
    // Resuming invents no sample: still uncertain until the next scan.
    assert!(h
        .summaries()
        .iter()
        .all(|row| row[3].starts_with("uncertain: ")));
    h.refresh_at(12 * SECOND);
    h.refresh_at(13 * SECOND);
    // CPU 10%: the CPU rule breaks and its summary disappears; memory still
    // rises over a window that holds the paused gap: uncertain.
    h.refresh_at(14 * SECOND);
    assert!(
        h.worker_summary("sampled CPU").is_none(),
        "{:?}",
        h.summaries()
    );
    let resident = h.worker_summary("resident memory").expect("still rising");
    assert!(resident[3].starts_with("uncertain: "), "{resident:?}");
    // Selecting another process stops recording the worker: its history and
    // every summary of it go; init's figures keep no rule.
    h.select("init");
    h.refresh_at(15 * SECOND);
    assert!(h.summaries().is_empty(), "{:?}", h.summaries());
    assert!(h.observations().is_empty());
    assert!(h
        .text(EXPLAIN_STATUS)
        .starts_with("Explanations: 0 observed, 0 uncertain, "));
}

#[test]
fn the_guide_and_explanations_act_on_nothing_and_actions_still_need_confirmation() {
    let steps: Vec<_> = (0..8).map(|step| scan(95, 1 + step)).collect();
    let mut h = Harness::new(steps, &[]);
    // No node of the view has a handler of any kind.
    for node in EXPLAIN_VIEW.get()..=GUIDE_TABLE.get() {
        for event in [
            ACTIVATE,
            TypeRef::EVENT_SELECTION_CHANGED,
            TypeRef::EVENT_TEXT_EDIT,
            TypeRef::EVENT_VALUE_CHANGED,
        ] {
            assert_eq!(h.session.handler_count(NodeId::new(node), event), 0);
        }
    }
    // The guide's optional step: select a worker and use the ordinary
    // action controls. Prepare prepares; nothing runs until Confirm.
    h.select("worker");
    let outcome = h.deliver(ACTION_PREPARE, ACTIVATE, Vec::new());
    assert!(matches!(outcome, EventOutcome::Processed { .. }));
    let pending = lock_actions(&h.gate).pending().cloned().expect("prepared");
    let mut explain_commits = 0;
    for second in 1..=6 {
        let before = h.revision();
        let rows_before = (h.summaries(), h.observations());
        h.refresh_at(second * SECOND);
        let ops = h.operations_since(before);
        if (h.summaries(), h.observations()) != rows_before {
            explain_commits += 1;
            assert!(ops.iter().any(is_explain_operation));
        }
        // Nothing outside the view's nodes is touched by its operations, and
        // nothing of the view is touched by anything else.
        for op in &ops {
            if let Operation::SetProperty { id, .. } = op {
                assert!(
                    !(EXPLAIN_VIEW.get()..=GUIDE_TABLE.get()).contains(&id.get())
                        || is_explain_operation(op)
                );
            }
        }
        assert_eq!(
            lock_actions(&h.gate).pending().cloned(),
            Some(pending.clone()),
            "the prepared intent still waits for Confirm"
        );
        assert_eq!(h.reached(), 0, "nothing reached the executor");
    }
    assert!(explain_commits >= 5, "the explanations were published");
    assert_eq!(h.summaries().len(), 2);
    // The guide's rows are fixed and name the ordinary controls.
    let guide = h.rows_of(GUIDE_MODEL);
    assert!(guide[5][2].contains("this guide prepares, confirms and sends nothing itself"));
}

#[test]
fn an_unchanging_history_without_a_summary_stays_an_idle_wire() {
    // The worker idles at 10% with a constant resident figure: no rule
    // holds, so the view publishes nothing per sample.
    let mut h = Harness::new(vec![scan(10, 4); 2], &[]);
    h.select("worker");
    h.refresh_at(SECOND);
    assert!(h.summaries().is_empty());
    let revision = h.revision();
    let mut explain = 0;
    for second in 2..=20 {
        let before = h.revision();
        h.refresh_at(second * SECOND);
        explain += h
            .operations_since(before)
            .iter()
            .filter(|op| is_explain_operation(op))
            .count();
    }
    assert_eq!(explain, 0, "no explanations commit: {revision}");
}

/// PX-096 Codex review (PR #150): Linux keeps a task's name to 15 bytes, so
/// procfs shows the demo worker `srtop-demo-worker` as `srtop-demo-work`
/// and attaches no command text. The filter the guide has the user type must
/// match that record; the full binary name would hide both workers.
#[test]
fn the_guides_filter_matches_the_name_procfs_shows_for_a_demo_worker() {
    use srui_process_explorer::explain_view::{guide_rows, GUIDE_WORKER_FILTER, LINUX_COMM_BYTES};
    use srui_process_explorer::filter::FilterQuery;
    use srui_process_explorer::procfs::parse_stat;
    // A `/proc/<pid>/stat` line as Linux writes it for the running worker:
    // `comm` cut to 15 bytes, then fields 3 onwards (start time 123456).
    let line = b"4242 (srtop-demo-work) R 1 4242 4242 0 -1 4194304 120 0 0 0 95 5 0 0 20 0 2 0 123456 9000000 300 18446744073709551615";
    let stat = parse_stat(4242, line).expect("a well-formed stat line");
    let shown = stat.display_name.as_str().to_string();
    assert_eq!(shown, "srtop-demo-work");
    assert!(shown.len() <= LINUX_COMM_BYTES);
    let record = ProcessRecord {
        state: STATE_NOT_COLLECTED,
        kind: KIND_NOT_COLLECTED,
        lineage: Lineage::new(1, 4242),
        owner: Observed::Known(ME),
        key: key(4242, "d"),
        display_name: stat.display_name,
        resident: Observed::Known(MIB),
        cpu: CpuUsage::WarmingUp,
    };
    assert_eq!(
        record.command_text(),
        None,
        "procfs attaches no command text"
    );
    assert!(FilterQuery::parse(GUIDE_WORKER_FILTER).matches_record(&record));
    // The binary's full name, which the guide must not ask for, hides it.
    assert!(!FilterQuery::parse("srtop-demo-worker").matches_record(&record));
    // A source that shows the full name still matches (substring).
    assert!(
        FilterQuery::parse(GUIDE_WORKER_FILTER).matches_name_and_command("srtop-demo-worker", None)
    );
    // The guide's step names exactly this filter, and never the full name.
    let rows = guide_rows();
    assert!(
        rows[1][1].starts_with(&format!("Type {GUIDE_WORKER_FILTER} in 'Filter processes'")),
        "{:?}",
        rows[1]
    );
    for cell in rows.iter().flatten() {
        assert!(!cell.contains("srtop-demo-worker"), "{cell}");
        assert!(!cell.contains("{filter}"), "{cell}");
    }
}

#[test]
fn the_explanation_modules_name_no_process_action_or_handler() {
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
        "fs",
        "File",
        "env",
        "unsafe",
        "extern",
    ];
    for file in ["src/explain.rs", "src/explain_view.rs"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let source = std::fs::read_to_string(&path).unwrap();
        let stream: TokenStream = source.parse().unwrap();
        let mut found = Vec::new();
        idents(stream, &mut found);
        assert!(found.len() > 200, "{file} was read: {}", found.len());
        for name in forbidden {
            assert!(
                !found.iter().any(|ident| ident == name),
                "{file} names {name}"
            );
        }
    }
}
