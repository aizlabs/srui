//! PX-094 acceptance (server side): srtop declares each table column's unit and
//! sensitivity (PX-094-G01's `column_units` and `column_sensitivities`) from
//! its catalogue, and a column reorder or choice restates both lists in the
//! same commit as `columns`, so every column keeps its unit and sensitivity
//! with its heading.
//!
//! * The process table and tree declare both lists, parallel to `columns`:
//!   each chosen column's catalogued unit and sensitivity, then the tag column
//!   (and, in the tree, the parent column) as text and public.
//! * The disk and network tables declare only their sensitivities: their
//!   operation and packet rates have no exact unit token.
//! * A reorder, hide, show and restore through `ProcessView` and through the
//!   chooser's clicks each commit, and after each one every heading carries
//!   its own catalogued unit and sensitivity.
//! * The rule that makes this necessary is live: a commit that moves the
//!   headings without restating the lists is refused, and nothing changes.

use srui_process_explorer::catalogue::{ProcessField, PROCESS_LIST};
use srui_process_explorer::disks::{self, DEVICE_COLUMNS, DISK_TABLE};
use srui_process_explorer::network::{self, INTERFACE_COLUMNS, NETWORK_TABLE};
use srui_process_explorer::refresh::{self, ProcessView};
use srui_process_explorer::source::*;
use srui_process_explorer::tags::TAG_HEADING;
use srui_process_explorer::tree::PARENT_HEADING;
use srui_process_explorer::{install_column_handlers, start_from_source, TABLE, TREE};
use srui_protocol::Event as WireEvent;
use srui_sdk::{
    column_metadata, Button, ColumnSensitivity, ColumnUnit, NodeId, Value, COLUMNS, ENABLED, LABEL,
};
use srui_semantic_tree::Event as SemanticEvent;
use srui_sessiond::{EventOutcome, Session};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const SOURCE: &str = "export-columns-fixture-v1";

fn record(pid: u32, name: &str, resident: u64) -> ProcessRecord {
    ProcessRecord {
        state: STATE_NOT_COLLECTED,
        kind: KIND_NOT_COLLECTED,
        lineage: Lineage::NOT_COLLECTED,
        owner: OWNER_NOT_COLLECTED,
        key: ProcessKey {
            source: SourceId(SOURCE.into()),
            host: Observed::Known(HostId("fixture-host".into())),
            boot: Observed::Known(BootId("fixture-boot".into())),
            pid_namespace: Observed::Known(PidNamespaceId(4_026_531_836)),
            pid: Observed::Known(pid),
            creation: CreationToken::Opaque(name.into()),
            thread: None,
        },
        display_name: name.into(),
        resident: Observed::Known(resident),
        cpu: CpuUsage::Measured(CpuInterval {
            ticks: 5,
            ticks_per_second: 100,
            elapsed: Duration::from_secs(1),
        }),
    }
}

struct Fixed;

impl ProcessSource for Fixed {
    fn status_text(&self) -> &str {
        FAKE_STATUS_TEXT
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        ProcessSnapshot {
            source: SourceId(SOURCE.into()),
            sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
            records: vec![record(7, "init", 1024), record(42, "shell", 9)],
            vanished: 0,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: SystemSample::not_provided(),
        }
    }
}

fn started() -> (Session, ProcessView) {
    let session = Session::mint();
    let (view, _) = start_from_source(&session, &mut Fixed).expect("the fixture publishes");
    (session, view)
}

/// A heading with the unit and sensitivity the server declares for it.
type Declared = (String, Option<ColumnUnit>, Option<ColumnSensitivity>);

/// `node`'s headings, each with its declared unit and sensitivity, in
/// published order. Asserts both lists are exactly as long as `columns`.
fn declared(session: &Session, node: NodeId) -> Vec<Declared> {
    session.with_store(|store| {
        let table = store.get_node(node).expect("the collection exists");
        let Some(Value::List(headings)) = table.get_property(COLUMNS) else {
            panic!("{node:?} has no column list");
        };
        let metadata = column_metadata(table);
        assert_eq!(metadata.len(), headings.len());
        headings
            .iter()
            .zip(metadata)
            .map(|(heading, column)| {
                let Value::String(heading) = heading else {
                    panic!("a heading is text: {heading:?}")
                };
                (heading.clone(), column.unit, column.sensitivity)
            })
            .collect()
    })
}

/// What the catalogue declares for the process table (or, with `tree`, the
/// tree) in `layout`.
fn expected(layout: &[ProcessField], tree: bool) -> Vec<Declared> {
    let mut columns: Vec<Declared> = layout
        .iter()
        .map(|field| {
            let spec = field.spec();
            (
                field.heading().to_string(),
                Some(
                    spec.unit
                        .column_unit()
                        .expect("every process unit has a token"),
                ),
                Some(spec.sensitivity.column_sensitivity()),
            )
        })
        .collect();
    columns.push((
        TAG_HEADING.to_string(),
        Some(ColumnUnit::None),
        Some(ColumnSensitivity::Public),
    ));
    if tree {
        columns.push((
            PARENT_HEADING.to_string(),
            Some(ColumnUnit::None),
            Some(ColumnSensitivity::Public),
        ));
    }
    columns
}

fn assert_declares(session: &Session, layout: &[ProcessField]) {
    assert_eq!(
        declared(session, TABLE),
        expected(layout, false),
        "the table"
    );
    assert_eq!(declared(session, TREE), expected(layout, true), "the tree");
}

#[test]
fn every_table_declares_its_catalogued_units_and_sensitivities_from_the_start() {
    let (session, _view) = started();
    assert_declares(&session, &PROCESS_LIST);
    // The units that differ between columns, spelled out, so a reorder below
    // is visible in them.
    let units: Vec<_> = declared(&session, TABLE).into_iter().map(|c| c.1).collect();
    assert_eq!(
        units,
        [
            Some(ColumnUnit::None),
            Some(ColumnUnit::None),
            Some(ColumnUnit::Bytes),
            Some(ColumnUnit::Percent),
            Some(ColumnUnit::None),
        ]
    );
    // The device sections declare sensitivities only.
    for (node, definitions, sensitivities) in [
        (DISK_TABLE, &DEVICE_COLUMNS[..], disks::sensitivities()),
        (
            NETWORK_TABLE,
            &INTERFACE_COLUMNS[..],
            network::sensitivities(),
        ),
    ] {
        let columns = declared(&session, node);
        assert_eq!(columns.len(), definitions.len());
        assert_eq!(sensitivities.len(), definitions.len());
        for ((heading, unit, sensitivity), (definition, declared)) in
            columns.iter().zip(definitions.iter().zip(&sensitivities))
        {
            assert_eq!(heading, definition.label);
            assert_eq!(*unit, None, "{heading} declares no unit");
            assert_eq!(*sensitivity, Some(*declared), "{heading}");
        }
    }
}

#[test]
fn a_reorder_restates_both_lists_and_every_column_keeps_its_unit_and_sensitivity() {
    let (session, mut view) = started();
    let layouts: [&[ProcessField]; 4] = [
        &[
            ProcessField::Cpu,
            ProcessField::Name,
            ProcessField::Pid,
            ProcessField::Resident,
        ],
        &[ProcessField::Resident, ProcessField::Pid],
        &[
            ProcessField::Resident,
            ProcessField::Cpu,
            ProcessField::Pid,
            ProcessField::Name,
        ],
        &PROCESS_LIST,
    ];
    for layout in layouts {
        let before = session.current_revision();
        view.set_columns(&session, layout)
            .expect("the layout change commits with both lists restated");
        assert!(session.current_revision() > before, "{layout:?} committed");
        assert_eq!(view.columns(), layout.to_vec());
        assert_declares(&session, layout);
    }
}

#[test]
fn a_columns_change_that_does_not_restate_the_lists_is_refused_and_changes_nothing() {
    let (session, _view) = started();
    let before = session.current_revision();
    let reordered = Value::List(refresh::column_headings(
        &srui_process_explorer::catalogue::ColumnLayout::new(&[
            ProcessField::Name,
            ProcessField::Pid,
            ProcessField::Resident,
            ProcessField::Cpu,
        ])
        .unwrap(),
    ));
    let refused = session.transaction(|ui| ui.set(TABLE, COLUMNS, reordered.clone()));
    let error = format!(
        "{:?}",
        refused.expect_err("a headings-only reorder is refused")
    );
    assert!(error.contains("ColumnMetadataNotRestated"), "{error}");
    assert_eq!(session.current_revision(), before);
    assert_declares(&session, &PROCESS_LIST);
}

/// A client's `ACTIVATE` on `node`, as the wire carries it.
fn activate(node: NodeId, seq: u64, observed_revision: u64) -> WireEvent {
    WireEvent::from(
        &SemanticEvent::activate(seq, format!("export-click-{seq}"), observed_revision, node)
            .with_client_instance_id("px094-export-columns-test"),
    )
}

/// The enabled chooser button whose label is exactly `label`.
fn button(session: &Session, label: &str) -> NodeId {
    session.with_store(|store| {
        let mut pending: Vec<NodeId> = store.root_ids().to_vec();
        while let Some(id) = pending.pop() {
            let node = store.get_node(id).expect("a listed node exists");
            if node.node_type == Button::NODE_TYPE
                && node.get_property(LABEL) == Some(&Value::String(label.into()))
                && node.get_property(ENABLED) != Some(&Value::Bool(false))
            {
                return id;
            }
            if let Some(children) = store.children_of(id) {
                pending.extend(children.iter().copied());
            }
        }
        panic!("no enabled button labelled {label:?}")
    })
}

fn click(session: &Session, label: &str, seq: u64) {
    let before = session.current_revision();
    let node = button(session, label);
    match session
        .process_event(&activate(node, seq, before))
        .expect("the session accepts the click")
    {
        EventOutcome::Processed {
            revision_after_effect,
            ..
        } => assert!(revision_after_effect > before, "{label} published"),
        other => panic!("{label} was not processed: {other:?}"),
    }
}

#[test]
fn chooser_clicks_restate_both_lists_through_the_session() {
    let (session, view) = started();
    let view = Arc::new(Mutex::new(view));
    install_column_handlers(&session, &view);
    let steps = [
        "Hide Resident column",
        "Move CPU column left",
        "Show Resident column",
        "Move PID column right",
        "Restore default columns",
    ];
    for (seq, label) in steps.into_iter().enumerate() {
        click(&session, label, seq as u64 + 1);
        let layout = view.lock().unwrap().columns();
        assert_declares(&session, &layout);
    }
    assert_eq!(view.lock().unwrap().columns(), PROCESS_LIST.to_vec());
}
