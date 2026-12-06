---
name: orchestrate
description: Run a checked plan graph: claim ready nodes within limits, start each as a child agent, record outcomes, recover after a crash, re-plan when it slips.
version: 1
---

# Orchestrate: run the plan

Run the plan that `orchestrate-plan` wrote and `orchestrate-helper validate` passed. You are the only coordinator. The helper keeps the state, outside the checkout, and enforces the rules below. You launch children and judge results. The state coordinates; it does not authenticate.

The helper is the program `orchestrate-helper` in the assets directory shown above. Its output is JSON.

## Start, and start again

1. `orchestrate-helper reconcile`. It lists attempts still outstanding and marks any claim with no recorded child as uncertain. Do this first, every time you start or resume, before any new claim.
2. For each outstanding attempt, look for its child: the helper put the attempt id in the child's brief, so search your children and delegated tasks for that id. A child that exists: `launched ID ATTEMPT HANDLE` adopts it. Confirmed absent: `release ID ATTEMPT reason`. An uncertain attempt keeps its capacity and its node cannot start again until you settle it. Never repeat work before that.
3. `orchestrate-helper status`: counts, what is ready, why anything is stuck, and any `replan` reasons.

## Loop

1. `orchestrate-helper claim`. It claims every ready node that fits, critical path first, with all of a node's resource classes taken together or none. `held_back` says what did not fit and why. Light nodes backfill while a build node waits for a slot. `claim ID` claims one node.
2. For each claim: `orchestrate-helper brief ID ATTEMPT` prints the child's instructions, including the skills it must load first. Pass that text as the child's brief unchanged. Start the child, then `launched ID ATTEMPT HANDLE` with its task or thread id. If you cannot tell whether the launch happened, run `uncertain ID ATTEMPT reason` and settle it before anything else.
3. Wait for children. Release your own execution slot while you wait. Do not poll in a tight loop.
4. When a child ends, read its result yourself and run the node's acceptance command or check its recorded evidence. Only then `mark ID ATTEMPT done`, or `failed reason`, or `blocked reason`. A report from an earlier attempt is refused as stale: ignore it.
5. Claim again. Stop when every node is done.

## Children

- Use your harness's own sub-agents only where it advertises them with a working model, effort and continuation. Use a delegated task for work that needs its own branch, an owner that continues, or a life beyond your session.
- A model, effort, reviewer or delegation path that is not available makes the node `blocked` with the reason. Do not substitute silently.
- If the host queues or places a delegated task elsewhere, note it with `launched` and wait. Do not retry in a tight loop. Plan limits never override the host's slots, budgets or disk. Reconcile delegated tasks against the host's own task state, not against a second state machine of yours.
- Reuse a prior child for a follow-up node in the same area when it is idle, authorized and has room in its context: relevance first, how recently it worked second. A review node always starts fresh. Without verified continuation, start fresh with short file pointers.

## While nodes run

- Give each node its budget. Cancel a node that outruns it or makes no progress, telling an active compile from a hang, then `mark failed`. Watch background jobs; a stalled one is cancelled, not waited on.
- On a fatal failure or a user stop, cancel children from the top down, reap their processes, and settle every uncertain attempt before capacity is reused.
- Delete only build output the attempt itself made, and only when its work is merged, abandoned or the disk is low. Keep it through an immediate review and repair when there is room.

## When a node fails

Classify before editing: introduced by the change; already failing on the base; the environment (a missing tool or socket); or load (timeouts, "did not become ready"). Compare with the base revision first. A rerun alone at low load is evidence, not a fix: keep the original failure in the result and never retry silently. A failure that is not environmental counts toward `max_attempts`.

## Merge and review

Land contract nodes before the branches that need them. The integrate node joins the branches, regenerates generated files from merged sources, and runs the full suite once on that exact tree. Run deterministic checks before any review. The review node runs fresh; its findings get one bundled repair batch and a targeted re-check.

## Re-plan

Re-run `orchestrate-plan`, keeping finished nodes, when: a node reaches `max_attempts` for a non-environmental failure; finished nodes took more than twice their estimate or 15 minutes more (illustrative); a node needed a path another concurrent node owns; the host's capacity changes (low disk, repeated load timeouts that force `build` to 1, a model or reviewer that is gone); or review findings pass `max_repair_rounds`. `status` reports the first two.

## Stop

Stop when the integrate and review nodes are done and acceptance and review pass. Report what ran, what failed and was fixed, what was blocked, and what was not verified. No unasked extras.
