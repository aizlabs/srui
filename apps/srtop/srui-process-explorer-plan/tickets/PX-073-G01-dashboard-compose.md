# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G01 — Compose the native host dashboard and process-history drill-down

**Phase:** G · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-070-G01, PX-070-G02, PX-073, PX-072-G01, PX-054, PX-055, PX-056, PX-090, PX-095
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

Compose CPU, memory/swap, disk, and network panels with the existing table/inspector through SDK semantics and the generic metrics renderer. Reuse collectors, PX-072 bounded host series, and PX-090 selected-process history; do not create a second sampling/history subsystem.
Show units, sample intervals, independent timestamps, gaps, and current values. Use a modest default layout with configurable panel visibility/order and bounded device expansion. Preserve table selection/filter/viewport while panels update. Process drill-down shows only samples actually collected for that ProcessKey, with a clear recording start; exited tasks stay non-actionable.
Keep data and intent scoped to host/source/incarnation. Paused, historical, disconnected, or invalid-intent contexts cannot authorize process changes. Keep numeric/Standard Widget fallbacks usable without graphs. Host disk/network activity does not identify the responsible process.
GPU, temperature, and detailed per-CPU panels are optional later integrations through PX-052/PX-053/PX-060/PX-061 with their own live evidence.

### Out of scope

No inferred per-process network attribution, always-on audit history, mandatory GPU support, or duplicate transport/sampling stack.

### Verification / acceptance criteria

Fake clocks/counters verify gaps, resets, PID/device reuse, freshness, selection continuity, and finite retention. Demonstrate all four panels and sampled process-history drill-down on Linux with the native Mac client. Resizing/render cadence must not change sample traffic. Missing optional hardware cannot suppress the core dashboard.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G01.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). External reference IDs: BT1. Verify version-specific OS/API details at implementation time and record exact references in the completion note.

### Recorded follow-ups

- **PX071-F1 — steady-state traffic bound ([aizlabs/srui#128](https://github.com/aizlabs/srui/issues/128)).** PX-071 measured that, with every panel expanded and 8 devices and 8 interfaces showing series, the series appends and evictions plus the mandatory fallback rows alone come to about 4,446 B/s. That is above the 4 KiB/s steady-state bound in `docs/process-explorer/design/dashboard.md` section 7, which PX-073-G02 uses as a pass/fail threshold. The arithmetic is in `docs/process-explorer/design/metrics-profile.md` section 7.3.
- Under the user's decision of 2026-11-28 (option (a): a recorded follow-up), this ticket owns the fix. Recompute the figure from the real encoding and amend dashboard.md section 7's bound (likely to 8 KiB/s), with the reason, before PX-073-G02 measures.

### Scope split (2026-12-12)

With the user's approval, the panel show/hide/move/restore controls, the per-device series control, saved-view persistence (the settings format bump) and the focus shortcuts moved to PX-073-G03, and accessibility grouping of labelled containers to PX-073-G04; PX-073-G02 depends on both. The dashboard is installed with srtop's opt-in `--dashboard` (accepted by the user). See `docs/process-explorer/completions/PX-073-G01.md`.
