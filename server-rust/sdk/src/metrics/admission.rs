//! The metrics profile as a session [`CommitValidator`] (PX-071 spec 10.2, 10.3; PX-072-G01; D1
//! §4 inv. 13, §12.1, §18, §20.2, §26).
//!
//! Every commit of a session that registered the profile is judged here after staging and before
//! it is journaled or broadcast, whichever path built it: a session transaction that never called
//! [`MetricsProfile::transaction`] (B0), a pre-built `commit_transaction` (B1), operations applied
//! after the last checked call (B4), and sessiond's model-range and text-edit commits.
//!
//! A commit that touches the profile is replayed through [`TransactionCheck`] on one staging copy
//! of the committed store, exactly as a capable client applies it, so the refusal carries the rule
//! ID that client reports (spec 10.3). A commit that cannot change any rule's outcome (see
//! [`touches_profile`]) is admitted without a copy. The [`SessionLedger`] the replay returns is kept
//! pending and becomes the profile's ledger only when the session admits the commit
//! ([`CommitValidator::admitted`]), so a refused or failed commit never advances it. An admission
//! that does not match the pending check means the ledger may have missed a commit: every later
//! commit that touches the profile is then refused (fail-closed).

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard};

use srui_semantic_tree::{
    ModelId, NodeId, Operation, PropertyRef, Revision, SemanticStore, StoreError, TypeRef, Value,
};

use super::validate::TransactionCheck;
use super::{MetricsNamespace, MetricsProfile};
use crate::commit::CommitValidator;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl CommitValidator for MetricsProfile {
    fn check(
        &self,
        before: &SemanticStore,
        ops: &[Operation],
        staged: &SemanticStore,
    ) -> Result<(), StoreError> {
        let mut pending = lock(&self.pending);
        // Whatever an earlier, unadmitted check left behind belongs to a commit that never landed.
        *pending = None;
        if !touches_profile(self.namespace(), before, ops, staged) {
            return Ok(());
        }
        if self.ledger_lost.load(Ordering::SeqCst) {
            return Err(StoreError::OperationError(
                "metrics profile ledger lost track of an admitted commit (one MetricsProfile \
                 serves one session), so every later commit that touches the profile is refused"
                    .to_string(),
            ));
        }
        self.staging_clones.fetch_add(1, Ordering::Relaxed);
        let mut replica = before.clone_staging();
        let next =
            TransactionCheck::apply_all(&mut replica, self.namespace(), &self.ledger(), ops)?;
        *pending = Some((before.revision(), next));
        Ok(())
    }

    fn admitted(&self, base_revision: Revision) {
        let Some((revision, next)) = lock(&self.pending).take() else {
            return; // the commit did not touch the profile: the ledger is unchanged
        };
        if revision == base_revision {
            *lock(&self.ledger) = next;
        } else {
            // Admitted without the check that accepted this commit (a profile shared between
            // sessions, or a commit path that skipped the check): the ledger may now miss a
            // commit, so it can no longer vouch for D1 or S4. Fail closed from here on.
            self.ledger_lost.store(true, Ordering::SeqCst);
        }
    }
}

/// Whether a commit could change the outcome of any profile rule, so that it must be replayed.
///
/// It answers `false` only when no operation creates, edits, moves or deletes a profile node or
/// model, a node inside a profile node's subtree (its fallback), or a subtree holding a profile
/// node; writes a profile-namespace property anywhere; or points a `model_ref` at a profile model.
/// Those are every input of the operation rules (spec 10.3 step 1.1: profile node and model
/// operations only) and of the end rules (step 2 reads profile models, profile nodes with their
/// properties and fallback subtrees, profile properties on standard nodes and `model_ref`s naming
/// profile models). The committed store already held every rule (each earlier commit was judged
/// here, which is why the validator is registered before any profile content exists), so such a
/// commit leaves every rule holding and the ledger unchanged. A node the commit creates is placed
/// by its `CREATE_NODE` parent and any `MOVE_NODE`, each judged on its own, so a later operation on
/// it needs no store lookup; any other node in neither store counts as touching: a needless
/// replay, never a missed one.
///
/// Cost: per operation, the ancestor chain of the nodes it names in both stores, plus the subtree
/// of a deleted or moved node in `before`; no copy.
pub(crate) fn touches_profile(
    ns: MetricsNamespace,
    before: &SemanticStore,
    ops: &[Operation],
    staged: &SemanticStore,
) -> bool {
    let profile_type = |ty: TypeRef| ty.namespace_id == ns.id();
    let profile_model = |id: ModelId| {
        [before, staged].into_iter().any(|store| {
            store
                .get_model(id)
                .is_some_and(|model| profile_type(model.model_type))
        })
    };
    // Nodes this commit creates. Where one of them ever sits is decided by the operation that
    // created it under a parent, or moved it, and each of those is judged below.
    let created: HashSet<NodeId> = ops
        .iter()
        .filter_map(|op| match op {
            Operation::CreateNode { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    // The node, or one of its ancestors, is a profile node in either store. A node in neither
    // store counts as inside one unless this commit created it (and deleted it again).
    let in_profile_subtree = |id: NodeId| {
        let mut known = false;
        for store in [before, staged] {
            let mut current = store.get_node(id);
            known |= current.is_some();
            let mut steps = 0usize;
            while let Some(node) = current {
                if profile_type(node.node_type) {
                    return true;
                }
                steps += 1;
                if steps > store.node_count() {
                    return true; // not a tree: never expected, judged fail-safe
                }
                current = node.parent_id.and_then(|parent| store.get_node(parent));
            }
        }
        !known && !created.contains(&id)
    };
    // The subtree rooted at `id` in `before` holds a profile node.
    let holds_profile_node = |id: NodeId| {
        let mut stack = vec![id];
        let mut seen = HashSet::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(node) = before.get_node(id) {
                if profile_type(node.node_type) {
                    return true;
                }
                stack.extend(node.ordered_children.iter().copied());
            }
        }
        false
    };
    let profile_property = |property: &PropertyRef, value: Option<&Value>| {
        property.namespace_id == ns.id()
            || (*property == PropertyRef::MODEL_REF
                && matches!(value, Some(Value::UnsignedInt(model)) if profile_model(ModelId::new(*model))))
    };
    ops.iter().any(|op| match op {
        Operation::CreateNode {
            node_type,
            parent_id,
            properties,
            ..
        } => {
            profile_type(*node_type)
                || parent_id.is_some_and(in_profile_subtree)
                || properties
                    .iter()
                    .any(|(property, value)| profile_property(property, Some(value)))
        }
        Operation::DeleteNode { id } => in_profile_subtree(*id) || holds_profile_node(*id),
        Operation::SetProperty {
            id,
            property,
            value,
        } => in_profile_subtree(*id) || profile_property(property, Some(value)),
        Operation::ClearProperty { id, property } => {
            in_profile_subtree(*id) || profile_property(property, None)
        }
        Operation::BatchPropertySet { id, properties } => {
            in_profile_subtree(*id)
                || properties
                    .iter()
                    .any(|(property, value)| profile_property(property, Some(value)))
        }
        Operation::MoveNode {
            id, new_parent_id, ..
        } => {
            in_profile_subtree(*id)
                || holds_profile_node(*id)
                || new_parent_id.is_some_and(in_profile_subtree)
        }
        Operation::ReorderChildren { parent_id, .. } => in_profile_subtree(*parent_id),
        Operation::CreateModel { model_type, .. } => profile_type(*model_type),
        Operation::ModelInsert { id, .. }
        | Operation::ModelDelete { id, .. }
        | Operation::ModelUpdate { id, .. }
        | Operation::ModelResetRange { id, .. } => profile_model(*id),
    })
}
