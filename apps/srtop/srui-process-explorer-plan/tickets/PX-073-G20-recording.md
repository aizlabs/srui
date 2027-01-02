# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G20 — Record the processes the user chooses, on a Recorded page

**Phase:** G · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-073-G19
**Read:** D1 §4 invariants 3 and 13, §§7.2, 10, 11.1, 12.2, 18, 22.4, 22.5, 23; metrics-profile.md §§5.2, 6, 8.3, 9; dashboard.md §§6.5, 7, 8, 11.3; window-chrome.md §§4, 5, 7, 12; PX-017, PX-090, PX-091, PX-092, PX-073-G14, PX-073-G16 and PX-073-G19 completion notes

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

The owner examined the redesigned window on 2027-01-01, found History and Follow confusing and approved the design in window-chrome.md section 12 (drawing `wireframe-recording`). In the dashboard's window a process is recorded only if the user started it. Selecting a process shows its CPU and memory graphs live from the selection on; **Start Recording** / **Stop Recording** above them, in the row's context menu (list and tree) and in the Process menu records it, beginning with what the graphs already show, and the caption says plainly which it is. A recorded process has a red dot before its name in the list and the tree, in a column headed Rec. Recording goes on whatever is selected, sorted or filtered and while no client is attached. The page **Recorded**, always beside Network and numbered with the recordings held, replaces History: one row per recording with its state, its figures, Stop or Remove and two graphs of its own, CPU and resident memory, all rows on one time axis (drawing `wireframe-recorded-page`, approved 2027-01-01 after the first form of the page was tried). At most four recordings are held, stopped and ended ones included; at four, Start is disabled and says why and what to do, and nothing is ever dropped to make room. Identity is the process instance. The Live | History switch, the History menu items, the stepping buttons, the recorded-sample and comparison tables and Follow Selected Process leave this window; no mode switches the process actions off any more. srtop without `--dashboard` keeps its History and Follow. Standard widgets and generic client means only.

### Out of scope

No protocol, registry or metrics-profile change, no writing to disk, no recording of more than CPU and resident memory shown, no comparison table. R1's window (without `--dashboard`) is not changed. The gate's harness and checklist follow in PX-073-G06. Graph readout and scales are PX-073-G19's.

### Verification / acceptance criteria

In deterministic tests through a client's events: a selected process is live and not recorded; starting keeps the live samples, marks the row in list and tree and fills the page; recording goes on through selection, sort, filter, pause, a failed scan and without a client; stop adds no value, removes the mark and keeps the recording, and starting again continues it after a gap; an ended process stays with the time it ended, and a new process under its PID is not recorded; a fifth start is refused with the reason and nothing is dropped; a stopped or ended recording leaves once its end is older than the window; a second click where Stop became Remove, and an activation from before the control offered something else, change nothing; a second client and a fresh one see the same; a restarted srtop has none; nothing in the window turns follow on, and the History view is refused; no page and no recording changes what actions are offered. The traffic, snapshot, memory and node bounds of dashboard.md section 7 hold with four recordings and a fifth process selected. Over srtop in the unchanged client, with and without the metrics profile, the commands are used natively, the texts fit from 760 to 2560 points, the readout names every process, and images of the page (empty, one, four with one ended) and of the details pane in both states were compared with the drawing in both appearances. Each rule's test fails with the rule broken.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G20.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
