# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-022-G03 — Show no event-sending control enabled in a stale session window

**Phase:** C · **Scope size:** S · **Status:** planned · **Gate:** none
**Dependencies:** PX-022-G02
**Read:** D1 §§17–18.3, 22.5, 22.8; PX-022-G01, PX-022-G02; dashboard.md §11.3 E4(b)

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

Generic client prerequisite found by PX-073-G02 (dashboard.md §11.3 E4(b): "while stale ... no action is enabled"). In a window whose session is stale (PX-022-G01's `setSessionWindowStatus`, disconnected or resynchronizing), the AppKit renderer presents every action control that would send an event (buttons, toggles, collection activation; not text inputs' commit, see the amendment below) as not enabled, natively and to the accessibility API, without changing the semantic replica; when the window is live again each control shows the enabled state the server last published. PX-073-G02 measured on a live srtop that the Prepare button stays shown enabled while the window is stale, although a click sends nothing (D1 §18 holds new events). Keep `SemanticModel` free of AppKit; no protocol, registry or server change. Amendment (user decision 2026-12-19): TextInput and TextArea stay editable while the window is stale, because D1 §18.3 keeps text editing locally responsive and replays pending edits when the same session resumes, which PX-022's native resume test relies on (an edit typed while detached is applied after `RESUME_OK`); only Buttons and Toggles are shown not enabled while stale, and each is restored to its own published state when the window is live.

### Out of scope

No change to selection (PX-022-G02 already freezes it), to continuity, resume or the outbox, to the server, protocol or registry, and no process-specific client path.

### Verification / acceptance criteria

RendererAppKit tests: in a stale window every action control of the standard widget set (Button, Toggle) reports not enabled (`isEnabled` and the accessibility API), and reports the server's enabled state again when the window is live, including a control the server enabled or disabled while it was stale; a click while stale sends nothing. Amendment (user decision 2026-12-19; D1 §18.3): a text input being edited when the window goes stale stays enabled and keeps editing, and a test guards it. Native: PX-073-G02's `ProcessExplorerDashboardGateTests` E4(b) passes on the cloudbox (srtop's Prepare shown not enabled while stale). Existing PX-022-G01/G02 tests still pass.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-022-G03.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
