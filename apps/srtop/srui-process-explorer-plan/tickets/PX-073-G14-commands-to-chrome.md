# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G14 — Move Process Explorer's commands into menus, the toolbar and a Customize dialog

**Phase:** G · **Scope size:** L · **Status:** planned · **Gate:** none
**Dependencies:** PX-016-G02, PX-016-G03, PX-073-G13, PX-073-G16
**Read:** D1 §§7, 22; dashboard.md; docs/process-explorer/design/window-chrome.md sections 5, 6, 7, 10; PX-016-G02, PX-016-G03 and PX-073-G16 completion notes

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

Move every command of the Process Explorer window to the place docs/process-explorer/design/window-chrome.md gives it: the toolbar of section 5.1, the View and Process menus of 5.2, the process table's context menu of 5.3 and the dialogs of 5.4 (Customize Layout…, Terminate…, Save as New View…, Rename Active View…, Update Interval › Other…, About the figures). Section 6.1 maps each of the 77 content buttons and 6.2 the checkboxes and fields; a control the inventory did not show (it was taken with the default dashboard) follows its kind's rule in section 3. Each new control is bound to the handler today's control uses, not to a copy, keeps its enabled rule, its refusal text and its existing shortcut, which the menu item then shows. The three Graphs controls and the two Inspector controls stay in step. While the session is stale every toolbar item, menu command and field is disabled. Remove the content buttons and the visible layout-control rows. Update `apps/srtop/README.md`, the rdash gate, its client check and CHECKLIST.md to the new controls, and restate dashboard.md section 7's node bound with measured counts.

### Out of scope

No new commands, no change to what a command does, no collection change; visual tuning is PX-073-G15.

### Verification / acceptance criteria

The acceptance checks 1 to 10 of docs/process-explorer/design/window-chrome.md section 10 for PX-073-G14 and PX-073-G16, as tests on the srtop tree and on the native accessibility tree: the content area holds exactly the buttons check 1 lists; a generated test walks sections 6.1 and 6.2 and for every row finds the named item, asserts its enabled state follows today's rule, activates it and observes the same server effect as today's control; every shortcut of section 5 works and is shown on its menu item; each dialog opens, applies and cancels with no effect on cancel; the Graphs and Inspector controls agree after a change from any of them; all are disabled while stale. The rdash selftest and E1 to E4 pass with unchanged thresholds. Screenshots of the toolbar, each menu and each dialog in the completion note.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G14.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
