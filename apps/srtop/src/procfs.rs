//! One-shot Linux `/proc` enumeration with process-instance identity
//! (K1; design §§6.3, 8, 12, 22; PX-003). Read-only: this module opens no process
//! for control, sends no signal and never passes a process name to a shell.
//!
//! The scan root is injected, so every branch — denied records, vanished records,
//! hostile names, missing identity files — is exercised by deterministic fixtures
//! on any platform. Only [`ProcFsSource::live`] reads the real `/proc`, which
//! exists on Linux; on other systems it honestly reports an incomplete scan
//! instead of an authoritative empty result.
//!
//! One scan's memory is bounded by [`MAX_RECORDS`] published records, by
//! [`crate::source::MAX_RECORDED_ISSUES`] retained explanations, and by
//! [`MAX_UNCERTAIN_PIDS`] named identities in each of its two ledgers — the
//! records it read and could not use, and the entries it listed but never read
//! (PX-003, PX-004). A scan that would have to name more than a ledger holds
//! reports itself unenumerable rather than growing a set per scan.
//!
//! CPU usage (PX-006) is the one thing a single scan cannot measure: it is a
//! difference between two samples of the same process instance. The source is
//! therefore a persistent collector — the refresh loop keeps one instance for
//! its whole life — and it retains one counter baseline per record it last
//! published, keyed by PID *and* creation token, so a reused PID is a new
//! instance and never inherits another process's counters. The interval is
//! measured on an injected [`MonotonicClock`], never on the wall clock that
//! stamps [`SnapshotTime`], so a wall-clock jump cannot stretch or shrink it.
//!
//! Resident memory (PX-005, PX-005-G01) is read from a second file of the same
//! record, `statm`, after the `stat` that identifies it: `stat`'s own `rss` is
//! approximate on every kernel since Linux 6.2, while `statm`'s is exact from
//! 6.16. Where the reader's own procfs can name an open directory
//! (`/proc/self/fd/<n>`, on Linux), both files are read through one handle on
//! the record's directory. A kernel procfs binds that handle to one process
//! instance, so a PID reused between the two reads cannot lend its memory to the
//! instance `stat` identified. A scanned tree that is not a kernel procfs — a
//! fixture, or a FUSE, 9p or sshfs mirror of another host's `/proc` given to
//! [`ProcFsSource::with_root`] — is read through the same handle with no such
//! guarantee (see `RecordAccess`).
//!
//! The owner (PX-012) is read third, through the same handle: the effective
//! UID on `status`'s `Uid:` line ([`parse_status_uid`]). An owner that cannot
//! be read is unread, never UID 0, and the record is still published.
//!
//! The inspector's details (PX-013) are read on demand, for one selected
//! instance, by [`ProcFsDetails`]: its record directory is opened (pinned where
//! the reader can pin it), and its `stat` is accepted only if its start time is
//! the creation token of the key it was asked for, so a reused PID is an ended
//! instance and never lends its state, parent or start time. The start time is
//! derived from that same token: the root's `stat` `btime` plus the token's
//! clock ticks at the mount's own `AT_CLKTCK`.
//!
//! The same read returns the instance's command line, executable and working
//! directory (PX-014): `cmdline` is read through the same handle by
//! [`crate::command::Arguments::read`], bounded and kept byte-exact, and
//! `exe` and `cwd` are read with `readlink` through it, never followed or
//! opened. The instance's `stat` is read again afterwards and must still carry
//! the key's start time, so what was read belongs to that instance and to no
//! newcomer under its PID, whether the directory is pinned or read by name.
//!
//! User threads (PX-019) are read only while the view shows them
//! ([`ProcessSource::collect_threads`]): after a record is read, its
//! `task` directory is listed through the same handle and each thread's
//! `task/<tid>/stat` is read, giving the thread's name, its own CPU counters
//! and its start time, which is the thread's creation token. A thread is keyed
//! by its process's key and its TID and start time, so a thread that ends and
//! a newcomer under the same TID are different instances. A kernel thread's
//! `task` directory is not listed: it is its own one task. One scan reads at
//! most [`MAX_THREAD_RECORDS`] thread records; the processes whose threads it
//! could not read, or never reached, are named, and their earlier thread rows
//! are kept. Per-thread CPU baselines are kept apart from the processes', one
//! per thread instance the previous scan published.
//!
//! Every published record also carries its parent PID and start time
//! (PX-018), `stat` fields 4 and 22 of the very line that identified it, so
//! the process tree resolves parents from one generation whose lineage no
//! recycled PID can lend; an unusable parent field is unread, never 0.
//!
//! The system-wide figures (PX-007) are read beside the records, from the
//! scanned root's own `stat`, `meminfo`, `uptime` and `loadavg`, so a fixture
//! tree states its own and is deterministic on any host. Each file is read, and
//! can fail, on its own. Overall CPU is a difference too, so the collector also
//! keeps one baseline of the host's CPU counters, discarded when the boot
//! changes or a read of `stat` fails: the figure is always measured between
//! two consecutive successful reads. The sample time is taken on an injected
//! [`WallClock`], so a fixture's sample time, which the freshness line
//! publishes, is a fact of the test rather than of the moment it ran.
//!
//! The memory detail (PX-054) is read from that same one read of `meminfo`:
//! `MemTotal`, `MemFree`, `Buffers` and `Cached`, which every kernel writes,
//! and `MemAvailable`, `Shmem`, `SReclaimable` and `SwapCached` where the
//! kernel writes them — an absent line is absent, never zero, and a line that
//! is present and malformed refuses the whole detail. The huge-page pools are
//! the one figure not under the scanned root: every page size has its own
//! directory in sysfs (`/sys/kernel/mm/hugepages/hugepages-<size>kB`), which
//! the live source reads and a fixture names with
//! [`ProcFsSource::with_huge_pages_root`]. Where that directory does not
//! exist the default-size pool of `meminfo` is published instead, and says
//! that other sizes are not listed. Nothing here subtracts or compares the
//! fields: [`crate::hostmem`] does.
//!
//! Block device activity (PX-055) is read from the root's `diskstats`, at
//! most [`MAX_DISKSTATS_BYTES`] of it and its first
//! [`crate::source::MAX_DISK_DEVICES`] lines (the rest are counted), and
//! each device's stacking from its sysfs entry under the block root
//! (`/sys/class/block/<name>` for the live source; a fixture names one with
//! [`ProcFsSource::with_block_root`]): `dev`, `partition`, `slaves/`, the
//! `dm/`, `md/`, `loop/` and `comp_algorithm` markers, `hidden`, `size`, the
//! `device` link and its bus, and `queue/iostats`, which decide what the
//! device is (a hidden NVMe multipath path's head is found through the NVMe
//! subsystem's controller links and `nsid`, [`resolve_multipath`]), and `diskseq`, `dm/name`, `dm/uuid` and `wwid`,
//! which only identify it. Every read is bounded and read-only; no device
//! node is opened. The collector keeps one counter baseline per device of
//! its last successful read, measured on the same monotonic clock as CPU,
//! and [`crate::diskio`] turns two reads into rates and decides the host
//! total.
use crate::command::{ArgumentsRead, CommandContext, Memoryless, PathRead};
use crate::diskio;
use crate::inspector::{DetailRead, DetailSource, ProcessDetails, ProcessState, StartTime};
use crate::netio;
use crate::owner::Accounts;
use crate::source::{
    record_issue, BootId, CappedRecords, Completeness, CpuInterval, CpuUsage, CreationToken,
    DiscardCounters, DiskActivity, DiskCounters, DiskDevice, DiskFigure, DiskKind, DiskTopology,
    DiskstatsGap, DisplayName, EnumerationIssue, Figure, FigureGap, HostId, HugePagePool,
    HugePages, IssueScope, LineFault, Lineage, LoadAverages, MemoryDetail, MemoryDetailGap,
    MemoryFigures, MissingReason, Observed, PidNamespaceId, ProcessKey, ProcessRecord,
    ProcessSnapshot, ProcessSource, SkippedRecords, SnapshotTime, SourceId, SwapFigures, SystemCpu,
    SystemCpuInterval, SystemSample, TaskKind, ThreadIdentity, ThreadRecords, ThreadScan,
    TopologyGap, MAX_DISK_DEVICES, MAX_DISK_NAME_BYTES, MAX_LOWER_DEVICES, MAX_THREAD_RECORDS,
};
use crate::source::{
    InterfaceGap, NetActivity, NetCounters, NetDevGap, NetFigure, NetInterface, NetKind,
    NetLineFault, NetTopology, SysfsCheck, SysfsOnly, MAX_LOWER_INTERFACES, MAX_NET_INTERFACES,
    MAX_NET_NAME_BYTES,
};
use srui_semantic_tree::DEFAULT_MAX_CACHED_ITEMS_PER_MODEL;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// The real Linux process filesystem.
pub const DEFAULT_PROC_ROOT: &str = "/proc";
/// Source-owned status label: this data is a live read of a real process
/// filesystem and is never described as a fixture.
pub const LIVE_STATUS_TEXT: &str = "Read-only · Live process snapshot";
/// Default bound on records published from one scan; entries beyond it are
/// counted as capped, never as unreadable.
pub const MAX_RECORDS: usize = 65_536;
/// Bound on the identities one scan may name in each of its two ledgers: the
/// records it read and could not use ([`SkippedRecords`]), and the entries it
/// listed but never read ([`CappedRecords`]).
///
/// This is what keeps *scoped* retention bounded, not just one scan's memory. A
/// refresh publishes at most one row per PID the scan either confirmed or left
/// uncertain (PX-004), so as long as both ledgers can name what they left out,
/// the collection holds at most `MAX_RECORDS + 2 * MAX_UNCERTAIN_PIDS` rows —
/// exactly the model's own §26 item bound.
///
/// A ledger asked to name more says so, and that scan retains every absent row,
/// which is why this is a ceiling on naming rather than a budget the collection
/// may spend. What bounds the collection in *that* case — an overflowed ledger
/// on a host with more readable entries than one scan may name, where every tick
/// is unenumerable — is not here but at
/// [`crate::refresh::MAX_PUBLISHED_ROWS`], which no scan, ledger or retention
/// decision can lift.
pub const MAX_UNCERTAIN_PIDS: usize = (DEFAULT_MAX_CACHED_ITEMS_PER_MODEL - MAX_RECORDS) / 2;
const _: () = assert!(MAX_RECORDS + 2 * MAX_UNCERTAIN_PIDS <= DEFAULT_MAX_CACHED_ITEMS_PER_MODEL);
/// Bound on every single file this scan reads.
pub const MAX_FILE_BYTES: u64 = 64 * 1024;
/// Where a Linux kernel lists its huge-page pools, one directory per page
/// size (PX-054; Documentation/admin-guide/mm/hugetlbpage.rst).
pub const DEFAULT_HUGE_PAGES_ROOT: &str = "/sys/kernel/mm/hugepages";
/// The most entries of a huge-page pool directory one scan lists (PX-054). A
/// kernel creates one entry per page size, a handful at most; a directory
/// with more is not a pool listing and is refused whole rather than read in
/// part.
pub const MAX_HUGE_PAGE_ENTRIES: usize = 64;
/// Where a Linux kernel lists every block device, partitions included, by
/// name, each a link to the device's sysfs directory (PX-055).
pub const DEFAULT_BLOCK_ROOT: &str = "/sys/class/block";
/// The most of `diskstats` one sample reads (PX-055): [`MAX_DISK_DEVICES`]
/// lines of [`MAX_DISKSTATS_LINE_BYTES`] each, with their newlines, fit,
/// with room to count the lines past them. A longer file is read this far
/// and says so.
pub const MAX_DISKSTATS_BYTES: u64 = 2 * 1024 * 1024 + 64 * 1024;
/// The longest `diskstats` line believed (PX-055): three fields and
/// [`MAX_DISKSTATS_FIELDS`] counts of at most twenty digits fit well inside.
pub const MAX_DISKSTATS_LINE_BYTES: usize = 2048;
/// The most counts one `diskstats` line may carry: seventeen today, and room
/// for any a later kernel appends.
pub const MAX_DISKSTATS_FIELDS: usize = 64;
// Every line within the device bound, newline included, is read whole.
const _: () =
    assert!((MAX_DISK_DEVICES * (MAX_DISKSTATS_LINE_BYTES + 1)) as u64 <= MAX_DISKSTATS_BYTES);
/// Where a Linux kernel lists every network interface of the network
/// namespace sysfs was mounted in, by name, each a link to the interface's
/// sysfs directory (PX-056).
pub const DEFAULT_NET_ROOT: &str = "/sys/class/net";
/// The longest `/proc/net/dev` line believed (PX-056): a 15-byte name, the
/// colon and sixteen 20-digit counters with their spaces fit in about 360.
pub const MAX_NETDEV_LINE_BYTES: usize = 512;
/// The most counters one `/proc/net/dev` line may carry: sixteen today.
pub const MAX_NETDEV_FIELDS: usize = 64;
/// The most of `/proc/net/dev` one sample reads (PX-056): its two header
/// lines and [`MAX_NET_INTERFACES`] lines of [`MAX_NETDEV_LINE_BYTES`], with
/// their newlines, fit, with room to count lines past them. A longer file is
/// read this far and says so.
pub const MAX_NETDEV_BYTES: u64 = 528 * 1024;
const _: () =
    assert!(((MAX_NET_INTERFACES + 2) * (MAX_NETDEV_LINE_BYTES + 1)) as u64 <= MAX_NETDEV_BYTES);
/// The most entries of one interface's sysfs directory examined (PX-056):
/// some forty attributes and one `lower_*` or `upper_*` link per adjacent
/// interface, so a bridge with every interface read as its port fits.
const MAX_NET_ENTRY_ENTRIES: usize = 2 * MAX_NET_INTERFACES + 256;
/// The most entries of the sysfs network directory examined when checking
/// that it lists the interfaces `/proc/net/dev` does (PX-056).
const MAX_NET_ROOT_ENTRIES: usize = 2 * MAX_NET_INTERFACES + 64;
/// `IFF_LOOPBACK` (include/uapi/linux/if.h).
const IFF_LOOPBACK: u32 = 0x8;
/// `IFF_TUN` and `IFF_TAP` of `tun_flags` (include/uapi/linux/if_tun.h).
const IFF_TUN: u32 = 0x1;
const IFF_TAP: u32 = 0x2;
/// The most of one sysfs attribute read (PX-055): sysfs serves at most one
/// page.
const MAX_SYSFS_ATTRIBUTE_BYTES: u64 = 4096;
/// The longest stable identifier or device-mapper name shown (PX-055).
const MAX_STABLE_ID_BYTES: usize = 96;
/// The most entries of one `slaves` directory examined (PX-055).
const MAX_SLAVE_ENTRIES: usize = 4096;
/// Shown for a lower device whose name is not printable (PX-055).
const REPLACEMENT_NAME: &str = "?";
/// `LOOP_MAJOR` and `RAMDISK_MAJOR` (include/uapi/linux/major.h): the fixed
/// majors of loop devices and RAM disks (PX-055).
const LOOP_MAJOR: u32 = 7;
const RAMDISK_MAJOR: u32 = 1;
/// `/proc/<pid>/stat` field 22 (start time) is the 20th field after `comm`.
const STARTTIME_FIELD_AFTER_COMM: usize = 19;
/// `/proc/<pid>/statm` is seven unsigned page counts — `size resident shared
/// text lib data dt` — separated by single spaces and ended by a newline, and
/// `0 0 0 0 0 0 0` for a task with no address space (`proc_pid_statm` in
/// fs/proc/array.c; K1).
const STATM_FIELDS: usize = 7;
/// `resident`, the second of them: the pages of the three resident counters
/// (file, anonymous, shared memory) `task_statm` sums (fs/proc/task_mmu.c).
const STATM_RESIDENT: usize = 1;
/// `ESRCH`, matched by number because `io::ErrorKind` has no stable variant for
/// it. It is 3 on every Linux architecture (`errno-base.h`).
const ESRCH: i32 = 3;
/// `AT_PAGESZ`: the auxiliary-vector entry through which the kernel tells a
/// process its page size (K1, `getauxval(3)`). It is read from the scanned
/// mount's own `self/auxv`, the same interface `sysconf(_SC_PAGESIZE)` answers
/// from, so this scan needs no new dependency and a fixture tree can state its
/// own page size as deterministically as it states its own hostname.
const AT_PAGESZ: u64 = 6;
/// `AT_NULL`: terminates the auxiliary vector. Nothing after it is defined.
const AT_NULL: u64 = 0;
/// Largest page size this scan will believe. Real base page sizes are 4 KiB to
/// 64 KiB; a gibibyte is far above every one of them and still refuses an
/// implausible value that would turn a page count into a nonsense byte count.
const MAX_PAGE_SIZE: u64 = 1 << 30;
/// Smallest page size this scan will believe.
const MIN_PAGE_SIZE: u64 = 512;
/// `/proc/<pid>/stat` field 14 (`utime`, user-mode clock ticks) and field 15
/// (`stime`, kernel-mode clock ticks) are the 12th and 13th fields after `comm`
/// (K1, `proc_pid_stat(5)`). Neither is a ptrace-gated field, so an unprivileged
/// scan reads real values rather than the zero the kernel substitutes for those.
const UTIME_FIELD_AFTER_COMM: usize = 11;
const STIME_FIELD_AFTER_COMM: usize = 12;
/// `AT_CLKTCK`: the auxiliary-vector entry carrying the frequency `times(2)`
/// counts at — the clock ticks `utime` and `stime` are measured in, and what
/// glibc's `sysconf(_SC_CLK_TCK)` answers from (`getauxval(3)`). Read from the
/// scanned mount's own `self/auxv` exactly as [`AT_PAGESZ`] is.
const AT_CLKTCK: u64 = 17;
/// Largest tick rate this scan will believe. `USER_HZ` is 100 on nearly every
/// Linux architecture and 1024 on a few; a megahertz is far above both and still
/// refuses a value that would turn tick counts into nonsense.
const MAX_CLOCK_TICKS_PER_SECOND: u64 = 1_000_000;
/// The fields of the `stat` file's `cpu` line this scan reads, in the kernel's
/// order (`show_stat`, fs/proc/stat.c; K1): user, nice, system, idle, iowait,
/// irq, softirq, steal. guest and guest_nice follow them and are already
/// counted in user and nice (`account_guest_time`, kernel/sched/cputime.c), so
/// they are not read; neither is any field a later kernel appends.
const STAT_CPU_FIELDS: usize = 8;
/// The most fields a `cpu` line may carry before it is refused as not the
/// kernel's: ten today, and room for any a later kernel appends.
const MAX_STAT_CPU_FIELDS: usize = 64;
/// The most `cpuN` lines of a `stat` file this scan parses to count them —
/// more than 8,000 lines of 256 bytes. Parsing stops at the first other line,
/// after at most [`MAX_STAT_CPU_LINE_BYTES`] of it. The file is read through an
/// 8 KiB buffer, so less than one buffer past that point is copied out of the
/// kernel, and the rest of it — an `intr` line that grows with the interrupt
/// count among it — is neither parsed nor copied out (the kernel still renders
/// the whole file when it is first read). A file whose `cpu` lines run past
/// this keeps its share and reports no CPU count.
const MAX_STAT_CPU_BYTES: u64 = 2 * 1024 * 1024;
/// The longest `stat` line examined as a candidate `cpu` line. The kernel's
/// are ten counts of at most twenty digits; a longer line is examined only this
/// far and found not to be one.
const MAX_STAT_CPU_LINE_BYTES: u64 = 4 * 1024;
/// The most of a `stat` file read while looking for its `btime` line (PX-013):
/// the same bound as its `cpu` lines, so a host whose `intr` line is very long
/// reports its boot time unavailable rather than reading without limit.
const MAX_BOOT_TIME_SCAN_BYTES: u64 = MAX_STAT_CPU_BYTES + MAX_FILE_BYTES;
/// The most of one `stat` line examined as a candidate `btime` line: `btime `,
/// twenty digits and a newline fit well inside it.
const BOOT_TIME_LINE_BYTES: u64 = 64;
/// `/proc/<pid>/stat` field 3 (state) and field 4 (parent PID) are the first
/// and second fields after `comm` (`proc_pid_stat(5)`; PX-013).
const STATE_FIELD_AFTER_COMM: usize = 0;
const PPID_FIELD_AFTER_COMM: usize = 1;
/// `/proc/<pid>/stat` field 9 (`flags`, the kernel's `PF_*` word) is the
/// seventh field after `comm` (`proc_pid_stat(5)`; PX-014).
const FLAGS_FIELD_AFTER_COMM: usize = 6;
/// `/proc/<pid>/stat` field 20, `num_threads` (PX-019): the threads of the
/// thread group, as the kernel counts them.
const THREADS_FIELD_AFTER_COMM: usize = 17;
/// `PF_KTHREAD`: the `flags` bit of a kernel thread (include/linux/sched.h).
const PF_KTHREAD: u32 = 0x0020_0000;

/// A monotonic clock, as elapsed time since an arbitrary fixed origin.
///
/// The CPU interval is measured on this and nothing else. It is injected so a
/// test can state every interval exactly — including the zero and backwards
/// ones a real monotonic clock never produces — and so no wall-clock reading
/// can reach the divisor.
pub trait MonotonicClock: Send + Sync + std::fmt::Debug {
    fn now(&self) -> Duration;
}

/// [`Instant`]: `clock_gettime(CLOCK_MONOTONIC)` on Linux. Like `utime` and
/// `stime`, it does not advance while the host is suspended, so a suspend does
/// not dilute the interval with time no process could have been scheduled in.
#[derive(Debug)]
pub struct SystemMonotonicClock {
    origin: Instant,
}

impl Default for SystemMonotonicClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl MonotonicClock for SystemMonotonicClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }
}

/// A wall clock: what stamps a sample with its time (PX-007).
///
/// It never measures an interval — [`MonotonicClock`] does — but the sample
/// time it gives is published, to the second, by the data-freshness line. It is
/// injected so a fixture tree's sample time is a fact of the test rather than
/// of the second the test happened to run in.
pub trait WallClock: Send + Sync + std::fmt::Debug {
    fn now(&self) -> SystemTime;
}

/// [`SystemTime::now`]: the collecting server's own clock.
#[derive(Debug, Default)]
pub struct SystemWallClock;

impl WallClock for SystemWallClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// The host's CPU counters at one read of its `stat`, kept until the next scan
/// (PX-007): busy and idle ticks summed over every CPU, and how many `cpuN`
/// lines the read counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SystemCpuCounters {
    /// user + nice + system + irq + softirq + steal.
    busy: u64,
    /// idle + iowait, one sum: iowait may decrease between reads (K1) while the
    /// time it moves goes to idle.
    idle: u64,
    /// The `cpuN` lines that followed, when they could all be counted.
    cpus: Option<u32>,
}

/// The host's CPU usage between `previous` and `current` reads, and the counters
/// the next scan should subtract from.
///
/// Every case that cannot be a real measurement says so, never zero or a spike:
///
/// * no previous read of this boot is [`SystemCpu::WarmingUp`];
/// * a different number of `cpuN` lines, or a counter that went backwards, is
///   [`SystemCpu::Interrupted`], and the current read becomes the baseline;
/// * counters that did not advance at all — the previous read again, to the
///   tick — are interrupted too: there is no interval to divide by.
fn system_cpu_since(
    previous: Option<&SystemCpuCounters>,
    current: SystemCpuCounters,
) -> (SystemCpu, SystemCpuCounters) {
    let Some(previous) = previous else {
        return (SystemCpu::WarmingUp, current);
    };
    if previous.cpus != current.cpus {
        return (SystemCpu::Interrupted, current);
    }
    let (Some(busy), Some(idle)) = (
        current.busy.checked_sub(previous.busy),
        current.idle.checked_sub(previous.idle),
    ) else {
        return (SystemCpu::Interrupted, current);
    };
    match busy.checked_add(idle) {
        // Equal to the previous read: either one is the same baseline.
        Some(0) => (SystemCpu::Interrupted, current),
        Some(total) => (
            SystemCpu::Measured(SystemCpuInterval {
                busy,
                total,
                cpus: current.cpus,
            }),
            current,
        ),
        None => (SystemCpu::Interrupted, current),
    }
}

/// One process instance's CPU counter at one sample, kept until the next scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuBaseline {
    /// `utime + stime`, in the kernel's clock ticks.
    pub ticks: u64,
    /// When it was read, on the source's [`MonotonicClock`].
    pub at: Duration,
}

/// The CPU usage between `previous` and `current` samples of the same process
/// instance, and the baseline the next scan should subtract from.
///
/// Every case that cannot be a real measurement is reported as such, never as a
/// zero or a spike:
///
/// * an unknown tick rate makes every interval unmeasurable, so the reason the
///   rate is missing is published from the first sample on;
/// * no previous sample of this instance is [`CpuUsage::WarmingUp`];
/// * an interval that did not advance is unavailable, and the *older* baseline
///   is kept so the next scan measures across a real interval;
/// * a clock that went backwards, or a counter that went backwards (a reset), is
///   unavailable, and the current sample becomes the new baseline.
pub fn sample_cpu(
    previous: Option<&CpuBaseline>,
    current: CpuBaseline,
    ticks_per_second: &Observed<u64>,
) -> (CpuUsage, CpuBaseline) {
    let (usage, keep) = interval_since(previous, current);
    // The baseline is kept the same way whatever the rate, because the counter
    // itself was read; but without a rate no interval is a percentage, and the
    // reason the rate is missing is what every scan publishes.
    match (usage, ticks_per_second) {
        (_, Observed::Missing(reason)) => (CpuUsage::Missing(*reason), keep),
        (Ok((ticks, elapsed)), Observed::Known(rate)) => (
            CpuUsage::Measured(CpuInterval {
                ticks,
                ticks_per_second: *rate,
                elapsed,
            }),
            keep,
        ),
        (Err(usage), Observed::Known(_)) => (usage, keep),
    }
}

/// The counter delta and monotonic interval between two samples, or the state
/// to publish instead, with the baseline the next scan should use.
fn interval_since(
    previous: Option<&CpuBaseline>,
    current: CpuBaseline,
) -> (Result<(u64, Duration), CpuUsage>, CpuBaseline) {
    let unavailable = Err(CpuUsage::Missing(MissingReason::Unavailable));
    let Some(previous) = previous else {
        return (Err(CpuUsage::WarmingUp), current);
    };
    let elapsed = match current.at.checked_sub(previous.at) {
        None => return (unavailable, current),
        Some(Duration::ZERO) => return (unavailable, *previous),
        Some(elapsed) => elapsed,
    };
    match current.ticks.checked_sub(previous.ticks) {
        Some(ticks) => (Ok((ticks, elapsed)), current),
        None => (unavailable, current),
    }
}

/// Remembers a global identity component the CPU baselines were sampled under,
/// and reports whether this scan observed a *different* one. A component this
/// scan could not read is not a change — the processes did not move — but a
/// different boot or PID namespace numbers different process instances, whose
/// counters must never be subtracted from these.
fn identity_changed<T: Clone + PartialEq>(
    remembered: &mut Option<T>,
    observed: &Observed<T>,
) -> bool {
    let Observed::Known(value) = observed else {
        return false;
    };
    let changed = remembered.as_ref().is_some_and(|known| known != value);
    *remembered = Some(value.clone());
    changed
}

/// What a scanned root is, as far as an unprivileged scan can prove.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MountKind {
    /// Not a procfs mount: no `self` symlink. A fixture tree, whose own identity
    /// files are the only thing that can answer for it.
    Tree,
    /// The procfs this process runs under, so the kernel interfaces read through
    /// it describe the processes it lists.
    Own,
    /// A procfs mount this scan cannot prove is its own — or a root it cannot
    /// even classify. Identity read through it belongs to the reader, not to the
    /// records, and is reported unavailable rather than guessed.
    Unproven,
}

/// How one scan reaches the files of each record it reads (PX-005-G01).
///
/// A record is read twice — `stat` for its identity, name and CPU counters,
/// then `statm` for its resident memory — and a PID is only a number: by path,
/// the second read reaches whichever process holds that number *now*. Linux
/// hands a number out again only once the process that held it has been reaped.
/// An ordinary fork then gets it only when the cyclic PID allocator comes back
/// round to it, but a process with `CAP_CHECKPOINT_RESTORE` or `CAP_SYS_ADMIN`
/// over the PID namespace can claim it at once (`clone3()` with `set_tid`, Linux
/// 5.5+, or `/proc/sys/kernel/ns_last_pid`), so by path the window between two
/// back-to-back reads is a narrow but real race. A kernel procfs binds an open
/// `/proc/<pid>` directory to the process instance it was opened on (its
/// `struct pid`), so once that instance is reaped every lookup through the
/// handle fails — with `ESRCH` from `proc_pid_permission`, or `ENOENT` from
/// `proc_pident_lookup` when the task is found gone at the lookup itself (both
/// fs/proc/base.c) — and never reaches a later process under the same number.
/// The binding is the kernel procfs's own: [`record_access`] proves only that
/// the reader can name an open directory, so a tree that is not a kernel procfs
/// is read through the handle without that guarantee.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordAccess {
    /// Each record's directory is opened once, and its files are read through
    /// the reader's own `/proc/self/fd/<n>` link to that handle: `std` alone,
    /// with no `openat`.
    Pinned,
    /// Each file is opened by its path under the scanned root. Used where the
    /// reader has no procfs that names an open directory: every system but
    /// Linux, and a Linux reader without its own `/proc`.
    ByName,
}

/// One record's directory, as one scan reaches it.
struct RecordDir {
    /// Where this record's files are read from: the pinned handle's link, or the
    /// record's own path under the root.
    base: PathBuf,
    /// The handle `base` names, held until the record has been read; dropping it
    /// closes the directory. `None` when the record is read by name.
    pin: Option<File>,
    /// The record's path under the root, which test fault injection is keyed by.
    #[cfg(test)]
    record: PathBuf,
}

impl RecordDir {
    fn open(path: PathBuf, access: RecordAccess) -> io::Result<Self> {
        #[cfg(test)]
        fault::check(&path, "open")?;
        #[cfg(test)]
        let record = path.clone();
        let (base, pin) = match access {
            RecordAccess::ByName => (path, None),
            RecordAccess::Pinned => {
                let pin = open_directory(&path)?;
                (fd_link(&pin), Some(pin))
            }
        };
        Ok(Self {
            base,
            pin,
            #[cfg(test)]
            record,
        })
    }

    fn read(&self, file: &str) -> io::Result<Vec<u8>> {
        #[cfg(test)]
        fault::check(&self.record, file)?;
        read_bounded(&self.base.join(file))
    }

    /// Opens one of the record's files for a bounded reader of its own
    /// (PX-014: `cmdline`, which [`crate::command::Arguments::read`] bounds).
    fn open_file(&self, file: &str) -> io::Result<File> {
        #[cfg(test)]
        fault::check(&self.record, file)?;
        File::open(self.base.join(file))
    }

    /// The entry names of one of the record's directories (PX-019: `task`),
    /// listed through the same handle as its files.
    fn list(
        &self,
        directory: &str,
    ) -> io::Result<impl Iterator<Item = io::Result<std::ffi::OsString>>> {
        #[cfg(test)]
        fault::check(&self.record, directory)?;
        Ok(std::fs::read_dir(self.base.join(directory))?
            .map(|entry| entry.map(|entry| entry.file_name())))
    }

    /// The target of one of the record's links (PX-014: `exe`, `cwd`), read
    /// with `readlink` and never followed. The kernel's own `readlink` of
    /// these links returns at most `PATH_MAX` bytes.
    fn read_link(&self, file: &str) -> io::Result<PathBuf> {
        #[cfg(test)]
        fault::check(&self.record, file)?;
        std::fs::read_link(self.base.join(file))
    }

    /// Whether the process instance `pid` started at `start_ticks` is really
    /// gone, after its `statm` read failed as if it were. A pinned directory must
    /// still be reachable, and the record's `stat`, read again through the same
    /// directory, decides:
    ///
    /// * gone too: the instance ended;
    /// * a parsable line naming another start time: the instance ended and a
    ///   newcomer already holds its PID — which a read by name, or a tree that is
    ///   not a kernel procfs, can reach (review round 2);
    /// * the same start time: the instance is alive, and only its `statm` is
    ///   missing — a tree no kernel produces;
    /// * a line that does not parse, or any other failure: nothing is proved
    ///   either way, so the record stays published with the field unread. That
    ///   is the conservative answer: it never turns a process that may be alive
    ///   into an exit, and never claims a value for one that may not be.
    ///
    /// So a reader whose own `/proc` stopped resolving mid-scan, or a missing
    /// `statm` beside a `stat` that still reads, is never taken for an exit, and
    /// a newcomer under a reused PID never keeps an ended instance published.
    fn confirms_exit(&self, pid: u32, start_ticks: u64) -> bool {
        if !self.reachable() {
            return false;
        }
        match self.read("stat") {
            Err(error) => ended(&error),
            Ok(bytes) => {
                parse_stat(pid, &bytes).is_some_and(|again| again.start_ticks != start_ticks)
            }
        }
    }

    /// Whether the pinned directory can still be reached through the reader's
    /// own `/proc`. A kernel procfs answers that for a reaped process too: the
    /// link resolves and only lookups beneath it fail. By name there is no link
    /// to lose.
    fn reachable(&self) -> bool {
        self.pin.is_none() || std::fs::metadata(&self.base).is_ok()
    }
}

/// One-shot reader over a `/proc`-shaped directory tree.
#[derive(Debug, Clone)]
pub struct ProcFsSource {
    root: PathBuf,
    source: SourceId,
    status: String,
    record_limit: usize,
    /// Bound on the identities either ledger of one scan may name.
    uncertain_limit: usize,
    /// Whether the root names one fixed tree for the life of this source. A
    /// relative root that could not be anchored does not, and is never scanned.
    anchored: bool,
    /// The clock CPU intervals are measured on.
    clock: Arc<dyn MonotonicClock>,
    /// One CPU baseline per record the previous scan published, keyed by PID and
    /// creation token. Rebuilt on every scan from that scan's records, so it is
    /// bounded by the record bound and forgets every process that ended.
    cpu_baselines: HashMap<(u32, u64), CpuBaseline>,
    /// The boot the baselines were sampled under, as last observed.
    cpu_boot: Option<BootId>,
    /// The PID namespace the baselines were sampled under, as last observed.
    cpu_namespace: Option<PidNamespaceId>,
    /// The host's CPU counters at the last read of the root's `stat` (PX-007),
    /// if that read succeeded; discarded when the boot changes or a read fails.
    system_baseline: Option<SystemCpuCounters>,
    /// The clock that stamps each sample's time (PX-007).
    wall_clock: Arc<dyn WallClock>,
    /// Whose processes "my processes" means and how owner UIDs are named
    /// (PX-012): this host's daemon account and user database for the live
    /// source, and nothing for any other tree, whose UIDs this host's database
    /// may not name.
    accounts: Accounts,
    /// Whether scans read user threads (PX-019): only while the view shows
    /// them.
    collect_threads: bool,
    /// Whether this source can read per-thread records at all (PX-019): a
    /// tree given to [`Self::with_root`] states its own `task` directories,
    /// and the host's own `/proc` has them only on Linux. Elsewhere the host
    /// has no per-thread procfs, and threads are a capability limitation.
    threads_supported: bool,
    /// Bound on the thread records one scan reads (PX-019).
    thread_limit: usize,
    /// One CPU baseline per thread instance the previous scan published
    /// (PX-019), keyed by its process instance and its own TID and start time.
    /// Rebuilt on every scan that reads threads, so it is bounded by the
    /// thread bound and forgets every thread that ended.
    thread_baselines: HashMap<ThreadInstance, CpuBaseline>,
    /// The sysfs directory that lists the huge-page pools (PX-054): the
    /// kernel's own for the live source, and none for any other tree, whose
    /// `meminfo` then states its default-size pool alone.
    huge_pages_root: Option<PathBuf>,
    /// The sysfs directory that lists every block device by name (PX-055):
    /// the kernel's own for the live source, and none for any other tree,
    /// whose devices then have no known stacking.
    block_root: Option<PathBuf>,
    /// One baseline per block device of the last successful read of
    /// `diskstats` (PX-055), or `None` when there was none: the first read,
    /// or the read after one that failed, warms up. Bounded by
    /// [`crate::source::MAX_DISK_DEVICES`] and rebuilt by every read.
    disk_baselines: Option<diskio::Baselines>,
    /// The sysfs directory that lists every network interface by name
    /// (PX-056): the kernel's own for the live source, and none for any
    /// other tree, whose interfaces then have no known kind.
    net_root: Option<PathBuf>,
    /// One baseline per interface of the last successful read of
    /// `/proc/net/dev` (PX-056), or `None` when there was none. Bounded by
    /// [`MAX_NET_INTERFACES`] and rebuilt by every read.
    net_baselines: Option<netio::Baselines>,
}

/// A thread instance, for its CPU baseline (PX-019): the process's PID and
/// start time, then the thread's TID and start time.
type ThreadInstance = (u32, u64, u32, u64);

impl ProcFsSource {
    /// Reads the host's real process filesystem. Only this constructor may
    /// describe its data as live.
    pub fn live() -> Self {
        Self {
            // Only a Linux host's own `/proc` has per-thread records (PX-019).
            threads_supported: cfg!(target_os = "linux"),
            // The live host's own pools, every page size (PX-054).
            huge_pages_root: Some(PathBuf::from(DEFAULT_HUGE_PAGES_ROOT)),
            // The live host's own block devices (PX-055).
            block_root: Some(PathBuf::from(DEFAULT_BLOCK_ROOT)),
            // The live host's own network interfaces (PX-056).
            net_root: Some(PathBuf::from(DEFAULT_NET_ROOT)),
            ..Self::rooted(
                PathBuf::from(DEFAULT_PROC_ROOT),
                LIVE_STATUS_TEXT.to_string(),
            )
        }
        .with_accounts(Accounts::system())
    }

    /// Reads a `/proc`-shaped tree. The root is part of the source identity, so
    /// records from different roots can never alias.
    ///
    /// The status describes what was read and from where, and claims neither
    /// liveness nor synthesis. A path cannot tell the two apart: `/host/proc` is
    /// a bind mount of a real process filesystem, and calling its rows a fixture
    /// would label live host processes as synthetic — the same defect as the
    /// reverse, in the other direction.
    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        // A relative root is anchored here, not at scan time. The scan happens
        // later and the process may have changed directory in between, which
        // would silently point the same source — same `SourceId`, same status
        // line — at a different tree, and make records from two trees compare
        // as one. Anchoring is textual on purpose: it does not resolve symlinks
        // or require the root to exist, because a missing root must still scan
        // and report itself unreadable rather than fail construction.
        let given = root.into();
        let Some(root) = anchor_root(&given, std::env::current_dir().ok().as_deref()) else {
            // The working directory is gone, so a relative root names no fixed
            // tree: it would follow the next `chdir` while keeping one identity.
            // The source is constructed — callers get a source, not a panic — but
            // it scans nothing and says why, rather than emitting records whose
            // identity it cannot stand behind.
            return Self {
                root: given.clone(),
                source: SourceId(format!("procfs-unanchored:{}", given.display())),
                status: format!(
                    "Read-only · Process filesystem snapshot unavailable: {} cannot be anchored to a working directory",
                    given.display()
                ),
                record_limit: MAX_RECORDS,
                uncertain_limit: MAX_UNCERTAIN_PIDS,
                anchored: false,
                clock: Arc::new(SystemMonotonicClock::default()),
                cpu_baselines: HashMap::new(),
                cpu_boot: None,
                cpu_namespace: None,
                system_baseline: None,
                wall_clock: Arc::new(SystemWallClock),
                accounts: Accounts::not_provided(),
                collect_threads: false,
                threads_supported: true,
                thread_limit: MAX_THREAD_RECORDS,
                thread_baselines: HashMap::new(),
                huge_pages_root: None,
                block_root: None,
                disk_baselines: None,
                net_root: None,
                net_baselines: None,
            };
        };
        let status = format!(
            "Read-only · Process filesystem snapshot: {}",
            root.display()
        );
        Self::rooted(root, status)
    }

    fn rooted(root: PathBuf, status: String) -> Self {
        let source = source_id_for(&root);
        Self {
            root,
            source,
            status,
            record_limit: MAX_RECORDS,
            uncertain_limit: MAX_UNCERTAIN_PIDS,
            anchored: true,
            clock: Arc::new(SystemMonotonicClock::default()),
            cpu_baselines: HashMap::new(),
            cpu_boot: None,
            cpu_namespace: None,
            system_baseline: None,
            wall_clock: Arc::new(SystemWallClock),
            accounts: Accounts::not_provided(),
            collect_threads: false,
            threads_supported: true,
            thread_limit: MAX_THREAD_RECORDS,
            thread_baselines: HashMap::new(),
            huge_pages_root: None,
            block_root: None,
            disk_baselines: None,
            net_root: None,
            net_baselines: None,
        }
    }

    /// Reads each network interface's kind and identity from `root`, a
    /// directory shaped like the kernel's `/sys/class/net` (PX-056): one
    /// entry per interface name, each leading to the interface's sysfs
    /// directory. Without one, no interface's kind is known, the host
    /// network total is unavailable, and interfaces are known by name alone.
    #[must_use]
    pub fn with_net_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.net_root = Some(root.into());
        self
    }

    /// Reads each block device's stacking from `root`, a directory shaped
    /// like the kernel's `/sys/class/block` (PX-055): one entry per device
    /// name, each leading to the device's sysfs directory. Without one, no
    /// device's stacking is known and the host disk total is unavailable.
    #[must_use]
    pub fn with_block_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.block_root = Some(root.into());
        self
    }

    /// Reads the huge-page pools from `root`, a directory shaped like the
    /// kernel's `/sys/kernel/mm/hugepages` (PX-054): one
    /// `hugepages-<size>kB` directory per page size. Without one, a tree's
    /// `meminfo` states its default-size pool alone.
    #[must_use]
    pub fn with_huge_pages_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.huge_pages_root = Some(root.into());
        self
    }

    /// States whose processes "my processes" means for this tree's records,
    /// and how their owner UIDs are named (PX-012).
    #[must_use]
    pub fn with_accounts(mut self, accounts: Accounts) -> Self {
        self.accounts = accounts;
        self
    }

    /// Measures CPU intervals on `clock` instead of the system's monotonic
    /// clock. Baselines already taken were measured on the old clock and are
    /// discarded, so no interval spans two clocks.
    pub fn with_clock(mut self, clock: Arc<dyn MonotonicClock>) -> Self {
        self.clock = clock;
        self.cpu_baselines.clear();
        // Disk rates are measured on the same clock (PX-055), and so are
        // network rates (PX-056).
        self.disk_baselines = None;
        self.net_baselines = None;
        self
    }

    /// Stamps each sample with `clock`'s time instead of the system's wall
    /// clock (PX-007). Intervals are never measured on it.
    pub fn with_wall_clock(mut self, clock: Arc<dyn WallClock>) -> Self {
        self.wall_clock = clock;
        self
    }

    /// How many CPU baselines this source is holding for the next scan.
    pub fn cpu_baselines(&self) -> usize {
        self.cpu_baselines.len()
    }

    /// Bounds how many records one scan publishes. Entries beyond the bound are
    /// reported as capped rather than unreadable, and the scan is not complete.
    pub fn with_record_limit(mut self, limit: usize) -> Self {
        self.record_limit = limit;
        self
    }

    /// Bounds how many thread records one scan reads (PX-019). The processes
    /// whose threads the bound leaves unread are named, not counted as
    /// unreadable.
    pub fn with_thread_limit(mut self, limit: usize) -> Self {
        self.thread_limit = limit;
        self
    }

    /// How many thread CPU baselines this source is holding for the next scan
    /// (PX-019).
    pub fn thread_baselines(&self) -> usize {
        self.thread_baselines.len()
    }

    /// What a scan that read no record says about threads (PX-019): nothing
    /// was read, and no process's threads can be named, so every earlier
    /// thread row is kept.
    fn threads_unread(&self) -> ThreadScan {
        if !self.threads_supported {
            return ThreadScan::NotProvided;
        }
        if !self.collect_threads {
            return ThreadScan::NotRequested;
        }
        let mut read = ThreadRecords::with_limit(0);
        read.unreadable.mark_unenumerable();
        ThreadScan::Read(read)
    }

    /// Bounds how many identities one scan may name in each of its two ledgers.
    /// A scan that would have to name more reports itself unenumerable, which
    /// keeps every absent row; see [`MAX_UNCERTAIN_PIDS`] for why the default is
    /// what it is.
    pub fn with_uncertain_limit(mut self, limit: usize) -> Self {
        self.uncertain_limit = limit;
        self
    }

    pub fn source_id(&self) -> &SourceId {
        &self.source
    }

    /// The page size this scan converts resident page counts with, read from the
    /// scanned mount's own `self/auxv` ([`AT_PAGESZ`]).
    ///
    /// Read through the scanned root rather than from the real `/proc`, for the
    /// same reason the identity files are: a source is whatever its root says it
    /// is. A fixture tree states its own page size and is therefore deterministic
    /// on any host, and a scan of a tree that states none reports the metric
    /// unread instead of attributing this machine's page size to records that
    /// were never measured on it.
    fn page_size(&self) -> Observed<u64> {
        self.auxv_entry(parse_page_size)
    }

    /// The clock-tick rate `utime` and `stime` are counted in, read from the
    /// scanned mount's own `self/auxv` ([`AT_CLKTCK`]) for the same reasons as
    /// [`Self::page_size`]: a fixture states its own, and a mount that states
    /// none publishes no CPU value instead of borrowing this machine's rate.
    fn clock_ticks(&self) -> Observed<u64> {
        self.auxv_entry(parse_clock_ticks)
    }

    fn auxv_entry(&self, parse: fn(&[u8]) -> Option<u64>) -> Observed<u64> {
        read_auxv_entry(&self.root, parse)
    }

    /// The on-demand detail reader over this source's own tree (PX-013): it
    /// reads only keys this source minted.
    pub fn details_reader(&self) -> ProcFsDetails {
        ProcFsDetails {
            root: self.root.clone(),
            source: self.source.clone(),
            anchored: self.anchored,
        }
    }

    fn identity<T>(
        &self,
        relative: &str,
        scope: IssueScope,
        issues: &mut Vec<EnumerationIssue>,
        wrap: impl FnOnce(String) -> T,
    ) -> Observed<T> {
        match read_bounded(&self.root.join(relative)) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes).trim().to_string();
                if text.is_empty() {
                    record_issue(issues, || EnumerationIssue {
                        scope,
                        reason: MissingReason::Unavailable,
                        detail: format!("{relative} is empty"),
                    });
                    Observed::Missing(MissingReason::Unavailable)
                } else {
                    Observed::Known(wrap(text))
                }
            }
            Err(error) => {
                let reason = reason_for(&error);
                record_issue(issues, || EnumerationIssue {
                    scope,
                    reason,
                    detail: format!("{relative}: {error}"),
                });
                Observed::Missing(reason)
            }
        }
    }

    /// The PID namespace the scanned records are numbered in.
    ///
    /// `self/ns/pid` always names the *reader's* active namespace, which is the
    /// right answer only when the mount numbers PIDs the way this process is
    /// numbered. A host `/proc` bind-mounted into a container breaks exactly
    /// that: the numeric directories are scoped to the mount's namespace while
    /// the link resolves to the container's, so every key would be stamped with
    /// a namespace its PIDs do not belong to.
    ///
    /// The mount's own namespace init answers it directly when this scan may
    /// read it: `<root>/1` is the task *that mount* numbers 1, so its `ns/pid`
    /// link names the namespace the enumerated PIDs are numbered in, whatever
    /// namespace the reader is in. Reading another task's `ns/` link needs
    /// ptrace access, so an unprivileged scan of a host `/proc` normally cannot,
    /// and falls back to the reader's own link — but only with both proofs that
    /// it describes these records:
    ///
    /// * `<root>/self` names *this* process's own PID. A nested PID namespace
    ///   that inherited an outer `/proc` (`unshare --pid --fork` with no
    ///   remount) fails here: the mount still numbers this process by its outer
    ///   PID while `self/ns/pid` names the inner namespace.
    /// * `<root>/self` and `/proc/self` are the same device and inode, so the
    ///   mount is the procfs this process runs under. A procfs superblock
    ///   belongs to exactly one PID namespace; a bind-mounted host `/proc`
    ///   fails here even when the two numberings happen to agree.
    ///
    /// Failing either, the namespace is reported unavailable rather than
    /// guessed: an unknown identity component fails explicitly instead of
    /// degrading silently. A fixture tree has no `self` symlink and is not a
    /// procfs mount, so its own identity files answer for it.
    /// What the scanned root is, as far as this scan can prove. Every kernel
    /// interface reached *through* a procfs mount — `self/ns/pid`,
    /// `sys/kernel/hostname` — answers for the reader's namespaces, not the
    /// mount's, so the answer is only this mount's identity when the mount is
    /// the procfs this process runs under.
    fn mount_kind(&self) -> MountKind {
        let scanned_self = self.root.join("self");
        // A real procfs mount always has `self` as a symlink; a tree that does
        // not is not a procfs mount and answers from its own identity files.
        // `Path::is_symlink` would fold "cannot tell" into that second case, so
        // the file type is read explicitly and an error counts as unproven.
        let Ok(kind) = std::fs::symlink_metadata(&scanned_self).map(|data| data.file_type()) else {
            return MountKind::Unproven;
        };
        if !kind.is_symlink() {
            return MountKind::Tree;
        }
        let own_self = Path::new(DEFAULT_PROC_ROOT).join("self");
        let numbers_this_process = std::fs::read_link(&scanned_self)
            .ok()
            .and_then(|target| parse_pid(target.as_os_str().as_encoded_bytes()))
            == Some(std::process::id());
        let own_procfs = match (
            std::fs::metadata(&scanned_self),
            std::fs::metadata(&own_self),
        ) {
            (Ok(scanned), Ok(own)) => scanned.dev() == own.dev() && scanned.ino() == own.ino(),
            _ => false,
        };
        if readers_namespace_describes(numbers_this_process, own_procfs) {
            MountKind::Own
        } else {
            MountKind::Unproven
        }
    }

    fn pid_namespace(
        &self,
        mount: MountKind,
        issues: &mut Vec<EnumerationIssue>,
    ) -> Observed<PidNamespaceId> {
        if let Some(inode) = std::fs::read_link(self.root.join("1/ns/pid"))
            .ok()
            .and_then(|target| parse_namespace(&target.to_string_lossy()))
        {
            return Observed::Known(PidNamespaceId(inode));
        }
        if mount == MountKind::Unproven {
            record_issue(issues, || EnumerationIssue {
                scope: IssueScope::PidNamespace,
                reason: MissingReason::Unavailable,
                detail: format!(
                    "{} numbers its records in a PID namespace this scan cannot prove is its own",
                    self.root.display()
                ),
            });
            return Observed::Missing(MissingReason::Unavailable);
        }
        let path = self.root.join("self/ns/pid");
        match std::fs::read_link(&path) {
            Ok(target) => match parse_namespace(&target.to_string_lossy()) {
                Some(inode) => Observed::Known(PidNamespaceId(inode)),
                None => {
                    record_issue(issues, || EnumerationIssue {
                        scope: IssueScope::PidNamespace,
                        reason: MissingReason::Unavailable,
                        detail: "self/ns/pid is not a pid:[inode] link".into(),
                    });
                    Observed::Missing(MissingReason::Unavailable)
                }
            },
            Err(error) => {
                let reason = reason_for(&error);
                record_issue(issues, || EnumerationIssue {
                    scope: IssueScope::PidNamespace,
                    reason,
                    detail: format!("self/ns/pid: {error}"),
                });
                Observed::Missing(reason)
            }
        }
    }
}

impl ProcessSource for ProcFsSource {
    fn status_text(&self) -> &str {
        &self.status
    }

    fn accounts(&self) -> Accounts {
        self.accounts.clone()
    }

    fn details(&self) -> Option<Arc<dyn DetailSource>> {
        Some(Arc::new(self.details_reader()))
    }

    fn collect_threads(&mut self, on: bool) {
        self.collect_threads = on;
        if !on {
            self.thread_baselines.clear();
        }
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let sampled_at = SnapshotTime(self.wall_clock.now());
        let mut issues = Vec::new();
        if !self.anchored {
            // No fixed tree to scan: an empty list here is explicitly not an
            // authoritative "no processes", and no record is emitted under an
            // identity that could name a different tree a moment later.
            issues.push(EnumerationIssue {
                scope: IssueScope::Root,
                reason: MissingReason::Unavailable,
                detail: format!(
                    "{} is relative and could not be anchored to a working directory",
                    self.root.display()
                ),
            });
            return ProcessSnapshot {
                source: self.source.clone(),
                sampled_at,
                records: Vec::new(),
                vanished: 0,
                threads: self.threads_unread(),
                capped: CappedRecords::none(),
                // Nothing was enumerated at all: no absence can be attributed.
                completeness: Completeness::from_scan(SkippedRecords::unenumerable(), issues),
                // And no system file was read through a root that names no tree.
                system: SystemSample::missing(FigureGap::Unread(MissingReason::Unavailable)),
            };
        }
        // The unpublished records are named as the scan leaves them out, so the
        // uncertain set never depends on how many explanations were retained.
        // A record this scan reads and cannot use is bounded by the scan's own
        // record bound as well as by the ceiling: it could not have skipped more
        // records than it would have published. An entry beyond the record bound
        // is bounded by the ceiling alone, because by construction there are as
        // many of those as the host has PIDs past that bound.
        let mut skipped = SkippedRecords::with_limit(self.record_limit.min(self.uncertain_limit));
        let mut vanished = 0usize;
        let mut capped = CappedRecords::with_limit(self.uncertain_limit);
        let mount = self.mount_kind();
        // `sys/kernel/hostname` is a sysctl: the kernel answers it from the
        // *reader's* UTS namespace, whatever mount it is read through. Two
        // containers scanning one bind-mounted host `/proc` would otherwise
        // stamp the same processes with two different host identities, and one
        // of them with a hostname belonging to no process in the list.
        let host = match host_label(mount, uts_namespace_tag()) {
            HostLabel::Plain => self.identity(
                "sys/kernel/hostname",
                IssueScope::HostIdentity,
                &mut issues,
                HostId,
            ),
            HostLabel::Qualified(tag) => self.identity(
                "sys/kernel/hostname",
                IssueScope::HostIdentity,
                &mut issues,
                |text| HostId(format!("{text}@{tag}")),
            ),
            HostLabel::Unidentifiable(why) => {
                record_issue(&mut issues, || EnumerationIssue {
                    scope: IssueScope::HostIdentity,
                    reason: MissingReason::Unavailable,
                    detail: format!("{}: {why}", self.root.display()),
                });
                Observed::Missing(MissingReason::Unavailable)
            }
        };
        // The boot identity is not gated the same way: `random/boot_id` is one
        // value per running kernel, not per namespace, so every procfs mount on
        // this machine answers it identically.
        let boot = self.identity(
            "sys/kernel/random/boot_id",
            IssueScope::BootIdentity,
            &mut issues,
            BootId,
        );
        let pid_namespace = self.pid_namespace(mount, &mut issues);
        // Read once per scan, not once per record: the page size is a property of
        // the kernel behind the scanned mount, and every record's page count is
        // in those pages. A mount that cannot state it publishes every resident
        // value as unread (see [`resident_bytes`]) — visibly, in every row —
        // rather than degrading `Completeness`, which is about whether the record
        // *list* is authoritative, not about one field of a record.
        let page_size = self.page_size();
        // Likewise the tick rate the CPU counters are in.
        let ticks_per_second = self.clock_ticks();
        // Whether each record's two reads go through one pinned directory is a
        // property of this reader, decided once per scan (see [`RecordAccess`]).
        let access = record_access(&self.root);
        // Baselines taken under another boot or PID namespace count other
        // process instances; none of them may be subtracted from this scan's.
        // Both components are checked, so neither short-circuits the other's
        // remembered value.
        let boot_changed = identity_changed(&mut self.cpu_boot, &boot);
        let namespace_changed = identity_changed(&mut self.cpu_namespace, &pid_namespace);
        if boot_changed || namespace_changed {
            self.cpu_baselines.clear();
            // Thread baselines are keyed by the same numbers (PX-019).
            self.thread_baselines.clear();
        }
        // The host's own counters restart with its boot, and a PID namespace
        // numbers processes, not CPUs (PX-007).
        if boot_changed {
            self.system_baseline = None;
        }
        // The system-wide figures, each from its own file under the root. Read
        // before the listing, so a scan whose listing fails still carries them
        // and keeps the CPU baseline current; only a scan whose list was read
        // publishes them (`crate::summary`).
        let system = self.system_sample();
        // The CPU interval is measured per record, not per scan: each record's
        // instant is taken on the monotonic clock the moment its own `stat`
        // read returns (below). A scan reads records one after another, and a
        // slow read — a stalled file, a host with tens of thousands of entries
        // — would otherwise divide one process's read-to-read counter delta by
        // a scan-start-to-scan-start interval it was never measured over.
        let mut baselines = HashMap::with_capacity(self.cpu_baselines.len());
        let mut records = Vec::new();
        // User threads (PX-019), read only while asked for, under their own
        // bound and with their own baselines.
        let mut threads = (self.collect_threads && self.threads_supported)
            .then(|| ThreadRecords::with_limit(self.uncertain_limit));
        let mut thread_baselines = HashMap::new();
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) => {
                // The whole scan failed: an empty list here is explicitly not
                // an authoritative "no processes" answer, and the records it
                // hides were never read, so none of them can be named. It read
                // no counter either, so the baselines are left exactly as they
                // were: the next good scan measures across this one.
                skipped.mark_unenumerable();
                record_issue(&mut issues, || EnumerationIssue {
                    scope: IssueScope::Root,
                    reason: reason_for(&error),
                    detail: format!("{}: {error}", self.root.display()),
                });
                return ProcessSnapshot {
                    source: self.source.clone(),
                    sampled_at,
                    records,
                    vanished,
                    threads: self.threads_unread(),
                    capped,
                    completeness: Completeness::from_scan(skipped, issues),
                    system,
                };
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    // The entry itself could not be examined, so this record has
                    // no PID to name and its absence cannot be attributed.
                    skipped.unnamed();
                    record_issue(&mut issues, || EnumerationIssue {
                        scope: IssueScope::Entry,
                        reason: reason_for(&error),
                        detail: format!("directory entry: {error}"),
                    });
                    continue;
                }
            };
            let name = entry.file_name();
            // Non-numeric entries are kernel state, not processes; skipping them
            // is not a degradation.
            let Some(pid) = parse_pid(name.as_encoded_bytes()) else {
                continue;
            };
            if records.len() >= self.record_limit {
                // This entry was never read: it is omitted by the collector's own
                // bound, not because anything denied or hid it. Counting it as
                // skipped would publish a read failure that never happened.
                //
                // The bound stopped the read, not the listing, and the listing
                // already named this record: its PID is recorded so its absence
                // from the published rows stays attributable, and a host larger
                // than the record bound does not make every scan keep every
                // absent row (PX-004).
                capped.record(pid);
                if capped.count() == 1 {
                    let limit = self.record_limit;
                    record_issue(&mut issues, || EnumerationIssue {
                        scope: IssueScope::Limit,
                        reason: MissingReason::Unavailable,
                        detail: format!("record limit {limit} reached"),
                    });
                }
                continue;
            }
            // Both of this record's reads go through one directory, pinned where
            // this reader can pin it (see [`RecordAccess`]).
            let directory = match RecordDir::open(self.root.join(&name), access) {
                Ok(directory) => directory,
                // Gone before its directory could be pinned: the same churn as a
                // `stat` that is already gone, below.
                Err(error) if ended(&error) => {
                    vanished += 1;
                    continue;
                }
                Err(error) => {
                    skipped.record(pid);
                    record_issue(&mut issues, || EnumerationIssue {
                        scope: IssueScope::Process(pid),
                        reason: reason_for(&error),
                        detail: format!("{pid}: {error}"),
                    });
                    continue;
                }
            };
            match directory.read("stat") {
                // The process exited between listing the root and reading it.
                // Nothing was inaccessible: the record no longer exists at sample
                // time, which is ordinary churn on any busy host, so it is
                // counted apart and does not degrade the scan.
                Err(error) if ended(&error) => {
                    vanished += 1;
                }
                // One unreadable record is skipped with a reason; it never fails
                // the snapshot (PX-003).
                Err(error) => {
                    skipped.record(pid);
                    record_issue(&mut issues, || EnumerationIssue {
                        scope: IssueScope::Process(pid),
                        reason: reason_for(&error),
                        detail: format!("{pid}/stat: {error}"),
                    });
                }
                // The instant is read before parsing, immediately after the
                // counters were read, so it brackets exactly this record's read.
                Ok(bytes) => match (self.clock.now(), parse_stat(pid, &bytes)) {
                    (_, None) => {
                        skipped.record(pid);
                        record_issue(&mut issues, || EnumerationIssue {
                            scope: IssueScope::Process(pid),
                            reason: MissingReason::Unavailable,
                            detail: format!("{pid}/stat is not parsable for this PID"),
                        });
                    }
                    (read_at, Some(stat)) => {
                        // Resident memory is read second, from the same
                        // directory: `statm`'s `resident`, which the kernel sums
                        // exactly from Linux 6.16, where `stat` field 24 stays
                        // approximate on every kernel since 6.2 (PX-005-G01).
                        let resident_pages = match directory.read("statm") {
                            // The process ended between its own two reads, so it
                            // no longer exists at sample time — exactly like one
                            // whose `stat` was already gone. It is counted as
                            // vanished, never published with half a sample, and
                            // no counter baseline is kept for it. The exit is
                            // confirmed first: a `statm` that is gone while the
                            // record's `stat` still reads is an unread field.
                            Err(error)
                                if ended(&error)
                                    && directory.confirms_exit(pid, stat.start_ticks) =>
                            {
                                vanished += 1;
                                continue;
                            }
                            // Refused, gone without the process, or failed for
                            // another reason: this one field is unread, with that
                            // reason, and the record is still published (PX-005).
                            Err(error) => Observed::Missing(reason_for(&error)),
                            Ok(bytes) => match parse_statm_resident(&bytes) {
                                Some(pages) => Observed::Known(pages),
                                None => Observed::Missing(MissingReason::Unavailable),
                            },
                        };
                        // The owner is read third, from the same directory
                        // again (PX-012): the effective UID on `status`'s
                        // `Uid:` line. Through the pinned handle a recycled PID
                        // cannot lend its owner to the instance `stat`
                        // identified. The directory's own owner is not used:
                        // the kernel reports a non-dumpable process's directory
                        // as root's, which would attribute it to UID 0.
                        let owner = match directory.read("status") {
                            // Ended between its reads, exactly like a `statm`
                            // that is gone with its process.
                            Err(error)
                                if ended(&error)
                                    && directory.confirms_exit(pid, stat.start_ticks) =>
                            {
                                vanished += 1;
                                continue;
                            }
                            // Refused or unreadable: the owner is unread, never
                            // UID 0, and the record is still published.
                            Err(error) => Observed::Missing(reason_for(&error)),
                            Ok(bytes) => match parse_status_uid(&bytes) {
                                Some(uid) => Observed::Known(uid),
                                None => Observed::Missing(MissingReason::Unavailable),
                            },
                        };
                        // The instance is the PID *and* its creation token: a
                        // reused PID is a different key, so it warms up instead
                        // of inheriting the counters of the process it replaced.
                        let instance = (pid, stat.start_ticks);
                        let cpu = match stat.cpu_ticks {
                            Some(ticks) => {
                                let (usage, keep) = sample_cpu(
                                    self.cpu_baselines.get(&instance),
                                    CpuBaseline { ticks, at: read_at },
                                    &ticks_per_second,
                                );
                                baselines.insert(instance, keep);
                                usage
                            }
                            // No counter, no baseline: the next readable sample
                            // of this instance warms up again.
                            None => CpuUsage::Missing(MissingReason::Unavailable),
                        };
                        // A kernel thread says so in its flags; a user
                        // process carries the thread count of the same line
                        // (PX-019).
                        let kind = match stat.flags {
                            Observed::Known(flags) if flags & PF_KTHREAD != 0 => {
                                Observed::Known(TaskKind::KernelThread)
                            }
                            Observed::Known(_) => Observed::Known(TaskKind::Process {
                                threads: stat.threads.clone(),
                            }),
                            Observed::Missing(reason) => Observed::Missing(reason),
                        };
                        let record = ProcessRecord {
                            // From the same `stat` read as the identity
                            // (PX-092-G01).
                            state: stat.state.clone(),
                            kind,
                            // The parent and the start time come from the
                            // same `stat` read as the identity (PX-018), so
                            // a recycled PID never lends its parent to the
                            // instance this record names.
                            lineage: Lineage {
                                parent: stat.parent.clone(),
                                started: Observed::Known(stat.start_ticks),
                            },
                            owner,
                            key: ProcessKey {
                                source: self.source.clone(),
                                host: host.clone(),
                                boot: boot.clone(),
                                pid_namespace: pid_namespace.clone(),
                                pid: Observed::Known(pid),
                                creation: CreationToken::LinuxBootTicks(stat.start_ticks),
                                thread: None,
                            },
                            display_name: stat.display_name.clone(),
                            resident: resident_bytes(resident_pages, &page_size),
                            cpu,
                        };
                        // A kernel thread is its own one task; any other
                        // record's threads are listed through the same
                        // handle (PX-019).
                        if let Some(read) = threads.as_mut() {
                            if record.kind != Observed::Known(TaskKind::KernelThread) {
                                read_threads(
                                    &directory,
                                    &record,
                                    stat.start_ticks,
                                    &ThreadReader {
                                        limit: self.thread_limit,
                                        clock: self.clock.as_ref(),
                                        ticks_per_second: &ticks_per_second,
                                        previous: &self.thread_baselines,
                                    },
                                    &mut thread_baselines,
                                    read,
                                );
                            }
                        }
                        records.push(record);
                    }
                },
            }
        }
        // Directory order is not meaningful; publish a stable ascending order.
        records.sort_by_key(|record| match record.key.pid {
            Observed::Known(pid) => pid,
            Observed::Missing(_) => u32::MAX,
        });
        // Only what this scan published is kept for the next one, so the map is
        // bounded by the record bound and a process that ended is forgotten.
        self.cpu_baselines = baselines;
        let threads = match threads {
            Some(mut read) => {
                // Grouped by process in the records' order, ascending TID
                // within each, as the projection expects.
                let order: HashMap<u32, usize> = records
                    .iter()
                    .enumerate()
                    .filter_map(|(index, record)| match record.key.pid {
                        Observed::Known(pid) => Some((pid, index)),
                        Observed::Missing(_) => None,
                    })
                    .collect();
                read.records.sort_by_key(|thread| {
                    let pid = match thread.key.pid {
                        Observed::Known(pid) => pid,
                        Observed::Missing(_) => u32::MAX,
                    };
                    let tid = thread.key.thread.as_ref().map_or(u32::MAX, |t| t.tid);
                    (order.get(&pid).copied().unwrap_or(usize::MAX), tid)
                });
                self.thread_baselines = thread_baselines;
                ThreadScan::Read(read)
            }
            None if !self.threads_supported => ThreadScan::NotProvided,
            None => ThreadScan::NotRequested,
        };
        ProcessSnapshot {
            source: self.source.clone(),
            sampled_at,
            records,
            vanished,
            threads,
            capped,
            completeness: Completeness::from_scan(skipped, issues),
            system,
        }
    }
}

impl ProcFsSource {
    /// The system-wide figures under the scanned root (PX-007): overall CPU from
    /// `stat`, memory and swap from `meminfo`, `uptime` and `loadavg`. Each file
    /// is read on its own and any of them can be missing while the others are
    /// published; none of them degrades [`Completeness`], which is about the
    /// record list.
    ///
    /// Overall CPU is always measured between two consecutive successful reads
    /// of `stat`. A read that fails, or reads no counter, discards the baseline,
    /// so the next readable read warms up: measuring from a read before the
    /// failure would publish the average of a whole outage as the current figure.
    fn system_sample(&mut self) -> SystemSample {
        let unread = |error: io::Error| FigureGap::Unread(reason_for(&error));
        let cpu = match read_stat_cpu(&self.root.join("stat")) {
            Ok(Some(current)) => {
                let (cpu, keep) = system_cpu_since(self.system_baseline.as_ref(), current);
                self.system_baseline = Some(keep);
                cpu
            }
            Ok(None) => {
                self.system_baseline = None;
                SystemCpu::Missing(FigureGap::Unusable)
            }
            Err(error) => {
                self.system_baseline = None;
                SystemCpu::Missing(unread(error))
            }
        };
        // One read of `meminfo` states memory, swap and the memory detail
        // (PX-054), so the three describe the same instant.
        let meminfo = read_bounded(&self.root.join("meminfo")).map_err(unread);
        let (memory, swap, memory_detail) = match &meminfo {
            Ok(meminfo) => (
                parse_memory(meminfo),
                parse_swap(meminfo),
                parse_memory_detail(meminfo),
            ),
            Err(gap) => (Err(*gap), Err(*gap), Err((*gap).into())),
        };
        // The default-size pool `meminfo` states, for a source with no pool
        // directory, or whose kernel has none.
        let default_pool = || match &meminfo {
            Ok(meminfo) => parse_meminfo_huge_pages(meminfo),
            Err(gap) => Err(*gap),
        };
        let huge_pages = match &self.huge_pages_root {
            Some(root) => match read_huge_page_pools(root) {
                Ok(pools) => pools,
                Err(error) if error.kind() == io::ErrorKind::NotFound => default_pool(),
                Err(error) => Err(unread(error)),
            },
            None => default_pool(),
        };
        let uptime = read_bounded(&self.root.join("uptime"))
            .map_err(unread)
            .and_then(|bytes| parse_uptime(&bytes).ok_or(FigureGap::Unusable));
        let load = read_bounded(&self.root.join("loadavg"))
            .map_err(unread)
            .and_then(|bytes| parse_loadavg(&bytes).ok_or(FigureGap::Unusable));
        let disks = self.disk_activity();
        let network = self.net_activity();
        SystemSample {
            cpu,
            memory,
            swap,
            uptime,
            load,
            memory_detail,
            huge_pages,
            disks,
            network,
        }
    }

    /// Network interface activity (PX-056): the first [`MAX_NET_INTERFACES`]
    /// interface lines of the root's `net/dev`, each interface's kind and
    /// identity from the net root, whether that directory lists the same
    /// interfaces, and each interface's rate since the last successful
    /// read. Passive: files are read, nothing is written, no socket is
    /// opened and no packet is captured or sent. A read that fails, or that
    /// holds a line no kernel writes, discards every baseline, so the next
    /// readable read warms up rather than averaging an outage.
    fn net_activity(&mut self) -> NetFigure {
        let read = read_up_to(&self.root.join("net").join("dev"), MAX_NETDEV_BYTES);
        let parsed = match read {
            Ok((bytes, truncated)) => parse_netdev(&bytes, truncated),
            Err(error) => {
                self.net_baselines = None;
                return Err(FigureGap::Unread(reason_for(&error)).into());
            }
        };
        let parsed = match parsed {
            Ok(parsed) => parsed,
            Err(fault) => {
                self.net_baselines = None;
                return Err(NetDevGap {
                    gap: FigureGap::Unusable,
                    fault: Some(fault),
                });
            }
        };
        // The instant the counters were read, for every interface's interval.
        let now = self.clock.now();
        let (topologies, _) = read_net_topologies(self.net_root.as_deref(), &parsed.interfaces);
        let sysfs = match &self.net_root {
            // Interfaces past the read bound are in sysfs too: only a
            // complete read can be compared with it.
            Some(_) if parsed.not_read > 0 || parsed.truncated => SysfsCheck::Unchecked,
            Some(root) => check_net_root(root, &parsed.interfaces),
            None => SysfsCheck::NotProvided,
        };
        let keyed: Vec<netio::Keyed<'_>> = parsed
            .interfaces
            .iter()
            .zip(&topologies)
            .map(|(counters, topology)| match topology {
                Ok(topology) => (counters, Some(topology.ifindex), topology.instance),
                Err(_) => (counters, None, None),
            })
            .collect();
        let (rates, baselines) = netio::rates_since(self.net_baselines.as_ref(), now, &keyed);
        self.net_baselines = Some(baselines);
        Ok(NetActivity {
            interfaces: parsed
                .interfaces
                .into_iter()
                .zip(topologies)
                .zip(rates)
                .map(|((counters, topology), rate)| NetInterface {
                    counters,
                    topology,
                    rate,
                })
                .collect(),
            not_read: parsed.not_read,
            truncated: parsed.truncated,
            sysfs,
        })
    }

    /// Block device activity (PX-055): the first [`MAX_DISK_DEVICES`] lines
    /// of the root's `diskstats`, each device's stacking from the block root,
    /// and each device's rate since the last successful read. A read that
    /// fails, or that holds a line no kernel writes, discards every baseline,
    /// so the next readable read warms up rather than averaging an outage.
    fn disk_activity(&mut self) -> DiskFigure {
        let read = read_up_to(&self.root.join("diskstats"), MAX_DISKSTATS_BYTES);
        let parsed = match read {
            Ok((bytes, truncated)) => parse_diskstats(&bytes, truncated),
            Err(error) => {
                self.disk_baselines = None;
                return Err(FigureGap::Unread(reason_for(&error)).into());
            }
        };
        let parsed = match parsed {
            Ok(parsed) => parsed,
            Err(fault) => {
                self.disk_baselines = None;
                return Err(DiskstatsGap {
                    gap: FigureGap::Unusable,
                    fault: Some(fault),
                });
            }
        };
        // The instant the counters were read, for every device's interval:
        // the clock is read only for a read that has counters.
        let now = self.clock.now();
        let listed: HashMap<(u32, u32), &str> = parsed
            .devices
            .iter()
            .map(|device| ((device.major, device.minor), device.name.as_str()))
            .collect();
        let mut topologies: Vec<Result<DiskTopology, TopologyGap>> = parsed
            .devices
            .iter()
            .map(|device| match &self.block_root {
                Some(root) => read_disk_topology(root, device, &listed),
                None => Err(TopologyGap::NotProvided),
            })
            .collect();
        if let Some(root) = &self.block_root {
            inherit_partition_iostats(root, &parsed.devices, &mut topologies);
            resolve_multipath(root, &parsed.devices, &mut topologies);
        }
        let keyed: Vec<(&DiskCounters, Option<u64>)> = parsed
            .devices
            .iter()
            .zip(&topologies)
            .map(|(device, topology)| {
                (
                    device,
                    topology.as_ref().ok().and_then(|topology| topology.diskseq),
                )
            })
            .collect();
        let (rates, baselines) = diskio::rates_since(self.disk_baselines.as_ref(), now, &keyed);
        self.disk_baselines = Some(baselines);
        Ok(DiskActivity {
            devices: parsed
                .devices
                .into_iter()
                .zip(topologies)
                .zip(rates)
                .map(|((counters, topology), rate)| DiskDevice {
                    counters,
                    topology,
                    rate,
                })
                .collect(),
            not_read: parsed.not_read,
            truncated: parsed.truncated,
        })
    }
}

/// Reads at most `limit` bytes of `path`, and says whether the file held
/// more (PX-055): a file read in part, never one read without bound.
fn read_up_to(path: &Path, limit: u64) -> io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    let truncated = bytes.len() as u64 > limit;
    bytes.truncate(limit as usize);
    Ok((bytes, truncated))
}

/// The devices of one read of `diskstats` (PX-055).
#[derive(Debug, Clone, PartialEq, Eq)]
struct DiskstatsRead {
    devices: Vec<DiskCounters>,
    not_read: usize,
    truncated: bool,
}

/// The first [`MAX_DISK_DEVICES`] lines of a `diskstats` read, and how
/// many lines followed them. Refused, with the line (counted from 1) and
/// what is wrong with it, when a line within the device bound is not one a
/// kernel writes (see [`parse_diskstats_line`]) or names a device twice:
/// the whole read is refused rather than read in part.
///
/// What follows the last newline is the unterminated last line of a whole
/// file, read like any other, or, for a read cut at its byte bound
/// (`truncated`), the part of a line the bound cut. The bound holds every
/// line within the device bound whole, so a cut line within it is longer
/// than any line a kernel writes and refuses the read; a cut line past it
/// is one more device not read, so a truncated read always counts at least
/// one.
fn parse_diskstats(bytes: &[u8], truncated: bool) -> Result<DiskstatsRead, (usize, LineFault)> {
    let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
    let tail = lines.pop().unwrap_or_default();
    if !truncated && !tail.is_empty() {
        lines.push(tail);
    }
    let mut devices: Vec<DiskCounters> = Vec::new();
    let mut names = std::collections::HashSet::new();
    let mut not_read = 0;
    for (index, line) in lines.iter().enumerate() {
        if devices.len() == MAX_DISK_DEVICES {
            not_read += 1;
            continue;
        }
        let number = index + 1;
        let device = parse_diskstats_line(line).map_err(|fault| (number, fault))?;
        if !names.insert(device.name.clone()) {
            return Err((number, LineFault::Duplicate(device.name)));
        }
        devices.push(device);
    }
    if truncated {
        if devices.len() < MAX_DISK_DEVICES {
            return Err((lines.len() + 1, LineFault::TooLong));
        }
        not_read += 1;
    }
    Ok(DiskstatsRead {
        devices,
        not_read,
        truncated,
    })
}

/// One `diskstats` line: `major minor name` and 11 counters (Linux 2.6.25
/// to 4.17), 15 (4.18, discards) or 17 (5.5, flushes), and room for any a
/// later kernel appends, up to [`MAX_DISKSTATS_FIELDS`]. A name must be
/// printable ASCII of at most [`crate::source::MAX_DISK_NAME_BYTES`]; every
/// count must be a decimal that fits its type. Anything else is not a
/// kernel's line.
fn parse_diskstats_line(line: &[u8]) -> Result<DiskCounters, LineFault> {
    if line.len() > MAX_DISKSTATS_LINE_BYTES {
        return Err(LineFault::TooLong);
    }
    let line = std::str::from_utf8(line).map_err(|_| LineFault::NoDeviceFields)?;
    let mut fields = line.split_ascii_whitespace();
    let mut number = || {
        fields
            .next()
            .and_then(|field| field.parse::<u32>().ok())
            .ok_or(LineFault::NoDeviceFields)
    };
    let major = number()?;
    let minor = number()?;
    let name = fields.next().ok_or(LineFault::NoDeviceFields)?;
    if name.len() > MAX_DISK_NAME_BYTES || !name.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(LineFault::BadName);
    }
    let mut counts = Vec::with_capacity(MAX_DISKSTATS_FIELDS);
    for field in fields {
        if counts.len() == MAX_DISKSTATS_FIELDS {
            return Err(LineFault::TooManyCounters);
        }
        counts.push(field.parse::<u64>().map_err(|_| LineFault::BadCounter)?);
    }
    if counts.len() < 11 {
        return Err(LineFault::TooFewCounters(counts.len()));
    }
    // Field n of iostats.rst is counts[n - 1].
    Ok(DiskCounters {
        major,
        minor,
        name: name.to_string(),
        reads: counts[0],
        sectors_read: counts[2],
        writes: counts[4],
        sectors_written: counts[6],
        in_flight: counts[8],
        io_ms: counts[9],
        discards: (counts.len() >= 15).then(|| DiscardCounters {
            completed: counts[11],
            sectors: counts[13],
        }),
        flushes: (counts.len() >= 17).then(|| counts[15]),
    })
}

/// Whether `path` exists: `Ok(false)` only for an entry that is not there.
fn present(path: &Path) -> io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// One sysfs attribute, trimmed: `Ok(None)` where the attribute does not
/// exist.
fn sysfs_attribute(path: &Path) -> io::Result<Option<String>> {
    match read_up_to(path, MAX_SYSFS_ATTRIBUTE_BYTES) {
        Ok((_, true)) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "exceeds the sysfs attribute read bound",
        )),
        Ok((bytes, false)) => Ok(Some(String::from_utf8_lossy(&bytes).trim().to_string())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// An attribute that only identifies a device: one that cannot be read is
/// absent, and never decides what the device is.
fn identifying_attribute(path: &Path) -> Option<String> {
    sysfs_attribute(path).ok().flatten()
}

/// `major:minor`, as a sysfs `dev` attribute states it.
fn parse_dev(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.split_once(':')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// Printable ASCII of at most [`MAX_STABLE_ID_BYTES`], with every other
/// byte replaced by `?` and a cut marked: an identifier is shown, never
/// interpreted.
fn printable_identifier(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    let mut shown: String = text
        .bytes()
        .take(MAX_STABLE_ID_BYTES)
        .map(|byte| {
            if byte.is_ascii_graphic() || byte == b' ' {
                byte as char
            } else {
                '?'
            }
        })
        .collect();
    if text.len() > MAX_STABLE_ID_BYTES {
        shown.push('…');
    }
    Some(shown)
}

/// The stacking of `device` from its entry under `root` (PX-055): what it
/// is, the devices directly beneath it, its disk sequence number and a
/// stable identifier. `listed` names the devices of the same read by
/// `major:minor`, so a partition names its disk.
///
/// What decides the kind is read strictly: an entry, `dev`, `partition` or
/// kind marker that cannot be read makes the stacking unknown, never a
/// guess. What only identifies the device (`diskseq`, `dm/name`, `dm/uuid`,
/// `wwid`) is shown where it can be read.
fn read_disk_topology(
    root: &Path,
    device: &DiskCounters,
    listed: &HashMap<(u32, u32), &str>,
) -> Result<DiskTopology, TopologyGap> {
    let unread = |error: io::Error| TopologyGap::Unread(reason_for(&error));
    // sysfs spells a `/` in a device name `!`.
    let entry = root.join(device.name.replace('/', "!"));
    if !present(&entry).map_err(unread)? {
        return Err(TopologyGap::NotListed);
    }
    let dev = match sysfs_attribute(&entry.join("dev")) {
        Ok(Some(dev)) => dev,
        Ok(None) => return Err(TopologyGap::NoDevAttribute),
        Err(error) => return Err(unread(error)),
    };
    let (major, minor) = parse_dev(&dev).ok_or(TopologyGap::UnusableDev)?;
    if (major, minor) != (device.major, device.minor) {
        return Err(TopologyGap::Mismatch { major, minor });
    }
    if present(&entry.join("partition")).map_err(unread)? {
        // A partition's directory is inside its disk's.
        let parent = entry.join("..");
        let parent_dev = match sysfs_attribute(&parent.join("dev")) {
            Ok(Some(dev)) => dev,
            Ok(None) => return Err(TopologyGap::ParentNoDevAttribute),
            Err(error) => return Err(unread(error)),
        };
        let parent_key = parse_dev(&parent_dev).ok_or(TopologyGap::ParentUnusableDev)?;
        let parent_name = listed
            .get(&parent_key)
            .map(|name| name.to_string())
            .unwrap_or_else(|| format!("{}:{}", parent_key.0, parent_key.1));
        return Ok(DiskTopology {
            kind: DiskKind::Partition {
                parent: parent_name,
            },
            lower: Vec::new(),
            lower_omitted: 0,
            diskseq: identifying_attribute(&parent.join("diskseq"))
                .and_then(|text| text.parse().ok()),
            stable_id: None,
            // Taken from its disk, where the disk's flag means what it says,
            // once every device is read (`inherit_partition_iostats`).
            iostats: None,
        });
    }
    let (lower, lower_omitted) = read_lower_devices(&entry.join("slaves")).map_err(unread)?;
    let marked = |name: &str| present(&entry.join(name)).map_err(unread);
    let kind = if marked("dm")? {
        DiskKind::DeviceMapper {
            name: identifying_attribute(&entry.join("dm").join("name"))
                .and_then(|name| printable_identifier(&name)),
        }
    } else if marked("md")? {
        DiskKind::Md
    } else if device.major == LOOP_MAJOR || marked("loop")? {
        DiskKind::Loop
    } else if marked("comp_algorithm")? {
        DiskKind::Zram
    } else if device.major == RAMDISK_MAJOR {
        DiskKind::RamDisk
    } else if !lower.is_empty() || lower_omitted > 0 {
        DiskKind::Stacked
    } else if sysfs_attribute(&entry.join("hidden"))
        .map_err(unread)?
        .as_deref()
        == Some("1")
    {
        // Its head is found once every device is read (`resolve_multipath`).
        DiskKind::HiddenPath { head: None }
    } else if sysfs_attribute(&entry.join("size"))
        .map_err(unread)?
        .as_deref()
        == Some("0")
    {
        DiskKind::NoMedium
    } else if !present(&entry.join("device")).map_err(unread)? {
        // No hardware behind it: a ZFS volume, a network or userspace block
        // device, which may sit on other disks without listing them.
        DiskKind::Virtual
    } else if let Some(bus) = network_block_bus(&entry).map_err(unread)? {
        DiskKind::NetworkBlock { bus }
    } else {
        DiskKind::Disk
    };
    let stable_id = match kind {
        DiskKind::DeviceMapper { .. } => identifying_attribute(&entry.join("dm").join("uuid"))
            .and_then(|uuid| printable_identifier(&uuid))
            .map(|uuid| format!("dm uuid {uuid}")),
        _ => identifying_attribute(&entry.join("wwid"))
            .or_else(|| identifying_attribute(&entry.join("device").join("wwid")))
            .and_then(|wwid| printable_identifier(&wwid))
            .map(|wwid| format!("wwid {wwid}")),
    };
    // Whether its counters account its I/O decides whether it can stand for
    // that I/O in the host total: read for the devices that could.
    let iostats = match kind {
        DiskKind::Disk | DiskKind::HiddenPath { .. } => read_iostats(&entry)?,
        _ => None,
    };
    Ok(DiskTopology {
        kind,
        lower,
        lower_omitted,
        diskseq: identifying_attribute(&entry.join("diskseq")).and_then(|text| text.parse().ok()),
        stable_id,
        iostats,
    })
}

/// Whether the queue of the disk at `entry` accounts I/O
/// (`queue/iostats`): `None` where the attribute is absent, which a
/// kernel's sysfs never is and a fixture may be.
fn read_iostats(entry: &Path) -> Result<Option<bool>, TopologyGap> {
    match sysfs_attribute(&entry.join("queue").join("iostats")) {
        Ok(None) => Ok(None),
        Ok(Some(value)) if value == "1" => Ok(Some(true)),
        Ok(Some(value)) if value == "0" => Ok(Some(false)),
        Ok(Some(_)) => Err(TopologyGap::UnusableIostats),
        Err(error) => Err(TopologyGap::Unread(reason_for(&error))),
    }
}

/// The buses of block devices whose storage is served over the network
/// and that register their disk with a parent device (PX-055, verification
/// round 2): Ceph RBD (`device_add_disk(&rbd_dev->dev, …)` on the `rbd`
/// bus, drivers/block/rbd.c). nbd, rnbd, AoE and DRBD register with no
/// parent device and are virtual disks.
const NETWORK_BLOCK_BUSES: [&str; 1] = ["rbd"];

/// The bus of the device behind `entry` (`device/subsystem`), where it is
/// a network block bus: the bus's name, never the device's.
fn network_block_bus(entry: &Path) -> io::Result<Option<String>> {
    let subsystem = match std::fs::read_link(entry.join("device").join("subsystem")) {
        Ok(subsystem) => subsystem,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(subsystem
        .file_name()
        .and_then(|bus| bus.to_str())
        .filter(|bus| NETWORK_BLOCK_BUSES.contains(bus))
        .map(str::to_string))
}

/// The most entries of an NVMe subsystem directory examined while looking
/// for a path's controller (PX-055): its controllers, namespaces and
/// attributes, a few dozen at most.
const MAX_SUBSYSTEM_ENTRIES: usize = 4096;

/// Gives each partition its disk's `queue/iostats` where that flag means
/// whether the disk accounts I/O (PX-055, verification rounds 3 and 4).
///
/// A partition shares its disk's queue, and blk-mq accounts a request only
/// when that queue's `iostats` is on (block/blk-mq.c), as does an NVMe
/// multipath head: so a partition of a whole disk, as first classified here
/// (an NVMe head is one until [`resolve_multipath`]), takes the disk's
/// flag. A bio-based stacked parent accounts whatever its flag says (md
/// before Linux 5.14, bcache), so a partition of md, device-mapper, bcache
/// or any other kind keeps `None` and stays measured. A partition of a disk
/// whose `queue/iostats` cannot be read or is not `0` or `1` is unknown too,
/// and its reason names its disk's attribute.
fn inherit_partition_iostats(
    root: &Path,
    devices: &[DiskCounters],
    topologies: &mut [Result<DiskTopology, TopologyGap>],
) {
    let index: HashMap<&str, usize> = devices
        .iter()
        .enumerate()
        .map(|(at, device)| (device.name.as_str(), at))
        .collect();
    for partition in 0..topologies.len() {
        let parent = match &topologies[partition] {
            Ok(DiskTopology {
                kind: DiskKind::Partition { parent },
                ..
            }) => match index.get(parent.as_str()) {
                Some(parent) => *parent,
                None => continue,
            },
            _ => continue,
        };
        let inherited = match &topologies[parent] {
            Ok(DiskTopology {
                kind: DiskKind::Disk,
                iostats,
                ..
            }) => Ok(*iostats),
            Ok(_) => Ok(None),
            Err(TopologyGap::UnusableIostats) => Err(TopologyGap::ParentUnusableIostats),
            // The disk's entry could not be read: whether it was its
            // accounting flag is told by reading that flag alone.
            Err(TopologyGap::Unread(_)) => {
                let entry = root.join(devices[parent].name.replace('/', "!"));
                match read_iostats(&entry) {
                    Err(TopologyGap::Unread(reason)) => {
                        Err(TopologyGap::ParentIostatsUnread(reason))
                    }
                    _ => Ok(None),
                }
            }
            Err(_) => Ok(None),
        };
        match inherited {
            Ok(iostats) => {
                if let Ok(topology) = &mut topologies[partition] {
                    topology.iostats = iostats;
                }
            }
            Err(gap) => topologies[partition] = Err(gap),
        }
    }
}

/// What one resolution of the multipath stacking read (PX-055,
/// verification round 3): the distinct parent-device directories it listed
/// and the links among their entries it followed. Each directory is listed
/// once per sample however many heads share it, so both grow linearly with
/// the devices read, never with heads times paths.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct MultipathCost {
    pub(crate) directories: usize,
    pub(crate) links: usize,
}

/// A directory's identity: the device and inode a path resolves to.
type DirectoryIdentity = (u64, u64);

fn directory_identity(path: &Path) -> Option<DirectoryIdentity> {
    std::fs::metadata(path)
        .ok()
        .filter(|metadata| metadata.is_dir())
        .map(|metadata| (metadata.dev(), metadata.ino()))
}

/// Finds each hidden multipath path's head among the devices read, and
/// settles who stands for the I/O (PX-055, verification rounds 2 and 3).
///
/// A path's head is the whole disk read here whose parent device (the NVMe
/// subsystem, `device_add_disk(&head->subsys->dev, …)` in
/// drivers/nvme/host/multipath.c) links the path's own parent device (its
/// controller: the subsystem links each controller,
/// `sysfs_create_link(&subsys->dev.kobj, &ctrl->device->kobj, …)` in
/// core.c), compared by device and inode, and that states the same `nsid`.
/// No name is parsed: the kernel creates no holder link between them.
///
/// Each distinct parent directory of a candidate head is listed once, and
/// every head claims each controller it links under its own `nsid`; a path
/// then looks its `(controller, nsid)` up. A key two heads claim is
/// ambiguous and claims nothing. Cost: [`MultipathCost`].
///
/// A head whose queue does not account I/O (`queue/iostats` 0) becomes
/// [`DiskKind::MultipathHead`] with its paths as lower devices, and each
/// path a [`DiskKind::MultipathPath`], added in its place. A hidden device
/// no head claims is of unknown stacking.
fn resolve_multipath(
    root: &Path,
    devices: &[DiskCounters],
    topologies: &mut [Result<DiskTopology, TopologyGap>],
) -> MultipathCost {
    let mut cost = MultipathCost::default();
    let paths: Vec<usize> = topologies
        .iter()
        .enumerate()
        .filter(|(_, topology)| {
            matches!(
                topology,
                Ok(DiskTopology {
                    kind: DiskKind::HiddenPath { head: None },
                    ..
                })
            )
        })
        .map(|(index, _)| index)
        .collect();
    if paths.is_empty() {
        return cost;
    }
    let entry = |index: usize| root.join(devices[index].name.replace('/', "!"));
    let nsid = |index: usize| identifying_attribute(&entry(index).join("nsid"));
    // Each candidate head's parent directory, listed once: the directories
    // its links lead to.
    let mut parents: HashMap<DirectoryIdentity, Vec<DirectoryIdentity>> = HashMap::new();
    // (controller, nsid) to the one head that claims it.
    let mut claims: HashMap<(DirectoryIdentity, String), Option<usize>> = HashMap::new();
    for (head, topology) in topologies.iter().enumerate() {
        if !matches!(
            topology,
            Ok(DiskTopology {
                kind: DiskKind::Disk,
                ..
            })
        ) {
            continue;
        }
        let Some(head_nsid) = nsid(head) else {
            continue;
        };
        let parent_directory = entry(head).join("device");
        let Some(parent) = directory_identity(&parent_directory) else {
            continue;
        };
        let linked = parents.entry(parent).or_insert_with(|| {
            cost.directories += 1;
            let mut linked = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&parent_directory) {
                for link in entries.take(MAX_SUBSYSTEM_ENTRIES).flatten() {
                    // A controller is a link; a namespace or an attribute
                    // is not, and is not followed.
                    if !link.file_type().is_ok_and(|kind| kind.is_symlink()) {
                        continue;
                    }
                    cost.links += 1;
                    if let Some(target) = directory_identity(&link.path()) {
                        linked.push(target);
                    }
                }
            }
            linked
        });
        for controller in linked.iter() {
            claims
                .entry((*controller, head_nsid.clone()))
                .and_modify(|claimed| {
                    if *claimed != Some(head) {
                        *claimed = None;
                    }
                })
                .or_insert(Some(head));
        }
    }
    let mut heads: HashMap<usize, Vec<usize>> = HashMap::new();
    for path in paths {
        let found = nsid(path).and_then(|path_nsid| {
            let controller = directory_identity(&entry(path).join("device"))?;
            claims.get(&(controller, path_nsid)).copied().flatten()
        });
        match found {
            Some(head) => heads.entry(head).or_default().push(path),
            None => topologies[path] = Err(TopologyGap::NoMultipathHead),
        }
    }
    for (head, paths) in heads {
        let head_name = devices[head].name.clone();
        let accounts = topologies[head]
            .as_ref()
            .map(|topology| topology.iostats != Some(false))
            .unwrap_or(true);
        for path in &paths {
            if let Ok(topology) = &mut topologies[*path] {
                topology.kind = if accounts {
                    DiskKind::HiddenPath {
                        head: Some(head_name.clone()),
                    }
                } else {
                    DiskKind::MultipathPath {
                        head: head_name.clone(),
                    }
                };
            }
        }
        if !accounts {
            if let Ok(topology) = &mut topologies[head] {
                topology.kind = DiskKind::MultipathHead;
                let mut lower: Vec<String> = paths
                    .iter()
                    .map(|path| devices[*path].name.clone())
                    .collect();
                lower.sort();
                topology.lower_omitted = lower.len().saturating_sub(MAX_LOWER_DEVICES);
                lower.truncate(MAX_LOWER_DEVICES);
                topology.lower = lower;
            }
        }
    }
    cost
}

/// The names in a `slaves` directory, sorted, at most
/// [`MAX_LOWER_DEVICES`] of them, and how many more it listed. A device
/// with no such directory has nothing beneath it. At most
/// [`MAX_SLAVE_ENTRIES`] entries are examined; a directory with more is
/// not one a kernel writes and is refused.
fn read_lower_devices(slaves: &Path) -> io::Result<(Vec<String>, usize)> {
    let entries = match std::fs::read_dir(slaves) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(error) => return Err(error),
    };
    let mut names = Vec::new();
    for entry in entries {
        if names.len() == MAX_SLAVE_ENTRIES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "more lower devices than the read bound",
            ));
        }
        let name = entry?.file_name();
        names.push(
            printable_identifier(&name.to_string_lossy())
                .unwrap_or_else(|| REPLACEMENT_NAME.to_string()),
        );
    }
    names.sort();
    let omitted = names.len().saturating_sub(MAX_LOWER_DEVICES);
    names.truncate(MAX_LOWER_DEVICES);
    Ok((names, omitted))
}

/// The interfaces of one read of `/proc/net/dev` (PX-056).
#[derive(Debug, Clone, PartialEq, Eq)]
struct NetDevRead {
    interfaces: Vec<NetCounters>,
    not_read: usize,
    truncated: bool,
}

/// The first [`MAX_NET_INTERFACES`] interface lines of a `/proc/net/dev`
/// read, and how many lines followed them (PX-056). Refused, with the line
/// (counted from 1) and what is wrong with it, when the two header lines do
/// not name bytes and then packets first under Receive and under Transmit
/// (every position read depends on them), or a line within the interface
/// bound is not one a kernel writes or names an interface twice: the whole
/// read is refused rather than read in part.
///
/// What follows the last newline is the unterminated last line of a whole
/// file, read like any other, or, for a read cut at its byte bound
/// (`truncated`), the part of a line the bound cut, handled as
/// `parse_diskstats` handles it: a cut line within the interface bound is
/// longer than any a kernel writes, and one past it is one more interface
/// not read.
fn parse_netdev(bytes: &[u8], truncated: bool) -> Result<NetDevRead, (usize, NetLineFault)> {
    let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
    let tail = lines.pop().unwrap_or_default();
    if !truncated && !tail.is_empty() {
        lines.push(tail);
    }
    let (receive, transmit) = match (lines.first(), lines.get(1)) {
        (Some(first), Some(second)) => parse_netdev_header(first, second).ok_or((
            if is_netdev_title(first) { 2 } else { 1 },
            NetLineFault::Header,
        ))?,
        (Some(first), None) if !is_netdev_title(first) => return Err((1, NetLineFault::Header)),
        _ if truncated => return Err((1, NetLineFault::TooLong)),
        (Some(_), None) => return Err((2, NetLineFault::Header)),
        (None, _) => return Err((1, NetLineFault::Header)),
    };
    let mut interfaces: Vec<NetCounters> = Vec::new();
    let mut names = std::collections::HashSet::new();
    let mut not_read = 0;
    for (index, line) in lines.iter().enumerate().skip(2) {
        if interfaces.len() == MAX_NET_INTERFACES {
            not_read += 1;
            continue;
        }
        let number = index + 1;
        let interface =
            parse_netdev_line(line, receive, transmit).map_err(|fault| (number, fault))?;
        if !names.insert(interface.name.clone()) {
            return Err((number, NetLineFault::Duplicate(interface.name)));
        }
        interfaces.push(interface);
    }
    if truncated {
        if interfaces.len() < MAX_NET_INTERFACES {
            return Err((lines.len() + 1, NetLineFault::TooLong));
        }
        not_read += 1;
    }
    Ok(NetDevRead {
        interfaces,
        not_read,
        truncated,
    })
}

/// Whether `line` is the first header line: `Inter-|   Receive  … |  Transmit`.
fn is_netdev_title(line: &[u8]) -> bool {
    let Ok(line) = std::str::from_utf8(line) else {
        return false;
    };
    let parts: Vec<&str> = line.split('|').map(str::trim).collect();
    parts.len() == 3 && parts[1] == "Receive" && parts[2] == "Transmit"
}

/// The number of Receive and of Transmit counters the header lines name,
/// where the first is the title and the second names `bytes` and then
/// `packets` first in each group (`dev_seq_printf_stats`, net/core/net-procfs.c).
fn parse_netdev_header(first: &[u8], second: &[u8]) -> Option<(usize, usize)> {
    if !is_netdev_title(first) || second.len() > MAX_NETDEV_LINE_BYTES {
        return None;
    }
    let second = std::str::from_utf8(second).ok()?;
    let parts: Vec<&str> = second.split('|').collect();
    if parts.len() != 3 || parts[0].trim() != "face" {
        return None;
    }
    let group = |part: &str| {
        let names: Vec<&str> = part.split_ascii_whitespace().collect();
        (names.len() >= 2 && names[0] == "bytes" && names[1] == "packets").then_some(names.len())
    };
    let (receive, transmit) = (group(parts[1])?, group(parts[2])?);
    (receive + transmit <= MAX_NETDEV_FIELDS).then_some((receive, transmit))
}

/// One interface line of `/proc/net/dev`: `name:` (right-aligned in six
/// columns) and exactly the counters the header names, Receive's then
/// Transmit's. A name must be what the kernel allows (`dev_valid_name`: 1 to
/// 15 bytes, not `.` or `..`, no `/`, `:` or white space), and UTF-8 with no
/// control, bidirectional or invisible character, so it is shown as it is;
/// every counter a decimal that fits 64 bits.
fn parse_netdev_line(
    line: &[u8],
    receive: usize,
    transmit: usize,
) -> Result<NetCounters, NetLineFault> {
    if line.len() > MAX_NETDEV_LINE_BYTES {
        return Err(NetLineFault::TooLong);
    }
    // A name never holds a colon, so the first one ends it.
    let colon = line
        .iter()
        .position(|byte| *byte == b':')
        .ok_or(NetLineFault::NoName)?;
    let (name, counts) = (&line[..colon], &line[colon + 1..]);
    let name = &name[name.iter().take_while(|byte| **byte == b' ').count()..];
    let name = std::str::from_utf8(name).map_err(|_| NetLineFault::BadName)?;
    if name.is_empty()
        || name.len() > MAX_NET_NAME_BYTES
        || name == "."
        || name == ".."
        || name
            .chars()
            .any(|c| c == '/' || c.is_whitespace() || DisplayName::is_unsafe(c))
    {
        return Err(NetLineFault::BadName);
    }
    let counts = std::str::from_utf8(counts).map_err(|_| NetLineFault::BadCounter)?;
    let mut counters = Vec::with_capacity(receive + transmit);
    for field in counts.split_ascii_whitespace() {
        if counters.len() == MAX_NETDEV_FIELDS {
            return Err(NetLineFault::CounterCount {
                found: MAX_NETDEV_FIELDS + 1,
                expected: receive + transmit,
            });
        }
        counters.push(field.parse::<u64>().map_err(|_| NetLineFault::BadCounter)?);
    }
    if counters.len() != receive + transmit {
        return Err(NetLineFault::CounterCount {
            found: counters.len(),
            expected: receive + transmit,
        });
    }
    Ok(NetCounters {
        name: name.to_string(),
        rx_bytes: counters[0],
        rx_packets: counters[1],
        tx_bytes: counters[receive],
        tx_packets: counters[receive + 1],
    })
}

/// An attribute that decides an interface's kind or identity, read
/// strictly: absent, unreadable and refused are each its own gap, naming
/// the attribute.
fn net_attribute(entry: &Path, attribute: &'static str) -> Result<String, InterfaceGap> {
    match sysfs_attribute(&entry.join(attribute)) {
        Ok(Some(text)) => Ok(text),
        Ok(None) => Err(InterfaceGap::Missing(attribute)),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            Err(InterfaceGap::Unusable(attribute))
        }
        Err(error) => Err(InterfaceGap::Unread {
            attribute,
            reason: reason_for(&error),
        }),
    }
}

/// A sysfs number in hexadecimal with its `0x` (`flags`, `tun_flags`).
fn parse_hex_flags(text: &str) -> Option<u32> {
    u32::from_str_radix(text.strip_prefix("0x")?, 16).ok()
}

/// The last component of a sysfs link (`master`, `device/subsystem`),
/// shown only: one that cannot be read is absent.
fn link_name(path: &Path) -> Option<String> {
    std::fs::read_link(path)
        .ok()?
        .file_name()
        .and_then(|name| printable_identifier(&name.to_string_lossy()))
}

/// The kind and identity of the interface `name` from its entry under
/// `root` (PX-056): what decides the kind (`flags`, the `device` link, the
/// `lower_*` links, `iflink`) and the identity (`uevent`'s `IFINDEX`, the
/// directory's inode) is read strictly, and an entry or attribute that
/// cannot be read makes the kind unknown, naming it, never a guess. What
/// only describes the interface (`DEVTYPE`, `tun_flags`, the bus, `master`)
/// is shown where readable. Nothing is written; per interface this is one
/// `stat`, one directory listing, four small reads (`uevent`, `iflink`,
/// `flags`, `type`) and, for hardware, a `phys_port_name` read and a
/// `device/physfn` `stat` (verification round 1), plus a few link reads
/// where present.
fn read_net_topology(
    root: &Path,
    name: &str,
    listings: &mut ParentListings,
) -> Result<NetTopology, InterfaceGap> {
    let entry = root.join(name);
    let instance = match std::fs::metadata(&entry) {
        Ok(metadata) => metadata.ino(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(InterfaceGap::NotListed)
        }
        Err(error) => {
            return Err(InterfaceGap::Unread {
                attribute: "entry",
                reason: reason_for(&error),
            })
        }
    };
    // `uevent` names the interface and its index in one read, so an entry
    // renamed since `/proc/net/dev` was read is caught here.
    let uevent = net_attribute(&entry, "uevent")?;
    let field = |key: &str| {
        uevent
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
    };
    let sysfs_name = field("INTERFACE").ok_or(InterfaceGap::Missing("INTERFACE of uevent"))?;
    if sysfs_name != name {
        return Err(InterfaceGap::Renamed {
            sysfs: printable_identifier(sysfs_name).unwrap_or_else(|| REPLACEMENT_NAME.into()),
        });
    }
    let ifindex = field("IFINDEX")
        .ok_or(InterfaceGap::Missing("IFINDEX of uevent"))?
        .parse::<u32>()
        .map_err(|_| InterfaceGap::Unusable("IFINDEX of uevent"))?;
    let devtype = field("DEVTYPE").and_then(printable_identifier);
    let iflink = net_attribute(&entry, "iflink")?
        .parse::<u32>()
        .map_err(|_| InterfaceGap::Unusable("iflink"))?;
    let flags =
        parse_hex_flags(&net_attribute(&entry, "flags")?).ok_or(InterfaceGap::Unusable("flags"))?;
    let link_type = net_attribute(&entry, "type")?
        .parse::<u32>()
        .map_err(|_| InterfaceGap::Unusable("type"))?;
    // One listing gives the device link, the lower links, master and
    // tun_flags, from the directory entries alone.
    let listing = std::fs::read_dir(&entry).map_err(|error| InterfaceGap::Unread {
        attribute: "directory listing",
        reason: reason_for(&error),
    })?;
    let (mut device, mut master, mut tun) = (false, false, false);
    let mut lower = Vec::new();
    for (count, item) in listing.enumerate() {
        if count == MAX_NET_ENTRY_ENTRIES {
            return Err(InterfaceGap::Unusable("directory listing"));
        }
        let item = item.map_err(|error| InterfaceGap::Unread {
            attribute: "directory listing",
            reason: reason_for(&error),
        })?;
        let file_name = item.file_name();
        let file_name = file_name.to_string_lossy();
        match file_name.as_ref() {
            "device" => device = true,
            "master" => master = true,
            "tun_flags" => tun = true,
            other => {
                if let Some(beneath) = other.strip_prefix("lower_") {
                    lower.push(
                        printable_identifier(beneath)
                            .unwrap_or_else(|| REPLACEMENT_NAME.to_string()),
                    );
                }
            }
        }
    }
    lower.sort();
    let lower_omitted = lower.len().saturating_sub(MAX_LOWER_INTERFACES);
    let stacked = !lower.is_empty();
    lower.truncate(MAX_LOWER_INTERFACES);
    let kind = if flags & IFF_LOOPBACK != 0 {
        NetKind::Loopback
    } else if stacked {
        NetKind::Stacked { devtype }
    } else if ARPHRD_WIRELESS_MONITOR.contains(&link_type) {
        NetKind::Monitor
    } else if device {
        let bus = link_name(&entry.join("device").join("subsystem"));
        if let Some(port) = switchdev_representor(&entry)? {
            NetKind::Representor { port }
        } else if iflink != ifindex {
            NetKind::Carried { bus, by: iflink }
        } else {
            match parent_function(&entry, bus.as_deref(), listings)? {
                Some((sr_iov, parent)) => NetKind::Function {
                    bus,
                    sr_iov,
                    parent,
                    of: None,
                },
                None => NetKind::Hardware { bus },
            }
        }
    } else {
        let tun_kind = tun
            .then(|| identifying_attribute(&entry.join("tun_flags")))
            .flatten()
            .and_then(|text| parse_hex_flags(&text))
            .and_then(|flags| {
                if flags & IFF_TAP != 0 {
                    Some("tap".to_string())
                } else if flags & IFF_TUN != 0 {
                    Some("tun".to_string())
                } else {
                    None
                }
            });
        NetKind::Virtual {
            devtype: devtype.or(tun_kind),
        }
    };
    Ok(NetTopology {
        kind,
        ifindex,
        iflink,
        instance: Some(instance),
        lower,
        lower_omitted,
        master: master.then(|| link_name(&entry.join("master"))).flatten(),
    })
}

/// `ARPHRD_IEEE80211`, `ARPHRD_IEEE80211_PRISM` and
/// `ARPHRD_IEEE80211_RADIOTAP` (include/uapi/linux/if_arp.h): the link
/// types of a wireless monitor interface (verification round 1, F2).
const ARPHRD_WIRELESS_MONITOR: [u32; 3] = [801, 802, 803];

/// The most entries of a parent device's `net/` directory examined
/// (verification round 1, F1): its own interface and its representors.
const MAX_PARENT_NET_ENTRIES: usize = 4096;

/// Whether a sysfs read failed because the driver does not implement the
/// attribute (`EOPNOTSUPP`, as `phys_port_name` and `phys_switch_id` read
/// on most interfaces).
fn unsupported(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Unsupported || error.raw_os_error() == Some(95)
}

/// An attribute that may be absent or unsupported (`None`), read strictly
/// otherwise.
fn optional_net_attribute(
    entry: &Path,
    attribute: &'static str,
) -> Result<Option<String>, InterfaceGap> {
    match sysfs_attribute(&entry.join(attribute)) {
        Ok(text) => Ok(text.filter(|text| !text.is_empty())),
        Err(error) if unsupported(&error) => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            Err(InterfaceGap::Unusable(attribute))
        }
        Err(error) => Err(InterfaceGap::Unread {
            attribute,
            reason: reason_for(&error),
        }),
    }
}

/// Whether `name` is a devlink PCI function port name, as the kernel
/// generates it for a switchdev representor (`__devlink_port_phys_port_name_get`,
/// net/devlink/port.c): an optional controller `c<n>`, then `pf<n>`, then
/// optionally `vf<n>` or `sf<n>`. A physical port's name (`p<n>`, `p<n>s<m>`)
/// is not one.
fn is_function_port_name(name: &str) -> bool {
    let digits = |text: &str| -> usize { text.bytes().take_while(u8::is_ascii_digit).count() };
    let mut rest = name;
    if let Some(after) = rest.strip_prefix('c') {
        let count = digits(after);
        if count == 0 {
            return false;
        }
        rest = &after[count..];
    }
    let Some(after) = rest.strip_prefix("pf") else {
        return false;
    };
    let count = digits(after);
    if count == 0 {
        return false;
    }
    rest = &after[count..];
    if rest.is_empty() {
        return true;
    }
    match rest.strip_prefix("vf").or_else(|| rest.strip_prefix("sf")) {
        Some(after) => !after.is_empty() && digits(after) == after.len(),
        None => false,
    }
}

/// The port a switchdev representor represents (verification round 1,
/// F1): its `phys_port_name` where that is a PCI function port name and
/// the interface states a `phys_switch_id`. A function port name with no
/// switch identifier is no layout the kernel writes, and the kind is
/// unknown rather than guessed.
fn switchdev_representor(entry: &Path) -> Result<Option<String>, InterfaceGap> {
    let Some(port) = optional_net_attribute(entry, "phys_port_name")? else {
        return Ok(None);
    };
    if !is_function_port_name(&port) {
        return Ok(None);
    }
    match optional_net_attribute(entry, "phys_switch_id")? {
        Some(_) => Ok(Some(port)),
        None => Err(InterfaceGap::Missing(
            "phys_switch_id beside a representor's phys_port_name",
        )),
    }
}

/// The identity of a parent device's directory: its device and inode.
type ParentKey = (u64, u64);

/// Each parent device's `net/` listing, read at most once per sample
/// (verification round 2, F1), whatever the number of its functions: so a
/// sample lists `net/` directories in time linear in the interfaces read
/// plus the entries of the distinct parents, never functions x entries.
#[derive(Debug, Default)]
struct ParentListings {
    listed: HashMap<ParentKey, Result<Vec<String>, InterfaceGap>>,
    /// Directories listed this sample, and the entries read from them.
    cost: ParentCost,
}

/// What one sample spent on parent devices' `net/` directories
/// (verification round 2, F1).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ParentCost {
    /// `net/` directories listed: at most one per distinct parent.
    pub listings: usize,
    /// Entries read from them.
    pub entries: usize,
}

/// The kind and identity of every interface of one read from the sysfs
/// network directory `root` (or `NotProvided` without one), with duplicate
/// indices refused and each function's added parent interface named, and
/// what the parent listings cost.
pub fn read_net_topologies(
    root: Option<&Path>,
    interfaces: &[NetCounters],
) -> (Vec<Result<NetTopology, InterfaceGap>>, ParentCost) {
    let mut listings = ParentListings::default();
    let mut topologies: Vec<Result<NetTopology, InterfaceGap>> = interfaces
        .iter()
        .map(|counters| match root {
            Some(root) => read_net_topology(root, &counters.name, &mut listings),
            None => Err(InterfaceGap::NotProvided),
        })
        .collect();
    refuse_duplicate_indices(&mut topologies);
    resolve_functions(interfaces, &mut topologies, &listings);
    (topologies, listings.cost)
}

/// Whether the hardware behind `entry` is a function of another device
/// (verification round 1, F1): an SR-IOV virtual function (its `device`
/// has a `physfn` link to its physical function) or an auxiliary-bus
/// sub-function (its `device` sits inside its parent device). Returns
/// whether it is SR-IOV and its parent directory's identity; the parent's
/// `net/` directory is listed into `listings` the first time a function of
/// it is read, and [`resolve_functions`] compares it with the read.
fn parent_function(
    entry: &Path,
    bus: Option<&str>,
    listings: &mut ParentListings,
) -> Result<Option<(bool, ParentKey)>, InterfaceGap> {
    // Paths are followed by the kernel, links first: `device/physfn` is the
    // physical function's directory, and `device/..` the directory an
    // auxiliary device sits in. Nothing is resolved or written here.
    let device = entry.join("device");
    let (sr_iov, parent) = match std::fs::metadata(device.join("physfn")) {
        Ok(_) => (true, device.join("physfn")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if bus != Some("auxiliary") {
                return Ok(None);
            }
            (false, device.join(".."))
        }
        Err(error) => {
            return Err(InterfaceGap::Unread {
                attribute: "device/physfn",
                reason: reason_for(&error),
            })
        }
    };
    let key = match std::fs::metadata(&parent) {
        Ok(metadata) => (metadata.dev(), metadata.ino()),
        Err(error) => {
            return Err(InterfaceGap::Unread {
                attribute: "parent device",
                reason: reason_for(&error),
            })
        }
    };
    if !listings.listed.contains_key(&key) {
        listings.cost.listings += 1;
        let listed = list_parent_net(&parent, &mut listings.cost.entries);
        listings.listed.insert(key, listed);
    }
    match &listings.listed[&key] {
        Ok(_) => Ok(Some((sr_iov, key))),
        Err(gap) => Err(gap.clone()),
    }
}

/// The interfaces a parent device's `net/` directory names, sorted, at most
/// [`MAX_PARENT_NET_ENTRIES`]; `entries` counts what was read.
fn list_parent_net(parent: &Path, entries: &mut usize) -> Result<Vec<String>, InterfaceGap> {
    let mut names = Vec::new();
    match std::fs::read_dir(parent.join("net")) {
        Ok(listing) => {
            for (count, item) in listing.enumerate() {
                if count == MAX_PARENT_NET_ENTRIES {
                    return Err(InterfaceGap::Unusable("parent device's net directory"));
                }
                *entries += 1;
                let item = item.map_err(|error| InterfaceGap::Unread {
                    attribute: "parent device's net directory",
                    reason: reason_for(&error),
                })?;
                names.push(item.file_name().to_string_lossy().into_owned());
            }
        }
        // A parent with no interface (bound to another driver, or its
        // interface in another namespace): nothing here counts this one.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(InterfaceGap::Unread {
                attribute: "parent device's net directory",
                reason: reason_for(&error),
            })
        }
    }
    names.sort();
    Ok(names)
}

/// Names, for each function read, the first interface of its parent device
/// that this read adds as hardware (verification round 1, F1). Its
/// counters may already include the function's traffic (an mlx5 uplink in
/// switchdev mode counts its port, so every VF's traffic to the wire; a
/// legacy-mode PF counts its own vport only): which, sysfs does not say, so
/// the total names both instead of guessing.
///
/// Each distinct parent's listing is searched once (verification round 2):
/// linear in its entries, however many functions it has.
fn resolve_functions(
    interfaces: &[NetCounters],
    topologies: &mut [Result<NetTopology, InterfaceGap>],
    listings: &ParentListings,
) {
    let hardware: std::collections::HashSet<&str> = interfaces
        .iter()
        .zip(topologies.iter())
        .filter(|(_, topology)| {
            matches!(
                topology,
                Ok(NetTopology {
                    kind: NetKind::Hardware { .. },
                    ..
                })
            )
        })
        .map(|(counters, _)| counters.name.as_str())
        .collect();
    let mut added_of: HashMap<ParentKey, Option<String>> = HashMap::new();
    let mut found: Vec<Option<String>> = Vec::with_capacity(topologies.len());
    for topology in topologies.iter() {
        found.push(match topology {
            Ok(NetTopology {
                kind: NetKind::Function { parent, .. },
                ..
            }) => added_of
                .entry(*parent)
                .or_insert_with(|| match listings.listed.get(parent) {
                    Some(Ok(names)) => names
                        .iter()
                        .find(|name| hardware.contains(name.as_str()))
                        .cloned(),
                    _ => None,
                })
                .clone(),
            _ => None,
        });
    }
    for (topology, parent) in topologies.iter_mut().zip(found) {
        if let Ok(NetTopology {
            kind: NetKind::Function { of, .. },
            ..
        }) = topology
        {
            *of = parent;
        }
    }
}

/// Makes unknown every interface whose index another interface of the same
/// read states (PX-056): sysfs changed between the reads, and neither can
/// be told apart by its index.
fn refuse_duplicate_indices(topologies: &mut [Result<NetTopology, InterfaceGap>]) {
    let mut seen: HashMap<u32, usize> = HashMap::new();
    for topology in topologies.iter().flatten() {
        *seen.entry(topology.ifindex).or_default() += 1;
    }
    for topology in topologies.iter_mut() {
        if let Ok(read) = topology {
            if seen.get(&read.ifindex).copied().unwrap_or(0) > 1 {
                *topology = Err(InterfaceGap::DuplicateIndex(read.ifindex));
            }
        }
    }
}

/// Whether the sysfs network directory lists exactly the interfaces of
/// `/proc/net/dev` (PX-056). Interface entries are links (or directories);
/// a plain file such as `bonding_masters` is not an interface. Bounded by
/// [`MAX_NET_ROOT_ENTRIES`]: a longer listing says there may be more, or,
/// where every entry within the bound matched, that it could not be listed
/// whole.
fn check_net_root(root: &Path, interfaces: &[NetCounters]) -> SysfsCheck {
    let listed: std::collections::HashSet<&str> = interfaces
        .iter()
        .map(|interface| interface.name.as_str())
        .collect();
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => return SysfsCheck::Unlisted(reason_for(&error)),
    };
    let mut others: Option<SysfsOnly> = None;
    for (count, entry) in entries.enumerate() {
        if count == MAX_NET_ROOT_ENTRIES {
            // Entries past the bound were not checked: with others found,
            // there may be more; with none found, the check is incomplete.
            return match others {
                Some(others) => SysfsCheck::Others(SysfsOnly {
                    at_least: true,
                    ..others
                }),
                None => SysfsCheck::Unlisted(MissingReason::Unavailable),
            };
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => return SysfsCheck::Unlisted(reason_for(&error)),
        };
        let is_interface = entry
            .file_type()
            .map(|kind| kind.is_symlink() || kind.is_dir())
            .unwrap_or(true);
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !is_interface || listed.contains(name.as_ref()) {
            continue;
        }
        match &mut others {
            Some(others) => others.count += 1,
            None => {
                others = Some(SysfsOnly {
                    first: printable_identifier(&name).unwrap_or_else(|| REPLACEMENT_NAME.into()),
                    count: 1,
                    at_least: false,
                })
            }
        }
    }
    match others {
        Some(others) => SysfsCheck::Others(others),
        None => SysfsCheck::Matches,
    }
}

/// Reads the inspector's details of one instance this source listed (PX-013).
///
/// Nothing here enumerates: a key names the one record directory that is
/// opened, and only a key this source minted, with a known PID and a Linux
/// creation token, is read at all. The directory is opened once — pinned where
/// the reader's own procfs can name an open directory (see `RecordAccess`) —
/// and its `stat` is read through it. That line is the instance asked for only
/// if its start time (field 22) equals the key's creation token; any other line
/// is a newcomer under a reused PID, reported as the asked-for instance having
/// ended, and none of its fields is shown. State (field 3) and parent (field 4)
/// come from that same line, and the start time from the token itself.
///
/// The command line, executable and working directory (PX-014) are read next,
/// through the same directory, and the `stat` line is read once more: unless
/// it still carries the key's start time, the instance has ended (or its record
/// can no longer be confirmed) and nothing that was read is returned.
#[derive(Debug, Clone)]
pub struct ProcFsDetails {
    root: PathBuf,
    source: SourceId,
    anchored: bool,
}

impl DetailSource for ProcFsDetails {
    fn read_details(&self, target: &ProcessKey) -> DetailRead {
        if !self.anchored || target.source != self.source {
            return DetailRead::Unreadable(MissingReason::Unavailable);
        }
        let (Observed::Known(pid), CreationToken::LinuxBootTicks(start_ticks)) =
            (&target.pid, &target.creation)
        else {
            return DetailRead::Unreadable(MissingReason::Unavailable);
        };
        let directory =
            match RecordDir::open(self.root.join(pid.to_string()), record_access(&self.root)) {
                Ok(directory) => directory,
                Err(error) if ended(&error) => return DetailRead::Ended,
                Err(error) => return DetailRead::Unreadable(reason_for(&error)),
            };
        let bytes = match directory.read("stat") {
            Ok(bytes) => bytes,
            Err(error) if ended(&error) => return DetailRead::Ended,
            Err(error) => return DetailRead::Unreadable(reason_for(&error)),
        };
        let Some(stat) = parse_stat(*pid, &bytes) else {
            return DetailRead::Unreadable(MissingReason::Unavailable);
        };
        if stat.start_ticks != *start_ticks {
            return DetailRead::Ended;
        }
        // A thread's own state and start time come from its own task record,
        // which must still carry the thread's start time; its command line is
        // its process's (PX-019).
        let own = match &target.thread {
            None => None,
            Some(ThreadIdentity {
                tid,
                creation: CreationToken::LinuxBootTicks(thread_ticks),
            }) => {
                let bytes = match directory.read(&format!("task/{tid}/stat")) {
                    Ok(bytes) => bytes,
                    Err(error) if ended(&error) => return DetailRead::Ended,
                    Err(error) => return DetailRead::Unreadable(reason_for(&error)),
                };
                match parse_stat(*tid, &bytes) {
                    Some(thread) if thread.start_ticks == *thread_ticks => Some(thread),
                    Some(_) => return DetailRead::Ended,
                    None => return DetailRead::Unreadable(MissingReason::Unavailable),
                }
            }
            Some(_) => return DetailRead::Unreadable(MissingReason::Unavailable),
        };
        let mut command = read_command(&directory, &stat);
        // Read the record again: what was read is this instance's only if the
        // record still is. A kernel procfs binds a pinned directory to its
        // instance, so this confirms it is still alive; read by name, it also
        // proves the PID named this instance throughout, because an instance
        // that ended never comes back.
        match directory.read("stat") {
            Ok(bytes) => match parse_stat(*pid, &bytes) {
                Some(again) if again.start_ticks == *start_ticks => {}
                Some(_) => return DetailRead::Ended,
                None => command = CommandContext::missing(MissingReason::Unavailable),
            },
            Err(error) if ended(&error) => return DetailRead::Ended,
            Err(error) => command = CommandContext::missing(reason_for(&error)),
        }
        let described = own.unwrap_or(stat);
        let started = match read_auxv_entry(&self.root, parse_clock_ticks) {
            Observed::Known(rate) => Observed::Known(StartTime::from_ticks(
                described.start_ticks,
                rate,
                read_boot_time(&self.root.join("stat")),
            )),
            Observed::Missing(reason) => Observed::Missing(reason),
        };
        DetailRead::Read(ProcessDetails {
            state: described.state,
            parent: described.parent,
            started,
            command,
        })
    }
}

/// What [`read_threads`] reads with (PX-019): the scan's thread bound, the
/// clock and tick rate CPU intervals are measured with, and the previous
/// scan's thread baselines.
struct ThreadReader<'a> {
    limit: usize,
    clock: &'a dyn MonotonicClock,
    ticks_per_second: &'a Observed<u64>,
    previous: &'a HashMap<ThreadInstance, CpuBaseline>,
}

/// Reads the threads of `process`, whose record directory is `directory` and
/// whose start time is `started`, into `read` (PX-019).
///
/// The `task` directory is listed through the record's own handle, and each
/// thread's `task/<tid>/stat` is read through it too: the thread's name, its
/// own CPU counters (fields 14 and 15 of a task's line count that thread
/// alone), and its start time, the thread's creation token. Each thread record
/// is keyed by `process`'s key and the thread's TID and start time, carries
/// `process`'s owner, and states no resident memory of its own: a thread
/// shares its process's address space, so its process's figure is the only
/// one, and repeating it per thread would count it once per thread.
///
/// A thread that ended between the listing and its read is churn. A listing,
/// or a thread, that could not be read names the process in `read.unreadable`
/// once, so its earlier thread rows are kept rather than deleted; a listing
/// that is gone because the process itself has since ended names nothing. Once
/// `read` holds `reader.limit` records, the rest of the process's threads are
/// not read and the process is named in `read.capped`.
fn read_threads(
    directory: &RecordDir,
    process: &ProcessRecord,
    started: u64,
    reader: &ThreadReader<'_>,
    baselines: &mut HashMap<ThreadInstance, CpuBaseline>,
    read: &mut ThreadRecords,
) {
    let Observed::Known(pid) = process.key.pid else {
        return;
    };
    // Once per process, whether or not the ledger can still name it: a
    // ledger past its bound names nothing, and this process must still be
    // counted once, not once per thread it could not read.
    let mut counted = false;
    let mut unreadable = |read: &mut ThreadRecords, reason: MissingReason| {
        if !counted {
            counted = true;
            read.unreadable.record(pid);
            if reason == MissingReason::Denied {
                read.denied += 1;
            }
        }
    };
    let entries = match directory.list("task") {
        Ok(entries) => entries,
        // The process ended after its own reads: its threads went with it.
        Err(error) if ended(&error) && directory.confirms_exit(pid, started) => return,
        Err(error) => return unreadable(read, reason_for(&error)),
    };
    for entry in entries {
        let name = match entry {
            Ok(name) => name,
            Err(error) => {
                unreadable(read, reason_for(&error));
                continue;
            }
        };
        let Some(tid) = parse_pid(name.as_encoded_bytes()) else {
            continue;
        };
        if read.records.len() >= reader.limit {
            read.capped.record(pid);
            return;
        }
        let bytes = match directory.read(&format!("task/{tid}/stat")) {
            Ok(bytes) => bytes,
            Err(error) if ended(&error) => {
                read.vanished += 1;
                continue;
            }
            Err(error) => {
                unreadable(read, reason_for(&error));
                continue;
            }
        };
        let read_at = reader.clock.now();
        let Some(stat) = parse_stat(tid, &bytes) else {
            unreadable(read, MissingReason::Unavailable);
            continue;
        };
        let instance = (pid, started, tid, stat.start_ticks);
        let cpu = match stat.cpu_ticks {
            Some(ticks) => {
                let (usage, keep) = sample_cpu(
                    reader.previous.get(&instance),
                    CpuBaseline { ticks, at: read_at },
                    reader.ticks_per_second,
                );
                baselines.insert(instance, keep);
                usage
            }
            None => CpuUsage::Missing(MissingReason::Unavailable),
        };
        read.records.push(ProcessRecord {
            // The thread's own state, from its own `stat` (PX-092-G01).
            state: stat.state.clone(),
            key: ProcessKey {
                thread: Some(ThreadIdentity {
                    tid,
                    creation: CreationToken::LinuxBootTicks(stat.start_ticks),
                }),
                ..process.key.clone()
            },
            display_name: stat.display_name,
            // Per process, never per thread: see above.
            resident: Observed::Missing(MissingReason::Unavailable),
            cpu,
            owner: process.owner.clone(),
            // A thread's parent is its process; its own start time is read.
            lineage: Lineage {
                parent: Observed::Known(pid),
                started: Observed::Known(stat.start_ticks),
            },
            kind: Observed::Known(TaskKind::Thread),
        });
    }
}

/// Why the instance `stat` describes has no user memory, if it has none: a
/// zombie (state `Z`, or `X`/`x` while it is being reaped) or a kernel thread
/// (`PF_KTHREAD` in `flags`). Such a record's `cmdline` is empty and its `exe`
/// does not resolve, which is that, not an error (PX-014).
fn memoryless(stat: &StatFields) -> Option<Memoryless> {
    if let Observed::Known(state) = stat.state {
        if matches!(state.code(), 'Z' | 'X' | 'x') {
            return Some(Memoryless::Zombie);
        }
    }
    match stat.flags {
        Observed::Known(flags) if flags & PF_KTHREAD != 0 => Some(Memoryless::KernelThread),
        _ => None,
    }
}

/// The command line, executable and working directory of the record behind
/// `directory`, whose `stat` is `stat` (PX-014). Each is read, and can fail,
/// on its own: `cmdline` is world-readable, while `exe` and `cwd` need the
/// ptrace read access the kernel checks (`proc_fd_access_allowed`,
/// fs/proc/base.c), so another account's process normally shows its arguments
/// and denies its paths.
fn read_command(directory: &RecordDir, stat: &StatFields) -> CommandContext {
    let memoryless = memoryless(stat);
    let arguments = match directory
        .open_file("cmdline")
        .and_then(crate::command::Arguments::read)
    {
        Ok(arguments) if arguments.is_empty() => {
            memoryless.map_or(ArgumentsRead::Empty, ArgumentsRead::None)
        }
        Ok(arguments) => ArgumentsRead::Read(arguments),
        Err(error) => ArgumentsRead::Missing(reason_for(&error)),
    };
    let path = |file: &str| match directory.read_link(file) {
        Ok(target) => PathRead::server(target.as_os_str().as_bytes()),
        Err(error) if ended(&error) => memoryless.map_or(
            PathRead::Missing(MissingReason::Unavailable),
            PathRead::None,
        ),
        Err(error) => PathRead::Missing(reason_for(&error)),
    };
    CommandContext {
        arguments,
        executable: path("exe"),
        working_directory: path("cwd"),
    }
}

/// One entry of `root`'s own `self/auxv`, as `parse` reads it.
fn read_auxv_entry(root: &Path, parse: fn(&[u8]) -> Option<u64>) -> Observed<u64> {
    match read_bounded(&root.join("self/auxv")) {
        Ok(bytes) => match parse(&bytes) {
            Some(value) => Observed::Known(value),
            None => Observed::Missing(MissingReason::Unavailable),
        },
        Err(error) => Observed::Missing(reason_for(&error)),
    }
}

/// The boot time, in seconds since the epoch, on the `btime` line of the
/// `stat` file at `path` (`proc_stat(5)`; `show_stat`, fs/proc/stat.c).
///
/// The line follows the `cpu`, `intr` and `ctxt` lines, and `intr` grows with
/// the interrupt count, so the file is read line by line through one bound
/// ([`MAX_BOOT_TIME_SCAN_BYTES`]) and only the first [`BOOT_TIME_LINE_BYTES`]
/// of each line are examined. Exactly one `btime` line with one plain count is
/// accepted; anything else is unavailable, never zero.
fn read_boot_time(path: &Path) -> Observed<u64> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) => return Observed::Missing(reason_for(&error)),
    };
    let mut reader = BufReader::new(file.take(MAX_BOOT_TIME_SCAN_BYTES));
    let mut found = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut reader)
            .take(BOOT_TIME_LINE_BYTES)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => return Observed::Missing(reason_for(&error)),
        }
        if !line.ends_with(b"\n") {
            // Longer than any `btime` line, or cut by the scan bound: skip the
            // rest of it.
            if let Err(error) = reader.skip_until(b'\n') {
                return Observed::Missing(reason_for(&error));
            }
            continue;
        }
        let Some(rest) = line.strip_prefix(b"btime ") else {
            continue;
        };
        if found.is_some() {
            return Observed::Missing(MissingReason::Unavailable);
        }
        match parse_count(trim_ascii(rest)) {
            Some(seconds) => found = Some(seconds),
            None => return Observed::Missing(MissingReason::Unavailable),
        }
    }
    found.map_or(
        Observed::Missing(MissingReason::Unavailable),
        Observed::Known,
    )
}

/// Whether `self/ns/pid` — always the *reader's* active namespace — describes
/// the records of the scanned mount. Both proofs are required, and each rules
/// out a different real configuration: a mount that does not number this process
/// by its own PID is numbering its records elsewhere (a nested namespace that
/// inherited an outer `/proc`), and a mount that is not the procfs this process
/// runs under belongs to another namespace even when the two numberings happen
/// to agree (a bind-mounted host `/proc`).
fn readers_namespace_describes(numbers_this_process: bool, is_own_procfs: bool) -> bool {
    numbers_this_process && is_own_procfs
}

/// How a hostname read under a given mount may be published.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HostLabel {
    /// Not read through a procfs mount at all: the tree's own file answers for
    /// it, with nothing to qualify.
    Plain,
    /// Published as `<hostname>@uts:[inode]`.
    Qualified(String),
    /// Not an identity, with the reason to publish.
    Unidentifiable(&'static str),
}

/// Decides that, and is deliberately total.
///
/// A hostname is a property of the UTS namespace it was read in, never of the
/// listed processes, so it may only be published when that namespace can be
/// named. `"<hostname>@uts:unknown"` would be worse than withholding it: two
/// readers in *different* namespaces that happen to share a hostname would
/// receive byte-identical known host components, and their keys could alias —
/// the failure the qualifier exists to prevent, reintroduced by its own
/// fallback.
fn host_label(mount: MountKind, uts: Option<String>) -> HostLabel {
    match (mount, uts) {
        (MountKind::Tree, _) => HostLabel::Plain,
        (MountKind::Unproven, _) => HostLabel::Unidentifiable(
            "a procfs mount this scan cannot prove is its own, so its hostname would be the reader's",
        ),
        (MountKind::Own, Some(tag)) => HostLabel::Qualified(tag),
        (MountKind::Own, None) => HostLabel::Unidentifiable(
            "the reader's UTS namespace could not be named, so its hostname identifies nothing",
        ),
    }
}

/// The reader's UTS namespace, as a tag to qualify a hostname with.
///
/// `sys/kernel/hostname` is answered from the reading process's UTS namespace
/// whatever mount it is read through, so the name alone is not an identity of
/// the listed processes — only of the namespace it was read in. Naming that
/// namespace makes the value self-describing: two readers that disagree about
/// the hostname now disagree visibly, instead of both claiming to have named
/// the same machine.
fn uts_namespace_tag() -> Option<String> {
    let link = std::fs::read_link(Path::new(DEFAULT_PROC_ROOT).join("self/ns/uts")).ok()?;
    let inode = parse_namespace_of_kind(&link.to_string_lossy(), "uts")?;
    Some(format!("uts:[{inode}]"))
}

/// Resolves a root to the one tree this source will scan for its whole life.
///
/// An absolute root already names it. A relative root is joined to the working
/// directory *once*, because the scan happens later and a `chdir` in between
/// would otherwise point the same source — same identity, same status line — at
/// a different tree. With no working directory to join to (it was deleted),
/// there is no such tree: the answer is `None`, not the movable original.
///
/// The join is textual on purpose. `canonicalize` would require the root to
/// exist, when a missing root must still scan and report itself unreadable, and
/// it would resolve symlinks, collapsing two deliberately distinct roots into
/// one identity — the opposite of what this field is for.
fn anchor_root(root: &Path, working_directory: Option<&Path>) -> Option<PathBuf> {
    if root.is_absolute() {
        return Some(root.to_path_buf());
    }
    working_directory.map(|working| working.join(root))
}

/// The source identity of a root, lossless in that root's bytes.
///
/// `Path::display` replaces invalid UTF-8 with U+FFFD, so two roots differing
/// only in those bytes would share one `SourceId`, and their records could then
/// compare equal on every component — precisely the cross-root aliasing
/// [`ProcFsSource::with_root`] promises cannot happen. A path that is valid
/// UTF-8 keeps the readable form; anything else is hex-encoded under a distinct
/// prefix, so no byte sequence can reach the same identity by two routes.
fn source_id_for(root: &Path) -> SourceId {
    match root.as_os_str().to_str() {
        Some(text) => SourceId(format!("procfs:{text}")),
        None => {
            let bytes = root.as_os_str().as_encoded_bytes();
            let mut id = String::with_capacity("procfs-bytes:".len() + bytes.len() * 2);
            id.push_str("procfs-bytes:");
            for byte in bytes {
                let _ = write!(id, "{byte:02x}");
            }
            SourceId(id)
        }
    }
}

fn reason_for(error: &io::Error) -> MissingReason {
    match error.kind() {
        io::ErrorKind::PermissionDenied => MissingReason::Denied,
        _ => MissingReason::Unavailable,
    }
}

/// The source identity [`ProcFsSource::live`] stamps its keys with: the only
/// keys a process handle may be opened for (PX-029, [`crate::handle`]).
pub(crate) fn live_source_id() -> SourceId {
    source_id_for(Path::new(DEFAULT_PROC_ROOT))
}

pub(crate) fn read_bounded(path: &Path) -> io::Result<Vec<u8>> {
    // `/proc` files report size 0, so read through a hard byte bound instead.
    // Reading one byte past the bound is what separates "exactly this long" from
    // "cut here": a stat line cut mid-field still parses — first `(`, last `)`,
    // twenty whitespace fields — and would mint a *wrong* creation token, a
    // stable but false process identity, from the digits that happened to fit.
    // An oversized file is therefore an error, skipped with a reason, never a
    // silently shortened record.
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("exceeds the {MAX_FILE_BYTES} byte read bound"),
        ));
    }
    Ok(bytes)
}

/// Whether a read failed because the process it was reading no longer exists:
/// by path its PID's directory is gone (`ENOENT`), and through a pinned
/// directory the directory is still held but the instance it was opened on has
/// been reaped (`ESRCH`, or `ENOENT` when the lookup itself finds the task gone;
/// see [`RecordAccess`]). Either access can meet either error, and both are an
/// exit during the scan, never an unreadable record — for a record's `statm`,
/// once [`RecordDir::confirms_exit`] agrees.
pub(crate) fn ended(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(ESRCH)
}

/// Whether this reader can pin record directories under `root`: it opens the
/// root itself and checks that its own `/proc/self/fd/<n>` link reaches the very
/// directory it opened. Decided per scan, so a reader without that link reads by
/// name instead of taking every record's missing link for a process that ended.
fn record_access(root: &Path) -> RecordAccess {
    let Ok(directory) = open_directory(root) else {
        return RecordAccess::ByName;
    };
    match (std::fs::metadata(fd_link(&directory)), directory.metadata()) {
        (Ok(linked), Ok(opened))
            if linked.dev() == opened.dev() && linked.ino() == opened.ino() =>
        {
            RecordAccess::Pinned
        }
        _ => RecordAccess::ByName,
    }
}

/// Opens `path` only if it is a directory, without blocking on anything else.
///
/// The path is opened as `<path>/.`: resolving `.` beneath it requires `path`
/// to be a directory, so a FIFO, a socket or a regular file fails with
/// `ENOTDIR` before anything is opened — in one race-free call, with `std`
/// alone and no per-architecture `O_DIRECTORY` value. A plain `open(2)` of a
/// FIFO would instead wait for a writer, and stall the scan with it.
fn open_directory(path: &Path) -> io::Result<File> {
    File::open(path.join("."))
}

/// The reader's own name for an open handle, through its own procfs.
fn fd_link(handle: &File) -> PathBuf {
    Path::new(DEFAULT_PROC_ROOT).join(format!("self/fd/{}", handle.as_raw_fd()))
}

/// Accepts only a plain positive decimal PID directory name.
pub fn parse_pid(name: &[u8]) -> Option<u32> {
    if name.is_empty() || name.len() > 10 || !name.iter().all(u8::is_ascii_digit) {
        return None;
    }
    match std::str::from_utf8(name).ok()?.parse::<u32>().ok()? {
        0 => None,
        pid => Some(pid),
    }
}

pub(crate) fn parse_namespace(link: &str) -> Option<u64> {
    parse_namespace_of_kind(link, "pid")
}

fn parse_namespace_of_kind(link: &str, kind: &str) -> Option<u64> {
    let inner = link
        .strip_prefix(kind)?
        .strip_prefix(":[")?
        .strip_suffix(']')?;
    inner.parse().ok()
}

/// What one `/proc/<pid>/stat` line says about a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatFields {
    pub display_name: DisplayName,
    /// Field 22: start time in kernel clock ticks since boot. Mandatory — it is
    /// this record's creation token, and a record without one is not identified.
    pub start_ticks: u64,
    /// Fields 14 and 15 summed: user plus kernel CPU time in clock ticks, when
    /// both are plain counts and their sum fits. Optional where the creation
    /// token is not, because a metric is not an identity: an unreadable counter
    /// is an unread metric of an identified process, not a missing process, and
    /// it is reported unread rather than as zero.
    pub cpu_ticks: Option<u64>,
    /// Field 3: one printable character (PX-013). A field that is not exactly
    /// one is unread, never guessed.
    pub state: Observed<ProcessState>,
    /// Field 4: the parent PID, 0 for a task the kernel started (PX-013). A
    /// field that is not a plain count within `u32` is unread, never 0.
    pub parent: Observed<u32>,
    /// Field 9: the kernel's `PF_*` flags (PX-014), read only to recognise a
    /// kernel thread. A field that is not a plain count within `u32` is unread.
    pub flags: Observed<u32>,
    /// Field 20: the thread group's thread count (PX-019). A field that is not
    /// a plain count within `u32` is unread, never 0.
    pub threads: Observed<u32>,
}

/// Parses `comm`, the creation token, the CPU counters, the state and the
/// parent PID out of one `/proc/<pid>/stat` line.
///
/// `comm` is raw bytes wrapped in parentheses and may itself contain spaces,
/// parentheses, control characters and invalid UTF-8 (K1). Fields are therefore
/// located from the first `(` and the **last** `)`, never by splitting on
/// whitespace, so a hostile name cannot shift the field indices. The leading PID
/// field must also match the directory this line came from.
///
/// Field 24 (`rss`) is not read: the kernel fills it from `get_mm_rss`, an
/// approximate count on every kernel since 6.2, and resident memory comes from
/// `statm` instead (PX-005-G01).
pub fn parse_stat(pid: u32, bytes: &[u8]) -> Option<StatFields> {
    let open = bytes.iter().position(|byte| *byte == b'(')?;
    let close = bytes.iter().rposition(|byte| *byte == b')')?;
    if close < open {
        return None;
    }
    if parse_pid(trim_ascii(&bytes[..open])) != Some(pid) {
        return None;
    }
    let fields: Vec<&[u8]> = bytes[close + 1..]
        .split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty())
        .take(STARTTIME_FIELD_AFTER_COMM + 1)
        .collect();
    // Every field read here is an unsigned count: a negative or non-numeric
    // field is unread rather than reinterpreted.
    let count = |index: usize| {
        fields
            .get(index)
            .and_then(|field| std::str::from_utf8(field).ok())
            .and_then(|field| field.parse::<u64>().ok())
    };
    let start_ticks = count(STARTTIME_FIELD_AFTER_COMM)?;
    let cpu_ticks = count(UTIME_FIELD_AFTER_COMM)
        .zip(count(STIME_FIELD_AFTER_COMM))
        .and_then(|(user, system)| user.checked_add(system));
    let state = match fields.get(STATE_FIELD_AFTER_COMM) {
        Some([code]) => ProcessState::from_code(*code),
        _ => None,
    }
    .map_or(
        Observed::Missing(MissingReason::Unavailable),
        Observed::Known,
    );
    let parent = fields
        .get(PPID_FIELD_AFTER_COMM)
        .and_then(|field| parse_count(field))
        .and_then(|parent| u32::try_from(parent).ok())
        .map_or(
            Observed::Missing(MissingReason::Unavailable),
            Observed::Known,
        );
    let unsigned = |index: usize| {
        fields
            .get(index)
            .and_then(|field| parse_count(field))
            .and_then(|value| u32::try_from(value).ok())
            .map_or(
                Observed::Missing(MissingReason::Unavailable),
                Observed::Known,
            )
    };
    Some(StatFields {
        display_name: DisplayName::sanitize(&bytes[open + 1..close]),
        start_ticks,
        cpu_ticks,
        state,
        parent,
        flags: unsigned(FLAGS_FIELD_AFTER_COMM),
        threads: unsigned(THREADS_FIELD_AFTER_COMM),
    })
}

/// The `resident` page count of one `/proc/<pid>/statm` line, if the line is
/// exactly what the kernel writes: [`STATM_FIELDS`] plain decimal counts, each
/// fitting a `u64`, separated by single spaces and ended by one newline.
///
/// Anything else is refused as a whole rather than read in part — a field too
/// many or too few, a sign, a non-digit, a count past `u64`, a doubled or
/// leading space, a missing newline — because a count taken from a line that is
/// not the kernel's is not a count of anything. A refused line is an unread
/// metric, never a zero.
fn parse_statm_resident(bytes: &[u8]) -> Option<u64> {
    let line = bytes.strip_suffix(b"\n")?;
    let mut fields = line.split(|byte| *byte == b' ');
    let mut counts = [0u64; STATM_FIELDS];
    for count in &mut counts {
        *count = parse_count(fields.next()?)?;
    }
    if fields.next().is_some() {
        return None;
    }
    Some(counts[STATM_RESIDENT])
}

/// The effective UID on a `/proc/<pid>/status` `Uid:` line (PX-012; K1,
/// proc_pid_status(5)): the line is `Uid:` followed by the real, effective,
/// saved set and filesystem UIDs, separated by tabs. Exactly one such line,
/// with exactly four plain counts each within `u32`, is accepted; anything else
/// is an unread owner, never UID 0.
pub fn parse_status_uid(bytes: &[u8]) -> Option<u32> {
    let mut found = None;
    for line in bytes.split(|byte| *byte == b'\n') {
        let Some(rest) = line.strip_prefix(b"Uid:") else {
            continue;
        };
        if found.is_some() {
            return None;
        }
        let fields: Vec<&[u8]> = rest
            .split(|byte| *byte == b'\t' || *byte == b' ')
            .filter(|field| !field.is_empty())
            .collect();
        let [_, effective, _, _] = fields.as_slice() else {
            return None;
        };
        let mut uids = fields.iter().map(|field| parse_count(field));
        if uids.any(|uid| uid.is_none_or(|uid| uid > u64::from(u32::MAX))) {
            return None;
        }
        found = Some(u32::try_from(parse_count(effective)?).ok()?);
    }
    found
}

/// A plain unsigned decimal: digits only, at least one, fitting a `u64`.
fn parse_count(field: &[u8]) -> Option<u64> {
    if field.is_empty() || !field.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(field).ok()?.parse().ok()
}

/// The value of `wanted` in an auxiliary vector, if the vector carries one.
///
/// The vector is pairs of native-endian `unsigned long` words, terminated by
/// [`AT_NULL`] (K1). The word size is this target's pointer width, so a 32-bit
/// build reads the 32-bit vector a 32-bit kernel writes. A trailing partial word
/// ends the walk: half a word is not a value.
fn auxv_value(bytes: &[u8], wanted: u64) -> Option<u64> {
    let word = std::mem::size_of::<usize>();
    for pair in bytes.chunks_exact(word * 2) {
        let read = |slice: &[u8]| {
            let mut native = [0u8; std::mem::size_of::<usize>()];
            native.copy_from_slice(slice);
            usize::from_ne_bytes(native) as u64
        };
        let key = read(&pair[..word]);
        if key == AT_NULL {
            return None;
        }
        if key == wanted {
            return Some(read(&pair[word..]));
        }
    }
    None
}

/// The page size an auxiliary vector reports, if it reports a believable one.
///
/// A value that is not a power of two, or is outside [`MIN_PAGE_SIZE`] ..=
/// [`MAX_PAGE_SIZE`], is refused rather than used. Multiplying a page count by a
/// wrong page size would publish a confident, wrong byte count for every process
/// on the host, which is worse than reporting the metric unread.
fn parse_page_size(bytes: &[u8]) -> Option<u64> {
    auxv_value(bytes, AT_PAGESZ)
        .filter(|value| value.is_power_of_two() && (MIN_PAGE_SIZE..=MAX_PAGE_SIZE).contains(value))
}

/// The clock-tick rate an auxiliary vector reports, if it reports a believable
/// one: at least one tick per second and at most
/// [`MAX_CLOCK_TICKS_PER_SECOND`]. Zero would divide by nothing, and a wrong
/// rate would publish a confident, wrong percentage for every process.
fn parse_clock_ticks(bytes: &[u8]) -> Option<u64> {
    auxv_value(bytes, AT_CLKTCK).filter(|rate| (1..=MAX_CLOCK_TICKS_PER_SECOND).contains(rate))
}

/// A record's resident memory in bytes, or why this scan could not state it.
///
/// Both inputs are needed and neither is guessed: a page count with no page size
/// is not a byte count, and a page size with no count describes nothing. The
/// record's own reason is published before the mount's. The multiplication is
/// checked, so a kernel reporting an absurd count reports the metric unread
/// rather than a wrapped one.
fn resident_bytes(pages: Observed<u64>, page_size: &Observed<u64>) -> Observed<u64> {
    match (pages, page_size) {
        (Observed::Known(pages), Observed::Known(size)) => match pages.checked_mul(*size) {
            Some(bytes) => Observed::Known(bytes),
            None => Observed::Missing(MissingReason::Unavailable),
        },
        (Observed::Missing(reason), _) => Observed::Missing(reason),
        // The page size is a property of the scanned mount's kernel, so its
        // reason applies to every record equally.
        (_, Observed::Missing(reason)) => Observed::Missing(*reason),
    }
}

/// The CPU counters at the head of a `stat` file, or `None` when its first line
/// is not a `cpu` line the kernel writes (PX-007).
///
/// The first line sums every CPU (`for_each_possible_cpu` in `show_stat`,
/// fs/proc/stat.c); a `cpuN` line follows it for each CPU online
/// (`for_each_online_cpu`), and those are counted. Parsing stops at the first
/// line that is neither, after at most [`MAX_STAT_CPU_LINE_BYTES`] of it. The
/// file is read through an 8 KiB buffer, so less than one buffer past that
/// point is copied out, and the rest of it — an `intr` line that grows with the
/// interrupt count among it — is neither parsed nor copied out. At most
/// [`MAX_STAT_CPU_BYTES`] of `cpuN` lines are parsed: a count that would need
/// more is reported as unknown, never as the lines that happened to fit.
fn read_stat_cpu(path: &Path) -> io::Result<Option<SystemCpuCounters>> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    // One line at a time, each through its own bound: a line longer than any
    // `cpu` line is not one, and is examined no further than that bound.
    let mut next_line = |line: &mut Vec<u8>| {
        line.clear();
        (&mut reader)
            .take(MAX_STAT_CPU_LINE_BYTES)
            .read_until(b'\n', line)
    };
    next_line(&mut line)?;
    let Some((busy, idle)) = parse_stat_cpu_line(&line) else {
        return Ok(None);
    };
    let (mut cpus, mut read, mut counted) = (0u32, 0usize, true);
    loop {
        let length = next_line(&mut line)?;
        if !(line.starts_with(b"cpu") && line.get(3).is_some_and(u8::is_ascii_digit)) {
            // The first line that is not a `cpuN` line, or the end of the file.
            break;
        }
        read += length;
        if !line.ends_with(b"\n") || read as u64 > MAX_STAT_CPU_BYTES {
            // Cut by a bound: this scan cannot say how many lines there are.
            counted = false;
            break;
        }
        match cpus.checked_add(1) {
            Some(more) => cpus = more,
            None => {
                counted = false;
                break;
            }
        }
    }
    Ok(Some(SystemCpuCounters {
        busy,
        idle,
        cpus: (counted && cpus > 0).then_some(cpus),
    }))
}

/// The busy and idle sums of one `stat` `cpu` line: `cpu`, then at least
/// [`STAT_CPU_FIELDS`] plain unsigned counts separated by spaces, ended by one
/// newline. A line with a sign, a non-digit, a count past `u64`, too few or too
/// many fields, or a sum past `u64` is refused whole.
fn parse_stat_cpu_line(line: &[u8]) -> Option<(u64, u64)> {
    let line = line.strip_suffix(b"\n")?;
    let mut fields = line
        .split(|byte| *byte == b' ')
        .filter(|field| !field.is_empty());
    if fields.next()? != b"cpu" {
        return None;
    }
    let mut counts = [0u64; STAT_CPU_FIELDS];
    let mut seen = 0usize;
    for field in fields {
        let count = parse_count(field)?;
        if let Some(slot) = counts.get_mut(seen) {
            *slot = count;
        }
        seen += 1;
        if seen > MAX_STAT_CPU_FIELDS {
            return None;
        }
    }
    if seen < STAT_CPU_FIELDS {
        return None;
    }
    let [user, nice, system, idle, iowait, irq, softirq, steal] = counts;
    let busy = [nice, system, irq, softirq, steal]
        .into_iter()
        .try_fold(user, u64::checked_add)?;
    Some((busy, idle.checked_add(iowait)?))
}

/// One `meminfo` field in bytes: the line `<key>:`, one or more spaces, a plain
/// count and ` kB` — kibibytes, as `show_val_kb` writes them
/// (fs/proc/meminfo.c) — or `None` if no line for `key` is that.
fn meminfo_bytes(meminfo: &[u8], key: &str) -> Option<u64> {
    kibibytes(meminfo_value(meminfo, key)?)
}

/// What follows `<key>:` on the first `meminfo` line for `key`, or `None` if
/// the file has no such line. A key is the whole text before the colon:
/// `Cached` is not `SwapCached`, and `Shmem` is not `ShmemHugePages`.
fn meminfo_value<'a>(meminfo: &'a [u8], key: &str) -> Option<&'a [u8]> {
    let line = meminfo.split(|byte| *byte == b'\n').find(|line| {
        line.strip_prefix(key.as_bytes())
            .is_some_and(|rest| rest.first() == Some(&b':'))
    })?;
    Some(&line[key.len() + 1..])
}

/// A `meminfo` value's plain count: one or more spaces, then digits to the
/// end of the line.
fn padded_count(value: &[u8]) -> Option<u64> {
    let digits = value.iter().position(|byte| *byte != b' ')?;
    if digits == 0 {
        return None;
    }
    parse_count(&value[digits..])
}

/// A `meminfo` value in bytes: one or more spaces, a plain count and ` kB`.
fn kibibytes(value: &[u8]) -> Option<u64> {
    padded_count(value.strip_suffix(b" kB")?)?.checked_mul(1024)
}

/// A `meminfo` field a kernel may not write at all, read with `parse`:
/// `Ok(None)` where the file has no line for `key`, and unusable where it has
/// one that is not what the kernel writes. An absent field is never a zero.
fn meminfo_optional(
    meminfo: &[u8],
    key: &str,
    parse: fn(&[u8]) -> Option<u64>,
) -> Figure<Option<u64>> {
    match meminfo_value(meminfo, key) {
        None => Ok(None),
        Some(value) => parse(value).map(Some).ok_or(FigureGap::Unusable),
    }
}

/// The memory detail `meminfo` states (PX-054), field by field as written.
/// `MemTotal`, `MemFree`, `Buffers` and `Cached` are required; the four
/// fields a kernel may not write are optional, and a malformed line for any
/// of the eight refuses the whole detail, naming that field. No field is
/// compared with another here: [`crate::hostmem`] holds the accounting rules.
fn parse_memory_detail(meminfo: &[u8]) -> Result<MemoryDetail, MemoryDetailGap> {
    let required = |key| meminfo_bytes(meminfo, key).ok_or(MemoryDetailGap::unusable(key));
    let optional =
        |key| meminfo_optional(meminfo, key, kibibytes).map_err(|_| MemoryDetailGap::unusable(key));
    Ok(MemoryDetail {
        total: required("MemTotal")?,
        free: required("MemFree")?,
        available: optional("MemAvailable")?,
        buffers: required("Buffers")?,
        cached: required("Cached")?,
        shared: optional("Shmem")?,
        reclaimable_slab: optional("SReclaimable")?,
        swap_cached: optional("SwapCached")?,
    })
}

/// The default-size huge-page pool `meminfo` states (PX-054):
/// `HugePages_Total`, `HugePages_Free`, `HugePages_Rsvd` and `HugePages_Surp`
/// in pages and `Hugepagesize` in kB, which a kernel with huge-page support
/// writes together (`hugetlb_report_meminfo`) and one without writes none of.
/// None of the five is a host without huge-page support; some of them, or a
/// malformed one, is unusable. Other sizes are not in this file.
fn parse_meminfo_huge_pages(meminfo: &[u8]) -> Figure<HugePages> {
    let pages = |key| meminfo_optional(meminfo, key, padded_count);
    let fields = [
        pages("HugePages_Total")?,
        pages("HugePages_Free")?,
        pages("HugePages_Rsvd")?,
        pages("HugePages_Surp")?,
        meminfo_optional(meminfo, "Hugepagesize", kibibytes)?,
    ];
    match fields {
        [None, None, None, None, None] => Ok(HugePages::new(Vec::new(), false)),
        [Some(total), Some(free), Some(reserved), Some(surplus), Some(page_bytes)] => {
            Ok(HugePages::new(
                vec![HugePagePool {
                    page_bytes,
                    total,
                    free,
                    reserved,
                    surplus,
                }],
                false,
            ))
        }
        _ => Err(FigureGap::Unusable),
    }
}

/// The page size a pool directory is named for: `hugepages-<size>kB`, as the
/// kernel names each one (`hugetlb_add_hstate`), in bytes.
fn huge_page_directory_size(name: &[u8]) -> Option<u64> {
    let size = name.strip_prefix(b"hugepages-")?.strip_suffix(b"kB")?;
    parse_count(size)?.checked_mul(1024)
}

/// One pool counter: a plain count and a newline, as `sysfs_emit("%lu\n")`
/// writes it (mm/hugetlb_sysfs.c).
fn read_pool_count(path: &Path) -> io::Result<Option<u64>> {
    let bytes = read_bounded(path)?;
    Ok(bytes.strip_suffix(b"\n").and_then(parse_count))
}

/// Every huge-page pool listed under `root` (PX-054): one per
/// `hugepages-<size>kB` directory, each read from its `nr_hugepages`,
/// `free_hugepages`, `resv_hugepages` and `surplus_hugepages`.
///
/// `Err` is the listing itself failing, which the caller words (a root that
/// does not exist is a kernel without the directory, and falls back to
/// `meminfo`). A pool whose counter cannot be read or is not a count makes the
/// whole figure unread or unusable: a pool is never published in part, and a
/// counter that could not be read is never a zero. A pool of no pages has no
/// free, reserved or surplus page, so its other three counters are not read.
/// Entries that are not pool directories are ignored, and a directory with
/// more than [`MAX_HUGE_PAGE_ENTRIES`] entries is refused whole. Only the
/// [`crate::source::MAX_HUGE_PAGE_SIZES`] smallest sizes are opened; the
/// sizes beyond them are counted as unread ([`HugePages::with_unread_sizes`])
/// and never stated, as empty or otherwise.
fn read_huge_page_pools(root: &Path) -> io::Result<Figure<HugePages>> {
    let mut sizes = Vec::new();
    for (listed, entry) in std::fs::read_dir(root)?.enumerate() {
        if listed == MAX_HUGE_PAGE_ENTRIES {
            return Ok(Err(FigureGap::Unusable));
        }
        let name = entry?.file_name();
        if let Some(page_bytes) = huge_page_directory_size(name.as_bytes()) {
            sizes.push((page_bytes, name));
        }
    }
    sizes.sort();
    let unread = sizes
        .len()
        .saturating_sub(crate::source::MAX_HUGE_PAGE_SIZES);
    sizes.truncate(crate::source::MAX_HUGE_PAGE_SIZES);
    let mut pools = Vec::with_capacity(sizes.len());
    for (page_bytes, name) in sizes {
        let directory = root.join(&name);
        let count = |file: &str| match read_pool_count(&directory.join(file)) {
            Ok(Some(count)) => Ok(count),
            Ok(None) => Err(FigureGap::Unusable),
            Err(error) => Err(FigureGap::Unread(reason_for(&error))),
        };
        let read = || -> Figure<HugePagePool> {
            let total = count("nr_hugepages")?;
            if total == 0 {
                // A pool of no pages has no free, reserved or surplus page.
                return Ok(HugePagePool {
                    page_bytes,
                    total: 0,
                    free: 0,
                    reserved: 0,
                    surplus: 0,
                });
            }
            Ok(HugePagePool {
                page_bytes,
                total,
                free: count("free_hugepages")?,
                reserved: count("resv_hugepages")?,
                surplus: count("surplus_hugepages")?,
            })
        };
        match read() {
            Ok(pool) => pools.push(pool),
            Err(gap) => return Ok(Err(gap)),
        }
    }
    Ok(Ok(HugePages::new(pools, true).with_unread_sizes(unread)))
}

/// Memory as `meminfo` states it, or why it cannot be published: a missing or
/// malformed `MemTotal` or `MemAvailable`, a `MemTotal` of 0, or a
/// `MemAvailable` above `MemTotal` — none of which a kernel writes.
fn parse_memory(meminfo: &[u8]) -> Figure<MemoryFigures> {
    let total = meminfo_bytes(meminfo, "MemTotal").ok_or(FigureGap::Unusable)?;
    let available = meminfo_bytes(meminfo, "MemAvailable").ok_or(FigureGap::Unusable)?;
    if total == 0 || available > total {
        return Err(FigureGap::Unusable);
    }
    Ok(MemoryFigures { total, available })
}

/// Swap as `meminfo` states it. A `SwapTotal` of 0 with no free swap is a host
/// without swap; free swap above its total, or without one, is refused.
fn parse_swap(meminfo: &[u8]) -> Figure<SwapFigures> {
    let total = meminfo_bytes(meminfo, "SwapTotal").ok_or(FigureGap::Unusable)?;
    let free = meminfo_bytes(meminfo, "SwapFree").ok_or(FigureGap::Unusable)?;
    if free > total {
        return Err(FigureGap::Unusable);
    }
    Ok(SwapFigures { total, free })
}

/// A fixed-point count with exactly two decimals, as the kernel prints
/// `%lu.%02lu`, in hundredths.
fn parse_hundredths(field: &[u8]) -> Option<u64> {
    let dot = field.iter().position(|byte| *byte == b'.')?;
    let (whole, fraction) = (&field[..dot], &field[dot + 1..]);
    if fraction.len() != 2 {
        return None;
    }
    parse_count(whole)?
        .checked_mul(100)?
        .checked_add(parse_count(fraction)?)
}

/// Whole seconds since boot from an `uptime` line: two `%lu.%02lu` fields, the
/// uptime and the summed idle time, separated by one space and ended by one
/// newline (`uptime_proc_show`, fs/proc/uptime.c). The fraction is truncated.
fn parse_uptime(bytes: &[u8]) -> Option<u64> {
    let line = bytes.strip_suffix(b"\n")?;
    let mut fields = line.split(|byte| *byte == b' ');
    let uptime = parse_hundredths(fields.next()?)?;
    parse_hundredths(fields.next()?)?;
    if fields.next().is_some() {
        return None;
    }
    Some(uptime / 100)
}

/// The three load averages of a `loadavg` line: three `%lu.%02lu` fields, then
/// `runnable/threads` and the last PID, separated by single spaces and ended by
/// one newline (`loadavg_proc_show`, fs/proc/loadavg.c). Anything else is
/// refused whole.
fn parse_loadavg(bytes: &[u8]) -> Option<LoadAverages> {
    let line = bytes.strip_suffix(b"\n")?;
    let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
    let [one, five, fifteen, tasks, last_pid] = fields.as_slice() else {
        return None;
    };
    let (running, threads) = tasks.split_at(tasks.iter().position(|byte| *byte == b'/')?);
    parse_count(running)?;
    parse_count(&threads[1..])?;
    // `%d`: a PID namespace that has handed out none yet prints -1.
    parse_count(last_pid.strip_prefix(b"-").unwrap_or(*last_pid))?;
    Some(LoadAverages {
        one: parse_hundredths(one)?,
        five: parse_hundredths(five)?,
        fifteen: parse_hundredths(fifteen)?,
    })
}

fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(start, |index| index + 1);
    &bytes[start..end]
}

/// Test-only fault injection into one record's reads (PX-005-G01 review round
/// 1). A hook may answer, in place of the operation, before a record's directory
/// is opened (`"open"`) and before each of its files is read (the file's name).
/// A scan runs on its caller's thread, so a thread-local hook reaches exactly
/// the scan one test runs.
#[cfg(test)]
mod fault {
    use std::cell::RefCell;
    use std::io;
    use std::path::Path;

    type Hook = Box<dyn FnMut(&Path, &str) -> Option<io::Error>>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// Removes the hook when dropped, even when the test panics.
    #[must_use = "the hook is removed as soon as this guard is dropped"]
    pub(super) struct Installed;

    impl Drop for Installed {
        fn drop(&mut self) {
            HOOK.with(|slot| *slot.borrow_mut() = None);
        }
    }

    /// Installs `hook` on this thread until the returned guard is dropped.
    pub(super) fn install(
        hook: impl FnMut(&Path, &str) -> Option<io::Error> + 'static,
    ) -> Installed {
        HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
        Installed
    }

    /// The error the hook injects for `operation` on `record`, if any.
    pub(super) fn check(record: &Path, operation: &str) -> io::Result<()> {
        HOOK.with(|slot| {
            match slot
                .borrow_mut()
                .as_mut()
                .and_then(|hook| hook(record, operation))
            {
                Some(error) => Err(error),
                None => Ok(()),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    fn at(seconds: u64, ticks: u64) -> CpuBaseline {
        CpuBaseline {
            ticks,
            at: Duration::from_secs(seconds),
        }
    }

    const HZ: Observed<u64> = Observed::Known(100);

    #[test]
    fn a_first_sample_warms_up_and_becomes_the_baseline() {
        let (usage, keep) = sample_cpu(None, at(5, 900), &HZ);
        assert_eq!(usage, CpuUsage::WarmingUp);
        assert_eq!(keep, at(5, 900));
        // With no tick rate there will never be an interval to publish, so the
        // reason is published from the first sample on rather than a warm-up
        // that never ends.
        for reason in [MissingReason::Denied, MissingReason::Unavailable] {
            let (usage, keep) = sample_cpu(None, at(5, 900), &Observed::Missing(reason));
            assert_eq!(usage, CpuUsage::Missing(reason));
            assert_eq!(keep, at(5, 900), "the counter was still read");
        }
    }

    #[test]
    fn an_interval_is_the_counter_delta_over_the_monotonic_delta() {
        let (usage, keep) = sample_cpu(Some(&at(10, 1_000)), at(12, 1_100), &HZ);
        assert_eq!(
            usage,
            CpuUsage::Measured(CpuInterval {
                ticks: 100,
                ticks_per_second: 100,
                elapsed: Duration::from_secs(2),
            })
        );
        assert_eq!(keep, at(12, 1_100));
        assert_eq!(crate::metric::cpu_cell(&usage), "50.0%");
    }

    #[test]
    fn no_interval_is_published_where_none_was_measured() {
        let unavailable = CpuUsage::Missing(MissingReason::Unavailable);
        // The clock did not advance: no divisor. The older baseline is kept, so
        // the next scan measures across a real interval instead of warming up.
        let (usage, keep) = sample_cpu(Some(&at(10, 1_000)), at(10, 1_050), &HZ);
        assert_eq!((usage, keep), (unavailable, at(10, 1_000)));
        // The clock went backwards, which a real monotonic clock never does:
        // the old baseline belongs to a timeline that no longer applies.
        let (usage, keep) = sample_cpu(Some(&at(10, 1_000)), at(9, 1_050), &HZ);
        assert_eq!((usage, keep), (unavailable, at(9, 1_050)));
        // The counter went backwards: a reset, never a huge unsigned delta.
        let (usage, keep) = sample_cpu(Some(&at(10, 1_000)), at(11, 10), &HZ);
        assert_eq!((usage, keep), (unavailable, at(11, 10)));
        // A tick rate lost after the baseline was taken: the reason, not a value.
        let (usage, keep) = sample_cpu(
            Some(&at(10, 1_000)),
            at(11, 1_010),
            &Observed::Missing(MissingReason::Denied),
        );
        assert_eq!(
            (usage, keep),
            (CpuUsage::Missing(MissingReason::Denied), at(11, 1_010))
        );
    }

    #[test]
    fn only_a_different_observed_boot_or_namespace_invalidates_baselines() {
        let mut remembered = None;
        assert!(!identity_changed(
            &mut remembered,
            &Observed::Known(BootId("a".into()))
        ));
        assert!(!identity_changed(
            &mut remembered,
            &Observed::Known(BootId("a".into()))
        ));
        // An unreadable boot ID is not a reboot.
        assert!(!identity_changed(
            &mut remembered,
            &Observed::Missing(MissingReason::Unavailable)
        ));
        assert_eq!(remembered, Some(BootId("a".into())));
        assert!(identity_changed(
            &mut remembered,
            &Observed::Known(BootId("b".into()))
        ));
        assert_eq!(remembered, Some(BootId("b".into())));
    }

    #[test]
    fn the_tick_rate_is_read_from_the_auxiliary_vector_and_refused_when_implausible() {
        let vector = |entries: &[(u64, u64)]| {
            let mut bytes = Vec::new();
            for (key, value) in entries {
                bytes.extend_from_slice(&(*key as usize).to_ne_bytes());
                bytes.extend_from_slice(&(*value as usize).to_ne_bytes());
            }
            bytes
        };
        assert_eq!(
            parse_clock_ticks(&vector(&[
                (AT_PAGESZ, 4096),
                (AT_CLKTCK, 100),
                (AT_NULL, 0)
            ])),
            Some(100)
        );
        assert_eq!(
            parse_clock_ticks(&vector(&[(AT_CLKTCK, 1024), (AT_NULL, 0)])),
            Some(1024)
        );
        for refused in [
            vector(&[(AT_CLKTCK, 0), (AT_NULL, 0)]),
            vector(&[(AT_CLKTCK, MAX_CLOCK_TICKS_PER_SECOND + 1), (AT_NULL, 0)]),
            vector(&[(AT_NULL, 0), (AT_CLKTCK, 100)]),
            vector(&[(AT_PAGESZ, 4096), (AT_NULL, 0)]),
            Vec::new(),
        ] {
            assert_eq!(parse_clock_ticks(&refused), None);
        }
        // The page size is still found beside it.
        assert_eq!(
            parse_page_size(&vector(&[
                (AT_CLKTCK, 100),
                (AT_PAGESZ, 4096),
                (AT_NULL, 0)
            ])),
            Some(4096)
        );
    }

    #[test]
    fn cpu_counters_are_fields_14_and_15_and_an_unreadable_one_is_unread() {
        let line = |utime: &str, stime: &str| {
            let mut fields: Vec<String> = (4..=21).map(|field| field.to_string()).collect();
            fields[14 - 4] = utime.into();
            fields[15 - 4] = stime.into();
            format!("7 (a) b) S {} 900 4096 3 0\n", fields.join(" "))
        };
        let parsed = parse_stat(7, line("30", "12").as_bytes()).unwrap();
        assert_eq!(parsed.cpu_ticks, Some(42));
        assert_eq!(parsed.start_ticks, 900);
        for (utime, stime) in [("-1", "2"), ("x", "2"), ("2", "-5")] {
            let parsed = parse_stat(7, line(utime, stime).as_bytes()).unwrap();
            assert_eq!(parsed.cpu_ticks, None, "{utime} {stime}");
            // The identity is untouched by it.
            assert_eq!(parsed.start_ticks, 900);
        }
        let overflowing = format!("{}", u64::MAX);
        let parsed = parse_stat(7, line(&overflowing, "1").as_bytes()).unwrap();
        assert_eq!(parsed.cpu_ticks, None, "an overflowing sum is not wrapped");
    }

    #[test]
    fn statm_resident_is_the_second_of_exactly_seven_plain_counts() {
        assert_eq!(parse_statm_resident(b"557 256 252 8 0 88 0\n"), Some(256));
        // What the kernel writes for a task with no address space: a kernel
        // thread, a zombie. A known zero, as `stat` field 24 reported it.
        assert_eq!(parse_statm_resident(b"0 0 0 0 0 0 0\n"), Some(0));
        let widest = format!("1 {} 0 0 0 0 0\n", u64::MAX);
        assert_eq!(parse_statm_resident(widest.as_bytes()), Some(u64::MAX));
        let refused: [&[u8]; 17] = [
            b"",
            b"\n",
            b"557 256 252 8 0 88\n",
            b"557 256 252 8 0 88 0 0\n",
            b"557 256 252 8 0 88 0",
            b"557 -256 252 8 0 88 0\n",
            b"557 +256 252 8 0 88 0\n",
            b"557 many 252 8 0 88 0\n",
            b"557 18446744073709551616 252 8 0 88 0\n",
            b"557  256 252 8 0 88 0\n",
            b" 557 256 252 8 0 88 0\n",
            b"557 256 252 8 0 88 0 \n",
            b"557\t256 252 8 0 88 0\n",
            b"557 256 252 8 0 88 0\r\n",
            b"557 256 252 8 0 88 0\n\n",
            // Strict about every field, not only the one it publishes: a line
            // with any field that is not a count is not the kernel's line.
            b"557 256 252 8 x 88 0\n",
            b"557 256 252 8 0 88 -0\n",
        ];
        for line in refused {
            assert_eq!(
                parse_statm_resident(line),
                None,
                "{:?}",
                String::from_utf8_lossy(line)
            );
        }
    }

    #[test]
    fn only_a_process_that_is_gone_counts_as_ended() {
        assert!(ended(&io::Error::from(io::ErrorKind::NotFound)));
        assert!(ended(&io::Error::from_raw_os_error(ESRCH)));
        // Refused, failed or oversized reads are not exits: the record exists.
        assert!(!ended(&io::Error::from(io::ErrorKind::PermissionDenied)));
        assert!(!ended(&io::Error::from_raw_os_error(5)));
        assert!(!ended(&io::Error::new(
            io::ErrorKind::InvalidData,
            "exceeds the read bound"
        )));
    }

    #[test]
    fn this_reader_pins_record_directories_wherever_its_procfs_can_name_them() {
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "srtop-record-access-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&root).unwrap();
        let access = record_access(&root);
        std::fs::remove_dir(&root).unwrap();
        // Linux names an open directory through `/proc/self/fd/<n>`; no other
        // system this builds on does, and there every record is read by name.
        let expected = if cfg!(target_os = "linux") {
            RecordAccess::Pinned
        } else {
            RecordAccess::ByName
        };
        assert_eq!(access, expected);
        // A root that cannot be opened is read by name, and its scan reports the
        // root unreadable as it always has, rather than every record vanished.
        assert_eq!(record_access(&root), RecordAccess::ByName);
    }

    /// On a real kernel, a pinned directory is what makes a record's two reads
    /// one instance's: once the process it was opened on has been reaped, a read
    /// through it fails with `ESRCH` — it never reaches a newcomer under the same
    /// PID — and that failure is an exit, not an unreadable record. The worker is
    /// bounded and owned by this test, killed and reaped before the second read.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_pinned_directory_of_a_reaped_process_reads_as_ended() {
        use std::process::{Command, Stdio};
        let mut worker = Command::new("/bin/sleep")
            .arg("60")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("the test owns this worker");
        let root = Path::new(DEFAULT_PROC_ROOT);
        let access = record_access(root);
        let pid = worker.id();
        let opened = RecordDir::open(root.join(pid.to_string()), access);
        // The live worker's creation token, read the way a scan reads it.
        let alive = match &opened {
            Ok(directory) => directory.read("stat").and_then(|bytes| {
                directory.read("statm")?;
                parse_stat(pid, &bytes)
                    .map(|stat| stat.start_ticks)
                    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no stat line"))
            }),
            Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
        };
        let _ = worker.kill();
        let _ = worker.wait();
        let directory = opened.expect("the worker existed when its directory was opened");
        let start_ticks = alive.expect("a live worker's stat and statm are readable");
        let error = directory
            .read("statm")
            .expect_err("a reaped process has no statm");
        assert!(ended(&error), "{error:?}");
        if access == RecordAccess::Pinned {
            assert_eq!(error.raw_os_error(), Some(ESRCH), "{error:?}");
        }
        // And a scan confirms that exit (review round 1, W1): a reaped process's
        // pinned directory still resolves through the reader's own `/proc`, while
        // its `stat`, read again, is gone too.
        assert!(directory.reachable());
        assert!(directory.confirms_exit(pid, start_ticks));
    }

    /// A minimal `/proc`-shaped tree for the fault-injection tests: identity
    /// files, a 4 KiB page size, and one readable `stat` and `statm` per record
    /// (`statm` reports 3 resident pages).
    struct Tree(PathBuf);

    impl Tree {
        fn new(records: &[u32]) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "srtop-faults-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("sys/kernel/random")).unwrap();
            std::fs::write(root.join("sys/kernel/hostname"), "fault-host\n").unwrap();
            std::fs::write(root.join("sys/kernel/random/boot_id"), "boot-a\n").unwrap();
            std::fs::create_dir_all(root.join("self/ns")).unwrap();
            std::os::unix::fs::symlink("pid:[4026531836]", root.join("self/ns/pid")).unwrap();
            let auxv: Vec<u8> = [AT_PAGESZ, 4096, AT_NULL, 0]
                .iter()
                .flat_map(|word| (*word as usize).to_ne_bytes())
                .collect();
            std::fs::write(root.join("self/auxv"), auxv).unwrap();
            for pid in records {
                let directory = root.join(pid.to_string());
                std::fs::create_dir(&directory).unwrap();
                let fillers: Vec<String> = (4..=21).map(|field| field.to_string()).collect();
                let stat = format!(
                    "{pid} (worker) S {} {} 4096 0 0\n",
                    fillers.join(" "),
                    100 + pid
                );
                std::fs::write(directory.join("stat"), stat).unwrap();
                std::fs::write(directory.join("statm"), "10 3 1 1 0 1 0\n").unwrap();
                // Real UID 1000 + pid, effective UID 2000 + pid (PX-012).
                let (real, effective) = (1000 + pid, 2000 + pid);
                std::fs::write(
                    directory.join("status"),
                    format!("Name:\tworker\nUid:\t{real}\t{effective}\t{effective}\t{effective}\nGid:\t1\t1\t1\t1\n"),
                )
                .unwrap();
            }
            Self(root)
        }

        /// One scan of this tree, with `hook` injecting faults into its records.
        fn scan(
            &self,
            hook: impl FnMut(&Path, &str) -> Option<io::Error> + 'static,
        ) -> ProcessSnapshot {
            let _faults = fault::install(hook);
            ProcFsSource::with_root(&self.0).snapshot()
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn record_pid(record: &Path) -> Option<u32> {
        record.file_name()?.to_str()?.parse().ok()
    }

    fn published(snapshot: &ProcessSnapshot) -> Vec<u32> {
        snapshot
            .records
            .iter()
            .filter_map(|record| match record.key.pid {
                Observed::Known(pid) => Some(pid),
                Observed::Missing(_) => None,
            })
            .collect()
    }

    /// What a path answers once its process is gone.
    fn gone() -> io::Error {
        io::Error::from(io::ErrorKind::NotFound)
    }

    /// What a pinned directory answers once its process has been reaped.
    fn reaped() -> io::Error {
        io::Error::from_raw_os_error(ESRCH)
    }

    /// Review round 1, W3: a record whose directory is gone before it could be
    /// opened — by path (`ENOENT`), or reaped in that instant (`ESRCH`) — is
    /// ordinary churn. It is counted as vanished, never as an unreadable record,
    /// and the scan stays complete.
    #[test]
    fn a_record_gone_before_its_directory_opens_is_churn_and_the_scan_stays_complete() {
        let tree = Tree::new(&[10, 20, 30]);
        let snapshot = tree.scan(|record, operation| match (record_pid(record), operation) {
            (Some(20), "open") => Some(gone()),
            (Some(30), "open") => Some(reaped()),
            _ => None,
        });
        assert_eq!(published(&snapshot), vec![10]);
        assert_eq!(snapshot.vanished, 2);
        assert_eq!(snapshot.completeness, Completeness::Complete);
        assert!(snapshot.completeness.issues().is_empty());
    }

    /// Review round 1, W3: the same for a process reaped between its directory's
    /// open and its `stat` read — `ESRCH` through a pinned directory, `ENOENT` by
    /// path. Ordinary churn keeps the scan complete.
    #[test]
    fn a_process_reaped_between_its_open_and_its_stat_is_churn_and_the_scan_stays_complete() {
        let tree = Tree::new(&[10, 20, 30]);
        let snapshot = tree.scan(|record, operation| match (record_pid(record), operation) {
            (Some(20), "stat") => Some(gone()),
            (Some(30), "stat") => Some(reaped()),
            _ => None,
        });
        assert_eq!(published(&snapshot), vec![10]);
        assert_eq!(snapshot.vanished, 2);
        assert_eq!(snapshot.completeness, Completeness::Complete);
        assert!(snapshot.completeness.issues().is_empty());
    }

    /// PX-014: what is read of a record's command line belongs to the key's
    /// instance only if its `stat` still carries the key's start time after
    /// the read. A newcomer that takes the PID while the arguments are read
    /// makes the asked-for instance ended, and none of it is returned; a
    /// second `stat` that cannot be read keeps the state and parent but none of
    /// the command. Each link fails on its own: a denied `exe` and a vanished
    /// `cwd` beside arguments that read.
    #[test]
    fn a_command_read_across_a_pid_reuse_is_ended_and_each_part_fails_on_its_own() {
        let tree = Tree::new(&[10, 20, 30]);
        for pid in [10, 20, 30] {
            let directory = tree.0.join(pid.to_string());
            std::fs::write(directory.join("cmdline"), b"worker\0--token=s3cret\0").unwrap();
            std::os::unix::fs::symlink("/usr/bin/worker", directory.join("exe")).unwrap();
            std::os::unix::fs::symlink("/srv", directory.join("cwd")).unwrap();
        }
        let mut source = ProcFsSource::with_root(&tree.0);
        let snapshot = source.snapshot();
        let key = |pid: u32| {
            snapshot
                .records
                .iter()
                .find(|record| record.key.pid == Observed::Known(pid))
                .unwrap()
                .key
                .clone()
        };
        let details = source.details_reader();
        let stat_of_10 = tree.0.join("10/stat");
        let fillers: Vec<String> = (4..=21).map(|field| field.to_string()).collect();
        let newcomer = format!("10 (newcomer) S {} 999 4096 0 0\n", fillers.join(" "));
        let mut stat_reads_of_30 = 0;
        let _faults = fault::install(move |record, operation| {
            match (record_pid(record), operation) {
                // A newcomer takes PID 10 while its arguments are read.
                (Some(10), "cmdline") => {
                    std::fs::write(&stat_of_10, &newcomer).unwrap();
                    None
                }
                (Some(20), "exe") => Some(io::Error::from(io::ErrorKind::PermissionDenied)),
                (Some(20), "cwd") => Some(gone()),
                (Some(30), "stat") => {
                    stat_reads_of_30 += 1;
                    (stat_reads_of_30 > 1).then(|| io::Error::from(io::ErrorKind::PermissionDenied))
                }
                _ => None,
            }
        });
        assert_eq!(details.read_details(&key(10)), DetailRead::Ended);
        let DetailRead::Read(read) = details.read_details(&key(20)) else {
            panic!("record 20 reads")
        };
        let ArgumentsRead::Read(arguments) = &read.command.arguments else {
            panic!("record 20's arguments read")
        };
        let raw: Vec<&[u8]> = arguments.entries().iter().map(|a| a.raw()).collect();
        assert_eq!(raw, [&b"worker"[..], b"--token=s3cret"]);
        assert_eq!(
            read.command.executable,
            PathRead::Missing(MissingReason::Denied)
        );
        assert_eq!(
            read.command.working_directory,
            PathRead::Missing(MissingReason::Unavailable)
        );
        let DetailRead::Read(unconfirmed) = details.read_details(&key(30)) else {
            panic!("record 30's first stat reads")
        };
        assert_eq!(
            unconfirmed.state,
            Observed::Known(ProcessState::from_code(b'S').unwrap())
        );
        assert_eq!(
            unconfirmed.command,
            CommandContext::missing(MissingReason::Denied)
        );
    }

    /// Review round 1, W1: a `statm` that answers as if its process were gone is
    /// an exit only when the process is gone too. Record 20's `stat` still reads,
    /// so its resident memory is an unread field of a published record; record
    /// 30's `stat`, read again, is gone as well, so 30 vanished.
    #[test]
    fn a_missing_statm_is_an_exit_only_when_the_records_stat_is_gone_too() {
        let tree = Tree::new(&[10, 20, 30]);
        let mut stat_reads_of_30 = 0;
        let snapshot = tree.scan(
            move |record, operation| match (record_pid(record), operation) {
                (Some(20), "statm") => Some(reaped()),
                (Some(30), "statm") => Some(gone()),
                (Some(30), "stat") => {
                    stat_reads_of_30 += 1;
                    (stat_reads_of_30 > 1).then(reaped)
                }
                _ => None,
            },
        );
        assert_eq!(published(&snapshot), vec![10, 20]);
        assert_eq!(snapshot.records[0].resident, Observed::Known(3 * 4096));
        assert_eq!(
            snapshot.records[1].resident,
            Observed::Missing(MissingReason::Unavailable)
        );
        assert_eq!(snapshot.vanished, 1);
        assert_eq!(snapshot.completeness, Completeness::Complete);
    }

    /// PX-012: the owner is the effective UID of the record's `status`, read
    /// through the same directory as its `stat`. A `status` that is gone while
    /// the record's `stat` still reads is an unread owner; one that is gone
    /// with its `stat` is an exit; a refused one is a denied owner. None of them
    /// is ever UID 0.
    #[test]
    fn an_unread_owner_is_missing_or_an_exit_and_never_uid_zero() {
        let tree = Tree::new(&[10, 20, 30, 40]);
        let mut stat_reads_of_30 = 0;
        let snapshot = tree.scan(
            move |record, operation| match (record_pid(record), operation) {
                (Some(10), "status") => Some(io::Error::from(io::ErrorKind::PermissionDenied)),
                (Some(20), "status") => Some(reaped()),
                (Some(30), "status") => Some(gone()),
                (Some(30), "stat") => {
                    stat_reads_of_30 += 1;
                    (stat_reads_of_30 > 1).then(reaped)
                }
                _ => None,
            },
        );
        assert_eq!(published(&snapshot), vec![10, 20, 40]);
        let owners: Vec<Observed<u32>> = snapshot
            .records
            .iter()
            .map(|record| record.owner.clone())
            .collect();
        assert_eq!(
            owners,
            vec![
                Observed::Missing(MissingReason::Denied),
                Observed::Missing(MissingReason::Unavailable),
                Observed::Known(2040),
            ]
        );
        assert_eq!(snapshot.vanished, 1);
        assert_eq!(snapshot.completeness, Completeness::Complete);
    }

    #[test]
    fn the_owner_is_the_effective_uid_of_exactly_one_uid_line() {
        let line = |text: &str| parse_status_uid(text.as_bytes());
        assert_eq!(
            line("Name:\tx\nUid:\t1000\t1001\t1002\t1003\nGid:\t5\t5\t5\t5\n"),
            Some(1001)
        );
        assert_eq!(line("Uid:\t0\t0\t0\t0\n"), Some(0));
        assert_eq!(
            line("Uid:\t4294967295\t4294967294\t1\t1\n"),
            Some(4_294_967_294)
        );
        // No line, a short or long line, a sign, a value past u32, two lines.
        for refused in [
            "Name:\tx\n",
            "Uid:\t1000\n",
            "Uid:\t1\t2\t3\n",
            "Uid:\t1\t2\t3\t4\t5\n",
            "Uid:\t1\t-2\t3\t4\n",
            "Uid:\t1\t4294967296\t3\t4\n",
            "Uid:\t1\t2\t3\t4\nUid:\t1\t2\t3\t4\n",
            "Uid:\t1\t2x\t3\t4\n",
        ] {
            assert_eq!(line(refused), None, "{refused:?}");
        }
    }

    /// Review round 1, W1: through a pinned directory an exit is confirmed only
    /// while the directory is still reachable. A pin whose link no longer
    /// resolves — the reader's own `/proc` gone mid-scan — confirms nothing,
    /// whatever its files answer, because that failure is the reader's and not
    /// the record's. By name there is no link to lose, and a `stat` that still
    /// reads confirms no exit either.
    #[test]
    fn an_exit_is_not_confirmed_through_a_pin_the_reader_can_no_longer_reach() {
        let tree = Tree::new(&[10]);
        let unreachable = RecordDir {
            // A descriptor number no process can hold, so its link resolves
            // nowhere, here or on a system with no `/proc` at all.
            base: Path::new(DEFAULT_PROC_ROOT).join(format!("self/fd/{}", i32::MAX)),
            pin: Some(File::open(&tree.0).unwrap()),
            record: tree.0.join("10"),
        };
        // The tree's record 10 started at tick 110.
        assert!(!unreachable.reachable());
        assert!(!unreachable.confirms_exit(10, 110));
        let by_name = RecordDir {
            base: tree.0.join("10"),
            pin: None,
            record: tree.0.join("10"),
        };
        assert!(by_name.reachable());
        assert!(!by_name.confirms_exit(10, 110), "its stat still reads");
    }

    /// Review round 2, R2-W1: a `stat` read again decides an exit by process
    /// instance, never by PID. Gone, or naming another start time under the same
    /// PID, the instance ended; the same start time is the same, live instance;
    /// a line that names no instance proves nothing, so the record stays
    /// published with its field unread.
    #[test]
    fn a_re_read_stat_confirms_an_exit_by_instance_not_by_pid() {
        let tree = Tree::new(&[10]);
        let record = tree.0.join("10");
        let by_name = RecordDir {
            base: record.clone(),
            pin: None,
            record: record.clone(),
        };
        // The tree's record 10 started at tick 110.
        assert!(
            !by_name.confirms_exit(10, 110),
            "the same instance still reads"
        );
        assert!(by_name.confirms_exit(10, 109), "a newcomer holds the PID");
        std::fs::write(record.join("stat"), "10 (worker) S\n").unwrap();
        assert!(
            !by_name.confirms_exit(10, 110),
            "a line naming no instance proves nothing"
        );
        std::fs::remove_file(record.join("stat")).unwrap();
        assert!(by_name.confirms_exit(10, 110), "gone too");
    }

    /// Review round 1, W2: a record directory is opened only if it is one. A
    /// regular file fails at once with `ENOTDIR`, an unreadable record rather
    /// than an exit; a FIFO, which a plain open would wait on, is covered by
    /// `procfs_test`.
    #[test]
    fn only_a_directory_is_opened_as_a_record_directory() {
        let tree = Tree::new(&[10]);
        let error =
            open_directory(&tree.0.join("10/stat")).expect_err("a regular file is not a directory");
        assert!(!ended(&error), "{error:?}");
        assert!(open_directory(&tree.0.join("10")).is_ok());
    }

    #[test]
    fn an_unnameable_namespace_withholds_the_hostname_rather_than_labelling_it_unknown() {
        let tag = "uts:[4026531838]".to_string();
        assert_eq!(
            host_label(MountKind::Own, Some(tag.clone())),
            HostLabel::Qualified(tag)
        );
        assert_eq!(host_label(MountKind::Tree, None), HostLabel::Plain);
        assert_eq!(
            host_label(MountKind::Tree, Some("uts:[1]".into())),
            HostLabel::Plain,
            "a fixture tree's own file is not read through any namespace"
        );
        // The case this test exists for: an unnameable namespace is not a
        // hostname with an "unknown" suffix. Two readers in different UTS
        // namespaces that share a hostname would otherwise receive identical
        // *known* host components and their keys could alias.
        assert!(matches!(
            host_label(MountKind::Own, None),
            HostLabel::Unidentifiable(_)
        ));
        assert!(matches!(
            host_label(MountKind::Unproven, Some("uts:[1]".into())),
            HostLabel::Unidentifiable(_)
        ));
        assert!(matches!(
            host_label(MountKind::Unproven, None),
            HostLabel::Unidentifiable(_)
        ));
    }

    #[test]
    fn a_hostname_names_the_namespace_it_was_read_in() {
        assert_eq!(
            parse_namespace_of_kind("uts:[4026531838]", "uts"),
            Some(4_026_531_838)
        );
        assert_eq!(
            parse_namespace_of_kind("pid:[4026531836]", "pid"),
            Some(4_026_531_836)
        );
        // A namespace link of another kind is never mistaken for this one: a
        // hostname qualified with a PID-namespace inode would compare equal
        // across two UTS namespaces that share a PID namespace, which is the
        // case this tag exists to separate.
        assert_eq!(parse_namespace_of_kind("pid:[4026531836]", "uts"), None);
        assert_eq!(parse_namespace_of_kind("uts:[4026531838]", "pid"), None);
        assert_eq!(parse_namespace_of_kind("uts:[]", "uts"), None);
        assert_eq!(parse_namespace_of_kind("uts:4026531838", "uts"), None);
        // On a host with a readable `/proc/self/ns/uts` the tag is well formed;
        // elsewhere it is absent and the hostname says so rather than implying
        // a namespace it cannot name.
        if let Some(tag) = uts_namespace_tag() {
            assert!(tag.starts_with("uts:[") && tag.ends_with(']'), "{tag}");
            assert!(parse_namespace_of_kind(&tag, "uts").is_some(), "{tag}");
        }
    }

    #[test]
    fn a_relative_root_with_no_working_directory_is_never_scanned() {
        // `current_dir` fails when the working directory has been deleted. The
        // relative root then names no fixed tree, so keeping it would recreate
        // exactly the aliasing anchoring exists to prevent.
        assert_eq!(anchor_root(Path::new("proc"), None), None);
        assert_eq!(
            anchor_root(Path::new("proc"), Some(Path::new("/var/empty"))),
            Some(PathBuf::from("/var/empty/proc"))
        );
        assert_eq!(
            anchor_root(Path::new(DEFAULT_PROC_ROOT), None),
            Some(PathBuf::from(DEFAULT_PROC_ROOT)),
            "an absolute root needs no working directory"
        );

        let mut unanchored = ProcFsSource {
            root: PathBuf::from("proc"),
            source: SourceId("procfs-unanchored:proc".into()),
            status: "unanchored".into(),
            anchored: false,
            ..ProcFsSource::rooted(PathBuf::from("proc"), String::new())
        };
        let snapshot = unanchored.snapshot();
        assert!(snapshot.records.is_empty());
        assert!(
            !snapshot.completeness.is_complete(),
            "an unscannable source is never an authoritative empty result"
        );
        assert_eq!(
            snapshot
                .completeness
                .issues()
                .iter()
                .map(|issue| issue.scope)
                .collect::<Vec<_>>(),
            vec![IssueScope::Root]
        );
        // Its identity cannot collide with an anchored source's.
        assert_ne!(unanchored.source_id(), &source_id_for(Path::new("proc")));
    }

    #[test]
    fn a_relative_root_is_anchored_so_a_later_chdir_cannot_move_the_scan() {
        let source = ProcFsSource::with_root("srtop-relative-root");
        let anchored = std::env::current_dir()
            .expect("a test process has a working directory")
            .join("srtop-relative-root");
        assert_eq!(
            source.source_id(),
            &SourceId(format!("procfs:{}", anchored.display())),
            "the identity names the tree that will actually be scanned"
        );
        assert!(source
            .status_text()
            .contains(&anchored.display().to_string()));
        // An absolute root is untouched.
        assert_eq!(
            ProcFsSource::with_root(DEFAULT_PROC_ROOT).source_id(),
            &SourceId("procfs:/proc".into())
        );
    }

    #[test]
    fn roots_differing_only_in_invalid_utf8_never_share_a_source_identity() {
        let first = Path::new(OsStr::from_bytes(b"/tmp/procfs-\xff"));
        let second = Path::new(OsStr::from_bytes(b"/tmp/procfs-\xfe"));
        // Both display as the same text, which is exactly why the identity
        // cannot be built from `Path::display`.
        assert_eq!(first.display().to_string(), second.display().to_string());
        assert_ne!(source_id_for(first), source_id_for(second));
        // A readable root keeps its readable identity.
        assert_eq!(
            source_id_for(Path::new(DEFAULT_PROC_ROOT)),
            SourceId("procfs:/proc".into())
        );
        // The two encodings live in separate namespaces, so a path whose text
        // looks like an encoded one cannot collide with it.
        assert!(source_id_for(first).0.starts_with("procfs-bytes:"));
        assert_ne!(
            source_id_for(first),
            source_id_for(Path::new(&source_id_for(first).0))
        );
    }

    #[test]
    fn the_readers_namespace_describes_records_only_under_both_proofs() {
        // The mount this process runs under and is numbered by.
        assert!(readers_namespace_describes(true, true));
        // A nested PID namespace that inherited an outer `/proc`: the same
        // mount, so the same superblock, but it still numbers this process by
        // its outer PID while the link names the inner namespace.
        assert!(!readers_namespace_describes(false, true));
        // A bind-mounted host `/proc` whose numbering happens to agree: PIDs
        // coincide across namespaces, so agreement proves nothing on its own.
        assert!(!readers_namespace_describes(true, false));
        assert!(!readers_namespace_describes(false, false));
    }

    /// PX-007: busy is user + nice + system + irq + softirq + steal and idle is
    /// idle + iowait, read from the kernel's own `cpu` line and nothing else.
    #[test]
    fn the_cpu_line_sums_busy_and_idle_and_refuses_any_other_line() {
        // user nice system idle iowait irq softirq steal guest guest_nice
        let kernel = b"cpu  100 20 30 400 50 6 7 8 9 10\n";
        assert_eq!(parse_stat_cpu_line(kernel), Some((171, 450)));
        // Guest time is already in user and nice: changing it changes nothing.
        assert_eq!(
            parse_stat_cpu_line(b"cpu  100 20 30 400 50 6 7 8 900 1000\n"),
            Some((171, 450))
        );
        // A kernel old enough to stop at steal, and fields a later one appends.
        assert_eq!(
            parse_stat_cpu_line(b"cpu 100 20 30 400 50 6 7 8\n"),
            Some((171, 450))
        );
        assert_eq!(
            parse_stat_cpu_line(b"cpu 100 20 30 400 50 6 7 8 9 10 11 12\n"),
            Some((171, 450))
        );
        let too_many = format!("cpu{}\n", " 1".repeat(MAX_STAT_CPU_FIELDS + 1));
        let past_u64 = format!("cpu {} 1 0 0 0 0 0 0\n", u64::MAX);
        for refused in [
            &b"cpu 100 20 30 400 50 6 7\n"[..],
            b"cpu 100 20 30 400 50 6 7 8 9 10",
            b"cpu0 100 20 30 400 50 6 7 8 9 10\n",
            b"intr 100 20 30 400 50 6 7 8 9 10\n",
            b"cpu 100 -20 30 400 50 6 7 8\n",
            b"cpu 100 +20 30 400 50 6 7 8\n",
            b"cpu 100 x 30 400 50 6 7 8\n",
            b"cpu 100 20 30 400 50 6 7 8 nine\n",
            b"cpu 18446744073709551616 20 30 400 50 6 7 8\n",
            too_many.as_bytes(),
            // Each count fits; their busy sum does not.
            past_u64.as_bytes(),
            b"",
        ] {
            assert_eq!(
                parse_stat_cpu_line(refused),
                None,
                "{:?}",
                String::from_utf8_lossy(refused)
            );
        }
    }

    /// A scratch file for one test, removed when it is dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str, contents: &[u8]) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "srtop-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::write(&path, contents).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn the_cpu_count_is_the_cpu_lines_and_the_rest_of_stat_is_not_parsed() {
        let mut stat = b"cpu  100 20 30 400 50 6 7 8 0 0\n".to_vec();
        for cpu in 0..4 {
            stat.extend_from_slice(format!("cpu{cpu} 25 5 7 100 12 1 1 2 0 0\n").as_bytes());
        }
        // An interrupt line far longer than any cpu line, as on a large host:
        // examined only as far as it takes to see it is not a cpu line.
        stat.extend_from_slice(b"intr 1");
        stat.extend_from_slice(&b" 0".repeat(512 * 1024));
        stat.extend_from_slice(b"\nctxt 1\nbtime 2\n");
        let file = Scratch::new("stat", &stat);
        assert_eq!(
            read_stat_cpu(&file.0).unwrap(),
            Some(SystemCpuCounters {
                busy: 171,
                idle: 450,
                cpus: Some(4),
            })
        );
        // No cpuN line at all: the share stands, the count is unknown.
        let alone = Scratch::new("stat", b"cpu  100 20 30 400 50 6 7 8 0 0\nintr 1\n");
        assert_eq!(read_stat_cpu(&alone.0).unwrap().unwrap().cpus, None);
        // A first line that is not the kernel's `cpu` line is no counter.
        let foreign = Scratch::new("stat", b"intr 1\ncpu  1 2 3 4 5 6 7 8\n");
        assert_eq!(read_stat_cpu(&foreign.0).unwrap(), None);
        // A cpu line cut by the line bound leaves the count unknown, never
        // the lines before it.
        let mut cut = b"cpu  1 2 3 4 5 6 7 8\ncpu0 1 2 3 4 5 6 7 8\ncpu1".to_vec();
        cut.extend_from_slice(&b" 1".repeat(MAX_STAT_CPU_LINE_BYTES as usize));
        cut.push(b'\n');
        let cut = Scratch::new("stat", &cut);
        assert_eq!(read_stat_cpu(&cut.0).unwrap().unwrap().cpus, None);
        assert!(read_stat_cpu(Path::new("/nonexistent/srtop/stat")).is_err());
    }

    /// More `cpuN` lines than the read bound covers: the share is still read,
    /// and the count is reported unknown rather than as the lines that fit.
    #[test]
    fn a_cpu_count_past_the_read_bound_is_unknown_and_the_share_stands() {
        let line = format!(
            "cpu{{}} {}\n",
            [u64::MAX / 4; 10].map(|n| n.to_string()).join(" ")
        );
        let per_line = line.replace("{}", "9999").len() as u64;
        let lines = MAX_STAT_CPU_BYTES / per_line + 2;
        let mut stat = b"cpu  100 20 30 400 50 6 7 8 0 0\n".to_vec();
        for cpu in 0..lines {
            stat.extend_from_slice(
                line.replace("{}", &format!("{:04}", cpu % 10_000))
                    .as_bytes(),
            );
        }
        let file = Scratch::new("stat", &stat);
        let counters = read_stat_cpu(&file.0).unwrap().unwrap();
        assert_eq!(
            (counters.busy, counters.idle, counters.cpus),
            (171, 450, None)
        );
    }

    #[test]
    fn memory_and_swap_are_kibibytes_and_impossible_values_are_refused() {
        let meminfo = b"MemTotal:       16303736 kB\nMemFree:         1000000 kB\n\
                        MemAvailable:   12000000 kB\nSwapCached:            0 kB\n\
                        SwapTotal:       2097148 kB\nSwapFree:        2000000 kB\n\
                        HugePages_Total:       0\n";
        assert_eq!(
            parse_memory(meminfo),
            Ok(MemoryFigures {
                total: 16_303_736 * 1024,
                available: 12_000_000 * 1024,
            })
        );
        assert_eq!(
            parse_swap(meminfo),
            Ok(SwapFigures {
                total: 2_097_148 * 1024,
                free: 2_000_000 * 1024,
            })
        );
        // No swap at all is a host without swap, not a refusal.
        assert_eq!(
            parse_swap(b"SwapTotal:             0 kB\nSwapFree:              0 kB\n"),
            Ok(SwapFigures { total: 0, free: 0 })
        );
        let unusable = Err(FigureGap::Unusable);
        for refused in [
            &b"MemTotal: 100 kB\n"[..],
            b"MemTotal: 100 kB\nMemAvailable: 200 kB\n",
            b"MemTotal: 0 kB\nMemAvailable: 0 kB\n",
            b"MemTotal: 100 MB\nMemAvailable: 50 kB\n",
            b"MemTotal: 100\nMemAvailable: 50 kB\n",
            b"MemTotal:100 kB\nMemAvailable: 50 kB\n",
            b"MemTotal: -100 kB\nMemAvailable: 50 kB\n",
            b"MemTotal: 18014398509481984 kB\nMemAvailable: 50 kB\n",
            b"MemTotalx: 100 kB\nMemAvailable: 50 kB\n",
            b"",
        ] {
            assert_eq!(
                parse_memory(refused),
                unusable,
                "{:?}",
                String::from_utf8_lossy(refused)
            );
        }
        for refused in [
            &b"SwapTotal: 100 kB\nSwapFree: 200 kB\n"[..],
            b"SwapTotal: 0 kB\nSwapFree: 4 kB\n",
            b"SwapTotal: 100 kB\n",
            b"SwapCached: 0 kB\nSwapFree: 0 kB\n",
        ] {
            assert_eq!(parse_swap(refused), Err(FigureGap::Unusable));
        }
    }

    #[test]
    fn uptime_and_load_averages_are_read_exactly_as_the_kernel_prints_them() {
        assert_eq!(parse_uptime(b"350735.47 234388.90\n"), Some(350_735));
        assert_eq!(parse_uptime(b"0.99 0.00\n"), Some(0), "truncated");
        for refused in [
            &b"350735.47 234388.90"[..],
            b"350735.4 234388.90\n",
            b"350735 234388.90\n",
            b"350735.47\n",
            b"350735.47 234388.90 1.00\n",
            b"-350735.47 234388.90\n",
            b"350735.47  234388.90\n",
        ] {
            assert_eq!(parse_uptime(refused), None);
        }
        assert_eq!(
            parse_loadavg(b"0.52 0.58 0.59 1/467 12345\n"),
            Some(LoadAverages {
                one: 52,
                five: 58,
                fifteen: 59,
            })
        );
        assert_eq!(
            parse_loadavg(b"12.00 3.05 0.00 0/1 -1\n").map(|load| load.one),
            Some(1_200)
        );
        for refused in [
            &b"0.52 0.58 0.59 1/467 12345"[..],
            b"0.52 0.58 1/467 12345\n",
            b"0.5 0.58 0.59 1/467 12345\n",
            b"0.52 0.58 0.590 1/467 12345\n",
            b"0.52 0.58 0.59 1467 12345\n",
            b"0.52 0.58 0.59 1/467\n",
            b"0.52 0.58 0.59 1/467 12345 7\n",
            b"-0.52 0.58 0.59 1/467 12345\n",
        ] {
            assert_eq!(
                parse_loadavg(refused),
                None,
                "{:?}",
                String::from_utf8_lossy(refused)
            );
        }
    }

    #[test]
    fn overall_cpu_needs_two_reads_and_is_never_a_zero_or_a_spike() {
        let read = |busy, idle, cpus| SystemCpuCounters { busy, idle, cpus };
        let first = read(1_000, 3_000, Some(4));
        assert_eq!(system_cpu_since(None, first), (SystemCpu::WarmingUp, first));
        // 100 of 400 ticks across four CPUs: a quarter of all of them.
        let second = read(1_100, 3_300, Some(4));
        assert_eq!(
            system_cpu_since(Some(&first), second),
            (
                SystemCpu::Measured(SystemCpuInterval {
                    busy: 100,
                    total: 400,
                    cpus: Some(4),
                }),
                second
            )
        );
        // An idle host is a measured zero, not a missing value.
        let idle = read(1_100, 3_700, Some(4));
        assert_eq!(
            system_cpu_since(Some(&second), idle).0,
            SystemCpu::Measured(SystemCpuInterval {
                busy: 0,
                total: 400,
                cpus: Some(4),
            })
        );
        // Counters that did not advance: no interval to divide by.
        assert_eq!(
            system_cpu_since(Some(&second), second),
            (SystemCpu::Interrupted, second)
        );
        // A counter that went backwards: a reset, never a wrapped delta, and
        // the new read is the baseline.
        for reset in [read(10, 3_300, Some(4)), read(1_100, 10, Some(4))] {
            assert_eq!(
                system_cpu_since(Some(&second), reset),
                (SystemCpu::Interrupted, reset)
            );
        }
        // A different number of CPUs was summed: a different denominator.
        let hotplugged = read(1_200, 3_500, Some(8));
        assert_eq!(
            system_cpu_since(Some(&second), hotplugged),
            (SystemCpu::Interrupted, hotplugged)
        );
        // A sum past u64 is not an interval either.
        let huge = read(u64::MAX, u64::MAX, Some(4));
        assert_eq!(
            system_cpu_since(Some(&read(0, 0, Some(4))), huge),
            (SystemCpu::Interrupted, huge)
        );
    }
}

/// PX-054: the memory detail's parsers, which read each `meminfo` line exactly
/// as the kernel writes it and compare nothing.
#[cfg(test)]
mod memory_detail_tests {
    use super::*;

    const MEMINFO: &[u8] = b"MemTotal:       16303736 kB\nMemFree:         1000000 kB\n\
        MemAvailable:   12000000 kB\nBuffers:          300000 kB\nCached:          5000000 kB\n\
        SwapCached:         4096 kB\nSwapTotal:       2097148 kB\nSwapFree:        2000000 kB\n\
        ShmemHugePages:        7 kB\nShmem:             80000 kB\nSlab:             700000 kB\n\
        SReclaimable:     500000 kB\nSUnreclaim:       200000 kB\nHugePages_Total:      16\n\
        HugePages_Free:       12\nHugePages_Rsvd:        3\nHugePages_Surp:        1\n\
        Hugepagesize:       2048 kB\nHugetlb:           32768 kB\n";

    /// `meminfo` without the lines for `keys`.
    fn without(keys: &[&str]) -> Vec<u8> {
        MEMINFO
            .split_inclusive(|byte| *byte == b'\n')
            .filter(|line| {
                !keys.iter().any(|key| {
                    line.strip_prefix(key.as_bytes())
                        .is_some_and(|rest| rest.first() == Some(&b':'))
                })
            })
            .flatten()
            .copied()
            .collect()
    }

    /// `meminfo` with the line for `key` replaced by `line`.
    fn with_line(key: &str, line: &str) -> Vec<u8> {
        let mut meminfo = without(&[key]);
        meminfo.extend_from_slice(line.as_bytes());
        meminfo
    }

    #[test]
    fn each_field_is_its_own_line_in_kibibytes_and_a_longer_key_is_another_field() {
        // `Cached` is not `SwapCached`, and `Shmem` is not the
        // `ShmemHugePages` line written before it.
        assert_eq!(
            parse_memory_detail(MEMINFO),
            Ok(MemoryDetail {
                total: 16_303_736 * 1024,
                free: 1_000_000 * 1024,
                available: Some(12_000_000 * 1024),
                buffers: 300_000 * 1024,
                cached: 5_000_000 * 1024,
                shared: Some(80_000 * 1024),
                reclaimable_slab: Some(500_000 * 1024),
                swap_cached: Some(4096 * 1024),
            })
        );
        // The parser compares nothing: fields that cannot add up are stored
        // as written, for the accounting rules to refuse.
        let impossible = with_line("Shmem", "Shmem:          99999999 kB\n");
        assert_eq!(
            parse_memory_detail(&impossible).unwrap().shared,
            Some(99_999_999 * 1024)
        );
    }

    #[test]
    fn an_absent_optional_field_is_absent_and_a_missing_required_one_is_unusable() {
        let old = parse_memory_detail(&without(&[
            "MemAvailable",
            "Shmem",
            "SReclaimable",
            "SwapCached",
        ]))
        .unwrap();
        assert_eq!(
            (
                old.available,
                old.shared,
                old.reclaimable_slab,
                old.swap_cached
            ),
            (None, None, None, None),
            "a line the kernel did not write is not a zero"
        );
        assert_eq!(old.total, 16_303_736 * 1024);
        for required in ["MemTotal", "MemFree", "Buffers", "Cached"] {
            assert_eq!(
                parse_memory_detail(&without(&[required])),
                Err(MemoryDetailGap::unusable(required)),
                "{required}"
            );
        }
        // A measured zero is a value, and is kept apart from an absent line.
        let zero = with_line("Shmem", "Shmem:                 0 kB\n");
        assert_eq!(parse_memory_detail(&zero).unwrap().shared, Some(0));
    }

    #[test]
    fn a_line_that_is_present_and_malformed_refuses_the_whole_detail() {
        for key in [
            "MemTotal",
            "MemFree",
            "MemAvailable",
            "Buffers",
            "Cached",
            "Shmem",
            "SReclaimable",
            "SwapCached",
        ] {
            for value in [
                " 100 MB",
                " 100",
                "100 kB",
                " -1 kB",
                " 1.5 kB",
                " kB",
                "",
                " 0x10 kB",
                // A count whose bytes do not fit a u64 is not wrapped.
                " 18446744073709551615 kB",
            ] {
                let meminfo = with_line(key, &format!("{key}:{value}\n"));
                // The field at fault is named, whichever it is.
                assert_eq!(
                    parse_memory_detail(&meminfo),
                    Err(MemoryDetailGap::unusable(key)),
                    "{key}:{value}"
                );
            }
        }
        // The largest count whose bytes fit is read exactly.
        let largest = u64::MAX / 1024;
        let meminfo = with_line("MemTotal", &format!("MemTotal: {largest} kB\n"));
        assert_eq!(parse_memory_detail(&meminfo).unwrap().total, largest * 1024);
        let meminfo = with_line("MemTotal", &format!("MemTotal: {} kB\n", largest + 1));
        assert_eq!(
            parse_memory_detail(&meminfo),
            Err(MemoryDetailGap::unusable("MemTotal"))
        );
    }

    #[test]
    fn the_default_huge_page_pool_is_all_five_lines_or_none_of_them() {
        // Pages are plain counts; the page size is in kB.
        assert_eq!(
            parse_meminfo_huge_pages(MEMINFO),
            Ok(HugePages::new(
                vec![HugePagePool {
                    page_bytes: 2048 * 1024,
                    total: 16,
                    free: 12,
                    reserved: 3,
                    surplus: 1,
                }],
                false
            ))
        );
        const LINES: [&str; 5] = [
            "HugePages_Total",
            "HugePages_Free",
            "HugePages_Rsvd",
            "HugePages_Surp",
            "Hugepagesize",
        ];
        // None of them: a kernel without huge-page support, which is a
        // state, with no pool at all.
        let unsupported = parse_meminfo_huge_pages(&without(&LINES)).unwrap();
        assert_eq!(unsupported.pools().count(), 0);
        assert!(!unsupported.every_size);
        // Some of them, or a malformed one, is not what a kernel writes.
        for missing in LINES {
            assert_eq!(
                parse_meminfo_huge_pages(&without(&[missing])),
                Err(FigureGap::Unusable),
                "{missing}"
            );
        }
        for (key, line) in [
            ("HugePages_Total", "HugePages_Total:      16 kB\n"),
            ("HugePages_Free", "HugePages_Free: -1\n"),
            ("HugePages_Rsvd", "HugePages_Rsvd:3\n"),
            ("Hugepagesize", "Hugepagesize:       2048\n"),
            ("Hugepagesize", "Hugepagesize: 18446744073709551615 kB\n"),
        ] {
            assert_eq!(
                parse_meminfo_huge_pages(&with_line(key, line)),
                Err(FigureGap::Unusable),
                "{line}"
            );
        }
        // The largest page count a u64 holds is read exactly.
        let full = with_line("HugePages_Total", "HugePages_Total: 18446744073709551615\n");
        assert_eq!(
            parse_meminfo_huge_pages(&full)
                .unwrap()
                .pools()
                .next()
                .unwrap()
                .total,
            u64::MAX
        );
    }

    #[test]
    fn a_pool_directory_is_named_for_its_page_size_in_kibibytes() {
        for (name, bytes) in [
            (&b"hugepages-64kB"[..], Some(64 << 10)),
            (b"hugepages-2048kB", Some(2 << 20)),
            (b"hugepages-1048576kB", Some(1 << 30)),
            (b"hugepages-16777216kB", Some(16 << 30)),
            (b"hugepages-18014398509481983kB", Some(u64::MAX - 1023)),
            // One more kibibyte does not fit a u64 of bytes.
            (b"hugepages-18014398509481984kB", None),
            (b"hugepages-kB", None),
            (b"hugepages-2048", None),
            (b"hugepages-2048MB", None),
            (b"hugepages--2048kB", None),
            (b"hugepages-2048kB.bak", None),
            (b"Hugepages-2048kB", None),
            (b"power", None),
        ] {
            assert_eq!(
                huge_page_directory_size(name),
                bytes,
                "{}",
                String::from_utf8_lossy(name)
            );
        }
    }
}

#[cfg(test)]
mod multipath_cost_tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A scratch sysfs of `subsystems` NVMe subsystems, each with
    /// `namespaces` heads (`queue/iostats` 0) and `controllers` paths per
    /// head, and the read's devices and first-pass topologies.
    struct Tree {
        root: PathBuf,
        devices: Vec<DiskCounters>,
        topologies: Vec<Result<DiskTopology, TopologyGap>>,
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn counters(name: &str, minor: u32) -> DiskCounters {
        DiskCounters {
            major: 259,
            minor,
            name: name.to_string(),
            reads: 0,
            sectors_read: 0,
            writes: 0,
            sectors_written: 0,
            in_flight: 0,
            io_ms: 0,
            discards: None,
            flushes: None,
        }
    }

    fn topology(kind: DiskKind) -> Result<DiskTopology, TopologyGap> {
        Ok(DiskTopology {
            kind,
            lower: Vec::new(),
            lower_omitted: 0,
            diskseq: None,
            stable_id: None,
            iostats: Some(false),
        })
    }

    fn tree(subsystems: usize, namespaces: usize, controllers: usize) -> Tree {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "srtop-multipath-cost-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let block = root.join("class/block");
        std::fs::create_dir_all(&block).unwrap();
        let mut tree = Tree {
            root,
            devices: Vec::new(),
            topologies: Vec::new(),
        };
        let add = |tree: &mut Tree, name: String, directory: &Path, nsid: usize, kind| {
            std::fs::write(directory.join("nsid"), format!("{nsid}\n")).unwrap();
            symlink(directory, block.join(&name)).unwrap();
            let minor = tree.devices.len() as u32;
            tree.devices.push(counters(&name, minor));
            tree.topologies.push(topology(kind));
        };
        for subsystem in 0..subsystems {
            let subsystem_directory = tree.root.join(format!("devices/subsys{subsystem}"));
            std::fs::create_dir_all(&subsystem_directory).unwrap();
            let controller_directories: Vec<PathBuf> = (0..controllers)
                .map(|controller| {
                    let directory = tree
                        .root
                        .join(format!("devices/ctrl{subsystem}-{controller}"));
                    std::fs::create_dir_all(&directory).unwrap();
                    symlink(
                        &directory,
                        subsystem_directory.join(format!("nvme{subsystem}-{controller}")),
                    )
                    .unwrap();
                    directory
                })
                .collect();
            for namespace in 1..=namespaces {
                let head = subsystem_directory.join(format!("nvme{subsystem}n{namespace}"));
                std::fs::create_dir_all(&head).unwrap();
                symlink(&subsystem_directory, head.join("device")).unwrap();
                add(
                    &mut tree,
                    format!("nvme{subsystem}n{namespace}"),
                    &head,
                    namespace,
                    DiskKind::Disk,
                );
                for (index, controller) in controller_directories.iter().enumerate() {
                    let name = format!("nvme{subsystem}c{index}n{namespace}");
                    let path = controller.join(&name);
                    std::fs::create_dir_all(&path).unwrap();
                    symlink(controller, path.join("device")).unwrap();
                    add(
                        &mut tree,
                        name,
                        &path,
                        namespace,
                        DiskKind::HiddenPath { head: None },
                    );
                }
            }
        }
        tree
    }

    /// Verification round 3, H2: resolution lists each parent directory
    /// once and follows each of its links once, however many heads share
    /// it and however many subsystems use the same nsid: linear in the
    /// devices read, never heads times paths. 200 subsystems of 4 paths
    /// (1,000 devices, the read bound) list 200 directories and follow 800
    /// links; one subsystem of 200 namespaces lists one and follows 4.
    #[test]
    fn resolution_reads_each_parent_directory_once() {
        for (subsystems, namespaces, controllers, directories, links) in [
            (200, 1, 4, 200, 800),
            (100, 1, 4, 100, 400),
            (1, 200, 4, 1, 4),
            (50, 4, 4, 50, 200),
        ] {
            let mut tree = tree(subsystems, namespaces, controllers);
            let devices = tree.devices.clone();
            let cost = resolve_multipath(
                &tree.root.join("class/block"),
                &devices,
                &mut tree.topologies,
            );
            assert_eq!(
                cost,
                MultipathCost { directories, links },
                "{subsystems}x{namespaces}x{controllers}"
            );
            // Every path found its own head, every head turned head.
            for (device, topology) in devices.iter().zip(&tree.topologies) {
                let kind = &topology.as_ref().unwrap().kind;
                if device.name.contains('c') {
                    let expected = device.name.split('c').next().unwrap().to_string()
                        + "n"
                        + device.name.rsplit('n').next().unwrap();
                    assert_eq!(kind, &DiskKind::MultipathPath { head: expected });
                } else {
                    assert_eq!(kind, &DiskKind::MultipathHead, "{}", device.name);
                }
            }
        }
    }

    /// Two heads that claim the same controller under the same nsid (which
    /// no kernel writes) claim nothing: the path stays unknown, never
    /// assigned to either.
    #[test]
    fn a_controller_two_heads_claim_claims_for_neither() {
        let mut tree = tree(2, 1, 1);
        // Link subsystem 0's controller from subsystem 1 too.
        symlink(
            tree.root.join("devices/ctrl0-0"),
            tree.root.join("devices/subsys1/also-ctrl0-0"),
        )
        .unwrap();
        let devices = tree.devices.clone();
        resolve_multipath(
            &tree.root.join("class/block"),
            &devices,
            &mut tree.topologies,
        );
        let path = devices
            .iter()
            .position(|device| device.name == "nvme0c0n1")
            .unwrap();
        assert_eq!(tree.topologies[path], Err(TopologyGap::NoMultipathHead));
    }
}
