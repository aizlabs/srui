//! The standard shell command strips `Menu` and `Toolbar`, and the `icon` of an action control
//! (§4 inv. 13, §7.1, §7.2, §7.3, §7.6, §22.4; PX-016-G02).
//!
//! Neither container emits an event or carries a property of its own: a `Menu`'s `label` is its
//! title, and the items of both are ordinary nodes that emit as they do in content (`ACTIVATE`,
//! `VALUE_CHANGED`, `SELECTION_CHANGED`, `TEXT_EDIT`). What this module adds is where each may
//! stand and what each may hold, checked identically by the Swift replica
//! (`client-macos/SemanticModel/Shell.swift`):
//!
//! - **A `Menu`'s parent places it** ([`menu_placement`]). Under a `Surface` that has no parent
//!   it is one of that window's menu-bar menus; under a `Menu` it is a submenu; under a `List`,
//!   `Table` or `Tree` it is that collection's context menu, at most one per collection
//!   (`context_menu_already_attached`). Any other parent, or none, is refused
//!   (`menu_placement_not_admitted`).
//! - **A `Menu`'s items** are `Button`, `Toggle`, `Separator` and `Menu` ([`admits_menu_item`]);
//!   any other child is refused (`menu_item_not_admitted`).
//! - **A `Toolbar`** is a child of a `Surface` that has no parent, at most one per `Surface`
//!   (`toolbar_placement_not_admitted`, `toolbar_already_present`).
//! - **A `Toolbar`'s items** are `Button`, `Toggle`, `ChoiceGroup`, `Select`, a `TextInput`
//!   whose `role` is `InputRole` `search`, and `Spacer`, which is a flexible space
//!   ([`admits_toolbar_item`]); any other child is refused (`toolbar_item_not_admitted`), and so
//!   is changing or clearing the `role` of a `TextInput` that is a toolbar item.
//! - **`icon`** (property 38, enum 15 `Icon`) is admitted only on `Button` and `Toggle`
//!   (`icon_not_admitted`), and a value outside `Icon` is refused at decode and at apply
//!   (`invalid_icon`).
//!
//! The rules are checked on `CREATE_NODE` and `MOVE_NODE` (placement, items, and a `Surface`
//! holding a `Menu` or `Toolbar` that would gain a parent) and on `SET_PROPERTY`,
//! `CLEAR_PROPERTY` and `BATCH_PROPERTY_SET` (`icon`, and a toolbar `TextInput`'s `role`).

use crate::ids::{StandardIcon, StandardInputRole, TypeRef};
use crate::value::Value;
use std::fmt;

/// Registry id of the `Icon` enum (protocol/registry.yaml `enums[].id`).
pub const ICON_ENUM_ID: u32 = 15;

/// Why an `icon` value is refused (§4 inv. 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconError {
    /// The value is not an enum token at all.
    NotAnEnumValue,
    /// The value is an enum token that is not a value of `Icon`.
    UnknownValue { enum_id: u32, value_id: u32 },
}

impl fmt::Display for IconError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The Swift replica formats the same text, byte for byte (malformed vectors compare it).
        let expected = "icon must be a value of Icon (enum 15)";
        match self {
            Self::NotAnEnumValue => write!(f, "{expected}, got a non-enum value"),
            Self::UnknownValue { enum_id, value_id } => {
                write!(f, "{expected}, got enum {enum_id} value {value_id}")
            }
        }
    }
}

impl std::error::Error for IconError {}

/// Parses an `icon` value: only a value of `Icon` is accepted.
pub fn parse_icon(value: &Value) -> Result<StandardIcon, IconError> {
    let Value::EnumToken(token) = value else {
        return Err(IconError::NotAnEnumValue);
    };
    StandardIcon::try_from(*token).map_err(|()| IconError::UnknownValue {
        enum_id: token.enum_id,
        value_id: token.value_id,
    })
}

/// Returns `true` for the node types that admit `icon`: `Button` and `Toggle`.
pub fn admits_icon(node_type: TypeRef) -> bool {
    node_type == TypeRef::BUTTON || node_type == TypeRef::TOGGLE
}

/// Returns `true` for the standard `Menu` node type.
pub fn is_menu(node_type: TypeRef) -> bool {
    node_type == TypeRef::MENU
}

/// Returns `true` for the standard `Toolbar` node type.
pub fn is_toolbar(node_type: TypeRef) -> bool {
    node_type == TypeRef::TOOLBAR
}

/// Where a `Menu` stands, decided by its parent alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuPlacement {
    /// A menu-bar menu of the window its parent `Surface` owns.
    MenuBar,
    /// A submenu of its parent `Menu`.
    Submenu,
    /// The context menu of its parent `List`, `Table` or `Tree`.
    Context,
}

/// Returns `true` for the node types a context `Menu` may be attached to.
pub fn is_context_menu_host(node_type: TypeRef) -> bool {
    node_type == TypeRef::LIST || node_type == TypeRef::TABLE || node_type == TypeRef::TREE
}

/// The placement of a `Menu` under a parent of `parent_type`, or `None` when no placement
/// applies. `parent_is_root` says whether that parent has no parent of its own: only a
/// window-owning `Surface` has a menu bar.
pub fn menu_placement(parent_type: TypeRef, parent_is_root: bool) -> Option<MenuPlacement> {
    if parent_type == TypeRef::SURFACE {
        return parent_is_root.then_some(MenuPlacement::MenuBar);
    }
    if is_menu(parent_type) {
        return Some(MenuPlacement::Submenu);
    }
    if is_context_menu_host(parent_type) {
        return Some(MenuPlacement::Context);
    }
    None
}

/// Returns `true` for the node types a `Menu` holds as items.
pub fn admits_menu_item(node_type: TypeRef) -> bool {
    node_type == TypeRef::BUTTON
        || node_type == TypeRef::TOGGLE
        || node_type == TypeRef::SEPARATOR
        || is_menu(node_type)
}

/// Whether a `role` value is `InputRole` `search`.
pub fn is_search_role(role: Option<&Value>) -> bool {
    matches!(
        role,
        Some(Value::EnumToken(token))
            if StandardInputRole::try_from(*token) == Ok(StandardInputRole::Search)
    )
}

/// Whether a `Toolbar` holds a node of `node_type` whose `role` is `role` as an item.
pub fn admits_toolbar_item(node_type: TypeRef, role: Option<&Value>) -> bool {
    if node_type == TypeRef::TEXT_INPUT {
        return is_search_role(role);
    }
    node_type == TypeRef::BUTTON
        || node_type == TypeRef::TOGGLE
        || node_type == TypeRef::CHOICE_GROUP
        || node_type == TypeRef::SELECT
        || node_type == TypeRef::SPACER
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::STANDARD_NODE_TYPES;
    use crate::value::EnumToken;

    #[test]
    fn every_icon_value_parses_and_nothing_else_does() {
        for value_id in 1..=13 {
            let value = Value::EnumToken(EnumToken::new(ICON_ENUM_ID, value_id));
            assert!(parse_icon(&value).is_ok(), "Icon value {value_id}");
        }
        for value_id in [0, 14, u32::MAX] {
            let value = Value::EnumToken(EnumToken::new(ICON_ENUM_ID, value_id));
            assert_eq!(
                parse_icon(&value),
                Err(IconError::UnknownValue {
                    enum_id: ICON_ENUM_ID,
                    value_id
                })
            );
        }
        // Another enum's token with an id Icon also defines is still not an Icon.
        let other = Value::EnumToken(EnumToken::new(13, 1));
        assert_eq!(
            parse_icon(&other).unwrap_err().to_string(),
            "icon must be a value of Icon (enum 15), got enum 13 value 1"
        );
        assert_eq!(
            parse_icon(&Value::String("pause".into()))
                .unwrap_err()
                .to_string(),
            "icon must be a value of Icon (enum 15), got a non-enum value"
        );
    }

    #[test]
    fn admission_is_closed_over_the_registry() {
        let names = |admits: &dyn Fn(TypeRef) -> bool| -> Vec<&'static str> {
            STANDARD_NODE_TYPES
                .iter()
                .filter(|(id, _)| admits(TypeRef::standard(*id)))
                .map(|(_, name)| *name)
                .collect()
        };
        assert_eq!(names(&admits_icon), ["Button", "Toggle"]);
        assert_eq!(
            names(&admits_menu_item),
            ["Separator", "Button", "Toggle", "Menu"]
        );
        assert_eq!(names(&is_context_menu_host), ["List", "Table", "Tree"]);
        let search = Value::EnumToken(EnumToken::from(StandardInputRole::Search));
        assert_eq!(
            names(&|t| admits_toolbar_item(t, Some(&search))),
            [
                "Spacer",
                "Button",
                "Toggle",
                "TextInput",
                "Select",
                "ChoiceGroup"
            ]
        );
        // Without the search role a TextInput is no toolbar item.
        let plain = Value::EnumToken(EnumToken::from(StandardInputRole::Plain));
        assert!(!admits_toolbar_item(TypeRef::TEXT_INPUT, None));
        assert!(!admits_toolbar_item(TypeRef::TEXT_INPUT, Some(&plain)));
        // A role never makes another type an item, or stops one being one.
        assert!(admits_toolbar_item(TypeRef::BUTTON, None));
        assert!(!admits_toolbar_item(TypeRef::TEXT, Some(&search)));
    }

    #[test]
    fn a_menu_is_placed_by_its_parent_alone() {
        for (id, name) in STANDARD_NODE_TYPES.iter() {
            let parent = TypeRef::standard(*id);
            let expected = match *name {
                "Surface" => Some(MenuPlacement::MenuBar),
                "Menu" => Some(MenuPlacement::Submenu),
                "List" | "Table" | "Tree" => Some(MenuPlacement::Context),
                _ => None,
            };
            assert_eq!(menu_placement(parent, true), expected, "{name} (root)");
            // Only a Surface's answer depends on whether it has a parent.
            let nested = if *name == "Surface" { None } else { expected };
            assert_eq!(menu_placement(parent, false), nested, "{name} (nested)");
        }
    }
}
