# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-072-G01 — Refuse extension-profile rule breaks on every session commit path

**Phase:** G · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-072
**Read:** D1 §§4 inv. 13, 12.1, 18, 20.2, 26; `docs/process-explorer/design/metrics-profile.md` sections 10.2–10.3; `docs/process-explorer/completions/PX-072.md`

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

PX-072 enforces the `io.github.aizlabs.srui.metrics/1` rules only for content written through `MetricsProfile::transaction` (`server-rust/sdk/src/metrics/`). Three bypasses remain (PX-072 completion note): B0, a session transaction that writes profile operations and never calls the checked closure; B1, `Session::commit_transaction` with a pre-built transaction; and B4, profile operations applied after the last checked closure returns. Spec section 10.2 (`docs/process-explorer/design/metrics-profile.md`) requires the session itself to refuse such a commit before it is journaled or broadcast. Add a generic, profile-neutral commit-validator hook: `SessionConfig::commit_validators: Vec<Arc<dyn CommitValidator>>`, where `CommitValidator::check(&self, before: &SemanticStore, ops: &[Operation], staged: &SemanticStore) -> Result<(), StoreError>`. It runs after staging and before `journal.prepare` on every commit path: in sessiond, `transaction_with_result` (and so `transaction`), `commit_transaction`, the model-range commit (`model_range.rs`, `commit_ops_locked`) and the text-edit commit (`text_edit.rs`); in the SDK's local `Session`, the equivalent staging step of `transaction` and `transaction_custom`.
Give the metrics profile a validator that replays the operations through `TransactionCheck` on a staging copy of `before`. Its `SessionLedger` advances only after the commit is admitted, so the ledger update moves out of `MetricsProfile::transaction`. Either close the pre-existing SDK behaviour that a swallowed failed operation stays recorded and commits (PX-072 verification round 4, finding V4-F4; every client then refuses the transaction), or scope it out explicitly with a recorded follow-up. A session without validators behaves exactly as before. This is a generic prerequisite approved by the user on 2026-11-29 (their answer: "a"), to be completed before any srtop graph is enabled (PX-073-G01).

### Out of scope

No protocol, registry, proto, generated-file, conformance-vector or wire change, and no new message or operation. No change to the metrics profile's rules or to PX-071's specification. No Swift client change. No srtop change beyond what PX-073-G01 needs in order to register the validator.

### Verification / acceptance criteria

Each new test fails with its behaviour reverted, and the mutants are recorded in the completion note. On every commit path above, a validator refusal leaves the revision, the journal (no replayable entry), the broadcast (no subscriber receives anything) and the store untouched and returns a typed error, and an accepting validator commits exactly as without one. Sessions without validators keep their current behaviour: the existing sessiond, SDK and srtop suites pass unchanged. The metrics validator refuses PX-072's B0, B1 and B4 probes with the rule IDs a capable client reports. It accepts every PX-072 golden-fixture setup and case a capable client accepts, never advances the ledger for a refused or failed commit, and costs at most one staging clone per commit that touches the registered namespace (measured). Conformance suites still pass, with manifest counts unchanged unless a vector is deliberately added.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-072-G01.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
