//! PX-073-G16 acceptance in process: the Process Explorer window's regions
//! (window-chrome.md §§4, 6.3, 7, 10; dashboard.md §§4–7, 11; D1 §§7, 12,
//! 22, 23), on srtop started as `main` starts it with `--dashboard`, over the
//! deterministic host fixture (`--fake-host`).
//!
//! * The regions exist in section 4's order with its node types, and the
//!   dashboard adds exactly the nodes it says it adds.
//! * Showing or hiding the graphs is one `visibility` set in one
//!   transaction, and it moves the disk and network rates onto the meter
//!   line (§10 check 5).
//! * Each tab page holds its table; reporting another page shown changes
//!   nothing but the status bar.
//! * Selecting a device puts its identity, totals and series in its page's
//!   inspector with exactly one structural change (dashboard.md E3(e)), and
//!   the device tables no longer carry `Rate baseline` and `Identity`.
//! * No visible text of the approved regions is longer than 120 characters,
//!   and each explanation of section 6.3 is an `accessible_description` and
//!   in an About dialog (§10 check 4).
//! * No group has the same label as its only child (§10 check 7), in every
//!   layout of the cards and on every page (PX-073-G10).
//! * Every time names UTC.
//! * The content buttons of the approved regions are exactly the design's;
//!   every other button is on the temporary Commands page.
//! * The Graphs state and the inspector's visibility are part of a saved
//!   view (settings version 5), and a version 4 view shows both.

use srui_process_explorer::actions::{ActionGate, ActionMode, DryRunExecutor, ProcessActions};
use srui_process_explorer::dashboard::{
    is_dashboard_node, Panel, DRILL_FALLBACK, DRILL_GRAPH, FIRST_MODEL, GRAPHS, MODELS_PER_GRAPH,
    NODE_COUNT, PANELS_HIDDEN, PANEL_LAYOUT,
};
use srui_process_explorer::disks::{DISKS, DISK_MODEL, DISK_TABLE};
use srui_process_explorer::history::{History, HistoryConfig, Recording, RecordingId};
use srui_process_explorer::hostfixture::HostFixtureSource;
use srui_process_explorer::meters::{Meter, MeterAction};
use srui_process_explorer::network::{NETWORK, NETWORK_MODEL, NETWORK_TABLE};
use srui_process_explorer::procfs::MonotonicClock;
use srui_process_explorer::recorded;
use srui_process_explorer::refresh::{lock_view, ProcessView, SharedView};
use srui_process_explorer::settings::{self, SavedView, Settings};
use srui_process_explorer::summary::{FRESHNESS_TEXT, MEMORY_DETAIL, SUMMARY};
use srui_process_explorer::window::{self, Page};
use srui_process_explorer::{
    install_actions, install_dashboard, install_inspector, install_meter_handlers,
    install_owner_handlers, install_search_handlers, install_tag_handlers, saved_views,
    ACTION_CANCEL, ACTION_PREPARE, COLUMN, HEADING, INSPECTOR, INSPECTOR_COMMAND,
    INSPECTOR_HISTORY, METERS_STATUS, METER_TOGGLE_CPU, MODEL, OWNER_INPUT, OWNER_MINE, PID_GO,
    PID_INPUT, PID_SET_INPUT, SEARCH_INPUT, SEARCH_NEXT, SEARCH_PREVIOUS, SHELL_NODE_COUNT, STATUS,
    TABLE, TAG_TOGGLE, TREE,
};
use srui_sdk::{
    EnumToken, Icon, ItemId, ModelId, NodeId, Operation, PropertyRef, SplitAxis, TypeRef, Value,
    Visibility, ACTIVATE, TEXT, VALUE_CHANGED,
};
use srui_semantic_tree::{EditSeq, Event as DomainEvent};
use srui_sessiond::{EventOutcome, Session};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

const CLIENT: &[u8] = b"px073g16-client";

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
}

impl Explorer {
    fn start() -> Self {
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
        install_dashboard(&session, &view).unwrap();
        install_meter_handlers(&session, &view);
        install_search_handlers(&session, &view);
        install_owner_handlers(&session, &view);
        install_tag_handlers(&session, &view);
        install_inspector(&session, &view, None);
        let gate = ActionGate::new(
            ActionMode::DryRun,
            Arc::new(DryRunExecutor::default()) as Arc<dyn ProcessActions>,
        );
        install_actions(&session, &view, &Arc::new(Mutex::new(gate))).unwrap();
        let mut explorer = Self {
            session,
            view,
            source,
            clock,
            seq: 0,
            before,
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
            format!("px073g16-event-{}", self.seq),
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
            format!("px073g16-edit-{}", self.seq),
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

    /// The nodes of the window's content: everything under the shell's
    /// column but what is never shown ([`window::PARKED`]) and the sheets.
    fn in_approved_regions(&self, node: NodeId) -> bool {
        self.under(node, COLUMN)
            && !self.under(node, window::PARKED)
            && !self
                .children(COLUMN)
                .into_iter()
                .any(|child| self.kind(child) == TypeRef::DIALOG && self.under(node, child))
            // A collection's context menu is no part of its content.
            && ![
                srui_process_explorer::chrome::CM_TABLE,
                srui_process_explorer::chrome::CM_TREE,
            ]
            .into_iter()
            .any(|menu| self.under(node, menu))
    }
}

fn collapsed() -> Option<Value> {
    Some(Value::from(EnumToken::from(Visibility::Collapsed)))
}

/// The meter line's groups with what each holds, in the line's first order.
fn meter_groups() -> [(NodeId, Vec<NodeId>); 7] {
    [
        (
            window::METER_GROUP_GRAPHS,
            vec![window::GRAPHS_TOGGLE, window::GRAPHS_LABEL],
        ),
        (
            window::METER_GROUP_CPU,
            vec![
                window::METER_CPU_LABEL,
                window::METER_CPU_TEXT,
                window::METER_CPU_BAR,
            ],
        ),
        (
            window::METER_GROUP_MEMORY,
            vec![
                window::METER_MEMORY_LABEL,
                window::METER_MEMORY_TEXT,
                window::METER_MEMORY_BAR,
            ],
        ),
        (
            window::METER_GROUP_SWAP,
            vec![
                window::METER_SWAP_LABEL,
                window::METER_SWAP,
                window::METER_SWAP_BAR,
            ],
        ),
        (
            window::METER_GROUP_LOAD,
            vec![window::METER_LOAD_LABEL, window::METER_LOAD],
        ),
        (
            window::METER_GROUP_DISK,
            vec![window::METER_DISK_LABEL, window::METER_DISK],
        ),
        (
            window::METER_GROUP_NETWORK,
            vec![window::METER_NETWORK_LABEL, window::METER_NETWORK],
        ),
    ]
}

fn visible() -> Option<Value> {
    Some(Value::from(EnumToken::from(Visibility::Visible)))
}

/// A change of structure: a node created, deleted or moved, a model created,
/// or a graph's set of series changed (its `SeriesSet` model is the first of
/// each graph's models).
fn is_structural(operation: &Operation) -> bool {
    let series_set = |id: &ModelId| {
        let id = id.get();
        (FIRST_MODEL..FIRST_MODEL + GRAPHS * MODELS_PER_GRAPH).contains(&id)
            && (id - FIRST_MODEL).is_multiple_of(MODELS_PER_GRAPH)
    };
    match operation {
        Operation::CreateNode { .. }
        | Operation::DeleteNode { .. }
        | Operation::MoveNode { .. }
        | Operation::ReorderChildren { .. }
        | Operation::CreateModel { .. } => true,
        Operation::ModelInsert { id, .. }
        | Operation::ModelDelete { id, .. }
        | Operation::ModelUpdate { id, .. }
        | Operation::ModelResetRange { id, .. } => series_set(id),
        _ => false,
    }
}

#[test]
fn the_regions_are_section_4s_in_order_with_its_node_types() {
    let e = Explorer::start();
    // Top to bottom under the shell's column: the meter line, the graph
    // band, the pages and the status bar; then the sheets, which are not
    // laid out: the four About dialogs and PX-073-G14's four. What the
    // window does not show is a page that never has a tab.
    let regions = e.children(COLUMN);
    assert_eq!(
        regions[..4],
        [
            window::METER_LINE,
            window::GRAPH_BAND,
            window::PAGES,
            window::STATUS_BAR,
        ]
    );
    assert_eq!(
        regions[4..8],
        Panel::ALL.map(|panel| window::about(panel).dialog)
    );
    assert_eq!(
        regions[8..],
        [
            srui_process_explorer::chrome::CUSTOMIZE,
            srui_process_explorer::chrome::TERMINATE,
            srui_process_explorer::chrome::VIEW_NAME,
            srui_process_explorer::chrome::INTERVAL,
        ]
    );
    for sheet in &regions[4..] {
        assert_eq!(e.kind(*sheet), TypeRef::DIALOG);
        assert!(!e.shown(*sheet), "{sheet:?} is not presented");
    }
    assert_eq!(e.parent(window::PARKED), Some(window::PAGES));
    for (node, kind) in [
        (window::METER_LINE, TypeRef::ROW),
        (window::GRAPH_BAND, TypeRef::ROW),
        (window::PAGES, TypeRef::TABS),
        (window::STATUS_BAR, TypeRef::ROW),
    ] {
        assert_eq!(e.kind(node), kind, "{node:?}");
        assert!(e.shown(node), "{node:?} is shown");
    }
    assert_eq!(
        e.property(window::PARKED, PropertyRef::VISIBILITY),
        collapsed()
    );
    for panel in Panel::ALL {
        let dialog = window::about(panel).dialog;
        assert_eq!(e.kind(dialog), TypeRef::DIALOG);
        assert_eq!(
            e.property(dialog, PropertyRef::VISIBILITY),
            Some(Value::from(EnumToken::from(Visibility::Hidden))),
            "an About dialog is not presented until its info button is pressed"
        );
    }

    // The meter line: the Graphs disclosure button and its word, one compact
    // meter per shown meter, then the two rate texts.
    assert_eq!(e.label(window::METER_LINE), "Host summary");
    assert_eq!(
        e.children(window::METER_LINE),
        [
            window::METER_GROUP_GRAPHS,
            window::METER_GROUP_CPU,
            window::METER_GROUP_MEMORY,
            window::METER_GROUP_SWAP,
            window::METER_GROUP_LOAD,
            window::METER_UPTIME,
            window::METER_PROCESSES,
            window::METER_GROUP_DISK,
            window::METER_GROUP_NETWORK,
        ]
    );
    // Each meter is one group of its label, its value and its bar.
    for (group, members) in meter_groups() {
        assert_eq!(e.kind(group), TypeRef::ROW, "{group:?}");
        assert_eq!(e.children(group), members, "{group:?}");
    }
    // The disclosure is a chevron without a bezel (PX-073-G15).
    assert_eq!(
        e.property(window::GRAPHS_TOGGLE, PropertyRef::ROLE),
        Some(Value::from(EnumToken::from(srui_sdk::ActionRole::Quiet)))
    );
    assert_eq!(e.kind(window::GRAPHS_TOGGLE), TypeRef::BUTTON);
    assert_eq!(
        e.property(window::GRAPHS_TOGGLE, PropertyRef::ICON),
        Some(Value::from(EnumToken::from(Icon::DisclosureOpen)))
    );
    assert_eq!(e.label(window::GRAPHS_TOGGLE), "Hide graphs");
    assert_eq!(e.text(window::GRAPHS_LABEL), "Graphs");
    for (line, bar) in [
        (window::METER_CPU_TEXT, window::METER_CPU_BAR),
        (window::METER_MEMORY_TEXT, window::METER_MEMORY_BAR),
    ] {
        assert_eq!(e.kind(line), TypeRef::TEXT);
        assert_eq!(e.kind(bar), TypeRef::PROGRESS);
        assert!(matches!(
            e.property(bar, PropertyRef::VALUE),
            Some(Value::Float64(fraction)) if fraction > 0.0 && fraction < 1.0
        ));
    }
    // A meter is its name, small and secondary, then its value (PX-073-G15).
    for (name, words, value, figure) in [
        (
            window::METER_CPU_LABEL,
            "CPU",
            window::METER_CPU_TEXT,
            "25.6%",
        ),
        (
            window::METER_MEMORY_LABEL,
            "Memory",
            window::METER_MEMORY_TEXT,
            "2.9 GiB of 7.4 GiB",
        ),
        (window::METER_SWAP_LABEL, "Swap", window::METER_SWAP, "none"),
    ] {
        assert_eq!(e.text(name), words);
        assert_eq!(
            e.property(name, PropertyRef::ROLE),
            Some(Value::from(EnumToken::from(srui_sdk::TextRole::Caption)))
        );
        assert_eq!(e.text(value), figure);
        assert!(e.shown(name) && e.shown(value));
    }
    assert_eq!(e.text(window::METER_LOAD_LABEL), "Load");
    assert!(e.text(window::METER_LOAD).starts_with("0."));
    // Uptime and the process count are the status bar's: four meters fit
    // one line of a 760-point window.
    for line in [window::METER_UPTIME, window::METER_PROCESSES] {
        assert!(!e.shown(line));
    }
    assert!(e.text(window::STATUS_RIGHT).ends_with(" · up 1 h 53 min"));
    assert!(e.text(window::STATUS_LEFT).starts_with("36 processes"));
    assert_eq!(e.text(window::METER_DISK_LABEL), "");
    assert_eq!(e.text(window::METER_NETWORK_LABEL), "");
    // While the graphs are shown the rates are the cards', not the line's.
    assert_eq!(e.text(window::METER_DISK), "");
    assert_eq!(e.text(window::METER_NETWORK), "");

    // The graph band: one labelled group of one card per panel, each a
    // labelled group of its name and info button, its current figures, and
    // its graph with the fallback table.
    assert_eq!(e.label(window::GRAPH_BAND), "Graphs");
    assert_eq!(
        e.children(window::GRAPH_BAND),
        Panel::ALL.map(|panel| panel.ids().column)
    );
    for panel in Panel::ALL {
        let (ids, card) = (panel.ids(), window::card(panel));
        assert_eq!(e.kind(ids.column), TypeRef::COLUMN);
        assert_eq!(e.label(ids.column), window::card_name(panel));
        // A card (PX-073-G15): a labelled group a client draws with a
        // background and a border. CPU has a headline row, the figure and
        // a caption; Memory, Disk and Network have two series, leave the
        // headline to their graph's key and keep their figures line unshown.
        assert_eq!(
            e.property(ids.column, PropertyRef::ROLE),
            Some(Value::from(EnumToken::from(
                srui_sdk::Importance::Emphasized
            )))
        );
        match panel {
            Panel::Cpu => assert_eq!(
                e.children(ids.column),
                [card.header, window::CARD_CPU_HEADLINE, ids.body]
            ),
            Panel::Memory => assert_eq!(
                e.children(ids.column),
                [card.header, window::CARD_MEMORY_HEADLINE, ids.body]
            ),
            _ => {
                assert_eq!(
                    e.children(ids.column),
                    [card.header, card.figures, ids.body]
                );
                assert!(!e.shown(card.figures));
            }
        }
        assert_eq!(
            e.property(card.info, PropertyRef::ROLE),
            Some(Value::from(EnumToken::from(srui_sdk::ActionRole::Quiet)))
        );
        assert_eq!(
            e.children(card.header),
            [ids.heading, card.header_spacer, card.info]
        );
        assert_eq!(e.text(ids.heading), window::card_name(panel));
        assert_eq!(e.kind(card.info), TypeRef::BUTTON);
        assert_eq!(
            e.property(card.info, PropertyRef::ICON),
            Some(Value::from(EnumToken::from(Icon::Info)))
        );
        assert_eq!(e.label(card.info), window::about_label(panel));
        assert_eq!(e.kind(card.figures), TypeRef::TEXT);
        assert_eq!(e.children(ids.body), [ids.graph]);
        assert_eq!(e.children(ids.graph), [ids.fallback]);
        assert_eq!(e.kind(ids.fallback), TypeRef::TABLE);
    }
    assert_eq!(
        e.children(window::CARD_CPU_HEADLINE),
        [window::card(Panel::Cpu).figures, window::CARD_CPU_CAPTION]
    );
    assert_eq!(e.text(window::card(Panel::Cpu).figures), "25.6%");
    assert_eq!(e.text(window::CARD_CPU_CAPTION), "of 4 logical CPUs");
    // The other cards' figures are their graphs' own keys: each series is
    // named in one word, and the graph's summary states the figures.
    for (panel, words) in [
        (Panel::Memory, ["Used ", "Swap "]),
        (Panel::Disk, ["Read ", "Written "]),
        (Panel::Network, ["In ", "Out "]),
    ] {
        if panel != Panel::Memory {
            assert_eq!(e.text(window::card(panel).figures), "");
        }
        let summary = match e.property(panel.ids().graph, PropertyRef::VALUE_DESCRIPTION) {
            Some(Value::String(summary)) => summary,
            other => panic!("{other:?}"),
        };
        for word in words {
            assert!(summary.contains(word), "{summary}");
        }
    }

    // The pages: Processes, Disks, Network and Recorded; Alerts and
    // Explanations, which have no tab here; and what the window never shows.
    assert_eq!(
        e.children(window::PAGES),
        [
            window::PAGE_PROCESSES,
            window::PAGE_DISKS,
            window::PAGE_NETWORK,
            window::PAGE_RECORDED,
            window::PAGE_ALERTS,
            window::PAGE_EXPLANATIONS,
            window::PARKED,
        ]
    );
    for page in [
        window::PAGE_ALERTS,
        window::PAGE_EXPLANATIONS,
        window::PARKED,
    ] {
        assert_eq!(e.property(page, PropertyRef::VISIBILITY), collapsed());
    }
    for page in Page::ALL {
        assert_eq!(
            e.label(page.node()),
            page.title(),
            "a page's label titles its tab"
        );
    }
    assert_eq!(
        e.property(window::PAGES, PropertyRef::VALUE),
        Some(Value::ItemId(ItemId::new(window::PAGE_PROCESSES.get()))),
        "Processes is shown first"
    );
    // Processes: the Find row (the page's first child, aligned to its
    // trailing edge, which a client draws on the tab strip's line), the
    // filter bar, collapsed, and the table beside the inspector.
    assert_eq!(
        e.children(window::PAGE_PROCESSES),
        [window::FIND_ROW, window::FILTER_BAR, window::PROCESS_SPLIT]
    );
    assert_eq!(
        e.children(window::FIND_ROW),
        [
            window::FIND_COUNT,
            SEARCH_INPUT,
            SEARCH_PREVIOUS,
            SEARCH_NEXT,
            window::FILTER_BAR_TOGGLE,
        ]
    );
    for (button, icon) in [
        (SEARCH_PREVIOUS, Icon::Previous),
        (SEARCH_NEXT, Icon::Next),
        (window::FILTER_BAR_TOGGLE, Icon::Filter),
    ] {
        assert_eq!(
            e.property(button, PropertyRef::ICON),
            Some(Value::from(EnumToken::from(icon)))
        );
    }
    assert_eq!(e.kind(window::FILTER_BAR_TOGGLE), TypeRef::TOGGLE);
    assert_eq!(
        e.property(window::FILTER_BAR, PropertyRef::VISIBILITY),
        collapsed()
    );
    assert_eq!(
        e.children(window::FILTER_BAR),
        [
            PID_INPUT,
            PID_GO,
            OWNER_INPUT,
            PID_SET_INPUT,
            srui_process_explorer::chrome::FILTER_BAR_STATUS,
            window::FILTER_BAR_SPACER,
            window::FILTER_BAR_DONE,
        ]
    );
    assert_eq!(e.kind(window::PROCESS_SPLIT), TypeRef::SPLIT);
    assert_eq!(
        e.property(window::PROCESS_SPLIT, PropertyRef::SPLIT_AXIS),
        Some(Value::from(EnumToken::from(SplitAxis::SideBySide)))
    );
    assert_eq!(
        e.children(window::PROCESS_SPLIT),
        [window::PROCESS_LIST, window::PROCESS_INSPECTOR]
    );
    assert_eq!(e.children(window::PROCESS_LIST), [TABLE, TREE]);
    assert_eq!(e.kind(window::PROCESS_INSPECTOR), TypeRef::SCROLL);
    assert_eq!(e.children(window::PROCESS_INSPECTOR), [INSPECTOR]);
    // The inspector: its name and PID line; Tag and Terminate…, which opens
    // the Terminate sheet (PX-073-G14), right under them, where they are in
    // view at every height (PX-073-G20); identity and totals, the command line
    // and the graphs (two on one time axis, each with one value axis) under
    // the line of their title and the recording control.
    let inspector = e.children(INSPECTOR);
    let at = |node: NodeId| {
        inspector
            .iter()
            .position(|child| *child == node)
            .unwrap_or_else(|| panic!("{node:?} is in the inspector"))
    };
    assert!(at(INSPECTOR_COMMAND) < at(window::HISTORY_GROUP));
    // Under them the one line of what became of the process, or that this
    // server cannot terminate (PX-073-G21); collapsed while there is neither.
    assert_eq!(
        inspector[2..4],
        [
            window::INSPECTOR_ACTIONS,
            srui_process_explorer::ACTIONS_OBSERVED
        ],
        "{inspector:?}"
    );
    assert_eq!(*inspector.last().unwrap(), window::HISTORY_GROUP);
    assert_eq!(
        e.children(window::HISTORY_GROUP),
        [
            recorded::HISTORY_HEADER,
            window::HISTORY_CPU_ROW,
            DRILL_GRAPH,
            window::HISTORY_RESIDENT_ROW,
            window::DRILL_RESIDENT_GRAPH,
            window::HISTORY_CAPTION,
        ]
    );
    assert_eq!(
        e.children(recorded::HISTORY_HEADER),
        [
            window::HISTORY_HEADING,
            recorded::HISTORY_HEADER_SPACER,
            recorded::RECORD_BUTTON,
        ]
    );
    assert_eq!(e.children(DRILL_GRAPH), [DRILL_FALLBACK]);
    assert_eq!(
        e.children(window::DRILL_RESIDENT_GRAPH),
        [window::DRILL_RESIDENT_FALLBACK]
    );
    assert_eq!(
        e.children(window::INSPECTOR_ACTIONS),
        [TAG_TOGGLE, window::INSPECTOR_TERMINATE]
    );
    // The Terminate sheet's body holds a question only while one waits
    // (PX-073-G21), and its buttons are Cancel and, under an expired
    // question, Prepare as Ask Again. The shell's status line is not shown.
    assert_eq!(
        e.children(srui_process_explorer::chrome::TERMINATE_BODY),
        []
    );
    assert_eq!(
        e.children(srui_process_explorer::ACTIONS_ROW),
        [
            srui_process_explorer::ACTION_CANCEL,
            srui_process_explorer::ACTIONS_STATUS
        ]
    );
    assert!(e
        .children(window::PARKED)
        .contains(&srui_process_explorer::ACTIONS_ROW));
    assert_eq!(
        e.children(srui_process_explorer::chrome::TERMINATE_BUTTONS),
        [
            ACTION_PREPARE,
            srui_process_explorer::chrome::TERMINATE_SPACER,
            srui_process_explorer::chrome::TERMINATE_CANCEL,
        ]
    );
    // Disks and Network: one summary line in the page's first row, and the
    // table beside its inspector.
    for (panel, table) in [(Panel::Disk, DISK_TABLE), (Panel::Network, NETWORK_TABLE)] {
        let page = window::device_page(panel).unwrap();
        let extra = window::device_inspector(panel).unwrap();
        assert_eq!(e.children(page.page), [extra.summary_row, page.split]);
        assert_eq!(e.children(extra.summary_row), [page.status]);
        assert_eq!(e.kind(page.status), TypeRef::TEXT);
        assert_eq!(e.kind(page.split), TypeRef::SPLIT);
        assert_eq!(e.children(page.split), [table, page.inspector]);
        assert_eq!(e.kind(page.inspector), TypeRef::SCROLL);
        assert_eq!(e.children(page.inspector), [page.column]);
        // The inspector: a title, a subtitle, label/value rows and
        // Activity, a heading over the graph. The sentences that said the
        // same are kept, with their texts, where nothing is shown.
        assert_eq!(
            e.children(page.column),
            [page.name, extra.subtitle, extra.fields, page.activity]
        );
        assert_eq!(e.children(page.activity), [page.heading, page.graph]);
        assert_eq!(e.children(page.graph), [page.fallback]);
        for sentence in [
            page.kind,
            page.identity,
            page.totals,
            page.baseline,
            page.figures,
        ] {
            assert_eq!(e.parent(sentence), Some(window::PARKED), "{sentence:?}");
        }
    }
    // Recorded: the sentence of an empty page, or one line of headings, the
    // rows, which alone scroll, and one time axis; and what is kept, where and
    // for how long.
    assert_eq!(
        e.children(window::PAGE_RECORDED),
        [
            recorded::RECORDED_EMPTY,
            recorded::RECORDED_FIGURE,
            recorded::RECORDED_NOTE,
        ]
    );
    assert_eq!(
        e.children(recorded::RECORDED_FIGURE),
        [
            recorded::RECORDED_HEADINGS,
            recorded::RECORDED_RULE_ABOVE,
            recorded::RECORDED_LIST,
            recorded::RECORDED_RULE_BELOW,
            recorded::RECORDED_AXIS,
        ]
    );
    assert_eq!(
        [
            recorded::RECORDED_PROCESS_HEADING,
            recorded::RECORDED_CPU_HEADING,
            recorded::RECORDED_RESIDENT_HEADING,
        ]
        .map(|heading| e.text(heading)),
        ["Process", "CPU, % of one CPU", "Resident memory"]
    );
    assert_eq!(
        e.children(recorded::RECORDED_LIST),
        [recorded::RECORDED_ENTRIES]
    );
    let places: Vec<NodeId> = (0..4)
        .map(recorded::entry)
        .flat_map(|ids| [ids.rule, ids.row])
        .collect();
    assert_eq!(e.children(recorded::RECORDED_ENTRIES), places);
    // A row: who it is with its one button, then two graphs under their
    // figures. The three columns of the headings, the rows and the axis are
    // made alike: one fixed, two that share the rest from one basis.
    let hints = |node: NodeId| {
        [
            PropertyRef::MINIMUM_SIZE,
            PropertyRef::MAXIMUM_SIZE,
            PropertyRef::PREFERRED_SIZE,
            PropertyRef::GROW,
        ]
        .map(|property| e.property(node, property))
    };
    let columns = [
        recorded::RECORDED_PROCESS_HEADING,
        recorded::RECORDED_CPU_HEADING,
        recorded::RECORDED_RESIDENT_HEADING,
    ]
    .map(hints);
    assert!(columns[0][0].is_some() && columns[1][2].is_some() && columns[1] == columns[2]);
    assert_eq!(
        [
            recorded::RECORDED_AXIS_SPACER,
            recorded::RECORDED_CPU_AXIS.row,
            recorded::RECORDED_RESIDENT_AXIS.row,
        ]
        .map(hints),
        columns
    );
    for ids in (0..4).map(recorded::entry) {
        assert_eq!(
            e.children(ids.row),
            [ids.side, ids.cpu.column, ids.resident.column]
        );
        assert_eq!(
            [ids.side, ids.cpu.column, ids.resident.column].map(hints),
            columns
        );
        assert_eq!(
            e.children(ids.side),
            [ids.above, ids.text, ids.stop, ids.remove, ids.below]
        );
        assert_eq!(e.children(ids.text), [ids.name, ids.process, ids.state]);
        for cell in [ids.cpu, ids.resident] {
            assert_eq!(e.children(cell.column), [cell.line, cell.graph]);
            assert_eq!(
                e.children(cell.line),
                [cell.now, cell.summary, cell.spacer, cell.top]
            );
            assert_eq!(e.children(cell.graph), [cell.fallback]);
            assert_eq!(e.kind(cell.fallback), TypeRef::TABLE);
        }
    }
    assert_eq!(e.parent(window::FIND_SPACER), Some(window::PARKED));
    // The status bar: the shown page's rows on the left, the sample on the right.
    assert_eq!(
        e.children(window::STATUS_BAR),
        [
            window::STATUS_LEFT,
            window::STATUS_SPACER,
            window::STATUS_RIGHT,
        ]
    );
    assert_eq!(e.text(window::STATUS_LEFT), "36 processes · none selected");
    assert_eq!(
        e.text(window::STATUS_RIGHT),
        "Sampled 2026-12-30 00:27:02 UTC · every 1 s · fake-host-v1 · up 1 h 53 min"
    );
}

#[test]
fn the_dashboard_adds_exactly_its_node_count() {
    let e = Explorer::start();
    let nodes = e.nodes();
    let added: Vec<NodeId> = nodes
        .iter()
        .copied()
        .filter(|node| is_dashboard_node(*node))
        .collect();
    assert_eq!(
        added.len(),
        NODE_COUNT,
        "dashboard.md §7 as PX-073-G14 restates it"
    );
    assert_eq!(window::NODE_COUNT, 101);
    // PX-073-G20 took 13 of the Live and History, History Time and Follow
    // items out, and added 139: the Recorded page (21 and four rows of 27,
    // of which each has its two graphs with their tables and figures), the
    // recording control with its line (3), its three menu items with their
    // separators (6) and Show Recorded (1).
    assert_eq!(srui_process_explorer::chrome::NODE_COUNT, 135);
    assert_eq!(recorded::NODE_COUNT, 21 + 4 * 27 + 3 + 6 + 1);
    // 36 of the visual pass, and 61 of its second round: 7 meter groups,
    // the Memory card's headline row and caption, the two device pages'
    // summary rows, their inspectors' subtitles and label/value rows (20
    // and 17), the About sheets' titles and button rows (12) and the
    // Terminate sheet's deadline line. And the Swap meter's bar.
    assert_eq!(window::VISUAL_NODE_COUNT, 98);
    assert_eq!(NODE_COUNT, 514);
    // Every node of the window's ranges exists: none is reserved and unused.
    for id in (window::FIRST_NODE.get()..=window::LAST_NODE.get())
        .chain(window::FIRST_VISUAL_NODE.get()..=window::LAST_VISUAL_NODE.get())
        .chain(
            (recorded::FIRST_NODE.get()..=recorded::LAST_NODE.get())
                .filter(|id| recorded::is_node(NodeId::new(*id))),
        )
    {
        assert!(nodes.contains(&NodeId::new(id)), "node {id} exists");
    }
    // The shell's nodes are all still there, moved and never deleted (§6.2),
    // but Follow's three: nothing can turn it on unseen (PX-073-G20).
    assert_eq!(e.before, SHELL_NODE_COUNT);
    for node in srui_process_explorer::shell_node_ids() {
        let follow = [
            srui_process_explorer::FOLLOW_ROW,
            srui_process_explorer::FOLLOW_TOGGLE,
            srui_process_explorer::FOLLOW_STATUS,
        ]
        .contains(&node);
        assert_eq!(nodes.contains(&node), !follow, "{node:?}");
    }
    // The two-pane layout's nodes are gone for good: never created, so
    // their IDs are never reused.
    for retired in (150..=155)
        .chain([158, 164, 170, 176, 182, 202, 203])
        // The Live | History choice and items, and Follow's (PX-073-G20).
        .chain([334, 372])
        .chain(356..=366)
    {
        assert!(!nodes.contains(&NodeId::new(retired)), "node {retired}");
    }
}

#[test]
fn hiding_the_graphs_is_one_visibility_set_and_moves_the_rates_to_the_meter_line() {
    let mut e = Explorer::start();
    e.select_process(4410);
    let target = lock_view(&e.view).inspector().selected();
    assert!(target.is_some());
    let revision = e.session.current_revision();
    e.click(window::GRAPHS_TOGGLE);
    let transactions = e.transactions_since(revision);
    assert_eq!(transactions.len(), 1, "one transaction: {transactions:?}");
    let operations = &transactions[0];
    assert!(
        operations
            .iter()
            .all(|operation| matches!(operation, Operation::SetProperty { .. })),
        "scalar sets only, nothing created, deleted or moved: {operations:?}"
    );
    let visibility: Vec<NodeId> = operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::SetProperty { id, property, .. } if *property == PropertyRef::VISIBILITY => {
                Some(*id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(visibility, [window::GRAPH_BAND], "one node's visibility");
    assert_eq!(
        e.property(window::GRAPH_BAND, PropertyRef::VISIBILITY),
        collapsed()
    );
    // The disclosure button shows the new state and says what a click does.
    assert_eq!(e.label(window::GRAPHS_TOGGLE), "Show graphs");
    assert_eq!(
        e.property(window::GRAPHS_TOGGLE, PropertyRef::ICON),
        Some(Value::from(EnumToken::from(Icon::DisclosureClosed)))
    );
    // No current figure is lost: the meter line carries the two rates.
    let disk = e.text(window::METER_DISK);
    assert_eq!(e.text(window::METER_DISK_LABEL), "Disk");
    assert!(
        disk.contains(" read · ") && disk.ends_with(" written"),
        "{disk}"
    );
    let network = e.text(window::METER_NETWORK);
    assert_eq!(e.text(window::METER_NETWORK_LABEL), "Network");
    assert!(
        network.contains(" in · ") && network.ends_with(" out"),
        "{network}"
    );
    assert!(lock_view(&e.view)
        .dashboard()
        .is_some_and(|d| !d.graphs_shown()));
    // The selection, and every graph's history, are untouched.
    assert_eq!(lock_view(&e.view).inspector().selected(), target);
    // A sample while hidden still records: the band comes back with it.
    e.refresh_at(3_000);
    let revision = e.session.current_revision();
    e.click(window::GRAPHS_TOGGLE);
    let transactions = e.transactions_since(revision);
    assert_eq!(transactions.len(), 1);
    assert!(transactions[0]
        .iter()
        .all(|operation| matches!(operation, Operation::SetProperty { .. })));
    assert_eq!(
        e.property(window::GRAPH_BAND, PropertyRef::VISIBILITY),
        visible()
    );
    assert_eq!(e.label(window::GRAPHS_TOGGLE), "Hide graphs");
    assert_eq!(e.text(window::METER_DISK), "");
    assert_eq!(e.text(window::METER_NETWORK), "");
}

#[test]
fn each_page_holds_its_table_and_a_page_report_changes_only_the_status_bar() {
    let mut e = Explorer::start();
    for (table, page) in [
        (TABLE, window::PAGE_PROCESSES),
        (TREE, window::PAGE_PROCESSES),
        (DISK_TABLE, window::PAGE_DISKS),
        (NETWORK_TABLE, window::PAGE_NETWORK),
    ] {
        assert!(e.under(table, page), "{table:?} is on {page:?}");
        assert!(
            e.shown(table) || table == TREE,
            "{table:?} is not semantically hidden"
        );
    }
    e.select_process(4410);
    let disk = e.row(DISK_MODEL, 0, &Value::String("nvme0n1".into()));
    e.select(DISK_TABLE, disk);
    let selected = lock_view(&e.view).selected_devices();
    let target = lock_view(&e.view).inspector().selected();
    for (page, left) in [
        (Page::Disks, "12 devices · 1 selected"),
        (Page::Network, "3 interfaces · none selected"),
        (Page::Processes, "36 processes · 1 selected"),
    ] {
        let revision = e.session.current_revision();
        e.show_page(page);
        let transactions = e.transactions_since(revision);
        assert_eq!(transactions.len(), 1, "{page:?}");
        // The page the client shows, and the status bar's left side: no
        // table, model, selection or visibility is touched, so every page
        // keeps its selection and scroll position while another is shown.
        for operation in &transactions[0] {
            assert!(
                matches!(
                    operation,
                    Operation::SetProperty { id, property, .. }
                        if (*id == window::PAGES && *property == PropertyRef::VALUE)
                            || (*id == window::STATUS_LEFT && *property == TEXT)
                ),
                "{page:?}: {operation:?}"
            );
        }
        assert_eq!(
            e.property(window::PAGES, PropertyRef::VALUE),
            Some(Value::ItemId(ItemId::new(page.node().get())))
        );
        assert_eq!(e.text(window::STATUS_LEFT), left);
        assert_eq!(lock_view(&e.view).selected_devices(), selected);
        assert_eq!(lock_view(&e.view).inspector().selected(), target);
    }
    // A report naming a node that is no page is refused without a commit.
    let revision = e.session.current_revision();
    e.select(window::PAGES, ItemId::new(TABLE.get()));
    assert_eq!(e.session.current_revision(), revision);
}

#[test]
fn selecting_a_device_puts_its_series_in_the_inspector_with_one_structural_change() {
    let mut e = Explorer::start();
    let disk_page = window::device_page(Panel::Disk).unwrap();
    let network_page = window::device_page(Panel::Network).unwrap();
    // The tables keep their columns but `Rate baseline` and `Identity`.
    for (table, model, columns) in [
        (DISK_TABLE, DISK_MODEL, 13),
        (NETWORK_TABLE, NETWORK_MODEL, 9),
    ] {
        let headings = match e.property(table, PropertyRef::COLUMNS) {
            Some(Value::List(headings)) => headings,
            other => panic!("{table:?} has no headings: {other:?}"),
        };
        assert_eq!(headings.len(), columns);
        for gone in ["Rate baseline", "Identity"] {
            assert!(!headings.contains(&Value::String(gone.into())), "{gone}");
        }
        e.session.with_store(|store| {
            for item in store.get_model(model).unwrap().items.values() {
                assert!(
                    matches!(&item.value, Value::List(cells) if cells.len() == columns),
                    "a row of {columns} cells: {:?}",
                    item.value
                );
            }
        });
    }
    assert_eq!(e.text(disk_page.name), "No disk selected");
    assert_eq!(e.text(disk_page.identity), "");
    let series = |e: &Explorer, panel: Panel| {
        lock_view(&e.view)
            .dashboard()
            .map(|dashboard| dashboard.devices(panel).to_vec())
            .unwrap()
    };
    assert!(series(&e, Panel::Disk).is_empty());

    // Selecting a device: its identity, totals and baseline, and its two
    // series, in one structural transaction.
    let revision = e.session.current_revision();
    let nvme = e.row(DISK_MODEL, 0, &Value::String("nvme0n1".into()));
    e.select(DISK_TABLE, nvme);
    let transactions = e.transactions_since(revision);
    let structural = transactions
        .iter()
        .filter(|operations| operations.iter().any(is_structural))
        .count();
    assert_eq!(structural, 1, "E3(e): {transactions:?}");
    assert_eq!(series(&e, Panel::Disk).len(), 1);
    assert_eq!(e.text(disk_page.name), "nvme0n1");
    let kind = e.text(disk_page.kind);
    assert!(kind.contains("in host total: "), "{kind}");
    let identity = e.text(disk_page.identity);
    assert!(
        identity.starts_with("Identity: ") && identity.contains("259:0"),
        "{identity}"
    );
    let totals = e.text(disk_page.totals);
    assert!(
        totals.starts_with("Read total ") && totals.contains(" · Written total "),
        "{totals}"
    );
    assert!(e.text(disk_page.baseline).starts_with("Rate baseline: "));
    let figures = e.text(disk_page.figures);
    assert!(
        figures.starts_with("Read ") && figures.contains(" · Written "),
        "{figures}"
    );
    // The card keeps its aggregates only: the device's series are the
    // inspector graph's.
    let dashboard_series =
        |e: &Explorer, panel: Panel| lock_view(&e.view).dashboard().unwrap().series_count(panel);
    assert_eq!(dashboard_series(&e, Panel::Disk), 2 + 2);
    e.refresh_at(3_000);
    match e.property(disk_page.graph, PropertyRef::VALUE_DESCRIPTION) {
        Some(Value::String(summary)) => assert!(
            summary.contains("nvme0n1") && summary.contains(" UTC"),
            "{summary}"
        ),
        other => panic!("no summary: {other:?}"),
    }

    // Another row replaces it, again in one structural transaction.
    let revision = e.session.current_revision();
    let partition = e.row(DISK_MODEL, 0, &Value::String("nvme0n1p1".into()));
    e.select(DISK_TABLE, partition);
    let transactions = e.transactions_since(revision);
    assert_eq!(
        transactions
            .iter()
            .filter(|operations| operations.iter().any(is_structural))
            .count(),
        1
    );
    assert_eq!(series(&e, Panel::Disk).len(), 1);
    assert_eq!(e.text(disk_page.name), "nvme0n1p1");
    assert_eq!(dashboard_series(&e, Panel::Disk), 2 + 2);

    // The same for an interface; the disk's inspector is untouched.
    let revision = e.session.current_revision();
    let ens5 = e.row(NETWORK_MODEL, 0, &Value::String("ens5".into()));
    e.select(NETWORK_TABLE, ens5);
    let transactions = e.transactions_since(revision);
    assert_eq!(
        transactions
            .iter()
            .filter(|operations| operations.iter().any(is_structural))
            .count(),
        1
    );
    assert_eq!(e.text(network_page.name), "ens5");
    assert!(e.text(network_page.totals).starts_with("Received total "));
    assert!(e.text(network_page.figures).starts_with("In "));
    assert_eq!(e.text(disk_page.name), "nvme0n1p1");
    // Restore default panels arranges the cards and keeps the device each
    // inspector shows: that is the table's selection, not an arrangement.
    e.click(Panel::Cpu.controls().visibility);
    e.click(srui_process_explorer::dashboard::PANELS_RESTORE);
    assert_eq!(e.children(window::GRAPH_BAND).len(), 4);
    assert_eq!(series(&e, Panel::Disk).len(), 1);
    assert_eq!(e.text(disk_page.name), "nvme0n1p1");
    assert_eq!(e.text(network_page.name), "ens5");
    // A sample is never structural: appends and scalar sets only.
    let revision = e.session.current_revision();
    e.refresh_at(4_000);
    assert!(e
        .transactions_since(revision)
        .iter()
        .all(|operations| !operations.iter().any(is_structural)));
}

#[test]
fn no_visible_text_is_long_and_each_explanation_is_help_and_in_an_about_dialog() {
    let mut e = Explorer::start();
    e.select_process(4410);
    let disk = e.row(DISK_MODEL, 0, &Value::String("nvme0n1".into()));
    e.select(DISK_TABLE, disk);
    e.click(window::FILTER_BAR_DONE);
    e.refresh_at(3_000);
    // §10 check 4: in the approved regions every Text is a value, a label or
    // a status line of at most 120 characters.
    let mut texts = 0;
    for node in e.nodes() {
        if e.kind(node) != TypeRef::TEXT || !e.in_approved_regions(node) {
            continue;
        }
        let text = e.text(node);
        texts += 1;
        assert!(
            text.chars().count() <= window::MAX_VISIBLE_TEXT_CHARS,
            "{node:?} shows {} characters: {text}",
            text.chars().count()
        );
    }
    assert!(texts > 40, "{texts} texts were checked");

    // Section 6.3, row by row. Memory, disk and network paragraphs: the
    // card's help says what its figures mean, and its About dialog holds
    // that and the live paragraphs that were visible.
    for (panel, paragraphs) in [
        (Panel::Cpu, None),
        (Panel::Memory, Some(MEMORY_DETAIL)),
        (Panel::Disk, Some(DISKS)),
        (Panel::Network, Some(NETWORK)),
    ] {
        let about = window::about(panel);
        assert_eq!(e.help(panel.ids().column), window::card_description(panel));
        assert!(e.help(panel.ids().column).chars().count() > window::MAX_VISIBLE_TEXT_CHARS);
        assert_eq!(e.text(about.text), window::card_description(panel));
        assert_eq!(e.label(about.dialog), window::about_label(panel));
        let extra = window::about_extra(panel);
        let mut content = vec![extra.title, about.text];
        content.extend(paragraphs);
        content.push(extra.buttons);
        assert_eq!(e.children(about.dialog), content);
        if let Some(paragraphs) = paragraphs {
            assert!(
                !e.shown(paragraphs),
                "not laid out until the dialog is presented"
            );
        }
    }
    // "Meters shown · group 1: …": removed; the meter line is the list.
    assert_eq!(e.parent(METERS_STATUS), Some(window::PARKED));
    assert!(!e.help(window::METER_LINE).is_empty());
    // The PX-070 summary's sentences and "Last successful sample: …": the
    // meter line and the status bar's right side say them.
    assert_eq!(e.parent(SUMMARY), Some(window::PARKED));
    assert!(e.under(FRESHNESS_TEXT, window::PARKED));
    assert!(e
        .text(window::STATUS_RIGHT)
        .starts_with("Sampled 2026-12-30 00:27:03 UTC"));
    // "Process history: recording …": one caption under the graphs, the rest
    // the group's help (PX-073-G20).
    assert_eq!(e.parent(INSPECTOR_HISTORY), Some(window::PARKED));
    assert_eq!(e.text(window::HISTORY_CAPTION), "Live: not recorded.");
    assert_eq!(e.help(window::HISTORY_GROUP), e.text(INSPECTOR_HISTORY));
    assert!(e
        .help(window::HISTORY_GROUP)
        .contains("Start Recording keeps what they show"));
    // The title text is the window's own title, and is not repeated.
    assert_eq!(e.parent(HEADING), Some(window::PARKED));
    // The source's own status line is not shown: the status bar names the
    // source and says when its collector fails.
    assert!(e.under(STATUS, window::PARKED));
    // Every labelled group of the approved regions that explains itself
    // does so as help.
    for group in [
        window::METER_LINE,
        window::GRAPH_BAND,
        window::PAGES,
        window::FILTER_BAR,
        window::STATUS_BAR,
        window::device_page(Panel::Disk).unwrap().column,
        window::device_page(Panel::Network).unwrap().column,
    ] {
        assert!(e.help(group).chars().count() > 60, "{group:?}");
    }

    // An info button presents its card's dialog; Done dismisses it; only
    // one is presented at a time.
    let presented = |e: &Explorer, panel: Panel| {
        e.property(window::about(panel).dialog, PropertyRef::VISIBILITY) == visible()
    };
    let revision = e.session.current_revision();
    e.click(window::card(Panel::Memory).info);
    assert!(presented(&e, Panel::Memory));
    let transactions = e.transactions_since(revision);
    assert_eq!(transactions.len(), 1);
    assert!(matches!(
        transactions[0].as_slice(),
        [Operation::SetProperty { property, .. }] if *property == PropertyRef::VISIBILITY
    ));
    e.click(window::card(Panel::Disk).info);
    assert!(presented(&e, Panel::Memory) && !presented(&e, Panel::Disk));
    e.click(window::about(Panel::Memory).done);
    assert!(Panel::ALL.iter().all(|panel| !presented(&e, *panel)));
}

impl Explorer {
    /// `node`'s label when it has one that names it.
    fn name(&self, node: NodeId) -> Option<String> {
        match self.property(node, PropertyRef::LABEL) {
            Some(Value::String(text)) if !text.is_empty() => Some(text),
            _ => None,
        }
    }

    /// The groups assistive technology finds directly inside `node`: its shown
    /// labelled Rows and Columns, through the containers that have no label
    /// and so are not there for it.
    fn groups_inside(&self, node: NodeId) -> Vec<NodeId> {
        let mut found = Vec::new();
        for child in self.children(node) {
            let group = [TypeRef::ROW, TypeRef::COLUMN].contains(&self.kind(child));
            if !self.shown(child) {
                continue;
            } else if group && self.name(child).is_some() {
                found.push(child);
            } else {
                found.extend(self.groups_inside(child));
            }
        }
        found
    }

    /// No shown group is named like its only child, or like the only group it
    /// holds (window-chrome.md §10 check 7); returns how many groups with one
    /// child or one group inside were compared.
    fn assert_no_name_is_said_twice(&self, when: &str) -> usize {
        let mut compared = 0;
        for node in self.nodes() {
            let Some(own) = self.name(node).filter(|_| self.shown(node)) else {
                continue;
            };
            for only in [self.children(node), self.groups_inside(node)] {
                let [only] = only.as_slice() else { continue };
                compared += 1;
                assert_ne!(
                    Some(&own),
                    self.name(*only).as_ref(),
                    "{when}: {node:?} and the only one inside it, {only:?}"
                );
            }
        }
        compared
    }

    /// Each card in the band, in order, is one group under its panel's name.
    fn assert_cards(&self, shown: &[Panel], when: &str) {
        let columns: Vec<_> = shown.iter().map(|panel| panel.ids().column).collect();
        assert_eq!(self.children(window::GRAPH_BAND), columns, "{when}");
        for panel in shown {
            let column = panel.ids().column;
            assert_eq!(self.kind(column), TypeRef::COLUMN, "{when}");
            assert_eq!(self.label(column), window::card_name(*panel), "{when}");
        }
    }
}

/// PX-073-G10 (checklist run 2, item 11): in every layout of the cards that
/// hiding, showing and moving them reaches (each of the 24 orders, with each
/// of the 16 sets of cards shown), no group is named like the only one inside
/// it, and every shown card is the group it was.
#[test]
fn no_group_is_named_like_its_only_child_in_any_card_layout() {
    let mut e = Explorer::start();
    let mut order = Panel::ALL;
    let mut hidden = std::collections::BTreeSet::new();
    let mut layouts = std::collections::BTreeSet::new();
    let mut compared = 0;
    // Neighbours swapped one pair at a time, through every order of four.
    let swaps = [
        2, 1, 0, 2, 0, 1, 2, 0, 2, 1, 0, 2, 0, 1, 2, 0, 2, 1, 0, 2, 0, 1, 2,
    ];
    for swap in std::iter::once(None).chain(swaps.map(Some)) {
        if let Some(at) = swap {
            e.click(order[at].controls().later);
            order.swap(at, at + 1);
        }
        // One card toggled at a time, through every set and back to all shown.
        for step in 1..=16_u32 {
            let place = if step == 16 { 3 } else { step.trailing_zeros() };
            let panel = Panel::ALL[place as usize];
            e.click(panel.controls().visibility);
            if !hidden.remove(&place) {
                hidden.insert(place);
            }
            let shown: Vec<_> = order
                .into_iter()
                .filter(|panel| {
                    !hidden
                        .iter()
                        .any(|place| Panel::ALL[*place as usize] == *panel)
                })
                .collect();
            let when = format!("cards {shown:?}");
            e.assert_cards(&shown, &when);
            compared += e.assert_no_name_is_said_twice(&when);
            layouts.insert(format!("{order:?} {hidden:?}"));
        }
        assert!(hidden.is_empty());
    }
    assert_eq!(layouts.len(), 24 * 16, "every layout was visited");
    assert!(compared >= layouts.len(), "{compared} groups were compared");
}

/// The same on each page, with and without a row selected, so in each
/// inspector, with all cards shown, one card, and the graphs hidden.
#[test]
fn no_group_is_named_like_its_only_child_on_any_page() {
    let mut e = Explorer::start();
    let mut selected = false;
    loop {
        for page in [Page::Processes, Page::Disks, Page::Network] {
            e.show_page(page);
            e.assert_no_name_is_said_twice(&format!("{page:?}, selected {selected}"));
        }
        if selected {
            break;
        }
        selected = true;
        e.select_process(4410);
        let disk = e.row(DISK_MODEL, 0, &Value::String("nvme0n1".into()));
        e.select(DISK_TABLE, disk);
        let interface = e.row(NETWORK_MODEL, 0, &Value::String("ens5".into()));
        e.select(NETWORK_TABLE, interface);
    }
    for panel in [Panel::Cpu, Panel::Memory, Panel::Disk] {
        e.click(panel.controls().visibility);
    }
    let compared = e.assert_no_name_is_said_twice("one card, everything selected");
    assert!(compared >= 5, "{compared} groups were compared");
    e.click(window::GRAPHS_TOGGLE);
    assert!(!e.shown(window::GRAPH_BAND));
    e.assert_no_name_is_said_twice("the graphs hidden");
}

/// Every `HH:MM:SS` in `text` is followed by ` UTC`.
fn times_name_utc(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digit = |index: usize| bytes.get(index).is_some_and(u8::is_ascii_digit);
    (0..bytes.len()).all(|at| {
        let clock = digit(at)
            && digit(at + 1)
            && bytes.get(at + 2) == Some(&b':')
            && digit(at + 3)
            && digit(at + 4)
            && bytes.get(at + 5) == Some(&b':')
            && digit(at + 6)
            && digit(at + 7);
        !clock || text[at + 8..].starts_with(" UTC")
    })
}

#[test]
fn every_time_names_utc() {
    assert!(times_name_utc(
        "Sampled 2026-12-30 00:27:02 UTC · every 1 s"
    ));
    assert!(!times_name_utc("sampled 23:47:02, every 1 s"));
    let mut e = Explorer::start();
    e.select_process(4410);
    let disk = e.row(DISK_MODEL, 0, &Value::String("nvme0n1".into()));
    e.select(DISK_TABLE, disk);
    e.refresh_at(3_000);
    let mut times = 0;
    for node in e.nodes() {
        for property in [
            TEXT,
            PropertyRef::LABEL,
            PropertyRef::ACCESSIBLE_DESCRIPTION,
            PropertyRef::VALUE_DESCRIPTION,
        ] {
            let Some(Value::String(text)) = e.property(node, property) else {
                continue;
            };
            assert!(times_name_utc(&text), "{node:?} {property:?}: {text}");
            times += usize::from(text.contains(" UTC"));
        }
    }
    // The status bar, the history caption and help, and every graph's
    // summary (four cards, two history graphs, one device graph).
    assert!(times >= 10, "{times} texts name a time");
    for graph in Panel::ALL
        .map(|panel| panel.ids().graph)
        .into_iter()
        .chain([DRILL_GRAPH, window::DRILL_RESIDENT_GRAPH])
    {
        match e.property(graph, PropertyRef::VALUE_DESCRIPTION) {
            Some(Value::String(summary)) => assert!(summary.contains(" UTC"), "{summary}"),
            other => panic!("{graph:?}: {other:?}"),
        }
    }
    // A fallback table's Time cells cannot name the zone in eight bytes:
    // its label does.
    for table in Panel::ALL
        .map(|panel| panel.ids().fallback)
        .into_iter()
        .chain([DRILL_FALLBACK, window::DRILL_RESIDENT_FALLBACK])
    {
        assert!(
            e.label(table).ends_with("times in UTC"),
            "{}",
            e.label(table)
        );
    }
}

#[test]
fn the_content_buttons_are_the_designs_and_no_other_is_shown() {
    let mut e = Explorer::start();
    let buttons: Vec<NodeId> = e
        .nodes()
        .into_iter()
        .filter(|node| e.kind(*node) == TypeRef::BUTTON)
        .collect();
    let mut approved: Vec<NodeId> = buttons
        .iter()
        .copied()
        .filter(|node| e.in_approved_regions(*node))
        .collect();
    approved.sort();
    // Graphs; one info button per card; Previous and Next beside the Find
    // field; Go and Done in the filter bar; the inspector's recording control,
    // Tag and Terminate…; a Stop and a Remove per place on the Recorded page
    // (window-chrome.md §10 check 1, as §12 amends it).
    let recordings: Vec<NodeId> = (0..4)
        .flat_map(|slot| [recorded::entry(slot).stop, recorded::entry(slot).remove])
        .collect();
    let mut expected = vec![
        window::GRAPHS_TOGGLE,
        SEARCH_PREVIOUS,
        SEARCH_NEXT,
        PID_GO,
        window::FILTER_BAR_DONE,
        TAG_TOGGLE,
        window::INSPECTOR_TERMINATE,
        recorded::RECORD_BUTTON,
    ];
    expected.extend(Panel::ALL.map(|panel| window::card(panel).info));
    expected.extend(recordings.iter().copied());
    expected.sort();
    assert_eq!(approved, expected);
    // Seven are shown with nothing selected, the filter bar hidden and four
    // cards shown; a selected process adds the inspector's recording control,
    // Tag and Terminate….
    let shown_of = |e: &Explorer| -> Vec<NodeId> {
        approved
            .iter()
            .copied()
            .filter(|node| e.shown(*node))
            .collect()
    };
    let shown = shown_of(&e);
    assert_eq!(shown.len(), 7, "{shown:?}");
    assert!(recordings.iter().all(|node| !shown.contains(node)));
    e.select_process(4410);
    let shown = shown_of(&e);
    assert_eq!(shown.len(), 10, "{shown:?}");
    assert!(shown.contains(&TAG_TOGGLE) && shown.contains(&window::INSPECTOR_TERMINATE));
    // No other button is in the content: each is a toolbar item, a menu
    // item, a sheet's, or one of the shell's, which is never shown.
    for button in &buttons {
        if expected.contains(button) {
            continue;
        }
        let chrome = [
            srui_process_explorer::chrome::TOOLBAR,
            srui_process_explorer::chrome::MENU_VIEW,
            srui_process_explorer::chrome::MENU_PROCESS,
            srui_process_explorer::chrome::CM_TABLE,
            srui_process_explorer::chrome::CM_TREE,
        ]
        .into_iter()
        .any(|root| e.under(*button, root));
        assert!(
            chrome || !e.shown(*button),
            "{button:?} ({}) is shown in the content",
            e.label(*button)
        );
    }
    for parked in [ACTION_CANCEL, PANEL_LAYOUT, PANELS_HIDDEN] {
        assert!(e.under(parked, window::PARKED), "{parked:?}");
    }
    // A focus shortcut stays on its field or collection; a command's is on
    // its menu item, and no shell control keeps one.
    for (node, shortcut) in srui_process_explorer::chrome::FOCUS_SHORTCUTS {
        assert_eq!(
            e.property(node, PropertyRef::SHORTCUT),
            Some(Value::String(shortcut.into())),
            "{node:?}"
        );
        assert!(e.shown(node), "{node:?}");
    }
    for (item, control, shortcut) in srui_process_explorer::chrome::SHORTCUTS {
        assert_eq!(
            e.property(item, PropertyRef::SHORTCUT),
            Some(Value::String(shortcut.into())),
            "{item:?}"
        );
        assert_eq!(
            e.property(control, PropertyRef::SHORTCUT),
            None,
            "{control:?}"
        );
    }
}

#[test]
fn the_filter_bar_the_find_count_and_the_status_bar_follow_the_server() {
    let mut e = Explorer::start();
    let toggle = |e: &mut Explorer, on: bool| {
        e.send(
            window::FILTER_BAR_TOGGLE,
            VALUE_CHANGED,
            vec![(PropertyRef::VALUE, Value::Bool(on))],
        );
    };
    toggle(&mut e, true);
    assert_eq!(
        e.property(window::FILTER_BAR, PropertyRef::VISIBILITY),
        visible()
    );
    assert_eq!(
        e.property(window::FILTER_BAR_TOGGLE, PropertyRef::VALUE),
        Some(Value::Bool(true))
    );
    // A user filter set in the bar, then the bar hidden with Done: the
    // status bar still names the filter.
    e.click(OWNER_MINE);
    e.click(window::FILTER_BAR_DONE);
    assert_eq!(
        e.property(window::FILTER_BAR, PropertyRef::VISIBILITY),
        collapsed()
    );
    assert_eq!(
        e.property(window::FILTER_BAR_TOGGLE, PropertyRef::VALUE),
        Some(Value::Bool(false))
    );
    let left = e.text(window::STATUS_LEFT);
    assert!(
        left.contains(" of 36 processes") && left.ends_with("user: only mine"),
        "{left}"
    );
    // The match count beside the Find field.
    assert_eq!(e.text(window::FIND_COUNT), "");
    e.type_text(SEARCH_INPUT, "rdash");
    let count = e.text(window::FIND_COUNT);
    assert!(
        count.starts_with("1 of ") && count.ends_with(" matches"),
        "{count}"
    );
    e.click(SEARCH_NEXT);
    assert!(e.text(window::FIND_COUNT).starts_with("2 of "));
    // The meter line follows the meter layout: a hidden meter is collapsed,
    // a moved one moves.
    assert_eq!(
        e.property(window::METER_GROUP_CPU, PropertyRef::VISIBILITY),
        visible()
    );
    assert_eq!(
        e.property(window::METER_CPU_BAR, PropertyRef::VISIBILITY),
        visible()
    );
    assert!(e.shown(window::METER_CPU_TEXT) && e.shown(window::METER_CPU_LABEL));
    // Hiding a meter collapses its group: one node, whatever it holds.
    let revision = e.session.current_revision();
    e.click(METER_TOGGLE_CPU);
    assert_eq!(
        e.property(window::METER_GROUP_CPU, PropertyRef::VISIBILITY),
        collapsed()
    );
    for member in [
        window::METER_CPU_LABEL,
        window::METER_CPU_TEXT,
        window::METER_CPU_BAR,
    ] {
        assert!(!e.shown(member), "{member:?}");
    }
    let collapsed_nodes: Vec<NodeId> = e
        .transactions_since(revision)
        .iter()
        .flatten()
        .filter_map(|operation| match operation {
            Operation::SetProperty {
                id,
                property,
                value,
            } if *property == PropertyRef::VISIBILITY && Some(value.clone()) == collapsed() => {
                Some(*id)
            }
            _ => None,
        })
        .filter(|node| e.under(*node, window::METER_LINE))
        .collect();
    // The group, and the bar, which is collapsed wherever it shows no
    // figure; the label and the value are not touched.
    assert_eq!(
        collapsed_nodes,
        [window::METER_GROUP_CPU, window::METER_CPU_BAR]
    );
    // A moved meter moves as its group, behind the Graphs group.
    lock_view(&e.view)
        .click_meter(&e.session, MeterAction::Later(Meter::Memory))
        .unwrap();
    let line = e.children(window::METER_LINE);
    let at = |node: NodeId| line.iter().position(|child| *child == node).unwrap();
    assert!(at(window::METER_GROUP_SWAP) < at(window::METER_GROUP_MEMORY));
    assert!(at(window::METER_GROUP_MEMORY) < at(window::METER_GROUP_LOAD));
    assert_eq!(
        e.children(window::METER_GROUP_MEMORY),
        [
            window::METER_MEMORY_LABEL,
            window::METER_MEMORY_TEXT,
            window::METER_MEMORY_BAR,
        ]
    );
    assert_eq!(
        at(window::METER_GROUP_GRAPHS),
        0,
        "the Graphs button leads the line"
    );
    // The two rates stay the line's last groups.
    assert_eq!(
        line[line.len() - 2..],
        [window::METER_GROUP_DISK, window::METER_GROUP_NETWORK]
    );
}

#[test]
fn the_graphs_state_and_the_inspector_are_part_of_a_saved_view() {
    let mut e = Explorer::start();
    let inspectors = [
        window::PROCESS_INSPECTOR,
        window::device_page(Panel::Disk).unwrap().inspector,
        window::device_page(Panel::Network).unwrap().inspector,
    ];
    let name = || settings::ViewName::parse("Compact").unwrap();
    let shown = saved_views::capture(&lock_view(&e.view), name());
    assert!(shown.graphs && shown.inspector);
    e.click(window::GRAPHS_TOGGLE);
    let revision = e.session.current_revision();
    e.click(srui_process_explorer::chrome::MV_INSPECTOR);
    // Hiding the inspector is three visibility sets, the toolbar toggle's
    // value and the menu item's title, in one transaction: nothing created,
    // deleted or moved.
    let transactions = e.transactions_since(revision);
    assert_eq!(transactions.len(), 1);
    assert!(transactions[0]
        .iter()
        .all(|operation| matches!(operation, Operation::SetProperty { .. })));
    for inspector in inspectors {
        assert_eq!(e.property(inspector, PropertyRef::VISIBILITY), collapsed());
    }
    assert_eq!(
        e.label(srui_process_explorer::chrome::MV_INSPECTOR),
        "Show Inspector"
    );
    assert_eq!(
        e.property(
            srui_process_explorer::chrome::TB_INSPECTOR,
            PropertyRef::VALUE
        ),
        Some(Value::Bool(false))
    );
    let hidden = saved_views::capture(&lock_view(&e.view), name());
    assert!(!hidden.graphs && !hidden.inspector);

    // The settings format carries both (version 5) and reads them back.
    let file = Settings {
        source: "fake-host-v1".to_string(),
        views: vec![hidden.clone()],
        active: Some(0),
    }
    .encode()
    .unwrap();
    assert!(file.starts_with("srtop-settings 5\n"), "{file}");
    assert!(
        file.contains("\ngraphs off\ninspector off\nend-view -\n"),
        "{file}"
    );
    let parsed = settings::parse(file.as_bytes()).unwrap();
    assert_eq!(parsed.settings.views[0], hidden);
    // A version 4 view has neither line and shows both.
    let version_4 = SavedView::default_view();
    assert!(version_4.graphs && version_4.inspector);

    // Applying a view brings both back, each as one visibility change.
    saved_views::apply(&mut lock_view(&e.view), &e.session, &shown).unwrap();
    assert_eq!(
        e.property(window::GRAPH_BAND, PropertyRef::VISIBILITY),
        visible()
    );
    for inspector in inspectors {
        assert_eq!(e.property(inspector, PropertyRef::VISIBILITY), visible());
    }
    saved_views::apply(&mut lock_view(&e.view), &e.session, &hidden).unwrap();
    assert_eq!(
        e.property(window::GRAPH_BAND, PropertyRef::VISIBILITY),
        collapsed()
    );
    assert_eq!(e.label(window::GRAPHS_TOGGLE), "Show graphs");
    assert_eq!(e.text(window::METER_DISK_LABEL), "Disk");
    assert!(e.text(window::METER_DISK).ends_with(" written"));
}

/// PX-073-G15: the process inspector is a head (the name; the PID with its
/// state) and label/value rows, not sentences; its own status line shows
/// only while it says more; the Tag button says what it would do.
#[test]
fn the_inspector_is_a_head_and_label_value_rows() {
    use srui_process_explorer::{
        INSPECTOR_DETAILS, INSPECTOR_METRICS, INSPECTOR_PROCESS, INSPECTOR_STATUS,
    };
    let mut e = Explorer::start();
    // Nothing selected: the head says so, and there are no rows
    // (`nothing_selected_is_a_title_and_one_caption`).
    assert!(!e.shown(window::INSPECTOR_FIELDS) && !e.shown(INSPECTOR_STATUS));
    assert_eq!(e.label(TAG_TOGGLE), "Tag");
    assert_eq!(
        e.children(INSPECTOR)[..6],
        [
            window::INSPECTOR_TITLE,
            window::INSPECTOR_SUBTITLE,
            window::INSPECTOR_ACTIONS,
            srui_process_explorer::ACTIONS_OBSERVED,
            INSPECTOR_STATUS,
            window::INSPECTOR_FIELDS,
        ]
    );
    // The shell's three sentences are not shown: the rows state them.
    for sentence in [INSPECTOR_PROCESS, INSPECTOR_DETAILS, INSPECTOR_METRICS] {
        assert!(e.under(sentence, window::PARKED));
    }
    e.select_process(4410);
    assert_eq!(e.text(window::INSPECTOR_TITLE), "rdash-busy");
    assert_eq!(
        e.property(window::INSPECTOR_TITLE, PropertyRef::ROLE),
        Some(Value::from(EnumToken::from(srui_sdk::TextRole::Heading)))
    );
    // The fixture provides no details: the state is a word, never a blank.
    assert_eq!(
        e.text(window::INSPECTOR_SUBTITLE),
        "PID 4410 · state not provided"
    );
    assert!(e.shown(window::INSPECTOR_FIELDS) && !e.shown(INSPECTOR_STATUS));
    let rows: Vec<(String, String)> = (0..window::INSPECTOR_FIELD_LABELS.len())
        .map(|index| {
            let field = window::inspector_field(index);
            assert_eq!(e.children(field.row), [field.label, field.value]);
            assert_eq!(
                e.property(field.label, PropertyRef::ROLE),
                Some(Value::from(EnumToken::from(srui_sdk::TextRole::Caption)))
            );
            (e.text(field.label), e.text(field.value))
        })
        .collect();
    let rows: Vec<(&str, &str)> = rows
        .iter()
        .map(|(label, value)| (label.as_str(), value.as_str()))
        .collect();
    assert_eq!(rows[0], ("Owner", "UID 1001 (srui)"));
    assert_eq!(rows[1], ("Parent", "not provided"));
    assert_eq!(rows[2], ("Started", "not provided"));
    assert_eq!(rows[3].0, "CPU");
    // The table's CPU column counts 100% as one CPU, and says so here.
    assert!(rows[3].1.ends_with("% of one CPU"), "{}", rows[3].1);
    assert_eq!(rows[4], ("Resident", "3.1 MiB"));
    assert_eq!(rows[5], ("Tags", "None"));
    // Each history graph's newest value is beside its caption.
    assert_eq!(
        e.children(window::HISTORY_CPU_ROW),
        [
            window::HISTORY_CPU_LABEL,
            window::HISTORY_CPU_SPACER,
            window::HISTORY_CPU_VALUE,
        ]
    );
    assert!(e.text(window::HISTORY_CPU_VALUE).ends_with('%'));
    assert_eq!(e.text(window::HISTORY_RESIDENT_VALUE), "3.1 MiB");
    // A secondary group: a client draws its graphs plain.
    assert_eq!(
        e.property(window::HISTORY_GROUP, PropertyRef::ROLE),
        Some(Value::from(EnumToken::from(
            srui_sdk::Importance::DeEmphasized
        )))
    );
    // Tagged: the row says so, the button offers the opposite, and the
    // table names its tag column, which it does not while nothing is tagged.
    let columns = |e: &Explorer| match e.property(TABLE, PropertyRef::COLUMNS) {
        Some(Value::List(columns)) => columns
            .into_iter()
            .map(|column| column.as_string().unwrap_or_default().to_string())
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(columns(&e), ["PID", "", "Name", "Resident", "CPU ↓", ""]);
    e.click(TAG_TOGGLE);
    assert_eq!(e.text(window::inspector_field(5).value), "Tagged");
    assert_eq!(e.label(TAG_TOGGLE), "Untag");
    assert_eq!(columns(&e), ["PID", "", "Name", "Resident", "CPU ↓", "Tag"]);
    e.click(TAG_TOGGLE);
    assert_eq!(e.label(TAG_TOGGLE), "Tag");
    assert_eq!(columns(&e)[5], "");
    // The sort key's heading carries the direction.
    e.send(
        srui_process_explorer::chrome::MV_SORT_CPU,
        VALUE_CHANGED,
        vec![(PropertyRef::VALUE, Value::Bool(true))],
    );
    let headed = columns(&e);
    assert!(headed[4] == "CPU ↓" || headed[4] == "CPU ↑", "{headed:?}");
    assert_eq!(headed[..4], ["PID", "", "Name", "Resident"]);
    // The per-column lists still have one entry per heading.
    for property in [PropertyRef::COLUMN_UNITS, PropertyRef::COLUMN_SENSITIVITIES] {
        assert!(matches!(
            e.property(TABLE, property),
            Some(Value::List(entries)) if entries.len() == 6
        ));
    }
}

/// PX-073-G15: what the window asks of a client's generic rules, by role and
/// hint only: the margins and the first size, the toolbar's overflow order,
/// and a dash for a figure a device does not report.
#[test]
fn the_window_states_its_look_in_roles_and_hints() {
    use srui_process_explorer::chrome::*;
    let e = Explorer::start();
    assert_eq!(
        e.property(srui_process_explorer::SURFACE, PropertyRef::PADDING_ROLE),
        Some(Value::from(EnumToken::from(srui_sdk::PaddingRole::Relaxed)))
    );
    // The regions are a normal step apart (8 points on a client's scale).
    assert_eq!(
        e.property(COLUMN, PropertyRef::SPACING_ROLE),
        Some(Value::from(EnumToken::from(srui_sdk::SpacingRole::Normal)))
    );
    // In the meter line the step between two meters is the relaxed one,
    // and the step inside a meter the tight one: clearly smaller.
    assert_eq!(
        e.property(window::METER_LINE, PropertyRef::SPACING_ROLE),
        Some(Value::from(EnumToken::from(srui_sdk::SpacingRole::Relaxed)))
    );
    for (group, _) in meter_groups() {
        assert_eq!(
            e.property(group, PropertyRef::SPACING_ROLE),
            Some(Value::from(EnumToken::from(srui_sdk::SpacingRole::Tight))),
            "{group:?}"
        );
        // A group is not a card and names nothing twice: no label, no role.
        assert_eq!(e.property(group, PropertyRef::LABEL), None);
        assert_eq!(e.property(group, PropertyRef::ROLE), None);
    }
    assert_eq!(
        e.property(srui_process_explorer::SURFACE, PropertyRef::PREFERRED_SIZE),
        Some(Value::Size(srui_sdk::Size::new(1280.0, 800.0)))
    );
    // The filter bar's fields are fields, not thirds of the window.
    for (field, width) in [
        (srui_process_explorer::PID_INPUT, 96.0),
        (srui_process_explorer::OWNER_INPUT, 170.0),
        (srui_process_explorer::PID_SET_INPUT, 250.0),
    ] {
        assert_eq!(
            e.property(field, PropertyRef::MAXIMUM_SIZE),
            Some(Value::Size(srui_sdk::Size::new(width, f64::from(u16::MAX)))),
            "{field:?}"
        );
    }
    let role = |node: NodeId| e.property(node, PropertyRef::ROLE);
    let (kept, first_out) = (
        Some(Value::from(EnumToken::from(
            srui_sdk::Importance::Emphasized,
        ))),
        Some(Value::from(EnumToken::from(
            srui_sdk::Importance::DeEmphasized,
        ))),
    );
    for item in [TB_PAUSE, TB_REFRESH, TB_GRAPHS, TB_INSPECTOR] {
        assert_eq!(role(item), kept, "{item:?} stays in a narrow toolbar");
    }
    for item in [TB_TAG, TB_TERMINATE, TB_SAVED_VIEW] {
        assert_eq!(role(item), first_out, "{item:?} overflows first");
    }
    assert_eq!(role(TB_SCOPE), None);
    // Short placeholders; what a field does is its label.
    for (field, words) in [
        (SEARCH_INPUT, "Find"),
        (srui_process_explorer::FILTER_INPUT, "Filter"),
    ] {
        assert_eq!(
            e.property(field, PropertyRef::PLACEHOLDER),
            Some(Value::from(words))
        );
    }
    // No device cell says "Not reported": it is a dash, and the table's
    // help says what a dash is.
    let cells = |model: ModelId| -> Vec<String> {
        e.session.with_store(|store| {
            store
                .get_model(model)
                .unwrap()
                .items
                .values()
                .flat_map(|item| match &item.value {
                    Value::List(cells) => cells.clone(),
                    _ => Vec::new(),
                })
                .filter_map(|cell| cell.as_string().map(str::to_string))
                .collect()
        })
    };
    for (model, table) in [(DISK_MODEL, DISK_TABLE), (NETWORK_MODEL, NETWORK_TABLE)] {
        assert!(
            cells(model).iter().all(|cell| cell != "Not reported"),
            "{table:?}"
        );
        assert!(e.help(table).contains("A dash is a figure"));
    }
    assert!(
        cells(DISK_MODEL).iter().any(|cell| cell == "—"),
        "the fixture has one"
    );
}

// PX-073-G15, second round.

impl Explorer {
    /// The children of `node` a client lays out.
    fn shown_children(&self, node: NodeId) -> Vec<NodeId> {
        self.children(node)
            .into_iter()
            .filter(|child| self.shown(*child))
            .collect()
    }

    /// A collection's headings.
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

    /// The labels of the series the graph in `slot` shows, in legend order
    /// (the slots are `dashboard.rs`'s: the four cards', the two history
    /// graphs', then the Disks and the Network inspector's).
    fn series_labels(&self, slot: u64) -> Vec<String> {
        self.session.with_store(|store| {
            let set = store
                .get_model(ModelId::new(FIRST_MODEL + slot * MODELS_PER_GRAPH))
                .unwrap();
            (0..set.item_count())
                .map(|index| {
                    set.get_item_by_index(index)
                        .unwrap()
                        .properties
                        .iter()
                        .find(|(property, _)| {
                            property.local_id == srui_sdk::metrics::props::SERIES_LABEL
                        })
                        .and_then(|(_, value)| value.as_string().map(str::to_string))
                        .expect("a series has a label")
                })
                .collect()
        })
    }

    fn role(&self, node: NodeId) -> Option<Value> {
        self.property(node, PropertyRef::ROLE)
    }
}

fn text_role(role: srui_sdk::TextRole) -> Option<Value> {
    Some(Value::from(EnumToken::from(role)))
}

/// A figure as a client can tell it without a unit token: a dash, or a
/// number followed by nothing, by `%`, by `/s`, or by a space and one unit.
fn is_figure(cell: &str) -> bool {
    if cell == "—" {
        return true;
    }
    let number = cell
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(cell.len());
    let rest = &cell[number..];
    number > 0
        && (rest.is_empty()
            || rest == "%"
            || rest == "/s"
            || (rest.len() > 1 && rest.starts_with(' ') && !rest[1..].contains(' ')))
}

/// Item 4: the Find row and the two device summaries are the first child
/// of their page and aligned to its trailing edge, which is how a client
/// knows to draw them on the tab strip's line.
#[test]
fn each_pages_first_row_is_aligned_trailing_for_the_tab_strips_line() {
    let mut e = Explorer::start();
    let disks = window::device_page(Panel::Disk).unwrap();
    let network = window::device_page(Panel::Network).unwrap();
    let trailing = Some(Value::from(EnumToken::from(
        srui_sdk::HorizontalAlignment::Trailing,
    )));
    for (page, row, members) in [
        (
            window::PAGE_PROCESSES,
            window::FIND_ROW,
            vec![
                window::FIND_COUNT,
                SEARCH_INPUT,
                SEARCH_PREVIOUS,
                SEARCH_NEXT,
                window::FILTER_BAR_TOGGLE,
            ],
        ),
        (
            window::PAGE_DISKS,
            window::DISKS_SUMMARY_ROW,
            vec![disks.status],
        ),
        (
            window::PAGE_NETWORK,
            window::NETWORK_SUMMARY_ROW,
            vec![network.status],
        ),
    ] {
        assert_eq!(e.shown_children(page).first(), Some(&row), "{page:?}");
        assert_eq!(e.kind(row), TypeRef::ROW);
        assert_eq!(
            e.property(row, PropertyRef::HORIZONTAL_ALIGNMENT),
            trailing,
            "{row:?}"
        );
        assert_eq!(e.children(row), members, "{row:?}");
        // No spacer leads it: the alignment is the row's own.
        for member in &members {
            assert_ne!(e.kind(*member), TypeRef::SPACER);
        }
    }
    // The filter bar stays the Processes page's second child, shown or not.
    assert_eq!(e.children(window::PAGE_PROCESSES)[1], window::FILTER_BAR);
    e.send(
        window::FILTER_BAR_TOGGLE,
        VALUE_CHANGED,
        vec![(PropertyRef::VALUE, Value::Bool(true))],
    );
    assert_eq!(
        e.shown_children(window::PAGE_PROCESSES),
        [window::FIND_ROW, window::FILTER_BAR, window::PROCESS_SPLIT]
    );
    // Each device page's one summary line (item 8).
    assert_eq!(
        e.text(disks.status),
        "12 devices · 1 counted in the host total · rates over 1.0 s"
    );
    assert_eq!(
        e.text(network.status),
        "3 interfaces · 1 counted in the host total · rates over 1.0 s"
    );
    for status in [disks.status, network.status] {
        assert_eq!(e.role(status), text_role(srui_sdk::TextRole::Status));
    }
}

/// Item 2: the Memory card states one figure with a caption, like the CPU
/// card, and its graph is scaled to the host's memory and shows no swap
/// where none is configured.
#[test]
fn the_memory_card_is_one_headline_over_a_graph_scaled_to_the_hosts_memory() {
    use srui_sdk::metrics::{props, AxisSpec, Unit};
    let e = Explorer::start();
    let card = window::card(Panel::Memory);
    assert_eq!(
        e.children(window::CARD_MEMORY_HEADLINE),
        [card.figures, window::CARD_MEMORY_CAPTION]
    );
    assert_eq!(e.kind(window::CARD_MEMORY_HEADLINE), TypeRef::ROW);
    assert_eq!(e.text(card.figures), "2.9 GiB");
    assert_eq!(e.role(card.figures), text_role(srui_sdk::TextRole::Heading));
    assert_eq!(
        e.text(window::CARD_MEMORY_CAPTION),
        "of 7.4 GiB · swap none"
    );
    assert_eq!(
        e.role(window::CARD_MEMORY_CAPTION),
        text_role(srui_sdk::TextRole::Caption)
    );
    assert!(e.shown(card.figures) && e.shown(window::CARD_MEMORY_CAPTION));
    // The same shape as the CPU card's headline.
    assert_eq!(
        e.role(window::card(Panel::Cpu).figures),
        e.role(card.figures)
    );
    // One series: the fixture has no swap, so the graph has no Swap series
    // (and so no band of `unconfigured`). The summary still says so.
    assert_eq!(e.series_labels(Panel::Memory.index() as u64), ["Used"]);
    let namespace = lock_view(&e.view).dashboard().unwrap().namespace();
    let summary = match e.property(Panel::Memory.ids().graph, PropertyRef::VALUE_DESCRIPTION) {
        Some(Value::String(summary)) => summary,
        other => panic!("{other:?}"),
    };
    assert!(
        summary.contains("Used 2.9 GiB") && summary.contains("Swap unconfigured"),
        "{summary}"
    );
    // The value axis is a share of the host's total memory, as the CPU
    // graph's is a share of 100%: 2.9 of 7.4 GiB is drawn as two fifths.
    assert_eq!(
        e.property(
            Panel::Memory.ids().graph,
            namespace.prop(props::PRIMARY_AXIS)
        ),
        Some(AxisSpec::share(Unit::Bytes, 7_969_177_600.0).to_value(namespace))
    );
    assert_eq!(
        e.property(Panel::Cpu.ids().graph, namespace.prop(props::PRIMARY_AXIS)),
        Some(AxisSpec::share(Unit::Percent, 100.0).to_value(namespace))
    );
}

/// Items 7, 8 and 16: the window's device tables name their columns
/// without `/s`, declare a unit for every column the closed set has a
/// token for, and say every figure alone, so a client can right-align each
/// figure column and never has to cut a figure with words around it.
#[test]
fn the_device_tables_declare_units_and_every_figure_cell_is_a_figure() {
    use srui_sdk::ColumnUnit::{Bytes, BytesPerSecond, Count, None as NoUnit, Percent};
    let e = Explorer::start();
    let units = |units: &[srui_sdk::ColumnUnit]| {
        Some(Value::List(
            units.iter().copied().map(Value::from).collect(),
        ))
    };
    assert_eq!(
        e.headings(DISK_TABLE),
        [
            "Device",
            "Kind",
            "In host total",
            "Read",
            "Written",
            "Reads",
            "Writes",
            "Busy",
            "In flight",
            "Discarded",
            "Flushes",
            "Read total",
            "Written total",
        ]
    );
    assert_eq!(
        e.property(DISK_TABLE, PropertyRef::COLUMN_UNITS),
        units(&[
            NoUnit,
            NoUnit,
            NoUnit,
            BytesPerSecond,
            BytesPerSecond,
            // An operation rate has no token in the closed set.
            NoUnit,
            NoUnit,
            Percent,
            Count,
            BytesPerSecond,
            NoUnit,
            Bytes,
            Bytes,
        ])
    );
    assert_eq!(
        e.headings(NETWORK_TABLE),
        [
            "Interface",
            "Kind",
            "In host total",
            "Received",
            "Sent",
            "Packets in",
            "Packets out",
            "Received total",
            "Sent total",
        ]
    );
    assert_eq!(
        e.property(NETWORK_TABLE, PropertyRef::COLUMN_UNITS),
        units(&[
            NoUnit,
            NoUnit,
            NoUnit,
            BytesPerSecond,
            BytesPerSecond,
            // Nor has a packet rate.
            NoUnit,
            NoUnit,
            Bytes,
            Bytes,
        ])
    );
    for (table, model) in [(DISK_TABLE, DISK_MODEL), (NETWORK_TABLE, NETWORK_MODEL)] {
        let columns = e.headings(table).len();
        // The three per-column lists have one length, and were set by one
        // operation.
        for property in [PropertyRef::COLUMN_UNITS, PropertyRef::COLUMN_SENSITIVITIES] {
            assert!(
                matches!(e.property(table, property), Some(Value::List(list)) if list.len() == columns),
                "{table:?} {property:?}"
            );
        }
        let together = e
            .transactions_since(0)
            .iter()
            .flatten()
            .filter(|operation| {
                matches!(
                    operation,
                    Operation::BatchPropertySet { id, properties }
                        if *id == table
                            && [
                                PropertyRef::COLUMNS,
                                PropertyRef::COLUMN_UNITS,
                                PropertyRef::COLUMN_SENSITIVITIES,
                            ]
                            .iter()
                            .all(|wanted| properties.iter().any(|(property, _)| property == wanted))
                )
            })
            .count();
        assert_eq!(together, 1, "{table:?}");
        // Every figure column's cells are figures; the three text columns
        // are not.
        let rows = e.rows_of(model);
        assert!(!rows.is_empty());
        for row in &rows {
            assert_eq!(row.len(), columns);
            for (column, cell) in row.iter().enumerate().skip(3) {
                assert!(
                    is_figure(cell),
                    "{table:?} {}: {cell:?}",
                    e.headings(table)[column]
                );
            }
            assert!(
                ["Yes", "No"].contains(&row[2].as_str()) || row[2].starts_with("No, part of "),
                "{row:?}"
            );
        }
        assert!(rows.iter().flatten().all(|cell| !cell.contains("packets")));
    }
    // In host total: the disk, its partition, and a device that is neither.
    let counted = |name: &str| {
        e.rows_of(DISK_MODEL)
            .into_iter()
            .find(|row| row[0] == name)
            .map(|row| row[2].clone())
            .unwrap_or_else(|| panic!("{name} is listed"))
    };
    assert_eq!(counted("nvme0n1"), "Yes");
    assert_eq!(counted("nvme0n1p1"), "No, part of nvme0n1");
    assert_eq!(counted("loop0"), "No");
    // A packet rate's cell is `/s`: its heading says packets.
    let packets = &e.rows_of(NETWORK_MODEL)[0][5];
    assert!(
        packets.ends_with("/s") && !packets.contains(' '),
        "{packets}"
    );
    // The process table (item 16): its units as PX-094 declared them, and
    // figures in its figure columns.
    assert_eq!(
        e.property(TABLE, PropertyRef::COLUMN_UNITS),
        units(&[NoUnit, NoUnit, NoUnit, Bytes, Percent, NoUnit])
    );
    for row in e.rows_of(MODEL) {
        assert!(row[0].parse::<u32>().is_ok(), "{row:?}");
        assert!(is_figure(&row[3]) && is_figure(&row[4]), "{row:?}");
    }
}

/// Item 8: a selected device's inspector has the process inspector's
/// structure, and its graph's own key names each series beside its figure.
#[test]
fn a_device_inspector_is_a_title_a_subtitle_rows_and_one_graph_key() {
    let mut e = Explorer::start();
    let rows = |e: &Explorer, panel: Panel| -> Vec<(String, String)> {
        let extra = window::device_inspector(panel).unwrap();
        (0..extra.labels.len())
            .map(|index| {
                let field = extra.field(index);
                assert_eq!(e.children(field.row), [field.label, field.value]);
                assert_eq!(e.role(field.label), text_role(srui_sdk::TextRole::Caption));
                assert_eq!(e.parent(field.row), Some(extra.fields));
                (e.text(field.label), e.text(field.value))
            })
            .collect()
    };
    let disk = window::device_page(Panel::Disk).unwrap();
    let disk_extra = window::device_inspector(Panel::Disk).unwrap();
    let nvme = e.row(DISK_MODEL, 0, &Value::String("nvme0n1".into()));
    e.select(DISK_TABLE, nvme);
    e.refresh_at(3_000);
    assert_eq!(e.text(disk.name), "nvme0n1");
    assert_eq!(e.role(disk.name), text_role(srui_sdk::TextRole::Heading));
    assert_eq!(
        e.text(disk_extra.subtitle),
        "Disk · counted in the host total"
    );
    assert_eq!(
        e.role(disk_extra.subtitle),
        text_role(srui_sdk::TextRole::Caption)
    );
    let fields = rows(&e, Panel::Disk);
    let labels: Vec<&str> = fields.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Device",
            "Sequence",
            "WWID",
            "Read total",
            "Written total",
            "Measured"
        ]
    );
    assert_eq!(fields[0].1, "259:0");
    assert_eq!(fields[1].1, "1");
    assert!(fields[2].1.starts_with("uuid."), "{}", fields[2].1);
    assert!(fields[3].1.ends_with(" MiB"), "{}", fields[3].1);
    assert!(fields[4].1.ends_with(" GiB"), "{}", fields[4].1);
    assert_eq!(fields[5].1, "over 1.0 s");
    // Activity: its heading and the graph, and no rates line between them:
    // the graph's key states each series' figure once.
    assert_eq!(e.shown_children(disk.activity), [disk.heading, disk.graph]);
    assert_eq!(e.text(disk.heading), "Activity");
    assert_eq!(e.series_labels(6), ["Read", "Written"]);
    assert_eq!(
        e.series_labels(Panel::Disk.index() as u64),
        ["Read", "Written"],
        "the card's own two series are untouched"
    );
    let summary = match e.property(disk.graph, PropertyRef::VALUE_DESCRIPTION) {
        Some(Value::String(summary)) => summary,
        other => panic!("{other:?}"),
    };
    assert!(
        summary.starts_with("nvme0n1: Read ") && summary.contains(", Written "),
        "{summary}"
    );
    // The sentences the rows replaced keep their texts where they are not
    // shown.
    for sentence in [
        disk.kind,
        disk.identity,
        disk.totals,
        disk.baseline,
        disk.figures,
    ] {
        assert!(!e.shown(sentence) && !e.text(sentence).is_empty());
    }
    assert!(e.text(disk.figures).starts_with("Read "));
    // A partition says whose it is and why it is not counted.
    let partition = e.row(DISK_MODEL, 0, &Value::String("nvme0n1p1".into()));
    e.select(DISK_TABLE, partition);
    let subtitle = e.text(disk_extra.subtitle);
    assert!(
        subtitle.starts_with("Partition of nvme0n1 · not counted in the host total ("),
        "{subtitle}"
    );
    assert_eq!(e.series_labels(6), ["Read", "Written"]);

    // An interface: its own rows, and In and Out.
    let network = window::device_page(Panel::Network).unwrap();
    let network_extra = window::device_inspector(Panel::Network).unwrap();
    let ens5 = e.row(NETWORK_MODEL, 0, &Value::String("ens5".into()));
    e.select(NETWORK_TABLE, ens5);
    e.refresh_at(4_000);
    assert_eq!(e.text(network.name), "ens5");
    let subtitle = e.text(network_extra.subtitle);
    assert!(
        subtitle.starts_with("Hardware") && subtitle.ends_with(" · counted in the host total"),
        "{subtitle}"
    );
    let fields = rows(&e, Panel::Network);
    let labels: Vec<&str> = fields.iter().map(|(label, _)| label.as_str()).collect();
    assert_eq!(
        labels,
        ["Index", "Link", "Received total", "Sent total", "Measured"]
    );
    assert!(fields[0].1.parse::<u32>().is_ok(), "{}", fields[0].1);
    assert_eq!(fields[4].1, "over 1.0 s");
    assert_eq!(e.series_labels(7), ["In", "Out"]);
    assert_eq!(
        e.shown_children(network.activity),
        [network.heading, network.graph]
    );
}

/// Items 6 and 12, without a settings file: the window opens sorted by CPU
/// (PX-073-G17), one heading and one Sort By item say so, and there is no
/// saved-view pop-up.
#[test]
fn one_heading_carries_the_direction_and_without_saved_views_there_is_no_pop_up() {
    use srui_process_explorer::chrome::{MV_SORT_CPU, MV_SORT_PID, TB_SAVED_VIEW};
    let mut e = Explorer::start();
    assert_eq!(
        e.headings(TABLE),
        ["PID", "", "Name", "Resident", "CPU ↓", ""]
    );
    let checked = |e: &Explorer, item: NodeId| e.property(item, PropertyRef::VALUE);
    assert_eq!(checked(&e, MV_SORT_CPU), Some(Value::Bool(true)));
    assert_eq!(checked(&e, MV_SORT_PID), Some(Value::Bool(false)));
    assert_eq!(e.label(MV_SORT_PID), "PID");
    assert!(!e.shown(TB_SAVED_VIEW));
    // Chosen: the heading says it in the commit that begins to reorder the
    // rows, and the item follows.
    let revision = e.session.current_revision();
    e.send(
        MV_SORT_PID,
        VALUE_CHANGED,
        vec![(PropertyRef::VALUE, Value::Bool(true))],
    );
    assert_eq!(
        e.headings(TABLE),
        ["PID ↑", "", "Name", "Resident", "CPU", ""]
    );
    assert_eq!(e.label(MV_SORT_PID), "PID ↑");
    let commits = e.transactions_since(revision);
    let commit_of = |node: NodeId, wanted: PropertyRef| {
        commits.iter().position(|operations| {
            operations.iter().any(|operation| match operation {
                Operation::SetProperty { id, property, .. } => *id == node && *property == wanted,
                Operation::BatchPropertySet { id, properties } => {
                    *id == node && properties.iter().any(|(property, _)| *property == wanted)
                }
                _ => false,
            })
        })
    };
    let moved = commits.iter().position(|operations| {
        operations
            .iter()
            .any(|operation| matches!(operation, Operation::ModelInsert { id, .. } if *id == MODEL))
    });
    assert!(moved.is_some());
    assert_eq!(commit_of(TABLE, PropertyRef::COLUMNS), moved);
    assert!(commit_of(MV_SORT_CPU, PropertyRef::LABEL) >= moved);
}
