//! PX-073-G14 acceptance in process: the Process Explorer window's commands
//! (window-chrome.md §§3, 5, 6, 7, 10; D1 §§7, 22, 23), on srtop started as
//! `main` starts it with `--fake-host --dashboard --process-history 900
//! --actions dry-run` and a settings file.

use srui_process_explorer::actions::{ActionGate, ActionMode, DryRunExecutor, ProcessActions};
use srui_process_explorer::chrome::{self, *};
use srui_process_explorer::dashboard::{is_dashboard_node, Panel, NODE_COUNT};
use srui_process_explorer::history::{History, HistoryConfig, Recording, RecordingId};
use srui_process_explorer::history_view::{HISTORY_LIVE, HISTORY_SHOW};
use srui_process_explorer::hostfixture::HostFixtureSource;
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView};
use srui_process_explorer::saved_views::{SavedViews, SharedSavedViews};
use srui_process_explorer::settings_file::SettingsStore;
use srui_process_explorer::sort::SortOrder;
use srui_process_explorer::source::*;
use srui_process_explorer::window::{self, Page};
use srui_process_explorer::*;
use srui_sdk::{
    CommitValidator, EnumToken, ItemId, ModelId, NodeId, Operation, PropertyRef, TypeRef, Value,
    Visibility, ACTIVATE, TEXT, VALUE_CHANGED,
};
use srui_semantic_tree::{EditSeq, Event as DomainEvent, SemanticStore, StoreError};
use srui_sessiond::{EventOutcome, Session};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A private directory for one test's settings file, removed when dropped.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        use std::os::unix::fs::PermissionsExt;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "px073g14-{}-{nanos}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const CLIENT: &[u8] = b"px073g14-client";

#[derive(Debug)]
struct FakeClock(Mutex<Duration>);

impl MonotonicClock for FakeClock {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
}

/// Which operations [`Refuse`] refuses, or what [`Altered`] makes of a scan.
type Refused = Box<dyn Fn(&Operation) -> bool + Send>;
type Alter = Box<dyn Fn(&mut ProcessSnapshot)>;

/// Refuses every commit that holds an operation the armed rule names: one
/// publication of several fails, and the others stand.
#[derive(Default)]
struct Refuse(Mutex<Option<Refused>>);

impl std::fmt::Debug for Refuse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Refuse")
    }
}

impl CommitValidator for Refuse {
    fn check(
        &self,
        _: &SemanticStore,
        ops: &[Operation],
        _: &SemanticStore,
    ) -> Result<(), StoreError> {
        match &*self.0.lock().unwrap() {
            Some(refused) if ops.iter().any(refused) => {
                Err(StoreError::OperationError("refused by the test".into()))
            }
            _ => Ok(()),
        }
    }
}

/// Whether `operation` sets or clears `property` of `node`.
fn sets(operation: &Operation, node: NodeId, wanted: PropertyRef) -> bool {
    match operation {
        Operation::SetProperty { id, property, .. } | Operation::ClearProperty { id, property } => {
            *id == node && *property == wanted
        }
        _ => false,
    }
}

/// The fake host, each scan as a test alters it.
#[derive(Default)]
struct Altered {
    host: HostFixtureSource,
    alter: Option<Alter>,
}

impl ProcessSource for Altered {
    fn status_text(&self) -> &str {
        self.host.status_text()
    }

    fn accounts(&self) -> srui_process_explorer::owner::Accounts {
        self.host.accounts()
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let mut snapshot = self.host.snapshot();
        if let Some(alter) = &self.alter {
            alter(&mut snapshot);
        }
        snapshot
    }
}

/// srtop as `main` starts it with `--fake-host --dashboard --process-history
/// 900 --actions dry-run`: the dashboard's window and every handler these
/// tests drive.
struct Explorer {
    session: Arc<Session>,
    view: SharedView,
    saved: SharedSavedViews,
    source: Altered,
    refuse: Arc<Refuse>,
    clock: Arc<FakeClock>,
    seq: u64,
    /// The nodes the shell and the process history held before the dashboard.
    before: usize,
    _settings: TempDir,
}

impl Explorer {
    /// The window: srtop with `--dashboard`.
    fn start() -> Self {
        Self::start_as(true)
    }

    /// The shell alone: srtop without `--dashboard`, whose controls are
    /// "today's" (window-chrome.md §10 check 2).
    fn shell() -> Self {
        Self::start_as(false)
    }

    fn start_as(window: bool) -> Self {
        Self::start_with(window, ActionMode::DryRun)
    }

    /// The window with the action gate in `mode`. No executor of these
    /// tests sends anything: the live mode's wording is what is read.
    fn start_with(window: bool, mode: ActionMode) -> Self {
        Self::start_gate(
            window,
            ActionGate::new(
                mode,
                Arc::new(DryRunExecutor::default()) as Arc<dyn ProcessActions>,
            ),
        )
    }

    /// The window with `gate` as its action gate, after two more scans:
    /// every rate is measured and every graph holds samples.
    fn start_gate(window: bool, gate: ActionGate) -> Self {
        let mut explorer = Self::build(window, Some(gate));
        explorer.refresh_at(1_000);
        explorer.refresh_at(2_000);
        explorer
    }

    /// srtop as it is when its socket is first served: before any scan but
    /// the one it starts with.
    fn build(window: bool, gate: Option<ActionGate>) -> Self {
        let session = Arc::new(Session::mint());
        let mut source = Altered::default();
        let clock = Arc::new(FakeClock(Mutex::new(Duration::ZERO)));
        let (view, _) = ProcessView::start(&session, &mut source).unwrap();
        let mut view = view.with_clock(Arc::clone(&clock) as Arc<dyn MonotonicClock>);
        view.enable_history_with(
            &session,
            History::new(
                HistoryConfig::default(),
                Recording::new(
                    RecordingId::new(0x0716),
                    UNIX_EPOCH + Duration::from_secs(1_798_590_420),
                    Duration::ZERO,
                ),
            ),
        )
        .unwrap();
        let before = session.node_count();
        let view: SharedView = Arc::new(Mutex::new(view));
        if window {
            install_dashboard(&session, &view).unwrap();
        }
        install_sort_handlers(&session, &view);
        install_filter_handlers(&session, &view);
        install_column_handlers(&session, &view);
        install_meter_handlers(&session, &view);
        install_search_handlers(&session, &view);
        install_owner_handlers(&session, &view);
        install_sampling_handlers(&session, &view);
        install_follow_handlers(&session, &view);
        install_view_handlers(&session, &view);
        install_thread_handlers(&session, &view);
        install_tag_handlers(&session, &view);
        install_inspector(&session, &view, None);
        let settings = TempDir::new();
        let saved: SharedSavedViews = Arc::new(Mutex::new(SavedViews::open(
            {
                let store = SettingsStore::new(settings.0.join("srtop").join("settings"));
                if window {
                    store.opening(SortOrder::BUSIEST_FIRST)
                } else {
                    store
                }
            },
            "fake-host-v1",
        )));
        install_saved_views(&session, &view, &saved).unwrap();
        let gate = gate.unwrap_or_else(|| {
            ActionGate::new(
                ActionMode::DryRun,
                Arc::new(DryRunExecutor::default()) as Arc<dyn ProcessActions>,
            )
        });
        install_actions(&session, &view, &Arc::new(Mutex::new(gate))).unwrap();
        install_history_view(&session, &view).unwrap();
        let refuse = Arc::new(Refuse::default());
        session.add_commit_validator(Arc::clone(&refuse) as Arc<dyn CommitValidator>);
        Self {
            session,
            view,
            saved,
            source,
            refuse,
            clock,
            seq: 0,
            before,
            _settings: settings,
        }
    }

    fn refresh_at(&mut self, ms: u64) {
        *self.clock.0.lock().unwrap() = Duration::from_millis(ms);
        lock_view(&self.view)
            .refresh(&self.session, &mut self.source)
            .unwrap();
    }

    fn send(&mut self, node: NodeId, event: TypeRef, arguments: Vec<(PropertyRef, Value)>) {
        self.seq += 1;
        let wire = DomainEvent::new(
            None,
            self.seq,
            format!("px073g14-event-{}", self.seq),
            self.session.current_revision(),
            node,
            event,
            arguments,
        )
        .with_client_instance_id(CLIENT.to_vec())
        .to_wire();
        let outcome = self.session.process_event(&wire).expect("admitted");
        assert!(
            matches!(outcome, EventOutcome::Processed { .. }),
            "{node:?}: {outcome:?}"
        );
    }

    fn type_text(&mut self, field: NodeId, text: &str) {
        self.seq += 1;
        let wire = DomainEvent::text_edit(
            self.seq,
            format!("px073g14-edit-{}", self.seq),
            self.session.current_revision(),
            field.get(),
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

    fn click(&mut self, node: NodeId) {
        self.send(node, ACTIVATE, Vec::new());
    }

    fn select(&mut self, table: NodeId, item: ItemId) {
        self.send(
            table,
            TypeRef::EVENT_SELECTION_CHANGED,
            vec![(PropertyRef::VALUE, Value::ItemId(item))],
        );
    }

    fn show_page(&mut self, page: Page) {
        self.select(window::PAGES, ItemId::new(page.node().get()));
    }

    /// The item of the row whose `column`th cell is `cell` in `model`.
    fn row(&self, model: ModelId, column: usize, cell: &Value) -> ItemId {
        self.session.with_store(|store| {
            store
                .get_model(model)
                .unwrap()
                .items
                .values()
                .find(|item| {
                    matches!(&item.value, Value::List(cells) if cells.get(column) == Some(cell))
                })
                .map(|item| item.item_id)
                .unwrap_or_else(|| panic!("{cell:?} is a row of {model:?}"))
        })
    }

    fn select_process(&mut self, pid: u32) {
        let item = self.row(MODEL, 0, &Value::UnsignedInt(u64::from(pid)));
        self.select(TABLE, item);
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

    fn text(&self, node: NodeId) -> String {
        match self.property(node, TEXT) {
            Some(Value::String(text)) => text,
            other => panic!("{node:?} has no text: {other:?}"),
        }
    }

    fn label(&self, node: NodeId) -> String {
        match self.property(node, PropertyRef::LABEL) {
            Some(Value::String(text)) => text,
            other => panic!("{node:?} has no label: {other:?}"),
        }
    }

    fn help(&self, node: NodeId) -> String {
        match self.property(node, PropertyRef::ACCESSIBLE_DESCRIPTION) {
            Some(Value::String(text)) => text,
            other => panic!("{node:?} has no accessible description: {other:?}"),
        }
    }

    fn kind(&self, node: NodeId) -> TypeRef {
        self.session
            .with_store(|store| store.get_node(node).map(|node| node.node_type))
            .unwrap_or_else(|| panic!("{node:?} exists"))
    }

    fn parent(&self, node: NodeId) -> Option<NodeId> {
        self.session
            .with_store(|store| store.get_node(node).and_then(|node| node.parent_id))
    }

    fn children(&self, node: NodeId) -> Vec<NodeId> {
        self.session.with_store(|store| {
            store
                .children_of(node)
                .map(<[NodeId]>::to_vec)
                .unwrap_or_default()
        })
    }

    /// Whether `node` is `ancestor` or under it.
    fn under(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
            if id == ancestor {
                return true;
            }
            current = self.parent(id);
        }
        false
    }

    /// Whether `node` and every node above it is shown (neither hidden nor
    /// collapsed): what a client lays out.
    fn shown(&self, node: NodeId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
            let visibility = self.property(id, PropertyRef::VISIBILITY);
            if visibility == Some(Value::from(EnumToken::from(Visibility::Collapsed)))
                || visibility == Some(Value::from(EnumToken::from(Visibility::Hidden)))
            {
                return false;
            }
            current = self.parent(id);
        }
        true
    }

    fn nodes(&self) -> Vec<NodeId> {
        fn visit(explorer: &Explorer, node: NodeId, into: &mut Vec<NodeId>) {
            into.push(node);
            for child in explorer.children(node) {
                visit(explorer, child, into);
            }
        }
        let mut nodes = Vec::new();
        visit(self, srui_process_explorer::SURFACE, &mut nodes);
        nodes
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
}

impl Explorer {
    fn enabled(&self, node: NodeId) -> bool {
        self.property(node, PropertyRef::ENABLED) != Some(Value::Bool(false))
    }

    fn exists(&self, node: NodeId) -> bool {
        self.session
            .with_store(|store| store.get_node(node).is_some())
    }

    fn checked(&self, node: NodeId) -> bool {
        self.property(node, PropertyRef::VALUE) == Some(Value::Bool(true))
    }

    fn chosen(&self, node: NodeId) -> Option<u64> {
        match self.property(node, PropertyRef::VALUE) {
            Some(Value::ItemId(item)) => Some(item.get()),
            _ => None,
        }
    }

    fn presented(&self, sheet: Sheet) -> bool {
        self.property(sheet.node(), PropertyRef::VISIBILITY)
            == Some(Value::from(EnumToken::from(Visibility::Visible)))
    }

    /// What a client sends when the user flips a check item, a checkbox or
    /// a toolbar toggle: the value it now shows.
    fn flip(&mut self, node: NodeId) {
        let on = !self.checked(node);
        self.send(
            node,
            VALUE_CHANGED,
            vec![(PropertyRef::VALUE, Value::Bool(on))],
        );
    }

    /// What a client sends when the user picks a choice.
    fn choose(&mut self, node: NodeId, item: ItemId) {
        self.select(node, item);
    }

    fn act(&mut self, step: Do) {
        match step {
            Do::Click(node) => self.click(node),
            Do::Flip(node) => self.flip(node),
            Do::Choose(node, item) => self.choose(node, item),
            Do::Type(field, text) => self.type_text(field, text),
            Do::Select(pid) => self.select_process(pid),
            Do::Arrange(item, arrange) => self.arrange(item, arrange, None),
        }
    }

    /// One control of the Customize Layout sheet on `item`'s row: the sheet
    /// is opened from the View menu, its list chosen, the row selected, the
    /// control used and the sheet closed. With `today`, the control is
    /// first held to that shell button's enabled state.
    fn arrange(&mut self, item: Item, arrange: Arrange, today: Option<NodeId>) {
        self.click(MV_CUSTOMIZE);
        assert!(self.presented(Sheet::Customize));
        self.choose(CUSTOMIZE_SECTION, item.section().item());
        self.select(CUSTOMIZE_TABLE, item.item());
        let control = match arrange {
            Arrange::Shown => CUSTOMIZE_SHOWN,
            Arrange::Up => CUSTOMIZE_UP,
            Arrange::Down => CUSTOMIZE_DOWN,
            Arrange::Style => CUSTOMIZE_STYLE,
        };
        if let Some(today) = today {
            assert_eq!(
                self.enabled(control),
                self.enabled(today),
                "{item:?} {arrange:?}: enabled as {today:?} is"
            );
        }
        if self.enabled(control) {
            match arrange {
                Arrange::Shown => self.flip(control),
                Arrange::Up | Arrange::Down => self.click(control),
                Arrange::Style => {
                    let other = if self.chosen(control) == Some(STYLE_BAR.get()) {
                        STYLE_TEXT
                    } else {
                        STYLE_BAR
                    };
                    self.choose(control, other);
                }
            }
        }
        self.click(CUSTOMIZE_DONE);
        assert!(!self.presented(Sheet::Customize));
    }

    /// Everything the shell's own controls and tables say, and the window's
    /// regions: every node outside the commands of [`chrome`] and outside a
    /// sheet's own state, each with its properties and children, and the
    /// rows of the process table and tree. Two instances that took the same
    /// commands print the same; a confirmation panel's run-specific node
    /// IDs are counted from the first.
    fn effect(&self) -> String {
        let first_panel = srui_process_explorer::actions::PANEL_RANGE_START;
        // The graphs are left out: each instance's metrics timeline starts
        // at its own wall-clock instant, and no command of §6 draws one.
        let mut graphs: Vec<NodeId> = (156..=181).map(NodeId::new).collect();
        graphs.extend([
            window::DRILL_RESIDENT_GRAPH,
            window::DRILL_RESIDENT_FALLBACK,
        ]);
        for panel in [Panel::Disk, Panel::Network] {
            let page = window::device_page(panel).unwrap();
            graphs.extend([page.graph, page.fallback]);
        }
        let mut nodes = self.nodes();
        nodes.retain(|node| {
            !(chrome::FIRST_NODE.get()..=chrome::LAST_NODE.get()).contains(&node.get())
                && !graphs.contains(node)
        });
        let base = nodes
            .iter()
            .map(|node| node.get())
            .filter(|id| *id >= first_panel)
            .min()
            .unwrap_or(first_panel);
        let name = |node: NodeId| {
            if node.get() >= first_panel {
                format!("panel+{}", node.get() - base)
            } else {
                node.get().to_string()
            }
        };
        let sheets: Vec<NodeId> = Sheet::ALL.iter().map(|sheet| sheet.node()).collect();
        let mut out = String::new();
        self.session.with_store(|store| {
            for node in &nodes {
                let held = store.get_node(*node).unwrap();
                let mut properties: Vec<String> = held
                    .iter_properties()
                    // Which sheet is presented is the window's state, not a
                    // command's effect; and a shortcut never changes.
                    .filter(|(property, _)| {
                        !(sheets.contains(node) && **property == PropertyRef::VISIBILITY)
                            // A field's validation state says a text edit
                            // was taken: a preset types nothing.
                            && **property != PropertyRef::VALIDATION_STATE
                    })
                    .map(|(property, value)| {
                        let mut value = format!("{value:?}");
                        // A pause states the server's wall clock, to the
                        // second: two instances may straddle one.
                        if let (Some(from), Some(to)) =
                            (value.find("Paused at "), value.find(" (server clock)"))
                        {
                            value.replace_range(from + "Paused at ".len()..to, "…");
                        }
                        format!("{}.{}={value}", property.namespace_id, property.local_id)
                    })
                    .collect();
                properties.sort();
                let children: Vec<String> = store
                    .children_of(*node)
                    .unwrap_or(&[])
                    .iter()
                    .filter(|child| {
                        !(chrome::FIRST_NODE.get()..=chrome::LAST_NODE.get()).contains(&child.get())
                            && !graphs.contains(child)
                    })
                    .map(|child| name(*child))
                    .collect();
                out.push_str(&format!(
                    "{} {:?} [{}] {}\n",
                    name(*node),
                    held.node_type,
                    children.join(","),
                    properties.join(" ")
                ));
            }
            for model in [MODEL, TREE_MODEL] {
                let rows = store.get_model(model).unwrap();
                for item in rows.items.values() {
                    out.push_str(&format!("{model:?} {:?} {:?}\n", item.item_id, item.value));
                }
            }
        });
        out
    }
}

/// One press of a control.
type Press = fn(&mut Explorer);

/// The first line two effects differ in, or nothing when they are the same.
fn difference(new: &str, old: &str) -> Option<String> {
    if new == old {
        return None;
    }
    let cut = |line: &str| line.chars().take(900).collect::<String>();
    for (new, old) in new.lines().zip(old.lines()) {
        if new != old {
            return Some(format!("\n  new: {}\n  old: {}", cut(new), cut(old)));
        }
    }
    Some(format!(
        "{} lines against {}",
        new.lines().count(),
        old.lines().count()
    ))
}

/// One step a test takes, as a client would.
#[derive(Debug, Clone, Copy)]
enum Do {
    /// `ACTIVATE`.
    Click(NodeId),
    /// `VALUE_CHANGED` with the value the control now shows.
    Flip(NodeId),
    /// `SELECTION_CHANGED` of a choice.
    Choose(NodeId, ItemId),
    /// `TEXT_EDIT`.
    Type(NodeId, &'static str),
    /// A click on a process row.
    Select(u32),
    /// One control of the Customize Layout sheet, on one of its rows.
    Arrange(Item, Arrange),
}

/// One place window-chrome.md §6 gives a command: the item whose title and
/// enabled state are checked, and what a user does there.
struct Place {
    place: &'static str,
    item: NodeId,
    /// The item's title once `setup` is done; `None` where the item is the
    /// shell's own node, kept in the content.
    title: Option<String>,
    steps: Vec<Do>,
}

/// One row of window-chrome.md §6.1 or §6.2.
struct Row {
    /// §6.1's number, or §6.2's words.
    row: String,
    /// Today's control: the shell's.
    today: NodeId,
    /// What brings both instances to a state in which the control acts.
    setup: Vec<Do>,
    /// What a user did with today's control.
    old: Vec<Do>,
    places: Vec<Place>,
    /// Whether using the control changes what the shell publishes. Refresh
    /// now only asks the loop for a sample.
    changes: bool,
}

fn place(place: &'static str, item: NodeId, title: &str, steps: Vec<Do>) -> Place {
    Place {
        place,
        item,
        title: Some(title.to_string()),
        steps,
    }
}

/// The 77 buttons of §6.1 and the controls of §6.2, each with today's
/// control and every place the design gives it.
fn rows() -> Vec<Row> {
    use srui_process_explorer::catalogue::ProcessField;
    use srui_process_explorer::dashboard::PANEL_BUTTONS;
    use srui_process_explorer::history_view::{HISTORY_LIVE, HISTORY_SHOW};
    use srui_process_explorer::meters::{Meter, MeterAction, METERS, METER_BUTTONS};
    use srui_process_explorer::panel_layout::PanelAction;
    let mut rows: Vec<Row> = Vec::new();
    let mut number = 0;
    let mut row = |today: NodeId, setup: Vec<Do>, old: Vec<Do>, places: Vec<Place>| {
        number += 1;
        Row {
            row: number.to_string(),
            today,
            setup,
            old,
            places,
            changes: true,
        }
    };
    let click = |node: NodeId| vec![Do::Click(node)];
    let flip = |node: NodeId| vec![Do::Flip(node)];

    // 1–3: sampling.
    rows.push(row(
        SAMPLING_PAUSE,
        vec![],
        click(SAMPLING_PAUSE),
        vec![
            place("Toolbar: Pause", TB_PAUSE, "Pause", click(TB_PAUSE)),
            place(
                "View › Pause Updates",
                MV_PAUSE,
                "Pause Updates",
                click(MV_PAUSE),
            ),
        ],
    ));
    let mut refresh = row(
        SAMPLING_REFRESH,
        vec![],
        click(SAMPLING_REFRESH),
        vec![
            place("Toolbar: Refresh", TB_REFRESH, "Refresh", click(TB_REFRESH)),
            place(
                "View › Refresh Now",
                MV_REFRESH,
                "Refresh Now",
                click(MV_REFRESH),
            ),
        ],
    );
    refresh.changes = false;
    rows.push(refresh);
    rows.push(row(
        INTERVAL_APPLY,
        vec![],
        vec![Do::Type(INTERVAL_INPUT, "2000"), Do::Click(INTERVAL_APPLY)],
        vec![
            place(
                "View › Update Interval › 2 s",
                MV_INTERVAL_2000,
                "2 s",
                flip(MV_INTERVAL_2000),
            ),
            place(
                "View › Update Interval › Other…",
                MV_INTERVAL_OTHER,
                "Other…",
                vec![
                    Do::Click(MV_INTERVAL_OTHER),
                    Do::Type(INTERVAL_INPUT, "2000"),
                    Do::Click(INTERVAL_OK),
                ],
            ),
        ],
    ));

    // 4–26: the meters. A button that would change nothing is disabled, so
    // the opposite move comes first where it is.
    let meter_item = |meter: Meter| {
        METER_ITEMS
            .iter()
            .find(|(_, m)| *m == meter)
            .map(|(item, _)| *item)
            .unwrap()
    };
    let meter_button = |action: MeterAction| {
        METER_BUTTONS
            .iter()
            .find(|(_, a)| *a == action)
            .map(|(node, _)| *node)
            .unwrap()
    };
    for meter in METERS {
        let item = Item::Meter(meter);
        rows.push(row(
            meter_button(MeterAction::Toggle(meter)),
            vec![],
            click(meter_button(MeterAction::Toggle(meter))),
            vec![
                place(
                    "View › Meters",
                    meter_item(meter),
                    meter.name(),
                    flip(meter_item(meter)),
                ),
                place(
                    "Customize Layout… › Meters: Shown",
                    meter_item(meter),
                    meter.name(),
                    vec![Do::Arrange(item, Arrange::Shown)],
                ),
            ],
        ));
        let (earlier, later) = (
            meter_button(MeterAction::Earlier(meter)),
            meter_button(MeterAction::Later(meter)),
        );
        rows.push(row(
            earlier,
            if meter == METERS[0] {
                click(later)
            } else {
                vec![]
            },
            click(earlier),
            vec![place(
                "Customize Layout… › Meters: Move Up",
                CUSTOMIZE_UP,
                "Move Up",
                vec![Do::Arrange(item, Arrange::Up)],
            )],
        ));
        rows.push(row(
            later,
            if meter == METERS[METERS.len() - 1] {
                click(earlier)
            } else {
                vec![]
            },
            click(later),
            vec![place(
                "Customize Layout… › Meters: Move Down",
                CUSTOMIZE_DOWN,
                "Move Down",
                vec![Do::Arrange(item, Arrange::Down)],
            )],
        ));
        if meter.supports_bar() {
            let mode = meter_button(MeterAction::Presentation(meter));
            rows.push(row(
                mode,
                vec![],
                click(mode),
                vec![place(
                    "Customize Layout… › Meters: Bar or Text",
                    CUSTOMIZE_STYLE,
                    "Meter style",
                    vec![Do::Arrange(item, Arrange::Style)],
                )],
            ));
        }
    }
    rows.push(row(
        METERS_HEADER,
        vec![],
        click(METERS_HEADER),
        vec![place(
            "View › Meters › Hide All Meters",
            MV_METERS_HIDE,
            "Hide All Meters",
            click(MV_METERS_HIDE),
        )],
    ));
    rows.push(row(
        METERS_RESTORE,
        click(meter_button(MeterAction::Toggle(Meter::Swap))),
        click(METERS_RESTORE),
        vec![place(
            "View › Meters › Restore Default Meters",
            MV_METERS_RESTORE,
            "Restore Default Meters",
            click(MV_METERS_RESTORE),
        )],
    ));

    // 27–39: the graph cards.
    let panel_button = |action: PanelAction| {
        PANEL_BUTTONS
            .iter()
            .find(|(_, a)| *a == action)
            .map(|(node, _)| *node)
            .unwrap()
    };
    for (index, panel) in Panel::ALL.into_iter().enumerate() {
        let item = Item::Graph(panel);
        let menu = GRAPH_ITEMS[index].0;
        rows.push(row(
            panel_button(PanelAction::Visibility(panel)),
            vec![],
            click(panel_button(PanelAction::Visibility(panel))),
            vec![
                place("View › Graphs", menu, window::card_name(panel), flip(menu)),
                place(
                    "Customize Layout… › Graphs: Shown",
                    menu,
                    window::card_name(panel),
                    vec![Do::Arrange(item, Arrange::Shown)],
                ),
            ],
        ));
        let (earlier, later) = (
            panel_button(PanelAction::Earlier(panel)),
            panel_button(PanelAction::Later(panel)),
        );
        rows.push(row(
            earlier,
            if index == 0 { click(later) } else { vec![] },
            click(earlier),
            vec![place(
                "Customize Layout… › Graphs: Move Up",
                CUSTOMIZE_UP,
                "Move Up",
                vec![Do::Arrange(item, Arrange::Up)],
            )],
        ));
        rows.push(row(
            later,
            if index == 3 { click(earlier) } else { vec![] },
            click(later),
            vec![place(
                "Customize Layout… › Graphs: Move Down",
                CUSTOMIZE_DOWN,
                "Move Down",
                vec![Do::Arrange(item, Arrange::Down)],
            )],
        ));
    }
    rows.push(row(
        srui_process_explorer::dashboard::PANELS_RESTORE,
        click(panel_button(PanelAction::Visibility(Panel::Memory))),
        click(srui_process_explorer::dashboard::PANELS_RESTORE),
        vec![place(
            "View › Graphs › Restore Default Graphs",
            MV_GRAPHS_RESTORE,
            "Restore Default Graphs",
            click(MV_GRAPHS_RESTORE),
        )],
    ));
    // 40–43: the four Compact/Expand buttons are the only commands removed
    // (`no_compact_or_expand_control_is_left` checks it).
    number += 4;
    let mut row = |today: NodeId, setup: Vec<Do>, old: Vec<Do>, places: Vec<Place>| {
        number += 1;
        Row {
            row: number.to_string(),
            today,
            setup,
            old,
            places,
            changes: true,
        }
    };

    // 44–48: scope and find.
    rows.push(row(
        OWNER_MINE,
        vec![],
        click(OWNER_MINE),
        vec![
            place(
                "Toolbar: My processes",
                TB_SCOPE,
                "Whose processes",
                vec![Do::Choose(TB_SCOPE, SCOPE_MINE)],
            ),
            place(
                "View › My Processes Only",
                MV_MINE,
                "My Processes Only",
                flip(MV_MINE),
            ),
        ],
    ));
    rows.push(row(
        OWNER_ALL,
        click(OWNER_MINE),
        click(OWNER_ALL),
        vec![
            place(
                "Toolbar: All users",
                TB_SCOPE,
                "Whose processes",
                vec![Do::Choose(TB_SCOPE, SCOPE_ALL)],
            ),
            place("View › All Users", MV_ALL, "All Users", flip(MV_ALL)),
        ],
    ));
    let searching = vec![Do::Type(SEARCH_INPUT, "rdash")];
    rows.push(row(
        SEARCH_PREVIOUS,
        searching.clone(),
        click(SEARCH_PREVIOUS),
        vec![
            Place {
                place: "Tab strip: Previous",
                item: SEARCH_PREVIOUS,
                title: None,
                steps: click(SEARCH_PREVIOUS),
            },
            place(
                "Process › Find Previous",
                MP_FIND_PREVIOUS,
                "Find Previous",
                click(MP_FIND_PREVIOUS),
            ),
        ],
    ));
    rows.push(row(
        SEARCH_NEXT,
        searching,
        click(SEARCH_NEXT),
        vec![
            Place {
                place: "Tab strip: Next",
                item: SEARCH_NEXT,
                title: None,
                steps: click(SEARCH_NEXT),
            },
            place(
                "Process › Find Next",
                MP_FIND_NEXT,
                "Find Next",
                click(MP_FIND_NEXT),
            ),
        ],
    ));
    rows.push(row(
        PID_GO,
        vec![Do::Type(PID_INPUT, "4421")],
        click(PID_GO),
        vec![Place {
            place: "Filter bar: Go to PID",
            item: PID_GO,
            title: None,
            steps: click(PID_GO),
        }],
    ));

    // 49–52: Sort By. The same item again reverses the order.
    for (index, (button, field)) in SORT_BUTTONS.into_iter().enumerate() {
        let item = SORT_ITEMS[index].0;
        let _: ProcessField = field;
        rows.push(row(
            button,
            vec![],
            click(button),
            vec![Place {
                place: "View › Sort By",
                item,
                title: None,
                steps: flip(item),
            }],
        ));
    }

    // 53–65: the columns.
    for (index, (button, action)) in COLUMN_CHOOSER_BUTTONS.into_iter().enumerate() {
        let field = match action {
            ColumnAction::Toggle(field)
            | ColumnAction::Earlier(field)
            | ColumnAction::Later(field) => field,
            ColumnAction::RestoreDefaults => {
                rows.push(row(
                    COLUMNS_RESTORE,
                    click(COLUMN_TOGGLE_NAME),
                    click(COLUMNS_RESTORE),
                    vec![place(
                        "View › Columns › Restore Default Columns",
                        MV_COLUMNS_RESTORE,
                        "Restore Default Columns",
                        click(MV_COLUMNS_RESTORE),
                    )],
                ));
                continue;
            }
        };
        let item = Item::Column(field);
        let column = index / 3;
        match action {
            ColumnAction::Toggle(_) => {
                let menu = COLUMN_ITEMS[column].0;
                rows.push(row(
                    button,
                    vec![],
                    click(button),
                    vec![
                        place("View › Columns", menu, field.button_name(), flip(menu)),
                        place(
                            "Customize Layout… › Columns: Shown",
                            menu,
                            field.button_name(),
                            vec![Do::Arrange(item, Arrange::Shown)],
                        ),
                    ],
                ));
            }
            ColumnAction::Earlier(_) => rows.push(row(
                button,
                if column == 0 {
                    click(COLUMN_CHOOSER_BUTTONS[index + 1].0)
                } else {
                    vec![]
                },
                click(button),
                vec![place(
                    "Customize Layout… › Columns: Move Up",
                    CUSTOMIZE_UP,
                    "Move Up",
                    vec![Do::Arrange(item, Arrange::Up)],
                )],
            )),
            ColumnAction::Later(_) => rows.push(row(
                button,
                if column == 3 {
                    click(COLUMN_CHOOSER_BUTTONS[index - 1].0)
                } else {
                    vec![]
                },
                click(button),
                vec![place(
                    "Customize Layout… › Columns: Move Down",
                    CUSTOMIZE_DOWN,
                    "Move Down",
                    vec![Do::Arrange(item, Arrange::Down)],
                )],
            )),
            ColumnAction::RestoreDefaults => unreachable!(),
        }
    }

    // 66–68: tags.
    let selected = vec![Do::Select(4410)];
    rows.push(row(
        TAG_TOGGLE,
        selected.clone(),
        click(TAG_TOGGLE),
        vec![
            place("Toolbar: Tag", TB_TAG, "Tag", click(TB_TAG)),
            place(
                "Process › Tag or Untag Selected",
                MP_TAG,
                "Tag or Untag Selected",
                click(MP_TAG),
            ),
            place(
                "Row menu: Tag or Untag",
                CT_TAG,
                "Tag or Untag",
                click(CT_TAG),
            ),
            place(
                "Tree row menu: Tag or Untag",
                CR_TAG,
                "Tag or Untag",
                click(CR_TAG),
            ),
            Place {
                place: "Inspector: Tag",
                item: TAG_TOGGLE,
                title: None,
                steps: click(TAG_TOGGLE),
            },
        ],
    ));
    rows.push(row(
        TAG_DESCENDANTS,
        selected.clone(),
        click(TAG_DESCENDANTS),
        vec![
            place(
                "Process › Tag Selected and Descendants",
                MP_TAG_DESCENDANTS,
                "Tag Selected and Descendants",
                click(MP_TAG_DESCENDANTS),
            ),
            place(
                "Row menu: Tag with Descendants",
                CT_TAG_DESCENDANTS,
                "Tag with Descendants",
                click(CT_TAG_DESCENDANTS),
            ),
            place(
                "Tree row menu: Tag with Descendants",
                CR_TAG_DESCENDANTS,
                "Tag with Descendants",
                click(CR_TAG_DESCENDANTS),
            ),
        ],
    ));
    rows.push(row(
        TAGS_CLEAR,
        vec![Do::Select(4410), Do::Click(TAG_TOGGLE)],
        click(TAGS_CLEAR),
        vec![place(
            "Process › Clear All Tags",
            MP_TAGS_CLEAR,
            "Clear All Tags",
            click(MP_TAGS_CLEAR),
        )],
    ));

    // 69–73: saved views.
    let second = vec![
        Do::Type(SAVED_VIEW_NAME_INPUT, "Second"),
        Do::Click(SAVED_VIEW_CREATE),
    ];
    rows.push(row(
        SAVED_VIEW_SLOT_1,
        second.clone(),
        click(SAVED_VIEW_SLOT_1),
        vec![
            place(
                "Toolbar: saved-view pop-up",
                TB_SAVED_VIEW,
                "Saved view",
                vec![Do::Choose(TB_SAVED_VIEW, saved_item(0))],
            ),
            place(
                "View › Saved Views › Default",
                MV_SAVED_1,
                "Default",
                flip(MV_SAVED_1),
            ),
        ],
    ));
    rows.push(row(
        SAVED_VIEW_CREATE,
        vec![],
        vec![
            Do::Type(SAVED_VIEW_NAME_INPUT, "Mine"),
            Do::Click(SAVED_VIEW_CREATE),
        ],
        vec![place(
            "View › Saved Views › Save as New View…",
            MV_SAVED_SAVE,
            "Save as New View…",
            vec![
                Do::Click(MV_SAVED_SAVE),
                Do::Type(SAVED_VIEW_NAME_INPUT, "Mine"),
                Do::Click(VIEW_NAME_SAVE),
            ],
        )],
    ));
    rows.push(row(
        SAVED_VIEW_RENAME,
        vec![],
        vec![
            Do::Type(SAVED_VIEW_NAME_INPUT, "Renamed"),
            Do::Click(SAVED_VIEW_RENAME),
        ],
        vec![place(
            "View › Saved Views › Rename Active View…",
            MV_SAVED_RENAME,
            "Rename Active View…",
            vec![
                Do::Click(MV_SAVED_RENAME),
                Do::Type(SAVED_VIEW_NAME_INPUT, "Renamed"),
                Do::Click(VIEW_NAME_SAVE),
            ],
        )],
    ));
    rows.push(row(
        SAVED_VIEW_DELETE,
        second.clone(),
        click(SAVED_VIEW_DELETE),
        vec![place(
            "View › Saved Views › Delete Active View",
            MV_SAVED_DELETE,
            "Delete Active View",
            click(MV_SAVED_DELETE),
        )],
    ));
    rows.push(row(
        SAVED_VIEWS_RESTORE,
        second,
        click(SAVED_VIEWS_RESTORE),
        vec![place(
            "View › Saved Views › Restore Default Views",
            MV_SAVED_RESTORE,
            "Restore Default Views",
            click(MV_SAVED_RESTORE),
        )],
    ));

    // 74–75: the process action. Each Terminate… item opens the sheet,
    // whose default button is Prepare itself.
    rows.push(row(
        ACTION_PREPARE,
        selected.clone(),
        click(ACTION_PREPARE),
        [
            ("Toolbar: Terminate…", TB_TERMINATE),
            ("Process › Terminate…", MP_TERMINATE),
            ("Row menu: Terminate…", CT_TERMINATE),
            ("Tree row menu: Terminate…", CR_TERMINATE),
            ("Inspector: Terminate…", window::INSPECTOR_TERMINATE),
        ]
        .into_iter()
        .map(|(name, item)| {
            place(
                name,
                item,
                "Terminate…",
                vec![Do::Click(item), Do::Click(ACTION_PREPARE)],
            )
        })
        .collect(),
    ));
    rows.push(row(
        ACTION_CANCEL,
        vec![Do::Select(4410), Do::Click(ACTION_PREPARE)],
        click(ACTION_CANCEL),
        vec![Place {
            place: "Terminate sheet: Cancel",
            item: TERMINATE_CANCEL,
            title: Some("Cancel".to_string()),
            steps: vec![Do::Click(TB_TERMINATE), Do::Click(TERMINATE_CANCEL)],
        }],
    ));

    // 76–77: Live and History.
    rows.push(row(
        HISTORY_LIVE,
        click(HISTORY_SHOW),
        click(HISTORY_LIVE),
        vec![
            place(
                "Toolbar: Live",
                TB_MODE,
                "Live or History",
                vec![Do::Choose(TB_MODE, MODE_LIVE)],
            ),
            place("View › Live", MV_LIVE, "Live", flip(MV_LIVE)),
        ],
    ));
    rows.push(row(
        HISTORY_SHOW,
        vec![],
        click(HISTORY_SHOW),
        vec![
            place(
                "Toolbar: History",
                TB_MODE,
                "Live or History",
                vec![Do::Choose(TB_MODE, MODE_HISTORY)],
            ),
            place("View › History", MV_HISTORY, "History", flip(MV_HISTORY)),
        ],
    ));
    assert_eq!(number, 77, "§6.1 lists 77 buttons");

    // §6.2: the checkboxes.
    let checkbox = |words: &str, today: NodeId, item: NodeId, title: &str, setup: Vec<Do>| Row {
        row: format!("6.2 {words}"),
        today,
        setup,
        old: vec![Do::Flip(today)],
        places: vec![place("View menu", item, title, vec![Do::Flip(item)])],
        changes: true,
    };
    rows.push(checkbox(
        "Follow selected process",
        FOLLOW_TOGGLE,
        MV_FOLLOW,
        "Follow Selected Process",
        selected,
    ));
    rows.push(checkbox(
        "Show process tree",
        VIEW_TOGGLE,
        MV_TREE,
        "As Process Tree",
        vec![],
    ));
    rows.push(checkbox(
        "Show user threads",
        USER_THREADS_TOGGLE,
        MV_USER_THREADS,
        "Show User Threads",
        vec![],
    ));
    rows.push(checkbox(
        "Show kernel threads",
        KERNEL_THREADS_TOGGLE,
        MV_KERNEL_THREADS,
        "Show Kernel Threads",
        vec![],
    ));
    rows
}

/// window-chrome.md §10 check 2, generated from §6.1 and §6.2: every row's
/// item exists with its title, is enabled exactly when today's control is,
/// and using it has the effect using today's control has — on two instances
/// started alike, one taking the new item and one today's control, the
/// shell's whole projection and the process rows come out the same.
#[test]
fn every_row_of_6_1_and_6_2_resolves_to_its_item_with_todays_rule_and_effect() {
    let rows = rows();
    let mut walked = 0;
    for row in &rows {
        for place in &row.places {
            let what = format!("row {} ({:?}) at {}", row.row, row.today, place.place);
            let (mut new, mut old) = (Explorer::start(), Explorer::start());
            let arranged = matches!(place.steps.first(), Some(Do::Arrange(..)));
            // Before anything is set up, where many of today's controls are
            // disabled (nothing to restore, nothing selected, no match), the
            // item is disabled with them. One of a one-of-many pair is an
            // exception: today the choice in force is a disabled button,
            // and here it is the checked item of an enabled control.
            let one_of_many = [
                // The sheet's Cancel also closes the sheet, so it is enabled
                // with nothing prepared, where the shell's Cancel is not.
                TERMINATE_CANCEL,
                TB_SCOPE,
                MV_MINE,
                MV_ALL,
                TB_MODE,
                MV_LIVE,
                MV_HISTORY,
                TB_SAVED_VIEW,
            ]
            .contains(&place.item);
            if !arranged && !one_of_many {
                assert_eq!(
                    new.enabled(place.item),
                    new.enabled(row.today),
                    "{what}: enabled as today's control is, at the start"
                );
            }
            for step in &row.setup {
                new.act(*step);
                old.act(*step);
            }
            assert_eq!(
                difference(&new.effect(), &old.effect()),
                None,
                "{what}: set up alike"
            );
            // The item exists, named as the design names it, and enabled
            // exactly when today's control is.
            assert!(new.exists(place.item), "{what}: the item exists");
            if let Some(title) = &place.title {
                assert_eq!(&new.label(place.item), title, "{what}: its title");
            }
            if !arranged {
                assert_eq!(
                    new.enabled(place.item),
                    new.enabled(row.today),
                    "{what}: enabled as today's control is"
                );
            }
            assert!(new.enabled(row.today), "{what}: today's control acts here");
            let before = new.effect();
            for step in &place.steps {
                match *step {
                    Do::Arrange(item, arrange) => new.arrange(item, arrange, Some(row.today)),
                    step => new.act(step),
                }
            }
            for step in &row.old {
                old.act(*step);
            }
            let after = new.effect();
            assert_eq!(
                difference(&after, &old.effect()),
                None,
                "{what}: the effect of today's control"
            );
            assert_eq!(
                after != before,
                row.changes,
                "{what}: an effect was observed"
            );
            // And the commands still say what the shell's controls say.
            let model_free = new.session.current_revision();
            lock_view(&new.view).sync_chrome(&new.session, None);
            assert_eq!(
                new.session.current_revision(),
                model_free,
                "{what}: the commands were already in step"
            );
            walked += 1;
        }
    }
    println!(
        "PX-073-G14: {} rows of §6.1 and §6.2 walked at {walked} places",
        rows.len()
    );
    assert!(walked >= 100, "{walked} places walked");
}

/// §6.1 rows 40–43: the per-panel Compact and Expand buttons are the only
/// commands removed. Nothing in the tree offers one.
#[test]
fn no_compact_or_expand_control_is_left() {
    let e = Explorer::start();
    for node in e.nodes() {
        let label = match e.property(node, PropertyRef::LABEL) {
            Some(Value::String(label)) => label,
            _ => continue,
        };
        assert!(
            !(label.starts_with("Compact ") || label.starts_with("Expand ")),
            "{node:?}: {label}"
        );
    }
}

fn collapsed() -> Option<Value> {
    Some(Value::from(EnumToken::from(Visibility::Collapsed)))
}

fn visible() -> Option<Value> {
    Some(Value::from(EnumToken::from(Visibility::Visible)))
}

/// The titles of `menu`'s items in order; a separator is "—" and a submenu
/// ends with " ›".
fn titles(e: &Explorer, menu: NodeId) -> Vec<String> {
    e.children(menu)
        .into_iter()
        .filter(|item| e.property(*item, PropertyRef::VISIBILITY) != collapsed())
        .map(|item| match e.kind(item) {
            kind if kind == TypeRef::SEPARATOR => "—".to_string(),
            kind if kind == TypeRef::MENU => format!("{} ›", e.label(item)),
            _ => e.label(item),
        })
        .collect()
}

/// window-chrome.md §5: the toolbar's items left to right, the two menus'
/// items top to bottom and the context menus, by region; and the dashboard
/// adds exactly the nodes it says (dashboard.md §7, restated).
#[test]
fn the_toolbar_the_menus_and_the_context_menus_are_section_5s() {
    let e = Explorer::start();
    // The server publishes a toolbar and two menu-bar menus on the Surface.
    assert_eq!(
        e.children(SURFACE),
        [COLUMN, TOOLBAR, MENU_VIEW, MENU_PROCESS]
    );
    assert_eq!(
        e.children(TOOLBAR),
        [
            TB_PAUSE,
            TB_REFRESH,
            TB_MODE,
            TB_SCOPE,
            TB_SPACER,
            TB_TAG,
            TB_TERMINATE,
            TB_SAVED_VIEW,
            TB_GRAPHS,
            TB_INSPECTOR,
            FILTER_INPUT,
        ]
    );
    for (item, kind) in [
        (TB_PAUSE, TypeRef::BUTTON),
        (TB_REFRESH, TypeRef::BUTTON),
        (TB_MODE, TypeRef::CHOICE_GROUP),
        (TB_SCOPE, TypeRef::CHOICE_GROUP),
        (TB_SPACER, TypeRef::SPACER),
        (TB_TAG, TypeRef::BUTTON),
        (TB_TERMINATE, TypeRef::BUTTON),
        (TB_SAVED_VIEW, TypeRef::SELECT),
        (TB_GRAPHS, TypeRef::TOGGLE),
        (TB_INSPECTOR, TypeRef::TOGGLE),
        (FILTER_INPUT, TypeRef::TEXT_INPUT),
    ] {
        assert_eq!(e.kind(item), kind, "{item:?}");
    }
    // Every icon item has a text label: its tooltip, accessibility label
    // and overflow title.
    for item in [
        TB_PAUSE,
        TB_REFRESH,
        TB_TAG,
        TB_TERMINATE,
        TB_GRAPHS,
        TB_INSPECTOR,
    ] {
        assert!(e.property(item, PropertyRef::ICON).is_some(), "{item:?}");
        assert!(!e.label(item).is_empty(), "{item:?}");
    }
    // The filter field is today's field, with the search role a toolbar
    // field has and its own focus shortcut.
    assert_eq!(e.label(FILTER_INPUT), FILTER_LABEL);
    assert_eq!(
        e.property(FILTER_INPUT, PropertyRef::ROLE),
        Some(Value::from(EnumToken::from(srui_sdk::InputRole::Search)))
    );

    assert_eq!(
        titles(&e, MENU_VIEW),
        [
            "Pause Updates",
            "Refresh Now",
            "Update Interval ›",
            "—",
            "Live",
            "History",
            "History Time ›",
            "—",
            "My Processes Only",
            "All Users",
            "—",
            "As Process Tree",
            "Follow Selected Process",
            "Show User Threads",
            "Show Kernel Threads",
            "—",
            "Sort By ›",
            "Columns ›",
            "Meters ›",
            "Graphs ›",
            "—",
            "Hide Graphs",
            "Hide Inspector",
            "Customize Layout…",
            "—",
            "Show Disks",
            "Show Network",
            "—",
            "Saved Views ›",
        ]
    );
    assert_eq!(
        titles(&e, MV_INTERVAL),
        ["250 ms", "500 ms", "1 s", "2 s", "5 s", "10 s", "30 s", "60 s", "—", "Other…"]
    );
    assert_eq!(
        titles(&e, MV_HISTORY_TIME),
        [
            "Oldest Sample",
            "Earlier Sample",
            "Later Sample",
            "Newest Sample",
            "—",
            "Compare from This Time",
            "Clear Comparison",
        ]
    );
    assert_eq!(titles(&e, MV_SORT), ["PID", "Name", "Resident", "CPU ↓"]);
    assert_eq!(
        titles(&e, MV_COLUMNS),
        [
            "PID",
            "Name",
            "Resident",
            "CPU",
            "—",
            "Restore Default Columns"
        ]
    );
    assert_eq!(
        titles(&e, MV_METERS),
        [
            "CPU",
            "Memory",
            "Swap",
            "Load",
            "Uptime",
            "Processes",
            "—",
            "Hide All Meters",
            "Restore Default Meters",
        ]
    );
    assert_eq!(
        titles(&e, MV_GRAPHS_MENU),
        [
            "CPU",
            "Memory",
            "Disk",
            "Network",
            "—",
            "Restore Default Graphs"
        ]
    );
    assert_eq!(
        titles(&e, MV_SAVED),
        [
            "Default",
            "—",
            "Save as New View…",
            "Rename Active View…",
            "Delete Active View",
            "Restore Default Views",
        ]
    );
    assert_eq!(
        titles(&e, MENU_PROCESS),
        [
            "Find Next",
            "Find Previous",
            "Show Filter Bar",
            "—",
            "Tag or Untag Selected",
            "Tag Selected and Descendants",
            "Clear All Tags",
            "—",
            "Terminate…",
        ]
    );
    // The context menu is the process table's, and the tree's: the same
    // three commands.
    for (menu, collection) in [(CM_TABLE, TABLE), (CM_TREE, TREE)] {
        assert_eq!(e.parent(menu), Some(collection));
        assert_eq!(
            titles(&e, menu),
            ["Tag or Untag", "Tag with Descendants", "—", "Terminate…"]
        );
    }
    // A check item is a Toggle and a command a Button, as a Menu admits.
    for (item, _) in SORT_ITEMS {
        assert_eq!(e.kind(item), TypeRef::TOGGLE);
    }
    assert_eq!(e.kind(MV_PAUSE), TypeRef::BUTTON);

    // The node count: every node of the module exists, and the dashboard
    // adds exactly what it says.
    let nodes = e.nodes();
    for node in NODES {
        assert!(nodes.contains(&node), "{node:?} exists");
    }
    assert_eq!(chrome::NODE_COUNT, 148);
    assert_eq!(
        nodes
            .iter()
            .filter(|node| is_dashboard_node(**node))
            .count(),
        NODE_COUNT
    );
    // With the saved views' 15 nodes, the action controls' 5 and the
    // Live/History view's 16, none of which the dashboard creates.
    assert_eq!(NODE_COUNT, 388);
    assert_eq!(e.session.node_count() - e.before, NODE_COUNT + 15 + 5 + 16);
}

/// window-chrome.md §10 check 1: the content's buttons, by state.
#[test]
fn the_content_holds_nine_buttons_and_eleven_with_the_filter_bar() {
    let mut e = Explorer::start();
    // With a process selected: with none the inspector shows no button
    // (`nothing_selected_is_a_title_and_one_caption_and_disables_what_acts_on_a_process`).
    e.select_process(4410);
    let content_buttons = |e: &Explorer| -> Vec<NodeId> {
        let sheets: Vec<NodeId> = Sheet::ALL.iter().map(|sheet| sheet.node()).collect();
        e.nodes()
            .into_iter()
            .filter(|node| {
                e.kind(*node) == TypeRef::BUTTON
                    && e.under(*node, COLUMN)
                    && e.shown(*node)
                    && !sheets.iter().any(|sheet| e.under(*node, *sheet))
                    && !e.under(*node, CM_TABLE)
                    && !e.under(*node, CM_TREE)
            })
            .collect()
    };
    let mut expected = vec![
        window::GRAPHS_TOGGLE,
        SEARCH_PREVIOUS,
        SEARCH_NEXT,
        TAG_TOGGLE,
        window::INSPECTOR_TERMINATE,
    ];
    expected.extend(Panel::ALL.map(|panel| window::card(panel).info));
    expected.sort();
    let mut shown = content_buttons(&e);
    shown.sort();
    assert_eq!(
        shown, expected,
        "Graphs, four info buttons, Previous, Next, Tag, Terminate…"
    );
    assert_eq!(shown.len(), 9);
    // With the filter bar: Go and Done.
    e.click(MP_FILTER_BAR);
    let mut with_bar = content_buttons(&e);
    with_bar.sort();
    expected.extend([PID_GO, window::FILTER_BAR_DONE]);
    expected.sort();
    assert_eq!(with_bar, expected);
    assert_eq!(e.label(MP_FILTER_BAR), "Hide Filter Bar");
    assert_eq!(
        e.property(window::FILTER_BAR_TOGGLE, PropertyRef::VALUE),
        Some(Value::Bool(true))
    );
    // With the graphs collapsed the four info buttons are not shown.
    e.click(MV_GRAPHS);
    assert_eq!(content_buttons(&e).len(), 11 - 4);
}

/// window-chrome.md §10 check 3 and §7.7: every shortcut of §5 is on one
/// node of the window, a command's on its menu item and a focus shortcut on
/// its field or collection; no shell control keeps one.
#[test]
fn every_shortcut_is_on_its_menu_item_or_its_field_and_on_nothing_else() {
    let mut e = Explorer::start();
    let mut expected: Vec<(NodeId, String)> = SHORTCUTS
        .iter()
        .map(|(item, _, shortcut)| (*item, shortcut.to_string()))
        .chain(
            FOCUS_SHORTCUTS
                .iter()
                .map(|(node, shortcut)| (*node, shortcut.to_string())),
        )
        .collect();
    expected.sort();
    let held = |e: &Explorer| -> Vec<(NodeId, String)> {
        let sheets: Vec<NodeId> = Sheet::ALL.iter().map(|sheet| sheet.node()).collect();
        let mut held: Vec<(NodeId, String)> = e
            .nodes()
            .into_iter()
            // A sheet's Return and Escape are its own (§7.7).
            .filter(|node| !sheets.iter().any(|sheet| e.under(*node, *sheet)))
            .filter_map(|node| match e.property(node, PropertyRef::SHORTCUT) {
                Some(Value::String(shortcut)) => Some((node, shortcut)),
                _ => None,
            })
            .collect();
        held.sort();
        held
    };
    assert_eq!(held(&e), expected);
    // Each is the one §5 names, and each command's item is in a menu-bar
    // menu, where AppKit shows it and fires it whatever page is shown.
    let words: Vec<&str> = expected
        .iter()
        .map(|(_, shortcut)| shortcut.as_str())
        .collect();
    for shortcut in [
        "primary+alt+p",
        "primary+r",
        "primary+alt+f",
        "primary+alt+u",
        "primary+f",
        "primary+g",
        "primary+shift+g",
        "primary+1",
        "primary+2",
        "primary+3",
        "primary+4",
        "primary+alt+r",
        "primary+shift+f",
        "primary+t",
        "primary+shift+t",
        "primary+shift+d",
        "primary+l",
        "primary+i",
        "primary+alt+i",
        "primary+alt+n",
    ] {
        assert_eq!(
            words.iter().filter(|word| **word == shortcut).count(),
            1,
            "{shortcut}"
        );
    }
    assert_eq!(words.len(), 20, "this design adds no shortcut");
    for (item, control, _) in SHORTCUTS {
        assert!(
            e.under(item, MENU_VIEW) || e.under(item, MENU_PROCESS),
            "{item:?} is a menu-bar item"
        );
        assert_ne!(e.kind(item), TypeRef::MENU);
        assert_eq!(e.property(control, PropertyRef::SHORTCUT), None);
    }
    // Command-L follows the collection that shows the processes, as it
    // always did: the tree's while the tree is shown.
    e.flip(MV_TREE);
    assert!(e.checked(MV_TREE));
    let mut in_tree = expected.clone();
    for entry in &mut in_tree {
        if entry.0 == TABLE {
            entry.0 = TREE;
        }
    }
    in_tree.sort();
    assert_eq!(held(&e), in_tree);
    // The sheets' default and cancel buttons carry the bare dialog keys.
    for (button, key) in [
        (CUSTOMIZE_DONE, "escape"),
        (ACTION_PREPARE, "return"),
        (TERMINATE_CANCEL, "escape"),
        (VIEW_NAME_SAVE, "return"),
        (VIEW_NAME_CANCEL, "escape"),
        (INTERVAL_OK, "return"),
        (INTERVAL_CANCEL, "escape"),
    ] {
        assert_eq!(
            e.property(button, PropertyRef::SHORTCUT),
            Some(Value::String(key.into())),
            "{button:?}"
        );
    }
    for panel in Panel::ALL {
        assert_eq!(
            e.property(window::about(panel).done, PropertyRef::SHORTCUT),
            Some(Value::String("return".into()))
        );
    }
}

/// window-chrome.md §10 check 5: showing or hiding the graphs is one
/// transaction that sets one `visibility` and nothing structural, from each
/// of its three controls, and all three then say the same; the two Inspector
/// controls and the two filter bar controls likewise.
#[test]
fn the_graphs_the_inspector_and_the_filter_bar_controls_stay_in_step() {
    let mut e = Explorer::start();
    let state = |e: &Explorer| {
        (
            e.label(window::GRAPHS_TOGGLE),
            e.checked(TB_GRAPHS),
            e.label(MV_GRAPHS),
            e.property(window::GRAPH_BAND, PropertyRef::VISIBILITY),
        )
    };
    let shown = (
        "Hide graphs".to_string(),
        true,
        "Hide Graphs".to_string(),
        visible(),
    );
    let hidden = (
        "Show graphs".to_string(),
        false,
        "Show Graphs".to_string(),
        collapsed(),
    );
    assert_eq!(state(&e), shown);
    let controls: [(&str, Press); 3] = [
        ("the disclosure button", |e| e.click(window::GRAPHS_TOGGLE)),
        ("the toolbar toggle", |e| e.flip(TB_GRAPHS)),
        ("the View menu", |e| e.click(MV_GRAPHS)),
    ];
    for (name, press) in controls {
        for expected in [&hidden, &shown] {
            let revision = e.session.current_revision();
            press(&mut e);
            let transactions = e.transactions_since(revision);
            assert_eq!(transactions.len(), 1, "{name}: one transaction");
            assert!(
                transactions[0]
                    .iter()
                    .all(|operation| matches!(operation, Operation::SetProperty { .. })),
                "{name}: nothing structural: {:?}",
                transactions[0]
            );
            let visibilities: Vec<&Operation> = transactions[0]
                .iter()
                .filter(|operation| {
                    matches!(
                        operation,
                        Operation::SetProperty { property, .. } if *property == PropertyRef::VISIBILITY
                    )
                })
                .collect();
            assert!(
                matches!(
                    visibilities.as_slice(),
                    [Operation::SetProperty { id, .. }] if *id == window::GRAPH_BAND
                ),
                "{name}: one visibility, the band's: {visibilities:?}"
            );
            assert_eq!(&state(&e), expected, "{name}");
        }
    }

    // The inspector: the toolbar toggle and the View menu.
    let inspectors = [
        window::PROCESS_INSPECTOR,
        window::device_page(Panel::Disk).unwrap().inspector,
        window::device_page(Panel::Network).unwrap().inspector,
    ];
    let inspector = |e: &Explorer| {
        (
            e.checked(TB_INSPECTOR),
            e.label(MV_INSPECTOR),
            inspectors.map(|node| e.property(node, PropertyRef::VISIBILITY) == visible()),
        )
    };
    assert_eq!(
        inspector(&e),
        (true, "Hide Inspector".to_string(), [true; 3])
    );
    let controls: [(&str, Press); 2] = [
        ("the toolbar toggle", |e| e.flip(TB_INSPECTOR)),
        ("the View menu", |e| e.click(MV_INSPECTOR)),
    ];
    for (name, press) in controls {
        let revision = e.session.current_revision();
        press(&mut e);
        assert_eq!(e.transactions_since(revision).len(), 1, "{name}");
        assert_eq!(
            inspector(&e),
            (false, "Show Inspector".to_string(), [false; 3]),
            "{name}"
        );
        press(&mut e);
        assert_eq!(
            inspector(&e),
            (true, "Hide Inspector".to_string(), [true; 3]),
            "{name}"
        );
    }

    // The filter bar: its toggle, its Done and the Process menu.
    let bar = |e: &Explorer| {
        (
            e.checked(window::FILTER_BAR_TOGGLE),
            e.label(MP_FILTER_BAR),
            e.property(window::FILTER_BAR, PropertyRef::VISIBILITY) == visible(),
        )
    };
    assert_eq!(bar(&e), (false, "Show Filter Bar".to_string(), false));
    e.click(MP_FILTER_BAR);
    assert_eq!(bar(&e), (true, "Hide Filter Bar".to_string(), true));
    e.click(window::FILTER_BAR_DONE);
    assert_eq!(bar(&e), (false, "Show Filter Bar".to_string(), false));
    e.flip(window::FILTER_BAR_TOGGLE);
    assert_eq!(bar(&e), (true, "Hide Filter Bar".to_string(), true));
    e.click(MP_FILTER_BAR);
    assert_eq!(bar(&e), (false, "Show Filter Bar".to_string(), false));
}

/// A check item or a choice the user just changed already shows what was
/// asked, so the server sends the value it holds when the change is
/// repeated or refused (§6.3): choosing the checked item of a one-of-many
/// group leaves it checked, in the store and on the wire.
#[test]
fn a_repeated_or_refused_choice_is_put_back() {
    let mut e = Explorer::start();
    let sent = |e: &Explorer, revision: u64, node: NodeId| -> Vec<Value> {
        e.transactions_since(revision)
            .into_iter()
            .flatten()
            .filter_map(|operation| match operation {
                Operation::SetProperty {
                    id,
                    property,
                    value,
                } if id == node && property == PropertyRef::VALUE => Some(value),
                _ => None,
            })
            .collect()
    };
    // Live is chosen; the user picks Live again: a client now shows it
    // unchecked and reports false.
    assert!(e.checked(MV_LIVE));
    let revision = e.session.current_revision();
    e.flip(MV_LIVE);
    assert_eq!(sent(&e, revision, MV_LIVE), [Value::Bool(true)]);
    assert!(e.checked(MV_LIVE) && !e.checked(MV_HISTORY));
    // The interval in force, chosen again.
    let revision = e.session.current_revision();
    e.flip(MV_INTERVAL_1000);
    assert_eq!(sent(&e, revision, MV_INTERVAL_1000), [Value::Bool(true)]);
    // The sort key chosen again reverses the order and stays checked.
    assert_eq!(e.label(MV_SORT_CPU), "CPU ↓");
    let revision = e.session.current_revision();
    e.flip(MV_SORT_CPU);
    assert_eq!(e.label(MV_SORT_CPU), "CPU ↑");
    assert_eq!(sent(&e, revision, MV_SORT_CPU), [Value::Bool(true)]);
    // The last shown column cannot be hidden: its item is disabled, and a
    // report that arrives all the same is put back.
    for item in [MV_COLUMN_NAME, MV_COLUMN_RESIDENT, MV_COLUMN_CPU] {
        e.flip(item);
        assert!(!e.checked(item));
    }
    assert!(!e.enabled(MV_COLUMN_PID) && !e.enabled(COLUMN_TOGGLE_PID));
    // A segment chosen again, and a choice that names nothing.
    let revision = e.session.current_revision();
    e.choose(TB_SCOPE, SCOPE_ALL);
    assert_eq!(sent(&e, revision, TB_SCOPE), [Value::ItemId(SCOPE_ALL)]);
    assert_eq!(e.chosen(TB_SCOPE), Some(SCOPE_ALL.get()));
    // A user typed into the User field: neither segment is the scope.
    e.type_text(OWNER_INPUT, "srui");
    assert_eq!(e.chosen(TB_SCOPE), None);
    assert!(!e.checked(MV_MINE) && !e.checked(MV_ALL));
    e.type_text(OWNER_INPUT, "");
    assert_eq!(e.chosen(TB_SCOPE), Some(SCOPE_ALL.get()));
}

/// window-chrome.md §5.4 and §10: each sheet opens, applies and cancels
/// with no effect on cancel; a window presents one at a time; and every
/// line of a sheet has a width to wrap at.
#[test]
fn each_sheet_opens_applies_and_cancels_with_no_effect_on_cancel() {
    let mut e = Explorer::start();
    e.select_process(4410);
    // The sheet the server holds as presented, which is the one `Dialog`
    // the store presents.
    let presented = |e: &Explorer| -> Vec<Sheet> {
        let held = lock_view(&e.view)
            .dashboard()
            .and_then(|dashboard| dashboard.sheet());
        let mut nodes: Vec<NodeId> = Sheet::ALL
            .into_iter()
            .filter(|sheet| e.presented(*sheet))
            .map(Sheet::node)
            .collect();
        nodes.dedup();
        assert_eq!(nodes, held.map(Sheet::node).into_iter().collect::<Vec<_>>());
        held.into_iter().collect()
    };
    assert!(presented(&e).is_empty());

    // Update Interval › Other…: Cancel keeps the interval and puts the
    // field back; a refused value keeps the sheet with its reason; an
    // accepted one applies and closes.
    let before = e.effect();
    e.click(MV_INTERVAL_OTHER);
    assert_eq!(presented(&e), [Sheet::Interval]);
    assert_eq!(
        e.children(INTERVAL)[..3],
        [INTERVAL_HEADING, INTERVAL_INPUT, SAMPLING_STATUS]
    );
    assert_eq!(e.text(INTERVAL_HEADING), INTERVAL_TITLE);
    // One sheet at a time: another command's sheet is not presented.
    e.click(MV_CUSTOMIZE);
    assert_eq!(presented(&e), [Sheet::Interval]);
    e.type_text(INTERVAL_INPUT, "30000");
    e.click(INTERVAL_CANCEL);
    assert!(presented(&e).is_empty());
    assert_eq!(
        difference(&e.effect(), &before),
        None,
        "Cancel changed nothing"
    );
    e.click(MV_INTERVAL_OTHER);
    e.type_text(INTERVAL_INPUT, "10");
    e.click(INTERVAL_OK);
    assert_eq!(
        presented(&e),
        [Sheet::Interval],
        "a refused interval keeps the sheet"
    );
    assert!(
        e.text(SAMPLING_STATUS).contains("50"),
        "the refusal is today's: {}",
        e.text(SAMPLING_STATUS)
    );
    assert!(e.checked(MV_INTERVAL_1000));
    e.type_text(INTERVAL_INPUT, "750");
    e.click(INTERVAL_OK);
    assert!(presented(&e).is_empty());
    assert_eq!(
        lock_view(&e.view).sampling().interval(),
        Duration::from_millis(750)
    );
    // No preset is the interval now: none is checked.
    for (item, _, _) in INTERVAL_PRESETS {
        assert!(!e.checked(item));
    }
    e.flip(MV_INTERVAL_1000);
    assert!(e.checked(MV_INTERVAL_1000));
    assert_eq!(
        e.property(INTERVAL_INPUT, PropertyRef::VALUE),
        Some(Value::from("1000"))
    );

    // Save as New View…: Cancel saves nothing; an empty or a taken name is
    // refused in the sheet; a new name saves and closes. Rename likewise.
    let before = e.effect();
    e.click(MV_SAVED_SAVE);
    assert_eq!(presented(&e), [Sheet::ViewName(NameUse::Save)]);
    assert_eq!(e.label(VIEW_NAME), "Save as New View");
    assert_eq!(e.text(VIEW_NAME_HEADING), "Save as New View");
    assert_eq!(
        e.children(VIEW_NAME)[..3],
        [VIEW_NAME_HEADING, SAVED_VIEW_NAME_INPUT, SAVED_VIEWS_STATUS]
    );
    e.type_text(SAVED_VIEW_NAME_INPUT, "Scratch");
    e.click(VIEW_NAME_CANCEL);
    assert!(presented(&e).is_empty());
    assert_eq!(
        difference(&e.effect(), &before),
        None,
        "Cancel saved nothing"
    );
    e.click(MV_SAVED_SAVE);
    e.click(VIEW_NAME_SAVE);
    assert_eq!(presented(&e), [Sheet::ViewName(NameUse::Save)]);
    assert!(e
        .text(SAVED_VIEWS_STATUS)
        .contains("Type a view name first"));
    e.type_text(SAVED_VIEW_NAME_INPUT, "Default");
    e.click(VIEW_NAME_SAVE);
    assert_eq!(presented(&e), [Sheet::ViewName(NameUse::Save)]);
    assert!(e.text(SAVED_VIEWS_STATUS).contains("exists"));
    e.type_text(SAVED_VIEW_NAME_INPUT, "Busy");
    e.click(VIEW_NAME_SAVE);
    assert!(presented(&e).is_empty());
    assert_eq!(titles(&e, MV_SAVED)[..2], ["Default", "Busy"]);
    assert!(e.checked(MV_SAVED_2) && !e.checked(MV_SAVED_1));
    assert_eq!(e.chosen(TB_SAVED_VIEW), Some(saved_item(1).get()));
    e.click(MV_SAVED_RENAME);
    assert_eq!(presented(&e), [Sheet::ViewName(NameUse::Rename)]);
    assert_eq!(e.label(VIEW_NAME), "Rename Active View");
    assert_eq!(e.text(VIEW_NAME_HEADING), "Rename Active View");
    e.type_text(SAVED_VIEW_NAME_INPUT, "Busiest");
    e.click(VIEW_NAME_SAVE);
    assert!(presented(&e).is_empty());
    assert_eq!(titles(&e, MV_SAVED)[..2], ["Default", "Busiest"]);
    e.click(MV_SAVED_DELETE);
    assert_eq!(titles(&e, MV_SAVED)[..2], ["Default", "—"]);
    assert_eq!(
        e.chosen(TB_SAVED_VIEW),
        None,
        "no view is active after a delete"
    );
    e.choose(TB_SAVED_VIEW, saved_item(0));
    assert_eq!(e.chosen(TB_SAVED_VIEW), Some(saved_item(0).get()));

    // Terminate…: the selected process, today's status line, Cancel and
    // Prepare Dry Run (default). Cancel discards a prepared request.
    let before = e.effect();
    e.click(TB_TERMINATE);
    assert_eq!(presented(&e), [Sheet::Terminate]);
    assert_eq!(
        e.text(TERMINATE_TARGET),
        "Dry run: terminate rdash-busy (PID 4410)?"
    );
    assert!(e
        .text(window::TERMINATE_NOTE)
        .starts_with("A dry run comes first"));
    assert_eq!(e.label(ACTION_PREPARE), PREPARE_TITLE);
    assert_eq!(e.label(TERMINATE_CANCEL), "Cancel");
    // The idle status line says what the note above it says: not shown
    // until it says more (PX-073-G15).
    assert!(e.text(ACTIONS_STATUS).contains("nothing is ever sent"));
    assert!(!e.shown(ACTIONS_STATUS));
    e.click(ACTION_PREPARE);
    // The status keeps its published text; the sheet does not show it
    // while the request waits (`a_prepared_request_is_a_title_one_question_and_one_deadline`).
    assert!(e.text(ACTIONS_STATUS).starts_with("Prepared #1"));
    assert!(!e.shown(ACTIONS_STATUS));
    // The confirmation is in the sheet, under the two status lines.
    let body = e.children(TERMINATE_BODY);
    assert_eq!(body[..2], [ACTIONS_STATUS, ACTIONS_OBSERVED]);
    assert_eq!(body.len(), 3, "a prepared request's confirmation: {body:?}");
    // The question is in the body and its Confirm button in the button
    // row, right of Cancel, where Prepare was (PX-073-G15): Prepare gives
    // its place while a request waits, so Return never confirms.
    assert_eq!(e.kind(body[2]), TypeRef::COLUMN);
    let panel = e.children(body[2]);
    assert_eq!(panel.len(), 1);
    assert_eq!(e.kind(panel[0]), TypeRef::TEXT);
    let buttons = e.children(TERMINATE_BUTTONS);
    assert_eq!(
        buttons[..3],
        [TERMINATE_SPACER, TERMINATE_CANCEL, ACTION_PREPARE]
    );
    assert_eq!(buttons.len(), 4, "{buttons:?}");
    assert_eq!(e.kind(buttons[3]), TypeRef::BUTTON);
    assert_eq!(e.label(buttons[3]), "Confirm Dry Run");
    // The question in the body names the process.
    assert!(e.text(panel[0]).contains("PID 4410"));
    assert_eq!(e.property(buttons[3], PropertyRef::SHORTCUT), None);
    assert!(!e.shown(ACTION_PREPARE) && e.enabled(ACTION_CANCEL));
    e.click(TERMINATE_CANCEL);
    assert!(presented(&e).is_empty());
    assert_eq!(
        e.children(TERMINATE_BODY).len(),
        2,
        "the request was discarded"
    );
    assert_eq!(e.children(TERMINATE_BUTTONS).len(), 3, "and its Confirm");
    assert_eq!(
        e.property(ACTION_PREPARE, PropertyRef::VISIBILITY),
        visible()
    );
    // What stays is today's own line saying a request was cancelled, as
    // the shell's Cancel leaves it; nothing else changed.
    let changed: Vec<String> = before
        .lines()
        .zip(e.effect().lines())
        .filter(|(was, now)| was != now)
        .map(|(_, now)| now.split(' ').next().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        changed,
        [ACTIONS_STATUS.get().to_string()],
        "only the status line"
    );
    // Confirmed in the sheet, the dry run's outcome is stated there and
    // Cancel reads Done.
    e.click(MP_TERMINATE);
    e.click(ACTION_PREPARE);
    let confirm = e.children(TERMINATE_BUTTONS)[3];
    e.click(confirm);
    assert_eq!(presented(&e), [Sheet::Terminate]);
    assert_eq!(e.label(TERMINATE_CANCEL), "Done");
    assert_eq!(e.children(TERMINATE_BODY).len(), 2);
    assert!(
        e.text(ACTIONS_STATUS).to_lowercase().contains("dry run"),
        "{}",
        e.text(ACTIONS_STATUS)
    );
    e.click(TERMINATE_CANCEL);
    assert!(presented(&e).is_empty());
    // Opened again it reads Cancel again.
    e.click(window::INSPECTOR_TERMINATE);
    assert_eq!(e.label(TERMINATE_CANCEL), "Cancel");
    e.click(TERMINATE_CANCEL);

    // Customize Layout…: a list per section, the selected row's controls,
    // Done. Opening, choosing a list, selecting a row and closing change
    // nothing.
    let before = e.effect();
    e.click(MV_CUSTOMIZE);
    assert_eq!(presented(&e), [Sheet::Customize]);
    let rows = |e: &Explorer| -> Vec<Vec<String>> {
        e.session.with_store(|store| {
            store
                .get_model(CUSTOMIZE_MODEL)
                .unwrap()
                .items
                .values()
                .map(|item| match &item.value {
                    Value::List(cells) => cells
                        .iter()
                        .map(|cell| cell.as_string().unwrap_or_default().to_string())
                        .collect(),
                    other => panic!("{other:?}"),
                })
                .collect()
        })
    };
    let cells = |rows: &[[&str; 3]]| -> Vec<Vec<String>> {
        rows.iter()
            .map(|row| row.iter().map(|cell| cell.to_string()).collect())
            .collect()
    };
    assert_eq!(
        rows(&e),
        cells(&[
            ["CPU", "Shown", "Bar"],
            ["Memory", "Shown", "Bar"],
            ["Swap", "Shown", "Bar"],
            ["Load", "Shown", "Text"],
            ["Uptime", "Shown", "Text"],
            ["Processes", "Shown", "Text"],
        ])
    );
    // Nothing is selected: the row controls are disabled.
    for control in [
        CUSTOMIZE_SHOWN,
        CUSTOMIZE_UP,
        CUSTOMIZE_DOWN,
        CUSTOMIZE_STYLE,
    ] {
        assert!(!e.enabled(control), "{control:?}");
    }
    e.choose(CUSTOMIZE_SECTION, Section::Graphs.item());
    assert_eq!(
        rows(&e),
        cells(&[
            ["CPU", "Shown", ""],
            ["Memory", "Shown", ""],
            ["Disk", "Shown", ""],
            ["Network", "Shown", ""],
        ])
    );
    assert_eq!(
        e.property(CUSTOMIZE_STYLE, PropertyRef::VISIBILITY),
        collapsed()
    );
    e.select(CUSTOMIZE_TABLE, Item::Graph(Panel::Disk).item());
    assert!(e.checked(CUSTOMIZE_SHOWN) && e.enabled(CUSTOMIZE_UP) && e.enabled(CUSTOMIZE_DOWN));
    // A row of another list is not a selection of this one.
    e.select(
        CUSTOMIZE_TABLE,
        Item::Meter(srui_process_explorer::meters::Meter::Cpu).item(),
    );
    assert!(!e.enabled(CUSTOMIZE_UP));
    e.click(CUSTOMIZE_DONE);
    assert!(presented(&e).is_empty());
    assert_eq!(
        difference(&e.effect(), &before),
        None,
        "looking changed nothing"
    );
    // Used: the Disk card moves up and is hidden; the list and the band
    // follow; Restore Defaults puts both back.
    e.click(MV_CUSTOMIZE);
    e.select(CUSTOMIZE_TABLE, Item::Graph(Panel::Disk).item());
    e.click(CUSTOMIZE_UP);
    assert_eq!(rows(&e)[1], ["Disk", "Shown", ""]);
    assert_eq!(e.children(window::GRAPH_BAND)[1], Panel::Disk.ids().column);
    // The moved row is still the selected one.
    assert!(e.enabled(CUSTOMIZE_UP));
    e.flip(CUSTOMIZE_SHOWN);
    assert!(!e.checked(CUSTOMIZE_SHOWN) && !e.checked(MV_GRAPH_DISK));
    assert!(rows(&e).contains(&vec![
        "Disk".to_string(),
        "Hidden".to_string(),
        String::new()
    ]));
    assert!(e.enabled(CUSTOMIZE_RESTORE));
    e.click(CUSTOMIZE_RESTORE);
    assert_eq!(rows(&e)[2], ["Disk", "Shown", ""]);
    assert!(!e.enabled(CUSTOMIZE_RESTORE) && e.checked(MV_GRAPH_DISK));
    // A meter's style: Bar or Text, for a meter that has a bar.
    e.choose(CUSTOMIZE_SECTION, Section::Meters.item());
    e.select(
        CUSTOMIZE_TABLE,
        Item::Meter(srui_process_explorer::meters::Meter::Cpu).item(),
    );
    assert_eq!(e.chosen(CUSTOMIZE_STYLE), Some(STYLE_BAR.get()));
    e.choose(CUSTOMIZE_STYLE, STYLE_TEXT);
    assert_eq!(rows(&e)[0], ["CPU", "Shown", "Text"]);
    assert_eq!(e.chosen(CUSTOMIZE_STYLE), Some(STYLE_TEXT.get()));
    // Choosing the style in force changes nothing.
    let revision = e.session.current_revision();
    e.choose(CUSTOMIZE_STYLE, STYLE_TEXT);
    assert!(e.transactions_since(revision).iter().flatten().all(
        |operation| matches!(operation, Operation::SetProperty { id, .. } if *id == CUSTOMIZE_STYLE)
    ));
    e.select(
        CUSTOMIZE_TABLE,
        Item::Meter(srui_process_explorer::meters::Meter::Load).item(),
    );
    assert!(!e.enabled(CUSTOMIZE_STYLE), "Load has no bar");
    assert_eq!(e.chosen(CUSTOMIZE_STYLE), None);
    e.click(CUSTOMIZE_RESTORE);
    e.click(CUSTOMIZE_DONE);

    // About the figures: Done.
    e.click(window::card(Panel::Memory).info);
    assert_eq!(presented(&e), [Sheet::About(Panel::Memory)]);
    e.click(window::about(Panel::Memory).done);
    assert!(presented(&e).is_empty());
}

/// Every line of every sheet has a width to wrap at (a sheet is otherwise
/// as wide as its longest line), a prepared request's question included.
#[test]
fn every_line_of_a_sheet_wraps_at_the_sheets_width() {
    let mut e = Explorer::start();
    e.select_process(4410);
    e.click(TB_TERMINATE);
    e.click(ACTION_PREPARE);
    let sheets: Vec<NodeId> = e
        .children(COLUMN)
        .into_iter()
        .filter(|node| e.kind(*node) == TypeRef::DIALOG)
        .collect();
    assert_eq!(sheets.len(), 8);
    let mut lines = 0;
    for node in e.nodes() {
        let kind = e.kind(node);
        if !(kind == TypeRef::TEXT || kind == TypeRef::RICH_TEXT)
            || !sheets.iter().any(|sheet| e.under(node, *sheet))
        {
            continue;
        }
        match e.property(node, PropertyRef::MAXIMUM_SIZE) {
            Some(Value::Size(size)) => assert!(
                size.width > 200.0 && size.width <= SHEET_TEXT_WIDTH,
                "{node:?}: {size:?}"
            ),
            other => panic!(
                "{node:?} ({}) has no width to wrap at: {other:?}",
                e.text(node)
            ),
        }
        lines += 1;
    }
    assert!(lines >= 15, "{lines} lines in sheets");
    // And every sheet has the same least width, so a sheet of one field is
    // not narrower than one of wrapped lines.
    for sheet in sheets {
        assert_eq!(
            e.property(sheet, PropertyRef::MINIMUM_SIZE),
            Some(Value::Size(srui_sdk::Size::new(SHEET_WIDTH, 0.0))),
            "{sheet:?}"
        );
    }
}

/// A command whose shell control does not exist is collapsed, never absent:
/// without `--actions`, a settings file or the process history the tree has
/// the same nodes, and Terminate…, the saved views and Live/History are not
/// shown.
#[test]
fn an_item_without_its_feature_is_collapsed_not_missing() {
    let session = Arc::new(Session::mint());
    let mut source = HostFixtureSource::default();
    let (view, _) = ProcessView::start(&session, &mut source).unwrap();
    let view: SharedView = Arc::new(Mutex::new(view));
    install_dashboard(&session, &view).unwrap();
    let property = |node: NodeId, property: PropertyRef| {
        session.with_store(|store| {
            store
                .get_node(node)
                .unwrap_or_else(|| panic!("{node:?} exists"))
                .get_property(property)
                .cloned()
        })
    };
    for item in [
        TB_TERMINATE,
        MP_TERMINATE,
        CT_TERMINATE,
        CR_TERMINATE,
        window::INSPECTOR_TERMINATE,
        TB_SAVED_VIEW,
        MV_SAVED,
        TB_MODE,
        MV_LIVE,
        MV_HISTORY,
        MV_HISTORY_TIME,
    ] {
        assert_eq!(
            property(item, PropertyRef::VISIBILITY),
            collapsed(),
            "{item:?}"
        );
    }
    // What needs no feature is there and enabled.
    for item in [TB_PAUSE, MV_PAUSE, TB_TAG, MV_SORT_CPU, MV_CUSTOMIZE] {
        assert_ne!(
            property(item, PropertyRef::VISIBILITY),
            collapsed(),
            "{item:?}"
        );
    }
    for node in NODES {
        assert!(
            session.with_store(|store| store.get_node(node).is_some()),
            "{node:?}"
        );
    }
    // History and the pages that need a feature have no tab.
    for page in [
        window::PAGE_HISTORY,
        window::PAGE_ALERTS,
        window::PAGE_EXPLANATIONS,
    ] {
        assert_eq!(property(page, PropertyRef::VISIBILITY), collapsed());
    }
}

/// The pages: ⌥⌘I and ⌥⌘N's commands show the Disks and the Network page
/// (the server sets the `Tabs`' `value`), and History has a tab, and is
/// shown, exactly while History is chosen.
#[test]
fn the_page_commands_select_a_page_and_history_has_a_tab_only_while_chosen() {
    let mut e = Explorer::start();
    let page = |e: &Explorer| e.chosen(window::PAGES).map(NodeId::new);
    assert_eq!(page(&e), Some(window::PAGE_PROCESSES));
    let revision = e.session.current_revision();
    e.click(MV_DISKS);
    assert_eq!(page(&e), Some(window::PAGE_DISKS));
    let transactions = e.transactions_since(revision);
    assert_eq!(transactions.len(), 1);
    assert!(transactions[0]
        .iter()
        .all(|operation| matches!(operation, Operation::SetProperty { .. })));
    assert!(e.text(window::STATUS_LEFT).contains("devices"));
    e.click(MV_NETWORK);
    assert_eq!(page(&e), Some(window::PAGE_NETWORK));
    // History: its page gets a tab and is shown; the view's own table and
    // time buttons are on it, and the shell's Live and History buttons are
    // not shown anywhere.
    assert_eq!(
        e.property(window::PAGE_HISTORY, PropertyRef::VISIBILITY),
        collapsed()
    );
    e.choose(TB_MODE, MODE_HISTORY);
    assert_eq!(
        e.property(window::PAGE_HISTORY, PropertyRef::VISIBILITY),
        visible()
    );
    assert_eq!(page(&e), Some(window::PAGE_HISTORY));
    assert!(e.checked(MV_HISTORY) && !e.checked(MV_LIVE));
    assert_eq!(e.chosen(TB_MODE), Some(MODE_HISTORY.get()));
    assert!(e.under(
        srui_process_explorer::history_view::HISTORY_TABLE,
        window::PAGE_HISTORY
    ));
    assert!(e.shown(srui_process_explorer::history_view::HISTORY_TABLE));
    assert!(e.under(HISTORY_LIVE, window::PARKED) && e.under(HISTORY_SHOW, window::PARKED));
    assert!(e
        .text(window::STATUS_LEFT)
        .contains("showing recorded history"));
    // Every process action is off while History is shown: Terminate… is
    // disabled everywhere, exactly as Prepare is.
    assert!(!e.enabled(ACTION_PREPARE));
    for item in TERMINATE_ITEMS {
        assert!(!e.enabled(item), "{item:?}");
        // The reason is the item's help, as it is Prepare's.
        assert_eq!(e.help(item), e.help(ACTION_PREPARE), "{item:?}");
    }
    assert!(!e.enabled(window::INSPECTOR_TERMINATE));
    // A user may look at another page meanwhile; a page with no tab is
    // refused.
    e.show_page(Page::Processes);
    assert_eq!(page(&e), Some(window::PAGE_PROCESSES));
    // Live: the tab goes and the processes are shown.
    e.show_page(Page::History);
    e.flip(MV_LIVE);
    assert_eq!(
        e.property(window::PAGE_HISTORY, PropertyRef::VISIBILITY),
        collapsed()
    );
    assert_eq!(page(&e), Some(window::PAGE_PROCESSES));
    assert!(e.enabled(TB_MODE) && e.checked(MV_LIVE));
    e.show_page(Page::History);
    assert_eq!(
        page(&e),
        Some(window::PAGE_PROCESSES),
        "History has no tab in Live"
    );
}

/// Today's rule, across the two ways srtop is started: over the same
/// commands, every control the shell publishes without `--dashboard` has
/// the same label, value and enabled state where it is published with it
/// (not shown, as the state the window's commands mirror), so the window's
/// items follow today's controls and not a copy of their rules.
#[test]
fn the_shells_controls_say_the_same_with_and_without_the_window() {
    let (mut window, mut shell) = (Explorer::start(), Explorer::shell());
    let script = [
        Do::Select(4410),
        Do::Click(TAG_TOGGLE),
        Do::Click(SORT_CPU),
        Do::Click(COLUMN_TOGGLE_NAME),
        Do::Click(METER_LATER_CPU),
        Do::Click(METER_MODE_MEMORY),
        Do::Type(SEARCH_INPUT, "rdash"),
        Do::Click(SEARCH_NEXT),
        Do::Click(OWNER_MINE),
        Do::Flip(FOLLOW_TOGGLE),
        Do::Flip(USER_THREADS_TOGGLE),
        Do::Click(ACTION_PREPARE),
        Do::Click(SAMPLING_PAUSE),
        Do::Type(SAVED_VIEW_NAME_INPUT, "Other"),
        Do::Click(SAVED_VIEW_CREATE),
        Do::Click(HISTORY_SHOW),
    ];
    // The window opens by CPU and the shell by PID (PX-073-G17): the same
    // order first.
    window.click(SORT_NAME);
    shell.click(SORT_NAME);
    let mut compared = 0;
    for (index, step) in script.into_iter().enumerate() {
        window.act(step);
        shell.act(step);
        for node in shell.nodes() {
            let kind = shell.kind(node);
            // With the dashboard the process history keeps no host summary
            // (the CPU and Memory cards keep the host's figures, PX-090), so
            // what History can step through differs by design.
            let history_time = [
                srui_process_explorer::history_view::HISTORY_OLDEST,
                srui_process_explorer::history_view::HISTORY_EARLIER,
                srui_process_explorer::history_view::HISTORY_LATER,
                srui_process_explorer::history_view::HISTORY_NEWEST,
                srui_process_explorer::history_view::COMPARE_MARK,
                srui_process_explorer::history_view::COMPARE_CLEAR,
            ];
            if !(kind == TypeRef::BUTTON || kind == TypeRef::TOGGLE)
                || node.get() >= srui_process_explorer::actions::PANEL_RANGE_START
                || history_time.contains(&node)
            {
                continue;
            }
            for property in [PropertyRef::ENABLED, PropertyRef::VALUE, PropertyRef::LABEL] {
                // The Terminate sheet's default button has the sheet's title
                // for it.
                // And the inspector's Tag button says Tag or Untag.
                if (node == ACTION_PREPARE || node == TAG_TOGGLE) && property == PropertyRef::LABEL
                {
                    continue;
                }
                assert_eq!(
                    window.property(node, property),
                    shell.property(node, property),
                    "step {index} {step:?}: {node:?} {property:?}"
                );
                compared += 1;
            }
        }
    }
    assert!(compared > 3000, "{compared} properties compared");
}

/// §6.2: the filter bar keeps Go to PID with its field, and says there what
/// the shell said on its search status line: why a PID was not selected.
#[test]
fn the_filter_bar_says_why_a_pid_was_not_selected() {
    let mut e = Explorer::start();
    assert_eq!(e.parent(FILTER_BAR_STATUS), Some(window::FILTER_BAR));
    assert_eq!(e.text(FILTER_BAR_STATUS), "", "nothing is searched");
    e.click(MP_FILTER_BAR);
    e.type_text(PID_INPUT, "abc");
    assert_eq!(e.text(FILTER_BAR_STATUS), "PID field: digits only");
    assert!(!e.enabled(PID_GO));
    e.type_text(PID_INPUT, "7");
    e.click(PID_GO);
    assert_eq!(e.text(FILTER_BAR_STATUS), "no shown process has PID 7");
    e.type_text(PID_INPUT, "4421");
    e.click(PID_GO);
    let found = e.text(FILTER_BAR_STATUS);
    assert!(
        found.contains("PID 4421") && found.contains("found at row"),
        "{found}"
    );
    assert!(found.chars().count() <= window::MAX_VISIBLE_TEXT_CHARS);
    // It is the shell's own line, without its "Search: " label.
    assert_eq!(format!("Search: {found}"), e.text(SEARCH_STATUS));
}

#[test]
#[ignore = "prints the window's tree: cargo test --test window_commands_test zz_dump -- --ignored --nocapture"]
fn zz_dump() {
    let mut e = Explorer::start();
    e.select_process(4410);
    fn visit(e: &Explorer, node: NodeId, depth: usize) {
        let (kind, props) = e.session.with_store(|store| {
            let n = store.get_node(node).unwrap();
            let mut props = Vec::new();
            for (name, p) in [
                ("label", PropertyRef::LABEL),
                ("text", TEXT),
                ("enabled", PropertyRef::ENABLED),
                ("value", PropertyRef::VALUE),
                ("items", PropertyRef::ITEMS),
                ("shortcut", PropertyRef::SHORTCUT),
                ("vis", PropertyRef::VISIBILITY),
                ("icon", PropertyRef::ICON),
            ] {
                if let Some(v) = n.get_property(p) {
                    let mut t = format!("{v:?}");
                    if t.len() > 110 {
                        t = format!(
                            "{}…[{}]",
                            t.chars().take(110).collect::<String>(),
                            t.chars().count()
                        );
                    }
                    props.push(format!("{name}={t}"));
                }
            }
            (n.node_type, props)
        });
        println!(
            "{}{} {} {}",
            "  ".repeat(depth),
            node.get(),
            kind.standard_name().unwrap_or("?"),
            props.join(" ")
        );
        for child in e.children(node) {
            visit(e, child, depth + 1);
        }
    }
    visit(&e, SURFACE, 0);
}

// PX-073-G15, second round.

impl Explorer {
    /// An event a client sent having observed `revision`: what it sends
    /// before it has applied a later commit.
    fn send_observed(
        &mut self,
        node: NodeId,
        event: TypeRef,
        arguments: Vec<(PropertyRef, Value)>,
        revision: u64,
    ) -> EventOutcome {
        self.seq += 1;
        let wire = DomainEvent::new(
            None,
            self.seq,
            format!("px073g15-event-{}", self.seq),
            revision,
            node,
            event,
            arguments,
        )
        .with_client_instance_id(CLIENT.to_vec())
        .to_wire();
        self.session.process_event(&wire).expect("admitted")
    }

    /// The children of `node` a client lays out.
    fn shown_children(&self, node: NodeId) -> Vec<NodeId> {
        self.children(node)
            .into_iter()
            .filter(|child| self.shown(*child))
            .collect()
    }

    /// The process table's headings.
    fn headings(&self, collection: NodeId) -> Vec<String> {
        match self.property(collection, PropertyRef::COLUMNS) {
            Some(Value::List(columns)) => columns
                .into_iter()
                .map(|column| column.as_string().unwrap_or_default().to_string())
                .collect(),
            other => panic!("{collection:?} has no headings: {other:?}"),
        }
    }

    /// The rows of `model`, each as its cells' texts, in table order.
    fn rows_of(&self, model: ModelId) -> Vec<Vec<String>> {
        self.session.with_store(|store| {
            let model = store.get_model(model).unwrap();
            (0..model.item_count())
                .map(
                    |index| match &model.get_item_by_index(index).unwrap().value {
                        Value::List(cells) => cells
                            .iter()
                            .map(|cell| match cell {
                                Value::String(text) => text.clone(),
                                Value::UnsignedInt(number) => number.to_string(),
                                other => format!("{other:?}"),
                            })
                            .collect(),
                        other => panic!("a row: {other:?}"),
                    },
                )
                .collect()
        })
    }
}

/// Item 9: with nothing selected an inspector is a title and one caption,
/// and every control that acts on the selected process is disabled: the
/// shell's own, which the toolbar, the menus and the context menus mirror.
#[test]
fn nothing_selected_is_a_title_and_one_caption_and_disables_what_acts_on_a_process() {
    use srui_process_explorer::dashboard::NO_SELECTION_COLLAPSED;
    use srui_process_explorer::disks::{DISK_MODEL, DISK_TABLE};
    use srui_process_explorer::network::{NETWORK_MODEL, NETWORK_TABLE};
    let mut e = Explorer::start();
    let acts = [
        TB_TAG,
        MP_TAG,
        CT_TAG,
        CR_TAG,
        MP_TAG_DESCENDANTS,
        CT_TAG_DESCENDANTS,
        CR_TAG_DESCENDANTS,
        TB_TERMINATE,
        MP_TERMINATE,
        CT_TERMINATE,
        CR_TERMINATE,
        window::INSPECTOR_TERMINATE,
    ];
    let unselected = |e: &Explorer| {
        assert_eq!(e.text(window::INSPECTOR_TITLE), "No process selected");
        assert_eq!(
            e.text(window::INSPECTOR_SUBTITLE),
            "Select a row to see its details."
        );
        // Only the title and the caption are laid out: no rows, no command
        // line box, no History, no buttons, no status line.
        assert_eq!(
            e.shown_children(INSPECTOR),
            [window::INSPECTOR_TITLE, window::INSPECTOR_SUBTITLE]
        );
        for node in NO_SELECTION_COLLAPSED {
            assert_eq!(
                e.property(node, PropertyRef::VISIBILITY),
                collapsed(),
                "{node:?}"
            );
        }
        for item in acts {
            assert!(!e.enabled(item), "{item:?} ({})", e.label(item));
        }
        // The mirror is a mirror: the shell's own controls say it.
        for control in [TAG_TOGGLE, TAG_DESCENDANTS, ACTION_PREPARE] {
            assert!(!e.enabled(control), "{control:?}");
        }
        // What does not act on the selected process is as it was.
        for item in [TB_PAUSE, TB_REFRESH, MV_CUSTOMIZE, MP_FILTER_BAR] {
            assert!(e.enabled(item), "{item:?}");
        }
    };
    unselected(&e);
    // The lines the window does not show keep their published texts.
    assert_eq!(
        e.text(ACTIONS_STATUS),
        srui_process_explorer::actions::DRY_RUN_STATUS
    );
    assert!(!e.text(INSPECTOR_STATUS).is_empty());

    e.select_process(4410);
    for item in acts {
        assert!(e.enabled(item), "{item:?} ({})", e.label(item));
    }
    for node in NO_SELECTION_COLLAPSED {
        assert!(e.shown(node), "{node:?}");
    }
    assert_eq!(e.text(window::INSPECTOR_TITLE), "rdash-busy");
    assert!(e.shown(TAG_TOGGLE) && e.shown(window::INSPECTOR_TERMINATE));

    // The selection cleared: as at the start.
    lock_view(&e.view)
        .select_item(&e.session, CLIENT, None)
        .unwrap();
    unselected(&e);

    // The two device inspectors likewise.
    for (panel, noun, table, model, name) in [
        (Panel::Disk, "disk", DISK_TABLE, DISK_MODEL, "nvme0n1"),
        (
            Panel::Network,
            "interface",
            NETWORK_TABLE,
            NETWORK_MODEL,
            "ens5",
        ),
    ] {
        let page = window::device_page(panel).unwrap();
        let extra = window::device_inspector(panel).unwrap();
        assert_eq!(e.text(page.name), format!("No {noun} selected"));
        assert_eq!(e.text(extra.subtitle), "Select a row to see its details.");
        assert_eq!(e.shown_children(page.column), [page.name, extra.subtitle]);
        let item = e.row(model, 0, &Value::String(name.into()));
        e.select(table, item);
        assert_eq!(e.text(page.name), name);
        assert_eq!(
            e.shown_children(page.column),
            [page.name, extra.subtitle, extra.fields, page.activity]
        );
    }

    // The shell alone keeps the rule it always had: its buttons stay
    // enabled with nothing selected, and their handlers refuse.
    let shell = Explorer::shell();
    for control in [TAG_TOGGLE, TAG_DESCENDANTS, ACTION_PREPARE] {
        assert!(shell.enabled(control), "{control:?}");
    }
}

/// Item 12: with saved views on and no view saved yet the toolbar's pop-up
/// is shown with the built-in Default view chosen, and `run.sh dashboard`
/// starts srtop with saved views on, in the run's own directory.
#[test]
fn the_saved_view_select_shows_default_and_run_sh_turns_saved_views_on() {
    let e = Explorer::start();
    assert!(e.shown(TB_SAVED_VIEW) && e.enabled(TB_SAVED_VIEW));
    assert_eq!(e.kind(TB_SAVED_VIEW), TypeRef::SELECT);
    assert_eq!(
        e.property(TB_SAVED_VIEW, PropertyRef::ITEMS),
        Some(srui_semantic_tree::choices_value(&[srui_sdk::Choice::new(
            saved_item(0),
            "Default"
        )]))
    );
    assert_eq!(e.chosen(TB_SAVED_VIEW), Some(saved_item(0).get()));
    assert_eq!(titles(&e, MV_SAVED)[0], "Default");
    assert!(e.checked(MV_SAVED_1));

    // The launcher: the dashboard mode alone asks for saved views, srtop is
    // then given a settings file in the run's private directory, and
    // `cleanup` removes it with that directory.
    let script = include_str!("../run.sh");
    let dashboard = script
        .split("\n  dashboard)\n")
        .nth(1)
        .and_then(|arm| arm.split(";;").next())
        .expect("run.sh has a dashboard mode");
    assert!(dashboard.contains("saved_views=1"), "{dashboard}");
    assert!(dashboard.contains("--fake-host --dashboard"));
    assert_eq!(script.matches("saved_views=1").count(), 1);
    assert!(script
        .contains("[ -n \"$saved_views\" ] && set -- \"$@\" --settings-path \"$dir/settings\""));
    assert!(!script.contains("--no-settings"));
}

/// Item 13: the Uptime and the Processes meter are the status bar's, and
/// View › Meters and Customize Layout show and hide them there.
#[test]
fn the_uptime_and_processes_meters_show_and_hide_their_figures_in_the_status_bar() {
    use srui_process_explorer::meters::Meter;
    let mut e = Explorer::start();
    let right = |e: &Explorer| e.text(window::STATUS_RIGHT);
    let left = |e: &Explorer| e.text(window::STATUS_LEFT);
    assert!(right(&e).ends_with(" · up 1 h 53 min"), "{}", right(&e));
    assert_eq!(left(&e), "36 processes · none selected");

    // Uptime: through its menu item, then through Customize Layout.
    assert!(e.checked(MV_METER_UPTIME));
    e.flip(MV_METER_UPTIME);
    assert!(!e.checked(MV_METER_UPTIME));
    assert!(!right(&e).contains(" · up "), "{}", right(&e));
    assert!(right(&e).ends_with("fake-host-v1"), "{}", right(&e));
    e.arrange(Item::Meter(Meter::Uptime), Arrange::Shown, None);
    assert!(e.checked(MV_METER_UPTIME));
    assert!(right(&e).ends_with(" · up 1 h 53 min"), "{}", right(&e));
    e.arrange(Item::Meter(Meter::Uptime), Arrange::Shown, None);
    assert!(!right(&e).contains(" · up "), "{}", right(&e));

    // Processes: the count leads the left side only while it is shown.
    assert!(e.checked(MV_METER_PROCESSES));
    e.flip(MV_METER_PROCESSES);
    assert!(!e.checked(MV_METER_PROCESSES));
    assert_eq!(left(&e), "None selected");
    // Uptime and Processes are both hidden now: the two rows of the list
    // look alike, and the row selected is still the one acted on.
    e.click(MV_CUSTOMIZE);
    e.select(CUSTOMIZE_TABLE, Item::Meter(Meter::Uptime).item());
    e.select(CUSTOMIZE_TABLE, Item::Meter(Meter::Processes).item());
    assert_eq!(
        lock_view(&e.view).dashboard().unwrap().customizing().1,
        Some(Item::Meter(Meter::Processes)),
        "a selection that changes nothing shown is kept all the same"
    );
    e.click(CUSTOMIZE_DONE);
    e.arrange(Item::Meter(Meter::Processes), Arrange::Shown, None);
    assert_eq!(left(&e), "36 processes · none selected");
    assert!(
        !e.checked(MV_METER_UPTIME),
        "Uptime was not the row acted on"
    );
    e.arrange(Item::Meter(Meter::Processes), Arrange::Shown, None);
    assert_eq!(left(&e), "None selected");
    e.select_process(4410);
    assert_eq!(left(&e), "1 selected");
    // Hidden, and a filter narrows the list: the count says why rows are
    // missing, and stays.
    e.click(OWNER_MINE);
    let narrowed = left(&e);
    assert!(
        narrowed.contains(" of 36 processes · ") && narrowed.ends_with("user: only mine"),
        "{narrowed}"
    );
    assert!(narrowed.starts_with(|first: char| first.is_ascii_digit()));
    // The meters never return to the meter line.
    for line in [window::METER_UPTIME, window::METER_PROCESSES] {
        assert!(!e.shown(line));
        assert_eq!(e.text(line), "");
    }
}

/// Item 14: an About sheet says what it is in its first line, and its Done
/// button is at the right of its last row, as in every other sheet.
#[test]
fn each_about_sheet_has_a_title_and_its_done_button_at_the_right() {
    let mut e = Explorer::start();
    let mut titles = Vec::new();
    for panel in Panel::ALL {
        let (about, extra) = (window::about(panel), window::about_extra(panel));
        let children = e.children(about.dialog);
        assert_eq!(children.first(), Some(&extra.title));
        assert_eq!(children.last(), Some(&extra.buttons));
        assert_eq!(e.kind(extra.title), TypeRef::TEXT);
        assert_eq!(
            e.property(extra.title, PropertyRef::ROLE),
            Some(Value::from(EnumToken::from(srui_sdk::TextRole::Heading)))
        );
        // The title is the dialog's own name.
        assert_eq!(e.text(extra.title), e.label(about.dialog));
        assert_eq!(e.text(extra.title), window::about_label(panel));
        titles.push(e.text(extra.title));
        // The button row: a spacer that takes the row's width, then Done.
        assert_eq!(e.kind(extra.buttons), TypeRef::ROW);
        assert_eq!(e.children(extra.buttons), [extra.spacer, about.done]);
        assert_eq!(e.kind(extra.spacer), TypeRef::SPACER);
        assert_eq!(
            e.property(extra.spacer, PropertyRef::GROW),
            Some(Value::Float64(1.0))
        );
        assert_eq!(e.label(about.done), "Done");
        assert_eq!(
            e.property(about.done, PropertyRef::SHORTCUT),
            Some(Value::from(srui_sdk::Dialog::DEFAULT_SHORTCUT))
        );
        // The same shape as the Terminate sheet's button row.
        assert_eq!(e.kind(e.children(TERMINATE_BUTTONS)[0]), TypeRef::SPACER);
        // It still opens from its card and closes on Done.
        e.click(window::card(panel).info);
        assert!(e.presented(Sheet::About(panel)));
        e.click(about.done);
        assert!(!e.presented(Sheet::About(panel)));
    }
    assert_eq!(
        titles,
        [
            "About the CPU figures",
            "About the Memory figures",
            "About the Disk figures",
            "About the Network figures",
        ]
    );
}

/// Item 15: while a prepared request waits the Terminate sheet shows its
/// title, one question that names the process and one secondary line, and
/// nothing else: no request number, and nothing said twice.
#[test]
fn a_prepared_request_is_a_title_one_question_and_one_deadline() {
    use srui_process_explorer::actions::DEFAULT_INTENT_LIFETIME;
    let seconds = DEFAULT_INTENT_LIFETIME.as_secs();
    for (mode, lifetime, title, question, deadline, confirm) in [
        (
            ActionMode::DryRun,
            None,
            "Dry run: terminate rdash-busy (PID 4410)?",
            "Record a dry-run request to terminate rdash-busy (PID 4410), owned by UID 1001?",
            format!("Confirm within {seconds} s. Nothing is sent to the process."),
            "Confirm Dry Run",
        ),
        (
            ActionMode::Terminate,
            None,
            "Terminate rdash-busy (PID 4410)?",
            "Send SIGTERM to rdash-busy (PID 4410), owned by UID 1001?",
            format!(
                "Confirm within {seconds} s. Confirm sends SIGTERM, which the process may \
                 handle or ignore."
            ),
            "Terminate",
        ),
        // The time is the gate's own, never a literal.
        (
            ActionMode::DryRun,
            Some(Duration::from_secs(45)),
            "Dry run: terminate rdash-busy (PID 4410)?",
            "Record a dry-run request to terminate rdash-busy (PID 4410), owned by UID 1001?",
            "Confirm within 45 s. Nothing is sent to the process.".to_string(),
            "Confirm Dry Run",
        ),
    ] {
        let mut gate = ActionGate::new(
            mode,
            Arc::new(DryRunExecutor::default()) as Arc<dyn ProcessActions>,
        );
        if let Some(lifetime) = lifetime {
            gate = gate.with_lifetime(lifetime);
        }
        let mut e = Explorer::start_gate(true, gate);
        // The lines of the sheet a client lays out, top to bottom.
        let lines = |e: &Explorer| -> Vec<String> {
            e.nodes()
                .into_iter()
                .filter(|node| {
                    e.under(*node, TERMINATE) && e.kind(*node) == TypeRef::TEXT && e.shown(*node)
                })
                .map(|node| e.text(node))
                .collect()
        };
        e.select_process(4410);
        e.click(TB_TERMINATE);
        assert!(e.presented(Sheet::Terminate));
        // Before Prepare: the title and the opening line.
        let opening = lines(&e);
        assert_eq!(opening.len(), 2, "{opening:?}");
        assert_eq!(opening[0], title);
        assert_eq!(opening[1], e.text(window::TERMINATE_NOTE));
        assert_eq!(
            e.children(TERMINATE),
            [
                TERMINATE_TARGET,
                window::TERMINATE_NOTE,
                TERMINATE_BODY,
                window::TERMINATE_DEADLINE,
                TERMINATE_BUTTONS,
            ]
        );

        e.click(ACTION_PREPARE);
        let waiting = lines(&e);
        assert_eq!(waiting, [title, question, deadline.as_str()], "{mode:?}");
        for line in &waiting {
            assert!(!line.contains('#') && !line.contains("Prepared"), "{line}");
        }
        assert_eq!(
            e.property(window::TERMINATE_DEADLINE, PropertyRef::ROLE),
            Some(Value::from(EnumToken::from(srui_sdk::TextRole::Caption)))
        );
        // The opening line and the status line are not shown; the status
        // keeps its published text, which names the request.
        assert!(!e.shown(window::TERMINATE_NOTE) && !e.shown(ACTIONS_STATUS));
        assert!(e
            .text(ACTIONS_STATUS)
            .starts_with("Prepared #1: terminate PID 4410"));
        // Confirm is in the button row with no shortcut; Prepare gave its
        // place while the request waits.
        let buttons = e.shown_children(TERMINATE_BUTTONS);
        assert_eq!(buttons.len(), 3, "{buttons:?}");
        assert_eq!(buttons[..2], [TERMINATE_SPACER, TERMINATE_CANCEL]);
        assert_eq!(e.label(buttons[2]), confirm);
        assert_eq!(e.property(buttons[2], PropertyRef::SHORTCUT), None);
        assert!(!e.shown(ACTION_PREPARE));

        // Cancelled: the opening line is back, the deadline is gone, and
        // the status line shows what happened to the request.
        e.click(TERMINATE_CANCEL);
        e.click(TB_TERMINATE);
        let after = lines(&e);
        assert_eq!(after.len(), 3, "{after:?}");
        assert_eq!(after[1], e.text(window::TERMINATE_NOTE));
        assert!(after[2].starts_with("Cancelled #1"), "{after:?}");
        assert!(!e.shown(window::TERMINATE_DEADLINE));
        assert!(e.shown(ACTION_PREPARE));
    }
    // A refusal still shows the status line: a request for a process this
    // account does not own.
    let mut e = Explorer::start();
    e.select_process(1);
    e.click(TB_TERMINATE);
    if e.enabled(ACTION_PREPARE) {
        e.click(ACTION_PREPARE);
    }
    assert!(e.shown(ACTIONS_STATUS), "{}", e.text(ACTIONS_STATUS));
    assert!(!e.shown(window::TERMINATE_DEADLINE));
}

/// Item 6: the sort key's heading carries the direction, from the first
/// publication: the window and its built-in Default view sort by CPU,
/// descending (PX-073-G17), before the socket is served.
#[test]
fn the_sorted_columns_heading_carries_the_direction_from_the_first_publication() {
    // Before any sample after the start.
    let mut e = Explorer::build(true, None);
    assert_eq!(e.headings(TABLE), ["PID", "Name", "Resident", "CPU ↓", ""]);
    assert_eq!(e.label(MV_SORT_CPU), "CPU ↓");
    assert!(e.checked(MV_SORT_CPU) && !e.checked(MV_SORT_PID));
    e.refresh_at(1_000);
    assert_eq!(e.headings(TABLE), ["PID", "Name", "Resident", "CPU ↓", ""]);
    let sort_by = |e: &mut Explorer, item: NodeId| {
        e.send(
            item,
            VALUE_CHANGED,
            vec![(PropertyRef::VALUE, Value::Bool(true))],
        );
    };
    let sort_by_cpu = |e: &mut Explorer| sort_by(e, MV_SORT_CPU);
    // Another column: its catalogued direction, and the arrow leaves CPU.
    sort_by(&mut e, MV_SORT_PID);
    assert_eq!(e.headings(TABLE), ["PID ↑", "Name", "Resident", "CPU", ""]);
    assert!(e.checked(MV_SORT_PID) && !e.checked(MV_SORT_CPU));
    sort_by_cpu(&mut e);
    assert_eq!(e.headings(TABLE), ["PID", "Name", "Resident", "CPU ↓", ""]);
    assert_eq!(e.label(SORT_CPU), "Sort by CPU ↓");
    // The same column again: the direction reversed.
    sort_by_cpu(&mut e);
    assert_eq!(e.headings(TABLE), ["PID", "Name", "Resident", "CPU ↑", ""]);
    assert_eq!(e.label(MV_SORT_CPU), "CPU ↑");
    // A sample does not take it off, and the tree's headings say the same.
    e.refresh_at(2_000);
    assert_eq!(e.headings(TABLE), ["PID", "Name", "Resident", "CPU ↑", ""]);
    assert_eq!(e.headings(TREE)[..4], ["PID", "Name", "Resident", "CPU ↑"]);
    // The per-column lists keep one entry per heading.
    for property in [PropertyRef::COLUMN_UNITS, PropertyRef::COLUMN_SENSITIVITIES] {
        assert!(matches!(
            e.property(TABLE, property),
            Some(Value::List(entries)) if entries.len() == 5
        ));
    }
}

/// Item 17: the History page's table states each fact alone in its cell,
/// and its help says what the long cells said. The shell's table is as it
/// was.
#[test]
fn the_history_pages_cells_are_the_fact_alone_and_the_help_says_the_rest() {
    use srui_process_explorer::history_view::{
        COLUMNS, HISTORY_MODEL, HISTORY_TABLE, WINDOW_COLUMNS,
    };
    let mut e = Explorer::start();
    e.select_process(4410);
    e.refresh_at(3_000);
    e.refresh_at(4_000);
    // The toolbar's History segment shows the page.
    e.choose(TB_MODE, MODE_HISTORY);
    assert_eq!(
        e.property(window::PAGES, PropertyRef::VALUE),
        Some(Value::ItemId(ItemId::new(window::PAGE_HISTORY.get())))
    );
    assert!(e.shown(HISTORY_TABLE) && e.under(HISTORY_TABLE, window::PAGE_HISTORY));
    assert_eq!(e.headings(HISTORY_TABLE), WINDOW_COLUMNS);
    let rows = e.rows_of(HISTORY_MODEL);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.len(), WINDOW_COLUMNS.len());
    assert_eq!(row[..2], ["4410", "rdash-busy"]);
    // CPU and Memory are figures: a number and its unit, nothing around it.
    assert!(
        row[2].ends_with('%') && row[2].trim_end_matches('%').parse::<f64>().is_ok(),
        "{}",
        row[2]
    );
    assert!(
        row[3].ends_with(" MiB") && row[3].trim_end_matches(" MiB").parse::<f64>().is_ok(),
        "{}",
        row[3]
    );
    // The run state is its word; when it was read is the next column's.
    assert_eq!(row[4], "running");
    assert!(row[5].ends_with(" UTC") && row[5].len() <= 16, "{}", row[5]);
    assert!(row[6].ends_with(" UTC") && row[6].len() <= 16, "{}", row[6]);
    assert_eq!(row[7].len(), 8, "the instance tag: {}", row[7]);
    assert!(row[8].ends_with(" UTC"), "{}", row[8]);
    // Nothing is missing at this time: nothing to note.
    assert_eq!(row[9], "");
    // No cell but Note is a sentence.
    for (cell, heading) in row.iter().zip(WINDOW_COLUMNS).take(9) {
        assert!(cell.chars().count() <= 24, "{heading}: {cell}");
        for words in [
            "of one CPU",
            "recording ",
            "resident",
            "read at",
            "instance ",
        ] {
            assert!(!cell.contains(words), "{heading}: {cell}");
        }
    }
    // What the long cells explained is the table's help.
    let help = e.help(HISTORY_TABLE);
    for words in [
        "share of one CPU",
        "resident memory",
        "State read says when",
        "Every row is of recording ",
        "A dash is",
    ] {
        assert!(help.contains(words), "{words}: {help}");
    }

    // The shell alone: PX-091's columns and sentences, unchanged.
    let mut shell = Explorer::shell();
    shell.select_process(4410);
    shell.refresh_at(3_000);
    shell.click(HISTORY_SHOW);
    assert_eq!(shell.headings(HISTORY_TABLE), COLUMNS);
    let rows = shell.rows_of(HISTORY_MODEL);
    let process = rows
        .iter()
        .find(|row| row[0].contains("rdash-busy"))
        .expect("the selected process is recorded");
    assert!(process[3].ends_with(" of one CPU"), "{}", process[3]);
    assert!(process[5].starts_with("recording "), "{}", process[5]);
}

/// Item 18: a page select and the filter-bar toggle sent back to back, the
/// second before the client applied the commit that answers the first, in
/// both orders: both are taken, and the bar ends shown with its three
/// controls agreeing.
#[test]
fn a_page_select_and_the_filter_bar_toggle_back_to_back_both_take_effect() {
    for toggle_first in [false, true] {
        let mut e = Explorer::start();
        e.show_page(Page::Disks);
        assert!(!e.checked(window::FILTER_BAR_TOGGLE));
        let observed = e.session.current_revision();
        let page = (
            window::PAGES,
            TypeRef::EVENT_SELECTION_CHANGED,
            vec![(
                PropertyRef::VALUE,
                Value::ItemId(ItemId::new(window::PAGE_PROCESSES.get())),
            )],
        );
        let toggle = (
            window::FILTER_BAR_TOGGLE,
            VALUE_CHANGED,
            vec![(PropertyRef::VALUE, Value::Bool(true))],
        );
        let events = if toggle_first {
            [toggle, page]
        } else {
            [page, toggle]
        };
        let mut answers = Vec::new();
        for (node, event, arguments) in events {
            let before = e.session.current_revision();
            let outcome = e.send_observed(node, event, arguments, observed);
            assert!(
                matches!(outcome, EventOutcome::Processed { .. }),
                "toggle first {toggle_first}: {node:?} observed at {observed}: {outcome:?}"
            );
            answers.push((node, e.transactions_since(before)));
        }
        // The commit that answers the page select says nothing of the
        // toggle or of the bar: it cannot put either back.
        let (_, page_commits) = answers
            .iter()
            .find(|(node, _)| *node == window::PAGES)
            .unwrap();
        for operation in page_commits.iter().flatten() {
            assert!(
                !matches!(
                    operation,
                    Operation::SetProperty { id, .. }
                        if [window::FILTER_BAR_TOGGLE, window::FILTER_BAR, MP_FILTER_BAR]
                            .contains(id)
                ),
                "toggle first {toggle_first}: {operation:?}"
            );
        }
        assert_eq!(
            e.property(window::PAGES, PropertyRef::VALUE),
            Some(Value::ItemId(ItemId::new(window::PAGE_PROCESSES.get())))
        );
        // The three controls agree: the bar, its toggle and the menu item.
        assert_eq!(
            e.property(window::FILTER_BAR, PropertyRef::VISIBILITY),
            visible(),
            "toggle first {toggle_first}"
        );
        assert!(e.checked(window::FILTER_BAR_TOGGLE));
        assert_eq!(e.label(MP_FILTER_BAR), "Hide Filter Bar");
        assert!(lock_view(&e.view)
            .dashboard()
            .is_some_and(|dashboard| dashboard.filter_bar_shown()));
        // A repeated report of the same state changes nothing and is not
        // an error.
        let revision = e.session.current_revision();
        let outcome = e.send_observed(
            window::FILTER_BAR_TOGGLE,
            VALUE_CHANGED,
            vec![(PropertyRef::VALUE, Value::Bool(true))],
            observed,
        );
        assert!(
            matches!(outcome, EventOutcome::Processed { .. }),
            "{outcome:?}"
        );
        assert!(e.checked(window::FILTER_BAR_TOGGLE));
        assert_eq!(
            e.property(window::FILTER_BAR, PropertyRef::VISIBILITY),
            visible()
        );
        let _ = revision;
    }
}

// PX-073-G15: the window says what the server holds, through failed commits,
// outages, pauses and views, and offers only what applies.

impl Explorer {
    /// Refuses every commit with an operation `refused` names, until
    /// [`Self::allow`].
    fn refuse(&self, refused: impl Fn(&Operation) -> bool + Send + 'static) {
        *self.refuse.0.lock().unwrap() = Some(Box::new(refused));
    }

    fn allow(&self) {
        *self.refuse.0.lock().unwrap() = None;
    }

    /// Alters every later scan.
    fn alter(&mut self, alter: impl Fn(&mut ProcessSnapshot) + 'static) {
        self.source.alter = Some(Box::new(alter));
    }

    /// A scan at `ms` whose publication fails in part.
    fn refresh_failing_at(&mut self, ms: u64) {
        *self.clock.0.lock().unwrap() = Duration::from_millis(ms);
        lock_view(&self.view)
            .refresh(&self.session, &mut self.source)
            .expect_err("a commit of this sample was refused");
    }

    /// The refresh loop's stale timer fires at `ms`.
    fn stale_timer_at(&mut self, ms: u64) {
        *self.clock.0.lock().unwrap() = Duration::from_millis(ms);
        lock_view(&self.view).dashboard_timer_fired(&self.session);
    }

    fn device(&self, model: ModelId, name: &str) -> ItemId {
        self.row(model, 0, &Value::from(name))
    }

    /// The row the server promotes in `table`: what a client that attaches
    /// now shows selected.
    fn promoted(&self, table: NodeId) -> Option<u64> {
        self.chosen(table)
    }

    /// The four meters' values, the two bars, the two card headlines, and
    /// the inspected process's CPU and memory with its two graphs' values.
    fn figures(&self) -> Vec<String> {
        [
            window::METER_CPU_TEXT,
            window::METER_MEMORY_TEXT,
            window::METER_LOAD,
            window::card(Panel::Cpu).figures,
            window::card(Panel::Memory).figures,
            window::inspector_field(3).value,
            window::inspector_field(4).value,
            window::HISTORY_CPU_VALUE,
            window::HISTORY_RESIDENT_VALUE,
        ]
        .map(|node| self.text(node).to_lowercase())
        .to_vec()
    }

    fn bars(&self) -> [bool; 2] {
        [window::METER_CPU_BAR, window::METER_MEMORY_BAR].map(|bar| self.shown(bar))
    }
}

fn is_number(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_digit())
}

/// Before any scan but the one srtop starts with, nothing is selected, and
/// nothing that acts on a process is enabled: not Prepare, not one of the
/// commands that open the Terminate sheet, not Tag.
#[test]
fn the_first_publication_enables_no_command_that_needs_a_process() {
    let e = Explorer::build(true, None);
    for node in [
        ACTION_PREPARE,
        TB_TERMINATE,
        MP_TERMINATE,
        CT_TERMINATE,
        CR_TERMINATE,
        window::INSPECTOR_TERMINATE,
        TAG_TOGGLE,
        TB_TAG,
        MP_TAG_DESCENDANTS,
    ] {
        assert!(!e.enabled(node), "{node:?}");
    }
}

/// Three intervals without a scan: every figure of the window says `stale`
/// with its graph, no bar is drawn, and the first good sample brings the
/// figures back. Hiding the graphs meanwhile brings no old rate back.
#[test]
fn stale_figures_say_so_everywhere_until_the_next_good_sample() {
    let mut e = Explorer::start();
    e.select_process(4410);
    e.refresh_at(3_000);
    assert!(
        e.figures().iter().all(|text| is_number(text)),
        "{:?}",
        e.figures()
    );
    assert_eq!(e.bars(), [true, true]);
    // Not due yet.
    e.stale_timer_at(5_999);
    assert!(e.figures().iter().all(|text| is_number(text)));
    e.stale_timer_at(6_000);
    assert_eq!(e.figures(), ["stale"; 9]);
    assert_eq!(e.bars(), [false, false]);
    assert!(e.text(window::STATUS_RIGHT).starts_with("Stale · Sampled "));
    e.click(MV_GRAPHS);
    assert_eq!(e.text(window::METER_DISK), "stale read · stale written");
    assert_eq!(e.text(window::METER_NETWORK), "stale in · stale out");
    e.refresh_at(7_000);
    assert!(
        e.figures().iter().all(|text| is_number(text)),
        "{:?}",
        e.figures()
    );
    assert_eq!(e.bars(), [true, true]);
    assert!(is_number(&e.text(window::METER_DISK)));
    assert!(e.text(window::STATUS_RIGHT).starts_with("Sampled "));
}

/// A pause, a resume and the first sample after it. The person paused to read
/// the figures, so they stay, bars included, under `Paused` and the time of
/// their sample, whatever is shown or hidden meanwhile. The first sample's
/// rates span the pause: `warming up` here as in the graphs, never a number.
#[test]
fn a_pause_keeps_the_figures_and_the_first_rates_after_it_warm_up() {
    let mut e = Explorer::start();
    e.select_process(4410);
    e.refresh_at(3_000);
    e.click(MV_GRAPHS);
    let figures = |e: &Explorer| (e.figures(), e.text(window::METER_DISK), e.bars());
    let read = figures(&e);
    let sampled = e.text(window::STATUS_RIGHT);
    e.click(TB_PAUSE);
    assert_eq!(figures(&e), read);
    assert_eq!(read.2, [true, true]);
    assert_eq!(e.text(window::STATUS_RIGHT), format!("Paused · {sampled}"));
    // Nothing goes stale in a pause.
    e.stale_timer_at(60_000);
    e.click(MV_INSPECTOR);
    assert_eq!(figures(&e), read);
    e.click(TB_PAUSE);
    assert_eq!(figures(&e), read);
    assert_eq!(
        e.text(window::STATUS_RIGHT),
        format!("Resuming · {sampled}")
    );
    e.refresh_at(61_000);
    assert_eq!(e.text(window::METER_CPU_TEXT), "warming up");
    // The process's own graph holds a figure, and so its values do.
    assert!(is_number(&e.text(window::HISTORY_CPU_VALUE)));
    assert!(is_number(&e.text(window::inspector_field(3).value)));
    assert_eq!(e.bars(), [false, true]);
    assert!(is_number(&e.text(window::METER_MEMORY_TEXT)));
    assert_eq!(
        e.text(window::METER_DISK),
        "warming up read · warming up written"
    );
    assert_eq!(
        e.text(window::METER_NETWORK),
        "warming up in · warming up out"
    );
    e.refresh_at(62_000);
    assert!(
        e.figures().iter().all(|text| is_number(text)),
        "{:?}",
        e.figures()
    );
    assert!(is_number(&e.text(window::METER_DISK)));
}

/// Figures that were stale, or a failed scan's, when the view was paused stay
/// so: a pause makes nothing current.
#[test]
fn a_pause_keeps_the_word_of_an_outage() {
    for (word, trouble) in [("stale", "Stale"), ("error", "Collector error")] {
        let mut e = Explorer::start();
        e.select_process(4410);
        e.refresh_at(3_000);
        if word == "stale" {
            e.stale_timer_at(6_000);
        } else {
            e.alter(unreadable);
            e.refresh_at(4_000);
        }
        assert_eq!(e.figures(), [word; 9]);
        e.click(TB_PAUSE);
        assert_eq!(e.figures(), [word; 9]);
        assert_eq!(e.bars(), [false, false]);
        assert!(
            e.text(window::STATUS_RIGHT)
                .starts_with(&format!("Paused · {trouble} · Sampled ")),
            "{}",
            e.text(window::STATUS_RIGHT)
        );
    }
}

/// The figures the window opens with go stale like any other when no scan
/// follows, though no graph holds an item yet.
#[test]
fn the_first_figures_go_stale_when_no_scan_follows() {
    let mut e = Explorer::build(true, None);
    assert!(is_number(&e.text(window::METER_MEMORY_TEXT)));
    assert_eq!(
        lock_view(&e.view).dashboard_stale_due(),
        Some(Duration::from_secs(3))
    );
    e.stale_timer_at(3_000);
    for node in [
        window::METER_CPU_TEXT,
        window::METER_MEMORY_TEXT,
        window::METER_LOAD,
    ] {
        assert_eq!(e.text(node), "stale", "{node:?}");
    }
    assert_eq!(lock_view(&e.view).dashboard_stale_due(), None);
}

/// A sample whose disk section was refused reached no graph: the window
/// keeps the figures and the time of the sample the graphs hold, and takes
/// the next one whole.
#[test]
fn the_windows_figures_are_the_sample_its_graphs_hold() {
    let mut e = Explorer::start();
    e.refresh_at(3_000);
    e.click(MV_GRAPHS);
    let figures = |e: &Explorer| {
        [
            window::METER_CPU_TEXT,
            window::METER_MEMORY_TEXT,
            window::METER_DISK,
            window::METER_NETWORK,
            window::STATUS_RIGHT,
        ]
        .map(|node| e.text(node))
    };
    let held = figures(&e);
    e.refuse(|operation| {
        matches!(operation, Operation::ModelUpdate { id, .. } if *id == disks::DISK_MODEL)
    });
    e.refresh_failing_at(4_000);
    assert_eq!(figures(&e), held);
    e.allow();
    e.refresh_at(5_000);
    let next = figures(&e);
    assert!(next[0] != held[0] && next[2] != held[2] && next[4] != held[4]);
}

/// A meter says its graph's state, not the word the raw figure would give: a
/// counter that went back is a new baseline, and a figure denied for three
/// intervals is stale while the others go on.
#[test]
fn a_meter_that_is_a_word_says_its_graphs_word() {
    let mut e = Explorer::start();
    e.alter(|snapshot| {
        snapshot.system.cpu = SystemCpu::Interrupted;
        snapshot.system.memory = Err(FigureGap::Unread(MissingReason::Denied));
    });
    e.refresh_at(3_000);
    assert_eq!(e.text(window::METER_CPU_TEXT), "warming up");
    assert_eq!(e.text(window::METER_MEMORY_TEXT), "denied");
    e.refresh_at(4_000);
    e.stale_timer_at(5_000);
    assert_eq!(e.text(window::METER_MEMORY_TEXT), "stale");
    assert_eq!(e.text(window::METER_CPU_TEXT), "warming up");
    assert!(is_number(&e.text(window::METER_LOAD)));
}

/// A failed scan is said until one succeeds, whatever the user filters, sorts
/// or tags meanwhile.
#[test]
fn a_collector_error_stays_through_a_filter() {
    let mut e = Explorer::start();
    e.alter(unreadable);
    e.refresh_at(3_000);
    let warning = Some(Value::from(EnumToken::from(srui_sdk::TextRole::Warning)));
    let said = |e: &Explorer| {
        e.text(window::STATUS_RIGHT)
            .starts_with("Collector error · Sampled ")
            && e.property(window::STATUS_RIGHT, PropertyRef::ROLE) == warning
    };
    assert!(said(&e));
    e.type_text(FILTER_INPUT, "rdash");
    e.flip(MV_SORT_CPU);
    assert!(said(&e), "{}", e.text(window::STATUS_RIGHT));
    e.source.alter = None;
    e.refresh_at(4_000);
    assert!(e.text(window::STATUS_RIGHT).starts_with("Sampled "));
}

/// The process list could not be read at all.
fn unreadable(snapshot: &mut ProcessSnapshot) {
    snapshot.records.clear();
    snapshot.completeness = Completeness::from_scan(
        SkippedRecords::unenumerable(),
        vec![EnumerationIssue {
            scope: IssueScope::Root,
            detail: String::new(),
            reason: MissingReason::Denied,
        }],
    );
}

/// A failed scan confirms nothing: a filter that shows only a row kept from
/// an earlier scan counts none, before the failure and after it.
#[test]
fn a_failed_scan_changes_no_count() {
    let mut e = Explorer::start();
    e.type_text(FILTER_INPUT, "rdash-busy");
    e.alter(|snapshot| {
        snapshot
            .records
            .retain(|record| record.key.pid != Observed::Known(4410));
        snapshot.completeness = Completeness::from_scan(SkippedRecords::unenumerable(), Vec::new());
    });
    e.refresh_at(3_000);
    let said = e.text(window::STATUS_LEFT);
    assert!(
        said.starts_with("0 of 35 processes · incomplete scan"),
        "{said}"
    );
    e.alter(unreadable);
    e.refresh_at(4_000);
    assert_eq!(e.text(window::STATUS_LEFT), said);
}

/// A prepared request is for the row the user sees: when the process changes
/// its name and the filter hides it, Confirm goes with it.
#[test]
fn a_request_for_a_process_a_filter_hides_is_withdrawn() {
    let mut e = Explorer::start();
    e.type_text(FILTER_INPUT, "rdash-busy");
    e.select_process(4410);
    e.click(TB_TERMINATE);
    e.click(ACTION_PREPARE);
    assert!(e.enabled(ACTION_CANCEL), "a request waits for Confirm");
    e.alter(|snapshot| {
        for record in &mut snapshot.records {
            if record.key.pid == Observed::Known(4410) {
                record.display_name = DisplayName::from("renamed");
            }
        }
    });
    e.refresh_at(3_000);
    assert!(e.text(window::STATUS_LEFT).contains("none selected"));
    assert!(!e.enabled(ACTION_CANCEL), "nothing waits any more");
    assert!(e.text(ACTIONS_STATUS).starts_with("Withdrawn #"));
}

/// The host total may be withheld for another device's sake: the one
/// selected is then in no total either, in its inspector and its table.
#[test]
fn no_device_is_counted_in_a_total_that_is_withheld() {
    let mut e = Explorer::start();
    e.alter(|snapshot| {
        if let Ok(network) = &mut snapshot.system.network {
            network.interfaces[2].topology = Err(InterfaceGap::Unread {
                attribute: "entry",
                reason: MissingReason::Denied,
            });
        }
        if let Ok(disks) = &mut snapshot.system.disks {
            disks.not_read = 1;
            disks.truncated = true;
        }
    });
    e.refresh_at(3_000);
    for (panel, table, model, name) in [
        (
            Panel::Network,
            network::NETWORK_TABLE,
            network::NETWORK_MODEL,
            "ens5",
        ),
        (Panel::Disk, disks::DISK_TABLE, disks::DISK_MODEL, "nvme0n1"),
    ] {
        let page = window::device_page(panel).unwrap();
        assert!(e.text(page.status).contains("host total unavailable"));
        let item = e.device(model, name);
        e.select(table, item);
        let subtitle = e.text(window::device_inspector(panel).unwrap().subtitle);
        assert!(
            subtitle.ends_with("host total: not summed (total unavailable)"),
            "{subtitle}"
        );
        let row = e
            .rows_of(model)
            .into_iter()
            .find(|row| row[0].contains(name));
        assert!(row.unwrap()[2].contains("Not summed"), "{name}");
    }
}

/// A row the user selected before a promotion reached the client is replaced
/// by it when it arrives: the server, which can tell by the revision the
/// selection was made at, promotes the user's row again.
#[test]
fn a_selection_made_before_a_promotion_arrived_is_promoted_again() {
    let mut e = Explorer::start();
    let first = e.device(disks::DISK_MODEL, "nvme0n1");
    let other = e.device(disks::DISK_MODEL, "loop0");
    e.select(disks::DISK_TABLE, first);
    e.click(MV_SAVED_SAVE);
    e.type_text(SAVED_VIEW_NAME_INPUT, "First");
    e.click(VIEW_NAME_SAVE);
    e.select(disks::DISK_TABLE, other);
    let before = e.session.current_revision();
    e.flip(MV_SAVED_2);
    assert_eq!(e.promoted(disks::DISK_TABLE), Some(first.get()));
    // Sent before the client had that promotion.
    let choose = |item: ItemId| vec![(PropertyRef::VALUE, Value::ItemId(item))];
    e.send_observed(
        disks::DISK_TABLE,
        TypeRef::EVENT_SELECTION_CHANGED,
        choose(other),
        before,
    );
    assert_eq!(e.promoted(disks::DISK_TABLE), Some(other.get()));
    // Sent with it applied: the client's own selection stands alone.
    let now = e.session.current_revision();
    e.send_observed(
        disks::DISK_TABLE,
        TypeRef::EVENT_SELECTION_CHANGED,
        choose(first),
        now,
    );
    assert_eq!(e.promoted(disks::DISK_TABLE), None);
}

/// A pause or a stall whose gaps the graphs refused is one all the same: the
/// stalled figures are not current, a paused view's stay, and the first rates
/// after the pause still warm up.
#[test]
fn an_outage_the_graphs_refused_is_said_by_the_window() {
    let gaps = |operation: &Operation| {
        matches!(operation, Operation::ModelInsert { id, .. }
            if (dashboard::FIRST_MODEL..dashboard::FIRST_MODEL + 200).contains(&id.get()))
    };
    let mut e = Explorer::start();
    e.refuse(gaps);
    e.stale_timer_at(5_000);
    assert_eq!(e.text(window::METER_CPU_TEXT), "stale");
    assert_eq!(e.bars(), [false, false]);
    e.allow();
    e.refresh_at(6_000);
    assert!(is_number(&e.text(window::METER_CPU_TEXT)));
    e.refuse(gaps);
    let read = e.text(window::METER_CPU_TEXT);
    e.click(TB_PAUSE);
    // Publishing works again, and the graphs still end in a sample: a pause
    // holds them all the same.
    e.allow();
    assert_eq!(lock_view(&e.view).dashboard_stale_due(), None);
    e.stale_timer_at(20_000);
    assert_eq!(e.text(window::METER_CPU_TEXT), read);
    assert!(e
        .text(window::STATUS_RIGHT)
        .starts_with("Paused · Sampled "));
    e.click(TB_PAUSE);
    e.refresh_at(21_000);
    assert_eq!(e.text(window::METER_CPU_TEXT), "warming up");
}

/// A scan that could not read the selected process keeps its row: the
/// inspector says so beside the figures, which are the earlier scan's.
#[test]
fn a_row_kept_from_an_earlier_scan_is_said_in_the_inspector() {
    let mut e = Explorer::start();
    e.select_process(4410);
    assert!(!e.shown(INSPECTOR_STATUS));
    e.alter(|snapshot| {
        snapshot
            .records
            .retain(|record| record.key.pid != Observed::Known(4410));
        snapshot.completeness = Completeness::from_scan(SkippedRecords::unenumerable(), Vec::new());
    });
    e.refresh_at(3_000);
    assert!(e.shown(INSPECTOR_STATUS));
    assert!(
        e.text(INSPECTOR_STATUS)
            .ends_with("row kept from an earlier scan"),
        "{}",
        e.text(INSPECTOR_STATUS)
    );
    // The row is listed and counted as no process this scan read.
    assert_eq!(
        e.text(window::STATUS_LEFT),
        "35 processes · incomplete scan · 1 selected"
    );
    // A process list that could not be read counts nothing anew: the last
    // sample's count stands, beside the collector error.
    e.alter(unreadable);
    e.refresh_at(4_000);
    assert!(e
        .text(window::STATUS_LEFT)
        .starts_with("35 processes · incomplete scan"));
    assert!(e
        .text(window::STATUS_RIGHT)
        .starts_with("Collector error · "));
}

/// The selected process exits in a sample whose rows commit and whose disk
/// section does not: the window's inspector says it left, as the table does.
#[test]
fn the_window_follows_what_a_partly_failed_sample_committed() {
    let mut e = Explorer::start();
    e.select_process(4410);
    e.alter(|snapshot| {
        snapshot
            .records
            .retain(|record| record.key.pid != Observed::Known(4410));
    });
    e.refuse(|operation| {
        matches!(operation, Operation::ModelUpdate { id, .. } if *id == disks::DISK_MODEL)
    });
    e.refresh_failing_at(3_000);
    assert!(!e
        .rows_of(MODEL)
        .iter()
        .any(|row| row.first().is_some_and(|pid| pid.contains("4410"))));
    assert!(
        e.text(window::INSPECTOR_SUBTITLE)
            .ends_with("no longer listed"),
        "{}",
        e.text(window::INSPECTOR_SUBTITLE)
    );
    assert!(e.shown(INSPECTOR_STATUS));
    assert_eq!(e.text(window::STATUS_LEFT), "35 processes · none selected");
    // Its record is no target: neither tag command applies to it.
    for node in [
        TAG_TOGGLE,
        TB_TAG,
        CR_TAG,
        MP_TAG_DESCENDANTS,
        ACTION_PREPARE,
    ] {
        assert!(!e.enabled(node), "{node:?}");
    }
}

/// A tag whose commit was refused was put back: the window never says it,
/// and the button still offers what a click does.
#[test]
fn a_refused_tag_is_not_mirrored_in_the_window() {
    let mut e = Explorer::start();
    e.select_process(4410);
    e.click(TB_PAUSE);
    e.refuse(|operation| sets(operation, TAGS_STATUS, TEXT));
    e.click(TB_TAG);
    e.allow();
    assert_eq!(e.label(TAG_TOGGLE), "Tag");
    assert_eq!(e.text(window::inspector_field(5).value), "None");
    assert_eq!(e.headings(TABLE).last().map(String::as_str), Some(""));
    e.click(TB_TAG);
    assert_eq!(e.label(TAG_TOGGLE), "Untag");
    assert_eq!(e.text(window::inspector_field(5).value), "Tagged");
}

/// Tag applies to process rows the view publishes: not to a filtered one, and
/// not to a thread, which is counted as a thread and not as a process.
#[test]
fn tag_applies_to_shown_processes_and_threads_are_counted_apart() {
    let mut e = Explorer::start();
    e.select_process(4410);
    assert!(e.enabled(TAG_TOGGLE));
    e.type_text(FILTER_INPUT, "kthreadd");
    assert!(!e.enabled(TAG_TOGGLE) && !e.enabled(TB_TAG));
    assert!(!e.enabled(ACTION_PREPARE) && !e.enabled(TB_TERMINATE));
    assert_eq!(
        e.text(window::STATUS_LEFT),
        "1 of 36 processes · none selected · filter \"kthreadd\""
    );
    e.type_text(FILTER_INPUT, "");
    e.alter(|snapshot| {
        let worker = snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(4410))
            .unwrap()
            .clone();
        let mut threads = ThreadRecords::with_limit(16);
        for tid in [4_411, 4_412] {
            let mut thread = worker.clone();
            thread.key.thread = Some(ThreadIdentity {
                tid,
                creation: CreationToken::Opaque(format!("thread-{tid}")),
            });
            thread.kind = Observed::Known(TaskKind::Thread);
            thread.display_name = DisplayName::from(format!("worker-{tid}").as_str());
            threads.records.push(thread);
        }
        snapshot.threads = ThreadScan::Read(threads);
    });
    e.flip(MV_USER_THREADS);
    e.refresh_at(3_000);
    assert_eq!(
        e.text(window::STATUS_LEFT),
        "36 processes, 2 threads · 1 selected"
    );
    let thread = e.row(MODEL, 1, &Value::from("worker-4411"));
    e.select(TABLE, thread);
    assert_eq!(
        e.text(window::STATUS_LEFT),
        "36 processes, 2 threads · 1 selected"
    );
    assert!(!e.enabled(TAG_TOGGLE) && !e.enabled(TAG_DESCENDANTS));
}

/// Choosing History, whose window commit is refused, is made good by the next
/// command, paused or not: choosing it again is one.
#[test]
fn a_refused_history_tab_is_published_by_the_next_command() {
    for again in [MV_HISTORY, TB_TAG] {
        let mut e = Explorer::start();
        e.select_process(4410);
        e.click(TB_PAUSE);
        e.refuse(|operation| sets(operation, window::PAGE_HISTORY, PropertyRef::VISIBILITY));
        e.flip(MV_HISTORY);
        assert!(!e.shown(window::PAGE_HISTORY));
        assert!(lock_view(&e.view).window_due());
        e.allow();
        if again == MV_HISTORY {
            e.flip(again);
        } else {
            e.click(again);
        }
        assert!(e.shown(window::PAGE_HISTORY), "{again:?}");
        assert_eq!(
            e.chosen(window::PAGES),
            Some(window::PAGE_HISTORY.get()),
            "{again:?}"
        );
        assert!(e.checked(MV_HISTORY));
        assert!(!lock_view(&e.view).window_due());
    }
}

/// A toolbar toggle whose change was refused is put back to the state the
/// server holds, and one that commits says it once.
#[test]
fn a_refused_graphs_or_inspector_toggle_is_put_back() {
    for (toggle, node) in [
        (TB_GRAPHS, window::GRAPH_BAND),
        (TB_INSPECTOR, window::PROCESS_INSPECTOR),
        (window::FILTER_BAR_TOGGLE, window::FILTER_BAR),
    ] {
        let mut e = Explorer::start();
        let on = e.checked(toggle);
        let sent = |e: &Explorer, revision: u64| -> Vec<Operation> {
            e.transactions_since(revision)
                .into_iter()
                .flatten()
                .filter(|operation| {
                    sets(operation, toggle, PropertyRef::VALUE)
                        || sets(operation, node, PropertyRef::VISIBILITY)
                })
                .collect()
        };
        e.refuse(move |operation| sets(operation, node, PropertyRef::VISIBILITY));
        let revision = e.session.current_revision();
        e.flip(toggle);
        assert_eq!(
            sent(&e, revision),
            [Operation::set_property(toggle, PropertyRef::VALUE, on)],
            "{toggle:?}: put back"
        );
        e.allow();
        let revision = e.session.current_revision();
        e.flip(toggle);
        assert_eq!(sent(&e, revision).len(), 2, "{toggle:?}: one of each");
        assert_eq!(e.checked(toggle), !on);
    }
}

/// A saved view whose publication was refused is in the file and is the
/// active view. The sheet stays, nothing acts on it unseen, and the next
/// request publishes it without writing the file again.
#[test]
fn a_saved_view_that_was_not_published_is_published_by_the_next_request() {
    for (next, sheet) in [(VIEW_NAME_SAVE, false), (MV_SAVED_DELETE, true)] {
        let mut e = Explorer::start();
        let saved = |e: &Explorer| {
            let views = e.saved.lock().unwrap();
            let settings = views.settings();
            (settings.views.len(), settings.active)
        };
        // A save replaces the file, and moves what it held to the backup:
        // the file's identity and both texts tell whether one was made.
        let file = |e: &Explorer| {
            use std::os::unix::fs::MetadataExt;
            let views = e.saved.lock().unwrap();
            let path = views.store().path().to_path_buf();
            (
                std::fs::metadata(&path).unwrap().ino(),
                std::fs::read_to_string(&path).unwrap(),
                std::fs::read_to_string(views.store().backup_path()).unwrap(),
            )
        };
        // Two views, so Delete Active View applies.
        e.click(MV_SAVED_SAVE);
        e.type_text(SAVED_VIEW_NAME_INPUT, "Home");
        e.click(VIEW_NAME_SAVE);
        e.click(MV_SAVED_SAVE);
        e.type_text(SAVED_VIEW_NAME_INPUT, "Work");
        e.refuse(|operation| sets(operation, SAVED_VIEWS_STATUS, TEXT));
        e.click(VIEW_NAME_SAVE);
        assert_eq!(saved(&e), (3, Some(2)));
        let written = file(&e);
        assert!(written.1.contains("Work") && !written.2.contains("Work"));
        assert!(e.presented(Sheet::ViewName(NameUse::Save)));
        assert_eq!(e.chosen(TB_SAVED_VIEW), Some(saved_item(1).get()));
        e.allow();
        e.click(next);
        assert_eq!(saved(&e), (3, Some(2)), "{next:?} did nothing else");
        assert_eq!(file(&e), written);
        assert_eq!(e.chosen(TB_SAVED_VIEW), Some(saved_item(2).get()));
        assert_eq!(e.label(MV_SAVED_3), "Work");
        assert_eq!(e.presented(Sheet::ViewName(NameUse::Save)), sheet);
    }
}

/// Restoring the defaults writes once too: a second write would replace the
/// backup, which holds the user's views, with the defaults.
#[test]
fn restored_defaults_that_were_not_published_are_not_written_twice() {
    let mut e = Explorer::start();
    e.click(MV_SAVED_SAVE);
    e.type_text(SAVED_VIEW_NAME_INPUT, "Work");
    e.click(VIEW_NAME_SAVE);
    let backup = |e: &Explorer| {
        std::fs::read_to_string(e.saved.lock().unwrap().store().backup_path()).unwrap()
    };
    e.refuse(|operation| sets(operation, SAVED_VIEWS_STATUS, TEXT));
    e.click(MV_SAVED_RESTORE);
    assert!(backup(&e).contains("Work"));
    assert_eq!(e.chosen(TB_SAVED_VIEW), Some(saved_item(1).get()));
    e.allow();
    e.click(MV_SAVED_RESTORE);
    assert!(backup(&e).contains("Work"));
    assert_eq!(e.chosen(TB_SAVED_VIEW), Some(saved_item(0).get()));
}

/// A view may be named as an active one's button reads: which view is active
/// comes from the server's own list.
#[test]
fn a_view_named_as_an_active_one_is_not_taken_for_it() {
    let mut e = Explorer::start();
    e.click(MV_SAVED_SAVE);
    e.type_text(SAVED_VIEW_NAME_INPUT, "Work (active)");
    e.click(VIEW_NAME_SAVE);
    assert!(e.checked(MV_SAVED_2) && !e.checked(MV_SAVED_1));
    assert_eq!(e.label(MV_SAVED_2), "Work (active)");
    e.flip(MV_SAVED_1);
    assert!(e.checked(MV_SAVED_1) && !e.checked(MV_SAVED_2));
    assert_eq!(e.label(MV_SAVED_2), "Work (active)");
    assert_eq!(e.chosen(TB_SAVED_VIEW), Some(saved_item(0).get()));
}

/// The device a page is about, its table's selection and the status bar's
/// count are one thing: after a refused change, a saved view with another
/// device or with none, and a device that left.
#[test]
fn a_device_page_its_table_and_the_status_bar_name_one_device() {
    let page = window::device_page(Panel::Disk).unwrap();
    let mut e = Explorer::start();
    e.show_page(Page::Disks);
    let whole = e.device(disks::DISK_MODEL, "nvme0n1");
    let other = e.device(disks::DISK_MODEL, "loop0");
    let of = |e: &Explorer| (e.text(page.name), e.text(window::STATUS_LEFT));
    let one = |name: &str| (name.to_string(), "12 devices · 1 selected".to_string());
    e.select(disks::DISK_TABLE, whole);
    assert_eq!(of(&e), one("nvme0n1"));
    assert_eq!(e.promoted(disks::DISK_TABLE), None, "the client's own");

    // The other's series are refused: the page keeps the first, and the
    // table, which shows the other, is brought back to it.
    let graph = page.graph;
    e.refuse(move |operation| sets(operation, graph, PropertyRef::VALUE_DESCRIPTION));
    e.select(disks::DISK_TABLE, other);
    assert_eq!(of(&e), one("nvme0n1"));
    assert_eq!(e.promoted(disks::DISK_TABLE), Some(whole.get()));
    e.allow();
    e.refresh_at(3_000);
    assert_eq!(of(&e), one("nvme0n1"));
    let selected = lock_view(&e.view).selected_devices()[0].clone().unwrap();
    assert_eq!(selected.name(), "nvme0n1");

    // A view saved with the first, applied over the other.
    e.click(MV_SAVED_SAVE);
    e.type_text(SAVED_VIEW_NAME_INPUT, "First");
    e.click(VIEW_NAME_SAVE);
    e.select(disks::DISK_TABLE, other);
    assert_eq!(of(&e), one("loop0"));
    assert_eq!(e.promoted(disks::DISK_TABLE), None);
    e.flip(MV_SAVED_2);
    assert_eq!(of(&e), one("nvme0n1"));
    assert_eq!(e.promoted(disks::DISK_TABLE), Some(whole.get()));

    // The default view has no device: none is selected. A client keeps what
    // its user selected through a withdrawal, so the row it shows is promoted
    // before the promotion is withdrawn.
    e.select(disks::DISK_TABLE, other);
    let revision = e.session.current_revision();
    e.flip(MV_SAVED_1);
    let none = (
        "No disk selected".to_string(),
        "12 devices · none selected".to_string(),
    );
    assert_eq!(of(&e), none);
    let steps: Vec<Operation> = e
        .transactions_since(revision)
        .into_iter()
        .flatten()
        .filter(|operation| sets(operation, disks::DISK_TABLE, PropertyRef::VALUE))
        .collect();
    assert_eq!(
        steps,
        [
            Operation::set_property(disks::DISK_TABLE, PropertyRef::VALUE, Value::ItemId(other)),
            Operation::clear_property(disks::DISK_TABLE, PropertyRef::VALUE),
        ]
    );

    // A selected device that leaves is no longer selected.
    e.select(disks::DISK_TABLE, other);
    e.alter(|snapshot| {
        if let Ok(disks) = &mut snapshot.system.disks {
            disks
                .devices
                .retain(|device| device.counters.name != "loop0");
        }
    });
    e.refresh_at(4_000);
    assert_eq!(
        of(&e),
        (
            "No disk selected".to_string(),
            "11 devices · none selected".to_string()
        )
    );
}

/// An interface renamed while it is selected is the same interface: its page
/// calls it what the table does.
#[test]
fn a_renamed_interface_is_named_as_the_table_names_it() {
    let page = window::device_page(Panel::Network).unwrap();
    let mut e = Explorer::start();
    let item = e.device(network::NETWORK_MODEL, "ens5");
    e.select(network::NETWORK_TABLE, item);
    assert_eq!(e.text(page.name), "ens5");
    e.alter(|snapshot| {
        if let Ok(network) = &mut snapshot.system.network {
            for interface in &mut network.interfaces {
                if interface.counters.name == "ens5" {
                    interface.counters.name = "wan0".to_string();
                }
            }
        }
    });
    e.refresh_at(3_000);
    assert_eq!(e.device(network::NETWORK_MODEL, "wan0"), item);
    assert_eq!(e.text(page.name), "wan0");
}

/// Swap's Bar and Text styles both show: the bar while it is one and swap is
/// configured, at the share its text states.
#[test]
fn swap_shows_the_style_customize_layout_gives_it() {
    let mut e = Explorer::start();
    assert!(!e.shown(window::METER_SWAP_BAR), "the fixture has no swap");
    e.alter(|snapshot| {
        snapshot.system.swap = Ok(SwapFigures {
            total: 8 << 30,
            free: 6 << 30,
        });
    });
    e.refresh_at(3_000);
    assert_eq!(e.text(window::METER_SWAP), "2.0 GiB of 8.0 GiB");
    assert!(e.shown(window::METER_SWAP_BAR));
    assert_eq!(
        e.property(window::METER_SWAP_BAR, PropertyRef::VALUE),
        Some(Value::Float64(0.25))
    );
    let swap = Item::Meter(srui_process_explorer::meters::Meter::Swap);
    e.arrange(swap, Arrange::Style, None);
    assert!(!e.shown(window::METER_SWAP_BAR));
    assert_eq!(e.text(window::METER_SWAP), "2.0 GiB of 8.0 GiB");
}

/// Refresh now asks the loop for one sample, from the toolbar and from the
/// View menu as from the shell's button, and not while the view is paused.
#[test]
fn both_refresh_commands_ask_for_a_sample() {
    for button in [TB_REFRESH, MV_REFRESH, SAMPLING_REFRESH] {
        let mut e = Explorer::start();
        let asked = |e: &Explorer| lock_view(&e.view).sampling().sample_requested();
        assert!(!asked(&e));
        e.click(button);
        assert!(asked(&e), "{button:?}");
        e.click(TB_PAUSE);
        assert!(!asked(&e) && !e.enabled(button), "{button:?} while paused");
        refresh::refresh_requested(&e.view, &e.session);
        assert!(!asked(&e), "{button:?} while paused");
    }
}

/// The status line names every filter in force and the mode however long a
/// filter is: each one's own text gives way, never the filter.
#[test]
fn a_long_filter_leaves_the_other_filters_and_the_mode_in_the_status_line() {
    let mut e = Explorer::start();
    e.type_text(FILTER_INPUT, LONG_FILTER);
    e.type_text(OWNER_INPUT, "srui");
    e.type_text(PID_SET_INPUT, "4410 4409 4405 4381 4380 4377 1 2 15");
    e.flip(MV_HISTORY);
    let line = e.text(window::STATUS_LEFT);
    assert!(
        line.chars().count() <= window::MAX_VISIBLE_TEXT_CHARS,
        "{line}"
    );
    for part in [
        " · filter \"wo",
        " · user: srui",
        " · PIDs: 4410",
        "recorded history",
    ] {
        assert!(line.contains(part), "{part} in {line}");
    }
}

const LONG_FILTER: &str = "worker|worker|worker|worker|worker|worker|worker|worker|worker|worker|\
     worker|worker|worker|worker|worker|worker|worker|worker|worker|worker|worker|worker";

/// What `run.sh` removes is what the srtop it started could have left: its
/// settings only where that run had them, its own temporary files by its
/// process ID, and nothing else in the directory, which then stays.
#[test]
fn run_sh_removes_only_its_own_srtops_files() {
    use std::process::{Command, Stdio};
    let script = include_str!("../run.sh");
    let start = script.find("cleanup() {").expect("run.sh has cleanup");
    let end = start + script[start..].find("\n}\n").expect("cleanup ends") + 3;
    let cleanup = &script[start..end];
    let run = |saved_views: &str, files: &[&str]| {
        let dir = TempDir::new();
        // `PID` is the process ID of the srtop stand-in.
        let program = format!(
            "{cleanup}\ndir=\"$1\"; saved_views=\"$2\"; shift 2\nsleep 30 & server=$!\n\
             for name in \"$@\"; do : > \"$dir/${{name/PID/$server}}\"; done\ncleanup"
        );
        let output = Command::new("bash")
            .args(["-c", &program, "run.sh"])
            .arg(&dir.0)
            .arg(saved_views)
            .args(files)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&dir.0)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        left.sort();
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        (dir.0.exists(), left, said)
    };
    let own = [
        "settings",
        "settings.bak",
        "settings.tmp.PID",
        "settings.bak.tmp.PID",
    ];
    let (exists, left, said) = run("1", &own);
    assert!(!exists && said.is_empty(), "{left:?} {said}");
    let (exists, left, said) = run("1", &[&own[..], &["settings.tmp.notes"]].concat());
    assert!(exists && said.contains("run.sh: kept "), "{said}");
    assert_eq!(left, ["settings.tmp.notes"]);
    // A mode that asked for no settings removes none.
    let (exists, left, said) = run("", &["settings", "settings.tmp.1"]);
    assert!(exists && said.contains("run.sh: kept "), "{said}");
    assert_eq!(left, ["settings", "settings.tmp.1"]);
}

/// The caption under the history graphs says how long samples are kept:
/// minutes only where they are whole.
#[test]
fn the_history_caption_states_the_whole_retention() {
    let e = Explorer::start();
    for (seconds, kept) in [(119, "kept 119 s"), (120, "kept 2 min"), (45, "kept 45 s")] {
        let config = HistoryConfig::new(Duration::from_secs(seconds)).unwrap();
        let recording = Recording::new(
            RecordingId::new(0x0119),
            UNIX_EPOCH + Duration::from_secs(1_798_590_420),
            Duration::ZERO,
        );
        lock_view(&e.view)
            .enable_history_with(&e.session, History::new(config, recording))
            .unwrap();
        lock_view(&e.view)
            .set_window(&e.session, dashboard::WindowChange::Refresh)
            .unwrap();
        let caption = e.text(window::HISTORY_CAPTION);
        assert!(caption.ends_with(kept), "{seconds}: {caption}");
    }
}

/// Refuses the disk section of a sample, and with it all that follows it.
fn disk_rows(operation: &Operation) -> bool {
    matches!(operation, Operation::ModelUpdate { id, .. } if *id == disks::DISK_MODEL)
}

/// A resumed scan that reached no graph replaced nothing: the figures are
/// still the paused ones and say so, and go stale when no scan follows.
#[test]
fn a_resume_lasts_until_the_dashboard_holds_a_sample() {
    let mut e = Explorer::start();
    e.select_process(4410);
    e.refresh_at(3_000);
    let read = e.figures();
    e.click(TB_PAUSE);
    *e.clock.0.lock().unwrap() = Duration::from_millis(60_000);
    e.click(TB_PAUSE);
    e.refuse(disk_rows);
    e.refresh_failing_at(60_500);
    assert!(
        e.text(window::STATUS_RIGHT)
            .starts_with("Resuming · Sampled "),
        "{}",
        e.text(window::STATUS_RIGHT)
    );
    assert_eq!(e.figures(), read);
    e.allow();
    e.stale_timer_at(62_999);
    assert_eq!(e.figures(), read);
    e.stale_timer_at(63_000);
    assert_eq!(e.figures(), ["stale"; 9]);
    assert!(e
        .text(window::STATUS_RIGHT)
        .starts_with("Resuming · Stale · Sampled "));
    e.refresh_at(64_000);
    assert!(e.text(window::STATUS_RIGHT).starts_with("Sampled "));
}

/// The inspected process's figures are its graphs' sample's, beside them and
/// under the time the status bar states, though its newer row committed.
#[test]
fn the_inspected_figures_are_the_sample_the_graphs_hold() {
    let mut e = Explorer::start();
    e.select_process(4410);
    e.refresh_at(3_000);
    let row = |e: &Explorer| {
        e.rows_of(MODEL)
            .into_iter()
            .find(|row| row.iter().any(|cell| cell == "rdash-busy"))
            .unwrap()
    };
    let (held, listed) = (e.figures(), row(&e));
    e.refuse(disk_rows);
    e.refresh_failing_at(4_000);
    assert_ne!(row(&e), listed, "the newer row committed");
    assert_eq!(e.figures(), held);
    e.allow();
    e.refresh_at(5_000);
    assert_ne!(e.figures(), held);
}

/// Rows a scan could not commit are counted once a republication commits
/// them.
#[test]
fn a_republication_that_brings_a_scans_rows_brings_its_count() {
    let mut e = Explorer::start();
    e.alter(|snapshot| {
        let mut added = snapshot.records[0].clone();
        added.key.pid = Observed::Known(9_999);
        added.key.creation = CreationToken::Opaque("added".into());
        added.display_name = DisplayName::from("newcomer");
        snapshot.records.push(added);
    });
    e.refuse(|operation| matches!(operation, Operation::ModelInsert { id, .. } if *id == MODEL));
    e.refresh_failing_at(3_000);
    assert!(e.text(window::STATUS_LEFT).starts_with("36 processes · "));
    e.allow();
    e.type_text(FILTER_INPUT, "newcomer");
    assert!(
        e.text(window::STATUS_LEFT)
            .starts_with("1 of 37 processes · "),
        "{}",
        e.text(window::STATUS_LEFT)
    );
}

/// A device page says of its devices what its own table lists, whichever of
/// the other parts of that sample committed.
#[test]
fn a_device_pages_summary_is_its_tables() {
    let mut e = Explorer::start();
    e.show_page(Page::Disks);
    let page = window::device_page(Panel::Disk).unwrap();
    let disk = e.device(disks::DISK_MODEL, "nvme0n1");
    e.select(disks::DISK_TABLE, disk);
    let totals = window::device_inspector(Panel::Disk)
        .unwrap()
        .field(3)
        .value;
    let read = e.text(totals);
    e.alter(|snapshot| {
        if let Ok(disks) = &mut snapshot.system.disks {
            let mut added = disks.devices[11].clone();
            added.counters.name = "loop9".to_string();
            added.counters.minor = 109;
            disks.devices.push(added);
            disks.not_read = 1;
            disks.truncated = true;
        }
    });
    e.refuse(|operation| {
        matches!(operation, Operation::ModelUpdate { id, .. } if *id == network::NETWORK_MODEL)
    });
    e.refresh_failing_at(3_000);
    assert!(
        e.text(page.status)
            .starts_with("13 devices · host total unavailable"),
        "{}",
        e.text(page.status)
    );
    assert_eq!(e.text(window::STATUS_LEFT), "13 devices · 1 selected");
    let subtitle = window::device_inspector(Panel::Disk).unwrap().subtitle;
    assert!(e.text(subtitle).contains("not summed"));
    // What it measured is still the graphs' sample's.
    assert_eq!(e.text(totals), read);
    // And the device that has no figure there yet has none here.
    let added = e.device(disks::DISK_MODEL, "loop9");
    e.select(disks::DISK_TABLE, added);
    assert_eq!(e.text(page.name), "loop9");
    assert_eq!(e.text(totals), "Not sampled");
}

/// A promotion followed by its withdrawal, both still on their way, ends in
/// no selection: a row selected before either arrived is promoted, also when
/// it is the one the promotion named.
#[test]
fn a_selection_made_before_a_withdrawn_promotion_is_promoted_again() {
    let mut e = Explorer::start();
    let first = e.device(disks::DISK_MODEL, "nvme0n1");
    let other = e.device(disks::DISK_MODEL, "loop0");
    e.select(disks::DISK_TABLE, first);
    e.click(MV_SAVED_SAVE);
    e.type_text(SAVED_VIEW_NAME_INPUT, "First");
    e.click(VIEW_NAME_SAVE);
    e.select(disks::DISK_TABLE, other);
    let before = e.session.current_revision();
    e.flip(MV_SAVED_2);
    e.flip(MV_SAVED_1);
    assert_eq!(e.promoted(disks::DISK_TABLE), None);
    e.send_observed(
        disks::DISK_TABLE,
        TypeRef::EVENT_SELECTION_CHANGED,
        vec![(PropertyRef::VALUE, Value::ItemId(first))],
        before,
    );
    assert_eq!(e.promoted(disks::DISK_TABLE), Some(first.get()));
}
