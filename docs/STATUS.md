# x100 build status

What is built, how each part was checked, and what is next. It is for newcomers who want the state of the build and
for the session that orchestrates it. The full running log, run by run, is in `git log` for this file.

## Where the build stands

- **Built:** every milestone that runs on the fake harness, M0 to M16 with S1, M3T, M12D and M12I. See [Accepted
  milestones](#accepted-milestones).
- **Proven on real models:** the end-to-end run passed on 2026-11-13. A builder's brief became a todo app on the
  project's main branch, and a follow-up edit was deployed through Homebox. See [The owner's
  goal](#the-owners-goal-of-2026-11-12-met).
- **Latest whole-workspace run:** 673 tests pass, 0 fail, 15 ignored (the real-provider and real-login tests).
- **In progress:** nothing.
- **Next:** M17, hardening and release. It needs real providers.
- **Waiting on the owner:** nothing blocks. See [Open questions](#open-questions).

## How a milestone is accepted

A subagent builds the milestone and its "done" is a claim. The orchestrator then re-runs the milestone's check from
`V1_PLAN.md` itself, plus `cargo build`, `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt
--check` over the whole workspace. Unless an entry says otherwise, below: the test count is for the whole workspace
on the orchestrator's run, clippy and fmt were clean, and no daemon, harness or sandbox process was left running.
"Daemon as a child process" means the real `x100d` binary driven only through the client library or protocol.

## Accepted milestones

In the order they were accepted.

- **M0, workspace and CI.** In a fresh copy on rustc 1.99.1: build, test (29 result lines, each with 0 tests),
  clippy and fmt all clean. Binaries `x100`, `x100-app` and `x100d`.
- **S1, GPUI spike.** GPUI can carry the app under WSL, with limits: X11 only under WSLg, about 32 frames a second,
  its own terminal and Markdown views (Zed's are GPL), GPUI from a pinned git revision. A 20 second run on X11: GPU
  adapter selected, 642 frames, 2,014 row renders for 1,824 updates (100 unprompted, the start-up refresh), 25% of
  one core, 218 MiB. Report and rules for M15 in `spikes/gpui/REPORT.md`. The spike stays until M15 has taken what
  it needs.
- **M1a, core types, events, machines and proofs.** M1 was split in two because it is the contract and large. 67
  tests. Stateright 0.31.0 proves seven models (the largest, takeover, over 431,299 states) and refutes ten
  deliberately broken transitions. 86 accepted transitions and 204 rejected pairs are table-tested. Invariants this
  crate cannot state, and who checks them: fencing (M9); allow-lists, cool-offs and caps (M8); waits closed by the
  orchestrator (M6); jobs on the real clock (M4); merges only on a committed trial (M13, M14); lab isolation (M10,
  M11, M14).
- **M1b, the folds.** 99 tests. A 670-event scenario modelled on the Fernleaf demo folds into the state every tab
  reads. Property test: a snapshot through JSON at any split point plus the later events equals folding the whole
  log. A rejected event is an error naming the record. Takeover is now 288,835 states. `x100-core` is now the
  contract and only the orchestrator changes it. Later crates get the scenario builder through the `testing`
  feature.
- **M2, store and protocol.** 25 store tests, 20 protocol tests and 3 doctests. Replaying the 670-event log gives
  identical state. Six late subscribers under four writer threads each get a snapshot, then every later event once.
  A helper killed with SIGKILL 40 times loses no reported event. A worktree checkpoint restores staged, unstaged,
  untracked, deleted and executable files without moving the branch or index. Git through its command line, SQLite
  through bundled rusqlite. A test checks all 37 methods against `crates/x100-proto/PROTOCOL.md`.
- **M4, jobs and the clock.** 19 tests. On the fake clock, one-off, repeating, cancelled and restart-spanning jobs
  each fire the right number of times. Property tests over random schedules, cancels, restarts and clock moves hold
  the job invariants against a real store.
- **M3, drivers and harnesses, except its paid check.** 31 tests. The fake harness replays a script
  deterministically, poses as two providers, and reports crashes and stalls (stalls only past the timeout on the
  fake clock). The real Claude Code 2.1.322 and Codex 0.167.1, against a fake provider on localhost: edit, usage,
  context on a second turn, compaction, asking before a command, a clean stop, and 401, 429, 500 and 529 as the
  right provider failures. Whole workspace after M3 and M4, twice: 197 tests.
- **M5, daemon and client library.** 219 tests, three runs. A daemon killed with SIGKILL mid-turn restarts with the
  mid-turn driver Failed (DaemonRestarted), the warm one Ended, none live and the process group gone. Two clients
  agree, a reconnect resumes with no gap or repeat, closing every client stops nothing, a second message reuses the
  warm driver. 21 protocol methods were real then; the rest answered "not available yet" with their milestone, from
  one table a test keeps complete.
- **M6a, the organisation's behaviour.** 246 tests, three runs. The plan's M6 check passes on fake-harness child
  processes, real stores and git, and the fake clock: a BRD, three leads, workers under two, a worker with its own
  worker, lead-to-lead messages, a question answered while the CEO kept working, a final report, the workers' files
  on main. Waits, wake-ups, repeating jobs, crash recovery (three crashes or three turns without progress fail the
  task) are each tested. Event kinds are identical over ten runs.
- **M6b, the tools over MCP.** 270 tests, twice, with `x100-app` excluded while it was in progress. The real Claude
  Code and Codex, as the CEO's driver against the fake provider, call `write_spec` and `report` over MCP. A call is
  accepted only from the agent's current live driver, judged on the folded log under the writer's lock; a replaced
  driver and a made-up token are refused. Shutdown waits for every driver task, which fixed a race CI found on
  macOS. The MCP server is `rmcp` 3.9.0.
- **The terminal stream in the contract.** The chunk type and `Driver.view` (terminal or headless) in core, a
  recorded terminal per driver in the store, and `terminal.read`, `terminal.subscribe` and `terminal.chunk` in the
  protocol. Served from M3T on.
- **M15a, the desktop app's shell, chat and Team tab.** 285 tests. Window tests run with no display against a real
  daemon on the Fernleaf script: send a brief with attachments, lead rows, tab dots, drivers, three-level
  drilldown, one-row redraws, a second client. The real window was driven under X11 through the X server's test
  extension and captured in `crates/x100-app/screenshots/`. `first-run.png` and `team.png` match the mock's layout,
  colours and controls. Differs from the mock: no animations, Lato not Manrope, no provider logo in the driver
  pill, no drawn window bar.
- **M8, router, budgets and driver reuse.** 291 tests, twice, in a clean copy of HEAD with only M8's three crates
  added, because unfinished M3T work stopped the main tree building. The choice is a pure function over one rule
  table: effort in range, allowed, not cooling off, room on the machine and login, budget. Cheapest is the price of
  three input tokens to one output token, ties broken deterministically. Waiting, budgets, warm reuse, retiring
  past the context threshold and cool-offs are tested in process. `agents.set_budget`, `agents.set_effort`,
  `machines.set_cap` and `harnesses.rescan` are real.
- **M3T, terminal drivers on local logins.** 53 tests in `x100-drivers`. The real `claude` and `codex`, each in a
  pseudo-terminal against the fake provider: edit, a daemon tool call with the bearer token, context on a second
  turn, interrupt, compaction, a held command, provider errors, and a clean stop including a background command in
  its own session. A recording replays to the live screen across a resize. Codex runs as its app-server with the
  real terminal attached. On a maintainer's real logins, 4 model turns per harness (claude-haiku-5-5 and
  gpt-6-luna, low effort): no login or trust screen, the edit made, context kept.
- **M15b, the agent's live view, and M16, the remaining tabs.** 355 tests, twice, 5 ignored. M15b: a terminal
  widget that paints cells itself, replays 46 real recordings cell for cell against a bare emulator, and never
  writes back; Research's view is one output across two drivers. Measured by the subagent under load: 8% of one
  core at recorded speed, 22 to 34% at maximum, 0.3% idle. M16: Specs, Tasks, Files, Budget, Log, Preview link,
  Infra line, Settings with Credentials, held actions above the composer, and an agent's memories, skills and
  trials, each matching the client's state after the Fernleaf script. The Log lays out fewer than 60 rows of 20,000
  events. Every event has wording, checked at compile time.
- **Terminal drivers wired through the daemon.** 363 tests, twice, 5 ignored. Through the daemon as a child
  process, a project allowing only one terminal harness (real `claude` or `codex`, dummy login, fake provider) gets
  its BRD and report over MCP. A late `terminal.subscribe` gets every chunk from the first, then live, none twice,
  and a replay matches `terminal.read`. With the cap at 1, a second agent waits with `LoginFull`. A killed daemon's
  Codex terminal driver is gone after restart. The app's CEO view equals a bare replay.
- **The real end-to-end run** (first part). 365 tests, 6 ignored. See [The owner's
  goal](#the-owners-goal-of-2026-11-12-met).
- **How a project begins** (the owner's change of 2026-11-12). 496 tests, 9 ignored. Starting a conversation
  creates an uninitialized project. "hi" gets an answer and opens no task. A brief leads the CEO to call
  `set_up_project`: the code directory appears under the projects root with the slugged name, the task opens, the
  scratch driver retires and a new driver in the worktree does the work. Two projects with one name get different
  directories. The Fernleaf script and the real `claude` and `codex` (fake provider) run from the new beginning.
  Memories, Skills and Trials are not mounted until built (`REFLECTION_SERVED` in
  `crates/x100-app/src/team/mod.rs`).
- **App follow-ups from the owner's review.** 498 tests, 9 ignored. The terminal is drawn at normal size and never
  shrunk: a viewer sends its pane size (`terminal.resize`, after the size holds 250 ms, last viewer wins) and the
  program redraws. A driver starts at 100 by 40. Opening an agent fills the view with its output. One "+" button
  for files, a path field under WSL. The CEO's messages follow the `executive-summary` skill
  (`crates/x100-memory/skills/executive-summary/SKILL.md`). The chat shows only `message` calls and reports; an
  unnamed project shows as "Untitled".
- **The sandbox and vault, wired in (M10 and M11 complete).** 509 tests, 10 ignored. Through the daemon on
  bubblewrap: deleting a stand-in home, writing outside the worktree, reaching host loopback and reaching 1.1.1.1
  each fail; projects cannot see each other; a `start_process` server serves the next driver; terminating the
  daemon leaves no sandbox. The same with the real `claude` and `codex`. A credential reaches only its allowed
  host, and a byte search for it in raw, hex, percent-encoded and base64 forms finds nothing. Claude Code runs in
  `bypassPermissions` and Codex with approval `never` and its own sandbox off: the sandbox is the containment.
  Without a working sandbox, harnesses are passed over with the reason; `run_without_sandbox` is the unsafe way
  round, off by default. Message to first output on the fake harness, once on a busy machine: 129 ms sandboxed, 45
  ms not, medians of 15. `start_process`, `stop_process` and `credentials.*` are real.
- **The gate, wired in (M12 complete).** 517 tests, 10 ignored. Through the daemon on bubblewrap: at "High risk
  only" a registry read and `write_spec` pass and a hosting-API write is held with nothing sent; Approve reaches a
  replaced driver whose retry passes once; Deny sends nothing and tells the agent; an unknown host goes to a
  charged classifier call. "Nothing" and "Every decision" behave as named. A held action survives a restart. A
  merge into main is held at Medium and up; Approve merges and Deny sends the task back. Approve and Deny work from
  the app's strip. A turn cut off by a restart is replayed on the next driver and can use a grant approved
  meanwhile. `AllowAll` is deleted and `InboxItem::Decision` gained a result.
- **M12D, decision models for the classifier.** 532 tests, 13 ignored. Against a stand-in HTTPS server for Gemini,
  OpenAI and Jev: the answer holds or allows, never below the floor; under 70% confidence raises a level; an error,
  refusal or hang-up holds; each call is charged; a spent budget holds without a call; the key is sent in the right
  header and found nowhere else. With no model connected, reads pass, writes are held and no driver starts.
  Settings has a Decision model part. `oneoff.rs` is deleted.
- **M12I, integrations: Homebox and GitHub.** 549 tests, 13 ignored. All on stand-ins: a Homebox server, `docker`,
  `gh`, and a bare git remote. "Use local" connects with no key typed, and the minted key is found nowhere outside
  the vault. Wrong keys, read keys and plain HTTP to another host are refused. Linking survives a restart. A deploy
  without GitHub is refused with the reason; one from the chat is held, runs on Approve and reports its address. A
  project with no repository is created, pushed, linked and deployed in one request. Both `auto_deploy` settings
  deploy once. A deploy cut off by the daemon stopping fails on restart. A driver's route to an opened loopback
  port is still refused.
- **Agent looks, the first-run opening, glass buttons and the threshold setting.** 564 tests, 13 ignored. Every
  agent has a look (eight outlines, no colour or one of eight), rolled once from its creator's and recorded in the
  creating event; seeded in tests with `x100d --seed`, the Fernleaf run gives the same looks over ten runs.
  `agents.set_appearance` and a popover change it, and a look survives a restart. The first run opens with a glass
  shape that squares off into the message box, about 750 ms, skippable. It is a shape morph, not liquid: GPUI has
  no custom shaders, blur or radial gradient. Glass buttons and toggles follow the mock's PAB. Differs from the
  mock: a linear highlight, not radial; the inner light drifts only under the pointer (always-on cost 43% of a core
  idle against 1.1%, debug build); only the glass squashes on a press, not the label; at rest the buttons are a
  little greyer. The classifier threshold is a daemon setting, 70 by default, valid from 50 to 95.
- **M13, memory and skills.** 587 tests, 13 ignored. Through the daemon: `remember`, `read_note` and `load_skill`
  round-trip, each change a git commit and an event carrying it; a note cannot cite an event not in the log; a
  replaced driver's start pack carries the index, not the note; with 1,000 notes the pack's memory section is at
  most 4 KiB; `search_log` finds a past message; a skill change only on a trial branch is not served. What an agent
  read is no longer lost on retiring, provided it remembered it.
- **M14, the lab, trials and reflection.** 621 tests, 13 ignored, fake clock and seed 7. Setting off: each
  reflection change is a commit and an event, with no trial. Setting on: a skill that helps is committed and one
  that does not is dropped, scores in `trials.list`, and the project's code, refs, files and non-lab ledger are
  byte for byte unchanged. A compaction commits only when smaller, fitting and answering every probe. A trial is
  stopped at the lab's cap, and a team change is held with its telemetry shown. Lab drivers carry credential
  references only, a POST gets 403, and going around the proxy reaches nothing. A trial cut off by a restart is
  Stopped and its branch deleted.
- **M9, handoff.** 633 tests, 15 ignored, the fake harness posing as two providers. A driver killed mid-task is
  taken over by the other provider's, which finishes: the worktree keeps the first driver's file, the start pack
  lists its tool calls, each event is in the log once, and the transcript is one record with the change marked. An
  in-flight call takes effect once. A stalled driver is replaced one second past the timeout. Planned handoffs
  (context full, effort changed, disallowed, range narrowed) update the progress note first. Three failures in a
  row fail the task with no fourth driver. After a daemon killed mid-task restarts, both working agents carry on.
- **M7, the terminal interface.** 661 tests, 15 ignored. Against a real daemon on the Fernleaf script: every tab's
  text matches the client's state; an agent three levels down streams across a change of driver; reopening shows
  the same project, in process and as the real binary in a pseudo-terminal; single commands work in bash pipelines
  with pipefail. Screens in `crates/x100-tui/screens/`. A follow-up (668 tests) added looks (`l`), writing a skill,
  and Settings' Integrations, each against a real daemon.
- **The two-part end-to-end capture, prepared.** 673 tests, 15 ignored. `capture-e2e.sh` connects Homebox and
  GitHub, asks for an edit and its deploy, approves it, waits for the live page and records video. `--dry-run` runs
  it all on the fake harness and stand-ins. `cleanup-e2e.sh` undoes a real run's Homebox changes. Deploy now
  refuses unmerged work, and the report's reply tells the CEO to deploy.
- **The real two-part end-to-end run, 2026-11-13: passed.** See [The owner's
  goal](#the-owners-goal-of-2026-11-12-met).

The marketing site at `https://x100.dev` is deployed by hand through Homebox, not through x100.

## The owner's goal of 2026-11-12: met

"A working GPUI that matches the demo version with integration/e2e test working in full on a simple project."

- **The test:** `X100_REAL_LOGINS=1 cargo test -p x100-app --test real_e2e -- --ignored --nocapture`. The app with
  no display, a real `x100d` on the real clock with default settings, the builder's local logins. It types "Create
  a todo app as a proof of concept: one index.html ..." into the first-run box and waits for the CEO's final
  report. It checks: a reply in the chat, a BRD, the task Done, `index.html` on main with an input, a list and
  `localStorage`, the CEO on a terminal driver with recorded chunks, spend in Budget, the driver choice and report
  in the Log, nothing left running, and in headless Chromium a todo that survives a reload.
- **The orchestrator's run**, Codex only: passed in 60 seconds. One turn on gpt-6-luna at Medium, 21,594 input and
  2,258 output tokens, 0.0042 dollars at list price. The CEO worked alone. `index.html` (5,326 bytes) and the BRD
  are on main.
- **The subagent's runs:** a full pass on Claude Code (claude-haiku-5-5, 21 seconds, one turn), and two runs of the
  real window on Codex for `crates/x100-app/screenshots/e2e/`. A further Claude Code run was stopped by the usage
  guard.
- **Part two, 2026-11-13,** with `capture-e2e.sh` on a maintainer's logins, about four minutes, all on Codex
  (gpt-6-luna). "hi", the todo brief, `index.html` on main. Then Homebox connected by "Use local" and GitHub by the
  local `gh`, and "Add a 'Clear completed' button, then deploy it with Homebox.": the CEO made the edit, reported,
  asked for the deploy, the held action was approved, and the deployed page answered 200 with the button. The run
  created a private GitHub repository, a Homebox project and a Homebox key. The first attempt stalled when the CEO
  looked for an existing Homebox project to link; the guide and `link_project` now say a deploy with none named
  needs no link. The capture shows personal account details, so it is kept outside the repository.
- Real-model runs during the build were kept to a handful of turns per harness.
- **Not shown:** a team. The brief is small, so the CEO worked alone, as rule 4 allows. Leads and workers have met
  only scripted and fake models. The final code was not confirmed end to end on Claude Code, and Claude Code did no
  work in part two. `cleanup-e2e.sh` has not been run against a real Homebox.
- **Rough in the real window at the time:** a terminal driver's screen was scaled down and hard to read at 1400 by
  900 (since changed: the terminal is never shrunk). On Codex the CEO's first chat line arrives only when the turn
  ends, after the report card.

## Open questions

- Open questions 1 and 2 in `PRODUCT.md` are built on their recommended answers: the CEO may invent any role with a
  charter, and team changes need the builder's agreement.
- Which program the CEO gets is decided by a price tie between Haiku and luna, broken by harness id, so it differs
  per machine.
- Claude Code on a subscription wrote the one-hour cache, while the model table assumes five minutes for price and
  warm period.

## Known limits

- **Orchestration (M6a):** scripts reach ids through a test adapter.
- **Sandbox (M10, M11):** every login directory is visible to every driver. A driver can read every committed
  object of its project and write sibling branch refs. The proxy refuses literal loopback but not a name that
  resolves to it, so a driver could reach a local Homebox port (where it holds no key). Process logs inside a
  sandbox and bytes given to `add_file` are not redacted. A process that exits by itself is not recorded as exited.
- **Gate (M12):** at "Every decision" every tool call is held, `wait` and `report` included.
- **Integrations (M12I):** the minted Homebox key stays after Disconnect, since an edit key cannot revoke itself.
- **Memory (M13):** transcripts are not searched. The 1,000-note case writes notes through the crate, not a
  thousand tool calls. Nothing captures what an agent read automatically; the guide tells it to remember.
- **Lab (M14):** a lab driver on an API-key harness cannot reach its model, since the vault refuses lab drivers
  every credential. `team.toml` is not written when a team change is approved.
- **Handoff (M9):** the Stateright model is unchanged; fencing is covered by tests, not the model. A daemon starved
  for over a second could stop reading a dead harness's last line. An interrupted older item is listed after a
  newer one in the next turn's input.
- **App (M15, M16):** the held strip, a preview address and the memories view were never seen in a real window,
  since the script produces none. The log wraps mid-word. Facts truncate. A live terminal driver in the drilldown
  and a resize from the real window are covered by tests only.
- **Files over 600 lines:** `desk.rs`, `pack/mod.rs`, `team/mod.rs`, `settings/mod.rs`, `driver/mod.rs` (613) and
  two integration test files.

## Known flaky tests, not traced

Each failed under heavy load and passed alone.

- `x100d/tests/memory.rs`, the thousand-notes test: the search step got "ok" in place of the note. Once in a
  whole-workspace run on 2026-11-13; five passes alone after.
- `x100d/tests/terminal.rs`, a Codex test: no chunk reported during a turn. Once, in a subagent's run.
- `x100-app/tests/window.rs`, `the_first_message_creates_the_project...` at line 254. Once, in a subagent's run.

## Resolved incidents

One line each, kept because each changed something.

- **App integrations flake:** a test click is a mouse down and up with ready tasks run between, and a late answer
  moved the button in that gap. The test waits for both late answers, and a press now fails at once, naming the
  control, if it moved. 40 of 40 under load, 30 of 30 alone.
- **In-flight call flake:** the fake harness reported a tool result when the daemon answered, not when it read the
  answer. It now reports its own results as the real harnesses do, and a desk test with no timing proves the wait
  for calls in flight. 7 of 129 failures before, 0 of 120 after.
- **Sandbox test flake:** the test stopped the driver mid-turn, so the next driver never fetched. It now waits for
  a warm driver. The product was right. 8 of 33 before, 0 of 50 after.
- **Root-owned leftovers:** Docker made missing mount points under the sandbox's `/tmp` as root, so `cargo clean`
  failed. The container backend now makes them as the builder first.
- **Task order:** tasks opened at the same moment were ordered unstably. Both clients, the start pack and
  reflection now use the order the log opened them.
- **A test wrote outside its sandbox:** before one test had its own projects root, it wrote into the real default
  projects root. Every test daemon now panics unless given a projects root.
- **Leaked harness processes:** two `codex app-server` processes from an earlier test run were found and stopped.
  Sandboxed drivers now die with the daemon.
- **Harness auto-update:** Claude Code updated itself to 2.1.323 and 13 tests failed on the version check alone.
  Driver tests no longer assert the exact installed version; another version gets its warning.
- **Keys under WSLg:** keys sent through XTEST went to the Windows foreground window, so `xtest.py` sends them with
  `XSendEvent`.
- **macOS path comparison:** `program_paths` compared a resolved path with an unresolved one.
- **CI failures:** a race between two followers in the test `two_clients_see_the_same_events`, to be fixed with
  M6a. Each of these was fixed when found: a macOS app test that pressed Ctrl+C where macOS uses Cmd+C; a sandbox
  test that panicked where `claude` and `codex` are not installed; a vault test using `base64 -w0` and `od`, which
  differ on macOS; the gate crate committed ahead of the core change it was built against; a Linux-only call in the
  sandbox helper. The sandbox's tests now pass over a backend the machine lacks, and Linux CI requires both
  backends.

## Could not be verified, and why

- **Real providers, which cost money:** "when asked to, each real harness completes a one-file edit" (M3); the
  handoff kill test with Claude Code and Codex in both directions (M9, needs a maintainer's go-ahead); any real
  decision-model call (M12D, three ignored tests behind `X100_REAL_DECISIONS=1`), so each adapter's request shape
  is unconfirmed, Gemini's most of all; a real harness or judge model in the lab (M14); the classifier on a real
  program (M12). The tests exist and are ignored by default.
- **Real external services:** the real Homebox mint command, real `gh` and push, real Homebox calls from x100, the
  GitHub device flow (no OAuth app exists), and GitHub's sign-in by code in the terminal interface.
- **macOS, by hosted CI only.** CI's first run was green on Linux and macOS and covers the store's git plumbing,
  the kill tests and the daemon restart test. It does not cover the sandbox, the keychain or GPUI. Unchecked on
  macOS: the Keychain with a changed home (M3T), the container backend (where the helper must be a Linux binary and
  Codex's socket cannot cross the VM), the macOS and Windows reduced-motion reads, and S1 on macOS and native
  Linux.
- **Machines that cannot make a sandbox** (macOS CI): containment tests print SKIPPED and the rest run with
  `run_without_sandbox` on, by one rule in `x100-sandbox/tests/common/available.rs`. Simulated by hiding `bwrap`
  from the path: every daemon and app test passed. Three Docker tests of the sandbox crate failed only in that
  simulation ("Permission denied" removing the sandbox directory), cause not found.
  `real_e2e::the_same_run_goes_through_on_the_fake_provider` hangs uncontained, so it skips there; the hang is not
  fixed.
- **Other backends and stores:** the daemon on docker or podman end to end, a machine without bubblewrap, the OS
  keychain.
- **Crash points:** a crash between Approve and the carry-out (recovery code exists, untested); a deploy cut off by
  SIGKILL; a crash between deciding to fire a job and appending it (the append is the commit, so it follows from
  the store's kill test, but no test kills the scheduler there); durability against power loss (only a killed
  process was tested).
- **Paths no test reaches:** the permission-hook path (unreachable with harness prompts off); the 20 second
  decision timeout and retries end to end; a compaction merge conflict through the daemon (the memory crate's test
  covers it); time as a lab measure in daemon tests, since the fake clock never advances it (the rule's own test
  covers it); a token refresh on a real login.
- **App visuals:** a release build (the debug build's captured opening frames start at the rim stage); a toggle
  mid-slide; a real file chooser (WSL has no portal); a terminal driver followed live in the terminal interface
  (only a recorded screen is replayed).
- **Licence check:** `cargo-deny` is not run locally, including on the terminal interface's new dependencies
  (ratatui, vt100, portable-pty). CI runs it.
- **Wall clock under WSL2:** M4 measured it 16 seconds off the monotonic clock within 30 seconds. Jobs are timed on
  the wall clock, since they must survive a restart, so a job can fire that much early or late there. The runner
  re-reads the clock at least every 30 seconds.
- **S1 by eye:** under WSL nobody saw the spike's window on the real screen and no input was sent to it, so
  flicker, clicks, keys and scrolling are unchecked.

## Owner's decisions during the build

- **2026-11-12. The gate's classifier is a decision model:** Gemini Decision 1, OpenAI's Decisions API or TypeSafe
  AI's Jev, not a language model run in a harness. Research in `docs/DECISION_MODELS.md`, design in ARCHITECTURE's
  Gate section, milestone M12D.
- **2026-11-12. The decision model offered first is the cheapest that is good enough, and the confidence threshold
  is a setting.** Gemini Decision 1 is offered first: its free tier makes it the cheapest in use and its
  documentation is the most complete. Jev has the lowest list price, but its access is unclear and a paper reports
  it following an option's name over its description. The threshold stays 0.7 by default as a daemon setting.
  Built: valid from 50 to 95, in Settings under Decision model.
- **2026-11-12. Trials are a toggle, off by default.** After Anthropic's post on agent memory, reflection commits
  its changes directly unless the project's "trial before commit" setting is on. Corrections of notes against the
  log are never put on trial. This changed the decided line in ARCHITECTURE's "Evals, trials and the lab",
  PRODUCT's reflection features and M14's check. Built in M13 and M14. The memory design also gained log search,
  notes that cite events, a bounded index and recorded reads, all proposed.
- **2026-11-12. Push to the remote** after each accepted milestone. Allowed.
- **2026-11-12. Local subscriptions.** x100 must run the builder's local agents on their own subscriptions, as
  Orca, herdr and T3 Code do, each in a dedicated terminal reachable from the Team tab by drilldown. This replaced
  "API keys only" and added M3T and the two ways of running a harness in ARCHITECTURE.
- **2026-11-12. Cap per login:** at most 4 terminal drivers at once on one login, by default.
- **2026-11-12. The login inside the sandbox** may be writable.
- **2026-11-12. An agent's terminal** is for watching only, for now.
- **2026-11-12. Build M11 and M12 now**, with M10, which they depend on. Homebox follows in its place in the plan,
  not ahead of it.
- **2026-11-12. How a project begins.** No form. Starting a conversation creates an uninitialized project, and the
  CEO initializes it with a name and intent once it has context, which may be deferred ("hi").
- **2026-11-12. The agent view.** The terminal must be readable, not shrunk. A drilldown is the terminal filling
  the view, with the head and label in the top-left corner. No drivers, waiting, jobs and inbox table. Memories and
  skills hidden until M13. One "+" button for files.
- **2026-11-12. The CEO's messages to the builder** are an executive summary: the minimum, unless more is asked for
  or likely to be useful. This applies to its messages only, not to the driver's own output.
- **2026-11-12. Integrations.** Homebox is the first supported integration, with a project setting that links a
  project to a Homebox project, and CEO tools for x100's own actions such as that link. OAuth as much as possible,
  a pasted token as a last resort. Homebox uses an API key for now, since it has no OAuth yet. The end-to-end run
  gains a second part: a follow-up edit, then a deploy through Homebox.
- **2026-11-12. Homebox connects locally by default.** When a Homebox server runs on the builder's machine, "use
  local" is the default and needs no key. Otherwise the builder gives a host address and an API key.
- **2026-11-12. Homebox and GitHub, for M12I.**
  - "Use local" is one fixed command in the `homebox-admin` container that mints an edit key for x100, kept in the
    vault. A proper Homebox command line replaces it later.
  - GitHub must be connected before x100 creates and pushes a repository for a project. Until then the repository
    stays local, with commits as now, and cannot be deployed through Homebox.
  - GitHub also has a "use local" way, the default when `gh` is installed and logged in: the daemon runs `gh` and
    never holds its token. GitHub's own OAuth is the other way, and needs an OAuth app registered for x100, which
    only an account owner can do.
  - A public address on Homebox's primary domain is acceptable for the test. x100 finds the primary domain and the
    GitHub account through Homebox's API, and that GitHub account is the one to connect to x100.
  - The orchestrator may change Homebox's repository. Its static-site support is committed locally there (18 tests
    pass) and not pushed, since a push there starts Homebox's own deploys.
- **2026-11-13. The licence is MIT alone**, in one `LICENSE` file at the root (6fe050a). Given to the site subagent
  directly; the orchestrator checked the commit, renumbered ARCHITECTURE's list of defaults and ran the workspace
  checks (672 passed, 1 failed under load, 15 ignored; see [Known flaky tests](#known-flaky-tests-not-traced)).

## Decisions that changed a document

**From the review before M0**, all in **proposed** parts:

- **Six state machines**, not five, as the architecture lists.
- **Task and Trial.** Task says what `report`, accepting and a failed merge do. Trial gained Stopped, which M14's
  check needs.
- **Driver.** Handing off is entered from Warm, since the turn ends first. "Live" is any state that is not final. A
  restart fails mid-turn drivers and ends warm ones.
- **Action** gained Carried out and Failed, so "a held action never runs before it is approved" can be stated.
- **Budget invariant.** Cost is known only after a turn, so: no turn starts once its budget is reached. The daemon,
  not a CEO turn, posts budget notices.
- **Missing tools added:** `review`, `set_budget`, `set_preview`, and the CEO's `read_log`, `read_memories` and
  `propose_change`. `form_team` is defined, and later team changes are always held.
- **Merging.** Accepting a task merges the assignee's branch into the delegator's. The CEO's report merges into
  main. This is what Promoting means.
- **The builder's tasks.** The brief and Reflect now are tasks delegated by the builder. Other messages are
  messages.
- **Handoff skip rule.** Skipping every harness that failed on the task is dropped when it would leave nothing to
  try before the three-failure limit.
- **Daemon log.** Cool-offs, machines, harnesses and credentials belong to no project and have their own log. One
  subscription covers it and every project. Transcripts have their own subscription.
- **One-off calls** for the gate's classifier and the lab's judge, with where each is charged.
- **Provider logins and TLS.** A sandboxed harness reaches its provider through the proxy with a vault reference.
  The proxy ends TLS with its own authority. Without a keychain the vault key is a file.
- **Sandbox endpoints.** A sandbox has no network; the backend maps in the proxy and the driver's tool address.
  Before M10 a sandbox was a plain worktree.
- **Layout.** `.x100/` holds the store, files and worktrees and is excluded from the project's repository. Binaries
  are `x100d`, `x100` and `x100-app`. Crate dependencies are stated.
- **Wiring.** The plan says who wires a crate into `x100-orch` and `x100d`. M5 owns the turn loop in `x100-orch`.
- **The "still missing" list** was settled into the design and removed.
- **Threshold tuning** moved from M16 to M17.

**From M3's research** (`docs/HARNESSES.md`), where it contradicted the architecture:

- **Logins.** Headless drivers take API keys only: Claude Code's isolated mode reads no subscription token and
  Codex's ChatGPT login is OAuth with refresh. Subscriptions are served by terminal drivers.
- **Background processes.** A harness kills its own on stop, so `start_process` and `stop_process` are daemon tools
  and the sandbox owns what they start.
- **Sandbox endpoints.** Neither harness takes a Unix socket for MCP or its proxy, so bubblewrap needs a loopback
  forwarder inside the sandbox.
- **Permission hooks pause the turn,** so the daemon answers a held command at once with a denial.
- **Cost.** Codex reports tokens only. Prices gained cache-write lifetimes and a long-prompt tier.
- **Warm period** follows each model's cache lifetime, not one setting.
- **Retries and compaction.** Harnesses' own retries are set low and their automatic compaction is off.
- **Codex** is driven through `codex app-server`, not `codex exec`.

**From the wiring of terminal drivers:**

- **Contract.** Harness kinds for the two terminal harnesses, a login on the harness record, the cap per login as a
  daemon setting, `Incompatible::LoginFull`, `RetireReason::Unfit` for a warm driver that no longer fits, a
  deadline routine for an agent's wait for a driver, and an event when a machine's harness list changes, with the
  harnesses passed over and why (which is how a missing login shows to a client).
- **Defaults** in `crates/x100d/src/defaults.rs`: a new project allows each terminal harness's cheapest model
  (claude-haiku-5-5, gpt-6-luna) and no headless model, since a key can only come through the vault. The CEO's
  range is Low to Medium. Budget 50 dollars at list price.
- **What a real driver may do** is one setting in `x100-orch/src/spec.rs`, now allow-all inside the sandbox.

**From the real end-to-end run:**

- **A guide at the head of every start pack** (`x100-orch/src/pack/guide.rs`), one each for the CEO, a lead and a
  worker: answer first, write the BRD before building, a small project needs no team, keep the progress note, end
  every turn with `report` or `wait`, use only ids you were given. Nothing had told a real model how x100 works;
  with it, both programs did the brief in one turn.
- **Workspace rules are told up front,** and a refused command reads as an instruction to write the files directly,
  not as an error to retry.
- **Tool schemas carry no example ids** a model could copy. "Share done" is a percentage from 0 to 100.
- **The Team tab** switches between an agent's own agents and its output, so the CEO's terminal stays reachable
  once it has leads.
- **Spend under a cent** shows as "<$0.01". The daemon prints driver warnings, the usage-window warning among them.

**From how a project begins:**

- **A project's own state is in the daemon's data directory**, under its id. The code directory holds the
  repository, specs and worktrees.
- **`chat.brief` is removed.** A builder's message is a message. `projects.create` takes an optional existing
  folder. `projects.rename` is new.

## Toolchain, checked 2026-11-11

Checked on the WSL2 development machine where the build ran.

| Assumed | Found |
|---|---|
| Rust 1.88 is enough | Zed builds GPUI on 1.98.1. The workspace pins stable 1.99.1 in `rust-toolchain.toml`. |
| GPUI is a crate | `gpui` 0.2.2 is on crates.io, last published 2025-10. Zed's repository is far ahead. S1 picked a pinned git revision. |
| bubblewrap works unprivileged | Yes, 0.6.1. `--unshare-all` runs as the user, and `--unshare-net` blocks direct egress. |
| Docker works unprivileged | Yes, Docker Desktop 29.9.2 through WSL. Podman is also installed. |
| Claude Code runs headless | 2.1.322. `-p` with `--output-format stream-json`, `--input-format stream-json` for further turns, `--mcp-config` with `--strict-mcp-config`, `--permission-prompt-tool`, `--effort`, `--model`. |
| Codex runs headless | 0.167.1. `codex exec --json`, `codex exec resume`, `codex mcp add`, and an experimental `app-server`, which M3 chose. |
| An OS keychain | None under WSL: no secret service. The vault falls back to a key file. |
| A GPU window under WSL | WSLg provides Wayland and X, and Vulkan drivers are present. S1 found the window works under X11 only. |
| Node 22 | Not needed by the build. |
