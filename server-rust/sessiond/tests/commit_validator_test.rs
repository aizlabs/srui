//! The profile-neutral commit-validator hook on every sessiond commit path (PX-072-G01; D1 §4 inv.
//! 13, §12.1, §18, §20.2, §26).
//!
//! For each path (`transaction`, `transaction_with_result`, `commit_transaction`, the model-range
//! commit and the text-edit commit):
//!
//! - a refusing validator leaves the revision, the journal (no replayable entry), every subscriber
//!   (nothing delivered) and the store untouched, returns a typed error, and is never told the
//!   commit was admitted;
//! - an accepting validator commits exactly what a session without validators commits, sees the
//!   committed store before the commit, the journaled operations and the staged store, and is told
//!   once, after journaling, that the commit was admitted.
//!
//! Plus: a panicking validator refuses without wedging the session, the first refusal of several
//! validators wins and no validator is told of a refused commit, and a recorded operation that
//! failed to apply never commits even when the closure swallowed the error (PX-072 V4-F4).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use srui_protocol::Transaction as WireTransaction;
use srui_sdk::{CommitValidator, Surface, Table, TextInput};
use srui_semantic_tree::{
    EditSeq, Event as DomainEvent, EventValidationError, ItemId, ModelId, ModelItem, NodeId,
    Operation, PropertyRef, Revision, SemanticStore, StoreError, Transaction, TypeRef, Value,
};
use srui_sessiond::{
    EventOutcome, LogicalChannelClass, ModelRangeError, ModelRangeFulfillment, ModelRangeProvider,
    ModelRangeQuery, OutboundReceiver, Session, SessionConfig, SessionError,
};

const SURFACE: u64 = 1;
const LABEL_NODE: u64 = 2;
const EDITOR: u64 = 3;
const TABLE: u64 = 4;
const MODEL: u64 = 7;
const CLIENT: &[u8] = b"commit-validator-client";

/// One `check` call as the validator saw it.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    before_revision: u64,
    ops: Vec<Operation>,
    staged_label: Option<Value>,
    staged_editor: Option<Value>,
    staged_held: usize,
}

/// A profile-neutral test validator that records what it sees and refuses or panics on demand.
#[derive(Debug, Default)]
struct Recorder {
    name: &'static str,
    refuse: AtomicBool,
    panic: AtomicBool,
    /// Panic in `admitted`, after the commit is journaled (VER1-F1).
    panic_on_admit: AtomicBool,
    seen: Mutex<Vec<Seen>>,
    admitted: Mutex<Vec<Revision>>,
    /// Shared log of `(validator, event)` across several validators, to check order.
    log: Option<Arc<Mutex<Vec<String>>>>,
}

impl Recorder {
    fn named(name: &'static str, log: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            name,
            log: Some(log),
            ..Self::default()
        }
    }

    fn reset(&self) {
        self.seen.lock().unwrap().clear();
        self.admitted.lock().unwrap().clear();
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn admitted(&self) -> Vec<Revision> {
        self.admitted.lock().unwrap().clone()
    }
}

fn property(store: &SemanticStore, node: u64, property: PropertyRef) -> Option<Value> {
    store
        .get_node(NodeId::new(node))
        .and_then(|node| node.get_property(property).cloned())
}

impl CommitValidator for Recorder {
    fn check(
        &self,
        before: &SemanticStore,
        ops: &[Operation],
        staged: &SemanticStore,
    ) -> Result<(), StoreError> {
        self.seen.lock().unwrap().push(Seen {
            before_revision: before.revision().get(),
            ops: ops.to_vec(),
            staged_label: property(staged, LABEL_NODE, PropertyRef::TEXT),
            staged_editor: property(staged, EDITOR, PropertyRef::VALUE),
            staged_held: staged
                .get_model(ModelId::new(MODEL))
                .map_or(0, |model| model.cached_item_count()),
        });
        if let Some(log) = &self.log {
            log.lock().unwrap().push(format!("{} check", self.name));
        }
        if self.panic.load(Ordering::SeqCst) {
            panic!("validator bug");
        }
        if self.refuse.load(Ordering::SeqCst) {
            return Err(StoreError::OperationError(format!(
                "refused by test validator {}",
                self.name
            )));
        }
        Ok(())
    }

    fn admitted(&self, base_revision: Revision) {
        self.admitted.lock().unwrap().push(base_revision);
        if let Some(log) = &self.log {
            log.lock().unwrap().push(format!("{} admitted", self.name));
        }
        if self.panic_on_admit.load(Ordering::SeqCst) {
            panic!("validator bug in admitted");
        }
    }
}

fn provider() -> ModelRangeProvider {
    Arc::new(|query: ModelRangeQuery| {
        Box::pin(async move {
            Ok::<_, ModelRangeError>(
                (0..query.count)
                    .map(|offset| {
                        let index = query.start_index + offset;
                        ModelItem::with_value(ItemId::new(index + 1), format!("row-{index}"))
                    })
                    .collect(),
            )
        })
    })
}

/// A surface with a text, an editor and a sparse table whose rows a provider materializes.
fn seed(session: &Session) {
    session
        .transaction(|ui| {
            Surface::builder(SURFACE).label("validators").create(ui)?;
            ui.create_node(
                LABEL_NODE,
                TypeRef::TEXT,
                Some(NodeId::new(SURFACE)),
                None,
                [(PropertyRef::TEXT, Value::from("start"))],
            )?;
            TextInput::builder(EDITOR)
                .parent(SURFACE)
                .value("")
                .create(ui)?;
            ui.apply_op(&Operation::create_model(
                ModelId::new(MODEL),
                TypeRef::TABLE,
                100,
            ))?;
            Table::builder(NodeId::new(TABLE))
                .parent(NodeId::new(SURFACE))
                .model_ref(ModelId::new(MODEL))
                .columns(["Row"])
                .create(ui)?;
            Ok(())
        })
        .expect("seed");
    session.register_model_range_provider(ModelId::new(MODEL), provider());
}

/// Everything a refused commit must leave untouched, in a comparable form.
#[derive(Debug, PartialEq)]
struct Observed {
    revision: u64,
    journal: Vec<WireTransaction>,
    store: String,
}

fn dump(store: &SemanticStore) -> String {
    let mut nodes: Vec<String> = store
        .iter_nodes()
        .map(|node| {
            let mut props: Vec<String> = node
                .properties
                .iter()
                .map(|(p, v)| format!("{p}={v:?}"))
                .collect();
            props.sort();
            format!(
                "{} {} {:?} {:?} {props:?}",
                node.id, node.node_type, node.parent_id, node.ordered_children
            )
        })
        .collect();
    nodes.sort();
    let mut models: Vec<u64> = store.model_ids().map(ModelId::get).collect();
    models.sort();
    let models: Vec<String> = models
        .into_iter()
        .map(|id| {
            let model = store.get_model(ModelId::new(id)).unwrap();
            let mut items: Vec<String> = model
                .iter_cached_items()
                .map(|(index, item)| format!("{index}:{item:?}"))
                .collect();
            items.sort();
            format!("{id} {} {} {items:?}", model.model_type, model.item_count())
        })
        .collect();
    format!("rev {} nodes {nodes:?} models {models:?}", store.revision())
}

fn observe(session: &Session) -> Observed {
    Observed {
        revision: session.current_revision(),
        journal: session.collect_replayed_transactions(0).unwrap(),
        store: session.with_store(dump),
    }
}

fn delivered(receiver: &mut OutboundReceiver) -> usize {
    let mut count = 0;
    while receiver
        .try_recv_class(LogicalChannelClass::Ui)
        .expect("subscriber is live")
        .is_some()
    {
        count += 1;
    }
    count
}

/// The five commit paths, each committing one change on a seeded session.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Path {
    Transaction,
    TransactionWithResult,
    CommitTransaction,
    ModelRange,
    TextEdit,
}

const PATHS: [Path; 5] = [
    Path::Transaction,
    Path::TransactionWithResult,
    Path::CommitTransaction,
    Path::ModelRange,
    Path::TextEdit,
];

/// Drives one commit on `path` (`attempt` numbers the text-edit events and picks a fresh model
/// window, starting at 1); `Err`
/// carries the refusal as the path reports it.
async fn drive(session: &Session, path: Path, attempt: u64) -> Result<(), String> {
    let set_label = |ui: &mut srui_sdk::UiTransaction| {
        ui.set(NodeId::new(LABEL_NODE), PropertyRef::TEXT, "changed")
            .map(|_| ())
    };
    match path {
        Path::Transaction => session.transaction(set_label).map_err(expect_store),
        Path::TransactionWithResult => session
            .transaction_with_result(|ui, _| set_label(ui))
            .map(|_| ())
            .map_err(expect_store),
        Path::CommitTransaction => {
            let base = Revision::new(session.current_revision());
            let tx = Transaction::new(
                base,
                [Operation::set_property(
                    NodeId::new(LABEL_NODE),
                    PropertyRef::TEXT,
                    Value::from("changed"),
                )],
            );
            let wire: WireTransaction = (&tx).into();
            session
                .commit_transaction(wire)
                .map(|_| ())
                .map_err(expect_store)
        }
        Path::ModelRange => {
            match session
                .push_visible_model_range(NodeId::new(TABLE), ModelId::new(MODEL), 10 * attempt, 5)
                .await
            {
                Ok(ModelRangeFulfillment::Committed { .. }) => Ok(()),
                Ok(other) => panic!("model range did not commit: {other:?}"),
                Err(ModelRangeError::Session(reason)) => Err(reason),
                Err(other) => panic!("unexpected model range error {other:?}"),
            }
        }
        Path::TextEdit => {
            // A fresh event per attempt: a settled event id is answered from the dedupe cache.
            let event = DomainEvent::text_edit(
                attempt,
                format!("edit-{attempt}"),
                0u64,
                EDITOR,
                "typed",
                EditSeq::new(attempt).unwrap(),
            )
            .with_client_instance_id(CLIENT.to_vec())
            .to_wire();
            match session.process_event(&event).expect("processable") {
                EventOutcome::Processed { .. } => Ok(()),
                EventOutcome::Rejected {
                    error: EventValidationError::PolicyRejected(reason),
                    ..
                } => Err(reason),
                other => panic!("unexpected text edit outcome {other:?}"),
            }
        }
    }
}

/// The refusal is the validator's typed `StoreError`, unchanged.
fn expect_store(error: SessionError) -> String {
    match error {
        SessionError::Store(StoreError::OperationError(reason)) => reason,
        other => panic!("expected the validator's StoreError, got {other:?}"),
    }
}

fn session_with(validator: Option<Arc<Recorder>>, name: &str) -> Session {
    let mut config = SessionConfig::default();
    if let Some(validator) = validator {
        config.commit_validators.push(validator);
    }
    let session = Session::with_config(name, config);
    seed(&session);
    session
}

#[tokio::test]
async fn a_refusing_validator_leaves_every_commit_path_untouched() {
    for path in PATHS {
        let validator = Arc::new(Recorder::default());
        let session = session_with(Some(validator.clone()), "refusing");
        validator.reset();
        validator.refuse.store(true, Ordering::SeqCst);
        let before = observe(&session);
        let mut subscriber = session.subscribe_transactions(CLIENT.to_vec()).unwrap();

        let refusal = drive(&session, path, 1).await.expect_err("refused");

        assert!(
            refusal.contains("refused by test validator"),
            "{path:?}: {refusal}"
        );
        assert_eq!(observe(&session), before, "{path:?}: nothing changed");
        assert!(
            session
                .collect_replayed_transactions(before.revision)
                .unwrap()
                .is_empty(),
            "{path:?}: no replayable entry"
        );
        assert_eq!(delivered(&mut subscriber), 0, "{path:?}: nothing broadcast");
        let seen = validator.seen();
        assert_eq!(seen.len(), 1, "{path:?}: judged once");
        assert_eq!(seen[0].before_revision, before.revision, "{path:?}");
        assert!(validator.admitted().is_empty(), "{path:?}: never admitted");

        // The session is not wedged: once the validator accepts, the same commit lands.
        validator.refuse.store(false, Ordering::SeqCst);
        drive(&session, path, 2).await.expect("accepted");
        assert_eq!(session.current_revision(), before.revision + 1, "{path:?}");
        assert_eq!(delivered(&mut subscriber), 1, "{path:?}");
    }
}

#[tokio::test]
async fn an_accepting_validator_commits_exactly_what_a_session_without_one_commits() {
    for path in PATHS {
        let validator = Arc::new(Recorder::default());
        let checked = session_with(Some(validator.clone()), "checked");
        let plain = session_with(None, "checked");
        validator.reset();
        let base = checked.current_revision();
        let mut subscriber = checked.subscribe_transactions(CLIENT.to_vec()).unwrap();
        let mut plain_subscriber = plain.subscribe_transactions(CLIENT.to_vec()).unwrap();

        drive(&checked, path, 1).await.expect("accepted");
        drive(&plain, path, 1).await.expect("no validator");

        assert_eq!(observe(&checked), observe(&plain), "{path:?}: same commit");
        assert_eq!(delivered(&mut subscriber), 1, "{path:?}");
        assert_eq!(delivered(&mut plain_subscriber), 1, "{path:?}");
        let journaled = checked.collect_replayed_transactions(base).unwrap();
        assert_eq!(journaled.len(), 1, "{path:?}");
        let journaled = Transaction::try_from(journaled[0].clone()).unwrap();

        let seen = validator.seen();
        assert_eq!(seen.len(), 1, "{path:?}");
        let seen = &seen[0];
        assert_eq!(seen.before_revision, base, "{path:?}: the committed store");
        assert_eq!(
            seen.ops, journaled.operations,
            "{path:?}: exactly the journaled operations"
        );
        match path {
            Path::ModelRange => assert_eq!(seen.staged_held, 5, "{path:?}: staged rows"),
            Path::TextEdit => {
                assert_eq!(seen.staged_editor, Some(Value::from("typed")), "{path:?}")
            }
            _ => assert_eq!(seen.staged_label, Some(Value::from("changed")), "{path:?}"),
        }
        assert_eq!(
            validator.admitted(),
            vec![Revision::new(base)],
            "{path:?}: told once, with the base revision"
        );
    }
}

#[tokio::test]
async fn a_panicking_validator_refuses_without_wedging_the_session() {
    for path in PATHS {
        let validator = Arc::new(Recorder::default());
        let session = session_with(Some(validator.clone()), "panicking");
        validator.panic.store(true, Ordering::SeqCst);
        let before = observe(&session);
        let refusal = drive(&session, path, 1).await.expect_err("refused");
        assert!(refusal.contains("panicked"), "{path:?}: {refusal}");
        assert_eq!(observe(&session), before, "{path:?}");
        validator.panic.store(false, Ordering::SeqCst);
        drive(&session, path, 2)
            .await
            .expect("the session lock is not poisoned");
    }
}

/// VER1-F1: a panic in `admitted` comes after the commit is journaled, so the commit stands and is
/// still broadcast; the session lock is never poisoned. The validator's state may be stale, so it
/// refuses every later commit (fail-closed) while the session stays readable.
#[tokio::test]
async fn a_panic_in_admitted_keeps_the_commit_and_never_wedges_the_session() {
    for path in PATHS {
        let validator = Arc::new(Recorder::default());
        let session = session_with(Some(validator.clone()), "admit-panic");
        validator.panic_on_admit.store(true, Ordering::SeqCst);
        let base = session.current_revision();
        let mut subscriber = session.subscribe_transactions(CLIENT.to_vec()).unwrap();

        drive(&session, path, 1)
            .await
            .expect("the commit stands: it was journaled before admitted ran");
        assert_eq!(session.current_revision(), base + 1, "{path:?}");
        assert_eq!(delivered(&mut subscriber), 1, "{path:?}: still broadcast");
        assert_eq!(
            session.collect_replayed_transactions(base).unwrap().len(),
            1,
            "{path:?}: journaled, and the lock is not poisoned"
        );

        // Fail-closed from now on, without panicking or poisoning anything.
        validator.panic_on_admit.store(false, Ordering::SeqCst);
        let before = observe(&session);
        let refusal = drive(&session, path, 2).await.expect_err("refused");
        assert!(
            refusal.contains("panicked while admitting an earlier commit"),
            "{path:?}: {refusal}"
        );
        assert_eq!(observe(&session), before, "{path:?}: nothing changed");
        assert_eq!(delivered(&mut subscriber), 0, "{path:?}");
    }
}

#[tokio::test]
async fn validators_run_in_order_and_a_later_refusal_admits_nothing() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let first = Arc::new(Recorder::named("first", log.clone()));
    let second = Arc::new(Recorder::named("second", log.clone()));
    let session = Session::with_config(
        "ordered",
        SessionConfig {
            commit_validators: vec![first.clone()],
            ..SessionConfig::default()
        },
    );
    session.add_commit_validator(second.clone());
    seed(&session);
    log.lock().unwrap().clear();

    second.refuse.store(true, Ordering::SeqCst);
    let refusal = drive(&session, Path::Transaction, 1).await.unwrap_err();
    assert!(refusal.contains("validator second"), "{refusal}");
    assert_eq!(*log.lock().unwrap(), ["first check", "second check"]);
    log.lock().unwrap().clear();

    second.refuse.store(false, Ordering::SeqCst);
    first.refuse.store(true, Ordering::SeqCst);
    let refusal = drive(&session, Path::Transaction, 1).await.unwrap_err();
    assert!(refusal.contains("validator first"), "{refusal}");
    assert_eq!(
        *log.lock().unwrap(),
        ["first check"],
        "the first refusal wins"
    );
    log.lock().unwrap().clear();

    first.refuse.store(false, Ordering::SeqCst);
    drive(&session, Path::Transaction, 1).await.unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "first check",
            "second check",
            "first admitted",
            "second admitted"
        ]
    );
}

/// PX-072 V4-F4: `UiTransaction` records an operation before applying it, so a failure the closure
/// swallows used to commit the failed operation, which every client then refuses (§12.1).
#[test]
fn a_swallowed_failed_operation_never_commits() {
    let session = session_with(None, "swallowed");
    let before = observe(&session);
    let mut subscriber = session.subscribe_transactions(CLIENT.to_vec()).unwrap();
    let result = session.transaction(|ui| {
        let missing = ui.set(NodeId::new(999), PropertyRef::TEXT, "lost");
        assert!(missing.is_err(), "node 999 does not exist");
        ui.set(NodeId::new(LABEL_NODE), PropertyRef::TEXT, "changed")?;
        Ok(())
    });
    match result {
        Err(SessionError::Store(StoreError::NodeNotFound(id))) => assert_eq!(id, NodeId::new(999)),
        other => panic!("expected the swallowed NodeNotFound, got {other:?}"),
    }
    assert_eq!(observe(&session), before);
    assert_eq!(delivered(&mut subscriber), 0);
}
