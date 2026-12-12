# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G03 — Configure the dashboard panels and device series, and save the layout

**Phase:** G · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-073-G01, PX-069
**Read:** D1 §§6–8, 12, 18, 22, 25–26, 31–32; PX-070–PX-073, PX-090; sources BT1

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

Continue PX-073-G01's composition with the user-facing configuration dashboard.md §4 specifies. Add, beside PX-073-G01's Compact/Expanded buttons, each panel's Show/Hide, Move earlier and Move later, and Restore default panels: standard Buttons with ACTIVATE only, a control that would change nothing disabled and refused by event validation (the PX-070 rule), a change one transaction of MOVE_NODEs and visibility/label properties into PX-073-G01's two panel groups and a collapsed container, never a node created or deleted after the shell. Add the per-device control: Show series/Hide series for the device or interface selected in an expanded panel's table, through PX-073-G01's `ProcessView::show_device_series`/`hide_device_series`, refused past `MAX_EXPANDED_DEVICES` with the refusal worded.
Save visibility, order, presentation and device expansion in saved views (PX-069) through a settings format version bump (3 to 4) with migration from version 3: a version-3 file opens as the default layout, a device is saved by its series key and restored only when the same device instance is listed again; window size, divider position, colours and theme are never stored or sent.
Add focus shortcuts for each expanded device table in PX-016-G01's grammar (`primary+` required for printable keys) and assert the key-view order dashboard.md §4 states (filter, search, process table, inspector controls, action controls, then each panel's controls in panel order and each expanded device table); list the keys in the completion note.

### Out of scope

No new panel, collector, graph kind or protocol/registry change; no geometry, divider position, colour or theme stored or sent; no change to PX-073-G01's series, staleness or drill-down rules.

### Verification / acceptance criteria

Fake sources: every control at and past its bound (first, last, hidden, the ninth device), refused forged clicks, one transaction per change with no node created or deleted, selection/filter/viewport and every series kept across every layout change. A version-3 settings file migrates; a version-4 file round-trips; a device that is gone is not restored. Native: the controls, the device series and the shortcuts on a real window, keyboard-only and with VoiceOver's accessibility API, and the steady-state traffic of the fully expanded layout reached through the controls stays within dashboard.md §7.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G03.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). External reference IDs: BT1. Verify version-specific OS/API details at implementation time and record exact references in the completion note.

### Origin

Appended by PX-073-G01 (2026-12-12) as a continuation ticket under the standing contract's rule for a task that exceeds one coherent change; see `docs/process-explorer/completions/PX-073-G01.md`.
