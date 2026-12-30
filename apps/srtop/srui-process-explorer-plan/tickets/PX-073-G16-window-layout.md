# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G16 — Rebuild the Process Explorer window in the approved layout

**Phase:** G · **Scope size:** L · **Status:** planned · **Gate:** none
**Dependencies:** PX-073-G13, PX-016-G03, PX-073-G11, PX-070-G02
**Read:** D1 §§7, 12, 22, 23; dashboard.md sections 4–7, 11; docs/process-explorer/design/window-chrome.md sections 4, 6.3, 7, 10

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

Build the window of docs/process-explorer/design/window-chrome.md section 4 (option C), from the top: the meter line (the Graphs disclosure Button, then one compact meter per shown meter); the graph band, one labelled group holding a card per shown panel (name, current figures, the PX-073 graph, the time-axis ends, an info Button), collapsed and shown as one unit by changing one node's `visibility`, with the meter line carrying the disk and network rates while it is collapsed; the `Tabs` strip with the pages Processes (table or tree), Disks (block devices) and Network (interfaces), the Find field with Previous and Next at its right end on Processes and one status line on the other pages; the filter bar (Go to PID with its Go button, User, PIDs, Done), collapsed by default; a `Split` of the page's table and the inspector, which shows the selected process, device or interface (identity, totals, and its series; the process history as two graphs on one time axis); and the status bar. Remove the visible explanation paragraphs of section 6.3: each becomes its group's `accessible_description`. Remove the per-panel Compact/Expand controls and the in-panel device tables (decision D3); `Rate baseline` and `Identity` leave the device and interface tables for the inspector and the status line. Every time shown or put in accessibility text is UTC and says so. Commands other than these stay where they are until PX-073-G14; the Graphs state and the inspector's visibility are part of a saved view. Update the rdash gate (`apps/srtop/rdash/`), its client check and CHECKLIST.md to the new tree, with every threshold unchanged, and restate dashboard.md section 7's node bound with measured counts.

### Out of scope

No Menu or Toolbar and no moving of commands (PX-073-G14). No new collector, metric or command. No header-click sorting (decision D4). No colour, spacing or typography tuning (PX-073-G15).

### Verification / acceptance criteria

Tests (srtop tree): the regions exist in section 4's order with its node types; showing or hiding the graphs is one `visibility` change in one transaction and moves the disk and network rates onto the meter line; each tab page holds its table and keeps its selection and scroll position while another page is shown; selecting a device or interface puts its series in the inspector with exactly one structural change (dashboard.md E3(e)); no visible text is longer than 120 characters and each explanation of section 6.3 is an `accessible_description`; no group has the same label as its only child; every sample time names UTC. Native: the accessibility tree at 1728 by 1084 and at 760 by 560 matches the spec's regions; nothing is clipped horizontally at 760 by 560 and the table shows at least ten rows with the graphs shown. The rdash selftest and E1 to E4 pass with unchanged thresholds. Screenshots of the running window at both sizes, graphs shown and collapsed, in the completion note.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G16.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
