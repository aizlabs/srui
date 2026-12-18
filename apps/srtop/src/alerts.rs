//! User-defined threshold observations (PX-093; design §§6–8, 12, 22, 29).
//!
//! * **Rules are data.** A rule is parsed once, at start, from one
//!   `--alert-rule` argument into [`Rule`]: two enumerations and four
//!   integers. Nothing of the argument's text is kept, so no rule can carry
//!   text that runs, a path, a URL or a command. The grammar is a fixed set
//!   of `key=value` clauses joined by commas, in ASCII letters, digits, `=`,
//!   `,`, `.` and `%` only, at most [`MAX_RULE_TEXT_BYTES`] bytes; anything
//!   else (a space, a quote, `$`, `;`, `|`, a backtick, a slash, an unknown
//!   or repeated key, a missing value) is refused before srtop publishes its
//!   socket. At most [`MAX_ALERT_RULES`] rules.
//! * **Observations, never remediation.** Evaluating a rule changes only
//!   this store: no process is signalled or started, nothing is sent over a
//!   network, no local notification is requested, and no action is prepared.
//!   This module names no process action, executor or handler; the alerts
//!   view has no control and no handler.
//! * **Evaluated on observed samples.** Every scan srtop accepts is evaluated
//!   once, on the server, from the same figures the process table shows (the
//!   history's readings, [`crate::history::cpu_reading`],
//!   [`crate::history::resident_reading`], [`crate::history::host_readings`]).
//!   A rule applies to the host summary or to each process instance (threads
//!   are not evaluated); a process instance is its whole [`ProcessKey`], as
//!   the view's projection anchors it for the table's row (a host, boot or
//!   PID namespace a scan briefly could not read keeps its last observed
//!   value; one read as a different value is a different instance), so an
//!   alert of one instance never attaches to a newer process under a reused
//!   PID: that is a different key and a different subject.
//! * **Duration, hysteresis, cooldown.** A breach is a read strictly above
//!   the threshold. It fires once the breach has lasted `for` (from its first
//!   read above to the current one, every read in between above), at the
//!   first read above when `for` is 0. A firing alert resolves at the first
//!   read at or below the threshold minus the hysteresis; reads between that
//!   and the threshold keep it firing. After a resolution the same rule and
//!   subject cannot begin a new breach until `cooldown` has passed: reads
//!   during it are not counted.
//! * **Unknown is not below or above.** A figure the scan could not read
//!   (warming up, unavailable, permission denied, not provided), a failed
//!   scan (collector error), a pause, and a span of
//!   [`STALE_AFTER_INTERVALS`] intervals in which no scan read the subject
//!   (stale) are unknown. Unknown never fires and never resolves: a pending
//!   breach is dropped and counts again from its next read above, so no
//!   duration spans a gap; a firing alert becomes unknown, with the reason
//!   and when, until a read says above (firing again, the unknown span
//!   counted) or at or below the clear level (resolved). An instance whose
//!   exit a scan established ends its alert; one not read for
//!   [`UNKNOWN_LIMIT_MS`] ends it as not read, never as exited. A silence
//!   longer than [`STALE_AFTER_INTERVALS`] intervals is a stale gap from its
//!   deadline whatever event ends it (a read, a failed scan, a pause, a scan
//!   that does not list the instance), so the limit counts from that
//!   silence and is checked at that event, and before a recovering read is
//!   taken: such a read neither resumes nor resolves an overdue alert, and a
//!   breach then is a new one. Nothing unknown ends a cooldown early.
//! * **Bounds.** At most [`MAX_TRACKED`] subjects are tracked at once (a
//!   pending breach, a firing or unknown alert, or a cooldown); a breach past
//!   that is counted as not tracked and said so, never silently dropped, and
//!   nothing tracked is evicted for it. At most [`MAX_ALERTS`] alerts are
//!   kept, newest last; when full the oldest closed (resolved or ended) one
//!   goes. Open alerts never exceed [`MAX_TRACKED`], so one always can.
//!   Evaluation is one pass over the scan's records: per record at most
//!   [`MAX_ALERT_RULES`] comparisons, a lookup among at most [`MAX_TRACKED`]
//!   PIDs, and the tracked-subject search only for a breach or a tracked
//!   PID ([`Alerts::evaluations`] counts the comparisons). Nothing allocates
//!   per record. Nothing is persisted; a restarted srtop starts empty.
//! * **Pressure.** Pressure-stall indicators are PX-057's and srtop does not
//!   collect them yet, so `metric=pressure` is refused with that reason
//!   rather than evaluated on figures that do not exist; pressure rules are
//!   the continuation PX-093-G01, after PX-057.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::time::Duration;

use srui_sdk::metrics::{GapReason, Reading, STALE_AFTER_INTERVALS};

use crate::history::{cpu_reading, resident_reading, Recording};
use crate::lastseen::Departure;
use crate::source::{Observed, ProcessKey, ProcessRecord};

/// The command-line option that adds one rule.
pub const ALERT_RULE_OPTION: &str = "--alert-rule";
/// How many rules one srtop evaluates.
pub const MAX_ALERT_RULES: usize = 8;
/// The longest rule argument.
pub const MAX_RULE_TEXT_BYTES: usize = 160;
/// How many subjects are tracked at once: pending breaches, open alerts
/// and cooldowns together.
pub const MAX_TRACKED: usize = 16;
/// How many alerts are kept, open and closed.
pub const MAX_ALERTS: usize = 20;
const _: () = assert!(MAX_ALERTS > MAX_TRACKED);
/// The longest `for` and `cooldown`.
pub const MAX_RULE_SECONDS: u64 = 3600;
/// The highest process CPU threshold, in tenths of a percent of one CPU
/// (1024 logical CPUs).
pub const MAX_PROCESS_CPU_TENTHS: u64 = 1024 * 1000;
/// The highest host CPU threshold, in tenths of a percent of all CPUs.
pub const MAX_HOST_CPU_TENTHS: u64 = 1000;
/// The highest memory threshold, in bytes (1 PiB).
pub const MAX_MEMORY_BYTES: u64 = 1 << 50;
/// How long a firing alert may stay unknown before it ends as not read.
pub const UNKNOWN_LIMIT_MS: u64 = 15 * 60 * 1000;
/// The longest subject (`PID 300 · worker`), cut mark included.
pub const MAX_SUBJECT_BYTES: usize = 160;

/// What a rule observes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The host summary: CPU busy share of all CPUs, memory used.
    Host,
    /// Each process instance the scan lists, by its whole key.
    Process,
}

/// Which figure a rule compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    /// CPU share: of one CPU for a process, of all CPUs for the host.
    Cpu,
    /// Resident memory for a process, memory used for the host.
    Memory,
}

/// Why a rule argument is refused. Every message is fixed text: nothing of
/// the argument is echoed or kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleError {
    Empty,
    TooLong,
    Character,
    Clause,
    UnknownKey,
    Repeated,
    MissingScope,
    MissingMetric,
    MissingThreshold,
    Scope,
    Metric,
    Pressure,
    Threshold,
    Hysteresis,
    Duration,
    TooMany,
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Empty => "a rule is empty",
            Self::TooLong => "a rule is longer than 160 bytes",
            Self::Character => "a rule holds only ASCII letters, digits and = , . %",
            Self::Clause => "a rule is key=value clauses separated by commas",
            Self::UnknownKey => "a rule's keys are scope, metric, above, for, hysteresis and cooldown",
            Self::Repeated => "a rule names each key at most once",
            Self::MissingScope => "a rule needs scope=host or scope=process",
            Self::MissingMetric => "a rule needs metric=cpu or metric=memory",
            Self::MissingThreshold => "a rule needs above=THRESHOLD",
            Self::Scope => "scope is host or process",
            Self::Metric => "metric is cpu or memory",
            Self::Pressure => "pressure rules need pressure-stall indicators, which srtop does not collect yet (PX-057; pressure rules are PX-093-G01)",
            Self::Threshold => "above is a CPU percentage with at most one decimal (above 0, at most 100 for the host, 102400 for a process) or a memory size in B, KiB, MiB, GiB or TiB (above 0, at most 1 PiB)",
            Self::Hysteresis => "hysteresis is in the threshold's unit and below the threshold",
            Self::Duration => "for and cooldown are whole seconds (s) or minutes (min), at most one hour",
            Self::TooMany => "at most 8 rules",
        })
    }
}

impl std::error::Error for RuleError {}

/// One threshold rule: data only. Thresholds are integers in the figure's
/// unit: tenths of a percent for CPU, bytes for memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    scope: Scope,
    metric: Metric,
    above: u64,
    hysteresis: u64,
    duration_ms: u64,
    cooldown_ms: u64,
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.len() <= 16 && text.bytes().all(|b| b.is_ascii_digit())
}

/// `80`, `80.5` or `80.5%` as tenths.
fn parse_tenths(text: &str) -> Option<u64> {
    let text = text.strip_suffix('%').unwrap_or(text);
    let (whole, tenth) = match text.split_once('.') {
        Some((whole, tenth)) if tenth.len() == 1 => (whole, tenth),
        Some(_) => return None,
        None => (text, "0"),
    };
    if !digits(whole) || !digits(tenth) || whole.len() > 7 {
        return None;
    }
    whole
        .parse::<u64>()
        .ok()?
        .checked_mul(10)?
        .checked_add(tenth.parse().ok()?)
}

const BYTE_UNITS: [(&str, u64); 5] = [
    ("TiB", 1 << 40),
    ("GiB", 1 << 30),
    ("MiB", 1 << 20),
    ("KiB", 1 << 10),
    ("B", 1),
];

/// `512MiB` as bytes; the unit is required.
fn parse_bytes(text: &str) -> Option<u64> {
    let (number, unit) = BYTE_UNITS
        .iter()
        .find_map(|(suffix, unit)| text.strip_suffix(suffix).map(|number| (number, *unit)))?;
    if !digits(number) {
        return None;
    }
    number.parse::<u64>().ok()?.checked_mul(unit)
}

/// `10s` or `5min` as milliseconds, at most an hour.
fn parse_duration(text: &str) -> Option<u64> {
    let (number, unit) = if let Some(number) = text.strip_suffix("min") {
        (number, 60)
    } else {
        (text.strip_suffix('s')?, 1)
    };
    if !digits(number) || number.len() > 5 {
        return None;
    }
    let seconds = number.parse::<u64>().ok()?.checked_mul(unit)?;
    (seconds <= MAX_RULE_SECONDS).then_some(seconds * 1000)
}

impl Rule {
    /// Parses one rule argument, for example
    /// `scope=process,metric=cpu,above=80,for=10s,hysteresis=5,cooldown=1min`.
    /// `for`, `hysteresis` and `cooldown` default to 0.
    pub fn parse(text: &str) -> Result<Self, RuleError> {
        if text.is_empty() {
            return Err(RuleError::Empty);
        }
        if text.len() > MAX_RULE_TEXT_BYTES {
            return Err(RuleError::TooLong);
        }
        if !text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'=' | b',' | b'.' | b'%'))
        {
            return Err(RuleError::Character);
        }
        // scope, metric, above, for, hysteresis, cooldown
        let mut values: [Option<&str>; 6] = [None; 6];
        for clause in text.split(',') {
            let Some((key, value)) = clause.split_once('=') else {
                return Err(RuleError::Clause);
            };
            if key.is_empty() || value.is_empty() || value.contains('=') {
                return Err(RuleError::Clause);
            }
            let slot = match key {
                "scope" => 0,
                "metric" => 1,
                "above" => 2,
                "for" => 3,
                "hysteresis" => 4,
                "cooldown" => 5,
                _ => return Err(RuleError::UnknownKey),
            };
            if values[slot].replace(value).is_some() {
                return Err(RuleError::Repeated);
            }
        }
        let scope = match values[0].ok_or(RuleError::MissingScope)? {
            "host" => Scope::Host,
            "process" => Scope::Process,
            _ => return Err(RuleError::Scope),
        };
        let metric = match values[1].ok_or(RuleError::MissingMetric)? {
            "cpu" => Metric::Cpu,
            "memory" => Metric::Memory,
            "pressure" => return Err(RuleError::Pressure),
            _ => return Err(RuleError::Metric),
        };
        let amount = |text: &str| match metric {
            Metric::Cpu => parse_tenths(text),
            Metric::Memory => parse_bytes(text),
        };
        let limit = match (scope, metric) {
            (Scope::Host, Metric::Cpu) => MAX_HOST_CPU_TENTHS,
            (Scope::Process, Metric::Cpu) => MAX_PROCESS_CPU_TENTHS,
            (_, Metric::Memory) => MAX_MEMORY_BYTES,
        };
        let above = amount(values[2].ok_or(RuleError::MissingThreshold)?)
            .filter(|above| (1..=limit).contains(above))
            .ok_or(RuleError::Threshold)?;
        let hysteresis = match values[4] {
            None => 0,
            Some(text) => amount(text)
                .filter(|hysteresis| *hysteresis < above)
                .ok_or(RuleError::Hysteresis)?,
        };
        let duration = |slot: usize| match values[slot] {
            None => Ok(0),
            Some(text) => parse_duration(text).ok_or(RuleError::Duration),
        };
        Ok(Self {
            scope,
            metric,
            above,
            hysteresis,
            duration_ms: duration(3)?,
            cooldown_ms: duration(5)?,
        })
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }

    pub fn metric(&self) -> Metric {
        self.metric
    }

    /// The threshold, in tenths of a percent or bytes.
    pub fn above(&self) -> u64 {
        self.above
    }

    pub fn hysteresis(&self) -> u64 {
        self.hysteresis
    }

    /// The level at or below which a firing alert resolves.
    pub fn clear_level(&self) -> u64 {
        self.above - self.hysteresis
    }

    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    pub fn cooldown_ms(&self) -> u64 {
        self.cooldown_ms
    }

    /// A reading in the rule's integer unit, or why there is none. A value
    /// that is negative, not finite or past what the unit holds is
    /// `unavailable`, never a number.
    pub fn value(&self, reading: Reading) -> Result<u64, GapReason> {
        match reading {
            Reading::Gap(reason) => Err(reason),
            Reading::Sample(value) if value.is_finite() && value >= 0.0 => {
                let units = match self.metric {
                    Metric::Cpu => (value * 10.0).round(),
                    Metric::Memory => value.round(),
                };
                if units < u64::MAX as f64 {
                    Ok(units as u64)
                } else {
                    Err(GapReason::Unavailable)
                }
            }
            Reading::Sample(_) => Err(GapReason::Unavailable),
        }
    }

    /// Whether a read is a breach: read, and strictly above the threshold.
    pub fn breached(&self, value: Result<u64, GapReason>) -> bool {
        matches!(value, Ok(units) if units > self.above)
    }

    /// An amount in the rule's unit: `80.0%` or `512 MiB`.
    pub fn amount(&self, units: u64) -> String {
        match self.metric {
            Metric::Cpu => format!("{}.{}%", units / 10, units % 10),
            Metric::Memory => exact_bytes(units),
        }
    }

    /// What the rule compares, in words.
    pub fn figure(&self) -> &'static str {
        match (self.scope, self.metric) {
            (Scope::Host, Metric::Cpu) => "host CPU busy share of all CPUs",
            (Scope::Host, Metric::Memory) => "host memory used",
            (Scope::Process, Metric::Cpu) => "process CPU share of one CPU",
            (Scope::Process, Metric::Memory) => "process resident memory",
        }
    }

    /// The rule in canonical words, from its fields only.
    pub fn describe(&self) -> String {
        format!(
            "{} above {} for {}; resolves at or below {}; cooldown {}",
            self.figure(),
            self.amount(self.above),
            seconds_text(self.duration_ms),
            self.amount(self.clear_level()),
            seconds_text(self.cooldown_ms),
        )
    }
}

/// Bytes in the largest binary unit that divides them exactly: `512 MiB`,
/// `1234567 B`. Never rounded.
pub fn exact_bytes(bytes: u64) -> String {
    BYTE_UNITS
        .iter()
        .find(|(_, unit)| bytes != 0 && bytes.is_multiple_of(*unit))
        .map_or_else(
            || format!("{bytes} B"),
            |(suffix, unit)| format!("{} {suffix}", bytes / unit),
        )
}

fn seconds_text(ms: u64) -> String {
    let seconds = ms / 1000;
    if seconds >= 60 && seconds.is_multiple_of(60) {
        format!("{} min", seconds / 60)
    } else {
        format!("{seconds} s")
    }
}

/// Parses every rule argument, refusing more than [`MAX_ALERT_RULES`].
pub fn parse_rules<'a>(texts: impl IntoIterator<Item = &'a str>) -> Result<Vec<Rule>, RuleError> {
    let mut rules = Vec::new();
    for text in texts {
        if rules.len() == MAX_ALERT_RULES {
            return Err(RuleError::TooMany);
        }
        rules.push(Rule::parse(text)?);
    }
    Ok(rules)
}

/// What a rule observes one subject of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Host,
    Process(ProcessKey),
}

impl Subject {
    fn is(&self, key: Option<&ProcessKey>) -> bool {
        match (self, key) {
            (Self::Host, None) => true,
            (Self::Process(own), Some(key)) => own == key,
            _ => false,
        }
    }

    fn pid(&self) -> Option<Observed<u32>> {
        match self {
            Self::Host => None,
            Self::Process(key) => Some(key.pid.clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Above the threshold at every read since `since`.
    Pending { since: u64 },
    /// Alert `alert` is open (firing or unknown).
    Open { alert: u64 },
    /// Resolved; no breach counts before `until`.
    Cooldown { until: u64 },
}

#[derive(Debug, Clone)]
struct Track {
    rule: usize,
    subject: Subject,
    name: String,
    phase: Phase,
    /// The offset of the last scan that read this subject (a value or a gap).
    last_read: u64,
    seen: bool,
}

/// How a closed alert ended without resolving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// A scan established the instance's exit.
    Exited,
    /// Nothing read it for [`UNKNOWN_LIMIT_MS`]; whether it exited is unknown.
    NotRead,
}

/// An alert's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertState {
    Firing,
    /// Open, and not read since `since` for `reason`.
    Unknown {
        since: u64,
        reason: GapReason,
    },
    /// Read at or below the clear level at `at`.
    Resolved {
        at: u64,
        value: u64,
    },
    Ended {
        at: u64,
        ending: Ending,
    },
}

impl AlertState {
    pub fn is_open(self) -> bool {
        matches!(self, Self::Firing | Self::Unknown { .. })
    }
}

/// One alert: a breach that lasted its rule's duration.
#[derive(Debug, Clone)]
pub struct Alert {
    id: u64,
    rule: usize,
    subject: Subject,
    name: String,
    breached_since: u64,
    fired_at: u64,
    fired_value: u64,
    state: AlertState,
    unknown_spans: u32,
    /// The latest unknown span that ended: start, end and reason.
    last_unknown: Option<(u64, u64, GapReason)>,
}

impl Alert {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The rule's index in [`Alerts::rules`].
    pub fn rule(&self) -> usize {
        self.rule
    }

    pub fn subject(&self) -> &Subject {
        &self.subject
    }

    /// `PID 300 · worker` or `this host`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The first read of the breach that fired.
    pub fn breached_since(&self) -> u64 {
        self.breached_since
    }

    pub fn fired_at(&self) -> u64 {
        self.fired_at
    }

    /// The value read when it fired, in the rule's unit.
    pub fn fired_value(&self) -> u64 {
        self.fired_value
    }

    pub fn state(&self) -> AlertState {
        self.state
    }

    /// How many unknown spans ended while it was open.
    pub fn unknown_spans(&self) -> u32 {
        self.unknown_spans
    }

    pub fn last_unknown(&self) -> Option<(u64, u64, GapReason)> {
        self.last_unknown
    }
}

/// How the last evaluation of one rule read its subjects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evaluation {
    NotYet,
    Paused,
    /// The scan failed or was rejected: every subject unknown.
    Failed,
    Read(Tally),
}

/// What one rule read of one scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    /// Subjects whose figure was read.
    pub read: u32,
    /// Subjects whose figure was a gap, by [`GAP_REASONS`] index.
    pub unknown: [u32; 8],
    /// Breaches not tracked because [`MAX_TRACKED`] subjects already were.
    pub untracked: u32,
}

/// The gap reasons in [`Tally::unknown`]'s order.
pub const GAP_REASONS: [GapReason; 8] = [
    GapReason::WarmingUp,
    GapReason::Unavailable,
    GapReason::Denied,
    GapReason::NotProvided,
    GapReason::NoneConfigured,
    GapReason::CollectorError,
    GapReason::Stale,
    GapReason::Paused,
];

impl Tally {
    fn count(&mut self, value: Result<u64, GapReason>) {
        match value {
            Ok(_) => self.read = self.read.saturating_add(1),
            Err(reason) => {
                let index = GAP_REASONS
                    .iter()
                    .position(|known| *known == reason)
                    .unwrap_or(1);
                self.unknown[index] = self.unknown[index].saturating_add(1);
            }
        }
    }

    pub fn unknown_total(&self) -> u32 {
        self.unknown.iter().fold(0, |sum, n| sum.saturating_add(*n))
    }
}

/// What one scan gave the alerts.
pub enum Scan<'a> {
    /// The scan failed or was rejected: nothing was read.
    Failed,
    Read {
        host: [Reading; 2],
        records: &'a [ProcessRecord],
        /// Why a tracked instance this scan does not list left: only an
        /// established exit ends its alert.
        departure: &'a dyn Fn(&ProcessKey) -> Departure,
    },
}

/// Totals since the start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AlertCounters {
    /// Scans evaluated.
    pub scans: u64,
    /// Breaches not tracked because [`MAX_TRACKED`] subjects already were.
    pub untracked: u64,
    /// Closed alerts dropped to keep [`MAX_ALERTS`].
    pub dropped: u64,
}

/// The rules, their tracked subjects and the alerts.
#[derive(Debug, Clone)]
pub struct Alerts {
    rules: Vec<Rule>,
    recording: Recording,
    tracks: Vec<Track>,
    /// The PIDs of tracked process subjects, rebuilt per scan.
    tracked_pids: Vec<Observed<u32>>,
    alerts: VecDeque<Alert>,
    evaluations: Vec<Evaluation>,
    next_alert: u64,
    interval_ms: u64,
    comparisons: u64,
    counters: AlertCounters,
    paused: bool,
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// `PID 300 · worker`: the sanitized name only, never command text.
fn subject_name(key: &ProcessKey, record: &ProcessRecord) -> String {
    let pid = match &key.pid {
        Observed::Known(pid) => format!("PID {pid}"),
        Observed::Missing(reason) => format!("PID {}", reason.describe()),
    };
    crate::bounded(
        &format!("{pid} · {}", record.display_name.as_str()),
        MAX_SUBJECT_BYTES - '…'.len_utf8(),
    )
}

impl Alerts {
    /// Evaluates `rules` (1 to [`MAX_ALERT_RULES`]) on the timeline of
    /// `recording`.
    pub fn new(rules: Vec<Rule>, recording: Recording) -> Result<Self, RuleError> {
        if rules.is_empty() {
            return Err(RuleError::Empty);
        }
        if rules.len() > MAX_ALERT_RULES {
            return Err(RuleError::TooMany);
        }
        Ok(Self {
            evaluations: vec![Evaluation::NotYet; rules.len()],
            rules,
            recording,
            tracks: Vec::with_capacity(MAX_TRACKED),
            tracked_pids: Vec::with_capacity(MAX_TRACKED),
            alerts: VecDeque::with_capacity(MAX_ALERTS),
            next_alert: 1,
            interval_ms: 0,
            comparisons: 0,
            counters: AlertCounters::default(),
            paused: false,
        })
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn recording(&self) -> &Recording {
        &self.recording
    }

    /// The alerts kept, oldest first.
    pub fn alerts(&self) -> impl DoubleEndedIterator<Item = &Alert> + ExactSizeIterator {
        self.alerts.iter()
    }

    /// How the last scan was evaluated, per rule.
    pub fn evaluation(&self, rule: usize) -> Evaluation {
        self.evaluations[rule]
    }

    /// How many subjects are tracked now.
    pub fn tracked(&self) -> usize {
        self.tracks.len()
    }

    /// Threshold comparisons made since the start: at most
    /// [`MAX_ALERT_RULES`] per record and per host figure.
    pub fn evaluations(&self) -> u64 {
        self.comparisons
    }

    pub fn counters(&self) -> AlertCounters {
        self.counters
    }

    /// Whether the view is paused: nothing is evaluated until the next scan.
    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Evaluates every rule on one scan taken at `now` (on the recording's
    /// monotonic clock) with the sampling interval `interval`. Each record is
    /// its own subject under the key it carries.
    pub fn evaluate(&mut self, now: Duration, interval: Duration, scan: Scan<'_>) {
        match scan {
            Scan::Failed => {
                let (at, stale_after) = self.begin(now, interval);
                self.evaluations.fill(Evaluation::Failed);
                self.unknown_all(at, GapReason::CollectorError, stale_after);
                self.expire(at);
            }
            Scan::Read {
                host,
                records,
                departure,
            } => self.evaluate_keyed(
                now,
                interval,
                host,
                records
                    .iter()
                    .map(|record| (Cow::Borrowed(&record.key), record)),
                departure,
            ),
        }
    }

    /// Starts evaluating a scan taken at `now`: its offset and how long a
    /// subject may go unread before the span is stale.
    fn begin(&mut self, now: Duration, interval: Duration) -> (u64, u64) {
        let at = self.recording.offset_ms(now);
        // The longer of the interval in force at the previous scan and now.
        let interval_ms = millis(interval).max(self.interval_ms);
        self.interval_ms = millis(interval);
        self.paused = false;
        self.counters.scans += 1;
        for track in &mut self.tracks {
            track.seen = false;
        }
        (at, interval_ms.saturating_mul(STALE_AFTER_INTERVALS))
    }

    /// [`Self::evaluate`] of a scan that was read, with each record under
    /// the key `records` pairs it with: the view passes the key its
    /// projection anchored ([`crate::refresh`]), so a scan that briefly could
    /// not read the host, boot or PID namespace names the same instances,
    /// while a component that changed is still a different instance.
    pub fn evaluate_keyed<'r>(
        &mut self,
        now: Duration,
        interval: Duration,
        host: [Reading; 2],
        records: impl Iterator<Item = (Cow<'r, ProcessKey>, &'r ProcessRecord)>,
        departure: &dyn Fn(&ProcessKey) -> Departure,
    ) {
        let (at, stale_after) = self.begin(now, interval);
        let mut tallies = [Tally::default(); MAX_ALERT_RULES];
        let rule_count = self.rules.len();
        for (index, tally) in tallies.iter_mut().enumerate().take(rule_count) {
            let rule = self.rules[index];
            if rule.scope != Scope::Host {
                continue;
            }
            let reading = match rule.metric {
                Metric::Cpu => host[0],
                Metric::Memory => host[1],
            };
            self.comparisons += 1;
            let value = rule.value(reading);
            tally.count(value);
            self.observe(index, None, value, at, stale_after, tally);
        }
        if self.rules.iter().any(|rule| rule.scope == Scope::Process) {
            self.tracked_pids.clear();
            self.tracked_pids
                .extend(self.tracks.iter().filter_map(|track| track.subject.pid()));
            for (key, record) in records {
                let key = key.as_ref();
                let tracked = self.tracked_pids.contains(&key.pid);
                // Each figure is read at most once per record.
                let mut cpu = None;
                let mut memory = None;
                for (index, tally) in tallies.iter_mut().enumerate().take(rule_count) {
                    let rule = self.rules[index];
                    if rule.scope != Scope::Process {
                        continue;
                    }
                    let reading = match rule.metric {
                        Metric::Cpu => *cpu.get_or_insert_with(|| cpu_reading(&record.cpu)),
                        Metric::Memory => {
                            *memory.get_or_insert_with(|| resident_reading(&record.resident))
                        }
                    };
                    self.comparisons += 1;
                    let value = rule.value(reading);
                    tally.count(value);
                    let breach = rule.breached(value);
                    if !breach && !tracked {
                        continue;
                    }
                    self.observe(index, Some((key, record)), value, at, stale_after, tally);
                }
            }
        }
        // A tracked instance this scan did not list: an established
        // exit ends it, anything else is unknown.
        let mut index = 0;
        while index < self.tracks.len() {
            let track = &self.tracks[index];
            let Subject::Process(key) = &track.subject else {
                index += 1;
                continue;
            };
            if track.seen {
                index += 1;
                continue;
            }
            if departure(key).exited() {
                self.end(index, at, Ending::Exited);
                continue;
            }
            if self.unknown(index, at, GapReason::Unavailable, stale_after) {
                index += 1;
            }
        }
        for (index, evaluation) in self.evaluations.iter_mut().enumerate() {
            *evaluation = Evaluation::Read(tallies[index]);
        }
        self.expire(at);
    }

    /// The view was paused at `now`: every open alert is unknown (paused)
    /// and no pending breach survives it. A span no scan read before the
    /// pause is stale first (by the interval in force at the last scan), and
    /// an alert unknown for the limit by then ends here.
    pub fn pause(&mut self, now: Duration) {
        let at = self.recording.offset_ms(now);
        self.paused = true;
        self.evaluations.fill(Evaluation::Paused);
        let stale_after = self.interval_ms.saturating_mul(STALE_AFTER_INTERVALS);
        self.unknown_all(at, GapReason::Paused, stale_after);
        self.expire(at);
    }

    fn find(&self, rule: usize, key: Option<&ProcessKey>) -> Option<usize> {
        self.tracks
            .iter()
            .position(|track| track.rule == rule && track.subject.is(key))
    }

    /// One rule's read of one subject: a value, or the gap that says why
    /// there is none.
    fn observe(
        &mut self,
        rule: usize,
        record: Option<(&ProcessKey, &ProcessRecord)>,
        value: Result<u64, GapReason>,
        at: u64,
        stale_after: u64,
        tally: &mut Tally,
    ) {
        let settings = self.rules[rule];
        let breach = settings.breached(value);
        let Some(index) = self.find(rule, record.map(|(key, _)| key)) else {
            if let (true, Ok(units)) = (breach, value) {
                self.start(rule, record, units, at, tally);
            }
            return;
        };
        let track = &mut self.tracks[index];
        track.seen = true;
        let stale = at.saturating_sub(track.last_read) > stale_after;
        let stale_since = track.last_read.saturating_add(stale_after);
        track.last_read = at;
        let phase = track.phase;
        match phase {
            Phase::Pending { since } => match value {
                // Above at every read, with no span unread between them.
                Ok(units) if breach && !stale => {
                    if at - since >= settings.duration_ms {
                        self.fire(index, units, at, since);
                    }
                }
                // Above again after a span no scan read: it counts anew.
                Ok(units) if breach => {
                    self.tracks[index].phase = Phase::Pending { since: at };
                    if settings.duration_ms == 0 {
                        self.fire(index, units, at, at);
                    }
                }
                // Below, or unknown: no duration spans a gap.
                _ => {
                    self.tracks.swap_remove(index);
                }
            },
            Phase::Open { alert } => {
                if stale {
                    self.alert_unknown(alert, stale_since, GapReason::Stale);
                }
                // Unknown for the limit or longer, a stale span this read
                // discovered included: the alert ends as not read before
                // the read is taken, so it neither resumes nor resolves, and
                // a breach now is a new one that must last `for` again.
                if self.overdue(alert, at) {
                    self.end(index, at, Ending::NotRead);
                    if let (true, Ok(units)) = (breach, value) {
                        self.start(rule, record, units, at, tally);
                    }
                    return;
                }
                match value {
                    Err(reason) => self.alert_unknown(alert, at, reason),
                    Ok(units) if units <= settings.clear_level() => {
                        self.resolve(index, alert, units, at);
                    }
                    Ok(_) => self.alert_known(alert, at),
                }
            }
            Phase::Cooldown { until } => {
                if at >= until {
                    self.tracks.swap_remove(index);
                    if let (true, Ok(units)) = (breach, value) {
                        self.start(rule, record, units, at, tally);
                    }
                }
            }
        }
    }

    /// A new breach of `rule` by `record` (the host when `None`).
    fn start(
        &mut self,
        rule: usize,
        record: Option<(&ProcessKey, &ProcessRecord)>,
        units: u64,
        at: u64,
        tally: &mut Tally,
    ) {
        if self.tracks.len() >= MAX_TRACKED {
            tally.untracked = tally.untracked.saturating_add(1);
            self.counters.untracked += 1;
            return;
        }
        let (subject, name) = match record {
            None => (Subject::Host, "this host".to_string()),
            Some((key, record)) => (Subject::Process(key.clone()), subject_name(key, record)),
        };
        self.tracks.push(Track {
            rule,
            subject,
            name,
            phase: Phase::Pending { since: at },
            last_read: at,
            seen: true,
        });
        if self.rules[rule].duration_ms == 0 {
            self.fire(self.tracks.len() - 1, units, at, at);
        }
    }

    fn fire(&mut self, index: usize, units: u64, at: u64, since: u64) {
        if self.alerts.len() >= MAX_ALERTS {
            // The oldest closed alert goes; open ones never exceed
            // MAX_TRACKED, which is below MAX_ALERTS.
            match self.alerts.iter().position(|alert| !alert.state.is_open()) {
                Some(oldest) => {
                    self.alerts.remove(oldest);
                    self.counters.dropped += 1;
                }
                None => {
                    debug_assert!(false, "more open alerts than tracked subjects");
                    return;
                }
            }
        }
        let id = self.next_alert;
        self.next_alert += 1;
        let track = &mut self.tracks[index];
        track.phase = Phase::Open { alert: id };
        self.alerts.push_back(Alert {
            id,
            rule: track.rule,
            subject: track.subject.clone(),
            name: track.name.clone(),
            breached_since: since,
            fired_at: at,
            fired_value: units,
            state: AlertState::Firing,
            unknown_spans: 0,
            last_unknown: None,
        });
    }

    /// Whether an open alert has been unknown for [`UNKNOWN_LIMIT_MS`] or
    /// longer at `at`.
    fn overdue(&self, id: u64, at: u64) -> bool {
        self.alerts
            .iter()
            .rev()
            .find(|alert| alert.id == id)
            .is_some_and(|alert| match alert.state {
                AlertState::Unknown { since, .. } => at.saturating_sub(since) >= UNKNOWN_LIMIT_MS,
                _ => false,
            })
    }

    fn alert_mut(&mut self, id: u64) -> Option<&mut Alert> {
        self.alerts.iter_mut().rev().find(|alert| alert.id == id)
    }

    /// An open alert not read since `since`: the first reason stands.
    fn alert_unknown(&mut self, id: u64, since: u64, reason: GapReason) {
        if let Some(alert) = self.alert_mut(id) {
            if alert.state == AlertState::Firing {
                alert.state = AlertState::Unknown { since, reason };
            }
        }
    }

    /// Closes an unknown span at `at`, if one is open.
    fn close_unknown(alert: &mut Alert, at: u64) {
        if let AlertState::Unknown { since, reason } = alert.state {
            alert.unknown_spans = alert.unknown_spans.saturating_add(1);
            alert.last_unknown = Some((since, at, reason));
            alert.state = AlertState::Firing;
        }
    }

    /// Read above the clear level again.
    fn alert_known(&mut self, id: u64, at: u64) {
        if let Some(alert) = self.alert_mut(id) {
            Self::close_unknown(alert, at);
        }
    }

    fn resolve(&mut self, index: usize, id: u64, units: u64, at: u64) {
        if let Some(alert) = self.alert_mut(id) {
            Self::close_unknown(alert, at);
            alert.state = AlertState::Resolved { at, value: units };
        }
        let cooldown = self.rules[self.tracks[index].rule].cooldown_ms;
        if cooldown == 0 {
            self.tracks.swap_remove(index);
        } else {
            self.tracks[index].phase = Phase::Cooldown {
                until: at.saturating_add(cooldown),
            };
        }
    }

    /// Ends the subject at `index`: its open alert, if any, closes.
    fn end(&mut self, index: usize, at: u64, ending: Ending) {
        let track = self.tracks.swap_remove(index);
        if let Phase::Open { alert } = track.phase {
            if let Some(alert) = self.alert_mut(alert) {
                alert.state = AlertState::Ended { at, ending };
            }
        }
    }

    /// The subject at `index` was not read at `at` (a failed scan, a pause,
    /// a scan that did not list it). Returns whether it is still tracked.
    /// As in [`Self::observe`], a span of more than `stale_after` since the
    /// last scan that read it is a stale gap first, from its deadline, so a
    /// silence before this event is never lost and the unknown limit counts
    /// from it (verification round 2, V2-F1).
    fn unknown(&mut self, index: usize, at: u64, reason: GapReason, stale_after: u64) -> bool {
        let track = &mut self.tracks[index];
        let stale = at.saturating_sub(track.last_read) > stale_after;
        let stale_since = track.last_read.saturating_add(stale_after);
        track.last_read = at;
        match track.phase {
            Phase::Pending { .. } => {
                self.tracks.swap_remove(index);
                false
            }
            Phase::Open { alert } => {
                if stale {
                    self.alert_unknown(alert, stale_since, GapReason::Stale);
                }
                self.alert_unknown(alert, at, reason);
                true
            }
            Phase::Cooldown { .. } => true,
        }
    }

    fn unknown_all(&mut self, at: u64, reason: GapReason, stale_after: u64) {
        let mut index = 0;
        while index < self.tracks.len() {
            if self.unknown(index, at, reason, stale_after) {
                index += 1;
            }
        }
    }

    /// Drops finished cooldowns and ends alerts unknown for too long.
    fn expire(&mut self, at: u64) {
        let mut index = 0;
        while index < self.tracks.len() {
            match self.tracks[index].phase {
                Phase::Cooldown { until } if until <= at => {
                    self.tracks.swap_remove(index);
                    continue;
                }
                Phase::Open { alert } if self.overdue(alert, at) => {
                    self.end(index, at, Ending::NotRead);
                    continue;
                }
                _ => {}
            }
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::RecordingId;
    use crate::lastseen::{Exit, Unobserved};
    use crate::source::{
        BootId, CpuInterval, CpuUsage, CreationToken, DisplayName, HostId, Lineage, MissingReason,
        PidNamespaceId, SourceId, KIND_NOT_COLLECTED, STATE_NOT_COLLECTED,
    };
    use std::time::UNIX_EPOCH;

    const HOST: [Reading; 2] = [Reading::Sample(10.0), Reading::Sample(1024.0)];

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

    /// A record at `percent` of one CPU (whole percent) and `resident` bytes.
    fn record(key: &ProcessKey, percent: u64, resident: u64) -> ProcessRecord {
        ProcessRecord {
            state: STATE_NOT_COLLECTED,
            kind: KIND_NOT_COLLECTED,
            lineage: Lineage::NOT_COLLECTED,
            owner: Observed::Known(1000),
            key: key.clone(),
            display_name: DisplayName::from("worker").with_command(b"worker --token=SECRET"),
            resident: Observed::Known(resident),
            cpu: CpuUsage::Measured(CpuInterval {
                ticks: percent,
                ticks_per_second: 100,
                elapsed: Duration::from_secs(1),
            }),
        }
    }

    fn warming(key: &ProcessKey) -> ProcessRecord {
        ProcessRecord {
            cpu: CpuUsage::WarmingUp,
            resident: Observed::Missing(MissingReason::Denied),
            ..record(key, 0, 0)
        }
    }

    fn rules(texts: &[&str]) -> Alerts {
        Alerts::new(
            parse_rules(texts.iter().copied()).unwrap(),
            Recording::new(
                RecordingId::new(1),
                UNIX_EPOCH + Duration::from_secs(1_800_000_000),
                Duration::from_secs(100),
            ),
        )
        .unwrap()
    }

    fn at(seconds: u64) -> Duration {
        Duration::from_secs(100 + seconds)
    }

    const SECOND: Duration = Duration::from_secs(1);

    fn listed(_: &ProcessKey) -> Departure {
        Departure::NotObserved(Unobserved::Evicted)
    }

    fn exited(_: &ProcessKey) -> Departure {
        Departure::Exited(Exit::Unlisted)
    }

    fn scan(alerts: &mut Alerts, seconds: u64, records: &[ProcessRecord]) {
        alerts.evaluate(
            at(seconds),
            SECOND,
            Scan::Read {
                host: HOST,
                records,
                departure: &listed,
            },
        );
    }

    fn states(alerts: &Alerts) -> Vec<AlertState> {
        alerts.alerts().map(Alert::state).collect()
    }

    #[test]
    fn a_rule_is_parsed_into_numbers_and_described_from_them() {
        let rule =
            Rule::parse("scope=process,metric=cpu,above=80.5%,for=10s,hysteresis=5,cooldown=2min")
                .unwrap();
        assert_eq!(
            (rule.scope(), rule.metric(), rule.above(), rule.hysteresis()),
            (Scope::Process, Metric::Cpu, 805, 50)
        );
        assert_eq!((rule.duration_ms(), rule.cooldown_ms()), (10_000, 120_000));
        assert_eq!(
            rule.describe(),
            "process CPU share of one CPU above 80.5% for 10 s; resolves at or below 75.5%; cooldown 2 min"
        );
        let rule = Rule::parse("metric=memory,above=512MiB,scope=host").unwrap();
        assert_eq!(rule.above(), 512 << 20);
        assert_eq!(
            rule.describe(),
            "host memory used above 512 MiB for 0 s; resolves at or below 512 MiB; cooldown 0 s"
        );
        // Bounds, at and past each.
        assert!(Rule::parse("scope=host,metric=cpu,above=100").is_ok());
        assert_eq!(
            Rule::parse("scope=host,metric=cpu,above=100.1"),
            Err(RuleError::Threshold)
        );
        assert!(Rule::parse("scope=process,metric=cpu,above=102400").is_ok());
        assert_eq!(
            Rule::parse("scope=process,metric=cpu,above=102400.1"),
            Err(RuleError::Threshold)
        );
        assert_eq!(
            Rule::parse("scope=process,metric=cpu,above=0"),
            Err(RuleError::Threshold)
        );
        assert!(Rule::parse("scope=process,metric=memory,above=1024TiB").is_ok());
        assert_eq!(
            Rule::parse("scope=process,metric=memory,above=1025TiB"),
            Err(RuleError::Threshold)
        );
        assert!(Rule::parse("scope=host,metric=cpu,above=9,for=60min").is_ok());
        assert_eq!(
            Rule::parse("scope=host,metric=cpu,above=9,for=3601s"),
            Err(RuleError::Duration)
        );
        assert_eq!(
            Rule::parse("scope=host,metric=cpu,above=9,hysteresis=9"),
            Err(RuleError::Hysteresis)
        );
        assert!(Rule::parse("scope=host,metric=cpu,above=9,hysteresis=8.9").is_ok());
        let long = format!("scope=host,metric=cpu,above=9{}", ",for=1s".repeat(30));
        assert_eq!(Rule::parse(&long), Err(RuleError::TooLong));
    }

    #[test]
    fn no_rule_can_hold_text_that_runs() {
        for text in [
            "",
            "scope=process,metric=cpu,above=80;kill -9 1",
            "scope=process,metric=cpu,above=$(reboot)",
            "scope=process,metric=cpu,above=`id`",
            "scope=process,metric=cpu,above=80|sh",
            "scope=process,metric=cpu,above=80,exec=sh",
            "scope=process,metric=cpu,above=80,action=terminate",
            "scope=process,metric=cpu,above=80,webhook=http",
            "scope=process,metric=cpu,above=80,notify=1",
            "scope=process,metric=cpu,above=/bin/sh",
            "scope=process,metric=cpu,above=80 ",
            "scope=process,metric=cpu,above='80'",
            "scope=process,metric=cpu,above=80,above=81",
            "scope=process,metric=cpu,above=80,",
            "scope=process,metric=cpu,above==80",
            "scope=process,metric=cpu,above=8e1",
            "scope=process,metric=cpu,above=80.25",
            "scope=process,metric=memory,above=512",
            "scope=process,metric=memory,above=0.5GiB",
            "scope=process,metric=cpu,above=80,for=10",
            "scope=process,metric=cpu",
            "scope=thread,metric=cpu,above=1",
            "scope=process,metric=disk,above=1",
            "scope=process,metric=cpu,above=１",
            "scope=process,metric=cpu,above=80\n",
        ] {
            assert!(Rule::parse(text).is_err(), "{text:?} must be refused");
        }
        assert_eq!(
            Rule::parse("scope=host,metric=pressure,above=10"),
            Err(RuleError::Pressure)
        );
        assert!(RuleError::Pressure.to_string().contains("PX-057"));
        assert!(RuleError::Pressure.to_string().contains("PX-093-G01"));
        // Nine rules are refused, eight are not.
        let one = "scope=host,metric=cpu,above=50";
        assert_eq!(parse_rules([one; 8]).unwrap().len(), 8);
        assert_eq!(parse_rules([one; 9]), Err(RuleError::TooMany));
        // Every printable ASCII character outside the grammar's is refused.
        for byte in 0x20u8..0x7f {
            let allowed = byte.is_ascii_alphanumeric() || b"=,.%".contains(&byte);
            let text = format!("scope=host,metric=cpu,above=5{}", byte as char);
            let parsed = Rule::parse(&text);
            if !allowed {
                assert_eq!(parsed, Err(RuleError::Character), "{text:?}");
            }
        }
    }

    /// Randomized clauses: whatever parses re-describes from its fields
    /// alone, so its words never contain anything the argument held but
    /// the grammar's own tokens.
    #[test]
    fn whatever_parses_is_only_the_grammars_tokens() {
        let pieces = [
            "scope=host",
            "scope=process",
            "metric=cpu",
            "metric=memory",
            "above=5",
            "above=80.5%",
            "above=1GiB",
            "for=3s",
            "hysteresis=1",
            "hysteresis=1KiB",
            "cooldown=1min",
            "x=1",
            "above=",
            "for=1h",
            "scope=host;",
        ];
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut accepted = 0;
        for _ in 0..20_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let count = 1 + (state % 6) as usize;
            let text = (0..count)
                .map(|n| pieces[((state >> (8 * n)) % pieces.len() as u64) as usize])
                .collect::<Vec<_>>()
                .join(",");
            if let Ok(rule) = Rule::parse(&text) {
                accepted += 1;
                let words = rule.describe();
                assert!(
                    words
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b" .;%".contains(&b)),
                    "{words}"
                );
                assert!(!text.contains("x=") && !text.contains(';') && !text.contains("1h"));
            }
        }
        assert!(
            accepted > 50,
            "the generator reaches valid rules: {accepted}"
        );
    }

    #[test]
    fn duration_counts_consecutive_reads_above_and_fires_once() {
        let mut alerts = rules(&["scope=process,metric=cpu,above=50,for=3s"]);
        let worker = key(300, 1);
        for second in 0..3 {
            scan(&mut alerts, second, &[record(&worker, 60, 0)]);
            assert_eq!(alerts.alerts().len(), 0, "pending at {second} s");
        }
        scan(&mut alerts, 3, &[record(&worker, 60, 0)]);
        assert_eq!(states(&alerts), [AlertState::Firing]);
        let alert = alerts.alerts().next().unwrap();
        assert_eq!((alert.breached_since(), alert.fired_at()), (0, 3000));
        assert_eq!(alert.fired_value(), 600);
        assert_eq!(alert.name(), "PID 300 · worker", "never command text");
        // Still above: the same alert, no new one.
        scan(&mut alerts, 4, &[record(&worker, 90, 0)]);
        assert_eq!(alerts.alerts().len(), 1);
        // Exactly at the threshold is not above: a breach that dips there
        // starts again.
        let mut alerts = rules(&["scope=process,metric=cpu,above=50,for=2s"]);
        scan(&mut alerts, 0, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 1, &[record(&worker, 50, 0)]);
        scan(&mut alerts, 2, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 3, &[record(&worker, 60, 0)]);
        assert_eq!(alerts.alerts().len(), 0, "the dip restarted the duration");
        scan(&mut alerts, 4, &[record(&worker, 60, 0)]);
        assert_eq!(states(&alerts), [AlertState::Firing]);
        assert_eq!(alerts.alerts().next().unwrap().breached_since(), 2000);
    }

    #[test]
    fn hysteresis_keeps_firing_until_the_clear_level() {
        let mut alerts = rules(&["scope=process,metric=cpu,above=50,hysteresis=10"]);
        let worker = key(300, 1);
        scan(&mut alerts, 0, &[record(&worker, 51, 0)]);
        assert_eq!(
            states(&alerts),
            [AlertState::Firing],
            "for 0 s fires at once"
        );
        for (second, percent) in [(1, 50), (2, 45), (3, 41)] {
            scan(&mut alerts, second, &[record(&worker, percent, 0)]);
            assert_eq!(states(&alerts), [AlertState::Firing], "{percent}%");
        }
        scan(&mut alerts, 4, &[record(&worker, 40, 0)]);
        assert_eq!(
            states(&alerts),
            [AlertState::Resolved {
                at: 4000,
                value: 400
            }]
        );
        // Without cooldown a new breach is a new alert.
        scan(&mut alerts, 5, &[record(&worker, 51, 0)]);
        assert_eq!(alerts.alerts().len(), 2);
        assert_eq!(alerts.tracked(), 1);
    }

    /// Codex review of PR #147: an alert unknown for the limit or longer
    /// ends as not read at the recovering scan, before its reading is taken:
    /// it neither resumes nor resolves, and a breach then must last `for`
    /// again. A stale span the recovering scan discovers counts too; just
    /// inside the limit the alert resumes, its span counted.
    #[test]
    fn an_alert_unknown_past_the_limit_ends_before_a_recovered_read() {
        let worker = key(300, 1);
        let limit = UNKNOWN_LIMIT_MS / 1000;
        let firing = || {
            let mut alerts = rules(&["scope=process,metric=cpu,above=50,for=2s"]);
            for second in 0..=2 {
                scan(&mut alerts, second, &[record(&worker, 90, 0)]);
            }
            assert_eq!(states(&alerts), [AlertState::Firing]);
            alerts
        };
        // Resume path: unknown from 3 s, read above again at the limit.
        let mut alerts = firing();
        scan(&mut alerts, 3, &[warming(&worker)]);
        scan(&mut alerts, 3 + limit, &[record(&worker, 90, 0)]);
        let ended = AlertState::Ended {
            at: (3 + limit) * 1000,
            ending: Ending::NotRead,
        };
        assert_eq!(states(&alerts), [ended], "never resumed");
        assert_eq!(alerts.tracked(), 1, "a new breach, pending");
        scan(&mut alerts, 4 + limit, &[record(&worker, 90, 0)]);
        assert_eq!(alerts.alerts().len(), 1, "the duration is met again");
        scan(&mut alerts, 5 + limit, &[record(&worker, 90, 0)]);
        let new = alerts.alerts().last().unwrap();
        assert_eq!((new.id(), new.breached_since()), (2, (3 + limit) * 1000));
        // Resolve path: read below at the limit: ended, never resolved.
        let mut alerts = firing();
        scan(&mut alerts, 3, &[warming(&worker)]);
        scan(&mut alerts, 3 + limit, &[record(&worker, 10, 0)]);
        assert_eq!(states(&alerts), [ended]);
        assert_eq!(alerts.tracked(), 0);
        // Just inside the limit the same read resumes the alert.
        let mut alerts = firing();
        scan(&mut alerts, 3, &[warming(&worker)]);
        scan(&mut alerts, 2 + limit, &[record(&worker, 90, 0)]);
        assert_eq!(states(&alerts), [AlertState::Firing]);
        assert_eq!(alerts.alerts().next().unwrap().unknown_spans(), 1);
        // A stale span the recovering scan discovers: last read at 2 s,
        // stale from 5 s; at 5 s + the limit the alert ends, never resumes
        // or resolves, and one second earlier it resumes.
        for percent in [90, 10] {
            let mut alerts = firing();
            scan(&mut alerts, 5 + limit, &[record(&worker, percent, 0)]);
            assert_eq!(
                states(&alerts),
                [AlertState::Ended {
                    at: (5 + limit) * 1000,
                    ending: Ending::NotRead
                }],
                "{percent}% after a stale span at the limit"
            );
        }
        let mut alerts = firing();
        scan(&mut alerts, 4 + limit, &[record(&worker, 90, 0)]);
        assert_eq!(states(&alerts), [AlertState::Firing]);
        assert_eq!(
            alerts.alerts().next().unwrap().last_unknown(),
            Some((5000, (4 + limit) * 1000, GapReason::Stale))
        );
    }

    /// Verification round 2, V2-F1: a silence longer than the unknown limit
    /// whose first event is not a read (a failed scan, a pause, a scan that
    /// does not list the instance; for the host, a failed scan) is stale from
    /// its deadline, so the alert ends as not read at that event and the read
    /// after it never resumes it. Just under the limit it resumes.
    #[test]
    fn a_silence_before_a_gap_counts_toward_the_unknown_limit() {
        let worker = key(300, 1);
        let limit = UNKNOWN_LIMIT_MS / 1000;
        // Fires at 2 s; nothing read it until `event`; stale from 5 s.
        let run = |gap: usize, event: u64, read: u64| {
            let rule = if gap == 3 {
                "scope=host,metric=cpu,above=5"
            } else {
                "scope=process,metric=cpu,above=50"
            };
            let mut alerts = rules(&[rule]);
            scan(&mut alerts, 2, &[record(&worker, 90, 0)]);
            match gap {
                0 | 3 => alerts.evaluate(at(event), SECOND, Scan::Failed),
                1 => alerts.pause(at(event)),
                _ => scan(&mut alerts, event, &[]),
            }
            let after_gap = states(&alerts);
            scan(&mut alerts, read, &[record(&worker, 90, 0)]);
            (after_gap, alerts)
        };
        for gap in 0..4 {
            let event = limit + 10;
            let (after_gap, alerts) = run(gap, event, event + 1);
            let ended = AlertState::Ended {
                at: event * 1000,
                ending: Ending::NotRead,
            };
            assert_eq!(after_gap, [ended], "gap {gap}: ended at the event");
            let first = alerts.alerts().next().unwrap();
            assert_eq!(first.state(), ended, "gap {gap}: never resumed");
            // `for` is 0: the read is a new breach and a new alert.
            let new = alerts.alerts().last().unwrap();
            assert_eq!((new.id(), new.breached_since()), (2, (event + 1) * 1000));
            // Control: just under the limit the gap records the stale span
            // and the read resumes the same alert.
            let (after_gap, alerts) = run(gap, limit + 3, limit + 4);
            assert_eq!(
                after_gap,
                [AlertState::Unknown {
                    since: 5000,
                    reason: GapReason::Stale
                }],
                "gap {gap}: the silence is recorded, not restarted"
            );
            assert_eq!(states(&alerts), [AlertState::Firing], "gap {gap}");
            assert_eq!(
                alerts.alerts().next().unwrap().last_unknown(),
                Some((5000, (limit + 4) * 1000, GapReason::Stale))
            );
        }
    }

    /// Verification F1: a gap (a failed scan, a pause, an unlisted
    /// instance) never shortens a cooldown.
    #[test]
    fn a_gap_never_shortens_a_cooldown() {
        let mut alerts = rules(&["scope=process,metric=cpu,above=50,cooldown=5s"]);
        let worker = key(300, 1);
        scan(&mut alerts, 0, &[record(&worker, 90, 0)]);
        scan(&mut alerts, 1, &[record(&worker, 10, 0)]);
        assert!(matches!(
            states(&alerts)[..],
            [AlertState::Resolved { at: 1000, .. }]
        ));
        alerts.evaluate(at(2), SECOND, Scan::Failed);
        alerts.pause(at(3));
        scan(&mut alerts, 4, &[]);
        assert_eq!(alerts.tracked(), 1, "still cooling down");
        scan(&mut alerts, 5, &[record(&worker, 90, 0)]);
        assert_eq!(alerts.alerts().len(), 1, "5 s is inside the cooldown");
        scan(&mut alerts, 6, &[record(&worker, 90, 0)]);
        assert_eq!(alerts.alerts().len(), 2);
        assert_eq!(alerts.alerts().last().unwrap().fired_at(), 6000);
    }

    #[test]
    fn cooldown_ignores_breaches_until_it_ends() {
        let mut alerts = rules(&["scope=process,metric=cpu,above=50,for=1s,cooldown=5s"]);
        let worker = key(300, 1);
        scan(&mut alerts, 0, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 1, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 2, &[record(&worker, 10, 0)]);
        assert!(matches!(
            states(&alerts)[..],
            [AlertState::Resolved { at: 2000, .. }]
        ));
        // 3–6 s: above, but in cooldown until 7 s: nothing counts.
        for second in 3..7 {
            scan(&mut alerts, second, &[record(&worker, 90, 0)]);
        }
        assert_eq!(alerts.alerts().len(), 1);
        // 7 s: the cooldown is over, the breach starts now; 8 s: fires.
        scan(&mut alerts, 7, &[record(&worker, 90, 0)]);
        assert_eq!(alerts.alerts().len(), 1);
        scan(&mut alerts, 8, &[record(&worker, 90, 0)]);
        assert_eq!(alerts.alerts().len(), 2);
        assert_eq!(alerts.alerts().last().unwrap().breached_since(), 7000);
        // A cooldown whose subject is never read again ends on time.
        let mut alerts = rules(&["scope=host,metric=cpu,above=5,cooldown=3s"]);
        scan(&mut alerts, 0, &[]);
        alerts.evaluate(
            at(1),
            SECOND,
            Scan::Read {
                host: [Reading::Sample(1.0), Reading::Sample(1.0)],
                records: &[],
                departure: &listed,
            },
        );
        assert_eq!(alerts.tracked(), 1, "cooling down");
        alerts.evaluate(at(4), SECOND, Scan::Failed);
        assert_eq!(alerts.tracked(), 0);
    }

    #[test]
    fn no_alert_fires_during_an_unknown_gap() {
        let mut alerts = rules(&["scope=process,metric=cpu,above=50,for=3s"]);
        let worker = key(300, 1);
        scan(&mut alerts, 0, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 1, &[record(&worker, 60, 0)]);
        // Unread for a while: warming up, a failed scan, a pause, unlisted.
        scan(&mut alerts, 2, &[warming(&worker)]);
        assert_eq!(alerts.tracked(), 0, "the pending breach is dropped");
        scan(&mut alerts, 3, &[record(&worker, 60, 0)]);
        alerts.evaluate(at(4), SECOND, Scan::Failed);
        scan(&mut alerts, 5, &[record(&worker, 60, 0)]);
        alerts.pause(at(6));
        scan(&mut alerts, 7, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 8, &[]);
        scan(&mut alerts, 9, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 10, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 11, &[record(&worker, 60, 0)]);
        assert_eq!(
            alerts.alerts().len(),
            0,
            "no 3 s of reads above without a gap yet"
        );
        scan(&mut alerts, 12, &[record(&worker, 60, 0)]);
        assert_eq!(alerts.alerts().next().unwrap().breached_since(), 9000);
        // A span of more than three intervals no scan read is a gap too.
        let mut alerts = rules(&["scope=process,metric=cpu,above=50,for=5s"]);
        scan(&mut alerts, 0, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 4, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 5, &[record(&worker, 60, 0)]);
        assert_eq!(alerts.alerts().len(), 0, "0 s to 5 s spans a stale gap");
        for second in 6..9 {
            scan(&mut alerts, second, &[record(&worker, 60, 0)]);
        }
        assert_eq!(alerts.alerts().len(), 0);
        scan(&mut alerts, 9, &[record(&worker, 60, 0)]);
        assert_eq!(alerts.alerts().next().unwrap().breached_since(), 4000);
    }

    #[test]
    fn an_open_alert_is_unknown_across_a_gap_and_never_resolves_in_it() {
        let mut alerts = rules(&["scope=process,metric=cpu,above=50,hysteresis=20"]);
        let worker = key(300, 1);
        scan(&mut alerts, 0, &[record(&worker, 60, 0)]);
        scan(&mut alerts, 1, &[warming(&worker)]);
        assert_eq!(
            states(&alerts),
            [AlertState::Unknown {
                since: 1000,
                reason: GapReason::WarmingUp
            }]
        );
        alerts.evaluate(at(2), SECOND, Scan::Failed);
        alerts.pause(at(3));
        assert!(
            matches!(
                states(&alerts)[..],
                [AlertState::Unknown {
                    since: 1000,
                    reason: GapReason::WarmingUp
                }]
            ),
            "the first reason and start stand"
        );
        // Above the clear level again: firing, the span counted.
        scan(&mut alerts, 4, &[record(&worker, 40, 0)]);
        let alert = alerts.alerts().next().unwrap();
        assert_eq!(alert.state(), AlertState::Firing);
        assert_eq!(alert.unknown_spans(), 1);
        assert_eq!(
            alert.last_unknown(),
            Some((1000, 4000, GapReason::WarmingUp))
        );
        // A stale span is recorded at its deadline.
        scan(&mut alerts, 9, &[record(&worker, 60, 0)]);
        let alert = alerts.alerts().next().unwrap();
        assert_eq!(alert.last_unknown(), Some((7000, 9000, GapReason::Stale)));
        assert_eq!(alert.unknown_spans(), 2);
        // Unlisted without an established exit: unknown, then resolved by a read.
        scan(&mut alerts, 10, &[]);
        assert!(matches!(
            states(&alerts)[..],
            [AlertState::Unknown {
                since: 10_000,
                reason: GapReason::Unavailable
            }]
        ));
        scan(&mut alerts, 11, &[record(&worker, 30, 0)]);
        assert!(matches!(
            states(&alerts)[..],
            [AlertState::Resolved {
                at: 11_000,
                value: 300
            }]
        ));
    }

    #[test]
    fn a_pid_replacement_never_inherits_an_alert() {
        let mut alerts = rules(&["scope=process,metric=memory,above=1MiB,for=1s"]);
        let old = key(300, 1);
        let new = key(300, 2);
        scan(&mut alerts, 0, &[record(&old, 0, 2 << 20)]);
        scan(&mut alerts, 1, &[record(&old, 0, 2 << 20)]);
        assert_eq!(states(&alerts), [AlertState::Firing]);
        // PID 300 is now another instance, also above: its own breach, which
        // has not lasted 1 s; the old instance's exit ends its alert.
        alerts.evaluate(
            at(2),
            SECOND,
            Scan::Read {
                host: HOST,
                records: &[record(&new, 0, 2 << 20)],
                departure: &exited,
            },
        );
        assert_eq!(
            states(&alerts),
            [AlertState::Ended {
                at: 2000,
                ending: Ending::Exited
            }]
        );
        assert_eq!(alerts.tracked(), 1, "the newcomer is pending");
        scan(&mut alerts, 3, &[record(&new, 0, 2 << 20)]);
        let both: Vec<_> = alerts.alerts().map(|a| a.subject().clone()).collect();
        assert_eq!(both, [Subject::Process(old), Subject::Process(new.clone())]);
        assert_eq!(alerts.alerts().last().unwrap().breached_since(), 2000);
        // An alert unknown past the limit ends as not read, never as exited.
        let mut alerts = rules(&["scope=process,metric=memory,above=1MiB"]);
        scan(&mut alerts, 0, &[record(&new, 0, 2 << 20)]);
        scan(&mut alerts, 1, &[]);
        scan(&mut alerts, 1 + UNKNOWN_LIMIT_MS / 1000 - 1, &[]);
        assert!(states(&alerts)[0].is_open());
        scan(&mut alerts, 1 + UNKNOWN_LIMIT_MS / 1000, &[]);
        assert!(matches!(
            states(&alerts)[..],
            [AlertState::Ended {
                ending: Ending::NotRead,
                ..
            }]
        ));
        assert_eq!(alerts.tracked(), 0);
    }

    #[test]
    fn host_rules_read_the_host_summary_and_name_no_process() {
        let mut alerts = rules(&[
            "scope=host,metric=cpu,above=50",
            "scope=host,metric=memory,above=1KiB",
        ]);
        alerts.evaluate(
            at(0),
            SECOND,
            Scan::Read {
                host: [Reading::Sample(75.0), Reading::Gap(GapReason::Denied)],
                records: &[record(&key(300, 1), 99, 1 << 30)],
                departure: &listed,
            },
        );
        assert_eq!(states(&alerts), [AlertState::Firing]);
        assert_eq!(alerts.alerts().next().unwrap().subject(), &Subject::Host);
        assert_eq!(alerts.alerts().next().unwrap().name(), "this host");
        let Evaluation::Read(tally) = alerts.evaluation(1) else {
            panic!("read")
        };
        assert_eq!((tally.read, tally.unknown[2]), (0, 1), "denied is unknown");
    }

    #[test]
    fn tracking_and_alerts_stay_within_their_bounds() {
        let mut alerts = rules(&["scope=process,metric=cpu,above=50"]);
        let many: Vec<ProcessRecord> = (0..40)
            .map(|pid| record(&key(1000 + pid, 1), 90, 0))
            .collect();
        scan(&mut alerts, 0, &many);
        assert_eq!(alerts.tracked(), MAX_TRACKED);
        assert_eq!(alerts.alerts().len(), MAX_TRACKED);
        let Evaluation::Read(tally) = alerts.evaluation(0) else {
            panic!("read")
        };
        assert_eq!(tally.untracked, 40 - MAX_TRACKED as u32);
        assert_eq!(alerts.counters().untracked, 40 - MAX_TRACKED as u64);
        // All resolve, then others fire: the oldest closed alerts go first.
        for round in 1..=4u64 {
            let quiet: Vec<_> = many.iter().map(|r| record(&r.key, 0, 0)).collect();
            scan(&mut alerts, 2 * round - 1, &quiet);
            scan(&mut alerts, 2 * round, &many);
            assert!(alerts.alerts().len() <= MAX_ALERTS);
            assert!(alerts.tracked() <= MAX_TRACKED);
        }
        assert_eq!(alerts.alerts().len(), MAX_ALERTS);
        assert_eq!(
            alerts.counters().dropped,
            5 * MAX_TRACKED as u64 - MAX_ALERTS as u64
        );
        let ids: Vec<u64> = alerts.alerts().map(Alert::id).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]), "oldest first: {ids:?}");
        assert_eq!(
            alerts.alerts().filter(|a| a.state().is_open()).count(),
            MAX_TRACKED
        );
        // An open alert is never evicted, however old: the oldest closed
        // one goes instead.
        let mut alerts = rules(&["scope=process,metric=cpu,above=50"]);
        let steady = key(1, 1);
        scan(&mut alerts, 0, &[record(&steady, 90, 0)]);
        for round in 1..=30u64 {
            let other = key(100 + round as u32, 1);
            scan(
                &mut alerts,
                2 * round - 1,
                &[record(&steady, 90, 0), record(&other, 90, 0)],
            );
            scan(
                &mut alerts,
                2 * round,
                &[record(&steady, 90, 0), record(&other, 0, 0)],
            );
        }
        assert_eq!(alerts.alerts().len(), MAX_ALERTS);
        let oldest = alerts.alerts().next().unwrap();
        assert_eq!((oldest.id(), oldest.state()), (1, AlertState::Firing));
        assert_eq!(
            alerts.alerts().nth(1).unwrap().id(),
            31 - MAX_ALERTS as u64 + 2
        );
        let mut alerts = rules(&["scope=process,metric=cpu,above=50"]);
        // One comparison per rule and record, nothing more.
        let before = alerts.evaluations();
        scan(&mut alerts, 20, &many);
        assert_eq!(alerts.evaluations() - before, 40);
    }
}
