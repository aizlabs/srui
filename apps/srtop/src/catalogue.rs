//! The typed metric catalogue and its collection-cost policy (design §§6.5, 8,
//! 20.4, 26; PX-042).
//!
//! Every field srtop publishes is one [`MetricSpec`]: a stable [`MetricKey`],
//! the typed [`Unit`] of its stored value, the §6.5 value shape it is collected
//! as ([`RawType`]), the interface it is read from ([`Origin`]), how values of
//! several processes may be combined ([`Aggregation`]), its default
//! [`Formatter`] and [`DefaultSort`], what the reader needs to collect it
//! ([`Capability`]), how much it reveals ([`Sensitivity`]), what one read costs
//! ([`CollectionCost`]) and which [`RefreshTier`]s may collect it. The prose
//! half — label, source and interpretation — stays the
//! [`MetricDefinition`] PX-005 to PX-007 wrote, and the catalogue checks its
//! unit text against the typed unit, so the two halves cannot drift.
//!
//! [`Catalogue::new`] refuses a malformed or duplicate key and every unit the
//! rest of an entry cannot carry: a raw type, formatter, aggregation or sort
//! that does not fit the unit, or a definition whose unit text names another
//! unit. It also enforces the cost policy: an expensive field may never be
//! collected on every sample (no all-metric polling), only on demand for the
//! rows that are selected or visible ([`crate::on_demand`]).
//!
//! Availability is one vocabulary for every field ([`Availability`]): present,
//! warming up, permission denied, unsupported, stale and failed are distinct,
//! and none but present carries a quantity. The existing per-field states map
//! onto it here without changing a single published cell.
//!
//! The process list's columns are [`PROCESS_LIST`]: the table's headings and
//! every row's cells are both derived from it, so a heading cannot name a field
//! other than the one published beneath it.
//!
//! PX-094: the same entries declare each table column's `column_units` and
//! `column_sensitivities` (PX-094-G01): [`Unit::column_unit`] where the closed
//! unit set has an exact token, [`Sensitivity::column_sensitivity`] always.
use crate::metric::{self, MetricDefinition};
use crate::source::{
    CpuUsage, Figure, FigureGap, MissingReason, Observed, ProcessKey, ProcessRecord, SystemCpu,
};
use srui_sdk::{ColumnSensitivity, ColumnUnit, Value};
use std::collections::HashMap;
use std::fmt;

/// A metric's stable identifier: lowercase dotted segments such as
/// `process.resident_memory`. Never a display string, and never reused for a
/// different meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MetricKey(&'static str);

impl MetricKey {
    /// Longest key accepted, in bytes.
    pub const MAX_BYTES: usize = 64;

    pub const fn new(key: &'static str) -> Self {
        Self(key)
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }

    /// At least two non-empty dot-separated segments of `a-z`, `0-9` and `_`,
    /// each starting with a letter, and at most [`Self::MAX_BYTES`] bytes.
    pub fn is_well_formed(self) -> bool {
        let key = self.0;
        if key.is_empty() || key.len() > Self::MAX_BYTES || !key.contains('.') {
            return false;
        }
        key.split('.').all(|segment| {
            segment.starts_with(|first: char| first.is_ascii_lowercase())
                && segment.chars().all(|character| {
                    character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
                })
        })
    }
}

impl fmt::Display for MetricKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.pad(self.0)
    }
}

/// What one field describes: one process instance, or the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    Process,
    System,
    /// One block device (PX-055): a row of the disk table.
    Device,
    /// One network interface (PX-056): a row of the interface table.
    Interface,
}

/// The unit of a stored value. Its [`Self::describe`] text is exactly the
/// `unit` of the field's [`MetricDefinition`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    /// An identifier that is numeric but not a quantity.
    ProcessId,
    /// Untrusted, sanitized text.
    Text,
    Bytes,
    /// Tenths of a percent of one logical CPU (100% = one CPU).
    TenthsOfOneCpu,
    /// Tenths of a percent of the time of all logical CPUs (100% = the host).
    TenthsOfAllCpus,
    Seconds,
    /// Hundredths of a task, as the kernel prints a load average.
    HundredthsOfTask,
    /// A wall-clock instant: seconds since the Unix epoch, UTC.
    UnixSeconds,
    Processes,
    /// A transfer rate (PX-055).
    BytesPerSecond,
    /// Completed requests per second (PX-055).
    OperationsPerSecond,
    /// Tenths of a percent of a measured interval (PX-055).
    TenthsOfInterval,
    /// Requests in progress (PX-055).
    Requests,
    /// Packets per second (PX-056): a count of packets, never of bytes.
    PacketsPerSecond,
}

impl Unit {
    pub fn describe(self) -> &'static str {
        match self {
            Self::ProcessId => "process ID",
            Self::Text => "text",
            Self::Bytes => "bytes",
            Self::TenthsOfOneCpu => "tenths of a percent of one logical CPU",
            Self::TenthsOfAllCpus => "tenths of a percent of the time of all logical CPUs",
            Self::Seconds => "seconds",
            Self::HundredthsOfTask => "hundredths of a task",
            Self::UnixSeconds => "seconds since 1970-01-01 00:00:00 UTC",
            Self::Processes => "processes",
            Self::BytesPerSecond => "bytes per second",
            Self::OperationsPerSecond => "operations per second",
            Self::TenthsOfInterval => "tenths of a percent of the interval",
            Self::Requests => "requests",
            Self::PacketsPerSecond => "packets per second",
        }
    }

    /// The `column_units` token a column of this unit declares (PX-094), when
    /// the closed set has one that names it exactly: `none` for identifiers and
    /// text, `percent` for every tenths-of-a-percent share, `count` for tasks,
    /// processes and requests. An instant, an operation rate and a packet rate
    /// have none, so a table with such a column declares no units at all
    /// rather than a wrong one.
    pub fn column_unit(self) -> Option<ColumnUnit> {
        match self {
            Self::ProcessId | Self::Text => Some(ColumnUnit::None),
            Self::Bytes => Some(ColumnUnit::Bytes),
            Self::TenthsOfOneCpu | Self::TenthsOfAllCpus | Self::TenthsOfInterval => {
                Some(ColumnUnit::Percent)
            }
            Self::Seconds => Some(ColumnUnit::Seconds),
            Self::HundredthsOfTask | Self::Processes | Self::Requests => Some(ColumnUnit::Count),
            Self::BytesPerSecond => Some(ColumnUnit::BytesPerSecond),
            Self::UnixSeconds | Self::OperationsPerSecond | Self::PacketsPerSecond => None,
        }
    }

    /// Whether values in this unit are amounts that can be compared by size,
    /// added or averaged. An identifier, text and an instant are not.
    pub fn is_quantity(self) -> bool {
        !matches!(self, Self::ProcessId | Self::Text | Self::UnixSeconds)
    }

    /// The §6.5 value shapes a value in this unit may be collected as.
    pub fn carries(self, raw: RawType) -> bool {
        use RawType::*;
        matches!(
            (self, raw),
            (Self::ProcessId, UnsignedInteger)
                | (Self::Text, String)
                | (
                    Self::Bytes,
                    UnsignedInteger | UsedOfTotalRecord | HugePagePoolsRecord
                )
                | (Self::TenthsOfOneCpu, CpuTicksRecord)
                | (Self::TenthsOfAllCpus, SystemTicksRecord)
                | (Self::Seconds, UnsignedInteger)
                | (Self::HundredthsOfTask, UnsignedInteger | LoadAveragesRecord)
                | (Self::UnixSeconds, WallClock)
                | (Self::Processes, UnsignedInteger)
                | (
                    Self::BytesPerSecond | Self::OperationsPerSecond | Self::TenthsOfInterval,
                    DiskIntervalRecord
                )
                | (Self::Requests, UnsignedInteger)
                | (
                    Self::BytesPerSecond | Self::PacketsPerSecond,
                    NetIntervalRecord
                )
        )
    }
}

/// The shape a value is collected and stored as, from the small typed value
/// set of §6.5: an unsigned integer, a string, or a small typed record. A
/// value is stored exactly and becomes text only through its [`Formatter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RawType {
    UnsignedInteger,
    String,
    /// [`crate::source::CpuInterval`]: ticks, tick rate and monotonic elapsed time.
    CpuTicksRecord,
    /// [`crate::source::SystemCpuInterval`]: busy and total ticks of all CPUs.
    SystemTicksRecord,
    /// A used part and its total, both in the unit: memory or swap.
    UsedOfTotalRecord,
    /// [`crate::source::LoadAverages`]: three averages in hundredths.
    LoadAveragesRecord,
    /// [`crate::source::SnapshotTime`].
    WallClock,
    /// [`crate::source::HugePages`]: per page size, the pages in the pool and
    /// the free, reserved and surplus ones (PX-054).
    HugePagePoolsRecord,
    /// [`crate::source::DiskInterval`]: one device's counter differences and
    /// the monotonic time between its two reads (PX-055).
    DiskIntervalRecord,
    /// [`crate::source::NetInterval`]: one interface's byte and packet
    /// counter differences and the monotonic time between its two reads
    /// (PX-056).
    NetIntervalRecord,
}

/// The interface a field is read from. The definition's `source` text states
/// the exact fields; this is its machine-readable class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// The numeric entries the scan listed in the scanned root.
    ScanListing,
    /// `/proc/<pid>/stat`.
    ProcPidStat,
    /// `/proc/<pid>/statm`.
    ProcPidStatm,
    /// `/proc/stat`.
    ProcStat,
    /// `/proc/meminfo`.
    ProcMeminfo,
    /// `/proc/uptime`.
    ProcUptime,
    /// `/proc/loadavg`.
    ProcLoadavg,
    /// `/sys/kernel/mm/hugepages`, one directory per page size, or the
    /// default-size pool of `/proc/meminfo` where it does not exist (PX-054).
    SysHugepages,
    /// `/proc/diskstats` (PX-055).
    ProcDiskstats,
    /// `/sys/class/block/<name>`, one entry per block device (PX-055).
    SysClassBlock,
    /// `/proc/net/dev` (PX-056).
    ProcNetDev,
    /// `/sys/class/net/<name>`, one entry per network interface (PX-056).
    SysClassNet,
    /// The collecting server's own wall clock.
    ServerClock,
    /// A deterministic test source; never an OS claim.
    Fixture,
}

/// How values of the same field over several processes may be combined, for a
/// later group, tree or total. Only a quantity can be combined at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Aggregation {
    /// Not combinable: an identifier, text, an instant, or a host-wide figure
    /// that already describes the whole host.
    None,
    /// The sum is meaningful (CPU time shares, process counts).
    Sum,
    /// A quantity whose sum overstates the total, because the same resource is
    /// counted once per process (shared resident pages): a total may only be
    /// shown as an upper bound, never as the host's use.
    NonAdditive,
}

/// The default text form of a value. Each formatter accepts exactly one unit
/// and one raw type, and is the one function that turns them into text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Formatter {
    /// Decimal digits ([`Value::UnsignedInt`]).
    ProcessId,
    /// The sanitized text as published.
    SanitizedText,
    /// [`metric::format_iec_bytes`]: IEC multiples, truncated.
    IecBytes,
    /// IEC used of total and a truncated share, as the summary prints them.
    IecBytesUsedOfTotal,
    /// [`metric::cpu_cell`]: tenths of one CPU, truncated.
    ShareOfOneCpu,
    /// [`metric::format_cpu_tenths`] of all CPUs, as the summary prints it.
    ShareOfAllCpus,
    /// [`metric::format_uptime`]: whole minutes, truncated.
    Uptime,
    /// [`metric::format_hundredths`], three times.
    LoadAverages,
    /// [`metric::format_utc`]: UTC to the second, truncated.
    UtcTime,
    /// A decimal count.
    Count,
    /// [`metric::format_iec_bytes`] of an unsigned integer collected on demand;
    /// the same text as [`Self::IecBytes`].
    OnDemandBytes,
    /// Per page size, the page counts and the pool's bytes, as
    /// [`crate::hostmem`] words them (PX-054).
    HugePagePools,
    /// [`crate::diskio::bytes_rate_text`]: IEC multiples per second, truncated.
    IecBytesPerSecond,
    /// [`crate::diskio::operations_rate_text`]: per second, to a tenth.
    OperationsPerSecond,
    /// [`crate::diskio::busy_text`]: a share of the interval, to a tenth.
    ShareOfInterval,
    /// A decimal count of requests.
    RequestCount,
    /// [`crate::netio::bytes_rate_text`]: IEC multiples per second, truncated
    /// (PX-056).
    NetBytesPerSecond,
    /// [`crate::netio::packets_rate_text`]: packets per second, to a tenth
    /// (PX-056).
    PacketsPerSecond,
}

impl Formatter {
    /// The one unit and raw type this formatter accepts.
    pub fn accepts(self) -> (Unit, RawType) {
        match self {
            Self::ProcessId => (Unit::ProcessId, RawType::UnsignedInteger),
            Self::SanitizedText => (Unit::Text, RawType::String),
            Self::IecBytes | Self::OnDemandBytes => (Unit::Bytes, RawType::UnsignedInteger),
            Self::IecBytesUsedOfTotal => (Unit::Bytes, RawType::UsedOfTotalRecord),
            Self::ShareOfOneCpu => (Unit::TenthsOfOneCpu, RawType::CpuTicksRecord),
            Self::ShareOfAllCpus => (Unit::TenthsOfAllCpus, RawType::SystemTicksRecord),
            Self::Uptime => (Unit::Seconds, RawType::UnsignedInteger),
            Self::LoadAverages => (Unit::HundredthsOfTask, RawType::LoadAveragesRecord),
            Self::UtcTime => (Unit::UnixSeconds, RawType::WallClock),
            Self::Count => (Unit::Processes, RawType::UnsignedInteger),
            Self::HugePagePools => (Unit::Bytes, RawType::HugePagePoolsRecord),
            Self::IecBytesPerSecond => (Unit::BytesPerSecond, RawType::DiskIntervalRecord),
            Self::OperationsPerSecond => (Unit::OperationsPerSecond, RawType::DiskIntervalRecord),
            Self::ShareOfInterval => (Unit::TenthsOfInterval, RawType::DiskIntervalRecord),
            Self::RequestCount => (Unit::Requests, RawType::UnsignedInteger),
            Self::NetBytesPerSecond => (Unit::BytesPerSecond, RawType::NetIntervalRecord),
            Self::PacketsPerSecond => (Unit::PacketsPerSecond, RawType::NetIntervalRecord),
        }
    }
}

/// How a column of this field sorts by default (applied by PX-009, which owns
/// sorting; the catalogue only states the typed order).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortKey {
    /// By the stored integer, never by its text: `9 B` sorts below `1.0 KiB`.
    Numeric,
    /// By the sanitized text.
    Lexical,
    /// By the instant.
    Chronological,
    /// One value per host: there is nothing to order.
    Unsorted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Ascending,
    Descending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DefaultSort {
    pub key: SortKey,
    pub direction: SortDirection,
}

impl DefaultSort {
    pub const fn new(key: SortKey, direction: SortDirection) -> Self {
        Self { key, direction }
    }

    /// Whether this order is defined for values in `unit`.
    pub fn fits(self, unit: Unit) -> bool {
        match self.key {
            SortKey::Numeric => unit.is_quantity() || unit == Unit::ProcessId,
            SortKey::Lexical => unit == Unit::Text,
            SortKey::Chronological => unit == Unit::UnixSeconds,
            SortKey::Unsorted => true,
        }
    }
}

/// What the reader needs to collect a field. srtop never acquires a
/// capability: a field the reader cannot collect is
/// [`Availability::PermissionDenied`], never zero and never escalated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    /// Any unprivileged reader of the scanned procfs. A per-record denial
    /// (`hidepid`, a mode-0 file) is still possible and reported as such.
    Unprivileged,
    /// The target's own user, or `CAP_SYS_PTRACE` over it: the class of
    /// `/proc/<pid>/` files gated by ptrace access mode checks (K1).
    SameUserOrPtrace,
}

/// How much a field reveals, for later privacy and export policy (PX-087).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sensitivity {
    /// A host-wide figure.
    Host,
    /// Metadata about one process that any reader of the procfs can see.
    ProcessMetadata,
    /// Content a process owns (arguments, environment, open paths): never
    /// collected without explicit demand.
    ProcessContent,
}

impl Sensitivity {
    /// How a column of this sensitivity is declared in `column_sensitivities`
    /// (PX-094): process content is `sensitive`, so a client export redacts it
    /// unless the user includes it; a host figure and the process metadata
    /// any procfs reader sees are `public`.
    pub fn column_sensitivity(self) -> ColumnSensitivity {
        match self {
            Self::Host | Self::ProcessMetadata => ColumnSensitivity::Public,
            Self::ProcessContent => ColumnSensitivity::Sensitive,
        }
    }
}

/// The `column_sensitivities` of a table whose columns publish `definitions`,
/// in order (PX-094): each one's catalogued sensitivity, and `sensitive` for a
/// definition the built-in catalogue does not hold, so an uncatalogued column
/// is never declared public.
pub fn declared_sensitivities(definitions: &[MetricDefinition]) -> Vec<ColumnSensitivity> {
    definitions
        .iter()
        .map(|definition| {
            BUILTIN
                .into_iter()
                .find(|spec| spec.definition.id == definition.id)
                .map_or(ColumnSensitivity::Sensitive, |spec| {
                    spec.sensitivity.column_sensitivity()
                })
        })
        .collect()
}

/// The `column_units` the dashboard window's table of `definitions`
/// declares (PX-073-G15, second round): each column's catalogued token
/// ([`Unit::column_unit`]) and `none` where the closed set has no exact one
/// (an operation or a packet rate), never a near miss such as `hertz`.
pub fn window_units(definitions: &[MetricDefinition]) -> Vec<srui_sdk::ColumnUnit> {
    definitions
        .iter()
        .map(|definition| {
            BUILTIN
                .into_iter()
                .find(|spec| spec.definition.id == definition.id)
                .and_then(|spec| spec.unit.column_unit())
                .unwrap_or(srui_sdk::ColumnUnit::None)
        })
        .collect()
}

/// What one collection of a field costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CollectionCost {
    /// Read with the scan, from a file it already opens or one more small read.
    Cheap,
    /// Large, slow or blocking per process (a walk of `smaps`, a descriptor
    /// table): collected only on demand, off the sample loop.
    Expensive,
}

/// When a field may be collected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefreshTier {
    /// With every sample, inside the atomic snapshot of the process list.
    EverySample,
    /// Only for the selected or visible rows that ask for it, off the sample
    /// loop, each value carrying its own source time ([`crate::on_demand`]).
    OnDemand,
}

/// One catalogued field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetricSpec {
    pub definition: MetricDefinition,
    pub scope: Scope,
    pub unit: Unit,
    pub raw: RawType,
    pub origin: Origin,
    pub aggregation: Aggregation,
    pub formatter: Formatter,
    pub sort: DefaultSort,
    pub capability: Capability,
    pub sensitivity: Sensitivity,
    pub cost: CollectionCost,
    pub tiers: &'static [RefreshTier],
}

impl MetricSpec {
    pub fn key(&self) -> MetricKey {
        MetricKey(self.definition.id)
    }

    pub fn supports(&self, tier: RefreshTier) -> bool {
        self.tiers.contains(&tier)
    }

    /// Every rule one entry must satisfy on its own.
    fn check(&self) -> Result<(), CatalogueError> {
        let key = self.key();
        if !key.is_well_formed() {
            return Err(CatalogueError::MalformedKey(key.as_str()));
        }
        let incompatible = |conflict| {
            Err(CatalogueError::IncompatibleUnit {
                key,
                unit: self.unit,
                conflict,
            })
        };
        if self.definition.unit != self.unit.describe() {
            return incompatible(UnitConflict::Definition(self.definition.unit));
        }
        if !self.unit.carries(self.raw) {
            return incompatible(UnitConflict::RawType(self.raw));
        }
        if self.formatter.accepts() != (self.unit, self.raw) {
            return incompatible(UnitConflict::Formatter(self.formatter));
        }
        if self.aggregation != Aggregation::None && !self.unit.is_quantity() {
            return incompatible(UnitConflict::Aggregation(self.aggregation));
        }
        if !self.sort.fits(self.unit) {
            return incompatible(UnitConflict::Sort(self.sort.key));
        }
        let tier_policy = |reason| Err(CatalogueError::TierPolicy { key, reason });
        if self.tiers.is_empty() {
            return tier_policy("supports no refresh tier, so it could never be collected");
        }
        if self.tiers.len() == 2 && self.tiers[0] == self.tiers[1] {
            return tier_policy("names the same refresh tier twice");
        }
        if self.tiers.len() > 2 {
            return tier_policy("names more refresh tiers than exist");
        }
        if self.cost == CollectionCost::Expensive && self.supports(RefreshTier::EverySample) {
            return tier_policy("is expensive and may only be collected on demand");
        }
        if self.sensitivity == Sensitivity::ProcessContent
            && self.supports(RefreshTier::EverySample)
        {
            return tier_policy("is process content and may only be collected on demand");
        }
        if self.scope == Scope::System && self.supports(RefreshTier::OnDemand) {
            return tier_policy("is host-wide and has no row to be demanded for");
        }
        Ok(())
    }
}

/// The part of an entry that does not fit its unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitConflict {
    /// The definition's unit text names another unit.
    Definition(&'static str),
    RawType(RawType),
    Formatter(Formatter),
    Aggregation(Aggregation),
    Sort(SortKey),
}

/// Why a set of entries is not a catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogueError {
    MalformedKey(&'static str),
    DuplicateKey(MetricKey),
    IncompatibleUnit {
        key: MetricKey,
        unit: Unit,
        conflict: UnitConflict,
    },
    TierPolicy {
        key: MetricKey,
        reason: &'static str,
    },
    TooManyEntries(usize),
}

impl fmt::Display for CatalogueError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MalformedKey(key) => write!(formatter, "malformed metric key {key:?}"),
            Self::DuplicateKey(key) => write!(formatter, "duplicate metric key {key}"),
            Self::IncompatibleUnit {
                key,
                unit,
                conflict,
            } => write!(
                formatter,
                "{key}: unit {:?} is incompatible with {conflict:?}",
                unit.describe()
            ),
            Self::TierPolicy { key, reason } => write!(formatter, "{key} {reason}"),
            Self::TooManyEntries(count) => write!(
                formatter,
                "{count} entries exceed the catalogue bound of {}",
                Catalogue::MAX_ENTRIES
            ),
        }
    }
}

impl std::error::Error for CatalogueError {}

/// A validated set of [`MetricSpec`]s with unique keys.
#[derive(Debug, Clone)]
pub struct Catalogue {
    specs: Vec<MetricSpec>,
    index: HashMap<MetricKey, usize>,
}

impl Catalogue {
    /// Most entries one catalogue may hold: far above the field families the
    /// plan names, and a bound on what a later dynamic source can register.
    pub const MAX_ENTRIES: usize = 512;

    /// Validates every entry and refuses the first that breaks a rule.
    pub fn new(specs: impl IntoIterator<Item = MetricSpec>) -> Result<Self, CatalogueError> {
        let mut catalogue = Self {
            specs: Vec::new(),
            index: HashMap::new(),
        };
        for spec in specs {
            if catalogue.specs.len() == Self::MAX_ENTRIES {
                return Err(CatalogueError::TooManyEntries(Self::MAX_ENTRIES + 1));
            }
            spec.check()?;
            let key = spec.key();
            if catalogue.index.contains_key(&key) {
                return Err(CatalogueError::DuplicateKey(key));
            }
            catalogue.index.insert(key, catalogue.specs.len());
            catalogue.specs.push(spec);
        }
        Ok(catalogue)
    }

    /// The fields srtop publishes today.
    pub fn builtin() -> Result<Self, CatalogueError> {
        Self::new(BUILTIN)
    }

    pub fn get(&self, key: MetricKey) -> Option<&MetricSpec> {
        self.index.get(&key).map(|&position| &self.specs[position])
    }

    pub fn specs(&self) -> &[MetricSpec] {
        &self.specs
    }

    /// The fields of `scope` collected with every sample, in catalogue order.
    pub fn every_sample(&self, scope: Scope) -> impl Iterator<Item = &MetricSpec> {
        self.specs
            .iter()
            .filter(move |spec| spec.scope == scope && spec.supports(RefreshTier::EverySample))
    }
}

const EVERY_SAMPLE: &[RefreshTier] = &[RefreshTier::EverySample];

const fn process_field(
    definition: MetricDefinition,
    unit: Unit,
    raw: RawType,
    origin: Origin,
    aggregation: Aggregation,
    formatter: Formatter,
    sort: DefaultSort,
) -> MetricSpec {
    MetricSpec {
        definition,
        scope: Scope::Process,
        unit,
        raw,
        origin,
        aggregation,
        formatter,
        sort,
        capability: Capability::Unprivileged,
        sensitivity: Sensitivity::ProcessMetadata,
        cost: CollectionCost::Cheap,
        tiers: EVERY_SAMPLE,
    }
}

const fn system_field(
    definition: MetricDefinition,
    unit: Unit,
    raw: RawType,
    origin: Origin,
    formatter: Formatter,
) -> MetricSpec {
    MetricSpec {
        definition,
        scope: Scope::System,
        unit,
        raw,
        origin,
        aggregation: Aggregation::None,
        formatter,
        sort: DefaultSort::new(SortKey::Unsorted, SortDirection::Ascending),
        capability: Capability::Unprivileged,
        sensitivity: Sensitivity::Host,
        cost: CollectionCost::Cheap,
        tiers: EVERY_SAMPLE,
    }
}

/// A host memory figure of the memory detail (PX-054): bytes read from
/// `meminfo` with every sample.
const fn memory_field(definition: MetricDefinition) -> MetricSpec {
    system_field(
        definition,
        Unit::Bytes,
        RawType::UnsignedInteger,
        Origin::ProcMeminfo,
        Formatter::IecBytes,
    )
}

/// A column of the disk table (PX-055): one block device's field, read with
/// every sample, from `diskstats` or its sysfs entry.
const fn device_field(
    definition: MetricDefinition,
    unit: Unit,
    raw: RawType,
    origin: Origin,
    aggregation: Aggregation,
    formatter: Formatter,
    sort: DefaultSort,
) -> MetricSpec {
    MetricSpec {
        definition,
        scope: Scope::Device,
        unit,
        raw,
        origin,
        aggregation,
        formatter,
        sort,
        capability: Capability::Unprivileged,
        sensitivity: Sensitivity::Host,
        cost: CollectionCost::Cheap,
        tiers: EVERY_SAMPLE,
    }
}

/// A text column of the disk table (PX-055).
const fn device_text(definition: MetricDefinition, origin: Origin) -> MetricSpec {
    device_field(
        definition,
        Unit::Text,
        RawType::String,
        origin,
        Aggregation::None,
        Formatter::SanitizedText,
        DefaultSort::new(SortKey::Lexical, SortDirection::Ascending),
    )
}

/// A rate column of the disk table (PX-055): a difference of two reads of
/// one device. The host total sums it over the devices it adds.
const fn device_rate(definition: MetricDefinition, unit: Unit, formatter: Formatter) -> MetricSpec {
    device_field(
        definition,
        unit,
        RawType::DiskIntervalRecord,
        Origin::ProcDiskstats,
        Aggregation::Sum,
        formatter,
        DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
    )
}

/// A column of the interface table (PX-056): one network interface's field,
/// read with every sample, from `/proc/net/dev` or its sysfs entry.
const fn interface_field(
    definition: MetricDefinition,
    unit: Unit,
    raw: RawType,
    origin: Origin,
    aggregation: Aggregation,
    formatter: Formatter,
    sort: DefaultSort,
) -> MetricSpec {
    MetricSpec {
        scope: Scope::Interface,
        ..device_field(definition, unit, raw, origin, aggregation, formatter, sort)
    }
}

/// A text column of the interface table (PX-056).
const fn interface_text(definition: MetricDefinition, origin: Origin) -> MetricSpec {
    interface_field(
        definition,
        Unit::Text,
        RawType::String,
        origin,
        Aggregation::None,
        Formatter::SanitizedText,
        DefaultSort::new(SortKey::Lexical, SortDirection::Ascending),
    )
}

/// A rate column of the interface table (PX-056): a difference of two reads
/// of one interface. The host total sums it over the interfaces it adds.
const fn interface_rate(
    definition: MetricDefinition,
    unit: Unit,
    formatter: Formatter,
) -> MetricSpec {
    interface_field(
        definition,
        unit,
        RawType::NetIntervalRecord,
        Origin::ProcNetDev,
        Aggregation::Sum,
        formatter,
        DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
    )
}

/// A byte total column of the interface table (PX-056).
const fn interface_total(definition: MetricDefinition) -> MetricSpec {
    interface_field(
        definition,
        Unit::Bytes,
        RawType::UnsignedInteger,
        Origin::ProcNetDev,
        Aggregation::Sum,
        Formatter::IecBytes,
        DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
    )
}

/// Every field srtop publishes today, each cheap and collected with every
/// sample: the four process columns (PX-002, PX-005, PX-006), the seven
/// system-summary figures (PX-007), the ten of the host memory detail
/// (PX-054), the fifteen columns of the disk table and four figures of the
/// host disk total (PX-055), and the eleven columns of the interface table
/// and four figures of the host network total (PX-056), which are appended
/// so that no earlier entry moves.
pub const BUILTIN: [MetricSpec; 55] = [
    process_field(
        metric::PROCESS_ID,
        Unit::ProcessId,
        RawType::UnsignedInteger,
        Origin::ScanListing,
        Aggregation::None,
        Formatter::ProcessId,
        DefaultSort::new(SortKey::Numeric, SortDirection::Ascending),
    ),
    process_field(
        metric::PROCESS_NAME,
        Unit::Text,
        RawType::String,
        Origin::ProcPidStat,
        Aggregation::None,
        Formatter::SanitizedText,
        DefaultSort::new(SortKey::Lexical, SortDirection::Ascending),
    ),
    process_field(
        metric::RESIDENT_MEMORY,
        Unit::Bytes,
        RawType::UnsignedInteger,
        Origin::ProcPidStatm,
        Aggregation::NonAdditive,
        Formatter::IecBytes,
        DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
    ),
    process_field(
        metric::CPU_USAGE,
        Unit::TenthsOfOneCpu,
        RawType::CpuTicksRecord,
        Origin::ProcPidStat,
        Aggregation::Sum,
        Formatter::ShareOfOneCpu,
        DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
    ),
    system_field(
        metric::SYSTEM_CPU,
        Unit::TenthsOfAllCpus,
        RawType::SystemTicksRecord,
        Origin::ProcStat,
        Formatter::ShareOfAllCpus,
    ),
    system_field(
        metric::MEMORY_USED,
        Unit::Bytes,
        RawType::UsedOfTotalRecord,
        Origin::ProcMeminfo,
        Formatter::IecBytesUsedOfTotal,
    ),
    system_field(
        metric::SWAP_USED,
        Unit::Bytes,
        RawType::UsedOfTotalRecord,
        Origin::ProcMeminfo,
        Formatter::IecBytesUsedOfTotal,
    ),
    system_field(
        metric::UPTIME,
        Unit::Seconds,
        RawType::UnsignedInteger,
        Origin::ProcUptime,
        Formatter::Uptime,
    ),
    system_field(
        metric::LOAD_AVERAGE,
        Unit::HundredthsOfTask,
        RawType::LoadAveragesRecord,
        Origin::ProcLoadavg,
        Formatter::LoadAverages,
    ),
    system_field(
        metric::PROCESS_COUNT,
        Unit::Processes,
        RawType::UnsignedInteger,
        Origin::ScanListing,
        Formatter::Count,
    ),
    system_field(
        metric::SAMPLE_TIME,
        Unit::UnixSeconds,
        RawType::WallClock,
        Origin::ServerClock,
        Formatter::UtcTime,
    ),
    memory_field(metric::MEMORY_TOTAL),
    memory_field(metric::MEMORY_AVAILABLE),
    memory_field(metric::MEMORY_FREE),
    memory_field(metric::MEMORY_BUFFERS),
    memory_field(metric::MEMORY_FILE_CACHE),
    memory_field(metric::MEMORY_SHARED),
    memory_field(metric::MEMORY_RECLAIMABLE_SLAB),
    memory_field(metric::MEMORY_PROCESSES_AND_KERNEL),
    memory_field(metric::SWAP_CACHED),
    system_field(
        metric::HUGE_PAGES,
        Unit::Bytes,
        RawType::HugePagePoolsRecord,
        Origin::SysHugepages,
        Formatter::HugePagePools,
    ),
    // PX-055: the disk table's columns, in table order.
    device_text(metric::DISK_DEVICE, Origin::ProcDiskstats),
    device_text(metric::DISK_KIND, Origin::SysClassBlock),
    device_text(metric::DISK_COUNTED, Origin::SysClassBlock),
    device_rate(
        metric::DISK_READ_RATE,
        Unit::BytesPerSecond,
        Formatter::IecBytesPerSecond,
    ),
    device_rate(
        metric::DISK_WRITE_RATE,
        Unit::BytesPerSecond,
        Formatter::IecBytesPerSecond,
    ),
    device_rate(
        metric::DISK_READ_OPERATIONS,
        Unit::OperationsPerSecond,
        Formatter::OperationsPerSecond,
    ),
    device_rate(
        metric::DISK_WRITE_OPERATIONS,
        Unit::OperationsPerSecond,
        Formatter::OperationsPerSecond,
    ),
    device_field(
        metric::DISK_BUSY,
        Unit::TenthsOfInterval,
        RawType::DiskIntervalRecord,
        Origin::ProcDiskstats,
        // The busy shares of several devices do not add up to anything.
        Aggregation::None,
        Formatter::ShareOfInterval,
        DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
    ),
    device_field(
        metric::DISK_IN_FLIGHT,
        Unit::Requests,
        RawType::UnsignedInteger,
        Origin::ProcDiskstats,
        Aggregation::Sum,
        Formatter::RequestCount,
        DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
    ),
    device_rate(
        metric::DISK_DISCARD_RATE,
        Unit::BytesPerSecond,
        Formatter::IecBytesPerSecond,
    ),
    device_rate(
        metric::DISK_FLUSH_OPERATIONS,
        Unit::OperationsPerSecond,
        Formatter::OperationsPerSecond,
    ),
    device_field(
        metric::DISK_READ_TOTAL,
        Unit::Bytes,
        RawType::UnsignedInteger,
        Origin::ProcDiskstats,
        Aggregation::Sum,
        Formatter::IecBytes,
        DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
    ),
    device_field(
        metric::DISK_WRITTEN_TOTAL,
        Unit::Bytes,
        RawType::UnsignedInteger,
        Origin::ProcDiskstats,
        Aggregation::Sum,
        Formatter::IecBytes,
        DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
    ),
    device_text(metric::DISK_RATE_BASELINE, Origin::ProcDiskstats),
    device_text(metric::DISK_IDENTITY, Origin::SysClassBlock),
    // PX-055: the host disk total.
    system_field(
        metric::SYSTEM_DISK_READ_RATE,
        Unit::BytesPerSecond,
        RawType::DiskIntervalRecord,
        Origin::ProcDiskstats,
        Formatter::IecBytesPerSecond,
    ),
    system_field(
        metric::SYSTEM_DISK_WRITE_RATE,
        Unit::BytesPerSecond,
        RawType::DiskIntervalRecord,
        Origin::ProcDiskstats,
        Formatter::IecBytesPerSecond,
    ),
    system_field(
        metric::SYSTEM_DISK_READ_OPERATIONS,
        Unit::OperationsPerSecond,
        RawType::DiskIntervalRecord,
        Origin::ProcDiskstats,
        Formatter::OperationsPerSecond,
    ),
    system_field(
        metric::SYSTEM_DISK_WRITE_OPERATIONS,
        Unit::OperationsPerSecond,
        RawType::DiskIntervalRecord,
        Origin::ProcDiskstats,
        Formatter::OperationsPerSecond,
    ),
    // PX-056: the interface table's columns, in table order.
    interface_text(metric::NET_INTERFACE, Origin::ProcNetDev),
    interface_text(metric::NET_KIND, Origin::SysClassNet),
    interface_text(metric::NET_COUNTED, Origin::SysClassNet),
    interface_rate(
        metric::NET_RECEIVE_RATE,
        Unit::BytesPerSecond,
        Formatter::NetBytesPerSecond,
    ),
    interface_rate(
        metric::NET_SEND_RATE,
        Unit::BytesPerSecond,
        Formatter::NetBytesPerSecond,
    ),
    interface_rate(
        metric::NET_RECEIVE_PACKETS,
        Unit::PacketsPerSecond,
        Formatter::PacketsPerSecond,
    ),
    interface_rate(
        metric::NET_SEND_PACKETS,
        Unit::PacketsPerSecond,
        Formatter::PacketsPerSecond,
    ),
    interface_total(metric::NET_RECEIVED_TOTAL),
    interface_total(metric::NET_SENT_TOTAL),
    interface_text(metric::NET_RATE_BASELINE, Origin::ProcNetDev),
    interface_text(metric::NET_IDENTITY, Origin::SysClassNet),
    // PX-056: the host network total.
    system_field(
        metric::SYSTEM_NET_RECEIVE_RATE,
        Unit::BytesPerSecond,
        RawType::NetIntervalRecord,
        Origin::ProcNetDev,
        Formatter::NetBytesPerSecond,
    ),
    system_field(
        metric::SYSTEM_NET_SEND_RATE,
        Unit::BytesPerSecond,
        RawType::NetIntervalRecord,
        Origin::ProcNetDev,
        Formatter::NetBytesPerSecond,
    ),
    system_field(
        metric::SYSTEM_NET_RECEIVE_PACKETS,
        Unit::PacketsPerSecond,
        RawType::NetIntervalRecord,
        Origin::ProcNetDev,
        Formatter::PacketsPerSecond,
    ),
    system_field(
        metric::SYSTEM_NET_SEND_PACKETS,
        Unit::PacketsPerSecond,
        RawType::NetIntervalRecord,
        Origin::ProcNetDev,
        Formatter::PacketsPerSecond,
    ),
];

/// Whether one field can be stated, and if not, why. Only `Present` carries a
/// quantity; every other state is published as a word with no digit in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Availability {
    Present,
    /// Needs a second sample, or its first on-demand read has not completed.
    WarmingUp,
    PermissionDenied,
    /// This source or platform does not provide the field.
    Unsupported,
    /// The last value is older than its freshness bound; it is kept for
    /// inspection but never presented as current.
    Stale,
    /// The read failed, or produced something no kernel writes.
    Failed,
}

impl Availability {
    /// The cell or line wording of a state that is not a value, or `None` for
    /// [`Self::Present`]. The existing wordings are kept exactly: a failed
    /// read still reads `Unavailable` and a denied one `Denied`.
    pub fn word(self) -> Option<&'static str> {
        match self {
            Self::Present => None,
            Self::WarmingUp => Some(metric::CPU_WARMING_UP),
            Self::PermissionDenied => Some(metric::missing_text(MissingReason::Denied)),
            Self::Unsupported => Some("Unsupported"),
            Self::Stale => Some("Stale"),
            Self::Failed => Some(metric::missing_text(MissingReason::Unavailable)),
        }
    }

    pub fn of_missing(reason: MissingReason) -> Self {
        match reason {
            MissingReason::Unavailable => Self::Failed,
            MissingReason::Denied => Self::PermissionDenied,
        }
    }

    pub fn of_observed<T>(observed: &Observed<T>) -> Self {
        match observed {
            Observed::Known(_) => Self::Present,
            Observed::Missing(reason) => Self::of_missing(*reason),
        }
    }

    /// A measured interval that cannot be divided by, or implies an
    /// implausible CPU count, is a failed measurement, as
    /// [`metric::cpu_cell`] publishes it.
    pub fn of_cpu(usage: &CpuUsage) -> Self {
        match usage {
            CpuUsage::Measured(interval) => match metric::cpu_tenths_of_percent(interval) {
                Some(_) => Self::Present,
                None => Self::Failed,
            },
            CpuUsage::WarmingUp => Self::WarmingUp,
            CpuUsage::Missing(reason) => Self::of_missing(*reason),
        }
    }

    pub fn of_gap(gap: FigureGap) -> Self {
        match gap {
            FigureGap::NotProvided => Self::Unsupported,
            FigureGap::Unread(reason) => Self::of_missing(reason),
            FigureGap::Unusable => Self::Failed,
        }
    }

    pub fn of_figure<T>(figure: &Figure<T>) -> Self {
        match figure {
            Ok(_) => Self::Present,
            Err(gap) => Self::of_gap(*gap),
        }
    }

    /// Interrupted counters left no interval: a failed measurement, never a
    /// zero.
    pub fn of_system_cpu(cpu: &SystemCpu) -> Self {
        match cpu {
            SystemCpu::Measured(interval) => {
                match metric::share_tenths(interval.busy, interval.total) {
                    Some(_) => Self::Present,
                    None => Self::Failed,
                }
            }
            SystemCpu::WarmingUp => Self::WarmingUp,
            SystemCpu::Interrupted => Self::Failed,
            SystemCpu::Missing(gap) => Self::of_gap(*gap),
        }
    }
}

/// One column of the process list, in the order [`PROCESS_LIST`] publishes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProcessField {
    Pid,
    Name,
    Resident,
    Cpu,
}

/// The process list's columns, collected with every sample. The table's
/// headings and every row's cells are both built from this one list.
pub const PROCESS_LIST: [ProcessField; 4] = [
    ProcessField::Pid,
    ProcessField::Name,
    ProcessField::Resident,
    ProcessField::Cpu,
];

/// Why a requested column layout is not one the table can publish (PX-068).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutError {
    /// No column at all: a table with nothing to show is not a layout.
    Empty,
    /// The same column twice: one field would be published under two headings.
    Duplicate(ProcessField),
}

impl fmt::Display for LayoutError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(formatter, "a column layout shows at least one column"),
            Self::Duplicate(field) => {
                write!(formatter, "column {:?} is named twice", field.button_name())
            }
        }
    }
}

impl std::error::Error for LayoutError {}

/// The visible columns of the process list, in the order they are published
/// (PX-068): a non-empty sequence of distinct catalogued [`ProcessField`]s.
/// The server owns it; the table's headings and every row's cells are both
/// projected from it, and a hidden column is simply absent. Hiding a column
/// never drops its typed values: rows keep every field, so the sort a hidden
/// column orders stays exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnLayout(Vec<ProcessField>);

impl Default for ColumnLayout {
    /// The default preset: every catalogued column, in [`PROCESS_LIST`] order.
    fn default() -> Self {
        Self(PROCESS_LIST.to_vec())
    }
}

impl ColumnLayout {
    /// `fields` as a layout, refused when it is empty or names a column twice.
    pub fn new(fields: &[ProcessField]) -> Result<Self, LayoutError> {
        if fields.is_empty() {
            return Err(LayoutError::Empty);
        }
        for (index, field) in fields.iter().enumerate() {
            if fields[..index].contains(field) {
                return Err(LayoutError::Duplicate(*field));
            }
        }
        Ok(Self(fields.to_vec()))
    }

    pub fn fields(&self) -> &[ProcessField] {
        &self.0
    }

    pub fn is_default(&self) -> bool {
        self.0 == PROCESS_LIST
    }

    pub fn shows(&self, field: ProcessField) -> bool {
        self.0.contains(&field)
    }

    pub fn position(&self, field: ProcessField) -> Option<usize> {
        self.0.iter().position(|shown| *shown == field)
    }

    /// Whether `field` can be hidden: it is shown, and not the last column.
    pub fn can_hide(&self, field: ProcessField) -> bool {
        self.shows(field) && self.0.len() > 1
    }

    /// Whether `field` is shown and has a column before it.
    pub fn can_move_earlier(&self, field: ProcessField) -> bool {
        self.position(field).is_some_and(|position| position > 0)
    }

    /// Whether `field` is shown and has a column after it.
    pub fn can_move_later(&self, field: ProcessField) -> bool {
        self.position(field)
            .is_some_and(|position| position + 1 < self.0.len())
    }

    /// This layout with `field` hidden; unchanged when it cannot be.
    pub fn hiding(&self, field: ProcessField) -> Self {
        if !self.can_hide(field) {
            return self.clone();
        }
        Self(
            self.0
                .iter()
                .copied()
                .filter(|shown| *shown != field)
                .collect(),
        )
    }

    /// This layout with `field` shown, after every column already shown, so
    /// the order the user chose for the others is kept; unchanged when it is
    /// already shown.
    pub fn showing(&self, field: ProcessField) -> Self {
        let mut fields = self.0.clone();
        if !fields.contains(&field) {
            fields.push(field);
        }
        Self(fields)
    }

    /// `field` swapped with the column before it; unchanged when it has none.
    pub fn moving_earlier(&self, field: ProcessField) -> Self {
        let mut fields = self.0.clone();
        if let Some(position) = self.position(field).filter(|position| *position > 0) {
            fields.swap(position - 1, position);
        }
        Self(fields)
    }

    /// `field` swapped with the column after it; unchanged when it has none.
    pub fn moving_later(&self, field: ProcessField) -> Self {
        let mut fields = self.0.clone();
        if let Some(position) = self
            .position(field)
            .filter(|position| position + 1 < fields.len())
        {
            fields.swap(position, position + 1);
        }
        Self(fields)
    }
}

impl ProcessField {
    /// This column's position in [`PROCESS_LIST`]: where its cell sits among a
    /// row's catalogued cells, whatever layout is published.
    pub fn index(self) -> usize {
        match self {
            Self::Pid => 0,
            Self::Name => 1,
            Self::Resident => 2,
            Self::Cpu => 3,
        }
    }

    /// The catalogue entry this column publishes.
    pub fn spec(self) -> &'static MetricSpec {
        match self {
            Self::Pid => &BUILTIN[0],
            Self::Name => &BUILTIN[1],
            Self::Resident => &BUILTIN[2],
            Self::Cpu => &BUILTIN[3],
        }
    }

    /// The column heading: the definition's label.
    pub fn heading(self) -> &'static str {
        self.spec().definition.label
    }

    /// The column's `column_units` token (PX-094): its catalogued unit's
    /// exact token. Every process column has one;
    /// `every_process_column_declares_its_catalogued_unit_and_sensitivity`
    /// checks this list against [`Unit::column_unit`].
    pub fn column_unit(self) -> ColumnUnit {
        match self {
            Self::Pid | Self::Name => ColumnUnit::None,
            Self::Resident => ColumnUnit::Bytes,
            Self::Cpu => ColumnUnit::Percent,
        }
    }

    /// The column's `column_sensitivities` value (PX-094): its catalogued
    /// sensitivity.
    pub fn column_sensitivity(self) -> ColumnSensitivity {
        self.spec().sensitivity.column_sensitivity()
    }

    /// The column's short name on its sort button: the heading without its
    /// unit clause, so the button stays a control label rather than a
    /// measurement explanation (PX-009).
    pub fn button_name(self) -> &'static str {
        match self {
            Self::Pid => "PID",
            Self::Name => "Name",
            Self::Resident => "Resident",
            Self::Cpu => "CPU",
        }
    }

    /// Whether this record's value of this field can be stated. `key` is the
    /// session-anchored key the row is published under.
    pub fn availability(self, key: &ProcessKey, record: &ProcessRecord) -> Availability {
        match self {
            // A thread row's ID is its own TID, always read (PX-019).
            Self::Pid if key.thread.is_some() => Availability::Present,
            Self::Pid => Availability::of_observed(&key.pid),
            Self::Name => Availability::Present,
            // A thread has no resident memory of its own (PX-019).
            Self::Resident if key.thread.is_some() => Availability::Unsupported,
            Self::Resident => Availability::of_observed(&record.resident),
            Self::Cpu => Availability::of_cpu(&record.cpu),
        }
    }

    /// The published cell, exactly as PX-002, PX-005 and PX-006 publish it: a
    /// known PID is an unsigned integer and every other cell is text.
    ///
    /// A thread row (PX-019) states its TID and its process's PID in the PID
    /// column, and no resident memory of its own.
    pub fn cell(self, key: &ProcessKey, record: &ProcessRecord) -> Value {
        match self {
            Self::Pid if key.thread.is_some() => {
                let tid = key.thread.as_ref().map_or(0, |thread| thread.tid);
                Value::String(metric::thread_pid_cell(tid, &key.pid))
            }
            Self::Resident if key.thread.is_some() => {
                Value::String(metric::THREAD_RESIDENT_TEXT.to_string())
            }
            Self::Pid => match key.pid {
                Observed::Known(pid) => Value::UnsignedInt(u64::from(pid)),
                Observed::Missing(reason) => {
                    Value::String(metric::missing_text(reason).to_string())
                }
            },
            Self::Name => Value::String(record.display_name.as_str().to_string()),
            // The one place a byte count becomes text: the stored value stays
            // an exact integer, and the client renders what this produced
            // rather than scaling a unit itself.
            Self::Resident => Value::String(metric::bytes_cell(&record.resident)),
            // Likewise for CPU: the stored interval stays exact, and the
            // warming-up and unread states are words, not zeros (PX-006).
            Self::Cpu => Value::String(metric::cpu_cell(&record.cpu)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{
        CpuInterval, FakeProcessSource, ProcessSource, ScriptedFakeSource, SystemCpuInterval,
    };
    use std::time::Duration;

    const FAKE_EXPENSIVE: MetricDefinition = MetricDefinition {
        id: "test.expensive_bytes",
        label: "Expensive",
        unit: "bytes",
        source: "A scripted test source",
        interpretation: "Deterministic; never an OS claim.",
    };

    const ON_DEMAND: &[RefreshTier] = &[RefreshTier::OnDemand];

    fn expensive() -> MetricSpec {
        MetricSpec {
            definition: FAKE_EXPENSIVE,
            scope: Scope::Process,
            unit: Unit::Bytes,
            raw: RawType::UnsignedInteger,
            origin: Origin::Fixture,
            aggregation: Aggregation::NonAdditive,
            formatter: Formatter::OnDemandBytes,
            sort: DefaultSort::new(SortKey::Numeric, SortDirection::Descending),
            capability: Capability::SameUserOrPtrace,
            sensitivity: Sensitivity::ProcessMetadata,
            cost: CollectionCost::Expensive,
            tiers: ON_DEMAND,
        }
    }

    #[test]
    fn the_builtin_catalogue_is_valid_and_lists_exactly_the_published_fields() {
        let catalogue = Catalogue::builtin().unwrap();
        let keys: Vec<&str> = catalogue
            .specs()
            .iter()
            .map(|spec| spec.key().as_str())
            .collect();
        assert_eq!(
            keys,
            [
                "process.pid",
                "process.name",
                "process.resident_memory",
                "process.cpu_usage",
                "system.cpu_busy",
                "system.memory_used",
                "system.swap_used",
                "system.uptime",
                "system.load_average",
                "system.process_count",
                "system.sample_time",
                // PX-054: the host memory detail.
                "system.memory_total",
                "system.memory_available",
                "system.memory_free",
                "system.memory_buffers",
                "system.memory_file_cache",
                "system.memory_shared",
                "system.memory_reclaimable_slab",
                "system.memory_processes_and_kernel",
                "system.swap_cached",
                "system.huge_pages",
                // PX-055: the disk table's columns and the host disk total.
                "disk.device",
                "disk.kind",
                "disk.counted",
                "disk.read_rate",
                "disk.write_rate",
                "disk.read_operations",
                "disk.write_operations",
                "disk.busy",
                "disk.in_flight",
                "disk.discard_rate",
                "disk.flush_operations",
                "disk.read_total",
                "disk.written_total",
                "disk.rate_baseline",
                "disk.identity",
                "system.disk_read_rate",
                "system.disk_write_rate",
                "system.disk_read_operations",
                "system.disk_write_operations",
                // PX-056: the interface table's columns and the host network
                // total.
                "net.interface",
                "net.kind",
                "net.counted",
                "net.receive_rate",
                "net.send_rate",
                "net.receive_packets",
                "net.send_packets",
                "net.received_total",
                "net.sent_total",
                "net.rate_baseline",
                "net.identity",
                "system.net_receive_rate",
                "system.net_send_rate",
                "system.net_receive_packets",
                "system.net_send_packets",
            ]
        );
        // Every field srtop publishes today is cheap and sampled every time;
        // none is collected on demand, and nothing is expensive.
        for spec in catalogue.specs() {
            assert_eq!(spec.cost, CollectionCost::Cheap, "{}", spec.key());
            assert_eq!(spec.tiers, EVERY_SAMPLE, "{}", spec.key());
            assert_eq!(catalogue.get(spec.key()), Some(spec));
        }
        let process: Vec<MetricKey> = catalogue
            .every_sample(Scope::Process)
            .map(MetricSpec::key)
            .collect();
        let columns: Vec<MetricKey> = PROCESS_LIST
            .iter()
            .map(|field| field.spec().key())
            .collect();
        assert_eq!(process, columns, "every cheap process field is a column");
        assert_eq!(catalogue.every_sample(Scope::System).count(), 25);
        // PX-055: every device field is a column of the disk table, in order.
        let devices: Vec<MetricKey> = catalogue
            .every_sample(Scope::Device)
            .map(MetricSpec::key)
            .collect();
        let disk_columns: Vec<MetricKey> = crate::disks::DEVICE_COLUMNS
            .iter()
            .map(|definition| MetricKey::new(definition.id))
            .collect();
        assert_eq!(devices, disk_columns, "every device field is a disk column");
        // PX-056: every interface field is a column of the interface table,
        // in order.
        let interfaces: Vec<MetricKey> = catalogue
            .every_sample(Scope::Interface)
            .map(MetricSpec::key)
            .collect();
        let interface_columns: Vec<MetricKey> = crate::network::INTERFACE_COLUMNS
            .iter()
            .map(|definition| MetricKey::new(definition.id))
            .collect();
        assert_eq!(
            interfaces, interface_columns,
            "every interface field is an interface column"
        );
        assert_eq!(catalogue.get(MetricKey::new("process.unknown")), None);
    }

    /// PX-094: each process column's declared unit is its catalogued unit's
    /// exact token and its sensitivity its catalogued one; process content is
    /// sensitive, everything else public, and a definition the catalogue does
    /// not hold is declared sensitive, never public.
    #[test]
    fn every_process_column_declares_its_catalogued_unit_and_sensitivity() {
        for field in PROCESS_LIST {
            assert_eq!(
                Some(field.column_unit()),
                field.spec().unit.column_unit(),
                "{field:?}"
            );
            assert_eq!(
                field.column_sensitivity(),
                field.spec().sensitivity.column_sensitivity(),
                "{field:?}"
            );
        }
        assert_eq!(
            Sensitivity::ProcessContent.column_sensitivity(),
            ColumnSensitivity::Sensitive
        );
        assert_eq!(
            Sensitivity::Host.column_sensitivity(),
            ColumnSensitivity::Public
        );
        assert_eq!(
            Sensitivity::ProcessMetadata.column_sensitivity(),
            ColumnSensitivity::Public
        );
        // Units the closed set cannot name exactly declare none.
        for unit in [
            Unit::UnixSeconds,
            Unit::OperationsPerSecond,
            Unit::PacketsPerSecond,
        ] {
            assert_eq!(unit.column_unit(), None, "{unit:?}");
        }
        let uncatalogued = MetricDefinition {
            id: "test.uncatalogued",
            label: "Uncatalogued",
            unit: "text",
            source: "A test definition",
            interpretation: "Not in the catalogue.",
        };
        assert_eq!(
            declared_sensitivities(&[metric::PROCESS_NAME, uncatalogued]),
            [ColumnSensitivity::Public, ColumnSensitivity::Sensitive]
        );
    }

    #[test]
    fn column_layouts_hide_show_move_and_refuse_what_is_not_a_layout() {
        use ProcessField::*;
        let default = ColumnLayout::default();
        assert!(default.is_default());
        assert_eq!(default.fields(), PROCESS_LIST);
        for field in PROCESS_LIST {
            assert_eq!(PROCESS_LIST[field.index()], field);
        }
        assert_eq!(ColumnLayout::new(&[]), Err(LayoutError::Empty));
        assert_eq!(
            ColumnLayout::new(&[Pid, Name, Pid]),
            Err(LayoutError::Duplicate(Pid))
        );
        let hidden = default.hiding(Resident);
        assert_eq!(hidden.fields(), [Pid, Name, Cpu]);
        assert!(!hidden.can_move_earlier(Resident));
        assert!(!hidden.can_move_later(Resident));
        assert_eq!(hidden.moving_earlier(Cpu).fields(), [Pid, Cpu, Name]);
        assert_eq!(hidden.moving_later(Pid).fields(), [Name, Pid, Cpu]);
        // The ends do not move past themselves.
        assert_eq!(hidden.moving_earlier(Pid), hidden);
        assert_eq!(hidden.moving_later(Cpu), hidden);
        // A shown column returns after the others, which keep their order.
        let moved = hidden.moving_earlier(Cpu);
        assert_eq!(moved.showing(Resident).fields(), [Pid, Cpu, Name, Resident]);
        assert_eq!(moved.showing(Pid), moved);
        // The last column cannot be hidden.
        let single = ColumnLayout::new(&[Name]).unwrap();
        assert!(!single.can_hide(Name));
        assert_eq!(single.hiding(Name), single);
    }

    #[test]
    fn headings_are_unchanged_by_the_catalogue() {
        let headings: Vec<&str> = PROCESS_LIST.iter().map(|field| field.heading()).collect();
        assert_eq!(headings, ["PID", "Name", "Resident", "CPU (100% = 1 CPU)"]);
    }

    #[test]
    fn duplicate_keys_are_rejected() {
        let resident = BUILTIN[2];
        assert_eq!(
            Catalogue::new([resident, BUILTIN[3], resident]).unwrap_err(),
            CatalogueError::DuplicateKey(MetricKey::new("process.resident_memory"))
        );
        // Same key, otherwise different entry: still the same meaning claimed
        // twice.
        let mut renamed = expensive();
        renamed.definition.id = metric::RESIDENT_MEMORY.id;
        assert_eq!(
            Catalogue::new([resident, renamed]).unwrap_err(),
            CatalogueError::DuplicateKey(MetricKey::new("process.resident_memory"))
        );
        let mut all = BUILTIN.to_vec();
        all.push(BUILTIN[10]);
        assert!(matches!(
            Catalogue::new(all),
            Err(CatalogueError::DuplicateKey(key)) if key.as_str() == "system.sample_time"
        ));
    }

    #[test]
    fn malformed_keys_are_rejected() {
        for bad in [
            "",
            "pid",
            "process.",
            ".pid",
            "Process.pid",
            "process.p-id",
            "process.1pid",
            "process..pid",
            "process.pid ",
        ] {
            let mut spec = expensive();
            spec.definition.id = bad;
            assert_eq!(
                Catalogue::new([spec]).unwrap_err(),
                CatalogueError::MalformedKey(bad),
                "{bad:?}"
            );
        }
        let mut long = expensive();
        long.definition.id = Box::leak(format!("process.{}", "a".repeat(57)).into_boxed_str());
        assert_eq!(long.definition.id.len(), MetricKey::MAX_BYTES + 1);
        assert!(Catalogue::new([long]).is_err());
        assert!(MetricKey::new("process.resident_memory_2").is_well_formed());
    }

    #[test]
    fn incompatible_units_are_rejected() {
        let key = MetricKey::new("test.expensive_bytes");
        let refused = |spec: MetricSpec, conflict| {
            assert_eq!(
                Catalogue::new([spec]).unwrap_err(),
                CatalogueError::IncompatibleUnit {
                    key,
                    unit: spec.unit,
                    conflict
                }
            );
        };
        // A definition that says one unit while the entry claims another.
        let mut spec = expensive();
        spec.definition.unit = "kB";
        refused(spec, UnitConflict::Definition("kB"));
        // Bytes cannot be carried as a CPU tick record or a string.
        let mut spec = expensive();
        spec.raw = RawType::CpuTicksRecord;
        refused(spec, UnitConflict::RawType(RawType::CpuTicksRecord));
        let mut spec = expensive();
        spec.raw = RawType::String;
        refused(spec, UnitConflict::RawType(RawType::String));
        // A byte count formatted as a CPU share, or as a time.
        let mut spec = expensive();
        spec.formatter = Formatter::ShareOfOneCpu;
        refused(spec, UnitConflict::Formatter(Formatter::ShareOfOneCpu));
        let mut spec = expensive();
        spec.formatter = Formatter::Uptime;
        refused(spec, UnitConflict::Formatter(Formatter::Uptime));
        // The CPU share of one CPU and of the host are different units, and
        // their formatters cannot be swapped.
        let mut cpu = BUILTIN[3];
        cpu.formatter = Formatter::ShareOfAllCpus;
        assert!(matches!(
            Catalogue::new([cpu]),
            Err(CatalogueError::IncompatibleUnit {
                conflict: UnitConflict::Formatter(Formatter::ShareOfAllCpus),
                ..
            })
        ));
        let mut cpu = BUILTIN[3];
        cpu.unit = Unit::TenthsOfAllCpus;
        assert!(matches!(
            Catalogue::new([cpu]),
            Err(CatalogueError::IncompatibleUnit {
                conflict: UnitConflict::Definition(_),
                ..
            })
        ));
        // An identifier or text cannot be summed or ordered by size.
        let mut pid = BUILTIN[0];
        pid.aggregation = Aggregation::Sum;
        assert!(matches!(
            Catalogue::new([pid]),
            Err(CatalogueError::IncompatibleUnit {
                conflict: UnitConflict::Aggregation(Aggregation::Sum),
                ..
            })
        ));
        let mut name = BUILTIN[1];
        name.sort = DefaultSort::new(SortKey::Numeric, SortDirection::Ascending);
        assert!(matches!(
            Catalogue::new([name]),
            Err(CatalogueError::IncompatibleUnit {
                conflict: UnitConflict::Sort(SortKey::Numeric),
                ..
            })
        ));
        let mut resident = BUILTIN[2];
        resident.sort = DefaultSort::new(SortKey::Lexical, SortDirection::Ascending);
        assert!(matches!(
            Catalogue::new([resident]),
            Err(CatalogueError::IncompatibleUnit {
                conflict: UnitConflict::Sort(SortKey::Lexical),
                ..
            })
        ));
        // The fixture itself is valid: each refusal above is the one change.
        assert!(Catalogue::new([expensive()]).is_ok());
    }

    #[test]
    fn an_expensive_field_may_never_be_collected_every_sample() {
        let mut spec = expensive();
        spec.tiers = &[RefreshTier::EverySample, RefreshTier::OnDemand];
        assert!(matches!(
            Catalogue::new([spec]),
            Err(CatalogueError::TierPolicy { .. })
        ));
        let mut content = BUILTIN[1];
        content.sensitivity = Sensitivity::ProcessContent;
        assert!(matches!(
            Catalogue::new([content]),
            Err(CatalogueError::TierPolicy { .. })
        ));
        for tiers in [
            &[][..],
            &[RefreshTier::OnDemand, RefreshTier::OnDemand][..],
            &[
                RefreshTier::OnDemand,
                RefreshTier::EverySample,
                RefreshTier::OnDemand,
            ][..],
        ] {
            let mut spec = expensive();
            spec.tiers = tiers;
            assert!(matches!(
                Catalogue::new([spec]),
                Err(CatalogueError::TierPolicy { .. })
            ));
        }
        let mut host = BUILTIN[7];
        host.tiers = ON_DEMAND;
        assert!(matches!(
            Catalogue::new([host]),
            Err(CatalogueError::TierPolicy { .. })
        ));
    }

    #[test]
    fn the_catalogue_is_bounded() {
        let specs = (0..=Catalogue::MAX_ENTRIES).map(|index| {
            let mut spec = expensive();
            spec.definition.id = Box::leak(format!("test.field_{index}").into_boxed_str());
            spec
        });
        assert_eq!(
            Catalogue::new(specs).unwrap_err(),
            CatalogueError::TooManyEntries(Catalogue::MAX_ENTRIES + 1)
        );
    }

    #[test]
    fn every_unavailable_state_is_distinct_and_never_a_quantity() {
        let states = [
            Availability::Present,
            Availability::WarmingUp,
            Availability::PermissionDenied,
            Availability::Unsupported,
            Availability::Stale,
            Availability::Failed,
        ];
        let words: Vec<Option<&str>> = states.iter().map(|state| state.word()).collect();
        assert_eq!(
            words,
            [
                None,
                Some("Warming up"),
                Some("Denied"),
                Some("Unsupported"),
                Some("Stale"),
                Some("Unavailable"),
            ]
        );
        for word in words.into_iter().flatten() {
            assert!(!word.chars().any(|character| character.is_ascii_digit()));
            assert!(word.len() <= metric::MAX_CELL_BYTES, "{word}");
        }
    }

    #[test]
    fn existing_states_map_onto_the_catalogue_vocabulary() {
        use Availability::*;
        let measured = |ticks| {
            CpuUsage::Measured(CpuInterval {
                ticks,
                ticks_per_second: 100,
                elapsed: Duration::from_secs(1),
            })
        };
        for (usage, expected) in [
            (measured(0), Present),
            (measured(u64::MAX), Failed),
            (CpuUsage::WarmingUp, WarmingUp),
            (CpuUsage::Missing(MissingReason::Denied), PermissionDenied),
            (CpuUsage::Missing(MissingReason::Unavailable), Failed),
        ] {
            assert_eq!(Availability::of_cpu(&usage), expected, "{usage:?}");
            // The word is the cell PX-006 already publishes.
            if let Some(word) = expected.word() {
                assert_eq!(metric::cpu_cell(&usage), word);
            }
        }
        for (observed, expected) in [
            (Observed::Known(0u64), Present),
            (Observed::Missing(MissingReason::Denied), PermissionDenied),
            (Observed::Missing(MissingReason::Unavailable), Failed),
        ] {
            assert_eq!(Availability::of_observed(&observed), expected);
            if let Some(word) = expected.word() {
                assert_eq!(metric::bytes_cell(&observed), word);
            }
        }
        for (gap, expected) in [
            (FigureGap::NotProvided, Unsupported),
            (FigureGap::Unread(MissingReason::Denied), PermissionDenied),
            (FigureGap::Unread(MissingReason::Unavailable), Failed),
            (FigureGap::Unusable, Failed),
        ] {
            assert_eq!(Availability::of_figure::<u64>(&Err(gap)), expected);
            assert_eq!(
                Availability::of_system_cpu(&SystemCpu::Missing(gap)),
                expected
            );
        }
        assert_eq!(Availability::of_figure(&Ok(7u64)), Present);
        let interval = |busy, total| {
            SystemCpu::Measured(SystemCpuInterval {
                busy,
                total,
                cpus: Some(4),
            })
        };
        assert_eq!(Availability::of_system_cpu(&interval(0, 400)), Present);
        assert_eq!(Availability::of_system_cpu(&interval(401, 400)), Failed);
        assert_eq!(
            Availability::of_system_cpu(&SystemCpu::WarmingUp),
            WarmingUp
        );
        assert_eq!(Availability::of_system_cpu(&SystemCpu::Interrupted), Failed);
    }

    /// The catalogue changes no published cell: every fixture row is built
    /// field by field from [`PROCESS_LIST`], and each non-present cell is the
    /// word of its availability.
    #[test]
    fn cells_follow_the_catalogue_and_keep_their_published_text() {
        let snapshot = FakeProcessSource.snapshot();
        let cells: Vec<Vec<Value>> = snapshot
            .records
            .iter()
            .map(|record| {
                PROCESS_LIST
                    .iter()
                    .map(|field| field.cell(&record.key, record))
                    .collect()
            })
            .collect();
        let text = |value: &str| Value::String(value.to_string());
        assert_eq!(
            cells,
            [
                vec![
                    Value::UnsignedInt(4101),
                    text("worker"),
                    text("1.1 MiB"),
                    text("250.0%")
                ],
                vec![
                    Value::UnsignedInt(4102),
                    text("worker"),
                    text("0 B"),
                    text("0.0%")
                ],
                vec![
                    text("Unavailable"),
                    text("helper"),
                    text("Denied"),
                    text("Warming up")
                ],
            ]
        );
        let words: Vec<&str> = [
            Availability::WarmingUp,
            Availability::PermissionDenied,
            Availability::Unsupported,
            Availability::Stale,
            Availability::Failed,
        ]
        .iter()
        .filter_map(|state| state.word())
        .collect();
        let mut scripted = ScriptedFakeSource::default();
        let mut checked = 0;
        for _ in 0..ScriptedFakeSource::STEPS {
            for record in scripted.snapshot().records {
                for field in PROCESS_LIST {
                    let state = field.availability(&record.key, &record);
                    let cell = field.cell(&record.key, &record);
                    match (state.word(), &cell) {
                        (Some(word), cell) => assert_eq!(cell, &text(word), "{field:?}"),
                        // A present metric is a quantity, never a state word.
                        (None, Value::String(value)) if field != ProcessField::Name => {
                            assert!(!words.contains(&value.as_str()), "{field:?}: {value}");
                            assert!(value.chars().any(|character| character.is_ascii_digit()));
                        }
                        (None, _) => {}
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked > 0);
    }
}
