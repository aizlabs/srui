//! PX-073-G20 acceptance in process: recording the processes the user chose,
//! in the dashboard's window (window-chrome.md §12; dashboard.md §§6.5, 7), on
//! a scripted host under a fake clock. Every command goes the way a client's
//! does: an event of a control, admitted by the session.

use srui_process_explorer::actions::{ActionGate, ActionMode, DryRunExecutor, ProcessActions};
use srui_process_explorer::chrome::{CM_TABLE, CM_TREE, MENU_PROCESS, TERMINATE_ITEMS};
use srui_process_explorer::dashboard::{DRILL_GRAPH, FIRST_MODEL, MODELS_PER_GRAPH};
use srui_process_explorer::history::{
    History, HistoryConfig, ProcessSeries, Recording, RecordingId, MAX_RECORDINGS,
};
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::recorded::{self, *};
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView, REMOVE_GUARD};
use srui_process_explorer::saved_views::{SavedViews, SharedSavedViews};
use srui_process_explorer::settings_file::SettingsStore;
use srui_process_explorer::source::*;
use srui_process_explorer::window::{self, Page};
use srui_process_explorer::*;
use srui_sdk::metrics::{GapReason, Reading};
use srui_sdk::{
    EnumToken, ItemId, ModelId, NodeId, PropertyRef, TypeRef, Value, Visibility, ACTIVATE, TEXT,
    VALUE_CHANGED,
};
use srui_semantic_tree::{EditSeq, Event as DomainEvent};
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

/// The processes running now: PID, creation token, name.
#[derive(Default)]
struct Host {
    running: BTreeMap<u32, (String, String)>,
    scans: u64,
    unreadable: bool,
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

    fn snapshot(&mut self) -> ProcessSnapshot {
        let scan = self.scans;
        self.scans += 1;
        let records = if self.unreadable {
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
                    resident: Observed::Known(u64::from(*pid) << 12),
                    cpu: CpuUsage::Measured(CpuInterval {
                        ticks: (u64::from(*pid) + scan) % 60,
                        ticks_per_second: 100,
                        elapsed: Duration::from_secs(1),
                    }),
                })
                .collect()
        };
        ProcessSnapshot {
            source: SourceId(SOURCE.into()),
            sampled_at: SnapshotTime(UNIX_EPOCH + Duration::from_secs(EPOCH + scan)),
            records,
            vanished: 0,
            threads: ThreadScan::NotProvided,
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
    seq: BTreeMap<Vec<u8>, u64>,
    at: u64,
}

impl Explorer {
    /// The window with the processes 1 (init) and 300 to 305 (`worker-300` …)
    /// and a history window of `seconds`.
    fn with_window(seconds: u64) -> Self {
        let session = Arc::new(Session::mint());
        let mut host = Host::default();
        host.start(1, "i", "init");
        for pid in 300..306 {
            host.start(pid, "first", &format!("worker-{pid}"));
        }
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
        self.event(
            ALICE,
            observed,
            collection,
            TypeRef::EVENT_SELECTION_CHANGED,
            vec![(PropertyRef::VALUE, Value::ItemId(item))],
        )
        .expect("admitted");
    }

    fn select(&mut self, pid: u32) {
        let item = self.row(MODEL, pid).expect("the process is listed").0;
        self.select_in(TABLE, item);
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

    /// The Recorded page's list as it is shown: of each entry its place, name,
    /// state, figures (empty: not shown) and the one button it has.
    fn entries(&self) -> Vec<(usize, String, String, String, &'static str)> {
        self.children(RECORDED_ENTRIES)
            .into_iter()
            .filter(|row| self.visible(*row))
            .map(|row| {
                let slot = (0..MAX_RECORDINGS)
                    .find(|slot| recorded::entry(*slot).row == row)
                    .expect("an entry");
                let ids = recorded::entry(slot);
                let button = match (self.visible(ids.stop), self.visible(ids.remove)) {
                    (true, false) => "Stop",
                    (false, true) => "Remove",
                    both => panic!("{both:?}"),
                };
                (
                    slot,
                    self.text(ids.name),
                    self.text(ids.state),
                    if self.visible(ids.figures) {
                        self.text(ids.figures)
                    } else {
                        String::new()
                    },
                    button,
                )
            })
            .collect()
    }

    /// The lines of the graph in `slot` of the dashboard's: each one's label
    /// and items.
    fn lines(&self, slot: u64) -> Vec<(String, Vec<(u64, Reading)>)> {
        use srui_sdk::metrics::props;
        let first = FIRST_MODEL + slot * MODELS_PER_GRAPH;
        self.session.with_store(|store| {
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
        })
    }

    /// The Recorded page's CPU lines.
    fn recorded(&self) -> Vec<(String, Vec<(u64, Reading)>)> {
        let cpu = self.lines(8);
        let resident = self.lines(9);
        assert_eq!(cpu.len(), resident.len(), "one line per recording in each");
        for ((cpu, a), (resident, b)) in cpu.iter().zip(&resident) {
            assert_eq!(cpu, resident);
            assert_eq!(
                a.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
                b.iter().map(|(at, _)| *at).collect::<Vec<_>>(),
                "{cpu}: on one time axis"
            );
        }
        cpu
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
    assert!(!e.visible(RECORDED_SPLIT) && e.recorded().is_empty());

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
    assert!(!e.visible(RECORDED_EMPTY) && e.visible(RECORDED_SPLIT));
    assert_eq!(
        e.entries(),
        [(
            0,
            "worker-300".to_string(),
            "PID 300 · running".to_string(),
            "5.0% · 1.2 MiB".to_string(),
            "Stop"
        )]
    );
    // The mark column is named while something is in it, like the tag column,
    // and is a word beside its symbol.
    let headings = |e: &Explorer, node| match e.property(node, PropertyRef::COLUMNS) {
        Some(Value::List(headings)) => headings,
        other => panic!("{other:?}"),
    };
    assert_eq!(headings(&e, TABLE)[1], Value::from(MARK_HEADING));
    assert!(MARK_CELL.chars().any(char::is_alphabetic));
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
    assert_eq!(headings(&e, TREE)[1], Value::from(MARK_HEADING));
    // Stopped, from the Process menu: the heading and the mark go together.
    e.click(MP_RECORD);
    assert!(e.marked(TREE_MODEL).is_empty());
    assert_eq!(headings(&e, TREE)[1], Value::from(""));
    assert_eq!(headings(&e, TABLE)[1], Value::from(""));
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
    let observed = e.session.current_revision();
    let seq = e.seq.entry(ALICE.to_vec()).or_default();
    *seq += 1;
    let edit = DomainEvent::text_edit(
        *seq,
        "px073g20-filter".to_string(),
        observed,
        FILTER_INPUT.get(),
        "worker-30[1]",
        EditSeq::new(1).unwrap(),
    )
    .with_client_instance_id(ALICE.to_vec())
    .to_wire();
    e.session.process_event(&edit).unwrap();
    e.scan(4);
    assert!(e.row(MODEL, 300).is_none(), "filtered out");
    e.click(srui_process_explorer::OWNER_MINE);
    e.scans(5..=8);
    assert_eq!(sampled(&e.recorded()[0].1), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(e.entries()[0].2, "PID 300 · running");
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
            "PID 300 · stopped 14:00:03 UTC".to_string(),
            String::new(),
            "Remove"
        )]
    );
    e.scans(4..=6);
    let stopped = e.recorded()[0].1.clone();
    assert_eq!(sampled(&stopped), [1, 2, 3]);
    // Its line ends in a gap: nothing was read from there on.
    assert_eq!(
        stopped.last(),
        Some(&(3_001, Reading::Gap(GapReason::Paused)))
    );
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
            "PID 300 · ended 14:00:04 UTC".to_string(),
            String::new(),
            "Remove"
        )]
    );
    let ended = e.recorded()[0].1.clone();
    assert_eq!(sampled(&ended), [1, 2, 3], "nothing of the newcomer");
    assert_eq!(ended.last(), Some(&(4_000, Reading::Gap(GapReason::Stale))));
    assert!(e.marked(MODEL).is_empty(), "the newcomer has no dot");
    // The ended one is still the selection: only a running process can be
    // recorded, and the control says so.
    assert!(!e.enabled(RECORD_BUTTON) && e.refused(RECORD_BUTTON));
    assert_eq!(e.help(RECORD_BUTTON), PROCESS_ENDED);
    assert_eq!(
        e.text(window::HISTORY_CAPTION),
        "Recorded until 14:00:04 UTC, when the process ended."
    );
    // The newcomer is recorded when the user starts it, in its own entry,
    // and the two lines are told apart.
    e.record(300);
    e.scan(7);
    assert_eq!(e.marked(MODEL), [300]);
    let lines = e.recorded();
    assert_eq!(lines.len(), 2);
    assert_ne!(lines[0].0, lines[1].0);
    assert!(lines
        .iter()
        .all(|(label, _)| label.starts_with("worker-300 ")));
    assert_eq!(sampled(&lines[0].1), [1, 2, 3]);
    assert_eq!(sampled(&lines[1].1), [7]);
    assert_eq!(e.label(window::PAGE_RECORDED), "Recorded 2");
}

/// Rule 6: at most four, stopped and ended ones included; the fifth is refused
/// with the reason and what to do, and nothing is dropped to make room.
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
    assert_eq!(e.label(window::PAGE_RECORDED), "Recorded 4");
    for control in RECORD_CONTROLS {
        assert_eq!(e.label(control), "Start Recording");
        assert!(!e.enabled(control) && e.refused(control), "{control:?}");
        let help = e.help(control);
        assert!(help.contains("4 recordings are held"), "{help}");
        assert!(help.contains("remove one"), "{help}");
    }
    let caption = e.text(window::HISTORY_CAPTION);
    assert!(
        caption.starts_with("Live: not recorded.") && caption.contains("remove one"),
        "{caption}"
    );
    assert!(caption.chars().count() <= window::MAX_VISIBLE_TEXT_CHARS);
    // Asked past the control: still refused.
    let revision = e.session.current_revision();
    assert!(!lock_view(&e.view)
        .request_recording(&e.session, revision)
        .unwrap());
    assert_eq!(held(&e), four);
    // Three minutes on nothing has gone either.
    e.scans(5..=180);
    assert_eq!(held(&e), four);
    // One removed: there is room, and the others keep their order.
    e.click(recorded::entry(1).remove);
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
        "the lines are in the list's order"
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
    // Two minutes later, still paused: no sample has dropped 300, whose end is
    // past the window by now; asked directly, its place is found free.
    e.set_clock(123 * SECOND);
    let revision = e.session.current_revision();
    assert!(lock_view(&e.view)
        .request_recording(&e.session, revision)
        .unwrap());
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
    e.click(recorded::entry(0).stop);
    e.click(recorded::entry(0).remove);
    assert_eq!(e.entries().len(), 2, "the recording is still there");
    let guard = u64::try_from(REMOVE_GUARD.as_millis()).unwrap();
    let stopped = e.at;
    e.set_clock(stopped + guard - 1);
    e.click(recorded::entry(0).remove);
    assert_eq!(e.entries().len(), 2);
    e.set_clock(stopped + guard);
    e.click(recorded::entry(0).remove);
    assert_eq!(e.entries().len(), 1);
    // Likewise where a process ended under the pointer.
    e.host.end(301);
    e.scan(3);
    e.click(recorded::entry(1).remove);
    assert_eq!(e.entries().len(), 1);
    e.set_clock(4 * SECOND);
    e.click(recorded::entry(1).remove);
    assert!(e.entries().is_empty());
    assert!(e.visible(RECORDED_EMPTY));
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
    // The same offer for another process is the same label: applied.
    let before = e.session.current_revision();
    e.select(302);
    e.event(ALICE, before, CT_RECORD, ACTIVATE, Vec::new())
        .expect("admitted");
    assert_eq!(e.marked(MODEL), [300, 302]);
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
    e.click(recorded::entry(0).stop);
    offered(&e);
    e.scan(3);
    e.click(recorded::entry(0).remove);
    offered(&e);
    // The prepared request is the user's until they answer it: a recording
    // does not withdraw it.
    e.click(ACTION_PREPARE);
    assert!(e.enabled(ACTION_CANCEL), "{}", e.text(ACTIONS_STATUS));
    e.click(RECORD_BUTTON);
    assert!(e.enabled(ACTION_CANCEL));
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

/// A client without the metrics profile reads the same in the two graphs'
/// fallback tables: a row per kept sample naming its line, its time and its
/// value or gap; and the graphs' own sentences name every line.
#[test]
fn the_page_says_the_same_in_tables_and_sentences() {
    let mut e = Explorer::start();
    e.record(300);
    e.record(301);
    e.scans(1..=3);
    e.click(recorded::entry(0).stop);
    e.scan(4);
    for (slot, graph, fallback, words) in [
        (
            8,
            RECORDED_CPU_GRAPH,
            RECORDED_CPU_FALLBACK,
            "CPU, % of one CPU: worker-300 stopped 14:00:03 UTC, worker-301 ",
        ),
        (
            9,
            RECORDED_RESIDENT_GRAPH,
            RECORDED_RESIDENT_FALLBACK,
            "Resident memory: worker-300 stopped 14:00:03 UTC, worker-301 1.2 MiB",
        ),
    ] {
        let model = match e.property(fallback, PropertyRef::MODEL_REF) {
            Some(Value::UnsignedInt(model)) => ModelId::new(model),
            other => panic!("{other:?}"),
        };
        let rows: Vec<Vec<String>> = e.session.with_store(|store| {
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
        });
        let lines = e.lines(slot);
        let items: usize = lines.iter().map(|(_, items)| items.len()).sum();
        assert_eq!(rows.len(), items, "{graph:?}");
        assert!(rows
            .iter()
            .any(|row| row[0] == "worker-300" && row[1] == "14:00:02"));
        assert!(rows
            .iter()
            .any(|row| row[0] == "worker-300" && row[2].starts_with("paused")));
        assert!(rows
            .iter()
            .any(|row| row[0] == "worker-301" && row[1] == "14:00:04"));
        let summary = e.string(graph, PropertyRef::VALUE_DESCRIPTION);
        assert!(summary.starts_with(words), "{summary}");
        assert!(e.label(fallback).ends_with("times in UTC"));
    }
}

/// Every name and every state keeps its line: a name is cut, never the PID,
/// the state or its time, and two processes never share a line's name.
#[test]
fn long_and_equal_names_keep_every_recording_apart() {
    let mut e = Explorer::start();
    let long = "a-very-long-process-name-that-goes-on-and-on";
    for (pid, name) in [(401, long), (402, long), (403, "sleep"), (404, "sleep")] {
        e.host.start(pid, "first", name);
    }
    e.scan(1);
    for pid in 401..405 {
        e.record(pid);
    }
    e.scan(2);
    let labels: Vec<String> = e.recorded().into_iter().map(|(label, _)| label).collect();
    let mut cells: Vec<String> = labels
        .iter()
        .map(|label| srui_sdk::metrics::series_cell(label))
        .collect();
    cells.sort();
    cells.dedup();
    assert_eq!(cells.len(), 4, "{labels:?}");
    assert!(labels.iter().all(|label| label.len() <= 32), "{labels:?}");
    assert_eq!(labels[2], "sleep 403");
    assert_eq!(labels[3], "sleep 404");
    // One of the two is renamed: both are called by their names alone again.
    e.host.start(404, "first", "cat");
    e.scan(3);
    let labels: Vec<String> = e.recorded().into_iter().map(|(label, _)| label).collect();
    assert_eq!(labels[2..], ["sleep", "cat"]);
    assert_eq!(e.entries()[3].1, "cat", "called what it is called now");
    for (_, name, state, ..) in e.entries() {
        assert!(name.chars().count() <= window::MAX_VISIBLE_TEXT_CHARS);
        assert!(state.starts_with("PID 40") && state.ends_with(" · running"));
    }
    // The series is the history's own.
    let key = Host::key(403, "first");
    let view = lock_view(&e.view);
    let held = view.history().unwrap().recorded(&key).unwrap();
    assert_eq!(held.history().series(ProcessSeries::CpuShare).len(), 1 + 1);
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
    assert!(!lock_view(&e.view).remove_recording(&e.session, 0).unwrap());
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
