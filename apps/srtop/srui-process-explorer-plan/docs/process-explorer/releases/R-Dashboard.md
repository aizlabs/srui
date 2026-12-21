# R-Dashboard candidate: the measured native dashboard (PX-073-G02, PX-073-G06)

**Status: gate open, on two items only.** PX-073-G06 reran the automated evaluation on fresh EC2
cloudboxes after its prerequisites (PX-022-G03, PX-031-G01, PX-070-G03, PX-073-G05): the full
`gate.sh matrix` run set (33 runs) and two-host isolation. Every section 11.3 criterion the harness
judges passed in every run where it applies, except E3(c)'s in-run "no false zero" check, which
could not place a few kilobytes of background disk writes on either side of srtop's read in 9 of
15 runs (no false zero was found in any run, and a re-judgement on srtop's own read times, below,
settles all 15). What keeps the gate open:

- **The person's keyboard-only and VoiceOver runs** of E1-E4 ([CHECKLIST.md](../../../../rdash/CHECKLIST.md),
  item 17 on the numeric fallback): prepared, not yet done.
- **Two decisions for the user on E3(c)** (section 11.3 is not amended here): whether `warming up`
  observed at the first sample of a new baseline (after a Resume) settles "`warming up` on the first
  sample" (srtop's very first read is never in a series), and whether the fitted-read-time
  re-judgement settles its "no zero" half. A third note for the user: three short-cut resumes pass
  section 11.3 E4(c) against the effective RTT (A13) but would miss it against the added RTT alone.

The user decided on 2026-12-21 that the dashboard becomes the package's default presentation once
the gate passes; PX-073-G06 makes that change on its branch, and it must not ship before the gate
closes ([Default presentation](#default-presentation-the-users-decision-and-its-evidence)). Passing
these criteria would not certify htop or btop parity. This record does not claim the dashboard is
better than btop: each comparison below is a measured number under named, matched conditions.

## The package

- **Client.** The unchanged generic macOS client, installed and updated through R1's path
  (`apps/srtop/r1/srui-r1-install.sh install|update|rollback`). Nothing in it is specific to the
  dashboard: it draws the metrics-profile graphs (PX-073) or, without the profile, their Standard
  Widget fallback tables; `srui-client --decline-profile io.github.aizlabs.srui.metrics/1`
  (PX-073-G05) asks for the fallback.
- **Linux side.** `apps/srtop/rdash/srtop-dashboard-launch.sh SOCKET [--no-dashboard]
  [--refresh-interval-ms MS]` starts `srtop --live-source --dashboard --process-history 900` as your
  own user, with the R1 package's `sshd_config` subsystem line; `--no-dashboard` starts R1's window
  (`srtop --live-source`). Since PX-073-G06 it is the R1 package's documented launch
  (`apps/srtop/r1/README.md`, "The Linux side"). It offers no process action. srtop's own
  `--dashboard` option is unchanged.
- **What it shows.** The four core panels (CPU, memory and swap, disk, network) above the
  searchable process table, the inspector with the selected process's sampled history (drill-down),
  panel configuration (PX-073-G03), and, per window, the client-owned host, account and session
  incarnation line (PX-095) and freshness and stale subtitles (PX-022-G01).

## Where and how it was measured (PX-073-G06)

- **Named VM (A, both tools' box) and second host (B).** Two EC2 `c7i.xlarge` boxes, **spot**
  (the user's standing rule; neither was interrupted), `eu-central-1a`, AMI
  `ami-0c19e5586843f456c` (Debian GNU/Linux 12.15), kernel `6.1.0-59-cloud-amd64`, 4 vCPU Intel
  Xeon Platinum 8488C, 7,982,400 KiB memory, no cgroup limit on the session, the host PID and network
  namespaces, about 135-142 processes at rest and 335 rows during the tasks (200 owned sleepers).
  openssh-server `1:9.2p1-2+deb12u10`. srtop and `srui-ssh-bridge` built on the box with rustc
  1.99.1 `--release --locked` (`gate.sh deploy`) from the revision under test, `c758fba3`; srtop's
  binary (SHA-256 `19f43c3b…`) was the same at every deployment of the ticket, since its commits
  change only the gate's Swift test and `summarize.py`, so it is `origin/main` `9f1023b3`'s srtop
  with all four prerequisites. srtop ran as `srui` with `--live-source --dashboard
  --process-history 900 --actions dry-run --refresh-interval-ms 1000` (or `2000`), restarted fresh
  for every run.
- **Client.** MacBook Pro `Mac14,6` (Apple M2 Max, 12 cores, 32 GiB), macOS 26.4.1 (25E253),
  display 1920 x 1080 at 60 Hz (scaled Retina), Swift 6.2.3, OpenSSH_10.2p1. The unchanged generic
  client behind the real ConnectionManager, driven by T35 (`ProcessExplorerDashboardGateTests`),
  windows of 1500 x 1024 points ("wide") or 760 x 560 ("compact").
- **Transport.** Both over SSH (chacha20-poly1305, no compression) through the counting TCP relay
  on the Mac (`srtop-demo tcp-relay`) in front of box A's port 22. **RTT** (dashboard.md A13): the
  relay adds 0, 100, 300 or 600 ms on top of the real path. The Mac reached the internet through a
  VPN exit during these runs, so the path's baseline (median TCP connect from the Mac, per run) was
  49.9 / 57.4 / 212.2 ms (min / median / max), higher and more variable than PX-073-G02's
  30.8 / 38.0 / 100.6. Constrained bandwidth: 128 KiB/s each way at 100 ms added.
- **Workloads (section 11.2).** As PX-073-G02: `background` 200 sleepers; `busy` one named
  CPU-bound worker for 100 s; `trend` 10 s busy / 10 s idle for 80 s; `disk` 512 MiB in 8 MiB fsynced
  chunks over 24 s to `nvme0n1`, then deleted; `net` 256 MiB from B to A over the VPC at 10 MiB/s
  (`enp39s0`); `cut` 10 s, and 480-504 s (twice the 1,024-entry journal at the measured
  4.07-4.27 commits/s, confirmed by `resynchronizing`); `replace` srtop restarted while attached;
  E3 also pauses for one interval with the device panels expanded (E3c-warming). All owned by
  `srui`, bounded, ended by the harness. References are the harness's own reads of `/proc/stat`,
  `/proc/diskstats` and `/proc/net/dev` every 100 ms on the box (E3(c)'s on its tmpfs).
- **Runs.** The 33 runs `gate.sh matrix --list` prints
  ([matrix-list.txt](../evidence/PX-073-G06/matrix-list.txt); one JSON per run in
  [`native/`](../evidence/PX-073-G06/native/), [summary](../evidence/PX-073-G06/summary.md)): E1-E4
  with the long cut once; E1+E4 three times at each added RTT and three more at 0 ms (`e4sel-*`);
  E2+E3 twice more; three runs each of E1-E4 for the numeric-fallback client at 0 and 300 ms added,
  at a 2 s interval and in a compact window, and of E1+E4 at 128 KiB/s. Every condition at least
  three times (section 11.1) but the long cut (once). Runs 1-18 by `gate.sh matrix`, 19-33 by
  `gate.sh native` with `--list`'s labels and settings after the matrix's shell was ended (the
  completion note); `full-metrics-100-compact-r2` ran twice, its first attempt ending early on an
  SSH connection reset (it does not count). Environment:
  [environment.txt](../evidence/PX-073-G06/environment.txt).

## Results against dashboard.md section 11.3

Every criterion below is checked by the T35 run in the unchanged client; the keyboard-only and
VoiceOver runs (the other two of the three ways section 11.3 requires) are the person's, pending.
PX-073-G02's published runs are superseded by these for every criterion.

| Task | Criterion | Result | Measured (ranges over the runs) |
| --- | --- | --- | --- |
| E1 | (a) first row of the CPU sort within 2 intervals + 1 s | **pass** 31/31 | 1.11-2.14 s at 1 s (limit 3 s); 2.30-3.89 s at 2 s (limit 5 s) |
| E1 | (b) at most 3 user actions | **pass** 31/31 | 2: Sort by CPU, select the first row |
| E1 | (c) CPU panel median of 10 samples within ±2 pp of the reference | **pass** 31/31 | differences 0.00-0.25 pp |
| E1 | (d) local feedback ≤ 50 ms at every RTT, ≤ 20 ms above 0 ms | **pass** 31/31 | max 1.98-11.88 ms at +0 and 1 s, 15.62 ms at +300, 10.49 ms at +600; 9.95-42.41 ms in the three 2 s runs (+0); medians 0.60-2.12 ms |
| E1 | (e) inspector result within RTT + interval + 250 ms | **pass** 31/31 | 68-272 ms at +0, 170-416 at +100, 382-612 at +300, 709-741 at +600 (limits 1,301-2,334 ms) |
| E2 | (a) ≥ 3 transitions within one interval, host series and history (the rule below) | **pass** 15/15 | host series 5-7 of 6-7 shown, process history 5-7 of 6-7; every run's per-sample series recorded (`E2a_host_series`, `E2a_process_series`) |
| E2 | (b) fallback = published samples exactly, ±2 pp of the reference | **pass** 15/15 | 60 of 60 fallback rows exact in every metrics run; worst row 0.55-1.27 pp from the reference |
| E2 | (c) a 3-interval pause is a labelled gap with its duration, no zero | **pass** 15/15 | fallback `paused 3s` (`paused 6s` at 2 s), a native paused gap with the metrics profile; no value inside the pause |
| E2 | (d) history viewable after exit, recording start shown, no action enabled | **pass** 15/15 | "exited: read-only, no action applies to it"; **Prepare published not enabled** (PX-031-G01) |
| E2 | (e) retained samples within section 7's caps | **pass** 15/15 | at most 900 per series, 60 fallback rows per series |
| E3 | (a) mean rates within ±10% of `/proc/diskstats`, `/proc/net/dev` | **pass** 15/15 | write `nvme0n1`, receive and transmit `enp39s0` and their aggregates within 0.0-1.9% |
| E3 | (b) unit, scope, interval and sample time stated | **pass** 15/15 | |
| E3 | (c) `warming up` on the first sample | **observed live** 15/15 (`E3c-warming`), on a new baseline | after a one-interval Pause and Resume every Disk and Network rate series (aggregates and the shown device's) began with `warming up`, never a value or a zero. srtop's very first read is never in a series: every panel is compact at its first scan, and a series shown later begins with the collector's current rate. **User decision** whether this settles the criterion |
| E3 | (c) no zero | in-run check **fail** 9/15 (ambiguous), pass 6/15; **no false zero** in 15/15 by the re-judgement | the in-run check bounds the bytes in a first 0 B/s item's interval allowing srtop's read up to 0.25 s before its stamp (and a fallback row's whole second): in 9 runs 0 bytes certainly and 12-45 KiB/s possibly fell in it (background writes near the boundary), so it could not decide. `summarize.py` fits srtop's read-to-stamp lag to every Disk and Network item each run recorded: 0.00-0.09 s with the metrics profile, srtop's items equal to the box's own reads within 0.04-16% of the bytes moved (the larger errors are single writes on a read boundary); at that lag every first zero of all 15 runs held 0 bytes certainly and possibly. The possible false zero of PX-073-G02's `full-fallback-0-r2` is thereby ruled out as the harness's timing; the box-side reads are kept (`native/*.e3-first.jsonl`). **User decision** whether the re-judgement settles it |
| E3 | (d) no panel text names a process | **pass** 15/15 | |
| E3 | (e) structure changes once; per-sample traffic under 8 KiB/s | **pass** 15/15 | one structural transaction per Expand and Show series; dashboard transactions 1,280-1,329 B/s during the transfers (646-653 at 2 s) |
| E4 | (a) stale subtitle within 1 s of the EOF | **pass** 32/32 | 78-190 ms |
| E4 | (b) while stale: no zero, no selection change, no action enabled | **pass** 32/32 | values unchanged from the stale onset to the end of the cut; the user's Down Arrow and a T35 selection refused (two rows listed in every run); **Prepare shown not enabled** (PX-022-G03); a stale click sent nothing |
| E4 | (c) `RESUME_OK` after 10 s, resync after the long cut, within 12 x RTT + 3 s | **pass** 32/32 (31 resumes, 1 resynchronization) | resume 1.69-2.67 s at +0 and 1 s, 2.61-3.31 at +100, 4.55-4.80 at +300, 7.36-7.55 at +600, 2.40-3.53 for the fallback at +0, 5.16-6.18 at +300 (limits 3.60-11.23 s); resync after 504 s detached 1.79 s (limit 3.65 s). Every series each panel showed before the cut is current again, phases recorded: SSH and the subsystem up (first server frame) 0.92-6.76 s after the reconnect, then 0.33-0.83 s to ready (handshake and resume), then 0.00-1.22 s to every panel current (the next sample, and a fallback row's second); the view followed the replica within 0.03 s. PX-073-G02's 10.74 s miss (`full-fallback-300-r3`) did not recur (5.16-6.18 s for that condition). **Note:** three resumes pass against the effective RTT (A13) but exceed 12 x the added RTT + 3 s: `full-fallback-0-r2` 3.53 s (3.00), `full-metrics-100-compact` 4.21 s and `-r3` 4.24 s (4.20) |
| E4 | (d) selection, filter and viewport kept after `RESUME_OK` | **pass** 31/31 | |
| E4 | (e) detached samples kept, none invented, host series and history | **pass** 31/31 both halves (`E4e`, `E4e-history`) | 10-11 samples for 10.0-10.5 s detached, bracketed by the samples before the cut and after the reconnect, spacing one interval, fallback row ids rising with no hole; bracketed series and rows recorded per run |
| E4 | (f) new incarnation shown, history restarts, no old intent | **pass** 31/31, old intent exercised 31/31 (`E4f-intent`) | rebuilt 1.39-7.21 s after the reconnect; an intent prepared for a fresh owned worker before the restart, none after, including the long-cut run |

E2(a) rule (verification round 4): for each logged transition at time T, the containing sample is the first whose time t_k is at or after T, so t_k lies within one interval after T. The transition is shown when, within the tolerance, the sample before it shows the old level, the containing sample shows the old level moved by its expected overlap, old + f x (new - old) with f = (t_k - T) / (t_k - t_(k-1)), and the next sample shows the new level; the levels are the medians of the fully-old and fully-new samples, and the change must exceed twice the tolerance. The tolerance is 4 x 1.4826 x the median absolute deviation of the fully-in-phase samples from their phase medians, plus 2 x 100 x 0.01 s / interval percentage points of CPU clock-tick quantization, plus 0.05 for display rounding; a sample time known only to the second widens f by 0.5 s / interval each way, narrowed by consecutive samples being at least 0.75 intervals apart (two rows can share a second), and a gap is a spacing over 1.5 intervals + 1 s. The lag to the first sample that left the old level by more than the tolerance is reported for information only. At least 3 transitions must be shown in the host series and in the process history; no threshold changes.

## Measurements (section 11.4)

Min / median / max over each condition's runs ([summary](../evidence/PX-073-G06/summary.md) has
every run).

| Condition (1 s, wide unless named) | Effective RTT ms | Local feedback max ms | Remote filter result ms (median) | Inspector result ms | Resume s | Replacement s |
| --- | --- | --- | --- | --- | --- | --- |
| +0 ms (9 runs) | 51 / 54 / 212 | 1.98 / 6.15 / 11.88 | 75 / 96 / 172 | 68 / 120 / 250 | 1.69 / 2.49 / 2.67 | 1.45 / 1.55 / 2.24 |
| +100 ms | 150 / 150 / 156 | 2.91 / 5.01 / 10.14 | 198 / 205 / 334 | 200 / 220 / 416 | 2.65 / 2.76 / 3.31 | 2.22 / 2.23 / 2.31 |
| +300 ms | 351 / 369 / 434 | 3.68 / 4.70 / 15.62 | 394 / 408 / 496 | 393 / 423 / 612 | 4.55 / 4.71 / 4.80 | 4.51 / 4.61 / 4.91 |
| +600 ms | 662 / 665 / 686 | 4.76 / 5.33 / 10.49 | 697 / 707 / 744 | 709 / 726 / 741 | 7.36 / 7.36 / 7.55 | 6.88 / 7.05 / 7.21 |
| +100 ms, 128 KiB/s | 152 / 191 / 205 | 3.87 / 3.94 / 7.30 | 188 / 298 / 385 | 194 / 220 / 257 | 2.61 / 3.12 / 3.24 | 2.73 / 2.76 / 2.86 |
| +100 ms, compact window | 151 / 156 / 162 | 4.13 / 7.52 / 9.70 | 184 / 256 / 277 | 170 / 203 / 306 | 4.20 / 4.21 / 4.24 | 2.22 / 2.36 / 2.45 |
| +0 ms, numeric fallback | 55 / 61 / 124 | 5.26 / 7.77 / 7.77 | 110 / 129 / 205 | 81 / 94 / 105 | 2.40 / 2.49 / 3.53 | 1.39 / 2.23 / 2.70 |
| +300 ms, numeric fallback | 353 / 357 / 415 | 6.60 / 11.25 / 12.11 | 404 / 408 / 466 | 382 / 411 / 516 | 5.16 / 5.46 / 6.18 | 4.13 / 4.17 / 4.19 |
| +0 ms, 2 s interval | 50 / 69 / 84 | 9.95 / 35.72 / 42.41 | 106 / 191 / 218 | 81 / 129 / 272 | 1.83 / 2.07 / 2.74 | 1.51 / 2.50 / 2.55 |

- **Payload against transport** (E1's 60 s window: 335 rows, 200 sleepers and a busy worker, default
  layout): SRUI payload down 3,649-4,262 B/s, of which the dashboard's own transactions 647-701 B/s
  (bound 8,192 B/s); encrypted SSH down 3,765-4,376 B/s, up 24-27 B/s. At 2 s: 1,813-2,080 B/s
  payload, 332-345 B/s dashboard, 1,888-2,154 B/s encrypted. During E3's transfers (Disk and Network
  expanded, one device series each): dashboard 1,280-1,329 B/s, the PX-055/PX-056 sections
  2,551-2,887 B/s (reported beside the bound, A12), all transactions 4,850-5,342 B/s.
- **Collection overhead** (60 s, `background` and `busy`, a client attached): srtop 1.14-1.39% of
  one CPU at 1 s (0.63-0.64% at 2 s) and 14.3-20.4 MiB resident; `srui-ssh-bridge` 0.00-0.02% and
  2.9-5.2 MiB.
- **Memory and queue caps.** No series passed 900 samples and no fallback table passed 60 rows per
  series (the fallback cap was reached, as designed). Queue depths were not instrumented: no run saw
  a section 26 limit refusal, a dropped connection outside the planned cuts, or an event sent while
  stale.
- **Not rerun:** PX-027's RTT matrix on the VM and btop's side (`gate.sh rtt`, `gate.sh btop`; the
  ticket reruns `matrix` and `isolation`). PX-073-G02's figures below stand as that run's
  observations ([rtt.md](../evidence/PX-073-G02/rtt/rtt.md): attach 718 / 1,526 / 3,462 / 6,178 ms
  median at 0 / 100 / 300 / 600 ms added).

## btop v1.4.8, observed under the same conditions (PX-073-G02, not rerun)

PX-073-G02's run on its own boxes (on-demand, revision `65a27840`), kept as that run's observation.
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

`twoHostsKeepSelectionHistoryAndIntentApart` ([isolation.json](../evidence/PX-073-G06/isolation.json)),
two windows of two cloudboxes at once, **pass** 5 of 5: a worker started on B (`rdash-iso-1677`) is
listed in B's window and never in A's over 10 s while A was connected and applying commits
(revision 116 to 155); B's selection, its recorded history and its prepared (dry-run) intent
("Prepared #1: terminate PID 9390 · rdash-iso-1677") never appear in A's inspector, history line,
drill-down or action status (`isolation-intent`); the identity lines and tab groups differ
(`srui@<A>:22 · session …`, `srui@<B>:22 · session …`); a cut of A's transport leaves B connected
and advancing (revision 167 to 178).

## Split-pane clipping

Measured in every run (`clippingCheck`, now reach-aware, PX-070-G03): nothing the tasks read is cut
off at a pane's edge, in the wide window (42 measurements, default and expanded layouts) and in the
compact one (6). Long lines wrap at the pane's width and content that cannot narrow scrolls
sideways. Whether that reads well to a sighted person is CHECKLIST.md item 16.

## Optional panels

GPU is out of scope for this gate (CPU-only boxes, no GPU; user decision 2026-12-18): no GPU panel
exists (PX-060, PX-061) and none was tested. Per-CPU, CPU frequency and temperature panels do not
exist yet (PX-052, PX-053); the CPU panel is the aggregate of the box's 4 logical CPUs. Their
absence does not suppress or delay the four core panels, which were all present in every run.

## Default presentation: the user's decision and its evidence

**Decided by the user on 2026-12-21: the dashboard becomes the default presentation once the gate
passes.** PX-073-G06 implements it on its branch; it must not ship (be merged as the default) until
the person's checklist comes back PASS and the user has settled the E3(c) questions above. If the
gate does not close, the change is reverted or held, at the user's choice.

- **What changes.** The R1 package's Linux launch (`apps/srtop/r1/README.md`, "The Linux side")
  is `apps/srtop/rdash/srtop-dashboard-launch.sh SOCKET`, which starts
  `srtop --live-source --dashboard --process-history 900`; `--no-dashboard` starts R1's window
  (`srtop --live-source`, R1's own launch), the way back for very large hosts and for the plainer
  window. srtop's own options are unchanged (the dashboard stays `--dashboard`), so every test and
  fixture that starts srtop keeps the shell it expects, and the devbox still runs R1's launch
  unless `SRTOP_ARGS` names the dashboard.
- **R1's idle wire, re-measured.** With the dashboard an unchanged host is no longer an idle wire:
  every read appends one item to each expanded panel's series. On an unchanged fake source at 1 s
  (`--fake-source --smoke-fixture --dashboard --process-history 900`): 9 app transactions and
  3,368 B in 10.0 s (337 B/s) after the snapshot, against 0 for R1's window
  (`the_dashboard_default_sends_bounded_samples_every_interval_on_an_unchanged_source` and
  `the_idle_check_passes_an_unchanged_source_and_refuses_a_changing_one`,
  `apps/srtop/demo/tests/showcase_test.rs`). On the EC2 host with 335 processes the dashboard's own
  transactions were 647-701 B/s at 1 s (332-345 at 2 s), 8-9% of the 8 KiB/s bound.
- **Row ceiling, re-measured.** 22,659 of the widest rows with the dashboard against about 25,000
  without it (`the_dashboard_reserves_lower_the_ceiling_only_once_installed`,
  `apps/srtop/tests/refresh_test.rs`).
- **Cost on the same box** (PX-073-G02's [default-compare/](../evidence/PX-073-G02/default-compare/),
  not rerun): catch-up snapshot 45,820 B without the dashboard against 66,974 B with it; steady
  payload 4,106 against 4,258 B/s; idle srtop 0.48% against 0.58% of a CPU and 9.8 against
  13.2 MiB.
- **dashboard.md section 1** says the dashboard makes no change to the R1 package; the ticket
  provides for this change once the user decides the default, which is how it is made here, and
  R1's own window stays one option away. Whether section 1 should say so is the user's.

## Open items

- The person's keyboard-only and VoiceOver runs ([CHECKLIST.md](../../../../rdash/CHECKLIST.md),
  `apps/srtop/rdash/checklist-session.sh`; commands in the PX-073-G06 completion note).
- The user's decisions on E3(c): `warming up` on a new baseline as "the first sample", or an
  amendment of section 11.3 E3(c); the fitted-read-time re-judgement of its "no zero" half.
- A13 (the effective RTT) now decides three E4(c) outcomes; its provenance is the orchestrator's
  brief, not a user decision.
- Not measured: btop's task completion and field values (observed only); a 0 ms effective RTT.

## Reproduce

[apps/srtop/rdash/README.md](../../../../rdash/README.md): `gate.sh up`, `deploy`, `build`, `env`,
`matrix`, `isolation`, `audit`, then `gate.sh down`, always; `python3 -I
apps/srtop/rdash/summarize.py DIR/native` for the summary, including the E3(c) re-judgement (it reads
the `LABEL.e3-first.jsonl` files beside the records). `gate.sh matrix --list` prints the 33 runs.
