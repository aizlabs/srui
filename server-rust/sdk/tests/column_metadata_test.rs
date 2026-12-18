//! SDK builders and setters for per-column units and sensitivity of `Table` and `Tree`
//! (PX-094-G01; §4 inv. 13, §8, §12.1).
//!
//! Also pins the SDK half of the SDK → wire → Swift replica round trip: the framed transaction
//! the SDK builds must equal `protocol/conformance-vectors/column_metadata_round_trip.json`
//! byte for byte, and the Swift `ColumnMetadataStoreTests` decode that same hex into a replica
//! whose units and sensitivities equal the JSON's.

use srui_protocol::framing::encode_framed;
use srui_protocol::{srui_message, SruiMessage};
use srui_sdk::*;
use srui_semantic_tree::{
    decode_transaction, ColumnMetadata, ColumnUnit, NodeId, Operation, PropertyRef, Revision,
    SemanticStore, Transaction, TypeRef, Value,
};
use std::path::Path;

const SURFACE: NodeId = NodeId::new(1);
const TABLE: NodeId = NodeId::new(2);
const TREE: NodeId = NodeId::new(3);

fn round_trip_fixture() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/conformance-vectors/column_metadata_round_trip.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

/// The round-trip collection: a five-column Table declaring both lists and a two-column Tree
/// declaring units only, built with the SDK builders.
fn build_round_trip(ui: &mut impl StoreMut) -> Result<(), StoreError> {
    Surface::builder(SURFACE).label("Processes").create(ui)?;
    Table::builder(TABLE)
        .parent(SURFACE)
        .columns(["Command", "PID", "CPU", "Memory", "Arguments"])
        .column_units([
            ColumnUnit::None,
            ColumnUnit::None,
            ColumnUnit::Percent,
            ColumnUnit::Bytes,
            ColumnUnit::None,
        ])
        .column_sensitivities([
            ColumnSensitivity::Public,
            ColumnSensitivity::Public,
            ColumnSensitivity::Public,
            ColumnSensitivity::Public,
            ColumnSensitivity::Sensitive,
        ])
        .create(ui)?;
    Tree::builder(TREE)
        .parent(SURFACE)
        .columns(["Name", "Uptime"])
        .column_units([ColumnUnit::None, ColumnUnit::Seconds])
        .create(ui)?;
    Ok(())
}

fn framed_hex(operations: Vec<Operation>) -> String {
    let txn = Transaction::new(Revision::INITIAL, operations);
    let message = SruiMessage {
        msg: Some(srui_message::Msg::Transaction(txn.to_wire())),
    };
    encode_framed(&message)
        .expect("framed")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn builders_write_typed_lists_parallel_to_columns() {
    let session = Session::new("columns-builders");
    session
        .transaction(build_round_trip)
        .expect("declared collections");
    session.with_store(|store| {
        let table = Table::from_store(store, TABLE).unwrap();
        let metadata = table.column_metadata(store);
        assert_eq!(metadata.len(), 5);
        assert_eq!(
            metadata[4],
            ColumnMetadata {
                unit: Some(ColumnUnit::None),
                sensitivity: Some(ColumnSensitivity::Sensitive)
            }
        );
        assert_eq!(metadata[2].unit, Some(ColumnUnit::Percent));
        let node = store.get_node(TABLE).unwrap();
        assert_eq!(
            node.get_property(COLUMN_UNITS),
            Some(&Value::List(
                ["none", "none", "percent", "bytes", "none"]
                    .into_iter()
                    .map(Value::from)
                    .collect()
            ))
        );
        let tree = Tree::from_store(store, TREE).unwrap();
        let metadata = tree.column_metadata(store);
        assert_eq!(metadata[1].unit, Some(ColumnUnit::Seconds));
        assert!(
            metadata.iter().all(|m| m.sensitivity.is_none()),
            "undeclared, never public"
        );
    });
}

#[test]
fn setters_and_clears_go_through_the_store_rules() {
    let session = Session::new("columns-setters");
    session.transaction(build_round_trip).expect("declared");
    let table = session.with_store(|s| Table::from_store(s, TABLE).unwrap());

    // Changing the columns and both lists in one transaction is accepted.
    session
        .transaction(|ui| {
            table.set_columns(ui, ["Command", "PID"])?;
            table.set_column_units(ui, [ColumnUnit::None, ColumnUnit::Count])?;
            table.set_column_sensitivities(
                ui,
                [ColumnSensitivity::Sensitive, ColumnSensitivity::Public],
            )?;
            Ok(())
        })
        .expect("matched at commit");

    // Changing `columns` alone to another length is refused at commit, and nothing commits.
    let revision = session.current_revision();
    let err = session
        .transaction(|ui| {
            table.set_label(ui, "Renamed")?;
            table.set_columns(ui, ["Command", "PID", "CPU"])?;
            Ok(())
        })
        .expect_err("columns alone");
    match err {
        SdkError::Store(e) => assert_eq!(e.conformance_code(), "column_metadata_length_mismatch"),
        other => panic!("expected a store error, got {other:?}"),
    }
    assert_eq!(session.current_revision(), revision);
    session.with_store(|s| assert_eq!(table.label(s), None));

    // F1: a reorder keeps the length but must restate both lists in the same transaction.
    let err = session
        .transaction(|ui| {
            table.set_columns(ui, ["PID", "Command"])?;
            Ok(())
        })
        .expect_err("reorder alone");
    match err {
        SdkError::Store(e) => assert_eq!(e.conformance_code(), "column_metadata_not_restated"),
        other => panic!("expected a store error, got {other:?}"),
    }
    assert_eq!(session.current_revision(), revision);
    // Restating one list in a later call is not enough: the touches of the whole transaction
    // count, and `column_sensitivities` is still kept.
    let err = session
        .transaction(|ui| {
            table.set_columns(ui, ["PID", "Command"])?;
            table.set_column_units(ui, [ColumnUnit::Count, ColumnUnit::None])?;
            Ok(())
        })
        .expect_err("one list restated");
    match err {
        SdkError::Store(e) => assert_eq!(
            e.to_string(),
            "columns on node NodeId(2) changed but column_sensitivities was not set or cleared in the same commit"
        ),
        other => panic!("expected a store error, got {other:?}"),
    }
    session
        .transaction(|ui| {
            table.set_columns(ui, ["PID", "Command"])?;
            table.set_column_units(ui, [ColumnUnit::Count, ColumnUnit::None])?;
            table.set_column_sensitivities(
                ui,
                [ColumnSensitivity::Public, ColumnSensitivity::Sensitive],
            )?;
            Ok(())
        })
        .expect("reorder restating both lists");
    session.with_store(|s| {
        assert_eq!(
            table.column_metadata(s)[1],
            ColumnMetadata {
                unit: Some(ColumnUnit::None),
                sensitivity: Some(ColumnSensitivity::Sensitive)
            },
            "the sensitive column moved with its heading"
        );
    });

    // Clearing both makes every column undeclared; columns may then change alone.
    session
        .transaction(|ui| {
            table.clear_column_units(ui)?;
            table.clear_column_sensitivities(ui)?;
            table.set_columns(ui, ["Command", "PID", "CPU"])?;
            Ok(())
        })
        .expect("nothing to compare");
    session.with_store(|s| {
        assert_eq!(
            table.column_metadata(s),
            vec![
                ColumnMetadata {
                    unit: None,
                    sensitivity: None
                };
                3
            ]
        );
    });

    // Operation builders produce the same SET/CLEAR operations.
    assert_eq!(
        table.op_set_column_units([ColumnUnit::Hertz]),
        Operation::set_property(
            TABLE,
            PropertyRef::COLUMN_UNITS,
            Value::List(vec![Value::from("hertz")])
        )
    );
    assert_eq!(
        table.op_clear_column_sensitivities(),
        Operation::clear_property(TABLE, PropertyRef::COLUMN_SENSITIVITIES)
    );
}

#[test]
fn the_store_refuses_the_lists_on_other_widgets() {
    let mut store = SemanticStore::new();
    Surface::builder(SURFACE).create(&mut store).unwrap();
    let list = List::builder(NodeId::new(9))
        .parent(SURFACE)
        .create(&mut store)
        .unwrap();
    let err = store
        .set_property(
            list.id(),
            COLUMN_SENSITIVITIES,
            Value::List(vec![Value::EnumToken(ColumnSensitivity::Public.into())]),
        )
        .unwrap_err();
    assert_eq!(err.conformance_code(), "column_metadata_not_admitted");
    assert_eq!(list.node_type(), TypeRef::LIST);
}

/// SDK → wire: the SDK-built transaction is the fixture's bytes, and decodes back to the same
/// operations (the Swift half decodes the same bytes into its replica).
#[test]
fn the_sdk_transaction_matches_the_round_trip_fixture() {
    let mut ui = UiTransaction::new(SemanticStore::new(), 1_000);
    build_round_trip(&mut ui).expect("build");
    let (staged, operations) = ui.into_staged_and_ops();
    let hex = framed_hex(operations.clone());
    let fixture = round_trip_fixture();
    assert_eq!(hex, fixture["transaction_hex"].as_str().unwrap());

    let txn = Transaction::new(Revision::INITIAL, operations);
    let decoded = decode_transaction(&txn.to_wire_bytes()).expect("decode");
    assert_eq!(decoded.operations, txn.operations);
    let mut replica = SemanticStore::new();
    replica.apply_transaction_record(&decoded).expect("apply");

    for collection in fixture["collections"].as_array().unwrap() {
        let id = NodeId::new(collection["node_id"].as_u64().unwrap());
        let expected: Vec<(Option<&str>, Option<&str>)> = collection["column_metadata"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (c["unit"].as_str(), c["sensitivity"].as_str()))
            .collect();
        for store in [&staged, &replica] {
            let actual: Vec<(Option<&str>, Option<&str>)> =
                srui_semantic_tree::column_metadata(store.get_node(id).unwrap())
                    .into_iter()
                    .map(|m| {
                        (
                            m.unit.map(ColumnUnit::token),
                            m.sensitivity.map(|s| match s {
                                ColumnSensitivity::Public => "public",
                                ColumnSensitivity::Sensitive => "sensitive",
                            }),
                        )
                    })
                    .collect();
            assert_eq!(actual, expected, "node {id}");
        }
    }
}
