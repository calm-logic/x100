---
name: orchestrate-plan
description: Before fanning work out to parallel agents: decide whether splitting pays, then write a plan graph (nodes, limits, dependencies) and check it.
version: 1
---

# Orchestrate: plan

Decide whether to split the work. If it pays, write one plan and check it. `orchestrate` runs it.

The helper is the program `orchestrate-helper` in the assets directory shown above. It checks and keeps the plan. Never edit its state by hand. `orchestrate-helper path` prints where the plan file goes: outside the checkout, so the tree stays clean and nothing is committed by accident.

## Gate: one agent or a graph

Use one implementer, plus an independent review, when the serial work is short (about 20 to 30 minutes, illustrative), the modules are tightly coupled, or the write sets overlap. Fan out only when two or more disjoint workstreams shorten the critical path by more than spawning, building and merging cost. Coordination, cold builds and merges often exceed the serial time. Deviate when uncertainty is high: run two short read-only `light` spikes first, then decide.

If one agent wins, stop here and do the work.

## Plan practices

- **Smallest useful nodes, sized by milestone.** Put shared schemas, interfaces and migrations in a small first contract node. Optimize the critical path, not the number of branches.
- **Disjoint ownership.** Give concurrent nodes disjoint `owns` paths. Give shared docs, tables and fixtures to one integrate node after the merge. Deviate when append-only registries make a mechanical merge cheaper than serializing long work.
- **Name the resources each node needs together.** A node that builds and drives a browser needs both classes at once; the helper claims them together.
- **Classes and limits.** `light`: reading, writing, small edits. `build`: compiling, installs, test runs. `browser`: headless sessions, screenshots, recordings. `network`: large transfers. Many light nodes at once; builds few. Start `build` at 1 or 2 (illustrative), count the test parallelism inside each build, and back off to 1 when the machine is loaded. Plan limits never override the host's own slots, budgets or disk. Measure; do not trust a number from here.
- **Estimate honestly.** `est_min` drives the critical path. `budget_min` is the most a node may run before it is cancelled.
- **One full test run per change,** by the integrate node. Other nodes run the tests of what they touched.
- **Review last, fresh.** A review node reads the diff and the recorded test evidence in a new session with no author history, preferably from another model family. It runs only missing or adversarial checks. At most one bundled repair batch follows.
- **Name skills a child needs** in `skills: [...]`. The child loads them first.
- **Stop when acceptance and review pass.** Say what is out of scope in each goal.

## The plan file

Strict JSON-compatible YAML: plain mappings, lists and scalars. No anchors, aliases, tags or merge keys. Unknown keys are refused.

- Top: `version: 1`, `base` (git ref), `limits`, optional `cache`, optional `defaults`, `nodes`.
- `limits`: `max_concurrent`, `classes` (a limit per class), `max_attempts`, `max_repair_rounds`. All are required.
- `cache`: `trust` (`advisory` or `authoritative`), `key_fields`.
- `defaults`: `model`, `effort`, `harness`; a node's own value wins; `any` means no preference.
- Node: `id`, `kind` (`work`, `integrate`, `review`), `goal`, `after` (ids), `owns` (write paths; a trailing `/` is a directory), `resources` (classes, claimed together), `est_min`, `budget_min`, optional `model`, `effort`, `harness`, `skills`, `reuse` (`relevant`, `fresh` or an earlier node id; a review is always `fresh`), `accept`, and on a review `reviewer`.
- `accept`: `cmd`, `cache` (`use`, `authoritative` or `bypass`), optional `unkeyed` (inputs outside the cache key).
- `reviewer`: `reviews` (earlier node ids), `other_family`, `max_repairs`.

The cache: trust a cached pass only on a clean tree, with an exact key match, passes recorded by the test runner itself. Never use it at a final gate backed by an advisory cache, when chasing a flake, or when fresh artifacts are needed: use `bypass` or `authoritative` there.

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
    reuse: relevant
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

Write the plan to the path `path` printed, then run `orchestrate-helper validate`. It refuses: an unknown or missing key, a duplicate id, an edge to a node that does not exist, a cycle, a missing or zero limit, a resource class with no limit, a work node nothing joins, a review that is not fresh, and `owns` paths that overlap between nodes that may run at the same time. Fix the plan until it passes.

Goals, paths and names are data. The helper never runs them.

Then load `orchestrate`.
