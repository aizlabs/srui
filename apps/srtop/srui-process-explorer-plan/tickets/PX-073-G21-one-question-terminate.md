# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G21 — Ask one question before terminating, and offer Terminate in the standard start

**Phase:** G · **Scope size:** S · **Status:** planned · **Gate:** none
**Dependencies:** PX-031-G01, PX-073-G18
**Read:** D1 §§6.2, 7.2, 7.5, 7.7, 18.2, 22.8, 27; window-chrome.md section 5; dashboard.md sections 4, 11; PX-028 to PX-031-G01, PX-073-G14 and PX-073-G15 completion notes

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

Two decisions of the owner, 2027-01-01. (A) In the dashboard's window every Terminate… (toolbar, inspector, Process menu, a row's context menu) opens the sheet with its question already there: `Terminate NAME (PID N)?`, one secondary line (the owner; that the process is asked to quit with SIGTERM and may take a moment or refuse), Cancel and Terminate. A dry run is the same sheet with one plain line that it is a test. A process that cannot be terminated: why, in one sentence, and Close. After Terminate the sheet closes or shows a refusal, and the inspector says what was observed. PX-028 to PX-031 stay as they are: the intent is built on the server when the sheet opens, for the process instance under the click, immutable, for 30 s (then the sheet says so and offers to ask again), withdrawn on cancel and when the process changes, is replaced, exits or is no longer selected; one confirmation sends at most one signal; no general confirm; nothing on stale, paused, disconnected or recorded data; the support chain, PID 1, protected PIDs and other owners refused. Cancel answers Escape; Terminate has the destructive role and no key. A disabled Terminate… says why at the pointer and to assistive technology. The shell without `--dashboard` is unchanged. (B) `apps/srtop/rdash/srtop-dashboard-launch.sh` starts srtop with `--actions terminate`; `--read-only` starts it without, `--no-dashboard` starts R1's window; every document that says what srtop can do to a process says it truthfully.

### Out of scope

No protocol or registry change, no new signal, no escalation, no change to the shell without `--dashboard` or to R1's package, no change to the gate's criteria or to its harness on PX-073-G06's branch, and no claim that the gate is closed.

### Verification / acceptance criteria

Deterministic tests over a fake kernel that records every open and signal: two clicks send one SIGTERM to that instance; a double confirm, a redelivered click, an expired question, a selection change, an exit, a reused PID (before and after the last scan), a pause, a second client and a second Terminate… send nothing and leave no dead button; Ask Again asks only for the same process; the right-click's row is the one asked about; a reconnect keeps the question; the refresh loop expires it between scans; every refusal and every disabled Terminate… has its plain reason. Each test fails when its rule is broken. Native: the sheet opens with its question, Return sends nothing, Escape cancels, a disabled titled Button shows its description at the pointer. Images of the sheet in both modes, refused and expired, light and dark, over a small and a large window. The launcher's argument lists are read back by `rdash/selftest.sh`.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G21.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
