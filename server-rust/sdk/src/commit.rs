//! Commit validators: a profile-neutral hook that every session commit path runs after staging and
//! before the commit is journaled, committed or broadcast (§4 inv. 13, §12.1, §18, §20.2, §26;
//! PX-071 `metrics-profile.md` 10.2, PX-072-G01).
//!
//! An extension profile whose rules the generic store cannot check (the metrics profile is the first)
//! registers a [`CommitValidator`] with the session. Each commit path calls [`check_commit`] (or
//! [`UiTransaction::check_commit`]) with the committed store as it is before the commit, the
//! operations that would be journaled and broadcast, and the staged store they produce. Any refusal
//! discards the whole commit: the revision, the store, the journal and every subscriber are left
//! untouched, and the caller gets the refusal as a typed [`StoreError`] (§12.1). Only after the commit
//! is admitted (journaled and committed) does the path call [`admit_commit`], so a validator that
//! keeps session-lifetime state advances it for admitted commits only.
//!
//! The commit paths are sessiond's `Session::transaction`/`transaction_with_result`,
//! `commit_transaction`, the model-range commit and the text-edit commit, and this SDK's
//! [`crate::Session::transaction`] and [`crate::Session::transaction_custom`]. A session with no
//! validators commits exactly as before: [`check_commit`] over an empty list does nothing.

use std::sync::Arc;

use srui_semantic_tree::{Operation, Revision, SemanticStore, StoreError};

use crate::UiTransaction;

/// A session-level check of a staged commit, for rules the generic store does not know (§4 inv.
/// 13, §12.1). It is profile-neutral: the session calls every registered validator on every commit.
///
/// Implementations must be deterministic and must not panic; a panic is caught by [`check_commit`]
/// and refuses the commit (fail-closed).
pub trait CommitValidator: Send + Sync + std::fmt::Debug {
    /// Judges one commit. `before` is the committed store (revision *N*), `ops` the operations that
    /// would be journaled and broadcast as revision *N + 1*, and `staged` the store they produce.
    /// `Err` refuses the whole commit.
    fn check(
        &self,
        before: &SemanticStore,
        ops: &[Operation],
        staged: &SemanticStore,
    ) -> Result<(), StoreError>;

    /// Called once the commit that [`Self::check`] last accepted against base revision
    /// `base_revision` has been admitted (committed and, in sessiond, journaled). Called under the
    /// same session lock as that check, and never for a refused or failed commit. The default does
    /// nothing.
    fn admitted(&self, base_revision: Revision) {
        let _ = base_revision;
    }
}

/// Identity of a registered validator: the address of the object behind its `Arc`.
pub(crate) fn validator_key(validator: &dyn CommitValidator) -> usize {
    validator as *const dyn CommitValidator as *const () as usize
}

/// Runs every validator, in registration order, on one staged commit. The first refusal is
/// returned; a panicking validator refuses the commit.
pub fn check_commit(
    validators: &[Arc<dyn CommitValidator>],
    before: &SemanticStore,
    ops: &[Operation],
    staged: &SemanticStore,
) -> Result<(), StoreError> {
    for validator in validators {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            validator.check(before, ops, staged)
        }));
        match outcome {
            Ok(result) => result?,
            Err(_) => {
                return Err(StoreError::OperationError(
                    "a commit validator panicked; the commit is refused".to_string(),
                ))
            }
        }
    }
    Ok(())
}

/// Tells every validator that the commit it last accepted against `base_revision` was admitted.
pub fn admit_commit(validators: &[Arc<dyn CommitValidator>], base_revision: Revision) {
    for validator in validators {
        validator.admitted(base_revision);
    }
}

impl UiTransaction {
    /// Runs the session's commit validators on this staged transaction (see [`check_commit`]):
    /// `before` is the committed store the transaction was staged from.
    ///
    /// It first refuses the commit when a validator this transaction requires is not registered
    /// (for example a [`crate::metrics::MetricsProfile`] whose writer ran in it but which the
    /// session does not validate with), since that validator's rules would then go unenforced.
    pub fn check_commit(
        &self,
        before: &SemanticStore,
        validators: &[Arc<dyn CommitValidator>],
    ) -> Result<(), StoreError> {
        if let Some(missing) = self.required_validators.iter().find(|key| {
            !validators
                .iter()
                .any(|v| validator_key(v.as_ref()) == **key)
        }) {
            return Err(StoreError::OperationError(format!(
                "this transaction requires commit validator {missing:#x}, which the session does \
                 not run: register it with the session's add_commit_validator before using it"
            )));
        }
        check_commit(validators, before, self.operations(), self)
    }

    /// Records that this transaction may commit only on a session that runs `validator`.
    pub(crate) fn require_commit_validator(&mut self, validator: &dyn CommitValidator) {
        let key = validator_key(validator);
        if !self.required_validators.contains(&key) {
            self.required_validators.push(key);
        }
    }
}
