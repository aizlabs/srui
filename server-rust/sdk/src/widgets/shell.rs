//! Shell command strip widget handles and builders: `Menu` and `Toolbar`
//! (§4 inv. 13, §7.2, §7.3, §7.4, §7.6, §22.4; PX-016-G02).
//!
//! The rules are defined once, in `srui_semantic_tree::shell`, and the store enforces them on
//! every replica. This module is the typed surface over them and states none of its own: the one
//! question it answers, [`Menu::placement`], is answered by [`menu_placement`].
//!
//! - **`Menu`** (standard tier, registry id 26). `label` is its title and its children are its
//!   items, in order: a [`Button`] is a command (`ACTIVATE`), a [`Toggle`] is a check item whose
//!   check mark shows while its `value` is `true` (`VALUE_CHANGED`), a [`Separator`] is a
//!   separator and a nested `Menu` is a submenu. A one-of-many group of check items is the
//!   server's to enforce: it commits every member's `value` when one is chosen. The parent
//!   places the `Menu` ([`MenuPlacement`]): under a [`Surface`] that has no parent it is one of
//!   that window's menu-bar menus; under a `Menu` it is a submenu; under a [`List`], [`Table`]
//!   or [`Tree`] it is that collection's context menu, at most one per collection.
//! - **`Toolbar`** (standard tier, id 27) is a child of a [`Surface`] that has no parent, at most
//!   one per `Surface`. Its children are its items, in order: [`Button`], [`Toggle`],
//!   [`ChoiceGroup`], [`Select`], a [`TextInput`] whose `role` is [`InputRole::Search`], and
//!   [`Spacer`], which is a flexible space.
//! - **Items are ordinary nodes.** Create one with its own builder's `parent(menu_or_toolbar)`.
//!   It keeps its `shortcut`, `enabled`, `visibility` and `accessible_description`, emits exactly
//!   as it does in content (§7.6), and changes in place through plain property operations: a
//!   title, a check mark, an enabled state or a shortcut is one `SET_PROPERTY` (§23). A `shortcut`
//!   stays unique within its window, so a command offered by both a menu and the toolbar carries
//!   it on the menu item only (§7.7).
//! - **`icon`** ([`Icon`]) is admitted on [`Button`] and [`Toggle`] only, in a toolbar and in
//!   content alike. A control that has one draws it in place of its title, and `label` stays its
//!   accessible name and tooltip; a menu item draws no icon.
//!
//! Neither container emits an event or adds a property of its own.
//!
//! # Refusals (§4 inv. 13)
//!
//! Nothing here panics on bad input or coerces it. Every refusal is the store's [`StoreError`],
//! reported when a builder's `create`, a setter or an operation applies:
//!
//! - [`StoreError::MenuPlacementNotAdmitted`], [`StoreError::ContextMenuAlreadyAttached`] and
//!   [`StoreError::MenuItemNotAdmitted`] for a `Menu`;
//! - [`StoreError::ToolbarPlacementNotAdmitted`], [`StoreError::ToolbarAlreadyPresent`] and
//!   [`StoreError::ToolbarItemNotAdmitted`] for a `Toolbar`, the last also when the `role` of a
//!   `TextInput` that is a toolbar item is changed or cleared;
//! - [`StoreError::IconNotAdmitted`] and [`StoreError::InvalidIcon`] for `icon`.

use crate::widgets::*;
use crate::StoreMut;
use srui_semantic_tree::{menu_placement, EnumToken, MenuPlacement};

// =============================================================================
// 1. Menu (§7.2, Standard Tier, TypeRef::MENU / id 26)
// =============================================================================

impl_widget_boilerplate!(
    Menu,
    MenuBuilder,
    TypeRef::MENU,
    "Titled list of commands, check items, separators and submenus (§7.2, §22.4; PX-016-G02).\n\n\
     `label` is the title. Each child is one item, in child order: a `Button` is a command, a \
     `Toggle` is a check item, a `Separator` is a separator and a `Menu` is a submenu; create \
     an item with its own builder's `parent(menu_id)`. Any other child is refused \
     (`menu_item_not_admitted`). The parent places the Menu: a `Surface` that has no parent \
     (a menu-bar menu of that window), a `Menu` (a submenu), or a `List`, `Table` or `Tree` \
     (that collection's context menu, at most one: `context_menu_already_attached`). Any other \
     parent, or none, is refused (`menu_placement_not_admitted`, §4 inv. 13).\n\n\
     A Menu emits no event (§7.6); its items emit as they do in content."
);
impl_string_prop!(
    Menu,
    MenuBuilder,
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
    "Menu title (§7.4)."
);
impl_string_prop!(
    Menu,
    MenuBuilder,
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
impl_common_state_props!(Menu, MenuBuilder);

impl Menu {
    /// The items (children) of this Menu in `store`, in item order. Empty if the node is absent.
    pub fn items<'a>(&self, store: &'a SemanticStore) -> &'a [NodeId] {
        store.children_of(self.id).unwrap_or(&[])
    }

    /// Where this Menu stands in `store`, as its parent places it ([`menu_placement`]). `None`
    /// when the node is absent.
    pub fn placement(&self, store: &SemanticStore) -> Option<MenuPlacement> {
        let parent = store.get_node(store.get_node(self.id)?.parent_id?)?;
        menu_placement(parent.node_type, parent.parent_id.is_none())
    }
}

// =============================================================================
// 2. Toolbar (§7.2, Standard Tier, TypeRef::TOOLBAR / id 27)
// =============================================================================

impl_widget_boilerplate!(
    Toolbar,
    ToolbarBuilder,
    TypeRef::TOOLBAR,
    "A window's strip of command and view controls (§7.2, §22.4; PX-016-G02).\n\n\
     A Toolbar is a child of a `Surface` that has no parent, at most one per `Surface` \
     (`toolbar_placement_not_admitted`, `toolbar_already_present`). Each child is one item, in \
     child order: `Button`, `Toggle`, `ChoiceGroup`, `Select`, a `TextInput` whose `role` is \
     `InputRole::Search`, and `Spacer`, which is a flexible space; create an item with its own \
     builder's `parent(toolbar_id)`. Any other child is refused (`toolbar_item_not_admitted`, \
     §4 inv. 13).\n\n\
     A Toolbar emits no event (§7.6); its items emit as they do in content."
);
impl_string_prop!(
    Toolbar,
    ToolbarBuilder,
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
    "Accessibility label of the toolbar (§7.4)."
);
impl_string_prop!(
    Toolbar,
    ToolbarBuilder,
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
impl_common_state_props!(Toolbar, ToolbarBuilder);

impl Toolbar {
    /// The items (children) of this Toolbar in `store`, in item order. Empty if the node is
    /// absent.
    pub fn items<'a>(&self, store: &'a SemanticStore) -> &'a [NodeId] {
        store.children_of(self.id).unwrap_or(&[])
    }
}
