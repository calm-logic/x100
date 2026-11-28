# x100 builds x100: the first real run

How the owner starts x100 on its own repository, for the second part of roadmap milestone R12 in
`docs/V1_PLAN.md`: one small milestone built, verified and reviewed inside x100 from brief to merge, on real
providers. Nothing here has been run on a real provider. The first part of R12 showed the same steps on the fake
harness (`crates/x100d/tests/dogfood.rs`); what it found is in `docs/STATUS.md`, R12.

The owner's goal, 2026-11-17: "to transition into x100 itself for work instead of this session".

## Before you start

1. **Work on a clone of its own, not your checkout.** Your checkout at `/home/ant/code/x100` holds the
   coordinator's worktrees under `.claude/worktrees/`, their 60 GB build directories and work in progress. x100
   would leave all of that alone, but a clone keeps the two apart and makes stopping trivial:

   ```sh
   git clone /home/ant/code/x100 /home/ant/x100-in
   ```

   Keep its path at 22 characters or fewer. A worktree is at `<repository>/.x100/worktrees/<agent id>/`, 47
   characters deeper than the repository, and the daemon tests put a Unix socket under
   `target/tmp/.tmpXXXXXX/data/x100d.sock`, whose path has at most 107 bytes. At `/home/ant/x100-in` it is 102;
   at a path of 27 characters it is 112, and those tests fail with "path must be shorter than SUN_LEN" (seen in
   R12 on a clone at a longer path). Moving the build out of the worktree would avoid it but would keep x100 from
   removing the build once the work has merged.

   Its `origin` is then your checkout, a local path. x100 never pushes. When you want the work, pull it into
   your checkout from the clone (`git pull /home/ant/x100-in main`) and push as you do today.
2. **Have room.** The daemon refuses a new driver under 50 GB free (`disk_floor`). Each agent that builds this
   workspace and runs its tests takes up to 70 GB in its worktree (measured: see
   STATUS, R12). Set the project's build room below to 70 GB so that four agents need 330 GB free to all run.
3. **Raise the stall timeout.** A driver silent for the stall timeout is taken over, and one that waits on a
   command it started gets six times that. The whole test suite of this workspace is one command of 15 to 40
   minutes in a sandbox, past the default of 30. In the app, open "Settings for every project" at the foot of the
   sidebar (Ctrl-G in the terminal interface) and set Stall timeout to `10m`, which gives a running command an
   hour.
4. **Know what x100 adds to the repository.** One line, `.x100/`, in `.git/info/exclude`; a worktree per agent
   under `.x100/worktrees/`; a branch `x100/<agent id>` per agent; refs under `refs/x100/`. Nothing else, and the
   Log says so when the project opens. Your tasks merge into the branch the clone has checked out, `main`.

## Starting it

```sh
x100 new --dir /home/ant/x100-in
```

Then, in the project's Settings, before the first message:

| Setting | Value | Why |
|---|---|---|
| The project's sandboxes, shown read-only | `~/.cargo/bin:~/.cargo/registry:~/.cargo/git:~/.rustup`, written out in full | The toolchain pinned by `rust-toolchain.toml` and the crates already fetched. Never `~/.cargo` whole, which x100 refuses: it would show a registry token. |
| Variables | `CARGO_HOME=/home/ant/.cargo RUSTUP_HOME=/home/ant/.rustup CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=8` | Without the first two, `cargo` in a sandbox finds no toolchain, and rustup downloads 1.5 GB of one into each driver's home through x100's proxy (seen in R12). The jobs keep four builds from taking the machine down, as on 2026-11-17.  |
| Disk for each build | 70G | See above. |
| Review before merge, merges that wait | Into main | The chief's report into main waits for you; merges between agents go through. |
| Check command | see below | |
| Check time limit | 90m | A build, clippy and the test suite from nothing took 17 to 27 minutes in a sandbox with nothing else building (STATUS, R12), and longer beside other work. |
| The check runs before | Into main only | Your decision of 2026-11-18. |
| Check nested sandbox | on | The sandbox and daemon tests make sandboxes of their own; without it they are skipped and Review names them. |
| Check browser | your Chrome, or Chromium from Playwright | Off unless you name one. Install Chromium once with `npx playwright install chromium` and give the `chrome` it prints the path of; a snap's browser cannot start in a sandbox. |
| Check session bus | on | For `desktop_off`, which needs a bus of its own. |
| Check network | your choice | The tests agents wrote then reach any host from this machine, without the proxy, so those requests are not in the Log. Off, the network tests named below stay skipped. |
| Ask me about | High risk only | |
| Harnesses | Claude Code, with every model it offers | The classifier gives the chief Opus for hard work; leads and workers get the cheapest offered model that meets their effort. A project allows harnesses, not single models, so Fable cannot be left off on its own. |
| Budget | $40, and $15 for each lead | Twice the estimate below. |
| Reflection | off | One milestone is too short to learn from. |

The check command, as `x100s_own_repository_by_hand` in `crates/x100d/tests/dogfood.rs` ran it, less its
timing lines (its numbers are in STATUS, R12). It builds in the check sandbox's own home, removed with the
sandbox, where the daemon tests' sockets fit. It leaves out by name the tests that cannot run inside a sandbox, for
reasons of the machine and not of the code: a browser (the only one here is a snap, which cannot start in a user
namespace), Docker's socket, which no sandbox may see, and the machine's own network, which a sandbox has none of,
so a sandbox inside one that asks for the network finds loopback alone. They stay with your run of the four checks
on the host and with CI. It prints the failing tests and a count, not a line per test binary: the task's thread keeps
the last 200 lines within 16 KiB, and the R12 run whose command printed every binary's line lost the failing one
from the front. Since then the whole output is kept as a file of the project's, named under the check in Review,
so nothing is lost either way; the short form stays because it is what a reviewer reads first:

```sh
export CARGO_TARGET_DIR="$HOME/target"
cargo build --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo fmt --check &&
cargo test --workspace --no-fail-fast -- --test-threads=8 --show-output \
  --skip a_recorded_page_shows_in_files_as_evidence_of_its_task \
  --skip a_page_in_a_working_directory_is_served_for_the_recording_alone \
  --skip a_page_the_test_serves_is_recorded_playing_its_steps_and_reaches_nothing_else \
  --skip a_step_that_cannot_be_played_says_which_and_why \
  --skip container:: --skip bubblewrap::contained \
  --skip bubblewrap::a_served_port_is_reachable_on_the_hosts_loopback_only \
  --skip a_server_an_agent_exposes_answers_on_the_builders_loopback_until_its_process_ends \
  --skip at_every_decision_nothing_listens_until_the_builder_approves \
  --skip an_eval_given_the_network_reaches_it_and_is_otherwise_contained_as_before \
  --skip bubblewrap::the_network_is_there_only_when_asked_for \
  --skip the_three_arms_run_to_their_budget_and_the_report_draws_each_curve \
  --skip a_question_is_answered_by_the_script_and_without_an_answer_the_run_is_blocked \
  --skip a_run_in_which_nothing_happens_with_money_left_ends_idle \
  --skip a_run_past_its_wall_clock_limit_ends_there \
  --skip a_run_whose_daemon_was_killed_under_it_fails_and_starts_again \
  --skip a_run_whose_runner_and_daemon_were_killed_starts_again \
  --skip a_run_whose_runner_was_killed_is_told_from_a_finished_one_and_starts_again \
  --skip the_solo_agent_holds_no_key_and_reaches_nothing_off_the_allow_list \
  --skip a_pilot_refuses_the_public_suite_and_plays_a_private_one \
  --skip an_agent_of_an_x100_arm_finds_nothing_of_the_suite \
  --skip the_solo_agent_finds_nothing_of_the_suite \
  --skip a_step_waits_for_the_page_to_finish_the_last_before_it_acts \
  --skip evals_at_once_share_nothing_and_each_scores_exactly \
  --skip the_suite_scores_the_starting_state_and_each_reference_part_exactly \
  > "$HOME/test.log" 2>&1; e=$?
cat "$HOME/test.log"
grep -E '^(test result: FAILED|failures:|    [a-z_:]+$|error)' "$HOME/test.log"
grep '^test result:' "$HOME/test.log" | awk '{p+=$4; f+=$6; i+=$8} END {print "tests: passed", p, "failed", f, "ignored", i}'
exit $e
```

`--show-output` keeps each test's `USES` and `SKIPPED` lines in the log, which the daemon reads to say in Review
which tests that agents' sandboxes skip ran, with what you granted, and which were still skipped. The daemon sets
the check's `X100_SKIP` to what you did not grant, always with `containers`, so the tests that need those print
`SKIPPED` rather than fail. The `--skip` lines above are the tests that fail rather than skip without the network
or a browser; with those granted, the matching lines can go.

The check runs on a fresh copy of the commit with no build directory, so it builds everything each time. Everything
it prints is kept in the check's file, the test log first; the summary at its end is what the thread keeps.

## The first milestone

Recommended: **an opened project's own disk counts in the machine's room.** The daemon measures free disk on its
data directory and the projects root (`x100-orch/src/room.rs`, `measure_room`), not on a project opened on a
folder elsewhere, so a project on another disk could fill it with no refusal. The fix is to measure each open
project's code directory too, with a unit test on two paths and a test through the daemon on the fake harness.

Why it is small and safe: one function and the place the daemon builds the probe, one test of each kind, no stored
shape and no protocol change, and it changes nothing for a project under the projects root. A wrong fix refuses
drivers it should not, which the existing capacity tests catch.

The brief, as you would send it in the chat: "Build the fix in docs/DOGFOOD.md, The first milestone, under the
rules in AGENTS.md. A worker builds it with its test, another worker verifies it without the first one's help:
reruns the four checks, removes the fix to see the test fail, reads the diff. Report with the checks' output."

## What it should cost

A guess at list price, before any real run: a worker of Sonnet 5.5 building a one-function fix with a test reads
its context about 150 times, at 60,000 to 100,000 tokens, mostly from cache: about 12 million tokens read from cache
($1.20), 2 million written ($5) and 150,000 out ($1.50), so $6 to $8. The verifying worker is about the same. Two
leads of Sonnet that hand out and review: $1 to $2 each. The chief on Opus 5.5, about 30 turns: $3 to $5. In all
$17 to $25, which the budget of $40 covers twice. The check runs on your machine and costs nothing but an hour of
it per merge into main.

## What you would still do by hand

As far as can be told before running it:

- Make the clone, open it, and set the settings above. Nothing chooses them for you.
- Read the merge into main in Review and approve it. The diff, the check's last 200 lines, the file with its
  whole output and each task's thread are there.
- Pull the merged work into your checkout and push it. x100 never pushes.
- Tell the chief which milestone to build. It reads `docs/V1_PLAN.md` from its worktree, and its start pack
  carries `AGENTS.md` (shown in R12); `CLAUDE.local.md` is not in git, so no agent sees its rules: the rules it
  holds that an agent needs (one cargo command at a time, the build jobs) are in the variables above.
- Record the run in `docs/STATUS.md`, unless the brief asks the chief to.
- Watch the first long command: a real Claude Code driver stops a command it runs itself after its own limit (two
  minutes unless the command asks for up to ten). The suite is longer, so a worker must run it with
  `start_process` and read its log, or leave it to the check. The start pack says the first; whether a real model
  does is what this run finds out.

## Stopping, and getting the repository back

- **Stop:** Stop everything in x100 (or `x100 stop-everything`), which ends every driver and keeps all work on
  its branches.
- **Leave the repository as you found it:**

  ```sh
  cd /home/ant/x100-in
  git worktree list | grep '/.x100/worktrees/' | cut -d' ' -f1 | xargs -r -n1 git worktree remove --force
  git for-each-ref --format='%(refname)' refs/heads/x100/ refs/x100/ | xargs -r -n1 git update-ref -d
  sed -i '/^\.x100\/$/d' .git/info/exclude
  rm -rf .x100
  ```

  Main keeps the merges you approved. To undo those too, reset main to the commit the Log named when the project
  opened (`git reset --hard <commit>`), or delete the clone: your checkout was never touched.
