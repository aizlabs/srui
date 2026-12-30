//! The standard `Dialog` container (§4 inv. 13, §7.2, §7.7, §22.4, §22.5; PX-016-G03).
//!
//! A `Dialog` (registry node type 2) is a transient surface: a client presents it over the
//! window of the tree it belongs to (a sheet on macOS) while the node exists and its
//! `visibility` is absent or `visible`; `hidden` and `collapsed` both mean not presented. Its
//! `label` is the dialog's title and its children are its content. It emits no event: it is
//! dismissed by the server, usually on the `ACTIVATE` of one of its `Button`s.
//!
//! Two rules, checked identically by the Swift replica (`client-macos/SemanticModel/Dialog.swift`):
//!
//! - **One presented dialog per window.** Within one tree (the window-owning root and everything
//!   under it, the same scope as shortcut uniqueness) at most one `Dialog` is presented. A
//!   `CREATE_NODE`, `SET_PROPERTY`, `CLEAR_PROPERTY`, `BATCH_PROPERTY_SET` or `MOVE_NODE` that
//!   would present a second one fails the whole transaction (`dialog_already_presented`).
//! - **Dialog keys.** The `shortcut` values `return` and `escape` with no modifier
//!   ([`crate::Shortcut::is_dialog_key`]) are admitted only on a `Button` that has a `Dialog`
//!   ancestor (`dialog_shortcut_outside_dialog` otherwise), and are unique within the nearest
//!   such `Dialog` rather than within the window, so every dialog of a window can have its own
//!   default and cancel buttons.

use crate::ids::{StandardVisibility, TypeRef};
use crate::shortcut::Shortcut;
use crate::value::Value;

/// Returns `true` for the standard `Dialog` node type.
pub fn is_dialog(node_type: TypeRef) -> bool {
    node_type == TypeRef::DIALOG
}

/// Whether a `Dialog` holding this `visibility` is presented: absent or `visible` is, `hidden`
/// and `collapsed` are not. Any other value counts as presented, as an absent one does.
pub fn dialog_is_presented(visibility: Option<&Value>) -> bool {
    let Some(Value::EnumToken(token)) = visibility else {
        return true;
    };
    !matches!(
        StandardVisibility::try_from(*token),
        Ok(StandardVisibility::Hidden | StandardVisibility::Collapsed)
    )
}

/// Whether a `shortcut` value is one of the two dialog keys, `return` or `escape` alone.
///
/// `false` for every value outside the grammar; the grammar check reports those.
pub fn is_dialog_key_value(value: &Value) -> bool {
    match value {
        Value::String(text) => Shortcut::parse(text).is_ok_and(|s| s.is_dialog_key()),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::EnumToken;

    fn visibility(v: StandardVisibility) -> Value {
        Value::EnumToken(EnumToken::from(v))
    }

    #[test]
    fn only_hidden_and_collapsed_are_not_presented() {
        assert!(dialog_is_presented(None));
        assert!(dialog_is_presented(Some(&visibility(
            StandardVisibility::Visible
        ))));
        assert!(!dialog_is_presented(Some(&visibility(
            StandardVisibility::Hidden
        ))));
        assert!(!dialog_is_presented(Some(&visibility(
            StandardVisibility::Collapsed
        ))));
    }

    #[test]
    fn dialog_keys_are_return_and_escape_alone() {
        for key in ["return", "escape"] {
            assert!(is_dialog_key_value(&Value::String(key.into())), "{key}");
        }
        for other in ["primary+return", "primary+escape", "f1", "shift+escape", ""] {
            assert!(
                !is_dialog_key_value(&Value::String(other.into())),
                "{other}"
            );
        }
        assert!(!is_dialog_key_value(&Value::Bool(true)));
    }
}
