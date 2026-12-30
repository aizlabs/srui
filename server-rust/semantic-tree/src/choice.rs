//! The standard choice controls `ChoiceGroup` and `Select`, and the page container `Tabs`
//! (§4 inv. 13, §7.2, §7.4, §7.6, §22.4; PX-016-G03).
//!
//! A `ChoiceGroup` (registry node type 21) and a `Select` (20) offer mutually exclusive choices.
//! They add no property: the choices are the standard `items` property and the selection is the
//! standard `value` property.
//!
//! - `items` is a list of choices in display order. Each choice is a list of exactly two values,
//!   an `ItemId` (its identity, never an index) and a non-empty title string. No two choices of
//!   one node share an `ItemId`.
//! - `value` is the `ItemId` of the selected choice and must name one of the node's `items`.
//!   Absent means nothing is selected.
//!
//! A `Tabs` (24) shows one of its children, each of which is one page titled by its own `label`.
//! Its `value` is an `ItemId` whose number is the `NodeId` of the selected page
//! ([`tabs_page_item_id`]), so `SELECTION_CHANGED` carries the same `item_id` form for all three
//! types (§7.6). Absent, or naming no current child, means the first page: a replica does not
//! check that the page exists, the SDK does against the authoritative store.
//!
//! Both replicas refuse a violation at apply with the same error code and reason text
//! (`client-macos/SemanticModel/Choice.swift`). The checks run on the properties a node would
//! hold after `CREATE_NODE`, `SET_PROPERTY`, `CLEAR_PROPERTY` or `BATCH_PROPERTY_SET`, so a
//! commit that changes the choices and the selection together uses one `BATCH_PROPERTY_SET`.

use crate::ids::{ItemId, NodeId, TypeRef};
use crate::value::Value;
use std::fmt;

/// One choice of a `ChoiceGroup` or `Select`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// Stable identity of the choice; what `value` and `SELECTION_CHANGED` carry.
    pub item_id: ItemId,
    /// User-visible title.
    pub title: String,
}

impl Choice {
    /// A choice with the given identity and title.
    pub fn new(item_id: impl Into<ItemId>, title: impl Into<String>) -> Self {
        Self {
            item_id: item_id.into(),
            title: title.into(),
        }
    }
}

/// Why an `items` value is not a list of choices (§4 inv. 13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoiceItemsError {
    /// The value is not a list.
    NotAList,
    /// The entry at `index` is not a two-element list of an `ItemId` and a string.
    NotAChoice { index: usize },
    /// The choice at `index` has an empty title.
    EmptyTitle { index: usize },
    /// The choice at `index` repeats the `ItemId` of the choice at `first`.
    DuplicateItemId {
        index: usize,
        first: usize,
        item_id: ItemId,
    },
}

impl fmt::Display for ChoiceItemsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The Swift replica formats the same text, byte for byte.
        match self {
            Self::NotAList => write!(f, "items must be a list of choices"),
            Self::NotAChoice { index } => write!(
                f,
                "choice {index} must be a list of an ItemId and a title string"
            ),
            Self::EmptyTitle { index } => write!(f, "choice {index} has an empty title"),
            Self::DuplicateItemId {
                index,
                first,
                item_id,
            } => write!(
                f,
                "choice {index} repeats ItemId {} of choice {first}",
                item_id.0
            ),
        }
    }
}

impl std::error::Error for ChoiceItemsError {}

/// Why a `value` is not a valid selection of a `ChoiceGroup`, `Select` or `Tabs` (§4 inv. 13).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceSelectionError {
    /// The value is not an `ItemId`.
    NotAnItemId,
    /// The `ItemId` is not among the node's `items` (`ChoiceGroup` and `Select` only).
    NotAmongItems { item_id: ItemId },
}

impl fmt::Display for ChoiceSelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnItemId => write!(f, "the selection must be an ItemId"),
            Self::NotAmongItems { item_id } => write!(
                f,
                "the selection names ItemId {}, which is not among the node's items",
                item_id.0
            ),
        }
    }
}

impl std::error::Error for ChoiceSelectionError {}

/// A violated choice rule: the `items` list or the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoiceStateError {
    Items(ChoiceItemsError),
    Selection(ChoiceSelectionError),
}

/// Returns `true` for `ChoiceGroup` and `Select`, whose `items` are choices.
pub fn is_choice_control(node_type: TypeRef) -> bool {
    node_type == TypeRef::CHOICE_GROUP || node_type == TypeRef::SELECT
}

/// Returns `true` for the standard `Tabs` node type.
pub fn is_tabs(node_type: TypeRef) -> bool {
    node_type == TypeRef::TABS
}

/// The `value` that selects `page` on its `Tabs`: an `ItemId` with the page's node number.
pub fn tabs_page_item_id(page: NodeId) -> ItemId {
    ItemId::new(page.0)
}

/// The page a `Tabs` selection names. Whether it is a child of the `Tabs` is the caller's check.
pub fn tabs_page_node_id(item_id: ItemId) -> NodeId {
    NodeId::new(item_id.0)
}

/// Encodes one choice as its `items` entry: `[ItemId, title]`.
pub fn choice_value(choice: &Choice) -> Value {
    Value::List(vec![
        Value::ItemId(choice.item_id),
        Value::String(choice.title.clone()),
    ])
}

/// Encodes choices as an `items` value.
pub fn choices_value(choices: &[Choice]) -> Value {
    Value::List(choices.iter().map(choice_value).collect())
}

/// Parses an `items` value of a `ChoiceGroup` or `Select`.
///
/// lc-debt: the duplicate check is O(n²) in the number of choices, which the §26 list-length
/// limit bounds; a set of seen ids would make it linear if choice lists ever grow large.
pub fn parse_choices(value: &Value) -> Result<Vec<Choice>, ChoiceItemsError> {
    let Value::List(entries) = value else {
        return Err(ChoiceItemsError::NotAList);
    };
    let mut choices: Vec<Choice> = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let Value::List(pair) = entry else {
            return Err(ChoiceItemsError::NotAChoice { index });
        };
        let [Value::ItemId(item_id), Value::String(title)] = pair.as_slice() else {
            return Err(ChoiceItemsError::NotAChoice { index });
        };
        if title.is_empty() {
            return Err(ChoiceItemsError::EmptyTitle { index });
        }
        if let Some(first) = choices.iter().position(|c| c.item_id == *item_id) {
            return Err(ChoiceItemsError::DuplicateItemId {
                index,
                first,
                item_id: *item_id,
            });
        }
        choices.push(Choice {
            item_id: *item_id,
            title: title.clone(),
        });
    }
    Ok(choices)
}

/// Checks the `items` and `value` a node of `node_type` would hold after a mutation.
///
/// `ChoiceGroup` and `Select`: `items`, when present, must parse, and `value`, when present, must
/// be the `ItemId` of one of them. `Tabs`: `value`, when present, must be an `ItemId`. Every other
/// node type is accepted unchanged. The `items` list is checked first, as the Swift replica does.
pub fn check_choice_state(
    node_type: TypeRef,
    items: Option<&Value>,
    value: Option<&Value>,
) -> Result<(), ChoiceStateError> {
    if is_tabs(node_type) {
        return match value {
            None | Some(Value::ItemId(_)) => Ok(()),
            Some(_) => Err(ChoiceStateError::Selection(
                ChoiceSelectionError::NotAnItemId,
            )),
        };
    }
    if !is_choice_control(node_type) {
        return Ok(());
    }
    let choices = match items {
        Some(items) => parse_choices(items).map_err(ChoiceStateError::Items)?,
        None => Vec::new(),
    };
    match value {
        None => Ok(()),
        Some(Value::ItemId(item_id)) => {
            if choices.iter().any(|c| c.item_id == *item_id) {
                Ok(())
            } else {
                Err(ChoiceStateError::Selection(
                    ChoiceSelectionError::NotAmongItems { item_id: *item_id },
                ))
            }
        }
        Some(_) => Err(ChoiceStateError::Selection(
            ChoiceSelectionError::NotAnItemId,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(entries: &[(u64, &str)]) -> Value {
        choices_value(
            &entries
                .iter()
                .map(|(id, title)| Choice::new(ItemId::new(*id), *title))
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn choices_round_trip_in_order() {
        let value = items(&[(7, "Live"), (3, "History")]);
        let parsed = parse_choices(&value).expect("valid");
        assert_eq!(
            parsed,
            vec![
                Choice::new(ItemId::new(7), "Live"),
                Choice::new(ItemId::new(3), "History")
            ]
        );
        assert_eq!(parse_choices(&Value::List(vec![])), Ok(vec![]));
    }

    #[test]
    fn malformed_items_fail_with_their_reason() {
        let cases: [(Value, &str); 6] = [
            (
                Value::String("Live".into()),
                "items must be a list of choices",
            ),
            (
                Value::List(vec![Value::String("Live".into())]),
                "choice 0 must be a list of an ItemId and a title string",
            ),
            (
                Value::List(vec![Value::List(vec![
                    Value::UnsignedInt(1),
                    Value::String("Live".into()),
                ])]),
                "choice 0 must be a list of an ItemId and a title string",
            ),
            (
                Value::List(vec![Value::List(vec![
                    Value::ItemId(ItemId::new(1)),
                    Value::String("Live".into()),
                    Value::String("extra".into()),
                ])]),
                "choice 0 must be a list of an ItemId and a title string",
            ),
            (
                items(&[(1, "Live"), (2, "")]),
                "choice 1 has an empty title",
            ),
            (
                items(&[(1, "Live"), (2, "History"), (1, "Again")]),
                "choice 2 repeats ItemId 1 of choice 0",
            ),
        ];
        for (value, expected) in cases {
            let error = parse_choices(&value).expect_err(expected);
            assert_eq!(error.to_string(), expected);
        }
    }

    #[test]
    fn a_selection_must_name_a_choice() {
        let live = items(&[(1, "Live"), (2, "History")]);
        let selected = Value::ItemId(ItemId::new(2));
        let missing = Value::ItemId(ItemId::new(9));
        for node_type in [TypeRef::CHOICE_GROUP, TypeRef::SELECT] {
            assert_eq!(check_choice_state(node_type, Some(&live), None), Ok(()));
            assert_eq!(
                check_choice_state(node_type, Some(&live), Some(&selected)),
                Ok(())
            );
            assert_eq!(
                check_choice_state(node_type, Some(&live), Some(&missing)),
                Err(ChoiceStateError::Selection(
                    ChoiceSelectionError::NotAmongItems {
                        item_id: ItemId::new(9)
                    }
                ))
            );
            // Without items there is no choice to name.
            assert_eq!(
                check_choice_state(node_type, None, Some(&selected)),
                Err(ChoiceStateError::Selection(
                    ChoiceSelectionError::NotAmongItems {
                        item_id: ItemId::new(2)
                    }
                ))
            );
            assert_eq!(
                check_choice_state(node_type, Some(&live), Some(&Value::UnsignedInt(2))),
                Err(ChoiceStateError::Selection(
                    ChoiceSelectionError::NotAnItemId
                ))
            );
        }
    }

    #[test]
    fn tabs_check_the_selection_kind_only_and_other_types_nothing() {
        let page = Value::ItemId(tabs_page_item_id(NodeId::new(12)));
        assert_eq!(check_choice_state(TypeRef::TABS, None, Some(&page)), Ok(()));
        assert_eq!(
            check_choice_state(TypeRef::TABS, None, Some(&Value::NodeId(NodeId::new(12)))),
            Err(ChoiceStateError::Selection(
                ChoiceSelectionError::NotAnItemId
            ))
        );
        assert_eq!(
            tabs_page_node_id(tabs_page_item_id(NodeId::new(12))),
            NodeId::new(12)
        );
        // A List keeps its free-form inline items and its own selection rule.
        assert_eq!(
            check_choice_state(
                TypeRef::LIST,
                Some(&Value::String("x".into())),
                Some(&Value::Bool(true))
            ),
            Ok(())
        );
    }
}
