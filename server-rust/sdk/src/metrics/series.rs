//! The bounded series store and writer of the metrics profile (spec 4.3, 5, 6, 8, 13 PX-072).
//!
//! A graph's samples live only in its `SampleSeries` models in the semantic store: the writer reads
//! the current contents from the staged replica and emits the generic operations that move it to
//! the next state, so a failed commit leaves nothing to roll back and no second buffer can drift.
//!
//! - One item per actual read ([`MetricsTxn::record`]): no tick without a read appends anything,
//!   the same read reported twice and a repeated gap reason are suppressed, and equal values from
//!   two reads are two samples (spec 5.2 "repeated-sample suppression").
//! - Exact retention: each append first evicts from the front (`MODEL_DELETE index 0 count k`)
//!   every sample older than *newest − `window_ms`* and enough to stay within 900 (T6).
//! - Replace is delete-then-insert, never a shrinking or emptying `MODEL_RESET_RANGE` (spec 5.3).
//! - Every change carries the Standard Widget fallback rows in the same transaction (F1–F4), so
//!   a base client always holds a valid, current `Table` (§11.1).
//!
//! Every operation goes through the profile [`TransactionCheck`], and the transaction-end rules
//! run when [`MetricsProfile::transaction`] returns, so the SDK refuses content that breaks a rule
//! before the session journals or broadcasts it (spec 10.2). Content written any other way is
//! judged by the profile's session commit check (`admission`, PX-072-G01) on every commit path.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use srui_semantic_tree::{
    ItemId, ModelId, ModelItem, NodeId, Operation, Property, PropertyRef, Revision, SemanticStore,
    SmallRecord, StandardSelectionMode, StoreError, TypeRef, Value,
};

use super::format::{format_clock, format_value, gap_cell, series_cell};
use super::validate::{check_domain, parse_axis, CheckError, SessionLedger, TransactionCheck};
use super::{
    props as p, types as t, GapReason, MetricState, MetricsNamespace, MetricsViolation, Rule,
    SampleKind, SeriesAxis, Unit, FALLBACK_COLUMNS, FALLBACK_DESCRIPTION, MAX_ABS_VALUE,
    MAX_FALLBACK_ROW_ID, MAX_FALLBACK_SAMPLES, MAX_OFFSET, MAX_SAMPLES_PER_SERIES,
    MAX_SERIES_PER_GRAPH, SLOTS_PER_GRAPH, STALE_AFTER_INTERVALS,
};
use crate::UiTransaction;

/// A series' identity: its descriptor's item id, unique in the session and never reused (D1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SeriesId(pub u64);

impl SeriesId {
    fn item(self) -> ItemId {
        ItemId::new(self.0)
    }
}

/// One read of a source (spec 5.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reading {
    /// A finite float64 sample.
    Sample(f64),
    /// The read could not state the figure; the gap lasts until the next item.
    Gap(GapReason),
}

impl Reading {
    fn value(self) -> Value {
        match self {
            Self::Sample(v) => Value::Float64(v),
            Self::Gap(reason) => Value::UnsignedInt(reason.code()),
        }
    }

    fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Float64(v) => Some(Self::Sample(*v)),
            Value::UnsignedInt(code) => GapReason::from_code(*code).map(Self::Gap),
            _ => None,
        }
    }
}

/// What [`MetricsTxn::record`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    /// One item was appended (with any evictions and fallback rows).
    Appended,
    /// Nothing was emitted: the same read again, or a gap that continues.
    Suppressed,
}

/// Rate from a monotonically increasing counter (spec 5.2, fixture 03): the first read, and any
/// read after a counter decrease or a lost baseline, is a `warming_up` gap — never a negative or
/// zero rate invented from a reset.
#[derive(Debug, Clone, Default)]
pub struct CounterRate {
    last: Option<(u64, u64)>,
}

impl CounterRate {
    /// Observes `counter` read at `offset_ms`; the rate is per second.
    pub fn observe(&mut self, offset_ms: u64, counter: u64) -> Reading {
        match self.last.replace((offset_ms, counter)) {
            Some((prev_offset, prev_counter))
                if counter >= prev_counter && offset_ms > prev_offset =>
            {
                Reading::Sample(
                    (counter - prev_counter) as f64 * 1000.0 / (offset_ms - prev_offset) as f64,
                )
            }
            _ => Reading::Gap(GapReason::WarmingUp),
        }
    }

    /// Forgets the baseline (pause, device reappearance); the next read warms up again.
    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// A value axis (spec 5.4, G2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisSpec {
    pub unit: Unit,
    /// `Some(range_max)` for a `share` axis (range_min is 0.0).
    pub share_max: Option<f64>,
    /// `true` for `signed`, `false` for `zero_based` (ignored for `share`).
    pub signed: bool,
}

impl AxisSpec {
    /// A `share` axis over [0, `range_max`].
    pub fn share(unit: Unit, range_max: f64) -> Self {
        Self {
            unit,
            share_max: Some(range_max),
            signed: false,
        }
    }

    /// A `zero_based` axis.
    pub fn zero_based(unit: Unit) -> Self {
        Self {
            unit,
            share_max: None,
            signed: false,
        }
    }

    /// A `signed` axis.
    pub fn signed(unit: Unit) -> Self {
        Self {
            unit,
            share_max: None,
            signed: true,
        }
    }

    /// The `AxisSpec` small record (spec 4.2).
    pub fn to_value(self, ns: MetricsNamespace) -> Value {
        let intent = match (self.share_max, self.signed) {
            (Some(_), _) => "share",
            (None, true) => "signed",
            (None, false) => "zero_based",
        };
        let mut properties = vec![
            Property::new(ns.prop(p::UNIT), self.unit.token().into()),
            Property::new(ns.prop(p::AXIS_INTENT), intent.into()),
        ];
        if let Some(max) = self.share_max {
            properties.push(Property::new(ns.prop(p::RANGE_MIN), Value::Float64(0.0)));
            properties.push(Property::new(ns.prop(p::RANGE_MAX), Value::Float64(max)));
        }
        Value::Record(SmallRecord::new(ns.ty(t::AXIS_SPEC), properties))
    }
}

/// The fixed node and model ids of one graph (spec 4.3 "fixed model slots", decision A2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphIds {
    pub node: NodeId,
    pub fallback_node: NodeId,
    pub series_set: ModelId,
    pub slots: [ModelId; SLOTS_PER_GRAPH],
    pub fallback_model: ModelId,
}

impl GraphIds {
    /// `first_model` is the `SeriesSet`, the next 18 the slots, the one after the fallback model.
    pub fn sequential(node: NodeId, fallback_node: NodeId, first_model: u64) -> Self {
        Self {
            node,
            fallback_node,
            series_set: ModelId::new(first_model),
            slots: std::array::from_fn(|i| ModelId::new(first_model + 1 + i as u64)),
            fallback_model: ModelId::new(first_model + 1 + SLOTS_PER_GRAPH as u64),
        }
    }
}

/// What a new `SeriesGraph` shows (spec 4.2, 5.1, 8.2 F1).
#[derive(Debug, Clone, PartialEq)]
pub struct GraphSpec {
    pub parent: NodeId,
    pub child_index: Option<usize>,
    pub ids: GraphIds,
    /// `label`, 1–64 bytes (`Network history`).
    pub label: String,
    /// `value_description`, 1–512 bytes: the A1 summary, maintained by the server.
    pub value_description: String,
    /// The fallback `Table` label (`CPU history samples`).
    pub fallback_label: String,
    /// Wall-clock instant of offset 0, captured when sampling starts; immutable (S3).
    pub epoch_unix_ms: u64,
    /// 1,000–900,000 ms.
    pub window_ms: u64,
    pub primary_axis: AxisSpec,
    pub secondary_axis: Option<AxisSpec>,
    /// Presentation offset of the fallback Time cells (the freshness line's time zone).
    pub utc_offset_seconds: i32,
}

/// What a new series is (spec 4.2 descriptor, 5.4, 5.6).
#[derive(Debug, Clone, PartialEq)]
pub struct SeriesSpec {
    pub key: String,
    pub label: String,
    pub axis: SeriesAxis,
    pub kind: SampleKind,
    pub interval_ms: u64,
    pub subject_key: String,
    pub subject_label: String,
    pub unit: Unit,
    pub denominator: Option<String>,
}

/// A created `SeriesGraph`. Cloning shares the fallback row-id allocator.
#[derive(Debug, Clone)]
pub struct SeriesGraph {
    ids: GraphIds,
    epoch_unix_ms: u64,
    window_ms: u64,
    utc_offset_seconds: i32,
    /// Next fallback row id; monotonic so a row id is never reused (F3: below 2^35).
    next_row_id: Arc<AtomicU64>,
}

impl SeriesGraph {
    pub fn ids(&self) -> &GraphIds {
        &self.ids
    }

    pub fn node(&self) -> NodeId {
        self.ids.node
    }

    pub fn epoch_unix_ms(&self) -> u64 {
        self.epoch_unix_ms
    }

    pub fn window_ms(&self) -> u64 {
        self.window_ms
    }
}

/// What a new `Gauge` is (spec 6, 8.1).
#[derive(Debug, Clone, PartialEq)]
pub struct GaugeSpec {
    pub node: NodeId,
    /// The fallback `Text` node (spec 8.1 S1).
    pub fallback_node: NodeId,
    pub parent: NodeId,
    pub child_index: Option<usize>,
    pub label: String,
    pub axis: AxisSpec,
    pub interval_ms: u64,
    pub subject_key: String,
    pub subject_label: String,
    pub denominator: Option<String>,
}

/// A gauge's current figure (spec 6, U1): the value and its source read time travel together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaugeReading {
    pub state: MetricState,
    /// `(metric_value, sample_unix_ms)`.
    pub value: Option<(f64, u64)>,
}

/// The profile as one session uses it: its namespace and the session-lifetime ledger (D1, S4).
///
/// It is also the session's [`crate::CommitValidator`] for the profile (PX-072-G01): register the
/// same `Arc<MetricsProfile>` with the session (sessiond's `SessionConfig::commit_validators` or
/// `Session::add_commit_validator`, or [`crate::Session::add_commit_validator`]) before any profile
/// content is written. Every commit is then judged on every commit path, and the ledger advances
/// only when a commit is admitted. A session transaction in which [`Self::transaction`] ran refuses
/// to commit on a session that does not run this profile as a validator.
#[derive(Debug)]
pub struct MetricsProfile {
    ns: MetricsNamespace,
    /// The ledger as of the last admitted commit that touched the profile.
    pub(super) ledger: Mutex<SessionLedger>,
    /// The ledger the last accepted commit check would leave, keyed by that commit's base
    /// revision; it replaces `ledger` when the session admits the commit.
    pub(super) pending: Mutex<Option<(Revision, SessionLedger)>>,
    /// Staging copies the commit check made: at most one per commit that touches the profile.
    pub(super) staging_clones: AtomicU64,
    /// Set when an admission did not match the pending check: the ledger may miss a commit, so
    /// every later commit that touches the profile is refused.
    pub(super) ledger_lost: AtomicBool,
}

impl MetricsProfile {
    /// The profile in a session that registered it under `ns` (spec 3.2 N1).
    pub fn new(ns: MetricsNamespace) -> Self {
        Self {
            ns,
            ledger: Mutex::new(SessionLedger::default()),
            pending: Mutex::new(None),
            staging_clones: AtomicU64::new(0),
            ledger_lost: AtomicBool::new(false),
        }
    }

    pub fn namespace(&self) -> MetricsNamespace {
        self.ns
    }

    /// A copy of the session-lifetime ledger as of the last admitted commit. Inside a
    /// [`MetricsProfile::transaction`] closure, [`MetricsTxn::ledger`] gives the working copy.
    pub fn ledger(&self) -> SessionLedger {
        self.ledger
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// How many staging copies of the committed store the commit check has made so far: one per
    /// checked commit that touches the profile, none for any other commit.
    pub fn staging_clones(&self) -> u64 {
        self.staging_clones.load(Ordering::Relaxed)
    }

    /// Runs `f` inside a session transaction's staged replica with every profile operation checked,
    /// then the transaction-end rules (spec 10.3). A refusal fails the session transaction, so
    /// nothing is journaled or broadcast (spec 10.2, §12.1).
    ///
    /// It fails closed at every level: any error returned by [`MetricsTxn::apply`] or by a
    /// [`MetricsTxn`] writer method is latched in the check and recorded on `ui`, so a closure that
    /// swallows it and returns `Ok` still gets this call refused, and the session transaction's
    /// settlement refuses the commit (`UiTransaction::settle_promoted_selections`, run by sessiond's
    /// `Session::transaction`/`transaction_with_result` and the SDK's `Session::transaction`/
    /// `transaction_custom`). A panic in `f` records a failure on `ui` before it unwinds, so even
    /// an application that catches the panic inside its session closure cannot commit what `f`
    /// staged. Use [`MetricsTxn::classify`] to test a read without that effect.
    ///
    /// Several calls in one session transaction are fine (several panels per commit, spec 5.1);
    /// each must leave the profile valid, since each runs the transaction-end rules. Profile
    /// content must be written only through [`MetricsTxn`]: a call refuses, fail-closed, when the
    /// session transaction applied, since the previous checked call (or since it began), an
    /// operation a profile operation rule covers: creating a profile node or model, editing a
    /// profile model, or writing a property of a profile node or in the profile namespace. That
    /// includes a property write on a node a later operation deleted, whose type can no longer be
    /// shown to be standard. Content written another way (a session transaction that never calls
    /// this, operations applied after the last call returns, a pre-built sessiond
    /// `Session::commit_transaction`) is judged by the profile's commit check (PX-072-G01), which
    /// every commit path of a session that registered the profile runs before journaling.
    ///
    /// The call marks `ui` as requiring this profile as a commit validator, so the transaction
    /// cannot commit on a session that does not run it. The ledger is not locked while `f` runs,
    /// and this call never advances it: the working ledger rides on `ui` to the next call, and the
    /// commit check advances the profile's ledger once the session admits the commit. A call is
    /// refused, fail-closed, if another commit advanced the ledger meanwhile (one
    /// `MetricsProfile` serves one session, whose commits are serialized).
    pub fn transaction<T, F>(&self, ui: &mut UiTransaction, f: F) -> Result<T, StoreError>
    where
        F: FnOnce(&mut MetricsTxn<'_>) -> Result<T, StoreError>,
    {
        ui.require_commit_validator(self);
        let watermark = ui.metrics_checked_ops();
        if let Some(&index) = ui.unapplied_ops().iter().find(|&&index| index >= watermark) {
            let error = StoreError::OperationError(format!(
                "metrics profile content must be written through MetricsTxn: operation {index} of \
                 this session transaction failed to apply, so its effect on the profile cannot be \
                 judged"
            ));
            ui.fail_closed(error.clone());
            return Err(error);
        }
        if let Some(index) = first_raw_profile_op(ui, self.ns, ui.operations(), watermark) {
            let error = StoreError::OperationError(format!(
                "metrics profile content must be written through MetricsTxn: operation {index} of \
                 this session transaction touched the profile outside the check"
            ));
            ui.fail_closed(error.clone());
            return Err(error);
        }
        let ledger_changed = || {
            StoreError::OperationError(
                "metrics profile ledger changed during this transaction: one MetricsProfile \
                 serves one session"
                    .to_string(),
            )
        };
        let admitted = self.ledger();
        let base = match &ui.metrics_ledger {
            Some((started_from, _)) if *started_from != admitted => {
                let error = ledger_changed();
                ui.fail_closed(error.clone());
                return Err(error);
            }
            Some((_, working)) => working.clone(),
            None => admitted.clone(),
        };
        let check = TransactionCheck::begin(ui, self.ns, &base);
        let mut txn = MetricsTxn {
            ui,
            check,
            ns: self.ns,
        };
        // A panic in `f` (even one the application later catches inside its session closure)
        // fails the transaction closed before unwinding, so its staged operations never commit.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&mut txn)));
        let MetricsTxn { ui, check, .. } = txn;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(payload) => {
                ui.fail_closed(StoreError::OperationError(
                    "a metrics profile transaction panicked".to_string(),
                ));
                std::panic::resume_unwind(payload);
            }
        };
        let result = outcome.and_then(|value| {
            check
                .finish(ui)
                .map(|next| (value, next))
                .map_err(StoreError::from)
        });
        let result = result.and_then(|(value, next)| {
            if self.ledger() != admitted {
                return Err(ledger_changed());
            }
            ui.metrics_ledger = Some((admitted, next));
            Ok(value)
        });
        match result {
            Ok(value) => {
                ui.set_metrics_checked_ops(ui.operations().len());
                Ok(value)
            }
            Err(error) => {
                ui.fail_closed(error.clone());
                Err(error)
            }
        }
    }

    /// What [`MetricsTxn::record`] would do with this read against a committed store, without a
    /// transaction: a sampler opens a session transaction only for a read that appends, so a
    /// repeated read costs no commit and no frame.
    pub fn classify_read(
        &self,
        store: &SemanticStore,
        graph: &SeriesGraph,
        series: SeriesId,
        offset_ms: u64,
        reading: Reading,
    ) -> Result<Recorded, StoreError> {
        classify(store, self.ns, graph, series, offset_ms, reading).map(|c| c.recorded)
    }
}

/// Profile writes inside one session transaction. See [`MetricsProfile::transaction`].
pub struct MetricsTxn<'a> {
    ui: &'a mut UiTransaction,
    check: TransactionCheck,
    ns: MetricsNamespace,
}

/// A descriptor read back from the `SeriesSet` (spec 4.2).
#[derive(Debug, Clone)]
struct Descriptor {
    id: ItemId,
    slot: ModelId,
    unit: Unit,
    label: String,
    interval_ms: u64,
    axis: SeriesAxis,
}

fn corrupt(detail: &str) -> StoreError {
    StoreError::OperationError(format!("metrics profile state is inconsistent: {detail}"))
}

impl MetricsTxn<'_> {
    /// The staged replica.
    pub fn store(&self) -> &SemanticStore {
        self.ui
    }

    /// Operations recorded in the whole session transaction so far.
    pub fn op_count(&self) -> usize {
        self.ui.op_count()
    }

    /// Applies one operation through the profile check. Any refusal fails the transaction closed
    /// (see [`MetricsProfile::transaction`]).
    pub fn apply(&mut self, op: Operation) -> Result<(), StoreError> {
        let result = self.check.apply(self.ui, &op).map_err(StoreError::from);
        self.latched(result)
    }

    /// The working ledger, including this transaction's operations so far.
    pub fn ledger(&self) -> &SessionLedger {
        self.check.ledger()
    }

    /// What [`Self::record`] would do with this read against the staged replica, without emitting
    /// anything or failing the transaction: test a read before recording it.
    pub fn classify(
        &self,
        graph: &SeriesGraph,
        series: SeriesId,
        offset_ms: u64,
        reading: Reading,
    ) -> Result<Recorded, StoreError> {
        classify(self.ui, self.ns, graph, series, offset_ms, reading).map(|c| c.recorded)
    }

    /// Latches any error: the check refuses at `finish` and `ui` refuses at settlement, so a
    /// swallowed error (and any operations a writer staged before it) can never commit.
    fn latched<T>(&mut self, result: Result<T, StoreError>) -> Result<T, StoreError> {
        if let Err(error) = &result {
            self.check.latch(CheckError::Generic(error.clone()));
            self.ui.fail_closed(error.clone());
        }
        result
    }

    // -----------------------------------------------------------------------------------------
    // Graphs and series
    // -----------------------------------------------------------------------------------------

    /// Creates a graph with its `SeriesSet`, its 18 slots, and its fallback `Table` (spec 4.3).
    pub fn create_graph(&mut self, spec: GraphSpec) -> Result<SeriesGraph, StoreError> {
        let result = self.create_graph_inner(spec);
        self.latched(result)
    }

    fn create_graph_inner(&mut self, spec: GraphSpec) -> Result<SeriesGraph, StoreError> {
        let ns = self.ns;
        let ids = spec.ids.clone();
        self.apply(Operation::create_model(
            ids.series_set,
            ns.ty(t::SERIES_SET),
            0,
        ))?;
        for slot in ids.slots {
            self.apply(Operation::create_model(slot, ns.ty(t::SAMPLE_SERIES), 0))?;
        }
        self.apply(Operation::create_model(
            ids.fallback_model,
            TypeRef::TABLE,
            0,
        ))?;

        let mut properties = vec![
            (PropertyRef::LABEL, Value::from(spec.label.as_str())),
            (
                PropertyRef::VALUE_DESCRIPTION,
                Value::from(spec.value_description.as_str()),
            ),
            (
                PropertyRef::MODEL_REF,
                Value::UnsignedInt(ids.series_set.get()),
            ),
            (
                ns.prop(p::EPOCH_UNIX_MS),
                Value::UnsignedInt(spec.epoch_unix_ms),
            ),
            (ns.prop(p::WINDOW_MS), Value::UnsignedInt(spec.window_ms)),
            (ns.prop(p::PRIMARY_AXIS), spec.primary_axis.to_value(ns)),
            (
                ns.prop(p::SAMPLE_MODELS),
                Value::List(
                    ids.slots
                        .iter()
                        .map(|slot| Value::UnsignedInt(slot.get()))
                        .collect(),
                ),
            ),
        ];
        if let Some(axis) = spec.secondary_axis {
            properties.push((ns.prop(p::SECONDARY_AXIS), axis.to_value(ns)));
        }
        self.apply(Operation::create_node(
            ids.node,
            ns.ty(t::SERIES_GRAPH),
            Some(spec.parent),
            spec.child_index,
            properties,
        ))?;
        self.apply(Operation::create_node(
            ids.fallback_node,
            TypeRef::TABLE,
            Some(ids.node),
            None,
            [
                (
                    PropertyRef::LABEL,
                    Value::from(spec.fallback_label.as_str()),
                ),
                (
                    PropertyRef::ACCESSIBLE_DESCRIPTION,
                    Value::from(FALLBACK_DESCRIPTION),
                ),
                (
                    PropertyRef::COLUMNS,
                    Value::List(FALLBACK_COLUMNS.iter().map(|c| Value::from(*c)).collect()),
                ),
                (
                    PropertyRef::SELECTION_MODE,
                    Value::EnumToken(StandardSelectionMode::None.into()),
                ),
                (
                    PropertyRef::MODEL_REF,
                    Value::UnsignedInt(ids.fallback_model.get()),
                ),
            ],
        ))?;
        Ok(SeriesGraph {
            ids,
            epoch_unix_ms: spec.epoch_unix_ms,
            window_ms: spec.window_ms,
            utc_offset_seconds: spec.utc_offset_seconds,
            next_row_id: Arc::new(AtomicU64::new(1)),
        })
    }

    /// Replaces the graph's A1 summary (`value_description`).
    pub fn set_value_description(
        &mut self,
        graph: &SeriesGraph,
        text: impl Into<String>,
    ) -> Result<(), StoreError> {
        let result = self.set_value_description_inner(graph, text);
        self.latched(result)
    }

    fn set_value_description_inner(
        &mut self,
        graph: &SeriesGraph,
        text: impl Into<String>,
    ) -> Result<(), StoreError> {
        self.apply(Operation::set_property(
            graph.ids.node,
            PropertyRef::VALUE_DESCRIPTION,
            Value::String(text.into()),
        ))
    }

    /// Adds a series at the end of the legend, bound to a free slot (spec 4.3, D1, D4).
    pub fn add_series(
        &mut self,
        graph: &SeriesGraph,
        spec: SeriesSpec,
    ) -> Result<SeriesId, StoreError> {
        let result = self.add_series_inner(graph, spec);
        self.latched(result)
    }

    fn add_series_inner(
        &mut self,
        graph: &SeriesGraph,
        spec: SeriesSpec,
    ) -> Result<SeriesId, StoreError> {
        let ns = self.ns;
        let descriptors = self.descriptors(graph)?;
        if descriptors.len() >= MAX_SERIES_PER_GRAPH {
            return Err(MetricsViolation::new(Rule::D1, "a graph shows at most 18 series").into());
        }
        let slot = graph
            .ids
            .slots
            .iter()
            .copied()
            .find(|slot| descriptors.iter().all(|d| d.slot != *slot))
            .ok_or_else(|| corrupt("fewer than 18 descriptors but no free slot"))?;
        if self.item_count(slot)? != 0 {
            return Err(corrupt("an unbound slot holds samples"));
        }
        let id = self
            .check
            .ledger()
            .used_series_ids
            .next_above()
            .ok_or_else(|| corrupt("series id space exhausted"))?;
        let mut properties = vec![
            (ns.prop(p::SERIES_KEY), Value::String(spec.key)),
            (ns.prop(p::SERIES_LABEL), Value::String(spec.label)),
            (ns.prop(p::SERIES_AXIS), spec.axis.token().into()),
            (ns.prop(p::SAMPLES_MODEL), Value::UnsignedInt(slot.get())),
            (ns.prop(p::SAMPLE_KIND), spec.kind.token().into()),
            (
                ns.prop(p::INTERVAL_MS),
                Value::UnsignedInt(spec.interval_ms),
            ),
            (ns.prop(p::SUBJECT_KEY), Value::String(spec.subject_key)),
            (ns.prop(p::SUBJECT_LABEL), Value::String(spec.subject_label)),
            (ns.prop(p::UNIT), spec.unit.token().into()),
        ];
        if let Some(denominator) = spec.denominator {
            properties.push((ns.prop(p::DENOMINATOR), Value::String(denominator)));
        }
        self.apply(Operation::ModelInsert {
            id: graph.ids.series_set,
            index: descriptors.len() as u64,
            items: vec![ModelItem::new(id, Value::Null, properties)],
        })?;
        Ok(SeriesId(id))
    }

    /// Removes a series: its descriptor, its samples (the slot becomes free) and its fallback rows,
    /// in one transaction (spec 4.3, D4, F2).
    pub fn remove_series(
        &mut self,
        graph: &SeriesGraph,
        series: SeriesId,
    ) -> Result<(), StoreError> {
        let result = self.remove_series_inner(graph, series);
        self.latched(result)
    }

    fn remove_series_inner(
        &mut self,
        graph: &SeriesGraph,
        series: SeriesId,
    ) -> Result<(), StoreError> {
        let descriptors = self.descriptors(graph)?;
        let position = Self::position(&descriptors, series)?;
        let slot = descriptors[position].slot;
        let samples = self.item_count(slot)?;
        let block_start = self.block_start(&descriptors[..position])?;
        let rows = fallback_rows_for(samples);
        self.apply(Operation::ModelDelete {
            id: graph.ids.series_set,
            index: Some(position as u64),
            count: Some(1),
            item_ids: Vec::new(),
        })?;
        self.delete_range(slot, 0, samples)?;
        self.delete_range(graph.ids.fallback_model, block_start, rows)
    }

    /// Removes a graph: its fallback rows, its descriptors and samples, then the graph node and its
    /// fallback `Table`, in one transaction (S3: no profile model it owned may keep items). Its 20
    /// models stay in the store (the wire has no model deletion, spec 4.3) and the writer never
    /// reuses them; the graph still counts toward the 16 a session may create (S4).
    pub fn remove_graph(&mut self, graph: &SeriesGraph) -> Result<(), StoreError> {
        let result = self.remove_graph_inner(graph);
        self.latched(result)
    }

    fn remove_graph_inner(&mut self, graph: &SeriesGraph) -> Result<(), StoreError> {
        let descriptors = self.descriptors(graph)?;
        let rows = self.item_count(graph.ids.fallback_model)?;
        self.delete_range(graph.ids.fallback_model, 0, rows)?;
        self.delete_range(graph.ids.series_set, 0, descriptors.len() as u64)?;
        for slot in graph.ids.slots {
            let samples = self.item_count(slot)?;
            self.delete_range(slot, 0, samples)?;
        }
        self.apply(Operation::delete_node(graph.ids.node))
    }

    /// Appends one read of `series` taken at `offset_ms` on the graph's monotonic timeline
    /// (the source timestamp, spec 5.1), evicting first to keep exact retention (T6), and keeps the
    /// fallback rows equal to the newest 60 items (F2, F4).
    ///
    /// Returns [`Recorded::Suppressed`] and emits nothing when the read is the newest item again
    /// (same offset and value) or a gap whose reason is already the ongoing gap (T4). A different
    /// value at a held offset, an offset that goes backwards, or a value its axis does not admit is
    /// refused before any operation is emitted.
    pub fn record(
        &mut self,
        graph: &SeriesGraph,
        series: SeriesId,
        offset_ms: u64,
        reading: Reading,
    ) -> Result<Recorded, StoreError> {
        let result = self.record_inner(graph, series, offset_ms, reading);
        self.latched(result)
    }

    fn record_inner(
        &mut self,
        graph: &SeriesGraph,
        series: SeriesId,
        offset_ms: u64,
        reading: Reading,
    ) -> Result<Recorded, StoreError> {
        let Classified {
            recorded,
            descriptors,
            position,
            held,
        } = classify(self.ui, self.ns, graph, series, offset_ms, reading)?;
        if recorded == Recorded::Suppressed {
            return Ok(recorded);
        }
        let descriptor = descriptors[position].clone();
        let value = reading.value();

        let count = held.len() as u64;
        let mut evict = if offset_ms >= graph.window_ms {
            let cutoff = offset_ms - graph.window_ms;
            held.iter()
                .take_while(|(offset, _)| *offset < cutoff)
                .count() as u64
        } else {
            0
        };
        if count - evict + 1 > MAX_SAMPLES_PER_SERIES {
            evict = count + 1 - MAX_SAMPLES_PER_SERIES;
        }
        let block_start = self.block_start(&descriptors[..position])?;
        let old_rows = fallback_rows_for(count);
        let new_rows = fallback_rows_for(count - evict + 1);
        let drop_rows = old_rows + 1 - new_rows;
        let kept_rows = old_rows - drop_rows;

        self.delete_range(descriptor.slot, 0, evict)?;
        self.apply(Operation::ModelInsert {
            id: descriptor.slot,
            index: count - evict,
            items: vec![ModelItem::with_value(offset_ms, value)],
        })?;

        let fallback = graph.ids.fallback_model;
        self.delete_range(fallback, block_start, drop_rows)?;
        if let Some((last_offset, last_value)) = held.last() {
            // The ongoing gap ended: its row gains its duration (F4).
            if let (Value::UnsignedInt(code), true) = (last_value, kept_rows > 0) {
                let index = block_start + kept_rows - 1;
                let row_id = self.row_id_at(fallback, index)?;
                let reason = GapReason::from_code(*code).ok_or_else(|| corrupt("gap code"))?;
                let cell = gap_cell(reason, Some(offset_ms - last_offset));
                let row = self.row(graph, &descriptor, row_id, *last_offset, cell);
                self.apply(Operation::ModelUpdate {
                    id: fallback,
                    index: Some(index),
                    items: vec![row],
                })?;
            }
        }
        let row_id = Self::next_row_id(graph)?;
        let cell = value_cell(descriptor.unit, reading, None);
        let row = self.row(graph, &descriptor, row_id, offset_ms, cell);
        self.apply(Operation::ModelInsert {
            id: fallback,
            index: block_start + kept_rows,
            items: vec![row],
        })?;
        Ok(Recorded::Appended)
    }

    /// Appends a `stale` gap when no successful read (a sample or a `warming_up` baseline) is
    /// newer than `STALE_AFTER_INTERVALS` intervals before `now_offset_ms` — the server's own timer
    /// (spec 5.2 code 7, 5.7). A series that is already stale, paused or empty is left alone.
    ///
    /// The last successful read is derived from the held items, so a repeated `warming_up`
    /// baseline that [`Self::record`] suppressed (T4) is not seen: a series that keeps warming up
    /// would be marked stale. A writer that records such reads uses
    /// [`Self::mark_stale_if_due_after`] with the offset of its last successful read.
    pub fn mark_stale_if_due(
        &mut self,
        graph: &SeriesGraph,
        series: SeriesId,
        now_offset_ms: u64,
    ) -> Result<bool, StoreError> {
        let result = self.mark_stale_if_due_inner(graph, series, now_offset_ms, None);
        self.latched(result)
    }

    /// [`Self::mark_stale_if_due`], with the offset of the last successful read the writer took
    /// (`last_success_ms`, a sample or a `warming_up` baseline, recorded or suppressed): the
    /// deadline counts from the later of it and the newest successful item held (PX-073-G01).
    /// A suppressed repeated baseline therefore refreshes the deadline as an appended one does.
    /// A held failure never stands in for a success here, even when it is all the window holds:
    /// a writer that tracks its own last success (every success it wrote is at or before it)
    /// gets exactly the deadline `last_success_ms + 3 × interval_ms`, and the gap is written at
    /// any `now_offset_ms` at or after it that follows the newest held item.
    pub fn mark_stale_if_due_after(
        &mut self,
        graph: &SeriesGraph,
        series: SeriesId,
        now_offset_ms: u64,
        last_success_ms: Option<u64>,
    ) -> Result<bool, StoreError> {
        let result = self.mark_stale_if_due_inner(graph, series, now_offset_ms, last_success_ms);
        self.latched(result)
    }

    fn mark_stale_if_due_inner(
        &mut self,
        graph: &SeriesGraph,
        series: SeriesId,
        now_offset_ms: u64,
        last_success_ms: Option<u64>,
    ) -> Result<bool, StoreError> {
        let descriptors = self.descriptors(graph)?;
        let descriptor = descriptors[Self::position(&descriptors, series)?].clone();
        let held = self.held(descriptor.slot)?;
        let Some((last_offset, last_value)) = held.last() else {
            return Ok(false);
        };
        if matches!(
            Reading::from_value(last_value),
            Some(Reading::Gap(GapReason::Stale | GapReason::Paused))
        ) {
            return Ok(false);
        }
        // Only an item that is a success competes with the writer's own last success. The oldest
        // held item stands in only when neither exists: after a pause longer than the window and
        // failed reads, the window may hold nothing but a failure, whose offset is no success and
        // must not move the writer's deadline (Codex review of PR #139).
        let held_success = held
            .iter()
            .rev()
            .find(|(_, value)| {
                matches!(
                    Reading::from_value(value),
                    Some(Reading::Sample(_) | Reading::Gap(GapReason::WarmingUp))
                )
            })
            .map(|(offset, _)| *offset);
        let last_success = match (last_success_ms, held_success) {
            (Some(writer), Some(held)) => writer.max(held),
            (Some(writer), None) => writer,
            (None, Some(held)) => held,
            (None, None) => held[0].0,
        };
        let deadline = last_success.saturating_add(descriptor.interval_ms * STALE_AFTER_INTERVALS);
        if now_offset_ms < deadline || now_offset_ms <= *last_offset {
            return Ok(false);
        }
        self.record(graph, series, now_offset_ms, Reading::Gap(GapReason::Stale))?;
        Ok(true)
    }

    /// Rebuilds a series' contents (for example after the collector restarts) by delete-then-insert
    /// in this transaction: never a shrinking or emptying `MODEL_RESET_RANGE` (spec 5.3, F2).
    pub fn replace_series(
        &mut self,
        graph: &SeriesGraph,
        series: SeriesId,
        readings: &[(u64, Reading)],
    ) -> Result<(), StoreError> {
        let result = self.replace_series_inner(graph, series, readings);
        self.latched(result)
    }

    fn replace_series_inner(
        &mut self,
        graph: &SeriesGraph,
        series: SeriesId,
        readings: &[(u64, Reading)],
    ) -> Result<(), StoreError> {
        if readings.len() as u64 > MAX_SAMPLES_PER_SERIES {
            return Err(violation(Rule::T6, "a series holds at most 900 samples"));
        }
        let descriptors = self.descriptors(graph)?;
        let position = Self::position(&descriptors, series)?;
        let descriptor = descriptors[position].clone();
        let count = self.item_count(descriptor.slot)?;
        let block_start = self.block_start(&descriptors[..position])?;

        self.delete_range(descriptor.slot, 0, count)?;
        if !readings.is_empty() {
            self.apply(Operation::ModelInsert {
                id: descriptor.slot,
                index: 0,
                items: readings
                    .iter()
                    .map(|(offset, reading)| ModelItem::with_value(*offset, reading.value()))
                    .collect(),
            })?;
        }
        let fallback = graph.ids.fallback_model;
        self.delete_range(fallback, block_start, fallback_rows_for(count))?;
        let first = readings.len().saturating_sub(MAX_FALLBACK_SAMPLES);
        let mut rows = Vec::new();
        for (index, (offset, reading)) in readings.iter().enumerate().skip(first) {
            let next = readings.get(index + 1).map(|(next, _)| next - offset);
            let cell = value_cell(descriptor.unit, *reading, next);
            rows.push(self.row(graph, &descriptor, Self::next_row_id(graph)?, *offset, cell));
        }
        if !rows.is_empty() {
            self.apply(Operation::ModelInsert {
                id: fallback,
                index: block_start,
                items: rows,
            })?;
        }
        Ok(())
    }

    // -----------------------------------------------------------------------------------------
    // Gauges
    // -----------------------------------------------------------------------------------------

    /// Creates a `Gauge` with its fallback `Text` (spec 6, 8.1).
    pub fn create_gauge(
        &mut self,
        spec: &GaugeSpec,
        reading: GaugeReading,
        value_description: &str,
        fallback_text: &str,
    ) -> Result<(), StoreError> {
        let result = self.create_gauge_inner(spec, reading, value_description, fallback_text);
        self.latched(result)
    }

    fn create_gauge_inner(
        &mut self,
        spec: &GaugeSpec,
        reading: GaugeReading,
        value_description: &str,
        fallback_text: &str,
    ) -> Result<(), StoreError> {
        let ns = self.ns;
        let mut properties = vec![
            (PropertyRef::LABEL, Value::from(spec.label.as_str())),
            (
                PropertyRef::VALUE_DESCRIPTION,
                Value::from(value_description),
            ),
            (ns.prop(p::PRIMARY_AXIS), spec.axis.to_value(ns)),
            (ns.prop(p::METRIC_STATE), reading.state.token().into()),
            (
                ns.prop(p::INTERVAL_MS),
                Value::UnsignedInt(spec.interval_ms),
            ),
            (
                ns.prop(p::SUBJECT_KEY),
                Value::from(spec.subject_key.as_str()),
            ),
            (
                ns.prop(p::SUBJECT_LABEL),
                Value::from(spec.subject_label.as_str()),
            ),
        ];
        if let Some(denominator) = &spec.denominator {
            properties.push((ns.prop(p::DENOMINATOR), Value::from(denominator.as_str())));
        }
        if let Some((value, sampled)) = reading.value {
            properties.push((ns.prop(p::METRIC_VALUE), Value::Float64(value)));
            properties.push((ns.prop(p::SAMPLE_UNIX_MS), Value::UnsignedInt(sampled)));
        }
        self.apply(Operation::create_node(
            spec.node,
            ns.ty(t::GAUGE),
            Some(spec.parent),
            spec.child_index,
            properties,
        ))?;
        self.apply(Operation::create_node(
            spec.fallback_node,
            TypeRef::TEXT,
            Some(spec.node),
            None,
            [(PropertyRef::TEXT, Value::from(fallback_text))],
        ))
    }

    /// Publishes a gauge's new figure, summary and fallback sentence (spec 6, U1).
    pub fn update_gauge(
        &mut self,
        spec: &GaugeSpec,
        reading: GaugeReading,
        value_description: &str,
        fallback_text: &str,
    ) -> Result<(), StoreError> {
        let result = self.update_gauge_inner(spec, reading, value_description, fallback_text);
        self.latched(result)
    }

    fn update_gauge_inner(
        &mut self,
        spec: &GaugeSpec,
        reading: GaugeReading,
        value_description: &str,
        fallback_text: &str,
    ) -> Result<(), StoreError> {
        let ns = self.ns;
        self.apply(Operation::set_property(
            spec.node,
            ns.prop(p::METRIC_STATE),
            reading.state.token(),
        ))?;
        match reading.value {
            Some((value, sampled)) => {
                self.apply(Operation::set_property(
                    spec.node,
                    ns.prop(p::METRIC_VALUE),
                    Value::Float64(value),
                ))?;
                self.apply(Operation::set_property(
                    spec.node,
                    ns.prop(p::SAMPLE_UNIX_MS),
                    Value::UnsignedInt(sampled),
                ))?;
            }
            None => {
                for local in [p::METRIC_VALUE, p::SAMPLE_UNIX_MS] {
                    let present = self
                        .ui
                        .get_node(spec.node)
                        .is_some_and(|node| node.has_property(ns.prop(local)));
                    if present {
                        self.apply(Operation::clear_property(spec.node, ns.prop(local)))?;
                    }
                }
            }
        }
        self.apply(Operation::set_property(
            spec.node,
            PropertyRef::VALUE_DESCRIPTION,
            value_description,
        ))?;
        self.apply(Operation::set_property(
            spec.fallback_node,
            PropertyRef::TEXT,
            fallback_text,
        ))
    }

    // -----------------------------------------------------------------------------------------
    // Reading the replica
    // -----------------------------------------------------------------------------------------

    fn position(descriptors: &[Descriptor], series: SeriesId) -> Result<usize, StoreError> {
        descriptors
            .iter()
            .position(|d| d.id == series.item())
            .ok_or(StoreError::ItemNotFound(series.item()))
    }

    fn descriptors(&self, graph: &SeriesGraph) -> Result<Vec<Descriptor>, StoreError> {
        descriptors(self.ui, self.ns, graph)
    }

    fn item_count(&self, model: ModelId) -> Result<u64, StoreError> {
        self.ui
            .get_model(model)
            .map(|m| m.item_count())
            .ok_or(StoreError::ModelNotFound(model))
    }

    fn held(&self, model: ModelId) -> Result<Vec<(u64, Value)>, StoreError> {
        held(self.ui, model)
    }

    /// The fallback index where a series' block starts: the rows of every earlier series (F2).
    fn block_start(&self, earlier: &[Descriptor]) -> Result<u64, StoreError> {
        earlier.iter().try_fold(0, |sum, d| {
            Ok(sum + fallback_rows_for(self.item_count(d.slot)?))
        })
    }

    fn row_id_at(&self, model: ModelId, index: u64) -> Result<ItemId, StoreError> {
        self.ui
            .get_model(model)
            .and_then(|m| m.get_item_by_index(index))
            .map(|item| item.item_id)
            .ok_or_else(|| corrupt("fallback row missing"))
    }

    fn next_row_id(graph: &SeriesGraph) -> Result<ItemId, StoreError> {
        let id = graph.next_row_id.fetch_add(1, Ordering::Relaxed);
        if id >= MAX_FALLBACK_ROW_ID {
            return Err(corrupt("fallback row ids exhausted (2^35)"));
        }
        Ok(ItemId::new(id))
    }

    fn row(
        &self,
        graph: &SeriesGraph,
        descriptor: &Descriptor,
        row_id: ItemId,
        offset_ms: u64,
        value_cell: String,
    ) -> ModelItem {
        let time = format_clock(
            graph.epoch_unix_ms.saturating_add(offset_ms),
            graph.utc_offset_seconds,
        );
        ModelItem::with_value(
            row_id,
            Value::List(vec![
                Value::String(series_cell(&descriptor.label)),
                Value::String(time),
                Value::String(value_cell),
            ]),
        )
    }

    fn delete_range(&mut self, model: ModelId, index: u64, count: u64) -> Result<(), StoreError> {
        if count == 0 {
            return Ok(());
        }
        self.apply(Operation::ModelDelete {
            id: model,
            index: Some(index),
            count: Some(count),
            item_ids: Vec::new(),
        })
    }
}

fn descriptors(
    store: &SemanticStore,
    ns: MetricsNamespace,
    graph: &SeriesGraph,
) -> Result<Vec<Descriptor>, StoreError> {
    let model = store
        .get_model(graph.ids.series_set)
        .ok_or(StoreError::ModelNotFound(graph.ids.series_set))?;
    model
        .iter_cached_items()
        .map(|(_, item)| {
            let string = |local: u32| match item.get_property(ns.prop(local)) {
                Some(Value::String(s)) => Some(s.clone()),
                _ => None,
            };
            let uint = |local: u32| match item.get_property(ns.prop(local)) {
                Some(Value::UnsignedInt(u)) => Some(*u),
                _ => None,
            };
            Ok(Descriptor {
                id: item.item_id,
                slot: ModelId::new(uint(p::SAMPLES_MODEL).ok_or_else(|| corrupt("slot"))?),
                unit: string(p::UNIT)
                    .as_deref()
                    .and_then(Unit::from_token)
                    .ok_or_else(|| corrupt("unit"))?,
                label: string(p::SERIES_LABEL).ok_or_else(|| corrupt("label"))?,
                interval_ms: uint(p::INTERVAL_MS).ok_or_else(|| corrupt("interval"))?,
                axis: string(p::SERIES_AXIS)
                    .as_deref()
                    .and_then(SeriesAxis::from_token)
                    .ok_or_else(|| corrupt("axis"))?,
            })
        })
        .collect()
}

fn series_axis(
    store: &SemanticStore,
    ns: MetricsNamespace,
    graph: &SeriesGraph,
    axis: SeriesAxis,
) -> Result<super::validate::Axis, StoreError> {
    let local = match axis {
        SeriesAxis::Primary => p::PRIMARY_AXIS,
        SeriesAxis::Secondary => p::SECONDARY_AXIS,
    };
    let value = store
        .get_node(graph.ids.node)
        .and_then(|node| node.get_property(ns.prop(local)))
        .ok_or_else(|| corrupt("the series' axis is missing"))?;
    parse_axis(ns, value).map_err(StoreError::from)
}

fn held(store: &SemanticStore, model: ModelId) -> Result<Vec<(u64, Value)>, StoreError> {
    let model = store
        .get_model(model)
        .ok_or(StoreError::ModelNotFound(model))?;
    Ok(model
        .iter_cached_items()
        .map(|(_, item)| (item.item_id.get(), item.value.clone()))
        .collect())
}

struct Classified {
    recorded: Recorded,
    descriptors: Vec<Descriptor>,
    position: usize,
    held: Vec<(u64, Value)>,
}

/// Decides, from the replica alone, whether a read appends, is suppressed, or is refused
/// (T1, T2, T3, T4) — before any operation exists.
fn classify(
    store: &SemanticStore,
    ns: MetricsNamespace,
    graph: &SeriesGraph,
    series: SeriesId,
    offset_ms: u64,
    reading: Reading,
) -> Result<Classified, StoreError> {
    let descriptors = descriptors(store, ns, graph)?;
    let position = MetricsTxn::position(&descriptors, series)?;
    let descriptor = &descriptors[position];
    let held = held(store, descriptor.slot)?;
    let value = reading.value();
    let classified = |recorded| Classified {
        recorded,
        descriptors: descriptors.clone(),
        position,
        held: held.clone(),
    };

    if offset_ms >= MAX_OFFSET {
        return Err(violation(Rule::T1, "offset outside [0, 2^40)"));
    }
    if let Some((last_offset, last_value)) = held.last() {
        if offset_ms <= *last_offset {
            if offset_ms == *last_offset && *last_value == value {
                return Ok(classified(Recorded::Suppressed));
            }
            return Err(violation(Rule::T1, "offsets must strictly increase"));
        }
        if let Reading::Gap(reason) = reading {
            if *last_value == Value::UnsignedInt(reason.code()) {
                return Ok(classified(Recorded::Suppressed));
            }
        }
    }
    if let Reading::Sample(v) = reading {
        if !v.is_finite() || v.abs() > MAX_ABS_VALUE {
            return Err(violation(
                Rule::T2,
                "sample value must be finite and |v| <= 1e18",
            ));
        }
        let axis = series_axis(store, ns, graph, descriptor.axis)?;
        check_domain(v, &axis, Rule::T3).map_err(StoreError::from)?;
    }
    Ok(classified(Recorded::Appended))
}

/// The index of the first operation in `ops[from..]` that a profile operation rule applies to
/// (spec 10.3 step 1.1): a profile node created or its properties changed, a profile model created,
/// or a profile model edited. `store` is the replica after every operation in `ops`.
///
/// A node's type never changes and its id is never reused, so its type is known from the store or
/// from the operation that created it in this transaction. The caller has already refused any
/// operation in `ops[from..]` that failed to apply (`UiTransaction`'s unapplied-operation record),
/// and one before `from` either was refused by an earlier checked call or failed inside one and
/// failed the transaction closed, so a `CREATE_NODE` that is trusted here took effect. A property write on a node with neither (it existed
/// before the transaction and a later operation deleted it) is treated as a profile write:
/// fail-safe, since the write cannot be shown not to be one. Models are never deleted on the wire,
/// so a model operation's target is always in `store`.
fn first_raw_profile_op(
    store: &SemanticStore,
    ns: MetricsNamespace,
    ops: &[Operation],
    from: usize,
) -> Option<usize> {
    let created: HashMap<NodeId, TypeRef> = ops
        .iter()
        .filter_map(|op| match op {
            Operation::CreateNode { id, node_type, .. } => Some((*id, *node_type)),
            _ => None,
        })
        .collect();
    let profile_node = |id: &NodeId| {
        store
            .get_node(*id)
            .map(|node| node.node_type)
            .or_else(|| created.get(id).copied())
            .is_none_or(|ty| ty.namespace_id == ns.id())
    };
    let touches = |op: &Operation| match op {
        Operation::CreateNode { node_type, .. } => node_type.namespace_id == ns.id(),
        Operation::SetProperty { id, property, .. } | Operation::ClearProperty { id, property } => {
            profile_node(id) || property.namespace_id == ns.id()
        }
        Operation::BatchPropertySet { id, properties } => {
            profile_node(id) || properties.iter().any(|(p, _)| p.namespace_id == ns.id())
        }
        Operation::CreateModel { model_type, .. } => model_type.namespace_id == ns.id(),
        Operation::ModelInsert { id, .. }
        | Operation::ModelDelete { id, .. }
        | Operation::ModelUpdate { id, .. }
        | Operation::ModelResetRange { id, .. } => store
            .get_model(*id)
            .is_some_and(|model| model.model_type.namespace_id == ns.id()),
        _ => false,
    };
    ops.get(from..)?
        .iter()
        .position(touches)
        .map(|index| from + index)
}

fn violation(rule: Rule, detail: &str) -> StoreError {
    MetricsViolation::new(rule, detail).into()
}

fn fallback_rows_for(samples: u64) -> u64 {
    samples.min(MAX_FALLBACK_SAMPLES as u64)
}

/// A row's Value cell: the formatted sample, or the gap word and (once it ended) its duration.
fn value_cell(unit: Unit, reading: Reading, gap_duration_ms: Option<u64>) -> String {
    match reading {
        Reading::Sample(v) => format_value(unit, v),
        Reading::Gap(reason) => gap_cell(reason, gap_duration_ms),
    }
}
