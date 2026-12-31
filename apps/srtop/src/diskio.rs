//! Block device activity: the rate-baseline and host-total rules and their
//! wording (design §§6, 8, 22, 29; PX-055). The one place that subtracts,
//! sums or divides disk counters.
//!
//! The collector ([`crate::procfs`]) reads `/proc/diskstats` and each
//! device's sysfs entry and stores them exactly ([`DiskCounters`],
//! [`DiskTopology`]). This module decides three things:
//!
//! * **Rate baselines.** A rate is a difference between two reads of the
//!   same device over the monotonic time between them ([`rates_since`]). The
//!   first read, a device the previous read did not list (hot-plugged, or
//!   back after removal), the same name under another `major:minor` or disk
//!   sequence number (removed and created again between two reads), any
//!   counter that went back (a reset, a reinitialization, an overflow) and
//!   an interval of zero each start a new baseline: the device is warming up
//!   and has no rate, never a zero rate and never a wrapped one
//!   (Documentation/admin-guide/iostats.rst: the counters "reset at boot, on
//!   device reattachment or reinitialization, or when the underlying counter
//!   overflows").
//! * **The host total** ([`total`]) adds the whole disks at the bottom of
//!   every stack once. Partitions are not added (the kernel counts their I/O
//!   on their disk too), nor are device-mapper, md RAID and other stacked
//!   devices (their I/O reaches the devices beneath them), loop devices
//!   (their I/O reaches the storage of their backing file), zram and RAM
//!   disks (memory, not storage), hidden NVMe multipath paths (their I/O
//!   is the visible device's), disks with no medium (`size` 0: an empty
//!   drive or an unconnected network block device, which can do no I/O) and
//!   virtual disks: a whole disk with nothing listed beneath it and no
//!   hardware behind it (no `device` link: a ZFS volume, a network or
//!   userspace block device), which may sit on other disks without saying
//!   so, as a ZFS volume sits on its pool's disks. What a device is comes from its sysfs entry,
//!   never from its name. A device whose entry could not be read, or devices
//!   listed past the read bound, make the total unavailable: either might be
//!   a disk the sum would leave out. A counted disk that is warming up makes
//!   the whole total warm up, so a sum never covers fewer disks than it says.
//! * **The wording** of the three lines and of every cell of the device
//!   table: unavailable, denied, warming-up, unsupported and too-large values
//!   are words, never digits.
use crate::metric::{format_cpu_tenths, format_iec_bytes};
use crate::source::{
    DiskActivity, DiskCounters, DiskDevice, DiskFigure, DiskInterval, DiskKind, DiskRate,
    DiskTopology, LineFault, MissingReason, NewBaseline, TopologyGap, MAX_DISK_DEVICES,
};
use crate::summary::{self, Line};
use srui_sdk::{TextRole, Value};
use std::collections::HashMap;
use std::time::Duration;

/// The bytes of one `/proc/diskstats` sector: the block layer's fixed
/// 512-byte unit (`SECTOR_SHIFT`), whatever the device's own block size.
pub const SECTOR_BYTES: u64 = 512;

/// What one device read left for the next read to subtract from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskBaseline {
    pub counters: DiskCounters,
    pub diskseq: Option<u64>,
    /// When it was read, on the collector's monotonic clock.
    pub at: Duration,
}

/// One baseline per device name of the last successful read. Rebuilt from
/// every read, so it holds at most [`MAX_DISK_DEVICES`] entries and forgets
/// every device that was removed.
pub type Baselines = HashMap<String, DiskBaseline>;

/// Each device's rate between `previous` (the baselines of the last
/// successful read, or `None` when there was none) and this read at `now`,
/// and the baselines the next read subtracts from: every device of this
/// read, at `now`.
///
/// `devices` pairs each device's counters with its disk sequence number,
/// where sysfs states one.
pub fn rates_since(
    previous: Option<&Baselines>,
    now: Duration,
    devices: &[(&DiskCounters, Option<u64>)],
) -> (Vec<DiskRate>, Baselines) {
    let rates = devices
        .iter()
        .map(|(counters, diskseq)| match previous {
            None => DiskRate::WarmingUp(NewBaseline::FirstRead),
            Some(previous) => match previous.get(&counters.name) {
                None => DiskRate::WarmingUp(NewBaseline::NewDevice),
                Some(baseline) => rate(baseline, counters, *diskseq, now),
            },
        })
        .collect();
    let next = devices
        .iter()
        .map(|(counters, diskseq)| {
            (
                counters.name.clone(),
                DiskBaseline {
                    counters: (*counters).clone(),
                    diskseq: *diskseq,
                    at: now,
                },
            )
        })
        .collect();
    (rates, next)
}

/// One device's rate since `baseline`, the same name's last read.
fn rate(
    baseline: &DiskBaseline,
    current: &DiskCounters,
    diskseq: Option<u64>,
    now: Duration,
) -> DiskRate {
    let before = &baseline.counters;
    let recreated = (before.major, before.minor) != (current.major, current.minor)
        || matches!((baseline.diskseq, diskseq), (Some(old), Some(new)) if old != new);
    if recreated {
        return DiskRate::WarmingUp(NewBaseline::Recreated);
    }
    let elapsed = match now.checked_sub(baseline.at) {
        Some(elapsed) if !elapsed.is_zero() => elapsed,
        _ => return DiskRate::WarmingUp(NewBaseline::NoInterval),
    };
    match interval(before, current, elapsed) {
        Some(interval) => DiskRate::Measured(interval),
        None => DiskRate::WarmingUp(NewBaseline::CountersWentBack),
    }
}

/// The counter differences from `before` to `after`, or `None` when any
/// counter went back. The in-flight level is not a counter and is not
/// compared.
fn interval(
    before: &DiskCounters,
    after: &DiskCounters,
    elapsed: Duration,
) -> Option<DiskInterval> {
    let discard_sectors = match (before.discards, after.discards) {
        (Some(before), Some(after)) => {
            after.completed.checked_sub(before.completed)?;
            Some(after.sectors.checked_sub(before.sectors)?)
        }
        _ => None,
    };
    let flushes = match (before.flushes, after.flushes) {
        (Some(before), Some(after)) => Some(after.checked_sub(before)?),
        _ => None,
    };
    Some(DiskInterval {
        elapsed,
        reads: after.reads.checked_sub(before.reads)?,
        sectors_read: after.sectors_read.checked_sub(before.sectors_read)?,
        writes: after.writes.checked_sub(before.writes)?,
        sectors_written: after.sectors_written.checked_sub(before.sectors_written)?,
        io_ms: after.io_ms.checked_sub(before.io_ms)?,
        discard_sectors,
        flushes,
    })
}

/// Whether a device is added to the host total, and if not, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Counted {
    Yes,
    /// Listed and not added: the I/O is counted elsewhere, or is memory.
    NotAdded(&'static str),
    /// Its stacking is not known, so neither is whether it is a disk.
    Unknown(TopologyGap),
    /// It would stand for its I/O, and its queue accounts none
    /// (`queue/iostats` 0): no total can include that I/O.
    Unaccounted,
}

/// Whether `topology`'s device is added to the host total (the module's
/// aggregate rule).
pub fn counted(topology: &Result<DiskTopology, TopologyGap>) -> Counted {
    let topology = match topology {
        Ok(topology) => topology,
        Err(gap) => return Counted::Unknown(*gap),
    };
    let accounting = |added: Counted| {
        if topology.iostats == Some(false) {
            Counted::Unaccounted
        } else {
            added
        }
    };
    match topology.kind {
        DiskKind::Disk | DiskKind::MultipathPath { .. } => accounting(Counted::Yes),
        DiskKind::Partition { .. } => Counted::NotAdded("partition: counted on its disk"),
        DiskKind::DeviceMapper { .. } | DiskKind::Md | DiskKind::Stacked => {
            Counted::NotAdded("stacked: counted on the devices beneath it")
        }
        DiskKind::Loop => Counted::NotAdded("loop: counted where its backing file is stored"),
        DiskKind::Zram | DiskKind::RamDisk => Counted::NotAdded("memory, not storage"),
        DiskKind::HiddenPath { head: Some(_) } => {
            Counted::NotAdded("multipath path: counted as its head")
        }
        DiskKind::HiddenPath { head: None } => Counted::Unknown(TopologyGap::NoMultipathHead),
        DiskKind::MultipathHead => {
            Counted::NotAdded("multipath head that accounts no I/O: its paths are added")
        }
        DiskKind::NoMedium => Counted::NotAdded("no medium: size 0"),
        DiskKind::Virtual => Counted::NotAdded("virtual block device: it may sit on other disks"),
        DiskKind::NetworkBlock { .. } => {
            Counted::NotAdded("network block device: it may sit on disks of this host")
        }
    }
}

/// The host total of one sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Total {
    /// Every counted disk measured over the same interval, summed.
    Measured {
        /// The counted disks, in the kernel's order.
        disks: Vec<String>,
        /// The sums. Discards and flushes are present only where every
        /// counted disk reported them.
        sum: DiskInterval,
    },
    /// At least one counted disk has no rate yet: the first named, and why.
    WarmingUp {
        disks: usize,
        first: String,
        why: NewBaseline,
    },
    /// No device read is a disk with hardware behind it and nothing beneath
    /// it.
    NoDisks,
    /// No sum can be stated.
    Unavailable(TotalGap),
}

/// Why the host total cannot be stated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TotalGap {
    /// Devices were listed and not read: one of them may be a disk.
    NotEveryDeviceRead { not_read: usize, truncated: bool },
    /// The stacking of a device is not known: it may be a disk.
    StackingUnknown {
        device: String,
        gap: TopologyGap,
        others: usize,
    },
    /// A device that would stand for its I/O accounts none.
    Unaccounted { device: String, others: usize },
    /// A sum passes 64 bits.
    TooLarge,
    /// Two counted disks were measured over different intervals, which one
    /// read never produces.
    IntervalsDiffer,
}

/// The host total of `activity` (the module's aggregate rule).
pub fn total(activity: &DiskActivity) -> Total {
    if !activity.complete() {
        return Total::Unavailable(TotalGap::NotEveryDeviceRead {
            not_read: activity.not_read,
            truncated: activity.truncated,
        });
    }
    let mut unknown =
        activity
            .devices
            .iter()
            .filter_map(|device| match counted(&device.topology) {
                Counted::Unknown(gap) => Some((&device.counters.name, gap)),
                _ => None,
            });
    if let Some((device, gap)) = unknown.next() {
        return Total::Unavailable(TotalGap::StackingUnknown {
            device: device.clone(),
            gap,
            others: unknown.count(),
        });
    }
    let mut unaccounted = activity
        .devices
        .iter()
        .filter(|device| counted(&device.topology) == Counted::Unaccounted);
    if let Some(device) = unaccounted.next() {
        return Total::Unavailable(TotalGap::Unaccounted {
            device: device.counters.name.clone(),
            others: unaccounted.count(),
        });
    }
    let disks: Vec<&DiskDevice> = activity
        .devices
        .iter()
        .filter(|device| counted(&device.topology) == Counted::Yes)
        .collect();
    if disks.is_empty() {
        return Total::NoDisks;
    }
    if let Some((device, why)) = disks.iter().find_map(|device| match device.rate {
        DiskRate::WarmingUp(why) => Some((device, why)),
        DiskRate::Measured(_) => None,
    }) {
        return Total::WarmingUp {
            disks: disks.len(),
            first: device.counters.name.clone(),
            why,
        };
    }
    let mut sum: Option<DiskInterval> = None;
    for device in &disks {
        let DiskRate::Measured(interval) = device.rate else {
            unreachable!("every counted disk was found measured");
        };
        sum = Some(match sum {
            None => interval,
            Some(sum) => {
                if sum.elapsed != interval.elapsed {
                    return Total::Unavailable(TotalGap::IntervalsDiffer);
                }
                match add(&sum, &interval) {
                    Some(sum) => sum,
                    None => return Total::Unavailable(TotalGap::TooLarge),
                }
            }
        });
    }
    Total::Measured {
        disks: disks
            .iter()
            .map(|device| device.counters.name.clone())
            .collect(),
        sum: sum.expect("at least one counted disk"),
    }
}

/// `left + right`, field by field, or `None` when a sum passes 64 bits. An
/// optional field is summed only where both have it.
fn add(left: &DiskInterval, right: &DiskInterval) -> Option<DiskInterval> {
    let both = |left: Option<u64>, right: Option<u64>| match (left, right) {
        (Some(left), Some(right)) => left.checked_add(right).map(Some),
        _ => Some(None),
    };
    Some(DiskInterval {
        elapsed: left.elapsed,
        reads: left.reads.checked_add(right.reads)?,
        sectors_read: left.sectors_read.checked_add(right.sectors_read)?,
        writes: left.writes.checked_add(right.writes)?,
        sectors_written: left.sectors_written.checked_add(right.sectors_written)?,
        io_ms: left.io_ms.checked_add(right.io_ms)?,
        discard_sectors: both(left.discard_sectors, right.discard_sectors)?,
        flushes: both(left.flushes, right.flushes)?,
    })
}

/// `count` per second over `elapsed`, truncated, or `None` when the
/// interval is zero or the rate passes 64 bits.
pub fn per_second(count: u64, elapsed: Duration) -> Option<u64> {
    per_second_scaled(count, 1, elapsed)
}

/// `count × scale` per second over `elapsed`, truncated.
pub(crate) fn per_second_scaled(count: u64, scale: u128, elapsed: Duration) -> Option<u64> {
    let nanos = elapsed.as_nanos();
    if nanos == 0 {
        return None;
    }
    u64::try_from(u128::from(count) * scale * 1_000_000_000 / nanos).ok()
}

/// What a cell or a figure says when a value passes 64 bits.
pub const TOO_LARGE: &str = "Too large";
/// What a rate says while its device is warming up.
pub const WARMING_UP: &str = "Warming up";
/// What a field says where this kernel does not write it.
pub const NOT_REPORTED: &str = "Not reported";
/// What the flush rate of a partition says: the kernel does not track it
/// (iostats.rst, field 16).
pub const NOT_TRACKED_FOR_PARTITIONS: &str = "Not tracked";
/// What a rate of a device whose queue accounts no I/O (`queue/iostats` 0)
/// says: its counters stand still whatever it does.
pub const UNACCOUNTED: &str = "Unaccounted";

/// Bytes per second of `sectors` over `elapsed`: `1.5 MiB/s`.
pub fn bytes_rate_text(sectors: u64, elapsed: Duration) -> String {
    sectors
        .checked_mul(SECTOR_BYTES)
        .and_then(|bytes| per_second(bytes, elapsed))
        .map_or_else(
            || TOO_LARGE.to_string(),
            |rate| format!("{}/s", format_iec_bytes(rate)),
        )
}

/// Operations per second of `count` over `elapsed`, in tenths: `12.5/s`.
pub fn operations_rate_text(count: u64, elapsed: Duration) -> String {
    per_second_scaled(count, 10, elapsed).map_or_else(
        || TOO_LARGE.to_string(),
        |tenths| format!("{}.{}/s", tenths / 10, tenths % 10),
    )
}

/// The share of `elapsed` during which I/O was in progress, from `io_ms`, in
/// tenths of a percent: `37.5%`. Never clamped: the kernel counts this field
/// in jiffies, so a fully busy device can read slightly above 100%.
pub fn busy_text(io_ms: u64, elapsed: Duration) -> String {
    // io_ms × 10⁶ ns per ms × 1000 tenths of a percent, over the interval in
    // nanoseconds: exactly `io_ms` per second.
    per_second(io_ms, elapsed).map_or_else(|| TOO_LARGE.to_string(), format_cpu_tenths)
}

/// A byte total of `sectors`: `3.2 GiB`.
pub fn bytes_total_text(sectors: u64) -> String {
    sectors
        .checked_mul(SECTOR_BYTES)
        .map_or_else(|| TOO_LARGE.to_string(), format_iec_bytes)
}

/// An interval, to the millisecond below a second and to the tenth of a
/// second above: `250 ms`, `2.0 s`.
pub fn interval_text(elapsed: Duration) -> String {
    if elapsed < Duration::from_secs(1) {
        format!("{} ms", elapsed.as_millis())
    } else {
        format!("{}.{} s", elapsed.as_secs(), elapsed.subsec_millis() / 100)
    }
}

/// Why a device has no rate, as its rate-baseline cell says it.
pub fn baseline_text(why: NewBaseline) -> &'static str {
    match why {
        NewBaseline::FirstRead => "New baseline: first read",
        NewBaseline::NewDevice => "New baseline: device appeared",
        NewBaseline::Recreated => "New baseline: device was recreated",
        NewBaseline::CountersWentBack => "New baseline: a counter went back (reset or overflow)",
        NewBaseline::NoInterval => "New baseline: no time passed between reads",
    }
}

/// The heading of the scope line, and its fixed text: what the figures are
/// and which devices the host total adds.
pub const SCOPE_TEXT: &str =
    "Disk activity, from the sample the freshness line above names: per-second rates \
     between two reads of diskstats; a reset, wrapped or recreated device warms up again. \
     The host total adds once each disk with a local device behind it and nothing beneath \
     it (a multipath head's paths where the head accounts no I/O); partitions, stacked \
     devices, loop, zram, RAM disks, empty drives, virtual disks and network block devices \
     (ZFS volumes, nbd, rbd) are listed, not added.";

const TOTAL_PREFIX: &str = "Host disk total";
const DEVICES_PREFIX: &str = "Devices";
/// How many counted disks the total line names before it counts the rest.
const NAMED_DISKS: usize = 4;

/// The three lines of the disk activity section (PX-055): the scope, the
/// host total and the device count, in published order.
pub use crate::devtable::Lines;

/// The lines before any sample.
pub fn unsampled() -> Lines {
    let line =
        |label: &str| Line::new(format!("{label}: {}", summary::NOT_SAMPLED), TextRole::Body);
    Lines {
        scope: Line::new(SCOPE_TEXT.to_string(), TextRole::Caption),
        total: line(TOTAL_PREFIX),
        devices: line(DEVICES_PREFIX),
    }
}

/// The lines one sample's disk figure states, `unlisted` of its devices left
/// out of the table.
pub fn describe(disks: &DiskFigure, unlisted: usize) -> Lines {
    let scope = Line::new(SCOPE_TEXT.to_string(), TextRole::Caption);
    let activity = match disks {
        Ok(activity) => activity,
        Err(gap) => {
            let (text, role) = match &gap.fault {
                Some((line, fault)) => (
                    format!(
                        "{} (diskstats line {line} {})",
                        missing(MissingReason::Unavailable),
                        line_fault_text(fault)
                    ),
                    TextRole::Warning,
                ),
                None => summary::gap(gap.gap, "diskstats", "device lines"),
            };
            return Lines {
                scope,
                total: Line::new(format!("{TOTAL_PREFIX}: {text}"), role),
                devices: Line::new(format!("{DEVICES_PREFIX}: {text}"), role),
            };
        }
    };
    Lines {
        scope,
        total: total_line(&total(activity)),
        devices: devices_line(activity, unlisted),
    }
}

fn total_line(total: &Total) -> Line {
    match total {
        Total::Measured { disks, sum } => {
            let mut named = disks
                .iter()
                .take(NAMED_DISKS)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            if disks.len() > NAMED_DISKS {
                named.push_str(&format!(" and {} more", disks.len() - NAMED_DISKS));
            }
            let elapsed = sum.elapsed;
            let mut text = format!(
                "{TOTAL_PREFIX} ({} {}: {named}), over {}: read {} · written {} · reads {} · \
                 writes {}",
                disks.len(),
                if disks.len() == 1 { "disk" } else { "disks" },
                interval_text(elapsed),
                bytes_rate_text(sum.sectors_read, elapsed),
                bytes_rate_text(sum.sectors_written, elapsed),
                operations_rate_text(sum.reads, elapsed),
                operations_rate_text(sum.writes, elapsed),
            );
            match sum.discard_sectors {
                Some(sectors) => text.push_str(&format!(
                    " · discarded {}",
                    bytes_rate_text(sectors, elapsed)
                )),
                None => text.push_str(" · discards not reported by every disk"),
            }
            match sum.flushes {
                Some(flushes) => text.push_str(&format!(
                    " · flushes {}",
                    operations_rate_text(flushes, elapsed)
                )),
                None => text.push_str(" · flushes not reported by every disk"),
            }
            Line::new(text, TextRole::Body)
        }
        Total::WarmingUp { disks, first, why } => Line::new(
            format!(
                "{TOTAL_PREFIX} ({disks} {}): {WARMING_UP} ({first}: {}; no total until every \
                 disk has a rate)",
                if *disks == 1 { "disk" } else { "disks" },
                baseline_text(*why)
            ),
            TextRole::Body,
        ),
        Total::NoDisks => Line::new(
            format!(
                "{TOTAL_PREFIX}: none (no device read is a disk with hardware behind it and \
                 nothing beneath it)"
            ),
            TextRole::Body,
        ),
        Total::Unavailable(gap) => Line::new(
            format!(
                "{TOTAL_PREFIX}: {} ({})",
                missing(MissingReason::Unavailable),
                total_gap(gap)
            ),
            TextRole::Warning,
        ),
    }
}

fn missing(reason: MissingReason) -> &'static str {
    crate::metric::missing_text(reason)
}

/// What is wrong with a refused `diskstats` line, after `line N`.
pub fn line_fault_text(fault: &LineFault) -> String {
    match fault {
        LineFault::TooLong => format!(
            "is longer than {} bytes",
            crate::procfs::MAX_DISKSTATS_LINE_BYTES
        ),
        LineFault::NoDeviceFields => "does not start with a major, a minor and a name".to_string(),
        LineFault::BadName => format!(
            "names a device in other than printable ASCII of at most {} bytes",
            crate::source::MAX_DISK_NAME_BYTES
        ),
        LineFault::TooFewCounters(count) => format!("has {count} counters, fewer than 11"),
        LineFault::TooManyCounters => format!(
            "has more than {} counters",
            crate::procfs::MAX_DISKSTATS_FIELDS
        ),
        LineFault::BadCounter => "has a counter that is not a decimal of 64 bits".to_string(),
        LineFault::Duplicate(name) => format!("lists {name} again"),
    }
}

/// `N device(s) listed past the bound … not read`, a lower bound where the
/// read was cut. `not_read` is never 0 for a read that is not complete.
fn past_bound(not_read: usize, truncated: bool) -> String {
    format!(
        "{}{not_read} {} listed past the bound of {MAX_DISK_DEVICES} {} not read",
        if truncated { "at least " } else { "" },
        if not_read == 1 { "device" } else { "devices" },
        if not_read == 1 { "was" } else { "were" },
    )
}

fn total_gap(gap: &TotalGap) -> String {
    match gap {
        TotalGap::NotEveryDeviceRead {
            not_read,
            truncated,
        } => format!(
            "{}, and any may be a disk",
            past_bound(*not_read, *truncated)
        ),
        TotalGap::StackingUnknown {
            device,
            gap,
            others,
        } => {
            let mut text = format!(
                "the stacking of {device} is not known ({}), so whether it is a disk is not known",
                topology_gap_text(*gap)
            );
            if *others > 0 {
                text.push_str(&format!(
                    "; nor is that of {others} other {}",
                    if *others == 1 { "device" } else { "devices" }
                ));
            }
            text
        }
        TotalGap::Unaccounted { device, others } => {
            let mut text = format!(
                "{device} accounts no I/O (its queue/iostats is 0), so a total would leave its \
                 I/O out"
            );
            if *others > 0 {
                text.push_str(&format!(
                    "; nor {} {others} other {}",
                    if *others == 1 { "does" } else { "do" },
                    if *others == 1 { "device" } else { "devices" }
                ));
            }
            text
        }
        TotalGap::TooLarge => "a sum passes 64 bits".to_string(),
        TotalGap::IntervalsDiffer => "the disks were measured over different intervals".to_string(),
    }
}

/// Why a device's stacking is not known, in a few words naming the fault.
pub fn topology_gap_text(gap: TopologyGap) -> String {
    match gap {
        TopologyGap::NotProvided => "this source reads no sysfs block directory".to_string(),
        TopologyGap::NotListed => "no sysfs entry by its name".to_string(),
        TopologyGap::Unread(MissingReason::Denied) => {
            "reading its sysfs entry was refused".to_string()
        }
        TopologyGap::Unread(MissingReason::Unavailable) => {
            "its sysfs entry could not be read".to_string()
        }
        TopologyGap::NoDevAttribute => "its sysfs entry has no dev attribute".to_string(),
        TopologyGap::UnusableDev => "its sysfs dev attribute is not a major:minor".to_string(),
        TopologyGap::Mismatch { major, minor } => {
            format!("its sysfs dev attribute names {major}:{minor}, another device")
        }
        TopologyGap::ParentNoDevAttribute => {
            "it is a partition and its disk's sysfs entry has no dev attribute".to_string()
        }
        TopologyGap::ParentUnusableDev => {
            "it is a partition and its disk's sysfs dev attribute is not a major:minor".to_string()
        }
        TopologyGap::NoMultipathHead => {
            "it is a hidden device and no visible device among those read claims it".to_string()
        }
        TopologyGap::UnusableIostats => {
            "its sysfs queue/iostats attribute is not 0 or 1".to_string()
        }
        TopologyGap::ParentUnusableIostats => {
            "it is a partition and its disk's sysfs queue/iostats attribute is not 0 or 1"
                .to_string()
        }
        TopologyGap::ParentIostatsUnread(MissingReason::Denied) => {
            "it is a partition and reading its disk's sysfs queue/iostats was refused".to_string()
        }
        TopologyGap::ParentIostatsUnread(MissingReason::Unavailable) => {
            "it is a partition and its disk's sysfs queue/iostats could not be read".to_string()
        }
    }
}

/// Whether `disks` was read and its host total is not stated.
pub fn withheld(disks: &DiskFigure) -> bool {
    matches!(disks, Ok(activity) if matches!(total(activity), Total::Unavailable(_)))
}

/// The Disks page's summary line in the dashboard's window
/// ([`crate::devtable::window_summary`]).
pub fn window_summary(activity: &DiskActivity) -> String {
    crate::devtable::window_summary(
        ["device", "devices"],
        activity.devices.len(),
        (!matches!(total(activity), Total::Unavailable(_))).then(|| {
            activity
                .devices
                .iter()
                .filter(|device| counted(&device.topology) == Counted::Yes)
                .count()
        }),
        activity
            .devices
            .iter()
            .filter_map(|device| match device.rate {
                DiskRate::Measured(interval) => Some(interval.elapsed),
                DiskRate::WarmingUp(_) => None,
            }),
    )
}

fn devices_line(activity: &DiskActivity, unlisted: usize) -> Line {
    let read = activity.devices.len();
    let added = activity
        .devices
        .iter()
        .filter(|device| counted(&device.topology) == Counted::Yes)
        .count();
    let unknown = activity
        .devices
        .iter()
        .filter(|device| matches!(counted(&device.topology), Counted::Unknown(_)))
        .count();
    let unaccounted = activity
        .devices
        .iter()
        .filter(|device| counted(&device.topology) == Counted::Unaccounted)
        .count();
    let mut text = format!(
        "{DEVICES_PREFIX}: {read} read · {added} added to the host total · {} listed and not \
         added",
        read - added - unknown - unaccounted
    );
    if unknown > 0 {
        text.push_str(&format!(" · {unknown} of unknown stacking"));
    }
    if unaccounted > 0 {
        text.push_str(&format!(" · {unaccounted} accounting no I/O"));
    }
    if unlisted > 0 {
        text.push_str(&format!(
            " · {unlisted} not listed in the table, whose share of a client's snapshot is full \
             (still in the host total where added)"
        ));
    }
    let mut role = TextRole::Body;
    if !activity.complete() {
        text.push_str(&format!(
            " · {}{} more listed and not read (bound {MAX_DISK_DEVICES})",
            if activity.truncated { "at least " } else { "" },
            activity.not_read
        ));
        role = TextRole::Warning;
    }
    if unknown > 0 || unaccounted > 0 {
        role = TextRole::Warning;
    }
    Line::new(text, role)
}

/// The table's cells for one device, in [`crate::disks::DEVICE_COLUMNS`]
/// order: each a string, each a word where there is no value.
pub fn cells(device: &DiskDevice) -> Vec<Value> {
    let counters = &device.counters;
    let partition = matches!(
        device.topology,
        Ok(DiskTopology {
            kind: DiskKind::Partition { .. },
            ..
        })
    );
    let measured = match device.rate {
        DiskRate::Measured(interval) => Some(interval),
        DiskRate::WarmingUp(_) => None,
    };
    // A queue that accounts no I/O leaves its counters still: no rate of it
    // is a measurement, and none reads as one.
    let unaccounted = matches!(
        device.topology,
        Ok(DiskTopology {
            iostats: Some(false),
            ..
        })
    );
    let rated = |text: &dyn Fn(&DiskInterval) -> String| {
        if unaccounted {
            return UNACCOUNTED.to_string();
        }
        measured
            .as_ref()
            .map_or_else(|| WARMING_UP.to_string(), text)
    };
    let discarded = match (counters.discards, &measured) {
        _ if unaccounted => UNACCOUNTED.to_string(),
        (None, _) => NOT_REPORTED.to_string(),
        (Some(_), None) => WARMING_UP.to_string(),
        (Some(_), Some(interval)) => match interval.discard_sectors {
            Some(sectors) => bytes_rate_text(sectors, interval.elapsed),
            None => NOT_REPORTED.to_string(),
        },
    };
    let flushes = match (counters.flushes, &measured) {
        _ if unaccounted => UNACCOUNTED.to_string(),
        (None, _) => NOT_REPORTED.to_string(),
        (Some(_), _) if partition => NOT_TRACKED_FOR_PARTITIONS.to_string(),
        (Some(_), None) => WARMING_UP.to_string(),
        (Some(_), Some(interval)) => match interval.flushes {
            Some(flushes) => operations_rate_text(flushes, interval.elapsed),
            None => NOT_REPORTED.to_string(),
        },
    };
    let baseline = match device.rate {
        DiskRate::Measured(interval) => {
            format!("Measured over {}", interval_text(interval.elapsed))
        }
        DiskRate::WarmingUp(why) => baseline_text(why).to_string(),
    };
    [
        counters.name.clone(),
        kind_text(&device.topology),
        counted_text(&counted(&device.topology)),
        rated(&|interval| bytes_rate_text(interval.sectors_read, interval.elapsed)),
        rated(&|interval| bytes_rate_text(interval.sectors_written, interval.elapsed)),
        rated(&|interval| operations_rate_text(interval.reads, interval.elapsed)),
        rated(&|interval| operations_rate_text(interval.writes, interval.elapsed)),
        rated(&|interval| busy_text(interval.io_ms, interval.elapsed)),
        // A queue that accounts no I/O counts none in flight and adds
        // nothing to the totals either (blk-mq accounts a request only when
        // its queue's iostats is on): they are words too.
        if unaccounted {
            UNACCOUNTED.to_string()
        } else {
            counters.in_flight.to_string()
        },
        discarded,
        flushes,
        if unaccounted {
            UNACCOUNTED.to_string()
        } else {
            bytes_total_text(counters.sectors_read)
        },
        if unaccounted {
            UNACCOUNTED.to_string()
        } else {
            bytes_total_text(counters.sectors_written)
        },
        baseline,
        identity_text(device),
    ]
    .into_iter()
    .map(Value::String)
    .collect()
}

/// What a device is, and what is beneath it.
pub fn kind_text(topology: &Result<DiskTopology, TopologyGap>) -> String {
    let topology = match topology {
        Ok(topology) => topology,
        Err(gap) => {
            let state = match gap {
                TopologyGap::Unread(MissingReason::Denied)
                | TopologyGap::ParentIostatsUnread(MissingReason::Denied) => {
                    missing(MissingReason::Denied)
                }
                _ => missing(MissingReason::Unavailable),
            };
            return format!("{state}: {}", topology_gap_text(*gap));
        }
    };
    let mut text = match &topology.kind {
        DiskKind::Disk => "disk".to_string(),
        DiskKind::Partition { parent } => format!("partition of {parent}"),
        DiskKind::DeviceMapper { name: Some(name) } => format!("device-mapper {name}"),
        DiskKind::DeviceMapper { name: None } => "device-mapper".to_string(),
        DiskKind::Md => "md RAID".to_string(),
        DiskKind::Loop => "loop".to_string(),
        DiskKind::Zram => "zram".to_string(),
        DiskKind::RamDisk => "RAM disk".to_string(),
        DiskKind::Stacked => "stacked".to_string(),
        DiskKind::HiddenPath { head: Some(head) } => format!("NVMe multipath path of {head}"),
        DiskKind::HiddenPath { head: None } => "NVMe multipath path".to_string(),
        DiskKind::MultipathPath { head } => {
            format!("NVMe multipath path of {head}, which accounts no I/O")
        }
        DiskKind::MultipathHead => "NVMe multipath head accounting no I/O".to_string(),
        DiskKind::NetworkBlock { bus } => format!("network block device ({bus} bus)"),
        DiskKind::NoMedium => "disk with no medium".to_string(),
        DiskKind::Virtual => "virtual disk (no hardware device)".to_string(),
    };
    if !topology.lower.is_empty() {
        text.push_str(" on ");
        text.push_str(&topology.lower.join(", "));
        if topology.lower_omitted > 0 {
            text.push_str(&format!(" and {} more", topology.lower_omitted));
        }
    }
    text
}

/// Whether a device is in the host total, as its cell says it.
pub fn counted_text(counted: &Counted) -> String {
    match counted {
        Counted::Yes => "Added".to_string(),
        Counted::NotAdded(why) => format!("Not added ({why})"),
        Counted::Unknown(_) => "Unknown".to_string(),
        Counted::Unaccounted => "Unknown (its queue accounts no I/O)".to_string(),
    }
}

/// The device's numbers and, where sysfs states them, its disk sequence
/// number and a stable identifier.
pub fn identity_text(device: &DiskDevice) -> String {
    let counters = &device.counters;
    let mut text = format!("{}:{}", counters.major, counters.minor);
    if let Ok(topology) = &device.topology {
        if let Some(diskseq) = topology.diskseq {
            text.push_str(&format!(" · diskseq {diskseq}"));
        }
        if let Some(id) = &topology.stable_id {
            text.push_str(&format!(" · {id}"));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{DiscardCounters, FigureGap};

    const SECOND: Duration = Duration::from_secs(1);

    fn counters(name: &str, major: u32, minor: u32, step: u64) -> DiskCounters {
        DiskCounters {
            major,
            minor,
            name: name.to_string(),
            reads: 100 * step,
            sectors_read: 2048 * step,
            writes: 50 * step,
            sectors_written: 4096 * step,
            in_flight: step % 3,
            io_ms: 250 * step,
            discards: Some(DiscardCounters {
                completed: step,
                sectors: 8 * step,
            }),
            flushes: Some(10 * step),
        }
    }

    fn topology(kind: DiskKind) -> Result<DiskTopology, TopologyGap> {
        Ok(DiskTopology {
            kind,
            lower: Vec::new(),
            lower_omitted: 0,
            diskseq: Some(1),
            stable_id: None,
            iostats: None,
        })
    }

    fn device(counters: DiskCounters, kind: DiskKind, rate: DiskRate) -> DiskDevice {
        DiskDevice {
            counters,
            topology: topology(kind),
            rate,
        }
    }

    fn measured(step: u64) -> DiskRate {
        DiskRate::Measured(DiskInterval {
            elapsed: SECOND,
            reads: 100 * step,
            sectors_read: 2048 * step,
            writes: 50 * step,
            sectors_written: 4096 * step,
            io_ms: 250 * step,
            discard_sectors: Some(8 * step),
            flushes: Some(10 * step),
        })
    }

    fn activity(devices: Vec<DiskDevice>) -> DiskActivity {
        DiskActivity {
            devices,
            not_read: 0,
            truncated: false,
        }
    }

    /// Runs `rates_since` over reads of `devices` at `now`, threading the
    /// baselines through.
    fn read(
        baselines: &mut Option<Baselines>,
        now: Duration,
        devices: &[(DiskCounters, Option<u64>)],
    ) -> Vec<DiskRate> {
        let keyed: Vec<(&DiskCounters, Option<u64>)> = devices
            .iter()
            .map(|(counters, diskseq)| (counters, *diskseq))
            .collect();
        let (rates, next) = rates_since(baselines.as_ref(), now, &keyed);
        *baselines = Some(next);
        rates
    }

    #[test]
    fn a_rate_is_the_difference_of_two_reads_over_the_monotonic_interval() {
        let mut baselines = None;
        let first = read(
            &mut baselines,
            SECOND,
            &[(counters("sda", 8, 0, 1), Some(4))],
        );
        assert_eq!(first, [DiskRate::WarmingUp(NewBaseline::FirstRead)]);
        let second = read(
            &mut baselines,
            3 * SECOND,
            &[(counters("sda", 8, 0, 3), Some(4))],
        );
        assert_eq!(
            second,
            [DiskRate::Measured(DiskInterval {
                elapsed: 2 * SECOND,
                reads: 200,
                sectors_read: 4096,
                writes: 100,
                sectors_written: 8192,
                io_ms: 500,
                discard_sectors: Some(16),
                flushes: Some(20),
            })]
        );
        // The in-flight level is not a counter: it may fall and the device is
        // still measured.
        let mut busy = counters("sda", 8, 0, 4);
        busy.in_flight = 9;
        let mut idle = counters("sda", 8, 0, 5);
        idle.in_flight = 0;
        read(&mut baselines, 4 * SECOND, &[(busy, Some(4))]);
        assert!(matches!(
            read(&mut baselines, 5 * SECOND, &[(idle, Some(4))])[0],
            DiskRate::Measured(_)
        ));
    }

    /// Every case that is not two reads of the same device over a positive
    /// interval is a new baseline, never a zero rate and never a wrapped one,
    /// and the read after it is measured from it.
    #[test]
    fn hotplug_recreation_reset_and_a_zero_interval_each_start_a_new_baseline() {
        let mut baselines = None;
        read(
            &mut baselines,
            SECOND,
            &[(counters("sda", 8, 0, 5), Some(4))],
        );
        // Hot-plugged: a device the last read did not list.
        let rates = read(
            &mut baselines,
            2 * SECOND,
            &[
                (counters("sda", 8, 0, 6), Some(4)),
                (counters("sdb", 8, 16, 1), Some(9)),
            ],
        );
        assert!(matches!(rates[0], DiskRate::Measured(_)));
        assert_eq!(rates[1], DiskRate::WarmingUp(NewBaseline::NewDevice));
        // Removed, then back: its baseline was forgotten with it.
        read(
            &mut baselines,
            3 * SECOND,
            &[(counters("sda", 8, 0, 7), Some(4))],
        );
        let rates = read(
            &mut baselines,
            4 * SECOND,
            &[
                (counters("sda", 8, 0, 8), Some(4)),
                (counters("sdb", 8, 16, 9), Some(9)),
            ],
        );
        assert_eq!(rates[1], DiskRate::WarmingUp(NewBaseline::NewDevice));
        // Recreated between two reads: the same name under a new disk
        // sequence number, or under another major:minor, even with counters
        // that went up.
        let rates = read(
            &mut baselines,
            5 * SECOND,
            &[
                (counters("sda", 8, 0, 9), Some(5)),
                (counters("sdb", 8, 32, 10), Some(9)),
            ],
        );
        assert_eq!(
            rates,
            [
                DiskRate::WarmingUp(NewBaseline::Recreated),
                DiskRate::WarmingUp(NewBaseline::Recreated)
            ]
        );
        // A diskseq sysfs could not read is not evidence of recreation.
        let rates = read(
            &mut baselines,
            6 * SECOND,
            &[(counters("sda", 8, 0, 10), None)],
        );
        assert!(matches!(rates[0], DiskRate::Measured(_)));
        // No time between the reads: no interval to divide.
        let rates = read(
            &mut baselines,
            6 * SECOND,
            &[(counters("sda", 8, 0, 10), None)],
        );
        assert_eq!(rates, [DiskRate::WarmingUp(NewBaseline::NoInterval)]);
        // A clock that went back is no interval either.
        let rates = read(&mut baselines, SECOND, &[(counters("sda", 8, 0, 11), None)]);
        assert_eq!(rates, [DiskRate::WarmingUp(NewBaseline::NoInterval)]);
        // Each counter going back on its own is a reset, never a wrap.
        let base = counters("sda", 8, 0, 20);
        let resets: [fn(&mut DiskCounters); 8] = [
            |c| c.reads -= 1,
            |c| c.sectors_read -= 1,
            |c| c.writes -= 1,
            |c| c.sectors_written -= 1,
            |c| c.io_ms -= 1,
            |c| c.discards.as_mut().unwrap().completed -= 1,
            |c| c.discards.as_mut().unwrap().sectors -= 1,
            |c| *c.flushes.as_mut().unwrap() -= 1,
        ];
        for (case, reset) in resets.iter().enumerate() {
            let mut baselines = None;
            read(&mut baselines, SECOND, &[(base.clone(), Some(4))]);
            let mut after = base.clone();
            reset(&mut after);
            assert_eq!(
                read(&mut baselines, 2 * SECOND, &[(after.clone(), Some(4))]),
                [DiskRate::WarmingUp(NewBaseline::CountersWentBack)],
                "case {case}"
            );
            // The next read is measured from the reset counters.
            let mut next = after.clone();
            next.reads += 7;
            let rates = read(&mut baselines, 3 * SECOND, &[(next, Some(4))]);
            let DiskRate::Measured(interval) = rates[0] else {
                panic!("case {case}: {rates:?}");
            };
            assert_eq!(
                (interval.elapsed, interval.reads),
                (SECOND, 7),
                "case {case}"
            );
        }
        // A counter reset to zero after a large value: a new baseline, not
        // u64::MAX worth of reads.
        let mut baselines = None;
        read(
            &mut baselines,
            SECOND,
            &[(counters("sda", 8, 0, 1 << 40), Some(4))],
        );
        assert_eq!(
            read(
                &mut baselines,
                2 * SECOND,
                &[(counters("sda", 8, 0, 0), Some(4))]
            ),
            [DiskRate::WarmingUp(NewBaseline::CountersWentBack)]
        );
    }

    #[test]
    fn optional_counters_are_differenced_only_where_both_reads_carry_them() {
        let mut baselines = None;
        let mut old = counters("sda", 8, 0, 1);
        old.discards = None;
        old.flushes = None;
        read(&mut baselines, SECOND, &[(old, Some(4))]);
        let rates = read(
            &mut baselines,
            2 * SECOND,
            &[(counters("sda", 8, 0, 2), Some(4))],
        );
        let DiskRate::Measured(interval) = rates[0] else {
            panic!("{rates:?}")
        };
        assert_eq!((interval.discard_sectors, interval.flushes), (None, None));
    }

    /// The aggregate rule: only whole disks at the bottom of a stack are
    /// added, each once.
    #[test]
    fn the_host_total_adds_each_bottom_disk_once_and_nothing_stacked_on_it() {
        let stacked = |name: &str, kind: DiskKind, step| {
            device(counters(name, 9, 0, step), kind, measured(step))
        };
        let host = activity(vec![
            stacked("sda", DiskKind::Disk, 1),
            stacked(
                "sda1",
                DiskKind::Partition {
                    parent: "sda".into(),
                },
                100,
            ),
            stacked(
                "sda2",
                DiskKind::Partition {
                    parent: "sda".into(),
                },
                100,
            ),
            stacked(
                "dm-0",
                DiskKind::DeviceMapper {
                    name: Some("vg-root".into()),
                },
                100,
            ),
            stacked("md0", DiskKind::Md, 100),
            stacked("sdb", DiskKind::Disk, 2),
            stacked("loop0", DiskKind::Loop, 100),
            stacked("zram0", DiskKind::Zram, 100),
            stacked("ram0", DiskKind::RamDisk, 100),
            stacked("bcache0", DiskKind::Stacked, 100),
            stacked(
                "nvme0c0n1",
                DiskKind::HiddenPath {
                    head: Some("nvme0n1".into()),
                },
                100,
            ),
            stacked("rbd0", DiskKind::NetworkBlock { bus: "rbd".into() }, 100),
            stacked("nvme1n1", DiskKind::MultipathHead, 100),
            stacked("sr0", DiskKind::NoMedium, 100),
            stacked("zd0", DiskKind::Virtual, 100),
            stacked("nvme0n1", DiskKind::Disk, 4),
        ]);
        let Total::Measured { disks, sum } = total(&host) else {
            panic!("{:?}", total(&host));
        };
        assert_eq!(disks, ["sda", "sdb", "nvme0n1"]);
        // 1 + 2 + 4 steps of each counter: nothing else is added.
        assert_eq!(
            sum,
            DiskInterval {
                elapsed: SECOND,
                reads: 700,
                sectors_read: 2048 * 7,
                writes: 350,
                sectors_written: 4096 * 7,
                io_ms: 250 * 7,
                discard_sectors: Some(56),
                flushes: Some(70),
            }
        );
        for (name, expected) in [
            ("sda", Counted::Yes),
            ("sda1", Counted::NotAdded("partition: counted on its disk")),
            (
                "dm-0",
                Counted::NotAdded("stacked: counted on the devices beneath it"),
            ),
            (
                "md0",
                Counted::NotAdded("stacked: counted on the devices beneath it"),
            ),
            (
                "loop0",
                Counted::NotAdded("loop: counted where its backing file is stored"),
            ),
            ("zram0", Counted::NotAdded("memory, not storage")),
            ("ram0", Counted::NotAdded("memory, not storage")),
            (
                "bcache0",
                Counted::NotAdded("stacked: counted on the devices beneath it"),
            ),
            (
                "nvme0c0n1",
                Counted::NotAdded("multipath path: counted as its head"),
            ),
            (
                "rbd0",
                Counted::NotAdded("network block device: it may sit on disks of this host"),
            ),
            (
                "nvme1n1",
                Counted::NotAdded("multipath head that accounts no I/O: its paths are added"),
            ),
            ("sr0", Counted::NotAdded("no medium: size 0")),
            (
                "zd0",
                Counted::NotAdded("virtual block device: it may sit on other disks"),
            ),
        ] {
            let device = host
                .devices
                .iter()
                .find(|device| device.counters.name == name)
                .unwrap();
            assert_eq!(counted(&device.topology), expected, "{name}");
        }
    }

    /// 20,000 generated stacks: the total equals the sum over whole disks
    /// alone, whatever every other device's counters say, and no disk is
    /// added twice. SplitMix64, so every case reproduces.
    #[test]
    fn generated_stacks_never_double_count_and_never_add_a_stacked_device() {
        let mut state = 0x5EED_D15C_0000_0055u64;
        let mut next = move || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let kinds = [
            DiskKind::Disk,
            DiskKind::Partition { parent: "x".into() },
            DiskKind::DeviceMapper { name: None },
            DiskKind::Md,
            DiskKind::Loop,
            DiskKind::Zram,
            DiskKind::RamDisk,
            DiskKind::Stacked,
            DiskKind::HiddenPath {
                head: Some("h".into()),
            },
            DiskKind::MultipathHead,
            DiskKind::NetworkBlock { bus: "rbd".into() },
            DiskKind::NoMedium,
            DiskKind::Virtual,
        ];
        for case in 0..20_000 {
            let count = 1 + next() % 12;
            let devices: Vec<DiskDevice> = (0..count)
                .map(|index| {
                    let kind = kinds[(next() % kinds.len() as u64) as usize].clone();
                    let step = next() % 1_000_000;
                    device(
                        counters(&format!("d{index}"), 8, index as u32, step),
                        kind,
                        measured(step),
                    )
                })
                .collect();
            let disks: Vec<&DiskDevice> = devices
                .iter()
                .filter(|device| {
                    matches!(
                        device.topology,
                        Ok(DiskTopology {
                            kind: DiskKind::Disk,
                            ..
                        })
                    )
                })
                .collect();
            let expected_reads: u64 = disks
                .iter()
                .map(|device| match device.rate {
                    DiskRate::Measured(interval) => interval.reads,
                    DiskRate::WarmingUp(_) => unreachable!(),
                })
                .sum();
            match total(&activity(devices.clone())) {
                Total::Measured { disks: names, sum } => {
                    assert_eq!(names.len(), disks.len(), "case {case}");
                    assert_eq!(sum.reads, expected_reads, "case {case}");
                }
                Total::NoDisks => assert!(disks.is_empty(), "case {case}"),
                other => panic!("case {case}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_total_that_cannot_be_stated_says_why_and_never_sums_part_of_the_host() {
        let disk = |name: &str, rate| device(counters(name, 8, 0, 1), DiskKind::Disk, rate);
        // A counted disk warming up warms the whole total up.
        let warming = activity(vec![
            disk("sda", measured(1)),
            disk("sdb", DiskRate::WarmingUp(NewBaseline::NewDevice)),
        ]);
        assert_eq!(
            total(&warming),
            Total::WarmingUp {
                disks: 2,
                first: "sdb".into(),
                why: NewBaseline::NewDevice
            }
        );
        // A device whose stacking is unknown may be a disk.
        let mut unknown = activity(vec![disk("sda", measured(1)), disk("sdb", measured(1))]);
        unknown.devices[1].topology = Err(TopologyGap::Unread(MissingReason::Denied));
        assert_eq!(
            total(&unknown),
            Total::Unavailable(TotalGap::StackingUnknown {
                device: "sdb".into(),
                gap: TopologyGap::Unread(MissingReason::Denied),
                others: 0
            })
        );
        // Devices listed past the bound may be disks.
        let mut partial = activity(vec![disk("sda", measured(1))]);
        partial.not_read = 3;
        assert_eq!(
            total(&partial),
            Total::Unavailable(TotalGap::NotEveryDeviceRead {
                not_read: 3,
                truncated: false
            })
        );
        partial.not_read = 0;
        partial.truncated = true;
        assert!(matches!(
            total(&partial),
            Total::Unavailable(TotalGap::NotEveryDeviceRead {
                truncated: true,
                ..
            })
        ));
        // A sum past 64 bits is refused, never wrapped.
        let huge = |name| {
            device(
                counters(name, 8, 0, 1),
                DiskKind::Disk,
                DiskRate::Measured(DiskInterval {
                    elapsed: SECOND,
                    reads: u64::MAX,
                    sectors_read: 0,
                    writes: 0,
                    sectors_written: 0,
                    io_ms: 0,
                    discard_sectors: None,
                    flushes: None,
                }),
            )
        };
        assert_eq!(
            total(&activity(vec![huge("sda"), huge("sdb")])),
            Total::Unavailable(TotalGap::TooLarge)
        );
        // Only partitions and stacked devices: there is no disk to add.
        assert_eq!(
            total(&activity(vec![device(
                counters("loop0", 7, 0, 1),
                DiskKind::Loop,
                measured(1)
            )])),
            Total::NoDisks
        );
        // A disk without the discard counters: the total does not sum them.
        let mut old = disk("sdb", measured(1));
        if let DiskRate::Measured(interval) = &mut old.rate {
            interval.discard_sectors = None;
        }
        let Total::Measured { sum, .. } = total(&activity(vec![disk("sda", measured(1)), old]))
        else {
            panic!()
        };
        assert_eq!(sum.discard_sectors, None);
        assert_eq!(sum.flushes, Some(20));
    }

    #[test]
    fn rates_are_exact_truncated_and_never_clamped() {
        // 2048 sectors in 2 s: 512 KiB/s.
        assert_eq!(bytes_rate_text(2048, 2 * SECOND), "512.0 KiB/s");
        assert_eq!(bytes_rate_text(1, SECOND), "512 B/s");
        assert_eq!(bytes_rate_text(0, SECOND), "0 B/s");
        // A third of an operation per second, truncated.
        assert_eq!(operations_rate_text(1, 3 * SECOND), "0.3/s");
        assert_eq!(
            operations_rate_text(25, Duration::from_millis(250)),
            "100.0/s"
        );
        // Busy: 750 ms in 1.5 s is 50.0%; jiffy rounding above 100% is shown.
        assert_eq!(busy_text(750, Duration::from_millis(1500)), "50.0%");
        assert_eq!(busy_text(1004, SECOND), "100.4%");
        // Bytes past 64 bits, and a rate past 64 bits, are said to be.
        assert_eq!(bytes_total_text(u64::MAX), TOO_LARGE);
        assert_eq!(
            bytes_rate_text(u64::MAX / 512, Duration::from_nanos(1)),
            TOO_LARGE
        );
        assert_eq!(bytes_total_text(u64::MAX / 512), "15.9 EiB");
        assert_eq!(interval_text(Duration::from_millis(250)), "250 ms");
        assert_eq!(interval_text(Duration::from_millis(2049)), "2.0 s");
        assert_eq!(per_second(5, Duration::ZERO), None);
    }

    fn texts(cells: Vec<Value>) -> Vec<String> {
        cells
            .into_iter()
            .map(|cell| match cell {
                Value::String(text) => text,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn every_cell_is_a_value_or_a_word_and_a_state_is_never_a_zero() {
        let mut sda = device(counters("sda", 8, 0, 2), DiskKind::Disk, measured(2));
        sda.topology.as_mut().unwrap().stable_id = Some("wwid naa.5000c500a1b2c3d4".into());
        assert_eq!(
            texts(cells(&sda)),
            [
                "sda",
                "disk",
                "Added",
                "2.0 MiB/s",
                "4.0 MiB/s",
                "200.0/s",
                "100.0/s",
                "50.0%",
                "2",
                "8.0 KiB/s",
                "20.0/s",
                "2.0 MiB",
                "4.0 MiB",
                "Measured over 1.0 s",
                "8:0 · diskseq 1 · wwid naa.5000c500a1b2c3d4",
            ]
        );
        // Warming up: every rate is a word; the levels and totals stand.
        let mut part = device(
            counters("sda1", 8, 1, 2),
            DiskKind::Partition {
                parent: "sda".into(),
            },
            DiskRate::WarmingUp(NewBaseline::Recreated),
        );
        part.counters.discards = None;
        let cells = texts(cells(&part));
        assert_eq!(cells[1], "partition of sda");
        assert_eq!(cells[2], "Not added (partition: counted on its disk)");
        for rate in &cells[3..8] {
            assert_eq!(rate, WARMING_UP);
        }
        assert_eq!(cells[9], NOT_REPORTED);
        assert_eq!(cells[10], NOT_TRACKED_FOR_PARTITIONS);
        assert_eq!(cells[13], "New baseline: device was recreated");
        // An unknown stacking is a word too.
        let mut unread = device(counters("sdz", 8, 9, 1), DiskKind::Disk, measured(1));
        unread.topology = Err(TopologyGap::Unread(MissingReason::Denied));
        let cells = texts(cells_of(&unread));
        assert_eq!(cells[1], "Denied: reading its sysfs entry was refused");
        assert_eq!(cells[2], "Unknown");
        assert_eq!(cells[14], "8:9");
        // A kernel without flushes: not reported, never zero.
        let mut old = device(counters("sdc", 8, 32, 1), DiskKind::Disk, measured(1));
        old.counters.flushes = None;
        assert_eq!(texts(cells_of(&old))[10], NOT_REPORTED);
        // Stacking is named, bounded and counted.
        let mut dm = device(
            counters("dm-0", 253, 0, 1),
            DiskKind::DeviceMapper {
                name: Some("vg-root".into()),
            },
            measured(1),
        );
        dm.topology.as_mut().unwrap().lower = vec!["sda2".into(), "sdb1".into()];
        dm.topology.as_mut().unwrap().lower_omitted = 3;
        assert_eq!(
            texts(cells_of(&dm))[1],
            "device-mapper vg-root on sda2, sdb1 and 3 more"
        );
        for state in [
            WARMING_UP,
            NOT_REPORTED,
            NOT_TRACKED_FOR_PARTITIONS,
            TOO_LARGE,
            baseline_text(NewBaseline::CountersWentBack),
        ] {
            assert!(!state.chars().any(|c| c.is_ascii_digit()), "{state}");
        }
    }

    fn cells_of(device: &DiskDevice) -> Vec<Value> {
        cells(device)
    }

    /// In flight is a level, not a counter (verification round 1, F5): it is
    /// stated on the first read and on every new baseline, never warming up.
    #[test]
    fn in_flight_is_stated_on_every_read_whatever_the_rates_say() {
        for rate in [
            DiskRate::WarmingUp(NewBaseline::FirstRead),
            DiskRate::WarmingUp(NewBaseline::NewDevice),
            DiskRate::WarmingUp(NewBaseline::Recreated),
            DiskRate::WarmingUp(NewBaseline::CountersWentBack),
            DiskRate::WarmingUp(NewBaseline::NoInterval),
            measured(1),
        ] {
            let mut sda = device(counters("sda", 8, 0, 1), DiskKind::Disk, rate);
            sda.counters.in_flight = 7;
            let cells = texts(cells(&sda));
            assert_eq!(cells[8], "7", "{rate:?}");
            if matches!(rate, DiskRate::WarmingUp(_)) {
                assert_eq!(cells[3], WARMING_UP);
            }
        }
    }

    #[test]
    fn the_lines_state_the_total_its_scope_and_every_gap() {
        let host = activity(vec![
            device(counters("sda", 8, 0, 2), DiskKind::Disk, measured(2)),
            device(
                counters("sda1", 8, 1, 2),
                DiskKind::Partition {
                    parent: "sda".into(),
                },
                measured(2),
            ),
        ]);
        let lines = describe(&Ok(host.clone()), 0);
        assert_eq!(lines.scope.text, SCOPE_TEXT);
        assert!(SCOPE_TEXT.len() <= crate::summary::MAX_SUMMARY_TEXT_BYTES);
        assert_eq!(
            lines.total.text,
            "Host disk total (1 disk: sda), over 1.0 s: read 2.0 MiB/s · written 4.0 MiB/s · \
             reads 200.0/s · writes 100.0/s · discarded 8.0 KiB/s · flushes 20.0/s"
        );
        assert_eq!(
            lines.devices.text,
            "Devices: 2 read · 1 added to the host total · 1 listed and not added"
        );
        assert_eq!(lines.devices.role, TextRole::Body);
        // Rows left out of the table are counted; the total still covers them.
        let listed = describe(&Ok(host), 1);
        assert!(
            listed.devices.text.ends_with(
                " · 1 not listed in the table, whose share of a client's snapshot is full \
                 (still in the host total where added)"
            ),
            "{}",
            listed.devices.text
        );
        // A figure the sample could not read: the summary's own words, no
        // digit, the warning role.
        for (gap, word) in [
            (
                FigureGap::Unread(MissingReason::Denied),
                "Denied (reading diskstats was refused)",
            ),
            (
                FigureGap::Unread(MissingReason::Unavailable),
                "Unavailable (diskstats could not be read)",
            ),
            (
                FigureGap::Unusable,
                "Unavailable (diskstats has no usable device lines)",
            ),
        ] {
            let lines = describe(&Err(gap.into()), 0);
            assert_eq!(lines.total.text, format!("Host disk total: {word}"));
            assert_eq!(lines.devices.text, format!("Devices: {word}"));
            assert_eq!(lines.total.role, TextRole::Warning);
            assert!(!lines.total.text.chars().any(|c| c.is_ascii_digit()));
        }
        let lines = describe(&Err(FigureGap::NotProvided.into()), 0);
        assert_eq!(lines.total.role, TextRole::Body);
        // Warming up and unavailable totals carry no rate.
        let warming = activity(vec![device(
            counters("sda", 8, 0, 2),
            DiskKind::Disk,
            DiskRate::WarmingUp(NewBaseline::FirstRead),
        )]);
        assert_eq!(
            describe(&Ok(warming), 0).total.text,
            "Host disk total (1 disk): Warming up (sda: New baseline: first read; no total until \
             every disk has a rate)"
        );
        let mut partial = activity(vec![device(
            counters("sda", 8, 0, 2),
            DiskKind::Disk,
            measured(2),
        )]);
        partial.not_read = 2;
        let lines = describe(&Ok(partial), 0);
        assert_eq!(
            lines.total.text,
            "Host disk total: Unavailable (2 devices listed past the bound of 1024 were not \
             read, and any may be a disk)"
        );
        assert_eq!(lines.total.role, TextRole::Warning);
        assert_eq!(lines.devices.role, TextRole::Warning);
        assert!(!lines.total.text.contains("/s"));
        let unsampled = unsampled();
        assert_eq!(unsampled.total.text, "Host disk total: Not sampled");
        assert_eq!(unsampled.devices.text, "Devices: Not sampled");
    }
}
