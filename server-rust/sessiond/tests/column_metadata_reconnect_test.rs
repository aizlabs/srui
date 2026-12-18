//! Per-column units and sensitivity across reconnect (PX-094-G01; §8, §12.1, §18, §32.8).
//!
//! `column_units` and `column_sensitivities` survive a same-session snapshot resync and a journal
//! replay exactly, and a commit that would leave them a different length from `columns` is never
//! committed, journaled or replayed, on the SDK path or the wire path.

use srui_protocol::{ClientResume, Transaction as WireTransaction};
use srui_sdk::*;
use srui_semantic_tree::{
    column_metadata, ColumnUnit, NodeId, Operation, ResyncSnapshot, Revision, SemanticStore,
    StoreLimits, Transaction, TxnError,
};
use srui_sessiond::{ResumeOutcome, Session, SessionConfig, SessionError};

const SURFACE: NodeId = NodeId::new(1);
const TABLE: NodeId = NodeId::new(2);
const TREE: NodeId = NodeId::new(3);

fn resume(session_id: &str, last_applied_revision: u64) -> ClientResume {
    ClientResume {
        core_version: "0.5.0".to_string(),
        profiles: vec!["org.srui.standard-widgets/1".to_string()],
        session_id: session_id.to_string(),
        client_instance_id: vec![7],
        last_applied_revision,
        last_acked_event_seq: 0,
        terminal_stream_offsets: Default::default(),
        limits: None,
        known_resource_hashes: vec![],
        pending_text_edits: vec![],
    }
}

/// Revision 1: a Surface. Revision 2: a declared Table and a Tree with units only.
/// Revisions 3–5 change, clear and re-declare the metadata.
fn seed(session: &Session) {
    session
        .transaction(|ui| {
            Surface::builder(SURFACE).label("Processes").create(ui)?;
            Ok(())
        })
        .unwrap();
    session
        .transaction(|ui| {
            Table::builder(TABLE)
                .parent(SURFACE)
                .columns(["Command", "PID", "Arguments"])
                .column_units([ColumnUnit::None, ColumnUnit::None, ColumnUnit::None])
                .column_sensitivities([
                    ColumnSensitivity::Public,
                    ColumnSensitivity::Public,
                    ColumnSensitivity::Sensitive,
                ])
                .create(ui)?;
            Tree::builder(TREE)
                .parent(SURFACE)
                .columns(["Name", "Size"])
                .column_units([ColumnUnit::None, ColumnUnit::Bytes])
                .create(ui)?;
            Ok(())
        })
        .unwrap();
    let table = Table::new(TABLE);
    session
        .transaction(|ui| {
            table.set_columns(ui, ["Command", "PID", "CPU", "Arguments"])?;
            table.set_column_units(
                ui,
                [
                    ColumnUnit::None,
                    ColumnUnit::None,
                    ColumnUnit::Percent,
                    ColumnUnit::None,
                ],
            )?;
            table.set_column_sensitivities(
                ui,
                [
                    ColumnSensitivity::Public,
                    ColumnSensitivity::Public,
                    ColumnSensitivity::Public,
                    ColumnSensitivity::Sensitive,
                ],
            )?;
            Ok(())
        })
        .unwrap();
    let tree = Tree::new(TREE);
    session
        .transaction(|ui| {
            tree.clear_column_units(ui)?;
            Ok(())
        })
        .unwrap();
    session
        .transaction(|ui| {
            tree.set_column_sensitivities(
                ui,
                [ColumnSensitivity::Sensitive, ColumnSensitivity::Public],
            )?;
            Ok(())
        })
        .unwrap();
    assert_eq!(session.current_revision(), 5);
}

fn assert_same_collections(authority: &SemanticStore, replica: &SemanticStore) {
    assert_eq!(authority.revision(), replica.revision());
    for id in [TABLE, TREE] {
        let a = authority.get_node(id).unwrap();
        let r = replica.get_node(id).unwrap();
        assert_eq!(a.properties, r.properties, "node {id}");
        assert_eq!(column_metadata(a), column_metadata(r), "node {id}");
    }
    let table = column_metadata(replica.get_node(TABLE).unwrap());
    assert_eq!(table.len(), 4);
    assert_eq!(table[2].unit, Some(ColumnUnit::Percent));
    assert_eq!(table[3].sensitivity, Some(ColumnSensitivity::Sensitive));
    let tree = column_metadata(replica.get_node(TREE).unwrap());
    assert!(tree.iter().all(|c| c.unit.is_none()), "cleared: undeclared");
    assert_eq!(tree[0].sensitivity, Some(ColumnSensitivity::Sensitive));
}

#[test]
fn the_metadata_survives_a_snapshot_resync() {
    let session = Session::with_config(
        "columns-resync",
        SessionConfig {
            journal_capacity: 2,
            ..SessionConfig::default()
        },
    );
    seed(&session);
    // Revision 0 is outside the two-entry journal: same-session snapshot resync.
    let outcome = session
        .bootstrap_resume(&resume("columns-resync", 0))
        .expect("resume")
        .outcome;
    let ResumeOutcome::Resync {
        snapshot_transaction,
        ..
    } = outcome
    else {
        panic!("expected a snapshot resync");
    };
    let snapshot = ResyncSnapshot::try_from(snapshot_transaction).expect("snapshot");
    let mut replica =
        SemanticStore::with_limits_and_revision(StoreLimits::default(), Revision::INITIAL);
    replica.replace_from_snapshot(&snapshot).expect("apply");
    session.with_store(|store| assert_same_collections(store, &replica));
}

#[test]
fn the_metadata_survives_a_journal_replay() {
    let session = Session::new("columns-replay");
    seed(&session);
    // A replica that applied revision 1 resumes and replays revisions 2–5.
    let outcome = session
        .bootstrap_resume(&resume("columns-replay", 1))
        .expect("resume")
        .outcome;
    let ResumeOutcome::Replay { replayed, .. } = outcome else {
        panic!("expected a replay");
    };
    assert_eq!(replayed.len(), 4);
    let mut replica = SemanticStore::new();
    let first = session.collect_replayed_transactions(0).unwrap();
    replica
        .apply_delivered_transaction(first[0].clone())
        .expect("revision 1");
    for wire in replayed {
        replica.apply_delivered_transaction(wire).expect("replay");
    }
    session.with_store(|store| assert_same_collections(store, &replica));
}

#[test]
fn a_columns_change_alone_is_never_committed_journaled_or_replayed() {
    let session = Session::new("columns-refused");
    seed(&session);
    let table = Table::new(TABLE);

    // SDK path.
    let err = session
        .transaction(|ui| {
            table.set_columns(ui, ["Command"])?;
            Ok(())
        })
        .expect_err("refused");
    assert!(
        matches!(err, SessionError::Store(ref e) if e.conformance_code() == "column_metadata_length_mismatch"),
        "{err:?}"
    );

    // Wire path.
    let wire: WireTransaction = Transaction::new(
        Revision(5),
        [Operation::set_property(
            TABLE,
            srui_sdk::COLUMNS,
            srui_semantic_tree::Value::List(vec!["Command".into()]),
        )],
    )
    .to_wire();
    let err = session.commit_transaction(wire).expect_err("refused");
    assert!(
        matches!(
            err,
            SessionError::Transaction(TxnError::OpFailed { op_index: 0, ref source })
                if source.conformance_code() == "column_metadata_length_mismatch"
        ),
        "{err:?}"
    );

    // F1: a reorder of the same length that does not restate the lists, on both paths.
    let err = session
        .transaction(|ui| {
            table.set_columns(ui, ["PID", "Command", "CPU", "Arguments"])?;
            Ok(())
        })
        .expect_err("reorder alone");
    assert!(
        matches!(err, SessionError::Store(ref e) if e.conformance_code() == "column_metadata_not_restated"),
        "{err:?}"
    );
    let wire: WireTransaction = Transaction::new(
        Revision(5),
        [Operation::set_property(
            TABLE,
            srui_sdk::COLUMNS,
            srui_semantic_tree::Value::List(
                ["PID", "Command", "CPU", "Arguments"]
                    .into_iter()
                    .map(Into::into)
                    .collect(),
            ),
        )],
    )
    .to_wire();
    let err = session.commit_transaction(wire).expect_err("refused");
    assert!(
        matches!(
            err,
            SessionError::Transaction(TxnError::OpFailed { op_index: 0, ref source })
                if source.conformance_code() == "column_metadata_not_restated"
        ),
        "{err:?}"
    );

    assert_eq!(session.current_revision(), 5);
    assert_eq!(session.collect_replayed_transactions(0).unwrap().len(), 5);
    session.with_store(|store| {
        assert_eq!(column_metadata(store.get_node(TABLE).unwrap()).len(), 4);
    });
}
