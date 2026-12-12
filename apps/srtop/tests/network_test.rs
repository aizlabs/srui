//! PX-056 acceptance: host and per-interface network activity, read from a
//! `/proc`-shaped root's `net/dev` and a `/sys/class/net`-shaped tree,
//! turned into rates and a host total by `netio`, and published as three
//! standard `Text` lines and a standard `Table` whose refreshes are model
//! operations and scalar sets alone (§§6–8, 12, 22, 29). These are host and
//! interface figures, never per-process ones.
//!
//! Every host here is built in a scratch directory, and its sysfs tree is
//! shaped like the kernel's as observed on Linux 6.10 (the run directory's
//! `impl-linux-sysfs-net-*.txt` snapshots): `class/net/<name>` links to the
//! interface's directory under `devices/`, `uevent` states `INTERFACE`,
//! `IFINDEX` and, for some kinds, `DEVTYPE`; a stacked interface has one
//! `lower_<name>` link per interface beneath it and each of those an
//! `upper_<name>` link back; hardware has a `device` link whose `subsystem`
//! names its bus; an enslaved interface has a `master` link; `class/net`
//! also holds the plain file `bonding_masters`. Nothing here opens a socket
//! except the Linux live test's own bounded loopback transfer.
use srui_process_explorer::netio::{self, Counted, Total};
use srui_process_explorer::network::{
    self, NETWORK, NETWORK_INTERFACES, NETWORK_MODEL, NETWORK_SCOPE, NETWORK_TABLE, NETWORK_TOTAL,
};
use srui_process_explorer::procfs::{
    MonotonicClock, ProcFsSource, WallClock, MAX_NETDEV_BYTES, MAX_NETDEV_LINE_BYTES,
};
use srui_process_explorer::refresh::ProcessView;
use srui_process_explorer::source::*;
use srui_process_explorer::start_from_source;
use srui_sdk::{ItemId, NodeId, Operation, PropertyRef, TextRole, Value, ROLE, TEXT};
use srui_sessiond::Session;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A monotonic clock a test moves by hand.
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

/// The two header lines every kernel writes (`dev_seq_show`,
/// net/core/net-procfs.c).
const HEADER: &str =
    "Inter-|   Receive                                                |  Transmit\n \
     face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs \
     drop fifo colls carrier compressed\n";

/// What one fixture interface is.
#[derive(Debug, Clone)]
struct Spec {
    name: String,
    ifindex: u32,
    iflink: u32,
    flags: u32,
    devtype: Option<&'static str>,
    /// The bus of the hardware behind it, where there is any.
    bus: Option<&'static str>,
    lower: Vec<&'static str>,
    master: Option<&'static str>,
    tun_flags: Option<u32>,
    /// The link type (`type`, an `ARPHRD_*`): 1, Ethernet, unless set.
    link_type: u32,
    /// The hardware's device directory under `devices/pci0000:00`, where
    /// several interfaces share one (a PF, its uplink and representors).
    device: Option<&'static str>,
    /// For an SR-IOV virtual function, its physical function's device
    /// directory (`device/physfn`).
    physfn: Option<&'static str>,
    /// Further attributes (`phys_port_name`, `phys_switch_id`).
    attributes: Vec<(&'static str, &'static str)>,
}

impl Spec {
    fn new(name: &str, ifindex: u32) -> Self {
        Self {
            name: name.to_string(),
            ifindex,
            iflink: ifindex,
            flags: 0x1003,
            devtype: None,
            bus: None,
            lower: Vec::new(),
            master: None,
            tun_flags: None,
            link_type: 1,
            device: None,
            physfn: None,
            attributes: Vec::new(),
        }
    }
    /// Hardware on `bus` in the shared device directory `device`.
    fn on(name: &str, ifindex: u32, bus: &'static str, device: &'static str) -> Self {
        Self {
            bus: Some(bus),
            device: Some(device),
            ..Self::new(name, ifindex)
        }
    }
    fn attribute(mut self, attribute: &'static str, value: &'static str) -> Self {
        self.attributes.push((attribute, value));
        self
    }
    fn hardware(name: &str, ifindex: u32, bus: &'static str) -> Self {
        Self {
            bus: Some(bus),
            ..Self::new(name, ifindex)
        }
    }
    fn stacked(
        name: &str,
        ifindex: u32,
        devtype: Option<&'static str>,
        lower: &[&'static str],
    ) -> Self {
        Self {
            devtype,
            lower: lower.to_vec(),
            ..Self::new(name, ifindex)
        }
    }
    fn iflink(mut self, iflink: u32) -> Self {
        self.iflink = iflink;
        self
    }
    fn master(mut self, master: &'static str) -> Self {
        self.master = Some(master);
        self
    }
    fn devtype(mut self, devtype: &'static str) -> Self {
        self.devtype = Some(devtype);
        self
    }
}

/// One interface's four counters: received bytes and packets, sent bytes
/// and packets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Counts {
    rx_bytes: u64,
    rx_packets: u64,
    tx_bytes: u64,
    tx_packets: u64,
}

/// Counters that grow with `step`: 1500-byte packets in, 500-byte packets
/// out, so bytes and packets never coincide.
fn counts(step: u64) -> Counts {
    Counts {
        rx_bytes: 1500 * step,
        rx_packets: step,
        tx_bytes: 1000 * step,
        tx_packets: 2 * step,
    }
}

/// A scratch host: a `/proc`-shaped root beside a sysfs tree.
struct Host {
    root: PathBuf,
    /// Each interface and its counters, in `net/dev` order.
    lines: Vec<(Spec, Counts)>,
}

impl Host {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(format!(
            "/tmp/srtop-network-{}-{nonce}-{}",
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
        symlink("pid:[4026531836]", proc.join("self/ns/pid")).unwrap();
        fs::write(proc.join("uptime"), "273906.42 1000.00\n").unwrap();
        fs::create_dir_all(proc.join("net")).unwrap();
        fs::create_dir_all(root.join("sys/class/net")).unwrap();
        fs::create_dir_all(root.join("sys/devices/virtual/net")).unwrap();
        fs::create_dir_all(root.join("sys/bus/pci")).unwrap();
        fs::create_dir_all(root.join("sys/bus/virtio")).unwrap();
        fs::create_dir_all(root.join("sys/bus/usb")).unwrap();
        // Not an interface: a plain file the bonding driver adds.
        fs::write(root.join("sys/class/net/bonding_masters"), "bond0\n").unwrap();
        Self {
            root,
            lines: Vec::new(),
        }
    }

    fn proc(&self) -> PathBuf {
        self.root.join("proc")
    }

    fn net_root(&self) -> PathBuf {
        self.root.join("sys/class/net")
    }

    /// The interface's directory under `devices/`, relative to it.
    fn path(spec: &Spec) -> String {
        match spec.bus {
            Some(_) => format!("{}/net/{}", Self::device_path(spec), spec.name),
            None => format!("virtual/net/{}", spec.name),
        }
    }

    /// The hardware's device directory, relative to `devices/`.
    fn device_path(spec: &Spec) -> String {
        match spec.device {
            Some(device) => format!("pci0000:00/{device}"),
            None => format!("pci0000:00/nic{}", spec.ifindex),
        }
    }

    fn directory(&self, spec: &Spec) -> PathBuf {
        self.root.join("sys/devices").join(Self::path(spec))
    }

    /// Writes the interface's sysfs entry, as the kernel lays it out.
    fn create(&self, spec: &Spec) {
        let directory = self.directory(spec);
        fs::create_dir_all(directory.join("statistics")).unwrap();
        let mut uevent = format!("INTERFACE={}\nIFINDEX={}\n", spec.name, spec.ifindex);
        if let Some(devtype) = spec.devtype {
            uevent = format!("DEVTYPE={devtype}\n{uevent}");
        }
        fs::write(directory.join("uevent"), uevent).unwrap();
        fs::write(directory.join("ifindex"), format!("{}\n", spec.ifindex)).unwrap();
        fs::write(directory.join("iflink"), format!("{}\n", spec.iflink)).unwrap();
        fs::write(directory.join("flags"), format!("0x{:x}\n", spec.flags)).unwrap();
        fs::write(directory.join("type"), format!("{}\n", spec.link_type)).unwrap();
        for (attribute, value) in &spec.attributes {
            fs::write(directory.join(attribute), format!("{value}\n")).unwrap();
        }
        if let Some(bus) = spec.bus {
            let device = self.root.join("sys/devices").join(Self::device_path(spec));
            fs::create_dir_all(self.root.join("sys/bus").join(bus)).unwrap();
            let _ = fs::remove_file(device.join("subsystem"));
            symlink(
                self.root.join("sys/bus").join(bus),
                device.join("subsystem"),
            )
            .unwrap();
            // `<device>/net/<name>/device` leads two levels up, to the device.
            symlink("../..", directory.join("device")).unwrap();
            if let Some(physfn) = spec.physfn {
                let _ = fs::remove_file(device.join("physfn"));
                symlink(
                    self.root.join("sys/devices/pci0000:00").join(physfn),
                    device.join("physfn"),
                )
                .unwrap();
            }
        }
        for lower in &spec.lower {
            symlink(
                format!("../{lower}"),
                directory.join(format!("lower_{lower}")),
            )
            .unwrap();
        }
        if let Some(master) = spec.master {
            symlink(format!("../{master}"), directory.join("master")).unwrap();
            symlink(
                format!("../{master}"),
                directory.join(format!("upper_{master}")),
            )
            .unwrap();
        }
        if let Some(flags) = spec.tun_flags {
            fs::write(directory.join("tun_flags"), format!("0x{flags:x}\n")).unwrap();
        }
        let link = self.net_root().join(&spec.name);
        let _ = fs::remove_file(&link);
        symlink(format!("../../devices/{}", Self::path(spec)), link).unwrap();
    }

    fn add(&mut self, spec: Spec) -> &mut Self {
        self.create(&spec);
        self.lines.push((spec, counts(1)));
        self
    }

    /// Writes `net/dev` from the lines held, as the kernel prints it.
    fn publish(&self) {
        let mut text = HEADER.to_string();
        for (spec, counts) in &self.lines {
            text.push_str(&format!(
                "{:>6}: {:7} {:7} 0 0 0 0 0 0 {:8} {:7} 0 0 0 0 0 0\n",
                spec.name, counts.rx_bytes, counts.rx_packets, counts.tx_bytes, counts.tx_packets
            ));
        }
        fs::write(self.proc().join("net/dev"), text).unwrap();
    }

    /// Every interface's counters at `step`, and `extra` times as much on
    /// every interface that is not hardware, so a sum that took any of them
    /// would show it.
    fn step(&mut self, step: u64, extra: u64) {
        for (spec, counters) in &mut self.lines {
            *counters = counts(if spec.bus.is_some() {
                step
            } else {
                step * extra
            });
        }
        self.publish();
    }

    fn set(&mut self, name: &str, counters: Counts) {
        self.lines
            .iter_mut()
            .find(|(spec, _)| spec.name == name)
            .unwrap()
            .1 = counters;
        self.publish();
    }

    fn spec(&self, name: &str) -> Spec {
        self.lines
            .iter()
            .find(|(spec, _)| spec.name == name)
            .unwrap()
            .0
            .clone()
    }

    /// Renames an interface as the kernel does: the same directory (so the
    /// same inode) under its new name, the same index, a new class link.
    fn rename(&mut self, old: &str, new: &str) {
        let spec = self.spec(old);
        let renamed = Spec {
            name: new.to_string(),
            ..spec.clone()
        };
        fs::rename(self.directory(&spec), self.directory(&renamed)).unwrap();
        fs::remove_file(self.net_root().join(old)).unwrap();
        symlink(
            format!("../../devices/{}", Self::path(&renamed)),
            self.net_root().join(new),
        )
        .unwrap();
        fs::write(
            self.directory(&renamed).join("uevent"),
            format!("INTERFACE={new}\nIFINDEX={}\n", renamed.ifindex),
        )
        .unwrap();
        self.lines
            .iter_mut()
            .find(|(spec, _)| spec.name == old)
            .unwrap()
            .0 = renamed;
        self.publish();
    }

    /// Removes an interface from `net/dev` and from sysfs.
    fn remove(&mut self, name: &str) {
        let spec = self.spec(name);
        fs::remove_dir_all(self.directory(&spec)).unwrap();
        fs::remove_file(self.net_root().join(name)).unwrap();
        self.lines.retain(|(spec, _)| spec.name != name);
        self.publish();
    }

    /// Removes an interface and creates it again under `spec`, with fresh
    /// counters, where it was in `net/dev`. Its directory is a new one.
    fn recreate(&mut self, spec: Spec, counters: Counts) {
        let at = self
            .lines
            .iter()
            .position(|(old, _)| old.name == spec.name)
            .unwrap();
        let old = self.lines[at].0.clone();
        // Keep the old directory's inode alive until the new one exists, so
        // the file system cannot hand the same inode back.
        let parked = self.root.join(format!("parked-{}", spec.name));
        fs::rename(self.directory(&old), &parked).unwrap();
        fs::remove_file(self.net_root().join(&old.name)).unwrap();
        self.create(&spec);
        fs::remove_dir_all(parked).unwrap();
        self.lines[at] = (spec, counters);
        self.publish();
    }

    fn source(&self, clock: &Arc<ManualClock>) -> ProcFsSource {
        ProcFsSource::with_root(self.proc())
            .with_net_root(self.net_root())
            .with_clock(clock.clone())
            .with_wall_clock(Arc::new(FixedWallClock))
    }

    /// The interfaces the Linux probe found in a container network
    /// namespace given NET_ADMIN (`impl-linux-sysfs-net-stacked.txt`), with
    /// hardware in place of the dummies that stood in for it there, and the
    /// host namespace's virtio NIC (`impl-linux-sysfs-net-hostns.txt`):
    ///
    /// * `eth0` (virtio), a port of the bridge `br0`;
    /// * `eth1` and `eth2` (PCI), slaves of `bond0`; `bond0.100`, a VLAN on
    ///   the bond; `mv0`, a macvlan on `eth0`; `vx0`, a VXLAN bound to
    ///   `eth0`;
    /// * `wlan0` (USB), on its own;
    /// * `va`/`vb`, a veth pair, `vb` a port of `br0`; `tap0`, `tun0`,
    ///   `wg0`, `dummy0`, the fallback tunnel `tunl0` (`iflink` 0);
    /// * `lan1`, hardware whose `iflink` names `eth0`: carried by it;
    /// * `lo`.
    fn stacked() -> Self {
        let mut host = Self::new();
        host.add(Spec {
            flags: 0x9,
            ..Spec::new("lo", 1)
        })
        .add(Spec::hardware("eth0", 2, "virtio").master("br0"))
        .add(Spec::hardware("eth1", 3, "pci").master("bond0"))
        .add(Spec::hardware("eth2", 4, "pci").master("bond0"))
        .add(Spec::stacked("bond0", 5, Some("bond"), &["eth1", "eth2"]))
        .add(Spec::stacked("bond0.100", 6, Some("vlan"), &["bond0"]).iflink(5))
        .add(Spec::stacked("br0", 7, Some("bridge"), &["eth0", "vb"]))
        .add(Spec::stacked("mv0", 8, None, &["eth0"]).iflink(2))
        .add(Spec::stacked("vx0", 9, Some("vxlan"), &["eth0"]))
        .add(Spec::hardware("wlan0", 10, "usb").devtype("wlan"))
        .add(Spec::new("va", 11).iflink(12))
        .add(Spec::new("vb", 12).iflink(11).master("br0"))
        .add(Spec {
            tun_flags: Some(0x1802),
            ..Spec::new("tap0", 13)
        })
        .add(Spec {
            tun_flags: Some(0x1801),
            flags: 0x1091,
            ..Spec::new("tun0", 14)
        })
        .add(Spec::new("wg0", 15).devtype("wireguard"))
        .add(Spec::new("dummy0", 16))
        .add(Spec {
            flags: 0x80,
            ..Spec::new("tunl0", 17).iflink(0)
        })
        .add(Spec::hardware("lan1", 18, "pci").iflink(2));
        host.publish();
        host
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = fs::set_permissions(
            self.proc().join("net/dev"),
            fs::Permissions::from_mode(0o600),
        );
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn activity(system: &SystemSample) -> &NetActivity {
    system
        .network
        .as_ref()
        .unwrap_or_else(|gap| panic!("the fixture's net/dev is readable: {gap:?}"))
}

fn find<'a>(activity: &'a NetActivity, name: &str) -> &'a NetInterface {
    activity
        .interfaces
        .iter()
        .find(|interface| interface.counters.name == name)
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

/// The interface table as a client holds it: each row's item ID and cells.
fn table(session: &Session) -> Vec<(ItemId, Vec<String>)> {
    session.with_store(|store| {
        let model = store.get_model(NETWORK_MODEL).unwrap();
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

/// The operations among `operations` that touch the network section: model
/// operations on its model and scalar sets on its lines only.
fn network_operations(operations: &[Operation]) -> Vec<Operation> {
    let ours = |id: &NodeId| (NETWORK.get()..=NETWORK_TABLE.get()).contains(&id.get());
    operations
        .iter()
        .filter(|operation| match operation {
            Operation::SetProperty { id, property, .. } if ours(id) => {
                assert!(
                    [NETWORK_SCOPE, NETWORK_TOTAL, NETWORK_INTERFACES].contains(id)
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
                panic!("the network section is only ever set: {operation:?}")
            }
            Operation::ModelInsert { id, .. }
            | Operation::ModelDelete { id, .. }
            | Operation::ModelUpdate { id, .. }
            | Operation::ModelResetRange { id, .. } => *id == NETWORK_MODEL,
            Operation::CreateModel { id, .. } if *id == NETWORK_MODEL => {
                panic!("the network model is only ever updated: {operation:?}")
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

/// The kinds read from sysfs, and the aggregate rule over them: hardware
/// with nothing beneath it is added once (bond slaves and bridge ports
/// included); loopback, every stacked interface, every virtual one and
/// carried hardware are listed and not added, so traffic on them, however
/// large, never reaches the total.
#[test]
fn stacked_and_virtual_interfaces_are_listed_and_only_hardware_is_added() {
    let mut host = Host::stacked();
    let clock = Arc::new(ManualClock::default());
    let mut source = host.source(&clock);
    let first = source.snapshot().system;
    let first = activity(&first).clone();
    assert_eq!(first.interfaces.len(), 18);
    assert_eq!(
        first.sysfs,
        SysfsCheck::Matches,
        "bonding_masters is no interface"
    );
    let expect = [
        (
            "lo",
            "loopback",
            Counted::NotAdded(netio::NOT_ADDED_LOOPBACK),
        ),
        ("eth0", "hardware (virtio bus), under br0", Counted::Yes),
        ("eth1", "hardware (pci bus), under bond0", Counted::Yes),
        ("eth2", "hardware (pci bus), under bond0", Counted::Yes),
        (
            "bond0",
            "stacked (bond) on eth1, eth2",
            Counted::NotAdded(netio::NOT_ADDED_STACKED),
        ),
        (
            "bond0.100",
            "stacked (vlan) on bond0",
            Counted::NotAdded(netio::NOT_ADDED_STACKED),
        ),
        (
            "br0",
            "stacked (bridge) on eth0, vb",
            Counted::NotAdded(netio::NOT_ADDED_STACKED),
        ),
        (
            "mv0",
            "stacked on eth0",
            Counted::NotAdded(netio::NOT_ADDED_STACKED),
        ),
        (
            "vx0",
            "stacked (vxlan) on eth0",
            Counted::NotAdded(netio::NOT_ADDED_STACKED),
        ),
        ("wlan0", "hardware (usb bus)", Counted::Yes),
        ("va", "virtual", Counted::NotAdded(netio::NOT_ADDED_VIRTUAL)),
        (
            "vb",
            "virtual, under br0",
            Counted::NotAdded(netio::NOT_ADDED_VIRTUAL),
        ),
        (
            "tap0",
            "virtual (tap)",
            Counted::NotAdded(netio::NOT_ADDED_VIRTUAL),
        ),
        (
            "tun0",
            "virtual (tun)",
            Counted::NotAdded(netio::NOT_ADDED_VIRTUAL),
        ),
        (
            "wg0",
            "virtual (wireguard)",
            Counted::NotAdded(netio::NOT_ADDED_VIRTUAL),
        ),
        (
            "dummy0",
            "virtual",
            Counted::NotAdded(netio::NOT_ADDED_VIRTUAL),
        ),
        (
            "tunl0",
            "virtual",
            Counted::NotAdded(netio::NOT_ADDED_VIRTUAL),
        ),
        (
            "lan1",
            "hardware (pci bus) carried by index 2",
            Counted::NotAdded(netio::NOT_ADDED_CARRIED),
        ),
    ];
    for (interface, (name, kind, counted)) in first.interfaces.iter().zip(&expect) {
        assert_eq!(interface.counters.name, *name);
        assert_eq!(netio::kind_text(&interface.topology), *kind, "{name}");
        assert_eq!(netio::counted(&interface.topology), *counted, "{name}");
        assert_eq!(interface.rate, NetRate::WarmingUp(NetWarmUp::FirstRead));
    }
    let topology = find(&first, "va").topology.as_ref().unwrap();
    assert_eq!((topology.ifindex, topology.iflink), (11, 12));
    assert_eq!(
        netio::identity_text(&find(&first, "va").topology),
        "index 11 · link 12"
    );

    // Every interface that is not hardware moves a thousand times as much:
    // the total is exactly the four added interfaces' traffic.
    host.step(5, 1000);
    clock.advance(Duration::from_secs(2));
    let second = source.snapshot().system;
    let second = activity(&second);
    assert_eq!(
        netio::total(second),
        Total::Measured {
            interfaces: vec!["eth0".into(), "eth1".into(), "eth2".into(), "wlan0".into()],
            sum: NetInterval {
                elapsed: Duration::from_secs(2),
                rx_bytes: 4 * 1500 * 4,
                rx_packets: 4 * 4,
                tx_bytes: 4 * 1000 * 4,
                tx_packets: 4 * 2 * 4,
            }
        }
    );
    let lines = netio::describe(&Ok(second.clone()), 0);
    assert_eq!(
        lines.total.text,
        "Host network total (4 interfaces: eth0, eth1, eth2, wlan0), over 2.0 s: received \
         11.7 KiB/s, 8.0 packets/s · sent 7.8 KiB/s, 16.0 packets/s"
    );
    assert_eq!(
        lines.devices.text,
        "Interfaces: 18 read · 4 added to the host total · 14 listed and not added (1 \
         loopback, 5 stacked, 7 virtual, 1 carried by another interface)"
    );
    assert_eq!(lines.total.role, TextRole::Body);
    // The sum over every interface would have been far larger.
    let everything: u64 = second
        .interfaces
        .iter()
        .filter_map(|interface| match &interface.rate {
            NetRate::Measured { interval, .. } => Some(interval.rx_bytes),
            NetRate::WarmingUp(_) => None,
        })
        .sum();
    assert!(everything > 1000 * 24_000, "{everything}");
}

/// A container's network namespace: loopback and the veth that is its way
/// out, plus the fallback tunnels every namespace gets. No interface has
/// hardware behind it, so there is no total, and it says so in words; each
/// interface's own rates are in the table.
#[test]
fn a_namespace_with_no_hardware_says_so_and_never_reads_zero() {
    let mut host = Host::new();
    host.add(Spec {
        flags: 0x9,
        ..Spec::new("lo", 1)
    })
    .add(Spec {
        flags: 0x80,
        ..Spec::new("tunl0", 2).iflink(0)
    })
    .add(Spec::new("eth0", 11).iflink(126));
    host.publish();
    let clock = Arc::new(ManualClock::default());
    let mut source = host.source(&clock);
    let session = Session::mint();
    let (mut view, _): (ProcessView, _) = start_from_source(&session, &mut source).unwrap();
    host.step(3, 1);
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    let total = text(&session, NETWORK_TOTAL);
    assert_eq!(
        total,
        "Host network total: none (no interface read has hardware behind it with nothing \
         beneath it, as in a container whose way out is a veth; read here: 1 loopback, 2 \
         virtual; each interface's own rates are in the table)"
    );
    assert!(!total.contains("B/s") && !total.contains("packets/s"));
    let rows = table(&session);
    let eth0 = &row(&rows, "eth0").1;
    assert_eq!(eth0[1], "virtual");
    assert_eq!(eth0[2], "Not added (virtual: no hardware behind it)");
    assert_eq!(eth0[3], "2.9 KiB/s");
    assert_eq!(eth0[5], "2.0 packets/s");
    assert_eq!(eth0[10], "index 11 · link 126");
}

/// The PF device of the mlx5 switchdev layout below: its uplink and its
/// representors share it (`SET_NETDEV_DEV(netdev, mdev->device)`, v6.10
/// en_rep.c), and its `net/` directory names them all.
const PF: &str = "0000:08:00.0";

/// An mlx5 NIC in switchdev mode (verification round 1, F1), shaped from
/// Linux v6.10 `drivers/net/ethernet/mellanox/mlx5/core/en_rep.c` and
/// `en_main.c` and the devlink port names of `net/devlink/port.c`. The
/// names are deliberately ordinary (`eth0`..`eth4`): only sysfs decides.
///
/// * `eth0`, the uplink representor: `phys_port_name` `p0`, a
///   `phys_switch_id`; its counters are the physical port's (802.3), so
///   every function's traffic to the wire;
/// * `eth1`, the representor of VF 0 (`pf0vf0`) and `eth2`, that of SF 88
///   (`pf0sf88`): the same device and switch, their counters the
///   functions' vport traffic;
/// * with `functions`, the VF's own interface `eth3` (device `0000:08:00.2`,
///   whose `physfn` is the PF) and the SF's own interface `eth4` (an
///   auxiliary device inside the PF's directory).
fn switchdev(functions: bool) -> Host {
    let mut host = Host::new();
    host.add(Spec {
        flags: 0x9,
        ..Spec::new("lo", 1)
    })
    .add(
        Spec::on("eth0", 2, "pci", PF)
            .attribute("phys_port_name", "p0")
            .attribute("phys_switch_id", "7c2f3a0003b4c2b8"),
    )
    .add(
        Spec::on("eth1", 3, "pci", PF)
            .attribute("phys_port_name", "pf0vf0")
            .attribute("phys_switch_id", "7c2f3a0003b4c2b8"),
    )
    .add(
        Spec::on("eth2", 4, "pci", PF)
            .attribute("phys_port_name", "pf0sf88")
            .attribute("phys_switch_id", "7c2f3a0003b4c2b8"),
    );
    if functions {
        host.add(Spec {
            physfn: Some(PF),
            ..Spec::on("eth3", 5, "pci", "0000:08:00.2")
        })
        .add(Spec::on(
            "eth4",
            6,
            "auxiliary",
            "0000:08:00.0/mlx5_core.sf.2",
        ));
    }
    host.publish();
    host
}

/// F1: switchdev representors are listed and never added, so a VF's traffic
/// to the wire is counted once, on the uplink port. A VF's or SF's own
/// interface beside an added interface of its parent device is a layout
/// whose accounting sysfs does not state (an mlx5 uplink in switchdev mode
/// counts the port, a legacy-mode PF its own vport): the total names both
/// and sums neither. A VF alone in a namespace (a container's) is added.
#[test]
fn switchdev_representors_and_virtual_functions_are_never_counted_twice() {
    let clock = Arc::new(ManualClock::default());
    // Representors only (the VF and SF are given to a VM): the uplink alone.
    let mut host = switchdev(false);
    let mut source = host.source(&clock);
    source.snapshot();
    // VF 0 sends 1 MiB to the wire: its representor receives it, the uplink
    // sends it.
    let mib = 1 << 20;
    host.set(
        "eth1",
        Counts {
            rx_bytes: mib,
            rx_packets: 1000,
            ..counts(1)
        },
    );
    host.set(
        "eth0",
        Counts {
            tx_bytes: mib,
            tx_packets: 1000,
            ..counts(1)
        },
    );
    clock.advance(Duration::from_secs(1));
    let read = source.snapshot().system;
    let read = activity(&read);
    let kind = |name: &str| netio::kind_text(&find(read, name).topology);
    assert_eq!(kind("eth0"), "hardware (pci bus)");
    assert_eq!(kind("eth1"), "switchdev representor of port pf0vf0");
    assert_eq!(kind("eth2"), "switchdev representor of port pf0sf88");
    assert_eq!(
        netio::counted_text(&netio::counted(&find(read, "eth1").topology)),
        "Not added (switchdev representor: a function's switch port)"
    );
    match netio::total(read) {
        Total::Measured { interfaces, sum } => {
            assert_eq!(interfaces, ["eth0"]);
            assert_eq!(
                sum.rx_bytes + sum.tx_bytes,
                mib - 1000,
                "once, on the uplink"
            );
        }
        other => panic!("{other:?}"),
    }
    let lines = netio::describe(&Ok(read.clone()), 0);
    assert_eq!(
        lines.devices.text,
        "Interfaces: 4 read · 1 added to the host total · 3 listed and not added (1 \
         loopback, 0 stacked, 0 virtual, 2 switchdev representors)"
    );
    drop(host);

    // The VF's and the SF's own interfaces in the same namespace: unclear,
    // so no total, naming the interfaces; never 2 or 3 MiB for 1.
    let host = switchdev(true);
    let figure = host.source(&clock).snapshot().system.network;
    let read = activity_of(&figure);
    let kind = |name: &str| netio::kind_text(&find(read, name).topology);
    assert_eq!(
        kind("eth3"),
        "hardware (pci bus), SR-IOV virtual function of eth0"
    );
    assert_eq!(
        kind("eth4"),
        "hardware (auxiliary bus), sub-function of eth0"
    );
    assert_eq!(
        netio::counted_text(&netio::counted(&find(read, "eth3").topology)),
        "Not summed (eth0 may count it)"
    );
    let lines = netio::describe(&figure, 0);
    assert_eq!(
        lines.total.text,
        "Host network total: Unavailable (eth3 is an SR-IOV virtual function of eth0, whose \
         counters may already include its traffic (that depends on the driver and its switch \
         mode), so neither is summed; nor 1 other such function)"
    );
    assert_eq!(lines.total.role, TextRole::Warning);
    assert_eq!(
        lines.devices.text,
        "Interfaces: 6 read · 1 with hardware behind it, not summed while the host total is \
         unavailable · 3 listed and not added (1 loopback, 0 stacked, 0 virtual, 2 switchdev \
         representors) · 2 functions of an added interface's device, whose counters may \
         include their traffic"
    );
    assert_eq!(lines.devices.role, TextRole::Warning);

    // A VF given to a container: its PF's interfaces are in another
    // namespace, so its parent device lists none here, and it is added.
    let mut host = Host::new();
    host.add(Spec {
        flags: 0x9,
        ..Spec::new("lo", 1)
    })
    .add(Spec {
        physfn: Some(PF),
        ..Spec::on("eth0", 5, "pci", "0000:08:00.2")
    });
    fs::create_dir_all(host.root.join("sys/devices/pci0000:00").join(PF)).unwrap();
    host.publish();
    let mut source = host.source(&clock);
    source.snapshot();
    host.step(2, 1);
    clock.advance(Duration::from_secs(1));
    let read = source.snapshot().system;
    let read = activity(&read);
    assert_eq!(
        netio::kind_text(&find(read, "eth0").topology),
        "hardware (pci bus), SR-IOV virtual function"
    );
    assert!(
        matches!(netio::total(read), Total::Measured { interfaces, .. } if interfaces == ["eth0"])
    );

    // A function port name with no switch identifier is no layout the kernel
    // writes: unknown, naming the attribute, and no total.
    let mut host = Host::new();
    host.add(Spec::on("eth0", 2, "pci", PF).attribute("phys_port_name", "pf0vf1"));
    host.publish();
    let figure = host.source(&clock).snapshot().system.network;
    assert_eq!(
        netio::kind_text(&find(activity_of(&figure), "eth0").topology),
        "Unavailable: its sysfs entry has no phys_switch_id beside a representor's \
         phys_port_name"
    );
    assert!(netio::describe(&figure, 0)
        .total
        .text
        .starts_with("Host network total: Unavailable (the kind of eth0 is not known"));
    // Physical port names are not representors: `p0`, a split `p1s0`, and
    // names a driver writes itself.
    for (port, kind) in [
        ("p0", "hardware (pci bus)"),
        ("p1s0", "hardware (pci bus)"),
        ("pf", "hardware (pci bus)"),
        ("pf0vf", "hardware (pci bus)"),
        ("pf0x1", "hardware (pci bus)"),
        ("c1pf0vf3", "switchdev representor of port c1pf0vf3"),
        ("pf2", "switchdev representor of port pf2"),
    ] {
        let mut host = Host::new();
        host.add(
            Spec::on("eth0", 2, "pci", PF)
                .attribute("phys_port_name", port)
                .attribute("phys_switch_id", "00aa"),
        );
        host.publish();
        let figure = host.source(&clock).snapshot().system.network;
        assert_eq!(
            netio::kind_text(&find(activity_of(&figure), "eth0").topology),
            kind,
            "{port}"
        );
    }
}

/// Verification round 2, F1: each parent device's `net/` directory is
/// listed once per sample, however many functions it has, so the work is
/// linear in the interfaces read plus the distinct parents' entries, never
/// functions x entries. Up to the interface bound: an uplink, 509
/// representors and 509 VFs of one PF, beside a second PF with VFs of its
/// own; and the cost of a whole sample at the bound, switchdev and plain.
#[test]
fn parent_listings_are_read_once_per_parent_device() {
    let clock = Arc::new(ManualClock::default());
    // 509 is the most that fits the interface bound with the second PF.
    for functions in [8u32, 128, 509] {
        let mut host = Host::new();
        host.add(Spec {
            flags: 0x9,
            ..Spec::new("lo", 1)
        })
        .add(
            Spec::on("up0", 2, "pci", PF)
                .attribute("phys_port_name", "p0")
                .attribute("phys_switch_id", "7c2f3a0003b4c2b8"),
        );
        let leak = |text: String| -> &'static str { Box::leak(text.into_boxed_str()) };
        for k in 0..functions {
            host.add(
                Spec::on(&format!("r{k}"), 10 + k, "pci", PF)
                    .attribute("phys_port_name", leak(format!("pf0vf{k}")))
                    .attribute("phys_switch_id", "7c2f3a0003b4c2b8"),
            );
        }
        for k in 0..functions {
            host.add(Spec {
                physfn: Some(PF),
                ..Spec::on(
                    &format!("v{k}"),
                    2000 + k,
                    "pci",
                    leak(format!("0000:09:{:02x}.{}", k / 8, k % 8)),
                )
            });
        }
        // A second PF in legacy mode with two VFs of its own.
        host.add(Spec::on("pf1", 5000, "pci", "0000:0a:00.0"));
        for k in 0..2u32 {
            host.add(Spec {
                physfn: Some("0000:0a:00.0"),
                ..Spec::on(
                    &format!("w{k}"),
                    5001 + k,
                    "pci",
                    leak(format!("0000:0b:00.{k}")),
                )
            });
        }
        host.publish();
        let interfaces = activity(&host.source(&clock).snapshot().system)
            .interfaces
            .iter()
            .map(|interface| interface.counters.clone())
            .collect::<Vec<_>>();
        let (topologies, cost) =
            srui_process_explorer::procfs::read_net_topologies(Some(&host.net_root()), &interfaces);
        // Two parents, each listed once: the first names the uplink and its
        // representors, the second its own interface.
        assert_eq!(cost.listings, 2, "{functions} functions");
        assert_eq!(
            cost.entries,
            1 + functions as usize + 1,
            "{functions} functions"
        );
        let of = |name: &str| {
            let at = interfaces.iter().position(|c| c.name == name).unwrap();
            match &topologies[at] {
                Ok(NetTopology {
                    kind: NetKind::Function { of, .. },
                    ..
                }) => of.clone(),
                other => panic!("{name}: {other:?}"),
            }
        };
        assert_eq!(of("v0").as_deref(), Some("up0"));
        assert_eq!(of(&format!("v{}", functions - 1)).as_deref(), Some("up0"));
        assert_eq!(of("w1").as_deref(), Some("pf1"));
        host.lines.clear();
    }
    // A parent whose net/ cannot be listed: each of its functions is of
    // unknown kind, naming that directory, and it is tried once.
    let mut host = Host::new();
    for k in 0..2u32 {
        host.add(Spec {
            physfn: Some("0000:0c:00.0"),
            ..Spec::on(
                &format!("x{k}"),
                10 + k,
                "pci",
                if k == 0 {
                    "0000:0d:00.0"
                } else {
                    "0000:0d:00.1"
                },
            )
        });
    }
    let parent = host.root.join("sys/devices/pci0000:00/0000:0c:00.0");
    fs::create_dir_all(&parent).unwrap();
    fs::write(parent.join("net"), "not a directory\n").unwrap();
    host.publish();
    let interfaces = activity(&host.source(&clock).snapshot().system)
        .interfaces
        .iter()
        .map(|interface| interface.counters.clone())
        .collect::<Vec<_>>();
    let (topologies, cost) =
        srui_process_explorer::procfs::read_net_topologies(Some(&host.net_root()), &interfaces);
    assert_eq!(cost.listings, 1);
    for topology in &topologies {
        assert_eq!(
            netio::kind_text(topology),
            "Unavailable: its sysfs parent device's net directory could not be read"
        );
    }
    host.lines.clear();
    drop(host);
    // A whole sample at the interface bound, switchdev and plain, timed (in a
    // release build this is the cost the documents state).
    for switchdev in [true, false] {
        let mut host = Host::new();
        host.add(Spec {
            flags: 0x9,
            ..Spec::new("lo", 1)
        });
        let leak = |text: String| -> &'static str { Box::leak(text.into_boxed_str()) };
        if switchdev {
            host.add(
                Spec::on("up0", 2, "pci", PF)
                    .attribute("phys_port_name", "p0")
                    .attribute("phys_switch_id", "7c2f3a0003b4c2b8"),
            );
            for k in 0..511u32 {
                host.add(
                    Spec::on(&format!("r{k}"), 10 + k, "pci", PF)
                        .attribute("phys_port_name", leak(format!("pf0vf{k}")))
                        .attribute("phys_switch_id", "7c2f3a0003b4c2b8"),
                );
                host.add(Spec {
                    physfn: Some(PF),
                    ..Spec::on(
                        &format!("v{k}"),
                        2000 + k,
                        "pci",
                        leak(format!("0000:09:{:02x}.{}", k / 8, k % 8)),
                    )
                });
            }
        } else {
            for k in 0..1023u32 {
                host.add(Spec::hardware(&format!("e{k}"), 2 + k, "pci"));
            }
        }
        host.publish();
        let mut source = host.source(&clock);
        let mut times = Vec::new();
        for _ in 0..9 {
            let started = std::time::Instant::now();
            let figure = source.snapshot().system.network;
            times.push(started.elapsed());
            assert_eq!(activity_of(&figure).interfaces.len(), MAX_NET_INTERFACES);
        }
        times.sort();
        println!(
            "PX-056 whole sample at the bound ({}): median {:?}, max {:?}",
            if switchdev {
                "uplink + 511 representors + 511 VFs"
            } else {
                "1023 plain hardware"
            },
            times[times.len() / 2],
            times[times.len() - 1]
        );
        host.lines.clear();
    }
}

/// F2: a wireless monitor interface (`type` 803, radiotap) on the same radio
/// as `wlan0` receives copies of the frames `wlan0` carries: listed, not
/// added, so they are counted once.
#[test]
fn a_wireless_monitor_interface_is_listed_and_not_added() {
    let mut host = Host::new();
    host.add(Spec::on("wlan0", 2, "pci", "0000:04:00.0").devtype("wlan"))
        .add(Spec {
            link_type: 803,
            ..Spec::on("mon0", 3, "pci", "0000:04:00.0").devtype("wlan")
        })
        .add(Spec {
            link_type: 801,
            ..Spec::on("wifi1", 4, "pci", "0000:05:00.0")
        });
    host.publish();
    let clock = Arc::new(ManualClock::default());
    let mut source = host.source(&clock);
    source.snapshot();
    host.step(5, 1);
    clock.advance(Duration::from_secs(1));
    let read = source.snapshot().system;
    let read = activity(&read);
    assert_eq!(
        netio::kind_text(&find(read, "mon0").topology),
        "wireless monitor"
    );
    assert_eq!(
        netio::kind_text(&find(read, "wifi1").topology),
        "wireless monitor"
    );
    assert_eq!(
        netio::counted_text(&netio::counted(&find(read, "mon0").topology)),
        "Not added (wireless monitor: copies of its radio's frames)"
    );
    match netio::total(read) {
        Total::Measured { interfaces, sum } => {
            assert_eq!(interfaces, ["wlan0"]);
            assert_eq!(sum.rx_bytes, 1500 * 4);
        }
        other => panic!("{other:?}"),
    }
}

/// Bytes and packets are separate counters, separate cells and separate
/// units, on the table and on the total: never swapped, never mixed.
#[test]
fn bytes_and_packets_are_distinct_units_and_never_swapped() {
    let mut host = Host::new();
    host.add(Spec::hardware("eth0", 2, "pci"));
    host.set(
        "eth0",
        Counts {
            rx_bytes: 0,
            rx_packets: 0,
            tx_bytes: 0,
            tx_packets: 0,
        },
    );
    let clock = Arc::new(ManualClock::default());
    let mut source = host.source(&clock);
    let session = Session::mint();
    let (mut view, _): (ProcessView, _) = start_from_source(&session, &mut source).unwrap();
    // 3 MiB in 2048 packets, 1 MiB out in 64 packets, over two seconds.
    host.set(
        "eth0",
        Counts {
            rx_bytes: 3 << 20,
            rx_packets: 2048,
            tx_bytes: 1 << 20,
            tx_packets: 64,
        },
    );
    clock.advance(Duration::from_secs(2));
    view.refresh(&session, &mut source).unwrap();
    let eth0 = row(&table(&session), "eth0").1.clone();
    assert_eq!(
        eth0[3..9],
        [
            "1.5 MiB/s",
            "512.0 KiB/s",
            "1024.0 packets/s",
            "32.0 packets/s",
            "3.0 MiB",
            "1.0 MiB"
        ]
    );
    session.with_store(|store| {
        let Some(Value::List(headings)) = store
            .get_node(NETWORK_TABLE)
            .unwrap()
            .get_property(PropertyRef::COLUMNS)
        else {
            panic!("no headings")
        };
        assert_eq!(
            headings[3..9],
            [
                Value::from("Received/s"),
                Value::from("Sent/s"),
                Value::from("Packets in/s"),
                Value::from("Packets out/s"),
                Value::from("Received total"),
                Value::from("Sent total"),
            ]
        );
    });
    assert_eq!(
        text(&session, NETWORK_TOTAL),
        "Host network total (1 interface: eth0), over 2.0 s: received 1.5 MiB/s, 1024.0 \
         packets/s · sent 512.0 KiB/s, 32.0 packets/s"
    );
}

/// Rename, recreation, appearance, removal, counters going back and a zero
/// interval, through a session: a renamed interface keeps its row, item ID
/// and rate; every other case starts a new baseline (Warming up, never a
/// zero, negative or wrapped rate), and the total warms up while an added
/// interface does.
#[test]
fn renamed_recreated_and_reset_interfaces_on_the_wire() {
    let mut host = Host::new();
    host.add(Spec {
        flags: 0x9,
        ..Spec::new("lo", 1)
    })
    .add(Spec::hardware("eth0", 2, "pci"))
    .add(Spec::hardware("eth1", 3, "pci"))
    .add(Spec::new("veth9", 9).iflink(40));
    host.publish();
    let clock = Arc::new(ManualClock::default());
    let mut source = host.source(&clock);
    let session = Session::mint();
    let (mut view, _): (ProcessView, _) = start_from_source(&session, &mut source).unwrap();
    session.with_store(|store| {
        let children = store.children_of(srui_process_explorer::COLUMN).unwrap();
        let at = children.iter().position(|id| *id == NETWORK).unwrap();
        assert_eq!(children[at - 1], srui_process_explorer::disks::DISKS);
        assert_eq!(
            store
                .get_node(NETWORK_TABLE)
                .unwrap()
                .get_property(PropertyRef::COLUMNS),
            Some(&Value::List(network::headings()))
        );
    });
    assert_eq!(text(&session, NETWORK_SCOPE), netio::SCOPE_TEXT);
    assert_eq!(
        text(&session, NETWORK_TOTAL),
        "Host network total (2 interfaces): Warming up (eth0: New baseline: first read; no \
         total until every added interface has a rate)"
    );
    let rows = table(&session);
    assert_eq!(rows.len(), 4);
    for (_, cells) in &rows {
        for rate in &cells[3..7] {
            assert_eq!(rate, "Warming up");
        }
        assert_eq!(cells[9], "New baseline: first read");
    }
    let ids: Vec<ItemId> = rows.iter().map(|(id, _)| *id).collect();

    // Measured: one transaction of model updates and line sets.
    host.step(3, 1);
    clock.advance(Duration::from_secs(2));
    let revision = session.current_revision();
    let refreshed = view.refresh(&session, &mut source).unwrap();
    assert_eq!(refreshed.network, 1);
    let ours = network_operations(&operations_since(&session, revision));
    assert!(ours.iter().all(|operation| matches!(
        operation,
        Operation::ModelUpdate { .. } | Operation::SetProperty { .. }
    )));
    let rows = table(&session);
    assert_eq!(rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ids);
    assert_eq!(
        row(&rows, "eth0").1[..],
        [
            "eth0",
            "hardware (pci bus)",
            "Added",
            "1.4 KiB/s",
            "1000 B/s",
            "1.0 packets/s",
            "2.0 packets/s",
            "4.3 KiB",
            "2.9 KiB",
            "Measured over 2.0 s",
            "index 2",
        ]
    );
    assert!(text(&session, NETWORK_TOTAL)
        .starts_with("Host network total (2 interfaces: eth0, eth1), over 2.0 s:"));

    // eth1 is renamed wan1: same index, same directory. Same row, same item
    // ID, its rate measured across the rename, and the rename said.
    host.rename("eth1", "wan1");
    host.step(5, 1);
    clock.advance(Duration::from_secs(2));
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    let ours = network_operations(&operations_since(&session, revision));
    assert!(
        !ours.iter().any(|operation| matches!(
            operation,
            Operation::ModelInsert { .. } | Operation::ModelDelete { .. }
        )),
        "a rename is an update: {ours:?}"
    );
    let rows = table(&session);
    assert_eq!(rows.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ids);
    let wan1 = &row(&rows, "wan1").1;
    assert_eq!(wan1[3], "1.4 KiB/s");
    assert_eq!(wan1[9], "Measured over 2.0 s (renamed from eth1)");
    assert!(text(&session, NETWORK_TOTAL)
        .starts_with("Host network total (2 interfaces: eth0, wan1), over 2.0 s:"));

    // eth0's driver resets its statistics: a counter went back. Same row,
    // warming up, and the total warms up with it; the next read is measured
    // from the reset values.
    for (field, reset) in [
        (
            "received bytes",
            Counts {
                rx_bytes: 0,
                ..counts(7)
            },
        ),
        (
            "received packets",
            Counts {
                rx_packets: 0,
                ..counts(7)
            },
        ),
        (
            "sent bytes",
            Counts {
                tx_bytes: 0,
                ..counts(7)
            },
        ),
        (
            "sent packets",
            Counts {
                tx_packets: 0,
                ..counts(7)
            },
        ),
    ] {
        host.set("eth0", counts(7));
        clock.advance(Duration::from_secs(1));
        view.refresh(&session, &mut source).unwrap();
        host.set("eth0", reset);
        clock.advance(Duration::from_secs(1));
        view.refresh(&session, &mut source).unwrap();
        let rows = table(&session);
        let eth0 = &row(&rows, "eth0").1;
        assert_eq!(row(&rows, "eth0").0, ids[1], "{field}");
        assert_eq!(
            eth0[9], "New baseline: a counter went back (reset or wrap)",
            "{field}"
        );
        for cell in &eth0[3..7] {
            assert_eq!(cell, "Warming up", "{field}");
        }
        let total = text(&session, NETWORK_TOTAL);
        assert!(
            total.contains("Warming up (eth0: New baseline: a counter went back"),
            "{total}"
        );
        assert!(
            !total.contains("B/s") && !total.contains("packets/s"),
            "{total}"
        );
    }
    let reset = Counts {
        tx_packets: 0,
        ..counts(7)
    };
    host.set(
        "eth0",
        Counts {
            rx_bytes: reset.rx_bytes + 3000,
            ..reset
        },
    );
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    let eth0 = row(&table(&session), "eth0").1.clone();
    assert_eq!(eth0[3], "2.9 KiB/s", "measured from the reset values");
    assert_eq!(eth0[6], "0.0 packets/s");

    // No time passes between two reads: no interval, warming up.
    host.step(9, 1);
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        row(&table(&session), "eth0").1[9],
        "New baseline: no time passed between reads"
    );
    assert!(text(&session, NETWORK_TOTAL).contains("no time passed between reads"));

    // wan1 is deleted and created again under the same name with a new
    // index: a new row and item ID, warming up. veth9 is recreated with its
    // own index asked for, which only its sysfs directory tells apart, and
    // its counters went up: a new row all the same.
    let wan1_id = row(&table(&session), "wan1").0;
    let veth9_id = row(&table(&session), "veth9").0;
    let mut wan1 = host.spec("wan1");
    wan1.ifindex = 21;
    wan1.iflink = 21;
    host.recreate(wan1, counts(1));
    let veth9 = host.spec("veth9");
    host.recreate(veth9, counts(100));
    clock.advance(Duration::from_secs(1));
    let revision = session.current_revision();
    view.refresh(&session, &mut source).unwrap();
    let ours = network_operations(&operations_since(&session, revision));
    assert!(ours
        .iter()
        .any(|operation| matches!(operation, Operation::ModelDelete { .. })));
    assert!(ours
        .iter()
        .any(|operation| matches!(operation, Operation::ModelInsert { .. })));
    let rows = table(&session);
    for (name, old) in [("wan1", wan1_id), ("veth9", veth9_id)] {
        let (id, cells) = row(&rows, name);
        assert_ne!(*id, old, "{name} is a new row");
        assert_eq!(cells[9], "New baseline: interface was recreated", "{name}");
    }
    assert_eq!(row(&rows, "wan1").1[10], "index 21");

    // An interface appears: inserted, warming up, and it warms the total
    // up. Then it goes: deleted, and its baseline is forgotten, so when it
    // comes back it is a new interface again.
    host.add(Spec::hardware("eth5", 30, "pci"));
    host.publish();
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        row(&table(&session), "eth5").1[9],
        "New baseline: interface appeared"
    );
    host.remove("eth5");
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    assert!(table(&session).iter().all(|(_, cells)| cells[0] != "eth5"));
    host.add(Spec::hardware("eth5", 30, "pci"));
    host.publish();
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    assert_eq!(
        row(&table(&session), "eth5").1[9],
        "New baseline: interface appeared"
    );
    // Settled: every row measured, the total stated.
    host.step(20, 1);
    clock.advance(Duration::from_secs(1));
    view.refresh(&session, &mut source).unwrap();
    assert!(text(&session, NETWORK_TOTAL)
        .starts_with("Host network total (3 interfaces: eth0, wan1, eth5), over 1.0 s:"));
    assert_eq!(role(&session, NETWORK_TOTAL), TextRole::Body);
}

/// Every state that is not a figure is a word naming its source: no
/// `net/dev`, a refused one, every malformed line (named by line and
/// fault), every sysfs fault (named by interface and attribute), a sysfs
/// directory that lists another namespace's interfaces, and a source with
/// no sysfs directory. The total is then never a partial sum.
#[test]
fn unavailable_denied_and_unknown_are_words_and_the_total_is_never_partial() {
    let clock = Arc::new(ManualClock::default());
    // No net/dev at all.
    let host = Host::new();
    let mut source = host.source(&clock);
    let session = Session::mint();
    start_from_source(&session, &mut source).unwrap();
    assert_eq!(
        text(&session, NETWORK_TOTAL),
        "Host network total: Unavailable (/proc/net/dev could not be read)"
    );
    assert_eq!(role(&session, NETWORK_TOTAL), TextRole::Warning);
    assert!(table(&session).is_empty());

    // Refused, after a readable read that left baselines behind.
    let mut host = Host::stacked();
    let mut source = host.source(&clock);
    source.snapshot();
    host.step(2, 1);
    clock.advance(Duration::from_secs(1));
    fs::set_permissions(
        host.proc().join("net/dev"),
        fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    let denied = source.snapshot().system.network;
    if fs::read(host.proc().join("net/dev")).is_err() {
        let lines = netio::describe(&denied, 0);
        assert_eq!(
            lines.total.text,
            "Host network total: Denied (reading /proc/net/dev was refused)"
        );
        assert_no_figure(&lines.devices.text);
        // The next readable read is a first read, not an interval spanning
        // the refusal.
        fs::set_permissions(
            host.proc().join("net/dev"),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        clock.advance(Duration::from_secs(1));
        let next = source.snapshot().system;
        assert!(activity(&next)
            .interfaces
            .iter()
            .all(|interface| interface.rate == NetRate::WarmingUp(NetWarmUp::FirstRead)));
    } else {
        println!("PX-056: running as a user mode 0 does not refuse; the denial case is not shown");
        fs::set_permissions(
            host.proc().join("net/dev"),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
    }
    // A malformed read between two good ones discards the baselines too.
    clock.advance(Duration::from_secs(1));
    assert!(activity(&source.snapshot().system)
        .interfaces
        .iter()
        .any(|interface| matches!(interface.rate, NetRate::Measured { .. })));
    fs::write(host.proc().join("net/dev"), "garbage\n").unwrap();
    clock.advance(Duration::from_secs(1));
    assert!(source.snapshot().system.network.is_err());
    host.step(3, 1);
    clock.advance(Duration::from_secs(1));
    let next = source.snapshot().system;
    assert!(activity(&next)
        .interfaces
        .iter()
        .all(|interface| interface.rate == NetRate::WarmingUp(NetWarmUp::FirstRead)));

    // Malformed files: each refused whole, naming its line and fault.
    let good = format!("{HEADER}    lo:     140       2    0    0    0     0          0         0      140       2    0    0    0     0       0          0\n");
    let cases: Vec<(String, &str)> = vec![
        (
            String::new(),
            "line 1 is not a header naming bytes and then packets first under Receive and Transmit",
        ),
        (
            "Inter-|   Receive |  Transmit\n face |packets bytes|bytes packets\n".into(),
            "line 2 is not a header",
        ),
        ("garbage\n".into(), "line 1 is not a header"),
        (
            format!("{good}  eth0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n"),
            "line 4 does not start with an interface name and a colon",
        ),
        (
            format!("{good}averyveryverylongname: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n"),
            "line 4 names an interface",
        ),
        (
            format!("{good}  et/h: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n"),
            "line 4 names an interface",
        ),
        (
            format!("{good}  e\u{202e}h0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n"),
            "line 4 names an interface the kernel would not, or that cannot be shown",
        ),
        (
            format!("{good}     .: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n"),
            "line 4 names an interface",
        ),
        (
            format!("{good}  eth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15\n"),
            "line 4 has 15 counters where the header names 16",
        ),
        (
            format!("{good}  eth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17\n"),
            "line 4 has 17 counters where the header names 16",
        ),
        (
            format!("{good}  eth0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 -16\n"),
            "line 4 has a counter that is not a decimal of 64 bits",
        ),
        (
            format!("{good}  eth0: 18446744073709551616 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n"),
            "line 4 has a counter that is not a decimal of 64 bits",
        ),
        (
            format!("{good}{}", good.lines().last().unwrap().to_string() + "\n"),
            "line 4 lists lo again",
        ),
        (
            format!("{good}  eth0: {}\n", "1 ".repeat(300)),
            "line 4 is longer than 512 bytes",
        ),
    ];
    for (contents, expected) in cases {
        let host = Host::new();
        fs::write(host.proc().join("net/dev"), &contents).unwrap();
        let mut source = host.source(&clock);
        let figure = source.snapshot().system.network;
        assert!(figure.is_err(), "{contents:?} is refused");
        let lines = netio::describe(&figure, 0);
        assert!(
            lines
                .total
                .text
                .starts_with("Host network total: Unavailable (/proc/net/dev ")
                && lines.total.text.contains(expected),
            "{contents:?}: {}",
            lines.total.text
        );
        assert_eq!(lines.total.role, TextRole::Warning);
    }
    // A name that is not UTF-8 is refused, naming its line; one that is
    // UTF-8 beyond ASCII is read and shown as it is.
    let host = Host::new();
    let mut bytes = good.clone().into_bytes();
    bytes.extend_from_slice(b"  e\xffh0: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n");
    fs::write(host.proc().join("net/dev"), bytes).unwrap();
    let figure = host.source(&clock).snapshot().system.network;
    assert!(netio::describe(&figure, 0)
        .total
        .text
        .contains("/proc/net/dev line 4 names an interface the kernel would not"));
    fs::write(
        host.proc().join("net/dev"),
        format!("{good}wlan-été: 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16\n"),
    )
    .unwrap();
    let figure = host.source(&clock).snapshot().system.network;
    assert_eq!(find(activity_of(&figure), "wlan-été").counters.tx_bytes, 9);
    // A file cut at its byte bound inside the interface bound: the cut line
    // is longer than any a kernel writes and is named, never counted as an
    // interface past the bound.
    let host = Host::new();
    fs::write(
        host.proc().join("net/dev"),
        format!("{good}{}", "9".repeat(MAX_NETDEV_BYTES as usize + 10)),
    )
    .unwrap();
    let figure = host.source(&clock).snapshot().system.network;
    assert_eq!(
        netio::describe(&figure, 0).total.text,
        "Host network total: Unavailable (/proc/net/dev line 4 is longer than 512 bytes)"
    );
    // A later kernel appending a Receive field: positions follow the header,
    // so the sent counters are still the sent counters.
    fs::write(
        host.proc().join("net/dev"),
        "Inter-|   Receive |  Transmit\n face |bytes packets errs drop fifo frame compressed \
         multicast otherhost|bytes packets errs drop fifo colls carrier compressed\n  eth0: 1 2 \
         3 4 5 6 7 8 9 10 11 12 13 14 15 16 17\n",
    )
    .unwrap();
    let figure = host.source(&clock).snapshot().system.network;
    let eth0 = &find(activity_of(&figure), "eth0").counters;
    assert_eq!(
        (
            eth0.rx_bytes,
            eth0.rx_packets,
            eth0.tx_bytes,
            eth0.tx_packets
        ),
        (1, 2, 10, 11)
    );
    // An unterminated last line is read; an empty interface list is none.
    let host = Host::new();
    fs::write(host.proc().join("net/dev"), good.trim_end()).unwrap();
    assert_eq!(
        activity(&host.source(&clock).snapshot().system)
            .interfaces
            .len(),
        1
    );
    fs::write(host.proc().join("net/dev"), HEADER).unwrap();
    assert!(activity(&host.source(&clock).snapshot().system)
        .interfaces
        .is_empty());

    // Every sysfs fault names the interface and the attribute at fault; the
    // total is unavailable, naming the first, and counts the others.
    let host = Host::stacked();
    let entry = |host: &Host, name: &str| host.directory(&host.spec(name));
    fs::remove_file(host.net_root().join("eth1")).unwrap();
    fs::write(entry(&host, "eth2").join("flags"), "0xzz\n").unwrap();
    fs::write(
        entry(&host, "wlan0").join("uevent"),
        "INTERFACE=wlan9\nIFINDEX=10\n",
    )
    .unwrap();
    fs::write(entry(&host, "tap0").join("uevent"), "INTERFACE=tap0\n").unwrap();
    fs::write(entry(&host, "tun0").join("iflink"), "x\n").unwrap();
    fs::remove_file(entry(&host, "wg0").join("iflink")).unwrap();
    fs::write(
        entry(&host, "dummy0").join("uevent"),
        "INTERFACE=dummy0\nIFINDEX=2\n",
    )
    .unwrap();
    let refused = fs::set_permissions(
        entry(&host, "va").join("uevent"),
        fs::Permissions::from_mode(0o000),
    )
    .is_ok()
        && fs::read(entry(&host, "va").join("uevent")).is_err();
    host.publish();
    let figure = host.source(&clock).snapshot().system.network;
    let read = activity_of(&figure);
    let kind = |name: &str| netio::kind_text(&find(read, name).topology);
    assert_eq!(kind("eth1"), "Unavailable: no sysfs entry by its name");
    assert_eq!(
        kind("eth2"),
        "Unavailable: its sysfs flags is not what the kernel writes"
    );
    assert_eq!(
        kind("wlan0"),
        "Unavailable: its sysfs entry now names wlan9: renamed between the two reads"
    );
    assert_eq!(
        kind("tap0"),
        "Unavailable: its sysfs entry has no IFINDEX of uevent"
    );
    assert_eq!(
        kind("tun0"),
        "Unavailable: its sysfs iflink is not what the kernel writes"
    );
    assert_eq!(kind("wg0"), "Unavailable: its sysfs entry has no iflink");
    assert_eq!(
        kind("dummy0"),
        "Unavailable: another interface read states its index 2: one changed between the two reads"
    );
    assert_eq!(
        kind("eth0"),
        "Unavailable: another interface read states its index 2: one changed between the two reads"
    );
    if refused {
        assert_eq!(kind("va"), "Denied: reading its sysfs uevent was refused");
    }
    let lines = netio::describe(&figure, 0);
    let others = if refused { 8 } else { 7 };
    assert_eq!(
        lines.total.text,
        format!(
            "Host network total: Unavailable (the kind of eth0 is not known (another interface \
             read states its index 2: one changed between the two reads), so whether it is added \
             is not known; nor is that of {others} other interfaces)"
        )
    );
    assert!(lines
        .devices
        .text
        .contains(&format!(" · {} of unknown kind", others + 1)));
    assert_eq!(lines.devices.role, TextRole::Warning);
    for interface in &read.interfaces {
        if interface.topology.is_err() {
            let cells = netio::cells(interface);
            assert_eq!(cells[2], Value::from("Unknown"));
            assert_eq!(cells[10], Value::from("index not read"));
        }
    }
    let _ = fs::set_permissions(
        entry(&host, "va").join("uevent"),
        fs::Permissions::from_mode(0o644),
    );

    // sysfs lists interfaces /proc/net/dev does not: a container given the
    // host's /sys. Every kind may be another namespace's.
    let mut host = Host::stacked();
    let docker0 = Spec::stacked("docker0", 40, Some("bridge"), &[]);
    host.create(&docker0);
    host.create(&Spec::new("veth77", 41));
    host.publish();
    let figure = host.source(&clock).snapshot().system.network;
    match &activity_of(&figure).sysfs {
        SysfsCheck::Others(others) => {
            assert_eq!(others.count, 2);
            assert!(!others.at_least);
        }
        other => panic!("{other:?}"),
    }
    let lines = netio::describe(&figure, 0);
    assert!(
        lines.total.text.starts_with("Host network total: Unavailable (the sysfs network directory lists 2 interfaces /proc/net/dev does not (")
            && lines.total.text.ends_with("and others): it may be another network namespace's, or an interface came between the two reads)"),
        "{}",
        lines.total.text
    );
    assert!(lines
        .devices
        .text
        .ends_with(" · sysfs lists 2 more not in /proc/net/dev"));
    host.lines.clear();
    drop(host);

    // A source with no sysfs directory: every kind is unknown, the rates
    // are measured by name alone.
    let mut host = Host::stacked();
    let mut bare = ProcFsSource::with_root(host.proc())
        .with_clock(clock.clone())
        .with_wall_clock(Arc::new(FixedWallClock));
    bare.snapshot();
    host.step(2, 1);
    clock.advance(Duration::from_secs(1));
    let figure = bare.snapshot().system.network;
    let read = activity_of(&figure);
    assert_eq!(read.sysfs, SysfsCheck::NotProvided);
    assert!(matches!(find(read, "eth0").rate, NetRate::Measured { .. }));
    assert_eq!(
        netio::kind_text(&find(read, "eth0").topology),
        "Unavailable: this source reads no sysfs network directory"
    );
    assert!(netio::describe(&figure, 0)
        .total
        .text
        .starts_with("Host network total: Unavailable (the kind of lo is not known (this source reads no sysfs network directory)"));
}

fn activity_of(figure: &NetFigure) -> &NetActivity {
    figure
        .as_ref()
        .unwrap_or_else(|gap| panic!("the fixture's net/dev is readable: {gap:?}"))
}

/// The read bounds, at and past them: every interface line within the
/// bound is read; past it, every line is counted and the total is never a
/// partial sum; a file past the byte bound is read that far and says
/// "at least", never "at least 0". A whole read at the bound, every
/// interface with its sysfs entry, stays far inside the minimum interval.
#[test]
fn interfaces_past_the_read_bound_are_counted_and_the_total_is_not_partial() {
    let clock = Arc::new(ManualClock::default());
    for extra in [0usize, 1, 6] {
        let mut host = Host::new();
        for index in 0..(MAX_NET_INTERFACES + extra) as u32 {
            host.add(Spec::hardware(&format!("e{index}"), index + 1, "pci"));
        }
        host.publish();
        let mut source = host.source(&clock);
        let started = std::time::Instant::now();
        let figure = source.snapshot().system.network;
        let took = started.elapsed();
        let read = activity_of(&figure);
        assert_eq!(read.interfaces.len(), MAX_NET_INTERFACES);
        assert_eq!(read.not_read, extra);
        assert!(!read.truncated);
        assert!(read
            .interfaces
            .iter()
            .all(|interface| interface.topology.is_ok()));
        let lines = netio::describe(&figure, 0);
        if extra == 0 {
            assert!(read.complete());
            assert_eq!(read.sysfs, SysfsCheck::Matches);
            assert!(
                lines
                    .total
                    .text
                    .starts_with("Host network total (1024 interfaces): Warming up"),
                "{}",
                lines.total.text
            );
        } else {
            assert_eq!(
                lines.total.text,
                format!(
                    "Host network total: Unavailable ({extra} {} listed past the bound of 1024 {} \
                     not read, and any may have hardware behind it)",
                    if extra == 1 {
                        "interface"
                    } else {
                        "interfaces"
                    },
                    if extra == 1 { "was" } else { "were" }
                )
            );
            assert!(
                lines
                    .devices
                    .text
                    .ends_with(&format!(" · {extra} more listed and not read (bound 1024)")),
                "{}",
                lines.devices.text
            );
            assert_eq!(read.sysfs, SysfsCheck::Unchecked);
        }
        println!(
            "PX-056 read of {} interface lines with sysfs entries: {took:?}",
            MAX_NET_INTERFACES + extra
        );
        host.lines.clear();
    }
    // A file past the byte bound: lines of the longest kind fill it.
    let host = Host::new();
    let line = format!("{:>15}: {}\n", "x", ["18446744073709551615"; 16].join(" "));
    assert!(line.len() <= MAX_NETDEV_LINE_BYTES);
    let mut contents = HEADER.to_string();
    let mut index = 0;
    while (contents.len() as u64) <= MAX_NETDEV_BYTES {
        contents
            .push_str(&line.replace("              x", &format!("{:>15}", format!("i{index}"))));
        index += 1;
    }
    fs::write(host.proc().join("net/dev"), &contents).unwrap();
    let figure = ProcFsSource::with_root(host.proc())
        .with_clock(clock.clone())
        .snapshot()
        .system
        .network;
    let read = activity_of(&figure);
    assert_eq!(read.interfaces.len(), MAX_NET_INTERFACES);
    assert!(read.truncated);
    assert!(read.not_read >= 1);
    let lines = netio::describe(&figure, 0);
    assert!(
        lines.total.text.contains(&format!(
            "at least {} interfaces listed past the bound",
            read.not_read
        )),
        "{}",
        lines.total.text
    );
    assert!(!lines.total.text.contains("at least 0"));
}

#[cfg(target_os = "linux")]
mod live {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::Path;

    /// The live tests of this binary run one at a time, so no other live
    /// test's loopback traffic lands in a measured interval.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
        ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The most this test sends: one bounded transfer over loopback.
    const TRANSFER_BYTES: usize = 8 * 1024 * 1024;

    /// Sends [`TRANSFER_BYTES`] from one thread to another over a TCP
    /// connection on 127.0.0.1, every step under a timeout, and returns the
    /// bytes the receiver read.
    fn loopback_transfer() -> usize {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback listener");
        let address = listener.local_addr().unwrap();
        let receiver = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("the sender connects");
            stream
                .set_read_timeout(Some(Duration::from_secs(20)))
                .unwrap();
            let mut buffer = vec![0u8; 64 * 1024];
            let mut received = 0;
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) => return received,
                    Ok(count) => received += count,
                    Err(error) => panic!("the bounded transfer timed out or failed: {error}"),
                }
            }
        });
        let mut sender = TcpStream::connect_timeout(&address, Duration::from_secs(5)).unwrap();
        sender
            .set_write_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let chunk = vec![0xA5u8; 64 * 1024];
        for _ in 0..TRANSFER_BYTES / chunk.len() {
            sender.write_all(&chunk).unwrap();
        }
        drop(sender);
        receiver.join().unwrap()
    }

    /// What the kernel's own sysfs says an interface is, read here apart
    /// from the collector: the same facts, so a disagreement is a
    /// collector bug.
    /// `None` when the interface went away while it was read (a busy
    /// namespace): the caller reads again.
    fn sysfs_kind(name: &str) -> Option<&'static str> {
        let entry = Path::new("/sys/class/net").join(name);
        let flags = fs::read_to_string(entry.join("flags")).ok()?;
        let flags = u32::from_str_radix(flags.trim().trim_start_matches("0x"), 16).ok()?;
        let mut lower = false;
        for item in fs::read_dir(&entry).ok()? {
            lower |= item
                .ok()?
                .file_name()
                .to_string_lossy()
                .starts_with("lower_");
        }
        let device = fs::symlink_metadata(entry.join("device")).is_ok();
        let read = |attribute: &str| {
            fs::read_to_string(entry.join(attribute))
                .ok()
                .map(|text| text.trim().to_string())
        };
        let (link_type, iflink, ifindex) = (read("type")?, read("iflink")?, read("ifindex")?);
        // Unsupported attributes (EOPNOTSUPP) read as absent.
        let optional = |attribute: &str| {
            fs::read_to_string(entry.join(attribute))
                .ok()
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
        };
        let port = optional("phys_port_name").unwrap_or_default();
        // A devlink PCI function port name: [c<n>]pf<n>[(vf|sf)<n>].
        let representor = {
            let number = |text: &str| {
                text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len()
            };
            let mut rest = port.as_str();
            if rest.starts_with('c') && number(&rest[1..]) > 0 {
                rest = &rest[1 + number(&rest[1..])..];
            }
            match rest.strip_prefix("pf") {
                Some(after) if number(after) > 0 => {
                    let tail = &after[number(after)..];
                    tail.is_empty()
                        || ["vf", "sf"].iter().any(|kind| {
                            tail.strip_prefix(kind)
                                .is_some_and(|n| !n.is_empty() && number(n) == n.len())
                        })
                }
                _ => false,
            }
        };
        let function = fs::symlink_metadata(entry.join("device/physfn")).is_ok()
            || fs::read_link(entry.join("device/subsystem"))
                .map(|bus| bus.ends_with("auxiliary"))
                .unwrap_or(false);
        Some(if flags & 0x8 != 0 {
            "loopback"
        } else if lower {
            "stacked"
        } else if ["801", "802", "803"].contains(&link_type.as_str()) {
            "monitor"
        } else if device && representor && optional("phys_switch_id").is_some() {
            "representor"
        } else if device && iflink != ifindex {
            "carried"
        } else if device && function {
            "function"
        } else if device {
            "hardware"
        } else {
            "virtual"
        })
    }

    fn kind_of(topology: &NetTopology) -> &'static str {
        match topology.kind {
            NetKind::Loopback => "loopback",
            NetKind::Stacked { .. } => "stacked",
            NetKind::Hardware { .. } => "hardware",
            NetKind::Carried { .. } => "carried",
            NetKind::Virtual { .. } => "virtual",
            NetKind::Representor { .. } => "representor",
            NetKind::Monitor => "monitor",
            NetKind::Function { .. } => "function",
        }
    }

    fn counters<'a>(activity: &'a NetActivity, name: &str) -> &'a NetCounters {
        &find(activity, name).counters
    }

    /// PX-056 on a real kernel: the live source reads every interface of
    /// `/proc/net/dev` with its kind from `/sys/class/net`, each kind agrees
    /// with the kernel's own sysfs facts, and a bounded transfer over
    /// loopback moves `lo`'s byte and packet counters by at least its size
    /// (bytes) and by a count of packets far below it, and is measured as a
    /// rate. The host total sums exactly the hardware interfaces' movement,
    /// never loopback's, or says that this namespace has no hardware.
    #[test]
    fn a_bounded_loopback_transfer_moves_the_live_counters() {
        let _guard = one_at_a_time();
        // Every interface the kernel lists is read. Interfaces may come and
        // go in a busy namespace (containers starting beside this test), so
        // the names are compared with `/proc/net/dev` read just before and
        // just after, and taken again when the two reads differ.
        let names = || -> Vec<String> {
            fs::read_to_string("/proc/net/dev")
                .expect("a Linux host has /proc/net/dev")
                .lines()
                .skip(2)
                .filter_map(|line| {
                    line.split_once(':')
                        .map(|(name, _)| name.trim().to_string())
                })
                .collect()
        };
        let mut source = ProcFsSource::live();
        let mut tries = 0;
        let before = loop {
            let kernel = names();
            let before = source.snapshot().system;
            let before = activity(&before).clone();
            let read: Vec<String> = before
                .interfaces
                .iter()
                .map(|interface| interface.counters.name.clone())
                .collect();
            tries += 1;
            // Each kind agrees with the kernel's own sysfs facts, read here
            // apart from the collector; an interface gone meanwhile is
            // taken again, never a panic.
            let kinds: Vec<Option<(&'static str, Option<&'static str>)>> = before
                .interfaces
                .iter()
                .map(|interface| {
                    let topology = interface.topology.as_ref().ok()?;
                    Some((kind_of(topology), sysfs_kind(&interface.counters.name)))
                })
                .collect();
            let settled = kinds.iter().all(|kind| matches!(kind, Some((_, Some(_)))));
            if (kernel == names()
                && settled
                && read.len() == kernel.len().min(MAX_NET_INTERFACES)
                && read[..] == kernel[..read.len()])
                || tries == 5
            {
                assert_eq!(
                    read[..],
                    kernel[..read.len().min(kernel.len())],
                    "every interface the kernel lists is read"
                );
                for (interface, kind) in before.interfaces.iter().zip(&kinds) {
                    let name = &interface.counters.name;
                    let (ours, sysfs) =
                        kind.unwrap_or_else(|| panic!("{name}: {:?}", interface.topology));
                    assert_eq!(Some(ours), sysfs, "{name}");
                }
                break before;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        for interface in &before.interfaces {
            let name = &interface.counters.name;
            let topology = interface
                .topology
                .as_ref()
                .unwrap_or_else(|gap| panic!("{name}: {gap:?}"));
            println!(
                "PX-056 live interface: {name} index={} link={} {:?} lower={:?} master={:?} -> {:?}",
                topology.ifindex,
                topology.iflink,
                topology.kind,
                topology.lower,
                topology.master,
                netio::counted(&interface.topology)
            );
        }
        std::thread::sleep(Duration::from_millis(50));
        let received = loopback_transfer();
        assert_eq!(received, TRANSFER_BYTES);

        // Counters only grow, so a sample a little later only sees more: a
        // read that lands before the kernel has counted every packet is
        // simply taken again.
        let mut tries = 0;
        let after = loop {
            std::thread::sleep(Duration::from_millis(100));
            let after = source.snapshot().system;
            let after = activity(&after).clone();
            let moved = counters(&after, "lo")
                .rx_bytes
                .saturating_sub(counters(&before, "lo").rx_bytes);
            tries += 1;
            if (moved >= TRANSFER_BYTES as u64 && after.sysfs == SysfsCheck::Matches) || tries == 5
            {
                break after;
            }
        };
        let (lo_before, lo_after) = (counters(&before, "lo"), counters(&after, "lo"));
        let rx_bytes = lo_after.rx_bytes - lo_before.rx_bytes;
        let tx_bytes = lo_after.tx_bytes - lo_before.tx_bytes;
        let rx_packets = lo_after.rx_packets - lo_before.rx_packets;
        let tx_packets = lo_after.tx_packets - lo_before.tx_packets;
        println!(
            "PX-056 live lo: {rx_bytes} bytes and {rx_packets} packets received, {tx_bytes} bytes \
             and {tx_packets} packets sent around a {TRANSFER_BYTES}-byte loopback transfer"
        );
        assert!(rx_bytes >= TRANSFER_BYTES as u64 && tx_bytes >= TRANSFER_BYTES as u64);
        // Packets are not bytes: every packet carries at least 40 bytes of
        // headers, and the transfer took more than one.
        assert!(
            rx_packets >= 2 && rx_packets * 40 <= rx_bytes,
            "{rx_packets} {rx_bytes}"
        );
        assert!(
            tx_packets >= 2 && tx_packets * 40 <= tx_bytes,
            "{tx_packets} {tx_bytes}"
        );
        let lo = find(&after, "lo");
        match &lo.rate {
            NetRate::Measured { interval, .. } => {
                assert!(interval.rx_bytes >= TRANSFER_BYTES as u64);
                let cells = netio::cells(lo);
                println!("PX-056 live lo row: {cells:?}");
                assert!(matches!(&cells[3], Value::String(text) if text.ends_with("B/s")));
                assert!(matches!(&cells[5], Value::String(text) if text.ends_with(" packets/s")));
            }
            other => panic!("lo is measured: {other:?}"),
        }
        // The total is exactly the hardware interfaces' movement.
        let hardware: Vec<&NetInterface> = after
            .interfaces
            .iter()
            .filter(|interface| netio::counted(&interface.topology) == Counted::Yes)
            .collect();
        match netio::total(&after) {
            Total::Measured { interfaces, sum } => {
                let expected: u64 = hardware
                    .iter()
                    .map(|interface| {
                        interface.counters.rx_bytes
                            - counters(&before, &interface.counters.name).rx_bytes
                    })
                    .sum();
                assert_eq!(sum.rx_bytes, expected);
                assert!(!interfaces.contains(&"lo".to_string()));
                println!("PX-056 live total: {interfaces:?} {sum:?}");
            }
            Total::NoHardware { .. } => {
                assert!(hardware.is_empty());
                println!("PX-056 live total: this network namespace has no hardware interface");
            }
            other => panic!("the live host total is stated: {other:?}"),
        }
        for line in netio::describe(&Ok(after.clone()), 0).lines() {
            println!("PX-056 live line: {}", line.text);
        }
        // Published through a session, as a client receives it.
        let session = Session::mint();
        let mut live = ProcFsSource::live();
        let (mut view, _) = start_from_source(&session, &mut live).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        view.refresh(&session, &mut live).unwrap();
        for (_, cells) in table(&session) {
            println!("PX-056 live row: {}", cells.join(" | "));
        }
        let total = text(&session, NETWORK_TOTAL);
        assert!(
            total.starts_with("Host network total (")
                || total.starts_with("Host network total: none ("),
            "{total}"
        );
    }
}
