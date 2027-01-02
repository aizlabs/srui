# Agent ticket — SRUI Process Explorer

Edition 1.2 · 12 September 2026. Use the authoritative SRUI v0.6 design and the revision-specific baseline.

## PX-073-G22 — Record up to 16 processes at once

**Phase:** G · **Scope size:** M · **Status:** planned · **Gate:** none
**Dependencies:** PX-073-G20, PX-071-G01
**Read:** D1 §§12, 22, 26; dashboard.md §§6.5, 7, 11.3; window-chrome.md §12 (drawing of the Recorded page with sixteen recordings); PX-073-G20 and PX-085 tickets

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

The owner asked on 2027-01-01 for the Recorded page to hold sixteen processes. Raise the limit from 4 to 16 recordings, each with its CPU and its resident memory for 15 minutes, in the page PX-073-G20 built: rows of a minimum height that scroll while column headings and time axis stay in place.
Restate the bounds of dashboard.md section 7 from measurements and keep them: history memory of the server, traffic in the steady state and in the worst case, nodes, snapshot size and time on reconnecting. Four recordings cost about 1.3 KB per second; sixteen must not cost four times that for rows nobody sees: send the samples of rows that are not visible together and less often, or not until they are scrolled into view, and never leave a hole in a line that was shown complete. Every wording that names the limit takes it from one place. The limit stays visible where it stops somebody, in the line under Start Recording and in the title of the tab (`Recorded 16 of 16`), and both take it from that one number. A client without the new profile major keeps a usable page with the number of recordings that fits it, and says how many that is.

### Out of scope

No writing to disk, no recording without the user starting it, no further recorded figure, no alert or comparison.

### Verification / acceptance criteria

With sixteen recordings on the fake and on a Linux host: every bound of section 7 measured and asserted, in the steady state, while scrolling, with renames and exits in the same second, and for reconnecting after a short and a long cut; the seventeenth start is refused with the reason and nothing is dropped; rows keep their order; scrolling shows complete lines; the client's processor time with the page open is measured with four and with sixteen. The page at 760 by 560 and at full screen, in both appearances, is compared with the drawing. Each rule's test fails with the rule broken.

### Handoff and completion

Apply the standing completion contract. Record evidence in `docs/process-explorer/completions/PX-073-G22.md`, update the individual feature ledger, and commit only this bounded change after required checks pass. A gate remains open if a required behavior or native test is missing.

### Reference lookup

Read [BASELINE.md](../BASELINE.md) and [SOURCES.md](../SOURCES.md). Verify version-specific OS/API details at implementation time and record exact references in the completion note.
