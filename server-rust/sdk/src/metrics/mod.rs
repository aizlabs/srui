//! Server side of the retained metrics-visualization profile `io.github.aizlabs.srui.metrics/1`
//! (PX-071 `docs/process-explorer/design/metrics-profile.md`; D1 §6.4, §6.5, §8, §11, §11.1, §12.1,
//! §13, §15, §18, §26).
//!
//! The profile is an optional extension in a session-assigned namespace (§6.4, §15). It needs no
//! registry entry, wire message or operation: every object below is an existing node, model, item
//! or value carrying references in that namespace.
//!
//! - [`check_registration`] is negotiation rule N1 (one major, optional only).
//! - [`validate`] holds rules S, G, D, T and U in the normative evaluation order (spec 10.3), as a
//!   [`TransactionCheck`] that runs beside the generic store apply.
//! - [`series`] is the bounded series store and writer: graphs with fixed slots, one item per read,
//!   gap items, exact retention, delete-then-insert replace, staleness, and the Standard Widget
//!   fallback rows (F1–F4). The semantic store's models are the only buffer; nothing is kept in a
//!   scalar value.
//! - [`format`] is the normative formatting of spec 8.3 and the F3/F4 cells.
//! - `admission` makes [`MetricsProfile`] a session [`crate::CommitValidator`] (PX-072-G01): every
//!   commit that touches the profile is replayed through [`TransactionCheck`] on one staging copy
//!   before it is journaled or broadcast, on every commit path (spec 10.2, §4 inv. 13, §12.1), and
//!   the session ledger advances only for admitted commits.

mod admission;
pub mod format;
pub mod series;
pub mod validate;

pub use format::{format_clock, format_duration, format_value, series_cell};
pub use series::{
    AxisSpec, CounterRate, GaugeReading, GaugeSpec, GraphIds, GraphSpec, MetricsProfile,
    MetricsTxn, Reading, Recorded, SeriesGraph, SeriesId, SeriesSpec,
};
pub use validate::{
    CheckError, IdIntervals, Replica, SessionLedger, TransactionCheck, MAX_LEDGER_INTERVALS,
};

use std::fmt;

use srui_semantic_tree::{CapabilitySet, Profile, PropertyRef, StoreError, TypeRef};

/// Canonical profile name, without the major version (spec 3.1, decision A1).
pub const METRICS_PROFILE_NAME: &str = "io.github.aizlabs.srui.metrics";
/// The one major version this SDK implements (spec 3.2 N3).
pub const METRICS_PROFILE_VERSION: u32 = 1;
/// Canonical profile URI (spec 3.1).
pub const METRICS_PROFILE_URI: &str = "io.github.aizlabs.srui.metrics/1";

/// Returns `io.github.aizlabs.srui.metrics/1`.
pub fn metrics_profile_v1() -> Profile {
    Profile::from_static(METRICS_PROFILE_NAME, METRICS_PROFILE_VERSION)
}

// ---------------------------------------------------------------------------------------------
// Limits (spec 7.1). Raising any of them is a new major version (N3).
// ---------------------------------------------------------------------------------------------

/// D1: descriptors per `SeriesSet`.
pub const MAX_SERIES_PER_GRAPH: usize = 18;
/// S3: `SampleSeries` slots per graph, fixed at creation.
pub const SLOTS_PER_GRAPH: usize = 18;
/// T6: items per `SampleSeries` at every operation boundary.
pub const MAX_SAMPLES_PER_SERIES: u64 = 900;
/// G1: smallest `window_ms`.
pub const MIN_WINDOW_MS: u64 = 1_000;
/// G1: largest `window_ms` (15 minutes).
pub const MAX_WINDOW_MS: u64 = 900_000;
/// D1/U1: smallest `interval_ms`.
pub const MIN_INTERVAL_MS: u64 = 50;
/// D1/U1: largest `interval_ms`.
pub const MAX_INTERVAL_MS: u64 = 300_000;
/// T1: sample offsets are below 2^40.
pub const MAX_OFFSET: u64 = 1 << 40;
/// T2: largest sample magnitude.
pub const MAX_ABS_VALUE: f64 = 1e18;
/// S4: `SeriesGraph` nodes created over a session's lifetime.
pub const MAX_GRAPHS_PER_SESSION: u32 = 16;
/// S4: live `Gauge` nodes.
pub const MAX_GAUGES: usize = 64;
/// G1: `label` bytes.
pub const MAX_LABEL_BYTES: usize = 64;
/// G1/A1: `value_description` bytes.
pub const MAX_SUMMARY_BYTES: usize = 512;
/// D1: `series_label` bytes.
pub const MAX_SERIES_LABEL_BYTES: usize = 32;
/// D1/U1: `subject_label` bytes.
pub const MAX_SUBJECT_LABEL_BYTES: usize = 64;
/// D1/U1: `denominator` bytes.
pub const MAX_DENOMINATOR_BYTES: usize = 64;
/// F2: fallback rows per series.
pub const MAX_FALLBACK_SAMPLES: usize = 60;
/// F3: fallback row bytes on the wire (`ModelItem` inside its operation's `items`).
pub const MAX_FALLBACK_ROW_BYTES: usize = 64;
/// F3: fallback row ids are below 2^35.
pub const MAX_FALLBACK_ROW_ID: u64 = 1 << 35;
/// F3: Series cell bytes.
pub const MAX_SERIES_CELL_BYTES: usize = 14;
/// F3: Time cell bytes.
pub const TIME_CELL_BYTES: usize = 8;
/// F3: Value cell bytes.
pub const MAX_VALUE_CELL_BYTES: usize = 17;
/// Staleness: no successful read for this many intervals (spec 5.2 code 7; dashboard.md §5).
pub const STALE_AFTER_INTERVALS: u64 = 3;
/// F1: the fallback `Table` columns.
pub const FALLBACK_COLUMNS: [&str; 3] = ["Series", "Time", "Value"];
/// F1: the fallback `Table` `accessible_description`.
pub const FALLBACK_DESCRIPTION: &str = "One row per sample, oldest first within each series. A gap row names its state and lasts until the next row of its series; error means collector error and unconfigured means none configured.";

/// Profile type local IDs (spec 4.1). Type and property local IDs are separate spaces.
pub mod types {
    /// `Gauge` node type.
    pub const GAUGE: u32 = 1;
    /// `SeriesGraph` node type.
    pub const SERIES_GRAPH: u32 = 2;
    /// `SeriesSet` model type.
    pub const SERIES_SET: u32 = 3;
    /// `SampleSeries` model type.
    pub const SAMPLE_SERIES: u32 = 4;
    /// `AxisSpec` small record type.
    pub const AXIS_SPEC: u32 = 5;
}

/// Profile property local IDs (spec 4.2).
pub mod props {
    pub const UNIT: u32 = 1;
    pub const METRIC_STATE: u32 = 2;
    pub const METRIC_VALUE: u32 = 3;
    pub const AXIS_INTENT: u32 = 4;
    pub const RANGE_MIN: u32 = 5;
    pub const RANGE_MAX: u32 = 6;
    pub const DENOMINATOR: u32 = 7;
    pub const SAMPLE_UNIX_MS: u32 = 8;
    pub const INTERVAL_MS: u32 = 9;
    pub const SUBJECT_KEY: u32 = 10;
    pub const SUBJECT_LABEL: u32 = 11;
    pub const EPOCH_UNIX_MS: u32 = 12;
    pub const WINDOW_MS: u32 = 13;
    pub const PRIMARY_AXIS: u32 = 14;
    pub const SECONDARY_AXIS: u32 = 15;
    pub const SAMPLE_MODELS: u32 = 16;
    pub const SERIES_KEY: u32 = 17;
    pub const SERIES_LABEL: u32 = 18;
    pub const SERIES_AXIS: u32 = 19;
    pub const SAMPLES_MODEL: u32 = 20;
    pub const SAMPLE_KIND: u32 = 21;
}

/// The session-assigned namespace of the profile (§6.4). Clients and servers never assume the
/// number; it is whatever registration returned (spec 3.2 N1, fixture 06).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MetricsNamespace(u32);

impl MetricsNamespace {
    /// Wraps a session-assigned, non-zero namespace number.
    ///
    /// # Panics
    ///
    /// Panics on 0: namespace 0 is the Standard Widget Profile (§6.4).
    pub fn new(namespace_id: u32) -> Self {
        assert_ne!(namespace_id, 0, "namespace 0 is the standard namespace");
        Self(namespace_id)
    }

    /// The namespace number.
    pub const fn id(self) -> u32 {
        self.0
    }

    /// A profile type reference.
    pub const fn ty(self, local_id: u32) -> TypeRef {
        TypeRef::new(self.0, local_id)
    }

    /// A profile property reference.
    pub const fn prop(self, local_id: u32) -> PropertyRef {
        PropertyRef::new(self.0, local_id)
    }

    /// `true` when the type is a profile type with the given local ID.
    pub fn is_type(self, type_ref: TypeRef, local_id: u32) -> bool {
        type_ref == self.ty(local_id)
    }
}

// ---------------------------------------------------------------------------------------------
// Closed token sets (spec 5.2, 5.4, 6)
// ---------------------------------------------------------------------------------------------

macro_rules! token_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $token:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum $name { $($variant),+ }

        impl $name {
            /// Every token, in specification order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The wire token.
            pub const fn token(self) -> &'static str {
                match self { $(Self::$variant => $token),+ }
            }

            /// Parses a wire token; an unknown token is `None`, never a guess.
            pub fn from_token(token: &str) -> Option<Self> {
                match token { $($token => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

token_enum!(
    /// Units (spec 5.4, D2/G2). Bits per second do not exist.
    Unit {
        Percent => "percent",
        Bytes => "bytes",
        BytesPerSecond => "bytes_per_second",
        OperationsPerSecond => "operations_per_second",
        PacketsPerSecond => "packets_per_second",
        Count => "count",
        Seconds => "seconds",
        Hertz => "hertz",
        DegreesCelsius => "degrees_celsius",
        Watts => "watts",
    }
);

token_enum!(
    /// `sample_kind` (spec 5.2).
    SampleKind {
        Instant => "instant",
        Interval => "interval",
    }
);

token_enum!(
    /// `series_axis` (spec 4.2, D2).
    SeriesAxis {
        Primary => "primary",
        Secondary => "secondary",
    }
);

token_enum!(
    /// `metric_state` of a `Gauge` (spec 6, U1).
    MetricState {
        Ok => "ok",
        WarmingUp => "warming_up",
        Unavailable => "unavailable",
        Denied => "denied",
        NotProvided => "not_provided",
        NoneConfigured => "none_configured",
        CollectorError => "collector_error",
        Stale => "stale",
        Paused => "paused",
    }
);

/// Axis intent tokens (spec 5.4, G2).
pub const AXIS_INTENTS: [&str; 3] = ["share", "zero_based", "signed"];

/// A gap reason: a `SampleSeries` item whose value is this uint64 code (spec 5.2, T2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GapReason {
    WarmingUp = 1,
    Unavailable = 2,
    Denied = 3,
    NotProvided = 4,
    NoneConfigured = 5,
    CollectorError = 6,
    Stale = 7,
    Paused = 8,
}

impl GapReason {
    /// Every reason, in code order.
    pub const ALL: [Self; 8] = [
        Self::WarmingUp,
        Self::Unavailable,
        Self::Denied,
        Self::NotProvided,
        Self::NoneConfigured,
        Self::CollectorError,
        Self::Stale,
        Self::Paused,
    ];

    /// The uint64 code carried as the item value.
    pub const fn code(self) -> u64 {
        self as u64
    }

    /// Parses a code; codes outside 1–8 are `None` (T2).
    pub fn from_code(code: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|reason| reason.code() == code)
    }

    /// The fallback word (spec 5.2 table, decision A6).
    pub const fn word(self) -> &'static str {
        match self {
            Self::WarmingUp => "warming up",
            Self::Unavailable => "unavailable",
            Self::Denied => "denied",
            Self::NotProvided => "not provided",
            Self::NoneConfigured => "unconfigured",
            Self::CollectorError => "error",
            Self::Stale => "stale",
            Self::Paused => "paused",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Rules and refusals (spec 10.1, 10.2)
// ---------------------------------------------------------------------------------------------

/// A rule ID of spec 10.1, reported as `metrics_profile_violation:<rule>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    N1,
    S1,
    S2,
    S3,
    S4,
    G1,
    G2,
    D1,
    D2,
    D3,
    D4,
    T1,
    T2,
    T3,
    T4,
    T5,
    T6,
    T7,
    U1,
    U2,
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// A refused profile rule (spec 10.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricsViolation {
    /// The first failing rule in the spec 10.3 order.
    pub rule: Rule,
    /// Human-readable detail; not part of the contract.
    pub detail: String,
}

impl MetricsViolation {
    pub(crate) fn new(rule: Rule, detail: impl Into<String>) -> Self {
        Self {
            rule,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for MetricsViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "metrics_profile_violation:{}: {}",
            self.rule, self.detail
        )
    }
}

impl std::error::Error for MetricsViolation {}

impl From<MetricsViolation> for StoreError {
    fn from(violation: MetricsViolation) -> Self {
        StoreError::OperationError(violation.to_string())
    }
}

/// Negotiation rule N1 at registration: the profile is optional only, and a session advertises at
/// most one major of it (spec 3.2, fixture 06 `server-advertises-two-majors`,
/// `server-requires-the-profile`).
///
/// Profiles with any other name are not this rule's concern and always pass. Re-registering the
/// same major passes, so registration stays idempotent.
pub fn check_registration(
    requested: &Profile,
    required: &CapabilitySet,
    optional: &CapabilitySet,
) -> Result<(), MetricsViolation> {
    if requested.name() != METRICS_PROFILE_NAME {
        return Ok(());
    }
    if let Some(existing) = required
        .iter()
        .find(|profile| profile.name() == METRICS_PROFILE_NAME)
    {
        return Err(MetricsViolation::new(
            Rule::N1,
            format!("{existing} is advertised as required; the metrics profile is optional only"),
        ));
    }
    if let Some(existing) = optional.iter().find(|profile| {
        profile.name() == METRICS_PROFILE_NAME && profile.version() != requested.version()
    }) {
        return Err(MetricsViolation::new(
            Rule::N1,
            format!("{existing} is already advertised; a session advertises one major of the metrics profile"),
        ));
    }
    Ok(())
}
