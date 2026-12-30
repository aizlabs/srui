//! Store rules for the standard `ChoiceGroup`, `Select`, `Tabs` and `Dialog` node types
//! (PX-016-G03).
//!
//! Implements: §4 inv. 13 (a malformed choice list, an invalid selection, a second presented
//! dialog and a misplaced dialog key fail explicitly), §7.2/§7.4 (choices in `items`, the
//! selection in `value`), §7.6 (the `item_id` form of `SELECTION_CHANGED`), §7.7 (the dialog
//! keys) and §12.1 (a refused operation changes nothing). Suites 1 and 2 of §32 run this file;
//! the cross-language parity vectors are suite 1 vectors 116–137.

use srui_semantic_tree::*;

const SURFACE: NodeId = NodeId::new(1);

fn surface_store() -> SemanticStore {
    let mut store = SemanticStore::new();
    store
        .create_node(SURFACE, TypeRef::SURFACE, None, None, [])
        .expect("surface");
    store
}

fn code(result: Result<impl std::fmt::Debug, StoreError>) -> &'static str {
    result
        .expect_err("operation must be refused")
        .conformance_code()
}

fn choices(entries: &[(u64, &str)]) -> Value {
    choices_value(
        &entries
            .iter()
            .map(|(id, title)| Choice::new(ItemId::new(*id), *title))
            .collect::<Vec<_>>(),
    )
}

fn item(id: u64) -> Value {
    Value::ItemId(ItemId::new(id))
}

fn visibility(v: StandardVisibility) -> Value {
    Value::EnumToken(EnumToken::from(v))
}

fn shortcut(value: &str) -> (PropertyRef, Value) {
    (PropertyRef::SHORTCUT, Value::String(value.to_string()))
}

/// A collapsed Dialog `id` under `parent` with Cancel (`escape`) and OK (`return`) Buttons
/// `id * 10 + 1` and `id * 10 + 2`.
fn add_dialog(store: &mut SemanticStore, id: u64, parent: NodeId, presented: bool) {
    let dialog = NodeId::new(id);
    let mut properties = vec![(PropertyRef::LABEL, Value::String(format!("Dialog {id}")))];
    if !presented {
        properties.push((
            PropertyRef::VISIBILITY,
            visibility(StandardVisibility::Collapsed),
        ));
    }
    store
        .create_node(dialog, TypeRef::DIALOG, Some(parent), None, properties)
        .expect("dialog");
    for (offset, key) in [(1, "escape"), (2, "return")] {
        store
            .create_node(
                NodeId::new(id * 10 + offset),
                TypeRef::BUTTON,
                Some(dialog),
                None,
                [shortcut(key)],
            )
            .unwrap_or_else(|e| panic!("{key} button of dialog {id}: {e}"));
    }
}

#[test]
fn choice_controls_take_choices_and_a_selection_on_every_setting_path() {
    for node_type in [TypeRef::CHOICE_GROUP, TypeRef::SELECT] {
        let mut store = surface_store();
        let node = NodeId::new(2);
        store
            .create_node(
                node,
                node_type,
                Some(SURFACE),
                None,
                [
                    (PropertyRef::VALUE, item(2)),
                    (PropertyRef::ITEMS, choices(&[(1, "Live"), (2, "History")])),
                ],
            )
            .expect("created with choices and a selection");
        store
            .set_property(node, PropertyRef::VALUE, item(1))
            .expect("another choice");
        store
            .batch_property_set(
                node,
                [
                    (PropertyRef::ITEMS, choices(&[(7, "Disks")])),
                    (PropertyRef::VALUE, item(7)),
                ],
            )
            .expect("choices and selection replaced together");
        let held = store.get_node(node).expect("node");
        assert_eq!(
            parse_choices(held.get_property(PropertyRef::ITEMS).expect("items")),
            Ok(vec![Choice::new(ItemId::new(7), "Disks")])
        );
        assert_eq!(held.get_property(PropertyRef::VALUE), Some(&item(7)));
        store
            .clear_property(node, PropertyRef::VALUE)
            .expect("nothing selected");
        store
            .clear_property(node, PropertyRef::ITEMS)
            .expect("no choices once nothing is selected");
    }
}

#[test]
fn malformed_choices_are_refused_on_every_setting_path() {
    let malformed = [
        Value::String("Live".into()),
        Value::List(vec![Value::String("Live".into())]),
        Value::List(vec![Value::List(vec![
            Value::UnsignedInt(1),
            Value::String("Live".into()),
        ])]),
        choices(&[(1, "Live"), (2, "")]),
        choices(&[(1, "Live"), (1, "Again")]),
    ];
    for node_type in [TypeRef::CHOICE_GROUP, TypeRef::SELECT] {
        let mut store = surface_store();
        let node = NodeId::new(2);
        store
            .create_node(node, node_type, Some(SURFACE), None, [])
            .unwrap();
        for bad in &malformed {
            assert_eq!(
                code(store.set_property(node, PropertyRef::ITEMS, bad.clone())),
                "invalid_choice_items",
                "{bad:?}"
            );
            assert_eq!(
                code(store.batch_property_set(node, [(PropertyRef::ITEMS, bad.clone())])),
                "invalid_choice_items"
            );
            assert_eq!(
                code(store.create_node(
                    NodeId::new(3),
                    node_type,
                    Some(SURFACE),
                    None,
                    [(PropertyRef::ITEMS, bad.clone())]
                )),
                "invalid_choice_items"
            );
        }
        assert!(store
            .get_node(node)
            .unwrap()
            .get_property(PropertyRef::ITEMS)
            .is_none());
        assert!(!store.contains_node(NodeId::new(3)));
    }
    // A List keeps free-form inline items: the rule belongs to the two choice controls.
    let mut store = surface_store();
    store
        .create_node(
            NodeId::new(2),
            TypeRef::LIST,
            Some(SURFACE),
            None,
            [(
                PropertyRef::ITEMS,
                Value::List(vec![Value::String("Row".into())]),
            )],
        )
        .expect("a List's items are not choices");
}

#[test]
fn a_selection_must_be_the_item_id_of_a_choice_the_node_holds() {
    let mut store = surface_store();
    let node = NodeId::new(2);
    let live = choices(&[(1, "Live"), (2, "History")]);
    store
        .create_node(
            node,
            TypeRef::SELECT,
            Some(SURFACE),
            None,
            [
                (PropertyRef::ITEMS, live.clone()),
                (PropertyRef::VALUE, item(1)),
            ],
        )
        .unwrap();
    for bad in [item(9), Value::UnsignedInt(1), Value::String("Live".into())] {
        assert_eq!(
            code(store.set_property(node, PropertyRef::VALUE, bad.clone())),
            "invalid_choice_selection",
            "{bad:?}"
        );
        assert_eq!(
            code(store.batch_property_set(node, [(PropertyRef::VALUE, bad.clone())])),
            "invalid_choice_selection"
        );
        assert_eq!(
            code(store.create_node(
                NodeId::new(3),
                TypeRef::CHOICE_GROUP,
                Some(SURFACE),
                None,
                [
                    (PropertyRef::ITEMS, live.clone()),
                    (PropertyRef::VALUE, bad)
                ]
            )),
            "invalid_choice_selection"
        );
    }
    // Dropping the selected choice, by replacing or clearing `items` alone, is refused.
    assert_eq!(
        code(store.set_property(node, PropertyRef::ITEMS, choices(&[(2, "History")]))),
        "invalid_choice_selection"
    );
    assert_eq!(
        code(store.clear_property(node, PropertyRef::ITEMS)),
        "invalid_choice_selection"
    );
    assert_eq!(
        code(store.batch_property_set(node, [(PropertyRef::ITEMS, choices(&[(2, "History")]))])),
        "invalid_choice_selection"
    );
    // A selection without any choices names nothing.
    assert_eq!(
        code(store.create_node(
            NodeId::new(3),
            TypeRef::SELECT,
            Some(SURFACE),
            None,
            [(PropertyRef::VALUE, item(1))]
        )),
        "invalid_choice_selection"
    );
    assert_eq!(
        store
            .get_node(node)
            .unwrap()
            .get_property(PropertyRef::VALUE),
        Some(&item(1))
    );
}

#[test]
fn a_tabs_selection_is_the_item_id_of_a_page() {
    let mut store = surface_store();
    let tabs = NodeId::new(2);
    let page = NodeId::new(10);
    store
        .create_node(tabs, TypeRef::TABS, Some(SURFACE), None, [])
        .unwrap();
    store
        .create_node(page, TypeRef::COLUMN, Some(tabs), None, [])
        .unwrap();
    store
        .set_property(
            tabs,
            PropertyRef::VALUE,
            Value::ItemId(tabs_page_item_id(page)),
        )
        .expect("the page's item id");
    for bad in [
        Value::NodeId(page),
        Value::UnsignedInt(10),
        Value::String("Disks".into()),
    ] {
        assert_eq!(
            code(store.set_property(tabs, PropertyRef::VALUE, bad.clone())),
            "invalid_choice_selection",
            "{bad:?}"
        );
        assert_eq!(
            code(store.batch_property_set(tabs, [(PropertyRef::VALUE, bad.clone())])),
            "invalid_choice_selection"
        );
        assert_eq!(
            code(store.create_node(
                NodeId::new(3),
                TypeRef::TABS,
                Some(SURFACE),
                None,
                [(PropertyRef::VALUE, bad)]
            )),
            "invalid_choice_selection"
        );
    }
    // A replica does not check that the page exists (a remove may land first); the SDK does.
    store
        .set_property(tabs, PropertyRef::VALUE, item(999))
        .expect("page presence is the authoritative side's check");
}

#[test]
fn a_window_presents_at_most_one_dialog_on_every_presenting_path() {
    let mut store = surface_store();
    add_dialog(&mut store, 3, SURFACE, true);
    add_dialog(&mut store, 4, SURFACE, false);
    let (first, second) = (NodeId::new(3), NodeId::new(4));
    let visible = visibility(StandardVisibility::Visible);

    assert_eq!(
        code(store.set_property(second, PropertyRef::VISIBILITY, visible.clone())),
        "dialog_already_presented"
    );
    assert_eq!(
        code(store.clear_property(second, PropertyRef::VISIBILITY)),
        "dialog_already_presented"
    );
    assert_eq!(
        code(store.batch_property_set(second, [(PropertyRef::VISIBILITY, visible.clone())])),
        "dialog_already_presented"
    );
    assert_eq!(
        code(store.create_node(NodeId::new(5), TypeRef::DIALOG, Some(SURFACE), None, [])),
        "dialog_already_presented"
    );
    // Hidden and collapsed both mean not presented, so either makes room for the other dialog.
    for dismissed in [StandardVisibility::Hidden, StandardVisibility::Collapsed] {
        store
            .set_property(first, PropertyRef::VISIBILITY, visibility(dismissed))
            .expect("dismissed");
        store
            .set_property(second, PropertyRef::VISIBILITY, visible.clone())
            .expect("the other dialog is presented");
        // Presenting the presented dialog again is not a second dialog.
        store
            .set_property(second, PropertyRef::VISIBILITY, visible.clone())
            .expect("already presented");
        store
            .set_property(
                second,
                PropertyRef::VISIBILITY,
                visibility(StandardVisibility::Collapsed),
            )
            .expect("dismissed");
        store
            .clear_property(first, PropertyRef::VISIBILITY)
            .expect("presented again");
    }

    // Another window presents its own dialog; moving it into this window is refused.
    let other = NodeId::new(100);
    store
        .create_node(other, TypeRef::SURFACE, None, None, [])
        .unwrap();
    add_dialog(&mut store, 6, other, true);
    assert_eq!(
        code(store.move_node(NodeId::new(6), Some(SURFACE), None)),
        "dialog_already_presented"
    );
    assert_eq!(store.parent_of(NodeId::new(6)), Some(Some(other)));
    store
        .move_node(second, Some(other), None)
        .expect("a collapsed dialog joins a window that presents one");
}

#[test]
fn dialog_keys_belong_to_a_button_in_a_dialog_and_are_unique_in_it() {
    let mut store = surface_store();
    add_dialog(&mut store, 3, SURFACE, false);
    add_dialog(&mut store, 4, SURFACE, false);
    let outside = NodeId::new(2);
    store
        .create_node(outside, TypeRef::BUTTON, Some(SURFACE), None, [])
        .unwrap();
    for key in ["escape", "return"] {
        let (p, v) = shortcut(key);
        assert_eq!(
            code(store.set_property(outside, p, v.clone())),
            "dialog_shortcut_outside_dialog",
            "{key}"
        );
        assert_eq!(
            code(store.batch_property_set(outside, [(p, v.clone())])),
            "dialog_shortcut_outside_dialog"
        );
        assert_eq!(
            code(store.create_node(
                NodeId::new(5),
                TypeRef::BUTTON,
                Some(SURFACE),
                None,
                [(p, v.clone())]
            )),
            "dialog_shortcut_outside_dialog"
        );
        // A Button without a parent has no Dialog above it either.
        assert_eq!(
            code(store.create_node(
                NodeId::new(5),
                TypeRef::BUTTON,
                None,
                None,
                [(p, v.clone())]
            )),
            "dialog_shortcut_outside_dialog"
        );
        // Only a Button: a Toggle and a focus target inside the Dialog are refused.
        for node_type in [TypeRef::TOGGLE, TypeRef::TEXT_INPUT] {
            assert_eq!(
                code(store.create_node(
                    NodeId::new(5),
                    node_type,
                    Some(NodeId::new(3)),
                    None,
                    [(p, v.clone())]
                )),
                "shortcut_not_admitted"
            );
        }
        // Unique within the Dialog, wherever in it the second holder sits.
        assert_eq!(
            code(store.create_node(
                NodeId::new(5),
                TypeRef::BUTTON,
                Some(NodeId::new(3)),
                None,
                [(p, v)]
            )),
            "duplicate_shortcut"
        );
    }
    assert!(!store.contains_node(NodeId::new(5)));

    // MOVE_NODE: out of every Dialog, and into a Dialog that already has the key.
    let cancel = NodeId::new(31);
    assert_eq!(
        code(store.move_node(cancel, Some(SURFACE), None)),
        "dialog_shortcut_outside_dialog"
    );
    assert_eq!(
        code(store.move_node(cancel, None, None)),
        "dialog_shortcut_outside_dialog"
    );
    assert_eq!(
        code(store.move_node(cancel, Some(NodeId::new(4)), None)),
        "duplicate_shortcut"
    );
    assert_eq!(store.parent_of(cancel), Some(Some(NodeId::new(3))));
    // Its Dialog moves with its keys, and a key moves into a Dialog that lacks it.
    let other = NodeId::new(100);
    store
        .create_node(other, TypeRef::SURFACE, None, None, [])
        .unwrap();
    store
        .move_node(NodeId::new(3), Some(other), None)
        .expect("a Dialog keeps its keys");
    store
        .clear_property(NodeId::new(41), PropertyRef::SHORTCUT)
        .unwrap();
    store
        .move_node(cancel, Some(NodeId::new(4)), None)
        .expect("the key is free in the destination Dialog");
    // An ordinary shortcut inside a Dialog is still unique per window.
    let (p, v) = shortcut("primary+o");
    store.set_property(outside, p, v.clone()).unwrap();
    assert_eq!(
        code(store.set_property(NodeId::new(42), p, v)),
        "duplicate_shortcut"
    );
}

#[test]
fn a_nested_dialog_scopes_its_own_dialog_keys() {
    let mut store = surface_store();
    add_dialog(&mut store, 3, SURFACE, false);
    // A Dialog inside a Dialog is a scope of its own, in whichever order the keys are set.
    add_dialog(&mut store, 4, NodeId::new(3), false);
    let mut store = surface_store();
    let (outer, inner) = (NodeId::new(3), NodeId::new(4));
    let collapsed = || {
        [(
            PropertyRef::VISIBILITY,
            visibility(StandardVisibility::Collapsed),
        )]
    };
    store
        .create_node(outer, TypeRef::DIALOG, Some(SURFACE), None, collapsed())
        .unwrap();
    store
        .create_node(inner, TypeRef::DIALOG, Some(outer), None, collapsed())
        .unwrap();
    store
        .create_node(
            NodeId::new(41),
            TypeRef::BUTTON,
            Some(inner),
            None,
            [shortcut("escape")],
        )
        .expect("the inner dialog's key first");
    store
        .create_node(
            NodeId::new(31),
            TypeRef::BUTTON,
            Some(outer),
            None,
            [shortcut("escape")],
        )
        .expect("then the outer dialog's key");
}
