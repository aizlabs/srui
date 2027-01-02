//! Opt-in, bounded, server-side history of explicitly watched processes and a
//! limited host summary (PX-090; design §§17–18, 20.4–20.5, 26).
//!
//! * **Opt-in.** Nothing is recorded unless the operator starts srtop with
//!   `--process-history SECONDS` ([`HistoryConfig`]). Then each sample the
//!   view accepts records the processes the user watches — the inspector's
//!   target (PX-013) and the followed process (PX-017), in that priority —
//!   and a limited host summary: host CPU busy share and memory used, from
//!   the same scan. A process nobody watches is never recorded. Watching is
//!   evaluated where a sample is applied, so a history covers exactly the
//!   samples applied while its process was watched, and starts at the first
//!   of them ([`ProcessHistory::since_ms`]). Watching authorizes nothing: the
//!   history has no handler, no event and no action path, and a history entry
//!   is never an action target (PX-028–PX-031 bind to the inspector's
//!   server-validated `ProcessKey` alone).
//! * **Identity.** A history is keyed by the whole [`ProcessKey`] — source,
//!   host, boot, PID namespace, PID, creation token and, for a thread, its
//!   TID and token — never by a PID. A PID reused by a newer process is a new
//!   key and so a new, separate history; the old instance's history ends when
//!   a scan establishes its exit and stays read-only, never mixed with the
//!   newcomer's. Everything belongs to one [`Recording`]: one `History` per
//!   srtop instance (daemon incarnation), with an identifier and start time
//!   the inspector publishes. Nothing is written to disk and nothing survives
//!   a restart, so a new daemon is visibly a new recording (§17: a restart
//!   mints a new incarnation and restores nothing).
//! * **Samples and gaps, never interpolation.** One item per read actually
//!   taken, at its offset on the recording's monotonic timeline, in the
//!   PX-071/PX-072 metrics-profile vocabulary ([`Reading`], [`GapReason`]),
//!   so the PX-073-G01 drill-down can hand a series to
//!   `MetricsTxn::replace_series` unchanged. A figure the read could not
//!   state is a gap with its reason — warming up, unavailable, denied, not
//!   provided, collector error — never a zero; a pause is a `paused` gap; no
//!   successful read (a sample or a `warming up` baseline) for
//!   `STALE_AFTER_INTERVALS` intervals is a `stale` gap at that deadline,
//!   PX-072's `mark_stale_if_due` rule, written when the next read arrives
//!   (srtop has no timer for it), once per outage. A gap lasts until the
//!   next item, and a repeated gap reason is not repeated. A gap that lasts
//!   into the window is never aged out: it is kept at the window's edge,
//!   marked as having begun before it, so no series empties and no line
//!   claims "no gaps" during an outage longer than the window.
//!   A sample of a rate keeps how long it was measured over, which is what it
//!   counts for in an average ([`Series::measured`]): no gap, and no change of
//!   the interval, is taken for time that was measured.
//!   An exit appends nothing: the history ends, at the sample that
//!   established it. Detach is not a gap: srtop's detach policy is
//!   `continue` (§20.5), the refresh loop and this store keep running with no
//!   client attached (§17), and a reattaching client is brought forward by
//!   the runtime's resume or snapshot (§18), so nothing here knows about
//!   connections at all.
//! * **Bounds are semantics** (§20.4: memory bounded independently of any
//!   client). Per series: at most [`MAX_HISTORY_SAMPLES`] (900) samples and
//!   nothing older than the window (at most [`MAX_HISTORY_WINDOW`], 15
//!   minutes; an operator may choose any lower window down to
//!   [`MIN_HISTORY_WINDOW`], and a longer one is refused, not clamped). At
//!   most [`MAX_HISTORY_PROCESSES`] processes, each with at most
//!   [`MAX_HISTORY_SERIES_PER_PROCESS`] series, and everything this store
//!   owns within [`MAX_HISTORY_BYTES`], counted from the real allocations
//!   ([`History::bytes`]). Eviction order, oldest first everywhere: within a
//!   series, samples older than *now − window*, then the oldest sample when a
//!   900th is exceeded; a history whose process is no longer watched is
//!   dropped whole at the next sample; a newly watched process is admitted in
//!   watch priority only while fewer than four histories exist and its
//!   allocation fits the byte budget, and otherwise is refused (the inspector
//!   says so) — no history is evicted to make room for another. Each append
//!   costs O(1) amortized: series are preallocated at their bound and never
//!   reallocate, and eviction pops from the front.
//! * **Run state** (PX-092-G01). Each process history also keeps a change
//!   log of the run state the scans read (`/proc/<pid>/stat` field 3, from
//!   the scan's own `stat` read: [`RunState`], [`RunStateLog`]). An item is
//!   appended only when a read states something different from the newest
//!   item, so an unchanging state appends nothing; an item is in force from
//!   the scan that read it until the next item, and claims nothing about the
//!   time between scans. A state the scan could not read (unavailable,
//!   denied), a failed or incomplete scan and a pause are gaps with their
//!   reason, never a state; so is a span of `STALE_AFTER_INTERVALS`
//!   intervals in which no scan read the process at all (`stale`, written
//!   when the next read arrives). An exit appends nothing: the history ends.
//!   The log has the series' bounds — at most [`MAX_HISTORY_SAMPLES`] items,
//!   nothing older than the window, oldest evicted first, an item that lasts
//!   into the window (a state or a gap: every item lasts until the next)
//!   kept at the window's edge and marked as begun before it — and is
//!   preallocated at its bound with [`STATE_ITEM_BYTES`] per item, counted
//!   in [`History::bytes`] and in the admission check, so a full store
//!   refuses admission exactly as before and nothing is ever evicted for
//!   byte pressure.
//! * **Recordings started by hand** (PX-073-G20; [`History::by_hand`]). In
//!   the dashboard's window the user says what is kept. The store then holds
//!   the *live* history of the selected process alone, from the first sample
//!   after its selection until another is selected, and at most
//!   [`MAX_RECORDINGS`] *recordings* ([`Recorded`]) the user started. A
//!   recording goes on whatever is selected; [`History::stop`] and an
//!   established exit end it, and from then on it is kept whole and takes
//!   nothing more until the user removes it or its end is older than the
//!   window. No recording is ever dropped to make room: a fifth is refused
//!   ([`StartRefusal::Full`]). [`History::start`] makes the live history the
//!   recording's beginning, and continues a stopped recording of the same
//!   instance after a `paused` gap: what the live view read while the
//!   recording was stopped is not part of it. Everything else above holds as
//!   it is; the byte bound is [`MAX_RECORDINGS_BYTES`], which holds five
//!   histories, and a recording is admitted only with room for the live
//!   history its Stop leaves behind. A recording takes its process's new name
//!   at most once per [`RENAME_INTERVAL_MS`], since a name is in every place
//!   that shows it.
//! * **Privacy.** The store keeps a key, a subject (PID or TID and the
//!   sanitized process name, at most [`MAX_SUBJECT_BYTES`]) and numbers.
//!   Arguments, environment, command text and trace payloads never enter it,
//!   and it logs nothing.
//! * **Not the journal.** The SRUI transaction replay journal (§18.1) holds
//!   committed transactions for reconnect; this store holds application
//!   samples and is never routed through it. Its only wire presence here is
//!   one inspector line ([`line`]); publishing the series is PX-073-G01's.

use std::collections::VecDeque;
use std::hash::{BuildHasher, Hash, Hasher};
use std::mem::size_of;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use srui_sdk::metrics::{
    GapReason, Reading, Unit, MAX_SAMPLES_PER_SERIES, MAX_WINDOW_MS, MIN_WINDOW_MS,
    STALE_AFTER_INTERVALS,
};

use crate::inspector::ProcessState;
use crate::lastseen::Departure;
use crate::source::{
    CpuUsage, CreationToken, FigureGap, MissingReason, Observed, ProcessKey, SystemCpu,
    SystemSample,
};

/// The longest window a history keeps: the metrics profile's `window_ms`
/// maximum (15 minutes), so a series fits any PX-072 graph unchanged.
pub const MAX_HISTORY_WINDOW: Duration = Duration::from_millis(MAX_WINDOW_MS);
/// The shortest window an operator may choose: the profile's minimum.
pub const MIN_HISTORY_WINDOW: Duration = Duration::from_millis(MIN_WINDOW_MS);
/// The most processes recorded at once (dashboard.md §6.5).
pub const MAX_HISTORY_PROCESSES: usize = 4;
/// The most series one process history may hold (dashboard.md §6.5: CPU share
/// and resident memory now, room for PX-047's read and write rates).
pub const MAX_HISTORY_SERIES_PER_PROCESS: usize = 4;
/// The most samples one series keeps: the profile's per-series bound.
pub const MAX_HISTORY_SAMPLES: usize = MAX_SAMPLES_PER_SERIES as usize;
/// Everything one [`History`] owns, inline and on the heap, at most: the
/// host summary and four process histories at their sample bound take about
/// 218 KiB, and their run-state logs (PX-092-G01) about 32 KiB more, so this
/// leaves room for ordinary keys and subjects and refuses a history whose key
/// alone would not fit.
pub const MAX_HISTORY_BYTES: usize = 256 * 1024;
/// The most recordings the user may hold at once, stopped and ended ones
/// included (PX-073-G20).
pub const MAX_RECORDINGS: usize = MAX_HISTORY_PROCESSES;
/// Everything a [`History`] whose recordings are started by hand owns: the
/// live history and [`MAX_RECORDINGS`] recordings, each about 50 KiB with its
/// run-state log, and no host summary (dashboard.md section 7, amended
/// 2027-01-01).
pub const MAX_RECORDINGS_BYTES: usize = 320 * 1024;
/// The longest subject a history keeps (a PID or TID and the process name).
pub const MAX_SUBJECT_BYTES: usize = 160;
/// How often a recording takes a new name of its process, at most.
pub const RENAME_INTERVAL_MS: u64 = 10_000;
/// The most refusals the store remembers for the inspector line.
pub const MAX_REFUSED: usize = 4;
/// The longest inspector history line, cut mark included in the bound.
pub const MAX_HISTORY_LINE_BYTES: usize = 512;
/// The bytes one retained sample occupies.
pub const SAMPLE_BYTES: usize = size_of::<Item>();
const _: () = assert!(SAMPLE_BYTES == 24);
/// The bytes one retained run-state item occupies (PX-092-G01): its offset
/// and a one-byte code, packed.
pub const STATE_ITEM_BYTES: usize = size_of::<StateItem>();
const _: () = assert!(STATE_ITEM_BYTES == 9);
/// The option that turns the history on.
pub const HISTORY_OPTION: &str = "--process-history";
/// The inspector line of an instance that records nothing.
pub const OFF_LINE: &str = "Process history: off · srtop records the selected and followed processes only when started with --process-history SECONDS (at most 900, 15 minutes); nothing is kept across restarts";

/// The window a history keeps, chosen by the operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoryConfig {
    window: Duration,
}

/// Why a history window was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryConfigError {
    NotWholeSeconds,
    BelowMinimum,
    AboveMaximum,
}

impl std::fmt::Display for HistoryConfigError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotWholeSeconds => formatter.write_str("the window must be whole seconds"),
            Self::BelowMinimum => write!(
                formatter,
                "the window must be at least {} s",
                MIN_HISTORY_WINDOW.as_secs()
            ),
            Self::AboveMaximum => write!(
                formatter,
                "the window must be at most {} s (15 minutes)",
                MAX_HISTORY_WINDOW.as_secs()
            ),
        }
    }
}

impl std::error::Error for HistoryConfigError {}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            window: MAX_HISTORY_WINDOW,
        }
    }
}

impl HistoryConfig {
    /// A window from [`MIN_HISTORY_WINDOW`] to [`MAX_HISTORY_WINDOW`] in whole
    /// milliseconds; anything else is refused, never clamped.
    pub fn new(window: Duration) -> Result<Self, HistoryConfigError> {
        if !window.subsec_nanos().is_multiple_of(1_000_000) {
            Err(HistoryConfigError::NotWholeSeconds)
        } else if window < MIN_HISTORY_WINDOW {
            Err(HistoryConfigError::BelowMinimum)
        } else if window > MAX_HISTORY_WINDOW {
            Err(HistoryConfigError::AboveMaximum)
        } else {
            Ok(Self { window })
        }
    }

    /// The `--process-history SECONDS` value: ASCII digits only.
    pub fn parse_seconds(text: &str) -> Result<Self, HistoryConfigError> {
        if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(HistoryConfigError::NotWholeSeconds);
        }
        match text.parse::<u64>() {
            Ok(seconds) => Self::new(Duration::from_secs(seconds)),
            // Digits only, so the one way to fail is a number past u64.
            Err(_) => Err(HistoryConfigError::AboveMaximum),
        }
    }

    pub fn window(&self) -> Duration {
        self.window
    }

    pub fn window_ms(&self) -> u64 {
        // At most 900,000: the constructor refused anything longer.
        self.window.as_millis() as u64
    }
}

/// A recording's label, shown with its start time so a client can tell one
/// daemon's recording from the next. A label, never a secret or capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RecordingId(u32);

impl RecordingId {
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u32 {
        self.0
    }

    /// A new label: the standard library's randomly keyed hasher (keyed from
    /// the operating system once per process) over the start time and PID.
    pub fn fresh(started_at: SystemTime) -> Self {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(
            started_at
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos()),
        );
        hasher.write_u32(std::process::id());
        Self(hasher.finish() as u32)
    }
}

impl std::fmt::Display for RecordingId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:08x}", self.0)
    }
}

/// One daemon incarnation's recording: its label, its wall-clock start and the
/// monotonic instant every sample offset counts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recording {
    id: RecordingId,
    started_at: SystemTime,
    started_mono: Duration,
}

impl Recording {
    /// `started_mono` is read from the same monotonic clock every later
    /// `now` passed to the [`History`] comes from.
    pub fn new(id: RecordingId, started_at: SystemTime, started_mono: Duration) -> Self {
        Self {
            id,
            started_at,
            started_mono,
        }
    }

    pub fn id(&self) -> RecordingId {
        self.id
    }

    pub fn started_at(&self) -> SystemTime {
        self.started_at
    }

    /// The recording's start in Unix milliseconds: the epoch every offset
    /// counts from (PX-072 `GraphSpec::epoch_unix_ms`).
    pub fn epoch_unix_ms(&self) -> Option<u64> {
        let since = self.started_at.duration_since(UNIX_EPOCH).ok()?;
        u64::try_from(since.as_millis()).ok()
    }

    /// The offset of the monotonic instant `now` on this recording's timeline.
    pub fn offset_ms(&self, now: Duration) -> u64 {
        u64::try_from(now.saturating_sub(self.started_mono).as_millis()).unwrap_or(u64::MAX)
    }

    /// The monotonic instant of offset 0.
    pub fn started_mono(&self) -> Duration {
        self.started_mono
    }

    /// The wall-clock time an offset stands for (display only).
    pub fn time_at(&self, offset_ms: u64) -> SystemTime {
        self.started_at
            .checked_add(Duration::from_millis(offset_ms))
            .unwrap_or(self.started_at)
    }
}

/// A process history's series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProcessSeries {
    /// CPU share over the source's interval, percent of one CPU.
    CpuShare,
    /// Resident memory, bytes.
    Resident,
}

impl ProcessSeries {
    pub const ALL: [Self; 2] = [Self::CpuShare, Self::Resident];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn unit(self) -> Unit {
        match self {
            Self::CpuShare => Unit::Percent,
            Self::Resident => Unit::Bytes,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::CpuShare => "CPU",
            Self::Resident => "Resident",
        }
    }
}

const _: () = assert!(ProcessSeries::ALL.len() <= MAX_HISTORY_SERIES_PER_PROCESS);

/// The host summary's series.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostSeries {
    /// Busy share of all logical CPUs, percent.
    CpuBusy,
    /// `MemTotal − MemAvailable`, bytes.
    MemoryUsed,
}

impl HostSeries {
    pub const ALL: [Self; 2] = [Self::CpuBusy, Self::MemoryUsed];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn unit(self) -> Unit {
        match self {
            Self::CpuBusy => Unit::Percent,
            Self::MemoryUsed => Unit::Bytes,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::CpuBusy => "Host CPU",
            Self::MemoryUsed => "Host memory used",
        }
    }
}

/// What one append did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pushed {
    Appended,
    /// The gap that is already ongoing (PX-072 T4).
    Suppressed,
    /// Not after the newest item (PX-072 T1).
    Refused,
}

/// One item of a series: a sample or a gap, and how long the sample's rate was
/// measured, in the room a `(u64, Reading)` takes without it.
#[derive(Debug, Clone, Copy)]
struct Item {
    offset: u64,
    /// The sample; not read where `gap` names one.
    value: f64,
    /// [`Series::measured`].
    over_ms: u32,
    /// The gap's code (1–8), or 0 for a sample.
    gap: u8,
}

impl Item {
    fn new(offset: u64, reading: Reading, over_ms: u32) -> Self {
        let (value, over_ms, gap) = match reading {
            Reading::Sample(value) => (value, over_ms, 0),
            Reading::Gap(reason) => (0.0, 0, reason.code() as u8),
        };
        Self {
            offset,
            value,
            over_ms,
            gap,
        }
    }

    fn reading(self) -> Reading {
        match self.gap {
            0 => Reading::Sample(self.value),
            code => {
                Reading::Gap(GapReason::from_code(code.into()).unwrap_or(GapReason::Unavailable))
            }
        }
    }

    fn get(self) -> (u64, Reading) {
        (self.offset, self.reading())
    }
}

/// One bounded series: samples and gaps in offset order.
#[derive(Debug, Clone)]
pub struct Series {
    items: VecDeque<Item>,
    evicted: u64,
    /// Whether the oldest item is a gap that began before the window and was
    /// re-anchored at the window's edge (see [`Series::expire`]).
    clipped: bool,
    /// Where the stale deadline counts from (profile §5.2 code 7): the
    /// offset of the newest successful read (a sample or a `warming up`
    /// baseline), or of the first item while none succeeded. Kept when its
    /// item ages out, so a window shorter than three intervals cannot keep
    /// moving the deadline.
    last_success: Option<u64>,
    /// Whether a `stale` gap was recorded since that read.
    stale_marked: bool,
}

impl Series {
    fn new() -> Self {
        Self {
            items: VecDeque::with_capacity(MAX_HISTORY_SAMPLES),
            evicted: 0,
            clipped: false,
            last_success: None,
            stale_marked: false,
        }
    }

    /// This series in an allocation of its own, preallocated at the bound (a
    /// plain clone would be as short as its items and grow).
    fn continued(&self) -> Self {
        let mut items = VecDeque::with_capacity(MAX_HISTORY_SAMPLES);
        items.extend(self.items.iter().copied());
        Self { items, ..*self }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Every item, oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (u64, Reading)> + '_ {
        self.items.iter().map(|item| item.get())
    }

    /// Every sample, oldest first, with the milliseconds its rate was measured
    /// over: what it counts for in an average of the time. Zero for a figure
    /// that is no rate.
    pub fn measured(&self) -> impl Iterator<Item = (u64, f64, u32)> + '_ {
        let samples = self.items.iter().filter(|item| item.gap == 0);
        samples.map(|item| (item.offset, item.value, item.over_ms))
    }

    /// Every item, oldest first, in the form `MetricsTxn::replace_series`
    /// takes.
    pub fn readings(&self) -> Vec<(u64, Reading)> {
        self.iter().collect()
    }

    pub fn last(&self) -> Option<(u64, Reading)> {
        self.items.back().map(|item| item.get())
    }

    pub fn first(&self) -> Option<(u64, Reading)> {
        self.items.front().map(|item| item.get())
    }

    /// The offset the stale deadline counts from: the newest successful read
    /// (a sample or a `warming up` baseline, suppressed or not), or the first
    /// item while none succeeded.
    pub fn last_success(&self) -> Option<u64> {
        self.last_success
    }

    /// Items evicted by age or by the sample bound, ever; a gap cut at the
    /// window's edge counts once.
    pub fn evicted(&self) -> u64 {
        self.evicted
    }

    /// Whether the oldest item is a gap that began before the window: kept,
    /// re-anchored at the window's edge, because it lasts into the window.
    pub fn began_before_window(&self) -> bool {
        self.clipped
    }

    /// The newest item at or before `offset`: what the series states at that
    /// instant, since a sample or a gap lasts until the next item (PX-091).
    /// O(log n).
    pub fn at_or_before(&self, offset: u64) -> Option<(u64, Reading)> {
        let after = self.items.partition_point(|item| item.offset <= offset);
        after.checked_sub(1).map(|index| self.items[index].get())
    }

    /// The offset of the newest item strictly before `offset` (PX-091).
    pub fn offset_before(&self, offset: u64) -> Option<u64> {
        let at = self.items.partition_point(|item| item.offset < offset);
        at.checked_sub(1).map(|index| self.items[index].offset)
    }

    /// The offset of the oldest item strictly after `offset` (PX-091).
    pub fn offset_after(&self, offset: u64) -> Option<u64> {
        let at = self.items.partition_point(|item| item.offset <= offset);
        self.items.get(at).map(|item| item.offset)
    }

    /// The allocation this series owns: preallocated at the sample bound.
    pub fn capacity(&self) -> usize {
        self.items.capacity()
    }

    fn heap_bytes(&self) -> usize {
        self.items.capacity() * SAMPLE_BYTES
    }

    /// Drops every item older than `cutoff`, oldest first — except a gap
    /// that lasts into the window: one whose next item, or the series' `end`
    /// when it is the last (`None` while the series still records, so an
    /// ongoing gap), is after `cutoff`. Dropping it would leave the window
    /// claiming nothing was missing where a gap still stands, or empty a
    /// series during an outage longer than the window. It is kept,
    /// re-anchored at `cutoff` — the earliest instant the window states —
    /// and marked as having begun before the window. No item is ever older
    /// than the window, so a series is always within PX-072's T6.
    fn expire(&mut self, cutoff: u64, end: Option<u64>) {
        while let Some(&Item { offset, gap, .. }) = self.items.front() {
            if offset >= cutoff {
                break;
            }
            let until = self.items.get(1).map(|next| next.offset).or(end);
            if gap != 0 && until.is_none_or(|until| until > cutoff) {
                self.items[0].offset = cutoff;
                if !self.clipped {
                    self.clipped = true;
                    self.evicted += 1;
                }
                break;
            }
            self.items.pop_front();
            self.evicted += 1;
            self.clipped = false;
        }
    }

    fn push(&mut self, offset: u64, reading: Reading, window_ms: u64) -> Pushed {
        self.push_measured(offset, reading, 0, window_ms)
    }

    /// [`Self::push`] of a rate measured over `over_ms`.
    fn push_measured(
        &mut self,
        offset: u64,
        reading: Reading,
        over_ms: u32,
        window_ms: u64,
    ) -> Pushed {
        // A value the profile cannot carry is not a value at all.
        let reading = match reading {
            Reading::Sample(value) if !value.is_finite() => Reading::Gap(GapReason::Unavailable),
            reading => reading,
        };
        if let Some((last, previous)) = self.last() {
            if offset <= last {
                return Pushed::Refused;
            }
            if let (Reading::Gap(ongoing), Reading::Gap(next)) = (previous, reading) {
                if ongoing == next {
                    // A repeated `warming up` baseline writes no item but is
                    // still a successful read, so staleness counts from it.
                    if next == GapReason::WarmingUp {
                        self.last_success = Some(offset);
                        self.stale_marked = false;
                    }
                    return Pushed::Suppressed;
                }
            }
        }
        self.expire(offset.saturating_sub(window_ms), None);
        if self.items.len() >= MAX_HISTORY_SAMPLES {
            self.items.pop_front();
            self.evicted += 1;
            self.clipped = false;
        }
        self.items.push_back(Item::new(offset, reading, over_ms));
        match reading {
            Reading::Sample(_) | Reading::Gap(GapReason::WarmingUp) => {
                self.last_success = Some(offset);
                self.stale_marked = false;
            }
            Reading::Gap(GapReason::Stale) => self.stale_marked = true,
            Reading::Gap(_) => {
                self.last_success.get_or_insert(offset);
            }
        }
        Pushed::Appended
    }

    /// Before a read at `now`: where a `stale` gap is due, by PX-072's
    /// `mark_stale_if_due` rule — no successful read (a sample or a `warming
    /// up` baseline; the first item when none succeeded) for `stale_after`
    /// ms, and the ongoing item is neither `stale` nor `paused` — at that
    /// deadline when it is after the newest item, otherwise 1 ms after the
    /// newest item (the deadline passed before it, as after a pause, a resume
    /// and a failed read), so the push is never refused. PX-072 falls back
    /// to its oldest held item once the successful read has aged out; this
    /// store still knows when it was, and counts from it. srtop has no timer, so it is written when the next read arrives,
    /// once per outage: a failed read after it keeps its own reason, and the
    /// next is due only after a successful read.
    fn stale_due(&self, now: u64, stale_after: u64) -> Option<u64> {
        let (last, ongoing) = self.last()?;
        if self.stale_marked
            || matches!(ongoing, Reading::Gap(GapReason::Stale | GapReason::Paused))
        {
            return None;
        }
        let at = self.last_success?.saturating_add(stale_after).max(last + 1);
        (at < now).then_some(at)
    }

    /// Whether `reason` is among the kept items.
    fn holds_gap(&self, reason: GapReason) -> bool {
        self.iter()
            .any(|(_, reading)| reading == Reading::Gap(reason))
    }
}

/// A process instance's run state as one scan read it, or why the scan read
/// none (PX-092-G01).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    /// The state the scan read (`/proc/<pid>/stat` field 3).
    Read(ProcessState),
    /// No state: why none was read. Never shown or compared as a state.
    Gap(GapReason),
}

impl RunState {
    /// The run state of a record's scanned state: an unread one is a gap
    /// with its reason.
    pub fn of(state: &Observed<ProcessState>) -> Self {
        match state {
            Observed::Known(state) => Self::Read(*state),
            Observed::Missing(reason) => Self::Gap(missing_gap(*reason)),
        }
    }

    /// One byte: a state's printable ASCII code (below 0x80), or 0x80 plus a
    /// gap's profile code (1–8).
    fn code(self) -> u8 {
        match self {
            // A printable ASCII character by construction.
            Self::Read(state) => state.code() as u8,
            Self::Gap(reason) => 0x80 | reason.code() as u8,
        }
    }

    /// The inverse of [`RunState::code`]. A byte it never writes reads as an
    /// `unavailable` gap, never as a state.
    fn from_code(code: u8) -> Self {
        if code & 0x80 != 0 {
            Self::Gap(
                GapReason::from_code(u64::from(code & 0x7f)).unwrap_or(GapReason::Unavailable),
            )
        } else {
            ProcessState::from_code(code).map_or(Self::Gap(GapReason::Unavailable), Self::Read)
        }
    }
}

/// One run-state item: where it was read (8 bytes, little-endian) and its
/// [`RunState::code`], in [`STATE_ITEM_BYTES`] with no padding, so four logs
/// at their bound fit the byte budget beside the series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StateItem([u8; 9]);

impl StateItem {
    fn new(offset: u64, state: RunState) -> Self {
        let mut bytes = [0; 9];
        bytes[..8].copy_from_slice(&offset.to_le_bytes());
        bytes[8] = state.code();
        Self(bytes)
    }

    fn offset(self) -> u64 {
        let mut offset = [0; 8];
        offset.copy_from_slice(&self.0[..8]);
        u64::from_le_bytes(offset)
    }

    fn get(self) -> (u64, RunState) {
        (self.offset(), RunState::from_code(self.0[8]))
    }

    fn with_offset(self, offset: u64) -> Self {
        Self::new(offset, RunState::from_code(self.0[8]))
    }
}

/// One process history's run-state change log (PX-092-G01): items in offset
/// order, each in force from the scan that read it until the next item. The
/// same bounds and eviction order as a [`Series`]: at most
/// [`MAX_HISTORY_SAMPLES`] items, preallocated and never reallocated; nothing
/// older than the window, except the item in force at the window's edge,
/// which is kept there and marked as begun before it.
#[derive(Debug, Clone)]
pub struct RunStateLog {
    items: VecDeque<StateItem>,
    evicted: u64,
    /// Whether the oldest item was read before the window and re-anchored
    /// at its edge: its offset is then the edge, not when it was read.
    clipped: bool,
}

impl RunStateLog {
    fn new() -> Self {
        Self {
            items: VecDeque::with_capacity(MAX_HISTORY_SAMPLES),
            evicted: 0,
            clipped: false,
        }
    }

    /// This log in an allocation of its own, preallocated at the bound.
    fn continued(&self) -> Self {
        let mut items = VecDeque::with_capacity(MAX_HISTORY_SAMPLES);
        items.extend(self.items.iter().copied());
        Self { items, ..*self }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Every item, oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (u64, RunState)> + '_ {
        self.items.iter().map(|item| item.get())
    }

    pub fn first(&self) -> Option<(u64, RunState)> {
        self.items.front().map(|item| item.get())
    }

    pub fn last(&self) -> Option<(u64, RunState)> {
        self.items.back().map(|item| item.get())
    }

    /// Items evicted by age or by the item bound, ever; an item cut at the
    /// window's edge counts once.
    pub fn evicted(&self) -> u64 {
        self.evicted
    }

    /// Whether the oldest item was read before the window: kept,
    /// re-anchored at the window's edge, because it lasts into the window.
    pub fn began_before_window(&self) -> bool {
        self.clipped
    }

    /// The newest item at or before `offset`: the run state the latest scan
    /// up to then read (a state or a gap). O(log n).
    pub fn at_or_before(&self, offset: u64) -> Option<(u64, RunState)> {
        let after = self.items.partition_point(|item| item.offset() <= offset);
        after.checked_sub(1).map(|index| self.items[index].get())
    }

    /// The offset of the newest item strictly before `offset`.
    pub fn offset_before(&self, offset: u64) -> Option<u64> {
        let at = self.items.partition_point(|item| item.offset() < offset);
        at.checked_sub(1).map(|index| self.items[index].offset())
    }

    /// The offset of the oldest item strictly after `offset`.
    pub fn offset_after(&self, offset: u64) -> Option<u64> {
        let at = self.items.partition_point(|item| item.offset() <= offset);
        self.items.get(at).map(|item| item.offset())
    }

    /// The allocation this log owns: preallocated at the item bound.
    pub fn capacity(&self) -> usize {
        self.items.capacity()
    }

    fn heap_bytes(&self) -> usize {
        self.items.capacity() * STATE_ITEM_BYTES
    }

    /// Drops every item older than `cutoff`, oldest first, except the one
    /// still in force at `cutoff`: one whose next item, or the log's `end`
    /// when it is the last (`None` while the history still records), is
    /// after `cutoff`. In a change log every item lasts until the next, so
    /// dropping it would leave the window's start with no state or gap at
    /// all while the same state is read at every scan. It is kept,
    /// re-anchored at `cutoff`, and marked as begun before the window.
    fn expire(&mut self, cutoff: u64, end: Option<u64>) {
        while let Some(front) = self.items.front().copied() {
            if front.offset() >= cutoff {
                break;
            }
            let until = self.items.get(1).map(|next| next.offset()).or(end);
            if until.is_none_or(|until| until > cutoff) {
                self.items[0] = front.with_offset(cutoff);
                if !self.clipped {
                    self.clipped = true;
                    self.evicted += 1;
                }
                break;
            }
            self.items.pop_front();
            self.evicted += 1;
            self.clipped = false;
        }
    }

    /// Appends `state` read at `offset`, only when it differs from the
    /// newest item: an unchanging state, or a repeated gap, appends nothing.
    fn push(&mut self, offset: u64, state: RunState, window_ms: u64) -> Pushed {
        if let Some((last, previous)) = self.last() {
            if offset <= last {
                return Pushed::Refused;
            }
            if previous == state {
                return Pushed::Suppressed;
            }
        }
        self.expire(offset.saturating_sub(window_ms), None);
        if self.items.len() >= MAX_HISTORY_SAMPLES {
            self.items.pop_front();
            self.evicted += 1;
            self.clipped = false;
        }
        self.items.push_back(StateItem::new(offset, state));
        Pushed::Appended
    }

    /// Whether `reason` is among the kept items.
    fn holds_gap(&self, reason: GapReason) -> bool {
        self.iter().any(|(_, state)| state == RunState::Gap(reason))
    }
}

/// The series of one subject and when it was last read.
#[derive(Debug, Clone)]
struct Track {
    series: [Series; 2],
    /// The offset of the last read, a failed one included.
    last_read: Option<u64>,
    /// The sampling interval in force at the last read.
    last_interval_ms: u64,
}

impl Track {
    fn new() -> Self {
        Self {
            series: [Series::new(), Series::new()],
            last_read: None,
            last_interval_ms: 0,
        }
    }

    fn heap_bytes(&self) -> usize {
        self.series.iter().map(Series::heap_bytes).sum()
    }

    fn evicted(&self) -> u64 {
        self.series.iter().map(Series::evicted).max().unwrap_or(0)
    }

    /// Appends one read at `now`: exactly one item per series, or, for a
    /// read that is not after the previous read or the newest item (a pause
    /// recorded 1 ms after a sample in its millisecond), nothing at all, and
    /// returns false so the caller counts it. First, a series with no
    /// successful read for `STALE_AFTER_INTERVALS` intervals (the longer of
    /// the interval in force at the previous read and now) records its
    /// `stale` gap ([`Series::stale_due`]). The first reading is a rate
    /// measured over `over_ms`; of one that follows neither a sample nor the
    /// baseline it was measured from (`warming up`) no more than one interval
    /// counts, since a rate first read after a pause or an outage was measured
    /// across it.
    fn record(
        &mut self,
        now: u64,
        interval_ms: u64,
        readings: [Reading; 2],
        over_ms: u32,
        window_ms: u64,
    ) -> bool {
        let newest = self
            .series
            .iter()
            .filter_map(|series| series.last().map(|(offset, _)| offset))
            .chain(self.last_read)
            .max();
        if newest.is_some_and(|newest| now <= newest) {
            return false;
        }
        let stale_after =
            STALE_AFTER_INTERVALS.saturating_mul(interval_ms.max(self.last_interval_ms).max(1));
        for series in &mut self.series {
            if let Some(at) = series.stale_due(now, stale_after) {
                series.push(at, Reading::Gap(GapReason::Stale), window_ms);
            }
        }
        self.last_read = Some(now);
        self.last_interval_ms = interval_ms;
        let measured_from_there = matches!(
            self.series[0].last(),
            Some((_, Reading::Sample(_) | Reading::Gap(GapReason::WarmingUp)))
        );
        let over_ms = if measured_from_there {
            over_ms
        } else {
            over_ms.min(u32::try_from(interval_ms).unwrap_or(u32::MAX))
        };
        for (series, (reading, over_ms)) in self
            .series
            .iter_mut()
            .zip(readings.into_iter().zip([over_ms, 0]))
        {
            series.push_measured(now, reading, over_ms, window_ms);
        }
        true
    }

    /// A `paused` gap at `now`, or 1 ms after the newest item if that is not
    /// earlier, so a pause in the millisecond of the last sample is kept.
    fn pause(&mut self, now: u64, window_ms: u64) {
        for series in &mut self.series {
            let at = series.last().map_or(now, |(last, _)| now.max(last + 1));
            series.push(at, Reading::Gap(GapReason::Paused), window_ms);
        }
    }

    /// Age eviction at `now`; `end` is when the history ended, if it did.
    fn expire(&mut self, now: u64, window_ms: u64, end: Option<u64>) {
        for series in &mut self.series {
            series.expire(now.saturating_sub(window_ms), end);
        }
    }
}

/// What a sample says of one watched process.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Observation {
    /// The scan read its record: its figures and its run state (PX-092-G01).
    Read {
        cpu: Reading,
        /// How long `cpu` was measured over, in milliseconds
        /// ([`cpu_over_ms`]).
        cpu_over_ms: u32,
        resident: Reading,
        state: RunState,
    },
    /// The scan did not read it, for this reason (a failed scan: collector
    /// error; a record the scan could not account for: unavailable).
    Missing(GapReason),
    /// A scan established that it left. Only an established exit ends a
    /// history; any other departure is `Missing(Unavailable)`.
    Left(Departure),
}

/// One watched process as a sample sees it, in watch priority order.
#[derive(Debug, Clone)]
pub struct Watched {
    pub key: ProcessKey,
    /// The PID or TID and process name; cut to [`MAX_SUBJECT_BYTES`].
    pub subject: String,
    pub observation: Observation,
}

/// Why a watched process is not recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// [`MAX_HISTORY_PROCESSES`] histories exist.
    ProcessLimit,
    /// Its allocation would take the store past [`MAX_HISTORY_BYTES`].
    ByteBudget,
}

/// One watched process instance's history.
#[derive(Debug, Clone)]
pub struct ProcessHistory {
    key: ProcessKey,
    subject: String,
    since_ms: u64,
    ended: Option<(u64, Departure)>,
    track: Track,
    /// Its run state (PX-092-G01).
    state: RunStateLog,
}

impl ProcessHistory {
    fn new(key: &ProcessKey, subject: &str, now: u64) -> Self {
        Self {
            key: key.clone(),
            subject: cut(subject, MAX_SUBJECT_BYTES),
            since_ms: now,
            ended: None,
            track: Track::new(),
            state: RunStateLog::new(),
        }
    }

    /// A copy that goes on by itself, its allocations at their bounds: the
    /// live history of a selected process whose recording was stopped.
    fn continued(&self) -> Self {
        Self {
            track: Track {
                series: [
                    self.track.series[0].continued(),
                    self.track.series[1].continued(),
                ],
                ..self.track
            },
            state: self.state.continued(),
            ..self.clone()
        }
    }

    /// Takes one sample's `observation` at `now`: a read, a gap, or the
    /// established exit that ends this history. Returns false when a read
    /// was not after everything kept and recorded nothing.
    fn observe(
        &mut self,
        observation: Option<Observation>,
        now: u64,
        interval_ms: u64,
        window_ms: u64,
    ) -> bool {
        if self.ended.is_some() {
            return true;
        }
        let gap = |reason| {
            (
                [Reading::Gap(reason), Reading::Gap(reason)],
                RunState::Gap(reason),
            )
        };
        let over_ms = match observation {
            Some(Observation::Read { cpu_over_ms, .. }) => cpu_over_ms,
            _ => 0,
        };
        let (readings, state) = match observation {
            Some(Observation::Read {
                cpu,
                resident,
                state,
                ..
            }) => ([cpu, resident], state),
            Some(Observation::Left(departure)) if departure.exited() => {
                self.ended = Some((now, departure));
                return true;
            }
            Some(Observation::Missing(reason)) => gap(reason),
            // Not established as an exit: unknown, not ended.
            Some(Observation::Left(_)) | None => gap(GapReason::Unavailable),
        };
        self.record(now, interval_ms, readings, over_ms, state, window_ms)
    }

    /// Goes on at `now` after the time since `stopped`, in which nothing was
    /// recorded: a `paused` gap. Of `live`, its process's live history, it
    /// takes what was read since the process was selected again; a live
    /// history that only went on when this one stopped (it began before) read
    /// nothing that belongs here.
    fn resume(&mut self, live: Option<&ProcessHistory>, stopped: u64, now: u64, window_ms: u64) {
        let anew = live.filter(|live| live.since_ms > stopped);
        if now > stopped {
            for (index, series) in self.track.series.iter_mut().enumerate() {
                let gap = series.last().map_or(stopped, |(at, _)| stopped.max(at + 1));
                let more = anew.and_then(|live| live.track.series[index].first());
                if more.is_none_or(|(first, _)| first > gap) {
                    series.push(gap, Reading::Gap(GapReason::Paused), window_ms);
                }
            }
            // After the last read too: the state it read is in force there.
            let last = self
                .state
                .last()
                .map(|(at, _)| at)
                .max(self.track.last_read);
            let gap = last.map_or(stopped, |at| stopped.max(at + 1));
            let more = anew.and_then(|live| live.state.first());
            if more.is_none_or(|(first, _)| first > gap) {
                self.state
                    .push(gap, RunState::Gap(GapReason::Paused), window_ms);
            }
        }
        if let Some(live) = anew {
            for (series, more) in self.track.series.iter_mut().zip(&live.track.series) {
                for item in &more.items {
                    let (at, reading) = item.get();
                    series.push_measured(at, reading, item.over_ms, window_ms);
                }
            }
            for (at, state) in live.state.iter() {
                self.state.push(at, state, window_ms);
            }
        }
        if let Some(live) = live {
            self.track.last_read = self.track.last_read.max(live.track.last_read);
            self.track.last_interval_ms = live.track.last_interval_ms;
            self.subject.clone_from(&live.subject);
        }
    }

    /// Its run-state change log (PX-092-G01).
    pub fn run_state(&self) -> &RunStateLog {
        &self.state
    }

    /// Appends one read at `now` to the series ([`Track::record`]) and the
    /// run-state log, or nothing at all when it is not after everything
    /// kept (returns false). Before the state, a `stale` gap when no scan
    /// read the process for `STALE_AFTER_INTERVALS` intervals (the longer of
    /// the interval at the previous read and now) while a state was in force,
    /// at that deadline: a read state never stands for a span no scan read.
    fn record(
        &mut self,
        now: u64,
        interval_ms: u64,
        readings: [Reading; 2],
        over_ms: u32,
        state: RunState,
        window_ms: u64,
    ) -> bool {
        if self.state.last().is_some_and(|(last, _)| now <= last) {
            return false;
        }
        let previous_read = self.track.last_read;
        let previous_interval = self.track.last_interval_ms;
        if !self
            .track
            .record(now, interval_ms, readings, over_ms, window_ms)
        {
            return false;
        }
        if let (Some(read), Some((last, RunState::Read(_)))) = (previous_read, self.state.last()) {
            let after =
                STALE_AFTER_INTERVALS.saturating_mul(interval_ms.max(previous_interval).max(1));
            let due = read.saturating_add(after).max(last + 1);
            if due < now {
                self.state
                    .push(due, RunState::Gap(GapReason::Stale), window_ms);
            }
        }
        self.state.push(now, state, window_ms);
        true
    }

    /// A `paused` gap in every series and the run-state log: after the
    /// newest item and after the last read, so a state read in the
    /// millisecond of the pause stays in force at that read.
    fn pause(&mut self, now: u64, window_ms: u64) {
        self.track.pause(now, window_ms);
        let at = self.state.last().map_or(now, |(last, _)| now.max(last + 1));
        let at = match self.track.last_read {
            Some(read) if read >= at => read + 1,
            _ => at,
        };
        self.state
            .push(at, RunState::Gap(GapReason::Paused), window_ms);
    }

    /// Age eviction at `now` of the series and the run-state log.
    fn expire(&mut self, now: u64, window_ms: u64) {
        let end = self.ended.map(|(at, _)| at);
        self.track.expire(now, window_ms, end);
        self.state.expire(now.saturating_sub(window_ms), end);
    }

    pub fn key(&self) -> &ProcessKey {
        &self.key
    }

    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// The offset of the first sample applied while it was watched: where
    /// this recording of it starts.
    pub fn since_ms(&self) -> u64 {
        self.since_ms
    }

    /// When a scan established that it left, and how: the history is
    /// read-only from then on.
    pub fn ended(&self) -> Option<(u64, Departure)> {
        self.ended
    }

    pub fn series(&self, series: ProcessSeries) -> &Series {
        &self.track.series[series.index()]
    }

    /// The gap reasons among the kept items of every series and the
    /// run-state log, in code order.
    pub fn gap_reasons(&self) -> Vec<GapReason> {
        GapReason::ALL
            .into_iter()
            .filter(|reason| {
                self.track.series.iter().any(|s| s.holds_gap(*reason))
                    || self.state.holds_gap(*reason)
            })
            .collect()
    }

    /// The most items any of its series or its run-state log evicted.
    pub fn evicted(&self) -> u64 {
        self.track.evicted().max(self.state.evicted())
    }

    /// Whether nothing is kept: no series item and no run-state item.
    pub fn is_empty(&self) -> bool {
        self.track.series.iter().all(Series::is_empty) && self.state.is_empty()
    }

    /// Where a `stale` gap of `series` is due on the recording's timeline,
    /// by the same rule the next read applies ([`Series`]'s `stale_due`: no
    /// successful read for `STALE_AFTER_INTERVALS` intervals of the longer
    /// of `interval_ms` and the interval at the last read, and the ongoing
    /// item neither `stale` nor `paused`), or `None` when none is due: what
    /// the dashboard's drill-down timer marks between reads (PX-073-G01,
    /// PX-090 hand-off (c)). An ended history is never stale.
    pub fn stale_deadline(&self, series: ProcessSeries, interval_ms: u64) -> Option<u64> {
        if self.ended.is_some() {
            return None;
        }
        let kept = &self.track.series[series.index()];
        let (last, ongoing) = kept.last()?;
        if kept.stale_marked
            || matches!(ongoing, Reading::Gap(GapReason::Stale | GapReason::Paused))
        {
            return None;
        }
        let after = interval_ms
            .max(self.track.last_interval_ms)
            .saturating_mul(STALE_AFTER_INTERVALS);
        Some(kept.last_success?.saturating_add(after).max(last + 1))
    }

    /// Whether a series' or the run-state log's oldest kept item is a gap
    /// that began before the window (re-anchored at its edge).
    pub fn gap_began_before_window(&self) -> bool {
        self.track.series.iter().any(Series::began_before_window)
            || (self.state.began_before_window()
                && matches!(self.state.first(), Some((_, RunState::Gap(_)))))
    }

    /// The most a history of `key` owns on the heap, known before there is
    /// one: with its name at its bound, to which it may grow without asking.
    fn heap_bytes_of(key: &ProcessKey) -> usize {
        key_heap_bytes(key)
            + MAX_SUBJECT_BYTES
            + ProcessSeries::ALL.len() * MAX_HISTORY_SAMPLES * SAMPLE_BYTES
            + MAX_HISTORY_SAMPLES * STATE_ITEM_BYTES
    }

    fn heap_bytes(&self) -> usize {
        key_heap_bytes(&self.key)
            + self.subject.capacity()
            + self.track.heap_bytes()
            + self.state.heap_bytes()
    }
}

/// One recording the user started (PX-073-G20).
#[derive(Debug, Clone)]
pub struct Recorded {
    /// Its place among [`MAX_RECORDINGS`], its own while it is held.
    slot: usize,
    /// Which start of a recording this is, of all in this store: another
    /// recording in the same place, or this one started again, has another.
    generation: u64,
    history: ProcessHistory,
    /// Where the user stopped it.
    stopped: Option<u64>,
    /// When it last took a new name of its process.
    renamed_ms: Option<u64>,
}

/// Whether a recording still takes samples, and if not, since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordedState {
    Recording,
    /// The user stopped it at this offset.
    Stopped(u64),
    /// A scan at this offset established that its process left.
    Ended(u64, Departure),
}

impl Recorded {
    pub fn slot(&self) -> usize {
        self.slot
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Calls it `subject` from `now` on, at most once per
    /// [`RENAME_INTERVAL_MS`]: a process that renames itself at every sample
    /// does not have its lines renamed at every sample.
    fn rename(&mut self, subject: &str, now: u64) {
        let subject = cut(subject, MAX_SUBJECT_BYTES);
        let due = self
            .renamed_ms
            .is_none_or(|at| now >= at.saturating_add(RENAME_INTERVAL_MS));
        if due && subject != self.history.subject {
            self.history.subject = subject;
            self.renamed_ms = Some(now);
        }
    }

    pub fn key(&self) -> &ProcessKey {
        &self.history.key
    }

    pub fn history(&self) -> &ProcessHistory {
        &self.history
    }

    pub fn state(&self) -> RecordedState {
        match (self.stopped, self.history.ended) {
            (Some(at), _) => RecordedState::Stopped(at),
            (None, Some((at, departure))) => RecordedState::Ended(at, departure),
            (None, None) => RecordedState::Recording,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.state() == RecordedState::Recording
    }

    fn end(&self) -> Option<u64> {
        match self.state() {
            RecordedState::Recording => None,
            RecordedState::Stopped(at) | RecordedState::Ended(at, _) => Some(at),
        }
    }
}

/// Why a recording of a process was not started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRefusal {
    /// It is being recorded.
    Recording,
    /// It left: only a running process can be recorded.
    Ended,
    /// [`MAX_RECORDINGS`] recordings are held, and none is ever dropped to
    /// make room.
    Full,
    /// Its history would take the store past [`MAX_RECORDINGS_BYTES`].
    Memory,
}

/// Counts of what the store did, for tests and evidence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryCounters {
    /// Histories started.
    pub started: u64,
    /// Histories dropped because their process was no longer watched.
    pub dropped_unwatched: u64,
    /// Admissions refused by the process limit or the byte budget.
    pub refused: u64,
    /// Reads that were not after the previous read and recorded nothing.
    pub not_after: u64,
}

/// The store: one per srtop instance.
#[derive(Debug)]
pub struct History {
    config: HistoryConfig,
    recording: Recording,
    processes: Vec<ProcessHistory>,
    /// The limited host summary, or `None` once the dashboard's host panels
    /// own those figures (PX-073-G01, [`History::without_host_summary`]):
    /// the same two host series are never kept twice.
    host: Option<Track>,
    /// The refused keys' digests (a key itself could be what did not fit).
    refused: Vec<(u64, Refusal)>,
    counters: HistoryCounters,
    /// Whether the user starts the recordings (PX-073-G20): `processes` is
    /// then the selected process's live history alone.
    by_hand: bool,
    /// The recordings the user started, in the order they were started.
    recordings: Vec<Recorded>,
    /// The [`Recorded::generation`] of the newest start.
    generation: u64,
}

impl History {
    pub fn new(config: HistoryConfig, recording: Recording) -> Self {
        Self {
            config,
            recording,
            processes: Vec::with_capacity(MAX_HISTORY_PROCESSES),
            host: Some(Track::new()),
            refused: Vec::with_capacity(MAX_REFUSED),
            counters: HistoryCounters::default(),
            by_hand: false,
            recordings: Vec::new(),
            generation: 0,
        }
    }

    /// Has the user start the recordings (PX-073-G20, see the module rules):
    /// what the dashboard's window does. Without a host summary, which its
    /// cards keep.
    pub fn by_hand(mut self) -> Self {
        self.by_hand = true;
        self.recordings.reserve_exact(MAX_RECORDINGS);
        self.without_host_summary()
    }

    pub fn is_by_hand(&self) -> bool {
        self.by_hand
    }

    /// The recordings held, in the order they were started.
    pub fn recordings(&self) -> &[Recorded] {
        &self.recordings
    }

    /// The recording of exactly this process instance, whatever its state.
    pub fn recorded(&self, key: &ProcessKey) -> Option<&Recorded> {
        self.recordings.iter().find(|entry| entry.key() == key)
    }

    /// Whether this process instance is being recorded now.
    pub fn is_recording(&self, key: &ProcessKey) -> bool {
        self.recorded(key).is_some_and(Recorded::is_recording)
    }

    /// Every history that takes samples or ended with its process: the
    /// watched processes', and the recordings the user did not stop.
    pub fn observed(&self) -> impl Iterator<Item = &ProcessHistory> {
        self.processes.iter().chain(
            self.recordings
                .iter()
                .filter(|entry| entry.stopped.is_none())
                .map(Recorded::history),
        )
    }

    /// Why a recording of `key` cannot be started now, if it cannot.
    pub fn start_refusal(&self, key: &ProcessKey) -> Option<StartRefusal> {
        let live = self.processes.iter().find(|entry| &entry.key == key);
        match self.recorded(key).map(Recorded::state) {
            Some(RecordedState::Recording) => Some(StartRefusal::Recording),
            Some(RecordedState::Ended(..)) => Some(StartRefusal::Ended),
            _ if live.is_some_and(|live| live.ended.is_some()) => Some(StartRefusal::Ended),
            Some(RecordedState::Stopped(_)) => None,
            None if self.recordings.len() >= MAX_RECORDINGS => Some(StartRefusal::Full),
            None if !self.start_fits(key) => Some(StartRefusal::Memory),
            None => None,
        }
    }

    /// Whether a recording of `key` fits beside the others with what may
    /// still come: the live history that goes on where one of them is
    /// stopped. Only one process is live at a time.
    fn start_fits(&self, key: &ProcessKey) -> bool {
        let held = || {
            self.recordings
                .iter()
                .map(Recorded::key)
                .chain(std::iter::once(key))
                .map(ProcessHistory::heap_bytes_of)
        };
        self.own_bytes() + held().sum::<usize>() + held().max().unwrap_or(0) <= self.byte_limit()
    }

    /// Whether a live history of `key` fits beside the recordings.
    fn live_fits(&self, key: &ProcessKey) -> bool {
        let keys = self.recordings.iter().map(Recorded::key);
        let held: usize = keys
            .chain(std::iter::once(key))
            .map(ProcessHistory::heap_bytes_of)
            .sum();
        self.own_bytes() + held <= self.byte_limit()
    }

    /// The [`Recorded::generation`] of the newest start there was.
    pub fn newest_start(&self) -> u64 {
        self.generation
    }

    /// Starts recording `key` at `now`. What its live history already holds
    /// is the recording's beginning; a stopped recording of the same instance
    /// goes on. Nothing is dropped to make room. `subject` names it when it
    /// has no live history yet.
    pub fn start(
        &mut self,
        now: Duration,
        key: &ProcessKey,
        subject: &str,
    ) -> Result<(), StartRefusal> {
        if let Some(refusal) = self.start_refusal(key) {
            return Err(refusal);
        }
        let now = self.recording.offset_ms(now);
        let window_ms = self.window_ms();
        let live = self
            .processes
            .iter()
            .position(|entry| &entry.key == key)
            .map(|index| self.processes.remove(index));
        // One that is no longer selected is no longer live.
        self.processes.clear();
        self.generation += 1;
        if let Some(entry) = self.recordings.iter_mut().find(|entry| entry.key() == key) {
            entry.generation = self.generation;
            let stopped = entry.stopped.take().unwrap_or(now);
            entry.history.resume(live.as_ref(), stopped, now, window_ms);
            entry.history.expire(now, window_ms);
            return Ok(());
        }
        let history = live.unwrap_or_else(|| ProcessHistory::new(key, subject, now));
        let slot = (0..MAX_RECORDINGS)
            .find(|slot| self.recordings.iter().all(|entry| entry.slot != *slot))
            .ok_or(StartRefusal::Full)?;
        self.recordings.push(Recorded {
            slot,
            generation: self.generation,
            history,
            stopped: None,
            renamed_ms: None,
        });
        self.counters.started += 1;
        Ok(())
    }

    /// The selection is `key` from now on, or nothing (PX-073-G20): the live
    /// history of any other process ends here, not at the next sample, which
    /// does not see a selection that left and came back between two. Only
    /// where the user starts the recordings.
    pub fn select(&mut self, key: Option<&ProcessKey>) {
        if self.by_hand {
            self.processes.retain(|entry| Some(&entry.key) == key);
        }
    }

    /// Stops the recording of `key` at `now`: it takes nothing more and is
    /// kept whole. While its process is still `selected`, the live history
    /// goes on from where the recording was. Returns whether it was being
    /// recorded.
    pub fn stop(&mut self, now: Duration, key: &ProcessKey, selected: bool) -> bool {
        let now = self.recording.offset_ms(now);
        let Some(entry) = self
            .recordings
            .iter_mut()
            .find(|entry| entry.key() == key && entry.is_recording())
        else {
            return false;
        };
        entry.stopped = Some(now);
        if selected {
            // Within the bound: its room was kept when it was started.
            self.processes.clear();
            self.processes.push(entry.history.continued());
        }
        true
    }

    /// Removes the stopped or ended recording in `slot`. One that still
    /// records is refused: it is stopped first. Returns whether one went.
    pub fn remove(&mut self, slot: usize) -> bool {
        let before = self.recordings.len();
        self.recordings
            .retain(|entry| entry.slot != slot || entry.is_recording());
        self.recordings.len() < before
    }

    fn byte_limit(&self) -> usize {
        if self.by_hand {
            MAX_RECORDINGS_BYTES
        } else {
            MAX_HISTORY_BYTES
        }
    }

    pub fn config(&self) -> HistoryConfig {
        self.config
    }

    pub fn recording(&self) -> &Recording {
        &self.recording
    }

    pub fn window_ms(&self) -> u64 {
        self.config.window_ms()
    }

    /// Every process history, in admission order.
    pub fn processes(&self) -> &[ProcessHistory] {
        &self.processes
    }

    /// The history of exactly this process instance: what its graphs show.
    /// A recording the user stopped is no longer it; its process's live
    /// history is.
    pub fn get(&self, key: &ProcessKey) -> Option<&ProcessHistory> {
        self.observed().find(|entry| &entry.key == key)
    }

    /// The host summary's series, or `None` when this store keeps no host
    /// summary ([`History::without_host_summary`]).
    pub fn host(&self, series: HostSeries) -> Option<&Series> {
        self.host.as_ref().map(|host| &host.series[series.index()])
    }

    /// Stops keeping the host summary and frees it (PX-073-G01): the
    /// dashboard's CPU and memory panels record the same two figures, from
    /// the same scan, as metrics-profile series, so the history keeps only
    /// the watched processes (PX-090 hand-off (b): never both).
    pub fn without_host_summary(mut self) -> Self {
        self.host = None;
        self
    }

    /// Whether this store keeps the host summary.
    pub fn keeps_host_summary(&self) -> bool {
        self.host.is_some()
    }

    /// Why this instance was refused at the last sample, if it was.
    pub fn refusal(&self, key: &ProcessKey) -> Option<Refusal> {
        let digest = digest(key);
        self.refused
            .iter()
            .find(|(refused, _)| *refused == digest)
            .map(|(_, refusal)| *refusal)
    }

    pub fn counters(&self) -> HistoryCounters {
        self.counters
    }

    /// Every byte this store owns: itself, and every allocation it holds,
    /// counted from the allocations' real capacities.
    pub fn bytes(&self) -> usize {
        self.own_bytes()
            + self
                .processes
                .iter()
                .chain(self.recordings.iter().map(Recorded::history))
                .map(ProcessHistory::heap_bytes)
                .sum::<usize>()
    }

    /// [`Self::bytes`] without what the process histories own.
    fn own_bytes(&self) -> usize {
        size_of::<Self>()
            + self.processes.capacity() * size_of::<ProcessHistory>()
            + self.recordings.capacity() * size_of::<Recorded>()
            + self.host.as_ref().map_or(0, Track::heap_bytes)
            + self.refused.capacity() * size_of::<(u64, Refusal)>()
    }

    /// Applies one accepted sample taken at the monotonic instant `now`:
    /// the watched set changes first (see the module rules), then the host
    /// summary and every recording history take this sample's readings, and
    /// every series drops what is older than the window.
    pub fn record(
        &mut self,
        now: Duration,
        interval: Duration,
        host: [Reading; 2],
        watched: &[Watched],
    ) {
        let now = self.recording.offset_ms(now);
        let interval_ms = u64::try_from(interval.as_millis()).unwrap_or(u64::MAX);
        let window_ms = self.window_ms();
        self.rewatch(now, watched);
        if let Some(track) = &mut self.host {
            // No average of the host's figures is kept, so neither is the time
            // its rate was measured over.
            if !track.record(now, interval_ms, host, 0, window_ms) {
                self.counters.not_after += 1;
            }
        }
        let observation = |key: &ProcessKey| watched.iter().find(|watched| &watched.key == key);
        for entry in &mut self.processes {
            let observed = observation(&entry.key).map(|watched| watched.observation);
            if !entry.observe(observed, now, interval_ms, window_ms) {
                self.counters.not_after += 1;
            }
            entry.expire(now, window_ms);
        }
        for entry in &mut self.recordings {
            if !entry.is_recording() {
                continue;
            }
            let watched = observation(entry.key());
            let observed = watched.map(|watched| watched.observation);
            // It is called what its process is called now.
            if let Some(watched) = watched {
                entry.rename(&watched.subject, now);
            }
            if !entry.history.observe(observed, now, interval_ms, window_ms) {
                self.counters.not_after += 1;
            }
            if entry.is_recording() {
                entry.history.expire(now, window_ms);
            }
        }
        self.expire_recordings(now);
        if let Some(track) = &mut self.host {
            track.expire(now, window_ms, None);
        }
    }

    /// The view paused at `now` (PX-015): every series that is still
    /// recording gets a `paused` gap, which lasts until the next sample.
    pub fn pause(&mut self, now: Duration) {
        let now = self.recording.offset_ms(now);
        let window_ms = self.window_ms();
        if let Some(track) = &mut self.host {
            track.pause(now, window_ms);
        }
        for entry in self.processes.iter_mut().chain(
            self.recordings
                .iter_mut()
                .filter(|entry| entry.is_recording())
                .map(|entry| &mut entry.history),
        ) {
            if entry.ended.is_none() {
                entry.pause(now, window_ms);
            }
        }
    }

    /// Drops the recordings whose end is older than the window at `now`, by
    /// the clock: no sample passes while the view is paused or a scan hangs.
    /// Returns whether one went.
    pub fn expire_ended(&mut self, now: Duration) -> bool {
        let now = self.recording.offset_ms(now);
        let held = self.recordings.len();
        self.expire_recordings(now);
        self.recordings.len() < held
    }

    /// The monotonic instant at which [`Self::expire_ended`] next drops a
    /// recording, if one has ended.
    pub fn next_expiry(&self) -> Option<Duration> {
        let end = self.recordings.iter().filter_map(Recorded::end).min()?;
        let past = end.saturating_add(self.window_ms()).saturating_add(1);
        Some(self.recording.started_mono() + Duration::from_millis(past))
    }

    /// Drops every recording whose end is older than the window at `now`: a
    /// stopped or ended recording is kept whole until then, so nothing of it
    /// ages away while it is compared.
    fn expire_recordings(&mut self, now: u64) {
        let window_ms = self.window_ms();
        self.recordings.retain(|entry| {
            entry
                .end()
                .is_none_or(|end| end.saturating_add(window_ms) >= now)
        });
    }

    /// Drops what is older than the window at `now`, without a sample; a gap
    /// that lasts into the window is kept at its edge ([`Series::expire`]).
    pub fn expire(&mut self, now: Duration) {
        let now = self.recording.offset_ms(now);
        let window_ms = self.window_ms();
        if let Some(track) = &mut self.host {
            track.expire(now, window_ms, None);
        }
        for entry in self.processes.iter_mut().chain(
            self.recordings
                .iter_mut()
                .filter(|entry| entry.is_recording())
                .map(|entry| &mut entry.history),
        ) {
            entry.expire(now, window_ms);
        }
        self.expire_recordings(now);
    }

    /// Drops the histories no longer watched and admits the newly watched,
    /// in priority order, within the process limit and the byte budget.
    fn rewatch(&mut self, now: u64, watched: &[Watched]) {
        let before = self.processes.len();
        self.processes
            .retain(|entry| watched.iter().any(|watched| watched.key == entry.key));
        self.counters.dropped_unwatched += (before - self.processes.len()) as u64;
        self.refused.clear();
        for candidate in watched {
            // What is being recorded needs no history of its own beside it.
            if self.get(&candidate.key).is_some() || self.refusal(&candidate.key).is_some() {
                continue;
            }
            // An instance that already left has nothing left to record.
            if matches!(candidate.observation, Observation::Left(departure) if departure.exited()) {
                continue;
            }
            let refusal = if self.processes.len() >= MAX_HISTORY_PROCESSES {
                Some(Refusal::ProcessLimit)
            } else {
                let entry = ProcessHistory::new(&candidate.key, &candidate.subject, now);
                let fits = if self.by_hand {
                    self.live_fits(&candidate.key)
                } else {
                    self.bytes() + entry.heap_bytes() <= self.byte_limit()
                };
                if !fits {
                    Some(Refusal::ByteBudget)
                } else {
                    self.processes.push(entry);
                    self.counters.started += 1;
                    None
                }
            };
            if let Some(refusal) = refusal {
                self.counters.refused += 1;
                if self.refused.len() < MAX_REFUSED {
                    self.refused.push((digest(&candidate.key), refusal));
                }
            }
        }
    }
}

/// A fixed digest of a key, so a refusal is remembered without keeping the
/// key. A collision could only misword the inspector line.
/// `text` cut to at most `limit` encoded bytes, cut mark included.
fn cut(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        text.to_string()
    } else {
        crate::bounded(text, limit - '…'.len_utf8())
    }
}

fn digest(key: &ProcessKey) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

fn creation_heap_bytes(creation: &CreationToken) -> usize {
    match creation {
        CreationToken::LinuxBootTicks(_) => 0,
        CreationToken::Opaque(token) => token.capacity(),
    }
}

/// The heap a key owns: its strings' allocations.
fn key_heap_bytes(key: &ProcessKey) -> usize {
    key.source.0.capacity()
        + match &key.host {
            Observed::Known(host) => host.0.capacity(),
            Observed::Missing(_) => 0,
        }
        + match &key.boot {
            Observed::Known(boot) => boot.0.capacity(),
            Observed::Missing(_) => 0,
        }
        + creation_heap_bytes(&key.creation)
        + key
            .thread
            .as_ref()
            .map_or(0, |thread| creation_heap_bytes(&thread.creation))
}

pub(crate) fn missing_gap(reason: MissingReason) -> GapReason {
    match reason {
        MissingReason::Unavailable => GapReason::Unavailable,
        MissingReason::Denied => GapReason::Denied,
    }
}

pub(crate) fn figure_gap(gap: FigureGap) -> GapReason {
    match gap {
        FigureGap::NotProvided => GapReason::NotProvided,
        FigureGap::Unread(reason) => missing_gap(reason),
        FigureGap::Unusable => GapReason::Unavailable,
    }
}

/// A process's CPU share as the table shows it (tenths of a percent of one
/// CPU), or the gap that says why there is none.
pub fn cpu_reading(usage: &CpuUsage) -> Reading {
    match usage {
        CpuUsage::Measured(interval) => match crate::metric::cpu_tenths_of_percent(interval) {
            Some(tenths) => Reading::Sample(tenths as f64 / 10.0),
            None => Reading::Gap(GapReason::Unavailable),
        },
        CpuUsage::WarmingUp => Reading::Gap(GapReason::WarmingUp),
        CpuUsage::Missing(reason) => Reading::Gap(missing_gap(*reason)),
    }
}

/// How long the share [`cpu_reading`] gives was measured, in milliseconds.
pub fn cpu_over_ms(usage: &CpuUsage) -> u32 {
    match usage {
        CpuUsage::Measured(interval) => {
            u32::try_from(interval.elapsed.as_millis()).unwrap_or(u32::MAX)
        }
        CpuUsage::WarmingUp | CpuUsage::Missing(_) => 0,
    }
}

/// A process's resident memory in bytes, or why it was not read. A known
/// zero stays a zero; an unread value is never one.
pub fn resident_reading(resident: &Observed<u64>) -> Reading {
    match resident {
        Observed::Known(bytes) => Reading::Sample(*bytes as f64),
        Observed::Missing(reason) => Reading::Gap(missing_gap(*reason)),
    }
}

/// The host summary's readings from one scan's system figures.
pub fn host_readings(system: &SystemSample) -> [Reading; 2] {
    let cpu = match &system.cpu {
        SystemCpu::Measured(interval) if interval.total > 0 && interval.busy <= interval.total => {
            let tenths = u128::from(interval.busy) * 1000 / u128::from(interval.total);
            Reading::Sample(tenths as f64 / 10.0)
        }
        SystemCpu::Measured(_) => Reading::Gap(GapReason::Unavailable),
        // A new baseline: nothing to divide yet.
        SystemCpu::WarmingUp | SystemCpu::Interrupted => Reading::Gap(GapReason::WarmingUp),
        SystemCpu::Missing(gap) => Reading::Gap(figure_gap(*gap)),
    };
    let memory = match &system.memory {
        Ok(memory) if memory.available <= memory.total => {
            Reading::Sample((memory.total - memory.available) as f64)
        }
        Ok(_) => Reading::Gap(GapReason::Unavailable),
        Err(gap) => Reading::Gap(figure_gap(*gap)),
    };
    [cpu, memory]
}

/// The host summary's readings for a scan that failed.
pub const FAILED_HOST_READINGS: [Reading; 2] = [
    Reading::Gap(GapReason::CollectorError),
    Reading::Gap(GapReason::CollectorError),
];

/// The inspector's target as the history line describes it.
#[derive(Debug, Clone, Copy)]
pub struct LineTarget<'a> {
    pub key: &'a ProcessKey,
    pub subject: &'a str,
    /// How it left the collection, if it did.
    pub departed: Option<Departure>,
}

pub(crate) fn gap_phrase(reason: GapReason) -> &'static str {
    match reason {
        GapReason::WarmingUp => "warming up",
        GapReason::Unavailable => "unavailable",
        GapReason::Denied => "permission denied",
        GapReason::NotProvided => "not provided",
        GapReason::NoneConfigured => "none configured",
        GapReason::CollectorError => "collector error",
        GapReason::Stale => "stale",
        GapReason::Paused => "paused",
    }
}

pub(crate) fn window_text(window_ms: u64) -> String {
    if window_ms.is_multiple_of(60_000) {
        format!("{} min", window_ms / 60_000)
    } else if window_ms.is_multiple_of(1000) {
        format!("{} s", window_ms / 1000)
    } else {
        format!("{window_ms} ms")
    }
}

fn utc(time: SystemTime) -> String {
    crate::metric::format_utc(time).unwrap_or_else(|| "before 1970".to_string())
}

/// The inspector's history line (node [`crate::INSPECTOR_HISTORY`]): the
/// recording's identifier, start and window, then what was recorded for the
/// target. It changes only when that state changes — never per sample — so
/// an unchanging host still produces an idle wire (§12.2).
pub fn line(history: Option<&History>, target: Option<LineTarget<'_>>, paused: bool) -> String {
    let Some(history) = history else {
        return OFF_LINE.to_string();
    };
    if history.by_hand {
        return by_hand_line(history);
    }
    let recording = history.recording();
    let window = window_text(history.window_ms());
    let header = format!(
        "Process history: recording {} started {}, kept up to {window}; nothing is kept across restarts",
        recording.id(),
        utc(recording.started_at()),
    );
    let Some(target) = target else {
        // A process followed with nothing selected is still recorded: say so.
        let others = history
            .processes()
            .iter()
            .filter(|entry| entry.ended().is_none())
            .count();
        let others = match others {
            0 => String::new(),
            1 => "; 1 other watched process is being recorded".to_string(),
            count => format!("; {count} other watched processes are being recorded"),
        };
        return cut(
            &format!("{header} · select a process to see what was recorded for it{others}"),
            MAX_HISTORY_LINE_BYTES,
        );
    };
    let body = match history.get(target.key) {
        Some(entry) => {
            let since = utc(recording.time_at(entry.since_ms()));
            let mut text = match entry.ended() {
                Some((at, departure)) => format!(
                    "recorded from {since} until a scan at {} found it {}",
                    utc(recording.time_at(at)),
                    departure.verdict()
                ),
                None => format!("recorded since {since}"),
            };
            let gaps = entry.gap_reasons();
            if entry.is_empty() {
                // An ended history whose every item aged out: nothing is
                // left to say whether there were gaps.
                text.push_str("; no sample or gap remains within the window");
            } else if gaps.is_empty() {
                text.push_str("; no gaps");
            } else {
                text.push_str("; gaps kept: ");
                text.push_str(
                    &gaps
                        .into_iter()
                        .map(gap_phrase)
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                if entry.gap_began_before_window() {
                    text.push_str(" (the oldest began before the window)");
                }
            }
            if entry.evicted() > 0 {
                text.push_str(&format!(
                    "; samples older than {window} or past {MAX_HISTORY_SAMPLES} per series evicted"
                ));
            }
            if entry.ended().is_some() {
                text.push_str("; read-only: no action applies to it");
            }
            text
        }
        None => match (history.refusal(target.key), target.departed) {
            (Some(Refusal::ProcessLimit), _) => format!(
                "not recorded: at most {MAX_HISTORY_PROCESSES} processes are recorded at once"
            ),
            (Some(Refusal::ByteBudget), _) => format!(
                "not recorded: the history's {} KiB memory budget is full",
                MAX_HISTORY_BYTES / 1024
            ),
            (None, Some(departure)) if departure.exited() => {
                "it exited before a sample of it was recorded".to_string()
            }
            (None, _) if paused => "not recorded while the view is paused".to_string(),
            (None, _) => "recording starts with the next sample".to_string(),
        },
    };
    cut(
        &format!("{header} · {}: {body}", target.subject),
        MAX_HISTORY_LINE_BYTES,
    )
}

/// [`line`] where the user starts the recordings: what the graphs of the
/// selected process are and what Start Recording does, for its help.
fn by_hand_line(history: &History) -> String {
    format!(
        "CPU share and resident memory of the selected process, live from when it was selected; \
         selecting another process ends them. Start Recording keeps what they show and goes on \
         whatever is selected, also while no window is connected, for the last {}. Nothing is \
         written to disk.",
        window_text(history.window_ms())
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lastseen::{Exit, Unobserved};
    use crate::source::{BootId, HostId, PidNamespaceId, SourceId};

    const SECOND: Duration = Duration::from_secs(1);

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

    fn recording() -> Recording {
        Recording::new(
            RecordingId::new(0x00c0_ffee),
            UNIX_EPOCH + Duration::from_secs(1_800_000_000),
            Duration::from_secs(100),
        )
    }

    fn history(window_seconds: u64) -> History {
        History::new(
            HistoryConfig::new(Duration::from_secs(window_seconds)).unwrap(),
            recording(),
        )
    }

    fn at(seconds: u64) -> Duration {
        Duration::from_secs(100 + seconds)
    }

    fn at_ms(ms: u64) -> Duration {
        Duration::from_millis(100_000 + ms)
    }

    fn read(key: &ProcessKey, cpu: f64, resident: f64) -> Watched {
        Watched {
            key: key.clone(),
            subject: "PID 1 · w".into(),
            observation: Observation::Read {
                cpu_over_ms: 1_000,
                cpu: Reading::Sample(cpu),
                resident: Reading::Sample(resident),
                state: RunState::Read(ProcessState::from_code(b'S').unwrap()),
            },
        }
    }

    fn observed(key: &ProcessKey, observation: Observation) -> Watched {
        Watched {
            key: key.clone(),
            subject: "PID 1 · w".into(),
            observation,
        }
    }

    const HOST: [Reading; 2] = [Reading::Sample(10.0), Reading::Sample(1024.0)];

    fn cpu(history: &History, key: &ProcessKey) -> Vec<(u64, Reading)> {
        history
            .get(key)
            .unwrap()
            .series(ProcessSeries::CpuShare)
            .readings()
    }

    #[test]
    fn a_window_is_refused_outside_its_range_never_clamped() {
        assert_eq!(
            HistoryConfig::new(MIN_HISTORY_WINDOW).unwrap().window_ms(),
            1000
        );
        assert_eq!(
            HistoryConfig::new(MAX_HISTORY_WINDOW).unwrap().window_ms(),
            900_000
        );
        assert_eq!(
            HistoryConfig::new(Duration::from_millis(999)),
            Err(HistoryConfigError::BelowMinimum)
        );
        assert_eq!(
            HistoryConfig::new(MAX_HISTORY_WINDOW + Duration::from_millis(1)),
            Err(HistoryConfigError::AboveMaximum)
        );
        assert_eq!(
            HistoryConfig::new(Duration::from_micros(1_500_500)),
            Err(HistoryConfigError::NotWholeSeconds)
        );
        for (text, expected) in [
            ("1", Ok(1000)),
            ("60", Ok(60_000)),
            ("900", Ok(900_000)),
            ("0", Err(HistoryConfigError::BelowMinimum)),
            ("901", Err(HistoryConfigError::AboveMaximum)),
            (
                "99999999999999999999999",
                Err(HistoryConfigError::AboveMaximum),
            ),
            ("", Err(HistoryConfigError::NotWholeSeconds)),
            ("+5", Err(HistoryConfigError::NotWholeSeconds)),
            ("-1", Err(HistoryConfigError::NotWholeSeconds)),
            ("1e3", Err(HistoryConfigError::NotWholeSeconds)),
            (" 60", Err(HistoryConfigError::NotWholeSeconds)),
            ("1.5", Err(HistoryConfigError::NotWholeSeconds)),
        ] {
            assert_eq!(
                HistoryConfig::parse_seconds(text).map(|config| config.window_ms()),
                expected,
                "{text:?}"
            );
        }
        assert_eq!(HistoryConfig::default().window(), MAX_HISTORY_WINDOW);
    }

    #[test]
    fn retention_is_exact_by_age_at_and_past_the_window() {
        let mut history = history(60);
        let worker = key(300, 7);
        for second in 0..=60 {
            history.record(at(second), SECOND, HOST, &[read(&worker, 1.0, 2.0)]);
        }
        // 0..=60 at 1 s in a 60 s window: the sample exactly at the cutoff
        // is kept, as PX-072 keeps it.
        assert_eq!(cpu(&history, &worker).len(), 61);
        assert_eq!(history.get(&worker).unwrap().evicted(), 0);
        history.record(at(61), SECOND, HOST, &[read(&worker, 1.0, 2.0)]);
        let kept = cpu(&history, &worker);
        assert_eq!(kept.len(), 61);
        assert_eq!(kept.first().unwrap().0, 1000);
        assert_eq!(history.get(&worker).unwrap().evicted(), 1);
        assert_eq!(history.host(HostSeries::CpuBusy).unwrap().len(), 61);
        // Age is time, not samples: with no sample, `expire` still drops
        // what is older than the window.
        history.expire(at(61 + 30));
        assert_eq!(cpu(&history, &worker).len(), 31);
        history.expire(at(61 + 61));
        assert!(cpu(&history, &worker).is_empty());
        assert!(history.host(HostSeries::MemoryUsed).unwrap().is_empty());
    }

    #[test]
    fn a_series_never_keeps_more_than_900_samples_and_never_reallocates() {
        let mut history = history(900);
        let worker = key(300, 7);
        // 50 ms samples: 900 samples span 45 s, far inside the window.
        for index in 0..900u64 {
            history.record(
                at_ms(index * 50),
                Duration::from_millis(50),
                HOST,
                &[read(&worker, index as f64, 1.0)],
            );
        }
        let entry = history.get(&worker).unwrap();
        assert_eq!(entry.series(ProcessSeries::CpuShare).len(), 900);
        assert_eq!(entry.evicted(), 0);
        let capacity = entry.series(ProcessSeries::CpuShare).capacity();
        assert_eq!(capacity, MAX_HISTORY_SAMPLES);
        for index in 900..1000u64 {
            history.record(
                at_ms(index * 50),
                Duration::from_millis(50),
                HOST,
                &[read(&worker, index as f64, 1.0)],
            );
            let series = history
                .get(&worker)
                .unwrap()
                .series(ProcessSeries::CpuShare);
            assert_eq!(series.len(), 900, "never more at any boundary");
            assert_eq!(series.capacity(), capacity, "no reallocation");
        }
        let entry = history.get(&worker).unwrap();
        assert_eq!(entry.evicted(), 100);
        // The newest 900, oldest first.
        let kept = entry.series(ProcessSeries::CpuShare).readings();
        assert_eq!(kept.first().unwrap().1, Reading::Sample(100.0));
        assert_eq!(kept.last().unwrap().1, Reading::Sample(999.0));
    }

    #[test]
    fn unknown_figures_are_gaps_and_never_zero_and_a_known_zero_stays_zero() {
        assert_eq!(
            cpu_reading(&CpuUsage::WarmingUp),
            Reading::Gap(GapReason::WarmingUp)
        );
        assert_eq!(
            cpu_reading(&CpuUsage::Missing(MissingReason::Denied)),
            Reading::Gap(GapReason::Denied)
        );
        assert_eq!(
            cpu_reading(&CpuUsage::Missing(MissingReason::Unavailable)),
            Reading::Gap(GapReason::Unavailable)
        );
        assert_eq!(
            resident_reading(&Observed::Missing(MissingReason::Denied)),
            Reading::Gap(GapReason::Denied)
        );
        assert_eq!(resident_reading(&Observed::Known(0)), Reading::Sample(0.0));
        assert_eq!(
            host_readings(&SystemSample::not_provided()),
            [
                Reading::Gap(GapReason::NotProvided),
                Reading::Gap(GapReason::NotProvided)
            ]
        );
        assert_eq!(
            host_readings(&SystemSample::missing(FigureGap::Unusable)),
            [
                Reading::Gap(GapReason::Unavailable),
                Reading::Gap(GapReason::Unavailable)
            ]
        );
        // A non-finite value is not a value.
        let mut history = history(60);
        let worker = key(300, 7);
        history.record(
            at(0),
            SECOND,
            [Reading::Sample(f64::NAN), Reading::Sample(f64::INFINITY)],
            &[read(&worker, f64::NAN, 5.0)],
        );
        assert_eq!(
            cpu(&history, &worker),
            vec![(0, Reading::Gap(GapReason::Unavailable))]
        );
        assert_eq!(
            history.host(HostSeries::MemoryUsed).unwrap().readings(),
            vec![(0, Reading::Gap(GapReason::Unavailable))]
        );
    }

    #[test]
    fn gaps_are_recorded_once_and_samples_are_never_interpolated() {
        let mut history = history(900);
        let worker = key(300, 7);
        let missing = |reason| observed(&worker, Observation::Missing(reason));
        history.record(
            at(0),
            SECOND,
            HOST,
            &[observed(
                &worker,
                Observation::Read {
                    cpu_over_ms: 1_000,
                    cpu: Reading::Gap(GapReason::WarmingUp),
                    resident: Reading::Sample(5.0),
                    state: RunState::Read(ProcessState::from_code(b'S').unwrap()),
                },
            )],
        );
        history.record(at(1), SECOND, HOST, &[read(&worker, 3.0, 5.0)]);
        history.record(
            at(2),
            SECOND,
            FAILED_HOST_READINGS,
            &[missing(GapReason::CollectorError)],
        );
        // A continuing failure is one gap, not three.
        history.record(
            at(3),
            SECOND,
            FAILED_HOST_READINGS,
            &[missing(GapReason::CollectorError)],
        );
        history.record(
            at(4),
            SECOND,
            FAILED_HOST_READINGS,
            &[missing(GapReason::CollectorError)],
        );
        history.record(at(5), SECOND, HOST, &[read(&worker, 3.0, 5.0)]);
        // Equal values from two reads are two samples.
        history.record(at(6), SECOND, HOST, &[read(&worker, 3.0, 5.0)]);
        assert_eq!(
            cpu(&history, &worker),
            vec![
                (0, Reading::Gap(GapReason::WarmingUp)),
                (1000, Reading::Sample(3.0)),
                (2000, Reading::Gap(GapReason::CollectorError)),
                // No successful read since 1 s: stale at its deadline, 4 s,
                // although reads (failed ones) went on (PX-072).
                (4000, Reading::Gap(GapReason::Stale)),
                (5000, Reading::Sample(3.0)),
                (6000, Reading::Sample(3.0)),
            ]
        );
        assert_eq!(
            history.get(&worker).unwrap().gap_reasons(),
            vec![
                GapReason::WarmingUp,
                GapReason::CollectorError,
                GapReason::Stale
            ]
        );
    }

    #[test]
    fn missed_samples_are_a_stale_gap_at_the_deadline_and_a_pause_is_not_missed() {
        let mut history = history(900);
        let worker = key(300, 7);
        history.record(at(0), SECOND, HOST, &[read(&worker, 1.0, 1.0)]);
        // Exactly three intervals later: on time, no gap.
        history.record(at(3), SECOND, HOST, &[read(&worker, 1.0, 1.0)]);
        // 3 s + 1 ms later: the reads due at 4, 5 and 6 s never happened.
        history.record(at_ms(6_001), SECOND, HOST, &[read(&worker, 2.0, 1.0)]);
        assert_eq!(
            cpu(&history, &worker),
            vec![
                (0, Reading::Sample(1.0)),
                (3000, Reading::Sample(1.0)),
                (6000, Reading::Gap(GapReason::Stale)),
                (6001, Reading::Sample(2.0)),
            ]
        );
        // A pause explains the time without reads: no stale gap after it.
        history.pause(at(10));
        history.pause(at(11));
        history.record(at(100), SECOND, HOST, &[read(&worker, 4.0, 1.0)]);
        assert_eq!(
            cpu(&history, &worker)[4..],
            [
                (10_000, Reading::Gap(GapReason::Paused)),
                (100_000, Reading::Sample(4.0)),
            ]
        );
        // A longer interval chosen since the last read is not missed reads;
        // a shorter one chosen since is judged by the longer of the two.
        history.record(
            at(400),
            Duration::from_secs(300),
            HOST,
            &[read(&worker, 5.0, 1.0)],
        );
        history.record(at(401), SECOND, HOST, &[read(&worker, 6.0, 1.0)]);
        assert!(!history
            .get(&worker)
            .unwrap()
            .series(ProcessSeries::CpuShare)
            .iter()
            .skip(6)
            .any(|(_, reading)| reading == Reading::Gap(GapReason::Stale)));
        // A pause in the millisecond of the last sample is kept, 1 ms on.
        history.pause(at(401));
        assert_eq!(
            cpu(&history, &worker).last(),
            Some(&(401_001, Reading::Gap(GapReason::Paused)))
        );
        // A read that is not after the previous one records nothing.
        let before = cpu(&history, &worker);
        history.record(at(401), SECOND, HOST, &[read(&worker, 9.0, 1.0)]);
        assert_eq!(cpu(&history, &worker), before);
        assert!(history.counters().not_after >= 2);
    }

    #[test]
    fn pid_reuse_starts_a_separate_history_and_an_exit_ends_the_old_one_read_only() {
        let mut history = history(900);
        let old = key(300, 7);
        let new = key(300, 99);
        history.record(at(0), SECOND, HOST, &[read(&old, 1.0, 10.0)]);
        history.record(at(1), SECOND, HOST, &[read(&old, 2.0, 10.0)]);
        // The PID now names a newer process: the old instance exited, and the
        // newcomer is watched as well (it was followed, say).
        history.record(
            at(2),
            SECOND,
            HOST,
            &[
                observed(&old, Observation::Left(Departure::Exited(Exit::Replaced))),
                read(&new, 50.0, 99.0),
            ],
        );
        history.record(
            at(3),
            SECOND,
            HOST,
            &[
                observed(&old, Observation::Left(Departure::Exited(Exit::Replaced))),
                read(&new, 51.0, 99.0),
            ],
        );
        let old_entry = history.get(&old).unwrap();
        assert_eq!(
            old_entry.ended(),
            Some((2000, Departure::Exited(Exit::Replaced)))
        );
        assert_eq!(
            old_entry.series(ProcessSeries::CpuShare).readings(),
            vec![(0, Reading::Sample(1.0)), (1000, Reading::Sample(2.0))],
            "no sample after the exit, and none of the newcomer's"
        );
        let new_entry = history.get(&new).unwrap();
        assert_eq!(new_entry.since_ms(), 2000);
        assert_eq!(
            new_entry.series(ProcessSeries::CpuShare).readings(),
            vec![(2000, Reading::Sample(50.0)), (3000, Reading::Sample(51.0))]
        );
        // A departure that is not an established exit never ends a history.
        history.record(
            at(4),
            SECOND,
            HOST,
            &[observed(
                &new,
                Observation::Left(Departure::NotObserved(Unobserved::Evicted)),
            )],
        );
        let new_entry = history.get(&new).unwrap();
        assert_eq!(new_entry.ended(), None);
        assert_eq!(
            new_entry.series(ProcessSeries::CpuShare).last(),
            Some((4000, Reading::Gap(GapReason::Unavailable)))
        );
        // The old history was no longer watched at that sample: dropped.
        assert!(history.get(&old).is_none());
        assert_eq!(history.counters().dropped_unwatched, 1);
        // An instance that already left when first watched starts nothing.
        let gone = key(301, 1);
        history.record(
            at(5),
            SECOND,
            HOST,
            &[observed(
                &gone,
                Observation::Left(Departure::Exited(Exit::Unlisted)),
            )],
        );
        assert!(history.get(&gone).is_none());
    }

    #[test]
    fn every_identity_component_separates_histories() {
        let base = key(300, 7);
        let variants = [
            ProcessKey {
                source: SourceId("other".into()),
                ..base.clone()
            },
            ProcessKey {
                host: Observed::Known(HostId("host-b".into())),
                ..base.clone()
            },
            ProcessKey {
                boot: Observed::Known(BootId("boot-b".into())),
                ..base.clone()
            },
        ];
        for variant in variants {
            let mut history = history(900);
            history.record(at(0), SECOND, HOST, &[read(&base, 1.0, 1.0)]);
            history.record(
                at(1),
                SECOND,
                HOST,
                &[read(&base, 2.0, 1.0), read(&variant, 3.0, 1.0)],
            );
            assert_eq!(cpu(&history, &base).len(), 2);
            assert_eq!(cpu(&history, &variant), vec![(1000, Reading::Sample(3.0))]);
        }
    }

    #[test]
    fn at_most_four_processes_and_none_is_evicted_for_a_fifth() {
        let mut history = history(900);
        let keys: Vec<ProcessKey> = (0..6).map(|index| key(400 + index, 1)).collect();
        let watched: Vec<Watched> = keys.iter().map(|key| read(key, 1.0, 1.0)).collect();
        history.record(at(0), SECOND, HOST, &watched[..4]);
        assert_eq!(history.processes().len(), 4);
        history.record(at(1), SECOND, HOST, &watched[..5]);
        assert_eq!(history.processes().len(), 4);
        assert!(history.get(&keys[4]).is_none());
        assert_eq!(history.refusal(&keys[4]), Some(Refusal::ProcessLimit));
        assert_eq!(
            cpu(&history, &keys[0]).len(),
            2,
            "the first four keep going"
        );
        // One unwatched: the fifth is admitted at the next sample.
        let mut next = watched[1..5].to_vec();
        next.push(watched[5].clone());
        history.record(at(2), SECOND, HOST, &next);
        assert!(history.get(&keys[0]).is_none());
        assert_eq!(cpu(&history, &keys[4]), vec![(2000, Reading::Sample(1.0))]);
        assert_eq!(history.refusal(&keys[5]), Some(Refusal::ProcessLimit));
        assert_eq!(history.refusal(&keys[4]), None);
        assert_eq!(history.counters().refused, 2);
        // The same key twice is one history.
        let mut history = super::tests::history(900);
        history.record(
            at(0),
            SECOND,
            HOST,
            &[read(&keys[0], 1.0, 1.0), read(&keys[0], 1.0, 1.0)],
        );
        assert_eq!(history.processes().len(), 1);
    }

    #[test]
    fn the_byte_budget_refuses_a_history_that_would_not_fit() {
        let mut history = history(900);
        let ordinary: Vec<ProcessKey> = (0..3).map(|index| key(500 + index, 1)).collect();
        let mut watched: Vec<Watched> = ordinary.iter().map(|key| read(key, 1.0, 1.0)).collect();
        history.record(at(0), SECOND, HOST, &watched);
        let used = history.bytes();
        assert!(used <= MAX_HISTORY_BYTES);
        // A key whose source string alone is larger than what is left.
        let room = MAX_HISTORY_BYTES - used;
        // Everything a new history allocates but its source string: two
        // series and the run-state log (PX-092-G01) at their bound, the host
        // and boot strings, the subject.
        let subject_bytes = "PID 1 · w".len();
        let fixed = 2 * MAX_HISTORY_SAMPLES * SAMPLE_BYTES
            + MAX_HISTORY_SAMPLES * STATE_ITEM_BYTES
            + "host-a".len()
            + "boot-a".len()
            + subject_bytes;
        let huge = ProcessKey {
            source: SourceId("s".repeat(room - fixed + 1)),
            ..key(600, 1)
        };
        watched.push(read(&huge, 1.0, 1.0));
        history.record(at(1), SECOND, HOST, &watched);
        assert!(history.get(&huge).is_none());
        assert_eq!(history.refusal(&huge), Some(Refusal::ByteBudget));
        assert!(history.bytes() <= MAX_HISTORY_BYTES);
        // One byte less fits, exactly at the bound.
        let exact = ProcessKey {
            source: SourceId("s".repeat(room - fixed)),
            ..key(601, 1)
        };
        *watched.last_mut().unwrap() = read(&exact, 1.0, 1.0);
        history.record(at(2), SECOND, HOST, &watched);
        assert!(history.get(&exact).is_some());
        assert_eq!(history.bytes(), MAX_HISTORY_BYTES);
    }

    #[test]
    fn four_ordinary_histories_and_the_host_summary_fit_the_budget() {
        let mut history = history(900);
        let keys: Vec<ProcessKey> = (0..4)
            .map(|index| ProcessKey {
                source: SourceId("procfs:/proc".into()),
                boot: Observed::Known(BootId("0d8e3f1c-6a0c-4f8e-9a51-1f3a0b2c4d5e".into())),
                host: Observed::Known(HostId("a-reasonably-long-host-name.example.org".into())),
                ..key(700 + index, 1)
            })
            .collect();
        let watched: Vec<Watched> = keys
            .iter()
            .map(|key| Watched {
                subject: "x".repeat(MAX_SUBJECT_BYTES * 2),
                ..read(key, 1.0, 1.0)
            })
            .collect();
        for second in 0..1000 {
            history.record(at(second), SECOND, HOST, &watched);
        }
        assert_eq!(history.processes().len(), 4);
        assert!(history.bytes() <= MAX_HISTORY_BYTES, "{}", history.bytes());
        assert!(history
            .processes()
            .iter()
            .all(|entry| entry.subject().len() <= MAX_SUBJECT_BYTES));
        println!(
            "PX-090 history at its bound: {} bytes of {MAX_HISTORY_BYTES}",
            history.bytes()
        );
    }

    #[test]
    fn the_line_names_the_recording_and_changes_only_with_its_state() {
        let target = key(300, 7);
        let subject = "PID 300 · worker";
        let line_of = |history: &History, departed, paused| {
            line(
                Some(history),
                Some(LineTarget {
                    key: &target,
                    subject,
                    departed,
                }),
                paused,
            )
        };
        assert_eq!(line(None, None, false), OFF_LINE);
        let mut history = history(900);
        let header = "Process history: recording 00c0ffee started 2027-01-15 08:00:00 UTC, kept up to 15 min; nothing is kept across restarts";
        assert_eq!(
            line(Some(&history), None, false),
            format!("{header} · select a process to see what was recorded for it")
        );
        assert_eq!(
            line_of(&history, None, false),
            format!("{header} · {subject}: recording starts with the next sample")
        );
        assert_eq!(
            line_of(&history, None, true),
            format!("{header} · {subject}: not recorded while the view is paused")
        );
        assert_eq!(
            line_of(&history, Some(Departure::Exited(Exit::Unlisted)), false),
            format!("{header} · {subject}: it exited before a sample of it was recorded")
        );
        history.record(at(5), SECOND, HOST, &[read(&target, 1.0, 1.0)]);
        assert_eq!(
            line(Some(&history), None, false),
            format!("{header} · select a process to see what was recorded for it; 1 other watched process is being recorded")
        );
        let recorded = line_of(&history, None, false);
        assert_eq!(
            recorded,
            format!("{header} · {subject}: recorded since 2027-01-15 08:00:05 UTC; no gaps")
        );
        // More samples of the same state change nothing a client sees.
        for second in 6..20 {
            history.record(at(second), SECOND, HOST, &[read(&target, 2.0, 1.0)]);
        }
        assert_eq!(line_of(&history, None, false), recorded);
        history.pause(at(20));
        assert_eq!(
            line_of(&history, None, true),
            format!(
                "{header} · {subject}: recorded since 2027-01-15 08:00:05 UTC; gaps kept: paused"
            )
        );
        history.record(
            at(21),
            SECOND,
            HOST,
            &[observed(
                &target,
                Observation::Left(Departure::Exited(Exit::Unlisted)),
            )],
        );
        assert_eq!(
            line_of(&history, Some(Departure::Exited(Exit::Unlisted)), false),
            format!(
                "{header} · {subject}: recorded from 2027-01-15 08:00:05 UTC until a scan at 2027-01-15 08:00:21 UTC found it exited; gaps kept: paused; read-only: no action applies to it"
            )
        );
        // Age: once the window passes, the line says samples were evicted.
        history.expire(at(21 + 900));
        let aged = line_of(&history, None, false);
        assert!(aged.contains("evicted"), "{aged}");
        assert!(!aged.contains("no gaps"), "{aged}");
        assert!(
            aged.contains(
                "found it exited; no sample or gap remains within the window; samples older than"
            ),
            "{aged}"
        );
        // Every line fits its bound, whatever the subject.
        let long = "\u{20000}".repeat(MAX_HISTORY_LINE_BYTES);
        let text = line(
            Some(&history),
            Some(LineTarget {
                key: &target,
                subject: &long,
                departed: None,
            }),
            false,
        );
        assert!(text.len() <= MAX_HISTORY_LINE_BYTES);
        assert!(text.ends_with('…'));
    }

    #[test]
    fn a_series_refuses_a_read_not_after_its_newest_and_evicts_by_age_as_it_appends() {
        let mut series = Series::new();
        assert_eq!(
            series.push(1000, Reading::Sample(1.0), 60_000),
            Pushed::Appended
        );
        assert_eq!(
            series.push(1000, Reading::Sample(2.0), 60_000),
            Pushed::Refused
        );
        assert_eq!(
            series.push(999, Reading::Sample(2.0), 60_000),
            Pushed::Refused
        );
        assert_eq!(
            series.push(2000, Reading::Gap(GapReason::Paused), 60_000),
            Pushed::Appended
        );
        assert_eq!(
            series.push(3000, Reading::Gap(GapReason::Paused), 60_000),
            Pushed::Suppressed
        );
        // An append alone drops what its own offset puts past the window.
        assert_eq!(
            series.push(61_500, Reading::Sample(3.0), 60_000),
            Pushed::Appended
        );
        assert_eq!(
            series.readings(),
            vec![
                (2000, Reading::Gap(GapReason::Paused)),
                (61_500, Reading::Sample(3.0))
            ]
        );
        assert_eq!(series.evicted(), 1);
    }

    #[test]
    fn an_ended_history_ages_out_at_later_samples_and_a_longer_old_interval_is_not_missed() {
        let mut history = history(60);
        let worker = key(300, 7);
        let other = key(301, 7);
        history.record(at(0), SECOND, HOST, &[read(&worker, 1.0, 1.0)]);
        history.record(
            at(1),
            SECOND,
            HOST,
            &[observed(
                &worker,
                Observation::Left(Departure::Exited(Exit::Unlisted)),
            )],
        );
        // Later samples of the other watched process age the ended one.
        for second in 2..=61 {
            history.record(
                at(second),
                SECOND,
                HOST,
                &[
                    observed(
                        &worker,
                        Observation::Left(Departure::Exited(Exit::Unlisted)),
                    ),
                    read(&other, 1.0, 1.0),
                ],
            );
        }
        assert!(history
            .get(&worker)
            .unwrap()
            .series(ProcessSeries::CpuShare)
            .is_empty());
        // A 300 s interval, then 1 s: five seconds later is not three missed
        // reads, because none was due under the old interval.
        let mut history = super::tests::history(900);
        history.record(
            at(0),
            Duration::from_secs(300),
            HOST,
            &[read(&worker, 1.0, 1.0)],
        );
        history.record(at(5), SECOND, HOST, &[read(&worker, 1.0, 1.0)]);
        assert_eq!(
            cpu(&history, &worker),
            vec![(0, Reading::Sample(1.0)), (5000, Reading::Sample(1.0))]
        );
    }

    /// Verification round 1, F1: an outage longer than the window never
    /// empties a series, never loses its gap, and never lets the line say
    /// "no gaps", for a process and for the host summary.
    #[test]
    fn an_ongoing_gap_longer_than_the_window_is_kept_at_the_windows_edge() {
        let mut history = history(60);
        let worker = key(300, 7);
        history.record(at(0), SECOND, HOST, &[read(&worker, 5.0, 4096.0)]);
        let target = LineTarget {
            key: &worker,
            subject: "PID 300 · worker",
            departed: None,
        };
        let mut lines = Vec::new();
        let mut last_change = 0;
        for second in 1..=200 {
            history.record(
                at(second),
                SECOND,
                FAILED_HOST_READINGS,
                &[observed(
                    &worker,
                    Observation::Missing(GapReason::Unavailable),
                )],
            );
            let entry = history.get(&worker).unwrap();
            for series in ProcessSeries::ALL
                .map(|series| entry.series(series))
                .into_iter()
                .chain(HostSeries::ALL.map(|series| history.host(series).unwrap()))
            {
                assert!(!series.is_empty(), "a series emptied at {second} s");
                assert!(
                    series
                        .iter()
                        .all(|(offset, _)| offset + 60_000 >= second * 1000),
                    "an item older than the window at {second} s"
                );
            }
            let text = line(Some(&history), Some(target), false);
            assert!(!text.contains("no gaps"), "{second} s: {text}");
            if lines.last() != Some(&text) {
                lines.push(text);
                last_change = second;
            }
        }
        let cpu = cpu(&history, &worker);
        assert_eq!(cpu, vec![(140_000, Reading::Gap(GapReason::Unavailable))]);
        assert_eq!(
            history.host(HostSeries::CpuBusy).unwrap().readings(),
            vec![(140_000, Reading::Gap(GapReason::CollectorError))]
        );
        assert!(history.get(&worker).unwrap().gap_began_before_window());
        // The line changes as the gap begins, turns stale and its start
        // leaves the window, then never again: not a transaction per window.
        assert!(
            last_change <= 65 && lines.len() <= 8,
            "{last_change}: {lines:#?}"
        );
        assert!(lines.last().unwrap().ends_with("gaps kept: unavailable (the oldest began before the window); samples older than 1 min or past 900 per series evicted"), "{}", lines[2]);
        // The next sample ends the gap; the gap stays at the edge until it
        // no longer reaches into the window.
        history.record(at(201), SECOND, HOST, &[read(&worker, 6.0, 4096.0)]);
        assert_eq!(
            cpu_of(&history, &worker),
            vec![
                (141_000, Reading::Gap(GapReason::Unavailable)),
                (201_000, Reading::Sample(6.0))
            ]
        );
        // (A 60 s interval, so the minute without reads is not stale.)
        history.record(
            at(261),
            Duration::from_secs(60),
            HOST,
            &[read(&worker, 6.0, 4096.0)],
        );
        assert_eq!(
            cpu_of(&history, &worker),
            vec![
                (201_000, Reading::Sample(6.0)),
                (261_000, Reading::Sample(6.0))
            ]
        );
        assert!(!history.get(&worker).unwrap().gap_began_before_window());
        // An ended history's last gap lasts only until its end.
        let mut history = super::tests::history(60);
        history.record(at(0), SECOND, HOST, &[read(&worker, 5.0, 4096.0)]);
        history.record(
            at(1),
            SECOND,
            HOST,
            &[observed(&worker, Observation::Missing(GapReason::Denied))],
        );
        let left = observed(
            &worker,
            Observation::Left(Departure::Exited(Exit::Unlisted)),
        );
        history.record(at(30), SECOND, HOST, std::slice::from_ref(&left));
        history.record(at(80), SECOND, HOST, std::slice::from_ref(&left));
        assert_eq!(
            cpu_of(&history, &worker),
            vec![(20_000, Reading::Gap(GapReason::Denied))],
            "the gap lasted until the exit at 30 s, inside the window"
        );
        history.record(at(91), SECOND, HOST, &[left]);
        assert!(cpu_of(&history, &worker).is_empty());
        // The same without a sample: `expire` alone ends it there too.
        let mut history = super::tests::history(60);
        history.record(at(0), SECOND, HOST, &[read(&worker, 5.0, 4096.0)]);
        history.record(
            at(1),
            SECOND,
            HOST,
            &[observed(&worker, Observation::Missing(GapReason::Denied))],
        );
        let left = observed(
            &worker,
            Observation::Left(Departure::Exited(Exit::Unlisted)),
        );
        history.record(at(30), SECOND, HOST, std::slice::from_ref(&left));
        history.expire(at(80));
        assert_eq!(
            cpu_of(&history, &worker),
            vec![(20_000, Reading::Gap(GapReason::Denied))]
        );
        history.expire(at(91));
        assert!(cpu_of(&history, &worker).is_empty());
        // A gap cut at the edge is counted as evicted even when nothing else
        // was: a pause that outlasts the window.
        let mut history = super::tests::history(60);
        history.pause(at(0));
        history.expire(at(100));
        let host = history.host(HostSeries::CpuBusy).unwrap();
        assert_eq!(
            host.readings(),
            vec![(40_000, Reading::Gap(GapReason::Paused))]
        );
        assert_eq!(host.evicted(), 1);
        assert!(host.began_before_window());
    }

    fn cpu_of(history: &History, key: &ProcessKey) -> Vec<(u64, Reading)> {
        cpu(history, key)
    }

    /// Verification round 1, F2: staleness is PX-072's — no successful read
    /// for three intervals, failed reads included — at the deadline, once per
    /// outage, for a process and for the host summary.
    #[test]
    fn staleness_counts_from_the_last_successful_read_as_px072_does() {
        let mut history = history(60);
        let worker = key(300, 7);
        history.record(at(0), SECOND, HOST, &[read(&worker, 5.0, 4096.0)]);
        for second in 1..=10 {
            history.record(
                at(second),
                SECOND,
                FAILED_HOST_READINGS,
                &[observed(
                    &worker,
                    Observation::Missing(GapReason::CollectorError),
                )],
            );
        }
        let expected = |first: Reading| {
            vec![
                (0, first),
                (1000, Reading::Gap(GapReason::CollectorError)),
                // Read at exactly 3 s still failed: the gap is at the deadline,
                // written by the next read.
                (3000, Reading::Gap(GapReason::Stale)),
                (4000, Reading::Gap(GapReason::CollectorError)),
            ]
        };
        assert_eq!(cpu(&history, &worker), expected(Reading::Sample(5.0)));
        assert_eq!(
            history.host(HostSeries::CpuBusy).unwrap().readings(),
            expected(Reading::Sample(10.0))
        );
        // A warming-up baseline is a successful read; after one, the next
        // outage is stale again at its own deadline.
        history.record(
            at(11),
            SECOND,
            HOST,
            &[observed(
                &worker,
                Observation::Read {
                    cpu_over_ms: 1_000,
                    cpu: Reading::Gap(GapReason::WarmingUp),
                    resident: Reading::Sample(1.0),
                    state: RunState::Read(ProcessState::from_code(b'S').unwrap()),
                },
            )],
        );
        for second in 12..=16 {
            history.record(
                at(second),
                SECOND,
                HOST,
                &[observed(&worker, Observation::Missing(GapReason::Denied))],
            );
        }
        assert_eq!(
            cpu(&history, &worker)[4..],
            [
                (11_000, Reading::Gap(GapReason::WarmingUp)),
                (12_000, Reading::Gap(GapReason::Denied)),
                (14_000, Reading::Gap(GapReason::Stale)),
                (15_000, Reading::Gap(GapReason::Denied)),
            ]
        );
    }

    /// Repeated `warming up` baselines are one item, and each is a successful
    /// read: a process (or host) warming up for longer than three intervals
    /// is never stale.
    #[test]
    fn repeated_warming_up_baselines_are_never_stale() {
        let mut history = history(60);
        let worker = key(300, 7);
        let warming_host = [Reading::Gap(GapReason::WarmingUp), Reading::Sample(1024.0)];
        for second in 0..=6 {
            history.record(
                at(second),
                SECOND,
                warming_host,
                &[observed(
                    &worker,
                    Observation::Read {
                        cpu_over_ms: 1_000,
                        cpu: Reading::Gap(GapReason::WarmingUp),
                        resident: Reading::Sample(1.0),
                        state: RunState::Read(ProcessState::from_code(b'S').unwrap()),
                    },
                )],
            );
        }
        assert_eq!(
            cpu(&history, &worker),
            vec![(0, Reading::Gap(GapReason::WarmingUp))]
        );
        assert_eq!(
            history.host(HostSeries::CpuBusy).unwrap().readings(),
            vec![(0, Reading::Gap(GapReason::WarmingUp))]
        );
        assert_eq!(
            history.get(&worker).unwrap().gap_reasons(),
            vec![GapReason::WarmingUp]
        );
        // The outage after it is stale three intervals after the last
        // baseline (6 s), not after the first (0 s).
        for second in 7..=10 {
            history.record(
                at(second),
                SECOND,
                FAILED_HOST_READINGS,
                &[observed(
                    &worker,
                    Observation::Missing(GapReason::CollectorError),
                )],
            );
        }
        assert_eq!(
            cpu(&history, &worker),
            vec![
                (0, Reading::Gap(GapReason::WarmingUp)),
                (7000, Reading::Gap(GapReason::CollectorError)),
                (9000, Reading::Gap(GapReason::Stale)),
                (10_000, Reading::Gap(GapReason::CollectorError)),
            ]
        );
    }

    /// A window shorter than three intervals: the successful read ages out
    /// before the deadline, and the deadline still counts from it.
    #[test]
    fn a_stale_deadline_outlives_the_successful_read_it_counts_from() {
        let mut history = history(60);
        let worker = key(300, 7);
        let slow = Duration::from_secs(30);
        history.record(at(0), slow, HOST, &[read(&worker, 5.0, 4096.0)]);
        for second in [30, 60, 90, 120, 150] {
            history.record(
                at(second),
                slow,
                FAILED_HOST_READINGS,
                &[observed(
                    &worker,
                    Observation::Missing(GapReason::CollectorError),
                )],
            );
        }
        assert_eq!(
            cpu(&history, &worker),
            vec![
                (90_000, Reading::Gap(GapReason::Stale)),
                (120_000, Reading::Gap(GapReason::CollectorError)),
            ]
        );
    }

    /// Verification round 2, W1: after a pause and resume into failures the
    /// deadline (from the last success, before the pause) has passed before
    /// the newest item, so the stale gap goes 1 ms after that item, never
    /// refused and lost.
    #[test]
    fn a_stale_deadline_already_passed_goes_1_ms_after_the_newest_item() {
        let mut history = history(60);
        let worker = key(300, 7);
        history.record(at(0), SECOND, HOST, &[read(&worker, 5.0, 1.0)]);
        history.record(at(1), SECOND, HOST, &[read(&worker, 5.0, 1.0)]);
        history.pause(at_ms(1500));
        for second in 10..=15 {
            history.record(
                at(second),
                SECOND,
                FAILED_HOST_READINGS,
                &[observed(
                    &worker,
                    Observation::Missing(GapReason::CollectorError),
                )],
            );
        }
        let expected = |value: f64| {
            vec![
                (0, Reading::Sample(value)),
                (1000, Reading::Sample(value)),
                (1500, Reading::Gap(GapReason::Paused)),
                (10_000, Reading::Gap(GapReason::CollectorError)),
                (10_001, Reading::Gap(GapReason::Stale)),
                (11_000, Reading::Gap(GapReason::CollectorError)),
            ]
        };
        assert_eq!(cpu(&history, &worker), expected(5.0));
        assert_eq!(
            history.host(HostSeries::CpuBusy).unwrap().readings(),
            expected(10.0)
        );
    }

    /// Verification round 2, W2: a second read in the millisecond of a read
    /// whose gap was suppressed (no item written) is refused and counted,
    /// like any read not after the previous one.
    #[test]
    fn a_read_in_the_millisecond_of_a_suppressed_read_is_counted() {
        let mut history = history(60);
        let worker = key(300, 7);
        let failed = || {
            [observed(
                &worker,
                Observation::Missing(GapReason::CollectorError),
            )]
        };
        history.record(at(1), SECOND, FAILED_HOST_READINGS, &failed());
        history.record(at(2), SECOND, FAILED_HOST_READINGS, &failed());
        history.record(at(2), SECOND, HOST, &[read(&worker, 5.0, 1.0)]);
        assert_eq!(
            cpu(&history, &worker),
            vec![(1000, Reading::Gap(GapReason::CollectorError))]
        );
        assert_eq!(history.counters().not_after, 2);
    }

    /// Verification round 1, F3: a read in the millisecond a pause was moved
    /// to records nothing and is counted, never lost silently; the next read
    /// records normally.
    #[test]
    fn a_read_at_the_offset_of_a_moved_pause_is_counted_not_lost() {
        let mut history = history(60);
        let worker = key(300, 7);
        let fast = Duration::from_millis(50);
        history.record(at_ms(1000), fast, HOST, &[read(&worker, 5.0, 1.0)]);
        history.pause(at_ms(1000));
        history.record(at_ms(1001), fast, HOST, &[read(&worker, 5.0, 1.0)]);
        assert_eq!(
            cpu(&history, &worker),
            vec![
                (1000, Reading::Sample(5.0)),
                (1001, Reading::Gap(GapReason::Paused))
            ]
        );
        // The host summary's read and the process's read, both counted.
        assert_eq!(history.counters().not_after, 2);
        history.record(at_ms(1002), fast, HOST, &[read(&worker, 6.0, 1.0)]);
        assert_eq!(
            cpu(&history, &worker).last(),
            Some(&(1002, Reading::Sample(6.0)))
        );
        assert_eq!(
            history.host(HostSeries::CpuBusy).unwrap().last(),
            Some((1002, Reading::Sample(10.0)))
        );
    }

    #[test]
    fn a_fresh_recording_id_differs_between_recordings() {
        let start = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let ids: std::collections::HashSet<RecordingId> =
            (0..64).map(|_| RecordingId::fresh(start)).collect();
        // Randomly keyed per call: 64 draws of 32 bits collide with
        // probability below 1e-6.
        assert_eq!(ids.len(), 64);
        assert_eq!(RecordingId::new(0xab).to_string(), "000000ab");
    }

    fn state(code: u8) -> RunState {
        RunState::Read(ProcessState::from_code(code).unwrap())
    }

    /// A read of `key` in run state `code`, with constant figures.
    fn in_state(key: &ProcessKey, code: u8) -> Watched {
        observed(
            key,
            Observation::Read {
                cpu_over_ms: 1_000,
                cpu: Reading::Sample(1.0),
                resident: Reading::Sample(4096.0),
                state: state(code),
            },
        )
    }

    fn states(history: &History, key: &ProcessKey) -> Vec<(u64, RunState)> {
        history.get(key).unwrap().run_state().iter().collect()
    }

    /// PX-092-G01: one item per change of what the scans read, never per
    /// scan; an unread state, a failed or incomplete scan and a pause are
    /// gaps with their reason, a repeated gap is not repeated, and an exit
    /// appends nothing and ends the log.
    #[test]
    fn the_run_state_log_appends_only_changes_and_gaps_with_their_reason() {
        let mut history = history(900);
        let worker = key(300, 7);
        let unread = |reason| {
            observed(
                &worker,
                Observation::Read {
                    cpu_over_ms: 1_000,
                    cpu: Reading::Sample(1.0),
                    resident: Reading::Sample(4096.0),
                    state: RunState::Gap(reason),
                },
            )
        };
        let steps: Vec<(u64, Watched)> = vec![
            (0, in_state(&worker, b'S')),
            (1000, in_state(&worker, b'S')),
            (2000, in_state(&worker, b'S')),
            (3000, in_state(&worker, b'R')),
            (4000, unread(GapReason::Denied)),
            (5000, unread(GapReason::Denied)),
            (6000, unread(GapReason::Unavailable)),
            (
                7000,
                observed(&worker, Observation::Missing(GapReason::CollectorError)),
            ),
            (
                8000,
                observed(&worker, Observation::Missing(GapReason::Unavailable)),
            ),
            (9000, in_state(&worker, b'T')),
            (10_000, in_state(&worker, b'T')),
        ];
        for (ms, watched) in &steps {
            history.record(at_ms(*ms), SECOND, HOST, std::slice::from_ref(watched));
        }
        history.pause(at_ms(10_000));
        history.record(at_ms(11_000), SECOND, HOST, &[in_state(&worker, b'T')]);
        history.record(at_ms(12_000), SECOND, HOST, &[in_state(&worker, b'Z')]);
        let expected = vec![
            (0, state(b'S')),
            (3000, state(b'R')),
            (4000, RunState::Gap(GapReason::Denied)),
            (6000, RunState::Gap(GapReason::Unavailable)),
            (7000, RunState::Gap(GapReason::CollectorError)),
            (8000, RunState::Gap(GapReason::Unavailable)),
            (9000, state(b'T')),
            // The pause in the millisecond of the read at 10 s follows it.
            (10_001, RunState::Gap(GapReason::Paused)),
            (11_000, state(b'T')),
            (12_000, state(b'Z')),
        ];
        assert_eq!(states(&history, &worker), expected);
        // The read at 10 s stays in force at 10 s.
        let log = history.get(&worker).unwrap().run_state();
        assert_eq!(log.at_or_before(10_000), Some((9000, state(b'T'))));
        assert_eq!(log.at_or_before(2999), Some((0, state(b'S'))));
        assert_eq!(
            log.at_or_before(5500),
            Some((4000, RunState::Gap(GapReason::Denied)))
        );
        // A process that is not in the scan and whose exit is not
        // established is a gap, never its last state.
        history.record(
            at_ms(13_000),
            SECOND,
            HOST,
            &[observed(
                &worker,
                Observation::Left(Departure::NotObserved(Unobserved::Evicted)),
            )],
        );
        assert_eq!(
            states(&history, &worker).last(),
            Some(&(13_000, RunState::Gap(GapReason::Unavailable)))
        );
        // An established exit appends nothing and ends the log.
        let before = states(&history, &worker);
        let exit = observed(
            &worker,
            Observation::Left(Departure::Exited(Exit::Unlisted)),
        );
        history.record(at_ms(14_000), SECOND, HOST, std::slice::from_ref(&exit));
        history.record(at_ms(15_000), SECOND, HOST, &[exit]);
        history.pause(at_ms(15_500));
        assert_eq!(states(&history, &worker), before);
        assert_eq!(
            history.get(&worker).unwrap().ended().map(|(at, _)| at),
            Some(14_000)
        );
        // Every gap of the log is named on the inspector line.
        let reasons = history.get(&worker).unwrap().gap_reasons();
        for reason in [
            GapReason::Denied,
            GapReason::CollectorError,
            GapReason::Paused,
        ] {
            assert!(reasons.contains(&reason), "{reason:?}: {reasons:?}");
        }
        // A byte the log never writes reads as a gap, never as a state.
        assert_eq!(
            RunState::from_code(0x80),
            RunState::Gap(GapReason::Unavailable)
        );
        assert_eq!(
            RunState::from_code(b' '),
            RunState::Gap(GapReason::Unavailable)
        );
        for code in 0x21..=0x7e_u8 {
            assert_eq!(RunState::from_code(state(code).code()), state(code));
        }
        for reason in GapReason::ALL {
            let gap = RunState::Gap(reason);
            assert_eq!(RunState::from_code(gap.code()), gap);
        }
    }

    /// PX-092-G01: when no scan read the process for three intervals, a
    /// read state does not stand for that span: a `stale` gap at the
    /// deadline, written when the next read arrives. Not after a pause or a
    /// gap, which already say the state was not read.
    #[test]
    fn a_state_no_scan_read_for_three_intervals_is_a_stale_gap() {
        let mut history = history(900);
        let worker = key(300, 7);
        history.record(at(0), SECOND, HOST, &[in_state(&worker, b'S')]);
        history.record(at(1), SECOND, HOST, &[in_state(&worker, b'S')]);
        // Exactly three intervals: not stale.
        history.record(at(4), SECOND, HOST, &[in_state(&worker, b'S')]);
        assert_eq!(states(&history, &worker), vec![(0, state(b'S'))]);
        // More than three: stale at the deadline, then the read state again.
        history.record(at(10), SECOND, HOST, &[in_state(&worker, b'S')]);
        assert_eq!(
            states(&history, &worker),
            vec![
                (0, state(b'S')),
                (7000, RunState::Gap(GapReason::Stale)),
                (10_000, state(b'S')),
            ]
        );
        // After a pause, nothing stale: the pause says so already.
        history.pause(at(11));
        history.record(at(30), SECOND, HOST, &[in_state(&worker, b'S')]);
        assert_eq!(
            states(&history, &worker)[3..],
            [
                (11_000, RunState::Gap(GapReason::Paused)),
                (30_000, state(b'S'))
            ]
        );
    }

    /// PX-092-G01, the bounds: at most 900 items, nothing older than the
    /// window, oldest first, never reallocated, preallocated within the
    /// byte budget; a state lasting into the window is kept at its edge,
    /// marked as begun before it, and released once the history's end
    /// leaves the window.
    #[test]
    fn the_run_state_log_stays_within_its_bounds_and_evicts_oldest_first() {
        // At and past the item bound: a state flipping at every read.
        let mut history = history(900);
        let worker = key(300, 7);
        let capacity = {
            history.record(at_ms(0), SECOND, HOST, &[in_state(&worker, b'S')]);
            history.get(&worker).unwrap().run_state().capacity()
        };
        assert_eq!(capacity, MAX_HISTORY_SAMPLES);
        for read in 1..=(MAX_HISTORY_SAMPLES as u64 + 5) {
            let code = if read % 2 == 0 { b'S' } else { b'R' };
            history.record(at_ms(read * 100), SECOND, HOST, &[in_state(&worker, code)]);
            let log = history.get(&worker).unwrap().run_state();
            assert!(log.len() <= MAX_HISTORY_SAMPLES);
            assert_eq!(log.capacity(), capacity, "never reallocated");
        }
        let log = history.get(&worker).unwrap().run_state();
        assert_eq!(log.len(), MAX_HISTORY_SAMPLES);
        assert_eq!(log.evicted(), 6, "the six oldest");
        assert_eq!(log.first().map(|(at, _)| at), Some(600));
        assert_eq!(log.last().map(|(at, _)| at), Some(90_500));
        assert!(!log.began_before_window());

        // By age: a 60 s window, a change every 10 s, then one state for
        // longer than the window.
        let mut history = super::tests::history(60);
        for (second, code) in [(0, b'S'), (10, b'R'), (20, b'S')] {
            let interval = Duration::from_secs(10);
            history.record(at(second), interval, HOST, &[in_state(&worker, code)]);
        }
        for second in 21..=79 {
            history.record(at(second), SECOND, HOST, &[in_state(&worker, b'S')]);
        }
        // At 79 s the window starts at 19 s: the item at 10 s is in force
        // there until 20 s, so it is kept at the edge.
        assert_eq!(
            states(&history, &worker),
            vec![(19_000, state(b'R')), (20_000, state(b'S'))]
        );
        assert!(history
            .get(&worker)
            .unwrap()
            .run_state()
            .began_before_window());
        // At 80 s the window starts exactly at 20 s: the older one goes.
        history.record(at(80), SECOND, HOST, &[in_state(&worker, b'S')]);
        assert_eq!(states(&history, &worker), vec![(20_000, state(b'S'))]);
        // Unchanging past the window: kept at the edge, never emptied, and
        // never claimed as a gap.
        for second in 81..=200 {
            history.record(at(second), SECOND, HOST, &[in_state(&worker, b'S')]);
            let log = history.get(&worker).unwrap().run_state();
            assert_eq!(log.len(), 1, "{second} s");
            assert!(log
                .iter()
                .all(|(offset, _)| offset + 60_000 >= second * 1000));
        }
        let entry = history.get(&worker).unwrap();
        assert_eq!(states(&history, &worker), vec![(140_000, state(b'S'))]);
        assert!(entry.run_state().began_before_window());
        assert!(!entry.gap_began_before_window(), "a state, not a gap");
        // As a series counts: each item once as it is cut at the edge, and
        // once more as it is dropped (0 s and 10 s).
        assert_eq!(entry.run_state().evicted(), 5);
        // A new state ends the clip at the next eviction; an exit ends the
        // log, which empties once the exit leaves the window.
        history.record(at(201), SECOND, HOST, &[in_state(&worker, b'T')]);
        history.record(
            at(202),
            SECOND,
            HOST,
            &[observed(
                &worker,
                Observation::Left(Departure::Exited(Exit::Unlisted)),
            )],
        );
        history.expire(at(261));
        assert_eq!(
            states(&history, &worker),
            vec![(201_000, state(b'T'))],
            "in force until the exit at 202 s, after the edge at 201 s"
        );
        history.expire(at(262));
        assert!(states(&history, &worker).is_empty());
        assert!(history.get(&worker).unwrap().is_empty());
    }

    /// PX-092-G01, PID reuse: two instances under one PID keep separate
    /// run-state logs; the newer one inherits nothing.
    #[test]
    fn pid_reuse_keeps_separate_run_state_logs() {
        let mut history = history(900);
        let (old, new) = (key(300, 7), key(300, 99));
        history.record(at(0), SECOND, HOST, &[in_state(&old, b'T')]);
        history.record(
            at(1),
            SECOND,
            HOST,
            &[
                observed(&old, Observation::Left(Departure::Exited(Exit::Replaced))),
                in_state(&new, b'R'),
            ],
        );
        assert_eq!(states(&history, &old), vec![(0, state(b'T'))]);
        assert_eq!(states(&history, &new), vec![(1000, state(b'R'))]);
    }

    /// PX-092-G01 (Mutation testing, G10): a read not after the run-state
    /// log's newest item records nothing at all, so the series and the log
    /// never disagree about a read. A pause in the millisecond of a read
    /// whose figures were both a repeated (unwritten) gap puts the series'
    /// `paused` at the read and the log's 1 ms after it; a read in that next
    /// millisecond is then refused and counted, never half recorded.
    #[test]
    fn a_read_not_after_the_run_state_log_records_nothing() {
        // No host summary: only the worker's refusal is counted.
        let mut history = history(900).without_host_summary();
        let worker = key(300, 7);
        let denied = |code| {
            observed(
                &worker,
                Observation::Read {
                    cpu_over_ms: 1_000,
                    cpu: Reading::Gap(GapReason::Denied),
                    resident: Reading::Gap(GapReason::Denied),
                    state: state(code),
                },
            )
        };
        history.record(at_ms(1000), SECOND, HOST, &[denied(b'S')]);
        history.record(at_ms(2000), SECOND, HOST, &[denied(b'S')]);
        history.pause(at_ms(2000));
        assert_eq!(
            cpu(&history, &worker).last(),
            Some(&(2000, Reading::Gap(GapReason::Paused)))
        );
        assert_eq!(
            states(&history, &worker).last(),
            Some(&(2001, RunState::Gap(GapReason::Paused)))
        );
        let refused = history.counters().not_after;
        history.record(at_ms(2001), SECOND, HOST, &[denied(b'T')]);
        assert_eq!(history.counters().not_after, refused + 1);
        assert_eq!(
            cpu(&history, &worker).last(),
            Some(&(2000, Reading::Gap(GapReason::Paused))),
            "the series took nothing"
        );
        assert!(!states(&history, &worker).contains(&(2001, state(b'T'))));
        history.record(at_ms(2002), SECOND, HOST, &[denied(b'T')]);
        assert_eq!(states(&history, &worker).last(), Some(&(2002, state(b'T'))));
    }
}
