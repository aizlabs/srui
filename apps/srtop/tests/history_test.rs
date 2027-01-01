//! PX-090 acceptance in process: the opt-in, bounded history of the watched
//! processes and the limited host summary, driven by a fake clock and
//! scripted scans (D1 §§17–18, 20.4–20.5, 26).
//!
//! * Off unless turned on; a new view (a new daemon) is a new recording.
//! * A selected process is recorded from the first sample applied while it
//!   is watched; an established exit ends its history read-only, and a PID
//!   reused by a newer process is a separate history.
//! * Pause, a failed scan, missed samples and unread figures are gaps, never
//!   zeros and never interpolated.
//! * The inspector line changes with the recorded state, never per sample:
//!   an unchanging host stays an idle wire.
//! * No argument, command text or secret enters the history, its line, or
//!   any history operation on the wire.
//!
//! The store's own bounds are tested in `src/history.rs`, its byte
//! accounting in `history_bytes_test.rs`, and detach, resume and restart at
//! the wire in `continuity_test.rs`.

use srui_process_explorer::history::{
    History, HistoryConfig, HostSeries, ProcessSeries, Recording, RecordingId, OFF_LINE,
};
use srui_process_explorer::lastseen::{Departure, Exit};
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView};
use srui_process_explorer::source::{
    BootId, CappedRecords, Completeness, CpuInterval, CpuUsage, CreationToken, DisplayName,
    EnumerationIssue, FakeProcessSource, HostId, IssueScope, Lineage, MemoryFigures, MissingReason,
    Observed, PidNamespaceId, ProcessKey, ProcessRecord, ProcessSnapshot, ProcessSource,
    SkippedRecords, SnapshotTime, SourceId, SystemCpu, SystemCpuInterval, SystemSample, ThreadScan,
    FIXTURE_SECRET_ARGUMENT, KIND_NOT_COLLECTED, OWNER_NOT_COLLECTED,
};
use srui_process_explorer::{install_inspector, INSPECTOR_COMMAND, INSPECTOR_HISTORY, MODEL};
use srui_sdk::metrics::{GapReason, Reading};
use srui_sdk::{ItemId, Operation, TypeRef, Value, TEXT};
use srui_sessiond::Session;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

const SOURCE: &str = "history-fixture";
const CLIENT: &[u8] = b"history-client-instance";
const EPOCH: u64 = 1_800_000_000;
const SECOND: u64 = 1000;
/// The part of the fixtures' secrets no history output may contain.
const SECRET: &str = "hunter2-SECRET";
const DISPLAY_SECRET: &str = "px090-display-SECRET";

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

fn measured() -> CpuUsage {
    CpuUsage::Measured(CpuInterval {
        ticks: 25,
        ticks_per_second: 100,
        elapsed: Duration::from_secs(1),
    })
}

/// A scanned run state (PX-092-G01): the `/proc/<pid>/stat` code `code`.
fn run_state(code: u8) -> Observed<srui_process_explorer::inspector::ProcessState> {
    Observed::Known(srui_process_explorer::inspector::ProcessState::from_code(code).unwrap())
}

fn record(pid: u32, token: &str, name: &str) -> ProcessRecord {
    ProcessRecord {
        state: run_state(b'S'),
        kind: KIND_NOT_COLLECTED,
        lineage: Lineage::new(if pid == 1 { 0 } else { 1 }, u64::from(pid)),
        owner: OWNER_NOT_COLLECTED,
        key: key(pid, token),
        display_name: DisplayName::from(name),
        resident: Observed::Known(u64::from(pid) << 12),
        cpu: measured(),
    }
}

/// A measured host: 30% busy, 3 GiB of 8 GiB used.
fn host() -> SystemSample {
    SystemSample {
        cpu: SystemCpu::Measured(SystemCpuInterval {
            busy: 300,
            total: 1000,
            cpus: Some(4),
        }),
        memory: Ok(MemoryFigures {
            total: 8 << 30,
            available: 5 << 30,
        }),
        ..SystemSample::not_provided()
    }
}

/// One scan: its records, completeness and system figures, and its sample
/// time in seconds after [`EPOCH`].
#[derive(Clone)]
struct Step {
    records: Vec<ProcessRecord>,
    completeness: Completeness,
    system: SystemSample,
    at: u64,
}

fn complete(at: u64, records: Vec<ProcessRecord>) -> Step {
    Step {
        records,
        completeness: Completeness::Complete,
        system: host(),
        at,
    }
}

/// A scan whose process list could not be read at all.
fn unreadable_root(at: u64) -> Step {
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
        at,
    }
}

/// Publishes `steps` in turn, then repeats the last.
struct Script {
    steps: Vec<Step>,
    next: usize,
}

impl ProcessSource for Script {
    fn status_text(&self) -> &str {
        "Read-only · History fixture"
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let step = self.steps[self.next.min(self.steps.len() - 1)].clone();
        self.next += 1;
        ProcessSnapshot {
            source: SourceId(SOURCE.into()),
            sampled_at: SnapshotTime(UNIX_EPOCH + Duration::from_secs(EPOCH + step.at)),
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

/// The recording every harness starts: monotonic 0 is 08:00:00 UTC.
fn recording(id: u32) -> Recording {
    Recording::new(
        RecordingId::new(id),
        UNIX_EPOCH + Duration::from_secs(EPOCH),
        Duration::ZERO,
    )
}

const HEADER: &str = "Process history: recording 0000a001 started 2027-01-15 08:00:00 UTC, kept up to 15 min; nothing is kept across restarts";

struct Harness {
    session: Session,
    view: ProcessView,
    source: Script,
    clock: Arc<FakeClock>,
}

impl Harness {
    /// A view over `steps` (the first is the start's), with the history on
    /// when `history` is.
    fn new(steps: Vec<Step>, history: bool) -> Self {
        let session = Session::mint();
        let mut source = Script { steps, next: 0 };
        let clock = Arc::new(FakeClock(Mutex::new(Duration::ZERO)));
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
        if history {
            view.enable_history_with(
                &session,
                History::new(HistoryConfig::default(), recording(0xa001)),
            )
            .unwrap();
        }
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

    fn refresh_at(&mut self, ms: u64) -> srui_process_explorer::refresh::Refreshed {
        self.at(ms);
        self.view.refresh(&self.session, &mut self.source).unwrap()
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

    fn select(&mut self, pid: u32) {
        let item = self.item(pid);
        self.view
            .select_item(&self.session, CLIENT, Some(item))
            .unwrap();
    }

    /// The history line as the store holds it, which the view must agree
    /// with: what committed is what it records.
    fn line(&self) -> String {
        let held = self.session.with_store(|store| {
            match store
                .get_node(INSPECTOR_HISTORY)
                .and_then(|node| node.get_property(TEXT))
            {
                Some(Value::String(text)) => text.clone(),
                other => panic!("the history line has no text: {other:?}"),
            }
        });
        assert_eq!(held, self.view.inspector_view().history);
        held
    }

    fn history(&self) -> &History {
        self.view.history().expect("the history is on")
    }

    fn series(&self, key: &ProcessKey, series: ProcessSeries) -> Vec<(u64, Reading)> {
        self.history()
            .get(key)
            .unwrap_or_else(|| panic!("a history of {key:?}"))
            .series(series)
            .readings()
    }
}

fn sample(value: f64) -> Reading {
    Reading::Sample(value)
}

fn gap(reason: GapReason) -> Reading {
    Reading::Gap(reason)
}

#[test]
fn the_history_is_off_unless_turned_on_and_each_view_is_a_new_recording() {
    let steps = vec![
        complete(0, vec![record(1, "i", "init"), record(300, "w", "worker")]),
        complete(1, vec![record(1, "i", "init"), record(300, "w", "worker")]),
    ];
    let mut off = Harness::new(steps.clone(), false);
    off.session.with_store(|store| {
        assert_eq!(
            store.get_node(INSPECTOR_HISTORY).unwrap().node_type,
            TypeRef::TEXT,
            "a status text: no control, no event, nothing to act on"
        );
    });
    assert_eq!(off.line(), OFF_LINE);
    off.select(300);
    off.refresh_at(SECOND);
    assert_eq!(off.line(), OFF_LINE);
    assert!(off.view.history().is_none());

    let mut first = Harness::new(steps.clone(), true);
    assert_eq!(
        first.line(),
        format!("{HEADER} · select a process to see what was recorded for it")
    );
    first.select(300);
    first.refresh_at(SECOND);
    assert_eq!(first.history().processes().len(), 1);
    // Another daemon: a new view under its own recording holds nothing of
    // the first one's, and says which recording it is.
    let mut second = Harness::new(steps, false);
    second
        .view
        .enable_history_with(
            &second.session,
            History::new(HistoryConfig::default(), recording(0xb002)),
        )
        .unwrap();
    assert!(second.history().processes().is_empty());
    assert!(second
        .line()
        .starts_with("Process history: recording 0000b002 started "));
    // `enable_history` mints a fresh identifier itself.
    let mut fresh = Harness::new(vec![complete(0, vec![record(1, "i", "init")])], false);
    fresh
        .view
        .enable_history(&fresh.session, HistoryConfig::default())
        .unwrap();
    let id = fresh.history().recording().id();
    assert!(fresh
        .line()
        .starts_with(&format!("Process history: recording {id} started ")));
    assert_ne!(id, RecordingId::new(0xa001));
}

#[test]
fn a_selected_process_is_recorded_from_its_first_sample_and_an_exit_leaves_it_read_only() {
    let worker = key(300, "w");
    let newcomer = key(300, "w2");
    let mut h = Harness::new(
        vec![
            complete(0, vec![record(1, "i", "init"), record(300, "w", "worker")]),
            complete(1, vec![record(1, "i", "init"), record(300, "w", "worker")]),
            complete(2, vec![record(1, "i", "init"), record(300, "w", "worker")]),
            // PID 300 now names a newer process: the worker exited.
            complete(3, vec![record(1, "i", "init"), record(300, "w2", "worker")]),
            complete(4, vec![record(1, "i", "init"), record(300, "w2", "worker")]),
            complete(5, vec![record(1, "i", "init"), record(300, "w2", "worker")]),
        ],
        true,
    );
    h.select(300);
    // Following the same process is one watch, not two histories.
    h.view.set_follow(&h.session, Some(true)).unwrap();
    assert_eq!(
        h.line(),
        format!("{HEADER} · PID 300 · worker: recording starts with the next sample")
    );
    h.refresh_at(SECOND);
    assert_eq!(
        h.line(),
        format!("{HEADER} · PID 300 · worker: recorded since 2027-01-15 08:00:01 UTC; no gaps")
    );
    h.refresh_at(2 * SECOND);
    assert_eq!(h.history().processes().len(), 1);
    let resident = sample(f64::from(300u32 << 12));
    assert_eq!(
        h.series(&worker, ProcessSeries::CpuShare),
        vec![(SECOND, sample(25.0)), (2 * SECOND, sample(25.0))]
    );
    assert_eq!(
        h.series(&worker, ProcessSeries::Resident),
        vec![(SECOND, resident), (2 * SECOND, resident)]
    );
    // The exit ends the history at the sample that established it.
    h.refresh_at(3 * SECOND);
    h.refresh_at(4 * SECOND);
    let entry = h.history().get(&worker).unwrap();
    assert_eq!(
        entry.ended(),
        Some((3 * SECOND, Departure::Exited(Exit::Replaced)))
    );
    assert_eq!(
        entry.series(ProcessSeries::CpuShare).readings(),
        vec![(SECOND, sample(25.0)), (2 * SECOND, sample(25.0))],
        "nothing after the exit, nothing of the newcomer's"
    );
    assert!(h.history().get(&newcomer).is_none(), "nobody watches it");
    assert_eq!(
        h.line(),
        format!(
            "{HEADER} · PID 300 · worker: recorded from 2027-01-15 08:00:01 UTC until a scan at 2027-01-15 08:00:03 UTC found it exited; no gaps; read-only: no action applies to it"
        )
    );
    // Selecting the newcomer under the same PID starts its own history and
    // drops the old one, which nothing watches any more.
    h.select(300);
    assert_eq!(
        h.line(),
        format!("{HEADER} · PID 300 · worker: recording starts with the next sample")
    );
    h.refresh_at(5 * SECOND);
    assert!(h.history().get(&worker).is_none());
    assert_eq!(
        h.series(&newcomer, ProcessSeries::CpuShare),
        vec![(5 * SECOND, sample(25.0))]
    );
    assert_eq!(h.history().get(&newcomer).unwrap().since_ms(), 5 * SECOND);
    assert_eq!(h.history().counters().dropped_unwatched, 1);
    // The host summary took every accepted sample since the recording began.
    assert_eq!(
        h.history().host(HostSeries::CpuBusy).unwrap().readings(),
        (1..=5)
            .map(|second| (second * SECOND, sample(30.0)))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        h.history().host(HostSeries::MemoryUsed).unwrap().last(),
        Some((5 * SECOND, sample((3u64 << 30) as f64)))
    );
}

#[test]
fn pauses_failures_missed_samples_and_unread_figures_are_gaps_never_zeros() {
    let worker = key(300, "w");
    let mut unread = record(300, "w", "worker");
    unread.cpu = CpuUsage::WarmingUp;
    unread.resident = Observed::Missing(MissingReason::Denied);
    let mut h = Harness::new(
        vec![
            complete(0, vec![record(300, "w", "worker")]),
            complete(1, vec![unread]),
            complete(2, vec![record(300, "w", "worker")]),
            unreadable_root(3),
            unreadable_root(4),
            complete(5, vec![record(300, "w", "worker")]),
            complete(61, vec![record(300, "w", "worker")]),
            complete(65, vec![record(300, "w", "worker")]),
        ],
        true,
    );
    h.select(300);
    for second in [1, 2, 3, 4, 5] {
        h.refresh_at(second * SECOND);
    }
    h.at(6 * SECOND);
    h.view.pause_view(&h.session).unwrap();
    // A sample that reaches a paused view is refused and records nothing.
    h.refresh_at(30 * SECOND);
    h.at(60 * SECOND);
    h.view.resume_view(&h.session).unwrap();
    h.refresh_at(61 * SECOND);
    // Four seconds after the last read at a one-second interval.
    h.refresh_at(65 * SECOND);
    assert_eq!(
        h.series(&worker, ProcessSeries::CpuShare),
        vec![
            (SECOND, gap(GapReason::WarmingUp)),
            (2 * SECOND, sample(25.0)),
            (3 * SECOND, gap(GapReason::CollectorError)),
            (5 * SECOND, sample(25.0)),
            (6 * SECOND, gap(GapReason::Paused)),
            (61 * SECOND, sample(25.0)),
            (64 * SECOND, gap(GapReason::Stale)),
            (65 * SECOND, sample(25.0)),
        ]
    );
    let resident = h.series(&worker, ProcessSeries::Resident);
    assert_eq!(resident[0], (SECOND, gap(GapReason::Denied)));
    assert!(
        resident
            .iter()
            .chain(&h.series(&worker, ProcessSeries::CpuShare))
            .all(|(_, reading)| *reading != sample(0.0)),
        "no unknown figure became a zero"
    );
    assert_eq!(
        h.history().host(HostSeries::CpuBusy).unwrap().readings()[1..4],
        [
            (2 * SECOND, sample(30.0)),
            (3 * SECOND, gap(GapReason::CollectorError)),
            (5 * SECOND, sample(30.0)),
        ]
    );
    assert_eq!(
        h.line(),
        format!(
            "{HEADER} · PID 300 · worker: recorded since 2027-01-15 08:00:01 UTC; gaps kept: warming up, permission denied, collector error, stale, paused"
        )
    );
}

#[test]
fn an_unchanging_host_stays_an_idle_wire_while_its_history_grows() {
    let same = || complete(0, vec![record(1, "i", "init"), record(300, "w", "worker")]);
    let mut h = Harness::new(vec![same(), same()], true);
    h.select(300);
    let first = h.refresh_at(SECOND);
    assert!(
        first.transactions > 0,
        "the line says the recording started"
    );
    let revision = h.session.current_revision();
    for second in 2..=20 {
        let refreshed = h.refresh_at(second * SECOND);
        assert_eq!(
            refreshed.transactions, 0,
            "sample {second} opened a transaction"
        );
    }
    assert_eq!(h.session.current_revision(), revision);
    assert_eq!(
        h.series(&key(300, "w"), ProcessSeries::CpuShare).len(),
        20,
        "every sample was recorded server-side"
    );
}

#[test]
fn no_argument_or_command_text_enters_the_history_or_its_wire_operations() {
    // The fake fixture as `srtop --fake-source` wires it: PID 4101's
    // arguments carry the secret and its detail read shows them.
    let session = Arc::new(Session::mint());
    let mut source = FakeProcessSource;
    let (view, _) = ProcessView::start(&session, &mut source).unwrap();
    let view: SharedView = Arc::new(Mutex::new(view));
    let idle = install_inspector(&session, &view, source.details()).unwrap();
    lock_view(&view)
        .enable_history_with(
            &session,
            History::new(HistoryConfig::default(), recording(0xa001)),
        )
        .unwrap();
    let item = session.with_store(|store| {
        store
            .get_model(MODEL)
            .unwrap()
            .items
            .values()
            .find(|item| matches!(&item.value, Value::List(cells) if cells[0] == Value::UnsignedInt(4101)))
            .map(|item| item.item_id)
            .unwrap()
    });
    lock_view(&view)
        .select_item(&session, CLIENT, Some(item))
        .unwrap();
    assert!(idle.wait_idle(Duration::from_secs(10)));
    for _ in 0..3 {
        lock_view(&view).refresh(&session, &mut source).unwrap();
        assert!(idle.wait_idle(Duration::from_secs(10)));
    }
    let command = lock_view(&view).inspector_view().command.clone();
    assert!(
        command.contains(FIXTURE_SECRET_ARGUMENT),
        "positive control: the secret is where it belongs"
    );
    {
        let view = lock_view(&view);
        let history = view.history().unwrap();
        assert_eq!(history.processes().len(), 1);
        assert!(!history.processes()[0]
            .series(ProcessSeries::CpuShare)
            .is_empty());
        assert!(!format!("{history:?}").contains(SECRET), "the store");
        assert!(!view.inspector_view().history.contains(SECRET), "the line");
    }
    // Every operation the session committed, but the command line's own
    // text, is free of the secret; every history operation is.
    let operations: Vec<Operation> = session
        .collect_replayed_transactions(0)
        .unwrap()
        .into_iter()
        .flat_map(|transaction| transaction.operations)
        .map(|op| Operation::try_from(op).unwrap())
        .collect();
    let mut history_ops = 0;
    for op in &operations {
        if let Operation::SetProperty { id, .. } = op {
            if *id == INSPECTOR_COMMAND {
                continue;
            }
            if *id == INSPECTOR_HISTORY {
                history_ops += 1;
            }
        }
        assert!(!format!("{op:?}").contains(SECRET), "a committed operation");
    }
    assert!(history_ops >= 2, "the line was published: {history_ops}");

    // A command text attached to the record's name (the filter's input)
    // never reaches the history either.
    let mut secretive = record(300, "w", "worker");
    secretive.display_name = DisplayName::from("worker")
        .with_command(format!("worker --token={DISPLAY_SECRET}").as_bytes());
    let steps = vec![
        complete(0, vec![secretive.clone()]),
        complete(1, vec![secretive]),
    ];
    let mut h = Harness::new(steps, true);
    h.select(300);
    h.refresh_at(SECOND);
    assert_eq!(h.history().processes()[0].subject(), "PID 300 · worker");
    assert!(!format!("{:?}", h.history()).contains(DISPLAY_SECRET));
    assert!(!h.line().contains(DISPLAY_SECRET));
}

/// The time is the recording's own: a scan whose wall clock jumps back does
/// not move any offset. And a history lasts only while its process is
/// watched.
#[test]
fn offsets_follow_the_monotonic_clock_not_the_scan_time() {
    let worker = key(300, "w");
    let mut h = Harness::new(
        vec![
            complete(10, vec![record(300, "w", "worker")]),
            complete(11, vec![record(300, "w", "worker")]),
            // The scan's wall clock went backwards.
            complete(0, vec![record(300, "w", "worker")]),
        ],
        true,
    );
    h.select(300);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    assert_eq!(
        h.series(&worker, ProcessSeries::CpuShare)
            .iter()
            .map(|(offset, _)| *offset)
            .collect::<Vec<_>>(),
        vec![SECOND, 2 * SECOND]
    );
    // Clearing the selection unwatches it: the next sample drops it.
    h.view.clear_selection(&h.session).unwrap();
    h.refresh_at(3 * SECOND);
    assert!(h.history().processes().is_empty());
}

/// The history adds a bounded, row-independent cost: at 10,000 synthetic
/// rows with churn (PX-010-G01's scale source) each sample still keeps one
/// item per series of the watched process, the store stays within its byte
/// budget, and a refresh stays inside PX-010-G01's 3-second step budget.
#[test]
fn the_history_stays_bounded_at_ten_thousand_rows() {
    use srui_process_explorer::history::MAX_HISTORY_BYTES;
    use srui_process_explorer::source::SyntheticProcessSource;
    use std::time::Instant;
    let session = Session::mint();
    let mut source = SyntheticProcessSource::new(10_000);
    let clock = Arc::new(FakeClock(Mutex::new(Duration::ZERO)));
    let (view, _) = ProcessView::start(&session, &mut source).unwrap();
    let mut view = view.with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
    view.enable_history_with(
        &session,
        History::new(HistoryConfig::default(), recording(0xa001)),
    )
    .unwrap();
    let item = session.with_store(|store| {
        let model = store.get_model(MODEL).unwrap();
        model.get_item_by_index(0).unwrap().item_id
    });
    view.select_item(&session, CLIENT, Some(item)).unwrap();
    let mut slowest = Duration::ZERO;
    for step in 1..=5u64 {
        *clock.0.lock().unwrap() = Duration::from_secs(step);
        let started = Instant::now();
        view.refresh(&session, &mut source).unwrap();
        slowest = slowest.max(started.elapsed());
    }
    let history = view.history().unwrap();
    assert!(history.bytes() <= MAX_HISTORY_BYTES);
    assert_eq!(history.host(HostSeries::CpuBusy).unwrap().len(), 5);
    if let Some(entry) = history.processes().first() {
        // The selected synthetic process may churn away: never more than
        // one item per sample per series.
        assert!(entry.series(ProcessSeries::CpuShare).len() <= 5);
    }
    assert!(
        slowest < Duration::from_secs(3),
        "a refresh took {slowest:?}"
    );
    println!(
        "PX-090 at 10,000 rows: slowest refresh {slowest:?}, history {} bytes, {} process histories",
        history.bytes(),
        history.processes().len()
    );
}

/// Age is time, not samples: what grew older than the window while the view
/// was paused is gone as soon as it resumes, before any new sample; the pause
/// itself, which lasts into the window, stays.
#[test]
fn what_aged_out_while_paused_is_gone_at_resume() {
    let worker = key(300, "w");
    let mut h = Harness::new(
        vec![
            complete(0, vec![record(300, "w", "worker")]),
            complete(1, vec![record(300, "w", "worker")]),
        ],
        false,
    );
    h.view
        .enable_history_with(
            &h.session,
            History::new(
                HistoryConfig::new(Duration::from_secs(60)).unwrap(),
                recording(0xa001),
            ),
        )
        .unwrap();
    h.select(300);
    h.refresh_at(SECOND);
    h.refresh_at(2 * SECOND);
    h.at(3 * SECOND);
    h.view.pause_view(&h.session).unwrap();
    assert_eq!(h.series(&worker, ProcessSeries::CpuShare).len(), 3);
    h.at(200 * SECOND);
    h.view.resume_view(&h.session).unwrap();
    // Every sample aged out; the pause, still the ongoing state, is kept at
    // the window's edge (140 s), marked as begun before the window.
    let paused = vec![(140 * SECOND, gap(GapReason::Paused))];
    assert_eq!(h.series(&worker, ProcessSeries::CpuShare), paused);
    assert_eq!(
        h.history().host(HostSeries::CpuBusy).unwrap().readings(),
        paused
    );
    assert!(
        h.line().ends_with(
            "gaps kept: paused (the oldest began before the window); samples older than 1 min or past 900 per series evicted"
        ),
        "the line says samples aged out: {}",
        h.line()
    );
}

/// The followed process is watched on its own: in the tree, a collapse that
/// hides the selected row clears the inspector but keeps follow (PX-018), and
/// the followed process goes on being recorded, which the line says.
#[test]
fn the_followed_process_is_recorded_when_nothing_is_selected() {
    use srui_process_explorer::{TREE, TREE_MODEL};
    let worker = key(300, "w");
    let steps = vec![
        complete(0, vec![record(1, "i", "init"), record(300, "w", "worker")]),
        complete(1, vec![record(1, "i", "init"), record(300, "w", "worker")]),
    ];
    let mut h = Harness::new(steps, true);
    h.view.set_view(&h.session, Some(true)).unwrap();
    let tree_item = |h: &Harness, pid: u32| {
        h.session.with_store(|store| {
            store
                .get_model(TREE_MODEL)
                .unwrap()
                .items
                .values()
                .find(|item| {
                    matches!(&item.value, Value::List(cells)
                        if cells[0] == Value::UnsignedInt(u64::from(pid)))
                })
                .map(|item| item.item_id)
                .unwrap()
        })
    };
    let (init, item) = (tree_item(&h, 1), tree_item(&h, 300));
    h.view
        .select_item_in(
            &h.session,
            CLIENT,
            h.session.current_revision(),
            TREE,
            Some(item),
        )
        .unwrap();
    h.view.set_follow(&h.session, Some(true)).unwrap();
    h.view
        .expansion_changed(&h.session, CLIENT, TREE, init, false)
        .unwrap();
    assert!(
        h.view.inspector().selected().is_none(),
        "the inspector cleared"
    );
    h.refresh_at(SECOND);
    assert_eq!(
        h.series(&worker, ProcessSeries::CpuShare),
        vec![(SECOND, sample(25.0))]
    );
    assert_eq!(
        h.line(),
        format!("{HEADER} · select a process to see what was recorded for it; 1 other watched process is being recorded")
    );
}

/// Verification round 1, F1, at the view: a collector error lasting three
/// windows never publishes "no gaps", never empties the selected process's
/// series or the host summary, and the line settles instead of changing every
/// window.
#[test]
fn a_collector_outage_longer_than_the_window_never_reads_no_gaps() {
    let worker = key(300, "w");
    let mut steps = vec![
        complete(0, vec![record(300, "w", "worker")]),
        complete(1, vec![record(300, "w", "worker")]),
    ];
    steps.extend((2..=200).map(unreadable_root));
    let mut h = Harness::new(steps, false);
    h.view
        .enable_history_with(
            &h.session,
            History::new(
                HistoryConfig::new(Duration::from_secs(60)).unwrap(),
                recording(0xa001),
            ),
        )
        .unwrap();
    h.select(300);
    let mut changes = Vec::new();
    let mut last = String::new();
    for second in 1..=200u64 {
        h.refresh_at(second * SECOND);
        let line = h.line();
        assert!(
            second == 1 || !line.contains("no gaps"),
            "{second} s: {line}"
        );
        assert!(!h.series(&worker, ProcessSeries::CpuShare).is_empty());
        assert!(!h.history().host(HostSeries::CpuBusy).unwrap().is_empty());
        if line != last {
            changes.push(second);
            last = line;
        }
    }
    assert!(
        changes.iter().all(|second| *second <= 66),
        "the line changed at {changes:?}"
    );
    assert_eq!(
        h.series(&worker, ProcessSeries::CpuShare),
        vec![(140 * SECOND, gap(GapReason::CollectorError))]
    );
    assert!(
        last.ends_with("gaps kept: collector error (the oldest began before the window); samples older than 1 min or past 900 per series evicted"),
        "{last}"
    );
}
