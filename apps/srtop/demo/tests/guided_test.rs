//! PX-096 acceptance for the guided demo's workers: bounded, test-owned, a
//! resident figure that rises and then holds within its bound, and nothing
//! left after the run ends, after the run is interrupted, and after a
//! refused start.
//!
//! Every process these tests signal is one they started and have not reaped
//! (a [`DemoWorker`] or the `srtop-demo guided` [`Child`]), so its PID cannot
//! name anything else. Cleanup is checked by the run's unique owner token
//! ([`processes_with_owner`]), never by a process name.

use srtop_demo::{
    guided::{self, RAMP_MIB, RAMP_STEP, START_TIMEOUT, STOP_GRACE},
    harness::{fresh_owner, processes_with_owner, wait_until_none_live, DemoWorker},
    worker::{
        exit, Mode, WorkerSpec, MAX_DURATION, MAX_MEMORY_MIB, MAX_RAMP_STEP, MIN_RAMP_STEP,
        OWNER_ENV,
    },
};
use srui_process_explorer::{
    explain_view::{GUIDE_WORKER_FILTER, LINUX_COMM_BYTES},
    filter::FilterQuery,
};
use std::{
    io::{BufRead, BufReader},
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn worker_exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_srtop-demo-worker"))
}

fn ramp(owner: &str, mib: u32, step_ms: u64, duration_ms: u64) -> WorkerSpec {
    WorkerSpec {
        owner: owner.to_string(),
        mode: Mode::MemoryRamp {
            mib,
            step: Duration::from_millis(step_ms),
        },
        duration: Duration::from_millis(duration_ms),
        fail_after: None,
    }
}

fn none_live(owner: &str, within: Duration) {
    let live = wait_until_none_live(owner, within).unwrap();
    assert!(
        live.is_empty(),
        "processes of {owner} are still running: {live:?}"
    );
}

/// A process's resident memory in bytes, read the way each platform states
/// it: `/proc/<pid>/status` VmRSS on Linux, `ps -o rss=` (KiB) elsewhere.
fn resident(pid: u32) -> u64 {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        let line = status
            .lines()
            .find(|line| line.starts_with("VmRSS:"))
            .expect("VmRSS");
        let kib: u64 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        kib * 1024
    }
    #[cfg(not(target_os = "linux"))]
    {
        let output = Command::new("/bin/ps")
            .args(["-o", "rss=", "-p", &pid.to_string()])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .unwrap();
        let kib: u64 = String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .unwrap();
        kib * 1024
    }
}

#[test]
fn the_guided_workers_are_bounded_and_every_ramp_limit_is_refused_past_its_bound() {
    let owner = fresh_owner();
    let specs = guided::specs(&owner, MAX_DURATION);
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[0].mode, Mode::Cpu { threads: 1 });
    assert_eq!(
        specs[1].mode,
        Mode::MemoryRamp {
            mib: RAMP_MIB,
            step: RAMP_STEP
        }
    );
    for spec in &specs {
        spec.validate().unwrap();
        // The argument vector round-trips, owner flag first.
        let parsed = WorkerSpec::parse(&spec.to_args(), Some(&owner)).unwrap();
        assert_eq!(&parsed, spec);
    }
    let step = |ms: u64| ramp(&owner, 1, ms, 1000).validate();
    let size = |mib: u32| ramp(&owner, mib, 50, 1000).validate();
    let min = MIN_RAMP_STEP.as_millis() as u64;
    let max = MAX_RAMP_STEP.as_millis() as u64;
    assert!(step(min).is_ok() && step(max).is_ok());
    assert!(step(min - 1).is_err() && step(max + 1).is_err());
    assert!(size(1).is_ok() && size(MAX_MEMORY_MIB).is_ok());
    assert!(size(0).is_err() && size(MAX_MEMORY_MIB + 1).is_err());
    // A step past its bound is refused by the worker binary too, before it
    // allocates anything.
    let refused = Command::new(worker_exe())
        .args(ramp(&owner, 1, max + 1, 1000).to_args())
        .env(OWNER_ENV, &owner)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(exit::REFUSED));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--step-ms"));
    // `--step-ms` belongs to the ramp alone.
    let mut args = WorkerSpec {
        owner: owner.clone(),
        mode: Mode::Memory { mib: 1 },
        duration: Duration::from_secs(1),
        fail_after: None,
    }
    .to_args();
    args.extend(["--step-ms".into(), "50".into()]);
    assert!(WorkerSpec::parse(&args, Some(&owner)).is_err());
    // A run longer than a worker may live is refused before anything starts.
    let mut out = Vec::new();
    assert!(guided::run(
        worker_exe(),
        MAX_DURATION + Duration::from_millis(1),
        &mut out
    )
    .is_err());
    assert!(guided::run(worker_exe(), Duration::ZERO, &mut out).is_err());
    assert!(out.is_empty(), "nothing was started or printed");
}

/// PX-096 Codex review (PR #150): the filter srtop's guide names is the
/// worker binary's name as Linux shows a task's name, cut to
/// `LINUX_COMM_BYTES`, so the two cannot drift apart. On Linux the running
/// worker's own `/proc/<pid>/stat`, read the way srtop's procfs source reads
/// it, matches the guide's filter.
#[test]
fn the_guides_filter_is_the_worker_name_linux_shows() {
    let name = worker_exe().file_name().unwrap().to_str().unwrap();
    assert_eq!(name, "srtop-demo-worker");
    let shown = &name[..name.len().min(LINUX_COMM_BYTES)];
    assert_eq!(GUIDE_WORKER_FILTER, shown);
    let query = FilterQuery::parse(GUIDE_WORKER_FILTER);
    assert!(query.matches_name_and_command(shown, None));
    assert!(query.matches_name_and_command(name, None));
    #[cfg(target_os = "linux")]
    {
        let owner = fresh_owner();
        let worker = DemoWorker::spawn(worker_exe(), &ramp(&owner, 1, 50, 5_000)).unwrap();
        let pid = worker.pid();
        // Until it has exec'd the child carries the test binary's name.
        let deadline = Instant::now() + Duration::from_secs(5);
        let stat = loop {
            let bytes = std::fs::read(format!("/proc/{pid}/stat")).unwrap();
            let stat = srui_process_explorer::procfs::parse_stat(pid, &bytes).unwrap();
            if stat.display_name.as_str() == GUIDE_WORKER_FILTER || Instant::now() >= deadline {
                break stat;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(stat.display_name.as_str(), GUIDE_WORKER_FILTER);
        assert!(query.matches_name_and_command(stat.display_name.as_str(), None));
        drop(worker);
        none_live(&owner, Duration::from_secs(3));
        println!(
            "PX-096 live comm evidence: PID {pid} shown as {:?}",
            stat.display_name.as_str()
        );
    }
}

/// The ramp rises step by step, then holds: never more than its bound.
#[test]
fn a_memory_ramp_worker_rises_then_holds_within_its_bound() {
    let owner = fresh_owner();
    let mib = 12;
    let mut worker = DemoWorker::spawn(worker_exe(), &ramp(&owner, mib, 50, 10_000)).unwrap();
    let pid = worker.pid();
    std::thread::sleep(Duration::from_millis(100));
    let early = resident(pid);
    // 12 steps of 50 ms: grown well within 2 s, even on a loaded host.
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut grown = early;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
        grown = resident(pid);
        if grown >= early + ((u64::from(mib) - 2) << 20) {
            break;
        }
    }
    assert!(
        grown >= early + ((u64::from(mib) - 2) << 20),
        "rose: {early} -> {grown}"
    );
    std::thread::sleep(Duration::from_millis(600));
    let held = resident(pid);
    std::thread::sleep(Duration::from_millis(600));
    let later = resident(pid);
    // Within the bound (plus the binary's own few MiB) and no longer rising.
    assert!(
        held <= early + (u64::from(mib) << 20) + (2 << 20),
        "bounded: {early} -> {held}"
    );
    assert!(later <= held + (1 << 20), "holds: {held} -> {later}");
    let status = worker.stop(Duration::from_secs(2)).unwrap();
    assert_eq!(status.code(), Some(exit::STOPPED));
    none_live(&owner, Duration::from_secs(3));
    println!(
        "PX-096 memory-ramp evidence: pid {pid} resident {early} B at start, {grown} B grown, {held} B and {later} B held ({mib} MiB bound)"
    );
}

#[test]
fn the_guided_demo_runs_to_its_deadline_and_leaves_nothing() {
    let mut out = Vec::new();
    let started = Instant::now();
    let report = guided::run(worker_exe(), Duration::from_millis(1500), &mut out).unwrap();
    let elapsed = started.elapsed();
    let text = String::from_utf8(out).unwrap();
    assert!(report.left.is_empty(), "{report:?}");
    assert!(processes_with_owner(&report.owner).unwrap().is_empty());
    let modes: Vec<&str> = report.workers.iter().map(|(mode, ..)| *mode).collect();
    assert_eq!(modes, ["cpu", "memory-ramp"]);
    for (mode, _, status) in &report.workers {
        assert_eq!(
            status.code(),
            Some(exit::COMPLETED),
            "{mode} reached its deadline"
        );
    }
    assert!(elapsed < Duration::from_secs(6), "{elapsed:?}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], format!("owner {}", report.owner));
    assert!(lines[1].starts_with("worker cpu ") && lines[2].starts_with("worker memory-ramp "));
    assert!(lines[3].contains("--guided-demo") && lines[3].contains("'Guided demo steps'"));
    assert!(
        lines[3].contains(&format!("filter {GUIDE_WORKER_FILTER},")),
        "{}",
        lines[3]
    );
    assert_eq!(
        lines.last().copied(),
        Some(format!("cleanup owner={} live=0", report.owner).as_str())
    );
    println!("PX-096 guided run evidence ({elapsed:?}):\n{text}");
}

/// Signals `pid`, this test's own unreaped child, with `/bin/kill -<signal>`.
fn signal_own_child(pid: u32, signal: &str) {
    let status = Command::new("/bin/kill")
        .args([&format!("-{signal}"), &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "SIG{signal} {pid}");
}

/// Writes `content` to a new executable file `path` from a separate
/// `/bin/sh`, so no descriptor open for writing on it ever exists in this
/// test process. Written here, a child that another test of this binary
/// forks while the file is open inherits that descriptor until its own exec,
/// and executing the file meanwhile fails on Linux with ETXTBSY ("Text file
/// busy"). The writer has exited, with its descriptor, when this returns.
fn write_executable(path: &Path, content: &str) {
    let status = Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$1\" > \"$0\" && chmod 755 \"$0\""])
        .arg(path)
        .arg(content)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "wrote {}", path.display());
}

/// A worker's deadline counts from its own start, not from its spawn. Each
/// worker here starts through a wrapper that waits `STOP_GRACE + 2 s` before
/// exec'ing the worker (a loaded host's slow exec, made certain), so a
/// runner timing the deadline from the spawn stops both 2 s before they
/// reach it (exit `STOPPED`, the pre-push failure). Both run to their own
/// deadline, and the run still ends promptly after it.
#[test]
fn a_guided_worker_slow_to_start_still_runs_to_its_own_deadline() {
    let delay = STOP_GRACE + Duration::from_secs(2);
    assert!(delay < START_TIMEOUT);
    let dir = std::env::temp_dir().join(format!("{}-slow-start", fresh_owner()));
    std::fs::create_dir(&dir).unwrap();
    let wrapper = dir.join("slow-worker");
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\nsleep {}\nexec '{}' \"$@\"\n",
            delay.as_secs(),
            worker_exe().display()
        ),
    );
    let duration = Duration::from_millis(1500);
    let started = Instant::now();
    let result = guided::run(&wrapper, duration, &mut Vec::new());
    let elapsed = started.elapsed();
    let _ = std::fs::remove_dir_all(&dir);
    let report = result.unwrap();
    assert!(report.left.is_empty(), "{report:?}");
    assert!(processes_with_owner(&report.owner).unwrap().is_empty());
    for (mode, _, status) in &report.workers {
        assert_eq!(
            status.code(),
            Some(exit::COMPLETED),
            "{mode} ran to its own deadline"
        );
    }
    assert!(elapsed >= delay + duration, "{elapsed:?}");
    assert!(
        elapsed < delay + duration + Duration::from_secs(4),
        "{elapsed:?}"
    );
    println!("PX-096 slow-start evidence: {delay:?} late start, both completed in {elapsed:?}");
}

/// A stop the worker sees only after its deadline (it was descheduled across
/// it, as on a loaded host: here SIGSTOP holds it) asked for nothing the
/// deadline had not already done, so the worker reports that it completed.
#[test]
fn a_stop_a_worker_sees_only_after_its_deadline_reports_completion() {
    let owner = fresh_owner();
    let spec = WorkerSpec {
        owner: owner.clone(),
        mode: Mode::Threads { count: 1 },
        duration: Duration::from_millis(300),
        fail_after: None,
    };
    let mut worker = DemoWorker::spawn(worker_exe(), &spec).unwrap();
    let pid = worker.pid();
    assert!(worker.wait_started(START_TIMEOUT).is_some(), "started");
    signal_own_child(pid, "STOP");
    std::thread::sleep(Duration::from_millis(600));
    // The stop is in its lifeline before it runs again, past its deadline.
    let resume = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        signal_own_child(pid, "CONT");
    });
    let status = worker.stop(Duration::from_secs(5)).unwrap();
    resume.join().unwrap();
    assert_eq!(status.code(), Some(exit::COMPLETED), "{status:?}");
    none_live(&owner, Duration::from_secs(3));
}

/// Interrupted by SIGINT, SIGTERM or SIGKILL — none of which runs its
/// cleanup code — `srtop-demo guided` leaves no worker: their lifelines
/// close and they end at once, long before their 60 s deadline.
#[test]
fn interrupting_the_guided_demo_ends_every_worker() {
    for signal in ["INT", "TERM", "KILL"] {
        let mut demo = Command::new(env!("CARGO_BIN_EXE_srtop-demo"))
            .args(["guided", "--duration-ms", "60000"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(demo.stdout.take().unwrap()).lines();
        let owner = lines
            .next()
            .unwrap()
            .unwrap()
            .strip_prefix("owner ")
            .expect("the demo names its owner first")
            .to_string();
        let pids: Vec<u32> = (0..2)
            .map(|_| {
                let line = lines.next().unwrap().unwrap();
                line.rsplit(' ').next().unwrap().parse().unwrap()
            })
            .collect();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !pids.iter().all(|pid| {
            processes_with_owner(&owner)
                .unwrap()
                .iter()
                .any(|process| process.pid == *pid)
        }) {
            assert!(Instant::now() < deadline, "SIG{signal}: workers start");
            std::thread::sleep(Duration::from_millis(10));
        }
        // The demo is this test's own unreaped child, so its PID is still its.
        let status = Command::new("/bin/kill")
            .args([&format!("-{signal}"), &demo.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let interrupted = Instant::now();
        let ended = demo.wait().unwrap();
        assert!(ended.signal().is_some(), "SIG{signal} ended the demo");
        none_live(&owner, Duration::from_secs(3));
        println!(
            "PX-096 interruption evidence: SIG{signal} -> both guided workers gone in {:?}",
            interrupted.elapsed()
        );
    }
}
