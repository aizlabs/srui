//! PX-055 acceptance: host and per-device disk activity, read from a
//! `/proc`-shaped root's `diskstats` and a `/sys/class/block`-shaped tree,
//! turned into rates and a host total by `diskio`, and published as three
//! standard `Text` lines and a standard `Table` whose refreshes are model
//! operations and scalar sets alone (§§6–8, 12, 22, 29).
//!
//! Every host here is constructed in a scratch directory, and its sysfs tree
//! is shaped like the kernel's: `class/block/<name>` is a link to the
//! device's directory, a partition's directory is inside its disk's, and a
//! stacked device lists the devices beneath it in `slaves/`. No test writes
//! to a device: the only writes are to these scratch files, and the Linux
//! live test writes one temporary file.
use srui_process_explorer::diskio::{self, NOT_REPORTED, NOT_TRACKED_FOR_PARTITIONS, WARMING_UP};
use srui_process_explorer::disks::{
    self, DISKS, DISK_DEVICES, DISK_MODEL, DISK_SCOPE, DISK_TABLE, DISK_TOTAL,
};
use srui_process_explorer::procfs::{
    MonotonicClock, ProcFsSource, WallClock, MAX_DISKSTATS_BYTES, MAX_DISKSTATS_LINE_BYTES,
};
use srui_process_explorer::refresh::ProcessView;
use srui_process_explorer::source::*;
use srui_process_explorer::start_from_source;
use srui_sdk::{ItemId, NodeId, Operation, PropertyRef, TextRole, Value, ROLE, TEXT};
use srui_sessiond::Session;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A monotonic clock a test moves by hand, so every interval is exact and a
/// zero interval can happen.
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

/// One device's seventeen `diskstats` counters, in the kernel's order.
type Fields = [u64; 17];

/// Every fixture device's I/Os in flight.
const IN_FLIGHT: u64 = 3;

/// Counters that grow with `step`: reads, sectors read, writes, sectors
/// written, I/O time, discards and flushes, with three I/Os in flight: a
/// level, which every read states whether or not its rates are measured.
fn fields(step: u64) -> Fields {
    [
        10 * step,
        0,
        80 * step,
        5 * step,
        5 * step,
        0,
        160 * step,
        7 * step,
        IN_FLIGHT,
        100 * step,
        12 * step,
        step,
        0,
        16 * step,
        step,
        2 * step,
        step,
    ]
}

/// A scratch host: a `/proc`-shaped root beside a sysfs tree.
struct Host {
    root: PathBuf,
    /// (major, minor, name, fields), in `diskstats` order.
    lines: Vec<(u32, u32, String, Fields)>,
}

impl Host {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(format!(
            "/tmp/srtop-disks-{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        let proc = root.join("proc");
        fs::create_dir_all(proc.join("sys/kernel/random")).unwrap();
        fs::write(proc.join("sys/kernel/hostname"), "fixture-host\n").unwrap();
        fs::write(proc.join("sys/kernel/random/boot_id"), "boot-a\n").unwrap();
        fs::create_dir_all(proc.join("self/ns")).unwrap();
        std::os::unix::fs::symlink("pid:[4026531836]", proc.join("self/ns/pid")).unwrap();
        fs::write(proc.join("uptime"), "273906.42 1000.00\n").unwrap();
        fs::create_dir_all(root.join("sys/class/block")).unwrap();
        fs::create_dir_all(root.join("sys/devices/virtual/block")).unwrap();
        Self {
            root,
            lines: Vec::new(),
        }
    }

    fn proc(&self) -> PathBuf {
        self.root.join("proc")
    }

    fn block_root(&self) -> PathBuf {
        self.root.join("sys/class/block")
    }

    /// Links `class/block/<name>` to `devices/<path>`, as sysfs does, and
    /// writes the device's `dev`.
    fn entry(&self, name: &str, path: &str, major: u32, minor: u32) -> PathBuf {
        let directory = self.root.join("sys/devices").join(path);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("dev"), format!("{major}:{minor}\n")).unwrap();
        let link = self.block_root().join(name);
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(format!("../../devices/{path}"), link).unwrap();
        directory
    }

    fn line(&mut self, major: u32, minor: u32, name: &str, step: u64) -> &mut Self {
        self.lines
            .push((major, minor, name.to_string(), fields(step)));
        self
    }

    /// A whole disk, with its disk sequence number and a WWID.
    fn disk(&mut self, name: &str, major: u32, minor: u32, diskseq: u64) -> &mut Self {
        let directory = self.entry(name, &format!("pci0000:00/{name}"), major, minor);
        fs::write(directory.join("diskseq"), format!("{diskseq}\n")).unwrap();
        fs::create_dir_all(directory.join("device")).unwrap();
        fs::write(directory.join("device/wwid"), format!("naa.{name}\n")).unwrap();
        self.line(major, minor, name, 1)
    }

    /// A partition of `disk`, inside its directory.
    fn partition(&mut self, disk: &str, name: &str, major: u32, minor: u32) -> &mut Self {
        let directory = self.entry(name, &format!("pci0000:00/{disk}/{name}"), major, minor);
        fs::write(directory.join("partition"), "1\n").unwrap();
        self.line(major, minor, name, 1)
    }

    /// A virtual device with `lower` devices beneath it and `markers` (each a
    /// file or directory path with its contents).
    fn virtual_device(
        &mut self,
        name: &str,
        major: u32,
        minor: u32,
        lower: &[&str],
        markers: &[(&str, &str)],
    ) -> &mut Self {
        let directory = self.entry(name, &format!("virtual/block/{name}"), major, minor);
        fs::create_dir_all(directory.join("slaves")).unwrap();
        for below in lower {
            fs::write(directory.join("slaves").join(below), "").unwrap();
        }
        for (marker, contents) in markers {
            let path = directory.join(marker);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        self.line(major, minor, name, 1)
    }

    /// Makes `path` a native NVMe multipath path of `head`, as the kernel's
    /// sysfs shows it (drivers/nvme/host/core.c and multipath.c): the path's
    /// parent device is its controller, the head's parent device is the
    /// subsystem, which links each of its controllers, and both state the
    /// same `nsid`. `path` is `hidden`. No holder link joins them.
    fn claim_path(&self, head: &str, path: &str, nsid: &str) -> &Self {
        let controller = self
            .root
            .join("sys/devices/pci0000:00")
            .join(format!("ctrl-{path}"));
        fs::create_dir_all(&controller).unwrap();
        let entry = |name: &str| fs::canonicalize(self.block_root().join(name)).unwrap();
        let (head_entry, path_entry) = (entry(head), entry(path));
        let _ = fs::remove_dir_all(path_entry.join("device"));
        std::os::unix::fs::symlink(&controller, path_entry.join("device")).unwrap();
        fs::create_dir_all(head_entry.join("device")).unwrap();
        std::os::unix::fs::symlink(
            &controller,
            head_entry.join("device").join(format!("nvme-{path}")),
        )
        .unwrap();
        fs::write(path_entry.join("hidden"), "1\n").unwrap();
        fs::write(path_entry.join("nsid"), format!("{nsid}\n")).unwrap();
        fs::write(head_entry.join("nsid"), format!("{nsid}\n")).unwrap();
        self
    }

    /// Sets `name`'s `queue/iostats`.
    fn iostats(&self, name: &str, value: &str) -> &Self {
        let entry = fs::canonicalize(self.block_root().join(name)).unwrap();
        fs::create_dir_all(entry.join("queue")).unwrap();
        fs::write(entry.join("queue/iostats"), value).unwrap();
        self
    }

    /// The stacked host most tests use: sda with two partitions and LVM on
    /// the second, an md RAID 1 of sdb and sdc, an NVMe namespace with a
    /// partition and a hidden multipath path, a loop device, zram and an
    /// empty optical drive.
    fn stacked() -> Self {
        let mut host = Self::new();
        host.disk("sda", 8, 0, 11)
            .partition("sda", "sda1", 8, 1)
            .partition("sda", "sda2", 8, 2)
            .disk("sdb", 8, 16, 12)
            .disk("sdc", 8, 32, 13)
            .disk("nvme0n1", 259, 0, 14)
            .partition("nvme0n1", "nvme0n1p1", 259, 1)
            .virtual_device("nvme0c0n1", 259, 2, &[], &[("hidden", "1\n")])
            .virtual_device(
                "dm-0",
                253,
                0,
                &["sda2"],
                &[("dm/name", "vg-root\n"), ("dm/uuid", "LVM-abc123\n")],
            )
            .virtual_device("md0", 9, 0, &["sdb", "sdc"], &[("md/level", "raid1\n")])
            .virtual_device("loop0", 7, 0, &[], &[("loop/backing_file", "/var/img\n")])
            .virtual_device("zram0", 252, 0, &[], &[("comp_algorithm", "[lz4]\n")])
            .virtual_device("sr0", 11, 0, &[], &[("size", "0\n")]);
        host.claim_path("nvme0n1", "nvme0c0n1", "1");
        host.publish_stats();
        host
    }

    /// Writes `diskstats` from the lines held.
    fn publish_stats(&self) {
        let mut text = String::new();
        for (major, minor, name, fields) in &self.lines {
            text.push_str(&format!("{major:4} {minor:7} {name}"));
            for field in fields {
                text.push_str(&format!(" {field}"));
            }
            text.push('\n');
        }
        fs::write(self.proc().join("diskstats"), text).unwrap();
    }

    /// Every device's counters at `step`.
    fn step(&mut self, step: u64) {
        for line in &mut self.lines {
            line.3 = fields(step);
        }
        self.publish_stats();
    }

    fn set_fields(&mut self, name: &str, fields: Fields) {
        let line = self.lines.iter_mut().find(|line| line.2 == name).unwrap();
        line.3 = fields;
        self.publish_stats();
    }

    /// Removes a device from `diskstats` and from sysfs.
    fn remove(&mut self, name: &str) {
        self.lines.retain(|line| line.2 != name);
        fs::remove_file(self.block_root().join(name)).unwrap();
        self.publish_stats();
    }

    fn source(&self, clock: &Arc<ManualClock>) -> ProcFsSource {
        ProcFsSource::with_root(self.proc())
            .with_block_root(self.block_root())
            .with_clock(clock.clone())
            .with_wall_clock(Arc::new(FixedWallClock))
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = fs::set_permissions(
            self.proc().join("diskstats"),
            fs::Permissions::from_mode(0o600),
        );
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn activity(system: &SystemSample) -> &DiskActivity {
    system
        .disks
        .as_ref()
        .unwrap_or_else(|gap| panic!("the fixture's disks are readable: {gap:?}"))
}

fn find<'a>(activity: &'a DiskActivity, name: &str) -> &'a DiskDevice {
    activity
        .devices
        .iter()
        .find(|device| device.counters.name == name)
        .unwrap_or_else(|| panic!("{name} was read"))
}

fn text(session: &Session, node: NodeId) -> String {
    session.with_store(
        |store| match store.get_node(node).unwrap().get_property(TEXT) {
            Some(Value::String(text)) => text.clone(),
            other => panic!("{node:?}: {other:?}"),
        },
    )
}

fn role(session: &Session, node: NodeId) -> TextRole {
    session.with_store(
        |store| match store.get_node(node).unwrap().get_property(ROLE) {
            Some(Value::EnumToken(token)) => TextRole::try_from(*token).unwrap(),
            other => panic!("{node:?}: {other:?}"),
        },
    )
}

/// The table as a client holds it: each row's item ID and cells.
fn table(session: &Session) -> Vec<(ItemId, Vec<String>)> {
    session.with_store(|store| {
        let model = store.get_model(DISK_MODEL).unwrap();
        (0..model.item_count())
            .map(|index| {
                let item = model.get_item_by_index(index).unwrap();
                let Value::List(cells) = &item.value else {
                    panic!("{:?}", item.value)
                };
                let cells = cells
                    .iter()
                    .map(|cell| match cell {
                        Value::String(text) => text.clone(),
                        other => panic!("{other:?}"),
                    })
                    .collect();
                (item.item_id, cells)
            })
            .collect()
    })
}

fn row<'a>(rows: &'a [(ItemId, Vec<String>)], name: &str) -> &'a (ItemId, Vec<String>) {
    rows.iter()
        .find(|(_, cells)| cells[0] == name)
        .unwrap_or_else(|| panic!("{name} is listed"))
}

fn operations_since(session: &Session, revision: u64) -> Vec<Operation> {
    session
        .collect_replayed_transactions(revision)
        .unwrap()
        .into_iter()
        .flat_map(|transaction| transaction.operations)
        .map(|op| Operation::try_from(op).unwrap())
        .collect()
}

/// The operations among `operations` that touch the disk section, which must
/// be model operations on its model and scalar sets on its lines: after the
/// shell is created no node of it is created, deleted, moved or cleared.
fn disk_operations(operations: &[Operation]) -> Vec<Operation> {
    let ours = |id: &NodeId| (DISKS.get()..=DISK_TABLE.get()).contains(&id.get());
    operations
        .iter()
        .filter(|operation| match operation {
            Operation::SetProperty { id, property, .. } if ours(id) => {
                assert!(
                    [DISK_SCOPE, DISK_TOTAL, DISK_DEVICES].contains(id)
                        && (*property == TEXT || *property == ROLE),
                    "{operation:?}"
                );
                true
            }
            Operation::ClearProperty { id, .. }
            | Operation::DeleteNode { id, .. }
            | Operation::MoveNode { id, .. }
            | Operation::CreateNode { id, .. }
                if ours(id) =>
            {
                panic!("the disk section is only ever set: {operation:?}")
            }
            Operation::ModelInsert { id, .. }
            | Operation::ModelDelete { id, .. }
            | Operation::ModelUpdate { id, .. }
            | Operation::ModelResetRange { id, .. } => *id == DISK_MODEL,
            Operation::CreateModel { id, .. } if *id == DISK_MODEL => {
                panic!("the disk model is only ever updated: {operation:?}")
            }
            _ => false,
        })
        .cloned()
        .collect()
}

/// A cell or line that states no value: no digit.
fn assert_no_figure(text: &str) {
    assert!(
        !text.chars().any(|c| c.is_ascii_digit()),
        "a state must not read as a figure: {text}"
    );
}

/// The stacking read from sysfs, and the aggregate rule over it: whole disks
/// at the bottom of a stack are added once, and nothing stacked on them, no
/// partition, no loop device, no zram and no hidden path is.
#[test]
fn partitions_and_stacked_devices_are_listed_and_only_bottom_disks_are_added() {
    let mut host = Host::stacked();
    let clock = Arc::new(ManualClock::default());
    let mut source = host.source(&clock);
    let first = source.snapshot().system;
    let first = activity(&first);
    assert!(first.complete());
    assert_eq!(first.devices.len(), 13);
    let kinds: Vec<(String, DiskKind, Vec<String>)> = first
        .devices
        .iter()
        .map(|device| {
            let topology = device.topology.as_ref().unwrap();
            (
                device.counters.name.clone(),
                topology.kind.clone(),
                topology.lower.clone(),
            )
        })
        .collect();
    let partition = |parent: &str| DiskKind::Partition {
        parent: parent.to_string(),
    };
    assert_eq!(
        kinds,
        [
            ("sda".into(), DiskKind::Disk, vec![]),
            ("sda1".into(), partition("sda"), vec![]),
            ("sda2".into(), partition("sda"), vec![]),
            ("sdb".into(), DiskKind::Disk, vec![]),
            ("sdc".into(), DiskKind::Disk, vec![]),
            ("nvme0n1".into(), DiskKind::Disk, vec![]),
            ("nvme0n1p1".into(), partition("nvme0n1"), vec![]),
            (
                "nvme0c0n1".into(),
                DiskKind::HiddenPath {
                    head: Some("nvme0n1".into())
                },
                vec![]
            ),
            (
                "dm-0".into(),
                DiskKind::DeviceMapper {
                    name: Some("vg-root".into())
                },
                vec!["sda2".into()]
            ),
            ("md0".into(), DiskKind::Md, vec!["sdb".into(), "sdc".into()]),
            ("loop0".into(), DiskKind::Loop, vec![]),
            ("zram0".into(), DiskKind::Zram, vec![]),
            ("sr0".into(), DiskKind::NoMedium, vec![]),
        ]
    );
    // Identity: the disk sequence number of the disk (a partition's is its
    // disk's), the WWID, the device-mapper UUID.
    let sda1 = find(first, "sda1").topology.as_ref().unwrap();
    assert_eq!(sda1.diskseq, Some(11));
    let sda = find(first, "sda").topology.as_ref().unwrap();
    assert_eq!(sda.stable_id.as_deref(), Some("wwid naa.sda"));
    let dm = find(first, "dm-0").topology.as_ref().unwrap();
    assert_eq!(dm.stable_id.as_deref(), Some("dm uuid LVM-abc123"));
    for device in &first.devices {
        assert_eq!(device.rate, DiskRate::WarmingUp(NewBaseline::FirstRead));
    }

    // One second later every device moved by one step; the partitions and
    // stacked devices moved too, and none of it is added twice.
    host.step(2);
    clock.advance(Duration::from_secs(1));
    let second = source.snapshot().system;
    let second = activity(&second);
    let diskio::Total::Measured { disks, sum } = diskio::total(second) else {
        panic!("{:?}", diskio::total(second));
    };
    assert_eq!(disks, ["sda", "sdb", "sdc", "nvme0n1"]);
    assert_eq!(
        (sum.reads, sum.sectors_read, sum.writes, sum.sectors_written),
        (4 * 10, 4 * 80, 4 * 5, 4 * 160)
    );
    assert_eq!(sum.elapsed, Duration::from_secs(1));
    assert_eq!(
        diskio::describe(&Ok(second.clone()), 0).total.text,
        "Host disk total (4 disks: sda, sdb, sdc, nvme0n1), over 1.0 s: read 160.0 KiB/s · \
         written 320.0 KiB/s · reads 40.0/s · writes 20.0/s · discarded 32.0 KiB/s · \
         flushes 8.0/s"
    );
}

/// The section through a session: the first sample warms up, the next is
/// measured, and every way a baseline is lost — a zero interval, a device
/// plugged in, removed and back, recreated under its name, a counter reset —
/// warms that device up again and is never a zero rate. On the wire the
/// section changes by model operations and scalar sets alone, a staying
/// device keeps its item ID, and an unchanged sample publishes nothing.
#[test]
fn hotplug_recreation_reset_and_a_zero_interval_start_new_baselines_on_the_wire() {
    let mut host = Host::stacked();
    let clock = Arc::new(ManualClock::default());
    let mut source = host.source(&clock);
    let session = Session::mint();
    let (mut view, _): (ProcessView, _) = start_from_source(&session, &mut source).unwrap();
    session.with_store(|store| {
        let children = store.children_of(srui_process_explorer::COLUMN).unwrap();
        let at = children.iter().position(|id| *id == DISKS).unwrap();
        assert_eq!(
            children[at - 1],
            srui_process_explorer::summary::MEMORY_DETAIL
        );
        assert_eq!(
            store
                .get_node(DISK_TABLE)
                .unwrap()
                .get_property(PropertyRef::COLUMNS),
            Some(&Value::List(disks::headings()))
        );
    });
    let rows = table(&session);
    assert_eq!(rows.len(), 13);
    for (_, cells) in &rows {
        for rate in &cells[3..8] {
            assert_eq!(rate, WARMING_UP);
        }
        // In flight is a level: stated on the first read too.
        assert_eq!(cells[8], IN_FLIGHT.to_string());
        assert_eq!(cells[13], "New baseline: first read");
    }
    assert_eq!(
        text(&session, DISK_TOTAL),
        "Host disk total (4 disks): Warming up (sda: New baseline: first read; no total until \
         every disk has a rate)"
    );
    assert_eq!(text(&session, DISK_SCOPE), diskio::SCOPE_TEXT);
    assert_eq!(
        text(&session, DISK_DEVICES),
        "Devices: 13 read · 4 added to the host total · 9 listed and not added"
    );
    let ids: Vec<ItemId> = rows.iter().map(|(id, _)| *id).collect();

    // Measured.
    host.step(3);
    clock.advance(Duration::from_secs(2));
    let revision = session.current_revision();
    let refreshed = view.refresh(&session, &mut source).unwrap();
    assert_eq!(refreshed.disks, 1);
    let rows = table(&session);
    assert_eq!(rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ids);
    let sda = &row(&rows, "sda").1;
    assert_eq!(
        sda[..14],
        [
            "sda",
            "disk",
            "Added",
            "40.0 KiB/s",
            "80.0 KiB/s",
            "10.0/s",
            "5.0/s",
            "10.0%",
            "3",
            "8.0 KiB/s",
            "2.0/s",
            "120.0 KiB",
            "240.0 KiB",
            "Measured over 2.0 s",
        ]
    );
    assert_eq!(sda[14], "8:0 · diskseq 11 · wwid naa.sda");
    let sda1 = &row(&rows, "sda1").1;
    assert_eq!(sda1[2], "Not added (partition: counted on its disk)");
    assert_eq!(sda1[10], NOT_TRACKED_FOR_PARTITIONS);
    assert_eq!(row(&rows, "dm-0").1[1], "device-mapper vg-root on sda2");
    assert_eq!(row(&rows, "md0").1[1], "md RAID on sdb, sdc");
    assert_eq!(
        row(&rows, "nvme0c0n1").1[1],
        "NVMe multipath path of nvme0n1"
    );
    assert_eq!(
        row(&rows, "loop0").1[2],
        "Not added (loop: counted where its backing file is stored)"
    );
    assert_eq!(row(&rows, "zram0").1[2], "Not added (memory, not storage)");
    assert_eq!(row(&rows, "sr0").1[1], "disk with no medium");
    assert_eq!(row(&rows, "sr0").1[2], "Not added (no medium: size 0)");
    assert!(text(&session, DISK_TOTAL).starts_with(
        "Host disk total (4 disks: sda, sdb, sdc, nvme0n1), over 2.0 s: read 160.0 KiB/s"
    ));
    assert_eq!(role(&session, DISK_TOTAL), TextRole::Body);
    disk_operations(&operations_since(&session, revision));

    // A zero interval: the clock did not move. No rate, and no zero.
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    let rows = table(&session);
    for (_, cells) in &rows {
        for rate in &cells[3..8] {
            assert_eq!(rate, WARMING_UP);
        }
        assert_eq!(cells[13], "New baseline: no time passed between reads");
        assert_eq!(cells[8], IN_FLIGHT.to_string());
    }
    assert_no_figure(
        text(&session, DISK_TOTAL)
            .split("Warming up")
            .nth(1)
            .unwrap(),
    );
    assert!(disk_operations(&operations_since(&session, revision))
        .iter()
        .all(|op| matches!(
            op,
            Operation::ModelUpdate { .. } | Operation::SetProperty { .. }
        )));

    // Measured again from that read; an unchanged host then publishes
    // nothing for the section.
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        row(&table(&session), "sda").1[3],
        "0 B/s",
        "a measured zero is a zero"
    );
    clock.advance(Duration::from_secs(1));
    let revision = session.current_revision();
    let refreshed = view.refresh(&session, &mut source).unwrap();
    assert_eq!(refreshed.disks, 0);
    assert!(disk_operations(&operations_since(&session, revision)).is_empty());

    // Hot-plugged: a new row, warming up; the host total waits for it.
    host.disk("sdd", 8, 48, 15);
    host.publish_stats();
    clock.advance(Duration::from_secs(1));
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    let operations = disk_operations(&operations_since(&session, revision));
    assert!(operations
        .iter()
        .any(|op| matches!(op, Operation::ModelInsert { .. })));
    assert!(!operations
        .iter()
        .any(|op| matches!(op, Operation::ModelDelete { .. })));
    let rows = table(&session);
    assert_eq!(rows.len(), 14);
    let sdd = row(&rows, "sdd").clone();
    assert_eq!(sdd.1[3], WARMING_UP);
    assert_eq!(sdd.1[13], "New baseline: device appeared");
    assert!(!ids.contains(&sdd.0));
    assert_eq!(
        text(&session, DISK_TOTAL),
        "Host disk total (5 disks): Warming up (sdd: New baseline: device appeared; no total \
         until every disk has a rate)"
    );

    // Removed: its row goes; back again later: a new baseline and a new row.
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    host.remove("sdd");
    clock.advance(Duration::from_secs(1));
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    assert!(disk_operations(&operations_since(&session, revision))
        .iter()
        .any(|op| matches!(op, Operation::ModelDelete { .. })));
    assert!(table(&session).iter().all(|(_, cells)| cells[0] != "sdd"));
    host.disk("sdd", 8, 48, 16);
    host.set_fields("sdd", fields(50));
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    let back = row(&table(&session), "sdd").clone();
    assert_eq!(back.1[13], "New baseline: device appeared");
    assert_ne!(back.0, sdd.0, "a device back after removal is a new row");

    // Recreated between two reads: the same name under a new disk sequence
    // number, with counters that went up. A new row and a new baseline.
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    fs::write(host.root.join("sys/devices/pci0000:00/sdd/diskseq"), "17\n").unwrap();
    host.set_fields("sdd", fields(60));
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    let recreated = row(&table(&session), "sdd").clone();
    assert_eq!(recreated.1[13], "New baseline: device was recreated");
    assert_eq!(recreated.1[3], WARMING_UP);
    assert_ne!(recreated.0, back.0);

    // A counter reset on sdb, same device: the same row, a new baseline,
    // and never a huge or negative rate; the next read is measured from the
    // reset.
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    let sdb_id = row(&table(&session), "sdb").0;
    host.set_fields("sdb", fields(0));
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    let reset = row(&table(&session), "sdb").clone();
    assert_eq!(reset.0, sdb_id);
    assert_eq!(
        reset.1[13],
        "New baseline: a counter went back (reset or overflow)"
    );
    assert_eq!(
        reset.1[8],
        IN_FLIGHT.to_string(),
        "a re-baselined device keeps its level"
    );
    for cell in &reset.1[3..8] {
        assert_eq!(cell, WARMING_UP);
    }
    assert!(
        text(&session, DISK_TOTAL).contains("Warming up (sdb: New baseline: a counter went back")
    );
    host.set_fields("sdb", fields(1));
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    let after = row(&table(&session), "sdb").1.clone();
    assert_eq!(after[3], "40.0 KiB/s");
    assert_eq!(after[13], "Measured over 1.0 s");
    // The other staying rows kept their item IDs through all of it.
    let now = table(&session);
    for name in ["sda", "sda1", "dm-0", "md0", "zram0"] {
        let index = [
            "sda",
            "sda1",
            "sda2",
            "sdb",
            "sdc",
            "nvme0n1",
            "nvme0n1p1",
            "nvme0c0n1",
            "dm-0",
            "md0",
            "loop0",
            "zram0",
        ]
        .iter()
        .position(|known| *known == name)
        .unwrap();
        assert_eq!(row(&now, name).0, ids[index], "{name}");
    }

    // A scan whose process list cannot be listed is not a sample: the
    // section keeps what it showed, though diskstats itself was readable.
    let proc = host.proc();
    fs::set_permissions(&proc, fs::Permissions::from_mode(0o100)).unwrap();
    if fs::read_dir(&proc).is_err() {
        host.step(70);
        clock.advance(Duration::from_secs(1));
        let revision = session.current_revision();
        let before = table(&session);
        view.refresh(&session, &mut source).unwrap();
        assert!(disk_operations(&operations_since(&session, revision)).is_empty());
        assert_eq!(table(&session), before);
    } else {
        println!("PX-055: an unlistable root is listable to this user; not exercised");
    }
    fs::set_permissions(&proc, fs::Permissions::from_mode(0o700)).unwrap();

    // A paused view publishes no sample, so no disk figure either.
    view.pause_view(&session).unwrap();
    host.step(80);
    clock.advance(Duration::from_secs(1));
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    assert!(disk_operations(&operations_since(&session, revision)).is_empty());
}

/// A figure that cannot be read, or whose stacking cannot, is a word and
/// never a zero, and the host total never sums part of the host.
#[test]
fn unavailable_denied_and_unknown_figures_are_words_and_the_total_is_never_partial() {
    // No diskstats at all.
    let host = Host::new();
    let clock = Arc::new(ManualClock::default());
    let session = Session::mint();
    start_from_source(&session, &mut host.source(&clock)).unwrap();
    assert_eq!(
        text(&session, DISK_TOTAL),
        "Host disk total: Unavailable (diskstats could not be read)"
    );
    assert_eq!(role(&session, DISK_TOTAL), TextRole::Warning);
    assert!(table(&session).is_empty());

    // Denied (mode 0), then readable again: the first read after a failure
    // warms up, never averaging across the outage.
    let mut host = Host::stacked();
    let mut source = host.source(&clock);
    let session = Session::mint();
    let (mut view, _) = start_from_source(&session, &mut source).unwrap();
    host.step(2);
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(table(&session).len(), 13);
    let stats = host.proc().join("diskstats");
    fs::set_permissions(&stats, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&stats).is_err() {
        clock.advance(Duration::from_secs(1));
        view.refresh(&session, &mut source).unwrap();
        assert_eq!(
            text(&session, DISK_TOTAL),
            "Host disk total: Denied (reading diskstats was refused)"
        );
        assert_eq!(
            text(&session, DISK_DEVICES),
            "Devices: Denied (reading diskstats was refused)"
        );
        assert!(table(&session).is_empty(), "no stale row is kept");
        fs::set_permissions(&stats, fs::Permissions::from_mode(0o600)).unwrap();
        host.step(3);
        clock.advance(Duration::from_secs(1));
        view.refresh(&session, &mut source).unwrap();
        for (_, cells) in table(&session) {
            assert_eq!(cells[13], "New baseline: first read");
        }
    } else {
        // Running as a user mode 0 does not stop (root): the denial is not
        // exercised here, and the rest of the test still runs.
        fs::set_permissions(&stats, fs::Permissions::from_mode(0o600)).unwrap();
        println!("PX-055: diskstats mode 0 is readable to this user; denial not exercised");
    }

    // A line no kernel writes refuses the whole read, and the reason names
    // that line and what is wrong with it, among valid lines too
    // (verification round 1, F2).
    let valid = "   8       0 sda 1 2 3 4 5 6 7 8 9 10 11\n";
    let counters = |count: usize| {
        let counts: Vec<String> = (1..=count).map(|n| n.to_string()).collect();
        format!("   8      16 sdb {}\n", counts.join(" "))
    };
    for (text, line, fault, wording) in [
        (
            "   8       0 sda 1 2 3\n".to_string(),
            1,
            LineFault::TooFewCounters(3),
            "has 3 counters, fewer than 11",
        ),
        (
            format!("{valid}{}", counters(10)),
            2,
            LineFault::TooFewCounters(10),
            "has 10 counters, fewer than 11",
        ),
        (
            format!("{valid}{}", counters(65)),
            2,
            LineFault::TooManyCounters,
            "has more than 64 counters",
        ),
        (
            format!("{valid}   8 16 sdb 1 2 3 4 5 6 7 8 9 10 x\n"),
            2,
            LineFault::BadCounter,
            "has a counter that is not a decimal of 64 bits",
        ),
        (
            "   8       0 sda -1 2 3 4 5 6 7 8 9 10 11\n".to_string(),
            1,
            LineFault::BadCounter,
            "has a counter that is not a decimal of 64 bits",
        ),
        (
            format!("{valid}   8 16 sdb 18446744073709551616 2 3 4 5 6 7 8 9 10 11\n"),
            2,
            LineFault::BadCounter,
            "has a counter that is not a decimal of 64 bits",
        ),
        (
            "   8       0 sé 1 2 3 4 5 6 7 8 9 10 11\n".to_string(),
            1,
            LineFault::BadName,
            "names a device in other than printable ASCII of at most 64 bytes",
        ),
        (
            format!(
                "{valid}   8 16 {} 1 2 3 4 5 6 7 8 9 10 11\n",
                "n".repeat(MAX_DISK_NAME_BYTES + 1)
            ),
            2,
            LineFault::BadName,
            "names a device in other than printable ASCII of at most 64 bytes",
        ),
        (
            "  -8       0 sda 1 2 3 4 5 6 7 8 9 10 11\n".to_string(),
            1,
            LineFault::NoDeviceFields,
            "does not start with a major, a minor and a name",
        ),
        (
            "4294967296 0 sda 1 2 3 4 5 6 7 8 9 10 11\n".to_string(),
            1,
            LineFault::NoDeviceFields,
            "does not start with a major, a minor and a name",
        ),
        (
            format!("{valid}{valid}"),
            2,
            LineFault::Duplicate("sda".into()),
            "lists sda again",
        ),
        (
            format!("{valid}{}\n", "1".repeat(MAX_DISKSTATS_LINE_BYTES + 1)),
            2,
            LineFault::TooLong,
            "is longer than 2048 bytes",
        ),
    ] {
        let host = Host::new();
        fs::write(host.proc().join("diskstats"), &text).unwrap();
        let system = host.source(&clock).snapshot().system;
        assert_eq!(
            system.disks,
            Err(DiskstatsGap {
                gap: FigureGap::Unusable,
                fault: Some((line, fault))
            }),
            "{text:?}"
        );
        let lines = diskio::describe(&system.disks, 0);
        assert_eq!(
            lines.total.text,
            format!("Host disk total: Unavailable (diskstats line {line} {wording})")
        );
        assert_eq!(
            lines.devices.text,
            format!("Devices: Unavailable (diskstats line {line} {wording})")
        );
        assert_eq!(lines.total.role, TextRole::Warning);
    }
    // At the bounds: a 64-byte name and 64 counters are read.
    let host = Host::new();
    fs::write(
        host.proc().join("diskstats"),
        format!(
            "   8 0 {} 1 2 3 4 5 6 7 8 9 10 11\n{}",
            "n".repeat(MAX_DISK_NAME_BYTES),
            counters(64)
        ),
    )
    .unwrap();
    assert_eq!(
        activity(&host.source(&clock).snapshot().system)
            .devices
            .len(),
        2
    );

    // A device with no sysfs entry, or whose entry is another device's: its
    // stacking is unknown, so the total is unavailable and names it.
    let mut host = Host::stacked();
    fs::remove_file(host.block_root().join("sdc")).unwrap();
    fs::write(
        host.root.join("sys/devices/pci0000:00/nvme0n1/dev"),
        "259:9\n",
    )
    .unwrap();
    host.step(1);
    let mut source = host.source(&clock);
    source.snapshot();
    host.step(2);
    clock.advance(Duration::from_secs(1));
    let system = source.snapshot().system;
    let disks = activity(&system);
    assert_eq!(find(disks, "sdc").topology, Err(TopologyGap::NotListed));
    assert_eq!(
        find(disks, "nvme0n1").topology,
        Err(TopologyGap::Mismatch {
            major: 259,
            minor: 9
        })
    );
    let lines = diskio::describe(&system.disks, 0);
    assert_eq!(
        lines.total.text,
        "Host disk total: Unavailable (the stacking of sdc is not known (no sysfs entry by its \
         name), so whether it is a disk is not known; nor is that of 2 other devices)"
    );
    assert!(
        lines.devices.text.ends_with(" · 3 of unknown stacking"),
        "{}",
        lines.devices.text
    );
    assert_eq!(lines.devices.role, TextRole::Warning);
    let cells = diskio::cells(find(disks, "sdc"));
    assert_eq!(
        cells[1],
        Value::from("Unavailable: no sysfs entry by its name")
    );
    assert_eq!(cells[2], Value::from("Unknown"));
    // The rates of a device whose stacking is unknown are still measured.
    assert_eq!(cells[3], Value::from("40.0 KiB/s"));

    // A source with no block root states no stacking at all.
    let host = Host::stacked();
    let system = ProcFsSource::with_root(host.proc()).snapshot().system;
    let disks = activity(&system);
    assert!(disks
        .devices
        .iter()
        .all(|device| device.topology == Err(TopologyGap::NotProvided)));
    assert!(diskio::describe(&system.disks, 0)
        .total
        .text
        .contains("this source reads no sysfs block directory"));
}

/// The kernel's field sets: 11 counters (before 4.18), 15 (discards), 17
/// (flushes) and more (a later kernel's): each read exactly, and a field
/// the kernel did not write is absent, never zero.
#[test]
fn every_kernel_field_set_is_read_exactly_and_an_absent_field_is_not_zero() {
    let host = Host::new();
    fs::write(
        host.proc().join("diskstats"),
        "   8       0 sda 1 2 3 4 5 6 7 8 9 10 11\n\
            8      16 sdb 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15\n\
            8      32 sdc 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17\n\
            8      48 sdd 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20\n\
          259       0 nvme0n1 18446744073709551615 0 18446744073709551615 0 0 0 0 0 0 0 0\n",
    )
    .unwrap();
    let clock = Arc::new(ManualClock::default());
    let system = host.source(&clock).snapshot().system;
    let disks = activity(&system);
    let sda = &find(disks, "sda").counters;
    assert_eq!(
        (
            sda.reads,
            sda.sectors_read,
            sda.writes,
            sda.sectors_written,
            sda.in_flight,
            sda.io_ms
        ),
        (1, 3, 5, 7, 9, 10)
    );
    assert_eq!((sda.discards, sda.flushes), (None, None));
    let sdb = &find(disks, "sdb").counters;
    assert_eq!(
        sdb.discards,
        Some(DiscardCounters {
            completed: 12,
            sectors: 14
        })
    );
    assert_eq!(sdb.flushes, None);
    assert_eq!(find(disks, "sdc").counters.flushes, Some(16));
    assert_eq!(find(disks, "sdd").counters.flushes, Some(16));
    let nvme = &find(disks, "nvme0n1").counters;
    assert_eq!(nvme.reads, u64::MAX);
    // Its bytes pass 64 bits: said to be too large, never wrapped.
    assert_eq!(
        diskio::cells(find(disks, "nvme0n1"))[11],
        Value::from(diskio::TOO_LARGE)
    );
    let cells = diskio::cells(find(disks, "sda"));
    assert_eq!(cells[9], Value::from(NOT_REPORTED));
    assert_eq!(cells[10], Value::from(NOT_REPORTED));
}

/// Devices past the read bound are counted, never read, and the total is
/// unavailable; a file past the byte bound is read in part and says so.
#[test]
fn devices_past_the_read_bound_are_counted_and_the_total_is_not_partial() {
    let host = Host::new();
    let mut text = String::new();
    for minor in 0..(MAX_DISK_DEVICES as u32 + 6) {
        text.push_str(&format!(
            "   7 {minor} loop{minor} 1 2 3 4 5 6 7 8 9 10 11\n"
        ));
    }
    fs::write(host.proc().join("diskstats"), &text).unwrap();
    let clock = Arc::new(ManualClock::default());
    let system = host.source(&clock).snapshot().system;
    let disks = activity(&system);
    assert_eq!(disks.devices.len(), MAX_DISK_DEVICES);
    assert_eq!((disks.not_read, disks.truncated), (6, false));
    assert!(!disks.complete());
    let lines = diskio::describe(&system.disks, 0);
    assert_eq!(
        lines.total.text,
        "Host disk total: Unavailable (6 devices listed past the bound of 1024 were not read, \
         and any may be a disk)"
    );
    assert!(
        lines
            .devices
            .text
            .ends_with(" · 6 more listed and not read (bound 1024)"),
        "{}",
        lines.devices.text
    );
    assert_eq!(lines.devices.role, TextRole::Warning);

    // A file longer than the byte bound: what was read is used, the cut
    // line is not, and the count is a lower bound.
    let line = format!("   7 0 loopX {}\n", "1 ".repeat(63).trim_end());
    let lines_needed = srui_process_explorer::procfs::MAX_DISKSTATS_BYTES as usize / line.len() + 2;
    let mut big = String::new();
    for index in 0..lines_needed {
        big.push_str(&line.replace("loopX", &format!("l{index}")));
    }
    fs::write(host.proc().join("diskstats"), &big).unwrap();
    let system = host.source(&clock).snapshot().system;
    let disks = activity(&system);
    assert!(disks.truncated);
    assert_eq!(disks.devices.len(), MAX_DISK_DEVICES);
    assert!(disks.not_read >= 1);
    let lines = diskio::describe(&system.disks, 0);
    assert!(
        lines.total.text.contains("at least "),
        "{}",
        lines.total.text
    );
    for text in [&lines.total.text, &lines.devices.text] {
        assert!(!text.contains("at least 0 "), "{text}");
    }
}

/// Verification round 1, F3 (probe p07): 1,024 lines of the longest
/// accepted length, newlines included, fit the byte bound and are all read;
/// a read cut past the device bound counts at least one device not read,
/// never 0; a line within the device bound that the byte bound cuts is
/// longer than any kernel line and refuses the read.
#[test]
fn every_line_within_the_device_bound_is_read_whole_and_a_cut_is_never_zero() {
    let host = Host::new();
    let clock = Arc::new(ManualClock::default());
    let longest = |minor: u32| {
        let mut line = format!("   7 {minor} loop{minor} 1 2 3 4 5 6 7 8 9 10");
        while line.len() < MAX_DISKSTATS_LINE_BYTES - 3 {
            line.push(' ');
        }
        line.push_str(" 11");
        assert_eq!(line.len(), MAX_DISKSTATS_LINE_BYTES);
        line + "\n"
    };
    let mut text: String = (0..MAX_DISK_DEVICES as u32).map(longest).collect();
    fs::write(host.proc().join("diskstats"), &text).unwrap();
    let system = host.source(&clock).snapshot().system;
    let disks = activity(&system);
    assert_eq!(disks.devices.len(), MAX_DISK_DEVICES);
    assert_eq!((disks.not_read, disks.truncated), (0, false));
    assert!(disks.complete());
    // One more line past the device bound, cut by the byte bound.
    while text.len() as u64 <= MAX_DISKSTATS_BYTES {
        text.push_str(&longest(9999));
    }
    fs::write(host.proc().join("diskstats"), &text).unwrap();
    let system = host.source(&clock).snapshot().system;
    let disks = activity(&system);
    assert!(disks.truncated);
    assert!(disks.not_read >= 1, "{}", disks.not_read);
    let lines = diskio::describe(&system.disks, 0);
    assert!(
        lines
            .total
            .text
            .starts_with("Host disk total: Unavailable (at least "),
        "{}",
        lines.total.text
    );
    assert!(
        !lines.total.text.contains("at least 0 "),
        "{}",
        lines.total.text
    );
    assert!(
        !lines.devices.text.contains("at least 0 "),
        "{}",
        lines.devices.text
    );
    // The cut falls in the first line past the device bound, with no whole
    // line after the 1,024th: still at least one device not read.
    let mut text: String = (0..MAX_DISK_DEVICES as u32).map(longest).collect();
    text.push_str(&"9".repeat(MAX_DISKSTATS_BYTES as usize - text.len() + 100));
    fs::write(host.proc().join("diskstats"), &text).unwrap();
    let system = host.source(&clock).snapshot().system;
    let disks = activity(&system);
    assert_eq!(
        (disks.devices.len(), disks.not_read, disks.truncated),
        (MAX_DISK_DEVICES, 1, true)
    );
    assert_eq!(
        diskio::describe(&system.disks, 0).total.text,
        "Host disk total: Unavailable (at least 1 device listed past the bound of 1024 was \
         not read, and any may be a disk)"
    );
    // A single line longer than the whole byte bound: refused, named.
    fs::write(
        host.proc().join("diskstats"),
        "1".repeat(MAX_DISKSTATS_BYTES as usize + 10),
    )
    .unwrap();
    assert_eq!(
        host.source(&clock).snapshot().system.disks,
        Err(DiskstatsGap {
            gap: FigureGap::Unusable,
            fault: Some((1, LineFault::TooLong))
        })
    );
}

/// Verification round 1, F4 (probe p01 no-newline): the unterminated last
/// line of a whole file is read like any other, never left unread and
/// stated as no device; an empty file is truly no device.
#[test]
fn an_unterminated_last_line_is_read_and_never_stated_as_none() {
    let host = Host::new();
    let clock = Arc::new(ManualClock::default());
    fs::write(
        host.proc().join("diskstats"),
        "   8 0 sda 1 0 0 0 0 0 0 0 0 0 0\n   8 16 sdb 1 0 0 0 0 0 0 0 4 0 0",
    )
    .unwrap();
    let system = host.source(&clock).snapshot().system;
    let disks = activity(&system);
    assert_eq!(
        disks
            .devices
            .iter()
            .map(|device| (device.counters.name.as_str(), device.counters.in_flight))
            .collect::<Vec<_>>(),
        [("sda", 0), ("sdb", 4)]
    );
    assert!(disks.complete());
    let lines = diskio::describe(&system.disks, 0);
    assert!(
        lines.devices.text.starts_with("Devices: 2 read"),
        "{}",
        lines.devices.text
    );
    // The unterminated line is checked like any other.
    fs::write(
        host.proc().join("diskstats"),
        "   8 0 sda 1 0 0 0 0 0 0 0 0 0 0\n   8 0 sda 1 0 0 0 0 0 0 0 0 0 0",
    )
    .unwrap();
    assert_eq!(
        host.source(&clock).snapshot().system.disks,
        Err(DiskstatsGap {
            gap: FigureGap::Unusable,
            fault: Some((2, LineFault::Duplicate("sda".into())))
        })
    );
    // An empty file lists no device: that is what it says.
    fs::write(host.proc().join("diskstats"), "").unwrap();
    let system = host.source(&clock).snapshot().system;
    assert!(activity(&system).devices.is_empty());
    assert!(activity(&system).complete());
}

/// Verification round 1, F2 (probe p05): every reason a device's stacking
/// is unknown names the actual fault, for the device itself or its disk.
#[test]
fn every_sysfs_fault_names_what_is_wrong() {
    let mut host = Host::new();
    let clock = Arc::new(ManualClock::default());
    // sdf: an entry with no dev attribute.
    host.disk("sdf", 8, 80, 1);
    fs::remove_file(host.root.join("sys/devices/pci0000:00/sdf/dev")).unwrap();
    // sdg1: a partition whose disk's directory has no dev attribute.
    host.partition("nodev", "sdg1", 8, 97);
    // sdh: a dev attribute that is not a major:minor.
    host.disk("sdh", 8, 112, 2);
    fs::write(
        host.root.join("sys/devices/pci0000:00/sdh/dev"),
        "garbage\n",
    )
    .unwrap();
    // sdi1: a partition whose disk's dev is not a major:minor (so sdi's
    // own is not either).
    host.disk("sdi", 8, 128, 3);
    host.partition("sdi", "sdi1", 8, 129);
    fs::write(host.root.join("sys/devices/pci0000:00/sdi/dev"), "x:y\n").unwrap();
    // sdj: another device's dev; sdk: no entry at all.
    host.disk("sdj", 8, 144, 4);
    fs::write(host.root.join("sys/devices/pci0000:00/sdj/dev"), "8:999\n").unwrap();
    host.line(8, 160, "sdk", 1);
    host.publish_stats();
    let system = host.source(&clock).snapshot().system;
    let disks = activity(&system);
    for (name, gap, wording) in [
        (
            "sdf",
            TopologyGap::NoDevAttribute,
            "its sysfs entry has no dev attribute",
        ),
        (
            "sdg1",
            TopologyGap::ParentNoDevAttribute,
            "it is a partition and its disk's sysfs entry has no dev attribute",
        ),
        (
            "sdh",
            TopologyGap::UnusableDev,
            "its sysfs dev attribute is not a major:minor",
        ),
        (
            "sdi1",
            TopologyGap::ParentUnusableDev,
            "it is a partition and its disk's sysfs dev attribute is not a major:minor",
        ),
        (
            "sdj",
            TopologyGap::Mismatch {
                major: 8,
                minor: 999,
            },
            "its sysfs dev attribute names 8:999, another device",
        ),
        ("sdk", TopologyGap::NotListed, "no sysfs entry by its name"),
    ] {
        let device = find(disks, name);
        assert_eq!(device.topology, Err(gap), "{name}");
        assert_eq!(
            diskio::cells(device)[1],
            Value::from(format!("Unavailable: {wording}")),
            "{name}"
        );
    }
    assert_eq!(
        diskio::describe(&system.disks, 0).total.text,
        "Host disk total: Unavailable (the stacking of sdf is not known (its sysfs entry has no \
         dev attribute), so whether it is a disk is not known; nor is that of 6 other devices)"
    );
}

/// Verification round 1, F1 (probe p06): a whole disk with nothing listed
/// beneath it and no hardware behind it (no `device` link) is a virtual
/// disk and is not added: a ZFS volume on a pool whose disk is added would
/// otherwise count every write twice. A disk with hardware behind it
/// (virtio, SCSI, NVMe, Xen: each has a `device` link) is added.
#[test]
fn a_zfs_volume_and_other_virtual_disks_are_not_added_twice() {
    let mut host = Host::new();
    let clock = Arc::new(ManualClock::default());
    // The pool's disk with its ZFS partition, a zvol on the pool, a
    // connected network block device and a virtio disk elsewhere.
    host.disk("sda", 8, 0, 1)
        .partition("sda", "sda1", 8, 1)
        .virtual_device(
            "zd0",
            230,
            0,
            &[],
            &[("size", "20000\n"), ("holders/.keep", "")],
        )
        .virtual_device("nbd0", 43, 0, &[], &[("size", "4096\n")])
        .disk("vda", 254, 0, 2);
    host.publish_stats();
    let mut source = host.source(&clock);
    source.snapshot();
    // A VM writes 100 MiB to zd0; ZFS writes the same 100 MiB to sda1 (sda).
    let mib100 = 100 * 1024 * 1024 / 512;
    let mut written = fields(1);
    written[6] += mib100;
    for name in ["sda", "sda1", "zd0"] {
        host.set_fields(name, written);
    }
    clock.advance(Duration::from_secs(1));
    let system = source.snapshot().system;
    let disks = activity(&system);
    let kind = |name: &str| find(disks, name).topology.as_ref().unwrap().kind.clone();
    assert_eq!(kind("zd0"), DiskKind::Virtual);
    assert_eq!(kind("nbd0"), DiskKind::Virtual);
    assert_eq!(kind("vda"), DiskKind::Disk);
    assert_eq!(kind("sda"), DiskKind::Disk);
    let diskio::Total::Measured { disks: added, sum } = diskio::total(disks) else {
        panic!("{:?}", diskio::total(disks));
    };
    assert_eq!(added, ["sda", "vda"]);
    // sda's 100 MiB once (vda did nothing): never 200 MiB.
    assert_eq!(sum.sectors_written, mib100);
    let total = diskio::describe(&system.disks, 0).total.text;
    assert!(total.contains("(2 disks: sda, vda)"), "{total}");
    assert!(total.contains("written 100.0 MiB/s"), "{total}");
    let cells = diskio::cells(find(disks, "zd0"));
    assert_eq!(cells[1], Value::from("virtual disk (no hardware device)"));
    assert_eq!(
        cells[2],
        Value::from("Not added (virtual block device: it may sit on other disks)")
    );
    // Its own rates are still shown.
    assert_eq!(cells[4], Value::from("100.0 MiB/s"));
}

/// Verification round 2, G1 (probe p06b): an NVMe multipath head before
/// Linux 6.2 accounts no I/O (`queue/iostats` 0) while its hidden paths do,
/// so the paths are added in its place; from 6.2 the head accounts and the
/// paths are not added. A path no head claims, or an unreadable or unusable
/// `queue/iostats`, makes the total unavailable, never 0, and a plain disk
/// accounting no I/O does too.
#[test]
fn an_nvme_multipath_head_that_accounts_no_io_is_replaced_by_its_paths() {
    let clock = Arc::new(ManualClock::default());
    let mib50 = 50 * 1024 * 1024 / 512;
    // v5.15 to v6.1: the head's counters never move; each path writes 50 MiB.
    let shaped = |head_iostats: &str| {
        let mut host = Host::new();
        host.disk("nvme0n1", 259, 0, 1)
            .virtual_device("nvme0c0n1", 259, 1, &[], &[])
            .virtual_device("nvme0c1n1", 259, 2, &[], &[]);
        host.claim_path("nvme0n1", "nvme0c0n1", "1")
            .claim_path("nvme0n1", "nvme0c1n1", "1")
            .iostats("nvme0n1", head_iostats)
            .iostats("nvme0c0n1", "1")
            .iostats("nvme0c1n1", "1");
        host.publish_stats();
        host
    };
    let two_reads = |host: &mut Host, head_moves: bool| {
        let mut source = host.source(&clock);
        source.snapshot();
        let mut path = fields(1);
        path[6] += mib50;
        for name in ["nvme0c0n1", "nvme0c1n1"] {
            host.set_fields(name, path);
        }
        if head_moves {
            let mut head = fields(1);
            head[6] += 2 * mib50;
            host.set_fields("nvme0n1", head);
        }
        clock.advance(Duration::from_secs(1));
        source.snapshot().system
    };
    let mut old = shaped("0\n");
    let system = two_reads(&mut old, false);
    let disks = activity(&system);
    let kind = |disks: &DiskActivity, name: &str| {
        find(disks, name).topology.as_ref().unwrap().kind.clone()
    };
    assert_eq!(kind(disks, "nvme0n1"), DiskKind::MultipathHead);
    assert_eq!(
        kind(disks, "nvme0c0n1"),
        DiskKind::MultipathPath {
            head: "nvme0n1".into()
        }
    );
    let diskio::Total::Measured { disks: added, sum } = diskio::total(disks) else {
        panic!("{:?}", diskio::total(disks));
    };
    assert_eq!(added, ["nvme0c0n1", "nvme0c1n1"]);
    assert_eq!(sum.sectors_written, 2 * mib50);
    let head_cells = diskio::cells(find(disks, "nvme0n1"));
    assert_eq!(
        head_cells[1],
        Value::from("NVMe multipath head accounting no I/O on nvme0c0n1, nvme0c1n1")
    );
    assert_eq!(
        head_cells[2],
        Value::from("Not added (multipath head that accounts no I/O: its paths are added)")
    );
    // Its still counters are not a rate of 0.
    for column in [3, 4, 5, 6, 7, 9, 10] {
        assert_eq!(
            head_cells[column],
            Value::from(diskio::UNACCOUNTED),
            "{column}"
        );
    }
    let path_cells = diskio::cells(find(disks, "nvme0c0n1"));
    assert_eq!(
        path_cells[1],
        Value::from("NVMe multipath path of nvme0n1, which accounts no I/O")
    );
    assert_eq!(path_cells[2], Value::from("Added"));
    assert_eq!(path_cells[4], Value::from("50.0 MiB/s"));
    assert!(diskio::describe(&system.disks, 0)
        .total
        .text
        .contains("(2 disks: nvme0c0n1, nvme0c1n1)"));

    // v6.2 and later: the head accounts, and stands for its paths.
    let mut new = shaped("1\n");
    let system = two_reads(&mut new, true);
    let disks = activity(&system);
    assert_eq!(kind(disks, "nvme0n1"), DiskKind::Disk);
    assert_eq!(
        kind(disks, "nvme0c1n1"),
        DiskKind::HiddenPath {
            head: Some("nvme0n1".into())
        }
    );
    let diskio::Total::Measured { disks: added, sum } = diskio::total(disks) else {
        panic!("{:?}", diskio::total(disks));
    };
    assert_eq!(added, ["nvme0n1"]);
    assert_eq!(sum.sectors_written, 2 * mib50);
    assert_eq!(
        diskio::cells(find(disks, "nvme0c1n1"))[2],
        Value::from("Not added (multipath path: counted as its head)")
    );

    // A hidden path no head claims: unknown, and the total says so.
    let mut orphan = Host::new();
    orphan.disk("nvme0n1", 259, 0, 1).virtual_device(
        "nvme0c0n1",
        259,
        1,
        &[],
        &[("hidden", "1\n")],
    );
    orphan.publish_stats();
    let system = orphan.source(&clock).snapshot().system;
    assert_eq!(
        find(activity(&system), "nvme0c0n1").topology,
        Err(TopologyGap::NoMultipathHead)
    );
    assert_eq!(
        diskio::describe(&system.disks, 0).total.text,
        "Host disk total: Unavailable (the stacking of nvme0c0n1 is not known (it is a hidden \
         device and no visible device among those read claims it), so whether it is a disk is \
         not known)"
    );

    // An unusable or unreadable queue/iostats: unknown, never a guess.
    let old = shaped("2\n");
    let system = old.source(&clock).snapshot().system;
    assert_eq!(
        find(activity(&system), "nvme0n1").topology,
        Err(TopologyGap::UnusableIostats)
    );
    let old = shaped("0\n");
    let iostats = fs::canonicalize(old.block_root().join("nvme0n1"))
        .unwrap()
        .join("queue/iostats");
    fs::set_permissions(&iostats, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(&iostats).is_err() {
        let system = old.source(&clock).snapshot().system;
        assert_eq!(
            find(activity(&system), "nvme0n1").topology,
            Err(TopologyGap::Unread(MissingReason::Denied))
        );
        let total = diskio::describe(&system.disks, 0).total.text;
        assert!(
            total.starts_with("Host disk total: Unavailable (the stacking of nvme0n1"),
            "{total}"
        );
    }
    fs::set_permissions(&iostats, fs::Permissions::from_mode(0o600)).unwrap();

    // A plain disk that accounts no I/O would leave its I/O out: unavailable.
    let mut plain = Host::new();
    plain.disk("sda", 8, 0, 1).disk("sdb", 8, 16, 2);
    plain.iostats("sda", "0\n");
    plain.publish_stats();
    let mut source = plain.source(&clock);
    source.snapshot();
    plain.step(2);
    clock.advance(Duration::from_secs(1));
    let system = source.snapshot().system;
    let lines = diskio::describe(&system.disks, 0);
    assert_eq!(
        lines.total.text,
        "Host disk total: Unavailable (sda accounts no I/O (its queue/iostats is 0), so a total \
         would leave its I/O out)"
    );
    assert!(
        lines.devices.text.ends_with(" · 1 accounting no I/O"),
        "{}",
        lines.devices.text
    );
    assert_eq!(lines.total.role, TextRole::Warning);
    // Accounting off alone turns the devices line to a warning (round 3).
    assert_eq!(lines.devices.role, TextRole::Warning);
    let cells = diskio::cells(find(activity(&system), "sda"));
    assert_eq!(cells[2], Value::from("Unknown (its queue accounts no I/O)"));
    // Every figure of a still queue is a word: rates, in flight, totals.
    for column in [3, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
        assert_eq!(cells[column], Value::from(diskio::UNACCOUNTED), "{column}");
    }

    // Two disks accounting no I/O: the reason names one and counts the other.
    let mut both = Host::new();
    both.disk("sda", 8, 0, 1).disk("sdb", 8, 16, 2);
    both.iostats("sda", "0\n").iostats("sdb", "0\n");
    both.publish_stats();
    let system = both.source(&clock).snapshot().system;
    assert_eq!(
        diskio::describe(&system.disks, 0).total.text,
        "Host disk total: Unavailable (sda accounts no I/O (its queue/iostats is 0), so a total \
         would leave its I/O out; nor does 1 other device)"
    );
}

/// Verification round 2, G2 (probe p06c): Ceph RBD registers its disk with
/// a parent device on the `rbd` bus, so it has a `device` link; it is a
/// network block device, read from that bus and never from its name, and
/// is not added, so a hyperconverged host does not count an OSD write
/// twice. A disk on another bus (virtio) is added.
#[test]
fn an_rbd_disk_is_a_network_block_device_and_is_not_added() {
    let mut host = Host::new();
    let clock = Arc::new(ManualClock::default());
    host.disk("sda", 8, 0, 1)
        .disk("rbd0", 251, 0, 2)
        .disk("vda", 254, 0, 3);
    let bus = |name: &str, bus: &str| {
        let bus_dir = host.root.join("sys/bus").join(bus);
        fs::create_dir_all(&bus_dir).unwrap();
        let entry = fs::canonicalize(host.block_root().join(name)).unwrap();
        std::os::unix::fs::symlink(&bus_dir, entry.join("device/subsystem")).unwrap();
    };
    bus("rbd0", "rbd");
    bus("vda", "virtio");
    host.publish_stats();
    let mut source = host.source(&clock);
    source.snapshot();
    let mib100 = 100 * 1024 * 1024 / 512;
    let mut written = fields(1);
    written[6] += mib100;
    host.set_fields("sda", written);
    host.set_fields("rbd0", written);
    clock.advance(Duration::from_secs(1));
    let system = source.snapshot().system;
    let disks = activity(&system);
    assert_eq!(
        find(disks, "rbd0").topology.as_ref().unwrap().kind,
        DiskKind::NetworkBlock { bus: "rbd".into() }
    );
    let diskio::Total::Measured { disks: added, sum } = diskio::total(disks) else {
        panic!("{:?}", diskio::total(disks));
    };
    assert_eq!(added, ["sda", "vda"]);
    assert_eq!(sum.sectors_written, mib100);
    let cells = diskio::cells(find(disks, "rbd0"));
    assert_eq!(cells[1], Value::from("network block device (rbd bus)"));
    assert_eq!(
        cells[2],
        Value::from("Not added (network block device: it may sit on disks of this host)")
    );
    assert_eq!(cells[4], Value::from("100.0 MiB/s"));
}

#[cfg(target_os = "linux")]
mod live {
    use super::*;
    use std::io::Write;

    /// The most this test writes: one temporary file, never a device.
    const WRITE_BYTES: usize = 16 * 1024 * 1024;

    /// The sectors written by the devices the host total adds, from one
    /// sample.
    fn counted_written(activity: &DiskActivity) -> u64 {
        activity
            .devices
            .iter()
            .filter(|device| diskio::counted(&device.topology) == diskio::Counted::Yes)
            .map(|device| device.counters.sectors_written)
            .sum()
    }

    /// PX-055 on a real kernel: the live source reads every device of
    /// `/proc/diskstats` with its stacking from `/sys/class/block`, and a
    /// bounded write of a temporary file (fsync'd) moves the counted disks'
    /// write counters by at least its size and shows a measured write rate.
    #[test]
    fn bounded_temporary_file_activity_moves_the_live_counters() {
        let kernel = fs::read_to_string("/proc/diskstats").expect("a Linux host has diskstats");
        let mut source = ProcFsSource::live();
        let before = source.snapshot().system;
        let before = activity(&before).clone();
        assert_eq!(
            before.devices.len(),
            kernel.lines().count().min(MAX_DISK_DEVICES),
            "every device the kernel lists is read"
        );
        for device in &before.devices {
            assert_eq!(device.rate, DiskRate::WarmingUp(NewBaseline::FirstRead));
            let topology = device
                .topology
                .as_ref()
                .unwrap_or_else(|gap| panic!("{}: {gap:?}", device.counters.name));
            // Added exactly where hardware is behind a whole disk
            // (verification round 1, F1).
            let hardware =
                fs::metadata(format!("/sys/class/block/{}/device", device.counters.name)).is_ok();
            if diskio::counted(&device.topology) == diskio::Counted::Yes {
                assert!(
                    hardware,
                    "{} is added with no device link",
                    device.counters.name
                );
            }
            if topology.kind == DiskKind::Virtual {
                assert!(!hardware, "{} has a device link", device.counters.name);
            }
            if fs::metadata(format!(
                "/sys/class/block/{}/partition",
                device.counters.name
            ))
            .is_ok()
            {
                assert!(matches!(topology.kind, DiskKind::Partition { .. }));
            }
            println!(
                "PX-055 live device: {} {}:{} {:?} lower={:?} diskseq={:?} -> {:?}",
                device.counters.name,
                device.counters.major,
                device.counters.minor,
                topology.kind,
                topology.lower,
                topology.diskseq,
                diskio::counted(&device.topology)
            );
        }

        // Bounded temporary-file activity, synced to storage, removed after.
        let path = std::env::temp_dir().join(format!("srtop-px055-live-{}", std::process::id()));
        {
            let mut file = fs::File::create(&path).unwrap();
            let chunk = vec![0x5Au8; 1024 * 1024];
            for _ in 0..WRITE_BYTES / chunk.len() {
                file.write_all(&chunk).unwrap();
            }
            file.sync_all().unwrap();
        }
        fs::remove_file(&path).unwrap();
        std::thread::sleep(Duration::from_millis(200));

        let after = source.snapshot().system;
        let after = activity(&after);
        let written = counted_written(after).saturating_sub(counted_written(&before));
        println!(
            "PX-055 live: counted disks wrote {written} sectors ({} bytes) around a {WRITE_BYTES} \
             byte fsync'd temporary file",
            written * 512
        );
        assert!(
            written * 512 >= WRITE_BYTES as u64,
            "the counted disks' write counters moved by {written} sectors"
        );
        match diskio::total(after) {
            diskio::Total::Measured { disks, sum } => {
                assert!(sum.sectors_written * 512 >= WRITE_BYTES as u64);
                println!("PX-055 live total: {disks:?} {sum:?}");
            }
            other => panic!("the live host total is measured: {other:?}"),
        }
        let lines = diskio::describe(&Ok(after.clone()), 0);
        for line in lines.lines() {
            println!("PX-055 live line: {}", line.text);
        }
        // Published through a session, as a client receives it.
        let session = Session::mint();
        let mut live = ProcFsSource::live();
        let (mut view, _) = start_from_source(&session, &mut live).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        view.refresh(&session, &mut live).unwrap();
        for (_, cells) in table(&session) {
            println!("PX-055 live row: {}", cells.join(" | "));
        }
        assert!(text(&session, DISK_TOTAL).starts_with("Host disk total ("));
        assert!(!text(&session, DISK_TOTAL).contains("Unavailable"));
    }
}
