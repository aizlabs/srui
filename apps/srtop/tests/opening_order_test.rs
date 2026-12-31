//! PX-073-G17 acceptance in process: the dashboard's window opens with the
//! busiest process first (D1 §§6.2, 8, 22), and what that order costs on the
//! wire.
//!
//! * The first publication is sorted by CPU, descending, with and without a
//!   settings file; until a scan has measured a share the rows are in PID
//!   order, and equal shares always are.
//! * A stored view keeps its order, a `Default` saved by an earlier srtop
//!   among them; the shell without the window opens as it always did.
//! * Reordering costs a few bytes for each row that moves, keeps every row's
//!   item, and never a selection.

use srui_process_explorer::catalogue::ProcessField;
use srui_process_explorer::hostfixture::HostFixtureSource;
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView};
use srui_process_explorer::saved_views::SavedViews;
use srui_process_explorer::settings::{SavedView, Settings, ViewName};
use srui_process_explorer::settings_file::SettingsStore;
use srui_process_explorer::sort::SortOrder;
use srui_process_explorer::source::*;
use srui_process_explorer::{
    install_dashboard, install_saved_views, install_sort_handlers, INSPECTOR_STATUS, MODEL,
    SORT_CPU, SORT_PID, TABLE,
};
use srui_sdk::{ItemId, Operation, PropertyRef, Value};
use srui_semantic_tree::SemanticStore;
use srui_sessiond::Session;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PROCESSES: u32 = 400;
/// Every twentieth process is busy.
const BUSY_EVERY: u32 = 20;

fn pid_of(index: u32) -> u32 {
    1_000 + index * 7
}

fn is_busy(pid: u64) -> bool {
    (pid - 1_000) / 7 % u64::from(BUSY_EVERY) == 7
}

/// A host of 400 processes listed with the highest PID first, 20 of them busy
/// with shares dealt anew at every scan; the rest are idle. The first
/// `warming` scans have measured no share yet.
struct Busy {
    host: HostFixtureSource,
    scan: u64,
    warming: u64,
}

impl Busy {
    fn new(warming: u64) -> Self {
        Self {
            host: HostFixtureSource::default(),
            scan: 0,
            warming,
        }
    }
}

/// The CPU ticks of the process `pid` in one second at `scan`, of 1000.
fn ticks_of(pid: u64, scan: u64) -> u64 {
    if !is_busy(pid) {
        return 0;
    }
    let busy = (pid - 1_000) / 7 / u64::from(BUSY_EVERY);
    10 + (busy * 7_919 + scan * 104_729 + busy * scan * 31) % 97 * 9
}

impl ProcessSource for Busy {
    fn status_text(&self) -> &str {
        self.host.status_text()
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let mut snapshot = self.host.snapshot();
        self.scan += 1;
        let template = snapshot.records[0].clone();
        snapshot.records = (0..PROCESSES)
            .rev()
            .map(|index| {
                let pid = pid_of(index);
                let mut record = template.clone();
                record.key.pid = Observed::Known(pid);
                record.key.creation = CreationToken::Opaque(format!("busy-{pid}"));
                record.display_name = DisplayName::from(format!("process-{index:03}").as_str());
                record.resident = Observed::Known(u64::from(index + 1) << 20);
                let ticks = ticks_of(u64::from(pid), self.scan);
                record.cpu = if self.scan <= self.warming {
                    CpuUsage::WarmingUp
                } else {
                    CpuUsage::Measured(CpuInterval {
                        ticks,
                        ticks_per_second: 1_000,
                        elapsed: Duration::from_secs(1),
                    })
                };
                record
            })
            .collect();
        snapshot
    }
}

/// srtop as `main` starts it, up to the saved views.
struct Explorer {
    session: Arc<Session>,
    view: SharedView,
}

impl Explorer {
    fn start(source: &mut impl ProcessSource, window: bool, settings: Option<PathBuf>) -> Self {
        let session = Arc::new(Session::mint());
        let (view, snapshot) = ProcessView::start(&session, source).unwrap();
        let view: SharedView = Arc::new(Mutex::new(view));
        if window {
            install_dashboard(&session, &view).unwrap();
        }
        install_sort_handlers(&session, &view);
        if let Some(path) = settings {
            let saved = SavedViews::open(store(path, window), &snapshot.source.0);
            install_saved_views(&session, &view, &Arc::new(Mutex::new(saved))).unwrap();
        }
        Self { session, view }
    }

    fn refresh(&self, source: &mut impl ProcessSource) -> usize {
        lock_view(&self.view)
            .refresh(&self.session, source)
            .unwrap()
            .moved
    }

    /// The table's rows, top first: each PID and its item.
    fn rows(&self) -> Vec<(u64, ItemId)> {
        self.session.with_store(|store| {
            let model = store.get_model(MODEL).unwrap();
            (0..model.item_count())
                .map(|index| {
                    let item = model.get_item_by_index(index).unwrap();
                    match &item.value {
                        Value::List(cells) => match cells[0] {
                            Value::UnsignedInt(pid) => (pid, item.item_id),
                            ref other => panic!("{other:?}"),
                        },
                        other => panic!("{other:?}"),
                    }
                })
                .collect()
        })
    }

    fn pids(&self) -> Vec<u64> {
        self.rows().into_iter().map(|(pid, _)| pid).collect()
    }

    fn label(&self, node: srui_sdk::NodeId) -> String {
        self.session.with_store(|store| {
            store
                .get_node(node)
                .unwrap()
                .get_property(PropertyRef::LABEL)
                .and_then(Value::as_string)
                .unwrap()
                .to_string()
        })
    }

    fn headings(&self) -> Vec<String> {
        self.session.with_store(|store| {
            match store
                .get_node(TABLE)
                .unwrap()
                .get_property(PropertyRef::COLUMNS)
            {
                Some(Value::List(columns)) => columns
                    .iter()
                    .map(|column| column.as_string().unwrap_or_default().to_string())
                    .collect(),
                other => panic!("{other:?}"),
            }
        })
    }

    fn sort(&self) -> Option<SortOrder> {
        lock_view(&self.view).sort()
    }
}

fn store(path: PathBuf, window: bool) -> SettingsStore {
    let store = SettingsStore::new(path);
    if window {
        store.opening(SortOrder::BUSIEST_FIRST)
    } else {
        store
    }
}

/// A private directory, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("px073g17-{name}-{}-{nanos}", std::process::id()));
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

fn ascending(pids: &[u64]) -> bool {
    pids.windows(2).all(|two| two[0] < two[1])
}

/// Before a scan has measured a share the rows are in PID order under the
/// heading that says what they will be sorted by; the first shares put the
/// busy ones first, under the same items, and the selection stays on its
/// process. The idle rows are in PID order, and stay there.
#[test]
fn the_window_opens_by_cpu_and_takes_that_order_with_the_first_shares() {
    let dir = TempDir::new("opens");
    for settings in [None, Some(dir.settings())] {
        let mut source = Busy::new(2);
        let e = Explorer::start(&mut source, true, settings);
        assert_eq!(e.sort(), Some(SortOrder::BUSIEST_FIRST));
        assert_eq!(e.headings()[3], "CPU ↓");
        assert_eq!(e.label(SORT_CPU), "Sort by CPU ↓");
        assert_eq!(e.label(SORT_PID), "Sort by PID");
        assert!(ascending(&e.pids()), "nothing is measured yet");
        // Selected while every row warms up: an idle process.
        let rows = e.rows();
        let (pid, item) = rows[200];
        assert!(!is_busy(pid));
        lock_view(&e.view)
            .select_item(&e.session, b"a-user", Some(item))
            .unwrap();
        assert_eq!(e.refresh(&mut source), 0, "the second scan measures none");
        assert!(e.refresh(&mut source) > 0);
        let pids = e.pids();
        assert!(pids[..20].iter().all(|pid| is_busy(*pid)), "{pids:?}");
        assert!(ascending(&pids[20..]), "{pids:?}");
        let mut by_share = pids.clone();
        by_share.sort_by_key(|pid| (std::cmp::Reverse(ticks_of(*pid, source.scan)), *pid));
        assert_eq!(pids, by_share, "the busiest of the busy first");
        let before: BTreeSet<_> = rows.into_iter().collect();
        assert_eq!(e.rows().into_iter().collect::<BTreeSet<_>>(), before);
        assert_eq!(lock_view(&e.view).inspector().selected(), Some(item));
        let status = e.session.with_store(|store| {
            let node = store.get_node(INSPECTOR_STATUS).unwrap();
            node.get_property(PropertyRef::TEXT).cloned()
        });
        assert!(matches!(
            status,
            Some(Value::String(text)) if text.contains(&format!("PID {pid} "))
        ));
    }
}

/// A pause keeps the order as it keeps the rows; the next sample after the
/// resume takes it up again.
#[test]
fn a_pause_keeps_the_order() {
    let mut source = Busy::new(0);
    let e = Explorer::start(&mut source, true, None);
    e.refresh(&mut source);
    let pids = e.pids();
    lock_view(&e.view).pause_view(&e.session).unwrap();
    for _ in 0..3 {
        assert_eq!(e.refresh(&mut source), 0);
    }
    assert_eq!(e.pids(), pids);
    lock_view(&e.view).resume_view(&e.session).unwrap();
    assert!(e.refresh(&mut source) > 0);
    assert_ne!(e.pids(), pids);
}

/// Without the window srtop opens as it always did: in its source's order,
/// and with a settings file in the built-in view's, PID ascending.
#[test]
fn the_shell_opens_as_it_did() {
    let mut source = Busy::new(0);
    let e = Explorer::start(&mut source, false, None);
    assert_eq!(e.sort(), None);
    assert!(e.pids().windows(2).all(|two| two[0] > two[1]));
    let dir = TempDir::new("shell");
    let e = Explorer::start(&mut source, false, Some(dir.settings()));
    assert_eq!(e.sort(), Some(SortOrder::BY_PID));
    assert!(ascending(&e.pids()));
}

/// A settings file's views are the user's, their orders with them: a
/// `Default` an earlier srtop stored lists by PID until the user restores the
/// default views, which is offered.
#[test]
fn a_stored_view_keeps_its_order_and_restoring_the_defaults_gives_the_new_one() {
    let dir = TempDir::new("stored");
    let mut source = Busy::new(0);
    let source_name = source.snapshot().source.0;
    // What an earlier srtop wrote once a second view was saved.
    let mut settings = Settings::defaults(&source_name);
    settings.views.push(SavedView {
        name: ViewName::parse("By memory").unwrap(),
        sort: Some(SortOrder::resolve(None, ProcessField::Resident)),
        ..SavedView::default_view()
    });
    store(dir.settings(), false).save(&settings).unwrap();
    let e = Explorer::start(&mut source, true, Some(dir.settings()));
    assert_eq!(e.sort(), Some(SortOrder::BY_PID));
    assert_eq!(e.headings()[0], "PID ↑");
    let mut saved = SavedViews::open(store(dir.settings(), true), &source_name);
    assert_eq!(saved.settings(), &settings, "nothing was rewritten");
    let mut view = lock_view(&e.view);
    saved.apply_slot(&e.session, &mut view, 1).unwrap();
    assert_eq!(view.sort().unwrap().field, ProcessField::Resident);
    saved.restore_defaults(&e.session, &mut view).unwrap();
    assert_eq!(view.sort(), Some(SortOrder::BUSIEST_FIRST));
    assert_eq!(
        saved.settings().views,
        [SavedView::built_in(SortOrder::BUSIEST_FIRST)]
    );
}

/// What one sample puts on the wire for the process table.
#[derive(Debug, Clone, Copy)]
struct Cost {
    bytes: f64,
    operations: f64,
    moved: f64,
}

/// `samples` steady samples of `source` in `order`, each applied to a client
/// replica, with the bytes and operations of the process table's model.
fn cost(name: &str, source: &mut impl ProcessSource, order: SortOrder) -> Cost {
    const SAMPLES: usize = 60;
    let e = Explorer::start(source, true, None);
    lock_view(&e.view).set_sort(&e.session, order).unwrap();
    for _ in 0..3 {
        e.refresh(source);
    }
    let revision = e.session.current_revision();
    let moved: usize = (0..SAMPLES).map(|_| e.refresh(source)).sum();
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
    let empty = framed(Vec::new());
    let (mut bytes, mut operations) = (0, 0);
    let (mut widest, mut most) = (0, 0);
    let limits = SemanticStore::new().limits().clone();
    for transaction in e.session.collect_replayed_transactions(revision).unwrap() {
        let table: Vec<_> = transaction
            .operations
            .iter()
            .filter(|op| {
                matches!(
                    Operation::try_from((*op).clone()).unwrap(),
                    Operation::ModelInsert { id, .. }
                        | Operation::ModelDelete { id, .. }
                        | Operation::ModelUpdate { id, .. }
                        | Operation::ModelResetRange { id, .. } if id == MODEL
                )
            })
            .cloned()
            .collect();
        operations += table.len();
        widest = widest.max(framed(transaction.operations.clone()));
        most = most.max(transaction.operations.len());
        bytes += table
            .into_iter()
            .map(|op| framed(vec![op]) - empty)
            .sum::<usize>();
    }
    assert!(most <= limits.max_transaction_operations);
    assert!(widest <= srui_protocol::DEFAULT_MAX_FRAME_SIZE);
    let per_sample = |total: usize| total as f64 / SAMPLES as f64;
    let cost = Cost {
        bytes: per_sample(bytes),
        operations: per_sample(operations),
        moved: per_sample(moved),
    };
    println!(
        "PX-073-G17 table traffic, {name}, by {:?}: {:.0} B, {:.1} operations, {:.1} rows moved \
         per sample; largest transaction {widest} B, {most} operations",
        order.field, cost.bytes, cost.operations, cost.moved
    );
    cost
}

/// The window's order against the earlier one, PID ascending, at 1 s: on the
/// fixture nothing moves, so nothing is added; on a host whose 20 busy
/// processes change places every second the order adds a few bytes for each
/// row that moved, well under half the table's own traffic.
#[test]
fn the_order_costs_a_few_bytes_for_each_row_that_moves() {
    let by_pid = cost(
        "fake host",
        &mut HostFixtureSource::default(),
        SortOrder::BY_PID,
    );
    let by_cpu = cost(
        "fake host",
        &mut HostFixtureSource::default(),
        SortOrder::BUSIEST_FIRST,
    );
    assert_eq!(by_cpu.moved, 0.0);
    assert!(by_cpu.bytes <= by_pid.bytes * 1.05);
    let by_pid = cost("busy host", &mut Busy::new(0), SortOrder::BY_PID);
    let by_cpu = cost("busy host", &mut Busy::new(0), SortOrder::BUSIEST_FIRST);
    assert_eq!(by_pid.moved, 0.0);
    assert!(by_cpu.moved > 5.0 && by_cpu.moved < 20.0, "{by_cpu:?}");
    assert!(by_cpu.bytes < by_pid.bytes * 1.5, "{by_pid:?} {by_cpu:?}");
    let per_moved = (by_cpu.bytes - by_pid.bytes) / by_cpu.moved;
    println!("PX-073-G17 one moved row adds {per_moved:.1} B");
    assert!(per_moved < 32.0, "{per_moved}");
}
