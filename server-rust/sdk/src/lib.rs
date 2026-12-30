//! SRUI Server SDK
//!
//! Provides high-level typed builder, accessor, session, transaction, and event routing
//! abstractions on top of the core SRUI semantic tree and transaction engine (§6.3, §7.1–§7.7, §8,
//! §12, §29). [`selection`] lets a server promote a collection's selection to semantic state.
//! [`keep_visible`] lets it hint, without touching selection, which collection item the client
//! keeps in view (the standard `keep_visible` property).
//! Admitted widgets (`Button`, `Toggle`, `TextInput`, `TextArea`, `List`, `Table`, `Tree`,
//! `RichText`) expose the standard `shortcut` property through `shortcut`/`set_shortcut`/
//! `clear_shortcut`, validated by the store against [`Shortcut`] (§4 inv. 13, §7.7, §22.5, §26).
//! [`tree_model`] flattens a server-side forest into a hierarchical `Tree` model (preorder items
//! with `tree_depth`/`descendant_count`, bounded by `max_model_tree_depth`, §8, §26); `Tree` reads
//! `columns` and reports local disclosure through [`Tree::on_expansion_changed`] (§7.6, §22.5).
//! [`Split`] builds the standard user-resizable pane container with its `split_axis`
//! ([`SplitAxis`]); each child is a pane, at most [`MAX_SPLIT_PANES`] (§7.3, §10, §22.4, §26).
//! [`ChoiceGroup`] and [`Select`] build the standard choice controls, whose choices are `items`
//! ([`Choice`]) and whose selection is `value`; [`Tabs`] builds the page container, whose
//! selection names a page by `NodeId`; [`Dialog`] builds the transient surface a window presents
//! one of at a time, with its `return` and `escape` Buttons. Their `SELECTION_CHANGED` reports
//! are read by [`ChoiceSelection`] and [`TabsPageSelection`], and every invalid configuration is
//! refused with a [`StoreError`] (§4 inv. 13, §7.2, §7.4, §7.6, §7.7, §22.4; PX-016-G03).
//! [`Menu`] and [`Toolbar`] build the standard shell command strips: a `Menu` is placed by its
//! parent ([`MenuPlacement`]: a window's menu bar, a submenu, or a collection's context menu) and
//! holds `Button`, `Toggle`, `Separator` and `Menu` items; a `Toolbar` is the one strip of a
//! window. `Button` and `Toggle` name a semantic [`Icon`] through `icon`/`set_icon`/`clear_icon`.
//! The rules are `srui_semantic_tree`'s and every refusal is the store's [`StoreError`]
//! (§4 inv. 13, §7.2, §7.3, §22.4; PX-016-G02).
//! `Table` and `Tree` declare per-column units ([`ColumnUnit`]) and sensitivity
//! ([`ColumnSensitivity`]) through `column_units`/`column_sensitivities` builders and
//! `set_`/`clear_` methods, lists parallel to `columns` that the store checks (§4 inv. 13, §8).
//! [`metrics`] publishes the optional retained metrics profile `io.github.aizlabs.srui.metrics/1`
//! in a session-assigned namespace: bounded sample series with gaps, exact retention and the
//! Standard Widget fallback, refused before commit when a profile rule breaks (§6.4, §11.1, §13,
//! §15). [`commit`] is the profile-neutral [`CommitValidator`] hook every session commit path runs
//! after staging and before the commit is journaled or broadcast; the metrics profile is one
//! (§4 inv. 13, §12.1).

pub mod commit;
pub mod keep_visible;
pub mod metrics;
pub mod selection;
pub mod session;
pub mod tree_model;
pub mod widgets;

pub use commit::{CommitValidator, CommitValidators};
pub use session::*;
pub use tree_model::{TreeModel, TreeModelError, TreeNode};
pub use widgets::*;

// Re-export standard event types, identifiers, transactions, capabilities, and wire helpers (§6.1, §7.6, §7.7, §12.1, §15, §16)
pub use srui_semantic_tree::{
    decode_event, decode_message, decode_node_record, decode_operation, decode_transaction,
    decode_value, encode_event, encode_message, encode_node_record, encode_operation,
    encode_transaction, encode_value, CapabilitySet, ClientInstanceId, EditSeq, EnumToken, Event,
    EventId, EventValidationError, ModelItem, ModelTreeViolation, NegotiationError, NodeRecord,
    Profile, ResourceHash, Revision, SelectionChange, ServerCapabilities, StoreLimits, Transaction,
    TxnError, WireError, DEFAULT_MAX_MODEL_TREE_DEPTH,
};

// Platform-neutral keyboard shortcuts (§7.7, §22.5)
pub use srui_semantic_tree::{
    shortcut_behavior, NamedKey, Shortcut, ShortcutBehavior, ShortcutError, ShortcutKey,
    MAX_SHORTCUT_BYTES,
};

// The standard Split container (§7.3, §10, §22.4, §26)
pub use srui_semantic_tree::MAX_SPLIT_PANES;

// The standard choice controls, Tabs and Dialog (§4 inv. 13, §7.2, §7.4, §7.6, §22.4; PX-016-G03)
pub use srui_semantic_tree::{
    check_choice_state, choices_value, dialog_is_presented, parse_choices, tabs_page_item_id,
    tabs_page_node_id, Choice, ChoiceItemsError, ChoiceSelectionError, ChoiceStateError,
};

// Per-column metadata of a Table or Tree (§8)
pub use srui_semantic_tree::{column_metadata, ColumnMetadata, ColumnUnit};

// The shell rules the Menu, Toolbar and icon widgets reuse (§7.2, §7.3, §22.4; PX-016-G02)
pub use srui_semantic_tree::{
    admits_icon, admits_menu_item, admits_toolbar_item, is_context_menu_host, is_search_role,
    menu_placement, parse_icon, IconError, MenuPlacement, ICON_ENUM_ID,
};

// Resource CAS API (§14)
pub use srui_resources::{
    PublishOutcome, ResourceEntry, ResourceError, ResourceLimits, ResourceStore,
    CHUNK_PAYLOAD_SIZE, DEFAULT_MAX_RESOURCE_BYTES,
};

// =============================================================================
// Ergonomic PropertyRef Constants (§7.4, §29)
// =============================================================================

/// Property reference for `label` (§7.4).
pub const LABEL: PropertyRef = PropertyRef::LABEL;
/// Property reference for `accessible_description` (§7.4).
pub const ACCESSIBLE_DESCRIPTION: PropertyRef = PropertyRef::ACCESSIBLE_DESCRIPTION;
/// Property reference for `role` (§7.4, §7.5).
pub const ROLE: PropertyRef = PropertyRef::ROLE;
/// Property reference for `value_description` (§7.4).
pub const VALUE_DESCRIPTION: PropertyRef = PropertyRef::VALUE_DESCRIPTION;
/// Property reference for `actions` (§7.4).
pub const ACTIONS: PropertyRef = PropertyRef::ACTIONS;
/// Property reference for `action_key` (§7.7).
pub const ACTION_KEY: PropertyRef = PropertyRef::ACTION_KEY;
/// Property reference for `visibility` (§7.4).
pub const VISIBILITY: PropertyRef = PropertyRef::VISIBILITY;
/// Property reference for `enabled` (§7.4).
pub const ENABLED: PropertyRef = PropertyRef::ENABLED;
/// Property reference for `read_only` (§7.4).
pub const READ_ONLY: PropertyRef = PropertyRef::READ_ONLY;
/// Property reference for `busy` (§7.4).
pub const BUSY: PropertyRef = PropertyRef::BUSY;
/// Property reference for `selected` (§7.4).
pub const SELECTED: PropertyRef = PropertyRef::SELECTED;
/// Property reference for `validation_state` (§7.4).
pub const VALIDATION_STATE: PropertyRef = PropertyRef::VALIDATION_STATE;
/// Property reference for `text` (§7.4).
pub const TEXT: PropertyRef = PropertyRef::TEXT;
/// Property reference for `value` (§7.4).
pub const VALUE: PropertyRef = PropertyRef::VALUE;
/// Property reference for `placeholder` (§7.4).
pub const PLACEHOLDER: PropertyRef = PropertyRef::PLACEHOLDER;
/// Property reference for `resource` (§7.4, §14).
pub const RESOURCE: PropertyRef = PropertyRef::RESOURCE;
/// Property reference for `items` (§7.4).
pub const ITEMS: PropertyRef = PropertyRef::ITEMS;
/// Property reference for `model_ref` (§7.4, §8).
pub const MODEL_REF: PropertyRef = PropertyRef::MODEL_REF;
/// Property reference for `columns` (§7.4).
pub const COLUMNS: PropertyRef = PropertyRef::COLUMNS;
/// Property reference for `presentation_hint` (§7.2).
pub const PRESENTATION_HINT: PropertyRef = PropertyRef::PRESENTATION_HINT;
/// Property reference for `selection_mode` (§7.4).
pub const SELECTION_MODE: PropertyRef = PropertyRef::SELECTION_MODE;
/// Property reference for `keep_visible` (§6.3, §8, §22.7).
pub const KEEP_VISIBLE: PropertyRef = PropertyRef::KEEP_VISIBLE;
/// Property reference for `split_axis`, the pane axis of a `Split` (§10, §22.4).
pub const SPLIT_AXIS: PropertyRef = PropertyRef::SPLIT_AXIS;
/// Property reference for `icon`, the semantic icon of a `Button` or `Toggle` (§7.4, §22.4).
pub const ICON: PropertyRef = PropertyRef::ICON;
/// Property reference for `column_units`, per-column units of a `Table` or `Tree` (§8).
pub const COLUMN_UNITS: PropertyRef = PropertyRef::COLUMN_UNITS;
/// Property reference for `column_sensitivities`, per-column sensitivity of a `Table` or `Tree`
/// (§8).
pub const COLUMN_SENSITIVITIES: PropertyRef = PropertyRef::COLUMN_SENSITIVITIES;
/// Property reference for `horizontal_alignment` (§7.4).
pub const HORIZONTAL_ALIGNMENT: PropertyRef = PropertyRef::HORIZONTAL_ALIGNMENT;
/// Property reference for `vertical_alignment` (§7.4).
pub const VERTICAL_ALIGNMENT: PropertyRef = PropertyRef::VERTICAL_ALIGNMENT;
/// Property reference for `grow` (§7.4).
pub const GROW: PropertyRef = PropertyRef::GROW;
/// Property reference for `shrink` (§7.4).
pub const SHRINK: PropertyRef = PropertyRef::SHRINK;
/// Property reference for `minimum_size` (§7.4).
pub const MINIMUM_SIZE: PropertyRef = PropertyRef::MINIMUM_SIZE;
/// Property reference for `maximum_size` (§7.4).
pub const MAXIMUM_SIZE: PropertyRef = PropertyRef::MAXIMUM_SIZE;
/// Property reference for `preferred_size` (§7.4).
pub const PREFERRED_SIZE: PropertyRef = PropertyRef::PREFERRED_SIZE;
/// Property reference for `spacing_role` (§7.4).
pub const SPACING_ROLE: PropertyRef = PropertyRef::SPACING_ROLE;
/// Property reference for `padding_role` (§7.4).
pub const PADDING_ROLE: PropertyRef = PropertyRef::PADDING_ROLE;
/// Model item property `tree_depth`: depth in a hierarchical model's preorder, 0 for a root (§8).
pub const TREE_DEPTH: PropertyRef = PropertyRef::TREE_DEPTH;
/// Model item property `descendant_count`: subtree size excluding the item (§8).
pub const DESCENDANT_COUNT: PropertyRef = PropertyRef::DESCENDANT_COUNT;

// =============================================================================
// Ergonomic Event Type Constants (§7.6, §29)
// =============================================================================

/// Event type reference for momentary control activation (`ACTIVATE`, §7.6, §29).
pub const ACTIVATE: TypeRef = TypeRef::EVENT_ACTIVATE;
/// Event type reference for value change (`VALUE_CHANGED`, §7.6).
pub const VALUE_CHANGED: TypeRef = TypeRef::EVENT_VALUE_CHANGED;
/// Event type reference for selection change (`SELECTION_CHANGED`, §7.6). An event with no `value`
/// reports a user-cleared selection; [`Event::selection_change`] tells it from a selected item.
pub const SELECTION_CHANGED: TypeRef = TypeRef::EVENT_SELECTION_CHANGED;
/// Event type reference for text edit (`TEXT_EDIT`, §7.6, §22.6).
pub const TEXT_EDIT: TypeRef = TypeRef::EVENT_TEXT_EDIT;
/// Event type reference for expansion toggle (`EXPANSION_CHANGED`, §7.6).
pub const EXPANSION_CHANGED: TypeRef = TypeRef::EVENT_EXPANSION_CHANGED;
/// Event type reference for viewport change (`VIEWPORT_CHANGED`, §7.6).
pub const VIEWPORT_CHANGED: TypeRef = TypeRef::EVENT_VIEWPORT_CHANGED;
