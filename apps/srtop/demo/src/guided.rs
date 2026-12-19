//! PX-096: the guided demo's disposable workers (D1 §§4, 22.9; D2 T35).
//!
//! `srtop-demo guided` starts the two workers srtop's **Guided demo steps**
//! (`--guided-demo`, apps/srtop/src/explain_view.rs) walk through: one that
//! spins one CPU thread (a sustained high CPU share) and one that grows by
//! 1 MiB every [`RAMP_STEP`] to [`RAMP_MIB`] MiB and then holds it (a
//! resident figure that rises, then stops rising). Both are PX-025 workers:
//! test-owned by one fresh owner token, validated against the worker's
//! fixed limits, ending by themselves at their deadline (at most
//! [`crate::worker::MAX_DURATION`]) or as soon as this owner goes away.
//!
//! The demo acts on no process but its own children. It never signals or
//! stops anything srtop shows, and srtop acts on nothing for it: an action
//! a user takes on a worker goes through srtop's ordinary controls and
//! their confirmation. When the workers end, [`run`] stops any still
//! running through its own handles, reaps them, and sweeps the owner token
//! to report how many of the run's processes are left (none, or it fails).

use crate::harness::{fresh_owner, wait_until_none_live, DemoWorker, OwnedProcess};
use crate::worker::{Mode, WorkerSpec, MAX_DURATION};
use std::{
    io::Write,
    path::Path,
    process::ExitStatus,
    time::{Duration, Instant},
};

/// The size the memory-ramp worker grows to.
pub const RAMP_MIB: u32 = 64;
/// How often it grows by 1 MiB: it rises for 32 s, then holds.
pub const RAMP_STEP: Duration = Duration::from_millis(500);
/// The workers' duration unless one is given: the worker's longest.
pub const DEFAULT_DURATION: Duration = MAX_DURATION;
/// How long a stopped worker has to end before it is killed.
pub const STOP_GRACE: Duration = Duration::from_secs(2);
/// How long the final sweep waits for the run's processes to be gone.
pub const SWEEP_TIMEOUT: Duration = Duration::from_secs(5);

/// The guided demo's workers under `owner`, each with `duration`.
pub fn specs(owner: &str, duration: Duration) -> Vec<WorkerSpec> {
    [
        Mode::Cpu { threads: 1 },
        Mode::MemoryRamp {
            mib: RAMP_MIB,
            step: RAMP_STEP,
        },
    ]
    .into_iter()
    .map(|mode| WorkerSpec {
        owner: owner.to_string(),
        mode,
        duration,
        fail_after: None,
    })
    .collect()
}

/// What one run did.
#[derive(Debug)]
pub struct Report {
    pub owner: String,
    /// Each worker's mode, PID and how it ended.
    pub workers: Vec<(&'static str, u32, ExitStatus)>,
    /// The run's processes still live after the sweep: empty unless
    /// cleanup failed.
    pub left: Vec<OwnedProcess>,
}

/// Starts the guided demo's workers with the worker binary `exe`, writes
/// what it started to `out`, waits until they end at `duration` (at most
/// [`MAX_DURATION`]), then stops and reaps any still running and sweeps the
/// owner token. Refuses an out-of-bounds duration before starting anything.
pub fn run(exe: &Path, duration: Duration, out: &mut dyn Write) -> Result<Report, String> {
    if duration.is_zero() || duration > MAX_DURATION {
        return Err(format!(
            "--duration-ms must be 1..={}",
            MAX_DURATION.as_millis()
        ));
    }
    let owner = fresh_owner();
    let specs = specs(&owner, duration);
    for spec in &specs {
        spec.validate()?;
    }
    let say = |out: &mut dyn Write, line: String| {
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    };
    say(out, format!("owner {owner}"));
    let mut running = Vec::new();
    for spec in &specs {
        // A worker that fails to start drops those already running, which
        // ends them.
        let worker = DemoWorker::spawn(exe, spec).map_err(|error| error.to_string())?;
        say(out, format!("worker {} {}", spec.mode.name(), worker.pid()));
        running.push((spec.mode.name(), worker));
    }
    say(
        out,
        format!(
            "guide: in srtop started with --process-history 120 --guided-demo, follow 'Guided demo steps': filter {}, then pick each worker by the PID above; the workers end by themselves within {} ms",
            srui_process_explorer::explain_view::GUIDE_WORKER_FILTER,
            duration.as_millis()
        ),
    );
    let deadline = Instant::now() + duration + STOP_GRACE;
    let mut workers = Vec::new();
    for (mode, mut worker) in running {
        let left = deadline.saturating_duration_since(Instant::now());
        let status = match worker.wait_timeout(left).map_err(|e| e.to_string())? {
            Some(status) => status,
            None => worker.stop(STOP_GRACE).map_err(|e| e.to_string())?,
        };
        say(out, format!("ended {mode} {} {status}", worker.pid()));
        workers.push((mode, worker.pid(), status));
    }
    let left = wait_until_none_live(&owner, SWEEP_TIMEOUT).map_err(|e| e.to_string())?;
    say(out, format!("cleanup owner={owner} live={}", left.len()));
    Ok(Report {
        owner,
        workers,
        left,
    })
}
