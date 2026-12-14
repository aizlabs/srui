//! PX-003 acceptance: one real Linux snapshot, process-instance identity, and
//! degraded scans that never masquerade as an authoritative empty result
//! (K1; §§8, 12, 22, 29).
//!
//! Fixture roots make every branch deterministic on any platform; the live
//! `/proc` cases are compiled for Linux, where they must run for real. This
//! suite must run unprivileged, like the app itself: the denied-record case
//! relies on mode 0 being unreadable.
use srui_process_explorer::command::{
    Argument, ArgumentsRead, CommandContext, Memoryless, PathRead, MAX_RETAINED_ARGUMENT_BYTES,
};
use srui_process_explorer::inspector::{
    DetailRead, DetailSource, ProcessDetails, ProcessState, StartTime,
};
use srui_process_explorer::procfs::{
    parse_pid, parse_stat, MonotonicClock, ProcFsSource, WallClock, LIVE_STATUS_TEXT,
    MAX_FILE_BYTES,
};
use srui_process_explorer::published_status;
use srui_process_explorer::source::{
    Completeness, CpuInterval, CpuUsage, CreationToken, DisplayName, FigureGap, IssueScope,
    LoadAverages, MemoryFigures, MissingReason, Observed, ProcessKey, ProcessSource, Retention,
    SourceId, SwapFigures, SystemCpu, SystemCpuInterval, FAKE_STATUS_TEXT, MAX_RECORDED_ISSUES,
};
use srui_process_explorer::summary;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct ProcFixture(PathBuf);

impl ProcFixture {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = PathBuf::from(format!(
            "/tmp/srtop-procfs-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Self(path)
    }

    /// Identity files, plus the page size the scan converts resident pages with.
    /// A fixture states its own page size for the same reason it states its own
    /// hostname: a canned tree is not this machine, and a test that borrowed this
    /// machine's page size would publish different byte counts on a 4 KiB host
    /// and a 16 KiB one.
    fn identity(&self, hostname: &str, boot_id: &str, namespace: &str) -> &Self {
        fs::create_dir_all(self.0.join("sys/kernel/random")).unwrap();
        fs::write(self.0.join("sys/kernel/hostname"), format!("{hostname}\n")).unwrap();
        fs::write(
            self.0.join("sys/kernel/random/boot_id"),
            format!("{boot_id}\n"),
        )
        .unwrap();
        fs::create_dir_all(self.0.join("self/ns")).unwrap();
        std::os::unix::fs::symlink(namespace, self.0.join("self/ns/pid")).unwrap();
        self.page_size(FIXTURE_PAGE_SIZE)
    }

    /// The page size this tree reports through `AT_PAGESZ` in its own
    /// `self/auxv`, exactly as a kernel reports one.
    fn page_size(&self, bytes: u64) -> &Self {
        self.auxv(&auxv(&[(AT_PAGESZ, bytes), (AT_NULL, 0)]))
    }

    /// A verbatim auxiliary vector, for the cases a well-formed one cannot cover.
    fn auxv(&self, bytes: &[u8]) -> &Self {
        let path = self.0.join("self");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("auxv"), bytes).unwrap();
        self
    }

    fn process(&self, pid: u32, comm: &[u8], ticks: u64) -> &Self {
        self.raw(pid, &stat_line(pid, comm, ticks))
    }

    /// A record whose `statm` reports `resident_pages` as its `resident` field,
    /// beside a `stat` whose field 24 reports [`STAT_RSS_DECOY`] pages instead:
    /// a scan that read resident memory from `stat` would publish another number.
    fn resident(&self, pid: u32, comm: &[u8], ticks: u64, resident_pages: u64) -> &Self {
        self.process(pid, comm, ticks)
            .statm(pid, &statm_line(resident_pages))
    }

    /// A record whose `stat` reports `rss` verbatim as field 24, which this scan
    /// does not read at all (PX-005-G01).
    fn stat_rss(&self, pid: u32, comm: &[u8], ticks: u64, rss: &str) -> &Self {
        self.raw(pid, &stat_line_with_rss(pid, comm, ticks, rss))
    }

    /// A record whose `stat` reports `utime` and `stime` verbatim as fields 14
    /// and 15 (PX-006).
    fn cpu(&self, pid: u32, comm: &[u8], ticks: u64, utime: &str, stime: &str) -> &Self {
        self.raw(pid, &stat_line_with_cpu(pid, comm, ticks, utime, stime))
    }

    /// The page size and the clock-tick rate this tree reports, through
    /// `AT_PAGESZ` and `AT_CLKTCK` in its own `self/auxv`.
    fn clock_ticks(&self, hz: u64) -> &Self {
        self.auxv(&auxv(&[
            (AT_PAGESZ, FIXTURE_PAGE_SIZE),
            (AT_CLKTCK, hz),
            (AT_NULL, 0),
        ]))
    }

    /// A record's `stat`, verbatim, beside a well-formed `statm` that holds no
    /// resident pages: every record a kernel lists has both files, and zero keeps
    /// what PX-005 published for these records when their `stat` said 0 in field
    /// 24. A test states another `statm` with [`Self::statm`].
    fn raw(&self, pid: u32, stat: &[u8]) -> &Self {
        let directory = self.0.join(pid.to_string());
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("stat"), stat).unwrap();
        fs::write(directory.join("statm"), statm_line(0)).unwrap();
        self
    }

    /// A record's `status`, verbatim (PX-012).
    fn status(&self, pid: u32, status: &[u8]) -> &Self {
        fs::write(self.0.join(pid.to_string()).join("status"), status).unwrap();
        self
    }

    /// A record whose `status` names real UID `real` and effective UID
    /// `effective`, laid out as the kernel writes it (PX-012).
    fn owned(&self, pid: u32, real: u32, effective: u32) -> &Self {
        self.status(pid, status_lines(real, effective).as_bytes())
    }

    /// A record's `statm`, verbatim (PX-005-G01).
    fn statm(&self, pid: u32, statm: &[u8]) -> &Self {
        fs::write(self.0.join(pid.to_string()).join("statm"), statm).unwrap();
        self
    }

    /// A record whose `statm` exists but cannot be read by this unprivileged
    /// scan, while its `stat` can.
    fn statm_denied(&self, pid: u32) -> &Self {
        let statm = self.0.join(pid.to_string()).join("statm");
        fs::set_permissions(&statm, fs::Permissions::from_mode(0o000)).unwrap();
        self
    }

    /// A clock that ends record `pid` the way a kernel does between a record's
    /// two reads: its whole directory disappears after its `stat` was read and
    /// before its `statm` is. The clock fires on its first reading, so the
    /// record must be the only one in the tree (PX-005-G01 review round 1).
    fn ended_between_reads(&self, pid: u32) -> Arc<BetweenReads> {
        let directory = self.0.join(pid.to_string());
        BetweenReads::new(move || fs::remove_dir_all(&directory).unwrap())
    }

    /// A record that exists but cannot be read by this unprivileged scan.
    fn denied(&self, pid: u32) -> &Self {
        self.process(pid, b"secret", 500);
        let stat = self.0.join(pid.to_string()).join("stat");
        fs::set_permissions(&stat, fs::Permissions::from_mode(0o000)).unwrap();
        self
    }

    /// The namespace init of the scanned mount: the task it numbers 1, with the
    /// `ns/pid` link that names the namespace its records are numbered in.
    fn namespace_init(&self, namespace: &str) -> &Self {
        fs::create_dir_all(self.0.join("1/ns")).unwrap();
        std::os::unix::fs::symlink(namespace, self.0.join("1/ns/pid")).unwrap();
        self
    }

    /// Shapes the root like a real procfs mount whose `self` symlink names this
    /// process as *that mount* numbers it, with its own `ns/pid` link beneath.
    fn self_numbered(&self, named: u32, namespace: &str) -> &Self {
        let _ = fs::remove_dir_all(self.0.join("self"));
        let _ = fs::remove_file(self.0.join("self"));
        fs::create_dir_all(self.0.join(format!("{named}/ns"))).unwrap();
        std::os::unix::fs::symlink(namespace, self.0.join(format!("{named}/ns/pid"))).unwrap();
        std::os::unix::fs::symlink(named.to_string(), self.0.join("self")).unwrap();
        // `self` now resolves elsewhere, so the page size this tree reported
        // through the directory it replaced is restored behind the new link.
        fs::write(
            self.0.join(format!("{named}/auxv")),
            auxv(&[(AT_PAGESZ, FIXTURE_PAGE_SIZE), (AT_NULL, 0)]),
        )
        .unwrap();
        self
    }

    /// A record that disappeared between listing the directory and reading it.
    fn vanished(&self, pid: u32) -> &Self {
        fs::create_dir_all(self.0.join(pid.to_string())).unwrap();
        self
    }

    fn noise(&self, name: &str) -> &Self {
        fs::create_dir_all(self.0.join(name)).unwrap();
        self
    }

    /// One host-wide file under the root, verbatim (PX-007): `stat`,
    /// `meminfo`, `uptime` or `loadavg`.
    fn system_file(&self, name: &str, contents: &[u8]) -> &Self {
        fs::write(self.0.join(name), contents).unwrap();
        self
    }

    /// A `stat` whose `cpu` line counts `busy` user ticks and `idle` idle
    /// ticks, followed by `cpus` per-CPU lines and the lines a kernel writes
    /// after them.
    fn stat_cpu(&self, busy: u64, idle: u64, cpus: usize) -> &Self {
        let mut stat = format!("cpu  {busy} 0 0 {idle} 0 0 0 0 0 0\n");
        for cpu in 0..cpus {
            stat.push_str(&format!("cpu{cpu} 0 0 0 0 0 0 0 0 0 0\n"));
        }
        stat.push_str("intr 0 0 0 0\nctxt 0\nbtime 0\n");
        self.system_file("stat", stat.as_bytes())
    }

    /// A `meminfo` with the fields the summary reads, in kB, padded as the
    /// kernel pads them.
    fn meminfo(&self, total: u64, available: u64, swap_total: u64, swap_free: u64) -> &Self {
        let meminfo = format!(
            "MemTotal:       {total:>8} kB\nMemFree:        {:>8} kB\n\
             MemAvailable:   {available:>8} kB\nBuffers:               0 kB\n\
             SwapCached:            0 kB\nSwapTotal:      {swap_total:>8} kB\n\
             SwapFree:       {swap_free:>8} kB\nHugePages_Total:       0\n",
            available / 2
        );
        self.system_file("meminfo", meminfo.as_bytes())
    }

    /// Every host-wide file a kernel writes, with this suite's figures: 25%
    /// of memory and of swap in use, up 3 days 4 h 05 min, and three load
    /// averages, and four logical CPUs.
    fn host(&self) -> &Self {
        self.stat_cpu(1_000, 3_000, 4)
            .meminfo(16_000_000, 12_000_000, 2_000_000, 1_500_000)
            .system_file("uptime", b"273906.42 1000.00\n")
            .system_file("loadavg", b"0.52 0.58 0.59 1/120 4242\n")
    }

    fn source(&self) -> ProcFsSource {
        ProcFsSource::with_root(&self.0)
    }
}

impl Drop for ProcFixture {
    fn drop(&mut self) {
        // A test may have left the root unsearchable; it is still this test's
        // to remove.
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Page size every fixture tree reports unless a test states another one. Chosen
/// to differ from this machine's: a byte count built from the host's page size
/// would be a different number on a 4 KiB host and a 16 KiB one.
const FIXTURE_PAGE_SIZE: u64 = 8192;
/// `AT_PAGESZ` and `AT_NULL` as the kernel writes them into an auxiliary vector
/// (K1, `getauxval(3)`). Transcribed here rather than imported, so the collector
/// and this suite cannot drift onto the same wrong constant.
const AT_PAGESZ: u64 = 6;
const AT_NULL: u64 = 0;
/// `AT_CLKTCK`, likewise transcribed from `getauxval(3)` (PX-006).
const AT_CLKTCK: u64 = 17;

/// `entries` as an auxiliary vector: pairs of native-endian pointer-width words,
/// exactly the layout `/proc/<pid>/auxv` carries.
fn auxv(entries: &[(u64, u64)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (key, value) in entries {
        for word in [key, value] {
            bytes.extend_from_slice(&(*word as usize).to_ne_bytes());
        }
    }
    bytes
}

/// Resident pages every fixture `stat` reports in field 24 unless a test writes
/// another field there. It differs from every count this suite writes into a
/// `statm`, so a scan that took resident memory from `stat` again would publish
/// the wrong number and fail (PX-005-G01).
const STAT_RSS_DECOY: u64 = 4_242;

/// `/proc/<pid>/stat`: `pid (comm) state ...` with start time as field 22 and
/// [`STAT_RSS_DECOY`] as field 24 (K1).
fn stat_line(pid: u32, comm: &[u8], ticks: u64) -> Vec<u8> {
    stat_line_with_rss(pid, comm, ticks, &STAT_RSS_DECOY.to_string())
}

/// The same line with `rss` written verbatim as field 24, so a test can supply
/// a count, a nonsense field, or nothing at all.
fn stat_line_with_rss(pid: u32, comm: &[u8], ticks: u64, rss: &str) -> Vec<u8> {
    let mut line = format!("{pid} (").into_bytes();
    line.extend_from_slice(comm);
    line.extend_from_slice(b") S");
    for filler in 1..=18 {
        line.extend_from_slice(format!(" {filler}").as_bytes());
    }
    // Field 22 is the start time, 23 the virtual size, 24 the resident pages.
    line.extend_from_slice(format!(" {ticks} 4096 {rss} 18446744073709551615\n").as_bytes());
    line
}

/// The same line with `utime` and `stime` written verbatim as fields 14 and 15
/// (K1, `proc_pid_stat(5)`), and [`STAT_RSS_DECOY`] as field 24.
fn stat_line_with_cpu(pid: u32, comm: &[u8], ticks: u64, utime: &str, stime: &str) -> Vec<u8> {
    let mut line = format!("{pid} (").into_bytes();
    line.extend_from_slice(comm);
    line.extend_from_slice(b") S");
    // Fields 4 through 21; field 14 is the 11th of them and field 15 the 12th.
    for (field, filler) in (4..=21).zip(1..=18) {
        let value = match field {
            14 => utime.to_string(),
            15 => stime.to_string(),
            _ => filler.to_string(),
        };
        line.extend_from_slice(format!(" {value}").as_bytes());
    }
    line.extend_from_slice(
        format!(" {ticks} 4096 {STAT_RSS_DECOY} 18446744073709551615\n").as_bytes(),
    );
    line
}

/// `/proc/<pid>/statm` as the kernel writes it — seven counts separated by
/// single spaces and ended by one newline (`proc_pid_statm`, fs/proc/array.c) —
/// with `resident` pages as its second field. For any non-zero count the fields
/// beside it are other numbers, so a parser that read the wrong field fails.
/// A `status` as the kernel lays it out, with the real UID `real` and the
/// effective, saved and filesystem UIDs `effective` (PX-012).
fn status_lines(real: u32, effective: u32) -> String {
    format!(
        "Name:\tfixture\nUmask:\t0022\nState:\tS (sleeping)\nTgid:\t1\nPid:\t1\n\
         Uid:\t{real}\t{effective}\t{effective}\t{effective}\n\
         Gid:\t100\t100\t100\t100\nThreads:\t1\n"
    )
}

fn statm_line(resident: u64) -> Vec<u8> {
    format!(
        "{} {resident} {} 8 0 88 0\n",
        resident.wrapping_add(4096),
        resident / 2
    )
    .into_bytes()
}

#[test]
fn fixture_scan_reports_identity_order_and_an_authoritative_complete_result() {
    let fixture = ProcFixture::new();
    fixture
        .identity(
            "fixture-host",
            "11111111-2222-3333-4444-555555555555",
            "pid:[4026531836]",
        )
        .process(1, b"systemd", 7)
        .process(931, b"sleep", 88_812)
        .noise("cpuinfo")
        .noise("self");
    let snapshot = fixture.source().snapshot();
    assert_eq!(
        snapshot.source,
        SourceId(format!("procfs:{}", fixture.0.display()))
    );
    assert_eq!(snapshot.completeness, Completeness::Complete);
    assert!(snapshot.completeness.is_complete());
    let pids: Vec<_> = snapshot.records.iter().map(|r| r.key.pid.clone()).collect();
    assert_eq!(pids, vec![Observed::Known(1), Observed::Known(931)]);
    let worker = &snapshot.records[1];
    assert_eq!(worker.display_name.as_str(), "sleep");
    assert_eq!(worker.key.creation, CreationToken::LinuxBootTicks(88_812));
    assert_eq!(
        worker.key.pid_namespace,
        Observed::Known(srui_process_explorer::source::PidNamespaceId(4_026_531_836))
    );
    assert!(matches!(worker.key.boot, Observed::Known(_)));
    assert!(matches!(worker.key.host, Observed::Known(_)));
    assert_eq!(worker.key.source, snapshot.source);
    // Every component but the creation token matches PID 1's record.
    assert_ne!(worker.key, snapshot.records[0].key);
    assert_eq!(worker.key.boot, snapshot.records[0].key.boot);
}

#[test]
fn a_process_filesystem_source_never_describes_itself_as_a_fixture_source() {
    let fixture = ProcFixture::new();
    assert_eq!(ProcFsSource::live().status_text(), LIVE_STATUS_TEXT);
    assert_ne!(ProcFsSource::live().status_text(), FAKE_STATUS_TEXT);
    let scoped = fixture.source();
    assert_ne!(scoped.status_text(), LIVE_STATUS_TEXT);
    assert_ne!(scoped.status_text(), FAKE_STATUS_TEXT);
    assert!(scoped
        .status_text()
        .contains(&fixture.0.display().to_string()));
    // A scoped root states what it read and from where. It claims neither
    // liveness nor synthesis, because the path cannot tell them apart: a bind
    // mount of the host's real `/proc` is live data, and labeling those rows a
    // fixture would describe live processes as synthetic.
    for source in [scoped, ProcFsSource::with_root("/host/proc")] {
        let status = source.status_text().to_lowercase();
        assert!(!status.contains("fixture"), "{status}");
        assert!(!status.contains("fake"), "{status}");
        assert!(!status.contains("live"), "{status}");
    }
}

#[test]
fn an_empty_but_readable_root_is_an_authoritative_empty_result() {
    let fixture = ProcFixture::new();
    fixture.identity("fixture-host", "boot-a", "pid:[4026531836]");
    let snapshot = fixture.source().snapshot();
    assert!(snapshot.records.is_empty());
    assert_eq!(snapshot.completeness, Completeness::Complete);
}

#[test]
fn an_unreadable_root_is_incomplete_and_never_an_empty_result() {
    let mut source = ProcFsSource::with_root("/tmp/srtop-procfs-absent-root");
    let snapshot = source.snapshot();
    assert!(snapshot.records.is_empty());
    assert!(!snapshot.completeness.is_complete());
    assert!(snapshot
        .completeness
        .issues()
        .iter()
        .any(|issue| issue.scope == IssueScope::Root));
    // Nothing was reached, so the published line must not claim that every
    // record was readable beside an empty table.
    // An absent root also has no identity files, and both facts are published.
    let published = published_status(LIVE_STATUS_TEXT, &snapshot);
    assert_eq!(
        published,
        format!(
            "{LIVE_STATUS_TEXT} · incomplete scan · process list unavailable: unavailable · \
             host identity incomplete"
        )
    );
    assert!(!published.contains("unreadable"), "{published}");
}

#[test]
fn one_inaccessible_record_is_skipped_with_a_reason_without_failing_the_scan() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(1, b"systemd", 7)
        .denied(4242)
        .raw(4444, b"garbage without fields\n")
        .raw(4545, &stat_line(9999, b"mismatched", 12));
    let snapshot = fixture.source().snapshot();
    assert_eq!(snapshot.records.len(), 1, "the readable record survives");
    assert_eq!(snapshot.records[0].display_name.as_str(), "systemd");
    assert_eq!(snapshot.completeness.skipped(), 3);
    let issues = snapshot.completeness.issues();
    assert_eq!(issues.len(), 3);
    assert_eq!(
        issues
            .iter()
            .find(|issue| issue.scope == IssueScope::Process(4242))
            .map(|issue| issue.reason),
        Some(MissingReason::Denied),
        "a denied record keeps its reason and never becomes zero or empty"
    );
    for pid in [4444, 4545] {
        assert_eq!(
            issues
                .iter()
                .find(|issue| issue.scope == IssueScope::Process(pid))
                .map(|issue| issue.reason),
            Some(MissingReason::Unavailable)
        );
    }
}

#[test]
fn a_process_that_exits_during_the_scan_is_not_a_degradation() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(1, b"systemd", 7)
        .vanished(4343)
        .vanished(4344);
    let snapshot = fixture.source().snapshot();
    // Ordinary churn: the record no longer existed when the scan reached it.
    // Every readable process is listed, so the answer is still authoritative and
    // the shell is not labeled "incomplete scan" on every busy-host sample.
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.vanished, 2);
    assert_eq!(snapshot.completeness, Completeness::Complete);
    assert_eq!(snapshot.completeness.skipped(), 0);
    assert!(snapshot.completeness.issues().is_empty());
    assert_eq!(
        published_status(LIVE_STATUS_TEXT, &snapshot),
        LIVE_STATUS_TEXT
    );
    // A record that exists but cannot be read is still a degradation, and stays
    // distinguishable from one that exited.
    fixture.denied(4242);
    let degraded = fixture.source().snapshot();
    assert_eq!(degraded.vanished, 2);
    assert_eq!(degraded.completeness.skipped(), 1);
    assert!(!degraded.completeness.is_complete());
}

#[test]
fn a_wholly_unreadable_root_keeps_issue_memory_bounded_while_counting_every_record() {
    let fixture = ProcFixture::new();
    fixture.identity("fixture-host", "boot-a", "pid:[4026531836]");
    let denied = MAX_RECORDED_ISSUES + 200;
    for pid in 0..denied as u32 {
        fixture.denied(pid + 1);
    }
    let snapshot = fixture.source().snapshot();
    assert!(snapshot.records.is_empty());
    assert!(
        !snapshot.completeness.is_complete(),
        "a host whose records are all unreadable is never an authoritative empty result"
    );
    assert_eq!(
        snapshot.completeness.skipped(),
        denied,
        "the count of what could not be read is never bounded"
    );
    assert_eq!(
        snapshot.completeness.issues().len(),
        MAX_RECORDED_ISSUES,
        "retained explanations stay at the bound"
    );
    // What the scan skipped is its own knowledge, not a reading of the
    // explanations it kept: every one of those records is still named, so an
    // absence this scan did not name is still a real exit.
    let skipped = snapshot
        .completeness
        .skipped_records()
        .expect("a degraded scan reports what it skipped");
    assert_eq!(skipped.pids().len(), denied);
    assert!(skipped.is_enumerable());
    let Retention::Skipped(uncertain) = snapshot.retention() else {
        panic!("a scan that named every record it skipped can enumerate them")
    };
    assert_eq!(uncertain.len(), denied);
    assert!(
        !uncertain.contains(&(denied as u32 + 1)),
        "and no other PID"
    );
}

#[test]
fn a_scan_that_skips_more_records_than_its_bound_can_name_says_so_instead_of_growing() {
    let fixture = ProcFixture::new();
    fixture.identity("fixture-host", "boot-a", "pid:[4026531836]");
    let bound = 2;
    for pid in 1..=10u32 {
        fixture.denied(pid);
    }
    let snapshot = fixture.source().with_record_limit(bound).snapshot();
    assert!(snapshot.records.is_empty());
    assert_eq!(
        snapshot.completeness.skipped(),
        10,
        "the count is the truth"
    );
    let skipped = snapshot
        .completeness
        .skipped_records()
        .expect("a degraded scan reports what it skipped");
    assert_eq!(
        skipped.pids().len(),
        bound,
        "the skipped identities never exceed the scan's own record bound"
    );
    assert!(!skipped.is_enumerable());
    // Unable to name everything it skipped, the scan keeps every absent row.
    assert_eq!(snapshot.retention(), Retention::Unenumerable);
}

/// The capped ledger is bounded like the skipped one: a scan that listed more
/// entries past its record bound than it may name says so, rather than growing a
/// set per scan, and that answer keeps every absent row (PX-004 round 3).
#[test]
fn more_capped_entries_than_the_ledger_can_name_says_so_instead_of_growing() {
    let fixture = ProcFixture::new();
    fixture.identity("fixture-host", "boot-a", "pid:[4026531836]");
    for pid in 1..=5u32 {
        fixture.process(pid, b"worker", 100 + u64::from(pid));
    }
    let snapshot = fixture
        .source()
        .with_record_limit(2)
        .with_uncertain_limit(1)
        .snapshot();
    assert_eq!(snapshot.records.len(), 2);
    assert_eq!(snapshot.capped.count(), 3, "the count is the truth");
    assert_eq!(
        snapshot.capped.pids().len(),
        1,
        "the named entries never exceed the ledger's own bound"
    );
    assert!(!snapshot.capped.is_enumerable());
    // Unable to name everything it left out, the scan keeps every absent row.
    assert_eq!(snapshot.retention(), Retention::Unenumerable);
    // The status still counts what happened, and still claims no read failure.
    let published = published_status(LIVE_STATUS_TEXT, &snapshot);
    assert_eq!(
        published,
        format!(
            "{LIVE_STATUS_TEXT} · incomplete scan · 2 processes listed · 3 beyond the record limit"
        )
    );
    assert!(!published.contains("unreadable"), "{published}");
}

#[test]
fn a_mount_numbering_pids_in_another_namespace_never_stamps_this_one() {
    let foreign = ProcFixture::new();
    foreign
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(1, b"systemd", 7)
        // A host `/proc` seen from a container: the mount names this process by
        // a number that is not its PID here, and its `ns/pid` link is the
        // reader's own namespace, not the one those PIDs are numbered in.
        .self_numbered(u32::MAX - 1, "pid:[4026531836]");
    let snapshot = foreign.source().snapshot();
    assert_eq!(
        snapshot.records[0].key.pid_namespace,
        Observed::Missing(MissingReason::Unavailable),
        "a namespace that cannot be proven is never guessed from the caller's"
    );
    assert!(snapshot
        .completeness
        .issues()
        .iter()
        .any(|issue| issue.scope == IssueScope::PidNamespace));
    assert!(!snapshot.completeness.is_complete());

    // The host identity is withheld for the same reason. `sys/kernel/hostname`
    // is a sysctl the kernel answers from the *reader's* UTS namespace, so a
    // mount that cannot be proven this process's own would otherwise stamp its
    // records with a hostname belonging to none of them.
    assert_eq!(
        snapshot.records[0].key.host,
        Observed::Missing(MissingReason::Unavailable),
        "the reader's hostname is never published as a foreign mount's identity"
    );
    assert!(snapshot
        .completeness
        .issues()
        .iter()
        .any(|issue| issue.scope == IssueScope::HostIdentity));
    // The boot identity is one value per running kernel, not per namespace, so
    // it is still read.
    assert!(matches!(snapshot.records[0].key.boot, Observed::Known(_)));

    // A foreign mount that happens to number this process with the same value
    // it has here is still foreign: PIDs coincide across namespaces, so numeric
    // equality proves nothing and must not unlock the reader's namespace.
    let coincidence = ProcFixture::new();
    coincidence
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(1, b"systemd", 7)
        .self_numbered(std::process::id(), "pid:[4026531836]");
    let snapshot = coincidence.source().snapshot();
    assert_eq!(
        snapshot.records[0].key.pid_namespace,
        Observed::Missing(MissingReason::Unavailable)
    );

    // When the mount's own namespace init is readable it answers directly, and
    // outranks the reader's link: these records are numbered in the mount's
    // namespace, not in whichever one this process happens to be in.
    let readable_init = ProcFixture::new();
    readable_init
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(1, b"systemd", 7)
        .namespace_init("pid:[4026599999]")
        .self_numbered(u32::MAX - 1, "pid:[4026531836]");
    let snapshot = readable_init.source().snapshot();
    assert_eq!(
        snapshot.records[0].key.pid_namespace,
        Observed::Known(srui_process_explorer::source::PidNamespaceId(4_026_599_999))
    );
    assert!(snapshot
        .completeness
        .issues()
        .iter()
        .all(|issue| issue.scope != IssueScope::PidNamespace));

    // A fixture tree is not a procfs mount — it has no `self` symlink — so its
    // own identity files still answer for it, and the live `/proc` case, where
    // the mount *is* this process's procfs, is covered by
    // `live_snapshot_locates_the_test_owned_sleeping_worker`.
    let tree = ProcFixture::new();
    tree.identity("fixture-host", "boot-a", "pid:[4026531999]")
        .process(1, b"systemd", 7);
    let snapshot = tree.source().snapshot();
    assert_eq!(
        snapshot.records[0].key.pid_namespace,
        Observed::Known(srui_process_explorer::source::PidNamespaceId(4_026_531_999))
    );
    assert!(matches!(snapshot.records[0].key.host, Observed::Known(_)));
    assert_eq!(snapshot.completeness, Completeness::Complete);
}

#[test]
fn records_beyond_the_collector_limit_are_never_reported_as_unreadable() {
    let fixture = ProcFixture::new();
    fixture.identity("fixture-host", "boot-a", "pid:[4026531836]");
    for pid in 1..=5u32 {
        fixture.process(pid, b"worker", 100 + u64::from(pid));
    }
    let snapshot = fixture.source().with_record_limit(2).snapshot();
    assert_eq!(snapshot.records.len(), 2);
    // The omitted entries were never opened: nothing denied or hid them.
    assert_eq!(snapshot.capped.count(), 3);
    assert_eq!(snapshot.completeness.skipped(), 0);
    // The listing that produced them still named them, so their absences stay
    // attributable and this scan deletes the rows of processes that really ended
    // (PX-004 round 3).
    assert!(snapshot.capped.is_enumerable());
    let Retention::Skipped(uncertain) = snapshot.retention() else {
        panic!("a capped scan enumerates the entries it listed and never read")
    };
    assert_eq!(uncertain.len(), 3);
    // Directory order decides which two of the five were read; between them the
    // published records and the named entries account for every listed PID, and
    // for no other.
    let published_pids: BTreeSet<u32> = snapshot
        .records
        .iter()
        .map(|record| match record.key.pid {
            Observed::Known(pid) => pid,
            Observed::Missing(_) => panic!("a fixture record has an observable PID"),
        })
        .collect();
    assert!(published_pids.is_disjoint(&uncertain));
    assert_eq!(
        published_pids
            .union(&uncertain)
            .copied()
            .collect::<Vec<_>>(),
        (1..=5u32).collect::<Vec<_>>()
    );
    let issues = snapshot.completeness.issues();
    assert_eq!(
        issues.len(),
        1,
        "the bound is explained once, not per entry"
    );
    assert_eq!(issues[0].scope, IssueScope::Limit);
    // The list is still not authoritative, but it is not a read failure either.
    assert!(!snapshot.completeness.is_complete());
    let published = published_status(LIVE_STATUS_TEXT, &snapshot);
    assert_eq!(
        published,
        format!(
            "{LIVE_STATUS_TEXT} · incomplete scan · 2 processes listed · 3 beyond the record limit"
        )
    );
    assert!(!published.contains("unreadable"), "{published}");
}

#[test]
fn missing_identity_files_degrade_explicitly_instead_of_aliasing_silently() {
    let fixture = ProcFixture::new();
    fixture.process(1, b"systemd", 7);
    let snapshot = fixture.source().snapshot();
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.completeness.skipped(), 0);
    assert!(!snapshot.completeness.is_complete());
    let scopes: Vec<_> = snapshot
        .completeness
        .issues()
        .iter()
        .map(|issue| issue.scope)
        .collect();
    for scope in [
        IssueScope::HostIdentity,
        IssueScope::BootIdentity,
        IssueScope::PidNamespace,
    ] {
        assert!(
            scopes.contains(&scope),
            "missing {scope:?} must be reported"
        );
    }
    let key = &snapshot.records[0].key;
    assert_eq!(key.boot, Observed::Missing(MissingReason::Unavailable));
    assert_eq!(key.host, Observed::Missing(MissingReason::Unavailable));
    // Every process that exists was listed: the degradation is the identity, and
    // saying "0 unreadable" would contradict that.
    let published = published_status(LIVE_STATUS_TEXT, &snapshot);
    assert_eq!(
        published,
        format!(
            "{LIVE_STATUS_TEXT} · incomplete scan · 1 process listed · host identity incomplete"
        )
    );
    assert!(!published.contains("unreadable"), "{published}");
}

#[test]
fn the_same_pid_with_a_different_creation_token_is_a_different_instance() {
    let first = ProcFixture::new();
    let second = ProcFixture::new();
    for fixture in [&first, &second] {
        fixture.identity("same-host", "same-boot", "pid:[4026531836]");
    }
    first.process(700, b"worker", 10_000);
    // The PID was reused after the first instance exited: same number, same
    // name, same host and boot, later creation token.
    second.process(700, b"worker", 10_500);
    let before = first.source().snapshot();
    let after = second.source().snapshot();
    let mut reused = after.records[0].key.clone();
    reused.source = before.records[0].key.source.clone();
    assert_eq!(reused.pid, before.records[0].key.pid);
    assert_eq!(
        after.records[0].display_name,
        before.records[0].display_name
    );
    assert_ne!(reused, before.records[0].key);
    assert_eq!(
        before.records[0].key.creation,
        CreationToken::LinuxBootTicks(10_000)
    );
    assert_eq!(reused.creation, CreationToken::LinuxBootTicks(10_500));
}

#[test]
fn hostile_names_cannot_shift_fields_or_reach_the_ui_as_live_content() {
    let hostile: &[u8] = b"ev\x07il ) (na\xffme) \x1b[31m";
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(808, hostile, 4_242_424)
        .process(809, b"$(reboot); rm -rf /", 9)
        .process(810, b"  spaced name  ", 10)
        .process(811, b"", 11)
        // Invisible and line-breaking characters outside Cc: a name that would
        // otherwise impersonate another row in the table.
        .process(812, "a\u{2028}sshd".as_bytes(), 12)
        .process(813, "a\u{3164}sshd".as_bytes(), 13);
    let snapshot = fixture.source().snapshot();
    assert_eq!(snapshot.completeness, Completeness::Complete);
    assert_eq!(snapshot.records.len(), 6);
    // Parsing is unaffected: the creation token still comes from field 22.
    assert_eq!(
        snapshot.records[0].key.creation,
        CreationToken::LinuxBootTicks(4_242_424)
    );
    let names: Vec<&str> = snapshot
        .records
        .iter()
        .map(|record| record.display_name.as_str())
        .collect();
    assert_eq!(
        names,
        vec![
            "ev\u{fffd}il ) (na\u{fffd}me) \u{fffd}[31m",
            "$(reboot); rm -rf /",
            "spaced name",
            "(unnamed)",
            "a\u{fffd}sshd",
            "a\u{fffd}sshd",
        ]
    );
    for name in names {
        assert!(!name.chars().any(DisplayName::is_unsafe), "{name:?}");
    }
    // Direct parser checks, independent of the directory scan.
    assert_eq!(
        parse_stat(808, &stat_line(808, hostile, 77)).map(|stat| stat.start_ticks),
        Some(77)
    );
    assert_eq!(parse_stat(808, &stat_line(809, b"x", 77)), None);
    assert_eq!(
        parse_stat(1, b"1 (x) S"),
        None,
        "a truncated line is not a process"
    );
    assert_eq!(parse_stat(1, b"1 )x( S"), None);
    assert_eq!(parse_pid(b"12"), Some(12));
    for rejected in [b"".as_slice(), b"0", b"1a", b" 1", b"-1", b"99999999999"] {
        assert_eq!(parse_pid(rejected), None, "{rejected:?} is not a PID");
    }
}

#[test]
fn oversized_records_are_bounded_rather_than_read_without_limit() {
    let fixture = ProcFixture::new();
    fixture.identity("fixture-host", "boot-a", "pid:[4026531836]");
    // Exactly at the bound: read whole and parsed.
    let mut snug = stat_line(900, b"padded", 31);
    snug.pop();
    snug.extend(std::iter::repeat_n(
        b' ',
        MAX_FILE_BYTES as usize - snug.len() - 1,
    ));
    snug.push(b'\n');
    assert_eq!(snug.len() as u64, MAX_FILE_BYTES);
    fixture.raw(900, &snug);

    // Past the bound, with the creation token straddling it. Cutting at the
    // bound leaves a line that still parses — first `(`, last `)`, twenty fields
    // — whose twentieth field is `9070`, the digits of `907081358` that happened
    // to fit. That is a stable but false process identity, so the record must be
    // skipped with a reason instead.
    let mut straddling = b"901 (padded) S".to_vec();
    for filler in 1..=18 {
        straddling.extend_from_slice(format!(" {filler}").as_bytes());
    }
    straddling.extend(std::iter::repeat_n(
        b' ',
        MAX_FILE_BYTES as usize - straddling.len() - 4,
    ));
    straddling.extend_from_slice(b"907081358 4096 0 18446744073709551615\n");
    assert!(straddling.len() as u64 > MAX_FILE_BYTES);
    assert_eq!(
        parse_stat(901, &straddling[..MAX_FILE_BYTES as usize]).map(|stat| stat.start_ticks),
        Some(9070),
        "a silent cut would mint this wrong creation token"
    );
    fixture.raw(901, &straddling);

    let snapshot = fixture.source().snapshot();
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].key.pid, Observed::Known(900));
    assert_eq!(
        snapshot.records[0].key.creation,
        CreationToken::LinuxBootTicks(31)
    );
    assert_eq!(snapshot.completeness.skipped(), 1);
    assert_eq!(
        snapshot
            .completeness
            .issues()
            .iter()
            .find(|issue| issue.scope == IssueScope::Process(901))
            .map(|issue| issue.reason),
        Some(MissingReason::Unavailable),
        "an oversized record is skipped with a reason, never silently shortened"
    );
}

/// The resident cell of every published row, in published order.
fn resident_cells(session: &srui_sessiond::Session) -> Vec<String> {
    session.with_store(|store| {
        store
            .get_model(srui_process_explorer::MODEL)
            .expect("the shell publishes one collection")
            .items
            .values()
            .map(|item| {
                let srui_sdk::Value::List(cells) = &item.value else {
                    panic!("expected table cells, got {:?}", item.value)
                };
                let srui_sdk::Value::String(text) = &cells[2] else {
                    panic!("a metric cell is published as text, got {:?}", cells[2])
                };
                text.clone()
            })
            .collect()
    })
}

/// The resident value of every record a scan published, in scan order.
fn resident_of(snapshot: &srui_process_explorer::source::ProcessSnapshot) -> Vec<Observed<u64>> {
    snapshot
        .records
        .iter()
        .map(|record| record.resident.clone())
        .collect()
}

/// PX-005: a resident page count — `statm`'s `resident` field since PX-005-G01 —
/// becomes an exact byte count through the page size the scanned mount itself
/// reports, and reaches the row as IEC text.
#[test]
fn resident_memory_is_published_from_pages_and_the_mounts_own_page_size() {
    let fixture = ProcFixture::new();
    fixture
        .identity(
            "fixture-host",
            "11111111-2222-3333-4444-555555555555",
            "pid:[4026531836]",
        )
        .resident(1, b"systemd", 7, 1)
        .resident(2, b"kernel-thread", 9, 0)
        .resident(3, b"builder", 11, 1_500_000);
    let snapshot = fixture.source().snapshot();
    assert_eq!(snapshot.completeness, Completeness::Complete);
    assert_eq!(
        resident_of(&snapshot),
        vec![
            Observed::Known(FIXTURE_PAGE_SIZE),
            // A process with no resident pages is a known zero, not a gap.
            Observed::Known(0),
            Observed::Known(1_500_000 * FIXTURE_PAGE_SIZE),
        ]
    );

    // The published text names the multiple it is in, and the byte count behind
    // it is the exact product — 12,288,000,000 bytes is 11.4 GiB, truncated
    // rather than rounded up to 11.5.
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut fixture.source()).unwrap();
    assert_eq!(
        resident_cells(&session),
        vec!["8.0 KiB".to_string(), "0 B".into(), "11.4 GiB".into()]
    );
    assert_eq!(1_500_000 * FIXTURE_PAGE_SIZE, 12_288_000_000);

    // The same page counts under a different page size are different byte
    // counts: the unit is the mount's, never this machine's.
    let narrower = ProcFixture::new();
    narrower
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .page_size(4096)
        .resident(1, b"systemd", 7, 1)
        .resident(3, b"builder", 11, 1_500_000);
    assert_eq!(
        resident_of(&narrower.source().snapshot()),
        vec![Observed::Known(4096), Observed::Known(6_144_000_000)]
    );
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut narrower.source()).unwrap();
    assert_eq!(
        resident_cells(&session),
        vec!["4.0 KiB".to_string(), "5.7 GiB".into()]
    );
}

/// PX-005-G01: resident memory is `statm`'s `resident` field, never `stat`'s
/// field 24. Every fixture `stat` carries another count there
/// ([`STAT_RSS_DECOY`]), so this test and every resident assertion in this suite
/// fail if the scan reads `stat` for it again — and whatever `stat` holds in
/// field 24, even nothing at all, changes nothing.
#[test]
fn resident_memory_is_statms_resident_field_and_never_stats_field_24() {
    // A `stat` line that ends before field 24 exists at all.
    let mut truncated = b"12 (short) S".to_vec();
    for filler in 1..=18 {
        truncated.extend_from_slice(format!(" {filler}").as_bytes());
    }
    truncated.extend_from_slice(b" 55\n");

    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(9, b"decoyed", 5, 3)
        // `rss` is a signed long in the kernel's own format string, and neither
        // of these is a page count; neither is read.
        .stat_rss(10, b"negative", 5, "-1")
        .statm(10, &statm_line(5))
        .stat_rss(11, b"words", 5, "many")
        .statm(11, &statm_line(6))
        .raw(12, &truncated)
        .statm(12, &statm_line(7));
    let snapshot = fixture.source().snapshot();
    assert_eq!(snapshot.completeness, Completeness::Complete);
    assert_eq!(
        resident_of(&snapshot),
        [3, 5, 6, 7]
            .map(|pages| Observed::Known(pages * FIXTURE_PAGE_SIZE))
            .to_vec()
    );
    assert_eq!(
        snapshot
            .records
            .iter()
            .map(|record| record.key.creation.clone())
            .collect::<Vec<_>>(),
        [5, 5, 5, 55].map(CreationToken::LinuxBootTicks).to_vec()
    );
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut fixture.source()).unwrap();
    assert_eq!(
        resident_cells(&session),
        vec!["24.0 KiB", "40.0 KiB", "48.0 KiB", "56.0 KiB"]
    );
}

/// PX-005-G01: a `statm` that is not exactly the kernel's line is an unread
/// metric of a published record — never a zero, never a partial read, and
/// never a reason to fall back to `stat`'s field 24.
#[test]
fn a_statm_line_that_is_not_the_kernels_is_unavailable_rather_than_zero() {
    let mut oversized = statm_line(3);
    oversized.pop();
    oversized.extend(std::iter::repeat_n(b' ', MAX_FILE_BYTES as usize));
    oversized.push(b'\n');
    let malformed: Vec<(&str, Vec<u8>)> = vec![
        ("six fields", b"4099 3 1 8 0 88\n".to_vec()),
        ("eight fields", b"4099 3 1 8 0 88 0 0\n".to_vec()),
        ("negative", b"4099 -3 1 8 0 88 0\n".to_vec()),
        ("signed", b"4099 +3 1 8 0 88 0\n".to_vec()),
        ("not a number", b"4099 many 1 8 0 88 0\n".to_vec()),
        (
            "past u64",
            b"4099 18446744073709551616 1 8 0 88 0\n".to_vec(),
        ),
        ("doubled space", b"4099  3 1 8 0 88 0\n".to_vec()),
        ("no newline", b"4099 3 1 8 0 88 0".to_vec()),
        ("empty", Vec::new()),
        ("past the read bound", oversized),
    ];
    let fixture = ProcFixture::new();
    fixture.identity("fixture-host", "boot-a", "pid:[4026531836]");
    for (pid, (_, statm)) in (20u32..).zip(&malformed) {
        fixture.process(pid, b"malformed", 500).statm(pid, statm);
    }
    let snapshot = fixture.source().snapshot();
    // Every record is still published, and the list is still authoritative: an
    // unreadable metric is not an unreadable record.
    assert_eq!(snapshot.records.len(), malformed.len());
    assert_eq!(snapshot.completeness, Completeness::Complete);
    for (record, (label, _)) in snapshot.records.iter().zip(&malformed) {
        assert_eq!(
            record.resident,
            Observed::Missing(MissingReason::Unavailable),
            "{label}"
        );
        assert_eq!(record.key.creation, CreationToken::LinuxBootTicks(500));
    }
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut fixture.source()).unwrap();
    assert_eq!(
        resident_cells(&session),
        vec!["Unavailable"; malformed.len()]
    );
    // One field of a record is not a degraded record list.
    assert_eq!(
        published_status(fixture.source().status_text(), &snapshot),
        fixture.source().status_text()
    );
}

/// A monotonic clock that, the first time the collector reads it, changes the
/// fixture tree. The collector reads its clock once per record, right after that
/// record's `stat` read returns and before its `statm` read, so the change lands
/// exactly between a record's two reads (PX-005-G01).
struct BetweenReads(Mutex<Option<Box<dyn FnOnce() + Send>>>);

impl BetweenReads {
    fn new(change: impl FnOnce() + Send + 'static) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Some(Box::new(change)))))
    }

    fn fired(&self) -> bool {
        self.0.lock().unwrap().is_none()
    }
}

impl std::fmt::Debug for BetweenReads {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("BetweenReads")
    }
}

impl MonotonicClock for BetweenReads {
    fn now(&self) -> Duration {
        if let Some(change) = self.0.lock().unwrap().take() {
            change();
        }
        Duration::from_secs(1)
    }
}

/// PX-005-G01: a process that ends between its `stat` and its `statm` read no
/// longer exists at sample time. It is counted as vanished exactly like one whose
/// `stat` was already gone: not published with half a sample, not an unreadable
/// record, and no counter baseline is kept for it. Here it ends as a kernel ends
/// it, with its whole directory gone between the two reads.
#[test]
fn a_process_that_ends_between_its_stat_and_statm_reads_has_vanished() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(4343, b"exiting", 500, 9);
    let clock = fixture.ended_between_reads(4343);
    let mut source = fixture.source().with_clock(clock.clone());
    let snapshot = source.snapshot();
    assert!(clock.fired(), "the record's stat was read");
    assert!(snapshot.records.is_empty());
    assert_eq!(snapshot.vanished, 1);
    assert_eq!(snapshot.completeness, Completeness::Complete);
    assert!(snapshot.completeness.issues().is_empty());
    assert_eq!(
        published_status(LIVE_STATUS_TEXT, &snapshot),
        LIVE_STATUS_TEXT
    );
    assert_eq!(
        source.cpu_baselines(),
        0,
        "no counter baseline is kept for a process that ended"
    );
}

/// PX-005-G01 review round 1 (W1): a record whose `stat` reads but whose `statm`
/// does not exist — which no kernel produces, but a tree given to `with_root`
/// can — has not ended. It is published with its resident memory unread and the
/// list stays authoritative, instead of three readable processes vanishing into
/// an empty, complete result.
#[test]
fn a_record_whose_stat_reads_but_whose_statm_is_missing_is_published_unread() {
    let fixture = ProcFixture::new();
    fixture.identity("fixture-host", "boot-a", "pid:[4026531836]");
    for pid in [1u32, 2, 3] {
        fixture.process(pid, b"p", 10);
        fs::remove_file(fixture.0.join(pid.to_string()).join("statm")).unwrap();
    }
    let snapshot = fixture.source().snapshot();
    assert_eq!(snapshot.records.len(), 3);
    assert_eq!(snapshot.vanished, 0);
    assert_eq!(snapshot.completeness, Completeness::Complete);
    assert_eq!(
        resident_of(&snapshot),
        vec![Observed::Missing(MissingReason::Unavailable); 3]
    );
}

/// Every test of this binary that starts a process takes this first, so no
/// two run at once (PX-055 verification round 2, G3). A live test that tags
/// the test process and its descendants sees only its own workers then,
/// never another test's workers ending beside them, and the tags status's
/// three newest historical tags are this test's own. Poisoning is ignored:
/// a failed test must not fail the others.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes [`ONE_AT_A_TIME`] for the rest of the calling test.
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Makes a FIFO at `path` with the system's `mkfifo`, which `std` lacks.
fn mkfifo(path: &std::path::Path) {
    let _one_at_a_time = one_at_a_time();
    let output = std::process::Command::new("mkfifo")
        .arg(path)
        .output()
        .expect("mkfifo runs");
    assert!(
        output.status.success(),
        "mkfifo {}: {output:?}",
        path.display()
    );
}

/// One scan of `root` on another thread, waited for a bounded time. A scan that
/// blocks — in `open(2)` on `fifo`, waiting for a writer — fails the test rather
/// than hanging the suite: the FIFO is opened for writing to release the scan,
/// and the test panics (PX-005-G01 review round 1, W2).
fn scan_within(root: PathBuf, fifo: PathBuf) -> srui_process_explorer::source::ProcessSnapshot {
    let (sender, receiver) = std::sync::mpsc::channel();
    let scan = std::thread::spawn(move || {
        let _ = sender.send(ProcFsSource::with_root(&root).snapshot());
    });
    match receiver.recv_timeout(Duration::from_secs(10)) {
        Ok(snapshot) => {
            scan.join().unwrap();
            snapshot
        }
        Err(_) => {
            drop(fs::OpenOptions::new().write(true).open(&fifo));
            let _ = scan.join();
            panic!("the scan blocked in open(2) on the FIFO {}", fifo.display());
        }
    }
}

/// PX-005-G01 review round 1 (W2): a scanned root that is a FIFO is refused at
/// once — an unreadable root and an incomplete scan, as before this ticket —
/// never a scan waiting in `open(2)` for a writer that does not come.
#[test]
fn a_root_that_is_a_fifo_is_refused_without_blocking_the_scan() {
    let fixture = ProcFixture::new();
    let fifo = fixture.0.join("root");
    mkfifo(&fifo);
    let snapshot = scan_within(fifo.clone(), fifo);
    assert!(snapshot.records.is_empty());
    assert!(!snapshot.completeness.is_complete());
    assert!(snapshot
        .completeness
        .issues()
        .iter()
        .any(|issue| issue.scope == IssueScope::Root));
}

/// PX-005-G01 review round 1 (W2): a record entry that is a FIFO is one
/// unreadable record, as before this ticket, and never a scan stalled opening it.
#[test]
fn a_record_entry_that_is_a_fifo_is_skipped_without_blocking_the_scan() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(1, b"init", 10, 7);
    let fifo = fixture.0.join("2");
    mkfifo(&fifo);
    let snapshot = scan_within(fixture.0.clone(), fifo);
    assert_eq!(
        resident_of(&snapshot),
        vec![Observed::Known(7 * FIXTURE_PAGE_SIZE)]
    );
    assert_eq!(snapshot.completeness.skipped(), 1);
    assert_eq!(
        snapshot
            .completeness
            .issues()
            .iter()
            .find(|issue| issue.scope == IssueScope::Process(2))
            .map(|issue| issue.reason),
        Some(MissingReason::Unavailable)
    );
}

/// PX-005-G01: a `statm` this scan may not read is that one field refused —
/// published as `Denied`, never as zero — beside an intact, published record,
/// and the record list stays authoritative.
#[test]
fn a_refused_statm_is_published_as_denied_and_the_record_is_kept() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(1, b"systemd", 7, 2)
        .resident(4242, b"guarded", 500, 9)
        .statm_denied(4242);
    let snapshot = fixture.source().snapshot();
    assert_eq!(
        resident_of(&snapshot),
        vec![
            Observed::Known(2 * FIXTURE_PAGE_SIZE),
            Observed::Missing(MissingReason::Denied),
        ]
    );
    assert_eq!(snapshot.records[1].display_name.as_str(), "guarded");
    assert_eq!(
        snapshot.records[1].key.creation,
        CreationToken::LinuxBootTicks(500)
    );
    assert_eq!(snapshot.completeness, Completeness::Complete);
    assert_eq!(snapshot.vanished, 0);
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut fixture.source()).unwrap();
    assert_eq!(
        resident_cells(&session),
        vec!["16.0 KiB".to_string(), "Denied".into()]
    );
    // The record's own reason is the one published, even beside a mount that
    // cannot state its page size for a reason of its own.
    fixture.auxv(&auxv(&[(AT_NULL, 0)]));
    assert_eq!(
        resident_of(&fixture.source().snapshot()),
        vec![
            Observed::Missing(MissingReason::Unavailable),
            Observed::Missing(MissingReason::Denied),
        ]
    );
}

/// PX-005-G01: a task with no address space — a kernel thread, or a zombie that
/// has exited and is not yet reaped — has the kernel's `0 0 0 0 0 0 0` as its
/// `statm` and 0 in `stat` field 24. PX-005 published it as a known zero, `0 B`,
/// and reading `statm` keeps exactly that.
#[test]
fn a_task_with_no_address_space_keeps_its_known_zero() {
    // The state is the field after `comm`: `Z` for a zombie.
    let zombie = String::from_utf8(stat_line_with_rss(4444, b"defunct", 600, "0"))
        .unwrap()
        .replacen(") S", ") Z", 1);
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .stat_rss(2, b"kthreadd", 3, "0")
        .statm(2, b"0 0 0 0 0 0 0\n")
        .raw(4444, zombie.as_bytes())
        .statm(4444, b"0 0 0 0 0 0 0\n");
    let snapshot = fixture.source().snapshot();
    assert_eq!(resident_of(&snapshot), vec![Observed::Known(0); 2]);
    assert_eq!(snapshot.completeness, Completeness::Complete);
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut fixture.source()).unwrap();
    assert_eq!(resident_cells(&session), vec!["0 B"; 2]);
}

/// PX-005-G01: a record's `statm` is read from the very directory its `stat` was
/// read from. Here the PID is reused between the two reads — the first instance
/// is reaped and a newcomer takes its number — and the resident memory published
/// for the instance `stat` identified is still its own, never the newcomer's.
///
/// Linux only: the guarantee is a directory handle reached again through the
/// reader's own `/proc/self/fd/<n>`, which no other system this builds on has.
/// Elsewhere records are read by name, and there is no live process filesystem
/// whose PIDs could be reused.
#[cfg(target_os = "linux")]
#[test]
fn statm_is_read_from_the_directory_its_stat_was_read_from() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(700, b"first", 10_000, 3);
    let root = fixture.0.clone();
    let clock = BetweenReads::new(move || {
        fs::rename(root.join("700"), root.join("reaped-700")).unwrap();
        fs::create_dir(root.join("700")).unwrap();
        fs::write(root.join("700/stat"), stat_line(700, b"newcomer", 10_500)).unwrap();
        fs::write(root.join("700/statm"), statm_line(5)).unwrap();
    });
    let snapshot = fixture.source().with_clock(clock.clone()).snapshot();
    assert!(clock.fired(), "the first instance's stat was read");
    let first = snapshot
        .records
        .iter()
        .find(|record| record.key.creation == CreationToken::LinuxBootTicks(10_000))
        .expect("the instance whose stat was read is published");
    assert_eq!(first.display_name.as_str(), "first");
    assert_eq!(
        first.resident,
        Observed::Known(3 * FIXTURE_PAGE_SIZE),
        "the newcomer's statm was attributed to the instance stat identified"
    );
    // The next scan reads the newcomer as what it is: another instance, with
    // its own memory.
    let later = fixture.source().snapshot();
    assert_eq!(later.records.len(), 1);
    assert_eq!(
        later.records[0].key.creation,
        CreationToken::LinuxBootTicks(10_500)
    );
    assert_eq!(
        later.records[0].resident,
        Observed::Known(5 * FIXTURE_PAGE_SIZE)
    );
}

/// PX-005-G01 review round 2 (R2-W1, the reviewer's P4): an instance that ends
/// between its `stat` and `statm` reads has ended, even when a newcomer already
/// holds its PID by the time the exit is confirmed. Read by name, the record's
/// path then holds the newcomer's `stat`, with another start time: that confirms
/// the exit instead of keeping the ended instance published with an unread field.
///
/// Not on Linux, where a fixture's directory is pinned and every later read goes
/// to the directory that was opened, as
/// `statm_is_read_from_the_directory_its_stat_was_read_from` shows; there the
/// decision itself is covered by
/// `procfs::tests::a_re_read_stat_confirms_an_exit_by_instance_not_by_pid`.
#[cfg(not(target_os = "linux"))]
#[test]
fn an_exit_confirmed_by_name_is_not_undone_by_a_newcomer_under_the_same_pid() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(700, b"first", 10_000, 3);
    let root = fixture.0.clone();
    let clock = BetweenReads::new(move || {
        fs::rename(root.join("700"), root.join("reaped-700")).unwrap();
        fs::create_dir(root.join("700")).unwrap();
        fs::write(root.join("700/stat"), stat_line(700, b"newcomer", 10_500)).unwrap();
    });
    let snapshot = fixture.source().with_clock(clock.clone()).snapshot();
    assert!(clock.fired(), "the first instance's stat was read");
    assert!(
        snapshot
            .records
            .iter()
            .all(|record| record.key.creation != CreationToken::LinuxBootTicks(10_000)),
        "the ended first instance was published as alive: {:?}",
        snapshot.records
    );
    assert_eq!(snapshot.vanished, 1);
    assert_eq!(snapshot.completeness, Completeness::Complete);
}

/// PX-012: a record's owner is the effective UID on its `status`'s `Uid:`
/// line. A record whose `status` is missing, refused or not the kernel's is
/// still published, with its owner unread — never UID 0 — and the scan stays
/// complete; a real UID 0 is published as UID 0.
#[test]
fn the_owner_is_the_effective_uid_of_status_and_an_unread_one_is_never_uid_zero() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(700, b"setuid", 10)
        .owned(700, 1000, 2000)
        .process(701, b"nostatus", 11)
        .process(702, b"refused", 12)
        .owned(702, 1000, 1000)
        .process(703, b"malformed", 13)
        .status(703, b"Name:\tx\nUid:\t1000\n")
        .process(704, b"root", 14)
        .owned(704, 0, 0);
    let refused = fixture.0.join("702/status");
    fs::set_permissions(&refused, fs::Permissions::from_mode(0o000)).unwrap();
    let snapshot = fixture.source().snapshot();
    fs::set_permissions(&refused, fs::Permissions::from_mode(0o600)).unwrap();
    let owners: Vec<(Observed<u32>, Observed<u32>)> = snapshot
        .records
        .iter()
        .map(|record| (record.key.pid.clone(), record.owner.clone()))
        .collect();
    assert_eq!(
        owners,
        vec![
            (Observed::Known(700), Observed::Known(2000)),
            (
                Observed::Known(701),
                Observed::Missing(MissingReason::Unavailable)
            ),
            (
                Observed::Known(702),
                Observed::Missing(MissingReason::Denied)
            ),
            (
                Observed::Known(703),
                Observed::Missing(MissingReason::Unavailable)
            ),
            (Observed::Known(704), Observed::Known(0)),
        ]
    );
    assert_eq!(snapshot.completeness, Completeness::Complete);
    // A tree that is not this host names no account and no daemon.
    let accounts = fixture.source().accounts();
    assert!(accounts.lookup.is_none());
    assert_eq!(
        accounts.current,
        Observed::Missing(MissingReason::Unavailable)
    );
}

/// PX-012: the owner, like `statm`, is read through the directory `stat` was
/// read from, so a PID reused between the two reads cannot lend its owner to
/// the instance `stat` identified (PX-005-G01's pinned handle).
#[cfg(target_os = "linux")]
#[test]
fn status_is_read_from_the_directory_its_stat_was_read_from() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(700, b"first", 10_000, 3)
        .owned(700, 1000, 1000);
    let root = fixture.0.clone();
    let clock = BetweenReads::new(move || {
        fs::rename(root.join("700"), root.join("reaped-700")).unwrap();
        fs::create_dir(root.join("700")).unwrap();
        fs::write(root.join("700/stat"), stat_line(700, b"newcomer", 10_500)).unwrap();
        fs::write(root.join("700/statm"), statm_line(5)).unwrap();
        fs::write(root.join("700/status"), status_lines(0, 0)).unwrap();
    });
    let snapshot = fixture.source().with_clock(clock.clone()).snapshot();
    assert!(clock.fired(), "the first instance's stat was read");
    let first = snapshot
        .records
        .iter()
        .find(|record| record.key.creation == CreationToken::LinuxBootTicks(10_000))
        .expect("the instance whose stat was read is published");
    assert_eq!(
        first.owner,
        Observed::Known(1000),
        "the newcomer's owner was attributed to the instance stat identified"
    );
    let later = fixture.source().snapshot();
    assert_eq!(later.records[0].owner, Observed::Known(0));
}

/// A record whose directory this scan may not open — what `hidepid=1` does to
/// another user's processes — is skipped as denied, exactly as a refused `stat`
/// is, whether its directory is pinned or its files are opened by name.
#[test]
fn a_record_whose_directory_is_refused_is_skipped_as_denied() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(1, b"systemd", 7)
        .process(4242, b"hidden", 500);
    let directory = fixture.0.join("4242");
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o000)).unwrap();
    let snapshot = fixture.source().snapshot();
    // Restored before any assertion, so the fixture can always be removed.
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.vanished, 0);
    assert_eq!(snapshot.completeness.skipped(), 1);
    assert_eq!(
        snapshot
            .completeness
            .issues()
            .iter()
            .find(|issue| issue.scope == IssueScope::Process(4242))
            .map(|issue| issue.reason),
        Some(MissingReason::Denied)
    );
}

/// A mount that cannot state its page size cannot state a byte count either, and
/// says so in every row rather than publishing zeros or this machine's page size.
#[test]
fn a_mount_that_cannot_state_its_page_size_publishes_no_resident_value() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        // A vector that never mentions AT_PAGESZ.
        ("no page-size entry", auxv(&[(31, 4096), (AT_NULL, 0)])),
        // Terminated first: nothing after AT_NULL is defined, so a page size
        // written past the terminator is not an answer.
        (
            "after the terminator",
            auxv(&[(AT_NULL, 0), (AT_PAGESZ, 4096)]),
        ),
        (
            "not a power of two",
            auxv(&[(AT_PAGESZ, 5000), (AT_NULL, 0)]),
        ),
        ("zero", auxv(&[(AT_PAGESZ, 0), (AT_NULL, 0)])),
        ("too small", auxv(&[(AT_PAGESZ, 256), (AT_NULL, 0)])),
        (
            "implausibly large",
            auxv(&[(AT_PAGESZ, 1 << 31), (AT_NULL, 0)]),
        ),
        // Half a word is not a value.
        ("a partial word", vec![0xff, 0x01, 0x02]),
        ("empty", Vec::new()),
    ];
    for (label, bytes) in cases {
        let fixture = ProcFixture::new();
        fixture
            .identity("fixture-host", "boot-a", "pid:[4026531836]")
            .auxv(&bytes)
            .resident(1, b"systemd", 7, 10);
        let snapshot = fixture.source().snapshot();
        assert_eq!(
            resident_of(&snapshot),
            vec![Observed::Missing(MissingReason::Unavailable)],
            "{label}"
        );
        // The record list is still authoritative: the page size says nothing
        // about which processes exist.
        assert_eq!(snapshot.completeness, Completeness::Complete, "{label}");
        let session = srui_sessiond::Session::mint();
        srui_process_explorer::initialize_from_source(&session, &mut fixture.source()).unwrap();
        assert_eq!(resident_cells(&session), vec!["Unavailable"], "{label}");
    }

    // No auxiliary vector at all: the file is simply absent.
    let absent = ProcFixture::new();
    absent
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(1, b"systemd", 7, 10);
    fs::remove_file(absent.0.join("self/auxv")).unwrap();
    assert_eq!(
        resident_of(&absent.source().snapshot()),
        vec![Observed::Missing(MissingReason::Unavailable)]
    );

    // Present but unreadable: the reason a value is missing is reported, not
    // flattened into "unavailable".
    let denied = ProcFixture::new();
    denied
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(1, b"systemd", 7, 10);
    let path = denied.0.join("self/auxv");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let snapshot = denied.source().snapshot();
    assert_eq!(
        resident_of(&snapshot),
        vec![Observed::Missing(MissingReason::Denied)]
    );
    assert_eq!(snapshot.completeness, Completeness::Complete);
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut denied.source()).unwrap();
    assert_eq!(resident_cells(&session), vec!["Denied"]);
}

/// A page count that cannot be converted is reported unread, never wrapped into
/// a small confident number.
#[test]
fn a_page_count_too_large_to_convert_is_unavailable_rather_than_wrapped() {
    assert!(u64::MAX.checked_mul(FIXTURE_PAGE_SIZE).is_none());
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .resident(1, b"absurd", 7, u64::MAX)
        // One page past what the conversion can represent.
        .resident(2, b"absurd", 8, u64::MAX / FIXTURE_PAGE_SIZE + 1)
        // The largest count that still converts.
        .resident(3, b"largest", 9, u64::MAX / FIXTURE_PAGE_SIZE);
    let snapshot = fixture.source().snapshot();
    assert_eq!(
        resident_of(&snapshot),
        vec![
            Observed::Missing(MissingReason::Unavailable),
            Observed::Missing(MissingReason::Unavailable),
            Observed::Known((u64::MAX / FIXTURE_PAGE_SIZE) * FIXTURE_PAGE_SIZE),
        ]
    );
    assert_eq!(snapshot.completeness, Completeness::Complete);
}

/// A monotonic clock this suite sets by hand (PX-006).
///
/// The collector measures every CPU interval on its injected clock and nothing
/// else, so each interval below is exactly the one a test states — including
/// the zero and backwards intervals a real monotonic clock never produces —
/// however long the scan really took on the wall clock.
#[derive(Debug, Default)]
struct ManualClock(Mutex<Duration>);

impl ManualClock {
    fn set(&self, seconds: u64) {
        *self.0.lock().unwrap() = Duration::from_secs(seconds);
    }
}

impl MonotonicClock for ManualClock {
    fn now(&self) -> Duration {
        *self.0.lock().unwrap()
    }
}

/// A wall clock that always says the same time: a fixture's sample time is a
/// fact of the test (PX-007).
#[derive(Debug)]
struct FixedWallClock(SystemTime);

impl WallClock for FixedWallClock {
    fn now(&self) -> SystemTime {
        self.0
    }
}

/// The sample time fixture sources state: 2027-01-15 08:00:00 UTC.
fn fixture_sample_time() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

/// A persistent collector over `fixture`, measuring on a clock the test owns.
fn clocked(fixture: &ProcFixture) -> (ProcFsSource, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::default());
    let source = fixture.source().with_clock(clock.clone());
    (source, clock)
}

/// The CPU usage of every record a scan published, in scan order.
fn cpu_of(snapshot: &srui_process_explorer::source::ProcessSnapshot) -> Vec<CpuUsage> {
    snapshot.records.iter().map(|record| record.cpu).collect()
}

/// The CPU cell of every published row, in model order.
fn cpu_cells(session: &srui_sessiond::Session) -> Vec<String> {
    session.with_store(|store| {
        store
            .get_model(srui_process_explorer::MODEL)
            .expect("the shell publishes one collection")
            .items
            .values()
            .map(|item| {
                let srui_sdk::Value::List(cells) = &item.value else {
                    panic!("expected table cells, got {:?}", item.value)
                };
                let srui_sdk::Value::String(text) = &cells[3] else {
                    panic!("a metric cell is published as text, got {:?}", cells[3])
                };
                text.clone()
            })
            .collect()
    })
}

fn measured(ticks: u64, seconds: u64) -> CpuUsage {
    CpuUsage::Measured(CpuInterval {
        ticks,
        ticks_per_second: 100,
        elapsed: Duration::from_secs(seconds),
    })
}

/// PX-006: deterministic counters give the expected single-CPU and multicore
/// percentages, over the injected monotonic interval and never the wall clock.
#[test]
fn cpu_usage_is_counter_ticks_over_the_injected_monotonic_interval() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"single", 500, "100", "50")
        .cpu(20, b"threads", 600, "1000", "0")
        .cpu(30, b"idle", 700, "5", "5");
    let (mut source, clock) = clocked(&fixture);
    clock.set(1_000);
    let first = source.snapshot();
    // Nothing to subtract yet: every first sample is visibly warming up, and
    // none of them is a zero.
    assert_eq!(cpu_of(&first), vec![CpuUsage::WarmingUp; 3]);
    assert_eq!(first.completeness, Completeness::Complete);

    // One CPU half used (user and system time both count), four and a half
    // CPUs fully used by one multithreaded process, and a process that ran not
    // at all — across two seconds of the injected monotonic clock.
    fixture
        .cpu(10, b"single", 500, "170", "80")
        .cpu(20, b"threads", 600, "1900", "0");
    clock.set(1_002);
    let second = source.snapshot();
    assert_eq!(
        cpu_of(&second),
        vec![measured(100, 2), measured(900, 2), measured(0, 2)]
    );
    let cells: Vec<String> = second
        .records
        .iter()
        .map(|record| srui_process_explorer::metric::cpu_cell(&record.cpu))
        .collect();
    assert_eq!(cells, vec!["50.0%", "450.0%", "0.0%"]);
    // The wall clock moved by far less than the two seconds divided by: the
    // sample time is a wall-clock stamp and never reaches the divisor, so a
    // wall-clock jump of any size cannot stretch or shrink an interval.
    let wall = second
        .sampled_at
        .0
        .duration_since(first.sampled_at.0)
        .unwrap_or_default();
    assert!(wall < Duration::from_secs(1), "{wall:?}");
}

/// A monotonic clock that advances one second on every reading: a stand-in for
/// a scan whose records are read one after another, each read taking time.
#[derive(Debug, Default)]
struct SteppingClock(Mutex<u64>);

impl MonotonicClock for SteppingClock {
    fn now(&self) -> Duration {
        let mut seconds = self.0.lock().unwrap();
        *seconds += 1;
        Duration::from_secs(*seconds)
    }
}

/// PX-006 review round 1 (B1): each record's interval is its *own* read-to-read
/// interval, taken when its `stat` read returns — never one scan-start instant
/// stamped on every record. With one second passing per read, two records read
/// in each of two scans are each measured across the reads that separate their
/// own samples. Directory order is not fixed, so the assertion is on the sum:
/// read-to-read intervals total four seconds whatever the order (2 + 2, or 3 +
/// 1), while a per-scan instant would divide both by one second and publish
/// 200% for each single-threaded process.
#[test]
fn each_record_is_measured_over_its_own_read_to_read_interval() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"a", 500, "0", "0")
        .cpu(20, b"b", 600, "0", "0");
    let clock = Arc::new(SteppingClock::default());
    let mut source = fixture.source().with_clock(clock.clone());
    assert_eq!(cpu_of(&source.snapshot()), vec![CpuUsage::WarmingUp; 2]);
    fixture
        .cpu(10, b"a", 500, "200", "0")
        .cpu(20, b"b", 600, "200", "0");
    let second = source.snapshot();
    let elapsed: Vec<Duration> = cpu_of(&second)
        .into_iter()
        .map(|usage| match usage {
            CpuUsage::Measured(interval) => {
                assert_eq!(interval.ticks, 200);
                interval.elapsed
            }
            other => panic!("a second sample is measured: {other:?}"),
        })
        .collect();
    assert_eq!(
        elapsed.iter().sum::<Duration>(),
        Duration::from_secs(4),
        "{elapsed:?}: each record must be measured read-to-read"
    );
    assert!(elapsed
        .iter()
        .all(|interval| *interval >= Duration::from_secs(1)));
    // The clock is read once per record read, and never for the scan as a whole.
    assert_eq!(*clock.0.lock().unwrap(), 4);
}

/// PX-006 review round 1 (W2): start ticks are numbered per PID namespace as
/// well as per boot. A namespace that comes back different discards every
/// baseline; one the scan merely could not read discards nothing.
#[test]
fn a_different_pid_namespace_discards_every_baseline_and_an_unreadable_one_does_not() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"worker", 500, "100", "0");
    let link = fixture.0.join("self/ns/pid");
    let (mut source, clock) = clocked(&fixture);
    clock.set(1);
    source.snapshot();
    fs::remove_file(&link).unwrap();
    fixture.cpu(10, b"worker", 500, "150", "0");
    clock.set(2);
    assert_eq!(cpu_of(&source.snapshot()), vec![measured(50, 1)]);
    std::os::unix::fs::symlink("pid:[4026531999]", &link).unwrap();
    fixture.cpu(10, b"worker", 500, "200", "0");
    clock.set(3);
    assert_eq!(cpu_of(&source.snapshot()), vec![CpuUsage::WarmingUp]);
}

/// PX-006: a reused PID with a new creation token is another process instance.
/// It warms up rather than inheriting — and subtracting — the counters of the
/// process it replaced, which would be a reset or a spike.
#[test]
fn a_replacement_under_a_reused_pid_warms_up_instead_of_inheriting_counters() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"worker", 500, "5000", "0");
    let (mut source, clock) = clocked(&fixture);
    clock.set(10);
    source.snapshot();
    // Same PID, same name, a later start time, and far fewer ticks.
    fixture.cpu(10, b"worker", 900, "7", "0");
    clock.set(11);
    let replaced = source.snapshot();
    assert_eq!(cpu_of(&replaced), vec![CpuUsage::WarmingUp]);
    assert_eq!(
        replaced.records[0].key.creation,
        CreationToken::LinuxBootTicks(900)
    );
    // And the new instance is then measured against its own first sample.
    fixture.cpu(10, b"worker", 900, "57", "0");
    clock.set(13);
    assert_eq!(cpu_of(&source.snapshot()), vec![measured(50, 2)]);
}

/// PX-006: a counter that went backwards for the same instance is a reset, not
/// a measurement — never a wrapped unsigned delta — and the next interval is
/// measured from the reset value.
#[test]
fn a_counter_that_goes_backwards_is_unavailable_and_then_measured_again() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"worker", 500, "300", "0");
    let (mut source, clock) = clocked(&fixture);
    clock.set(10);
    source.snapshot();
    fixture.cpu(10, b"worker", 500, "20", "0");
    clock.set(11);
    assert_eq!(
        cpu_of(&source.snapshot()),
        vec![CpuUsage::Missing(MissingReason::Unavailable)]
    );
    fixture.cpu(10, b"worker", 500, "120", "0");
    clock.set(12);
    assert_eq!(cpu_of(&source.snapshot()), vec![measured(100, 1)]);
}

/// PX-006: an interval that did not advance has no divisor, and one that ran
/// backwards has no meaning. Neither is published as a value or a spike.
#[test]
fn an_interval_that_does_not_advance_is_unavailable_and_never_a_spike() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"worker", 500, "0", "0");
    let (mut source, clock) = clocked(&fixture);
    clock.set(5);
    source.snapshot();
    // A hundred ticks in zero time would be an infinite percentage.
    fixture.cpu(10, b"worker", 500, "100", "0");
    let unavailable = vec![CpuUsage::Missing(MissingReason::Unavailable)];
    assert_eq!(cpu_of(&source.snapshot()), unavailable);
    // The older baseline was kept, so the next interval spans both scans.
    fixture.cpu(10, b"worker", 500, "200", "0");
    clock.set(6);
    assert_eq!(cpu_of(&source.snapshot()), vec![measured(200, 1)]);
    // A clock reading earlier than the baseline: unavailable, then rebased.
    fixture.cpu(10, b"worker", 500, "300", "0");
    clock.set(4);
    assert_eq!(cpu_of(&source.snapshot()), unavailable);
    fixture.cpu(10, b"worker", 500, "350", "0");
    clock.set(5);
    assert_eq!(cpu_of(&source.snapshot()), vec![measured(50, 1)]);
}

/// PX-006: a mount that cannot state its tick rate publishes no CPU value on any
/// scan — not a warm-up that never ends, and never a zero — and the reason the
/// rate is missing is the one published.
#[test]
fn a_mount_that_cannot_state_its_tick_rate_publishes_no_cpu_value() {
    let fixture = ProcFixture::new();
    // `identity` states a page size and no tick rate.
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .cpu(10, b"worker", 500, "0", "0");
    let (mut source, clock) = clocked(&fixture);
    for (second, ticks) in [(1, "0"), (2, "100")] {
        fixture.cpu(10, b"worker", 500, ticks, "0");
        clock.set(second);
        let snapshot = source.snapshot();
        assert_eq!(
            cpu_of(&snapshot),
            vec![CpuUsage::Missing(MissingReason::Unavailable)]
        );
        assert_eq!(snapshot.completeness, Completeness::Complete);
    }
    for (second, implausible) in [(3, 0), (4, 1_000_001)] {
        fixture.clock_ticks(implausible);
        clock.set(second);
        assert_eq!(
            cpu_of(&source.snapshot()),
            vec![CpuUsage::Missing(MissingReason::Unavailable)],
            "{implausible} ticks per second"
        );
    }
    // Present but unreadable: the reason is reported, not flattened.
    fixture.clock_ticks(100);
    fs::set_permissions(
        fixture.0.join("self/auxv"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    clock.set(5);
    assert_eq!(
        cpu_of(&source.snapshot()),
        vec![CpuUsage::Missing(MissingReason::Denied)]
    );
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut source).unwrap();
    assert_eq!(cpu_cells(&session), vec!["Denied"]);
}

/// PX-006: an unparsable counter is an unread metric of a published record; the
/// record list stays authoritative and the next readable sample warms up.
#[test]
fn an_unreadable_cpu_counter_is_unavailable_and_the_record_is_still_published() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"worker", 500, "100", "0");
    let (mut source, clock) = clocked(&fixture);
    clock.set(1);
    source.snapshot();
    for (second, utime, stime) in [(2, "-4", "0"), (3, "100", "x")] {
        fixture.cpu(10, b"worker", 500, utime, stime);
        clock.set(second);
        let snapshot = source.snapshot();
        assert_eq!(
            cpu_of(&snapshot),
            vec![CpuUsage::Missing(MissingReason::Unavailable)]
        );
        assert_eq!(snapshot.completeness, Completeness::Complete);
        assert_eq!(snapshot.records[0].display_name.as_str(), "worker");
    }
    fixture.cpu(10, b"worker", 500, "150", "0");
    clock.set(4);
    assert_eq!(cpu_of(&source.snapshot()), vec![CpuUsage::WarmingUp]);
}

/// PX-006: start ticks are only comparable within one boot. A boot ID that
/// comes back different discards every baseline; one the scan merely could not
/// read is not a reboot and discards nothing.
#[test]
fn a_different_boot_discards_every_baseline_and_an_unreadable_one_does_not() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"worker", 500, "100", "0");
    let boot = fixture.0.join("sys/kernel/random/boot_id");
    let (mut source, clock) = clocked(&fixture);
    clock.set(1);
    source.snapshot();
    fs::remove_file(&boot).unwrap();
    fixture.cpu(10, b"worker", 500, "150", "0");
    clock.set(2);
    assert_eq!(cpu_of(&source.snapshot()), vec![measured(50, 1)]);
    fs::write(&boot, "boot-b\n").unwrap();
    fixture.cpu(10, b"worker", 500, "200", "0");
    clock.set(3);
    assert_eq!(cpu_of(&source.snapshot()), vec![CpuUsage::WarmingUp]);
}

/// PX-006: the collector keeps one baseline per record it last published, so a
/// process that ended is forgotten; a scan that could not list the root read no
/// counter and keeps every baseline for the next good scan.
#[test]
fn cpu_baselines_are_bounded_by_the_last_published_records() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"a", 500, "0", "0")
        .cpu(20, b"b", 600, "0", "0")
        .cpu(30, b"c", 700, "0", "0");
    let (mut source, clock) = clocked(&fixture);
    clock.set(1);
    source.snapshot();
    assert_eq!(source.cpu_baselines(), 3);
    fs::remove_dir_all(fixture.0.join("20")).unwrap();
    fs::remove_dir_all(fixture.0.join("30")).unwrap();
    clock.set(2);
    source.snapshot();
    assert_eq!(source.cpu_baselines(), 1);

    // Searchable but not listable: identity files still open by path, the
    // listing itself fails.
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o300)).unwrap();
    clock.set(3);
    let failed = source.snapshot();
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(failed.records.is_empty());
    assert!(!failed.completeness.is_complete());
    assert_eq!(
        source.cpu_baselines(),
        1,
        "a failed listing read no counter"
    );
    fixture.cpu(10, b"a", 500, "300", "0");
    clock.set(5);
    // Measured from the last scan that read the counter, across the failed one.
    assert_eq!(cpu_of(&source.snapshot()), vec![measured(300, 3)]);
}

/// PX-006 through the publication path: the first publication is visibly
/// warming up, the next refresh publishes the measured value in place, and an
/// idle process that stays idle publishes nothing further.
///
/// The sample time is fixed (PX-007): the freshness line publishes it, so on
/// the system clock two scans that straddled a second would publish a change
/// that has nothing to do with the CPU column this test watches.
#[test]
fn the_first_publication_is_warming_up_and_a_refresh_publishes_the_measured_value() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .cpu(10, b"worker", 500, "100", "0");
    let (source, clock) = clocked(&fixture);
    let mut source = source.with_wall_clock(Arc::new(FixedWallClock(fixture_sample_time())));
    clock.set(100);
    let session = srui_sessiond::Session::mint();
    let (mut view, _) = srui_process_explorer::start_from_source(&session, &mut source).unwrap();
    assert_eq!(cpu_cells(&session), vec!["Warming up"]);

    fixture.cpu(10, b"worker", 500, "125", "25");
    clock.set(101);
    let outcome = view.refresh(&session, &mut source).unwrap();
    assert_eq!((outcome.inserted, outcome.deleted), (0, 0));
    assert_eq!(outcome.updated, 1, "{outcome:?}");
    assert_eq!(cpu_cells(&session), vec!["50.0%"]);

    clock.set(102);
    let outcome = view.refresh(&session, &mut source).unwrap();
    assert_eq!(outcome.updated, 1, "{outcome:?}");
    assert_eq!(cpu_cells(&session), vec!["0.0%"]);
    let revision = session.current_revision();
    clock.set(103);
    let outcome = view.refresh(&session, &mut source).unwrap();
    assert_eq!(outcome.updated, 0, "{outcome:?}");
    assert_eq!(session.current_revision(), revision, "nothing changed");
}

/// A wall clock one second later at every reading: each scan stamps its own
/// sample time, so the freshness line can tell the last successful scan from a
/// later one that failed (PX-007).
#[derive(Debug, Default)]
struct TickingWallClock(Mutex<u64>);

impl WallClock for TickingWallClock {
    fn now(&self) -> SystemTime {
        let mut seconds = self.0.lock().unwrap();
        let now = fixture_sample_time() + Duration::from_secs(*seconds);
        *seconds += 1;
        now
    }
}

/// One property the client holds on summary node `node` (PX-007).
fn summary_property(
    session: &srui_sessiond::Session,
    node: srui_sdk::NodeId,
    property: srui_sdk::PropertyRef,
) -> Option<srui_sdk::Value> {
    session.with_store(|store| {
        store
            .get_node(node)
            .unwrap()
            .get_property(property)
            .cloned()
    })
}

/// The text the client holds on summary line `node` (PX-007).
fn summary_line(session: &srui_sessiond::Session, node: srui_sdk::NodeId) -> String {
    match summary_property(session, node, srui_sdk::TEXT) {
        Some(srui_sdk::Value::String(text)) => text,
        other => panic!("summary line {node:?} carries no text: {other:?}"),
    }
}

/// The role the client holds on summary line `node` (PX-007).
fn summary_role(session: &srui_sessiond::Session, node: srui_sdk::NodeId) -> srui_sdk::TextRole {
    match summary_property(session, node, srui_sdk::ROLE) {
        Some(srui_sdk::Value::EnumToken(token)) => {
            srui_sdk::TextRole::try_from(token).expect("a summary line's role is a text role")
        }
        other => panic!("summary line {node:?} carries no role: {other:?}"),
    }
}

/// PX-007: the system-wide figures come from the scanned root's own files, so a
/// fixture tree states its own and every figure is exact on any host.
#[test]
fn system_figures_are_read_through_the_scanned_root() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(10, b"worker", 500)
        .host();
    let mut source = fixture.source();
    let first = source.snapshot();
    assert_eq!(first.completeness, Completeness::Complete);
    assert_eq!(first.system.cpu, SystemCpu::WarmingUp);
    assert_eq!(
        first.system.memory,
        Ok(MemoryFigures {
            total: 16_000_000 * 1024,
            available: 12_000_000 * 1024,
        })
    );
    assert_eq!(
        first.system.swap,
        Ok(SwapFigures {
            total: 2_000_000 * 1024,
            free: 1_500_000 * 1024,
        })
    );
    assert_eq!(first.system.uptime, Ok(273_906));
    assert_eq!(
        first.system.load,
        Ok(LoadAverages {
            one: 52,
            five: 58,
            fifteen: 59,
        })
    );
    // A quarter of the next interval's ticks were busy, on four CPUs.
    fixture.stat_cpu(1_100, 3_300, 4);
    assert_eq!(
        source.snapshot().system.cpu,
        SystemCpu::Measured(SystemCpuInterval {
            busy: 100,
            total: 400,
            cpus: Some(4),
        })
    );
}

/// PX-007: each system file fails on its own, as one figure of a scan whose
/// record list stays complete: a refused file is denied, a missing one
/// unavailable, an unparsable one unusable, and the rest are still published.
#[test]
fn each_system_file_fails_on_its_own_and_never_degrades_the_record_list() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(10, b"worker", 500)
        .host()
        .system_file("loadavg", b"0.52 0.58\n");
    fs::set_permissions(fixture.0.join("meminfo"), fs::Permissions::from_mode(0o000)).unwrap();
    fs::remove_file(fixture.0.join("stat")).unwrap();
    let mut source = fixture.source();
    let snapshot = source.snapshot();
    assert_eq!(snapshot.completeness, Completeness::Complete);
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(
        snapshot.system.cpu,
        SystemCpu::Missing(FigureGap::Unread(MissingReason::Unavailable))
    );
    let denied = FigureGap::Unread(MissingReason::Denied);
    assert_eq!(snapshot.system.memory, Err(denied));
    assert_eq!(snapshot.system.swap, Err(denied));
    assert_eq!(snapshot.system.load, Err(FigureGap::Unusable));
    assert_eq!(snapshot.system.uptime, Ok(273_906));

    // Published: each missing figure says why in the warning role, the others
    // are figures, and the sample is still a successful one.
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut fixture.source()).unwrap();
    assert_eq!(
        summary_line(&session, summary::MEMORY_TEXT),
        "Memory: Denied (reading meminfo was refused)"
    );
    assert_eq!(
        summary_line(&session, summary::CPU_TEXT),
        "Overall CPU (100% = all logical CPUs): Unavailable (stat could not be read)"
    );
    assert_eq!(
        summary_line(&session, summary::LOAD_TEXT),
        "Load average (1, 5, 15 min): Unavailable (loadavg has no usable load averages)"
    );
    for node in [
        summary::MEMORY_TEXT,
        summary::SWAP_TEXT,
        summary::CPU_TEXT,
        summary::LOAD_TEXT,
    ] {
        assert_eq!(
            summary_role(&session, node),
            srui_sdk::TextRole::Warning,
            "{node:?}"
        );
    }
    assert_eq!(
        summary_line(&session, summary::UPTIME_TEXT),
        "Uptime: 3 days, 4 h 05 min"
    );
    assert_eq!(
        summary_role(&session, summary::UPTIME_TEXT),
        srui_sdk::TextRole::Body
    );
    assert!(summary_line(&session, summary::FRESHNESS_TEXT).starts_with("Last successful sample: "));
    for bar in [summary::CPU_BAR, summary::MEMORY_BAR, summary::SWAP_BAR] {
        assert_eq!(summary_property(&session, bar, srui_sdk::VALUE), None);
    }
}

/// PX-007: overall CPU through the collector — warming up first, then measured;
/// counters that went backwards or did not advance, or a different number of
/// CPUs, interrupt it rather than publish a zero or a spike; a `stat` that
/// cannot be read or used, and a different boot, discard the baseline, so the
/// figure is only ever measured between two consecutive successful reads
/// (review round 1, W1).
#[test]
fn overall_cpu_is_warming_up_then_measured_and_never_a_spike() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(10, b"worker", 500)
        .stat_cpu(1_000, 3_000, 4);
    let mut source = fixture.source();
    let measured = |busy, total, cpus| {
        SystemCpu::Measured(SystemCpuInterval {
            busy,
            total,
            cpus: Some(cpus),
        })
    };
    fn cpu(
        fixture: &ProcFixture,
        source: &mut ProcFsSource,
        busy: u64,
        idle: u64,
        cpus: usize,
    ) -> SystemCpu {
        fixture.stat_cpu(busy, idle, cpus);
        source.snapshot().system.cpu
    }
    let mut read = |busy, idle, cpus| cpu(&fixture, &mut source, busy, idle, cpus);
    assert_eq!(read(1_000, 3_000, 4), SystemCpu::WarmingUp, "first read");
    assert_eq!(read(1_100, 3_300, 4), measured(100, 400, 4));
    // Did not advance: no interval to divide by, and the next read is measured
    // from the same counters.
    assert_eq!(read(1_100, 3_300, 4), SystemCpu::Interrupted);
    assert_eq!(read(1_300, 3_500, 4), measured(200, 400, 4));
    // Went backwards: a reset, never a wrapped delta; measured again from it.
    assert_eq!(read(50, 3_600, 4), SystemCpu::Interrupted);
    assert_eq!(read(150, 3_900, 4), measured(100, 400, 4));
    // Counted over another number of CPUs: another denominator.
    assert_eq!(read(250, 4_200, 8), SystemCpu::Interrupted);
    assert_eq!(read(350, 4_500, 8), measured(100, 400, 8));

    // An unreadable `stat` discards the baseline: the next readable read warms
    // up rather than measuring across the failed one.
    fs::remove_file(fixture.0.join("stat")).unwrap();
    assert_eq!(
        source.snapshot().system.cpu,
        SystemCpu::Missing(FigureGap::Unread(MissingReason::Unavailable))
    );
    assert_eq!(
        cpu(&fixture, &mut source, 450, 4_800, 8),
        SystemCpu::WarmingUp
    );
    assert_eq!(
        cpu(&fixture, &mut source, 550, 5_100, 8),
        measured(100, 400, 8)
    );
    // So does a `stat` that holds no usable `cpu` line.
    fixture.system_file("stat", b"intr 0\nctxt 0\n");
    assert_eq!(
        source.snapshot().system.cpu,
        SystemCpu::Missing(FigureGap::Unusable)
    );
    assert_eq!(
        cpu(&fixture, &mut source, 650, 5_400, 8),
        SystemCpu::WarmingUp
    );
    assert_eq!(
        cpu(&fixture, &mut source, 750, 5_700, 8),
        measured(100, 400, 8)
    );
    // A different boot restarts the counters: warming up, not a reset.
    fs::write(fixture.0.join("sys/kernel/random/boot_id"), "boot-b\n").unwrap();
    assert_eq!(cpu(&fixture, &mut source, 10, 20, 8), SystemCpu::WarmingUp);
}

/// Review round 1 (W1): an outage that leaves `<root>/stat` unreadable — the
/// root neither listable nor searchable — discards the overall-CPU baseline. The
/// first readable read after it warms up, instead of publishing the average of
/// the whole outage as the current figure under a fresh sample time, and the
/// read after that measures only the interval between the two.
#[test]
fn an_outage_that_leaves_stat_unreadable_is_never_averaged_into_the_next_figure() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(10, b"worker", 500)
        .host();
    let mut source = fixture
        .source()
        .with_wall_clock(Arc::new(TickingWallClock::default()));
    let session = srui_sessiond::Session::mint();
    let (mut view, _) = srui_process_explorer::start_from_source(&session, &mut source).unwrap();
    // One measured interval: 100 of 400 ticks busy on four CPUs.
    fixture.stat_cpu(1_100, 3_300, 4);
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        summary_line(&session, summary::CPU_TEXT),
        "Overall CPU (100% = all 4 logical CPUs): 25.0%"
    );
    // The outage: the root can be neither listed nor searched, for five ticks.
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o000)).unwrap();
    let outcomes: Vec<_> = (0..5)
        .map(|_| view.refresh(&session, &mut source))
        .collect();
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(outcomes.iter().all(Result::is_ok), "{outcomes:?}");
    assert!(summary_line(&session, summary::FRESHNESS_TEXT).starts_with("Collector error: "));
    // An hour of four fully busy CPUs went by during the outage, and then the
    // most recent second was completely idle.
    let outage_busy = 4 * 100 * 3_600;
    fixture.stat_cpu(1_100 + outage_busy, 3_300 + 400, 4);
    view.refresh(&session, &mut source).unwrap();
    // Not the hour's 99.9%: nothing was read in between, so there is no
    // interval yet, and the line says so under the fresh sample's time.
    assert_eq!(
        summary_line(&session, summary::CPU_TEXT),
        "Overall CPU (100% = all logical CPUs): Warming up"
    );
    assert_eq!(
        summary_property(&session, summary::CPU_BAR, srui_sdk::VALUE),
        None
    );
    assert!(summary_line(&session, summary::FRESHNESS_TEXT)
        .starts_with("Last successful sample: 2027-01-15 08:00:07 UTC"));
    // The next read is measured from that one alone: the idle second.
    fixture.stat_cpu(1_100 + outage_busy, 3_300 + 800, 4);
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        summary_line(&session, summary::CPU_TEXT),
        "Overall CPU (100% = all 4 logical CPUs): 0.0%"
    );
}

/// Review round 1 (W1), the control: an outage that leaves `stat` readable — the
/// root searchable but not listable — still reads the counters on every tick, so
/// the figure after it is measured over the last interval only, between two
/// consecutive successful reads.
#[test]
fn an_outage_that_leaves_stat_readable_measures_only_the_last_interval() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(10, b"worker", 500)
        .host();
    let mut source = fixture.source();
    let session = srui_sessiond::Session::mint();
    let (mut view, _) = srui_process_explorer::start_from_source(&session, &mut source).unwrap();
    fixture.stat_cpu(1_100, 3_300, 4);
    view.refresh(&session, &mut source).unwrap();
    let outage_busy = 4 * 100 * 3_600;
    fixture.stat_cpu(1_100 + outage_busy, 3_300, 4);
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o300)).unwrap();
    let failed = view.refresh(&session, &mut source);
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(failed.is_ok(), "{failed:?}");
    assert!(summary_line(&session, summary::FRESHNESS_TEXT).starts_with("Collector error: "));
    fixture.stat_cpu(1_100 + outage_busy, 3_300 + 400, 4);
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        summary_line(&session, summary::CPU_TEXT),
        "Overall CPU (100% = all 4 logical CPUs): 0.0%"
    );
}

/// PX-007 through the publication path: a procfs sample is published as text
/// and bars; a scan whose process list cannot be read keeps every figure on
/// screen under a collector error that names the last successful sample's
/// time; and the next good scan replaces them, measured from the last read.
#[test]
fn a_collector_error_keeps_the_last_procfs_sample_on_screen_until_a_scan_replaces_it() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(10, b"worker", 500)
        .host();
    let mut source = fixture
        .source()
        .with_wall_clock(Arc::new(TickingWallClock::default()));
    let session = srui_sessiond::Session::mint();
    let (mut view, _) = srui_process_explorer::start_from_source(&session, &mut source).unwrap();
    let named = format!("source: procfs:{}", fixture.0.display());
    let healthy = [
        (
            summary::CPU_TEXT,
            "Overall CPU (100% = all logical CPUs): Warming up".to_string(),
        ),
        (
            summary::MEMORY_TEXT,
            "Memory: 3.8 GiB used of 15.2 GiB (25.0% of total)".to_string(),
        ),
        (
            summary::SWAP_TEXT,
            "Swap: 488.2 MiB used of 1.9 GiB (25.0% of total)".to_string(),
        ),
        (
            summary::LOAD_TEXT,
            "Load average (1, 5, 15 min): 0.52, 0.58, 0.59".to_string(),
        ),
        (
            summary::UPTIME_TEXT,
            "Uptime: 3 days, 4 h 05 min".to_string(),
        ),
        (
            summary::PROCESSES_TEXT,
            "Processes visible to this reader: 1 listed · complete scan · no srtop filter"
                .to_string(),
        ),
        (
            summary::FRESHNESS_TEXT,
            format!("Last successful sample: 2027-01-15 08:00:00 UTC (server clock) · {named}"),
        ),
    ];
    for (node, text) in &healthy {
        assert_eq!(&summary_line(&session, *node), text);
    }
    assert_eq!(
        summary_property(&session, summary::MEMORY_BAR, srui_sdk::VALUE),
        Some(srui_sdk::Value::Float64(0.25))
    );
    assert_eq!(
        summary_role(&session, summary::FRESHNESS_TEXT),
        srui_sdk::TextRole::Status
    );

    // Searchable but not listable: the process list fails, while the system
    // files, read by path, still could be. Nothing of this scan is published.
    fixture.stat_cpu(1_100, 3_300, 4);
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o300)).unwrap();
    let outcome = view.refresh(&session, &mut source).unwrap();
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!((outcome.deleted, outcome.retained), (0, 1));
    assert_eq!(
        summary_line(&session, summary::FRESHNESS_TEXT),
        format!(
            "Collector error: could not list processes (permission denied) · last successful \
             sample: 2027-01-15 08:00:00 UTC (server clock) · {named}"
        )
    );
    assert_eq!(
        summary_role(&session, summary::FRESHNESS_TEXT),
        srui_sdk::TextRole::Warning
    );
    for (node, text) in &healthy[..6] {
        assert_eq!(&summary_line(&session, *node), text, "kept, not replaced");
    }
    session.with_store(|store| {
        assert_eq!(store.node_count(), srui_process_explorer::SHELL_NODE_COUNT)
    });

    // Recovery: this scan's sample, at its own time, its CPU share measured
    // from the counters the failed scan read.
    fixture.stat_cpu(1_300, 3_500, 4);
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        summary_line(&session, summary::FRESHNESS_TEXT),
        format!("Last successful sample: 2027-01-15 08:00:02 UTC (server clock) · {named}")
    );
    assert_eq!(
        summary_role(&session, summary::FRESHNESS_TEXT),
        srui_sdk::TextRole::Status
    );
    assert_eq!(
        summary_line(&session, summary::CPU_TEXT),
        "Overall CPU (100% = all 4 logical CPUs): 50.0%"
    );
    assert_eq!(
        summary_property(&session, summary::CPU_BAR, srui_sdk::VALUE),
        Some(srui_sdk::Value::Float64(0.5))
    );
}

/// PX-007: a host with no swap space is published as such through the
/// collector, never as 0% of 0, and its bar is hidden with no value.
#[test]
fn a_host_without_swap_is_published_as_having_none() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(10, b"worker", 500)
        .host()
        .meminfo(8_000_000, 2_000_000, 0, 0);
    let mut source = fixture.source();
    assert_eq!(
        source.snapshot().system.swap,
        Ok(SwapFigures { total: 0, free: 0 })
    );
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut source).unwrap();
    assert_eq!(
        summary_line(&session, summary::SWAP_TEXT),
        "Swap: none configured"
    );
    assert_eq!(
        summary_property(&session, summary::SWAP_BAR, srui_sdk::VALUE),
        None
    );
    assert_eq!(
        summary_property(&session, summary::SWAP_BAR, srui_sdk::VISIBILITY),
        Some(srui_sdk::Value::from(srui_sdk::EnumToken::from(
            srui_sdk::Visibility::Hidden
        )))
    );
    assert_eq!(
        summary_line(&session, summary::MEMORY_TEXT),
        "Memory: 5.7 GiB used of 7.6 GiB (75.0% of total)"
    );
}

/// PX-007: where there is no process filesystem at all — every system but
/// Linux — the live source publishes a collector error and no figure.
#[cfg(not(target_os = "linux"))]
#[test]
fn a_live_source_without_a_process_filesystem_publishes_no_figure() {
    let session = srui_sessiond::Session::mint();
    srui_process_explorer::initialize_from_source(&session, &mut ProcFsSource::live()).unwrap();
    assert_eq!(
        summary_line(&session, summary::FRESHNESS_TEXT),
        "Collector error: could not list processes (unavailable) · no successful sample yet · \
         source: procfs:/proc"
    );
    assert_eq!(
        summary_role(&session, summary::FRESHNESS_TEXT),
        srui_sdk::TextRole::Warning
    );
    for (node, text) in [
        (
            summary::CPU_TEXT,
            "Overall CPU (100% = all logical CPUs): Not sampled",
        ),
        (summary::MEMORY_TEXT, "Memory: Not sampled"),
        (summary::SWAP_TEXT, "Swap: Not sampled"),
        (
            summary::PROCESSES_TEXT,
            "Processes visible to this reader: Not sampled",
        ),
    ] {
        assert_eq!(summary_line(&session, node), text);
    }
}

/// A `stat` line with `state` and `parent` written verbatim as fields 3 and
/// 4, and `ticks` as field 22 (PX-013).
fn stat_line_with_state(pid: u32, comm: &[u8], state: &str, parent: &str, ticks: u64) -> Vec<u8> {
    let mut line = format!("{pid} (").into_bytes();
    line.extend_from_slice(comm);
    line.extend_from_slice(format!(") {state} {parent}").as_bytes());
    // Fields 5 through 21.
    for filler in 5..=21 {
        line.extend_from_slice(format!(" {filler}").as_bytes());
    }
    line.extend_from_slice(format!(" {ticks} 4096 {STAT_RSS_DECOY} 0\n").as_bytes());
    line
}

/// PX-013: the state is field 3 and the parent field 4, located after the
/// last `)` like every other field, so a hostile name cannot shift them; a
/// field that is not exactly one printable character, or not a plain count
/// within `u32`, is unread, never guessed and never 0.
#[test]
fn the_state_and_parent_are_stat_fields_3_and_4_and_an_unusable_one_is_unread() {
    let hostile = parse_stat(7, &stat_line(7, b"x) Z 9 (y", 55)).unwrap();
    assert_eq!(
        hostile.state,
        Observed::Known(ProcessState::from_code(b'S').unwrap())
    );
    assert_eq!(hostile.parent, Observed::Known(1));
    assert_eq!(hostile.start_ticks, 55);
    let kernel = parse_stat(2, &stat_line_with_state(2, b"kthreadd", "S", "0", 9)).unwrap();
    assert_eq!(
        kernel.parent,
        Observed::Known(0),
        "PID 0 is the kernel's, and stays 0"
    );
    let unknown = parse_stat(2, &stat_line_with_state(2, b"odd", "Q", "1", 9)).unwrap();
    assert_eq!(
        unknown.state,
        Observed::Known(ProcessState::from_code(b'Q').unwrap())
    );
    for (state, parent) in [
        ("SS", "1"),
        ("\u{e9}", "1"),
        ("S", "-1"),
        ("S", "4294967296"),
        ("S", "1x"),
        ("S", "+1"),
    ] {
        let stat = parse_stat(3, &stat_line_with_state(3, b"w", state, parent, 9))
            .expect("the record is still identified by its start time");
        if state == "S" {
            assert_eq!(
                stat.parent,
                Observed::Missing(MissingReason::Unavailable),
                "parent {parent:?}"
            );
        } else {
            assert_eq!(
                stat.state,
                Observed::Missing(MissingReason::Unavailable),
                "state {state:?}"
            );
        }
        assert_eq!(stat.start_ticks, 9);
    }
}

/// PX-018: the scan publishes each record's parent PID and start time from
/// the same `stat` line it reads the record's identity from, and the process
/// tree attaches a child only to the one record of that generation holding
/// its parent PID that started no later: a parent PID now held by a newer
/// process is a reused PID and the child is a root that says so, and a parent
/// whose record could not be read is never guessed.
#[test]
fn the_tree_takes_each_parent_from_the_same_stat_read_and_never_a_reused_pid() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .host()
        .raw(1, &stat_line_with_state(1, b"init", "S", "0", 1))
        .raw(100, &stat_line_with_state(100, b"parent", "S", "1", 100))
        .raw(200, &stat_line_with_state(200, b"child", "S", "100", 200))
        .raw(300, &stat_line_with_state(300, b"older", "S", "400", 300))
        .raw(400, &stat_line_with_state(400, b"newer", "S", "1", 350))
        .denied(500)
        .raw(
            501,
            &stat_line_with_state(501, b"orphaned", "S", "500", 600),
        );
    let mut source = fixture.source();
    let snapshot = source.snapshot();
    let lineage = |pid: u32| {
        snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .map(|record| record.lineage.clone())
            .unwrap()
    };
    assert_eq!(
        lineage(200),
        srui_process_explorer::source::Lineage::new(100, 200)
    );
    assert_eq!(
        lineage(1),
        srui_process_explorer::source::Lineage::new(0, 1)
    );
    let session = srui_sessiond::Session::mint();
    let mut source = fixture.source();
    let (mut view, _) = srui_process_explorer::start_from_source(&session, &mut source).unwrap();
    view.set_view(&session, Some(true)).unwrap();
    let rows: Vec<(u64, u64, String)> = session.with_store(|store| {
        let model = store.get_model(srui_process_explorer::TREE_MODEL).unwrap();
        (0..model.item_count)
            .map(|index| {
                let item = model.get_item_by_index(index).unwrap();
                let srui_sdk::Value::List(cells) = &item.value else {
                    panic!("a list of cells")
                };
                let srui_sdk::Value::UnsignedInt(pid) = cells[0] else {
                    panic!("a known PID")
                };
                let Some(srui_sdk::Value::UnsignedInt(depth)) =
                    item.get_property(srui_sdk::PropertyRef::TREE_DEPTH)
                else {
                    panic!("a depth")
                };
                let Some(srui_sdk::Value::String(parent)) = cells.last() else {
                    panic!("a parent cell")
                };
                (pid, *depth, parent.clone())
            })
            .collect()
    });
    assert_eq!(
        rows,
        vec![
            (1, 0, "none: started by the kernel".to_string()),
            (100, 1, "1".to_string()),
            (200, 2, "100".to_string()),
            (400, 1, "1".to_string()),
            (
                300,
                0,
                "root: parent 400 started later (PID reused)".to_string()
            ),
            (501, 0, "root: parent 500 unreadable".to_string()),
        ]
    );
}

/// PX-013: the inspector reads one instance on demand, from its own record's
/// `stat`: state and parent from that line, and the start time from the key's
/// own creation token at the mount's tick rate after its `btime`. A line whose
/// start time is not the key's — a reused PID — or a record that is gone is an
/// ended instance, and none of its fields is returned; a denied record says so;
/// a key this source did not mint is never read.
#[test]
fn details_are_read_for_the_keys_own_instance_and_never_from_a_reused_pid() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .process(42, b"worker", 12_345)
        .raw(43, &stat_line_with_state(43, b"init", "Z", "0", 7))
        .system_file(
            "stat",
            b"cpu  1 0 0 3 0 0 0 0 0 0\ncpu0 1 0 0 3 0 0 0 0 0 0\nintr 9 1 2\nctxt 4\nbtime 1800000000\nprocesses 9\n",
        );
    let mut source = fixture.source();
    let snapshot = source.snapshot();
    let key_of = |pid: u32| {
        snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .expect("the fixture lists this record")
            .key
            .clone()
    };
    let (worker, init) = (key_of(42), key_of(43));
    let details = source.details_reader();
    let boot = Observed::Known(1_800_000_000);
    assert_eq!(
        details.read_details(&worker),
        DetailRead::Read(ProcessDetails {
            state: Observed::Known(ProcessState::from_code(b'S').unwrap()),
            parent: Observed::Known(1),
            started: Observed::Known(StartTime::from_ticks(12_345, 100, boot.clone())),
            // This tree states no `cmdline`, `exe` or `cwd` (PX-014).
            command: CommandContext::missing(MissingReason::Unavailable),
        })
    );
    assert_eq!(
        details.read_details(&init),
        DetailRead::Read(ProcessDetails {
            state: Observed::Known(ProcessState::from_code(b'Z').unwrap()),
            parent: Observed::Known(0),
            started: Observed::Known(StartTime::from_ticks(7, 100, boot)),
            // A zombie's links resolve to nothing, which is what a zombie is.
            command: CommandContext {
                arguments: ArgumentsRead::Missing(MissingReason::Unavailable),
                executable: PathRead::None(Memoryless::Zombie),
                working_directory: PathRead::None(Memoryless::Zombie),
            },
        })
    );
    // The source's own reader, as the inspector is given it.
    let provided = source.details().expect("a procfs source reads details");
    assert_eq!(
        provided.read_details(&worker),
        details.read_details(&worker)
    );

    // A key this source did not mint, or one without a PID or a Linux token,
    // names no record of this tree: nothing is read for it, so even a record
    // that is gone is not reported as ended.
    fs::remove_dir_all(fixture.0.join("43")).unwrap();
    let unread = DetailRead::Unreadable(MissingReason::Unavailable);
    for foreign in [
        ProcessKey {
            source: SourceId("elsewhere".into()),
            ..init.clone()
        },
        ProcessKey {
            pid: Observed::Missing(MissingReason::Unavailable),
            ..init.clone()
        },
        ProcessKey {
            creation: CreationToken::Opaque("7".into()),
            thread: None,
            ..init.clone()
        },
    ] {
        assert_eq!(details.read_details(&foreign), unread);
    }
    assert_eq!(
        details.read_details(&init),
        DetailRead::Ended,
        "gone is ended"
    );

    // A denied record is denied, never ended and never a value.
    fixture.denied(44);
    let denied = ProcessKey {
        pid: Observed::Known(44),
        creation: CreationToken::LinuxBootTicks(500),
        thread: None,
        ..worker.clone()
    };
    assert_eq!(
        details.read_details(&denied),
        DetailRead::Unreadable(MissingReason::Denied)
    );

    // PID 42 reused by a newcomer with another start time: the instance the
    // key names has ended, and the newcomer's fields are not returned.
    fixture.process(42, b"newcomer", 99_999);
    assert_eq!(details.read_details(&worker), DetailRead::Ended);
}

/// PX-013: the start time needs the mount's own tick rate, and its wall-clock
/// time needs exactly one `btime` line, found past an `intr` line of any
/// length the scan bound allows. Anything else is unread, never 1970.
#[test]
fn the_start_time_needs_the_mounts_tick_rate_and_states_an_unread_boot_time() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(250)
        .process(42, b"worker", 1_000);
    let mut source = fixture.source();
    let key = source.snapshot().records[0].key.clone();
    let details = source.details_reader();
    let started = || match details.read_details(&key) {
        DetailRead::Read(read) => read.started,
        other => panic!("{other:?}"),
    };
    // No `stat` at the root: the start after boot is known, its time is not.
    assert_eq!(
        started(),
        Observed::Known(StartTime::from_ticks(
            1_000,
            250,
            Observed::Missing(MissingReason::Unavailable)
        ))
    );
    // A very long `intr` line before `btime` is skipped, not misread.
    let mut stat = b"cpu  1 0 0 3 0 0 0 0 0 0\nintr".to_vec();
    for interrupt in 0..40_000 {
        stat.extend_from_slice(format!(" {interrupt}").as_bytes());
    }
    stat.extend_from_slice(b"\nbtime 1700000000\nprocesses 1\n");
    fixture.system_file("stat", &stat);
    assert_eq!(
        started(),
        Observed::Known(StartTime::from_ticks(
            1_000,
            250,
            Observed::Known(1_700_000_000)
        ))
    );
    for refused in [
        &b"btime 1\nbtime 2\n"[..],
        b"btime -1\n",
        b"btime 17x\n",
        b"btime\n",
    ] {
        fixture.system_file("stat", refused);
        assert_eq!(
            started(),
            Observed::Known(StartTime::from_ticks(
                1_000,
                250,
                Observed::Missing(MissingReason::Unavailable)
            )),
            "{}",
            String::from_utf8_lossy(refused)
        );
    }
    // No tick rate: no start time at all, rather than a guessed rate.
    fixture.page_size(FIXTURE_PAGE_SIZE);
    assert_eq!(started(), Observed::Missing(MissingReason::Unavailable));
}

/// A `stat` line with `state`, `parent` and `flags` (field 9) written
/// verbatim, and `ticks` as field 22 (PX-014).
fn stat_line_with_flags(
    pid: u32,
    comm: &[u8],
    state: &str,
    parent: &str,
    flags: u32,
    ticks: u64,
) -> Vec<u8> {
    let mut line = format!("{pid} (").into_bytes();
    line.extend_from_slice(comm);
    line.extend_from_slice(format!(") {state} {parent}").as_bytes());
    for field in 5..=21 {
        let value = if field == 9 {
            flags.to_string()
        } else {
            field.to_string()
        };
        line.extend_from_slice(format!(" {value}").as_bytes());
    }
    line.extend_from_slice(format!(" {ticks} 4096 {STAT_RSS_DECOY} 0\n").as_bytes());
    line
}

/// `PF_KTHREAD` (include/linux/sched.h).
const PF_KTHREAD: u32 = 0x0020_0000;

impl ProcFixture {
    /// A record's `cmdline`, verbatim (PX-014).
    fn cmdline(&self, pid: u32, area: &[u8]) -> &Self {
        fs::write(self.0.join(pid.to_string()).join("cmdline"), area).unwrap();
        self
    }

    /// A record's `exe` or `cwd` link to `target`, which need not exist
    /// (PX-014).
    fn link(&self, pid: u32, name: &str, target: &str) -> &Self {
        std::os::unix::fs::symlink(target, self.0.join(pid.to_string()).join(name)).unwrap();
        self
    }
}

fn command_of(read: DetailRead) -> CommandContext {
    match read {
        DetailRead::Read(details) => details.command,
        other => panic!("not read: {other:?}"),
    }
}

fn raw_arguments(command: &CommandContext) -> Vec<Vec<u8>> {
    match &command.arguments {
        ArgumentsRead::Read(arguments) => arguments
            .entries()
            .iter()
            .map(|argument| argument.raw().to_vec())
            .collect(),
        other => panic!("no arguments: {other:?}"),
    }
}

/// PX-014: the command line is read with the inspector's details, from the
/// key's own record, byte-exact: quotes, a newline, an escape sequence, shell
/// metacharacters, bytes that are not UTF-8 and an empty argument are kept as
/// they are and shown as inert text, one line per argument. A zombie, a kernel
/// thread, a process started with no arguments and a denied `cmdline` are each
/// their own state. An area past the single-file read bound is read, kept to
/// its bound and counted, and a reused PID's arguments are never returned.
#[test]
fn the_command_line_is_read_byte_exact_for_the_keys_instance_and_every_empty_state_is_distinct() {
    let tricky: [&[u8]; 8] = [
        b"/usr/bin/worker",
        b"it's \"quoted\"",
        b"line one\nline two",
        b"\x1b[31mred",
        b"; rm -rf / #",
        b"\xff\xfe",
        b"",
        b"--password=hunter2-SECRET",
    ];
    let mut area = Vec::new();
    for argument in tricky {
        area.extend_from_slice(argument);
        area.push(0);
    }
    // 300 arguments of 300 bytes: 90,300 bytes, past the 64 KiB bound on
    // every other file this source reads.
    let mut huge = Vec::new();
    for _ in 0..300 {
        huge.extend_from_slice(&[b'a'; 300]);
        huge.push(0);
    }
    assert!(huge.len() as u64 > MAX_FILE_BYTES);
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .clock_ticks(100)
        .process(42, b"worker", 12_345)
        .cmdline(42, &area)
        .link(42, "exe", "/usr/bin/worker")
        .link(42, "cwd", "/home/u/dir with space")
        .raw(43, &stat_line_with_flags(43, b"gone", "Z", "1", 0, 7))
        .cmdline(43, b"")
        .raw(
            2,
            &stat_line_with_flags(2, b"kthreadd", "S", "0", PF_KTHREAD | 0x40, 3),
        )
        .cmdline(2, b"")
        .process(44, b"bare", 900)
        .cmdline(44, b"")
        .link(44, "exe", "/usr/bin/bare")
        .link(44, "cwd", "/")
        .process(45, b"hidden", 901)
        .cmdline(45, b"x\0")
        .process(46, b"huge", 902)
        .cmdline(46, &huge);
    fs::set_permissions(
        fixture.0.join("45/cmdline"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let mut source = fixture.source();
    let snapshot = source.snapshot();
    let key_of = |pid: u32| {
        snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .unwrap_or_else(|| panic!("the fixture lists record {pid}"))
            .key
            .clone()
    };
    let details = source.details_reader();

    let command = command_of(details.read_details(&key_of(42)));
    assert_eq!(
        raw_arguments(&command),
        tricky
            .iter()
            .map(|argument| argument.to_vec())
            .collect::<Vec<_>>(),
        "every argument is kept exactly as the kernel reported it"
    );
    assert_eq!(command.executable, PathRead::server(b"/usr/bin/worker"));
    assert_eq!(
        command.working_directory,
        PathRead::server(b"/home/u/dir with space")
    );
    assert_eq!(
        command.text(),
        [
            "Command line (argv on the server, shown as text, never run): 8 arguments, 100 bytes",
            "argv[0] · 15 bytes · /usr/bin/worker",
            "argv[1] · 13 bytes · it's \"quoted\"",
            "argv[2] · 17 bytes · line one\\nline two",
            "argv[3] · 8 bytes · \\x1b[31mred",
            "argv[4] · 12 bytes · ; rm -rf / #",
            "argv[5] · 2 bytes · \\xff\\xfe",
            "argv[6] · 0 bytes (empty)",
            "argv[7] · 25 bytes · --password=hunter2-SECRET",
            "Executable on the server: /usr/bin/worker",
            "Working directory on the server: /home/u/dir with space",
        ]
        .join("\n")
    );

    let zombie = command_of(details.read_details(&key_of(43)));
    assert_eq!(zombie.arguments, ArgumentsRead::None(Memoryless::Zombie));
    assert_eq!(zombie.executable, PathRead::None(Memoryless::Zombie));
    let kernel = command_of(details.read_details(&key_of(2)));
    assert_eq!(
        kernel.arguments,
        ArgumentsRead::None(Memoryless::KernelThread)
    );
    assert_eq!(kernel.executable, PathRead::None(Memoryless::KernelThread));
    assert!(kernel
        .text()
        .starts_with("Command line: none: a kernel thread has none\n"));
    let bare = command_of(details.read_details(&key_of(44)));
    assert_eq!(bare.arguments, ArgumentsRead::Empty);
    assert_eq!(bare.executable, PathRead::server(b"/usr/bin/bare"));
    assert!(bare
        .text()
        .starts_with("Command line: empty: the process was started with no arguments\n"));
    let hidden = details.read_details(&key_of(45));
    let DetailRead::Read(hidden) = hidden else {
        panic!("a denied cmdline is one field, not the record: {hidden:?}")
    };
    assert_eq!(
        hidden.state,
        Observed::Known(ProcessState::from_code(b'S').unwrap())
    );
    assert_eq!(
        hidden.command.arguments,
        ArgumentsRead::Missing(MissingReason::Denied)
    );
    assert!(hidden
        .command
        .text()
        .starts_with("Command line: permission denied\n"));

    let huge_command = command_of(details.read_details(&key_of(46)));
    let ArgumentsRead::Read(arguments) = &huge_command.arguments else {
        panic!("the huge area is read")
    };
    assert_eq!(arguments.total_bytes(), huge.len() as u64);
    assert!(arguments.counted_to_end() && arguments.terminated());
    // Kept while fewer than 16 KiB were kept: the 55th argument starts at
    // 16,200 bytes and is cut at the bound; the 245 after it are counted.
    let kept = MAX_RETAINED_ARGUMENT_BYTES.div_ceil(300);
    assert_eq!(arguments.entries().len(), kept);
    assert_eq!(arguments.unretained(), (300 - kept) as u64);
    assert!(arguments.entries()[..kept - 1]
        .iter()
        .all(Argument::is_whole));
    assert!(!arguments.entries()[kept - 1].is_whole());
    assert_eq!(arguments.entries()[kept - 1].length(), 300);
    let text = huge_command.text();
    assert!(text.len() <= srui_process_explorer::command::MAX_COMMAND_TEXT_BYTES);
    assert!(text.starts_with(
        "Command line (argv on the server, shown as text, never run): 300 arguments, 90300 bytes\nargv[0] · 300 bytes · aaa"
    ));
    let listed = text
        .lines()
        .filter(|line| line.starts_with("argv["))
        .count();
    assert!(
        text.contains(&format!(
            "\n… {} more arguments not shown ({} bytes)\n",
            300 - listed,
            (300 - listed) * 300
        )),
        "{text}"
    );

    // PID 42 reused by a newcomer: its arguments are never returned.
    fixture.process(42, b"newcomer", 99_999);
    assert_eq!(details.read_details(&key_of(42)), DetailRead::Ended);
}

/// The item of the shown row whose PID cell is `pid` (PX-021).
fn shown_item(session: &srui_sessiond::Session, pid: u32) -> Option<srui_sdk::ItemId> {
    session.with_store(|store| {
        store
            .get_model(srui_process_explorer::MODEL)
            .unwrap()
            .items
            .values()
            .find(|item| {
                matches!(&item.value, srui_sdk::Value::List(cells)
                    if cells[0] == srui_sdk::Value::UnsignedInt(u64::from(pid)))
            })
            .map(|item| item.item_id)
    })
}

/// PX-021, through a procfs tree: a record that is no longer listed, one
/// whose PID names another start time, and one that vanished between its
/// listing and its read are exits; a record whose `stat` is denied, and a
/// root that can no longer be listed, are not, and no tombstone is recorded
/// for them.
#[test]
fn procfs_absences_establish_exits_and_inaccessible_records_never_do() {
    use srui_process_explorer::lastseen::{Departure, Exit};
    use srui_process_explorer::refresh::{ProcessView, TagRequest};
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .process(1, b"init", 1)
        .process(300, b"worker", 300)
        .process(301, b"other", 301)
        .process(302, b"locked", 302)
        .process(303, b"brief", 303);
    let session = srui_sessiond::Session::mint();
    let mut source = fixture.source();
    let (mut view, _) = ProcessView::start(&session, &mut source).unwrap();
    let base = fixture.source().snapshot().records[0].key.clone();
    let key_of = |pid: u32, ticks: u64| ProcessKey {
        creation: CreationToken::LinuxBootTicks(ticks),
        pid: Observed::Known(pid),
        ..base.clone()
    };
    for pid in [301, 302, 303] {
        view.select_item(
            &session,
            b"lastseen-fixture-client",
            shown_item(&session, pid),
        )
        .unwrap();
        view.request_tags(&session, TagRequest::Toggle).unwrap();
    }
    view.select_item(
        &session,
        b"lastseen-fixture-client",
        shown_item(&session, 300),
    )
    .unwrap();
    assert_eq!(view.tags().tagged(), 3);

    // 302's record is denied: kept, and nothing is recorded.
    let stat = fixture.0.join("302/stat");
    fs::set_permissions(&stat, fs::Permissions::from_mode(0o000)).unwrap();
    view.refresh(&session, &mut source).unwrap();
    assert!(view.last_seen().is_empty());
    assert!(shown_item(&session, 302).is_some());

    // The root can no longer be listed: every row is kept, nothing recorded.
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o000)).unwrap();
    view.refresh(&session, &mut source).unwrap();
    fs::set_permissions(&fixture.0, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        view.last_seen().is_empty(),
        "an unreadable root ends nothing"
    );
    assert_eq!(view.tags().tagged(), 3);

    // 300 is reaped, 301's PID now names a newer instance, and 303 vanishes
    // between the listing and the read.
    fs::remove_dir_all(fixture.0.join("300")).unwrap();
    fixture.process(301, b"newer", 9_301);
    fs::remove_dir_all(fixture.0.join("303")).unwrap();
    fixture.vanished(303);
    let other = shown_item(&session, 301);
    view.refresh(&session, &mut source).unwrap();
    let seen = view.last_seen();
    let departure = |pid: u32, ticks: u64| seen.get(&key_of(pid, ticks)).map(|t| t.departure());
    assert_eq!(departure(300, 300), Some(Departure::Exited(Exit::Unlisted)));
    assert_eq!(departure(301, 301), Some(Departure::Exited(Exit::Replaced)));
    assert_eq!(departure(303, 303), Some(Departure::Exited(Exit::Unlisted)));
    assert_eq!(departure(302, 302), None, "the denied record is still kept");
    assert_eq!(seen.len(), 3);
    let newer = shown_item(&session, 301).expect("the newer instance is listed");
    assert_ne!(Some(newer), other, "a replacement is a distinct live item");
    assert!(
        view.inspector_view()
            .status
            .starts_with("Selected process: PID 300 · worker · exited: a scan that accounts for its PID no longer lists it · last observed "),
        "{}",
        view.inspector_view().status
    );
    assert_eq!(view.tags().tagged(), 1, "302 is still tagged");
}

#[cfg(target_os = "linux")]
mod live {
    use super::*;
    use srui_process_explorer::refresh::DEFAULT_REFRESH_INTERVAL;
    use srui_process_explorer::{
        initialize_from_source, published_status, start_from_source, MODEL,
    };
    use srui_sdk::{ItemId, Value};
    use srui_sessiond::Session;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// Set in a worker's environment to `<pid>:<activity>`: the PID of the test
    /// process that spawned it, and what it does once ready ([`WORKER_SLEEPS`] or
    /// [`WORKER_BURNS`]). [`test_owned_worker`] is a no-op unless that process is
    /// its parent, so an exported value cannot turn the harness into a worker.
    const WORKER_ENV: &str = "SRTOP_LIVE_WORKER";
    /// A worker that sleeps once it is ready.
    const WORKER_SLEEPS: &str = "sleep";
    /// A worker that keeps one CPU busy once it is ready.
    const WORKER_BURNS: &str = "burn";
    /// A worker that starts one sleeping child worker of its own, reports the
    /// child's PID, and only then reports ready (PX-018).
    const WORKER_PARENTS: &str = "parent";
    /// The child a [`WORKER_PARENTS`] worker starts (PX-018). It outlives its
    /// parent, so the kernel reparents it, and ends once the test process
    /// that owns the family ([`WORKER_TEST_PID_ENV`]) is gone.
    const WORKER_CHILD: &str = "child";
    /// The PID of the test process that owns a family of workers (PX-018).
    const WORKER_TEST_PID_ENV: &str = "SRTOP_LIVE_TEST_PID";
    /// What a parent worker prints, followed by its child's PID (PX-018).
    const WORKER_CHILD_READY: &str = "srtop live worker child: pid=";
    /// The libtest name of [`test_owned_worker`], the one test a worker runs.
    const WORKER_TEST: &str = "live::test_owned_worker";
    /// The name a worker gives itself, which a scan reads back from
    /// `/proc/<pid>/stat`; the kernel keeps at most 15 bytes.
    const WORKER_NAME: &str = "srtop-worker";
    /// What a worker prints, followed by its PID, once it is ready to be scanned.
    const WORKER_READY: &str = "srtop live worker ready: pid=";
    /// The least memory a worker writes and holds; see [`worker_resident_bytes`].
    const WORKER_RESIDENT_MIN: usize = 8 * 1024 * 1024;
    /// Page size assumed when this process cannot read its own auxiliary
    /// vector: the smallest Linux uses. Guessing too small shows up as the zero
    /// resident size the live test asserts against; guessing 64 KiB on a 4 KiB
    /// host writes sixteen times what the counter needs, which a memory-limited
    /// host answers by killing the worker before it reports ready.
    const FALLBACK_PAGE_SIZE: usize = 4096;
    /// CPUs assumed online when the kernel's list cannot be read: many, so a
    /// worker errs toward writing more pages rather than fewer.
    const FALLBACK_ONLINE_CPUS: usize = 256;
    /// How long a worker lives if nothing ends it sooner.
    const WORKER_LIFETIME: Duration = Duration::from_secs(60);
    /// How long a test waits for its worker to report ready.
    const WORKER_READY_TIMEOUT: Duration = Duration::from_secs(30);

    /// A bounded, disposable worker process owned by this test: this test
    /// binary, re-executed to run [`test_owned_worker`] alone.
    ///
    /// [`Worker::spawn`] returns once the worker says it is ready, because a
    /// `/proc/<pid>` entry proves nothing: it exists as soon as the child does,
    /// and `spawn` can return while the child is still inside `execve` with the
    /// spawning thread's name, or has just begun running with too few pages for
    /// the kernel's approximate count to show any.
    struct Worker(Child);

    impl Worker {
        /// A worker that sleeps once it is ready.
        fn start() -> Self {
            Self::spawn(WORKER_SLEEPS)
        }

        /// A worker that, once ready, keeps one CPU busy until it ends: one
        /// thread spins while libtest's main thread only waits for it, so every
        /// tick it is scheduled for is charged to this one process (PX-006). It
        /// is bounded like any worker, and its setup is done before it reports
        /// ready, so none of it falls inside a test's sampling interval.
        fn burn() -> Self {
            Self::spawn(WORKER_BURNS)
        }

        fn spawn(activity: &str) -> Self {
            Self::spawn_with(activity, &[])
        }

        /// A sleeping worker whose argument vector ends with `extra` (PX-014).
        /// libtest takes each as one more exact-name filter, which matches no
        /// test, or as a `--skip=` value, so the worker still runs only
        /// [`test_owned_worker`].
        fn with_arguments(extra: &[&str]) -> Self {
            Self::spawn_with(WORKER_SLEEPS, extra)
        }

        /// The arguments every worker is started with, `extra` last.
        fn argv(extra: &[&str]) -> Vec<String> {
            let program = std::env::current_exe().expect("a test binary knows its own path");
            let mut argv = vec![
                program.to_str().expect("a UTF-8 test path").to_string(),
                "--exact".to_string(),
                WORKER_TEST.to_string(),
                "--ignored".to_string(),
                "--nocapture".to_string(),
                "--test-threads=1".to_string(),
            ];
            argv.extend(extra.iter().map(|argument| argument.to_string()));
            argv
        }

        fn spawn_with(activity: &str, extra: &[&str]) -> Self {
            Self::spawn_reporting(activity, extra).0
        }

        /// A parent worker and the PID of the child worker it started
        /// (PX-018).
        fn family() -> (Self, u32) {
            let (worker, output) = Self::spawn_reporting(WORKER_PARENTS, &[]);
            let child = output
                .iter()
                .find_map(|line| {
                    line.find(WORKER_CHILD_READY)
                        .and_then(|at| line[at + WORKER_CHILD_READY.len()..].trim().parse().ok())
                })
                .unwrap_or_else(|| panic!("the parent worker reported no child: {output:?}"));
            (worker, child)
        }

        /// [`Self::spawn_with`], and every line the worker printed before it
        /// reported ready.
        fn spawn_reporting(activity: &str, extra: &[&str]) -> (Self, Vec<String>) {
            let argv = Self::argv(extra);
            let mut child = Command::new(&argv[0])
                .args(&argv[1..])
                .env(WORKER_ENV, format!("{}:{activity}", std::process::id()))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("the test owns this worker");
            // Both pipes are this test's own, read on other threads so the wait
            // below has a deadline. stderr carries libtest's own errors and the
            // worker's panics.
            let (sender, lines) = mpsc::channel();
            forward_lines(
                child.stdout.take().expect("stdout is piped"),
                "",
                sender.clone(),
            );
            forward_lines(
                child.stderr.take().expect("stderr is piped"),
                "stderr: ",
                sender,
            );
            let mut worker = Self(child);
            // libtest may already have begun the line with the test's name.
            let ready = format!("{WORKER_READY}{}", worker.pid());
            let deadline = Instant::now() + WORKER_READY_TIMEOUT;
            let mut output = Vec::new();
            let cause = loop {
                match lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(line) if line.ends_with(&ready) => return (worker, output),
                    Ok(line) => output.push(line),
                    Err(cause) => break cause,
                }
            };
            let _ = worker.0.kill();
            let status = worker.0.wait();
            // Both pipes end once the worker is gone: keep what it printed last.
            let drained = Instant::now() + Duration::from_secs(5);
            while let Ok(line) =
                lines.recv_timeout(drained.saturating_duration_since(Instant::now()))
            {
                output.push(line);
            }
            panic!(
                "worker {} never reported ready ({cause:?}, waited up to \
                 {WORKER_READY_TIMEOUT:?}); status {status:?}; output {output:?}",
                worker.pid()
            );
        }

        fn pid(&self) -> u32 {
            self.0.id()
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Sends each line `pipe` yields, after `prefix`, until the pipe ends. It
    /// keeps draining after nobody listens, so a worker never blocks on output.
    fn forward_lines(
        pipe: impl Read + Send + 'static,
        prefix: &'static str,
        sender: mpsc::Sender<String>,
    ) {
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let _ = sender.send(format!("{prefix}{line}"));
            }
        });
    }

    /// The body of a [`Worker`]. Ignored, and a no-op unless [`WORKER_ENV`]
    /// names this process's parent, so `--ignored` and `--include-ignored` runs
    /// stay harmless even with the variable exported.
    ///
    /// A worker names itself and writes the memory it holds, and only then
    /// reports ready. It sleeps, or spins, until it is killed, and ends by
    /// itself after [`WORKER_LIFETIME`] or once that parent is gone, so an
    /// orphan does not outlive a crashed test for long.
    #[test]
    #[ignore = "the body of a test-owned worker process, which Worker::spawn runs"]
    fn test_owned_worker() {
        let request = std::env::var(WORKER_ENV).unwrap_or_default();
        let Some((parent, activity)) = request.split_once(':') else {
            return;
        };
        let parent = parent.parse::<u32>().ok();
        // Checked against the parent as it is now, so a worker whose test died
        // before this point ends at once instead of adopting its new parent.
        let spawned_by_test = || parent == Some(std::os::unix::process::parent_id());
        if !spawned_by_test() {
            return;
        }
        // Settled before the setup, so an unknown request fails before ready.
        let burns = match activity {
            WORKER_SLEEPS | WORKER_PARENTS | WORKER_CHILD => false,
            WORKER_BURNS => true,
            other => panic!("unknown worker activity {other:?}"),
        };
        // A child outlives its parent on purpose (PX-018): it ends once the
        // test process that owns the family is gone, not when it is orphaned.
        let owner = match activity {
            WORKER_CHILD => std::env::var(WORKER_TEST_PID_ENV)
                .ok()
                .and_then(|pid| pid.parse::<u32>().ok()),
            _ => None,
        };
        let alive = || match owner {
            Some(test) => std::path::Path::new(&format!("/proc/{test}")).exists(),
            None => spawned_by_test(),
        };
        // A parent starts its child, which is this same binary again, before
        // it reports ready, and says which PID the child has (PX-018).
        let _child = (activity == WORKER_PARENTS).then(|| {
            let argv = Worker::argv(&[]);
            let mut child = Command::new(&argv[0])
                .args(&argv[1..])
                .env(WORKER_ENV, format!("{}:{WORKER_CHILD}", std::process::id()))
                .env(
                    WORKER_TEST_PID_ENV,
                    std::os::unix::process::parent_id().to_string(),
                )
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("a parent worker starts its child");
            let ready = format!("{WORKER_READY}{}", child.id());
            let stdout = child.stdout.take().expect("stdout is piped");
            let mut lines = BufReader::new(stdout).lines();
            loop {
                match lines.next() {
                    Some(Ok(line)) if line.ends_with(&ready) => break,
                    Some(Ok(_)) => continue,
                    _ => panic!("the child worker never reported ready"),
                }
            }
            println!("{WORKER_CHILD_READY}{}", child.id());
            child
        });
        // Renames the thread-group leader, whichever thread writes it: the name
        // `/proc/<pid>/stat` reports for the process.
        std::fs::write("/proc/self/comm", WORKER_NAME).expect("a process may rename itself");
        // Written, not merely allocated, so every page is resident.
        let resident = std::hint::black_box(vec![1u8; worker_resident_bytes()]);
        let mut stdout = std::io::stdout().lock();
        writeln!(stdout, "{WORKER_READY}{}", std::process::id()).expect("the test reads this");
        stdout.flush().expect("the test reads this");
        drop(stdout);
        let started = Instant::now();
        while started.elapsed() < WORKER_LIFETIME && alive() {
            if burns {
                // Only this thread runs: libtest's main thread is blocked waiting
                // for it, so the process uses one CPU and no more.
                let slice = Instant::now();
                let mut spins = 0_u64;
                while slice.elapsed() < Duration::from_millis(100) {
                    spins = std::hint::black_box(spins.wrapping_add(1));
                }
            } else {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        drop(resident);
    }

    /// How much memory a worker writes and holds, so that the `rss` in
    /// `/proc/<pid>/stat` cannot read as zero. That field leaves out per-CPU
    /// counter deltas smaller than the kernel's batch, `max(32, 2 * online
    /// CPUs)` pages, so one thread writing four batches of its own pages has at
    /// least three counted. Never less than [`WORKER_RESIDENT_MIN`], and not
    /// capped: fewer than four batches brings back the zero this guards against.
    fn worker_resident_bytes() -> usize {
        let pages = 4 * (2 * online_cpus().unwrap_or(FALLBACK_ONLINE_CPUS)).max(32);
        (pages * own_auxv(AT_PAGESZ).unwrap_or(FALLBACK_PAGE_SIZE)).max(WORKER_RESIDENT_MIN)
    }

    /// The value of `wanted` in this process's own auxiliary vector: pairs of
    /// native-endian words ending at `AT_NULL`, the layout `procfs` reads from a
    /// mount's `self/auxv`.
    fn own_auxv(wanted: u64) -> Option<usize> {
        let bytes = std::fs::read("/proc/self/auxv").ok()?;
        let word = std::mem::size_of::<usize>();
        let read = |slice: &[u8]| usize::from_ne_bytes(slice.try_into().expect("one word"));
        bytes
            .chunks_exact(2 * word)
            .map(|pair| (read(&pair[..word]) as u64, read(&pair[word..])))
            .take_while(|&(key, _)| key != AT_NULL)
            .find(|&(key, _)| key == wanted)
            .map(|(_, value)| value)
    }

    /// How many CPUs the kernel has online, the count it sizes that batch by,
    /// from the ranges in `/sys/devices/system/cpu/online` (`0-3,8-11`). Not
    /// `available_parallelism`, which a cgroup can hold below that count.
    fn online_cpus() -> Option<usize> {
        let list = std::fs::read_to_string("/sys/devices/system/cpu/online").ok()?;
        list.trim()
            .split(',')
            .map(|range| {
                let (first, last) = range.split_once('-').unwrap_or((range, range));
                let (first, last) = (first.parse::<usize>().ok()?, last.parse::<usize>().ok()?);
                last.checked_sub(first).map(|span| span + 1)
            })
            .sum()
    }

    #[test]
    fn live_snapshot_locates_the_test_owned_sleeping_worker() {
        let _one_at_a_time = one_at_a_time();
        let mut worker = Worker::start();
        let pid = worker.pid();
        let snapshot = ProcFsSource::live().snapshot();
        assert_eq!(snapshot.source, SourceId("procfs:/proc".into()));
        assert!(
            snapshot.records.len() > 1,
            "a live host runs more than one process"
        );
        let record = snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .expect("the owned worker must appear in a live snapshot");
        assert_eq!(record.display_name.as_str(), WORKER_NAME);
        // A sleeping worker holds a real, readable amount of memory: a live
        // record's metric is a value, not an unread field (PX-005).
        let Observed::Known(resident) = record.resident else {
            panic!(
                "a live record's resident memory must be readable: {:?}",
                record.resident
            )
        };
        assert!(resident > 0, "a running process holds resident pages");
        let CreationToken::LinuxBootTicks(ticks) = record.key.creation else {
            panic!("a live Linux record must carry a boot-ticks creation token")
        };
        assert!(ticks > 0);
        let raw = std::fs::read(format!("/proc/{pid}/stat")).unwrap();
        assert_eq!(
            parse_stat(pid, &raw).map(|stat| stat.start_ticks),
            Some(ticks)
        );
        assert!(matches!(record.key.boot, Observed::Known(_)));
        assert!(matches!(record.key.host, Observed::Known(_)));
        assert!(matches!(record.key.pid_namespace, Observed::Known(_)));
        // Any other visible record proves the same thing as PID 1 here, and PID
        // 1 is legitimately invisible to an unprivileged scan under `hidepid=2`
        // or in a restricted container — where the collector is working exactly
        // as intended.
        let other = snapshot
            .records
            .iter()
            .find(|candidate| candidate.key.pid != Observed::Known(pid))
            .expect("a live host shows more than this test's own worker");
        assert_ne!(record.key, other.key);
        assert_eq!(record.key.boot, other.key.boot);
        println!(
            "PX-003 live evidence: source={:?} host={:?} boot={:?} ns={:?} worker_pid={pid} \
             creation_ticks={ticks} records={} completeness_skipped={} status={:?}",
            snapshot.source,
            record.key.host,
            record.key.boot,
            record.key.pid_namespace,
            snapshot.records.len(),
            snapshot.completeness.skipped(),
            published_status(LIVE_STATUS_TEXT, &snapshot),
        );

        // The worker is bounded and disposable: once this test reaps it, the
        // next live snapshot no longer lists that process instance. The absent
        // thing is the full identity, not the PID: the kernel may hand the same
        // number to a new process before the second scan, and that record is a
        // different instance the collector is right to list.
        let reaped = record.key.clone();
        worker.0.kill().unwrap();
        worker.0.wait().unwrap();
        let after = ProcFsSource::live().snapshot();
        assert!(
            after.records.iter().all(|listed| listed.key != reaped),
            "the reaped worker's process identity must be gone from a later snapshot"
        );
    }

    #[test]
    fn a_degraded_live_scan_explains_itself_and_still_publishes_rows() {
        let _one_at_a_time = one_at_a_time();
        let worker = Worker::start();
        let session = Session::mint();
        let snapshot = initialize_from_source(&session, &mut ProcFsSource::live()).unwrap();
        let published = published_status(LIVE_STATUS_TEXT, &snapshot);
        // Unreadable per-process records are normal on a shared host; they are
        // always explained and never silently reduce the scan to "empty".
        if snapshot.completeness.is_complete() {
            assert_eq!(published, LIVE_STATUS_TEXT);
        } else {
            assert!(!snapshot.completeness.issues().is_empty());
            assert!(!snapshot.records.is_empty());
            assert!(published.contains("incomplete scan"), "{published}");
        }
        assert_ne!(published, FAKE_STATUS_TEXT);
        session.with_store(|store| {
            assert_eq!(
                store
                    .get_node(srui_process_explorer::STATUS)
                    .unwrap()
                    .get_property(srui_sdk::TEXT),
                Some(&Value::String(published.clone())),
                "live data must be labeled by the live source"
            );
        });
        assert_eq!(session.current_revision(), 1);
        session.with_store(|store| {
            assert_eq!(
                store.node_count(),
                srui_process_explorer::SHELL_NODE_COUNT,
                "live rows create no view nodes"
            );
            let model = store.get_model(MODEL).unwrap();
            assert_eq!(
                model.item_count,
                u64::try_from(snapshot.records.len()).unwrap()
            );
            let worker_row = model
                .items
                .values()
                .find(|item| {
                    matches!(&item.value, Value::List(cells)
                        if cells[0] == Value::UnsignedInt(u64::from(worker.pid())))
                })
                .expect("the owned worker must reach the semantic model");
            let Value::List(cells) = &worker_row.value else {
                panic!("expected table cells")
            };
            assert_eq!(cells[1], Value::String(WORKER_NAME.into()));
            // Item IDs are session-allocated and opaque: the allocator hands out
            // 1..=count in projection order, whatever the PID values are.
            // Asserting that set keeps this meaningful in a PID namespace with
            // contiguous low PIDs, where `item_id != pid` would hold only by
            // coincidence.
            let mut ids: Vec<u64> = model
                .items
                .values()
                .map(|item| item.item_id.get())
                .collect();
            ids.sort_unstable();
            assert_eq!(ids, (1..=ids.len() as u64).collect::<Vec<u64>>());
            assert!(ids.contains(&worker_row.item_id.get()));
            for item in model.items.values() {
                let Value::List(cells) = &item.value else {
                    panic!("expected table cells")
                };
                let Value::String(name) = &cells[1] else {
                    panic!("a live process name must be a plain string")
                };
                assert!(
                    !name.chars().any(DisplayName::is_unsafe),
                    "live name {name:?} reached the UI with invisible characters"
                );
            }
        });
    }

    /// PX-004 acceptance on a real host: a process this test creates, and then
    /// ends, reaches the published collection within two sampling intervals —
    /// through the refresh path, not a fresh publication.
    #[test]
    fn a_test_owned_worker_appears_and_exits_within_two_sampling_intervals() {
        let _one_at_a_time = one_at_a_time();
        let interval = DEFAULT_REFRESH_INTERVAL;
        let session = Session::mint();
        let mut source = ProcFsSource::live();
        let (mut view, _) = start_from_source(&session, &mut source).unwrap();
        let before = session.current_revision();
        assert_eq!(before, 1);

        let mut worker = Worker::start();
        let pid = worker.pid();
        let started = Instant::now();
        let mut appeared = None;
        for tick in 1..=2 {
            std::thread::sleep(interval);
            view.refresh(&session, &mut source).unwrap();
            if let Some(row) = row_for(&session, pid) {
                appeared = Some((tick, started.elapsed(), row));
                break;
            }
        }
        let (appeared_tick, appeared_after, row) =
            appeared.expect("an owned worker must reach the collection within two intervals");
        let Value::List(cells) = &row.1 else {
            panic!("expected table cells")
        };
        assert_eq!(cells[0], Value::UnsignedInt(u64::from(pid)));
        assert_eq!(cells[1], Value::String(WORKER_NAME.into()));
        // The shell was built once and is refreshed in place.
        session.with_store(|store| {
            assert_eq!(store.node_count(), srui_process_explorer::SHELL_NODE_COUNT)
        });
        assert!(session.current_revision() > before);

        // A refresh that sees the same worker leaves its row identity alone.
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(
            row_for(&session, pid).map(|(id, _)| id),
            Some(row.0),
            "a process that did not change must keep its row"
        );

        worker.0.kill().unwrap();
        worker.0.wait().unwrap();
        let ended = Instant::now();
        let mut gone = None;
        for tick in 1..=2 {
            std::thread::sleep(interval);
            view.refresh(&session, &mut source).unwrap();
            if row_for(&session, pid).is_none() {
                gone = Some((tick, ended.elapsed()));
                break;
            }
        }
        let (gone_tick, gone_after) =
            gone.expect("an ended worker must leave the collection within two intervals");
        session.with_store(|store| {
            assert_eq!(store.node_count(), srui_process_explorer::SHELL_NODE_COUNT)
        });
        println!(
            "PX-004 live evidence: interval={interval:?} worker_pid={pid} item_id={} \
             appeared_tick={appeared_tick} appeared_after={appeared_after:?} \
             exited_tick={gone_tick} exited_after={gone_after:?} rows={} revision={} status={:?}",
            row.0.get(),
            view.row_count(),
            session.current_revision(),
            view.status(),
        );
    }

    /// PX-015 acceptance on a real host: a paused view keeps exactly the rows
    /// it shows while test-owned workers start and end, and Resume view
    /// converges on the host as it is now in one sample. The production loop
    /// polls the live process filesystem throughout.
    #[test]
    fn a_paused_view_keeps_its_rows_while_test_owned_workers_start_and_end() {
        let _one_at_a_time = one_at_a_time();
        use srui_process_explorer::install_sampling_handlers;
        use srui_process_explorer::refresh::{lock_view, poll, ProcessView};
        use std::sync::{Arc, Mutex};
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let interval = Duration::from_millis(200);
            let session = Arc::new(Session::mint());
            let mut source = ProcFsSource::live();
            let mut ending = Worker::start();
            let (view, _) =
                ProcessView::start_with_interval(&session, &mut source, interval).unwrap();
            let view = Arc::new(Mutex::new(view));
            install_sampling_handlers(&session, &view);
            let shutdown = tokio_util::sync::CancellationToken::new();
            let polling = tokio::spawn(poll(
                Arc::clone(&view),
                source,
                Arc::clone(&session),
                interval,
                shutdown.child_token(),
            ));
            let deadline = Instant::now() + Duration::from_secs(10);
            while row_for(&session, ending.pid()).is_none() {
                assert!(
                    Instant::now() < deadline,
                    "the worker reached the collection"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let own = row_for(&session, std::process::id())
                .expect("the test process is in the collection")
                .0;

            lock_view(&view).toggle_pause(&session).unwrap();
            let frozen = lock_view(&view).frozen().expect("paused");
            // A scan already running when the pause landed returns and is
            // discarded.
            tokio::time::sleep(interval).await;
            let rows = all_rows(&session);
            let revision = session.current_revision();
            // The host changes: one worker starts, the other ends.
            let started = Worker::start();
            ending.0.kill().unwrap();
            ending.0.wait().unwrap();
            tokio::time::sleep(interval * 5).await;
            assert_eq!(all_rows(&session), rows, "a paused view keeps its rows");
            assert_eq!(session.current_revision(), revision);
            assert!(row_for(&session, started.pid()).is_none());
            assert!(
                row_for(&session, ending.pid()).is_some(),
                "the ended worker is still shown"
            );

            lock_view(&view).toggle_pause(&session).unwrap();
            let resumed = Instant::now();
            let deadline = resumed + Duration::from_secs(10);
            while row_for(&session, started.pid()).is_none()
                || row_for(&session, ending.pid()).is_some()
            {
                assert!(Instant::now() < deadline, "resume converged on the host");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let converged = resumed.elapsed();
            assert_eq!(
                row_for(&session, std::process::id()).map(|(id, _)| id),
                Some(own),
                "a process that kept running keeps its item ID across the pause"
            );
            let discarded = lock_view(&view).sampling().discarded();
            shutdown.cancel();
            tokio::time::timeout(Duration::from_secs(10), polling)
                .await
                .expect("the loop stops")
                .expect("the loop does not panic");
            println!(
                "PX-015 live evidence: interval={interval:?} frozen_at_revision={} \
                 rows_frozen={} started_pid={} ended_pid={} paused_for={:?} \
                 converged_after={converged:?} discarded_samples={discarded} revision={}",
                frozen.revision,
                rows.len(),
                started.pid(),
                ending.pid(),
                interval * 5,
                session.current_revision(),
            );
        });
    }

    fn all_rows(session: &Session) -> Vec<(ItemId, Value)> {
        session.with_store(|store| {
            store
                .get_model(MODEL)
                .unwrap()
                .items
                .values()
                .map(|item| (item.item_id, item.value.clone()))
                .collect()
        })
    }

    /// PX-005 acceptance on a real host: a bounded allocation this test owns
    /// moves the resident value the collector publishes for this very process,
    /// and the number it publishes agrees with the kernel's own `VmRSS` for the
    /// same process — which the kernel reports in kibibytes, so the page-size
    /// conversion is checked against a unit this app did not choose.
    ///
    /// Tolerances rather than equality, because live accounting is not a
    /// contract: the two reads happen at different instants, every other test
    /// thread in this process shares its address space, and a host under memory
    /// pressure may reclaim pages between them. Both bounds are one-sided in the
    /// direction that cannot pass by accident — the growth must be *at least*
    /// what was touched, less the stated slack, and the two independent reports
    /// must agree *within* it.
    #[test]
    fn a_test_owned_allocation_moves_the_published_resident_memory() {
        let _one_at_a_time = one_at_a_time();
        /// Bytes this test allocates and touches, then frees.
        const TOUCHED: u64 = 64 * 1024 * 1024;
        /// Slack allowed between what was touched and the growth observed.
        const GROWTH_SLACK: u64 = 16 * 1024 * 1024;
        /// Slack allowed between the collector's byte count and the kernel's own
        /// `VmRSS` for the same process, read moments apart.
        const AGREEMENT_SLACK: u64 = 32 * 1024 * 1024;
        /// Smallest page size any Linux host uses, so writing at this stride
        /// touches every page whatever the real page size is.
        const STRIDE: usize = 4096;

        let own = std::process::id();
        let session = Session::mint();
        let mut source = ProcFsSource::live();
        let (mut view, first) = start_from_source(&session, &mut source).unwrap();
        let before = resident_bytes_of(&first, own);
        assert_eq!(
            published_resident(&session, own),
            srui_process_explorer::metric::format_iec_bytes(before),
            "the first publication already carries this process's own resident memory"
        );

        // Touched, not merely allocated: an untouched mapping is not resident,
        // and one byte per page is what forces each page to exist.
        let mut block = vec![0u8; TOUCHED as usize];
        let mut offset = 0;
        while offset < block.len() {
            block[offset] = 1;
            offset += STRIDE;
        }
        std::hint::black_box(&block);

        let snapshot = source.snapshot();
        let kernel = vm_rss_bytes();
        let after = resident_bytes_of(&snapshot, own);
        let outcome = view.apply(&session, LIVE_STATUS_TEXT, &snapshot).unwrap();
        assert!(
            after >= before + TOUCHED - GROWTH_SLACK,
            "resident memory went from {before} to {after} bytes, which is less than the \
             {TOUCHED} bytes this test touched, less {GROWTH_SLACK} bytes of slack"
        );
        assert!(
            after.abs_diff(kernel) <= AGREEMENT_SLACK,
            "the collector published {after} bytes where the kernel's own VmRSS says {kernel}"
        );
        // The moved value reached the published row, through a refresh of the
        // shell that was already built.
        assert!(outcome.updated >= 1, "{outcome:?}");
        assert_eq!(
            published_resident(&session, own),
            srui_process_explorer::metric::format_iec_bytes(after)
        );
        session.with_store(|store| {
            assert_eq!(store.node_count(), srui_process_explorer::SHELL_NODE_COUNT)
        });
        println!(
            "PX-005 live evidence: pid={own} touched={TOUCHED} before={before} after={after} \
             growth={} kernel_vm_rss={kernel} published={:?} records={} updated={}",
            after - before,
            published_resident(&session, own),
            snapshot.records.len(),
            outcome.updated,
        );
        drop(block);
    }

    /// PX-006 acceptance on a real host: the CPU share published for a bounded
    /// worker this test owns, one runnable for the whole interval and one asleep,
    /// is what the kernel's own counters say. Both are first published as warming
    /// up.
    ///
    /// Checked against ground truth this test reads itself, not against a fixed
    /// band, because the scheduler is not a contract: a loaded host may give the
    /// burner any share of a CPU. Each worker's `utime + stime` and an `Instant`
    /// are read just before and just after each scan, so the counter srtop read
    /// inside a scan, and the moment it read it, lie between them. The share it
    /// publishes therefore lies between the smallest tick delta over the longest
    /// interval and the largest delta over the shortest, less the tenth of a
    /// point it truncates, whatever share the burner was given.
    #[test]
    fn a_test_owned_busy_worker_reads_about_one_cpu_and_a_sleeping_one_about_none() {
        let _one_at_a_time = one_at_a_time();
        const INTERVAL: Duration = Duration::from_secs(2);
        /// srtop publishes tenths of a point, truncated.
        const TRUNCATION: f64 = 0.1;
        /// Room for floating-point rounding in the bounds, far below a tenth.
        const ROUNDING: f64 = 1e-6;

        let burner = Worker::burn();
        let sleeper = Worker::start();
        let workers = [("burner", burner.pid()), ("sleeper", sleeper.pid())];
        let pids = workers.map(|(_, pid)| pid);
        let mut source = ProcFsSource::live();
        let session = Session::mint();
        let a = Counters::before(&pids);
        let (mut view, first) = start_from_source(&session, &mut source).unwrap();
        let b = Counters::after(&pids);
        assert_eq!(cpu_for(&first, burner.pid()), CpuUsage::WarmingUp);
        assert_eq!(cpu_for(&first, sleeper.pid()), CpuUsage::WarmingUp);
        assert_eq!(published_cpu(&session, burner.pid()), "Warming up");

        std::thread::sleep(INTERVAL);
        let c = Counters::before(&pids);
        let second = source.snapshot();
        let d = Counters::after(&pids);
        // The rate srtop reads too: this process's own `AT_CLKTCK`.
        let ticks_per_second = own_auxv(AT_CLKTCK).expect("a Linux process has AT_CLKTCK");
        let (shortest, longest) = (c.at - b.at, d.at - a.at);
        let share = |ticks: u64, over: Duration| {
            ticks as f64 / ticks_per_second as f64 / over.as_secs_f64() * 100.0
        };
        let mut evidence = Vec::new();
        let mut used = Vec::new();
        for (index, (role, pid)) in workers.into_iter().enumerate() {
            let CpuUsage::Measured(interval) = cpu_for(&second, pid) else {
                panic!("a second live sample of the {role} must be measured")
            };
            let published = srui_process_explorer::metric::cpu_tenths_of_percent(&interval)
                .expect("a live interval is publishable") as f64
                / 10.0;
            let fewest = c.ticks[index].saturating_sub(b.ticks[index]);
            let most = d.ticks[index].saturating_sub(a.ticks[index]);
            let (lower, upper) = (share(fewest, longest), share(most, shortest));
            assert!(
                lower - TRUNCATION - ROUNDING <= published && published <= upper + ROUNDING,
                "the {role} was published at {published:.1}%, outside [{lower:.3}%, \
                 {upper:.3}%]: {fewest}..{most} ticks at {ticks_per_second}/s over \
                 {shortest:?}..{longest:?}"
            );
            assert_eq!(
                interval.ticks_per_second, ticks_per_second as u64,
                "srtop and this test read different clock tick rates"
            );
            evidence.push(format!(
                "{role}_pid={pid} {role}={published:.1}% in [{lower:.3}%, {upper:.3}%] \
                 {role}_ticks={fewest}..{most}"
            ));
            used.push(most);
        }
        // The one check that does not depend on the scheduler at all: the burner
        // used more CPU than the sleeper did.
        assert!(
            used[0] > used[1],
            "the burner used {} ticks and the sleeper {}",
            used[0],
            used[1]
        );
        let outcome = view.apply(&session, LIVE_STATUS_TEXT, &second).unwrap();
        assert!(outcome.updated >= 2, "{outcome:?}");
        assert_eq!(
            published_cpu(&session, burner.pid()),
            srui_process_explorer::metric::cpu_cell(&cpu_for(&second, burner.pid()))
        );
        session.with_store(|store| {
            assert_eq!(store.node_count(), srui_process_explorer::SHELL_NODE_COUNT)
        });
        println!(
            "PX-006 live evidence: clk_tck={ticks_per_second} {} interval={shortest:?}..{longest:?} \
             burner_cell={:?} sleeper_cell={:?} records={} updated={}",
            evidence.join(" "),
            published_cpu(&session, burner.pid()),
            published_cpu(&session, sleeper.pid()),
            second.records.len(),
            outcome.updated,
        );
    }

    /// What the kernel's own files say about the host, read by this test with
    /// its own parsing rather than the collector's (PX-007).
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct KernelFigures {
        mem_total: u64,
        swap_total: u64,
        /// Whole seconds since boot.
        uptime: u64,
        /// The three load averages exactly as printed.
        load: [String; 3],
        /// The `cpuN` lines of `/proc/stat`.
        cpus: u32,
    }

    impl KernelFigures {
        fn read() -> Self {
            let meminfo = std::fs::read_to_string("/proc/meminfo").expect("Linux has meminfo");
            let kib = |key: &str| {
                let line = meminfo
                    .lines()
                    .find(|line| line.split(':').next() == Some(key))
                    .unwrap_or_else(|| panic!("meminfo has {key}"));
                let fields: Vec<&str> = line.split_whitespace().collect();
                assert_eq!((fields.len(), fields[2]), (3, "kB"), "{line}");
                fields[1].parse::<u64>().unwrap() * 1024
            };
            let uptime = std::fs::read_to_string("/proc/uptime").expect("Linux has uptime");
            let seconds = uptime.split('.').next().unwrap().parse().unwrap();
            let loadavg = std::fs::read_to_string("/proc/loadavg").expect("Linux has loadavg");
            let load: Vec<String> = loadavg.split_whitespace().map(str::to_string).collect();
            let stat = std::fs::read_to_string("/proc/stat").expect("Linux has stat");
            let cpus = stat
                .lines()
                .filter(|line| {
                    line.strip_prefix("cpu")
                        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
                })
                .count();
            Self {
                mem_total: kib("MemTotal"),
                swap_total: kib("SwapTotal"),
                uptime: seconds,
                load: [load[0].clone(), load[1].clone(), load[2].clone()],
                cpus: u32::try_from(cpus).unwrap(),
            }
        }
    }

    /// PX-007 acceptance on a real host: the system summary agrees with the
    /// kernel's own files, read by this test around one scan. Uptime is a
    /// monotonic clock, so the scan's value is bracketed by the two reads. The
    /// totals and the load averages change rarely, so a scan whose two
    /// surrounding reads agree must report exactly what both said; when the
    /// reads around a scan disagree, the bracket is taken again with a new scan.
    #[test]
    fn the_live_system_summary_agrees_with_the_kernels_own_files() {
        let _one_at_a_time = one_at_a_time();
        let mut attempts = 0;
        let (snapshot, kernel, window) = loop {
            attempts += 1;
            // A new collector for every attempt: a retried scan on the same source would be its
            // second read, whose CPU figure is measured, and the check below is of a first read.
            let mut source = ProcFsSource::live();
            let (wall, before) = (SystemTime::now(), KernelFigures::read());
            let snapshot = source.snapshot();
            let (after, wall_after) = (KernelFigures::read(), SystemTime::now());
            let Ok(uptime) = snapshot.system.uptime else {
                panic!("a live uptime is readable: {:?}", snapshot.system.uptime)
            };
            assert!(
                before.uptime <= uptime && uptime <= after.uptime,
                "uptime {uptime} outside {}..={}",
                before.uptime,
                after.uptime
            );
            let agreed = KernelFigures {
                uptime: before.uptime,
                ..after.clone()
            } == before;
            if agreed && wall <= wall_after {
                break (snapshot, before, (wall, wall_after));
            }
            assert!(attempts < 10, "ten scans in a row straddled a change");
        };
        let Ok(memory) = snapshot.system.memory else {
            panic!("live memory is readable: {:?}", snapshot.system.memory)
        };
        assert_eq!(memory.total, kernel.mem_total);
        assert!(memory.available <= memory.total);
        let Ok(swap) = snapshot.system.swap else {
            panic!("live swap is readable: {:?}", snapshot.system.swap)
        };
        assert_eq!(swap.total, kernel.swap_total);
        assert!(swap.free <= swap.total);
        let Ok(load) = snapshot.system.load else {
            panic!(
                "live load averages are readable: {:?}",
                snapshot.system.load
            )
        };
        assert_eq!(
            [load.one, load.five, load.fifteen]
                .map(srui_process_explorer::metric::format_hundredths),
            kernel.load
        );
        assert!(
            window.0 <= snapshot.sampled_at.0 && snapshot.sampled_at.0 <= window.1,
            "the sample time lies between the reads around the scan"
        );
        assert_eq!(
            snapshot.system.cpu,
            SystemCpu::WarmingUp,
            "a fresh collector's first read of the host's counters"
        );

        // Published through the same path the app uses: every line reads as the
        // kernel's figures, with no collector error.
        let session = Session::mint();
        let (_, first) = start_from_source(&session, &mut ProcFsSource::live()).unwrap();
        let line = |node| summary_line(&session, node);
        assert_eq!(
            line(summary::CPU_TEXT),
            "Overall CPU (100% = all logical CPUs): Warming up"
        );
        let memory_line = line(summary::MEMORY_TEXT);
        let total = srui_process_explorer::metric::format_iec_bytes(kernel.mem_total);
        assert!(
            memory_line.starts_with("Memory: ")
                && memory_line.contains(&format!(" used of {total} ("))
                && memory_line.ends_with("% of total)"),
            "{memory_line}"
        );
        let swap_line = line(summary::SWAP_TEXT);
        let swap_total = srui_process_explorer::metric::format_iec_bytes(kernel.swap_total);
        assert!(
            (kernel.swap_total == 0 && swap_line == "Swap: none configured")
                || swap_line.contains(&format!(" used of {swap_total} (")),
            "{swap_line} against a SwapTotal of {} bytes",
            kernel.swap_total
        );
        assert!(line(summary::UPTIME_TEXT).starts_with("Uptime: "));
        assert!(line(summary::LOAD_TEXT).starts_with("Load average (1, 5, 15 min): "));
        let processes = line(summary::PROCESSES_TEXT);
        assert!(
            processes.starts_with(&format!(
                "Processes visible to this reader: {} listed · ",
                first.records.len()
            )) && processes.ends_with(" · no srtop filter"),
            "{processes}"
        );
        let freshness = line(summary::FRESHNESS_TEXT);
        assert!(
            freshness.starts_with("Last successful sample: ")
                && freshness.ends_with(" UTC (server clock) · source: procfs:/proc"),
            "{freshness}"
        );
        assert_eq!(
            summary_role(&session, summary::FRESHNESS_TEXT),
            srui_sdk::TextRole::Status
        );
        session.with_store(|store| {
            assert_eq!(store.node_count(), srui_process_explorer::SHELL_NODE_COUNT)
        });
        println!(
            "PX-007 live evidence: attempts={attempts} kernel={kernel:?} memory={memory:?} \
             swap={swap:?} uptime={:?} load={load:?} lines=[{}] [{}] [{}] [{}] [{}] [{}] [{}]",
            snapshot.system.uptime,
            line(summary::CPU_TEXT),
            memory_line,
            swap_line,
            line(summary::LOAD_TEXT),
            line(summary::UPTIME_TEXT),
            processes,
            freshness,
        );
    }

    /// PX-007 acceptance on a real host: overall CPU is warming up on its first
    /// read and then measured as a share of all logical CPUs, over the CPUs the
    /// kernel lists, and the host's busy time across the interval covers the
    /// CPU time a test-owned busy worker provably used inside it.
    ///
    /// Tolerant rather than exact: the worker's own counter is scaled from its
    /// precise runtime while the host's is sampled per tick, so the bound is
    /// half the worker's time, which no accounting difference approaches. A
    /// counter that went backwards is a legitimate `Interrupted` read, which
    /// the collector publishes as unavailable, so another interval is measured.
    #[test]
    fn a_test_owned_busy_worker_shows_in_the_hosts_overall_cpu() {
        let _one_at_a_time = one_at_a_time();
        const INTERVAL: Duration = Duration::from_secs(2);
        let burner = Worker::burn();
        let mut source = ProcFsSource::live();
        let session = Session::mint();
        let (mut view, first) = start_from_source(&session, &mut source).unwrap();
        assert_eq!(first.system.cpu, SystemCpu::WarmingUp);
        let mut attempts = 0;
        let (second, interval, worker) = loop {
            attempts += 1;
            let before = cpu_ticks(burner.pid());
            std::thread::sleep(INTERVAL);
            let after = cpu_ticks(burner.pid());
            let second = source.snapshot();
            match second.system.cpu {
                SystemCpu::Measured(interval) => break (second, interval, after - before),
                SystemCpu::Interrupted => {
                    assert!(attempts < 3, "three intervals in a row were interrupted")
                }
                other => panic!("a live interval is measured: {other:?}"),
            }
        };
        assert!(
            interval.total > 0 && interval.busy <= interval.total,
            "{interval:?}"
        );
        assert_eq!(interval.cpus, Some(KernelFigures::read().cpus));
        assert!(
            interval.busy >= worker / 2,
            "the host was busy for {} ticks across an interval in which one owned worker \
             alone used {worker}",
            interval.busy
        );
        let share = srui_process_explorer::metric::share_tenths(interval.busy, interval.total)
            .expect("a measured interval is a share");
        let outcome = view.apply(&session, LIVE_STATUS_TEXT, &second).unwrap();
        assert!(outcome.summary >= 3, "{outcome:?}");
        let cpus = interval.cpus.unwrap();
        let all = if cpus == 1 {
            "1 logical CPU".to_string()
        } else {
            format!("all {cpus} logical CPUs")
        };
        assert_eq!(
            summary_line(&session, summary::CPU_TEXT),
            format!(
                "Overall CPU (100% = {all}): {}",
                srui_process_explorer::metric::format_cpu_tenths(share)
            )
        );
        assert_eq!(
            summary_property(&session, summary::CPU_BAR, srui_sdk::VALUE),
            Some(Value::Float64(share as f64 / 1_000.0))
        );
        println!(
            "PX-007 live CPU evidence: attempts={attempts} busy={} total={} cpus={cpus} \
             share_tenths={share} worker_ticks={worker} line={:?}",
            interval.busy,
            interval.total,
            summary_line(&session, summary::CPU_TEXT),
        );
    }

    /// Each worker's CPU counter, with the moment around it: the instant is read
    /// before the counters in [`Counters::before`] and after them in
    /// [`Counters::after`], so a pair of them brackets everything in between.
    struct Counters {
        at: Instant,
        ticks: Vec<u64>,
    }

    impl Counters {
        fn before(pids: &[u32]) -> Self {
            let at = Instant::now();
            Self {
                at,
                ticks: pids.iter().map(|&pid| cpu_ticks(pid)).collect(),
            }
        }

        fn after(pids: &[u32]) -> Self {
            let ticks = pids.iter().map(|&pid| cpu_ticks(pid)).collect();
            Self {
                at: Instant::now(),
                ticks,
            }
        }
    }

    /// `utime + stime` of `pid`, fields 14 and 15 of `/proc/<pid>/stat`, read
    /// here rather than through the collector this checks.
    /// The effective UID on this process's own `status`, read with no help
    /// from the collector.
    fn own_effective_uid() -> u32 {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let line = status
            .lines()
            .find(|line| line.starts_with("Uid:"))
            .expect("a status names its UIDs");
        line.split_whitespace().nth(2).unwrap().parse().unwrap()
    }

    /// PX-012 on a real host: a test-owned worker's owner is this test's
    /// effective UID; "my processes" keeps it, another UID hides it, and a PID
    /// set with the worker's PID and an absent one keeps only the worker,
    /// naming the absent PID. No filter changes the worker's item ID. The
    /// daemon's own name is resolved by the system database on the cache's
    /// worker, never on the publishing path.
    #[test]
    fn a_test_owned_worker_is_filtered_by_its_real_owner_and_by_pid() {
        let _one_at_a_time = one_at_a_time();
        use srui_process_explorer::owner::{AccountName, OwnerChoice};
        let worker = Worker::start();
        let pid = worker.pid();
        let me = own_effective_uid();
        assert_eq!(me, srui_unix_security::effective_uid());
        let mut source = ProcFsSource::live();
        assert_eq!(source.accounts().current, Observed::Known(me));
        let snapshot = source.snapshot();
        let record = snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .expect("the owned worker is listed");
        assert_eq!(record.owner, Observed::Known(me));
        // Every readable record has an owner, and none is guessed.
        let read = snapshot
            .records
            .iter()
            .filter(|record| matches!(record.owner, Observed::Known(_)))
            .count();
        assert!(read > 0);

        let session = Session::mint();
        let (mut view, _) = start_from_source(&session, &mut source).unwrap();
        let worker_item = row_for(&session, pid).expect("the worker is published").0;
        view.choose_owner(&session, OwnerChoice::Current).unwrap();
        assert_eq!(row_for(&session, pid).map(|(id, _)| id), Some(worker_item));
        let other = if me == u32::MAX { me - 1 } else { me + 1 };
        view.set_owner_input(&session, &other.to_string()).unwrap();
        assert!(
            row_for(&session, pid).is_none(),
            "another UID hides the worker"
        );
        view.set_owner_input(&session, "").unwrap();
        // An absent PID: one past the kernel's own maximum, which no process
        // can hold.
        let pid_max: u32 = std::fs::read_to_string("/proc/sys/kernel/pid_max")
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let absent = pid_max + 1;
        view.set_pid_set(&session, &format!("{pid} {absent}"))
            .unwrap();
        let shown: Vec<ItemId> = session.with_store(|store| {
            store
                .get_model(MODEL)
                .unwrap()
                .items
                .values()
                .map(|item| item.item_id)
                .collect()
        });
        assert_eq!(shown, vec![worker_item]);
        let status = view.owner_status().to_string();
        assert!(
            status.contains(&format!("no visible process has PID {absent}")),
            "{status}"
        );
        view.set_pid_set(&session, "").unwrap();
        assert_eq!(row_for(&session, pid).map(|(id, _)| id), Some(worker_item));
        // The system database names the daemon's account off the publishing
        // path; this host's answer is whatever its database says, and it is
        // never a guess.
        let names = view.owner_filter().names();
        let _ = names.name(me);
        assert!(names.wait_idle(Duration::from_secs(30)));
        let name = names.name(me);
        assert!(
            matches!(name, AccountName::Named(_) | AccountName::NoEntry),
            "{name:?}"
        );
        println!(
            "PX-012 live evidence: worker_pid={pid} owner_uid={me} name={name:?} \
             absent_pid={absent} status={status:?} records={} with_owner={read}",
            snapshot.records.len()
        );
    }

    /// PX-013: the inspector's details of a bounded, disposable, test-owned
    /// worker, read for the key the live scan minted, through its record
    /// directory: its parent is this test process, it sleeps, and its start
    /// time is its creation token at the kernel's tick rate after `btime`.
    /// Once the worker has ended, the same key reads as ended.
    #[test]
    fn a_test_owned_workers_parent_state_and_start_time_are_read_for_its_key() {
        let _one_at_a_time = one_at_a_time();
        use std::time::SystemTime;
        let before = SystemTime::now();
        let worker = Worker::start();
        let pid = worker.pid();
        let source = {
            let mut source = ProcFsSource::live();
            let snapshot = source.snapshot();
            (source, snapshot)
        };
        let (source, snapshot) = source;
        let key = snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .expect("the owned worker is listed")
            .key
            .clone();
        let CreationToken::LinuxBootTicks(ticks) = key.creation else {
            panic!("a live key carries the kernel's start time: {key:?}")
        };
        let details = source.details().expect("the live source reads details");
        let read = match details.read_details(&key) {
            DetailRead::Read(read) => read,
            other => panic!("the owned worker's details: {other:?}"),
        };
        assert_eq!(read.parent, Observed::Known(std::process::id()));
        assert_eq!(
            read.state,
            Observed::Known(ProcessState::from_code(b'S').unwrap()),
            "a ready worker sleeps"
        );
        // The same derivation, from the kernel's own files read here.
        let rate: u64 = String::from_utf8(
            Command::new("getconf")
                .arg("CLK_TCK")
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .expect("getconf runs")
                .stdout,
        )
        .unwrap()
        .trim()
        .parse()
        .unwrap();
        let btime: u64 = std::fs::read_to_string("/proc/stat")
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("btime "))
            .expect("a kernel writes btime")
            .trim()
            .parse()
            .unwrap();
        let expected = StartTime::from_ticks(ticks, rate, Observed::Known(btime));
        assert_eq!(read.started, Observed::Known(expected.clone()));
        let Observed::Known(at) = expected.at else {
            unreachable!()
        };
        // `btime` is whole seconds, so the start is within a second or two of
        // the moment this test spawned the worker.
        assert!(
            at + Duration::from_secs(2) >= before
                && at <= SystemTime::now() + Duration::from_secs(2),
            "started {at:?}, spawned after {before:?}"
        );
        drop(worker);
        assert_eq!(details.read_details(&key), DetailRead::Ended);
        println!(
            "PX-013 live evidence: worker_pid={pid} parent={:?} state={:?} start_ticks={ticks} \
             clk_tck={rate} btime={btime} started={:?} after_exit=Ended",
            read.parent, read.state, read.started
        );
    }

    /// The tricky arguments PX-014's live workers end with: quotes, a
    /// newline, an escape sequence, shell metacharacters, a bidirectional
    /// override and a secret (as a `--skip=` value libtest accepts).
    const TRICKY: [&str; 6] = [
        "it's \"quoted\"",
        "line one\nline two",
        "\u{1b}[31mred\u{1b}[0m",
        "; rm -rf / # $(touch /tmp/px014-live) `id` | tee",
        "\u{202e}gpj.exe",
        "--skip=--password=hunter2-SECRET",
    ];

    /// PX-014: a test-owned worker started with tricky arguments has exactly
    /// those arguments read back from its own record, in order and byte for
    /// byte, beside its real executable and working directory; they are shown
    /// as inert lines; and once the worker ends, its key reads as ended.
    #[test]
    fn a_test_owned_workers_tricky_argv_is_read_exactly_and_shown_inert() {
        let _one_at_a_time = one_at_a_time();
        let worker = Worker::with_arguments(&TRICKY);
        let pid = worker.pid();
        let mut source = ProcFsSource::live();
        let snapshot = source.snapshot();
        let key = snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .expect("the owned worker is listed")
            .key
            .clone();
        let details = source.details().expect("the live source reads details");
        let command = command_of(details.read_details(&key));
        let expected: Vec<Vec<u8>> = Worker::argv(&TRICKY)
            .into_iter()
            .map(String::into_bytes)
            .collect();
        assert_eq!(raw_arguments(&command), expected, "argv is read exactly");
        let ArgumentsRead::Read(arguments) = &command.arguments else {
            unreachable!()
        };
        assert!(arguments.terminated() && arguments.counted_to_end());
        let exe = std::fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
        assert_eq!(
            command.executable,
            PathRead::server(exe.as_os_str().as_encoded_bytes())
        );
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(
            command.working_directory,
            PathRead::server(cwd.as_os_str().as_encoded_bytes())
        );
        let text = command.text();
        for shown in [
            "· 13 bytes · it's \"quoted\"\n",
            "· 17 bytes · line one\\nline two\n",
            "· 12 bytes · \\x1b[31mred\\x1b[0m\n",
            "· 48 bytes · ; rm -rf / # $(touch /tmp/px014-live) `id` | tee\n",
            "· 10 bytes · \\u{202e}gpj.exe\n",
            "· 32 bytes · --skip=--password=hunter2-SECRET\n",
        ] {
            assert!(text.contains(shown), "{shown:?} in the view");
        }
        assert!(
            !text
                .chars()
                .any(|c| (c.is_control() && c != '\n')
                    || srui_process_explorer::command::is_hidden(c))
        );
        assert_eq!(text.lines().count(), 1 + expected.len() + 2);
        drop(worker);
        assert_eq!(details.read_details(&key), DetailRead::Ended);
        println!(
            "PX-014 live evidence: worker_pid={pid} argc={} area_bytes={} exe_bytes={} cwd_bytes={} \
             view_lines={} after_exit=Ended",
            arguments.entries().len(),
            arguments.total_bytes(),
            exe.as_os_str().len(),
            cwd.as_os_str().len(),
            text.lines().count()
        );
    }

    const LIVE_SECRET_BODY: &str = "live::live_secret_argument_body";
    const LIVE_SECRET_ENV: &str = "SRTOP_PX014_LIVE_SECRET_BODY";
    const LIVE_SECRET_DONE: &str = "PX-014 live secret-path body ran";

    /// The real live paths over a test-owned worker with a secret argument:
    /// a live procfs source, its own detail reader on the inspector's worker, a
    /// `SELECTION_CHANGED` for the worker's row, refreshes that re-read it, and
    /// the worker's exit. Ignored, and a no-op unless its parent test started
    /// it; its assertions never print what they compare.
    #[test]
    #[ignore = "the body of live_inspection_of_a_secret_argument_logs_nothing"]
    fn live_secret_argument_body() {
        use srui_process_explorer::refresh::{lock_view, SharedView};
        use srui_process_explorer::{install_inspector, INSPECTOR_COMMAND, TABLE};
        use srui_sdk::{PropertyRef, TypeRef, TEXT};
        let parent = std::env::var(LIVE_SECRET_ENV).unwrap_or_default();
        if parent.parse::<u32>().ok() != Some(std::os::unix::process::parent_id()) {
            return;
        }
        let worker = Worker::with_arguments(&TRICKY);
        let session = Arc::new(Session::mint());
        let mut source = ProcFsSource::live();
        let (view, _) = start_from_source(&session, &mut source).unwrap();
        let view: SharedView = Arc::new(Mutex::new(view));
        let idle = install_inspector(&session, &view, source.details()).unwrap();
        let (item, _) = row_for(&session, worker.pid()).expect("the worker's row is published");
        let event = srui_semantic_tree::Event::new(
            None,
            1,
            "live-secret-select".to_string(),
            session.current_revision(),
            TABLE,
            TypeRef::EVENT_SELECTION_CHANGED,
            vec![(PropertyRef::VALUE, Value::ItemId(item))],
        )
        .with_client_instance_id(b"live-secret".to_vec())
        .to_wire();
        session
            .process_event(&event)
            .expect("the selection is admitted");
        assert!(idle.wait_idle(Duration::from_secs(10)));
        let command = || {
            session.with_store(|store| {
                match store
                    .get_node(INSPECTOR_COMMAND)
                    .and_then(|n| n.get_property(TEXT))
                {
                    Some(Value::String(text)) => text.clone(),
                    _ => String::new(),
                }
            })
        };
        assert!(
            command().contains("hunter2-SECRET") && command().contains("line one\\nline two"),
            "the worker's own view shows its arguments"
        );
        for _ in 0..2 {
            lock_view(&view)
                .refresh(&session, &mut source)
                .expect("a refresh publishes");
            assert!(idle.wait_idle(Duration::from_secs(10)));
        }
        drop(worker);
        lock_view(&view)
            .refresh(&session, &mut source)
            .expect("a refresh publishes");
        assert!(idle.wait_idle(Duration::from_secs(10)));
        assert!(
            !command().contains("hunter2-SECRET"),
            "an ended target's arguments are no longer shown"
        );
        println!("{LIVE_SECRET_DONE}: view_bytes={}", command().len());
    }

    /// PX-014: logs do not contain secret-bearing arguments, on the live
    /// paths. The body above runs in a child process with both output streams
    /// captured; neither holds any part of the secret.
    #[test]
    fn live_inspection_of_a_secret_argument_logs_nothing() {
        let _one_at_a_time = one_at_a_time();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                LIVE_SECRET_BODY,
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(LIVE_SECRET_ENV, std::process::id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("the body runs");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            !stdout.contains("hunter2-SECRET") && !stderr.contains("hunter2-SECRET"),
            "the secret reached the body's output"
        );
        assert!(
            output.status.success(),
            "the body failed: {stdout}\n{stderr}"
        );
        assert!(
            stdout.contains(LIVE_SECRET_DONE) && stdout.contains("1 passed"),
            "{stdout}"
        );
        println!(
            "PX-014 live log evidence: body exit={:?} stdout_bytes={} stderr_bytes={} secret_in_output=false",
            output.status.code(),
            output.stdout.len(),
            output.stderr.len()
        );
    }

    fn cpu_ticks(pid: u32) -> u64 {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .expect("a test's own worker has a stat file");
        let after_name = &stat[stat.rfind(')').expect("a stat line names its command") + 1..];
        // Field 3 is the first after the name, so 14 and 15 are the 12th and 13th.
        let fields: Vec<&str> = after_name.split_whitespace().collect();
        fields[11].parse::<u64>().expect("utime is a count")
            + fields[12].parse::<u64>().expect("stime is a count")
    }

    /// The CPU usage `snapshot` observed for `pid`.
    fn cpu_for(snapshot: &srui_process_explorer::source::ProcessSnapshot, pid: u32) -> CpuUsage {
        snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .expect("a live scan lists the test's own worker")
            .cpu
    }

    /// The CPU cell a client would show for `pid`.
    fn published_cpu(session: &Session, pid: u32) -> String {
        let (_, value) = row_for(session, pid).expect("the row of this process is published");
        let Value::List(cells) = value else {
            panic!("expected table cells")
        };
        let Value::String(text) = &cells[3] else {
            panic!("a metric cell is published as text, got {:?}", cells[3])
        };
        text.clone()
    }

    /// The resident bytes `snapshot` observed for `pid`, which a live scan of
    /// this process's own `/proc` entry must be able to read.
    fn resident_bytes_of(
        snapshot: &srui_process_explorer::source::ProcessSnapshot,
        pid: u32,
    ) -> u64 {
        let record = snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .expect("a live scan lists the scanning process itself");
        match record.resident {
            Observed::Known(bytes) => bytes,
            ref unread => {
                panic!("this process's own resident memory must be readable: {unread:?}")
            }
        }
    }

    /// The resident cell a client would show for `pid`.
    fn published_resident(session: &Session, pid: u32) -> String {
        let (_, value) = row_for(session, pid).expect("the row of this process is published");
        let Value::List(cells) = value else {
            panic!("expected table cells")
        };
        let Value::String(text) = &cells[2] else {
            panic!("a metric cell is published as text, got {:?}", cells[2])
        };
        text.clone()
    }

    /// `VmRSS` from this process's `/proc/self/status`, in bytes. The kernel
    /// prints it in kibibytes, so it is an independent witness to the page-size
    /// conversion this collector performs.
    fn vm_rss_bytes() -> u64 {
        let status =
            std::fs::read_to_string("/proc/self/status").expect("a Linux host has a status file");
        let line = status
            .lines()
            .find(|line| line.starts_with("VmRSS:"))
            .expect("a process with an address space reports VmRSS");
        let mut fields = line.split_whitespace();
        let kibibytes: u64 = fields
            .nth(1)
            .expect("VmRSS carries a value")
            .parse()
            .expect("VmRSS is a decimal count");
        assert_eq!(fields.next(), Some("kB"), "{line}");
        kibibytes * 1024
    }

    /// The published row of `pid`, if the collection currently holds one.
    /// (PID, depth, descendants, parent cell) of every published tree row, in
    /// preorder (PX-018).
    fn tree_rows(session: &Session) -> Vec<(u32, u64, u64, String)> {
        session.with_store(|store| {
            let model = store.get_model(srui_process_explorer::TREE_MODEL).unwrap();
            (0..model.item_count)
                .map(|index| {
                    let item = model.get_item_by_index(index).unwrap();
                    let Value::List(cells) = &item.value else {
                        panic!("a tree row is a list of cells")
                    };
                    let pid = match cells[0] {
                        Value::UnsignedInt(pid) => pid as u32,
                        _ => 0,
                    };
                    let number = |property| match item.get_property(property) {
                        Some(Value::UnsignedInt(value)) => *value,
                        _ => panic!("a tree row carries {property:?}"),
                    };
                    let parent = match cells.last() {
                        Some(Value::String(parent)) => parent.clone(),
                        other => panic!("a parent cell: {other:?}"),
                    };
                    (
                        pid,
                        number(srui_sdk::PropertyRef::TREE_DEPTH),
                        number(srui_sdk::PropertyRef::DESCENDANT_COUNT),
                        parent,
                    )
                })
                .collect()
        })
    }

    /// The parent PID `/proc/<pid>/stat` names right now.
    fn kernel_parent(pid: u32) -> Option<u32> {
        let stat = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
        parse_stat(pid, &stat).and_then(|fields| match fields.parent {
            Observed::Known(parent) => Some(parent),
            Observed::Missing(_) => None,
        })
    }

    /// Every tree link holds against the very scan it was published from: an
    /// attached row's record names that parent, and the one record of that
    /// PID started no later; a root that says its parent PID was reused names a
    /// parent that started later (PX-018).
    fn assert_links_hold(
        rows: &[(u32, u64, u64, String)],
        snapshot: &srui_process_explorer::source::ProcessSnapshot,
    ) -> (usize, usize) {
        let record = |pid: u32| {
            snapshot
                .records
                .iter()
                .filter(|record| record.key.pid == Observed::Known(pid))
                .collect::<Vec<_>>()
        };
        let started = |pid: u32| match &record(pid)[0].lineage.started {
            Observed::Known(ticks) => *ticks,
            Observed::Missing(_) => panic!("a live record states its start"),
        };
        let (mut attached, mut reused) = (0, 0);
        for (pid, _, _, parent) in rows {
            if let Ok(parent) = parent.parse::<u32>() {
                let child = record(*pid);
                assert_eq!(child.len(), 1);
                assert_eq!(
                    child[0].lineage.parent,
                    Observed::Known(parent),
                    "PID {pid}"
                );
                assert_eq!(record(parent).len(), 1, "one record holds PID {parent}");
                assert!(started(parent) <= started(*pid), "{parent} started first");
                attached += 1;
            } else if let Some(rest) = parent.strip_prefix("root: parent ") {
                if let Some(number) = rest.strip_suffix(" started later (PID reused)") {
                    let parent: u32 = number.parse().unwrap();
                    assert!(started(parent) > started(*pid), "PID {parent} is newer");
                    reused += 1;
                }
            }
        }
        (attached, reused)
    }

    /// PX-018: a test-owned parent worker and the child worker it started.
    /// The live tree shows the child under its parent, from the same scan's
    /// parent PID and start times. Once the parent is killed and reaped, the
    /// kernel reparents the child to init or a subreaper, and the next sample
    /// shows it under that process, never under the PID it had. A new worker
    /// that may reuse the dead parent's PID is never the child's parent, and
    /// every link of the whole host's tree holds against the scan it came from.
    #[test]
    fn a_test_owned_child_is_shown_under_its_parent_then_under_its_new_parent_once_orphaned() {
        let _one_at_a_time = one_at_a_time();
        let (parent, child) = Worker::family();
        let parent_pid = parent.pid();
        assert_eq!(kernel_parent(child), Some(parent_pid));
        assert_eq!(kernel_parent(parent_pid), Some(std::process::id()));
        let session = Session::mint();
        let mut source = ProcFsSource::live();
        let (mut view, _) = start_from_source(&session, &mut source).unwrap();
        view.set_view(&session, Some(true)).unwrap();
        let rows = tree_rows(&session);
        let at = |pid: u32| rows.iter().position(|row| row.0 == pid);
        let parent_at = at(parent_pid).expect("the parent worker is shown");
        let child_at = at(child).expect("the child worker is shown");
        assert_eq!(rows[child_at].3, parent_pid.to_string());
        assert_eq!(
            child_at,
            parent_at + 1,
            "the child is the parent's only descendant"
        );
        assert_eq!(rows[child_at].1, rows[parent_at].1 + 1);
        assert_eq!(rows[parent_at].2, 1);
        assert_eq!(rows[parent_at].3, std::process::id().to_string());

        // The parent ends; the kernel reparents its child at once.
        drop(parent);
        let deadline = Instant::now() + Duration::from_secs(10);
        let adopted = loop {
            match kernel_parent(child) {
                Some(adopter) if adopter != parent_pid => break adopter,
                _ if Instant::now() > deadline => panic!("PID {child} was never reparented"),
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        // A new worker, which may be handed the dead parent's PID.
        let successor = Worker::start();
        let snapshot = source.snapshot();
        view.apply(&session, LIVE_STATUS_TEXT, &snapshot).unwrap();
        let rows = tree_rows(&session);
        let child_at = rows
            .iter()
            .position(|row| row.0 == child)
            .expect("the orphaned child is still shown");
        assert_eq!(
            rows[child_at].3,
            adopted.to_string(),
            "under its new parent"
        );
        assert_ne!(rows[child_at].3, parent_pid.to_string());
        if let Some(adopter_at) = rows.iter().position(|row| row.0 == adopted) {
            assert_eq!(rows[child_at].1, rows[adopter_at].1 + 1);
            assert!(adopter_at < child_at, "under the adopter's subtree");
        }
        assert!(
            rows.iter()
                .all(|row| row.0 != parent_pid || row.0 == successor.pid()),
            "the dead parent is not shown"
        );
        let (attached, reused) = assert_links_hold(&rows, &snapshot);
        assert!(attached > 0);
        // The child ends with this test; it is not this test's child to reap.
        let _ = Command::new("kill")
            .arg(child.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        println!(
            "PX-018 live evidence: parent={parent_pid} child={child} adopted_by={adopted} \
             successor={} (reused the parent PID: {}) rows={} attached={attached} \
             reused_parent_roots={reused}",
            successor.pid(),
            successor.pid() == parent_pid,
            rows.len()
        );
    }

    /// The PIDs of the published rows whose tag cell says tagged (PX-020), in
    /// the default layout, whose tag cell follows its four columns.
    fn tagged_pids(session: &Session) -> BTreeSet<u32> {
        session.with_store(|store| {
            store
                .get_model(MODEL)
                .unwrap()
                .items
                .values()
                .filter_map(|item| match &item.value {
                    Value::List(cells)
                        if cells[4]
                            == Value::String(srui_process_explorer::tags::TAGGED_CELL.into()) =>
                    {
                        match cells[0] {
                            Value::UnsignedInt(pid) => u32::try_from(pid).ok(),
                            _ => None,
                        }
                    }
                    _ => None,
                })
                .collect()
        })
    }

    /// PX-020: this test process and its descendants, tagged from a real
    /// `/proc` sample: a test-owned parent worker and the child it started
    /// are tagged with it, as individual process instances. A worker started
    /// after the request is not added. When the parent ends, its tag turns
    /// historical; its child, reparented by the kernel, keeps its own tag,
    /// because a tag follows the process instance and not its place.
    #[test]
    fn a_live_tagged_family_keeps_its_frozen_membership_and_an_ended_worker_turns_historical() {
        let _one_at_a_time = one_at_a_time();
        use srui_process_explorer::refresh::TagRequest;
        let (parent, child) = Worker::family();
        let parent_pid = parent.pid();
        let me = std::process::id();
        let session = Session::mint();
        let mut source = ProcFsSource::live();
        let (mut view, _) = start_from_source(&session, &mut source).unwrap();
        let (item, _) = row_for(&session, me).expect("this test process is shown");
        view.select_item(&session, b"live-tags-client", Some(item))
            .unwrap();
        view.request_tags(&session, TagRequest::Descendants)
            .unwrap();
        let tagged = tagged_pids(&session);
        assert!(
            [me, parent_pid, child]
                .iter()
                .all(|pid| tagged.contains(pid)),
            "{tagged:?}"
        );
        let status = view.tags_status().to_string();
        assert!(status.contains(&format!("Tagged PID {me} · ")), "{status}");
        assert!(
            status.contains("processes started later are not added"),
            "{status}"
        );

        // A worker started after the request is a descendant of this process
        // too, and is not added.
        let late = Worker::start();
        let snapshot = source.snapshot();
        view.apply(&session, LIVE_STATUS_TEXT, &snapshot).unwrap();
        assert!(
            row_for(&session, late.pid()).is_some(),
            "the late worker is shown"
        );
        let tagged = tagged_pids(&session);
        assert!(!tagged.contains(&late.pid()), "{tagged:?}");
        assert!(
            [me, parent_pid, child]
                .iter()
                .all(|pid| tagged.contains(pid)),
            "{tagged:?}"
        );

        // The parent ends; the kernel reparents its child.
        drop(parent);
        let deadline = Instant::now() + Duration::from_secs(10);
        let adopted = loop {
            match kernel_parent(child) {
                Some(adopter) if adopter != parent_pid => break adopter,
                _ if Instant::now() > deadline => panic!("PID {child} was never reparented"),
                _ => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        let snapshot = source.snapshot();
        view.apply(&session, LIVE_STATUS_TEXT, &snapshot).unwrap();
        let tagged = tagged_pids(&session);
        assert!(!tagged.contains(&parent_pid), "{tagged:?}");
        assert!(
            tagged.contains(&child),
            "the reparented child keeps its tag"
        );
        assert!(!tagged.contains(&late.pid()));
        let history: Vec<String> = view.historical_tags();
        assert!(
            history.contains(&format!("PID {parent_pid} · srtop-worker")),
            "{history:?}"
        );
        let status = view.tags_status().to_string();
        assert!(
            status.contains(&format!("PID {parent_pid} · srtop-worker")),
            "{status}"
        );
        // The child ends with this test; it is not this test's child to reap.
        let _ = Command::new("kill")
            .arg(child.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        println!(
            "PX-020 live evidence: me={me} parent={parent_pid} child={child} adopted_by={adopted} \
             late={} tagged={} historical={history:?} status={status:?}",
            late.pid(),
            tagged.len()
        );
    }

    /// PX-021, on the real `/proc`: a test-owned worker that exits, and is
    /// reaped, leaves a tombstone that says it exited, with its last sample.
    /// A scan that could not list the process filesystem records nothing, and
    /// a degraded scan — a real sample whose host identity was not read and
    /// that does not list a second worker — says "no longer observed" of it,
    /// never "exited". The second worker, listed again by the next real
    /// scan, is a distinct live item.
    #[test]
    fn a_live_worker_that_exits_leaves_a_tombstone_and_a_degraded_scan_claims_no_exit() {
        let _one_at_a_time = one_at_a_time();
        use srui_process_explorer::lastseen::{Departure, Exit, Unobserved};
        use srui_process_explorer::source::SkippedRecords;
        let worker = Worker::start();
        let other = Worker::start();
        let (pid, other_pid) = (worker.pid(), other.pid());
        let session = Session::mint();
        let mut source = ProcFsSource::live();
        let (mut view, _) = start_from_source(&session, &mut source).unwrap();
        let (item, _) = row_for(&session, pid).expect("the worker is shown");
        view.select_item(&session, b"live-lastseen-client", Some(item))
            .unwrap();
        let live = view.inspector_view().clone();
        assert!(
            live.status
                .starts_with(&format!("Selected process: PID {pid} · srtop-worker")),
            "{}",
            live.status
        );
        let key = source
            .snapshot()
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .map(|record| record.key.clone())
            .expect("the worker's record");

        // A scan that could not list `/proc` keeps every row: nothing is
        // recorded.
        let mut unreadable = source.snapshot();
        unreadable.records.clear();
        unreadable.completeness = Completeness::from_scan(
            SkippedRecords::unenumerable(),
            vec![srui_process_explorer::source::EnumerationIssue {
                scope: IssueScope::Root,
                reason: MissingReason::Denied,
                detail: "simulated: the process list could not be read".into(),
            }],
        );
        view.apply(&session, LIVE_STATUS_TEXT, &unreadable).unwrap();
        assert!(view.last_seen().is_empty());

        // The worker exits and is reaped.
        drop(worker);
        let snapshot = source.snapshot();
        assert!(snapshot
            .records
            .iter()
            .all(|record| record.key.pid != Observed::Known(pid)));
        view.apply(&session, LIVE_STATUS_TEXT, &snapshot).unwrap();
        let tombstone = view.last_seen().get(&key).expect("the worker's tombstone");
        assert_eq!(tombstone.departure(), Departure::Exited(Exit::Unlisted));
        let ended = view.inspector_view().clone();
        assert!(
            ended.status.starts_with(&format!(
                "Selected process: PID {pid} · srtop-worker · exited: a scan that accounts for its PID no longer lists it · last observed "
            )),
            "{}",
            ended.status
        );
        assert!(
            ended.metrics.starts_with("Last sampled · CPU: "),
            "{}",
            ended.metrics
        );

        // A degraded real sample: the host identity unread, and the second
        // worker not listed. Nothing establishes that it exited.
        let (item, _) = row_for(&session, other_pid).expect("the second worker is shown");
        view.select_item(&session, b"live-lastseen-client", Some(item))
            .unwrap();
        let mut degraded = source.snapshot();
        degraded
            .records
            .retain(|record| record.key.pid != Observed::Known(other_pid));
        for record in &mut degraded.records {
            record.key.host = Observed::Missing(MissingReason::Unavailable);
        }
        view.apply(&session, LIVE_STATUS_TEXT, &degraded).unwrap();
        let unobserved = view.inspector_view().clone();
        assert!(
            unobserved.status.contains("· no longer observed: the scan could not confirm the host, boot and PID namespace it was listed in; whether it exited is unknown · "),
            "{}",
            unobserved.status
        );
        assert!(
            !unobserved.status.contains("exited:"),
            "{}",
            unobserved.status
        );
        assert!(view
            .last_seen()
            .iter()
            .any(|tombstone| tombstone.departure()
                == Departure::NotObserved(Unobserved::IdentityUnconfirmed)));

        // The next real scan lists the second worker again: a new live item.
        let snapshot = source.snapshot();
        view.apply(&session, LIVE_STATUS_TEXT, &snapshot).unwrap();
        let (again, _) = row_for(&session, other_pid).expect("listed again");
        assert_ne!(Some(again), Some(item), "a returning record is a new row");
        drop(other);
        println!(
            "PX-021 live evidence: worker={pid} exited status={:?} metrics={:?}; other={other_pid} degraded status={:?}; returning item {} != {}",
            ended.status,
            ended.metrics,
            unobserved.status,
            again.get(),
            item.get()
        );
    }

    /// PX-090, on the real `/proc`: a test-owned burning worker selected with
    /// the history on is recorded at each sample — measured CPU and resident
    /// memory, never a zero standing in for an unread value — its
    /// secret-bearing argument never enters the history or its line, and its
    /// exit, once it is reaped, ends the history read-only at the scan that
    /// established it.
    #[test]
    fn a_live_worker_is_recorded_while_selected_and_its_exit_ends_its_history() {
        let _one_at_a_time = one_at_a_time();
        use srui_process_explorer::history::{HistoryConfig, ProcessSeries};
        use srui_process_explorer::lastseen::{Departure, Exit};
        use srui_sdk::metrics::Reading;
        const SECRET: &str = "px090-live-SECRET";
        // libtest reads it as a `--skip=` value, which matches no test.
        let argument = format!("--skip=--token={SECRET}");
        let worker = Worker::spawn_with(WORKER_BURNS, &[argument.as_str()]);
        let pid = worker.pid();
        let session = Session::mint();
        let mut source = ProcFsSource::live();
        let (mut view, _) = start_from_source(&session, &mut source).unwrap();
        view.enable_history(
            &session,
            HistoryConfig::new(Duration::from_secs(60)).unwrap(),
        )
        .unwrap();
        let (item, _) = row_for(&session, pid).expect("the worker is shown");
        view.select_item(&session, b"live-history-client", Some(item))
            .unwrap();
        let mut command_text = None;
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(200));
            let snapshot = source.snapshot();
            if let Some(record) = snapshot
                .records
                .iter()
                .find(|record| record.key.pid == Observed::Known(pid))
            {
                command_text = record.display_name.command_text().map(str::to_string);
            }
            view.apply(&session, LIVE_STATUS_TEXT, &snapshot).unwrap();
        }
        let history = view.history().expect("the history is on");
        let entry = history
            .processes()
            .iter()
            .find(|entry| entry.key().pid == Observed::Known(pid))
            .expect("the worker's history");
        let key = entry.key().clone();
        assert_eq!(entry.subject(), format!("PID {pid} · srtop-worker"));
        let cpu = entry.series(ProcessSeries::CpuShare).readings();
        let resident = entry.series(ProcessSeries::Resident).readings();
        assert_eq!(cpu.len(), 4, "{cpu:?}");
        assert!(
            cpu.iter()
                .any(|(_, reading)| matches!(reading, Reading::Sample(value) if *value > 10.0)),
            "a burning worker is measured busy: {cpu:?}"
        );
        assert!(
            resident
                .iter()
                .all(|(_, reading)| matches!(reading, Reading::Sample(value) if *value > 0.0)),
            "{resident:?}"
        );
        // Where the source attaches the command text, it holds the secret;
        // the history holds neither.
        if let Some(text) = &command_text {
            assert!(text.contains(SECRET), "positive control: {text:?}");
        }
        assert!(!format!("{history:?}").contains(SECRET));
        let recording = view.inspector_view().history.clone();
        assert!(
            recording.contains(&format!("PID {pid} · srtop-worker: recorded since ")),
            "{recording}"
        );
        assert!(!recording.contains(SECRET));

        // The worker exits and is reaped: the next scan ends its history.
        drop(worker);
        let snapshot = source.snapshot();
        view.apply(&session, LIVE_STATUS_TEXT, &snapshot).unwrap();
        let snapshot = source.snapshot();
        view.apply(&session, LIVE_STATUS_TEXT, &snapshot).unwrap();
        let entry = view.history().unwrap().get(&key).expect("kept read-only");
        assert!(matches!(
            entry.ended(),
            Some((_, Departure::Exited(Exit::Unlisted)))
        ));
        assert_eq!(
            entry.series(ProcessSeries::CpuShare).len(),
            4,
            "no sample after the exit"
        );
        let ended = view.inspector_view().history.clone();
        assert!(
            ended.contains("found it exited")
                && ended.ends_with("read-only: no action applies to it"),
            "{ended}"
        );
        println!(
            "PX-090 live evidence: worker={pid} cpu={cpu:?} resident={resident:?} command_text_attached={} recording={recording:?} ended={ended:?} bytes={}",
            command_text.is_some(),
            view.history().unwrap().bytes()
        );
    }

    fn row_for(session: &Session, pid: u32) -> Option<(ItemId, Value)> {
        session.with_store(|store| {
            store
                .get_model(MODEL)
                .unwrap()
                .items
                .values()
                .find(|item| {
                    matches!(&item.value, Value::List(cells)
                        if cells[0] == Value::UnsignedInt(u64::from(pid)))
                })
                .map(|item| (item.item_id, item.value.clone()))
        })
    }
}

/// PX-092-G01: the scan carries each record's run state from the same `stat`
/// line it reads the record's identity from; a state field that is not one
/// printable character is unread, never guessed.
#[test]
fn the_scan_reads_each_records_run_state_from_its_own_stat_line() {
    let fixture = ProcFixture::new();
    fixture
        .identity("fixture-host", "boot-a", "pid:[4026531836]")
        .host()
        .raw(1, &stat_line_with_state(1, b"init", "S", "0", 1))
        .raw(100, &stat_line_with_state(100, b"stopped", "T", "1", 100))
        .raw(200, &stat_line_with_state(200, b"zombie", "Z", "1", 200))
        .raw(300, &stat_line_with_state(300, b"two", "RS", "1", 300));
    let snapshot = fixture.source().snapshot();
    let state = |pid: u32| {
        snapshot
            .records
            .iter()
            .find(|record| record.key.pid == Observed::Known(pid))
            .map(|record| record.state.clone())
            .unwrap_or_else(|| panic!("PID {pid}: {:?}", snapshot.records))
    };
    let code = |pid: u32| match state(pid) {
        Observed::Known(state) => Some(state.code()),
        Observed::Missing(_) => None,
    };
    assert_eq!(code(1), Some('S'));
    assert_eq!(code(100), Some('T'));
    assert_eq!(code(200), Some('Z'));
    assert_eq!(state(300), Observed::Missing(MissingReason::Unavailable));
}
