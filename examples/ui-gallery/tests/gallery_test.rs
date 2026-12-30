//! Gallery graph, resource, event, mutation, and reset tests (§7.2, §7.3, §7.6, §8, §12.1, §14).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use srui_example_ui_gallery::{ids, scenes::Scene, stats::SIZE_BUCKETS, ui, GalleryApp, SCENES};
use srui_protocol::Event as WireEvent;
use srui_sdk::*;
use srui_semantic_tree::{Event as SemanticEvent, Node, SemanticStore};
use srui_sessiond::{EventOutcome, Session};

const CLIENT: &str = "ui-gallery-test";

// =============================================================================
// Harness
// =============================================================================

fn app() -> Arc<GalleryApp> {
    GalleryApp::start(Arc::new(Session::mint())).expect("gallery starts")
}

/// Emits the contiguous, uniquely identified event sequence `Session` deduplication requires
/// (§18.2): one client instance, `event_seq` starting at 1 and never repeating.
struct Client {
    seq: u64,
}

impl Client {
    fn new() -> Self {
        Self { seq: 0 }
    }

    fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn wire(&self, event: SemanticEvent) -> WireEvent {
        WireEvent::from(&event.with_client_instance_id(CLIENT))
    }

    fn activate(&mut self, session: &Session, node: NodeId) -> WireEvent {
        let seq = self.next_seq();
        self.wire(SemanticEvent::activate(
            seq,
            format!("activate-{seq}"),
            session.current_revision(),
            node,
        ))
    }

    fn value_changed(
        &mut self,
        session: &Session,
        node: NodeId,
        value: impl Into<Value>,
    ) -> WireEvent {
        let seq = self.next_seq();
        self.wire(SemanticEvent::value_changed(
            seq,
            format!("value-{seq}"),
            session.current_revision(),
            node,
            value,
        ))
    }

    fn selection(&mut self, session: &Session, node: NodeId, item: ItemId) -> WireEvent {
        let seq = self.next_seq();
        self.wire(SemanticEvent::selection_changed(
            seq,
            format!("selection-{seq}"),
            session.current_revision(),
            node,
            item,
        ))
    }

    /// A user action left `node` with nothing selected: `SELECTION_CHANGED` with no `value`.
    fn selection_cleared(&mut self, session: &Session, node: NodeId) -> WireEvent {
        let seq = self.next_seq();
        self.wire(SemanticEvent::selection_cleared(
            seq,
            format!("selection-{seq}"),
            session.current_revision(),
            node,
        ))
    }

    fn text_edit(
        &mut self,
        session: &Session,
        node: NodeId,
        text: &str,
        edit_seq: u64,
    ) -> WireEvent {
        let seq = self.next_seq();
        self.wire(SemanticEvent::text_edit(
            seq,
            format!("text-{seq}"),
            session.current_revision(),
            node,
            text,
            EditSeq::new(edit_seq).expect("edit sequence is positive"),
        ))
    }
}

fn dispatch(session: &Session, event: &WireEvent) -> EventOutcome {
    session.process_event(event).expect("event is processable")
}

fn text_of(session: &Session, node: NodeId) -> String {
    session
        .get_node(node)
        .and_then(|node| Text::text_of(&node).map(str::to_string))
        .unwrap_or_default()
}

/// Depth-first walk of every node reachable from the roots.
fn walk(store: &SemanticStore) -> Vec<Node> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = store.root_ids().to_vec();
    stack.reverse();
    while let Some(id) = stack.pop() {
        let Some(node) = store.get_node(id) else {
            continue;
        };
        for child in node.ordered_children.iter().rev() {
            stack.push(*child);
        }
        out.push(node.clone());
    }
    out
}

fn all_nodes(session: &Session) -> Vec<Node> {
    session.with_store(walk)
}

/// Canonical description of everything the gallery owns and a scene may mutate.
///
/// Telemetry nodes (ids at or above [`ids::TELEMETRY_ID_FLOOR`]) and the inspector model are
/// excluded: their counters advance monotonically with traffic, so they are not part of the
/// baseline a reset restores.
fn fingerprint(session: &Session) -> String {
    session.with_store(|store| {
        let mut lines = Vec::new();
        for node in walk(store) {
            if ids::is_telemetry(node.id) {
                continue;
            }
            let mut properties: Vec<String> = node
                .properties
                .iter()
                .map(|(property, value)| {
                    format!("{}={value}", property.standard_name().unwrap_or("unknown"))
                })
                .collect();
            properties.sort();
            let children: Vec<String> = node
                .ordered_children
                .iter()
                .filter(|child| !ids::is_telemetry(**child))
                .map(|child| child.get().to_string())
                .collect();
            lines.push(format!(
                "node {} type {} parent {:?} children [{}] {{{}}}",
                node.id.get(),
                node.node_type.standard_name().unwrap_or("unknown"),
                node.parent_id.map(|parent| parent.get()),
                children.join(","),
                properties.join(", ")
            ));
        }

        for model_id in [ids::LIST_MODEL, ids::TABLE_MODEL] {
            let model = store.get_model(model_id).expect("gallery model exists");
            for index in 0..model.item_count() {
                let item = model.get_item_by_index(index).expect("cached item");
                lines.push(format!(
                    "model {} [{index}] item {} = {}",
                    model_id.get(),
                    item.item_id.get(),
                    item.value
                ));
            }
        }

        lines.join("\n")
    })
}

/// Compares two fingerprints, reporting only the first differing line.
///
/// A whole-fingerprint `assert_eq!` prints two 12 KB strings and hides the one line that matters.
fn assert_same_graph(actual: &str, expected: &str, context: &str) {
    if actual == expected {
        return;
    }
    let mismatch = actual
        .lines()
        .zip(expected.lines())
        .enumerate()
        .find(|(_, (a, b))| a != b);
    match mismatch {
        Some((index, (a, b))) => {
            panic!("{context}: graphs diverge at line {index}\n  actual:   {a}\n  expected: {b}")
        }
        None => panic!(
            "{context}: graphs have different lengths ({} vs {} lines)",
            actual.lines().count(),
            expected.lines().count()
        ),
    }
}

/// Short operation kind names, for asserting the operation mix of a transaction.
fn kinds(operations: &[Operation]) -> Vec<&'static str> {
    operations
        .iter()
        .map(|operation| match operation {
            Operation::CreateNode { .. } => "CREATE_NODE",
            Operation::DeleteNode { .. } => "DELETE_NODE",
            Operation::SetProperty { .. } => "SET_PROPERTY",
            Operation::ClearProperty { .. } => "CLEAR_PROPERTY",
            Operation::MoveNode { .. } => "MOVE_NODE",
            Operation::ReorderChildren { .. } => "REORDER_CHILDREN",
            Operation::BatchPropertySet { .. } => "BATCH_PROPERTY_SET",
            Operation::CreateModel { .. } => "CREATE_MODEL",
            Operation::ModelInsert { .. } => "MODEL_INSERT",
            Operation::ModelDelete { .. } => "MODEL_DELETE",
            Operation::ModelUpdate { .. } => "MODEL_UPDATE",
            Operation::ModelResetRange { .. } => "MODEL_RESET_RANGE",
        })
        .collect()
}

/// Operations touching gallery content, i.e. excluding inspector and telemetry bookkeeping.
fn content_operations(operations: &[Operation]) -> Vec<Operation> {
    operations
        .iter()
        .filter(|operation| match operation {
            Operation::CreateNode { id, .. }
            | Operation::DeleteNode { id }
            | Operation::SetProperty { id, .. }
            | Operation::ClearProperty { id, .. }
            | Operation::MoveNode { id, .. }
            | Operation::BatchPropertySet { id, .. } => !ids::is_telemetry(*id),
            Operation::ReorderChildren { parent_id, .. } => !ids::is_telemetry(*parent_id),
            Operation::CreateModel { id, .. }
            | Operation::ModelInsert { id, .. }
            | Operation::ModelDelete { id, .. }
            | Operation::ModelUpdate { id, .. }
            | Operation::ModelResetRange { id, .. } => *id != ids::TRACE_MODEL,
        })
        .cloned()
        .collect()
}

fn trace_rows(session: &Session) -> Vec<Vec<String>> {
    session.with_store(|store| {
        let model = store.get_model(ids::TRACE_MODEL).expect("trace model");
        (0..model.item_count())
            .map(|index| {
                let item = model.get_item_by_index(index).expect("cached trace row");
                match &item.value {
                    Value::List(cells) => cells
                        .iter()
                        .map(|cell| cell.as_string().unwrap_or_default().to_string())
                        .collect(),
                    other => vec![other.to_string()],
                }
            })
            .collect()
    })
}

// =============================================================================
// Graph coverage (§7.3)
// =============================================================================

#[test]
fn initial_graph_contains_every_supported_node_type() {
    let app = app();
    let present: BTreeSet<u32> = all_nodes(app.session())
        .iter()
        .map(|node| node.node_type.local_id)
        .collect();
    let expected: BTreeSet<u32> = ui::supported_node_types()
        .iter()
        .map(|type_ref| type_ref.local_id)
        .collect();

    assert_eq!(
        present, expected,
        "the gallery must instantiate exactly the node types implemented by the renderer"
    );
    // Surface, Scroll, Column, Row, Grid, Spacer, Separator, Text, RichText, Image, Button,
    // Toggle, TextInput, TextArea, Progress, List, Table, and Tree, plus the standard
    // ChoiceGroup, Select, Tabs, and Dialog (PX-016-G03), and Menu and Toolbar (PX-016-G02).
    assert_eq!(expected.len(), 24);
}

#[test]
fn unsupported_node_types_are_not_advertised() {
    let app = app();
    let present: BTreeSet<u32> = all_nodes(app.session())
        .iter()
        .map(|node| node.node_type.local_id)
        .collect();

    for name in ui::unsupported_node_type_names() {
        let type_ref = TypeRef::resolve_standard(name)
            .unwrap_or_else(|error| panic!("{name} must exist in the registry: {error}"));
        assert!(
            !present.contains(&type_ref.local_id),
            "{name} is not renderable by ControlFactory and must not appear in the gallery"
        );
    }

    // The list stays honest as the registry and the renderer move: every registry node type is
    // either shown by the gallery, listed as unsupported, or `Split` (renderable since
    // PX-070-G02 but not shown here). A type in no group, or in two, fails.
    let supported: BTreeSet<u32> = ui::supported_node_types()
        .iter()
        .map(|type_ref| type_ref.local_id)
        .collect();
    let unsupported: BTreeSet<&str> = ui::unsupported_node_type_names().into_iter().collect();
    assert_eq!(
        unsupported,
        BTreeSet::from(["Slider", "NumberInput"]),
        "the two types the renderer cannot build yet"
    );
    for &(local_id, name) in srui_semantic_tree::STANDARD_NODE_TYPES {
        let groups = [
            supported.contains(&local_id),
            unsupported.contains(name),
            name == "Split",
        ];
        assert_eq!(
            groups.iter().filter(|member| **member).count(),
            1,
            "{name} must be exactly one of: shown by the gallery, listed unsupported, or Split"
        );
    }
}

#[test]
fn every_section_and_collection_is_present() {
    let app = app();
    for node in [
        ids::SURFACE,
        ids::TOOLBAR,
        ids::ROOT_SCROLL,
        ids::HERO_COLUMN,
        ids::TYPO_COLUMN,
        ids::CTRL_COLUMN,
        ids::LAYOUT_COLUMN,
        ids::COLL_COLUMN,
        ids::CHOICE_COLUMN,
        ids::WINDOW_TOOLBAR,
        ids::MENU_VIEW,
        ids::MENU_PROCESS,
        ids::CONTEXT_MENU,
        ids::ICON_COLUMN,
        ids::INSPECT_COLUMN,
        ids::CONN_COLUMN,
    ] {
        assert!(
            app.session().contains_node(node),
            "section root {} must exist",
            node.get()
        );
    }

    // Nine sections, in gallery order.
    assert_eq!(
        app.session().with_store(|store| store
            .children_of(ids::GALLERY_COLUMN)
            .map(<[NodeId]>::to_vec)),
        Some(vec![
            ids::HERO_COLUMN,
            ids::TYPO_COLUMN,
            ids::CTRL_COLUMN,
            ids::LAYOUT_COLUMN,
            ids::COLL_COLUMN,
            ids::CHOICE_COLUMN,
            ids::ICON_COLUMN,
            ids::INSPECT_COLUMN,
            ids::CONN_COLUMN,
        ])
    );

    app.session().with_store(|store| {
        assert_eq!(
            store
                .get_model(ids::TABS_PROCESS_MODEL)
                .expect("tabs page model")
                .item_count(),
            ui::BASELINE_PROCESS_ROWS.len() as u64
        );
        assert_eq!(
            store
                .get_model(ids::LIST_MODEL)
                .expect("list model")
                .item_count(),
            ui::BASELINE_LIST_ROWS.len() as u64
        );
        assert_eq!(
            store
                .get_model(ids::TABLE_MODEL)
                .expect("table model")
                .item_count(),
            ui::BASELINE_TABLE_ROWS.len() as u64
        );
    });

    // All eight standard text roles are demonstrated, one node each.
    let roles: BTreeSet<String> = ids::TYPO_ROLE_NODES
        .iter()
        .map(|node| {
            let node = app.session().get_node(*node).expect("typography node");
            format!("{:?}", Text::role_of(&node).expect("role is set"))
        })
        .collect();
    assert_eq!(roles.len(), 8, "one node per standard text role");
}

// =============================================================================
// Resource delivery (§14, §19.2)
// =============================================================================

#[test]
fn gallery_image_is_published_and_referenced_by_the_image_node() {
    let app = app();
    let hash = app.image().expect("image published");

    let entry = app
        .session()
        .lookup_resource(&hash)
        .expect("published resource is retained");
    assert_eq!(
        entry.bytes.as_ref(),
        srui_example_ui_gallery::GALLERY_IMAGE,
        "the retained bytes must be the committed asset"
    );
    assert_eq!(
        entry.encoded_length as usize,
        srui_example_ui_gallery::GALLERY_IMAGE.len()
    );

    let node = app.session().get_node(ids::HERO_IMAGE).expect("image node");
    assert_eq!(
        Image::resource_of(&node),
        Some(hash),
        "the image node must reference the published hash, not inline bytes"
    );
}

// =============================================================================
// Events (§7.6, §7.7, §27)
// =============================================================================

#[test]
fn button_activation_commits_exactly_one_status_transaction() {
    let app = app();
    let mut client = Client::new();

    let before = app.session().current_revision();
    let event = client.activate(app.session(), ids::BTN_NORMAL);
    let outcome = dispatch(app.session(), &event);

    assert!(
        matches!(outcome, EventOutcome::Processed { .. }),
        "ACTIVATE on an enabled button must be accepted, got {outcome:?}"
    );
    assert_eq!(
        app.session().current_revision(),
        before + 1,
        "one accepted event produces exactly one transaction"
    );
    let status = text_of(app.session(), ids::CTRL_STATUS);
    assert!(
        status.contains("ACTIVATE") && status.contains("Normal"),
        "status line must report the activation, got {status:?}"
    );
}

#[test]
fn toggle_value_changed_echoes_the_authoritative_value() {
    let app = app();
    let mut client = Client::new();

    let event = client.value_changed(app.session(), ids::TOGGLE_SWITCH, true);
    dispatch(app.session(), &event);

    let node = app
        .session()
        .get_node(ids::TOGGLE_SWITCH)
        .expect("toggle node");
    assert_eq!(
        Toggle::value_of(&node),
        Some(true),
        "the server echoes the value back rather than trusting the client's local view"
    );
    assert!(text_of(app.session(), ids::CTRL_STATUS).contains("VALUE_CHANGED"));
}

#[test]
fn malformed_gallery_events_are_settled_as_rejected_without_side_effects() {
    let app = app();
    let mut client = Client::new();
    let revision = app.session().current_revision();

    let wrong_autoplay = client.value_changed(app.session(), ids::TOGGLE_AUTOPLAY, "not a bool");
    let outcome = dispatch(app.session(), &wrong_autoplay);
    match outcome {
        EventOutcome::Rejected {
            error: EventValidationError::PolicyRejected(reason),
            ..
        } => assert!(
            reason.contains("requires a bool value"),
            "rejection must explain the malformed autoplay value: {reason}"
        ),
        other => panic!("malformed autoplay event must be rejected, got {other:?}"),
    }
    assert!(!app.autoplay());
    assert_eq!(app.session().current_revision(), revision);

    assert!(
        matches!(
            dispatch(app.session(), &wrong_autoplay),
            EventOutcome::Duplicate {
                accepted: false,
                ..
            }
        ),
        "a replay must preserve the settled rejection instead of redispatching"
    );

    let wrong_demo = client.value_changed(app.session(), ids::TOGGLE_SWITCH, "not a bool");
    assert!(
        matches!(
            dispatch(app.session(), &wrong_demo),
            EventOutcome::Rejected {
                error: EventValidationError::PolicyRejected(_),
                ..
            }
        ),
        "a malformed demo-toggle value must be rejected"
    );
    assert_eq!(
        Toggle::value_of(
            &app.session()
                .get_node(ids::TOGGLE_SWITCH)
                .expect("switch exists")
        ),
        Some(ui::BASELINE_TOGGLE_SWITCH)
    );

    let seq = client.next_seq();
    let malformed_selection = client.wire(
        SemanticEvent::selection_cleared(
            seq,
            format!("selection-{seq}"),
            app.session().current_revision(),
            ids::LIST,
        )
        .with_argument(VALUE, Value::String("row 0".to_string())),
    );
    assert!(
        matches!(
            dispatch(app.session(), &malformed_selection),
            EventOutcome::Rejected {
                error: EventValidationError::PolicyRejected(_),
                ..
            }
        ),
        "a selection whose value is not an item id must be rejected, never read as a clear"
    );
    assert_eq!(app.with_state(|state| state.list_selection), None);
    assert_eq!(
        app.session().current_revision(),
        revision,
        "rejected events must not commit gallery mutations"
    );
}

#[test]
fn autoplay_toggle_drives_server_state() {
    let app = app();
    let mut client = Client::new();

    assert!(!app.autoplay());
    let on = client.value_changed(app.session(), ids::TOGGLE_AUTOPLAY, true);
    dispatch(app.session(), &on);
    assert!(app.autoplay());

    let off = client.value_changed(app.session(), ids::TOGGLE_AUTOPLAY, false);
    dispatch(app.session(), &off);
    assert!(!app.autoplay());
}

#[test]
fn text_edit_commit_is_instrumented_without_faking_or_double_counting_transactions() {
    let app = app();
    let mut client = Client::new();
    let before = app.session().current_revision();
    let metrics_before = app.with_state(|state| {
        (
            state.metrics.transactions(),
            state.metrics.operations(),
            state.metrics.events(),
        )
    });
    let event = client.text_edit(app.session(), ids::INPUT_PLAIN, "edited by client", 1);

    assert!(
        matches!(
            dispatch(app.session(), &event),
            EventOutcome::Processed { .. }
        ),
        "a valid text edit must be accepted by the default Session policy"
    );
    assert_eq!(
        app.session().current_revision(),
        before.saturating_add(2),
        "the built-in edit is followed by exactly one instrumentation commit"
    );
    let input = app
        .session()
        .get_node(ids::INPUT_PLAIN)
        .expect("text input exists");
    assert_eq!(
        input.get_property(VALUE).and_then(Value::as_string),
        Some("edited by client"),
        "accepted TEXT_EDIT must update authoritative node state"
    );

    let metrics_after = app.with_state(|state| {
        (
            state.metrics.transactions(),
            state.metrics.operations(),
            state.metrics.events(),
        )
    });
    assert_eq!(metrics_after.0, metrics_before.0.saturating_add(2));
    assert!(
        metrics_after.1 >= metrics_before.1.saturating_add(2),
        "the real value and validation operations must be metered"
    );
    assert_eq!(metrics_after.2, metrics_before.2.saturating_add(1));

    let rows = trace_rows(app.session());
    assert!(
        rows.iter()
            .any(|row| row[1] == "C→S" && row[2] == "TEXT_EDIT"),
        "the inbound edit must appear in the inspector"
    );
    assert!(
        rows.iter().any(|row| {
            row[1] == "S→C"
                && row[2] == "SET_PROPERTY"
                && row[3].contains(&format!("node {}", ids::INPUT_PLAIN.get()))
        }),
        "the authoritative edit operations must appear in the inspector"
    );
    assert!(text_of(app.session(), ids::INSPECT_LAST_EVENT).contains("TEXT_EDIT"));
    let revision = app.session().current_revision();
    assert_eq!(
        text_of(app.session(), ids::INSPECT_REVISION),
        format!("Revision: {revision}")
    );
    assert_eq!(
        text_of(app.session(), ids::CONN_REVISION),
        format!("Revision: {revision} (journal head {revision})")
    );
    assert!(
        text_of(app.session(), ids::CONN_LAG).contains("min 0"),
        "a fresh edit must be measured against its authoritative commit base"
    );
}

#[test]
fn scene_buttons_advance_and_reset_the_tour() {
    let app = app();
    let mut client = Client::new();

    let next = client.activate(app.session(), ids::BTN_NEXT);
    dispatch(app.session(), &next);
    assert_eq!(app.scene(), Scene::Content);

    let previous = client.activate(app.session(), ids::BTN_PREV);
    dispatch(app.session(), &previous);
    assert_eq!(app.scene(), Scene::Baseline);

    let next = client.activate(app.session(), ids::BTN_NEXT);
    dispatch(app.session(), &next);
    let reset = client.activate(app.session(), ids::BTN_RESET);
    dispatch(app.session(), &reset);
    assert_eq!(app.scene(), Scene::Baseline);
}

#[test]
fn collection_selection_is_resolved_against_authoritative_state() {
    let app = app();
    let mut client = Client::new();

    let known = client.selection(app.session(), ids::LIST, ids::LIST_ITEMS[2]);
    dispatch(app.session(), &known);
    assert_eq!(
        app.with_state(|state| state.list_selection),
        Some(ids::LIST_ITEMS[2])
    );
    assert!(text_of(app.session(), ids::COLL_SELECTION).contains("List selection"));

    let unknown = client.selection(app.session(), ids::TABLE, ItemId::new(9_999));
    dispatch(app.session(), &unknown);
    assert_eq!(
        app.with_state(|state| state.table_selection),
        None,
        "an item the server does not hold must never become a recorded selection"
    );
    assert!(text_of(app.session(), ids::COLL_SELECTION).contains("refused"));
}

/// A `SELECTION_CHANGED` with no `value` is the user clearing the selection (§7.6;
/// spec/registries.md §4.4): it forgets only that collection's recorded selection.
#[test]
fn a_cleared_collection_selection_forgets_the_recorded_item() {
    let app = app();
    let mut client = Client::new();

    let list = client.selection(app.session(), ids::LIST, ids::LIST_ITEMS[1]);
    dispatch(app.session(), &list);
    let table = client.selection(app.session(), ids::TABLE, ids::TABLE_ITEMS[0]);
    dispatch(app.session(), &table);
    assert_eq!(
        app.with_state(|state| state.list_selection),
        Some(ids::LIST_ITEMS[1])
    );

    let revision = app.session().current_revision();
    let cleared = client.selection_cleared(app.session(), ids::LIST);
    assert!(
        matches!(
            dispatch(app.session(), &cleared),
            EventOutcome::Processed { .. }
        ),
        "a cleared selection is processed, never rejected as malformed"
    );
    assert_eq!(app.with_state(|state| state.list_selection), None);
    assert_eq!(
        app.with_state(|state| state.table_selection),
        Some(ids::TABLE_ITEMS[0]),
        "clearing the List leaves the Table's selection alone"
    );
    assert!(app.session().current_revision() > revision);
    assert_eq!(
        text_of(app.session(), ids::COLL_SELECTION),
        "List selection cleared \u{b7} nothing is selected"
    );
}

// =============================================================================
// Choices and dialogs (§4 inv. 13, §7.2, §7.4, §7.6, §7.7, §22.4; PX-016-G03)
// =============================================================================

fn choice_status(app: &GalleryApp) -> String {
    text_of(app.session(), ids::CHOICE_STATUS)
}

/// Every node with its parent and ordered children: equal before and after means no node was
/// created, deleted, moved or reordered in between.
fn structure(app: &GalleryApp) -> Vec<(NodeId, Option<NodeId>, Vec<NodeId>)> {
    all_nodes(app.session())
        .into_iter()
        .map(|node| (node.id, node.parent_id, node.ordered_children))
        .collect()
}

#[test]
fn choices_section_shows_all_four_types_in_their_baseline_state() {
    let app = app();
    app.session().with_store(|store| {
        let mode = ChoiceGroup::from_store(store, ids::CHOICE_MODE).expect("a ChoiceGroup");
        assert_eq!(mode.choices(store), ui::choices(&ui::MODE_CHOICES));
        assert_eq!(
            mode.selected_choice(store).map(|choice| choice.title),
            Some("Live".to_string())
        );

        let refresh = ChoiceGroup::from_store(store, ids::CHOICE_REFRESH).expect("a ChoiceGroup");
        assert_eq!(refresh.choices(store).len(), 7);
        assert_eq!(
            refresh.selected_choice(store).map(|choice| choice.title),
            Some("1 second".to_string())
        );

        let view = Select::from_store(store, ids::SELECT_VIEW).expect("a Select");
        assert_eq!(view.label(store), Some("Saved view"));
        assert_eq!(
            view.choices(store)
                .into_iter()
                .map(|choice| choice.title)
                .collect::<Vec<_>>(),
            ["Default", "Busy processes", "My processes"]
        );
        assert_eq!(view.selected(store), Some(ui::BASELINE_VIEW));

        // Three pages, each a Column child titled by its own label; the first is selected.
        let tabs = Tabs::from_store(store, ids::TABS).expect("a Tabs");
        assert_eq!(tabs.pages(store), &ids::TABS_PAGES);
        for (page, title) in ids::TABS_PAGES.into_iter().zip(ui::TABS_PAGE_TITLES) {
            assert!(Column::from_store(store, page).is_some());
            assert_eq!(Tabs::page_title(store, page), Some(title));
        }
        assert_eq!(tabs.selection(store), Some(ui::BASELINE_TABS_PAGE));
        assert_eq!(tabs.selected_page(store), Some(ids::TABS_PAGE_PROCESSES));
        let table = Table::from_store(store, ids::TABS_PROCESS_TABLE).expect("a Table");
        assert_eq!(
            store.parent_of(table.id()),
            Some(Some(ids::TABS_PAGE_PROCESSES))
        );
        assert_eq!(table.selection_mode(store), Some(SelectionMode::Single));

        // The dialog exists from the start, not presented, with its cancel and default buttons.
        let dialog = Dialog::from_store(store, ids::DIALOG).expect("a Dialog");
        assert_eq!(dialog.label(store), Some("Save view"));
        assert_eq!(dialog.visibility(store), Some(Visibility::Collapsed));
        assert!(!dialog.is_presented(store));
        assert_eq!(
            store.children_of(ids::DIALOG),
            Some(&[ids::DIALOG_TEXT, ids::DIALOG_INPUT, ids::DIALOG_BUTTON_ROW][..])
        );
        assert_eq!(
            store.children_of(ids::DIALOG_BUTTON_ROW),
            Some(&[ids::DIALOG_CANCEL, ids::DIALOG_SAVE][..])
        );
        let cancel = Button::new(ids::DIALOG_CANCEL);
        let save = Button::new(ids::DIALOG_SAVE);
        assert_eq!(cancel.label(store), Some("Cancel"));
        assert_eq!(cancel.shortcut(store), Some("escape"));
        assert_eq!(save.label(store), Some("Save"));
        assert_eq!(save.shortcut(store), Some("return"));
        assert_eq!(save.role(store), Some(ActionRole::Primary));
        assert_eq!(
            TextInput::new(ids::DIALOG_INPUT).label(store),
            Some("View name")
        );
        assert_eq!(
            Button::new(ids::BTN_OPEN_DIALOG).label(store),
            Some("Open dialog\u{2026}")
        );
    });
    assert_eq!(choice_status(&app), ui::BASELINE_CHOICE_STATUS);
}

#[test]
fn a_choice_selection_becomes_the_authoritative_value_in_one_transaction() {
    let app = app();
    let mut client = Client::new();

    for (node, item, status) in [
        (ids::CHOICE_MODE, 2, "Mode \u{2192} History \u{b7} item 2"),
        (
            ids::CHOICE_REFRESH,
            250,
            "Refresh interval \u{2192} 250 milliseconds \u{b7} item 250",
        ),
        (
            ids::SELECT_VIEW,
            3,
            "Saved view \u{2192} My processes \u{b7} item 3",
        ),
    ] {
        let before = app.session().current_revision();
        let event = client.selection(app.session(), node, ItemId::new(item));
        let outcome = dispatch(app.session(), &event);
        assert!(
            matches!(outcome, EventOutcome::Processed { .. }),
            "SELECTION_CHANGED on node {} must be accepted, got {outcome:?}",
            node.get()
        );
        assert_eq!(
            app.session().current_revision(),
            before + 1,
            "one accepted selection produces exactly one transaction"
        );
        assert_eq!(
            app.session()
                .get_node(node)
                .and_then(|node| node.get_property(VALUE).cloned()),
            Some(Value::ItemId(ItemId::new(item))),
            "the server commits the user's choice as the node's value"
        );
        assert_eq!(choice_status(&app), status);
    }

    // The round trip is visible in the protocol inspector, both directions.
    let rows = trace_rows(app.session());
    let select = format!("node {} ", ids::SELECT_VIEW.get());
    assert!(
        rows.iter().any(|row| row[1] == "C\u{2192}S"
            && row[2] == "SELECTION_CHANGED"
            && row[3].starts_with(&select)
            && row[3].ends_with("choice item 3")),
        "the inbound selection must be traced, got {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|row| row[1] == "S\u{2192}C" && row[2] == "SET_PROPERTY"),
        "the committed value must be traced"
    );
}

#[test]
fn a_choice_the_control_does_not_offer_is_refused_and_its_value_is_kept() {
    let app = app();
    let mut client = Client::new();

    // An item id that is another control's choice, not this one's.
    let stale = client.selection(app.session(), ids::CHOICE_MODE, ItemId::new(5_000));
    assert!(matches!(
        dispatch(app.session(), &stale),
        EventOutcome::Processed { .. }
    ));
    assert_eq!(
        app.session()
            .with_store(|store| ChoiceGroup::new(ids::CHOICE_MODE).selected(store)),
        Some(ui::BASELINE_MODE),
        "an item the control does not offer never becomes its value"
    );
    assert_eq!(
        choice_status(&app),
        "Mode choice refused \u{b7} item 5000 is not one of its choices"
    );

    // A report with no item id is malformed for a choice control: rejected, nothing committed.
    let revision = app.session().current_revision();
    let cleared = client.selection_cleared(app.session(), ids::SELECT_VIEW);
    assert!(
        matches!(
            dispatch(app.session(), &cleared),
            EventOutcome::Rejected {
                error: EventValidationError::PolicyRejected(_),
                ..
            }
        ),
        "a choice control has no cleared-by-the-user state"
    );
    let seq = client.next_seq();
    let by_title = client.wire(
        SemanticEvent::selection_cleared(
            seq,
            format!("selection-{seq}"),
            app.session().current_revision(),
            ids::SELECT_VIEW,
        )
        .with_argument(VALUE, Value::String("My processes".to_string())),
    );
    assert!(
        matches!(
            dispatch(app.session(), &by_title),
            EventOutcome::Rejected {
                error: EventValidationError::PolicyRejected(_),
                ..
            }
        ),
        "a choice named by title instead of item id must be rejected"
    );
    assert_eq!(app.session().current_revision(), revision);
    assert_eq!(
        app.session()
            .with_store(|store| Select::new(ids::SELECT_VIEW).selected(store)),
        Some(ui::BASELINE_VIEW)
    );
}

#[test]
fn a_tabs_page_selection_commits_the_page_and_refuses_a_node_that_is_not_one() {
    let app = app();
    let mut client = Client::new();
    let tabs = Tabs::new(ids::TABS);
    let page_item = |page: NodeId| ItemId::new(page.get());

    let before = app.session().current_revision();
    let disks = client.selection(app.session(), ids::TABS, page_item(ids::TABS_PAGE_DISKS));
    assert!(matches!(
        dispatch(app.session(), &disks),
        EventOutcome::Processed { .. }
    ));
    assert_eq!(app.session().current_revision(), before + 1);
    assert_eq!(
        app.session().with_store(|store| tabs.selection(store)),
        Some(ids::TABS_PAGE_DISKS)
    );
    assert_eq!(
        choice_status(&app),
        format!(
            "Tabs \u{2192} Disks \u{b7} page node {}",
            ids::TABS_PAGE_DISKS.get()
        )
    );

    // A node that exists but is not a page of this Tabs (a grandchild), and one that does not.
    for stranger in [ids::TABS_PROCESS_TABLE, NodeId::new(9_999)] {
        let event = client.selection(app.session(), ids::TABS, page_item(stranger));
        assert!(matches!(
            dispatch(app.session(), &event),
            EventOutcome::Processed { .. }
        ));
        assert_eq!(
            app.session().with_store(|store| tabs.selection(store)),
            Some(ids::TABS_PAGE_DISKS),
            "a node that is not a page never becomes the selection"
        );
        assert_eq!(
            choice_status(&app),
            format!(
                "Tabs page refused \u{b7} node {} is not one of its pages",
                stranger.get()
            )
        );
    }

    let revision = app.session().current_revision();
    let cleared = client.selection_cleared(app.session(), ids::TABS);
    assert!(
        matches!(
            dispatch(app.session(), &cleared),
            EventOutcome::Rejected {
                error: EventValidationError::PolicyRejected(_),
                ..
            }
        ),
        "a Tabs report with no page is malformed"
    );
    assert_eq!(app.session().current_revision(), revision);
}

#[test]
fn a_row_selected_on_a_tabs_page_is_resolved_against_authoritative_state() {
    let app = app();
    let mut client = Client::new();

    let known = client.selection(app.session(), ids::TABS_PROCESS_TABLE, ItemId::new(202));
    dispatch(app.session(), &known);
    assert_eq!(
        choice_status(&app),
        "Processes page \u{b7} row item 202 \u{b7} ui-gallery \u{b7} 977 \u{b7} 0.6%"
    );

    let unknown = client.selection(app.session(), ids::TABS_PROCESS_TABLE, ItemId::new(9_999));
    dispatch(app.session(), &unknown);
    assert!(choice_status(&app).contains("row refused"));

    let cleared = client.selection_cleared(app.session(), ids::TABS_PROCESS_TABLE);
    assert!(matches!(
        dispatch(app.session(), &cleared),
        EventOutcome::Processed { .. }
    ));
    assert_eq!(
        choice_status(&app),
        "Processes page \u{b7} row selection cleared"
    );
    assert_eq!(
        app.session().with_store(|store| store
            .get_node(ids::TABS_PROCESS_TABLE)
            .and_then(|node| node.promoted_selection())),
        None,
        "the row highlight stays local: nothing is promoted"
    );
}

#[test]
fn the_dialog_is_presented_and_dismissed_in_place() {
    let app = app();
    let mut client = Client::new();
    let dialog = Dialog::new(ids::DIALOG);
    let nodes = structure(&app);
    let presented = |app: &GalleryApp| app.session().with_store(|store| dialog.is_presented(store));
    assert!(!presented(&app));

    // Open: one transaction that flips `visibility`, never a structural operation.
    let before = app.session().current_revision();
    let open = client.activate(app.session(), ids::BTN_OPEN_DIALOG);
    assert!(matches!(
        dispatch(app.session(), &open),
        EventOutcome::Processed { .. }
    ));
    assert_eq!(app.session().current_revision(), before + 1);
    assert!(presented(&app));
    assert_eq!(
        app.session().with_store(|store| dialog.visibility(store)),
        Some(Visibility::Visible)
    );
    assert_eq!(choice_status(&app), "Dialog presented \u{b7} Save view");
    assert_eq!(structure(&app), nodes, "presenting is not structural");

    // Cancel (the `escape` button) dismisses it and saves nothing.
    let cancel = client.activate(app.session(), ids::DIALOG_CANCEL);
    dispatch(app.session(), &cancel);
    assert!(!presented(&app));
    assert_eq!(
        app.session().with_store(|store| dialog.visibility(store)),
        Some(Visibility::Collapsed)
    );
    assert_eq!(
        choice_status(&app),
        "Dialog dismissed \u{b7} cancelled, nothing saved"
    );

    // Open again, type a name, Save (the `return` button).
    let open = client.activate(app.session(), ids::BTN_OPEN_DIALOG);
    dispatch(app.session(), &open);
    assert!(presented(&app));
    let edit = client.text_edit(app.session(), ids::DIALOG_INPUT, "Busy on battery", 1);
    assert!(matches!(
        dispatch(app.session(), &edit),
        EventOutcome::Processed { .. }
    ));
    let save = client.activate(app.session(), ids::DIALOG_SAVE);
    dispatch(app.session(), &save);
    assert!(!presented(&app));
    assert_eq!(
        choice_status(&app),
        "Dialog dismissed \u{b7} saved view \u{201c}Busy on battery\u{201d}"
    );
    assert_eq!(
        structure(&app),
        nodes,
        "the whole round trip is scalar: the dialog and its content stay in the tree"
    );

    // The last step is visible in the protocol inspector, both directions.
    let rows = trace_rows(app.session());
    assert!(
        rows.iter().any(|row| row[1] == "C\u{2192}S"
            && row[2] == "ACTIVATE"
            && row[3].ends_with("dialog save")),
        "the Save activation must be traced, got {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|row| row[1] == "S\u{2192}C" && row[2] == "SET_PROPERTY"),
        "the visibility commit must be traced"
    );
}

// =============================================================================
// Window shell and icons (§4 inv. 13, §7.2, §7.3, §7.6, §7.7, §22.4, §23; PX-016-G02)
// =============================================================================

fn shell_status(app: &GalleryApp) -> String {
    text_of(app.session(), ids::SHELL_STATUS)
}

/// Dispatches `event`, requiring that it is accepted and commits exactly one transaction.
fn accept(app: &GalleryApp, event: &WireEvent) {
    let before = app.session().current_revision();
    let outcome = dispatch(app.session(), event);
    assert!(
        matches!(outcome, EventOutcome::Processed { .. }),
        "event on node {} must be accepted, got {outcome:?}",
        event.node_id
    );
    assert_eq!(
        app.session().current_revision(),
        before + 1,
        "one accepted event produces exactly one transaction"
    );
}

/// The state the shell handlers own, as the graph holds it: pause title and icon, the menu
/// command's title, whether each Refresh is enabled, the mode on the toolbar and in the menu,
/// the saved view, each pane on the toolbar and in the menu, the interval items, and the icon
/// toggle.
#[derive(Debug, PartialEq, Eq)]
struct ShellValues {
    pause_label: Option<String>,
    pause_icon: Option<Icon>,
    menu_pause_label: Option<String>,
    refresh_enabled: [bool; 2],
    mode: Option<ItemId>,
    menu_mode: [Option<bool>; 2],
    view: Option<ItemId>,
    graphs: [Option<bool>; 2],
    inspector: [Option<bool>; 2],
    interval: [Option<bool>; 3],
    icon_toggle: Option<bool>,
}

fn shell_values(store: &SemanticStore) -> ShellValues {
    let label = |node| Button::get_label(store, node).map(str::to_string);
    let checked = |node| Toggle::get_value(store, node);
    ShellValues {
        pause_label: label(ids::TOOL_PAUSE),
        pause_icon: Button::get_icon(store, ids::TOOL_PAUSE),
        menu_pause_label: label(ids::MENU_VIEW_PAUSE),
        refresh_enabled: [ids::TOOL_REFRESH, ids::MENU_VIEW_REFRESH]
            .map(|node| Button::is_enabled_for(store, node)),
        mode: ChoiceGroup::new(ids::TOOL_MODE).selected(store),
        menu_mode: ids::MENU_VIEW_MODE_ITEMS.map(checked),
        view: Select::new(ids::TOOL_VIEW).selected(store),
        graphs: [ids::TOOL_GRAPHS, ids::MENU_VIEW_GRAPHS].map(checked),
        inspector: [ids::TOOL_INSPECTOR, ids::MENU_VIEW_INSPECTOR].map(checked),
        interval: ids::MENU_INTERVAL_ITEMS.map(checked),
        icon_toggle: checked(ids::ICON_TOGGLE),
    }
}

fn baseline_shell_values() -> ShellValues {
    ShellValues {
        pause_label: Some("Pause".to_string()),
        pause_icon: Some(Icon::Pause),
        menu_pause_label: Some("Pause Updates".to_string()),
        refresh_enabled: [true, true],
        mode: Some(ItemId::new(1)),
        menu_mode: [Some(true), Some(false)],
        view: Some(ItemId::new(1)),
        graphs: [Some(true), Some(true)],
        inspector: [Some(false), Some(false)],
        interval: [Some(false), Some(true), Some(false)],
        icon_toggle: Some(false),
    }
}

/// The node types of `nodes` in `store`, by registry name.
fn type_names(store: &SemanticStore, nodes: &[NodeId]) -> Vec<&'static str> {
    nodes
        .iter()
        .map(|node| {
            store
                .get_node(*node)
                .and_then(|node| node.node_type.standard_name())
                .unwrap_or("missing")
        })
        .collect()
}

/// The window has one Toolbar and two menu-bar Menus as direct children of its root Surface,
/// and the collections Table has a context Menu; every item is of an admitted kind and stands
/// in the documented order.
#[test]
fn the_window_shell_is_published_under_the_root_surface_and_the_table() {
    let app = app();
    app.session().with_store(|store| {
        // The root Surface: its content, then the toolbar and the menu-bar menus.
        assert_eq!(store.parent_of(ids::SURFACE), Some(None));
        assert_eq!(
            store.children_of(ids::SURFACE),
            Some(
                &[
                    ids::ROOT_COLUMN,
                    ids::WINDOW_TOOLBAR,
                    ids::MENU_VIEW,
                    ids::MENU_PROCESS
                ][..]
            )
        );

        // Toolbar: every admitted item kind, in toolbar order.
        let toolbar = Toolbar::from_store(store, ids::WINDOW_TOOLBAR).expect("a Toolbar");
        assert_eq!(toolbar.label(store), Some("Gallery toolbar"));
        assert_eq!(toolbar.items(store), &ids::TOOL_ITEMS);
        assert_eq!(
            type_names(store, &ids::TOOL_ITEMS),
            [
                "Button",
                "Button",
                "ChoiceGroup",
                "Spacer",
                "Button",
                "Button",
                "Select",
                "Toggle",
                "Toggle",
                "TextInput"
            ]
        );
        for (node, label, icon) in [
            (ids::TOOL_PAUSE, "Pause", Icon::Pause),
            (ids::TOOL_REFRESH, "Refresh", Icon::Refresh),
            (ids::TOOL_TAG, "Tag", Icon::Tag),
            (ids::TOOL_TERMINATE, "Terminate\u{2026}", Icon::Stop),
        ] {
            let button = Button::from_store(store, node).expect("a Button");
            assert_eq!(button.label(store), Some(label));
            assert_eq!(button.icon(store), Some(icon));
            assert_eq!(
                button.shortcut(store),
                None,
                "a toolbar command also in a menu leaves the shortcut to the menu item"
            );
        }
        for (node, label, icon) in [
            (ids::TOOL_GRAPHS, "Graphs", Icon::TopPane),
            (ids::TOOL_INSPECTOR, "Inspector", Icon::TrailingSidebar),
        ] {
            let toggle = Toggle::from_store(store, node).expect("a Toggle");
            assert_eq!(toggle.label(store), Some(label));
            assert_eq!(toggle.icon(store), Some(icon));
        }
        let mode = ChoiceGroup::from_store(store, ids::TOOL_MODE).expect("a ChoiceGroup");
        assert_eq!(mode.choices(store), ui::choices(&ui::MODE_CHOICES));
        assert_eq!(mode.choices(store).len(), 2);
        let view = Select::from_store(store, ids::TOOL_VIEW).expect("a Select");
        assert_eq!(view.choices(store), ui::choices(&ui::VIEW_CHOICES));
        assert_eq!(view.choices(store).len(), 3);
        let filter = TextInput::from_store(store, ids::TOOL_FILTER).expect("a TextInput");
        assert_eq!(filter.role(store), Some(InputRole::Search));
        assert_eq!(filter.placeholder(store), Some("Filter"));
        assert_eq!(filter.shortcut(store), Some("primary+alt+f"));
        assert_eq!(filter.value(store), Some(""));

        // View menu: commands, a one-of-many group, independent check items, a submenu.
        let view_menu = Menu::from_store(store, ids::MENU_VIEW).expect("a Menu");
        assert_eq!(view_menu.label(store), Some("View"));
        assert_eq!(view_menu.placement(store), Some(MenuPlacement::MenuBar));
        assert_eq!(view_menu.items(store), &ids::MENU_VIEW_ITEMS);
        assert_eq!(
            type_names(store, &ids::MENU_VIEW_ITEMS),
            [
                "Button",
                "Button",
                "Separator",
                "Toggle",
                "Toggle",
                "Separator",
                "Toggle",
                "Toggle",
                "Separator",
                "Menu"
            ]
        );
        let titles = |nodes: &[NodeId]| -> Vec<Option<String>> {
            nodes
                .iter()
                .map(|node| {
                    store
                        .get_node(*node)
                        .and_then(|node| node.get_property(LABEL))
                        .and_then(Value::as_string)
                        .map(str::to_string)
                })
                .collect()
        };
        let named = |names: &[&str]| -> Vec<Option<String>> {
            names.iter().map(|name| Some(name.to_string())).collect()
        };
        assert_eq!(
            titles(&[
                ids::MENU_VIEW_PAUSE,
                ids::MENU_VIEW_REFRESH,
                ids::MENU_VIEW_LIVE,
                ids::MENU_VIEW_HISTORY,
                ids::MENU_VIEW_GRAPHS,
                ids::MENU_VIEW_INSPECTOR,
                ids::MENU_INTERVAL,
            ]),
            named(&[
                "Pause Updates",
                "Refresh Now",
                "Live",
                "History",
                "Show Graphs",
                "Show Inspector",
                "Update Interval",
            ])
        );
        assert_eq!(
            Button::new(ids::MENU_VIEW_PAUSE).shortcut(store),
            Some("primary+alt+p")
        );
        assert_eq!(
            Button::new(ids::MENU_VIEW_REFRESH).shortcut(store),
            Some("primary+r")
        );
        let interval = Menu::from_store(store, ids::MENU_INTERVAL).expect("a submenu");
        assert_eq!(interval.placement(store), Some(MenuPlacement::Submenu));
        assert_eq!(interval.items(store), &ids::MENU_INTERVAL_ITEMS);
        assert_eq!(
            titles(&ids::MENU_INTERVAL_ITEMS),
            named(&ui::INTERVAL_TITLES)
        );
        assert_eq!(type_names(store, &ids::MENU_INTERVAL_ITEMS), ["Toggle"; 3]);

        // Process menu: one command waits for a selected table row and says so.
        let process = Menu::from_store(store, ids::MENU_PROCESS).expect("a Menu");
        assert_eq!(process.label(store), Some("Process"));
        assert_eq!(process.placement(store), Some(MenuPlacement::MenuBar));
        assert_eq!(
            process.items(store),
            [ids::MENU_PROCESS_TAG, ids::MENU_PROCESS_TERMINATE]
        );
        let tag = Button::from_store(store, ids::MENU_PROCESS_TAG).expect("a Button");
        assert_eq!(tag.label(store), Some("Tag Selected"));
        assert_eq!(tag.shortcut(store), Some("primary+shift+t"));
        assert_eq!(tag.enabled(store), Some(false));
        assert_eq!(
            tag.accessible_description(store),
            Some("Enabled while a row of the Subsystem limits table is selected")
        );
        let terminate = Button::new(ids::MENU_PROCESS_TERMINATE);
        assert_eq!(terminate.label(store), Some("Terminate\u{2026}"));
        assert_eq!(
            terminate.enabled(store),
            None,
            "an absent `enabled` means enabled"
        );

        // Context menu: the one Menu child of the collections Table.
        let context = Menu::from_store(store, ids::CONTEXT_MENU).expect("a Menu");
        assert_eq!(context.placement(store), Some(MenuPlacement::Context));
        assert_eq!(store.parent_of(context.id()), Some(Some(ids::TABLE)));
        assert_eq!(
            store.children_of(ids::TABLE),
            Some(&[ids::CONTEXT_MENU][..])
        );
        assert_eq!(context.items(store), &ids::CONTEXT_ITEMS);
        assert_eq!(
            type_names(store, &ids::CONTEXT_ITEMS),
            ["Button", "Button", "Separator", "Button"]
        );
        assert_eq!(
            titles(&[ids::CONTEXT_TAG, ids::CONTEXT_INFO, ids::CONTEXT_TERMINATE]),
            named(&["Tag", "Show Info", "Terminate\u{2026}"])
        );

        // The status line stays in view: between the scene row and the scroll view.
        assert_eq!(
            store.children_of(ids::ROOT_COLUMN),
            Some(&[ids::TOOLBAR, ids::SHELL_STATUS, ids::ROOT_SCROLL][..])
        );
        assert_eq!(shell_values(store), baseline_shell_values());
    });
    assert_eq!(shell_status(&app), ui::BASELINE_SHELL_STATUS);

    // Node counts: one Toolbar, four Menus (two in the menu bar, a submenu, a context menu),
    // 34 nodes in the shell block and 19 in the icons block.
    let nodes = all_nodes(app.session());
    let count_of = |node_type: TypeRef| nodes.iter().filter(|n| n.node_type == node_type).count();
    assert_eq!(count_of(Toolbar::NODE_TYPE), 1);
    assert_eq!(count_of(Menu::NODE_TYPE), 4);
    let in_block = |floor: u64| {
        nodes
            .iter()
            .filter(|node| (floor..floor + 100).contains(&node.id.get()))
            .count()
    };
    assert_eq!(in_block(900), 34, "window shell block");
    assert_eq!(in_block(1000), 19, "icons block");
    assert!(
        nodes
            .iter()
            .all(|node| node.id.get() < ids::TRANSIENT_ID_BASE),
        "no baseline node stands in the transient block"
    );
}

/// Shortcuts are unique within the window, and none is a combination macOS reserves.
#[test]
fn gallery_shortcuts_are_unique_and_never_a_reserved_combination() {
    // The canonical values of `Shortcut.macOSReserved`
    // (client-macos/SemanticModel/Shortcut.swift).
    const RESERVED: [&str; 12] = [
        "primary+q",
        "primary+w",
        "primary+h",
        "primary+alt+h",
        "primary+m",
        "primary+tab",
        "primary+c",
        "primary+v",
        "primary+x",
        "primary+a",
        "primary+z",
        "primary+shift+z",
    ];

    let app = app();
    let shortcuts: Vec<(u64, String)> = all_nodes(app.session())
        .iter()
        .filter_map(|node| {
            let shortcut = node.get_property(PropertyRef::SHORTCUT)?.as_string()?;
            Some((node.id.get(), shortcut.to_string()))
        })
        .collect();
    assert_eq!(
        shortcuts.iter().cloned().collect::<BTreeMap<_, _>>(),
        BTreeMap::from([
            (ids::DIALOG_CANCEL.get(), "escape".to_string()),
            (ids::DIALOG_SAVE.get(), "return".to_string()),
            (ids::TOOL_FILTER.get(), "primary+alt+f".to_string()),
            (ids::MENU_VIEW_PAUSE.get(), "primary+alt+p".to_string()),
            (ids::MENU_VIEW_REFRESH.get(), "primary+r".to_string()),
            (ids::MENU_PROCESS_TAG.get(), "primary+shift+t".to_string()),
        ])
    );
    let distinct: BTreeSet<&str> = shortcuts.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(
        distinct.len(),
        shortcuts.len(),
        "no two nodes share a shortcut"
    );
    for (node, shortcut) in &shortcuts {
        assert!(
            Shortcut::parse(shortcut).is_ok(),
            "node {node}: {shortcut} must be canonical"
        );
        assert!(
            !RESERVED.contains(&shortcut.as_str()),
            "node {node}: {shortcut} is reserved by macOS and would never be bound"
        );
    }
}

/// The Icons section shows every value of the registry's `Icon` enum on a Button, and one on a
/// Toggle.
#[test]
fn the_icons_section_shows_every_icon_value_in_content() {
    // Every value the registry defines, read from the generated tables, not restated.
    let registry: Vec<Icon> = (1..)
        .map_while(|value_id| Icon::try_from(EnumToken::new(ICON_ENUM_ID, value_id)).ok())
        .collect();
    let sampled: Vec<Icon> = ui::ICON_SAMPLES.iter().map(|(icon, _)| *icon).collect();
    assert_eq!(
        sampled, registry,
        "one sample per Icon value, in registry order"
    );
    assert_eq!(sampled.len(), 13);
    let names: BTreeSet<&str> = ui::ICON_SAMPLES.iter().map(|(_, name)| *name).collect();
    assert_eq!(names.len(), 13, "every sample is named apart");

    let app = app();
    app.session().with_store(|store| {
        let mut row = ids::ICON_BUTTONS.to_vec();
        row.push(ids::ICON_TOGGLE);
        assert_eq!(store.children_of(ids::ICON_ROW), Some(&row[..]));
        assert_eq!(store.parent_of(ids::ICON_ROW), Some(Some(ids::ICON_COLUMN)));
        assert!(Row::from_store(store, ids::ICON_ROW).is_some());

        for (node, (icon, name)) in ids::ICON_BUTTONS.into_iter().zip(ui::ICON_SAMPLES) {
            let button = Button::from_store(store, node).expect("a Button");
            assert_eq!(button.icon(store), Some(icon), "{name}");
            assert_eq!(button.label(store), Some(name), "the label names the icon");
        }
        let toggle = Toggle::from_store(store, ids::ICON_TOGGLE).expect("a Toggle");
        assert_eq!(toggle.icon(store), Some(ui::ICON_TOGGLE_ICON));
        assert_eq!(toggle.label(store), Some(ui::ICON_TOGGLE_LABEL));
        assert_eq!(toggle.value(store), Some(false));

        // The caption lists the names in the order the buttons stand.
        let caption = Text::get_text(store, ids::ICON_CAPTION).unwrap_or_default();
        let listed: Vec<&str> = ui::ICON_SAMPLES.iter().map(|(_, name)| *name).collect();
        assert!(
            caption.starts_with(&listed.join(" \u{b7} ")),
            "got {caption:?}"
        );
    });

    // A sample reports its activation, and the toggle commits its value, on the status line.
    let mut client = Client::new();
    let pause = client.activate(app.session(), ids::ICON_BUTTONS[0]);
    accept(&app, &pause);
    assert_eq!(
        shell_status(&app),
        "Icons \u{b7} pause activated \u{b7} event 1"
    );
    let closed = client.activate(app.session(), ids::ICON_BUTTONS[12]);
    accept(&app, &closed);
    assert_eq!(
        shell_status(&app),
        "Icons \u{b7} disclosure_closed activated \u{b7} event 2"
    );
    let on = client.value_changed(app.session(), ids::ICON_TOGGLE, true);
    accept(&app, &on);
    assert_eq!(
        app.session()
            .with_store(|store| Toggle::get_value(store, ids::ICON_TOGGLE)),
        Some(true)
    );
    assert_eq!(
        shell_status(&app),
        "Icons \u{b7} filter toggle \u{2192} on \u{b7} event 3"
    );
    // The toolbar's own Pause is a different node and was not touched.
    app.session()
        .with_store(|store| assert_eq!(shell_values(store).pause_icon, Some(Icon::Pause)));
}

/// Pause, from the toolbar or from the View menu, is one command over one state: it swaps the
/// toolbar button's title and icon and the menu command's title in place, in one transaction,
/// and disables Refresh while paused.
#[test]
fn activating_pause_swaps_label_and_icon_in_one_transaction() {
    let app = app();
    let mut client = Client::new();
    let nodes = structure(&app);
    let traced: BTreeSet<String> = trace_rows(app.session())
        .into_iter()
        .map(|row| row[0].clone())
        .collect();

    let pause = client.activate(app.session(), ids::TOOL_PAUSE);
    accept(&app, &pause);
    app.session().with_store(|store| {
        let button = Button::new(ids::TOOL_PAUSE);
        assert_eq!(button.label(store), Some("Resume"));
        assert_eq!(button.icon(store), Some(Icon::Resume));
        let command = Button::new(ids::MENU_VIEW_PAUSE);
        assert_eq!(command.label(store), Some("Resume Updates"));
        assert_eq!(
            command.shortcut(store),
            Some("primary+alt+p"),
            "the shortcut stays with the command whatever its title"
        );
        assert_eq!(shell_values(store).refresh_enabled, [false, false]);
    });
    assert_eq!(
        shell_status(&app),
        "Toolbar \u{b7} Pause activated \u{b7} updates paused \u{b7} event 1"
    );
    assert_eq!(structure(&app), nodes, "pausing is not structural");

    // The one transaction carried the title and the icon together, as plain property sets. Its
    // rows are the ones the inspector did not hold before the activation.
    let rows: Vec<Vec<String>> = trace_rows(app.session())
        .into_iter()
        .filter(|row| !traced.contains(&row[0]))
        .collect();
    let pause_node = format!("node {} ", ids::TOOL_PAUSE.get());
    let sets: Vec<&Vec<String>> = rows
        .iter()
        .filter(|row| {
            row[1] == "S\u{2192}C" && row[2] == "SET_PROPERTY" && row[3].starts_with(&pause_node)
        })
        .collect();
    assert_eq!(
        sets.len(),
        2,
        "the label and the icon of the toolbar button, got {rows:?}"
    );
    assert!(sets.iter().any(|row| row[3].contains("label")));
    assert!(sets.iter().any(|row| row[3].contains("icon")));
    assert!(
        !rows
            .iter()
            .any(|row| row[2] == "CREATE_NODE" || row[2] == "DELETE_NODE"),
        "an in-place swap creates and deletes nothing"
    );
    // One inbound ACTIVATE, then exactly: the button's title and icon, the menu command's
    // title, both Refresh items disabled, and the status line.
    assert_eq!(
        rows.iter()
            .map(|row| (row[1].as_str(), row[2].as_str()))
            .collect::<Vec<_>>(),
        [
            ("S\u{2192}C", "SET_PROPERTY"),
            ("S\u{2192}C", "SET_PROPERTY"),
            ("S\u{2192}C", "SET_PROPERTY"),
            ("S\u{2192}C", "SET_PROPERTY"),
            ("S\u{2192}C", "SET_PROPERTY"),
            ("S\u{2192}C", "SET_PROPERTY"),
            ("C\u{2192}S", "ACTIVATE"),
        ],
        "newest first, got {rows:?}"
    );

    // While paused, Refresh is disabled on the toolbar and in the menu: an activation is refused.
    for refresh in [ids::TOOL_REFRESH, ids::MENU_VIEW_REFRESH] {
        let revision = app.session().current_revision();
        let event = client.activate(app.session(), refresh);
        assert!(
            matches!(
                dispatch(app.session(), &event),
                EventOutcome::Rejected {
                    error: EventValidationError::NodeDisabled(_),
                    ..
                }
            ),
            "a disabled Refresh must refuse ACTIVATE"
        );
        assert_eq!(app.session().current_revision(), revision);
    }

    // The View menu's command resumes: same handler, same state.
    let resume = client.activate(app.session(), ids::MENU_VIEW_PAUSE);
    accept(&app, &resume);
    app.session()
        .with_store(|store| assert_eq!(shell_values(store), baseline_shell_values()));
    assert_eq!(
        shell_status(&app),
        "View menu \u{b7} Resume Updates activated \u{b7} updates resumed \u{b7} event 4"
    );

    // Refresh works again, from either place, and each activation is one status line.
    let tool = client.activate(app.session(), ids::TOOL_REFRESH);
    accept(&app, &tool);
    assert_eq!(
        shell_status(&app),
        "Toolbar \u{b7} Refresh activated \u{b7} event 5"
    );
    let menu = client.activate(app.session(), ids::MENU_VIEW_REFRESH);
    accept(&app, &menu);
    assert_eq!(
        shell_status(&app),
        "View menu \u{b7} Refresh Now activated \u{b7} event 6"
    );

    // And the menu command pauses as the toolbar button does.
    let pause = client.activate(app.session(), ids::MENU_VIEW_PAUSE);
    accept(&app, &pause);
    app.session().with_store(|store| {
        assert_eq!(Button::new(ids::TOOL_PAUSE).icon(store), Some(Icon::Resume));
        assert_eq!(Button::new(ids::TOOL_PAUSE).label(store), Some("Resume"));
    });
    assert_eq!(
        shell_status(&app),
        "View menu \u{b7} Pause Updates activated \u{b7} updates paused \u{b7} event 7"
    );
    assert_eq!(structure(&app), nodes);
}

/// The server enforces one-of-many among check items: choosing one checks it and unchecks the
/// rest in the same transaction, whatever value the client reported.
#[test]
fn one_of_many_check_items_are_enforced_by_the_server() {
    let app = app();
    let mut client = Client::new();
    let nodes = structure(&app);
    let mode = |app: &GalleryApp| {
        app.session()
            .with_store(|store| shell_values(store).menu_mode)
    };
    let interval = |app: &GalleryApp| {
        app.session()
            .with_store(|store| shell_values(store).interval)
    };

    assert_eq!(mode(&app), [Some(true), Some(false)]);
    let history = client.value_changed(app.session(), ids::MENU_VIEW_HISTORY, true);
    accept(&app, &history);
    assert_eq!(mode(&app), [Some(false), Some(true)]);
    assert_eq!(
        shell_status(&app),
        "View menu \u{b7} Mode \u{2192} History \u{b7} event 1"
    );

    // Choosing the item that is already checked reports `false`; the group keeps it checked.
    let again = client.value_changed(app.session(), ids::MENU_VIEW_HISTORY, false);
    accept(&app, &again);
    assert_eq!(
        mode(&app),
        [Some(false), Some(true)],
        "a one-of-many group never ends up with nothing checked"
    );
    let live = client.value_changed(app.session(), ids::MENU_VIEW_LIVE, true);
    accept(&app, &live);
    assert_eq!(mode(&app), [Some(true), Some(false)]);
    assert_eq!(
        shell_status(&app),
        "View menu \u{b7} Mode \u{2192} Live \u{b7} event 3"
    );

    // The submenu's three intervals are one group too.
    assert_eq!(interval(&app), [Some(false), Some(true), Some(false)]);
    for (index, title) in [(2, "5 seconds"), (0, "1 second"), (0, "1 second")] {
        let event = client.value_changed(app.session(), ids::MENU_INTERVAL_ITEMS[index], true);
        accept(&app, &event);
        let checked = interval(&app);
        for (position, value) in checked.iter().enumerate() {
            assert_eq!(*value, Some(position == index), "interval item {position}");
        }
        assert_eq!(
            shell_status(&app),
            format!(
                "View menu \u{b7} Update Interval \u{2192} {title} \u{b7} event {}",
                client.seq
            )
        );
    }
    // The mode group was not disturbed by the interval group.
    assert_eq!(mode(&app), [Some(true), Some(false)]);

    // A value that is not a bool is rejected and commits nothing.
    let revision = app.session().current_revision();
    let malformed = client.value_changed(app.session(), ids::MENU_VIEW_HISTORY, "checked");
    assert!(matches!(
        dispatch(app.session(), &malformed),
        EventOutcome::Rejected {
            error: EventValidationError::PolicyRejected(_),
            ..
        }
    ));
    assert_eq!(app.session().current_revision(), revision);
    assert_eq!(mode(&app), [Some(true), Some(false)]);
    assert_eq!(structure(&app), nodes, "a check mark changes in place");
}

/// The toolbar and the View menu show one state: a change made in either is committed to both
/// in the same transaction.
#[test]
fn the_toolbar_and_the_view_menu_stay_in_step() {
    let app = app();
    let mut client = Client::new();
    let nodes = structure(&app);
    let values = |app: &GalleryApp| app.session().with_store(shell_values);

    // Mode: the toolbar's ChoiceGroup drives the menu's check items...
    let history = client.selection(app.session(), ids::TOOL_MODE, ItemId::new(2));
    accept(&app, &history);
    assert_eq!(values(&app).mode, Some(ItemId::new(2)));
    assert_eq!(values(&app).menu_mode, [Some(false), Some(true)]);
    assert_eq!(
        shell_status(&app),
        "Toolbar \u{b7} Mode \u{2192} History \u{b7} event 1"
    );
    // ...and a menu check item drives the ChoiceGroup.
    let live = client.value_changed(app.session(), ids::MENU_VIEW_LIVE, true);
    accept(&app, &live);
    assert_eq!(values(&app).mode, Some(ItemId::new(1)));
    assert_eq!(values(&app).menu_mode, [Some(true), Some(false)]);

    // Panes: a toolbar Toggle and its menu check item hold one value.
    let hide = client.value_changed(app.session(), ids::TOOL_GRAPHS, false);
    accept(&app, &hide);
    assert_eq!(values(&app).graphs, [Some(false), Some(false)]);
    assert_eq!(
        shell_status(&app),
        "Toolbar \u{b7} Graphs \u{2192} hidden \u{b7} event 3"
    );
    let show = client.value_changed(app.session(), ids::MENU_VIEW_GRAPHS, true);
    accept(&app, &show);
    assert_eq!(values(&app).graphs, [Some(true), Some(true)]);
    assert_eq!(
        shell_status(&app),
        "View menu \u{b7} Graphs \u{2192} shown \u{b7} event 4"
    );
    let inspector = client.value_changed(app.session(), ids::MENU_VIEW_INSPECTOR, true);
    accept(&app, &inspector);
    assert_eq!(values(&app).inspector, [Some(true), Some(true)]);
    assert_eq!(
        values(&app).graphs,
        [Some(true), Some(true)],
        "the panes are independent of each other"
    );
    let inspector = client.value_changed(app.session(), ids::TOOL_INSPECTOR, false);
    accept(&app, &inspector);
    assert_eq!(values(&app).inspector, [Some(false), Some(false)]);
    assert_eq!(
        shell_status(&app),
        "Toolbar \u{b7} Inspector \u{2192} hidden \u{b7} event 6"
    );

    // The Select commits the reported selection.
    let busy = client.selection(app.session(), ids::TOOL_VIEW, ItemId::new(2));
    accept(&app, &busy);
    assert_eq!(values(&app).view, Some(ItemId::new(2)));
    assert_eq!(
        shell_status(&app),
        "Toolbar \u{b7} Saved view \u{2192} Busy processes \u{b7} event 7"
    );

    // A choice the control does not offer is refused on the status line and nothing moves.
    let before = values(&app);
    let stale = client.selection(app.session(), ids::TOOL_MODE, ItemId::new(5_000));
    accept(&app, &stale);
    assert_eq!(values(&app), before);
    assert_eq!(
        shell_status(&app),
        "Toolbar \u{b7} Mode choice refused \u{b7} item 5000 is not one of its choices \u{b7} event 8"
    );
    // A report with no item id is malformed for a choice control.
    let revision = app.session().current_revision();
    let cleared = client.selection_cleared(app.session(), ids::TOOL_VIEW);
    assert!(matches!(
        dispatch(app.session(), &cleared),
        EventOutcome::Rejected {
            error: EventValidationError::PolicyRejected(_),
            ..
        }
    ));
    assert_eq!(app.session().current_revision(), revision);

    // The content section's own Mode and Saved view controls are separate nodes, untouched.
    app.session().with_store(|store| {
        assert_eq!(
            ChoiceGroup::new(ids::CHOICE_MODE).selected(store),
            Some(ui::BASELINE_MODE)
        );
        assert_eq!(
            Select::new(ids::SELECT_VIEW).selected(store),
            Some(ui::BASELINE_VIEW)
        );
    });
    assert_eq!(choice_status(&app), ui::BASELINE_CHOICE_STATUS);
    assert_eq!(structure(&app), nodes, "every change was made in place");
}

/// The toolbar's search field is an authoritative editor: the accepted text becomes its value
/// and the status line names it.
#[test]
fn the_toolbar_filter_commits_its_text_and_reports_it() {
    let app = app();
    let mut client = Client::new();
    let filter = |app: &GalleryApp| {
        app.session()
            .with_store(|store| TextInput::get_value(store, ids::TOOL_FILTER).map(str::to_string))
    };

    let edit = client.text_edit(app.session(), ids::TOOL_FILTER, "sshd", 1);
    assert!(matches!(
        dispatch(app.session(), &edit),
        EventOutcome::Processed { .. }
    ));
    assert_eq!(filter(&app).as_deref(), Some("sshd"));
    assert_eq!(
        shell_status(&app),
        "Toolbar \u{b7} Filter \u{2192} \u{201c}sshd\u{201d} \u{b7} event 1"
    );

    let clear = client.text_edit(app.session(), ids::TOOL_FILTER, "", 2);
    assert!(matches!(
        dispatch(app.session(), &clear),
        EventOutcome::Processed { .. }
    ));
    assert_eq!(filter(&app).as_deref(), Some(""));
    assert_eq!(
        shell_status(&app),
        "Toolbar \u{b7} Filter \u{2192} cleared \u{b7} event 2"
    );
    // It stays a search field: the toolbar admits a TextInput in no other role.
    app.session().with_store(|store| {
        assert_eq!(
            TextInput::get_role(store, ids::TOOL_FILTER),
            Some(InputRole::Search)
        );
    });
}

/// A row command names its place, itself and the table row it acts on; the Process menu's Tag
/// Selected is enabled exactly while the collections Table has a selected row.
#[test]
fn row_commands_report_one_status_line_and_tag_selected_follows_the_table_selection() {
    let app = app();
    let mut client = Client::new();
    let nodes = structure(&app);
    let tag_enabled = |app: &GalleryApp| {
        app.session()
            .with_store(|store| Button::new(ids::MENU_PROCESS_TAG).enabled(store))
    };

    // Nothing selected: the context menu's commands say so, and Tag Selected refuses ACTIVATE.
    let tag = client.activate(app.session(), ids::CONTEXT_TAG);
    accept(&app, &tag);
    assert_eq!(
        shell_status(&app),
        "Context menu \u{b7} Tag activated \u{b7} no table row selected \u{b7} event 1"
    );
    assert_eq!(tag_enabled(&app), Some(false));
    let revision = app.session().current_revision();
    let refused = client.activate(app.session(), ids::MENU_PROCESS_TAG);
    assert!(matches!(
        dispatch(app.session(), &refused),
        EventOutcome::Rejected {
            error: EventValidationError::NodeDisabled(_),
            ..
        }
    ));
    assert_eq!(app.session().current_revision(), revision);

    // A List selection is not a table row.
    let list = client.selection(app.session(), ids::LIST, ids::LIST_ITEMS[0]);
    accept(&app, &list);
    assert_eq!(tag_enabled(&app), Some(false));
    // A row the server does not hold enables nothing either.
    let unknown = client.selection(app.session(), ids::TABLE, ItemId::new(9_999));
    accept(&app, &unknown);
    assert_eq!(tag_enabled(&app), Some(false));

    // Selecting a table row enables the command in the same transaction.
    let row = client.selection(app.session(), ids::TABLE, ids::TABLE_ITEMS[1]);
    accept(&app, &row);
    assert_eq!(tag_enabled(&app), Some(true));
    let item = ids::TABLE_ITEMS[1].get();

    for (node, status) in [
        (
            ids::MENU_PROCESS_TAG,
            format!("Process menu \u{b7} Tag Selected activated \u{b7} table item {item}"),
        ),
        (
            ids::MENU_PROCESS_TERMINATE,
            format!("Process menu \u{b7} Terminate\u{2026} activated \u{b7} table item {item}"),
        ),
        (
            ids::CONTEXT_TAG,
            format!("Context menu \u{b7} Tag activated \u{b7} table item {item}"),
        ),
        (
            ids::CONTEXT_INFO,
            format!("Context menu \u{b7} Show Info activated \u{b7} table item {item}"),
        ),
        (
            ids::CONTEXT_TERMINATE,
            format!("Context menu \u{b7} Terminate\u{2026} activated \u{b7} table item {item}"),
        ),
        (
            ids::TOOL_TAG,
            format!("Toolbar \u{b7} Tag activated \u{b7} table item {item}"),
        ),
        (
            ids::TOOL_TERMINATE,
            format!("Toolbar \u{b7} Terminate\u{2026} activated \u{b7} table item {item}"),
        ),
    ] {
        let event = client.activate(app.session(), node);
        accept(&app, &event);
        assert_eq!(
            shell_status(&app),
            format!("{status} \u{b7} event {}", client.seq)
        );
    }
    // The inbound activation is visible in the protocol inspector.
    let rows = trace_rows(app.session());
    assert!(
        rows.iter().any(|row| row[1] == "C\u{2192}S"
            && row[2] == "ACTIVATE"
            && row[3].ends_with("terminate command")),
        "a context-menu activation must be traced, got {rows:?}"
    );

    // Another row keeps it enabled without writing it again; clearing disables it.
    let other = client.selection(app.session(), ids::TABLE, ids::TABLE_ITEMS[2]);
    accept(&app, &other);
    assert_eq!(tag_enabled(&app), Some(true));
    let cleared = client.selection_cleared(app.session(), ids::TABLE);
    accept(&app, &cleared);
    assert_eq!(tag_enabled(&app), Some(false));
    assert_eq!(structure(&app), nodes, "commands change nothing structural");
}

// =============================================================================
// Scenes (§12.1, §13, §23)
// =============================================================================

#[test]
fn each_scene_exercises_its_intended_operation_kinds() {
    let expectations: [(Scene, &[&str]); 6] = [
        (Scene::Content, &["SET_PROPERTY"]),
        (Scene::State, &["SET_PROPERTY"]),
        (Scene::ImageOffline, &["CLEAR_PROPERTY", "SET_PROPERTY"]),
        (
            Scene::Models,
            &["MODEL_INSERT", "MODEL_UPDATE", "MODEL_DELETE"],
        ),
        (
            Scene::Structure,
            &["CREATE_NODE", "MOVE_NODE", "REORDER_CHILDREN"],
        ),
        (Scene::Layout, &["SET_PROPERTY"]),
    ];

    for (scene, required) in expectations {
        let app = app();
        let committed = app.goto_scene(scene).expect("scene applies");
        let observed = kinds(&content_operations(&committed));
        for kind in required {
            assert!(
                observed.contains(kind),
                "{scene:?} must emit {kind}, observed {observed:?}"
            );
        }
        assert_eq!(app.scene(), scene);
    }
}

#[test]
fn image_scene_clears_and_restores_the_cached_resource() {
    let app = app();
    let hash = app.image().expect("image published");

    app.goto_scene(Scene::ImageOffline).expect("scene applies");
    let node = app.session().get_node(ids::HERO_IMAGE).expect("image node");
    assert_eq!(Image::resource_of(&node), None);
    let placeholder = app
        .session()
        .get_node(ids::HERO_IMAGE_PLACEHOLDER)
        .expect("placeholder node");
    assert_eq!(
        Text::visibility_of(&placeholder),
        Some(Visibility::Visible),
        "the placeholder must become visible when the resource is cleared"
    );

    app.goto_scene(Scene::Models).expect("scene applies");
    let node = app.session().get_node(ids::HERO_IMAGE).expect("image node");
    assert_eq!(
        Image::resource_of(&node),
        Some(hash),
        "restoring must re-reference the same hash, not publish new bytes"
    );
    assert!(
        app.session().lookup_resource(&hash).is_some(),
        "the resource stays retained across the clear, so no re-transfer is needed"
    );
}

#[test]
fn model_scene_mutates_and_restores_both_collections() {
    let app = app();

    app.goto_scene(Scene::Models).expect("scene applies");
    let (list_ids, table_ids) = app.session().with_store(|store| {
        let list = store.get_model(ids::LIST_MODEL).expect("list model");
        let table = store.get_model(ids::TABLE_MODEL).expect("table model");
        let collect = |model: &srui_semantic_tree::Model| -> Vec<u64> {
            (0..model.item_count())
                .map(|index| model.get_item_by_index(index).expect("item").item_id.get())
                .collect()
        };
        (collect(list), collect(table))
    });

    assert_eq!(
        list_ids,
        vec![1, 90, 91, 2, 3, 5],
        "insert at 1, delete id 4"
    );
    assert_eq!(table_ids, vec![101, 102, 103, 190], "append, delete id 104");

    app.reset().expect("reset applies");
    let (list_ids, table_ids) = app.session().with_store(|store| {
        let list = store.get_model(ids::LIST_MODEL).expect("list model");
        let table = store.get_model(ids::TABLE_MODEL).expect("table model");
        let collect = |model: &srui_semantic_tree::Model| -> Vec<u64> {
            (0..model.item_count())
                .map(|index| model.get_item_by_index(index).expect("item").item_id.get())
                .collect()
        };
        (collect(list), collect(table))
    });
    assert_eq!(list_ids, vec![1, 2, 3, 4, 5]);
    assert_eq!(table_ids, vec![101, 102, 103, 104]);
}

#[test]
fn structure_scene_creates_moves_and_deletes_one_transient_node() {
    let app = app();

    app.goto_scene(Scene::Structure).expect("scene applies");
    let created = app.with_state(|state| state.scenes.transient().to_vec());
    assert_eq!(created.len(), 1, "the structure scene creates one node");
    let badge = app
        .session()
        .get_node(created[0])
        .expect("transient badge exists while the scene is applied");
    assert_eq!(
        badge.parent_id,
        Some(ids::CTRL_COLUMN),
        "MOVE_NODE reparents"
    );

    let row = app
        .session()
        .get_node(ids::CTRL_BUTTON_ROW)
        .expect("button row");
    let reversed: Vec<NodeId> = ids::CTRL_BUTTON_ORDER.iter().rev().copied().collect();
    assert_eq!(row.ordered_children, reversed, "REORDER_CHILDREN applied");

    app.reset().expect("reset applies");
    assert!(
        !app.session().contains_node(created[0]),
        "the transient node must be deleted on revert"
    );
    assert!(app.with_state(|state| state.scenes.transient().is_empty()));
    let row = app
        .session()
        .get_node(ids::CTRL_BUTTON_ROW)
        .expect("button row");
    assert_eq!(row.ordered_children, ids::CTRL_BUTTON_ORDER.to_vec());
}

#[test]
fn transient_node_ids_are_never_reused() {
    let app = app();
    let mut seen: BTreeSet<u64> = BTreeSet::new();

    for _ in 0..3 {
        app.goto_scene(Scene::Structure).expect("scene applies");
        let created = app.with_state(|state| state.scenes.transient().to_vec());
        for node in created {
            assert!(
                seen.insert(node.get()),
                "DELETE_NODE retires an id permanently: {} must not be reused",
                node.get()
            );
            assert!(node.get() >= ids::TRANSIENT_ID_BASE);
        }
        app.reset().expect("reset applies");
    }
    assert_eq!(seen.len(), 3);
}

#[test]
fn a_full_scene_cycle_and_reset_restore_the_baseline() {
    let app = app();
    let baseline = fingerprint(app.session());
    let baseline_nodes: BTreeSet<u64> = all_nodes(app.session())
        .iter()
        .map(|node| node.id.get())
        .collect();

    for _ in 0..SCENES.len() {
        app.next_scene().expect("scene advances");
    }
    assert_eq!(
        app.scene(),
        Scene::Baseline,
        "a full cycle returns to the baseline scene"
    );
    assert_same_graph(
        &fingerprint(app.session()),
        &baseline,
        "cycling through every scene must restore the baseline graph",
    );

    // Exercise every control value and gallery-owned selection before resetting from an
    // arbitrary mid-tour scene. Reset must restore state changed by events as well as scenes.
    let mut client = Client::new();
    for (node, value) in [
        (ids::TOGGLE_CHECKBOX, false),
        (ids::TOGGLE_SWITCH, true),
        (ids::TOGGLE_AUTOMATIC, true),
        (ids::TOGGLE_AUTOPLAY, true),
    ] {
        let event = client.value_changed(app.session(), node, value);
        dispatch(app.session(), &event);
    }
    for (node, value) in [
        (ids::INPUT_PLAIN, "changed plain"),
        (ids::INPUT_SEARCH, "changed search"),
        (ids::INPUT_SECURE, "changed secret"),
        (ids::INPUT_COMMAND, "changed command"),
        (ids::INPUT_INVALID, "changed validated"),
        (ids::TEXT_AREA, "changed\nnotes"),
    ] {
        let edit = client.text_edit(app.session(), node, value, 1);
        dispatch(app.session(), &edit);
    }
    let button = client.activate(app.session(), ids::BTN_DESTRUCTIVE);
    dispatch(app.session(), &button);
    let selection = client.selection(app.session(), ids::LIST, ids::LIST_ITEMS[1]);
    dispatch(app.session(), &selection);
    // Every choice, the Tabs page, the dialog and its editor leave their baseline too.
    for (node, item) in [
        (ids::CHOICE_MODE, 2),
        (ids::CHOICE_REFRESH, 5_000),
        (ids::SELECT_VIEW, 3),
        (ids::TABS, ids::TABS_PAGE_NETWORK.get()),
    ] {
        let event = client.selection(app.session(), node, ItemId::new(item));
        dispatch(app.session(), &event);
    }
    let open = client.activate(app.session(), ids::BTN_OPEN_DIALOG);
    dispatch(app.session(), &open);
    let rename = client.text_edit(app.session(), ids::DIALOG_INPUT, "changed view", 1);
    dispatch(app.session(), &rename);
    // The window shell and the icon toggle leave their baseline as well: paused, History, the
    // other panes, another interval and saved view, a filter, and Tag Selected enabled.
    let pause = client.activate(app.session(), ids::TOOL_PAUSE);
    dispatch(app.session(), &pause);
    for (node, value) in [
        (ids::MENU_VIEW_HISTORY, true),
        (ids::TOOL_GRAPHS, false),
        (ids::MENU_VIEW_INSPECTOR, true),
        (ids::MENU_INTERVAL_ITEMS[2], true),
        (ids::ICON_TOGGLE, true),
    ] {
        let event = client.value_changed(app.session(), node, value);
        dispatch(app.session(), &event);
    }
    let view = client.selection(app.session(), ids::TOOL_VIEW, ItemId::new(2));
    dispatch(app.session(), &view);
    let filter = client.text_edit(app.session(), ids::TOOL_FILTER, "changed filter", 1);
    dispatch(app.session(), &filter);
    let row = client.selection(app.session(), ids::TABLE, ids::TABLE_ITEMS[1]);
    dispatch(app.session(), &row);
    app.session().with_store(|store| {
        assert_eq!(Button::new(ids::TOOL_PAUSE).icon(store), Some(Icon::Resume));
        assert_eq!(
            ChoiceGroup::new(ids::TOOL_MODE).selected(store),
            Some(ItemId::new(2))
        );
        assert_eq!(
            Select::new(ids::TOOL_VIEW).selected(store),
            Some(ItemId::new(2))
        );
        assert_eq!(
            TextInput::get_value(store, ids::TOOL_FILTER),
            Some("changed filter")
        );
        assert!(Button::new(ids::MENU_PROCESS_TAG).is_enabled(store));
        assert_ne!(shell_values(store), baseline_shell_values());
    });
    app.session().with_store(|store| {
        assert!(Dialog::new(ids::DIALOG).is_presented(store));
        assert_eq!(
            Tabs::new(ids::TABS).selected_page(store),
            Some(ids::TABS_PAGE_NETWORK)
        );
    });
    assert!(
        app.autoplay(),
        "the precondition must leave autoplay enabled"
    );

    app.goto_scene(Scene::Structure).expect("scene applies");
    app.reset().expect("reset applies");
    assert_same_graph(
        &fingerprint(app.session()),
        &baseline,
        "reset after control events and a scene must restore the baseline graph",
    );
    assert!(!app.autoplay(), "reset must stop autoplay");
    for (node, value) in [
        (ids::INPUT_PLAIN, ui::BASELINE_INPUT_PLAIN),
        (ids::INPUT_SEARCH, ui::BASELINE_INPUT_SEARCH),
        (ids::INPUT_SECURE, ui::BASELINE_INPUT_SECURE),
        (ids::INPUT_COMMAND, ui::BASELINE_INPUT_COMMAND),
        (ids::INPUT_INVALID, ui::BASELINE_INPUT_INVALID),
        (ids::TEXT_AREA, ui::BASELINE_TEXT_AREA),
        (ids::DIALOG_INPUT, ui::BASELINE_DIALOG_INPUT),
        (ids::TOOL_FILTER, ui::BASELINE_TOOL_FILTER),
    ] {
        let actual = app.session().get_node(node).and_then(|node| {
            node.get_property(VALUE)
                .and_then(Value::as_string)
                .map(str::to_string)
        });
        assert_eq!(
            actual.as_deref(),
            Some(value),
            "reset must restore authoritative editor value for node {}",
            node.get()
        );
    }
    assert_eq!(
        app.with_state(|state| (state.list_selection, state.table_selection)),
        (None, None),
        "reset must clear gallery-owned selection state"
    );
    app.session().with_store(|store| {
        assert_eq!(
            shell_values(store),
            baseline_shell_values(),
            "reset must restore the toolbar, the menus and the icon toggle"
        );
        assert!(!Button::new(ids::MENU_PROCESS_TAG).is_enabled(store));
    });
    assert_eq!(shell_status(&app), ui::BASELINE_SHELL_STATUS);

    let after: BTreeSet<u64> = all_nodes(app.session())
        .iter()
        .map(|node| node.id.get())
        .collect();
    assert_eq!(
        after, baseline_nodes,
        "reset is a revert, not a rebuild: node identity survives"
    );
}

#[test]
fn concurrent_relative_scene_actions_each_advance_the_tour() {
    const ACTIONS: usize = 16;

    let app = app();
    let barrier = Arc::new(Barrier::new(ACTIONS.saturating_add(1)));
    let mut handles = Vec::new();
    for _ in 0..ACTIONS {
        let app = app.clone();
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            app.next_scene()
        }));
    }
    barrier.wait();

    for handle in handles {
        handle
            .join()
            .expect("scene action thread does not panic")
            .expect("scene action commits");
    }

    assert_eq!(
        app.scene(),
        Scene::from_index(ACTIONS),
        "each accepted relative action must derive its target from serialized gallery state"
    );
}

#[test]
fn connection_telemetry_refreshes_after_attach_and_detach() {
    let app = app();
    let attachment = app.session().attach().expect("session accepts attachment");

    app.refresh_connection_telemetry()
        .expect("attach telemetry commits");
    assert_eq!(
        text_of(app.session(), ids::CONN_CLIENTS),
        "Attached clients: 1"
    );

    drop(attachment);
    app.refresh_connection_telemetry()
        .expect("detach telemetry commits");
    assert_eq!(
        text_of(app.session(), ids::CONN_CLIENTS),
        "Attached clients: 0"
    );
}

#[test]
fn failed_structure_commit_rolls_back_graph_and_all_gallery_state() {
    let app = app();
    let baseline = fingerprint(app.session());
    let revision_before = app.session().current_revision();
    let state_before = app.with_state(|state| {
        (
            state.scene,
            state.autoplay,
            state.scenes.transient().to_vec(),
            state.trace.len(),
            state.trace.next_seq(),
            state.metrics.transactions(),
            state.metrics.events(),
            state.metrics.bytes(),
        )
    });

    let failed = app.mutate("failing structure probe", |ui, state| {
        Scene::Structure.apply(ui, &mut state.scenes)?;
        state.scene = Scene::Structure;
        state.metrics.observe_event(Duration::from_micros(123), 7);
        ui.delete(ids::CONN_LAG)?;
        Ok(())
    });

    assert!(
        failed.is_err(),
        "the deleted telemetry node must reject render"
    );
    assert_eq!(
        app.session().current_revision(),
        revision_before,
        "a rejected transaction must not advance semantic state"
    );
    assert_same_graph(
        &fingerprint(app.session()),
        &baseline,
        "a rejected structure scene must leave the semantic graph unchanged",
    );
    assert_eq!(
        app.with_state(|state| {
            (
                state.scene,
                state.autoplay,
                state.scenes.transient().to_vec(),
                state.trace.len(),
                state.trace.next_seq(),
                state.metrics.transactions(),
                state.metrics.events(),
                state.metrics.bytes(),
            )
        }),
        state_before,
        "scene bookkeeping, trace allocators, metrics, and caches publish atomically"
    );

    app.goto_scene(Scene::Structure)
        .expect("a valid structure transition still succeeds after rollback");
    let created = app.with_state(|state| state.scenes.transient().to_vec());
    assert_eq!(created.len(), 1);
    assert_eq!(
        created[0].get(),
        ids::TRANSIENT_ID_BASE,
        "the failed allocation must not consume a transient id"
    );
    app.reset().expect("the successful structure scene reverts");
    assert_same_graph(
        &fingerprint(app.session()),
        &baseline,
        "a failed structure attempt must not wedge later transitions",
    );
}

#[test]
fn panicking_transaction_does_not_publish_gallery_state() {
    let app = app();
    let revision_before = app.session().current_revision();
    let failed = app.mutate("panic rollback probe", |_, state| {
        state.scene = Scene::Structure;
        state.autoplay = true;
        panic!("intentional gallery rollback probe");
    });

    assert!(
        failed.is_err(),
        "Session must convert the panic into an error"
    );
    assert_eq!(app.session().current_revision(), revision_before);
    assert_eq!(app.scene(), Scene::Baseline);
    assert!(!app.autoplay());
}

#[test]
fn reaching_a_scene_by_any_route_produces_the_same_graph() {
    let direct = app();
    direct.goto_scene(Scene::Layout).expect("scene applies");
    let expected = fingerprint(direct.session());

    let wandering = app();
    for scene in [
        Scene::Models,
        Scene::Structure,
        Scene::ImageOffline,
        Scene::Content,
        Scene::Layout,
    ] {
        wandering.goto_scene(scene).expect("scene applies");
    }

    assert_same_graph(
        &fingerprint(wandering.session()),
        &expected,
        "revert-then-apply must make the tour path-independent",
    );
}

// =============================================================================
// Protocol inspector
// =============================================================================

#[test]
fn inspector_status_tracks_each_trigger_and_its_committing_revision() {
    let app = app();
    assert!(
        text_of(app.session(), ids::INSPECT_LAST_EVENT)
            .contains("TRANSACTION · initial gallery graph"),
        "startup must replace the inspector placeholder with its actual trigger"
    );
    assert_eq!(
        text_of(app.session(), ids::INSPECT_REVISION),
        format!("Revision: {}", app.session().current_revision())
    );

    let mut client = Client::new();
    let event = client.value_changed(app.session(), ids::TOGGLE_SWITCH, true);
    dispatch(app.session(), &event);
    let last_event = text_of(app.session(), ids::INSPECT_LAST_EVENT);
    assert!(
        last_event.contains("VALUE_CHANGED")
            && last_event.contains(&format!("node {}", ids::TOGGLE_SWITCH.get()))
            && last_event.contains("seq 1"),
        "the inspector must identify the current client event, got {last_event:?}"
    );
    assert_eq!(
        text_of(app.session(), ids::INSPECT_REVISION),
        format!("Revision: {}", app.session().current_revision())
    );

    app.goto_scene(Scene::Content).expect("scene applies");
    assert!(
        text_of(app.session(), ids::INSPECT_LAST_EVENT).contains("TRANSACTION · scene"),
        "a programmatic scene change must replace the current trigger"
    );
    assert_eq!(
        text_of(app.session(), ids::INSPECT_REVISION),
        format!("Revision: {}", app.session().current_revision())
    );

    app.reset().expect("reset applies");
    assert!(
        text_of(app.session(), ids::INSPECT_LAST_EVENT).contains("TRANSACTION · reset to baseline"),
        "reset must publish its own trigger"
    );
    assert_eq!(
        text_of(app.session(), ids::INSPECT_REVISION),
        format!("Revision: {}", app.session().current_revision())
    );
}

#[test]
fn inspector_records_both_directions_and_stays_bounded() {
    let app = app();
    let mut client = Client::new();

    let event = client.activate(app.session(), ids::BTN_NORMAL);
    dispatch(app.session(), &event);

    let rows = trace_rows(app.session());
    assert!(
        !rows.is_empty(),
        "the inspector records the bootstrap graph"
    );
    assert!(
        rows.iter()
            .any(|row| row[1] == "C\u{2192}S" && row[2] == "ACTIVATE"),
        "an inbound ACTIVATE must be recorded, got {rows:?}"
    );
    assert!(
        rows.iter()
            .any(|row| row[1] == "S\u{2192}C" && row[2] == "SET_PROPERTY"),
        "the outbound operations it produced must be recorded"
    );

    // The row describing a change is committed with the change, never after it.
    let committed = app.next_scene().expect("scene advances");
    assert!(
        committed
            .iter()
            .any(|op| matches!(op, Operation::ModelInsert { id, .. } if *id == ids::TRACE_MODEL)),
        "inspector rows are inserted inside the transaction they describe"
    );

    for _ in 0..40 {
        app.next_scene().expect("scene advances");
    }
    assert_eq!(
        trace_rows(app.session()).len(),
        srui_example_ui_gallery::MAX_TRACE_ROWS,
        "the inspector model is bounded"
    );
}

#[test]
fn inspector_does_not_describe_its_own_bookkeeping() {
    let app = app();
    let committed = app.next_scene().expect("scene advances");
    let described: Vec<Vec<String>> = trace_rows(app.session());

    // No row may describe a MODEL_INSERT into the inspector model itself, which is what a
    // self-referential log would produce.
    let trace_model = format!("model {} ", ids::TRACE_MODEL.get());
    assert!(
        !described
            .iter()
            .any(|row| row[2] == "MODEL_INSERT" && row[3].starts_with(&trace_model)),
        "the inspector must not log its own rows"
    );
    assert!(
        committed
            .iter()
            .any(|op| matches!(op, Operation::ModelInsert { id, .. } if *id == ids::TRACE_MODEL)),
        "\u{2026} even though those operations are really committed"
    );
}

// =============================================================================
// Connection statistics
// =============================================================================

#[test]
fn connection_statistics_are_published_as_semantic_state() {
    let app = app();
    let mut client = Client::new();
    let event = client.activate(app.session(), ids::BTN_PRIMARY);
    dispatch(app.session(), &event);

    let throughput = text_of(app.session(), ids::CONN_THROUGHPUT);
    assert!(
        throughput.contains("txn") && throughput.contains("B framed"),
        "throughput must report real framed byte counts, got {throughput:?}"
    );

    let resource = text_of(app.session(), ids::CONN_RESOURCE);
    let expected_chunks = srui_example_ui_gallery::GALLERY_IMAGE
        .len()
        .div_ceil(srui_example_ui_gallery::stats::CHUNK_PAYLOAD_SIZE);
    assert!(
        resource.contains(&format!("{expected_chunks} chunks")),
        "resource line must report the exact chunk count, got {resource:?}"
    );

    let latency = text_of(app.session(), ids::CONN_LATENCY);
    assert!(
        latency.contains("p50") && latency.contains("µs"),
        "server-side latency percentiles must be published, got {latency:?}"
    );

    let revision = app.session().current_revision();
    assert_eq!(
        text_of(app.session(), ids::CONN_REVISION),
        format!("Revision: {revision} (journal head {revision})"),
        "the statistics carried by a transaction must name its committed revision"
    );

    let observed = app.with_state(|state| {
        (
            state.metrics.transactions(),
            state.metrics.bytes(),
            state.metrics.buckets(),
        )
    });
    assert!(observed.0 >= 2, "bootstrap plus the event transaction");
    assert!(observed.1 > 0, "framed bytes are measured, not guessed");
    assert_eq!(
        observed.2.iter().sum::<u64>(),
        observed.0,
        "every measured transaction lands in exactly one size bucket"
    );
    assert_eq!(observed.2.len(), SIZE_BUCKETS.len());
}

#[test]
fn concurrent_commits_capture_facts_after_gallery_state_serialization() {
    let app = app();
    let barrier = Arc::new(Barrier::new(3));

    let handles = app.with_state(|_| {
        let mut handles = Vec::new();
        for _ in 0..2 {
            let app = app.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                app.mutate("concurrent facts probe", |_, _| Ok(()))
            }));
        }

        barrier.wait();
        // Both workers have entered commit while this thread owns the state lock. With the old
        // facts-before-state ordering, both captured the same stale revision before blocking.
        std::thread::sleep(Duration::from_millis(100));
        handles
    });

    for handle in handles {
        handle
            .join()
            .expect("concurrent commit thread does not panic")
            .expect("concurrent commit succeeds");
    }

    let revision = app.session().current_revision();
    assert_eq!(
        text_of(app.session(), ids::CONN_REVISION),
        format!("Revision: {revision} (journal head {revision})"),
        "the last serialized commit must render facts for its own revision"
    );
    assert_eq!(
        text_of(app.session(), ids::INSPECT_REVISION),
        format!("Revision: {revision}")
    );
}

#[test]
fn telemetry_nodes_are_excluded_from_the_baseline_fingerprint() {
    let app = app();
    let baseline = fingerprint(app.session());

    // Committing a transaction that only moves telemetry forward must not change the fingerprint.
    app.mutate("no-op probe", |_, _| Ok(())).expect("commits");

    assert_same_graph(
        &fingerprint(app.session()),
        &baseline,
        "telemetry-only transactions leave the gallery graph untouched",
    );
    assert!(
        app.session().current_revision() > 1,
        "the probe really did commit"
    );
}

// =============================================================================
// Scene metadata
// =============================================================================

#[test]
fn scene_metadata_is_unique_and_ordered() {
    let mut names: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, scene) in SCENES.iter().enumerate() {
        assert_eq!(scene.index(), index, "SCENES order defines Scene::index");
        assert_eq!(Scene::from_index(index), *scene);
        *names.entry(scene.name()).or_default() += 1;
        assert!(scene.label().contains(scene.name()));
    }
    assert_eq!(names.len(), SCENES.len(), "scene names are unique");
    assert_eq!(SCENES[0], Scene::Baseline);
    assert_eq!(Scene::Baseline.previous(), SCENES[SCENES.len() - 1]);
    assert_eq!(SCENES[SCENES.len() - 1].next(), Scene::Baseline);
}
