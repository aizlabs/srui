//! Host memory detail: the accounting rules and their wording (design §§6–8,
//! 12, 22, 29; PX-054).
//!
//! Under the system summary the shell publishes the host's memory by kind, its
//! swap detail and its huge-page pools as five standard `Text` lines. The
//! collector ([`crate::procfs`]) stores every field exactly as the kernel wrote
//! it; this module is the one place that subtracts, adds, divides or compares
//! them, and the one place that words the result.
//!
//! The rules, each of which a test in this module holds:
//!
//! * **One partition.** `MemTotal` is split into kinds that share no byte:
//!   free (`MemFree`), buffers (`Buffers`), file cache (`Cached − Shmem`),
//!   shared (`Shmem`), reclaimable kernel slab (`SReclaimable`), and
//!   everything else, "processes and kernel", which is the remainder
//!   `MemTotal − MemFree − Buffers − Cached − SReclaimable`. The kinds add up
//!   to `MemTotal` exactly, in bytes. `Shmem` is part of `Cached`, so it is
//!   taken out of the cache before it is shown beside it.
//! * **Never clamped.** `meminfo` is not an atomic snapshot. If its parts
//!   exceed `MemTotal`, or `Shmem` exceeds `Cached`, the partition is not
//!   published at all: no part is shortened to make the sum fit.
//! * **Absent is not zero.** A field the kernel did not write is said to be
//!   not reported. Its bytes stay inside the kind that contains them (shared
//!   inside cache, reclaimable slab inside processes and kernel), so the
//!   partition still adds up, and no line shows a figure for it.
//! * **Available is not a kind.** `MemAvailable` is the kernel's estimate of
//!   what new applications can use without swapping. It overlaps free, cache
//!   and slab, so it is never listed among the kinds and never called free;
//!   used is `MemTotal − MemAvailable`, the summary's own definition, so used
//!   and available add up to the total and to nothing else.
//! * **Overlaps are named.** The swap cache is in memory and in used swap at
//!   once; huge-page pool memory is inside the total and inside processes and
//!   kernel whether a page is in use or not. Each line says so, and neither is
//!   added to or taken from another figure.
//! * **No division by zero.** A share exists only of a total above zero. No
//!   swap and no huge pages are states with their own wording; a `MemTotal`
//!   of zero is unavailable.
//! * **No wrapped product.** A pool's bytes are pages times page size, and a
//!   product past `u64` is said to be too large rather than wrapped.
//! * **Unread is unknown.** A page size the collector listed past its bound
//!   and did not read is counted and is never an empty pool: "none allocated"
//!   and the sum then cover only the sizes read, and say so.
//! * **Host, not container.** Every figure is the whole host's, as its kernel
//!   reports it. A cgroup memory limit is a different limit and is neither
//!   applied to these figures nor shown beside them; the first line says so.
//! * **One sample, one freshness line.** The detail is read with the summary
//!   and shares its freshness line, which the first line names. A scan that
//!   fails keeps every figure here and changes that line alone, so a kept
//!   figure is never presented as fresh and is never replaced by a zero.
use crate::metric::{self, format_cpu_tenths, format_iec_bytes, missing_text, share_tenths};
use crate::source::{
    Figure, FigureGap, HugePagePool, HugePages, MemoryDetail, MemoryDetailGap, MissingReason,
    SwapFigures, SystemSample,
};
use crate::summary::{gap, Line, MAX_SUMMARY_TEXT_BYTES, NOT_SAMPLED};
use srui_sdk::TextRole;

/// The label of the line that states the scope and freshness of the detail.
pub const SCOPE_LABEL: &str = "Memory detail";
/// The label of the line that states total, available and used memory.
pub const TOTALS_LABEL: &str = metric::MEMORY_TOTAL.label;
/// The label of the line that states the partition of the total.
pub const KINDS_LABEL: &str = "Memory by kind";
/// The label of the line that states swap.
pub const SWAP_LABEL: &str = "Swap detail";
/// The label of the line that states the huge-page pools.
pub const HUGE_PAGES_LABEL: &str = metric::HUGE_PAGES.label;

/// What every figure here describes, when it was sampled, and what it is not.
///
/// Fixed wording. The detail is sampled with the summary and shares its
/// freshness line, so this line names that one instead of repeating a time: a
/// scan that fails keeps every figure, and the freshness line alone says so,
/// in the warning role, exactly as it does for the meters above it.
const SCOPE: &str = "sampled with the summary above, at the time and from the source its \
                     last line states · figures for the whole host as its kernel reports them \
                     · a container or cgroup memory limit is a separate limit, neither applied \
                     to these figures nor shown here";

/// One kind of memory in the partition of `MemTotal`. Every byte of the total
/// is in exactly one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Everything that is not one of the other kinds: anonymous memory, the
    /// kernel's own allocations, the swap cache and the huge-page pools.
    ProcessesAndKernel,
    /// `Shmem`: shared memory and tmpfs.
    Shared,
    /// `Buffers`.
    Buffers,
    /// `Cached − Shmem`: the page cache of files.
    FileCache,
    /// `Cached` whole, on a kernel that does not report `Shmem`: the file
    /// cache and shared memory together.
    Cache,
    /// `SReclaimable`.
    ReclaimableSlab,
    /// `MemFree`.
    Free,
}

impl Kind {
    /// The kind's name on the line.
    pub fn name(self) -> &'static str {
        match self {
            Self::ProcessesAndKernel => metric::MEMORY_PROCESSES_AND_KERNEL.label,
            Self::Shared => metric::MEMORY_SHARED.label,
            Self::Buffers => metric::MEMORY_BUFFERS.label,
            Self::FileCache => metric::MEMORY_FILE_CACHE.label,
            Self::Cache => "cache with shared memory",
            Self::ReclaimableSlab => metric::MEMORY_RECLAIMABLE_SLAB.label,
            Self::Free => metric::MEMORY_FREE.label,
        }
    }
}

/// One kind and the bytes in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub kind: Kind,
    pub bytes: u64,
}

/// `MemTotal` split into kinds that add up to it exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    pub total: u64,
    /// The kinds in published order. Their bytes sum to `total`.
    pub parts: Vec<Part>,
}

/// Why fields that were read cannot be accounted for together. Never repaired
/// by clamping: the figure is unavailable instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Inconsistency {
    /// `MemTotal` is zero: there is nothing to take a share of.
    NoTotal,
    /// `MemAvailable` is above `MemTotal`.
    AvailableExceedsTotal,
    /// `Shmem` is above the `Cached` it is part of.
    SharedExceedsCache,
    /// `MemFree + Buffers + Cached + SReclaimable` is above `MemTotal`.
    PartsExceedTotal,
    /// `SwapFree` is above `SwapTotal`.
    SwapFreeExceedsTotal,
    /// A pool with a page size of zero, a size listed twice, or more free
    /// pages than pages.
    HugePagePool,
}

impl Inconsistency {
    /// Why, in words that carry no digit.
    pub fn describe(self) -> &'static str {
        match self {
            Self::NoTotal => "meminfo's MemTotal is zero, so no share of it can be stated",
            Self::AvailableExceedsTotal => "meminfo's MemAvailable is larger than its MemTotal",
            Self::SharedExceedsCache => "meminfo's Shmem is larger than the Cached it is part of",
            Self::PartsExceedTotal => {
                "meminfo's MemFree, Buffers, Cached and SReclaimable add up to more than its \
                 MemTotal"
            }
            Self::SwapFreeExceedsTotal => "meminfo's SwapFree is larger than its SwapTotal",
            Self::HugePagePool => {
                "a huge-page pool has no page size, a size listed twice, or more free pages \
                 than pages"
            }
        }
    }
}

/// The partition of `detail`'s total, or why its fields do not add up.
///
/// The remainder is computed last, from the fields as read, so the kinds sum
/// to the total by construction and a field is never counted twice: `Shmem`
/// is subtracted from `Cached` before both are listed. A reclaimable slab the
/// kernel did not report is not subtracted, so it stays in the remainder.
pub fn partition(detail: &MemoryDetail) -> Result<Partition, Inconsistency> {
    if detail.total == 0 {
        return Err(Inconsistency::NoTotal);
    }
    let stated = [detail.free, detail.buffers, detail.cached]
        .into_iter()
        .chain(detail.reclaimable_slab)
        .try_fold(0u64, u64::checked_add)
        .ok_or(Inconsistency::PartsExceedTotal)?;
    let rest = detail
        .total
        .checked_sub(stated)
        .ok_or(Inconsistency::PartsExceedTotal)?;
    let mut parts = vec![Part {
        kind: Kind::ProcessesAndKernel,
        bytes: rest,
    }];
    let cache = match detail.shared {
        Some(shared) => {
            parts.push(Part {
                kind: Kind::Shared,
                bytes: shared,
            });
            Part {
                kind: Kind::FileCache,
                bytes: detail
                    .cached
                    .checked_sub(shared)
                    .ok_or(Inconsistency::SharedExceedsCache)?,
            }
        }
        None => Part {
            kind: Kind::Cache,
            bytes: detail.cached,
        },
    };
    parts.push(Part {
        kind: Kind::Buffers,
        bytes: detail.buffers,
    });
    parts.push(cache);
    if let Some(slab) = detail.reclaimable_slab {
        parts.push(Part {
            kind: Kind::ReclaimableSlab,
            bytes: slab,
        });
    }
    parts.push(Part {
        kind: Kind::Free,
        bytes: detail.free,
    });
    Ok(Partition {
        total: detail.total,
        parts,
    })
}

/// Total, available and used memory. Used and available add up to the total;
/// neither is a kind of the partition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Headline {
    pub total: u64,
    /// `MemAvailable`, where the kernel reports it.
    pub available: Option<u64>,
    /// `MemTotal − MemAvailable`, where there is a `MemAvailable`. Free
    /// memory is never substituted for it.
    pub used: Option<u64>,
}

/// The headline of `detail`, or why it cannot be stated.
pub fn headline(detail: &MemoryDetail) -> Result<Headline, Inconsistency> {
    if detail.total == 0 {
        return Err(Inconsistency::NoTotal);
    }
    let used = match detail.available {
        Some(available) => Some(
            detail
                .total
                .checked_sub(available)
                .ok_or(Inconsistency::AvailableExceedsTotal)?,
        ),
        None => None,
    };
    Ok(Headline {
        total: detail.total,
        available: detail.available,
        used,
    })
}

/// The host's swap space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swap {
    /// `SwapTotal` and `SwapFree` are both zero: a host without swap, which is
    /// a state and not a failure. It has no share, because it has no total.
    NoneConfigured,
    Configured {
        total: u64,
        /// `SwapTotal − SwapFree`, the summary's own definition.
        used: u64,
        free: u64,
    },
}

/// The swap state of `figures`, or why it cannot be stated.
pub fn swap(figures: &SwapFigures) -> Result<Swap, Inconsistency> {
    match (figures.total, figures.free) {
        (0, 0) => Ok(Swap::NoneConfigured),
        (total, free) => total
            .checked_sub(free)
            .map(|used| Swap::Configured { total, used, free })
            .ok_or(Inconsistency::SwapFreeExceedsTotal),
    }
}

/// One huge-page pool with what follows from its counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PoolUse {
    pub pool: HugePagePool,
    /// Pages of the pool that are allocated: `total − free`.
    pub in_use: u64,
    /// The pool's memory, `total × page_bytes`, or `None` where that product
    /// does not fit a `u64`: never a wrapped number.
    pub bytes: Option<u64>,
}

/// Every huge-page pool of one sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HugePageUse {
    /// In ascending page size, each size once.
    pub pools: Vec<PoolUse>,
    /// The memory of all the pools together, or `None` where a pool's or
    /// their sum does not fit a `u64`.
    pub bytes: Option<u64>,
}

/// What `pages` holds, or why its pools cannot be accounted for.
pub fn huge_page_use(pages: &HugePages) -> Result<HugePageUse, Inconsistency> {
    let mut pools = Vec::new();
    let mut previous = None;
    for pool in pages.pools() {
        if pool.page_bytes == 0 || previous.is_some_and(|size| size >= pool.page_bytes) {
            return Err(Inconsistency::HugePagePool);
        }
        previous = Some(pool.page_bytes);
        pools.push(PoolUse {
            pool: *pool,
            in_use: pool
                .total
                .checked_sub(pool.free)
                .ok_or(Inconsistency::HugePagePool)?,
            bytes: pool.total.checked_mul(pool.page_bytes),
        });
    }
    let bytes = pools
        .iter()
        .try_fold(0u64, |sum, pool| sum.checked_add(pool.bytes?));
    Ok(HugePageUse { pools, bytes })
}

/// The five lines of the memory detail, in published order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    /// What the figures describe and which line states their sample time.
    pub scope: Line,
    pub totals: Line,
    pub kinds: Line,
    pub swap: Line,
    pub huge_pages: Line,
}

impl Detail {
    /// The lines in published order.
    pub fn lines(&self) -> [&Line; 5] {
        [
            &self.scope,
            &self.totals,
            &self.kinds,
            &self.swap,
            &self.huge_pages,
        ]
    }
}

/// The detail of a shell that has no sample to show.
pub fn unsampled() -> Detail {
    let line = |label: &str, role| Line::new(format!("{label}: {NOT_SAMPLED}"), role);
    Detail {
        scope: line(SCOPE_LABEL, TextRole::Caption),
        totals: line(TOTALS_LABEL, TextRole::Body),
        kinds: line(KINDS_LABEL, TextRole::Body),
        swap: line(SWAP_LABEL, TextRole::Body),
        huge_pages: line(HUGE_PAGES_LABEL, TextRole::Body),
    }
}

/// The detail of one successful sample.
pub fn describe(system: &SystemSample) -> Detail {
    Detail {
        scope: Line::new(format!("{SCOPE_LABEL}: {SCOPE}"), TextRole::Caption),
        totals: totals(&system.memory_detail),
        kinds: kinds(&system.memory_detail),
        swap: swap_line(&system.swap, &system.memory_detail),
        huge_pages: huge_pages_line(&system.huge_pages),
    }
}

/// A line whose figure the sample could not read, in the summary's own words.
fn unread(label: &str, why: FigureGap, file: &str, needs: &str) -> Line {
    let (text, role) = gap(why, file, needs);
    Line::new(format!("{label}: {text}"), role)
}

/// A line whose fields were read and do not fit together.
fn inconsistent(label: &str, why: Inconsistency) -> Line {
    Line::new(
        format!(
            "{label}: {} ({})",
            missing_text(MissingReason::Unavailable),
            why.describe()
        ),
        TextRole::Warning,
    )
}

/// `part` as a truncated percentage of `total`, where that share exists.
fn percent(part: u64, total: u64) -> Option<String> {
    share_tenths(part, total).map(format_cpu_tenths)
}

/// A line of the memory detail that `meminfo` could not give: the reason
/// names the field at fault (its line missing or malformed), or the detail as
/// a whole where the source named none, and never a required field that
/// parsed.
fn detail_unread(label: &str, why: MemoryDetailGap) -> Line {
    unread(
        label,
        why.gap,
        "meminfo",
        why.field.unwrap_or("memory detail"),
    )
}

fn totals(detail: &Result<MemoryDetail, MemoryDetailGap>) -> Line {
    let detail = match detail {
        Ok(detail) => detail,
        Err(why) => return detail_unread(TOTALS_LABEL, *why),
    };
    let headline = match headline(detail) {
        Ok(headline) => headline,
        Err(why) => return inconsistent(TOTALS_LABEL, why),
    };
    let total = format_iec_bytes(headline.total);
    let stated = match (headline.available, headline.used) {
        (Some(available), Some(used)) => {
            let share = |part| percent(part, headline.total).unwrap_or_default();
            format!(
                "{} available ({} of total; the kernel's estimate of what new applications \
                 can use without swapping, which is not free memory) · {} used ({} of total; \
                 total minus available)",
                format_iec_bytes(available),
                share(available),
                format_iec_bytes(used),
                share(used)
            )
        }
        // Free memory is not available memory, so it never stands in for it.
        _ => "available: not reported by this kernel, and free memory is not a substitute \
              for it · used (total minus available): not stated"
            .to_string(),
    };
    Line::new(
        format!("{TOTALS_LABEL}: {total} total · {stated}"),
        TextRole::Body,
    )
}

fn kinds(detail: &Result<MemoryDetail, MemoryDetailGap>) -> Line {
    let detail = match detail {
        Ok(detail) => detail,
        Err(why) => return detail_unread(KINDS_LABEL, *why),
    };
    let partition = match partition(detail) {
        Ok(partition) => partition,
        Err(why) => return inconsistent(KINDS_LABEL, why),
    };
    let mut clauses: Vec<String> = partition
        .parts
        .iter()
        .map(|part| {
            let share = percent(part.bytes, partition.total).unwrap_or_default();
            let bytes = format_iec_bytes(part.bytes);
            match part.kind {
                // The one kind a reader could take for available memory.
                Kind::Free => format!(
                    "{} {bytes} ({share}; in no use at all, which is not available memory)",
                    part.kind.name()
                ),
                kind => format!("{} {bytes} ({share})", kind.name()),
            }
        })
        .collect();
    if detail.shared.is_none() {
        clauses.push(
            "shared memory: not reported by this kernel, so it stays inside cache".to_string(),
        );
    }
    if detail.reclaimable_slab.is_none() {
        clauses.push(
            "reclaimable kernel slab: not reported by this kernel, so it stays inside \
             processes and kernel"
                .to_string(),
        );
    }
    Line::new(
        format!(
            "{KINDS_LABEL} (each byte of total counted once, so these add up to total; shares \
             are of total): {}",
            clauses.join(" · ")
        ),
        TextRole::Body,
    )
}

fn swap_line(
    figures: &Figure<SwapFigures>,
    detail: &Result<MemoryDetail, MemoryDetailGap>,
) -> Line {
    let figures = match figures {
        Ok(figures) => figures,
        Err(why) => return unread(SWAP_LABEL, *why, "meminfo", "SwapTotal and SwapFree"),
    };
    let (total, used, free) = match swap(figures) {
        Ok(Swap::NoneConfigured) => {
            return Line::new(format!("{SWAP_LABEL}: none configured"), TextRole::Body)
        }
        Ok(Swap::Configured { total, used, free }) => (total, used, free),
        Err(why) => return inconsistent(SWAP_LABEL, why),
    };
    let share = |part| percent(part, total).unwrap_or_default();
    let cache = match detail.as_ref().map(|detail| detail.swap_cached) {
        Ok(Some(cached)) => format!(
            "{} swap cache (memory pages that still hold their swap space: counted in memory \
             and in used swap, so added to neither)",
            format_iec_bytes(cached)
        ),
        Ok(None) => "swap cache: not reported by this kernel".to_string(),
        Err(_) => format!("swap cache: {}", missing_text(MissingReason::Unavailable)),
    };
    Line::new(
        format!(
            "{SWAP_LABEL}: {} total · {} used ({} of total; total minus free) · {} free ({} of \
             total) · {cache}",
            format_iec_bytes(total),
            format_iec_bytes(used),
            share(used),
            format_iec_bytes(free),
            share(free)
        ),
        TextRole::Body,
    )
}

fn huge_pages_line(pages: &Figure<HugePages>) -> Line {
    let pages = match pages {
        Ok(pages) => pages,
        Err(why) => {
            return unread(
                HUGE_PAGES_LABEL,
                *why,
                "the huge-page pool listing",
                "pool counts",
            )
        }
    };
    let held = match huge_page_use(pages) {
        Ok(held) => held,
        Err(why) => return inconsistent(HUGE_PAGES_LABEL, why),
    };
    if held.pools.is_empty() {
        // Not a failure: a kernel built without huge-page support has no pool.
        return Line::new(
            format!("{HUGE_PAGES_LABEL}: Unsupported (this kernel lists no huge-page size)"),
            TextRole::Body,
        );
    }
    let sizes = |pools: &[&PoolUse]| {
        pools
            .iter()
            .map(|held| format_iec_bytes(held.pool.page_bytes))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (filled, empty): (Vec<&PoolUse>, Vec<&PoolUse>) =
        held.pools.iter().partition(|held| held.pool.total > 0);
    // What a reader must not lose comes first: whether anything is allocated
    // and how much, then what this source did not list or read. The clause of
    // each page size follows, so a line that cannot hold every size leaves
    // out per-size detail and says how much, never the sum or a caveat.
    // A size the source listed and did not read is unknown, never empty: with
    // one, "none allocated" and the sum are only of the sizes read.
    let unread = pages.omitted > 0;
    let mut clauses = Vec::new();
    if filled.is_empty() {
        if unread {
            clauses.push(format!(
                "none allocated in the sizes read: {}",
                sizes(&empty)
            ));
        } else {
            clauses.push("none allocated".to_string());
            clauses.push(format!(
                "{}: {}",
                if pages.every_size {
                    "sizes this kernel offers"
                } else {
                    "default size"
                },
                sizes(&empty)
            ));
        }
    } else {
        let scope = if unread {
            "in the sizes read"
        } else {
            "in all"
        };
        clauses.push(match held.bytes {
            Some(bytes) => format!(
                "{} of pool memory {scope}, which is inside total and counted under processes \
                 and kernel whether a page is in use or free",
                format_iec_bytes(bytes)
            ),
            None => format!("pool memory {scope}: more than this counter can state"),
        });
    }
    if !pages.every_size {
        clauses.push("other sizes are not listed by this source".to_string());
    }
    if unread {
        clauses.push(match pages.omitted {
            1 => "1 larger size not read, so its pool is not stated".to_string(),
            count => format!("{count} larger sizes not read, so their pools are not stated"),
        });
    }
    for held in &filled {
        let memory = match held.bytes {
            Some(bytes) => format_iec_bytes(bytes),
            None => "more memory than this counter can state".to_string(),
        };
        clauses.push(format!(
            "{} pages: {} in the pool ({memory}), {} in use, {} free, {} reserved, {} surplus",
            format_iec_bytes(held.pool.page_bytes),
            held.pool.total,
            held.in_use,
            held.pool.free,
            held.pool.reserved,
            held.pool.surplus
        ));
    }
    if !filled.is_empty() && !empty.is_empty() {
        clauses.push(format!("none allocated of size {}", sizes(&empty)));
    }
    Line::new(
        fitted(
            &format!("{HUGE_PAGES_LABEL}: "),
            &clauses,
            MAX_SUMMARY_TEXT_BYTES,
        ),
        TextRole::Body,
    )
}

/// The separator between a line's clauses.
const SEPARATOR: &str = " · ";

/// `lead` followed by `clauses`, in at most `limit` bytes: every clause where
/// they all fit, and otherwise the leading clauses that fit whole and how
/// many were left out. A clause is never cut in the middle of a number.
///
/// `limit` must hold the lead and the note; the summary's line bound holds
/// every lead here many times over.
fn fitted(lead: &str, clauses: &[String], limit: usize) -> String {
    let whole = format!("{lead}{}", clauses.join(SEPARATOR));
    if whole.len() <= limit {
        return whole;
    }
    let left_out = |count: usize| match count {
        1 => "1 more clause not shown".to_string(),
        count => format!("{count} more clauses not shown"),
    };
    let mut text = lead.to_string();
    for (index, clause) in clauses.iter().enumerate() {
        let separator = if index == 0 { "" } else { SEPARATOR };
        // Room is kept for the note that would follow this clause: the one
        // counting every clause after it.
        let note = left_out(clauses.len() - index - 1);
        if text.len() + separator.len() + clause.len() + SEPARATOR.len() + note.len() > limit {
            text.push_str(separator);
            text.push_str(&left_out(clauses.len() - index));
            return text;
        }
        text.push_str(separator);
        text.push_str(clause);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{
        FakeProcessSource, ScriptedFakeSource, SyntheticProcessSource, MAX_HUGE_PAGE_SIZES,
    };

    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;

    fn memory(system: &SystemSample) -> MemoryDetail {
        system.memory_detail.expect("the fixture states its memory")
    }

    /// A sample with `detail` as its memory by kind and nothing else stated.
    fn with_detail(detail: MemoryDetail) -> SystemSample {
        SystemSample {
            memory_detail: Ok(detail),
            ..SystemSample::not_provided()
        }
    }

    fn with_pools(pools: Vec<HugePagePool>, every_size: bool) -> SystemSample {
        SystemSample {
            disks: Err(crate::source::FigureGap::NotProvided.into()),
            huge_pages: Ok(HugePages::new(pools, every_size)),
            ..SystemSample::not_provided()
        }
    }

    fn pool(page_bytes: u64, total: u64, free: u64) -> HugePagePool {
        HugePagePool {
            page_bytes,
            total,
            free,
            reserved: 0,
            surplus: 0,
        }
    }

    /// A line that states no value: no digit and no percent sign.
    fn assert_no_figure(line: &Line) {
        assert!(
            !line.text.chars().any(|c| c.is_ascii_digit()) && !line.text.contains('%'),
            "a state must not read as a figure: {}",
            line.text
        );
    }

    /// A small deterministic generator (SplitMix64), so the layouts below are
    /// the same on every run and every host.
    struct Generator(u64);

    impl Generator {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        /// A value in `0..=bound`.
        fn up_to(&mut self, bound: u64) -> u64 {
            match bound.checked_add(1) {
                Some(span) => self.next() % span,
                None => self.next(),
            }
        }

        /// A layout a kernel could write: parts that fit their total, shared
        /// memory that fits the cache, of every magnitude a `u64` holds.
        fn layout(&mut self) -> MemoryDetail {
            let total = 1 + (self.next() >> self.up_to(63)).min(u64::MAX - 1);
            let mut left = total;
            let mut take = |generator: &mut Self| {
                let part = generator.up_to(left);
                left -= part;
                part
            };
            let free = take(self);
            let buffers = take(self);
            let cached = take(self);
            let slab = take(self);
            let optional = |generator: &mut Self, value| {
                (!generator.next().is_multiple_of(4)).then_some(value)
            };
            let shared = self.up_to(cached);
            let available = self.up_to(total);
            let swap_cached = self.up_to(total);
            MemoryDetail {
                total,
                free,
                available: optional(self, available),
                buffers,
                cached,
                shared: optional(self, shared),
                reclaimable_slab: optional(self, slab),
                swap_cached: optional(self, swap_cached),
            }
        }
    }

    /// Every invariant of the partition, on one layout.
    fn assert_partition_invariants(detail: &MemoryDetail) {
        let partition = partition(detail).unwrap_or_else(|why| panic!("{detail:?}: {why:?}"));
        assert_eq!(partition.total, detail.total);
        // The kinds add up to the total exactly, in u128 so the check itself
        // cannot wrap, and no kind is larger than the total.
        let sum: u128 = partition
            .parts
            .iter()
            .map(|part| u128::from(part.bytes))
            .sum();
        assert_eq!(sum, u128::from(detail.total), "{detail:?}");
        assert!(partition
            .parts
            .iter()
            .all(|part| part.bytes <= detail.total));
        // Each kind is listed once, in the published order.
        let kinds: Vec<Kind> = partition.parts.iter().map(|part| part.kind).collect();
        let mut expected = vec![Kind::ProcessesAndKernel];
        if detail.shared.is_some() {
            expected.push(Kind::Shared);
        }
        expected.push(Kind::Buffers);
        expected.push(if detail.shared.is_some() {
            Kind::FileCache
        } else {
            Kind::Cache
        });
        if detail.reclaimable_slab.is_some() {
            expected.push(Kind::ReclaimableSlab);
        }
        expected.push(Kind::Free);
        assert_eq!(kinds, expected, "{detail:?}");
        let bytes = |kind| {
            partition
                .parts
                .iter()
                .find(|part| part.kind == kind)
                .map(|part| part.bytes)
        };
        // Shared memory is counted once: it leaves the cache it is part of.
        assert_eq!(bytes(Kind::Shared), detail.shared);
        assert_eq!(
            bytes(Kind::FileCache),
            detail.shared.map(|shared| detail.cached - shared)
        );
        assert_eq!(
            bytes(Kind::Cache),
            detail.shared.is_none().then_some(detail.cached)
        );
        assert_eq!(bytes(Kind::ReclaimableSlab), detail.reclaimable_slab);
        assert_eq!(bytes(Kind::Free), Some(detail.free));
        assert_eq!(bytes(Kind::Buffers), Some(detail.buffers));
        // The published shares are truncated, so together they never pass
        // 100.0% and fall short of it by less than a tenth per kind.
        let tenths: u64 = partition
            .parts
            .iter()
            .map(|part| share_tenths(part.bytes, partition.total).expect("a part of its total"))
            .sum();
        let kinds = partition.parts.len() as u64;
        assert!(
            tenths <= 1_000 && tenths > 1_000 - kinds,
            "{tenths} tenths over {kinds} kinds: {detail:?}"
        );
    }

    #[test]
    fn the_kinds_add_up_to_the_total_exactly_for_every_layout() {
        let fake = memory(&FakeProcessSource::system());
        let mut layouts = vec![
            fake,
            memory(&ScriptedFakeSource::system()),
            memory(&SyntheticProcessSource::system()),
            MemoryDetail {
                shared: None,
                ..fake
            },
            MemoryDetail {
                reclaimable_slab: None,
                ..fake
            },
            MemoryDetail {
                available: None,
                shared: None,
                reclaimable_slab: None,
                swap_cached: None,
                ..fake
            },
            // Everything in one kind, and the smallest and largest totals.
            MemoryDetail {
                total: GIB,
                free: GIB,
                available: Some(GIB),
                buffers: 0,
                cached: 0,
                shared: Some(0),
                reclaimable_slab: Some(0),
                swap_cached: Some(0),
            },
            MemoryDetail {
                total: GIB,
                free: 0,
                available: Some(0),
                buffers: 0,
                cached: GIB,
                shared: Some(GIB),
                reclaimable_slab: Some(0),
                swap_cached: None,
            },
            MemoryDetail {
                total: 1,
                free: 0,
                available: None,
                buffers: 0,
                cached: 0,
                shared: None,
                reclaimable_slab: None,
                swap_cached: None,
            },
            MemoryDetail {
                total: u64::MAX,
                free: u64::MAX / 4,
                available: Some(u64::MAX / 2),
                buffers: u64::MAX / 4,
                cached: u64::MAX / 4,
                shared: Some(u64::MAX / 8),
                reclaimable_slab: Some(u64::MAX / 4),
                swap_cached: Some(u64::MAX),
            },
        ];
        let mut generator = Generator(0x5052_5830_3534);
        layouts.extend((0..20_000).map(|_| generator.layout()));
        for detail in &layouts {
            assert_partition_invariants(detail);
        }
        // The generated layouts really do cover the optional fields both ways
        // and totals of every size.
        let generated = &layouts[10..];
        for absent in [
            generated.iter().filter(|d| d.shared.is_none()).count(),
            generated
                .iter()
                .filter(|d| d.reclaimable_slab.is_none())
                .count(),
        ] {
            assert!(absent > 1_000 && absent < 19_000, "{absent}");
        }
        assert!(generated.iter().any(|d| d.total < 1 << 10));
        assert!(generated.iter().any(|d| d.total > 1 << 62));
    }

    #[test]
    fn the_fake_sources_detail_agrees_with_their_summary_figures() {
        for system in [
            FakeProcessSource::system(),
            ScriptedFakeSource::system(),
            SyntheticProcessSource::system(),
        ] {
            let detail = memory(&system);
            let figures = system.memory.unwrap();
            assert_eq!(detail.total, figures.total);
            assert_eq!(detail.available, Some(figures.available));
            let headline = headline(&detail).unwrap();
            // Used is the summary's own definition, and used and available
            // are the whole total.
            assert_eq!(headline.used, Some(figures.total - figures.available));
            assert_eq!(
                headline.used.unwrap() + headline.available.unwrap(),
                headline.total
            );
        }
    }

    #[test]
    fn fields_that_do_not_fit_together_are_refused_and_never_clamped() {
        let fake = memory(&FakeProcessSource::system());
        // A total of zero is nothing to take a share of: no division happens.
        let empty = MemoryDetail {
            total: 0,
            free: 0,
            available: Some(0),
            buffers: 0,
            cached: 0,
            shared: Some(0),
            reclaimable_slab: Some(0),
            swap_cached: Some(0),
        };
        assert_eq!(partition(&empty), Err(Inconsistency::NoTotal));
        assert_eq!(headline(&empty), Err(Inconsistency::NoTotal));
        // Shared memory at its bound, the whole cache, and one byte past it.
        let all_shared = MemoryDetail {
            shared: Some(fake.cached),
            ..fake
        };
        assert_partition_invariants(&all_shared);
        let past = MemoryDetail {
            shared: Some(fake.cached + 1),
            ..fake
        };
        assert_eq!(partition(&past), Err(Inconsistency::SharedExceedsCache));
        // The parts at their bound, the whole total, and one byte past it.
        let stated = fake.free + fake.buffers + fake.cached + fake.reclaimable_slab.unwrap();
        let full = MemoryDetail {
            total: stated,
            ..fake
        };
        assert_partition_invariants(&full);
        assert_eq!(partition(&full).unwrap().parts[0].bytes, 0);
        let over = MemoryDetail {
            total: stated - 1,
            available: Some(0),
            ..fake
        };
        assert_eq!(partition(&over), Err(Inconsistency::PartsExceedTotal));
        // Parts whose sum does not fit a u64 are refused, not wrapped.
        let wrapping = MemoryDetail {
            total: u64::MAX,
            free: u64::MAX,
            buffers: 2,
            ..fake
        };
        assert_eq!(partition(&wrapping), Err(Inconsistency::PartsExceedTotal));
        // Available at its bound, the whole total, and one byte past it.
        let idle = MemoryDetail {
            available: Some(fake.total),
            ..fake
        };
        assert_eq!(headline(&idle).unwrap().used, Some(0));
        let more = MemoryDetail {
            available: Some(fake.total + 1),
            ..fake
        };
        assert_eq!(headline(&more), Err(Inconsistency::AvailableExceedsTotal));

        // Published: each refusal is worded, in the warning role, with no
        // figure in it, and the lines that still add up stay figures.
        for (detail, totals_fail, kinds_fail) in [
            (empty, true, true),
            (past, false, true),
            (over, false, true),
            (wrapping, false, true),
            (more, true, false),
        ] {
            let detail = describe(&with_detail(detail));
            for (line, failed) in [(&detail.totals, totals_fail), (&detail.kinds, kinds_fail)] {
                if failed {
                    assert!(line.text.contains(": Unavailable ("), "{}", line.text);
                    assert_eq!(line.role, TextRole::Warning);
                    assert_no_figure(line);
                } else {
                    assert_eq!(line.role, TextRole::Body, "{}", line.text);
                    assert!(line.text.contains('%'), "{}", line.text);
                }
            }
        }
        assert_eq!(
            describe(&with_detail(past)).kinds.text,
            "Memory by kind: Unavailable (meminfo's Shmem is larger than the Cached it is \
             part of)"
        );
        assert_eq!(
            describe(&with_detail(empty)).totals.text,
            "Host memory: Unavailable (meminfo's MemTotal is zero, so no share of it can be \
             stated)"
        );
    }

    #[test]
    fn available_is_never_called_free_and_the_kinds_are_published_once_each() {
        let detail = describe(&FakeProcessSource::system());
        assert_eq!(
            detail.totals.text,
            "Host memory: 16.0 GiB total · 12.0 GiB available (75.0% of total; the kernel's \
             estimate of what new applications can use without swapping, which is not free \
             memory) · 4.0 GiB used (25.0% of total; total minus available)"
        );
        assert_eq!(
            detail.kinds.text,
            "Memory by kind (each byte of total counted once, so these add up to total; \
             shares are of total): processes and kernel 2.0 GiB (12.5%) · shared 1.0 GiB \
             (6.2%) · buffers 1.0 GiB (6.2%) · file cache 8.0 GiB (50.0%) · reclaimable \
             kernel slab 1.0 GiB (6.2%) · free 3.0 GiB (18.7%; in no use at all, which is \
             not available memory)"
        );
        // Free and available are different figures under different names:
        // the totals line never states the free amount, and the kinds line
        // never states the available one.
        assert!(!detail.totals.text.contains("3.0 GiB"));
        assert!(!detail.kinds.text.contains("12.0 GiB"));
        assert!(detail.totals.text.contains("12.0 GiB available"));
        assert!(detail.kinds.text.contains("free 3.0 GiB"));
        assert!(detail.totals.text.contains("which is not free memory"));
        assert!(detail.kinds.text.contains("which is not available memory"));
        for line in detail.lines() {
            assert_ne!(line.role, TextRole::Warning, "{}", line.text);
        }

        let scripted = describe(&ScriptedFakeSource::system());
        assert_eq!(
            scripted.kinds.text,
            "Memory by kind (each byte of total counted once, so these add up to total; \
             shares are of total): processes and kernel 1.0 GiB (12.5%) · shared 512.0 MiB \
             (6.2%) · buffers 512.0 MiB (6.2%) · file cache 3.5 GiB (43.7%) · reclaimable \
             kernel slab 512.0 MiB (6.2%) · free 2.0 GiB (25.0%; in no use at all, which is \
             not available memory)"
        );
    }

    #[test]
    fn an_absent_field_is_said_to_be_absent_and_is_never_a_zero() {
        let fake = memory(&FakeProcessSource::system());
        // No MemAvailable: no available figure, no used figure, and free
        // memory is not put in its place.
        let detail = describe(&with_detail(MemoryDetail {
            available: None,
            ..fake
        }));
        assert_eq!(
            detail.totals.text,
            "Host memory: 16.0 GiB total · available: not reported by this kernel, and free \
             memory is not a substitute for it · used (total minus available): not stated"
        );
        assert!(!detail.totals.text.contains("3.0 GiB"));
        assert!(!detail.totals.text.contains('%'));
        assert_eq!(detail.totals.role, TextRole::Body);
        // No Shmem: the cache is published whole under another name, and no
        // shared figure appears.
        let detail = describe(&with_detail(MemoryDetail {
            shared: None,
            ..fake
        }));
        assert_eq!(
            detail.kinds.text,
            "Memory by kind (each byte of total counted once, so these add up to total; \
             shares are of total): processes and kernel 2.0 GiB (12.5%) · buffers 1.0 GiB \
             (6.2%) · cache with shared memory 9.0 GiB (56.2%) · reclaimable kernel slab 1.0 \
             GiB (6.2%) · free 3.0 GiB (18.7%; in no use at all, which is not available \
             memory) · shared memory: not reported by this kernel, so it stays inside cache"
        );
        assert!(!detail.kinds.text.contains("0 B"));
        // No SReclaimable: its bytes stay in the remainder, which grows by
        // exactly them.
        let detail = describe(&with_detail(MemoryDetail {
            reclaimable_slab: None,
            ..fake
        }));
        assert!(
            detail
                .kinds
                .text
                .contains("processes and kernel 3.0 GiB (18.7%)"),
            "{}",
            detail.kinds.text
        );
        assert!(detail.kinds.text.ends_with(
            "reclaimable kernel slab: not reported by this kernel, so it stays inside \
             processes and kernel"
        ));
        assert!(!detail.kinds.text.contains("0 B"));
        // No SwapCached, on a host with swap.
        let mut system = ScriptedFakeSource::system();
        system.memory_detail = Ok(MemoryDetail {
            swap_cached: None,
            ..memory(&system)
        });
        let swap = describe(&system).swap.text;
        assert!(
            swap.ends_with(
                "1.7 GiB free (87.5% of total) · swap cache: not reported by this kernel"
            ),
            "{swap}"
        );
    }

    #[test]
    fn swap_is_stated_with_its_overlap_and_no_swap_is_a_state() {
        // A host without swap is a valid state: no figure, no share, no
        // division, and not a warning.
        assert_eq!(
            swap(&SwapFigures { total: 0, free: 0 }),
            Ok(Swap::NoneConfigured)
        );
        let none = describe(&FakeProcessSource::system()).swap;
        assert_eq!(none.text, "Swap detail: none configured");
        assert_eq!(none.role, TextRole::Body);
        assert_no_figure(&none);
        // Configured: used is total minus free, and the swap cache is named
        // as counted in both, so it is added to neither.
        let scripted = describe(&ScriptedFakeSource::system()).swap;
        assert_eq!(
            scripted.text,
            "Swap detail: 2.0 GiB total · 256.0 MiB used (12.5% of total; total minus free) · \
             1.7 GiB free (87.5% of total) · 16.0 MiB swap cache (memory pages that still \
             hold their swap space: counted in memory and in used swap, so added to neither)"
        );
        assert_eq!(
            swap(&SwapFigures {
                total: 2 * GIB,
                free: 1_792 * MIB
            }),
            Ok(Swap::Configured {
                total: 2 * GIB,
                used: 256 * MIB,
                free: 1_792 * MIB
            })
        );
        // Unused swap is a measured zero, which is a value.
        let mut system = ScriptedFakeSource::system();
        system.swap = Ok(SwapFigures {
            total: GIB,
            free: GIB,
        });
        let unused = describe(&system).swap.text;
        assert!(
            unused.starts_with(
                "Swap detail: 1.0 GiB total · 0 B used (0.0% of total; total minus free) · 1.0 \
                 GiB free (100.0% of total)"
            ),
            "{unused}"
        );
        // Free swap above its total, or with no total, is not swap.
        for figures in [
            SwapFigures {
                total: GIB,
                free: GIB + 1,
            },
            SwapFigures { total: 0, free: 1 },
        ] {
            assert_eq!(swap(&figures), Err(Inconsistency::SwapFreeExceedsTotal));
            system.swap = Ok(figures);
            let line = describe(&system).swap;
            assert_eq!(
                line.text,
                "Swap detail: Unavailable (meminfo's SwapFree is larger than its SwapTotal)"
            );
            assert_eq!(line.role, TextRole::Warning);
            assert_no_figure(&line);
        }
        // Swap that could not be read says why; a detail that could not be
        // read beside readable swap leaves only the swap cache unstated.
        system.swap = Err(FigureGap::Unread(MissingReason::Denied));
        assert_eq!(
            describe(&system).swap.text,
            "Swap detail: Denied (reading meminfo was refused)"
        );
        system = ScriptedFakeSource::system();
        system.memory_detail = Err(FigureGap::Unusable.into());
        assert!(describe(&system)
            .swap
            .text
            .ends_with("1.7 GiB free (87.5% of total) · swap cache: Unavailable"));
    }

    #[test]
    fn huge_page_pools_of_several_sizes_are_stated_per_size_and_none_is_a_state() {
        // One supported size with nothing allocated: a state, not a failure.
        let none = describe(&FakeProcessSource::system()).huge_pages;
        assert_eq!(
            none.text,
            "Huge pages: none allocated · sizes this kernel offers: 2.0 MiB"
        );
        assert_eq!(none.role, TextRole::Body);
        // Two populated sizes: each pool on its own, in use being pool minus
        // free, and one sum, said to be inside the total.
        let scripted = describe(&ScriptedFakeSource::system()).huge_pages;
        assert_eq!(
            scripted.text,
            "Huge pages: 256.0 MiB of pool memory in all, which is inside total and counted \
             under processes and kernel whether a page is in use or free · 2.0 MiB pages: 64 \
             in the pool (128.0 MiB), 4 in use, 60 free, 2 reserved, 0 surplus · 32.0 MiB \
             pages: 4 in the pool (128.0 MiB), 3 in use, 1 free, 0 reserved, 1 surplus"
        );
        let held = huge_page_use(&ScriptedFakeSource::system().huge_pages.unwrap()).unwrap();
        assert_eq!(held.bytes, Some(256 * MIB));
        assert_eq!(
            held.pools
                .iter()
                .map(|pool| pool.in_use)
                .collect::<Vec<_>>(),
            [4, 3]
        );
        // Four sizes, as arm64 offers, two of them empty; given out of order.
        let mixed = describe(&with_pools(
            vec![
                pool(GIB, 0, 0),
                pool(2 * MIB, 512, 500),
                pool(64 << 10, 0, 0),
                pool(32 * MIB, 2, 2),
            ],
            true,
        ))
        .huge_pages
        .text;
        assert_eq!(
            mixed,
            "Huge pages: 1.0 GiB of pool memory in all, which is inside total and counted \
             under processes and kernel whether a page is in use or free · 2.0 MiB pages: 512 \
             in the pool (1.0 GiB), 12 in use, 500 free, 0 reserved, 0 surplus · 32.0 MiB \
             pages: 2 in the pool (64.0 MiB), 0 in use, 2 free, 0 reserved, 0 surplus · none \
             allocated of size 64.0 KiB, 1.0 GiB"
        );
        // Every size empty.
        assert_eq!(
            describe(&with_pools(
                vec![pool(GIB, 0, 0), pool(2 * MIB, 0, 0), pool(64 << 10, 0, 0)],
                true
            ))
            .huge_pages
            .text,
            "Huge pages: none allocated · sizes this kernel offers: 64.0 KiB, 2.0 MiB, 1.0 GiB"
        );
        // A source that states the default size alone says that it does.
        assert_eq!(
            describe(&with_pools(vec![pool(2 * MIB, 0, 0)], false))
                .huge_pages
                .text,
            "Huge pages: none allocated · default size: 2.0 MiB · other sizes are not listed \
             by this source"
        );
        assert!(describe(&with_pools(vec![pool(2 * MIB, 8, 8)], false))
            .huge_pages
            .text
            .contains(
                "in use or free · other sizes are not listed by this source · 2.0 MiB pages: 8 \
                 in the pool (16.0 MiB), 0 in use, 8 free"
            ));
        // A kernel with no pool at all.
        let unsupported = describe(&with_pools(Vec::new(), true)).huge_pages;
        assert_eq!(
            unsupported.text,
            "Huge pages: Unsupported (this kernel lists no huge-page size)"
        );
        assert_eq!(unsupported.role, TextRole::Body);
        assert_no_figure(&unsupported);
    }

    #[test]
    fn a_pool_too_large_to_state_is_said_to_be_and_never_wraps() {
        // The largest pool of 1 GiB pages whose bytes fit a u64, and one page
        // more, whose product is exactly 2^64.
        let fits = (1u64 << 34) - 1;
        let held = huge_page_use(&HugePages::new(vec![pool(GIB, fits, 0)], true)).unwrap();
        assert_eq!(held.pools[0].bytes, Some(fits * GIB));
        assert_eq!(held.bytes, Some(fits * GIB));
        let held = huge_page_use(&HugePages::new(vec![pool(GIB, fits + 1, 0)], true)).unwrap();
        assert_eq!(held.pools[0].bytes, None);
        assert_eq!(held.bytes, None);
        let line = describe(&with_pools(vec![pool(GIB, u64::MAX, 1)], true)).huge_pages;
        assert_eq!(
            line.text,
            "Huge pages: pool memory in all: more than this counter can state · 1.0 GiB \
             pages: 18446744073709551615 in the pool (more memory than this counter can \
             state), 18446744073709551614 in use, 1 free, 0 reserved, 0 surplus"
        );
        // Two pools that fit and whose sum does not.
        let half = 1u64 << 63;
        let held = huge_page_use(&HugePages::new(
            vec![pool(1 << 20, half >> 20, 0), pool(1 << 30, half >> 30, 0)],
            true,
        ))
        .unwrap();
        assert_eq!(
            held.pools.iter().map(|pool| pool.bytes).collect::<Vec<_>>(),
            [Some(half), Some(half)]
        );
        assert_eq!(held.bytes, None);
    }

    #[test]
    fn a_pool_that_cannot_be_accounted_for_is_unavailable() {
        for pools in [
            // No page size: nothing to multiply by.
            vec![pool(0, 4, 4)],
            // The same size twice: one of them would be counted twice.
            vec![pool(2 * MIB, 4, 4), pool(2 * MIB, 8, 0)],
            // More free pages than pages.
            vec![pool(2 * MIB, 4, 5)],
        ] {
            let pages = HugePages::new(pools, true);
            assert_eq!(huge_page_use(&pages), Err(Inconsistency::HugePagePool));
            let line = describe(&SystemSample {
                huge_pages: Ok(pages),
                ..SystemSample::not_provided()
            })
            .huge_pages;
            assert_eq!(
                line.text,
                "Huge pages: Unavailable (a huge-page pool has no page size, a size listed \
                 twice, or more free pages than pages)"
            );
            assert_eq!(line.role, TextRole::Warning);
            assert_no_figure(&line);
        }
        // Free pages at their bound, the whole pool, are a pool nothing uses.
        let idle = huge_page_use(&HugePages::new(vec![pool(2 * MIB, 4, 4)], true)).unwrap();
        assert_eq!(idle.pools[0].in_use, 0);
    }

    #[test]
    fn sizes_beyond_the_bound_are_counted_and_never_silently_dropped() {
        let sizes = |count: u64| -> Vec<HugePagePool> {
            (0..count)
                .map(|index| pool((64 << 10) << index, 1, 0))
                .collect()
        };
        // At the bound every size is kept.
        let at = HugePages::new(sizes(MAX_HUGE_PAGE_SIZES as u64), true);
        assert_eq!((at.pools().count(), at.omitted), (MAX_HUGE_PAGE_SIZES, 0));
        assert!(!describe(&SystemSample {
            huge_pages: Ok(at),
            ..SystemSample::not_provided()
        })
        .huge_pages
        .text
        .contains("not read"));
        // Past it the smallest sizes are kept and the rest are counted.
        let mut listed = sizes(MAX_HUGE_PAGE_SIZES as u64 + 3);
        listed.reverse();
        let past = HugePages::new(listed, true);
        assert_eq!(
            (past.pools().count(), past.omitted),
            (MAX_HUGE_PAGE_SIZES, 3)
        );
        assert_eq!(
            past.pools().map(|pool| pool.page_bytes).collect::<Vec<_>>(),
            (0..MAX_HUGE_PAGE_SIZES as u64)
                .map(|index| (64 << 10) << index)
                .collect::<Vec<_>>()
        );
        let line = describe(&SystemSample {
            huge_pages: Ok(past),
            ..SystemSample::not_provided()
        })
        .huge_pages
        .text;
        // The caveat is stated before the per-size clauses, so it is kept
        // even where the line cannot hold every size.
        assert!(
            line.starts_with(
                "Huge pages: 15.9 MiB of pool memory in the sizes read, which is inside total \
                 and counted under processes and kernel whether a page is in use or free · 3 \
                 larger sizes not read, so their pools are not stated · 64.0 KiB pages: 1 in \
                 the pool (64.0 KiB), 1 in use, 0 free"
            ),
            "{line}"
        );
        assert!(line.len() <= MAX_SUMMARY_TEXT_BYTES);
    }

    #[test]
    fn a_line_at_its_bound_is_whole_and_past_it_says_what_was_left_out() {
        let clauses: Vec<String> = (1..=6)
            .map(|index| format!("clause {index} with a count of 18446744073709551615"))
            .collect();
        let whole = format!("Lead: {}", clauses.join(" · "));
        // Exactly at the bound every clause is shown.
        assert_eq!(fitted("Lead: ", &clauses, whole.len()), whole);
        // One byte short, the last clause is left out and counted.
        assert_eq!(
            fitted("Lead: ", &clauses, whole.len() - 1),
            format!(
                "Lead: {} · 1 more clause not shown",
                clauses[..5].join(" · ")
            )
        );
        // Whatever the bound, the result fits it and ends on a whole clause
        // or on the note: a number is never cut.
        let mut cuts = std::collections::BTreeSet::new();
        for limit in 64..whole.len() + 8 {
            let text = fitted("Lead: ", &clauses, limit);
            assert!(text.len() <= limit, "{limit}: {text}");
            let shown = clauses
                .iter()
                .take_while(|clause| text.contains(clause.as_str()))
                .count();
            let expected = match clauses.len() - shown {
                0 => whole.clone(),
                left => format!(
                    "Lead: {}{}{left} more clause{} not shown",
                    clauses[..shown].join(" · "),
                    if shown == 0 { "" } else { " · " },
                    if left == 1 { "" } else { "s" }
                ),
            };
            assert_eq!(text, expected, "{limit}");
            cuts.insert(shown);
        }
        assert_eq!(cuts, (0..=6).collect(), "every cut point is reached");
        // A single clause that does not fit is counted, in the singular.
        assert_eq!(
            fitted("Lead: ", &clauses[..1], 40),
            "Lead: 1 more clause not shown"
        );
        // The widest pools a sample can carry do not fit one line: the line
        // keeps whole clauses, says how many it left out, and stays in bound.
        let widest: Vec<HugePagePool> = (0..MAX_HUGE_PAGE_SIZES as u64)
            .map(|size| HugePagePool {
                page_bytes: (1 << 40) + size,
                total: u64::MAX,
                free: u64::MAX - 1,
                reserved: u64::MAX,
                surplus: u64::MAX,
            })
            .collect();
        let line = describe(&with_pools(widest, false)).huge_pages.text;
        assert!(line.len() <= MAX_SUMMARY_TEXT_BYTES, "{}", line.len());
        assert!(line.len() > MAX_SUMMARY_TEXT_BYTES / 2, "{}", line.len());
        assert!(line.ends_with("more clauses not shown"), "{line}");
        assert!(line.contains("18446744073709551615 in the pool"));
    }

    #[test]
    fn a_figure_the_sample_could_not_state_is_a_word_and_never_a_number() {
        for (gap, word, role) in [
            (
                FigureGap::NotProvided,
                "Unavailable (not provided by this source)",
                TextRole::Body,
            ),
            (
                FigureGap::Unread(MissingReason::Denied),
                "Denied (reading",
                TextRole::Warning,
            ),
            (
                FigureGap::Unread(MissingReason::Unavailable),
                "could not be read)",
                TextRole::Warning,
            ),
            (FigureGap::Unusable, "has no usable", TextRole::Warning),
        ] {
            let detail = describe(&SystemSample::missing(gap));
            for line in [
                &detail.totals,
                &detail.kinds,
                &detail.swap,
                &detail.huge_pages,
            ] {
                assert!(line.text.contains(word), "{gap:?}: {}", line.text);
                assert_eq!(line.role, role, "{}", line.text);
                assert_no_figure(line);
            }
        }
        assert_eq!(
            describe(&SystemSample::missing(FigureGap::Unusable))
                .kinds
                .text,
            "Memory by kind: Unavailable (meminfo has no usable memory detail)"
        );
        assert_eq!(
            describe(&SystemSample::missing(FigureGap::Unread(
                MissingReason::Denied
            )))
            .huge_pages
            .text,
            "Huge pages: Denied (reading the huge-page pool listing was refused)"
        );
        // Nothing sampled at all.
        let unsampled = unsampled();
        for (line, label) in unsampled.lines().into_iter().zip([
            SCOPE_LABEL,
            TOTALS_LABEL,
            KINDS_LABEL,
            SWAP_LABEL,
            HUGE_PAGES_LABEL,
        ]) {
            assert_eq!(line.text, format!("{label}: Not sampled"));
            assert_no_figure(line);
        }
    }

    #[test]
    fn the_scope_line_keeps_host_and_container_limits_apart_and_names_the_freshness_line() {
        let scope = describe(&FakeProcessSource::system()).scope;
        assert_eq!(
            scope.text,
            "Memory detail: sampled with the summary above, at the time and from the source \
             its last line states · figures for the whole host as its kernel reports them · \
             a container or cgroup memory limit is a separate limit, neither applied to \
             these figures nor shown here"
        );
        assert_eq!(scope.role, TextRole::Caption);
        assert_no_figure(&scope);
        // Fixed wording: the same whatever was sampled, so a failed scan,
        // which keeps the last sample, changes nothing here.
        for system in [
            ScriptedFakeSource::system(),
            SystemSample::missing(FigureGap::Unusable),
        ] {
            assert_eq!(describe(&system).scope, scope);
        }
    }

    fn with_pages(pages: HugePages) -> SystemSample {
        SystemSample {
            huge_pages: Ok(pages),
            ..SystemSample::not_provided()
        }
    }

    /// Verification round 1, F1: a size the source listed and did not read is
    /// unknown. "None allocated" is said only when every size was read and is
    /// empty, and a sum covers only the sizes read and says so.
    #[test]
    fn a_size_not_read_is_never_stated_as_empty_or_summed() {
        // The verifier's layout P5: eight empty sizes read, one larger not.
        let read: Vec<HugePagePool> = (0..MAX_HUGE_PAGE_SIZES as u32)
            .map(|index| pool((64 << 10) << index, 0, 0))
            .collect();
        let line = describe(&with_pages(
            HugePages::new(read.clone(), true).with_unread_sizes(1),
        ))
        .huge_pages
        .text;
        assert_eq!(
            line,
            "Huge pages: none allocated in the sizes read: 64.0 KiB, 128.0 KiB, 256.0 KiB, \
             512.0 KiB, 1.0 MiB, 2.0 MiB, 4.0 MiB, 8.0 MiB · 1 larger size not read, so its \
             pool is not stated"
        );
        assert!(!line.contains("sizes this kernel offers"), "{line}");
        // Every size read and empty: then, and only then, none allocated.
        assert_eq!(
            describe(&with_pools(read, true)).huge_pages.text,
            "Huge pages: none allocated · sizes this kernel offers: 64.0 KiB, 128.0 KiB, \
             256.0 KiB, 512.0 KiB, 1.0 MiB, 2.0 MiB, 4.0 MiB, 8.0 MiB"
        );
        // Populated sizes read and two not: the sum is of the sizes read.
        let filled: Vec<HugePagePool> = (0..MAX_HUGE_PAGE_SIZES as u32)
            .map(|index| pool((64 << 10) << index, 1, 0))
            .collect();
        let line = describe(&with_pages(
            HugePages::new(filled.clone(), true).with_unread_sizes(2),
        ))
        .huge_pages
        .text;
        assert!(
            line.starts_with(
                "Huge pages: 15.9 MiB of pool memory in the sizes read, which is inside total \
                 and counted under processes and kernel whether a page is in use or free · 2 \
                 larger sizes not read, so their pools are not stated · 64.0 KiB pages: "
            ),
            "{line}"
        );
        assert!(!line.contains("in all"), "{line}");
        // A sum too large to state is qualified the same way.
        let line = describe(&with_pages(
            HugePages::new(vec![pool(GIB, u64::MAX, 0)], true).with_unread_sizes(1),
        ))
        .huge_pages
        .text;
        assert!(
            line.starts_with(
                "Huge pages: pool memory in the sizes read: more than this counter can state \
                 · 1 larger size not read, so its pool is not stated · "
            ),
            "{line}"
        );
        // With every size read the sum is the whole, as before.
        assert!(describe(&with_pools(filled, true))
            .huge_pages
            .text
            .starts_with("Huge pages: 15.9 MiB of pool memory in all, "));
    }

    /// Verification round 1, F2: a malformed `meminfo` line is named, and a
    /// required field that parsed is never blamed for it.
    #[test]
    fn a_malformed_field_is_named_and_a_required_field_that_parsed_is_not_blamed() {
        let detail = describe(&SystemSample {
            memory_detail: Err(MemoryDetailGap::unusable("Shmem")),
            ..ScriptedFakeSource::system()
        });
        assert_eq!(
            detail.totals.text,
            "Host memory: Unavailable (meminfo has no usable Shmem)"
        );
        assert_eq!(
            detail.kinds.text,
            "Memory by kind: Unavailable (meminfo has no usable Shmem)"
        );
        for line in [&detail.totals, &detail.kinds] {
            assert_eq!(line.role, TextRole::Warning);
            for required in ["MemTotal", "MemFree", "Buffers", "Cached"] {
                assert!(!line.text.contains(required), "{}", line.text);
            }
        }
        // A required field at fault is named alone.
        let detail = describe(&SystemSample {
            memory_detail: Err(MemoryDetailGap::unusable("Buffers")),
            ..ScriptedFakeSource::system()
        });
        assert_eq!(
            detail.kinds.text,
            "Memory by kind: Unavailable (meminfo has no usable Buffers)"
        );
    }
}
