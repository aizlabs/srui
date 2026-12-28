# R-Dashboard release gate harness (PX-073-G02, PX-073-G06)

Runs dashboard.md section 11's evaluation protocol
([design](../srui-process-explorer-plan/docs/process-explorer/design/dashboard.md)) for srtop's
native dashboard on two EC2 cloudboxes ([../cloudbox/README.md](../cloudbox/README.md)): box A is
the section 11.1 "named VM" both srtop and the pinned btop run on, box B is the second host for
two-host isolation and the peer the `net` workload comes from. The published results are
[R-Dashboard.md](../srui-process-explorer-plan/docs/process-explorer/releases/R-Dashboard.md);
raw logs stay outside the repository.

| File | What it is |
| --- | --- |
| `gate.sh` | The harness: `up`, `deploy`, `install`, `configure`, `unlock`, `env`, `native`, `matrix`, `btop`, `rtt`, `isolation`, `session`, `audit`, `down` (its header). Every command that changes or uses a box holds that box's lock (`lock.sh`, shared with the checklist session; a lock left by a process that died is never taken over: `gate.sh unlock BOX` removes it once its holder is gone); a box is used only at `SRTOP_RDASH_REV`'s revision with srtop running the gate's arguments |
| `box_helper.py` | The box side, run as `srui`: the section 11.2 workloads (bounded, owned, ended by `stop`), the harness's own `/proc` reads (`sampler`), CPU and memory of named processes (`usage`), the digest-checked btop download (`fetch-btop`), a clock for the offset |
| `../../../client-macos/Tests/SRUITests/ProcessExplorerDashboardGateTests.swift` | E1-E4 through the in-process T35 driver in the unchanged generic client behind the real ConnectionManager, and two-host isolation; one configuration per run, every criterion recorded with its numbers |
| `summarize.py` | The native runs' JSON files as the Markdown tables of the published summary |
| `srtop-dashboard-launch.sh` | The package's Linux launcher: the dashboard (`--live-source --dashboard --process-history 900`), its default presentation since PX-073-G06; `--no-dashboard` starts R1's window |
| `CHECKLIST.md`, `checklist-session.sh` | The person's keyboard-only and VoiceOver runs of E1-E4, and the script that sets the boxes, relay, alias and client up for them and takes everything down afterwards |

## Run it

```sh
aws sts get-caller-identity >/dev/null
export SRTOP_CLOUDBOX_MARKET=on-demand          # a spot interruption voids a long run
apps/srtop/rdash/gate.sh up && apps/srtop/rdash/gate.sh deploy
apps/srtop/rdash/gate.sh build                   # srtop-demo (release) and the Swift tests
SRUI_RDASH_EVIDENCE_DIR=DIR apps/srtop/rdash/gate.sh env
apps/srtop/rdash/gate.sh matrix --list                           # the 33 runs, nothing started
SRUI_RDASH_EVIDENCE_DIR=DIR apps/srtop/rdash/gate.sh matrix      # about 3.5 hours
SRUI_RDASH_EVIDENCE_DIR=DIR apps/srtop/rdash/gate.sh btop        # about 9 minutes
SRUI_RDASH_EVIDENCE_DIR=DIR apps/srtop/rdash/gate.sh rtt
SRUI_RDASH_EVIDENCE_DIR=DIR apps/srtop/rdash/gate.sh isolation
SRUI_RDASH_EVIDENCE_DIR=DIR apps/srtop/rdash/gate.sh audit
python3 -I apps/srtop/rdash/summarize.py DIR/native > DIR/summary.md
apps/srtop/rdash/gate.sh down                    # always, even after a failure
```

`SRTOP_RDASH_A`/`SRTOP_RDASH_B` name the boxes (default `rdash-a`, `rdash-b`),
`SRTOP_CLOUDBOX_REGION` defaults to `eu-central-1` here (see RTT below), `SRTOP_RDASH_REV` is
the revision deployed (default `HEAD`). One native run:
`gate.sh native LABEL RTT_MS=300 PROFILE=fallback INTERVAL_MS=2000 WINDOW=compact TASKS=E1,E4`.

## What the RTT figures mean on a real path

The relay (`srtop-demo tcp-relay`, a counting TCP relay on this Mac in front of box A's port 22)
adds RTT/2 each way, exactly as PX-027's relay does in front of the devbox. Underneath it is a
real internet path whose RTT is not zero, so every RTT in the results is reported twice:

- **added RTT**: 0, 100, 300 or 600 ms, the condition section 11.1 names;
- **effective RTT** = the measured baseline (the median TCP connect time from this Mac to box
  A's port 22, taken at the start of every run) + the added RTT.

Thresholds that scale with RTT (E1(e): RTT + 1 interval + 250 ms; E4(c): 12 x RTT + 3 s) are
evaluated against the effective RTT, the path's actual round trip; the report also says whether
each would pass against the added RTT alone. Thresholds that do not scale (E1(d)'s 50 ms local
budget and its 20 ms drift) are unaffected. The region is chosen for a small baseline: the
published runs measured 30.8 / 38.0 / 100.6 ms (min / median / max) from the test Mac to eu-central-1,
against 139-231 ms to us-east-1. Every RTT-scaled check also passes against the added RTT alone, so
the reading changes no outcome. A 0 ms effective
RTT is not reachable from this Mac; PX-025 and PX-027 cover it on local fixtures.

## Clocks

srtop stamps samples with box A's clock and the helper logs workload transitions with the same
clock, so those are compared directly. Mac-side instants (a cut, a reconnect, a worker's first
row) are put on the box clock by an offset measured over one persistent SSH session; its error is
at most half that session's best round trip (recorded per run, about 15 ms).

## Judgements added by the rerun (PX-073-G06)

- **E3(c)'s `warming up`, live (`E3c-warming`).** srtop's very first read is never in a series
  (every panel is compact at its first scan), so E3 pauses for one interval with the Disk and
  Network panels and one device each shown, resumes, and requires every one of their rate series
  to begin the new baseline with a `warming up` gap.
- **E3(c)'s first zero.** A first 0 B/s item is a false zero only if the harness's reads (on the
  box's tmpfs, kept as `LABEL.e3-first.jsonl`) certainly moved at least 1 KiB/s in its interval,
  allowing for srtop stamping an item after it read its counters (up to 0.25 s) and a fallback
  row's whole second; bytes that only possibly fall in it leave the zero ambiguous, which the
  in-run check records.
  `summarize.py` then fits srtop's read-to-stamp lag to the recorded Disk and Network series and
  re-judges each first zero there; that re-judgement decides E3(c)'s "no zero" (dashboard.md A14,
  the user's decision of 2026-12-21).
- **E4(c)'s currency.** A series whose newest item is a continuing definitive state
  (`unconfigured`, `not provided`: Swap used on a box with no swap) is current once another series
  of its panel has a sample newer than the reconnect; each series' first current time is recorded
  on the view and on the replica (`... series current`).
- **E4(b)'s values** are compared from the moment the stale subtitle appears, after the stale
  input and at the end of the detached time; **E4(f)'s intent** is prepared for a worker selected
  by its item through T35.

## Limits

- btop is observed, never driven: its encrypted bytes, terminal stream and CPU and memory under
  E1's workload at 1 s and 2 s. Its displayed figures are not scraped, so no field of btop is
  compared numerically, and its tasks are not timed.
- The numeric-fallback runs use the shipped client's launch option (PX-073-G05):
  `srui-client --decline-profile io.github.aizlabs.srui.metrics/1` leaves the metrics profile out
  of every CLIENT_HELLO and CLIENT_RESUME, so WELCOME's negotiation leaves the client without it
  and every graph is its fallback table. The gate test builds its `ConnectionManager` from the
  same arguments and checks at the wire that no handshake offered the profile (runs before
  PX-073-G05 removed it from the frames in the test's transport instead). The person's VoiceOver
  run of the fallback is CHECKLIST.md item 17 (`fallback` at the session prompt).
- GPU is out of scope (CPU-only boxes, user decision 2026-12-18); per-CPU, frequency and
  temperature panels are not built (PX-052, PX-053).

## Driving the checklist session from another program (PX-073-G09)

`checklist-session.sh` asks at most three questions, and each answer can be given up front so
nothing waits on a terminal: `--client yes|no` (install or update the client;
`SRUI_RDASH_ANSWER_CLIENT`), `--alias yes|no` (the `srtop-devbox` block;
`SRUI_RDASH_ANSWER_ALIAS`), `--recover yes|no` (what a killed session left;
`SRUI_RDASH_ANSWER_RECOVER`), or `--yes` for all three. Workload commands still come on stdin, one
per line; a runner keeps it open (a FIFO) between commands, since the end of stdin ends the session.
The workloads last long enough for their items: `busy` 120 s, `trend` 180 s (select it, watch a
minute, pause, see it exit), `disk` 48 s, `net` about 60 s, each within `box_helper.py`'s bounds.

If the session is killed where it cannot clean up (SIGKILL, or a runner that ends it without a
signal), its watchdog does: every session records what it set up in
`$SRTOP_CLOUDBOX_STATE/.rdash-sessions/session-PID` and starts a watchdog in its own process
session. Each setup step (`gate.sh up`, `deploy`, `configure`, `build`) runs in its own recorded
process group. When the session is gone with its record still there, the watchdog first ends a
setup step still running and makes sure its group is gone (otherwise it takes nothing down and
keeps the record and locks), so an `up` cannot launch a box after the `down`; then it quits its
client, stops its relay, restores `~/.ssh/config` (only while the `srtop-devbox` block is still the
one that session added), runs `gate.sh down` for the boxes that session launched and still owns
(never a box it found up; a box counts as its own while its lock is still the dead session's, or,
unlocked, while it is still the instance id recorded at launch, and the recovery then holds its lock
for the `down`; a box another run has locked or relaunched since is left alone) and removes that session's box locks (never another holder's), logging to
`session-PID.log`. The next start shows that log once and removes it. If the watchdog was killed
too, or `gate.sh down` failed, the record stays (with the locks, so no other run takes a box that
may still be up) and the next start offers to finish the job; `checklist-session.sh
--recover-only` does only that. A session that ends normally (Enter, `done`, ^C, a closed Terminal)
takes everything down itself and removes its record. Should all of that fail, `gate.sh down` and
`gate.sh unlock BOX` remain the manual way out.
