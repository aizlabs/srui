# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-016-G03 — Render the standard Dialog, ChoiceGroup, Select and Tabs node types natively

**Phase:** G · **Scope size:** L · **Status:** planned · **Gate:** none
**Dependencies:** PX-070-G02, PX-073-G13
**Read:** D1 §§4 inv. 13, 7.2, 7.4–7.6, 12, 22.4, 22.5, 23, 26, 32; protocol/registry.yaml (Dialog id 2, Select id 20, ChoiceGroup id 21, Tabs id 24); PX-070-G02 completion note; docs/process-explorer/design/window-chrome.md section 9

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

Generic prerequisite for PX-016-G02, PX-073-G16 and PX-073-G14, found by PX-073-G13 (docs/process-explorer/design/window-chrome.md, section 9, decision D2). `Dialog`, `ChoiceGroup`, `Select` and `Tabs` are in the registry (tiers `standard` and `should`) with their events, and D1 §22.4 names their AppKit mappings, but the SDK has no builder for them and `ControlFactory.makeHandle` refuses them (`unsupportedNodeType`). Add, for each, an SDK builder and the AppKit mapping, as PX-070-G02 did for `Split`. `ChoiceGroup`: mutually exclusive visible choices from the existing `items` and selection properties, reported through the existing `SELECTION_CHANGED` path; rendered as `NSSegmentedControl` for a short list and as radio buttons otherwise (§22.4), the rule stated in the completion note. `Select`: the same semantics as a compact `NSPopUpButton`. `Tabs`: a page container with a native tab strip; each child is one page and its `label` is the tab's title; the selected page is server state, changed locally at native speed and reported once through `SELECTION_CHANGED`; pages keep their own state (scroll position, table selection) while not shown. `Dialog`: a transient surface presented as a sheet on its window while it exists and is visible, with its title from `label`; Escape and Return reach the Buttons that carry the `shortcut` values `escape` and `return`. The PX-016-G01 grammar refuses every key without `primary` except `f1`–`f12`, so extend it narrowly: bare `return` and `escape` are valid only on a `Button` with a `Dialog` ancestor and must be unique within the nearest `Dialog`; anywhere else they fail explicitly at decode and apply in both stores (§4 inv. 13), with grammar cases and conformance coverage for the admitted and the refused forms. Dismissal then needs no new event; keyboard focus enters the dialog and returns to the control that had it when the dialog goes; a second dialog on the same window while one is shown fails explicitly. All four update in place for content and state changes (§23), honour `enabled`, `visibility`, `accessible_description` and the stale-session freeze (PX-022-G02), and expose native accessibility roles, labels and values. Prefer existing properties; if a property or enum value is unavoidable, add the minimum, regenerate (protocol/generate_proto.sh, semantic-tree build.rs counts) and record it in the completion note as a registry change made under the person's delegation of 2026-12-30. Add conformance vectors and manifest counts for whatever suites the four types enter.

### Out of scope

No Menu or Toolbar (PX-016-G02). No Slider or NumberInput. No popover. No srtop change. No custom-drawn control.

### Verification / acceptance criteria

Tests: SDK builders (positive, and explicit refusal of invalid configurations); conformance vectors in Rust and Swift with exact manifest counts; native AppKit tests per type: build, in-place update of items, labels, selection and enabled state without rebuilding siblings; exactly one event per user change and none for a server-set value; disabled and stale controls send nothing; accessibility role, label and value; a hidden page of `Tabs` keeps its table selection and scroll position. `Dialog`: presents as a sheet, Escape activates the `escape` Button, Return the `return` Button, a bare `return` or `escape` outside a `Dialog` or duplicated within one is refused in both stores, focus returns to the previous first responder, and removal while shown closes the sheet. Reverting mutants for each mapping. A fixture or example window showing all four, with a screenshot in the completion note.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-016-G03.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
