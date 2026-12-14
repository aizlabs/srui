# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-092-G01 — Record process run state in the history and compare it

**Phase:** J · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-092
**Read:** D1 §§6–8, 12, 20.4, 22, 26; D2 T9–T11, T16, T21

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

Continuation of PX-092 (user decision 2026-12-13). PX-092's comparison can say only whether a figure was read (`coverage changed`), because PX-090's history keeps CPU share and resident memory per process instance, not its run state (R, S, D, T, Z and the rest that srtop already reads as `Observed<ProcessState>`). Extend PX-090's history store with a bounded per-instance run-state record: a change log of (offset, state) items appended only when a scan reads a state different from the last one kept, or an equivalent series. It lives within `MAX_HISTORY_BYTES`, the per-series item bound and the window, follows the store's eviction order (oldest first; a state or gap that lasts into the window kept at its edge, marked as begun before it), and is counted in `History::bytes` from real allocations. A state the scan could not read (unavailable, denied), a failed or incomplete scan and a pause are gaps with their reason, never a state value; an established exit still ends the history. Show the recorded state at the chosen time in PX-091's History table, with the time it was read, and compare it in PX-092's table as a real `run state changed` category that names both states and when each was read (for example `sleeping at 08:00:02.000 UTC, then stopped at 08:00:04.000 UTC`), distinct from `changed`, `coverage changed` and `removed`. Raise `HISTORY_VIEW_RESERVE_BYTES` if the widest view needs it, measured on the encoder.

### Out of scope

No new collector, no protocol, registry, renderer, SDK or CLI flag change, no persistence across restarts, no claim that a process held a state for the whole interval between two scans, no process action, and no change to PX-092's formula, coverage or absence rules.

### Verification / acceptance criteria

Unit tests at and past every bound: the run-state record stays within `MAX_HISTORY_BYTES`, the per-series bound and the window, is evicted oldest first, keeps a state lasting into the window at its edge, and an unchanging state appends nothing; a full store refuses admission exactly as PX-090 does. An unread, denied or unavailable state, a failed or incomplete scan and a pause are gaps with their reason, never shown or compared as a state value, and a zombie or exited process is never reported running. PID reuse: two instances under one PID keep separate state records and compare as `removed` and `added`, never as a state change. Fixtures with gaps, pauses, unequal intervals and repeated names. History shows the state at the chosen time; `run state changed` names both states and when each was read, and `coverage changed` keeps its meaning. One commit per change, an idle wire for an unchanging host, every process action still refused in History. Native evidence over a real localhost SSH subsystem in the unchanged generic client, with and without the metrics profile; on Linux, a live owned worker stopped (SIGSTOP) and continued (SIGCONT) by the test compares as `run state changed`. The widest view fits its reserve.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-092-G01.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.

### Origin

Appended by PX-092 (2026-12-13), per the user's decision that run state is a follow-up ticket, as a continuation ticket under the standing contract's rule for a task that exceeds one coherent change; see `docs/process-explorer/completions/PX-092.md`.
