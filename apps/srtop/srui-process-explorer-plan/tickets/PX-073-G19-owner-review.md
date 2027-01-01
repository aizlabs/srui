# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G19 — Repair what the owner found in the dashboard window

**Phase:** G · **Scope size:** S · **Status:** planned · **Gate:** none
**Dependencies:** PX-073-G18
**Read:** D1 §4 invariant 3, §§7.1, 10, 12.2, 22.4, 22.5, 22.8, 23; metrics-profile.md §§5.2, 5.4, 8.3, 9; dashboard.md §5; window-chrome.md §4; PX-073-G15, PX-073-G16 and PX-073-G18 completion notes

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

### The owner's review, 2027-01-01

| Fault | As reported | State |
| --- | --- | --- |
| A | "With the mouse over the graphs I don't always see a popup with time and statistics; it seems to appear and disappear randomly." | repaired |
| B | The small graphs' headline figures in the process details lose their unit: `96.6`, `3.1` | repaired |
| C | The Memory card's line is cut to `of 7.4 GiB · swap` | repaired |
| D | The CPU card's line is cut to `of 4 logical` | repaired with C: one cause |
| E | The process's CPU graph is scaled to its own largest value and hides its scale, so a process at 0.4% looks busy | repaired |
| F | The cards' widths follow their figures and shift by a few points from sample to sample (found while repairing A) | repaired |

Further faults of the same review are added here.

### Build

The owner examined the redesigned window on 2027-01-01 and reported faults; this ticket repairs them, one commit per fault, and takes further ones from the same review. (A) A graph's time was only in the system tooltip, which every new sample took away: as soon as the pointer is over a graph, and for as long as it stays, a readout beside it says the samples' time and each series' swatch, name and value with its unit, cut by nothing, never taking a click or the focus; the arrow keys show the same readout at the sample. (B) The small graphs' figures lost their unit (`96.6`, `3.1`). (C) and (D) The cards' captions were cut so that they read as something else (`swap`, `of 4 logical`). (E) The process's CPU graph was scaled to its own largest value and no graph said its scale: a nearly idle process is drawn nearly idle, and every plain graph states the value of its top line. The client stays generic.

### Out of scope

No protocol, registry or metrics-profile schema change, no node added or removed, no new window region. The History switch and tab stay as they are until the owner decides. No change to what is sampled or recorded.

### Verification / acceptance criteria

In native AppKit tests from the metrics fixtures: the first pointer event shows the readout, it follows the pointer and stays through new samples and the axis's motion with the line under the pointer, at every height a plain graph has; it ends with the pointer, the graph, its window, a sheet and the active application; it is no key window, no accessibility element and lets clicks through; it is whole at every place of a window and a screen. No Text of a card or a figure line needs more height than its frame has at any window width from 760 to 2560 points, and every Text is placed at whole points. Every plain graph states its top value with its unit before it gives room to its time axis. In srtop's tests: the process CPU axis is a share of one CPU, doubles before a larger sample, and comes down for another process and once those samples left. Over srtop in the unchanged client: each of the window's graphs reads under the pointer with units while samples arrive, and images of the window in both appearances were looked at. Each repair's test fails with the defect put back.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G19.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
