//! Profile rules S, G, D, T and U in the normative evaluation order (spec 10.1–10.3).
//!
//! A [`TransactionCheck`] wraps the generic apply of one transaction. For every operation it runs
//! the profile operation rules against the replica as it is before the operation, then the generic
//! store apply (§13, §26 — the checks every client runs), then the profile counts; at the end it
//! runs the transaction-end rules. The first failing check is reported, so Rust and Swift report
//! the same `metrics_profile_violation:<rule>` (spec 10.3).
//!
//! Two facts cannot be read from a store: series ids used earlier in the session (D1) and the
//! number of `SeriesGraph` nodes ever created (S4). They live in a [`SessionLedger`] that a
//! successful check returns and the caller keeps for the next transaction.

use std::collections::{BTreeMap, HashMap, HashSet};

use srui_semantic_tree::{
    ItemId, ModelId, ModelItem, Node, NodeId, Operation, PropertyRef, SemanticStore, StoreError,
    TypeRef, Value,
};

use super::format::series_cell;
use super::{
    props as p, types as t, GapReason, MetricState, MetricsNamespace, MetricsViolation, Rule,
    SampleKind, Unit, AXIS_INTENTS, MAX_ABS_VALUE, MAX_DENOMINATOR_BYTES, MAX_GAUGES,
    MAX_GRAPHS_PER_SESSION, MAX_INTERVAL_MS, MAX_LABEL_BYTES, MAX_OFFSET, MAX_SAMPLES_PER_SERIES,
    MAX_SERIES_LABEL_BYTES, MAX_SERIES_PER_GRAPH, MAX_SUBJECT_LABEL_BYTES, MAX_SUMMARY_BYTES,
    MAX_WINDOW_MS, MIN_INTERVAL_MS, MIN_WINDOW_MS, SLOTS_PER_GRAPH,
};
use crate::UiTransaction;

/// Why a transaction was refused: a profile rule, or a generic failure every client reaches
/// without the profile (§12.1, §26).
#[derive(Debug, Clone, PartialEq)]
pub enum CheckError {
    Profile(MetricsViolation),
    Generic(StoreError),
}

impl CheckError {
    /// The refused profile rule, if this is a profile refusal.
    pub fn rule(&self) -> Option<Rule> {
        match self {
            Self::Profile(violation) => Some(violation.rule),
            Self::Generic(_) => None,
        }
    }
}

impl From<MetricsViolation> for CheckError {
    fn from(violation: MetricsViolation) -> Self {
        Self::Profile(violation)
    }
}

impl From<CheckError> for StoreError {
    fn from(error: CheckError) -> Self {
        match error {
            CheckError::Profile(violation) => violation.into(),
            CheckError::Generic(error) => error,
        }
    }
}

fn fail<T>(rule: Rule, detail: impl Into<String>) -> Result<T, MetricsViolation> {
    Err(MetricsViolation::new(rule, detail))
}

/// A replica the check applies operations to: a plain store (a client replica or a scratch
/// copy), or the SDK's staged [`UiTransaction`], which also records the operation for the wire.
pub trait Replica {
    fn store(&self) -> &SemanticStore;
    fn apply(&mut self, op: &Operation) -> Result<(), StoreError>;
}

impl Replica for SemanticStore {
    fn store(&self) -> &SemanticStore {
        self
    }

    fn apply(&mut self, op: &Operation) -> Result<(), StoreError> {
        op.apply(self)
    }
}

impl Replica for UiTransaction {
    fn store(&self) -> &SemanticStore {
        self
    }

    fn apply(&mut self, op: &Operation) -> Result<(), StoreError> {
        self.apply_op(op)
    }
}

/// A set of u64 ids stored as disjoint inclusive intervals, so monotonically assigned series ids
/// cost one entry however many a session creates (D1 "never reused" without an unbounded list).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdIntervals {
    /// start -> inclusive end; disjoint and non-adjacent.
    ranges: BTreeMap<u64, u64>,
}

impl IdIntervals {
    /// `true` when `id` was inserted.
    pub fn contains(&self, id: u64) -> bool {
        self.ranges
            .range(..=id)
            .next_back()
            .is_some_and(|(_, &end)| end >= id)
    }

    /// Inserts `id`, merging adjacent intervals.
    pub fn insert(&mut self, id: u64) {
        if self.contains(id) {
            return;
        }
        let left = self
            .ranges
            .range(..id)
            .next_back()
            .filter(|(_, &end)| end.checked_add(1) == Some(id))
            .map(|(&start, _)| start);
        let right_end = id
            .checked_add(1)
            .and_then(|next| self.ranges.get(&next).copied().map(|end| (next, end)));
        let start = left.unwrap_or(id);
        let end = match right_end {
            Some((next, end)) => {
                self.ranges.remove(&next);
                end
            }
            None => id,
        };
        self.ranges.insert(start, end);
    }

    /// The smallest id above every inserted id (1 when empty).
    pub fn next_above(&self) -> Option<u64> {
        match self.ranges.iter().next_back() {
            Some((_, &end)) => end.checked_add(1),
            None => Some(1),
        }
    }

    /// Number of stored intervals (memory, not ids).
    pub fn interval_count(&self) -> usize {
        self.ranges.len()
    }
}

/// Session-lifetime facts the rules need and a store does not hold (D1, S4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionLedger {
    /// Every descriptor item id a `SeriesSet` has ever held in this session (D1).
    pub used_series_ids: IdIntervals,
    /// `SeriesGraph` nodes created in this session (S4).
    pub graphs_created: u32,
}

// ---------------------------------------------------------------------------------------------
// Value accessors
// ---------------------------------------------------------------------------------------------

fn as_uint(value: Option<&Value>) -> Option<u64> {
    match value {
        Some(Value::UnsignedInt(u)) => Some(*u),
        _ => None,
    }
}

fn as_str(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn as_float(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Float64(f)) => Some(*f),
        _ => None,
    }
}

fn text_in(value: Option<&Value>, lo: usize, hi: usize) -> bool {
    as_str(value).is_some_and(|s| (lo..=hi).contains(&s.len()))
}

/// `^[a-z0-9][a-z0-9._:/-]{0,63}$` (spec 5.6).
pub(crate) fn is_key(s: &str) -> bool {
    let bytes = s.as_bytes();
    let first_ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    !bytes.is_empty()
        && bytes.len() <= 64
        && first_ok(bytes[0])
        && bytes[1..]
            .iter()
            .all(|&b| first_ok(b) || matches!(b, b'.' | b'_' | b':' | b'/' | b'-'))
}

fn model_type(store: &SemanticStore, id: Option<u64>) -> Option<TypeRef> {
    id.and_then(|id| store.get_model(ModelId::new(id)))
        .map(|model| model.model_type)
}

/// A model's held items in index order (the whole contents of a dense model).
fn held_items(store: &SemanticStore, id: ModelId) -> Vec<&ModelItem> {
    store
        .get_model(id)
        .map(|model| model.iter_cached_items().map(|(_, item)| item).collect())
        .unwrap_or_default()
}

/// A value kind of spec 4.2's table (S2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    String,
    Uint,
    Float,
    Record,
    List,
    Enum,
}

impl Kind {
    fn matches(self, value: &Value) -> bool {
        matches!(
            (self, value),
            (Self::String, Value::String(_))
                | (Self::Uint, Value::UnsignedInt(_))
                | (Self::Float, Value::Float64(_))
                | (Self::Record, Value::Record(_))
                | (Self::List, Value::List(_))
                | (Self::Enum, Value::EnumToken(_))
        )
    }

    fn name(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Uint => "uint64",
            Self::Float => "float64",
            Self::Record => "small record",
            Self::List => "list",
            Self::Enum => "enum token",
        }
    }
}

/// The tabled kind of a property admitted on a profile node (spec 4.2; standard properties keep
/// their standard kinds). `None` for properties no profile node admits.
pub(crate) fn property_kind(ns: MetricsNamespace, property: PropertyRef) -> Option<Kind> {
    if property == PropertyRef::LABEL || property == PropertyRef::VALUE_DESCRIPTION {
        return Some(Kind::String);
    }
    if property == PropertyRef::VISIBILITY {
        return Some(Kind::Enum);
    }
    if property == PropertyRef::MODEL_REF {
        return Some(Kind::Uint);
    }
    if property.namespace_id != ns.id() {
        return None;
    }
    Some(match property.local_id {
        p::UNIT
        | p::METRIC_STATE
        | p::AXIS_INTENT
        | p::DENOMINATOR
        | p::SUBJECT_KEY
        | p::SUBJECT_LABEL
        | p::SERIES_KEY
        | p::SERIES_LABEL
        | p::SERIES_AXIS
        | p::SAMPLE_KIND => Kind::String,
        p::METRIC_VALUE | p::RANGE_MIN | p::RANGE_MAX => Kind::Float,
        p::SAMPLE_UNIX_MS | p::INTERVAL_MS | p::EPOCH_UNIX_MS | p::WINDOW_MS | p::SAMPLES_MODEL => {
            Kind::Uint
        }
        p::PRIMARY_AXIS | p::SECONDARY_AXIS => Kind::Record,
        p::SAMPLE_MODELS => Kind::List,
        _ => return None,
    })
}

/// A parsed `AxisSpec` (G2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Axis {
    pub unit: Unit,
    pub intent: &'static str,
    pub range_max: Option<f64>,
}

// ---------------------------------------------------------------------------------------------
// The check
// ---------------------------------------------------------------------------------------------

/// One transaction's profile check (spec 10.3). Create it against the replica before the first
/// operation, pass every operation through [`Self::apply`], then call [`Self::finish`].
#[derive(Debug, Clone)]
pub struct TransactionCheck {
    ns: MetricsNamespace,
    ledger: SessionLedger,
    /// Slot -> series id bound to it when the transaction began (D4).
    binding_before: HashMap<ModelId, ItemId>,
    /// Slot -> series id bound to it after the latest operation (D4).
    binding_now: HashMap<ModelId, ItemId>,
    /// Items written to each `SampleSeries` in this transaction since the slot last lost or
    /// changed a binding (D4: anything else is old).
    fresh: HashMap<ModelId, HashSet<ItemId>>,
    /// The first refusal. Once set, every later [`Self::apply`] and [`Self::finish`] returns it,
    /// so a caller that swallows a refusal (including one raised after the operation was staged:
    /// T6 and D1 counts, the ledger limit) can never get the transaction accepted.
    failed: Option<CheckError>,
}

/// Most intervals a [`SessionLedger`] keeps (D1 history). Writer-assigned series ids are
/// contiguous and cost one interval for the whole session; only an application that writes
/// descriptors with sparse ids through [`TransactionCheck`] adds one interval per non-adjacent id.
/// At about 16 bytes each plus map overhead this bounds the ledger near 2 MiB; a transaction that
/// would exceed it is refused as a generic server resource limit (fail-closed), not a profile rule.
pub const MAX_LEDGER_INTERVALS: usize = 65_536;

impl TransactionCheck {
    /// Starts a check against the replica before its first operation.
    pub fn begin(store: &SemanticStore, ns: MetricsNamespace, ledger: &SessionLedger) -> Self {
        let binding_before = slot_bindings(store, ns);
        Self {
            ns,
            ledger: ledger.clone(),
            binding_now: binding_before.clone(),
            binding_before,
            fresh: HashMap::new(),
            failed: None,
        }
    }

    /// The namespace this check enforces.
    pub fn namespace(&self) -> MetricsNamespace {
        self.ns
    }

    /// The working ledger, including the operations applied so far.
    pub fn ledger(&self) -> &SessionLedger {
        &self.ledger
    }

    /// Applies one operation: profile operation rules, generic apply, profile counts (10.3 step 1).
    ///
    /// A refusal is latched: this and every later call, and [`Self::finish`], return it.
    pub fn apply<R: Replica + ?Sized>(
        &mut self,
        replica: &mut R,
        op: &Operation,
    ) -> Result<(), CheckError> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        let result = self.apply_unlatched(replica, op);
        if let Err(error) = &result {
            self.failed = Some(error.clone());
        }
        result
    }

    /// Latches a refusal raised outside [`Self::apply`] (for example by a writer between its
    /// operations); the first latched refusal wins.
    pub fn latch(&mut self, error: CheckError) {
        self.failed.get_or_insert(error);
    }

    /// The latched refusal, if any.
    pub fn failed(&self) -> Option<&CheckError> {
        self.failed.as_ref()
    }

    fn apply_unlatched<R: Replica + ?Sized>(
        &mut self,
        replica: &mut R,
        op: &Operation,
    ) -> Result<(), CheckError> {
        self.before_op(replica.store(), op)?;
        replica.apply(op).map_err(CheckError::Generic)?;
        self.after_op(replica.store(), op)?;
        if self.ledger.used_series_ids.interval_count() > MAX_LEDGER_INTERVALS {
            return Err(CheckError::Generic(StoreError::OperationError(format!(
                "metrics profile ledger limit: more than {MAX_LEDGER_INTERVALS} disjoint series-id \
                 ranges in this session; assign series ids contiguously"
            ))));
        }
        Ok(())
    }

    /// D4 bookkeeping: a slot that loses or changes its binding forgets its fresh items, so items
    /// appended under the old series never count as appended for the new one.
    fn track_bindings(&mut self, store: &SemanticStore) {
        let now = slot_bindings(store, self.ns);
        for (slot, series) in &self.binding_now {
            if now.get(slot) != Some(series) {
                self.fresh.remove(slot);
            }
        }
        self.binding_now = now;
    }

    /// Runs the transaction-end rules (10.3 steps 2 and 3) and returns the ledger to keep. A
    /// latched refusal is returned instead.
    pub fn finish(self, store: &SemanticStore) -> Result<SessionLedger, CheckError> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        End {
            ns: self.ns,
            store,
            binding_before: &self.binding_before,
            fresh: &self.fresh,
        }
        .run()?;
        Ok(self.ledger)
    }

    /// Applies a whole transaction to `store` and checks it; on refusal `store` holds a partial
    /// apply and must be discarded by the caller (apply to a staging copy).
    pub fn apply_all(
        store: &mut SemanticStore,
        ns: MetricsNamespace,
        ledger: &SessionLedger,
        ops: &[Operation],
    ) -> Result<SessionLedger, CheckError> {
        let mut check = Self::begin(store, ns, ledger);
        for op in ops {
            check.apply(store, op)?;
        }
        check.finish(store)
    }

    fn is_model(&self, store: &SemanticStore, id: ModelId, local: u32) -> bool {
        store
            .get_model(id)
            .is_some_and(|model| model.model_type == self.ns.ty(local))
    }

    fn is_graph_node(&self, store: &SemanticStore, id: NodeId) -> bool {
        store
            .get_node(id)
            .is_some_and(|node| node.node_type == self.ns.ty(t::SERIES_GRAPH))
    }

    fn check_immutable(
        &self,
        store: &SemanticStore,
        id: NodeId,
        property: PropertyRef,
    ) -> Result<(), MetricsViolation> {
        let immutable = [
            self.ns.prop(p::EPOCH_UNIX_MS),
            self.ns.prop(p::SAMPLE_MODELS),
            PropertyRef::MODEL_REF,
        ];
        if self.is_graph_node(store, id) && immutable.contains(&property) {
            return fail(
                Rule::S3,
                format!("{property} of a SeriesGraph is immutable"),
            );
        }
        Ok(())
    }

    /// 10.3 step 1.1: profile operation rules against the replica before the operation.
    fn before_op(&self, store: &SemanticStore, op: &Operation) -> Result<(), MetricsViolation> {
        match op {
            Operation::CreateNode { node_type, .. }
                if *node_type == self.ns.ty(t::SERIES_GRAPH)
                    && self.ledger.graphs_created >= MAX_GRAPHS_PER_SESSION =>
            {
                fail(
                    Rule::S4,
                    "a session creates at most 16 SeriesGraph nodes in its lifetime",
                )
            }
            Operation::SetProperty { id, property, .. }
            | Operation::ClearProperty { id, property } => {
                self.check_immutable(store, *id, *property)
            }
            Operation::BatchPropertySet { id, properties } => properties
                .iter()
                .try_for_each(|(property, _)| self.check_immutable(store, *id, *property)),
            Operation::CreateModel {
                model_type,
                item_count,
                ..
            } => {
                if *model_type == self.ns.ty(t::SAMPLE_SERIES)
                    && *item_count > MAX_SAMPLES_PER_SERIES
                {
                    return fail(
                        Rule::T6,
                        "a SampleSeries is created with more than 900 positions",
                    );
                }
                if *model_type == self.ns.ty(t::SERIES_SET)
                    && *item_count > MAX_SERIES_PER_GRAPH as u64
                {
                    return fail(
                        Rule::D1,
                        "a SeriesSet is created with more than 18 positions",
                    );
                }
                Ok(())
            }
            Operation::ModelInsert { id, .. }
            | Operation::ModelDelete { id, .. }
            | Operation::ModelUpdate { id, .. }
            | Operation::ModelResetRange { id, .. } => {
                if self.is_model(store, *id, t::SAMPLE_SERIES) {
                    sample_op_rules(store, *id, op)
                } else if self.is_model(store, *id, t::SERIES_SET) {
                    self.series_set_op_rules(store, *id, op)
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }

    /// 10.3 step 1.3: profile counts after the operation; ledger and fresh-item bookkeeping.
    fn after_op(&mut self, store: &SemanticStore, op: &Operation) -> Result<(), MetricsViolation> {
        if let Operation::CreateNode { node_type, .. } = op {
            if *node_type == self.ns.ty(t::SERIES_GRAPH) {
                self.ledger.graphs_created += 1;
                self.track_bindings(store);
            }
            return Ok(());
        }
        if matches!(op, Operation::DeleteNode { .. }) {
            self.track_bindings(store);
            return Ok(());
        }
        let Some(id) = op.model_id() else {
            return Ok(());
        };
        let Some(model) = store.get_model(id) else {
            return Ok(());
        };
        if model.model_type == self.ns.ty(t::SAMPLE_SERIES) {
            if let Operation::ModelInsert { items, .. } | Operation::ModelResetRange { items, .. } =
                op
            {
                self.fresh
                    .entry(id)
                    .or_default()
                    .extend(items.iter().map(|item| item.item_id));
            }
            if model.item_count() > MAX_SAMPLES_PER_SERIES {
                return fail(Rule::T6, "more than 900 samples at an operation boundary");
            }
        } else if model.model_type == self.ns.ty(t::SERIES_SET) {
            for (_, item) in model.iter_cached_items() {
                self.ledger.used_series_ids.insert(item.item_id.get());
            }
            if model.item_count() > MAX_SERIES_PER_GRAPH as u64 {
                return fail(Rule::D1, "more than 18 series in one graph");
            }
            self.track_bindings(store);
        }
        Ok(())
    }

    fn series_set_op_rules(
        &self,
        store: &SemanticStore,
        id: ModelId,
        op: &Operation,
    ) -> Result<(), MetricsViolation> {
        let model = store
            .get_model(id)
            .expect("caller checked the model exists");
        let mutable = [
            p::SERIES_LABEL,
            p::SUBJECT_LABEL,
            p::DENOMINATOR,
            p::INTERVAL_MS,
        ]
        .map(|local| self.ns.prop(local));
        match op {
            Operation::ModelUpdate { index, items, .. } => {
                // D3: an update keeps the series id and the item value and changes, adds or
                // removes only series_label, subject_label, denominator and interval_ms.
                for (offset, item) in items.iter().enumerate() {
                    let old = match index {
                        Some(base) => model.get_item_by_index(base + offset as u64),
                        None => model.get_item_by_id(item.item_id),
                    };
                    let Some(old) = old else {
                        continue; // the generic update reports it
                    };
                    if item.item_id != old.item_id {
                        return fail(Rule::D3, "a descriptor update keeps its series id");
                    }
                    if item.value != old.value {
                        return fail(Rule::D3, "a descriptor update keeps its item value");
                    }
                    let mut changed: Vec<&PropertyRef> = old
                        .properties
                        .keys()
                        .chain(item.properties.keys())
                        .filter(|prop| !mutable.contains(prop))
                        .filter(|prop| old.get_property(**prop) != item.get_property(**prop))
                        .collect();
                    changed.sort();
                    if let Some(prop) = changed.first() {
                        return fail(
                            Rule::D3,
                            format!("{prop} cannot change in a descriptor update"),
                        );
                    }
                }
                Ok(())
            }
            Operation::ModelDelete {
                count, item_ids, ..
            } => {
                if !item_ids.is_empty() || count.unwrap_or(0) < 1 {
                    return fail(
                        Rule::T5,
                        "series descriptors are deleted by index and a count of at least 1",
                    );
                }
                Ok(())
            }
            Operation::ModelInsert { items, .. } => self.no_series_id_reuse(model, items),
            Operation::ModelResetRange {
                start_index,
                items,
                total_count,
                ..
            } => {
                check_fill(model, *start_index, items, *total_count)?;
                self.no_series_id_reuse(model, items)
            }
            _ => Ok(()),
        }
    }

    fn no_series_id_reuse(
        &self,
        model: &srui_semantic_tree::Model,
        items: &[ModelItem],
    ) -> Result<(), MetricsViolation> {
        for item in items {
            if self.ledger.used_series_ids.contains(item.item_id.get())
                && !model.contains_item(item.item_id)
            {
                return fail(
                    Rule::D1,
                    format!("series id {} was used before in this session", item.item_id),
                );
            }
        }
        Ok(())
    }
}

/// T5 fill form: `total_count` 0, at least one item, every written position inside the count and
/// not held (the snapshot exporter's `CREATE_MODEL item_count n` + `RESET_RANGE`).
fn check_fill(
    model: &srui_semantic_tree::Model,
    start: u64,
    items: &[ModelItem],
    total_count: Option<u64>,
) -> Result<(), MetricsViolation> {
    let end = start.checked_add(items.len() as u64);
    let fills = total_count.unwrap_or(0) == 0
        && !items.is_empty()
        && end.is_some_and(|end| end <= model.item_count())
        && (start..end.unwrap_or(start)).all(|index| !model.contains_index(index));
    if !fills {
        return fail(
            Rule::T5,
            "MODEL_RESET_RANGE only fills positions a sized model does not hold",
        );
    }
    Ok(())
}

fn sample_op_rules(
    store: &SemanticStore,
    id: ModelId,
    op: &Operation,
) -> Result<(), MetricsViolation> {
    let model = store
        .get_model(id)
        .expect("caller checked the model exists");
    let neighbours = |before: Option<u64>, after: u64| {
        let left = before.and_then(|index| model.get_item_by_index(index));
        let right = model.get_item_by_index(after);
        (left, right)
    };
    match op {
        Operation::ModelInsert { index, items, .. } => {
            if *index != model.item_count() {
                return fail(Rule::T5, "samples are only appended");
            }
            let (left, right) = neighbours(index.checked_sub(1), *index);
            check_sample_sequence(left, items, right)
        }
        Operation::ModelDelete {
            index,
            count,
            item_ids,
            ..
        } => {
            if !item_ids.is_empty() || index.unwrap_or(0) != 0 || count.unwrap_or(0) < 1 {
                return fail(
                    Rule::T5,
                    "samples are only evicted from the front by index and count",
                );
            }
            Ok(())
        }
        Operation::ModelUpdate { .. } => fail(Rule::T5, "a published sample is immutable"),
        Operation::ModelResetRange {
            start_index,
            items,
            total_count,
            ..
        } => {
            check_fill(model, *start_index, items, *total_count)?;
            let after = start_index.saturating_add(items.len() as u64);
            let (left, right) = neighbours(start_index.checked_sub(1), after);
            check_sample_sequence(left, items, right)
        }
        _ => Ok(()),
    }
}

/// T1, T2, T4 over the written items and their held neighbours, in item order.
fn check_sample_sequence(
    left: Option<&ModelItem>,
    items: &[ModelItem],
    right: Option<&ModelItem>,
) -> Result<(), MetricsViolation> {
    let mut prev: Option<&ModelItem> = None;
    for item in left.into_iter().chain(items.iter()).chain(right) {
        let offset = item.item_id.get();
        if offset >= MAX_OFFSET {
            return fail(Rule::T1, format!("offset {offset} outside [0, 2^40)"));
        }
        if prev.is_some_and(|prev| offset <= prev.item_id.get()) {
            return fail(Rule::T1, "offsets must strictly increase");
        }
        if !item.properties.is_empty() {
            return fail(Rule::T2, "sample items carry no properties");
        }
        match &item.value {
            Value::Float64(f) => {
                if !f.is_finite() || f.abs() > MAX_ABS_VALUE {
                    return fail(Rule::T2, "sample value must be finite and |v| <= 1e18");
                }
            }
            Value::UnsignedInt(code) => {
                if GapReason::from_code(*code).is_none() {
                    return fail(Rule::T2, format!("unknown gap reason code {code}"));
                }
                if prev.is_some_and(|prev| prev.value == Value::UnsignedInt(*code)) {
                    return fail(Rule::T4, "consecutive gap items with the same reason");
                }
            }
            other => {
                return fail(
                    Rule::T2,
                    format!("value {other} is neither a float64 sample nor a gap reason"),
                )
            }
        }
        prev = Some(item);
    }
    Ok(())
}

/// Slot -> bound series id for every graph (D4's "before" binding).
fn slot_bindings(store: &SemanticStore, ns: MetricsNamespace) -> HashMap<ModelId, ItemId> {
    let mut out = HashMap::new();
    for node in store.iter_nodes() {
        if node.node_type != ns.ty(t::SERIES_GRAPH) {
            continue;
        }
        let Some(set) = as_uint(node.get_property(PropertyRef::MODEL_REF)) else {
            continue;
        };
        for item in held_items(store, ModelId::new(set)) {
            if let Some(slot) = as_uint(item.get_property(ns.prop(p::SAMPLES_MODEL))) {
                out.insert(ModelId::new(slot), item.item_id);
            }
        }
    }
    out
}

/// Parses an `AxisSpec` record (G2).
pub(crate) fn parse_axis(ns: MetricsNamespace, value: &Value) -> Result<Axis, MetricsViolation> {
    let Value::Record(record) = value else {
        return fail(Rule::G2, "an axis is an AxisSpec record");
    };
    if record.type_ref != ns.ty(t::AXIS_SPEC) {
        return fail(Rule::G2, "an axis is an AxisSpec record");
    }
    let allowed = [p::UNIT, p::AXIS_INTENT, p::RANGE_MIN, p::RANGE_MAX].map(|l| ns.prop(l));
    let mut seen = HashSet::new();
    for property in &record.properties {
        if !allowed.contains(&property.property) || !seen.insert(property.property) {
            return fail(
                Rule::G2,
                format!("property {} not admitted here", property.property),
            );
        }
    }
    let get = |local: u32| {
        record
            .properties
            .iter()
            .find(|property| property.property == ns.prop(local))
            .map(|property| &property.value)
    };
    if get(p::UNIT).is_none() || get(p::AXIS_INTENT).is_none() {
        return fail(Rule::G2, "an AxisSpec has a unit and an intent");
    }
    let Some(unit) = as_str(get(p::UNIT)).and_then(Unit::from_token) else {
        return fail(Rule::G2, "unknown unit");
    };
    let Some(intent) = as_str(get(p::AXIS_INTENT))
        .and_then(|token| AXIS_INTENTS.into_iter().find(|known| *known == token))
    else {
        return fail(Rule::G2, "unknown axis intent");
    };
    let has_range = get(p::RANGE_MIN).is_some() || get(p::RANGE_MAX).is_some();
    if intent == "share" {
        let lo = as_float(get(p::RANGE_MIN));
        let hi = as_float(get(p::RANGE_MAX));
        match (lo, hi) {
            (Some(lo), Some(hi))
                if lo == 0.0
                    && !lo.is_sign_negative()
                    && hi.is_finite()
                    && hi > 0.0
                    && hi <= MAX_ABS_VALUE =>
            {
                return Ok(Axis {
                    unit,
                    intent,
                    range_max: Some(hi),
                })
            }
            _ => {
                return fail(
                    Rule::G2,
                    "a share axis needs range_min 0.0 and a finite range_max > 0",
                )
            }
        }
    }
    if has_range {
        return fail(Rule::G2, format!("a {intent} axis has no range"));
    }
    Ok(Axis {
        unit,
        intent,
        range_max: None,
    })
}

/// T3 / U2: the sign bit decides for non-negative axes; a share above its range is refused.
pub(crate) fn check_domain(value: f64, axis: &Axis, rule: Rule) -> Result<(), MetricsViolation> {
    if matches!(axis.intent, "share" | "zero_based") && value.is_sign_negative() {
        return fail(
            rule,
            format!("negative value {value:?} on a {} axis", axis.intent),
        );
    }
    if let Some(max) = axis.range_max {
        if value > max {
            return fail(rule, format!("value {value:?} above range_max {max:?}"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Transaction-end rules (10.3 steps 2 and 3)
// ---------------------------------------------------------------------------------------------

struct End<'a> {
    ns: MetricsNamespace,
    store: &'a SemanticStore,
    binding_before: &'a HashMap<ModelId, ItemId>,
    fresh: &'a HashMap<ModelId, HashSet<ItemId>>,
}

impl End<'_> {
    fn is_profile_model(&self, ty: TypeRef) -> bool {
        ty == self.ns.ty(t::SERIES_SET) || ty == self.ns.ty(t::SAMPLE_SERIES)
    }

    // lc-debt: every profile transaction costs O(models + nodes + retained profile items): T7 and
    // S3 walk every model, every node is visited (S2), S3 rescans the nodes once per graph (at most
    // 16), and T3/T6 walk every held sample of every bound slot, up to 16 x 18 x 900 = 259,200
    // items, collecting each slot into a Vec. `TransactionCheck::begin` and every SeriesSet or graph
    // operation recompute the slot bindings over all nodes, and each `MetricsTxn::record` clones the
    // series' descriptors and held items for `classify`. Upgrade path: check only the models and
    // nodes the transaction touched plus the graphs that own them (the committed state already held
    // every rule), keep bindings incrementally, and borrow instead of cloning in `classify`.
    fn run(&self) -> Result<(), MetricsViolation> {
        let mut model_ids: Vec<ModelId> = self.store.model_ids().collect();
        model_ids.sort_by_key(|id| id.get());
        for &id in &model_ids {
            let model = self.store.get_model(id).expect("listed model exists");
            if self.is_profile_model(model.model_type)
                && model.cached_item_count() as u64 != model.item_count()
            {
                return fail(
                    Rule::T7,
                    format!("profile model {id} is not dense at the end of the transaction"),
                );
            }
        }

        let mut nodes: Vec<&Node> = self.store.iter_nodes().collect();
        nodes.sort_by_key(|node| node.id.get());
        let mut owned: HashMap<ModelId, NodeId> = HashMap::new();
        let mut gauges = 0usize;
        for node in &nodes {
            let ty = node.node_type;
            if ty.namespace_id == self.ns.id() {
                match ty.local_id {
                    t::GAUGE => {
                        gauges += 1;
                        self.gauge(node)?;
                    }
                    t::SERIES_GRAPH => self.graph(node, &mut owned)?,
                    _ => return fail(Rule::S2, format!("{ty} is not a profile node type")),
                }
            } else if let Some(property) = node
                .properties
                .keys()
                .find(|property| property.namespace_id == self.ns.id())
            {
                return fail(
                    Rule::S2,
                    format!("profile property {property} on a standard node {}", node.id),
                );
            }
        }

        if gauges > MAX_GAUGES {
            return fail(Rule::S4, "more than 64 Gauge nodes");
        }
        for &id in &model_ids {
            let model = self.store.get_model(id).expect("listed model exists");
            if self.is_profile_model(model.model_type)
                && !owned.contains_key(&id)
                && model.item_count() > 0
            {
                return fail(
                    Rule::S3,
                    format!("profile model {id} holds items but no graph owns it"),
                );
            }
        }
        Ok(())
    }

    fn check_props(
        &self,
        properties: &HashMap<PropertyRef, Value>,
        allowed: &[PropertyRef],
        required: &[PropertyRef],
        rule: Rule,
    ) -> Result<(), MetricsViolation> {
        // Sorted so the reported detail does not depend on hash order.
        let mut keys: Vec<&PropertyRef> = properties.keys().collect();
        keys.sort();
        if let Some(property) = keys.into_iter().find(|key| !allowed.contains(key)) {
            return fail(rule, format!("property {property} not admitted here"));
        }
        if let Some(property) = required.iter().find(|key| !properties.contains_key(key)) {
            return fail(rule, format!("required property {property} missing"));
        }
        Ok(())
    }

    /// S2 "value kinds as tabled" for a profile node's admitted properties (spec 4.2), checked in
    /// property order right after admission, so a wrong kind is S2 rather than the later range or
    /// coupling rule. Descriptor and `AxisSpec` record properties keep their carriers' rules (D1,
    /// G2), where spec 10.3 and the PX-071 reference checker place their admission checks.
    fn check_kinds(
        &self,
        properties: &HashMap<PropertyRef, Value>,
    ) -> Result<(), MetricsViolation> {
        let mut keys: Vec<&PropertyRef> = properties.keys().collect();
        keys.sort();
        for property in keys {
            let value = &properties[property];
            let Some(kind) = property_kind(self.ns, *property) else {
                continue;
            };
            if !kind.matches(value) {
                return fail(
                    Rule::S2,
                    format!("{property} is a {}, got {value}", kind.name()),
                );
            }
        }
        Ok(())
    }

    fn descendants_are_standard(&self, root: NodeId) -> bool {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(node) = self.store.get_node(id) else {
                continue;
            };
            if node.node_type.namespace_id == self.ns.id() {
                return false;
            }
            stack.extend(node.ordered_children.iter().copied());
        }
        true
    }

    /// S1: exactly one child of the section 8 shape; standard widgets only.
    fn fallback_shape(&self, node: &Node) -> Result<(), MetricsViolation> {
        let [child_id] = node.ordered_children.as_slice() else {
            return fail(Rule::S1, "a profile node has exactly one fallback child");
        };
        let child = self
            .store
            .get_node(*child_id)
            .expect("children of a node exist");
        if !self.descendants_are_standard(*child_id) {
            return fail(Rule::S1, "a fallback holds standard widgets only");
        }
        if node.node_type == self.ns.ty(t::SERIES_GRAPH) {
            if child.node_type != TypeRef::TABLE || !child.ordered_children.is_empty() {
                return fail(Rule::S1, "a SeriesGraph fallback is one Table");
            }
            let model = as_uint(child.get_property(PropertyRef::MODEL_REF));
            if model_type(self.store, model) != Some(TypeRef::TABLE) {
                return fail(
                    Rule::S1,
                    "the fallback Table is backed by a standard Table model",
                );
            }
            return Ok(());
        }
        if child.node_type == TypeRef::TEXT && child.ordered_children.is_empty() {
            return Ok(());
        }
        if child.node_type == TypeRef::ROW || child.node_type == TypeRef::COLUMN {
            let kinds: Vec<TypeRef> = child
                .ordered_children
                .iter()
                .filter_map(|id| self.store.get_node(*id).map(|n| n.node_type))
                .collect();
            if kinds == [TypeRef::TEXT, TypeRef::PROGRESS] {
                return Ok(());
            }
        }
        fail(
            Rule::S1,
            "a Gauge fallback is a Text, or a Row/Column of exactly Text then Progress",
        )
    }

    fn gauge(&self, node: &Node) -> Result<(), MetricsViolation> {
        let ns = self.ns;
        let props = &node.properties;
        let get = |local: u32| props.get(&ns.prop(local));
        let allowed = [
            ns.prop(p::PRIMARY_AXIS),
            ns.prop(p::METRIC_STATE),
            ns.prop(p::METRIC_VALUE),
            ns.prop(p::DENOMINATOR),
            ns.prop(p::SAMPLE_UNIX_MS),
            ns.prop(p::INTERVAL_MS),
            ns.prop(p::SUBJECT_KEY),
            ns.prop(p::SUBJECT_LABEL),
            PropertyRef::LABEL,
            PropertyRef::VALUE_DESCRIPTION,
            PropertyRef::VISIBILITY,
        ];
        let required = [
            ns.prop(p::PRIMARY_AXIS),
            ns.prop(p::METRIC_STATE),
            ns.prop(p::INTERVAL_MS),
            ns.prop(p::SUBJECT_KEY),
            ns.prop(p::SUBJECT_LABEL),
            PropertyRef::LABEL,
            PropertyRef::VALUE_DESCRIPTION,
        ];
        self.check_props(props, &allowed, &required, Rule::S2)?;
        self.check_kinds(props)?;
        self.fallback_shape(node)?;
        let axis = parse_axis(ns, get(p::PRIMARY_AXIS).expect("required"))?;
        let Some(state) = as_str(get(p::METRIC_STATE)).and_then(MetricState::from_token) else {
            return fail(Rule::U1, "unknown metric_state");
        };
        let has_value = get(p::METRIC_VALUE).is_some();
        if state == MetricState::Ok && !has_value {
            return fail(Rule::U1, "state ok carries a value");
        }
        let may_keep_value = matches!(
            state,
            MetricState::Ok | MetricState::Stale | MetricState::CollectorError
        );
        if !may_keep_value && has_value {
            return fail(
                Rule::U1,
                format!("state {} carries no value (never zero)", state.token()),
            );
        }
        if has_value {
            let value = as_float(get(p::METRIC_VALUE));
            let Some(value) = value.filter(|v| v.is_finite() && v.abs() <= MAX_ABS_VALUE) else {
                return fail(Rule::U2, "metric_value must be a finite float64");
            };
            check_domain(value, &axis, Rule::U2)?;
            if as_uint(get(p::SAMPLE_UNIX_MS)).is_none() {
                return fail(Rule::U1, "a value carries its sample_unix_ms");
            }
        } else if get(p::SAMPLE_UNIX_MS).is_some() {
            return fail(Rule::U1, "sample_unix_ms only accompanies a value");
        }
        if !as_uint(get(p::INTERVAL_MS))
            .is_some_and(|i| (MIN_INTERVAL_MS..=MAX_INTERVAL_MS).contains(&i))
        {
            return fail(Rule::U1, "interval_ms outside [50, 300000]");
        }
        if !as_str(get(p::SUBJECT_KEY)).is_some_and(is_key) {
            return fail(Rule::U1, "subject_key grammar");
        }
        if !text_in(get(p::SUBJECT_LABEL), 1, MAX_SUBJECT_LABEL_BYTES) {
            return fail(Rule::U1, "subject_label must be 1..64 bytes");
        }
        if get(p::DENOMINATOR).is_some() && !text_in(get(p::DENOMINATOR), 1, MAX_DENOMINATOR_BYTES)
        {
            return fail(Rule::U1, "denominator must be 1..64 bytes");
        }
        self.labels(props)
    }

    fn labels(&self, props: &HashMap<PropertyRef, Value>) -> Result<(), MetricsViolation> {
        if !text_in(props.get(&PropertyRef::LABEL), 1, MAX_LABEL_BYTES) {
            return fail(Rule::G1, "label must be 1..64 bytes");
        }
        if !text_in(
            props.get(&PropertyRef::VALUE_DESCRIPTION),
            1,
            MAX_SUMMARY_BYTES,
        ) {
            return fail(Rule::G1, "value_description must be 1..512 bytes");
        }
        Ok(())
    }

    fn graph(
        &self,
        node: &Node,
        owned: &mut HashMap<ModelId, NodeId>,
    ) -> Result<(), MetricsViolation> {
        let ns = self.ns;
        let props = &node.properties;
        let get = |local: u32| props.get(&ns.prop(local));
        let allowed = [
            ns.prop(p::EPOCH_UNIX_MS),
            ns.prop(p::WINDOW_MS),
            ns.prop(p::PRIMARY_AXIS),
            ns.prop(p::SECONDARY_AXIS),
            ns.prop(p::SAMPLE_MODELS),
            PropertyRef::MODEL_REF,
            PropertyRef::LABEL,
            PropertyRef::VALUE_DESCRIPTION,
            PropertyRef::VISIBILITY,
        ];
        let required = [
            ns.prop(p::EPOCH_UNIX_MS),
            ns.prop(p::WINDOW_MS),
            ns.prop(p::PRIMARY_AXIS),
            ns.prop(p::SAMPLE_MODELS),
            PropertyRef::MODEL_REF,
            PropertyRef::LABEL,
            PropertyRef::VALUE_DESCRIPTION,
        ];
        self.check_props(props, &allowed, &required, Rule::S2)?;
        self.check_kinds(props)?;
        self.fallback_shape(node)?;
        if !as_uint(get(p::EPOCH_UNIX_MS)).is_some_and(|epoch| epoch > 0) {
            return fail(Rule::G1, "epoch_unix_ms is a positive uint64");
        }
        let Some(window) =
            as_uint(get(p::WINDOW_MS)).filter(|w| (MIN_WINDOW_MS..=MAX_WINDOW_MS).contains(w))
        else {
            return fail(Rule::G1, "window_ms outside [1000, 900000]");
        };
        self.labels(props)?;
        let primary = parse_axis(ns, get(p::PRIMARY_AXIS).expect("required"))?;
        let secondary = get(p::SECONDARY_AXIS)
            .map(|value| parse_axis(ns, value))
            .transpose()?;

        let set = as_uint(props.get(&PropertyRef::MODEL_REF));
        if model_type(self.store, set) != Some(ns.ty(t::SERIES_SET)) {
            return fail(Rule::S3, "model_ref names a SeriesSet model");
        }
        let set = ModelId::new(set.expect("typed above"));
        let slots: Vec<Option<u64>> = match get(p::SAMPLE_MODELS) {
            Some(Value::List(values)) => values.iter().map(|v| as_uint(Some(v))).collect(),
            _ => Vec::new(),
        };
        let distinct: HashSet<Option<u64>> = slots.iter().copied().collect();
        if slots.len() != SLOTS_PER_GRAPH
            || distinct.len() != SLOTS_PER_GRAPH
            || slots
                .iter()
                .any(|slot| model_type(self.store, *slot) != Some(ns.ty(t::SAMPLE_SERIES)))
        {
            return fail(
                Rule::S3,
                "sample_models lists exactly 18 distinct SampleSeries models",
            );
        }
        let slots: Vec<ModelId> = slots
            .into_iter()
            .map(|slot| ModelId::new(slot.expect("typed above")))
            .collect();
        let mut mine: Vec<ModelId> = vec![set];
        mine.extend(slots.iter().copied());
        for &model in &mine {
            if let Some(other) = owned.insert(model, node.id) {
                return fail(
                    Rule::S3,
                    format!("model {model} is owned by graph {other} too"),
                );
            }
        }
        for other in self.store.iter_nodes() {
            if other.id != node.id && other.node_type != ns.ty(t::SERIES_GRAPH) {
                if let Some(model) = as_uint(other.get_property(PropertyRef::MODEL_REF)) {
                    if mine.contains(&ModelId::new(model)) {
                        return fail(
                            Rule::S3,
                            "a graph's models are referenced by that graph only",
                        );
                    }
                }
            }
        }

        // Descriptors, in SeriesSet order: D1 then D2 for each.
        let descriptors = held_items(self.store, set);
        let mut bound: HashMap<ModelId, (ItemId, Axis)> = HashMap::new();
        let mut keys: HashSet<&str> = HashSet::new();
        let descriptor_allowed = [
            p::SERIES_KEY,
            p::SERIES_LABEL,
            p::SERIES_AXIS,
            p::SAMPLES_MODEL,
            p::SAMPLE_KIND,
            p::INTERVAL_MS,
            p::SUBJECT_KEY,
            p::SUBJECT_LABEL,
            p::UNIT,
            p::DENOMINATOR,
        ]
        .map(|local| ns.prop(local));
        let descriptor_required = &descriptor_allowed[..9];
        for descriptor in &descriptors {
            let dget = |local: u32| descriptor.get_property(ns.prop(local));
            if !descriptor.value.is_null() {
                return fail(Rule::D1, "a descriptor's item value is null");
            }
            self.check_props(
                &descriptor.properties,
                &descriptor_allowed,
                descriptor_required,
                Rule::D1,
            )?;
            let Some(key) = as_str(dget(p::SERIES_KEY)).filter(|key| is_key(key)) else {
                return fail(Rule::D1, "series_key grammar");
            };
            if !keys.insert(key) {
                return fail(Rule::D1, format!("series_key {key} twice in one graph"));
            }
            if !text_in(dget(p::SERIES_LABEL), 1, MAX_SERIES_LABEL_BYTES) {
                return fail(Rule::D1, "series_label must be 1..32 bytes");
            }
            if !as_str(dget(p::SUBJECT_KEY)).is_some_and(is_key) {
                return fail(Rule::D1, "subject_key grammar");
            }
            if !text_in(dget(p::SUBJECT_LABEL), 1, MAX_SUBJECT_LABEL_BYTES) {
                return fail(Rule::D1, "subject_label must be 1..64 bytes");
            }
            if dget(p::DENOMINATOR).is_some()
                && !text_in(dget(p::DENOMINATOR), 1, MAX_DENOMINATOR_BYTES)
            {
                return fail(Rule::D1, "denominator must be 1..64 bytes");
            }
            if !as_uint(dget(p::INTERVAL_MS))
                .is_some_and(|i| (MIN_INTERVAL_MS..=MAX_INTERVAL_MS).contains(&i))
            {
                return fail(Rule::D1, "interval_ms outside [50, 300000]");
            }
            if as_str(dget(p::SAMPLE_KIND))
                .and_then(SampleKind::from_token)
                .is_none()
            {
                return fail(Rule::D1, "sample_kind is instant or interval");
            }
            // D1 (the slot) before D2 (axis and unit): spec 10.3 "each descriptor, D1 then D2".
            let slot = match as_uint(dget(p::SAMPLES_MODEL)).map(ModelId::new) {
                Some(slot) if slots.contains(&slot) && !bound.contains_key(&slot) => slot,
                _ => return fail(Rule::D1, "samples_model is a distinct slot of this graph"),
            };
            let axis = match as_str(dget(p::SERIES_AXIS)) {
                Some("primary") => primary,
                Some("secondary") if secondary.is_some() => secondary.expect("checked"),
                _ => return fail(Rule::D2, "series_axis names no axis of this graph"),
            };
            let Some(unit) = as_str(dget(p::UNIT)).and_then(Unit::from_token) else {
                return fail(Rule::D2, "unknown unit");
            };
            if unit != axis.unit {
                return fail(Rule::D2, "series unit differs from its axis unit");
            }
            bound.insert(slot, (descriptor.item_id, axis));
        }
        let mut cells = HashSet::new();
        for descriptor in &descriptors {
            let label = as_str(descriptor.get_property(ns.prop(p::SERIES_LABEL))).unwrap_or("");
            if !cells.insert(series_cell(label)) {
                return fail(
                    Rule::D1,
                    "fallback Series cells must be distinct within a graph",
                );
            }
        }

        // Slots in sample_models order: D4, T3, T6 (age).
        for slot in &slots {
            let samples = held_items(self.store, *slot);
            let Some((series, axis)) = bound.get(slot) else {
                if !samples.is_empty() {
                    return fail(Rule::D4, format!("unbound slot {slot} holds samples"));
                }
                continue;
            };
            if self.binding_before.get(slot) != Some(series) {
                // D4: a rebound slot holds only items appended after its previous binding ended
                // (the slot was emptied when that series was removed, spec 4.3/5.6); `fresh` is
                // cleared whenever a slot loses or changes a binding within the transaction.
                let fresh = self.fresh.get(slot);
                if samples
                    .iter()
                    .any(|item| !fresh.is_some_and(|fresh| fresh.contains(&item.item_id)))
                {
                    return fail(
                        Rule::D4,
                        format!("slot {slot} rebound without being emptied"),
                    );
                }
            }
            for item in &samples {
                if let Value::Float64(value) = item.value {
                    check_domain(value, axis, Rule::T3)?;
                }
            }
            if let (Some(first), Some(newest)) = (samples.first(), samples.last()) {
                let newest = newest.item_id.get();
                if newest >= window && first.item_id.get() < newest - window {
                    return fail(
                        Rule::T6,
                        "a sample older than newest - window_ms is retained",
                    );
                }
            }
        }
        Ok(())
    }
}
