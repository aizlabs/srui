//! The retained metrics profile `io.github.aizlabs.srui.metrics/1` in a real session (PX-072;
//! PX-071 spec 3.2, 5.3, 7.3, 8, 13; D1 §11.1, §15, §18).
//!
//! - N1 at registration, and fixture 06's negotiation table against real handshakes.
//! - Reconnect: the snapshot carries every profile model in the fill form (`CREATE_MODEL` with
//!   its count, then `MODEL_RESET_RANGE` with `total_count` 0) that a capable replica accepts,
//!   and `RESUME_OK` replays the appends.
//! - A base client that does not negotiate the profile receives, over the real codec, a valid
//!   Standard Widget fallback subtree and keeps it current from live transactions.
//! - Wire traffic follows reads, not a cadence: ticks without a read send nothing, and identical
//!   and changing samples cost the same frames and bytes.

use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use prost::Message;
use serde_json::Value as Json;
use tokio::io::duplex;
use tokio_util::codec::{FramedRead, FramedWrite};
use tokio_util::sync::CancellationToken;

use srui_protocol::{srui_message, ClientHello, SruiCodec, SruiMessage};
use srui_sdk::metrics::{
    metrics_profile_v1, AxisSpec, GapReason, GraphIds, GraphSpec, MetricsNamespace, MetricsProfile,
    Reading, Recorded, SampleKind, SeriesAxis, SeriesGraph, SeriesId, SeriesSpec, SessionLedger,
    TransactionCheck, Unit, METRICS_PROFILE_URI,
};
use srui_sdk::Surface;
use srui_semantic_tree::{
    CapabilitySet, ModelId, NodeId, Operation, Profile, PropertyRef, SemanticStore,
    ServerCapabilities, Transaction, TypeRef, Value,
};
use srui_sessiond::{handle_connection, Session, SessionError};

const STANDARD: &str = "org.srui.standard-widgets/1";
const EPOCH: u64 = 1_800_000_000_000;

fn hello(profiles: &[&str]) -> ClientHello {
    ClientHello {
        core_version: "0.5.0".to_string(),
        profiles: profiles.iter().map(|p| p.to_string()).collect(),
        limits: None,
        client_instance_id: b"metrics-profile-test".to_vec(),
        client_metadata: Default::default(),
        known_resource_hashes: vec![],
    }
}

fn n1(result: Result<u32, SessionError>) -> bool {
    matches!(result, Err(SessionError::InvalidInput(reason)) if reason.contains("metrics_profile_violation:N1"))
}

// ---------------------------------------------------------------------------------------------
// N1 and fixture 06
// ---------------------------------------------------------------------------------------------

#[test]
fn n1_one_optional_major_per_session_and_other_profiles_are_unaffected() {
    let session = Session::new("metrics-n1");
    let ns = session.register_metrics_profile().expect("register /1");
    assert_ne!(ns.id(), 0);
    assert_eq!(session.register_metrics_profile().expect("idempotent"), ns);
    let v2 = Profile::parse("io.github.aizlabs.srui.metrics/2").unwrap();
    assert!(n1(session.register_optional_extension_profile(v2.clone())));

    let session = Session::new("metrics-n1-v2-first");
    session
        .register_optional_extension_profile(v2)
        .expect("/2 alone is one major");
    assert!(n1(
        session.register_optional_extension_profile(metrics_profile_v1())
    ));

    for required in [
        "io.github.aizlabs.srui.metrics/1",
        "io.github.aizlabs.srui.metrics/2",
    ] {
        let session = Session::with_capabilities(
            "metrics-n1-required",
            ServerCapabilities::new(
                CapabilitySet::from_str_slice(&[STANDARD, required]).unwrap(),
                CapabilitySet::new(),
            ),
        );
        assert!(
            n1(session.register_optional_extension_profile(metrics_profile_v1())),
            "{required}"
        );
    }

    // Generic registration semantics for every other profile are unchanged: two majors of an
    // unrelated profile still register independently.
    let session = Session::new("metrics-n1-unrelated");
    let a = session
        .register_optional_extension_profile(Profile::parse("org.example.diff/1").unwrap())
        .unwrap();
    let b = session
        .register_optional_extension_profile(Profile::parse("org.example.diff/2").unwrap())
        .unwrap();
    assert_ne!(a, b);
}

fn fixture(name: &str) -> Json {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../apps/srtop/srui-process-explorer-plan/docs/process-explorer/design/metrics-profile-fixtures/{name}"
    ));
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

fn strings(json: &Json) -> Vec<String> {
    json.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

/// Builds the server a scenario describes and runs a real handshake (fixture notation, spec 12).
fn negotiate(scenario: &Json) -> String {
    let required = strings(&scenario["server_required"]);
    let optional = strings(&scenario["server_optional"]);
    let mapped: Vec<(String, u32)> = scenario["extension_namespaces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["namespace_id"].as_u64() != Some(0))
        .map(|m| {
            (
                m["extension_uri"].as_str().unwrap().to_string(),
                m["namespace_id"].as_u64().unwrap() as u32,
            )
        })
        .collect();
    let required_refs: Vec<&str> = required.iter().map(String::as_str).collect();
    // A profile advertised without a mapping is put into the capabilities directly; one with a
    // mapping goes through registration, which is the only way to obtain a mapping.
    let unmapped: Vec<&str> = optional
        .iter()
        .filter(|p| !mapped.iter().any(|(uri, _)| uri == *p))
        .map(String::as_str)
        .collect();
    let session = Session::with_capabilities(
        "metrics-negotiation",
        ServerCapabilities::new(
            CapabilitySet::from_str_slice(&required_refs).unwrap(),
            CapabilitySet::from_str_slice(&unmapped).unwrap(),
        ),
    );
    let mut to_register: Vec<(String, u32)> = mapped.clone();
    to_register.sort_by_key(|(_, ns)| *ns);
    let mut padding = 0;
    for (uri, ns) in &to_register {
        // Occupy lower namespaces so the session assigns exactly the scenario's number.
        while session
            .extension_namespaces()
            .iter()
            .map(|m| m.namespace_id)
            .max()
            .unwrap_or(0)
            + 1
            < *ns
        {
            padding += 1;
            session
                .register_optional_extension_profile(
                    Profile::parse(&format!("org.example.padding{padding}/1")).unwrap(),
                )
                .unwrap();
        }
        match session.register_optional_extension_profile(Profile::parse(uri).unwrap()) {
            Ok(assigned) => assert_eq!(assigned, *ns, "{uri}"),
            Err(SessionError::InvalidInput(reason))
                if reason.contains("metrics_profile_violation:N1") =>
            {
                return "server_refuses:N1".to_string()
            }
            Err(other) => panic!("{uri}: {other:?}"),
        }
    }

    let offers = strings(&scenario["client_offers"]);
    let offer_refs: Vec<&str> = offers.iter().map(String::as_str).collect();
    let bootstrap = match session.bootstrap_fresh_client(&hello(&offer_refs)) {
        Ok(bootstrap) => bootstrap,
        Err(SessionError::InvalidConfiguration(reason))
            if reason.contains("has no extension namespace mapping") =>
        {
            return "handshake_fails:unmapped_profile".to_string()
        }
        Err(other) => panic!("handshake: {other:?}"),
    };
    // §15 intersection, computed as a client does from what the server advertised.
    let welcome = bootstrap.welcome;
    let active = welcome
        .required_profiles
        .iter()
        .any(|p| p == METRICS_PROFILE_URI)
        || (welcome
            .optional_profiles
            .iter()
            .any(|p| p == METRICS_PROFILE_URI)
            && offers.iter().any(|p| p == METRICS_PROFILE_URI));
    let mapping = welcome
        .extension_namespaces
        .iter()
        .find(|m| m.extension_uri == METRICS_PROFILE_URI)
        .map(|m| m.namespace_id);
    let implements = strings(&scenario["client_implements"])
        .iter()
        .any(|p| p == METRICS_PROFILE_URI);
    if active && implements && mapping.is_some() {
        let expected = mapped
            .iter()
            .find(|(uri, _)| uri == METRICS_PROFILE_URI)
            .map(|(_, ns)| *ns);
        assert_eq!(
            mapping, expected,
            "the client uses the session-assigned number"
        );
        "native".to_string()
    } else {
        "fallback".to_string()
    }
}

#[test]
fn fixture_negotiation_tables_hold_against_real_handshakes() {
    let mut checked = 0;
    for name in [
        "01-negotiated-cpu-graph.json",
        "06-profile-version-mismatch.json",
    ] {
        for scenario in fixture(name)["negotiation"].as_array().unwrap() {
            assert_eq!(
                negotiate(scenario),
                scenario["expect"].as_str().unwrap(),
                "{name}: {}",
                scenario["name"]
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 9, "PX-071 lists 9 negotiation rows");
}

// ---------------------------------------------------------------------------------------------
// A session publishing one graph
// ---------------------------------------------------------------------------------------------

struct Published {
    session: Arc<Session>,
    profile: MetricsProfile,
    graph: SeriesGraph,
    series: SeriesId,
}

impl Published {
    fn new(name: &str) -> Self {
        let session = Arc::new(Session::new(name));
        let profile = MetricsProfile::new(session.register_metrics_profile().unwrap());
        let (graph, series) = session
            .transaction(|ui| {
                Surface::builder(1).label("srtop").create(ui)?;
                profile.transaction(ui, |m| {
                    let graph = m.create_graph(GraphSpec {
                        parent: NodeId::new(1),
                        child_index: None,
                        ids: GraphIds::sequential(NodeId::new(10), NodeId::new(11), 100),
                        label: "CPU history".to_string(),
                        value_description: "CPU busy: warming up".to_string(),
                        fallback_label: "CPU history samples".to_string(),
                        epoch_unix_ms: EPOCH,
                        window_ms: 900_000,
                        primary_axis: AxisSpec::share(Unit::Percent, 100.0),
                        secondary_axis: None,
                        utc_offset_seconds: 0,
                    })?;
                    let series = m.add_series(
                        &graph,
                        SeriesSpec {
                            key: "host/cpu/busy".to_string(),
                            label: "CPU busy".to_string(),
                            axis: SeriesAxis::Primary,
                            kind: SampleKind::Interval,
                            interval_ms: 1000,
                            subject_key: "host".to_string(),
                            subject_label: "host".to_string(),
                            unit: Unit::Percent,
                            denominator: Some("of 8 logical CPUs".to_string()),
                        },
                    )?;
                    Ok((graph, series))
                })
            })
            .expect("graph");
        Self {
            session,
            profile,
            graph,
            series,
        }
    }

    fn server_samples(&self) -> Vec<(u64, Value)> {
        self.session
            .with_store(|store| held(store, self.graph.ids().slots[0]))
    }

    fn ns(&self) -> MetricsNamespace {
        self.profile.namespace()
    }

    /// One sampler tick: a transaction only when the read appends (spec 5.2).
    fn read(&self, offset_ms: u64, reading: Reading) -> Recorded {
        let recorded = self
            .session
            .with_store(|store| {
                self.profile
                    .classify_read(store, &self.graph, self.series, offset_ms, reading)
            })
            .expect("valid read");
        if recorded == Recorded::Appended {
            self.session
                .transaction(|ui| {
                    self.profile.transaction(ui, |m| {
                        m.record(&self.graph, self.series, offset_ms, reading)
                    })
                })
                .expect("record");
        }
        recorded
    }
}

fn held(store: &SemanticStore, id: ModelId) -> Vec<(u64, Value)> {
    store
        .get_model(id)
        .expect("model")
        .iter_cached_items()
        .map(|(_, item)| (item.item_id.get(), item.value.clone()))
        .collect()
}

fn semantic(wire: srui_protocol::Transaction) -> Transaction {
    Transaction::try_from(wire).expect("decodable transaction")
}

fn is_profile_model(ns: MetricsNamespace, store: &SemanticStore, id: ModelId) -> bool {
    store
        .get_model(id)
        .is_some_and(|m| m.model_type.namespace_id == ns.id())
}

#[test]
fn reconnect_snapshot_uses_the_fill_form_and_resume_replays_appends() {
    let published = Published::new("metrics-reconnect");
    published.read(0, Reading::Gap(GapReason::WarmingUp));
    for i in 1..70u64 {
        published.read(i * 1000, Reading::Sample((i % 100) as f64));
    }
    let ns = published.ns();

    let bootstrap = published
        .session
        .bootstrap_fresh_client(&hello(&[STANDARD, METRICS_PROFILE_URI]))
        .expect("capable client");
    let snapshot = semantic(
        bootstrap
            .snapshot
            .expect("populated session has a snapshot"),
    );
    let server = published.session.with_store(|s| s.clone_staging());
    for op in &snapshot.operations {
        if let Some(id) = op.model_id() {
            if is_profile_model(ns, &server, id) {
                match op {
                    Operation::CreateModel { .. } => {}
                    Operation::ModelResetRange {
                        total_count, items, ..
                    } => {
                        assert!(
                            total_count.unwrap_or(0) == 0 && !items.is_empty(),
                            "fill form"
                        );
                    }
                    other => panic!("snapshot profile op outside the fill form: {other:?}"),
                }
            }
        }
    }

    // A capable replica applies the snapshot under every profile rule.
    let mut replica = SemanticStore::new();
    let mut ledger = TransactionCheck::apply_all(
        &mut replica,
        ns,
        &SessionLedger::default(),
        &snapshot.operations,
    )
    .expect("the snapshot satisfies the profile");
    for id in published
        .graph
        .ids()
        .slots
        .iter()
        .chain([&published.graph.ids().fallback_model])
    {
        assert_eq!(held(&replica, *id), held(&server, *id), "model {id}");
    }
    let resumed_at = snapshot.new_revision.get();

    // While the client is away the server samples three more times; resume replays the appends.
    for i in 70..73u64 {
        published.read(i * 1000, Reading::Sample(50.0));
    }
    let replayed = published
        .session
        .collect_replayed_transactions(resumed_at)
        .expect("inside the journal window");
    assert_eq!(replayed.len(), 3, "one commit per read");
    for wire in replayed {
        let tx = semantic(wire);
        assert!(tx.operations.iter().any(|op| matches!(
            op,
            Operation::ModelInsert { id, .. } if *id == published.graph.ids().slots[0]
        )));
        assert!(!tx
            .operations
            .iter()
            .any(|op| matches!(op, Operation::ModelResetRange { .. })));
        ledger = TransactionCheck::apply_all(&mut replica, ns, &ledger, &tx.operations)
            .expect("replayed appends satisfy the profile");
    }
    let server = published.session.with_store(|s| s.clone_staging());
    for id in published
        .graph
        .ids()
        .slots
        .iter()
        .chain([&published.graph.ids().fallback_model])
    {
        assert_eq!(
            held(&replica, *id),
            held(&server, *id),
            "model {id} after replay"
        );
    }
    assert_eq!(held(&replica, published.graph.ids().slots[0]).len(), 73);
}

// ---------------------------------------------------------------------------------------------
// A base client over the real codec
// ---------------------------------------------------------------------------------------------

fn frame_bytes(tx: &srui_protocol::Transaction) -> usize {
    let message = SruiMessage {
        msg: Some(srui_message::Msg::Transaction(tx.clone())),
    };
    let len = message.encoded_len();
    prost::length_delimiter_len(len) + len
}

/// The §11.1 mount decision of a base client: every node outside namespace 0 mounts its one
/// fallback child, which must hold standard widgets only. Returns the graph's fallback rows.
fn mount_fallback(store: &SemanticStore, graph: NodeId) -> Vec<[String; 3]> {
    for node in store.iter_nodes() {
        if !node.node_type.is_standard() {
            assert_eq!(
                node.ordered_children.len(),
                1,
                "extension {} has its fallback",
                node.id
            );
            let mut stack = vec![node.ordered_children[0]];
            while let Some(id) = stack.pop() {
                let child = store.get_node(id).unwrap();
                assert!(
                    child.node_type.is_standard(),
                    "fallback holds standard widgets only"
                );
                stack.extend(child.ordered_children.iter().copied());
            }
        }
    }
    let table = store
        .get_node(store.get_node(graph).unwrap().ordered_children[0])
        .unwrap();
    assert_eq!(table.node_type, TypeRef::TABLE);
    assert_eq!(
        table.get_property(PropertyRef::COLUMNS),
        Some(&Value::List(vec![
            "Series".into(),
            "Time".into(),
            "Value".into()
        ]))
    );
    let model = store.get_model(table.model_ref().unwrap()).unwrap();
    assert_eq!(model.model_type, TypeRef::TABLE, "a standard Table model");
    assert_eq!(
        model.cached_item_count() as u64,
        model.item_count(),
        "complete"
    );
    model
        .iter_cached_items()
        .map(|(_, row)| match &row.value {
            Value::List(cells) => [0, 1, 2].map(|i| match &cells[i] {
                Value::String(s) => s.clone(),
                other => panic!("cell {other:?}"),
            }),
            other => panic!("row {other:?}"),
        })
        .collect()
}

async fn next_frame<R: tokio::io::AsyncRead + Unpin>(
    read: &mut FramedRead<R, SruiCodec>,
) -> SruiMessage {
    tokio::time::timeout(Duration::from_secs(2), read.next())
        .await
        .expect("frame in time")
        .expect("stream open")
        .expect("decodable frame")
}

#[tokio::test]
async fn a_base_client_mounts_a_valid_fallback_received_over_the_wire() {
    let published = Published::new("metrics-base-client");
    published.read(0, Reading::Gap(GapReason::WarmingUp));
    published.read(1000, Reading::Sample(12.5));
    published.read(2000, Reading::Gap(GapReason::CollectorError));

    let shutdown = CancellationToken::new();
    let (client_io, server_io) = duplex(1 << 20);
    let server_task = tokio::spawn(handle_connection(
        server_io,
        published.session.clone(),
        shutdown.clone(),
    ));
    let (read, write) = tokio::io::split(client_io);
    let mut read = FramedRead::new(read, SruiCodec::new());
    let mut write = FramedWrite::new(write, SruiCodec::new());
    write
        .send(SruiMessage {
            msg: Some(srui_message::Msg::ClientHello(hello(&[STANDARD]))),
        })
        .await
        .unwrap();
    let welcome = match next_frame(&mut read).await.msg {
        Some(srui_message::Msg::ServerWelcome(w)) => w,
        other => panic!("expected welcome, got {other:?}"),
    };
    // Advertised optional and mapped, but this client did not offer it: it is a base client.
    assert!(welcome
        .optional_profiles
        .iter()
        .any(|p| p == METRICS_PROFILE_URI));
    assert!(welcome
        .extension_namespaces
        .iter()
        .any(|m| m.extension_uri == METRICS_PROFILE_URI));

    let mut replica = SemanticStore::new();
    let snapshot = match next_frame(&mut read).await.msg {
        Some(srui_message::Msg::Transaction(tx)) => tx,
        other => panic!("expected snapshot, got {other:?}"),
    };
    for op in &semantic(snapshot).operations {
        op.apply(&mut replica)
            .expect("generic apply of the snapshot");
    }
    let rows = mount_fallback(&replica, published.graph.node());
    assert_eq!(
        rows,
        [
            ["CPU busy", "08:00:00", "warming up 1s"],
            ["CPU busy", "08:00:01", "12.5%"],
            ["CPU busy", "08:00:02", "error"],
        ]
        .map(|r| r.map(String::from))
    );

    // A live read reaches the base client as one transaction that keeps the fallback current.
    published.read(3000, Reading::Sample(37.4));
    let live = match next_frame(&mut read).await.msg {
        Some(srui_message::Msg::Transaction(tx)) => tx,
        other => panic!("expected live transaction, got {other:?}"),
    };
    for op in &semantic(live).operations {
        op.apply(&mut replica).expect("generic apply");
    }
    let rows = mount_fallback(&replica, published.graph.node());
    assert_eq!(rows[2][2], "error 1s", "the ended gap gains its duration");
    assert_eq!(rows[3], ["CPU busy", "08:00:03", "37.4%"].map(String::from));

    shutdown.cancel();
    drop(write);
    drop(read);
    let _ = server_task.await;
}

// ---------------------------------------------------------------------------------------------
// Traffic follows reads, not a cadence
// ---------------------------------------------------------------------------------------------

/// Drives a `tick_hz` tick (a client's animation cadence, which never reaches the server) for 10 s
/// with one read per second; returns (frames, bytes, suppressed repeats) committed during the run.
fn run_sampler(
    tick_hz: u64,
    values: impl Fn(u64) -> f64,
    repeat_reads: bool,
) -> (usize, usize, usize) {
    let published = Published::new("metrics-traffic");
    published.read(0, Reading::Gap(GapReason::WarmingUp));
    let start = published.session.current_revision();
    let mut suppressed = 0;
    for tick in 1..=10 * tick_hz {
        let now = tick * 1000 / tick_hz;
        if now.is_multiple_of(1000) {
            let reading = Reading::Sample(values(now / 1000));
            published.read(now, reading);
            if repeat_reads && published.read(now, reading) == Recorded::Suppressed {
                suppressed += 1;
            }
        }
    }
    let frames = published
        .session
        .collect_replayed_transactions(start)
        .unwrap();
    let bytes = frames.iter().map(frame_bytes).sum();
    (frames.len(), bytes, suppressed)
}

#[test]
fn wire_traffic_follows_sampled_reads_not_a_requested_cadence() {
    // Values with the same formatted width, so the fallback Value cell has the same length.
    let (identical_frames, identical_bytes, _) = run_sampler(60, |_| 12.5, false);
    let (changing_frames, changing_bytes, _) =
        run_sampler(60, |i| 10.0 + (i % 9) as f64 + 0.5, false);
    let (repeated_frames, repeated_bytes, suppressed) = run_sampler(60, |_| 12.5, true);
    // The same reads under a 1 Hz and a 120 Hz cadence: the cadence changes nothing on the wire.
    for hz in [1, 120] {
        assert_eq!(
            run_sampler(hz, |_| 12.5, false),
            (identical_frames, identical_bytes, 0),
            "{hz} Hz cadence"
        );
        println!("{hz} Hz: {identical_frames} frames {identical_bytes} B");
    }
    println!(
        "identical: {identical_frames} frames {identical_bytes} B; changing: {changing_frames} \
         frames {changing_bytes} B; repeated reads: {repeated_frames} frames {repeated_bytes} B \
         ({suppressed} suppressed)"
    );
    assert_eq!(
        identical_frames, 10,
        "600 ticks, 10 reads: one frame per read"
    );
    assert_eq!(changing_frames, identical_frames);
    assert_eq!(
        changing_bytes, identical_bytes,
        "bytes do not depend on whether values change"
    );
    assert_eq!(suppressed, 10);
    assert_eq!(
        (repeated_frames, repeated_bytes),
        (identical_frames, identical_bytes),
        "a read reported twice costs nothing"
    );
    // Per read: one sample append and one fallback row, inside the PX-071 7.3 per-sample budget
    // (typical 28 + 65 bytes, worst 157 with eviction) plus the transaction envelope.
    assert!(
        identical_bytes / identical_frames < 157 + 32,
        "{identical_bytes}"
    );
}

// ---------------------------------------------------------------------------------------------
// Fail-closed SDK path (verification round 1, probes B2 and B3)
// ---------------------------------------------------------------------------------------------

fn spec(key: &str, label: &str, unit: Unit) -> SeriesSpec {
    SeriesSpec {
        key: key.to_string(),
        label: label.to_string(),
        axis: SeriesAxis::Primary,
        kind: SampleKind::Interval,
        interval_ms: 1000,
        subject_key: "host".to_string(),
        subject_label: "host".to_string(),
        unit,
        denominator: None,
    }
}

#[test]
fn a_swallowed_profile_refusal_still_fails_the_session_transaction() {
    let published = Published::new("metrics-swallowed-refusal");
    let revision = published.session.current_revision();
    let descriptors = || {
        published.session.with_store(|s| {
            s.get_model(published.graph.ids().series_set)
                .unwrap()
                .item_count()
        })
    };
    let before = descriptors();
    // The closure ignores the D2 refusal (bytes on a percent axis) and returns Ok.
    let result = published.session.transaction(|ui| {
        let swallowed = published.profile.transaction(ui, |m| {
            m.add_series(&published.graph, spec("host/x", "X", Unit::Bytes))
        });
        assert!(swallowed.is_err());
        Ok(())
    });
    let error = result.expect_err("the refused profile transaction poisons the session one");
    assert!(
        error.to_string().contains("metrics_profile_violation:D2"),
        "{error}"
    );
    assert_eq!(published.session.current_revision(), revision);
    assert_eq!(
        descriptors(),
        before,
        "the staged descriptor never committed"
    );
    assert!(published
        .session
        .collect_replayed_transactions(revision)
        .unwrap()
        .is_empty());
    // The session is still usable: the next valid read commits as revision + 1.
    assert_eq!(
        published.read(1000, Reading::Sample(1.0)),
        Recorded::Appended
    );
    assert_eq!(published.session.current_revision(), revision + 1);
}

#[test]
fn raw_profile_operations_before_the_checked_closure_are_refused() {
    let published = Published::new("metrics-raw-before");
    published.read(0, Reading::Gap(GapReason::CollectorError));
    let revision = published.session.current_revision();
    let slot = published.graph.ids().slots[0];
    // Two consecutive stale gaps written raw (T4) would never pass through the check.
    let result = published.session.transaction(|ui| {
        for (index, offset) in [(1u64, 2000u64), (2, 3000)] {
            ui.apply_op(&Operation::ModelInsert {
                id: slot,
                index,
                items: vec![srui_semantic_tree::ModelItem::with_value(
                    offset,
                    Value::UnsignedInt(GapReason::Stale.code()),
                )],
            })?;
        }
        published.profile.transaction(ui, |_| Ok(()))
    });
    let error = result.expect_err("raw profile operations are refused");
    assert!(
        error
            .to_string()
            .contains("must be written through MetricsTxn"),
        "{error}"
    );
    assert_eq!(published.session.current_revision(), revision);
    assert_eq!(published.server_samples().len(), 1);

    // Non-profile operations before the closure are fine.
    published
        .session
        .transaction(|ui| {
            ui.apply_op(&Operation::set_property(
                NodeId::new(1),
                PropertyRef::LABEL,
                Value::from("srtop (renamed)"),
            ))?;
            published.profile.transaction(ui, |m| {
                m.record(
                    &published.graph,
                    published.series,
                    1000,
                    Reading::Sample(2.0),
                )
            })
        })
        .expect("standard operations before the closure are not profile content");
    assert_eq!(published.server_samples().len(), 2);
}

// ---------------------------------------------------------------------------------------------
// Verification round 2 regressions (probes P1, P6, P7; mutants V2, V3)
// ---------------------------------------------------------------------------------------------

#[test]
fn several_profile_closures_in_one_session_transaction_commit_together() {
    let published = Published::new("metrics-two-closures");
    let revision = published.session.current_revision();
    published
        .session
        .transaction(|ui| {
            published.profile.transaction(ui, |m| {
                m.record(
                    &published.graph,
                    published.series,
                    1000,
                    Reading::Sample(1.0),
                )
            })?;
            published.profile.transaction(ui, |m| {
                m.record(
                    &published.graph,
                    published.series,
                    2000,
                    Reading::Sample(2.0),
                )
            })
        })
        .expect("two panels' writers in one commit (spec 5.1)");
    assert_eq!(published.session.current_revision(), revision + 1);
    assert_eq!(published.server_samples().len(), 2);
}

#[test]
fn reading_the_ledger_inside_the_closure_does_not_deadlock() {
    let published = Arc::new(Published::new("metrics-ledger-inside"));
    let (done, wait) = std::sync::mpsc::channel();
    let worker = published.clone();
    std::thread::spawn(move || {
        let result = worker.session.transaction(|ui| {
            worker.profile.transaction(ui, |m| {
                let outer = worker.profile.ledger();
                Ok((outer, m.ledger().clone()))
            })
        });
        let _ = done.send(result.is_ok());
    });
    assert_eq!(
        wait.recv_timeout(Duration::from_secs(10)),
        Ok(true),
        "profile.ledger() inside the closure returns"
    );
}

#[test]
fn a_swallowed_after_operation_refusal_never_commits() {
    let published = Published::new("metrics-swallowed-after-op");
    published
        .session
        .transaction(|ui| {
            published.profile.transaction(ui, |m| {
                m.replace_series(
                    &published.graph,
                    published.series,
                    &(0..900u64)
                        .map(|i| (i * 1000, Reading::Sample(1.0)))
                        .collect::<Vec<_>>(),
                )
            })
        })
        .unwrap();
    let revision = published.session.current_revision();
    let slot = published.graph.ids().slots[0];
    let result = published.session.transaction(|ui| {
        let _ = published.profile.transaction(ui, |m| {
            let _ = m.apply(Operation::ModelInsert {
                id: slot,
                index: 900,
                items: vec![srui_semantic_tree::ModelItem::with_value(
                    900_000u64,
                    Value::Float64(1.0),
                )],
            });
            Ok(())
        });
        Ok(())
    });
    let error = result.expect_err("a T6 breach never commits");
    assert!(
        error.to_string().contains("metrics_profile_violation:T6"),
        "{error}"
    );
    assert_eq!(published.session.current_revision(), revision);
    assert_eq!(published.server_samples().len(), 900);
}

#[test]
fn raw_model_creation_or_graph_property_writes_before_the_closure_are_refused() {
    let published = Published::new("metrics-raw-kinds");
    let ns = published.ns();
    let raw: [Operation; 4] = [
        Operation::create_model(ModelId::new(900), ns.ty(4), 0),
        Operation::set_property(
            published.graph.node(),
            ns.prop(12),
            Value::UnsignedInt(EPOCH + 1),
        ),
        // A raw Gauge creation would skip the per-operation S4 count.
        Operation::create_node(
            NodeId::new(950),
            ns.ty(1),
            Some(NodeId::new(1)),
            None,
            [(PropertyRef::LABEL, Value::from("CPU"))],
        ),
        // A batch write of a standard property (model_ref, S3) on a profile node.
        Operation::BatchPropertySet {
            id: published.graph.node(),
            properties: vec![(
                PropertyRef::MODEL_REF,
                Value::UnsignedInt(published.graph.ids().series_set.get()),
            )],
        },
    ];
    for op in raw {
        let revision = published.session.current_revision();
        let result = published.session.transaction(|ui| {
            ui.apply_op(&op)?;
            published.profile.transaction(ui, |_| Ok(()))
        });
        let error = result.expect_err("raw profile operation refused");
        assert!(
            error
                .to_string()
                .contains("must be written through MetricsTxn"),
            "{op:?}: {error}"
        );
        assert_eq!(published.session.current_revision(), revision);
    }
}

// ---------------------------------------------------------------------------------------------
// Verification round 3 regressions (probes Q1, Q9; mutant M13)
// ---------------------------------------------------------------------------------------------

#[test]
fn a_raw_graph_property_write_is_refused_even_if_the_graph_is_then_deleted() {
    let published = Published::new("metrics-write-then-delete");
    let graph = published.graph.node();
    let set = published.graph.ids().series_set.get();
    for delete_after in [false, true] {
        let revision = published.session.current_revision();
        let result = published.session.transaction(|ui| {
            // A standard property (model_ref) on a SeriesGraph: S3 for a capable client.
            ui.apply_op(&Operation::set_property(
                graph,
                PropertyRef::MODEL_REF,
                Value::UnsignedInt(set),
            ))?;
            if delete_after {
                ui.apply_op(&Operation::delete_node(graph))?;
            }
            published.profile.transaction(ui, |_| Ok(()))
        });
        let error = result.expect_err("raw write on a profile node refused");
        assert!(
            error
                .to_string()
                .contains("must be written through MetricsTxn"),
            "delete_after={delete_after}: {error}"
        );
        assert_eq!(published.session.current_revision(), revision);
    }
    // A standard node created and deleted in the same transaction is provably not a profile node.
    published
        .session
        .transaction(|ui| {
            let temp = NodeId::new(900);
            ui.apply_op(&Operation::create_node(
                temp,
                TypeRef::TEXT,
                Some(NodeId::new(1)),
                None,
                [(PropertyRef::TEXT, Value::from("temp"))],
            ))?;
            ui.apply_op(&Operation::set_property(
                temp,
                PropertyRef::TEXT,
                Value::from("temp 2"),
            ))?;
            ui.apply_op(&Operation::delete_node(temp))?;
            published.profile.transaction(ui, |m| {
                m.record(
                    &published.graph,
                    published.series,
                    1000,
                    Reading::Sample(1.0),
                )
            })
        })
        .expect("standard operations are not profile content");
}

#[test]
fn a_panic_caught_inside_the_session_closure_never_commits_profile_operations() {
    let published = Published::new("metrics-caught-panic");
    let revision = published.session.current_revision();
    let unbound = published.graph.ids().slots[1];
    let mut re_raised = false;
    let result = published.session.transaction(|ui| {
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            published.profile.transaction(ui, |m| -> Result<(), _> {
                m.apply(Operation::ModelInsert {
                    id: unbound,
                    index: 0,
                    items: vec![srui_semantic_tree::ModelItem::with_value(
                        5000u64,
                        Value::Float64(1.0),
                    )],
                })?;
                panic!("collector bug");
            })
        }));
        // Observed outside the session closure: the panic is re-raised, not turned into an Err.
        re_raised = caught.is_err();
        Ok(())
    });
    assert!(re_raised, "the profile transaction re-raises the panic");
    let error = result.expect_err("the staged insert never commits");
    assert!(
        error
            .to_string()
            .contains("a metrics profile transaction panicked"),
        "{error}"
    );
    assert_eq!(published.session.current_revision(), revision);
    assert!(
        published
            .session
            .with_store(|s| s.get_model(unbound).unwrap().item_count())
            == 0
    );
}

/// Probe R6c: a raw write on a profile node, its deletion, and a swallowed CREATE_NODE of the same
/// id that failed to apply (the id was used, spec 6.2). The failed operation stays recorded, so the
/// guard refuses rather than trusting it as the node's type.
#[test]
fn a_failed_raw_operation_before_the_closure_is_refused() {
    let published = Published::new("metrics-failed-raw-create");
    published
        .session
        .transaction(|ui| {
            published
                .profile
                .transaction(ui, |m| m.remove_series(&published.graph, published.series))
        })
        .unwrap();
    let graph = published.graph.node();
    let revision = published.session.current_revision();
    let result = published.session.transaction(|ui| {
        ui.set(
            graph,
            PropertyRef::MODEL_REF,
            Value::UnsignedInt(published.graph.ids().series_set.get()),
        )?;
        ui.delete(graph)?;
        let failed = ui.create_node(graph, TypeRef::TEXT, Some(NodeId::new(1)), None, []);
        assert!(failed.is_err(), "the id is already used");
        published.profile.transaction(ui, |_| Ok(()))
    });
    let error = result.expect_err("refused");
    assert!(error.to_string().contains("failed to apply"), "{error}");
    assert_eq!(published.session.current_revision(), revision);
}
