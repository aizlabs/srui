# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-094-G01 — Declare collection column units and sensitivity for local export

**Phase:** J · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-093
**Read:** D1 §§4 inv. 13, 6.3, 8, 26, 32; registry Table (18), Tree (19), columns (29)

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

Generic prerequisite of PX-094, found missing by PX-094 on 2026-12-18. A `Table` or `Tree` publishes `columns` (property 29) as heading strings only, and model item cells are untyped display values (`CollectionCells.cellString`), so the generic client cannot know which column holds sensitive content (process arguments, environment, paths) or what unit a numeric cell is in; PX-094 must not guess either from a heading or from cell text. User decision 2026-12-18: the user approved this standard registry addition and chose option C, two plain lists, over the record encodings A and B, because it is lighter and matches `columns`; it amends the earlier one-record-per-column wording. Add two optional standard properties, admitted on `Table` and `Tree` only, each a list parallel to `columns` and independently optional: `column_units` (property 36), one token per column from a closed set (`none` for text and identifiers, `count`, `bytes`, `bytes_per_second`, `percent`, `seconds`, `milliseconds`, `hertz`, `watts`, `degrees_celsius`; the metrics profile's spellings where they overlap, no free-text unit), and `column_sensitivities` (property 37), one value per column of a new enum `ColumnSensitivity` (enum 14: `public`, `sensitive`). A declared unit describes a cell's typed numeric value; a non-numeric cell in a unit column (an unavailable, denied or stale marker) stays display text with no numeric value and is never read as zero. While `columns` and a list are both present at the end of a commit their lengths are equal; a mismatch, including a commit that changes `columns` alone, is refused at apply and never silently invalidated, following the store-validation precedent (checked once after the commit's last operation, reported at the last operation that touched the node's column lists). A non-list value, a wrong entry type, an unknown unit token, a value outside `ColumnSensitivity`, a length mismatch with `columns`, and either property on any other node type fail explicitly at decode and at apply on every path (node records, `SET_PROPERTY`, `BATCH_PROPERTY_SET`) with named errors (§4 inv. 13), within the §26 bounds `columns` already has. The renderer draws nothing from them (DirtyClassifier treats setting, changing or clearing them as metadata that rebuilds no view and changes no cell, column, selection or scroll position); the Swift replica keeps them so a local client command can read them, and the T35 inspection snapshot shows them. SDK builders, set and clear on `Table` and `Tree`. Registry (properties 35 to 37, enums 13 to 14), `spec/registries.md`, the `build.rs` count asserts and the generated Swift tables are updated through codegen. Fallback: a client without support ignores both and renders unchanged; a client with support reports every column of a collection without `column_units` as unit undeclared and without `column_sensitivities` as sensitivity undeclared, never as public. No application-specific client path; srtop adopts them in PX-094.

### Out of scope

No export command, Save panel, file format or redaction UI (PX-094). No per-row or per-cell sensitivity, no sensitivity for `Text`, `RichText` or other non-collection nodes, no free-text or locale-formatted units, no change to the metrics profile, no srtop change, and no local file, clipboard or remote-file capability.

### Verification / acceptance criteria

Rust and Swift tests plus conformance vectors: suite 2 (accepted on `Table` and `Tree`, refused on every other node type; a length different from `columns` is refused at apply, including a commit that changes `columns` alone), suite 9 (negative malformed vectors for a wrong entry type, a non-list value, an unknown unit token and a value outside `ColumnSensitivity`, refused on both the Rust and the Swift decode paths, and a `columns` change alone refused at apply), suites 10 and 12 (setting, changing and clearing them in a live table rebuilds no view and changes no cell, heading, selection or scroll position), suite 11 (each column's unit and sensitivity appear in the inspection snapshot) and suite 8 (they survive a snapshot rebuild and a journal resume). A round trip SDK to wire to Swift replica preserves every unit and sensitivity exactly. A collection without them reads as undeclared for every column through the client API, never as public; a client without the capability renders the table unchanged.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-094-G01.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
