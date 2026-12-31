//! A host device section (design §§6–8, 12, 22, 29; PX-055, PX-056): a
//! `Column` of three `Text` lines (the scope, the host total and the device
//! count) and a standard, read-only `Table` over its own model, one row per
//! device. The disk activity section ([`crate::disks`]) and the network
//! activity section ([`crate::network`]) are both one of these; each states
//! its own nodes, model, labels, columns and row bounds through
//! [`RowKey::SECTION`], and this module publishes them.
//!
//! The table is the process table's kind of collection: a dense model the
//! generic client renders with its native, virtualized table view. A row is
//! keyed by its device's identity: a device recreated under its name is a
//! new row with a new item ID, and a device that stays keeps its item ID
//! wherever it moves, so a client's selection stays on it. Every refresh
//! that changes something is one transaction of model deletes, inserts and
//! updates and the lines' scalar `SET_PROPERTY`s (the model operations are
//! never coalesced, §12), split only past the store's operation bound, and
//! an unchanged sample publishes nothing.
use crate::summary::{Line, MAX_SUMMARY_TEXT_BYTES};
use crate::{bounded, COLUMN};
use srui_sdk::{
    ColumnSensitivity, ColumnUnit, EnumToken, ItemId, ModelId, NodeId, Operation, PropertyRef,
    SpacingRole, Table, TypeRef, Value,
};
use srui_semantic_tree::ModelItem;
use srui_sessiond::{Session, SessionError};
use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;

/// The three lines of a device section: the scope, the host total and the
/// device count, in published order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lines {
    pub scope: Line,
    pub total: Line,
    pub devices: Line,
}

impl Lines {
    /// The lines in published order.
    pub fn lines(&self) -> [&Line; 3] {
        [&self.scope, &self.total, &self.devices]
    }
}

/// The nodes, model and labels of one device section.
#[derive(Debug, Clone, Copy)]
pub struct Section {
    /// The section's own column.
    pub column: NodeId,
    /// The column's accessible label.
    pub label: &'static str,
    /// The scope, total and device-count lines, in published order.
    pub lines: [NodeId; 3],
    /// The device table.
    pub table: NodeId,
    /// The device table's model.
    pub model: ModelId,
    pub table_label: &'static str,
    pub table_description: &'static str,
    /// The table's headings.
    pub headings: fn() -> Vec<Value>,
    /// The table's `column_sensitivities`, parallel to the headings (PX-094).
    /// The shell's table declares no `column_units`: its operation and
    /// packet rates have no exact token in the closed unit set.
    pub sensitivities: fn() -> Vec<ColumnSensitivity>,
    /// The `column_units` the dashboard window's table declares, parallel
    /// to the headings: each column's exact token where the closed set has
    /// one, and `none` where it has not (an operation or a packet rate),
    /// whose cells are then figure strings ([`window_figure`]).
    pub window_units: fn() -> Vec<ColumnUnit>,
}

/// What one row stands for, and the section it is a row of.
pub trait RowKey: Clone + Eq + Hash + Debug {
    const SECTION: Section;
    /// The device's name, as the table's first cell shows it.
    fn name(&self) -> &str;
}

/// What a section should show: its lines and its rows, in table order.
#[derive(Debug, Clone, PartialEq)]
pub struct Target<K> {
    pub lines: Lines,
    pub rows: Vec<(K, Value)>,
}

/// The columns a device table loses once the dashboard's window is installed
/// (PX-073-G16, window-chrome.md §4): the last two of both tables, `Rate
/// baseline` and `Identity`, which the page's inspector states for the
/// selected device.
pub const INSPECTOR_COLUMNS: usize = 2;

/// What a figure cell of a device table says in the dashboard's window
/// where there is no figure to state.
pub const NOT_REPORTED_CELL: &str = "—";
/// What the dash means: added to each device table's help in the window.
pub const NOT_REPORTED_HELP: &str = " A dash is a figure not stated for the device: one this \
     kernel does not report or track for it, one its queue does not account, or a rate not \
     measured yet. It is never zero; the inspector's Measured row says what a rate was \
     measured over.";

/// The first three columns of both device tables are text (the device, its
/// kind, whether the host total counts it); every column after them, up to
/// the two the inspector states, is a figure.
pub const FIRST_FIGURE_COLUMN: usize = 3;

/// A device the host total adds, as its In host total cell says it
/// (`diskio::counted_text`, `netio`'s), and what the cell of one it does
/// not add starts with, before its reason in parentheses.
pub const ADDED: &str = "Added";
pub const NOT_ADDED: &str = "Not added";
/// What it says instead of [`ADDED`] while the host total is withheld.
pub const NOT_SUMMED: &str = "Not summed (total unavailable)";
/// What the dashboard window's tables say instead (PX-073-G15, second
/// round): the reason is the inspector's subtitle for the selected row.
pub const COUNTED_CELL: &str = "Yes";
pub const NOT_COUNTED_CELL: &str = "No";
const PARTITION_KIND: &str = "partition of ";

/// A window table's heading for the shell's heading `label`: without the
/// `/s` its figures carry themselves (`Read`, not `Read/s`).
pub fn window_heading(label: &str) -> &str {
    label.strip_suffix("/s").unwrap_or(label)
}

/// A window table's In host total cell for the shell's `counted` cell of a
/// device of `kind`: `Yes`, `No`, or `No, part of nvme0n1` for a partition,
/// whose disk is the one counted. Any other state (unknown, not summed)
/// keeps its words.
pub fn window_counted(counted: &str, kind: &str) -> String {
    if counted == ADDED {
        return COUNTED_CELL.to_string();
    }
    if !counted.starts_with(NOT_ADDED) {
        return counted.to_string();
    }
    let disk = kind
        .strip_prefix(PARTITION_KIND)
        .and_then(|rest| rest.split(' ').next())
        .filter(|disk| !disk.is_empty());
    match disk {
        Some(disk) => format!("{NOT_COUNTED_CELL}, part of {disk}"),
        None => NOT_COUNTED_CELL.to_string(),
    }
}

/// A window table's figure cell for the shell's cell `text`: the figure
/// itself, a number followed by nothing, by `%`, by `/s` or by a space and
/// a unit (a packet rate's `packets/s` is `/s`: its heading says packets),
/// and a dash for anything that is not a figure (not reported, not tracked,
/// unaccounted, warming up). A figure never has words around it, so a
/// client can tell a figure column by its cells where the closed unit set
/// has no token for it.
pub fn window_figure(text: &str) -> String {
    if !text.starts_with(|first: char| first.is_ascii_digit()) {
        return NOT_REPORTED_CELL.to_string();
    }
    match text.strip_suffix(" packets/s") {
        Some(number) => format!("{number}/s"),
        None => text.to_string(),
    }
}

/// A device page's summary line in the dashboard's window: how many
/// devices the sample lists, how many of them the host total counts, and
/// what their rates were measured over (`12 devices · 1 counted in the host
/// total · rates over 1.0 s`). `counted` is `None` while the total is
/// withheld: nothing is summed then, and the line says that instead.
/// `elapsed` is each measured device's interval.
pub fn window_summary(
    nouns: [&str; 2],
    listed: usize,
    counted: Option<usize>,
    elapsed: impl Iterator<Item = std::time::Duration>,
) -> String {
    let (mut shortest, mut longest) = (None, None);
    for interval in elapsed {
        shortest = Some(shortest.map_or(interval, |held: std::time::Duration| held.min(interval)));
        longest = Some(longest.map_or(interval, |held: std::time::Duration| held.max(interval)));
    }
    let rates = match (shortest, longest) {
        (Some(shortest), Some(longest)) => {
            let (from, to) = (
                crate::diskio::interval_text(shortest),
                crate::diskio::interval_text(longest),
            );
            if from == to {
                format!("rates over {from}")
            } else {
                format!("rates over {from} to {to}")
            }
        }
        _ => "rates not measured yet".to_string(),
    };
    let counted = match counted {
        Some(counted) => format!("{counted} counted in the host total"),
        None => "host total unavailable".to_string(),
    };
    format!(
        "{listed} {} · {counted} · {rates}",
        if listed == 1 { nouns[0] } else { nouns[1] }
    )
}

/// `target` as the dashboard window's table lists it: without each row's
/// last [`INSPECTOR_COLUMNS`] cells, with `Yes` or `No` for whether the
/// host total counts the device, and with every figure cell a figure or a
/// dash ([`window_figure`]). The table's help says what a dash is. While the
/// host total is `withheld` no device is counted in it.
pub fn without_inspector_columns<K>(mut target: Target<K>, withheld: bool) -> Target<K> {
    for (_, value) in &mut target.rows {
        let Value::List(cells) = value else {
            continue;
        };
        cells.truncate(cells.len().saturating_sub(INSPECTOR_COLUMNS));
        let text = |cell: Option<&Value>| match cell {
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        };
        let kind = text(cells.get(1));
        if let Some(Value::String(counted)) = cells.get_mut(2) {
            *counted = if withheld && counted == ADDED {
                NOT_SUMMED.to_string()
            } else {
                window_counted(counted, &kind)
            };
        }
        for cell in cells.iter_mut().skip(FIRST_FIGURE_COLUMN) {
            if let Value::String(text) = cell {
                *text = window_figure(text);
            }
        }
    }
    target
}

/// The one `BATCH_PROPERTY_SET` that makes `K`'s table the dashboard
/// window's: its headings without the last [`INSPECTOR_COLUMNS`] columns
/// and without `/s`, and, parallel to them, its `column_units` and
/// `column_sensitivities`. The three change together: the store holds them
/// to one length (PX-094).
pub fn window_columns<K: RowKey>() -> Vec<Operation> {
    let section = K::SECTION;
    let kept = |len: usize| len.saturating_sub(INSPECTOR_COLUMNS);
    let mut headings: Vec<Value> = (section.headings)()
        .into_iter()
        .map(|heading| match heading {
            Value::String(label) => Value::from(window_heading(&label)),
            other => other,
        })
        .collect();
    headings.truncate(kept(headings.len()));
    let mut units = (section.window_units)();
    units.truncate(kept(units.len()));
    let mut sensitivities = (section.sensitivities)();
    sensitivities.truncate(kept(sensitivities.len()));
    vec![Operation::batch_property_set(
        section.table,
        [
            (PropertyRef::COLUMNS, Value::List(headings)),
            (
                PropertyRef::COLUMN_UNITS,
                Value::List(units.into_iter().map(Value::from).collect()),
            ),
            (
                PropertyRef::COLUMN_SENSITIVITIES,
                Value::List(
                    sensitivities
                        .into_iter()
                        .map(|sensitivity| Value::EnumToken(EnumToken::from(sensitivity)))
                        .collect(),
                ),
            ),
        ],
    )]
}

/// A `ModelItem`'s framing and item ID, and its list value's framing.
pub const ROW_FRAMING_BYTES: usize = 17 + 7;
/// A cell's value framing.
pub const CELL_FRAMING_BYTES: usize = 7;
/// The cut mark `bounded` appends.
pub const CUT_MARK_BYTES: usize = 3;

/// How many of the rows `charges` describe, in order, a table lists: at most
/// `max_rows`, while their charges add up to at most `budget`. The first row
/// that does not fit ends the listing, so the listed rows are always a
/// prefix in the source's order and a narrower row never jumps ahead of a
/// wider one.
pub fn listed_prefix(charges: &[usize], budget: usize, max_rows: usize) -> usize {
    let mut spent = 0usize;
    let mut listed = 0;
    for charge in charges.iter().take(max_rows) {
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

/// A row's cells, each cut to its column's bound in `cell_bytes`.
pub fn bounded_cells(cells: Vec<Value>, cell_bytes: &[usize]) -> Vec<Value> {
    cells
        .into_iter()
        .zip(cell_bytes)
        .map(|(cell, limit)| match cell {
            Value::String(text) => Value::String(bounded(&text, *limit)),
            other => other,
        })
        .collect()
}

/// What a row of `cells` is charged against its section's row budget: the
/// cells of the `stable` columns as they are and every other cell at its
/// bound in `cell_bytes` with the cut mark, each with its framing. Never
/// less than the row encodes to, and the same whatever a rate says.
pub fn row_charge(cells: &[Value], cell_bytes: &[usize], stable: &[usize]) -> usize {
    ROW_FRAMING_BYTES
        + cells
            .iter()
            .enumerate()
            .map(|(column, cell)| {
                let text = match cell {
                    Value::String(text) if stable.contains(&column) => text.len(),
                    _ => cell_bytes.get(column).copied().unwrap_or(0) + CUT_MARK_BYTES,
                };
                CELL_FRAMING_BYTES + text
            })
            .sum::<usize>()
}

/// The most one row of `cell_bytes` can encode to inside a model operation:
/// every cell at its bound with the cut mark.
pub const fn max_row_bytes(cell_bytes: &[usize]) -> usize {
    let mut bytes = ROW_FRAMING_BYTES;
    let mut column = 0;
    while column < cell_bytes.len() {
        bytes += CELL_FRAMING_BYTES + cell_bytes[column] + CUT_MARK_BYTES;
        column += 1;
    }
    bytes
}

/// One published row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PublishedRow<K> {
    key: K,
    item_id: ItemId,
    value: Value,
}

impl<K> PublishedRow<K> {
    fn item(&self) -> ModelItem {
        ModelItem::with_value(self.item_id, self.value.clone())
    }
}

/// One planned change, as it is applied to the view once its transaction
/// commits.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Change<K> {
    Delete(Vec<ItemId>),
    Insert(usize, Vec<PublishedRow<K>>),
    Update(Vec<PublishedRow<K>>),
    Line(usize, Line),
}

impl<K: RowKey> Change<K> {
    fn operations(&self) -> Vec<Operation> {
        let model = K::SECTION.model;
        match self {
            Self::Delete(ids) => vec![Operation::model_delete_items(model, ids.iter().copied())],
            Self::Insert(index, rows) => vec![Operation::model_insert(
                model,
                *index as u64,
                rows.iter().map(PublishedRow::item),
            )],
            Self::Update(rows) => vec![Operation::model_update(
                model,
                None,
                rows.iter().map(PublishedRow::item),
            )],
            Self::Line(index, line) => line_properties(line)
                .into_iter()
                .map(|(property, value)| {
                    Operation::set_property(K::SECTION.lines[*index], property, value)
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

/// A section as the client holds it, and the allocator of its rows' item
/// IDs.
#[derive(Debug, Clone)]
pub struct SectionView<K> {
    rows: Vec<PublishedRow<K>>,
    lines: Lines,
    next_item: u64,
}

impl<K: RowKey> SectionView<K> {
    /// The view of `target` and the operations that create the section and
    /// its model with `target`'s rows, in inserts of at most `batch` items:
    /// first the model's (with the shell's other models), then the nodes'.
    pub fn start(target: Target<K>, batch: usize) -> (Self, Vec<Operation>, Vec<Operation>) {
        let section = K::SECTION;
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
        let mut model = vec![Operation::create_model(section.model, TypeRef::TABLE, 0)];
        for (index, chunk) in view.rows.chunks(batch.max(1)).enumerate() {
            model.push(Operation::model_insert(
                section.model,
                (index * batch.max(1)) as u64,
                chunk.iter().map(PublishedRow::item),
            ));
        }
        let label = |text: &str| (PropertyRef::LABEL, Value::from(text));
        let mut nodes = vec![Operation::create_node(
            section.column,
            TypeRef::COLUMN,
            Some(COLUMN),
            None,
            vec![
                label(section.label),
                (
                    PropertyRef::SPACING_ROLE,
                    Value::from(EnumToken::from(SpacingRole::Tight)),
                ),
            ],
        )];
        for (node, line) in section.lines.into_iter().zip(view.lines.lines()) {
            nodes.push(Operation::create_node(
                node,
                TypeRef::TEXT,
                Some(section.column),
                None,
                line_properties(line).to_vec(),
            ));
        }
        nodes.push(
            Table::builder(section.table)
                .parent(section.column)
                .model_ref(section.model)
                .columns((section.headings)())
                .column_sensitivities((section.sensitivities)())
                .label(section.table_label)
                .accessible_description(section.table_description)
                .property(PropertyRef::READ_ONLY, true)
                .into_operation(),
        );
        (view, model, nodes)
    }

    /// A published row for `key`, under a new item ID.
    fn row(&mut self, key: K, value: Value) -> PublishedRow<K> {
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

    /// The key of the published row `item` (PX-073-G03: a device selected
    /// in the table), or `None` when this table holds no such row.
    pub fn key_of(&self, item: ItemId) -> Option<&K> {
        self.rows
            .iter()
            .find(|row| row.item_id == item)
            .map(|row| &row.key)
    }

    /// The item ID of the published row whose key `is` accepts.
    pub(crate) fn find(&self, is: impl Fn(&K) -> bool) -> Option<ItemId> {
        self.rows
            .iter()
            .find(|row| is(&row.key))
            .map(|row| row.item_id)
    }

    /// The published rows' device names and item IDs, in table order.
    pub fn rows(&self) -> Vec<(String, ItemId)> {
        self.rows
            .iter()
            .map(|row| (row.key.name().to_string(), row.item_id))
            .collect()
    }

    /// The changes that turn what the client holds into `target`: deletes
    /// of the rows that left or must move, inserts of the new and moved ones
    /// at their places (a moved row keeps its item ID), updates of the rows
    /// that stayed and changed, and the lines that changed. Applied in this
    /// order, every prefix leaves the model valid.
    pub(crate) fn plan(&mut self, target: Target<K>, batch: usize) -> Vec<Change<K>> {
        let batch = batch.max(1);
        let wanted: HashMap<&K, usize> = target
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
        let mut reused: HashMap<K, ItemId> = HashMap::new();
        let mut deleted = Vec::new();
        for (at, row) in self.rows.iter().enumerate() {
            if !kept_set.contains(&at) {
                if wanted.contains_key(&row.key) {
                    reused.insert(row.key.clone(), row.item_id);
                }
                deleted.push(row.item_id);
            }
        }
        let old: HashMap<K, PublishedRow<K>> = kept
            .iter()
            .map(|at| (self.rows[*at].key.clone(), self.rows[*at].clone()))
            .collect();
        let mut changes = Vec::new();
        for ids in deleted.chunks(batch) {
            changes.push(Change::Delete(ids.to_vec()));
        }
        let mut run: Option<(usize, Vec<PublishedRow<K>>)> = None;
        let mut updated = Vec::new();
        for (place, (key, value)) in target.rows.into_iter().enumerate() {
            if let Some(row) = old.get(&key) {
                if let Some((index, rows)) = run.take() {
                    changes.push(Change::Insert(index, rows));
                }
                // A key equal to the published one may still show another
                // name (a renamed interface keeps its identity): the row
                // takes the new key with its new value.
                if row.value != value {
                    updated.push(PublishedRow {
                        key,
                        item_id: row.item_id,
                        value,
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
    fn record(&mut self, change: Change<K>) {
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
    pub fn publish(&mut self, session: &Session, target: Target<K>) -> Result<usize, SessionError> {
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
    pub(crate) fn publish_within(
        &mut self,
        session: &Session,
        target: Target<K>,
        batch: usize,
        max_ops: usize,
    ) -> Result<usize, SessionError> {
        let changes = self.plan(target, batch);
        let mut transactions = 0;
        let mut pending: Vec<Change<K>> = Vec::new();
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

    fn commit(&mut self, session: &Session, changes: Vec<Change<K>>) -> Result<(), SessionError> {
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
pub(crate) fn longest_increasing(values: &[usize]) -> Vec<usize> {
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

    #[test]
    fn a_window_figure_is_a_figure_or_a_dash_and_never_has_words_around_it() {
        for (cell, shown) in [
            ("440.0 KiB/s", "440.0 KiB/s"),
            ("0 B/s", "0 B/s"),
            ("12.0/s", "12.0/s"),
            ("18.4%", "18.4%"),
            ("2", "2"),
            ("171.6 MiB", "171.6 MiB"),
            ("1.5 packets/s", "1.5/s"),
            (crate::diskio::NOT_REPORTED, "\u{2014}"),
            (crate::diskio::NOT_TRACKED_FOR_PARTITIONS, "\u{2014}"),
            (crate::diskio::WARMING_UP, "\u{2014}"),
            (crate::diskio::UNACCOUNTED, "\u{2014}"),
            ("", "\u{2014}"),
        ] {
            assert_eq!(window_figure(cell), shown, "{cell}");
        }
    }

    #[test]
    fn a_window_table_says_yes_or_no_and_names_a_partitions_disk() {
        use crate::diskio::{counted_text, Counted};
        let not_added = counted_text(&Counted::NotAdded("partition: counted on its disk"));
        assert_eq!(window_counted(&counted_text(&Counted::Yes), "disk"), "Yes");
        assert_eq!(
            window_counted(&not_added, "partition of nvme0n1"),
            "No, part of nvme0n1"
        );
        assert_eq!(
            window_counted(&not_added, "partition of sda on dm-0"),
            "No, part of sda"
        );
        assert_eq!(window_counted(&not_added, "loop"), "No");
        // A state that is neither keeps its words.
        for kept in ["Unknown", "Not summed (ens5 may count it)"] {
            assert_eq!(window_counted(kept, "disk"), kept);
        }
        for (label, heading) in [
            ("Read/s", "Read"),
            ("Packets in/s", "Packets in"),
            ("Busy", "Busy"),
            ("Read total", "Read total"),
        ] {
            assert_eq!(window_heading(label), heading);
        }
    }
}
