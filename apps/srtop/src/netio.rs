//! Network interface activity: the rate-baseline and host-total rules and
//! their wording (design §§6, 8, 22, 29; PX-056). The one place that
//! subtracts, sums or divides network counters.
//!
//! These are host and interface figures: what each interface of the
//! collector's network namespace received and sent. No figure is per
//! process, and none is presented as one.
//!
//! The collector ([`crate::procfs`]) reads `/proc/net/dev` and each
//! interface's sysfs entry and stores them exactly ([`NetCounters`],
//! [`NetTopology`]). This module decides three things:
//!
//! * **Rate baselines** ([`rates_since`]). A rate is a difference between
//!   two reads of the same interface over the monotonic time between them.
//!   An interface is the same across two reads when it has the same index
//!   and the same sysfs directory: a rename keeps both, so a renamed
//!   interface keeps its rate and says what it was called. The first read,
//!   an interface the previous read did not list, the same name under
//!   another index or the same index under another sysfs directory (removed
//!   and created again), an index read at only one of the two reads, any
//!   counter that went back, and an interval of zero each start a new
//!   baseline: the interface is warming up and has no rate, never a zero
//!   rate, a negative one or a wrapped one. The kernel's link statistics are
//!   64-bit (`rtnl_link_stats64`); a counter that went back is never taken
//!   for a 32-bit wrap, because a reset cannot be told from one.
//! * **The host total** ([`total`]) adds once each interface with hardware
//!   behind it (a sysfs `device` link) that is not loopback and has no
//!   interface beneath it (no `lower_*` link, and its `iflink` is itself).
//!   Loopback is not added (its traffic never leaves the host), nor are
//!   stacked interfaces (a bond, team, bridge with ports, VLAN, macvlan,
//!   ipvlan or VXLAN bound to a device: their traffic is counted again on
//!   the interfaces beneath them), virtual interfaces (a veth, tun or tap,
//!   WireGuard, a tunnel, a dummy, an empty bridge or bond: no hardware is
//!   behind them, and what they carry to other hosts crosses a hardware
//!   interface too), hardware carried by another interface, a switchdev
//!   port representor (verification round 1: its counters are its function's
//!   vport traffic, which an mlx5 uplink counts too) or a wireless monitor
//!   interface (copies of frames its radio carries). An SR-IOV virtual
//!   function or auxiliary sub-function read beside an added interface of its
//!   parent device makes the total unavailable, naming both: whether the
//!   parent counts the function's traffic depends on the driver. A bond's
//!   hardware slaves and a bridge's hardware ports are added; the bond and
//!   the bridge are not, so nothing is counted twice. What an interface is
//!   comes from sysfs, never from its name. A namespace with no hardware
//!   interface (a container whose only way out is a veth) has no total and
//!   says so: its interfaces' own rates are in the table. An interface whose
//!   kind could not be read, interfaces listed past the read bound, or a
//!   sysfs directory that lists other interfaces than `/proc/net/dev` make
//!   the total unavailable: an interface the sum would leave out may be
//!   hardware. An added interface that is warming up makes the whole total
//!   warm up, so a sum never covers fewer interfaces than it says.
//! * **The wording** of the three lines and of every cell of the interface
//!   table: bytes and packets have separate cells and separate units
//!   (`B/s`, `packets/s`); unavailable, denied, warming-up and too-large
//!   values are words, never digits.
use crate::devtable::Lines;
use crate::diskio::{interval_text, per_second, per_second_scaled, TOO_LARGE, WARMING_UP};
use crate::metric::format_iec_bytes;
use crate::source::{
    InterfaceGap, MissingReason, NetActivity, NetCounters, NetFigure, NetInterface, NetInterval,
    NetKind, NetLineFault, NetRate, NetTopology, NetWarmUp, SysfsCheck, SysfsOnly,
    MAX_NET_INTERFACES,
};
use crate::summary::{self, Line};
use srui_sdk::{TextRole, Value};
use std::collections::HashMap;
use std::time::Duration;

/// What one interface's read left for the next read to subtract from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetBaseline {
    pub counters: NetCounters,
    /// Its index, where sysfs stated it.
    pub ifindex: Option<u32>,
    /// Its sysfs directory's inode, where sysfs stated it.
    pub instance: Option<u64>,
    /// When it was read, on the collector's monotonic clock.
    pub at: Duration,
}

/// One baseline per interface of the last successful read, by name and by
/// index. Rebuilt from every read, so it holds at most
/// [`MAX_NET_INTERFACES`] entries and forgets every interface that went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Baselines {
    by_name: HashMap<String, NetBaseline>,
    by_index: HashMap<u32, String>,
}

impl Baselines {
    /// How many interfaces the baselines hold.
    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    /// Whether the baselines hold no interface.
    pub fn is_empty(&self) -> bool {
        self.by_name.is_empty()
    }
}

/// One interface of a read, as [`rates_since`] keys it: its counters, and
/// its index and sysfs directory inode where sysfs stated them.
pub type Keyed<'a> = (&'a NetCounters, Option<u32>, Option<u64>);

/// Each interface's rate between `previous` (the baselines of the last
/// successful read, or `None` when there was none) and this read at `now`,
/// and the baselines the next read subtracts from: every interface of this
/// read, at `now`.
pub fn rates_since(
    previous: Option<&Baselines>,
    now: Duration,
    interfaces: &[Keyed<'_>],
) -> (Vec<NetRate>, Baselines) {
    let rates = interfaces
        .iter()
        .map(|(counters, ifindex, instance)| match previous {
            None => NetRate::WarmingUp(NetWarmUp::FirstRead),
            Some(previous) => rate(previous, counters, *ifindex, *instance, now),
        })
        .collect();
    let mut next = Baselines::default();
    for (counters, ifindex, instance) in interfaces {
        if let Some(index) = ifindex {
            next.by_index.insert(*index, counters.name.clone());
        }
        next.by_name.insert(
            counters.name.clone(),
            NetBaseline {
                counters: (*counters).clone(),
                ifindex: *ifindex,
                instance: *instance,
                at: now,
            },
        );
    }
    (rates, next)
}

/// One interface's rate since the same interface's last read.
fn rate(
    previous: &Baselines,
    current: &NetCounters,
    ifindex: Option<u32>,
    instance: Option<u64>,
    now: Duration,
) -> NetRate {
    let by_name = previous.by_name.get(&current.name);
    let baseline = match ifindex {
        // The same index is the same interface, whatever it is called now,
        // unless its sysfs directory is another one.
        Some(index) => match previous
            .by_index
            .get(&index)
            .and_then(|name| previous.by_name.get(name))
        {
            Some(baseline) => baseline,
            None => {
                return NetRate::WarmingUp(match by_name {
                    // The name was another index's, or was read with no index.
                    Some(baseline) if baseline.ifindex.is_some() => NetWarmUp::Recreated,
                    Some(_) => NetWarmUp::IdentityUnknown,
                    None => NetWarmUp::NewInterface,
                });
            }
        },
        // With no index, only a name read with no index last time is known
        // to be the same interface.
        None => match by_name {
            Some(baseline) if baseline.ifindex.is_none() => baseline,
            Some(_) => return NetRate::WarmingUp(NetWarmUp::IdentityUnknown),
            None => return NetRate::WarmingUp(NetWarmUp::NewInterface),
        },
    };
    if matches!((baseline.instance, instance), (Some(old), Some(new)) if old != new) {
        return NetRate::WarmingUp(NetWarmUp::Recreated);
    }
    let elapsed = match now.checked_sub(baseline.at) {
        Some(elapsed) if !elapsed.is_zero() => elapsed,
        _ => return NetRate::WarmingUp(NetWarmUp::NoInterval),
    };
    match interval(&baseline.counters, current, elapsed) {
        Some(interval) => NetRate::Measured {
            interval,
            renamed_from: (baseline.counters.name != current.name)
                .then(|| baseline.counters.name.clone()),
        },
        None => NetRate::WarmingUp(NetWarmUp::CountersWentBack),
    }
}

/// The counter differences from `before` to `after`, or `None` when any
/// counter went back.
fn interval(before: &NetCounters, after: &NetCounters, elapsed: Duration) -> Option<NetInterval> {
    Some(NetInterval {
        elapsed,
        rx_bytes: after.rx_bytes.checked_sub(before.rx_bytes)?,
        rx_packets: after.rx_packets.checked_sub(before.rx_packets)?,
        tx_bytes: after.tx_bytes.checked_sub(before.tx_bytes)?,
        tx_packets: after.tx_packets.checked_sub(before.tx_packets)?,
    })
}

/// Whether an interface is added to the host total, and if not, why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Counted {
    Yes,
    /// Listed and not added: its traffic is counted elsewhere, or never
    /// leaves the host, or no hardware is behind it.
    NotAdded(&'static str),
    /// Its kind is not known, so neither is whether it is added.
    Unknown(InterfaceGap),
    /// A virtual function or sub-function of the added interface named:
    /// whether that interface's counters already include this one's
    /// traffic depends on the driver and its switch mode, so neither the
    /// sum with it nor the sum without it is known to be right.
    Unclear(String),
}

/// Why each kind is not added, as the host-total cell says it.
pub const NOT_ADDED_LOOPBACK: &str = "loopback: its traffic never leaves the host";
pub const NOT_ADDED_STACKED: &str = "stacked: counted on the interfaces beneath it";
pub const NOT_ADDED_VIRTUAL: &str = "virtual: no hardware behind it";
pub const NOT_ADDED_CARRIED: &str = "carried by another interface: counted there";
/// A representor is a switch port's view of a function. Sysfs does not say
/// where else that traffic is counted: an mlx5 uplink counts its physical
/// port, so every function's traffic to the wire; other drivers' uplinks
/// count their own queues, so offloaded function traffic may be in no added
/// counter (verification round 2).
pub const NOT_ADDED_REPRESENTOR: &str = "switchdev representor: a function's switch port";
pub const NOT_ADDED_MONITOR: &str = "wireless monitor: copies of its radio's frames";

/// Whether `topology`'s interface is added to the host total (the module's
/// aggregate rule).
pub fn counted(topology: &Result<NetTopology, InterfaceGap>) -> Counted {
    let topology = match topology {
        Ok(topology) => topology,
        Err(gap) => return Counted::Unknown(gap.clone()),
    };
    match &topology.kind {
        NetKind::Hardware { .. } | NetKind::Function { of: None, .. } => Counted::Yes,
        NetKind::Function { of: Some(of), .. } => Counted::Unclear(of.clone()),
        NetKind::Carried { .. } => Counted::NotAdded(NOT_ADDED_CARRIED),
        NetKind::Loopback => Counted::NotAdded(NOT_ADDED_LOOPBACK),
        NetKind::Stacked { .. } => Counted::NotAdded(NOT_ADDED_STACKED),
        NetKind::Virtual { .. } => Counted::NotAdded(NOT_ADDED_VIRTUAL),
        NetKind::Representor { .. } => Counted::NotAdded(NOT_ADDED_REPRESENTOR),
        NetKind::Monitor => Counted::NotAdded(NOT_ADDED_MONITOR),
    }
}

/// The host total of one sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Total {
    /// Every added interface measured over the same interval, summed.
    Measured {
        /// The added interfaces, in the kernel's order.
        interfaces: Vec<String>,
        sum: NetInterval,
    },
    /// At least one added interface has no rate yet: the first named, and why.
    WarmingUp {
        interfaces: usize,
        first: String,
        why: NetWarmUp,
    },
    /// No interface read has hardware behind it with nothing beneath it: a
    /// network namespace whose interfaces are all loopback, stacked,
    /// virtual or carried (a container's). Counts of each.
    NoHardware {
        loopback: usize,
        stacked: usize,
        virtual_: usize,
        carried: usize,
        representors: usize,
        monitors: usize,
    },
    /// No sum can be stated.
    Unavailable(TotalGap),
}

/// Why the host total cannot be stated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TotalGap {
    /// Interfaces were listed and not read: one of them may be added.
    NotEveryInterfaceRead { not_read: usize, truncated: bool },
    /// The sysfs directory lists interfaces `/proc/net/dev` does not.
    SysfsOthers(SysfsOnly),
    /// The sysfs directory could not be listed.
    SysfsUnlisted(MissingReason),
    /// The kind of an interface is not known: it may be added.
    KindUnknown {
        interface: String,
        gap: InterfaceGap,
        others: usize,
    },
    /// A virtual function or sub-function was read beside an added
    /// interface of its parent device: one of them may count the other's
    /// traffic.
    FunctionOfAdded {
        interface: String,
        of: String,
        sr_iov: bool,
        others: usize,
    },
    /// A sum passes 64 bits.
    TooLarge,
    /// Two added interfaces were measured over different intervals, which
    /// one read never produces.
    IntervalsDiffer,
}

/// The host total of `activity` (the module's aggregate rule).
pub fn total(activity: &NetActivity) -> Total {
    if !activity.complete() {
        return Total::Unavailable(TotalGap::NotEveryInterfaceRead {
            not_read: activity.not_read,
            truncated: activity.truncated,
        });
    }
    let mut unknown =
        activity
            .interfaces
            .iter()
            .filter_map(|interface| match counted(&interface.topology) {
                Counted::Unknown(gap) => Some((&interface.counters.name, gap)),
                _ => None,
            });
    if let Some((interface, gap)) = unknown.next() {
        return Total::Unavailable(TotalGap::KindUnknown {
            interface: interface.clone(),
            gap,
            others: unknown.count(),
        });
    }
    match &activity.sysfs {
        SysfsCheck::Others(others) => {
            return Total::Unavailable(TotalGap::SysfsOthers(others.clone()))
        }
        SysfsCheck::Unlisted(reason) => {
            return Total::Unavailable(TotalGap::SysfsUnlisted(*reason))
        }
        SysfsCheck::NotProvided | SysfsCheck::Matches | SysfsCheck::Unchecked => {}
    }
    let mut unclear =
        activity
            .interfaces
            .iter()
            .filter_map(|interface| match &interface.topology {
                Ok(NetTopology {
                    kind:
                        NetKind::Function {
                            of: Some(of),
                            sr_iov,
                            ..
                        },
                    ..
                }) => Some((&interface.counters.name, of, *sr_iov)),
                _ => None,
            });
    if let Some((interface, of, sr_iov)) = unclear.next() {
        return Total::Unavailable(TotalGap::FunctionOfAdded {
            interface: interface.clone(),
            of: of.clone(),
            sr_iov,
            others: unclear.count(),
        });
    }
    let added: Vec<&NetInterface> = activity
        .interfaces
        .iter()
        .filter(|interface| counted(&interface.topology) == Counted::Yes)
        .collect();
    if added.is_empty() {
        let kinds = || {
            activity
                .interfaces
                .iter()
                .filter_map(|interface| interface.topology.as_ref().ok())
                .map(|topology| &topology.kind)
        };
        return Total::NoHardware {
            loopback: kinds().filter(|kind| **kind == NetKind::Loopback).count(),
            stacked: kinds()
                .filter(|kind| matches!(kind, NetKind::Stacked { .. }))
                .count(),
            virtual_: kinds()
                .filter(|kind| matches!(kind, NetKind::Virtual { .. }))
                .count(),
            carried: kinds()
                .filter(|kind| matches!(kind, NetKind::Carried { .. }))
                .count(),
            representors: kinds()
                .filter(|kind| matches!(kind, NetKind::Representor { .. }))
                .count(),
            monitors: kinds().filter(|kind| **kind == NetKind::Monitor).count(),
        };
    }
    if let Some((interface, why)) = added.iter().find_map(|interface| match interface.rate {
        NetRate::WarmingUp(why) => Some((interface, why)),
        NetRate::Measured { .. } => None,
    }) {
        return Total::WarmingUp {
            interfaces: added.len(),
            first: interface.counters.name.clone(),
            why,
        };
    }
    let mut sum: Option<NetInterval> = None;
    for interface in &added {
        let NetRate::Measured { interval, .. } = interface.rate else {
            unreachable!("every added interface was found measured");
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
        interfaces: added
            .iter()
            .map(|interface| interface.counters.name.clone())
            .collect(),
        sum: sum.expect("at least one added interface"),
    }
}

/// `left + right`, field by field, or `None` when a sum passes 64 bits.
fn add(left: &NetInterval, right: &NetInterval) -> Option<NetInterval> {
    Some(NetInterval {
        elapsed: left.elapsed,
        rx_bytes: left.rx_bytes.checked_add(right.rx_bytes)?,
        rx_packets: left.rx_packets.checked_add(right.rx_packets)?,
        tx_bytes: left.tx_bytes.checked_add(right.tx_bytes)?,
        tx_packets: left.tx_packets.checked_add(right.tx_packets)?,
    })
}

/// Bytes per second of `bytes` over `elapsed`, in IEC multiples: `1.5 MiB/s`.
pub fn bytes_rate_text(bytes: u64, elapsed: Duration) -> String {
    per_second(bytes, elapsed).map_or_else(
        || TOO_LARGE.to_string(),
        |rate| format!("{}/s", format_iec_bytes(rate)),
    )
}

/// Packets per second of `packets` over `elapsed`, in tenths:
/// `12.5 packets/s`. Never written in a byte unit.
pub fn packets_rate_text(packets: u64, elapsed: Duration) -> String {
    per_second_scaled(packets, 10, elapsed).map_or_else(
        || TOO_LARGE.to_string(),
        |tenths| format!("{}.{} packets/s", tenths / 10, tenths % 10),
    )
}

/// Why an interface has no rate, as its rate-baseline cell says it.
pub fn baseline_text(why: NetWarmUp) -> &'static str {
    match why {
        NetWarmUp::FirstRead => "New baseline: first read",
        NetWarmUp::NewInterface => "New baseline: interface appeared",
        NetWarmUp::Recreated => "New baseline: interface was recreated",
        NetWarmUp::IdentityUnknown => "New baseline: its index was not read at both reads",
        NetWarmUp::CountersWentBack => "New baseline: a counter went back (reset or wrap)",
        NetWarmUp::NoInterval => "New baseline: no time passed between reads",
    }
}

/// The scope line's fixed text: what the figures are, that they are not per
/// process, and which interfaces the host total adds.
pub const SCOPE_TEXT: &str =
    "Network activity of this host's interfaces (srtop's network namespace), not per \
     process: per-second rates between two reads of /proc/net/dev; a new, recreated or reset \
     interface warms up again, a renamed one keeps its rate. The host total adds once each \
     interface with hardware behind it and nothing beneath it; loopback, stacked (bond, \
     team, bridge, VLAN, macvlan, VXLAN), virtual (veth, tun/tap, WireGuard, tunnel, dummy), \
     switchdev representor and wireless monitor interfaces are listed, not added.";

const TOTAL_PREFIX: &str = "Host network total";
const INTERFACES_PREFIX: &str = "Interfaces";
/// How many added interfaces the total line names before it counts the rest.
const NAMED_INTERFACES: usize = 4;

fn plural<'a>(count: usize, one: &'a str, many: &'a str) -> &'a str {
    if count == 1 {
        one
    } else {
        many
    }
}

/// The lines before any sample.
pub fn unsampled() -> Lines {
    let line =
        |label: &str| Line::new(format!("{label}: {}", summary::NOT_SAMPLED), TextRole::Body);
    Lines {
        scope: Line::new(SCOPE_TEXT.to_string(), TextRole::Caption),
        total: line(TOTAL_PREFIX),
        devices: line(INTERFACES_PREFIX),
    }
}

/// The lines one sample's network figure states, `unlisted` of its
/// interfaces left out of the table.
pub fn describe(network: &NetFigure, unlisted: usize) -> Lines {
    let scope = Line::new(SCOPE_TEXT.to_string(), TextRole::Caption);
    let activity = match network {
        Ok(activity) => activity,
        Err(gap) => {
            let (text, role) = match &gap.fault {
                Some((line, fault)) => (
                    format!(
                        "{} (/proc/net/dev line {line} {})",
                        missing(MissingReason::Unavailable),
                        line_fault_text(fault)
                    ),
                    TextRole::Warning,
                ),
                None => summary::gap(gap.gap, "/proc/net/dev", "interface lines"),
            };
            return Lines {
                scope,
                total: Line::new(format!("{TOTAL_PREFIX}: {text}"), role),
                devices: Line::new(format!("{INTERFACES_PREFIX}: {text}"), role),
            };
        }
    };
    let total = total(activity);
    Lines {
        scope,
        devices: interfaces_line(activity, unlisted, matches!(total, Total::Unavailable(_))),
        total: total_line(&total),
    }
}

fn total_line(total: &Total) -> Line {
    match total {
        Total::Measured { interfaces, sum } => {
            let mut named = interfaces
                .iter()
                .take(NAMED_INTERFACES)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            if interfaces.len() > NAMED_INTERFACES {
                named.push_str(&format!(
                    " and {} more",
                    interfaces.len() - NAMED_INTERFACES
                ));
            }
            let elapsed = sum.elapsed;
            Line::new(
                format!(
                    "{TOTAL_PREFIX} ({} {}: {named}), over {}: received {}, {} · sent {}, {}",
                    interfaces.len(),
                    plural(interfaces.len(), "interface", "interfaces"),
                    interval_text(elapsed),
                    bytes_rate_text(sum.rx_bytes, elapsed),
                    packets_rate_text(sum.rx_packets, elapsed),
                    bytes_rate_text(sum.tx_bytes, elapsed),
                    packets_rate_text(sum.tx_packets, elapsed),
                ),
                TextRole::Body,
            )
        }
        Total::WarmingUp {
            interfaces,
            first,
            why,
        } => Line::new(
            format!(
                "{TOTAL_PREFIX} ({interfaces} {}): {WARMING_UP} ({first}: {}; no total until \
                 every added interface has a rate)",
                plural(*interfaces, "interface", "interfaces"),
                baseline_text(*why)
            ),
            TextRole::Body,
        ),
        Total::NoHardware {
            loopback,
            stacked,
            virtual_,
            carried,
            representors,
            monitors,
        } => {
            let mut kinds = vec![format!("{loopback} loopback")];
            if *stacked > 0 {
                kinds.push(format!("{stacked} stacked"));
            }
            kinds.push(format!("{virtual_} virtual"));
            if *carried > 0 {
                kinds.push(format!("{carried} carried by another interface"));
            }
            if *representors > 0 {
                kinds.push(format!(
                    "{representors} switchdev {}",
                    plural(*representors, "representor", "representors")
                ));
            }
            if *monitors > 0 {
                kinds.push(format!("{monitors} wireless monitor"));
            }
            Line::new(
                format!(
                    "{TOTAL_PREFIX}: none (no interface read has hardware behind it with nothing \
                     beneath it, as in a container whose way out is a veth; read here: {}; each \
                     interface's own rates are in the table)",
                    kinds.join(", ")
                ),
                TextRole::Body,
            )
        }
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

/// What is wrong with a refused `/proc/net/dev` line, after `line N`.
pub fn line_fault_text(fault: &NetLineFault) -> String {
    match fault {
        NetLineFault::Header => {
            "is not a header naming bytes and then packets first under Receive and Transmit"
                .to_string()
        }
        NetLineFault::TooLong => format!(
            "is longer than {} bytes",
            crate::procfs::MAX_NETDEV_LINE_BYTES
        ),
        NetLineFault::NoName => "does not start with an interface name and a colon".to_string(),
        NetLineFault::BadName => format!(
            "names an interface the kernel would not, or that cannot be shown: empty, longer \
             than {} bytes, not UTF-8, or holding a space, slash or control character",
            crate::source::MAX_NET_NAME_BYTES
        ),
        NetLineFault::CounterCount { found, expected } => {
            format!("has {found} counters where the header names {expected}")
        }
        NetLineFault::BadCounter => "has a counter that is not a decimal of 64 bits".to_string(),
        NetLineFault::Duplicate(name) => format!("lists {name} again"),
    }
}

/// `N interface(s) listed past the bound … not read`, a lower bound where
/// the read was cut. `not_read` is never 0 for a read that is not complete.
fn past_bound(not_read: usize, truncated: bool) -> String {
    format!(
        "{}{not_read} {} listed past the bound of {MAX_NET_INTERFACES} {} not read",
        if truncated { "at least " } else { "" },
        plural(not_read, "interface", "interfaces"),
        plural(not_read, "was", "were"),
    )
}

fn total_gap(gap: &TotalGap) -> String {
    match gap {
        TotalGap::NotEveryInterfaceRead {
            not_read,
            truncated,
        } => format!(
            "{}, and any may have hardware behind it",
            past_bound(*not_read, *truncated)
        ),
        TotalGap::SysfsOthers(others) => format!(
            "the sysfs network directory lists {}{} {} /proc/net/dev does not ({}): it may be \
             another network namespace's, or an interface came between the two reads",
            if others.at_least { "at least " } else { "" },
            others.count,
            plural(others.count, "interface", "interfaces"),
            if others.count == 1 {
                others.first.clone()
            } else {
                format!("{} and others", others.first)
            },
        ),
        TotalGap::SysfsUnlisted(MissingReason::Denied) => {
            "listing the sysfs network directory was refused, so the kinds read are not known \
             to be these interfaces'"
                .to_string()
        }
        TotalGap::SysfsUnlisted(MissingReason::Unavailable) => {
            "the sysfs network directory could not be listed whole, so the kinds read are not \
             known to be these interfaces'"
                .to_string()
        }
        TotalGap::KindUnknown {
            interface,
            gap,
            others,
        } => {
            let mut text = format!(
                "the kind of {interface} is not known ({}), so whether it is added is not known",
                interface_gap_text(gap)
            );
            if *others > 0 {
                text.push_str(&format!(
                    "; nor is that of {others} other {}",
                    plural(*others, "interface", "interfaces")
                ));
            }
            text
        }
        TotalGap::FunctionOfAdded {
            interface,
            of,
            sr_iov,
            others,
        } => {
            let mut text = format!(
                "{interface} is {} of {of}, whose counters may already include its traffic \
                 (that depends on the driver and its switch mode), so neither is summed",
                if *sr_iov {
                    "an SR-IOV virtual function"
                } else {
                    "a sub-function"
                }
            );
            if *others > 0 {
                text.push_str(&format!(
                    "; nor {others} other such {}",
                    plural(*others, "function", "functions")
                ));
            }
            text
        }
        TotalGap::TooLarge => "a sum passes 64 bits".to_string(),
        TotalGap::IntervalsDiffer => {
            "the interfaces were measured over different intervals".to_string()
        }
    }
}

/// Why an interface's kind is not known, naming the sysfs attribute at
/// fault.
pub fn interface_gap_text(gap: &InterfaceGap) -> String {
    match gap {
        InterfaceGap::NotProvided => "this source reads no sysfs network directory".to_string(),
        InterfaceGap::NotListed => "no sysfs entry by its name".to_string(),
        InterfaceGap::Unread {
            attribute: "entry",
            reason: MissingReason::Denied,
        } => "reading its sysfs entry was refused".to_string(),
        InterfaceGap::Unread {
            attribute: "entry",
            reason: MissingReason::Unavailable,
        } => "its sysfs entry could not be read".to_string(),
        InterfaceGap::Unread {
            attribute,
            reason: MissingReason::Denied,
        } => format!("reading its sysfs {attribute} was refused"),
        InterfaceGap::Unread {
            attribute,
            reason: MissingReason::Unavailable,
        } => format!("its sysfs {attribute} could not be read"),
        InterfaceGap::Missing(attribute) => format!("its sysfs entry has no {attribute}"),
        InterfaceGap::Unusable(attribute) => {
            format!("its sysfs {attribute} is not what the kernel writes")
        }
        InterfaceGap::Renamed { sysfs } => {
            format!("its sysfs entry now names {sysfs}: renamed between the two reads")
        }
        InterfaceGap::DuplicateIndex(index) => format!(
            "another interface read states its index {index}: one changed between the two reads"
        ),
    }
}

/// Whether `network` was read and its host total is not stated.
pub fn withheld(network: &NetFigure) -> bool {
    matches!(network, Ok(activity) if matches!(total(activity), Total::Unavailable(_)))
}

/// The Network page's summary line in the dashboard's window
/// ([`crate::devtable::window_summary`]).
pub fn window_summary(activity: &NetActivity) -> String {
    crate::devtable::window_summary(
        ["interface", "interfaces"],
        activity.interfaces.len(),
        (!matches!(total(activity), Total::Unavailable(_))).then(|| {
            activity
                .interfaces
                .iter()
                .filter(|interface| counted(&interface.topology) == Counted::Yes)
                .count()
        }),
        activity
            .interfaces
            .iter()
            .filter_map(|interface| match &interface.rate {
                NetRate::Measured { interval, .. } => Some(interval.elapsed),
                NetRate::WarmingUp(_) => None,
            }),
    )
}

/// The interface count. `unavailable` says the host total is not stated, in
/// which case the hardware interfaces are said to be unsummed, never added.
fn interfaces_line(activity: &NetActivity, unlisted: usize, unavailable: bool) -> Line {
    let read = activity.interfaces.len();
    let (mut added, mut unknown, mut unclear) = (0, 0, 0);
    let (mut loopback, mut stacked, mut virtual_, mut carried) = (0, 0, 0, 0);
    let (mut representors, mut monitors) = (0, 0);
    for interface in &activity.interfaces {
        match &interface.topology {
            Err(_) => unknown += 1,
            Ok(topology) => match topology.kind {
                NetKind::Hardware { .. } | NetKind::Function { of: None, .. } => added += 1,
                NetKind::Function { of: Some(_), .. } => unclear += 1,
                NetKind::Loopback => loopback += 1,
                NetKind::Stacked { .. } => stacked += 1,
                NetKind::Virtual { .. } => virtual_ += 1,
                NetKind::Carried { .. } => carried += 1,
                NetKind::Representor { .. } => representors += 1,
                NetKind::Monitor => monitors += 1,
            },
        }
    }
    let summed = if unavailable {
        format!(
            "{added} with hardware behind {}, not summed while the host total is unavailable",
            plural(added, "it", "them")
        )
    } else {
        format!("{added} added to the host total")
    };
    let mut text = format!(
        "{INTERFACES_PREFIX}: {read} read · {summed} · {} listed and not added ({loopback} \
         loopback, {stacked} stacked, {virtual_} virtual",
        loopback + stacked + virtual_ + carried + representors + monitors
    );
    if carried > 0 {
        text.push_str(&format!(", {carried} carried by another interface"));
    }
    if representors > 0 {
        text.push_str(&format!(
            ", {representors} switchdev {}",
            plural(representors, "representor", "representors")
        ));
    }
    if monitors > 0 {
        text.push_str(&format!(", {monitors} wireless monitor"));
    }
    text.push(')');
    let mut role = TextRole::Body;
    if unknown > 0 {
        text.push_str(&format!(" · {unknown} of unknown kind"));
        role = TextRole::Warning;
    }
    if unclear > 0 {
        text.push_str(&format!(
            " · {unclear} {} of an added interface's device, whose counters may include {}",
            plural(unclear, "function", "functions"),
            plural(unclear, "its traffic", "their traffic")
        ));
        role = TextRole::Warning;
    }
    if unlisted > 0 {
        text.push_str(&format!(
            " · {unlisted} not listed in the table, whose share of a client's snapshot is full \
             (still in the host total where added)"
        ));
    }
    if !activity.complete() {
        text.push_str(&format!(
            " · {}{} more listed and not read (bound {MAX_NET_INTERFACES})",
            if activity.truncated { "at least " } else { "" },
            activity.not_read
        ));
        role = TextRole::Warning;
    }
    match &activity.sysfs {
        SysfsCheck::Others(others) => {
            text.push_str(&format!(
                " · sysfs lists {}{} more not in /proc/net/dev",
                if others.at_least { "at least " } else { "" },
                others.count
            ));
            role = TextRole::Warning;
        }
        SysfsCheck::Unlisted(_) => {
            text.push_str(" · the sysfs network directory could not be listed whole");
            role = TextRole::Warning;
        }
        SysfsCheck::NotProvided | SysfsCheck::Matches | SysfsCheck::Unchecked => {}
    }
    Line::new(text, role)
}

/// The table's cells for one interface, in
/// [`crate::network::INTERFACE_COLUMNS`] order: each a string, each a word
/// where there is no value. Bytes and packets have their own cells and
/// their own units.
pub fn cells(interface: &NetInterface) -> Vec<Value> {
    let counters = &interface.counters;
    let (measured, renamed_from) = match &interface.rate {
        NetRate::Measured {
            interval,
            renamed_from,
        } => (Some(interval), renamed_from.as_deref()),
        NetRate::WarmingUp(_) => (None, None),
    };
    let rated = |text: &dyn Fn(&NetInterval) -> String| {
        measured.map_or_else(|| WARMING_UP.to_string(), text)
    };
    let baseline = match (&interface.rate, renamed_from) {
        (NetRate::Measured { interval, .. }, Some(old)) => format!(
            "Measured over {} (renamed from {old})",
            interval_text(interval.elapsed)
        ),
        (NetRate::Measured { interval, .. }, None) => {
            format!("Measured over {}", interval_text(interval.elapsed))
        }
        (NetRate::WarmingUp(why), _) => baseline_text(*why).to_string(),
    };
    [
        counters.name.clone(),
        kind_text(&interface.topology),
        counted_text(&counted(&interface.topology)),
        rated(&|interval| bytes_rate_text(interval.rx_bytes, interval.elapsed)),
        rated(&|interval| bytes_rate_text(interval.tx_bytes, interval.elapsed)),
        rated(&|interval| packets_rate_text(interval.rx_packets, interval.elapsed)),
        rated(&|interval| packets_rate_text(interval.tx_packets, interval.elapsed)),
        format_iec_bytes(counters.rx_bytes),
        format_iec_bytes(counters.tx_bytes),
        baseline,
        identity_text(&interface.topology),
    ]
    .into_iter()
    .map(Value::String)
    .collect()
}

/// What an interface is, what is beneath it and what it is enslaved to.
pub fn kind_text(topology: &Result<NetTopology, InterfaceGap>) -> String {
    let topology = match topology {
        Ok(topology) => topology,
        Err(gap) => {
            let state = match gap {
                InterfaceGap::Unread {
                    reason: MissingReason::Denied,
                    ..
                } => missing(MissingReason::Denied),
                _ => missing(MissingReason::Unavailable),
            };
            return format!("{state}: {}", interface_gap_text(gap));
        }
    };
    let named = |word: &str, detail: &Option<String>| match detail {
        Some(detail) => format!("{word} ({detail})"),
        None => word.to_string(),
    };
    let mut text = match &topology.kind {
        NetKind::Hardware { bus } => {
            named("hardware", &bus.as_ref().map(|bus| format!("{bus} bus")))
        }
        NetKind::Carried { bus, by } => format!(
            "{} carried by index {by}",
            named("hardware", &bus.as_ref().map(|bus| format!("{bus} bus")))
        ),
        NetKind::Loopback => "loopback".to_string(),
        NetKind::Stacked { devtype } => named("stacked", devtype),
        NetKind::Virtual { devtype } => named("virtual", devtype),
        NetKind::Representor { port } => format!("switchdev representor of port {port}"),
        NetKind::Monitor => "wireless monitor".to_string(),
        NetKind::Function {
            bus, sr_iov, of, ..
        } => {
            let mut text = format!(
                "{}, {}",
                named("hardware", &bus.as_ref().map(|bus| format!("{bus} bus"))),
                if *sr_iov {
                    "SR-IOV virtual function"
                } else {
                    "sub-function"
                }
            );
            if let Some(of) = of {
                text.push_str(&format!(" of {of}"));
            }
            text
        }
    };
    if !topology.lower.is_empty() {
        text.push_str(" on ");
        text.push_str(&topology.lower.join(", "));
        if topology.lower_omitted > 0 {
            text.push_str(&format!(" and {} more", topology.lower_omitted));
        }
    }
    if let Some(master) = &topology.master {
        text.push_str(&format!(", under {master}"));
    }
    text
}

/// Whether an interface is in the host total, as its cell says it.
pub fn counted_text(counted: &Counted) -> String {
    match counted {
        Counted::Yes => "Added".to_string(),
        Counted::NotAdded(why) => format!("Not added ({why})"),
        Counted::Unknown(_) => "Unknown".to_string(),
        Counted::Unclear(of) => format!("Not summed ({of} may count it)"),
    }
}

/// The interface's index and, where another, the index it sends through.
pub fn identity_text(topology: &Result<NetTopology, InterfaceGap>) -> String {
    match topology {
        Ok(topology) if topology.iflink != topology.ifindex => {
            format!("index {} · link {}", topology.ifindex, topology.iflink)
        }
        Ok(topology) => format!("index {}", topology.ifindex),
        Err(_) => "index not read".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::FigureGap;
    use crate::source::NetDevGap;

    const SECOND: Duration = Duration::from_secs(1);

    fn counters(name: &str, step: u64) -> NetCounters {
        NetCounters {
            name: name.to_string(),
            rx_bytes: 1500 * step,
            rx_packets: step,
            tx_bytes: 600 * step,
            tx_packets: 3 * step,
        }
    }

    fn topology(kind: NetKind, ifindex: u32) -> Result<NetTopology, InterfaceGap> {
        Ok(NetTopology {
            kind,
            ifindex,
            iflink: ifindex,
            instance: Some(u64::from(ifindex) * 100),
            lower: Vec::new(),
            lower_omitted: 0,
            master: None,
        })
    }

    fn hardware() -> NetKind {
        NetKind::Hardware {
            bus: Some("pci".to_string()),
        }
    }

    fn measured(step: u64) -> NetRate {
        NetRate::Measured {
            interval: NetInterval {
                elapsed: SECOND,
                rx_bytes: 1500 * step,
                rx_packets: step,
                tx_bytes: 600 * step,
                tx_packets: 3 * step,
            },
            renamed_from: None,
        }
    }

    fn interface(name: &str, kind: NetKind, ifindex: u32, rate: NetRate) -> NetInterface {
        NetInterface {
            counters: counters(name, 7),
            topology: topology(kind, ifindex),
            rate,
        }
    }

    fn activity(interfaces: Vec<NetInterface>) -> NetActivity {
        NetActivity {
            interfaces,
            not_read: 0,
            truncated: false,
            sysfs: SysfsCheck::Matches,
        }
    }

    /// The window's summary claims a sum only where there is one: beside an
    /// interface whose kind could not be read, nothing is summed.
    #[test]
    fn the_window_summary_counts_nothing_while_the_total_is_withheld() {
        let ens5 = interface("ens5", hardware(), 2, measured(1));
        assert_eq!(
            window_summary(&activity(vec![ens5.clone()])),
            "1 interface · 1 counted in the host total · rates over 1.0 s"
        );
        let mut denied = interface("ens6", hardware(), 3, measured(1));
        denied.topology = Err(InterfaceGap::Unread {
            attribute: "entry",
            reason: MissingReason::Denied,
        });
        let withheld = activity(vec![ens5, denied]);
        assert!(matches!(total(&withheld), Total::Unavailable(_)));
        assert_eq!(
            window_summary(&withheld),
            "2 interfaces · host total unavailable · rates over 1.0 s"
        );
    }

    /// Runs `rates_since` over one read, threading the baselines through.
    fn read(
        baselines: &mut Option<Baselines>,
        now: Duration,
        interfaces: &[(NetCounters, Option<u32>, Option<u64>)],
    ) -> Vec<NetRate> {
        let keyed: Vec<Keyed<'_>> = interfaces
            .iter()
            .map(|(counters, index, instance)| (counters, *index, *instance))
            .collect();
        let (rates, next) = rates_since(baselines.as_ref(), now, &keyed);
        *baselines = Some(next);
        rates
    }

    #[test]
    fn a_rate_is_the_difference_of_two_reads_and_bytes_and_packets_stay_apart() {
        let mut baselines = None;
        assert_eq!(
            read(
                &mut baselines,
                SECOND,
                &[(counters("eth0", 1), Some(2), Some(20))]
            ),
            [NetRate::WarmingUp(NetWarmUp::FirstRead)]
        );
        let rates = read(
            &mut baselines,
            3 * SECOND,
            &[(counters("eth0", 5), Some(2), Some(20))],
        );
        let expected = NetInterval {
            elapsed: 2 * SECOND,
            rx_bytes: 6000,
            rx_packets: 4,
            tx_bytes: 2400,
            tx_packets: 12,
        };
        assert_eq!(
            rates,
            [NetRate::Measured {
                interval: expected,
                renamed_from: None
            }]
        );
        // Each cell its own counter and its own unit: 6000 B over 2 s is
        // 2.9 KiB/s received, 4 packets over 2 s is 2.0 packets/s, never the
        // other way round.
        let shown = cells(&NetInterface {
            counters: counters("eth0", 5),
            topology: topology(hardware(), 2),
            rate: rates[0].clone(),
        });
        let text = |index: usize| match &shown[index] {
            Value::String(text) => text.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(text(3), "2.9 KiB/s", "received bytes");
        assert_eq!(text(4), "1.1 KiB/s", "sent bytes");
        assert_eq!(text(5), "2.0 packets/s", "received packets");
        assert_eq!(text(6), "6.0 packets/s", "sent packets");
        assert_eq!(text(7), "7.3 KiB", "received total: 7500 bytes");
        assert_eq!(text(8), "2.9 KiB", "sent total: 3000 bytes");
        assert_eq!(text(9), "Measured over 2.0 s");
        assert_eq!(text(10), "index 2");
        for index in [3, 4, 7, 8] {
            assert!(text(index).contains('B') && !text(index).contains("packets"));
        }
        for index in [5, 6] {
            assert!(text(index).ends_with(" packets/s") && !text(index).contains('B'));
        }
    }

    #[test]
    fn a_rename_keeps_the_rate_and_says_so_and_a_swap_of_names_measures_each_interface() {
        let mut baselines = None;
        read(
            &mut baselines,
            SECOND,
            &[
                (counters("eth0", 1), Some(2), Some(20)),
                (counters("eth1", 100), Some(3), Some(30)),
            ],
        );
        // eth0 is renamed wan0: same index, same directory.
        let rates = read(
            &mut baselines,
            2 * SECOND,
            &[
                (counters("wan0", 2), Some(2), Some(20)),
                (counters("eth1", 101), Some(3), Some(30)),
            ],
        );
        assert_eq!(
            rates[0],
            NetRate::Measured {
                interval: NetInterval {
                    elapsed: SECOND,
                    rx_bytes: 1500,
                    rx_packets: 1,
                    tx_bytes: 600,
                    tx_packets: 3
                },
                renamed_from: Some("eth0".to_string())
            }
        );
        assert!(matches!(
            rates[1],
            NetRate::Measured {
                renamed_from: None,
                ..
            }
        ));
        // The two swap names: each keeps its own counters' difference, no
        // delta is fabricated across them.
        let rates = read(
            &mut baselines,
            3 * SECOND,
            &[
                (counters("eth1", 3), Some(2), Some(20)),
                (counters("wan0", 102), Some(3), Some(30)),
            ],
        );
        for (rate, old) in rates.iter().zip(["wan0", "eth1"]) {
            match rate {
                NetRate::Measured {
                    interval,
                    renamed_from,
                } => {
                    assert_eq!(interval.rx_packets, 1);
                    assert_eq!(renamed_from.as_deref(), Some(old));
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn recreation_reset_new_interfaces_and_no_interval_each_start_a_new_baseline() {
        let at = |seconds: u64| Duration::from_secs(seconds);
        let mut baselines = None;
        read(
            &mut baselines,
            at(1),
            &[
                (counters("eth0", 10), Some(2), Some(20)),
                (counters("veth1", 10), Some(9), Some(90)),
            ],
        );
        // Same name, new index: recreated. Same index, new sysfs directory:
        // recreated, even with counters that went up. A new name and index:
        // appeared.
        let rates = read(
            &mut baselines,
            at(2),
            &[
                (counters("eth0", 20), Some(5), Some(50)),
                (counters("veth1", 20), Some(9), Some(91)),
                (counters("wg0", 1), Some(11), Some(110)),
            ],
        );
        assert_eq!(
            rates,
            [
                NetRate::WarmingUp(NetWarmUp::Recreated),
                NetRate::WarmingUp(NetWarmUp::Recreated),
                NetRate::WarmingUp(NetWarmUp::NewInterface),
            ]
        );
        // Each counter going back on its own is a reset, never a negative,
        // zero or wrapped rate; the next read is measured from the reset.
        type Field = fn(&mut NetCounters);
        let fields: [Field; 4] = [
            |c| c.rx_bytes = 0,
            |c| c.rx_packets = 0,
            |c| c.tx_bytes = 0,
            |c| c.tx_packets = 0,
        ];
        let mut now = 3;
        for field in fields {
            let mut reset = counters("eth0", 30);
            field(&mut reset);
            read(
                &mut baselines,
                at(now),
                &[(counters("eth0", 30), Some(5), Some(50))],
            );
            let rates = read(
                &mut baselines,
                at(now + 1),
                &[(reset.clone(), Some(5), Some(50))],
            );
            assert_eq!(rates, [NetRate::WarmingUp(NetWarmUp::CountersWentBack)]);
            let mut next = reset.clone();
            next.rx_bytes += 10;
            let rates = read(&mut baselines, at(now + 2), &[(next, Some(5), Some(50))]);
            match &rates[0] {
                NetRate::Measured { interval, .. } => assert_eq!(interval.rx_bytes, 10),
                other => panic!("{other:?}"),
            }
            now += 3;
        }
        // A counter that went back from near 2^64 is not u64::MAX worth.
        let mut high = counters("eth0", 1);
        high.tx_bytes = u64::MAX - 5;
        read(&mut baselines, at(now), &[(high, Some(5), Some(50))]);
        let rates = read(
            &mut baselines,
            at(now + 1),
            &[(counters("eth0", 1), Some(5), Some(50))],
        );
        assert_eq!(rates, [NetRate::WarmingUp(NetWarmUp::CountersWentBack)]);
        // No time passed, or the clock went back: no interval.
        let rates = read(
            &mut baselines,
            at(now + 1),
            &[(counters("eth0", 2), Some(5), Some(50))],
        );
        assert_eq!(rates, [NetRate::WarmingUp(NetWarmUp::NoInterval)]);
        let rates = read(
            &mut baselines,
            at(now),
            &[(counters("eth0", 3), Some(5), Some(50))],
        );
        assert_eq!(rates, [NetRate::WarmingUp(NetWarmUp::NoInterval)]);
        // An index read at one read and not the other: identity unknown, in
        // either direction; names with no index on both reads are measured.
        let rates = read(
            &mut baselines,
            at(now + 5),
            &[(counters("eth0", 4), None, None)],
        );
        assert_eq!(rates, [NetRate::WarmingUp(NetWarmUp::IdentityUnknown)]);
        let rates = read(
            &mut baselines,
            at(now + 6),
            &[(counters("eth0", 5), None, None)],
        );
        assert!(matches!(rates[0], NetRate::Measured { .. }));
        let rates = read(
            &mut baselines,
            at(now + 7),
            &[(counters("eth0", 6), Some(5), Some(50))],
        );
        assert_eq!(rates, [NetRate::WarmingUp(NetWarmUp::IdentityUnknown)]);
        // A removed interface's baseline is forgotten.
        let (_, next) = rates_since(baselines.as_ref(), at(now + 8), &[]);
        assert!(next.is_empty());
    }

    #[test]
    fn only_hardware_with_nothing_beneath_it_is_added_once() {
        let hardware = |name: &str, index: u32| interface(name, hardware(), index, measured(1));
        let stacked = |name: &str, devtype: &str, index: u32| {
            interface(
                name,
                NetKind::Stacked {
                    devtype: Some(devtype.to_string()),
                },
                index,
                measured(1000),
            )
        };
        let virtual_ = |name: &str, index: u32| {
            interface(
                name,
                NetKind::Virtual { devtype: None },
                index,
                measured(1000),
            )
        };
        // A bond of eth0 and eth1, a bridge of eth2 and a veth, a VLAN on
        // the bond, loopback, a tun, a carried port: only the three NICs.
        let host = activity(vec![
            interface("lo", NetKind::Loopback, 1, measured(1000)),
            hardware("eth0", 2),
            hardware("eth1", 3),
            hardware("eth2", 4),
            stacked("bond0", "bond", 5),
            stacked("br0", "bridge", 6),
            stacked("bond0.100", "vlan", 7),
            virtual_("veth0", 8),
            virtual_("tun0", 9),
            interface(
                "lan1",
                NetKind::Carried { bus: None, by: 2 },
                10,
                measured(1000),
            ),
        ]);
        assert_eq!(
            total(&host),
            Total::Measured {
                interfaces: vec!["eth0".into(), "eth1".into(), "eth2".into()],
                sum: NetInterval {
                    elapsed: SECOND,
                    rx_bytes: 4500,
                    rx_packets: 3,
                    tx_bytes: 1800,
                    tx_packets: 9
                }
            }
        );
        let lines = describe(&Ok(host.clone()), 0);
        assert_eq!(
            lines.total.text,
            "Host network total (3 interfaces: eth0, eth1, eth2), over 1.0 s: received 4.3 KiB/s, \
             3.0 packets/s · sent 1.7 KiB/s, 9.0 packets/s"
        );
        assert_eq!(
            lines.devices.text,
            "Interfaces: 10 read · 3 added to the host total · 7 listed and not added (1 \
             loopback, 3 stacked, 2 virtual, 1 carried by another interface)"
        );
        // A container: loopback and a veth. No total, said in words.
        let container = activity(vec![
            interface("lo", NetKind::Loopback, 1, measured(5)),
            virtual_("eth0", 11),
        ]);
        assert_eq!(
            total(&container),
            Total::NoHardware {
                loopback: 1,
                stacked: 0,
                virtual_: 1,
                carried: 0,
                representors: 0,
                monitors: 0,
            }
        );
        let line = describe(&Ok(container), 0).total;
        assert!(
            line.text.starts_with("Host network total: none ("),
            "{}",
            line.text
        );
        assert!(!line.text.contains(" 0 B") && !line.text.contains("0.0"));
        // A warming hardware interface warms the whole total up.
        let mut warming = host.clone();
        warming.interfaces[2].rate = NetRate::WarmingUp(NetWarmUp::NewInterface);
        assert_eq!(
            total(&warming),
            Total::WarmingUp {
                interfaces: 3,
                first: "eth1".into(),
                why: NetWarmUp::NewInterface
            }
        );
        // Warming stacked or virtual interfaces do not.
        let mut quiet = host.clone();
        quiet.interfaces[0].rate = NetRate::WarmingUp(NetWarmUp::NewInterface);
        quiet.interfaces[5].rate = NetRate::WarmingUp(NetWarmUp::Recreated);
        assert!(matches!(total(&quiet), Total::Measured { .. }));
    }

    #[test]
    fn a_total_that_cannot_be_stated_says_why_and_never_sums_part_of_the_host() {
        let host = activity(vec![
            interface("eth0", hardware(), 2, measured(1)),
            interface("eth1", hardware(), 3, measured(1)),
        ]);
        let unavailable = |activity: &NetActivity| {
            let line = describe(&Ok(activity.clone()), 0).total;
            assert_eq!(line.role, TextRole::Warning, "{}", line.text);
            assert!(
                line.text.starts_with("Host network total: Unavailable ("),
                "{}",
                line.text
            );
            line.text
        };
        let mut past = host.clone();
        past.not_read = 3;
        assert!(
            unavailable(&past).contains("3 interfaces listed past the bound of 1024 were not read")
        );
        past.truncated = true;
        assert!(unavailable(&past).contains("at least 3 interfaces"));
        let mut unknown = host.clone();
        unknown.interfaces[1].topology = Err(InterfaceGap::Unread {
            attribute: "uevent",
            reason: MissingReason::Denied,
        });
        assert!(unavailable(&unknown)
            .contains("the kind of eth1 is not known (reading its sysfs uevent was refused)"));
        let mut others = host.clone();
        others.sysfs = SysfsCheck::Others(SysfsOnly {
            first: "docker0".into(),
            count: 3,
            at_least: false,
        });
        assert!(unavailable(&others)
            .contains("lists 3 interfaces /proc/net/dev does not (docker0 and others)"));
        let mut unlisted = host.clone();
        unlisted.sysfs = SysfsCheck::Unlisted(MissingReason::Denied);
        assert!(unavailable(&unlisted).contains("listing the sysfs network directory was refused"));
        let mut large = host.clone();
        for interface in &mut large.interfaces {
            if let NetRate::Measured { interval, .. } = &mut interface.rate {
                interval.tx_packets = u64::MAX;
            }
        }
        assert!(unavailable(&large).contains("a sum passes 64 bits"));
        let mut differ = host.clone();
        if let NetRate::Measured { interval, .. } = &mut differ.interfaces[1].rate {
            interval.elapsed = 2 * SECOND;
        }
        assert!(unavailable(&differ).contains("different intervals"));
        // A refused file names its line and fault; an unread one its gap.
        let refused = describe(
            &Err(NetDevGap {
                gap: FigureGap::Unusable,
                fault: Some((4, NetLineFault::Duplicate("eth0".into()))),
            }),
            0,
        );
        assert_eq!(
            refused.total.text,
            "Host network total: Unavailable (/proc/net/dev line 4 lists eth0 again)"
        );
        let denied = describe(&Err(FigureGap::Unread(MissingReason::Denied).into()), 0);
        assert_eq!(
            denied.devices.text,
            "Interfaces: Denied (reading /proc/net/dev was refused)"
        );
        for lines in [refused, denied] {
            for line in [lines.total, lines.devices] {
                assert!(
                    !line.text.chars().any(|c| c.is_ascii_digit()) || line.text.contains("line 4")
                );
            }
        }
    }

    #[test]
    fn every_cell_is_a_value_or_a_word_and_a_state_is_never_a_zero() {
        for why in [
            NetWarmUp::FirstRead,
            NetWarmUp::NewInterface,
            NetWarmUp::Recreated,
            NetWarmUp::IdentityUnknown,
            NetWarmUp::CountersWentBack,
            NetWarmUp::NoInterval,
        ] {
            let shown = cells(&interface("eth0", hardware(), 2, NetRate::WarmingUp(why)));
            for cell in &shown[3..=6] {
                assert_eq!(*cell, Value::from(WARMING_UP));
            }
            assert_eq!(shown[9], Value::from(baseline_text(why)));
        }
        let unknown = NetInterface {
            counters: counters("eth9", 1),
            topology: Err(InterfaceGap::Unusable("flags")),
            rate: NetRate::WarmingUp(NetWarmUp::FirstRead),
        };
        let shown = cells(&unknown);
        assert_eq!(
            shown[1],
            Value::from("Unavailable: its sysfs flags is not what the kernel writes")
        );
        assert_eq!(shown[2], Value::from("Unknown"));
        assert_eq!(shown[10], Value::from("index not read"));
        // Extreme counters over the shortest interval are words, not wraps.
        let huge = NetRate::Measured {
            interval: NetInterval {
                elapsed: Duration::from_nanos(1),
                rx_bytes: u64::MAX,
                rx_packets: u64::MAX,
                tx_bytes: 0,
                tx_packets: 0,
            },
            renamed_from: None,
        };
        let shown = cells(&interface("eth0", hardware(), 2, huge));
        assert_eq!(shown[3], Value::from(TOO_LARGE));
        assert_eq!(shown[5], Value::from(TOO_LARGE));
        assert_eq!(shown[4], Value::from("0 B/s"));
        assert_eq!(shown[6], Value::from("0.0 packets/s"));
    }

    #[test]
    fn kinds_name_what_is_beneath_and_above_an_interface() {
        let mut bridge = topology(
            NetKind::Stacked {
                devtype: Some("bridge".into()),
            },
            6,
        )
        .unwrap();
        bridge.lower = vec!["eth2".into(), "veth0".into()];
        bridge.lower_omitted = 2;
        assert_eq!(
            kind_text(&Ok(bridge)),
            "stacked (bridge) on eth2, veth0 and 2 more"
        );
        let mut port = topology(hardware(), 4).unwrap();
        port.master = Some("br0".into());
        assert_eq!(kind_text(&Ok(port)), "hardware (pci bus), under br0");
        let mut veth = topology(NetKind::Virtual { devtype: None }, 8).unwrap();
        veth.iflink = 31;
        assert_eq!(identity_text(&Ok(veth.clone())), "index 8 · link 31");
        assert_eq!(kind_text(&Ok(veth)), "virtual");
        assert_eq!(
            kind_text(&Err(InterfaceGap::Unread {
                attribute: "entry",
                reason: MissingReason::Denied
            })),
            "Denied: reading its sysfs entry was refused"
        );
        assert_eq!(
            counted_text(&counted(&topology(NetKind::Loopback, 1))),
            "Not added (loopback: its traffic never leaves the host)"
        );
    }

    #[test]
    fn the_scope_line_fits_and_says_these_are_not_per_process_figures() {
        assert!(
            SCOPE_TEXT.len() <= summary::MAX_SUMMARY_TEXT_BYTES,
            "{}",
            SCOPE_TEXT.len()
        );
        assert!(SCOPE_TEXT.contains("not per process"));
        let lines = unsampled();
        assert_eq!(lines.total.text, "Host network total: Not sampled");
        assert_eq!(lines.devices.text, "Interfaces: Not sampled");
    }
}
