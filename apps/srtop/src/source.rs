//! Typed, injectable one-shot process snapshots and process-instance identity
//! (design §§6.3, 8, 12, 22; PX-002 records, PX-003 identity and completeness,
//! PX-004 retention, PX-007 system-wide figures, PX-012 owners and the
//! accounts a source states, PX-018 each record's parent PID and start time).
//! This module reads no process state: adapters live in their own modules and the
//! fake adapter below uses constants only, with no OS enumeration or clock read.
//!
//! What a degraded scan carries is bounded several times over, and the bounds
//! are independent: [`MAX_RECORDED_ISSUES`] bounds the human-readable
//! explanations, while two [`PidLedger`]s bound the identities the scan leaves
//! uncertain — [`SkippedRecords`] for the records it read and could not use,
//! [`CappedRecords`] for the entries it listed but never read. No bound is
//! derived from another: a scan that dropped explanations still names both what
//! it skipped and what it never reached, and only the *counts* are unbounded,
//! because they are numbers.
use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use crate::inspector::ProcessState;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceId(pub String);

/// Host identity of the machine the source enumerated, as observed by the source.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HostId(pub String);

/// Boot identity: PIDs and creation tokens are only comparable within one boot.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BootId(pub String);

/// PID-namespace identity; the same PID number means different processes in
/// different namespaces (K1, `/proc/<pid>/ns/pid`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PidNamespaceId(pub u64);

/// UTC wall-clock sample time; never a process creation/identity token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotTime(pub SystemTime);

/// The highest-resolution process creation token the source can observe.
/// Rounded start-time seconds are never used as a discriminator (PX-003).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CreationToken {
    /// Linux `/proc/<pid>/stat` field 22: start time in kernel clock ticks since
    /// boot (K1). USER_HZ is normally 100, so this resolves to 10 ms, and it is
    /// not derived from a rounded seconds value.
    LinuxBootTicks(u64),
    /// Opaque token minted by a non-OS source. Never an OS identity claim.
    Opaque(String),
}

/// Full process-instance identity. No single component is an identity: a PID, a
/// row position or a display name is never a process instance (design §4).
/// The creation token is mandatory — a source that cannot observe one must report
/// the record as an enumeration issue instead of emitting an unidentified row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProcessKey {
    pub source: SourceId,
    pub host: Observed<HostId>,
    pub boot: Observed<BootId>,
    pub pid_namespace: Observed<PidNamespaceId>,
    pub pid: Observed<u32>,
    pub creation: CreationToken,
    /// The thread this key names within that process instance (PX-019), or
    /// `None` for the process (thread group) itself. A thread's identity is
    /// its process's whole identity above *and* its own TID and creation
    /// token, so a thread that ends and a newcomer under the same TID — in
    /// the same process or in a later instance of the same PID — are
    /// different keys and never share an item ID.
    pub thread: Option<ThreadIdentity>,
}

/// The thread component of a [`ProcessKey`] (PX-019): the thread's own ID and
/// the highest-resolution creation token the source observes for it. On Linux
/// the token is field 22 of `/proc/<pid>/task/<tid>/stat`, the thread's start
/// time in clock ticks since boot, read in the same read as the thread's name
/// and counters. A TID alone is never a thread instance: the kernel hands TIDs
/// out from the same allocator as PIDs and reuses them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ThreadIdentity {
    pub tid: u32,
    pub creation: CreationToken,
}

impl ProcessKey {
    /// The key of the process this key belongs to: itself for a process, its
    /// process instance for a thread (PX-019).
    pub fn process_key(&self) -> ProcessKey {
        ProcessKey {
            thread: None,
            ..self.clone()
        }
    }

    /// Whether this key names a thread rather than a process (PX-019).
    pub fn is_thread(&self) -> bool {
        self.thread.is_some()
    }

    /// Whether this key is a thread of the process `process` names: the same
    /// process instance, compared whole, never by PID alone (PX-019).
    pub fn is_thread_of(&self, process: &ProcessKey) -> bool {
        self.thread.is_some()
            && process.thread.is_none()
            && self.source == process.source
            && self.host == process.host
            && self.boot == process.boot
            && self.pid_namespace == process.pid_namespace
            && self.pid == process.pid
            && self.creation == process.creation
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MissingReason {
    Unavailable,
    Denied,
}

impl MissingReason {
    /// Short, publishable wording for a status line. The reason a scan could not
    /// see something is part of the honest answer, not diagnostic-only detail.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Denied => "permission denied",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Observed<T> {
    Known(T),
    Missing(MissingReason),
}

/// CPU time one process instance was scheduled for across one measured
/// interval: the counter delta in the kernel's own clock ticks, the tick rate
/// that converts it to seconds, and the monotonic time between the two samples
/// (PX-006). Stored exactly; [`crate::metric::cpu_cell`] turns it into text once,
/// at projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CpuInterval {
    /// `utime + stime` now, less the same counter at the previous sample.
    pub ticks: u64,
    /// Clock ticks per second of the kernel that counted them.
    pub ticks_per_second: u64,
    /// Monotonic time between the two samples; never a wall-clock difference.
    pub elapsed: Duration,
}

/// A process instance's CPU usage, which only exists *between* two samples.
///
/// Not an [`Observed`], because it has a state `Observed` cannot say: a process
/// seen once is not unreadable, it simply has no interval yet. Neither that
/// state nor an unread one is ever a measured zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CpuUsage {
    /// Measured across one interval of the same process instance.
    Measured(CpuInterval),
    /// The first sample of this process instance — a new process, or a new
    /// instance under a reused PID — so there is nothing to subtract yet.
    WarmingUp,
    /// No interval could be measured: the counters or tick rate were unread or
    /// denied, a counter went backwards, or the interval did not advance.
    Missing(MissingReason),
}

/// Why one system-wide figure is not published (PX-007). It is never a zero:
/// [`crate::summary`] words each of these, and a figure it cannot state carries
/// no digit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FigureGap {
    /// This source does not provide the figure at all: a test source, or a
    /// platform no collector reads it on.
    NotProvided,
    /// The file the figure comes from could not be read, or reading it was
    /// refused.
    Unread(MissingReason),
    /// The file was read and did not hold what the figure needs, or held values
    /// no kernel writes: a field missing or malformed, or a part larger than its
    /// own total.
    Unusable,
}

/// One system-wide figure, or why it is not published (PX-007).
pub type Figure<T> = Result<T, FigureGap>;

/// Clock ticks every logical CPU spent busy, and in all, across one interval
/// between two reads of the source's `stat` (PX-007). Stored exactly;
/// [`crate::summary`] turns it into text once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SystemCpuInterval {
    /// Busy ticks summed over every logical CPU: user, nice, system, irq,
    /// softirq and steal ([`crate::metric::SYSTEM_CPU`]).
    pub busy: u64,
    /// Busy plus idle (idle and iowait) ticks summed over every logical CPU:
    /// the denominator, so a share of it is a share of all of them.
    pub total: u64,
    /// The logical CPUs the source listed — its `cpuN` lines — at the second
    /// read, when it could count them.
    pub cpus: Option<u32>,
}

/// The host's overall CPU usage, which, like a process's, exists only between
/// two samples (PX-007). None of the states but `Measured` is a quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SystemCpu {
    /// Measured across one interval of the same boot, between two consecutive
    /// successful reads.
    Measured(SystemCpuInterval),
    /// The first read of this boot's counters, or the first after a read that
    /// failed: nothing to subtract yet, and an outage is never averaged in.
    WarmingUp,
    /// The counters went backwards, did not advance at all, or were read over a
    /// different number of logical CPUs than the previous read: there is no
    /// interval to divide, so no share — never a zero and never a spike.
    Interrupted,
    /// The counters could not be read or used.
    Missing(FigureGap),
}

/// Memory as the source reports it, in bytes (PX-007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MemoryFigures {
    /// `MemTotal`: usable RAM.
    pub total: u64,
    /// `MemAvailable`: the kernel's estimate of the memory available for
    /// starting new applications without swapping.
    pub available: u64,
}

/// Swap space as the source reports it, in bytes (PX-007). A `total` of zero is
/// a host with no swap space at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SwapFigures {
    /// `SwapTotal`.
    pub total: u64,
    /// `SwapFree`.
    pub free: u64,
}

/// The host's memory as its kernel breaks it down, in bytes (PX-054): the
/// `meminfo` fields [`crate::hostmem`] accounts for. `MemTotal`, `MemFree`,
/// `Buffers` and `Cached` are written by every kernel; a field an older kernel
/// or another configuration does not write is `None` — absent, which is never
/// the same as zero. Stored exactly as read: no field is clamped, subtracted or
/// checked against another here, so the rules live in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MemoryDetail {
    /// `MemTotal`: usable RAM.
    pub total: u64,
    /// `MemFree`: RAM in no use at all.
    pub free: u64,
    /// `MemAvailable`: the kernel's estimate of what new applications can use
    /// without swapping. Not free memory, and not a sum of other fields.
    pub available: Option<u64>,
    /// `Buffers`: raw block-device pages.
    pub buffers: u64,
    /// `Cached`: the page cache, which includes `Shmem` and excludes
    /// `SwapCached`.
    pub cached: u64,
    /// `Shmem`: shared memory and tmpfs, a part of `Cached`.
    pub shared: Option<u64>,
    /// `SReclaimable`: the part of the kernel's slab it can reclaim.
    pub reclaimable_slab: Option<u64>,
    /// `SwapCached`: pages in RAM that also still hold their swap space.
    pub swap_cached: Option<u64>,
}

/// The most huge-page sizes one sample carries (PX-054). No architecture
/// Linux runs on offers this many (arm64 with 4 KiB pages has four), and a
/// source that lists more says how many were left out.
pub const MAX_HUGE_PAGE_SIZES: usize = 8;

/// One pool of persistent huge pages of one size, in pages (PX-054).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct HugePagePool {
    /// The size of one page of this pool, in bytes.
    pub page_bytes: u64,
    /// Pages in the pool (`nr_hugepages`, `HugePages_Total`), surplus pages
    /// included.
    pub total: u64,
    /// Pages of the pool not yet allocated (`free_hugepages`).
    pub free: u64,
    /// Free pages already promised to a mapping (`resv_hugepages`).
    pub reserved: u64,
    /// Pages in the pool above its configured size (`surplus_hugepages`).
    pub surplus: u64,
}

/// The host's huge-page pools, one per page size, in ascending size (PX-054).
/// No pool at all is a kernel without huge-page support, and a pool of zero
/// pages is a size nothing was allocated for: both are states, not failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HugePages {
    pools: [Option<HugePagePool>; MAX_HUGE_PAGE_SIZES],
    /// Sizes the source listed beyond [`MAX_HUGE_PAGE_SIZES`], which were not
    /// read: the largest ones. Their pools are unknown, never empty.
    pub omitted: usize,
    /// Whether the source lists every size the kernel supports (the sysfs
    /// pool directory) or only the default one (`meminfo`).
    pub every_size: bool,
}

impl HugePages {
    /// The `pools` a source listed, kept in ascending page size up to the
    /// bound; the rest are counted, never silently dropped.
    pub fn new(mut pools: Vec<HugePagePool>, every_size: bool) -> Self {
        pools.sort();
        let omitted = pools.len().saturating_sub(MAX_HUGE_PAGE_SIZES);
        let mut kept = [None; MAX_HUGE_PAGE_SIZES];
        for (slot, pool) in kept.iter_mut().zip(pools) {
            *slot = Some(pool);
        }
        Self {
            pools: kept,
            omitted,
            every_size,
        }
    }

    /// These pools and `unread` more sizes the source listed and did not
    /// read (PX-054): counted, and never stated as empty.
    #[must_use]
    pub fn with_unread_sizes(mut self, unread: usize) -> Self {
        self.omitted = self.omitted.saturating_add(unread);
        self
    }

    /// The pools, in ascending page size.
    pub fn pools(&self) -> impl Iterator<Item = &HugePagePool> {
        self.pools.iter().flatten()
    }
}

/// The kernel's 1-, 5- and 15-minute load averages in hundredths, exactly as it
/// prints them (PX-007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LoadAverages {
    pub one: u64,
    pub five: u64,
    pub fifteen: u64,
}

/// Why the memory detail could not be stated (PX-054): the gap, and, for a
/// `meminfo` the collector read but could not use, the first field whose line
/// was missing (a required field) or malformed (any field), so the published
/// reason names that field and never blames one that parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MemoryDetailGap {
    pub gap: FigureGap,
    /// The `meminfo` key at fault, where the gap is [`FigureGap::Unusable`].
    pub field: Option<&'static str>,
}

impl MemoryDetailGap {
    /// `meminfo` was read and its line for `field` is missing or malformed.
    pub fn unusable(field: &'static str) -> Self {
        Self {
            gap: FigureGap::Unusable,
            field: Some(field),
        }
    }
}

impl From<FigureGap> for MemoryDetailGap {
    fn from(gap: FigureGap) -> Self {
        Self { gap, field: None }
    }
}

/// The most block devices one sample reads (PX-055): the first this many
/// lines of `/proc/diskstats`, in the kernel's order. Each is read with its
/// sysfs entry, and each is one row of the disk table, so this bounds the
/// sample's reads, its memory and the table's catch-up snapshot. Lines past
/// it are counted and never read, and the host total is then unavailable,
/// because a disk among them would be missing from it.
pub const MAX_DISK_DEVICES: usize = 1024;

/// The most lower devices one device's stacking names (PX-055): the entries
/// of its sysfs `slaves` directory. The rest are counted.
pub const MAX_LOWER_DEVICES: usize = 16;

/// The discard counters of one `/proc/diskstats` line (PX-055), written by
/// kernels since 4.18 (fields 12 and 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiscardCounters {
    /// Field 12: discards completed.
    pub completed: u64,
    /// Field 14: sectors discarded, in 512-byte units.
    pub sectors: u64,
}

/// One block device's line of `/proc/diskstats` (PX-055;
/// Documentation/admin-guide/iostats.rst), stored exactly as read: no field
/// is subtracted, compared or clamped here. Every counter is cumulative
/// except `in_flight`, and every one resets at boot, on reattachment or
/// reinitialization of the device, or when it overflows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiskCounters {
    pub major: u32,
    pub minor: u32,
    /// The kernel's name for the device, as printed: printable ASCII with no
    /// space, at most [`MAX_DISK_NAME_BYTES`] bytes.
    pub name: String,
    /// Field 1: reads completed.
    pub reads: u64,
    /// Field 3: sectors read, in 512-byte units.
    pub sectors_read: u64,
    /// Field 5: writes completed.
    pub writes: u64,
    /// Field 7: sectors written, in 512-byte units.
    pub sectors_written: u64,
    /// Field 9: I/Os in progress now. A level, not a counter.
    pub in_flight: u64,
    /// Field 10: milliseconds during which I/O was in progress.
    pub io_ms: u64,
    /// Fields 12 and 14, absent before Linux 4.18.
    pub discards: Option<DiscardCounters>,
    /// Field 16: flush requests completed, absent before Linux 5.5. The
    /// kernel does not track it for partitions.
    pub flushes: Option<u64>,
}

/// The longest device name a `/proc/diskstats` line may carry (PX-055). The
/// kernel's own bound is 32 bytes (`DISK_NAME_LEN`); a longer name is not
/// the kernel's and refuses the file.
pub const MAX_DISK_NAME_BYTES: usize = 64;

/// What a block device is, as its sysfs entry states it (PX-055). The kind
/// decides whether the device is added to the host total
/// ([`crate::diskio::counted`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DiskKind {
    /// A whole disk with no lower device: the bottom of a stack.
    Disk,
    /// A partition (its sysfs entry has a `partition` file) of the disk
    /// `parent` names: the kernel's name for it, or its `major:minor` where
    /// that disk is not among the devices read.
    Partition { parent: String },
    /// A device-mapper device (`dm/`), with its `dm/name` where readable.
    DeviceMapper { name: Option<String> },
    /// An md RAID array (`md/`).
    Md,
    /// A loop device (major 7, or a `loop/` directory).
    Loop,
    /// A compressed RAM disk (`comp_algorithm`, zram).
    Zram,
    /// A RAM disk (major 1, brd).
    RamDisk,
    /// Any other device with lower devices (`slaves/`): bcache, for one.
    Stacked,
    /// A hidden path of a native NVMe multipath device (`hidden` is 1),
    /// with the head that claims it once the read has found it (the head's
    /// parent device, the NVMe subsystem, links the path's controller, and
    /// both state the same `nsid`): its I/O is the head's where the head
    /// accounts I/O.
    HiddenPath { head: Option<String> },
    /// A hidden multipath path whose head does not account I/O
    /// (`queue/iostats` 0: every NVMe head before Linux 6.2, or one whose
    /// accounting was turned off): the path carries
    /// the I/O in its own counters and is added in the head's place.
    MultipathPath { head: String },
    /// A multipath head that does not account I/O (`queue/iostats` 0): not
    /// added; its paths are, and are its lower devices here.
    MultipathHead,
    /// A whole disk whose `device` link is on a network block bus (`rbd`):
    /// its I/O may be served by disks of this very host (a hyperconverged
    /// Ceph OSD), so it is not added.
    NetworkBlock { bus: String },
    /// A whole disk with no medium (`size` is 0): an empty optical drive or
    /// card reader, an unconnected network block device. It can do no I/O.
    NoMedium,
    /// A whole disk with no lower device listed and no hardware behind it
    /// (no `device` link): a ZFS volume, a network block device, a
    /// userspace block device. It may sit on other disks without saying so.
    Virtual,
}

/// A block device's place in the stacking (PX-055), from its sysfs entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiskTopology {
    pub kind: DiskKind,
    /// The devices directly beneath it (`slaves/`), at most
    /// [`MAX_LOWER_DEVICES`], sorted.
    pub lower: Vec<String>,
    /// Lower devices listed beyond that bound.
    pub lower_omitted: usize,
    /// The disk sequence number (`diskseq`, Linux 5.15+): a new number for
    /// every disk the kernel creates, and for a loop device whose backing
    /// file changes. A partition's is its disk's.
    pub diskseq: Option<u64>,
    /// A stable identifier where sysfs states one: a device-mapper UUID, or
    /// the disk's `wwid`. Sanitized.
    pub stable_id: Option<String>,
    /// Whether the device's queue accounts I/O (`queue/iostats`), read for
    /// whole disks and multipath paths, and for a partition from its disk,
    /// whose queue it shares; `None` where the attribute is
    /// absent, which a kernel's sysfs never is and a fixture may be, taken
    /// as the kernel's default of accounting.
    pub iostats: Option<bool>,
}

/// Why a device's stacking is not known (PX-055). Never guessed from its
/// name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TopologyGap {
    /// The source reads no sysfs block directory at all.
    NotProvided,
    /// No sysfs entry by the device's name.
    NotListed,
    /// The entry could not be read, or reading it was refused.
    Unread(MissingReason),
    /// The entry exists and has no `dev` attribute.
    NoDevAttribute,
    /// The entry's `dev` is not a `major:minor`.
    UnusableDev,
    /// The entry's `dev` is another device's `major:minor`.
    Mismatch { major: u32, minor: u32 },
    /// The device is a partition whose disk's entry has no `dev` attribute.
    ParentNoDevAttribute,
    /// The device is a partition whose disk's `dev` is not a `major:minor`.
    ParentUnusableDev,
    /// A hidden device that no visible device among those read claims as
    /// its multipath path: a path whose head was not read, or a namespace
    /// the kernel hid for another reason (an unsupported command set).
    NoMultipathHead,
    /// The entry's `queue/iostats` is not `0` or `1`.
    UnusableIostats,
    /// The device is a partition whose disk's `queue/iostats` is not `0`
    /// or `1`: whether the partition's counters move is not known.
    ParentUnusableIostats,
    /// The device is a partition whose disk's `queue/iostats` could not be
    /// read, or reading it was refused.
    ParentIostatsUnread(MissingReason),
}

/// What is wrong with one `diskstats` line no kernel writes (PX-055).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LineFault {
    /// Longer than the line bound, in bytes.
    TooLong,
    /// Not UTF-8, or no `major minor name` at its start.
    NoDeviceFields,
    /// The device name is not printable ASCII of at most
    /// [`MAX_DISK_NAME_BYTES`].
    BadName,
    /// Fewer than eleven counters.
    TooFewCounters(usize),
    /// More counters than the field bound.
    TooManyCounters,
    /// A counter that is not a decimal fitting 64 bits.
    BadCounter,
    /// The device name a previous line already listed.
    Duplicate(String),
}

/// Why no disk figure was stated (PX-055): the gap, and, for a `diskstats`
/// that was read and refused, the first line at fault (counted from 1) and
/// what is wrong with it, so the published reason names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiskstatsGap {
    pub gap: FigureGap,
    pub fault: Option<(usize, LineFault)>,
}

impl From<FigureGap> for DiskstatsGap {
    fn from(gap: FigureGap) -> Self {
        Self { gap, fault: None }
    }
}

/// The disk figure of one sample (PX-055).
pub type DiskFigure = Result<DiskActivity, DiskstatsGap>;

/// Why a device has no rate this sample (PX-055): every case is a new
/// baseline, published as warming up and never as a zero rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NewBaseline {
    /// The first read of the disk statistics, or the first after a read that
    /// failed.
    FirstRead,
    /// A device the previous read did not list: hot-plugged, or back after
    /// it was removed.
    NewDevice,
    /// The same name with another `major:minor` or disk sequence number: the
    /// device was removed and created again between the two reads.
    Recreated,
    /// A counter went back: the device was reset or reinitialized, or a
    /// counter overflowed.
    CountersWentBack,
    /// No time passed between the two reads: there is no interval to divide.
    NoInterval,
}

/// The counter differences of one device across one measured interval
/// (PX-055). Stored exactly; [`crate::diskio`] turns them into rates once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiskInterval {
    /// Monotonic time between the two reads; never a wall-clock difference.
    pub elapsed: Duration,
    pub reads: u64,
    pub sectors_read: u64,
    pub writes: u64,
    pub sectors_written: u64,
    pub io_ms: u64,
    /// Present only where both reads carried the discard counters.
    pub discard_sectors: Option<u64>,
    /// Present only where both reads carried the flush counter.
    pub flushes: Option<u64>,
}

/// A device's rates this sample (PX-055).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiskRate {
    Measured(DiskInterval),
    /// A new baseline: no rate until the next read.
    WarmingUp(NewBaseline),
}

/// One block device of a sample (PX-055).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiskDevice {
    pub counters: DiskCounters,
    pub topology: Result<DiskTopology, TopologyGap>,
    pub rate: DiskRate,
}

/// The block devices one sample read (PX-055), in the kernel's order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiskActivity {
    /// At most [`MAX_DISK_DEVICES`].
    pub devices: Vec<DiskDevice>,
    /// Complete lines listed past that bound, which were not read.
    pub not_read: usize,
    /// Whether the file ran past the byte bound of its read, so that more
    /// devices than `not_read` may have been left out.
    pub truncated: bool,
}

impl DiskActivity {
    /// Whether every device the kernel listed was read.
    pub fn complete(&self) -> bool {
        self.not_read == 0 && !self.truncated
    }
}

/// The most network interfaces one sample reads (PX-056): the first this many
/// interface lines of `/proc/net/dev`, in the kernel's order. Each is read
/// with its sysfs entry and is one row of the interface table, so this bounds
/// the sample's reads, its memory and the table's catch-up snapshot. Lines
/// past it are counted and never read, and the host total is then
/// unavailable, because an interface among them may be one it adds.
pub const MAX_NET_INTERFACES: usize = 1024;

/// The most lower interfaces one interface's stacking names (PX-056): its
/// sysfs `lower_*` links. The rest are counted.
pub const MAX_LOWER_INTERFACES: usize = 16;

/// The longest interface name a `/proc/net/dev` line may carry (PX-056): the
/// kernel's `IFNAMSIZ` (16) less its terminating NUL. A longer name is not
/// the kernel's and refuses the file.
pub const MAX_NET_NAME_BYTES: usize = 15;

/// One network interface's line of `/proc/net/dev` (PX-056), stored exactly
/// as read: the kernel's 64-bit link statistics (`rtnl_link_stats64`, what
/// `dev_get_stats` returns), each cumulative since the interface was
/// created. Bytes and packets are separate counters in separate fields and
/// are never mixed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetCounters {
    /// The kernel's name for the interface: at most [`MAX_NET_NAME_BYTES`]
    /// bytes, with no `:`, `/` or space.
    pub name: String,
    /// Receive field 1: bytes received.
    pub rx_bytes: u64,
    /// Receive field 2: packets received.
    pub rx_packets: u64,
    /// Transmit field 1: bytes sent.
    pub tx_bytes: u64,
    /// Transmit field 2: packets sent.
    pub tx_packets: u64,
}

/// What a network interface is, as its sysfs entry states it (PX-056). The
/// kind decides whether the interface is added to the host total
/// ([`crate::netio::counted`]); it is never read from the interface's name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NetKind {
    /// An interface with hardware behind it (a `device` link: a PCI, USB,
    /// virtio, platform … network device), nothing beneath it (no `lower_*`
    /// link) and its own interface as its link (`iflink` = `ifindex`): the
    /// bottom of a stack. `bus` is the device's bus (`device/subsystem`),
    /// where readable.
    Hardware { bus: Option<String> },
    /// An interface with hardware behind it whose `iflink` names another
    /// interface index: it is carried by that interface (a DSA switch port
    /// before its kernel linked it as an upper, an IPoIB child).
    Carried { bus: Option<String>, by: u32 },
    /// The loopback interface (`flags` has `IFF_LOOPBACK`).
    Loopback,
    /// An interface with interfaces beneath it (`lower_*` links): a bond,
    /// a team, a bridge with ports, a VLAN, a macvlan or ipvlan, a VXLAN
    /// bound to a device. `devtype` is the kernel's `DEVTYPE`, where set.
    Stacked { devtype: Option<String> },
    /// An interface with no hardware behind it and nothing beneath it: a
    /// veth, a tun or tap, WireGuard, a tunnel, a dummy, a bridge or bond
    /// with nothing enslaved. `devtype` is the kernel's `DEVTYPE`, or `tun`
    /// or `tap` from `tun_flags`, where either is set.
    Virtual { devtype: Option<String> },
    /// A switchdev port representor (verification round 1, F1): hardware
    /// whose `phys_port_name` is a devlink PCI function port name the
    /// kernel generates (`pfN`, `pfNvfM`, `pfNsfM`, with an optional
    /// controller `cK` prefix) and which states a `phys_switch_id`. Its
    /// counters are the represented function's traffic (mlx5
    /// `mlx5e_rep_get_stats`): an mlx5 uplink counts it too, and the
    /// function's own interface where it is here; on drivers whose uplink
    /// counts its own queues, offloaded function traffic is in no added
    /// counter.
    Representor { port: String },
    /// A wireless monitor interface (verification round 1, F2): `type`
    /// 801-803 (`ARPHRD_IEEE80211`, `_PRISM`, `_RADIOTAP`). It receives
    /// copies of frames its radio carries for its other interfaces.
    Monitor,
    /// Hardware that is a function of another device (verification round 1,
    /// F1): an SR-IOV virtual function (its `device` has a `physfn` link) or
    /// an auxiliary-bus sub-function (its `device` is on the `auxiliary`
    /// bus). `parent` is the parent device directory's identity (device and
    /// inode), shared by every function of that device, whose `net/`
    /// directory the collector lists once per sample. `of`
    /// is the first of them read in this sample as added hardware: then
    /// whether that interface's counters already include this one's traffic
    /// depends on the driver and its switch mode, and the total is not
    /// stated. With no such parent it is added like other hardware.
    Function {
        bus: Option<String>,
        sr_iov: bool,
        parent: (u64, u64),
        of: Option<String>,
    },
}

/// A network interface's identity and place in the stacking (PX-056), from
/// its sysfs entry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetTopology {
    pub kind: NetKind,
    /// The interface index (`IFINDEX` of `uevent`): kept across a rename,
    /// new for a recreated interface unless one was asked for.
    pub ifindex: u32,
    /// The index of the interface this one sends through (`iflink`): its own
    /// for most, the lower interface's for a VLAN or macvlan, the peer's for
    /// a veth (whose peer may be in another network namespace), 0 for a
    /// tunnel bound to none.
    pub iflink: u32,
    /// The inode of the interface's sysfs directory: kept across a rename,
    /// new for an interface created again (sysfs numbers every directory it
    /// creates afresh), so a recreation under the same index is told apart.
    pub instance: Option<u64>,
    /// The interfaces directly beneath it (`lower_*`), at most
    /// [`MAX_LOWER_INTERFACES`], sorted.
    pub lower: Vec<String>,
    /// Lower interfaces listed beyond that bound.
    pub lower_omitted: usize,
    /// The interface it is enslaved to (`master`: a bond, team or bridge),
    /// where it has one. Shown only; it decides nothing.
    pub master: Option<String>,
}

/// Why a network interface's kind or identity is not known (PX-056): which
/// sysfs attribute of which interface is at fault. Never guessed from its
/// name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum InterfaceGap {
    /// The source reads no sysfs network directory at all.
    NotProvided,
    /// No sysfs entry by the interface's name.
    NotListed,
    /// An attribute (or `entry`, the directory itself) could not be read, or
    /// reading it was refused.
    Unread {
        attribute: &'static str,
        reason: MissingReason,
    },
    /// An attribute every interface has is absent.
    Missing(&'static str),
    /// An attribute is not what the kernel writes.
    Unusable(&'static str),
    /// The entry's `uevent` names another interface (`INTERFACE=`): it was
    /// renamed between the reads of `/proc/net/dev` and of sysfs.
    Renamed { sysfs: String },
    /// Another interface read states the same index: one of them changed
    /// between the reads.
    DuplicateIndex(u32),
}

/// What is wrong with one `/proc/net/dev` line no kernel writes (PX-056).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NetLineFault {
    /// The two header lines do not name bytes and then packets first under
    /// both Receive and Transmit.
    Header,
    /// Longer than the line bound, in bytes.
    TooLong,
    /// Not UTF-8, or no `name:` at its start.
    NoName,
    /// The name is empty, longer than [`MAX_NET_NAME_BYTES`], or holds a
    /// byte the kernel refuses in a name.
    BadName,
    /// Not exactly the counters the header names.
    CounterCount { found: usize, expected: usize },
    /// A counter that is not a decimal fitting 64 bits.
    BadCounter,
    /// The interface name a previous line already listed.
    Duplicate(String),
}

/// Why no network figure was stated (PX-056): the gap, and, for a
/// `/proc/net/dev` that was read and refused, the first line at fault
/// (counted from 1) and what is wrong with it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetDevGap {
    pub gap: FigureGap,
    pub fault: Option<(usize, NetLineFault)>,
}

impl From<FigureGap> for NetDevGap {
    fn from(gap: FigureGap) -> Self {
        Self { gap, fault: None }
    }
}

/// The network figure of one sample (PX-056).
pub type NetFigure = Result<NetActivity, NetDevGap>;

/// Why an interface has no rate this sample (PX-056): every case is a new
/// baseline, published as warming up and never as a zero rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetWarmUp {
    /// The first read of `/proc/net/dev`, or the first after one that failed.
    FirstRead,
    /// An interface the previous read did not list, by index or by name.
    NewInterface,
    /// The same name under another index, or the same index with another
    /// sysfs directory: removed and created again between the reads.
    Recreated,
    /// Its index was read at one of the two reads and not at the other, so
    /// whether it is the same interface is not known.
    IdentityUnknown,
    /// A counter went back: the driver reset its statistics, or a counter
    /// wrapped (never taken for a wrap, which a reset cannot be told from).
    CountersWentBack,
    /// No time passed between the two reads.
    NoInterval,
}

/// The counter differences of one interface across one measured interval
/// (PX-056). Stored exactly; [`crate::netio`] turns them into rates once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NetInterval {
    /// Monotonic time between the two reads; never a wall-clock difference.
    pub elapsed: Duration,
    pub rx_bytes: u64,
    pub rx_packets: u64,
    pub tx_bytes: u64,
    pub tx_packets: u64,
}

/// An interface's rates this sample (PX-056).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NetRate {
    /// Measured since the previous read; `renamed_from` names the
    /// interface's name then, where it was renamed in between (same index,
    /// same sysfs directory).
    Measured {
        interval: NetInterval,
        renamed_from: Option<String>,
    },
    /// A new baseline: no rate until the next read.
    WarmingUp(NetWarmUp),
}

/// One network interface of a sample (PX-056).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetInterface {
    pub counters: NetCounters,
    pub topology: Result<NetTopology, InterfaceGap>,
    pub rate: NetRate,
}

/// Interfaces the sysfs network directory lists and `/proc/net/dev` does
/// not (PX-056): sysfs may show another network namespace's interfaces (a
/// container given the host's `/sys`), or an interface came between the
/// reads. Either way the kinds read are not known to be this list's.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SysfsOnly {
    /// The first such name, in the directory's order.
    pub first: String,
    /// How many there are, counting the first.
    pub count: usize,
    /// Whether the directory listing stopped at its bound, so that there may
    /// be more.
    pub at_least: bool,
}

/// The network interfaces one sample read (PX-056), in the kernel's order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NetActivity {
    /// At most [`MAX_NET_INTERFACES`].
    pub interfaces: Vec<NetInterface>,
    /// Complete interface lines listed past that bound, which were not read.
    pub not_read: usize,
    /// Whether the file ran past the byte bound of its read, so that more
    /// interfaces than `not_read` may have been left out.
    pub truncated: bool,
    /// Whether the sysfs network directory lists exactly these interfaces.
    pub sysfs: SysfsCheck,
}

/// Whether the sysfs network directory the kinds were read from lists the
/// interfaces `/proc/net/dev` lists, and no other (PX-056).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SysfsCheck {
    /// The source reads no sysfs network directory (every kind is then
    /// [`InterfaceGap::NotProvided`]).
    NotProvided,
    /// Every interface the directory lists is one `/proc/net/dev` lists.
    Matches,
    /// The directory lists interfaces `/proc/net/dev` does not.
    Others(SysfsOnly),
    /// The directory could not be listed, or listing it was refused.
    Unlisted(MissingReason),
    /// Not checked: `/proc/net/dev` listed interfaces past the read bound,
    /// which sysfs lists too. The total is unavailable for that already.
    Unchecked,
}

impl NetActivity {
    /// Whether every interface the kernel listed was read.
    pub fn complete(&self) -> bool {
        self.not_read == 0 && !self.truncated
    }
}

/// The system-wide figures one scan read beside its records (PX-007). Each is
/// read, and can be missing, on its own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SystemSample {
    pub cpu: SystemCpu,
    pub memory: Figure<MemoryFigures>,
    pub swap: Figure<SwapFigures>,
    /// Whole seconds since boot.
    pub uptime: Figure<u64>,
    pub load: Figure<LoadAverages>,
    /// Memory by kind (PX-054), from the same read as `memory` and `swap`.
    pub memory_detail: Result<MemoryDetail, MemoryDetailGap>,
    /// The huge-page pools (PX-054).
    pub huge_pages: Figure<HugePages>,
    /// Block device activity (PX-055).
    pub disks: DiskFigure,
    /// Network interface activity (PX-056).
    pub network: NetFigure,
}

impl SystemSample {
    /// A source that provides no system-wide figure at all.
    pub fn not_provided() -> Self {
        Self::missing(FigureGap::NotProvided)
    }

    /// Every figure missing for the same reason.
    pub fn missing(gap: FigureGap) -> Self {
        Self {
            cpu: SystemCpu::Missing(gap),
            memory: Err(gap),
            swap: Err(gap),
            uptime: Err(gap),
            load: Err(gap),
            memory_detail: Err(gap.into()),
            huge_pages: Err(gap),
            disks: Err(gap.into()),
            network: Err(gap.into()),
        }
    }
}
pub const MAX_DISPLAY_NAME_CHARS: usize = 128;
/// Shown when a record's name sanitizes to nothing.
pub const UNNAMED_PROCESS: &str = "(unnamed)";
/// Substituted for every control, bidi-override and zero-width character.
pub const REPLACEMENT: char = '\u{fffd}';

/// A process name that is safe to publish as a plain semantic string value.
/// Names are data: they are sanitized once here and never interpolated into a
/// shell command, a format string or any evaluated content.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DisplayName {
    name: String,
    command: Option<String>,
}

impl DisplayName {
    /// Creates a display name with no command text.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            command: None,
        }
    }

    /// Attaches sanitized command text to this display name.
    pub fn with_command(mut self, command: impl AsRef<[u8]>) -> Self {
        self.command = Self::sanitize_command(command.as_ref());
        self
    }

    /// Returns the attached sanitized command text, if any.
    pub fn command_text(&self) -> Option<&str> {
        self.command.as_deref()
    }

    /// Sanitizes command text bytes into an inert string, bounded to
    /// [`crate::filter::MAX_COMMAND_TEXT_BYTES`].
    pub fn sanitize_command(raw: &[u8]) -> Option<String> {
        let decoded = String::from_utf8_lossy(raw);
        let mut cmd = String::with_capacity(decoded.len());
        let mut truncated = false;
        let mut bytes_spent = 0;
        for character in decoded.chars() {
            let ch_len = character.len_utf8();
            if bytes_spent + ch_len > crate::filter::MAX_COMMAND_TEXT_BYTES {
                truncated = true;
                break;
            }
            bytes_spent += ch_len;
            cmd.push(match character {
                _ if Self::is_space_separator(character) => ' ',
                _ if Self::is_unsafe(character) => REPLACEMENT,
                _ => character,
            });
        }
        if truncated {
            cmd.push('…');
        }
        let trimmed = cmd.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    /// Accepts arbitrary OS bytes: invalid UTF-8 becomes U+FFFD, control, bidi
    /// and zero-width characters are replaced, surrounding whitespace is trimmed
    /// and the result is bounded. Interior spaces and parentheses are preserved
    /// literally, because they are ordinary text, not syntax.
    pub fn sanitize(raw: &[u8]) -> Self {
        let decoded = String::from_utf8_lossy(raw);
        let mut name = String::with_capacity(decoded.len());
        let mut truncated = false;
        for (index, character) in decoded.chars().enumerate() {
            if index == MAX_DISPLAY_NAME_CHARS {
                truncated = true;
                break;
            }
            name.push(match character {
                // A space separator is legible and cannot fake a glyph, but a
                // non-ASCII one can fake alignment and width, so it is narrowed
                // to a plain space instead of being destroyed.
                _ if Self::is_space_separator(character) => ' ',
                _ if Self::is_unsafe(character) => REPLACEMENT,
                _ => character,
            });
        }
        if truncated {
            name.push('…');
        }
        let trimmed = name.trim();
        let name_str = if trimmed.is_empty() {
            UNNAMED_PROCESS.to_string()
        } else if trimmed.len() == name.len() {
            name
        } else {
            trimmed.to_string()
        };
        Self {
            name: name_str,
            command: None,
        }
    }

    /// True for every character that must never reach a rendered row:
    ///
    /// * Unicode control characters (Cc), through [`char::is_control`].
    /// * The complete `Default_Ignorable_Code_Point` set, transcribed below as
    ///   ranges, including its *reserved* members (U+2065, U+FFF0–U+FFF8 and the
    ///   unassigned parts of the tag plane): a code point the standard says to
    ///   ignore renders as nothing today and must not survive as a name.
    /// * The format characters (Cf) outside that set — the Arabic and Kaithi
    ///   number signs, the interlinear annotation marks, the Egyptian format
    ///   controls — which are not ignorable but still invisible.
    /// * The line and paragraph separators (Zl, Zp).
    /// * Blank glyphs in ordinary categories, which no property describes.
    ///
    /// `char::is_control` covers only Cc, so a `comm` of `a\u{2028}sshd` or
    /// `a\u{3164}sshd` would otherwise reach the table as a line break or an
    /// invisible gap and let one row impersonate another. This predicate is
    /// public so tests assert against the same rule the sanitizer applies.
    ///
    /// Only the last group is open-ended: U+3164 is Lo, U+2800 and U+1D159 are
    /// So, U+13441 is Lo and U+13440 is Mn — ordinary categories whose glyph is
    /// blank, or which silently re-render the glyph beside them. "Renders as
    /// nothing" is a property of the glyph, not of the character class, and
    /// `Default_Ignorable_Code_Point` does not include any of them, so they are
    /// enumerated deliberately and the list grows when a new blank glyph is
    /// assigned. The ignorable set above, by contrast, is complete, and
    /// `every_default_ignorable_code_point_is_unsafe` walks all of it.
    pub fn is_unsafe(character: char) -> bool {
        character.is_control()
            || matches!(character,
                // Cf — format characters.
                '\u{00ad}'
                | '\u{0600}'..='\u{0605}'
                | '\u{061c}'
                | '\u{06dd}'
                | '\u{070f}'
                | '\u{0890}' | '\u{0891}'
                | '\u{08e2}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff0}'..='\u{fffb}'
                | '\u{110bd}' | '\u{110cd}'
                // The Egyptian Hieroglyph Format Controls block entire —
                // U+13430–U+1345F — rather than its assigned prefix. Every code
                // point in it is a control, a blank, a lost sign or a damage
                // modifier: invisible on its own and defined to alter the glyph
                // beside it. Unicode 16 assigned U+13447–U+13455 inside what was
                // reserved, so closing the block also closes the next such
                // assignment before it ships.
                | '\u{13430}'..='\u{1345f}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{1d159}'
                // The whole tag plane, assigned or not: the language tag, the
                // tag characters and the variation selectors supplement all
                // render as nothing, and no code point here belongs in a name.
                | '\u{e0000}'..='\u{e0fff}'
                // Zl and Zp — line and paragraph separators.
                | '\u{2028}' | '\u{2029}'
                // Invisible or blank code points outside Cc and Cf.
                | '\u{034f}'
                | '\u{115f}' | '\u{1160}'
                | '\u{17b4}' | '\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{ffa0}'
                | '\u{fffc}'
                | '\u{1107f}'
                | '\u{16fe4}')
    }

    /// Unicode space separators other than U+0020. They are visible as blank
    /// width, so they are not destroyed, but a non-breaking or ideographic space
    /// can fake the width and wrapping of a name, so the sanitizer narrows every
    /// one of them to a plain space.
    pub fn is_space_separator(character: char) -> bool {
        matches!(
            character,
            '\u{00a0}' | '\u{1680}' | '\u{2000}'
                ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
        )
    }

    pub fn as_str(&self) -> &str {
        &self.name
    }
}

impl From<&str> for DisplayName {
    fn from(value: &str) -> Self {
        Self::sanitize(value.as_bytes())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessRecord {
    pub key: ProcessKey,
    pub display_name: DisplayName,
    /// Resident memory in bytes, or why this scan could not read it
    /// ([`crate::metric::RESIDENT_MEMORY`]).
    ///
    /// The stored value is the exact byte count, never a display string: a row's
    /// text is derived from it once, at projection, and nothing downstream has to
    /// parse a unit back out of a cell. A metric a scan could not read is
    /// [`Observed::Missing`] rather than zero, and a *known* zero — a kernel
    /// thread holds no resident pages — stays a known zero.
    ///
    /// A record whose metric could not be read is still a record: its identity
    /// and name are intact, so it is published with that one field reported
    /// unread. Per-field unavailability is therefore not a [`Completeness`]
    /// degradation, which is about whether the record *list* is authoritative.
    pub resident: Observed<u64>,
    /// CPU usage since this source's previous sample of the same process
    /// instance ([`crate::metric::CPU_USAGE`]); per field like `resident`, and
    /// never a [`Completeness`] degradation.
    pub cpu: CpuUsage,
    /// The UID that owns this process instance (PX-012): on Linux the
    /// effective UID of `/proc/<pid>/status`, read through the same pinned
    /// record directory as `stat`, so a recycled PID never lends its owner to
    /// the instance `stat` identified. The UID is the owner; an account name is
    /// only ever a display of it ([`crate::owner`]). An owner the scan could
    /// not read is [`Observed::Missing`] — never UID 0, never "root" — and is
    /// per field, like `resident`: never a [`Completeness`] degradation.
    pub owner: Observed<u32>,
    /// The record's parent PID and start time, as this scan read them (PX-018):
    /// what the process tree is resolved from. Per field, like `owner`: an
    /// unread parent or start time is [`Observed::Missing`], never PID 0 or
    /// time 0, and never a [`Completeness`] degradation.
    pub lineage: Lineage,
    /// What kind of task this record is (PX-019): a user process with the
    /// thread count the kernel states for it, a kernel thread, or one thread
    /// of a user process. A record in [`ProcessSnapshot::records`] is never a
    /// thread, and a record in [`ProcessSnapshot::threads`] always is. A source
    /// that cannot tell a kernel thread from a user process says so with
    /// [`KIND_NOT_COLLECTED`], never by calling every record a user process.
    pub kind: Observed<TaskKind>,
    /// The scheduling state this scan read for the record (PX-092-G01): on
    /// Linux `/proc/<pid>/stat` field 3, from the same line, read through the
    /// same pinned directory, as the identity, so a recycled PID never lends
    /// its state to the instance `stat` identified. It is what the process
    /// history records as the instance's run state. A field that is not one
    /// printable character is [`Observed::Missing`], never guessed, and a
    /// source that does not read it says so with [`STATE_NOT_COLLECTED`].
    /// Per field, like `owner`: never a [`Completeness`] degradation.
    pub state: Observed<ProcessState>,
}

/// What kind of task one record describes (PX-019).
///
/// On Linux a process is a thread group, every thread of which is a task with
/// its own `/proc/<pid>/task/<tid>` record; a kernel thread is a task the
/// kernel runs for itself (`PF_KTHREAD`), with no user address space, listed
/// in `/proc` like a process of one thread.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TaskKind {
    /// A user process (thread group). `threads` is how many threads the kernel
    /// says it has (`/proc/<pid>/stat` field 20), read with the record's
    /// identity; it counts threads whether or not their records were read.
    Process { threads: Observed<u32> },
    /// A kernel thread.
    KernelThread,
    /// One thread of a user process, whose key names it.
    Thread,
}

/// The kind of a record whose source does not say whether it is a kernel
/// thread or a user process (PX-019).
pub const KIND_NOT_COLLECTED: Observed<TaskKind> = Observed::Missing(MissingReason::Unavailable);

/// The run state of a record whose source does not read one (PX-092-G01):
/// unread, never a state.
pub const STATE_NOT_COLLECTED: Observed<ProcessState> =
    Observed::Missing(MissingReason::Unavailable);

/// A fixture's run state: the `/proc/<pid>/stat` code `code`.
pub(crate) fn fixture_state(code: u8) -> Observed<ProcessState> {
    ProcessState::from_code(code).map_or(STATE_NOT_COLLECTED, Observed::Known)
}

/// Where one process instance says it sits in its host's process tree, as one
/// scan read it (PX-018): its parent's PID and its own start time.
///
/// On Linux both come from the same `/proc/<pid>/stat` line, read through the
/// same pinned directory, as the record's identity: field 4 is the parent PID
/// and field 22 the start time in kernel clock ticks since boot, which is also
/// the record's [`CreationToken::LinuxBootTicks`]. A parent PID is a number,
/// not an identity: [`crate::tree`] attaches a child to a parent only when a
/// record of the same generation holds that PID and started no later than the
/// child, so a PID the kernel has since handed to a newer process is never
/// taken for the parent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Lineage {
    /// The parent PID: `Known(0)` for a task the kernel started itself.
    pub parent: Observed<u32>,
    /// The start time in kernel clock ticks since boot.
    pub started: Observed<u64>,
}

impl Lineage {
    /// The lineage of a record whose source does not collect one: both fields
    /// unread, so the record is a root of the tree for that reason.
    pub const NOT_COLLECTED: Self = Self {
        parent: Observed::Missing(MissingReason::Unavailable),
        started: Observed::Missing(MissingReason::Unavailable),
    };

    /// A lineage whose parent PID and start time were both read.
    pub const fn new(parent: u32, started: u64) -> Self {
        Self {
            parent: Observed::Known(parent),
            started: Observed::Known(started),
        }
    }
}

/// The owner of a record whose source does not collect owners (PX-012).
pub const OWNER_NOT_COLLECTED: Observed<u32> = Observed::Missing(MissingReason::Unavailable);

impl ProcessRecord {
    /// Attaches sanitized command text to this record's display name.
    pub fn with_command(mut self, command: impl AsRef<[u8]>) -> Self {
        self.display_name = self.display_name.with_command(command);
        self
    }

    /// Returns the attached sanitized command text, if any.
    pub fn command_text(&self) -> Option<&str> {
        self.display_name.command_text()
    }
}

/// What part of the scan could not be observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueScope {
    /// The enumeration root itself could not be listed, so the record list is
    /// not a partial answer: there is no answer at all.
    Root,
    /// One entry of an otherwise readable root could not be examined.
    Entry,
    /// The scan reached its own record bound. Nothing was inaccessible: the
    /// remaining entries were never read, so they are never reported as denied
    /// or unreadable.
    Limit,
    HostIdentity,
    BootIdentity,
    PidNamespace,
    /// One individual record, which was skipped without failing the snapshot.
    Process(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumerationIssue {
    pub scope: IssueScope,
    pub reason: MissingReason,
    pub detail: String,
}

/// Bound on retained issue *descriptions*. It bounds the human-readable
/// explanations and nothing else: the skipped-record count and the
/// [`SkippedRecords`] PID set are kept apart from it, so a scan still knows what
/// it skipped after this many explanations have been dropped.
pub const MAX_RECORDED_ISSUES: usize = 32;

/// Records an explanation only while the bound has room. The description is built
/// lazily, so a host whose records are all unreadable cannot make a scan allocate
/// one detail string per process before a later truncation throws them away: the
/// bound holds during collection, not just in the result. What was skipped is
/// counted and named separately in [`SkippedRecords`] and is never bounded by
/// this — a degraded scan still reports how much it could not see, and which
/// identities those were.
pub fn record_issue(
    issues: &mut Vec<EnumerationIssue>,
    describe: impl FnOnce() -> EnumerationIssue,
) {
    if issues.len() < MAX_RECORDED_ISSUES {
        issues.push(describe());
    }
}

/// A bounded ledger of the records one scan listed and did not publish: how
/// many there were, and — for each one whose PID the scan observed — which.
///
/// A scan keeps two of them, and their union is what scopes retention (PX-004):
/// [`SkippedRecords`] for the records it read and could not use, and
/// [`CappedRecords`] for the entries it listed but never read. Neither is
/// derived from the bounded [`EnumerationIssue`] list. A record's PID is known
/// even when [`MAX_RECORDED_ISSUES`] threw its explanation away, so reading the
/// uncertain identities out of the capped explanations would make every scan of
/// a host with more than 32 unreadable records — routine on a shared machine —
/// keep every absent row again, which is exactly the unbounded growth scoped
/// retention exists to end.
///
/// Memory stays bounded by the scan rather than by the host: the set holds at
/// most `limit` PIDs, and a ledger asked to name more than that reports itself
/// unenumerable instead of growing. What the collector passes as `limit`, and
/// why the published collection is bounded by it, is stated at
/// [`crate::procfs::MAX_UNCERTAIN_PIDS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PidLedger {
    limit: usize,
    named: BTreeSet<u32>,
    count: usize,
    enumerable: bool,
}

/// The records one scan read and could not use: denied, unreadable, or carrying
/// no usable identity. Each one exists and was not published.
pub type SkippedRecords = PidLedger;

/// The entries one scan listed but never read, because it had already published
/// as many records as its own bound allows. The listing named them — a `/proc`
/// entry *is* a PID — so a capped record is a known identity whose details went
/// unread, never an unknowable one.
pub type CappedRecords = PidLedger;

impl PidLedger {
    /// An empty ledger that may name up to `limit` PIDs; the collector chooses
    /// `limit` (see [`crate::procfs::MAX_UNCERTAIN_PIDS`]).
    pub fn with_limit(limit: usize) -> Self {
        Self {
            limit,
            named: BTreeSet::new(),
            count: 0,
            enumerable: true,
        }
    }

    /// An empty ledger for a scan that accounted for everything it saw.
    pub fn none() -> Self {
        Self::with_limit(0)
    }

    /// A scan whose record list itself is unknown — the root could not be listed
    /// or anchored — so the records it hides have no observable identity.
    pub fn unenumerable() -> Self {
        let mut skipped = Self::with_limit(0);
        skipped.enumerable = false;
        skipped
    }

    /// One record that exists, was not published, and whose PID this scan knows.
    pub fn record(&mut self, pid: u32) {
        self.count += 1;
        if self.named.len() < self.limit || self.named.contains(&pid) {
            self.named.insert(pid);
        } else {
            // Naming this one would grow the set past this ledger's bound, so
            // the scan reports that it cannot name everything it left out.
            self.enumerable = false;
        }
    }

    /// One record that exists and could not be read, whose PID this scan never
    /// learned: a directory entry it could not even examine.
    pub fn unnamed(&mut self) {
        self.count += 1;
        self.enumerable = false;
    }

    /// Marks the record list itself unknown, whatever has been counted so far.
    pub fn mark_unenumerable(&mut self) {
        self.enumerable = false;
    }

    /// How many records this ledger accounts for. Never bounded: a degraded scan
    /// always reports how much it could not publish.
    pub fn count(&self) -> usize {
        self.count
    }

    /// The PIDs this ledger named, at most `limit` of them.
    pub fn pids(&self) -> &BTreeSet<u32> {
        &self.named
    }

    /// Whether every absence this ledger leaves is attributable: no record was
    /// left out without a PID, nothing overflowed the bound, and the record list
    /// itself was read.
    pub fn is_enumerable(&self) -> bool {
        self.enumerable
    }
}

/// Whether the record list is authoritative. An empty `Complete` snapshot means
/// "no processes are visible"; an `Incomplete` snapshot never means that, however
/// many records it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Completeness {
    Complete,
    Incomplete {
        /// The records that existed but could not be read: counted, and named
        /// wherever the scan observed their PIDs.
        skipped: SkippedRecords,
        /// Bounded explanations, capped at `MAX_RECORDED_ISSUES`. They explain a
        /// degraded scan to a person; they never decide which absences are
        /// uncertain.
        issues: Vec<EnumerationIssue>,
    },
}

impl Completeness {
    /// Complete only when nothing at all was skipped or degraded.
    pub fn from_scan(skipped: SkippedRecords, mut issues: Vec<EnumerationIssue>) -> Self {
        if skipped.count() == 0 && skipped.is_enumerable() && issues.is_empty() {
            return Self::Complete;
        }
        issues.truncate(MAX_RECORDED_ISSUES);
        Self::Incomplete { skipped, issues }
    }

    pub fn is_complete(&self) -> bool {
        matches!(self, Self::Complete)
    }

    pub fn skipped(&self) -> usize {
        match self {
            Self::Complete => 0,
            Self::Incomplete { skipped, .. } => skipped.count(),
        }
    }

    /// The records this scan could not read, or `None` when it read them all.
    pub fn skipped_records(&self) -> Option<&SkippedRecords> {
        match self {
            Self::Complete => None,
            Self::Incomplete { skipped, .. } => Some(skipped),
        }
    }

    pub fn issues(&self) -> &[EnumerationIssue] {
        match self {
            Self::Complete => &[],
            Self::Incomplete { issues, .. } => issues,
        }
    }
}

/// Which absent rows a scan is entitled to delete (PX-004).
///
/// A row the current scan did not confirm is deleted unless *that identity's*
/// absence is genuinely uncertain. A single persistently denied record must not
/// make every unrelated exit unobservable: a scan that named exactly which
/// records it could not read has accounted for every other absence, and a row it
/// did not account for really ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Retention {
    /// This scan enumerated the records it listed and did not publish — those it
    /// could not read, and those it never reached — so only rows whose PID it
    /// named are kept; every other absent row is deleted. An empty set is a scan
    /// that accounted for everything, including a complete one.
    Skipped(BTreeSet<u32>),
    /// The uncertain identities cannot be enumerated — the root could not be
    /// listed or anchored, an entry could not be examined, or a ledger was asked
    /// to name more PIDs than it may hold — so every absent row is kept. This is
    /// about identities that were never observed, never about explanations that
    /// were dropped: an unpublished record's PID is known whether or not its
    /// [`EnumerationIssue`] survived [`MAX_RECORDED_ISSUES`], and reaching the
    /// collector's record bound is not by itself one of these cases, because the
    /// listing names every entry beyond it.
    Unenumerable,
}

impl Retention {
    /// Whether a published row this scan did not confirm must be kept rather than
    /// deleted.
    ///
    /// An unpublished record is matched by the PID the listing names, which is
    /// the only identity component it has. A row whose PID was never
    /// observed can therefore never match, and a row carrying a PID from an
    /// earlier boot or another namespace may match one that names the same
    /// number: matching errs towards keeping a row, never towards deleting one
    /// whose fate is unknown.
    pub fn keeps(&self, key: &ProcessKey) -> bool {
        match self {
            Self::Unenumerable => true,
            Self::Skipped(pids) => match key.pid {
                Observed::Known(pid) => pids.contains(&pid),
                Observed::Missing(_) => false,
            },
        }
    }

    /// True when this scan cannot say which identities are uncertain, so every
    /// absent row is retained.
    pub fn is_global(&self) -> bool {
        matches!(self, Self::Unenumerable)
    }

    /// The PIDs whose absence this scan left uncertain, or `None` when it could
    /// not enumerate them. Bounded by the scan's own ledgers when it is `Some`
    /// (see [`PidLedger`] and [`crate::procfs::MAX_UNCERTAIN_PIDS`]), never by
    /// the host.
    pub fn uncertain_pids(&self) -> Option<&BTreeSet<u32>> {
        match self {
            Self::Skipped(pids) => Some(pids),
            Self::Unenumerable => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessSnapshot {
    pub source: SourceId,
    pub sampled_at: SnapshotTime,
    /// Authoritative display order, supplied by the server-side source.
    pub records: Vec<ProcessRecord>,
    /// Records that no longer existed when the scan reached them. A process that
    /// exits between listing and reading was not *unreadable* — it simply does
    /// not exist at sample time — so it is counted here and never degrades
    /// [`Completeness`]. On a busy host this happens on nearly every scan, and
    /// folding it into `skipped` would leave the shell permanently labeled
    /// "incomplete scan" and make a genuinely denied record indistinguishable
    /// from ordinary churn.
    pub vanished: usize,
    /// Records the scan saw but never read, because it had already published as
    /// many as its own bound allows. They exist and may be perfectly readable,
    /// so counting them as `skipped` would publish a read failure or permission
    /// problem that never happened. The list is still not authoritative, which
    /// [`Completeness`] reports through the recorded [`IssueScope::Limit`].
    ///
    /// Reading a record's detail is what the bound stops; *listing* it is not,
    /// and a listing entry is a PID. So these records are named, one `u32` each,
    /// and their absences stay attributable (see [`Self::retention`]) instead of
    /// making every scan of a host larger than the record bound keep every
    /// absent row forever.
    pub capped: CappedRecords,
    pub completeness: Completeness,
    /// The system-wide figures this scan read beside its records (PX-007), each
    /// read — and missing — on its own. They are published only from a scan
    /// whose process list was read; see [`crate::summary`].
    pub system: SystemSample,
    /// The user threads this scan read, kept apart from `records` so nothing
    /// that counts processes ever counts a thread (PX-019).
    pub threads: ThreadScan,
}

/// The most thread records one scan reads (PX-019): the record bound again,
/// so a host whose processes each have one thread never reaches it. A process
/// whose threads the bound leaves unread is named in
/// [`ThreadRecords::capped`], and its thread rows are kept, not deleted.
pub const MAX_THREAD_RECORDS: usize = 65_536;

/// What one scan says about user threads (PX-019).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadScan {
    /// This source cannot enumerate threads at all: a fixture without thread
    /// records, or a platform with no reliable per-thread records. It is a
    /// capability limitation, published as one, never zero threads.
    NotProvided,
    /// User threads are hidden, so this scan did not read them.
    NotRequested,
    /// The threads this scan read, and which processes it could not read them
    /// for.
    Read(ThreadRecords),
}

impl ThreadScan {
    /// The thread records, if threads were read.
    pub fn records(&self) -> &[ProcessRecord] {
        match self {
            Self::Read(read) => &read.records,
            _ => &[],
        }
    }

    /// What was read, if threads were read.
    pub fn read(&self) -> Option<&ThreadRecords> {
        match self {
            Self::Read(read) => Some(read),
            _ => None,
        }
    }
}

/// The user threads one scan read (PX-019), and the processes whose threads
/// it could not account for. Bounded by [`MAX_THREAD_RECORDS`] records and by
/// the two ledgers' own limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadRecords {
    /// One record per thread, each keyed by its process instance and its own
    /// TID and creation token, grouped by process in the order of
    /// [`ProcessSnapshot::records`] and by ascending TID within one.
    pub records: Vec<ProcessRecord>,
    /// Processes whose thread listing, or one of whose threads, could not be
    /// read: their earlier thread rows are kept, and none of their threads is
    /// claimed to have ended.
    pub unreadable: PidLedger,
    /// Of `unreadable`, how many were refused rather than failed.
    pub denied: usize,
    /// Processes whose threads were never read because the scan had already
    /// read [`MAX_THREAD_RECORDS`] thread records.
    pub capped: PidLedger,
    /// Threads that ended between their listing and their read: ordinary
    /// churn, never a degradation.
    pub vanished: usize,
}

impl ThreadRecords {
    /// Nothing read yet, naming at most `limit` processes in each ledger.
    pub fn with_limit(limit: usize) -> Self {
        Self {
            records: Vec::new(),
            unreadable: PidLedger::with_limit(limit),
            denied: 0,
            capped: PidLedger::with_limit(limit),
            vanished: 0,
        }
    }
}

impl ProcessSnapshot {
    /// Which absences this snapshot leaves uncertain (PX-004).
    ///
    /// A complete scan accounts for every process it can see, so nothing it did
    /// not list is uncertain. An incomplete one is scoped to the records it
    /// actually named, because a scan that could read all but three records has
    /// still proven that the *other* processes are gone: keeping every absent
    /// row while one record stays permanently denied — the steady state on any
    /// shared host — would accumulate a stale row per exit forever, until the
    /// model's own item bound refuses the next refresh.
    ///
    /// Reaching the collector's own record bound is *not* one of those cases.
    /// The bound stops the scan from reading each further record's detail; it
    /// does not stop the root listing that produced the entry, and that listing
    /// is exactly a PID. A capped record is therefore "identity known, detail
    /// unread" — the scoped case — and is named in [`Self::capped`] beside the
    /// records that were read and could not be used. Without that, every scan of
    /// a host with more readable PIDs than the record bound would return global
    /// retention on every tick, and ordinary churn could never delete anything:
    /// the same unbounded growth as a permanently denied record, at a higher
    /// threshold.
    ///
    /// Retention stays whole only where the uncertainty really is whole — where
    /// the identities themselves were never observed:
    ///
    /// * the root could not be listed or anchored, or one of its entries could
    ///   not be examined ([`PidLedger::is_enumerable`] is then false);
    /// * more records were left unpublished than the ledger naming them may hold
    ///   ([`crate::procfs::MAX_UNCERTAIN_PIDS`]), for either ledger.
    ///
    /// The bounded [`EnumerationIssue`] list decides none of this. It explains a
    /// degraded scan to a person, and a host with more than
    /// [`MAX_RECORDED_ISSUES`] unreadable records — routine on a shared machine
    /// — drops explanations while still knowing every PID it skipped.
    ///
    /// A record that merely [vanished](Self::vanished) is not uncertain: it did
    /// not exist at sample time, and its row is deleted like any other exit. An
    /// identity file the scan could not read degrades every record equally and
    /// hides none, so it skips nothing and scopes nothing.
    ///
    /// The thread ledgers (PX-019) take no part in this: a process whose
    /// threads were not read was itself read, so its PID names the instance
    /// this scan saw, and keeping absent rows by that PID would keep a dead
    /// instance beside its successor. Which earlier thread rows such a scan
    /// keeps is [`Self::thread_retention`], matched by process instance.
    pub fn retention(&self) -> Retention {
        if !self.capped.is_enumerable() {
            return Retention::Unenumerable;
        }
        let mut uncertain = self.capped.pids().clone();
        if let Completeness::Incomplete { skipped, .. } = &self.completeness {
            if !skipped.is_enumerable() {
                return Retention::Unenumerable;
            }
            uncertain.extend(skipped.pids().iter().copied());
        }
        Retention::Skipped(uncertain)
    }

    /// Which processes' earlier thread rows this scan keeps (PX-019): those
    /// whose threads it could not read or never reached, because nothing
    /// says those threads ended.
    ///
    /// It names PIDs, so it is only ever applied together with the process
    /// instance: an absent thread row is kept only when its process row is one
    /// this scan confirmed, under the same whole key, and its PID is named
    /// here. A process row is never kept by it, and neither is a thread of an
    /// earlier instance under a reused PID. A ledger that could not name every
    /// such process keeps the absent threads of every process this scan
    /// confirmed, never more.
    pub fn thread_retention(&self) -> ThreadRetention {
        let ThreadScan::Read(threads) = &self.threads else {
            return ThreadRetention::None;
        };
        let mut named = BTreeSet::new();
        for ledger in [&threads.unreadable, &threads.capped] {
            if !ledger.is_enumerable() {
                return ThreadRetention::Every;
            }
            named.extend(ledger.pids().iter().copied());
        }
        ThreadRetention::Named(named)
    }
}

/// Which absent thread rows one scan keeps (PX-019), always together with
/// the process instance the scan confirmed; see
/// [`ProcessSnapshot::thread_retention`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadRetention {
    /// The scan read no threads: it keeps no thread row on their account.
    None,
    /// The threads of the processes with these PIDs were not read or not
    /// reached.
    Named(BTreeSet<u32>),
    /// The scan could not name every process whose threads it missed.
    Every,
}

impl ThreadRetention {
    /// Whether the threads of the confirmed process instance with `pid` are
    /// uncertain this scan.
    pub fn covers(&self, pid: &Observed<u32>) -> bool {
        match (self, pid) {
            (Self::None, _) => false,
            (Self::Every, _) => true,
            (Self::Named(pids), Observed::Known(pid)) => pids.contains(pid),
            (Self::Named(_), Observed::Missing(_)) => false,
        }
    }
}

/// Status label of the deterministic fixture source. Real sources state their own.
pub const FAKE_STATUS_TEXT: &str = "Read-only · Fake process snapshot";

pub trait ProcessSource {
    /// Truthful, source-owned description of this source's provenance, shown as the shell
    /// status. There is no default: a source must state what its data is, so injected
    /// non-fixture data can never be mislabeled as synthetic.
    fn status_text(&self) -> &str;

    fn snapshot(&mut self) -> ProcessSnapshot;

    /// Whose processes "my processes" means for this source's records, and how
    /// their owner UIDs are named (PX-012). A source that does not say states
    /// neither: no current account and no names, which the owner filter
    /// explains rather than guesses at. Only a source that reads this host's
    /// own processes may name this host's daemon account and user database.
    fn accounts(&self) -> crate::owner::Accounts {
        crate::owner::Accounts::not_provided()
    }

    /// The inspector's on-demand reader of one instance's state, parent and
    /// start time (PX-013), or `None` for a source that provides none. It must
    /// read only keys this source minted, and must report an instance whose
    /// PID now names another one as ended.
    fn details(&self) -> Option<std::sync::Arc<dyn crate::inspector::DetailSource>> {
        None
    }

    /// Whether the next snapshots read user threads (PX-019): `true` while
    /// the view shows them. Reading every process's threads costs one more
    /// listing per process and one read per thread, so a source reads them
    /// only when asked. A source that cannot ignores this and states
    /// [`ThreadScan::NotProvided`].
    fn collect_threads(&mut self, _on: bool) {}
}

/// A fixture detail that was read: `state`, `parent`, and a start
/// `after_boot` seconds after a boot at [`FIXTURE_BOOT_TIME`] (PX-013), and
/// its `command` (PX-014).
fn fixture_read(
    state: u8,
    parent: u32,
    after_boot: u64,
    command: crate::command::CommandContext,
) -> crate::inspector::DetailRead {
    use crate::inspector::{DetailRead, ProcessDetails, ProcessState, StartTime};
    DetailRead::Read(ProcessDetails {
        state: ProcessState::from_code(state).map_or(
            Observed::Missing(MissingReason::Unavailable),
            Observed::Known,
        ),
        parent: Observed::Known(parent),
        started: Observed::Known(StartTime::from_ticks(
            after_boot * 100,
            100,
            Observed::Known(FIXTURE_BOOT_TIME),
        )),
        command,
    })
}

/// A secret-bearing argument of the fake fixture's first worker (PX-014). It
/// is shown in that process's command-line view, as any argument is, and must
/// appear in no log, no standard output and no `Debug` rendering.
pub const FIXTURE_SECRET_ARGUMENT: &str = "--password=hunter2-SECRET";

/// The fake fixture's first worker's arguments (PX-014): quotes, a newline, an
/// escape sequence, shell metacharacters, a bidirectional override and a
/// secret, each of which must show as inert text.
pub const FIXTURE_TRICKY_ARGV: [&[u8]; 8] = [
    b"/usr/libexec/srtop-fixture/worker",
    b"--role=worker",
    b"--label=it's \"quoted\"",
    b"line one\nline two",
    b"\x1b[31mred\x1b[0m",
    b"; rm -rf / # $(touch /tmp/px014) `id` | tee",
    "\u{202e}gpj.exe".as_bytes(),
    FIXTURE_SECRET_ARGUMENT.as_bytes(),
];

/// A plain fixture command: `argv`, with its executable and working
/// directory stated as server paths.
fn fixture_command(argv: &[&[u8]], executable: &[u8]) -> crate::command::CommandContext {
    use crate::command::{CommandContext, PathRead};
    CommandContext::fixture(
        argv,
        PathRead::server(executable),
        PathRead::server(b"/srv/fixture"),
    )
}

/// The fixtures' boot time, in seconds since the epoch (PX-013): some hours
/// before their sample time.
pub const FIXTURE_BOOT_TIME: u64 = 1_799_990_000;

#[derive(Debug, Default)]
pub struct FakeProcessSource;

impl FakeProcessSource {
    pub const SOURCE: &'static str = "fake-processes-v1";
    /// The fixture's own account, which "my processes" means (PX-012): the
    /// owner of PID 4101.
    pub const CURRENT_UID: u32 = 1000;
    /// The owner of PID 4102 (PX-012). The third record's owner is denied.
    pub const OTHER_UID: u32 = 1001;
    /// The fixture's account names (PX-012): constants, answered by the
    /// bounded name cache's worker like any other lookup.
    pub const ACCOUNT_NAMES: [(u32, &'static str); 2] =
        [(Self::CURRENT_UID, "alice"), (Self::OTHER_UID, "bob")];

    fn key(token: &str, pid: Observed<u32>) -> ProcessKey {
        ProcessKey {
            source: SourceId(Self::SOURCE.into()),
            host: Observed::Known(HostId("fake-host".into())),
            boot: Observed::Known(BootId("fake-boot-0001".into())),
            pid_namespace: Observed::Known(PidNamespaceId(4_026_531_836)),
            pid,
            creation: CreationToken::Opaque(token.into()),
            thread: None,
        }
    }

    /// The fixture's system-wide figures (PX-007): 250 of 800 ticks busy on
    /// eight logical CPUs, which truncates to 31.2%; 4 GiB of 16 GiB in use; a
    /// host with no swap space at all; up 3 days, 4 h 05 min 6 s; and three load
    /// averages. Constants, like every record here. Its memory by kind
    /// (PX-054) adds up to the same 16 GiB, and it supports one huge-page size
    /// with nothing allocated: no swap and no huge pages, both valid states.
    pub fn system() -> SystemSample {
        SystemSample {
            cpu: SystemCpu::Measured(SystemCpuInterval {
                busy: 250,
                total: 800,
                cpus: Some(8),
            }),
            memory: Ok(MemoryFigures {
                total: 16 << 30,
                available: 12 << 30,
            }),
            swap: Ok(SwapFigures { total: 0, free: 0 }),
            uptime: Ok(3 * 86_400 + 4 * 3_600 + 5 * 60 + 6),
            load: Ok(LoadAverages {
                one: 52,
                five: 58,
                fifteen: 59,
            }),
            memory_detail: Ok(MemoryDetail {
                total: 16 << 30,
                free: 3 << 30,
                available: Some(12 << 30),
                buffers: 1 << 30,
                cached: 9 << 30,
                shared: Some(1 << 30),
                reclaimable_slab: Some(1 << 30),
                swap_cached: Some(0),
            }),
            disks: Err(FigureGap::NotProvided.into()),
            network: Err(FigureGap::NotProvided.into()),
            huge_pages: Ok(HugePages::new(
                vec![HugePagePool {
                    page_bytes: 2 << 20,
                    total: 0,
                    free: 0,
                    reserved: 0,
                    surplus: 0,
                }],
                true,
            )),
        }
    }
}

impl ProcessSource for FakeProcessSource {
    fn status_text(&self) -> &str {
        FAKE_STATUS_TEXT
    }

    fn accounts(&self) -> crate::owner::Accounts {
        crate::owner::Accounts::fixed(Self::CURRENT_UID, &Self::ACCOUNT_NAMES)
    }

    /// The fixture's details (PX-013): PID 4101 sleeps under PID 1, PID 4102
    /// runs under PID 4101, and the helper's details are denied. PID 4101's
    /// arguments are [`FIXTURE_TRICKY_ARGV`] and its paths are stated; PID
    /// 4102, another account's process, shows its arguments and denies its
    /// executable and working directory (PX-014).
    fn details(&self) -> Option<std::sync::Arc<dyn crate::inspector::DetailSource>> {
        use crate::command::{CommandContext, PathRead};
        Some(std::sync::Arc::new(crate::inspector::FixtureDetails::new(
            Self::SOURCE,
            vec![
                (
                    "worker-a",
                    fixture_read(
                        b'S',
                        1,
                        4_000,
                        CommandContext::fixture(
                            &FIXTURE_TRICKY_ARGV,
                            PathRead::server(b"/usr/libexec/srtop-fixture/worker"),
                            PathRead::server(b"/home/alice/work"),
                        ),
                    ),
                ),
                (
                    "worker-b",
                    fixture_read(
                        b'R',
                        4101,
                        9_000,
                        CommandContext::fixture(
                            &[b"worker", b"--role=worker"],
                            PathRead::Missing(MissingReason::Denied),
                            PathRead::Missing(MissingReason::Denied),
                        ),
                    ),
                ),
                (
                    "helper",
                    crate::inspector::DetailRead::Unreadable(MissingReason::Denied),
                ),
            ],
        )))
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        ProcessSnapshot {
            source: SourceId(Self::SOURCE.into()),
            sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
            records: vec![
                // A value whose fraction is truncated rather than rounded, and a
                // multithreaded process using two and a half logical CPUs.
                ProcessRecord {
                    // The fixture's details say it sleeps (PX-013).
                    state: fixture_state(b'S'),
                    kind: KIND_NOT_COLLECTED,
                    lineage: Lineage::new(1, 4_000 * 100),
                    owner: Observed::Known(Self::CURRENT_UID),
                    key: Self::key("worker-a", Observed::Known(4101)),
                    display_name: DisplayName::from("worker").with_command(b"worker --role=worker"),
                    resident: Observed::Known(1_234_567),
                    cpu: CpuUsage::Measured(CpuInterval {
                        ticks: 250,
                        ticks_per_second: 100,
                        elapsed: Duration::from_secs(1),
                    }),
                },
                // Known zeros, which must survive as zeros.
                ProcessRecord {
                    // The fixture's details say it runs (PX-013).
                    state: fixture_state(b'R'),
                    kind: KIND_NOT_COLLECTED,
                    lineage: Lineage::new(4101, 9_000 * 100),
                    owner: Observed::Known(Self::OTHER_UID),
                    key: Self::key("worker-b", Observed::Known(4102)),
                    display_name: DisplayName::from("worker").with_command(b"worker --role=worker"),
                    resident: Observed::Known(0),
                    cpu: CpuUsage::Measured(CpuInterval {
                        ticks: 0,
                        ticks_per_second: 100,
                        elapsed: Duration::from_secs(1),
                    }),
                },
                // Every field unread or not yet measurable, for different
                // reasons: the states are per field, not per record.
                ProcessRecord {
                    state: Observed::Missing(MissingReason::Denied),
                    kind: KIND_NOT_COLLECTED,
                    lineage: Lineage {
                        parent: Observed::Missing(MissingReason::Denied),
                        started: Observed::Missing(MissingReason::Denied),
                    },
                    owner: Observed::Missing(MissingReason::Denied),
                    key: Self::key("helper", Observed::Missing(MissingReason::Unavailable)),
                    display_name: DisplayName::from("helper").with_command(b"helper --daemon"),
                    resident: Observed::Missing(MissingReason::Denied),
                    cpu: CpuUsage::WarmingUp,
                },
            ],
            vanished: 0,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: Self::system(),
        }
    }
}

/// Status label of the repeated-name fixture (PX-011). Like every source, it
/// states what its data is.
pub const REPEATED_NAMES_STATUS_TEXT: &str = "Read-only · Fake repeated-name snapshot";

/// A constant fixture of [`RepeatedNamesSource::RECORDS`] processes, three of
/// them named exactly `worker`, at rows [`RepeatedNamesSource::WORKER_ROWS`]
/// (PX-011). Far enough apart that the later ones start outside an ordinary
/// viewport, so selecting a match must also reveal it. Every value is a
/// constant, so a refresh publishes nothing.
#[derive(Debug, Default)]
pub struct RepeatedNamesSource;

impl RepeatedNamesSource {
    pub const SOURCE: &'static str = "fake-repeated-names-v1";
    /// How many processes the fixture lists.
    pub const RECORDS: usize = 60;
    /// The zero-based rows of the three `worker` processes, in PID order.
    pub const WORKER_ROWS: [usize; 3] = [9, 29, 49];
    /// The first PID; the record at row `r` has PID `FIRST_PID + r`.
    pub const FIRST_PID: u32 = 5001;
}

impl ProcessSource for RepeatedNamesSource {
    fn status_text(&self) -> &str {
        REPEATED_NAMES_STATUS_TEXT
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let records = (0..Self::RECORDS)
            .map(|row| {
                let pid = Self::FIRST_PID + row as u32;
                let (name, command) = if Self::WORKER_ROWS.contains(&row) {
                    ("worker".to_string(), format!("worker --shard={row}"))
                } else {
                    let name = format!("idle-{row:02}");
                    (name.clone(), name)
                };
                ProcessRecord {
                    state: STATE_NOT_COLLECTED,
                    kind: KIND_NOT_COLLECTED,
                    lineage: Lineage::NOT_COLLECTED,
                    owner: OWNER_NOT_COLLECTED,
                    key: ProcessKey {
                        source: SourceId(Self::SOURCE.into()),
                        ..FakeProcessSource::key(&format!("repeated-{row}"), Observed::Known(pid))
                    },
                    display_name: DisplayName::from(name.as_str()).with_command(command.as_bytes()),
                    resident: Observed::Known(4096),
                    cpu: CpuUsage::Measured(CpuInterval {
                        ticks: 1,
                        ticks_per_second: 100,
                        elapsed: Duration::from_secs(1),
                    }),
                }
            })
            .collect();
        ProcessSnapshot {
            source: SourceId(Self::SOURCE.into()),
            sampled_at: SnapshotTime(SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)),
            records,
            vanished: 0,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: FakeProcessSource::system(),
        }
    }
}

/// Status label of the follow fixture (PX-017). Like every source, it states
/// what its data is: a script, never a host.
pub const FOLLOW_STATUS_TEXT: &str = "Read-only · Fake follow sequence";

/// PX-017's fixture: [`FollowSource::RECORDS`] processes, PID
/// `FIRST_PID + row`, named `task-NN`, except one named `tracked` with PID
/// [`FollowSource::TRACKED_PID`]. Every other process's CPU share is a fixed,
/// distinct value, so under the CPU sort (busiest first) they keep their order
/// and only `tracked` moves: each snapshot is the next step of
/// [`FollowSource::RANKS`], which places `tracked` at that CPU rank. At step
/// [`FollowSource::REUSED_STEP`] that process has ended and a new process
/// reuses its PID and name, under a new creation token. Steps past the end
/// repeat the last one. Each step's sample time is one second after the
/// last, so a step that moves no row still publishes its freshness line.
///
/// This is a fixture, not an observation: it reads no process, no clock and no
/// file, and it names itself as synthetic in every published status.
#[derive(Debug, Default)]
pub struct FollowSource {
    step: usize,
}

impl FollowSource {
    pub const SOURCE: &'static str = "fake-follow-v1";
    pub const RECORDS: usize = 60;
    pub const FIRST_PID: u32 = 6001;
    /// The followed process's PID, at row 9 in PID order.
    pub const TRACKED_PID: u32 = 6010;
    /// The CPU rank (0 is the busiest) of the process holding
    /// [`Self::TRACKED_PID`] at each step.
    pub const RANKS: [usize; 7] = [0, 55, 55, 40, 50, 2, 2];
    /// The first step at which the PID belongs to a new process.
    pub const REUSED_STEP: usize = 5;

    /// The step this source will publish next.
    pub fn step(&self) -> usize {
        self.step
    }

    /// The CPU ticks per second of the untracked process at `row`: distinct,
    /// four apart, busiest first in row order.
    fn ticks(row: usize) -> u64 {
        300 - 4 * row as u64
    }

    /// The records of one step.
    pub fn records(step: usize) -> Vec<ProcessRecord> {
        let step = step.min(Self::RANKS.len() - 1);
        let tracked_row = (Self::TRACKED_PID - Self::FIRST_PID) as usize;
        let others: Vec<u64> = (0..Self::RECORDS)
            .filter(|row| *row != tracked_row)
            .map(Self::ticks)
            .collect();
        // Strictly between the neighbours at this rank, so the rank is exact.
        let rank = Self::RANKS[step];
        let tracked_ticks = match rank {
            0 => others[0] + 2,
            _ => others[rank - 1] - 2,
        };
        let one_second = |ticks| {
            CpuUsage::Measured(CpuInterval {
                ticks,
                ticks_per_second: 100,
                elapsed: Duration::from_secs(1),
            })
        };
        (0..Self::RECORDS)
            .map(|row| {
                let pid = Self::FIRST_PID + row as u32;
                let (name, token, ticks) = if row == tracked_row {
                    let token = if step >= Self::REUSED_STEP {
                        "tracked-reused"
                    } else {
                        "tracked"
                    };
                    ("tracked".to_string(), token.to_string(), tracked_ticks)
                } else {
                    (
                        format!("task-{row:02}"),
                        format!("task-{row}"),
                        Self::ticks(row),
                    )
                };
                ProcessRecord {
                    state: STATE_NOT_COLLECTED,
                    kind: KIND_NOT_COLLECTED,
                    lineage: Lineage::NOT_COLLECTED,
                    owner: OWNER_NOT_COLLECTED,
                    key: ProcessKey {
                        source: SourceId(Self::SOURCE.into()),
                        ..FakeProcessSource::key(&token, Observed::Known(pid))
                    },
                    display_name: DisplayName::from(name.as_str()),
                    resident: Observed::Known(4096),
                    cpu: one_second(ticks),
                }
            })
            .collect()
    }
}

impl ProcessSource for FollowSource {
    fn status_text(&self) -> &str {
        FOLLOW_STATUS_TEXT
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let step = self.step;
        self.step += 1;
        ProcessSnapshot {
            source: SourceId(Self::SOURCE.into()),
            sampled_at: SnapshotTime(
                SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + step as u64),
            ),
            records: Self::records(step),
            vanished: 0,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: FakeProcessSource::system(),
        }
    }
}

/// Status label of the process-tree fixture (PX-018). Like every source, it
/// states what its data is: a script, never a host.
pub const TREE_STATUS_TEXT: &str = "Read-only · Fake process tree";

/// PX-018's fixture: a small process forest with every way a parent can fail
/// to be one, as two steps.
///
/// | PID | name | parent | start tick | CPU ticks |
/// | --- | ---- | ------ | ---------- | --------- |
/// | 1 | `init` | 0 (the kernel) | 1 | 10 |
/// | 100 | `session` | 1 | 100 | 20 |
/// | 200 | `shell` | 100 | 200 | 30 |
/// | 300 | `make` | 200 | 300 | 40 |
/// | 301 | `editor` | 200 | 310 | 90 |
/// | 310 | `cc` | 300 | 400 | 70 |
/// | 311 | `ld` | 300 | 410 | 50 |
/// | 500 | `orphan-worker` | 9999, which no record holds | 500 | 60 |
/// | 600 | `reused-child` | 700, which started after it | 600 | 15 |
/// | 700 | `newer` | 1 | 650 | 25 |
/// | 800 | `loop-a` | 801 | 800 | 5 |
/// | 801 | `loop-b` | 800 | 800 | 6 |
///
/// From step [`TreeSource::REPARENTED_STEP`] on, `make` has ended and its two
/// children name PID 1 as their parent, as the kernel reparents an orphan to
/// init. Steps past the end repeat the last one, and each step's sample time
/// is one second after the last. Every CPU share is distinct, so a CPU sort
/// orders every set of siblings exactly.
///
/// This is a fixture, not an observation: it reads no process, no clock and no
/// file, and it names itself as synthetic in every published status.
#[derive(Debug, Default)]
pub struct TreeSource {
    step: usize,
}

impl TreeSource {
    pub const SOURCE: &'static str = "fake-tree-v1";
    /// The first step at which `make` has ended and `cc` and `ld` are init's.
    pub const REPARENTED_STEP: usize = 1;
    /// Every record: PID, name, parent PID, start tick, CPU ticks.
    pub const RECORDS: [(u32, &'static str, u32, u64, u64); 12] = [
        (1, "init", 0, 1, 10),
        (100, "session", 1, 100, 20),
        (200, "shell", 100, 200, 30),
        (300, "make", 200, 300, 40),
        (301, "editor", 200, 310, 90),
        (310, "cc", 300, 400, 70),
        (311, "ld", 300, 410, 50),
        (500, "orphan-worker", 9999, 500, 60),
        (600, "reused-child", 700, 600, 15),
        (700, "newer", 1, 650, 25),
        (800, "loop-a", 801, 800, 5),
        (801, "loop-b", 800, 800, 6),
    ];

    /// The step this source will publish next.
    pub fn step(&self) -> usize {
        self.step
    }

    /// The records of one step.
    pub fn records(step: usize) -> Vec<ProcessRecord> {
        let reparented = step >= Self::REPARENTED_STEP;
        Self::RECORDS
            .iter()
            .filter(|(pid, ..)| !(reparented && *pid == 300))
            .map(|&(pid, name, parent, started, ticks)| {
                let parent = if reparented && parent == 300 {
                    1
                } else {
                    parent
                };
                ProcessRecord {
                    state: STATE_NOT_COLLECTED,
                    kind: KIND_NOT_COLLECTED,
                    lineage: Lineage::new(parent, started),
                    owner: OWNER_NOT_COLLECTED,
                    key: ProcessKey {
                        source: SourceId(Self::SOURCE.into()),
                        ..FakeProcessSource::key(&format!("tree-{name}"), Observed::Known(pid))
                    },
                    display_name: DisplayName::from(name),
                    resident: Observed::Known(4096 * u64::from(pid)),
                    cpu: CpuUsage::Measured(CpuInterval {
                        ticks,
                        ticks_per_second: 100,
                        elapsed: Duration::from_secs(1),
                    }),
                }
            })
            .collect()
    }
}

impl ProcessSource for TreeSource {
    fn status_text(&self) -> &str {
        TREE_STATUS_TEXT
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let step = self.step;
        self.step += 1;
        ProcessSnapshot {
            source: SourceId(Self::SOURCE.into()),
            sampled_at: SnapshotTime(
                SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + step as u64),
            ),
            records: Self::records(step),
            vanished: 0,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: FakeProcessSource::system(),
        }
    }
}

/// Status label of the thread fixture (PX-019). Like every source, it states
/// what its data is: a script, never a host.
pub const THREADS_STATUS_TEXT: &str = "Read-only · Fake processes and threads";

/// PX-019's fixture: user processes with threads, two kernel threads, and a
/// process whose threads cannot be read, as two steps.
///
/// | PID | name | kind | threads (kernel's count) | CPU ticks |
/// | --- | ---- | ---- | ------------------------ | --------- |
/// | 1 | `init` | user process | 1 | 5 |
/// | 2 | `kthreadd` | kernel thread | | 0 |
/// | 3 | `kworker/0:1` | kernel thread | | 1 |
/// | 200 | `server` | user process | 3 | the sum of its threads' |
/// | 300 | `locked` | user process | 2, whose records are denied | 20 |
///
/// `server`'s threads at step 0 are TID 200 `server` (the main thread, 10
/// ticks), 201 `worker-1` (60) and 202 `worker-2` (30): the process's 100
/// ticks are exactly theirs. From step [`ThreadsSource::CHURN_STEP`] on,
/// `worker-1` has ended and `worker-3` (TID 203, 50) has started, and TID 202
/// belongs to a new thread, `worker-2b` (20), under a new creation token: the
/// process then has 80 ticks. Steps past the end repeat the last one, and
/// each step's sample time is one second after the last.
///
/// Threads are listed only while asked for ([`ProcessSource::collect_threads`]).
///
/// This is a fixture, not an observation: it reads no process, no clock and no
/// file, and it names itself as synthetic in every published status.
#[derive(Debug, Default)]
pub struct ThreadsSource {
    step: usize,
    threads: bool,
}

impl ThreadsSource {
    pub const SOURCE: &'static str = "fake-threads-v1";
    /// The first step at which `worker-1` has ended and TID 202 is reused:
    /// the second sample after the first, so the first sample a view takes
    /// once user threads are shown still has the step-0 threads.
    pub const CHURN_STEP: usize = 2;
    /// The account that owns `server` and `locked`.
    pub const OWNER_UID: u32 = 1000;
    /// Every process: PID, name, parent PID, kind, CPU ticks at step 0.
    const PROCESSES: [(u32, &'static str, u32, Kind, u64); 5] = [
        (1, "init", 0, Kind::User(1), 5),
        (2, "kthreadd", 0, Kind::Kernel, 0),
        (3, "kworker/0:1", 2, Kind::Kernel, 1),
        (200, "server", 1, Kind::User(3), 100),
        (300, "locked", 1, Kind::User(2), 20),
    ];

    /// The step this source will publish next.
    pub fn step(&self) -> usize {
        self.step
    }

    /// `server`'s threads at `step`: TID, name, start tick, CPU ticks.
    pub fn server_threads(step: usize) -> [(u32, &'static str, u64, u64); 3] {
        if step >= Self::CHURN_STEP {
            [
                (200, "server", 200, 10),
                (202, "worker-2b", 270, 20),
                (203, "worker-3", 260, 50),
            ]
        } else {
            [
                (200, "server", 200, 10),
                (201, "worker-1", 210, 60),
                (202, "worker-2", 220, 30),
            ]
        }
    }

    fn process_key(pid: u32, name: &str) -> ProcessKey {
        ProcessKey {
            source: SourceId(Self::SOURCE.into()),
            ..FakeProcessSource::key(&format!("threads-{name}"), Observed::Known(pid))
        }
    }

    fn one_second(ticks: u64) -> CpuUsage {
        CpuUsage::Measured(CpuInterval {
            ticks,
            ticks_per_second: 100,
            elapsed: Duration::from_secs(1),
        })
    }

    /// The process records of one step.
    pub fn records(step: usize) -> Vec<ProcessRecord> {
        Self::PROCESSES
            .iter()
            .map(|&(pid, name, parent, kind, ticks)| {
                let ticks = if pid == 200 {
                    Self::server_threads(step)
                        .iter()
                        .map(|thread| thread.3)
                        .sum()
                } else {
                    ticks
                };
                let (kind, owner) = match kind {
                    Kind::User(threads) => (
                        TaskKind::Process {
                            threads: Observed::Known(threads),
                        },
                        if pid == 1 { 0 } else { Self::OWNER_UID },
                    ),
                    Kind::Kernel => (TaskKind::KernelThread, 0),
                };
                ProcessRecord {
                    state: STATE_NOT_COLLECTED,
                    key: Self::process_key(pid, name),
                    display_name: DisplayName::from(name),
                    resident: if matches!(kind, TaskKind::KernelThread) {
                        Observed::Known(0)
                    } else {
                        Observed::Known(4096 * u64::from(pid))
                    },
                    cpu: Self::one_second(ticks),
                    owner: Observed::Known(owner),
                    lineage: Lineage::new(parent, u64::from(pid)),
                    kind: Observed::Known(kind),
                }
            })
            .collect()
    }

    /// The thread records of one step: `server`'s, and none of `locked`'s,
    /// which are denied.
    pub fn threads(step: usize) -> ThreadRecords {
        let process = Self::process_key(200, "server");
        let mut read = ThreadRecords::with_limit(MAX_THREAD_RECORDS);
        read.records = Self::server_threads(step)
            .iter()
            .map(|&(tid, name, started, ticks)| ProcessRecord {
                state: STATE_NOT_COLLECTED,
                key: ProcessKey {
                    thread: Some(ThreadIdentity {
                        tid,
                        creation: CreationToken::Opaque(format!("thread-{tid}-{started}")),
                    }),
                    ..process.clone()
                },
                display_name: DisplayName::from(name),
                resident: Observed::Missing(MissingReason::Unavailable),
                cpu: Self::one_second(ticks),
                owner: Observed::Known(Self::OWNER_UID),
                lineage: Lineage::new(200, started),
                kind: Observed::Known(TaskKind::Thread),
            })
            .collect();
        read.unreadable.record(300);
        read.denied = 1;
        read
    }
}

/// A [`ThreadsSource`] process's kind: a user process with this many threads,
/// or a kernel thread.
#[derive(Debug, Clone, Copy)]
enum Kind {
    User(u32),
    Kernel,
}

impl ProcessSource for ThreadsSource {
    fn status_text(&self) -> &str {
        THREADS_STATUS_TEXT
    }

    fn accounts(&self) -> crate::owner::Accounts {
        crate::owner::Accounts::fixed(Self::OWNER_UID, &[(0, "root"), (Self::OWNER_UID, "alice")])
    }

    /// The fixture's details (PX-013): `server` and each of its threads.
    /// A thread's details are its own state and start; its command is its
    /// process's.
    fn details(&self) -> Option<std::sync::Arc<dyn crate::inspector::DetailSource>> {
        let command = || fixture_command(&[b"server", b"--threads=3"], b"/usr/bin/server");
        Some(std::sync::Arc::new(crate::inspector::FixtureDetails::new(
            Self::SOURCE,
            vec![
                ("threads-server", fixture_read(b'S', 1, 2, command())),
                ("thread-200-200", fixture_read(b'S', 1, 2, command())),
                ("thread-201-210", fixture_read(b'R', 1, 2, command())),
                ("thread-202-220", fixture_read(b'S', 1, 2, command())),
                ("thread-202-270", fixture_read(b'R', 1, 3, command())),
                ("thread-203-260", fixture_read(b'R', 1, 3, command())),
            ],
        )))
    }

    fn collect_threads(&mut self, on: bool) {
        self.threads = on;
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let step = self.step;
        self.step += 1;
        ProcessSnapshot {
            source: SourceId(Self::SOURCE.into()),
            sampled_at: SnapshotTime(
                SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + step as u64),
            ),
            records: Self::records(step),
            vanished: 0,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: FakeProcessSource::system(),
            threads: if self.threads {
                ThreadScan::Read(Self::threads(step))
            } else {
                ThreadScan::NotRequested
            },
        }
    }
}

/// Status label of the scripted fixture sequence. Like every source, it states
/// what its data is: a script, never a host.
pub const SEQUENCE_STATUS_TEXT: &str = "Read-only · Fake process sequence";

/// A deterministic, cyclic script of fake snapshots covering every refresh case
/// the collection has to survive (PX-004):
///
/// | step | snapshot |
/// | ---- | -------- |
/// | 0 | three processes: 4101 `worker`, 4102 `worker`, 4103 `helper` |
/// | 1 | the same three processes, sampled one second later |
/// | 2 | 4102 ended, 4103 renamed to `helper-tool`, 4104 `builder` appeared |
/// | 3 | a failed scan: the process list could not be read at all |
/// | 4 | the step 2 processes again |
///
/// The script then repeats from step 0, so a client that attaches at any moment
/// observes every case within one cycle. Step 1 differs from step 0 only in its
/// sample time: no row and no status may move for it, and since PX-007 its one
/// published change is the data-freshness line, which shows that time. Step 3
/// must retain the step 2 rows rather than empty the table, and keep the step 2
/// sample time and figures on screen as the last successful sample; and step 4
/// must converge back onto them without moving a row.
///
/// Every step carries the same system-wide figures ([`Self::system`]), fixed
/// like each process's metrics, so that only the sample time distinguishes the
/// two identical steps.
///
/// This is a fixture, not an observation: it reads no process, no clock and no
/// file, and it names itself as synthetic in every published status.
#[derive(Debug, Default)]
pub struct ScriptedFakeSource {
    step: usize,
}

impl ScriptedFakeSource {
    pub const SOURCE: &'static str = "fake-process-sequence-v1";
    pub const STATUS_TEXT: &'static str = SEQUENCE_STATUS_TEXT;
    /// Length of one cycle of the script.
    pub const STEPS: usize = 5;
    /// Sample time of step 0 of the first cycle; each step is one second later.
    pub const EPOCH_SECONDS: u64 = 1_800_000_000;

    /// The step this source will publish next.
    pub fn step(&self) -> usize {
        self.step
    }

    /// The script's system-wide figures (PX-007), the same on every step: 120
    /// of 400 ticks busy on four logical CPUs (30.0%), 2 GiB of 8 GiB memory in
    /// use (25.0%), 256 MiB of 2 GiB swap in use (12.5%), up 1 day, 2 h 30 min,
    /// and three load averages. Swap is configured here, where
    /// [`FakeProcessSource::system`] has none, so the two fixtures cover both.
    /// Its memory by kind (PX-054) adds up to the same 8 GiB, and two
    /// huge-page sizes hold pages, where the other fixture holds none.
    pub fn system() -> SystemSample {
        SystemSample {
            cpu: SystemCpu::Measured(SystemCpuInterval {
                busy: 120,
                total: 400,
                cpus: Some(4),
            }),
            memory: Ok(MemoryFigures {
                total: 8 << 30,
                available: 6 << 30,
            }),
            swap: Ok(SwapFigures {
                total: 2 << 30,
                free: 1_792 << 20,
            }),
            uptime: Ok(86_400 + 2 * 3_600 + 30 * 60),
            load: Ok(LoadAverages {
                one: 125,
                five: 100,
                fifteen: 75,
            }),
            memory_detail: Ok(MemoryDetail {
                total: 8 << 30,
                free: 2 << 30,
                available: Some(6 << 30),
                buffers: 512 << 20,
                cached: 4 << 30,
                shared: Some(512 << 20),
                reclaimable_slab: Some(512 << 20),
                swap_cached: Some(16 << 20),
            }),
            disks: Err(FigureGap::NotProvided.into()),
            network: Err(FigureGap::NotProvided.into()),
            huge_pages: Ok(HugePages::new(
                vec![
                    HugePagePool {
                        page_bytes: 2 << 20,
                        total: 64,
                        free: 60,
                        reserved: 2,
                        surplus: 0,
                    },
                    HugePagePool {
                        page_bytes: 32 << 20,
                        total: 4,
                        free: 1,
                        reserved: 0,
                        surplus: 1,
                    },
                ],
                true,
            )),
        }
    }

    fn key(token: &str, pid: u32) -> ProcessKey {
        ProcessKey {
            source: SourceId(Self::SOURCE.into()),
            host: Observed::Known(HostId("fake-host".into())),
            boot: Observed::Known(BootId("fake-boot-0001".into())),
            pid_namespace: Observed::Known(PidNamespaceId(4_026_531_836)),
            pid: Observed::Known(pid),
            creation: CreationToken::Opaque(token.into()),
            thread: None,
        }
    }

    /// One scripted record. Its resident value is fixed per process, because a
    /// metric that moved on every step would make the two identical steps
    /// different and hide the "an unchanged snapshot publishes nothing" case the
    /// script exists to cover.
    ///
    /// The CPU value is fixed per process for the same reason: a scripted step
    /// is a fixture, not a sample, and it states each CPU state once.
    fn record(
        token: &str,
        pid: u32,
        name: &str,
        resident: Observed<u64>,
        cpu: CpuUsage,
    ) -> ProcessRecord {
        ProcessRecord {
            // One fixed state per process, like its CPU value.
            state: fixture_state(b'S'),
            kind: KIND_NOT_COLLECTED,
            lineage: Lineage::NOT_COLLECTED,
            owner: OWNER_NOT_COLLECTED,
            key: Self::key(token, pid),
            display_name: name.into(),
            resident,
            cpu,
        }
    }

    /// The records and completeness of one step, independent of the sample time.
    pub fn script(step: usize) -> (Vec<ProcessRecord>, Completeness) {
        let one_second = |ticks| {
            CpuUsage::Measured(CpuInterval {
                ticks,
                ticks_per_second: 100,
                elapsed: Duration::from_secs(1),
            })
        };
        let worker_a = || {
            Self::record(
                "worker-a",
                4101,
                "worker",
                Observed::Known(2_097_152),
                one_second(50),
            )
        };
        let helper = |name: &str| {
            Self::record(
                "helper",
                4103,
                name,
                Observed::Missing(MissingReason::Unavailable),
                CpuUsage::Missing(MissingReason::Unavailable),
            )
        };
        let settled = || {
            vec![
                worker_a(),
                helper("helper-tool"),
                Self::record(
                    "builder",
                    4104,
                    "builder",
                    Observed::Known(5_368_709_120),
                    CpuUsage::WarmingUp,
                ),
            ]
        };
        match step % Self::STEPS {
            0 | 1 => (
                vec![
                    worker_a(),
                    Self::record(
                        "worker-b",
                        4102,
                        "worker",
                        Observed::Known(1023),
                        one_second(0),
                    ),
                    helper("helper"),
                ],
                Completeness::Complete,
            ),
            2 | 4 => (settled(), Completeness::Complete),
            // The process list itself could not be read: this is not a
            // collection that emptied, and nothing here may be deleted.
            _ => (
                Vec::new(),
                Completeness::from_scan(
                    SkippedRecords::unenumerable(),
                    vec![EnumerationIssue {
                        scope: IssueScope::Root,
                        reason: MissingReason::Denied,
                        detail: "scripted failed scan".into(),
                    }],
                ),
            ),
        }
    }
}

impl ProcessSource for ScriptedFakeSource {
    fn status_text(&self) -> &str {
        Self::STATUS_TEXT
    }

    /// The script's details (PX-013), constant per process like its metrics.
    fn details(&self) -> Option<std::sync::Arc<dyn crate::inspector::DetailSource>> {
        Some(std::sync::Arc::new(crate::inspector::FixtureDetails::new(
            Self::SOURCE,
            vec![
                (
                    "worker-a",
                    fixture_read(
                        b'S',
                        1,
                        4_000,
                        fixture_command(&[b"worker", b"--role=worker"], b"/usr/bin/worker"),
                    ),
                ),
                (
                    "worker-b",
                    fixture_read(
                        b'S',
                        4101,
                        9_000,
                        fixture_command(&[b"worker", b"--role=worker"], b"/usr/bin/worker"),
                    ),
                ),
                (
                    "helper",
                    fixture_read(
                        b'S',
                        1,
                        2_000,
                        fixture_command(&[b"helper", b"--daemon"], b"/usr/bin/helper"),
                    ),
                ),
                (
                    "builder",
                    fixture_read(
                        b'R',
                        4101,
                        9_500,
                        fixture_command(&[b"builder"], b"/usr/bin/builder"),
                    ),
                ),
            ],
        )))
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let step = self.step;
        self.step += 1;
        let (records, completeness) = Self::script(step);
        ProcessSnapshot {
            source: SourceId(Self::SOURCE.into()),
            sampled_at: SnapshotTime(
                // The sample time advances on every step, including the two
                // steps whose records are identical. No row and no status may
                // move for it; the freshness line, which shows it, does
                // (PX-007). It is still a constant of the script, never a
                // reading of this machine's clock.
                SystemTime::UNIX_EPOCH + Duration::from_secs(Self::EPOCH_SECONDS + step as u64),
            ),
            records,
            vanished: 0,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness,
            system: Self::system(),
        }
    }
}

/// Status label of the synthetic scale source.
pub const SCALE_STATUS_TEXT: &str = "Read-only · Synthetic scale source";
pub const SCALE_SOURCE: &str = "synthetic-scale-v1";

/// Deterministic 64-bit XorShift* pseudo-random number generator.
/// No external crates or OS entropy sources.
#[derive(Debug, Clone)]
pub struct DeterministicPrng {
    state: u64,
}

impl DeterministicPrng {
    pub const DEFAULT_SEED: u64 = 0x5CA1_AB1E_DEAD_BEEF;

    pub fn new(seed: u64) -> Self {
        let state = if seed == 0 { Self::DEFAULT_SEED } else { seed };
        Self { state }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        self.state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn next_u32(&mut self) -> u32 {
        (self.next_u64() >> 32) as u32
    }

    pub fn gen_range(&mut self, min: u64, max: u64) -> u64 {
        if min >= max {
            return min;
        }
        min + (self.next_u64() % (max - min))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CpuTier {
    Idle,   // 88%
    Light,  // 9%
    Active, // 2.8%
    Heavy,  // 0.2%
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AvailabilityTier {
    Normal,
    Denied,
    Unavailable,
    WarmingUp,
}

#[derive(Debug, Clone)]
struct SyntheticProcessInstance {
    pid: u32,
    start_tick: u64,
    name: String,
    cmdline: String,
    is_kernel_thread: bool,
    cpu_tier: CpuTier,
    resident_bytes: u64,
    availability: AvailabilityTier,
    ticks: u64,
    first_sample: bool,
}

impl SyntheticProcessInstance {
    fn to_record(&self) -> ProcessRecord {
        let key = ProcessKey {
            source: SourceId(SCALE_SOURCE.into()),
            host: Observed::Known(HostId("scale-host".into())),
            boot: Observed::Known(BootId("scale-boot-0001".into())),
            pid_namespace: Observed::Known(PidNamespaceId(4_026_531_836)),
            pid: Observed::Known(self.pid),
            creation: CreationToken::Opaque(format!("scale-{}-{}", self.pid, self.start_tick)),
            thread: None,
        };
        let display_name =
            DisplayName::from(self.name.as_str()).with_command(self.cmdline.as_bytes());
        let resident = match self.availability {
            AvailabilityTier::Denied => Observed::Missing(MissingReason::Denied),
            AvailabilityTier::Unavailable => Observed::Missing(MissingReason::Unavailable),
            _ => {
                if self.is_kernel_thread {
                    Observed::Known(0)
                } else {
                    Observed::Known(self.resident_bytes)
                }
            }
        };
        let cpu = match self.availability {
            AvailabilityTier::WarmingUp => CpuUsage::WarmingUp,
            AvailabilityTier::Unavailable => CpuUsage::Missing(MissingReason::Unavailable),
            _ => {
                if self.first_sample {
                    CpuUsage::WarmingUp
                } else {
                    CpuUsage::Measured(CpuInterval {
                        ticks: self.ticks,
                        ticks_per_second: 100,
                        elapsed: Duration::from_secs(1),
                    })
                }
            }
        };
        ProcessRecord {
            state: STATE_NOT_COLLECTED,
            // The kernel threads among the daemons say so (PX-019); the
            // fixture states no thread count.
            kind: Observed::Known(if self.is_kernel_thread {
                TaskKind::KernelThread
            } else {
                TaskKind::Process {
                    threads: Observed::Missing(MissingReason::Unavailable),
                }
            }),
            // A deterministic forest (PX-018) drawn from no random number, so
            // every other value of the fixture is unchanged: PID 1 is the root,
            // and PID `p` names `(p - 2) / 4 + 1` as its parent. A recycled
            // PID's new instance starts later than the children of the PID's
            // old one, so those children are shown as roots, never under it.
            lineage: Lineage::new(
                if self.pid <= 1 {
                    0
                } else {
                    (self.pid - 2) / 4 + 1
                },
                self.start_tick,
            ),
            owner: OWNER_NOT_COLLECTED,
            key,
            display_name,
            resident,
            cpu,
        }
    }
}

const DAEMON_TEMPLATES: &[(&str, &str, bool)] = &[
    ("systemd", "/sbin/init splash", false),
    ("kthreadd", "[kthreadd]", true),
    ("kworker/0:0-events", "[kworker/0:0-events]", true),
    ("sshd", "/usr/sbin/sshd -D", false),
    ("systemd-journald", "/lib/systemd/systemd-journald", false),
    ("systemd-udevd", "/lib/systemd/systemd-udevd", false),
    ("cron", "/usr/sbin/cron -f", false),
    (
        "dbus-daemon",
        "/usr/bin/dbus-daemon --system --address=systemd: --nofork",
        false,
    ),
    ("rsyslogd", "/usr/sbin/rsyslogd -n -iNONE", false),
    ("launchd", "/sbin/launchd", false),
];

const SERVICE_TEMPLATES: &[(&str, &str)] = &[
    (
        "postgres",
        "/usr/lib/postgresql/16/bin/postgres -D /var/lib/postgresql/16/main -c config_file=/etc/postgresql/16/main/postgresql.conf",
    ),
    ("postgres: worker", "postgres: 16/main: background writer"),
    ("postgres: worker", "postgres: 16/main: autovacuum worker"),
    ("postgres: worker", "postgres: 16/main: walwriter"),
    (
        "nginx",
        "nginx: master process /usr/sbin/nginx -g daemon on; master_process on;",
    ),
    ("nginx: worker", "nginx: worker process"),
    ("redis-server", "/usr/bin/redis-server 127.0.0.1:6379"),
    (
        "dockerd",
        "/usr/bin/dockerd -H fd:// --containerd=/run/containerd/containerd.sock",
    ),
    ("containerd", "/usr/bin/containerd"),
    (
        "mysqld",
        "/usr/sbin/mysqld --daemon --pid-file=/var/run/mysqld/mysqld.pid",
    ),
];

const USER_APP_TEMPLATES: &[(&str, &str)] = &[
    (
        "cargo",
        "cargo test --locked --manifest-path apps/srtop/Cargo.toml",
    ),
    (
        "rustc",
        "rustc --crate-name srui_process_explorer --edition=2021 src/lib.rs",
    ),
    (
        "node",
        "node /app/server.js --cluster --port 8080 --workers 4",
    ),
    (
        "python3",
        "python3 -m uvicorn api.main:app --host 0.0.0.0 --port 8000",
    ),
    ("bash", "/bin/bash --login"),
    ("zsh", "-zsh"),
    ("git", "git status --short --branch"),
    ("vim", "vim apps/srtop/src/source.rs"),
    ("htop", "htop --delay 10"),
    ("tmux", "tmux new-session -s main"),
];

const EPHEMERAL_TEMPLATES: &[(&str, &str)] = &[
    (
        "worker",
        "/usr/local/bin/worker --queue=tasks --concurrency=8 --role=worker",
    ),
    (
        "worker",
        "/usr/bin/worker --job=etl --batch-size=1000 --role=worker",
    ),
    ("sh", "/bin/sh -c worker.sh"),
    ("grep", "grep -r PATTERN /var/log"),
    ("sed", "sed -i -e s/foo/bar/g /tmp/scratch"),
    ("curl", "curl -sSL https://api.internal/health"),
    ("sleep", "sleep 60"),
    (
        "builder",
        "/usr/bin/builder --step=compile --target=release",
    ),
    ("cat", "cat /proc/cpuinfo"),
    ("tar", "tar -czf /tmp/backup.tar.gz /var/data"),
];

/// Deterministic, reproducible synthetic process source for scale testing (PX-010-G01).
///
/// Simulates realistic Linux host workloads across 1,000, 10,000, and 100,000 rows
/// using a fixed-seed PRNG (0x5CA1_AB1E_DEAD_BEEF), Pareto/power-law CPU% distribution,
/// log-normal RSS memory, realistic command lines, controllable churn, and distinct
/// creation tokens for recycled PIDs.
#[derive(Debug, Clone)]
pub struct SyntheticProcessSource {
    target_count: usize,
    churn_fraction: f64,
    step: usize,
    rng: DeterministicPrng,
    processes: Vec<SyntheticProcessInstance>,
    recycled_pids: Vec<u32>,
    next_pid: u32,
    vanished: usize,
}

impl SyntheticProcessSource {
    pub const DEFAULT_SEED: u64 = DeterministicPrng::DEFAULT_SEED;
    pub const DEFAULT_CHURN_FRACTION: f64 = 0.02; // 2% churn per sample
    pub const EPOCH_SECONDS: u64 = 1_800_000_000;

    pub fn new(count: usize) -> Self {
        Self::with_options(count, Self::DEFAULT_SEED, Self::DEFAULT_CHURN_FRACTION)
    }

    pub fn with_seed(count: usize, seed: u64) -> Self {
        Self::with_options(count, seed, Self::DEFAULT_CHURN_FRACTION)
    }

    pub fn with_churn(count: usize, churn_fraction: f64) -> Self {
        Self::with_options(count, Self::DEFAULT_SEED, churn_fraction)
    }

    pub fn with_options(count: usize, seed: u64, churn_fraction: f64) -> Self {
        let mut rng = DeterministicPrng::new(seed);
        let mut processes = Vec::with_capacity(count);

        let (daemon_count, service_count, user_count, ephemeral_count) = if count <= 10 {
            let d = count.min(2);
            let s = (count - d).min(3);
            let u = (count - d - s).min(3);
            let e = count - d - s - u;
            (d, s, u, e)
        } else {
            let d = (count * 5 / 100).clamp(1, 300);
            let s = (count * 25 / 100).max(1);
            let u = (count * 40 / 100).max(1);
            let e = count.saturating_sub(d + s + u);
            (d, s, u, e)
        };

        let mut current_pid: u32 = 1;

        // 1. Daemons
        for i in 0..daemon_count {
            let pid = current_pid;
            current_pid += 1;
            let tmpl = DAEMON_TEMPLATES[i % DAEMON_TEMPLATES.len()];
            processes.push(Self::create_instance(
                &mut rng,
                pid,
                0,
                tmpl.0,
                tmpl.1,
                tmpl.2,
                (256 * 1024, 4 * 1024 * 1024),
            ));
        }

        // 2. Persistent services
        for i in 0..service_count {
            let pid = current_pid;
            current_pid += 1;
            let tmpl = SERVICE_TEMPLATES[i % SERVICE_TEMPLATES.len()];
            processes.push(Self::create_instance(
                &mut rng,
                pid,
                0,
                tmpl.0,
                tmpl.1,
                false,
                (512 * 1024 * 1024, 4 * 1024 * 1024 * 1024),
            ));
        }

        // 3. User apps
        for i in 0..user_count {
            let pid = current_pid;
            current_pid += 1;
            let tmpl = USER_APP_TEMPLATES[i % USER_APP_TEMPLATES.len()];
            processes.push(Self::create_instance(
                &mut rng,
                pid,
                0,
                tmpl.0,
                tmpl.1,
                false,
                (16 * 1024 * 1024, 256 * 1024 * 1024),
            ));
        }

        // 4. Ephemeral workers
        for i in 0..ephemeral_count {
            let pid = current_pid;
            current_pid += 1;
            let tmpl = EPHEMERAL_TEMPLATES[i % EPHEMERAL_TEMPLATES.len()];
            processes.push(Self::create_instance(
                &mut rng,
                pid,
                0,
                tmpl.0,
                tmpl.1,
                false,
                (256 * 1024, 64 * 1024 * 1024),
            ));
        }

        let next_pid = current_pid;

        Self {
            target_count: count,
            churn_fraction,
            step: 0,
            rng,
            processes,
            recycled_pids: Vec::new(),
            next_pid,
            vanished: 0,
        }
    }

    fn create_instance(
        rng: &mut DeterministicPrng,
        pid: u32,
        start_tick: u64,
        name: &str,
        cmdline: &str,
        is_kernel_thread: bool,
        resident_range: (u64, u64),
    ) -> SyntheticProcessInstance {
        let resident_bytes = if is_kernel_thread {
            0
        } else {
            rng.gen_range(resident_range.0, resident_range.1)
        };

        // Pareto / power-law CPU distribution:
        // 88% idle: 0 ticks
        // 9% light: 1..=5 ticks
        // 2.8% active: 5..=50 ticks
        // 0.2% heavy: 100..=400 ticks
        let cpu_roll = rng.gen_range(0, 1000);
        let (cpu_tier, ticks) = if cpu_roll < 880 {
            (CpuTier::Idle, 0)
        } else if cpu_roll < 970 {
            (CpuTier::Light, rng.gen_range(1, 6))
        } else if cpu_roll < 998 {
            (CpuTier::Active, rng.gen_range(5, 51))
        } else {
            (CpuTier::Heavy, rng.gen_range(100, 401))
        };

        // Availability state:
        // 1.0% Denied
        // 0.5% Unavailable
        // 2.0% WarmingUp
        // rest: Normal
        let avail_roll = rng.gen_range(0, 1000);
        let availability = if avail_roll < 10 {
            AvailabilityTier::Denied
        } else if avail_roll < 15 {
            AvailabilityTier::Unavailable
        } else if avail_roll < 35 {
            AvailabilityTier::WarmingUp
        } else {
            AvailabilityTier::Normal
        };

        SyntheticProcessInstance {
            pid,
            start_tick,
            name: name.to_string(),
            cmdline: cmdline.to_string(),
            is_kernel_thread,
            cpu_tier,
            resident_bytes,
            availability,
            ticks,
            first_sample: false,
        }
    }

    pub fn step(&self) -> usize {
        self.step
    }

    pub fn target_count(&self) -> usize {
        self.target_count
    }

    pub fn system() -> SystemSample {
        SystemSample {
            cpu: SystemCpu::Measured(SystemCpuInterval {
                busy: 320,
                total: 1000,
                cpus: Some(16),
            }),
            memory: Ok(MemoryFigures {
                total: 64 << 30,
                available: 48 << 30,
            }),
            swap: Ok(SwapFigures {
                total: 16 << 30,
                free: 14 << 30,
            }),
            uptime: Ok(86_400 * 5 + 3_600 * 2),
            load: Ok(LoadAverages {
                one: 120,
                five: 110,
                fifteen: 95,
            }),
            memory_detail: Ok(MemoryDetail {
                total: 64 << 30,
                free: 20 << 30,
                available: Some(48 << 30),
                buffers: 2 << 30,
                cached: 30 << 30,
                shared: Some(2 << 30),
                reclaimable_slab: Some(2 << 30),
                swap_cached: Some(64 << 20),
            }),
            // This synthetic source states no huge-page pool at all.
            disks: Err(FigureGap::NotProvided.into()),
            network: Err(FigureGap::NotProvided.into()),
            huge_pages: Err(FigureGap::NotProvided),
        }
    }
}

impl ProcessSource for SyntheticProcessSource {
    fn status_text(&self) -> &str {
        SCALE_STATUS_TEXT
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        if self.step > 0 {
            // Apply churn
            let churn_count = if self.churn_fraction > 0.0 && !self.processes.is_empty() {
                let count = (self.target_count as f64 * self.churn_fraction).round() as usize;
                count.max(1).min(self.processes.len())
            } else {
                0
            };

            if churn_count > 0 {
                // Remove churn_count ephemeral instances from the tail
                let start_idx = self.processes.len() - churn_count;
                for instance in self.processes.drain(start_idx..) {
                    self.recycled_pids.push(instance.pid);
                }
                self.vanished = churn_count;

                // Spawn churn_count new instances
                for i in 0..churn_count {
                    let pid = if let Some(recycled) = self.recycled_pids.pop() {
                        recycled
                    } else {
                        let p = self.next_pid;
                        self.next_pid += 1;
                        p
                    };
                    let start_tick = (self.step as u64) * 100 + i as u64;
                    let tmpl = EPHEMERAL_TEMPLATES[(self.step + i) % EPHEMERAL_TEMPLATES.len()];
                    let mut inst = Self::create_instance(
                        &mut self.rng,
                        pid,
                        start_tick,
                        tmpl.0,
                        tmpl.1,
                        false,
                        (256 * 1024, 64 * 1024 * 1024),
                    );
                    inst.first_sample = true;
                    self.processes.push(inst);
                }
            } else {
                self.vanished = 0;
            }

            // Advance dynamic CPU ticks for all surviving processes
            for inst in &mut self.processes {
                if inst.first_sample {
                    continue;
                }
                match inst.cpu_tier {
                    CpuTier::Idle => inst.ticks = 0,
                    CpuTier::Light => inst.ticks = self.rng.gen_range(1, 6),
                    CpuTier::Active => inst.ticks = self.rng.gen_range(5, 51),
                    CpuTier::Heavy => inst.ticks = self.rng.gen_range(100, 401),
                }
            }
        } else {
            self.vanished = 0;
        }

        let records: Vec<ProcessRecord> = self.processes.iter().map(|p| p.to_record()).collect();
        let sampled_at = SnapshotTime(
            SystemTime::UNIX_EPOCH + Duration::from_secs(Self::EPOCH_SECONDS + self.step as u64),
        );
        self.step += 1;

        // Clear first_sample flags for the next step
        for inst in &mut self.processes {
            inst.first_sample = false;
        }

        ProcessSnapshot {
            source: SourceId(SCALE_SOURCE.into()),
            sampled_at,
            records,
            vanished: self.vanished,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: Self::system(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn the_scripted_sequence_is_cyclic_and_only_its_sample_time_always_moves() {
        let mut source = ScriptedFakeSource::default();
        let cycle: Vec<ProcessSnapshot> = (0..ScriptedFakeSource::STEPS * 2)
            .map(|_| source.snapshot())
            .collect();
        for step in 0..ScriptedFakeSource::STEPS {
            let repeated = &cycle[step + ScriptedFakeSource::STEPS];
            assert_eq!(cycle[step].records, repeated.records, "step {step}");
            assert_eq!(
                cycle[step].completeness, repeated.completeness,
                "step {step}"
            );
            assert_ne!(cycle[step].sampled_at, repeated.sampled_at);
            // The system-wide figures are fixed like the records (PX-007).
            assert_eq!(cycle[step].system, ScriptedFakeSource::system());
        }
        // Steps 0 and 1 are the same observation taken a second apart.
        assert_eq!(cycle[0].records, cycle[1].records);
        assert_eq!(cycle[0].system, cycle[1].system);
        assert_ne!(cycle[0].sampled_at, cycle[1].sampled_at);
        // One insertion, one deletion and one rename.
        let before: Vec<_> = cycle[1].records.iter().map(|r| r.key.clone()).collect();
        let after: Vec<_> = cycle[2].records.iter().map(|r| r.key.clone()).collect();
        assert_eq!(after.iter().filter(|key| !before.contains(key)).count(), 1);
        assert_eq!(before.iter().filter(|key| !after.contains(key)).count(), 1);
        let renamed = cycle[2]
            .records
            .iter()
            .find(|record| record.key == cycle[1].records[2].key)
            .expect("the renamed process keeps its identity");
        assert_eq!(cycle[1].records[2].display_name.as_str(), "helper");
        assert_eq!(renamed.display_name.as_str(), "helper-tool");
        // The failed step is never an authoritative empty result.
        assert!(cycle[3].records.is_empty());
        assert!(!cycle[3].completeness.is_complete());
        assert_eq!(cycle[4].records, cycle[2].records);
    }

    #[test]
    fn issue_recording_stops_allocating_once_the_bound_is_reached() {
        let mut issues = Vec::new();
        let mut described = 0usize;
        let flood = MAX_RECORDED_ISSUES + 500;
        for pid in 0..flood as u32 {
            record_issue(&mut issues, || {
                described += 1;
                EnumerationIssue {
                    scope: IssueScope::Process(pid),
                    reason: MissingReason::Denied,
                    detail: format!("{pid}/stat: denied"),
                }
            });
            assert!(
                issues.len() <= MAX_RECORDED_ISSUES,
                "the buffer must stay bounded during collection, not only after truncation"
            );
        }
        assert_eq!(issues.len(), MAX_RECORDED_ISSUES);
        assert_eq!(
            described, MAX_RECORDED_ISSUES,
            "no explanation may be built once the bound is reached"
        );
    }

    #[test]
    fn hostile_names_are_sanitized_without_losing_literal_text() {
        let name = DisplayName::sanitize(b"we\x1b[31mird ) na\xffme (x");
        assert_eq!(name.as_str(), "we\u{fffd}[31mird ) na\u{fffd}me (x");
        assert!(!name.as_str().chars().any(DisplayName::is_unsafe));
        // Shell metacharacters stay literal data; nothing here is ever evaluated.
        assert_eq!(
            DisplayName::sanitize(b"$(reboot); rm -rf /").as_str(),
            "$(reboot); rm -rf /"
        );
    }

    #[test]
    fn blank_bidi_and_oversized_names_are_bounded_and_never_empty() {
        assert_eq!(DisplayName::sanitize(b"   ").as_str(), UNNAMED_PROCESS);
        assert_eq!(DisplayName::sanitize(b"").as_str(), UNNAMED_PROCESS);
        assert_eq!(
            DisplayName::sanitize("\u{202e}gpj.exe".as_bytes()).as_str(),
            "\u{fffd}gpj.exe"
        );
        assert_eq!(DisplayName::sanitize(b"  pad  ").as_str(), "pad");
        let long = DisplayName::sanitize(&b"n".repeat(MAX_DISPLAY_NAME_CHARS + 50));
        assert_eq!(long.as_str().chars().count(), MAX_DISPLAY_NAME_CHARS + 1);
        assert!(long.as_str().ends_with('…'));
    }

    #[test]
    fn command_text_is_sanitized_and_bounded() {
        let name = DisplayName::from("worker").with_command(b"/usr/bin/worker --arg=val\x1b[31m");
        assert_eq!(name.as_str(), "worker");
        assert_eq!(
            name.command_text(),
            Some("/usr/bin/worker --arg=val\u{fffd}[31m")
        );

        let empty = DisplayName::from("worker").with_command(b"    ");
        assert_eq!(empty.command_text(), None);

        let long_raw = "a".repeat(crate::filter::MAX_COMMAND_TEXT_BYTES + 50);
        let bounded = DisplayName::from("worker").with_command(long_raw.as_bytes());
        let cmd = bounded.command_text().unwrap();
        assert!(cmd.ends_with('…'));
        assert!(cmd.len() <= crate::filter::MAX_COMMAND_TEXT_BYTES + '…'.len_utf8());
    }

    #[test]
    fn invisible_and_format_characters_outside_cc_are_replaced_too() {
        // Every one of these fits in TASK_COMM_LEN and is invisible or breaks the
        // line when rendered, so each would let a row impersonate another.
        // `char::is_control` matches none of them.
        for spoof in [
            '\u{2028}',
            '\u{2029}',
            '\u{00ad}',
            '\u{034f}',
            '\u{061c}',
            '\u{180e}',
            '\u{2060}',
            '\u{2800}',
            '\u{3164}',
            '\u{fe0f}',
            '\u{ffa0}',
            '\u{fffc}',
            '\u{e0001}',
            '\u{e0020}',
            '\u{e0100}',
            '\u{1107f}',
            '\u{16fe4}',
            '\u{1d159}',
            // Blank glyphs and invisible marks in ordinary categories: `Lo`
            // letters whose rendering is empty space, and an `Mn` mark that
            // silently re-renders its neighbour. No Unicode property
            // distinguishes either from a visible letter or an ordinary accent.
            '\u{13440}',
            '\u{13441}',
            '\u{13446}',
            '\u{13447}',
            '\u{13455}',
        ] {
            assert!(
                !spoof.is_control(),
                "{spoof:?} is the Cc case already covered"
            );
            assert!(DisplayName::is_unsafe(spoof), "{spoof:?} must be replaced");
            let name = DisplayName::sanitize(format!("a{spoof}sshd").as_bytes());
            assert_eq!(name.as_str(), format!("a{REPLACEMENT}sshd"));
            assert!(!name.as_str().chars().any(DisplayName::is_unsafe));
        }
        // Ordinary text, including non-ASCII and shell metacharacters, survives.
        for kept in ["sshd", "ЖУК", "my app (2)", "$(reboot)", "日本語"] {
            assert_eq!(DisplayName::sanitize(kept.as_bytes()).as_str(), kept);
        }
    }

    /// `Default_Ignorable_Code_Point`, Unicode 15.1, in full — including the
    /// reserved ranges, which is where every "adjacent gap" in a hand-written
    /// list comes from.
    const DEFAULT_IGNORABLE: &[(char, char)] = &[
        ('\u{00ad}', '\u{00ad}'),
        ('\u{034f}', '\u{034f}'),
        ('\u{061c}', '\u{061c}'),
        ('\u{115f}', '\u{1160}'),
        ('\u{17b4}', '\u{17b5}'),
        ('\u{180b}', '\u{180f}'),
        ('\u{200b}', '\u{200f}'),
        ('\u{202a}', '\u{202e}'),
        ('\u{2060}', '\u{206f}'),
        ('\u{3164}', '\u{3164}'),
        ('\u{fe00}', '\u{fe0f}'),
        ('\u{feff}', '\u{feff}'),
        ('\u{ffa0}', '\u{ffa0}'),
        ('\u{fff0}', '\u{fff8}'),
        ('\u{1bca0}', '\u{1bca3}'),
        ('\u{1d173}', '\u{1d17a}'),
        ('\u{e0000}', '\u{e0fff}'),
    ];

    #[test]
    fn the_egyptian_format_controls_block_is_closed_whole() {
        // U+13430–U+1345F is controls, blanks, lost signs and damage modifiers:
        // nothing in it is visible on its own. Unicode 16 assigned U+13447–
        // U+13455 inside what this block previously left reserved, which is how
        // a prefix-shaped rule falls behind the standard.
        for point in 0x1_3430..=0x1_345f_u32 {
            let character = char::from_u32(point).expect("the block is valid scalar values");
            assert!(
                DisplayName::is_unsafe(character),
                "U+{point:04X} must never reach a row"
            );
        }
        // The hieroglyphs themselves are ordinary letters and stay legible.
        assert_eq!(
            DisplayName::sanitize("\u{13000}\u{1342f}".as_bytes()).as_str(),
            "\u{13000}\u{1342f}"
        );
    }

    #[test]
    fn every_default_ignorable_code_point_is_unsafe() {
        // Walked exhaustively rather than sampled: the findings this closes were
        // all one code point beside a range end.
        let mut checked = 0usize;
        for (first, last) in DEFAULT_IGNORABLE {
            for point in u32::from(*first)..=u32::from(*last) {
                let Some(character) = char::from_u32(point) else {
                    continue;
                };
                assert!(
                    DisplayName::is_unsafe(character),
                    "U+{point:04X} is default-ignorable and must never reach a row"
                );
                checked += 1;
            }
        }
        assert!(checked > 4_000, "the table must cover the tag plane too");
    }

    #[test]
    fn exotic_spaces_are_narrowed_to_a_plain_space_rather_than_destroyed() {
        // These are visible as blank width, so replacing them would mangle a
        // legible name; keeping them would let a row fake width and wrapping.
        for space in [
            '\u{00a0}', '\u{1680}', '\u{2000}', '\u{2009}', '\u{202f}', '\u{205f}', '\u{3000}',
        ] {
            assert!(DisplayName::is_space_separator(space), "{space:?}");
            assert!(!DisplayName::is_unsafe(space), "{space:?}");
            assert_eq!(
                DisplayName::sanitize(format!("a{space}sshd").as_bytes()).as_str(),
                "a sshd"
            );
        }
        // A name made only of exotic spaces is still never empty.
        assert_eq!(
            DisplayName::sanitize("\u{3000}\u{00a0}".as_bytes()).as_str(),
            UNNAMED_PROCESS
        );
    }

    #[test]
    fn completeness_separates_authoritative_empty_from_incomplete() {
        assert!(Completeness::from_scan(SkippedRecords::none(), vec![]).is_complete());
        let mut two = SkippedRecords::with_limit(8);
        two.record(7);
        two.record(8);
        let degraded = Completeness::from_scan(
            two,
            vec![EnumerationIssue {
                scope: IssueScope::Process(7),
                reason: MissingReason::Denied,
                detail: "denied".into(),
            }],
        );
        assert!(!degraded.is_complete());
        assert_eq!(degraded.skipped(), 2);
        assert_eq!(degraded.issues().len(), 1);
        let mut many = SkippedRecords::with_limit(2_000);
        for pid in 0..1_000u32 {
            many.record(pid);
        }
        let flood = Completeness::from_scan(
            many,
            (0..MAX_RECORDED_ISSUES + 10)
                .map(|pid| EnumerationIssue {
                    scope: IssueScope::Process(pid as u32),
                    reason: MissingReason::Unavailable,
                    detail: "gone".into(),
                })
                .collect(),
        );
        assert_eq!(flood.issues().len(), MAX_RECORDED_ISSUES);
        assert_eq!(flood.skipped(), 1_000);
        assert_eq!(
            flood.skipped_records().map(|skipped| skipped.pids().len()),
            Some(1_000),
            "the skipped identities are known however few explanations survived"
        );
        // A scan whose record list itself failed is never mistaken for a clean
        // one, even though it counted no skipped record.
        let lost = Completeness::from_scan(SkippedRecords::unenumerable(), vec![]);
        assert!(!lost.is_complete());
        assert_eq!(lost.skipped(), 0);
    }

    /// The skipped identities are the scan's own knowledge, not a reading of the
    /// explanations it kept: past `MAX_RECORDED_ISSUES` the explanations stop and
    /// the PIDs do not, so a host with many unreadable records still scopes its
    /// retention instead of falling back to keeping every absent row.
    #[test]
    fn skipped_identities_survive_the_explanation_bound() {
        let denied = MAX_RECORDED_ISSUES * 4;
        let mut skipped = SkippedRecords::with_limit(crate::procfs::MAX_RECORDS);
        let mut issues = Vec::new();
        for pid in 0..denied as u32 {
            skipped.record(4000 + pid);
            record_issue(&mut issues, || EnumerationIssue {
                scope: IssueScope::Process(4000 + pid),
                reason: MissingReason::Denied,
                detail: "denied".into(),
            });
        }
        assert!(skipped.is_enumerable());
        assert_eq!(skipped.count(), denied);
        assert_eq!(skipped.pids().len(), denied);
        assert_eq!(
            issues.len(),
            MAX_RECORDED_ISSUES,
            "explanations are bounded"
        );

        let mut snapshot = FakeProcessSource.snapshot();
        snapshot.completeness = Completeness::from_scan(skipped, issues);
        let Retention::Skipped(uncertain) = snapshot.retention() else {
            panic!("a scan that named every record it skipped can enumerate them")
        };
        assert_eq!(uncertain.len(), denied);
        assert!(uncertain.contains(&4000));
        assert!(uncertain.contains(&(4000 + denied as u32 - 1)));
    }

    /// The set is bounded by the scan's own record bound, never by the host: a
    /// scan that skipped more records than it may name says so instead of
    /// growing, and that answer keeps every absent row.
    #[test]
    fn the_skipped_identity_set_never_grows_past_the_scans_record_bound() {
        let bound = 4;
        let mut skipped = SkippedRecords::with_limit(bound);
        for pid in 0..1_000u32 {
            skipped.record(pid);
        }
        assert_eq!(skipped.pids().len(), bound);
        assert_eq!(skipped.count(), 1_000, "the count is still the truth");
        assert!(!skipped.is_enumerable());

        let mut snapshot = FakeProcessSource.snapshot();
        snapshot.completeness = Completeness::from_scan(skipped, vec![]);
        assert_eq!(snapshot.retention(), Retention::Unenumerable);

        // Re-skipping a PID already named neither grows the set nor gives up on
        // naming it.
        let mut repeated = SkippedRecords::with_limit(1);
        repeated.record(11);
        repeated.record(11);
        assert_eq!(repeated.pids().len(), 1);
        assert_eq!(repeated.count(), 2);
        assert!(repeated.is_enumerable());
    }

    /// Only identities that were never observed make retention global: a
    /// whole-scan failure, an entry that could not be examined, or a ledger
    /// asked to name more than it may hold.
    #[test]
    fn only_unread_records_make_retention_global() {
        let mut snapshot = FakeProcessSource.snapshot();
        snapshot.completeness = Completeness::from_scan(SkippedRecords::unenumerable(), vec![]);
        assert_eq!(snapshot.retention(), Retention::Unenumerable);

        let mut entry = SkippedRecords::with_limit(16);
        entry.record(4101);
        entry.unnamed();
        let mut snapshot = FakeProcessSource.snapshot();
        snapshot.completeness = Completeness::from_scan(entry, vec![]);
        assert_eq!(snapshot.retention(), Retention::Unenumerable);

        let mut named = SkippedRecords::with_limit(16);
        named.record(4101);
        let mut snapshot = FakeProcessSource.snapshot();
        snapshot.completeness = Completeness::from_scan(named, vec![]);
        assert_eq!(
            snapshot.retention(),
            Retention::Skipped(BTreeSet::from([4101]))
        );
        // The same scan stopping at its own record bound attributes just as
        // much: the listing named every entry beyond that bound, so those PIDs
        // join the uncertain set instead of replacing it with "everything".
        let mut capped = CappedRecords::with_limit(16);
        capped.record(4102);
        snapshot.capped = capped;
        assert_eq!(
            snapshot.retention(),
            Retention::Skipped(BTreeSet::from([4101, 4102]))
        );

        // Only a ledger that cannot name what it left out is unknowable.
        let mut overflowed = CappedRecords::with_limit(1);
        overflowed.record(4102);
        overflowed.record(4103);
        assert!(!overflowed.is_enumerable());
        snapshot.capped = overflowed;
        assert_eq!(snapshot.retention(), Retention::Unenumerable);
    }

    /// A scan that stopped at its own record bound still names the identities it
    /// left uncertain: the bound stopped it from reading each record's detail,
    /// not from listing it, and a listing entry is a PID.
    #[test]
    fn a_capped_scan_names_the_entries_it_listed_and_never_read() {
        let mut capped = CappedRecords::with_limit(crate::procfs::MAX_UNCERTAIN_PIDS);
        for pid in 0..1_000u32 {
            capped.record(9000 + pid);
        }
        assert!(capped.is_enumerable());
        assert_eq!(capped.count(), 1_000);
        assert_eq!(capped.pids().len(), 1_000);

        let mut snapshot = FakeProcessSource.snapshot();
        snapshot.capped = capped;
        snapshot.completeness = Completeness::from_scan(
            SkippedRecords::none(),
            vec![EnumerationIssue {
                scope: IssueScope::Limit,
                reason: MissingReason::Unavailable,
                detail: "record limit 65536 reached".into(),
            }],
        );
        assert!(
            !snapshot.retention().is_global(),
            "a host larger than the record bound is not an unknowable host"
        );
        let Retention::Skipped(uncertain) = snapshot.retention() else {
            panic!("a capped scan enumerates the entries it never read")
        };
        assert_eq!(uncertain.len(), 1_000);
        assert!(uncertain.contains(&9000));
        assert!(uncertain.contains(&9999));
        assert!(
            !uncertain.contains(&8999),
            "and no PID the listing did not name"
        );
    }

    #[test]
    fn synthetic_source_is_deterministic_and_reproducible() {
        let mut source_a = SyntheticProcessSource::new(1000);
        let mut source_b = SyntheticProcessSource::new(1000);

        for step in 0..5 {
            let snap_a = source_a.snapshot();
            let snap_b = source_b.snapshot();
            assert_eq!(snap_a.sampled_at, snap_b.sampled_at, "step {step}");
            assert_eq!(snap_a.records.len(), snap_b.records.len(), "step {step}");
            assert_eq!(snap_a.vanished, snap_b.vanished, "step {step}");
            assert_eq!(snap_a.records, snap_b.records, "step {step}");
            assert_eq!(snap_a.system, snap_b.system, "step {step}");
        }
    }

    #[test]
    fn synthetic_source_different_seeds_produce_different_snapshots() {
        let mut source_a = SyntheticProcessSource::with_seed(100, 0x1111);
        let mut source_b = SyntheticProcessSource::with_seed(100, 0x2222);
        let snap_a = source_a.snapshot();
        let snap_b = source_b.snapshot();
        assert_ne!(snap_a.records, snap_b.records);
    }

    #[test]
    fn synthetic_source_cpu_and_availability_distribution() {
        let mut source = SyntheticProcessSource::new(10000);
        let snap = source.snapshot();
        assert_eq!(snap.records.len(), 10000);

        let mut idle = 0;
        let mut light = 0;
        let mut active = 0;
        let mut heavy = 0;
        let mut denied = 0;
        let mut unavailable = 0;
        let mut warming_up = 0;

        for r in &snap.records {
            match r.resident {
                Observed::Missing(MissingReason::Denied) => denied += 1,
                Observed::Missing(MissingReason::Unavailable) => unavailable += 1,
                _ => {}
            }
            match r.cpu {
                CpuUsage::WarmingUp => warming_up += 1,
                CpuUsage::Missing(MissingReason::Unavailable) => unavailable += 1,
                CpuUsage::Measured(interval) => {
                    if interval.ticks == 0 {
                        idle += 1;
                    } else if interval.ticks <= 5 {
                        light += 1;
                    } else if interval.ticks <= 50 {
                        active += 1;
                    } else {
                        heavy += 1;
                    }
                }
                _ => {}
            }
        }

        // Pareto distribution: 88% idle, 9% light, 2.8% active, 0.2% heavy
        // With N=10000, idle is expected ~8600-9000, light ~800-1000, active ~200-350, heavy ~10-40.
        assert!((8500..=9000).contains(&idle), "idle count: {idle}");
        assert!((750..=1050).contains(&light), "light count: {light}");
        assert!((200..=380).contains(&active), "active count: {active}");
        assert!((5..=50).contains(&heavy), "heavy count: {heavy}");

        // Availability: ~1% denied, ~0.5% unavailable, ~2% warming up
        assert!((60..=140).contains(&denied), "denied count: {denied}");
        assert!(
            (30..=120).contains(&unavailable),
            "unavailable count: {unavailable}"
        );
        assert!(
            (150..=250).contains(&warming_up),
            "warming_up count: {warming_up}"
        );
    }

    #[test]
    fn synthetic_source_recycled_pids_mint_distinct_process_keys() {
        let mut source = SyntheticProcessSource::with_churn(100, 0.10); // 10% churn = 10 exits/entries
        let snap0 = source.snapshot();
        let initial_keys: HashMap<u32, ProcessKey> = snap0
            .records
            .iter()
            .filter_map(|r| match r.key.pid {
                Observed::Known(pid) => Some((pid, r.key.clone())),
                Observed::Missing(_) => None,
            })
            .collect();

        // Run several churn steps to stimulate recycled PIDs
        let mut observed_recycled = false;
        for _ in 0..10 {
            let snap = source.snapshot();
            assert_eq!(snap.records.len(), 100);
            assert_eq!(snap.vanished, 10);
            for r in &snap.records {
                if let Observed::Known(pid) = r.key.pid {
                    if let Some(old_key) = initial_keys.get(&pid) {
                        if old_key.creation != r.key.creation {
                            // Same PID, but different creation token!
                            assert_ne!(&old_key.creation, &r.key.creation);
                            assert_ne!(old_key, &r.key);
                            observed_recycled = true;
                        }
                    }
                }
            }
        }
        assert!(
            observed_recycled,
            "recycled PIDs must appear and mint distinct ProcessKeys"
        );
    }
}
