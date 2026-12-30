//! Store and decode rules for the standard `Menu` and `Toolbar` containers and the `icon`
//! property (PX-016-G02).
//!
//! Implements: §4 inv. 13 (a Menu or Toolbar where no placement applies, a child neither holds
//! as an item, a second Toolbar or context Menu, an `icon` on another node type and a value
//! outside `Icon` all fail explicitly), §7.2/§7.3 (Menu and Toolbar, standard tier), §7.6 (the
//! items are ordinary nodes; no new event) and §12.1 (a refused operation discards its
//! transaction). Suites 1, 2 and 9 of §32 run this file; the cross-language parity vectors are
//! suite 1 vectors 138–167 and the malformed vectors `malformed_icon_unknown_value.bin` and
//! `malformed_menu_without_placement.bin`.

use srui_protocol::framing::decode_framed;
use srui_semantic_tree::*;
use std::path::Path;

const SURFACE: NodeId = NodeId::new(1);
const COLUMN: NodeId = NodeId::new(2);
const TABLE: NodeId = NodeId::new(5);
const TOOLBAR: NodeId = NodeId::new(10);
const MENU: NodeId = NodeId::new(20);

fn id(n: u64) -> NodeId {
    NodeId::new(n)
}

fn role(role: StandardInputRole) -> (PropertyRef, Value) {
    (PropertyRef::ROLE, Value::EnumToken(EnumToken::from(role)))
}

fn icon(icon: StandardIcon) -> (PropertyRef, Value) {
    (PropertyRef::ICON, Value::EnumToken(EnumToken::from(icon)))
}

fn create(
    store: &mut SemanticStore,
    node: u64,
    node_type: TypeRef,
    parent: Option<NodeId>,
    properties: Vec<(PropertyRef, Value)>,
) -> Result<(), StoreError> {
    store.create_node(id(node), node_type, parent, None, properties)
}

/// A window: a root Surface holding a Column and, in it, a Table.
fn window() -> SemanticStore {
    let mut store = SemanticStore::new();
    create(&mut store, 1, TypeRef::SURFACE, None, vec![]).unwrap();
    create(&mut store, 2, TypeRef::COLUMN, Some(SURFACE), vec![]).unwrap();
    create(&mut store, 5, TypeRef::TABLE, Some(COLUMN), vec![]).unwrap();
    store
}

/// A window with a Toolbar and a menu-bar Menu.
fn shell() -> SemanticStore {
    let mut store = window();
    create(&mut store, 10, TypeRef::TOOLBAR, Some(SURFACE), vec![]).unwrap();
    create(&mut store, 20, TypeRef::MENU, Some(SURFACE), vec![]).unwrap();
    store
}

fn code(result: Result<impl std::fmt::Debug, StoreError>) -> &'static str {
    result
        .expect_err("operation must be refused")
        .conformance_code()
}

fn every_type() -> impl Iterator<Item = (TypeRef, &'static str)> {
    STANDARD_NODE_TYPES
        .iter()
        .map(|(local, name)| (TypeRef::standard(*local), *name))
}

#[test]
fn a_menu_is_placed_by_its_parent_and_refused_where_no_placement_applies() {
    for (parent_type, name) in every_type() {
        // The parent as a child of the Column, where every type but Menu and Toolbar may stand.
        let mut store = shell();
        let parent = match name {
            "Surface" => SURFACE,
            "Menu" => MENU,
            "Toolbar" => TOOLBAR,
            "Table" => TABLE,
            _ => {
                create(&mut store, 30, parent_type, Some(COLUMN), vec![]).unwrap();
                id(30)
            }
        };
        let result = create(&mut store, 40, TypeRef::MENU, Some(parent), vec![]);
        match name {
            // Menu bar, submenu, context menu.
            "Surface" | "Menu" | "List" | "Table" | "Tree" => {
                result.unwrap_or_else(|e| panic!("Menu under {name}: {e}"));
                assert_eq!(store.parent_of(id(40)), Some(Some(parent)), "{name}");
            }
            _ => {
                assert_eq!(code(result), "menu_placement_not_admitted", "{name}");
                assert!(!store.contains_node(id(40)), "{name}");
            }
        }
    }

    // No parent at all, and a Surface that itself has a parent, own no menu bar.
    let mut store = window();
    let root = create(&mut store, 40, TypeRef::MENU, None, vec![]);
    assert_eq!(
        root.unwrap_err(),
        StoreError::MenuPlacementNotAdmitted {
            node_id: id(40),
            parent: None
        }
    );
    create(&mut store, 3, TypeRef::SURFACE, Some(COLUMN), vec![]).unwrap();
    assert_eq!(
        create(&mut store, 41, TypeRef::MENU, Some(id(3)), vec![]).unwrap_err(),
        StoreError::MenuPlacementNotAdmitted {
            node_id: id(41),
            parent: Some(id(3))
        }
    );
    // A second root Surface is another window with a menu bar of its own.
    create(&mut store, 100, TypeRef::SURFACE, None, vec![]).unwrap();
    create(&mut store, 101, TypeRef::MENU, Some(id(100)), vec![]).unwrap();
    create(&mut store, 102, TypeRef::MENU, Some(id(100)), vec![]).unwrap();
}

#[test]
fn a_menu_holds_only_buttons_toggles_separators_and_menus() {
    for (node_type, name) in every_type() {
        let mut store = shell();
        let result = create(&mut store, 40, node_type, Some(MENU), vec![]);
        match name {
            "Button" | "Toggle" | "Separator" | "Menu" => {
                result.unwrap_or_else(|e| panic!("{name} in a Menu: {e}"))
            }
            // A Toolbar is refused by its own placement, checked before the Menu's item rule.
            "Toolbar" => assert_eq!(code(result), "toolbar_placement_not_admitted"),
            _ => assert_eq!(
                result.unwrap_err(),
                StoreError::MenuItemNotAdmitted {
                    node_id: id(40),
                    node_type,
                    menu: MENU
                },
                "{name}"
            ),
        }
    }
    // A submenu and a context menu hold the same item kinds.
    let mut store = shell();
    create(&mut store, 24, TypeRef::MENU, Some(MENU), vec![]).unwrap();
    create(&mut store, 50, TypeRef::MENU, Some(TABLE), vec![]).unwrap();
    for (menu, next) in [(id(24), 240), (id(50), 500)] {
        create(&mut store, next, TypeRef::TOGGLE, Some(menu), vec![]).unwrap();
        assert_eq!(
            code(create(
                &mut store,
                next + 1,
                TypeRef::TEXT,
                Some(menu),
                vec![]
            )),
            "menu_item_not_admitted"
        );
    }
}

#[test]
fn a_collection_has_at_most_one_context_menu() {
    for host in [TypeRef::LIST, TypeRef::TABLE, TypeRef::TREE] {
        let mut store = window();
        create(&mut store, 6, host, Some(COLUMN), vec![]).unwrap();
        create(&mut store, 60, TypeRef::MENU, Some(id(6)), vec![]).unwrap();
        assert_eq!(
            create(&mut store, 61, TypeRef::MENU, Some(id(6)), vec![]).unwrap_err(),
            StoreError::ContextMenuAlreadyAttached {
                node_id: id(61),
                existing: id(60),
                host: id(6)
            }
        );
        // Another child type is not the store's business here, and once the Menu is gone the
        // collection may have another.
        create(&mut store, 62, TypeRef::TEXT, Some(id(6)), vec![]).unwrap();
        store.delete_node(id(60)).unwrap();
        create(&mut store, 63, TypeRef::MENU, Some(id(6)), vec![]).unwrap();
    }
    // Menu-bar menus and submenus are not limited to one.
    let mut store = shell();
    create(&mut store, 21, TypeRef::MENU, Some(SURFACE), vec![]).unwrap();
    create(&mut store, 22, TypeRef::MENU, Some(MENU), vec![]).unwrap();
    create(&mut store, 23, TypeRef::MENU, Some(MENU), vec![]).unwrap();
}

#[test]
fn a_toolbar_stands_only_under_a_root_surface_and_only_once() {
    for (parent_type, name) in every_type() {
        let mut store = window();
        let parent = match name {
            "Surface" => SURFACE,
            "Table" => TABLE,
            "Menu" => {
                create(&mut store, 30, parent_type, Some(SURFACE), vec![]).unwrap();
                id(30)
            }
            // A Toolbar under a Toolbar: the outer one is placed correctly.
            "Toolbar" => {
                create(&mut store, 30, parent_type, Some(SURFACE), vec![]).unwrap();
                id(30)
            }
            _ => {
                create(&mut store, 30, parent_type, Some(COLUMN), vec![]).unwrap();
                id(30)
            }
        };
        let result = create(&mut store, 40, TypeRef::TOOLBAR, Some(parent), vec![]);
        if name == "Surface" {
            result.unwrap();
        } else {
            assert_eq!(
                result.unwrap_err(),
                StoreError::ToolbarPlacementNotAdmitted {
                    node_id: id(40),
                    parent: Some(parent)
                },
                "{name}"
            );
        }
    }

    let mut store = shell();
    assert_eq!(
        create(&mut store, 11, TypeRef::TOOLBAR, Some(SURFACE), vec![]).unwrap_err(),
        StoreError::ToolbarAlreadyPresent {
            node_id: id(11),
            existing: TOOLBAR
        }
    );
    assert_eq!(
        code(create(&mut store, 12, TypeRef::TOOLBAR, None, vec![])),
        "toolbar_placement_not_admitted"
    );
    // A nested Surface owns no window; a second root Surface has a toolbar of its own.
    create(&mut store, 3, TypeRef::SURFACE, Some(COLUMN), vec![]).unwrap();
    assert_eq!(
        code(create(
            &mut store,
            13,
            TypeRef::TOOLBAR,
            Some(id(3)),
            vec![]
        )),
        "toolbar_placement_not_admitted"
    );
    create(&mut store, 100, TypeRef::SURFACE, None, vec![]).unwrap();
    create(&mut store, 110, TypeRef::TOOLBAR, Some(id(100)), vec![]).unwrap();
    // Once the Toolbar is gone the Surface may have another.
    store.delete_node(TOOLBAR).unwrap();
    create(&mut store, 14, TypeRef::TOOLBAR, Some(SURFACE), vec![]).unwrap();
}

#[test]
fn a_toolbar_holds_only_its_item_types() {
    for (node_type, name) in every_type() {
        let mut store = shell();
        let result = create(&mut store, 40, node_type, Some(TOOLBAR), vec![]);
        match name {
            "Button" | "Toggle" | "ChoiceGroup" | "Select" | "Spacer" => {
                result.unwrap_or_else(|e| panic!("{name} in a Toolbar: {e}"))
            }
            // Each is refused by its own placement first.
            "Menu" => assert_eq!(code(result), "menu_placement_not_admitted"),
            "Toolbar" => assert_eq!(code(result), "toolbar_placement_not_admitted"),
            _ => assert_eq!(
                result.unwrap_err(),
                StoreError::ToolbarItemNotAdmitted {
                    node_id: id(40),
                    node_type,
                    toolbar: TOOLBAR
                },
                "{name}"
            ),
        }
    }
}

#[test]
fn a_toolbar_text_input_has_and_keeps_the_search_role() {
    let mut store = shell();
    for (node, properties) in [
        (40, vec![]),
        (41, vec![role(StandardInputRole::Plain)]),
        (42, vec![role(StandardInputRole::Secure)]),
        (43, vec![role(StandardInputRole::Command)]),
        // The last assignment of a CREATE_NODE's property list is the one the node holds.
        (
            44,
            vec![
                role(StandardInputRole::Search),
                role(StandardInputRole::Plain),
            ],
        ),
        // Another enum's token with the same value id is not the search role.
        (
            45,
            vec![(PropertyRef::ROLE, Value::EnumToken(EnumToken::new(1, 2)))],
        ),
    ] {
        assert_eq!(
            code(create(
                &mut store,
                node,
                TypeRef::TEXT_INPUT,
                Some(TOOLBAR),
                properties
            )),
            "toolbar_item_not_admitted",
            "node {node}"
        );
    }
    let search = vec![role(StandardInputRole::Search)];
    create(&mut store, 16, TypeRef::TEXT_INPUT, Some(TOOLBAR), search).unwrap();
    let plain = Value::EnumToken(EnumToken::from(StandardInputRole::Plain));
    let search = Value::EnumToken(EnumToken::from(StandardInputRole::Search));

    assert_eq!(
        code(store.set_property(id(16), PropertyRef::ROLE, plain.clone())),
        "toolbar_item_not_admitted"
    );
    assert_eq!(
        code(store.clear_property(id(16), PropertyRef::ROLE)),
        "toolbar_item_not_admitted"
    );
    assert_eq!(
        code(store.batch_property_set(
            id(16),
            [
                (PropertyRef::LABEL, Value::String("Find".into())),
                (PropertyRef::ROLE, plain.clone())
            ]
        )),
        "toolbar_item_not_admitted"
    );
    // Nothing of a refused operation is kept, and setting the search role again is fine.
    assert_eq!(
        store
            .get_node(id(16))
            .unwrap()
            .get_property(PropertyRef::ROLE),
        Some(&search)
    );
    assert_eq!(
        store
            .get_node(id(16))
            .unwrap()
            .get_property(PropertyRef::LABEL),
        None
    );
    store
        .set_property(id(16), PropertyRef::ROLE, search.clone())
        .unwrap();
    store
        .batch_property_set(
            id(16),
            [
                (PropertyRef::ROLE, plain.clone()),
                (PropertyRef::ROLE, search),
            ],
        )
        .unwrap();

    // The role of any other toolbar item, and of a TextInput in content, is free.
    create(&mut store, 11, TypeRef::BUTTON, Some(TOOLBAR), vec![]).unwrap();
    let destructive = Value::EnumToken(EnumToken::from(StandardActionRole::Destructive));
    store
        .set_property(id(11), PropertyRef::ROLE, destructive)
        .unwrap();
    store.clear_property(id(11), PropertyRef::ROLE).unwrap();
    create(&mut store, 3, TypeRef::TEXT_INPUT, Some(COLUMN), vec![]).unwrap();
    store.set_property(id(3), PropertyRef::ROLE, plain).unwrap();
    store.clear_property(id(3), PropertyRef::ROLE).unwrap();
}

#[test]
fn move_node_keeps_every_placement_rule() {
    let mut store = shell();
    create(&mut store, 11, TypeRef::BUTTON, Some(TOOLBAR), vec![]).unwrap();
    create(&mut store, 21, TypeRef::BUTTON, Some(MENU), vec![]).unwrap();
    create(&mut store, 24, TypeRef::MENU, Some(MENU), vec![]).unwrap();
    create(&mut store, 3, TypeRef::TEXT, Some(COLUMN), vec![]).unwrap();
    create(&mut store, 4, TypeRef::TEXT_INPUT, Some(COLUMN), vec![]).unwrap();
    create(&mut store, 50, TypeRef::MENU, Some(TABLE), vec![]).unwrap();
    create(&mut store, 6, TypeRef::LIST, Some(COLUMN), vec![]).unwrap();
    create(&mut store, 60, TypeRef::MENU, Some(id(6)), vec![]).unwrap();

    // A Menu or Toolbar to where no placement applies.
    for (node, parent, expected) in [
        (MENU, Some(COLUMN), "menu_placement_not_admitted"),
        (MENU, None, "menu_placement_not_admitted"),
        (MENU, Some(TOOLBAR), "menu_placement_not_admitted"),
        (id(24), Some(COLUMN), "menu_placement_not_admitted"),
        (TOOLBAR, Some(COLUMN), "toolbar_placement_not_admitted"),
        (TOOLBAR, None, "toolbar_placement_not_admitted"),
        (TOOLBAR, Some(MENU), "toolbar_placement_not_admitted"),
        // A second context Menu, arriving by a move.
        (id(60), Some(TABLE), "context_menu_already_attached"),
        (id(24), Some(TABLE), "context_menu_already_attached"),
        // A node that is no item, into a Menu or the Toolbar.
        (id(3), Some(MENU), "menu_item_not_admitted"),
        (id(3), Some(TOOLBAR), "toolbar_item_not_admitted"),
        (id(4), Some(TOOLBAR), "toolbar_item_not_admitted"),
        (TABLE, Some(id(24)), "menu_item_not_admitted"),
    ] {
        assert_eq!(
            code(store.move_node(node, parent, None)),
            expected,
            "{node:?} under {parent:?}"
        );
    }
    // Nothing moved.
    assert_eq!(store.children_of(SURFACE).unwrap(), [COLUMN, TOOLBAR, MENU]);
    assert_eq!(store.children_of(TABLE).unwrap(), [id(50)]);

    // Admitted moves: reordering within the same parent (the node is not its own sibling),
    // between placements, and items in and out.
    store.move_node(TOOLBAR, Some(SURFACE), Some(0)).unwrap();
    store.move_node(id(50), Some(TABLE), Some(0)).unwrap();
    store.move_node(MENU, Some(SURFACE), Some(0)).unwrap();
    assert_eq!(store.children_of(SURFACE).unwrap(), [MENU, TOOLBAR, COLUMN]);
    store.move_node(id(21), Some(TOOLBAR), None).unwrap();
    store.move_node(id(11), Some(id(24)), None).unwrap();
    store.move_node(id(11), Some(COLUMN), None).unwrap();
    store.move_node(id(60), Some(MENU), None).unwrap();
    store.move_node(id(24), Some(id(6)), None).unwrap();
    store
        .set_property(
            id(4),
            PropertyRef::ROLE,
            Value::EnumToken(EnumToken::from(StandardInputRole::Search)),
        )
        .unwrap();
    store.move_node(id(4), Some(TOOLBAR), Some(0)).unwrap();
    assert_eq!(store.children_of(TOOLBAR).unwrap(), [id(4), id(21)]);
    // In the Toolbar its role is held to search from then on.
    assert_eq!(
        code(store.clear_property(id(4), PropertyRef::ROLE)),
        "toolbar_item_not_admitted"
    );
}

#[test]
fn a_surface_that_gains_a_parent_carries_no_menu_bar_menu_and_no_toolbar() {
    let mut store = window();
    create(&mut store, 100, TypeRef::SURFACE, None, vec![]).unwrap();
    create(&mut store, 101, TypeRef::COLUMN, Some(id(100)), vec![]).unwrap();
    // Without a Menu or Toolbar it may be nested, and come back out.
    store.move_node(id(100), Some(COLUMN), None).unwrap();
    store.move_node(id(100), None, None).unwrap();

    create(&mut store, 120, TypeRef::MENU, Some(id(100)), vec![]).unwrap();
    assert_eq!(
        store.move_node(id(100), Some(COLUMN), None).unwrap_err(),
        StoreError::MenuPlacementNotAdmitted {
            node_id: id(120),
            parent: Some(id(100))
        }
    );
    store.delete_node(id(120)).unwrap();
    create(&mut store, 110, TypeRef::TOOLBAR, Some(id(100)), vec![]).unwrap();
    assert_eq!(
        store.move_node(id(100), Some(COLUMN), None).unwrap_err(),
        StoreError::ToolbarPlacementNotAdmitted {
            node_id: id(110),
            parent: Some(id(100))
        }
    );
    assert_eq!(store.root_ids(), [SURFACE, id(100)]);
    // A context Menu deeper in the Surface moves with it: its placement is its own parent's.
    store.delete_node(id(110)).unwrap();
    create(&mut store, 105, TypeRef::TABLE, Some(id(101)), vec![]).unwrap();
    create(&mut store, 150, TypeRef::MENU, Some(id(105)), vec![]).unwrap();
    store.move_node(id(100), Some(COLUMN), None).unwrap();
}

#[test]
fn icon_is_a_value_of_icon_on_a_button_or_toggle() {
    // Every value, on both admitted types, on every setting path.
    for value_id in 1..=13 {
        let token = Value::EnumToken(EnumToken::new(ICON_ENUM_ID, value_id));
        let mut store = shell();
        for (node, node_type, parent) in [
            (3, TypeRef::BUTTON, COLUMN),
            (4, TypeRef::TOGGLE, COLUMN),
            (11, TypeRef::BUTTON, TOOLBAR),
            (12, TypeRef::TOGGLE, TOOLBAR),
            (21, TypeRef::BUTTON, MENU),
        ] {
            let properties = vec![(PropertyRef::ICON, token.clone())];
            create(&mut store, node, node_type, Some(parent), properties).unwrap();
            store
                .set_property(id(node), PropertyRef::ICON, token.clone())
                .unwrap();
            store
                .batch_property_set(id(node), [(PropertyRef::ICON, token.clone())])
                .unwrap();
            store.clear_property(id(node), PropertyRef::ICON).unwrap();
        }
    }
    assert_eq!(
        STANDARD_ENUMS.iter().filter(|(_, n)| *n == "Icon").count(),
        1
    );

    // Admission, over the whole registry.
    for (node_type, name) in every_type() {
        let admitted = matches!(name, "Button" | "Toggle");
        assert_eq!(admits_icon(node_type), admitted, "{name}");
        if matches!(name, "Menu" | "Toolbar") {
            continue; // placed elsewhere; covered below
        }
        let mut store = window();
        let result = create(
            &mut store,
            3,
            node_type,
            Some(COLUMN),
            vec![icon(StandardIcon::Info)],
        );
        if admitted {
            result.unwrap();
        } else {
            assert_eq!(
                result.unwrap_err(),
                StoreError::IconNotAdmitted {
                    node_id: id(3),
                    node_type
                },
                "{name}"
            );
            create(&mut store, 3, node_type, Some(COLUMN), vec![]).unwrap();
            let (prop, value) = icon(StandardIcon::Info);
            assert_eq!(
                code(store.set_property(id(3), prop, value.clone())),
                "icon_not_admitted",
                "{name}"
            );
            assert_eq!(
                code(store.batch_property_set(id(3), [(prop, value)])),
                "icon_not_admitted",
                "{name}"
            );
        }
    }
    let mut store = shell();
    let (prop, value) = icon(StandardIcon::Info);
    for node in [MENU, TOOLBAR] {
        assert_eq!(
            code(store.set_property(node, prop, value.clone())),
            "icon_not_admitted"
        );
    }
}

#[test]
fn a_value_outside_icon_is_refused_before_the_node_type_is_looked_at() {
    let mut store = window();
    create(&mut store, 3, TypeRef::BUTTON, Some(COLUMN), vec![]).unwrap();
    create(&mut store, 4, TypeRef::TEXT, Some(COLUMN), vec![]).unwrap();
    for bad in [
        Value::EnumToken(EnumToken::new(ICON_ENUM_ID, 0)),
        Value::EnumToken(EnumToken::new(ICON_ENUM_ID, 14)),
        Value::EnumToken(EnumToken::SPLIT_AXIS_STACKED),
        Value::String("pause".into()),
        Value::Bool(true),
    ] {
        // On an admitted type and on one that is not: the value is judged first.
        for node in [id(3), id(4)] {
            assert_eq!(
                code(store.set_property(node, PropertyRef::ICON, bad.clone())),
                "invalid_icon",
                "{bad:?}"
            );
            assert_eq!(
                code(store.batch_property_set(node, [(PropertyRef::ICON, bad.clone())])),
                "invalid_icon"
            );
        }
        assert_eq!(
            code(create(
                &mut store,
                9,
                TypeRef::TOGGLE,
                Some(COLUMN),
                vec![(PropertyRef::ICON, bad.clone())]
            )),
            "invalid_icon"
        );
    }
    assert_eq!(
        store
            .set_property(
                id(3),
                PropertyRef::ICON,
                Value::EnumToken(EnumToken::new(15, 14))
            )
            .unwrap_err()
            .to_string(),
        "invalid icon on node NodeId(3): icon must be a value of Icon (enum 15), got enum 15 value 14"
    );
}

#[test]
fn a_refused_shell_operation_discards_its_transaction() {
    let mut store = shell();
    let before = store.revision();
    let operations = vec![
        Operation::create_node(id(11), TypeRef::BUTTON, Some(TOOLBAR), None, []),
        Operation::create_node(id(21), TypeRef::TOGGLE, Some(MENU), None, []),
        Operation::create_node(id(12), TypeRef::TEXT, Some(TOOLBAR), None, []),
    ];
    let err = store
        .apply_transaction(before, operations)
        .expect_err("refused");
    assert_eq!(err.conformance_code(), Some("toolbar_item_not_admitted"));
    assert!(
        matches!(err, TxnError::OpFailed { op_index: 2, .. }),
        "{err:?}"
    );
    assert_eq!(store.revision(), before);
    assert!(!store.contains_node(id(11)));
    assert!(!store.contains_node(id(21)));
    assert!(store.children_of(TOOLBAR).unwrap().is_empty());
}

fn wire_set_icon(value: Value) -> srui_protocol::Operation {
    Operation::set_property(id(3), PropertyRef::ICON, value).to_wire()
}

#[test]
fn every_decode_path_refuses_a_value_outside_icon() {
    for bad in [
        Value::EnumToken(EnumToken::new(15, 14)),
        Value::EnumToken(EnumToken::new(6, 1)),
        Value::String("pause".into()),
    ] {
        // SET_PROPERTY
        let err = Operation::try_from(wire_set_icon(bad.clone())).expect_err("refused");
        assert!(
            matches!(err, TxnError::WireError(ref m) if m.starts_with("invalid icon: ")),
            "{err:?}"
        );
        // BATCH_PROPERTY_SET, CREATE_NODE and NodeRecord share Property::try_from
        let property = srui_protocol::Property::from(Property::new(PropertyRef::ICON, bad.clone()));
        assert!(matches!(
            Property::try_from(property),
            Err(ValueConversionError::InvalidIcon(_))
        ));
        let batch = Operation::batch_property_set(id(3), [(PropertyRef::ICON, bad.clone())]);
        assert!(Operation::try_from(batch.to_wire()).is_err());
        let create = Operation::create_node(
            id(3),
            TypeRef::BUTTON,
            Some(SURFACE),
            None,
            [(PropertyRef::ICON, bad.clone())],
        );
        assert!(Operation::try_from(create.to_wire()).is_err());
        let record = NodeRecord::new(
            id(3),
            TypeRef::BUTTON,
            Some(SURFACE),
            None,
            [Property::new(PropertyRef::ICON, bad)],
        );
        assert!(NodeRecord::from_wire(record.to_wire()).is_err());
    }
    // Every value of the enum decodes unchanged.
    for value_id in 1..=13 {
        let good = Value::EnumToken(EnumToken::new(15, value_id));
        let decoded = Operation::try_from(wire_set_icon(good.clone())).unwrap();
        assert_eq!(
            decoded,
            Operation::set_property(id(3), PropertyRef::ICON, good)
        );
    }
}

fn malformed_transaction(file: &str) -> srui_protocol::Transaction {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/conformance-vectors");
    let bytes = std::fs::read(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    let message: srui_protocol::SruiMessage = decode_framed(&bytes).expect("protobuf-valid");
    let Some(srui_protocol::srui_message::Msg::Transaction(wire)) = message.msg else {
        panic!("{file} must hold a transaction");
    };
    wire
}

/// The committed malformed vectors (suite 9): an unknown icon value is refused when the framed
/// transaction is decoded; a Menu under a Row decodes (a stateless decoder cannot know the
/// parent's type) and is refused when the decoded transaction is applied, with nothing committed.
#[test]
fn the_malformed_shell_vectors_are_refused() {
    let unknown = malformed_transaction("malformed_icon_unknown_value.bin");
    let err = Transaction::try_from(unknown).expect_err("unknown icon value");
    assert_eq!(
        err.to_string(),
        "wire transaction error: invalid icon: icon must be a value of Icon (enum 15), got enum 15 value 14"
    );

    let misplaced = malformed_transaction("malformed_menu_without_placement.bin");
    let txn = Transaction::try_from(misplaced.clone()).expect("structurally valid: decodes");
    assert_eq!(txn.operations.len(), 3);
    let mut store = SemanticStore::new();
    let err = store
        .apply_wire_transaction(misplaced)
        .expect_err("the Menu is refused at apply");
    assert_eq!(err.conformance_code(), Some("menu_placement_not_admitted"));
    assert!(
        matches!(err, TxnError::OpFailed { op_index: 2, .. }),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "operation at index 2 failed: menu NodeId(3) cannot stand under node NodeId(2): a Menu belongs under a Surface that has no parent, a Menu, or a List, Table or Tree"
    );
    assert!(store.is_empty());
    assert_eq!(store.revision(), Revision(0));
}
