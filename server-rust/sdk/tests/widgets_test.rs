//! Comprehensive conformance tests for the SRUI typed widget layer (§7.1–§7.5).
//!
//! Verifies:
//! 1. All 18 required-tier standard widget types (§7.3) constructed via typed API.
//! 2. Documented §7.4 properties round-trip cleanly and match through the generic `SemanticStore` API.
//! 3. Zero divergent state between the typed layer and the underlying `SemanticStore`.
//! 4. `Toggle` implements a single semantic state machine with `value: bool` and `presentation_hint` enum,
//!    and no separate "Checkbox" or "Switch" node types exist.
//! 5. Appearance roles (`TextRole`, `ActionRole`, `InputRole`, `Importance`) are strongly typed.
//! 6. Builder `.into_operation()` works seamlessly in transactional workflows (§12.1).
//! 7. PX-016-G03: the standard `ChoiceGroup`, `Select`, `Tabs` and `Dialog` builders emit exactly
//!    the documented properties and operations, their `SELECTION_CHANGED` reports are read and
//!    checked against the store, and every invalid configuration is refused explicitly
//!    (§4 inv. 13, §7.2, §7.4, §7.6, §7.7, §22.4).

use srui_sdk::*;
use srui_semantic_tree::{
    EnumToken, ModelId, NodeId, PropertyRef, ResourceHash, SemanticStore, Size, TypeRef, Value,
    STANDARD_NODE_TYPES,
};

#[test]
fn test_all_18_required_tier_node_types_and_constants() {
    assert_eq!(Surface::NODE_TYPE, TypeRef::SURFACE);
    assert_eq!(Surface::NODE_TYPE, TypeRef::standard(1));

    assert_eq!(Row::NODE_TYPE, TypeRef::ROW);
    assert_eq!(Row::NODE_TYPE, TypeRef::standard(3));

    assert_eq!(Column::NODE_TYPE, TypeRef::COLUMN);
    assert_eq!(Column::NODE_TYPE, TypeRef::standard(4));

    assert_eq!(Grid::NODE_TYPE, TypeRef::GRID);
    assert_eq!(Grid::NODE_TYPE, TypeRef::standard(5));

    assert_eq!(Spacer::NODE_TYPE, TypeRef::SPACER);
    assert_eq!(Spacer::NODE_TYPE, TypeRef::standard(6));

    assert_eq!(Separator::NODE_TYPE, TypeRef::SEPARATOR);
    assert_eq!(Separator::NODE_TYPE, TypeRef::standard(7));

    assert_eq!(Scroll::NODE_TYPE, TypeRef::SCROLL);
    assert_eq!(Scroll::NODE_TYPE, TypeRef::standard(8));

    assert_eq!(Text::NODE_TYPE, TypeRef::TEXT);
    assert_eq!(Text::NODE_TYPE, TypeRef::standard(9));

    assert_eq!(RichText::NODE_TYPE, TypeRef::RICHTEXT);
    assert_eq!(RichText::NODE_TYPE, TypeRef::standard(10));

    assert_eq!(Button::NODE_TYPE, TypeRef::BUTTON);
    assert_eq!(Button::NODE_TYPE, TypeRef::standard(11));

    assert_eq!(Toggle::NODE_TYPE, TypeRef::TOGGLE);
    assert_eq!(Toggle::NODE_TYPE, TypeRef::standard(12));

    assert_eq!(TextInput::NODE_TYPE, TypeRef::TEXT_INPUT);
    assert_eq!(TextInput::NODE_TYPE, TypeRef::standard(13));

    assert_eq!(TextArea::NODE_TYPE, TypeRef::TEXT_AREA);
    assert_eq!(TextArea::NODE_TYPE, TypeRef::standard(14));

    assert_eq!(Progress::NODE_TYPE, TypeRef::PROGRESS);
    assert_eq!(Progress::NODE_TYPE, TypeRef::standard(15));

    assert_eq!(Image::NODE_TYPE, TypeRef::IMAGE);
    assert_eq!(Image::NODE_TYPE, TypeRef::standard(16));

    assert_eq!(List::NODE_TYPE, TypeRef::LIST);
    assert_eq!(List::NODE_TYPE, TypeRef::standard(17));

    assert_eq!(Table::NODE_TYPE, TypeRef::TABLE);
    assert_eq!(Table::NODE_TYPE, TypeRef::standard(18));

    assert_eq!(Tree::NODE_TYPE, TypeRef::TREE);
    assert_eq!(Tree::NODE_TYPE, TypeRef::standard(19));
}

#[test]
fn test_no_separate_checkbox_or_switch_node_types_exist() {
    // Confirm across standard registry table that only Toggle (id: 12) exists
    for &(id, name) in STANDARD_NODE_TYPES {
        assert_ne!(
            name, "Checkbox",
            "Invariant violated: Checkbox node type found in standard registry"
        );
        assert_ne!(
            name, "Switch",
            "Invariant violated: Switch node type found in standard registry"
        );
        if id == 12 {
            assert_eq!(name, "Toggle");
        }
    }
}

#[test]
fn test_surface_widget_roundtrip() {
    let mut store = SemanticStore::new();
    let id = NodeId::new(101);

    let surface = Surface::builder(id)
        .label("Main Window")
        .accessible_description("Primary application window")
        .visibility(Visibility::Visible)
        .enabled(true)
        .busy(false)
        .spacing_role(SpacingRole::Normal)
        .padding_role(PaddingRole::Relaxed)
        .preferred_size(Size::new(800.0, 600.0))
        .minimum_size(Size::new(400.0, 300.0))
        .maximum_size(Size::new(1920.0, 1080.0))
        .horizontal_alignment(HorizontalAlignment::Fill)
        .vertical_alignment(VerticalAlignment::Fill)
        .grow(1.0)
        .shrink(1.0)
        .create(&mut store)
        .expect("Failed to create Surface");

    assert_eq!(surface.id(), id);
    assert_eq!(surface.node_type(), TypeRef::SURFACE);

    // Typed accessors
    assert_eq!(surface.label(&store), Some("Main Window"));
    assert_eq!(
        surface.accessible_description(&store),
        Some("Primary application window")
    );
    assert_eq!(surface.visibility(&store), Some(Visibility::Visible));
    assert_eq!(surface.enabled(&store), Some(true));
    assert!(surface.is_enabled(&store));
    assert_eq!(surface.busy(&store), Some(false));
    assert!(!surface.is_busy(&store));
    assert_eq!(surface.spacing_role(&store), Some(SpacingRole::Normal));
    assert_eq!(surface.padding_role(&store), Some(PaddingRole::Relaxed));
    assert_eq!(
        surface.preferred_size(&store),
        Some(Size::new(800.0, 600.0))
    );
    assert_eq!(surface.minimum_size(&store), Some(Size::new(400.0, 300.0)));
    assert_eq!(
        surface.maximum_size(&store),
        Some(Size::new(1920.0, 1080.0))
    );
    assert_eq!(
        surface.horizontal_alignment(&store),
        Some(HorizontalAlignment::Fill)
    );
    assert_eq!(
        surface.vertical_alignment(&store),
        Some(VerticalAlignment::Fill)
    );
    assert_eq!(surface.grow(&store), Some(1.0));
    assert_eq!(surface.shrink(&store), Some(1.0));

    // Generic store readback
    {
        let node = store.get_node(id).expect("Node not found in store");
        assert_eq!(node.node_type, TypeRef::SURFACE);
        assert_eq!(
            node.get_property(PropertyRef::LABEL),
            Some(&Value::String("Main Window".into()))
        );
        assert_eq!(
            node.get_property(PropertyRef::ACCESSIBLE_DESCRIPTION),
            Some(&Value::String("Primary application window".into()))
        );
        assert_eq!(
            node.get_property(PropertyRef::VISIBILITY),
            Some(&Value::EnumToken(EnumToken::new(6, 1)))
        );
        assert_eq!(
            node.get_property(PropertyRef::ENABLED),
            Some(&Value::Bool(true))
        );
        assert_eq!(
            node.get_property(PropertyRef::SPACING_ROLE),
            Some(&Value::EnumToken(EnumToken::new(7, 3)))
        );
        assert_eq!(
            node.get_property(PropertyRef::PADDING_ROLE),
            Some(&Value::EnumToken(EnumToken::new(8, 4)))
        );
        assert_eq!(
            node.get_property(PropertyRef::PREFERRED_SIZE),
            Some(&Value::Size(Size::new(800.0, 600.0)))
        );
    }

    // Test setters
    surface.set_label(&mut store, "Updated Window").unwrap();
    assert_eq!(surface.label(&store), Some("Updated Window"));
    assert_eq!(
        store.get_node(id).unwrap().get_property(PropertyRef::LABEL),
        Some(&Value::String("Updated Window".into()))
    );

    // Test clear
    surface.clear_label(&mut store).unwrap();
    assert_eq!(surface.label(&store), None);
    assert_eq!(
        store.get_node(id).unwrap().get_property(PropertyRef::LABEL),
        None
    );
}

#[test]
fn test_row_and_column_layout_widgets() {
    let mut store = SemanticStore::new();

    let row = Row::builder(201)
        .spacing_role(SpacingRole::Tight)
        .padding_role(PaddingRole::Normal)
        .horizontal_alignment(HorizontalAlignment::Leading)
        .vertical_alignment(VerticalAlignment::Center)
        .grow(2.0)
        .shrink(0.5)
        .preferred_size(Size::new(300.0, 50.0))
        .visibility(Visibility::Visible)
        .enabled(true)
        .busy(false)
        .accessible_description("Action buttons row")
        .create(&mut store)
        .expect("Failed to create Row");

    let col = Column::builder(202)
        .parent(row.id())
        .spacing_role(SpacingRole::Relaxed)
        .padding_role(PaddingRole::Tight)
        .horizontal_alignment(HorizontalAlignment::Center)
        .vertical_alignment(VerticalAlignment::Top)
        .create(&mut store)
        .expect("Failed to create Column");

    assert_eq!(row.spacing_role(&store), Some(SpacingRole::Tight));
    assert_eq!(row.grow(&store), Some(2.0));
    assert_eq!(col.spacing_role(&store), Some(SpacingRole::Relaxed));

    // Generic verification
    let row_node = store.get_node(NodeId::new(201)).unwrap();
    assert_eq!(row_node.node_type, TypeRef::ROW);
    assert_eq!(row_node.ordered_children, vec![NodeId::new(202)]);

    let col_node = store.get_node(NodeId::new(202)).unwrap();
    assert_eq!(col_node.node_type, TypeRef::COLUMN);
    assert_eq!(col_node.parent_id, Some(NodeId::new(201)));
}

/// PX-070-G02: the SHOULD-tier Split builds with its axis and panes; pane hints stay on the
/// panes, the axis on the Split only, and a ninth pane is refused by the store (§7.3, §10, §26).
#[test]
fn test_split_widget_axis_and_panes() {
    let mut store = SemanticStore::new();
    let surface = Surface::builder(700).create(&mut store).unwrap();
    let split = Split::builder(701)
        .parent(surface.id())
        .axis(SplitAxis::Stacked)
        .label("Dashboard")
        .grow(1.0)
        .create(&mut store)
        .expect("Failed to create Split");
    assert_eq!(Split::NODE_TYPE, TypeRef::SPLIT);
    assert_eq!(Split::NODE_TYPE, TypeRef::standard(25));
    assert_eq!(split.axis(&store), Some(SplitAxis::Stacked));
    assert_eq!(split.effective_axis(&store), SplitAxis::Stacked);
    assert_eq!(split.label(&store), Some("Dashboard"));
    assert_eq!(
        store
            .get_node(split.id())
            .unwrap()
            .get_property(PropertyRef::SPLIT_AXIS),
        Some(&Value::EnumToken(EnumToken::SPLIT_AXIS_STACKED))
    );

    // Panes are ordinary children with their own layout hints.
    let panels = Column::builder(702)
        .parent(split.id())
        .minimum_size(Size::new(0.0, 120.0))
        .preferred_size(Size::new(0.0, 200.0))
        .create(&mut store)
        .unwrap();
    let table = Table::builder(703)
        .parent(split.id())
        .grow(1.0)
        .create(&mut store)
        .unwrap();
    assert_eq!(split.panes(&store), &[panels.id(), table.id()]);

    // The axis can be changed and cleared; absent means side by side.
    split.set_axis(&mut store, SplitAxis::SideBySide).unwrap();
    assert_eq!(split.effective_axis(&store), SplitAxis::SideBySide);
    split.clear_axis(&mut store).unwrap();
    assert_eq!(split.axis(&store), None);
    assert_eq!(split.effective_axis(&store), SplitAxis::SideBySide);
    assert_eq!(
        Split::op_set_axis_for(split.id(), SplitAxis::Stacked),
        Operation::set_property(
            split.id(),
            PropertyRef::SPLIT_AXIS,
            Value::EnumToken(EnumToken::SPLIT_AXIS_STACKED)
        )
    );

    // At most MAX_PANES panes.
    assert_eq!(Split::MAX_PANES, 8);
    assert_eq!(MAX_SPLIT_PANES, 8);
    for id in 704..710 {
        Text::builder(id)
            .parent(split.id())
            .create(&mut store)
            .unwrap();
    }
    assert_eq!(split.panes(&store).len(), Split::MAX_PANES);
    let ninth = Text::builder(710).parent(split.id()).create(&mut store);
    assert_eq!(
        ninth.unwrap_err().conformance_code(),
        "max_split_panes_exceeded"
    );

    // split_axis is a Split property only: the generic path refuses it elsewhere.
    let err = store
        .set_property(
            panels.id(),
            PropertyRef::SPLIT_AXIS,
            Value::EnumToken(EnumToken::SPLIT_AXIS_STACKED),
        )
        .unwrap_err();
    assert_eq!(err.conformance_code(), "split_axis_not_admitted");
}

#[test]
fn test_grid_widget() {
    let mut store = SemanticStore::new();

    let grid = Grid::builder(301)
        .columns(vec![
            Value::String("200px".into()),
            Value::String("1fr".into()),
            Value::String("auto".into()),
        ])
        .spacing_role(SpacingRole::Normal)
        .padding_role(PaddingRole::Normal)
        .create(&mut store)
        .expect("Failed to create Grid");

    assert_eq!(grid.columns(&store).map(|s| s.len()), Some(3));
    let node = store.get_node(grid.id()).unwrap();
    assert_eq!(node.node_type, TypeRef::GRID);
    assert_eq!(
        node.get_property(PropertyRef::COLUMNS),
        Some(&Value::List(vec![
            Value::String("200px".into()),
            Value::String("1fr".into()),
            Value::String("auto".into())
        ]))
    );
}

#[test]
fn test_spacer_and_separator_widgets() {
    let mut store = SemanticStore::new();

    let spacer = Spacer::builder(401)
        .grow(1.0)
        .preferred_size(Size::new(0.0, 16.0))
        .visibility(Visibility::Visible)
        .create(&mut store)
        .expect("Failed to create Spacer");

    let separator = Separator::builder(402)
        .horizontal_alignment(HorizontalAlignment::Fill)
        .enabled(true)
        .accessible_description("Section divider")
        .create(&mut store)
        .expect("Failed to create Separator");

    assert_eq!(spacer.grow(&store), Some(1.0));
    assert_eq!(
        separator.accessible_description(&store),
        Some("Section divider")
    );

    let spacer_node = store.get_node(spacer.id()).unwrap();
    assert_eq!(spacer_node.node_type, TypeRef::SPACER);

    let separator_node = store.get_node(separator.id()).unwrap();
    assert_eq!(separator_node.node_type, TypeRef::SEPARATOR);
}

#[test]
fn test_text_and_richtext_widgets_and_text_roles() {
    let mut store = SemanticStore::new();

    let text = Text::builder(501)
        .text("System Online")
        .role(TextRole::Status)
        .label("Status Indicator")
        .create(&mut store)
        .expect("Failed to create Text");

    let rich_text = RichText::builder(502)
        .text("Build 42f7ab failed")
        .role(TextRole::Error)
        .read_only(true)
        .create(&mut store)
        .expect("Failed to create RichText");

    assert_eq!(text.text(&store), Some("System Online"));
    assert_eq!(text.role(&store), Some(TextRole::Status));
    assert_eq!(rich_text.text(&store), Some("Build 42f7ab failed"));
    assert_eq!(rich_text.role(&store), Some(TextRole::Error));
    assert_eq!(rich_text.read_only(&store), Some(true));
    assert!(rich_text.is_read_only(&store));

    // Test importance on Text
    text.set_importance(&mut store, Importance::Emphasized)
        .unwrap();
    assert_eq!(text.importance(&store), Some(Importance::Emphasized));
    assert_eq!(text.role(&store), None);

    // Test setting all TextRole variants
    for role in [
        TextRole::Title,
        TextRole::Heading,
        TextRole::Body,
        TextRole::Caption,
        TextRole::Code,
        TextRole::Status,
        TextRole::Warning,
        TextRole::Error,
    ] {
        text.set_role(&mut store, role).unwrap();
        assert_eq!(text.role(&store), Some(role));
        let node = store.get_node(text.id()).unwrap();
        assert_eq!(
            node.get_property(PropertyRef::ROLE),
            Some(&Value::EnumToken(EnumToken::from(role)))
        );
    }

    let node_text = store.get_node(text.id()).unwrap();
    assert_eq!(node_text.node_type, TypeRef::TEXT);
    assert_eq!(
        node_text.get_property(PropertyRef::TEXT),
        Some(&Value::String("System Online".into()))
    );

    let node_rich = store.get_node(rich_text.id()).unwrap();
    assert_eq!(node_rich.node_type, TypeRef::RICHTEXT);
}

#[test]
fn test_button_widget_and_action_roles() {
    let mut store = SemanticStore::new();

    let btn = Button::builder(601)
        .label("Delete Service")
        .role(ActionRole::Destructive)
        .action_key("delete_service")
        .actions(vec![
            Value::String("primary".into()),
            Value::String("context_menu".into()),
        ])
        .enabled(true)
        .busy(false)
        .selected(false)
        .create(&mut store)
        .expect("Failed to create Button");

    assert_eq!(btn.label(&store), Some("Delete Service"));
    assert_eq!(btn.role(&store), Some(ActionRole::Destructive));
    assert_eq!(btn.importance(&store), None);
    assert_eq!(btn.action_key(&store), Some("delete_service"));
    assert_eq!(btn.actions(&store).map(|a| a.len()), Some(2));
    assert!(btn.is_enabled(&store));
    assert!(!btn.is_busy(&store));

    // Test importance on Button
    btn.set_importance(&mut store, Importance::Emphasized)
        .unwrap();
    assert_eq!(btn.importance(&store), Some(Importance::Emphasized));
    assert_eq!(btn.role(&store), None);

    // Test setting all ActionRole variants
    for role in [
        ActionRole::Normal,
        ActionRole::Primary,
        ActionRole::Destructive,
        ActionRole::Quiet,
    ] {
        btn.set_role(&mut store, role).unwrap();
        assert_eq!(btn.role(&store), Some(role));
        let node = store.get_node(btn.id()).unwrap();
        assert_eq!(
            node.get_property(PropertyRef::ROLE),
            Some(&Value::EnumToken(EnumToken::from(role)))
        );
    }

    let node = store.get_node(btn.id()).unwrap();
    assert_eq!(node.node_type, TypeRef::BUTTON);
    assert_eq!(
        node.get_property(PropertyRef::LABEL),
        Some(&Value::String("Delete Service".into()))
    );
    assert_eq!(
        node.get_property(PropertyRef::ACTION_KEY),
        Some(&Value::String("delete_service".into()))
    );
}

#[test]
fn test_toggle_roundtrip_presentation_hints_and_values() {
    let mut store = SemanticStore::new();

    // 1. Construct via standard builder
    let t1 = Toggle::builder(701)
        .value(true)
        .presentation_hint(TogglePresentationHint::Automatic)
        .label("Enable Notifications")
        .create(&mut store)
        .expect("Failed to create Toggle");

    assert_eq!(t1.value(&store), Some(true));
    assert!(t1.is_value_set(&store));
    assert_eq!(
        t1.presentation_hint(&store),
        Some(TogglePresentationHint::Automatic)
    );
    assert_eq!(t1.label(&store), Some("Enable Notifications"));

    let node1 = store.get_node(t1.id()).unwrap();
    assert_eq!(node1.node_type, TypeRef::TOGGLE);
    assert_eq!(node1.node_type, TypeRef::standard(12));
    assert_eq!(
        node1.get_property(PropertyRef::VALUE),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        node1.get_property(PropertyRef::PRESENTATION_HINT),
        Some(&Value::EnumToken(EnumToken::new(5, 1)))
    );

    // 2. Construct via convenience constructors
    let t_checkbox = Toggle::checkbox(702)
        .value(false)
        .label("Remember Me")
        .create(&mut store)
        .expect("Failed to create checkbox Toggle");

    let t_switch = Toggle::switch(703)
        .value(true)
        .label("Dark Mode")
        .create(&mut store)
        .expect("Failed to create switch Toggle");

    let t_auto = Toggle::automatic(704)
        .value(true)
        .label("Auto Sync")
        .create(&mut store)
        .expect("Failed to create auto Toggle");

    assert_eq!(
        t_checkbox.presentation_hint(&store),
        Some(TogglePresentationHint::Checkbox)
    );
    assert_eq!(
        t_switch.presentation_hint(&store),
        Some(TogglePresentationHint::Switch)
    );
    assert_eq!(
        t_auto.presentation_hint(&store),
        Some(TogglePresentationHint::Automatic)
    );

    // Confirm that all 4 toggles have node_type == TypeRef::TOGGLE (no separate Checkbox/Switch node type)
    for id in [701, 702, 703, 704] {
        let node = store.get_node(NodeId::new(id)).unwrap();
        assert_eq!(
            node.node_type,
            TypeRef::TOGGLE,
            "Node {} must have TypeRef::TOGGLE",
            id
        );
        assert_eq!(node.node_type, TypeRef::standard(12));
    }

    // 3. Test round-tripping both presentation_hint values dynamically
    t_checkbox
        .set_presentation_hint(&mut store, TogglePresentationHint::Switch)
        .unwrap();
    assert_eq!(
        t_checkbox.presentation_hint(&store),
        Some(TogglePresentationHint::Switch)
    );
    let n = store.get_node(t_checkbox.id()).unwrap();
    assert_eq!(
        n.get_property(PropertyRef::PRESENTATION_HINT),
        Some(&Value::EnumToken(EnumToken::new(5, 3)))
    );

    t_checkbox
        .set_presentation_hint(&mut store, TogglePresentationHint::Checkbox)
        .unwrap();
    assert_eq!(
        t_checkbox.presentation_hint(&store),
        Some(TogglePresentationHint::Checkbox)
    );
    let n = store.get_node(t_checkbox.id()).unwrap();
    assert_eq!(
        n.get_property(PropertyRef::PRESENTATION_HINT),
        Some(&Value::EnumToken(EnumToken::new(5, 2)))
    );

    // 4. Test validation_state and read_only
    t_switch
        .set_validation_state(&mut store, ValidationState::Warning)
        .unwrap();
    assert_eq!(
        t_switch.validation_state(&store),
        Some(ValidationState::Warning)
    );

    t_switch.set_read_only(&mut store, true).unwrap();
    assert_eq!(t_switch.read_only(&store), Some(true));
    assert!(t_switch.is_read_only(&store));
}

#[test]
fn test_text_input_and_text_area_and_input_roles() {
    let mut store = SemanticStore::new();

    let input = TextInput::builder(801)
        .value("secret_token")
        .placeholder("Enter API token...")
        .role(InputRole::Secure)
        .label("API Token")
        .action_key("api_token_field")
        .create(&mut store)
        .expect("Failed to create TextInput");

    let area = TextArea::builder(802)
        .value("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5...")
        .placeholder("Paste public keys here...")
        .role(InputRole::Plain)
        .label("SSH Keys")
        .create(&mut store)
        .expect("Failed to create TextArea");

    assert_eq!(input.value(&store), Some("secret_token"));
    assert_eq!(input.placeholder(&store), Some("Enter API token..."));
    assert_eq!(input.role(&store), Some(InputRole::Secure));

    assert_eq!(
        area.value(&store),
        Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5...")
    );
    assert_eq!(area.role(&store), Some(InputRole::Plain));

    // Test all InputRole variants
    for role in [
        InputRole::Plain,
        InputRole::Search,
        InputRole::Secure,
        InputRole::Command,
    ] {
        input.set_role(&mut store, role).unwrap();
        assert_eq!(input.role(&store), Some(role));
        let node = store.get_node(input.id()).unwrap();
        assert_eq!(
            node.get_property(PropertyRef::ROLE),
            Some(&Value::EnumToken(EnumToken::from(role)))
        );
    }

    let input_node = store.get_node(input.id()).unwrap();
    assert_eq!(input_node.node_type, TypeRef::TEXT_INPUT);

    let area_node = store.get_node(area.id()).unwrap();
    assert_eq!(area_node.node_type, TypeRef::TEXT_AREA);
}

#[test]
fn test_progress_widget() {
    let mut store = SemanticStore::new();

    let progress = Progress::builder(901)
        .value(0.72)
        .value_description("72% complete")
        .label("Download Progress")
        .busy(true)
        .create(&mut store)
        .expect("Failed to create Progress");

    assert_eq!(progress.value(&store), Some(0.72));
    assert_eq!(progress.value_description(&store), Some("72% complete"));
    assert!(progress.is_busy(&store));

    {
        let node = store.get_node(progress.id()).unwrap();
        assert_eq!(node.node_type, TypeRef::PROGRESS);
        assert_eq!(
            node.get_property(PropertyRef::VALUE),
            Some(&Value::Float64(0.72))
        );
        assert_eq!(
            node.get_property(PropertyRef::VALUE_DESCRIPTION),
            Some(&Value::String("72% complete".into()))
        );
    }

    // Update progress scalar
    progress.set_value(&mut store, 0.73).unwrap();
    assert_eq!(progress.value(&store), Some(0.73));
    assert_eq!(
        store
            .get_node(progress.id())
            .unwrap()
            .get_property(PropertyRef::VALUE),
        Some(&Value::Float64(0.73))
    );
}

#[test]
fn test_image_widget_and_resource_hash() {
    let mut store = SemanticStore::new();
    let hash_bytes = [0x42u8; 32];
    let res_hash = ResourceHash::new(hash_bytes);

    let image = Image::builder(1001)
        .resource(res_hash)
        .label("Logo")
        .accessible_description("Company Logo Image")
        .preferred_size(Size::new(128.0, 128.0))
        .create(&mut store)
        .expect("Failed to create Image");

    assert_eq!(image.resource(&store), Some(res_hash));
    assert_eq!(image.label(&store), Some("Logo"));
    assert_eq!(image.preferred_size(&store), Some(Size::new(128.0, 128.0)));

    let node = store.get_node(image.id()).unwrap();
    assert_eq!(node.node_type, TypeRef::IMAGE);
    assert_eq!(
        node.get_property(PropertyRef::RESOURCE),
        Some(&Value::ResourceHash(res_hash))
    );
}

#[test]
fn test_scroll_widget() {
    let mut store = SemanticStore::new();

    let scroll = Scroll::builder(1101)
        .spacing_role(SpacingRole::Normal)
        .padding_role(PaddingRole::Tight)
        .horizontal_alignment(HorizontalAlignment::Fill)
        .vertical_alignment(VerticalAlignment::Fill)
        .create(&mut store)
        .expect("Failed to create Scroll");

    assert_eq!(scroll.spacing_role(&store), Some(SpacingRole::Normal));
    assert_eq!(scroll.padding_role(&store), Some(PaddingRole::Tight));

    let node = store.get_node(scroll.id()).unwrap();
    assert_eq!(node.node_type, TypeRef::SCROLL);
}

#[test]
fn test_list_table_tree_collection_widgets() {
    let mut store = SemanticStore::new();

    // Create models first in store so model_ref validation passes (§8)
    let model_id1 = ModelId::new(1);
    let model_id2 = ModelId::new(2);
    let model_id3 = ModelId::new(3);

    store.create_model(model_id1, TypeRef::LIST, 100).unwrap();
    store.create_model(model_id2, TypeRef::TABLE, 500).unwrap();
    store.create_model(model_id3, TypeRef::TREE, 250).unwrap();

    let list = List::builder(1201)
        .model_ref(model_id1)
        .selection_mode(SelectionMode::Single)
        .selected(true)
        .label("Services List")
        .create(&mut store)
        .expect("Failed to create List");

    let table = Table::builder(1202)
        .model_ref(model_id2)
        .columns(vec![
            Value::String("Service Name".into()),
            Value::String("Status".into()),
            Value::String("Uptime".into()),
        ])
        .selection_mode(SelectionMode::Multiple)
        .label("Processes Table")
        .create(&mut store)
        .expect("Failed to create Table");

    let tree = Tree::builder(1203)
        .model_ref(model_id3)
        .selection_mode(SelectionMode::Single)
        .label("Filesystem Tree")
        .create(&mut store)
        .expect("Failed to create Tree");

    assert_eq!(list.model_ref(&store), Some(model_id1));
    assert_eq!(list.selection_mode(&store), Some(SelectionMode::Single));
    assert!(list.is_selected(&store));

    assert_eq!(table.model_ref(&store), Some(model_id2));
    assert_eq!(table.columns(&store).map(|c| c.len()), Some(3));
    assert_eq!(table.selection_mode(&store), Some(SelectionMode::Multiple));

    assert_eq!(tree.model_ref(&store), Some(model_id3));
    assert_eq!(tree.selection_mode(&store), Some(SelectionMode::Single));

    let list_node = store.get_node(list.id()).unwrap();
    assert_eq!(list_node.node_type, TypeRef::LIST);
    assert_eq!(
        list_node.get_property(PropertyRef::MODEL_REF),
        Some(&Value::UnsignedInt(1))
    );

    let table_node = store.get_node(table.id()).unwrap();
    assert_eq!(table_node.node_type, TypeRef::TABLE);
    assert_eq!(
        table_node.get_property(PropertyRef::MODEL_REF),
        Some(&Value::UnsignedInt(2))
    );

    let tree_node = store.get_node(tree.id()).unwrap();
    assert_eq!(tree_node.node_type, TypeRef::TREE);
    assert_eq!(
        tree_node.get_property(PropertyRef::MODEL_REF),
        Some(&Value::UnsignedInt(3))
    );
}

#[test]
fn test_builder_into_operation_and_atomic_transactions() {
    let mut store = SemanticStore::new();

    let root_op = Surface::builder(1).label("Dashboard").into_operation();

    let row_op = Row::builder(2)
        .parent(1)
        .spacing_role(SpacingRole::Normal)
        .into_operation();

    let btn_op = Button::builder(3)
        .parent(2)
        .label("Approve")
        .role(ActionRole::Primary)
        .into_operation();

    let tgl_op = Toggle::switch(4)
        .parent(2)
        .value(true)
        .label("Live Monitoring")
        .into_operation();

    let rev = store
        .apply_transaction(0, vec![root_op, row_op, btn_op, tgl_op])
        .expect("Transaction failed");

    assert_eq!(rev.get(), 1);
    assert_eq!(store.node_count(), 4);

    let btn = Button::from_store(&store, NodeId::new(3)).expect("Button not found");
    assert_eq!(btn.label(&store), Some("Approve"));
    assert_eq!(btn.role(&store), Some(ActionRole::Primary));

    let tgl = Toggle::from_store(&store, NodeId::new(4)).expect("Toggle not found");
    assert_eq!(tgl.value(&store), Some(true));
    assert_eq!(
        tgl.presentation_hint(&store),
        Some(TogglePresentationHint::Switch)
    );
}

#[test]
fn test_widget_trait_and_generic_delete() {
    let mut store = SemanticStore::new();

    let surface = Surface::builder(1).create(&mut store).unwrap();
    let row = Row::builder(2).parent(1).create(&mut store).unwrap();
    let btn = Button::builder(3)
        .parent(2)
        .label("Click")
        .create(&mut store)
        .unwrap();

    assert_eq!(store.node_count(), 3);
    assert_eq!(btn.id(), NodeId::new(3));
    assert_eq!(btn.node_type(), TypeRef::BUTTON);

    // Delete row (should recursively delete row and btn)
    let deleted = row.delete(&mut store).expect("Delete failed");
    assert_eq!(deleted.len(), 2);
    assert_eq!(store.node_count(), 1);
    assert!(store.contains_node(surface.id()));
    assert!(!store.contains_node(row.id()));
    assert!(!store.contains_node(btn.id()));
}

/// PX-016-G01 (§7.4, §7.6, §7.7, §22.5): every admitted widget exposes `shortcut` through its
/// builder and `set_shortcut`/`clear_shortcut`; the store refuses a malformed value, a duplicate
/// within the Surface, and a shortcut on a widget type that does not admit one.
#[test]
fn test_shortcut_builder_set_and_clear_on_every_admitted_widget() {
    let mut store = SemanticStore::new();
    let surface = Surface::builder(1u64)
        .label("Shortcuts")
        .create(&mut store)
        .expect("surface");

    let button = Button::builder(2u64)
        .parent(surface.id())
        .label("Refresh")
        .shortcut("primary+r")
        .create(&mut store)
        .expect("button");
    let toggle = Toggle::checkbox(3u64)
        .parent(surface.id())
        .label("Follow")
        .shortcut(Shortcut::parse("primary+shift+f").expect("canonical"))
        .create(&mut store)
        .expect("toggle");
    let input = TextInput::builder(4u64)
        .parent(surface.id())
        .shortcut("primary+l")
        .create(&mut store)
        .expect("text input");
    let area = TextArea::builder(5u64)
        .parent(surface.id())
        .shortcut("primary+alt+n")
        .create(&mut store)
        .expect("text area");
    let list = List::builder(6u64)
        .parent(surface.id())
        .shortcut("primary+1")
        .create(&mut store)
        .expect("list");
    let table = Table::builder(7u64)
        .parent(surface.id())
        .shortcut("primary+2")
        .create(&mut store)
        .expect("table");
    let tree = Tree::builder(8u64)
        .parent(surface.id())
        .shortcut("primary+3")
        .create(&mut store)
        .expect("tree");
    let rich = RichText::builder(9u64)
        .parent(surface.id())
        .shortcut("f6")
        .create(&mut store)
        .expect("rich text");

    assert_eq!(button.shortcut(&store), Some("primary+r"));
    assert_eq!(toggle.shortcut(&store), Some("primary+shift+f"));
    assert_eq!(input.shortcut(&store), Some("primary+l"));
    assert_eq!(area.shortcut(&store), Some("primary+alt+n"));
    assert_eq!(list.shortcut(&store), Some("primary+1"));
    assert_eq!(table.shortcut(&store), Some("primary+2"));
    assert_eq!(tree.shortcut(&store), Some("primary+3"));
    assert_eq!(rich.shortcut(&store), Some("f6"));
    for id in 2u64..=9 {
        assert!(store
            .get_node(NodeId::new(id))
            .unwrap()
            .has_property(PropertyRef::SHORTCUT));
    }

    // SET and CLEAR through the typed handle and the operation forms.
    button.set_shortcut(&mut store, "f5").expect("set");
    assert_eq!(Button::get_shortcut(&store, button.id()), Some("f5"));
    assert_eq!(
        button.op_set_shortcut("primary+r"),
        Operation::set_property(button.id(), PropertyRef::SHORTCUT, "primary+r")
    );
    assert_eq!(
        button.op_clear_shortcut(),
        Operation::clear_property(button.id(), PropertyRef::SHORTCUT)
    );
    button.clear_shortcut(&mut store).expect("clear");
    assert_eq!(button.shortcut(&store), None);

    // Refusals surface as store errors, never silent drops.
    let bare = toggle.set_shortcut(&mut store, "f").unwrap_err();
    assert_eq!(bare.conformance_code(), "invalid_shortcut");
    let duplicate = toggle.set_shortcut(&mut store, "primary+l").unwrap_err();
    assert_eq!(duplicate.conformance_code(), "duplicate_shortcut");
    assert_eq!(toggle.shortcut(&store), Some("primary+shift+f"));
    let refused = Text::builder(10u64)
        .parent(surface.id())
        .property(PropertyRef::SHORTCUT, "primary+t")
        .create(&mut store)
        .unwrap_err();
    assert_eq!(refused.conformance_code(), "shortcut_not_admitted");
}

// =============================================================================
// PX-016-G03: ChoiceGroup, Select, Tabs and Dialog
// (§4 inv. 13, §7.2, §7.4, §7.6, §7.7, §22.4)
// =============================================================================

fn item(id: u64) -> Value {
    Value::ItemId(ItemId::new(id))
}

fn live_history() -> Vec<Choice> {
    vec![Choice::new(1u64, "Live"), Choice::new(2u64, "History")]
}

fn saved_views() -> Vec<Choice> {
    vec![
        Choice::new(10u64, "Default"),
        Choice::new(11u64, "Busy processes"),
        Choice::new(12u64, "My processes"),
    ]
}

fn refusal<T: std::fmt::Debug>(result: Result<T, StoreError>) -> &'static str {
    result
        .expect_err("the configuration must be refused")
        .conformance_code()
}

fn visibility_value(visibility: Visibility) -> Value {
    Value::EnumToken(EnumToken::from(visibility))
}

/// A store holding one Surface, node 1.
fn surface_store() -> (SemanticStore, NodeId) {
    let mut store = SemanticStore::new();
    let surface = Surface::builder(1).create(&mut store).expect("surface");
    (store, surface.id())
}

/// Runs `$body` once with `$widget` naming `ChoiceGroup` and once naming `Select`: the two share
/// one choice API and one set of rules.
macro_rules! for_choice_controls {
    (|$widget:ident| $body:block) => {{
        {
            type $widget = ChoiceGroup;
            $body
        }
        {
            type $widget = Select;
            $body
        }
    }};
}

/// The builders emit the choices as `items` (`[ItemId, title]` pairs) and the selection as
/// `value` (an `ItemId`), and the handle reads, changes and clears them.
#[test]
fn test_choice_group_and_select_build_choices_and_a_selection() {
    assert_eq!(ChoiceGroup::NODE_TYPE, TypeRef::CHOICE_GROUP);
    assert_eq!(ChoiceGroup::NODE_TYPE, TypeRef::standard(21));
    assert_eq!(Select::NODE_TYPE, TypeRef::SELECT);
    assert_eq!(Select::NODE_TYPE, TypeRef::standard(20));

    let (mut store, surface) = surface_store();

    // `choice` appends one at a time.
    let group = ChoiceGroup::builder(2)
        .parent(surface)
        .label("Mode")
        .choice(1u64, "Live")
        .choice(2u64, "History")
        .selected(1u64)
        .enabled(true)
        .create(&mut store)
        .expect("choice group");
    let node = store.get_node(group.id()).expect("node");
    assert_eq!(node.node_type, TypeRef::CHOICE_GROUP);
    assert_eq!(
        node.get_property(PropertyRef::ITEMS),
        Some(&Value::List(vec![
            Value::List(vec![item(1), Value::String("Live".into())]),
            Value::List(vec![item(2), Value::String("History".into())]),
        ]))
    );
    assert_eq!(node.get_property(PropertyRef::VALUE), Some(&item(1)));
    assert_eq!(group.label(&store), Some("Mode"));
    assert_eq!(group.enabled(&store), Some(true));
    assert_eq!(group.choices(&store), live_history());
    assert_eq!(ChoiceGroup::choices_of(node), live_history());
    assert_eq!(group.selected(&store), Some(ItemId::new(1)));
    assert_eq!(
        group.selected_choice(&store),
        Some(Choice::new(1u64, "Live"))
    );

    // `choices` sets them all; the exact CREATE_NODE carries label, items, value in that order.
    let builder = Select::builder(3)
        .parent(surface)
        .label("Saved view")
        .choice(99u64, "replaced by choices()")
        .choices(saved_views())
        .selected(10u64);
    let expected = Operation::create_node(
        NodeId::new(3),
        TypeRef::SELECT,
        Some(surface),
        None,
        [
            (PropertyRef::LABEL, Value::String("Saved view".into())),
            (PropertyRef::ITEMS, choices_value(&saved_views())),
            (PropertyRef::VALUE, item(10)),
        ],
    );
    assert_eq!(builder.clone().into_operation(), expected);
    assert_eq!(builder.clone().try_into_operation(), Ok(expected));
    let select = builder.create(&mut store).expect("select");
    assert_eq!(select.choices(&store), saved_views());
    assert_eq!(select.selected(&store), Some(ItemId::new(10)));

    // The selection changes and clears through the handle and the operation forms.
    select.set_selected(&mut store, 12u64).expect("set");
    assert_eq!(
        select.selected_choice(&store),
        Some(Choice::new(12u64, "My processes"))
    );
    assert_eq!(
        select.op_set_selected(11u64),
        Operation::set_property(select.id(), PropertyRef::VALUE, item(11))
    );
    assert_eq!(
        select.op_clear_selected(),
        Operation::clear_property(select.id(), PropertyRef::VALUE)
    );
    select.clear_selected(&mut store).expect("clear");
    assert_eq!(select.selected(&store), None);
    assert_eq!(select.selected_choice(&store), None);

    // With nothing selected the choices can be replaced alone.
    select
        .set_choices(&mut store, [Choice::new(20u64, "Only")])
        .expect("set choices");
    assert_eq!(select.choices(&store), vec![Choice::new(20u64, "Only")]);
    assert_eq!(
        select.op_set_choices(saved_views()),
        Operation::set_property(
            select.id(),
            PropertyRef::ITEMS,
            choices_value(&saved_views())
        )
    );

    // A control with no choices and no selection is valid and reads as empty.
    let empty = ChoiceGroup::builder(4)
        .parent(surface)
        .create(&mut store)
        .expect("empty");
    assert!(empty.choices(&store).is_empty());
    assert_eq!(empty.selected(&store), None);
    assert!(ChoiceGroup::new(NodeId::new(404))
        .choices(&store)
        .is_empty());
}

/// Replacing the choices and the selection together is ONE `BATCH_PROPERTY_SET`; replacing the
/// choices alone is refused when it drops the selected `ItemId`.
#[test]
fn test_choices_and_selection_are_replaced_together_in_one_batch() {
    let disks = || vec![Choice::new(7u64, "Disks"), Choice::new(8u64, "Volumes")];

    for_choice_controls!(|W| {
        let session = Session::new("choices");
        let control = W::new(NodeId::new(2));
        session
            .transaction(|ui| {
                Surface::builder(1).create(ui)?;
                W::builder(2)
                    .parent(1)
                    .choices(live_history())
                    .selected(2u64)
                    .create(ui)?;
                Ok(())
            })
            .expect("build");

        // Invalid configuration: `items` replaced alone under a selection it no longer holds.
        let alone = session.transaction(|ui| control.set_choices(ui, disks()).map(|_| ()));
        match alone {
            Err(SdkError::Store(error)) => assert_eq!(
                error,
                StoreError::InvalidChoiceSelection {
                    node_id: control.id(),
                    reason: "the selection names ItemId 2, which is not among the node's items"
                        .into(),
                }
            ),
            other => panic!("expected a refused selection, got {other:?}"),
        }
        session.with_store(|store| {
            assert_eq!(control.choices(store), live_history());
            assert_eq!(control.selected(store), Some(ItemId::new(2)));
        });

        // Together: exactly one BATCH_PROPERTY_SET, items then value.
        let ops = session
            .transaction(|ui| {
                control.replace_choices(ui, disks(), Some(ItemId::new(7)))?;
                Ok(ui.operations().to_vec())
            })
            .expect("replace");
        assert_eq!(
            ops,
            vec![Operation::batch_property_set(
                control.id(),
                [
                    (PropertyRef::ITEMS, choices_value(&disks())),
                    (PropertyRef::VALUE, item(7)),
                ],
            )]
        );
        assert_eq!(
            control.op_replace_choices(disks(), 7u64),
            Ok(ops[0].clone())
        );
        session.with_store(|store| {
            assert_eq!(control.choices(store), disks());
            assert_eq!(control.selected(store), Some(ItemId::new(7)));
        });

        // With no selection to keep: the selection is cleared first, then the choices are set.
        let ops = session
            .transaction(|ui| {
                control.replace_choices(ui, live_history(), None)?;
                Ok(ui.operations().to_vec())
            })
            .expect("replace without a selection");
        assert_eq!(
            ops,
            vec![
                Operation::clear_property(control.id(), PropertyRef::VALUE),
                Operation::set_property(
                    control.id(),
                    PropertyRef::ITEMS,
                    choices_value(&live_history())
                ),
            ]
        );
        session.with_store(|store| {
            assert_eq!(control.choices(store), live_history());
            assert_eq!(control.selected(store), None);
        });

        // A refused replacement records nothing, so the transaction stays committable.
        session
            .transaction(|ui| {
                let before = ui.op_count();
                assert_eq!(
                    refusal(control.replace_choices(ui, disks(), Some(ItemId::new(99)))),
                    "invalid_choice_selection"
                );
                assert_eq!(
                    refusal(control.replace_choices(
                        ui,
                        [Choice::new(1u64, "A"), Choice::new(1u64, "B")],
                        None
                    )),
                    "invalid_choice_items"
                );
                assert_eq!(
                    control.replace_choices(ui, disks(), None),
                    Ok(()),
                    "a valid replacement still applies after the refused ones"
                );
                assert_eq!(ui.op_count(), before + 1);
                // The node must be this widget type, and must exist.
                assert_eq!(
                    refusal(Tabs::new(NodeId::new(1)).select_page(ui, 2u64)),
                    "invalid_choice_selection"
                );
                assert_eq!(
                    W::new(NodeId::new(1)).replace_choices(ui, disks(), None),
                    Err(StoreError::InvalidChoiceItems {
                        node_id: NodeId::new(1),
                        reason: format!(
                            "the node is not a {}",
                            W::NODE_TYPE.standard_name().expect("standard type")
                        ),
                    })
                );
                assert_eq!(
                    W::new(NodeId::new(404)).replace_choices(ui, disks(), None),
                    Err(StoreError::NodeNotFound(NodeId::new(404)))
                );
                assert_eq!(ui.op_count(), before + 1);
                Ok(())
            })
            .expect("refusals do not poison the transaction");
    });
}

/// Invalid configuration: two choices share an `ItemId`.
#[test]
fn test_duplicate_choice_item_ids_are_refused() {
    let duplicate = || vec![Choice::new(1u64, "Live"), Choice::new(1u64, "Again")];
    for_choice_controls!(|W| {
        let (mut store, surface) = surface_store();
        let expected = StoreError::InvalidChoiceItems {
            node_id: NodeId::new(2),
            reason: "choice 1 repeats ItemId 1 of choice 0".into(),
        };

        let created = W::builder(2)
            .parent(surface)
            .choice(1u64, "Live")
            .choice(1u64, "Again")
            .create(&mut store);
        assert_eq!(created, Err(expected.clone()));
        assert!(!store.contains_node(NodeId::new(2)));
        assert_eq!(
            W::builder(2)
                .parent(surface)
                .choices(duplicate())
                .try_into_operation(),
            Err(expected)
        );

        let control = W::builder(3)
            .parent(surface)
            .choices(live_history())
            .selected(1u64)
            .create(&mut store)
            .expect("valid control");
        assert_eq!(
            refusal(control.set_choices(&mut store, duplicate())),
            "invalid_choice_items"
        );
        assert_eq!(
            refusal(control.op_replace_choices(duplicate(), 1u64)),
            "invalid_choice_items"
        );
        assert_eq!(control.choices(&store), live_history());
    });
}

/// Invalid configuration: a choice has an empty title.
#[test]
fn test_an_empty_choice_title_is_refused() {
    let untitled = || vec![Choice::new(1u64, "Live"), Choice::new(2u64, "")];
    for_choice_controls!(|W| {
        let (mut store, surface) = surface_store();
        let expected = StoreError::InvalidChoiceItems {
            node_id: NodeId::new(2),
            reason: "choice 1 has an empty title".into(),
        };

        let created = W::builder(2)
            .parent(surface)
            .choice(1u64, "Live")
            .choice(2u64, "")
            .create(&mut store);
        assert_eq!(created, Err(expected.clone()));
        assert!(!store.contains_node(NodeId::new(2)));
        assert_eq!(
            W::builder(2)
                .parent(surface)
                .choices(untitled())
                .try_into_operation(),
            Err(expected)
        );

        let control = W::builder(3)
            .parent(surface)
            .choices(live_history())
            .create(&mut store)
            .expect("valid control");
        assert_eq!(
            refusal(control.set_choices(&mut store, untitled())),
            "invalid_choice_items"
        );
        assert_eq!(
            refusal(control.op_replace_choices(untitled(), 1u64)),
            "invalid_choice_items"
        );
        assert_eq!(control.choices(&store), live_history());
    });
}

/// Invalid configuration: the selection names no choice of the node.
#[test]
fn test_a_selection_that_names_no_choice_is_refused() {
    for_choice_controls!(|W| {
        let (mut store, surface) = surface_store();
        let expected = StoreError::InvalidChoiceSelection {
            node_id: NodeId::new(2),
            reason: "the selection names ItemId 9, which is not among the node's items".into(),
        };

        let created = W::builder(2)
            .parent(surface)
            .choices(live_history())
            .selected(9u64)
            .create(&mut store);
        assert_eq!(created, Err(expected.clone()));
        assert!(!store.contains_node(NodeId::new(2)));
        assert_eq!(
            W::builder(2)
                .parent(surface)
                .choices(live_history())
                .selected(9u64)
                .try_into_operation(),
            Err(expected.clone())
        );
        // A selection with no choices at all names no choice either.
        assert_eq!(
            W::builder(2)
                .parent(surface)
                .selected(9u64)
                .try_into_operation(),
            Err(expected)
        );

        let control = W::builder(3)
            .parent(surface)
            .choices(live_history())
            .selected(1u64)
            .create(&mut store)
            .expect("valid control");
        assert_eq!(
            refusal(control.set_selected(&mut store, 9u64)),
            "invalid_choice_selection"
        );
        assert_eq!(
            refusal(control.op_replace_choices(live_history(), 9u64)),
            "invalid_choice_selection"
        );
        // Dropping every choice while one is selected is the same violation.
        assert_eq!(
            refusal(store.clear_property(control.id(), PropertyRef::ITEMS)),
            "invalid_choice_selection"
        );
        assert_eq!(control.selected(&store), Some(ItemId::new(1)));
    });
}

/// Invalid configuration: `items` that are not choices, or a selection that is not an `ItemId`,
/// set through the generic property escape hatch. Neither is coerced.
#[test]
fn test_items_that_are_not_choices_and_a_selection_that_is_not_an_item_id_are_refused() {
    for_choice_controls!(|W| {
        let (mut store, surface) = surface_store();

        let not_a_list = W::builder(2)
            .parent(surface)
            .property(PropertyRef::ITEMS, "Live");
        assert_eq!(
            not_a_list.clone().try_into_operation(),
            Err(StoreError::InvalidChoiceItems {
                node_id: NodeId::new(2),
                reason: "items must be a list of choices".into(),
            })
        );
        // `choice` after a malformed `items` does not quietly replace it.
        assert_eq!(
            refusal(not_a_list.choice(1u64, "Live").create(&mut store)),
            "invalid_choice_items"
        );

        let bare_titles = W::builder(2).parent(surface).property(
            PropertyRef::ITEMS,
            Value::List(vec![Value::String("Live".into())]),
        );
        assert_eq!(
            bare_titles.create(&mut store),
            Err(StoreError::InvalidChoiceItems {
                node_id: NodeId::new(2),
                reason: "choice 0 must be a list of an ItemId and a title string".into(),
            })
        );

        // A row index is never read as the selection.
        let by_index = W::builder(2)
            .parent(surface)
            .choices(live_history())
            .property(PropertyRef::VALUE, Value::UnsignedInt(1));
        assert_eq!(
            by_index.create(&mut store),
            Err(StoreError::InvalidChoiceSelection {
                node_id: NodeId::new(2),
                reason: "the selection must be an ItemId".into(),
            })
        );
        assert!(!store.contains_node(NodeId::new(2)));
    });
}

/// A Tabs shows its children as pages titled by their own `label`; the selection is the page's
/// `NodeId`, carried as an `ItemId`, and defaults to the first page.
#[test]
fn test_tabs_pages_titles_and_page_selection() {
    assert_eq!(Tabs::NODE_TYPE, TypeRef::TABS);
    assert_eq!(Tabs::NODE_TYPE, TypeRef::standard(24));
    assert_eq!(tabs_page_item_id(NodeId::new(5)), ItemId::new(5));
    assert_eq!(tabs_page_node_id(ItemId::new(5)), NodeId::new(5));

    let session = Session::new("tabs");
    let tabs = Tabs::new(NodeId::new(2));
    let created = session
        .transaction(|ui| {
            Surface::builder(1).create(ui)?;
            Tabs::builder(2)
                .parent(1)
                .label("Resources")
                .grow(1.0)
                .create(ui)?;
            for (id, title) in [(3u64, "Processes"), (4, "Disks"), (5, "Network")] {
                Column::builder(id)
                    .parent(2)
                    .property(PropertyRef::LABEL, title)
                    .create(ui)?;
            }
            Ok(ui.operations()[1].clone())
        })
        .expect("build");
    assert_eq!(
        created,
        Operation::create_node(
            tabs.id(),
            TypeRef::TABS,
            Some(NodeId::new(1)),
            None,
            [
                (PropertyRef::LABEL, Value::String("Resources".into())),
                (PropertyRef::GROW, Value::Float64(1.0)),
            ],
        )
    );
    let page = |id: u64| NodeId::new(id);
    session.with_store(|store| {
        assert_eq!(tabs.label(store), Some("Resources"));
        assert_eq!(tabs.pages(store), &[page(3), page(4), page(5)]);
        assert_eq!(Tabs::page_title(store, page(4)), Some("Disks"));
        assert_eq!(tabs.selection(store), None);
        assert_eq!(
            tabs.selected_page(store),
            Some(page(3)),
            "no selection means the first page"
        );
    });

    // Selecting a page is one SET_PROPERTY of `value` to the page's ItemId form.
    let ops = session
        .transaction(|ui| {
            tabs.select_page(ui, 5u64)?;
            Ok(ui.operations().to_vec())
        })
        .expect("select");
    let select_network = Operation::set_property(tabs.id(), PropertyRef::VALUE, item(5));
    assert_eq!(ops, vec![select_network.clone()]);
    session.with_store(|store| {
        assert_eq!(tabs.op_select_page(store, page(5)), Ok(select_network));
        assert_eq!(
            store
                .get_node(tabs.id())
                .unwrap()
                .get_property(PropertyRef::VALUE),
            Some(&item(5))
        );
        assert_eq!(tabs.selection(store), Some(page(5)));
        assert_eq!(tabs.selected_page(store), Some(page(5)));
    });

    // A selected page that is deleted later is no longer a page: the first page is shown.
    session
        .transaction(|ui| ui.delete(5u64).map(|_| ()))
        .expect("delete the selected page");
    session.with_store(|store| {
        assert_eq!(tabs.pages(store), &[page(3), page(4)]);
        assert_eq!(tabs.selection(store), Some(page(5)));
        assert_eq!(tabs.selected_page(store), Some(page(3)));
    });

    // Clearing the selection.
    assert_eq!(
        tabs.op_clear_selected_page(),
        Operation::clear_property(tabs.id(), PropertyRef::VALUE)
    );
    session
        .transaction(|ui| tabs.clear_selected_page(ui).map(|_| ()))
        .expect("clear");
    session.with_store(|store| {
        assert_eq!(tabs.selection(store), None);
        assert_eq!(tabs.selected_page(store), Some(page(3)));
    });

    // A collapsed page has no tab, so it is never the page shown (the renderer shows the first
    // page that has one): with no selection, with the collapsed page selected, and with every
    // page collapsed.
    let collapse = |session: &Session, id: u64| {
        session
            .transaction(|ui| {
                ui.set(
                    id,
                    PropertyRef::VISIBILITY,
                    visibility_value(Visibility::Collapsed),
                )
                .map(|_| ())
            })
            .expect("collapse a page");
    };
    collapse(&session, 3);
    session.with_store(|store| {
        assert!(!Tabs::page_has_tab(store, page(3)));
        assert!(Tabs::page_has_tab(store, page(4)));
        assert_eq!(tabs.selected_page(store), Some(page(4)));
    });
    session
        .transaction(|ui| tabs.select_page(ui, 3u64).map(|_| ()))
        .expect("select the collapsed page");
    session.with_store(|store| {
        assert_eq!(tabs.selection(store), Some(page(3)));
        assert_eq!(tabs.selected_page(store), Some(page(4)));
    });
    // A hidden page keeps its tab.
    session
        .transaction(|ui| {
            ui.set(
                3u64,
                PropertyRef::VISIBILITY,
                visibility_value(Visibility::Hidden),
            )
            .map(|_| ())
        })
        .expect("hide the page");
    session.with_store(|store| assert_eq!(tabs.selected_page(store), Some(page(3))));
    collapse(&session, 3);
    collapse(&session, 4);
    session.with_store(|store| assert_eq!(tabs.selected_page(store), None));

    // A Tabs with no page shows none.
    let (mut store, surface) = surface_store();
    let bare = Tabs::builder(2)
        .parent(surface)
        .create(&mut store)
        .expect("tabs");
    assert!(bare.pages(&store).is_empty());
    assert_eq!(bare.selected_page(&store), None);
}

/// Invalid configuration: a Tabs selection naming a node that is not a child of that Tabs,
/// checked against the authoritative store.
#[test]
fn test_a_tabs_selection_naming_a_node_that_is_not_its_page_is_refused() {
    let session = Session::new("tabs-refusals");
    let tabs = Tabs::new(NodeId::new(2));
    session
        .transaction(|ui| {
            Surface::builder(1).create(ui)?;
            Tabs::builder(2).parent(1).create(ui)?;
            Column::builder(3).parent(2).create(ui)?;
            Column::builder(4).parent(2).create(ui)?;
            // A grandchild, a sibling of the Tabs, and a page of another Tabs.
            Text::builder(6).parent(3).create(ui)?;
            Text::builder(7).parent(1).create(ui)?;
            Tabs::builder(8).parent(1).create(ui)?;
            Column::builder(9).parent(8).create(ui)?;
            Ok(())
        })
        .expect("build");

    session
        .transaction(|ui| {
            let before = ui.op_count();
            for stranger in [6u64, 7, 9, 8, 2, 1, 404] {
                assert_eq!(
                    tabs.select_page(ui, stranger),
                    Err(StoreError::InvalidChoiceSelection {
                        node_id: tabs.id(),
                        reason: format!(
                            "the selection names node {stranger}, which is not a page of this Tabs"
                        ),
                    }),
                    "node {stranger}"
                );
                assert_eq!(
                    refusal(tabs.op_select_page(ui, stranger)),
                    "invalid_choice_selection"
                );
            }
            // The handle must name a Tabs that exists.
            assert_eq!(
                Tabs::new(NodeId::new(3)).select_page(ui, 6u64),
                Err(StoreError::InvalidChoiceSelection {
                    node_id: NodeId::new(3),
                    reason: "only a Tabs holds a page selection".into(),
                })
            );
            assert_eq!(
                Tabs::new(NodeId::new(404)).select_page(ui, 3u64),
                Err(StoreError::NodeNotFound(NodeId::new(404)))
            );
            assert_eq!(ui.op_count(), before, "a refused page records nothing");
            assert_eq!(tabs.selection(ui), None);
            // A real page is still accepted afterwards.
            tabs.select_page(ui, 4u64)
        })
        .expect("refusals do not poison the transaction");
    session.with_store(|store| assert_eq!(tabs.selected_page(store), Some(NodeId::new(4))));

    // The store's own rule: the selection is an ItemId, never a page index.
    let (mut store, surface) = surface_store();
    assert_eq!(
        Tabs::builder(2)
            .parent(surface)
            .property(PropertyRef::VALUE, Value::UnsignedInt(0))
            .create(&mut store),
        Err(StoreError::InvalidChoiceSelection {
            node_id: NodeId::new(2),
            reason: "the selection must be an ItemId".into(),
        })
    );
}

/// A Dialog is built presented or not (`visibility`), and presented and dismissed in place with
/// one scalar SET_PROPERTY each; its Buttons carry the dialog keys.
#[test]
fn test_dialog_is_built_presented_or_not_and_flipped_in_place() {
    assert_eq!(Dialog::NODE_TYPE, TypeRef::DIALOG);
    assert_eq!(Dialog::NODE_TYPE, TypeRef::standard(2));
    assert_eq!(Dialog::DEFAULT_SHORTCUT, "return");
    assert_eq!(Dialog::CANCEL_SHORTCUT, "escape");
    for key in [Dialog::DEFAULT_SHORTCUT, Dialog::CANCEL_SHORTCUT] {
        assert!(Shortcut::parse(key).expect("canonical").is_dialog_key());
    }

    let (mut store, surface) = surface_store();
    let builder = Dialog::builder(2)
        .parent(surface)
        .label("Save view")
        .presented(false);
    assert_eq!(
        builder.clone().into_operation(),
        Operation::create_node(
            NodeId::new(2),
            TypeRef::DIALOG,
            Some(surface),
            None,
            [
                (PropertyRef::LABEL, Value::String("Save view".into())),
                (
                    PropertyRef::VISIBILITY,
                    visibility_value(Visibility::Collapsed)
                ),
            ],
        )
    );
    let dialog = builder.create(&mut store).expect("dialog");
    assert_eq!(dialog.label(&store), Some("Save view"));
    assert_eq!(dialog.visibility(&store), Some(Visibility::Collapsed));
    assert!(!dialog.is_presented(&store));
    assert!(dialog_is_presented(None));

    // Content, with the cancel and default Buttons.
    let cancel = Button::builder(3)
        .parent(dialog.id())
        .label("Cancel")
        .shortcut(Dialog::CANCEL_SHORTCUT)
        .create(&mut store)
        .expect("cancel");
    let save = Button::builder(4)
        .parent(dialog.id())
        .label("Save")
        .role(ActionRole::Primary)
        .shortcut(Dialog::DEFAULT_SHORTCUT)
        .create(&mut store)
        .expect("save");
    assert_eq!(cancel.shortcut(&store), Some("escape"));
    assert_eq!(save.shortcut(&store), Some("return"));

    // Presenting and dismissing are scalar and keep every node.
    let nodes = store.node_count();
    assert_eq!(
        dialog.op_present(),
        Operation::set_property(
            dialog.id(),
            PropertyRef::VISIBILITY,
            visibility_value(Visibility::Visible)
        )
    );
    assert_eq!(
        dialog.op_dismiss(),
        Operation::set_property(
            dialog.id(),
            PropertyRef::VISIBILITY,
            visibility_value(Visibility::Collapsed)
        )
    );
    dialog.present(&mut store).expect("present");
    assert!(dialog.is_presented(&store));
    assert_eq!(dialog.visibility(&store), Some(Visibility::Visible));
    dialog.dismiss(&mut store).expect("dismiss");
    assert!(!dialog.is_presented(&store));
    assert_eq!(dialog.visibility(&store), Some(Visibility::Collapsed));
    assert_eq!(store.node_count(), nodes);
    assert_eq!(
        store.children_of(dialog.id()),
        Some(&[cancel.id(), save.id()][..])
    );

    // `hidden` is not presented either; an absent visibility is.
    dialog
        .set_visibility(&mut store, Visibility::Hidden)
        .expect("hidden");
    assert!(!dialog.is_presented(&store));
    dialog.clear_visibility(&mut store).expect("absent");
    assert!(dialog.is_presented(&store));
    assert!(!Dialog::new(NodeId::new(404)).is_presented(&store));

    // `presented` replaces a visibility set earlier on the builder.
    assert_eq!(
        Dialog::builder(5)
            .visibility(Visibility::Hidden)
            .presented(true)
            .into_operation(),
        Operation::create_node(
            NodeId::new(5),
            TypeRef::DIALOG,
            None,
            None,
            [(
                PropertyRef::VISIBILITY,
                visibility_value(Visibility::Visible)
            )],
        )
    );
}

/// Invalid configuration: a second presented Dialog in one window, on every SDK path that
/// presents one.
#[test]
fn test_a_second_presented_dialog_in_a_window_is_refused() {
    let (mut store, surface) = surface_store();
    let first = Dialog::builder(2)
        .parent(surface)
        .create(&mut store)
        .expect("first dialog, presented because visibility is absent");
    assert!(first.is_presented(&store));

    // Created presented, with visibility absent or visible.
    assert_eq!(
        Dialog::builder(3).parent(surface).create(&mut store),
        Err(StoreError::DialogAlreadyPresented {
            node_id: NodeId::new(3),
            existing: first.id(),
        })
    );
    assert_eq!(
        refusal(
            Dialog::builder(3)
                .parent(surface)
                .presented(true)
                .create(&mut store)
        ),
        "dialog_already_presented"
    );
    assert!(!store.contains_node(NodeId::new(3)));

    // Created dismissed, then presented.
    let second = Dialog::builder(3)
        .parent(surface)
        .presented(false)
        .create(&mut store)
        .expect("a dismissed dialog may coexist");
    assert_eq!(
        second.present(&mut store),
        Err(StoreError::DialogAlreadyPresented {
            node_id: second.id(),
            existing: first.id(),
        })
    );
    assert_eq!(
        refusal(second.op_present().apply(&mut store)),
        "dialog_already_presented"
    );
    assert_eq!(
        refusal(second.clear_visibility(&mut store)),
        "dialog_already_presented"
    );
    assert!(!second.is_presented(&store));

    // One at a time: dismissing the first makes room for the second.
    first.dismiss(&mut store).expect("dismiss");
    second.present(&mut store).expect("present");
    assert_eq!(
        refusal(first.present(&mut store)),
        "dialog_already_presented"
    );

    // Another window presents its own.
    let other = Surface::builder(10).create(&mut store).expect("window");
    let elsewhere = Dialog::builder(11)
        .parent(other.id())
        .create(&mut store)
        .expect("a dialog of another window");
    assert!(elsewhere.is_presented(&store));
}

/// Invalid configuration: a dialog key outside a Dialog, on a widget that is not a Button, or
/// twice in one Dialog.
#[test]
fn test_dialog_keys_are_refused_outside_a_dialog_and_twice_in_one() {
    let (mut store, surface) = surface_store();
    let dialog = Dialog::builder(2)
        .parent(surface)
        .presented(false)
        .create(&mut store)
        .expect("dialog");
    Button::builder(3)
        .parent(dialog.id())
        .shortcut(Dialog::DEFAULT_SHORTCUT)
        .create(&mut store)
        .expect("default button");

    for key in [Dialog::DEFAULT_SHORTCUT, Dialog::CANCEL_SHORTCUT] {
        assert_eq!(
            Button::builder(4)
                .parent(surface)
                .shortcut(key)
                .create(&mut store),
            Err(StoreError::DialogShortcutOutsideDialog {
                node_id: NodeId::new(4),
                shortcut: key.to_string(),
            }),
            "{key} outside a Dialog"
        );
        assert_eq!(
            refusal(
                Toggle::checkbox(4)
                    .parent(dialog.id())
                    .shortcut(key)
                    .create(&mut store)
            ),
            "shortcut_not_admitted",
            "{key} on a Toggle inside a Dialog"
        );
    }
    assert_eq!(
        refusal(
            Button::builder(4)
                .parent(dialog.id())
                .shortcut(Dialog::DEFAULT_SHORTCUT)
                .create(&mut store)
        ),
        "duplicate_shortcut"
    );
    assert!(!store.contains_node(NodeId::new(4)));

    // The other key is free, and a Button outside keeps its ordinary shortcuts.
    Button::builder(4)
        .parent(dialog.id())
        .shortcut(Dialog::CANCEL_SHORTCUT)
        .create(&mut store)
        .expect("cancel button");
    let outside = Button::builder(5)
        .parent(surface)
        .shortcut("primary+s")
        .create(&mut store)
        .expect("ordinary shortcut");
    assert_eq!(
        refusal(outside.set_shortcut(&mut store, Dialog::CANCEL_SHORTCUT)),
        "dialog_shortcut_outside_dialog"
    );
    assert_eq!(outside.shortcut(&store), Some("primary+s"));
}

/// `SELECTION_CHANGED` from a ChoiceGroup, Select or Tabs is read as an `ItemId` or a page
/// `NodeId` and checked against the authoritative store; an invalid report never reaches a
/// typed handler.
#[test]
fn test_selection_events_are_read_and_checked_against_the_store() {
    use std::sync::{Arc, Mutex};

    let session = Session::new("selection-events");
    let group = ChoiceGroup::new(NodeId::new(2));
    let select = Select::new(NodeId::new(3));
    let tabs = Tabs::new(NodeId::new(4));
    session
        .transaction(|ui| {
            Surface::builder(1).create(ui)?;
            ChoiceGroup::builder(2)
                .parent(1)
                .choices(live_history())
                .selected(1u64)
                .create(ui)?;
            Select::builder(3)
                .parent(1)
                .choices(saved_views())
                .create(ui)?;
            Tabs::builder(4).parent(1).create(ui)?;
            Column::builder(5).parent(4).create(ui)?;
            Column::builder(6).parent(4).create(ui)?;
            Text::builder(7).parent(1).create(ui)?;
            Ok(())
        })
        .expect("build");
    let revision = session.current_revision();

    let history = Event::selection_changed(1, "e1", revision, group.id(), 2u64);
    let stale = Event::selection_changed(2, "e2", revision, group.id(), 99u64);
    let cleared = Event::selection_cleared(3, "e3", revision, group.id());
    let view = Event::selection_changed(4, "e4", revision, select.id(), 12u64);
    let second_page = Event::selection_changed(5, "e5", revision, tabs.id(), 6u64);
    let stranger = Event::selection_changed(6, "e6", revision, tabs.id(), 7u64);

    let chosen = ChoiceSelection {
        node: group.id(),
        item: ItemId::new(2),
        observed_revision: revision,
    };
    let paged = TabsPageSelection {
        node: tabs.id(),
        page: NodeId::new(6),
        observed_revision: revision,
    };
    assert_eq!(ChoiceSelection::from_event(&history), Some(chosen));
    assert_eq!(ChoiceSelection::from_event(&cleared), None);
    assert_eq!(
        ChoiceSelection::from_event(&Event::activate(7, "e7", revision, group.id())),
        None
    );
    assert_eq!(TabsPageSelection::from_event(&second_page), Some(paged));
    assert_eq!(TabsPageSelection::from_event(&cleared), None);

    session.with_store(|store| {
        assert_eq!(ChoiceSelection::read(store, &history), Ok(chosen));
        assert_eq!(
            ChoiceSelection::read(store, &view).map(|selection| selection.item),
            Ok(ItemId::new(12))
        );
        assert_eq!(
            ChoiceSelection::read(store, &stale),
            Err(StoreError::InvalidChoiceSelection {
                node_id: group.id(),
                reason: "the selection names ItemId 99, which is not among the node's items".into(),
            })
        );
        assert_eq!(
            ChoiceSelection::read(store, &cleared),
            Err(StoreError::InvalidChoiceSelection {
                node_id: group.id(),
                reason: "the selection must be an ItemId".into(),
            })
        );
        // A Tabs report is not a choice report, and the other way round.
        assert_eq!(
            ChoiceSelection::read(store, &second_page),
            Err(StoreError::InvalidChoiceSelection {
                node_id: tabs.id(),
                reason: "only a ChoiceGroup or Select reports a choice selection".into(),
            })
        );
        assert_eq!(
            TabsPageSelection::read(store, &history),
            Err(StoreError::InvalidChoiceSelection {
                node_id: group.id(),
                reason: "only a Tabs holds a page selection".into(),
            })
        );

        assert_eq!(TabsPageSelection::read(store, &second_page), Ok(paged));
        assert_eq!(
            TabsPageSelection::read(store, &stranger),
            Err(StoreError::InvalidChoiceSelection {
                node_id: tabs.id(),
                reason: "the selection names node 7, which is not a page of this Tabs".into(),
            })
        );
        let missing = Event::selection_changed(8, "e8", revision, 404u64, 1u64);
        assert_eq!(
            ChoiceSelection::read(store, &missing),
            Err(StoreError::NodeNotFound(NodeId::new(404)))
        );
        assert_eq!(
            TabsPageSelection::read(store, &missing),
            Err(StoreError::NodeNotFound(NodeId::new(404)))
        );
    });

    // Typed handlers receive only checked reports and commit the authoritative value.
    let choices_seen = Arc::new(Mutex::new(Vec::new()));
    let pages_seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&choices_seen);
    group.on_selection_changed(&session, move |ctx, selection| {
        ctx.transaction(|ui| group.set_selected(ui, selection.item).map(|_| ()))
            .expect("commit the choice");
        sink.lock().unwrap().push(selection);
    });
    let sink = Arc::clone(&choices_seen);
    select.on_selection_changed(&session, move |ctx, selection| {
        ctx.transaction(|ui| select.set_selected(ui, selection.item).map(|_| ()))
            .expect("commit the choice");
        sink.lock().unwrap().push(selection);
    });
    let sink = Arc::clone(&pages_seen);
    tabs.on_page_selected(&session, move |ctx, selection| {
        ctx.transaction(|ui| tabs.select_page(ui, selection.page))
            .expect("commit the page");
        sink.lock().unwrap().push(selection);
    });
    assert_eq!(session.handler_count(group.id(), SELECTION_CHANGED), 1);

    for event in [history, stale, cleared, view, second_page, stranger] {
        session.dispatch(event).expect("the event itself is valid");
    }
    assert_eq!(
        choices_seen
            .lock()
            .unwrap()
            .iter()
            .map(|selection| (selection.node, selection.item))
            .collect::<Vec<_>>(),
        vec![(group.id(), ItemId::new(2)), (select.id(), ItemId::new(12))]
    );
    assert_eq!(*pages_seen.lock().unwrap(), vec![paged]);
    session.with_store(|store| {
        assert_eq!(group.selected(store), Some(ItemId::new(2)));
        assert_eq!(select.selected(store), Some(ItemId::new(12)));
        assert_eq!(tabs.selected_page(store), Some(NodeId::new(6)));
    });
}
