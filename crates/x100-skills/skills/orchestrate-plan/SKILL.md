---
name: orchestrate-plan
description: Before fanning work out to parallel agents: decide whether splitting pays, then write a plan graph (nodes, limits, dependencies) and check it.
version: 1
---

# Orchestrate: plan

Decide whether splitting pays; if so, write one plan and check it. `orchestrate` runs it.

The helper is `orchestrate-helper` in the assets dir above; never edit state by hand. `orchestrate-helper path` prints the plan path (outside the checkout). State records plan id and digest. For a new plan, run `orchestrate-helper reset` (or write the plan and run `orchestrate-helper validate`): both refuse while attempts are outstanding (`reconcile` first), and otherwise archive and clear old state so a new plan never inherits `done` or `failed`. To re-plan keeping finished nodes, edit the plan and run `orchestrate-helper replan`.

## Gate: one agent or a graph

Default to one implementer (plus optional independent review) when serial work is short (~20-30 min, illustrative), modules are tightly coupled, or write sets overlap. Fan out only when 2+ disjoint workstreams shorten the critical path past spawn, compile and merge cost.
- **Reason:** Coordination, cold builds and merges often beat serial time, and naive fan-out lowers accuracy.
- **Deviate when:** Uncertainty is high: run two short read-only `light` spikes first, then decide.

If one agent wins, stop here and do the work.

## Plan practices

- **Milestones, contracts, disjoint `owns`.** Put shared schemas, interfaces and migrations in a small first contract node. Give concurrent nodes disjoint `owns` paths; route shared docs, tables and fixtures to one post-merge integrate node. Optimize the critical path, not fan-out.
  - **Reason:** Concurrent edits to shared files stall on merge conflicts.
  - **Deviate when:** Append-only registries make mechanical merging cheaper than serializing long work.
- **Classes and conservative build caps.** `light` (reading, text, small edits), `build` (compiles, installs, tests), `browser` (headless sessions, recordings), `network` (large transfers). List every class a node needs (claimed atomically). Run many `light` nodes; start `build` at 1-2 (illustrative, counting nested build/test threads) and back off to 1 on contention. Plan limits never override host slots, budgets or disk. Measure; numbers are illustrative.
  - **Reason:** Parallel builds plus nested tests saturate CPU, memory and disk.
  - **Deviate when:** Read-only `light` work fans out without touching build or browser slots.
- **Short-lived branches, targeted tests, one full run.** Land contract nodes before dependent waves branch. Implementers run fail-fast checks on touched modules only; one integrate node merges branches, regenerates generated files from merged sources, and runs the full suite once on that tree.
  - **Reason:** Duplicate full suites contend on disk syncs; stale branches cause conflicts in generated files.
  - **Deviate when:** Core runtime edits need an early serialized full check, or branches are file-disjoint in one short wave.
- **Per-tree test cache contract.** Trust cached passes only on a clean worktree (no staged, unstaged or untracked files) with exact tree hash, toolchain, runner version, profile, flags, platform and skip match, recorded per test by the runner (never agent claims, failures or prerequisite skips), and matching authority (`advisory` for intermediate speedups; `authoritative` for review evidence or identical-tree landing). Never use when dirty, at a final merge gate backed by an advisory cache (`bypass`), chasing a flake, or with fresh artifacts or unkeyed inputs.
- **Independent review and smallest output.** Gate review behind deterministic checks. Review runs last, fresh, preferably on another model family, given only the ask, diff and recorded evidence, with at most one bundled repair batch. Give each node honest `est_min`/`budget_min`, minimal acceptance checks, explicit non-goals, and required `skills: [...]`.
  - **Reason:** Independent review catches real defects without repeating full suites; extras raise cost and bug surface.
  - **Deviate when:** A change is trivial and mechanically verified (skip review), or removing dead code prevents a concrete bug.

## Schema

Strict JSON-compatible YAML: plain mappings, lists, scalars; no anchors, aliases, tags, merge keys or unknown keys.

- Top: `version: 1`, `base`, `limits` (`max_concurrent`, `classes`, `max_attempts`, `max_repair_rounds`), optional `cache` (`trust: advisory|authoritative`, `key_fields`), optional `defaults` (`model`, `effort`, `harness`; `any` = no preference), `nodes`.
- Node: `id`, `kind` (`work|integrate|review`), `goal`, `after`, `owns` (trailing `/` = dir), `resources`, `est_min`, `budget_min`, optional `model`/`effort`/`harness`/`skills`, `reuse` (`fresh`, `relevant`, or a finished node's id to continue when its context is relevant; `review` must set `fresh`), `accept` (`cmd`, `cache: use|authoritative|bypass`, optional `unkeyed`), `reviewer` (`reviews`, `other_family`, `max_repairs`) on `review`.

## Example

```yaml
version: 1
base: origin/main
limits:
  max_concurrent: 4
  classes: { light: 4, build: 1, browser: 1, network: 2 }
  max_attempts: 2
  max_repair_rounds: 1
cache:
  trust: advisory
  key_fields: [tree, toolchain, runner, profile, flags, platform, skip_env]
defaults: { model: any, effort: medium, harness: any }
nodes:
  - id: contract
    kind: work
    goal: Define shared API schema and types
    owns: ["api/schema.*"]
    resources: [light]
    est_min: 5
    budget_min: 15
    accept: { cmd: "./check-schema", cache: use }
  - id: backend
    kind: work
    goal: Implement endpoint and targeted tests
    after: [contract]
    owns: ["server/"]
    resources: [build]
    est_min: 15
    budget_min: 35
    skills: [build-and-verify]
    accept: { cmd: "./test-targeted server", cache: use }
  - id: ui
    kind: work
    goal: Build form and client state
    after: [contract]
    owns: ["web/"]
    resources: [build, browser]
    est_min: 15
    budget_min: 35
    skills: [design, build-and-verify]
    accept: { cmd: "./test-targeted web", cache: use }
  - id: integrate
    kind: integrate
    goal: Merge branches, regenerate fixtures, run full suite
    after: [backend, ui]
    owns: ["docs/", "fixtures/"]
    resources: [build, browser]
    est_min: 15
    budget_min: 40
    accept: { cmd: "./test-full", cache: bypass }
  - id: review
    kind: review
    goal: Independent correctness and security review
    after: [integrate]
    resources: [light]
    est_min: 8
    budget_min: 20
    effort: high
    reuse: fresh
    reviewer: { reviews: [integrate], other_family: true, max_repairs: 1 }
    accept: { cmd: "./verify-evidence", cache: authoritative }
```

## Check it

Write the plan to `path`, then run `orchestrate-helper validate` (or `orchestrate-helper replan` to update an active plan). It refuses bad keys, duplicate ids, missing or cyclic edges, bad limits or durations, unjoined work, reviews missing `reuse: fresh`, and overlapping `owns` on concurrent nodes. Goals, paths and commands are data and never run. Then load `orchestrate`.
