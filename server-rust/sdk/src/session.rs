//! Ergonomic Session API, transaction coordination, and in-process event dispatching (§6.1, §6.3, §7.6, §7.7, §12.1, §12.2, §13, §27, §29).
//!
//! # Architecture & Design Invariants
//!
//! - **§6.3 Promoted selection**: every commit calls [`UiTransaction::settle_promoted_selections`]
//!   (see [`crate::selection`]): a promotion naming an item its model does not hold is refused when
//!   this transaction assigned it and cleared in the same commit otherwise.
//! - **§8 Hierarchical models**: the same settlement first checks the `tree_depth` /
//!   `descendant_count` shape of every model the transaction touched
//!   ([`UiTransaction::check_model_trees`]), so a subtree edit is judged as a whole, exactly as a
//!   wire commit is. It then compares the `column_units` and `column_sensitivities` of every
//!   node whose column lists the transaction touched with its `columns`
//!   ([`UiTransaction::check_column_metadata`], PX-094-G01).
//! - **§12.1 Commit validators** (PX-072-G01): after that settlement, every commit runs the
//!   session's registered [`crate::commit::CommitValidator`]s on the staged commit; a refusal
//!   discards it. A recorded operation that failed to apply fails the transaction closed even when
//!   the closure swallowed the error, since every client would refuse it (PX-072 V4-F4).
//!
//! - **§29 Reference Server SDK Contract**: The application developer interacts with high-level
//!   semantic transactions (`session.transaction(|ui| { ... })`) and event handlers (`session.on(node, EVENT, handler)`).
//!   The SDK automatically manages transaction lifecycle, speculative staging, atomicity, revision advancement,
//!   and event validation without exposing base/new revision bookkeeping to the caller.
//! - **§12.1 Atomic Transactions & Revision Advancement**: Transactions are strictly all-or-nothing.
//!   A transaction operates on a private speculative staging store. If the transaction closure returns an error
//!   or panics, all mutations are discarded and the store is left in its exact pre-transaction state without side effects.
//!   Upon successful completion, mutations are committed atomically, advancing the store's revision by exactly one (`base + 1`).
//! - **§12.2 Commits Are Not Frames**: Commits establish semantic state-consistency boundaries, not render frames or display ticks.
//! - **§7.7 Semantic Input Routing & §27 Server Validation**: Incoming semantic events are validated against the
//!   authoritative store (verifying target node existence, interactive enabled state, and revision freshness)
//!   before dispatching to registered in-process handlers.
//! - **Lock-Safety & Reentrancy**: Handler invocations are executed outside internal mutex locks so handlers can freely
//!   execute nested transactions (`session.transaction(...)`) or dispatch further events without risk of deadlock.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::commit::{CommitValidator, CommitValidators};
use crate::metrics::SessionLedger;
use crate::selection::PromotionTracker;
use srui_resources::{PublishOutcome, ResourceEntry, ResourceError, ResourceStore};
use srui_semantic_tree::{
    ColumnTouch, Event, EventValidationError, ModelId, Node, NodeId, Operation, PropertyRef,
    ResourceHash, Revision, SemanticStore, StoreError, TxnError, TypeRef, Value,
};
use thiserror::Error;

/// Errors produced by the SRUI SDK Session and Transaction subsystem.
#[derive(Debug, Error)]
pub enum SdkError {
    /// Semantic store operation failure (§13, §26).
    #[error("store error: {0}")]
    Store(#[from] StoreError),

    /// Transaction lifecycle or limit violation (§12.1, §26).
    #[error("transaction error: {0}")]
    Transaction(#[from] TxnError),

    /// Event semantic validation failure (§7.7, §27).
    #[error("event validation error: {0}")]
    EventValidation(#[from] EventValidationError),

    /// Error returned by a user transaction closure.
    #[error("transaction closure failed: {0}")]
    User(String),

    /// Internal mutex lock was poisoned.
    #[error("session mutex lock poisoned")]
    LockPoisoned,

    /// Transaction closure panicked during execution.
    #[error("transaction panicked: {0}")]
    Panicked(String),

    /// Resource CAS publication or lookup failure (§14).
    #[error("resource error: {0}")]
    Resource(#[from] ResourceError),
}

fn lock_or_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Mutation surface shared by [`SemanticStore`] and transactional [`UiTransaction`] (§12.1, §13).
///
/// Typed widget builders and setters accept `&mut impl StoreMut` so mutations routed through
/// [`UiTransaction`] record [`Operation`]s for wire encoding, while direct store access remains
/// available for non-transactional tests and tooling.
pub trait StoreMut {
    /// Creates a node in the graph (§13 CREATE_NODE).
    fn create_node(
        &mut self,
        id: NodeId,
        node_type: TypeRef,
        parent_id: Option<NodeId>,
        child_index: Option<usize>,
        properties: impl IntoIterator<Item = (PropertyRef, Value)>,
    ) -> Result<(), StoreError>;

    /// Sets a property on a node (§13 SET_PROPERTY).
    fn set_property(
        &mut self,
        node: NodeId,
        prop: PropertyRef,
        val: Value,
    ) -> Result<Option<Value>, StoreError>;

    /// Clears a property from a node (§13 CLEAR_PROPERTY).
    fn clear_property(
        &mut self,
        node: NodeId,
        prop: PropertyRef,
    ) -> Result<Option<Value>, StoreError>;

    /// Deletes a node and its descendants (§13 DELETE_NODE).
    fn delete_node(&mut self, node: NodeId) -> Result<Vec<NodeId>, StoreError>;
}

impl StoreMut for SemanticStore {
    fn create_node(
        &mut self,
        id: NodeId,
        node_type: TypeRef,
        parent_id: Option<NodeId>,
        child_index: Option<usize>,
        properties: impl IntoIterator<Item = (PropertyRef, Value)>,
    ) -> Result<(), StoreError> {
        SemanticStore::create_node(self, id, node_type, parent_id, child_index, properties)
    }

    fn set_property(
        &mut self,
        node: NodeId,
        prop: PropertyRef,
        val: Value,
    ) -> Result<Option<Value>, StoreError> {
        SemanticStore::set_property(self, node, prop, val)
    }

    fn clear_property(
        &mut self,
        node: NodeId,
        prop: PropertyRef,
    ) -> Result<Option<Value>, StoreError> {
        SemanticStore::clear_property(self, node, prop)
    }

    fn delete_node(&mut self, node: NodeId) -> Result<Vec<NodeId>, StoreError> {
        SemanticStore::delete_node(self, node)
    }
}

/// Transactional UI context passed into [`Session::transaction`] closures (§12.1, §29).
///
/// `UiTransaction` wraps a speculative staging copy of the [`SemanticStore`].
/// Because it implements [`Deref<Target = SemanticStore>`], read-only store queries
/// (e.g. `ui.get_node(...)`) work directly. Mutations must go through [`StoreMut`] methods
/// (including typed widget builders and setters) so operations are recorded for wire encoding.
///
/// It also provides §29 convenience helpers such as [`UiTransaction::set`], [`UiTransaction::clear`],
/// and [`UiTransaction::delete`].
#[derive(Debug)]
pub struct UiTransaction {
    pub(crate) staged: SemanticStore,
    operations: Vec<Operation>,
    op_count: usize,
    max_ops: usize,
    /// Whether this transaction's promoted selections must be settled at commit (§6.3, §8).
    pub(crate) promotions: PromotionTracker,
    /// Collection models this transaction edited, whose hierarchical shape is checked at commit.
    touched_models: BTreeSet<ModelId>,
    /// Nodes whose `columns`, `column_units` or `column_sensitivities` this transaction set or
    /// cleared, and which, checked at commit (§8, PX-094-G01).
    touched_column_nodes: BTreeMap<NodeId, ColumnTouch>,
    /// A refusal that must fail the whole transaction even if the closure swallows it: an
    /// extension check such as [`crate::metrics::MetricsProfile::transaction`] sets it, and the
    /// commit path's settlement returns it ([`UiTransaction::settle_promoted_selections`]).
    failed: Option<StoreError>,
    /// How many of [`Self::operations`] passed [`crate::metrics::MetricsProfile::transaction`]'s
    /// check, so a later checked call in the same transaction accepts them.
    metrics_checked_ops: usize,
    /// Indices into [`Self::operations`] of operations that were recorded but failed to apply.
    /// The first such failure also fails the transaction closed (PX-072 V4-F4): the operation stays
    /// recorded, so committing would journal and broadcast an operation every client refuses
    /// (§12.1). The metrics profile's raw-operation guard reads the indices.
    unapplied_ops: Vec<usize>,
    /// Commit validators this transaction may only commit under (see
    /// [`UiTransaction::check_commit`]), by [`crate::commit`] identity.
    pub(crate) required_validators: Vec<usize>,
    /// The metrics profile's ledger across several checked calls in this transaction: the
    /// admitted ledger the first call started from, and the working ledger after the last call.
    /// The profile's own ledger advances only when the commit is admitted (PX-072-G01).
    pub(crate) metrics_ledger: Option<(SessionLedger, SessionLedger)>,
}

impl UiTransaction {
    /// Constructs a new `UiTransaction` wrapping a staging store.
    pub fn new(staged: SemanticStore, max_ops: usize) -> Self {
        Self {
            staged,
            operations: Vec::new(),
            op_count: 0,
            max_ops,
            promotions: PromotionTracker::default(),
            touched_models: BTreeSet::new(),
            touched_column_nodes: BTreeMap::new(),
            failed: None,
            metrics_checked_ops: 0,
            unapplied_ops: Vec::new(),
            required_validators: Vec::new(),
            metrics_ledger: None,
        }
    }

    pub(crate) fn metrics_checked_ops(&self) -> usize {
        self.metrics_checked_ops
    }

    pub(crate) fn set_metrics_checked_ops(&mut self, count: usize) {
        self.metrics_checked_ops = count;
    }

    /// Indices of recorded operations that failed to apply.
    pub(crate) fn unapplied_ops(&self) -> &[usize] {
        &self.unapplied_ops
    }

    /// Notes that the most recently recorded operation failed to apply, and fails the transaction
    /// closed with that error, so a caller that swallows it cannot commit the recorded operation
    /// (PX-072 V4-F4; every client would refuse the transaction, §12.1).
    fn note_applied<T>(&mut self, result: Result<T, StoreError>) -> Result<T, StoreError> {
        if let Err(error) = &result {
            if let Some(last) = self.operations.len().checked_sub(1) {
                self.unapplied_ops.push(last);
                self.fail_closed(error.clone());
            }
        }
        result
    }

    /// Makes the transaction fail closed: every later settlement, which every SDK and sessiond
    /// commit path runs, returns `error`, so the staged operations can never commit. The first
    /// recorded error is kept.
    pub(crate) fn fail_closed(&mut self, error: StoreError) {
        self.failed.get_or_insert(error);
    }

    /// The error that fails this transaction closed, if any.
    pub fn failed_closed(&self) -> Option<&StoreError> {
        self.failed.as_ref()
    }

    /// Checks the hierarchical shape of every model this transaction edited (§8, §26).
    ///
    /// Runs at commit from [`Self::settle_promoted_selections`], because a structural edit inside
    /// a subtree (insert or delete plus the ancestors' `descendant_count` update) is only valid
    /// as a whole. Models are checked in `ModelId` order, so the reported error is deterministic.
    pub fn check_model_trees(&self) -> Result<(), StoreError> {
        for &model in &self.touched_models {
            self.staged.validate_model_tree(model)?;
        }
        Ok(())
    }

    /// Checks that every node whose column lists this transaction touched holds `column_units`
    /// and `column_sensitivities` as long as its `columns` (§4 inv. 13, §8, PX-094-G01).
    ///
    /// Runs at commit from [`Self::settle_promoted_selections`], as a wire commit checks after the
    /// last operation touching the node, so the lists and `columns` may change in separate calls
    /// and a transaction that changes `columns` alone to another length is refused. A transaction
    /// that sets or clears `columns` must also set or clear each list the node keeps
    /// (`column_metadata_not_restated`), so a reorder restates both lists. Nodes are checked in
    /// `NodeId` order, so the reported error is deterministic.
    pub fn check_column_metadata(&self) -> Result<(), StoreError> {
        for (&node, &touch) in &self.touched_column_nodes {
            self.staged.validate_column_metadata_commit(node, touch)?;
        }
        Ok(())
    }

    /// Remembers the node whose column properties `op` touches, and which, if any.
    fn observe_columns(&mut self, op: &Operation) {
        if let Some((node, touch)) = op.column_metadata_touch() {
            self.touched_column_nodes
                .entry(node)
                .or_default()
                .merge(touch);
        }
    }

    /// Records an operation, enforcing the `max_transaction_operations` limit (§26).
    fn record_op(&mut self) -> Result<(), StoreError> {
        self.op_count += 1;
        if self.op_count > self.max_ops {
            return Err(StoreError::OperationError(format!(
                "maximum transaction operations exceeded (limit: {}, actual: {})",
                self.max_ops, self.op_count
            )));
        }
        Ok(())
    }

    /// Returns the number of mutations performed within this transaction.
    #[inline]
    pub fn op_count(&self) -> usize {
        self.op_count
    }

    /// Returns the operations recorded during this transaction.
    #[inline]
    pub fn operations(&self) -> &[Operation] {
        &self.operations
    }

    /// Consumes this context and returns the staging store.
    pub fn into_staged(self) -> SemanticStore {
        self.staged
    }

    /// Consumes this context and returns the staging store alongside recorded operations.
    pub fn into_staged_and_ops(self) -> (SemanticStore, Vec<Operation>) {
        (self.staged, self.operations)
    }

    /// Sets a property on a node within the active transaction (§13 SET_PROPERTY, §29).
    ///
    /// # Example
    ///
    /// ```rust
    /// # use srui_sdk::*;
    /// # let session = Session::new("test");
    /// # let btn = NodeId::new(1);
    /// # session.transaction(|ui| {
    /// #     Surface::builder(btn).create(ui)?;
    /// ui.set(btn, LABEL, "Submit")?;
    /// #     Ok(())
    /// # }).unwrap();
    /// ```
    pub fn set(
        &mut self,
        node: impl Into<NodeId>,
        prop: PropertyRef,
        val: impl Into<Value>,
    ) -> Result<Option<Value>, StoreError> {
        StoreMut::set_property(self, node.into(), prop, val.into())
    }

    /// Clears a property from a node within the active transaction (§13 CLEAR_PROPERTY, §29).
    pub fn clear(
        &mut self,
        node: impl Into<NodeId>,
        prop: PropertyRef,
    ) -> Result<Option<Value>, StoreError> {
        StoreMut::clear_property(self, node.into(), prop)
    }

    /// Creates a new node in the graph within the active transaction (§13 CREATE_NODE).
    pub fn create_node(
        &mut self,
        id: impl Into<NodeId>,
        node_type: TypeRef,
        parent_id: Option<NodeId>,
        child_index: Option<usize>,
        properties: impl IntoIterator<Item = (PropertyRef, Value)>,
    ) -> Result<(), StoreError> {
        StoreMut::create_node(
            self,
            id.into(),
            node_type,
            parent_id,
            child_index,
            properties,
        )
    }

    /// Deletes a node and all of its descendants within the active transaction (§13 DELETE_NODE).
    pub fn delete(&mut self, node: impl Into<NodeId>) -> Result<Vec<NodeId>, StoreError> {
        StoreMut::delete_node(self, node.into())
    }

    /// Moves a node to a new parent and/or child index within the active transaction (§13 MOVE_NODE).
    pub fn move_node(
        &mut self,
        node: impl Into<NodeId>,
        new_parent_id: Option<NodeId>,
        new_child_index: Option<usize>,
    ) -> Result<(), StoreError> {
        let node_id = node.into();
        self.record_op()?;
        self.operations.push(Operation::move_node(
            node_id,
            new_parent_id,
            new_child_index,
        ));
        let result = self
            .staged
            .move_node(node_id, new_parent_id, new_child_index);
        self.note_applied(result)
    }

    /// Reorders the children of a parent node within the active transaction (§13 REORDER_CHILDREN).
    pub fn reorder_children(
        &mut self,
        parent: impl Into<NodeId>,
        new_order: &[NodeId],
    ) -> Result<(), StoreError> {
        let parent_id = parent.into();
        self.record_op()?;
        self.operations.push(Operation::reorder_children(
            parent_id,
            new_order.iter().copied(),
        ));
        let result = self.staged.reorder_children(parent_id, new_order);
        self.note_applied(result)
    }

    /// Applies a low-level mutation [`Operation`] to the staging store (§13).
    pub fn apply_op(&mut self, op: &Operation) -> Result<(), StoreError> {
        self.record_op()?;
        self.operations.push(op.clone());
        self.promotions.observe(op);
        if let Some(model) = op.model_id() {
            self.touched_models.insert(model);
        }
        self.observe_columns(op);
        let result = op.apply(&mut self.staged);
        self.note_applied(result)
    }
}

impl Deref for UiTransaction {
    type Target = SemanticStore;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.staged
    }
}

impl StoreMut for UiTransaction {
    fn create_node(
        &mut self,
        id: NodeId,
        node_type: TypeRef,
        parent_id: Option<NodeId>,
        child_index: Option<usize>,
        properties: impl IntoIterator<Item = (PropertyRef, Value)>,
    ) -> Result<(), StoreError> {
        let props: Vec<(PropertyRef, Value)> = properties.into_iter().collect();
        self.record_op()?;
        let op = Operation::create_node(id, node_type, parent_id, child_index, props.clone());
        self.promotions.observe(&op);
        self.observe_columns(&op);
        self.operations.push(op);
        let result = self
            .staged
            .create_node(id, node_type, parent_id, child_index, props);
        self.note_applied(result)
    }

    fn set_property(
        &mut self,
        node: NodeId,
        prop: PropertyRef,
        val: Value,
    ) -> Result<Option<Value>, StoreError> {
        self.record_op()?;
        let op = Operation::set_property(node, prop, val.clone());
        self.promotions.observe(&op);
        self.observe_columns(&op);
        self.operations.push(op);
        let result = self.staged.set_property(node, prop, val);
        self.note_applied(result)
    }

    fn clear_property(
        &mut self,
        node: NodeId,
        prop: PropertyRef,
    ) -> Result<Option<Value>, StoreError> {
        self.record_op()?;
        let op = Operation::clear_property(node, prop);
        self.promotions.observe(&op);
        self.observe_columns(&op);
        self.operations.push(op);
        let result = self.staged.clear_property(node, prop);
        self.note_applied(result)
    }

    fn delete_node(&mut self, node: NodeId) -> Result<Vec<NodeId>, StoreError> {
        self.record_op()?;
        self.operations.push(Operation::delete_node(node));
        let result = self.staged.delete_node(node);
        self.note_applied(result)
    }
}

/// Type alias for event handler callbacks (§29).
pub type HandlerFn = Arc<dyn Fn(&Session, &Event) + Send + Sync + 'static>;

struct SessionInner {
    session_id: String,
    store: SemanticStore,
    resources: ResourceStore,
    handlers: HashMap<(NodeId, TypeRef), Vec<HandlerFn>>,
    /// Run on every commit after staging; empty unless the application registers one.
    commit_validators: CommitValidators,
}

impl std::fmt::Debug for SessionInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionInner")
            .field("session_id", &self.session_id)
            .field("store", &self.store)
            .field("resources", &self.resources)
            .field("handler_count", &self.handlers.len())
            .field("commit_validators", &self.commit_validators.len())
            .finish()
    }
}

/// Authoritative server-side semantic session controller (§6.1, §6.3, §12.1, §27, §29).
///
/// `Session` provides the primary application-facing API for SRUI applications:
/// - Opening atomic mutation transactions: [`Session::transaction`]
/// - Registering semantic event listeners: [`Session::on`]
/// - In-process event delivery: [`Session::dispatch`]
/// - Querying committed semantic state: [`Session::with_store`], [`Session::current_revision`], [`Session::get_node`]
///
/// `Session` is cheaply cloneable (`Arc`-backed) and thread-safe (`Send + Sync`).
#[derive(Debug, Clone)]
pub struct Session {
    inner: Arc<Mutex<SessionInner>>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new("default")
    }
}

impl Session {
    /// Constructs a new semantic session with the given session ID and default limits (§6.1, §26).
    pub fn new(session_id: impl Into<String>) -> Self {
        Self::with_custom_store(session_id, SemanticStore::new())
    }

    /// Constructs a new semantic session with a pre-configured [`SemanticStore`].
    pub fn with_custom_store(session_id: impl Into<String>, store: SemanticStore) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SessionInner {
                session_id: session_id.into(),
                store,
                resources: ResourceStore::new(),
                handlers: HashMap::new(),
                commit_validators: CommitValidators::default(),
            })),
        }
    }

    /// Registers a [`CommitValidator`] that every later commit of this session runs after staging
    /// and before the store advances ([`crate::commit`], PX-072-G01). A refusal discards the whole
    /// transaction, which returns it as [`SdkError::Store`]. Register before writing any content
    /// the validator governs.
    pub fn add_commit_validator(&self, validator: Arc<dyn CommitValidator>) {
        let mut guard = lock_or_recover(&self.inner);
        guard.commit_validators.push(validator);
    }

    /// Publishes immutable `bytes` into this in-process session resource CAS (§14).
    ///
    /// Returns the canonical [`ResourceHash`]. Identical content is deduplicated.
    ///
    /// This SDK session has no network outbound path: published bytes are retained locally
    /// for in-process lookup only. Live delivery to attached clients requires
    /// [`srui_sessiond::Session::publish_resource`] (or an equivalent runtime that owns an
    /// outbound hub). Prefer that API when serving remote renderers.
    pub fn publish_resource(&self, bytes: impl AsRef<[u8]>) -> Result<PublishOutcome, SdkError> {
        let mut guard = self.inner.lock().map_err(|_| SdkError::LockPoisoned)?;
        Ok(guard.resources.publish_resource(bytes)?)
    }

    /// Looks up a retained resource by hash (§14).
    pub fn lookup_resource(&self, hash: &ResourceHash) -> Option<ResourceEntry> {
        let guard = lock_or_recover(&self.inner);
        guard.resources.lookup(hash).cloned()
    }

    /// Returns the session ID string (§6.1).
    pub fn session_id(&self) -> String {
        let guard = lock_or_recover(&self.inner);
        guard.session_id.clone()
    }

    /// Returns the current committed revision of the session graph (§12.1).
    pub fn current_revision(&self) -> Revision {
        let guard = lock_or_recover(&self.inner);
        guard.store.revision()
    }

    /// Returns the total number of active nodes currently in the store (§6.2).
    pub fn node_count(&self) -> usize {
        let guard = lock_or_recover(&self.inner);
        guard.store.node_count()
    }

    /// Returns `true` if an active node exists with the given ID.
    pub fn contains_node(&self, node: impl Into<NodeId>) -> bool {
        let guard = lock_or_recover(&self.inner);
        guard.store.contains_node(node.into())
    }

    /// Returns a clone of the node with the given ID, if it exists in the store.
    pub fn get_node(&self, node: impl Into<NodeId>) -> Option<Node> {
        let guard = lock_or_recover(&self.inner);
        guard.store.get_node(node.into()).cloned()
    }

    /// Returns a list of top-level root node IDs.
    pub fn root_ids(&self) -> Vec<NodeId> {
        let guard = lock_or_recover(&self.inner);
        guard.store.root_ids().to_vec()
    }

    /// Executes a read-only query closure against the committed [`SemanticStore`].
    pub fn with_store<T, F>(&self, f: F) -> T
    where
        F: FnOnce(&SemanticStore) -> T,
    {
        let guard = lock_or_recover(&self.inner);
        f(&guard.store)
    }

    /// Opens an atomic semantic transaction advancing the graph from revision `N` to `N + 1` (§12.1, §29).
    ///
    /// The closure `f(&mut ui)` receives a [`UiTransaction`] context, allowing any typed widget builder
    /// or mutator to be invoked.
    ///
    /// # Transaction Semantics
    ///
    /// 1. A private speculative staging store is opened.
    /// 2. The closure `f(&mut ui)` performs mutations via typed widget mutators or `ui.set(...)` methods.
    /// 3. If `f` returns `Ok(val)`:
    ///    - The transaction is committed atomically.
    ///    - The store's revision advances by exactly 1 (`base_revision.next()`).
    ///    - `Ok(val)` is returned.
    /// 4. If `f` returns `Err(e)`:
    ///    - All staged mutations are discarded.
    ///    - The store remains in its exact pre-transaction state without side effects.
    ///    - `Err(SdkError::Store(...))` is returned.
    /// 5. If `f` panics:
    ///    - The panic is caught via unwind safety, discarding all staged mutations.
    ///    - The store remains in its exact pre-transaction state and revision.
    ///    - `Err(SdkError::Panicked(...))` is returned.
    ///
    /// # Example
    ///
    /// ```rust
    /// # use srui_sdk::*;
    /// let session = Session::new("test");
    /// let progress = NodeId::new(1);
    /// let status = NodeId::new(2);
    ///
    /// session.transaction(|ui| {
    ///     Progress::builder(progress).create(ui)?;
    ///     Text::builder(status).create(ui)?;
    ///     ui.set(progress, VALUE, 0.72)?;
    ///     ui.set(status, TEXT, "Running tests")?;
    ///     Ok(())
    /// }).expect("transaction failed");
    ///
    /// assert_eq!(session.current_revision().get(), 1);
    /// ```
    /// # Deadlock / Reentrancy Notice
    ///
    /// The session lock is held for the duration of the transaction closure to guarantee atomic staging.
    /// Transactions are therefore non-reentrant: calling `session.transaction` from within another
    /// `session.transaction` closure on the same session will result in a deadlock.
    /// Handlers registered via [`Session::on`] are executed outside the lock and can safely call `session.transaction`.
    pub fn transaction<T, F>(&self, f: F) -> Result<T, SdkError>
    where
        F: FnOnce(&mut UiTransaction) -> Result<T, StoreError>,
    {
        let mut guard = self.inner.lock().map_err(|_| SdkError::LockPoisoned)?;
        let base_revision = guard.store.revision();
        let max_ops = guard.store.limits().max_transaction_operations;
        let mut ui = UiTransaction::new(guard.store.clone_staging(), max_ops);

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            f(&mut ui).and_then(|val| ui.settle_promoted_selections().map(|()| val))
        }));

        match result {
            Ok(Ok(val)) => {
                // Commit validators judge the staged commit before the store advances.
                ui.check_commit(&guard.store, &guard.commit_validators)?;
                let new_rev = base_revision.next();
                guard.store.commit_staging(ui.into_staged(), new_rev);
                guard.commit_validators.admit(base_revision);
                Ok(val)
            }
            Ok(Err(store_err)) => {
                // Staged mutations dropped; store remains untouched at base_revision
                Err(SdkError::Store(store_err))
            }
            Err(panic_payload) => {
                let panic_msg = if let Some(s) = panic_payload.downcast_ref::<&str>() {
                    s.to_string()
                } else if let Some(s) = panic_payload.downcast_ref::<String>() {
                    s.clone()
                } else {
                    "unknown panic".to_string()
                };
                Err(SdkError::Panicked(panic_msg))
            }
        }
    }

    /// Opens an atomic semantic transaction with a custom error type (§12.1, §29).
    pub fn transaction_custom<T, E, F>(&self, f: F) -> Result<T, SdkError>
    where
        F: FnOnce(&mut UiTransaction) -> Result<T, E>,
        E: std::fmt::Display,
    {
        let mut guard = self.inner.lock().map_err(|_| SdkError::LockPoisoned)?;
        let base_revision = guard.store.revision();
        let max_ops = guard.store.limits().max_transaction_operations;
        let mut ui = UiTransaction::new(guard.store.clone_staging(), max_ops);

        // Execute closure inside catch_unwind to ensure atomicity even if the closure panics
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut ui)));

        match result {
            Ok(Ok(val)) => {
                if let Err(store_err) = ui.settle_promoted_selections() {
                    return Err(SdkError::Store(store_err));
                }
                // Commit validators judge the staged commit before the store advances.
                ui.check_commit(&guard.store, &guard.commit_validators)?;
                let new_rev = base_revision.next();
                guard.store.commit_staging(ui.into_staged(), new_rev);
                guard.commit_validators.admit(base_revision);
                Ok(val)
            }
            Ok(Err(user_err)) => {
                // Staged mutations dropped; store remains untouched at base_revision
                Err(SdkError::User(user_err.to_string()))
            }
            Err(panic_payload) => {
                // Panicked closure: staged mutations dropped; store remains untouched
                let panic_msg = if let Some(s) = panic_payload.downcast_ref::<&str>() {
                    s.to_string()
                } else if let Some(s) = panic_payload.downcast_ref::<String>() {
                    s.clone()
                } else {
                    "unknown panic".to_string()
                };
                Err(SdkError::Panicked(panic_msg))
            }
        }
    }

    /// Convenience wrapper for running an infallible transaction closure (§12.1, §29).
    pub fn transaction_sync<T, F>(&self, f: F) -> Result<T, SdkError>
    where
        F: FnOnce(&mut UiTransaction) -> T,
    {
        self.transaction(|ui| Ok(f(ui)))
    }

    /// Registers an in-process semantic event handler for the given node and event type (§7.6, §29).
    ///
    /// When a matching [`Event`] is delivered via [`Session::dispatch`], `handler(&Session, &Event)`
    /// is invoked. Handlers are executed without holding internal mutex locks, enabling handlers
    /// to safely open new transactions or dispatch further events.
    ///
    /// # Example
    ///
    /// ```rust
    /// # use srui_sdk::*;
    /// let session = Session::new("test");
    /// let button = NodeId::new(1);
    ///
    /// session.transaction(|ui| {
    ///     Button::builder(button).label("Approve").create(ui)?;
    ///     Ok(())
    /// }).unwrap();
    ///
    /// session.on(button, ACTIVATE, |ctx, event| {
    ///     ctx.transaction(|ui| {
    ///         ui.set(event.node_id, LABEL, "Approved!")?;
    ///         Ok(())
    ///     }).unwrap();
    /// });
    /// ```
    pub fn on<F>(&self, node: impl Into<NodeId>, event_type: TypeRef, handler: F)
    where
        F: Fn(&Session, &Event) + Send + Sync + 'static,
    {
        let mut guard = lock_or_recover(&self.inner);
        guard
            .handlers
            .entry((node.into(), event_type))
            .or_default()
            .push(Arc::new(handler));
    }

    /// Returns the number of registered handlers for a specific node and event type.
    pub fn handler_count(&self, node: impl Into<NodeId>, event_type: TypeRef) -> usize {
        let guard = lock_or_recover(&self.inner);
        guard
            .handlers
            .get(&(node.into(), event_type))
            .map(|v| v.len())
            .unwrap_or(0)
    }

    /// Clears all registered event handlers from this session.
    pub fn clear_handlers(&self) {
        let mut guard = lock_or_recover(&self.inner);
        guard.handlers.clear();
    }

    /// Delivers an incoming semantic event to the session (§7.7, §27, §29).
    ///
    /// # Execution Flow
    ///
    /// 1. Validates the event against the current graph:
    ///    - Verifies the target `node_id` exists in the store ([`EventValidationError::NodeNotFound`]).
    ///    - Verifies the target node is interactive / not disabled ([`EventValidationError::NodeDisabled`]).
    ///    - Verifies `observed_revision <= current_revision` ([`EventValidationError::FutureRevision`]).
    /// 2. Locates matching registered handlers for `(event.node_id, event.event_type)`.
    /// 3. Releases the internal session lock.
    /// 4. Invokes matching handlers sequentially with `(&Session, &Event)`.
    ///
    /// Returns `Ok(usize)` indicating the number of matching handlers executed, or `Err(SdkError)`
    /// if event validation failed.
    pub fn dispatch(&self, event: impl Into<Event>) -> Result<usize, SdkError> {
        let event = event.into();

        // 1. Validate event and extract handlers under lock
        let matching_handlers = {
            let guard = self.inner.lock().map_err(|_| SdkError::LockPoisoned)?;
            event.validate(&guard.store)?;

            guard
                .handlers
                .get(&(event.node_id, event.event_type))
                .cloned()
                .unwrap_or_default()
        }; // Lock released here!

        // 2. Invoke matching handlers outside lock
        let count = matching_handlers.len();
        for handler in matching_handlers {
            handler(self, &event);
        }

        Ok(count)
    }
}

#[cfg(test)]
impl Session {
    fn poison_lock_for_test(&self) {
        let inner = Arc::clone(&self.inner);
        let _ = std::panic::catch_unwind(|| {
            let _guard = inner.lock().unwrap();
            panic!("test lock poison");
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_getters_survive_poisoned_lock() {
        let session = Session::new("poison-test");
        session.poison_lock_for_test();
        assert_eq!(session.session_id(), "poison-test");
        assert_eq!(session.current_revision().get(), 0);
        assert_eq!(session.node_count(), 0);
    }
}
