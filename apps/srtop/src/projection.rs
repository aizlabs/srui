//! Server-side row projection and session-local item allocation
//! (§§6.2, 8; PX-002 rows, PX-003 process-instance keys, PX-004 refresh,
//! PX-005 and PX-006 metric cells, PX-042 catalogued columns, PX-068 chosen
//! columns, PX-018 lineage and tree places, PX-019 thread rows, PX-020 the tag
//! cell).
use crate::catalogue::{ColumnLayout, ProcessField, PROCESS_LIST};
use crate::sort::SortValues;
use crate::source::{
    BootId, DisplayName, HostId, Lineage, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
    ProcessSnapshot, TaskKind,
};
use crate::tree::TreePlace;
use srui_sdk::{ItemId, PropertyRef, Value};
use srui_semantic_tree::ModelItem;
use std::collections::{HashMap, HashSet};
use std::io;

/// One projected row: the process instance it was projected from, the opaque
/// item ID that instance owns, the exact value published to the model, and the
/// typed order values the published collection sorts by (PX-009).
///
/// The key travels with the row because a refresh publishes rows the current
/// scan did not confirm (PX-004): the allocator must be able to tell an identity
/// that is still on screen from one that is not. The order values travel with it
/// for the same reason: a retained row takes part in every sort under the values
/// it was published with, rather than sinking to the end as though its values
/// were missing.
///
/// `cells` holds every catalogued column's cell, in [`PROCESS_LIST`] order,
/// whichever columns are shown; `value` is those cells projected onto the
/// published [`ColumnLayout`] (PX-068). A layout change re-projects `value`
/// from `cells` without resampling, so a retained row is re-laid out under the
/// cells it was published with, and identity and order values never depend on
/// which columns are visible.
///
/// After the chosen columns `value` always holds the tag cell (PX-020):
/// [`crate::tags::TAGGED_CELL`] while `tagged`, and empty otherwise. It is not
/// a catalogued column: no sort, filter or chooser reads it, and only the
/// view's tag set decides it, never anything a scan read.
///
/// In the dashboard's window `value` also holds the recording mark right
/// before the name ([`mark_position`]; PX-073-G20): [`crate::recorded::MARK_CELL`]
/// while `recorded` is `Some(true)`, and empty while it is `Some(false)`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub(crate) key: ProcessKey,
    pub(crate) item_id: ItemId,
    pub(crate) cells: Vec<Value>,
    pub(crate) value: Value,
    pub(crate) sort: SortValues,
    pub(crate) display_name: DisplayName,
    /// The owner UID the scan read (PX-012): server-side filter input only,
    /// never published as identity.
    pub(crate) owner: Observed<u32>,
    /// The parent PID and start time the scan read (PX-018): server-side input
    /// to the process tree only, never published as identity.
    pub(crate) lineage: Lineage,
    /// What kind of task the row is (PX-019): server-side input to the thread
    /// controls only. A thread row's key names its thread.
    pub(crate) kind: Observed<TaskKind>,
    /// The row's place in the published process tree (PX-018), or `None` for
    /// a table row. A tree row's `value` ends with its parent cell, and its
    /// model item carries the standard `tree_depth` and `descendant_count`.
    pub(crate) tree: Option<TreePlace>,
    /// Whether the published value's tag cell says tagged (PX-020). Set only
    /// on the rows a publication chooses, from the view's tag set; a
    /// projected row starts untagged.
    pub(crate) tagged: bool,
    /// Whether the process is being recorded, where the published value has
    /// the recording mark (PX-073-G20); `None` where it has none. Set, like
    /// `tagged`, only on the rows a publication chooses.
    pub(crate) recorded: Option<bool>,
}

impl Row {
    pub(crate) fn to_model_item(&self) -> ModelItem {
        let mut item = ModelItem::with_value(self.item_id, self.value.clone());
        if let Some(place) = &self.tree {
            item.set_property(PropertyRef::TREE_DEPTH, Value::UnsignedInt(place.depth));
            item.set_property(
                PropertyRef::DESCENDANT_COUNT,
                Value::UnsignedInt(place.descendants),
            );
        }
        item
    }

    /// Brings every scan-derived field of this row up to `latest`, the same
    /// instance (same item ID) as the latest sample projected it: its cells,
    /// order values, display name and owner (PX-011, PX-013 review round).
    /// Search, sorting and the inspector read these from the published rows,
    /// so every path that records a later sample goes through this one place.
    /// The published `value` is not touched: it changes only when a commit
    /// carrying it does. Identity (`key`, `item_id`) never changes.
    pub(crate) fn adopt_sample(&mut self, latest: &Row) {
        debug_assert_eq!(self.item_id, latest.item_id);
        if self.sort != latest.sort {
            self.sort = latest.sort.clone();
        }
        if self.cells != latest.cells {
            self.cells = latest.cells.clone();
        }
        if self.display_name != latest.display_name {
            self.display_name = latest.display_name.clone();
        }
        if self.owner != latest.owner {
            self.owner = latest.owner.clone();
        }
    }

    /// This row with its published value projected onto `layout`: its tag
    /// cell after the chosen columns (PX-020), and a tree row's parent cell
    /// last (PX-018).
    pub(crate) fn laid_out(&self, layout: &ColumnLayout) -> Self {
        let value = lay_out(&self.cells, layout, self.tagged, self.recorded);
        let value = match (&self.tree, value) {
            (Some(place), Value::List(mut cells)) => {
                cells.push(place.parent_cell());
                Value::List(cells)
            }
            (_, value) => value,
        };
        Self {
            value,
            ..self.clone()
        }
    }

    /// This row as a table row: no tree place, and no parent cell (PX-018).
    pub(crate) fn flat(&self, layout: &ColumnLayout) -> Self {
        Self {
            value: lay_out(&self.cells, layout, self.tagged, self.recorded),
            tree: None,
            ..self.clone()
        }
    }

    /// Marks this row tagged or untagged (PX-020), rewriting only its tag
    /// cell, which sits right after the `layout` columns of its value and the
    /// recording mark among them.
    pub(crate) fn set_tagged(&mut self, tagged: bool, layout: &ColumnLayout) {
        if self.tagged == tagged {
            return;
        }
        self.tagged = tagged;
        if let Value::List(cells) = &mut self.value {
            let marks = usize::from(self.recorded.is_some());
            if let Some(cell) = cells.get_mut(layout.fields().len() + marks) {
                *cell = tag_cell(tagged);
            }
        }
    }

    /// Gives this row its recording mark, or the empty place of one
    /// (PX-073-G20), rewriting only that cell.
    pub(crate) fn set_recorded(&mut self, recorded: bool, layout: &ColumnLayout) {
        let held = self.recorded.replace(recorded);
        if held == Some(recorded) {
            return;
        }
        if let Value::List(cells) = &mut self.value {
            let at = mark_position(layout);
            match cells.get_mut(at) {
                Some(cell) if held.is_some() => *cell = mark_cell(recorded),
                _ => cells.insert(at.min(cells.len()), mark_cell(recorded)),
            }
        }
    }
}

/// Where the recording mark stands among the published cells of `layout`:
/// right before the name, or after the chosen columns where the name is
/// hidden (PX-073-G20).
pub(crate) fn mark_position(layout: &ColumnLayout) -> usize {
    layout
        .position(ProcessField::Name)
        .unwrap_or(layout.fields().len())
}

/// The recording mark of a row whose process is being recorded or not.
fn mark_cell(recorded: bool) -> Value {
    Value::String(
        if recorded {
            crate::recorded::MARK_CELL
        } else {
            ""
        }
        .into(),
    )
}

/// The tag cell of a row that is `tagged` or not (PX-020).
pub(crate) fn tag_cell(tagged: bool) -> Value {
    Value::String(if tagged { crate::tags::TAGGED_CELL } else { "" }.into())
}

/// The published value of a row whose catalogued cells are `cells`: one cell
/// per visible column, in the layout's order (PX-068), with the recording
/// mark before the name where there is one (PX-073-G20), then the tag cell
/// (PX-020).
pub(crate) fn lay_out(
    cells: &[Value],
    layout: &ColumnLayout,
    tagged: bool,
    recorded: Option<bool>,
) -> Value {
    let mut laid: Vec<Value> = layout
        .fields()
        .iter()
        .map(|field| cells[field.index()].clone())
        .chain(std::iter::once(tag_cell(tagged)))
        .collect();
    if let Some(recorded) = recorded {
        laid.insert(mark_position(layout), mark_cell(recorded));
    }
    Value::List(laid)
}

/// The global identity of the scanned source — host, boot and PID namespace —
/// as this session has observed it (PX-004 review follow-up).
///
/// Those three components are facts about the source, not about a record: one
/// hostname per UTS namespace, one boot ID per running kernel, one namespace per
/// procfs mount (PX-003). A scan reads each of them once and stamps every record
/// it publishes with the answer, so a single unreadable `sys/kernel/hostname`
/// turns every [`ProcessKey`] of an otherwise unchanged host into a new key —
/// and, because a scan that lost an identity file skipped no PID, retention has
/// nothing to keep. Every row would be deleted and reinserted under a fresh item
/// ID, losing native row identity and selection, and again when the file came
/// back.
///
/// So the last value each component was *observed* to hold is remembered, and a
/// scan that could not read one is keyed with it. This is deliberately not a
/// claim that the component was observed on this scan: nothing remembered here
/// reaches the wire. A key is server-side row identity only — the published row
/// carries a PID and a name — and the status line still reports the degradation
/// from the scan's own issues, so a client sees "host identity incomplete" on
/// exactly the tick that saw it.
///
/// A component that comes back *different* is not a degradation and is never
/// papered over: a different host, boot or namespace is a different source, its
/// records are different process instances, and they legitimately take new
/// identities. The newly observed value is adopted, so a later degraded scan
/// anchors to the source that is actually there.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SessionIdentity {
    host: Option<HostId>,
    boot: Option<BootId>,
    pid_namespace: Option<PidNamespaceId>,
}

impl SessionIdentity {
    /// Anchors one record's key to this session's identity, adopting whatever
    /// the scan did observe.
    fn anchor(&mut self, mut key: ProcessKey) -> ProcessKey {
        anchor_component(&mut self.host, &mut key.host);
        anchor_component(&mut self.boot, &mut key.boot);
        anchor_component(&mut self.pid_namespace, &mut key.pid_namespace);
        key
    }
}

/// Remembers an observed component, or restores one this scan could not read.
///
/// Both ways of not reading it are the same thing here: a component that became
/// unavailable and one that became permission-denied are each a scan that lost
/// sight of a fact that did not change, not a source that became a different
/// one. A component never observed at all stays missing — there is nothing to
/// restore, and inventing one would be a claim, not a memory.
fn anchor_component<T: Clone>(remembered: &mut Option<T>, observed: &mut Observed<T>) {
    match observed {
        Observed::Known(value) => *remembered = Some(value.clone()),
        Observed::Missing(_) => {
            if let Some(known) = remembered.clone() {
                *observed = Observed::Known(known);
            }
        }
    }
}

/// Resolves a full [`ProcessKey`] to an opaque item ID. Allocation is
/// independent of PID alone, display name and row position: a reused PID with a
/// different creation token is a different key and receives a different ID.
///
/// An item ID is never reused within this allocator's semantic session:
/// [`Self::retain`] may forget a key that is no longer published, but the
/// counter only ever moves forward, so a forgotten key that somehow returns is
/// given a new ID rather than an old row's.
///
/// The keys it allocates against are anchored to the session's own
/// [`SessionIdentity`] first, so a scan that temporarily lost an identity file
/// re-keys nothing and churns no row.
#[derive(Default)]
pub(crate) struct SessionItemIds {
    assigned: HashMap<ProcessKey, ItemId>,
    identity: SessionIdentity,
    last_id: u64,
}

impl SessionItemIds {
    /// Forgets every identity that is not in `published`.
    ///
    /// A poll loop samples forever, so remembering every process that ever ran
    /// would grow without bound on a host with ordinary churn. Only identities
    /// that are still on screen — including rows a degraded scan failed to
    /// confirm — need an assignment, because only those can be updated in place.
    pub(crate) fn retain(&mut self, published: &[Row]) {
        if self.assigned.len() == published.len() {
            return;
        }
        let live: HashSet<&ProcessKey> = published.iter().map(|row| &row.key).collect();
        self.assigned.retain(|key, _| live.contains(key));
    }

    /// `key` anchored to the identity the last accepted projection adopted
    /// (PX-093): a host, boot or PID namespace the scan could not read takes
    /// the value last observed, exactly as [`Self::project`] keys its rows;
    /// a component that was read, the same or different, is kept as read,
    /// and one never observed stays missing. Borrowed when nothing changes,
    /// so an ordinary scan allocates nothing.
    pub(crate) fn anchored<'k>(&self, key: &'k ProcessKey) -> std::borrow::Cow<'k, ProcessKey> {
        let restores = |component: bool, remembered: bool| !component && remembered;
        if restores(
            matches!(key.host, Observed::Known(_)),
            self.identity.host.is_some(),
        ) || restores(
            matches!(key.boot, Observed::Known(_)),
            self.identity.boot.is_some(),
        ) || restores(
            matches!(key.pid_namespace, Observed::Known(_)),
            self.identity.pid_namespace.is_some(),
        ) {
            std::borrow::Cow::Owned(self.identity.clone().anchor(key.clone()))
        } else {
            std::borrow::Cow::Borrowed(key)
        }
    }

    /// Number of identities currently holding an assignment.
    #[cfg(test)]
    pub(crate) fn tracked(&self) -> usize {
        self.assigned.len()
    }

    /// The rows of `snapshot` in `layout`: one per process record, in the
    /// source's order, each followed by the rows of its threads, if the scan
    /// read any (PX-019).
    ///
    /// A snapshot is refused whole, before anything is allocated, when two of
    /// its records share an identity, when a process record names a thread or
    /// a thread record names none, or when a thread record's process is not
    /// among the snapshot's own process records: a thread is shown only with
    /// the process instance it belongs to, matched by that instance's whole
    /// key, never by PID.
    pub(crate) fn project(
        &mut self,
        snapshot: &ProcessSnapshot,
        layout: &ColumnLayout,
    ) -> io::Result<Vec<Row>> {
        let invalid =
            |what: &str| Err(io::Error::new(io::ErrorKind::InvalidData, what.to_string()));
        // The keys are anchored before anything is looked up, on a copy of the
        // session identity, so a snapshot this projection rejects leaves the
        // remembered identity exactly as it was.
        let mut identity = self.identity.clone();
        let threads = snapshot.threads.records();
        let mut ordered: Vec<(&ProcessRecord, ProcessKey)> =
            Vec::with_capacity(snapshot.records.len() + threads.len());
        let mut by_process: HashMap<ProcessKey, Vec<(&ProcessRecord, ProcessKey)>> = HashMap::new();
        for record in threads {
            let key = identity.anchor(record.key.clone());
            if key.thread.is_none() || record.kind != Observed::Known(TaskKind::Thread) {
                return invalid("a thread record that names no thread");
            }
            by_process
                .entry(key.process_key())
                .or_default()
                .push((record, key));
        }
        for record in &snapshot.records {
            let key = identity.anchor(record.key.clone());
            if key.thread.is_some() || record.kind == Observed::Known(TaskKind::Thread) {
                return invalid("a process record that names a thread");
            }
            let own = by_process.remove(&key);
            ordered.push((record, key));
            ordered.extend(own.into_iter().flatten());
        }
        if !by_process.is_empty() {
            return invalid("a thread of a process this scan did not list");
        }
        let mut seen = HashSet::with_capacity(ordered.len());
        if ordered.iter().any(|(_, key)| !seen.insert(key)) {
            return invalid("duplicate process instance identity");
        }
        // Accepted: what this scan observed of the source's global identity is
        // what later scans anchor to.
        self.identity = identity;
        ordered
            .into_iter()
            .map(|(record, key)| {
                let item_id = match self.assigned.get(&key) {
                    Some(id) => *id,
                    None => {
                        self.last_id = self
                            .last_id
                            .checked_add(1)
                            .ok_or_else(|| io::Error::other("session item IDs exhausted"))?;
                        let id = ItemId::new(self.last_id);
                        self.assigned.insert(key.clone(), id);
                        id
                    }
                };
                // One cell per catalogued column (PX-042), published in the
                // order of the visible columns the table's headings were built
                // from (PX-068), and the same record's typed order values, so
                // sorting never has to parse a formatted cell back into the
                // number it came from (PX-009), visible or not.
                let cells: Vec<Value> = PROCESS_LIST
                    .iter()
                    .map(|field| field.cell(&key, record))
                    .collect();
                let sort = SortValues::of_record(&key, record);
                Ok(Row {
                    key,
                    item_id,
                    value: lay_out(&cells, layout, false, None),
                    cells,
                    sort,
                    display_name: record.display_name.clone(),
                    owner: record.owner.clone(),
                    lineage: record.lineage.clone(),
                    kind: record.kind.clone(),
                    tree: None,
                    tagged: false,
                    recorded: None,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{CreationToken, FakeProcessSource, MissingReason, ProcessSource, SourceId};

    /// One way a scan can answer for a global identity component.
    type KeyChange = fn(&mut ProcessKey);

    /// Replaces each record's global identity components with `change`.
    fn globally(snapshot: &mut ProcessSnapshot, change: impl Fn(&mut ProcessKey)) {
        for record in &mut snapshot.records {
            change(&mut record.key);
        }
    }

    #[test]
    fn a_global_identity_the_scan_could_not_read_keeps_the_keys_it_had() {
        let base = FakeProcessSource.snapshot();
        let lose: [KeyChange; 6] = [
            |key| key.host = Observed::Missing(MissingReason::Unavailable),
            |key| key.boot = Observed::Missing(MissingReason::Unavailable),
            |key| key.pid_namespace = Observed::Missing(MissingReason::Unavailable),
            // Denied is the same kind of event: a scan that lost sight of a fact
            // that did not change, not a different source.
            |key| key.host = Observed::Missing(MissingReason::Denied),
            |key| key.boot = Observed::Missing(MissingReason::Denied),
            |key| key.pid_namespace = Observed::Missing(MissingReason::Denied),
        ];
        for lost in lose {
            let mut ids = SessionItemIds::default();
            let original = ids.project(&base, &ColumnLayout::default()).unwrap();
            let mut degraded = base.clone();
            globally(&mut degraded, lost);
            let rows = ids.project(&degraded, &ColumnLayout::default()).unwrap();
            assert_eq!(
                rows.iter().map(|row| row.item_id).collect::<Vec<_>>(),
                original.iter().map(|row| row.item_id).collect::<Vec<_>>(),
                "an unreadable identity file re-keys nothing"
            );
            assert_eq!(ids.tracked(), original.len(), "and allocates nothing");
            // Recovery is not a change either.
            let recovered = ids.project(&base, &ColumnLayout::default()).unwrap();
            assert_eq!(recovered, original);
        }
    }

    /// PX-093 (Codex review of PR #147; verification round 2, V2-F2): the
    /// alerts key each record as the projection keyed its row, for each of
    /// the host, boot and PID namespace: an unread component restored, a
    /// read one kept even when it differs, one never observed left missing,
    /// and an ordinary key borrowed.
    #[test]
    fn anchored_keys_match_the_projected_rows() {
        use crate::source::{BootId, HostId, PidNamespaceId};
        let components: [(&str, KeyChange, KeyChange); 3] = [
            (
                "host",
                |key| key.host = Observed::Missing(MissingReason::Unavailable),
                |key| key.host = Observed::Known(HostId("other".into())),
            ),
            (
                "boot",
                |key| key.boot = Observed::Missing(MissingReason::Denied),
                |key| key.boot = Observed::Known(BootId("other".into())),
            ),
            (
                "PID namespace",
                |key| key.pid_namespace = Observed::Missing(MissingReason::Unavailable),
                |key| key.pid_namespace = Observed::Known(PidNamespaceId(4_026_531_999)),
            ),
        ];
        for (name, unread, changed) in components {
            let base = FakeProcessSource.snapshot();
            let mut ids = SessionItemIds::default();
            // Nothing observed yet: nothing is restored.
            let mut lost = base.clone();
            globally(&mut lost, unread);
            let key = &lost.records[0].key;
            assert!(
                matches!(ids.anchored(key), std::borrow::Cow::Borrowed(_)),
                "{name}"
            );
            let original = ids.project(&base, &ColumnLayout::default()).unwrap();
            let key = &base.records[0].key;
            assert!(
                matches!(ids.anchored(key), std::borrow::Cow::Borrowed(_)),
                "{name}"
            );
            // Unread after it was observed: the projected row's key, which
            // is the original row's.
            let rows = ids.project(&lost, &ColumnLayout::default()).unwrap();
            for ((record, row), was) in lost.records.iter().zip(&rows).zip(&original) {
                assert_ne!(&record.key, &row.key, "{name} was unread");
                assert_eq!(ids.anchored(&record.key).as_ref(), &row.key, "{name}");
                assert_eq!(row.key, was.key, "{name}");
            }
            // Read as a different value: kept as read.
            let mut moved = base.clone();
            globally(&mut moved, changed);
            let key = &moved.records[0].key;
            assert_eq!(ids.anchored(key).as_ref(), key, "{name}");
            assert_ne!(key, &original[0].key, "{name}");
        }
    }

    #[test]
    fn a_global_identity_that_answers_differently_is_a_different_source() {
        use crate::source::{BootId, HostId, PidNamespaceId};
        let base = FakeProcessSource.snapshot();
        let changes: [(KeyChange, KeyChange); 3] = [
            (
                |key| key.host = Observed::Missing(MissingReason::Unavailable),
                |key| key.host = Observed::Known(HostId("another-host".into())),
            ),
            (
                |key| key.boot = Observed::Missing(MissingReason::Unavailable),
                |key| key.boot = Observed::Known(BootId("fake-boot-0002".into())),
            ),
            (
                |key| key.pid_namespace = Observed::Missing(MissingReason::Unavailable),
                |key| key.pid_namespace = Observed::Known(PidNamespaceId(4_026_531_999)),
            ),
        ];
        for (lost, changed) in changes {
            let mut ids = SessionItemIds::default();
            let original = ids.project(&base, &ColumnLayout::default()).unwrap();
            let mut degraded = base.clone();
            globally(&mut degraded, lost);
            ids.project(&degraded, &ColumnLayout::default()).unwrap();
            // The remembered value exists and is not reused: a value that was
            // read, and disagrees, is another source's.
            let mut moved = base.clone();
            globally(&mut moved, changed);
            let rows = ids.project(&moved, &ColumnLayout::default()).unwrap();
            assert!(
                rows.iter()
                    .all(|row| original.iter().all(|old| old.item_id != row.item_id)),
                "a different identity value never inherits a row"
            );
            // What was observed last is what a later degraded scan anchors to.
            let mut lost_again = moved.clone();
            globally(&mut lost_again, lost);
            let again = ids.project(&lost_again, &ColumnLayout::default()).unwrap();
            assert_eq!(
                again.iter().map(|row| row.item_id).collect::<Vec<_>>(),
                rows.iter().map(|row| row.item_id).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn a_global_identity_never_observed_is_not_invented() {
        let mut first = FakeProcessSource.snapshot();
        globally(&mut first, |key| {
            key.host = Observed::Missing(MissingReason::Denied)
        });
        let mut ids = SessionItemIds::default();
        let rows = ids.project(&first, &ColumnLayout::default()).unwrap();
        assert!(
            rows.iter()
                .all(|row| row.key.host == Observed::Missing(MissingReason::Denied)),
            "there is nothing to remember, and a memory is never invented"
        );
    }

    #[test]
    fn identity_survives_reorder_and_rename_and_never_aliases_across_sources() {
        let mut snapshot = FakeProcessSource.snapshot();
        let mut ids = SessionItemIds::default();
        let original = ids.project(&snapshot, &ColumnLayout::default()).unwrap();
        snapshot.records.reverse();
        snapshot.records[2].display_name = "renamed".into();
        let reordered = ids.project(&snapshot, &ColumnLayout::default()).unwrap();
        assert_eq!(reordered[2].item_id, original[0].item_id);
        assert_eq!(reordered[0].item_id, original[2].item_id);
        snapshot.source = SourceId("another-source".into());
        for record in &mut snapshot.records {
            record.key.source = SourceId("another-source".into());
        }
        let other_source = ids.project(&snapshot, &ColumnLayout::default()).unwrap();
        assert!(other_source
            .iter()
            .all(|row| original.iter().all(|old| old.item_id != row.item_id)));
    }

    #[test]
    fn same_pid_with_a_different_creation_token_gets_a_new_item_id() {
        let mut snapshot = FakeProcessSource.snapshot();
        let mut ids = SessionItemIds::default();
        let original = ids.project(&snapshot, &ColumnLayout::default()).unwrap();
        // Same PID, same name, same host/boot/namespace: only the creation token
        // differs, which is exactly a reused PID after the first instance exited.
        snapshot.records[0].key.creation = CreationToken::Opaque("worker-a-restarted".into());
        let reused = ids.project(&snapshot, &ColumnLayout::default()).unwrap();
        assert_ne!(reused[0].item_id, original[0].item_id);
        assert_eq!(reused[0].value, original[0].value);
        assert_eq!(reused[1].item_id, original[1].item_id);
        // The retired ID is never handed back out.
        assert!(reused.iter().all(|row| row.item_id != original[0].item_id));
    }

    #[test]
    fn boot_host_namespace_and_pid_are_all_discriminators() {
        use crate::source::{BootId, HostId, PidNamespaceId};
        let base = FakeProcessSource.snapshot();
        let mut ids = SessionItemIds::default();
        let original = ids.project(&base, &ColumnLayout::default()).unwrap();
        let mut previous = original[0].item_id;
        let mutate: [fn(&mut ProcessKey); 4] = [
            |key| key.boot = Observed::Known(BootId("fake-boot-0002".into())),
            |key| key.host = Observed::Known(HostId("other-host".into())),
            |key| key.pid_namespace = Observed::Known(PidNamespaceId(4_026_531_999)),
            |key| key.pid = Observed::Known(9999),
        ];
        for change in mutate {
            let mut snapshot = base.clone();
            change(&mut snapshot.records[0].key);
            let rows = ids.project(&snapshot, &ColumnLayout::default()).unwrap();
            assert_ne!(rows[0].item_id, original[0].item_id);
            assert_ne!(rows[0].item_id, previous);
            previous = rows[0].item_id;
        }
    }

    #[test]
    fn duplicate_identity_is_rejected_before_allocating() {
        let mut snapshot = FakeProcessSource.snapshot();
        snapshot.records[1].key = snapshot.records[0].key.clone();
        let mut ids = SessionItemIds::default();
        assert_eq!(
            ids.project(&snapshot, &ColumnLayout::default())
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        assert!(ids.assigned.is_empty());
        assert_eq!(ids.last_id, 0);
    }

    #[test]
    fn missing_and_denied_are_not_zero_but_known_zero_is_preserved() {
        let mut snapshot = FakeProcessSource.snapshot();
        snapshot.records[0].key.pid = Observed::Known(0);
        snapshot.records[1].key.pid = Observed::Missing(MissingReason::Denied);
        let rows = SessionItemIds::default()
            .project(&snapshot, &ColumnLayout::default())
            .unwrap();
        // Every cell of a row states its own availability: this fixture's first
        // record carries a known zero PID beside a readable metric, its second a
        // denied PID beside a known-zero metric, and its third an unavailable PID
        // beside a denied metric. No pair of them is the same state, and no
        // unread value is published as a quantity.
        for (row, expected) in rows.iter().zip([
            (Value::UnsignedInt(0), "1.1 MiB", "250.0%"),
            (Value::String("Denied".into()), "0 B", "0.0%"),
            (Value::String("Unavailable".into()), "Denied", "Warming up"),
        ]) {
            let Value::List(cells) = &row.value else {
                panic!("expected table cells")
            };
            assert_eq!(cells[0], expected.0);
            assert_eq!(cells[2], Value::String(expected.1.into()));
            assert_eq!(cells[3], Value::String(expected.2.into()));
        }
    }

    #[test]
    fn forgetting_an_unpublished_identity_never_hands_its_id_back_out() {
        let snapshot = FakeProcessSource.snapshot();
        let mut ids = SessionItemIds::default();
        let original = ids.project(&snapshot, &ColumnLayout::default()).unwrap();
        assert_eq!(ids.tracked(), 3);
        // Only the first row is still on screen: the other two identities are
        // gone from the collection and must not be remembered forever.
        ids.retain(&original[..1]);
        assert_eq!(ids.tracked(), 1);
        let again = ids.project(&snapshot, &ColumnLayout::default()).unwrap();
        assert_eq!(
            again[0].item_id, original[0].item_id,
            "a published identity keeps its row"
        );
        // A forgotten identity is a new row, never a recycled ID.
        assert_ne!(again[1].item_id, original[1].item_id);
        assert_ne!(again[2].item_id, original[2].item_id);
        assert!(again[1].item_id.get() > original[2].item_id.get());
    }

    #[test]
    fn churn_does_not_grow_the_allocator_without_bound() {
        let base = FakeProcessSource.snapshot();
        let mut ids = SessionItemIds::default();
        let mut highest = 0;
        for tick in 0..200u32 {
            let mut snapshot = base.clone();
            // Every process is replaced on every tick: the worst case for an
            // allocator that never forgets.
            for (index, record) in snapshot.records.iter_mut().enumerate() {
                record.key.creation = CreationToken::Opaque(format!("churn-{tick}-{index}"));
            }
            let rows = ids.project(&snapshot, &ColumnLayout::default()).unwrap();
            ids.retain(&rows);
            assert_eq!(ids.tracked(), rows.len());
            let lowest = rows.iter().map(|row| row.item_id.get()).min().unwrap();
            assert!(
                lowest > highest,
                "a replaced instance must never reuse an ID"
            );
            highest = rows.iter().map(|row| row.item_id.get()).max().unwrap();
        }
        assert_eq!(ids.tracked(), 3);
    }

    #[test]
    fn hostile_names_reach_the_model_as_inert_sanitized_text() {
        let mut snapshot = FakeProcessSource.snapshot();
        snapshot.records[0].display_name =
            crate::source::DisplayName::sanitize(b"ev\x07il ) $(reboot) (\xff");
        let rows = SessionItemIds::default()
            .project(&snapshot, &ColumnLayout::default())
            .unwrap();
        let Value::List(cells) = &rows[0].value else {
            panic!("expected table cells")
        };
        assert_eq!(
            cells[1],
            Value::String("ev\u{fffd}il ) $(reboot) (\u{fffd}".into())
        );
        let Value::String(name) = &cells[1] else {
            panic!("expected a plain string cell")
        };
        assert!(!name.chars().any(crate::source::DisplayName::is_unsafe));
    }
}
