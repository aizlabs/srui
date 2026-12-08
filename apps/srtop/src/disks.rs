//! The disk activity section (design §§6–8, 12, 22, 29; PX-055): a
//! `Column` under the memory detail holding three `Text` lines — the scope
//! and aggregate rules, the host total, and the device count — and a
//! standard `Table` over its own model, one row per block device.
//!
//! The table is the process table's kind of collection: a dense model of
//! at most [`MAX_DISK_ROWS`] items that the generic client renders with its
//! native, virtualized table view, so a large device set costs the client
//! only the rows on screen. The section is charged a fixed reserve in every
//! catch-up snapshot ([`DISKS_RESERVE_BYTES`]), so the process rows that fit
//! never depend on how many devices a host has, and the device rows are
//! bounded by that reserve the way the process rows are bounded by the
//! frame: rows are listed in table order while they fit
//! [`DISK_ROWS_BUDGET_BYTES`], and the devices line counts the rest. A row
//! is charged its name, kind, host-total and identity cells as they are and
//! every other cell at its bound, so a changing rate never changes which
//! rows fit. The host total covers every device read, listed or not. srtop
//! answers no client range request (PX-008's audit forbids it), so the model
//! is never sparse.
//!
//! A row is keyed by its device's name, `major:minor` and disk sequence
//! number: a device recreated under its name is a new row with a new item
//! ID, and a device that stays keeps its item ID, so a client's selection
//! stays on it. Every refresh that changes something is one transaction of
//! model deletes, inserts and updates and the lines' scalar `SET_PROPERTY`s
//! (the model operations are never coalesced, §12), and an unchanged sample
//! publishes nothing. [`crate::diskio`] holds the rules and the wording.
use crate::diskio::{self, Lines};
use crate::metric::{self, MetricDefinition};
use crate::source::{DiskFigure, MAX_DISK_DEVICES};
use crate::summary::{Line, MAX_SUMMARY_TEXT_BYTES};
use crate::{bounded, COLUMN};
use srui_sdk::{
    EnumToken, ItemId, ModelId, NodeId, Operation, PropertyRef, SpacingRole, Table, TypeRef, Value,
};
use srui_semantic_tree::ModelItem;
use srui_sessiond::{Session, SessionError};
use std::collections::HashMap;

/// The section's own column, right under the memory detail.
pub const DISKS: NodeId = NodeId::new(139);
/// What the figures are and which devices the host total adds.
pub const DISK_SCOPE: NodeId = NodeId::new(140);
/// The host total.
pub const DISK_TOTAL: NodeId = NodeId::new(141);
/// How many devices were read, added, left out or not read.
pub const DISK_DEVICES: NodeId = NodeId::new(142);
/// The device table.
pub const DISK_TABLE: NodeId = NodeId::new(143);
/// The device table's model.
pub const DISK_MODEL: ModelId = ModelId::new(3);

/// The section's lines, in published order: the order of
/// [`Lines::lines`].
pub const DISK_LINES: [NodeId; 3] = [DISK_SCOPE, DISK_TOTAL, DISK_DEVICES];

/// How many nodes the section adds to the shell: its column, its lines and
/// its table, numbered consecutively from [`DISKS`].
pub const NODE_COUNT: usize = 2 + DISK_LINES.len();
const _: () = assert!(DISK_TABLE.get() - DISKS.get() + 1 == NODE_COUNT as u64);

/// The most rows the table holds: one per device a sample reads.
pub const MAX_DISK_ROWS: usize = MAX_DISK_DEVICES;

/// The table's columns, in published order; each heading is its
/// definition's label, so a heading always names the cell beneath it.
pub const DEVICE_COLUMNS: [MetricDefinition; 15] = [
    metric::DISK_DEVICE,
    metric::DISK_KIND,
    metric::DISK_COUNTED,
    metric::DISK_READ_RATE,
    metric::DISK_WRITE_RATE,
    metric::DISK_READ_OPERATIONS,
    metric::DISK_WRITE_OPERATIONS,
    metric::DISK_BUSY,
    metric::DISK_IN_FLIGHT,
    metric::DISK_DISCARD_RATE,
    metric::DISK_FLUSH_OPERATIONS,
    metric::DISK_READ_TOTAL,
    metric::DISK_WRITTEN_TOTAL,
    metric::DISK_RATE_BASELINE,
    metric::DISK_IDENTITY,
];

/// The longest text of each column's cell, in bytes, before the cut mark.
/// Every cell this app writes fits; a longer one is cut, never dropped.
///
/// The bound of every other column is the longest text [`crate::diskio`]
/// can write into it: a byte rate or total is at most `15.9 EiB/s`,
/// `Not reported`, `Warming up` or `Too large`; an operation rate or a busy
/// share is at most a 64-bit count of tenths with its unit; the in-flight
/// count at most twenty digits; the baseline at most
/// [`diskio::baseline_text`]'s longest. `every_cell_fits_its_column`
/// checks them at the extremes.
pub const CELL_BYTES: [usize; 15] = [64, 160, 96, 12, 12, 24, 24, 24, 20, 12, 24, 12, 12, 56, 160];

/// The columns whose cells change only with the device itself (its name,
/// kind, host-total status and identity): a row is charged these as they
/// are, and every other cell at its bound.
const STABLE_COLUMNS: [usize; 4] = [0, 1, 2, 14];

/// A `ModelItem`'s framing and item ID, and its list value's framing.
const ROW_FRAMING_BYTES: usize = 17 + 7;
/// A cell's value framing.
const CELL_FRAMING_BYTES: usize = 7;
/// The cut mark `bounded` appends.
const CUT_MARK_BYTES: usize = 3;

/// The most one row can encode to inside a model operation: every cell at
/// its bound with the cut mark.
pub const MAX_DISK_ROW_BYTES: usize = {
    let mut bytes = ROW_FRAMING_BYTES;
    let mut column = 0;
    while column < CELL_BYTES.len() {
        bytes += CELL_FRAMING_BYTES + CELL_BYTES[column] + CUT_MARK_BYTES;
        column += 1;
    }
    bytes
};

/// What the section's nodes are charged in every catch-up snapshot: its
/// column, three lines at [`MAX_SUMMARY_TEXT_BYTES`], the table with its
/// headings, label and description, and the model's creation and the range
/// operation its rows travel in.
pub const DISK_SECTION_BYTES: usize = 4 * 1024;

/// What the device rows are charged in every catch-up snapshot, at most:
/// rows are listed while their charges fit it.
pub const DISK_ROWS_BUDGET_BYTES: usize = 124 * 1024;

/// What the section is charged in every catch-up snapshot (PX-055), whatever
/// the host has, so the process rows that fit never depend on the device
/// count. `the_widest_section_fits_its_reserve` checks it on the protocol's
/// encoder.
pub const DISKS_RESERVE_BYTES: usize = DISK_SECTION_BYTES + DISK_ROWS_BUDGET_BYTES;
const _: () = assert!(MAX_DISK_ROW_BYTES <= DISK_ROWS_BUDGET_BYTES);

/// The table's accessible label.
pub const TABLE_LABEL: &str = "Block devices";
/// The table's accessible description.
pub const TABLE_DESCRIPTION: &str = "One row per block device the kernel lists, partitions \
     and stacked devices included, in the kernel's order. Rates are per second between two \
     reads; In host total says whether the device is added to the host total and why not.";

/// The table's headings.
pub fn headings() -> Vec<Value> {
    DEVICE_COLUMNS
        .iter()
        .map(|column| Value::String(column.label.to_string()))
        .collect()
}

/// What one row stands for: a device instance. The same name under another
/// `major:minor` or disk sequence number is another row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceKey {
    pub name: String,
    pub major: u32,
    pub minor: u32,
    pub diskseq: Option<u64>,
}

/// What the section should show: its lines and its rows, in table order.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub lines: Lines,
    pub rows: Vec<(DeviceKey, Value)>,
}

/// The section before any sample: no row.
pub fn unsampled() -> Target {
    Target {
        lines: diskio::unsampled(),
        rows: Vec::new(),
    }
}

/// The section one sample's disk figure states. A figure the sample could
/// not read has no rows: rows of an earlier read would be stale. Rows are
/// listed in the kernel's order while their charges fit
/// [`DISK_ROWS_BUDGET_BYTES`]; the devices line counts those left out.
pub fn target(disks: &DiskFigure) -> Target {
    let mut rows = Vec::new();
    let mut unlisted = 0;
    if let Ok(activity) = disks {
        let cells: Vec<Vec<Value>> = activity
            .devices
            .iter()
            .map(|device| bounded_cells(diskio::cells(device)))
            .collect();
        let charges: Vec<usize> = cells.iter().map(|cells| row_charge(cells)).collect();
        let listed = listed_prefix(&charges, DISK_ROWS_BUDGET_BYTES);
        unlisted = activity.devices.len() - listed;
        for (device, cells) in activity.devices.iter().zip(cells).take(listed) {
            let key = DeviceKey {
                name: device.counters.name.clone(),
                major: device.counters.major,
                minor: device.counters.minor,
                diskseq: device
                    .topology
                    .as_ref()
                    .ok()
                    .and_then(|topology| topology.diskseq),
            };
            rows.push((key, Value::List(cells)));
        }
    }
    Target {
        lines: diskio::describe(disks, unlisted),
        rows,
    }
}

/// How many of the rows `charges` describe, in order, the table lists: at
/// most [`MAX_DISK_ROWS`], while their charges add up to at most `budget`.
/// The first row that does not fit ends the listing, so the listed rows are
/// always a prefix in the kernel's order and a narrower row never jumps
/// ahead of a wider one.
fn listed_prefix(charges: &[usize], budget: usize) -> usize {
    let mut spent = 0usize;
    let mut listed = 0;
    for charge in charges.iter().take(MAX_DISK_ROWS) {
        match spent.checked_add(*charge) {
            Some(total) if total <= budget => {
                spent = total;
                listed += 1;
            }
            _ => break,
        }
    }
    listed
}

/// A row's cells, each cut to its column's bound.
fn bounded_cells(cells: Vec<Value>) -> Vec<Value> {
    cells
        .into_iter()
        .zip(CELL_BYTES)
        .map(|(cell, limit)| match cell {
            Value::String(text) => Value::String(bounded(&text, limit)),
            other => other,
        })
        .collect()
}

/// What a row of `cells` is charged against [`DISK_ROWS_BUDGET_BYTES`]: its
/// stable cells as they are and every other cell at its bound with the cut
/// mark, each with its framing. Never less than the row encodes to.
pub fn row_charge(cells: &[Value]) -> usize {
    ROW_FRAMING_BYTES
        + cells
            .iter()
            .enumerate()
            .map(|(column, cell)| {
                let text = match cell {
                    Value::String(text) if STABLE_COLUMNS.contains(&column) => text.len(),
                    _ => CELL_BYTES.get(column).copied().unwrap_or(0) + CUT_MARK_BYTES,
                };
                CELL_FRAMING_BYTES + text
            })
            .sum::<usize>()
}

/// One published row.
#[derive(Debug, Clone, PartialEq)]
struct PublishedRow {
    key: DeviceKey,
    item_id: ItemId,
    value: Value,
}

impl PublishedRow {
    fn item(&self) -> ModelItem {
        ModelItem::with_value(self.item_id, self.value.clone())
    }
}

/// One planned change, as it is applied to the view once its transaction
/// commits.
#[derive(Debug, Clone, PartialEq)]
enum Change {
    Delete(Vec<ItemId>),
    Insert(usize, Vec<PublishedRow>),
    Update(Vec<PublishedRow>),
    Line(usize, Line),
}

impl Change {
    fn operations(&self) -> Vec<Operation> {
        match self {
            Self::Delete(ids) => vec![Operation::model_delete_items(
                DISK_MODEL,
                ids.iter().copied(),
            )],
            Self::Insert(index, rows) => vec![Operation::model_insert(
                DISK_MODEL,
                *index as u64,
                rows.iter().map(PublishedRow::item),
            )],
            Self::Update(rows) => vec![Operation::model_update(
                DISK_MODEL,
                None,
                rows.iter().map(PublishedRow::item),
            )],
            Self::Line(index, line) => line_properties(line)
                .into_iter()
                .map(|(property, value)| {
                    Operation::set_property(DISK_LINES[*index], property, value)
                })
                .collect(),
        }
    }
}

/// A line's published text and role.
fn line_properties(line: &Line) -> [(PropertyRef, Value); 2] {
    [
        (
            PropertyRef::TEXT,
            Value::String(bounded(&line.text, MAX_SUMMARY_TEXT_BYTES)),
        ),
        (PropertyRef::ROLE, Value::from(EnumToken::from(line.role))),
    ]
}

/// The section as the client holds it, and the allocator of its rows' item
/// IDs.
#[derive(Debug, Clone)]
pub struct DiskView {
    rows: Vec<PublishedRow>,
    lines: Lines,
    next_item: u64,
}

impl DiskView {
    /// The view of `target` and the operations that create the section and
    /// its model with `target`'s rows, in inserts of at most `batch` items:
    /// first the model's (with the shell's other models), then the nodes'
    /// (after the memory detail's).
    pub fn start(target: Target, batch: usize) -> (Self, Vec<Operation>, Vec<Operation>) {
        let mut view = Self {
            rows: Vec::new(),
            lines: target.lines.clone(),
            next_item: 1,
        };
        view.rows = target
            .rows
            .into_iter()
            .map(|(key, value)| view.row(key, value))
            .collect();
        let mut model = vec![Operation::create_model(DISK_MODEL, TypeRef::TABLE, 0)];
        for (index, chunk) in view.rows.chunks(batch.max(1)).enumerate() {
            model.push(Operation::model_insert(
                DISK_MODEL,
                (index * batch.max(1)) as u64,
                chunk.iter().map(PublishedRow::item),
            ));
        }
        let label = |text: &str| (PropertyRef::LABEL, Value::from(text));
        let mut nodes = vec![Operation::create_node(
            DISKS,
            TypeRef::COLUMN,
            Some(COLUMN),
            None,
            vec![
                label("Disk activity"),
                (
                    PropertyRef::SPACING_ROLE,
                    Value::from(EnumToken::from(SpacingRole::Tight)),
                ),
            ],
        )];
        for (node, line) in DISK_LINES.into_iter().zip(view.lines.lines()) {
            nodes.push(Operation::create_node(
                node,
                TypeRef::TEXT,
                Some(DISKS),
                None,
                line_properties(line).to_vec(),
            ));
        }
        nodes.push(
            Table::builder(DISK_TABLE)
                .parent(DISKS)
                .model_ref(DISK_MODEL)
                .columns(headings())
                .label(TABLE_LABEL)
                .accessible_description(TABLE_DESCRIPTION)
                .property(PropertyRef::READ_ONLY, true)
                .into_operation(),
        );
        (view, model, nodes)
    }

    /// A published row for `key`, under a new item ID.
    fn row(&mut self, key: DeviceKey, value: Value) -> PublishedRow {
        let item_id = ItemId::new(self.next_item);
        self.next_item += 1;
        PublishedRow {
            key,
            item_id,
            value,
        }
    }

    /// The published lines.
    pub fn lines(&self) -> &Lines {
        &self.lines
    }

    /// The published rows' device names and item IDs, in table order.
    pub fn rows(&self) -> Vec<(String, ItemId)> {
        self.rows
            .iter()
            .map(|row| (row.key.name.clone(), row.item_id))
            .collect()
    }

    /// The changes that turn what the client holds into `target`: deletes
    /// of the rows that left or must move, inserts of the new and moved ones
    /// at their places (a moved row keeps its item ID), updates of the rows
    /// that stayed and changed, and the lines that changed. Applied in this
    /// order, every prefix leaves the model valid.
    fn plan(&mut self, target: Target, batch: usize) -> Vec<Change> {
        let batch = batch.max(1);
        let wanted: HashMap<&DeviceKey, usize> = target
            .rows
            .iter()
            .enumerate()
            .map(|(index, (key, _))| (key, index))
            .collect();
        // The published rows that stay, with their target places, in
        // published order; the longest run already in target order stays
        // put, and the rest move.
        let staying: Vec<(usize, usize)> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| wanted.get(&row.key).map(|place| (at, *place)))
            .collect();
        let kept = longest_increasing(&staying.iter().map(|(_, place)| *place).collect::<Vec<_>>());
        let kept: Vec<usize> = kept.into_iter().map(|index| staying[index].0).collect();
        let kept_set: std::collections::HashSet<usize> = kept.iter().copied().collect();
        let mut reused: HashMap<DeviceKey, ItemId> = HashMap::new();
        let mut deleted = Vec::new();
        for (at, row) in self.rows.iter().enumerate() {
            if !kept_set.contains(&at) {
                if wanted.contains_key(&row.key) {
                    reused.insert(row.key.clone(), row.item_id);
                }
                deleted.push(row.item_id);
            }
        }
        let old: HashMap<DeviceKey, PublishedRow> = kept
            .iter()
            .map(|at| (self.rows[*at].key.clone(), self.rows[*at].clone()))
            .collect();
        let mut changes = Vec::new();
        for ids in deleted.chunks(batch) {
            changes.push(Change::Delete(ids.to_vec()));
        }
        let mut run: Option<(usize, Vec<PublishedRow>)> = None;
        let mut updated = Vec::new();
        for (place, (key, value)) in target.rows.into_iter().enumerate() {
            if let Some(row) = old.get(&key) {
                if let Some((index, rows)) = run.take() {
                    changes.push(Change::Insert(index, rows));
                }
                if row.value != value {
                    updated.push(PublishedRow {
                        value,
                        ..row.clone()
                    });
                }
                continue;
            }
            let row = match reused.remove(&key) {
                Some(item_id) => PublishedRow {
                    key,
                    item_id,
                    value,
                },
                None => self.row(key, value),
            };
            match &mut run {
                Some((index, rows)) if rows.len() < batch && *index + rows.len() == place => {
                    rows.push(row)
                }
                _ => {
                    if let Some((index, rows)) = run.take() {
                        changes.push(Change::Insert(index, rows));
                    }
                    run = Some((place, vec![row]));
                }
            }
        }
        if let Some((index, rows)) = run.take() {
            changes.push(Change::Insert(index, rows));
        }
        for rows in updated.chunks(batch) {
            changes.push(Change::Update(rows.to_vec()));
        }
        for (index, (now, next)) in self
            .lines
            .lines()
            .into_iter()
            .zip(target.lines.lines())
            .enumerate()
        {
            if now != next {
                changes.push(Change::Line(index, next.clone()));
            }
        }
        changes
    }

    /// Records one committed change.
    fn record(&mut self, change: Change) {
        match change {
            Change::Delete(ids) => self.rows.retain(|row| !ids.contains(&row.item_id)),
            Change::Insert(index, rows) => {
                self.rows.splice(index..index, rows);
            }
            Change::Update(rows) => {
                for updated in rows {
                    if let Some(row) = self
                        .rows
                        .iter_mut()
                        .find(|row| row.item_id == updated.item_id)
                    {
                        *row = updated;
                    }
                }
            }
            Change::Line(0, line) => self.lines.scope = line,
            Change::Line(1, line) => self.lines.total = line,
            Change::Line(_, line) => self.lines.devices = line,
        }
    }

    /// Publishes `target`: nothing when it is what the client holds, and
    /// otherwise its changes in as few transactions as this store's
    /// operation bound allows (one, under the default bounds). Returns the
    /// transactions committed. A transaction that fails leaves the view
    /// holding what did commit.
    pub fn publish(&mut self, session: &Session, target: Target) -> Result<usize, SessionError> {
        let (batch, max_ops) = session.with_store(|store| {
            let limits = store.limits();
            (
                limits
                    .max_items_per_model_operation
                    .clamp(1, srui_semantic_tree::DEFAULT_MAX_ITEMS_PER_MODEL_OPERATION),
                limits.max_transaction_operations.max(2),
            )
        });
        self.publish_within(session, target, batch, max_ops)
    }

    /// [`Self::publish`] under explicit bounds: at most `batch` items per
    /// model operation and `max_ops` operations per transaction.
    fn publish_within(
        &mut self,
        session: &Session,
        target: Target,
        batch: usize,
        max_ops: usize,
    ) -> Result<usize, SessionError> {
        let changes = self.plan(target, batch);
        let mut transactions = 0;
        let mut pending: Vec<Change> = Vec::new();
        let mut operations = 0;
        for change in changes {
            let count = change.operations().len();
            if operations + count > max_ops && !pending.is_empty() {
                self.commit(session, std::mem::take(&mut pending))?;
                transactions += 1;
                operations = 0;
            }
            operations += count;
            pending.push(change);
        }
        if !pending.is_empty() {
            self.commit(session, pending)?;
            transactions += 1;
        }
        Ok(transactions)
    }

    fn commit(&mut self, session: &Session, changes: Vec<Change>) -> Result<(), SessionError> {
        session.transaction(|ui| {
            for change in &changes {
                for operation in change.operations() {
                    ui.apply_op(&operation)?;
                }
            }
            Ok(())
        })?;
        for change in changes {
            self.record(change);
        }
        Ok(())
    }
}

/// The indices of one longest strictly increasing subsequence of `values`,
/// in order: O(n log n).
fn longest_increasing(values: &[usize]) -> Vec<usize> {
    // tails[k]: the index of the smallest last value of an increasing run of
    // length k + 1; previous[i]: the index before i in its run.
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; values.len()];
    for (index, value) in values.iter().enumerate() {
        let length = tails.partition_point(|&tail| values[tail] < *value);
        previous[index] = length.checked_sub(1).map(|before| tails[before]);
        if length == tails.len() {
            tails.push(index);
        } else {
            tails[length] = index;
        }
    }
    let mut run = Vec::with_capacity(tails.len());
    let mut at = tails.last().copied();
    while let Some(index) = at {
        run.push(index);
        at = previous[index];
    }
    run.reverse();
    run
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diskio::{TOO_LARGE, WARMING_UP};
    use crate::source::{
        DiscardCounters, DiskActivity, DiskCounters, DiskDevice, DiskInterval, DiskKind, DiskRate,
        DiskTopology, FigureGap, NewBaseline,
    };
    use std::time::Duration;

    fn key(name: &str, diskseq: u64) -> DeviceKey {
        DeviceKey {
            name: name.to_string(),
            major: 8,
            minor: 0,
            diskseq: Some(diskseq),
        }
    }

    fn cell_row(name: &str, value: &str) -> Value {
        Value::List(vec![Value::from(name), Value::from(value)])
    }

    fn rows_target(rows: &[(&str, u64, &str)]) -> Target {
        Target {
            lines: diskio::unsampled(),
            rows: rows
                .iter()
                .map(|(name, diskseq, value)| (key(name, *diskseq), cell_row(name, value)))
                .collect(),
        }
    }

    /// A session holding the uncollected shell, whose disk section is the
    /// unsampled one, and the view that matches it.
    fn shell() -> (Session, DiskView) {
        let session = Session::mint();
        crate::initialize(&session).unwrap();
        let (view, ..) = DiskView::start(unsampled(), 1);
        (session, view)
    }

    /// The model as the store holds it: each item's ID and value, in order.
    fn model(session: &Session) -> Vec<(ItemId, Value)> {
        session.with_store(|store| {
            let model = store.get_model(DISK_MODEL).unwrap();
            (0..model.item_count())
                .map(|index| {
                    let item = model.get_item_by_index(index).expect("a dense model");
                    (item.item_id, item.value.clone())
                })
                .collect()
        })
    }

    fn operations_since(session: &Session, revision: u64) -> Vec<Operation> {
        session
            .collect_replayed_transactions(revision)
            .unwrap()
            .into_iter()
            .flat_map(|transaction| transaction.operations)
            .map(|op| Operation::try_from(op).unwrap())
            .collect()
    }

    #[test]
    fn rows_keep_their_item_ids_and_only_what_changed_is_sent() {
        let (session, mut view) = shell();
        let revision = session.current_revision();
        let first = rows_target(&[("sda", 1, "a"), ("sdb", 2, "b"), ("sdc", 3, "c")]);
        assert_eq!(view.publish(&session, first.clone()).unwrap(), 1);
        let ids: HashMap<String, ItemId> = view.rows().into_iter().collect();
        assert_eq!(
            model(&session),
            [
                (ids["sda"], cell_row("sda", "a")),
                (ids["sdb"], cell_row("sdb", "b")),
                (ids["sdc"], cell_row("sdc", "c")),
            ]
        );
        // Only model operations and the lines' scalar sets, never a node
        // created, deleted or moved.
        for operation in operations_since(&session, revision) {
            assert!(
                matches!(
                    operation,
                    Operation::ModelInsert { .. }
                        | Operation::ModelDelete { .. }
                        | Operation::ModelUpdate { .. }
                        | Operation::SetProperty { .. }
                ),
                "{operation:?}"
            );
        }
        // The same target sends nothing at all.
        let revision = session.current_revision();
        assert_eq!(view.publish(&session, first).unwrap(), 0);
        assert_eq!(session.current_revision(), revision);
        // One row's value changes: exactly one update of that item.
        let revision = session.current_revision();
        let changed = rows_target(&[("sda", 1, "a"), ("sdb", 2, "B"), ("sdc", 3, "c")]);
        assert_eq!(view.publish(&session, changed).unwrap(), 1);
        assert_eq!(
            operations_since(&session, revision),
            [Operation::model_update(
                DISK_MODEL,
                None,
                [ModelItem::with_value(ids["sdb"], cell_row("sdb", "B"))]
            )]
        );
        // sdb removed, sdd plugged in, sda and sdc swap places, sdc
        // recreated under a new disk sequence number: the staying row keeps
        // its item ID wherever it moves, and the recreated one is new.
        let next = rows_target(&[("sdc", 9, "c2"), ("sda", 1, "a"), ("sdd", 4, "d")]);
        view.publish(&session, next).unwrap();
        let after: HashMap<String, ItemId> = view.rows().into_iter().collect();
        assert_eq!(after["sda"], ids["sda"]);
        assert_ne!(after["sdc"], ids["sdc"], "a recreated device is a new row");
        assert!(!after.contains_key("sdb"));
        assert_eq!(
            model(&session),
            [
                (after["sdc"], cell_row("sdc", "c2")),
                (after["sda"], cell_row("sda", "a")),
                (after["sdd"], cell_row("sdd", "d")),
            ]
        );
        // A row that moves keeps its item ID.
        let swapped = rows_target(&[("sda", 1, "a"), ("sdd", 4, "d"), ("sdc", 9, "c2")]);
        view.publish(&session, swapped).unwrap();
        let moved: HashMap<String, ItemId> = view.rows().into_iter().collect();
        assert_eq!(moved, after);
        assert_eq!(model(&session).len(), 3);
        // An unreadable figure empties the table: no stale row is kept.
        view.publish(
            &session,
            target(&Err(FigureGap::Unread(
                crate::source::MissingReason::Denied,
            )
            .into())),
        )
        .unwrap();
        assert!(model(&session).is_empty());
        assert!(view.rows().is_empty());
    }

    /// Generated sequences of device sets: after every publication the
    /// model holds exactly the target, in order, and every device present
    /// in two consecutive targets kept its item ID. Run under a tight
    /// operation bound too, so a publication split across transactions
    /// converges the same way. SplitMix64, so every case reproduces.
    #[test]
    fn generated_device_sets_converge_and_keep_identities() {
        let mut state = 0xD15C_5E70_0000_0055u64;
        let mut next = move || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        for (batch, max_ops) in [(10_000, 10_000), (2, 3), (1, 2)] {
            let (session, mut view) = shell();
            let mut previous: HashMap<DeviceKey, ItemId> = HashMap::new();
            for round in 0..150 {
                let mut names: Vec<u64> = (0..next() % 24).map(|_| next() % 32).collect();
                names.sort_unstable();
                names.dedup();
                // Shuffle a little: moves as well as inserts and deletes.
                if names.len() > 2 && next() % 3 == 0 {
                    let a = (next() % names.len() as u64) as usize;
                    let b = (next() % names.len() as u64) as usize;
                    names.swap(a, b);
                }
                let target = Target {
                    lines: diskio::unsampled(),
                    rows: names
                        .iter()
                        .map(|n| {
                            let key = DeviceKey {
                                name: format!("d{n}"),
                                major: 8,
                                minor: *n as u32,
                                diskseq: Some(1 + next() % 2),
                            };
                            let value = cell_row(&key.name, &format!("{}", next() % 3));
                            (key, value)
                        })
                        .collect(),
                };
                let expected: Vec<Value> =
                    target.rows.iter().map(|(_, value)| value.clone()).collect();
                let keys: Vec<DeviceKey> = target.rows.iter().map(|(key, _)| key.clone()).collect();
                view.publish_within(&session, target, batch, max_ops)
                    .unwrap();
                let held = model(&session);
                assert_eq!(
                    held.iter()
                        .map(|(_, value)| value.clone())
                        .collect::<Vec<_>>(),
                    expected,
                    "round {round} ({batch}, {max_ops})"
                );
                let now: HashMap<DeviceKey, ItemId> = keys
                    .iter()
                    .cloned()
                    .zip(held.iter().map(|(id, _)| *id))
                    .collect();
                for (key, id) in &now {
                    if let Some(before) = previous.get(key) {
                        assert_eq!(before, id, "round {round}: {key:?} changed identity");
                    }
                }
                previous = now;
            }
        }
    }

    #[test]
    fn a_plan_never_puts_more_items_in_one_operation_than_the_batch() {
        let (_, mut view) = shell();
        let target = rows_target(&[
            ("a", 1, "x"),
            ("b", 1, "x"),
            ("c", 1, "x"),
            ("d", 1, "x"),
            ("e", 1, "x"),
        ]);
        for change in view.plan(target, 2) {
            match change {
                Change::Insert(_, rows) | Change::Update(rows) => assert!(rows.len() <= 2),
                Change::Delete(ids) => assert!(ids.len() <= 2),
                Change::Line(..) => {}
            }
        }
    }

    /// The listing is a prefix: the first row that does not fit ends it,
    /// even where a narrower row after it would fit, and no more than
    /// [`MAX_DISK_ROWS`] are listed however narrow they are.
    #[test]
    fn the_listing_is_a_prefix_bounded_by_bytes_and_by_rows() {
        assert_eq!(listed_prefix(&[], 100), 0);
        assert_eq!(listed_prefix(&[40, 60], 100), 2);
        assert_eq!(listed_prefix(&[40, 61], 100), 1);
        assert_eq!(listed_prefix(&[90, 20, 5, 5], 100), 1);
        assert_eq!(listed_prefix(&[101, 1], 100), 0);
        assert_eq!(listed_prefix(&[usize::MAX, 1], usize::MAX), 1);
        assert_eq!(listed_prefix(&[1, usize::MAX], usize::MAX), 1);
        assert_eq!(
            listed_prefix(&vec![1; MAX_DISK_ROWS + 5], usize::MAX),
            MAX_DISK_ROWS
        );
    }

    #[test]
    fn the_longest_increasing_run_is_kept() {
        assert_eq!(longest_increasing(&[]), Vec::<usize>::new());
        assert_eq!(longest_increasing(&[0, 1, 2]), [0, 1, 2]);
        assert_eq!(longest_increasing(&[2, 0, 1]), [1, 2]);
        let run = longest_increasing(&[3, 1, 4, 1, 5, 9, 2, 6]);
        assert_eq!(run.len(), 4);
        let values = [3, 1, 4, 1, 5, 9, 2, 6];
        assert!(run
            .windows(2)
            .all(|pair| values[pair[0]] < values[pair[1]] && pair[0] < pair[1]));
    }

    fn extreme_device(kind: DiskKind, rate: DiskRate, discards: bool, flushes: bool) -> DiskDevice {
        DiskDevice {
            counters: DiskCounters {
                major: u32::MAX,
                minor: u32::MAX,
                name: "n".repeat(crate::source::MAX_DISK_NAME_BYTES),
                reads: u64::MAX,
                sectors_read: u64::MAX,
                writes: u64::MAX,
                sectors_written: u64::MAX,
                in_flight: u64::MAX,
                io_ms: u64::MAX,
                discards: discards.then_some(DiscardCounters {
                    completed: u64::MAX,
                    sectors: u64::MAX,
                }),
                flushes: flushes.then_some(u64::MAX),
            },
            topology: Ok(DiskTopology {
                kind,
                lower: vec!["l".repeat(96); crate::source::MAX_LOWER_DEVICES],
                lower_omitted: usize::MAX,
                diskseq: Some(u64::MAX),
                stable_id: Some(format!("wwid {}", "w".repeat(97))),
                iostats: None,
            }),
            rate,
        }
    }

    /// Every text `diskio` can write into a rate, level, total or baseline
    /// cell fits that column's bound, so a row's charge, which counts those
    /// cells at their bounds, is never below what the row encodes to.
    #[test]
    fn every_cell_fits_its_column() {
        let mut rates = vec![DiskRate::WarmingUp(NewBaseline::CountersWentBack)];
        for (count, nanos) in [(u64::MAX, 1), (u64::MAX, u64::MAX), (1, 1), (0, 1), (1, 3)] {
            rates.push(DiskRate::Measured(DiskInterval {
                elapsed: Duration::from_nanos(nanos),
                reads: count,
                sectors_read: count,
                writes: count,
                sectors_written: count,
                io_ms: count,
                discard_sectors: Some(count),
                flushes: Some(count),
            }));
        }
        for why in [
            NewBaseline::FirstRead,
            NewBaseline::NewDevice,
            NewBaseline::Recreated,
            NewBaseline::CountersWentBack,
            NewBaseline::NoInterval,
        ] {
            rates.push(DiskRate::WarmingUp(why));
        }
        let mut seen_too_large = false;
        for kind in [
            DiskKind::Disk,
            DiskKind::Partition {
                parent: "p".repeat(64),
            },
        ] {
            for rate in &rates {
                for (discards, flushes) in [(true, true), (false, false)] {
                    let device = extreme_device(kind.clone(), *rate, discards, flushes);
                    let cells = diskio::cells(&device);
                    assert_eq!(cells.len(), DEVICE_COLUMNS.len());
                    for (column, cell) in cells.iter().enumerate() {
                        let Value::String(text) = cell else {
                            panic!("{cell:?}")
                        };
                        seen_too_large |= text == TOO_LARGE;
                        if !STABLE_COLUMNS.contains(&column) {
                            assert!(
                                text.len() <= CELL_BYTES[column],
                                "column {column} ({}): {text:?} is {} bytes, above {}",
                                DEVICE_COLUMNS[column].label,
                                text.len(),
                                CELL_BYTES[column]
                            );
                        }
                    }
                    // The charge is never below the row's own encoding.
                    let bounded = bounded_cells(cells);
                    let item =
                        ModelItem::with_value(ItemId::new(u64::MAX), Value::List(bounded.clone()));
                    let encoded = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                        msg: Some(srui_protocol::srui_message::Msg::Transaction(
                            srui_protocol::Transaction {
                                base_revision: 0,
                                new_revision: 0,
                                priority: 0,
                                operations: vec![
                                    Operation::model_insert(DISK_MODEL, 0, [item]).to_wire()
                                ],
                            },
                        )),
                    });
                    assert!(row_charge(&bounded) + 64 >= encoded, "{encoded}");
                    assert!(row_charge(&bounded) <= MAX_DISK_ROW_BYTES);
                }
            }
        }
        assert!(seen_too_large);
        // A warming-up rate is a word in every rate column.
        let warming = extreme_device(
            DiskKind::Disk,
            DiskRate::WarmingUp(NewBaseline::FirstRead),
            true,
            true,
        );
        let cells = diskio::cells(&warming);
        for column in [3, 4, 5, 6, 7, 9, 10] {
            assert_eq!(cells[column], Value::from(WARMING_UP), "column {column}");
        }
    }

    /// The table lists rows while their charges fit its share of a
    /// snapshot, a prefix in the kernel's order, and the devices line counts
    /// the rest; the host total still covers them.
    #[test]
    fn a_large_device_set_is_listed_up_to_its_share_and_the_rest_are_counted() {
        let devices: Vec<DiskDevice> = (0..crate::source::MAX_DISK_DEVICES as u32)
            .map(|index| DiskDevice {
                counters: DiskCounters {
                    major: 8,
                    minor: index,
                    name: format!("sd{index}"),
                    reads: 1,
                    sectors_read: 1,
                    writes: 1,
                    sectors_written: 1,
                    in_flight: 0,
                    io_ms: 1,
                    discards: None,
                    flushes: None,
                },
                topology: Ok(DiskTopology {
                    kind: DiskKind::Disk,
                    lower: Vec::new(),
                    lower_omitted: 0,
                    diskseq: Some(u64::from(index)),
                    stable_id: Some(format!("wwid {}", "w".repeat(96))),
                    iostats: None,
                }),
                rate: DiskRate::Measured(DiskInterval {
                    elapsed: Duration::from_secs(1),
                    reads: 1,
                    sectors_read: 1,
                    writes: 1,
                    sectors_written: 1,
                    io_ms: 1,
                    discard_sectors: None,
                    flushes: None,
                }),
            })
            .collect();
        let activity = DiskActivity {
            devices,
            not_read: 0,
            truncated: false,
        };
        let shown = target(&Ok(activity.clone()));
        let listed = shown.rows.len();
        assert!(listed > 100 && listed < activity.devices.len(), "{listed}");
        let charged: usize = shown
            .rows
            .iter()
            .map(|(_, value)| match value {
                Value::List(cells) => row_charge(cells),
                other => panic!("{other:?}"),
            })
            .sum();
        assert!(charged <= DISK_ROWS_BUDGET_BYTES);
        for (index, (key, _)) in shown.rows.iter().enumerate() {
            assert_eq!(
                key.name,
                format!("sd{index}"),
                "a prefix in the kernel's order"
            );
        }
        assert!(
            shown.lines.devices.text.contains(&format!(
                " · {} not listed in the table",
                activity.devices.len() - listed
            )),
            "{}",
            shown.lines.devices.text
        );
        assert!(
            shown
                .lines
                .total
                .text
                .starts_with("Host disk total (1024 disks: sd0, sd1, sd2, sd3 and 1020 more)"),
            "{}",
            shown.lines.total.text
        );
        // A rate that changes never changes which rows fit.
        let mut faster = activity.clone();
        for device in &mut faster.devices {
            if let DiskRate::Measured(interval) = &mut device.rate {
                interval.sectors_read = u64::MAX / 512;
                interval.reads = u64::MAX;
            }
        }
        assert_eq!(target(&Ok(faster)).rows.len(), listed);
    }

    /// The section at its widest — every line at its bound, the rows at the
    /// widest cells their charges allow — fits [`DISKS_RESERVE_BYTES`] on
    /// the protocol's encoder, both as the operations that create it and in
    /// the catch-up snapshot a fresh client is really sent.
    #[test]
    fn the_widest_section_fits_its_reserve() {
        let widest_line = Line::new(
            bounded(
                &"\u{20000}".repeat(MAX_SUMMARY_TEXT_BYTES),
                MAX_SUMMARY_TEXT_BYTES,
            ),
            srui_sdk::TextRole::Warning,
        );
        let cells: Vec<Value> = CELL_BYTES
            .iter()
            .map(|limit| Value::String(bounded(&"\u{20000}".repeat(*limit), *limit)))
            .collect();
        let charge = row_charge(&cells);
        assert_eq!(charge, MAX_DISK_ROW_BYTES);
        let rows: Vec<(DeviceKey, Value)> = (0..DISK_ROWS_BUDGET_BYTES / charge)
            .map(|index| {
                (
                    DeviceKey {
                        name: format!("d{index}"),
                        major: u32::MAX,
                        minor: index as u32,
                        diskseq: Some(u64::MAX),
                    },
                    Value::List(cells.clone()),
                )
            })
            .collect();
        let target = Target {
            lines: Lines {
                scope: widest_line.clone(),
                total: widest_line.clone(),
                devices: widest_line,
            },
            rows,
        };
        let (_, model_ops, node_ops) = DiskView::start(target.clone(), 10_000);
        let encoded = srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
            msg: Some(srui_protocol::srui_message::Msg::Transaction(
                srui_protocol::Transaction {
                    base_revision: u64::MAX,
                    new_revision: u64::MAX,
                    priority: u32::MAX,
                    operations: model_ops
                        .iter()
                        .chain(&node_ops)
                        .map(Operation::to_wire)
                        .collect(),
                },
            )),
        });
        assert!(
            encoded <= DISKS_RESERVE_BYTES,
            "the widest disk section encodes to {encoded} bytes, above its {DISKS_RESERVE_BYTES} \
             byte reserve"
        );
        assert!(
            encoded > DISKS_RESERVE_BYTES * 9 / 10,
            "measured against a wide section: {encoded}"
        );

        // The same section in a fresh client's catch-up snapshot, against
        // the shell with an empty one.
        let frame = |session: &Session| {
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
                .unwrap()
                .snapshot
                .unwrap();
            srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                msg: Some(srui_protocol::srui_message::Msg::Transaction(snapshot)),
            })
        };
        let (session, mut view) = shell();
        let empty = frame(&session);
        view.publish(&session, target).unwrap();
        let wide = frame(&session);
        assert!(wide - empty <= DISKS_RESERVE_BYTES, "{wide} - {empty}");
        println!(
            "PX-055 disk section at its widest: encoded={encoded} snapshot growth={} \
             reserve={DISKS_RESERVE_BYTES} rows={}",
            wide - empty,
            view.rows().len()
        );
    }

    /// Every reason a device is or is not in the host total fits its column
    /// whole, so no reason is ever cut.
    #[test]
    fn every_host_total_reason_fits_its_column() {
        use crate::diskio::{counted, counted_text};
        use crate::source::{DiskTopology, TopologyGap};
        let kinds = [
            DiskKind::Disk,
            DiskKind::Partition { parent: "p".into() },
            DiskKind::DeviceMapper { name: None },
            DiskKind::Md,
            DiskKind::Loop,
            DiskKind::Zram,
            DiskKind::RamDisk,
            DiskKind::Stacked,
            DiskKind::HiddenPath { head: None },
            DiskKind::HiddenPath {
                head: Some("h".into()),
            },
            DiskKind::MultipathPath { head: "h".into() },
            DiskKind::MultipathHead,
            DiskKind::NetworkBlock { bus: "rbd".into() },
            DiskKind::NoMedium,
            DiskKind::Virtual,
        ];
        for kind in kinds {
            for iostats in [None, Some(true), Some(false)] {
                let topology: Result<DiskTopology, TopologyGap> = Ok(DiskTopology {
                    kind: kind.clone(),
                    lower: Vec::new(),
                    lower_omitted: 0,
                    diskseq: None,
                    stable_id: None,
                    iostats,
                });
                let text = counted_text(&counted(&topology));
                assert!(text.len() <= CELL_BYTES[2], "{kind:?}: {text}");
            }
        }
    }

    #[test]
    fn the_headings_are_the_catalogued_device_columns() {
        assert_eq!(headings().len(), CELL_BYTES.len());
        assert_eq!(headings()[0], Value::from("Device"));
    }
}
