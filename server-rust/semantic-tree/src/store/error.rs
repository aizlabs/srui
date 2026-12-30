use crate::ids::{ItemId, ModelId, NodeId, TypeRef};
use std::fmt;

/// How a hierarchical model's cached items break the preorder shape that `tree_depth` and
/// `descendant_count` declare (§8, §26).
///
/// Every check reads cached items only: a sparse replica and the authoritative store reach the
/// same verdict for the same cache, and an uncached neighbour is never guessed at (§6.3, §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelTreeViolation {
    /// `tree_depth` or `descendant_count` is not a non-negative integer.
    InvalidProperty {
        /// Registry name of the offending property.
        property: &'static str,
    },
    /// `index + descendant_count` reaches or passes `item_count`.
    DescendantCountOutOfRange {
        descendant_count: u64,
        item_count: u64,
    },
    /// No valid preorder reaches the item's depth through the preceding indices: depth grows by
    /// at most one level per index, index 0 is a root, and the position right after a cached
    /// item's span is no deeper than that item.
    DepthJump {
        tree_depth: u64,
        /// The deepest depth any forest consistent with the preceding cached items allows here.
        deepest_reachable: u64,
    },
    /// The item lies inside a cached item's span without being deeper than it, its own span
    /// runs past that item's span, or it directly follows a span — including a leaf's empty
    /// span — while being deeper than the span's owner.
    OutsideParentSpan {
        /// Index of the cached item whose span the item violates.
        parent_index: u64,
    },
}

impl ModelTreeViolation {
    /// Canonical conformance code (§32).
    pub fn conformance_code(&self) -> &'static str {
        match self {
            Self::InvalidProperty { .. } => "invalid_model_tree_property",
            Self::DescendantCountOutOfRange { .. } => "model_tree_descendant_count_out_of_range",
            Self::DepthJump { .. } => "model_tree_depth_jump",
            Self::OutsideParentSpan { .. } => "model_tree_outside_parent_span",
        }
    }
}

impl fmt::Display for ModelTreeViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidProperty { property } => {
                write!(f, "{} is not a non-negative integer", property)
            }
            Self::DescendantCountOutOfRange {
                descendant_count,
                item_count,
            } => write!(
                f,
                "descendant_count {} runs past item_count {}",
                descendant_count, item_count
            ),
            Self::DepthJump {
                tree_depth,
                deepest_reachable,
            } => write!(
                f,
                "tree_depth {} is deeper than the preceding items allow (at most {})",
                tree_depth, deepest_reachable
            ),
            Self::OutsideParentSpan { parent_index } => write!(
                f,
                "item breaks the subtree span of the item at index {}",
                parent_index
            ),
        }
    }
}

/// Errors returned by `SemanticStore` mutation operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// Attempted to create a node using a `NodeId` that was already used in this session (§6.2).
    NodeIdAlreadyUsed(NodeId),
    /// The specified node was not found in the store.
    NodeNotFound(NodeId),
    /// The specified parent node was not found in the store.
    ParentNotFound(NodeId),
    /// Reordering children received an invalid list of child IDs (must be an exact permutation).
    InvalidChildrenReorder { parent_id: NodeId, reason: String },
    /// Moving a node would create a parent-child cycle in the graph.
    CycleDetected {
        node_id: NodeId,
        target_parent: NodeId,
    },
    /// Operation exceeds the configured maximum tree depth limit (§26).
    MaxTreeDepthExceeded { limit: usize, actual: usize },
    /// Operation exceeds the configured maximum node count limit (§26).
    MaxNodeCountExceeded { limit: usize, current: usize },
    /// Operation exceeds the configured maximum string length limit (§26).
    MaxStringLengthExceeded { limit: usize, actual: usize },
    /// Operation exceeds the configured maximum value nesting depth (§26).
    MaxValueDepthExceeded { limit: usize, actual: usize },
    /// Value list exceeds the configured maximum element count (§26).
    MaxListLengthExceeded { limit: usize, actual: usize },
    /// Small record exceeds the configured maximum properties count (§26).
    MaxRecordPropertiesExceeded { limit: usize, actual: usize },
    /// Operation exceeds the configured maximum model count limit (§26).
    MaxModelCountExceeded { limit: usize, current: usize },
    /// Collection model exceeds the configured maximum cached items limit (§26).
    MaxCachedItemsPerModelExceeded {
        limit: usize,
        current: usize,
        attempted: usize,
    },
    /// Model mutation operation exceeds the configured maximum items limit (§26).
    MaxItemsPerModelOperationExceeded { limit: usize, actual: usize },
    /// Invalid model delete parameters (e.g. combined identity and range selectors, §8, §13).
    InvalidModelDelete(String),
    /// The specified child insertion index is out of bounds for the parent's current children list.
    ChildIndexOutOfBounds { index: usize, count: usize },
    /// Attempted to create a model using a `ModelId` that was already used in this session (§6.2, §8).
    ModelIdAlreadyUsed(ModelId),
    /// The specified model was not found in the store.
    ModelNotFound(ModelId),
    /// The specified item was not found in the collection model cache.
    ItemNotFound(ItemId),
    /// Operation index is out of bounds for the collection model.
    ModelIndexOutOfBounds { index: u64, count: u64 },
    /// Attempted to insert a duplicate ItemId into the collection model.
    DuplicateItemId { model_id: ModelId, item_id: ItemId },
    /// A List/Table/Tree promoted selection (`value`) is not an `ItemId`, or is held while the
    /// node's `selection_mode` is absent or `none` (§6.3, §7.4, §8).
    InvalidCollectionSelection { node_id: NodeId, reason: String },
    /// A `keep_visible` value is not an `ItemId`, or is held by a node that is not a model-backed
    /// `List`, `Table` or `Tree` (§6.3, §8).
    InvalidKeepVisible { node_id: NodeId, reason: String },
    /// A `shortcut` value is not in the closed canonical grammar (§4 inv. 13, §26).
    InvalidShortcut { node_id: NodeId, reason: String },
    /// A `shortcut` was set on a node type that does not admit one (§7.4).
    ShortcutNotAdmitted { node_id: NodeId, node_type: TypeRef },
    /// Another node in the same `Surface` already holds this `shortcut` (§7.4).
    DuplicateShortcut {
        node_id: NodeId,
        existing: NodeId,
        shortcut: String,
    },
    /// A `split_axis` value is not `SplitAxis` `side_by_side` or `stacked` (§4 inv. 13).
    InvalidSplitAxis { node_id: NodeId, reason: String },
    /// A `split_axis` was set on a node type other than `Split` (§4 inv. 13, §7.3).
    SplitAxisNotAdmitted { node_id: NodeId, node_type: TypeRef },
    /// A `Split` already holds [`crate::MAX_SPLIT_PANES`] panes, so it cannot gain another (§26).
    MaxSplitPanesExceeded { split_id: NodeId, limit: usize },
    /// The `items` of a `ChoiceGroup` or `Select` are not a list of choices (§4 inv. 13, §7.4).
    InvalidChoiceItems { node_id: NodeId, reason: String },
    /// The `value` of a `ChoiceGroup`, `Select` or `Tabs` is not a valid selection (§4 inv. 13).
    InvalidChoiceSelection { node_id: NodeId, reason: String },
    /// A `Dialog` would be presented while another one of the same window is (§4 inv. 13).
    DialogAlreadyPresented { node_id: NodeId, existing: NodeId },
    /// A bare `return` or `escape` shortcut is not on a `Button` inside a `Dialog` (§7.4).
    DialogShortcutOutsideDialog { node_id: NodeId, shortcut: String },
    /// A `column_units` value is not a list of unit tokens from the closed set (§4 inv. 13, §8).
    InvalidColumnUnits { node_id: NodeId, reason: String },
    /// A `column_sensitivities` value is not a list of `ColumnSensitivity` values (§4 inv. 13).
    InvalidColumnSensitivities { node_id: NodeId, reason: String },
    /// `column_units` or `column_sensitivities` was set on a node type other than `Table` or
    /// `Tree` (§4 inv. 13, §8).
    ColumnMetadataNotAdmitted {
        node_id: NodeId,
        node_type: TypeRef,
        property: &'static str,
    },
    /// At the end of a commit, `column_units` or `column_sensitivities` has a length other than
    /// that of `columns` (§4 inv. 13, §8, §12.1).
    ColumnMetadataLengthMismatch {
        node_id: NodeId,
        property: &'static str,
        length: usize,
        columns: usize,
    },
    /// A commit set or cleared `columns` but not `column_units` or `column_sensitivities`, which
    /// the node still holds, so the list would describe the old column positions (§4 inv. 13,
    /// §8, §12.1).
    ColumnMetadataNotRestated {
        node_id: NodeId,
        property: &'static str,
    },
    /// A model item's `tree_depth` reaches the configured `max_model_tree_depth`, which counts
    /// levels, so `tree_depth` must stay below it (§8, §26).
    MaxModelTreeDepthExceeded {
        model_id: ModelId,
        index: u64,
        limit: usize,
        tree_depth: u64,
    },
    /// A model's cached items break the preorder shape declared by `tree_depth` and
    /// `descendant_count` (§8, §12.1, §26).
    InvalidModelTree {
        model_id: ModelId,
        index: u64,
        violation: ModelTreeViolation,
    },
    /// Generic operation error when applying a wire operation.
    OperationError(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NodeIdAlreadyUsed(id) => write!(
                f,
                "NodeId {} has already been used in this session and cannot be reused (§6.2)",
                id
            ),
            Self::NodeNotFound(id) => write!(f, "node {} not found in store", id),
            Self::ParentNotFound(id) => write!(f, "parent node {} not found in store", id),
            Self::InvalidChildrenReorder { parent_id, reason } => write!(
                f,
                "invalid child permutation for parent {}: {}",
                parent_id, reason
            ),
            Self::CycleDetected {
                node_id,
                target_parent,
            } => write!(
                f,
                "cycle detected: moving node {} under {} creates an ancestor loop",
                node_id, target_parent
            ),
            Self::MaxTreeDepthExceeded { limit, actual } => write!(
                f,
                "tree depth limit exceeded: max allowed is {}, attempted depth is {}",
                limit, actual
            ),
            Self::MaxNodeCountExceeded { limit, current } => write!(
                f,
                "node count limit exceeded: max allowed is {}, current count is {}",
                limit, current
            ),
            Self::MaxStringLengthExceeded { limit, actual } => write!(
                f,
                "string length limit exceeded: max allowed is {} bytes, actual length is {}",
                limit, actual
            ),
            Self::MaxValueDepthExceeded { limit, actual } => write!(
                f,
                "value nesting depth limit exceeded: max allowed is {}, actual depth is {}",
                limit, actual
            ),
            Self::MaxListLengthExceeded { limit, actual } => write!(
                f,
                "list length limit exceeded: max allowed is {} elements, actual length is {}",
                limit, actual
            ),
            Self::MaxRecordPropertiesExceeded { limit, actual } => write!(
                f,
                "record properties limit exceeded: max allowed is {}, actual count is {}",
                limit, actual
            ),
            Self::MaxModelCountExceeded { limit, current } => write!(
                f,
                "model count limit exceeded: max allowed is {}, current count is {}",
                limit, current
            ),
            Self::MaxCachedItemsPerModelExceeded {
                limit,
                current,
                attempted,
            } => write!(
                f,
                "cached items per model limit exceeded: max allowed is {}, current cached is {}, attempted is {}",
                limit, current, attempted
            ),
            Self::MaxItemsPerModelOperationExceeded { limit, actual } => write!(
                f,
                "items per model operation limit exceeded: max allowed is {}, actual count is {}",
                limit, actual
            ),
            Self::InvalidModelDelete(reason) => {
                write!(f, "invalid model delete: {}", reason)
            }
            Self::ChildIndexOutOfBounds { index, count } => write!(
                f,
                "child index {} out of bounds (current child count: {})",
                index, count
            ),
            Self::ModelIdAlreadyUsed(id) => write!(
                f,
                "ModelId {} has already been used in this session and cannot be reused (§6.2)",
                id
            ),
            Self::ModelNotFound(id) => write!(f, "model {} not found in store", id),
            Self::ItemNotFound(id) => write!(f, "item {} not found in model", id),
            Self::ModelIndexOutOfBounds { index, count } => write!(
                f,
                "model index {} out of bounds (item count: {})",
                index, count
            ),
            Self::DuplicateItemId { model_id, item_id } => write!(
                f,
                "duplicate item ID {} in model {}",
                item_id, model_id
            ),
            Self::InvalidCollectionSelection { node_id, reason } => write!(
                f,
                "invalid promoted selection on collection node {}: {}",
                node_id, reason
            ),
            Self::InvalidKeepVisible { node_id, reason } => {
                write!(f, "invalid keep_visible on node {}: {}", node_id, reason)
            }
            Self::InvalidShortcut { node_id, reason } => {
                write!(f, "invalid shortcut on node {}: {}", node_id, reason)
            }
            Self::ShortcutNotAdmitted { node_id, node_type } => write!(
                f,
                "node {} of type {} does not admit a shortcut",
                node_id, node_type
            ),
            Self::DuplicateShortcut {
                node_id,
                existing,
                shortcut,
            } => write!(
                f,
                "shortcut {:?} on node {} is already held by node {} in the same Surface",
                shortcut, node_id, existing
            ),
            Self::InvalidSplitAxis { node_id, reason } => {
                write!(f, "invalid split_axis on node {}: {}", node_id, reason)
            }
            Self::SplitAxisNotAdmitted { node_id, node_type } => write!(
                f,
                "node {} of type {} does not admit split_axis; only a Split does",
                node_id, node_type
            ),
            Self::MaxSplitPanesExceeded { split_id, limit } => write!(
                f,
                "split {} already holds {} panes, the most a Split admits (§26)",
                split_id, limit
            ),
            Self::InvalidChoiceItems { node_id, reason } => {
                write!(f, "invalid items on node {}: {}", node_id, reason)
            }
            Self::InvalidChoiceSelection { node_id, reason } => {
                write!(f, "invalid selection on node {}: {}", node_id, reason)
            }
            Self::DialogAlreadyPresented { node_id, existing } => write!(
                f,
                "dialog {} cannot be presented while dialog {} is presented in the same window",
                node_id, existing
            ),
            Self::DialogShortcutOutsideDialog { node_id, shortcut } => write!(
                f,
                "shortcut \"{}\" on node {} is admitted only on a Button inside a Dialog",
                shortcut, node_id
            ),
            Self::InvalidColumnUnits { node_id, reason } => {
                write!(f, "invalid column_units on node {}: {}", node_id, reason)
            }
            Self::InvalidColumnSensitivities { node_id, reason } => {
                write!(f, "invalid column_sensitivities on node {}: {}", node_id, reason)
            }
            Self::ColumnMetadataNotAdmitted {
                node_id,
                node_type,
                property,
            } => write!(
                f,
                "node {} of type {} does not admit {}; only a Table or Tree does",
                node_id, node_type, property
            ),
            Self::ColumnMetadataLengthMismatch {
                node_id,
                property,
                length,
                columns,
            } => write!(
                f,
                "{} on node {} has {} entries but columns has {}",
                property, node_id, length, columns
            ),
            Self::ColumnMetadataNotRestated { node_id, property } => write!(
                f,
                "columns on node {} changed but {} was not set or cleared in the same commit",
                node_id, property
            ),
            Self::MaxModelTreeDepthExceeded {
                model_id,
                index,
                limit,
                tree_depth,
            } => write!(
                f,
                "model tree depth limit exceeded: item at index {} of model {} has tree_depth {}, but max_model_tree_depth is {} levels",
                index, model_id, tree_depth, limit
            ),
            Self::InvalidModelTree {
                model_id,
                index,
                violation,
            } => write!(
                f,
                "invalid model tree: item at index {} of model {}: {}",
                index, model_id, violation
            ),
            Self::OperationError(msg) => write!(f, "operation application error: {}", msg),
        }
    }
}

impl std::error::Error for StoreError {}

impl StoreError {
    /// Returns the canonical conformance error code for this store error (§32).
    pub fn conformance_code(&self) -> &'static str {
        match self {
            Self::NodeIdAlreadyUsed(_) => "node_id_already_used",
            Self::NodeNotFound(_) => "node_not_found",
            Self::ParentNotFound(_) => "parent_not_found",
            Self::InvalidChildrenReorder { .. } => "invalid_children_reorder",
            Self::CycleDetected { .. } => "cycle_detected",
            Self::MaxTreeDepthExceeded { .. } => "max_tree_depth_exceeded",
            Self::MaxNodeCountExceeded { .. } => "max_node_count_exceeded",
            Self::MaxStringLengthExceeded { .. } => "max_string_length_exceeded",
            Self::MaxValueDepthExceeded { .. } => "max_value_depth_exceeded",
            Self::MaxListLengthExceeded { .. } => "max_list_length_exceeded",
            Self::MaxRecordPropertiesExceeded { .. } => "max_record_properties_exceeded",
            Self::MaxModelCountExceeded { .. } => "max_model_count_exceeded",
            Self::MaxCachedItemsPerModelExceeded { .. } => "max_cached_items_per_model_exceeded",
            Self::MaxItemsPerModelOperationExceeded { .. } => {
                "max_items_per_model_operation_exceeded"
            }
            Self::InvalidModelDelete(_) => "invalid_model_delete",
            Self::ChildIndexOutOfBounds { .. } => "child_index_out_of_bounds",
            Self::ModelIdAlreadyUsed(_) => "model_id_already_used",
            Self::ModelNotFound(_) => "model_not_found",
            Self::ItemNotFound(_) => "item_not_found",
            Self::ModelIndexOutOfBounds { .. } => "model_index_out_of_bounds",
            Self::DuplicateItemId { .. } => "duplicate_item_id",
            Self::InvalidCollectionSelection { .. } => "invalid_collection_selection",
            Self::InvalidKeepVisible { .. } => "invalid_keep_visible",
            Self::InvalidShortcut { .. } => "invalid_shortcut",
            Self::ShortcutNotAdmitted { .. } => "shortcut_not_admitted",
            Self::DuplicateShortcut { .. } => "duplicate_shortcut",
            Self::InvalidSplitAxis { .. } => "invalid_split_axis",
            Self::SplitAxisNotAdmitted { .. } => "split_axis_not_admitted",
            Self::MaxSplitPanesExceeded { .. } => "max_split_panes_exceeded",
            Self::InvalidChoiceItems { .. } => "invalid_choice_items",
            Self::InvalidChoiceSelection { .. } => "invalid_choice_selection",
            Self::DialogAlreadyPresented { .. } => "dialog_already_presented",
            Self::DialogShortcutOutsideDialog { .. } => "dialog_shortcut_outside_dialog",
            Self::InvalidColumnUnits { .. } => "invalid_column_units",
            Self::InvalidColumnSensitivities { .. } => "invalid_column_sensitivities",
            Self::ColumnMetadataNotAdmitted { .. } => "column_metadata_not_admitted",
            Self::ColumnMetadataLengthMismatch { .. } => "column_metadata_length_mismatch",
            Self::ColumnMetadataNotRestated { .. } => "column_metadata_not_restated",
            Self::MaxModelTreeDepthExceeded { .. } => "max_model_tree_depth_exceeded",
            Self::InvalidModelTree { violation, .. } => violation.conformance_code(),
            Self::OperationError(_) => "operation_error",
        }
    }
}
