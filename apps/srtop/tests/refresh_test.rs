//! PX-004 acceptance: a polled collection that publishes only what changed,
//! keeps unchanged rows, and never lets a failed scan empty the table
//! (§§8, 12.1, 13, 23).
use srui_process_explorer::procfs::MAX_RECORDS;
use srui_process_explorer::refresh::{refresh_status, RefreshCounts};
use srui_process_explorer::source::*;
use srui_process_explorer::summary::{FRESHNESS_TEXT, LAYOUT, SUMMARY};
use srui_process_explorer::{
    start_from_source, COLUMN, COLUMN_CHOOSER_ROW, FILTER_ROW, FILTER_STATUS, FOLLOW_ROW, HEADING,
    INSPECTOR, MODEL, OWNER_ROW, OWNER_STATUS, SAMPLING_ROW, SEARCH_ROW, SHELL_NODE_COUNT,
    SORT_ROW, STATUS, SURFACE, TABLE,
};
use srui_protocol::DEFAULT_MAX_FRAME_SIZE;
use srui_sdk::{EnumToken, ItemId, NodeId, Operation, TextRole, Value, ROLE, TEXT};
use srui_semantic_tree::Model;
use srui_sessiond::Session;
use std::collections::HashMap;
use std::time::{Duration, SystemTime};

/// The rows a client holds, in published order.
fn published(session: &Session) -> Vec<(ItemId, Vec<Value>)> {
    session.with_store(|store| {
        let model = store.get_model(MODEL).expect("the collection model exists");
        assert_eq!(
            model.item_count,
            model.items.len() as u64,
            "every row of this collection is published"
        );
        model
            .items
            .values()
            .map(|item| {
                let Value::List(cells) = &item.value else {
                    panic!("expected table cells")
                };
                (item.item_id, cells.clone())
            })
            .collect()
    })
}

fn names(rows: &[(ItemId, Vec<Value>)]) -> Vec<(u64, String)> {
    rows.iter()
        .map(|(_, cells)| {
            let (Value::UnsignedInt(pid), Value::String(name)) = (&cells[0], &cells[1]) else {
                panic!("expected a PID and a name")
            };
            (*pid, name.clone())
        })
        .collect()
}

/// The first cell of each row, whether or not the PID could be observed.
fn pid_cells(rows: &[(ItemId, Vec<Value>)]) -> Vec<Value> {
    rows.iter().map(|(_, cells)| cells[0].clone()).collect()
}

fn status_text(session: &Session) -> String {
    session.with_store(|store| {
        let Some(Value::String(text)) = store.get_node(STATUS).unwrap().get_property(TEXT).cloned()
        else {
            panic!("the status node must carry text")
        };
        text
    })
}

/// Operations committed since `revision`, decoded from the wire form a client
/// actually receives, flattened in commit order.
fn operations_since(session: &Session, revision: u64) -> Vec<Operation> {
    session
        .collect_replayed_transactions(revision)
        .expect("the journal holds this run")
        .into_iter()
        .flat_map(|transaction| transaction.operations)
        .map(|op| Operation::try_from(op).expect("a committed operation decodes"))
        .collect()
}

/// The text the client holds on summary line `node` (PX-007).
fn summary_text(session: &Session, node: NodeId) -> String {
    session.with_store(|store| {
        let Some(Value::String(text)) = store.get_node(node).unwrap().get_property(TEXT).cloned()
        else {
            panic!("summary line {node:?} must carry text")
        };
        text
    })
}

/// Whether `op` sets or clears one scalar property of the status line or of a
/// summary node, the only properties a refresh may change besides model data.
fn is_scalar_shell_property(op: &Operation) -> bool {
    let summary = |id: &NodeId| LAYOUT.iter().any(|(node, _, _)| node == id);
    match op {
        Operation::SetProperty { id, property, .. } => {
            (*id == STATUS && *property == TEXT)
                || (*id == FILTER_STATUS && *property == TEXT)
                || (*id == OWNER_STATUS && *property == TEXT)
                || summary(id)
        }
        Operation::ClearProperty { id, .. } => summary(id),
        _ => false,
    }
}

/// The shell nodes must survive every refresh: a tick mutates model data, the
/// status text and the summary's scalar properties, and never rebuilds the
/// semantic node tree.
fn assert_shell_intact(session: &Session) {
    session.with_store(|store| {
        assert_eq!(store.node_count(), SHELL_NODE_COUNT);
        assert_eq!(store.root_ids(), &[SURFACE]);
        assert_eq!(
            store.children_of(COLUMN),
            Some(
                [
                    HEADING,
                    STATUS,
                    SUMMARY,
                    // PX-054: the memory detail, under the summary.
                    srui_process_explorer::summary::MEMORY_DETAIL,
                    // PX-055: the disk activity section, under it.
                    srui_process_explorer::disks::DISKS,
                    srui_process_explorer::network::NETWORK,
                    srui_process_explorer::METER_CONTROLS_ROW,
                    SAMPLING_ROW,
                    FILTER_ROW,
                    OWNER_ROW,
                    SEARCH_ROW,
                    SORT_ROW,
                    COLUMN_CHOOSER_ROW,
                    FOLLOW_ROW,
                    srui_process_explorer::VIEW_ROW,
                    srui_process_explorer::THREADS_ROW,
                    srui_process_explorer::TAGS_ROW,
                    TABLE,
                    srui_process_explorer::TREE,
                    INSPECTOR
                ]
                .as_slice()
            )
        );
        assert_eq!(store.children_of(TABLE), Some([].as_slice()));
        assert_eq!(store.get_node(TABLE).unwrap().model_ref(), Some(MODEL));
    });
}

#[test]
fn a_scripted_sequence_inserts_deletes_and_renames_without_rebuilding_the_tree() {
    let session = Session::mint();
    let mut source = ScriptedFakeSource::default();
    let (mut view, _) = start_from_source(&session, &mut source).unwrap();
    let first = published(&session);
    assert_eq!(
        names(&first),
        vec![
            (4101, "worker".to_string()),
            (4102, "worker".to_string()),
            (4103, "helper".to_string()),
        ]
    );
    assert_eq!(session.current_revision(), 1);

    // Step 1: the same processes, one second later. No row and no status moves,
    // and the one thing a client sees change is the data-freshness line, which
    // shows the new sample time (PX-007): exactly one scalar property.
    let outcome = view.refresh(&session, &mut source).unwrap();
    assert_eq!(session.current_revision(), 2);
    assert_eq!(published(&session), first);
    assert_eq!(
        (
            outcome.inserted,
            outcome.deleted,
            outcome.updated,
            outcome.status_changed,
            outcome.summary,
            outcome.transactions
        ),
        (0, 0, 0, false, 1, 1),
        "{outcome:?}"
    );
    assert_eq!(
        operations_since(&session, 1),
        vec![Operation::set_property(
            FRESHNESS_TEXT,
            TEXT,
            "Last successful sample: 2027-01-15 08:00:01 UTC (server clock) · source: \
             fake-process-sequence-v1"
        )]
    );

    // Step 2: one insertion, one deletion, one rename.
    let outcome = view.refresh(&session, &mut source).unwrap();
    assert_eq!(session.current_revision(), 3);
    assert_eq!(
        (outcome.inserted, outcome.deleted, outcome.updated),
        (1, 1, 1)
    );
    let second = published(&session);
    assert_eq!(
        names(&second),
        vec![
            (4101, "worker".to_string()),
            (4103, "helper-tool".to_string()),
            (4104, "builder".to_string()),
        ]
    );
    // The untouched process and the renamed one keep the row identity they
    // already had; only the ended process's ID leaves.
    assert_eq!(second[0].0, first[0].0, "an unchanged row keeps its ItemId");
    assert_eq!(second[1].0, first[2].0, "a rename keeps the row identity");
    assert!(second.iter().all(|(id, _)| *id != first[1].0));

    // One transaction carrying model data and the new sample time, and nothing
    // else: no node was created, deleted, moved or reordered to show three
    // different rows.
    let ops = operations_since(&session, 2);
    assert!(
        ops.iter().all(|op| matches!(
            op,
            Operation::ModelInsert { .. }
                | Operation::ModelDelete { .. }
                | Operation::ModelUpdate { .. }
        ) || matches!(
            op,
            Operation::SetProperty {
                id: FRESHNESS_TEXT,
                property: TEXT,
                ..
            }
        )),
        "{ops:?}"
    );
    assert_shell_intact(&session);
    // A row the scan did not mention is not re-sent: only the renamed row is.
    let updates: Vec<&Operation> = ops
        .iter()
        .filter(|op| matches!(op, Operation::ModelUpdate { .. }))
        .collect();
    assert_eq!(updates.len(), 1);
    let Operation::ModelUpdate { items, .. } = updates[0] else {
        unreachable!()
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].item_id, second[1].0);
}

#[test]
fn a_failed_scan_keeps_every_row_and_says_so_and_recovery_converges() {
    let session = Session::mint();
    let mut source = ScriptedFakeSource::default();
    let (mut view, _) = start_from_source(&session, &mut source).unwrap();
    for _ in 0..2 {
        view.refresh(&session, &mut source).unwrap();
    }
    let settled = published(&session);
    assert_eq!(settled.len(), 3);
    let revision = session.current_revision();

    // Step 3: the process list could not be read at all.
    let outcome = view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        (outcome.inserted, outcome.deleted, outcome.updated),
        (0, 0, 0),
        "a failed scan is not evidence that any process ended"
    );
    assert_eq!(outcome.retained, 3);
    assert!(outcome.status_changed);
    assert_eq!(
        published(&session),
        settled,
        "last-known rows are kept whole"
    );
    let status = status_text(&session);
    assert_eq!(
        status,
        format!(
            "{} · incomplete scan · process list unavailable: permission denied · \
             3 rows retained from an earlier scan",
            ScriptedFakeSource::STATUS_TEXT
        )
    );
    // The failure is reported as properties of existing nodes: the status, and
    // the freshness line, which names the collector error over the last
    // successful sample — step 2's — in the warning role (PX-007).
    let ops = operations_since(&session, revision);
    let collector_error = "Collector error: could not list processes (permission denied) · \
                           last successful sample: 2027-01-15 08:00:02 UTC (server clock) · \
                           source: fake-process-sequence-v1";
    assert_eq!(
        ops,
        vec![
            Operation::set_property(STATUS, TEXT, status.clone()),
            Operation::set_property(FRESHNESS_TEXT, ROLE, EnumToken::from(TextRole::Warning)),
            Operation::set_property(FRESHNESS_TEXT, TEXT, collector_error),
        ],
        "a failed scan must publish nothing but its explanation"
    );
    assert_eq!(outcome.summary, 2);
    assert_eq!(summary_text(&session, FRESHNESS_TEXT), collector_error);
    assert_shell_intact(&session);

    // Step 4: the scan succeeds again with exactly the retained processes. The
    // rows are already right, so recovery costs the status and the freshness
    // line's text and role, and not a single row operation.
    let revision = session.current_revision();
    let outcome = view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        (
            outcome.inserted,
            outcome.deleted,
            outcome.updated,
            outcome.retained
        ),
        (0, 0, 0, 0)
    );
    assert!(outcome.status_changed);
    assert_eq!(published(&session), settled, "recovery moves no row");
    assert_eq!(status_text(&session), ScriptedFakeSource::STATUS_TEXT);
    assert_eq!(
        operations_since(&session, revision),
        vec![
            Operation::set_property(STATUS, TEXT, ScriptedFakeSource::STATUS_TEXT),
            Operation::set_property(FRESHNESS_TEXT, ROLE, EnumToken::from(TextRole::Status)),
            Operation::set_property(
                FRESHNESS_TEXT,
                TEXT,
                "Last successful sample: 2027-01-15 08:00:04 UTC (server clock) · source: \
                 fake-process-sequence-v1"
            ),
        ]
    );
}

#[test]
fn a_second_identical_failure_republishes_nothing() {
    // The failed step of the script repeats every cycle. A host that stays
    // broken must not produce one transaction per second.
    let session = Session::mint();
    let mut source = ScriptedFakeSource::default();
    let (mut view, _) = start_from_source(&session, &mut source).unwrap();
    let mut failures = 0;
    let mut republished = 0;
    for _ in 0..ScriptedFakeSource::STEPS * 3 {
        let before = view.status().to_string();
        let outcome = view.refresh(&session, &mut source).unwrap();
        if view.status().contains("retained from an earlier scan") {
            failures += 1;
            if before == view.status() {
                republished += usize::from(outcome.published());
            }
        }
    }
    assert!(failures >= 3);
    assert_eq!(republished, 0);
}

/// A snapshot the app refuses to identify is a scan failure, not an empty host.
#[test]
fn an_unidentifiable_snapshot_is_an_error_over_the_last_known_rows() {
    struct Corrupt;
    impl ProcessSource for Corrupt {
        fn status_text(&self) -> &str {
            FAKE_STATUS_TEXT
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let mut snapshot = FakeProcessSource.snapshot();
            snapshot.records[1].key = snapshot.records[0].key.clone();
            snapshot
        }
    }
    let session = Session::mint();
    let (mut view, _) = start_from_source(&session, &mut FakeProcessSource).unwrap();
    let rows = published(&session);
    let outcome = view.refresh(&session, &mut Corrupt).unwrap();
    assert_eq!(outcome.retained, 3);
    assert_eq!(published(&session), rows);
    assert_eq!(
        status_text(&session),
        format!(
            "{FAKE_STATUS_TEXT} · snapshot rejected: duplicate process instance identity · \
             3 rows retained from an earlier scan"
        )
    );
    // The same source recovering converges back onto the unchanged rows.
    let outcome = view.refresh(&session, &mut FakeProcessSource).unwrap();
    assert_eq!(
        (outcome.inserted, outcome.deleted, outcome.updated),
        (0, 0, 0)
    );
    assert_eq!(published(&session), rows);
    assert_eq!(status_text(&session), FAKE_STATUS_TEXT);
}

/// A degraded scan that still lists records inserts and updates what it saw
/// without deleting what it could not see.
#[test]
fn a_partial_scan_adds_what_it_saw_and_deletes_nothing() {
    struct Partial {
        keep: usize,
        extra: bool,
    }
    impl ProcessSource for Partial {
        fn status_text(&self) -> &str {
            FAKE_STATUS_TEXT
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let mut snapshot = FakeProcessSource.snapshot();
            if self.extra {
                // A new process, ordered between the records that remain.
                let mut record = snapshot.records[1].clone();
                record.key.pid = Observed::Known(4105);
                record.key.creation = CreationToken::Opaque("late-arrival".into());
                record.display_name = "late".into();
                snapshot.records.insert(1, record);
            }
            // The middle record could not be read this time.
            snapshot.records.remove(self.keep);
            let mut skipped = SkippedRecords::with_limit(MAX_RECORDS);
            skipped.record(4102);
            snapshot.completeness = Completeness::from_scan(
                skipped,
                vec![EnumerationIssue {
                    scope: IssueScope::Process(4102),
                    reason: MissingReason::Denied,
                    detail: "denied".into(),
                }],
            );
            snapshot
        }
    }
    let session = Session::mint();
    let (mut view, _) = start_from_source(&session, &mut FakeProcessSource).unwrap();
    let rows = published(&session);
    let outcome = view
        .refresh(
            &session,
            &mut Partial {
                keep: 1,
                extra: false,
            },
        )
        .unwrap();
    assert_eq!(outcome.retained, 1);
    assert_eq!(
        published(&session),
        rows,
        "an unread record is not a deletion"
    );

    // The same degraded scan, now also showing a process that really is new.
    let outcome = view
        .refresh(
            &session,
            &mut Partial {
                keep: 2,
                extra: true,
            },
        )
        .unwrap();
    assert_eq!((outcome.inserted, outcome.deleted), (1, 0));
    let after = published(&session);
    assert_eq!(
        pid_cells(&after),
        vec![
            Value::UnsignedInt(4101),
            Value::UnsignedInt(4105),
            Value::UnsignedInt(4102),
            // The record with no observable PID was not confirmed this time and
            // keeps the last place it held.
            Value::String("Unavailable".into()),
        ],
        "an unconfirmed row keeps the place it already held"
    );
    // Every previously published row kept its identity.
    for (id, _) in &rows {
        assert!(after.iter().any(|(after_id, _)| after_id == id));
    }
}

/// A source that publishes `rows` processes, each carrying the widest display
/// name this app can ever publish: [`MAX_DISPLAY_NAME_CHARS`] characters of four
/// UTF-8 bytes each. A scan of a busy host really can look like this, and it is
/// the shape that makes a handful of operations overflow a 16 MiB frame.
struct Widest {
    rows: u32,
    first_pid: u32,
}

impl Widest {
    /// The name every row carries. Sanitizing keeps it whole — no character of
    /// it is control, ignorable, blank or trimmed — so it reaches the model at
    /// four bytes a character.
    fn name() -> DisplayName {
        let name = DisplayName::from("\u{20000}".repeat(MAX_DISPLAY_NAME_CHARS).as_str());
        assert_eq!(name.as_str().chars().count(), MAX_DISPLAY_NAME_CHARS);
        assert_eq!(name.as_str().len(), MAX_DISPLAY_NAME_CHARS * 4);
        name
    }
}

impl ProcessSource for Widest {
    fn status_text(&self) -> &str {
        FAKE_STATUS_TEXT
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let template = FakeProcessSource.snapshot().records[0].key.clone();
        let name = Self::name();
        let records = (0..self.rows)
            .map(|index| {
                let pid = self.first_pid + index;
                ProcessRecord {
                    state: srui_process_explorer::source::STATE_NOT_COLLECTED,
                    kind: srui_process_explorer::source::KIND_NOT_COLLECTED,
                    lineage: srui_process_explorer::source::Lineage::NOT_COLLECTED,
                    owner: srui_process_explorer::source::OWNER_NOT_COLLECTED,
                    key: ProcessKey {
                        pid: Observed::Known(pid),
                        creation: CreationToken::Opaque(format!("widest-{pid}")),
                        thread: None,
                        ..template.clone()
                    },
                    display_name: name.clone(),
                    // Unread: the widest cell a metric can publish, which is
                    // what a widest-row fixture must carry.
                    resident: Observed::Missing(MissingReason::Unavailable),
                    cpu: CpuUsage::Missing(MissingReason::Unavailable),
                }
            })
            .collect();
        ProcessSnapshot {
            source: SourceId(FakeProcessSource::SOURCE.into()),
            sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH + Duration::from_secs(1)),
            records,
            vanished: 0,
            threads: srui_process_explorer::source::ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: SystemSample::not_provided(),
        }
    }
}

/// The bytes each transaction committed since `revision` occupies, measured by
/// the protocol's own encoder — exactly the quantity `SruiCodec` compares
/// against the frame limit before writing a frame (§26).
fn frames_since(session: &Session, revision: u64) -> Vec<usize> {
    session
        .collect_replayed_transactions(revision)
        .expect("the journal holds this run")
        .into_iter()
        .map(|transaction| {
            srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                msg: Some(srui_protocol::srui_message::Msg::Transaction(transaction)),
            })
        })
        .collect()
}

/// The bytes a fresh client's catch-up snapshot of this session occupies,
/// taken from the real attach path a client uses — `bootstrap_fresh_client`,
/// which exports the snapshot `sessiond` would actually send (§18) — and
/// measured with the protocol's own encoder, the quantity `SruiCodec` compares
/// against the frame limit before writing it (§26).
fn snapshot_frame_bytes(session: &Session) -> usize {
    let hello = srui_protocol::ClientHello {
        core_version: "0.5.0".to_string(),
        profiles: vec!["org.srui.standard-widgets/1".to_string()],
        limits: None,
        client_instance_id: vec![1, 2, 3],
        client_metadata: Default::default(),
        known_resource_hashes: vec![],
    };
    let snapshot = session
        .bootstrap_fresh_client(&hello)
        .expect("a fresh client attaches")
        .snapshot
        .expect("a populated session sends a catch-up snapshot");
    srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
        msg: Some(srui_protocol::srui_message::Msg::Transaction(snapshot)),
    })
}

/// A collection that would not fit in one catch-up snapshot frame is published
/// truncated, and says so.
///
/// Splitting the live mutations is not enough: `export_snapshot_transaction`
/// puts every cached range of the model into one transaction and checks only
/// its operation count, so a model larger than one frame is refused by
/// `SruiCodec` for every fresh client and every resync — nobody can attach at
/// all. The rows that do not fit are therefore never published.
#[test]
fn a_collection_larger_than_one_snapshot_frame_is_published_truncated() {
    let session = Session::mint();
    let rows = 34_000;
    let (mut view, _) = start_from_source(&session, &mut Widest { rows, first_pid: 1 }).unwrap();

    // The authoritative check first: the snapshot a fresh client is really sent.
    let frame = snapshot_frame_bytes(&session);
    assert!(
        frame <= DEFAULT_MAX_FRAME_SIZE,
        "a catch-up snapshot of {frame} bytes exceeds the {DEFAULT_MAX_FRAME_SIZE}-byte frame \
         limit and would be refused for every client that attaches"
    );
    assert!(
        frame > 13 * 1024 * 1024,
        "the collection must really approach the ceiling, not be trivially small; it was \
         {frame} bytes"
    );

    let first = published(&session);
    assert!(
        first.len() < rows as usize,
        "34,000 widest rows cannot fit one frame; {} were published",
        first.len()
    );
    assert!(
        first.len() > 20_000,
        "the ceiling must cost only what it has to; {} rows were published",
        first.len()
    );
    let dropped = rows as usize - first.len();
    assert_eq!(
        status_text(&session),
        format!("{FAKE_STATUS_TEXT} · {dropped} rows beyond the publishable size limit"),
        "the truncation is stated in counts and fixed wording only"
    );
    // The rows kept are the leading ones of the order the source publishes.
    assert_eq!(
        names(&first)
            .iter()
            .map(|(pid, _)| *pid)
            .collect::<Vec<u64>>(),
        (1..=first.len() as u64).collect::<Vec<u64>>()
    );
    assert_shell_intact(&session);

    // Stability: the same oversized snapshot publishes nothing and moves no row.
    for _ in 0..3 {
        let outcome = view
            .refresh(&session, &mut Widest { rows, first_pid: 1 })
            .unwrap();
        assert!(!outcome.published(), "{outcome:?}");
        assert_eq!(outcome.truncated, dropped);
        assert_eq!(published(&session), first, "no row may churn in or out");
    }
}

/// A scan that fails over a collection already sitting at the snapshot ceiling
/// deletes nothing, however long its failure makes the status (PX-004 review
/// round 7).
///
/// The regression: the status travels in the same catch-up snapshot as the rows,
/// so it is charged against that frame before they are. Charging *this tick's*
/// text meant that a rejected or unlistable scan — whose status is the longest
/// this app emits, carrying the failure, the retained-row clause and every
/// degradation the scan reports — shrank the row budget and truncated the
/// target, and the ensuing diff deleted last-known rows that no scan had said
/// were gone. The reserve is fixed now, and a refresh that confirmed nothing
/// plans no row mutation at all.
#[test]
fn a_failed_scan_at_the_snapshot_ceiling_deletes_no_row_however_long_its_status() {
    let session = Session::mint();
    let rows = 34_000;
    let (mut view, _) = start_from_source(&session, &mut Widest { rows, first_pid: 1 }).unwrap();
    let before = published(&session);
    let dropped = rows as usize - before.len();
    assert!(
        dropped > 0 && before.len() > 20_000,
        "the collection must really sit at the ceiling; {} rows were published",
        before.len()
    );
    let settled_status = status_text(&session);

    // A million entries listed past the record bound, none of them nameable:
    // the widest count and the most degraded ledger one scan can report.
    let overloaded_ledger = || {
        let mut capped = CappedRecords::with_limit(0);
        for _ in 0..1_000_000u32 {
            capped.record(0);
        }
        capped
    };
    let identity_lost = || EnumerationIssue {
        scope: IssueScope::BootIdentity,
        reason: MissingReason::Denied,
        detail: "sys/kernel/random/boot_id: Permission denied (os error 13)".into(),
    };
    // The process list itself could not be read.
    let unlistable = || {
        let mut snapshot = Widest {
            rows: 0,
            first_pid: 1,
        }
        .snapshot();
        snapshot.capped = overloaded_ledger();
        snapshot.completeness = Completeness::from_scan(
            SkippedRecords::unenumerable(),
            vec![
                EnumerationIssue {
                    scope: IssueScope::Root,
                    reason: MissingReason::Denied,
                    detail: "/proc: Permission denied (os error 13)".into(),
                },
                identity_lost(),
            ],
        );
        snapshot
    };
    // The records were read and this app refuses to identify them.
    let rejected = || {
        let mut snapshot = Widest {
            rows: 2,
            first_pid: 1,
        }
        .snapshot();
        snapshot.records[1].key = snapshot.records[0].key.clone();
        snapshot.capped = overloaded_ledger();
        let mut skipped = SkippedRecords::with_limit(0);
        skipped.unnamed();
        snapshot.completeness = Completeness::from_scan(
            skipped,
            vec![
                EnumerationIssue {
                    scope: IssueScope::Entry,
                    reason: MissingReason::Unavailable,
                    detail: "directory entry: Input/output error (os error 5)".into(),
                },
                identity_lost(),
            ],
        );
        snapshot
    };

    for (name, build) in [
        ("unlistable", &unlistable as &dyn Fn() -> ProcessSnapshot),
        ("rejected", &rejected),
    ] {
        let revision = session.current_revision();
        let outcome = view.apply(&session, FAKE_STATUS_TEXT, &build()).unwrap();
        assert_eq!(
            (outcome.deleted, outcome.inserted, outcome.updated),
            (0, 0, 0),
            "{name}: a failed scan is not evidence that any process ended"
        );
        assert_eq!(
            (outcome.evicted, outcome.truncated),
            (0, 0),
            "{name}: a refresh that publishes no row evicts and truncates none"
        );
        assert_eq!(outcome.retained, before.len());
        assert_eq!(
            published(&session),
            before,
            "{name}: every row keeps its identity, its value and its place"
        );
        let ops = operations_since(&session, revision);
        assert!(
            ops.iter().all(is_scalar_shell_property),
            "{name}: an error-only refresh must plan no row mutation: {ops:?}"
        );
        // And the freshness line says the collector failed, over the sample
        // the rows were chosen under (PX-007).
        let freshness = summary_text(&session, FRESHNESS_TEXT);
        assert!(
            freshness.starts_with("Collector error: ")
                && freshness.contains("last successful sample: 1970-01-01 00:00:01 UTC"),
            "{name}: {freshness}"
        );
        // The status really did carry every clause it can, each stating its own
        // count, and none of it is a process's own text.
        let status = status_text(&session);
        for clause in [
            "incomplete scan",
            "1000000 beyond the record limit",
            "host identity incomplete",
            "retained from an earlier scan",
        ] {
            assert!(status.contains(clause), "{name}: {status}");
        }
        assert!(
            status.len() > settled_status.len() + 100,
            "{name}: this status must really be far longer than the one the rows were chosen \
             under; it was {} bytes against {}",
            status.len(),
            settled_status.len()
        );
    }

    // Recovery converges: the same host scanned successfully again publishes
    // nothing but the status it started with and the freshness line's text and
    // role (PX-007): the same sample time, no longer marked as an error.
    let revision = session.current_revision();
    let outcome = view
        .refresh(&session, &mut Widest { rows, first_pid: 1 })
        .unwrap();
    assert_eq!(
        (outcome.inserted, outcome.deleted, outcome.updated),
        (0, 0, 0),
        "recovery moves no row"
    );
    assert_eq!(outcome.truncated, dropped);
    assert_eq!(published(&session), before);
    assert_eq!(status_text(&session), settled_status);
    assert_eq!(
        operations_since(&session, revision),
        vec![
            Operation::set_property(STATUS, TEXT, settled_status.clone()),
            Operation::set_property(FRESHNESS_TEXT, ROLE, EnumToken::from(TextRole::Status)),
            Operation::set_property(
                FRESHNESS_TEXT,
                TEXT,
                "Last successful sample: 1970-01-01 00:00:01 UTC (server clock) · source: \
                 fake-processes-v1"
            ),
        ]
    );
    assert_shell_intact(&session);
}

/// A collection that fits is published whole: the ceiling costs a large but
/// deliverable model nothing, and adds no clause to the status.
///
/// The row count tracks how wide a row is. PX-005 added the resident cell and
/// PX-006 the CPU cell, so the largest collection that still fits one frame is
/// smaller than it was — which is the ceiling working, not a regression.
/// PX-073-G01: the host dashboard's reserves (`DASHBOARD_RESERVE_BYTES` and
/// `HISTORY_RESERVE_BYTES`, 1,600 KiB) come out of the row ceiling only once
/// the dashboard is installed (`--dashboard`). The same widest rows that fit
/// whole without it are cut to the lower ceiling at the next sample after it
/// is installed, the status says how many were left out, and a fresh client's
/// snapshot still fits one frame with the dashboard in it.
#[test]
fn the_dashboard_reserves_lower_the_ceiling_only_once_installed() {
    let session = Session::mint();
    let rows = 25_000;
    let mut source = Widest { rows, first_pid: 1 };
    let (mut view, _) = start_from_source(&session, &mut source).unwrap();
    assert_eq!(
        published(&session).len(),
        rows as usize,
        "no dashboard, no lower ceiling"
    );
    view.install_dashboard(&session).unwrap();
    let outcome = view.refresh(&session, &mut source).unwrap();
    let kept = published(&session).len();
    println!("PX-073-G01 widest-row ceiling with the dashboard: {kept} rows");
    // 22,659 before every row had the place of a recording mark (PX-073-G20).
    assert_eq!(kept, 22_420);
    assert_eq!(outcome.truncated, rows as usize - kept);
    assert!(
        status_text(&session).contains(&format!("{} ", rows as usize - kept)),
        "{}",
        status_text(&session)
    );
    let frame = snapshot_frame_bytes(&session);
    assert!(frame <= DEFAULT_MAX_FRAME_SIZE, "{frame}");
}

/// PX-093: the alerts list's reserve (`ALERTS_VIEW_RESERVE_BYTES`) comes out
/// of the row ceiling only once the list is installed (`--alert-rule`): past
/// the ceiling, the widest rows are cut to a lower one at the next sample
/// after it, by about the reserve's worth of rows, and a fresh client's
/// snapshot still fits one frame.
#[test]
fn the_alerts_reserve_lowers_the_ceiling_only_once_installed() {
    let rows = 30_000;
    let ceiling = |alerts: bool| {
        let session = Session::mint();
        let mut source = Widest { rows, first_pid: 1 };
        let (mut view, _) = start_from_source(&session, &mut source).unwrap();
        if alerts {
            view.install_alerts(
                &session,
                srui_process_explorer::alerts::parse_rules(["scope=host,metric=cpu,above=50"])
                    .unwrap(),
            )
            .unwrap();
        }
        let outcome = view.refresh(&session, &mut source).unwrap();
        let kept = published(&session).len();
        assert_eq!(outcome.truncated, rows as usize - kept);
        let frame = snapshot_frame_bytes(&session);
        assert!(frame <= DEFAULT_MAX_FRAME_SIZE, "{frame}");
        kept
    };
    let (without, with) = (ceiling(false), ceiling(true));
    println!("PX-093 widest-row ceiling: {without} rows without the alerts list, {with} with it");
    assert!(with < without, "the reserve is charged");
    let reserve = srui_process_explorer::refresh::ALERTS_VIEW_RESERVE_BYTES;
    let row = DEFAULT_MAX_FRAME_SIZE / without;
    assert!(
        without - with <= reserve / row + 2,
        "about the reserve's worth: {without} - {with}"
    );
}

#[test]
fn the_explanations_reserve_lowers_the_ceiling_only_once_installed() {
    let rows = 30_000;
    let ceiling = |explanations: bool| {
        let session = Session::mint();
        let mut source = Widest { rows, first_pid: 1 };
        let (mut view, _) = start_from_source(&session, &mut source).unwrap();
        view.enable_history(
            &session,
            srui_process_explorer::history::HistoryConfig::default(),
        )
        .unwrap();
        if explanations {
            view.install_explanations(&session, true).unwrap();
        }
        let outcome = view.refresh(&session, &mut source).unwrap();
        let kept = published(&session).len();
        assert_eq!(outcome.truncated, rows as usize - kept);
        let frame = snapshot_frame_bytes(&session);
        assert!(frame <= DEFAULT_MAX_FRAME_SIZE, "{frame}");
        kept
    };
    let (without, with) = (ceiling(false), ceiling(true));
    println!(
        "PX-096 widest-row ceiling: {without} rows without the explanations view, {with} with it"
    );
    assert!(with < without, "the reserve is charged");
    let reserve = srui_process_explorer::refresh::EXPLAIN_VIEW_RESERVE_BYTES;
    let row = DEFAULT_MAX_FRAME_SIZE / without;
    assert!(
        without - with <= reserve / row + 2,
        "about the reserve's worth: {without} - {with}"
    );
}

#[test]
fn a_collection_just_inside_the_snapshot_frame_is_published_whole() {
    let session = Session::mint();
    let rows = 25_000;
    start_from_source(&session, &mut Widest { rows, first_pid: 1 }).unwrap();

    assert_eq!(published(&session).len(), rows as usize);
    assert_eq!(status_text(&session), FAKE_STATUS_TEXT);
    let frame = snapshot_frame_bytes(&session);
    assert!(
        frame <= DEFAULT_MAX_FRAME_SIZE,
        "{frame} exceeds the frame limit"
    );
    assert!(
        frame > 13 * 1024 * 1024,
        "this collection must really approach the ceiling; it was {frame} bytes"
    );
}

/// A refresh whose payload exceeds the §26 frame limit commits as consecutive
/// transactions, every one of them a frame a conforming decoder accepts.
///
/// Chunking by operation count alone is not enough: these rows need only four
/// `MODEL_INSERT` operations, far inside the 10,000-operation bound, and still
/// carry a frame's worth of payload. Committing them as one transaction would
/// advance the server's revision and then have the codec refuse the frame,
/// detaching the client from a server that has already moved on — and the next
/// identical tick would diff clean and republish nothing.
#[test]
fn a_refresh_beyond_the_frame_bound_commits_as_frames_a_client_accepts() {
    let session = Session::mint();
    let max_ops = session.with_store(|store| store.limits().max_transaction_operations);
    // Rows that all vanish in the refresh below, so the deletions this refresh
    // plans must still precede its insertions across a size-driven split.
    // Their deletions are what carries the plan past one frame: the inserted
    // rows alone fill the row budget, which every fixed shell reserve
    // (PX-014's command line among them) keeps below a frame, so there must be
    // more deletion bytes than all the reserves together. PX-055's disk
    // activity reserve (128 KiB) raised this from 8,000: 19,500 no longer
    // carries the plan past a frame, 20,000 does. PX-056's network activity
    // reserve (32 KiB) raised it again: 22,500 no longer does, 23,000 does.
    // lc-debt: deleting 23,000 rows by item ID is quadratic in the store
    // (`Model::delete_items` shifts every cached index per ID), so this test
    // takes about 4 minutes; upgrade path: a store delete that removes a
    // batch of IDs in one pass (or a planner that deletes contiguous runs by
    // range), after which the row count needs no change.
    let vanishing = 23_000;
    let (mut view, _) = start_from_source(
        &session,
        &mut Widest {
            rows: vanishing,
            first_pid: 900_000,
        },
    )
    .unwrap();
    assert_eq!(published(&session).len(), vanishing as usize);

    let revision = session.current_revision();
    // 34,000 rows of 512 name bytes each, in four operations. The published
    // collection is bounded to one snapshot frame, so not all of them are
    // published; replacing 4,000 rows with as many as do fit still carries more
    // than one frame of payload, which only a size bound can split.
    let rows = 34_000;
    let outcome = view
        .refresh(&session, &mut Widest { rows, first_pid: 1 })
        .unwrap();
    let published_rows = published(&session).len();
    assert!(published_rows < rows as usize && published_rows > 20_000);
    assert_eq!(outcome.inserted, published_rows);
    assert_eq!(outcome.truncated, rows as usize - published_rows);
    assert_eq!(outcome.deleted, vanishing as usize);
    assert_shell_intact(&session);

    let operations = operations_since(&session, revision);
    assert!(
        operations.len() <= max_ops,
        "this refresh fits the operation bound in {} operations, so only a size \
         bound can split it",
        operations.len()
    );
    // The status changed — this refresh truncates — and so did the summary's
    // process count (PX-007), so those scalar properties lead the plan, the
    // status first, ahead of the deletions, and every deletion still precedes
    // every insertion.
    assert!(matches!(
        operations[0],
        Operation::SetProperty {
            id: STATUS,
            property: TEXT,
            ..
        }
    ));
    let first_row_operation = operations
        .iter()
        .position(|op| !is_scalar_shell_property(op))
        .expect("the refresh mutates rows");
    assert!(matches!(
        operations[first_row_operation],
        Operation::ModelDelete { .. }
    ));
    let first_insert = operations
        .iter()
        .position(|op| matches!(op, Operation::ModelInsert { .. }))
        .expect("the refresh inserts rows");
    assert!(
        operations[first_row_operation..first_insert]
            .iter()
            .all(|op| matches!(op, Operation::ModelDelete { .. })),
        "every deletion must precede every insertion, so an insertion index is final"
    );

    let frames = frames_since(&session, revision);
    assert_eq!(
        frames.len(),
        outcome.transactions,
        "every committed transaction is in the journal"
    );
    for frame in &frames {
        assert!(
            *frame <= DEFAULT_MAX_FRAME_SIZE,
            "a committed transaction of {frame} bytes exceeds the {DEFAULT_MAX_FRAME_SIZE}-byte \
             frame limit and would be refused on delivery"
        );
    }
    // The published collection is itself bounded to one snapshot frame now, so
    // a refresh that rebuilds it whole cannot exceed one frame in *encoded*
    // bytes any more: it exceeds the planner's deliberately conservative upper
    // bound, which is what splits it here. That the split is driven by size and
    // not by operation count is asserted above; that a plan is split by a
    // ceiling its real encoding would cross is asserted on the real encoder in
    // `a_plan_too_large_for_one_frame_commits_as_several` (src/refresh.rs).
    assert!(
        frames.iter().sum::<usize>() > 13 * 1024 * 1024,
        "this refresh must really be near the ceiling, not a small one no bound \
         could have split; it carried {} bytes",
        frames.iter().sum::<usize>()
    );
    assert!(
        outcome.transactions > 1,
        "this refresh cannot fit in one frame"
    );
    // And the collection it left behind is one a fresh client can be sent.
    assert!(snapshot_frame_bytes(&session) <= DEFAULT_MAX_FRAME_SIZE);

    // An identical tick still publishes nothing.
    let outcome = view
        .refresh(&session, &mut Widest { rows, first_pid: 1 })
        .unwrap();
    assert!(!outcome.published(), "{outcome:?}");
}

/// A refresh that fits in one frame is not split: the size bound costs a large
/// but deliverable refresh nothing.
#[test]
fn a_refresh_just_inside_the_frame_bound_still_commits_as_one_transaction() {
    let session = Session::mint();
    let (mut view, _) = start_from_source(
        &session,
        &mut Widest {
            rows: 1,
            first_pid: 900_000,
        },
    )
    .unwrap();

    let revision = session.current_revision();
    // Chosen so the planner's own upper bound on this refresh stays under the
    // ceiling; the frame it really encodes to is asserted below. It tracks the
    // width of a row, so a ticket that adds a column lowers it (PX-005 added the
    // resident cell and PX-006 the CPU cell, which is why this is no longer
    // 27,000 or 26,000).
    let rows = 25_000;
    let outcome = view
        .refresh(&session, &mut Widest { rows, first_pid: 1 })
        .unwrap();
    assert_eq!(outcome.inserted, rows as usize);
    assert_eq!(
        outcome.truncated, 0,
        "a collection that fits must be published whole"
    );
    assert_eq!(
        outcome.transactions, 1,
        "a refresh that fits in one frame must not be split"
    );

    let frames = frames_since(&session, revision);
    assert_eq!(frames.len(), 1);
    assert!(
        frames[0] <= DEFAULT_MAX_FRAME_SIZE,
        "{} exceeds the frame limit",
        frames[0]
    );
    assert!(
        frames[0] > 13 * 1024 * 1024,
        "this refresh must really approach the ceiling, not be a trivially small \
         one that no bound could have split; it was {} bytes",
        frames[0]
    );
}

/// A single refresh larger than the §26 transaction bound is still published
/// whole, and the view keeps reporting exactly what the store holds.
#[test]
fn a_refresh_beyond_the_transaction_bound_is_published_whole() {
    struct Interleaved {
        stride: u32,
        rows: u32,
    }
    impl ProcessSource for Interleaved {
        fn status_text(&self) -> &str {
            FAKE_STATUS_TEXT
        }

        fn snapshot(&mut self) -> ProcessSnapshot {
            let template = FakeProcessSource.snapshot().records[0].key.clone();
            let records = (0..self.rows)
                .filter(|index| index % self.stride == 0)
                .map(|index| ProcessRecord {
                    state: srui_process_explorer::source::STATE_NOT_COLLECTED,
                    kind: srui_process_explorer::source::KIND_NOT_COLLECTED,
                    lineage: srui_process_explorer::source::Lineage::NOT_COLLECTED,
                    owner: srui_process_explorer::source::OWNER_NOT_COLLECTED,
                    key: ProcessKey {
                        pid: Observed::Known(index + 1),
                        creation: CreationToken::Opaque(format!("interleaved-{index}")),
                        thread: None,
                        ..template.clone()
                    },
                    display_name: "worker".into(),
                    resident: Observed::Known(4096),
                    cpu: CpuUsage::WarmingUp,
                })
                .collect();
            ProcessSnapshot {
                source: SourceId(FakeProcessSource::SOURCE.into()),
                sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH + Duration::from_secs(1)),
                records,
                vanished: 0,
                threads: srui_process_explorer::source::ThreadScan::NotProvided,
                capped: CappedRecords::none(),
                completeness: Completeness::Complete,
                system: SystemSample::not_provided(),
            }
        }
    }
    let session = Session::mint();
    let max_ops = session.with_store(|store| store.limits().max_transaction_operations);
    let rows = (max_ops as u32 + 2) * 2;
    // Every second row is new, so no two insertions are adjacent and the
    // refresh needs more operations than one transaction may carry.
    let (mut view, _) = start_from_source(&session, &mut Interleaved { stride: 2, rows }).unwrap();
    let half = published(&session).len();
    assert_eq!(half, (rows / 2) as usize);
    assert_eq!(
        session.current_revision(),
        1,
        "the first publication is one transaction whatever its size"
    );

    let revision = session.current_revision();
    let outcome = view
        .refresh(&session, &mut Interleaved { stride: 1, rows })
        .unwrap();
    assert_eq!(outcome.inserted, half);
    assert!(
        outcome.transactions > 1,
        "this refresh cannot fit in one transaction"
    );
    assert_eq!(
        session.current_revision(),
        revision + outcome.transactions as u64
    );
    let after = published(&session);
    assert_eq!(after.len(), rows as usize);
    assert_eq!(
        names(&after)
            .iter()
            .map(|(pid, _)| *pid)
            .collect::<Vec<u64>>(),
        (1..=u64::from(rows)).collect::<Vec<u64>>()
    );
    assert_shell_intact(&session);
    // Every operation of that refresh stayed inside the per-operation bound.
    let model: Model = session.with_store(|store| store.get_model(MODEL).cloned().unwrap());
    assert_eq!(model.id_to_index.len(), rows as usize);
    let ids: HashMap<ItemId, u64> = model.id_to_index.clone();
    assert_eq!(ids.len(), model.items.len());
}

#[test]
fn the_published_status_names_only_what_happened() {
    let mut source = ScriptedFakeSource::default();
    let snapshot = source.snapshot();
    assert_eq!(
        refresh_status(
            ScriptedFakeSource::STATUS_TEXT,
            &snapshot,
            &RefreshCounts::default()
        ),
        ScriptedFakeSource::STATUS_TEXT,
        "a complete scan of a healthy host says nothing extra"
    );
}
