---
name: process-explorer-verify-ticket
description: Independently verify one completed SRUI Process Explorer ticket from a clean context and commit, without changing product code.
---

# Process Explorer Verify Ticket

Use this skill after an implementer reports a completed ticket.

## Scoped verification policy

Follow the orchestrator's [scoped verification policy](../process-explorer-orchestrator/SKILL.md#scoped-verification-policy). Independently compare the proposed check profile with the candidate diff and ticket acceptance criteria; the implementer's passing results are not verification evidence.

Rerun the selected ticket acceptance checks from the clean candidate, including required native/wire/Linux/live evidence. App-only changes do not require all unchanged runtime, SDK, renderer, example or benchmark suites. Documentation-only changes need whitespace, required skill frontmatter and relevant plan/schema consistency checks. Do not add general Markdown link/fence validation unless the ticket explicitly requires it. Reuse recorded baseline evidence only after checking that the relevant source, dependency pins, test configuration and environment remain applicable; cite its revision and results separately from your own runs.

Add checks for an affected shared component, an explicit acceptance/release requirement or a concrete regression, and state the reason. Baseline and setup-reference command examples are not a mandatory full-repository checklist. An unrelated check excluded from the profile is not an acceptance gap. Once review and selected checks finish, return the concise verdict without optional extra audits; only relevant changes or unresolved failures justify reruns. Configured delivery hooks remain the orchestrator's separate responsibility.

## Cloud VM evidence

Run the orchestrator's [Cloud VM evidence](../process-explorer-orchestrator/SKILL.md#cloud-vm-evidence) step in addition to the devbox, on fresh boxes deployed from the candidate commit (`apps/srtop/cloudbox/cloudbox.sh`):

- the ticket's Linux/live acceptance checks on a fresh cloudbox (`SRTOP_BOX=cloudbox` for `r0-scenario.sh` and `live-checks.sh`); for a ticket whose acceptance is fake-source only, a short live smoke of the new behavior on the VM;
- release gates: their measurement protocols on the cloudbox as the named VM, and two named boxes for two-host isolation;
- a spot interruption (`cloudbox.sh status` exits 2) makes that run incomplete: retry on a new box, never count it;
- always `down` every box and `sweep`, even after a failure, and put the environment (`cloudbox.sh info`) and teardown proof (`aws ec2 describe-*` on `tag:Project=srui-cloudbox` empty) in the report;
- an AWS outage or credential failure is `blocked` for the cloud step, recorded separately from the other results with the failed command; never skipped silently.

## Independence

Start from the candidate implementation commit in a fresh worktree or clean checkout. Do not reuse the implementer's conversation, unstaged state, build assumptions, or conclusions. Read only the assigned ticket, scoped verification profile, authoritative SRUI design sections it cites, revision-specific baseline, verified dependency evidence, and candidate diff.

Before any write, confirm the verifier worktree is non-main. Product source, tests, generated code, and plan specifications are read-only for this skill. Write only an external or explicitly designated verification report; never patch failures during verification.

Before testing, use the orchestrator's [worktree setup and recovery](../process-explorer-orchestrator/references/worktree-setup.md) for this fresh checkout. Installing locked development dependencies, producing ignored build/index artifacts, and pinning a child tool session to this workspace are environment preparation; product files remain read-only. If the assigned role mandates graph evidence, confirm a query resolves candidate-local symbols before the main verification run. A missing index or wrong workspace binding needs diagnosis, not an immediate claim that the required tool is unavailable.

## Review procedure

Check, in order:

1. Scope: changed files and behavior stay inside the ticket; no hidden follow-on work or weakened acceptance criteria.
2. Architecture: server authority, semantic transactions, collection identity, range/query generations, limits, reconnect, and client isolation follow the plan.
3. Safety: process targets use instance identity; confirmations bind immutable intent; no shell interpolation, unsafe privilege path, secret persistence, or local-resource escape.
4. Evidence: required deterministic tests, negative tests, wire/native tests, Linux/macOS/hardware/live evidence, completion note, and generated-file checks are present.
5. Reproducibility: run the narrow ticket profile from the clean worktree. Run broader release checks only when required by the ticket or gate.
6. Freshness: touch edited Rust/Swift sources if necessary, then distinguish a real result from stale incremental artifacts.
7. Claims: unavailable, denied, warming-up, stale, and failed states remain distinct; evidence supports every verified claim and release scope.

Classify the result as:

- `pass`: all acceptance criteria and required evidence are satisfied.
- `fail`: the implementation can be corrected within the ticket; list exact findings and commands.
- `blocked`: required OS, device, toolchain, reviewer, or external evidence is unavailable; do not convert absence into success.

Tie every failure to an explicit acceptance criterion or mandatory reviewer requirement. An incomplete optional screenshot is a warning unless it leaves required visual behavior unverified; passing object-identity assertions alone do not prove pixels, and missing pixels in a capture alone do not prove a renderer defect. Report what each source of evidence actually establishes.

## Result format

Write a machine-readable report and a concise human summary:

```json
{
  "ticket": "PX-008",
  "status": "pass|fail|blocked",
  "commit": "<candidate-sha>",
  "commands": [{"command": "...", "status": 0}],
  "evidence": ["docs/process-explorer/completions/PX-008.md"],
  "findings": [],
  "limitations": []
}
```

The report must state the clean worktree/base commit, exact commands, exit statuses, skipped checks with reasons, and whether any acceptance criterion remains unverified. A passing unit test cannot substitute for required native, Linux, hardware, or live-process evidence.

Never commit product changes from the verifier and never merge or push to `main`.
