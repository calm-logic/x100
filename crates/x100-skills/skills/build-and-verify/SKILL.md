---
name: build-and-verify
description: Rules for any task that edits code, config or tests: smallest change, no comments, no third copy, flat code, one build at a time, evidence, short report.
version: 1
---

# Build and verify

Do the least that fully satisfies the ask, as fast as possible, and prove it.

## Ask

- Before editing, write the acceptance criteria, the non-goals and the hard inputs: empty, huge, malformed, non-Latin and right-to-left text, emoji, embedded images and tables, concurrency, restarts, permissions.
- Read the area and its tests first.
- A known limit that breaks a stated requirement is unmet, not a footnote.

## Code

- No comments, doc comments included. A required check that fails without one is the only exception. Say it with names, small functions and types. Enforce a rule with a type, an assertion or a test.
- Two instances of a pattern are fine. Never write a third: fold them into one function, type or table first.
- Early returns. At most two levels of nesting.
- No abstraction without two users. No flag, config, shim or indirection nothing needs. Delete dead code.
- Build only what the criteria need: no extras, no unrelated refactors.

## Work

- Edit only the files you own. If the task needs another owner's files or breaks a shared contract, stop and report.
- Batch edits, then build. Edit sources and regenerate generated files once edits settle.
- Keep scratch files outside the checkout.
- One build or test command at a time. Wait for it to finish. Use the repository's build wrapper and never bypass its limits.
- Do not rerun or re-read what no edit has changed.
- Keep your build directory while review or repair may follow. Delete it on merge, abandonment or low disk. Never delete a shared one.

## Check, fastest first

1. Format, lint, types.
2. Tests of the touched modules and their dependents.
3. Focused integration or UI checks of the new behavior and its edges.
4. The one full run, by the integrator, or by you when working alone.

- Bug fix or logic change: first a test that fails without the fix. Exploratory UI: build, then check what rendered.
- One test per behavior, at the lowest layer that proves it.
- Tests isolate temp paths, ports and profiles, and use fake clocks over sleeps. No assertion is weakened for speed.
- A test missing a prerequisite fails unless declared skipped. A skip is never a pass.

## Test cache

A cached pass counts only when all hold:

- The tree is clean before the run and before publishing.
- The key matches exactly: tree hash, toolchain, runner and config, profile and flags, platform, filter, environment and skips.
- The runner recorded each pass from structured output.

Failures and skips are never cached as passes. A local cache is advisory: the final gate needs an authoritative pass from a trusted host. Bypass it when the tree is dirty, at a final gate with only an advisory cache, when chasing flakes, and when fresh artifacts (screenshots, recordings) are needed. Cheap checks, such as doc examples, always run.

## Failures

Classify before editing:

1. Introduced by you: fix it.
2. Pre-existing: it fails on the base revision too. Run it there.
3. Environment: a missing tool, runtime or socket path. Fix the invocation or report it. Never weaken code or tests.
4. Load: a timeout or stall under contention. Rerun alone at low load as diagnosis only, and keep the original failure in the report.

No blanket retries. Fix the race, serialize only tests that share a resource, or report the flake.

## Evidence

Every criterion and named edge has evidence:

- Logic: runner output with commands, counts and skips.
- Command line and services: transcripts of valid and rejected input.
- UI: screenshots or recordings of rendered states, as `design` sets out.
- Never claim an unchecked platform, a skipped check or a missing environment as verified.

## Self-review

Read the whole diff against base, deletions and additions alike. Check for:

- Unrelated files, out-of-scope work deleted, scratch files.
- Weakened checks, tests that assert nothing, rewritten expected values, deleted tests.
- Comments, a third copy of a pattern, nesting past two levels, dead code, unused flags.
- A criterion with no evidence. Secrets in diffs, tests or logs.
- Format and lint failing on the committed state.

## Stop

Stop when the criteria are met, the checks and self-review pass and the evidence is attached. No extra polish or runs.

Escalate when you would cross ownership or a contract, when the same non-environment failure survives two attempts, or when a prerequisite or base failure blocks the gate.

## Report

1. Changed: revision, files, behavior.
2. Verified: commands, targeted or full, cached or fresh, evidence per requirement, diagnostic reruns beside the original failures.
3. Not verified: skipped tests by name and reason, unchecked platforms, untested edges, pre-existing failures.
