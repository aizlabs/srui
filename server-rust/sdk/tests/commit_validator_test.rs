//! The commit-validator hook on the SDK's local `Session` (PX-072-G01; D1 §12.1, §29).
//!
//! `Session::transaction` and `Session::transaction_custom` run every registered validator after
//! the settlement and before the store advances: a refusal leaves the revision and the store
//! untouched and returns the validator's `StoreError`; an accepting validator commits exactly what a
//! session without one commits and is told, after the store advanced, that the commit was
//! admitted. A transaction that ran a `MetricsProfile` writer cannot commit on a session that does
//! not run that profile as a validator, and a recorded operation that failed to apply never
//! commits (PX-072 V4-F4).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use srui_sdk::metrics::{AxisSpec, GraphIds, GraphSpec, MetricsNamespace, MetricsProfile, Unit};
use srui_sdk::{CommitValidator, NodeId, SdkError, Session, Surface};
use srui_semantic_tree::{
    Operation, PropertyRef, Revision, SemanticStore, StoreError, TypeRef, Value,
};

const LABEL_NODE: u64 = 2;

/// One `check` call: the before revision, the operations, and the staged label.
type Seen = (u64, Vec<Operation>, Option<Value>);

#[derive(Debug, Default)]
struct Recorder {
    refuse: AtomicBool,
    panic_on_admit: AtomicBool,
    seen: Mutex<Vec<Seen>>,
    admitted: Mutex<Vec<Revision>>,
}

impl CommitValidator for Recorder {
    fn check(
        &self,
        before: &SemanticStore,
        ops: &[Operation],
        staged: &SemanticStore,
    ) -> Result<(), StoreError> {
        let label = staged
            .get_node(NodeId::new(LABEL_NODE))
            .and_then(|node| node.get_property(PropertyRef::TEXT).cloned());
        self.seen
            .lock()
            .unwrap()
            .push((before.revision().get(), ops.to_vec(), label));
        if self.refuse.load(Ordering::SeqCst) {
            return Err(StoreError::OperationError(
                "refused by test validator".into(),
            ));
        }
        Ok(())
    }

    fn admitted(&self, base_revision: Revision) {
        self.admitted.lock().unwrap().push(base_revision);
        if self.panic_on_admit.load(Ordering::SeqCst) {
            panic!("validator bug in admitted");
        }
    }
}

fn seeded(validator: Option<Arc<Recorder>>) -> Session {
    let session = Session::new("sdk-validators");
    if let Some(validator) = validator {
        session.add_commit_validator(validator);
    }
    session
        .transaction(|ui| {
            Surface::builder(1).label("validators").create(ui)?;
            ui.create_node(
                LABEL_NODE,
                TypeRef::TEXT,
                Some(NodeId::new(1)),
                None,
                [(PropertyRef::TEXT, Value::from("start"))],
            )
        })
        .expect("seed");
    session
}

fn dump(session: &Session) -> (Revision, Vec<String>) {
    session.with_store(|store| {
        let mut nodes: Vec<String> = store.iter_nodes().map(|node| format!("{node:?}")).collect();
        nodes.sort();
        (store.revision(), nodes)
    })
}

/// Commits one label change through `transaction` (`custom` false) or `transaction_custom`.
fn commit(session: &Session, custom: bool) -> Result<(), SdkError> {
    if custom {
        session.transaction_custom(|ui| {
            ui.set(NodeId::new(LABEL_NODE), PropertyRef::TEXT, "changed")
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    } else {
        session.transaction(|ui| {
            ui.set(NodeId::new(LABEL_NODE), PropertyRef::TEXT, "changed")
                .map(|_| ())
        })
    }
}

#[test]
fn a_refusing_validator_leaves_both_sdk_commit_paths_untouched() {
    for custom in [false, true] {
        let validator = Arc::new(Recorder::default());
        let session = seeded(Some(validator.clone()));
        validator.refuse.store(true, Ordering::SeqCst);
        let before = dump(&session);
        match commit(&session, custom) {
            Err(SdkError::Store(StoreError::OperationError(reason))) => {
                assert!(reason.contains("refused by test validator"), "{reason}")
            }
            other => panic!("custom={custom}: expected the validator's refusal, got {other:?}"),
        }
        assert_eq!(dump(&session), before, "custom={custom}");
        assert_eq!(
            validator.admitted.lock().unwrap().as_slice(),
            [Revision::new(0)],
            "custom={custom}: only the seed was admitted"
        );
        validator.refuse.store(false, Ordering::SeqCst);
        commit(&session, custom).expect("accepted once the validator accepts");
        assert_eq!(session.current_revision(), Revision::new(2));
    }
}

#[test]
fn an_accepting_validator_commits_what_a_session_without_one_commits() {
    for custom in [false, true] {
        let validator = Arc::new(Recorder::default());
        let checked = seeded(Some(validator.clone()));
        let plain = seeded(None);
        commit(&checked, custom).unwrap();
        commit(&plain, custom).unwrap();
        assert_eq!(dump(&checked), dump(&plain), "custom={custom}");
        let seen = validator.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2, "seed and change");
        let (before, ops, label) = &seen[1];
        assert_eq!(*before, 1, "the committed store before the change");
        assert_eq!(
            ops,
            &[Operation::set_property(
                NodeId::new(LABEL_NODE),
                PropertyRef::TEXT,
                Value::from("changed")
            )]
        );
        assert_eq!(label, &Some(Value::from("changed")), "the staged store");
        assert_eq!(
            validator.admitted.lock().unwrap().as_slice(),
            [Revision::new(0), Revision::new(1)]
        );
    }
}

/// VER1-F1 on the SDK session: a panic in `admitted` keeps the commit, never poisons the lock, and
/// leaves that validator refusing every later commit.
#[test]
fn a_panic_in_admitted_keeps_the_commit_and_never_wedges_the_session() {
    for custom in [false, true] {
        let validator = Arc::new(Recorder::default());
        let session = seeded(Some(validator.clone()));
        validator.panic_on_admit.store(true, Ordering::SeqCst);
        commit(&session, custom).expect("the commit stands");
        let after = dump(&session);
        assert_eq!(after.0, Revision::new(2), "custom={custom}");
        validator.panic_on_admit.store(false, Ordering::SeqCst);
        match commit(&session, custom) {
            Err(SdkError::Store(StoreError::OperationError(reason))) => assert!(
                reason.contains("panicked while admitting an earlier commit"),
                "custom={custom}: {reason}"
            ),
            other => panic!("custom={custom}: expected fail-closed, got {other:?}"),
        }
        assert_eq!(
            dump(&session),
            after,
            "custom={custom}: readable and unchanged"
        );
    }
}

/// PX-072 V4-F4 on the SDK session: the failed operation stays recorded, so it must not commit.
#[test]
fn a_swallowed_failed_operation_never_commits() {
    for custom in [false, true] {
        let session = seeded(None);
        let before = dump(&session);
        let result = if custom {
            session.transaction_custom(|ui| {
                let _ = ui.set(NodeId::new(999), PropertyRef::TEXT, "lost");
                ui.set(NodeId::new(LABEL_NODE), PropertyRef::TEXT, "changed")
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            })
        } else {
            session.transaction(|ui| {
                let _ = ui.set(NodeId::new(999), PropertyRef::TEXT, "lost");
                ui.set(NodeId::new(LABEL_NODE), PropertyRef::TEXT, "changed")
                    .map(|_| ())
            })
        };
        assert!(
            matches!(result, Err(SdkError::Store(StoreError::NodeNotFound(id))) if id == NodeId::new(999)),
            "custom={custom}: {result:?}"
        );
        assert_eq!(dump(&session), before, "custom={custom}");
    }
}

fn graph_spec() -> GraphSpec {
    GraphSpec {
        parent: NodeId::new(1),
        child_index: None,
        ids: GraphIds::sequential(NodeId::new(10), NodeId::new(11), 100),
        label: "CPU history".to_string(),
        value_description: "CPU busy: warming up".to_string(),
        fallback_label: "CPU history samples".to_string(),
        epoch_unix_ms: 1_800_000_000_000,
        window_ms: 60_000,
        primary_axis: AxisSpec::share(Unit::Percent, 100.0),
        secondary_axis: None,
        utc_offset_seconds: 0,
    }
}

/// A `MetricsProfile` the session does not validate with would leave its rules unenforced on the
/// other commit paths and its ledger never advancing, so a transaction that used it is refused.
#[test]
fn a_metrics_writer_needs_its_profile_registered_as_a_validator() {
    for custom in [false, true] {
        let session = seeded(None);
        let profile = Arc::new(MetricsProfile::new(MetricsNamespace::new(2)));
        let create = |ui: &mut srui_sdk::UiTransaction| {
            profile
                .transaction(ui, |m| m.create_graph(graph_spec()))
                .map(|_| ())
        };
        let before = dump(&session);
        let result = if custom {
            session.transaction_custom(|ui| create(ui).map_err(|error| error.to_string()))
        } else {
            session.transaction(create)
        };
        match result {
            Err(SdkError::Store(StoreError::OperationError(reason))) => assert!(
                reason.contains("requires commit validator"),
                "custom={custom}: {reason}"
            ),
            other => panic!("custom={custom}: expected a refusal, got {other:?}"),
        }
        assert_eq!(dump(&session), before, "custom={custom}");
        assert_eq!(profile.ledger().graphs_created, 0);

        session.add_commit_validator(profile.clone());
        let result = if custom {
            session.transaction_custom(|ui| create(ui).map_err(|error| error.to_string()))
        } else {
            session.transaction(create)
        };
        result.expect("registered: the graph commits");
        assert_eq!(
            profile.ledger().graphs_created,
            1,
            "admitted: the ledger advanced"
        );
        assert_eq!(
            profile.staging_clones(),
            1,
            "one staging copy for that commit"
        );
    }
}
