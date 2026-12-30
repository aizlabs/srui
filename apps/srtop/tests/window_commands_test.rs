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
use srui_process_explorer::window::{self, Page};
use srui_process_explorer::*;
use srui_sdk::{
    EnumToken, ItemId, ModelId, NodeId, Operation, PropertyRef, TypeRef, Value, Visibility,
    ACTIVATE, TEXT, VALUE_CHANGED,
};
use srui_semantic_tree::{EditSeq, Event as DomainEvent};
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

/// srtop as `main` starts it with `--fake-host --dashboard --process-history
/// 900 --actions dry-run`: the dashboard's window and every handler these
/// tests drive.
struct Explorer {
    session: Arc<Session>,
    view: SharedView,
    source: HostFixtureSource,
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
        let session = Arc::new(Session::mint());
        let mut source = HostFixtureSource::default();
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
            SettingsStore::new(settings.0.join("srtop").join("settings")),
            "fake-host-v1",
        )));
        install_saved_views(&session, &view, &saved).unwrap();
        let gate = ActionGate::new(
            ActionMode::DryRun,
            Arc::new(DryRunExecutor::default()) as Arc<dyn ProcessActions>,
        );
        install_actions(&session, &view, &Arc::new(Mutex::new(gate))).unwrap();
        install_history_view(&session, &view).unwrap();
        let mut explorer = Self {
            session,
            view,
            source,
            clock,
            seq: 0,
            before,
            _settings: settings,
        };
        // Two more scans: every rate is measured and every graph holds samples.
        explorer.refresh_at(1_000);
        explorer.refresh_at(2_000);
        explorer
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
    assert_eq!(titles(&e, MV_SORT), ["PID ↑", "Name", "Resident", "CPU"]);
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
    assert_eq!(NODE_COUNT, 326);
    assert_eq!(e.session.node_count() - e.before, NODE_COUNT + 15 + 5 + 16);
}

/// window-chrome.md §10 check 1: the content's buttons, by state.
#[test]
fn the_content_holds_nine_buttons_and_eleven_with_the_filter_bar() {
    let mut e = Explorer::start();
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
        (CUSTOMIZE_DONE, "return"),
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
    assert_eq!(e.label(MV_SORT_PID), "PID ↑");
    let revision = e.session.current_revision();
    e.flip(MV_SORT_PID);
    assert_eq!(e.label(MV_SORT_PID), "PID ↓");
    assert_eq!(sent(&e, revision, MV_SORT_PID), [Value::Bool(true)]);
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
    assert!(e.text(ACTIONS_STATUS).starts_with("Prepared #1"));
    assert!(e.shown(ACTIONS_STATUS));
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
