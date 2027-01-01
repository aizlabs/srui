# R-Dashboard candidate: the measured native dashboard (PX-073-G02)

**Status: gate open.** This is the candidate dashboard release and its measured evidence. It is
not released: E2(d) and E4(b) fail in every run, E4(c) failed once (one resume at +300 ms) and is not re-checkable in the other runs, E3(c)'s
`warming up` was not observed live, E4(e) is not settled (its process-history half was not exercised and no run's host half is re-checkable), the split panes clip content the tasks read, the person's
keyboard and VoiceOver runs have not been done, and the user has not decided whether the dashboard
becomes srtop's default presentation.
PX-073-G06 closes the gate after its prerequisites (PX-022-G03, PX-031-G01, PX-070-G03, PX-073-G05). Passing
these criteria would not certify htop or btop parity. This record does not claim the dashboard is
better than btop: each comparison below is a measured number under named, matched conditions.

## The package

- **Client.** The unchanged generic macOS client, installed and updated through R1's path
  (`apps/srtop/r1/srui-r1-install.sh install|update|rollback`). Nothing in it is specific to the
  dashboard: it draws the metrics-profile graphs (PX-073) or, without the profile, their Standard
  Widget fallback tables.
- **Linux side.** `apps/srtop/rdash/srtop-dashboard-launch.sh SOCKET [--read-only] [--no-dashboard]
  [--refresh-interval-ms MS]` starts `srtop --live-source --dashboard --process-history 900
  --actions terminate` as your own user, with the R1 package's `sshd_config` subsystem line: the
  window can ask one process of your own account at a time to quit (SIGTERM), after a question that
  names it ([what it can do and what it refuses](../../../../README.md#what-srtop-can-do-to-processes)).
  `--read-only` starts the same window without `--actions`, and then it can do nothing to a process;
  `--no-dashboard` starts the R1 window, unchanged and read-only.
  **The runs below are of an earlier launcher.** Until 2027-01-01 (PX-073-G21, the user's decision)
  it had neither option, started srtop without `--actions` and offered no process action. The
  recorded runs used `--actions dry-run` and the earlier sheet with its Prepare button; they are not
  evidence for this change, and the gate stays open.
- **What it shows.** The four core panels (CPU, memory and swap, disk, network) above the
  searchable process table, the inspector with the selected process's sampled history (drill-down),
  panel configuration (PX-073-G03), and, per window, the client-owned host, account and session
  incarnation line (PX-095) and freshness and stale subtitles (PX-022-G01).

## Where and how it was measured

- **Named VM (A, both tools) and second host (B).** Two EC2 `c7i.xlarge` boxes, **on-demand**
  (a spot interruption would void a 35-minute run; user decision 2026-12-18), `eu-central-1a`,
  AMI `ami-0c19e5586843f456c` (Debian GNU/Linux 12.15), kernel `6.1.0-59-cloud-amd64`, 4 vCPU
  Intel Xeon Platinum 8488C, 7,982,400 KiB memory, no cgroup limit on the session, the host PID and
  network namespaces, about 132 processes at rest and 335 rows during the tasks (200 owned
  sleepers). openssh-server `1:9.2p1-2+deb12u10`. srtop, `srui-ssh-bridge` and `srtop-demo` built
  on the box from `65a27840` with rustc 1.99.1 `--release --locked` (`cloudbox.sh deploy`). srtop
  ran as `srui` with `--live-source --dashboard --process-history 900 --actions dry-run
  --refresh-interval-ms 1000` (or `2000`), restarted fresh for every run.
- **btop.** The pinned `btop-x86_64-unknown-linux-musl.tar.gz` of v1.4.8, downloaded into box A at
  run time and accepted only because its SHA-256 equals section 2's
  `af589cf82cc9ea9c29ce050b9239a13bef2d1492256d476156e1054a42ce89ad`; the binary reports
  `btop version: 1.4.8+87bb161`, `GPU_SUPPORT=false`. Run as `srui`, no setuid or setcap, `-u 1000`
  or `-u 2000`, over `ssh -tt` on a fixed 120 x 40 pseudo-terminal. Nothing from btop is in the
  repository.
- **Client.** MacBook Pro `Mac14,6` (Apple M2 Max, 12 cores, 32 GiB), macOS 26.4.1 (25E253), display
  1920 x 1080 at 60 Hz (scaled Retina), Swift 6.2.3, OpenSSH_10.2p1. The unchanged generic client
  behind the real ConnectionManager, driven by T35 (`ProcessExplorerDashboardGateTests`), windows
  of 1500 x 1024 points ("wide") or 760 x 560 ("compact").
- **Transport.** Both tools over SSH (chacha20-poly1305, no compression) through the same counting
  TCP relay on the Mac (`srtop-demo tcp-relay`) in front of box A's port 22. **RTT** (dashboard.md
  A13): the relay adds 0, 100, 300 or 600 ms on top of the real path, whose baseline (median TCP
  connect from the Mac) measured 30.8 / 38.0 / 100.6 ms (min / median / max over the runs); thresholds that scale with
  RTT use the effective RTT (baseline + added), and every one of them has the same outcome against
  the added RTT alone. A13's provenance is the orchestrator's brief, not a user decision; it was
  committed with the measurements and changes no threshold or outcome. Constrained bandwidth: 128 KiB/s each way at 100 ms added.
- **Workloads (section 11.2).** `background` 200 sleepers; `busy` one named CPU-bound shell for
  100 s; `trend` 10 s busy / 10 s idle for 80 s; `disk` 512 MiB in 8 MiB fsynced chunks over 24 s
  to `nvme0n1` (root volume), then deleted; `net` 256 MiB from box B to box A over the VPC at
  10 MiB/s (`enp39s0`); `cut` the relay's connections for 10 s, and for 480 s (twice the
  1,024-entry journal at the measured 4.27 commits/s); `replace` srtop restarted while attached.
  All owned by `srui`, bounded, ended by the harness. Reference values are the harness's own reads
  of `/proc/stat`, `/proc/diskstats` and `/proc/net/dev` every 100 ms on the box.
- **Runs.** 33 native runs (one configuration each, [summary](../evidence/PX-073-G02/summary.md), one JSON per run in
  [`native/`](../evidence/PX-073-G02/native/)): E1+E4 three times at each added RTT and three more at 0 ms with two
  rows matching the filter (`e4sel-*`); E1-E4 with the long cut once; E2+E3 twice more; three runs
  each of E1-E4 for a client without the metrics profile at 0 and 300 ms added, at a 2 s interval
  and in a compact window, and of E1+E4 at 128 KiB/s. The first 20 ran on two on-demand boxes, the
  13 reruns (verification round 1) on two spot boxes from the same revision's srtop. Raw logs stay
  outside the repository.
  Environment: [environment.txt](../evidence/PX-073-G02/environment.txt).

## Results against dashboard.md section 11.3

Every criterion is checked by the T35 run in the unchanged client; the keyboard-only and VoiceOver
runs (the other two of the three ways section 11.3 requires) are the person's, not yet done.

| Task | Criterion | Result | Measured (ranges over the runs) |
| --- | --- | --- | --- |
| E1 | (a) first row of the CPU sort within 2 intervals + 1 s | **pass** 31/31 | 1.06-2.23 s at 1 s (limit 3 s); 2.12-3.93 s at 2 s (limit 5 s) |
| E1 | (b) at most 3 user actions | **pass** 31/31 | 2: Sort by CPU, select the first row |
| E1 | (c) CPU panel median of 10 samples within ±2 pp of the reference | **pass** 31/31 | differences 0.00-0.19 pp (panel medians 25.5-25.7% busy of 4 CPUs) |
| E1 | (d) local feedback ≤ 50 ms at every RTT, ≤ 20 ms above 0 ms | **pass** 31/31 | max 2.2-11.1 ms at +0, 21.6 ms at +600 (10.6 ms above +0's highest); medians 0.56-2.16 ms |
| E1 | (e) inspector result within RTT + interval + 250 ms | **pass** 31/31 | 61-209 ms at +0, 170-265 at +100, 369-436 at +300, 676-835 at +600, 60-75 at 2 s (limits 1,281-2,291 ms) |
| E2 | (a) ≥ 3 transitions within one interval, host series and history | **not re-checkable** (15 runs) | recorded as passing (host series 7 of 7, 7 of 8 at 2 s; process history 6 of 6 to 7 of 8), but under a latency rule the PR #151 review found could understate the lag: it was measured at a sample that need not show the new state. The runs kept no per-sample series, so they cannot be re-checked. The harness now judges each transition at the sample whose window holds it (the rule below) and records the series; the rerun is PX-073-G06's |
| E2 | (b) fallback = published samples exactly, ±2 pp of the reference | **pass** 15/15 | all 60 rows exact (metrics profile); every row within ±2 pp of the reference, worst 0.40-1.44 pp (rows timed to the second) |
| E2 | (c) a 3-interval pause is a labelled gap with its duration, no zero | **pass** 9/15; **not re-checkable** 6 (numeric fallback) | fallback `paused 3s` (`paused 6s` at 2 s); no value inside the pause. In the 6 numeric-fallback runs the harness kept polled rows by their whole-second time, so of two rows sharing a second one was overwritten and could have hidden a zero (PR #151 review); it now keeps them by their item ids |
| E2 | (d) history viewable after exit, recording start shown, **no action enabled** | **fail** 0/15 | history kept and "exited: read-only, no action applies to it"; the server refuses Prepare ("Refused: the process left; ... nothing was requested") but **Prepare stays published enabled** (PX-031-G01) |
| E2 | (e) retained samples within section 7's caps | **pass** 15/15 | at most 900 per series, 60 fallback rows per series |
| E3 | (a) mean rates within ±10% of `/proc/diskstats`, `/proc/net/dev` | **pass** 9/15; **not re-checkable** 6 (numeric fallback) | write `nvme0n1`, receive and transmit `enp39s0` and their aggregates within 0.0-2.4%. The 6 numeric-fallback means were taken over rows kept by whole-second time, so a row sharing its second with another may be missing from them (PR #151 review); the harness now keeps rows by their item ids |
| E3 | (b) unit, scope, interval and sample time stated | **pass** 15/15 | e.g. `Disk: Disk read 0 B/s, Disk write 1.7 MiB/s, last read 02:40:49 UTC, every 1 s; last 15 min` |
| E3 | (c) `warming up` on the first sample, no zero | **not observed live** | a published `warming up` item was never seen: srtop's first published rate already spans two reads, and a compact panel keeps no history from srtop's start. The harness's "no false zero" half: no false zero found in 14 of 15 runs, but not re-checkable there: every one has a series beginning at 0 B/s, and the harness then read a missing /proc reference for its interval as no bytes moved (PR #151 review; it now records such a zero as unsettled, never a pass); in one numeric-fallback run (`full-fallback-0-r2`) a newly shown Disk write series began at 0 B/s while the harness's reads counted 4,096 B/s in the interval it assigned, which a fallback row's whole-second time leaves uncertain by up to 0.5 s; not resolved. Both are owned by PX-073-G06 |
| E3 | (d) no panel text names a process | **pass** 15/15 | |
| E3 | (e) structure changes once; per-sample traffic under 8 KiB/s | **pass** 15/15 | one structural transaction per Expand and Show series; dashboard transactions 1,273-1,294 B/s during the transfers (626-633 at 2 s) |
| E4 | (a) stale subtitle within 1 s of the EOF | **pass** 32/32 | 70-104 ms |
| E4 | (b) while stale: no zero, no selection change, **no action enabled** | **fail** 0/32 | values kept, no event sent, a stale click prepared nothing; but **Prepare is shown enabled** (PX-022-G03). The selection part was exercised only in the 13 reruns, where two rows matched the filter: the user's Down Arrow left the selection where it was and a T35 selection of the other row was refused in 13 of 13. In the first 19 runs one row matched, so it was not exercised there |
| E4 | (c) `RESUME_OK` after 10 s, resync after the long cut, within 12 x RTT + 3 s | **fail** 1/31; **not re-checkable** 30/31 + 1/1 | "current" was judged too loosely (PR #151 review): a panel counted as current when any one of its series had a sample newer than the reconnect, and a panel showing no series at all as current, so a Memory or Disk series that never recovered would have passed and the times below are lower bounds. The harness now records the panels and series each panel showed before the cut and requires every one of them back, each with a newer sample, timing completion at the latest (`DashboardGateCurrency`, unit tested); the published runs recorded neither, so their passes are not re-checkable and the miss stands (the stricter rule can only end later). Resume as measured: 1.32-2.08 s at +0, 2.19-4.11 at +100, 4.33-5.08 at +300, 7.35-7.40 at +600 (limits 3.4-10.7 s); **one numeric-fallback run at +300 ms took 10.74 s** against 7.00 s (`full-fallback-300-r3`; the cause is not determined: "connected" (SSH, the SRUI handshake and the resume together) came 6.73 s after the reconnect, under the limit, and every panel was current 4.01 s later, where the other five +300 ms runs took 0.28-0.88 s for that step; nothing timed the phases separately and the Mac was loaded (load average about 10), so the harness under load and the client's resume are both plausible. The harness now records the phases (PX-073-G06)); resync after the 480 s cut 2.82 s (limit 3.57 s) |
| E4 | (d) selection, filter and viewport kept after `RESUME_OK` | **pass** 31/31 | |
| E4 | (e) detached samples kept, none invented | host series **not re-checkable** 31 (each run's own check passed); process history **not exercised** 31 | host CPU series as the runs judged it: 10-11 samples for 10.0-10.6 s detached at 1 s; at 2 s, 5 samples for 10.0-10.1 s detached (5.0-5.1 expected), no gap, spacing one interval. Those checks (PR #151 review) compared only the samples strictly inside the cut, so a lost first or last detached sample left no spacing to see, and the count allowed 2 either way; with the numeric fallback the rows are timed only to the second (truncated) and srtop stamps a sample when its scan reads the clock, so at 1 s two rows one interval apart read 0, 1 or 2 s apart and the 1 s tolerance accepts a lost or an invented row. The runs recorded neither the samples bracketing the cut nor any row ids, so none is re-checkable. The harness now judges each series from the last sample at or before the cut to the first at or after the reconnect (both required): every step one interval within the tolerance, the span within half an interval (plus the rounding) of the steps times the interval, and, in either profile, the graph's fallback row ids, which the SDK issues from one counter per graph, rising with time with no hole in the rows the replica holds; it records the bracketed series and rows. The published runs never read the selected worker's history across the short cut. Both halves (`E4e`, `E4e-history`, `DashboardGateDetached`, unit tested) are PX-073-G06's rerun |
| E4 | (f) new incarnation shown, history restarts, no old intent | **pass** 31/31 (replacement); old intent: **pass** 30/31, **not exercised** 1 | rebuilt 1.05-7.14 s after the reconnect; a prepared intent existed before the restart and none after in 30 runs; in `full-metrics-0-long` the selected worker had ended during the long cut and the Prepare before the restart was refused, so no intent existed and the cleanup was not exercised (PR #151 review). The harness now prepares the intent on a fresh owned worker and records the cleanup as not exercised if none is prepared |

E2(a) rule (verification round 4): for each logged transition at time T, the containing sample is the first whose time t_k is at or after T, so t_k lies within one interval after T. The transition is shown when, within the tolerance, the sample before it shows the old level, the containing sample shows the old level moved by its expected overlap, old + f x (new - old) with f = (t_k - T) / (t_k - t_(k-1)), and the next sample shows the new level; the levels are the medians of the fully-old and fully-new samples, and the change must exceed twice the tolerance. The tolerance is 4 x 1.4826 x the median absolute deviation of the fully-in-phase samples from their phase medians, plus 2 x 100 x 0.01 s / interval percentage points of CPU clock-tick quantization, plus 0.05 for display rounding; a sample time known only to the second widens f by 0.5 s / interval each way, narrowed by consecutive samples being at least 0.75 intervals apart (two rows can share a second), and a gap is a spacing over 1.5 intervals + 1 s. The lag to the first sample that left the old level by more than the tolerance is reported for information only. At least 3 transitions must be shown in the host series and in the process history; no threshold changes.

Two-host isolation, numeric fallback (the wire profile decline), a 2 s interval, a compact window
and 128 KiB/s each ran three times; they pass and fail as above. Every RTT-scaled check has the same
outcome against the added RTT alone as against the effective RTT.

## Measurements (section 11.4)

| Condition (metrics profile, 1 s, wide) | Effective RTT ms | Local feedback max ms | Remote filter result ms | Inspector result ms | Resume s | Replacement s |
| --- | --- | --- | --- | --- | --- | --- |
| +0 ms | 31 / 39 / 101 | 3.9 / 4.7 / 9.3 | 58 / 116 / 174 | 61 / 127 / 209 | 1.32 / 1.46 / 2.08 | 1.05 / 1.39 / 2.93 |
| +100 ms | 139 / 140 / 148 | 3.9 / 4.6 / 5.8 | 184 / 193 / 238 | 170 / 209 / 265 | 2.30 / 2.34 / 2.36 | 2.02 / 2.07 / 2.19 |
| +300 ms | 333 / 338 / 343 | 3.9 / 4.9 / 5.6 | 364 / 379 / 387 | 372 / 390 / 421 | 4.33 / 4.46 / 4.54 | 4.17 / 4.20 / 4.44 |
| +600 ms | 632 / 636 / 645 | 4.3 / 17.5 / 21.6 | 673 / 683 / 722 | 676 / 680 / 835 | 7.35 / 7.40 / 7.40 | 7.05 / 7.08 / 7.14 |
| +100 ms, 128 KiB/s | 131 / 133 / 146 | 4.7 / 6.1 / 11.5 | 178 / 181 / 187 | 178 / 179 / 190 | 2.19 / 2.42 / 4.11 | 2.37 / 2.50 / 3.35 |
| +100 ms, compact window | 133 / 138 / 143 | 5.6 / 8.8 / 13.4 | 179 / 180 / 188 | 171 / 190 / 194 | 2.51 / 2.59 / 2.70 | 2.04 / 2.20 / 2.32 |
| +0 ms, numeric fallback | 33 / 33 / 39 | 2.2 / 5.9 / 11.1 | 59 / 66 / 78 | 63 / 68 / 209 | 1.65 / 1.77 / 1.85 | 1.08 / 1.08 / 1.18 |
| +300 ms, numeric fallback | 333 / 337 / 343 | 3.5 / 4.5 / 7.2 | 372 / 376 / 385 | 369 / 401 / 436 | 4.66 / 5.08 / 10.74 | 4.09 / 4.53 / 4.97 |
| +0 ms, 2 s interval | 32 / 37 / 41 | 4.1 / 5.5 / 9.8 | 61 / 72 / 73 | 60 / 61 / 75 | 1.39 / 1.64 / 1.83 | 1.07 / 1.15 / 1.29 |

- **Payload against transport** (E1's 60 s window: 335 rows, 200 sleepers and a busy worker, default
  layout): SRUI payload down 3,501-4,202 B/s, of which the dashboard's own transactions 681-713 B/s
  (bound 8,192 B/s); encrypted SSH down 3,606-4,326 B/s, up about 26 B/s. At 2 s: 2,103-2,385 B/s
  payload, 343-349 B/s dashboard, 2,177-2,461 B/s encrypted. During E3's transfers (Disk and Network
  expanded, one device series each): dashboard 1,273-1,294 B/s, the PX-055/PX-056 sections
  2,313-2,900 B/s (reported beside the bound, A12), all transactions 4,774-5,246 B/s.
- **PX-027's RTT matrix on the VM** ([rtt.md](../evidence/PX-073-G02/rtt/rtt.md); its probe offers only the standard
  profile, so it is a numeric-fallback client): attach 718 / 1,526 / 3,462 / 6,178 ms (median) at
  0 / 100 / 300 / 600 ms added; catch-up 64-74 KB; steady payload 3.4-4.8 KB/s, encrypted within 2%.
- **Collection overhead** (60 s, `background` and `busy`, a client attached): srtop 1.19-1.44% of
  one CPU at 1 s (0.63-0.71% at 2 s) and 14.4-18.5 MiB resident; `srui-ssh-bridge` 0.00-0.02% and 1.3-5.1 MiB.
- **Memory and queue caps.** No series passed 900 samples and no fallback table passed 60 rows per
  series (the fallback cap was reached, as designed); srtop's resident memory stayed under 19 MiB.
  Queue depths were not instrumented: no run saw a §26 limit refusal, a dropped connection outside
  the planned cuts, or an event sent while stale.
- **A resume near the journal's end (observation, not a criterion).** In an aborted earlier run a
  280 s cut was still covered by the journal: `RESUME_OK` replayed about 1,000 transactions
  (1.23 MB) and the window was current only 21.8 s after the reconnect, at +0 ms. Section 11.3 bounds
  only the 10 s resume and the long cut's resynchronization, both of which pass.

## btop v1.4.8, observed under the same conditions

Observed, never pass/fail ([btop/](../evidence/PX-073-G02/btop/)). Same box, same account, same workload as E1's
window (200 sleepers and one busy worker), same relay at 0 ms added, three runs each:

| | btop `-u 1000` | srtop session, 1 s (E1 window) | btop `-u 2000` | srtop session, 2 s |
| --- | --- | --- | --- | --- |
| Encrypted SSH down B/s | 17,225 / 17,311 / 17,352 | 3,606-4,326 | 8,589 / 8,715 / 8,767 | 2,177-2,461 |
| Encrypted SSH up B/s | 12 | about 26 | 6 | about 26 |
| CPU, % of one CPU | 0.41-0.43 (btop) | 1.19-1.44 (srtop) + 0.00-0.02 (bridge) | 0.20-0.22 | 0.63-0.71 (srtop) |
| Resident memory | 2.84-2.85 MiB | 14.4-18.5 MiB + 1.3-5.1 MiB | 2.84 MiB | 14.6-17.5 MiB |

btop's stream is its 120 x 40 terminal (`ssh -tt`); srtop's is the semantic payload of a 1500 x 1024
point window, whose size does not change it. btop's displayed figures were not read, so no btop
field is compared with srtop's, and btop's tasks were not timed. Field definitions differ (for
example btop's memory "used" against srtop's `MemTotal - MemAvailable`); none is compared.

## Two-host isolation

`twoHostsKeepSelectionHistoryAndIntentApart` ([isolation.json](../evidence/PX-073-G02/isolation.json)), two windows of
two cloudboxes at once: a worker started on B is listed in B's window and never in A's; B's
selection, its recorded history and a prepared (dry-run) intent never appear in A's inspector,
history line, drill-down or action status; the identity lines differ
(`srui@<A>:22 · session ...` and `srui@<B>:22 · session ...`) and so do the windows' tab groups; a
cut of A's transport leaves B connected and advancing. 3 of 4 pass; the listing check is not
re-checkable: A's window filtered to `rdash` with no such process on A, so "never in A" held for an
empty listing, and whether A applied commits meanwhile was not recorded (PR #151 review). The
harness now requires A connected and its revision advancing over those 10 s, and records B's
intent kept apart as its own check (`isolation-intent`; in this run B's "Prepared #1" never reached
A's action status).

## Split-pane clipping

Measured in every run (`clippingCheck`): a node whose content runs past its pane's right edge cannot be
scrolled sideways (the generic `SplitRendering.swift` limitation). In the wide window the sampling
status line starts 1,015 points past the 1,444-point pane; once a process is selected and the device
panels are expanded, the inspector's history line (about 1,580 points, its "recorded since" time
at the end) and the filter status line (ending about 140 points past the pane) are cut too. In the
compact window (704-point pane) the inspector's process line, history line, filter and action
status, the memory and network graphs, the drill-down and the process table are all wider than the
pane. T35 and VoiceOver read the semantic text, so the automated criteria are unaffected, but a
sighted person would not see E1's filter result or E2(d)'s recording start in full: generic
renderer prerequisite **PX-070-G03**, not a dashboard workaround.

## Optional panels

GPU is out of scope for this gate (CPU-only boxes, no GPU; user decision 2026-12-18): no GPU panel
exists (PX-060, PX-061) and none was tested. Per-CPU, CPU frequency and temperature panels do not
exist yet (PX-052, PX-053); the CPU panel is the aggregate of the box's 4 logical CPUs. Their
absence does not suppress or delay the four core panels, which were all present in every run.

## Default presentation: evidence and recommendation

The decision is the user's (PX-073-G06 records it). Evidence:

- **Workflows.** E1, E3 (but for E3(c), not observed live) and most of E2 and E4 pass (E2(a), E4(c) and E4(e) not re-checkable) at every
  RTT, both profiles, both intervals, a compact window and 128 KiB/s; the two consistent failures
  are about the Prepare button's enabled state and occur with or without the dashboard whenever
  actions are offered (R1 offers none). One resume at +300 ms in a numeric-fallback run missed its
  bound (10.74 s against 7.00 s); its cause is not determined (see E4(c) above).
- **Cost on the same box** ([default-compare/](../evidence/PX-073-G02/default-compare/), numeric-fallback probe, 1 s,
  busy, 0 ms added, three runs): catch-up snapshot 45,820 B without the dashboard against 66,974 B
  with it (+46%); steady payload 4,106 against 4,258 B/s (+4%); idle srtop 0.48% against 0.58% of a
  CPU and 9.8 against 13.2 MiB (+3.4 MiB). A client with the metrics profile receives about 700 B/s of
  dashboard transactions in the default layout (9% of the bound). The row ceiling drops from 25,000
  to 22,659 of the widest rows (PX-073-G01).
- **Not yet known.** The person's keyboard and VoiceOver run; how the compact window reads to a
  sighted user while panes clip (PX-070-G03).

**Recommendation: do not make it the default yet.** Keep `--dashboard` opt-in (the dashboard
launcher) until PX-073-G06 passes: the two failed criteria fixed, the person's run done, the
clipping fixed. Then, given that the measured cost is small (+4% steady traffic, +3.4 MiB, +21 KB per
catch-up) and every workflow passes, make the dashboard the default with an explicit way back to
the R1 shell for very large hosts (the lower row ceiling) and for anyone who wants the plainer
window. The tradeoff the other way: making it the default now would ship a window whose controls
mislead in two named cases and whose compact layout hides task content.

## Open items

- PX-022-G03: stale windows show event-sending controls enabled (E4(b)).
- PX-031-G01: Prepare published enabled for a historical target (E2(d)).
- PX-070-G03: split-pane content clipped (E1 filter result, E2(d) recording start, compact window).
- PX-073-G05: no client option to decline the metrics profile, so the person cannot run VoiceOver on
  the numeric fallback.
- PX-073-G06: the person's checklist ([apps/srtop/rdash/CHECKLIST.md](../../../../rdash/CHECKLIST.md)),
  the rerun after the prerequisites, and the default-presentation decision.
- Not measured: btop's task completion and field values (observed only); a 0 ms effective RTT (the
  Mac's path to the VM measured 30.8 / 38.0 / 100.6 ms, min / median / max; PX-025 and PX-027 cover lower
  RTT on local fixtures).

## Reproduce

[apps/srtop/rdash/README.md](../../../../rdash/README.md): `gate.sh up`, `deploy`, `build`, `env`,
`matrix`, `btop`, `rtt`, `isolation`, `audit`, then `gate.sh down`, always. `gate.sh matrix --list`
prints the 33 runs `matrix` makes, with the labels and settings of the published ones. The published
set was produced in two sessions: the first 20 runs by the earlier `matrix`, the other 13 by
`gate.sh native` calls with the labels and settings `matrix` now lists (`e4sel-metrics-0-r1..r3` and
runs 2 and 3 of the fallback, 2 s, compact and 128 KiB/s conditions). Since verification round 1
every E4 run lists two owned rows; since round 2 the resume's phases are recorded (`... phases`).
