//! The PX-071 golden fixtures of `io.github.aizlabs.srui.metrics/1` as executable Rust tests
//! (`docs/process-explorer/design/metrics-profile.md` section 12, fixtures in
//! `metrics-profile-fixtures/`).
//!
//! Every setup transaction and every case is applied twice: by the profile check over the real
//! generic store (a client or server that implements the profile) and by the generic store alone
//! plus the §11.1 mount rule (a base client). Each fixture's expected outcome, rule ID and model
//! state is asserted, every accepted capable state's fallback rows are recomputed with the SDK
//! formatter (F1–F4) and compared with the rows the fixture publishes, and the formatting,
//! duration and Series-cell parity tables are checked. Negotiation scenarios (fixtures 01, 06)
//! need a real session and are exercised in `server-rust/sessiond/tests/metrics_profile_test.rs`.
//!
//! The second half drives the SDK writer ([`MetricsProfile`]): it reproduces fixture states and
//! operations exactly, and tests repeated-sample suppression, bounded retention and exact eviction,
//! counter reset, staleness, replace by delete-then-insert, slot reuse and pre-operation refusals.
//! Every transaction it emits is replayed on an independent capable replica (the profile check)
//! and a base replica (generic apply only); both must end in the server's state.

use std::collections::BTreeMap;
use std::path::PathBuf;

use prost::Message;
use serde_json::Value as Json;
use srui_sdk::metrics::{
    format_duration, format_value, series_cell, AxisSpec, CheckError, CounterRate, GapReason,
    GaugeReading, GaugeSpec, GraphIds, GraphSpec, IdIntervals, MetricState, MetricsNamespace,
    MetricsProfile, MetricsTxn, Reading, Recorded, Rule, SampleKind, SeriesAxis, SeriesGraph,
    SeriesId, SeriesSpec, SessionLedger, TransactionCheck, Unit, FALLBACK_COLUMNS,
    MAX_FALLBACK_ROW_BYTES, MAX_FALLBACK_ROW_ID, MAX_FALLBACK_SAMPLES, MAX_LEDGER_INTERVALS,
    MAX_SERIES_CELL_BYTES, MAX_VALUE_CELL_BYTES, TIME_CELL_BYTES,
};
use srui_sdk::{CommitValidator, UiTransaction};
use srui_semantic_tree::{
    resolve_standard_enum_value, ItemId, ModelId, ModelItem, NodeId, Operation, Property,
    PropertyRef, SemanticStore, SmallRecord, StoreError, TypeRef, Value,
};

const NS: u32 = 2;
const M_TYPES: [&str; 5] = [
    "Gauge",
    "SeriesGraph",
    "SeriesSet",
    "SampleSeries",
    "AxisSpec",
];
const M_PROPS: [&str; 21] = [
    "unit",
    "metric_state",
    "metric_value",
    "axis_intent",
    "range_min",
    "range_max",
    "denominator",
    "sample_unix_ms",
    "interval_ms",
    "subject_key",
    "subject_label",
    "epoch_unix_ms",
    "window_ms",
    "primary_axis",
    "secondary_axis",
    "sample_models",
    "series_key",
    "series_label",
    "series_axis",
    "samples_model",
    "sample_kind",
];

pub fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(
        "../../apps/srtop/srui-process-explorer-plan/docs/process-explorer/design/metrics-profile-fixtures",
    )
}

fn ns() -> MetricsNamespace {
    MetricsNamespace::new(NS)
}

fn load(name: &str) -> Json {
    let path = fixture_dir().join(name);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn fixture_names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fixture_dir())
        .expect("fixture directory")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("utf8")
        })
        .filter(|name| name.ends_with(".json"))
        .collect();
    names.sort();
    names
}

// ---------------------------------------------------------------------------------------------
// Notation (spec section 12)
// ---------------------------------------------------------------------------------------------

fn type_ref(name: &str) -> TypeRef {
    if let Some(local) = name.strip_prefix("m:") {
        let index = M_TYPES
            .iter()
            .position(|t| *t == local)
            .expect("profile type");
        ns().ty(index as u32 + 1)
    } else {
        TypeRef::resolve_standard(name.strip_prefix("std:").expect("std: or m:"))
            .expect("standard type")
    }
}

fn prop_ref(name: &str) -> PropertyRef {
    if let Some(local) = name.strip_prefix("m:") {
        let index = M_PROPS
            .iter()
            .position(|p| *p == local)
            .expect("profile property");
        ns().prop(index as u32 + 1)
    } else {
        PropertyRef::resolve_standard(name.strip_prefix("std:").expect("std: or m:"))
            .expect("standard property")
    }
}

fn gap_code(token: &str) -> u64 {
    let reasons = [
        "warming_up",
        "unavailable",
        "denied",
        "not_provided",
        "none_configured",
        "collector_error",
        "stale",
        "paused",
    ];
    reasons
        .iter()
        .position(|r| *r == token)
        .expect("gap reason") as u64
        + 1
}

fn value(json: &Json) -> Value {
    let (kind, x) = json
        .as_object()
        .and_then(|o| o.iter().next())
        .expect("one-key value");
    match kind.as_str() {
        "null" => Value::Null,
        "uint" => Value::UnsignedInt(x.as_u64().expect("uint")),
        "string" => Value::String(x.as_str().expect("string").to_string()),
        "float" => Value::Float64(match x {
            Json::String(s) => match s.as_str() {
                "NaN" => f64::NAN,
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                "-0.0" => -0.0,
                other => panic!("float spelling {other}"),
            },
            number => number.as_f64().expect("float"),
        }),
        "gap" => Value::UnsignedInt(gap_code(x.as_str().expect("gap"))),
        "uint_range" => {
            let a = x[0].as_u64().unwrap();
            let b = x[1].as_u64().unwrap();
            Value::List((a..=b).map(Value::UnsignedInt).collect())
        }
        "list" => Value::List(x.as_array().expect("list").iter().map(value).collect()),
        "record" => Value::Record(SmallRecord::new(
            type_ref(x["type"].as_str().expect("record type")),
            props(&x["props"])
                .into_iter()
                .map(|(p, v)| Property::new(p, v))
                .collect(),
        )),
        "enum" => {
            let (name, token) = x.as_str().unwrap().split_once('.').expect("Enum.value");
            Value::EnumToken(resolve_standard_enum_value(name, token).expect("standard enum"))
        }
        other => panic!("value kind {other}"),
    }
}

fn props(json: &Json) -> Vec<(PropertyRef, Value)> {
    json.as_object()
        .map(|o| o.iter().map(|(k, v)| (prop_ref(k), value(v))).collect())
        .unwrap_or_default()
}

fn items(json: &Json) -> Vec<ModelItem> {
    if let Some(repeat) = json.get("repeat") {
        let count = repeat["count"].as_u64().unwrap();
        let first = repeat["first_id"].as_u64().unwrap();
        let step = repeat["id_step"].as_u64().unwrap();
        let v = value(&repeat["value"]);
        return (0..count)
            .map(|i| ModelItem::with_value(first + i * step, v.clone()))
            .collect();
    }
    json.as_array()
        .expect("items")
        .iter()
        .flat_map(|item| {
            if item.get("repeat").is_some() {
                return items(item);
            }
            let v = item.get("value").map(value).unwrap_or(Value::Null);
            vec![ModelItem::new(
                item["id"].as_u64().expect("item id"),
                v,
                item.get("props").map(props).unwrap_or_default(),
            )]
        })
        .collect()
}

fn opt_u64(op: &Json, key: &str) -> Option<u64> {
    op.get(key).and_then(Json::as_u64)
}

pub fn operations(ops: &Json) -> Vec<Operation> {
    let mut out = Vec::new();
    for op in ops.as_array().expect("ops") {
        let model = || ModelId::new(op["model"].as_u64().expect("model"));
        match op["op"].as_str().expect("op") {
            "create_node" => out.push(Operation::create_node(
                NodeId::new(op["id"].as_u64().unwrap()),
                type_ref(op["type"].as_str().unwrap()),
                op["parent"].as_u64().map(NodeId::new),
                None,
                props(&op["props"]),
            )),
            "set_property" => out.push(Operation::set_property(
                NodeId::new(op["node"].as_u64().unwrap()),
                prop_ref(op["prop"].as_str().unwrap()),
                value(&op["value"]),
            )),
            "create_model" => {
                let model_type = type_ref(op["type"].as_str().unwrap());
                let count = opt_u64(op, "item_count").unwrap_or(0);
                let ids = match op.get("model_range") {
                    Some(range) => range[0].as_u64().unwrap()..=range[1].as_u64().unwrap(),
                    None => {
                        let id = op["model"].as_u64().unwrap();
                        id..=id
                    }
                };
                for id in ids {
                    out.push(Operation::create_model(ModelId::new(id), model_type, count));
                }
            }
            "model_insert" => out.push(Operation::ModelInsert {
                id: model(),
                index: opt_u64(op, "index").expect("index"),
                items: items(&op["items"]),
            }),
            "model_delete" => out.push(Operation::ModelDelete {
                id: model(),
                index: opt_u64(op, "index"),
                count: opt_u64(op, "count"),
                item_ids: op
                    .get("item_ids")
                    .and_then(Json::as_array)
                    .map(|ids| {
                        ids.iter()
                            .map(|i| ItemId::new(i.as_u64().unwrap()))
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            "model_update" => out.push(Operation::ModelUpdate {
                id: model(),
                index: opt_u64(op, "index"),
                items: items(&op["items"]),
            }),
            "model_reset_range" => out.push(Operation::ModelResetRange {
                id: model(),
                start_index: opt_u64(op, "start_index").unwrap_or(0),
                items: items(&op["items"]),
                total_count: opt_u64(op, "total_count"),
            }),
            other => panic!("fixture op {other}"),
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The two clients
// ---------------------------------------------------------------------------------------------

struct Capable {
    store: SemanticStore,
    ledger: SessionLedger,
}

fn capable_apply(state: &Capable, ops: &[Operation]) -> (Option<Capable>, String) {
    let mut store = state.store.clone_staging();
    match TransactionCheck::apply_all(&mut store, ns(), &state.ledger, ops) {
        Ok(ledger) => (Some(Capable { store, ledger }), "accept".to_string()),
        Err(CheckError::Profile(violation)) => (None, format!("refuse:{}", violation.rule)),
        Err(CheckError::Generic(error)) => (None, format!("generic:{}", error.conformance_code())),
    }
}

/// A base client: the generic transaction apply every client runs, then the §11.1 mount rule
/// (an extension node it does not implement mounts its children; one without a child fails).
fn base_apply(store: &SemanticStore, ops: &[Operation]) -> (Option<SemanticStore>, String) {
    let mut next = store.clone_staging();
    if let Err(error) = next.apply_transaction(next.revision(), ops.to_vec()) {
        return (None, format!("generic:{error}"));
    }
    if next
        .iter_nodes()
        .any(|node| !node.node_type.is_standard() && node.ordered_children.is_empty())
    {
        return (
            None,
            "generic:unsupported_extension_without_fallback".to_string(),
        );
    }
    (Some(next), "accept".to_string())
}

fn assert_model_states(store: &SemanticStore, states: Option<&Json>, what: &str) {
    for state in states.and_then(Json::as_array).into_iter().flatten() {
        let id = ModelId::new(state["model"].as_u64().unwrap());
        let model = store.get_model(id).expect("asserted model exists");
        assert_eq!(
            (model.item_count(), model.cached_item_count() as u64),
            (
                state["item_count"].as_u64().unwrap(),
                state["cached"].as_u64().unwrap()
            ),
            "{what}: model {id} state"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Fallback rows (F1–F4) recomputed from the series, compared with the published Table
// ---------------------------------------------------------------------------------------------

fn s(v: Option<&Value>) -> &str {
    match v {
        Some(Value::String(s)) => s,
        other => panic!("expected a string, got {other:?}"),
    }
}

fn u(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::UnsignedInt(u)) => *u,
        other => panic!("expected a uint, got {other:?}"),
    }
}

fn ordered(store: &SemanticStore, id: ModelId) -> Vec<&ModelItem> {
    store
        .get_model(id)
        .expect("model")
        .iter_cached_items()
        .map(|(_, item)| item)
        .collect()
}

fn row_bytes(item: &ModelItem) -> usize {
    // The row inside its operation's `items` (field 3): tag, length prefix and payload.
    let len = srui_protocol::ModelItem::from(item).encoded_len();
    1 + prost::length_delimiter_len(len) + len
}

pub fn check_fallback(store: &SemanticStore, what: &str) -> usize {
    let ns = ns();
    let mut rows_checked = 0;
    let mut graphs: Vec<_> = store
        .iter_nodes()
        .filter(|node| node.node_type == ns.ty(2))
        .collect();
    graphs.sort_by_key(|node| node.id.get());
    for graph in graphs {
        let table = store
            .get_node(graph.ordered_children[0])
            .expect("fallback Table");
        let columns: Vec<&str> = match table.get_property(PropertyRef::COLUMNS) {
            Some(Value::List(values)) => values.iter().map(|v| s(Some(v))).collect(),
            other => panic!("{what}: columns {other:?}"),
        };
        assert_eq!(columns, FALLBACK_COLUMNS, "{what}: F1 columns");
        let epoch = u(graph.get_property(ns.prop(12)));
        let mut want: Vec<[String; 3]> = Vec::new();
        for descriptor in ordered(
            store,
            ModelId::new(u(graph.get_property(PropertyRef::MODEL_REF))),
        ) {
            let unit = Unit::from_token(s(descriptor.get_property(ns.prop(1)))).expect("unit");
            let label = series_cell(s(descriptor.get_property(ns.prop(18))));
            let samples = ordered(store, ModelId::new(u(descriptor.get_property(ns.prop(20)))));
            let start = samples.len().saturating_sub(MAX_FALLBACK_SAMPLES);
            for i in start..samples.len() {
                let item = samples[i];
                let cell = match &item.value {
                    Value::Float64(v) => format_value(unit, *v),
                    Value::UnsignedInt(code) => {
                        let word = GapReason::from_code(*code).expect("gap").word().to_string();
                        match samples.get(i + 1) {
                            Some(next) => format!(
                                "{word} {}",
                                format_duration(next.item_id.get() - item.item_id.get())
                            ),
                            None => word,
                        }
                    }
                    other => panic!("{what}: sample {other:?}"),
                };
                let time = srui_sdk::metrics::format_clock(epoch + item.item_id.get(), 0);
                want.push([label.clone(), time, cell]);
            }
        }
        let fallback = ordered(store, table.model_ref().expect("fallback model"));
        let got: Vec<[String; 3]> = fallback
            .iter()
            .map(|row| match &row.value {
                Value::List(cells) if cells.len() == 3 => {
                    [0, 1, 2].map(|i| s(Some(&cells[i])).to_string())
                }
                other => panic!("{what}: row {other:?}"),
            })
            .collect();
        assert_eq!(
            got, want,
            "{what}: graph {} fallback rows (F2–F4)",
            graph.id
        );
        let mut ids = std::collections::HashSet::new();
        for (row, cells) in fallback.iter().zip(&got) {
            assert!(
                row.item_id.get() > 0 && row.item_id.get() < MAX_FALLBACK_ROW_ID,
                "{what}: row id {}",
                row.item_id
            );
            assert!(ids.insert(row.item_id), "{what}: duplicate row id");
            assert!(cells[0].len() <= MAX_SERIES_CELL_BYTES, "{what}: {cells:?}");
            assert_eq!(cells[1].len(), TIME_CELL_BYTES, "{what}: {cells:?}");
            assert!(cells[2].len() <= MAX_VALUE_CELL_BYTES, "{what}: {cells:?}");
            assert!(
                row_bytes(row) <= MAX_FALLBACK_ROW_BYTES,
                "{what}: row {cells:?} is {} bytes",
                row_bytes(row)
            );
        }
        rows_checked += got.len();
    }
    rows_checked
}

// ---------------------------------------------------------------------------------------------
// Driver
// ---------------------------------------------------------------------------------------------

#[derive(Default, Debug)]
struct Stats {
    transactions: usize,
    case_outcomes: usize,
    fallback_rows: usize,
    parity_rows: usize,
    by_expect: BTreeMap<String, usize>,
}

fn run_fixture(name: &str, stats: &mut Stats) {
    let fixture = load(name);
    assert_eq!(
        fixture["profile"], "io.github.aizlabs.srui.metrics/1",
        "{name}: profile"
    );

    for row in fixture["formatting"].as_array().into_iter().flatten() {
        let unit = Unit::from_token(row["unit"].as_str().unwrap()).expect("unit");
        let Value::Float64(v) = value(&row["value"]) else {
            panic!("float")
        };
        let text = format_value(unit, v);
        assert_eq!(text, row["text"].as_str().unwrap(), "{name}: format {row}");
        assert!(
            text.len() <= MAX_VALUE_CELL_BYTES,
            "{name}: {text} exceeds 17 bytes"
        );
        stats.parity_rows += 1;
    }
    for row in fixture["durations"].as_array().into_iter().flatten() {
        assert_eq!(
            format_duration(row["ms"].as_u64().unwrap()),
            row["text"].as_str().unwrap(),
            "{name}: duration {row}"
        );
        stats.parity_rows += 1;
    }
    for row in fixture["series_cells"].as_array().into_iter().flatten() {
        let cell = series_cell(row["label"].as_str().unwrap());
        assert_eq!(
            cell,
            row["cell"].as_str().unwrap(),
            "{name}: series cell {row}"
        );
        assert!(cell.len() <= MAX_SERIES_CELL_BYTES);
        stats.parity_rows += 1;
    }

    let mut capable = Capable {
        store: SemanticStore::new(),
        ledger: SessionLedger::default(),
    };
    let mut base = SemanticStore::new();
    for (index, txn) in fixture["setup"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let ops = operations(&txn["ops"]);
        let (next, outcome) = capable_apply(&capable, &ops);
        assert_eq!(outcome, "accept", "{name}: setup {index} (capable)");
        capable = next.unwrap();
        let (next, outcome) = base_apply(&base, &ops);
        assert_eq!(outcome, "accept", "{name}: setup {index} (base)");
        base = next.unwrap();
        stats.transactions += 1;
    }
    if fixture.get("setup").is_some() {
        stats.fallback_rows += check_fallback(&capable.store, &format!("{name} setup"));
    }

    for case in fixture["cases"].as_array().into_iter().flatten() {
        let case_name = case["name"].as_str().unwrap();
        let what = format!("{name} case {case_name}");
        let ops = operations(&case["ops"]);

        let want = case["expect"]["capable"].as_str().unwrap();
        let (next, got) = capable_apply(&capable, &ops);
        assert_eq!(got, want, "{what} (capable)");
        if let Some(next) = next {
            assert_model_states(&next.store, case.get("capable_state"), &what);
            stats.fallback_rows += check_fallback(&next.store, &what);
        }
        *stats
            .by_expect
            .entry(format!("capable {want}"))
            .or_default() += 1;

        let want = case["expect"]["base"].as_str().unwrap();
        let (next, got) = base_apply(&base, &ops);
        assert_eq!(got, want, "{what} (base)");
        if let Some(next) = next {
            assert_model_states(&next, case.get("base_state"), &what);
        }
        *stats.by_expect.entry(format!("base {want}")).or_default() += 1;
        stats.case_outcomes += 2;
    }
}

#[test]
fn every_golden_fixture_holds_for_capable_and_base_clients() {
    let names = fixture_names();
    assert_eq!(names.len(), 8, "the eight PX-071 fixtures: {names:?}");
    let mut stats = Stats::default();
    for name in &names {
        run_fixture(name, &mut stats);
    }
    println!("metrics fixtures: {stats:?}");
    // The counts PX-071's reference checker reported (completion note, impl3-fixture-check.log).
    assert_eq!(stats.transactions, 16);
    assert_eq!(stats.case_outcomes, 148);
    assert_eq!(stats.parity_rows, 42);
    assert!(stats.fallback_rows > 0);
}

/// Every refused case reports its rule through the generic error string the session returns, so
/// a refusal is identifiable as `metrics_profile_violation:<rule>` (spec 10.2).
#[test]
fn refusals_surface_as_metrics_profile_violation_errors() {
    let fixture = load("05-window-bounds.json");
    let mut store = SemanticStore::new();
    let mut ledger = SessionLedger::default();
    for txn in fixture["setup"].as_array().unwrap() {
        ledger = TransactionCheck::apply_all(&mut store, ns(), &ledger, &operations(&txn["ops"]))
            .expect("setup");
    }
    let case = fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == "append-at-cap-without-eviction")
        .unwrap();
    let error = TransactionCheck::apply_all(
        &mut store.clone_staging(),
        ns(),
        &ledger,
        &operations(&case["ops"]),
    )
    .unwrap_err();
    let message = StoreError::from(error).to_string();
    assert!(
        message.contains("metrics_profile_violation:T6"),
        "{message}"
    );
}

// =============================================================================================
// The SDK writer
// =============================================================================================

/// A server store with the profile, plus a capable and a base client replica fed every committed
/// transaction.
struct Harness {
    profile: MetricsProfile,
    server: SemanticStore,
    capable: SemanticStore,
    capable_ledger: SessionLedger,
    base: SemanticStore,
    committed: Vec<Vec<Operation>>,
}

impl Harness {
    fn new() -> Self {
        let mut harness = Self {
            profile: MetricsProfile::new(ns()),
            server: SemanticStore::new(),
            capable: SemanticStore::new(),
            capable_ledger: SessionLedger::default(),
            base: SemanticStore::new(),
            committed: Vec::new(),
        };
        harness
            .plain(vec![Operation::create_node(
                NodeId::new(1),
                TypeRef::SURFACE,
                None,
                None,
                [(PropertyRef::LABEL, Value::from("srtop"))],
            )])
            .expect("surface");
        harness
    }

    /// Commits operations that do not touch the profile, through the replicas too.
    fn plain(&mut self, ops: Vec<Operation>) -> Result<(), StoreError> {
        let mut ui = UiTransaction::new(self.server.clone_staging(), 10_000);
        for op in &ops {
            ui.apply_op(op)?;
        }
        self.commit(ui);
        Ok(())
    }

    /// One session transaction whose profile writes go through the SDK.
    fn txn<T>(
        &mut self,
        f: impl FnOnce(&mut MetricsTxn<'_>) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let mut ui = UiTransaction::new(self.server.clone_staging(), 10_000);
        let value = self.profile.transaction(&mut ui, f)?;
        self.commit(ui);
        Ok(value)
    }

    fn commit(&mut self, mut ui: UiTransaction) {
        // The settlement and the commit check every SDK and sessiond commit path runs, then the
        // admission that advances the profile's ledger (PX-072-G01).
        ui.settle_promoted_selections()
            .expect("an accepted transaction settles");
        self.profile
            .check(&self.server, ui.operations(), &ui)
            .unwrap_or_else(|e| panic!("the commit check refused {:?}: {e}", ui.operations()));
        let (staged, ops) = ui.into_staged_and_ops();
        let base = self.server.revision();
        let next = base.next();
        self.server.commit_staging(staged, next);
        self.profile.admitted(base);
        let mut capable = self.capable.clone_staging();
        self.capable_ledger =
            TransactionCheck::apply_all(&mut capable, ns(), &self.capable_ledger, &ops)
                .unwrap_or_else(|e| panic!("capable replica refused {ops:?}: {e:?}"));
        self.capable.commit_staging(capable, next);
        self.base
            .apply_transaction(self.base.revision(), ops.clone())
            .expect("base replica applies every committed transaction");
        self.committed.push(ops);
    }

    /// Server and both replicas hold identical models and nodes, and the fallback is current.
    fn assert_converged(&self, what: &str) {
        for replica in [&self.capable, &self.base] {
            let mut ids: Vec<ModelId> = self.server.model_ids().collect();
            ids.sort_by_key(|id| id.get());
            let mut replica_ids: Vec<ModelId> = replica.model_ids().collect();
            replica_ids.sort_by_key(|id| id.get());
            assert_eq!(ids, replica_ids, "{what}: model ids");
            for id in ids {
                assert_eq!(
                    ordered(&self.server, id),
                    ordered(replica, id),
                    "{what}: model {id}"
                );
                assert_eq!(
                    self.server.get_model(id).unwrap().item_count(),
                    replica.get_model(id).unwrap().item_count(),
                    "{what}: model {id} count"
                );
            }
            for node in self.server.iter_nodes() {
                assert_eq!(
                    Some(node),
                    replica.get_node(node.id),
                    "{what}: node {}",
                    node.id
                );
            }
        }
        check_fallback(&self.server, what);
    }

    fn samples(&self, graph: &SeriesGraph, slot: usize) -> Vec<(u64, Value)> {
        ordered(&self.server, graph.ids().slots[slot])
            .into_iter()
            .map(|item| (item.item_id.get(), item.value.clone()))
            .collect()
    }

    fn last_ops(&self) -> &[Operation] {
        self.committed.last().expect("a committed transaction")
    }
}

const EPOCH: u64 = 1_800_000_000_000;

fn graph_spec(label: &str, axis: AxisSpec, window_ms: u64) -> GraphSpec {
    GraphSpec {
        parent: NodeId::new(1),
        child_index: None,
        ids: GraphIds::sequential(NodeId::new(10), NodeId::new(11), 100),
        label: label.to_string(),
        value_description: format!("{label}: warming up, every 1 s; last 15 minutes"),
        fallback_label: format!("{label} samples"),
        epoch_unix_ms: EPOCH,
        window_ms,
        primary_axis: axis,
        secondary_axis: None,
        utc_offset_seconds: 0,
    }
}

fn series_spec(key: &str, label: &str, unit: Unit, interval_ms: u64) -> SeriesSpec {
    SeriesSpec {
        key: key.to_string(),
        label: label.to_string(),
        axis: SeriesAxis::Primary,
        kind: SampleKind::Interval,
        interval_ms,
        subject_key: "host".to_string(),
        subject_label: "host".to_string(),
        unit,
        denominator: None,
    }
}

fn cpu_graph(h: &mut Harness) -> (SeriesGraph, SeriesId) {
    h.txn(|m| {
        let graph = m.create_graph(GraphSpec {
            value_description: "CPU busy: warming up, every 1 s; last 15 minutes".to_string(),
            ..graph_spec(
                "CPU history",
                AxisSpec::share(Unit::Percent, 100.0),
                900_000,
            )
        })?;
        let series = m.add_series(
            &graph,
            SeriesSpec {
                denominator: Some("of 8 logical CPUs".to_string()),
                ..series_spec("host/cpu/busy", "CPU busy", Unit::Percent, 1000)
            },
        )?;
        Ok((graph, series))
    })
    .expect("graph")
}

fn fixture_state(name: &str) -> (SemanticStore, Json) {
    let fixture = load(name);
    let mut store = SemanticStore::new();
    let mut ledger = SessionLedger::default();
    for txn in fixture["setup"].as_array().unwrap() {
        ledger = TransactionCheck::apply_all(&mut store, ns(), &ledger, &operations(&txn["ops"]))
            .expect("setup");
    }
    (store, fixture)
}

fn case_ops(fixture: &Json, name: &str) -> Vec<Operation> {
    let case = fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == name)
        .unwrap_or_else(|| panic!("case {name}"));
    operations(&case["ops"])
}

fn assert_models_equal(a: &SemanticStore, b: &SemanticStore, ids: impl IntoIterator<Item = u64>) {
    for id in ids {
        let id = ModelId::new(id);
        assert_eq!(ordered(a, id), ordered(b, id), "model {id}");
        assert_eq!(
            a.get_model(id).map(|m| (m.model_type, m.item_count())),
            b.get_model(id).map(|m| (m.model_type, m.item_count())),
            "model {id} type and count"
        );
    }
}

#[test]
fn writer_reproduces_fixture_01_state_and_append_operations() {
    let mut h = Harness::new();
    let (graph, cpu) = cpu_graph(&mut h);
    assert_eq!(cpu, SeriesId(1));
    h.txn(|m| {
        m.record(&graph, cpu, 0, Reading::Gap(GapReason::WarmingUp))?;
        for (offset, v) in [(1000, 12.5), (2000, 37.4), (3000, 100.0), (4000, 0.0)] {
            assert_eq!(
                m.record(&graph, cpu, offset, Reading::Sample(v))?,
                Recorded::Appended
            );
        }
        m.set_value_description(
            &graph,
            "CPU busy: 0.0% of 8 logical CPUs, sampled 08:00:04, every 1 s; last 15 minutes",
        )
    })
    .unwrap();
    h.assert_converged("fixture 01 reads");

    let (fixture_store, fixture) = fixture_state("01-negotiated-cpu-graph.json");
    assert_models_equal(&h.server, &fixture_store, 100..=119);
    // Record property order carries no meaning (the fixture notation is a JSON object).
    let normalized = |store: &SemanticStore, id: u64| {
        let mut node = store.get_node(NodeId::new(id)).cloned().expect("node");
        for value in node.properties.values_mut() {
            if let Value::Record(record) = value {
                record.properties.sort_by_key(|p| p.property);
            }
        }
        node
    };
    for node in [10, 11] {
        assert_eq!(
            normalized(&h.server, node),
            normalized(&fixture_store, node),
            "node {node}"
        );
    }

    h.txn(|m| m.record(&graph, cpu, 5000, Reading::Sample(6.25)))
        .unwrap();
    assert_eq!(
        h.last_ops(),
        case_ops(&fixture, "append-one-sample").as_slice(),
        "one read is one append plus one fallback row, nothing else"
    );
    h.assert_converged("fixture 01 append");
}

fn network_graph(h: &mut Harness) -> (SeriesGraph, SeriesId) {
    h.txn(|m| {
        let graph = m.create_graph(GraphSpec {
            value_description: "Receive: collector error".to_string(),
            fallback_label: "Network history samples".to_string(),
            ..graph_spec(
                "Network history",
                AxisSpec::zero_based(Unit::BytesPerSecond),
                900_000,
            )
        })?;
        let series = m.add_series(
            &graph,
            SeriesSpec {
                subject_key: "net:aggregate".to_string(),
                subject_label: "non-loopback interfaces".to_string(),
                ..series_spec(
                    "host/net/aggregate/rx",
                    "Receive",
                    Unit::BytesPerSecond,
                    1000,
                )
            },
        )?;
        Ok((graph, series))
    })
    .unwrap()
}

#[test]
fn writer_reproduces_fixture_04_gaps_and_server_detected_staleness() {
    let mut h = Harness::new();
    let (graph, rx) = network_graph(&mut h);
    h.txn(|m| {
        for (offset, reading) in [
            (0, Reading::Gap(GapReason::WarmingUp)),
            (1000, Reading::Sample(1_258_291.2)),
            (2000, Reading::Gap(GapReason::Paused)),
            (5000, Reading::Gap(GapReason::WarmingUp)),
            (6000, Reading::Sample(87_040.0)),
            (7000, Reading::Gap(GapReason::CollectorError)),
        ] {
            m.record(&graph, rx, offset, reading)?;
        }
        Ok(())
    })
    .unwrap();
    let (fixture_store, fixture) = fixture_state("04-gaps-and-staleness.json");
    assert_models_equal(&h.server, &fixture_store, 100..=119);

    // A second collector error continues the gap: nothing is emitted (T4).
    let ops_before = h.committed.len();
    let suppressed = h
        .txn(|m| {
            let r = m.record(&graph, rx, 8000, Reading::Gap(GapReason::CollectorError))?;
            assert_eq!(m.op_count(), 0);
            Ok(r)
        })
        .unwrap();
    assert_eq!(suppressed, Recorded::Suppressed);
    assert!(h.committed[ops_before].is_empty());

    // The server's own timer: the last successful read is 6000, so stale is due at 9000.
    assert!(!h.txn(|m| m.mark_stale_if_due(&graph, rx, 8999)).unwrap());
    assert!(h.txn(|m| m.mark_stale_if_due(&graph, rx, 10_000)).unwrap());
    assert_eq!(
        h.last_ops(),
        case_ops(&fixture, "error-then-stale").as_slice(),
        "stale gap, the error row gains its duration, the stale row is appended"
    );
    assert!(
        !h.txn(|m| m.mark_stale_if_due(&graph, rx, 20_000)).unwrap(),
        "an ongoing stale gap is written once"
    );
    h.assert_converged("fixture 04");
}

/// A series that keeps warming up (a counter that resets at every read) records one
/// `warming_up` gap and suppresses the rest (T4). The held items then say nothing of the later
/// baselines, so `mark_stale_if_due` reads the first one as the last success and marks a live
/// series stale; `mark_stale_if_due_after` counts from the writer's own last successful read
/// (PX-073-G01).
#[test]
fn a_suppressed_repeated_baseline_counts_as_a_success_for_staleness() {
    let mut h = Harness::new();
    let (graph, rx) = network_graph(&mut h);
    let mut last_success = None;
    for offset in [0, 1000, 2000, 3000, 4000] {
        h.txn(|m| m.record(&graph, rx, offset, Reading::Gap(GapReason::WarmingUp)))
            .unwrap();
        last_success = Some(offset);
    }
    assert_eq!(
        h.samples(&graph, 0),
        [(0, Value::UnsignedInt(GapReason::WarmingUp.code()))],
        "one item: the repeats were suppressed"
    );
    assert!(
        !h.txn(|m| m.mark_stale_if_due_after(&graph, rx, 4000, last_success))
            .unwrap(),
        "the baseline read at 4000 is a success: not stale"
    );
    assert!(
        !h.txn(|m| m.mark_stale_if_due_after(&graph, rx, 6999, last_success))
            .unwrap(),
        "due only three intervals after the last baseline"
    );
    assert!(h
        .txn(|m| m.mark_stale_if_due_after(&graph, rx, 7000, last_success))
        .unwrap());
    assert_eq!(
        h.samples(&graph, 0).last(),
        Some(&(7000, Value::UnsignedInt(GapReason::Stale.code())))
    );
    // Without the writer's offset the held items are all there is: the same series reads as
    // stale at 3000, while it was still warming up (the limitation the new method closes).
    let mut fresh = Harness::new();
    let (graph, rx) = network_graph(&mut fresh);
    for offset in [0, 1000, 2000, 3000] {
        fresh
            .txn(|m| m.record(&graph, rx, offset, Reading::Gap(GapReason::WarmingUp)))
            .unwrap();
    }
    assert!(fresh
        .txn(|m| m.mark_stale_if_due(&graph, rx, 3001))
        .unwrap());
    // An older writer offset never moves the deadline before the held success.
    let mut older = Harness::new();
    let (graph, rx) = network_graph(&mut older);
    older
        .txn(|m| m.record(&graph, rx, 5000, Reading::Sample(1.0)))
        .unwrap();
    assert!(!older
        .txn(|m| m.mark_stale_if_due_after(&graph, rx, 7999, Some(0)))
        .unwrap());
    h.assert_converged("suppressed baselines");
}

/// Codex review of PR #139: after a pause longer than the window and failed reads, the window
/// holds nothing but a failure. The writer's supplied last success then sets the deadline; the
/// failure's offset never stands in for a success. Without a supplied success the oldest held
/// item still does.
#[test]
fn a_supplied_success_outranks_a_held_failure_after_eviction() {
    let mut h = Harness::new();
    let (graph, rx) = network_graph(&mut h);
    h.txn(|m| m.record(&graph, rx, 1000, Reading::Sample(1.0)))
        .unwrap();
    h.txn(|m| m.record(&graph, rx, 2000, Reading::Gap(GapReason::Paused)))
        .unwrap();
    // Resumed into a collector error past the 15-minute window: both earlier items are evicted.
    let resumed = 1_000_000;
    h.txn(|m| m.record(&graph, rx, resumed, Reading::Gap(GapReason::CollectorError)))
        .unwrap();
    assert_eq!(
        h.samples(&graph, 0),
        [(
            resumed,
            Value::UnsignedInt(GapReason::CollectorError.code())
        )]
    );
    // The writer's deadline: 1000 + 3 × 1000, so due right after the failure.
    assert!(h
        .txn(|m| m.mark_stale_if_due_after(&graph, rx, resumed + 1, Some(1000)))
        .unwrap());
    assert_eq!(
        h.samples(&graph, 0).last(),
        Some(&(resumed + 1, Value::UnsignedInt(GapReason::Stale.code())))
    );
    // Without a supplied success, the held failure is all there is: due three intervals on.
    let mut bare = Harness::new();
    let (graph, rx) = network_graph(&mut bare);
    bare.txn(|m| m.record(&graph, rx, resumed, Reading::Gap(GapReason::CollectorError)))
        .unwrap();
    assert!(!bare
        .txn(|m| m.mark_stale_if_due(&graph, rx, resumed + 2999))
        .unwrap());
    assert!(bare
        .txn(|m| m.mark_stale_if_due(&graph, rx, resumed + 3000))
        .unwrap());
    h.assert_converged("a supplied success after eviction");
}

#[test]
fn repeated_sample_suppression_is_of_non_reads_not_of_equal_values() {
    let mut h = Harness::new();
    let (graph, cpu) = cpu_graph(&mut h);
    h.txn(|m| {
        assert_eq!(
            m.record(&graph, cpu, 1000, Reading::Sample(25.0))?,
            Recorded::Appended
        );
        // Equal values from two reads are two samples.
        assert_eq!(
            m.record(&graph, cpu, 2000, Reading::Sample(25.0))?,
            Recorded::Appended
        );
        // The same read reported again is suppressed.
        let before = m.op_count();
        assert_eq!(
            m.record(&graph, cpu, 2000, Reading::Sample(25.0))?,
            Recorded::Suppressed
        );
        assert_eq!(m.op_count(), before);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        h.samples(&graph, 0),
        vec![(1000, Value::Float64(25.0)), (2000, Value::Float64(25.0))]
    );

    // A tick without a read publishes nothing: no operation exists to send.
    h.txn(|m| {
        assert_eq!(m.op_count(), 0);
        Ok(())
    })
    .unwrap();
    assert!(h.last_ops().is_empty());

    // A different value at a held offset, or an offset going backwards, is refused before any
    // operation is emitted, and the session transaction leaves the store untouched.
    let revision = h.server.revision();
    for (offset, v) in [(2000, 30.0), (1500, 30.0)] {
        let error = h
            .txn(|m| m.record(&graph, cpu, offset, Reading::Sample(v)))
            .unwrap_err();
        assert!(
            error.to_string().contains("metrics_profile_violation:T1"),
            "{error}"
        );
    }
    assert_eq!(h.server.revision(), revision);
    h.assert_converged("suppression");
}

#[test]
fn retention_is_exact_by_age_and_never_exceeds_900_samples() {
    // Age: a 60 s window at 1 s keeps exactly the samples at or after newest - 60 s.
    let mut h = Harness::new();
    let graph = h
        .txn(|m| {
            m.create_graph(graph_spec(
                "Memory history",
                AxisSpec::zero_based(Unit::Bytes),
                60_000,
            ))
        })
        .unwrap();
    let used = h
        .txn(|m| {
            m.add_series(
                &graph,
                series_spec("host/mem/used", "Used", Unit::Bytes, 1000),
            )
        })
        .unwrap();
    for i in 0..100u64 {
        h.txn(|m| m.record(&graph, used, i * 1000, Reading::Sample(i as f64)))
            .unwrap();
        let samples = h.samples(&graph, 0);
        let newest = i * 1000;
        let expected = (0..=i).filter(|j| j * 1000 + 60_000 >= newest).count();
        assert_eq!(samples.len(), expected, "after read {i}");
        if i >= 61 {
            // Steady state: exactly one eviction of one sample, then one append.
            assert!(matches!(
                h.last_ops()[0],
                Operation::ModelDelete {
                    index: Some(0),
                    count: Some(1),
                    ..
                }
            ));
        }
    }
    assert_eq!(h.samples(&graph, 0).len(), 61);
    assert_eq!(h.samples(&graph, 0)[0].0, 39_000);

    // A 10 s outage evicts exactly the ten samples that aged out, in one front delete.
    h.txn(|m| m.record(&graph, used, 109_000, Reading::Sample(1.0)))
        .unwrap();
    assert!(matches!(
        h.last_ops()[0],
        Operation::ModelDelete {
            index: Some(0),
            count: Some(10),
            ..
        }
    ));
    assert_eq!(h.samples(&graph, 0)[0].0, 49_000);
    // A gap longer than the window evicts everything older; the fallback block restarts.
    h.txn(|m| m.record(&graph, used, 500_000, Reading::Gap(GapReason::Unavailable)))
        .unwrap();
    assert_eq!(
        h.samples(&graph, 0),
        vec![(500_000, Value::UnsignedInt(GapReason::Unavailable.code()))]
    );
    h.assert_converged("age retention");

    // Count: at the 50 ms minimum interval a 15-minute window is capped at 900 samples.
    let mut h = Harness::new();
    let graph = h
        .txn(|m| m.create_graph(graph_spec("Fast", AxisSpec::signed(Unit::Count), 900_000)))
        .unwrap();
    let fast = h
        .txn(|m| m.add_series(&graph, series_spec("host/fast", "Fast", Unit::Count, 50)))
        .unwrap();
    for i in 0..1000u64 {
        h.txn(|m| m.record(&graph, fast, i * 50, Reading::Sample(-(i as f64))))
            .unwrap();
        assert!(h.samples(&graph, 0).len() as u64 <= 900);
    }
    let samples = h.samples(&graph, 0);
    assert_eq!(samples.len(), 900);
    assert_eq!(samples[0].0, 100 * 50, "exactly the 900 newest are kept");
    assert!(matches!(
        h.last_ops()[0],
        Operation::ModelDelete {
            index: Some(0),
            count: Some(1),
            ..
        }
    ));
    h.assert_converged("count retention");
}

#[test]
fn counter_reset_is_a_warming_up_gap_never_a_negative_or_zero_rate() {
    let mut rate = CounterRate::default();
    let readings: Vec<Reading> = [(0, 1_000u64), (1000, 3_048), (2000, 100), (3000, 2_148)]
        .into_iter()
        .map(|(offset, counter)| rate.observe(offset, counter))
        .collect();
    assert_eq!(
        readings,
        [
            Reading::Gap(GapReason::WarmingUp),
            Reading::Sample(2048.0),
            Reading::Gap(GapReason::WarmingUp),
            Reading::Sample(2048.0),
        ]
    );
    rate.reset();
    assert_eq!(
        rate.observe(4000, 5_000),
        Reading::Gap(GapReason::WarmingUp)
    );

    let mut h = Harness::new();
    let (graph, rx) = network_graph(&mut h);
    for (offset, reading) in [
        (0, readings[0]),
        (1000, readings[1]),
        (2000, readings[2]),
        (3000, readings[3]),
    ] {
        h.txn(|m| m.record(&graph, rx, offset, reading)).unwrap();
    }
    let samples = h.samples(&graph, 0);
    assert_eq!(
        samples[2],
        (2000, Value::UnsignedInt(GapReason::WarmingUp.code()))
    );
    assert!(samples
        .iter()
        .all(|(_, v)| !matches!(v, Value::Float64(f) if *f <= 0.0)));
    h.assert_converged("counter reset");
}

#[test]
fn replace_is_delete_then_insert_and_never_a_reset() {
    let mut h = Harness::new();
    let (graph, cpu) = cpu_graph(&mut h);
    for i in 0..70u64 {
        h.txn(|m| m.record(&graph, cpu, i * 1000, Reading::Sample((i % 100) as f64)))
            .unwrap();
    }
    let replacement: Vec<(u64, Reading)> = (0..5u64)
        .map(|i| (100_000 + i * 1000, Reading::Sample(50.0)))
        .chain([(105_000, Reading::Gap(GapReason::Stale))])
        .collect();
    h.txn(|m| m.replace_series(&graph, cpu, &replacement))
        .unwrap();
    let ops = h.last_ops();
    assert!(!ops
        .iter()
        .any(|op| matches!(op, Operation::ModelResetRange { .. })));
    assert!(matches!(
        ops[0],
        Operation::ModelDelete {
            index: Some(0),
            count: Some(70),
            ..
        }
    ));
    assert!(matches!(&ops[1], Operation::ModelInsert { index: 0, items, .. } if items.len() == 6));
    assert_eq!(h.samples(&graph, 0).len(), 6);
    h.assert_converged("replace");

    // Replacing with nothing empties the series and its fallback block.
    h.txn(|m| m.replace_series(&graph, cpu, &[])).unwrap();
    assert!(h.samples(&graph, 0).is_empty());
    h.assert_converged("replace with nothing");
}

#[test]
fn series_are_series_major_in_the_fallback_and_slots_are_reused_with_new_ids() {
    let mut h = Harness::new();
    let (graph, cpu) = cpu_graph(&mut h);
    let user = h
        .txn(|m| {
            m.add_series(
                &graph,
                series_spec("host/cpu/user", "CPU user", Unit::Percent, 1000),
            )
        })
        .unwrap();
    for i in 0..65u64 {
        h.txn(|m| {
            m.record(&graph, cpu, i * 1000, Reading::Sample(10.0))?;
            if i % 2 == 0 {
                m.record(&graph, user, i * 1000 + 7, Reading::Sample(5.0))?;
            }
            Ok(())
        })
        .unwrap();
    }
    h.assert_converged("two series");
    let fallback = h.server.get_model(graph.ids().fallback_model).unwrap();
    assert_eq!(fallback.item_count(), 60 + 33);

    // Removing the first series removes its descriptor, empties its slot and its block.
    h.txn(|m| m.remove_series(&graph, cpu)).unwrap();
    assert!(h.samples(&graph, 0).is_empty());
    h.assert_converged("removed");
    // A new series takes the free slot and a new id; the removed id is never reused (D1).
    let disk = h
        .txn(|m| {
            m.add_series(
                &graph,
                series_spec("host/cpu/system", "CPU system", Unit::Percent, 1000),
            )
        })
        .unwrap();
    assert!(disk > user && disk != cpu, "{disk:?}");
    h.txn(|m| m.record(&graph, disk, 70_000, Reading::Sample(1.0)))
        .unwrap();
    assert_eq!(h.samples(&graph, 0).len(), 1, "the freed slot 0 is reused");
    h.assert_converged("slot reused");
}

#[test]
fn the_sdk_refuses_content_that_breaks_a_rule_before_any_operation() {
    let mut h = Harness::new();
    let (graph, cpu) = cpu_graph(&mut h);
    let revision = h.server.revision();
    for (reading, rule) in [
        (Reading::Sample(100.5), "T3"),
        (Reading::Sample(-0.0), "T3"),
        (Reading::Sample(f64::NAN), "T2"),
        (Reading::Sample(1e19), "T2"),
    ] {
        let error = h
            .txn(|m| {
                let r = m.record(&graph, cpu, 1000, reading);
                assert_eq!(m.op_count(), 0, "refused before any operation");
                r
            })
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&format!("metrics_profile_violation:{rule}")),
            "{reading:?}: {error}"
        );
    }
    // A series unit that differs from its axis is refused at the end of the transaction (D2).
    let error = h
        .txn(|m| m.add_series(&graph, series_spec("host/x", "X", Unit::Bytes, 1000)))
        .unwrap_err();
    assert!(
        error.to_string().contains("metrics_profile_violation:D2"),
        "{error}"
    );
    // A label over 64 bytes is refused (G1), and so is a window above 15 minutes.
    let error = h
        .txn(|m| {
            m.create_graph(GraphSpec {
                ids: GraphIds::sequential(NodeId::new(20), NodeId::new(21), 200),
                window_ms: 900_001,
                ..graph_spec("Wide", AxisSpec::signed(Unit::Count), 1)
            })
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("metrics_profile_violation:G1"),
        "{error}"
    );
    assert_eq!(
        h.server.revision(),
        revision,
        "no refused transaction committed"
    );
    assert_eq!(h.profile.ledger().graphs_created, 1);
}

#[test]
fn a_session_creates_at_most_sixteen_graphs() {
    let mut h = Harness::new();
    for g in 0..16u64 {
        h.txn(|m| {
            m.create_graph(GraphSpec {
                ids: GraphIds::sequential(
                    NodeId::new(100 + 2 * g),
                    NodeId::new(101 + 2 * g),
                    1000 + 20 * g,
                ),
                ..graph_spec("G", AxisSpec::signed(Unit::Count), 60_000)
            })
        })
        .unwrap();
    }
    let error = h
        .txn(|m| {
            m.create_graph(GraphSpec {
                ids: GraphIds::sequential(NodeId::new(500), NodeId::new(501), 5000),
                ..graph_spec("G", AxisSpec::signed(Unit::Count), 60_000)
            })
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("metrics_profile_violation:S4"),
        "{error}"
    );
    assert_eq!(h.profile.ledger().graphs_created, 16);
    h.assert_converged("sixteen graphs");
}

#[test]
fn gauges_never_turn_an_unknown_figure_into_zero() {
    let mut h = Harness::new();
    let spec = GaugeSpec {
        node: NodeId::new(40),
        fallback_node: NodeId::new(41),
        parent: NodeId::new(1),
        child_index: None,
        label: "CPU".to_string(),
        axis: AxisSpec::share(Unit::Percent, 100.0),
        interval_ms: 1000,
        subject_key: "host".to_string(),
        subject_label: "host".to_string(),
        denominator: Some("of 8 logical CPUs".to_string()),
    };
    let warming = GaugeReading {
        state: MetricState::WarmingUp,
        value: None,
    };
    h.txn(|m| {
        m.create_gauge(
            &spec,
            warming,
            "CPU: warming up, every 1 s",
            "CPU: warming up, every 1 s",
        )
    })
    .unwrap();
    let ok = GaugeReading {
        state: MetricState::Ok,
        value: Some((37.4, EPOCH + 1000)),
    };
    h.txn(|m| m.update_gauge(&spec, ok, "CPU: 37.4%", "CPU: 37.4% busy of 8 logical CPUs"))
        .unwrap();
    h.txn(|m| {
        m.update_gauge(
            &spec,
            GaugeReading {
                state: MetricState::Unavailable,
                value: None,
            },
            "CPU: unavailable",
            "CPU: unavailable",
        )
    })
    .unwrap();
    let node = h.server.get_node(NodeId::new(40)).unwrap();
    assert!(
        !node.has_property(ns().prop(3)),
        "no metric_value for unavailable"
    );
    assert!(
        !node.has_property(ns().prop(8)),
        "no sample_unix_ms without a value"
    );
    // `ok` without a value is refused (U1).
    let error = h
        .txn(|m| {
            m.update_gauge(
                &spec,
                GaugeReading {
                    state: MetricState::Ok,
                    value: None,
                },
                "x",
                "x",
            )
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("metrics_profile_violation:U1"),
        "{error}"
    );
    h.assert_converged("gauge");
}

/// Two section 10.3 cases the fixtures do not isolate: a fill-form reset (`total_count` 0) that
/// writes a held position is T5, and an offset equal to its held neighbour is T1 — both are
/// profile operation rules, so they are reported before the generic duplicate-id check.
#[test]
fn fill_form_and_strict_offsets_are_profile_rules_checked_before_generic_apply() {
    let (store, _) = fixture_state("01-negotiated-cpu-graph.json");
    let refuse = |ops: Vec<Operation>| {
        TransactionCheck::apply_all(
            &mut store.clone_staging(),
            ns(),
            &SessionLedger::default(),
            &ops,
        )
        .unwrap_err()
    };
    let slot = ModelId::new(101);
    let rewrite = refuse(vec![Operation::ModelResetRange {
        id: slot,
        start_index: 0,
        items: vec![ModelItem::with_value(0u64, Value::Float64(1.0))],
        total_count: Some(0),
    }]);
    assert_eq!(
        rewrite.rule(),
        Some(srui_sdk::metrics::Rule::T5),
        "{rewrite:?}"
    );
    let same_offset = refuse(vec![Operation::ModelInsert {
        id: slot,
        index: 5,
        items: vec![ModelItem::with_value(4000u64, Value::Float64(1.0))],
    }]);
    assert_eq!(
        same_offset.rule(),
        Some(srui_sdk::metrics::Rule::T1),
        "{same_offset:?}"
    );
    // A base client reaches only the generic duplicate-id failure for the second.
    let mut base = store.clone_staging();
    assert!(base
        .apply_transaction(
            base.revision(),
            vec![Operation::ModelInsert {
                id: slot,
                index: 5,
                items: vec![ModelItem::with_value(4000u64, Value::Float64(1.0))],
            }],
        )
        .is_err());
}

#[test]
fn id_intervals_merge_and_never_forget() {
    let mut ids = IdIntervals::default();
    assert_eq!(ids.next_above(), Some(1));
    for id in [1, 2, 3, 10, 5, 4] {
        ids.insert(id);
    }
    assert_eq!(ids.interval_count(), 2);
    assert!((1..=5).all(|id| ids.contains(id)));
    assert!(!ids.contains(6) && !ids.contains(0) && ids.contains(10));
    assert_eq!(ids.next_above(), Some(11));
    for id in 6..10 {
        ids.insert(id);
    }
    assert_eq!(ids.interval_count(), 1);
    ids.insert(u64::MAX);
    assert_eq!(ids.next_above(), None);
    assert!(ids.contains(u64::MAX));
}

// =============================================================================================
// Verification round 1 regressions (probes C, D, E; ledger bound; fail-closed settlement)
// =============================================================================================

fn rule_of(store: &SemanticStore, ledger: &SessionLedger, ops: Vec<Operation>) -> Option<Rule> {
    TransactionCheck::apply_all(&mut store.clone_staging(), ns(), ledger, &ops)
        .err()
        .map(|e| {
            e.rule()
                .unwrap_or_else(|| panic!("generic, not a profile rule: {e:?}"))
        })
}

fn cpu_descriptor(id: u64, slot: u64, unit: &str) -> ModelItem {
    let p = |local: u32| ns().prop(local);
    ModelItem::new(
        id,
        Value::Null,
        [
            (p(17), Value::from(format!("host/x{id}").as_str())),
            (p(18), Value::from(format!("X{id}").as_str())),
            (p(19), Value::from("primary")),
            (p(20), Value::UnsignedInt(slot)),
            (p(21), Value::from("interval")),
            (p(9), Value::UnsignedInt(1000)),
            (p(10), Value::from("host")),
            (p(11), Value::from("host")),
            (p(1), Value::from(unit)),
        ],
    )
}

/// Spec 10.3: each descriptor reports D1 before D2. A descriptor that breaks both (a slot already
/// bound, and a unit its axis does not have) is D1; each alone gives its own rule.
#[test]
fn a_descriptor_reports_d1_before_d2() {
    let (store, _) = fixture_state("01-negotiated-cpu-graph.json");
    let ledger = SessionLedger::default();
    let insert = |item: ModelItem| {
        vec![Operation::ModelInsert {
            id: ModelId::new(100),
            index: 1,
            items: vec![item],
        }]
    };
    assert_eq!(
        rule_of(&store, &ledger, insert(cpu_descriptor(9, 101, "bytes"))),
        Some(Rule::D1)
    );
    assert_eq!(
        rule_of(&store, &ledger, insert(cpu_descriptor(9, 101, "percent"))),
        Some(Rule::D1)
    );
    assert_eq!(
        rule_of(&store, &ledger, insert(cpu_descriptor(9, 102, "bytes"))),
        Some(Rule::D2)
    );
    assert_eq!(
        rule_of(&store, &ledger, insert(cpu_descriptor(9, 102, "percent"))),
        None
    );
}

/// Spec 10.1 S2 "value kinds as tabled": a property of the wrong kind on a profile node is S2,
/// reported before the range or coupling rule that would otherwise see it. One case per kind
/// class on each carrier; the right kind with a bad value keeps its own rule.
#[test]
fn wrong_value_kinds_on_profile_nodes_are_s2() {
    let (graphs, _) = fixture_state("01-negotiated-cpu-graph.json");
    let (gauges, _) = fixture_state("04-gaps-and-staleness.json");
    let ledger = SessionLedger::default();
    let set = |node: u64, prop: PropertyRef, value: Value| {
        vec![Operation::set_property(NodeId::new(node), prop, value)]
    };
    let m = |local: u32| ns().prop(local);
    let cases: Vec<(&SemanticStore, Vec<Operation>, Option<Rule>, &str)> = vec![
        (
            &graphs,
            set(10, m(13), Value::from("60000")),
            Some(Rule::S2),
            "window_ms as string",
        ),
        (
            &graphs,
            set(10, m(13), Value::Float64(60000.0)),
            Some(Rule::S2),
            "window_ms as float",
        ),
        (
            &graphs,
            set(10, PropertyRef::LABEL, Value::UnsignedInt(5)),
            Some(Rule::S2),
            "label as uint",
        ),
        (
            &graphs,
            set(10, m(14), Value::from("percent")),
            Some(Rule::S2),
            "primary_axis as string",
        ),
        (
            &graphs,
            set(10, m(15), Value::List(vec![])),
            Some(Rule::S2),
            "secondary_axis as list",
        ),
        (
            &graphs,
            set(10, PropertyRef::VISIBILITY, Value::from("visible")),
            Some(Rule::S2),
            "visibility as string",
        ),
        (
            &graphs,
            set(10, m(13), Value::UnsignedInt(999)),
            Some(Rule::G1),
            "window_ms too small",
        ),
        (
            &gauges,
            set(40, m(2), Value::UnsignedInt(1)),
            Some(Rule::S2),
            "metric_state as uint",
        ),
        (
            &gauges,
            set(40, m(3), Value::from("37.4")),
            Some(Rule::S2),
            "metric_value as string",
        ),
        (
            &gauges,
            set(40, m(9), Value::SignedInt(1000)),
            Some(Rule::S2),
            "interval_ms as int",
        ),
        (
            &gauges,
            set(40, m(2), Value::from("bogus")),
            Some(Rule::U1),
            "unknown metric_state",
        ),
    ];
    for (store, ops, want, what) in cases {
        assert_eq!(rule_of(store, &ledger, ops), want, "{what}");
    }
    // sample_models (a list) is immutable on a graph, so its kind is checked at creation.
    let mut ops = operations(
        &load("05-window-bounds.json")["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "sixteenth-graph-in-a-session")
            .unwrap()["ops"],
    );
    let graph_at = ops
        .iter()
        .position(
            |op| matches!(op, Operation::CreateNode { node_type, .. } if *node_type == ns().ty(2)),
        )
        .expect("a SeriesGraph create_node");
    ops.truncate(graph_at + 2);
    let Operation::CreateNode { properties, .. } = &mut ops[graph_at] else {
        unreachable!()
    };
    for (prop, value) in properties.iter_mut() {
        if *prop == m(16) {
            *value = Value::UnsignedInt(101);
        }
    }
    let (store, _) = fixture_state("05-window-bounds.json");
    assert_eq!(
        rule_of(&store, &ledger, ops),
        Some(Rule::S2),
        "sample_models as uint"
    );
}

/// D4 (spec 4.3, 5.6): a slot rebound to a new series holds only items appended after its previous
/// binding ended. A sample appended under the old series earlier in the same transaction does not
/// survive the rebinding, even though it is new in this transaction (probe D).
#[test]
fn a_rebound_slot_keeps_no_sample_of_its_previous_series() {
    let (store, _) = fixture_state("01-negotiated-cpu-graph.json");
    let ledger = SessionLedger::default();
    let slot = ModelId::new(101);
    let append = |offset: u64| Operation::ModelInsert {
        id: slot,
        index: 0,
        items: vec![ModelItem::with_value(offset, Value::Float64(1.0))],
    };
    let unbind = Operation::ModelDelete {
        id: ModelId::new(100),
        index: Some(0),
        count: Some(1),
        item_ids: vec![],
    };
    let empty = |count: u64| Operation::ModelDelete {
        id: slot,
        index: Some(0),
        count: Some(count),
        item_ids: vec![],
    };
    let rebind = Operation::ModelInsert {
        id: ModelId::new(100),
        index: 0,
        items: vec![cpu_descriptor(2, 101, "percent")],
    };
    let fallback_rows = Operation::ModelDelete {
        id: ModelId::new(119),
        index: Some(0),
        count: Some(5),
        item_ids: vec![],
    };
    // Old samples emptied, then a sample appended under the old series, then rebinding: D4.
    assert_eq!(
        rule_of(
            &store,
            &ledger,
            vec![
                empty(5),
                append(5000),
                unbind.clone(),
                rebind.clone(),
                fallback_rows.clone()
            ]
        ),
        Some(Rule::D4)
    );
    // Emptied after unbinding and appended after rebinding: accepted.
    let ok = vec![
        unbind,
        empty(5),
        rebind,
        Operation::ModelInsert {
            id: slot,
            index: 0,
            items: vec![ModelItem::with_value(9000u64, Value::Float64(1.0))],
        },
        fallback_rows,
    ];
    assert_eq!(rule_of(&store, &ledger, ok), None);
}

/// The D1 history is bounded: writer ids cost one interval; sparse raw ids are refused fail-closed
/// once the ledger holds `MAX_LEDGER_INTERVALS` disjoint ranges.
#[test]
fn the_session_ledger_is_bounded() {
    let (store, _) = fixture_state("01-negotiated-cpu-graph.json");
    let mut ledger = SessionLedger::default();
    ledger.used_series_ids.insert(1);
    for i in 1..MAX_LEDGER_INTERVALS as u64 {
        ledger.used_series_ids.insert(1_000 + 2 * i);
    }
    assert_eq!(
        ledger.used_series_ids.interval_count(),
        MAX_LEDGER_INTERVALS
    );
    let insert = |id: u64| {
        vec![Operation::ModelInsert {
            id: ModelId::new(100),
            index: 1,
            items: vec![cpu_descriptor(id, 102, "percent")],
        }]
    };
    // Adjacent to an existing range: no new interval, accepted.
    assert!(
        TransactionCheck::apply_all(&mut store.clone_staging(), ns(), &ledger, &insert(2)).is_ok()
    );
    // A sparse id would be one interval too many: refused as a generic limit.
    let error = TransactionCheck::apply_all(
        &mut store.clone_staging(),
        ns(),
        &ledger,
        &insert(1u64 << 40),
    )
    .unwrap_err();
    assert!(matches!(error, CheckError::Generic(_)), "{error:?}");

    let mut h = Harness::new();
    let (graph, _) = cpu_graph(&mut h);
    for i in 0..20 {
        let id = h
            .txn(|m| {
                m.add_series(
                    &graph,
                    series_spec(&format!("host/s{i}"), &format!("S{i}"), Unit::Percent, 1000),
                )
            })
            .and_then(|id| h.txn(|m| m.remove_series(&graph, id)).map(|()| id));
        id.unwrap();
    }
    assert_eq!(
        h.profile.ledger().used_series_ids.interval_count(),
        1,
        "writer ids are contiguous"
    );
}

/// A refused `MetricsProfile::transaction` fails its session transaction closed even when the
/// closure swallows the error: the commit path's settlement returns the refusal.
#[test]
fn a_refused_profile_transaction_fails_the_session_transaction_closed() {
    let mut h = Harness::new();
    let (graph, _) = cpu_graph(&mut h);
    let mut ui = UiTransaction::new(h.server.clone_staging(), 10_000);
    let swallowed = h.profile.transaction(&mut ui, |m| {
        m.add_series(&graph, series_spec("host/x", "X", Unit::Bytes, 1000))
    });
    assert!(swallowed.is_err());
    let error = ui.settle_promoted_selections().unwrap_err();
    assert!(
        error.to_string().contains("metrics_profile_violation:D2"),
        "{error}"
    );
}

// =============================================================================================
// Verification round 2 regressions (probes P2-P4, P8; mutants V6-V9, V11, V12)
// =============================================================================================

fn with_prop(mut item: ModelItem, local: u32, value: Option<Value>) -> ModelItem {
    match value {
        Some(value) => item.set_property(ns().prop(local), value),
        None => {
            item.clear_property(ns().prop(local));
        }
    }
    item
}

/// D3 at the operation (spec 10.1, 10.3 step 1.1): a descriptor update keeps the series id and the
/// item value and changes, adds or removes only series_label, subject_label, denominator and
/// interval_ms (probe P2; mutant V6).
#[test]
fn a_descriptor_update_changes_only_the_four_mutable_properties() {
    let (store, _) = fixture_state("01-negotiated-cpu-graph.json");
    let ledger = SessionLedger::default();
    let current = store
        .get_model(ModelId::new(100))
        .unwrap()
        .get_item_by_index(0)
        .unwrap()
        .clone();
    let update = |item: ModelItem| {
        vec![Operation::ModelUpdate {
            id: ModelId::new(100),
            index: Some(0),
            items: vec![item],
        }]
    };
    let mut new_id = current.clone();
    new_id.item_id = ItemId::new(77);
    let mut new_value = current.clone();
    new_value.value = Value::from("not null");
    let cases = [
        (new_id, Some(Rule::D3), "series id"),
        (new_value, Some(Rule::D3), "item value"),
        (
            with_prop(current.clone(), 1, Some(Value::from("bytes"))),
            Some(Rule::D3),
            "unit",
        ),
        (
            with_prop(current.clone(), 17, Some(Value::from("host/cpu/other"))),
            Some(Rule::D3),
            "series_key",
        ),
        (
            with_prop(current.clone(), 19, Some(Value::from("secondary"))),
            Some(Rule::D3),
            "series_axis",
        ),
        (
            with_prop(current.clone(), 20, Some(Value::UnsignedInt(102))),
            Some(Rule::D3),
            "samples_model",
        ),
        (
            with_prop(current.clone(), 21, Some(Value::from("instant"))),
            Some(Rule::D3),
            "sample_kind",
        ),
        (
            with_prop(current.clone(), 10, Some(Value::from("disk:x"))),
            Some(Rule::D3),
            "subject_key",
        ),
        (
            with_prop(current.clone(), 21, None),
            Some(Rule::D3),
            "sample_kind removed",
        ),
        (
            with_prop(current.clone(), 13, Some(Value::UnsignedInt(60_000))),
            Some(Rule::D3),
            "window_ms added",
        ),
        (
            with_prop(current.clone(), 18, Some(Value::from("CPU load"))),
            None,
            "series_label",
        ),
        (
            with_prop(current.clone(), 11, Some(Value::from("this host"))),
            None,
            "subject_label",
        ),
        (
            with_prop(current.clone(), 7, None),
            None,
            "denominator removed",
        ),
        (
            with_prop(current.clone(), 9, Some(Value::UnsignedInt(2000))),
            None,
            "interval_ms",
        ),
    ];
    for (item, want, what) in cases {
        assert_eq!(rule_of(&store, &ledger, update(item)), want, "{what}");
    }
}

/// Where a wrong value kind is reported (spec 10.3 placement, completion note): a descriptor's
/// interval_ms is D1, its unit and series_axis are D2 (probe P3); an AxisSpec record of another
/// record type is G2 and sample_models elements that are not uint64 are S3 (probe P4).
#[test]
fn value_kinds_inside_descriptors_records_and_lists_keep_their_carriers_rules() {
    let (store, _) = fixture_state("01-negotiated-cpu-graph.json");
    let ledger = SessionLedger::default();
    let insert = |item: ModelItem| {
        vec![Operation::ModelInsert {
            id: ModelId::new(100),
            index: 1,
            items: vec![item],
        }]
    };
    let base = cpu_descriptor(9, 102, "percent");
    assert_eq!(
        rule_of(
            &store,
            &ledger,
            insert(with_prop(base.clone(), 9, Some(Value::from("1000"))))
        ),
        Some(Rule::D1)
    );
    assert_eq!(
        rule_of(
            &store,
            &ledger,
            insert(with_prop(base.clone(), 1, Some(Value::UnsignedInt(1))))
        ),
        Some(Rule::D2)
    );
    assert_eq!(
        rule_of(
            &store,
            &ledger,
            insert(with_prop(base, 19, Some(Value::UnsignedInt(1))))
        ),
        Some(Rule::D2)
    );
    // A record of another record type whose properties would make a valid share axis: only the
    // record-type check refuses it.
    let Value::Record(valid) = AxisSpec::share(Unit::Percent, 100.0).to_value(ns()) else {
        unreachable!()
    };
    let wrong_record = Value::Record(SmallRecord::new(ns().ty(3), valid.properties));
    assert_eq!(
        rule_of(
            &store,
            &ledger,
            vec![Operation::set_property(
                NodeId::new(10),
                ns().prop(14),
                wrong_record
            )]
        ),
        Some(Rule::G2)
    );
    let mut ops = operations(
        &load("05-window-bounds.json")["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "sixteenth-graph-in-a-session")
            .unwrap()["ops"],
    );
    let graph_at = ops
        .iter()
        .position(
            |op| matches!(op, Operation::CreateNode { node_type, .. } if *node_type == ns().ty(2)),
        )
        .unwrap();
    ops.truncate(graph_at + 2);
    if let Operation::CreateNode { properties, .. } = &mut ops[graph_at] {
        for (prop, value) in properties.iter_mut() {
            if *prop == ns().prop(16) {
                if let Value::List(slots) = value {
                    for slot in slots.iter_mut() {
                        *slot = Value::from("101");
                    }
                }
            }
        }
    }
    let (store05, _) = fixture_state("05-window-bounds.json");
    assert_eq!(rule_of(&store05, &ledger, ops), Some(Rule::S3));
}

/// S3: model_ref, epoch_unix_ms and sample_models of a graph cannot be set again, even to the same
/// value (mutant V7).
#[test]
fn graph_references_are_immutable() {
    let (store, _) = fixture_state("01-negotiated-cpu-graph.json");
    let ledger = SessionLedger::default();
    for (prop, value) in [
        (PropertyRef::MODEL_REF, Value::UnsignedInt(100)),
        (ns().prop(12), Value::UnsignedInt(EPOCH)),
    ] {
        assert_eq!(
            rule_of(
                &store,
                &ledger,
                vec![Operation::set_property(NodeId::new(10), prop, value)]
            ),
            Some(Rule::S3),
            "{prop}"
        );
        assert_eq!(
            rule_of(
                &store,
                &ledger,
                vec![Operation::clear_property(NodeId::new(10), prop)]
            ),
            Some(Rule::S3),
            "clear {prop}"
        );
    }
}

/// S4: at most 64 live Gauge nodes (mutant V8).
#[test]
fn a_session_holds_at_most_sixty_four_gauges() {
    let (store, _) = fixture_state("04-gaps-and-staleness.json");
    let ledger = SessionLedger::default();
    let template = store.get_node(NodeId::new(40)).unwrap().clone();
    let gauges = |count: u64| -> Vec<Operation> {
        (0..count)
            .flat_map(|i| {
                let node = NodeId::new(1000 + 2 * i);
                [
                    Operation::create_node(
                        node,
                        template.node_type,
                        Some(NodeId::new(1)),
                        None,
                        template.properties.clone(),
                    ),
                    Operation::create_node(
                        NodeId::new(1001 + 2 * i),
                        TypeRef::TEXT,
                        Some(node),
                        None,
                        [(PropertyRef::TEXT, Value::from("CPU: warming up"))],
                    ),
                ]
            })
            .collect()
    };
    assert_eq!(rule_of(&store, &ledger, gauges(63)), None, "64 gauges");
    assert_eq!(
        rule_of(&store, &ledger, gauges(64)),
        Some(Rule::S4),
        "65 gauges"
    );
}

/// T1 and T4 hold against the right neighbour of a fill-form reset (mutant V9).
#[test]
fn a_fill_is_checked_against_its_right_neighbour() {
    let store = SemanticStore::new();
    let ledger = SessionLedger::default();
    let slot = ModelId::new(500);
    let fill = |start: u64, items: Vec<ModelItem>| Operation::ModelResetRange {
        id: slot,
        start_index: start,
        items,
        total_count: Some(0),
    };
    let create = Operation::create_model(slot, ns().ty(4), 3);
    let stale = || Value::UnsignedInt(GapReason::Stale.code());
    assert_eq!(
        rule_of(
            &store,
            &ledger,
            vec![
                create.clone(),
                fill(2, vec![ModelItem::with_value(5000u64, Value::Float64(1.0))]),
                fill(
                    0,
                    vec![
                        ModelItem::with_value(1000u64, Value::Float64(1.0)),
                        ModelItem::with_value(6000u64, Value::Float64(1.0)),
                    ]
                ),
            ]
        ),
        Some(Rule::T1)
    );
    assert_eq!(
        rule_of(
            &store,
            &ledger,
            vec![
                create,
                fill(2, vec![ModelItem::with_value(5000u64, stale())]),
                fill(
                    0,
                    vec![
                        ModelItem::with_value(1000u64, Value::Float64(1.0)),
                        ModelItem::with_value(2000u64, stale()),
                    ]
                ),
            ]
        ),
        Some(Rule::T4)
    );
}

/// U1: sample_unix_ms only accompanies a value (mutant V11).
#[test]
fn a_gauge_sample_time_needs_a_value() {
    let (store, _) = fixture_state("04-gaps-and-staleness.json");
    assert_eq!(
        rule_of(
            &store,
            &SessionLedger::default(),
            vec![Operation::set_property(
                NodeId::new(40),
                ns().prop(8),
                Value::UnsignedInt(EPOCH)
            )]
        ),
        Some(Rule::U1)
    );
}

/// D4 bookkeeping survives later SeriesSet operations: a slot bound in this transaction keeps the
/// samples appended after it was bound when another series is added afterwards (mutant V12), and a
/// slot written while unbound and then bound keeps them (probe P8, the recorded interpretation).
#[test]
fn d4_fresh_samples_survive_unrelated_series_set_operations() {
    let mut h = Harness::new();
    let (graph, _) = cpu_graph(&mut h);
    h.txn(|m| {
        let c = m.add_series(
            &graph,
            series_spec("host/cpu/c", "CPU c", Unit::Percent, 1000),
        )?;
        m.record(&graph, c, 1000, Reading::Sample(1.0))?;
        m.add_series(
            &graph,
            series_spec("host/cpu/d", "CPU d", Unit::Percent, 1000),
        )?;
        Ok(())
    })
    .expect("a later add_series keeps the new series' fresh samples");
    h.assert_converged("d4 tracking");

    let (store, _) = fixture_state("01-negotiated-cpu-graph.json");
    let ops = vec![
        Operation::ModelInsert {
            id: ModelId::new(102),
            index: 0,
            items: vec![ModelItem::with_value(5000u64, Value::Float64(1.0))],
        },
        Operation::ModelInsert {
            id: ModelId::new(100),
            index: 1,
            items: vec![cpu_descriptor(2, 102, "percent")],
        },
        Operation::ModelInsert {
            id: ModelId::new(119),
            index: 5,
            items: vec![ModelItem::with_value(
                6u64,
                Value::List(vec!["X2".into(), "08:00:05".into(), "1.0%".into()]),
            )],
        },
    ];
    assert_eq!(rule_of(&store, &SessionLedger::default(), ops), None);
}

/// Any refusal inside a `MetricsProfile::transaction` closure fails it closed, whether it comes
/// from `apply` after the operation was staged (T6 count, probe P7) or from a writer method; a
/// closure that swallows it and returns Ok is still refused.
#[test]
fn every_swallowed_refusal_inside_the_closure_fails_closed() {
    let mut h = Harness::new();
    let graph = h
        .txn(|m| m.create_graph(graph_spec("Fast", AxisSpec::signed(Unit::Count), 900_000)))
        .unwrap();
    let fast = h
        .txn(|m| m.add_series(&graph, series_spec("host/fast", "Fast", Unit::Count, 50)))
        .unwrap();
    h.txn(|m| {
        m.replace_series(
            &graph,
            fast,
            &(0..900u64)
                .map(|i| (i * 50, Reading::Sample(1.0)))
                .collect::<Vec<_>>(),
        )
    })
    .unwrap();
    let revision = h.server.revision();
    let slot = graph.ids().slots[0];
    // After-op refusal: a 901st sample (T6 count) applied raw and swallowed.
    let error = h
        .txn(|m| {
            let refused = m.apply(Operation::ModelInsert {
                id: slot,
                index: 900,
                items: vec![ModelItem::with_value(45_000u64, Value::Float64(1.0))],
            });
            assert!(refused
                .unwrap_err()
                .to_string()
                .contains("metrics_profile_violation:T6"));
            Ok(())
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("metrics_profile_violation:T6"),
        "{error}"
    );
    // Writer refusal (T3 on a signed axis is impossible; use T1) swallowed.
    let error = h
        .txn(|m| {
            let _ = m.record(&graph, fast, 10, Reading::Sample(1.0));
            Ok(())
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("metrics_profile_violation:T1"),
        "{error}"
    );
    // Even outside the closure the UiTransaction stays failed.
    let mut ui = UiTransaction::new(h.server.clone_staging(), 10_000);
    let _ = h.profile.transaction(&mut ui, |m| {
        let _ = m.apply(Operation::ModelInsert {
            id: slot,
            index: 900,
            items: vec![ModelItem::with_value(45_000u64, Value::Float64(1.0))],
        });
        Ok(())
    });
    assert!(ui.settle_promoted_selections().is_err());
    assert_eq!(h.server.revision(), revision);
    assert_eq!(h.samples(&graph, 0).len(), 900);
    // `classify` tests a read without failing the transaction.
    h.txn(|m| {
        assert!(m.classify(&graph, fast, 10, Reading::Sample(1.0)).is_err());
        m.record(&graph, fast, 45_000, Reading::Sample(2.0))
    })
    .unwrap();
}

/// A graph can be removed through the writer: its rows, descriptors and samples go with it, so
/// later profile transactions stay valid (probe P5b's wedge needs a raw delete).
#[test]
fn remove_graph_leaves_no_owned_items_behind() {
    let mut h = Harness::new();
    let (graph, cpu) = cpu_graph(&mut h);
    h.txn(|m| m.record(&graph, cpu, 1000, Reading::Sample(5.0)))
        .unwrap();
    h.txn(|m| m.remove_graph(&graph)).unwrap();
    assert!(h.server.get_node(graph.node()).is_none());
    assert!(h.samples(&graph, 0).is_empty());
    for model in [graph.ids().fallback_model, graph.ids().series_set] {
        let held = h.server.get_model(model).unwrap();
        assert_eq!(
            (held.item_count(), held.cached_item_count()),
            (0, 0),
            "model {model} emptied"
        );
    }
    let next = h
        .txn(|m| {
            m.create_graph(GraphSpec {
                ids: GraphIds::sequential(NodeId::new(30), NodeId::new(31), 300),
                ..graph_spec("Next", AxisSpec::signed(Unit::Count), 60_000)
            })
        })
        .expect("the profile is still usable");
    assert_eq!(next.node(), NodeId::new(30));
    assert_eq!(
        h.profile.ledger().graphs_created,
        2,
        "a removed graph still counts (S4)"
    );
    h.assert_converged("remove graph");
}

/// One `MetricsProfile` serves one session: a profile transaction whose ledger was advanced by
/// another commit meanwhile is refused instead of building on a stale ledger. Since PX-072-G01 a
/// profile transaction alone never advances the ledger; only an admitted commit does.
#[test]
fn an_interleaved_ledger_update_is_refused() {
    let mut h = Harness::new();
    let (graph, _) = cpu_graph(&mut h);
    let mut outer = UiTransaction::new(h.server.clone_staging(), 10_000);
    let mut inner = UiTransaction::new(h.server.clone_staging(), 10_000);
    let profile = &h.profile;
    let server = &h.server;
    let result = profile.transaction(&mut outer, |m| {
        let before = profile.ledger();
        profile
            .transaction(&mut inner, |n| {
                n.add_series(&graph, series_spec("host/a", "A", Unit::Percent, 1000))
            })
            .expect("the inner transaction is valid");
        assert_eq!(
            profile.ledger(),
            before,
            "a profile transaction alone advances nothing"
        );
        // The inner transaction's commit is checked and admitted: now the ledger advances.
        profile
            .check(server, inner.operations(), &inner)
            .expect("the inner commit is accepted");
        profile.admitted(server.revision());
        assert_ne!(
            profile.ledger(),
            before,
            "an admitted commit advances the ledger"
        );
        m.add_series(&graph, series_spec("host/b", "B", Unit::Percent, 1000))
    });
    let error = result.unwrap_err();
    assert!(error.to_string().contains("ledger changed"), "{error}");
    assert!(outer.settle_promoted_selections().is_err());
}

/// A `TransactionCheck` latches its first refusal: a caller that ignores an after-operation
/// refusal (the operation is already staged) gets it again from every later `apply` and `finish`.
#[test]
fn a_transaction_check_latches_its_first_refusal() {
    let fixture = load("05-window-bounds.json");
    let mut store = SemanticStore::new();
    let mut ledger = SessionLedger::default();
    for txn in fixture["setup"].as_array().unwrap() {
        ledger = TransactionCheck::apply_all(&mut store, ns(), &ledger, &operations(&txn["ops"]))
            .expect("setup");
    }
    let ops = case_ops(&fixture, "append-at-cap-without-eviction");
    let mut check = TransactionCheck::begin(&store, ns(), &ledger);
    let first = check.apply(&mut store, &ops[0]).unwrap_err();
    assert_eq!(first.rule(), Some(Rule::T6));
    assert_eq!(check.failed().and_then(CheckError::rule), Some(Rule::T6));
    let harmless = Operation::set_property(NodeId::new(1), PropertyRef::LABEL, Value::from("x"));
    assert_eq!(
        check.apply(&mut store, &harmless).unwrap_err().rule(),
        Some(Rule::T6)
    );
    assert_eq!(check.finish(&store).unwrap_err().rule(), Some(Rule::T6));
}

// =============================================================================================
// PX-072-G01: the profile as the session's commit check
// =============================================================================================

/// A session's view of a fixture: the committed store and a profile fed every setup commit
/// through the commit check and its admission.
fn admitted_fixture_state(name: &str) -> (SemanticStore, MetricsProfile, Json) {
    let fixture = load(name);
    let profile = MetricsProfile::new(ns());
    let mut store = SemanticStore::new();
    for (index, txn) in fixture["setup"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let ops = operations(&txn["ops"]);
        let mut staged = store.clone_staging();
        staged
            .apply_transaction(staged.revision(), ops.clone())
            .unwrap_or_else(|e| panic!("{name}: setup {index} stages: {e}"));
        profile
            .check(&store, &ops, &staged)
            .unwrap_or_else(|e| panic!("{name}: setup {index} is admitted: {e}"));
        let base = store.revision();
        store = staged;
        profile.admitted(base);
    }
    (store, profile, fixture)
}

/// The outcome a session reaches: `generic` when staging fails (the session refuses before any
/// validator runs), else the commit check's `accept` or `refuse:<rule>`.
fn session_outcome(store: &SemanticStore, profile: &MetricsProfile, ops: &[Operation]) -> String {
    let mut staged = store.clone_staging();
    if staged
        .apply_transaction(staged.revision(), ops.to_vec())
        .is_err()
    {
        return "generic".to_string();
    }
    match profile.check(store, ops, &staged) {
        Ok(()) => "accept".to_string(),
        Err(error) => {
            let text = error.to_string();
            match text.split("metrics_profile_violation:").nth(1) {
                Some(rest) => format!("refuse:{}", rest.split(':').next().unwrap()),
                None => format!("generic-in-check:{text}"),
            }
        }
    }
}

/// Every PX-072 golden-fixture setup is admitted and its ledger matches a capable client's, and
/// every case reaches the outcome a capable client reports: accepted cases are accepted, refused
/// ones are refused with the same rule ID or by the generic staging every session runs first.
#[test]
fn the_commit_check_matches_a_capable_client_on_every_golden_fixture() {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for name in fixture_names() {
        let (store, profile, fixture) = admitted_fixture_state(&name);
        let (capable, _) = fixture_state(&name);
        let mut capable_ledger = SessionLedger::default();
        let mut replay = SemanticStore::new();
        for txn in fixture["setup"].as_array().into_iter().flatten() {
            capable_ledger = TransactionCheck::apply_all(
                &mut replay,
                ns(),
                &capable_ledger,
                &operations(&txn["ops"]),
            )
            .unwrap();
        }
        assert_eq!(profile.ledger(), capable_ledger, "{name}: admitted ledger");
        assert_eq!(capable.revision(), replay.revision());
        for case in fixture["cases"].as_array().into_iter().flatten() {
            let what = format!("{name} case {}", case["name"].as_str().unwrap());
            let ops = operations(&case["ops"]);
            let want = case["expect"]["capable"].as_str().unwrap();
            let ledger = profile.ledger();
            let got = session_outcome(&store, &profile, &ops);
            if got == "generic" {
                assert_ne!(want, "accept", "{what}: a session refuses generically");
            } else {
                assert_eq!(got, want, "{what}");
            }
            assert_eq!(
                profile.ledger(),
                ledger,
                "{what}: a check alone advances nothing"
            );
            *counts.entry(format!("{want} -> {got}")).or_default() += 1;
        }
    }
    println!("commit check over the golden fixtures: {counts:?}");
    let total: usize = counts.values().sum();
    assert_eq!(total, 74, "every fixture case");
}

/// Several checked calls in one session transaction share a working ledger carried on the
/// `UiTransaction`, since the profile's own ledger only moves on admission; a call refuses if an
/// admitted commit moved that ledger since the first call.
#[test]
fn checked_calls_in_one_transaction_share_a_working_ledger() {
    let mut h = Harness::new();
    let (graph, _) = cpu_graph(&mut h);
    let admitted = h.profile.ledger();
    let mut ui = UiTransaction::new(h.server.clone_staging(), 10_000);
    h.profile
        .transaction(&mut ui, |m| {
            m.create_graph(GraphSpec {
                ids: GraphIds::sequential(NodeId::new(20), NodeId::new(21), 200),
                ..graph_spec("Second", AxisSpec::signed(Unit::Count), 60_000)
            })
        })
        .unwrap();
    let seen = h
        .profile
        .transaction(&mut ui, |m| Ok(m.ledger().graphs_created))
        .unwrap();
    assert_eq!(
        seen,
        admitted.graphs_created + 1,
        "the second call sees the first's graph"
    );
    assert_eq!(h.profile.ledger(), admitted, "nothing admitted yet");

    // An admitted commit in between: the next call on `ui` refuses rather than build on it.
    let mut other = UiTransaction::new(h.server.clone_staging(), 10_000);
    h.profile
        .transaction(&mut other, |m| {
            m.add_series(&graph, series_spec("host/z", "Z", Unit::Percent, 1000))
        })
        .unwrap();
    h.profile
        .check(&h.server, other.operations(), &other)
        .unwrap();
    h.profile.admitted(h.server.revision());
    let error = h.profile.transaction(&mut ui, |_| Ok(())).unwrap_err();
    assert!(error.to_string().contains("ledger changed"), "{error}");
}

/// An admission that does not match the pending check (a profile shared between sessions, or a
/// path that skipped the check) never installs a ledger and never panics; the ledger may then miss a
/// commit, so every later commit that touches the profile is refused (VER1-F1).
#[test]
fn a_mismatched_admission_fails_closed_without_panicking() {
    let mut h = Harness::new();
    let (graph, series) = cpu_graph(&mut h);
    let admitted = h.profile.ledger();
    let mut ui = UiTransaction::new(h.server.clone_staging(), 10_000);
    h.profile
        .transaction(&mut ui, |m| {
            m.add_series(&graph, series_spec("host/y", "Y", Unit::Percent, 1000))
        })
        .unwrap();
    h.profile.check(&h.server, ui.operations(), &ui).unwrap();
    h.profile.admitted(h.server.revision().next());
    assert_eq!(
        h.profile.ledger(),
        admitted,
        "a mismatched admission installs nothing"
    );
    let mut read = UiTransaction::new(h.server.clone_staging(), 10_000);
    h.profile
        .transaction(&mut read, |m| {
            m.record(&graph, series, 1000, Reading::Sample(1.0))
        })
        .unwrap();
    let error = h
        .profile
        .check(&h.server, read.operations(), &read)
        .unwrap_err();
    assert!(error.to_string().contains("lost track"), "{error}");
    // A commit that does not touch the profile is unaffected.
    let mut plain = UiTransaction::new(h.server.clone_staging(), 10_000);
    plain
        .apply_op(&Operation::set_property(
            NodeId::new(1),
            PropertyRef::LABEL,
            Value::from("renamed"),
        ))
        .unwrap();
    h.profile
        .check(&h.server, plain.operations(), &plain)
        .unwrap();
}

/// xorshift64*: deterministic, dependency-free.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }
}

fn random_op(rng: &mut Rng, store: &SemanticStore) -> Operation {
    let mut nodes: Vec<NodeId> = store.iter_nodes().map(|n| n.id).collect();
    nodes.sort();
    nodes.push(NodeId::new(7000 + rng.below(3) as u64));
    let mut models: Vec<ModelId> = store.model_ids().collect();
    models.sort();
    models.push(ModelId::new(8000));
    let node = rng.pick(&nodes);
    let model = rng.pick(&models);
    let properties = [
        PropertyRef::LABEL,
        PropertyRef::TEXT,
        PropertyRef::MODEL_REF,
        PropertyRef::VALUE_DESCRIPTION,
        ns().prop(1 + rng.below(25) as u32),
    ];
    let property = rng.pick(&properties);
    let value = match rng.below(3) {
        0 => Value::from("x"),
        1 => Value::UnsignedInt(rng.pick(&models).get()),
        _ => Value::Float64(rng.below(200) as f64 - 50.0),
    };
    let item =
        || ModelItem::with_value(ItemId::new(1 + (rng_item() % 70_000)), Value::Float64(1.0));
    match rng.below(9) {
        0 | 1 => Operation::set_property(node, property, value),
        2 => Operation::clear_property(node, property),
        3 => {
            let ty = rng.pick(&[TypeRef::TEXT, TypeRef::TABLE, ns().ty(1), ns().ty(2)]);
            let props = if rng.below(2) == 0 {
                vec![(PropertyRef::MODEL_REF, Value::UnsignedInt(model.get()))]
            } else {
                vec![(property, value)]
            };
            Operation::create_node(
                NodeId::new(7000 + rng.below(3) as u64),
                ty,
                Some(node),
                None,
                props,
            )
        }
        4 => Operation::delete_node(node),
        5 => Operation::move_node(node, Some(rng.pick(&nodes)), None),
        6 => {
            let count = store.get_model(model).map_or(0, |m| m.item_count());
            Operation::ModelInsert {
                id: model,
                index: count,
                items: vec![item()],
            }
        }
        7 => Operation::ModelDelete {
            id: model,
            index: Some(0),
            count: Some(1),
            item_ids: vec![],
        },
        _ => Operation::create_model(
            ModelId::new(8000),
            rng.pick(&[TypeRef::TABLE, ns().ty(3), ns().ty(4)]),
            0,
        ),
    }
}

fn rng_item() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(7919, Ordering::Relaxed)
}

/// Differential proof for the commit check's skip rule (`touches_profile`): over random mixes of
/// standard and profile operations on three fixture states, a commit the check skips (no staging
/// copy) is one a capable client accepts with the ledger unchanged (never fail-open), and a
/// commit it replays gets exactly the capable client's outcome.
#[test]
fn a_skipped_commit_is_always_one_a_capable_client_accepts() {
    let mut rng = Rng(0x5eed_1234_abcd_0001);
    let (mut skipped, mut replayed, mut refused, mut generic) = (0, 0, 0, 0);
    for name in [
        "01-negotiated-cpu-graph.json",
        "05-window-bounds.json",
        "07-unsupported-client-fallback.json",
        "04-gaps-and-staleness.json",
    ] {
        let (store, profile, _) = admitted_fixture_state(name);
        let ledger = profile.ledger();
        for _ in 0..8000 {
            let ops: Vec<Operation> = (0..1 + rng.below(3))
                .map(|_| random_op(&mut rng, &store))
                .collect();
            let mut staged = store.clone_staging();
            if staged
                .apply_transaction(staged.revision(), ops.clone())
                .is_err()
            {
                generic += 1;
                continue;
            }
            let clones = profile.staging_clones();
            let checked = profile.check(&store, &ops, &staged);
            let capable =
                TransactionCheck::apply_all(&mut store.clone_staging(), ns(), &ledger, &ops);
            if profile.staging_clones() == clones {
                skipped += 1;
                assert!(checked.is_ok(), "{name}: skipped yet refused {ops:?}");
                assert_eq!(
                    capable.as_ref().ok(),
                    Some(&ledger),
                    "{name}: FAIL-OPEN skip of {ops:?}: capable {capable:?}"
                );
            } else {
                replayed += 1;
                assert_eq!(
                    checked.as_ref().err().map(ToString::to_string),
                    capable
                        .as_ref()
                        .err()
                        .map(|e| StoreError::from(e.clone()).to_string()),
                    "{name}: {ops:?}"
                );
                refused += usize::from(checked.is_err());
            }
            assert_eq!(profile.ledger(), ledger, "never admitted here");
        }
    }
    println!(
        "skip rule: {skipped} skipped, {replayed} replayed ({refused} refused), {generic} failed \
         staging"
    );
    assert!(
        skipped > 800 && replayed > 1000 && refused > 100,
        "both branches exercised"
    );
}
