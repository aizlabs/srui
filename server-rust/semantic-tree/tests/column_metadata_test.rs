//! Store and decode rules for per-column units and sensitivity of a `Table` or `Tree`
//! (PX-094-G01).
//!
//! Implements: §4 inv. 13 (a malformed `column_units`/`column_sensitivities` value, or either on
//! another node type, fails explicitly on every decode and apply path), §8 (lists parallel to
//! `columns`; a collection without them is undeclared, never public), §12.1 (a refused operation
//! discards its transaction; the length check runs after the last operation touching the node's
//! column lists) and §26 (bounded by `max_list_elements` like `columns`). Suites 2 and 9 of §32
//! run this file; the cross-language parity vectors are suite 1 vectors 104–112 and the malformed
//! vectors `malformed_column_*.bin`.

use srui_protocol::framing::decode_framed;
use srui_semantic_tree::*;
use std::path::Path;

const SURFACE: NodeId = NodeId::new(1);
const TABLE: NodeId = NodeId::new(2);

fn strings(items: &[&str]) -> Value {
    Value::List(items.iter().map(|s| Value::String((*s).into())).collect())
}

fn units(items: &[&str]) -> (PropertyRef, Value) {
    (PropertyRef::COLUMN_UNITS, strings(items))
}

fn sensitivities(items: &[StandardColumnSensitivity]) -> (PropertyRef, Value) {
    (
        PropertyRef::COLUMN_SENSITIVITIES,
        Value::List(
            items
                .iter()
                .map(|s| Value::EnumToken(EnumToken::from(*s)))
                .collect(),
        ),
    )
}

fn columns(items: &[&str]) -> (PropertyRef, Value) {
    (PropertyRef::COLUMNS, strings(items))
}

const PUBLIC: StandardColumnSensitivity = StandardColumnSensitivity::Public;
const SENSITIVE: StandardColumnSensitivity = StandardColumnSensitivity::Sensitive;

fn store_with(node_type: TypeRef, properties: Vec<(PropertyRef, Value)>) -> SemanticStore {
    let mut store = SemanticStore::new();
    store
        .create_node(SURFACE, TypeRef::SURFACE, None, None, [])
        .expect("surface");
    store
        .create_node(TABLE, node_type, Some(SURFACE), None, properties)
        .expect("collection");
    store
}

fn declared_table() -> SemanticStore {
    store_with(
        TypeRef::TABLE,
        vec![
            columns(&["Command", "PID", "CPU"]),
            units(&["none", "none", "percent"]),
            sensitivities(&[SENSITIVE, PUBLIC, PUBLIC]),
        ],
    )
}

fn code(result: Result<impl std::fmt::Debug, StoreError>) -> &'static str {
    result
        .expect_err("operation must be refused")
        .conformance_code()
}

fn txn_error(store: &mut SemanticStore, ops: Vec<Operation>) -> (usize, StoreError) {
    let base = store.revision();
    match store.apply_transaction(base, ops) {
        Err(TxnError::OpFailed { op_index, source }) => (op_index, source),
        other => panic!("expected OpFailed, got {other:?}"),
    }
}

#[test]
fn the_unit_set_is_closed_and_parses_exact_tokens_only() {
    let tokens: Vec<&str> = ColumnUnit::ALL.iter().map(|u| u.token()).collect();
    assert_eq!(
        tokens,
        [
            "none",
            "count",
            "bytes",
            "bytes_per_second",
            "percent",
            "seconds",
            "milliseconds",
            "hertz",
            "watts",
            "degrees_celsius"
        ]
    );
    for unit in ColumnUnit::ALL {
        assert_eq!(ColumnUnit::from_token(unit.token()), Some(unit));
    }
    for bad in [
        "",
        "Percent",
        " percent",
        "percent ",
        "%",
        "bits_per_second",
        "operations_per_second",
        "packets_per_second",
        "kib",
        "none\0",
    ] {
        assert_eq!(ColumnUnit::from_token(bad), None, "{bad:?}");
    }
    assert_eq!(COLUMN_SENSITIVITY_ENUM_ID, 14);
}

#[test]
fn parsers_report_the_first_bad_entry_with_the_shared_text() {
    assert_eq!(
        parse_column_units(&Value::String("none".into())),
        Err(ColumnUnitsError::NotAList)
    );
    assert_eq!(
        parse_column_units(&Value::List(vec!["none".into(), Value::UnsignedInt(1)])),
        Err(ColumnUnitsError::NotAString { index: 1 })
    );
    assert_eq!(
        parse_column_units(&strings(&["none", "Bytes", "x"])),
        Err(ColumnUnitsError::UnknownToken { index: 1 })
    );
    assert_eq!(
        ColumnUnitsError::UnknownToken { index: 1 }.to_string(),
        "column_units entry 1 is not a unit token (none, count, bytes, bytes_per_second, percent, seconds, milliseconds, hertz, watts, degrees_celsius)"
    );
    assert_eq!(
        parse_column_units(&strings(&[])),
        Ok(vec![]),
        "an empty list matches an empty columns"
    );
    assert_eq!(
        parse_column_sensitivities(&Value::EnumToken(EnumToken::COLUMN_SENSITIVITY_PUBLIC)),
        Err(ColumnSensitivitiesError::NotAList)
    );
    assert_eq!(
        parse_column_sensitivities(&Value::List(vec![Value::String("public".into())])),
        Err(ColumnSensitivitiesError::NotAnEnumValue { index: 0 })
    );
    let wrong_enum = Value::List(vec![
        Value::EnumToken(EnumToken::COLUMN_SENSITIVITY_SENSITIVE),
        Value::EnumToken(EnumToken::VISIBILITY_HIDDEN),
    ]);
    assert_eq!(
        parse_column_sensitivities(&wrong_enum),
        Err(ColumnSensitivitiesError::UnknownValue {
            index: 1,
            enum_id: 6,
            value_id: 2
        })
    );
    assert_eq!(
        parse_column_sensitivities(&wrong_enum)
            .unwrap_err()
            .to_string(),
        "column_sensitivities entry 1 must be ColumnSensitivity public (14:1) or sensitive (14:2), got enum 6 value 2"
    );
    for value_id in [0, 3, u32::MAX] {
        assert!(
            parse_column_sensitivities(&Value::List(vec![Value::EnumToken(EnumToken::new(
                14, value_id
            ))]))
            .is_err()
        );
    }
}

#[test]
fn both_lists_are_admitted_on_table_and_tree_and_refused_on_every_other_node_type() {
    let unit_list = units(&["none", "bytes"]);
    let sensitivity_list = sensitivities(&[PUBLIC, SENSITIVE]);
    for &(id, name) in STANDARD_NODE_TYPES {
        let node_type = TypeRef::standard(id);
        for prop in [&unit_list, &sensitivity_list] {
            let node = NodeId::new(5);
            let mut store = store_with(TypeRef::TABLE, vec![]);
            let created = store.create_node(node, node_type, Some(SURFACE), None, [prop.clone()]);
            let mut set_store = store_with(TypeRef::TABLE, vec![]);
            set_store
                .create_node(node, node_type, Some(SURFACE), None, [])
                .unwrap();
            let set = set_store.set_property(node, prop.0, prop.1.clone());
            let batch = set_store.batch_property_set(node, [prop.clone()]);
            if node_type == TypeRef::TABLE || node_type == TypeRef::TREE {
                created.unwrap_or_else(|e| panic!("{name}: {e}"));
                set.unwrap_or_else(|e| panic!("{name}: {e}"));
                batch.unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(
                    set_store.get_node(node).unwrap().get_property(prop.0),
                    Some(&prop.1)
                );
            } else {
                let property = if prop.0 == PropertyRef::COLUMN_UNITS {
                    "column_units"
                } else {
                    "column_sensitivities"
                };
                for (path, result) in [
                    ("create", created.map(|_| ())),
                    ("set", set.map(|_| ())),
                    ("batch", batch),
                ] {
                    let err = result.expect_err(&format!("{name} {path} must refuse {property}"));
                    assert_eq!(
                        err,
                        StoreError::ColumnMetadataNotAdmitted {
                            node_id: node,
                            node_type,
                            property
                        },
                        "{name} {path}"
                    );
                    assert_eq!(err.conformance_code(), "column_metadata_not_admitted");
                }
                assert!(!store.contains_node(node), "{name}: no partial create");
                assert!(!set_store.get_node(node).unwrap().has_property(prop.0));
            }
        }
    }
}

#[test]
fn malformed_values_are_refused_at_apply_before_admission() {
    let bad_units = [
        Value::String("none".into()),
        Value::Null,
        Value::List(vec![Value::UnsignedInt(1)]),
        Value::List(vec![Value::EnumToken(EnumToken::COLUMN_SENSITIVITY_PUBLIC)]),
        strings(&["percent", "Percent"]),
        strings(&["bits_per_second"]),
    ];
    let bad_sensitivities = [
        Value::EnumToken(EnumToken::COLUMN_SENSITIVITY_SENSITIVE),
        Value::Null,
        strings(&["public"]),
        Value::List(vec![Value::EnumToken(EnumToken::new(14, 3))]),
        Value::List(vec![Value::EnumToken(EnumToken::SPLIT_AXIS_STACKED)]),
    ];
    let cases = bad_units
        .iter()
        .map(|v| (PropertyRef::COLUMN_UNITS, v, "invalid_column_units"))
        .chain(bad_sensitivities.iter().map(|v| {
            (
                PropertyRef::COLUMN_SENSITIVITIES,
                v,
                "invalid_column_sensitivities",
            )
        }));
    for (prop, bad, expected) in cases {
        for node_type in [TypeRef::TABLE, TypeRef::TREE] {
            let mut store = store_with(node_type, vec![]);
            assert_eq!(code(store.set_property(TABLE, prop, bad.clone())), expected);
            assert_eq!(
                code(store.batch_property_set(TABLE, [(prop, bad.clone())])),
                expected
            );
            assert_eq!(
                code(store.create_node(
                    NodeId::new(9),
                    node_type,
                    Some(SURFACE),
                    None,
                    [(prop, bad.clone())]
                )),
                expected
            );
            assert!(!store.get_node(TABLE).unwrap().has_property(prop));
        }
        // The value is checked before admission, as for split_axis: a Button gets the same code.
        let mut store = store_with(TypeRef::BUTTON, vec![]);
        assert_eq!(code(store.set_property(TABLE, prop, bad.clone())), expected);
    }
}

#[test]
fn a_length_other_than_columns_is_refused_at_the_end_of_the_commit() {
    // At create, on a Table and a Tree, for either list.
    for node_type in [TypeRef::TABLE, TypeRef::TREE] {
        for list in [units(&["none", "none"]), sensitivities(&[PUBLIC, PUBLIC])] {
            let mut store = store_with(node_type, vec![]);
            let (index, err) = txn_error(
                &mut store,
                vec![Operation::create_node(
                    NodeId::new(7),
                    node_type,
                    Some(SURFACE),
                    None,
                    [columns(&["A", "B", "C"]), list.clone()],
                )],
            );
            assert_eq!(index, 0);
            assert_eq!(err.conformance_code(), "column_metadata_length_mismatch");
            assert!(!store.contains_node(NodeId::new(7)));
        }
    }

    // A commit that changes `columns` alone to another length is refused, rolling back the
    // whole transaction.
    let mut store = declared_table();
    let base = store.revision();
    let (index, err) = txn_error(
        &mut store,
        vec![
            Operation::set_property(TABLE, PropertyRef::LABEL, "Processes"),
            Operation::set_property(TABLE, PropertyRef::COLUMNS, strings(&["Command", "PID"])),
        ],
    );
    assert_eq!(index, 1);
    assert_eq!(
        err,
        StoreError::ColumnMetadataLengthMismatch {
            node_id: TABLE,
            property: "column_units",
            length: 3,
            columns: 2
        }
    );
    assert_eq!(
        err.to_string(),
        "column_units on node NodeId(2) has 3 entries but columns has 2"
    );
    assert_eq!(store.revision(), base);
    let node = store.get_node(TABLE).unwrap();
    assert!(!node.has_property(PropertyRef::LABEL));
    assert_eq!(
        node.get_property(PropertyRef::COLUMNS)
            .unwrap()
            .as_list()
            .unwrap()
            .len(),
        3
    );

    // Same through BATCH_PROPERTY_SET and CLEAR of one list only: sensitivities still mismatch.
    let mut store = declared_table();
    let (index, err) = txn_error(
        &mut store,
        vec![
            Operation::clear_property(TABLE, PropertyRef::COLUMN_UNITS),
            Operation::batch_property_set(TABLE, [columns(&["A", "B", "C", "D"])]),
        ],
    );
    assert_eq!(index, 1);
    assert_eq!(
        err,
        StoreError::ColumnMetadataLengthMismatch {
            node_id: TABLE,
            property: "column_sensitivities",
            length: 3,
            columns: 4
        }
    );
}

#[test]
fn columns_and_lists_may_change_in_separate_operations_of_one_commit() {
    let mut store = declared_table();
    let base = store.revision();
    store
        .apply_transaction(
            base,
            vec![
                // Mismatched after this operation, matched again by the last one touching TABLE.
                Operation::set_property(
                    TABLE,
                    PropertyRef::COLUMNS,
                    strings(&["Command", "PID", "CPU", "Memory"]),
                ),
                Operation::set_property(SURFACE, PropertyRef::LABEL, "Host"),
                Operation::set_property(
                    TABLE,
                    PropertyRef::COLUMN_UNITS,
                    strings(&["none", "none", "percent", "bytes"]),
                ),
                Operation::batch_property_set(
                    TABLE,
                    [sensitivities(&[SENSITIVE, PUBLIC, PUBLIC, PUBLIC])],
                ),
            ],
        )
        .expect("matched at the end of the commit");
    let metadata = column_metadata(store.get_node(TABLE).unwrap());
    assert_eq!(metadata.len(), 4);
    assert_eq!(
        metadata[3],
        ColumnMetadata {
            unit: Some(ColumnUnit::Bytes),
            sensitivity: Some(PUBLIC)
        }
    );

    // Clearing both lists, then changing columns alone, is accepted: nothing left to compare.
    let base = store.revision();
    store
        .apply_transaction(
            base,
            vec![
                Operation::clear_property(TABLE, PropertyRef::COLUMN_UNITS),
                Operation::clear_property(TABLE, PropertyRef::COLUMN_SENSITIVITIES),
                Operation::set_property(TABLE, PropertyRef::COLUMNS, strings(&["Command"])),
            ],
        )
        .expect("no lists left");
    // Clearing `columns` together with both lists leaves nothing to compare.
    let mut store = declared_table();
    let base = store.revision();
    store
        .apply_transaction(
            base,
            vec![
                Operation::clear_property(TABLE, PropertyRef::COLUMNS),
                Operation::clear_property(TABLE, PropertyRef::COLUMN_UNITS),
                Operation::clear_property(TABLE, PropertyRef::COLUMN_SENSITIVITIES),
            ],
        )
        .expect("columns cleared");
    // A deleted collection is not compared.
    let base = store.revision();
    store
        .apply_transaction(
            base,
            vec![
                Operation::set_property(TABLE, PropertyRef::COLUMNS, strings(&["A"])),
                Operation::delete_node(TABLE),
            ],
        )
        .expect("deleted");
}

/// Verification finding F1: a reorder or rename keeps the length, so the lists would describe
/// the old positions; a commit that sets or clears `columns` must restate every list it keeps.
#[test]
fn a_columns_change_must_restate_every_list_the_node_keeps() {
    let reordered = || strings(&["PID", "Command", "CPU"]);
    let not_restated = |property| StoreError::ColumnMetadataNotRestated {
        node_id: TABLE,
        property,
    };

    // A reorder alone (SET_PROPERTY, BATCH_PROPERTY_SET) and a clear alone are refused, and the
    // whole commit is discarded.
    for ops in [
        vec![
            Operation::set_property(TABLE, PropertyRef::LABEL, "Processes"),
            Operation::set_property(TABLE, PropertyRef::COLUMNS, reordered()),
        ],
        vec![
            Operation::set_property(TABLE, PropertyRef::LABEL, "Processes"),
            Operation::batch_property_set(TABLE, [(PropertyRef::COLUMNS, reordered())]),
        ],
        vec![
            Operation::set_property(TABLE, PropertyRef::LABEL, "Processes"),
            Operation::clear_property(TABLE, PropertyRef::COLUMNS),
        ],
    ] {
        let mut store = declared_table();
        let base = store.revision();
        let (index, err) = txn_error(&mut store, ops);
        assert_eq!(index, 1);
        assert_eq!(err, not_restated("column_units"));
        assert_eq!(err.conformance_code(), "column_metadata_not_restated");
        assert_eq!(
            err.to_string(),
            "columns on node NodeId(2) changed but column_units was not set or cleared in the same commit"
        );
        assert_eq!(store.revision(), base);
        assert!(!store
            .get_node(TABLE)
            .unwrap()
            .has_property(PropertyRef::LABEL));
    }

    // Restating only one list is refused for the other; the error names the last operation
    // that touched the node's column properties.
    let mut store = declared_table();
    let (index, err) = txn_error(
        &mut store,
        vec![
            Operation::set_property(TABLE, PropertyRef::COLUMNS, reordered()),
            Operation::set_property(TABLE, PropertyRef::COLUMN_UNITS, strings(&["none"; 3])),
            Operation::set_property(SURFACE, PropertyRef::LABEL, "Host"),
        ],
    );
    assert_eq!(index, 1);
    assert_eq!(err, not_restated("column_sensitivities"));

    // Accepted: both lists set, or one set and the other cleared, or both cleared.
    for restate in [
        vec![
            Operation::set_property(TABLE, PropertyRef::COLUMN_UNITS, strings(&["none"; 3])),
            Operation::batch_property_set(TABLE, [sensitivities(&[PUBLIC, SENSITIVE, PUBLIC])]),
        ],
        vec![
            Operation::set_property(TABLE, PropertyRef::COLUMN_UNITS, strings(&["none"; 3])),
            Operation::clear_property(TABLE, PropertyRef::COLUMN_SENSITIVITIES),
        ],
        vec![
            Operation::clear_property(TABLE, PropertyRef::COLUMN_UNITS),
            Operation::clear_property(TABLE, PropertyRef::COLUMN_SENSITIVITIES),
        ],
    ] {
        let mut store = declared_table();
        let base = store.revision();
        let mut ops = vec![Operation::set_property(
            TABLE,
            PropertyRef::COLUMNS,
            reordered(),
        )];
        ops.extend(restate);
        store
            .apply_transaction(base, ops)
            .expect("every list restated");
    }

    // A node holding no lists, or only the restated one, is unaffected.
    let mut store = store_with(TypeRef::TABLE, vec![columns(&["A", "B"])]);
    let base = store.revision();
    store
        .apply_transaction(
            base,
            vec![Operation::set_property(
                TABLE,
                PropertyRef::COLUMNS,
                strings(&["B", "A"]),
            )],
        )
        .expect("no lists");
    let mut store = store_with(
        TypeRef::TREE,
        vec![columns(&["A", "B"]), units(&["none", "bytes"])],
    );
    let base = store.revision();
    store
        .apply_transaction(
            base,
            vec![Operation::batch_property_set(
                TABLE,
                [columns(&["B", "A"]), units(&["bytes", "none"])],
            )],
        )
        .expect("the one list restated");

    // CREATE_NODE counts as setting everything, so a later change in the same commit is fine.
    let mut store = store_with(TypeRef::TABLE, vec![]);
    let base = store.revision();
    let created = NodeId::new(8);
    store
        .apply_transaction(
            base,
            vec![
                Operation::create_node(
                    created,
                    TypeRef::TABLE,
                    Some(SURFACE),
                    None,
                    [columns(&["A", "B"]), units(&["none", "none"])],
                ),
                Operation::set_property(created, PropertyRef::COLUMNS, strings(&["B", "A"])),
            ],
        )
        .expect("created in this commit");

    // The single-operation helper and the resync snapshot path apply the same rule.
    let mut store = declared_table();
    assert_eq!(
        store
            .apply_operation(
                &Operation::set_property(TABLE, PropertyRef::COLUMNS, reordered()).to_wire()
            )
            .unwrap_err()
            .conformance_code(),
        "column_metadata_not_restated"
    );
    let store = declared_table();
    let commit = AuthoritativeCommit::try_from(Transaction::new(
        store.revision(),
        [Operation::set_property(
            TABLE,
            PropertyRef::COLUMNS,
            reordered(),
        )],
    ))
    .unwrap();
    assert_eq!(
        store
            .prepare_commit(&commit)
            .unwrap_err()
            .conformance_code(),
        Some("column_metadata_not_restated")
    );
}

#[test]
fn every_apply_entry_point_runs_the_length_check() {
    let mismatch = vec![
        Operation::create_node(SURFACE, TypeRef::SURFACE, None, None, []),
        Operation::create_node(
            TABLE,
            TypeRef::TABLE,
            Some(SURFACE),
            None,
            [columns(&["A", "B"]), units(&["none"])],
        ),
    ];
    let txn = Transaction::new(Revision::INITIAL, mismatch.clone());

    let mut store = SemanticStore::new();
    let err = store.apply_transaction_record(&txn).unwrap_err();
    assert_eq!(
        err.conformance_code(),
        Some("column_metadata_length_mismatch")
    );

    let mut store = SemanticStore::new();
    let err = store.apply_wire_transaction(txn.to_wire()).unwrap_err();
    assert_eq!(
        err.conformance_code(),
        Some("column_metadata_length_mismatch")
    );

    let store = SemanticStore::new();
    let commit = AuthoritativeCommit::try_from(txn.clone()).unwrap();
    let err = store.prepare_commit(&commit).unwrap_err();
    assert_eq!(
        err.conformance_code(),
        Some("column_metadata_length_mismatch")
    );

    let mut store = SemanticStore::new();
    let err = store
        .apply_delivered_transaction(txn.to_wire())
        .unwrap_err();
    assert_eq!(
        err.conformance_code(),
        Some("column_metadata_length_mismatch")
    );

    let mut store = SemanticStore::new();
    let snapshot = ResyncSnapshot::try_from(Transaction::with_priority(
        Revision::INITIAL,
        Revision(5),
        mismatch,
        0,
    ))
    .unwrap();
    let err = store.replace_from_snapshot(&snapshot).unwrap_err();
    assert_eq!(
        err.conformance_code(),
        Some("column_metadata_length_mismatch")
    );
    assert!(store.is_empty());

    // The single-operation helper judges the lone operation as its own last touch.
    let mut store = declared_table();
    let set_columns_alone =
        Operation::set_property(TABLE, PropertyRef::COLUMNS, strings(&["A"])).to_wire();
    assert_eq!(
        store
            .apply_operation(&set_columns_alone)
            .unwrap_err()
            .conformance_code(),
        "column_metadata_length_mismatch"
    );
}

#[test]
fn the_lists_are_bounded_like_columns() {
    let limits = StoreLimits::default().with_max_list_elements(4);
    let mut store = SemanticStore::with_limits(limits);
    store
        .create_node(SURFACE, TypeRef::SURFACE, None, None, [])
        .unwrap();
    store
        .create_node(
            TABLE,
            TypeRef::TABLE,
            Some(SURFACE),
            None,
            [
                columns(&["A", "B", "C", "D"]),
                units(&["none"; 4]),
                sensitivities(&[PUBLIC; 4]),
            ],
        )
        .expect("at the bound");
    assert_eq!(
        code(store.set_property(TABLE, PropertyRef::COLUMN_UNITS, strings(&["none"; 5]))),
        "max_list_length_exceeded"
    );
    let (prop, value) = sensitivities(&[PUBLIC; 5]);
    assert_eq!(
        code(store.set_property(TABLE, prop, value)),
        "max_list_length_exceeded"
    );
}

#[test]
fn a_collection_without_the_lists_is_undeclared_never_public() {
    let store = store_with(TypeRef::TABLE, vec![columns(&["Command", "Args"])]);
    let metadata = column_metadata(store.get_node(TABLE).unwrap());
    assert_eq!(
        metadata,
        vec![
            ColumnMetadata {
                unit: None,
                sensitivity: None
            };
            2
        ]
    );
    // Units alone leave sensitivity undeclared, and the reverse.
    let store = store_with(
        TypeRef::TREE,
        vec![columns(&["Name", "Size"]), units(&["none", "bytes"])],
    );
    let metadata = column_metadata(store.get_node(TABLE).unwrap());
    assert_eq!(metadata[1].unit, Some(ColumnUnit::Bytes));
    assert!(metadata.iter().all(|m| m.sensitivity.is_none()));
    // Other node types have no columns at all.
    let store = store_with(TypeRef::LIST, vec![]);
    assert!(column_metadata(store.get_node(TABLE).unwrap()).is_empty());
    // `none` is a declared unit, distinct from undeclared.
    let store = declared_table();
    let metadata = column_metadata(store.get_node(TABLE).unwrap());
    assert_eq!(metadata[0].unit, Some(ColumnUnit::None));
    assert_eq!(metadata[0].sensitivity, Some(SENSITIVE));
}

fn wire_set(prop: PropertyRef, value: Value) -> srui_protocol::Operation {
    Operation::set_property(TABLE, prop, value).to_wire()
}

#[test]
fn every_decode_path_refuses_a_malformed_list() {
    let cases = [
        (
            PropertyRef::COLUMN_UNITS,
            strings(&["none", "kib"]),
            "invalid column_units: ",
        ),
        (
            PropertyRef::COLUMN_UNITS,
            Value::String("none".into()),
            "invalid column_units: ",
        ),
        (
            PropertyRef::COLUMN_SENSITIVITIES,
            Value::List(vec![Value::EnumToken(EnumToken::new(14, 9))]),
            "invalid column_sensitivities: ",
        ),
        (
            PropertyRef::COLUMN_SENSITIVITIES,
            strings(&["sensitive"]),
            "invalid column_sensitivities: ",
        ),
    ];
    for (prop, bad, prefix) in cases {
        // SET_PROPERTY
        let err = Operation::try_from(wire_set(prop, bad.clone())).expect_err("refused");
        assert!(
            matches!(err, TxnError::WireError(ref m) if m.starts_with(prefix)),
            "{err:?}"
        );
        // BATCH_PROPERTY_SET, CREATE_NODE and NodeRecord share Property::try_from
        let property = srui_protocol::Property::from(Property::new(prop, bad.clone()));
        let err = Property::try_from(property).expect_err("refused");
        assert!(err.to_string().starts_with(prefix), "{err}");
        let batch = Operation::batch_property_set(TABLE, [(prop, bad.clone())]);
        assert!(Operation::try_from(batch.to_wire()).is_err());
        let create = Operation::create_node(
            TABLE,
            TypeRef::TABLE,
            Some(SURFACE),
            None,
            [(prop, bad.clone())],
        );
        assert!(Operation::try_from(create.to_wire()).is_err());
        let record = NodeRecord::new(
            TABLE,
            TypeRef::TABLE,
            Some(SURFACE),
            None,
            [Property::new(prop, bad)],
        );
        assert!(NodeRecord::from_wire(record.to_wire()).is_err());
    }
    // Well-formed lists decode unchanged.
    for (prop, good) in [
        units(&["none", "degrees_celsius"]),
        sensitivities(&[SENSITIVE, PUBLIC]),
    ] {
        let decoded = Operation::try_from(wire_set(prop, good.clone())).unwrap();
        assert_eq!(decoded, Operation::set_property(TABLE, prop, good));
    }
}

fn malformed_transaction(file: &str) -> srui_protocol::Transaction {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/conformance-vectors");
    let bytes = std::fs::read(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    let message: srui_protocol::SruiMessage = decode_framed(&bytes).expect("protobuf-valid");
    let Some(srui_protocol::srui_message::Msg::Transaction(wire)) = message.msg else {
        panic!("{file} must hold a transaction");
    };
    wire
}

/// The committed malformed vectors (suite 9), against the texts in `expected.json`: the four
/// malformed values are refused when the framed transaction is decoded; the length mismatch
/// decodes and is refused when the decoded transaction is applied, with nothing committed.
#[test]
fn the_malformed_column_vectors_are_refused() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/conformance-vectors");
    let expected: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("expected.json")).unwrap())
            .unwrap();
    let entry = |name: &str| expected["malformed_vectors"][name].clone();
    for name in [
        "malformed_column_units_unknown_token",
        "malformed_column_units_non_string_entry",
        "malformed_column_sensitivities_unknown_value",
        "malformed_column_sensitivities_not_a_list",
    ] {
        let wire = malformed_transaction(&format!("{name}.bin"));
        let err = Transaction::try_from(wire).expect_err(name);
        assert_eq!(
            err.to_string(),
            entry(name)["expected_error"].as_str().unwrap(),
            "{name}"
        );
    }

    let name = "malformed_column_units_length_mismatch";
    let wire = malformed_transaction(&format!("{name}.bin"));
    let txn = Transaction::try_from(wire.clone()).expect("structurally valid: decodes");
    assert_eq!(txn.operations.len(), 3);
    let mut store = SemanticStore::new();
    let err = store
        .apply_wire_transaction(wire)
        .expect_err("the mismatch is refused at apply");
    assert_eq!(
        err.conformance_code(),
        entry(name)["expected_error_code"].as_str()
    );
    assert!(
        matches!(err, TxnError::OpFailed { op_index: 2, .. }),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        entry(name)["expected_error"].as_str().unwrap()
    );
    assert!(store.is_empty());
    assert_eq!(store.revision(), Revision(0));
}
