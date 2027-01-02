//! PX-073-G21 acceptance through the real event path: the dashboard window's
//! Terminate… asks one question, and every rule of PX-028 to PX-031 holds for
//! it (window-chrome.md §5.4; D1 §§6.2, 7.2, 7.4, 7.7, 18.2, 27).
//!
//! The executor is the real `PidfdTerminator` over a fake kernel that
//! numbers each process instance and records every open and every signal, so
//! "nothing was sent" and "sent once" are observed, not inferred. Every click
//! is a wire event the session admits, validates and dispatches.

use srui_process_explorer::actions::{
    lock_actions, ActionGate, ActionMode, ActionTargets, DryRunExecutor, ObservedOutcome, PanelIds,
    ProcessActions, Refusal, SharedActions, SupportChain, SupportRole,
};
use srui_process_explorer::chrome::{
    Sheet, CR_TERMINATE, CT_TERMINATE, CUSTOMIZE_DONE, INTERVAL_CANCEL, MP_TERMINATE, MV_CUSTOMIZE,
    TB_TERMINATE, TERMINATE, TERMINATE_BODY, TERMINATE_CANCEL, TERMINATE_TARGET,
};
use srui_process_explorer::handle::{HandleSignal, Pidfd, PidfdSystem, ProcessHandles};
use srui_process_explorer::on_demand::{MonotonicClock, SourceTime};
use srui_process_explorer::owner::Accounts;
use srui_process_explorer::refresh::{lock_view, SharedView};
use srui_process_explorer::source::*;
use srui_process_explorer::terminate::PidfdTerminator;
use srui_process_explorer::window::{
    ABOUT_DONE_CPU, INSPECTOR_TERMINATE, TERMINATE_ASIDE, TERMINATE_NOTE,
};
use srui_process_explorer::*;
use srui_sdk::{
    CommitValidator, EnumToken, ItemId, NodeId, Operation, PropertyRef, TypeRef, Value, Visibility,
    ACTIVATE, ENABLED, LABEL, TEXT,
};
use srui_semantic_tree::{Event as DomainEvent, EventValidationError, SemanticStore, StoreError};
use srui_sessiond::{EventOutcome, Session};
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const CLIENT: &[u8] = b"px073g21-client";
const OTHER_CLIENT: &[u8] = b"px073g21-other-client";
const SOURCE: &str = "px073g21-fixture-v1";
const ME: u32 = 1000;
const SOMEONE: u32 = 1001;
const SIGTERM: i32 = 15;
/// Every Terminate… of the window.
const ITEMS: [NodeId; 5] = [
    TB_TERMINATE,
    MP_TERMINATE,
    CT_TERMINATE,
    CR_TERMINATE,
    INSPECTOR_TERMINATE,
];
/// Those of a menu.
const IN_A_MENU: [NodeId; 3] = [MP_TERMINATE, CT_TERMINATE, CR_TERMINATE];

fn record(pid: u32, start: u64, name: &str, owner: u32) -> ProcessRecord {
    ProcessRecord {
        state: STATE_NOT_COLLECTED,
        kind: KIND_NOT_COLLECTED,
        lineage: Lineage::new(1, 100),
        owner: Observed::Known(owner),
        key: ProcessKey {
            source: SourceId(SOURCE.into()),
            host: Observed::Known(HostId("g21-host".into())),
            boot: Observed::Known(BootId("g21-boot".into())),
            pid_namespace: Observed::Known(PidNamespaceId(7)),
            pid: Observed::Known(pid),
            creation: CreationToken::LinuxBootTicks(start),
            thread: None,
        },
        display_name: DisplayName::from(name),
        resident: Observed::Known(4096),
        cpu: CpuUsage::Measured(CpuInterval {
            ticks: 1,
            ticks_per_second: 100,
            elapsed: Duration::from_secs(1),
        }),
    }
}

/// `init` (1), `worker` (4101, mine), `other` (4102, someone else's),
/// `spare` (4103, mine) and `server` (4104, mine).
fn host() -> Vec<ProcessRecord> {
    vec![
        record(1, 1, "init", ME),
        record(4101, 500, "worker", ME),
        record(4102, 600, "other", SOMEONE),
        record(4103, 700, "spare", ME),
        record(4104, 800, "server", ME),
    ]
}

fn without(pid: u32) -> Vec<ProcessRecord> {
    let mut records = host();
    records.retain(|record| record.key.pid != Observed::Known(pid));
    records
}

/// What the next scans read.
#[derive(Clone)]
struct Host(Arc<Mutex<Vec<ProcessRecord>>>);

impl ProcessSource for Host {
    fn status_text(&self) -> &str {
        "Read-only · PX-073-G21 fixture"
    }

    fn accounts(&self) -> Accounts {
        Accounts::fixed(ME, &[(ME, "alice"), (SOMEONE, "bob")])
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        ProcessSnapshot {
            source: SourceId(SOURCE.into()),
            sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
            records: self.0.lock().unwrap().clone(),
            vanished: 0,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::with_limit(16),
            completeness: Completeness::Complete,
            system: SystemSample::not_provided(),
        }
    }
}

#[derive(Debug, Default)]
struct ManualClock(AtomicU64);

impl ManualClock {
    fn advance(&self, by: Duration) {
        self.0.fetch_add(by.as_nanos() as u64, Ordering::SeqCst);
    }
}

impl MonotonicClock for ManualClock {
    fn now(&self) -> SourceTime {
        SourceTime(Duration::from_nanos(self.0.load(Ordering::SeqCst)))
    }
}

/// The view's clock, which its figures go stale by: a test advances it, so no
/// pause of the machine makes a sample old.
#[derive(Debug, Default)]
struct ScanClock(ManualClock);

impl srui_process_explorer::procfs::MonotonicClock for ScanClock {
    fn now(&self) -> Duration {
        MonotonicClock::now(&self.0).0
    }
}

/// Refuses the next commits that dismiss the Terminate sheet, and notes which
/// revisions presented it and promoted a row.
#[derive(Debug, Default)]
struct KeepSheet {
    /// How many it still refuses.
    refuse: AtomicU64,
    presented: AtomicU64,
    promoted: AtomicU64,
}

impl CommitValidator for KeepSheet {
    fn check(
        &self,
        before: &SemanticStore,
        ops: &[Operation],
        _: &SemanticStore,
    ) -> Result<(), StoreError> {
        let shown = Value::from(EnumToken::from(Visibility::Visible));
        for op in ops {
            if let Operation::SetProperty {
                id,
                property,
                value,
            } = op
            {
                let revision = before.revision().get() + 1;
                if *id == TERMINATE && *property == PropertyRef::VISIBILITY && *value == shown {
                    self.presented.store(revision, Ordering::SeqCst);
                }
                if *id == TABLE && *property == PropertyRef::VALUE {
                    self.promoted.store(revision, Ordering::SeqCst);
                }
            }
        }
        let dismisses = ops.iter().any(|op| {
            matches!(op, Operation::SetProperty { id, property, value }
                if *id == TERMINATE && *property == PropertyRef::VISIBILITY && *value != shown)
        });
        let refused = dismisses
            && self
                .refuse
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    left.checked_sub(1)
                })
                .is_ok();
        if refused {
            return Err(StoreError::OperationError("refused by the test".into()));
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
struct State {
    /// The live instance under each PID, by its start time.
    processes: HashMap<u32, u64>,
    delivered: Vec<(u32, u64, i32)>,
    /// Every open asked for, one that fails too.
    opens: usize,
}

#[derive(Debug, Clone)]
struct Kernel {
    state: Arc<Mutex<State>>,
    available: bool,
}

impl Kernel {
    fn new(available: bool) -> Self {
        let mut state = State::default();
        for record in host() {
            if let (Observed::Known(pid), CreationToken::LinuxBootTicks(start)) =
                (&record.key.pid, &record.key.creation)
            {
                state.processes.insert(*pid, *start);
            }
        }
        Self {
            state: Arc::new(Mutex::new(state)),
            available,
        }
    }
}

#[derive(Debug)]
struct FakePidfd {
    state: Arc<Mutex<State>>,
    pid: u32,
    start: u64,
}

impl Pidfd for FakePidfd {
    fn send(&self, signal: HandleSignal) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        if state.processes.get(&self.pid) != Some(&self.start) {
            return Err(io::Error::from_raw_os_error(3));
        }
        state
            .delivered
            .push((self.pid, self.start, signal.number()));
        Ok(())
    }
}

impl PidfdSystem for Kernel {
    fn available(&self) -> bool {
        self.available
    }

    fn open(&self, pid: u32) -> io::Result<Box<dyn Pidfd>> {
        let mut state = self.state.lock().unwrap();
        state.opens += 1;
        let Some(start) = state.processes.get(&pid).copied() else {
            return Err(io::Error::from_raw_os_error(3));
        };
        Ok(Box::new(FakePidfd {
            state: Arc::clone(&self.state),
            pid,
            start,
        }))
    }

    fn read_stat(&self, pid: u32) -> io::Result<Vec<u8>> {
        let state = self.state.lock().unwrap();
        let Some(start) = state.processes.get(&pid) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        Ok(
            format!("{pid} (w) S 1 1 1 0 -1 0 0 0 0 0 1 1 0 0 20 0 1 0 {start} 4096 10\n")
                .into_bytes(),
        )
    }

    fn boot_id(&self) -> io::Result<String> {
        Ok("g21-boot".into())
    }

    fn pid_namespace(&self) -> io::Result<u64> {
        Ok(7)
    }
}

struct Window {
    session: Arc<Session>,
    view: SharedView,
    gate: SharedActions,
    kernel: Kernel,
    clock: Arc<ManualClock>,
    scans: Arc<ScanClock>,
    keep_sheet: Arc<KeepSheet>,
    host: Host,
    client: &'static [u8],
    seq: u64,
}

/// srtop's window as `main` builds it with `--dashboard --actions terminate`
/// over the fake kernel, the gate as `configure` leaves it.
fn window_with(kernel: Kernel, configure: impl FnOnce(ActionGate) -> ActionGate) -> Window {
    let clock = Arc::new(ManualClock::default());
    let handles = ProcessHandles::new(
        Arc::new(kernel.clone()),
        Arc::clone(&clock) as Arc<dyn MonotonicClock>,
        SourceId(SOURCE.into()),
    );
    let gate = configure(
        ActionGate::new(
            ActionMode::Terminate,
            Arc::new(PidfdTerminator::with_handles(handles)) as Arc<dyn ProcessActions>,
        )
        .with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>)
        .with_panel_slots(16),
    );
    // The terminator has probed the kernel with this test's own PID, which may
    // be one of the fixture's: only what an action opens is counted.
    kernel.state.lock().unwrap().opens = 0;
    window_of(kernel, clock, gate)
}

fn window_of(kernel: Kernel, clock: Arc<ManualClock>, gate: ActionGate) -> Window {
    let session = Arc::new(Session::mint());
    let mut host = Host(Arc::new(Mutex::new(host())));
    let (view, _) = start_from_source(&session, &mut host).unwrap();
    let scans = Arc::new(ScanClock::default());
    let view = view.with_clock(Arc::clone(&scans) as Arc<_>);
    let view: SharedView = Arc::new(Mutex::new(view));
    install_dashboard(&session, &view).unwrap();
    install_sampling_handlers(&session, &view);
    install_inspector(&session, &view, None);
    let gate: SharedActions = Arc::new(Mutex::new(gate));
    install_actions(&session, &view, &gate).unwrap();
    // The question names the owner, which a worker looks up.
    assert!(lock_view(&view)
        .owner_filter()
        .names()
        .wait_idle(Duration::from_secs(10)));
    let keep_sheet = Arc::new(KeepSheet::default());
    session.add_commit_validator(Arc::clone(&keep_sheet) as Arc<dyn CommitValidator>);
    Window {
        session,
        view,
        gate,
        kernel,
        clock,
        scans,
        keep_sheet,
        host,
        client: CLIENT,
        seq: 0,
    }
}

fn window() -> Window {
    window_with(Kernel::new(true), |gate| gate)
}

impl Window {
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
            format!("px073g21-event-{}", self.seq),
            self.session.current_revision(),
            node,
            event,
            arguments,
        )
        .with_client_instance_id(self.client.to_vec())
        .to_wire()
    }

    /// A click on `node` that `client` made while it showed `revision`.
    fn click_seen_at(
        &mut self,
        client: &'static [u8],
        node: NodeId,
        revision: u64,
    ) -> srui_protocol::Event {
        let mut event = self.event(node, ACTIVATE, Vec::new());
        event.client_instance_id = client.to_vec();
        event.observed_revision = revision;
        event
    }

    /// `client` selected `item` while it showed `revision`.
    fn selected_at(
        &mut self,
        client: &'static [u8],
        item: ItemId,
        revision: u64,
    ) -> srui_protocol::Event {
        let value = vec![(PropertyRef::VALUE, Value::ItemId(item))];
        let mut event = self.event(TABLE, TypeRef::EVENT_SELECTION_CHANGED, value);
        event.client_instance_id = client.to_vec();
        event.observed_revision = revision;
        event
    }

    fn deliver(&self, event: &srui_protocol::Event) -> EventOutcome {
        self.session.process_event(event).expect("admitted")
    }

    fn try_click(&mut self, node: NodeId) -> EventOutcome {
        let event = self.event(node, ACTIVATE, Vec::new());
        self.deliver(&event)
    }

    fn click(&mut self, node: NodeId) {
        let outcome = self.try_click(node);
        assert!(
            matches!(outcome, EventOutcome::Processed { .. }),
            "{node:?}: {outcome:?}"
        );
    }

    /// What a client sends when a row is clicked, or when a context menu
    /// opens on a row that is not the selected one.
    fn select(&mut self, pid: u32) {
        let item = self.item(pid);
        self.select_item(item);
    }

    fn item(&self, pid: u32) -> ItemId {
        self.session.with_store(|store| {
            let wanted = Value::UnsignedInt(u64::from(pid));
            store
                .get_model(MODEL)
                .unwrap()
                .items
                .values()
                .find(|item| matches!(&item.value, Value::List(cells) if cells.contains(&wanted)))
                .map(|item| item.item_id)
                .unwrap_or_else(|| panic!("PID {pid} is listed"))
        })
    }

    fn select_item(&mut self, item: ItemId) {
        let event = self.event(
            TABLE,
            TypeRef::EVENT_SELECTION_CHANGED,
            vec![(PropertyRef::VALUE, Value::ItemId(item))],
        );
        assert!(matches!(
            self.deliver(&event),
            EventOutcome::Processed { .. }
        ));
    }

    /// One scan, of `records`.
    fn sample(&mut self, records: Vec<ProcessRecord>) {
        *self.host.0.lock().unwrap() = records;
        lock_view(&self.view)
            .refresh(&self.session, &mut self.host)
            .unwrap();
    }

    /// What the refresh loop's timer does when it fires.
    fn timer(&self) {
        lock_view(&self.view).observe_actions(&self.session);
    }

    fn property(&self, node: NodeId, property: PropertyRef) -> Option<Value> {
        self.session
            .with_store(|store| store.get_node(node)?.get_property(property).cloned())
    }

    fn string(&self, node: NodeId, property: PropertyRef) -> String {
        match self.property(node, property) {
            Some(Value::String(text)) => text,
            other => panic!("{node:?} {property:?}: {other:?}"),
        }
    }

    fn help(&self, node: NodeId) -> String {
        self.string(node, PropertyRef::ACCESSIBLE_DESCRIPTION)
    }

    fn enabled(&self, node: NodeId) -> bool {
        self.property(node, ENABLED) != Some(Value::Bool(false))
    }

    fn is_shown(&self, node: NodeId) -> bool {
        let hidden = [Visibility::Hidden, Visibility::Collapsed]
            .map(|hidden| Some(Value::from(EnumToken::from(hidden))));
        !hidden.contains(&self.property(node, PropertyRef::VISIBILITY))
    }

    fn presented(&self) -> bool {
        let held = lock_view(&self.view)
            .dashboard()
            .is_some_and(|dashboard| dashboard.sheet() == Some(Sheet::Terminate));
        assert_eq!(held, self.is_shown(TERMINATE));
        held
    }

    fn panel(&self) -> Option<PanelIds> {
        lock_actions(&self.gate).pending_panel()
    }

    /// Selects `pid`, chooses Terminate… and returns the question's nodes.
    fn ask(&mut self, pid: u32) -> PanelIds {
        self.select(pid);
        self.click(TB_TERMINATE);
        assert!(self.presented());
        self.panel().expect("a question waits")
    }

    fn title(&self) -> String {
        self.string(TERMINATE_TARGET, TEXT)
    }

    /// The sheet's reason, which is shown exactly while there is one.
    fn note(&self) -> String {
        let note = self.string(TERMINATE_NOTE, TEXT);
        assert_eq!(self.is_shown(TERMINATE_NOTE), !note.is_empty());
        note
    }

    fn aside(&self) -> String {
        let aside = self.string(TERMINATE_ASIDE, TEXT);
        assert_eq!(self.is_shown(TERMINATE_ASIDE), !aside.is_empty());
        aside
    }

    /// Whether Ask Again is offered; it is never offered dead.
    fn asks_again(&self) -> bool {
        let offered = self.is_shown(ACTION_PREPARE);
        assert!(!offered || self.enabled(ACTION_PREPARE), "a dead button");
        assert_eq!(self.string(ACTION_PREPARE, LABEL), "Ask Again");
        offered
    }

    fn sent(&self) -> Vec<(u32, u64, i32)> {
        self.kernel.state.lock().unwrap().delivered.clone()
    }

    fn opens(&self) -> usize {
        self.kernel.state.lock().unwrap().opens
    }

    /// The inspector's line about the last request.
    fn outcome_line(&self) -> String {
        let line = self.string(ACTIONS_OBSERVED, TEXT);
        assert_eq!(self.is_shown(ACTIONS_OBSERVED), !line.is_empty());
        line
    }

    /// The sheet says why, offers only the way out, and sent nothing.
    fn says_only(&self, title: &str, note: &str) {
        assert!(self.presented(), "{note}");
        assert_eq!((self.title().as_str(), self.note().as_str()), (title, note));
        assert_eq!(self.string(TERMINATE_CANCEL, LABEL), "Close");
        assert!(self.panel().is_none() && !self.asks_again() && self.aside().is_empty());
        assert!(
            !self.is_shown(TERMINATE_BODY),
            "an empty line takes no room"
        );
    }
}

fn gone(outcome: &EventOutcome) -> bool {
    matches!(
        outcome,
        EventOutcome::Rejected {
            error: EventValidationError::NodeNotFound(_),
            ..
        }
    )
}

fn disabled(outcome: &EventOutcome) -> bool {
    matches!(
        outcome,
        EventOutcome::Rejected { error, .. } if !matches!(error, EventValidationError::NodeNotFound(_))
    )
}

/// Two clicks: Terminate… asks and sends nothing, Terminate sends one SIGTERM
/// to that instance and closes the sheet. The same click delivered again and
/// a second click send nothing.
#[test]
fn two_clicks_send_one_signal_and_a_double_confirm_sends_no_second() {
    let mut w = window();
    let panel = w.ask(4101);
    assert_eq!(w.title(), "Terminate worker (PID 4101)?");
    assert!(w
        .string(panel.question, TEXT)
        .starts_with("Owned by alice (UID 1000)."));
    assert_eq!((w.opens(), w.sent()), (0, vec![]), "asking touches nothing");
    let confirm = w.event(panel.confirm, ACTIVATE, Vec::new());
    let second = w.event(panel.confirm, ACTIVATE, Vec::new());
    assert!(matches!(
        w.deliver(&confirm),
        EventOutcome::Processed { .. }
    ));
    assert_eq!(w.sent(), [(4101, 500, SIGTERM)]);
    assert!(!w.presented(), "the sheet closed");
    assert!(matches!(
        w.deliver(&confirm),
        EventOutcome::Duplicate { .. }
    ));
    assert!(gone(&w.deliver(&second)));
    w.click(TERMINATE_CANCEL);
    assert_eq!(w.sent().len(), 1);
    assert!(!w.presented());
}

/// Every Terminate… asks about the row under the click: a context menu that
/// opens on another row than the selected one has made it the selected one,
/// and the question, its button and the signal are that process's.
#[test]
fn every_terminate_item_asks_about_the_clicked_row() {
    for item in ITEMS {
        let mut w = window();
        w.select(4101);
        // The right-click on `spare`, then the command.
        w.select(4103);
        w.click(item);
        assert_eq!(w.title(), "Terminate spare (PID 4103)?", "{item:?}");
        let confirm = w.panel().unwrap().confirm;
        assert_eq!(w.help(confirm), "Asks spare (PID 4103) to quit.");
        w.click(confirm);
        assert_eq!(w.sent(), [(4103, 700, SIGTERM)], "{item:?}");
    }
}

/// The question can be answered for 30 s and not at 30 s. Then the sheet
/// says so, its Terminate is gone and Ask Again asks anew, for the same
/// process, with an intent and a button of its own.
#[test]
fn an_expired_question_says_so_and_can_be_asked_again() {
    let expired = "You did not answer within 30 seconds, so nothing was sent.";
    let mut w = window();
    let first = w.ask(4101);
    let due = lock_view(&w.view).action_observation_due();
    assert_eq!(
        due,
        Some(Duration::from_secs(30)),
        "the loop's timer is armed"
    );
    w.clock.advance(Duration::from_millis(29_999));
    w.timer();
    assert!(w.panel().is_some() && !w.asks_again());
    let late = w.event(first.confirm, ACTIVATE, Vec::new());
    w.clock.advance(Duration::from_millis(1));
    w.timer();
    assert!(w.presented() && w.panel().is_none());
    assert_eq!(w.title(), "Terminate worker (PID 4101)?");
    assert_eq!(w.note(), expired);
    assert!(w.asks_again());
    assert_eq!(w.string(TERMINATE_CANCEL, LABEL), "Cancel");
    assert!(gone(&w.deliver(&late)), "the old button is no button");
    assert_eq!(lock_view(&w.view).action_observation_due(), None);

    w.click(ACTION_PREPARE);
    let second = w.panel().expect("asked again");
    assert_ne!(first, second);
    assert!(w.note().is_empty() && !w.asks_again());
    assert_eq!(w.opens(), 0);
    w.click(second.confirm);
    assert_eq!(w.sent(), [(4101, 500, SIGTERM)]);

    // A click that beats the timer is refused all the same.
    let mut w = window();
    let panel = w.ask(4101);
    w.clock.advance(Duration::from_secs(30));
    w.click(panel.confirm);
    assert_eq!((w.opens(), w.sent()), (0, vec![]));
    assert_eq!(w.note(), expired);
    assert!(w.presented() && w.asks_again());
}

/// Ask Again names the expired question's process or is not offered: not
/// after another row was selected, not while updates are paused, and not
/// after the process ended. Its node does nothing where it is not offered.
#[test]
fn ask_again_is_offered_only_for_the_same_process() {
    let expire = |w: &mut Window| {
        w.ask(4101);
        w.clock.advance(Duration::from_secs(30));
        w.timer();
        assert!(w.asks_again());
    };
    let mut w = window();
    expire(&mut w);
    w.select(4103);
    assert!(!w.asks_again(), "another row is selected");
    assert_eq!(w.string(TERMINATE_CANCEL, LABEL), "Close");
    w.click(ACTION_PREPARE);
    assert!(w.panel().is_none(), "nothing is asked about the other row");
    assert_eq!(w.title(), "Terminate worker (PID 4101)?");
    w.select(4101);
    assert!(w.asks_again());

    w.click(SAMPLING_PAUSE);
    assert!(!w.asks_again(), "paused");
    assert!(!w.enabled(ACTION_PREPARE));

    let mut w = window();
    expire(&mut w);
    w.sample(without(4101));
    assert!(!w.asks_again(), "ended");

    // No question was asked, and none expired: the node asks nothing.
    let mut w = window();
    w.select(4101);
    w.click(ACTION_PREPARE);
    assert!(w.panel().is_none() && !w.presented());
}

/// Selecting another row while the question waits withdraws it, and
/// selecting the first one again does not bring it back.
#[test]
fn a_selection_change_withdraws_the_question() {
    let mut w = window();
    let panel = w.ask(4101);
    let confirm = w.event(panel.confirm, ACTIVATE, Vec::new());
    w.select(4103);
    w.says_only(
        "Cannot terminate worker (PID 4101)",
        "This process is no longer the selected one, so nothing was sent.",
    );
    w.select(4101);
    assert!(w.panel().is_none() && !w.asks_again());
    assert!(gone(&w.deliver(&confirm)));
    assert_eq!((w.opens(), w.sent()), (0, vec![]));
    w.click(TERMINATE_CANCEL);
    assert!(!w.presented());
}

/// The process exits, or another one takes its PID, while the question
/// waits: the sheet says so and nothing is sent, least of all to the
/// newcomer.
#[test]
fn a_process_that_ended_or_was_replaced_withdraws_the_question() {
    for (records, note) in [
        (without(4101), "This process has ended."),
        (
            {
                let mut records = without(4101);
                records.push(record(4101, 9_999, "newcomer", ME));
                records
            },
            "This process has ended, and another one now uses its PID.",
        ),
    ] {
        let mut w = window();
        let panel = w.ask(4101);
        let confirm = w.event(panel.confirm, ACTIVATE, Vec::new());
        w.sample(records);
        w.says_only("Cannot terminate worker (PID 4101)", note);
        assert!(gone(&w.deliver(&confirm)));
        assert_eq!((w.opens(), w.sent()), (0, vec![]));
    }
    // The PID changes hands after the last scan: refused once it is opened,
    // the sheet stays and says so.
    let mut w = window();
    let panel = w.ask(4101);
    w.kernel.state.lock().unwrap().processes.insert(4101, 9_999);
    w.click(panel.confirm);
    w.says_only(
        "Cannot terminate worker (PID 4101)",
        "This process has ended, and another one now uses its PID.",
    );
    assert_eq!(w.sent(), []);
    // Or it ends: nothing can be opened.
    let mut w = window();
    let panel = w.ask(4101);
    w.kernel.state.lock().unwrap().processes.remove(&4101);
    w.click(panel.confirm);
    assert!(
        w.presented() && w.note().ends_with("nothing was sent."),
        "{}",
        w.note()
    );
    assert!(w.outcome_line().is_empty(), "no outcome of nothing");
}

/// A process that ended before it was asked about is named like any other:
/// its row has left, the inspector still shows it.
#[test]
fn a_question_about_an_ended_process_names_it() {
    let mut w = window();
    w.select(4101);
    w.sample(without(4101));
    w.click(MP_TERMINATE);
    w.says_only(
        "Cannot terminate worker (PID 4101)",
        "This process has ended.",
    );
    assert_eq!((w.opens(), w.sent()), (0, vec![]));
}

/// Updates pause while the question waits: Terminate is disabled and the
/// sheet says what to do, the process still named; updates resume and the
/// first scan that confirms it enables Terminate again. The question still
/// expires while paused, by the timer alone.
#[test]
fn a_pause_holds_the_question_and_says_why() {
    let why = "Resume updates to terminate a process.";
    let mut w = window();
    let panel = w.ask(4101);
    w.click(SAMPLING_PAUSE);
    assert!(w.presented() && w.panel() == Some(panel));
    assert!(!w.enabled(panel.confirm));
    assert_eq!(
        (w.aside().as_str(), w.help(panel.confirm).as_str()),
        (why, why)
    );
    assert!(disabled(&w.try_click(panel.confirm)));
    assert_eq!(w.opens(), 0);
    w.click(SAMPLING_PAUSE);
    assert!(!w.enabled(panel.confirm), "no scan since the pause");
    assert_eq!(w.aside(), "Wait for the first update after resuming.");
    w.sample(host());
    assert!(w.enabled(panel.confirm) && w.aside().is_empty());
    w.click(panel.confirm);
    assert_eq!(w.sent(), [(4101, 500, SIGTERM)]);

    let mut w = window();
    w.ask(4101);
    w.click(SAMPLING_PAUSE);
    w.clock.advance(Duration::from_secs(30));
    w.timer();
    w.says_only(
        "Terminate worker (PID 4101)?",
        "You did not answer within 30 seconds, so nothing was sent.",
    );
}

/// A second client sees the same sheet. Its Terminate… replaces nothing, and
/// its answer to the first one's question is refused and sends nothing.
#[test]
fn a_second_client_cannot_answer_or_replace_the_question() {
    let mut w = window();
    let panel = w.ask(4101);
    w.client = OTHER_CLIENT;
    for item in ITEMS {
        w.click(item);
        assert_eq!(w.panel(), Some(panel), "{item:?}");
    }
    w.click(panel.confirm);
    assert_eq!((w.opens(), w.sent()), (0, vec![]));
    w.says_only(
        "Cannot terminate worker (PID 4101)",
        "Another window asked this question, so nothing was sent from this one.",
    );
    // Its own question is its own to answer.
    w.click(TERMINATE_CANCEL);
    let own = w.ask(4101);
    w.click(own.confirm);
    assert_eq!(w.sent(), [(4101, 500, SIGTERM)]);
}

/// Scans that still list the process leave its question as it was: a client
/// that was away for them answers it all the same (on the wire,
/// `actions_wire_test.rs`).
#[test]
fn the_question_outlives_scans_that_confirm_its_process() {
    let mut w = window();
    let panel = w.ask(4101);
    w.clock.advance(Duration::from_secs(20));
    w.sample(host());
    assert!(w.presented() && w.panel() == Some(panel));
    w.click(panel.confirm);
    assert_eq!(w.sent(), [(4101, 500, SIGTERM)]);
}

/// A process that cannot be terminated: the sheet opens with the reason and
/// the way out, and no handle is opened.
#[test]
fn a_process_that_cannot_be_terminated_says_why_and_offers_only_close() {
    struct Serving;
    impl SupportChain for Serving {
        fn protects(&self, _: &ProcessKey, pid: u32) -> Result<(), Refusal> {
            match pid {
                4104 => Err(Refusal::SupportChain {
                    pid,
                    role: SupportRole::ThisServer,
                }),
                _ => Ok(()),
            }
        }
    }
    for (pid, name, note) in [
        (
            1,
            "init",
            "PID 1 is protected: every other process depends on it.",
        ),
        (
            4102,
            "other",
            "This process belongs to another user (UID 1001); this server only terminates those of its own account (UID 1000).",
        ),
        (4103, "spare", "PID 4103 is protected on this server."),
        (
            4104,
            "server",
            "This is srtop itself, which shows you this window.",
        ),
    ] {
        let mut w = window_with(Kernel::new(true), |gate| {
            gate.with_protected_pids([1, 4103])
                .with_support_chain(Arc::new(Serving))
        });
        w.select(pid);
        w.click(TB_TERMINATE);
        w.says_only(&format!("Cannot terminate {name} (PID {pid})"), note);
        assert_eq!((w.opens(), w.sent()), (0, vec![]));
        w.click(TERMINATE_CANCEL);
        assert!(!w.presented());
    }
}

/// A disabled Terminate… says why in its help, which a client shows at the
/// pointer and reads to assistive technology: every one of the five the
/// same, and a click on it is refused.
#[test]
fn a_disabled_terminate_says_why() {
    // A menu opens before srtop knows its row, or stands open while another
    // client selects, so what its Terminate… says first is of the one before:
    // it is off only where no process at all can be terminated, and the sheet
    // says why otherwise.
    let says_of = |w: &mut Window, of_the_process: bool, why: &str| {
        for item in ITEMS {
            if of_the_process && IN_A_MENU.contains(&item) {
                assert!(w.enabled(item), "{item:?}: {why}");
                assert_eq!(w.help(item), why, "{item:?}");
                w.click(item);
                assert_eq!(w.note(), why);
                w.click(TERMINATE_CANCEL);
                continue;
            }
            assert!(!w.enabled(item), "{item:?}: {why}");
            assert_eq!(w.help(item), why, "{item:?}");
            assert!(disabled(&w.try_click(item)), "{item:?}: {why}");
        }
        assert!(!w.presented() && w.panel().is_none());
    };
    let says = |w: &mut Window, why: &str| says_of(w, false, why);
    let mut w = window();
    says_of(&mut w, true, "Select a process to terminate it.");
    w.select(4101);
    for item in ITEMS {
        assert!(w.enabled(item));
        assert_eq!(
            w.help(item),
            "Asks you to confirm first, then asks the selected process to quit."
        );
    }
    w.click(SAMPLING_PAUSE);
    says(&mut w, "Resume updates to terminate a process.");
    w.click(SAMPLING_PAUSE);
    says(&mut w, "Wait for the first update after resuming.");
    w.sample(host());
    assert!(ITEMS.iter().all(|item| w.enabled(*item)));
    w.sample(without(4101));
    says_of(&mut w, true, "This process has ended.");

    // A host without PID file descriptors: the window also says it in the
    // inspector, and everything else of it works.
    let why = "Terminating a process needs Linux 5.3 or later on this server.";
    let mut w = window_with(Kernel::new(false), |gate| gate);
    w.select(4101);
    says(&mut w, why);
    assert_eq!(w.outcome_line(), why);
    w.sample(host());
    w.click(SAMPLING_PAUSE);
    says(&mut w, why);

    let read_only = ActionGate::new(ActionMode::ReadOnly, Arc::new(DryRunExecutor::default()));
    let mut w = window_of(Kernel::new(true), Arc::default(), read_only);
    w.select(4101);
    says(
        &mut w,
        "This server is read-only and terminates no process.",
    );
}

/// What became of the process is one plain line in the inspector: asked,
/// then ended or still running. It stays while that process, or nothing, is
/// selected and goes when another is selected once it is known.
#[test]
fn the_inspector_says_what_became_of_the_process() {
    let mut w = window();
    let panel = w.ask(4101);
    assert!(w.outcome_line().is_empty());
    w.click(panel.confirm);
    assert_eq!(w.outcome_line(), "worker (PID 4101) was asked to quit.");
    // Selecting another process before the outcome is known keeps the line.
    w.select(4103);
    assert_eq!(w.outcome_line(), "worker (PID 4101) was asked to quit.");
    w.select(4101);
    w.sample(without(4101));
    w.sample(without(4101));
    assert!(matches!(
        lock_actions(&w.gate).observed(),
        Some(ObservedOutcome::ExitedAfterRequest { .. })
    ));
    assert_eq!(w.outcome_line(), "worker (PID 4101) has ended.");
    w.sample(without(4101));
    assert_eq!(w.outcome_line(), "worker (PID 4101) has ended.");
    // The row left and took the selection with it: the line is what is left.
    let cleared = w.event(TABLE, TypeRef::EVENT_SELECTION_CHANGED, Vec::new());
    w.deliver(&cleared);
    assert_eq!(w.outcome_line(), "worker (PID 4101) has ended.");
    w.select(4103);
    assert_eq!(w.outcome_line(), "");

    let mut w = window();
    let panel = w.ask(4101);
    w.click(panel.confirm);
    w.sample(host());
    w.sample(host());
    w.clock.advance(Duration::from_secs(10));
    w.timer();
    assert_eq!(
        w.outcome_line(),
        "worker (PID 4101) is still running 10 seconds after it was asked to quit."
    );
    assert_eq!(w.sent().len(), 1, "nothing else is ever sent");
    // The next question starts without it.
    w.click(TB_TERMINATE);
    assert_eq!(w.outcome_line(), "");
}

/// A dry run is the same two clicks with one line more, and reaches no
/// process.
#[test]
fn a_test_run_is_the_same_question_and_sends_nothing() {
    let clock = Arc::new(ManualClock::default());
    let gate = ActionGate::new(ActionMode::DryRun, Arc::new(DryRunExecutor::default()))
        .with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>)
        .with_panel_slots(4);
    let mut w = window_of(Kernel::new(true), clock, gate);
    let panel = w.ask(4101);
    assert_eq!(w.title(), "Terminate worker (PID 4101)?");
    assert_eq!(w.string(panel.confirm, LABEL), "Terminate");
    assert_eq!(w.aside(), "This is a test: nothing is sent to the process.");
    w.click(panel.confirm);
    assert!(!w.presented());
    assert_eq!((w.opens(), w.sent()), (0, vec![]));
    assert_eq!(
        w.outcome_line(),
        "Test: worker (PID 4101) would have been asked to quit. Nothing was sent."
    );
    w.select(4103);
    assert_eq!(w.outcome_line(), "");
}

/// One sheet at a time: while another is presented, Terminate… asks nothing,
/// so no question waits that nobody sees.
#[test]
fn no_question_waits_behind_another_sheet() {
    let mut w = window();
    w.select(4101);
    w.click(MV_CUSTOMIZE);
    w.click(MP_TERMINATE);
    assert!(w.panel().is_none() && !w.presented());
}

/// Whatever dismisses the Terminate sheet withdraws its question: another
/// sheet's Done that was sent before this one was presented closes it, and
/// the button under it, clicked a moment before, sends nothing.
#[test]
fn a_question_goes_with_its_sheet_whatever_dismisses_it() {
    for done in [ABOUT_DONE_CPU, CUSTOMIZE_DONE, INTERVAL_CANCEL] {
        let mut w = window();
        let panel = w.ask(4101);
        let confirm = w.event(panel.confirm, ACTIVATE, Vec::new());
        w.client = OTHER_CLIENT;
        w.click(done);
        assert!(!w.presented(), "{done:?}");
        assert!(w.panel().is_none(), "{done:?}: a question nobody sees");
        assert!(gone(&w.deliver(&confirm)), "{done:?}");
        assert_eq!((w.opens(), w.sent()), (0, vec![]), "{done:?}");
        // And it does not come back with the next sheet.
        w.client = CLIENT;
        assert_ne!(w.ask(4101), panel);
    }
}

/// The question's button exists one commit before the sheet that asks it is
/// presented. A click observed before the presentation is none: it sends
/// nothing and changes nothing, and the one observed at it counts.
#[test]
fn an_answer_counts_from_the_commit_that_presented_the_question() {
    let mut w = window();
    w.select(4101);
    let before = w.session.current_revision();
    w.click(TB_TERMINATE);
    let presented = w.session.current_revision();
    assert!(
        presented > before + 1,
        "the button and the presentation are two commits"
    );
    let panel = w.panel().unwrap();
    for revision in before..presented {
        let early = w.click_seen_at(CLIENT, panel.confirm, revision);
        w.deliver(&early);
        assert_eq!((w.opens(), w.sent()), (0, vec![]), "seen at {revision}");
        assert!(w.presented() && w.panel() == Some(panel), "{revision}");
        assert!(w.enabled(panel.confirm));
    }
    let answer = w.click_seen_at(CLIENT, panel.confirm, presented);
    w.deliver(&answer);
    assert_eq!(w.sent(), [(4101, 500, SIGTERM)]);
}

/// Cancel, Close and Ask Again keep their nodes from one question to the next.
/// A click on one that was made on an earlier question, and arrives after
/// another client has asked another, leaves that one as it is.
#[test]
fn a_late_click_on_an_earlier_sheet_changes_nothing_of_a_later_one() {
    let expire = |w: &mut Window| {
        w.clock.advance(Duration::from_secs(30));
        w.timer();
        assert!(w.asks_again());
    };
    // Cancel under a question, and Close under a refusal.
    for first in [4101, 1] {
        let mut w = window();
        w.select(first);
        w.click(TB_TERMINATE);
        assert!(w.presented());
        let late = w.event(TERMINATE_CANCEL, ACTIVATE, Vec::new());
        w.client = OTHER_CLIENT;
        w.click(TERMINATE_CANCEL);
        let own = w.ask(4103);
        w.deliver(&late);
        assert!(w.presented() && w.panel() == Some(own), "{first}");
        w.click(own.confirm);
        assert_eq!(w.sent(), [(4103, 700, SIGTERM)]);
        // Nor does one that arrives once no sheet is presented.
        let none = w.event(TERMINATE_CANCEL, ACTIVATE, Vec::new());
        w.deliver(&none);
        assert!(!w.outcome_line().is_empty() && !w.presented());
    }
    // Ask Again.
    let mut w = window();
    w.ask(4101);
    expire(&mut w);
    let late = w.event(ACTION_PREPARE, ACTIVATE, Vec::new());
    w.client = OTHER_CLIENT;
    w.click(TERMINATE_CANCEL);
    w.ask(4103);
    expire(&mut w);
    w.deliver(&late);
    assert!(w.panel().is_none(), "nothing is asked for the late click");
    assert!(w.asks_again());
    w.click(ACTION_PREPARE);
    assert!(w.panel().is_some());
}

/// While the figures are stale nothing is terminated on them: the question is
/// held with its reason, as while updates are paused, and the next sample
/// gives it back. One late scan is not stale, so nothing flickers.
#[test]
fn a_stale_view_holds_the_question_until_the_next_sample() {
    let why = "No update has arrived for a while: wait for the next one to terminate a process.";
    let mut w = window();
    w.sample(host());
    let panel = w.ask(4101);
    let revision = w.session.current_revision();
    // Two of the three intervals: what one late scan is.
    w.scans.0.advance(Duration::from_millis(2_999));
    lock_view(&w.view).mark_dashboard_stale(&w.session).unwrap();
    w.timer();
    assert!(w.enabled(panel.confirm) && w.aside().is_empty());
    assert_eq!(w.session.current_revision(), revision, "nothing changed");
    // A click that is as early as the figures' own mark is refused too: the
    // rule is the figures', not its timer's.
    w.scans.0.advance(Duration::from_millis(1));
    assert!(ActionTargets::stale(&*lock_view(&w.view)));
    lock_view(&w.view).mark_dashboard_stale(&w.session).unwrap();
    assert!(w.presented() && w.panel() == Some(panel), "held");
    assert!(!w.enabled(panel.confirm));
    assert_eq!(
        (w.aside().as_str(), w.help(TB_TERMINATE).as_str()),
        (why, why)
    );
    assert!(ITEMS.iter().all(|item| !w.enabled(*item)));
    assert!(disabled(&w.try_click(panel.confirm)));
    assert_eq!((w.opens(), w.sent()), (0, vec![]));
    // The process may have ended meanwhile: the next sample says.
    w.sample(host());
    assert!(w.enabled(panel.confirm) && w.aside().is_empty());
    w.click(panel.confirm);
    assert_eq!(w.sent(), [(4101, 500, SIGTERM)]);

    // Before the timer fired: the answer itself is refused.
    let mut w = window();
    w.sample(host());
    let panel = w.ask(4101);
    w.scans.0.advance(Duration::from_secs(3));
    w.click(panel.confirm);
    assert_eq!((w.opens(), w.sent()), (0, vec![]));
    assert_eq!(w.note(), why);
}

/// After another client's selection this one still shows its own row, and the
/// inspector names the other. A context menu's Terminate… asks about the row it
/// stands on, though the right-click on it reported nothing, the inspector's
/// about the process the inspector names, and one of the Process menu or the
/// toolbar, which could mean either, about none.
#[test]
fn a_command_after_another_clients_selection_asks_about_no_other_process() {
    let why = srui_process_explorer::refresh::CHANGED_MEANWHILE;
    for item in ITEMS {
        let mut w = window();
        w.select(4101);
        w.client = OTHER_CLIENT;
        w.select(4103);
        w.client = CLIENT;
        w.click(item);
        match item {
            CT_TERMINATE | CR_TERMINATE => assert_eq!(w.title(), "Terminate worker (PID 4101)?"),
            INSPECTOR_TERMINATE => assert_eq!(w.title(), "Terminate spare (PID 4103)?"),
            _ => {
                assert!(w.panel().is_none(), "{item:?}");
                w.says_only("Cannot terminate spare (PID 4103)", why);
            }
        }
        // What the sentence says to do works.
        w.click(TERMINATE_CANCEL);
        w.select(4103);
        w.select(4101);
        w.click(item);
        assert_eq!(w.title(), "Terminate worker (PID 4101)?", "{item:?}");
    }

    // A search selects its match in every window, from the commit that says
    // so: a command sent before this window had it is not about the match.
    let mut w = window();
    w.select(4101);
    let early = w.session.current_revision();
    lock_view(&w.view)
        .set_search_from(&w.session, OTHER_CLIENT, "spare")
        .unwrap();
    let click = w.click_seen_at(CLIENT, MP_TERMINATE, early);
    w.deliver(&click);
    w.says_only("Cannot terminate spare (PID 4103)", why);
    w.click(TERMINATE_CANCEL);
    w.click(MP_TERMINATE);
    assert_eq!(w.title(), "Terminate spare (PID 4103)?");
}

/// What a client shows selected is what it chose last or what was promoted
/// since, and a Terminate… about that process is asked, whoever else chose
/// what: the ordinary ways to a process are never refused.
#[test]
fn a_command_about_the_process_its_window_shows_is_always_asked() {
    let asks = |w: &mut Window, title: &str| {
        w.click(CT_TERMINATE);
        assert_eq!(w.title(), title);
        assert!(w.panel().is_some());
        w.click(TERMINATE_CANCEL);
    };
    let worker = "Terminate worker (PID 4101)?";
    let spare = "Terminate spare (PID 4103)?";
    let search = |w: &Window, client: &[u8], text: &str| {
        let before = w.session.current_revision();
        lock_view(&w.view)
            .set_search_from(&w.session, client, text)
            .unwrap();
        before
    };

    // Two clients chose the same process, one after the other.
    let mut w = window();
    w.select(4101);
    w.client = OTHER_CLIENT;
    w.select(4101);
    asks(&mut w, worker);
    w.client = CLIENT;
    asks(&mut w, worker);
    // A client that has chosen nothing, as after a restart of it, means the
    // one process it is shown.
    w.client = b"px073g21-just-attached";
    asks(&mut w, worker);

    // One user types a search and selects another row before its match is
    // there. The match replaces that selection in the window, so the late
    // report of it changes nothing and both go on with the match.
    let mut w = window();
    let item = w.item(4101);
    let before = search(&w, CLIENT, "spare");
    let late = w.selected_at(CLIENT, item, before);
    w.deliver(&late);
    assert!(w.string(INSPECTOR_STATUS, TEXT).contains("PID 4103"));
    asks(&mut w, spare);
    // A click that saw the match of the first letters, before the one of the
    // last ones, which is the same, had come back.
    w.select(4101);
    search(&w, CLIENT, "spa");
    let seen = w.session.current_revision();
    search(&w, CLIENT, "spar");
    let click = w.click_seen_at(CLIENT, CT_TERMINATE, seen);
    w.deliver(&click);
    assert_eq!(w.title(), spare);
    w.click(TERMINATE_CANCEL);
    // And what is selected after the match counts again.
    w.select(4101);
    asks(&mut w, worker);

    // Another client's late report, from before the match, does not bring
    // the match back over what this one has chosen since.
    let mut w = window();
    let item = w.item(4103);
    let before = search(&w, CLIENT, "spare");
    w.select(4101);
    let late = w.selected_at(OTHER_CLIENT, item, before);
    w.deliver(&late);
    asks(&mut w, worker);
}

/// What the server remembers of its clients' selections is bounded: the one
/// that reported longest ago is forgotten. Its window may still show the row
/// it chose, so what it means is not known, and a command of it is refused,
/// with the way on, until it selects again or a search selects for it.
#[test]
fn only_so_many_clients_selections_are_remembered() {
    use srui_process_explorer::refresh::MAX_DISCLOSURE_CLIENTS;
    let mut w = window();
    let (worker, spare) = (w.item(4101), w.item(4103));
    let select = |w: &mut Window, client: &[u8], item| {
        lock_view(&w.view)
            .select_item(&w.session, client, Some(item))
            .unwrap();
    };
    select(&mut w, CLIENT, worker);
    for other in 1..MAX_DISCLOSURE_CLIENTS {
        select(&mut w, format!("other-{other}").as_bytes(), spare);
    }
    w.click(CT_TERMINATE);
    assert_eq!(
        w.title(),
        "Terminate worker (PID 4101)?",
        "still remembered"
    );
    w.click(TERMINATE_CANCEL);
    select(&mut w, b"one more", spare);
    for item in ITEMS {
        w.click(item);
        if item == INSPECTOR_TERMINATE {
            // That one is about the process the inspector names to everybody.
            assert_eq!(w.title(), "Terminate spare (PID 4103)?");
        } else {
            w.says_only(
                "Cannot terminate spare (PID 4103)",
                srui_process_explorer::refresh::CHANGED_MEANWHILE,
            );
        }
        w.click(TERMINATE_CANCEL);
    }
    w.select(4101);
    w.click(CT_TERMINATE);
    assert_eq!(w.title(), "Terminate worker (PID 4101)?");
    w.click(TERMINATE_CANCEL);
    // One whose match came after the last report that was forgotten shows it.
    select(&mut w, b"yet one more", worker);
    lock_view(&w.view)
        .set_search_from(&w.session, b"yet one more", "spare")
        .unwrap();
    w.client = b"px073g21-just-attached";
    w.click(CT_TERMINATE);
    assert_eq!(w.title(), "Terminate spare (PID 4103)?");
}

/// A client that never selected a row itself shows the match of a search. A
/// Terminate… it gave over one match is not about the next, other one that had
/// come up on the server meanwhile: the context menu's is about the match it
/// stood on, and any other about none. Nor is it about what another client
/// selected before this one could read it.
#[test]
fn a_command_overtaken_by_another_match_asks_about_no_other_process() {
    let why = srui_process_explorer::refresh::CHANGED_MEANWHILE;
    for item in ITEMS {
        let mut w = window();
        let search = |w: &Window, text: &str| {
            lock_view(&w.view)
                .set_search_from(&w.session, CLIENT, text)
                .unwrap();
        };
        search(&w, "worker");
        let seen = w.session.current_revision();
        search(&w, "spare");
        let click = w.click_seen_at(CLIENT, item, seen);
        w.deliver(&click);
        if [CT_TERMINATE, CR_TERMINATE].contains(&item) {
            assert_eq!(w.title(), "Terminate worker (PID 4101)?");
        } else {
            w.says_only("Cannot terminate spare (PID 4103)", why);
        }
        w.click(TERMINATE_CANCEL);
        search(&w, "spare");
        w.click(item);
        assert_eq!(w.title(), "Terminate spare (PID 4103)?");
    }

    let mut w = window();
    w.client = OTHER_CLIENT;
    w.select(4101);
    let seen = w.session.current_revision();
    w.select(4103);
    let click = w.click_seen_at(CLIENT, CT_TERMINATE, seen);
    w.deliver(&click);
    w.says_only("Cannot terminate spare (PID 4103)", why);
}

/// The ordinary way, over a slow connection: a right-click on a row that is
/// not selected, and Terminate… before the window has srtop's answer. It is
/// about that row: asked, or refused in words where it cannot be terminated,
/// whichever row was selected before.
#[test]
fn terminate_chosen_at_once_on_another_row_is_about_that_row() {
    for item in [CT_TERMINATE, CR_TERMINATE] {
        for before in [None, Some(4103), Some(1)] {
            let mut w = window();
            if let Some(before) = before {
                w.select(before);
            }
            for (pid, title) in [
                (4101, "Terminate worker (PID 4101)?"),
                (1, "Cannot terminate init (PID 1)"),
            ] {
                let seen = w.session.current_revision();
                let row = w.item(pid);
                let (row, click) = (
                    w.selected_at(CLIENT, row, seen),
                    w.click_seen_at(CLIENT, item, seen),
                );
                w.deliver(&row);
                let outcome = w.deliver(&click);
                assert!(matches!(outcome, EventOutcome::Processed { .. }), "{title}");
                assert_eq!(w.title(), title, "{item:?} after {before:?}");
                assert!(w.presented());
                w.click(TERMINATE_CANCEL);
            }
            assert!(w.sent().is_empty());
        }
    }
}

/// The revisions a click is compared with are those of the very commits that
/// presented the question and promoted the match: another thread commits
/// without pause, so one read after the fact would often be a later one.
#[test]
fn a_question_and_a_match_count_from_their_own_commits() {
    use std::sync::atomic::AtomicBool;
    let mut w = window_with(Kernel::new(true), |gate| gate.with_panel_slots(160));
    let item = w.item(4101);
    let stop = Arc::new(AtomicBool::new(false));
    let (session, stopped) = (Arc::clone(&w.session), Arc::clone(&stop));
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
        for round in 0..150 {
            lock_view(&w.view)
                .set_search_from(
                    &w.session,
                    CLIENT,
                    if round % 2 == 0 { "spare" } else { "server" },
                )
                .unwrap();
            let matched = w.keep_sheet.promoted.load(Ordering::SeqCst);
            let chosen = w.selected_at(CLIENT, item, matched);
            w.deliver(&chosen);
            assert!(
                w.string(INSPECTOR_STATUS, TEXT).contains("PID 4101"),
                "{round}: a selection made on the match counts"
            );
            w.click(TB_TERMINATE);
            let presented = w.keep_sheet.presented.load(Ordering::SeqCst);
            assert_eq!(lock_actions(&w.gate).confirmable_from(), Some(presented));
            let cancel = w.click_seen_at(CLIENT, TERMINATE_CANCEL, presented);
            w.deliver(&cancel);
            assert!(!w.presented(), "{round}: Cancel seen with the question");
        }
    }));
    stop.store(true, Ordering::SeqCst);
    busy.join().unwrap();
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

/// Ask Again is at the other end of the button row than Terminate, which the
/// question it asks brings: the second click of a double-click on it is over
/// no button that sends anything. (Where AppKit puts them:
/// `terminateSheetInEveryState`.)
#[test]
fn ask_again_and_terminate_are_at_opposite_ends_of_the_row() {
    use srui_process_explorer::chrome::{TERMINATE_BUTTONS, TERMINATE_SPACER};
    let row = |w: &Window| {
        w.session
            .with_store(|store| store.children_of(TERMINATE_BUTTONS).unwrap().to_vec())
    };
    let mut w = window();
    let panel = w.ask(4101);
    let asked = [
        ACTION_PREPARE,
        TERMINATE_SPACER,
        TERMINATE_CANCEL,
        panel.confirm,
    ];
    assert_eq!(row(&w), asked);
    assert!(!w.is_shown(ACTION_PREPARE));
    w.clock.advance(Duration::from_secs(30));
    w.timer();
    assert!(w.asks_again());
    assert_eq!(row(&w), asked[..3]);
    w.click(ACTION_PREPARE);
    assert_eq!(row(&w)[..3], asked[..3]);
    assert_eq!(row(&w)[3], w.panel().unwrap().confirm);
}

/// A process the scan could not account for is not said to have ended: its
/// record says that it is no longer observed.
#[test]
fn a_process_no_longer_observed_is_not_said_to_have_ended() {
    let why = "This process is no longer in the list, and it is not known whether it has ended.";
    let mut w = window();
    w.ask(4101);
    // The namespace could not be read, so an absent PID establishes nothing.
    let mut records = without(4101);
    for record in &mut records {
        record.key.pid_namespace = Observed::Missing(MissingReason::Denied);
    }
    w.sample(records);
    w.says_only("Cannot terminate worker (PID 4101)", why);
    w.click(TERMINATE_CANCEL);
    assert_eq!(w.help(TB_TERMINATE), why);
    // As the inspector beside it has always said.
    let status = w.string(INSPECTOR_STATUS, TEXT);
    assert!(status.contains("no longer observed"), "{status}");
}

/// The sheet says that this is a test for as long as it asks, held or not.
#[test]
fn a_held_test_run_still_says_that_it_is_a_test() {
    let clock = Arc::new(ManualClock::default());
    let gate = ActionGate::new(ActionMode::DryRun, Arc::new(DryRunExecutor::default()))
        .with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>)
        .with_panel_slots(4);
    let mut w = window_of(Kernel::new(true), clock, gate);
    let panel = w.ask(4101);
    w.click(SAMPLING_PAUSE);
    let both = "This is a test: nothing is sent to the process. \
                Resume updates to terminate a process.";
    assert_eq!(w.aside(), both);
    assert_eq!(w.help(panel.confirm), both);
}

/// The line about an asked process is not shown beside another one that now
/// has its PID, whenever that one is selected.
#[test]
fn an_outcome_is_not_said_of_another_process_with_the_same_pid() {
    let newcomer = || {
        let mut records = without(4101);
        records.push(record(4101, 9_999, "worker", ME));
        records
    };
    // Selected before the outcome is known.
    let mut w = window();
    let panel = w.ask(4101);
    w.click(panel.confirm);
    w.sample(newcomer());
    w.select(4101);
    assert_eq!(w.outcome_line(), "");
    w.sample(newcomer());
    w.sample(newcomer());
    assert!(matches!(
        lock_actions(&w.gate).observed(),
        Some(ObservedOutcome::ExitedAfterRequest { .. })
    ));
    assert_eq!(w.outcome_line(), "");
    // Selected after it.
    let mut w = window();
    let panel = w.ask(4101);
    w.click(panel.confirm);
    w.sample(newcomer());
    w.sample(newcomer());
    assert_eq!(w.outcome_line(), "worker (PID 4101) has ended.");
    w.select(4101);
    assert_eq!(w.outcome_line(), "");
}

/// The commit that closes an answered sheet is refused: the sheet does not go
/// on asking, says what was done, and closes with the next publication.
#[test]
fn a_sheet_that_could_not_close_says_what_was_done_and_closes_later() {
    let mut w = window();
    w.sample(host());
    let panel = w.ask(4101);
    w.keep_sheet.refuse.store(u64::MAX, Ordering::SeqCst);
    w.click(panel.confirm);
    assert_eq!(w.sent(), [(4101, 500, SIGTERM)]);
    w.says_only(
        "Terminate worker (PID 4101)?",
        "worker (PID 4101) was asked to quit.",
    );
    w.click(TERMINATE_CANCEL);
    assert!(w.presented(), "still refused");
    w.keep_sheet.refuse.store(0, Ordering::SeqCst);
    w.sample(host());
    assert!(!w.presented());
    assert_eq!(w.sent().len(), 1);

    // Refused once: the same click closes it.
    let mut w = window();
    let panel = w.ask(4101);
    w.keep_sheet.refuse.store(1, Ordering::SeqCst);
    w.click(panel.confirm);
    assert!(!w.presented());
    assert_eq!(w.sent().len(), 1);

    // Cancel: the question is over, and its button is gone with it.
    let mut w = window();
    w.sample(host());
    w.ask(4101);
    w.keep_sheet.refuse.store(u64::MAX, Ordering::SeqCst);
    w.click(TERMINATE_CANCEL);
    w.says_only(
        "Terminate worker (PID 4101)?",
        "This question is no longer open, so nothing was sent.",
    );
    w.keep_sheet.refuse.store(0, Ordering::SeqCst);
    w.sample(host());
    assert!(!w.presented());
    assert_eq!((w.opens(), w.sent()), (0, vec![]));
}

/// Cancel under an expired question is the end of it, also while the commit
/// that closes the sheet is refused: an Ask Again clicked before brings no
/// question into a sheet that is about to go.
#[test]
fn nothing_is_asked_again_in_a_sheet_that_is_due_to_close() {
    let mut w = window();
    w.sample(host());
    w.ask(4101);
    w.clock.advance(Duration::from_secs(30));
    w.timer();
    assert!(w.asks_again());
    let queued = w.event(ACTION_PREPARE, ACTIVATE, Vec::new());
    w.keep_sheet.refuse.store(u64::MAX, Ordering::SeqCst);
    w.click(TERMINATE_CANCEL);
    w.deliver(&queued);
    w.says_only(
        "Terminate worker (PID 4101)?",
        "This question is no longer open, so nothing was sent.",
    );
    w.keep_sheet.refuse.store(0, Ordering::SeqCst);
    w.sample(host());
    assert!(!w.presented() && w.panel().is_none());
}

/// Ask Again that is refused shows a new statement, which is its own: a late
/// Cancel of the expired question does not close it unread.
#[test]
fn a_late_cancel_does_not_close_the_refusal_ask_again_brought() {
    let mut w = window_with(Kernel::new(true), |gate| gate.with_panel_slots(1));
    w.ask(4101);
    w.clock.advance(Duration::from_secs(30));
    w.timer();
    let late = w.event(TERMINATE_CANCEL, ACTIVATE, Vec::new());
    w.click(ACTION_PREPARE);
    let why = "srtop has asked too many times since it started; restart it to ask again.";
    w.says_only("Cannot terminate worker (PID 4101)", why);
    w.deliver(&late);
    w.says_only("Cannot terminate worker (PID 4101)", why);
    w.click(TERMINATE_CANCEL);
    assert!(!w.presented());
}

/// The refresh loop withdraws an expired question by its own timer: with one
/// scan a minute, none of them says it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_refresh_loop_expires_the_question_between_scans() {
    use srui_process_explorer::on_demand::SuspendAwareClock;
    use tokio_util::sync::CancellationToken;
    let mut w = window_with(Kernel::new(true), |gate| {
        gate.with_clock(Arc::new(SuspendAwareClock::new()) as Arc<dyn MonotonicClock>)
            .with_lifetime(Duration::from_millis(1_500))
    });
    let stop = CancellationToken::new();
    let polling = tokio::spawn(srui_process_explorer::refresh::poll(
        Arc::clone(&w.view),
        w.host.clone(),
        Arc::clone(&w.session),
        Duration::from_secs(60),
        stop.clone(),
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let scans = ActionTargets::scans(&*lock_view(&w.view));
    w.ask(4101);
    let expired = tokio::time::timeout(Duration::from_secs(10), async {
        while w.panel().is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(expired.is_ok(), "the question expired");
    assert_eq!(ActionTargets::scans(&*lock_view(&w.view)), scans, "no scan");
    assert!(w.presented() && w.asks_again());
    stop.cancel();
    polling.await.unwrap();
}

/// A process that is being recorded (PX-073-G20) is terminated like any
/// other, also while the page Recorded is shown, and its recording shows its
/// end when a scan does; asking, and being asked to quit, end nothing.
#[test]
fn a_recording_shows_the_end_of_the_process_terminated() {
    use srui_process_explorer::history::{HistoryConfig, RecordedState};
    use srui_process_explorer::recorded;
    use srui_process_explorer::window::{Page, HISTORY_CAPTION, PAGES};
    let mut w = window();
    lock_view(&w.view)
        .enable_history(
            &w.session,
            HistoryConfig::new(Duration::from_secs(900)).unwrap(),
        )
        .unwrap();
    w.select(4101);
    w.click(recorded::RECORD_BUTTON);
    let second = |w: &mut Window, records: Vec<ProcessRecord>| {
        w.scans.0.advance(Duration::from_secs(1));
        w.sample(records);
    };
    second(&mut w, host());
    let page = w.event(
        PAGES,
        TypeRef::EVENT_SELECTION_CHANGED,
        vec![(
            PropertyRef::VALUE,
            Value::ItemId(ItemId::new(Page::Recorded.node().get())),
        )],
    );
    w.deliver(&page);
    let state = |w: &Window| {
        let view = lock_view(&w.view);
        let recordings = view.history().unwrap().recordings().to_vec();
        assert_eq!(recordings.len(), 1);
        recordings[0].state()
    };
    w.click(INSPECTOR_TERMINATE);
    assert_eq!(w.title(), "Terminate worker (PID 4101)?");
    assert_eq!(state(&w), RecordedState::Recording);
    let confirm = w.panel().expect("a question waits").confirm;
    w.click(confirm);
    assert_eq!(w.sent(), [(4101, 500, SIGTERM)]);
    assert_eq!(state(&w), RecordedState::Recording, "asked is not ended");
    second(&mut w, host());
    second(&mut w, without(4101));
    assert!(matches!(state(&w), RecordedState::Ended(3_000, _)));
    second(&mut w, without(4101));
    assert_eq!(w.outcome_line(), "worker (PID 4101) has ended.");
    let entry = recorded::entry(0);
    assert!(w.string(entry.state, TEXT).starts_with("Ended "));
    assert!(w.is_shown(entry.remove) && !w.is_shown(entry.stop));
    assert!(w
        .string(HISTORY_CAPTION, TEXT)
        .ends_with("when the process ended."));
    // Neither command is offered for it again.
    for item in ITEMS {
        assert_eq!(w.enabled(item), IN_A_MENU.contains(&item), "{item:?}");
    }
    assert!(!w.enabled(recorded::RECORD_BUTTON));
    assert_eq!(w.sent().len(), 1);
}
