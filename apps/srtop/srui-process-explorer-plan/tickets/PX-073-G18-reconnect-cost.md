# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G18 — Show current figures sooner after a short connection cut

**Phase:** G · **Scope size:** S · **Status:** planned · **Gate:** none
**Dependencies:** PX-073-G17
**Read:** D1 §§12.1, 12.2, 18, 22.5, 23, 26; dashboard.md section 11; PX-022, PX-073-G07, PX-073-G11 and PX-073-G12 completion notes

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

After a 10 s cut the redesigned window needs 1.6 s from ready to current figures in the debug client, and 0.8 s from the first server frame to ready; E4(c) of the R-Dashboard gate fails by 0.3 s. Measure what the time is spent on, by part, in the debug and the release client, and remove the largest causes in the generic client, with no rule for any application. A same-session resume at exactly the state the window shows keeps its native tree when the tree is this session's (D1 §§18, 22.5): the same saved connection, session, negotiation and extension types, and no window of it closed; any other resume mounts it as before. Every commit is still decoded, validated, committed and rendered on its own, in revision order, as a live one is (D1 §§12.1, 12.2, 23): what one commit costs goes down because its work covers what it changed and no more.

### Out of scope

No protocol, registry or design change, no change to any limit, gate criterion or existing test, no srtop change, no change to SSH connection setup, no faster first mount.

### Verification / acceptance criteria

Tests that count work, not time: a resume at the shown state keeps the window and every view, and sixty replayed commits are rendered one by one in order. A tree that shows another state, belongs to another connection, session or negotiation, was drawn with other extension types, was left by a failed render or had a window closed is not kept; a control the user changed while no event could be sent shows what a mount shows, a Terminal reports its size to the new connection, and a page scrolled to meanwhile is requested. A commit reloads the table rows that changed, measures a cell's text once and a row's child once a pass, and scrolls no replayed sample in. Random chains of commits through `TransactionApplier` leave the views, selection, scroll position, pending ranges, focus and accessibility notifications that rebuilding every row and line after each commit leaves. The E4 short cut measured before and after in the same local rehearsal, debug and release, with what is left named: about 0.5 s or less from ready to current in the debug client with the metrics profile at 35 ms.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G18.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
