# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-093-G01 — Add pressure threshold rules once pressure-stall data exists

**Phase:** J · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-093, PX-057
**Read:** D1 §§6–8, 12, 22, 29; D2 T9–T11, T16, T21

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

Continuation of PX-093 (orchestrator decision 2026-12-18). PX-093 refuses `metric=pressure` at start because srtop collects no pressure-stall indicators until PX-057 exists. Once PX-057 publishes pressure readings, add pressure threshold rules to PX-093's `--alert-rule` grammar for exactly the pressure figures PX-057 exposes, named with PX-057's resources, some/full meanings, averaging windows and host or cgroup scope (never a generic utilization percentage), and evaluate them server-side on each scan srtop accepts with PX-093's semantics unchanged: a breach is a read strictly above the threshold, fires once it has lasted `for`, resolves at or below the threshold minus the hysteresis, and cannot start again for the same rule and subject during the cooldown. An unsupported (kernel without pressure accounting), unavailable, denied, failed, paused or unread pressure figure, and a span no scan read, is unknown, never zero, below or above: a pending breach is dropped and an open alert is shown unknown with its reason, so nothing fires or resolves across it. Remove the `metric=pressure` refusal only for the figures PX-057's source actually provides; a rule naming a figure the source does not provide is still refused before a socket exists, with the reason. Keep PX-093's bounds (rule count, tracked subjects, alerts kept, one comparison per rule and reading per scan) and its read-only list; raise `ALERTS_VIEW_RESERVE_BYTES` only if the widest list, measured on the encoder, needs it.

### Out of scope

No pressure collector beyond PX-057's, no host configuration change to enable pressure accounting, no automatic remediation (no process stopped or signalled, nothing launched, sent over a network or notified), no process action, no rule text kept, shown or executed, no change to PX-093's CPU and memory semantics, and no protocol, registry, renderer or SDK change.

### Verification / acceptance criteria

Fake pressure samples prove duration, hysteresis and cooldown semantics and no firing or resolution during unknown gaps (unsupported kernel, unavailable or denied figure, failed scan, pause, stale span); a host without pressure support is shown as unknown, never as zero pressure, and a cgroup-scope figure is never evaluated or shown as host-wide. The grammar still refuses executable text, unknown keys and pressure figures the source does not provide before a socket exists, and no rule can invoke ProcessActions (the alerts modules still name no process action, read as tokens). Alerts stay keyed by the whole subject and an unchanging host stays an idle wire. The widest list fits its reserve. Native evidence over a real localhost SSH subsystem in the unchanged generic client; on Linux, a live run reading the kernel's real pressure files where it provides them.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-093-G01.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.

### Origin

Appended by PX-093 (2026-12-18), per the orchestrator's decision that pressure threshold rules are a follow-up ticket, as a continuation ticket under the standing contract's rule for a task that exceeds one coherent change: PX-093's pressure rules have no data source until PX-057; see `docs/process-explorer/completions/PX-093.md`.
