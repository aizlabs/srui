# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-016-G02 — Render the standard Menu and Toolbar node types natively

**Phase:** G · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-016-G01, PX-073-G13, PX-016-G03
**Read:** D1 §§7.2, 7.3, 12, 22.5, 23, 26, 32; protocol/registry.yaml (Menu id 26, Toolbar id 27); PX-016-G01 and PX-016-G03 completion notes; docs/process-explorer/design/window-chrome.md sections 5, 9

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

Generic prerequisite for PX-073-G14. Menu and Toolbar are registry node types 26 and 27 at tier `deferred`, with no properties and no renderer mapping. Promote them to the tier the shell needs and define the minimum docs/process-explorer/design/window-chrome.md section 5 uses. Menu: a title (`label`) and items that are `Button` (command), `Toggle` (an item with a check mark), `Separator` and nested `Menu` (submenu), each with the existing `shortcut`, `enabled` and `accessible_description`; two placements: a window's menu-bar menus, merged after the client's own Edit menu while that window is key, and a context menu attached to a node (the process table). Toolbar: one per window, its items `Button`, `Toggle`, `ChoiceGroup`, `Select`, `TextInput` (search role) and flexible space, rendered as `NSToolbar` with AppKit's own overflow. An item's icon: add the smallest registry change that lets a `Button` or `Toggle` name a semantic icon from a closed enum (initially exactly the icons section 5.1 and the content controls need), mapped by the client to system symbols, usable in content as well; an unknown value fails explicitly (§4 inv. 13). The item's `label` is its tooltip, accessibility label and overflow title. Items emit through the existing ACTIVATE, VALUE_CHANGED, SELECTION_CHANGED and TEXT_EDIT paths, update in place when a title, check mark, enabled state or shortcut changes, and are all disabled while the session is stale. Regenerate Rust and Swift bindings (protocol/generate_proto.sh; semantic-tree build.rs counts), add conformance vectors and manifest counts. Unknown or unsupported placements fail explicitly. The registry change is made under the person's delegation of 2026-12-30 and is recorded as such in the completion note.

### Out of scope

No srtop change (PX-073-G14). No customizable toolbar, no overflow policy beyond AppKit's default, no menu-bar extras, no global shortcuts.

### Verification / acceptance criteria

Tests: registry validation, codegen freshness and conformance vectors with exact manifest counts in Rust and Swift; SDK builders; native AppKit tests: a window's menus appear in the menu bar only while it is key and are removed when it closes; a check mark, title, enabled state and shortcut change in place without rebuilding the menu; a menu item's activation and its shortcut send exactly one event through the same path as the equivalent content control; the context menu opens on its node with the same commands; toolbar items of every admitted kind render, update in place, send exactly one event per user change, and are disabled while stale; every icon value maps to a system symbol and an unknown one is refused; accessibility: every item has a label, a role and its state. Reverting mutants for the placement, stale and in-place rules. A fixture window with both, screenshot in the completion note.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-016-G02.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
