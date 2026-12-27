# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-070-G04 — Fit the dashboard window's panes and text to the window

**Phase:** G · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-070-G03
**Read:** D1 §§12.2, 23; dashboard.md §§4, 11.3 (E1, E2(d)); PX-070-G03 completion note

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

Generic renderer prerequisite found by the person's checklist run 1 of PX-073-G06 (docs/process-explorer/evidence/PX-073-G06/checklist-run-1.md, item 16 FAIL). On a real window the Process Explorer dashboard still does not fit its window: (a) the process-list pane draws over the panels pane (the Disk and Network 'Select a disk/interface …' buttons and the device tables sit under the list's rows and controls); (b) status lines, meter text and control rows are cut at the pane's right edge instead of wrapping at the pane's width ('…showing all 133 pro', '…(5.7% of tot', 'Move Network p', 'Hide Resident'); (c) the list pane's width follows its longest status text, so it jumps (1280 px to 840 px) as the text changes; (d) at full width (1665 px) the four panels use about 360 px each and leave the rest empty; (e) the default divider hides the Disk and Network panels and, after a window zoom, the inspector can only be reached by dragging the divider. Fix these in the generic AppKit renderer (Split, Stack/Grid layout, text wrapping), not with a srtop-specific client path: each Split pane clips to its own bounds and scrolls its overflow; wrapping text and control rows take the pane's width; a pane's width never depends on its text's intrinsic width; the dashboard grid widens its columns with the window; the initial divider gives each pane a usable share.

### Out of scope

No protocol, registry or srtop collection change; no per-application client path; no new widget unless a missing generic facility is split into its own suffixed ticket.

### Verification / acceptance criteria

Tests (RendererAppKit, deterministic trees): at 760x560 and at 1728x1084 no two panes' visible frames overlap and no descendant draws outside its pane; a long status line wraps within the pane (its frame width <= the pane's, height grows); a control row wraps instead of clipping; the list pane's width is unchanged when its status text shortens; a four-panel grid widens with the window; the inspector is reachable by scrolling at the default divider. Reverting mutants for each. Native: screenshots of the srtop dashboard at 760x560 and full width with nothing cut off, recorded in the completion note; PX-073-G06 checklist item 16 passes in its next run.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-070-G04.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
