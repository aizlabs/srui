//! Mutable authoritative in-memory semantic graph store (§6.2, §6.3, §8, §13, §26).
//!
//! A `List`, `Table` or `Tree` may carry a server-promoted selection in its standard `value`
//! property (§6.3 "explicitly promoted to semantic state", §7.6, §8). The store enforces only the
//! cache-independent rules, identically on every replica: the value is an `ItemId` (never a row
//! index), and it is held only while `selection_mode` is `single` or `multiple`. Whether the item
//! exists is not checked here, because a sparse replica may legitimately not cache it; the SDK
//! refuses an unknown item against the authoritative store instead.
//!
//! Standard property 31 `shortcut` (§4 inv. 13, §7.4, §7.7, §22.5, §26) is checked on every
//! mutation that can set it or change its scope: the value must be in the closed canonical
//! grammar of [`crate::shortcut`], the node type must admit it, and no two nodes of one tree —
//! the window-owning root `Surface` and everything under it, nested `Surface`s included, since
//! the renderer mounts those inline in the same window — may hold the same shortcut. Checks run per operation, like every other store rule, so the Swift replica
//! reaches the same verdict at the same operation index.
//!
//! A hierarchical model's shape (standard item properties 32 `tree_depth` and 33
//! `descendant_count`, §8) is checked once per transaction, after the last operation that touches
//! the model ([`SemanticStore::validate_model_tree`]), because a structural edit inside a subtree
//! needs a `MODEL_INSERT`/`MODEL_DELETE` and the ancestors' `MODEL_UPDATE` together. The §26 limit
//! `max_model_tree_depth` bounds it.
//!
//! The standard `keep_visible` property (§4 inv. 13, §6.3, §8, §22.7) is a server-hinted
//! keep-in-view item: presentation guidance, never selection. The store enforces its
//! cache-independent rules on the resulting property set of `CREATE_NODE`, `SET_PROPERTY`,
//! `CLEAR_PROPERTY` and `BATCH_PROPERTY_SET`: the value is an `ItemId`, and it is held only by a
//! `List`, `Table` or `Tree` that has a `model_ref`, so clearing `model_ref` while it is held is
//! refused. As with a promoted selection, item presence is checked only against the
//! authoritative store, by the SDK.
//!
//! The standard `Split` container (§4 inv. 13, §7.3, §10, §26; [`crate::split`]): its
//! `split_axis` must be `SplitAxis` `side_by_side` or `stacked` and is admitted on no other node
//! type (checked on `CREATE_NODE`, `SET_PROPERTY` and `BATCH_PROPERTY_SET`), and a `CREATE_NODE`
//! or `MOVE_NODE` that would give a `Split` more than [`crate::MAX_SPLIT_PANES`] children is
//! refused.
//!
//! Per-column metadata of a `Table` or `Tree` (§4 inv. 13, §8, §26; [`crate::columns`]):
//! `column_units` and `column_sensitivities` must parse and are admitted on no other node type
//! (checked on `CREATE_NODE`, `SET_PROPERTY` and `BATCH_PROPERTY_SET`, value first, then type).
//! Their lengths against `columns` are checked by [`SemanticStore::validate_column_metadata_lengths`]
//! after the last operation of a transaction that touches any of the three, so a commit that
//! changes `columns` alone to another length is refused; a commit that sets or clears `columns`
//! must also restate each list the node keeps ([`SemanticStore::validate_column_metadata_commit`]).

//!
//! The choice controls and the `Dialog` container (§4 inv. 13, §7.2, §7.6, §22.4;
//! [`crate::choice`], [`crate::dialog`]): on a `ChoiceGroup` or `Select`, `items` must be a list
//! of choices and `value` the `ItemId` of one of them; on a `Tabs`, `value` must be an `ItemId`
//! (checked on the properties the node would hold after `CREATE_NODE`, `SET_PROPERTY`,
//! `CLEAR_PROPERTY` and `BATCH_PROPERTY_SET`). At most one `Dialog` of a tree is presented, and
//! the dialog keys `return` and `escape` are admitted only on a `Button` inside a `Dialog` and
//! are unique within the nearest one (also checked on `MOVE_NODE`).
//!
//! The shell command strips and the `icon` of an action control (§4 inv. 13, §7.2, §22.4;
//! [`crate::shell`]): a `Menu` stands under a `Surface` that has no parent (a menu-bar menu),
//! a `Menu` (a submenu) or a `List`, `Table` or `Tree` (its one context menu) and holds only
//! `Button`, `Toggle`, `Separator` and `Menu`; a `Toolbar` stands under a `Surface` that has no
//! parent, one per `Surface`, and holds only `Button`, `Toggle`, `ChoiceGroup`, `Select`,
//! `Spacer` and a `TextInput` whose `role` is `search` (checked on `CREATE_NODE` and
//! `MOVE_NODE`, and on every operation that changes such a `TextInput`'s `role`). `icon` must be
//! a value of `Icon` and is admitted only on `Button` and `Toggle` (checked on `CREATE_NODE`,
//! `SET_PROPERTY` and `BATCH_PROPERTY_SET`, value first, then type).

pub mod error;
pub mod limits;
pub mod node;

pub use error::{ModelTreeViolation, StoreError};
pub use limits::{
    StoreLimits, DEFAULT_MAX_CACHED_ITEMS_PER_MODEL, DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION,
    DEFAULT_MAX_MODEL_COUNT, DEFAULT_MAX_MODEL_TREE_DEPTH, DEFAULT_MAX_TRANSACTION_OPERATIONS,
};
pub use node::Node;

use crate::choice::{check_choice_state, ChoiceStateError};
use crate::columns::{
    admits_column_metadata, check_column_metadata_value, column_metadata_property_name,
    is_column_metadata_property,
};
use crate::dialog::{dialog_is_presented, is_dialog, is_dialog_key_value};
use crate::ids::{ItemId, ModelId, NodeId, PropertyRef, StandardSelectionMode, TypeRef};
use crate::model::{Model, ModelItem};
use crate::shell::{
    admits_icon, admits_menu_item, admits_toolbar_item, is_menu, is_toolbar, menu_placement,
    parse_icon, MenuPlacement,
};
use crate::shortcut::{shortcut_behavior, Shortcut, ShortcutError};
use crate::split::{is_split, parse_split_axis, MAX_SPLIT_PANES};
use crate::transaction::{Operation, Revision};
use crate::value::Value;
use std::collections::{HashMap, HashSet};

/// Default maximum allowed tree depth (§26).
pub const DEFAULT_MAX_TREE_DEPTH: usize = 64;
/// Default maximum allowed total node count (§26).
pub const DEFAULT_MAX_NODE_COUNT: usize = 100_000;
/// Default maximum allowed property string length in bytes (§26).
pub const DEFAULT_MAX_STRING_LENGTH: usize = 1024 * 1024; // 1 MiB

/// Returns `true` for the collection node types whose `value` is a promoted selection (§7.6, §8).
pub fn is_selectable_collection(node_type: TypeRef) -> bool {
    node_type == TypeRef::LIST || node_type == TypeRef::TABLE || node_type == TypeRef::TREE
}

/// Validates the promoted-selection invariant of one collection node's resulting properties.
///
/// `value` and `selection_mode` are the values the node would hold after the mutation. Both
/// rules are cache-independent so every replica reaches the same verdict (§12.1).
fn validate_collection_selection(
    node_id: NodeId,
    node_type: TypeRef,
    value: Option<&Value>,
    selection_mode: Option<&Value>,
) -> Result<(), StoreError> {
    if !is_selectable_collection(node_type) {
        return Ok(());
    }
    let Some(value) = value else {
        return Ok(());
    };
    if !matches!(value, Value::ItemId(_)) {
        return Err(StoreError::InvalidCollectionSelection {
            node_id,
            reason: "a promoted selection must be an ItemId, never a row index or other value"
                .to_string(),
        });
    }
    let selectable = selection_mode
        .and_then(Value::as_enum_token)
        .and_then(|token| StandardSelectionMode::try_from(token).ok())
        .is_some_and(|mode| mode != StandardSelectionMode::None);
    if !selectable {
        return Err(StoreError::InvalidCollectionSelection {
            node_id,
            reason: "selection_mode is none or absent, so no selection can be promoted".to_string(),
        });
    }
    Ok(())
}

/// Validates the `keep_visible` invariant of one node's resulting properties (§6.3, §8).
///
/// `keep_visible` and `model_ref` are the values the node would hold after the mutation. The
/// rules are cache-independent so every replica reaches the same verdict (§12.1).
fn validate_keep_visible(
    node_id: NodeId,
    node_type: TypeRef,
    keep_visible: Option<&Value>,
    model_ref: Option<&Value>,
) -> Result<(), StoreError> {
    let Some(keep_visible) = keep_visible else {
        return Ok(());
    };
    let reason = if !is_selectable_collection(node_type) {
        "keep_visible is admitted only on a model-backed List, Table or Tree"
    } else if !matches!(keep_visible, Value::ItemId(_)) {
        "keep_visible must be an ItemId, never a row index or other value"
    } else if model_ref.is_none() {
        "keep_visible names a model item, but the node has no model_ref"
    } else {
        return Ok(());
    };
    Err(StoreError::InvalidKeepVisible {
        node_id,
        reason: reason.to_string(),
    })
}

/// Validates the `items` and `value` one `ChoiceGroup`, `Select` or `Tabs` would hold after a
/// mutation ([`crate::choice`]); every other node type is accepted.
fn validate_choice_state(
    node_id: NodeId,
    node_type: TypeRef,
    items: Option<&Value>,
    value: Option<&Value>,
) -> Result<(), StoreError> {
    check_choice_state(node_type, items, value).map_err(|e| match e {
        ChoiceStateError::Items(e) => StoreError::InvalidChoiceItems {
            node_id,
            reason: e.to_string(),
        },
        ChoiceStateError::Selection(e) => StoreError::InvalidChoiceSelection {
            node_id,
            reason: e.to_string(),
        },
    })
}

/// Validates one `shortcut` value against the grammar and the node type's admission (§7.4, §26).
fn validate_shortcut_value(
    node_id: NodeId,
    node_type: TypeRef,
    value: &Value,
) -> Result<(), StoreError> {
    let Value::String(text) = value else {
        return Err(StoreError::InvalidShortcut {
            node_id,
            reason: ShortcutError::NotAString.to_string(),
        });
    };
    Shortcut::parse(text).map_err(|e| StoreError::InvalidShortcut {
        node_id,
        reason: e.to_string(),
    })?;
    if shortcut_behavior(node_type).is_none() {
        return Err(StoreError::ShortcutNotAdmitted { node_id, node_type });
    }
    Ok(())
}

/// Validates one `split_axis` value, then the node type's admission (§4 inv. 13, §7.3).
///
/// Same order as the `shortcut` check, and as the Swift replica: the value first, then the type.
fn validate_split_axis_value(
    node_id: NodeId,
    node_type: TypeRef,
    value: &Value,
) -> Result<(), StoreError> {
    parse_split_axis(value).map_err(|e| StoreError::InvalidSplitAxis {
        node_id,
        reason: e.to_string(),
    })?;
    if !is_split(node_type) {
        return Err(StoreError::SplitAxisNotAdmitted { node_id, node_type });
    }
    Ok(())
}

/// Validates one `icon` value, then the node type's admission (§4 inv. 13; PX-016-G02). Same
/// order as `split_axis`, and as the Swift replica. Any other property is accepted.
fn validate_icon_value(
    node_id: NodeId,
    node_type: TypeRef,
    prop: PropertyRef,
    value: &Value,
) -> Result<(), StoreError> {
    if prop != PropertyRef::ICON {
        return Ok(());
    }
    parse_icon(value).map_err(|e| StoreError::InvalidIcon {
        node_id,
        reason: e.to_string(),
    })?;
    if !admits_icon(node_type) {
        return Err(StoreError::IconNotAdmitted { node_id, node_type });
    }
    Ok(())
}

/// Validates one `column_units` or `column_sensitivities` value, then the node type's admission
/// (§4 inv. 13, §8). Same order as `split_axis`, and as the Swift replica. Any other property is
/// accepted.
fn validate_column_metadata_value(
    node_id: NodeId,
    node_type: TypeRef,
    prop: PropertyRef,
    value: &Value,
) -> Result<(), StoreError> {
    if !is_column_metadata_property(prop) {
        return Ok(());
    }
    if let Err(reason) = check_column_metadata_value(prop, value) {
        return Err(if prop == PropertyRef::COLUMN_UNITS {
            StoreError::InvalidColumnUnits { node_id, reason }
        } else {
            StoreError::InvalidColumnSensitivities { node_id, reason }
        });
    }
    if !admits_column_metadata(node_type) {
        return Err(StoreError::ColumnMetadataNotAdmitted {
            node_id,
            node_type,
            property: column_metadata_property_name(prop),
        });
    }
    Ok(())
}

/// Last value assigned to `prop` in an ordered property list (later entries win, as on insert).
fn last_assigned(props: &[(PropertyRef, Value)], prop: PropertyRef) -> Option<&Value> {
    props.iter().rev().find(|(p, _)| *p == prop).map(|(_, v)| v)
}

/// Authoritative in-memory semantic node graph holding the session's active UI tree (§6.2, §6.3, §12).
///
/// Note: per §6.3, the server `SemanticStore` is the single authoritative source of truth for the
/// session graph and intentionally does not implement `Clone` to prevent accidental divergent tree copies.
#[derive(Debug)]
pub struct SemanticStore {
    /// Active nodes mapped by `NodeId`.
    nodes: HashMap<NodeId, Node>,
    /// Top-level root node IDs (`parent_id == None`), in insertion order.
    roots: Vec<NodeId>,
    /// Set of all `NodeId`s that have ever been created in this session (§6.2 invariant).
    used_ids: HashSet<NodeId>,
    /// Active collection models mapped by `ModelId` (§8, §13).
    models: HashMap<ModelId, Model>,
    /// Set of all `ModelId`s that have ever been created in this session (§6.2, §8 invariant).
    used_model_ids: HashSet<ModelId>,
    /// Mandatory runtime limits enforced by the store (§26).
    limits: StoreLimits,
    /// Authoritative committed revision counter (§12.1).
    revision: Revision,
}

impl Default for SemanticStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SemanticStore {
    /// Constructs a new `SemanticStore` with default limits and baseline revision 0 (§12.1, §26).
    pub fn new() -> Self {
        Self::with_limits(StoreLimits::default())
    }

    /// Constructs a new `SemanticStore` with configured limits and baseline revision 0 (§12.1, §26).
    pub fn with_limits(limits: StoreLimits) -> Self {
        Self {
            nodes: HashMap::new(),
            roots: Vec::new(),
            used_ids: HashSet::new(),
            models: HashMap::new(),
            used_model_ids: HashSet::new(),
            limits,
            revision: Revision::INITIAL,
        }
    }

    /// Constructs a new `SemanticStore` with configured limits and initial committed revision (§12.1, §18).
    pub fn with_limits_and_revision(limits: StoreLimits, revision: Revision) -> Self {
        Self {
            nodes: HashMap::new(),
            roots: Vec::new(),
            used_ids: HashSet::new(),
            models: HashMap::new(),
            used_model_ids: HashSet::new(),
            limits,
            revision,
        }
    }

    /// Returns the store's current committed revision (§12.1).
    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// Creates a private staging clone of the store's node graph for atomic transaction application (§12.1).
    ///
    /// # Performance & Scalability Considerations
    ///
    /// This deep clone clones all active `nodes`, `roots`, `used_ids`, `models`, and `used_model_ids`.
    /// The computational and allocation cost is $O(\text{total store size})$ per transaction.
    ///
    /// - **v1 Implementation**: This full-store snapshot guarantees strict transaction isolation
    ///   and zero-cost rollback on failure (the staging copy is simply dropped).
    /// - **Production Scalability Roadmap**: Before deploying to production servers configured
    ///   at large scale (`DEFAULT_MAX_NODE_COUNT = 100_000`), this cloning strategy should be
    ///   migrated to structural Copy-on-Write (e.g. `im::HashMap` persistent trees offering
    ///   $O(\text{ops} \cdot \log N)$ commit cost) or in-place mutation with an undo-journal rollback
    ///   log to avoid full graph allocations per transaction.
    ///
    /// Creates a private staging clone of the store's node graph for atomic transaction application (§12.1).
    pub fn clone_staging(&self) -> Self {
        Self {
            nodes: self.nodes.clone(),
            roots: self.roots.clone(),
            used_ids: self.used_ids.clone(),
            models: self.models.clone(),
            used_model_ids: self.used_model_ids.clone(),
            limits: self.limits.clone(),
            revision: self.revision,
        }
    }

    /// Atomically commits a successful staging store and advances the committed revision (§12.1).
    pub fn commit_staging(&mut self, staged: Self, new_revision: Revision) {
        self.nodes = staged.nodes;
        self.roots = staged.roots;
        self.used_ids = staged.used_ids;
        self.models = staged.models;
        self.used_model_ids = staged.used_model_ids;
        self.revision = new_revision;
    }

    /// Returns a reference to the store's configured limits.
    pub fn limits(&self) -> &StoreLimits {
        &self.limits
    }

    /// Returns the number of active nodes currently in the store.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns `true` if the store contains no active nodes.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Returns `true` if an active node exists with the given ID.
    pub fn contains_node(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&id)
    }

    /// Returns `true` if the given `NodeId` was ever used in this session (even if deleted, §6.2).
    pub fn is_id_used(&self, id: NodeId) -> bool {
        self.used_ids.contains(&id)
    }

    /// Returns an immutable reference to the node with the given ID.
    pub fn get_node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// Collects every [`ResourceHash`] currently referenced by node properties or cached
    /// model items (§14).
    ///
    /// Used by the resource CAS so eviction never drops hashes still required by authoritative
    /// state when no demand-fetch protocol exists.
    #[must_use]
    pub fn referenced_resource_hashes(&self) -> HashSet<crate::ids::ResourceHash> {
        let mut hashes = HashSet::new();
        for node in self.nodes.values() {
            for (_, value) in node.iter_properties() {
                value.collect_resource_hashes(&mut hashes);
            }
        }
        for model in self.models.values() {
            for (_, item) in model.iter_cached_items() {
                item.value.collect_resource_hashes(&mut hashes);
                for value in item.properties.values() {
                    value.collect_resource_hashes(&mut hashes);
                }
            }
        }
        hashes
    }

    /// Iterates every active node in unspecified order.
    pub fn iter_nodes(&self) -> impl Iterator<Item = &Node> + '_ {
        self.nodes.values()
    }

    /// Returns a mutable reference to the node with the given ID.
    pub fn get_node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(&id)
    }

    /// Returns a slice of the top-level root node IDs.
    pub fn root_ids(&self) -> &[NodeId] {
        &self.roots
    }

    /// Returns a slice of the ordered child IDs for the given parent node.
    pub fn children_of(&self, parent_id: NodeId) -> Option<&[NodeId]> {
        self.nodes
            .get(&parent_id)
            .map(|n| n.ordered_children.as_slice())
    }

    /// Returns the parent ID of the given node, if it exists and has a parent.
    pub fn parent_of(&self, id: NodeId) -> Option<Option<NodeId>> {
        self.nodes.get(&id).map(|n| n.parent_id)
    }

    /// Calculates the depth of a node in the hierarchy (root is depth 1).
    pub fn node_depth(&self, id: NodeId) -> Option<usize> {
        let mut current_id = id;
        let mut depth = 0;
        loop {
            let node = self.nodes.get(&current_id)?;
            depth += 1;
            match node.parent_id {
                Some(parent) => current_id = parent,
                None => break,
            }
        }
        Some(depth)
    }

    /// Calculates the maximum depth of any node within the subtree rooted at `id` (relative to `id`, root of subtree is 1).
    pub fn subtree_depth(&self, id: NodeId) -> usize {
        let mut max_child_depth = 0;
        if let Some(node) = self.nodes.get(&id) {
            for child_id in &node.ordered_children {
                let child_depth = self.subtree_depth(*child_id);
                if child_depth > max_child_depth {
                    max_child_depth = child_depth;
                }
            }
        }
        1 + max_child_depth
    }

    /// The node that scopes shortcut uniqueness for `id`: the root of its tree.
    ///
    /// In the standard profile that root is the window-owning `Surface`. A nested `Surface` is
    /// rendered inline inside the enclosing window (`LayoutRenderer.attach`), so it shares the
    /// root's scope: two equal shortcuts there would compete for one window's key equivalents.
    fn shortcut_scope(&self, id: NodeId) -> NodeId {
        let mut current = id;
        while let Some(parent) = self.nodes.get(&current).and_then(|n| n.parent_id) {
            current = parent;
        }
        current
    }

    /// Finds a node in `scope`'s subtree, other than those in `exclude`, that already holds
    /// `shortcut`.
    ///
    /// lc-debt: O(nodes in the tree) per shortcut-setting operation; an index from
    /// (scope, shortcut) to NodeId would make it O(1) at the cost of maintaining it on every
    /// MOVE_NODE/DELETE_NODE.
    fn find_shortcut_holder(
        &self,
        scope: NodeId,
        shortcut: &str,
        exclude: &HashSet<NodeId>,
    ) -> Option<NodeId> {
        // A dialog key is scoped by its nearest Dialog: one in a nested Dialog is another scope.
        let dialog_key = is_dialog_key_value(&Value::String(shortcut.to_string()));
        let mut stack = vec![scope];
        while let Some(id) = stack.pop() {
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            if dialog_key && id != scope && is_dialog(node.node_type) {
                continue;
            }
            if !exclude.contains(&id)
                && matches!(
                    node.get_property(PropertyRef::SHORTCUT),
                    Some(Value::String(s)) if s == shortcut
                )
            {
                return Some(id);
            }
            stack.extend(node.ordered_children.iter().copied());
        }
        None
    }

    /// The nearest `Dialog` at or above `id`, if any.
    fn nearest_dialog(&self, id: NodeId) -> Option<NodeId> {
        let mut current = Some(id);
        while let Some(node_id) = current {
            let node = self.nodes.get(&node_id)?;
            if is_dialog(node.node_type) {
                return Some(node_id);
            }
            current = node.parent_id;
        }
        None
    }

    /// The node a `shortcut` value on `node_id` must be unique under: the tree's root, or for a
    /// dialog key the nearest `Dialog` at or above `anchor` (the node itself, or the parent of a
    /// node being created). `Ok(None)` when a node without a parent holds an ordinary shortcut.
    fn shortcut_scope_for(
        &self,
        node_id: NodeId,
        node_type: TypeRef,
        anchor: Option<NodeId>,
        value: &Value,
    ) -> Result<Option<NodeId>, StoreError> {
        if !is_dialog_key_value(value) {
            return Ok(anchor.map(|a| self.shortcut_scope(a)));
        }
        if node_type != TypeRef::BUTTON {
            return Err(StoreError::ShortcutNotAdmitted { node_id, node_type });
        }
        match anchor.and_then(|a| self.nearest_dialog(a)) {
            Some(dialog) => Ok(Some(dialog)),
            None => Err(StoreError::DialogShortcutOutsideDialog {
                node_id,
                shortcut: value.as_string().unwrap_or_default().to_string(),
            }),
        }
    }

    /// A presented `Dialog` in `scope`'s subtree other than those in `exclude` (§4 inv. 13).
    ///
    /// lc-debt: O(nodes in the tree) per operation that presents a Dialog; the tree holds at most
    /// one, so a per-root slot would make it O(1) at the cost of maintaining it on every
    /// MOVE_NODE/DELETE_NODE.
    fn find_presented_dialog(&self, scope: NodeId, exclude: &HashSet<NodeId>) -> Option<NodeId> {
        let mut stack = vec![scope];
        while let Some(id) = stack.pop() {
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            if !exclude.contains(&id)
                && is_dialog(node.node_type)
                && dialog_is_presented(node.get_property(PropertyRef::VISIBILITY))
            {
                return Some(id);
            }
            stack.extend(node.ordered_children.iter().copied());
        }
        None
    }

    /// Refuses presenting the `Dialog` `node_id` while another one of `anchor`'s tree is.
    fn check_single_presented_dialog(
        &self,
        node_id: NodeId,
        anchor: NodeId,
    ) -> Result<(), StoreError> {
        let exclude = HashSet::from([node_id]);
        match self.find_presented_dialog(self.shortcut_scope(anchor), &exclude) {
            Some(existing) => Err(StoreError::DialogAlreadyPresented { node_id, existing }),
            None => Ok(()),
        }
    }

    /// Dialog check for a MOVE_NODE that would re-parent `id` under `new_parent_id`: a presented
    /// `Dialog` the moved subtree carries must not join a tree that already presents one.
    fn check_move_keeps_one_dialog(
        &self,
        id: NodeId,
        new_parent_id: Option<NodeId>,
    ) -> Result<(), StoreError> {
        let Some(new_parent) = new_parent_id else {
            return Ok(());
        };
        let destination = self.shortcut_scope(new_parent);
        if destination == self.shortcut_scope(id) {
            return Ok(());
        }
        let none = HashSet::new();
        let Some(carried) = self.find_presented_dialog(id, &none) else {
            return Ok(());
        };
        match self.find_presented_dialog(destination, &none) {
            Some(existing) => Err(StoreError::DialogAlreadyPresented {
                node_id: carried,
                existing,
            }),
            None => Ok(()),
        }
    }

    /// Shell placement of a node of `node_type`, holding `role`, as a child of `parent_id`
    /// (§4 inv. 13; [`crate::shell`]): first where the node itself may stand (a `Menu`, a
    /// `Toolbar`), then what its parent may hold (a `Menu`'s or a `Toolbar`'s items). Used by
    /// `CREATE_NODE` and, with the node already in the store, by `MOVE_NODE`.
    fn check_shell_placement(
        &self,
        id: NodeId,
        node_type: TypeRef,
        role: Option<&Value>,
        parent_id: Option<NodeId>,
    ) -> Result<(), StoreError> {
        let parent = parent_id.and_then(|pid| self.nodes.get(&pid).map(|node| (pid, node)));
        // Another child of `parent`, other than `id`, of a type `matches` accepts.
        let sibling = |parent: &Node, matches: fn(TypeRef) -> bool| {
            parent.ordered_children.iter().copied().find(|child| {
                *child != id
                    && self
                        .nodes
                        .get(child)
                        .is_some_and(|node| matches(node.node_type))
            })
        };
        if is_menu(node_type) {
            let placement = parent
                .and_then(|(_, node)| menu_placement(node.node_type, node.parent_id.is_none()));
            match (placement, parent) {
                (Some(MenuPlacement::Context), Some((host, node))) => {
                    if let Some(existing) = sibling(node, is_menu) {
                        return Err(StoreError::ContextMenuAlreadyAttached {
                            node_id: id,
                            existing,
                            host,
                        });
                    }
                }
                (Some(_), _) => {}
                (None, _) => {
                    return Err(StoreError::MenuPlacementNotAdmitted {
                        node_id: id,
                        parent: parent_id,
                    })
                }
            }
        }
        if is_toolbar(node_type) {
            match parent {
                Some((_, node))
                    if node.node_type == TypeRef::SURFACE && node.parent_id.is_none() =>
                {
                    if let Some(existing) = sibling(node, is_toolbar) {
                        return Err(StoreError::ToolbarAlreadyPresent {
                            node_id: id,
                            existing,
                        });
                    }
                }
                _ => {
                    return Err(StoreError::ToolbarPlacementNotAdmitted {
                        node_id: id,
                        parent: parent_id,
                    })
                }
            }
        }
        if let Some((pid, node)) = parent {
            if is_menu(node.node_type) && !admits_menu_item(node_type) {
                return Err(StoreError::MenuItemNotAdmitted {
                    node_id: id,
                    node_type,
                    menu: pid,
                });
            }
            if is_toolbar(node.node_type) && !admits_toolbar_item(node_type, role) {
                return Err(StoreError::ToolbarItemNotAdmitted {
                    node_id: id,
                    node_type,
                    toolbar: pid,
                });
            }
        }
        Ok(())
    }

    /// Refuses a `role` the node `id` would hold when it is a `Toolbar`'s item and the `role`
    /// would stop it being one: a toolbar `TextInput` keeps the `search` role.
    fn check_toolbar_item_role(&self, id: NodeId, role: Option<&Value>) -> Result<(), StoreError> {
        let Some(node) = self.nodes.get(&id) else {
            return Ok(());
        };
        let Some(toolbar) = node.parent_id else {
            return Ok(());
        };
        let in_toolbar = self
            .nodes
            .get(&toolbar)
            .is_some_and(|parent| is_toolbar(parent.node_type));
        if in_toolbar && !admits_toolbar_item(node.node_type, role) {
            return Err(StoreError::ToolbarItemNotAdmitted {
                node_id: id,
                node_type: node.node_type,
                toolbar,
            });
        }
        Ok(())
    }

    /// Shell checks for a MOVE_NODE that would re-parent `id` under `new_parent_id`: the moved
    /// node's own placement, and, for a `Surface` that gains a parent, that it carries no
    /// menu-bar `Menu` and no `Toolbar`, which only a `Surface` without a parent has.
    fn check_move_keeps_shell_placements(
        &self,
        id: NodeId,
        new_parent_id: Option<NodeId>,
    ) -> Result<(), StoreError> {
        let Some(node) = self.nodes.get(&id) else {
            return Ok(());
        };
        self.check_shell_placement(
            id,
            node.node_type,
            node.get_property(PropertyRef::ROLE),
            new_parent_id,
        )?;
        if node.node_type != TypeRef::SURFACE || new_parent_id.is_none() {
            return Ok(());
        }
        for child in &node.ordered_children {
            let Some(child_type) = self.nodes.get(child).map(|n| n.node_type) else {
                continue;
            };
            if is_menu(child_type) {
                return Err(StoreError::MenuPlacementNotAdmitted {
                    node_id: *child,
                    parent: Some(id),
                });
            }
            if is_toolbar(child_type) {
                return Err(StoreError::ToolbarPlacementNotAdmitted {
                    node_id: *child,
                    parent: Some(id),
                });
            }
        }
        Ok(())
    }

    /// Refuses `value` for `node_id` (inside `scope`) when another node of the scope holds it.
    fn check_shortcut_unique(
        &self,
        node_id: NodeId,
        scope: NodeId,
        value: &Value,
    ) -> Result<(), StoreError> {
        let Value::String(shortcut) = value else {
            return Ok(());
        };
        let exclude = HashSet::from([node_id]);
        if let Some(existing) = self.find_shortcut_holder(scope, shortcut, &exclude) {
            return Err(StoreError::DuplicateShortcut {
                node_id,
                existing,
                shortcut: shortcut.clone(),
            });
        }
        Ok(())
    }

    /// Shortcut checks for a MOVE_NODE that would re-parent `id` under `new_parent_id`.
    ///
    /// A dialog key whose `Dialog` lies above the moved node needs a `Dialog` above its new place
    /// and must be unique in it; one whose `Dialog` moves with it keeps its scope. Every other
    /// shortcut the subtree carries joins the destination tree.
    fn check_move_keeps_shortcuts_unique(
        &self,
        id: NodeId,
        new_parent_id: Option<NodeId>,
    ) -> Result<(), StoreError> {
        let old_parent = self.nodes.get(&id).and_then(|n| n.parent_id);
        let mut moved = HashSet::new();
        let mut carried = Vec::new();
        let mut carried_dialog_keys = Vec::new();
        let mut stack = vec![(id, false)];
        while let Some((current, inside_dialog)) = stack.pop() {
            let Some(node) = self.nodes.get(&current) else {
                continue;
            };
            moved.insert(current);
            if let Some(value @ Value::String(s)) = node.get_property(PropertyRef::SHORTCUT) {
                if !is_dialog_key_value(value) {
                    carried.push((current, s.clone()));
                } else if !inside_dialog {
                    carried_dialog_keys.push((current, s.clone()));
                }
            }
            let inside = inside_dialog || is_dialog(node.node_type);
            stack.extend(node.ordered_children.iter().map(|child| (*child, inside)));
        }

        if !carried_dialog_keys.is_empty() {
            let old_dialog = old_parent.and_then(|p| self.nearest_dialog(p));
            let new_dialog = new_parent_id.and_then(|p| self.nearest_dialog(p));
            for (holder, shortcut) in carried_dialog_keys {
                let Some(dialog) = new_dialog else {
                    return Err(StoreError::DialogShortcutOutsideDialog {
                        node_id: holder,
                        shortcut,
                    });
                };
                if old_dialog == Some(dialog) {
                    continue;
                }
                if let Some(existing) = self.find_shortcut_holder(dialog, &shortcut, &moved) {
                    return Err(StoreError::DuplicateShortcut {
                        node_id: holder,
                        existing,
                        shortcut,
                    });
                }
            }
        }

        let Some(new_parent) = new_parent_id else {
            // A new root is its own scope; its subtree's shortcuts were already unique.
            return Ok(());
        };
        let destination = self.shortcut_scope(new_parent);
        if destination == self.shortcut_scope(id) {
            return Ok(());
        }
        // Every other shortcut the moved subtree carries joins the destination tree.
        for (holder, shortcut) in carried {
            if let Some(existing) = self.find_shortcut_holder(destination, &shortcut, &moved) {
                return Err(StoreError::DuplicateShortcut {
                    node_id: holder,
                    existing,
                    shortcut,
                });
            }
        }
        Ok(())
    }

    /// Creates a new node in the graph (§13 CREATE_NODE, §6.2, §26).
    pub fn create_node(
        &mut self,
        id: NodeId,
        node_type: TypeRef,
        parent_id: Option<NodeId>,
        child_index: Option<usize>,
        properties: impl IntoIterator<Item = (PropertyRef, Value)>,
    ) -> Result<(), StoreError> {
        // 1. §6.2 Invariant: NodeId never reused in session
        if self.used_ids.contains(&id) {
            return Err(StoreError::NodeIdAlreadyUsed(id));
        }

        // 2. §26 Limit: max_node_count
        if self.nodes.len() >= self.limits.max_node_count {
            return Err(StoreError::MaxNodeCountExceeded {
                limit: self.limits.max_node_count,
                current: self.nodes.len(),
            });
        }

        // 3. Check parent existence and calculate depth (§26 max_tree_depth)
        let depth = match parent_id {
            Some(pid) => {
                let parent_depth = self
                    .node_depth(pid)
                    .ok_or(StoreError::ParentNotFound(pid))?;
                let target_depth = parent_depth + 1;
                if target_depth > self.limits.max_tree_depth {
                    return Err(StoreError::MaxTreeDepthExceeded {
                        limit: self.limits.max_tree_depth,
                        actual: target_depth,
                    });
                }
                target_depth
            }
            None => 1,
        };

        if depth > self.limits.max_tree_depth {
            return Err(StoreError::MaxTreeDepthExceeded {
                limit: self.limits.max_tree_depth,
                actual: depth,
            });
        }

        // 4. Validate all properties, limits, and referential integrity
        let prop_list: Vec<(PropertyRef, Value)> = properties.into_iter().collect();
        for (prop, val) in &prop_list {
            self.limits.validate_value(val)?;
            self.validate_property_references(*prop, val)?;
        }
        validate_collection_selection(
            id,
            node_type,
            last_assigned(&prop_list, PropertyRef::VALUE),
            last_assigned(&prop_list, PropertyRef::SELECTION_MODE),
        )?;
        validate_keep_visible(
            id,
            node_type,
            last_assigned(&prop_list, PropertyRef::KEEP_VISIBLE),
            last_assigned(&prop_list, PropertyRef::MODEL_REF),
        )?;
        validate_choice_state(
            id,
            node_type,
            last_assigned(&prop_list, PropertyRef::ITEMS),
            last_assigned(&prop_list, PropertyRef::VALUE),
        )?;
        for (prop, val) in &prop_list {
            if *prop == PropertyRef::SPLIT_AXIS {
                validate_split_axis_value(id, node_type, val)?;
            }
            validate_column_metadata_value(id, node_type, *prop, val)?;
            validate_icon_value(id, node_type, *prop, val)?;
        }
        for (prop, val) in &prop_list {
            if *prop == PropertyRef::SHORTCUT {
                validate_shortcut_value(id, node_type, val)?;
            }
        }
        if let Some(shortcut) = last_assigned(&prop_list, PropertyRef::SHORTCUT) {
            if let Some(scope) = self.shortcut_scope_for(id, node_type, parent_id, shortcut)? {
                self.check_shortcut_unique(id, scope, shortcut)?;
            }
        }
        // §4 inv. 13: a window presents at most one Dialog.
        if let Some(pid) = parent_id {
            if is_dialog(node_type)
                && dialog_is_presented(last_assigned(&prop_list, PropertyRef::VISIBILITY))
            {
                self.check_single_presented_dialog(id, pid)?;
            }
        }
        // §4 inv. 13: a Menu and a Toolbar stand only where they are placed, and hold only items.
        self.check_shell_placement(
            id,
            node_type,
            last_assigned(&prop_list, PropertyRef::ROLE),
            parent_id,
        )?;

        // 5. Validate insertion index if parent specified
        if let Some(pid) = parent_id {
            let parent_node = self
                .nodes
                .get(&pid)
                .expect("parent existence verified above");
            let child_count = parent_node.ordered_children.len();
            // §26: a Split holds at most MAX_SPLIT_PANES panes.
            if is_split(parent_node.node_type) && child_count >= MAX_SPLIT_PANES {
                return Err(StoreError::MaxSplitPanesExceeded {
                    split_id: pid,
                    limit: MAX_SPLIT_PANES,
                });
            }
            if let Some(idx) = child_index {
                if idx > child_count {
                    return Err(StoreError::ChildIndexOutOfBounds {
                        index: idx,
                        count: child_count,
                    });
                }
            }
        }

        // 6. Insert into parent's ordered_children or roots
        match parent_id {
            Some(pid) => {
                let parent_node = self
                    .nodes
                    .get_mut(&pid)
                    .expect("parent existence verified above");
                match child_index {
                    Some(idx) => parent_node.ordered_children.insert(idx, id),
                    None => parent_node.ordered_children.push(id),
                }
            }
            None => match child_index {
                Some(idx) => {
                    if idx > self.roots.len() {
                        return Err(StoreError::ChildIndexOutOfBounds {
                            index: idx,
                            count: self.roots.len(),
                        });
                    }
                    self.roots.insert(idx, id);
                }
                None => self.roots.push(id),
            },
        }

        // 7. Insert node and record used ID
        let node = Node::new(id, node_type, parent_id, prop_list);
        self.nodes.insert(id, node);
        self.used_ids.insert(id);

        Ok(())
    }

    /// Validates referential integrity for semantic properties (e.g. ensuring `PropertyRef::MODEL_REF` references an existing model).
    fn validate_property_references(
        &self,
        prop: PropertyRef,
        val: &Value,
    ) -> Result<(), StoreError> {
        if prop == PropertyRef::MODEL_REF {
            let model_id = match val {
                Value::UnsignedInt(u) => ModelId::new(*u),
                Value::SignedInt(i) if *i >= 0 => ModelId::new(*i as u64),
                _ => {
                    return Err(StoreError::OperationError(
                        "model_ref property must be a non-negative integer".to_string(),
                    ))
                }
            };
            if !self.models.contains_key(&model_id) {
                return Err(StoreError::ModelNotFound(model_id));
            }
        }
        Ok(())
    }

    /// Deletes a node and all of its descendants recursively, returning all deleted node IDs (§13 DELETE_NODE, §6.2).
    pub fn delete_node(&mut self, id: NodeId) -> Result<Vec<NodeId>, StoreError> {
        let node = self.nodes.get(&id).ok_or(StoreError::NodeNotFound(id))?;
        let parent_id = node.parent_id;

        // 1. Remove from parent's ordered_children or roots list
        match parent_id {
            Some(pid) => {
                if let Some(parent_node) = self.nodes.get_mut(&pid) {
                    parent_node.ordered_children.retain(|&child| child != id);
                }
            }
            None => {
                self.roots.retain(|&root| root != id);
            }
        }

        // 2. Recursively delete node and all descendants
        let mut deleted = Vec::new();
        self.delete_subtree_recursive(id, &mut deleted);
        Ok(deleted)
    }

    fn delete_subtree_recursive(&mut self, id: NodeId, deleted: &mut Vec<NodeId>) {
        if let Some(node) = self.nodes.remove(&id) {
            deleted.push(id);
            for child_id in node.ordered_children {
                self.delete_subtree_recursive(child_id, deleted);
            }
        }
    }

    /// Sets or updates a property on a node, returning the previous value if defined (§13 SET_PROPERTY, §26).
    pub fn set_property(
        &mut self,
        id: NodeId,
        prop: PropertyRef,
        val: Value,
    ) -> Result<Option<Value>, StoreError> {
        self.limits.validate_value(&val)?;
        self.validate_property_references(prop, &val)?;
        if prop == PropertyRef::SHORTCUT {
            let node_type = self
                .nodes
                .get(&id)
                .ok_or(StoreError::NodeNotFound(id))?
                .node_type;
            validate_shortcut_value(id, node_type, &val)?;
            if let Some(scope) = self.shortcut_scope_for(id, node_type, Some(id), &val)? {
                self.check_shortcut_unique(id, scope, &val)?;
            }
        }
        if let Some(node) = self.nodes.get(&id) {
            if prop == PropertyRef::ITEMS || prop == PropertyRef::VALUE {
                let items = if prop == PropertyRef::ITEMS {
                    Some(&val)
                } else {
                    node.get_property(PropertyRef::ITEMS)
                };
                let value = if prop == PropertyRef::VALUE {
                    Some(&val)
                } else {
                    node.get_property(PropertyRef::VALUE)
                };
                validate_choice_state(id, node.node_type, items, value)?;
            }
            if prop == PropertyRef::VISIBILITY
                && is_dialog(node.node_type)
                && dialog_is_presented(Some(&val))
            {
                self.check_single_presented_dialog(id, id)?;
            }
        }
        if prop == PropertyRef::SPLIT_AXIS {
            let node_type = self
                .nodes
                .get(&id)
                .ok_or(StoreError::NodeNotFound(id))?
                .node_type;
            validate_split_axis_value(id, node_type, &val)?;
        }
        if is_column_metadata_property(prop) {
            let node_type = self
                .nodes
                .get(&id)
                .ok_or(StoreError::NodeNotFound(id))?
                .node_type;
            validate_column_metadata_value(id, node_type, prop, &val)?;
        }
        if prop == PropertyRef::ICON {
            let node_type = self
                .nodes
                .get(&id)
                .ok_or(StoreError::NodeNotFound(id))?
                .node_type;
            validate_icon_value(id, node_type, prop, &val)?;
        }
        if prop == PropertyRef::ROLE {
            self.check_toolbar_item_role(id, Some(&val))?;
        }
        let node = self
            .nodes
            .get_mut(&id)
            .ok_or(StoreError::NodeNotFound(id))?;
        if prop == PropertyRef::VALUE {
            let mode = node.get_property(PropertyRef::SELECTION_MODE);
            validate_collection_selection(id, node.node_type, Some(&val), mode)?;
        } else if prop == PropertyRef::SELECTION_MODE {
            let value = node.get_property(PropertyRef::VALUE);
            validate_collection_selection(id, node.node_type, value, Some(&val))?;
        } else if prop == PropertyRef::KEEP_VISIBLE {
            let model_ref = node.get_property(PropertyRef::MODEL_REF);
            validate_keep_visible(id, node.node_type, Some(&val), model_ref)?;
        }
        Ok(node.properties.insert(prop, val))
    }

    /// Clears a property from a node (§13 CLEAR_PROPERTY).
    pub fn clear_property(
        &mut self,
        id: NodeId,
        prop: PropertyRef,
    ) -> Result<Option<Value>, StoreError> {
        if let Some(node) = self.nodes.get(&id) {
            if prop == PropertyRef::ITEMS {
                let value = node.get_property(PropertyRef::VALUE);
                validate_choice_state(id, node.node_type, None, value)?;
            }
            // Clearing `visibility` presents a Dialog that was hidden or collapsed.
            if prop == PropertyRef::VISIBILITY
                && is_dialog(node.node_type)
                && !dialog_is_presented(node.get_property(PropertyRef::VISIBILITY))
            {
                self.check_single_presented_dialog(id, id)?;
            }
        }
        // Clearing `role` takes the search role from a toolbar TextInput.
        if prop == PropertyRef::ROLE {
            self.check_toolbar_item_role(id, None)?;
        }
        let node = self
            .nodes
            .get_mut(&id)
            .ok_or(StoreError::NodeNotFound(id))?;
        if prop == PropertyRef::SELECTION_MODE {
            let value = node.get_property(PropertyRef::VALUE);
            validate_collection_selection(id, node.node_type, value, None)?;
        } else if prop == PropertyRef::MODEL_REF {
            let keep_visible = node.get_property(PropertyRef::KEEP_VISIBLE);
            validate_keep_visible(id, node.node_type, keep_visible, None)?;
        }
        Ok(node.properties.remove(&prop))
    }

    /// Sets multiple properties on a node atomically (§13 BATCH_PROPERTY_SET, §26).
    pub fn batch_property_set(
        &mut self,
        id: NodeId,
        properties: impl IntoIterator<Item = (PropertyRef, Value)>,
    ) -> Result<(), StoreError> {
        let prop_list: Vec<(PropertyRef, Value)> = properties.into_iter().collect();
        for (prop, val) in &prop_list {
            self.limits.validate_value(val)?;
            self.validate_property_references(*prop, val)?;
        }
        if let Some(node) = self.nodes.get(&id) {
            let value = last_assigned(&prop_list, PropertyRef::VALUE)
                .or_else(|| node.get_property(PropertyRef::VALUE));
            let mode = last_assigned(&prop_list, PropertyRef::SELECTION_MODE)
                .or_else(|| node.get_property(PropertyRef::SELECTION_MODE));
            validate_collection_selection(id, node.node_type, value, mode)?;
            let keep_visible = last_assigned(&prop_list, PropertyRef::KEEP_VISIBLE)
                .or_else(|| node.get_property(PropertyRef::KEEP_VISIBLE));
            let model_ref = last_assigned(&prop_list, PropertyRef::MODEL_REF)
                .or_else(|| node.get_property(PropertyRef::MODEL_REF));
            validate_keep_visible(id, node.node_type, keep_visible, model_ref)?;
            let items = last_assigned(&prop_list, PropertyRef::ITEMS)
                .or_else(|| node.get_property(PropertyRef::ITEMS));
            validate_choice_state(id, node.node_type, items, value)?;
            for (prop, val) in &prop_list {
                if *prop == PropertyRef::SPLIT_AXIS {
                    validate_split_axis_value(id, node.node_type, val)?;
                }
                validate_column_metadata_value(id, node.node_type, *prop, val)?;
                validate_icon_value(id, node.node_type, *prop, val)?;
            }
            for (prop, val) in &prop_list {
                if *prop == PropertyRef::SHORTCUT {
                    validate_shortcut_value(id, node.node_type, val)?;
                }
            }
            if let Some(shortcut) = last_assigned(&prop_list, PropertyRef::SHORTCUT) {
                if let Some(scope) =
                    self.shortcut_scope_for(id, node.node_type, Some(id), shortcut)?
                {
                    self.check_shortcut_unique(id, scope, shortcut)?;
                }
            }
            if let Some(visibility) = last_assigned(&prop_list, PropertyRef::VISIBILITY) {
                if is_dialog(node.node_type) && dialog_is_presented(Some(visibility)) {
                    self.check_single_presented_dialog(id, id)?;
                }
            }
            if let Some(role) = last_assigned(&prop_list, PropertyRef::ROLE) {
                self.check_toolbar_item_role(id, Some(role))?;
            }
        }

        let node = self
            .nodes
            .get_mut(&id)
            .ok_or(StoreError::NodeNotFound(id))?;
        for (prop, val) in prop_list {
            node.properties.insert(prop, val);
        }
        Ok(())
    }

    /// Moves a node to a new parent and/or child index (§13 MOVE_NODE, §26).
    pub fn move_node(
        &mut self,
        id: NodeId,
        new_parent_id: Option<NodeId>,
        new_child_index: Option<usize>,
    ) -> Result<(), StoreError> {
        if !self.nodes.contains_key(&id) {
            return Err(StoreError::NodeNotFound(id));
        }

        // 1. Cycle detection: new_parent_id cannot be `id` or any descendant of `id`
        if let Some(target_parent) = new_parent_id {
            if target_parent == id {
                return Err(StoreError::CycleDetected {
                    node_id: id,
                    target_parent,
                });
            }
            let mut curr = target_parent;
            while let Some(parent_node) = self.nodes.get(&curr) {
                if let Some(pid) = parent_node.parent_id {
                    if pid == id {
                        return Err(StoreError::CycleDetected {
                            node_id: id,
                            target_parent,
                        });
                    }
                    curr = pid;
                } else {
                    break;
                }
            }
        }

        // 2. Tree depth limit validation (§26)
        let subtree_depth = self.subtree_depth(id);
        let new_parent_depth = match new_parent_id {
            Some(pid) => self
                .node_depth(pid)
                .ok_or(StoreError::ParentNotFound(pid))?,
            None => 0,
        };
        let new_total_depth = new_parent_depth + subtree_depth;
        if new_total_depth > self.limits.max_tree_depth {
            return Err(StoreError::MaxTreeDepthExceeded {
                limit: self.limits.max_tree_depth,
                actual: new_total_depth,
            });
        }

        let old_parent_id = self
            .nodes
            .get(&id)
            .expect("node existence verified")
            .parent_id;

        // 3. Validate new_child_index bounds against current destination container length
        let current_dest_len = match new_parent_id {
            Some(pid) => self
                .nodes
                .get(&pid)
                .expect("parent existence verified")
                .ordered_children
                .len(),
            None => self.roots.len(),
        };

        if let Some(idx) = new_child_index {
            if idx > current_dest_len {
                return Err(StoreError::ChildIndexOutOfBounds {
                    index: idx,
                    count: current_dest_len,
                });
            }
        }

        // §26: a Split gains a pane only while it holds fewer than MAX_SPLIT_PANES. Moving a
        // pane within its own Split adds none.
        if let Some(pid) = new_parent_id {
            let parent_node = self.nodes.get(&pid).expect("parent existence verified");
            if is_split(parent_node.node_type)
                && old_parent_id != Some(pid)
                && current_dest_len >= MAX_SPLIT_PANES
            {
                return Err(StoreError::MaxSplitPanesExceeded {
                    split_id: pid,
                    limit: MAX_SPLIT_PANES,
                });
            }
        }

        // Shortcut uniqueness within the destination Surface, or Dialog for a dialog key (§7.4).
        self.check_move_keeps_shortcuts_unique(id, new_parent_id)?;
        // At most one presented Dialog in the destination tree.
        self.check_move_keeps_one_dialog(id, new_parent_id)?;
        // A Menu and a Toolbar keep an admitted placement, and their parents only items.
        self.check_move_keeps_shell_placements(id, new_parent_id)?;

        // 4. Remove from old location
        match old_parent_id {
            Some(pid) => {
                if let Some(parent_node) = self.nodes.get_mut(&pid) {
                    parent_node.ordered_children.retain(|&c| c != id);
                }
            }
            None => {
                self.roots.retain(|&r| r != id);
            }
        }

        // 5. Insert into new location
        match new_parent_id {
            Some(pid) => {
                let parent_node = self.nodes.get_mut(&pid).expect("parent existence verified");
                match new_child_index {
                    Some(idx) => {
                        let target_idx = idx.min(parent_node.ordered_children.len());
                        parent_node.ordered_children.insert(target_idx, id);
                    }
                    None => parent_node.ordered_children.push(id),
                }
            }
            None => match new_child_index {
                Some(idx) => {
                    let target_idx = idx.min(self.roots.len());
                    self.roots.insert(target_idx, id);
                }
                None => self.roots.push(id),
            },
        }

        // 6. Update node's parent_id
        let node = self.nodes.get_mut(&id).expect("node existence verified");
        node.parent_id = new_parent_id;

        Ok(())
    }

    /// Reorders the children of a parent node to match a given sequence (§13 REORDER_CHILDREN).
    pub fn reorder_children(
        &mut self,
        parent_id: NodeId,
        new_order: &[NodeId],
    ) -> Result<(), StoreError> {
        let parent_node = self
            .nodes
            .get(&parent_id)
            .ok_or(StoreError::ParentNotFound(parent_id))?;
        let current_children = &parent_node.ordered_children;

        if new_order.len() != current_children.len() {
            return Err(StoreError::InvalidChildrenReorder {
                parent_id,
                reason: format!(
                    "expected {} children, got {}",
                    current_children.len(),
                    new_order.len()
                ),
            });
        }

        let curr_set: HashSet<NodeId> = current_children.iter().copied().collect();
        let mut new_set: HashSet<NodeId> = HashSet::with_capacity(new_order.len());

        for &child in new_order {
            if !curr_set.contains(&child) {
                return Err(StoreError::InvalidChildrenReorder {
                    parent_id,
                    reason: format!("child {} is not a child of parent {}", child, parent_id),
                });
            }
            if !new_set.insert(child) {
                return Err(StoreError::InvalidChildrenReorder {
                    parent_id,
                    reason: format!("duplicate child {} in permutation list", child),
                });
            }
        }

        let parent_node_mut = self
            .nodes
            .get_mut(&parent_id)
            .expect("parent existence verified");
        parent_node_mut.ordered_children = new_order.to_vec();
        Ok(())
    }

    /// Returns the number of active models currently in the store (§8).
    pub fn model_count(&self) -> usize {
        self.models.len()
    }

    /// Returns an iterator over the IDs of all active models in the store (§8).
    pub fn model_ids(&self) -> impl Iterator<Item = ModelId> + '_ {
        self.models.keys().copied()
    }

    /// Returns `true` if an active model exists with the given ID (§8).
    pub fn contains_model(&self, id: ModelId) -> bool {
        self.models.contains_key(&id)
    }

    /// Returns `true` if the given `ModelId` was ever used in this session (even if deleted, §6.2, §8).
    pub fn is_model_id_used(&self, id: ModelId) -> bool {
        self.used_model_ids.contains(&id)
    }

    /// Returns an immutable reference to the model with the given ID.
    pub fn get_model(&self, id: ModelId) -> Option<&Model> {
        self.models.get(&id)
    }

    /// Returns a mutable reference to the model with the given ID.
    pub fn get_model_mut(&mut self, id: ModelId) -> Option<&mut Model> {
        self.models.get_mut(&id)
    }

    /// Returns the model referenced by the given node, if any (§8).
    ///
    /// # Decoupled Late-Binding Design
    ///
    /// Semantic nodes reference models through their standard [`PropertyRef::MODEL_REF`](crate::ids::PropertyRef::MODEL_REF)
    /// property. References are evaluated dynamically at access time rather than via write-time
    /// foreign key constraints, permitting nodes to be created before, concurrently with, or after
    /// their target collection models within or across transactions.
    pub fn get_model_for_node(&self, node_id: NodeId) -> Option<&Model> {
        let node = self.nodes.get(&node_id)?;
        let model_id = node.model_ref()?;
        self.models.get(&model_id)
    }

    /// Checks a model's hierarchical shape against its cached items and `max_model_tree_depth`
    /// (§8, §26); see [`Model::validate_tree_shape`]. A model that does not exist has no shape.
    ///
    /// Transaction appliers call this after the last operation of a transaction that touches the
    /// model, so the whole edit is judged at once and the failure carries that operation's index.
    pub fn validate_model_tree(&self, id: ModelId) -> Result<(), StoreError> {
        match self.models.get(&id) {
            Some(model) => model.validate_tree_shape(self.limits.max_model_tree_depth),
            None => Ok(()),
        }
    }

    /// Checks that a `Table` or `Tree` whose `columns` is present holds `column_units` and
    /// `column_sensitivities` of the same length, when present (§4 inv. 13, §8, §12.1).
    ///
    /// Transaction appliers call this after the last operation of a transaction that touches the
    /// node's `columns`, `column_units` or `column_sensitivities`, so a commit may change all three
    /// in separate operations and a commit that changes `columns` alone to another length is
    /// refused. A node that no longer exists, or that holds no `columns` list, has nothing to
    /// compare. `column_units` is compared first, as in the Swift replica.
    pub fn validate_column_metadata_lengths(&self, id: NodeId) -> Result<(), StoreError> {
        let Some(node) = self.nodes.get(&id) else {
            return Ok(());
        };
        let Some(columns) = node
            .get_property(PropertyRef::COLUMNS)
            .and_then(Value::as_list)
        else {
            return Ok(());
        };
        for prop in [PropertyRef::COLUMN_UNITS, PropertyRef::COLUMN_SENSITIVITIES] {
            if let Some(list) = node.get_property(prop).and_then(Value::as_list) {
                if list.len() != columns.len() {
                    return Err(StoreError::ColumnMetadataLengthMismatch {
                        node_id: id,
                        property: column_metadata_property_name(prop),
                        length: list.len(),
                        columns: columns.len(),
                    });
                }
            }
        }
        Ok(())
    }

    /// The end-of-commit column rules for one node the commit touched (§4 inv. 13, §8, §12.1):
    /// first the lengths ([`Self::validate_column_metadata_lengths`]), then, when the commit set
    /// or cleared `columns` without creating the node, that it also set or cleared each of
    /// `column_units` and `column_sensitivities` the node still holds
    /// (`column_metadata_not_restated`, `column_units` first). Otherwise a reorder or rename of
    /// `columns` would leave the lists describing the old positions (verification finding F1).
    pub fn validate_column_metadata_commit(
        &self,
        id: NodeId,
        touch: crate::columns::ColumnTouch,
    ) -> Result<(), StoreError> {
        self.validate_column_metadata_lengths(id)?;
        let Some(node) = self.nodes.get(&id) else {
            return Ok(());
        };
        if !touch.columns || touch.created {
            return Ok(());
        }
        for prop in [PropertyRef::COLUMN_UNITS, PropertyRef::COLUMN_SENSITIVITIES] {
            if node.has_property(prop) && !touch.restates(prop) {
                return Err(StoreError::ColumnMetadataNotRestated {
                    node_id: id,
                    property: column_metadata_property_name(prop),
                });
            }
        }
        Ok(())
    }

    /// Creates a new collection model in the store (§13 CREATE_MODEL, §8).
    pub fn create_model(
        &mut self,
        id: ModelId,
        model_type: TypeRef,
        item_count: u64,
    ) -> Result<(), StoreError> {
        if self.used_model_ids.contains(&id) {
            return Err(StoreError::ModelIdAlreadyUsed(id));
        }
        if self.models.len() >= self.limits.max_model_count {
            return Err(StoreError::MaxModelCountExceeded {
                limit: self.limits.max_model_count,
                current: self.models.len(),
            });
        }

        let model = Model::new(id, model_type, item_count);
        self.models.insert(id, model);
        self.used_model_ids.insert(id);
        Ok(())
    }

    /// Deletes a model from the store, returning the deleted model if it existed.
    ///
    /// # Protocol & Lifecycle Note
    ///
    /// `delete_model` provides direct programmatic lifecycle management for collection models
    /// in the in-memory authoritative store. Note that in SRUI Specification v0.4 (§13), the wire
    /// mutation stream defines `CREATE_MODEL`, `MODEL_INSERT`, `MODEL_DELETE`, `MODEL_UPDATE`,
    /// and `MODEL_RESET_RANGE`, without an explicit `OPERATION_DELETE_MODEL` wire opcode.
    pub fn delete_model(&mut self, id: ModelId) -> Result<Option<Model>, StoreError> {
        if !self.models.contains_key(&id) {
            return Err(StoreError::ModelNotFound(id));
        }
        Ok(self.models.remove(&id))
    }

    /// Inserts items into a collection model at a specified index (§13 MODEL_INSERT).
    pub fn model_insert(
        &mut self,
        id: ModelId,
        index: u64,
        items: Vec<ModelItem>,
    ) -> Result<(), StoreError> {
        self.limits.validate_model_items_batch(items.len())?;

        for item in &items {
            self.limits.validate_value(&item.value)?;
            for val in item.properties.values() {
                self.limits.validate_value(val)?;
            }
        }

        let model = self
            .models
            .get_mut(&id)
            .ok_or(StoreError::ModelNotFound(id))?;
        let projected_cached = model.cached_item_count() + items.len();
        if projected_cached > self.limits.max_cached_items_per_model {
            return Err(StoreError::MaxCachedItemsPerModelExceeded {
                limit: self.limits.max_cached_items_per_model,
                current: model.cached_item_count(),
                attempted: projected_cached,
            });
        }

        model.insert_items(index, items)
    }

    /// Deletes items from a collection model by item identity or index range (§13 MODEL_DELETE).
    ///
    /// # Sparse Model Deletion Invariant (§8)
    ///
    /// Per §8, when deleting by `item_ids`, items not currently resident in the local sparse cache
    /// are accepted and still decrement logical `item_count` to ensure synchrony with the remote
    /// authoritative collection length without requiring full collection hydration.
    pub fn model_delete(
        &mut self,
        id: ModelId,
        index: Option<u64>,
        count: Option<u64>,
        item_ids: &[ItemId],
    ) -> Result<(), StoreError> {
        self.limits.validate_model_items_batch(item_ids.len())?;
        let model = self
            .models
            .get_mut(&id)
            .ok_or(StoreError::ModelNotFound(id))?;
        model.delete_items(index, count, item_ids)
    }

    /// Updates existing items in a collection model (§13 MODEL_UPDATE).
    pub fn model_update(
        &mut self,
        id: ModelId,
        index: Option<u64>,
        items: Vec<ModelItem>,
    ) -> Result<(), StoreError> {
        self.limits.validate_model_items_batch(items.len())?;

        for item in &items {
            self.limits.validate_value(&item.value)?;
            for val in item.properties.values() {
                self.limits.validate_value(val)?;
            }
        }

        let model = self
            .models
            .get_mut(&id)
            .ok_or(StoreError::ModelNotFound(id))?;
        model.update_items(index, items)
    }

    /// Resets/replaces a range of cached items in a collection model (§13 MODEL_RESET_RANGE).
    pub fn model_reset_range(
        &mut self,
        id: ModelId,
        start_index: u64,
        items: Vec<ModelItem>,
        total_count: Option<u64>,
    ) -> Result<(), StoreError> {
        self.limits.validate_model_items_batch(items.len())?;

        for item in &items {
            self.limits.validate_value(&item.value)?;
            for val in item.properties.values() {
                self.limits.validate_value(val)?;
            }
        }

        let model = self
            .models
            .get_mut(&id)
            .ok_or(StoreError::ModelNotFound(id))?;
        let end_index = start_index.saturating_add(items.len() as u64);
        let overlap = |model: &Model| {
            model
                .iter_cached_items()
                .filter(|(idx, _)| **idx >= start_index && **idx < end_index)
                .count()
        };
        let projected = |model: &Model| model.cached_item_count() - overlap(model) + items.len();
        let mut projected_cached = projected(model);
        if projected_cached > self.limits.max_cached_items_per_model {
            let need = projected_cached - self.limits.max_cached_items_per_model;
            model.evict_farthest_outside(start_index, end_index, need);
            projected_cached = projected(model);
        }
        if projected_cached > self.limits.max_cached_items_per_model {
            return Err(StoreError::MaxCachedItemsPerModelExceeded {
                limit: self.limits.max_cached_items_per_model,
                current: model.cached_item_count(),
                attempted: projected_cached,
            });
        }

        model.reset_range(start_index, items, total_count)
    }

    /// Applies a protobuf wire `Operation` directly to the live store graph (§13, §16).
    ///
    /// # Warning: Non-Transactional Mutation
    ///
    /// This method executes a single operation immediately against the live store graph without
    /// base revision verification, speculative staging isolation, or rollback on failure.
    /// For production wire handlers and compliant §12.1 atomic execution, always use
    /// [`SemanticStore::apply_wire_transaction`](crate::transaction::apply).
    /// This helper is intended primarily for low-level unit tests and bootstrap fixtures.
    pub fn apply_operation(&mut self, op: &srui_protocol::Operation) -> Result<(), StoreError> {
        let op = Operation::try_from(op.clone())
            .map_err(|e| StoreError::OperationError(e.to_string()))?;
        op.apply(self)?;
        // A lone operation is its own last touch of the model or columns it edits (§8).
        if let Some((node, touch)) = op.column_metadata_touch() {
            self.validate_column_metadata_commit(node, touch)?;
        }
        match op.model_id() {
            Some(model) => self.validate_model_tree(model),
            None => Ok(()),
        }
    }
}
