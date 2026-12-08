//! PX-055 verification rounds 2 and 3: native NVMe multipath and network
//! block devices on sysfs-shaped trees laid out as the kernel lays them out
//! (drivers/nvme/host/core.c, multipath.c, drivers/block/rbd.c): relative
//! links `/sys/class/block/<name> -> ../../devices/<path>`, each disk's
//! `device` link to its parent device, and the NVMe subsystem linking each
//! of its controllers. The builder follows the round-3 verifier's probes
//! (q01 to q06): two namespaces sharing two controllers, two subsystems
//! with the same nsid and misleading path names, a path whose queue
//! accounts no I/O, a partition on a queue that accounts none, a hidden
//! namespace that is no multipath path, and rbd's layout. Only scratch
//! files are written.
use srui_process_explorer::diskio;
use srui_process_explorer::procfs::{MonotonicClock, ProcFsSource, WallClock};
use srui_process_explorer::source::*;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Default)]
struct ManualClock(AtomicU64);
impl ManualClock {
    fn advance(&self, by: Duration) {
        self.0.fetch_add(by.as_nanos() as u64, Ordering::SeqCst);
    }
}
impl MonotonicClock for ManualClock {
    fn now(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::SeqCst))
    }
}
#[derive(Debug)]
struct FixedWallClock;
impl WallClock for FixedWallClock {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }
}

struct Host {
    root: PathBuf,
    lines: Vec<(u32, u32, String)>,
}
impl Host {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir().display().to_string();
        let root = PathBuf::from(format!(
            "{base}/srtop-multipath-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        let proc = root.join("proc");
        fs::create_dir_all(proc.join("sys/kernel/random")).unwrap();
        fs::write(proc.join("sys/kernel/hostname"), "probe\n").unwrap();
        fs::write(proc.join("sys/kernel/random/boot_id"), "boot-a\n").unwrap();
        fs::create_dir_all(proc.join("self/ns")).unwrap();
        symlink("pid:[4026531836]", proc.join("self/ns/pid")).unwrap();
        fs::write(proc.join("uptime"), "1.0 1.0\n").unwrap();
        fs::create_dir_all(root.join("sys/class/block")).unwrap();
        fs::create_dir_all(root.join("sys/class/nvme-subsystem")).unwrap();
        fs::create_dir_all(root.join("sys/class/nvme")).unwrap();
        fs::create_dir_all(root.join("sys/bus/rbd")).unwrap();
        fs::create_dir_all(root.join("sys/bus/scsi")).unwrap();
        Self {
            root,
            lines: Vec::new(),
        }
    }
    fn sys(&self) -> PathBuf {
        self.root.join("sys")
    }
    fn block(&self) -> PathBuf {
        self.root.join("sys/class/block")
    }
    /// A relative link from `from` (absolute, under sys) to `to` (relative to sys).
    fn rel_link(&self, to: &str, from: &PathBuf) {
        let depth = from
            .parent()
            .unwrap()
            .strip_prefix(self.sys())
            .unwrap()
            .components()
            .count();
        let target = format!("{}{}", "../".repeat(depth), to);
        let _ = fs::remove_file(from);
        symlink(target, from).unwrap();
    }
    /// A device directory (parent of disks), with `subsystem` naming its bus/class.
    fn device(&self, path: &str, subsystem: &str) -> PathBuf {
        let dir = self.sys().join("devices").join(path);
        fs::create_dir_all(dir.join("power")).unwrap();
        fs::write(dir.join("uevent"), "").unwrap();
        self.rel_link(subsystem, &dir.join("subsystem"));
        dir
    }
    /// A block disk at devices/<path>; `parent` (relative to sys) is its device link.
    fn disk(
        &mut self,
        name: &str,
        path: &str,
        parent: Option<&str>,
        major: u32,
        minor: u32,
        attrs: &[(&str, &str)],
    ) -> PathBuf {
        let dir = self.sys().join("devices").join(path);
        fs::create_dir_all(dir.join("queue")).unwrap();
        fs::create_dir_all(dir.join("holders")).unwrap();
        fs::create_dir_all(dir.join("slaves")).unwrap();
        fs::write(dir.join("dev"), format!("{major}:{minor}\n")).unwrap();
        fs::write(dir.join("size"), "2000000\n").unwrap();
        fs::write(dir.join("hidden"), "0\n").unwrap();
        fs::write(dir.join("queue/iostats"), "1\n").unwrap();
        for (k, v) in attrs {
            let p = dir.join(k);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, format!("{v}\n")).unwrap();
        }
        if let Some(parent) = parent {
            self.rel_link(&format!("devices/{parent}"), &dir.join("device"));
        }
        self.rel_link("class/block", &dir.join("subsystem"));
        self.rel_link(&format!("devices/{path}"), &self.block().join(name));
        self.lines.push((major, minor, name.to_string()));
        dir
    }
    fn partition(&mut self, name: &str, disk_path: &str, major: u32, minor: u32) {
        let path = format!("{disk_path}/{name}");
        let dir = self.sys().join("devices").join(&path);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("dev"), format!("{major}:{minor}\n")).unwrap();
        fs::write(dir.join("partition"), "1\n").unwrap();
        fs::write(dir.join("size"), "1000000\n").unwrap();
        self.rel_link(&format!("devices/{path}"), &self.block().join(name));
        self.lines.push((major, minor, name.to_string()));
    }
    /// The NVMe subsystem `subsys` linking controllers (relative paths under devices/).
    fn subsystem(&self, subsys: &str, controllers: &[&str]) {
        let dir = self.device(
            &format!("virtual/nvme-subsystem/{subsys}"),
            "class/nvme-subsystem",
        );
        for attr in [
            "subsysnqn",
            "model",
            "serial",
            "firmware_rev",
            "iopolicy",
            "subsystype",
        ] {
            fs::write(dir.join(attr), "x\n").unwrap();
        }
        for c in controllers {
            let name = c.rsplit('/').next().unwrap();
            self.rel_link(&format!("devices/{c}"), &dir.join(name));
        }
    }
    fn controller(&self, path: &str) {
        let dir = self.device(path, "class/nvme");
        for attr in ["cntlid", "transport", "state", "address"] {
            fs::write(dir.join(attr), "x\n").unwrap();
        }
    }
    fn write_stats(&self, moves: &[(&str, u64)]) {
        let mut text = String::new();
        for (major, minor, name) in &self.lines {
            let w = moves
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, w)| *w)
                .unwrap_or(0);
            let f = [
                10,
                0,
                80,
                5,
                5 + u64::from(w > 0),
                0,
                160 + w,
                7,
                3,
                100,
                12,
                1,
                0,
                16,
                1,
                2,
                1,
            ];
            text.push_str(&format!("{major:4} {minor:7} {name}"));
            for v in f {
                text.push_str(&format!(" {v}"));
            }
            text.push('\n');
        }
        fs::write(self.root.join("proc/diskstats"), text).unwrap();
    }
    fn source(&self, clock: &Arc<ManualClock>) -> ProcFsSource {
        ProcFsSource::with_root(self.root.join("proc"))
            .with_block_root(self.block())
            .with_clock(clock.clone())
            .with_wall_clock(Arc::new(FixedWallClock))
    }
    fn two_reads(&self, moves: &[(&str, u64)]) -> SystemSample {
        let clock = Arc::new(ManualClock::default());
        let mut src = self.source(&clock);
        self.write_stats(&[]);
        src.snapshot();
        clock.advance(Duration::from_secs(1));
        self.write_stats(moves);
        src.snapshot().system
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const MIB: u64 = 1024 * 1024 / 512;

fn cells(sys: &SystemSample, name: &str) -> Vec<String> {
    let a = sys.disks.as_ref().unwrap();
    let d = a.devices.iter().find(|d| d.counters.name == name).unwrap();
    diskio::cells(d)
        .into_iter()
        .map(|v| match v {
            srui_sdk::Value::String(s) => s,
            other => format!("{other:?}"),
        })
        .collect()
}
fn report(tag: &str, sys: &SystemSample) -> String {
    let lines = diskio::describe(&sys.disks, 0);
    println!("[{tag}] total: {}", lines.total.text);
    println!("[{tag}] devices: {}", lines.devices.text);
    if let Ok(a) = &sys.disks {
        for d in &a.devices {
            let c = cells(sys, &d.counters.name);
            println!(
                "[{tag}]   {} | {} | {} | r {} | w {} | busy {} | inflight {} | {}",
                c[0], c[1], c[2], c[3], c[4], c[7], c[8], c[13]
            );
        }
    }
    lines.total.text
}
fn total_sum(sys: &SystemSample) -> Option<(Vec<String>, u64)> {
    match diskio::total(sys.disks.as_ref().unwrap()) {
        diskio::Total::Measured { disks, sum } => Some((
            disks.iter().map(|s| s.to_string()).collect(),
            sum.sectors_written,
        )),
        _ => None,
    }
}

/// Builds a v5.15/v6.1-shaped (head iostats `head_iostats`) multipath host:
/// subsystems, controllers (PCIe or fabrics), heads and their paths.
fn nvme_host(tag: &str, head_iostats: &str, fabrics: bool) -> Host {
    let mut h = Host::new(tag);
    let ctrl = |i: u32| {
        if fabrics {
            format!("virtual/nvme-fabrics/ctl/nvme{i}")
        } else {
            format!("pci0000:00/0000:00:0{i}.0/nvme/nvme{i}")
        }
    };
    if fabrics {
        h.device("virtual/nvme-fabrics/ctl", "class/nvme-fabrics");
    }
    for i in 0..2 {
        if !fabrics {
            h.device(&format!("pci0000:00/0000:00:0{i}.0"), "bus/pci");
        }
        h.controller(&ctrl(i));
    }
    h.subsystem("nvme-subsys0", &[&ctrl(0), &ctrl(1)]);
    let mut minor = 0;
    for ns in 1..=2u32 {
        let head = format!("nvme0n{ns}");
        h.disk(
            &head,
            &format!("virtual/nvme-subsystem/nvme-subsys0/{head}"),
            Some("virtual/nvme-subsystem/nvme-subsys0"),
            259,
            minor,
            &[
                ("nsid", &ns.to_string()),
                ("queue/iostats", head_iostats),
                ("wwid", &format!("eui.{ns}")),
            ],
        );
        minor += 1;
        for c in 0..2u32 {
            let path = format!("nvme0c{c}n{ns}");
            h.disk(
                &path,
                &format!("{}/{path}", ctrl(c)),
                Some(&ctrl(c)),
                259,
                minor,
                &[("nsid", &ns.to_string()), ("hidden", "1")],
            );
            minor += 1;
        }
    }
    h
}

/// The devices the host total adds, sorted.
fn added(sys: &SystemSample) -> Vec<String> {
    let mut disks = total_sum(sys).expect("a measured total").0;
    disks.sort();
    disks
}

/// Two namespaces sharing two controllers, over PCIe and over fabrics, on a
/// head that accounts no I/O and on one that does: each path finds the head
/// of its own namespace through the subsystem's controller links and its
/// `nsid`, and the I/O is counted once either way.
#[test]
fn two_namespaces_sharing_two_controllers_find_their_own_heads() {
    for (tag, iostats, fabrics) in [
        ("v6.1-pcie", "0", false),
        ("v5.15-fabrics", "0", true),
        ("v6.2-pcie", "1", false),
        ("v6.2-fabrics", "1", true),
    ] {
        let h = nvme_host(tag, iostats, fabrics);
        let mut moves = vec![
            ("nvme0c0n1", 10 * MIB),
            ("nvme0c1n1", 20 * MIB),
            ("nvme0c0n2", 30 * MIB),
            ("nvme0c1n2", 40 * MIB),
        ];
        if iostats == "1" {
            moves.push(("nvme0n1", 30 * MIB));
            moves.push(("nvme0n2", 70 * MIB));
        }
        let sys = h.two_reads(&moves);
        report(tag, &sys);
        assert_eq!(total_sum(&sys).unwrap().1, 100 * MIB, "{tag}");
        if iostats == "0" {
            assert_eq!(
                added(&sys),
                ["nvme0c0n1", "nvme0c0n2", "nvme0c1n1", "nvme0c1n2"],
                "{tag}"
            );
            for (path, head) in [
                ("nvme0c0n1", "nvme0n1"),
                ("nvme0c1n1", "nvme0n1"),
                ("nvme0c0n2", "nvme0n2"),
                ("nvme0c1n2", "nvme0n2"),
            ] {
                assert_eq!(
                    cells(&sys, path)[1],
                    format!("NVMe multipath path of {head}, which accounts no I/O"),
                    "{tag} {path}"
                );
            }
            assert_eq!(
                cells(&sys, "nvme0n2")[1],
                "NVMe multipath head accounting no I/O on nvme0c0n2, nvme0c1n2",
                "{tag}"
            );
        } else {
            assert_eq!(added(&sys), ["nvme0n1", "nvme0n2"], "{tag}");
            assert_eq!(
                cells(&sys, "nvme0c1n2")[1],
                "NVMe multipath path of nvme0n2"
            );
            assert_eq!(
                cells(&sys, "nvme0c1n2")[2],
                "Not added (multipath path: counted as its head)"
            );
        }
    }
}

/// Two subsystems, each with nsid 1, the second's paths named as if they
/// were the first's: a head is found by the links, never by the name, and
/// a controller of one subsystem never claims for another.
#[test]
fn two_subsystems_with_the_same_nsid_are_told_apart_by_their_links() {
    let mut h = Host::new("same-nsid");
    for s in 0..2u32 {
        let ctrls: Vec<String> = (0..2)
            .map(|c| format!("virtual/nvme-fabrics/ctl/nvme{}", 2 * s + c))
            .collect();
        for c in &ctrls {
            h.controller(c);
        }
        h.subsystem(
            &format!("nvme-subsys{s}"),
            &ctrls.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
        );
        let head = format!("nvme{s}n1");
        h.disk(
            &head,
            &format!("virtual/nvme-subsystem/nvme-subsys{s}/{head}"),
            Some(&format!("virtual/nvme-subsystem/nvme-subsys{s}")),
            259,
            10 * s,
            &[("nsid", "1"), ("queue/iostats", "0")],
        );
        for (i, c) in ctrls.iter().enumerate() {
            let path = format!("nvme0c{}n1{}", i, if s == 1 { "x" } else { "" });
            h.disk(
                &path,
                &format!("{c}/{path}"),
                Some(c),
                259,
                10 * s + 1 + i as u32,
                &[("nsid", "1"), ("hidden", "1")],
            );
        }
    }
    let sys = h.two_reads(&[
        ("nvme0c0n1", MIB),
        ("nvme0c1n1", 2 * MIB),
        ("nvme0c0n1x", 4 * MIB),
        ("nvme0c1n1x", 8 * MIB),
    ]);
    report("same-nsid", &sys);
    assert_eq!(
        cells(&sys, "nvme0c0n1x")[1],
        "NVMe multipath path of nvme1n1, which accounts no I/O"
    );
    assert_eq!(
        cells(&sys, "nvme0c1n1")[1],
        "NVMe multipath path of nvme0n1, which accounts no I/O"
    );
    assert_eq!(
        cells(&sys, "nvme1n1")[1],
        "NVMe multipath head accounting no I/O on nvme0c0n1x, nvme0c1n1x"
    );
    assert_eq!(total_sum(&sys).unwrap().1, 15 * MIB);
}

/// The edges of the rule: a head with no path, a path whose controller its
/// subsystem does not link, a path with no `nsid` or another one, and a
/// path whose own queue accounts no I/O. None is a guess and none reads 0.
#[test]
fn every_unresolved_or_unaccounted_path_makes_the_total_unavailable() {
    // A head with no path (iostats 0) accounts no I/O itself: unavailable.
    let mut h = Host::new("head-no-paths");
    h.subsystem("nvme-subsys0", &[]);
    h.disk(
        "nvme0n1",
        "virtual/nvme-subsystem/nvme-subsys0/nvme0n1",
        Some("virtual/nvme-subsystem/nvme-subsys0"),
        259,
        0,
        &[("nsid", "1"), ("queue/iostats", "0")],
    );
    let sys = h.two_reads(&[]);
    assert_eq!(
        report("head-no-paths", &sys),
        "Host disk total: Unavailable (nvme0n1 accounts no I/O (its queue/iostats is 0), so a \
         total would leave its I/O out)"
    );

    // A path whose controller is not linked from the subsystem.
    let mut h = Host::new("unlinked");
    h.controller("pci0000:00/0000:00:01.0/nvme/nvme0");
    h.controller("pci0000:00/0000:00:02.0/nvme/nvme1");
    h.subsystem("nvme-subsys0", &["pci0000:00/0000:00:01.0/nvme/nvme0"]);
    h.disk(
        "nvme0n1",
        "virtual/nvme-subsystem/nvme-subsys0/nvme0n1",
        Some("virtual/nvme-subsystem/nvme-subsys0"),
        259,
        0,
        &[("nsid", "1"), ("queue/iostats", "0")],
    );
    h.disk(
        "nvme0c0n1",
        "pci0000:00/0000:00:01.0/nvme/nvme0/nvme0c0n1",
        Some("pci0000:00/0000:00:01.0/nvme/nvme0"),
        259,
        1,
        &[("nsid", "1"), ("hidden", "1")],
    );
    h.disk(
        "nvme0c1n1",
        "pci0000:00/0000:00:02.0/nvme/nvme1/nvme0c1n1",
        Some("pci0000:00/0000:00:02.0/nvme/nvme1"),
        259,
        2,
        &[("nsid", "1"), ("hidden", "1")],
    );
    let sys = h.two_reads(&[("nvme0c0n1", MIB), ("nvme0c1n1", MIB)]);
    assert_eq!(
        report("unlinked", &sys),
        "Host disk total: Unavailable (the stacking of nvme0c1n1 is not known (it is a hidden \
         device and no visible device among those read claims it), so whether it is a disk is \
         not known)"
    );

    // A path with no nsid, and one with another nsid than its head.
    for (tag, attrs) in [
        ("no-nsid", vec![("hidden", "1")]),
        ("other-nsid", vec![("hidden", "1"), ("nsid", "2")]),
    ] {
        let mut h = Host::new(tag);
        h.controller("pci0000:00/0000:00:01.0/nvme/nvme0");
        h.subsystem("nvme-subsys0", &["pci0000:00/0000:00:01.0/nvme/nvme0"]);
        h.disk(
            "nvme0n1",
            "virtual/nvme-subsystem/nvme-subsys0/nvme0n1",
            Some("virtual/nvme-subsystem/nvme-subsys0"),
            259,
            0,
            &[("nsid", "1"), ("queue/iostats", "0")],
        );
        h.disk(
            "nvme0c0n1",
            "pci0000:00/0000:00:01.0/nvme/nvme0/nvme0c0n1",
            Some("pci0000:00/0000:00:01.0/nvme/nvme0"),
            259,
            1,
            &attrs,
        );
        let sys = h.two_reads(&[("nvme0c0n1", MIB)]);
        let text = report(tag, &sys);
        assert!(
            text.starts_with(
                "Host disk total: Unavailable (the stacking of nvme0c0n1 is not known"
            ),
            "{tag}: {text}"
        );
    }

    // A path whose own queue accounts no I/O under a head that accounts
    // none: its I/O cannot be counted, and the total says so by name.
    let h = nvme_host("path-iostats-0", "0", false);
    fs::write(
        fs::canonicalize(h.block().join("nvme0c1n1"))
            .unwrap()
            .join("queue/iostats"),
        "0\n",
    )
    .unwrap();
    let sys = h.two_reads(&[("nvme0c0n1", MIB)]);
    assert_eq!(
        report("path-iostats-0", &sys),
        "Host disk total: Unavailable (nvme0c1n1 accounts no I/O (its queue/iostats is 0), so a \
         total would leave its I/O out)"
    );
    assert_eq!(cells(&sys, "nvme0c1n1")[4], diskio::UNACCOUNTED);
}

/// Verification round 3, H1 (probes q04, q04b): a partition shares its
/// disk's queue, so on a queue that accounts no I/O its rates, in-flight
/// count and totals are words, never 0, whether the disk is plain or a
/// multipath head whose paths carry the I/O.
#[test]
fn a_partition_on_a_queue_that_accounts_no_io_states_no_figure() {
    let mut h = Host::new("plain-unaccounted");
    h.device("pci0000:00/0000:00:01.0/nvme/nvme0", "class/nvme");
    h.disk(
        "nvme0n1",
        "pci0000:00/0000:00:01.0/nvme/nvme0/nvme0n1",
        Some("pci0000:00/0000:00:01.0/nvme/nvme0"),
        259,
        0,
        &[("nsid", "1"), ("queue/iostats", "0")],
    );
    h.partition(
        "nvme0n1p1",
        "pci0000:00/0000:00:01.0/nvme/nvme0/nvme0n1",
        259,
        1,
    );
    let sys = h.two_reads(&[]);
    report("plain-unaccounted", &sys);
    for name in ["nvme0n1", "nvme0n1p1"] {
        let cells = cells(&sys, name);
        for column in [3, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
            assert_eq!(cells[column], diskio::UNACCOUNTED, "{name} column {column}");
        }
    }
    assert_eq!(
        cells(&sys, "nvme0n1p1")[2],
        "Not added (partition: counted on its disk)"
    );

    let mut h = nvme_host("head-partition", "0", false);
    h.partition(
        "nvme0n1p1",
        "virtual/nvme-subsystem/nvme-subsys0/nvme0n1",
        259,
        100,
    );
    let sys = h.two_reads(&[("nvme0c0n1", 50 * MIB), ("nvme0c1n1", 50 * MIB)]);
    report("head-partition", &sys);
    let part = cells(&sys, "nvme0n1p1");
    assert_eq!(part[1], "partition of nvme0n1");
    for column in [3, 4, 5, 6, 7, 8, 11, 12] {
        assert_eq!(part[column], diskio::UNACCOUNTED, "column {column}");
    }
    assert_eq!(total_sum(&sys).unwrap().1, 100 * MIB);
}

/// A namespace the kernel hid for another reason than multipath (an
/// unsupported command set) is a hidden device no visible device claims:
/// worded as such, and the total is unavailable, never a guess.
#[test]
fn a_hidden_namespace_that_is_no_multipath_path_is_worded_neutrally() {
    let mut h = Host::new("hidden-ns");
    h.device("pci0000:00/0000:00:01.0/nvme/nvme0", "class/nvme");
    h.disk(
        "nvme0n1",
        "pci0000:00/0000:00:01.0/nvme/nvme0/nvme0n1",
        Some("pci0000:00/0000:00:01.0/nvme/nvme0"),
        259,
        0,
        &[("nsid", "1")],
    );
    h.disk(
        "nvme0n2",
        "pci0000:00/0000:00:01.0/nvme/nvme0/nvme0n2",
        Some("pci0000:00/0000:00:01.0/nvme/nvme0"),
        259,
        1,
        &[("nsid", "2"), ("hidden", "1"), ("size", "0")],
    );
    let sys = h.two_reads(&[("nvme0n1", MIB)]);
    report("hidden-ns", &sys);
    assert_eq!(
        cells(&sys, "nvme0n2")[1],
        "Unavailable: it is a hidden device and no visible device among those read claims it"
    );
    assert!(!cells(&sys, "nvme0n2")[1].contains("multipath"));
}

/// rbd laid out as rbd.c lays it out: `/sys/devices/rbd/0` on the `rbd`
/// bus, the disk at `/sys/devices/rbd/0/block/rbd0`. It is not added; a
/// SCSI disk is.
#[test]
fn rbd_in_its_kernel_layout_is_not_added() {
    let mut h = Host::new("rbd");
    h.device("rbd", "bus/rbd");
    h.device("rbd/0", "bus/rbd");
    h.disk("rbd0", "rbd/0/block/rbd0", Some("rbd/0"), 251, 0, &[]);
    h.partition("rbd0p1", "rbd/0/block/rbd0", 251, 1);
    h.device("pci0000:00/host0/target0:0:0/0:0:0:0", "bus/scsi");
    h.disk(
        "sda",
        "pci0000:00/host0/target0:0:0/0:0:0:0/block/sda",
        Some("pci0000:00/host0/target0:0:0/0:0:0:0"),
        8,
        0,
        &[],
    );
    let sys = h.two_reads(&[("sda", 100 * MIB), ("rbd0", 100 * MIB)]);
    report("rbd", &sys);
    assert_eq!(
        total_sum(&sys).unwrap(),
        (vec!["sda".to_string()], 100 * MIB)
    );
    assert_eq!(cells(&sys, "rbd0")[1], "network block device (rbd bus)");
}

/// Verification round 4, I1 (probe q08): a bio-based stacked parent that
/// accounts I/O whatever its `queue/iostats` says (md before Linux 5.14,
/// bcache on every kernel) does not pass that flag to its partition: the
/// partition stays measured, and so does the stacked device itself.
#[test]
fn a_partition_of_md_or_bcache_stays_measured_whatever_its_parents_flag() {
    for (tag, name, marker) in [("md-5.10", "md0", "md"), ("bcache", "bcache0", "bcache")] {
        let mut h = Host::new(tag);
        h.device("pci0000:00/host0/target0:0:0/0:0:0:0", "bus/scsi");
        h.device("pci0000:00/host0/target0:0:1/0:0:1:0", "bus/scsi");
        h.disk(
            "sda",
            "pci0000:00/host0/target0:0:0/0:0:0:0/block/sda",
            Some("pci0000:00/host0/target0:0:0/0:0:0:0"),
            8,
            0,
            &[],
        );
        h.disk(
            "sdb",
            "pci0000:00/host0/target0:0:1/0:0:1:0/block/sdb",
            Some("pci0000:00/host0/target0:0:1/0:0:1:0"),
            8,
            16,
            &[],
        );
        let dir = h.disk(
            name,
            &format!("virtual/block/{name}"),
            None,
            9,
            0,
            &[("queue/iostats", "0")],
        );
        fs::create_dir_all(dir.join(marker)).unwrap();
        for lower in ["sda", "sdb"] {
            h.rel_link(
                &format!("class/block/{lower}"),
                &dir.join("slaves").join(lower),
            );
        }
        let part = format!("{name}p1");
        h.partition(&part, &format!("virtual/block/{name}"), 259, 0);
        let sys = h.two_reads(&[
            ("sda", 10 * MIB),
            ("sdb", 10 * MIB),
            (name, 10 * MIB),
            (&part, 10 * MIB),
        ]);
        report(tag, &sys);
        assert_eq!(total_sum(&sys).unwrap().1, 20 * MIB, "{tag}");
        assert_eq!(cells(&sys, name)[4], "10.0 MiB/s", "{tag}");
        let partition = cells(&sys, &part);
        assert_eq!(partition[4], "10.0 MiB/s", "{tag}");
        assert_eq!(partition[8], "3", "{tag}: in flight is a level");
        assert_ne!(partition[12], diskio::UNACCOUNTED, "{tag}");
    }
}

/// Verification round 4, X5: a partition of a whole disk whose
/// `queue/iostats` is not `0` or `1`, or cannot be read, is unknown too,
/// and its reason names its disk's attribute, never its own.
#[test]
fn a_partition_of_a_disk_with_an_unusable_flag_is_unknown_and_blames_the_disk() {
    use std::os::unix::fs::PermissionsExt;
    for (tag, value, mode, gap, wording) in [
        (
            "unusable",
            "2",
            0o644,
            TopologyGap::ParentUnusableIostats,
            "Unavailable: it is a partition and its disk's sysfs queue/iostats attribute is not 0 \
             or 1",
        ),
        (
            "denied",
            "1",
            0o000,
            TopologyGap::ParentIostatsUnread(MissingReason::Denied),
            "Denied: it is a partition and reading its disk's sysfs queue/iostats was refused",
        ),
    ] {
        let mut h = Host::new(tag);
        h.device("pci0000:00/host0/target0:0:0/0:0:0:0", "bus/scsi");
        let dir = h.disk(
            "sda",
            "pci0000:00/host0/target0:0:0/0:0:0:0/block/sda",
            Some("pci0000:00/host0/target0:0:0/0:0:0:0"),
            8,
            0,
            &[("queue/iostats", value)],
        );
        h.partition(
            "sda1",
            "pci0000:00/host0/target0:0:0/0:0:0:0/block/sda",
            8,
            1,
        );
        let iostats = dir.join("queue/iostats");
        fs::set_permissions(&iostats, fs::Permissions::from_mode(mode)).unwrap();
        if mode == 0 && fs::read(&iostats).is_ok() {
            // A user mode 0 does not stop (root): not exercised.
            continue;
        }
        let sys = h.two_reads(&[("sda", MIB), ("sda1", MIB)]);
        report(tag, &sys);
        let disks = sys.disks.as_ref().unwrap();
        let sda1 = disks
            .devices
            .iter()
            .find(|device| device.counters.name == "sda1")
            .unwrap();
        assert_eq!(sda1.topology, Err(gap), "{tag}");
        assert_eq!(cells(&sys, "sda1")[1], wording, "{tag}");
        fs::set_permissions(&iostats, fs::Permissions::from_mode(0o644)).unwrap();
    }
}
