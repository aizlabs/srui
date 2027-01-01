# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G06 — Close the R-Dashboard gate: the person's keyboard and VoiceOver runs, the rerun, and the default decision

**Phase:** G · **Scope size:** S · **Status:** planned · **Gate:** R-Dashboard
**Dependencies:** PX-073-G02, PX-022-G03, PX-031-G01, PX-073-G05, PX-070-G03, PX-070-G04, PX-073-G07, PX-073-G08, PX-073-G09, PX-073-G13, PX-016-G02, PX-073-G14, PX-073-G15, PX-073-G10, PX-073-G11, PX-073-G12, PX-016-G03, PX-073-G16, PX-073-G17, PX-073-G18, PX-073-G19, PX-073-G20, PX-073-G21
**Read:** dashboard.md §11; PX-073-G02 completion note and apps/srtop/rdash/

### Standing execution contract

```text
You are implementing ONE bounded ticket for SRUI Process Explorer, an application built on the existing SRUI runtime. Read this entire ticket before changing code.

AUTHORITATIVE CONTEXT
- SRUI design v0.6 is authoritative and read-only. Read BASELINE.md and PX-000 evidence for the exact checkout: T0–T35 are audit scope, not a blanket completion claim. Reuse the real T21 example where verified. Check T36–T38 capabilities rather than assuming presence or absence.
- Read the ticket's cited design sections, current app code, prerequisite completion notes, and feature ledger. Reuse T21 where safe. Existing T21 process-changing demo code is not automatically suitable for production.
- Initial stack: Rust server/app, generic Swift/AppKit client, existing Protobuf and non-PTY SSH binding. Suggested module names in the plan are roles, not assertions about files in the repository.

WORKING RULES
- Before changing any repository file, verify the branch and worktree. Never edit, generate, format, stage, or commit files in a checkout on main. Use a dedicated task worktree on a new non-main branch based on origin/main. Main changes only through pull-request merges; preserve other worktrees and unrelated work.
- Follow task-index.json execution_order and depends_on, not numeric ticket order. Read BASELINE.md and EXECUTION_TIMELINE.md for scope; time estimates never waive acceptance gates.
- Implement only this ticket. Preserve user work and unrelated examples; no speculative framework rewrite, global formatting, silent dependency upgrade, or following-ticket implementation.
- Keep collection, filtering policy, process identity, authorization and action execution server-side. Standard UI uses the SDK and generic renderer. Never add a process-name/PID-specific client code path.
- Reuse atomic transactions, event settlement, range models, resource limits, and continuity-aware reconnect. No own frame stream/retry stack. MODEL_UPDATE is not eligible for the scalar SET_PROPERTY coalescing rule.
- A numeric PID, row index, or display name is not process-instance identity. Actions bind to immutable server-validated targets, not mutable selection. No shell interpolation. No root sessiond/bridge, no unreviewed privilege helper, and no remote-triggered local file/clipboard/URL access.
- Local typing/scroll feedback stays local; remote results may arrive later. T35 automation is in-process only unless a separately reviewed IPC ticket is being executed.
- Respect configured memory/time/message bounds. Unavailable, denied, warming-up, stale and failed values must not silently become zero. Use deterministic fake sources for correctness and only bounded disposable owned workers for live tests.
- A missing generic protocol/widget facility is a separate narrowly scoped prerequisite with conformance tests. Do not extend standard semantics ad hoc, weaken tests, modify the read-only design, or claim unsupported infrastructure already exists.
- If the task exceeds one coherent change, write suffixed prerequisite/continuation tickets with exact dependencies and acceptance tests before expanding it. Existing IDs are append-only. Review-gated branches require recorded external approval, not agent self-approval.

COMPLETION CONTRACT
Run the repository commands recorded by PX-000, plus the ticket's verification. Add deterministic positive and negative tests; add wire/UI integration tests where the feature crosses those boundaries. Verify relevant SRUI conformance still passes. Record actual commands, results, native/manual evidence, and any unavailable environment in docs/process-explorer/completions/<ticket-id>.md. Update the feature ledger and README where behavior changes. A skipped test or absent OS/hardware is not a pass. On a real blocker, produce a precise blocker report and preserve completed work; do not silently waive the gate. Commit the bounded change only after required checks pass, using a message beginning with the ticket ID. Report changed files, tests, limitations and remaining blockers; do not proceed to another ticket.
```

### Build

Continuation of PX-073-G02, which built the gate's harness (`apps/srtop/rdash/`), ran the automated T35 evaluation on two EC2 cloudboxes and published the measurements (releases/R-Dashboard.md), and left the gate open on items it cannot close: the person's keyboard-only and VoiceOver runs of E1–E4 (`apps/srtop/rdash/CHECKLIST.md`, set up by `checklist-session.sh`), the failed criteria E2(d) and E4(b) (prerequisites PX-031-G01 and PX-022-G03), the numeric-fallback VoiceOver run (PX-073-G05), the split-pane clipping that hides content E1 and E2(d) read on a real window (PX-070-G03), and the user's decision whether the dashboard becomes srtop's default presentation. After the prerequisites land, rerun `gate.sh matrix` and `gate.sh isolation` on fresh cloudboxes from the candidate, record the person's filled checklist, update R-Dashboard.md, and record the user's default-presentation decision (if the dashboard becomes the default, change srtop's launch and the R1 package in the same commit, with the R1 idle-wire and row-ceiling evidence re-measured). Also owned here, from PX-073-G02's verification round 2: (a) E3(c)'s published `warming up` item was never observable live (srtop's first published rate already spans two reads, and a compact panel keeps no history from srtop's start), so either give the harness a way to observe it (for example expanding the Disk and Network panels within srtop's first interval after a fresh start) or put a proposed amendment of section 11.3 E3(c) to the user for decision, never amending it without one; (b) reproduce and resolve the possible false zero of `full-fallback-0-r2` (a newly shown Disk write series beginning at 0 B/s while the harness's reads counted 4,096 B/s), keeping the box-side `e3-first.jsonl` reads as evidence; (c) the E4(c) miss of `full-fallback-300-r3` (current 10.74 s after the reconnect against 7.00 s, cause not determined), rerun with the resume phases the harness now records (transport made, first server frame, ready, every panel current) so the harness under load and the client's resume can be told apart. (d) rerun E2(a) under the corrected latency rule (measured at the first sample showing the new state, the per-sample series recorded), since the published E2(a) runs cannot be re-checked; (e) exercise E4(f)'s old-intent cleanup in every run, including the long-cut run, where PX-073-G02's could not prepare an intent.

### Out of scope

No new dashboard feature, no btop parity work, no change to thresholds unless dashboard.md §11 is amended first with a reason.

### Verification / acceptance criteria

Every dashboard.md §11.3 criterion passes in the automated rerun at 0/100/300/600 ms added RTT, constrained bandwidth, both profiles, both intervals and a compact window, with at least three runs per condition (dashboard.md §11.1); two-host isolation passes, its listing with A shown live and B's intent exercised; the person's checklist is filled in with PASS for every applicable item; R-Dashboard.md and the completion note state the decision on the default presentation and its evidence; cloudbox teardown is proven. E3(c) is either observed live (a `warming up` item recorded for a newly started series) or settled by a user-approved amendment of section 11.3 recorded before the rerun; the possible false zero is reproduced or ruled out with the box-side reads kept; every E4(c) resume and resynchronization is within its bound, every series each panel showed before the cut current again, with its phases and those panels and series recorded; `gate.sh matrix` (its `--list` printed in the completion note) produces the run set. E2(a) passes, with its series recorded, in every run under this rule. E2(a) rule (verification round 4): for each logged transition at time T, the containing sample is the first whose time t_k is at or after T, so t_k lies within one interval after T. The transition is shown when, within the tolerance, the sample before it shows the old level, the containing sample shows the old level moved by its expected overlap, old + f x (new - old) with f = (t_k - T) / (t_k - t_(k-1)), and the next sample shows the new level; the levels are the medians of the fully-old and fully-new samples, and the change must exceed twice the tolerance. The tolerance is 4 x 1.4826 x the median absolute deviation of the fully-in-phase samples from their phase medians, plus 2 x 100 x 0.01 s / interval percentage points of CPU clock-tick quantization, plus 0.05 for display rounding; a sample time known only to the second widens f by 0.5 s / interval each way, narrowed by consecutive samples being at least 0.75 intervals apart (two rows can share a second), and a gap is a spacing over 1.5 intervals + 1 s. The lag to the first sample that left the old level by more than the tolerance is reported for information only. At least 3 transitions must be shown in the host series and in the process history; no threshold changes. Then: E4(f)'s cleanup (`E4f-intent`) is exercised and passes in every run, and so does E4(e) in both halves (`E4e` and `E4e-history`), each series judged from its last sample at or before the cut to its first at or after the reconnect and by its graph's fallback row ids in either profile, with those samples and rows recorded.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G06.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
