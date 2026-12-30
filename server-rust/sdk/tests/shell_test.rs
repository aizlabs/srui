//! Tests for the standard `Menu` and `Toolbar` builders and the `icon` of a `Button` or `Toggle`
//! (§4 inv. 13, §7.2, §7.3, §7.4, §7.6, §7.7, §22.4, §23; PX-016-G02).
//!
//! Verifies that:
//! 1. A menu-bar `Menu` with a command, a check item, a separator and a submenu builds and
//!    commits, and a `Menu` under a `List`, `Table` or `Tree` is that collection's context menu.
//! 2. A `Toolbar` holds every admitted item kind, in order.
//! 3. `icon` is built, read, set and cleared on `Button` and `Toggle`, and every `Icon` value
//!    round-trips.
//! 4. Every invalid configuration surfaces as the store's own `StoreError`, with its conformance
//!    code, and leaves nothing behind.
//! 5. A menu item's or toolbar item's title, check mark, enabled state, shortcut and icon change
//!    in place through plain property operations.

use srui_sdk::*;
use srui_semantic_tree::{EnumToken, NodeId, PropertyRef, SemanticStore, TypeRef, Value};

fn refusal<T: std::fmt::Debug>(result: Result<T, StoreError>) -> &'static str {
    result
        .expect_err("the configuration must be refused")
        .conformance_code()
}

fn icon_value(icon: Icon) -> Value {
    Value::EnumToken(EnumToken::from(icon))
}

/// A store holding one window: a Surface without a parent, node 1.
fn surface_store() -> (SemanticStore, NodeId) {
    let mut store = SemanticStore::new();
    let surface = Surface::builder(1).create(&mut store).expect("surface");
    (store, surface.id())
}

/// Every value the registry's `Icon` enum defines, in id order, read from the registry tables
/// rather than restated here.
fn every_icon() -> Vec<Icon> {
    (1..)
        .map_while(|value_id| Icon::try_from(EnumToken::new(ICON_ENUM_ID, value_id)).ok())
        .collect()
}

/// Every node with its type, parent and ordered children: equal before and after means no node
/// was created, deleted, moved or reordered in between.
fn structure(store: &SemanticStore) -> Vec<(NodeId, TypeRef, Option<NodeId>, Vec<NodeId>)> {
    let mut pending = store.root_ids().to_vec();
    let mut out = Vec::new();
    while let Some(id) = pending.pop() {
        let node = store.get_node(id).expect("reachable node");
        pending.extend(node.ordered_children.iter().copied());
        out.push((
            id,
            node.node_type,
            node.parent_id,
            node.ordered_children.clone(),
        ));
    }
    out.sort_by_key(|entry| entry.0.get());
    out
}

#[test]
fn test_menu_and_toolbar_are_the_standard_node_types_26_and_27() {
    assert_eq!(Menu::NODE_TYPE, TypeRef::MENU);
    assert_eq!(Menu::NODE_TYPE, TypeRef::standard(26));
    assert_eq!(Toolbar::NODE_TYPE, TypeRef::TOOLBAR);
    assert_eq!(Toolbar::NODE_TYPE, TypeRef::standard(27));
    assert_eq!(ICON, PropertyRef::ICON);
    assert_eq!(EnumToken::from(Icon::Pause).enum_id, ICON_ENUM_ID);
}

/// A menu-bar menu holding one item of each kind is built by ordinary builders in one committed
/// transaction; the Menu's `label` is its title and its children are its items, in order.
#[test]
fn test_a_menu_bar_menu_with_a_command_a_check_item_a_separator_and_a_submenu_builds_and_commits() {
    let builder = Menu::builder(2).parent(1).label("View");
    assert_eq!(
        builder.clone().into_operation(),
        Operation::create_node(
            NodeId::new(2),
            TypeRef::MENU,
            Some(NodeId::new(1)),
            None,
            [(PropertyRef::LABEL, Value::String("View".into()))],
        )
    );

    let session = Session::new("menu-bar");
    let before = session.current_revision();
    let ops = session
        .transaction(|ui| {
            Surface::builder(1).label("Window").create(ui)?;
            let view = builder.clone().create(ui)?;
            Button::builder(3)
                .parent(view.id())
                .label("Refresh Now")
                .shortcut("primary+r")
                .create(ui)?;
            Toggle::builder(4)
                .parent(view.id())
                .label("Show Graphs")
                .value(true)
                .create(ui)?;
            Separator::builder(5).parent(view.id()).create(ui)?;
            let interval = Menu::builder(6)
                .parent(view.id())
                .label("Update Interval")
                .create(ui)?;
            Toggle::builder(7)
                .parent(interval.id())
                .label("1 second")
                .value(true)
                .create(ui)?;
            Toggle::builder(8)
                .parent(interval.id())
                .label("5 seconds")
                .value(false)
                .create(ui)?;
            Ok(ui.operations().to_vec())
        })
        .expect("the menu commits");

    assert_eq!(session.current_revision().get(), before.get() + 1);
    assert_eq!(ops.len(), 8, "one CREATE_NODE per node and nothing else");
    assert!(ops
        .iter()
        .all(|op| matches!(op, Operation::CreateNode { .. })));
    assert_eq!(ops[1], builder.into_operation());

    session.with_store(|store| {
        let view = Menu::from_store(store, NodeId::new(2)).expect("a Menu");
        assert_eq!(view.label(store), Some("View"));
        assert_eq!(view.placement(store), Some(MenuPlacement::MenuBar));
        assert_eq!(
            view.items(store),
            [3, 4, 5, 6].map(NodeId::new),
            "the items are the children, in order"
        );
        let kinds: Vec<TypeRef> = view
            .items(store)
            .iter()
            .map(|item| store.get_node(*item).expect("item").node_type)
            .collect();
        assert_eq!(
            kinds,
            [
                TypeRef::BUTTON,
                TypeRef::TOGGLE,
                TypeRef::SEPARATOR,
                TypeRef::MENU
            ]
        );
        assert!(kinds.iter().all(|kind| admits_menu_item(*kind)));

        let command = Button::new(NodeId::new(3));
        assert_eq!(command.label(store), Some("Refresh Now"));
        assert_eq!(command.shortcut(store), Some("primary+r"));
        assert_eq!(Toggle::new(NodeId::new(4)).value(store), Some(true));

        let interval = Menu::from_store(store, NodeId::new(6)).expect("a submenu");
        assert_eq!(interval.label(store), Some("Update Interval"));
        assert_eq!(interval.placement(store), Some(MenuPlacement::Submenu));
        assert_eq!(interval.items(store), [7, 8].map(NodeId::new));

        // A Menu is not another widget, and an absent node has no placement and no items.
        assert!(Toolbar::from_store(store, view.id()).is_none());
        let absent = Menu::new(NodeId::new(404));
        assert_eq!(absent.placement(store), None);
        assert!(absent.items(store).is_empty());
    });
}

/// The shared properties: a Menu and a Toolbar read, set and clear `label`, `enabled`,
/// `visibility` and `accessible_description` like every other widget.
#[test]
fn test_menu_and_toolbar_expose_the_shared_properties() {
    let (mut store, surface) = surface_store();
    let menu = Menu::builder(2)
        .parent(surface)
        .label("Process")
        .enabled(false)
        .visibility(Visibility::Hidden)
        .accessible_description("Commands for the selected process")
        .create(&mut store)
        .expect("menu");
    assert_eq!(menu.label(&store), Some("Process"));
    assert_eq!(menu.enabled(&store), Some(false));
    assert_eq!(menu.visibility(&store), Some(Visibility::Hidden));
    assert_eq!(
        menu.accessible_description(&store),
        Some("Commands for the selected process")
    );
    menu.set_label(&mut store, "Processes").expect("title");
    menu.set_enabled(&mut store, true).expect("enabled");
    menu.clear_visibility(&mut store).expect("visibility");
    menu.clear_accessible_description(&mut store)
        .expect("description");
    assert_eq!(menu.label(&store), Some("Processes"));
    assert!(menu.is_enabled(&store));
    assert_eq!(menu.visibility(&store), None);
    assert_eq!(menu.accessible_description(&store), None);
    assert_eq!(
        menu.op_set_label("View"),
        Operation::set_property(menu.id(), PropertyRef::LABEL, "View")
    );

    let toolbar = Toolbar::builder(3)
        .parent(surface)
        .label("Main toolbar")
        .accessible_description("Update and view controls")
        .enabled(true)
        .visibility(Visibility::Visible)
        .create(&mut store)
        .expect("toolbar");
    assert_eq!(toolbar.label(&store), Some("Main toolbar"));
    assert_eq!(
        toolbar.accessible_description(&store),
        Some("Update and view controls")
    );
    assert_eq!(toolbar.enabled(&store), Some(true));
    assert_eq!(toolbar.visibility(&store), Some(Visibility::Visible));
    toolbar
        .set_visibility(&mut store, Visibility::Collapsed)
        .expect("collapse");
    toolbar.set_enabled(&mut store, false).expect("disable");
    assert_eq!(toolbar.visibility(&store), Some(Visibility::Collapsed));
    assert!(!toolbar.is_enabled(&store));
    assert!(toolbar.items(&store).is_empty());
}

/// A `Menu` under a `List`, `Table` or `Tree` is that collection's context menu, at most one.
#[test]
fn test_a_context_menu_on_a_table_and_at_most_one_per_collection() {
    let (mut store, surface) = surface_store();
    let table = Table::builder(2)
        .parent(surface)
        .create(&mut store)
        .expect("table");
    let menu = Menu::builder(3)
        .parent(table.id())
        .label("Row actions")
        .create(&mut store)
        .expect("context menu");
    let tag = Button::builder(4)
        .parent(menu.id())
        .label("Tag")
        .create(&mut store)
        .expect("command");
    Separator::builder(5)
        .parent(menu.id())
        .create(&mut store)
        .expect("separator");
    let terminate = Button::builder(6)
        .parent(menu.id())
        .label("Terminate…")
        .role(ActionRole::Destructive)
        .create(&mut store)
        .expect("command");

    assert_eq!(menu.placement(&store), Some(MenuPlacement::Context));
    assert!(is_context_menu_host(Table::NODE_TYPE));
    assert_eq!(store.children_of(table.id()), Some(&[menu.id()][..]));
    assert_eq!(
        menu.items(&store),
        [tag.id(), NodeId::new(5), terminate.id()]
    );

    // Invalid configuration: a second context menu on the same collection.
    let nodes = store.node_count();
    assert_eq!(
        Menu::builder(7).parent(table.id()).create(&mut store),
        Err(StoreError::ContextMenuAlreadyAttached {
            node_id: NodeId::new(7),
            existing: menu.id(),
            host: table.id(),
        })
    );
    assert_eq!(
        refusal(Menu::builder(7).parent(table.id()).create(&mut store)),
        "context_menu_already_attached"
    );
    assert_eq!(
        refusal(
            Menu::builder(7)
                .parent(table.id())
                .into_operation()
                .apply(&mut store)
        ),
        "context_menu_already_attached"
    );
    assert_eq!(store.node_count(), nodes);
    assert!(!store.contains_node(NodeId::new(7)));

    // A List and a Tree host one each too; a submenu of the context menu is not a second one.
    let list = List::builder(10)
        .parent(surface)
        .create(&mut store)
        .expect("list");
    let tree = Tree::builder(11)
        .parent(surface)
        .create(&mut store)
        .expect("tree");
    for (id, host) in [(12, list.id()), (13, tree.id())] {
        let hosted = Menu::builder(id)
            .parent(host)
            .create(&mut store)
            .expect("context menu");
        assert_eq!(hosted.placement(&store), Some(MenuPlacement::Context));
    }
    let more = Menu::builder(14)
        .parent(menu.id())
        .label("More")
        .create(&mut store)
        .expect("submenu of a context menu");
    assert_eq!(more.placement(&store), Some(MenuPlacement::Submenu));

    // Once the first is gone the collection takes another.
    menu.delete(&mut store).expect("delete");
    Menu::builder(7)
        .parent(table.id())
        .create(&mut store)
        .expect("a replacement context menu");
}

/// A Toolbar holds every admitted item kind, in child order, with a search `TextInput` and a
/// `Spacer` as the flexible space.
#[test]
fn test_a_toolbar_with_every_admitted_item_kind_builds_and_commits() {
    let modes = || vec![Choice::new(1u64, "Live"), Choice::new(2u64, "History")];
    let views = || vec![Choice::new(10u64, "Default"), Choice::new(11u64, "Busy")];

    let session = Session::new("toolbar");
    let ops = session
        .transaction(|ui| {
            Surface::builder(1).create(ui)?;
            let toolbar = Toolbar::builder(2)
                .parent(1)
                .label("Main toolbar")
                .create(ui)?;
            Button::builder(3)
                .parent(toolbar.id())
                .label("Pause")
                .icon(Icon::Pause)
                .create(ui)?;
            Toggle::builder(4)
                .parent(toolbar.id())
                .label("Inspector")
                .icon(Icon::TrailingSidebar)
                .value(false)
                .create(ui)?;
            ChoiceGroup::builder(5)
                .parent(toolbar.id())
                .label("Mode")
                .choices(modes())
                .selected(1u64)
                .create(ui)?;
            Spacer::builder(6).parent(toolbar.id()).create(ui)?;
            Select::builder(7)
                .parent(toolbar.id())
                .label("Saved view")
                .choices(views())
                .selected(10u64)
                .create(ui)?;
            TextInput::builder(8)
                .parent(toolbar.id())
                .role(InputRole::Search)
                .placeholder("Filter")
                .shortcut("primary+alt+f")
                .create(ui)?;
            Ok(ui.operations().to_vec())
        })
        .expect("the toolbar commits");
    assert_eq!(ops.len(), 8);
    assert!(ops
        .iter()
        .all(|op| matches!(op, Operation::CreateNode { .. })));

    session.with_store(|store| {
        let toolbar = Toolbar::from_store(store, NodeId::new(2)).expect("a Toolbar");
        assert_eq!(toolbar.label(store), Some("Main toolbar"));
        assert_eq!(toolbar.items(store), [3, 4, 5, 6, 7, 8].map(NodeId::new));
        let kinds: Vec<TypeRef> = toolbar
            .items(store)
            .iter()
            .map(|item| store.get_node(*item).expect("item").node_type)
            .collect();
        assert_eq!(
            kinds,
            [
                TypeRef::BUTTON,
                TypeRef::TOGGLE,
                TypeRef::CHOICE_GROUP,
                TypeRef::SPACER,
                TypeRef::SELECT,
                TypeRef::TEXT_INPUT,
            ]
        );
        for item in toolbar.items(store) {
            let node = store.get_node(*item).expect("item");
            assert!(admits_toolbar_item(
                node.node_type,
                node.get_property(PropertyRef::ROLE)
            ));
        }
        assert_eq!(Button::new(NodeId::new(3)).icon(store), Some(Icon::Pause));
        assert_eq!(
            Toggle::new(NodeId::new(4)).icon(store),
            Some(Icon::TrailingSidebar)
        );
        assert_eq!(
            ChoiceGroup::new(NodeId::new(5)).selected(store),
            Some(ItemId::new(1))
        );
        assert_eq!(Select::new(NodeId::new(7)).choices(store), views());
        let search = TextInput::new(NodeId::new(8));
        assert_eq!(search.role(store), Some(InputRole::Search));
        assert_eq!(search.placeholder(store), Some("Filter"));
        assert_eq!(search.shortcut(store), Some("primary+alt+f"));
    });
}

/// `icon` on a Button and a Toggle: the builder emits it, the handle reads, sets and clears it,
/// and the `op_*` forms are plain property operations.
#[test]
fn test_icon_builder_set_and_clear_on_button_and_toggle() {
    let (mut store, surface) = surface_store();

    let builder = Button::builder(2)
        .parent(surface)
        .label("Pause")
        .icon(Icon::Pause);
    assert_eq!(
        builder.clone().into_operation(),
        Operation::create_node(
            NodeId::new(2),
            TypeRef::BUTTON,
            Some(surface),
            None,
            [
                (PropertyRef::LABEL, Value::String("Pause".into())),
                (PropertyRef::ICON, icon_value(Icon::Pause)),
            ],
        )
    );
    let button = builder.create(&mut store).expect("button");
    let toggle = Toggle::builder(3)
        .parent(surface)
        .label("Graphs")
        .icon(Icon::TopPane)
        .value(true)
        .create(&mut store)
        .expect("toggle");

    // The icon stands in for the title; the label stays, as the accessible name.
    assert_eq!(button.icon(&store), Some(Icon::Pause));
    assert_eq!(button.label(&store), Some("Pause"));
    assert_eq!(Button::get_icon(&store, button.id()), Some(Icon::Pause));
    assert_eq!(
        Button::icon_of(store.get_node(button.id()).expect("node")),
        Some(Icon::Pause)
    );
    assert_eq!(toggle.icon(&store), Some(Icon::TopPane));
    assert_eq!(Toggle::get_icon(&store, toggle.id()), Some(Icon::TopPane));
    assert_eq!(
        Toggle::icon_of(store.get_node(toggle.id()).expect("node")),
        Some(Icon::TopPane)
    );

    // SET and CLEAR through the typed handle and the operation forms.
    assert_eq!(
        button.set_icon(&mut store, Icon::Resume),
        Ok(Some(icon_value(Icon::Pause))),
        "the previous icon is returned"
    );
    assert_eq!(button.icon(&store), Some(Icon::Resume));
    assert_eq!(
        button.op_set_icon(Icon::Refresh),
        Operation::set_property(button.id(), PropertyRef::ICON, icon_value(Icon::Refresh))
    );
    assert_eq!(
        Button::op_set_icon_for(button.id(), Icon::Refresh),
        button.op_set_icon(Icon::Refresh)
    );
    assert_eq!(
        button.op_clear_icon(),
        Operation::clear_property(button.id(), PropertyRef::ICON)
    );
    button.clear_icon(&mut store).expect("clear");
    assert_eq!(button.icon(&store), None);
    assert_eq!(button.label(&store), Some("Pause"));

    Toggle::set_icon_for(&mut store, toggle.id(), Icon::TrailingSidebar).expect("set");
    assert_eq!(toggle.icon(&store), Some(Icon::TrailingSidebar));
    assert_eq!(
        toggle.op_set_icon(Icon::Info),
        Operation::set_property(toggle.id(), PropertyRef::ICON, icon_value(Icon::Info))
    );
    assert_eq!(
        toggle.op_clear_icon(),
        Operation::clear_property(toggle.id(), PropertyRef::ICON)
    );
    toggle.op_clear_icon().apply(&mut store).expect("clear");
    assert_eq!(toggle.icon(&store), None);
    assert_eq!(toggle.value(&store), Some(true));
}

/// Every value of the registry's `Icon` enum is built and set on both admitted types and read
/// back as itself.
#[test]
fn test_every_icon_value_round_trips() {
    let icons = every_icon();
    assert_eq!(icons.len(), 13, "the Icon enum defines thirteen values");
    assert_eq!(icons.first(), Some(&Icon::Pause));
    assert_eq!(icons.last(), Some(&Icon::DisclosureClosed));

    let (mut store, surface) = surface_store();
    let setter = Button::builder(2)
        .parent(surface)
        .create(&mut store)
        .expect("button");
    let switch = Toggle::builder(3)
        .parent(surface)
        .create(&mut store)
        .expect("toggle");

    for (index, icon) in icons.iter().copied().enumerate() {
        // The value is the one the shared rules parse, and they agree on what it names.
        assert_eq!(parse_icon(&icon_value(icon)), Ok(icon));

        let id = 100 + 2 * index as u64;
        let button = Button::builder(id)
            .parent(surface)
            .icon(icon)
            .create(&mut store)
            .expect("button with an icon");
        let toggle = Toggle::builder(id + 1)
            .parent(surface)
            .icon(icon)
            .create(&mut store)
            .expect("toggle with an icon");
        assert_eq!(button.icon(&store), Some(icon), "{icon:?} on a Button");
        assert_eq!(toggle.icon(&store), Some(icon), "{icon:?} on a Toggle");

        setter.set_icon(&mut store, icon).expect("set");
        switch
            .op_set_icon(icon)
            .apply(&mut store)
            .expect("apply the operation");
        assert_eq!(setter.icon(&store), Some(icon));
        assert_eq!(switch.icon(&store), Some(icon));
    }
}

/// Invalid configuration: an `icon` on a node type that does not admit one, or a raw value
/// outside `Icon` on one that does.
#[test]
fn test_an_icon_on_a_text_and_a_value_outside_icon_are_refused() {
    let (mut store, surface) = surface_store();
    assert!(admits_icon(Button::NODE_TYPE) && admits_icon(Toggle::NODE_TYPE));
    assert!(!admits_icon(Text::NODE_TYPE));

    assert_eq!(
        Text::builder(2)
            .parent(surface)
            .property(PropertyRef::ICON, icon_value(Icon::Info))
            .create(&mut store),
        Err(StoreError::IconNotAdmitted {
            node_id: NodeId::new(2),
            node_type: TypeRef::TEXT,
        })
    );
    assert!(!store.contains_node(NodeId::new(2)));
    let text = Text::builder(2)
        .parent(surface)
        .create(&mut store)
        .expect("text");
    assert_eq!(
        refusal(store.set_property(text.id(), PropertyRef::ICON, icon_value(Icon::Info))),
        "icon_not_admitted"
    );
    // The typed setter of an admitted type, aimed at a node that is not one.
    assert_eq!(
        refusal(Button::set_icon_for(&mut store, text.id(), Icon::Info)),
        "icon_not_admitted"
    );
    assert_eq!(
        refusal(Button::op_set_icon_for(text.id(), Icon::Info).apply(&mut store)),
        "icon_not_admitted"
    );
    assert!(!store
        .get_node(text.id())
        .expect("text")
        .has_property(PropertyRef::ICON));

    // A value outside Icon never reaches a Button: not a string, not another enum's token, not
    // an id past the last value.
    let button = Button::builder(3)
        .parent(surface)
        .icon(Icon::Tag)
        .create(&mut store)
        .expect("button");
    let past_the_end = every_icon().len() as u32 + 1;
    for value in [
        Value::String("pause".into()),
        Value::EnumToken(EnumToken::from(Visibility::Visible)),
        Value::EnumToken(EnumToken::new(ICON_ENUM_ID, past_the_end)),
        Value::EnumToken(EnumToken::new(ICON_ENUM_ID, 0)),
    ] {
        assert_eq!(
            refusal(store.set_property(button.id(), PropertyRef::ICON, value.clone())),
            "invalid_icon",
            "{value:?}"
        );
        assert_eq!(
            refusal(
                Button::builder(4)
                    .parent(surface)
                    .property(PropertyRef::ICON, value)
                    .create(&mut store)
            ),
            "invalid_icon"
        );
    }
    assert_eq!(button.icon(&store), Some(Icon::Tag));
    assert!(!store.contains_node(NodeId::new(4)));
}

/// Invalid configuration: a Toolbar anywhere but directly under a window's Surface, and a
/// second Toolbar in one window.
#[test]
fn test_a_second_toolbar_and_a_toolbar_outside_a_window_surface_are_refused() {
    let (mut store, surface) = surface_store();
    let row = Row::builder(2)
        .parent(surface)
        .create(&mut store)
        .expect("row");
    let nested = Surface::builder(3)
        .parent(row.id())
        .create(&mut store)
        .expect("a Surface that has a parent");

    assert_eq!(
        Toolbar::builder(4).parent(row.id()).create(&mut store),
        Err(StoreError::ToolbarPlacementNotAdmitted {
            node_id: NodeId::new(4),
            parent: Some(row.id()),
        })
    );
    assert_eq!(
        refusal(Toolbar::builder(4).parent(nested.id()).create(&mut store)),
        "toolbar_placement_not_admitted",
        "only a Surface without a parent owns a window"
    );
    assert_eq!(
        refusal(Toolbar::builder(4).create(&mut store)),
        "toolbar_placement_not_admitted",
        "a Toolbar is never a root"
    );
    assert!(!store.contains_node(NodeId::new(4)));

    let toolbar = Toolbar::builder(4)
        .parent(surface)
        .create(&mut store)
        .expect("the window's toolbar");
    assert_eq!(
        Toolbar::builder(5).parent(surface).create(&mut store),
        Err(StoreError::ToolbarAlreadyPresent {
            node_id: NodeId::new(5),
            existing: toolbar.id(),
        })
    );
    assert_eq!(
        refusal(
            Toolbar::builder(5)
                .parent(surface)
                .into_operation()
                .apply(&mut store)
        ),
        "toolbar_already_present"
    );
    assert!(!store.contains_node(NodeId::new(5)));

    // Another window has its own, and the first window takes a new one once its own is gone.
    let other = Surface::builder(10).create(&mut store).expect("window");
    Toolbar::builder(11)
        .parent(other.id())
        .create(&mut store)
        .expect("the toolbar of another window");
    toolbar.delete(&mut store).expect("delete");
    Toolbar::builder(5)
        .parent(surface)
        .create(&mut store)
        .expect("a replacement toolbar");
}

/// Invalid configuration: a Menu whose parent places it nowhere.
#[test]
fn test_a_menu_under_a_row_or_without_a_parent_is_refused() {
    let (mut store, surface) = surface_store();
    let row = Row::builder(2)
        .parent(surface)
        .create(&mut store)
        .expect("row");
    let nested = Surface::builder(3)
        .parent(row.id())
        .create(&mut store)
        .expect("a Surface that has a parent");
    let toolbar = Toolbar::builder(4)
        .parent(surface)
        .create(&mut store)
        .expect("toolbar");

    assert_eq!(
        Menu::builder(5).parent(row.id()).create(&mut store),
        Err(StoreError::MenuPlacementNotAdmitted {
            node_id: NodeId::new(5),
            parent: Some(row.id()),
        })
    );
    assert_eq!(
        Menu::builder(5).create(&mut store),
        Err(StoreError::MenuPlacementNotAdmitted {
            node_id: NodeId::new(5),
            parent: None,
        })
    );
    assert_eq!(
        refusal(Menu::builder(5).parent(nested.id()).create(&mut store)),
        "menu_placement_not_admitted",
        "only a Surface without a parent has a menu bar"
    );
    assert_eq!(
        refusal(Menu::builder(5).parent(toolbar.id()).create(&mut store)),
        "menu_placement_not_admitted",
        "a Toolbar places no Menu"
    );
    assert!(!store.contains_node(NodeId::new(5)));

    // The same parent types the shared rule names, and no other, place one.
    assert_eq!(
        menu_placement(Surface::NODE_TYPE, true),
        Some(MenuPlacement::MenuBar)
    );
    assert_eq!(menu_placement(Surface::NODE_TYPE, false), None);
    assert_eq!(menu_placement(Row::NODE_TYPE, true), None);

    // A window has as many menu-bar menus as it likes.
    for id in [5, 6, 7] {
        let menu = Menu::builder(id)
            .parent(surface)
            .create(&mut store)
            .expect("a menu-bar menu");
        assert_eq!(menu.placement(&store), Some(MenuPlacement::MenuBar));
    }
}

/// Invalid configuration: a child that is not an item of its Menu or Toolbar, at creation and
/// when a toolbar `TextInput` would stop being a search field.
#[test]
fn test_a_node_that_is_not_an_item_is_refused_in_a_menu_and_in_a_toolbar() {
    let (mut store, surface) = surface_store();
    let menu = Menu::builder(2)
        .parent(surface)
        .create(&mut store)
        .expect("menu");
    let toolbar = Toolbar::builder(3)
        .parent(surface)
        .create(&mut store)
        .expect("toolbar");

    // A Text is an item of neither.
    assert_eq!(
        Text::builder(4)
            .parent(menu.id())
            .text("About")
            .create(&mut store),
        Err(StoreError::MenuItemNotAdmitted {
            node_id: NodeId::new(4),
            node_type: TypeRef::TEXT,
            menu: menu.id(),
        })
    );
    assert_eq!(
        Text::builder(4)
            .parent(toolbar.id())
            .text("Status")
            .create(&mut store),
        Err(StoreError::ToolbarItemNotAdmitted {
            node_id: NodeId::new(4),
            node_type: TypeRef::TEXT,
            toolbar: toolbar.id(),
        })
    );
    // Each strip refuses what only the other holds.
    assert_eq!(
        refusal(
            Separator::builder(4)
                .parent(toolbar.id())
                .create(&mut store)
        ),
        "toolbar_item_not_admitted"
    );
    assert_eq!(
        refusal(Spacer::builder(4).parent(menu.id()).create(&mut store)),
        "menu_item_not_admitted"
    );
    assert_eq!(
        refusal(
            TextInput::builder(4)
                .parent(menu.id())
                .role(InputRole::Search)
                .create(&mut store)
        ),
        "menu_item_not_admitted"
    );

    // A TextInput is a toolbar item only as a search field.
    assert_eq!(
        refusal(
            TextInput::builder(4)
                .parent(toolbar.id())
                .role(InputRole::Plain)
                .create(&mut store)
        ),
        "toolbar_item_not_admitted",
        "a plain-role TextInput"
    );
    assert_eq!(
        refusal(
            TextInput::builder(4)
                .parent(toolbar.id())
                .create(&mut store)
        ),
        "toolbar_item_not_admitted",
        "a TextInput with no role"
    );
    assert!(!store.contains_node(NodeId::new(4)));

    let search = TextInput::builder(4)
        .parent(toolbar.id())
        .role(InputRole::Search)
        .create(&mut store)
        .expect("a search field");
    assert_eq!(
        search.clear_role(&mut store),
        Err(StoreError::ToolbarItemNotAdmitted {
            node_id: search.id(),
            node_type: TypeRef::TEXT_INPUT,
            toolbar: toolbar.id(),
        }),
        "clearing the role of a toolbar TextInput"
    );
    assert_eq!(
        refusal(search.set_role(&mut store, InputRole::Plain)),
        "toolbar_item_not_admitted"
    );
    assert_eq!(
        refusal(search.op_clear_role().apply(&mut store)),
        "toolbar_item_not_admitted"
    );
    assert_eq!(search.role(&store), Some(InputRole::Search));
    // Outside a toolbar the same field is free to change its role.
    let content = TextInput::builder(5)
        .parent(surface)
        .role(InputRole::Search)
        .create(&mut store)
        .expect("a content search field");
    content.clear_role(&mut store).expect("clear");
    assert_eq!(content.role(&store), None);
}

/// A refused item discards the whole transaction: nothing of it is committed (§12.1).
#[test]
fn test_a_refused_shell_node_discards_its_whole_transaction() {
    let session = Session::new("refusals");
    session
        .transaction(|ui| {
            Surface::builder(1).create(ui)?;
            Toolbar::builder(2).parent(1).create(ui)?;
            Ok(())
        })
        .expect("build");
    let revision = session.current_revision();

    let refused = session.transaction(|ui| {
        Button::builder(3).parent(2).label("Refresh").create(ui)?;
        Toolbar::builder(4).parent(1).create(ui)?;
        Ok(())
    });
    match refused {
        Err(SdkError::Store(error)) => {
            assert_eq!(error.conformance_code(), "toolbar_already_present");
            assert_eq!(
                error,
                StoreError::ToolbarAlreadyPresent {
                    node_id: NodeId::new(4),
                    existing: NodeId::new(2),
                }
            );
        }
        other => panic!("expected a refused toolbar, got {other:?}"),
    }
    assert_eq!(session.current_revision(), revision);
    assert!(
        !session.contains_node(3),
        "the valid Button of the refused transaction is not committed either"
    );
    session.with_store(|store| assert!(Toolbar::new(NodeId::new(2)).items(store).is_empty()));
}

/// A menu item's title, enabled state, check mark and shortcut, and a toolbar item's title and
/// icon, change in place: each is one plain property operation and no node is created, deleted,
/// moved or reordered (§23).
#[test]
fn test_menu_and_toolbar_items_update_in_place_through_plain_property_operations() {
    let session = Session::new("in-place");
    session
        .transaction(|ui| {
            Surface::builder(1).create(ui)?;
            Toolbar::builder(2).parent(1).create(ui)?;
            Button::builder(3)
                .parent(2)
                .label("Pause")
                .icon(Icon::Pause)
                .create(ui)?;
            Menu::builder(4).parent(1).label("View").create(ui)?;
            Button::builder(5)
                .parent(4)
                .label("Pause Updates")
                .shortcut("primary+alt+p")
                .create(ui)?;
            Toggle::builder(6)
                .parent(4)
                .label("Show Graphs")
                .value(true)
                .create(ui)?;
            Ok(())
        })
        .expect("build");
    let before = session.with_store(structure);
    let revision = session.current_revision();

    let tool = Button::new(NodeId::new(3));
    let command = Button::new(NodeId::new(5));
    let check = Toggle::new(NodeId::new(6));
    let ops = session
        .transaction(|ui| {
            command.set_label(ui, "Resume Updates")?;
            command.set_enabled(ui, false)?;
            command.set_shortcut(ui, "primary+alt+r")?;
            check.set_value(ui, false)?;
            check.set_label(ui, "Graphs")?;
            tool.set_label(ui, "Resume")?;
            tool.set_icon(ui, Icon::Resume)?;
            Ok(ui.operations().to_vec())
        })
        .expect("the updates commit");

    assert_eq!(
        ops,
        vec![
            Operation::set_property(command.id(), PropertyRef::LABEL, "Resume Updates"),
            Operation::set_property(command.id(), PropertyRef::ENABLED, false),
            Operation::set_property(command.id(), PropertyRef::SHORTCUT, "primary+alt+r"),
            Operation::set_property(check.id(), PropertyRef::VALUE, false),
            Operation::set_property(check.id(), PropertyRef::LABEL, "Graphs"),
            Operation::set_property(tool.id(), PropertyRef::LABEL, "Resume"),
            Operation::set_property(tool.id(), PropertyRef::ICON, icon_value(Icon::Resume)),
        ]
    );
    // The operation forms are the same operations.
    assert_eq!(command.op_set_label("Resume Updates"), ops[0]);
    assert_eq!(command.op_set_enabled(false), ops[1]);
    assert_eq!(command.op_set_shortcut("primary+alt+r"), ops[2]);
    assert_eq!(check.op_set_value(false), ops[3]);
    assert_eq!(tool.op_set_icon(Icon::Resume), ops[6]);

    assert_eq!(session.current_revision().get(), revision.get() + 1);
    assert_eq!(session.with_store(structure), before);
    session.with_store(|store| {
        assert_eq!(command.label(store), Some("Resume Updates"));
        assert!(!command.is_enabled(store));
        assert_eq!(command.shortcut(store), Some("primary+alt+r"));
        assert_eq!(check.value(store), Some(false));
        assert_eq!(tool.label(store), Some("Resume"));
        assert_eq!(tool.icon(store), Some(Icon::Resume));
    });

    // A shortcut stays unique within the window across the menu and the toolbar (§7.7).
    let duplicate = session.transaction(|ui| tool.set_shortcut(ui, "primary+alt+r").map(|_| ()));
    match duplicate {
        Err(SdkError::Store(error)) => {
            assert_eq!(error.conformance_code(), "duplicate_shortcut")
        }
        other => panic!("expected a refused duplicate shortcut, got {other:?}"),
    }
    session.with_store(|store| assert_eq!(tool.shortcut(store), None));
}
