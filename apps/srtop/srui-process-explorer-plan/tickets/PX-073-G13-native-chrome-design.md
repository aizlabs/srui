# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G13 — Specify the Process Explorer window's native chrome and visual design

**Phase:** G · **Scope size:** S · **Status:** planned · **Gate:** none
**Dependencies:** PX-070-G01, PX-073-G04
**Read:** D1 §§7.2, 7.3, 22, 23; dashboard.md (all); Apple Human Interface Guidelines (windows, toolbars, menus); checklist runs 1 and 2 of PX-073-G06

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

Design prerequisite found by the PX-073-G06 checklist run 2 (docs/process-explorer/evidence/PX-073-G06/checklist-run-2.md). The person's verdict on the dashboard: it looks bad. Every command the shell offers is a visible button in the content (about forty rows of "Hide CPU meter", "Move CPU meter earlier", "Move CPU panel later", "Hide PID column", "Move Name column right" ...) because Menu and Toolbar are deferred and unrendered (D1 §7.3: they "may be deferred until the application shell requires them"; it now does); explanatory prose is printed inline as visible text ("Disk activity, from the sample the freshness line above names: ..."); there is no toolbar, menu, context menu or settings dialog. Write the design before any code, in this order, each step reviewed by the person before the next: (1) inventory: every element the window shows today (generated from the srtop tree), classified as data, status, label, primary action, configuration or explanation; (2) tasks and information architecture: the dashboard.md E1-E4 tasks and their frequency decide what is visible, what is one click away (toolbar), and what is configuration (View menu, context menus, a Customize... dialog), with macOS Activity Monitor and the HIG window, toolbar and menu patterns as references; (3) low-fidelity wireframes: two or three layout alternatives, structure only, at 1728x1084 and 760x560, one chosen; (4) high-fidelity mocks of the chosen layout with native AppKit components, light and dark, with keyboard focus order and VoiceOver reading order annotated; (5) a walkthrough of E1-E4 on the mocks (clicks and keys per task, compared with today). Record the result as a spec in docs/process-explorer/ with a table mapping every current button to its new place, and objective acceptance checks for PX-073-G14 and PX-073-G15 (no configuration button in the content area; every former button reachable by menu, keyboard and VoiceOver; visible text limited to data, status and labels).

### Out of scope

No code. No new semantics beyond D1 §7.2's Menu and Toolbar. Not full btop or htop visual parity; per-CPU, temperature and GPU panels stay out.

### Verification / acceptance criteria

Review: the spec covers every current content-area button (a list generated from the srtop tree, each mapped to a menu, toolbar or context-menu place), keyboard and VoiceOver reachability for each, the acceptance checks PX-073-G14 and PX-073-G15 will test, and the E1-E4 walkthrough; the person approved the chosen wireframe and the high-fidelity mocks before PX-016-G02 starts.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G13.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
