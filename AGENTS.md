# Working on x100

Guidance for anyone changing this repository, people and coding agents alike. `CONTRIBUTING.md` covers how to
propose a change.

x100 is an agentic management environment: a Rust desktop app and terminal interface that run teams of coding
agents as an organisation. You talk to one lead agent per project, the project lead; it forms a team of team leads, and team leads run
workers. A local daemon owns the projects and runs the agents; the app and the terminal interface are its
clients.

## Read first

1. `docs/PRODUCT.md`: what x100 does, feature by feature, and what is in v1.
2. `docs/ARCHITECTURE.md`: how it is built. Each choice is marked **decided** or **proposed**.
3. `docs/STATUS.md`: what is built, how each part was checked, and what is next.

The other documents in `docs/` go deeper on one area each: the milestone plan, harnesses, decision models and
the Homebox integration. `crates/x100-proto/PROTOCOL.md` is the daemon's protocol, and a test keeps it in step
with the code.

## Layout

| Path | What |
|---|---|
| `crates/` | The Cargo workspace, one crate per area. `README.md` lists them. |
| `mobile/` | The phone app (Expo, TypeScript), with its own `package.json`, tests and checks. |
| `docs/` | The design. It is the source of truth and changes in the same change as the code. |
| `bench/` | The benchmark's tasks, each a brief, a starting state, a hidden suite and an operator script. `docs/BENCHMARK.md` says how they are run. |
| `spikes/` | Experiments that answered one question. Read their reports; do not build on their code. |

## Checks

Run all four before you call a change done. CI runs the same on Linux and macOS.

```sh
cargo build --workspace
scripts/test.sh
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

`scripts/check.sh` runs all four in a sandbox, where `scripts/test.sh nested` leaves out the tests named in
`scripts/host-only.filter`. Those need the machine itself, and `scripts/test.sh host` runs exactly them. An agent
inside x100 runs `scripts/time-stage.sh build cargo build --workspace` and then
`scripts/time-stage.sh nested-test scripts/test.sh nested -p <crate>` for each crate it changed, in the
foreground. When a shorter target path is needed, export the same `CARGO_TARGET_DIR` before both commands.
The agent leaves the whole run to the project's check. x100 runs that check on every merge and lands
nothing that fails it, so neither a worker nor a reviewer runs `scripts/check.sh` or asks for it. Some
tests start the workspace's other programs, which the build makes. In a sandbox with a long folder path the script
builds in `$HOME/target`, where the tests' socket paths fit.

A change under `mobile/` is checked with `npm ci`, `npm run typecheck` and `npm test`, run in `mobile/` with
Node 24. `scripts/check-scope.sh` compares the checkout with `origin/main`, or with `MERGE_BASE`, and
`scripts/check.sh` and CI run what it names: a change only under `mobile/` runs no cargo step. x100's merge
check runs on a copy with no git history, so there `scripts/check.sh` runs the Rust checks and says that it did
not run the mobile ones; CI runs them on the pull request.

The `x100 timing` lines give wall seconds for each invoked stage, including time waiting for Cargo.
The lines are in the command output and the merge check's attached log.

Install the pinned runner with `cargo install cargo-nextest --locked --version 0.9.152`.
`scripts/test.sh` runs `cargo test --workspace --doc` and then
`cargo nextest run --workspace --profile default`.
On Linux the script starts a systemd user scope for snap Chromium and sets `TMPDIR=/tmp`
so test sockets have short paths. Where there is no systemd user instance, as in a sandbox, it runs
without the scope. In a scope already, invoke it with `X100_TEST_IN_SCOPE=1`.

`.config/nextest.toml` runs four tests at a time, with test groups that cap the heavy ones:
installed `claude` and `codex` programs in a terminal (`real-cli`, 2), Chromium (`browser`, 1),
the terminal and desktop clients, each with a daemon and a replayed script (`tui` and `app`,
2 each), bubblewrap and Docker sandboxes, including the daemon tests whose fake connections run in
bubblewrap (`sandbox`, 2), and tests that wait on the wall clock (`real-clock`, 2). A tokio test
runtime has two worker threads, as `#[tokio::test(flavor = "multi_thread", worker_threads = 2)]`.
A test is put in a group because it failed under the full run and passed with fewer beside it, or
because it starts real sandboxes or daemons that load the machine, never to hide a failure:
nothing retries. Tests of the crates that only write to their own temporary folder run it on tmpfs
through `scripts/test-tmpfs.sh` where the host has one. The stores sync every commit, and on WSL2's
disk a sync takes milliseconds, so one property test went from 230 s to 1 s. A test that hands its
folder to a sandbox, a browser or the daemon's disk-space floor (which a small tmpfs would trip)
stays on disk.

Run `scripts/test.sh bench` after the workspace build to play the end-to-end benchmarks.
`scripts/test.sh ci` also runs the Docker half of the sandbox contract and `x100-remote`'s tests
against a real `sshd`. Use
`scripts/test.sh -- -p x100-store --test stored_logs` for a targeted run. To select an
ignored test explicitly, pass `--run-ignored only` and an exact filter after `--`,
with the test's own opt-in. See [the benchmark](docs/BENCHMARK.md) for the profile filters.

Tests run on a scripted fake harness and a fake clock, so they cost nothing and repeat exactly. Tests that call
a real model provider are marked `#[ignore]`: they spend money, so run them only when asked.

A test that needs what the machine lacks (a sandbox, a browser, a session bus, an installed program) fails and
names it. It never passes having done nothing. A run that knows its machine lacks something lists it in
`X100_SKIP`, such as `X100_SKIP=browser,claude`: the tests that need only what the list names then print
`SKIPPED` and return. A test passed over this way has not been checked. Name each one when you report a run, and
never count it as passed. The script reads nextest's JUnit report and prints the checked
pass count and each prerequisite skip. Tests include the rule from
`crates/x100-sandbox/tests/common/available.rs`. A new test that needs something reaches the rule through it: `available::missing`, `installed`,
`skip_without_sandbox` or `opted_in`.

## Rules

- **Decided by the owner, 2026-12-16.** Starting with x100 0.1.0, daemon upgrades must preserve
  existing projects and histories. This supersedes the clean-slate rule of 2026-12-05. Change the
  code and the document together. Keep reading earlier data and preserve its meaning. Use safe
  defaults or an automatic, transactional migration when needed. Never require a reset or log rebuild.
  Keep the 0.1.0 and later stored-log fixtures intact. Add coverage for new stored shapes with
  `scripts/save-stored-log.sh` and run `cargo test -p x100-store --test stored_logs`. See `CONTRIBUTING.md`.
- Report what you observed. If a check was not run, or could not run on your machine, say so.
- Never claim a platform you did not check. Without a Mac, say "not verified on macOS"; hosted CI shows only
  what its jobs run.
- When reviewing a change, read the diff for checks weakened to pass and tests that assert nothing, not only
  for whether the tests pass.
- Prefer an existing open-source crate to writing infrastructure, after confirming it does what the design
  assumes on the target platforms (Linux, including WSL2, and macOS).
- Never read, print or commit credential values: `.env` files, tokens, keys. Agents inside x100 never hold them
  either.
- A choice marked **decided** in the documents changes only with a maintainer's agreement.
- x100 shares no code with any other project. Take ideas, not code.
- Stop only processes you started. Never kill by port number or name pattern.
- Prose in documents is plain and direct, with no em dashes.
- **No comments in code. Decided by the owner, 2026-12-05.** Doc comments are included. A comment stays only
  where a check fails without it, such as the doc comments on `x100-proto/src/methods.rs` that the
  `PROTOCOL.md` test reads. A rule that must hold goes into a type, an assertion or a test, and a name says
  what a comment would. Existing comments are removed in a later sweep; do not add new ones.
- **Rule of three.** When a pattern is about to get a third copy, refactor first so the three share one
  implementation. Two copies are allowed.
- **Flat code.** Early returns and small functions over nesting; no wrapper that only forwards a call, no
  layer between a question and its answer that does not change it.
- **No hand-built commits. Decided by the owner, 2026-12-01.** Agents only commit their own edits and bring main
  in with an ordinary `git merge`. No `git commit-tree`, `git read-tree`, checking out another ref's tree over
  the worktree, choosing a commit's parents by hand, or rebase or reset of shared history. A conflict is
  resolved file by file in a normal merge. Why: f59ea893 ("T-004 checkpoint") was a commit made from an older
  main's tree plus T-004's files, as a plain child of the commit that held T-137's recording change. It deleted
  24,372 lines across 245 files, and two more hand-built commits (da171c65, 0d9bb57b) carried that to main.
- **A reviewer reads a diff's deletions, not only its additions.** It refuses any report whose diff against its
  target deletes work outside the task's scope.
- **Duplicates and tasks closed with no work are discarded, not accepted. Decided by the owner, 2026-12-01.** A
  planned task is discarded with a reason that names the survivor ("duplicate of T-270"). For one already
  delegated, the assignee reports and the delegator reviews with discard, naming the survivor. Accepting with no
  diff is only for work that is genuinely on main already.
