//! The threshold alerts list (PX-093; design §§6.3, 7, 8, 12, 22.7, 22.8).
//!
//! * **Standard controls only, none of them input.** A labelled `Column`
//!   under the process region holds a status `Text` and two read-only
//!   standard `Table`s over their own models: the rules srtop was started
//!   with, each with what the last scan could read for it, and the alerts,
//!   newest first. There is no button, no field and no handler: nothing a
//!   client sends reaches the alerts, and no alert is a target of any
//!   process action. The tables are what every client gets, with or
//!   without the metrics profile.
//! * **Words from numbers.** Every cell is derived from a [`Rule`]'s fields
//!   and the alerts' offsets and values; no text of a rule argument exists
//!   to be shown. A process alert names its subject by PID and sanitized
//!   name (never command text) and its instance by
//!   [`crate::history_view::instance_tag`], so two instances under one
//!   reused PID read differently.
//! * **Unknown is said, never hidden.** A firing alert that is not read
//!   says `unknown since …` with the reason; a rule whose subjects were not
//!   read says how many and why; a breach the tracking bound left out is
//!   counted.
//! * **Idle wire.** No cell names the current time or a value read at every
//!   scan: a cell changes only when an alert changes state or what the scan
//!   could read changes, so an unchanging host publishes nothing (§12.2).
//! * **Bounded.** [`MAX_ALERT_RULES`] rule rows, [`MAX_ALERTS`] alert rows,
//!   cells at [`MAX_CELL_BYTES`], the status at [`MAX_STATUS_BYTES`];
//!   [`crate::refresh::ALERTS_VIEW_RESERVE_BYTES`] is charged in the row
//!   ceiling once the view exists.

use srui_sdk::{
    Column, ItemId, ModelId, NodeId, Operation, PropertyRef, SpacingRole, Table, Text, TextRole,
    TypeRef, Value, LABEL,
};
use srui_sessiond::{Session, SessionError};

use crate::alerts::{
    Alert, AlertState, Alerts, Ending, Evaluation, Rule, Scope, Subject, Tally, GAP_REASONS,
    MAX_ALERTS, MAX_ALERT_RULES, MAX_TRACKED, UNKNOWN_LIMIT_MS,
};
use crate::history::gap_phrase;
use crate::history_view::{clock_at, instance_tag, plan_rows};

pub const ALERTS_VIEW: NodeId = NodeId::new(220);
pub const ALERTS_STATUS: NodeId = NodeId::new(221);
pub const RULES_TABLE: NodeId = NodeId::new(222);
pub const ALERTS_TABLE: NodeId = NodeId::new(223);
pub const NODE_COUNT: usize = 4;
pub const RULES_MODEL: ModelId = ModelId::new(7);
pub const ALERTS_MODEL: ModelId = ModelId::new(8);
const _: () = assert!(
    ALERTS_VIEW.get() == crate::history_view::COMPARE_TABLE.get() + 1
        && ALERTS_TABLE.get() - ALERTS_VIEW.get() + 1 == NODE_COUNT as u64
        && RULES_MODEL.get() == crate::history_view::COMPARE_MODEL.get() + 1
        && ALERTS_MODEL.get() == RULES_MODEL.get() + 1
        && ALERTS_MODEL.get() < crate::dashboard::FIRST_MODEL
);

pub const VIEW_LABEL: &str = "Threshold alerts";
pub const RULES_LABEL: &str = "Threshold rules";
pub const RULES_DESCRIPTION: &str = "Read-only: the threshold rules srtop was started with, in numbers and fixed words, each with what the last scan could read for it. A rule only observes: none runs, stops, signals, launches, sends or notifies anything.";
pub const ALERTS_LABEL: &str = "Alerts";
pub const ALERTS_DESCRIPTION: &str = "Read-only observations, newest first: which rule a subject breached, since when, and whether it is firing, unknown (not read, with the reason; never taken as below or above), resolved or ended. A process alert belongs to one process instance, never to a newer process under the same PID. Nothing here can be acted on.";
pub const RULE_COLUMNS: [&str; 4] = ["Rule", "Condition", "Last scan", "Alerts"];
pub const ALERT_COLUMNS: [&str; 6] = ["Alert", "Rule", "Subject", "Instance", "State", "Observed"];
pub const MAX_CELL_BYTES: usize = 192;
pub const MAX_STATUS_BYTES: usize = 512;

fn cut(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        text.to_string()
    } else {
        crate::bounded(text, limit - '…'.len_utf8())
    }
}

/// What the view shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shown {
    pub status: String,
    pub rules: Vec<Vec<String>>,
    pub alerts: Vec<Vec<String>>,
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn reasons(tally: &Tally) -> String {
    GAP_REASONS
        .iter()
        .zip(tally.unknown)
        .filter(|(_, n)| *n > 0)
        .map(|(reason, n)| format!("{} {n}", gap_phrase(*reason)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn last_scan(rule: &Rule, evaluation: Evaluation) -> String {
    match evaluation {
        Evaluation::NotYet => "not evaluated yet".to_string(),
        Evaluation::Paused => "not evaluated: the view is paused".to_string(),
        Evaluation::Failed => "unknown: the last scan failed (collector error)".to_string(),
        Evaluation::Read(tally) => {
            let unknown = tally.unknown_total();
            let mut text = match rule.scope() {
                Scope::Host if unknown == 0 => "read".to_string(),
                Scope::Host => format!("unknown: {}", reasons(&tally).replace(" 1", "")),
                Scope::Process => {
                    let total = tally.read.saturating_add(unknown);
                    let mut text = format!(
                        "{} of {} read",
                        tally.read,
                        count(total as usize, "process", "processes")
                    );
                    if unknown > 0 {
                        text.push_str(&format!("; unknown for {unknown} ({})", reasons(&tally)));
                    }
                    text
                }
            };
            if tally.untracked > 0 {
                text.push_str(&format!(
                    "; {} above the threshold not tracked: at most {MAX_TRACKED} subjects are tracked at once",
                    tally.untracked
                ));
            }
            text
        }
    }
}

fn rule_alerts(alerts: &Alerts, rule: usize) -> String {
    let mine = || alerts.alerts().filter(move |alert| alert.rule() == rule);
    let firing = mine().filter(|a| a.state() == AlertState::Firing).count();
    let unknown = mine()
        .filter(|a| matches!(a.state(), AlertState::Unknown { .. }))
        .count();
    let closed = mine().filter(|a| !a.state().is_open()).count();
    if firing + unknown + closed == 0 {
        "none".to_string()
    } else {
        format!("{firing} firing, {unknown} unknown, {closed} closed")
    }
}

fn state_text(alerts: &Alerts, rule: &Rule, alert: &Alert) -> String {
    let clock = |offset| clock_at(alerts.recording(), offset, false);
    match alert.state() {
        AlertState::Firing => format!("firing since {}", clock(alert.fired_at())),
        AlertState::Unknown { since, reason } => format!(
            "unknown since {}: {}; firing since {}, not taken as below or above",
            clock(since),
            gap_phrase(reason),
            clock(alert.fired_at())
        ),
        AlertState::Resolved { at, value } => format!(
            "resolved at {}: {} is at or below {}",
            clock(at),
            rule.amount(value),
            rule.amount(rule.clear_level())
        ),
        AlertState::Ended {
            at,
            ending: Ending::Exited,
        } => format!(
            "ended at {}: a scan established that the instance exited",
            clock(at)
        ),
        AlertState::Ended {
            at,
            ending: Ending::NotRead,
        } => format!(
            "ended at {}: not read for {} min; whether it exited is unknown",
            clock(at),
            UNKNOWN_LIMIT_MS / 60_000
        ),
    }
}

fn observed_text(alerts: &Alerts, rule: &Rule, alert: &Alert) -> String {
    let clock = |offset| clock_at(alerts.recording(), offset, false);
    let mut text = format!(
        "{} at {}, above {} since {}",
        rule.amount(alert.fired_value()),
        clock(alert.fired_at()),
        rule.amount(rule.above()),
        clock(alert.breached_since())
    );
    if let Some((from, to, reason)) = alert.last_unknown() {
        text.push_str(&format!(
            "; {}, the last {} to {} ({})",
            count(
                alert.unknown_spans() as usize,
                "unknown span",
                "unknown spans"
            ),
            clock(from),
            clock(to),
            gap_phrase(reason)
        ));
    }
    text
}

/// What the view should show for `alerts` now.
pub fn shown(alerts: &Alerts) -> Shown {
    let rules = alerts.rules();
    let kept: Vec<&Alert> = alerts.alerts().collect();
    let firing = kept
        .iter()
        .filter(|a| a.state() == AlertState::Firing)
        .count();
    let unknown = kept
        .iter()
        .filter(|a| matches!(a.state(), AlertState::Unknown { .. }))
        .count();
    let closed = kept.len() - firing - unknown;
    let status = format!(
        "Threshold alerts: {}, evaluated on every scan srtop accepts{}; {firing} firing, {unknown} unknown, {closed} closed{}. Observations only: nothing is stopped, signalled, launched, sent or notified, and nothing is kept across restarts.",
        count(rules.len(), "rule", "rules"),
        if alerts.paused() {
            " (not while the view is paused)"
        } else {
            ""
        },
        if alerts.counters().dropped > 0 {
            format!(" (the newest {MAX_ALERTS} kept)")
        } else {
            String::new()
        },
    );
    let rule_rows = rules
        .iter()
        .enumerate()
        .map(|(index, rule)| {
            vec![
                format!("R{}", index + 1),
                rule.describe(),
                last_scan(rule, alerts.evaluation(index)),
                rule_alerts(alerts, index),
            ]
        })
        .collect::<Vec<_>>();
    let alert_rows = kept
        .iter()
        .rev()
        .map(|alert| {
            let rule = &rules[alert.rule()];
            vec![
                format!("#{}", alert.id()),
                format!("R{}", alert.rule() + 1),
                alert.name().to_string(),
                match alert.subject() {
                    Subject::Host => "host summary".to_string(),
                    Subject::Process(key) => format!("instance {}", instance_tag(key)),
                },
                state_text(alerts, rule, alert),
                observed_text(alerts, rule, alert),
            ]
        })
        .collect::<Vec<_>>();
    debug_assert!(rule_rows.len() <= MAX_ALERT_RULES && alert_rows.len() <= MAX_ALERTS);
    let cells = |rows: Vec<Vec<String>>| {
        rows.into_iter()
            .map(|row| row.iter().map(|cell| cut(cell, MAX_CELL_BYTES)).collect())
            .collect()
    };
    Shown {
        status: cut(&status, MAX_STATUS_BYTES),
        rules: cells(rule_rows),
        alerts: cells(alert_rows),
    }
}

/// The list as the client holds it.
#[derive(Debug, Clone)]
pub struct AlertsView {
    published: Shown,
    rule_items: Vec<ItemId>,
    alert_items: Vec<ItemId>,
    next_item: u64,
}

/// The operations of one publication and the item IDs after it.
struct Planned {
    operations: Vec<Operation>,
    rule_items: Vec<ItemId>,
    alert_items: Vec<ItemId>,
    next_item: u64,
}

impl AlertsView {
    /// Creates the view's nodes and models under `parent` with what
    /// `alerts` holds, in one transaction.
    pub fn create(
        session: &Session,
        parent: NodeId,
        alerts: &Alerts,
    ) -> Result<Self, SessionError> {
        let mut view = Self {
            published: Shown::default(),
            rule_items: Vec::new(),
            alert_items: Vec::new(),
            next_item: 1,
        };
        let target = shown(alerts);
        let planned = view.plan(&target);
        session.transaction(|ui| {
            ui.apply_op(&Operation::create_model(RULES_MODEL, TypeRef::TABLE, 0))?;
            ui.apply_op(&Operation::create_model(ALERTS_MODEL, TypeRef::TABLE, 0))?;
            Column::builder(ALERTS_VIEW)
                .parent(parent)
                .spacing_role(SpacingRole::Tight)
                .create(ui)?;
            ui.set(ALERTS_VIEW, LABEL, VIEW_LABEL)?;
            Text::builder(ALERTS_STATUS)
                .parent(ALERTS_VIEW)
                .text("")
                .role(TextRole::Status)
                .create(ui)?;
            for (table, model, columns, label, description) in [
                (
                    RULES_TABLE,
                    RULES_MODEL,
                    &RULE_COLUMNS[..],
                    RULES_LABEL,
                    RULES_DESCRIPTION,
                ),
                (
                    ALERTS_TABLE,
                    ALERTS_MODEL,
                    &ALERT_COLUMNS[..],
                    ALERTS_LABEL,
                    ALERTS_DESCRIPTION,
                ),
            ] {
                ui.apply_op(
                    &Table::builder(table)
                        .parent(ALERTS_VIEW)
                        .model_ref(model)
                        .columns(columns.iter().map(|c| Value::from(*c)).collect::<Vec<_>>())
                        .label(label)
                        .accessible_description(description)
                        .property(PropertyRef::READ_ONLY, true)
                        .into_operation(),
                )?;
            }
            for operation in &planned.operations {
                ui.apply_op(operation)?;
            }
            Ok(())
        })?;
        view.commit(target, planned);
        Ok(view)
    }

    /// What the client holds.
    pub fn published(&self) -> &Shown {
        &self.published
    }

    /// Publishes what the view should show now, in one transaction, or
    /// nothing when the client already holds it. Returns whether it
    /// committed. On failure the view still records what the client holds.
    pub fn publish(&mut self, session: &Session, alerts: &Alerts) -> Result<bool, SessionError> {
        let target = shown(alerts);
        let planned = self.plan(&target);
        if planned.operations.is_empty() {
            return Ok(false);
        }
        session.transaction(|ui| {
            for operation in &planned.operations {
                ui.apply_op(operation)?;
            }
            Ok(())
        })?;
        self.commit(target, planned);
        Ok(true)
    }

    fn commit(&mut self, target: Shown, planned: Planned) {
        self.published = target;
        self.rule_items = planned.rule_items;
        self.alert_items = planned.alert_items;
        self.next_item = planned.next_item;
    }

    fn plan(&self, target: &Shown) -> Planned {
        let held = &self.published;
        let mut operations = Vec::new();
        if held.status != target.status {
            operations.push(Operation::set_property(
                ALERTS_STATUS,
                PropertyRef::TEXT,
                Value::from(target.status.as_str()),
            ));
        }
        let mut rule_items = self.rule_items.clone();
        let mut alert_items = self.alert_items.clone();
        let mut next_item = self.next_item;
        plan_rows(
            RULES_MODEL,
            &held.rules,
            &target.rules,
            &mut rule_items,
            &mut next_item,
            &mut operations,
        );
        plan_rows(
            ALERTS_MODEL,
            &held.alerts,
            &target.alerts,
            &mut alert_items,
            &mut next_item,
            &mut operations,
        );
        Planned {
            operations,
            rule_items,
            alert_items,
            next_item,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alerts::{parse_rules, Scan};
    use crate::history::{Recording, RecordingId};
    use crate::lastseen::{Departure, Exit, Unobserved};
    use crate::source::{
        BootId, CpuInterval, CpuUsage, CreationToken, DisplayName, HostId, Lineage, Observed,
        PidNamespaceId, ProcessKey, ProcessRecord, SourceId, KIND_NOT_COLLECTED,
        STATE_NOT_COLLECTED,
    };
    use srui_sdk::metrics::{GapReason, Reading};
    use std::time::{Duration, UNIX_EPOCH};

    fn key(pid: u32, creation: u64) -> ProcessKey {
        ProcessKey {
            source: SourceId("fixture".into()),
            host: Observed::Known(HostId("host-a".into())),
            boot: Observed::Known(BootId("boot-a".into())),
            pid_namespace: Observed::Known(PidNamespaceId(1)),
            pid: Observed::Known(pid),
            creation: CreationToken::LinuxBootTicks(creation),
            thread: None,
        }
    }

    fn record(key: &ProcessKey, percent: u64) -> ProcessRecord {
        ProcessRecord {
            state: STATE_NOT_COLLECTED,
            kind: KIND_NOT_COLLECTED,
            lineage: Lineage::NOT_COLLECTED,
            owner: Observed::Known(1000),
            key: key.clone(),
            display_name: DisplayName::from("worker").with_command(b"worker --token=SECRET"),
            resident: Observed::Known(4096),
            cpu: CpuUsage::Measured(CpuInterval {
                ticks: percent,
                ticks_per_second: 100,
                elapsed: Duration::from_secs(1),
            }),
        }
    }

    /// Offset 0 is 2027-01-15 08:00:00 UTC.
    fn alerts(texts: &[&str]) -> Alerts {
        Alerts::new(
            parse_rules(texts.iter().copied()).unwrap(),
            Recording::new(
                RecordingId::new(1),
                UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                Duration::ZERO,
            ),
        )
        .unwrap()
    }

    fn scan(alerts: &mut Alerts, seconds: u64, records: &[ProcessRecord], exited: bool) {
        let departure = move |_: &ProcessKey| {
            if exited {
                Departure::Exited(Exit::Replaced)
            } else {
                Departure::NotObserved(Unobserved::Evicted)
            }
        };
        alerts.evaluate(
            Duration::from_secs(seconds),
            Duration::from_secs(1),
            Scan::Read {
                host: [Reading::Sample(10.0), Reading::Gap(GapReason::Denied)],
                records,
                departure: &departure,
            },
        );
    }

    #[test]
    fn the_list_names_rules_subjects_instances_and_unknowns_in_words() {
        let mut alerts = alerts(&[
            "scope=process,metric=cpu,above=50,for=1s,hysteresis=10",
            "scope=host,metric=memory,above=1GiB",
        ]);
        let shown_before = shown(&alerts);
        assert_eq!(shown_before.rules[0][2], "not evaluated yet");
        assert!(shown_before.alerts.is_empty());
        let old = key(300, 1);
        let new = key(300, 2);
        scan(&mut alerts, 0, &[record(&old, 60)], false);
        scan(&mut alerts, 1, &[record(&old, 70)], false);
        let view = shown(&alerts);
        assert_eq!(
            view.rules[0],
            [
                "R1",
                "process CPU share of one CPU above 50.0% for 1 s; resolves at or below 40.0%; cooldown 0 s",
                "1 of 1 process read",
                "1 firing, 0 unknown, 0 closed",
            ]
        );
        assert_eq!(view.rules[1][2], "unknown: permission denied");
        assert_eq!(view.rules[1][3], "none");
        let row = &view.alerts[0];
        assert_eq!(row[..3], ["#1", "R1", "PID 300 · worker"]);
        assert_eq!(row[3], format!("instance {}", instance_tag(&old)));
        assert_eq!(row[4], "firing since 08:00:01.000 UTC");
        assert_eq!(
            row[5],
            "70.0% at 08:00:01.000 UTC, above 50.0% since 08:00:00.000 UTC"
        );
        assert!(view.status.starts_with(
            "Threshold alerts: 2 rules, evaluated on every scan srtop accepts; 1 firing, 0 unknown, 0 closed."
        ));
        // Not read: unknown, with the reason; then read again.
        alerts.evaluate(Duration::from_secs(2), Duration::from_secs(1), Scan::Failed);
        let view = shown(&alerts);
        assert_eq!(
            view.alerts[0][4],
            "unknown since 08:00:02.000 UTC: collector error; firing since 08:00:01.000 UTC, not taken as below or above"
        );
        assert_eq!(
            view.rules[0][2],
            "unknown: the last scan failed (collector error)"
        );
        scan(&mut alerts, 3, &[record(&old, 45)], false);
        let view = shown(&alerts);
        assert_eq!(view.alerts[0][4], "firing since 08:00:01.000 UTC");
        assert!(
            view.alerts[0][5].ends_with(
                "; 1 unknown span, the last 08:00:02.000 UTC to 08:00:03.000 UTC (collector error)"
            ),
            "{}",
            view.alerts[0][5]
        );
        // The PID is reused: the old instance's alert ends as exited, the
        // newcomer's breach is its own row once it fires.
        scan(&mut alerts, 4, &[record(&new, 90)], true);
        scan(&mut alerts, 5, &[record(&new, 90)], true);
        let view = shown(&alerts);
        assert_eq!(view.alerts.len(), 2);
        assert_eq!(view.alerts[0][0], "#2", "newest first");
        assert_eq!(
            view.alerts[0][3],
            format!("instance {}", instance_tag(&new))
        );
        assert_ne!(view.alerts[0][3], view.alerts[1][3]);
        assert_eq!(
            view.alerts[1][4],
            "ended at 08:00:04.000 UTC: a scan established that the instance exited"
        );
        // Resolved, with the clear level.
        scan(&mut alerts, 6, &[record(&new, 40)], false);
        assert_eq!(
            shown(&alerts).alerts[0][4],
            "resolved at 08:00:06.000 UTC: 40.0% is at or below 40.0%"
        );
        assert!(!format!("{:?}", shown(&alerts)).contains("SECRET"));
    }

    #[test]
    fn cells_and_status_stay_within_their_bounds() {
        let mut alerts = alerts(&["scope=process,metric=cpu,above=1,for=1s"; MAX_ALERT_RULES]);
        let many: Vec<_> = (0..64).map(|pid| record(&key(pid, 9), 99)).collect();
        for second in 0..40 {
            let percent = if second % 3 == 2 { 0 } else { 99 };
            let rows: Vec<_> = many.iter().map(|r| record(&r.key, percent)).collect();
            scan(&mut alerts, second, &rows, false);
            let view = shown(&alerts);
            assert!(view.status.len() <= MAX_STATUS_BYTES);
            assert_eq!(view.rules.len(), MAX_ALERT_RULES);
            assert!(view.alerts.len() <= MAX_ALERTS);
            for cell in view.rules.iter().chain(&view.alerts).flatten() {
                assert!(cell.len() <= MAX_CELL_BYTES, "{cell}");
            }
        }
        assert_eq!(shown(&alerts).alerts.len(), MAX_ALERTS);
    }

    /// The widest view: every node as a snapshot `CREATE_NODE`, both models
    /// at their row bounds with every cell at its bound, and the status at
    /// its bound, encoded on the wire.
    #[test]
    fn the_widest_alerts_view_fits_its_reserve() {
        let session = Session::mint();
        session
            .transaction(|ui| {
                Column::builder(crate::COLUMN).create(ui)?;
                Ok(())
            })
            .unwrap();
        let alerts = alerts(&["scope=host,metric=cpu,above=1"]);
        let mut view = AlertsView::create(&session, crate::COLUMN, &alerts).unwrap();
        let wide = |limit: usize| cut(&"\u{20000}".repeat(limit / 4 + 1), limit);
        let target = Shown {
            status: wide(MAX_STATUS_BYTES),
            rules: vec![vec![wide(MAX_CELL_BYTES); RULE_COLUMNS.len()]; MAX_ALERT_RULES],
            alerts: vec![vec![wide(MAX_CELL_BYTES); ALERT_COLUMNS.len()]; MAX_ALERTS],
        };
        let planned = view.plan(&target);
        session
            .transaction(|ui| {
                for operation in &planned.operations {
                    ui.apply_op(operation)?;
                }
                Ok(())
            })
            .unwrap();
        view.commit(target, planned);
        let framed = |operations: Vec<Operation>| {
            srui_protocol::framed_payload_len(&srui_protocol::SruiMessage {
                msg: Some(srui_protocol::srui_message::Msg::Transaction(
                    srui_protocol::Transaction {
                        base_revision: 0,
                        new_revision: 0,
                        priority: 0,
                        operations: operations.iter().map(Operation::to_wire).collect(),
                    },
                )),
            })
        };
        let encoded: usize = session.with_store(|store| {
            let nodes: usize = (ALERTS_VIEW.get()..=ALERTS_TABLE.get())
                .map(|id| {
                    let id = NodeId::new(id);
                    let node = store.get_node(id).unwrap();
                    framed(vec![Operation::create_node(
                        id,
                        node.node_type,
                        node.parent_id,
                        None,
                        node.properties
                            .iter()
                            .map(|(property, value)| (*property, value.clone())),
                    )])
                })
                .sum();
            let rows: usize = [(RULES_MODEL, MAX_ALERT_RULES), (ALERTS_MODEL, MAX_ALERTS)]
                .into_iter()
                .map(|(id, bound)| {
                    let model = store.get_model(id).unwrap();
                    assert_eq!(model.item_count, bound as u64, "{id:?} at its widest");
                    framed(vec![
                        Operation::create_model(id, TypeRef::TABLE, 0),
                        Operation::model_insert(
                            id,
                            0,
                            (0..model.item_count)
                                .filter_map(|index| model.get_item_by_index(index).cloned()),
                        ),
                    ])
                })
                .sum();
            nodes + rows
        });
        let reserve = crate::refresh::ALERTS_VIEW_RESERVE_BYTES;
        assert!(
            encoded <= reserve,
            "the widest view encodes to {encoded} bytes"
        );
        assert!(
            encoded > reserve / 2,
            "measured on a really wide view: {encoded}"
        );
        println!("PX-093 alerts view at its widest: encoded={encoded} reserve={reserve}");
    }
}
