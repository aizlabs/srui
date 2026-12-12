//! PX-054 acceptance: the host memory detail — memory by kind, swap detail and
//! huge-page pools — read from `meminfo` and the sysfs pool directory, accounted
//! for by `hostmem`, and published as standard `Text` lines that a refresh
//! changes only where a client would see them change (§§6–8, 12, 22, 29).
//!
//! Two of the hosts below are recorded and the rest are constructed, and each
//! says which it is. `fixtures/hostmemory/linuxkit-6.10.14-aarch64.meminfo` is
//! the `/proc/meminfo` of the Linux 6.10.14-linuxkit aarch64 kernel this
//! ticket's Linux evidence ran on, with the four pool directories that kernel
//! lists; `fixtures/hostmemory/kernel-doc-proc-rst.meminfo` is the example the
//! kernel's own documentation prints (K1, Documentation/filesystems/proc.rst).
use srui_process_explorer::hostmem::{self, Inconsistency, Kind};
use srui_process_explorer::meters::{Meter, MeterAction};
use srui_process_explorer::procfs::{ProcFsSource, WallClock, MAX_HUGE_PAGE_ENTRIES};
use srui_process_explorer::source::*;
use srui_process_explorer::summary::{
    self, FRESHNESS_TEXT, MEMORY_DETAIL, MEMORY_DETAIL_HUGE_PAGES, MEMORY_DETAIL_KINDS,
    MEMORY_DETAIL_LINES, MEMORY_DETAIL_SCOPE, MEMORY_DETAIL_SWAP, MEMORY_DETAIL_TOTALS,
    MEMORY_TEXT, SUMMARY,
};
use srui_process_explorer::{start_from_source, COLUMN, METER_CONTROLS_ROW};
use srui_sdk::{
    NodeId, Operation, PropertyRef, TextRole, TypeRef, Value, RESOURCE, ROLE, TEXT, VISIBILITY,
};
use srui_sessiond::Session;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LINUXKIT: &str = include_str!("fixtures/hostmemory/linuxkit-6.10.14-aarch64.meminfo");
const KERNEL_DOC: &str = include_str!("fixtures/hostmemory/kernel-doc-proc-rst.meminfo");

/// Constructed: the fields a kernel older than `MemAvailable`, `Shmem` and
/// `SReclaimable` writes, built without huge-page support.
const OLD_KERNEL: &str = "MemTotal:        2059552 kB\nMemFree:          120000 kB\n\
    Buffers:          200000 kB\nCached:           900000 kB\nSwapCached:         1024 kB\n\
    SwapTotal:       1000000 kB\nSwapFree:         750000 kB\n";

/// Constructed: a 64 GiB x86-64 host with swap in use and pages in both of
/// its huge-page pools.
const POOLED: &str = "MemTotal:       67108864 kB\nMemFree:        30000000 kB\n\
    MemAvailable:   48000000 kB\nBuffers:         1000000 kB\nCached:         20000000 kB\n\
    SwapCached:       204800 kB\nSwapTotal:       8388604 kB\nSwapFree:        6291456 kB\n\
    Shmem:            500000 kB\nSReclaimable:    1500000 kB\nHugePages_Total:     512\n\
    HugePages_Free:      500\nHugePages_Rsvd:        4\nHugePages_Surp:        0\n\
    Hugepagesize:       2048 kB\nHugetlb:         3145728 kB\n";

/// Constructed: the largest `MemTotal` whose bytes fit a `u64`, with parts of
/// the same magnitude.
const LARGE: &str = "MemTotal:       18014398509481983 kB\n\
    MemFree:        4503599627370496 kB\nMemAvailable:   13510798882111488 kB\n\
    Buffers:               1 kB\nCached:         9007199254740992 kB\n\
    SwapCached:     18014398509481983 kB\nSwapTotal:      18014398509481983 kB\n\
    SwapFree:              1 kB\nShmem:          4503599627370496 kB\n\
    SReclaimable:   1125899906842624 kB\n";

/// One pool directory's four counters, verbatim.
type Pool<'a> = (&'a str, [&'a str; 4]);

const POOL_FILES: [&str; 4] = [
    "nr_hugepages",
    "free_hugepages",
    "resv_hugepages",
    "surplus_hugepages",
];

/// A scratch tree holding a `/proc`-shaped root and, beside it, a directory
/// shaped like the kernel's `/sys/kernel/mm/hugepages`.
struct Host(PathBuf);

impl Host {
    fn new(meminfo: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = PathBuf::from(format!(
            "/tmp/srtop-hostmem-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let host = Self(path);
        let proc = host.proc();
        fs::create_dir_all(proc.join("sys/kernel/random")).unwrap();
        fs::write(proc.join("sys/kernel/hostname"), "fixture-host\n").unwrap();
        fs::write(proc.join("sys/kernel/random/boot_id"), "boot-a\n").unwrap();
        fs::create_dir_all(proc.join("self/ns")).unwrap();
        std::os::unix::fs::symlink("pid:[4026531836]", proc.join("self/ns/pid")).unwrap();
        fs::write(proc.join("uptime"), "273906.42 1000.00\n").unwrap();
        fs::write(proc.join("loadavg"), "0.52 0.58 0.59 1/120 4242\n").unwrap();
        host.meminfo(meminfo);
        host
    }

    fn proc(&self) -> PathBuf {
        self.0.join("proc")
    }

    fn pools_root(&self) -> PathBuf {
        self.0.join("hugepages")
    }

    fn meminfo(&self, meminfo: &str) -> &Self {
        fs::write(self.proc().join("meminfo"), meminfo).unwrap();
        self
    }

    /// One pool directory with its four counters, each written verbatim.
    fn pool(&self, (name, counters): Pool<'_>) -> &Self {
        let directory = self.pools_root().join(name);
        fs::create_dir_all(&directory).unwrap();
        for (file, contents) in POOL_FILES.into_iter().zip(counters) {
            fs::write(directory.join(file), contents).unwrap();
        }
        self
    }

    fn pools(&self, pools: &[Pool<'_>]) -> &Self {
        fs::create_dir_all(self.pools_root()).unwrap();
        for pool in pools {
            self.pool(*pool);
        }
        self
    }

    /// A source over the root alone: `meminfo` states the default-size pool.
    fn rooted(&self) -> ProcFsSource {
        ProcFsSource::with_root(self.proc()).with_wall_clock(Arc::new(FixedWallClock))
    }

    /// A source that also reads the pool directory, as the live source does.
    fn source(&self) -> ProcFsSource {
        self.rooted().with_huge_pages_root(self.pools_root())
    }

    fn system(&self) -> SystemSample {
        self.source().snapshot().system
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // A test may have left a directory unsearchable; it is still this
        // test's to remove.
        fn restore(path: &Path) {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten() {
                    if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                        restore(&entry.path());
                    }
                }
            }
        }
        restore(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 2027-01-15 08:00:00 UTC on every sample, so the freshness line is a fact
/// of the fixture and an unchanged host publishes nothing.
#[derive(Debug)]
struct FixedWallClock;

impl WallClock for FixedWallClock {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }
}

fn property(session: &Session, node: NodeId, property: PropertyRef) -> Option<Value> {
    session.with_store(|store| {
        store
            .get_node(node)
            .unwrap()
            .get_property(property)
            .cloned()
    })
}

fn text(session: &Session, node: NodeId) -> String {
    match property(session, node, TEXT) {
        Some(Value::String(text)) => text,
        other => panic!("{node:?} carries no text: {other:?}"),
    }
}

fn role(session: &Session, node: NodeId) -> TextRole {
    match property(session, node, ROLE) {
        Some(Value::EnumToken(token)) => TextRole::try_from(token).expect("a text role"),
        other => panic!("{node:?} carries no role: {other:?}"),
    }
}

/// The five published lines, in order.
fn detail(session: &Session) -> [String; 5] {
    MEMORY_DETAIL_LINES.map(|line| text(session, line))
}

fn operations_since(session: &Session, revision: u64) -> Vec<Operation> {
    session
        .collect_replayed_transactions(revision)
        .expect("the journal holds this run")
        .into_iter()
        .flat_map(|transaction| transaction.operations)
        .map(|op| Operation::try_from(op).expect("a committed operation decodes"))
        .collect()
}

/// The operations among `operations` that touch a memory detail node, each
/// as the node and property it sets. Any other kind of operation on one of
/// those nodes — a create, a delete, a move, a clear — fails the test: after
/// the shell is created the detail changes by scalar `SET_PROPERTY` alone.
fn detail_sets(operations: &[Operation]) -> Vec<(NodeId, PropertyRef)> {
    let ours =
        |id: &NodeId| (MEMORY_DETAIL.get()..=MEMORY_DETAIL_HUGE_PAGES.get()).contains(&id.get());
    operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::SetProperty { id, property, .. } if ours(id) => Some((*id, *property)),
            Operation::ClearProperty { id, .. }
            | Operation::DeleteNode { id, .. }
            | Operation::MoveNode { id, .. }
            | Operation::CreateNode { id, .. }
                if ours(id) =>
            {
                panic!("the memory detail is only ever set: {operation:?}")
            }
            _ => None,
        })
        .collect()
}

/// A line that states no value: no digit and no percent sign.
fn assert_no_figure(line: &str) {
    assert!(
        !line.chars().any(|c| c.is_ascii_digit()) && !line.contains('%'),
        "a state must not read as a figure: {line}"
    );
}

/// The documented invariants, on what one host's files state: the kinds add
/// up to the total exactly and each is listed once; used and available add up
/// to the total; the detail and the summary's own figures were read from the
/// same file and agree; and every pool's use follows from its counts.
fn assert_invariants(name: &str, system: &SystemSample) {
    let detail = system
        .memory_detail
        .unwrap_or_else(|gap| panic!("{name}: the memory detail is readable: {gap:?}"));
    let partition = hostmem::partition(&detail).unwrap_or_else(|why| panic!("{name}: {why:?}"));
    let sum: u128 = partition
        .parts
        .iter()
        .map(|part| u128::from(part.bytes))
        .sum();
    assert_eq!(sum, u128::from(detail.total), "{name}");
    let mut kinds: Vec<Kind> = partition.parts.iter().map(|part| part.kind).collect();
    let listed = kinds.len();
    kinds.dedup();
    assert_eq!(kinds.len(), listed, "{name}: a kind is listed twice");
    assert_eq!(kinds.first(), Some(&Kind::ProcessesAndKernel), "{name}");
    assert_eq!(kinds.last(), Some(&Kind::Free), "{name}");
    let headline = hostmem::headline(&detail).unwrap();
    match (headline.available, headline.used) {
        (Some(available), Some(used)) => {
            assert_eq!(
                u128::from(available) + u128::from(used),
                u128::from(detail.total)
            );
            // The summary's memory meter is the same two fields.
            assert_eq!(
                system.memory,
                Ok(MemoryFigures {
                    total: detail.total,
                    available
                }),
                "{name}"
            );
        }
        (None, None) => assert_eq!(system.memory, Err(FigureGap::Unusable), "{name}"),
        other => panic!("{name}: used exists exactly where available does: {other:?}"),
    }
    let swap = hostmem::swap(&system.swap.unwrap()).unwrap();
    if let hostmem::Swap::Configured { total, used, free } = swap {
        assert!(total > 0, "{name}");
        assert_eq!(
            u128::from(used) + u128::from(free),
            u128::from(total),
            "{name}"
        );
    }
    let pages = system.huge_pages.unwrap();
    let held = hostmem::huge_page_use(&pages).unwrap_or_else(|why| panic!("{name}: {why:?}"));
    for pool in &held.pools {
        assert_eq!(pool.in_use + pool.pool.free, pool.pool.total, "{name}");
        assert_eq!(
            pool.bytes.map(u128::from),
            Some(u128::from(pool.pool.total) * u128::from(pool.pool.page_bytes))
                .filter(|bytes| *bytes <= u128::from(u64::MAX)),
            "{name}"
        );
    }
    // Every published line is within the summary's bound, uncut.
    for line in hostmem::describe(system).lines() {
        assert!(
            line.text.len() <= summary::MAX_SUMMARY_TEXT_BYTES,
            "{name}: {}",
            line.text
        );
        assert!(!line.text.contains('…'), "{name}: {}", line.text);
    }
}

/// The acceptance criterion: recorded hosts with distinct memory layouts — a
/// host with swap and four empty pool sizes, and a host with no swap and one
/// default pool size — satisfy the documented invariants, and so do the
/// constructed layouts that cover what no recorded host here has.
#[test]
fn recorded_hosts_with_distinct_memory_layouts_satisfy_the_documented_invariants() {
    // Recorded: Linux 6.10.14-linuxkit aarch64, with the four pool sizes its
    // sysfs lists, none of them holding a page.
    let linuxkit = Host::new(LINUXKIT);
    linuxkit.pools(&[
        ("hugepages-1048576kB", ["0\n"; 4]),
        ("hugepages-2048kB", ["0\n"; 4]),
        ("hugepages-32768kB", ["0\n"; 4]),
        ("hugepages-64kB", ["0\n"; 4]),
    ]);
    let system = linuxkit.system();
    assert_invariants("linuxkit", &system);
    assert_eq!(
        system.memory_detail,
        Ok(MemoryDetail {
            total: 16_356_180 * 1024,
            free: 674_200 * 1024,
            available: Some(14_245_064 * 1024),
            buffers: 3_116_092 * 1024,
            cached: 8_842_108 * 1024,
            shared: Some(122_384 * 1024),
            reclaimable_slab: Some(1_991_100 * 1024),
            swap_cached: Some(0),
        })
    );
    let session = Session::mint();
    start_from_source(&session, &mut linuxkit.source()).unwrap();
    assert_eq!(
        detail(&session)[1..],
        [
            "Host memory: 15.5 GiB total · 13.5 GiB available (87.0% of total; the kernel's \
             estimate of what new applications can use without swapping, which is not free \
             memory) · 2.0 GiB used (12.9% of total; total minus available)",
            "Memory by kind (each byte of total counted once, so these add up to total; \
             shares are of total): processes and kernel 1.6 GiB (10.5%) · shared 119.5 MiB \
             (0.7%) · buffers 2.9 GiB (19.0%) · file cache 8.3 GiB (53.3%) · reclaimable \
             kernel slab 1.8 GiB (12.1%) · free 658.3 MiB (4.1%; in no use at all, which is \
             not available memory)",
            "Swap detail: 1023.9 MiB total · 0 B used (0.0% of total; total minus free) · \
             1023.9 MiB free (100.0% of total) · 0 B swap cache (memory pages that still \
             hold their swap space: counted in memory and in used swap, so added to neither)",
            "Huge pages: none allocated · sizes this kernel offers: 64.0 KiB, 2.0 MiB, 32.0 \
             MiB, 1.0 GiB",
        ]
    );
    // The summary's own memory line is the same used figure, by its own
    // definition: the detail restates it and does not contradict it.
    assert_eq!(
        text(&session, MEMORY_TEXT),
        "Memory: 2.0 GiB used of 15.5 GiB (12.9% of total)"
    );

    // Recorded: the example of the kernel's documentation (K1), a host with
    // no swap whose `meminfo` is the only source, so its default pool size is
    // the only one listed.
    let documented = Host::new(KERNEL_DOC);
    let system = documented.rooted().snapshot().system;
    assert_invariants("kernel documentation", &system);
    assert_eq!(system.swap, Ok(SwapFigures { total: 0, free: 0 }));
    let session = Session::mint();
    start_from_source(&session, &mut documented.rooted()).unwrap();
    assert_eq!(
        detail(&session)[1..],
        [
            "Host memory: 31.3 GiB total · 25.9 GiB available (82.8% of total; the kernel's \
             estimate of what new applications can use without swapping, which is not free \
             memory) · 5.3 GiB used (17.1% of total; total minus available)",
            "Memory by kind (each byte of total counted once, so these add up to total; \
             shares are of total): processes and kernel 4.9 GiB (15.7%) · shared 9.7 MiB \
             (0.0%) · buffers 567.4 MiB (1.7%) · file cache 5.3 GiB (16.9%) · reclaimable \
             kernel slab 505.5 MiB (1.5%) · free 20.0 GiB (63.9%; in no use at all, which is \
             not available memory)",
            "Swap detail: none configured",
            "Huge pages: none allocated · default size: 2.0 MiB · other sizes are not listed \
             by this source",
        ]
    );

    // Constructed: an old kernel, which writes no MemAvailable, Shmem or
    // SReclaimable and has no huge-page support. Every missing optional
    // field is said to be missing, and the kinds still add up.
    let old = Host::new(OLD_KERNEL);
    let system = old.rooted().snapshot().system;
    assert_invariants("old kernel", &system);
    let detail_of = system.memory_detail.unwrap();
    assert_eq!(
        (
            detail_of.available,
            detail_of.shared,
            detail_of.reclaimable_slab
        ),
        (None, None, None)
    );
    let session = Session::mint();
    start_from_source(&session, &mut old.rooted()).unwrap();
    assert_eq!(
        detail(&session)[1..],
        [
            "Host memory: 1.9 GiB total · available: not reported by this kernel, and free \
             memory is not a substitute for it · used (total minus available): not stated",
            "Memory by kind (each byte of total counted once, so these add up to total; \
             shares are of total): processes and kernel 819.8 MiB (40.7%) · buffers 195.3 \
             MiB (9.7%) · cache with shared memory 878.9 MiB (43.6%) · free 117.1 MiB (5.8%; \
             in no use at all, which is not available memory) · shared memory: not reported \
             by this kernel, so it stays inside cache · reclaimable kernel slab: not \
             reported by this kernel, so it stays inside processes and kernel",
            "Swap detail: 976.5 MiB total · 244.1 MiB used (25.0% of total; total minus \
             free) · 732.4 MiB free (75.0% of total) · 1.0 MiB swap cache (memory pages \
             that still hold their swap space: counted in memory and in used swap, so added \
             to neither)",
            "Huge pages: Unsupported (this kernel lists no huge-page size)",
        ]
    );
    // The summary's memory meter needs MemAvailable and says it has none;
    // free memory is not put in its place there either.
    assert_eq!(
        text(&session, MEMORY_TEXT),
        "Memory: Unavailable (meminfo has no usable MemTotal and MemAvailable)"
    );

    // Constructed: swap in use and pages in two pool sizes.
    let pooled = Host::new(POOLED);
    pooled.pools(&[
        ("hugepages-2048kB", ["512\n", "500\n", "4\n", "0\n"]),
        ("hugepages-1048576kB", ["2\n", "1\n", "0\n", "1\n"]),
    ]);
    let system = pooled.system();
    assert_invariants("pooled", &system);
    let session = Session::mint();
    start_from_source(&session, &mut pooled.source()).unwrap();
    assert_eq!(
        detail(&session)[1..],
        [
            "Host memory: 64.0 GiB total · 45.7 GiB available (71.5% of total; the kernel's \
             estimate of what new applications can use without swapping, which is not free \
             memory) · 18.2 GiB used (28.4% of total; total minus available)",
            "Memory by kind (each byte of total counted once, so these add up to total; \
             shares are of total): processes and kernel 13.9 GiB (21.7%) · shared 488.2 MiB \
             (0.7%) · buffers 976.5 MiB (1.4%) · file cache 18.5 GiB (29.0%) · reclaimable \
             kernel slab 1.4 GiB (2.2%) · free 28.6 GiB (44.7%; in no use at all, which is \
             not available memory)",
            "Swap detail: 7.9 GiB total · 1.9 GiB used (24.9% of total; total minus free) · \
             6.0 GiB free (75.0% of total) · 200.0 MiB swap cache (memory pages that still \
             hold their swap space: counted in memory and in used swap, so added to neither)",
            "Huge pages: 3.0 GiB of pool memory in all, which is inside total and counted \
             under processes and kernel whether a page is in use or free · 2.0 MiB pages: \
             512 in the pool (1.0 GiB), 12 in use, 500 free, 4 reserved, 0 surplus · 1.0 GiB \
             pages: 2 in the pool (2.0 GiB), 1 in use, 1 free, 0 reserved, 1 surplus",
        ]
    );
    // The same host read through its root alone states its default pool and
    // says that the other size is not listed, rather than claiming one size.
    let session = Session::mint();
    start_from_source(&session, &mut pooled.rooted()).unwrap();
    assert_eq!(
        text(&session, MEMORY_DETAIL_HUGE_PAGES),
        "Huge pages: 1.0 GiB of pool memory in all, which is inside total and counted under \
         processes and kernel whether a page is in use or free · other sizes are not listed \
         by this source · 2.0 MiB pages: 512 in the pool (1.0 GiB), 12 in use, 500 free, 4 \
         reserved, 0 surplus"
    );

    // Constructed: counters as large as the files can state. Nothing wraps:
    // the kinds still add up, and a pool too large to state says so.
    let large = Host::new(LARGE);
    large.pools(&[(
        "hugepages-1048576kB",
        ["18446744073709551615\n", "1\n", "0\n", "0\n"],
    )]);
    let system = large.system();
    assert_invariants("large counters", &system);
    assert_eq!(system.memory_detail.unwrap().total, u64::MAX - 1023);
    let session = Session::mint();
    start_from_source(&session, &mut large.source()).unwrap();
    let lines = detail(&session);
    assert!(
        lines[1].starts_with("Host memory: 15.9 EiB total · 12.0 EiB available (75.0% of total;"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].contains("processes and kernel 2.9 EiB (18.7%) · shared 4.0 EiB (25.0%)"),
        "{}",
        lines[2]
    );
    assert_eq!(
        lines[4],
        "Huge pages: pool memory in all: more than this counter can state · 1.0 GiB pages: \
         18446744073709551615 in the pool (more memory than this counter can state), \
         18446744073709551614 in use, 1 free, 0 reserved, 0 surplus"
    );
}

/// A total of zero is never divided by, and never published as a share: a
/// `MemTotal` of zero is unavailable, no swap and no huge pages are states,
/// and a pool with no page size is refused.
#[test]
fn zero_totals_are_states_or_refusals_and_are_never_divided_by() {
    let host = Host::new(
        "MemTotal:              0 kB\nMemFree:               0 kB\nMemAvailable:          0 kB\n\
         Buffers:               0 kB\nCached:                0 kB\nSwapCached:            0 kB\n\
         SwapTotal:             0 kB\nSwapFree:              0 kB\nShmem:                 0 kB\n\
         SReclaimable:          0 kB\nHugePages_Total:       0\nHugePages_Free:        0\n\
         HugePages_Rsvd:        0\nHugePages_Surp:        0\nHugepagesize:          0 kB\n",
    );
    let system = host.rooted().snapshot().system;
    let stated = system.memory_detail.unwrap();
    assert_eq!(hostmem::partition(&stated), Err(Inconsistency::NoTotal));
    assert_eq!(hostmem::headline(&stated), Err(Inconsistency::NoTotal));
    assert_eq!(
        hostmem::huge_page_use(&system.huge_pages.unwrap()),
        Err(Inconsistency::HugePagePool)
    );
    let session = Session::mint();
    start_from_source(&session, &mut host.rooted()).unwrap();
    let lines = detail(&session);
    assert_eq!(
        lines[1..],
        [
            "Host memory: Unavailable (meminfo's MemTotal is zero, so no share of it can be \
             stated)",
            "Memory by kind: Unavailable (meminfo's MemTotal is zero, so no share of it can \
             be stated)",
            "Swap detail: none configured",
            "Huge pages: Unavailable (a huge-page pool has no page size, a size listed \
             twice, or more free pages than pages)",
        ]
    );
    for line in &lines {
        assert_no_figure(line);
    }
    for (node, expected) in [
        (MEMORY_DETAIL_TOTALS, TextRole::Warning),
        (MEMORY_DETAIL_KINDS, TextRole::Warning),
        // No swap is a valid state, not a failure.
        (MEMORY_DETAIL_SWAP, TextRole::Body),
        (MEMORY_DETAIL_HUGE_PAGES, TextRole::Warning),
    ] {
        assert_eq!(role(&session, node), expected, "{node:?}");
    }
    // A real default size with no page in its pool is a state, not a refusal.
    host.meminfo(KERNEL_DOC);
    let session = Session::mint();
    start_from_source(&session, &mut host.rooted()).unwrap();
    assert_eq!(role(&session, MEMORY_DETAIL_HUGE_PAGES), TextRole::Body);
    assert_eq!(role(&session, MEMORY_DETAIL_SWAP), TextRole::Body);
}

/// The pool directory is read one size at a time, and a counter that cannot be
/// read or is not a count is never a zero: the whole figure says why.
#[test]
fn each_pool_size_is_read_from_its_own_directory_and_a_bad_counter_is_never_zero() {
    let host = Host::new(POOLED);
    host.pools(&[
        ("hugepages-2048kB", ["512\n", "500\n", "4\n", "0\n"]),
        ("hugepages-1048576kB", ["2\n", "1\n", "0\n", "1\n"]),
        // A size with no page: its other counters are not read at all, so
        // what they hold cannot matter.
        ("hugepages-64kB", ["0\n", "not a count", "", "-1\n"]),
    ]);
    // Entries that are not pool directories are ignored.
    fs::create_dir_all(host.pools_root().join("power")).unwrap();
    fs::write(host.pools_root().join("hugepages-2048kB.bak"), "9\n").unwrap();
    let pools = |host: &Host| host.system().huge_pages;
    let listed = pools(&host).unwrap();
    assert!(listed.every_size);
    assert_eq!(listed.omitted, 0);
    assert_eq!(
        listed.pools().copied().collect::<Vec<_>>(),
        [
            HugePagePool {
                page_bytes: 64 << 10,
                total: 0,
                free: 0,
                reserved: 0,
                surplus: 0
            },
            HugePagePool {
                page_bytes: 2 << 20,
                total: 512,
                free: 500,
                reserved: 4,
                surplus: 0
            },
            HugePagePool {
                page_bytes: 1 << 30,
                total: 2,
                free: 1,
                reserved: 0,
                surplus: 1
            },
        ]
    );
    // A populated pool's counter that is not what the kernel writes.
    let two_mebibytes = host.pools_root().join("hugepages-2048kB");
    for (file, contents) in [
        ("nr_hugepages", "512 pages\n"),
        ("nr_hugepages", ""),
        ("nr_hugepages", "512"),
        ("free_hugepages", "-1\n"),
        ("resv_hugepages", "4\n\n"),
        ("surplus_hugepages", "18446744073709551616\n"),
    ] {
        host.pool(("hugepages-2048kB", ["512\n", "500\n", "4\n", "0\n"]));
        fs::write(two_mebibytes.join(file), contents).unwrap();
        assert_eq!(
            pools(&host),
            Err(FigureGap::Unusable),
            "{file}: {contents:?}"
        );
    }
    // A counter that is missing, and one this reader may not open.
    host.pool(("hugepages-2048kB", ["512\n", "500\n", "4\n", "0\n"]));
    fs::remove_file(two_mebibytes.join("resv_hugepages")).unwrap();
    assert_eq!(
        pools(&host),
        Err(FigureGap::Unread(MissingReason::Unavailable))
    );
    host.pool(("hugepages-2048kB", ["512\n", "500\n", "4\n", "0\n"]));
    fs::set_permissions(
        two_mebibytes.join("free_hugepages"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    assert_eq!(pools(&host), Err(FigureGap::Unread(MissingReason::Denied)));
    // Published: the line says the listing was refused, in the warning role,
    // with no figure — and the rest of the detail is still stated.
    let session = Session::mint();
    start_from_source(&session, &mut host.source()).unwrap();
    assert_eq!(
        text(&session, MEMORY_DETAIL_HUGE_PAGES),
        "Huge pages: Denied (reading the huge-page pool listing was refused)"
    );
    assert_eq!(role(&session, MEMORY_DETAIL_HUGE_PAGES), TextRole::Warning);
    assert!(text(&session, MEMORY_DETAIL_KINDS).contains("file cache 18.5 GiB"));
    fs::set_permissions(
        two_mebibytes.join("free_hugepages"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert!(pools(&host).is_ok());

    // The same page size under two names would be counted twice: refused.
    host.pool(("hugepages-02048kB", ["1\n", "1\n", "0\n", "0\n"]));
    assert_eq!(
        hostmem::huge_page_use(&pools(&host).unwrap()),
        Err(Inconsistency::HugePagePool)
    );
    fs::remove_dir_all(host.pools_root().join("hugepages-02048kB")).unwrap();

    // A pool directory this reader may not list is denied; a path that is
    // not a directory is unavailable; neither is "no huge pages".
    fs::set_permissions(host.pools_root(), fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(pools(&host), Err(FigureGap::Unread(MissingReason::Denied)));
    fs::set_permissions(host.pools_root(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_dir_all(host.pools_root()).unwrap();
    fs::write(host.pools_root(), "not a directory\n").unwrap();
    assert_eq!(
        pools(&host),
        Err(FigureGap::Unread(MissingReason::Unavailable))
    );
    // A kernel with no pool directory at all: the default-size pool that
    // `meminfo` states is published, and says other sizes are not listed.
    fs::remove_file(host.pools_root()).unwrap();
    let fallback = pools(&host).unwrap();
    assert!(!fallback.every_size);
    assert_eq!(
        fallback.pools().copied().collect::<Vec<_>>(),
        [HugePagePool {
            page_bytes: 2 << 20,
            total: 512,
            free: 500,
            reserved: 4,
            surplus: 0
        }]
    );
    assert_eq!(pools(&host), host.rooted().snapshot().system.huge_pages);
    // An empty pool directory is a kernel that lists no size.
    fs::create_dir_all(host.pools_root()).unwrap();
    let none = pools(&host).unwrap();
    assert_eq!(none.pools().count(), 0);
    assert!(none.every_size);
}

/// The collector's two bounds, each at and past its limit: the sizes one
/// sample carries, and the entries of a pool directory one scan lists.
#[test]
fn the_pool_listing_is_bounded_and_says_what_it_left_out() {
    let name = |index: u32| format!("hugepages-{}kB", 64u64 << index);
    let host = Host::new(POOLED);
    for index in 0..MAX_HUGE_PAGE_SIZES as u32 {
        host.pool((&name(index), ["1\n", "0\n", "0\n", "0\n"]));
    }
    // At the bound every size is read.
    let at = host.system().huge_pages.unwrap();
    assert_eq!((at.pools().count(), at.omitted), (MAX_HUGE_PAGE_SIZES, 0));
    assert!(at.pools().all(|pool| pool.total == 1));
    // Past it the smallest sizes are read and the larger ones are counted and
    // never opened: their counters are not counts, and nothing fails.
    for index in MAX_HUGE_PAGE_SIZES as u32..MAX_HUGE_PAGE_SIZES as u32 + 3 {
        host.pool((&name(index), ["unread\n"; 4]));
    }
    let past = host.system().huge_pages.unwrap();
    assert_eq!(
        (past.pools().count(), past.omitted),
        (MAX_HUGE_PAGE_SIZES, 3)
    );
    assert_eq!(
        past.pools().map(|pool| pool.page_bytes).collect::<Vec<_>>(),
        (0..MAX_HUGE_PAGE_SIZES as u32)
            .map(|index| (64u64 << 10) << index)
            .collect::<Vec<_>>()
    );
    let session = Session::mint();
    start_from_source(&session, &mut host.source()).unwrap();
    let line = text(&session, MEMORY_DETAIL_HUGE_PAGES);
    assert!(
        line.contains(" · 3 larger sizes not read, so their pools are not stated · "),
        "{line}"
    );
    assert!(line.contains("of pool memory in the sizes read"), "{line}");
    assert!(!line.contains("in all"), "{line}");
    assert!(line.len() <= summary::MAX_SUMMARY_TEXT_BYTES);

    // The directory's own bound: exactly MAX_HUGE_PAGE_ENTRIES entries are
    // listed, and one more refuses the listing whole rather than reading part.
    let crowded = Host::new(POOLED);
    crowded.pools(&[("hugepages-2048kB", ["512\n", "500\n", "4\n", "0\n"])]);
    for index in 1..MAX_HUGE_PAGE_ENTRIES {
        fs::write(crowded.pools_root().join(format!("other-{index}")), "").unwrap();
    }
    assert_eq!(
        fs::read_dir(crowded.pools_root()).unwrap().count(),
        MAX_HUGE_PAGE_ENTRIES
    );
    assert_eq!(crowded.system().huge_pages.unwrap().pools().count(), 1);
    fs::write(crowded.pools_root().join("one-more"), "").unwrap();
    assert_eq!(crowded.system().huge_pages, Err(FigureGap::Unusable));
}

/// The detail is one `Column` of five `Text` lines under the summary: standard
/// nodes only, created once with the shell and afterwards changed by scalar
/// `SET_PROPERTY` alone, and only where a client would see a line change.
#[test]
fn the_detail_is_standard_text_and_a_refresh_sets_only_the_lines_that_changed() {
    let host = Host::new(POOLED);
    host.pools(&[
        ("hugepages-2048kB", ["512\n", "500\n", "4\n", "0\n"]),
        ("hugepages-1048576kB", ["2\n", "1\n", "0\n", "1\n"]),
    ]);
    let session = Session::mint();
    let mut source = host.source();
    let (mut view, _) = start_from_source(&session, &mut source).unwrap();
    session.with_store(|store| {
        let children = store.children_of(COLUMN).unwrap();
        let at = children.iter().position(|id| *id == MEMORY_DETAIL).unwrap();
        assert_eq!(children[at - 1], SUMMARY, "right under the summary");
        // PX-055: the disk activity section follows the memory detail, and
        // PX-056's network activity section the disk activity section.
        assert_eq!(children[at + 1], srui_process_explorer::disks::DISKS);
        assert_eq!(children[at + 2], srui_process_explorer::network::NETWORK);
        assert_eq!(children[at + 3], METER_CONTROLS_ROW);
        let column = store.get_node(MEMORY_DETAIL).unwrap();
        assert_eq!(column.node_type, TypeRef::COLUMN);
        assert_eq!(
            column.get_property(srui_sdk::LABEL),
            Some(&Value::String("Memory detail".into()))
        );
        assert_eq!(
            store.children_of(MEMORY_DETAIL),
            Some(MEMORY_DETAIL_LINES.as_slice())
        );
        for line in MEMORY_DETAIL_LINES {
            let node = store.get_node(line).unwrap();
            assert_eq!(node.node_type, TypeRef::TEXT);
            assert!(!node.has_property(RESOURCE));
            // Text and its role, and nothing else: no value, no bar, no
            // extension property.
            let mut properties: Vec<PropertyRef> = node.properties.keys().copied().collect();
            properties.sort();
            let mut expected = vec![TEXT, ROLE];
            expected.sort();
            assert_eq!(properties, expected, "{line:?}");
        }
    });
    assert_eq!(role(&session, MEMORY_DETAIL_SCOPE), TextRole::Caption);
    for line in &MEMORY_DETAIL_LINES[1..] {
        assert_eq!(role(&session, *line), TextRole::Body);
    }
    let scope = text(&session, MEMORY_DETAIL_SCOPE);
    assert!(scope.contains("figures for the whole host as its kernel reports them"));
    assert!(scope.contains(
        "a container or cgroup memory limit is a separate limit, neither applied to these \
         figures nor shown here"
    ));

    // An unchanged host sets nothing on the detail.
    let before = detail(&session);
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(detail_sets(&operations_since(&session, revision)), []);
    assert_eq!(detail(&session), before);

    // 1 GiB moves from free to the cache; available and swap do not move.
    // Exactly the kinds line's text is set.
    host.meminfo(
        &POOLED
            .replace("MemFree:        30000000 kB", "MemFree:        28951424 kB")
            .replace("Cached:         20000000 kB", "Cached:         21048576 kB"),
    );
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        detail_sets(&operations_since(&session, revision)),
        [(MEMORY_DETAIL_KINDS, TEXT)]
    );
    let kinds = text(&session, MEMORY_DETAIL_KINDS);
    assert!(kinds.contains("file cache 19.5 GiB (30.6%)"), "{kinds}");
    assert!(kinds.contains("free 27.6 GiB (43.1%;"), "{kinds}");
    assert!(
        kinds.contains("processes and kernel 13.9 GiB (21.7%)"),
        "{kinds}"
    );

    // A pool grows: exactly the huge-page line's text is set.
    host.pool(("hugepages-1048576kB", ["4\n", "3\n", "0\n", "1\n"]));
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        detail_sets(&operations_since(&session, revision)),
        [(MEMORY_DETAIL_HUGE_PAGES, TEXT)]
    );
    assert!(text(&session, MEMORY_DETAIL_HUGE_PAGES).starts_with("Huge pages: 5.0 GiB of pool"));

    // `meminfo` becomes unreadable: the three lines read from it say so in
    // the warning role, with no figure, and the pools, which are read from
    // their own directory, are still stated.
    fs::set_permissions(
        host.proc().join("meminfo"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    // Which lines are set matters, not the order of a line's two properties
    // inside the transaction.
    let mut sets = detail_sets(&operations_since(&session, revision));
    sets.sort();
    let mut expected = [
        (MEMORY_DETAIL_TOTALS, TEXT),
        (MEMORY_DETAIL_TOTALS, ROLE),
        (MEMORY_DETAIL_KINDS, TEXT),
        (MEMORY_DETAIL_KINDS, ROLE),
        (MEMORY_DETAIL_SWAP, TEXT),
        (MEMORY_DETAIL_SWAP, ROLE),
    ];
    expected.sort();
    assert_eq!(sets, expected);
    for (node, expected) in [
        (
            MEMORY_DETAIL_TOTALS,
            "Host memory: Denied (reading meminfo was refused)",
        ),
        (
            MEMORY_DETAIL_KINDS,
            "Memory by kind: Denied (reading meminfo was refused)",
        ),
        (
            MEMORY_DETAIL_SWAP,
            "Swap detail: Denied (reading meminfo was refused)",
        ),
    ] {
        assert_eq!(text(&session, node), expected);
        assert_eq!(role(&session, node), TextRole::Warning);
        assert_no_figure(&text(&session, node));
    }
    assert!(text(&session, MEMORY_DETAIL_HUGE_PAGES).starts_with("Huge pages: 5.0 GiB of pool"));
    // Readable again: the figures return, in the body role.
    fs::set_permissions(
        host.proc().join("meminfo"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    view.refresh(&session, &mut source).unwrap();
    assert!(text(&session, MEMORY_DETAIL_TOTALS).starts_with("Host memory: 64.0 GiB total"));
    assert_eq!(role(&session, MEMORY_DETAIL_TOTALS), TextRole::Body);
}

/// A source that answers each sample with the next prepared snapshot, and the
/// last one for ever after.
struct Script(Vec<ProcessSnapshot>);

impl ProcessSource for Script {
    fn status_text(&self) -> &str {
        FAKE_STATUS_TEXT
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        if self.0.len() > 1 {
            self.0.remove(0)
        } else {
            self.0[0].clone()
        }
    }
}

/// A scan whose process list could not be read at all, whatever else it read.
fn unlistable(system: SystemSample) -> ProcessSnapshot {
    let mut snapshot = FakeProcessSource.snapshot();
    snapshot.records.clear();
    snapshot.system = system;
    snapshot.sampled_at = SnapshotTime(UNIX_EPOCH + Duration::from_secs(1_800_000_009));
    snapshot.completeness = Completeness::from_scan(
        SkippedRecords::unenumerable(),
        vec![EnumerationIssue {
            scope: IssueScope::Root,
            reason: MissingReason::Denied,
            detail: "/proc: Permission denied (os error 13)".into(),
        }],
    );
    snapshot
}

/// A failed scan keeps every figure of the last successful sample and changes
/// no line of the detail: the freshness line the detail names says the
/// collector failed, so a kept figure is never presented as fresh, and the
/// failed scan's own figures — zeros here — never reach a line.
#[test]
fn a_failed_scan_keeps_the_last_sample_and_never_publishes_its_own_figures() {
    let zeros = SystemSample {
        memory_detail: Ok(MemoryDetail {
            total: 1 << 30,
            free: 0,
            available: Some(0),
            buffers: 0,
            cached: 0,
            shared: Some(0),
            reclaimable_slab: Some(0),
            swap_cached: Some(0),
        }),
        swap: Ok(SwapFigures { total: 0, free: 0 }),
        ..ScriptedFakeSource::system()
    };
    let mut good = FakeProcessSource.snapshot();
    good.system = ScriptedFakeSource::system();
    let mut recovered = good.clone();
    recovered.system = FakeProcessSource::system();
    let mut source = Script(vec![
        good,
        unlistable(zeros),
        unlistable(SystemSample::missing(FigureGap::Unusable)),
        recovered,
    ]);
    let session = Session::mint();
    let (mut view, _) = start_from_source(&session, &mut source).unwrap();
    let published = detail(&session);
    assert!(published[3].starts_with("Swap detail: 2.0 GiB total"));
    assert!(published[0].contains(
        "sampled with the summary above, at the time and from the source its last line states"
    ));
    for _ in 0..2 {
        let revision = session.current_revision();
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(detail_sets(&operations_since(&session, revision)), []);
        assert_eq!(
            detail(&session),
            published,
            "every figure is the last sample's"
        );
        let freshness = text(&session, FRESHNESS_TEXT);
        assert!(
            freshness.starts_with(
                "Collector error: could not list processes (permission denied) · last \
                 successful sample: 2027-01-15 08:00:00 UTC"
            ),
            "{freshness}"
        );
        assert_eq!(role(&session, FRESHNESS_TEXT), TextRole::Warning);
    }
    // The next successful sample replaces every figure.
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        text(&session, MEMORY_DETAIL_SWAP),
        "Swap detail: none configured"
    );
    assert!(text(&session, MEMORY_DETAIL_TOTALS).starts_with("Host memory: 16.0 GiB total"));
    assert_eq!(role(&session, FRESHNESS_TEXT), TextRole::Status);

    // A first scan that already fails publishes no figure at all.
    let session = Session::mint();
    start_from_source(
        &session,
        &mut Script(vec![unlistable(ScriptedFakeSource::system())]),
    )
    .unwrap();
    for (line, label) in detail(&session).iter().zip([
        "Memory detail",
        "Host memory",
        "Memory by kind",
        "Swap detail",
        "Huge pages",
    ]) {
        assert_eq!(*line, format!("{label}: Not sampled"));
    }
}

/// The detail's lines are not meters: no meter layout hides, moves or freezes
/// them, and a layout change sets nothing on them.
#[test]
fn no_meter_layout_hides_moves_or_freezes_the_detail() {
    let mut first = FakeProcessSource.snapshot();
    first.system = ScriptedFakeSource::system();
    let mut second = first.clone();
    second.system = FakeProcessSource::system();
    let mut source = Script(vec![first, second]);
    let session = Session::mint();
    let (mut view, _) = start_from_source(&session, &mut source).unwrap();
    let published = detail(&session);
    let revision = session.current_revision();
    for action in [
        MeterAction::Header,
        MeterAction::Toggle(Meter::Memory),
        MeterAction::Toggle(Meter::Swap),
        MeterAction::Presentation(Meter::Cpu),
        MeterAction::Later(Meter::Load),
    ] {
        assert!(view.click_meter(&session, action).unwrap(), "{action:?}");
    }
    // With the meters hidden and the memory and swap meters removed, the
    // detail is still there, where it was, and nothing was set on it.
    assert_eq!(detail_sets(&operations_since(&session, revision)), []);
    assert_eq!(detail(&session), published);
    assert_eq!(property(&session, MEMORY_DETAIL, VISIBILITY), None);
    session.with_store(|store| {
        assert_eq!(
            store.children_of(MEMORY_DETAIL),
            Some(MEMORY_DETAIL_LINES.as_slice())
        );
        assert_eq!(
            store.get_node(MEMORY_DETAIL).unwrap().parent_id,
            Some(COLUMN)
        );
    });
    // And a sample still updates it in that layout.
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    let sets = detail_sets(&operations_since(&session, revision));
    assert!(sets.contains(&(MEMORY_DETAIL_SWAP, TEXT)), "{sets:?}");
    assert_eq!(
        text(&session, MEMORY_DETAIL_SWAP),
        "Swap detail: none configured"
    );
    // Restoring the default layout sets nothing on it either.
    let revision = session.current_revision();
    assert!(view
        .click_meter(&session, MeterAction::RestoreDefaults)
        .unwrap());
    assert_eq!(detail_sets(&operations_since(&session, revision)), []);
}

/// Verification round 1, F1, the verifier's probe P5: eight empty pool sizes
/// that are read and one larger size with pages that is past the bound and
/// not read. Its pages are unknown, so the line never says that nothing is
/// allocated, and a sum is only ever of the sizes read.
#[test]
fn a_size_past_the_bound_is_unknown_and_never_reported_empty() {
    let host = Host::new(POOLED);
    for index in 0..MAX_HUGE_PAGE_SIZES as u32 {
        host.pool((
            &format!("hugepages-{}kB", 64u64 << index),
            ["0\n", "0\n", "0\n", "0\n"],
        ));
    }
    host.pool(("hugepages-1073741824kB", ["5\n", "5\n", "0\n", "0\n"]));
    let pages = host.system().huge_pages.unwrap();
    assert_eq!(
        (pages.pools().count(), pages.omitted),
        (MAX_HUGE_PAGE_SIZES, 1)
    );
    assert!(pages.pools().all(|pool| pool.page_bytes < 1 << 40));
    let session = Session::mint();
    start_from_source(&session, &mut host.source()).unwrap();
    assert_eq!(
        text(&session, MEMORY_DETAIL_HUGE_PAGES),
        "Huge pages: none allocated in the sizes read: 64.0 KiB, 128.0 KiB, 256.0 KiB, \
         512.0 KiB, 1.0 MiB, 2.0 MiB, 4.0 MiB, 8.0 MiB · 1 larger size not read, so its pool \
         is not stated"
    );
    // The same sizes, each holding one page: the sum is of the sizes read.
    for index in 0..MAX_HUGE_PAGE_SIZES as u32 {
        host.pool((
            &format!("hugepages-{}kB", 64u64 << index),
            ["1\n", "0\n", "0\n", "0\n"],
        ));
    }
    let session = Session::mint();
    start_from_source(&session, &mut host.source()).unwrap();
    let line = text(&session, MEMORY_DETAIL_HUGE_PAGES);
    assert!(
        line.starts_with(
            "Huge pages: 15.9 MiB of pool memory in the sizes read, which is inside total and \
             counted under processes and kernel whether a page is in use or free · 1 larger \
             size not read, so its pool is not stated · "
        ),
        "{line}"
    );
    assert!(!line.contains("in all"), "{line}");
}

/// Verification round 1, F2: a malformed optional `meminfo` line refuses the
/// whole detail, and the two lines name that field, not the required fields
/// that parsed; the memory meter, read from the same file, still states them.
#[test]
fn a_malformed_optional_line_is_named_and_the_required_fields_are_not_blamed() {
    let host =
        Host::new(&POOLED.replace("Shmem:            500000 kB", "Shmem:             abc kB"));
    let system = host.rooted().snapshot().system;
    assert_eq!(
        system.memory_detail,
        Err(MemoryDetailGap::unusable("Shmem"))
    );
    let session = Session::mint();
    start_from_source(&session, &mut host.rooted()).unwrap();
    assert_eq!(
        text(&session, MEMORY_DETAIL_TOTALS),
        "Host memory: Unavailable (meminfo has no usable Shmem)"
    );
    assert_eq!(
        text(&session, MEMORY_DETAIL_KINDS),
        "Memory by kind: Unavailable (meminfo has no usable Shmem)"
    );
    for node in [MEMORY_DETAIL_TOTALS, MEMORY_DETAIL_KINDS] {
        assert_eq!(role(&session, node), TextRole::Warning);
        let line = text(&session, node);
        for required in ["MemTotal", "MemFree", "Buffers", "Cached"] {
            assert!(!line.contains(required), "{line}");
        }
    }
    assert!(
        text(&session, MEMORY_TEXT).starts_with("Memory: 18.2 GiB used of 64.0 GiB"),
        "{}",
        text(&session, MEMORY_TEXT)
    );
}

#[cfg(target_os = "linux")]
mod live {
    use super::*;

    /// One `meminfo` field of this host, in bytes.
    fn kernel_bytes(meminfo: &str, key: &str) -> Option<u64> {
        let line = meminfo
            .lines()
            .find(|line| line.split(':').next() == Some(key))?;
        let count = line.split(':').nth(1)?.trim().strip_suffix(" kB")?;
        count.parse::<u64>().ok()?.checked_mul(1024)
    }

    /// PX-054 on a real kernel: the live source's memory detail agrees with
    /// this host's own `/proc/meminfo` and `/sys/kernel/mm/hugepages`, read by
    /// this test around one scan, and satisfies the documented invariants.
    /// The totals and the pool sizes do not change while a test runs; the
    /// other fields do, so each is bracketed by the reads around the scan.
    #[test]
    fn the_live_memory_detail_agrees_with_the_kernels_own_files() {
        let read = || fs::read_to_string("/proc/meminfo").expect("a Linux host has meminfo");
        let before = read();
        let system = ProcFsSource::live().snapshot().system;
        let after = read();
        let detail = system
            .memory_detail
            .unwrap_or_else(|gap| panic!("the live memory detail is readable: {gap:?}"));
        assert_eq!(Some(detail.total), kernel_bytes(&before, "MemTotal"));
        assert_eq!(Some(detail.total), kernel_bytes(&after, "MemTotal"));
        // Optional fields are present exactly where this kernel writes them.
        for (key, value) in [
            ("MemAvailable", detail.available),
            ("Shmem", detail.shared),
            ("SReclaimable", detail.reclaimable_slab),
            ("SwapCached", detail.swap_cached),
        ] {
            assert_eq!(
                value.is_some(),
                kernel_bytes(&before, key).is_some(),
                "{key}"
            );
            assert!(value.is_none_or(|bytes| bytes <= detail.total), "{key}");
        }
        for value in [detail.free, detail.buffers, detail.cached] {
            assert!(value <= detail.total);
        }
        // The kernel's fields are not one atomic snapshot, but on a host that
        // is not thrashing they add up: the partition holds.
        let partition = hostmem::partition(&detail).expect("this host's kinds add up");
        let sum: u128 = partition
            .parts
            .iter()
            .map(|part| u128::from(part.bytes))
            .sum();
        assert_eq!(sum, u128::from(detail.total));
        if let Ok(memory) = system.memory {
            assert_eq!(memory.total, detail.total);
            assert_eq!(Some(memory.available), detail.available);
        }

        // The pools: one per directory the kernel lists, each with the page
        // count its own file states.
        let pages = system
            .huge_pages
            .unwrap_or_else(|gap| panic!("the live huge-page pools are readable: {gap:?}"));
        let root = Path::new("/sys/kernel/mm/hugepages");
        match fs::read_dir(root) {
            Ok(entries) => {
                let mut listed: Vec<(u64, u64)> = entries
                    .flatten()
                    .filter_map(|entry| {
                        let name = entry.file_name().into_string().ok()?;
                        let size = name.strip_prefix("hugepages-")?.strip_suffix("kB")?;
                        let pages = fs::read_to_string(entry.path().join("nr_hugepages")).ok()?;
                        Some((size.parse::<u64>().ok()? * 1024, pages.trim().parse().ok()?))
                    })
                    .collect();
                listed.sort();
                assert!(pages.every_size);
                assert_eq!(
                    pages
                        .pools()
                        .map(|pool| (pool.page_bytes, pool.total))
                        .collect::<Vec<_>>(),
                    listed
                );
            }
            // No pool directory: the default-size pool of meminfo, if any.
            Err(_) => assert!(!pages.every_size),
        }
        hostmem::huge_page_use(&pages).expect("this host's pools are consistent");

        // Published through a session, as a client receives it.
        let session = Session::mint();
        start_from_source(&session, &mut ProcFsSource::live()).unwrap();
        let lines = detail_lines(&session);
        for line in &lines {
            println!("PX-054 live: {line}");
        }
        assert!(lines[1].starts_with("Host memory: "), "{}", lines[1]);
        assert!(lines[1].contains(" total · "), "{}", lines[1]);
        assert!(
            lines[2].starts_with("Memory by kind (each byte of total counted once"),
            "{}",
            lines[2]
        );
        assert!(lines[3].starts_with("Swap detail: "), "{}", lines[3]);
        assert!(lines[4].starts_with("Huge pages: "), "{}", lines[4]);
        for line in &lines[1..] {
            assert!(
                !line.contains("Unavailable") && !line.contains("Denied"),
                "{line}"
            );
        }
    }

    fn detail_lines(session: &Session) -> [String; 5] {
        detail(session)
    }
}
