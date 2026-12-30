//! SRUI Semantic Tree: in-memory core types, identifiers, value representations, and node store.
//!
//! Conforms to SRUI Specification v0.4:
//! - §4: Architectural invariants (§4 inv. 13 unknown required semantics fail explicitly)
//! - §6.1: Core object list ([`Event`], [`CapabilitySet`])
//! - §6.2: Node identity ([`NodeId`])
//! - §6.3: State ownership ([`SemanticStore`]); a List/Table/Tree `value` holding an `ItemId` is a
//!   selection explicitly promoted to semantic state ([`Node::promoted_selection`])
//! - §6.4: Type and property references, namespaces ([`TypeRef`], [`PropertyRef`], [`STANDARD_NAMESPACE_ID`])
//! - §6.5: Typed value representation ([`Value`], semantic tuples, lists, small records)
//! - §7.6: Standard events ([`Event`], [`STANDARD_EVENTS`])
//! - §7.7: Semantic input routing ([`Event`], [`EventId`]); the standard `shortcut` property's
//!   closed canonical grammar and node-type admission ([`Shortcut`], [`shortcut_behavior`],
//!   [`MAX_SHORTCUT_BYTES`]), checked at decode and apply (§4 inv. 13, §22.5, §26)
//! - §12: Persistent object graph and mutation stream
//! - §12.1: Revisions and transactions ([`Revision`], [`Transaction`], [`Operation`])
//! - §12.2: Commits are state-consistency boundaries, not render frames
//! - §8: Collection models ([`Model`]) and the cache-independent promoted-selection rules
//!   ([`is_selectable_collection`], [`StoreError::InvalidCollectionSelection`]); hierarchical
//!   models in depth-first preorder, shaped by the item properties `tree_depth` and
//!   `descendant_count` ([`Model::validate_tree_shape`], [`ModelTreeViolation`])
//! - §13: Core mutation operations ([`SemanticStore`])
//! - §14: Resource model (large blobs are resources, not properties)
//! - §15: Capability negotiation ([`CapabilitySet`], [`Profile`], [`ServerCapabilities`])
//! - §26: Mandatory limits ([`StoreLimits`], including [`DEFAULT_MAX_MODEL_TREE_DEPTH`])
//! - §7.3, §10, §22.4: the standard `Split` container: its `split_axis` property
//!   ([`StandardSplitAxis`], [`parse_split_axis`]), checked at decode and apply, and at most
//!   [`MAX_SPLIT_PANES`] panes (§4 inv. 13, §26)
//! - §8: per-column metadata of a `Table` or `Tree`, `column_units` ([`ColumnUnit`]) and
//!   `column_sensitivities` ([`StandardColumnSensitivity`]), parallel to `columns`, checked at
//!   decode and apply, undeclared when absent ([`column_metadata`]) (§4 inv. 13, §26)
//! - §7.2, §7.6, §22.4: the choice controls `ChoiceGroup` and `Select` (choices in `items`, the
//!   selection in `value`, [`parse_choices`], [`check_choice_state`]), the page container `Tabs`
//!   ([`tabs_page_item_id`]) and the `Dialog` container: at most one presented per window, and
//!   the dialog keys `return` and `escape` on its `Button`s ([`dialog_is_presented`],
//!   [`Shortcut::is_dialog_key`]), checked at apply (§4 inv. 13)
//! - §7.1, §7.2, §22.4: the shell command strips `Menu` and `Toolbar`: where each may stand and
//!   what each may hold ([`menu_placement`], [`admits_menu_item`], [`admits_toolbar_item`]),
//!   checked at apply, and the `icon` of a `Button` or `Toggle` ([`StandardIcon`],
//!   [`parse_icon`]), checked at decode and apply (§4 inv. 13)

pub mod capability;
pub mod choice;
pub mod columns;
pub mod dialog;
pub mod event;
pub mod ids;
pub mod model;
pub mod shell;
pub mod shortcut;
pub mod split;
pub mod store;
pub mod transaction;
pub mod value;
pub mod wire;

pub use capability::{
    CapabilitySet, NegotiationError, ParseProfileError, Profile, ServerCapabilities,
    PROFILE_CODING, PROFILE_MEDIA_SURFACE, PROFILE_RICHTEXT, PROFILE_STANDARD_WIDGETS,
    PROFILE_TERMINAL, PROFILE_VECTOR_SCENE,
};

pub use event::{
    ClientInstanceId, EditSeq, Event, EventId, EventIdLengthError, EventValidationError,
    SelectionChange, MAX_EVENT_ID_BYTES,
};
pub use ids::{
    lookup_standard_enum, lookup_standard_enum_value, lookup_standard_event,
    lookup_standard_node_type, lookup_standard_operation, lookup_standard_property,
    resolve_standard_enum_value, resolve_standard_event, resolve_standard_node_type,
    resolve_standard_property, standard_enum_name, standard_enum_value_name, standard_event_name,
    standard_node_type_name, standard_operation_name, standard_property_name, ItemId, ModelId,
    NodeId, ParseResourceHashError, PropertyRef, RegistryLookupError, ResourceHash,
    StandardActionRole, StandardColumnSensitivity, StandardHorizontalAlignment, StandardIcon,
    StandardImportance, StandardInputRole, StandardPaddingRole, StandardSelectionMode,
    StandardSpacingRole, StandardSplitAxis, StandardTextRole, StandardTogglePresentationHint,
    StandardValidationState, StandardVerticalAlignment, StandardVisibility, TypeRef,
    STANDARD_ENUMS, STANDARD_EVENTS, STANDARD_NAMESPACE_ID, STANDARD_NODE_TYPES,
    STANDARD_OPERATIONS, STANDARD_PROPERTIES,
};

pub use columns::{
    admits_column_metadata, column_metadata, parse_column_sensitivities, parse_column_units,
    ColumnMetadata, ColumnSensitivitiesError, ColumnTouch, ColumnUnit, ColumnUnitsError,
    COLUMN_SENSITIVITY_ENUM_ID,
};

pub use choice::{
    check_choice_state, choice_value, choices_value, is_choice_control, is_tabs, parse_choices,
    tabs_page_item_id, tabs_page_node_id, Choice, ChoiceItemsError, ChoiceSelectionError,
    ChoiceStateError,
};

pub use dialog::{dialog_is_presented, is_dialog, is_dialog_key_value};

pub use model::{Model, ModelItem};

pub use shell::{
    admits_icon, admits_menu_item, admits_toolbar_item, is_context_menu_host, is_menu,
    is_search_role, is_toolbar, menu_placement, parse_icon, IconError, MenuPlacement, ICON_ENUM_ID,
};

pub use shortcut::{
    escape_token, shortcut_behavior, NamedKey, Shortcut, ShortcutBehavior, ShortcutError,
    ShortcutKey, MAX_SHORTCUT_BYTES,
};

pub use split::{
    effective_split_axis, is_split, parse_split_axis, SplitAxisError, MAX_SPLIT_PANES,
    SPLIT_AXIS_ENUM_ID,
};

pub use store::{
    is_selectable_collection, ModelTreeViolation, Node, SemanticStore, StoreError, StoreLimits,
    DEFAULT_MAX_CACHED_ITEMS_PER_MODEL, DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION,
    DEFAULT_MAX_MODEL_COUNT, DEFAULT_MAX_MODEL_TREE_DEPTH, DEFAULT_MAX_NODE_COUNT,
    DEFAULT_MAX_STRING_LENGTH, DEFAULT_MAX_TRANSACTION_OPERATIONS, DEFAULT_MAX_TREE_DEPTH,
};

pub use transaction::{
    AuthoritativeCommit, CoalescedScalarDelta, DeliveredTransaction, Operation, ResyncSnapshot,
    Revision, Transaction, TxnError,
};

pub use value::{
    EdgeInsets, EnumToken, Point, Property, Range, Rect, Size, SmallRecord, Value,
    ValueConversionError,
};

pub use wire::{
    decode_event, decode_message, decode_node_record, decode_operation, decode_transaction,
    decode_value, encode_event, encode_event_ref, encode_message, encode_node_record,
    encode_node_record_ref, encode_operation, encode_operation_ref, encode_transaction,
    encode_transaction_ref, encode_value, encode_value_ref, NodeRecord, WireError,
};
