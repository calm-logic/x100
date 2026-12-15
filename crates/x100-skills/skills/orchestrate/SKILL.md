---
name: orchestrate
description: Run a checked plan graph: claim ready nodes within limits, start each as a child agent, record outcomes, recover after a crash, re-plan when it slips.
version: 1
---

# Orchestrate: run the plan

Run the checked plan from `orchestrate-plan`. You are the only coordinator. The helper (`orchestrate-helper` in the assets dir above; JSON output) keeps state outside the checkout and enforces limits and fencing; you launch children and judge results. State coordinates; it does not authenticate.

## Start and recover

1. `orchestrate-helper reconcile`: lists outstanding attempts and marks unlaunched claims uncertain. Run first on every start or resume, before claiming.
2. Search children and delegated tasks for each attempt id (from its brief). Found: `launched ID ATTEMPT HANDLE` adopts it. Absent: `release ID ATTEMPT reason`. Uncertain attempts hold capacity and block retries until settled; never repeat work first.
3. `orchestrate-helper status`: counts, ready nodes, blockers and `replan` reasons.

## Loop

1. `orchestrate-helper claim`: claims ready nodes critical path first, acquiring all classes together or none (`claim ID` claims one). Light nodes backfill when a class is full without starving imminent critical-path fan-out.
2. `orchestrate-helper brief ID ATTEMPT` prints the brief (including required skills). Pass it unchanged. Start the child, then `launched ID ATTEMPT HANDLE`. Unknown launch: `uncertain ID ATTEMPT reason` and settle first.
3. Wait for children. Release your execution slot while waiting; never poll tightly.
4. Read the result and run acceptance or inspect runner-recorded evidence. Only then `mark ID ATTEMPT done`, `failed reason`, `env-failed reason`, or `blocked reason`. Stale reports from earlier attempts are refused: ignore them.
5. Repeat until done. For a new plan after settling all attempts, run `orchestrate-helper reset`.

## Children and editing

- Native sub-agents: use only when the harness advertises working model, effort and continuation. Delegated tasks: use when work needs its own branch or life past your session.
- Unavailable model, effort, reviewer or delegation path: mark `blocked` with reason; never substitute silently. If queued or placed elsewhere, record handle with `launched` and wait. Reconcile delegated tasks against host state, not a local mirror.
- Reuse a finished child (`delegate` `reuse`; `thread` kind subagent lists them) only when its context is relevant, preferring a live or resumable session; else delegate fresh with pointers to its report and diff. Reviews are always fresh; a busy agent is refused.
- **Editing (brief children even without the helper):** Grant standing permission for routine edits and tests inside owned paths; forbid mid-build yielding or asking (wait for builds/tests to finish or time out). Batch coherent edits before compiling; never hand-edit generated files across parallel branches; edit source-of-truth inputs only.
  - **Reason:** Stopping mid-build stalls the critical path and wastes prompt cache; edit-compile thrashing starves build slots.
  - **Deviate when:** An edit crosses `owns` or breaks a contract (escalate at once), or a fast non-linking type check clarifies an API cheaply.

## Builds, tests and budgets

- **Builds:** Isolate mutable build dirs per worktree; share read-only dependency/compiler caches. Strip debug symbols and incremental bloat on throwaway builds, run one build command per node, check disk headroom before starting a `build` node, and delete attempt-owned build output on merge, abandonment or low disk.
  - **Reason:** Parallel builds plus nested tests saturate host load and large build dirs fill disk.
  - **Deviate when:** A branch awaits immediate review and repair with ample disk: keep its warm build dir until landing.
- **Tests:** Order fail-fast (lint, format, type check, unit, targeted integration, then heavy I/O, container or browser suites). Bound workers; isolate ports, temp dirs and browser profiles per test. Trust cached passes only on a clean tree with exact key match and runner-recorded passes (never agent claims, failures or skips); bypass advisory caches at final gates, flake hunts, or with fresh artifacts or unkeyed inputs.
  - **Reason:** Contending heavy suites slow disk-synced tests sharply and hide real defects.
  - **Deviate when:** A repair loop runs one failing test first, or core runtime edits need an early serialized full check.
- **Budgets and cancellation:** Enforce `budget_min` and no-progress timeouts (telling active compiles from hangs); watch background jobs and cancel stalled ones. On fatal failure or user stop, cancel top-down, reap processes, and settle uncertain attempts before reusing capacity.

## Failure triage

Classify before editing: (1) introduced regression, (2) pre-existing on base, (3) environment/prerequisite fault, or (4) load timeout/flake. Compare with base evidence first. Low-load solo reruns are diagnostics only (keep the original failure; no silent retries). Use `mark ID ATTEMPT env-failed reason` for environmental failures (kept in status; excluded from `max_attempts`) and `mark ID ATTEMPT failed reason` for non-environmental failures (counts toward `max_attempts`).
- **Reason:** Load timeouts, missing scopes, socket limits and base failures look like code bugs.
- **Deviate when:** A deterministic assertion fails directly in newly edited lines (fix immediately).

## Merge, review, re-plan and stop

- **Merge:** Keep branches short-lived (land contracts before dependent waves branch, or merge main forward early). Join in one integrate node that regenerates generated files from merged sources and runs the full suite once on that tree.
  - **Reason:** Stale branches cause heavy conflicts in generated files.
  - **Deviate when:** Branches are file-disjoint in one short wave, or a generator overwrites hand-curated sections.
- **Review:** Gate behind deterministic checks. Review runs fresh, inspects diff and recorded evidence, runs only missing or adversarial probes, and gets at most one bundled repair batch plus targeted re-check.
  - **Reason:** Independent review catches defects without repeating full suites.
  - **Deviate when:** A change is trivial and mechanically verified, or repair exposes an architectural defect (re-plan or escalate).
- **Re-plan:** Edit the plan and run `orchestrate-helper replan` (keeping finished nodes and outstanding attempts) when: a node hits `max_attempts` non-environmental failures; critical-path duration exceeds 2x estimate or slips >15 min (illustrative); an edge breaks `owns`; capacity shifts (low disk, load timeouts forcing `build` to 1, lost model/reviewer); or review exceeds `max_repair_rounds`.
- **Stop:** When integrate and review pass, land and stop. Pass compact file pointers downstream, test each behavior once at the lowest layer, and add no unasked refactors, flags or shims. Report what ran, failed and fixed, blocked, and not verified.
  - **Reason:** Extra code and redundant tests add cost and bug surface.
  - **Deviate when:** Removing obsolete dead code or adding a small safeguard prevents a concrete bug.
