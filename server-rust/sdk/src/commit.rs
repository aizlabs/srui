//! Commit validators: a profile-neutral hook that every session commit path runs after staging and
//! before the commit is journaled, committed or broadcast (§4 inv. 13, §12.1, §18, §20.2, §26;
//! PX-071 `metrics-profile.md` 10.2, PX-072-G01).
//!
//! An extension profile whose rules the generic store cannot check (the metrics profile is the first)
//! registers a [`CommitValidator`] with the session. Each commit path calls [`CommitValidators::check`]
//! (or [`UiTransaction::check_commit`]) with the committed store as it is before the commit, the
//! operations that would be journaled and broadcast, and the staged store they produce. Any refusal
//! discards the whole commit: the revision, the store, the journal and every subscriber are left
//! untouched, and the caller gets the refusal as a typed [`StoreError`] (§12.1). Only after the commit
//! is admitted (journaled and committed) does the path call [`CommitValidators::admit`], so a validator that
//! keeps session-lifetime state advances it for admitted commits only.
//!
//! The commit paths are sessiond's `Session::transaction`/`transaction_with_result`,
//! `commit_transaction`, the model-range commit and the text-edit commit, and this SDK's
//! [`crate::Session::transaction`] and [`crate::Session::transaction_custom`]. A session with no
//! validators commits exactly as before: an empty [`CommitValidators`] does nothing. A panic in a
//! validator never poisons the session lock (see [`CommitValidators`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use srui_semantic_tree::{Operation, Revision, SemanticStore, StoreError};

use crate::UiTransaction;

/// A session-level check of a staged commit, for rules the generic store does not know (§4 inv.
/// 13, §12.1). It is profile-neutral: the session calls every registered validator on every commit.
///
/// Implementations must be deterministic and must not panic. [`CommitValidators`] contains a panic:
/// one in `check` refuses that commit, one in `admitted` marks the validator failed so it refuses
/// every later commit (fail-closed).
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
    /// same session lock as that check, and never for a refused or failed commit. It cannot refuse:
    /// the commit already stands. The default does nothing.
    fn admitted(&self, base_revision: Revision) {
        let _ = base_revision;
    }
}

/// Identity of a registered validator: the address of the object behind its `Arc`.
pub(crate) fn validator_key(validator: &dyn CommitValidator) -> usize {
    validator as *const dyn CommitValidator as *const () as usize
}

/// A session's registered validators (§12.1; PX-072-G01): the one place every commit path runs
/// them, so a panic in a validator is contained here on both sides of the commit.
///
/// - [`Self::check`] runs every validator in registration order on one staged commit and returns
///   the first refusal. A panicking `check` refuses that commit only.
/// - [`Self::admit`] tells every validator that the commit it last accepted was admitted. It runs
///   after the commit is committed and journaled, so it cannot refuse anything; a panicking
///   `admitted` is caught, the commit still stands and is still broadcast, and the session lock is
///   never poisoned. That validator's own state may then be stale (the metrics ledger would miss
///   the commit), so it is marked failed and every later [`Self::check`] refuses, fail-closed,
///   until the session ends.
#[derive(Debug, Default)]
pub struct CommitValidators {
    entries: Vec<Registered>,
}

#[derive(Debug)]
struct Registered {
    validator: Arc<dyn CommitValidator>,
    /// Set when `admitted` panicked; the validator then refuses every later commit.
    failed: AtomicBool,
}

impl CommitValidators {
    /// The validators a session starts with, in order.
    pub fn new(validators: impl IntoIterator<Item = Arc<dyn CommitValidator>>) -> Self {
        let mut out = Self::default();
        for validator in validators {
            out.push(validator);
        }
        out
    }

    /// Appends a validator; it judges every later commit.
    pub fn push(&mut self, validator: Arc<dyn CommitValidator>) {
        self.entries.push(Registered {
            validator,
            failed: AtomicBool::new(false),
        });
    }

    /// Number of registered validators.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// `true` when no validator is registered: every commit passes unchanged.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn contains_key(&self, key: usize) -> bool {
        self.entries
            .iter()
            .any(|entry| validator_key(entry.validator.as_ref()) == key)
    }

    /// Runs every validator, in registration order, on one staged commit. The first refusal is
    /// returned; a panicking validator refuses the commit, and one whose `admitted` panicked earlier
    /// refuses every commit.
    pub fn check(
        &self,
        before: &SemanticStore,
        ops: &[Operation],
        staged: &SemanticStore,
    ) -> Result<(), StoreError> {
        for entry in &self.entries {
            if entry.failed.load(Ordering::SeqCst) {
                return Err(StoreError::OperationError(
                    "a commit validator panicked while admitting an earlier commit, so its state \
                     may be stale; every later commit of this session is refused"
                        .to_string(),
                ));
            }
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                entry.validator.check(before, ops, staged)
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

    /// Tells every validator that the commit it last accepted against `base_revision` was
    /// admitted. A panicking `admitted` is caught and marks that validator failed (see the type).
    pub fn admit(&self, base_revision: Revision) {
        for entry in &self.entries {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                entry.validator.admitted(base_revision)
            }));
            if outcome.is_err() {
                entry.failed.store(true, Ordering::SeqCst);
            }
        }
    }
}

impl UiTransaction {
    /// Runs the session's commit validators on this staged transaction (see
    /// [`CommitValidators::check`]):
    /// `before` is the committed store the transaction was staged from.
    ///
    /// It first refuses the commit when a validator this transaction requires is not registered
    /// (for example a [`crate::metrics::MetricsProfile`] whose writer ran in it but which the
    /// session does not validate with), since that validator's rules would then go unenforced.
    pub fn check_commit(
        &self,
        before: &SemanticStore,
        validators: &CommitValidators,
    ) -> Result<(), StoreError> {
        if let Some(missing) = self
            .required_validators
            .iter()
            .find(|key| !validators.contains_key(**key))
        {
            return Err(StoreError::OperationError(format!(
                "this transaction requires commit validator {missing:#x}, which the session does \
                 not run: register it with the session's add_commit_validator before using it"
            )));
        }
        validators.check(before, self.operations(), self)
    }

    /// Records that this transaction may commit only on a session that runs `validator`.
    pub(crate) fn require_commit_validator(&mut self, validator: &dyn CommitValidator) {
        let key = validator_key(validator);
        if !self.required_validators.contains(&key) {
            self.required_validators.push(key);
        }
    }
}
