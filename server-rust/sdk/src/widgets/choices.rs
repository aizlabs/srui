//! Choice control and page container widget handles and builders: `ChoiceGroup`, `Select` and
//! `Tabs` (§4 inv. 13, §7.2, §7.4, §7.6, §7.7, §22.4; PX-016-G03).
//!
//! The rules are defined once, in `srui_semantic_tree::choice`, and the store enforces them on
//! every replica. This module is the typed surface over them; it reuses [`check_choice_state`]
//! for every check it makes before a store is involved, so the SDK and the store cannot disagree,
//! and it adds the one rule only the authoritative side can check (a `Tabs` page must exist).
//!
//! - **`ChoiceGroup` and `Select`** (SHOULD tier, registry ids 21 and 20) offer mutually
//!   exclusive choices. They add no property: the choices are the standard `items` property, a
//!   list of `[ItemId, title]` pairs ([`Choice`]), and the selection is the standard `value`
//!   property, the `ItemId` of one of those choices, absent when nothing is selected.
//! - **`Tabs`** (SHOULD tier, id 24) shows one of its children. Each child is one page, titled by
//!   its own `label`. `value` is an `ItemId` whose number is the selected page's `NodeId`
//!   ([`tabs_page_item_id`]); absent, or naming no current child, means the first page.
//! - **Events (§7.6, §7.7).** All three report the user's change as `SELECTION_CHANGED` carrying
//!   an `ItemId`. [`ChoiceSelection`] and [`TabsPageSelection`] read it, and their `read` forms
//!   check it against the authoritative store, so a stale or forged id never reaches a handler.
//!   The client's control already shows the user's choice; the server commits the new `value`
//!   when it accepts it.
//!
//! # Refusals (§4 inv. 13)
//!
//! Nothing here panics on bad input or coerces it. Every refusal is a [`StoreError`]:
//!
//! - [`StoreError::InvalidChoiceItems`]: `items` is not a list of choices, a title is empty, or
//!   two choices share an `ItemId`.
//! - [`StoreError::InvalidChoiceSelection`]: the selection is not an `ItemId`, names no choice of
//!   the node, or (a `Tabs`) names a node that is not a child of that `Tabs`. Replacing `items`
//!   alone so that the held selection names no choice is refused the same way; replace both in
//!   one `BATCH_PROPERTY_SET` with `op_replace_choices` / `replace_choices`.
//!
//! The store reports these when a builder's `create` or a setter applies. The store-free forms
//! (`try_into_operation`, `op_replace_choices`) report the same error before any operation
//! exists. The page check of a `Tabs` runs on the typed paths ([`Tabs::select_page`],
//! [`Tabs::op_select_page`], [`TabsPageSelection::read`]); a raw `SET_PROPERTY` of `value` is
//! held to the store's rule only, and a selected page that is later deleted or moved away falls
//! back to the first page, as the store rule defines.

use crate::widgets::*;
use crate::{StoreMut, UiTransaction};
use srui_semantic_tree::{
    check_choice_state, choice_value, choices_value, is_choice_control, parse_choices,
    tabs_page_item_id, tabs_page_node_id, Choice, ChoiceSelectionError, ChoiceStateError,
    EnumToken, Event, Revision, SelectionChange,
};

// =============================================================================
// Shared choice rules (reused by a later Toolbar, PX-016-G02)
// =============================================================================

/// The error the store reports for a violated choice rule on `node_id`, with the same reason.
fn choice_state_error(node_id: NodeId, error: ChoiceStateError) -> StoreError {
    match error {
        ChoiceStateError::Items(e) => StoreError::InvalidChoiceItems {
            node_id,
            reason: e.to_string(),
        },
        ChoiceStateError::Selection(e) => StoreError::InvalidChoiceSelection {
            node_id,
            reason: e.to_string(),
        },
    }
}

fn selection_error(node_id: NodeId, reason: impl Into<String>) -> StoreError {
    StoreError::InvalidChoiceSelection {
        node_id,
        reason: reason.into(),
    }
}

/// Checks the `items` and `value` a node of `node_type` would hold, as the store does at apply.
fn check_state(
    node_id: NodeId,
    node_type: TypeRef,
    items: Option<&Value>,
    value: Option<&Value>,
) -> Result<(), StoreError> {
    check_choice_state(node_type, items, value).map_err(|e| choice_state_error(node_id, e))
}

/// The value a property list assigns last, which is the one `CREATE_NODE` keeps.
fn last_assigned(properties: &[(PropertyRef, Value)], property: PropertyRef) -> Option<&Value> {
    properties
        .iter()
        .rev()
        .find(|(p, _)| *p == property)
        .map(|(_, v)| v)
}

/// The choices a node holds, in display order; empty when `items` is absent.
fn choices_of_node(node: &Node) -> Vec<Choice> {
    node.get_property(PropertyRef::ITEMS)
        .and_then(|items| parse_choices(items).ok())
        .unwrap_or_default()
}

/// The selected choice's `ItemId`, if the node holds a selection.
fn selected_of_node(node: &Node) -> Option<ItemId> {
    node.get_property(PropertyRef::VALUE)
        .and_then(Value::as_item_id)
}

/// One `BATCH_PROPERTY_SET` replacing the choices and the selection of `id` together, checked
/// against the choice rules before the operation exists.
fn replace_choices_op(
    id: NodeId,
    node_type: TypeRef,
    choices: &[Choice],
    selected: ItemId,
) -> Result<Operation, StoreError> {
    let items = choices_value(choices);
    let value = Value::ItemId(selected);
    check_state(id, node_type, Some(&items), Some(&value))?;
    Ok(Operation::batch_property_set(
        id,
        [(PropertyRef::ITEMS, items), (PropertyRef::VALUE, value)],
    ))
}

/// Replaces the choices of `id` in `ui`, selecting `selected` or leaving nothing selected.
fn replace_choices_in(
    ui: &mut UiTransaction,
    id: NodeId,
    node_type: TypeRef,
    choices: &[Choice],
    selected: Option<ItemId>,
) -> Result<(), StoreError> {
    let node = ui.get_node(id).ok_or(StoreError::NodeNotFound(id))?;
    if node.node_type != node_type {
        return Err(StoreError::InvalidChoiceItems {
            node_id: id,
            reason: format!(
                "the node is not a {}",
                node_type.standard_name().unwrap_or("choice control")
            ),
        });
    }
    match selected {
        Some(selected) => ui.apply_op(&replace_choices_op(id, node_type, choices, selected)?),
        None => {
            let holds_selection = node.has_property(PropertyRef::VALUE);
            let items = choices_value(choices);
            check_state(id, node_type, Some(&items), None)?;
            if holds_selection {
                ui.clear(id, PropertyRef::VALUE)?;
            }
            ui.set(id, PropertyRef::ITEMS, items)?;
            Ok(())
        }
    }
}

/// One `SELECTION_CHANGED` report from a `ChoiceGroup` or `Select` (§7.6).
///
/// It names the chosen choice by its [`ItemId`], never by position or title. The client's control
/// already shows it; the server makes it authoritative by committing it as the node's `value`
/// (`set_selected`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChoiceSelection {
    /// The `ChoiceGroup` or `Select` that reported it.
    pub node: NodeId,
    /// The choice the user selected.
    pub item: ItemId,
    /// The revision the client observed when the user acted.
    pub observed_revision: Revision,
}

impl ChoiceSelection {
    /// Reads a `SELECTION_CHANGED` event that carries an `ItemId`.
    ///
    /// `None` for any other event type, for a `value` that is not an `ItemId`, and for a report
    /// with no `value`: a choice control has no "cleared by the user" state. Nothing is checked
    /// against a store; use [`Self::read`] for that.
    pub fn from_event(event: &Event) -> Option<Self> {
        match event.selection_change()? {
            SelectionChange::Item(item) => Some(Self {
                node: event.node_id,
                item,
                observed_revision: event.observed_revision,
            }),
            SelectionChange::Cleared => None,
        }
    }

    /// Reads a `SELECTION_CHANGED` event and checks it against `store` (§7.7, §27).
    ///
    /// # Errors
    ///
    /// - [`StoreError::NodeNotFound`] when the event's node does not exist.
    /// - [`StoreError::InvalidChoiceSelection`] when the node is not a `ChoiceGroup` or `Select`,
    ///   the event carries no `ItemId`, or the `ItemId` is not among the node's current choices
    ///   (for example because the choices changed after the client observed them).
    pub fn read(store: &SemanticStore, event: &Event) -> Result<Self, StoreError> {
        let node = store
            .get_node(event.node_id)
            .ok_or(StoreError::NodeNotFound(event.node_id))?;
        if !is_choice_control(node.node_type) {
            return Err(selection_error(
                node.id,
                "only a ChoiceGroup or Select reports a choice selection",
            ));
        }
        let selection = Self::from_event(event).ok_or_else(|| {
            choice_state_error(
                node.id,
                ChoiceStateError::Selection(ChoiceSelectionError::NotAnItemId),
            )
        })?;
        check_state(
            node.id,
            node.node_type,
            node.get_property(PropertyRef::ITEMS),
            Some(&Value::ItemId(selection.item)),
        )?;
        Ok(selection)
    }
}

/// The choice API shared by `ChoiceGroup` and `Select`: choices in `items`, the selection in
/// `value` (§7.2, §7.4, §7.6).
macro_rules! impl_choice_control {
    ($widget:ident, $builder:ident) => {
        impl $builder {
            /// Sets the choices, in display order, replacing any set earlier on this builder
            /// (`items`, §7.4).
            #[must_use]
            pub fn choices(mut self, choices: impl IntoIterator<Item = Choice>) -> Self {
                let choices: Vec<Choice> = choices.into_iter().collect();
                self.properties.retain(|(p, _)| *p != PropertyRef::ITEMS);
                self.properties
                    .push((PropertyRef::ITEMS, choices_value(&choices)));
                self
            }

            /// Appends one choice after those already on this builder (`items`, §7.4).
            ///
            /// An empty title or a repeated `ItemId` is not dropped or renamed here: `create`
            /// and [`Self::try_into_operation`] refuse it.
            #[must_use]
            pub fn choice(mut self, item_id: impl Into<ItemId>, title: impl Into<String>) -> Self {
                let entry = choice_value(&Choice::new(item_id, title));
                match self
                    .properties
                    .iter_mut()
                    .rev()
                    .find(|(p, _)| *p == PropertyRef::ITEMS)
                {
                    Some((_, Value::List(entries))) => entries.push(entry),
                    // A non-list `items` set through `property` stays as it is, so it is refused
                    // rather than silently replaced.
                    Some(_) => {}
                    None => self
                        .properties
                        .push((PropertyRef::ITEMS, Value::List(vec![entry]))),
                }
                self
            }

            /// Selects the choice with this `ItemId` (`value`, §7.4). It must be one of the
            /// builder's choices; without this call nothing is selected.
            #[must_use]
            pub fn selected(mut self, item_id: impl Into<ItemId>) -> Self {
                self.properties.retain(|(p, _)| *p != PropertyRef::VALUE);
                self.properties
                    .push((PropertyRef::VALUE, Value::ItemId(item_id.into())));
                self
            }

            /// The `CREATE_NODE` operation for this builder, checked against the choice rules
            /// first (§4 inv. 13, §13).
            ///
            /// `into_operation` builds the same operation unchecked, and the store refuses an
            /// invalid one when it is applied; this form reports the same error before the
            /// operation exists.
            ///
            /// # Errors
            ///
            /// [`StoreError::InvalidChoiceItems`] for choices that are not a list of
            /// `[ItemId, title]` pairs, an empty title or a repeated `ItemId`;
            /// [`StoreError::InvalidChoiceSelection`] for a selection that is not the `ItemId` of
            /// one of the choices.
            pub fn try_into_operation(self) -> Result<Operation, StoreError> {
                check_state(
                    self.id,
                    $widget::NODE_TYPE,
                    last_assigned(&self.properties, PropertyRef::ITEMS),
                    last_assigned(&self.properties, PropertyRef::VALUE),
                )?;
                Ok(self.into_operation())
            }
        }

        impl $widget {
            /// The choices in display order; empty when the node is absent or holds none.
            pub fn choices(&self, store: &SemanticStore) -> Vec<Choice> {
                store
                    .get_node(self.id)
                    .map(Self::choices_of)
                    .unwrap_or_default()
            }

            /// The choices of a [`Node`], in display order.
            pub fn choices_of(node: &Node) -> Vec<Choice> {
                choices_of_node(node)
            }

            /// The `ItemId` of the selected choice; `None` when nothing is selected.
            pub fn selected(&self, store: &SemanticStore) -> Option<ItemId> {
                store.get_node(self.id).and_then(Self::selected_of)
            }

            /// The `ItemId` of the selected choice of a [`Node`].
            pub fn selected_of(node: &Node) -> Option<ItemId> {
                selected_of_node(node)
            }

            /// The selected choice with its title; `None` when nothing is selected.
            pub fn selected_choice(&self, store: &SemanticStore) -> Option<Choice> {
                let selected = self.selected(store)?;
                self.choices(store)
                    .into_iter()
                    .find(|choice| choice.item_id == selected)
            }

            /// Selects the choice with this `ItemId` (§13 SET_PROPERTY of `value`).
            ///
            /// # Errors
            ///
            /// [`StoreError::InvalidChoiceSelection`] when the node holds no such choice.
            pub fn set_selected(
                &self,
                store: &mut impl StoreMut,
                item_id: impl Into<ItemId>,
            ) -> Result<Option<Value>, StoreError> {
                store.set_property(self.id, PropertyRef::VALUE, Value::ItemId(item_id.into()))
            }

            /// Returns the [`Operation::SetProperty`] selecting the choice with this `ItemId`.
            pub fn op_set_selected(&self, item_id: impl Into<ItemId>) -> Operation {
                Operation::set_property(self.id, PropertyRef::VALUE, Value::ItemId(item_id.into()))
            }

            /// Leaves nothing selected (§13 CLEAR_PROPERTY of `value`).
            pub fn clear_selected(
                &self,
                store: &mut impl StoreMut,
            ) -> Result<Option<Value>, StoreError> {
                store.clear_property(self.id, PropertyRef::VALUE)
            }

            /// Returns the [`Operation::ClearProperty`] that leaves nothing selected.
            pub fn op_clear_selected(&self) -> Operation {
                Operation::clear_property(self.id, PropertyRef::VALUE)
            }

            /// Replaces the choices and keeps the selection (§13 SET_PROPERTY of `items`).
            ///
            /// # Errors
            ///
            /// [`StoreError::InvalidChoiceItems`] for a malformed list, and
            /// [`StoreError::InvalidChoiceSelection`] when the new choices no longer hold the
            /// selected `ItemId`: replace both with [`Self::replace_choices`] instead.
            pub fn set_choices(
                &self,
                store: &mut impl StoreMut,
                choices: impl IntoIterator<Item = Choice>,
            ) -> Result<Option<Value>, StoreError> {
                let choices: Vec<Choice> = choices.into_iter().collect();
                store.set_property(self.id, PropertyRef::ITEMS, choices_value(&choices))
            }

            /// Returns the [`Operation::SetProperty`] replacing the choices alone.
            pub fn op_set_choices(&self, choices: impl IntoIterator<Item = Choice>) -> Operation {
                let choices: Vec<Choice> = choices.into_iter().collect();
                Operation::set_property(self.id, PropertyRef::ITEMS, choices_value(&choices))
            }

            /// Returns the one [`Operation::BatchPropertySet`] that replaces the choices and the
            /// selection together, `items` then `value` (§13).
            ///
            /// # Errors
            ///
            /// [`StoreError::InvalidChoiceItems`] for an empty title or a repeated `ItemId`;
            /// [`StoreError::InvalidChoiceSelection`] when `selected` is not among `choices`. No
            /// operation is returned in either case.
            pub fn op_replace_choices(
                &self,
                choices: impl IntoIterator<Item = Choice>,
                selected: impl Into<ItemId>,
            ) -> Result<Operation, StoreError> {
                let choices: Vec<Choice> = choices.into_iter().collect();
                replace_choices_op(self.id, Self::NODE_TYPE, &choices, selected.into())
            }

            /// Replaces the choices and the selection in `ui`.
            ///
            /// With `Some(selected)` it records the single `BATCH_PROPERTY_SET` of
            /// [`Self::op_replace_choices`]. With `None` it leaves nothing selected:
            /// `CLEAR_PROPERTY` of `value` when one is held, then `SET_PROPERTY` of `items`.
            ///
            /// # Errors
            ///
            /// [`StoreError::NodeNotFound`] when the node does not exist;
            /// [`StoreError::InvalidChoiceItems`] when it is not this widget type or the choices
            /// are malformed; [`StoreError::InvalidChoiceSelection`] when `selected` is not among
            /// `choices`. Nothing is recorded in any of these cases.
            pub fn replace_choices(
                &self,
                ui: &mut UiTransaction,
                choices: impl IntoIterator<Item = Choice>,
                selected: Option<ItemId>,
            ) -> Result<(), StoreError> {
                let choices: Vec<Choice> = choices.into_iter().collect();
                replace_choices_in(ui, self.id, Self::NODE_TYPE, &choices, selected)
            }

            /// Registers `handler` for this control's `SELECTION_CHANGED` reports (§7.6, §7.7).
            ///
            /// Each report is checked with [`ChoiceSelection::read`] against the authoritative
            /// store; one that names no current choice never reaches the handler. The handler
            /// runs outside the session lock, like every [`crate::Session::on`] handler, and
            /// normally commits the selection with [`Self::set_selected`].
            pub fn on_selection_changed<F>(&self, session: &crate::Session, handler: F)
            where
                F: Fn(&crate::Session, ChoiceSelection) + Send + Sync + 'static,
            {
                session.on(
                    self.id(),
                    TypeRef::EVENT_SELECTION_CHANGED,
                    move |ctx, event| {
                        let read = ctx.with_store(|store| ChoiceSelection::read(store, event));
                        if let Ok(selection) = read {
                            handler(ctx, selection);
                        }
                    },
                );
            }
        }
    };
}

// =============================================================================
// 1. ChoiceGroup (§7.2, §7.3 SHOULD Tier, TypeRef::CHOICE_GROUP / id 21)
// =============================================================================

impl_widget_boilerplate!(
    ChoiceGroup,
    ChoiceGroupBuilder,
    TypeRef::CHOICE_GROUP,
    "Mutually exclusive visible choices, such as a segmented control or a radio group (§7.2, \
     §7.3 SHOULD Tier, §22.4).\n\n\
     The choices are `items`, a list of `[ItemId, title]` pairs built with `choices` or \
     `choice`; the selection is `value`, the `ItemId` of one of them, absent when nothing is \
     selected. Which native control shows them is the client's decision (§7.1). The user's \
     change arrives as `SELECTION_CHANGED` ([`ChoiceSelection`])."
);
impl_string_prop!(
    ChoiceGroup,
    ChoiceGroupBuilder,
    label,
    label_of,
    get_label,
    set_label,
    set_label_for,
    op_set_label,
    op_set_label_for,
    clear_label,
    clear_label_for,
    op_clear_label,
    op_clear_label_for,
    PropertyRef::LABEL,
    "Label naming what the choices decide (§7.4, §22.8)."
);
impl_string_prop!(
    ChoiceGroup,
    ChoiceGroupBuilder,
    accessible_description,
    accessible_description_of,
    get_accessible_description,
    set_accessible_description,
    set_accessible_description_for,
    op_set_accessible_description,
    op_set_accessible_description_for,
    clear_accessible_description,
    clear_accessible_description_for,
    op_clear_accessible_description,
    op_clear_accessible_description_for,
    PropertyRef::ACCESSIBLE_DESCRIPTION,
    "Secondary accessibility description (§7.4)."
);
impl_common_state_props!(ChoiceGroup, ChoiceGroupBuilder);
impl_common_layout_props!(ChoiceGroup, ChoiceGroupBuilder);
impl_choice_control!(ChoiceGroup, ChoiceGroupBuilder);

// =============================================================================
// 2. Select (§7.2, §7.3 SHOULD Tier, TypeRef::SELECT / id 20)
// =============================================================================

impl_widget_boilerplate!(
    Select,
    SelectBuilder,
    TypeRef::SELECT,
    "One choice from a compact pop-up set (§7.2, §7.3 SHOULD Tier, §22.4).\n\n\
     The choices are `items`, a list of `[ItemId, title]` pairs built with `choices` or \
     `choice`; the selection is `value`, the `ItemId` of one of them, absent when nothing is \
     selected. The user's change arrives as `SELECTION_CHANGED` ([`ChoiceSelection`])."
);
impl_string_prop!(
    Select,
    SelectBuilder,
    label,
    label_of,
    get_label,
    set_label,
    set_label_for,
    op_set_label,
    op_set_label_for,
    clear_label,
    clear_label_for,
    op_clear_label,
    op_clear_label_for,
    PropertyRef::LABEL,
    "Label naming what the choices decide (§7.4, §22.8)."
);
impl_string_prop!(
    Select,
    SelectBuilder,
    accessible_description,
    accessible_description_of,
    get_accessible_description,
    set_accessible_description,
    set_accessible_description_for,
    op_set_accessible_description,
    op_set_accessible_description_for,
    clear_accessible_description,
    clear_accessible_description_for,
    op_clear_accessible_description,
    op_clear_accessible_description_for,
    PropertyRef::ACCESSIBLE_DESCRIPTION,
    "Secondary accessibility description (§7.4)."
);
impl_common_state_props!(Select, SelectBuilder);
impl_common_layout_props!(Select, SelectBuilder);
impl_choice_control!(Select, SelectBuilder);

// =============================================================================
// 3. Tabs (§7.2, §7.3 SHOULD Tier, TypeRef::TABS / id 24)
// =============================================================================

impl_widget_boilerplate!(
    Tabs,
    TabsBuilder,
    TypeRef::TABS,
    "Mutually exclusive page container with a tab strip (§7.2, §7.3 SHOULD Tier, §22.4).\n\n\
     Each child is one page, in child order, titled by the child's own `label`: create a page \
     with any widget builder's `parent(tabs_id)` and `label(title)`. The selection is `value`, \
     an `ItemId` whose number is the selected page's `NodeId`; absent, or naming no current \
     child, means the first page. A new `Tabs` has no page yet, so there is no builder method \
     for the selection: call [`Tabs::select_page`] once the pages exist. The user's change \
     arrives as `SELECTION_CHANGED` ([`TabsPageSelection`])."
);
impl_string_prop!(
    Tabs,
    TabsBuilder,
    label,
    label_of,
    get_label,
    set_label,
    set_label_for,
    op_set_label,
    op_set_label_for,
    clear_label,
    clear_label_for,
    op_clear_label,
    op_clear_label_for,
    PropertyRef::LABEL,
    "Accessibility label of the tab group (§22.8)."
);
impl_string_prop!(
    Tabs,
    TabsBuilder,
    accessible_description,
    accessible_description_of,
    get_accessible_description,
    set_accessible_description,
    set_accessible_description_for,
    op_set_accessible_description,
    op_set_accessible_description_for,
    clear_accessible_description,
    clear_accessible_description_for,
    op_clear_accessible_description,
    op_clear_accessible_description_for,
    PropertyRef::ACCESSIBLE_DESCRIPTION,
    "Secondary accessibility description (§7.4)."
);
impl_common_state_props!(Tabs, TabsBuilder);
impl_common_layout_props!(Tabs, TabsBuilder);

/// One `SELECTION_CHANGED` report from a `Tabs` (§7.6): the user switched to `page`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabsPageSelection {
    /// The `Tabs` that reported it.
    pub node: NodeId,
    /// The page (a child of the `Tabs`) the user selected.
    pub page: NodeId,
    /// The revision the client observed when the user acted.
    pub observed_revision: Revision,
}

impl TabsPageSelection {
    /// Reads a `SELECTION_CHANGED` event that carries an `ItemId`, as the page it names.
    ///
    /// `None` for any other event type, a `value` that is not an `ItemId`, and a report with no
    /// `value`. Whether the page is a child of the `Tabs` is not checked; use [`Self::read`].
    pub fn from_event(event: &Event) -> Option<Self> {
        match event.selection_change()? {
            SelectionChange::Item(item) => Some(Self {
                node: event.node_id,
                page: tabs_page_node_id(item),
                observed_revision: event.observed_revision,
            }),
            SelectionChange::Cleared => None,
        }
    }

    /// Reads a `SELECTION_CHANGED` event and checks it against `store` (§7.7, §27).
    ///
    /// # Errors
    ///
    /// - [`StoreError::NodeNotFound`] when the event's node does not exist.
    /// - [`StoreError::InvalidChoiceSelection`] when the node is not a `Tabs`, the event carries
    ///   no `ItemId`, or the page it names is not a child of that `Tabs`.
    pub fn read(store: &SemanticStore, event: &Event) -> Result<Self, StoreError> {
        let node = store
            .get_node(event.node_id)
            .ok_or(StoreError::NodeNotFound(event.node_id))?;
        let selection = Self::from_event(event).ok_or_else(|| {
            choice_state_error(
                node.id,
                ChoiceStateError::Selection(ChoiceSelectionError::NotAnItemId),
            )
        })?;
        check_page(node, selection.page)?;
        Ok(selection)
    }
}

/// Refuses `page` unless `tabs` is a `Tabs` and `page` is one of its children.
fn check_page(tabs: &Node, page: NodeId) -> Result<(), StoreError> {
    if tabs.node_type != TypeRef::TABS {
        return Err(selection_error(
            tabs.id,
            "only a Tabs holds a page selection",
        ));
    }
    if !tabs.ordered_children.contains(&page) {
        return Err(selection_error(
            tabs.id,
            format!(
                "the selection names node {}, which is not a page of this Tabs",
                page.get()
            ),
        ));
    }
    Ok(())
}

impl Tabs {
    /// The pages (children) of this Tabs in `store`, in tab order. Empty if the node is absent.
    pub fn pages<'a>(&self, store: &'a SemanticStore) -> &'a [NodeId] {
        store.children_of(self.id).unwrap_or(&[])
    }

    /// The title of a page: the page node's own `label` (§7.4).
    pub fn page_title(store: &SemanticStore, page: NodeId) -> Option<&str> {
        store
            .get_node(page)?
            .get_property(PropertyRef::LABEL)
            .and_then(Value::as_string)
    }

    /// The node the `value` property names, whether or not it is a page of this Tabs; `None`
    /// when no selection is held. [`Self::selected_page`] is the page actually shown.
    pub fn selection(&self, store: &SemanticStore) -> Option<NodeId> {
        store.get_node(self.id).and_then(Self::selection_of)
    }

    /// The node the `value` property of a [`Node`] names.
    pub fn selection_of(node: &Node) -> Option<NodeId> {
        selected_of_node(node).map(tabs_page_node_id)
    }

    /// Whether `page` has a tab: a page whose `visibility` is `collapsed` has none (§7.2).
    pub fn page_has_tab(store: &SemanticStore, page: NodeId) -> bool {
        let collapsed = Value::EnumToken(EnumToken::from(Visibility::Collapsed));
        store
            .get_node(page)
            .is_some_and(|node| node.get_property(PropertyRef::VISIBILITY) != Some(&collapsed))
    }

    /// The page shown: the child `value` names when that child has a tab, else the first page
    /// that has one. `None` when the Tabs has no page with a tab. This is the page the renderer
    /// shows.
    pub fn selected_page(&self, store: &SemanticStore) -> Option<NodeId> {
        let pages = self.pages(store);
        let has_tab = |page: &NodeId| Self::page_has_tab(store, *page);
        self.selection(store)
            .filter(|page| pages.contains(page) && has_tab(page))
            .or_else(|| pages.iter().copied().find(has_tab))
    }

    /// Returns the [`Operation::SetProperty`] selecting `page`, checked against `store`.
    ///
    /// # Errors
    ///
    /// [`StoreError::NodeNotFound`] when this node does not exist;
    /// [`StoreError::InvalidChoiceSelection`] when it is not a `Tabs` or `page` is not one of its
    /// children. No operation is returned in either case.
    pub fn op_select_page(
        &self,
        store: &SemanticStore,
        page: impl Into<NodeId>,
    ) -> Result<Operation, StoreError> {
        let page = page.into();
        let node = store
            .get_node(self.id)
            .ok_or(StoreError::NodeNotFound(self.id))?;
        check_page(node, page)?;
        Ok(Operation::set_property(
            self.id,
            PropertyRef::VALUE,
            Value::ItemId(tabs_page_item_id(page)),
        ))
    }

    /// Selects `page` in `ui` (§13 SET_PROPERTY of `value`), checked against the staged
    /// authoritative store.
    ///
    /// # Errors
    ///
    /// As [`Self::op_select_page`]. Nothing is recorded when the page is refused.
    pub fn select_page(
        &self,
        ui: &mut UiTransaction,
        page: impl Into<NodeId>,
    ) -> Result<(), StoreError> {
        let op = self.op_select_page(ui, page)?;
        ui.apply_op(&op)
    }

    /// Drops the selection, so the first page is shown (§13 CLEAR_PROPERTY of `value`).
    pub fn clear_selected_page(
        &self,
        store: &mut impl StoreMut,
    ) -> Result<Option<Value>, StoreError> {
        store.clear_property(self.id, PropertyRef::VALUE)
    }

    /// Returns the [`Operation::ClearProperty`] that drops the selection.
    pub fn op_clear_selected_page(&self) -> Operation {
        Operation::clear_property(self.id, PropertyRef::VALUE)
    }

    /// Registers `handler` for this Tabs' `SELECTION_CHANGED` reports (§7.6, §7.7).
    ///
    /// Each report is checked with [`TabsPageSelection::read`] against the authoritative store;
    /// one naming a node that is not a page never reaches the handler. The handler runs outside
    /// the session lock and normally commits the page with [`Self::select_page`].
    pub fn on_page_selected<F>(&self, session: &crate::Session, handler: F)
    where
        F: Fn(&crate::Session, TabsPageSelection) + Send + Sync + 'static,
    {
        session.on(
            self.id(),
            TypeRef::EVENT_SELECTION_CHANGED,
            move |ctx, event| {
                let read = ctx.with_store(|store| TabsPageSelection::read(store, event));
                if let Ok(selection) = read {
                    handler(ctx, selection);
                }
            },
        );
    }
}
