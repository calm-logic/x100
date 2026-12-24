# x100 builds x100

How x100 is developed inside x100 itself: you ask for a change in the project's chat, agents build it in
sandboxes, the project's check runs before it lands on main, and main is then installed on your machine by
itself, with the earlier build put back if the new one does not come up.

`docs/STATUS.md` says which parts of this have been seen to work, and how.

## The loop

1. **Ask** in the project's chat.
2. **Build.** Agents work in worktrees of the project's clone, each in a sandbox without your logins, your
   files or your network.
3. **Check.** `scripts/check.sh` runs on a fresh copy of the merge before it can land: formatting, the build,
   Clippy and every test a sandbox can run.
4. **Land.** With Review before merge on, the merge waits for you. With it off, it lands when the check passes
   and the delegating agent accepted the work.
5. **Install.** After main has been quiet for a minute, the after-merge command runs
   `scripts/install.py --host-tests` on your machine. It runs the tests a sandbox cannot (a browser, the machine's
   network), builds, tries the new daemon on a copy of your data, then installs it. The daemon moves onto the new
   build between turns and the agents carry on. On WSL the Windows app closes and opens again, if it was open.
6. **If it fails**, the build that worked stays or is put back, a card tells you, and the project lead is told with
   the end of the output, so it can have the cause fixed. The next merge tries again.

**The after-merge command runs merged code on your machine as you, outside every sandbox.** Nothing after the
merge asks you again. Review before merge is the one place where a person sees the change before that.

x100 never pushes. Pull the work into your own checkout from the clone and push it as you do today:
`git pull /home/ant/x100-in main`.

## Setting it up

1. **Give the project a clone of its own.**

   ```sh
   git clone /home/ant/code/x100 /home/ant/x100-in
   x100 new --dir /home/ant/x100-in
   ```

   Keep its path at 31 characters or fewer. A worker's worktree is 38 characters deeper than the repository, and
   the daemon tests put a Unix socket under its `target/tmp`, whose path has at most 107 bytes. At a path of 32
   characters those tests fail with "path must be shorter than SUN_LEN".
2. **Have room.** A worker that builds the workspace and runs its tests takes 35 to 70 GB, and the installer keeps
   about as much in `~/.cache/x100-install`. No connection starts with less than 25 GB free, a new daemon's `disk_floor`.
3. **Set the daemon's limits**, which hold for every project ("Settings for every project" in the app):

   | Setting | Value | Why |
   |---|---|---|
   | Stall timeout | 10m | A command gets six times this, and the check is one long command. |
   | Build output one agent may keep | 70G | The default of 30G is less than one build with its tests. |
   | Build slots' folder | `~/.cache/cargo-slots`, if you use a cargo wrapper that takes slots there | Builds in and out of x100 then share one limit. |

4. **Set the project up:**

   | Setting | Value | Why |
   |---|---|---|
   | Sandboxes, shown read-only | `~/.cargo/bin:~/.cargo/registry:~/.cargo/git:~/.rustup`, written out in full | The pinned toolchain, the test runner and the crates already fetched. x100 refuses `~/.cargo` whole, which would show a registry token. |
   | Variables | `CARGO_HOME=<home>/.cargo RUSTUP_HOME=<home>/.rustup CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=8` | Without the first two, rustup downloads a toolchain into each sandbox. The others keep builds small. |
   | Check command | `CARGO_TARGET_DIR="$HOME/target" scripts/check.sh` | It builds in the check sandbox's home, where the test sockets' paths fit. The attached log reports each stage's wall time in seconds, including time waiting for Cargo. |
   | Check time limit | 90m | It builds everything from nothing each time. |
   | Review before merge | your choice | See the loop above. |
   | Specs | off | The design is in `docs/`, which changes with the code. With specs on, every task needs a link to a spec file. |
   | After merge | `python3 scripts/install.py --host-tests`, on this machine, limit 4h, quiet for 1m | It asks you to confirm, since it runs outside a sandbox. |

## What a sandbox cannot run

`scripts/host-only.filter` names the tests that need the machine itself: a browser (the one here is a snap, which
cannot start in a user namespace), the installed Claude Code, Codex and Antigravity programs, and the machine's network. `scripts/test.sh nested` runs every
other test of the default run and `scripts/test.sh host` runs exactly those, so each runs in one of the two. Docker's
and `sshd`'s tests are in neither: `scripts/test.sh ci` runs them. A new test that
cannot run in a sandbox fails the check, and goes in that file.

`x100s_own_repository_by_hand` in `crates/x100d/tests/dogfood.rs` plays the whole loop up to the merge on a clone
with the fake harness, at no cost but time.

## Going back

- **To the earlier build:** `python3 ~/.local/share/x100-install/install.py restore`. It works with a broken
  checkout, since the script is kept there with the last three builds.
- **Stop:** Stop everything in x100 (or `x100 stop-everything`), which ends every connection and keeps all work on
  its branches.
- **Leave the clone as it was:**

  ```sh
  cd /home/ant/x100-in
  git worktree list | grep '/.x100/worktrees/' | cut -d' ' -f1 | xargs -r -n1 git worktree remove --force
  git for-each-ref --format='%(refname)' refs/heads/x100/ refs/x100/ | xargs -r -n1 git update-ref -d
  sed -i '/^\.x100\/$/d' .git/info/exclude
  rm -rf .x100
  ```

  Main keeps the merges you approved. To undo those too, reset main to the commit the Log named when the project
  opened (`git reset --hard <commit>`), or delete the clone: your checkout was never touched.
