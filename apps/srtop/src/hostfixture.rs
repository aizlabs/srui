//! A deterministic small Linux host for looking at the window (PX-073-G16):
//! `srtop --fake-host`. Every other fixture states no disk and no interface,
//! so the Disks and Network pages, their cards and their inspectors would
//! show nothing on a machine with no `/proc`. This one states a host shaped
//! like the design's mocks (window-chrome.md §2): 36 processes with one busy
//! worker, four logical CPUs, memory and no swap, load and uptime, twelve
//! block devices (one NVMe disk, its partitions and loop devices) and three
//! interfaces (loopback, one hardware interface, one bridge).
//!
//! Every figure is a pure function of the scan number, so a run is
//! reproducible and a test may assert on it. It reads nothing from this
//! machine and names no real process: its status line says it is a fixture.

use std::time::{Duration, SystemTime};

use crate::source::{
    fixture_state, BootId, CappedRecords, Completeness, CpuInterval, CpuUsage, CreationToken,
    DiskActivity, DiskCounters, DiskDevice, DiskInterval, DiskKind, DiskRate, DiskTopology,
    DisplayName, HostId, Lineage, LoadAverages, MemoryFigures, NetActivity, NetCounters,
    NetInterface, NetInterval, NetKind, NetRate, NetTopology, Observed, PidNamespaceId, ProcessKey,
    ProcessRecord, ProcessSnapshot, ProcessSource, SnapshotTime, SourceId, SwapFigures, SysfsCheck,
    SystemCpu, SystemCpuInterval, SystemSample, ThreadScan, KIND_NOT_COLLECTED,
};

/// What the fixture says it is, as every source must.
pub const HOST_FIXTURE_STATUS_TEXT: &str = "Read-only · Fake host fixture (no real process)";

/// The fixture's processes: PID, name and resident memory in KiB. The first
/// is the busy worker; the rest idle with a small, steady CPU share.
const PROCESSES: [(u32, &str, u64); 36] = [
    (4410, "rdash-busy", 3_276),
    (4421, "rdash-net", 5_120),
    (4416, "rdash-disk", 9_625),
    (701, "srtop", 22_118),
    (1, "systemd", 12_697),
    (4398, "sshd: srui@notty", 6_963),
    (612, "sshd", 8_294),
    (388, "systemd-journald", 16_281),
    (4332, "rdash-t-4868", 3_174),
    (655, "chronyd", 3_993),
    (520, "dbus-daemon", 4_505),
    (548, "systemd-logind", 7_372),
    (431, "systemd-udevd", 6_144),
    (590, "amazon-ssm-agent", 18_739),
    (702, "agetty", 1_945),
    (4401, "bash", 4_710),
    (630, "rsyslogd", 5_632),
    (575, "irqbalance", 3_379),
    (498, "systemd-resolved", 12_083),
    (470, "systemd-networkd", 9_113),
    (566, "acpid", 1_638),
    (571, "cron", 2_457),
    (580, "polkitd", 8_089),
    (598, "snapd", 29_081),
    (640, "unattended-upgr", 20_172),
    (402, "multipathd", 27_136),
    (603, "networkd-dispat", 17_612),
    (607, "udisksd", 12_390),
    (645, "ModemManager", 10_854),
    (4381, "(sd-pam)", 3_481),
    (4380, "systemd --user", 10_035),
    (4377, "sshd: srui [priv]", 9_318),
    (4405, "rdash-background", 2_969),
    (4409, "sleep", 921),
    (2, "kthreadd", 0),
    (15, "rcu_sched", 0),
];

/// The fixture's block devices: name, minor number and kind.
fn devices() -> Vec<(&'static str, u32, DiskKind)> {
    let partition = || DiskKind::Partition {
        parent: "nvme0n1".to_string(),
    };
    vec![
        ("nvme0n1", 0, DiskKind::Disk),
        ("nvme0n1p1", 1, partition()),
        ("nvme0n1p14", 14, partition()),
        ("nvme0n1p15", 15, partition()),
        ("nvme0n1p16", 16, partition()),
        ("loop0", 100, DiskKind::Loop),
        ("loop1", 101, DiskKind::Loop),
        ("loop2", 102, DiskKind::Loop),
        ("loop3", 103, DiskKind::Loop),
        ("loop4", 104, DiskKind::Loop),
        ("loop5", 105, DiskKind::Loop),
        ("loop6", 106, DiskKind::Loop),
    ]
}

/// The option that pre-fills the fixture's recorded history before the
/// socket is served (PX-073-G15, second round), so a window opened for a
/// look or a capture shows traces and not a sliver at each graph's right
/// edge. Only with `--fake-host --dashboard`: no real source is ever
/// scanned ahead of time.
pub const PREFILL_OPTION: &str = "--prefill-history";
/// The longest history `--prefill-history` fills: the graphs' window.
pub const MAX_PREFILL_SECONDS: u32 = 900;
/// The most scans a pre-fill takes: a series keeps at most this many
/// samples (the metrics profile's bound), so more would only be evicted.
pub const MAX_PREFILL_SCANS: u32 = 900;
/// What a pre-fill selects on the server so their own histories are
/// recorded too: the fixture's busy process, its one counted disk and its
/// one hardware interface. They stay selected when the socket is served.
pub const PREFILL_PID: u32 = 4410;
pub const PREFILL_DISK: &str = "nvme0n1";
pub const PREFILL_INTERFACE: &str = "ens5";

/// The option that has a pre-fill also record this many of
/// [`PREFILL_RECORDINGS`] (PX-073-G20), so the Recorded page can be looked at
/// without waiting a quarter of an hour for its lines. Only with
/// [`PREFILL_OPTION`].
pub const PREFILL_RECORDINGS_OPTION: &str = "--prefill-recordings";
/// The processes a pre-fill records, in the order it starts them, each with
/// the percentage of the pre-fill at which it is started.
pub const PREFILL_RECORDINGS: [(u32, u32); 4] = [(4410, 0), (4416, 20), (4332, 30), (4421, 55)];
/// The recorded process that ends, and at which percentage.
pub const PREFILL_ENDS: (u32, u32) = (4332, 85);

/// The recordings a pre-fill of `scans` scans starts when asked for `count`:
/// each PID and the scan it is started at. Refused where the scans are too few
/// for the process that ends to be listed when it is started (the source's
/// scan 0 comes before the pre-fill's first).
pub fn prefill_recordings(count: usize, scans: u32) -> Result<Vec<(u32, u32)>, &'static str> {
    let at = |percent: u32| scans * percent / 100;
    let (ending, end) = PREFILL_ENDS;
    let starts: Vec<(u32, u32)> = PREFILL_RECORDINGS
        .into_iter()
        .take(count)
        .map(|(pid, percent)| (pid, at(percent)))
        .collect();
    let room = starts
        .iter()
        .all(|(pid, start)| *pid != ending || start + 1 < at(end));
    if room {
        Ok(starts)
    } else {
        Err(
            "--prefill-recordings needs a longer --prefill-history: too few samples to record a \
             process that ends",
        )
    }
}

/// The seconds `text` names for [`PREFILL_OPTION`]: whole seconds from 1 to
/// [`MAX_PREFILL_SECONDS`], never clamped.
pub fn parse_prefill_seconds(text: &str) -> Option<u32> {
    text.parse::<u32>()
        .ok()
        .filter(|seconds| (1..=MAX_PREFILL_SECONDS).contains(seconds))
}

/// How many scans, one sampling `interval` apart, fill `seconds` of
/// history: at least one, at most [`MAX_PREFILL_SCANS`].
pub fn prefill_scans(seconds: u32, interval: std::time::Duration) -> u32 {
    let interval_ms = interval.as_millis().max(1);
    let scans = u128::from(seconds) * 1000 / interval_ms;
    u32::try_from(scans)
        .unwrap_or(MAX_PREFILL_SCANS)
        .clamp(1, MAX_PREFILL_SCANS)
}

/// The view's clock for a pre-filled fixture. It stands still from its
/// creation until [`Self::run`], so the pre-fill's scans, each stepping it one
/// sampling interval ([`Self::advance`]), are exactly an interval apart on
/// every graph's timeline however long they take to compute; afterwards it
/// runs at the system clock's rate, ahead by the history filled. It never
/// goes back.
#[derive(Debug, Default)]
pub struct AheadClock {
    base: crate::procfs::SystemMonotonicClock,
    state: std::sync::Mutex<AheadState>,
}

#[derive(Debug, Default, Clone, Copy)]
struct AheadState {
    /// What the steps add up to.
    stepped: std::time::Duration,
    /// The system clock's time when this one began to run; `None` while it
    /// stands still.
    running_since: Option<std::time::Duration>,
}

impl AheadClock {
    fn state(&self) -> std::sync::MutexGuard<'_, AheadState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Steps the clock `step` further ahead.
    pub fn advance(&self, step: std::time::Duration) {
        let mut state = self.state();
        state.stepped = state.stepped.saturating_add(step);
    }

    /// Has the clock run from where it stands: the pre-fill is over.
    pub fn run(&self) {
        use crate::procfs::MonotonicClock;
        let now = self.base.now();
        self.state().running_since.get_or_insert(now);
    }
}

impl crate::procfs::MonotonicClock for AheadClock {
    fn now(&self) -> std::time::Duration {
        let state = *self.state();
        let ran = state
            .running_since
            .map_or(std::time::Duration::ZERO, |since| {
                self.base.now().saturating_sub(since)
            });
        state.stepped.saturating_add(ran)
    }
}

/// A deterministic host whose figures follow the scan number.
#[derive(Debug, Default)]
pub struct HostFixtureSource {
    scans: u64,
    /// A process that is gone from this scan on, and that scan.
    ends: Option<(u32, u64)>,
}

impl HostFixtureSource {
    pub const SOURCE: &'static str = "fake-host-v1";
    /// The account every fixture process but PID 1's belongs to.
    pub const CURRENT_UID: u32 = 1001;
    pub const ACCOUNT_NAMES: [(u32, &'static str); 2] = [(0, "root"), (Self::CURRENT_UID, "srui")];

    /// This host, whose process `pid` ends before scan `scan`.
    pub fn with_exit(self, pid: u32, scan: u64) -> Self {
        Self {
            ends: Some((pid, scan)),
            ..self
        }
    }

    /// A slow triangle wave in `0..=amplitude` with a period of 20 scans.
    fn wave(scan: u64, amplitude: u64) -> u64 {
        let phase = scan % 20;
        let rising = if phase < 10 { phase } else { 20 - phase };
        amplitude * rising / 10
    }

    fn key(pid: u32) -> ProcessKey {
        ProcessKey {
            source: SourceId(Self::SOURCE.into()),
            host: Observed::Known(HostId("fake-host".into())),
            boot: Observed::Known(BootId("fake-host-boot-0001".into())),
            pid_namespace: Observed::Known(PidNamespaceId(4_026_531_836)),
            pid: Observed::Known(pid),
            creation: CreationToken::Opaque(format!("host-{pid}")),
            thread: None,
        }
    }

    fn records(scan: u64) -> Vec<ProcessRecord> {
        PROCESSES
            .iter()
            .enumerate()
            .map(|(index, (pid, name, resident_kib))| {
                // Ticks of one second at 1000 ticks per second: the worker
                // near one whole CPU, the next few a few percent, the rest 0.
                let ticks = match index {
                    0 => 960 + Self::wave(scan, 30),
                    1 => 30 + Self::wave(scan + 3, 20),
                    2 => 20 + Self::wave(scan + 7, 12),
                    3..=6 => 7 - index as u64,
                    _ => 0,
                };
                ProcessRecord {
                    state: fixture_state(if index == 0 { b'R' } else { b'S' }),
                    kind: KIND_NOT_COLLECTED,
                    lineage: Lineage::new(if *pid == 1 { 0 } else { 1 }, u64::from(*pid) * 100),
                    owner: Observed::Known(if *pid < 1000 { 0 } else { Self::CURRENT_UID }),
                    key: Self::key(*pid),
                    display_name: DisplayName::from(*name),
                    resident: Observed::Known(resident_kib << 10),
                    cpu: CpuUsage::Measured(CpuInterval {
                        ticks,
                        ticks_per_second: 1000,
                        elapsed: Duration::from_secs(1),
                    }),
                }
            })
            .collect()
    }

    fn disks(scan: u64) -> DiskActivity {
        // 512-byte sectors over one second: the disk and its first
        // partition carry the activity, everything else is idle.
        let read = 600 + Self::wave(scan, 400);
        let written = 6_000 + Self::wave(scan + 5, 5_000);
        let devices = devices()
            .into_iter()
            .enumerate()
            .map(|(index, (name, minor, kind))| {
                let busy = index < 2;
                let (sectors_read, sectors_written) = if busy { (read, written) } else { (0, 0) };
                let whole = matches!(kind, DiskKind::Disk);
                DiskDevice {
                    counters: DiskCounters {
                        major: if matches!(kind, DiskKind::Loop) {
                            7
                        } else {
                            259
                        },
                        minor,
                        name: name.to_string(),
                        reads: 40_000 / (index as u64 + 1),
                        sectors_read: 322_560 / (index as u64 + 1) + sectors_read * scan,
                        writes: if busy { 90_000 } else { 0 },
                        sectors_written: if busy {
                            4_823_449 + sectors_written * scan
                        } else {
                            0
                        },
                        in_flight: if busy { 2 } else { 0 },
                        io_ms: 50_000,
                        discards: None,
                        flushes: whole.then_some(4_000 + scan * 4),
                    },
                    topology: Ok(DiskTopology {
                        kind,
                        lower: Vec::new(),
                        lower_omitted: 0,
                        diskseq: Some(index as u64 + 1),
                        stable_id: whole
                            .then(|| "uuid.34334687-6c3f-5f44-8502-eb184f5e353c".to_string()),
                        iostats: Some(true),
                    }),
                    rate: DiskRate::Measured(DiskInterval {
                        elapsed: Duration::from_secs(1),
                        reads: if busy { 12 } else { 0 },
                        sectors_read,
                        writes: if busy { 310 } else { 0 },
                        sectors_written,
                        io_ms: if busy { 184 } else { 0 },
                        discard_sectors: None,
                        flushes: whole.then_some(4),
                    }),
                }
            })
            .collect();
        DiskActivity {
            devices,
            not_read: 0,
            truncated: false,
        }
    }

    fn network(scan: u64) -> NetActivity {
        let received = 1_600_000 + Self::wave(scan + 2, 600_000);
        let sent = 180_000 + Self::wave(scan + 9, 90_000);
        let interface = |name: &str, index: u32, kind: NetKind, rx: u64, tx: u64| NetInterface {
            counters: NetCounters {
                name: name.to_string(),
                rx_bytes: 900_000_000 / u64::from(index) + rx * scan,
                rx_packets: 700_000 + scan * 40,
                tx_bytes: 120_000_000 / u64::from(index) + tx * scan,
                tx_packets: 400_000 + scan * 30,
            },
            topology: Ok(NetTopology {
                kind,
                ifindex: index,
                iflink: index,
                instance: Some(u64::from(index) + 100),
                lower: Vec::new(),
                lower_omitted: 0,
                master: None,
            }),
            rate: NetRate::Measured {
                interval: NetInterval {
                    elapsed: Duration::from_secs(1),
                    rx_bytes: rx,
                    rx_packets: rx / 1_200,
                    tx_bytes: tx,
                    tx_packets: tx / 900,
                },
                renamed_from: None,
            },
        };
        NetActivity {
            interfaces: vec![
                interface("lo", 1, NetKind::Loopback, 4_096, 4_096),
                interface(
                    "ens5",
                    2,
                    NetKind::Hardware {
                        bus: Some("pci".to_string()),
                    },
                    received,
                    sent,
                ),
                interface(
                    "docker0",
                    3,
                    NetKind::Virtual {
                        devtype: Some("bridge".to_string()),
                    },
                    0,
                    0,
                ),
            ],
            not_read: 0,
            truncated: false,
            sysfs: SysfsCheck::Matches,
        }
    }

    /// The system figures of scan `scan`.
    pub fn system(scan: u64) -> SystemSample {
        SystemSample {
            cpu: SystemCpu::Measured(SystemCpuInterval {
                busy: 1_010 + Self::wave(scan, 80),
                total: 4_000,
                cpus: Some(4),
            }),
            memory: Ok(MemoryFigures {
                total: 7_969_177_600,
                available: 4_860_000_000 - Self::wave(scan, 40) * (1 << 20),
            }),
            swap: Ok(SwapFigures { total: 0, free: 0 }),
            uptime: Ok(6_780 + scan),
            load: Ok(LoadAverages {
                one: 34 + Self::wave(scan, 20),
                five: 40,
                fifteen: 23,
            }),
            disks: Ok(Self::disks(scan)),
            network: Ok(Self::network(scan)),
            ..SystemSample::not_provided()
        }
    }
}

impl ProcessSource for HostFixtureSource {
    fn status_text(&self) -> &str {
        HOST_FIXTURE_STATUS_TEXT
    }

    fn accounts(&self) -> crate::owner::Accounts {
        crate::owner::Accounts::fixed(Self::CURRENT_UID, &Self::ACCOUNT_NAMES)
    }

    fn snapshot(&mut self) -> ProcessSnapshot {
        let scan = self.scans;
        self.scans += 1;
        ProcessSnapshot {
            source: SourceId(Self::SOURCE.into()),
            sampled_at: SnapshotTime(
                SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_590_420 + scan),
            ),
            records: {
                let mut records = Self::records(scan);
                if let Some((pid, _)) = self.ends.filter(|(_, at)| scan >= *at) {
                    records.retain(|record| record.key.pid != Observed::Known(pid));
                }
                records
            },
            vanished: 0,
            threads: ThreadScan::NotProvided,
            capped: CappedRecords::none(),
            completeness: Completeness::Complete,
            system: Self::system(scan),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_is_a_pure_function_of_the_scan_number() {
        let (mut first, mut second) = (HostFixtureSource::default(), HostFixtureSource::default());
        for _ in 0..25 {
            assert_eq!(first.snapshot(), second.snapshot());
        }
        let snapshot = HostFixtureSource::default().snapshot();
        assert_eq!(snapshot.records.len(), PROCESSES.len());
        assert_eq!(snapshot.system.disks.as_ref().unwrap().devices.len(), 12);
        assert_eq!(
            snapshot.system.network.as_ref().unwrap().interfaces.len(),
            3
        );
    }
}

#[cfg(test)]
mod prefill_tests {
    use super::*;
    use crate::procfs::MonotonicClock;
    use std::time::Duration;

    /// Every schedule that is not refused can be done: what is started is
    /// listed by the scan it is started after (the pre-fill's scan `n` is the
    /// source's `n + 1`), and ends within the pre-fill.
    #[test]
    fn a_prefill_that_cannot_record_what_it_was_asked_to_is_refused() {
        let end = |scans: u32| scans * PREFILL_ENDS.1 / 100;
        for scans in 1..=900 {
            for count in 0..=PREFILL_RECORDINGS.len() {
                let planned = prefill_recordings(count, scans);
                let listed = |(pid, at): &(u32, u32)| {
                    let mut source = HostFixtureSource::default()
                        .with_exit(PREFILL_ENDS.0, u64::from(end(scans)));
                    source.scans = u64::from(at + 1);
                    let records = source.snapshot().records;
                    records
                        .iter()
                        .any(|record| record.key.pid == Observed::Known(*pid))
                };
                match planned {
                    Ok(planned) => {
                        assert_eq!(planned.len(), count);
                        assert!(planned.iter().all(listed), "{scans} scans: {planned:?}");
                    }
                    Err(_) => assert!(count >= 3 && scans < 4, "{count} in {scans}"),
                }
            }
        }
        assert!(prefill_recordings(3, 1).is_err());
    }

    #[test]
    fn a_prefill_window_is_whole_seconds_within_the_graphs_window() {
        assert_eq!(parse_prefill_seconds("1"), Some(1));
        assert_eq!(parse_prefill_seconds("900"), Some(900));
        for refused in ["0", "901", "-1", "1.5", "", "all"] {
            assert_eq!(parse_prefill_seconds(refused), None, "{refused}");
        }
    }

    #[test]
    fn a_prefill_takes_one_scan_per_interval_within_a_series_bound() {
        let ms = Duration::from_millis;
        assert_eq!(prefill_scans(600, ms(1_000)), 600);
        assert_eq!(prefill_scans(300, ms(500)), 600);
        assert_eq!(prefill_scans(900, ms(500)), MAX_PREFILL_SCANS);
        assert_eq!(prefill_scans(1, ms(60_000)), 1);
    }

    #[test]
    fn the_stepped_clock_moves_by_its_steps_alone_until_it_runs() {
        let clock = AheadClock::default();
        let before = clock.now();
        // What a scan takes is no part of the history it fills.
        std::thread::sleep(Duration::from_millis(5));
        clock.advance(Duration::from_secs(450));
        std::thread::sleep(Duration::from_millis(5));
        clock.advance(Duration::from_secs(450));
        let filled = clock.now();
        assert_eq!(filled, before + Duration::from_secs(900));
        clock.run();
        std::thread::sleep(Duration::from_millis(5));
        let after = clock.now();
        assert!(after >= filled + Duration::from_millis(5));
        assert!(after < filled + Duration::from_secs(60));
    }
}
