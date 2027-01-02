# x100 build status

What is built, how each part was checked, and what is next. It is for newcomers who want the state of the build and
for the session that orchestrates it. The full running log, run by run, is in `git log` for this file.

## Where the build stands

- **An agent that hands work on keeps a longer history (2027-01-01, issue 202).** Claude Code cut every agent's history
  at about 135k tokens. In all 19 benchmark builds checked, the lead's was cut before it delivered: it stood still for
  about 38 seconds, then read its own files again. A connection that starts for an agent that delegates now counts a
  window of 300k instead of 200k (`LONG_AUTOCOMPACT_WINDOW`); an agent that only builds keeps 200k. Checked by
  `x100-orch/tests/prompt_cache.rs`, and inside the real Claude Code against the fake provider by
  `x100-harness/tests/claude_terminal.rs`. In four benchmark builds with it no lead was cut before it delivered. The
  lead cost $3.59 on average against $3.82 in the four builds before, too small a difference to be sure of. The whole
  build cost $8.44 against $8.18, as the builders cost more, which may be chance. It took 20.7 minutes against 25.7, but
  the machine was less busy, so how much of that is the change is not known. Features and looks stayed level.
- **A page recording can press keys together (2026-12-30, issue 202).** `record_evidence` refused `Shift+ArrowRight`
  and `Control+a`, which cost agents another try in three of four benchmark builds. A press now takes Shift, Control,
  Alt and Meta before the key, and a key that does not exist is named with how to write one. Checked in a real
  Chromium on Linux by `x100-recorder/tests/record.rs`.
- **A part that clashed with main is settled once (2026-12-30, issue 202).** In 9 of 23 benchmark builds a part came
  back because it conflicted with main, and took 0.8 to 7.7 minutes to land. The longest had merged cleanly in one
  minute, then merged and tested again each time other work landed. The guide named "main moved" as a reason a part
  comes back, which it is not: x100 joins the work to the latest main itself. The guide no longer says so, and a part
  that comes back with a conflict is told to merge once, check once and report. Whether it saves time is not measured
  yet. Checked by `x100-orch/tests/lead_lands.rs`.
- **The guide an agent reads first is a quarter shorter, and the last part out is told so (2026-12-30, issue 202).**
  Claude Code shows the first 18,000 and the last 12,000 characters of a long result. A lead reads its guide and the
  model list together, so in four benchmark builds the end of the guide and part of the list were cut out. The guide
  now ends with the models, and a test holds the two under 18,000 characters. Also, where agents review only finished
  work, an agent whose part is the only one still out is told once, after eight minutes, that the others are in: in
  past builds the last part ran alone for 3.4 minutes on average and 12.6 at worst. Four builds with both cost $8.18
  on average against $8.63 for the four before, with 84.8 features against 85.5 and 25.7 minutes against 24.7: within
  what one build differs from the next. In two of the four the last part had come back with a conflict, which the word
  did not cover then and does now. Checked by
  `x100-orch/tests/lead_lands.rs` and `x100d/tests/handoff_restart.rs`.
- **An agent that starts a server as an ordinary command gets its turn back after two minutes (2026-12-28, issue
  217).** In 2 of 14 benchmark builds an agent sat behind `python3 -m http.server` for more than nine minutes, until
  the command's own limit. A command that runs on is now moved to the background, and the agent is still told when it
  ends. Only for Claude Code in a terminal. Checked inside the real Claude Code by
  `x100-harness/tests/claude_terminal.rs`.
- **A lead delivers a first version before it improves what works (2026-12-28, issue 202).** In ten benchmark builds
  the time from the last part to the lead's report ran from 3 to 17 minutes, and the longest were mostly spent on
  something that already worked. Where agents review only finished work, `delegate` is now refused once for a new
  part when every part is in, and a lead still at work four minutes later is told to report. Two builds with it
  took 26.5 minutes to the report on average, against 27.8 for the two before it, too few to show that this is why.
  Checked by `x100-orch/tests/lead_lands.rs` and `x100d/tests/handoff_restart.rs`.
- **A message reaches a busy Claude Code agent with its next tool result (2026-12-28, issue 202).** It used to wait
  until the agent called one of x100's own tools, which a lead testing its work may not do for many minutes. Only in
  a terminal. Checked inside the real Claude Code by `x100-harness/tests/claude_terminal.rs`.
- **An agent that keeps running a slow check is told what it costs (2026-12-28, issue 202).** In half of eight
  benchmark builds one part came in late because its agent ran its own full check again and again, or sat behind a
  web server. The guide already asked for only the case being fixed. Now x100 adds a line to the result when a script
  of 30 seconds or more is run again in the same turn, with the runs and the total. Only for Claude Code in a
  terminal. Whether it saves time is not measured yet. A command that never comes back is issue 217.
- **On a Mac, landings and git no longer freeze until some other program ends (2026-12-28).** A program that x100
  started at the same moment as a `git` command could keep that command's output open, and x100 waited for it, with
  the project's worktrees locked. In a test with programs starting all the time, 2 to 4 of 6,700 `git` commands
  waited; now none does. Checked by `x100-store/tests/git_beside_lasting_programs.rs` on macOS.
- **A small fix after delivery no longer starts a second review of everything (2026-12-27, issue 202).** In a benchmark
  build the lead fixed one line after its report, while the review ran. `land` refused it, as the lead held no task,
  so it raised one, and that got a full review of its own: 18 faults, at least six of them found by the first review
  too. The fix now goes with the review that is under way. Checked by `x100-orch/tests/lead_lands.rs`.
- **A large video plays to its end in the desktop app on a Mac (2026-12-28).** macOS gives each connection the
  listener's non-blocking mode, so the app's own video server stopped when the player's buffer was full: 0.5 MB of a
  16 MB video arrived. A request that came a moment late was dropped too. Checked by the tests in
  `x100-app/src/viewer/video.rs`.
- **A recording tells its agent the id a report needs (2026-12-27, issue 202).** `report` names evidence by its
  `evi_` id, and `record_evidence` gave back only the file's id, so an agent in a benchmark build had its report
  refused. It gives back both now. Checked by `x100-orch/tests/evidence.rs`.
- **Agents that build use the cheaper prompt cache until a project shows it needs the long one (2026-12-27, issue
  202).** x100 meant to ask for a one-hour cache only for the lead and agents that delegate, but Claude Code gives a
  subscription one hour by default, so every agent paid for it. In three measured benchmark builds that came to $0.63
  to $1.03 a build. Agents now start on five minutes. The second time one of them waits longer than that for a tool,
  the project switches to one hour for good, as each such wait writes the whole context again. Replayed over the
  record of x100's own project, which has slow builds, the rule costs $93.83 against $82.43 with one hour for all and
  $133.73 with five minutes for all. Checked by
  `x100-orch/tests/prompt_cache.rs`, `x100d/tests/handoff_restart.rs` and `x100-harness/tests/claude_terminal.rs`,
  which reads the setting inside the real Claude Code. In the first build measured with it the agents that build cost
  $4.16 up to delivery, against $5.83 in the one before.
- **A reviewer can record the work it reviews (2026-12-27, issues 214 and 212).** The guide asks a reviewer to attach
  the pictures that show a fault, and x100 refused its recordings, as the task was in review. It now takes them, keeps
  them apart from the author's evidence, and tells the reviewer to attach them to its comment. A reviewer whose review
  the builder cancels at work is retired too, where it stayed "Working" for good. Checked by
  `x100-orch/tests/final_review.rs`.
- **Finished work is delivered first and reviewed after (2026-12-27, issue 202, decided by the owner).** Where agents
  review the finished work, the builder waited for the review and its repairs, 35 minutes or more in three measured
  builds. The lead's report now delivers the work at once. The one review runs as a task of its own under it, and its
  faults come back to the lead as one list. Checked by `x100-orch/tests/final_review.rs`, `lead_lands.rs` and
  `x100d/tests/agents_review.rs`. No build has been measured with it yet.
- **A slow answer from an agent program no longer leaves an old list of models (2026-12-27, issue 208).** At its first
  start x100 waits 8 s for each program to say which models it offers. If one did not, x100 used its built-in list for
  as long as it ran. It now asks that program again in the background, up to six times over an hour and a half and for
  up to 60 s each, offers the answer without a restart, and names the program in its log. The built-in list has Opus
  5.6 and Sonnet 5.6. Checked by `x100d/tests/models_again.rs`.
- **Agents repeat one check while they fix one thing (2026-12-27, issue 202).** In a benchmark build one fix took 52
  minutes, as its agent ran a whole table of cases five times at 6 to 7 minutes each. The rule was in the guide alone,
  which one of five building agents had read. It is in the short brief now. Checked by `x100-orch/src/pack/tests.rs`,
  which holds the words. In one benchmark build with them all parts were in at 16 minutes, against 33 before, and the
  first full version came at 27.5 minutes against 37, with 87 of 91 features and looks of 32 of 50.
- **The project lead can land code (2026-12-26, issue 202, decided by the owner).** Until now each small fix needed a
  new agent, which first had to read the code. The lead now writes the core that several parts share, small fixes and
  the joints between parts, and lands them with `land`: a task, a branch and a commit each, through the same check and
  reviews as any other. Checked by `x100-orch/tests/lead_lands.rs`. In one benchmark build the lead landed six pieces of its own, and the first
  full version had 88 of 91 features and looks of 31 of 50, after 37 minutes and about $10.
- **The host key of a machine is checked under Apple's `ssh` whatever the owner's config says (2026-12-26).** Apple's
  `ssh` has `NoHostAuthenticationForProxyCommand`. With it on in the owner's config, and a `ProxyCommand` to the machine,
  x100 would have run commands on a machine with another key. x100 now turns it off for its own connections, where
  `ssh` knows it. Checked by `x100-remote/tests/pins` with the real `ssh` of macOS.
- **Agents stop at a version that does what was asked (2026-12-26, issue 202).** In a benchmark build one part was still
  being tuned after 38 minutes, long after it worked, and held up the five parts that had landed by 21. Agents are now
  told to report the first version that does all their task asks, and the lead to say in each ask what is good enough and
  to look at a part that is still at work alone. Checked by `x100-orch/src/pack/tests.rs`, which holds the words only: no
  build has been measured with them yet.
- **A comment over MCP says where to wait from (2026-12-25, issue 171).** `post` on a task told its caller to `wait`,
  which counts from the moment it is called, so an answer that came first was never seen. `post` now names the comment's
  place in the log, as it did for a message to the lead. Checked by `x100-mcp/tests/builder.rs`.
- **An agent can ask for a skill with the `x100:` prefix (2026-12-26, issue 25).** `x100:` was only for built-in
  references, so a worker that asked for `x100:build-and-verify` was refused and went on without it. It now gets the
  skill, and a refusal names the skills and references the run may use. A worker can no longer load the lead's
  `executive-summary` by name, which its list already left out. Checked by `x100-orch/tests/mcp.rs`.
- **An agent that read a message with no task retires (2026-12-25, issue 193).** It read it in a run on no task, which
  stays open for as long as the agent lives, and an agent with an open run never retired. Only a run on a task holds it
  now. Checked by `x100-orch/src/watchdog.rs`. Not measured: how many agents a real project keeps this way.
- **A command on another machine can't run twice when a second start meets its end (2026-12-25).** If a command had
  removed x100's records on that machine, and x100 started it again just as the first run ended, it could run again. A
  run now leaves a mark before it is ended, and a start looks for it. Checked by `x100-remote/tests/endings.rs`.
- **A lead no longer waits a day for an agent with no task (2026-12-25, issue 140).** An agent whose task was cancelled
  could not be reused, did what its lead then asked in a message, and went idle without the lead hearing of it. It can
  be reused once it is idle, its last text reaches the lead as its reply, and a lead that waits while only planned work
  is left under it is told after 10 minutes. Checked by `x100-orch/tests/idle_child.rs`.
- **A Claude turn that waits on background work no longer ends early (2026-12-25, issue 151).** Right after a turn
  stops with a monitor or a command still running, Claude Code reports that it is working and names that work. x100
  took this for Claude carrying on, and on a loaded machine ended the turn. It now goes on waiting. Checked by a unit
  test in `x100-harness` and by `x100-harness/tests/claude_terminal.rs` with the installed Claude Code.
- **A command on a Mac over SSH is ended after x100's own processes there fail (2026-12-26, issue 201).** macOS's `sh` is
  bash 3.2, which keeps words it could not write and puts them in front of what it reads from the next program. So a
  ticker that took over without a list never found the command, which went on. After a failed write to a full disk, a
  live process could count as gone. x100's scripts there now drop such words. The command also no longer gets an open
  file of x100's connection. Checked on macOS by `x100-remote/tests/endings.rs`, `processes.rs` and `runs.rs`.
- **The app's tests with real fonts run on macOS (2026-12-26, issue 55).** All 12 failed there, since GPUI's platform for
  macOS starts on a process's first thread only. They now take the fonts alone.
- **The benchmark's browser tests run alone in CI (2026-12-25, issue 137).** They failed now and then on pages that
  lost a request. Chrome can lose one, even to loopback, when a network interface comes or goes, as the Docker tests
  beside them make happen: 5 of 15 trial runs lost one with interfaces changing, none of 14 without. A failed scenario
  now names the requests the browser lost. Checked by `x100-bench/tests/suite.rs`. Not shown: that this caused those
  failures in CI.
- **A held request tried again adds no card (2026-12-25, issue 186).** Each retry of a request that waited for the
  builder added another card. The retry now gets the held one's answer, and the decision model is not asked again. The
  Log no longer says "Sent" for a request x100 kept back. Checked by `x100d/tests/gate.rs` and `decision.rs`. Two copies
  sent at the same moment can still add two cards when a decision model judges them.
- **A command gets only the projects it is about (2026-12-25, issue 148).** Every new client was sent the full state of
  every project, and a busy daemon stopped answering in time. A command of `x100` and a tool of `x100-mcp` now start
  with the daemon's state alone and hold the one project they are about. On a copy of 20 real projects, listing them
  went from 25.8 MB to 72 KB, and from 4.5 s or more of a development build's daemon CPU to 0.03 s or less. Checked by
  `x100d/tests/protocol.rs`. A command now gives up, with exit code 4, when the project it asks for does not come within
  `--connect-timeout`, 10 s unless given. Checked by `x100-client/tests/thread_lag.rs`. Not done: work shared between a
  client that gave up and its retry.
- **A private address waits for the builder the first time (2026-12-25).** An agent's request to a router, a file
  server, a container or a company's own server was ruled by its name alone, so a read could go through unasked. The
  gate now holds it, and an approval is remembered for that host at that address in the project. Checked by
  `x100-vault/tests/proxy.rs`, `x100-gate/tests/lookups.rs` and `x100d/tests/gate.rs`. Not checked: a VPN.
- **A lead reports before it goes over the work again (2026-12-25, issue 183).** Its instructions told it to report once
  every part had landed, and also to check every requirement itself. In a benchmark build it did the second and spent
  87 minutes on fixes before its final review. They now say that the review comes first. Checked by
  `x100-orch/src/pack/tests.rs`, which holds the words only: no build has been measured with them yet.
- **The final review runs on a model as strong as the lead's (2026-12-25, issue 172).** The review of the builder's own
  task had no tier to aim at, so the cheapest model did it. Checked by `x100-router/tests/tiers.rs`. Not checked: a run
  with a real provider.
- **A project's own variables stay inside its sandboxes (2026-12-25).** The programs that start a sandbox ran with them
  too, so one that tells the loader where to find code, such as `LD_LIBRARY_PATH`, could make them load an agent's file
  outside the sandbox, if the builder had pointed it at a folder the agent can write to. They are now set inside.
  Checked by `x100-sandbox/tests/contract.rs`, on each sandbox.
- **A woken agent keeps its task's models (2026-12-24, issue 170).** A comment on a finished task woke its agent in a
  run with no task, so no model list applied and the router took the cheapest model. The agent now keeps the list of
  the last task it worked on, unless the builder picks a model. Checked by `x100-router/tests/choice.rs`, in review and
  done. Folding one real project's log up to each of its five such wakes gave the list the builder had asked for.
- **What the security review of Seatbelt found is fixed, but for small things (2026-12-24, #57).** An agent could list
  every file name on the disk by inode number, though not read the files. Homebrew's service data and OpenSSL's keys
  were readable when a program shown whole was all of `/opt/homebrew`. A sandbox dropped just before its folder was
  removed could leave its processes running: its watcher now makes its marks again and removes them after. The marks
  folder looks missing, as other hidden paths do. Checked by `x100-sandbox/tests/seatbelt_escapes.rs` and
  `seatbelt_ending.rs`, whose new tests fail on the old code. Left: some calls still tell a hidden path from a missing
  one (see ARCHITECTURE), and one agent can hold every build slot.
- **Installing the same build again no longer restarts the daemon on macOS (2026-12-25, #146).** The daemon keeps its
  own program file open from the start and compares a new file with that, on Linux too, where it read `/proc/self/exe`.
  On macOS a file changed in place counts as replaced. Checked by `x100d/tests/upgrade.rs` and the hub's unit tests.
- **Where agents in Seatbelt stand (2026-12-24, #57).** All of `x100d` with `X100_SANDBOX=seatbelt` on macOS 27.3: 293
  of 294 pass, where it was 55 of 253 that morning. The one left is #146. Seatbelt is still not the default, and a
  security review of it as the daemon uses it is under way. A check that is given the network can't run in it (#174).
- **What a Seatbelt sandbox doesn't show looks missing (2026-12-24, #57).** A refused path said "Operation not
  permitted", so an agent could tell which files exist on the host. It now says "No such file or directory", as on
  Linux, for hidden folders too. Where a path is shown and only writing is refused, the answer stays "not permitted".
  Cargo's three lock files are refused plainly, since cargo goes on without a lock it may not open and stops at one that
  is missing. Checked by `x100-sandbox/tests/seatbelt_escapes.rs`, also with a real build in a sandbox.
- **Agents in Seatbelt use the shared browsers (2026-12-24, #57).** The daemon gives the backend the builder's
  Playwright folder, and `PLAYWRIGHT_BROWSERS_PATH` points at the sandbox's own copy of its layout. A sandbox made before
  the browsers are installed is made without them. Checked by `x100d/tests/toolchain.rs` and
  `x100-sandbox/tests/seatbelt_browser.rs`. A folder granted to a project already worked, and taking it back ends the
  open sandbox with its processes, as on Linux.
- **`/private/tmp` can't be the build slots' folder on macOS (2026-12-24, #57).** `/tmp` was refused as a link and
  `/private/tmp`, the same folder, was taken, though it is as broad. Checked by `x100d/tests/build_slots.rs`.
- **The vault's proxy refuses its own machine however it is written (2026-12-25).** It refused `127.0.0.1` and
  `localhost`, but let through other spellings of the same address, names that lead to it, and the addresses of the
  machine's network cards, so an agent's sandbox could reach servers that listen on the host. It now decides by the
  address it is about to connect to. The daemon's own calls, as to a Homebox on this machine, go on as before. Checked
  by `x100-vault/src/proxy/own_machine.rs`, `x100-vault/tests/proxy.rs` and `daemon_call.rs`.
- **Claude Code runs in the macOS sandbox through a real daemon (2026-12-24, #57).** It could not set its terminal's
  modes, so its connection never started. The profile now allows that for a terminal that is open already, and opening
  another one stays refused. Checked by `x100d/tests/claude_token.rs` with `X100_SANDBOX=seatbelt`, where it runs on a
  token that its agent never holds, against a stand-in for the provider. Not checked: a real token.
- **A program in Seatbelt can lower its own priority (2026-12-24, #57).** The profile allows `system-sched` for a
  process's own self only, so `nice` and `taskpolicy -b` work and the cargo shim runs builds. Raising it again, a
  command's own child, a process outside, its group and the user's processes are still refused. Checked by
  `x100-sandbox/tests/seatbelt_escapes.rs`, which fails with the rule removed and with it widened to every process.
  With `X100_SANDBOX=seatbelt` the
  dogfood test's worker now builds and tests inside. The test still fails on three probes written for Linux: the host
  name is not `x100`, there is no `/proc/net/dev`, and `$HOME/.cargo` cannot be listed. Not checked: Linux.
- **A Seatbelt sandbox can take a build slot (2026-12-24, #57).** The builds folder reaches a sandbox read-only, and the
  helper's `lock` opened its slot for writing, so in Seatbelt every build and every check failed with exit 125. It
  now opens an existing file read-only, as `flock(1)` does, and makes the file only when it is missing. Checked by
  the helper's unit tests, and in Seatbelt by hand: the slot is taken, a second exclusive lock is refused, and a new file in
  that folder is still refused. The profile then refused `system-sched`, so `taskpolicy -b` exited 70 without running
  cargo; the entry above allows it for a program's own self. The daemon tests set the build memory floor to 0, as they do the other floors, so a busy machine does not hold
  them. Not checked: Linux.
- **A Seatbelt check sees only what x100 shows of ~/.cargo (2026-12-24, #57).** `ls ~/.cargo` is refused in Seatbelt
  by design: the sandbox shows `bin`, `git`, `registry` and `.rustup` one by one and cannot make a folder that lists
  only some of them, as bubblewrap does. Cargo itself reads its registry there: a build of a project that depends on a
  cached crate worked in a Seatbelt sandbox, checked by hand. No rule was added and `~/.cargo` is not shown. The
  daemon_socket test now expects the listing of `~/.cargo` and of the preview's slots folder to name the files on Linux
  and to be refused on macOS, and the check's and the agent's listing of the builds folder
  to be `bin slot0 slot1` there, which is shown whole. The test's probe skips `/System`, which its `find /` did not finish
  walking in Seatbelt (over 10 minutes). With `X100_SANDBOX=seatbelt` and the priority rule from main the test passes on
  macOS, and it reaches every assertion: the probes of the check, the agent and the preview, the preview's build running
  real cargo (`REAL-CARGO build`) without waiting for a slot, the third slot the daemon made, and the checks past it that
  `SAW-PLANTED` and `SLOT-WRITTEN` are absent and nothing was planted in the builder's home. Before the rule landed the
  test stopped at the preview's `REAL-CARGO build`, on `nice: setpriority: Operation not permitted`. Not checked: Linux.
- **Agents in Seatbelt are given the addresses that work inside (2026-12-24, #57).** `Expose` returns the address to
  use, and Claude's hooks, the tool server, the proxy's variables, processes and previews take the one the sandbox
  gives. A server gets its port in `PORT`, and the reply, the event and the preview name that port. No rule was added
  to the profile. With `X100_SANDBOX=seatbelt`, 52 of the 62 x100d tests that run in a sandbox pass, among them
  `decision`, `gate`, `vault` and `expose`. Of the 10 that fail, none is about an address: the `check_contained`
  probes read `/proc/net/dev`, and the rest fail on file access, the toolchain or an upgrade. Not checked: Linux,
  where `addresses_inside_are_the_hosts_own` and the `expose` test's port of 8000 are to show nothing changed.
- **Seatbelt shows the paths agents need where they are (2026-12-24, #57).** `Backend::placing` says whether a path
  from elsewhere is bound (bubblewrap, containers) or shown in place (`Seatbelt`), and every caller asks it. On
  Seatbelt, skill assets and the helper are shown read-only at their real folders, this run's orchestration folder
  read-write at its real path, and Git's private store takes the in-place layout. `load_skill` and the skill list print
  the real asset path, and the helper reads its folder from `X100_ORCHESTRATION`. No rule was added to the profile. No
  Claude login file is shown on macOS, and the daemon tests that need one say so and are skipped there. Another
  harness's login is still bound, so Seatbelt refuses its sandbox with an error that names the login. Checked on macOS
  by `x100-sandbox/tests/skill_assets.rs` and `x100-orchestrate/tests/sandbox.rs` in Seatbelt, which also show that
  another run's folder, another project's and the folders around the assets cannot be read, nor their
  metadata. The tests fail when `Seatbelt` answers `Placing::Bound`, and when the ancestors' metadata rule takes a
  whole subpath. On Linux the PC ran
  `x100-orchestrate`, `x100-skills`, `skill_assets`, `contract`, `x100-orch`, and `x100d` `skills`, `sandbox` and
  `daemon_socket` through bubblewrap.
- **The first project from elsewhere is shown in the app (2026-12-24, issue 136).** An app opened with no project shows
  the source picker. When a project was then made by another client, the picker stayed over it and took every click on
  the sidebar. That also made a test of the spinners fail now and then. Checked by `x100-app/tests/window.rs`.
- **A daemon that could make no sandbox tries again (2026-12-24, issue 158).** The check ran once, at start. When it
  failed on a busy machine, the daemon had no agents until it was restarted, and a rescan kept the old answer. Now a
  rescan checks again, and the daemon does by itself. Checked by `x100d/tests/sandbox_recheck.rs` in bubblewrap.
- **The installer waits longer for a daemon that is starting (2026-12-24, issue 144).** On a busy machine a good build was
  put back, because the time its daemon took to start counted as silence. Starting now has its own limit, five times as
  long. The daemon also opens its socket only once it can answer. Checked by `x100d/tests/upgrade.rs`, whose installer
  tests also allow 10 seconds of silence instead of 3, since one write to a busy disk can take longer than that.
- **New projects have agents review the finished work (2026-12-24, issue 132).** The daemon stores that choice with a
  project when it makes one, so a project from before keeps what it had. Checked by `x100d/tests/agents_review.rs`,
  which no longer sets it, and by the settings tests of the app, the terminal interface and the MCP server.
- **Ending a Seatbelt sandbox touches only its own processes (2026-12-24, #57).** With the sandbox's folder removed in
  the middle of an ending, programs of the Mac itself were taken for members and paused. The ending now fails instead,
  and resumes what it paused and did not end. Checked by the unit tests in `x100-sandbox/src/marks.rs`, and by 300
  endings with the canary removed at different moments, none of which paused anything.
- **Homebrew's Node starts in the macOS sandbox (2026-12-24, issue 150).** The profile hides Homebrew's `etc` but for
  what programs need of it. Those exceptions never applied, since macOS puts a rule for one operation above a rule for
  the whole family. They do now, and OpenSSL's folder for keys stays hidden. Checked by
  `x100-sandbox/tests/seatbelt_escapes.rs` and by all of the crate's tests with Homebrew's Node first on the `PATH`.
- **On macOS the daemon can be told to run agents in Seatbelt (2026-12-24, #57).** `--sandbox seatbelt` or
  `X100_SANDBOX=seatbelt` chooses it. It is not the default, and most of what an agent needs from a real daemon does not
  work in it yet: skill folders and the orchestration folder are shown from another place, which Seatbelt can't do. At
  start the daemon ends what a crashed one left running, checked by `x100d/tests/seatbelt_leftovers.rs`.
- **Agents no longer get the files `x100d` was started with (2026-12-24, issue 141).** A file left open by whatever
  started the daemon was open in every agent too, sandboxed or not. The daemon now marks them at start to close in what
  it starts. Checked by `x100d/tests/inherited_files.rs` on Linux in bubblewrap and on macOS without a sandbox, where the
  test fails without the fix. Not checked: containers.
- **A read-only shared folder stays in place under a writable one (2026-12-24, issue 130).** With a folder shared for
  writing and another two or more levels below it shared read-only, an agent could rename a folder between them and put
  its own files where the read-only ones belong. Those folders are now mounted on themselves. Checked on Linux by
  `x100-sandbox/tests/contract.rs` in bubblewrap and in Docker, where the test fails without the fix. Not checked: macOS.
- **Build slots, the build lock and the memory floor on macOS (2026-12-23, issue 88).** The cargo shim used the
  `flock` program and `/proc/meminfo`, which macOS lacks, so there it took no slot, held no lock and never waited.
  Where `flock` is missing it now uses the sandbox's helper: `x100d-sandbox lock` takes the same `flock(2)` locks and
  `x100d-sandbox memory` prints memory as `x100_sandbox::memory::memory` reads it, which the daemon's room now shares.
  A failing slot test kills the process groups it started. Checked on macOS by the seven x100d `contain::slot_tests`,
  each of the four that take a lock or wait for memory failing when its part of the fix is taken out. Not checked
  here: Linux, and the shim inside a Seatbelt sandbox through the daemon.
- **A browser for agents on macOS (2026-12-23, #57 step 6).** The headless Chromium runs in the agent's own Seatbelt
  sandbox, and Playwright is used as it is. A small library of x100's (`x100-seatbelt/ports/ports.c`), loaded into the
  browser, passes Chromium's rendezvous port from parent to child without `launchd`; it replaced a second sandbox with
  its own line to `launchd`. Checked by `x100-sandbox/tests/seatbelt_browser.rs`: fourteen uses of Playwright 1.64.1 and
  its own test runner with four browsers at once, the end of the browser with its stand-in and with the sandbox, no
  reach to `launchd` from a sandbox with a browser, and no reach to another sandbox's rendezvous port. The seatbelt unit
  test `the_profile_alone_refuses_launchd_with_the_bootstrap_port_kept` shows the profile refuses `launchd` without the
  launcher's help. Not checked: a run through the daemon, which can't choose Seatbelt yet and must set
  `PLAYWRIGHT_BROWSERS_PATH` to `Sandbox::browsers` when it can, other browsers, and Linux.
- **The phone's waiting list tells the whole story (2026-12-31).** A merge opened from a thread shows its entry, where
  it used to say that it was not waiting any more. A held action shows how risky it was rated, as `waiting.list` now
  sends it. The texts of a held call are no longer cut short or left out: messages, comments, asks, reasons,
  summaries and each changed project setting. The desktop app, the terminal interface and the phone show them up to
  their own limits, and say so when a text is longer. MCP gives them in `inbox`, `wait` and the answer of `decide`. A
  new kind of call does not compile until it says what it shows. An item of a linked computer that is not connected
  says "Offline". A phone that a linked computer does not know yet tries by itself at most four times a minute: the
  fifth refusal in a minute made that computer's gateway turn the phone's address away for a minute, seen with the
  app's own code against a real `x100d`. Checked by `mobile/tests/unit/waiting.test.ts`, `computers.test.ts` and
  `link.test.ts`, and by `x100-client/tests/stack.rs`, `x100-mcp/src/view.rs` and `x100d/tests/gateway.rs`. Not
  checked: a phone, a real model, and iOS. A delegation does not show the models and the size asked for. A network
  request's path is kept to 200 characters when it is recorded, so a longer one still ends in "…" everywhere.
- **Revoking a phone says where it may still get in (2026-12-31).** The linked computers were left to find out by
  themselves, and nothing said so when one could not be reached. Now each is told at once, and `x100 devices revoke`
  names those that did not confirm. A phone is revoked by its key, whatever id another computer knows it by, and the
  revocation reaches every computer along the links. Checked by `x100d/tests/computers.rs` with up to three daemons on
  one Mac. Not checked: computers that are really apart, and a real phone.
- **Messages between projects pass the gate and cannot imitate the builder (2026-12-31).** A message to an agent of
  another project went out without approval even where the builder decides everything, its text could be laid out as a
  message from the builder, and its limits were kept only by the sending side. Now it is held like any tool call, shown
  to its reader with every line quoted, and refused by the receiver when it is too long or one too many. Checked by
  `x100d/tests/computers.rs` with two linked daemons on one Mac, where the builder denies one message and approves the
  next, and by unit tests of the quoting and the names. Not checked: two real computers, and how a real model takes
  quoted text.
- **Computers are linked, and their agents write to each other (2026-12-28).** `x100 computers link` links two daemons
  with a one-time code. A phone paired with one signs in to both, lists their projects and waiting items together,
  and makes a project on either. An agent finds agents of other projects with `other_agents` and writes to them with
  `message` (see ARCHITECTURE, "Several machines"). Checked by `x100d/tests/computers.rs`, where two daemons on one
  machine link over the loopback address: an agent of one asks an agent of the other and is answered, a phone is
  shared and revoked on both, and a link ends while one is off; by `x100-tui/tests/gateway.rs`; by
  `mobile/tests/unit/computers.test.ts`; and by eye in the web preview with a second, invented computer. Not checked:
  two real computers, a Mac, a real model, this version on a phone, and iOS. Not built: other computers' projects in
  the desktop app and the terminal interface.
- **A question that arrives while the builder types does not take the answer (2026-12-28).** In the phone app a draft
  keeps what it was started for. A question that opens meanwhile is shown with "Answer it", and an answer to one that
  was settled elsewhere goes as a new message and says so. Checked by `mobile/tests/unit/lead.test.ts` and by eye in
  the web preview. Not checked: a real phone.
- **A phone sends photos to the lead (2026-12-28).** The composer takes photos from the library or the camera, up to
  eight with a message, draws each again as a JPEG of at most 4 megapixels and sends it in parts with the new
  `files.upload_image_part`. The chat shows them, read back with `files.read`, which gives a phone images only. Checked
  by `x100d/tests/gateway.rs`, where the fake lead reads a photo that a phone sent in parts and a file that only calls
  itself an image is refused both ways, by the unit tests of `gateway/image.rs`, by `mobile/tests/unit/photos.test.ts`,
  by eye in the web preview, and by the app's own code against a real `x100d` with the fake harness, which took a 3 MB
  image whole and gave it back. Not checked: a phone's own camera and photo library, a real model, and iOS.
- **The phone app covers a whole project, and creates one (2026-12-28).** It was redrawn in the desktop app's colours
  and type, dark and light. New screens: the project list with search, state and the last message; a new project by
  name or from a repository; the lead's chat by conversation, with its work folded into it, the model and effort
  picker and Stop; tasks and one task with its comments, changes and settings; agents and each one's thread, live;
  commits; the changed lines of a commit or a merge, with a comment on a line; specs; usage; and settings. It shows
  the last known projects while it connects. Notifications are off until they are turned on, and then Android runs a
  check about every 15 minutes while the app is closed, over the same connection as the app and through no push
  service. The daemon gained `tasks.list` and `chat.overview` and a last message in `projects.list`; a phone may now
  read `merges.diff` and call `projects.create`, though not for a folder on the machine or with settings. Checked by
  `x100d/tests/gateway.rs` and `methods.rs`, by `x100-client`'s tests of `overview.rs` and `models.rs`, by
  `mobile/tests/unit`, by eye in the web preview against a stand-in daemon, dark and light and at the large text
  size, and by the app's own code against a real `x100d` with the fake harness on this machine: it created a project,
  read the chat, tasks and agents, commented on a line of a merge and approved it, and the merge landed. A phone's
  `merges.diff` names a credential file and withholds its lines, which `gateway.rs` checks. Not checked: this version
  on a phone, notifications, the keyboard and haptics, a repository cloned from the phone, a real model, and iOS.
- **The phone app settles what waits for the builder (2026-12-27).** "Waiting on you" lists what waits in every
  project, from the new `waiting.list`, which words it with `x100-client` as the other clients do. A tap opens one:
  approve or deny a held action, approve a merge or send it back with a note, run a check again, resume a project, or
  open the chat for a question. A usage limit, a stopped agent and the like are listed and settled on the desktop. The
  phone offers no approval of a request for a path, which the gateway refuses anyway, or of an action too long to show
  whole. It showed how much a merge changes and the agent's report, and not yet the changed lines. Checked by
  `x100d/tests/gateway.rs` and `review.rs`, by `mobile/tests/unit/waiting.test.ts`, by eye in the web preview, and by
  the app's own code against a real `x100d` with the fake harness over Tailscale Funnel: it denied and approved a held
  action, sent a merge back and approved it, and the merge landed. Not checked: this version on a phone, a real model,
  and iOS.
- **The phone app opens a project's lead chat (2026-12-27).** A tap on a project shows its lead thread, follows it
  through `threads.subscribe`, sends with `chat.send`, and answers a question by its options or in words. Text in the
  chat has headings, lists, bold and code. The daemon did not change. The chat then showed every conversation of the project
  in one list, since a lead thread's rows do not say which one they belong to. A message went to the first
  conversation, or to the question it answers. Checked by the app's unit tests, by the app's own code against a real
  `x100d` with the fake harness over Tailscale Funnel, and by eye in the web preview. A Pixel 8 Pro paired with that
  daemon and listed its project with the version before this one. Not checked: this version on a phone, the keyboard
  over the message field, a real model, and iOS.
- **A gateway for paired phones (2026-12-23).** The daemon serves JSON-RPC over WebSocket and TLS to phones with a
  paired P-256 key, off until `x100 gateway on` (see ARCHITECTURE, "Gateway"). `x100 gateway`, `x100 pair` and
  `x100 devices` manage it. Checked by `x100d/tests/gateway.rs`, `x100-tui/tests/gateway.rs` and the stored-log
  fixture `gateway`. The mobile app's own `GatewayClient`, through its Node dialer, paired with a real `x100d`,
  signed in, listed projects and was refused after revocation, on loopback under Linux. After a sign-in
  was tied to the gateway's certificate it paired, signed in and listed projects again, and a signature of the bare
  challenge was refused. The app is in `mobile/`. Not checked: a physical phone, a LAN or VPN address, WSL2 port
  forwarding, and macOS.
- **Claude Code runs on a token its agents never hold (2026-12-23, #57 step 5).** A third kind of account beside a login
  directory and an API key: the builder pastes what `claude setup-token` prints, and the proxy puts it in the agent's
  requests in place of a reference. In a sandbox on macOS it is the only way to run Claude Code on a subscription, since
  the login is in the Keychain. A new stored shape, `HarnessAuth::Token`, with the stored-log fixture `accounts`. Checked
  by `x100d/tests/claude_token.rs`, which runs the installed Claude Code through the daemon's proxy: the provider sees
  the token, a command the agent runs finds neither it nor the reference in its environment, no file in the test's folder holds the token, and after a 401
  a replaced token is used. Not checked: a real token, how its usage limits show, and Claude Code in the Seatbelt
  sandbox through the daemon, which cannot choose that sandbox yet.
- **The phone app moved in as `mobile/` (2026-12-23, #43).** The app's repository came in by a real merge with its
  history, after a scan of every object in it found no credential. `scripts/check-scope.sh` says which checks a change
  needs: one only under `mobile/` runs the app's install, type check and tests and no cargo step. Checked by
  `scripts/check-scope-test.sh`, which CI runs. Not checked: the new CI jobs on GitHub, a run on a phone from the new
  folder, and macOS. x100's own merge check has no git history, so it runs the Rust checks and not the app's.
- **Claude connections compact within a long turn (2026-12-20).** `CLAUDE_CODE_AUTO_COMPACT_WINDOW` is 200,000 for both
  Claude harnesses (`x100-harness` `AUTOCOMPACT_WINDOW`), so a turn compacts near 150k tokens on models with a larger
  window too. Checked by `claude_in_a_terminal_compacts_within_a_long_turn`, which runs the installed Claude Code
  against the fake provider and fails without the setting. Estimated from the logs of five benchmark builds, not
  measured: 18% to 47% fewer tokens. Not checked: what a worker forgets when it compacts, Codex and Antigravity, which
  keep their own limits, and macOS.
- **A final review of work built in parts (2026-12-20).** When the work below the builder's task was done in two or
  more parts, at any depth, the lead's completed report opens a Review run for the whole before the task is done
  (`ProjectState::wants_final_review`, `x100-orch` `tools/work.rs`). The reviewer first looks at pictures of each state
  and comments on what is in each. Only then does x100 ask it to use the product, repeat each fault and give its
  verdict, and a verdict before the comment is refused. It accepts the work or sends every fault back in one note. The lead
  delegates the repairs and reports again. Two reports at most get a final review. A silent reviewer is replaced once,
  and then the builder decides on the "cannot see" card. The builder's chat and the tools that read it show the lead's
  report only once the task is done. The reviewer works on the reported commit with main merged in. Every second-round
  reviewer, of a part or of the whole, is now shown what the last one asked for; before, that note was dropped when
  the work was reported again. Two new optional fields on `TaskRecord`, `last_note` and `verdict_by`, and no new
  stored event. Checked by `x100-orch/tests/final_review.rs` on the fake harness: accepted, sent back and repaired,
  sent back twice, one part only, parts below one team lead, a task handed on whole, a reviewer silent once and for
  good, and the builder deciding first. Tried by hand first: two Sonnet agents given an early form of the same brief
  on two finished apps, where one headline finding did not happen again, which is why each fault is repeated first.
  Not checked yet: a real project, macOS, and a final reviewer that stays busy and never ends, which nothing notices.
- **Code Mode (experimental) setting (2026-12-19).** A project setting `code_mode`, off, in Settings (app and terminal
  interface) and MCP `change_setting`; a project stored without it reads off (a stored shape: `Settings.code_mode` and
  `SettingChange::CodeMode`, in every scenario of the new stored-log fixture `code-mode`). Claude terminal connections
  built while it is on start with `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1` and the consent keys in their home, on every
  start and resume; the harness's tested version is now 2.1.353. The harness charges no synthetic row, shows the calls
  a script makes without waiting on the session file, and shows a `REPL` result as what the script returned. The
  fixture `claude-2.1.353-code-mode` is one real session (two turns and a resume) on the builder's own login, as the
  fake provider cannot record it: Claude Code starts without Code Mode behind `ANTHROPIC_BASE_URL`. The replay tests in
  `code_mode_tests.rs`, the scripted ones in `order_tests.rs` and `x100-orch/tests/code_mode.rs` fail without the change;
  `tests/real_logins.rs` has an ignored test that records the shape again (it spends the subscription). Not
  checked: the consent screen's self-restart inside x100 (probed by hand: the parent process stays alive while its child
  runs, so nothing in the harness changes), a script held by `AskDaemon` permissions with a real Claude Code, and macOS.
- **Pausing a project frees its warm connections (2026-12-19).** A paused project's warm connections held login slots
  while other projects queued on "the login is full". The project loop (`x100-orch/src/project/control.rs`,
  `release_paused`) now ends each warm connection of a paused project with `SlotNeeded`, after every event, so a
  connection that goes warm in a pause goes at once and a running turn ends first. No new stored shape. Checked by
  `x100-orch/tests/paused_slots.rs` on the fake harness and fake clock with a login of one slot, which fail without
  the fix: another project's first turn starts at once; a running turn is not cut short, a queued project waits for it
  and starts when it ends; pause and resume quickly leave one slot counted once; a restart with the project paused
  starts no connection.
- **Usage by tool (2026-12-19).** Usage shows where an agent's input goes by tool. `x100_core::tool_usage` derives it on
  read from the stored run threads: per call the tool, the shell command's real program (past `cd`, assignments,
  wrappers, `bash -c`, quotes and heredocs) and whether `head` or `tail` follows a pipe, the estimated size of the
  input and result, and the later requests that carried the result until a compaction or a connection that did not
  resume; a subagent's thread is its own context. One new stored row kind, `model_request`, written by the Codex
  adapter before the first item of each model response, says which commands share a request (a Codex command is one
  row, call and result together, so item order cannot); the fake harness has a `request` script step, and
  `x100d/tests/questions.rs` writes the row into the stored-log fixture `crates/x100-store/tests/stored_logs/`.
  Codex's display-only `read_file` rows for read-only commands are not calls. The daemon answers `usage.tools`
  (PROTOCOL.md), the app's Usage tab has sortable tables by tool and by program and the top 20 calls, each opening
  its thread at the call with the group holding it unfolded (`Session::call_jump`, read by the thread pane), an
  agent's thread header has the same for that agent, the terminal interface lists them under Usage, and the builder's
  MCP `usage` tool takes `by_tool` and `agent`. Checked by `x100-harness/src/tool_usage_tests.rs`, which replays a
  recording of the real `codex app-server` 0.177.4 (a read command, two commands of one response, a non-ASCII
  result, a compaction; `tests/fixtures/codex-0.177.4-tool-usage`, made by `tests/record_codex_usage.rs` against the
  fake provider) and the recorded Claude 2.1.333 subagent stream through the adapters into stored rows and asserts
  the exact numbers; by `x100-core/tests/tool_usage.rs` on thread rows (a compaction, a subagent, a call with no
  result, an empty and a cut result, a resumed and a fresh connection, no usage rows, the Codex read and parallel
  cases); the parser's own tests; `x100d/tests/threads.rs` (paging past 500 rows); `x100-mcp/tests/builder.rs`; and
  the screenshots `tool-usage-*.png` from `capture-tool-usage.sh` (a top call opened from the Usage tab and from an
  agent's panel, each looked at). Sizes are estimates (no transcript counts one result). A Claude or Antigravity
  connection stores no `model_request` row, so its requests are read from item order, which counts a call launched
  after an earlier call of the same message was answered (parallel subagent launches) as a request of its own: the
  recorded Claude stream shows it. The link scrolls to the group holding the call, not to the line within it.
  Unverified on macOS.
- **The lead answers each owner message in the chat (2026-12-18).** A project lead turn that ends in `wait` after a
  message or a card answer it has not replied to now counts as unanswered, also while it holds work: it gets the
  `Unanswered` reminder first, and only a lead that still does not answer brings the "ended its turns without
  answering" notice. A progress note and a `wait` are no answer; a card, a reply or a `report` to the builder is. The
  daemon holds the lead to it (`x100-orch/src/turns.rs`), and the lead's guide and the reminder say the same. Tests
  in `x100-orch/tests/unanswered.rs` cover a card answer followed by a bare `wait` (fails without the change), a card
  answer that is replied to, a message answered by a card, two messages and one reply, a turn ending in `report`,
  and a `wait` with nothing to answer. Scripts in `waits.rs` and `mcp.rs` whose lead waited without a word now write
  a line first. No stored shape and no protocol change. Unverified on macOS.
- **Chat cards and idle waiting (2026-12-18).** A lead parked in `wait` shows "Idle, waiting for your answer" or "Idle,
  waiting for updates" with no timer and no shimmer, in the app (and `Group::running` no longer counts it in the
  terminal interface). The composer has one switch, "New message" and "Answer ...", that works with an empty box
  too, and a digit is text in a new message. Tests in `x100-app/tests/questions.rs` and `x100-client`'s
  `thread_view/tests.rs` fail without these. The owner's stuck card is not an app bug as far as the lead's
  inbox shows. The card (msg_01MA5QSKQKQ7Y2DGB5QXCH5X5D, asked 23:29:02) was answered by
  msg_01MA5QWJJ2J84EZR94T40S533S at 23:30:39 with `in_reply_to` set, from MCP, so the fold closes it, and the lead
  asked no second card. The screenshot's timer reads "1m", which is 60 to 119 seconds after the turn began at 23:28:30,
  so it was taken before the answer, while the card was open and the lead sat in a blocked `wait`: the
  "Waiting for updates" row with a timer made that look stuck, which the idle row now fixes. The screenshot has no
  timestamp and the stored log was not readable from the worker, so this is inferred, not read. Tests that pass on
  main as well show the app clears every card part after an answer from the app (option or text), from another
  client, and one recorded while the app was disconnected. No stored shape and
  no protocol change. Unverified on macOS.
- **Waiting on background work, and the daemon's own commits (2026-12-17).** A Claude Code turn that ends while a
  Bash call with `run_in_background` or a `Monitor` with a timeout still runs is not counted as a turn without
  progress: the connection keeps the turn until Claude Code's `Stop` hook lists none of them running in
  `background_tasks`. A persistent monitor holds no turn. Since 2026-12-20 the agent is first asked, once per stop, to
  stop what never ends by itself, such as a web server. A pending `ScheduleWakeup` holds the turn the same way until
  its time plus 60 s, and a stop after the wake has fired ends it at once. When the
  daemon reports a task failed for its agent, it commits the agent's work to the task's branch before the review
  opens, and a failed report its review accepts lands under the task's title without the failure as its body.
  The daemon's commits leave out Claude Code's runtime files, such as `.claude/scheduled_tasks.lock`. No
  stored shape and no protocol change. Each has a test that fails without it. Codex has no background work of
  this kind, so it is unchanged. Unverified on macOS.
- **Told of a restart (2026-12-17).** When the daemon restarts or moves onto a new build, the next start of an
  agent whose connection it ended says that every process it had started stopped: background commands, checks
  and `start_process` processes. One cut off mid-turn, such as a Claude Code turn kept open by a background
  command, is woken by what it held. One whose `start_process` processes ended, on a graceful stop or after a
  crash, is woken by an inbox notice even while it waits on its inbox. Before, a waiting agent slept until
  something else reached it, so a check it had started was lost without a word. An agent with nothing running
  is not woken. Tests in `x100-orch/tests/waits.rs` (restart and crash) and `one_slot_tasks.rs` (mid-turn) fail
  without the change.
- **Installing itself after a merge (2026-12-17).** `scripts/install.py` replaces `scripts/install-windows.sh`. It
  builds a commit, saves the installed programs and a copy of the data, tries the new daemon on that copy with no
  network, swaps the programs, waits for the daemon to move onto them between turns, and puts the earlier programs
  back if the new ones do not come up. It never changes the data. The project lead is now told when an after-merge
  command fails (`InboxItem::AfterMergeFailed`, a new stored shape), with the end of its output.
  `scripts/check.sh` is the check for x100's own project, and `scripts/host-only.filter` names the tests a sandbox
  cannot run. `docs/DOGFOOD.md` describes the whole loop. Also in this change: dropdowns in Settings work from the
  keyboard, a subagent with no recorded end reads as ended once its run is not live, accounts without a label are
  told apart by their login folder, and a restored subagent tab shows its own state.
  - Eight tests drive the installer against a real daemon: a normal install and going back, a build that does not
    start, one that fails on the copy, one that drops a recording from it, an earlier build that cannot read the
    data of now, an interrupted install, a hung daemon, and a first install.
  - Two independent read-only reviews of the installer found nineteen points. Not changed: the trial sees `/etc` and
    `/usr` read-only, without a network, and thread items are compared by id, not by content.
  - The trial step opened a backup of five real projects and kept every row of them.
  - On Linux under WSL2 the full run on the final code passed 2,565 tests with no failures and no prerequisite skips,
    with the build, Clippy, formatting and doc tests. `scripts/test.sh host` passed its 70 tests.
  - A scripted agent changed a clone of this repository inside x100. `scripts/check.sh` ran in the project's
    bubblewrap sandbox, passed 2,495 tests in 15 minutes, and the change landed on the clone's main. The first
    check of that trial failed on one app test that read a thread before its rows had loaded, which is fixed.
  - Not run yet: the Windows half of the installer, and the loop from a request to an installed build with real
    agents. Unverified on macOS, where the installer refuses to run.
- **One icon for an agent or a task, details on a click (2026-12-17).** A run's header and its tab show the
  provider's logo with a status badge. Account, model, effort and state open from that icon. A task's header
  shows one icon for the task and its status, a link to the task above it or to All tasks, and its child tasks
  folded into one row with a count. A recording's kind and environment open from a "..." button. Log times fit
  on one line. Homebox, GitHub and GitLab are one dropdown each in Settings. No stored event and no protocol
  change. Seen in a scripted X11 project: all of these except a real provider's logo in a header. On Linux under
  WSL2 the full run passed 2,552 tests with no failures and no prerequisite skips, and the build, Clippy,
  formatting and doc tests passed. Installed on WSL and Windows on 2026-12-17. Unverified on macOS.
- **Usage in tokens, and links in threads (2026-12-17).** Both clients show usage in tokens only. A project at
  its limit shows one card with "Allow as much again". A task's runs use the chat's agent card. Commit ids,
  skill names and event numbers in messages and comments are links, and an author's name opens that agent's
  thread. `git.find_commits` is new in the protocol; no stored event changed. Seen in a scripted X11 project:
  the Usage tab, the limit card, the run card, the links, and a skill, an event and a commit opened from a
  message. The author link is checked by a test only and the terminal was not looked at by eye. An independent
  read-only review found ten points; eight were fixed. Kept as they are: daemon notices already stored with dollar
  amounts, and a link to a commit whose branch was deleted later, which opens to "not found". On Linux under WSL2
  the full run passed 2,549 of 2,550 tests with no prerequisite skips. The other test expected the old budget
  wording; it was corrected and passed with the rest of its file. Build, Clippy, formatting and doc tests passed. Not
  installed. Unverified on Windows and macOS.
- **Command counts in threads (2026-12-16).** "Ran N commands" counts what the agent ran, each once.
  x100's own merge of a branch was counted as a command when its row had reached the thread, so the
  terminal restart test saw two or three by timing. The outcomes of two like calls were counted
  beside the calls. On Linux under WSL2 the terminal restart test passed six times in a row, the
  full run passed 2,543 tests with no failures and no prerequisite skips, and the build, Clippy,
  formatting and doc tests passed. Not installed. Unverified on Windows and macOS.
- **Message controls and collapsed edits (2026-12-16).** Hover controls follow the sender and
  builder messages have no Fork button. Closing a command summary hides its changed files and
  patches. Both regressions reproduced before the fixes. All 44 focused desktop tests passed on
  Linux under WSL2, along with the workspace build, Clippy, formatting and doc tests.
  The full run passed 2,540 tests with two failures and no prerequisite skips. The long
  crash-recovery test ran on disk when the temporary build cache left too little room on tmpfs.
  All 36 lead-message tests passed after restoring that space. The terminal restart test
  failed twice waiting for three commands in the Migrations thread, which showed two.
  The desktop changes are unverified on Windows and macOS.
- **Desktop Usage and Settings (2026-12-16).** Usage shows project and per-agent tokens.
  Ask me about moved to the project model picker. Integrations includes model accounts,
  Sandboxes includes both scopes, and Review preserves the hidden check directory.
  Existing limits and commands still apply. In a scripted X11 project, 37.8k input and 8.1k
  output showed as 45.9k tokens. Changing the approval level in the picker worked.
  On Linux under WSL2 the locked workspace build, formatting, Clippy and the cached-token
  test passed. Of 91 targeted integration tests, 90 passed on the first run. A daemon
  deletion test still saw the project in the client's state. All 11 daemon integration tests
  passed on rerun with no prerequisite skips. These changes are unverified on Windows and macOS.
- **0.1.0 and continuing existing projects (2026-12-16).** From this version onward the daemon
  must keep existing histories usable on upgrade. This supersedes the December 5 reset policy.
  Seven unchanged histories from dfbbafcd3 now live under 0.1.0 with both SQLite schemas.
  The tests opened each twice, checked the recorded facts, then continued one with new daemon
  and project events, reopened it and saved and restored the result. All passed on Linux under WSL2.
- **Working in threads (2026-12-16).** One live row shows the command count, current action and
  timer. Expansions stay anchored and flat. Worker panes keep access to their own subagents.
  The project spinner disappears at idle. Model changes wait for the next turn and name both
  models when the switch happens. Chat reports read as messages with Preview and task links.
  The agent log omits successful routine provider traffic. Lightbox images center at each zoom.
  X11 checks with scripted projects covered middle-button scrolling, the chat scrollbar, the
  spinner and live row, and the timeline spanning child tasks.
  The locked build, formatting and workspace Clippy passed. The earlier full suite checked
  2,527 passes with no prerequisite skips and passed doc tests. Later changes had targeted
  reruns. A budget card test passed on rerun and in the card suite. A long crash-recovery
  case failed on disk and passed with all 36 lead-message tests on the usual tmpfs.
  A scripted handoff delivered the follow-up once after a running command. The centering
  test failed before the fix and passed afterward. These changes are unverified on Windows and macOS.

- **Threads, activity and task posts (2026-12-16).** Right-click a project or thread to manage it.
  Fork beside Copy starts a conversation at that message. Thread titles, active subagents and
  the current command appear in the desktop. Tasks opens with all statuses and offers Kanban.
  Pasted images stay with their draft. A task comment can carry files, evidence and a report.
  An agent can end its turn while it awaits a reply. The recorder accepts a viewport as the
  first step. A task failure shows its full reason, and queued chats show why they are waiting.
  On Linux under WSL2 the locked workspace build, formatting and Clippy with warnings denied
  passed. In Xvfb, a sample wait showed its fields, progress and deadline without JSON. The
  X11 cursor changed from a text cursor to a hand over both the icon and label, and clicking
  the icon opened the correct task. This check used a temporary DMZ cursor theme. The base
  virtual display had no cursor theme.
  The workspace run checked 2,507 passes and 14 failures, with no prerequisite skips. The 14
  passed on targeted reruns. The composer tests now use the resize handle and Attach button.
  The terminal test counts the whole group. The daemon method list includes `chat.edit`.
  Test agents with outstanding children used to rely on exhausting repeated nudges to finish.
  The reuse scripts now name the parent explicitly and check that premature completion is refused
  while the parent yields. The deadline and capacity scenarios explicitly report failure for
  incomplete work. Documentation tests passed. All seven stored scenarios were regenerated at
  `dfbbafcd3` and passed replay, including the conversation edit. Windows and macOS are unverified
  for this change.
  A subsequent caption check caught a mismatch between the desktop and shared task rows. Both
  use the originating thread title now. The terminal puts counts before long titles.
  All 41 desktop, shared client and terminal roadmap and tab tests passed together after these fixes.

- **Desktop menus and tab history (2026-12-16).** Clicking the same Tasks header, view button,
  filter icon or filter pill again dismisses its menu. Closing the active tab returns to the most
  recently used open tab. Each project saves that history separately from the visible tab order.
  Both reported interactions failed in GPUI tests before the changes. The updated tests cover
  returning to Tasks with another task on the right, keyboard closing, dragging and restarting.
  On Linux under WSL2 the locked workspace build, formatting, Clippy with warnings denied and
  documentation tests passed. The workspace run passed 2,511 tests with no prerequisite skips.
  One unrelated x100-remote test, `an_operation_whose_record_is_removed_while_it_runs_never_starts_again`,
  timed out after 600 seconds and passed in 2.2 seconds on its own. This change was not built on
  Windows or verified on macOS.

- **Shorter agent inputs and desktop legibility (2026-12-16).** Run traces separate the system
  prompt, initial context and current input. Agents can load workflow, model, spec and activity
  references on demand. In the same scripted delivery-note project, system instructions plus
  initial context went from 22,036 to 3,414 characters for the Lead, 16,610 to 3,327 for the
  writer and 7,832 to 2,963 for review. Each brief or report appeared once in its delivery.
  These counts exclude provider wrappers and tool definitions. The installed Codex CLI with
  a local test provider received a builder message and a task comment during shell work, each
  once in the original turn. No live model or provider cache hit rate was tested.
  Desktop starts and resets at 110% and keeps a saved zoom. The OpenAI mark has no tile,
  controls are larger and muted text is brighter. Inspected the Linux picker under Xvfb.
  On Linux under WSL2 the locked workspace build, formatting, documentation tests and workspace
  Clippy with warnings denied passed. The workspace run passed 2,503 tests and failed four.
  After updating reviewer fixtures and the expected file summary, all 588 tests in the affected
  suites passed, including the four failures and two new tests. No prerequisites were skipped.
  The full suite was not rerun after those changes. This revision was not built on Windows or
  verified on macOS.

- **Agent inputs and worker panes (2026-12-15).** The Lead, a worker and a reviewer each received
  one copy of their incoming brief or report in a scripted desktop project. The previous build
  gave each three. Together their initial context and first deliveries went from 7,125 to 5,723
  characters, excluding system instructions. No live model was run for this comparison.
  - Worker panes send directly to the worker. In the WSL2 desktop app on Xvfb, clicking the pinned
    task opened its own comment field. Returning to the worker restored the unsent message.
  - The locked workspace build, Clippy with warnings denied, formatting and doc tests passed.
    The workspace run passed 2,502 of 2,504 selected tests. Two tests expected the repeated start
    pack text. After changing those checks to require a single delivery, all 40 tests across the
    MCP builder, daemon protocol, attachment and desktop window suites passed. All 15 benchmark
    scenarios passed. No prerequisites were skipped. Not verified on macOS or Windows.

- **Project conversations (2026-12-15).** The first message starts the first conversation. The
  sidebar lists later conversations under the same project. Agents can open one through the
  Medium-risk `start_thread` tool. The lead handles one conversation per turn, with one task board
  and approval queue for the project. The terminal, command line and MCP clients can select a
  conversation too. The seven stored-log fixtures were regenerated and passed the round trip.
  - At c660ee64d on WSL2 the locked workspace build, all 2,502 tests selected by the default
    profile, doc tests, workspace Clippy with warnings denied and formatting passed. The runner
    listed 40 tests outside this run. The separate benchmark run passed all 15 scenarios, and
    all 28 selected tests against a temporary local SSH server passed. No prerequisites were
    skipped. The desktop changes were not verified on macOS or Windows.
  - The first combined test run caught five failures when the lead held only a reflection. Its
    ID now stays available to that conversation for reporting and waiting, and unanswered messages
    still get reminders. All 323 selected orchestration tests passed after the fix.
  - On WSL2 under Xvfb, a private daemon and a scripted lead drove the
    [desktop walkthrough](../crates/x100-app/screenshots/project-chats.gif). It shows the name input,
    agent and builder conversations, the folder picker, Git history and a commit. Closing the last
    tab expands chat and keeps the project controls in its header. The 125 focused checks passed,
    including submodules, nested renames, withheld files, worktree selection and restored projects.
  - The app opens directly and focuses the composer. In five launches per development build with the
    daemon already running, the median time to a project window fell from 1,220 ms at a374fa2b3 to
    440 ms at c660ee64d. The median time to see the first message in the daemon's chat fell from
    1,570 to 900 ms. This includes synthetic typing, Enter and the CLI read. Measured with
    `crates/x100-app/screenshots/measure-startup.sh` on a 1400 by 900 Xvfb display under WSL2.

- **Combined checks on WSL2 (2026-12-15).** At 2c7dec9c2 the locked workspace build, all 2,396
  tests selected by the default profile, doc tests, workspace Clippy with warnings denied and formatting
  passed. The runner reported 40 tests outside this run and no missing prerequisites. The 15 end-to-end
  benchmarks and 28 local SSH server tests passed separately. The final changes after those separate runs
  only affect a test's setup deadline and documentation. Not verified on macOS or Windows.
- **Shared desktop conversations (2026-12-15).** The desktop Agents tree has been replaced by one tab
  per run or harness subagent. Lead and workers share the conversation, composer, activity row and pinned
  task link. The subagent count opens the active list, with See more for earlier threads. The run start
  notices share an expandable line. Claude, Codex and Antigravity use their own colour marks in the picker.
  The terminal interface keeps its Agents tab. A saved desktop strip containing the old Agents tab starts
  from the default tabs.
  - Checked on WSL2 under Xvfb with scripted projects. Opened active and inactive workers, checked the
    task links in Lead and a worker, followed the worker's task and returned to its draft. Checked the
    popup at 900×560 and 200% zoom, a queued task comment and the provider artwork. The desktop tests
    also cover nested workers, separate drafts, worker model picks, text composition, removing files,
    short approval cards and the compact link back to Tabs.
- **Task comments and original images (2026-12-15).** Codex can receive a builder's comment during a
  shell command. A refused steer gets one more chance through an x100 tool result, including a held wait.
  Comments show who is still waiting to receive them. For an original image, agents use managed delegation
  with an explicit requirement for a project-allowed Codex login. The requirement survives handing on the
  task. Busy logins queue and blocked logins can take a normal retry. A worker's saved model and effort
  are separate from Lead's. Fix subagents and task model lists still take precedence.
  - Tested installed Codex against a local fake provider during a command and a permission request. The
    simulated ChatGPT login offered the built-in image tool and the API-key case did not. A configured
    login folder alone does not establish tool access. No real provider was called for these checks.
    Regenerated and checked all five stored-log fixtures at 3546a4512 and checked the protocol reference.
    Not verified on macOS.

- **Desktop, terminal and Lead chat together (2026-12-15).** The combined checks below supersede the earlier
  branch-only results. The release is 947a043c6. The only later change before the workspace run was a test in
  d7f1f9f0a. The new daemon needs fresh project histories. It does not migrate the old post tool, thread rows or
  harness cards.
  - A collapsed action shows the distinct files it read. A scripted run read four files in five reads. The three
    images wrapped below the summary and the brief opened in a tab. The gallery stepped between pictures and
    Escape returned to the same chat. Restart kept the reads and the chat. The desktop reads the current file in
    the original run or falls back to main. A preview is not an archive of earlier file contents.
  - On Linux under WSL2, ten release sessions on X11 covered held keys, moving focus from selected text,
    questions answered by another client, acknowledgement and restart, file previews, a three-task handoff,
    WebKit links, the project picker and Settings at 200% zoom, and tab drag, close and restore. At 900 by 560
    the Lead, Projects and Tabs panes share the window. Holding a digit for 2.4 seconds answered only the first
    question. A hold that started on selected text answered neither.
  - The Windows release connected through the WSL bridge and showed the inline gallery. WebView2 loaded two
    pages and went back. A disposable upgrade refused replacement while a client was connected, accepted it
    when idle and reopened the same source folder with an empty history.
  - Three earlier live sessions used the approved provider budget. One answered once. One timed out. The third
    recorded the builder's choice once and cleared the question, but the lead repeated the question in prose.
    The tool result and guide now tell the lead to wait after asking. A scripted regression covers the change.
    No further live calls were made. A late wait that cannot yet be matched to its result can delay publication
    until the wait ends, up to four minutes by default.
  - A refused-key card timed out once during an earlier workspace run. It did not recur in 35 repeats with the
    original timing or 25 terminal repeats. The desktop test now waits for the refused connection to finish before
    advancing the fake clock. The cause of the original miss remains unconfirmed.
  - In the remote slow-ticker test WSL advanced the wall clock by 3.152 seconds relative to the stopwatch.
    The simulated machine now uses a monotonic clock for this test. The original elapsed-time bounds held for
    ten repeats. The separate clock-jump test also passed. Production timekeeping is unchanged.
  - On WSL2 at d7f1f9f0a the locked workspace build, Clippy with warnings denied and formatting passed.
    All 2,360 default tests, three documentation tests, 15 benchmarks and 28 disposable SSH server tests passed.
    No test was skipped for a missing prerequisite. Ignored tests are outside these counts. Not verified on macOS.

- **UI3: dynamic tabs, web pages in tabs, and only links coloured (2026-12-15).** On `t3/cd940d62` after 923536fa,
  by `brief-ui3.md` and the owner's words of that day (`PRODUCT.md`, "The app window").
  - Agents: an open run has an (x), and with no run selected the list takes the whole panel.
  - Colour: links are blue, in code too, and nothing else in text has a colour. `theme::code` is gone.
  - Tabs: `x100-app/src/tabs/` replaces `tabs.rs` and `side.rs`. Tasks, files, specs, runs, discussions, reviews and
    web pages open in tabs of their own, which drag, close, scroll and come back after a restart. Closed core tabs are
    icons before Pause. `strip.rs` holds the state with no GPUI, with a property test.
  - Web: `x100-app/src/web/` is the one page view of Preview, HTML files, videos and browser tabs, with four live
    helpers at most. `x100-preview::rules` says what a page may do. The helper now also works when the session has a
    Wayland display: it quit at start there.
  - Screenshots: a capture now fails when the app does not show its daemon or a shot repeats an earlier one, and it
    keeps the app's tabs, zoom and web profile in a folder of its own. Looked at, each one: `previews-*`, `tabs-*`,
    `agents-*` and the set of `capture.sh`. In `tabs-drag.png` the tooltip of the tab under the pointer lies over the
    dragged tab, which is how the app behaves. The sets of the other scripts were not taken again and still show the
    old strip; `capture-capacity.sh`, `capture-dogfood.sh`, `capture-e2e.sh`, `capture-log.sh` and `capture-reuse.sh`
    have a `shot` of their own without the new checks.
  - Measured in a development build on WSL2 with 0, 10 and 30 file tabs, three runs each
    (`screenshots/measure-tabs.sh`): ten files of 1,000 lines add about 34 MB and thirty about 75 MB to a private
    memory of about 91 MB. Idle processor time does not change with the tabs. For the same 100 pointer moves it was
    1.5 to 2.5 s with no file tabs, 1.7 to 2.0 s with ten and 2.1 to 3.0 s with thirty: ten cost nothing that shows
    over the spread, and thirty may cost some. A release build was not measured.
  - Checked by the builder on Linux under WSL2, a crate at a time: the locked workspace build and
    clippy with no warning; `x100-client` 162 and `x100-tui` 99 tests; `x100-preview --features webkit` 11
    tests, with the real WebKit helper on an X display of its own; and all 244 tests of `x100-app`, none passed over.
    The web tab tests of the app use a fake helper, and `tabs-browser.png` shows the real one. Each behaviour of the
    web tabs and the narrow strip was seen to fail its test with its code taken out; the review fixes of `260c14cb`
    were not checked that way. `scripts/test.sh` was not run whole by the builder. The Windows web view was only type-checked by the builder. Not verified on macOS.
  - The helper's own tests need WebKitGTK and are run with
    `cargo nextest run -p x100-preview --features webkit`. The workspace build leaves them out, and CI
    builds and lints them without running them.

- **Late files and shared bytes (2026-12-15).** Found in review of the change below.
  - A file that finished uploading joined whatever draft was open in the terminal, so one chosen for a closed question
    could go to the next. One that finished while Settings were open left sending refused for good, and a refused draft
    was lost when the project was left. Drafts are now kept by project in `App::drafts`, and an upload finds its draft
    by token.
  - A recording and a check's output stored their bytes before taking the project's writer, so removing the last upload
    with the same content in between left their file without bytes. Bytes are now stored and removed only under it.
  - Tests: five new ones in `drafts` of `x100-tui` hold an upload open with a named pipe or refuse a send, and failed
    on the old code; a sixth covers a file chosen for one question while an answer to another comes back. A seventh,
    for that file failing to upload, and its one-line fix in `App::uploaded` were added after the runs below. So were
    two more fixes with a test each: a file chosen for a new message joined a refused one to the same addressee that
    came back while its path was typed, and a refused draft stayed hidden when the text typed since was erased. All
    three passed in the combined checkout on WSL2. Two in `x100-orch` `uploads` remove the upload while the other writer
    waits at the lock, and failed with the old order.
  - Checked on Linux under WSL2 only, not verified on macOS: all tests of `x100-tui`, the unit tests, `evidence` and
    `merge_review` of `x100-orch`, `attachments` and `protocol` of `x100d`, the upload tests of `x100-mcp`, and clippy
    on `x100-orch` and `x100-tui`.
- **A draft keeps its question, and only the builder answers one (2026-12-15).** Found in review of the change below.
  - The fold took any message that named a question as its answer, so the lead's own follow-up or a message between
    agents closed it and the builder's answer was then refused. `Message::replies_to` now says what answers what.
    No stored shape changed.
  - The terminal picked the question again at Enter, so a draft typed for a question that closed went to the next one,
    and a message begun under an approval became an answer. A draft now keeps what it was begun under. Ctrl-T changes
    it. A refused send returns with its files, also after the project was left, and a repeated Enter sends nothing
    twice and opens nothing.
  - MCP `send` uploaded files before it knew the question was closed and left them behind. It now checks first, takes
    back its own uploads when the daemon refuses, and keeps them when the outcome is unknown. A connection lost during
    a call used to hide how the call failed. `files.remove` has `unless_used`, and upload and removal run under the
    project's writer lock.
  - Tests: eight of the terminal's ten in `drafts` and the three of `x100-mcp` in `builder/uploads.rs` were run on the
    old code and failed there. The other two cover a lost daemon and an unknown outcome. The writer-lock test no longer
    sleeps: it waits until both answers are at the lock. `questions` of `x100d` compares every builder message with
    its exact target. Five deliberate breaks of the fold, the check, the targets, `unless_used` and the shared content
    each failed a test.
  - Checked on Linux under WSL2 only, not verified on macOS: all tests of `x100-core`, `x100-client`, `x100-proto`,
    `x100-mcp` and `x100-tui`, the unit tests and `fernleaf` of `x100-orch`, `stored_logs` of `x100-store`,
    `questions`, `protocol`, `waiting` and `attachments` of `x100d`, and clippy on those crates but `x100-store`. The
    app was compiled, not tested. The app's tests and the workspace checks are still to do.
- **One press decides one item, and what is open over the chat keeps the keyboard (2026-12-15).** On
  `t3/desktop-ui-polish` after da92a5b1, `x100-app` only.
  - Holding `1` or Alt+Y went on to answer the next question or approve the next item after its one-second wait. A key now has to be
    let go first. Tab left New project and Settings for the dock beneath, where Enter could answer a question, and clicking
    a category in Settings left Escape with nothing to reach. An answer confirmed late could erase the same words
    typed for another question.
  - Each has a test, and the refused draft's red line, which no test looked at, is now checked.
  - Not built and not run when written: the code and its tests were only formatted, because the build folders were in
    use. They wait for the run on the combined branches.
  - Open: the app's narrow mode and `side.rs` are left to the tab work. The terminal interface was not looked at for held
    keys.
- **A draft moves only when told to (2026-12-15).** On `t3/desktop-ui-polish` after 13ffdfb2. Seen in the app: with a
  draft for Shipping, clicking Express on Carrier threw the draft's text away, and would have sent its files with Express.
  - An option sends itself alone. Paging, the project's orb and a card leaving no longer move a draft. Only
    "Answer <name>" and Answer in the chat do. The line over the box names the question, and is the one warning when it
    is already answered.
  - A send removes only what it sent, so later edits and uploads stay. A lost connection says "Not confirmed". A press
    begun on one card, a second press of a double click, and a digit on a card that has just come by itself answer
    nothing. Digits typed in the model search or the file path field choose nothing.
  - An answer names its question ("Re: ..."), and an option whose own label starts with `free-form: ` keeps it. Shared
    controls have accessible names, and Tab reaches the message box's and the dock's.
  - Checked on Linux under WSL2, `x100-app` only. One full run had 202 of 206 pass. Two of the four failures were tests that now
    wait a second before a digit, one was a digit refused right after Answer, since fixed, and one was a test whose window was
    too short. `questions`, `narrow`, `held` and `held_merge` then passed, 40 of 40. Clippy passed before that last fix. Not
    run on the final code: clippy and the other app tests. The check that each new test fails with its bug put back was
    stopped for lack of disk before any result. Not run: `real_e2e` (it spends money), other crates and the workspace.
    Not seen: the app on a screen, a screen reader, macOS and Windows.
  - Open: the terminal interface still cuts `free-form: ` from such a label in its "Answered:" line.
- **Answers in the app, desktop polish and Geist (2026-12-15).** On `t3/desktop-ui-polish` after 5276b6a3.
  - A typed answer could leave its question open. The cross on "Answering" turned answering off for the whole
    message box, and pressing Answer on the question did not turn it on again. A draft could also answer the wrong question:
    when another client answered first, the dock moved on and Enter sent the draft to the next card. What a message
    answers now belongs to its draft (`chat::composer`, `Aim`), and a draft whose question closed is kept, not sent.
    An answered question keeps no choices in the chat, and its answer is there once, without `free-form:`.
  - Send, the model list and the dock's actions stay in reach in a 220 px chat. One send control, one tooltip and one
    set of line icons replace several copies, Unicode glyphs and worded buttons. The lightbox's second set of video buttons, repeated
    settings titles and the model picker's colours are gone.
  - Geist and Geist Mono replace Inter and the system's monospaced fonts. A terminal row is 16 px high, where DejaVu
    Sans Mono gave 14, so a pane shows fewer rows; a cell's width is the same to within 0.03 px.
  - Checked on Linux under WSL2: clippy and fmt for `x100-app`, and its tests, 197 of 197, with `real_e2e` not run because it
    spends money. `narrow` and `typography` lay text out with the real fonts. Two `questions` tests were seen to fail with each
    answer bug put back. Not run here: the other crates' tests and the workspace build. Not seen: the app on a screen, the
    picker's two desktop dialog icons (not drawn under WSL), macOS and Windows.
  - Known and not changed: the chat's 220 px minimum holds while its edge is dragged, but making the window narrower
    can leave it thinner.
- **Desktop status and harness alerts (owner, 2026-12-15).** The Projects heading has a New project icon.
  Project rows and the Lead header share green, yellow and grey orbs. The sidebar orb finds the oldest card
  or dock item that needs attention. Acknowledgements are local to the device, project and block occurrence.
  Connections blocked on the same login share the occurrence. A return to the same reason after a different
  one needs attention, even across a disconnect.
  Reconnecting chat recovers the latest contents of previously open cards, including settlements. The
  payment refusal names the account, how to restore access and the hourly retry.
  - On Linux under WSL2, 12 desktop card tests, two capture script checks, seven daemon harness tests,
    17 core waiting tests and the store's card and stored log checks passed. The tests cover live and
    offline changes of reason, a retry with the same reason, a block after recovery, a stale press,
    a failed acknowledgement write, pending questions and reopening. Formatting passed. Not verified
    on macOS.
  - Recaptured and inspected `crates/x100-app/screenshots/cards.png` and `sidebar-status.png` on private
    Xvfb with the isolated checkout's binaries and fake daemon. They show the Projects button, the compact
    Lead header, Orchard's open and settled cards, Grove's grey orb and Meadow's yellow orb opening its dock.
    `sidebar-status.png` replaces the earlier `sidebar-count.png`.
  - The stored log fixture `4ccf4e11/harness` records the occurrences of an open harness card and one cleared
    after recovery.
  - Follow-up on WSL2: lead subscriptions resume from the last received position and recover updates to
    previously open rows. Client and daemon tests cover repeated and overlapping lag, shutdown and invalid event
    order during resubscription, a slow refresh response, and closure after the response deadline. Router and
    desktop tests cover a shared login across connection edits and project settings, same-reason retries
    without repeat notifications, and fresh alerts after recovery or a change of reason. The payment text
    now makes fallback conditional on the project allowing another working connection.
- **A question takes one answer (2026-12-15).** Found in review: the daemon took any number of answers to one
  question, and `questions::prepare` and `terminal_answer` sent typed text for a closed question on, the second
  with its target dropped, as an unrelated message.
  - `chat.send` now checks the question inside the commit that writes the answer. The second of two answers gets
    `wrong_state` and nothing is written. `prepare` and `terminal_answer` refuse text as well as a choice for a
    closed question and keep the target they were given. Replies to other messages and messages with no target are
    taken as before. No stored shape changed.
  - Tests: answers held behind the writer lock while another is written; two clients sending eight answers at once
    to each of two questions through a real daemon, then a restart; and the inbox over two projects whose questions
    have different times. The first failed in five of five runs with the check moved outside the commit, the last
    with one rollback place shared by both projects.
  - Checked on Linux under WSL2 only, not verified on macOS: all tests of `x100-client` and `x100-proto`, the unit
    tests and `fernleaf` of `x100-orch`, `questions`, `waiting` and `protocol` of `x100d`, `builder` of `x100-mcp`,
    `questions` and `held` of `x100-tui`, and clippy on the first four crates. The app's tests and the workspace
    checks are still to do.
- **Questions wait in the order they were asked (2026-12-15).** Seen in the desktop app: Shipping was asked before
  Carrier in the same millisecond, the stack showed Carrier first, and MCP's `send` with no id answered Shipping.
  - `waiting()`, `waiting::open` and `waiting::inbox` sorted by time and then by message id, while
    `open_questions()` reads the chat's order. All three now use `Waiting::sort_oldest_first`, which keeps
    questions in the order asked under equal times and a clock set back. No stored shape changed.
  - Held actions with equal times still sort by action id: their record holds a time and no place in the log.
    Every client reads that one order, so they agree on it.
  - Six of seven new tests failed before the fix. The seventh checks that asking a question leaves earlier items
    in place. On WSL2 at 52a671f8, the workspace build, all 2,021 selected tests, three doctests, clippy with warnings
    denied and formatting passed. No missing prerequisites. Clippy needed a clean rebuild of x100-core after changing
    branches. In the desktop, both choosing and typing answered Shipping alone, with Carrier still open after restart.
    Another client answering while the builder types can still redirect that draft. Not verified on macOS.
- **Isolated pilot and Homebox fixtures (2026-12-15).** A checkout marker at the top of the machine's temporary
  folder made the pilot reject its private suite fixture. Isolating the unit test on tmpfs left the end-to-end
  benchmark exposed. Both tests now choose a writable temporary folder outside a checkout, trying `/var/tmp`
  if necessary. The pilot still checks the real path and refuses a suite under any checkout.
  - One terminal run failed to select Host and key after disconnecting. A later event removes a row above that
    choice. The test now checks that the row's credential is listed while connected and gone before selecting
    the next option. The original timing was not captured. Both targeted tests, build, clippy and formatting
    passed on WSL2. Not verified on macOS.
- **Commands on another machine (RM1b, 2026-12-15).** The builder can add a machine over SSH, confirm its host key
  and grant it to a project, and an agent with a task there can run gated commands on it. `docs/ARCHITECTURE.md`,
  "Commands on another machine", says how. Every check used a stand-in for `ssh`, scripted models and temporary
  daemons. No real machine, login or model was used.
  - On WSL2 formatting, workspace clippy with warnings denied and the workspace build passed. So did 1,338 tests
    of x100-core, x100-gate, x100-client, x100-store, x100-proto, x100-mcp, x100-orch and x100-remote, 42 of x100d
    (remote_run, machines, tools, protocol, methods, environment_http and gate), 22 of the terminal interface and 3 of
    the capture scripts. No missing prerequisites. The tests against a real `sshd`, the rest of the workspace and the
    benchmark were not run.
  - Each of 23 guards was removed in turn and a named test failed each time. Two gaps showed up on the way and have
    tests now: a hold that is dropped before anyone answers it, and the remote tools being listed only with a grant.
    A grant that checked its machine before it waited for the change lock named a machine that was gone. The test of
    that holds the lock with a slow key scan.
  - A review then found four gaps, now closed. After a lost connection a replacement machine could answer that the
    command never ran. A later probe could clear a changed host key without the builder. A stricter "Ask me about" made
    while the decision model answered did not count. A pause lifted before the run looked at the project did not end it.
    Eight removals of these fixes each failed a named test.
  - After those repairs formatting and workspace clippy passed, with 1,024 of 1,025 tests of x100-core, x100-gate,
    x100-proto, x100-orch and x100-remote, the stored fixtures and 63 tests of x100d. The one failure was
    `failed_session_resume_falls_back_to_fresh_cold_start` in x100-orch, which depends on timing. Sixteen copies at once
    failed 128 of 320 times with the repairs and 106 of 320 without them. Alone it passed 60 of 60.
  - The integration run reproduced the resume failure 45 times in 96 attempts. The test sent the next request
    as soon as the delegated task finished, sometimes before its parent reported. Waiting for both reports
    kept the lease count check and passed all 96 attempts with 16 copies at once.
  - Each SSH call now pins a private copy of the confirmed host key. A changed key during recovery raises the
    same warning as a probe. Tests with a replacement machine and a changed key failed before the fix and
    passed afterward.
  - The old stored fixture no longer read, since a machine record now says how it is reached. The fixtures were saved
    again and hold a remote command.
  - `crates/x100-app/screenshots/remote-approval.png` and `remote-finished.png` show a held command and its finished
    block in the desktop app, from `capture-remote.sh`.
  - Open: the desktop app and the builder's MCP server cannot add or grant a machine. A chat of the project lead has no
    task, so it cannot run a command there. A card whose connection ended stays until it is answered, and approving it
    runs nothing. Not verified on macOS, as either end.
- **Remote command library (2026-12-15).** The new x100-remote crate runs a command on a confirmed SSH host.
  No personal machine was contacted.
  - The login shell's path lookup no longer uses the command's time allowance. If a supervisor has seen a
    process group empty, a replacement keeps that fact. A Bash and dash simulation previously picked up a
    different process after a group number was reused. The same simulation now ignores it. A detached process
    that loses its parent between scans can still escape observation.
  - On WSL2 at 945002d4, all 28 selected SSH tests passed against disposable servers. The ignored test is a
    subprocess helper. At 2c2ff46b with the question order and test fixes, the locked workspace build, all 2,106
    selected tests, three doctests, clippy with warnings denied, formatting and the separate solo benchmark
    boundary test passed. No missing prerequisites. Not verified on macOS.
  - A later run found that the local dash drops a byte from `x¡` at the start of a line in a here document
    delimited by `x100 end`. Running the same script directly under `/bin/sh` reproduced it. The command
    property now compares raw bytes from a quoted argument. A separate multiline here document checks raw
    bytes with a delimiter that shares no prefix with either line. On WSL2 the four exact tests passed with
    the failing seed replayed, along with the crate's clippy check and workspace formatting.
- **PO1 (2026-12-15).** On `t3/d098e706` after 26388daf, by `brief-po1.md`: what the project lead writes is its
  message to the builder, and agents have no `post`.
  - Recording, as repaired by `repair-po1.md` and the delivery audit: the lead's latest block of prose is its message
    at a `wait` and at the end of its work, whatever calls came after it, if something reached it since its last
    message or wait. `turns::lead_said` is the one way in. `ProjectState.lead_turn` and `lead_answers` decide by the
    order of the project log, so a late row never answers a message the lead had not seen and a clock that steps back
    moves nothing. Text before a failure, a stop or a restart is recorded if it was whole, once.
  - Shape: a thread row stores `after`, the log's last sequence number when it was first written, and `Message.written`
    stores `at` and `after`. **A project database from an earlier build has no such column, so its threads do not
    open with this build.** Nothing migrates it (the owner's rule of 2026-12-05).
  - Harnesses: Claude Code in a terminal holds a call until its session file shows it, 5 seconds at most, so the text
    before it keeps its place. Measured with the installed `claude` and a fake provider, the file shows a call about
    100 ms after its hook. The session file and the subagents' files are now followed from the first turn: the 60 s
    limit for showing the prompt stayed set after the prompt came and kept them from being read. An Antigravity
    update that is not a call no longer splits a sentence in two.
  - Tools: `ask` (the project lead's decision card) and `comment` (on a task or a file) replace the agents' `post`.
    The builder's own MCP server keeps its `post`.
  - Words: no text an agent reads mentions turns or a `post` tool, the guide says how to talk to the builder, and the
    answer to its report on the builder's own task says the builder has the summary. `pack::words_tests` reads the
    guide, the tools, the inbox items, the skills and the sources of `x100-orch`, `x100-gate` and `x100-core`, but
    for the files it lists as not for agents.
  - Consequences: at "Ask me about: Every decision" the project lead's words are no longer held, because they are on
    the screen already; `ask` and `comment` are. The reminder about an unanswered message now comes only when the
    project lead wrote nothing. A log stored by 26388daf that holds an agent's `post` call does not open
    (`unknown variant post`); the fixture `stored_logs/20f67084` was
    made before `after` existed and is regenerated when this is integrated; until then `x100-store --test
    stored_logs` fails.
  - Order: the lead chat keeps the order of the log, and clients merge it with the run by `after`, never by time.
  - A question card comes only from `ask`; prose that ends in a question mark is words.
  - Privacy of reflections, after the second review (`po1-delivery-second.md`): the decision on an action proposed
    while reflecting stays private, a reflection's report is no row of the lead chat, and the summary of a task the
    lead was given up on quotes none of its prose. A `wait` row is paired with the `wait` carried out with the same
    call, so a refused one shifts nothing; a redo repeats none of its answers; a stop reads every line already
    received before the last words. Each has a test that failed without its fix.
  - Final review (`po1-final-review.md`): prose written after the lead turns to a reflection never answers a message
    that was waiting; recovery does not take a refused `wait` for the same call made again; a redo repeats none of
    the answers before the last one; a stop is acknowledged only once the closing text is read. The tests for these
    were written without a build and had not been run by the builder when committed.
  - Boundary review (`po1-boundaries.md`): the lead's public and private items are kept apart when they are delivered,
    at a turn's start, after an interruption, in a steer and in a held `wait`. An answer written before a
    reflection's report is sent, and what follows the report is not. Word of a failed turn is sorted by what
    that turn had been given, an item that names no task by what was open when it was queued, and the start pack lists
    only the inbox items of the first input. A `wait` or a `report` is carried out only after
    every row before it is stored, and nothing is paired because a queue happened to be empty. Written without a
    build, like the tests for it.
  - `x100d/tests/waiting.rs` had a race: a project lead woken for the second SPEND could be without room before the
    next message was sent, which makes two cards. 26388daf fails the same way, 5 of 5, with 400 ms added before that
    message. The test now waits for both answers, and passed 40 of 40.
  - Screenshots in `crates/x100-app/screenshots/`, each looked at: `lead-words-answer.png`,
    `lead-words-approval.png` and `lead-words-question.png` by `capture-lead-words.sh`, and every set whose lead chat
    changed taken again. The committed `previews-*.png` showed only a build mismatch and now show the previews.
  - Checked on Linux under WSL2 with nextest after the repairs: core, orch, harness, client, proto, mcp and skills
    whole, the tests of x100d, the app, the terminal and bench that read the lead's words, and clippy, with no
    prerequisite skipped. The screenshots were not taken again after the repairs, and `scripts/test.sh` was not run
    by the builder. No real provider was called, so how real models word their
    messages under the new guide was not observed. Not verified on macOS.

- **App crash and file links (2026-12-15).** Seen in the owner's Windows app at 26388daf.
  - Scrolling an opened run closed the app: the scroll handler called back into the list that was calling it, and
    gpui panicked ("RefCell already borrowed", `list.rs:609`, read from the crash dump and reproduced by
    `x100-app --test agent_pages`). The call released nothing, so it is gone.
  - A link in the chat to a file only the project lead has (`specs/platformer.md:1`) was handed to Windows as a URL.
    `files.find` now looks in the lead's worktree after main, `files.read_path` reads main when a worktree or its
    file is gone, and only web and mail addresses go to the browser. `x100-client::found_files` is shared by both
    clients: misses are dropped and what is drawn is asked again when the chat or tasks change or a connection is
    back, so a link follows its file from nowhere, to the lead's worktree, to main.
  - Checked by the orchestrator on a1847d19: build, clippy, fmt and doctests passed; `scripts/test.sh` passed 2011 of
    2012, none passed over for a missing prerequisite. The one failure was `x100-orch --test swarm`, which timed out.
    Nothing it depends on changed here, and it passed six of six alone, so it is taken for a test that fails under
    load: not fixed. Two independent reviews led to changes and a third found it fit to land. Not verified on macOS.
  - Follow-up: later pages of a file over 2 MiB are read where the first page was, so two files are never joined; a
    moved file redraws only its own project's threads; a task comment's path becomes a link when its file lands.
    Each test was seen to fail with its fix taken out. Orchestrator's run on e8b7abd8: build, fmt, doctests and
    `scripts/test.sh` passed, 2014 of 2014, none passed over, the swarm test among them. Clippy asked for one boxed
    value; after that clippy, fmt, the build and all of x100-app's tests passed again.
- **Daemon and merge test timing (2026-12-15).** The vault test restarts a second before the first
  message's timestamp. It and the socket test now wait for a matching lead reply logged after the
  request, so an earlier reply cannot pass the check when the clock moves back. Removing a credential
  must still leave two observed requests. The merge test waits for completion, checks the command's
  commit against the log and checks that it includes the worker's change. Tests that read output while
  a command runs wait for a complete line. Both fixes were independently reviewed. On Linux under WSL2,
  build, Clippy, formatting, 2,014 workspace tests, three doctests and the separate solo-agent isolation
  benchmark passed. No prerequisite skips. Not verified on macOS.
- **UI2 (2026-12-14).** On `t3/52bfda97` after 85e43493, by `brief-ui2.md`.
  - File links, confinement and daemon reads: `x100-core::repo_file` sniffs kinds, sets read caps (2 MiB text,
    Markdown, CSV/TSV or HTML page; 25 MiB image; 50 MiB PDF; 0 bytes for unknown binary) and refuses `.env`,
    private keys, `.git` and credential directories case-insensitively. `x100-store::git::blob` reads blobs at
    `main` while following in-tree symlinks. `x100-proto` adds `files.find` and `files.read_path` (`PROTOCOL.md`
    updated); `x100d/src/methods/paths.rs` enforces worktree and git confinement, refuses symlink loops, and cuts
    2 MiB text and CSV/TSV pages at UTF-8 char and unquoted newline boundaries. Every agent's guide
    (`x100-orch/src/pack/guide.rs`) asks it to link files as `[name](path:line)`.
  - Clients and crates: `x100-client::{file_links,table}` finds Markdown and bare path links (with `:line` and
    `:line:col`) and parses quoted multiline CSV/TSV. `x100-app` adds `FileView` in the side panel (syntax-highlighted
    code via `syntect` 5.3.0 MIT `regex-fancy`, Markdown with a source toggle, CSV/TSV tables via `csv` 1.4.0
    Unlicense/MIT, raster and SVG images via `image` 0.25.10 MIT/Apache-2.0 and `resvg` 0.46.0 Apache-2.0/MIT,
    PDF pages via `hayro` 0.10.0 Apache-2.0/MIT, HTML via `x100-preview` with a source fallback and Open button,
    an unknown-binary card, and Copy path / Show in folder / Open with system app), inline image thumbnails and
    attachment chips (`chat::thumbs`), a full-window zoomable and pannable lightbox (`lightbox.rs`), and lead-chat
    lookups at `main`. `x100-tui` underlines real paths and opens text at the line, CSV/TSV tables, binary/image/PDF
    cards and credential refusals, with `o` to open with the system app, `y` to copy the path and `Esc` to return.
    Transitive dependency licences checked against `deny.toml` with zero issues.
  - Review and fixes: independent review accepted after `5c64c51e` (hiding the embedded HTML helper window on source
    toggle, panel push, lightbox and project switches; case-insensitive `.git` and credential directory refusal;
    lead chat lookups at `main`; UTF-8 and quoted-CSV paging boundaries; Markdown and HTML paging past 2 MiB;
    Windows `CREATE_NO_WINDOW` on `wsl.exe`; centered default keyboard zoom). Full-suite verification caught two
    follow-ups fixed in `1c775e05` and `60ba3853`: listing `files.read_path` and `files.find` in
    `x100d/tests/methods.rs`, and attaching the `thumb-*` selector only after decode while waiting for both
    thumbnails in `x100-app/tests/file_preview.rs` (5 of 5 alone).
  - Screenshots in `crates/x100-app/screenshots/` via `capture-previews.sh`, each looked at: `previews-chat.png`,
    `previews-code.png`, `previews-markdown.png`, `previews-csv.png`, `previews-pdf.png`, `previews-html.png`,
    `previews-other.png`, `previews-lightbox-fit.png` and `previews-lightbox-zoom.png`.
  - Checked on Linux under WSL2 on `60ba3853` (before this status entry): `cargo fmt --check`,
    `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `scripts/test.sh` (with
    `TERM=xterm-256color`) 2,003 of 2,003 passed (40 skipped, 0 skipped for prerequisites) plus 3 of 3 `x100-proto`
    doc tests. Not verified on macOS; Windows rendered HTML via WebView2 and Windows `\\wsl$` reveal/open were not
    seen on Windows.

- **UI1 repair (2026-12-11/12).** On `t3/c84cb907` after 2b33ef5f, by `repair-ui1.md`, the owner's rule that no two
  event blocks ever touch, and the orchestrator's run of 2b33ef5f, as new commits.
  - Folds (owner, 2026-12-11): only a message (the agent's or builder's words, a question's text, a report or a
    comment), a need card and an unsettled held action stand outside; dividers of every kind, inputs, warnings,
    errors, failed turns, work, x100's own notices (`By::X100`), delegations and subagents are inside. The summary
    names what a fold holds in the order it came ("an input", "2 inputs", "a connection handoff", "resumed its
    session"), then " · running", " · N failed", " · N denied" and " · N subagents working"; a fold holding a failure
    is drawn in the failure colour in both clients. Open state is marks on members (`fold:` and `shut:`), so a fold
    that forms around an open row, or two that merge with either open, open, and a closed one stays closed. Warning,
    error and failed-turn text loses terminal colour codes (`thread_view::plain`, `strip-ansi-escapes`).
  - The header says "waiting on N subagents" while subagents it started still work, in both clients.
  - A spec link while the Specs tab is hidden changes nothing and says "Main has no spec files yet."; one followed
    while a read is out opens once the read finds files. A failed spec read is asked again at the next change; the
    app reads again each time its project is selected. A reconnect asks again without hiding the tab: on 2b33ef5f it
    hid the tab until the read answered, which moved the tab bar under a click by position, the cause of the run's
    `x100-app::tabs fernleaf_tabs_show_and_change_the_daemons_state` failure under load.
  - The terminal keeps a selection on its row when rows above it fold or merge between frames (`draw::keep_place`):
    on 2b33ef5f a row arriving between selecting a card and the next frame could turn rows above it into a fold and
    move the selection, the cause of the run's `card_kinds` and `cards` failures under load (both pass alone on
    2b33ef5f).
  - Icon buttons: the dock's fold, the message box's size, the Tasks search's close, Settings for every project's
    search clear and open, and the picker's close; `IconTooltip` is gone. "Archived (N)" keeps its words on purpose.
    The picker's long first line had pushed its close button out of the picker, where a click only closed it as a
    click outside; it wraps now.
  - The pty test waits for every string it asserts and for "3 Specs" before pressing 3.
  - x100d's `expose` and `terminal` failures pass alone on 2b33ef5f and on the branch. `needs_leases
    a_refusal_that_persists…` assumed the next try comes within five minutes of the limit. A failed try's next one is
    due a backoff after the try ended (`retry::Schedule::ended`), and the fake clock stands still until the test moves
    it: when the two tries made at the limit had not ended before the test moved the clock five minutes on, they
    ended then, and the next try was due 160 s after that. Moving the clock while they run fails three times in
    three. The test now waits for those tries to end while the clock is at the limit, then moves to the limit plus
    the real wait after a fourth failed try, 160 s; at 159 s it fails. UI1 changed only the test's own pace through
    the client, not the daemon. `a_harness_card_stays_open_across_a_restart_and_settles_once` also moves five minutes
    on after the limit, across a restart whose tries it does not count; it has not failed and is left as it was.
  - The model probes (`x100-harness::catalog`, the daemon's discovery) ended only the program they started, so what
    that program started outlived the probe: the installed codex's `git ls-remote` to GitHub was left running, and the
    app's `real_e2e the_same_run_goes_through_on_the_fake_provider` found it when GitHub answered slower than its
    check waits. Each probe now starts in its own process group, and one helper beside `process::signal_group` kills
    the group and reaps the program. `x100-harness/tests/probe_children.rs` has a fake codex start a child of its
    own; the child is gone after the probe, and it outlives the probe without the fix.
  - Screenshots retaken and looked at: capture.sh, agent pages, cards, threads, review, icons, questions, access,
    chat-pick, roadmap, stale, reuse, reflection, daemon-settings, fix-subagents, tasks-view and activity, whose
    clicks moved with the new layout; the terminal's screens and `tui-*.png`. capacity's and dogfood's shots are not
    committed; dogfood stops at "the project lead did not set the project up"; e2e runs on real logins and was not
    run.
  - Checked on Linux under WSL2, not verified on macOS: `cargo build --workspace`, clippy with `-D warnings`,
    `cargo fmt --check`, and each crate that reads the change alone: x100-client 149, x100-tui 95, x100-app 172 (one
    ignored real-provider test not run), x100-mcp 34, x100-bench 24, and x100d's thread_view, expose, terminal and
    needs_leases tests (47).
  - The orchestrator's runs, 2026-12-11, under the load guard, which never paused. On 2b33ef5f: `scripts/test.sh`
    1,955 of 1,961; the six failures are the ones traced above, and the doc, clippy and fmt results were void
    because the worktree was edited during the run. On ea35dc50: 1,971 of 1,972, the `needs_leases` failure; run
    alone five times on each head it passed 5 of 5 on c823343d and 4 of 5 on ea35dc50. On 75b6868e: 1,971 of
    1,972, the `real_e2e` probe leftover above. On e2e10a40: `scripts/test.sh` 1,973 of 1,973 (40 skipped, none
    for a missing prerequisite), doc tests, clippy with `-D warnings` and `cargo fmt --check` pass. Not verified
    on macOS.

- **UI1 (2026-12-11).** On `t3/c84cb907` after c823343d, by `brief-ui1.md` and the owner's two additions.
  - The Specs tab shows only while main holds a Markdown file under the spec folder, in both clients
    (**proposed (UI1)**). `x100-client::spec_files::SpecFiles` keeps one `specs.list` read, asked again when the
    project opens, when main's last merge or the spec folder changes, when specs is turned on and after a
    reconnect. A commit made to main by hand shows at the next of these, not at once. An open Specs tab that hides
    gives way to Agents. The empty text "No Markdown files under specs/ on main yet." is gone.
  - Inline toggles are icon buttons through `widgets::icon_button`, their words the tooltip
    (**proposed (UI1)**): the Log's Show housekeeping and Audit, Raw terminal, a message's Copy, a review's Show
    all and its previous and next page, the pause button and the Tasks tab's search, filter and back. Buttons with
    consequences keep their words. A review shows previous only past the first page and next only before the
    last, in the app and the terminal; the terminal's hints are "[ previous", "] next" and "… N more characters ·
    Enter".
  - The thread foot is gone in both clients (owner). The header says running, waiting, ended or failed; a partial
    capture is a line under it. The foot's "Waiting on N subagents", "Working" and the active count are not shown
    anywhere now.
  - Each run of two or more top-level rows between messages folds into one collapsed group with a summary line,
    in both clients, lead chat and run threads (owner). Messages, posted messages and questions, need cards,
    delegations that opened a run, subagents and held actions stand alone (**proposed (UI1)**). x100 actions in
    and out of a work group count once in the summary. `agent_terminal.rs` is split so its fixtures live in
    `agent_terminal_world/mod.rs`.
  - Tests that failed on the base and pass: app `specs_tab`, `review` (two pages, Show all's icon), `hover`
    (Copy's tooltip), `tabs` (the Log's icons), `agent_terminal` (raw terminal icon, no foot, the fold opened by
    a click); terminal `specs_tab`, `review` (two pages), `pty` (the fold, closed then opened, a row inside it
    opened, no foot); x100-client's `spec_files` and `fold_tests`. The folder picker's "and N more" in both
    clients was already shown only past what it lists; `access` tests now check it both ways.
  - Screenshots in `crates/x100-app/screenshots/`, each looked at: `icons-log.png`, `icons-review-next.png` and
    `icons-review-previous.png` from the new `capture-icons.sh`; `cards.png` (Specs shown) and `sidebar-count.png`
    (no spec file, no Specs tab); those of `capture.sh`, `capture-agent-pages.sh`, `capture-threads.sh` and
    `capture-review.sh`, whose clicks moved with the new layout; and the terminal's `tui-agent-thread.png`,
    `tui-agent-thread-open.png`, `tui-agents.png`, `tui-thread-subagent.png`, `tui-cards.png` and
    `tui-projects-count.png`, drawn from the screens the tests write under `X100_SCREENS`. The other scripts' shots
    still show the old foot and unfolded rows.
  - Checked on Linux under WSL2, not verified on macOS: `cargo build --workspace`, clippy with `-D warnings`,
    `cargo fmt --check`, and each changed crate's tests alone: x100-client 139, x100-tui 94, x100-app 172 (one
    ignored real-provider test not run).

- **K6c repair batch (2026-12-11).** On `t3/9889e09b` after 6d435ebd, by `repair-k6c.md`, as new commits.
  - A restart no longer settles open harness cards and writes new ones: `needs::load` seeds the daemon-wide needs
    from the stored open harness cards. x100d `a_harness_card_stays_open_across_a_restart_and_settles_once` and
    x100-store `a_reopened_log_keeps_its_open_cards_and_numbers_new_ones_after_them` failed before and pass.
  - An open card older than the lead runs read is no longer held back by the lead chat's interleave
    (`merge_lead_view`, now `interleave_lead_chat`, kept by the orchestrator's call), and the app shows the lead
    chat rather than its first-run screen once a project has an open card. Tests in x100-client and the app
    failed before and pass.
  - `open_needs` filters on `Need::is_open`; `needs::held` is the one load-or-reuse; `Folded::settled` is gone
    (`need::Answers` says which event answers a need). The roadmap says "Open for you" and "N open below". A
    merge on a task's page says its check passed and wraps on a narrow screen.
  - New tests: the GaveUp card in x100-orch `issue_statuses`, settling a card over MCP, and in the app and the
    terminal one test per kind (check, cannot see, gave up, after merge, unanswered) that draws its buttons and
    presses one that settles it.
  - The sidebar row is a status dot (live, paused or idle, the agent count in its tooltip), the whole name, and
    the open count as its only number (**proposed (K6c)**).
  - Screenshots: see the K6c entry below, updated in this batch.
  - Known and left: a card settled by Check again or Run it again reads "by x100", since the settling event is
    the daemon's; an unanswered card reads "Cleared by you", since the builder's message reaching the lead closes
    it. Cards are not searchable yet (their stored search text is empty). An admission refusal card is the
    owner's to decide.
  - Checked on Linux under WSL2, not verified on macOS: `cargo build --workspace`, clippy with `-D warnings`,
    `cargo fmt --check`, and each crate's tests alone: x100-core 280, x100-store 95, x100-client 130, x100-mcp 34,
    x100-proto 25, x100-router 44, x100-orch 465, x100d 184, x100-tui 92, x100-app 169, all passed. Not run: the
    ignored tests and the full `scripts/test.sh`.
  - The orchestrator's run, 2026-12-11. On 6d435ebd before the repair: `scripts/test.sh` 1,931 of 1,931, doc
    tests, clippy and fmt pass; an independent review then found the restart bug and the hidden open cards above.
    On fb2cdb46 after the repair: `scripts/test.sh` 1,947 of 1,947 (40 skipped, none for a missing prerequisite),
    doc tests, clippy and fmt pass, under the load guard, which never paused. `merge_lead_view` is kept as
    `interleave_lead_chat` by the orchestrator's call, reported to the owner: it places the lead's own run rows,
    which are not in the lead thread, and it no longer hides open cards. Open for the owner: an admission refusal
    card (no stored state to draw it from). Not verified on macOS.

- **K6c, needs as cards in the lead thread (2026-12-10).** On `t3/9889e09b` from 305209f3, by `brief-k6c.md`
  and the owner's decisions of 2026-12-10.
  - What waits for the builder and is not in the dock is a card the daemon writes into the project's lead thread
    (`ItemBody::Need`, `x100_core::need`), in the commit that raised the need, and writes again in place when it
    ends, with how, by whom and when (`x100-store` `needs.rs`, `EventLog::commit_with_items`). An open card is
    never written twice. A blocked harness's card is written in every project that allows the harness and
    settles in all of them (`EventLog::set_outside_needs`, fed by each project loop from the daemon's log).
  - The Needs you list is gone from the app, the terminal interface, `x100_client::waiting` (`Across`, `Watch`)
    and the docs. Both clients draw cards with the list's actions (`waiting::press`, `waiting::go`); a settled
    card has none. The sidebar and the terminal's projects list show each project's open count, cards plus dock
    (`waiting::Open`); a click scrolls to the oldest open card or opens the dock. Stop everything moved to the
    daemon settings page in the app and to X twice on the terminal's projects list. All marked
    **proposed (K6c)** where the brief left the choice.
  - `needs.open` returns a project's open cards. The MCP's `inbox` and `x100 waiting` read them through
    `waiting::inbox`, with the dock's items from the fold.
  - **Not done, needs the owner:** `merge_lead_view` stays. It holds no needs; it puts the project lead's own
    run rows between the lead thread's posts, and the lead thread does not store them, so deleting it would take
    the lead's words, tool calls and K6b's delegated rows out of the chat (ARCHITECTURE, "Accepted exception").
  - An admission refusal has no waiting kind, so it has no card. A merge held by the review setting stays in the
    dock as a merge.
  - Tests. New or rewritten, each reading types the base does not have, so they do not build on it: x100d
    `each_need_is_one_card_in_its_projects_lead_thread_and_settles_in_place` (a card per kind at its time, in
    place, no duplicate, `needs.open`), the two `needs_leases` tests (a harness card in two projects, settled in
    both), card assertions in x100-orch's after_merge, capacity, failures, merge_review, reflection and
    review_runs tests, x100-mcp `inbox_lists_an_open_card_and_not_once_it_is_settled`, the terminal's
    `tests/cards.rs` (4) and the app's `tests/cards.rs` (5) and stop-everything test. Stored-log fixtures
    regenerated as `570b3aa2` with a `needs` scenario; the round trip passes.
  - Screenshots: `cards.png`, `sidebar-count.png`, `tui-cards.png`, `tui-projects-count.png`,
    and those of `capture.sh`, `capture-agent-pages.sh` and the three terminal agent pages. `needs.png`,
    `needs-notified.png` and `needs-stopped.png` are deleted. Drawn again from this build and each looked at:
    the review, access, activity, chat-pick, daemon-settings, fix-subagents, questions, reflection, roadmap,
    stale, tasks-view and threads shots. `capture-review.sh` and `capture-access.sh` no longer click the removed
    row: a held merge or a grant is reached through its dock item, and every step waits on `x100 waiting`,
    `x100 log --until`, `x100 chat --until` or a settled screen, not a fixed sleep. The tasks-view and roadmap
    scripts wait for today's log words and use today's layout. `lib.sh` holds the one set of window, wait and
    shot helpers and names the binaries' folder as `${CARGO_TARGET_DIR:-$root/target}/debug`. Deleted with
    their pages: `review-needs.png` and `access-needs.png` (the Needs you list), `files-comments.png` (the Files
    tab) and `activity-fold-button.png` (now `activity-following.png` and `activity-folded.png`). Not drawn
    again: `capture-capacity.sh`, `capture-dogfood.sh`, `capture-e2e.sh`, `capture-log.sh` and
    `capture-reuse.sh`.
  - No file over 1,000 lines grew. Split out to make room: `x100-core` `thread/view.rs`, `x100-orch`
    `pack/tail.rs`, `x100-mcp` `calls/wait.rs`, and in tests x100d `methods.rs`, x100-mcp `builder/inbox.rs`,
    x100-orch `common/recording.rs` and x100-proto `samples/parts.rs`. The orch tests that checked a need in the
    old list now check its card instead.
  - Checked on Linux under WSL2, not verified on macOS: `cargo build --workspace`, clippy with `-D warnings`,
    `cargo fmt --check`, and each crate's tests alone: x100-core 280, x100-store 94, x100-orch 465, x100d 183,
    x100-client 129, x100-mcp 34, x100-proto 25, x100-router 44, x100-tui 87, x100-app 161, all passed. Not run
    here: the ignored tests (real providers, the store's lock helper) and the full `scripts/test.sh`.
- **K6b repair batch (2026-12-10).** On `t3/048fef21` after 979b6499, by `repair-k6b.md`, as new commits.
  - A window that opens on a daemon of another build named it every time: the old daemon's close reached the
    session as a lost connection before the handshake failed, which set the link Down. A link that was never up
    now stays Connecting until the handshake answers (`session::Link::after`, unit test
    `a_link_never_up_stays_connecting_when_the_daemon_closes_before_it_answers`).
  - The side panel takes the main panel's place instead of squeezing it; close, "Open in Agents" or opening a tab
    brings the main panel back. Each stack entry keeps its pane, so Back keeps the scroll. `refs::resolve` is the
    one place a reference becomes a place. An `agt_` id is a link only when the agent has a run. A pane drops its
    parsed messages when Team or Tasks change, so a run id written before its run was known becomes its name.
    `team_view::RUN_STACK_DEPTH` (eight) caps both clients' stacks, and a tab key clears the terminal's.
  - Build output is back, as a dim `builds 12.3 GB (over the 30.0 GB cap)` suffix on each run's tree row in both
    clients (`team_view::builds`).
  - Dead code removed: `refs::on_ref`, `ThreadPane::pick_run`, `ThreadUi::pick_run`,
    `ThreadController::select_run` and its reveal state, `RunNode::title`.
  - The Delegated row moved because the transcript's tool call and the gate's action steps are two writers to one
    thread and arrived in either order (seen on three daemon runs). The desk now waits for the connection to
    ingest what it has before it carries a call, released if the lease closes, and the supervisor gives a call's
    output before the daemon call. `capture-agent-pages.sh` waits on the log and on a settled screen (two grabs
    that differ by no more than a caret) and gave the expected four pages on three runs. One difference remains
    between runs: on the fake clock a task's work and review leases start in the same millisecond, so the step of
    its merge is written to either run's thread (`action_thread_target`); it is reported, not changed.
  - Tests added, each failing before its fix: app `a_run_whose_agent_has_build_output_names_it_at_the_end_of_its_tree_row`,
    `a_run_link_drawn_in_a_lead_message_opens_its_run_beside_the_chat` (a click on a drawn link),
    `a_native_subagent_in_the_lead_chat_opens_in_the_side_panel`,
    `a_run_named_before_the_client_knows_it_is_named_by_its_label_once_it_does`, and widths and Back in the
    delegated-row test; terminal `a_run_whose_agent_has_build_output_names_it_at_the_end_of_its_tree_line`,
    `runs_opened_one_from_another_are_capped_and_a_tab_key_closes_them`; orch
    `an_x100_call_is_in_its_thread_before_the_gates_record_of_it`.
  - Screenshots captured again from this build: the four of `capture-agent-pages.sh`, all of `capture.sh` (its
    tab offsets are right) and of `capture-reflection.sh`. The README shows `agents-tab.png` in place of the
    removed `team.gif`.
  - Checked on Linux under WSL2, not verified on macOS: `cargo build --workspace`, clippy with `-D warnings`,
    `cargo fmt --check`, and the tests of x100-client (129), x100-app (157, one ignored real-provider test not run),
    x100-tui (86), x100-mcp (33), x100-harness (150), x100-orch (465) and x100d (183, ignored real-provider tests
    not run), one crate at a time, none skipped for a missing prerequisite.
  - The orchestrator's run, 2026-12-10. On 979b6499 before the repair: `scripts/test.sh` 1,916 of 1,917, doc
    tests, clippy and fmt pass; the one failure was the other-build window above (it passed 30 of 30 alone). On
    d6792057 after it: `scripts/test.sh` 1,925 of 1,925 (40 skipped, none for a missing prerequisite), doc tests,
    clippy and fmt pass, under the load guard, which never paused. An independent review read the diff before the
    repair; the batch answers its findings. Open: `crates/x100-app/tests/agent_terminal.rs` is 1,434 lines and
    should be split. Not verified on macOS.

- **K6b: the Agents tab, the side panel and run links (2026-12-10).** On `t3/048fef21` after cc234ef7, by brief
  K6b. The Team tab is now the Agents tab in the app and the terminal interface (owner, 2026-12-05 and
  2026-12-10; plan of record section 19.2).
  - The tab is the lineage of runs as a tree from the project lead, expanded at first, built by
    `x100-client::team_view::tree` from the fold's run rows (the rows `runs.list` returns). Each node is named by
    its task's title, "Review of T-n" for a review run and "Lead" for the lead's own run (**proposed (K6b)**), with
    its state as a word and a dot, and no faces. A node folds and stays folded for the session, across tabs.
    Selecting a node opens that run's thread (`ThreadController::for_run`), under one header line: title, task link,
    model, status. The agent header, its Skills and Events buttons and the reflection pane are gone
    (`x100-app/src/team/row.rs`, `reflection.rs`, and in the terminal `views/agent.rs` and `agent_edits.rs`).
    Skills stay readable and writable with `x100 skills` and the MCP server. The raw terminal is offered only for a
    run that has one. The Tasks tab is unchanged; a task's run still opens its thread, now in the Agents tab.
  - App: a delegation's row in a thread (`thread_view::Item::Delegated` now carries the run the `delegate` call
    started), a subagent's row or a run link in the lead's chat opens the run in `side::SidePanel` beside the chat,
    with back, close and "Open in Agents" (promote). Another opening replaces it; a task link in the panel goes on
    its stack. `markdown::Ref::Run` makes a `run_` id a link; an `agt_` or `run_` id in any thread opens the run.
  - Terminal: the same openings, and Enter on a message that names a run or agent, replace the view with the run's
    thread on a stack of run views; Esc goes back through it to the tab and place it started from. `w` on a run
    still shows its agent's waits and jobs.
  - Tests, each failing on cc234ef7, where `Tab::Agents`, `side`, `team_view::tree`, `ThreadPane::run`,
    `ProjectUi::runs`, the terminal's `App::open_run`, `Ref::Run` and `delegated_runs` do not exist. App
    (`tests/agent_pages.rs`): the tab is the lineage from the lead named by task and a folded node stays folded
    after a change of tab; a delegated row in the lead's chat opens its run beside the chat, with back, close and
    promote; a run or agent reference opens that run. App (`agent_terminal.rs`): a run opens on its own thread
    with none of its agent's other runs; the raw terminal is offered only for a run with a terminal. App
    (`output.rs`, `window.rs`): no Skills or Events buttons. Terminal (`tests/agent.rs`): the same tree and fold;
    a delegated row in the chat replaces the view and Esc returns; a run named in a message opens it, and a run
    with no terminal offers none; a task's run opens and Esc returns to the task's thread. Terminal
    (`threads.rs`): each run of an agent opens on its own thread and its subagent opens over it.
  - Removed with the panes: the app's `tests/reflection.rs` and the terminal's skills page tests in `shelf.rs`
    (its CLI skills test stays).
  - Screenshots in `crates/x100-app/screenshots/`: `agents-tab.png`, `agents-run.png`, `agents-folded.png` and
    `side-panel.png` from `capture-agent-pages.sh` (rewritten for the new layout; it reads the binaries from
    `$CARGO_TARGET_DIR`), and `tui-agents.png`, `tui-agent-thread.png` and `tui-thread-subagent.png`, the terminal
    screens the pty and threads tests write under `X100_SCREENS`, drawn as text with ffmpeg (no colour). The
    delegated row's place in the lead's chat moves by one row between runs, as the delegation's x100 outcome lands
    before or after it; the script clicks where it lands on most runs. The wider "Agents" label moves the tabs to
    its right by 11 px: the scripts that click tabs by position were moved by that much and not run again, and
    `capture-reflection.sh` no longer opens the removed pane. With the side panel open at 1,400 pixels the main
    panel is narrow, and the Agents tab's thread column beside the tree is cramped.
  - Checked on Linux under WSL2, not verified on macOS: `cargo build --workspace`, clippy with `-D warnings`,
    `cargo fmt --check`, and the tests of x100-client (130), x100-app (151, one ignored real-provider test not
    run), x100-tui (84), x100-mcp (33) and x100d's `threads` (11, the only x100d test that reads what changed), one
    crate at a time, none skipped for a missing prerequisite. The full `scripts/test.sh` is the orchestrator's.

- **K6a: one thread controller in `x100-client`, and the client files split (2026-12-10).** On `t3/a0fb817e` after
  7dc3ca80, by brief K6a (S3b and the K6 split). A refactor with no visible change: no new UI, no protocol change,
  no stored-shape change.
  - `x100-client::thread_controller::ThreadController` holds what the app's `team/threads` pane and the terminal's
    `thread.rs` each did: the run listing, the shown and pinned run (selected by its `ThreadKey`), the trail into a
    subagent and back, fold keys, older pages, follows and the lead stream. The app's pane is still opened for an
    agent; keying it by run, so the Agents tab can open a run directly, is left to K6b, which does it. Each client
    implements its `Adapter` and keeps drawing, input, invalidation and the raw terminal (the app's
    `team/threads/mod.rs` went from 976 to 735 lines, the terminal's `thread.rs` from 764 to 481). One follow
    loop replaces the four copies, with the back-off both had (0.5 s doubling to 30 s, from the last row). The
    terminal's tasks are now `tokio_util::task::AbortOnDropHandle`s, so dropping a follow stops it as the
    hand-written aborts did.
  - Where the two differed, each keeps its own rule as a guard in its adapter: the app reads no older page after
    a failed read until scrolled to the top, the terminal none while the raw terminal is shown. Opening a subagent
    pins the run that owns it in both (the app set that pin in its pane before the controller's `get_or_insert`).
  - Controller tests in `x100-client` (`thread_controller/tests.rs`, 11) include the four parity cases: returning
    from a child, switching pinned runs, retrying a follow (the loop on a scripted opener: delays, the cursor it
    resumes from, the notices), and an older page arriving after a switch.
  - Split into modules under 1,000 lines: `thread_view.rs` 1,684 to 600 (with `group`, `runs`, `tests`,
    `post_order_tests`), `wording.rs` 1,160 to 912 (with `project`, `tasks`), `settings/mod.rs` 1,528 to 741
    (`connect`, `draw`), `tasks.rs` 1,330 to 720 (`draw`), `model_picker.rs` 1,327 to 906 (`draw`), `select.rs`
    1,191 to 959 (`text`), `input.rs` 1,001 to 880 (`field`). The moved code is unchanged apart from module
    wrappers, visibility and imports. Integration test files over 1,000 lines (`x100-app/tests/held.rs`,
    `agent_terminal.rs`, `x100-client/tests/roadmap.rs`) are left whole. `merge_lead_view` is unchanged.
  - Two `x100-client` unit-test builders, of a run's `ThreadInfo` and of a run's `ThreadItem`, are shared in
    `fixtures.rs` now that the controller's tests make a third copy. One terminal test helper reads `path()`
    where it read the field.
  - Checked on Linux under WSL2, not verified on macOS: `cargo build --workspace`, clippy with `-D warnings` on
    the three client crates, `cargo fmt --check`, and the tests of x100-client (123), x100-tui (87), x100-app (149,
    one ignored real-provider test not run), x100-mcp (33) and x100d (183, seven ignored tests not run), one crate
    at a time, none skipped for a missing prerequisite. The full `scripts/test.sh` is the orchestrator's.
  - Fixed after an independent review of b53a3262 (accepted with fixes). Opening a subagent takes its call apart
    from the row's key: the app passes the subagent's own call, the terminal reads it back from the row key with
    `thread_view::subagent_call`, beside where that key is made, so a row without its run's prefix no longer opens
    a child keyed by the whole row. `tokio-util` is pinned to 0.7.11, the first with `AbortOnDropHandle`. New
    tests: a child of a run beside the shown one pins that run, with and without another run pinned (it fails with
    the pin kept as `get_or_insert`, the app's old controller-level rule, when run 2 was pinned); a row without its
    run's prefix opens the call it names (it fails with the call derived from the row, which gave
    `lead:subagent:toolu_c`); and `subagent_call` reads back what `items` keys.
    Checked again on Linux under WSL2: x100-client 126, x100-tui 87 and x100-app 149 (one ignored test not run)
    passed, one crate at a time; workspace clippy with `-D warnings` and `cargo fmt --check` clean.
  - The orchestrator's run, 2026-12-10. On b53a3262 before the review fixes: `scripts/test.sh` 1,911 of 1,911, doc
    tests, clippy and fmt pass. On 0238cdc8 after them: `scripts/test.sh` 1,914 of 1,914 (40 skipped, none for a
    missing prerequisite), doc tests, clippy and fmt pass, under the load guard, which never paused. Not verified on
    macOS.

- **The builder's answer to a Review run that cannot see the work, repaired after review (2026-12-10).** On
  `t3/e7057827` after 61ea1ad0, by the five fixes an independent review of 61ea1ad0 required.
  - The builder's cancel has the consequences of any discard: one function, `tools::curate::nothing_lands`, now
    serves a task cancel, a Review run's discard and the builder's cancel (the task goes back to the agent it was
    handed from, and the assignee's active branches are discarded).
  - `InboxItem::Reviewed` carries `by`, so a delegator reads that the builder decided a task whose Review run could
    not see the work, not the Review agent's name (**proposed**). `review` from a run that waits on the builder is
    refused, so who decided is known from the run.
  - MCP `inbox` settles such an item with `look_again` or `review_report`.
  - K5d's retirement holds without exception: `turns::close` ends the waiting run's lease with
    `RetireReason::WaitsOnTheBuilder` (**proposed**), a look again opens a new lease on the same run, and the
    builder's accept or cancel retires the Review agent in its own commit.
  - PRODUCT and ARCHITECTURE mark as decided only what the owner said; the tool, method, event, fold names and the
    no-nudge and no-stuck-notice rules are **proposed**. The fold now refuses a second `CannotSee` while one waits,
    and a look again that names another task.
  - Tests: `review_runs.rs` gains a builder cancel test and checks the reviewer retires in the builder's decision
    commit, the lease ends with the turn, and the delegator's text; `x100-mcp` `view.rs` checks the settle line;
    `x100-core/tests/waiting.rs` checks the two new fold refusals. Undoing each fix fails its test. Fixtures written
    again by `scripts/save-stored-log.sh`, since `Reviewed` changed shape.
  - Checked on Linux under WSL2, not verified on macOS: the build, clippy, fmt, and each changed or reading crate's
    tests one at a time. The full `scripts/test.sh` is the orchestrator's.
  - The orchestrator's run, 2026-12-10. On 61ea1ad0 before the repair: `scripts/test.sh` 1,898 of 1,898, doc tests,
    clippy and fmt pass. On 40ce88b1 after it: `scripts/test.sh` 1,900 of 1,900 (40 skipped, none for a missing
    prerequisite), doc tests, clippy and fmt pass, under the load guard, which never paused.

- **A Review run raises work it cannot see to the builder (2026-12-10).** On `t3/e7057827` after a63fa1f9, by the
  owner's decision of 2026-12-10, "Reviewer raises it to you", which settles the gap K5d left open.
  - A Review run says it cannot see the work with `cannot_see { task, what }`, a tool offered only to Review runs
    (`tools/catalogue.rs`, `tools/work.rs` `cannot_see`). It is not a verdict and ends the turn: one event,
    `RunEvent::CannotSee` on the run, and the task stays In review. A separate tool, so `review` stays a verdict
    every time with a required `verdict` (**proposed**).
  - The builder gets one item, `Stuck::CannotSee { task, run, what }` (`inbox`, `x100 waiting`, the app and the
    terminal, with Look again, Approve, Cancel and Look at the agent), and the lead thread one card,
    `ItemBody::CannotSee`, also on the task thread. No new drawing: the clients show it as they show other items.
  - While the builder holds it the Review run is not nudged or replaced (`turns::unfinished`), and the delegator
    gets no stuck-review notice (`watchdog::candidates`).
  - The builder answers with `tasks.look_again` (MCP `look_again`), which gives the same Review run
    `InboxItem::LookAgain` with the builder's note, or with `tasks.review` (MCP `review_report`), which now takes a
    task whose Review run waits on the builder. The look-again delivery clears the run's blocker in the fold.
  - The guide, the `review` and `cannot_see` texts, PRODUCT, ARCHITECTURE ("Review runs", the waiting list and the
    merge request text), MCP.md and PROTOCOL.md say to use `cannot_see` instead of `post`.
  - Tests: `review_runs.rs` (a Review run raises it, the builder's item and the lead card, the task In review with no
    `Reviewed`, no nudge, replacement or stuck notice three hours past `stuck_review_after`, then look again in the
    same run, which accepts; the builder accepts through `tasks.review`; the verdict test is the control and raises
    nothing), `watchdog.rs` (a stuck review at the limit, then none once raised), `x100-core/tests/waiting.rs` (only
    the Review run's agent raises it, only the builder answers it). They do not build on a63fa1f9, which has none
    of the new types. Undoing the turns rule fails both new `review_runs.rs` tests, and undoing the watchdog rule
    fails the watchdog test and the look-again test.
  - No stored shape of an existing row changed; new event and item kinds were added, and the `stored_logs` round
    trip passes on the existing fixtures without writing them again.
  - Checked on Linux under WSL2, not verified on macOS: the build, clippy, fmt, and each changed crate's tests one
    at a time (x100-core, x100-store, x100-gate, x100-orch, x100-proto, x100-client, x100-mcp, x100-bench, x100-tui,
    x100-app, x100d) and the readers x100-router and x100-harness. The full `scripts/test.sh` is the orchestrator's.

- **K5e part 1: run-keying (2026-12-10).** On `t3/68d0240d-keying` after 844a8d0c, by the owner's plan of record
  (K5 item 31) and the owner's approval of the rename to `x100/<agent>-<run>` on 2026-12-10.
  - Branches are `x100/<agent>-<run>`, worktrees `.x100/worktrees/<a>-<r>` and checkpoints
    `refs/x100/checkpoints/<agent>-<run>`, named by the run that holds the task (5a9519b4). `Branch`, `MergePlan`,
    `MergePrepared`, `MergeApproved`, `Request::Merge`, `Remade`, `CheckRun` and `TriageFailure` carry the run and
    the task (`MergeKey { run, task }`), and a merge's scratch directory and check log are named by the run. The
    builder's `merges.*` methods still take a task. Behaviour is otherwise unchanged.
  - The merge tests were edited mechanically in 5a9519b4, not run unchanged: `matches!` patterns on the merge events
    gained the run, `merge_of` was renamed `task_merge`, and branch and worktree names are looked up by run.
  - Stored shapes changed with no migration, and the fixtures were written again (4e73b427).
  - The documents changed in a commit of their own after 4e73b427: ARCHITECTURE and DOGFOOD.
  - Tasks on and off per project is built on `t3/68d0240d` (bf87440c, 9456f3fe) and held there, unmerged, by the
    owner's decision of 2026-12-09 that it is later.
  - Checked: the PROTOCOL.md test and `cargo fmt --check`; the orchestrator runs the full suite. Checked on Linux
    under WSL2, not verified on macOS.
  - The orchestrator's run, 2026-12-10, on cbe059e7: `scripts/test.sh` 1,894 of 1,894 (40 skipped, none for a
    missing prerequisite), doc tests, clippy and fmt pass, under the load guard, which never paused. An independent
    review of the whole of K5e found the run-keying commit mechanical, with no assertion removed or weakened.

- **K5d repair, after review (2026-12-10).** On `t3/12578093` after 33e1fe4c, the eight fixes an independent review
  of K5d asked for.
  - A Review run whose turn ends with no verdict is nudged in a review's own words, and after
    `turns_without_progress` such turns its run, lease and agent end and a fresh Review run gets the report in the
    same commit, once per report (`turns::review_replaced`). The fresh run's start pack says a run before it closed
    with no verdict. A second silent run stays, and the watchdog's text to the delegator now names only what it can
    do: cancel the task, or carry on. Tests: `review_runs.rs` (nudged then a verdict; silent, then a fresh run gives
    the one verdict the delegator hears) and `watchdog.rs`, which now asserts the replacement before the delegator is
    told. The Fernleaf fixture's launch copy Review run is opened and not yet started again, with no turn.
  - A Review agent retires in the commit that ends its turn, with its lease, and the watchdog's immediate rule for
    review-only agents is gone. `fernleaf` `the_run_is_the_same_every_time` passed 20 of 20 in repeated runs at a
    load near 2. It was not run on e2948af3 for comparison, and no stress loop was run.
  - `Reviewed` carries the Review run and the verdict, and its text reads them from the item, so a later report does
    not change it (`pack/items.rs` `reviewed`; test in `pack/tests.rs`). Stored shapes changed with no migration, and
    the fixtures were written again.
  - A Review run ranks as in flight, so an allowance window holding new work never holds it (`x100-router`
    `rank.rs`; test in `x100-router/tests/capacity.rs`; x100d's `capacity` test now has the review run at once and
    queues Dev's turn to hear the verdict).
  - The fake harness adds its shared accepting review turn only to a script with no review turn of its own, so an
    explicit review turn that fails to match fails its test. Six orchestrator scripts and the roadmap screenshot
    script got an accept turn of their own, and `evidence.rs` again checks that each Review run saw the recording,
    by a post each makes.
  - Texts: accepted work lands on main, and the Review run, not the delegator, reviews (tool descriptions, guide,
    `observe`, `curate`, `builder`, ARCHITECTURE, PRODUCT). A Review run's refusals for other tasks name what it
    tried, and a test covers every refused tool. Work a reviewer cannot see is an x100 blocker for the builder again,
    as the owner decided. The owner's Q3 answer is cited where decided paragraphs changed.
  - Checked on Linux under WSL2, not verified on macOS.
  - The orchestrator's run, 2026-12-10. On 33e1fe4c before the repair: `scripts/test.sh` 1,889 of 1,889, doc tests,
    clippy and fmt pass. On 0a47159a after it: `scripts/test.sh` 1,894 of 1,894 (40 skipped, none for a missing
    prerequisite), doc tests, clippy and fmt pass, under the load guard, which never paused. Open: a Review run can
    post only on its task, so how "work a reviewer cannot see" reaches the builder as an x100 blocker is not built
    yet (a question for the owner).

- **K5d: Review runs (2026-12-10).** On `t3/12578093` after e2948af3, by the owner's plan of record (K5 items 25 and
  28 and the K5d brief).
  - A report no longer goes to the delegator. In the commit where a task enters In review from a report on a task an
    agent delegated, x100 mints a fresh agent named "Review of T-012", opens a Review run for it with the task bound
    and the delegator's run as parent, and delivers the report to it (`tools/work.rs` `review_opened`). Its verdict is
    final. The delegator hears `Reviewed`: after `Merged` on an accept, at once on a send back or a discard
    (`tools::merged`, `tools::review`). `review` is offered only to a Review run, for its own task. A task the
    builder delegated is still reviewed by the builder.
  - The Review run takes the delegator's tier (`x100-router` `choose.rs`). A send back continues the author's same
    run, a second report opens a second Review run with a new agent, and the Review run closes with its verdict. Its
    checkout is a worktree on a branch of its own at the reported commit (`branches::ready_review`), so a sandbox
    sets up its git as for any task, and its tools read the work: `read_merge_request`, `read_file`, `thread` on its
    own task, processes and evidence. Its agent retires once its lease ends. **proposed (K5d)** for the retirement, the effort and the tool list; see ARCHITECTURE, Review runs.
  - The fold refuses a Review run whose agent is in the task's chain (`Corrupt::NotAReviewer`). The model in
    `verify/takeover.rs` ports the review steps to a Review lease and checks "a task is reviewed only by a Review run
    whose agent is not its author's" (refuted when any agent may review, seeded through `Machines`) and "at most one
    open Work run per task".
  - Item 25 was already on main: `need_parents` uses the scoped query and `Scope::allows_item` and
    `allows_run_record` were gone (44c92368, 718f3021).
  - No delegator reviews are left in the scripts. The fake harness refuses a `review` step in a turn not matched on
    `PURPOSE: review` at load, and inserts one shared accepting review turn after a script's own review turns. The
    shared test world fails a test that logs a refused `review`. Scripted `review` calls: 151 in 55 files on
    e2948af3, 10 in 6 files after (the shared turn, the loader's test and eight explicit Review run verdicts). The
    accept steps were removed by `rewrite_reviews.py`, kept with the build's briefs; the rest were moved by hand.
  - New tests that fail on e2948af3: `x100-orch/tests/review_runs.rs` (the Review run of a fresh and of a reused
    author reads its task's note and report and none of the author's thinking, text, tool result or uncommitted file,
    and is refused the author's run by key and by id, the lead thread, a sibling task's thread, a run it did not open
    and its parent, while the delegator's Work run finds the needle; the delegator hears each verdict and never the
    report, cannot review, hears a send back before the author reports again and an accept after the merge; a second
    report opens a second Review run; both close), `review_sees_work.rs` (the Review run reads the merge request),
    `router.rs` `a_review_run_takes_its_delegators_tier_not_its_authors`, and the harness loader's refusal.
  - Stored shapes changed with no migration (`InboxItem::Reviewed`): the fixtures were written again, and the round
    trip passes.
  - Found by the other crates' tests and fixed here. The terminal interface's log and budget pages give an agent's
    name 16 columns and a space, so "Review of T-002" shows whole and no longer runs into the event's text. The
    Fernleaf fixture gives the launch copy's Review run one turn with no verdict, so the fixture ends with no item
    waiting, as on e2948af3. The benchmark runner read the log in one page, and the daemon caps a page at 1,000
    events: the evolving climb run passed that with the Review runs' events and lost its last reflection's start, so
    the runner now reads every page (`x100-bench` `team.rs` `whole_log`). The screenshot scripts and the app's
    fake-provider run give their Review runs the verdicts the delegators gave, and their delegators act on
    `Reviewed`.
  - Open: `fernleaf` `the_run_is_the_same_every_time` failed once in a full `x100-orch` run and diverged in 2 of 7 runs
    under 32 busy loops, where e2948af3 passed 6 of 6 under the same load. At the day's clock jump a watchdog job that is due can retire
    agents before the connection loop retires the project lead's old lease, or after it; e2948af3 has the same two
    loops, and Review agents add watchdog wakes. Not fixed here.
  - Open: `x100-orch` `spec_links` `a_link_to_a_heading_committed_only_on_the_callers_branch_is_stored_as_written`
    failed once in a full run, 0.3 s in, with Tech's branch missing the spec Tech's script commits before it delegates.
    Only the project lead, Tech and the worker had connected, so no Review run had started. It passed 6 of 6 alone and
    in three other full runs. Not fixed here.
  - Checked on Linux under WSL2, not verified on macOS.

- **K5c: one `task` tool, and a task starts on accepted input (2026-12-10).** On `t3/7e2bf6c5` after ecd5b376,
  by the owner's plan of record of 2026-12-08 (K5 items 12 to 17 and the K5c split), with one repair after review.
  - Agents have one `task` tool, `task { raise | read | search | update | cancel | size }` (`TaskOp`,
    `x100-core/src/tool.rs`), in place of six tools. Each operation keeps its old tool's authority and gate rule,
    and a refusal names the operation ("`task` `raise` refused: ...", `x100-orch/src/tools/mod.rs`); the schema
    takes exactly one operation. The start and reassign tools are gone: no tool starts a task or hands one to
    another agent. `message` stays. The builder's surface keeps its names: MCP `update_task`, `set_task_size`
    and `create_task`, and the `tasks.*` methods.
  - x100 starts a task. `connection::prompt_accepted` commits `Started`, by the daemon, with `PromptAccepted` for
    the task the run acts for when it is Pending with the run's agent (`ProjectState::starts_on_accept`); on a
    later turn, with that turn's first accepted output. Items given to a running turn, such as a `wait`'s answer,
    count as accepted input: the `ItemsGiven` commit points the lease at the task its agent now acts for and
    starts it there (`ProjectState::starts_on_given`, `desk/hold.rs`), so a task the project lead raises,
    delegates under, waits on and reports in one turn is In progress before its report. A run that ends before
    acceptance leaves the task Pending and counts no failure.
  - The scheduler is gone: `TaskEvent::Scheduled`, `ProjectState::promotions`, `tools::promoted`, `Slots`,
    `AgentRecord.queued`, `StuckWork::Queue` and the `stuck_queue_after` setting. The commit that makes a task
    Pending delivers it and makes it held by its assignee. A top-level raise, a task the builder creates and a
    reflection are Pending with the project lead at once (`builder::the_leads`). Proposed (K5c): a raise under
    work that has all finished is too, and a task that becomes held while Pending goes behind the work its holder
    is on while a task that starts becomes the one it acts for, so the earliest raised is acted for next and
    priority does not order the lead's held work. A raise under live work is still planned (Open).
  - A top-level raise needs a spec link only while specs are on and a spec file is on record. The raiser may
    still size its raise while it is Pending with the project lead and not started.
  - Deleted with the reassign tool and the scheduler: `queued_delegations` (nine tests), x100-core's `queue` test,
    the reassigned case of `issue_statuses`, the urgent case of `one_slot_tasks`, the reassigned window of
    `reuse`, the message-beside-a-task case of `run_identity` and the watchdog's two queue tests. The restart
    case of `one_slot_tasks` now finishes one task, and x100d's `task_sandbox` plants a second worktree, since no
    agent holds two tasks. Scripts were rewritten by two scripts kept with the build's briefs, then by hand where
    a run's order changed; the benchmark's round turns report the round task.
  - Tests that failed on ecd5b376 or d9c157c2: `x100-orch/tests/started_on_accept.rs` (a delegated task starts
    in its accept commit; a crash before acceptance leaves it Pending with no failure, and after acceptance it
    is taken over; the lead's top-level raise and a builder's task start on the lead's next accepted prompt; a
    raise while at work waits behind that work; a raise worked in one turn starts on its wait's answer), and in
    `x100-orch/src/tools/tests/tree.rs` the spec rule with its controls, the operation names in refusals and the
    raiser's size.
  - The review's run found three `x100-router` failures, which the first run had not covered: the router reads
    the task a connection acts for, and a second task given to an agent stayed behind its first. A task that
    starts now becomes the one its holder acts for; with that rule taken out the three fail again.
  - Stored shapes changed with no migration: the fixtures were written again, and the round trip passes.
  - Checked on Linux under WSL2, not verified on macOS. The counts are in the build's report; the full suite is
    the orchestrator's.
  - The orchestrator's run, 2026-12-10. On d9c157c2 before the repair: `scripts/test.sh` 1,881 of 1,884, the three
    failures in `x100-router` (`choice` and `upkeep`, a task's effort and models not read), doc tests, clippy and fmt
    pass. On f81b7d4b after it: `scripts/test.sh` 1,883 of 1,883 (40 skipped, none for a missing prerequisite), doc
    tests, clippy and fmt pass, under the load guard, which never paused. Open: a Reflect now reflection is still
    reported while Pending with no `Started`, since the lead's turn acts for the task it is on.

- **Fixes from the Fourier end-to-end run (2026-12-10).** On `t3/fec31d36` after b147bca5. The run took a project
  from an empty folder to merged on main in about 7.5 minutes and showed five problems; each is fixed with a test
  that failed before the change.
  - A login refused for payment is remembered. Codex's 402 ("unexpected status 402 Payment Required") and Claude
    Code's `billing_error` are `ProviderFailure::PaymentRefused` (`x100-harness::failure`; Codex gives the 402 no
    error code, so the status is read from the message), which blocks the harness as `Blocked::PaymentRefused`
    through the existing harness block. A block that belongs to a login (a refused key or payment, no login) now
    holds every harness on that login (`route::block`, `Account::of`), the builder's list shows one item per login
    at once, naming the harness and the login's directory, and its tries wait `PAYMENT_REFUSED_WAIT`, an hour,
    each time (`Blocked::retry_floor`). What clears it: a turn that completes on any harness of the login clears
    that harness's block and every login-wide block on the login, even when its own harness was not blocked
    (`x100_router::unblock`); the hourly try or a sign-in (the login files change, which brings the try forward)
    brings that turn about. A credential added, replaced or rescoped clears every refused key or payment. An edit
    to a harness clears that harness's block alone, since the edit may move it to another login. A rescan that
    changed what it found clears every block. `x100d` `needs_leases`:
    `a_login_refused_for_payment_is_passed_over_by_the_next_agent_and_told_to_the_builder_once` (the second
    agent, another project's lead, has no refused launch; one item, notified at once) failed with the 402
    unclassified as on main (no item was ever listed) and passes 5 of 5;
    `a_stalled_connection_fails_over_for_its_agent_only_and_the_next_agent_tries_it` holds today's per-connection
    failover for a failure that may not repeat (it passes before and after). `x100-harness`
    `a_refusal_for_payment_is_told_apart_from_a_refused_key_in_each_harnesss_words` failed on main's classifier;
    `x100-orch` `retry::tests::a_block_with_a_floor_is_tried_no_sooner_than_it_each_time` is new.
  - Repairs after review (2026-12-10). Codex's 402 is read from the message only when `codexErrorInfo` says
    nothing, so a structured 429 whose text mentions 402 stays `RateLimited` (the classifier test's new case
    failed on ff4a045c). A refused payment from a connection whose login file was replaced since it started
    blocks nothing, as for a refused key (`x100-orch` `connection::end::tests::
    a_refusal_for_a_key_or_payment_on_a_login_replaced_since_does_not_block` failed with the `KeyRefused`-only
    check). The block and its clearing are `x100_router::block` and `unblock`; `x100-router` `tests/block.rs`
    puts two harnesses on one login: a payment refusal on one blocks both with one builder item, a completed
    turn on either clears both, a turn on the harness that was not blocked clears its login's block, and a
    missing program neither spreads nor is overwritten nor cleared by the login's turn. Both tests failed with the
    spread reverted and pass with it.
  - `delegate` of a task the caller holds, named as `raised`, hands it on whole as `task: { held }` does, with the
    same refusals (a task with parts is not handed on). Nothing in the documents forbids it: `raised` names no one
    else's work. `x100-orch` `a_task_its_caller_holds_named_as_raised_is_handed_on_whole` replays the run (raise,
    `start_task`, `delegate` as `raised`) and failed on main with "only a raised task that nobody holds".
  - `start_task` by the holder of a task In progress records nothing and says "already ... and yours: nothing
    changed"; any other agent is still refused. `start_by_the_holder_of_a_task_in_progress_changes_nothing_and_says_so`
    failed on main.
  - `report` on a Done task says it is done and merged on main at its commit, that no report follows a merge, and
    that `post` with `to: "lead"` tells the builder (an agent is told to `post` on the thread). The guide and the
    `delegate` tool no longer say a handed-on task comes back to be reported after its accept (the owner's
    decision of 2026-12-02 made its merge Done, and the code did so); the project lead's guide says no report
    follows a merge. ARCHITECTURE's sentence of 2026-12-01 saying the same was brought in line with 2026-12-02.
    `a_report_on_a_merged_task_says_it_is_done_and_how_to_tell_the_builder` and the pack test
    `a_task_handed_on_whole_is_done_at_its_merge_and_the_lead_tells_the_builder_with_a_post` failed on main.
  - The guide's review section tells a reviewer to open what the work produced before accepting: for a page or
    an app, its recorded evidence and the page served from the scratch checkout, used as a person would; for code,
    the diff and its tests run. `every_agent_reads_the_work_it_reviews_and_names_the_hard_inputs` failed on main's
    guide.
  - Checks. `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and
    `cargo fmt --check` pass. Nextest one crate at a time with the profile `scripts/test.sh` uses, after the
    repairs: x100-core 279, x100-harness 148, x100-client 112, x100-orch 458, x100-router 43, x100d 183; before
    them also x100-store's `stored_logs`.
    The nextest skips are `#[ignore]` tests; none skipped through `X100_SKIP`. No stored shape changed (two new
    enum variants), so no fixture was regenerated. Not run: `scripts/test.sh` as a whole and the doc tests (the
    orchestrator runs them). Not verified on macOS.
  - The orchestrator's run, 2026-12-10. On ff4a045c before the repairs: `scripts/test.sh` 1,886 of 1,886 (40
    skipped, none for a missing prerequisite), doc tests, clippy and fmt pass. On efe338d1 after them:
    `scripts/test.sh` 1,889 of 1,889 (40 skipped, none for a missing prerequisite), doc tests, clippy and fmt
    pass. Both on Linux (WSL2) under the load guard, which never paused. Not verified on macOS.

- **Follow-ups after the objective removal (2026-12-09).** On `t3/491d1727` after 2191add3, four parts with the
  owner's decisions of 2026-12-09.
  - A new project's first task is never blocked by specs. While specs are on and neither main nor the caller's
    committed branch holds a spec file (a Markdown file with a heading under the spec folder), a top-level
    `raise_task` needs no link (`x100-orch::specs::on_record`, `tree::raised`). Once one exists, a raise without a
    link is refused naming the spec files. A link to a missing file or heading says to write it in the checkout,
    commit it on the branch and raise the task again; the spec lands on main with the task's merge. The project
    lead's guide says it may write a spec on its branch before the task that links it. The start pack counts spec
    files as the raise rule does, on main and the agent's branch: with none it says "Until the project has a spec
    file, a task at the top of the tree needs no spec link", and only the project lead's pack adds that it may
    commit one on its branch first. A refusal's example link is the first heading of the first spec file. Tests in `x100-orch` `spec_links` (three, each failed
    on 2191add3) and `pack::tests` (failed on the old pack).
  - A builder's new task wakes an idle project lead. `builder_issues::create` delivers the notice as a waking item
    when the task is not assigned to the builder and the project lead is planned, idle or at work, so a task
    created mid-turn starts the next turn; created while the lead holds a wait, it is passive and the end of the
    wait gives it with the items that ended it. `x100-orch` `builder_task_wakes` has three tests: the first
    failed on 2191add3 (the lead never woke) and on 4b18d765 (the task raised mid-turn was never taken up); the
    builder-assigned and waiting cases passed on 4b18d765 too. All pass 5 of 5. The benchmark runner gives each round with `tasks.create`, titled "Round
    N: raise B, flat for F" and asking the text solo gets; the product build's fake project lead takes it up with
    `start_task`. The climb test now asserts a team run records no `Corrected` signal: it failed on the old runner
    (4 in the evolving run) and passes. The bench profile's 15 tests pass with their expected numbers unchanged.
  - Lighter test runs. The daemon's runtime has four worker threads and its relay one; every multi-thread tokio
    test, the test runtimes of the app and terminal interface, and `x100-mcp` and `x100-bench` have two
    (`x100_client::runtime`). 23 x100d test binaries and x100-mcp's
    `builder`, whose fake connections start bubblewrap sandboxes, joined the `sandbox` nextest group. On x100d's
    tests, from a load under 5: peak threads for the user 815 before, 613 and 511 after; peak running/total
    tasks in `/proc/loadavg` 32/2750 before, 11/2686 and 15/2496 after; peak one-minute load 12.0 before, 5.8 and
    4.6 after; nextest's time 110 s before, 94 s after. The first after run had two known flakes
    (`archive_unarchive_and_delete_project_respects_remote_cleanup_scope`,
    `a_reference_works_only_where_allowed_and_the_value_is_found_nowhere`, both recorded failing once before);
    the second passed 181 of 181.
  - The store's crash test. The test's writer named each thread item `appender:{i}:{ms}`, with `i` restarting in
    each killed child and `ms` from the wall clock, which on WSL2 steps back about 3.5 s every 30 s or so. A
    repeated name is the same item to the store, which returns the earlier item's position, as designed, so the
    test saw a number far below the one it expected. The writer now names each item by the sequence number of
    the event it committed just before, which no later child can repeat. The test passed 50 of 50 alone after the change (989 s, so many clock steps fell inside its runs).
    The cause is inferred, not shown. With the old writer put back, the test failed 2 of 12 runs (item position
    5825 where 8013 was expected, and 9664 where 10976 was), each run within a few seconds of a step that
    systemd-resolved logged as "Clock change detected"; then it passed 8 of 8, with steps (two about 110 ms apart,
    every 30 s by the monotonic clock) inside 6 of those runs. A step is needed but not enough: a name repeats only
    when a later child reaches the same `i` at the same millisecond. Before the change it also passed 30 of 30.
    The fix holds whatever the cause: each name is now the sequence number of an event committed just before it,
    every iteration commits at least one event, and the store keeps sequence numbers across kills, so no two
    items share a name and the wall clock plays no part.
  - Checks. `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` pass. Nextest one crate at a time through `scripts/test.sh -- -p`: x100-orch 450, x100d 181, x100-mcp 32, x100-tui 87, x100-app 149 (one `#[ignore]` skipped), x100-store 94, x100-bench 24, x100-skills 17, x100-orchestrate 44, x100-recorder 6, x100-sandbox 32 (23 filtered or ignored), and the bench profile's 15. None skipped through `X100_SKIP`. Not run: `scripts/test.sh` as a whole and the doc tests (the orchestrator runs them). Tests left in a capped group of their own though they start sandboxes: x100-tui and x100-app tests (`tui`, `app`), x100d `capacity` (`real-clock`), `terminal` and `sandbox_real` (`real-cli`), `toolchain` (`browser`); groups are exclusive, so moving them would merge two caps. Not verified on macOS.
  - The orchestrator's run of b162f3fc, after the review's repair batch. `cargo build --workspace`, `scripts/test.sh` 1,878 of 1,878 with 40 skipped and none skipped for prerequisites, `cargo test --workspace --doc`, clippy at eight jobs and `cargo fmt --check` pass; the guard never paused it. Not verified on macOS.
  - Checks after the review's repairs. Build, clippy and fmt pass. Nextest one crate at a time: x100-orch 452
    (`builder_task_wakes` 3 of 3 five times; its first test fails on 4b18d765's `builder_issues.rs`), x100-client
    112, x100-mcp 32, x100-bench 24, x100-store 94, x100d 181, x100-tui 87, x100-app 149, and the bench profile's
    15. None skipped through `X100_SKIP`. Not run: `scripts/test.sh` as a whole and the doc tests. Not verified on
    macOS.

- **The objective removed (owner, 2026-12-09).** On `t3/c2975b97` after a727a922. The owner's decision, "remove the
  test and the 'objective' feature", overrides the decided paragraphs of 2026-11-17 that described it.
  - Gone: `x100-core::objective` (the setting, `Direction`, `EvalOutcome`, the round machine and its states), the
    events `ObjectiveSet`, `ObjectiveCleared`, `RoundOpened` and `Round`, the rounds fold, `Project.objective`,
    the score signals (`ScoreRose`, `ScoreFell`, `ScoreStalled`, `Stall`), the triggers `RoundEnd` and `Stalled`
    with their settings `at_round_end` and `when_stalled`, `InboxItem::Scored`, `ProjectRoutine::RoundTime`,
    `Incompatible::RoundOver`, `RoomWait::RoundEnd` and `MachineKind::Round`. In the daemon: the round loop and
    the scorer (`x100-orch::rounds`, most of `eval.rs`), the hidden directory and the store's scrubbing of the
    hidden command, the router's round budget, the start pack's OBJECTIVE section and `projects.set_objective`.
    In the clients: Settings' objective part and the Budget tab's rounds, curve and table in the app and the
    terminal interface, `x100-client::objective`, the wording of the removed events, triggers and items. About
    8,300 lines of code and tests.
  - Reflection now starts by itself only after the builder's task is accepted and on the schedule, with Reflect
    now as before. A new project has the first on and no schedule.
  - The benchmark keeps its climb without the daemon: the runner copies the suite into the run's own `hidden`
    directory, scores main each time the team comes to rest (quiet 3 s on the fake harness, 30 minutes on a real
    one) in a bubblewrap sandbox of its own, and sends the project lead the score as the builder's message, the
    text solo gets as input. No round budget is left anywhere; the pilot's warning about rounds ended by their
    budget went with it. The first fake script left the evolving arm below the fixed one (31.8 against 34.0);
    the repair below gives it a plateau to break.
  - Tests: 63 test functions deleted with the feature, two of them kept in a shorter form under new names
    (`a_reflection_held_alone_queues_as_the_leads_work`, `the_plan_says_where_the_suite_belongs_first`), and the
    summary parser's test moved to `x100-bench`. The bench tests were rewritten for the runner's rounds.
  - Checks. `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and
    `cargo fmt --check` pass. Nextest, one crate at a time: x100-core 279, x100-router 41, x100-store 94 (with the
    new fixtures), x100-orch 446, x100-client 112, x100-mcp 32, x100d 179, x100-tui 87, x100-app 149,
    x100-proto 25, x100-bench 23 in the default profile and 15 in the bench profile (climb, endings, reach, fair,
    suite). None skipped through `X100_SKIP`; `#[ignore]` tests were not run, except `print_reference`, whose
    output PROTOCOL.md holds. The stored-log fixtures were written again as `5d64710d` (11e0b113 deleted) and the
    round trip passes. `scripts/test.sh` as a whole was not run. Not verified on macOS.
  - Screenshots: the `climb-*` screenshots, `capture-climb.sh` and `climb.toml` are deleted. `reflection.toml`
    and `capture-reflection.sh` now play a builder's task that is accepted and reflected on, and the five
    `reflection-*` shots were retaken and looked at. The terminal interface's `settings.txt` and
    `settings-bounds.txt` were written again by its tests with `X100_SCREENS`.
  - Repair, from the independent review's "accept after fixes" (commits 38d926c6 code and tests, 1796704c
    fixtures, then documents).
    - The check command's sandbox is tested again: x100d `check_contained` ports the two deleted eval tests to
      the check command. Five mutations each failed a test and were restored: the network always on, the
      resolver's mount dropped, the builder's `HOME` passed in, no sandbox at all, and the test's folder mounted
      read-write. The network test is in `CANNOT_RUN_NESTED`.
    - Names: `x100-orch::eval` is `command_sandbox`, `EvalBox` `CommandBox`, `eval_box` `command_box`, and its
      removal error names the check or after-merge command.
    - `AutoTrigger` is gone: `SettingChange::ReflectAfterAccepted(bool)` sets `ReflectionSettings.after_accepted`.
      PROTOCOL.md is unchanged by it, since no sample sets it.
    - Round boundaries: the runner's team is at rest only with no agent at work, no agent with an inbox item that
      would wake it and no accepted task waiting to merge, then the quiet time. With the budget spent, no agent
      at work is enough. The fake quiet time stays 3 s: every handoff in a round shows in that state, and a
      reflection after an accepted task opens in the same batch of events as the merge.
    - The fake climb: the runner's message says how many rounds the best has not risen, the project lead names
      its round task by it, and the reflection on the task after two flat rounds hands the work to Product.
      Product builds search and removal, so the product build's fake runs give evolving 8, 15, 15, 15, 21 (area
      34.0, 45.3%, one plateau broken), fixed 8 and 15 five times (34.0, 45.3%) and solo 15 throughout (37.5,
      50.0%). The climb test asserts the plateau broken and evolving ending above fixed; it failed on 03129579's
      runner and script (evolving stayed at 2) and passes now.
    - A summary line is cut at 200 characters, without control or format characters (`review::is_format`, now
      shared with the bench), with a test. ARCHITECTURE's owner's defaults are numbered 1 to 19 again; the
      decided benchmark-runner paragraph is back word for word, and PRODUCT's sentence on the runner's scoring
      is a bullet of its own, proposed.
    - The bench's false correction (the runner started each round with a builder's message, recorded as a
      correction of the project lead's last report) is fixed by the follow-ups below: a builder's new task now
      wakes an idle project lead (owner, 2026-12-09), and the runner gives each round as one.
    - Checks: build, clippy and fmt pass. Nextest one crate at a time: x100-core 279, x100-client 112,
      x100-mcp 32, x100-orch 446, x100-tui 87, x100-app 149, x100-proto 25, x100-bench 24, x100d 181 and
      x100-store 94 with the new fixtures; the bench profile's 15 (climb, endings, reach, fair, suite). Skipped
      only `#[ignore]` tests. Not run: `scripts/test.sh` as a whole, the doc tests. Not verified on macOS.
    - The orchestrator's run of 2191add3: `cargo build --workspace` passes; `scripts/test.sh` passed 1,871 of
      1,872 (40 skipped, none for prerequisites); the one failure was x100-store `crash`
      (`every_event_and_entry_a_killed_writer_reported_is_there_after_reopening`), fixed by the follow-ups below.
      The doc tests, clippy and fmt pass.
- **K5b2 repair batch (2026-12-09).** On `t3/8b9570fa` after ebaebfc4, from the independent review's "accept after
  fixes" and the orchestrator's full run (1917 of 1918), with two owner decisions of 2026-12-09.
  - Scheduled delegations. `ProjectState::over_bounds` is the one check of `max_delegation_depth` and
    `max_open_children`, used by `delegate`, by `schedule` when the job is made, and by `jobs::fired` when it
    fires. A fired `delegate` that is refused, by the bounds or by `reuse_refused`, delegates nothing and puts a
    note in the scheduler's inbox with the reason; a busy scheduled reuse no longer goes to a fresh agent, as the
    plan of record's "takes `reuse` like `delegate`" asks.
  - Eligibility. A reuse is refused while its agent holds a task open or queued for it (`NotReusable::OpenTask`),
    so accepting a run and reusing it in the same turn while `reassign_task` queued a task cannot give the agent
    two runs, and for a run already continued, naming the newest run (`NotReusable::ContinuedBy`).
    `NotReusable::passes` is `is_transient`.
  - Resume. The router prefers a reuse's continued session's harness, model and machine (`Need.resumes`). A lease
    that does not resume starts `LeaseStart::Continued { from, why }`, and its start pack says why
    (`NotResumed`). Discovery's resumable means inside the warm window now and not continued; a sweep prunes
    expired sessions; a listing on another agent's run thread lists no child runs and does not fail the query.
  - The flaky x100d `process` test. `read_agent_items` sorted every row by wall-clock time, and this host steps its
    clock back about a second every 28 s, so the lead's last failed turn end could sort before older rows. It now
    keeps each thread in position order and merges threads by their next row. 40 of 40 runs passed after.
  - The takeover model. Its Reuse step goes through `NotReusable::agent_busy`, ends a warm lease with
    `AssignmentEnded` and resumes its session in the reused run's first lease, as the code does; the sometimes
    property says so. A seeded busy check that ignores open runs is refuted in 8 steps. The model proves every
    property over 11,993,018 states.
  - Owner, 2026-12-09: a new project's effort range is Low to High (`EffortRange::NEW_PROJECT`), and the Tasks
    tab's Workers column is Agents (`Column::Agents`).
  - Documents: ARCHITECTURE's scheduled-reuse paragraph cites the plan of record; the K5b2 block keeps what the
    plan and the owner's answers decide, and a **proposed** list holds the rest (a `name` with `reuse`, Failed as
    a failed latest lease, the continued-by refusal, builder-only bounds of 1 or more, the empty listing on
    another agent's run, and resuming a real session from a new worktree). The permissions say which grant reads
    what. PRODUCT rules 6, 7 and 10 and the Tasks tab paragraphs.
  - Not checked. Resuming a real Claude Code or Codex session from a new worktree, after the sweep destroyed the
    slot's files, is untested; the sweep drops such a session, so the reuse starts `Continued`. This stays
    proposed.
  - Not found. x100-app `objective` `the_objective_is_set_in_settings_and_its_rounds_climb_in_the_budget_tab`
    timed out once in the orchestrator's full run, waiting for the first or second objective change to be
    answered. It passed 10 of 10 alone on df3232c3, 10 of 10 on ebaebfc4, 5 of 5 pinned to one CPU, in the full
    x100-app package, and 9 of 10 on this head. The one failure on this head came at a different wait ("three
    rounds are scored", 152 s) while other work held the machine's load average near 100 on 32 cores; the ten
    runs took 46 to 152 s against about 30 s on a quiet machine, so a wait passing its 60 s under load fits both
    failures, but that is not shown. Ruled out by reading and by printing: the autosave timer (gpui's test clock
    never fires it here), a bottom overlay over the moved field, a rebuilt objective part, focus moved by the
    chat, and a dropped connection. Nothing was changed for it.
  - Screenshots: `tasks.png` and `settings.png` by `capture.sh`, and `reflection-tasks.png` by
    `capture-reflection.sh`, each looked at. The `tasks-view-*` and `roadmap*` screens still say Workers:
    `capture-tasks-view.sh` and `capture-roadmap.sh` wait for log words dropped on 2026-12-02 and drive the
    window by coordinates from before the current layout, so they need rewriting before they can be retaken.
  - Checks. `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt
    --check` pass. Nextest: x100-core, x100-store, x100-orch, x100-router, x100-client and x100-proto 1,048 of
    1,048, the Stateright models among them; x100-app and x100-tui 240 of 240; x100d's review, handoff,
    handoff_planned, handoff_restart, process, capacity and protocol tests and the changed terminal test 44 of
    44. None was skipped through `X100_SKIP`; the `#[ignore]` tests (`real_e2e`, `print_reference`, the lock
    helper) were not run, except `print_reference`, which wrote PROTOCOL.md. The stored-log fixtures were
    written again as `11e0b113` (f235edb3 deleted) and the round trip passes. The nine new orchestrator tests
    fail on ebaebfc4, each for a behaviour reason (a resumable gone session, an admitted reuse twice, no reason in
    the pack, the reuse on the cheaper model, an admitted schedule, an error for the non-owner, no note to the
    scheduler twice), and the new client and x100d tests fail on the old sort and the old default.
  - The orchestrator's run of 8064e02f. `cargo build --workspace` passes. The full nextest run passed 1,913 of
    1,930 with 40 skipped and 17 failed, while other work held the load average between 55 and 100. A previous
    attempt at the same commit was stopped after it drove the load average to about 740. Each failure, apart
    from the objective test, ran alone three times on a quiet machine (load average about 1) and passed 3 of 3:
    daemon_socket, fernleaf `runs_list`, gate, handoff, handoff_restart, four integrations, two process, two
    terminal and triage tests. The objective test was not rerun because the owner is removing the feature.
    `cargo test --workspace --doc`, clippy at eight jobs and `cargo fmt --check` pass. So the 16 are failures
    under load, not shown to be caused by this change.
  - Checked on Linux under WSL2, not verified on macOS.

- **K5b2, reuse of a finished child run, child-run discovery and the delegation bounds (2026-12-09).** Built on
  `t3/8b9570fa` from df3232c3 (main after K5b1). The brief is K5b2 of the owner's plan of record (2026-12-05):
  items 4 to 6 and 35, sections 15 and 15.1, with the Sonnet check's changes 6 and 7 and the owner's answers of
  2026-12-08.
  - What changed. `delegate { reuse: <run> }` gives a new task to the agent of one of the caller's finished
    child runs, in a new run with `Run.continues` and `Assignment.reuse` naming it. One rule,
    `ProjectState::reuse_refused` (`fold/admission.rs`, `NotReusable`), answers `delegate`, `schedule` and
    `runs.list`: a Work run, whose parent is a run of the caller's agent, whose agent is not retired, whose latest
    lease did not fail, and whose agent has no run open, no connection working and no open child. Anything else
    is refused `busy` with the reason and that a fresh delegation works; nothing is queued. A lease ended with
    its assignment keeps its provider session resumable for the warm period; the reused run's first lease
    resumes it (`LeaseStart::Resumed`) when the router's choice matches, and otherwise starts with
    `LeaseStart::Continued { from }`, whose start pack names the earlier run's thread. A reader also reads the
    runs it continues, transitively. `thread { kind: subagent }` on a run thread of the caller's agent lists the
    child runs of every run of that agent with their `SessionState` and why a reuse would be refused; another
    agent's run is refused. The project settings `max_delegation_depth` (4) and `max_open_children` (32) refuse a
    `delegate` past them, naming the setting; the app's and the terminal's Settings and MCP's `change_setting`
    set them. `runs.list` gains `continues` and `reuse_refused`, and the Team tab of both clients marks a run
    that continues another. The guide and the orchestrate skills say to reuse a finished child only when its
    context is relevant, and never for a review.
  - A choice made here, undone by the repair below. A `schedule`d `delegate { reuse }` whose agent was busy when it
    fired gave the task to a fresh agent; it is now refused like `delegate`, and the scheduler is told.
  - Scripts. Only the router test meant reuse; its spare and `reassign_task` route became `delegate { reuse }`.
    The other tests that give an agent a second task while it still holds a run stay with `reassign_task`
    (`run_identity`, `issue_statuses`, `merge_review`, `one_slot_tasks`, `queued_delegations`, the terminal's
    `threads` and x100d's `task_sandbox`). `TaskEvent::Scheduled`, `ProjectState::promotions` and `Slots` stay
    until K5c removes `reassign_task`, which can still queue a task on a busy agent. K5c removed all of them: those
    tests now give the second task to a fresh agent or were deleted, `queued_delegations` with them, and the
    commit that makes a task Pending delivers it and makes it held. This overstated it: accepting a
    run and reusing it in the same turn, while `reassign_task` had queued a task on its agent, could give the
    agent a second run. The repair below refuses a reuse while the agent holds any open or queued task, so a reused
    agent never has two open runs, dispatch by agent stays right and keying it by run (Q6) is not needed.
  - Stored shapes changed with no migration: the fixtures were written again by `scripts/save-stored-log.sh` as
    `f235edb3`, the `b5bf37a9` folder is deleted, and the round trip passes.
  - Checked on Linux under WSL2, not verified on macOS. The nine new orchestrator tests (`tests/reuse.rs`) ran on
    the base: eight failed for a behaviour reason (the reply named a new agent, a seventh child was admitted, the
    listing was empty, `runs.list` had no `reuse_refused`, no `thread` call was made) and the depth test ran
    past nextest's 600 s limit, since the chain has no bound there. The unit tests of the two bounds and review
    reuse, the catalogue's schema check, the store's child-run listing and the router's two renamed tests do not
    compile on the base. The terminal's Team test fails with the `continues` mark taken out, and the app's
    bounds check fails with the depth field mapped to the other setting. `verify/takeover.rs` adds a reuse step,
    proves "while a reused run is open its agent holds no other open run" and finds a reused run finishing on
    the warm lease carried from the run it continues (a mechanism the code does not use for a reuse; the repair
    below models end and resume instead); the models pass 26 of 26. `cargo build --workspace`, `cargo
    clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` pass. Nextest over the 14 crates it
    changed: the libraries 1,192 of 1,193 (the stored-log round trip, before the fixtures were written again; it
    passes after), x100-app and x100-tui 240 of 240, x100d 184 of 185. None was skipped through `X100_SKIP`; the
    ten `#[ignore]` tests (real providers, the dogfood run, the sandbox measure, the lock helper and the
    reference printer) were not run.
  - Flaky. x100d `process`
    `a_connection_that_fails_is_recorded_with_its_reason_and_its_message_is_kept` failed in the full run and
    once in 40 runs alone: the lead's last thread entry was not its failed turn end when the three failed leases
    were in the state. The cause was not found then; the repair below found it. Before the final run, three tests failed once each under load and
    then passed three times alone: x100-app `agent_pages`, x100d `terminal`
    `a_brief_runs_on_codexs_terminal_and_is_followed_live` and x100d `integrations`
    `a_deploy_cut_off_by_the_daemon_stopping_fails_when_it_starts_again`.
  - Not checked. A sandboxed reuse after the merge sweep destroyed the slot's files starts `Continued` rather
    than `Resumed`, because the sweep now drops a resumable session whose files are gone; no test covers it. The
    takeover model has no seeded refute for its new always property.
  - Screenshots: `capture-reuse.sh` (with `reuse.toml` and `run-of.py`) takes the app's Team tab with Docs's
    second run marked "continues" and the settings scrolled to the two bounds; `settings.png` was retaken by
    `capture.sh`; each was looked at. The terminal's `settings`, `chat`, `team-reuse` and `settings-bounds`
    screens were written by x100-tui's tests with `X100_SCREENS`.

- **K5b1, the agent shape and the team deleted (2026-12-09).** Built on `t3/2724fb2f` from 807c519a (main after
  K5a). The brief is K5b1 of the owner's plan of record (2026-12-05): items 1 to 3 and 7 to 10, the gate,
  reflection and bench of Sonnet's change 10, the router of item 7 and change 11, changes 5 (the Work half), 12
  and 15, and the owner's answers of 2026-12-08.
  - What changed. An agent is `Agent { id, name }`. Every `delegate` mints a fresh agent with the name it is given
    (else the first words of the task title), commits the child's `RunOpened` with the task event in one commit,
    and its reply names the run. No agent other than the project lead may be named Lead. An agent holds at most
    one live lease. `ProjectState::parent_of` is the agent of the parent of its latest run that has one, else the
    project lead, and it answers messaging, comment fallbacks, stuck nudges, holds and the pack. A Work run
    opened for no task (a message wake) takes the same parent run. The router reads "delegates" from the run
    (it has delegated at least once), sends a child with no `models` one tier below its delegator's, clamped at
    the lowest, and clamps every effort into the project's `effort: EffortRange` (Low to Max for a new
    project). A Work agent retires after `retire_after_age` with no open run and no live lease, or after
    `retire_after_tasks`; the views leave retired agents out. A warm lease ends when its assignment ends.
    `runs.list { project }` is new, and the Team tab of the app and the terminal and the MCP `team` tool show the
    lineage of runs from the lead, indented and named by task title.
  - What is deleted. The team type and module, positions, charters, faces (`face.rs`, `team/look.rs`, the dice),
    team changes, their history and revert, lead budgets, per-agent effort ranges, `max_concurrency` and the 1
    In progress plus 3 In review rule, the rating (owner Q8), `Assignment.fresh`, `NextTask::Fresh` and the warm
    carry, `verify/team.rs`, the tools `form_team`, `create_worker`, `set_effort` and `set_budget`, the methods
    `agents.set_budget`, `agents.set_effort`, `agents.set_appearance` and `team.revert`, the reshape setting and
    MCP's `reshape_team` change, and the benchmark's team-shape report. `projects.create` loses the charter and
    effort; `projects.set` gains `effort`. `TaskEvent::Scheduled`, `ProjectState::promotions` and `Slots` stay,
    because `reassign_task` can still give a busy agent a second task.
  - Scripts. `ROLE:` became `NAME:` and every `form_team` and `new_worker` step became `delegate { name }`, each by
    a script kept with the build's briefs (`k5b1-scripts/`). Tests that gave an existing agent a second task
    now delegate to a Spare and `reassign_task`. The deleted tests and each replacement are listed outside the
    repository with the build's tools (`k5b1/deleted-tests.md`).
  - Stored shapes changed with no migration. After the repair renamed `LoginKeptForManagers`, the fixtures were
    regenerated by `scripts/save-stored-log.sh` itself as `b5bf37a9`, the `5d4c4362` folder is deleted, and the
    round trip passes. The script and `scripts/test.sh` now find nextest's JUnit report under a custom
    `CARGO_TARGET_DIR`: nextest keeps its store in the workspace's `target/nextest` whatever the target folder is.
  - Checked on Linux under WSL2, not verified on macOS. The brief's search for the team's names over crates,
    docs, README.md, bench and scripts (leaving out V1_PLAN.md and the fixtures) returns only names of other
    things (ratatui's and gpui's `Position` and `WindowBackgroundAppearance`, the ACP adapter's own
    `set_effort`, the gate's "Rated as" wording), two tests that hold the deleted tools and the charter line
    out, and this file's entries, earlier ones and this one, naming what was built then or deleted now; the search for the fresh flag
    returns nothing; the search for the retired title is as on main. `verify/takeover.rs` proves "at most one
    live lease per run, and at most one live lease per agent", and it and `verify/budget.rs` keep their refutes
    (12 passed). The new tests (`delegate`'s one commit, two mints, messages along the lineage, stuck nudges by
    `parent_of`, retirement by age, the K5b1 tool lists, the router's reserve, tier and effort clamp, the core
    lineage, `runs.list` and the Team tab in both clients and the effort setting) did not compile on the base
    and pass here. `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo
    fmt --check` pass. Run with nextest by the builder: every crate but the daemon and the clients (1,563, then
    the 76 that read a stale daemon build and the three fixed after, passed), x100d (185, one process test that
    failed once in the full run passed four times alone), x100-app (148), x100-tui (87) and the protocol
    document's tests. None was skipped through `X100_SKIP`.
  - Screenshots: `team-project-lead`, `agent-worker`, `agent-skills` and `agent-events` were taken again with
    `capture-agent-pages.sh`. In the repair, `capture.sh` and `capture-reflection.sh` were rewritten for the
    current layout on a display the caller names (a private Xvfb here), with no file dialog, sharing
    `fake-app.sh`; their 15 and 5 shots were taken again and each was looked at. `composer`, `drilldown`, `output`,
    `files`, `files-confirm`, `infra` and `tasks-raise` are deleted: the Files and Infra tabs, the team drilldown
    and the raise form are gone, and the composer with attachments needs the Windows file dialog. The terminal's
    screens in `crates/x100-tui/screens` were written again by x100-tui's tests with `X100_SCREENS`.
  - Repair after review (accept after fixes). A delegator's warm connection is again kept from eviction for an
    agent held back by a login, where the login keeps slots (a cap above one); a one-slot login keeps none, and
    sparing there starved a leaf under the project lead. A mention is `@agt_` only. `parent_run_of` and
    `latest_run` take the agent's newest run in one order (open first, then opening time), and `delegates()` holds
    for the project lead and for an agent with any open run that has delegated; a lineage index in the fold, rebuilt on load and kept on `RunOpened`, answers `children`,
    `trail` and `parent_of` without a scan. A scheduled delegation whose scheduler has no open run goes under the
    project lead's run. A blank name falls back to the task title. The MCP `team` view leaves out retired
    agents. The two looks tests that the build deleted are back in `opening.rs` and `tabs.rs`. Old team words in
    code, prompts and documents became agent, delegator or assignee (`LoginKeptForDelegators`, `Delegators`,
    `AgentGroup`, and the thread search's `name`), the large part by a script in its own commit. Checked after
    the repair, on Linux under WSL2: `cargo fmt --check`, `cargo build --workspace` and clippy pass; nextest over
    the 14 crates it touched ran 1,626, of which 1,623 passed and three x100d tests failed once
    (`archive_unarchive_and_delete_project_respects_remote_cleanup_scope`,
    `a_codex_terminal_connection_left_by_a_killed_daemon_is_gone_after_a_restart` and
    `a_reference_works_only_where_allowed_and_the_value_is_found_nowhere`), each of which then passed three times
    alone. After one more change, a single `ProjectState::name_of` for four copies, x100-core, x100-client,
    x100-mcp, x100-bench and x100-app ran again (613 of 613). The Stateright models (26), the protocol document's tests (6) and the stored-log round trip pass. None
    was skipped through `X100_SKIP`. The orchestrator's full run of ce18a745 passed 1,896 of 1,896 before the
    repair; a full run of the repair is still to do. Not verified on macOS.
  - A flaky open in the app (x100-app `output`, from 5d4c4362). The Team table lists runs and hides closed ones,
    so it moves as runs close; a press on a row, or on its `…`, that moved before the release was dropped by gpui
    and opened nothing (Research's row was pressed at y 293.5 and released over it at y 149.5). Ten runs each of the
    `output` tests: 807c519a 10 of 10, ce18a745 7 of 10, ef27f8b3 9 of 10. The rows and the `…` now act when
    pressed; a new test presses Research's row, zooms the window so the row moves, releases, and finds Research
    open (it failed before the change). After it, the `output` tests passed 20 runs of 20 and x100-app 151 of 151.
  - A flaky merge check test, older than K5b1 (x100-orch `merge_review`
    `checks_of_merges_into_the_same_branch_run_one_after_another_on_what_landed`). The checks ran one after
    another; the test ordered them by `date` stamps, and this WSL2 host steps its clock back about a second every
    28 s. Each of the six failures seen fell within 3 s of a step. Fifty runs: 807c519a 47, 3404e83e 49. The test
    now has each check write its start and end to one log, in order, with no clock. Under a `date` that steps back
    the old test fails and the new one passes, and with the check lane taken out the new one sees the overlap.
    After it, 50 runs of 50 passed while the clock stepped about 26 times.
  - Left for K5b2: `delegate { reuse }` of a finished run and its wording in the guide and skills, discovery of
    child runs through `thread { kind: subagent }`, the admission bounds `max_delegation_depth` and
    `max_open_children`, `runs.list`'s "whether a parent could reuse it", and keying dispatch by run, since a
    reused agent has one inbox and two runs (Q6).

- **K5a, spec files in the repository (2026-12-08).** Built on `k5a` from 51b0e8f2. The brief is part D items 18
  to 23, item 30 (`specs` only) and part G of the K5 brief, with the owner's answers of 2026-12-08.
  - What changed. A spec is a Markdown file under the project's spec folder (`specs/` by default, the `spec_dir`
    setting, owner Q4) on main. A task links headings as `path#anchor`, stored as written
    (`x100_core::spec::SpecLink`). Anchors are GitHub's slugs, and a repeated heading takes `-1`, `-2` (change
    14). A link is checked when it is made: the file must be under the folder and the heading must be on the
    caller's branch or on main; a code anchor such as `#prd-12` matches a heading that starts with that code
    and follows a reworded title, and does not match `PRD-120`. A refused link names the nearest headings. With
    the `specs` setting off, `specs` is refused on every task call, a top-level raise needs no link, the Specs tab
    is hidden in both clients and the files are untouched. The daemon serves `specs.list` and `specs.read`; MCP
    has one read-only `specs` tool. The start pack lists main's spec files and their top headings.
  - What is deleted. Both old spec systems: the three fixed documents and their revisions, first-class spec
    documents and specifications, spec ids and codes on tasks, spec threads and spec comments (owner Q7), the
    spec write tools (nine agent tools, from 56 to 47 offered to the lead), the client spec models, the old
    Specs pages in the app and the terminal, and the copy of the old documents under `.x100`.
  - Tests and scripts. Every script that raised a top-level task now commits `specs/request.md` or
    `specs/brief.md` on main first. The deleted tests and the reason for each, and the list of rewritten scripts,
    are kept outside this repository with the build's tools (`k5a/deleted-tests.txt`, `k5a/rewritten-scripts.txt`).
  - Stored shapes changed with no migration, as decided on 2026-12-05. The fixtures were regenerated by
    `scripts/save-stored-log.sh` through `X100_CAPTURED_STORES` as `ca0aef6f`, the `735f750e` folder is deleted,
    and the round trip passes on them.
  - Checked on Linux under WSL2, not verified on macOS. The brief's search for the old spec names over crates,
    docs, README.md, bench and scripts (leaving out V1_PLAN.md and the fixtures) returns nothing, and the same
    search over the new fixtures returns nothing. The new tests (the spec file tests in x100-core, the link tests in
    x100-orch, the `specs.list` and `specs.read` tests in x100d, the tool listing with specs off in the desk's tests
    and the two Specs tab tests) did not compile on the base. `cargo build --workspace --tests`, `cargo clippy --workspace --all-targets
    -- -D warnings` and `cargo fmt --check` pass. Run with nextest by the builder: every crate but the two clients
    (1,725 passed, the store's round trip and three MCP tests failed before the fixtures and a matching `x100`
    build, then passed), x100-tui (91: 82 on the first run, the nine it
    failed rerun after the fixes) and x100-app (152). None was skipped through `X100_SKIP`. The daemon's
    50 GB disk floor stops agents when the disk has less free, which made tests time out here until the build
    folder was swept. The orchestrator's full run is still to do.
  - Repair after review (one round, on c1703a05). With `specs` off, a task's links are hidden everywhere they
    showed: the app's and the terminal's task rows, thread headers and `Spec` filter field, the search's `spec`
    filter and words, the agent's `read_task`, and the start pack's `Spec:` and epic lines
    (`ProjectState::shown_specs`); they stay stored and show again when it is on. The thread header shows each
    link once, as a chip or a row. The terminal's settings page has a Specs row that Enter toggles, and both
    settings texts say a change reaches each agent at its next lease. A link opens its file at its heading: the
    app scrolls the heading to the top, the terminal's link rows are selectable and open the file with the heading's
    row selected at the top; both
    task views mark a link main does not have. Headings come from `pulldown-cmark` (Setext, emphasis, fences,
    block quotes and list items) and slugs keep GitHub's letter, mark, number and connector classes. Coverage
    names each linked heading by `path#anchor`, matched on the resolved heading, and a bare anchor covers
    nothing. `new_project { message }` is tested again over MCP. Also: `update_task` checks only links the task
    does not carry, an ambiguous code anchor names every heading it begins, `missing` leaves out cancelled tasks,
    a symlink under the spec folder is not listed, and the folder name comes from `SPEC_DIR`.
  - Repair checks, Linux under WSL2, not verified on macOS. Each new test failed first: the orchestrator's and
    pack tests with the gate removed, the client, terminal and app tests with the client's gate removed, the
    heading and coverage tests on the old parser and matcher. Targeted nextest runs: x100-core, x100-orch,
    x100-store and x100-client (998 passed; `direct_to_main`'s parent-sent-back test failed under a load average
    of about 70 from another session's leaked loops, on main too, and passed with the machine quiet), then
    x100-client, x100-tui, x100-app, x100-mcp, x100d and x100-bench (611: the nine that failed under that load
    passed alone on the quiet machine, except the terminal's reshape test, which needed its row selected before
    it is read because the Specs row pushed it below the screen, and the app's new link test, which found the
    scroll needed the view's bounds). After the screenshots, the terminal's link test also checks that the heading is
    the first row, and the terminal test that reads the settings page checks that the Specs row's lease note is not
    cut off; both failed first, and x100-tui passed whole after (92). None was skipped through `X100_SKIP`. The orchestrator's full run is still
    to do.

- **K5-0, the top agent's two old titles renamed to lead (2026-12-08).** Built on `k5-0` from 275f2d1e, as a
  scripted rename with no change in behaviour, then repaired once after review. The scripts and the old-to-new
  table are in the build's briefs folder (`k5-0-scripts/`, `k5-0-mapping.md`), not in this repository.
  - What changed. Every name of the top agent's two old titles in the Rust code, the stored and wire names that
    follow from them, the TOML scripts, the design documents, the screenshot and screen file names and the prose is
    now `lead` (prose: "the project lead"): `Project.lead`, `Route::BuilderToLead`, `LeadRated`,
    `lead_and_delegators_below`, `tool.team_change.lead` and the rest. The standing team lead had owned the word, so
    its names took `team_lead` first (`Position::TeamLead`, `Payer::TeamLead`, `TeamLeadSpec`, `add_team_lead`,
    `team_leads`). The names that already meant the project lead (`PostTarget::Lead`, `RunPurpose::Lead`,
    `ThreadKind::Lead`, the lead chat items) were not touched. Where a file held both old titles as names, the second
    is `project_lead`. After review, two values that meant the project lead and had been given the team lead's name
    were renamed: the bool in `run_task` (`is_lead`) and the throughput test's id (`LEAD`).
  - What was left as written. This entry's history above and below: every other entry of this file is the text of
    275f2d1e, because the record is not renamed. PRODUCT.md is unchanged. The owner's quotation of 2026-11-14 in
    ARCHITECTURE.md and the `Not "CEO"` in PRODUCT.md keep the old title. The decided naming paragraph of
    2026-12-05 in ARCHITECTURE.md was reworded by the orchestrator, not by the rename, to say the identifiers are
    renamed. Recorded program output is as it was recorded: the terminal screens in `crates/x100-tui/screens`
    (`log.txt`, `tasks.txt`, `specs.txt`, `agent-skills.txt`, `first-run.txt`, `agent-chief.txt`), the codex
    screens in `crates/x100-client/tests/data/screens` and `crates/x100-app/screenshots/fix-subagents-log.txt`. The
    screenshots `ceo-page`, `team-chief` and `reflection-chief` were renamed with their capture scripts and are
    otherwise byte for byte the same. The `"CEO"` guard is not added and the capture scripts are not changed beyond
    the rename.
  - Stored shapes changed with no migration, as decided on 2026-12-05. The fixtures were regenerated by
    `scripts/save-stored-log.sh` through `X100_CAPTURED_STORES` (the script cannot find nextest's report under a
    custom `CARGO_TARGET_DIR`), the old folder is deleted, and the fixture folder holds no match.
  - Where the retired word is. The tests that forbade it keep their needle in one constant,
    `x100_core::testing::RETIRED_TITLE` (`crates/x100-core/src/testing/mod.rs`), which the source scan skips. Their
    exemptions for the old wire keys are gone, since no key holds the word now.
  - Checked on Linux under WSL2, not verified on macOS. The case-insensitive search for the two old titles over
    crates, docs, README.md, bench and scripts (leaving out V1_PLAN.md and the fixtures) went from 2,882 lines to
    86 lines (43 of them in this file), all allowed: five font files and one screenshot that match by chance in their bytes; four lines of a
    test-local enum variant that only contains the letters; the constant; the owner's quotation and the
    `Not "CEO"`; the two terminal capture names in `x100-tui/tests`; the recorded screens, the recorded log and the
    screenshot names listed above; and this file's history. The same count of tests and of `#[ignore]` as before,
    none deleted, no assertion removed. `cargo build --workspace --tests`, `cargo clippy --workspace --all-targets
    -- -D warnings` and `cargo fmt --check` pass on the head. Run with nextest on the head: x100-core 330,
    x100-proto 25, x100-skills 17, x100-store 94, x100-client 117, x100-tui 90 and x100-orch 476 passed; x100d,
    x100-app, x100-mcp and x100-router passed on the earlier head, and the repair touches none of their code. The
    skipped tests are the `#[ignore]` ones (real providers, a dogfood run, a measurement and a helper); none was
    skipped through `X100_SKIP`. The orchestrator's full run is still to do.

- **Approval stack (2026-12-08).** Built on `approval-stack` from 1c1d30ca and merged with main after K4c.
  - One dock above the composer (app) and above the input (terminal) holds held approvals, held merges and the
    lead's questions, one at a time, with "N of M" and arrows. `x100_client::stack` orders them as `waiting()`
    does (oldest first, ties by key) and its `settle` keeps the item on screen: a new item never changes it, and
    when it leaves the next one after it shows, else the one before. The held strip, the question card in the
    composer, the terminal's Held tab and `views/held.rs` are gone.
  - Keys: Alt+Y approves, Alt+N denies (sends a merge back), both ignored for one second after an item comes on
    screen, measured on the clock the tests control (gpui's executor in the app, an injected `Clock` in the
    terminal). Alt+Up and Alt+Down move; digits answer the question on screen when the composer is empty. A plain
    message answers the question on screen and goes to the lead as an ordinary message when an approval is on
    screen. MCP and `x100 send` keep the oldest open question. Buttons are disabled while a decision is in
    flight, and a `wrong_state` answer leaves silently.
  - The dock is at most 0.4 of the chat column (two fifths of the body in the terminal) with a scrolling body and
    a fixed header and actions. The fold is kept per item. A request over 4,000 characters shows head and tail
    with "N characters in the middle are not shown". Task and thread links and the time in `words::when` form
    are in the app; a held block in an agent's thread has an "Open in chat" link that selects the item.
  - Checked on Linux under WSL2 only, not verified on macOS. `x100-client` stack tests (13), `x100-app` held and
    questions (16) and `x100-tui` held, tabs and questions (17) pass. Every new test failed on 1c1d30ca: the
    client tests did not compile, the ten terminal held tests timed out waiting for the dock, and
    `tab_keys_and_dots` failed on the Held tab.
  - Not built: a terminal Open in chat or Review key (a follow-up), always allow, deny with a note. In the terminal a
    question's heading is "Decision"; the app uses the question's header. Items with equal times order by key, so
    fake-clock tests read the order from `stack::items`.
  - Repair round after review. A decision that failed with anything but wrong_state can be retried: `decide` refuses
    only while one is in flight. A single line of more than 4,000 characters now shows its first and last 2,000
    (`clip_middle` cuts characters, not lines). `settle` shows the next item when the one on screen left in the
    same refresh a newer one arrived. One `words::now`, one `stack::shown`, one `Dock::open` for the task, thread
    and review links, one held-command event builder (`x100-client/tests/common/held_command.rs`) for the app and
    terminal tests, and the acts come from `Waiting::acts`. Alt+Y and Alt+N do nothing on a folded card; the
    folds are pruned with the stack; the open-in-chat link is not drawn in the lead's own chat; the terminal
    footer keeps its copy hint and says its tail once; the tab badge counts the stack. A question post puts
    its header, question and options on their own lines (hard breaks in `Card::numbered`) and says "Answered:
    <label>" once answered, in both clients. Each button and arrow in the app names its key in a tooltip (Alt, or
    Option on macOS). ARCHITECTURE.md now describes the stack. The screenshot tooling is outside the repository
    (`x100-patches/tools/stack`). Checked: every new or changed test was run with the behaviour it names removed
    and failed (a one-line patch to the source, the test run, the patch undone); `x100-client`, `x100-app` and
    `x100-tui` pass. The workspace has several `SystemClock` types (`x100-jobs`, `x100-store`'s appender,
    `x100-bench`); the terminal's `WallClock` is a fourth. One in `x100-core` would replace them, which is outside
    this change.
  - Flaky test fixed: the answer-button test assumed the oldest question's post was on screen, but once the dock took its share of the chat that post sat above the list's top. It now scrolls the thread up to the button before clicking (`pump_until_drawn_scrolling_up`); the old form failed about 5 runs in 8 alone, the new one passed 20 of 20.
- **K4c, durable dispatch (2026-12-08).**
  - The log is the outbox for run dispatch. `RunEvent::LeaseGranted` is the intent; `LeaseEvent::Launched
    { session }` and `LeaseEvent::PromptAccepted` are its receipts (`LeaseRecord::receipts`). A project's loop
    starts by ending every live lease with `run::at_restart` in one commit (`project/takeover.rs`, `restarted`),
    and stops if the log refuses it: a lease whose prompt was never accepted is rewound (`LeaseEvent::Rewound`,
    `EndReason::Rewound`), gives back what it held, counts as no failure, and its run's next generation is granted
    once for the same reason (a rewound handoff is made again, and a rewound carry or resume is restored from the
    session its `from` lease's `Launched` recorded); an accepted one is taken over as before. This replaces
    `recover.rs`'s lease loop and `after_restart`. A graceful shutdown uses the same rule. Merges, checks and
    after-merge runs keep their own recovery, and a takeover left to make when the daemon dies is not covered.
  - A prompt is accepted by the harness's `InputConfirmed` or the turn's first work
    (`ConnectionOutput::accepts_prompt`), or by the desk before a daemon tool call takes effect (`run::accepting`,
    committed through `connection::prompt_accepted` by both), so no lease whose calls changed anything is rewound.
    The fake confirms each turn's input unless its first step crashes, stalls, fails or is a call it shows nothing
    of (`shown = "nothing"`). The acceptance receipt replaces the connection's `launched` flag, so `CouldNotStart`
    goes to the delegator when a start fails before its prompt was taken. A start that fails while the daemon runs
    still counts toward the three failures that hold an agent (decided 2026-12-01, unchanged); `run::holds` is
    the one rule for that, read by `Loop::failed`, the Stuck view and the models.
  - Steers: `LeaseEvent::SteerRead` is committed when a steer is confirmed read, and the store marks its thread
    item read in the same transaction (`Folded::read_mark`, replacing `mark_steer_read`). A turn that completes or
    is interrupted (the builder's interrupt, or a cancel of its task) gives an unread steer back to the inbox, so
    the next turn gets it. When its run has closed, the sender is told: the builder by a card in the lead thread,
    an agent by a note in the task's discussion. A steer given back stays unread in the run thread. The takeover's
    checkpoint is skipped when the worktree is unchanged since `RunRecord::checkpoint`, the first reader of it.
  - A connection writes its run thread only while its lease is the run's live one
    (`ThreadStore::upsert_from_live`, `Error::Fenced`), checked under the log's lock.
  - Model `verify/dispatch.rs`, through two crashes with start failures before and after them, binds `run::next`,
    `run::received`, `run::at_restart`, `run::accepting`, `run::counts_toward_holding`, `run::holds` and
    `Inbox::apply`. Proved (682,531 states): an intent pending at a crash is carried out after the restart, and no
    lease twice (the second half holds by the model's construction); no lease whose call took effect is rewound;
    an unaccepted start is rewound at a restart, and a restart counts no failure; three start failures while the
    daemon runs hold the agent; an unread steer is never handled until read or given back; every inbox item is
    handled in the end. The production decisions checked are `at_restart`, `accepting`, `counts_toward_holding`
    (as the fold counts), `holds` (as `Loop::failed` holds) and `Inbox::apply`. Refuted on seeded bugs: a restart
    that reconciles only launched leases, one that fails an unaccepted start, one that counts it, one that counts a
    rewind (the not-counted half alone), a hold that never holds, a call that takes effect without acceptance,
    and a turn end that handles unread steers.
  - Tests first (`crates/x100-orch/tests/durable_dispatch.rs`, `failures.rs`, `router.rs`,
    `crates/x100-store/tests/thread_items.rs`), on the orch `testing` hooks
    (`Orchestrator::hold_starts_after_grant`, for every agent or one, and `Orchestrator::crash`) and `World::crash`,
    which aborts the loops without the shutdown path and runs `recover` as the daemon does after a kill. Each
    failed on the code before it and passes now: a start granted but never carried out is carried out once, one
    generation on; a start whose prompt was never accepted is rewound, not failed; a start whose first call took
    effect before any output is taken over, not rewound, and the call is not repeated; a carry granted but never
    carried out resumes the same session; an unread steer reaches the next turn once; an unread steer whose run
    closed under a turn that ended, or whose task the builder cancelled through `update_issue`, is back in the
    inbox and its sender told; three unaccepted starts tell the delegator once; an item from a lease that is not
    its run's live one is not written. Controls that pass on both: an accepted start is taken over with
    `DaemonRestarted`, a steer confirmed read is not repeated, and three failures without a restart hold the worker.
  - `x100-client` (in the k6-pre branch's area) gained wording for the new events, which its exhaustive matches
    need. Fixtures in `crates/x100-store/tests/stored_logs/ee9c8449/`, saved from stores captured with
    `X100_CAPTURED_STORES`; their facts now carry each connection's receipts. They hold no `SteerRead` or `Rewound`
    event: no daemon scenario makes one yet.
  - Checked on Linux/WSL2 with targeted runs: x100-core (models included), -store, -harness, -orch, -client,
    -proto and x100d (1,356 passed; 15 ignored tests that need real providers, logins or a person were not run),
    workspace build, clippy and fmt. `scripts/test.sh` for the whole workspace was left to the orchestrator. Not
    verified on macOS.

- **Two load flakes fixed (2026-12-08).** A connection now stops its process and crosses it off the process list before its end is logged, so the next generation of a run can never start while the registry still names the old one (`x100-orch` `connection::end::reap`; `failures::a_connection_is_crossed_off_the_process_list_before_its_end_is_logged` holds the forget with `ProcessRegistry::before_forget` and fails without the change). `x100d::access` waits for the client to fold a grant after `send` and `revoke_access` instead of reading it at once, as the protocol gives no read-your-writes.
- **The fernleaf determinism flake fixed (2026-12-08).** A turn's end was committed to the log before the project loop heard it, so a clock move and the `EndWarmPeriod` job could land in between, find the connection not yet warm in the pool and do nothing, and the connection was then reused past its warm period. The project loop now ends the warm period when it hears a turn end whose warm period has already passed (`x100-orch` `project::merges::end_warm_period`, called from the `Msg::TurnEnded` handler); `router::a_connection_whose_warm_period_ended_before_the_project_heard_its_turn_end_is_retired` holds the notice with `hold_turn_end_notices_of` and fails without the change.
- **The vault test's load flake fixed in the harness (2026-12-08).** A daemon starts no run while the host has under 2 GiB of memory or 50 GiB of disk free, and re-checks every 30 s, which is the tests' `WAIT`, so a `x100d` test that sent a chat while a busy host dipped under a floor timed out (`vault.rs:176`, "the connection called: Timeout"; a floor above the host's free disk reproduces that exact line). The tests' clients now set both floors to zero (`tests/common` `without_host_room_floors`, held by `tests/room.rs`). Not reproduced on this machine without that floor: 0 of 171 loaded runs failed, so the host dip is the cause the mechanism fits, not one observed. Not verified on macOS.
- **K6-pre, thread and window polish (2026-12-08).** On k6-pre from c2299948 (K4b, not yet on main).
  - Threads: between two text blocks, tool calls, thinking and routine x100 outcomes are one closed work group
    with a summary ("Ran 1 command, used 1 tool and thought 2 times · 1 failed"). The client builds it
    (`thread_view::Group`), leaving core's trail and fold alone. An outcome joins its call only when exactly one
    call and one outcome match; otherwise it stays in the group and names its tool. Holds, approvals, denials,
    merges, pending questions, live subagents and failed or interrupted turns stay outside; a completed turn
    draws no separator; run boundaries stay.
  - Messages in an agent's own thread, the lead chat included, carry no author (`Posted::by`); reports keep
    their tag; task and spec discussions keep names.
  - App: hovering a message shows its time and a copy icon for its Markdown source, in an 18 px line kept
    under each message. `words::when` gives the time alone under 24 hours old ("2:30am"), the date and time
    before ("Dec 2, 2:30pm") and the year when it differs ("Dec 2, 2025, 2:30pm"); the full time is in a
    tooltip. The icon has the tooltip "Copy" and shows a check for 1.5 s after a click, in the same 18 px
    square. Terminal: the same `words::when` time is on the message's header line; Ctrl-Y in the chat and `y`
    in task, spec and agent threads copy the selected message by OSC 52.
  - Run boundary lines ("Started from a start pack of ...", "A new connection took over, on ...") lost their
    rules and were clipped at 150% in the lead chat's column. The words now shrink and wrap, centred, between
    rules at least 16 px wide. `output.rs` checks at 150% that each drawn boundary in the chat keeps its text
    between its rules and inside the list; on the old layout it failed with the text 443 px wide in a 368 px
    row and both rules 0 px.
  - App zoom: Ctrl+= or Ctrl++ in, Ctrl+- out, Ctrl+0 back to 100% (Cmd on macOS), 50% to 200%, saved in the
    local config folder (`x100/zoom`). Every app length goes through `zoom::px`; paint code that works from
    measured bounds uses gpui's.
  - App held strip: at most two fifths of the chat's height, scrolling inside itself. Superseded: the stack (see the repair round below) replaces the held strip.
  - MCP "another build" message: the client backed off up to 2 s after a refused hello while still holding the
    refusal. `Client::recheck` cuts the back-off and settles on the next answer, and the MCP server rechecks a
    stale connection before refusing a call. `x100-client/tests/other_build.rs` shows the recheck clears in
    under 1.5 s after the right daemon is back; the tightened `x100-mcp` builder test also passed with the
    recheck disabled, so it is not the timing proof.
  - Checked on Linux/WSL2 by targeted runs of x100-client, x100-app, x100-tui (in a systemd user scope, TMPDIR
    /tmp) and x100-mcp: 337 passed, none skipped by prerequisite; clippy on those crates with `-D warnings` and
    `cargo fmt --check` clean. The app was also run in Xvfb with x100d on the fake clock to capture screenshots.
    No screen fixtures are checked in for these views, so none changed. Not verified on macOS. The full
    workspace suite is the orchestrator's.
  - The time format, copy icon and boundary wrap were checked on Linux/WSL2 by targeted runs of x100-client,
    x100-app and x100-tui in a systemd user scope with TMPDIR /tmp: 307 passed, none skipped by prerequisite,
    and the one ignored test (`real_e2e`, a real provider) not run. `cargo build --workspace --tests`,
    workspace clippy with `-D warnings` and `cargo fmt --check` were clean. Screenshots were taken in Xvfb with
    x100d on the fake clock, once 20 minutes behind the wall clock and once on 11 Nov. Not verified on macOS.
  - Seen, not changed: the TUI's "Woken by its inbox · 11 Nov 09:00:00" line comes from `words::moment`, which
    keeps its own day-month form in UTC.
  - Seen, not changed: in the capture of `threads.toml`, the lead's failed `report` outcome sits in the work
    group before the text that preceded the call. Its place comes from the view's block order, not from the
    grouping.
- **Antigravity on `agy` 1.5.26 (2026-12-08).**
  - After `agy` went from 1.5.14 to 1.5.26, two harness tests failed: the model was never offered x100's MCP
    tools, and a native child could not call them. `agy` 1.5.26 loads an ACP client's MCP servers lazily, behind
    one `call_mcp_tool`, unless the session's `_meta.antigravity.eagerMcpServers` names them. The adapter now sends
    `["x100"]` there on `session/new` and `session/resume`, and the tested version is 1.5.26.
  - The resume test now gives the resumed session the MCP endpoint and asserts `mcp_x100_ping` is declared to the
    model; without the key on resume it is not.
  - Checked on Linux/WSL2: `cargo nextest run -p x100-harness`, 144 passed, 6 ignored (real providers and logins,
    not run), workspace clippy and fmt. Not verified on macOS, on 1.5.14, or against a real Gemini provider.

- **K4b, runs and leases (2026-12-07).**
  - `Run` (an agent's work on one task, or the project lead's one run) and `Lease` (`run_.../N`, a connection's
    generation of that run) replace the per-process record and its id in core, store, protocol, orchestration,
    daemon and clients. `run::admit` fences every lease event: a stale generation is refused with
    `Fenced::Stale`, an ended lease with `Fenced::Ended`. `ProjectState::run_task` is the identity rule: one run
    for the lead, one run per (agent, task) for everyone else, and every connection start is a new generation.
  - A thread is keyed by run and goes on across its leases. For the lead that means one thread across its wake
    cycles. Terminals are kept per lease, and `terminal.*` take a run and an optional generation.
  - Removed: the protocol's methods that stopped a process, read its start pack and replaced it on an agent.
    Daemon tests that stopped one now crash the fake connection (`crash = N`) and still assert the takeover.
  - The takeover model proves at most one live lease per run and at most `max_concurrency` live leases per
    agent, that the live generation is admitted and a stale one refused, that a task has at most one run, every
    inbox item is handled and every delegated task ends in a report. It binds the production rules in
    `x100_core::run` (`admit`, `assignment_over`, `next_lease`, `grantable`) and gates every lease step on `admit`
    as the fold does. Each of these is refuted on a seeded bug: a grant beside a live lease, a fence that admits any
    generation, a fence that admits nothing, a new run at every grant, and a run closed while its task is in
    review. It shows, but does not prove, that a takeover can give the same run its next generation and that a
    send-back can finish the task in its one run.
  - Fixtures in `crates/x100-store/tests/stored_logs/5d15fff3/`, saved from stores captured with
    `X100_CAPTURED_STORES`, because `scripts/test.sh` found no JUnit report under a custom `CARGO_TARGET_DIR`.
  - Fixed after an independent review (ACCEPT WITH FIXES):
    - A run closes when its task is finished, when the task is no longer its agent's (unless handed on whole) and
      when its agent retires; the project lead's run never closes. ARCHITECTURE.md says so under "Agents and
      runs". The fold refuses a turn or a steer on a closed run (`Corrupt::RunClosed`) and a work run opened for a
      task its agent does not hold (`Corrupt::RunOver`). A review run needs only an unfinished task.
    - A warm reuse no longer works a turn on another run's lease. Loose items go to a live lease only when its run
      is still open, and a concurrency-1 worker holding a task takes them in that task's run. A warm connection
      whose run is not the turn's is carried to the right run or ended. `crates/x100-orch/tests/run_identity.rs`
      failed on c2299948 and passes now.
    - The fake-harness fencing test (`crates/x100-orch/tests/mcp.rs`) checks one thread across both generations.
      `crates/x100d/tests/process.rs` checks that a crashed connection's processes are gone before its run's next
      lease takes its message, and that generation 1, headless on the fake, has no terminal to read.
  - Not done here: the pool's live map is keyed by (agent, task), the slot that also keys the worktree and
    sandbox, not by run. `RunRecord.checkpoint` is written and read by nothing until K4c. The TUI's `d` list and
    the app's Budget table still call live leases connections until K6 rebuilds them. The TUI's screen captures
    were regenerated wholesale in this change; the unrelated ones are restored from 4b44d1fe. The entries below
    this one keep the names they were written with, drivers included, so the brief's check for old names leaves
    out `docs/STATUS.md` as it leaves out `docs/V1_PLAN.md`. The outbox, prompt-accepted start, unread-steer
    recovery, review runs and `start_task` are later parts of K4.
  - Checked on Linux/WSL2 with targeted runs of every changed crate (x100-core with its models, -store, -proto,
    -client, -orch, -harness, -router, -vault, -gate, -mcp, -app, -tui, -bench, -sandbox with its Docker contract,
    and all of x100d's default tests), clippy and fmt. Two Antigravity harness tests fail against the installed
    `agy` 1.5.26 (tested: 1.5.14) and fail the same way on 4b44d1fe. Not verified on macOS or against real
    provider APIs. The full suite is the orchestrator's.

- **Build K3 (K3a + K3b), unified `thread_items` store, `post` and the upgraded `thread` tool (2026-12-07).**
  K3a introduced `RunId` (`run_...`), `RunPurpose` (`Work`, `Review`, `Lead`), the unified `thread_items` table
  with incremental SQLite FTS5 (`thread_items_fts`) inside `ProjectStore`'s single write connection, and full capture
  across all four harness adapters (Claude Code headless and terminal, Codex, Antigravity) with explicit capture gaps.
  K3b:
  - Task discussions (`kind = task`), specification discussions (`kind = spec`) and the lead chat (`kind = lead`)
    are projected into `thread_items` in the transaction that commits their event (owner decision 19.3: run
    chatter never reaches a task or the lead chat). A message to an agent is written once, by its delivery, as an
    input item in the recipient's run thread.
  - `post { to: task | spec | spec_item | file | lead, text, attachments, in_reply_to, mentions, question }`
    changes no state. Only the project lead posts to the lead chat. `message { to: agent }` stays.
    `request_review` and `no_evidence` are on `report`; `stop` is gone (`agents.interrupt_turn` and `cancel_task`
    stop work). A text-only `progress` on `update_task` is a post on the task, and the start pack shows the newest
    of the progress note and that post.
  - `thread` (and `read_task` and the builder's MCP `thread`) take `byte_budget`, a UTF-8-safe `continuation`,
    `RunId` addresses, return the bound runs of a task the reader may read, and keep unattributed children
    (`Partial::Unattributed`). One rule, the SQL scope in `push_auth_cond`, decides what a run reads: its
    immediate parent and not its grandparent, and for a `Review` run and the runs under it, never the author's runs.
    No production path starts a `Review` run yet; K4 dispatches them, and until then reviews run in the
    delegator's `Work` driver, which can read the author's child run. Isolation is tested on the store only.
  - The protocol has `threads.*` and no `transcript.*`; the builder's MCP has `thread` and `post` (with
    line-anchored merge comments). The lead chat's interleave of the lead stream with the project lead's runs stays
    in the client (`merge_lead_view`) as an accepted exception until K6 rebuilds the chat.
  - Its fixtures were replaced by K3c's (below).
  - Checked on Linux/WSL2 only; not verified on macOS or against real provider APIs.

- **K3a, as checked (2026-12-07).** K3a landed in 85365778, f52f9c7f, 9493e9d3, 70b80c2b and f9686561 with no
  entry here. An independent review accepted it with fixes: two blockers (a resumed session stored and charged
  twice, and thread reads filtered in Rust after a 10,000-row cap) and nine should-fix findings. K3b fixed none of
  them; K3c below does.

- **K3c, the K3a review's fixes (2026-12-07).**
  - A resumed session replayed by a later driver of the same run is stored and charged once: counted sources carry
    the driver, and a run item is matched by agent and item id across the run's drivers.
  - Thread, position and limit filtering run in SQL, so latest, `before`, `after` and around reads reach any
    position of a thread of any length. `before` and `after` need `thread`. Full-text hits keep their rank and are
    no longer dropped when their words fall outside the snippet. The start pack's hint names the thread and the
    position to read before.
  - Streaming writes are coalesced: written at their first delta, then at most every 250 ms, then when final. Codex
    shows a growing item at most every 250 ms instead of copying its whole output on each delta.
  - Claude Code's usage-limit notice on the screen is read again (only a line that begins as its notice), and a
    start that never shows the prompt fails with its screen.
  - A follower reads its backlog on the read-only connection and hands over to live delivery through a per-thread
    `revision`, with no gap and no repeat.
  - One conversion from harness output to thread items (`x100-harness/src/entry.rs`), used by the daemon and the
    replay tests. A driver's start (`driver_started`) is apart from a harness's model change (`model_change`).
  - Removed: `historical`, `RunPurpose::is_execution`, `ItemBody::ToolOutput`, `UpsertMode`, `explain_query_plan`,
    `index_threads`, the forwarding `ProjectStore::commit_with_items` and `AlreadyStored`. The fault hooks are
    behind x100-store's `testing` feature.
  - Fixtures in `crates/x100-store/tests/stored_logs/1526de91/`.
  - Checked on Linux/WSL2 with targeted runs (x100-store, -core, -drivers, -client, -proto, -mcp, -orch, the
    touched app and terminal tests, and x100d's threads, handoff, terminal, process and protocol tests), clippy and
    fmt. Not verified on macOS or against real provider APIs. The full suite is the orchestrator's.

- **Test runner.** Install `cargo-nextest` 0.9.152 and build the workspace before testing.
  `scripts/test.sh` runs the default profile and workspace doctests. On Linux it uses a systemd
  user scope and `TMPDIR=/tmp`. `scripts/test.sh bench` plays the end-to-end benchmark and
  `scripts/test.sh ci` runs the benchmark and Docker contract. CI uses separate default and
  integration jobs on Linux and macOS. The runner names slow tests and the report lists each
  prerequisite bypass and subtracts it from the checked pass count.
  The default starts four tests at a time, with groups that cap the heavy ones (see AGENTS.md).
  Tests of the crates that write only to their own temporary folder run it on tmpfs through
  `scripts/test-tmpfs.sh`: one property test went from 230 s to 1 s on WSL2.
  The builder's full run before the groups (load 25) took 83 minutes with 37 failures and 2
  timeouts. The full default profile on a quiet machine (load 1.7 at the start, 3.4 at the end,
  Linux/WSL2, 32 cores) took 9 min 39 s by `time` (nextest reported 632 s): 1,808 passed, 10
  failed, 1 timed out, 40 skipped, bounded by `real_e2e` waiting out its 600 s limit. The 11 that did not pass all need Claude Code, which is
  2.1.337 here, and passed with 2.1.332. The cause was in the test provider: 2.1.337 streams
  its session title request, which took a scripted reply (`docs/HARNESSES.md`). With the
  provider answering it, `claude_terminal` (9), `x100d::terminal`, `x100d::sandbox_real`,
  `x100-app::real_terminal` and `real_e2e` pass on 2.1.337, and `claude_terminal` on 2.1.332 as well.
  Not verified on macOS.

- **Build K2-B, the orchestration helper and the two orchestration skills (2026-12-06).** New crate
  `x100-orchestrate` (library and binary): `validate` over strict JSON-compatible YAML (anchors, aliases, tags,
  merge and duplicate keys refused; limits, empty defaults, duration bounds, edges, cycles, unjoined work,
  explicit `reuse: fresh` reviews, control-character/whitespace-only `owns`, and `owns` overlap including `{`
  globs between nodes that may run together checked), atomic multi-class claims with attempt ids and stored
  claimed resources under global and per-class limits in critical-path order, imminent fan-out backfill
  reservation, `plan_id`/`plan_digest` tracking with `reset` and `replan` (archiving prior state when settled and
  refusing new plans while attempts are outstanding), `mark` fenced to the current attempt with `env-failed`
  excluded from `max_attempts`, `uncertain`, `release`, `reconcile` and `status` with critical-path slip, all
  under one file lock with atomic writes. Plan and state live in
  `<data dir>/projects/<project id>/orchestration/<agent>[-<task>]/`, mounted read-write at `/x100/orchestration`
  in that run's sandbox only, removed on finished slot destruction unless attempts are outstanding and removed
  with the project. The daemon installs the binary (found beside `x100d`, or `--orchestrate-helper`, withheld on
  non-Linux container hosts unless explicitly set) as
  `<data dir>/skill-assets/orchestrate/<sha256>/orchestrate-helper` and mounts it read-only at
  `/x100/skills/orchestrate`; without a binary `load_skill` says the helper is missing. Built-in skills
  `orchestrate-plan` and `orchestrate`, on demand, written from the quorum text with full practices, reasons and
  deviate signals and no product, host, tool or model names; nodes take `skills: [...]`, which `brief` tells the
  child to load first. `scripts/install.py` builds and installs the binary.
  Checked on Linux/WSL2 only; not verified on macOS. The Docker half of the sandbox contract did not run
  (its tests are outside the default profile), and the helper was run inside bubblewrap only.

- **Build K2-A, skills library, read-only assets, and clean deletion of notes/scratchpads (2026-12-06).**
  Renamed `x100-memory` to `x100-skills` and deleted per-agent notes, scratchpads, memory compaction,
  `memories.list`, `Pane::Memory`, `AgentMode::Memories`, the `memory` MCP tool, and all note/scratchpad agent
  tools and events (clean slate, no migrations). One machine-wide skills library lives at `<data_dir>/skills/`
  with per-project overrides at `<data_dir>/projects/<id>/skills/`; resolution prefers project over library over
  shipped default, `load_skill` takes `name` only and records `origin` and `revision` (`Option<CommitId>`),
  listings report `origin`, `shadows`/`shadowed`, `revision` and `assets_path`, and writes enforce
  `base_revision`. Seeding adds missing built-ins, refreshes unedited built-ins when shipped text changes, and
  leaves edited built-ins alone. Embedded skill assets materialize content-addressed to
  `<data_dir>/skill-assets/<skill>/<sha256>/` and bind read-only at `/x100/skills/<skill>` through one helper
  `x100_sandbox::skill_asset_mounts` at every `SandboxSpec` site; project skills cannot replace assets or confer
  permissions. Shipped five built-in skills: `executive-summary` (with "chief" replaced by "project lead",
  removing K1's exemption), `build-and-verify`, `design`, `brand-kit` (with read-only `templates/` assets), and
  `brand-voice`. Added builder skill inspection and editing via builder MCP (`skills`, `read_skill`,
  `write_skill`) and CLI (`x100 skills`, `x100 skills read`, `x100 skills write`). Reflection keeps its project
  skill edit and team proposal paths.
  Repair batch (2026-12-06): seeding runs once at the orchestrator's start and its errors are logged; one `read`
  resolves a skill in any scope; the origin label is `SkillOrigin::as_str`; stale asset directories are pruned at
  start; a write is refused over uncommitted edits to the skill's file and seeding leaves an untracked file alone.
  Not verified on macOS.

- **Build K1, the clean slate and "lead" (2026-12-05).** **Decided by the owner, 2026-12-05:** "No backward
  compatibility with existing projects, x100's own included. A change may change any stored shape with no
  migration. Fixtures are regenerated from the current build and checked by a round trip only." The build holds no
  code that reads what an earlier build wrote: the admit and apply split of the fold, `ProjectEvent::Removed`,
  the single `decision_model`, the optional `network` of a check, the unrecorded approval, the wait
  reconciliation, the defaults that stood for absent fields, `x100-fold-check` and every fixture of an earlier
  build are gone. `stored_logs` has one test, a round trip of each stored kind from this build's fixtures.
  Human review is on or off, and unset follows Ask me about; `CheckGates` and `MergeReview` are gone. About a
  hundred public functions and constants that only their own crate called were narrowed or deleted.
  AGENTS.md states the owner's rules of the same day: no comments in code, the rule of three and flat code.
  **Decided by the owner, 2026-12-05:** the top agent is called "lead", in prose "the project lead". Standing
  team leads are shown by their role, with "team lead" where a label is empty or ambiguous, and go away in the
  build that removes standing leads. What a person or an agent reads says "lead" (the guide, the start pack, tool
  descriptions, the app, the terminal interface, the builder's MCP tools and CLI, and the documents); tests at
  those boundaries fail on "chief". What stays, as a contract change for a later build that renames identifiers
  and stored names: the setting key `chief_and_leads_below`, the events and types `ChiefRated`, `ChiefRating`,
  `ChangedBy::Chief`, `ActionKind::TeamChangeByChief`, `Role::Chief` and `RoleGroup::Chief`, the rule id
  `tool.team_change.chief` and the `ceo` field names.

- **Build G, ordinary Git in the sandbox (2026-12-03).** Agents can use stash, local branches and tags, rebase,
  reset, and scratch worktrees against private Git metadata. The sandbox sees project objects and upstream
  branches read-only. The daemon imports only validated commits on the assigned branch and resolves
  checkpoints in the project repository. The upstream view refreshes when advertised tips change or its
  backing directories are recreated. The Linux sandbox contract passed on bubblewrap and Docker.
  Not verified on macOS. The full workspace run is recorded at landing.

- Project creation runs in the daemon. The desktop and terminal pickers offer a named repository,
  a local folder, and a GitHub or GitLab clone. The project lead starts with the builder's first message.

- **Environment HTTP capabilities (E1).** Project Settings and builder MCP can configure HTTP
  operations on an environment. An active run discovers them and sends a request through the
  daemon's vault proxy. The gate fences each operation to its grant and revision, and the task
  records its sanitized evidence. Stage and production writes wait at the default gate level.
  Claimed writes with an unknown outcome require reconciliation before more writes can start.
  Configuration and evidence are log shapes of this build.

- **x100's bookkeeping stays out of agents' way (Brief F, 2026-12-04, branch `t3/d2952792`).**
  - **Decided by the owner, 2026-12-03:** gating and sandboxing stay for outside effects; inside x100's own records
    reads are open, a repeat succeeds, a call in the wrong state explains, inputs are normalized and a delegator's
    ancestors watch and comment. Astra's check (AGREE WITH CHANGES) is adopted: ancestors do not review or reassign.
    The rules are in [ARCHITECTURE.md](ARCHITECTURE.md#delegation-the-inbox-and-waiting).
  - **Built.**
    - `wait` gains an optional `observe` (a task, message or job). It is read only and authorized for the subject and
      every field returned: a task by the delegation chain, a held task above it or the team above its holders (the
      project lead sees all), a message by its parties (a reply only to a party of the reply), a job by its scheduler or the
      agent it wakes. A subject that has happened already is answered at once with no wait opened; any other is
      described with what would end it. The wait stays on the inbox, so the 2026-12-01 decision that `wait` takes no
      target stands. The call writes only the caller's own progress note on its own task.
    - Ancestors watch (`observe`), read and comment on the tasks below them. `review` stays with the direct
      reviewer: another caller is refused, saying who reviews and what it may do. `review` on a task not yet
      reported, approved, done or sent back explains the state to a caller that may see it and promises the report
      only to its delegator; it records nothing, so a second accept makes no second merge.
    - An identical `report` retry (same outcome, summary and coverage, task In review awaiting or approved, or Done)
      returns what was recorded: no commit, comment, evidence or delivery. A different one is refused with how to
      `comment`. A sent-back task is the assignee's again, and the project lead's failed builder task still takes a fresh
      report. An `update_task` note on a reported or done task is the caller's comment.
    - `stop_process` on a name the caller has no process under succeeds and says so. `delegate` at a size a raised
      task already has records nothing more (a handed-on task already did).
    - `raise_task` spec links: a line item that matches nothing is tried as a first-class specification's id, code or
      full title of that document, exactly and then ignoring case and punctuation, taking one match only; several are
      listed; none raises the task with the reference kept in its ask and said in the reply. The project lead cannot
      `start_task` such a top-level task until it is linked (`update_task`, now allowed on a task nobody holds for
      its raiser and the project lead). `delegate` already inferred `parent` only from one held task, and lists them.
    - `remember` turns a free name into a slug (or the body's first words if nothing is left), names what it used,
      and takes the next free `-2`, `-3` name rather than overwrite another note. The index's name becomes
      `index-note`. A valid name still replaces its note.
    - The recording limit is 300 s (was 90 s). Measured here: a browser start and a 3-step recording took 46 to 48 s
      of the recorder's run phase on a busy machine; 8 at once and a 30-step script were not measured to the end (the
      first batch ended in errors other than the limit and was stopped). 300 s is the structural worst case: 30 steps
      with waits of 5 s each is 150 s, with the start and each step's capture under load.
    - Egress: each harness lists its known telemetry as exact method, host and path (`Harness::telemetry`); the proxy
      route of that harness's drivers drops it before the gate with 202 `{}`, and the log records it under
      `egress.telemetry_dropped` with a note that it was not sent. Claude Code: `POST
      http-intake.logs.us5.datadoghq.com/api/v2/logs`; Antigravity: `POST play.googleapis.com/log`.
  - **Repairs after the independent review (2026-12-04).**
    - A retry is held against the call the log recorded (`Said` in `tools/work.rs`): operation, outcome, summary,
      coverage, evidence drafts and the reason for none must all be equal, within the review round. A resend with
      corrected evidence, another reason or the other operation (`comment` with `request_review`) is refused with how to
      follow up. Test: `forgiving_tools.rs` drives it through the desk and the fake harness (five calls, two carried out,
      three refused, one comment, one evidence item, one delivery), and the scene test replays each variation.
    - A `wait` whose observed subject has happened already is answered at once by a harness that holds calls
      (`hold::answers_now` in `desk/hold.rs`): the reply says `over` and gives no `next`. Test: `forgiving_tools.rs`,
      a holding fake harness, an empty inbox and a cancelled job; the turn goes on without the clock moving.
    - `review` and `observe` decide what the caller may see before saying anything of the subject, and refuse an absent
      task, message or job and a private one in the same words (the task refusal names no state and no reviewer).
    - Spec links: an exact `spc_` id of a specification of the named document is taken before any reading of the line
      item; two headings that normalize alike are refused with both lines; an unresolved reference keeps what the
      lookup offered (the available line items) in the task's ask and the reply.
    - Telemetry is matched on the request as sent: the method exactly and the path of the parsed target. The logged form
      read a path out of a URL in the query, so `/other?next=https://host/log` could be dropped as `/log`; `egress_path`
      now takes the query off first and reads a target as absolute only when it starts with a scheme.
  - **The OpenAI hold, traced from the code (the live logs were not read).** `api.openai.com` is exempt from the gate
    only on routes of Codex drivers (`LOGIN_HOSTS` of the terminal harness, the API key's host for the headless
    one, `provider_hosts` in `x100-orch/src/spec.rs`). The hold can only come from a route of another harness (a
    Claude Code or Antigravity agent calling OpenAI, as a project's own code under test does), which is the rule, so
    no rule changed. Which driver produced the six holds cannot be read from this checkout.
  - **Historical failures reclassified against the base (not rerun; `blocks.py` needs the live logs).**
    - `wait` 102: every one is a wait that named a target, which the base already refuses (2026-12-01); none can recur,
      so the expected drop is the whole count, not from this change.
    - `report` 15 of 63 (Done, InReview) become no-ops when identical, and explained refusals when different, which
      still count as failures; the commit and diff failures are F2.
    - `review` 23 of 31 (InProgress, Done) become explanations; the 2 "you did not delegate" stay refusals.
    - `update_task` 12 wrong-state notes become comments; of the 12 "not yours", those from an ancestor become
      comments and those from a sibling branch stay refused.
    - `stop_process` 25 and `remember` 9 go to 0. `raise_task` 12 are raised with the reference noted. `delegate`
      size 7 were already accepted on the base when equal; the parent cases still refuse, now listing candidates.
    - `record_evidence` 22 limit failures drop to those over 300 s. Egress: 18 `play.googleapis.com` and Datadog
      holds or denials stop for the harness that sends them; `api.openai.com` is unchanged.
  - **Not built (F2, queued after F):** background evidence jobs, and recovery after an agent rewrites its branch
    (`git diff-tree` and "could not commit" failures stay undiagnosed).
  - **Stored shape:** every call stored before reads and folds as it did, and a call without `observe` writes none.
    A logged `Request::Tool` that carries `wait.observe` holds a new optional field, which an earlier build reads as a
    wait without it; no saved fixture holds one, so none was regenerated. `stored_logs` has a test that a stored wait with `observe` reads back whole and folds alike.
    The new rule row is a string in a classification.
  - **Not checked:** macOS; real providers; that `agy` is what sends `play.googleapis.com/log` (it is Google's usage
    log, which Gemini-family clients use, and is listed for Antigravity by that, not seen sent here); whether real Gemini and Claude Code clients take a 202 `{}` quietly (the
    telemetry clients were not run); the live logs; `docs/MCP.md` is the builder's tools and is unchanged, the agent
    tools' text is in `x100-orch/src/tools/catalogue.rs`.

- **Thread context, direct messages and no Trials (2026-12-03, branch `t3/agent-backend-tools`).**
  - **Decided by the owner, 2026-12-03:** Trials and the lab are gone; an agent may message its immediate manager
    and any agent below it, the project lead the builder; agents search and read threads with one tool, and their
    subagents reach it too. Reflection commits corrections, skill changes and compacted notes directly.
  - **Built.** The MCP `thread` tool and `threads.search` return bounded passages with author, time and position
    over an FTS5 index, scoped to the authenticated run (cut 1c, see ARCHITECTURE). A run reads its own agent's
    drivers on its task and landed work of others, never another agent's transcript. A manager's direct message
    steers a busy worker inside its turn. Subagent access per harness is in HARNESSES.
  - The builder ran the Trials migration before this change. Its one-off script has been retired.
  - **Checked on read-only `.backup` copies of the live data, 2026-12-04:** the base build's fold and this build's
    fold after the migration print the same 488 lines (events, tasks per status, every agent's threads); this build
    without the migration refuses the x100 project at row 7339. The migration rewrote 2, 73, 2, 2 and 2 rows
    in the five projects (settings fields, trial references on skill commits, and `read_transcript` calls). Run
    again, it rewrites none.
  - **Not checked:** macOS; a real model choosing to call a child's tool; Codex children (disabled).
  - **Checks this session:** clippy `-D warnings` and `fmt --check` clean. The full workspace test run is left to
    landing. Targeted runs passed apart from known flaky `x100-bench` endings and `x100-mcp`
    `a_daemon_gone_or_of_another_build_is_never_answered_from_the_last_snapshot`.

- **Agent pages and conversations (2026-12-03).** The project lead page shows the working hierarchy and recent idle
  agent. Each worker and lead opens on its conversation. The desktop's Memory, Skills and Events buttons
  open a side pane. The desktop and terminal use the shared thread model for run dividers, folded work and
  builder messages. The builder can steer a worker through its inbox or post on its current task.
  Repaired after an independent review: a subagent or run link no longer holds the thread on one run, the
  runs followed together are let go when they end, a message the builder sent comes before the turn it set
  off at the same millisecond, a composer pointed at a task the agent left sends steering, steering the project lead
  is a message in the project chat, a link to a run of the project lead opens its thread with a way back to the table,
  and what is open in a thread stays open when another run starts.

- **Threads, cut 1b: the views (2026-12-03, branch `feat/threads-1b` from d169f315).** **Decided by the owner,
  2026-12-03:** agents and subagents are shown as threads, not as terminals, in the manner of a T3 Code thread (the
  owner's reference screenshot: plain assistant blocks, work folded into one summary row, thinking as a row of its
  own, a subagent as a bordered card, a foot that says what the thread waits on). The Team tab's agent pane shows the
  thread of its current run in the app (`x100-app/src/team/threads.rs`) and in the terminal interface
  (`x100-tui/src/thread.rs`, `views/thread.rs`), both on one set of items and words (`x100_client::thread_view`):
  messages, thinking, what the driver was given, work folded to a summary row that opens to a row for each call and
  then to its input and output, subagent cards that open their own thread with a way back to the run they came from,
  x100's actions inline, thin rules for a turn or a change of driver, and a foot with the active count. (Since the agent pages
  change of 2026-12-03 an agent has one seamless thread of every run, with a divider between runs, and no run
  selector.) The raw terminal is a toggle (`Raw terminal` in the app, `R` in the terminal interface), for a
  terminal-harness run only: it is replayed and followed as before, without the program's input box, and is where a
  prompt that no row of the session holds is found. A task's discussion lists the runs that acted for it, each opening
  its thread. **Removed:** the stacked live-output sessions with their seam, their New Driver banner and the log
  writer that fed them (`x100-app/src/team/output.rs`, `x100-tui/src/output.rs`, `x100-tui/src/ansi.rs`, and
  `x100_client::output_log`'s `Change` and `LogWriter`), and the tests of that layout. The stored log is unchanged, so
  no migration. Checked: interaction tests in the app (`x100-app` `--test agent_terminal`, a scripted daemon: a
  subagent opens and Back returns to the run it came from, not the newest; two runs going switch; a prompt only the
  terminal shows is reached through the toggle; the raw terminal's replay, its size asked once and again when the
  pane changes, its input box left out) and in the terminal interface (`x100-tui` `--test threads`, a real daemon on
  which one worker serves two tasks at once, and `--test thread_terminal`), real-daemon thread tests
  (`x100-app` `--test output`, `x100-tui` `--test agent`). Screenshots of the real app
  (`crates/x100-app/screenshots/threads-*.png`, taken by `capture-threads.sh` on a private Xvfb with the fake
  harness) and text captures of the terminal interface (`crates/x100-tui/screens/thread-*.txt` and
  `agent-thread.txt`, written by the tests when `X100_SCREENS` names a folder). Not verified on macOS; no real
  provider was called. `x100-fold-check --threads`, built from this commit, on read-only backups of the live data
  found that the daemon's log and all five projects fold,
  and 40 agents' 99,102 transcript entries read through the thread model as 563 historical threads, each read whole.
  `cargo test --workspace --no-fail-fast` on this machine: 1,878 passed, 19 ignored, 4 failed: x100-tui `reshape`
  `the_setting_is_turned_on_in_settings_and_the_chiefs_change_is_shown_and_reverted` (it fails the same way on
  d169f315, built and run in a scratch copy: its own comment says it misses the moment on a machine with no sandbox),
  x100d `terminal` `a_brief_runs_on_codexs_terminal_and_is_followed_live` and
  `a_codex_terminal_driver_left_by_a_killed_daemon_is_gone_after_a_restart` (the Codex terminal tests the task's
  brief names as flaky under load; not compared on the base), and x100-tui `agent`
  `an_agent_that_runs_agents_shows_its_own_thread_one_switch_away`, whose assertion this run showed to depend on how
  the project lead's calls fell and which was then made not to (it passes). `X100_SKIP` was not set. Not verified on
  macOS.
  **Known limits:** the terminal interface has no pointer, so a subagent's card opens with
  Enter and not a click; a terminal-harness run's raw terminal is read-only, as it was (nobody types there: the daemon
  starts every turn); the app's elapsed time for a running subagent is read from the machine's clock, so it is wrong
  under the tests' fake clock.

- **Threads, cut 1a: data, ingestion, the thread model, the protocol and the builder's MCP (2026-12-03, branch
  `feat/threads-1a` from a66ee924).** **Decided by the owner, 2026-12-03:** agents and subagents are shown as threads,
  not as terminals (`docs/ARCHITECTURE.md`, "Threads"). A transcript entry now names its task, turn, spawning call and
  source (all optional, so older rows read as historical threads with no migration); `Input`, `Thinking` and
  `Subagent` items are new. The Claude Code terminal adapter reads each subagent's file and meta file and joins it to
  its call by the ids Claude Code writes, and no longer records a subagent's tool call as the driver's or lets its
  `StopFailure` fail the driver's turn (both seen on this version's first run); the stream adapter does the same from
  `parent_tool_use_id`. The store stores a source once and reads threads through expression indexes. `threads.list`,
  `threads.read` and `threads.subscribe` read and follow a thread over one cursor into the transcript and the project's
  log; the MCP has `thread`, and `task` lists a task's threads. Checked: recorded Claude Code 2.1.333 sessions replayed
  (`x100-harness` `claude::terminal::replay_tests`, `claude::stream::tests`) and a live run of the real program against
  the fake provider (`--test claude_terminal` `claude_in_a_terminal_joins_each_subagent_to_the_call_that_spawned_it`);
  `x100-store --test transcript`, `x100-orch --test thread_records`, `x100d --test threads`, `x100-mcp --test builder`
  `a_run_is_read_as_a_thread_with_its_subagent_linked_and_the_task_lists_its_threads`; old transcripts read as
  historical threads (`stored_logs` `every_stored_transcript_reads_through_the_thread_reads_as_historical_threads`, and
  `x100-fold-check --threads` on backup copies of the live data: 98,401 entries in 559 threads, all read whole). Fixtures
  are from 6d48a983; `1171188d/refused` and `8ccdd7d4/refused` stay as transcripts written before threads. **Repaired after
  review (GPT Astra):** a terminal driver charges each request once, under the request's id, so a resumed session read from
  its top charges only the requests it did not hold; a subagent is placed on its meta file's and its call's hook's word
  together (one alone after two seconds), on a clock, and a stopped one is read until its file is whole; stream-json
  calls and results keep the id of their row; a subagent with only a start, a gap or an end is a thread; its start and
  end carry the turn that spawned it; entries say which event of the log they came after, so a follower and a reader
  agree at one millisecond. **Known
  limits:** a terminal driver does not charge a subagent's own requests (it did not before); a late `Stop` of the
  driver's own after a subagent's report can still arrive in a later turn; x100's stream driver (`--bare`) and Codex
  (sub-agents off) start no subagents; Antigravity's subagent is the call and result only (not run against a model);
  the app and the terminal interface showed the stacked sessions until cut 1b, which replaces them. Not verified on macOS; no
  real provider was called.

- **Threads, cut 1b repaired after review (GPT Astra, 2026-12-03).** A thread whose subscription fails or ends is
  followed again with a growing wait and says so (app and terminal interface); a paged-up terminal view keeps its
  place as lines are added and each page, a subagent's included, keeps its own place; a message's parse is per loaded
  thread and checked against its text; what is open is per thread; the run shown stays on the selector, historical
  runs numbered by their order; and the top of the Team pane is no longer cut off when the thread is dragged tall
  (the row over the header was the strip, which now names the open thread instead of repeating its last words).
  Tests: `x100-app --test agent_terminal` and `output`, `x100-tui --test thread_follow`, `x100-client` `thread_view`;
  each fails with its fix taken out. Workspace tests after the repairs, in two passes because one was stopped by its
  time limit (everything but x100-app and x100-bench: 1,703 passed; x100-app and the start of x100-bench: 173 passed):
  failures are x100-app `evidence` (snap Chromium cannot start here), `real_e2e` and x100-bench `endings` (both on the
  task's flaky list; `endings` fails again alone), x100d `terminal` (two Codex tests, flaky list), x100-sandbox
  `contract::container` (six, the machine's sandbox; the crate is unchanged), x100-tui `daemon_settings`
  `running_without_a_sandbox_asks_before_it_turns_on_from_the_page` (needs a sandbox; the same in the first run), and
  x100-tui `tabs` (settle timeouts under load; all six pass alone). `X100_SKIP` was not set. Not verified on macOS.

- **Sandboxes come with a Node and Playwright's Chromium; x100's commits skip dependency folders (2026-12-02,
  branch `feat/sandbox-toolchain` from bfc80e9b).** In benchmark project prj_01M8WGNBE1XXNET8GJ7V3HAMYC the
  Implementer spent about five minutes installing Playwright 1.20.2 and an old Chromium (the sandbox's `node`
  was an `nvm` v14), the Evaluator about three installing Chromium again, and the daemon's commit of the
  Implementer's worktree after a failed driver took 6,536 files of `node_modules` (75 MB) into commit 181d039.
  Now every sandbox shows the newest long-term Node on the machine (or one listed in `sandbox_programs`) and
  Playwright 1.64.1, which the daemon installs once per machine into `~/.cache/x100/toolchain` with its Chromium
  in the builder's Playwright cache, first on `PATH` with `NODE_PATH`, `npm_config_prefix` and `PLAYWRIGHT_BROWSERS_PATH`; the
  start pack names both (`x100_sandbox::toolchain`, `Sandboxes::build_env`, `toolchain_in`). The daemon's
  commits exclude `x100_store::git::LEFT_OUT` (`node_modules`, `target`, `.venv`, `dist` and the like) by
  pathspec, so an agent's own `git add` is unchanged. Tests: `x100-sandbox --test toolchain` (real Node and
  Chromium in a bubblewrap sandbox with no network), `x100d --test toolchain` (the daemon finds and shows
  stand-ins, and the start pack says so), `x100-store --test git`
  `the_daemons_commit_leaves_out_dependencies_and_build_output_with_no_gitignore`. Not verified on macOS. The
  benchmark's solo arm (`x100-bench` `solo.rs`) is not given the toolchain.

- **Leads pace the build; workers bound their tests (2026-12-03, efficiency loop round 1, agreed with GPT Astra).**
  The x100-on-Sonnet P0 run took 196 min against raw Sonnet's 26: its Evaluator started only after the build, three
  repair rounds followed although the first already met the rubric (commit 2311e14 scores 89.5, as the final build),
  and one worker built everything while its own browser suite ran for minutes at a time. The lead's guide now has a
  Pace section and the worker's a Testing section (`pack/guide.rs`); test
  `a_lead_paces_the_build_and_a_worker_bounds_its_tests`.

- **No landing guard (2026-12-03, owner: "Let's remove this guard in general assuming that commits are saved in
  git").** A landing is no longer held for deleting lines or files another task landed: each task lands as its own
  squash commit, so what a later landing removes stays in history. In the x100-on-Sonnet benchmark run a
  follow-up task replaced a heuristic an earlier task of its chain had added, as the defect it fixed asked; the
  guard held both landings for the builder and the run waited an hour. Removed: `x100-orch` `guard.rs` and its
  ruling in `merging.rs`, `x100-store` `git/guard.rs`, and the one-off transition to landings on main
  (`land_accepted`, its example and test), which had run on the builder's data on 1 Dec. Tests: the T-137 shape
  (a later task drops eight of ten lines another landed) now lands without a hold and the first landing keeps the
  ten lines in history; the edit case still lands. Review stays the guard against lost work.

- **A worker keeps its conversation from one task to the next (2026-12-02, branch `feat/worker-keeps-context`
  from 3f5826d8).** In benchmark project prj_01M8WGNBE1XXNET8GJ7V3HAMYC each follow-up round Tech gave the
  Implementer, and each re-check it gave the Evaluator, retired the agent's warm driver in the same second
  ("another agent needed its driver slot") and started a cold one, which rebuilt 95K to 170K tokens of cache.
  - Cause: a lead's or a worker's driver is started for one task (`Slot = (agent, Some(task))`), in that task's
    worktree and `(agent, task)` sandbox, whose mounts and working directory are fixed when it starts. A new
    task is a new slot; at `max_concurrency` the loop ended the agent's idle driver with `SlotNeeded` and put the
    new task to the router with no warm driver at all, so nothing judged whether the old one could go on. The
    driver cannot move into the new worktree, so its conversation moves instead.
  - Now the loop gives the router that idle driver as the new task's warm one. Kept, it ends with
    `RetireReason::NextTask(NextTask::Carried)` and hands its room (`Fleet::hand_over`) to a driver on the new
    task, same harness, model, effort and machine, which resumes its provider session
    (`StartReason::Resumed`) and carries every task it carried. The session's files are copied from the old
    sandbox's session folder into the new one (`spec::carry_session`, files named with the session id, no link
    followed), and the first turn opens with a "YOU MOVED ON" note: work in the current directory, not in
    paths named earlier. Past `retire_at_context`, or at `compact_at_context` (moving on counts as an accepted
    task does), it compacts first and is judged again. It ends for the router's own reason when it no longer
    fits (another model or effort, the task's list, `retire_after_tasks`, `retire_after_age`, a context
    compacting cannot bring under), with a fresh start when the delegator set the delegation's fresh
    flag (removed in K5b1), or `NextTask::NoSession` when there is no session to resume; then the task starts
    clean. `SlotNeeded` is for another agent alone; an agent's own idle driver given up for another of its
    tasks' room ends `NextTask::Kept`. The Log says which, and names the new task on the resumed start.
  - Claude Code 2.1.333 resumes a session by id from another working directory when the file is in its config
    directory: checked against a local capture server, no provider (HARNESSES.md).
  - Stored shape: `RetireReason::NextTask` and the fresh flag on the assignment and on `delegate` are new (the
    flag was removed in K5b1); the new
    fields are left out when false, so older logs read unchanged and need no migration: the previous fixtures
    (7509c432) passed `stored_logs` under this build. Fixtures replaced from this build (1171188d).
  - Tests (fake harness, fake clock), each failing on 3f5826d8: x100-orch `worker_context` (a follow-up resumes
    the last task's conversation, is told it moved and reads from the cache; `fresh` starts clean; another
    model starts clean; a full context compacts first, then carries); `spec::carry_tests` (what is copied, no
    link followed either way); x100-client `a_driver_given_up_for_its_own_agents_next_task_says_so`. Four
    x100-orch `router` tests that held the old rule now assert the new one (carried, `EffortChanged`,
    compacted then carried, `PreferredModel`). Another agent needing the slot still ends `SlotNeeded`:
    `prompt_cache` `warm_driver_is_evicted_on_slot_pressure…`, unchanged.
  - `one_slot_tasks` read the first task's worktree before the sweep that removes it had run (1 failure in 12
    runs on 3f5826d8, 3 in 12 here); it now waits for the removal, and passed 20 runs in 20.
  - Checked on Linux/WSL2: `cargo build --workspace`, `clippy -D warnings` and `fmt --check` clean; `cargo test
    --workspace --no-fail-fast` (no `X100_SKIP`, none SKIPPED) 1,805 passed, 3 failed, 19 ignored. x100-bench
    `endings` `a_run_past_its_wall_clock_limit_ends_there` and x100d `terminal`
    `a_brief_runs_on_codexs_terminal…` and `a_codex_terminal_driver_left_by_a_killed_daemon…` failed under the
    full run and passed alone, in their whole files. Copies of the builder's four projects fold under this build exactly as under
    3f5826d8 (`x100-fold-check --tasks`, every task's status the same).
  - Not checked: real harnesses (no provider calls), so the copy and resume of real Claude Code, Codex and
    Antigravity session files in a real sandbox; the in-process tests run without a sandbox, where every
    driver shares one session folder. Not verified on macOS.

- **Reviewers see the work, reports show their coverage, and task writers name hard inputs (2026-12-02, owner's
  decisions, branch `feat/review-sees-the-work`).** In benchmark project prj_01M8VYE10M8BQ7V9X5F4EH6D6Z a file
  converter passed two reviews while it turned non-Latin text into "?" and dropped images and tables.
  - Root cause: a sandbox's `packed-refs` view leaves out the agents' branches, so the lead could not name its
    worker's branch, and the report named no commit. Every committed object was readable all along. Now the
    report carries the commit, so `git show`, `git diff` and `git archive` of it work inside (contract test
    `a_reviewer_reads_its_workers_reported_commit_inside`, bubblewrap and container). At that revision the common directory was read-only.
  - A completed report carries `change` (the merge request: branch, commit, base, up to 12 files with their
    lines) and `coverage` (each requirement met or not, how it was checked, `evi_` ids or a command and its
    result). The reviewer's inbox item shows both, what is not met first; the builder's `task` too. A report that
    leaves out a section or line item its task links is refused, naming it. `read_merge_request` (managers) reads
    the diff a page at a time, or a file at the reported commit. No gate refuses an accept made without a read.
  - The guide and the `review`, `report`, `delegate` and `raise_task` texts, and those of the spec-writing tools
    K5a removed, carry the rules; [ARCHITECTURE.md](ARCHITECTURE.md#review-the-merge-request-in-the-report-and-coverage).
  - Stored shape: `Report` gains `coverage` and `change`, and `ToolCall` gains `read_merge_request` and
    `report.coverage`, all defaulting empty, so older logs read unchanged and need no migration: the previous
    fixtures (277fcb17) fold to what their build folded under this build. Fixtures replaced from this build
    (7509c432); its reports carry `change`.
  - Tests: x100-orch `review_sees_work` (a lead's inbox item carries the merge request and coverage, not met
    first; `read_merge_request` gives the diff and a file at the reported commit, on real git); unit tests in
    `tools::tests::coverage` (a missing linked spec item refused by name, made-up evidence refused, an item not
    met shown first, who may read a merge request, the tool texts); `pack::tests::reviewers_read_the_work_and_task_writers_name_the_hard_inputs`;
    x100-mcp `a_reported_task_shows_its_merge_request_and_coverage_not_met_first`; x100-sandbox contract test
    above. Scripted reports on tasks that link a spec item now give coverage (`swarm`, `thread_edges`, x100d
    `rating`).
  - Workspace run (Linux/WSL2, no `X100_SKIP`, none SKIPPED): 1,794 passed, 4 failed, 19 ignored. x100-orch
    `direct_to_main` `children_land_on_main_as_accepted…` and `evidence` `a_page_is_reported_only_with_its_recording…`
    timed out under the run's load and passed 2 of 2 alone; x100-store `crash` ("the child rarely got anywhere")
    passed 2 of 2 alone; x100-tui `daemon_settings` `running_without_a_sandbox_asks…` failed 1 of 2 alone, in
    code this change does not touch, and was not run on main. Not verified on macOS.

- **A refused login clears by itself; there is no Try again (2026-12-02, owner's decision, branch
  `fix/key-refused-auto-retry`).** The terminal Claude Code harness was blocked as `key_refused` three times on
  2 Dec while the login was fine, and every Claude agent waited until the builder pressed Try again.
  - Root cause: a sandbox binds each login file by what its path names when the driver starts. The builder's
    own Claude Code refreshes by renaming a new `~/.claude/.credentials.json` over the old one, so drivers
    started before keep the old file, whose refresh token that refresh spent; at expiry their refresh is
    refused ("Login expired · Please run /login"). New drivers read the new file, which is why Try again always
    worked at once. Evidence: at 17:20:49 local the file and `~/.claude` were both rewritten (a rename); the
    login's shared lock directory changed at 17:20:53; the first `harness_blocked` is 23:20:54 UTC. The
    bubblewrap test `a_login_file_renamed_over_outside_reaches_only_the_commands_started_after` shows a running
    command reading the old file and the next the new one. A contained driver now keeps its login files' device
    and inode (`ShownLogin`); a refusal after they were replaced blocks nothing, and the next driver reads the
    current file.
  - Auto-retry: a blocked harness lets one driver at a time start on it when its try is due, 10 s after the
    block, doubling to 5 min (`x100-orch` `retry`, `Occupancy::allow_trial`). The first completed turn on it
    records `HarnessUnblocked` by the daemon and the waiting agents start. A change to the login files, as a
    sign-in makes, brings the next try forward. A key refused for 15 minutes (`KEY_REFUSED_LIMIT`) records the
    new `DaemonEvent::HarnessStillBlocked`, which lists it and notifies the desktop with words to sign in again;
    tries go on. A try that fails the same way adds no line. `harnesses.try_again`, the app's button and the
    terminal's `t` are gone; the builder MCP had none.
  - Tests: x100d `needs_drivers` (refused once and cleared; refused past the limit, listed once, cleared),
    `rating`, x100-tui and x100-app `needs`, x100-core `waiting` and `events`, x100-orch `retry`, `fleet` and
    `sandbox` units, x100-sandbox `contract`. Mutations removing the tries, listing at once, a line per try, the
    unblock on a completed turn and the stale check each failed the tests named for them. Fixture saved from
    `8ccdd7d4` (`refused`). The live daemon log, copied read-only, folds with this build. Not verified on macOS.
- **"Fix subagents" holds every agent to the chat pick's model, and a turn queued on room starts once room frees
  (2026-12-02, owner's requests, branch `feat/fix-subagents`).**
  - The model picker's bottom left has a "Fix subagents" checkbox (off and disabled on Auto). With it on, every
    lead, worker and lab driver runs on the picked model (`x100_router::pick_for`, `Chosen::Fixed`), overriding a
    task's list and tier. Each keeps its own effort; where the model offers no level the agent's range admits,
    as Claude Code's Haiku offers only Low, the turn runs at the model's nearest level rather than wait, and the
    project lead's model-only pick now does the same. A model no allowed harness offers makes the turn wait with
    `PickNotOffered`. The flag is `ChatPick::fix_subagents`, serde default off, so stored logs read unchanged
    and no fixture or migration is needed. MCP `send` takes `fix_subagents`; `settings` and the Log say it. The
    terminal's command line sets no chat pick (it never did; PRODUCT.md had said it did).
  - The room recheck was a sleep made afresh each time round the project loop, which the cleanup beat of the
    same 30-second period always beat, so a turn queued on the disk floor waited for an unrelated event (seen
    live: 11 minutes). It now runs on the cleanup beat itself.
  - Tests: x100-orch `router` `with_subagents_fixed_every_agent_runs_on_the_picked_model_and_without_it_the_router_chooses`
    and `a_turn_held_to_a_picked_model_no_allowed_harness_offers_waits_and_says_why`; x100-router `choice`
    `a_lead_fixed_to_the_chat_picks_model_runs_on_it_at_its_own_effort`; x100-app `chat_activity`
    `the_picker_fixes_subagents_to_a_picked_model_and_not_on_auto`; x100-mcp `builder`
    `send_fixes_subagents_to_the_chat_pick_and_settings_says_so`; x100-core `events`
    `a_chat_pick_without_the_flag_reads_as_subagents_free`; x100-client wording; x100-orch `capacity`
    `a_turn_queued_on_the_disk_floor_starts_on_the_next_recheck_once_the_disk_frees`, which fails on the old
    loop (the turn had not started 1 s after the disk freed) and starts 26 to 36 ms after it with the fix, on a
    50 ms recheck. Tokio's timers are real time in these tests; the project's clock is the fake one.
  - Workspace run (Linux/WSL2, no `X100_SKIP`, none SKIPPED): 1,777 passed, 2 failed, 19 ignored. Both failures
    are x100d `terminal` Codex tests ("no chunk arrived during a turn"), intermittent on this branch and on main
    af7cf177 alike (1 of 3 runs failed there). Screenshots from the real app: `fix-subagents-auto.png`,
    `-on.png`, `-sent.png` beside `capture-fix-subagents.sh`. Not verified on macOS.
- **An agent's `wait` takes no target: it waits on its inbox (2026-12-02, branch `feat/inbox-wait`; decided by
  the owner 2026-12-01, [ARCHITECTURE.md](ARCHITECTURE.md#delegation-the-inbox-and-waiting)).** The owner saw a
  project lead wait on one task while the builder's messages and its other tasks' news came in. `wait` now takes the
  progress note and an optional deadline and names nothing; anything delivered to the agent ends the wait
  (`WaitEnd::Arrived`), and the deadline ends it otherwise (`Expired`, with an `InboxItem::WaitEnded`). A `wait`
  while the agent waits resumes that wait, and one while something waits in its inbox opens none and says
  "over". A call that still names `on` is refused with what to do instead. Every client words a wait "Waiting on
  inbox" with its deadline: the app's activity line (no task id any more), the Log, the MCP status, the
  terminal and the start pack. `WaitOn`, its refusals and `MessageRecord::awaited` are gone; the signals and the
  start pack read open questions instead. A turn woken from a wait ends with `wait` or `report` like any other
  turn, or it is nudged (an automatic re-wait was tried and dropped: it brought back
  tsk_01M8JJVSTY92NFNZE6SKAFR9BD, a lead idle with a read, unreviewed report). A hand-on that names the size the
  task already has is accepted and records nothing.
  - Stored shape changed. One-off migration `scripts/migrate-inbox-waits.py`, to run with the daemon stopped on
    its data directory (`python3 scripts/migrate-inbox-waits.py ~/.local/share/x100`): it takes `on` out of
    `wait_opened` events and `wait` calls and turns `satisfied`/`cannot_happen` into `arrived`, copying each store
    to `store.sqlite.pre-inbox-waits` first. Tested on stores written by main's build
    (`x100-store/tests/inbox_waits_migration.rs`); since run on the builder's data, and the script, its test and
    its fixtures deleted in the change after (feat/issue-statuses, 2026-12-02). The stored-log fixtures
    are replaced by this build's (`faaf0923/`, `a99332f0/refused`).
  - Checked on Linux/WSL2 after merging main 0e06b00e, nothing skipped: `cargo build`, `clippy -D warnings`
    and `fmt --check` clean; `cargo test --workspace --no-fail-fast` 1,762 passed, 2 failed, 19 ignored. One
    failure is x100-mcp `a_daemon_gone_or_of_another_build…`, which fails the same way on main; the other,
    x100d `dogfood`, waited on a landing word main had renamed ("It landed on main."), fixed and then passed
    alone. The six new tests (the woken project lead and lead, the activity line, the Log, `wait` refusing a target,
    the same-size hand-on) each fail on main 0e06b00e. Not verified on macOS.
- **The builder can ask how many tasks were opened, done and discarded per day or hour (2026-12-02, PRD-119,
  ADD-38 proposed).** The throughput query, which the builder wanted to track throughput where the Tasks view's
  chart counts statuses.
  - `x100_core::task_history::throughput` replays the log through the project's own fold, as `tasks.series` does,
    and stores nothing, so no event changes shape and there is no migration. Done counts at the first merge that
    finishes a task, once, and the merge of work a lead handed on inside its task is not the task done. A
    reflection closed with no merge counts apart and never in done. Each discard that ends a task counts; since
    6ed6be40 a discarded task is never reopened. Rows are `{start, opened, done, discarded, reflections_closed,
    open_at_end}` for UTC hours or days, with totals and `open_at_start`.
  - It takes the Tasks view's one filter (`TaskFilter`, read through the same `Matcher` as `tasks.series` and
    `search_tasks`) at each bucket's end, so `--under T-004` counts one epic's flow.
  - The daemon answers `tasks.throughput` (PROTOCOL.md updated). The CLI's `x100 tasks throughput --bucket
    day|hour --from --to [--json]` with the filter's flags and the builder MCP's `task_throughput` with the
    `tasks` tool's filters print the same answer through `x100_client::throughput`.
  - Checked on 8062e1ab plus the follow-up (Linux/WSL2, `X100_SKIP=browser,containers`, `--show-output`):
    `cargo fmt --check`, `cargo build --workspace` and `cargo clippy --workspace --all-targets -D warnings`
    clean. `cargo test --workspace --no-fail-fast`: 1,757 passed, 7 failed, 19 ignored, 39 SKIPPED and not run
    (19 need a browser, 20 a container runtime). Six failures are this sandbox's network (bubblewrap
    `contained`, `the_network_is_there_only_when_asked_for`, `a_served_port_is_reachable_on_the_hosts_loopback_only`;
    x100d `expose` x2; `objective` `an_eval_given_the_network…`). The seventh, x100-orch `merge_review`
    `a_daemon_stopped_between_the_merge_made_again…`, fails with "Committer identity unknown" because the sandbox
    has no global git identity, and passes alone with `GIT_COMMITTER_NAME`/`EMAIL` set. After boxing the CLI's
    filter for Clippy: x100-tui, -mcp, -proto and -client 195 passed, 1 failed, 1 ignored, none skipped; the
    failure, x100-tui `reshape` `the_setting_is_turned_on_in_settings…`, is a race in that test (Research may be
    at work when it reads the Team view, so "x reverts it." is not yet shown); it passed in the workspace run
    and 3 times alone. The new tests: the module's 9 (filter and Fernleaf log among them), the CLI parser's,
    and `x100-mcp` `task_throughput_counts_first_merges_and_reflections_apart_over_mcp_and_the_cli`, a round trip
    through a real daemon comparing the request, the MCP table, MCP and CLI filters, and the CLI's records and
    JSON. Run by hand on the restored Fernleaf fixture (f0f19865): 12 opened, 12 done, by day and hour, and 4
    under "Build the site". Not verified on macOS.
- **Every accepted task lands on main as one squash commit (2026-12-01, branch `feat/direct-to-main`; decided
  by the owner, [ARCHITECTURE.md](ARCHITECTURE.md#landing-on-main)).** A delegator's accept squashes the task's
  own branch onto main, "T-<n>: <title>", the report's summary, "Closes T-<n>", the assignee as co-author. There
  is no lead branch, no project lead's branch work passes through and no settled ref; a task's branch starts from main
  and takes main in when the task comes back to its agent. A parent's report is a real review of what its
  children landed; accepting it lands nothing more, and a send-back returns it for follow-up children.
  - The landing guard (`x100-orch` `guard.rs`): a landing that deletes more than five lines another task landed
    (edits not counted: a hunk deletes only what it removes beyond what it adds), or a file another task added,
    is held for the builder, naming each task, its landing commit and what would go, and quoting the task's own
    words where its ask or report says it removes work. Attribution is blame along main's first parents, then
    the log's `Merged` events or the commit's "Closes T-<n>" line.
  - Review and check settings: every landing is on main, so "into main" and "every merge" both hold and check
    every task's landing; a close that lands nothing is never held. Under lead branches the default check ran
    once per piece of the builder's work; it now runs once per task (the owner may want to revisit that cost).
  - Removed: lead branches as targets (`branches::Target`, `branch_task`, `Unbranched`, `ready_unbranched`),
    the settled ref and the project lead's own-changes refusal, refreshes from a delegator's branch, `MergeInto`, and
    the per-branch check lanes (one lane per project). Kept: per-task branches, checkpoints, `adopt`.
  - Stored shapes: unchanged. `BranchRefreshed` keeps its fields, with `from` the builder for main; no fixture
    replaced, no log migration.
  - Transition (`x100_orch::land_accepted`, example `land_accepted`): lands, through the guard, each task with
    accepted work not on main (Done, or handed back to its hander), trying the worker's branch and then the
    hander's, and lists the rest. Run once with the daemon stopped; delete it in the next change. Dry run on
    2026-12-02 against a clone of the project at main 50eafbb2, the log read-only: 2 tasks have accepted work off
    main, T-084 and T-239, both listed (each branch conflicts with main); 177 accepted landings are on main.
  - Checked (branch `feat/direct-to-main`, Linux/WSL2; not verified on macOS): `x100-orch`
    `tests/direct_to_main.rs` (5) and `tests/transition.rs`; the five new tests fail on main 09887fb6 (nothing
    reaches main, the drop is not held). `cargo test --workspace`: 1721 passed, 2 failed, 19 ignored, none
    skipped; the two failures, `evidence` `a_page_is_reported_only_with_its_recording…` (on the known-flaky
    list) and `one_slot_tasks` `an_urgent_task_waits…` (a worktree-removal timing assertion), passed on rerun
    (3 of 3 and 5 of 5). Clippy and fmt clean.

- **Questions to the builder are decision cards (PRD-94, 2026-12-02, task tsk_01M8M1BPH792JPTRQJDN9R7WN3).** A
  question may carry a header, a question and 2 to 4 options (label and one-line description, "(Recommended)"
  first). The field is optional on the stored message, so old logs read as before and no migration is needed; the
  new fixtures are in `crates/x100-store/tests/stored_logs/93ef6cef`. `Message::is_builder_question()` is the one
  predicate for "the builder is asked". The app shows the oldest open card above the composer ("1 of 3", numbered
  rows, click or number key, free text answers free-form, chevron folds); the terminal lists the options and takes a
  number or text; the builder MCP lists each card in `inbox`, `send` takes `in_reply_to` with `choice` or a message,
  and `wait until=inbox` returns on a new card. An answer is the option's label or "free-form: <text>". Every open
  card counts in the needs-you list and the notification. The project lead's and leads' instructions ask decisions as
  cards. `questions.toml` lives in `crates/x100-orch/tests/scripts-single/`, because in the shared scripts dir it
  added a second harness to the window, terminal and control tests. Checked on Linux/WSL2, not verified on macOS or
  Windows; the recording is from a private Xvfb, not WSLg. Counts are in the task's report.

- **A test's socket under an agent's worktree fits (2026-12-01, branch `fix/short-worktree-paths` from main at
  f36639e4).** Worktrees were named by whole ids: a worker's task worktree was 61 characters, and a socket at
  `<worktree>/target/tmp/.tmpXXXXXX/data/x100d.sock` in a project at `/home/ant/code/x100` was 135 bytes, over the
  107 a socket's path may have. Tech and Router worked around it with `/tmp` links and `CARGO_TARGET_DIR`.
  - Worktrees are now `.x100/worktrees/<a>` and `<a>-<t>`, the last ten characters of each id, lowercase
    (`x100_store::short_id`, which sandboxes, check copies and merge scratch also use). Branches and checkpoint
    refs keep whole ids. `Git::worktrees_of` finds an agent's worktrees for the build-output walk. A worktree
    with no private store is checked for an unresolved HEAD as before; its expected branch is no longer read from
    its name.
  - A worktree made too deep for that socket is said once in the daemon's output (`x100_store::git::socket_room`,
    107 bytes on Linux, 103 on macOS). Nothing is refused, and the agent's turn input is unchanged.
  - Tests: x100-store `worktree_names` (4; with the naming reverted all fail, the socket at 146 bytes for a
    project at a 30-character folder).
  - Stale until re-measured: a build-output measure recorded before the migration names the old paths; removing
    one is refused as no longer a cargo target, and the next measure replaces it. Not verified on macOS.
- **The daemon moves onto a new build by itself, between agent turns (2026-12-01, branch `feat/self-upgrade`
  from `feat/after-merge` at f36639e4; proposed in
  [ARCHITECTURE.md](ARCHITECTURE.md#protocol)).** An install left the old daemon
  running until someone killed it, which cut every turn in flight, or until a client of another build met it idle,
  which never happened while the app and the builder's MCP server stayed connected.
  - `x100d` `upgrade`: every 30 s (`--upgrade-check-ms` in tests) the daemon compares its program on disk with what
    it started from. Once replaced, the log says `Upgrade::Pending`, and the daemon starts again at the first
    moment no turn or compaction runs in any project: it counts each loop's turns, then holds every loop's turns
    (`Orchestrator::hold_turns`) and counts again, letting them go if one started. Clients do not hold it. Past
    the daemon setting `upgrade_wait` (20 minutes) it drains (`Upgrade::Draining`): no turn starts, a held `wait`
    ends its turn with the end-the-turn answer and none is held, and a turn still running a stall timeout after
    the drain began stops with the daemon (failed, `daemon_restarted`) and is taken over.
  - It then stops as on SIGTERM; `main` drops the runtime, so the log and its lock go, and starts the new program
    with the same arguments and `--upgraded-from <build>` in its own process group. The new daemon retries the
    data directory's lock for up to 30 s and records `Upgrade::Started { from, to }`. Chosen over `exec` because
    the old daemon's children (a host after-merge run) are reparented and reaped, not left zombies of the new
    image that `killpg(pid, 0)` would still find. Works with today's `flock` lock and with T-115's `fcntl` one,
    which is not on main yet: the lock goes when the old process ends either way.
  - Warm drivers end as at any stop (`stopped when the daemon restarted`); their agent's next turn is on a new
    driver, since a provider session is not in the log for the new daemon to resume.
  - Clients: unchanged code. The app, the terminal and the MCP server reconnect to a daemon of their build and say
    `Stale::OtherBuild` for another one; the MCP server refuses calls until it is restarted from the new build.
  - Stored shapes: a new daemon event and a new setting with a default, additive; no migration, fixtures not
    replaced (no scenario writes the new event).
  - Tests, x100d `upgrade` (6, real daemon processes run from a folder of the test's own, the program replaced by
    a rename): a turn running when the program is replaced ends, and its driver was warm when the daemon stopped;
    with a client and no turn the daemon moves at once and the client follows it; a client whose daemon moves
    onto another build says `Stale::OtherBuild`; a turn that never ends (fake clock) meets the drain's limit
    while a message to another project's project lead starts no turn, then the new daemon answers it; a held `wait`
    ends its turn as the daemon drains; an after-merge command that installs the daemon is recorded once, by the
    new one. One daemon at a time is checked as a second daemon refusing the data directory and the lock free
    after the new one stops. Each was shown failing with its part reverted (no watcher: 6 of 6 fail; no wait for
    a quiet moment, turns not held, no drain limit, held wait not ended, no restart: each named test fails). The
    lock's 30 s wait has no test that fails without it: the old daemon lets go before it starts the new one.
    Run 10 times alone: 10 of 10 passed.
  - Workspace on this branch (Linux/WSL2): build, Clippy `--all-targets -D warnings` and `cargo fmt --check`
    clean; `cargo test --workspace --no-fail-fast` 1694 passed, 3 failed: x100-mcp `builder`
    `the_daemons_settings_are_read_and_changed_over_mcp` (counted 31 settings; now 32, fixed and passing),
    `a_daemon_gone_or_of_another_build…` (known intermittent; passed on its rerun), x100-orch `after_merge`
    `a_merge_into_main_runs_the_command_once_on_the_new_main` (reads the scheduled looks once, under load; passed 3
    of 3 alone; not touched here). Not verified on macOS or Windows: the relay carries the same reconnect, unrun.
- **A lead's accept of a task it handed on before per-task branches merges onto a branch for that task (T-263,
  2026-12-01, PRD Organisation, ADD Agents and drivers).** Merge failure #117716: Tech's accept of T-084 failed
  with "cannot change to '.../worktrees/<Tech>'". The first start on per-task branches (`branches::adopt`) made
  branches only for tasks an agent still held, then removed its own worktree, so a lead's accept of a task it had
  handed on whole went to `Target::Agent` and ran in the missing worktree.
  - The accept now makes the lead's branch first, for the nearest of the task and the tasks above it that the
    lead held, when it has a branch for none of them (`branches::Unbranched`, `ready_unbranched`, a
    `BranchCreated`), from the lead's own branch where it is still there, and merges there.
  - `branches::land` makes a missing worktree again on its branch, for an agent's own branch and its branch for a
    task alike.
  - `adopt` counts tasks the agent held and handed on since (anyone in the assignment chain), not only those it
    holds.
  - Checked: `x100-orch` `handed_on_accept` (3 cases: a handed-on task, a part under a handed-on task, and
    `adopt` of a handed-on task) on the fake harness with real git and a log rewritten to the earlier layout;
    the first two fail on 81aefe92 with the production error. `branches::tests` checks `land` with both worktrees
    gone, and fails without the remake. On Linux (WSL2) with `X100_SKIP=browser,containers` and no test
    SKIPPED: workspace build, clippy and fmt clean; x100-orch and x100-store pass; x100d 160 passed and 9 failed,
    8 of them the sandbox's known network, nested-sandbox and real-harness tests and one access test that passed
    3 of 3 alone. Not verified on macOS.

- **A project's after-merge command (2026-12-01, branch `feat/after-merge` from main at 6c1a6bf2;
  proposed in [ARCHITECTURE.md](ARCHITECTURE.md#after-a-merge-into-main)).** The builder sets a command x100 runs
  on main once its merges into main stop for `quiet_for` (5 minutes by default): in a sandbox as the check runs, or
  on the host as the builder, which every interface asks about first. For x100's own project it is the install
  script.
  - `SettingChange::AfterMerge` is the builder's alone (the fold refuses it from anyone else). `AfterMergeStarted`
    and `AfterMergeFinished` are the daemon's alone; the fold refuses a second start while one runs and an end with
    none under way. `ProjectRoutine::AfterMerge` is the look scheduled for when main will have been quiet.
  - A run on the host starts in a process group of its own (not a session: `unsafe_code` is forbidden and
    `setsid` needs `pre_exec`) and writes its pid, output and status under the project's store, so it outlives
    the daemon; the next daemon follows it and records its end once. Its limit kills the group. Its output is cut
    of credential values, in the log and in its file. A run that does not pass waits for the builder
    (`WaitingKind::AfterMerge`) until one passes or the command is cleared.
  - Builder MCP: `settings` shows it and its last run, `change_setting` sets it (one on the host needs a second call
    with the code the first gave, as `run_without_sandbox`), `run_after_merge` runs it now. Protocol:
    `projects.run_after_merge`. Command line: `x100 after-merge [set|clear|run]`, which asks yes or no on a
    terminal for one on the host. The app's Project card and the terminal's Settings tab show it, read-only.
  - Stored shapes: new variants and a new `Settings` field read as none when absent; additive. `stored_logs`
    passes, no migration.
  - Tests, each shown failing with its part reverted (ten reverts, run by a script and restored): x100-orch
    `after_merge` (8: only the builder sets it, a merge into main runs it once with `X100_COMMIT` = main's tip,
    merges close together and during a run run once on the newest, a merge into a lead's branch runs nothing, a
    failure is listed until a pass, its limit kills what it started, its output is redacted), x100d `after_merge`
    (2: a host run through a SIGTERM restart and one that ends while the daemon is SIGKILLed, each recorded once),
    x100-mcp `builder` `an_after_merge_command_on_the_host_is_set_only_with_its_code_over_mcp`. Each new test file
    run 10 times alone: 10 of 10 passed each.
  - Not verified on macOS. Not covered: a run on the host whose process group id is reused by another process
    while no daemon runs.

- **The daemon measures, caps and cleans each agent's build output, and sandboxed cargo keeps no incremental data
  (T-228, T-229, 2026-12-01, ADD-29).** The builder's disk alert of 2026-11-30: free disk fell to 39 GB, under the
  50 GB start floor, with about 340 GB of team build output.
  - After every turn the daemon records each agent's cargo target directories (its worktrees, sandbox home and
    sandbox `/tmp`), found by what cargo wrote in them, not by name, as a `BuildOutputMeasured` fact the Team row
    and MCP `team` show. Past `build_output_cap` (30 GB) the agent's next turn input says to run `cargo clean` or
    remove the named directories.
  - When free disk falls under `disk_floor` plus `build_cleanup_margin` (20 GB), the daemon removes target
    directories of idle agents only, largest first, until it is above again. Each removal takes the agent's
    `.x100-building` locks first, then claims the agent so the loop starts no turn on it, reads its state again,
    and checks that the path is inside the agent's own folders with no symlink, is still a cargo target, and holds
    no file git tracks. Each removal is a `BuildOutputRemoved` event in the Log; a directory left alone for a
    reason worth knowing is one `BuildOutputKept` event.
  - `Sandboxes::build_env` sets `CARGO_INCREMENTAL=0` for every sandboxed process, so it holds for any target
    directory an agent builds into, including one under `/tmp` set by hand (T-119 closed into this).
  - Stored shapes: three new event kinds and two daemon settings, additive; `stored_logs` passes, no migration.
  - Not covered: a cargo started outside x100's shim and turns (only the process check and the turn gate hold
    it), git submodules in the tracked check.
  - Checked by Tech on the merged tree (Linux/WSL2, `X100_SKIP=browser,containers`, `CARGO_INCREMENTAL=0`, no
    SKIPPED lines): workspace build, workspace Clippy `--all-targets -D warnings` and `cargo fmt --check` clean;
    core 300, store `stored_logs` 8, orch 402, proto 27 (1 ignored), client, mcp and tui 147, x100d lib, bins,
    `daemon_socket`, `build_slots`, `capacity`, `task_sandbox` and `sandbox` 22, all passed. The whole workspace,
    x100d `access`, `expose` and `objective` and x100-app `access` and `output` were not run on this tree. Not
    verified on macOS or Windows.
- **Nothing sits stuck silently, and infrastructure fails no task (T-211, 2026-12-01).** PRD-111 part D,
  items 8 to 12, and ADD-33 item 6, with the owner's rule on top: a wait for a driver past its deadline
  reported every open task of the agent failed, so a worker queued behind a weekly usage limit lost its work.
  - The deadline (`ProjectRoutine::DriverWaitDeadline`) fails nothing now. The agent stays waiting with its
    tasks in progress and is tried again whenever capacity changes; the job's firing marks the wait, listed for
    the builder as "waited too long" (`Stuck::WaitedTooLong`, was `WaitRanOut`) until a driver is found. The
    project lead's notice in the chat stays, reworded. `TaskFailure::NoDriver` is gone: no fixture and neither of this
    machine's project logs held it.
  - The watchdog (`x100-orch` `watchdog.rs`): one `ProjectRoutine::Watchdog` job per project, due when the next
    piece of work would become stuck or be told again. Its tick promotes what a free slot can take and gives
    each manager one `InboxItem::Stuck { at, work }`, urgent before normal before later, then the oldest:
    reports not reviewed (failed, or with nothing under them going) after `stuck_review_after` (1h), a
    worker's queue after `stuck_queue_after` (2h) with its tasks in promotion order, and an agent waiting for a
    driver `stuck_driver_after` (1h) past its expected start, or held after its drivers kept failing. An agent
    named as waiting is listed for the builder as "waited too long" too.
  - Throttle: the same set again only after `stuck_renudge_after` (4h), anything new at once, a set that only
    shrank not at all. The last nudge per manager is folded from its delivery (`ProjectState::stuck_told`), so
    a restart tells nobody again. `ctx::Writer::append` re-arms the job after every append and the loop when a
    project attaches; a paused project, or one where nothing could become stuck, has none.
  - The four thresholds are daemon settings with defaults, a "Stuck work" group in both clients, refused at
    zero, and in `PROTOCOL.md`.
  - Stored shapes: `InboxItem::Stuck`, `ProjectRoutine::Watchdog` and the four `DaemonSetting`s are new
    variants, and `DaemonSettings`' new fields read with their defaults; `TaskFailure::NoDriver` is removed,
    which no stored log holds. The fold's `driver_wait_ran_out` became `driver_wait_overdue` and
    `stuck_told` is new, both derived. No migration and no new fixture.
  - Tests, each shown failing with its part reverted (twelve reverts, run by a script and restored):
    x100-orch `capacity`
    `a_queued_agent_whose_wait_passes_its_deadline_keeps_its_task_and_starts_when_capacity_returns` and
    `router` `a_wait_for_a_driver_past_its_deadline_gives_nothing_up` (the old deadline put back); x100-orch
    `watchdog` (seven: a queue told with depth, wait and order; reports told urgent first, a failed one
    marked; no re-nudge in the window though a tick fires in it; a new piece told at once; a restart tells
    nobody again and promotes a slot freed meanwhile; a paused project schedules no tick; nothing told and
    no tick at rest when work flows); `watchdog::tests` (a driver wait past the threshold, a window's wait
    counted from its reset, the round's end never stuck, the nudge's words); x100-core `waiting`
    `an_agent_the_watchdog_told_its_manager_of_is_listed_as_waiting_too_long`. Updated to the new behaviour:
    x100-core `waiting` (the deadline and retirement tests), x100d `needs_drivers` (the project lead past its
    deadline goes on waiting), x100-store `stored_logs` (`WaitedTooLong` from the `refused` fixture), the
    `verify::takeover` model (a task done after its wait passed its deadline), x100-mcp `builder` (29
    settings).
  - x100-orch `watchdog` passed 10 runs of 10 alone, and `capacity` 10 of 10. On Linux (WSL2) at this
    change, with no `X100_SKIP`: workspace build, Clippy and fmt passed, and `cargo test --workspace
    --no-fail-fast` passed 1646 with 18 ignored and 1 failed, x100-orch `handed_merge`
    `a_failed_merge_of_a_handed_on_task_tells_each_agent_what_is_its_to_do`, the known intermittent one
    under load (timed out waiting for the task back with Tech), which passed 10 of 10 alone after. The run
    before it passed everything but x100-mcp `builder`'s count of the settings, since corrected. Not
    verified on macOS.

- **A worker is given no more tasks than it may run at once (T-209/T-212, 2026-12-01).** PRD-111 part A, ADD-33
  items 1, 2 and 5: workers took every task they were delegated In progress and filed `report(failed)` on some
  to put them off.
  - A delegation (or a scheduled one) to a worker that manages no one, when it has no slot free, tasks queued
    already, or a stop of the builder's on it, opens the task `Queued`: no inbox item, no turn, no worktree. The
    delegate result says `queued` and its place. Leads and manager workers are always delivered.
  - `ctx::Writer::append` promotes after every append, `TaskEvent::Promoted` with its delivery in one append of
    its own, urgent first, then normal, then later, then the one queued first. The loop promotes when a project
    attaches too, for a daemon that stopped in between. A report, a hand-on, a discard and the builder's stop of
    a task free a slot; a stop of the worker holds its queue. A send-back is never held back and may take a
    worker past its limit; nothing is promoted until it is under again.
  - `x100_core::fold::Slots` ("1 of 2 active, 1 stopped, 2 queued") is in a worker's start pack (YOUR QUEUE),
    its manager's YOUR WORKERS lines, the builder's `team` and `tasks`, and `TeamRow.slots`; the clients show
    Queued in a muted colour. `discard_task` closes a queued task; a queued task keeps its parent's completed
    report back and is waited on like any task. The worker guidance and `report` say report(failed) is for real
    blockers only.
  - Stored shapes: `TaskState::Queued`, `Opening::Queued`, `TaskEvent::Queued` and `Promoted` are new variants,
    and `AgentRecord.queued` and `TaskRecord.queued` are new fields left out when empty, so older logs fold as
    before. No migration and no new fixture.
  - Tests, each shown failing with its part reverted (eleven reverts, run by a script and restored): x100-orch
    `queued_delegations` (deleted by K5c; nine: one at a time in order, priority beats age, a restart mid-queue, a slot freed
    just before the daemon stopped, a discard, a lead, a send-back past the limit, the builder's stop of a task,
    a stop of the worker), x100-core `queue` and `transitions` (Queued rows and a queued hand-on), x100-orch
    `tools::tests::a_task_delegated_to_a_busy_worker_is_queued_and_its_delegator_told_its_place` and
    `pack::tests::a_queued_task_is_in_its_workers_queue_and_its_managers_list_of_workers`. Each new test file
    passed 10 runs of 10 alone. Updated to the new behaviour: x100-orch `one_slot_tasks` (an urgent B now
    waits for A, which took the slot), four `tools::tests` whose Backend already held the API, and x100d
    `task_sandbox` (it took a queued B for reported).
  - Open: a task stop also holds its assignee's turns (decided in R8), so a task promoted on a task stop waits
    in the inbox until the builder starts the stopped work again.
  - On Linux (WSL2) at 17f019db with these documents, with no `X100_SKIP`: workspace build, Clippy and fmt
    passed, and `cargo test --workspace --no-fail-fast` passed 1635 with 18 ignored and none failed. An earlier
    full run failed x100d `capacity` `twenty_agents_run_a_scripted_project_to_the_end_within_the_caps` (a
    worker's driver stuck Running, nothing queued; the base dacc3703 failed the same way 1 run of 8), and one hung
    in x100-orch `objective` `a_change_to_the_working_tree_during_the_eval_does_not_change_the_score`, which
    passed 5 of 5 alone after. Not verified on macOS.

- **A driver failing never fails or abandons work (T-210, 2026-12-01).** PRD-111 part B, with the owner's rule
  on top: a real task (T-214) was reported failed after its drivers failed to start three times, through no
  fault of the work.
  - No driver failure, before or after launch, reports a task failed any more. After three in a row the
    project's loop holds the agent: no driver starts for it, its task stays in progress with it, and a
    `ProjectRoutine::RetryDrivers` job tries it again after the daemon's cool-off, doubled each hold up to an
    hour. Anything new delivered to it releases the hold and calls the job off; word of its own turn failing
    (`InboxItem::is_failure_notice`) does not, so failures cannot start each other.
  - A turn that fails after launch delivers `InboxItem::TurnFailed { task, failure, redoing }` to the agent in
    the same append as `DriverEvent::Failed`; `redoing` lists the items the failed turn held, which wait again,
    and the turn input names each one. A planned handoff's last turn is not told.
  - A driver that never started (worktree not ready, sandbox not placed, harness unregistered or not starting)
    delivers `InboxItem::CouldNotStart { agent, task, failure }` to the delegator of its task, on the first
    such failure since a turn of the agent's completed. A blocked harness and a usage limit tell no one: the
    harness item and the queue already show them.
  - The builder's list shows a held agent as "Stuck: drivers failed" on a task or not, now with the task, the
    last failure in the daemon's words (redacted as before) and the retry time. It follows the retry job too,
    so a usage limit that came back before its hold's reset, which only the loop counts, is listed.
  - An assignee's own failed report is listed as "given up" until its delegator reviews it (it was skipped
    before), and the delegator's start pack says so under open business.
  - Stored shapes: `TurnFailed`, `CouldNotStart` and `RetryDrivers` are new variants, which older logs never
    hold. `TaskFailure::DriverFailures` stays, since logs hold it (T-214's report among them), though nothing
    makes it now. No migration and no new fixture.
  - Tests, each shown failing with its part of the change reverted: x100-orch `failures`
    `a_task_whose_driver_crashes_is_finished_by_the_next_and_reported` (extended),
    `a_worker_whose_drivers_keep_crashing_is_held_with_its_task_and_tries_again_on_news`,
    `a_worker_that_cannot_start_is_held_its_delegator_told_and_it_starts_once_mended`; x100-core `waiting`
    `a_failed_report_waits_until_its_delegator_reviews_it`; x100-orch
    `pack::tests::a_failed_report_stays_in_its_delegators_open_business_until_reviewed`. Updated to the new
    behaviour: x100-orch `failures` (the old give-up test replaced), `prompt_too_long` (two tests: the third
    refusal and a limit that did not hold now hold Dev), x100d `needs_drivers`
    `a_chief_whose_drivers_failed_three_times_is_listed_until_a_turn_of_its_ends`, x100-core `waiting`
    `an_agent_whose_drivers_failed_three_times_waits_until_a_turn_of_its_ends`, x100-app `roadmap` (two
    tests count the failed Waitlist form as needing the builder), and the `verify::takeover` model (held, then
    done; a driver failure never reports the task failed).
  - The fake harness's scripts match turn input by words, and the new notice says "waits for you again", so
    x100-orch `capacity` `a_chief_with_no_task_whose_drivers_fail_stops_after_three` now answers "Try once
    more." instead of "again"; x100-orch `reflection`'s project lead test now keeps its reflection open and is listed
    from the third failure; x100d `process` and `handoff_restart` expect the held agent and the notices.
  - On Linux (WSL2) at 69f12847, with no `X100_SKIP`: workspace build, Clippy and fmt passed, and `cargo test
    --workspace --no-fail-fast` passed 1621 with 18 ignored and 1 failed, x100-mcp `builder`
    `a_daemon_gone_or_of_another_build_is_never_answered_from_the_last_snapshot`, the known intermittent one,
    which passed alone after (9 of 9). Not verified on macOS.

- **A login keeps a slot for each project lead and lead without a driver (2026-12-01).** Seen in a real project with
  `terminal_drivers_per_login` at 4 to 5 on one Claude login: workers started first and held every slot
  mid-turn, and the lead Tech waited with `LoginFull` to review and merge, so the whole team stalled. Retiring
  idle warm drivers (`SlotNeeded`) could not help, since busy workers never yield.
  - Rule 6 in `x100_router::rules::machine`: a worker's new driver on a login starts only if, after it, the
    login still has a free slot for each project lead and lead without a live driver, of every project that may run on
    the login (allows a harness on it, not paused, the agent not stopped or retired, and with work in reach:
    working, waiting, or an item in its inbox). Otherwise the worker waits
    with the new capacity reason `Incompatible::LoginKeptForManagers { login }`, worded in the Log and in the
    agent's wait. The project lead and the leads use the whole cap, a warm driver keeps its slot, and a lab driver
    counts as a worker. At most all but one slot is kept, so a team with as many managers as the cap still
    gets worker work done. Manager workers (`Position::Worker { manager: true }`) count as workers, as they do
    for the usage-window share.
  - `x100_router::Occupancy` counts the kept slots (`Managers`, `keep_for`, `kept_on`). In the daemon,
    `x100-orch`'s fleet records whose agent holds each slot, and each project's turn loop tells it its
    managers and logins on every pass; a change wakes every project's waiting agents, and a deleted project is
    forgotten. A worker held back by a login no longer retires a project lead's or a lead's warm driver, which would
    only have moved the slot into the kept ones.
  - Nothing is ended mid-turn. A manager can still wait where the cap is lowered while drivers run, where more
    managers wait than the cap less one, or before a project's loop has passed since a new lead joined; then
    a driver ending, or a warm worker's driver retired for it, frees a slot.
  - No stored event changed shape for an existing log: `LoginKeptForManagers` is a new `Incompatible` variant,
    which older logs never hold. No migration and no new fixture.
  - New tests, each failing with the rule reverted: x100-router `choice`
    `workers_leave_a_slot_on_the_login_for_each_chief_and_lead_without_a_driver`,
    `a_chief_or_lead_is_never_refused_for_the_slots_kept_for_managers` and
    `another_projects_workers_leave_the_slots_kept_for_managers`, and, failing with the work-in-reach filter
    removed, `an_idle_projects_chief_and_lead_keep_no_slots`: an idle project's three managers (as ML Tutor's
    were) would otherwise have kept all but one slot of a cap of 5 from another project's workers. x100-orch's
    unit test
    `fleet::tests::a_login_keeps_a_slot_for_each_manager_until_its_driver_holds_room` checks the fleet's
    bookkeeping. No test drives the whole daemon through the starved state.
  - The loop reads its managers inside the read each pass already makes. A separate read on every pass delayed
    the loop's own turn-end messages behind a fired warm-period job, which then found the driver still busy and
    left it warm: x100-orch `prompt_cache` and `reflection` failed that way, 1 to 2 runs in 10 with the read
    in place and every run with it on a blocking thread, and 0 in 10 on the base or as built. The job's reliance
    on the loop having heard of the turn's end is older than this change and is left as it was.
  - On Linux (WSL2) at e7acd209, with no `X100_SKIP`: workspace build, Clippy and fmt passed, and `cargo test
    --workspace --no-fail-fast` passed 1618 with 18 ignored and none failed. Not verified on macOS.

- **Every driver's context stays under half its window (2026-11-30).** Decided by the owner: a session forced
  over 50% is compacted, or reset to a new driver, before its next turn. One rule for the project lead, leads and
  workers, mid-task or between tasks, in `x100_router::choose`'s `keep`: when the next turn is decided and the
  warm driver's last reported context is past `retire_at_context` (50%), it compacts first; where its harness
  cannot compact, or compacting leaves it past the share, it is retired (`ContextFull`) and a new driver takes
  the turn, mid-task as a planned handoff (`Planned(ContextFull)`) with no last turn on the full driver.
  - The turn's end no longer judges context: the mid-task `ContextFull` handoff with a last turn, and the
    between-tasks `ContextFull` retirement, are gone (`x100_router::hand_off`, `worn`). Compaction clears the
    driver's recorded context until the harness reports it again, so "still past" is judged on a fresh report.
  - A `wait` held open (T-055) ends the turn, before anything more is given to it, once the driver is past the
    share (`desk/hold.rs`, `OVER_SHARE`). What it waits for brings the next turn, which the rule above governs.
  - A driver past the share that gives up its slot leaves no session to resume.
  - The Log shows each forced compaction or reset in one line, from the new `DriverEvent::OverShare` (the
    fill, the share, and compact, cannot compact, or still past after compacting).
  - `compact_at_context` stays, as the voluntary threshold after an accepted task, with its default lowered
    from 50% to 40%, so a warm driver compacts where a task ends before it is forced to mid-task. This resolves
    the open question of the start-pack entry below. No stored setting was renamed or removed, so there is no
    migration; the stored-log test lists the changed default.
  - No stored event changed shape: `OverShare` is a new `DriverEvent` variant, which older logs never hold. No
    new fixture.
  - New tests, each failing without its fix (checked by reverting each piece): x100-orch `context_share` (3:
    a worker mid-task compacts; a harness that cannot compact gets a new driver; one still past after
    compacting gets a new driver, which without its fix compacts again without end and never finishes),
    x100d `keep_session::a_chief_past_half_its_window_in_a_held_wait_ends_the_turn_and_compacts_before_the_next`,
    x100-orch `prompt_cache::a_warm_driver_past_the_share_evicted_on_slot_pressure_starts_fresh`, and five
    cases in x100-router `choice`. x100-orch `router`'s between-tasks test and x100-router `upkeep`'s tables
    were rewritten for the new rule, and x100d `handoff_planned`'s context case, whose last turn no longer
    exists, was removed.
  - On Linux (WSL2) at 00451d76, with no `X100_SKIP`: workspace build, Clippy and fmt passed, and `cargo test
    --workspace --no-fail-fast` passed 1612 with 18 ignored and two failures. x100d `access`'s
    mention-with-a-space test passed when run alone. x100-mcp's build-mismatch test, intermittent since T-226,
    passed 5 of 8 runs alone on this branch and 3 of 8 on 901b3943. An earlier full run failed x100d
    `capacity`'s 240-second scripted project, whose script reports no context, and it passed alone three times
    in under 5 seconds. Not verified on macOS.

- **A start pack fits in 100,000 characters (2026-11-30).** Measured by the builder on 9 agent sessions:
  six first prompts were over 200,000 characters, median 282,000, and `claude-sonnet-4-6` and
  `claude-opus-4-6` refused theirs as too long. The diff "since the task began" (median 136,000, at most
  500,000) counted everything the branch had merged from main, the transcript tail took what the budget left
  (median 107,000), and each other open task carried its whole note.
  - The pack carries no diff. The current task names the branch its work merges into when accepted, with
    `git diff --stat <branch>...HEAD` and `git diff <branch>...HEAD -- <path>` (`branches::merge_target`),
    and nothing for a task that merges into main.
  - The whole pack takes at most 100,000 characters (`pack::PACK_CHARS`), as the owner asked: keep a
    driver's context under half its window. The tail takes at most 20,000 and ends with the position to read
    back from with the new agent tool `read_transcript`, a low-risk recall of the caller's own transcript, at
    most 200 entries and 20,000 characters a call. Each other open task is one line, its note cut to 160
    characters, pointing to `read_task`. A turn's input takes at most 60,000 characters.
  - Claude 4 models are offered a 200,000-token window and Claude 5 models a million
    (`claude::context_window`, for the listed and the discovered models alike).
  - `retire_at_context` defaults to 50%, not 70%, decided by the owner. Kept stored-log fixtures folded the old
    default; the stored-log test expects the new one for those by a named list of changed defaults.
  - No stored event changed shape: `read_transcript` is a new `ToolCall` variant, which older logs never hold,
    as `read_file` was. No migration and no new fixture.
  - New tests, each failing without its fix: x100-orch `pack::bounds_tests` (9; the diff test failed on
    main's own pack sources, the rest under a mutation of their fix, except
    `a_task_that_merges_into_main_names_no_branch`, which guards the skip and fails only when the skip is
    removed), and x100-harness `claude_4_models_have_a_200k_window_and_claude_5_models_a_million`.
  - On Linux (WSL2) at 8854515d, with no `X100_SKIP`: workspace build, Clippy and fmt passed, and `cargo test
    --workspace --no-fail-fast` passed 1610 with 18 ignored and none failed. Not verified on macOS.
  - With `compact_at_context` also at 50%, a warm driver past half its window between tasks was retired
    rather than compacted. Settled by the entry above.

- **Every task of a lead or a worker on its own branch (T-093, 2026-11-30).** Decided by the owner on
  2026-11-28, which changed the decided default in `docs/ARCHITECTURE.md`. Every task a lead or a worker holds
  now runs on its own branch, `x100/<agent>-<task>`, in its own worktree, whatever its `max_concurrency`.
  Accepting a task merges only that task's commits, so no "forward checkpoint" commits are needed. A one-slot
  agent runs one driver at a time: its idle driver gives up its slot before the next task's starts, and it
  takes its tasks by priority, then oldest first. The working directory, checkpoint, start pack, each turn's
  "Current task" line, sandbox, recorded pages, the gate's workspace and merges follow the task, and a
  subtask's branch starts from, and merges back into, the delegator's branch for the task above it. An item
  about a task the agent handed on whole goes to its slot for that task. A done task's worktree, build output
  and sandbox go once no driver works in it, its agent runs no process and holds the task no more. The branch
  stays. On the first start of this build, each lead or worker that has its own worktree and holds tasks with
  no branch has its uncommitted work committed, and each such task's branch starts from its branch
  (`branches::adopt`). Nothing is lost, but the first merge of each of those tasks may still carry the commits
  the tasks shared. After a restart, each open task whose driver the restart ended is taken over on its own
  slot, one at a time for a one-slot agent
  (`one_slot_tasks::after_a_restart_mid_task_a_one_slot_worker_takes_up_both_its_tasks_in_turn`). No stored
  event changed shape, so there is no migration and no new fixture. New tests, each failing before the change:
  x100-orch `one_slot_tasks` (4), the unit tests `a_report_on_a_task_handed_on_whole_goes_to_that_tasks_slot`
  and `a_turn_names_the_task_its_driver_was_started_for`, and x100d `task_sandbox` (1). `task_branches` failed
  5 of 8 copies run side by side before the routing fix, and 0 of 18 after it; main passed 8 of 8.
  `prompt_too_long` and `repair_head`, from main, were rewritten for per-task slots. On Linux (WSL2) at
  615266d5, with no `X100_SKIP`: workspace build, Clippy and fmt passed, and `cargo test --workspace
  --no-fail-fast` passed 1559 with 18 ignored and one failure, x100-mcp's build-mismatch test, which T-226
  found intermittent and which failed once and passed twice when run alone. The `merge_review` checks that run
  against the wall clock (`checks_of_merges_into_different_branches_run_side_by_side` and the two
  running-check tests) fail under heavy load on main's build as well as this one. The project lead still keeps one
  branch for all the builder's tasks, so a builder task's work reaches main with whatever else is on it: see
  Open questions. Not verified on macOS or Windows.
- **Queued agents released by one reset start in priority order under load (T-227, 2026-11-30).** `route::decide`
  read the clock afresh for each agent of a pass, so a reset the clock passed mid-pass let a lower rank start before
  the one ranked above it. This was seen on the builder's host at load about 30, and beside 48 busy loops.
  `evaluate` now reads the clock once per pass and gives that time to every judgement. The next pass, started by the
  window job's `reconsider()`, sees the reset for every agent alike. x100-orch `start_order` fails on 17d984e1 (3 of
  3) and passes with the fix. The x100d capacity test is unchanged and passed 25 of 25 beside 48 loops, against 8 of
  12 on base. Tech's rerun of the merged tree, with X100_SKIP=browser,containers and no skips: fmt and workspace
  Clippy clean, x100-orch 342 passed and x100d capacity 4 passed. Linux only; macOS and Windows not verified.
- **Task size 1 to 5, daemon half (T-223, PRD-115, 2026-11-30).** A task has an optional `size` (1 to 5). It is set by
  `raise_task` and `delegate`, and changed only by its delegator (`set_task_size`) or the builder (`tasks.set_size`,
  MCP `set_task_size`). Each change is a `SizeSet { size, why }` event shown in the task's timeline. The five
  meanings live in `x100_core::size`, which the tool text and the pack guidance use. A read-only outcomes
  projection holds size, first size, turns, send-backs and time to Done. The pack's task lists and the MCP
  `tasks` and `task` show size next to priority. The event shape is new and needs no migration; fixtures are at
  `stored_logs/f0f19865` (the `expose` scenario is not saved: no network in the sandbox). The Tasks worker's
  whole-workspace run of its tree: 1551 passed, 12 failed (the same 12 fail on main 17d984e1: sandbox, network and
  real-harness tests), 39 SKIPPED (browser, containers). Tech merged it beside T-215 by hand: both add tools, so
  there are now 61. On the merged tree, fmt and workspace Clippy were clean, and core, memory, gate, client,
  proto, orch, tui and mcp passed 906, stored_logs 8, x100d memory and protocol 19, and app roadmap 6, with no skips.
  The desktop and terminal badges are App's task. Not verified on macOS or Windows.
- **Worker scratchpad (T-215, PRD-112/ADD-34, 2026-11-30).** Every agent has a short-term scratchpad apart from its
  long-term notes. It is folded from events (`ScratchWritten`, `ScratchUpdated`, `ScratchPruned`,
  `ScratchPromoted`), so it survives a handoff and a restart. It holds at most 24 entries and 8000 characters, and
  an entry lasts a week by default. The start pack shows a 2000-character excerpt as `YOUR SCRATCHPAD` after
  `YOUR MEMORY`. Managers read a report's scratchpad with `read_memories` and `promote` an entry to a note, which
  records its source. `memories.list` answers both tiers, and `x100_client::memory::memory_view` lays them out
  as two sections. The event shapes are additive and need no migration; fixtures are at `stored_logs/9f2b6ed6`.
  Tech's rerun of the merged tree, on Linux with X100_SKIP=browser,containers and no skips: fmt, workspace
  Clippy, core, memory, gate, client, proto, orch, tui and mcp (896 passed, 1 ignored), stored_logs 8, and x100d
  memory and protocol 19. The whole workspace, macOS and Windows were not verified. The desktop, terminal and
  MCP views are the sibling task.
- **"Prompt is too long" is its own failure (T-226, 2026-11-30).** A model refusing a prompt as longer than
  its window fails as `PromptTooLong` on Claude Code, Codex and Antigravity. It holds no login and cools nothing
  off. The next driver prefers a wider window or gets half the shortenable prompt, and after three refusals the
  task goes to its delegator. A turn's inbox items take at most a quarter of the window; the rest wait,
  unhandled. The Claude terminal reads a limit from its screen only on Claude Code's own notice line, so a typed
  prompt that mentions limits no longer holds the login. A usage limit whose hold did not keep its pair out now
  counts toward the three. The builder's `harnesses.release_window` (MCP `release_window`, `x100
  release-window`) ends a wrong hold. On Linux with X100_SKIP=browser,containers and no skips: core 277, drivers
  70, router 39, orch 199, client 64, proto 27, x100d 19, tui 67, mcp 14 and stored_logs 8 passed, as did
  workspace build, Clippy and fmt. Both regressions fail on 17d984e1. The x100-mcp build-mismatch test was
  intermittent (1 of 3 solo). The whole workspace, macOS and Windows were not verified.
- **An agent whose worktree HEAD does not resolve still starts (T-205, 2026-11-30).** Before committing or
  comparing, the daemon checks the agent's worktree HEAD. When it names a branch the daemon cannot resolve,
  such as a sandbox-only topic or a deleted ref, the turn starts with a note naming the path, what HEAD names
  and the expected branch. Nothing is committed and the private topic is kept, so the agent can repair it.
  On Linux WSL2 the workspace build, Clippy and fmt passed, as did store git 28/28 (never-created and
  deleted refs) and orch repair_head plus undone_merge 3/3. Network-only bubblewrap, expose and eval cases
  could not run without a network route, and the container backend was SKIPPED. macOS is not verified.
- **Spec titles and links (T-004, 2026-11-30).** The Specs view shows the code and curated
  title alongside a distinct Markdown summary. Links by code and ID open the same thread. Spec
  writes reject missing and code-only titles, including wrapped codes. On Linux, workspace build,
  Clippy and formatting passed on `a64f0e21`. The workspace suite recorded 1,459 fully exercised
  passes, 17 failures, 18 ignored tests and 39 browser or container skips. All 35 merge-review
  tests passed on rerun with a higher file descriptor limit. Eight failures across app access,
  bubblewrap, port exposure and eval networking remain. macOS and Windows were unverified.
- **Status updates stay in chat (PRD-77 and T-121, 2026-11-30).** The builder inbox and the app and
  terminal chat use the same test for a written project lead question. A reply wait on a status is refused
  within the project lead's turn. Project attach closes unresolved legacy status waits, cancels their deadlines
  and wakes the project lead. Genuine questions, replies between agents and handed-on task report waits retain
  their behavior. The integrated `cfdf3b90` passed Linux workspace build, Clippy and format and 524 focused
  tests, with zero skips, failures or ignored tests in that focused run. The isolated workspace results,
  including eight environment failures and 25 named skip markers, are on the task. Native desktop evidence
  is `fil_01M8PEQQZBVAX5QEWPJKR1ZEAB`. The structured PRD-94 question marker passed in scratch integration.
  macOS and Windows remain unverified.
- **Compact Log outcomes (PRD-77, 2026-11-30).** The shared Log shows a rated outcome for a successful
  low-risk action and shows a task comment once with its task number and rule. A 30-second window counts
  same-agent, same-host reads across intervening successful writes. Each write keeps its method and path.
  Held, denied, failed, Medium and High actions keep their lifecycle rows. The terminal's `x100 log --raw`
  shows the underlying events. The App, terminal and builder MCP now share the Compact, housekeeping and
  Audit selectors (T-182, `25a234bf`). MCP pages keep cumulative group references, and `wait` returns
  deltas with an optional raw log. On Linux, 154 scoped tests passed with zero skips, including
  20,000-event virtualization and the wrong-build reconnect regression, along with scoped Clippy and
  format. The native recording is `fil_01M8PMVAQ0H05TVWC78GQY5DSK`. On a scripted fixture's fixed one-hour
  interval, 232 baseline rows became 122 Compact rows, with 232 raw. The same measurement on this
  project's own log is pending.
  On Linux, workspace build, Clippy and format passed on `171a9c09`. The split workspace suite recorded
  1,453 fully run passes, eight failures matching earlier environment diagnostics, 18 ignored and 25 named
  skip or partial-skip markers in `cmt_01M8PH2RQR2K4JPZ944BXVZJDF`. All 37 benchmark tests ran, including
  14 Chromium cases. Focused projection and terminal tests on `96efced6` passed 13 and 4 respectively.
  The final Xvfb recording is `fil_01M8PFX1FPVTB5F3XKBGZJ10D6`. macOS and Windows remain unverified.
- **The undo check names a sandbox tip the daemon refused (T-184, 2026-11-29).** A commit that would
  undo merged work is checked against the branch the daemon holds, after the sandbox's tip is taken. A tip
  that does not follow that branch is refused by the import, and the check now returns that refusal rather
  than comparing the worktree with the branch's older tip, which still held what the sandbox dropped. A
  worktree that follows its branch still commits a merge's own deletions. Tests: x100-store `git`
  `a_sandbox_tip_that_does_not_follow_its_branch_is_named_not_compared_with_the_old_tip` (fails before, passes
  after) and `a_worktree_following_its_branch_commits_after_a_merge_deleted_files`. Store and orchestrator
  suites: 358 passed, 0 failed, no skips. Full workspace on 5ea1e136 with X100_SKIP=browser,containers and
  TMPDIR=/dev/shm: 1453 passed, 8 failed (environment: x100-app access ×2, bubblewrap ×3, x100d expose ×2,
  x100d eval ×1), 18 ignored, 39 skipped (19 browser, 20 container). Not verified on macOS or Windows.
- **Warm-driver stop and handoff (2026-11-29).** A stopped warm driver's slot stays reserved until
  the project loop receives its exit and prepares the successor's handoff. A wake during cleanup stays
  pending. The held-cleanup regression recorded Wake in all 20 baseline runs and Handoff in all 20
  fixed runs on the worker's test base. On landed main plus the isolated fix, 148 orchestrator and
  18 daemon tests passed, including the unchanged long-wait test. Scoped build, Clippy and formatting
  passed. `X100_SKIP=browser,containers` emitted zero skips in that run. macOS and Windows remain unverified.
- **Planned work can be discarded (2026-11-29, PRD-6 and PRD-90).** The project lead and branch managers can
  discard planned work with a reason. `list_planned_tasks` uses the same opening-order numbers as the
  roadmap. Discarded tasks leave the roadmap and retain their number, thread and reason. The existing
  task-opening payload still replays, and the new fixture covers both discard events. Standalone tip
  `24a78e59` starts at `8e333b0`. The discard scenario, eight stored-log tests and six desktop roadmap
  tests passed. The Linux workspace test run before the MCP inventory test update recorded 1,401 fully
  exercised passes, 11 failures, 39 skipped checks and 18 ignored with `X100_SKIP=browser,containers`.
  The updated MCP inventory suite and focused stale-daemon and merge-check reruns passed. The report
  names the failures and skips. Xvfb with OpenGL shows the before and after roadmap and retained thread
  (fil_01M8MA5YERH2YZ3PY3SNSZZD9X). macOS and Windows remain unverified.
- **Every unanswered project lead question shows in the builder's waiting list (2026-11-29).** The shared list
  keeps each question open until its reply arrives, including questions the project lead asks without opening
  a wait. Ordinary sends answer the newest open question in chat order, and new threads preserve open
  questions. On the isolated build, all 14 core waiting tests, the MCP and terminal regression, the
  desktop waiting-list test, and all eight stored-log tests passed. Router is handling the separate
  warm-driver stop and handoff race. macOS and Windows remain unverified.
- **Agents read the project's files (Core worker, tsk_01M8M35NF9CMK5FHQQAM4F3XPA, 2026-11-29, reviewed by Tech).**
  A new agent tool, `read_file { file }`, **proposed (Tech, 2026-11-29)**. A text file comes back as text, at
  most 256 KiB; a PNG, JPEG, GIF or WebP image as an MCP image block, at most 5 MiB. Other kinds, larger files
  and ids of no file of the project are refused, saying why. Ruled `tool.recall`, like the spec read was. So a
  screenshot or patch the builder attaches can be opened by the project lead and by the worker it is handed to, by the
  id their items now give. The fake harness and Antigravity's ACP get text only. Stored shape: one additive
  `ToolCall` variant; fixtures not regenerated. Tests: x100d `attachments` (fails without the tool) and x100-orch
  `mcp` `read_file_gives_a_text_file_as_text_and_an_image_as_an_image`. Not verified on macOS.
- **One-off migration of the driver pin (Core worker, tsk_01M8M0Q1VAPF87HY7S0CCTDPCT, 2026-11-29, reviewed by
  Tech). Touches stored logs. Completed with the daemon stopped and first of the migrations; the executable
  script and one-off test were then deleted under the owner's rule. A project's log is the `events` table of
  `projects/<id>/store.sqlite`, not
  `events.jsonl`, which is only the fixtures' dump. In every project it replaces each `driver_set` event and each
  `set_driver` action's events in place with the new additive `ProjectEvent::Removed { migration, what }`, keeping every seq,
  time and actor, so citations of seqs stay exact. The Log names the migration date and what it removed.
  The migration kept and listed inbox items, waits and driver records that referred to a removed action. A wait on
  a removed decision ended at the daemon's next settle. It refused a held daemon or project lock and
  an action link it could not replay. A comment or other text quoting an action id was kept byte for byte.
  It backed up each changed log to `store.sqlite.pre-driver-set` with
  sqlite's backup API and changes it in one transaction. The owner's
  migration rule (decided 2026-11-29) is in AGENTS.md, CONTRIBUTING.md and ARCHITECTURE. Historical verification was
  the x100-store `driver_set_migration` test on fernleaf with hand-written rows in the pre-PRD-83 shape (not written
  by that build): today's build refused them before, opened them after with the same state, and a second run changed
  nothing. The test source and executable migration were deleted after the builder ran them.
  Driver effort is checked at admission, using the project lead's sticky chat pick as the override. Older starts
  admitted under the builder-message override still replay, as checked in `x100-core --test fold_replay`
  and the store migration test.
  Not verified on macOS.
  During development, the Core worker's sandbox tokens appeared in its hosted model transcript. The builder
  confirmed the tokens are local to this machine and the planned restart retires them.
- **A turn queued for a driver now starts once a driver is found or a wait ends (Router worker,
  tsk_01M8JRAKEYP74HZM6WKJ7KB25K, 2026-11-29, reviewed by Tech). Touches drivers and turns.** ML Tutor's project lead
  on 02765793: the router ran the project lead at the builder's last chat pick, and the fold let an out-of-range effort
  start only while a builder message waited, so every project lead start that a report, a comment or a wait's end
  brought was refused three times and given up on silently, after its wait for a driver was marked found. PRD-83's
  `chat_pick` already fixed the refusal. Now the end of a wait for a driver is written in the same append as the
  start or the turn; a queued agent is put to the router again when a driver goes warm, so it can take that room;
  the queued-turn tests cover these retries. Not verified on macOS.
- **Sweep: x100-app, x100-tui, x100-client, x100-mcp (App worker, tsk_01M8JPM3WT20G6C4YFJKHK30DR, 2026-11-29,
  reviewed by Tech).**
  - Dead code, trivial and redundant tests, and copies go: 73,474 to 73,019 lines of Rust. Tests: app 124 to 123,
    others unchanged. Each removed redundant test names its covering test in its commit message.
  - **One rule for the question a builder's message answers, in x100-client** (`waiting::question_answered`): its
    reply-to, else the project lead's newest open question (proposed, project lead, 2026-11-28). The app, the terminal and MCP
    all use it; before, the terminal and MCP took the oldest.
  - Task numbers and the Log's file names are each worked out once in x100-client. Copied words in the clients
    now take x100-client's shared words: trial state and transcript end reasons in the terminal, evidence kinds
    and the chat pick in MCP.
  - The app names an `@`-picked Windows path by its WSL path (not verified on Windows).
  - The app rig's settle waits on events instead of a 60 s cap. Stale capture scripts `capture-output.sh` and
    `capture-reshape.sh` go.
  - **Gaps found, not changed:** the app has no team History, which PRODUCT promises; "in Files" for a check's
    full log names something neither client can open; the app works out why a driver ended and never shows it.
  - **Checked:** the App worker's whole-workspace run with `X100_SKIP=browser,containers`: 1,369 passed, 9 failed
    (this sandbox's network, access, dogfood and expose tests, which fail on base), 39 SKIPPED and not run.
    On Tech's merge, the tui test `attach` (from the attachment ids) no longer compiled against the sweep's
    `Screen::wait_for`, fixed in the merge's follow-up. Tech reran the app, terminal, client and MCP tests
    with `X100_SKIP=browser,containers`. Two app access tests failed as on base. The recorded-page evidence
    test and the fake-provider end-to-end run's browser verification were skipped.
- **The owner's 14 decisions of 2026-11-28 (builder msg_01M8JNBADW5A78DSWXJB1QFDVZ), recorded, and the three that
  differed built (Turns worker, tsk_01M8JNCKNFANGFA3K45TEANVC5, 2026-11-29, reviewed by Tech).** Each is marked
  **decided (owner, 2026-11-28)** in PRODUCT, ARCHITECTURE and BENCHMARK, and removed from both Open questions lists.
  - **Built:**
    - **Rating:** the project lead's rating rates each new builder task as well as the first message, but not a
      reflection, and only while the chat pick is Auto.
    - **Unanswered messages:** a builder message that says in words it needs no reply is handled once read, so
      it gets no reminder and no notice.
    - **Waits:** a wait on a report, reply, decision or job that already happened is over at once, and its
      answer says what happened. Only a wait on something that can no longer happen is refused.
  - **Not built:** the pilot's "a round's reporting turn may finish past its budget, counted in the score". It
    needs a task before the pilot runs.
  - **Stored shapes:** additive only (`ChiefRating`'s flattened `"task"` key, `OneOffPurpose::RateTask`); no
    fixtures regenerated, and every older fixture set folds as before.
  - **Checked:**
    - The Turns worker ran the merged tree with X100_SKIP=browser,containers, in three parts covering the
      workspace: 1416 passed, 9 failed, 39 skipped and not run. The 9 failures are this sandbox's: dogfood,
      expose ×2, objective's network eval (no `/etc/resolv.conf`), app access ×2, and the 3 bubblewrap network
      tests. x100-bench with a browser: 37/37.
    - On Tech's merge, the workspace build, Clippy and formatting passed. Core, orch, client, router, proto,
      store and bench passed with `X100_SKIP=browser,containers`. The 14 skipped bench tests ran in the
      browser-enabled rerun, which passed 37 tests. The daemon run had 158 passes and four failures:
      dogfood, expose (two tests) and the network eval.
    - Not verified on macOS.
- **The daemon never commits away merged work (T-091, tsk_01M8JE4MK4DF7SADFVX8C8RB5Q, 2026-11-29, built by the
  Core worker, reviewed by Tech). Touches git handling.** Before the daemon commits an agent's worktree at
  `delegate` or `report`, x100-store's `Git::undone_merges` checks whether the commit would put files back as
  they were before a merge into the branch. If so, the commit is refused, naming the files and merges, with
  `git checkout HEAD -- <files>` to keep the work. An accept landing on such a delegator lands on the branch as
  committed and leaves the worktree alone. Tests: x100-orch `undone_merge`, which fails before the fix, and x100-store
  `git` `a_worktree_put_back_before_a_merge_names_what_committing_it_would_undo`. How checkpoint 2b689d78
  became Tech's branch head on 2026-11-28 is still unexplained. Not verified on macOS.
- **The builder's attachments reach agents with their file ids (tsk_01M8JSPG12S5G1Y1P6Z1SRF5FP, 2026-11-29, built by
  the Core worker, reviewed by Tech).** Inbox items and the start pack name each file by id:
  `Attached: fil_… (name)` on a message or task, `[attached: name (fil_…)]` in the project lead's chat, the current
  task's files after its ask, and `[file: name (fil_…)]` on evidence in thread lines. Agents still can't read a
  file's bytes. Tests, each failing before: x100d `attachments`, x100-mcp
  `a_file_sent_over_mcp_reaches_the_chief_with_its_id`, x100-tui `attach` and x100-app `window`.
- **A failed merge of a handed-on task's accept is told to the right agents (T-064, tsk_01M8J2E1C2DHSB9GX0788PGK1T,
  2026-11-29, reviewed by Tech).** The worker is told it is back with it to resolve, and the lead that it is back
  with the worker. Items are worded for whoever reads them (2606cf34, dc6a21bb, 9e48addd). Test: x100-orch
  `handed_merge`, which fails before the fix.
- **T-005, the sticky chat pick, is done with PRD-83 (f1102949, merge d918b63b).** The daemon keeps the builder's
  pick per project (`ChatPickSet`). It survives a client restart, is set and shown over MCP `send` and `settings`
  (with no MCP test yet), and goes back to Auto. The terminal's view and setting of it wait for
  `x100 send --model/--effort`.
- Tech's rerun of the four above on merge d0f467f6 (`X100_SKIP=browser,containers`, none SKIPPED): x100-store 61,
  x100-orch 274, x100d `attachments` 1, `protocol` 11, `review` 8, `keep_session` 6, `done_on_main` 1, x100-mcp
  `builder` 7, x100-tui `attach` 1, x100-app `window` 3, all passed; clippy `-D warnings` on the six crates and fmt
  clean. Not verified on macOS or Windows.
- **x100d `dogfood` passes again: a sandbox's cargo no longer depends on the daemon's PATH (2026-11-29, built by
  Tech). Touches sandboxing (the build-slot cargo shim).** From the build slots (c098cbe4, f44d6fa7) on, the shim in
  `sb/builds/bin/cargo` ran the first cargo on the daemon's `PATH` when `~/.cargo/bin` had none. A sandbox that
  did not show that cargo, such as a wrapper of the builder's, exited 127 on every cargo command
  ("ionice: failed to execute …"), a merge's check among them. That check was "could not run", so the merge
  waited for the builder, and `a_repository_opens_as_a_project_and_a_worker_builds_tests_and_lands_a_change`
  failed at dogfood.rs:434. The shim now takes `$CARGO_HOME/bin/cargo`, the toolchain the sandbox's setup names,
  then the next `cargo` on its `PATH` that is not itself, and with none it says to show the toolchain.
  - Test: x100d lib `a_cargo_the_sandbox_does_not_show_is_found_in_the_toolchain_it_is_told_of`, which fails without
    the change with the same `ionice` line.
  - `dogfood` in Tech's sandbox, with a wrapper `cargo` first on `PATH` and `CARGO_HOME` on the real toolchain:
    9e779405 failed 1 of 1, at :434 with "Change and check" Promoting; the fix passed 2 of 2. With no wrapper, 9e779405
    passed 2 of 2, so the cause depends on the machine's `PATH`. The builder's host failure is taken to be this
    one, which is not confirmed on the host.
  - Not verified on macOS.
- **x100d capacity "7 drivers live on a cap of 6", explained and fixed (tsk_01M8J21K21AWCJDCW1KP2QWSP6,
  2026-11-28, built by the Router worker, reviewed by Tech).** The project's job clock fired jobs without the
  writer lock, so a driver's end, appended with the cancel of its warm-period job, was refused when that job fired
  between the commit's read and its append. The driver stayed live in the log after its room went back, and later
  starts for its agent were refused "already acts". The job clock now fires under the project writer
  (`Scheduler::writer`). Also: the router neither reuses nor frees the room of a warm driver that has ended; a swarm
  driver acts for its own task (`driver::acts_for`), which also charges its cost there; no turn starts in a round a
  charge has ended; a start the log refuses is retried and is not a failure. Load (32 cores, 48 busy loops, the
  worker's runs): x100d capacity 10 of 10 alone and loaded, orch swarm 20 of 20 and 20 of 20; before the lock fix
  x100d failed 1 in 10 alone. Tech's rerun after the merge: core 238, jobs 21, router 36, orch 273, x100d lib 12,
  `capacity` 4, `build_slots` 1, `done_on_main` 1 and `keep_session` 6, all passed; clippy and fmt clean. Follow-ups
  are with the Router worker (tsk_01M8M15ZGX03ETJM0P8Q6FGCE1). Not verified on macOS.
- **A Done builder task's work reaches main again (real_e2e red main, 2026-11-28, built, reviewed by Tech).**
  x100-app `real_e2e` `the_same_run_goes_through_on_the_fake_provider` failed at real_e2e.rs:470 from keep-session's
  merge (a38017d7) on, for two causes. Claude Code 2.1.332 in a terminal moves an MCP call still open after 114 s
  into the background, so a held `wait` stopped holding the turn and the project lead reported the builder's task with
  its lead's work still open: both Claude Code drivers now set `CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS=0` and
  `CLAUDE_CODE_DISABLE_MCP_TASK_BACKGROUND=1` (`HELD`). And a turn whose held wait was answered inside it, then
  ended without `report` or `wait`, counted as having waited and was never nudged; it is now a turn without
  progress (`turns::unfinished`). New x100d `done_on_main` checks by commit that a Done builder task's work is on
  main; it fails on 4a9dd5f3. The worker's real_e2e fake-provider runs: 3 of 3 idle, 2 of 2 under load, up to and
  including the main check; the headless-Chromium step after it was SKIPPED (no `/snap/bin/chromium` in
  sandboxes). Tech's rerun after the merge (`X100_SKIP=browser,containers`, nice'd): x100-harness lib 48 and
  `claude_terminal` 8, x100-orch 271, x100d `done_on_main` 1, `keep_session` 6, `handoff` 4, `review` 8 and
  `beginning` 1 pass, real_e2e as above with its browser step SKIPPED; clippy on drivers, orch and x100d and fmt
  clean. Not checked here: real_e2e's browser step and x100d `dogfood` (needs a network), both for the builder's
  host run. Open: a completed `report` is not refused while a task delegated under it is still open (follow-up
  raised). Not verified on macOS.
- **The container backend's `stop_process` returns only once the process has ended inside (2026-11-28, built,
  reviewed by Tech). Touches sandboxing.** The load flake in `container::a_served_port_is_reachable_on_the_hosts_loopback_only`
  ("from a" at contract.rs:976) was a real bug: a stopped server still answered in its container. The helper's
  `exec` now takes the stop signal first and treats a runtime client killed by it as a stop too, `kill` waits until
  `run` has ended the command and all it started, and the host gives a container's `exec` 26 s (bubblewrap keeps
  3 s) before killing it; a normal stop returns as soon as the command ends. The contract test changed only in its
  message. New `x100-sandbox --test container_stop` drives the real `Container` backend on a stand-in runtime:
  base 0 of 3 runs, fixed 5 of 5 idle and 5 of 5 beside 48 busy loops (the worker's runs), 3 of 3 in Tech's rerun.
  Tech's rerun of the merged tree (`X100_SKIP=containers`): workspace build, clippy on x100-sandbox and fmt clean;
  bubblewrap contract 18 passed, 3 failed for want of a network in the sandbox (`contained`,
  `the_network_is_there_only_when_asked_for`, `a_served_port_is_reachable_on_the_hosts_loopback_only` at
  contract.rs:945), 20 container tests SKIPPED and not checked; x100d `sandbox` 1 and `daemon_socket` 2 pass. Not
  verified on a real Docker or Podman runtime, nor on macOS: the builder's run is `cargo test -p x100-sandbox --test
  contract container::` and `--test container_stop`. A driver in a container is still stopped on x100-harness'
  own grace, which may be shorter than the runtime needs (follow-up raised).
- **A limit nothing gives a reset for backs off instead of holding the account an hour (owner, 2026-11-28, built,
  reviewed by Tech). Touches drivers and logins (how long a spent account is held).** A Gemini key's
  `RESOURCE_EXHAUSTED` 429, or any limit whose words and reported windows give no reset, holds the account 2
  minutes, doubling on each repeat up to `limit_fallback` (60 minutes); a turn that completes on the account resets
  it. Logins follow the same rule, since it applies only when nothing gives a reset. The backoff is recorded with
  the limit (`UsageReported.backoff`, `BackoffReset`, both read by default from older logs), so it survives a
  restart, and the Log line names the account, the cool-off and its count, never a key. Tests: router
  `a_limit_with_no_reset_backs_off_from_two_minutes_doubling_to_the_fallback_until_a_turn_completes`, orch
  `a_keys_limit_with_no_reset_cools_off_two_minutes_doubling_to_an_hour` and
  `a_turn_completed_on_the_key_starts_its_cool_off_again_from_two_minutes`, store
  `a_keys_backoff_and_its_reset_read_back_after_a_reopen`. Fixtures `stored_logs/71379007` (expose and dogfood
  left out for want of a network). Rerun by Tech after the merge (`X100_SKIP=browser,containers`): workspace build,
  clippy and fmt clean; core 236, router 35, store 60, client lib 44, drivers 96, orch 271, x100d `capacity` 4,
  `process` 12 and `handoff` 4 pass, at load 34 to 86. No whole-workspace test run. Not verified on macOS; no real
  Gemini key was used.
- **No client answers from a snapshot the daemon has moved on from (2026-11-28, built, reviewed by Tech).**
  `x100-client` `Client::stale` says once whether the state a client holds is the daemon's now: the connection is
  lost, or the daemon is another build. `Stale::says` writes the shared words, ending with how that client is
  started again. The builder's MCP server refuses every tool call while the client is stale, including a call the
  connection went down under; that was the cause of a project shown "paused" after it was resumed on a new
  daemon, and of MCP `inbox` saying "Nothing waits for you" while `x100 waiting` listed the project lead's question. The
  terminal's full screen and the app show the words above everything until their own build is back. Tests:
  x100-mcp `a_daemon_gone_or_of_another_build_is_never_answered_from_the_last_snapshot` and
  `the_terminal_and_mcp_list_the_same_waiting_items`, x100-tui and x100-app `stale`; capture `capture-stale.sh`.
  Rerun by Tech after the merge with the driver-pin and per-agent-branch changes: x100-client lib 44, x100-mcp
  `builder` 6, x100-tui `stale` 1, x100-app `stale` 1, `other_build` 1 and `connecting` 3 pass; clippy on the four
  crates and `cargo fmt --check` are clean. The WSL relay is not exercised by a test. Not verified on macOS or
  Windows.
- **No driver pin: a task's list of models, and the chat pick (PRD-83, with T-005 / PRD-13, 2026-11-28, built,
  reviewed by Tech). Touches drivers (routing).** `DriverPin`, `set_driver` and every `driver` field are gone, with
  no compatibility form. `delegate` takes `models`, an ordered list of model and effort pairs checked against what
  the allowed harnesses offer inside the assignee's range; the router follows it in order, skips pairs that failed
  on the task, fails over on spent, cooling, disallowed or failed entries, and falls back to the cheapest past its
  end. The builder's chat pick belongs to the project (`ChatPickSet`, `Project::chat_pick`), set by `chat.send`
  `pick`, MCP `send` `model`/`effort`/`auto` and the app's picker, which follows it across restarts; it is the
  project lead's only pin, and Auto keeps the warm picked driver until its warm period ends. Each driver records what chose
  it (`Driver::chosen`), and the Log says so. Fixtures: `stored_logs/f1102949` (expose and dogfood left out, no
  network). Evidence: `capture-chat-pick.sh` (Xvfb, OpenGL). Tech's rerun on the merge with PRD-89
  (`X100_SKIP=browser,containers`, none skipped): workspace build, clippy and fmt pass; core 236, router 34, gate
  80, client 54, mcp 7, proto 27, drivers 96, store 59, all pass; x100-orch 268 passed, 1 failed under load
  (`capacity` `a_chief_with_no_task_whose_drivers_fail_stops_after_three`, a 500 ms wall-clock sleep, 6 of 6 alone
  after); x100d `review`, `keep_session`, `handoff`, `rating`, `beginning`, `protocol`, `process` and `capacity`
  pass. No whole-workspace test run. Not verified on macOS.

- **A task handed on between agents running several tasks keeps each agent's work apart (2026-11-28, built,
  reviewed by Tech, PRD-89, T-064). Touches git handling.** Each agent's branch for a task is
  `x100/<agent>-<task>` in `.x100/worktrees/<agent>-<task>` (the owner agreed to the name on 2026-11-28), not one
  `x100/<task>` shared by every agent the task passes through. The worker's branch starts from the hander's branch
  for the task, so earlier work moves down with it; an accept merges into the hander's branch for the task
  (`branches::Target::Task`) and a report merges the reporter's own, so each merge carries only its own task's
  commits. A failed merge of a handed task tells the accepting agent it is back with the worker to resolve, and the
  worker that it is back with it; `pack::items::describe` words each item for its reader, so a task item read
  after the task moved on no longer tells the worker it is its to report. A `wait` on a merge that gave a handed
  task back to the caller is over at once. Tests: x100-orch `task_branches` and `handed_merge`, both failing before
  the change. Tech's rerun on the merge (`X100_SKIP=browser,containers`, none skipped): x100-orch 268, x100-store
  59, x100-core 236, x100d `review` 8, `keep_session` 6, `handoff` 4, all pass. Still open: an agent with
  `max_concurrency = 1` keeps one branch for all its tasks (approved follow-up). A task running on an old
  `x100/<task>` branch when the daemon starts on this build is not carried over to the new name. Not verified on
  macOS.

- **Load flakes, part two (2026-11-28, built, reviewed by Tech).** The x100d `beginning` restart test read the chat
  by message id, and ids made in the same millisecond do not sort by time, so the answer could come first; it now
  reads the chat's order and waits with `until` (under 96 busy loops on 32 cores, base 78 of 80, fixed 40 of 40).
  A product fix in x100-harness Antigravity: a tool call agy reports already completed, with no update after, now
  has its result, where the turn had a call and no result (unit test
  `a_tool_call_that_comes_already_completed_has_its_result`; base 5 of 12, fixed 12 of 12 under load). The x100-app
  window test opens the project lead's terminal once its leads are listed (base 4 of 10, fixed 10 of 10 under load).
  x100-bench `climb` and the x100-orch objective round-at-budget test did not reproduce; a failure now names the
  rounds' failed scenarios and the events around the round's end. The bench's wall-clock scoring limits are
  unchanged. Tech's rerun on the merge (`X100_SKIP=browser,containers`, none skipped): x100-harness lib 48,
  `beginning` 1, app `window` 3, `objective` 12, all pass. Still to do: the objective sandbox-probe wait; a
  whole-workspace run. Not verified on macOS.

- **`git stash` in a sandbox, and the daemon's commit race (2026-11-28, built, reviewed by Tech). Touches git
  handling.** A sandbox's view of the repository's refs no longer holds the builder's own stash, which had shown
  their uncommitted work to every agent and made every `git stash` inside try to delete it, which the read-only
  common dir refused. Inside, stash push, list, pop and apply, new tags and branches, `reset` and `rebase` work;
  deleting a ref does not (git 2.34 locks `packed-refs` for every deletion), and after the last stash entry is
  dropped or popped a later `git stash apply` re-applies it: ARCHITECTURE says so, and a `git` shim refusing that is
  planned after the security gaps. The daemon's commits of one worktree run one at a time, so a report and a handoff
  in the same second no longer fail with an empty error (log #24730), and git errors carry what git said on both
  streams, with URLs cut of secrets. Tests: bubblewrap contract `everyday_git_that_writes_refs_works_inside` (fails on
  `02765793`); x100-store `commits_of_one_worktree_at_once_make_one_commit_and_no_error` (fails 3/3 without the fix),
  `a_commit_git_refuses_says_why`, `the_daemons_commit_works_from_a_worktree_with_a_private_store`, `said_tests` (2).
  Not verified: macOS, the container backend, git other than 2.34.1.
- **Bounded disk and build slots for agents' builds (ADD-29, 2026-11-28, built, reviewed by Tech). Touches
  sandboxing.** A lean dev profile in the root `Cargo.toml` (`line-tables-only` for the workspace, no debug info for
  dependencies, incremental on): build, test `--no-run` and clippy of the workspace in one fresh worktree went from
  104.6 GiB / 874 s to 28.5 GiB / 281 s (32 cores, WSL2); two branches at once took 54.5 GiB, each running its own
  tests. Sandboxes get `CARGO_HOME`/`RUSTUP_HOME` naming the builder's read-only toolchain: of `~/.cargo` only `bin`,
  `git` and `registry` are shown, never `credentials.toml` or `config.toml`. A `cargo` shim first on every sandbox's
  `PATH` takes one of `build_slots` (2) flock'd files in `build_slots_dir` while cargo runs, waits for
  `build_memory_floor` (8 GB) and runs at low priority (`nice`/`ionice`, `taskpolicy` on macOS, untried); it is
  cooperative, and the builder's own wrapper shares the slots. Of a folder the builder names only `slot0..slotN-1`
  are shown, and the daemon refuses one that is a link, broad, the home, in a `.git`, or holding credentials,
  x100's data or a project. The private git config names the agent, so a plain `git commit` works inside. Tests:
  x100d `contain::slot_tests` 3/3, `build_slots` (15 refusals), `daemon_socket` 2/2; contract
  `bubblewrap::an_agent_commits_under_a_name_of_its_own`; orch `toolchain_tests`. Fixtures: `stored_logs/f44d6fa7`
  (33 of 35; `expose` and `dogfood` keep `9e5fcfef`'s). Tech's review run on the merge: build, clippy and fmt pass;
  the bubblewrap contract 17 passed and 3 failed (the network-only `contained`, `the_network_is_there_only_when_asked_for`
  and `a_served_port_is_reachable_on_the_hosts_loopback_only`, "Network is unreachable" in that sandbox, so not
  checked); x100d lib 11, `daemon_socket` 2, `sandbox` 1, `build_slots` 1, `gate` 4; x100-store `git` 23, `log` 16,
  `stored_logs` 8; x100-gate all pass. Not verified: macOS, the container backend (`X100_SKIP=containers`).

- **Tests that raced the daemon under load now wait on what it announces (2026-11-28, built, reviewed by Tech).**
  x100d `tests/common/until.rs` (`until`, `until_while`, `working`, `HUNG`), shared by path with the app's
  tests: a wait lasts while the project still works towards what it waits for, and fails at once, with the
  project's state, when nothing is left working; the client catches up with the daemon before the test reads on;
  `HUNG` (10 min) is only a hang guard, and `create_project` uses it. The x100-mcp merge test approved before the
  merge was held for review and now waits for "Waits for your review"; `MergeView::stage` reads an action still
  being ruled on as `Ruling`, so a client folding event by event never sees a merge landing before it is held
  (x100-orch `a_merge_the_gate_has_not_ruled_on_never_reads_as_landing_event_by_event`); 30/30 alone, 10/10 under
  load, base 0/10. The x100d review wait-on-merge tests (base failed 8 of 9 under load) pass 10/10 under load.
  x100d sandbox (waits only; every containment assertion unchanged), expose, memory and triage wait with `until`;
  two picked the project lead's reply by its place in the chat and now go by id. Not fixed and raised: the restart test,
  bench climb, the antigravity driver test, objective's round-at-budget and the app window test
  (tsk_01M8JGBG86CAVTDS9FMQ0F1S6H); a product race in per-agent driver slots (tsk_01M8JGBKVQBNGM8HY5D5XVQVK7).
  The capacity test's "7 drivers live over a cap of 6" was not reproduced in 17 runs and is not explained; the
  test now replays the log and fails on the first state over the cap, naming the events around it.
- **A delegator above a task handed on whole keeps its wait (2026-11-28, built, reviewed by Tech).** Handing a
  task on, at any depth, takes no wait from anyone above. Every delegator in the chain may `wait` on its report
  (`Assignment::delegated_by`), and an agent that handed it on waits in it (`Assignment::handed_on_by`, any depth).
  A report ends only the waits of the agent it reaches, the delegator of the assignment it was made under
  (`settle::reaches`). So the project lead's wait across a lead's hand-on ends with the lead's report, made once the work
  below is accepted, and not with the worker's. A send-back ends none, and a wait opened after a report below is
  not over. A delegator's progress note on a handed task is kept as its own (`TaskRecord::handed_notes`) and no
  longer overwrites the worker's; it is the task's note again when the task comes back. Checked by `x100-orch`'s
  `every_delegator_above_a_hand_on_waits_for_the_report_that_comes_to_it` and
  `a_wait_opened_after_a_report_below_a_hand_on_is_not_over`, which fail on 02765793 and on keep-session alone.
- **Failure classification and failover (PRD-84, T-011, 2026-11-28, built, reviewed by Tech).** Touches drivers
  and logins. Antigravity's quota notice ("⚠ Third-party quota reached. … Resets in 126h29m45s.", sent as
  assistant text in a Completed turn) is a usage limit, not the agent's answer and not "no progress". It spends a
  "third-party" window over the login's non-Gemini models until the reset read from the packed delay (`d`, `h`,
  `m`, `s`), and work moves to the login's Gemini model or another account. Gemini's 429 `RESOURCE_EXHAUSTED`
  spends the account for `limit_fallback` instead of cooling one model off; on a Gemini key harness a per-minute
  429 therefore holds the key for an hour, since the documented shape can't tell per-minute from daily. Codex
  0.171.0's `warning` "Code Mode is unavailable because … Code mode will fail closed" (seen with
  `codex-code-mode-host` missing, and for any other reason it fails closed) blocks the harness, and its Log line
  says the model cannot reach x100's tools; "Falling back to direct tools" is passed on as a warning only. The
  model's own words are not classified. A project lead with no task avoids its failed harness and model on its next driver. A usage-limit failure
  is recorded with its reset, and its Log line names the account, the words and the time. `UsageWindow` has an
  optional `models` scope, checked by round trips through serde, a store reopen and the orchestrator's stored
  report; fixtures from this build come with the driver-pin change. Failure texts with their
  sources are in `crates/x100-harness/fixtures/failures/`: the Antigravity one is the builder's recording, the
  Codex one was recorded against x100's fake provider, and the Gemini one is the shape in docs/HARNESSES.md, not a
  recording. Not verified on macOS; no real Antigravity, Gemini or Codex provider call.
- **The bench's run tests pass from an agent's worktree (2026-11-28, built, not yet reviewed).** x100-bench's
  tests made each run's directory under `CARGO_TARGET_TMPDIR`. Under `.x100/worktrees/<agent>/target`, the
  run's daemon socket path went over the limit of about a hundred bytes, and climb and endings failed: "too
  long a path for a socket". `tests/common`'s `dir()` now uses the system's temporary directory. From a
  worktree's own target, with Playwright's Chromium, all 37 tests of x100-bench pass. At load average about 90,
  climb failed once at climb.rs:66 (scores), and it passed alone. That case is with the load-flake task. Not
  verified on macOS, where the limit is 104 bytes and `TMPDIR` is long.
- **The bench's record of a held request names its host again (2026-11-28, built, not yet reviewed).** On
  02765793, x100-bench `fair` `the_solo_agent_holds_no_key_and_reaches_nothing_off_the_allow_list` failed at
  fair.rs:145. Its gate still held the off-list write and the script still denied it with a 403. Only the
  operator's record changed: since 3f29b344 (egress, T-051) it read "POST / to off-list.invalid", the Log's
  wording, where the test looks for "POST off-list.invalid". The record is the bench's own now, method then
  address, host first ("POST off-list.invalid/"). The Log, the app and the terminal keep "POST /path to host".
  `egress::tests::a_held_request_is_recorded_by_its_host_then_its_path` fails on the old wording with the
  builder's message. With Playwright's Chromium in the sandbox, all of x100-bench passes: 21 unit tests, climb,
  endings, fair, reach, report and suite, from a short `CARGO_TARGET_DIR`. From a worktree's own `target`,
  climb and endings fail for a socket path over the limit. Our sandboxes' runs had skipped these tests as
  needing a browser, which is how the change went unseen. Not verified on macOS.
- **Agents keep their session while they wait (2026-11-28, built, not yet reviewed).** On Claude Code and
  Codex, headless and in a terminal (`Support::holds_calls`), the desk holds a `wait` open for up to four minutes
  (`x100_orch::WAIT_HOLD`), following the log with no lock held, and answers it with what reached the agent's
  inbox, given to the running turn (`DriverEvent::ItemsGiven`), so the agent deals with it in the same turn
  instead of ending it and starting another with a new start pack and a branch update. At the bound it answers
  that nothing came yet and the next `wait` on the same thing resumes the open wait; after 30 minutes of nothing
  it tells the agent to end its turn. The bound comes from measurements on the fake provider: Claude Code 2.1.332
  ends a tool call at 60 s unless `MCP_TOOL_TIMEOUT` is set, and Codex 0.171.0's `exec` hands its model a running
  cell at about 31 s unless the call's first line asks for a longer yield (`#[ignore]`d
  `how_long_claude_code_keeps_a_tool_call_open` and `how_long_codex_keeps_a_tool_call_open`, with an MCP tool
  `hold` added to the fake provider). The drivers now set `MCP_TOOL_TIMEOUT` and `tool_timeout_sec` to ten
  minutes, and the guide asks for the `exec` pragma. A comment from an agent's supervisor or the builder rides
  on its next tool result as a steer. A supervisor's `comment` with `stop`, or the builder's new
  `agents.interrupt_turn`, ends the running turn (`DriverEvent::TurnInterrupted`); the comment, marked `stop` on
  its record, starts the next. Each item given inside a turn is logged with how it came (`ItemsGiven.via`,
  `wait` or `steer`), its kind in the item's `Delivered` as for a turn's first items. `wait` now also takes the task an agent handed on with `delegate` `held`. The fake
  harness holds only for a script with `supports = { holds_calls = true }`, and plays what a held `wait`
  answered with as the next input of the same turn; with turns one at a time (`serial`, the fake clock) nothing
  is held. `x100d --wait-hold-secs` shortens the hold for fake harnesses only. Checked by
  `x100d --test keep_session` (six tests: a report answering a waiting project lead in one turn, a steer on a busy
  worker's next tool result, a stop, the bound and a resumed wait, a wait in a handed-on task, and the stall
  rule), `x100-orch`'s `only_the_assignees_supervisor_stops_its_turn`, and the terminal drivers'
  `*_in_a_terminal_keeps_a_tool_call_open_as_long_as_x100_holds_one`. Not built: Stop turn controls in the app,
  the terminal and the builder's MCP server, which have the protocol method to call. Not measured yet: turns per
  hour on this project's own log after the change, which needs the daemon to run this build.
- **No sandbox can reach the daemon's socket (2026-11-28, built, not yet reviewed).** The builder's own tools were
  kept from agents by the tool catalogue alone, and no test pinned that no sandbox shows the daemon's socket.
  `x100d --test daemon_socket` runs one probe from inside an agent's, a preview's, a check's and a lab driver's
  sandbox, through a real daemon. The socket is not at its path, connecting there fails, no socket anywhere the
  sandbox shows has its device and inode, and nothing of the data directory is shown but the sandbox's own `sb`
  directory, a lab run's own checkout and the proxy's certificate. The same probe on the host finds the live
  socket and connects. With the data directory added to any one kind's programs, that kind's probe connects to
  the daemon (`CONNECT 0`) and the test fails. Checked on Linux (WSL2) with bubblewrap,
  `X100_SKIP=containers,browser,agy`: 2 passed. Not verified on macOS or on the container backend.
- **Egress lines name method and path; a git push is high risk (2026-11-28, built, not yet reviewed, PRD-75).**
  A request out is now kept and shown with its path, never its query, fragment or user information
  (`egress_path`), and git's smart HTTP is told from its path and the discovery's `service`: a fetch is
  `egress.git.fetch` (Low, any host) and a push `egress.git.push` (High, any host), so at "High risk only" a push
  waits and a fetch goes. A code host's API writes keep `egress.forge.write` (Medium). `x100d --test gate
  a_git_fetch_goes_through_a_push_is_held_and_each_line_names_its_path` failed on main (`ad9e6bed`: the push
  discovery and the push both went, 200, and each line read only "POST github.com") and passes here; so do the
  new `x100-gate --test table`, `x100-vault --test proxy` and `x100-core` tests. `Request::Egress` and
  `RoutineEgress` have two new optional fields (`path`, `git`), which an older log does without; the stored-log
  fixtures were not saved again from this build, since this agent's sandbox cannot commit. Every harness now
  starts with its own telemetry switches on (HARNESSES, "What a harness sends besides the work"). A second round
  closes two ways past the push rule: the service is told from the percent-decoded, normalised path (an encoded
  `git%2Dreceive-pack`, a trailing `/` and `;params` were Medium and let through on the first build, `3f29b344`)
  and from git's push `Content-Type` and `Accept`; a path that does not decode is `egress.path.unclear`, High.
  Webhook and bot secrets and token-like segments are cut from the path, and the redactor runs over it. A third
  round matches git's service names whatever their case (`/o/r.git/GIT-RECEIVE-PACK` was a forge write on
  `5dd68d9b`) and reads every `Content-Type` and `Accept` value whole (a push type sent as a second
  `Content-Type`, or with a byte that is not visible ASCII, reached the gate as no git at all there).
- **A sandbox writes nothing of the repository but its own branch (2026-11-28, built, not yet reviewed).** A
  sandbox showed the project's `objects`, the whole `refs/heads/x100` directory and its reflogs read-write, so an
  agent could delete or rewrite any object and move any other agent's branch; `config`, with remote addresses,
  and the hooks were readable; and the worktree's `.git` link and its administrative `commondir` and `HEAD` were
  writable, which the daemon's own git reads outside the sandbox. Now each worktree's branch has a private store
  under `.x100/git/`: new objects and the branch's ref go there, the repository's objects are a read-only
  alternate, `config` is a sanitized copy, hooks are hidden and the links are read-only. The daemon takes the
  work in (`Git::sync_in`, objects re-indexed so a misnamed one cannot enter, fast-forward only) before every read
  or move of a branch and writes its own moves back, and refuses to commit in a worktree whose `HEAD` names
  another branch or which has a `config.worktree`; a rewound or rewritten branch is refused at the agent's
  report with words saying how to put the work back on top. Every git x100 runs has `core.fsmonitor` off: on the
  base commit a `core.fsmonitor` planted in a worktree's `config.worktree` ran its program under x100's own git,
  outside the sandbox (`x100-store --test git a_planted_fsmonitor_runs_nothing_outside_the_sandbox` failed
  there, "x100's git ran the planted program"). A checkpoint with 20 private stores costs about 24 ms against
  11 ms. Since the builder's own git packed this repository's refs at 13:27 on 2026-11-28, which detached
  the read-write ref mount in every sandbox made before (agents' commits inside failed with "Read-only file
  system", and the daemon committed for them at report), a sandbox's git takes a git directory x100 owns for the
  repository's common one, with nothing mounted under the repository's `.git` but its objects, read-only:
  `x100-sandbox --test contract bubblewrap::a_ref_pack_on_the_host_leaves_commits_inside_working` fails on main
  (`ad9e6bed`) and on the first build of this change (`1c663648`) and passes here. x100's own git never packs
  (`gc.auto=0`, `maintenance.auto=false`). Nothing the daemon makes, binds or reads under a path an agent
  writes is followed through a link (the login's place, the drivers' directories and process logs in the home,
  the preview's log, the Claude Code session file, the store's refs, `config.worktree`, the Codex socket). A preview shows the checkout's `.git` read-only and none of `.x100/`. Design in ARCHITECTURE,
  "What a sandbox shows of the repository". Checked on Linux (WSL2), bubblewrap, in this agent's sandbox:
  `x100-sandbox --test contract bubblewrap::git_inside_cannot_touch_the_repository` failed on the base commit
  (`cc94ecce`: it removed and overwrote an object, read the remote's token, saw the hook, rewrote the link) and
  passes here; `x100-store --test git` has five new tests of the taking; `x100d --test sandbox` now has a worker
  commit inside its sandbox and that commit reach main. The container versions of the contract tests did not
  run (`X100_SKIP=containers`: no container runtime works here). Not verified on macOS. Under the new layout
  `git_inside_cannot_touch_the_repository` asked its config, hook and remote questions of the repository's own
  `.git`, which the sandbox no longer shows, so those lines could not print; it now asks the same of the git
  directory the sandbox's git uses (no remote token in its config; its config, hooks, `packed-refs` and
  `refs/x100` not writable), and with that directory and `refs/x100` mounted read-write it fails.
- **A sandbox shows the least of a login (2026-11-28, built, not yet reviewed).** Every agent's and lab's sandbox
  showed every terminal harness's login directory read-write (`~/.claude`, `~/.codex`,
  `~/.gemini/antigravity-cli`, with their session history), seen from inside the project lead's sandbox on 2026-11-27.
  Now a sandbox shows only the login of the harness its driver runs on, and of it only its token file, bound into
  a directory of the agent's own where the program's sessions and history go. A sandbox made for one login is
  made again for another. Codex and Antigravity drivers fail at their first token refresh, saying to sign in
  again outside x100. The design and what it leaves (the token is still readable by the agent's commands; the
  agents on a login share one directory for Claude Code's refresh lock) are in ARCHITECTURE, "What a sandbox
  shows of a login". Previews never showed a login. Checked on Linux (WSL2), in this agent's sandbox:
  `x100-orch` `login_tests` (three, mount level, run everywhere); `x100d --test sandbox_real` with the real
  `claude` 2.1.332 and `codex` 0.171 on dummy logins, which failed on the base commit (`cc94ecce`) for both
  programs and passes here, where they are installed (CI's `X100_SKIP` names them); `x100-sandbox --test
  contract bubblewrap::login_link_is_writable`. The container version did not run. A real `claude -p` on the
  builder's login with only the bound token in a fresh home answered and wrote nothing into `~/.claude`. Not
  verified on macOS or on the container backend, and no token refresh was observed: that a Claude Code
  refresh reaches the builder's file is read from its code.
- **Daemon settings are read and changed over the builder's MCP server (2026-11-28, built, not yet reviewed).**
  This touches what the builder alone may change. `daemon_settings` lists all 22 settings `daemon.set_setting`
  takes, group by group, each with its value, its default, what it does and the `change_daemon_setting` call that
  changes it, and the connected decision models with whether each is on (no credential), all in
  `x100_client::daemon_settings`' words, which the terminal's daemon page now also takes for "the default" and the
  decision models (`Row::default_words`, `decision`). `change_daemon_setting` takes a name and a typed value or
  `reset`, sends `daemon.set_setting` (or `decision_model.set_enabled` for `decision_model`), and answers with the
  new line or the daemon's own refusal. A field whose `ask_before_on` is `Some` (today running without a sandbox)
  is never turned on by one call: the first is refused with the app's question and a random code, and only a later
  call that gives it back as `confirm` turns it on (one setting and value, once, five minutes,
  `crates/x100-mcp/src/confirm.rs`); off needs no code. Connecting or removing a decision model takes a key and
  stays in the app. The daemon records each change as `Actor::Builder`, the same as from the app, so the two cannot
  be told apart in its log, and no client words daemon events. Checked by `x100-mcp --test builder`
  `the_daemons_settings_are_read_and_changed_over_mcp` (all 22 lines in the shared words, a raised cap read back,
  the daemon's refusals in its words with nothing changed, a decision model not connected, a reset, and the
  daemon's log holding exactly the two changes, by the builder) and
  `an_unsafe_switch_never_turns_on_in_one_call_over_mcp` (one call with any `confirm` guess refused and still off,
  the code turns it on once, off with none, the used code refused, and the log holding on then off, by the
  builder; it fails with the confirmation taken out); before this change both fail, the tools not existing. That
  no agent reaches either: `x100-orch`'s `no_agent_tool_reads_or_changes_the_daemons_settings`, which fails if a
  tool by either name, or any name with "daemon", joins the agents' catalogue, and checks no `ToolCall` parses
  from them; the daemon's socket is not among the paths a sandbox shows (`x100-orch/src/sandbox.rs`), which no
  test here checks. Docs: `docs/MCP.md`, PRODUCT (Settings for every project), ARCHITECTURE (The builder's MCP
  server). Not verified on macOS or Windows.
- **The project lead's live activity list folds from its foot, scrolls in itself, and says each step once (2026-11-28,
  built, not yet reviewed).** The builder's report (msg_01M8HXDTNM9VTV3X32C6B6W0BH): a long expanded list could
  only be folded from its top, pushed far up the chat, read "Run Run turns analysis script", and showed a failed
  "Read log" in red with nothing saying why. An expanded turn's steps are now a list of their own, at most 25
  lines high (`chat::activity::VISIBLE_STEPS`), that scrolls inside itself; it follows the newest step while it is
  at its foot and holds still once the builder scrolls up, and the chat itself follows new steps only while it is
  at its foot. A chevron button under the last step folds the list. A step's line is
  `x100_client::words::step`, which drops the verb when the target already opens with it or a form of it ("Run
  the tests", "Running the tests"). A failed step keeps its reason (`ActivityStep::Tool::error`, from the tool's
  result, or what it streamed when the result is empty, or "Failed, and the tool gave no reason."), always opens,
  says the reason first in red, and says it in a tooltip on hover. Checked by `x100-app --test chat_activity`
  `a_long_live_list_scrolls_in_itself_follows_the_newest_and_folds_from_its_foot` (a fake project lead's turn in three
  batches: 25-line height, the newest in view, the fold button between the list and the composer, the composer
  unmoved, the list holding still while scrolled up, the failed step's tooltip and details, following again at
  the foot, folding), which fails with the scroll-following, the height cap or the follow-only-at-the-foot rule
  taken out; by `x100-app`'s `a_command_described_with_its_verb_reads_the_verb_once` and
  `a_failed_step_keeps_why_it_failed`; and by `x100-client`'s `a_step_says_its_verb_once`. Seen in the real
  window on Xvfb with `crates/x100-app/screenshots/capture-activity.sh` (`activity-scrolled-up.png`,
  `activity-failed-open.png`, `activity-fold-button.png`); in this sandbox llvmpipe's Vulkan drew nothing on
  Xvfb, so the app ran with `VK_ICD_FILENAMES=/nonexistent.json` and drew with OpenGL. The terminal interface's
  chat has no activity list (it says only "The project lead is working…"), so none of this applies there yet. Not
  verified on macOS or Windows.
- **The app leaves "Connecting to the daemon…" however fast the daemon answers (2026-11-28, built, not yet
  reviewed).** Through the WSL relay the handshake and the snapshot took about 0.2 s, and the main window made its
  session only after the opening (about 0.9 s), so the client's `Reset` and `Connection` broadcasts had gone by
  and the window stayed on "Connecting to the daemon…" on the new-project composer. A session now subscribes,
  then reads the new `Client::is_ready` and takes a snapshot the client already holds; `ready`'s `Ok` does the
  same, and so does `Reset`, once. The client also no longer gives up when its first connection is cut off before
  the snapshot (a relay restarted, a daemon gone) or when nothing answers within `startup_timeout`: it tries again
  with its backoff until it holds one. Only another build, a daemon that cannot be launched, or closing ends it.
  `Client::connect` keeps its limit, so the terminal's commands still end with "no daemon answered". After 3 s
  of connecting, the window says which step it waits on (nothing answering, the daemon's hello, its state, or a
  window that has not taken it) and why the last try failed (T-008). The contract is in `docs/ARCHITECTURE.md`,
  under Protocol. Checked by `x100-app --test connecting`:
  `a_window_made_after_the_client_took_its_snapshot_opens_on_the_first_project`,
  `a_first_connection_cut_off_before_its_snapshot_is_tried_again` and
  `a_window_connecting_for_a_while_says_which_step_it_waits_on`, which fail on the build before this change, and
  by `x100-client`'s `a_window_still_connecting_says_which_step_it_waits_on`. Not verified on Windows: the
  relay's case is played on Linux by a socket that hangs up during the handshake.
- **A test that cannot run here fails, unless the run asks to skip it (2026-11-28).** At the builder's request, a
  test that needs what the machine lacks (a sandbox, a browser, a session bus, an installed program) fails and
  names what is missing, by one rule, `missing` in `crates/x100-sandbox/tests/common/available.rs`, which the
  tests of x100-sandbox, x100d, x100-app, x100-tui, x100-mcp, x100-bench, x100-recorder, x100-harness, x100-orch
  and x100-vault include by path. A run that knows its machine lacks something lists it in `X100_SKIP` (for
  example `X100_SKIP=browser,claude`), and the tests that need only that print "SKIPPED, as X100_SKIP asks" and
  return. `X100_REQUIRE_SANDBOX`, `X100_REQUIRE_BROWSER` and `X100_REQUIRE_SESSION_BUS` are gone, since failing
  is now the default. CI's Linux job names `claude,codex,agy`, and its macOS job also names
  `sandbox,bubblewrap,containers`. Nobody has run the workflow with this change. The `#[ignore]`d tests that
  spend money or use the builder's logins (`X100_REAL_LOGINS`, `X100_REAL_PROVIDERS`, `X100_REAL_DECISIONS`) and
  the `print_reference` tool fail when run with `--ignored` but without their opt-in, rather than passing having
  done nothing. Left as it was: `desktop_off` off Linux, where there is no session bus to test, prints "SKIPPED"
  and passes. The by-hand dogfood check (`docs/DOGFOOD.md`, `CANNOT_RUN_NESTED`) names the benchmark's
  browser tests with `--skip`, beside the recorder's and the evidence test, so they run on the host and in CI.
  A skip prints `SKIPPED <test>: needs <name>, which X100_SKIP names: <why>`; a passing test's output reaches the
  log only with `-- --show-output` or `--nocapture`, so a run that skips counts its skips that way.
  Checked in an agent's sandbox (Linux, WSL2, lean profile without debuginfo), with no `X100_SKIP`: build,
  clippy and fmt clean; 1,261 passed, 51 failed, 16 ignored. 34 failures are this rule naming what the sandbox
  lacks: 18 need a browser (the benchmark's 14: climb 1, endings 6, fair 2, reach 2, suite 3; the recorder's 3;
  the app's evidence test) and 16 need a container runtime (the sandbox crate's `container::` tests). 9 fail as on the base in these sandboxes, for no network or Docker's socket. 7 run the
  real `claude` or `codex`, which are on this sandbox's path but cannot be mounted into a sandbox nested in it
  ("bwrap: Can't bind mount /oldroot/home/ant/.local…"); they skipped quietly before wherever neither was
  installed. 1, the merge-order test in x100-orch's `merge_review`, passed 3 of 3 alone. With
  `X100_SKIP=browser`, climb and endings print one `SKIPPED` line each and pass. Not run: CI with this change, and
  macOS.
- **Built:** every milestone that runs on the fake harness, M0 to M16 with S1, M3T, M12D and M12I. See [Accepted
  milestones](#accepted-milestones).
- **Proven on real models:** the end-to-end run passed on 2026-11-13, on Codex. A builder's brief became a todo
  app on the project's main branch, and a follow-up edit was deployed through Homebox. The project lead worked alone, so no
  team has run on a real model. See [The owner's goal](#the-owners-goal-of-2026-11-12-met).
- **Latest whole-workspace runs recorded:** after R16, the orchestrator's run on 2026-11-20 with browser, sandbox and
  session-bus tests forced on: 1,200 passed, 1 failed (a merge-order test, passing 20 of 20 alone, being traced) and
  16 ignored, clippy and fmt clean. Earlier runs are in each milestone's entry below.
- **Settings name x100's version and build; the version is 0.1.0-dev (2026-11-28).** The version is set once,
  under `[workspace.package]` in the root `Cargo.toml`, and every crate takes it with `version.workspace =
  true`; `x100_proto::VERSION` carries it beside `BUILD`. The foot of the app's Settings tab and the last line of
  the terminal's Settings both read `x100_client::words::version_tag()`, such as "x100 0.1.0-dev · build
  511a185bd33d" at this change. Nothing compares or stores the version: the handshake compares builds, the stored-log fixtures
  hold no version, and the MCP servers' and the Codex driver's `CARGO_PKG_VERSION` now say 0.1.0-dev. Checked on
  Linux (WSL2) by `x100-app --test rename`, which asserts the tag from the real constants and that it is drawn
  under Delete project (it failed with the tag's element renamed), and `x100-tui --test version`, which asserts
  the tag is the page's last line on a 200-row screen. Whole workspace in this agent's sandbox, without debuginfo for disk room
  (`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_TEST_DEBUG=0`, `CARGO_INCREMENTAL=0`): build, clippy and fmt clean;
  1,292 tests passed, 9 failed and 16 ignored. The same 9 fail at the commit before this change in the same
  sandbox, which has no network and no nested bubblewrap: `x100-sandbox --test contract` (3), `x100d --test
  expose` (2) and `--test objective` (1) with "Network is unreachable", `x100-app --test access` (2) timing out
  on the project lead's answer, and `x100d --test dogfood` (1). Not verified on macOS or on the Windows client.
- **The builder's MCP server (2026-11-27, proposed).** `x100-mcp`, a new crate and binary, serves the builder's
  tools over stdio MCP, so Claude Code can import a project, talk to its project lead and settle what waits for the
  builder while the owner watches the app. Its 26 tools cover projects, settings, chat and the project lead's live
  activity, specs, tasks, merges and their review, files and evidence, the inbox, held actions, the team, the
  log, pause and stop, and a `wait` that returns when the project moves. Usage is in `docs/MCP.md`, the design in
  `docs/ARCHITECTURE.md`. Checked on Linux (WSL2) by `crates/x100-mcp/tests/builder.rs`, two tests against a
  real `x100d` on the fake harness with an MCP client on the server's stdio: a folder imported, a message sent,
  the project lead's answer waited for, the chat, tasks, a task's thread and the specs read, a question answered, a held
  action approved and the inbox read; and a merge into main read, commented on by line, sent back, read again
  with the line changed, and approved until the builder's task is done. A mutation that stopped `send` answering
  the open question failed the first test. Whole workspace: build, 1,300 tests passed with 0 failed and 16
  ignored, clippy and fmt clean. Not registered with Claude Code by this change, not run on a real provider, and
  not verified on macOS or as a Windows client. The import has no "update" step in this build: no app control and
  no daemon method by that name, so none is exposed.
- **Start pack sections are capped (2026-11-27).** One pack had reached 2.4 million characters, nearly all of it the
  diff of vendored files, and the providers refused it. The tool-call section now shows the latest 20 calls clipped
  and counts the rest by tool, the diff section lists every file with line counts and shows hunks only for source
  files within a quarter of the budget, and a hard ceiling holds the whole volatile part to the pack's budget.
  Checked on Linux with `cargo test -p x100-orch` pack tests (a 2 MB vendored file beside a small change, 500
  long calls, the whole-pack ceiling), clippy and rustfmt on the changed files. Not verified on macOS.
- **The workspace's last five failing test targets pass (2026-11-27).** Each was traced to where it first went
  wrong:
  - Asking an installed program for its models made the program's home directory in the daemon's home
    (`~/.codex`, `~/.claude`, `~/.gemini/antigravity-cli`), and discovery then took that directory for a login. A
    machine with `agy` and no Antigravity login got an Antigravity login harness, a new project allowed it, and
    the project lead's driver failed to start on it three times and waited for good (`x100-app --test real_e2e`).
    Logins are now looked for first, and a program with none is asked in `probe-home` under the data directory.
  - Codex 0.171 deprecates `[features].multi_agent`, warns about it on every start, and offered the model
    `spawn_agent` and its other sub-agent tools with it off. The driver writes `[agents] enabled = false` and
    `multi_agent_v2 = false` instead, and `x100-harness --test codex` asserts that no request offers
    `spawn_agent`; it failed on the old configuration.
  - With every model a harness reports open to a project, the project lead in the daemon's real-program tests ran on
    gpt-5.5, which Codex gives `tool_search` and no free-form `exec`, so the scripted `exec` call was refused
    (`x100d --test sandbox_real`, `--test terminal`). The tests now pick gpt-6-luna in the chat, as a builder
    would, after the harness is allowed.
  - `x100d --test access`'s check-command test raced: the worker's turn on its failed merge could end before the
    take-back and the builder's comment, and with one turn allowed without progress its task failed. It failed 5
    of 12 runs at the last commit too. The worker now waits until the folder is taken back, as the objective's
    test does, and passed 12 of 12.
  - Observed, not changed: a turn can start on a warm driver between the take-back's commit and the project
    loop stopping its drivers, so it sees the path for that turn until it is stopped.
  - Verified on Linux (WSL2; not verified on macOS) with Codex 0.171.0: each of the five targets passes alone,
    `cargo clippy --workspace --all-targets -- -D warnings` and `cargo fmt --check` pass, and `cargo test
    --workspace --no-fail-fast` gave 1,293 passed, 2 failed and 16 ignored. The two failures, `x100-tui --test
    reshape` and `x100d --test memory`'s skill-on-main test, passed in the run before this change and passed 10 of
    10 each alone afterwards; they run on the scripted harness this change does not reach, and were not traced.
- **A project allows harness accounts, not models (2026-11-27).** `Settings.allowed` is a set of `HarnessId`, and
  `SettingChange::Allow` names a harness. Every model an allowed harness reports it offers is open to the router,
  the project lead's tier floor, pins and start packs, so no setting names a model. A new project allows every login
  harness found (every harness with `scripted`), and still no API-key harness. Settings in the app and the
  terminal interface shows one toggle per harness account. By the builder's word nothing reads the old per-model
  shape: the 25 fixture builds that held it are deleted and one set, `allow-harness`, was saved from this build
  with `scripts/save-stored-log.sh`'s steps on an uncommitted tree, so it should be saved again from the commit.
  Verified on Linux (WSL2; not verified on macOS): `cargo build --workspace --all-targets`, `cargo clippy
  --workspace --all-targets -- -D warnings`, `cargo fmt --check` and `cargo test -p x100-store --test stored_logs`
  (8/8) pass, and the 35 daemon scenarios the fixtures come from passed; the whole workspace's tests were not run.
- **The app opens on the liquid ball before any window edge, and never waits for the daemon (2026-11-27).**
  The ball now has a window of its own: a see-through `WindowKind::PopUp` with no frame. On X11 that is a window
  the window manager leaves alone; on Windows the desktop window manager is told, through the `winsafe` crate
  with no unsafe code, to draw no frame, border or shadow round it. The ball is drawn with `glass.js`'s shading
  (reflection, refraction through folds, the studio's key light and bands) on every core, swells for 0.18s and
  spreads for 0.46s. The main window then opens under it with its frame, and the cover fades over 0.14s once that
  window has the focus. `Client::start` returns at once, the window shows "Connecting to the daemon…" until the
  first snapshot, and a failed first connection is said where the projects would be instead of quitting. The old
  ball, captured under WSLg, was a dark grey disc with thin light lines, which the owner saw as black; it was not
  captured on Windows, where its window opened behind the windows in front. Checked on Linux (WSL2): `cargo build --workspace`, `cargo clippy --workspace
  --all-targets -- -D warnings` and `cargo fmt --check` pass, and `cargo test -p x100-app` gave 116 passed, 0
  failed and 1 ignored, including the new `opening` test (the window opens on the sidebar and "Connecting" with no
  daemon, then opens on the project when one starts) and four new tests of the opening's timeline and pixels.
  Clippy on the app passes natively on Windows. Captured on Windows 11 (build 26200, 2560x1440 at 100%) from the
  build installed at 22:05: no frame, border or shadow shows round the ball, the glass shows its folds, the app
  drew 51 frames with the longest gap 32ms, the ball's first frame came 374ms after `main` began and the main
  window was shown at 1,065ms. Under WSLg the ball's window has no frame and the app draws at 60 frames a second
  apart from a gap of about 50ms as the window first shows; the ball's first frame comes about 470ms after `main`,
  which is GPUI making its first window there. The build installed at 22:30, which removes the rim drawn over the
  spreading edge, eases the spreading in and out, and lays the cover over the main window's inside, was not
  captured on Windows: the Windows session locked at 22:21. WSLg draws its own frame round the main window
  whatever GPUI asks, because its window manager (Weston WM) does not offer `_GTK_FRAME_EXTENTS`, so GPUI falls
  back to the frame the window manager draws. Not verified on macOS.
- **Project archive/delete, atomic comment+evidence, Settings/Team/Tasks/Specs UI updates, Project lead model stickiness & permanence, and stitched work log (2026-11-27).**
  - Project lifecycle: added `ProjectArchived`, `ProjectUnarchived`, and `ProjectDeleted` daemon events and
    `projects.archive` / `projects.delete` RPCs. Archived projects hide into a collapsible Archived section in the
    sidebar with a Restore button. Project deletion in Settings requires confirmation and exposes optional remote
    cleanup checkboxes (unchecked by default) for releasing Homebox infrastructure (`POST /api/projects/{id}/release`)
    and deleting the remote GitHub repository (`gh repo delete`) before removing local x100 state (memories, specs,
    linked files, worktrees, and project-only vault credentials) while preserving the user's source folder.
  - Atomic Comment + Evidence + Review Request: linked `EvidenceItem.comment` and `Comment.evidence`, added
    `EvidenceDraft` to `ToolCall::Comment`, `ToolCall::Report`, and `comments.post`, and added `request_review` on
    `ToolCall::Comment` so a worker can post a comment with evidence and request review in one atomic call, delivering
    one `InboxItem::Report` notification to its delegator instead of separate comment and report notifications.
  - Settings, Tabs, and Controls: removed Intent from Project Settings; replaced Decision model Status/Provider rows
    with a Harnesses-style multi-provider list (`decision_model.set_enabled`) with hover settings cogs and monochrome
    white toggles across Settings; switched the top-right Pause button to an icon button; hid the Infra tab when no
    Homebox link or non-local environment exists; removed the Files tab across the desktop app and TUI (folded into
    inline task-thread evidence).
  - Team tab and stitched work log: unified Project lead and sub-worker views into one centered agent detail layout with
    clickable parent breadcrumbs starting at Project lead, added a perimeter wave animation grounded to the agent's outline
    while working (`face_working`), removed the Stop button from the Team view, and stitched driver transcripts into
    one continuous log with color-coded inline `"New Driver: <harness> · <model> <effort> - <reason>"` markers.
  - The work log as one scrolling stream: each driver session is an item of a tail-following GPUI `list`, and the
    terminal view is as tall as its scrollback and lines with no scroll of its own, building only the lines on
    view. Scrolling up to the top seam splices the next older sessions in above without moving what is on view,
    and a round button returns to the newest output. The list measures every item, those spliced in included, so
    a scroll up reaches the oldest session put in rather than stopping at the last one measured. `tests/output.rs`
    (4, the seam test run six times), `tests/terminal.rs` (11) and `tests/agent_terminal.rs` (3) pass on Linux.
    Not verified on macOS.
  - Tasks and Specs follow-ups: removed `"A comment reaches ..."` from thread views and Stop buttons from task rows;
    replaced the top `"X finished, folded away"` row with a funnel filter icon left of `"Task"` and replaced `"Under
    it"` with a `"Workers"` face-icon column; expanded task details to cover the full panel with clickable links to
    Specs; removed separate spec-items and linked-tasks lists under spec documents in favor of directly clickable
    inline spec items with green unread-comment dots and clickable active-task chips inside spec detail threads.
  - Project lead model stickiness and session permanence: pinned the Project lead's subsequent turns (including reports, comments,
    and handoffs) to the builder's chosen model and effort until switched back to Auto; protected the Project lead's warm
    session from `WarmTooLong`, `TooManyTasks`, and `TooOld` while project tasks are active (and deprioritized it for
    LRU eviction), instructed the Project lead to delegate inbox processing to a dedicated subagent, and let its session
    close cleanly on warm expiry once all tasks are idle.
  - Verified on Linux (WSL2; not verified on macOS): `cargo build --workspace`, `cargo clippy --workspace
    --all-targets -- -D warnings`, `cargo fmt --check`, `x100-store` unit/integration tests (35/35) plus
    `stored_logs::every_stored_log_from_an_earlier_build_folds_to_what_its_build_folded`, and full workspace
    `TMPDIR=/tmp cargo test --workspace --exclude x100-store --no-fail-fast` (1,221 passed in the bulk pass, followed
    by clean targeted re-runs after fixes: `x100-orch --test evidence` 3/3, `--test prompt_cache` 6/6, `--test
    reflection` 19/19; `x100d --test decision` 3/3, `--test needs_drivers` 4/4, `--test protocol` 11/11, `--test
    rating` 8/8, `--test terminal` 4/4, `--test integrations` archive/delete; `x100-app --test agent_terminal` 3/3,
    `--test looks` 3/3, `--test objective` 2/2, `--test output` 4/4, `--test reflection` 1/1, `--test roadmap` 7/7,
    `--test window` 3/3; `x100-tui --test objective --test pty --test session` 4/4). Observed pre-existing local CLI
    failure outside this change: `x100-harness --test codex` (`[features].multi_agent` deprecation warning from local
    `codex` CLI).
- **Remote repository toggle, Homebox upsert, and JEV decision-model addins (2026-11-26).**
  - Added per-project `remote_repo: bool` setting (default `false` for stored-log compatibility), controllable by
    both the builder (Desktop Settings, TUI Settings, `projects.change_setting`) and managers or the project lead via
    `update_project_settings`. Enabling for the first time creates a private GitHub repository via connected `gh`
    (or reuses an already-linked Homebox repository), records `SettingChange::Repository`, pushes `main`, and
    enables automatic fast-forward pulls on project open and before `main` merges plus automatic pushes after
    `main` merges land. Cloud deployments (`deploy`, `upsert_homebox`, `projects.deploy`) require `remote_repo` to
    be enabled (`NO_REMOTE_REPO` refusal when off). Added `upsert_homebox` and Homebox environment URL syncing into
    first-class `EnvironmentKind::Homebox` records across `upsert_homebox`, `link_homebox`, and `deploy`.
  - Extended the connected decision model (Jev `jev-1.14.0`, Gemini Decision 1, OpenAI Decisions) with four
    orchestrator addins in `x100-gate::triage` and `x100-orch::triage`: cold-turn effort routing
    (`OneOffPurpose::RouteTurn`), worker FYI comment wake suppression at confidence >= 0.75
    (`OneOffPurpose::TriageComment`), single automatic retry of transient flaky merge checks at confidence >= 0.75
    (`OneOffPurpose::TriageFailure`), and the parallel read-only `classify_batch` tool backed by `DynamicAsking`
    (`OneOffPurpose::ClassifyBatch`, 1 to 64 items, bounded concurrency 8).
  - Verified on Linux (WSL2; not verified on macOS): `cargo fmt --check`, `cargo build --workspace`,
    `cargo clippy --workspace --all-targets -- -D warnings`, `x100-store --test stored_logs` (8/8),
    `x100-integrations`, `x100-gate`, `x100-tui --test integrations`, `x100d --test integrations` (10/10),
    `x100d --test triage` (3/3), `x100d --test decision` (3/3), `x100d --test rating` (8/8), and full workspace
    `TMPDIR=/tmp cargo test --workspace --no-fail-fast` (1,265 passed in the full pass plus individual re-runs of
    the 3 timing-sensitive tests `x100-app --test window`, `x100-orch --test reflection`, and `x100d --test
    access`, and `x100-tui --test integrations` after fixing the test for the `remote_repo` prerequisite). Observed
    pre-existing local CLI failures outside this change: `x100-harness --test codex` (`[features].multi_agent`
    deprecation warning from local `codex` CLI) and `x100-harness --test antigravity` (missing `ToolResult` event
    for `write_file` from local `antigravity` CLI).
- **Architecture alignment (20 entities, 8 rules, 2026-11-26).** Aligned the workspace with the 20-entity
  organisation model and its 8 rules:
  - Worker vs Agent domain model (preserving stored wire names `agent`/`agt_` and `driver`/`drv_`), explicit
    manager capability (`Position::Worker { manager, budget }`), Project lead allowed to create both managers and
    non-managers directly while remaining delegate-only (`branches::hands_out` for Project lead only), non-project-lead
    managers encouraged to delegate without a hard code-edit block, and non-manager workers restricted from
    creating workers, raising tasks, delegating, or reviewing reports (Rule 7).
  - Swarm concurrency (`max_concurrency > 1` on one durable worker): `Slot = (AgentId, Option<TaskId>)`,
    `Driver.task`, per-`(Worker, Task)` sandboxes, per-task branches (`x100/<task>`), first-class
    `CommitRecord`s, and `Verdict::Discard` to close losing strategies without merging. Verified end-to-end in
    `crates/x100-orch/tests/swarm.rs` with 3 concurrent strategies on one `Optimizer` worker (`serial = false`).
  - Communication rules (Rules 1, 2, 5, 6): worker-to-worker DMs (`Recipient::Agent`) disallowed; `message` is
    Project lead-to-builder only; standalone `Target::File` comments refused (evidence redirects to its task thread);
    comment alerting fans out to assignees, supervisor/delegator on assignee comment, Project lead on spec comments,
    and `@mentioned` workers without ping-pong replies.
  - First-class entities: Project lead-only spec documents and specifications (free-form 2-tier `category` /
    `subcategory` taxonomy, explicit `order`, `Target::Spec` threads, seamless legacy BRD/PRD/ADD folding),
    multi-`Codebase` (`cdb_`), per-task `Branch` (`brn_`), `CommitRecord`, Local and Homebox remote
    `Environment` (`env_`), first-class `EvidenceItem` (`evi_` across 5 kinds linked to `EnvironmentId`),
    explicit Global vs Project `VaultScope` with read-only `list_secrets`, and Tier-1 operational
    `update_project_settings`.
  - UI and protocol: `crates/x100-proto/PROTOCOL.md` synced; `x100-app` and `x100-tui` updated for Manager and
    `xN` concurrency badges, first-class spec document views, Global/Project vault badges, and
    Local/Homebox environments in Preview.
  - Verified on Linux (WSL2; not verified on macOS): `cargo build --workspace`, `cargo clippy --workspace
    --all-targets -- -D warnings`, `cargo fmt --check`, `cargo test -p x100-store --test stored_logs`, and full
    workspace test suite. Observed outside this change: `x100-harness --test codex` fails against the locally
    installed `codex` CLI due to its `[features].multi_agent` deprecation warning, and `x100-bench --test suite`
    passes with `TMPDIR=/tmp` (long sandbox `TMPDIR` exceeds Linux `UNIX_PATH_MAX` for Chromium's singleton
    socket).
- **In progress:** the roadmap to the mission in `docs/V1_PLAN.md`, by the owner's decision of 2026-11-17, run as a
  loop of Opus builders and Sonnet verifiers. R0, R9, R1, R6a, R2, R5, R8, R6b, R3, R7, R4 and R12's first part are
  landed. R12's second part (one milestone built in x100 on a real provider, `docs/DOGFOOD.md`) is next, approved by
  the owner. R10, R11, R13 and R14 are not started.
- **Next:** R15, importing an existing repository with no questions put to the builder but requests for paths, then
  R12's second part through that import: each the owner's request or choice of 2026-11-20. A merge-order test that
  failed once with R16 staged is being traced beside R15. Then R10 and R11 as a pair, and R13. The benchmark's pilot
  (R4, about $150 at list price) waits until R12's second part is done. Six tests that failed without cause were
  traced on 2026-11-18, two of them to real faults, now fixed (see [Resolved incidents](#resolved-incidents)); one is
  traced and not fixed, and the rest are in [Known flaky tests](#known-flaky-tests-not-traced).
- **Waiting on the owner:** the Preview helper's memory, the least budget for a lead the project lead adds (with the Usage
  task), and R4's other runner choices (see [Open questions](#open-questions)). The owner decided the rest on
  2026-11-28. Nothing blocks.

## How a milestone is accepted

A subagent builds the milestone and its "done" is a claim. The orchestrator then re-runs the milestone's check from
`V1_PLAN.md` itself, plus `cargo build`, `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt
--check` over the whole workspace. Each entry below says only what was recorded at the time: whose run it was,
whether the test count is for the whole workspace or for some crates, whether clippy and fmt were clean, and
whether anything was left running. Where an entry leaves one of these out, the record does not say. "Daemon as a
child process" means the real `x100d` binary driven only through the client library or protocol.

## Accepted milestones

In the order they were accepted.

- **M0, workspace and CI.** The orchestrator's run, in a fresh copy of the tree on rustc 1.99.1: build exit 0, test
  29 result lines all ok with 0 tests, clippy and fmt clean. Binaries `x100`, `x100-app` and `x100d`. CI had not
  run then, since nothing was pushed; its first run is under [Could not be verified](#could-not-be-verified-and-why).
- **S1, GPUI spike.** GPUI can carry the app under WSL, with limits: X11 only under WSLg, about 32 frames a second,
  its own terminal and Markdown views (Zed's are GPL), GPUI from a pinned git revision. The orchestrator's own 20
  second run on X11: GPU adapter selected, 642 frames, 2,014 row renders for 1,824 updates (100 unprompted, the
  start-up refresh), 25% of one core, 218 MiB, exit 0. Report and rules for M15 in `spikes/gpui/REPORT.md`. The
  spike stays until M15 has taken what it needs.
- **M1a, core types, events, machines and proofs.** M1 was split in two because it is the contract and large. The
  orchestrator's run: 67 tests, clippy and fmt clean. Stateright 0.31.0 proves seven models (the largest,
  takeover, over 431,299 states) and refutes ten deliberately broken transitions, each with a counterexample. 86
  accepted transitions and 204 rejected pairs are table-tested. Invariants this crate cannot state, and who checks
  them: fencing (M9); allow-lists, cool-offs and caps (M8); waits closed by the orchestrator (M6); jobs on the real
  clock (M4); merges only on a committed trial (M13, M14); lab isolation (M10, M11, M14).
- **M1b, the folds.** The orchestrator's run: 99 tests, clippy and fmt clean. A 670-event scenario modelled on the
  Fernleaf demo folds into the state every tab reads, with assertions per tab. Property test: a snapshot through
  JSON at any split point plus the later events equals folding the whole log. A rejected event is an error naming
  the record. Stateright still proves all seven models (takeover now 288,835 states) and refutes all ten broken
  variants. `x100-core` is now the contract and only the orchestrator changes it. Later crates get the scenario
  builder through the `testing` feature.
- **M2, store and protocol.** The orchestrator's run of the two crates only (`-p x100-store -p x100-proto`, since
  M3 was mid-build): 25 store tests, 20 protocol tests and 3 doctests, clippy and fmt clean. Replaying the
  670-event log gives identical state. Six late subscribers under four writer threads each get a snapshot, then
  every later event once. A helper killed with SIGKILL 40 times loses no reported event. A worktree checkpoint
  restores staged, unstaged, untracked, deleted and executable files without moving the branch or index. Git
  through its command line, SQLite through bundled rusqlite. A test checks all 37 methods against
  `crates/x100-proto/PROTOCOL.md`.
- **M4, jobs and the clock.** 19 tests, a count for the milestone's crate. On the fake clock a one-off job fires
  once at its time, a repeating job at each interval, a cancelled job never, and a job due across a restart once.
  Property tests over random schedules, cancels, restarts and clock moves hold the job invariants against a real
  store.
- **M3, drivers and harnesses, except its paid check.** 31 tests, a count for the milestone's crate. The fake
  harness replays a script deterministically, poses as two providers, and is reported Failed with the reason when
  told to crash, and when told to stall only once the timeout passes on the fake clock. The real Claude Code
  2.1.322 and Codex 0.167.1, against a fake provider on localhost: each edits a file, reports usage, keeps context
  on a second turn, compacts, asks before a command, is stopped with nothing left running, and reports 401, 429,
  500 and 529 as the right provider failure. The paid check is under [Could not be
  verified](#could-not-be-verified-and-why).
- **Whole workspace after M3 and M4.** The orchestrator's run, twice: 197 tests, 0 failed. Build, clippy and fmt
  clean. No harness process left running.
- **M5, daemon and client library.** The orchestrator's run, three times: 219 tests, 0 failed, clippy and fmt
  clean, no daemon or harness process left. With the daemon as a real child process and the client library the
  only way in, a brief to the project lead is answered as events on the fake harness. A daemon killed with SIGKILL while one
  driver is mid-turn and another is warm restarts with the first Failed (DaemonRestarted), the second Ended, none
  live and the leftover process group gone, and new messages get replies on new drivers. Two clients agree, a
  reconnect resumes with no gap or repeat, closing every client stops nothing, a second message reuses the warm
  driver. 21 protocol methods were real then; the other 16 answered "not available yet" with their milestone, from
  one table a test keeps complete.
- **M6a, the organisation's behaviour.** The orchestrator's run, three times: 246 tests, 0 failed, clippy and fmt
  clean, no process left. The plan's M6 check passes on fake-harness child processes, real stores and git, the
  orchestrator in process and the fake clock: a BRD, three leads, workers under two, a worker with its own worker,
  a lead-to-lead message, a question to the builder answered while the project lead kept working, tasks through every
  status, a final report, the workers' files on main. No lead's driver starts before its first inbox item. A worker
  waits on its own job and is woken on a new driver whose start pack holds its progress note. A lead resumes on its
  worker's report. A repeating job delegates a fresh task at each firing. A wait past its deadline wakes the agent
  and says so. An item given to a driver stopped mid-turn reaches the next. A crashed driver's task is finished by
  the next driver, and three crashes or three turns without progress report the task failed. The run's event kinds
  are identical over ten runs. Real harnesses had no tools until M6b. Limit at acceptance: scripts reached ids
  through a test adapter. Commit e83f5cf replaced it with labelled lines, which
  `crates/x100-orch/tests/scripts/fernleaf.toml` uses.
- **M6b, the tools over MCP.** The orchestrator's run, twice, with the in-progress `x100-app` excluded: 270 tests,
  0 failed, clippy and fmt clean. Against the fake provider, the real Claude Code and Codex, each as the project lead's
  driver, call the spec-writing tool and `report` over MCP, and the log shows the BRD and the report. Each driver has its
  own address and token. A call is accepted only from the agent's current live driver, judged on the folded log
  under the writer's lock; a replaced driver's call and a made-up token are refused and change nothing. A project-lead-only
  tool is not in a lead's list, and later milestones' tools are not listed. Every tool's schema is held to its
  serde form by tests. Shutdown waits for every driver task, which fixed a race CI found on macOS, with a test that
  fails without the fix. The MCP server is `rmcp` 3.9.0.
- **The terminal stream in the contract.** The chunk type and `Driver.view` (terminal or headless) in core, a
  recorded terminal per driver in the store, and `terminal.read`, `terminal.subscribe` and `terminal.chunk` in the
  protocol. Served from M3T on.
- **M15a, the desktop app's shell, chat and Team tab.** The orchestrator's run: 285 tests across the whole
  workspace with the app in it, clippy and fmt clean on the app, client and protocol, the app's tests twice, no
  process left. Window tests run with no display against a real daemon on the fake clock with the Fernleaf
  script: a brief with two attachments is typed and sent and the main panel opens; the three leads' rows match the
  client's state; tab dots appear and clear; the drivers list matches; clicking down three levels shows each
  agent's own agents and the trail; an answer to the project lead redraws one row and not the others; a new client shows
  the same project. The subagent drove the real window under X11 through the X server's test extension and
  captured it in `crates/x100-app/screenshots/`. The orchestrator compared `first-run.png` and `team.png` with a
  render of the site's mock: same three areas, proportions, colours, tab bar with dots, project lead orb, lead rows with
  meter, driver pill and effort pips. Differs from the mock: no animations, Lato not Manrope, no provider logo in
  the driver pill, no drawn window bar, a real composer with Attach and "By path".
- **M8, router, budgets and driver reuse.** The orchestrator's run, twice, in a clean copy of HEAD with only M8's
  three crates added, because unfinished M3T work stopped the main tree building: 291 tests, clippy and fmt clean.
  The choice is a pure function over one rule table: effort in range, allowed, not cooling off, room on the
  machine and login, budget. Cheapest is the price of three input tokens to one output token, ties broken
  deterministically. Table tests cover ranges, allow-lists, cool-offs and full machines. In process, with the fake
  harness posing as two providers: with nothing compatible the agent waits, its parent is told, and a setting
  change starts it; a lead at its budget starts nothing while others carry on; a project at its total starts
  nothing; a warm compatible driver is reused; a task after the warm period or needing more effort gets a new
  driver; a driver past the context threshold between tasks is retired and the next start pack carries the agent's
  recent tasks; a provider failure cools the model off. `agents.set_budget`, `agents.set_effort`,
  `machines.set_cap` and `harnesses.rescan` are real. Until M13, what the agent read in handled messages and
  accepted reports was lost on retiring.
- **M3T, terminal drivers on local logins.** 53 tests in `x100-harness`. Against the fake provider, the real
  `claude` and `codex`, each in a pseudo-terminal: a one-file edit, a daemon tool call with the bearer token, a
  second turn that kept context, an interrupt, compaction, a held command, each provider error as the right
  failure, and a stop with nothing left running, a background command in its own session included. A recording
  replays to the live screen across a resize. Chunks arrive during a turn. Codex runs as its app-server with the
  real terminal attached. On a maintainer's real logins, by the subagent: 4 model turns per harness
  (claude-haiku-5-5 and gpt-6-luna, low effort); both started with no login or trust screen, made the edit and
  kept context on a second turn. The orchestrator did not repeat that run for M3T. Its own real run came with the
  end-to-end run and was on the Codex login only, so Claude Code on a real login has run only in subagents' hands
  (see [The owner's goal](#the-owners-goal-of-2026-11-12-met)).
- **M15b, the agent's live view, and M16, the remaining tabs.** Verified together in the main tree. Whole
  workspace after M3T, M15b and M16, the orchestrator's run, twice: 355 tests, 0 failed, 5 ignored, build, clippy
  and fmt clean, no process left. The orchestrator looked at `research-handoff.png` (one continuous log across two
  drivers with the takeover marked) and `budget.png`. M15b: a terminal widget that paints cells itself, replays 46
  real recordings cell for cell against a bare emulator, and never writes back. Output in one view redraws only
  that view. Opening Migrations three levels down shows its log. Research's view is one output across two
  drivers. Cancelling a job from the view reaches the daemon. Measured by the subagent, under load from other
  builds: 8% of one core at recorded speed, 22 to 34% at maximum, 0.3% idle. M16: Specs, Tasks, Files, Budget,
  Log, Preview link, Infra line, Settings with Credentials, held actions above the composer, and an agent's
  memories, skills and trials, each matching the client's state after the Fernleaf script. The Log lays out fewer
  than 60 rows of 20,000 events. Every event has wording, checked at compile time.
- **Terminal drivers wired through the daemon.** The orchestrator's run, twice: 363 tests, 0 failed, 5 ignored,
  clippy and fmt clean, no process left. Through the daemon as a child process, a brief to a project allowing only
  one terminal harness (real `claude` or `codex`, dummy login, fake provider) ends with the BRD written and the
  task reported over MCP. `terminal.subscribe` delivers chunks during the turn, a late subscriber gets every chunk
  from the first, then live, none twice, and a replay matches `terminal.read`. With the cap at 1, a second agent
  waits with `LoginFull` (in process, fake harness). A killed daemon's Codex terminal driver, both its processes,
  is gone after restart. In the app with no display, the project lead's view equals a bare replay. This completes M3T's "a
  client following the terminal sees output as it arrives".
- **The real end-to-end run** (first part). The orchestrator's run of the whole workspace: 365 tests, 0 failed, 6
  ignored, clippy and fmt clean. See [The owner's goal](#the-owners-goal-of-2026-11-12-met) for the real run.
- **App follow-ups from the owner's review.** The orchestrator's run: 498 tests, 0 failed, 9 ignored, clippy and
  fmt clean. The orchestrator looked at `drilldown.png` and `composer.png`. The terminal is drawn at normal size
  and never shrunk: a viewer sends its pane size (`terminal.resize`, once the size has held 250 ms; with two
  viewers the last wins) and the program redraws. Through the daemon, a resize reaches the real `claude` and
  `codex` (fake provider) and is recorded among the chunks. A driver starts at 100 by 40. An ended driver's screen
  keeps its recorded size and scrolls. Opening an agent fills the view with its output, and a project lead with no leads
  opens straight to it. One "+" button for files, a path field under WSL. The `executive-summary` skill
  (`crates/x100-memory/skills/executive-summary/SKILL.md`) is in the project lead's start pack only and governs only its
  messages to the builder and its report's summary. The chat shows only `message` calls and reports on a
  builder's task; a turn that ends with no message shows nothing there. An unnamed project shows as "Untitled".
- **The sandbox and vault, wired in (M10 and M11 complete).** The orchestrator's run: 509 tests, 0 failed, 10
  ignored, clippy and fmt clean, nothing of x100 left running, nothing written to the real default projects root.
  Through the daemon as a child process, on bubblewrap. `x100d/tests/sandbox.rs`: deleting a stand-in home,
  writing outside the worktree, reaching host loopback and reaching 1.1.1.1 each fail; one project cannot see
  another's worktree; a server started with `start_process` serves the agent's next driver; a reported task
  merges; terminating the daemon leaves no sandbox. `sandbox_real.rs`: the same with the real `claude` and `codex`
  against the fake provider. `vault.rs`: a credential's value reaches only its allowed host, the other host gets
  the reference, both uses are in the log, the echoed value comes back as the reference, and a byte search of the
  data directory and project for the value in raw, hex, percent-encoded and base64 forms finds nothing; the
  credential survives a restart and stops working when removed. Claude Code runs in `bypassPermissions` and Codex
  with approval `never` and its own sandbox off: the sandbox is the containment. Without a working sandbox,
  harnesses are passed over with the reason; `run_without_sandbox` is the unsafe way round, off by default, with a
  toggle in Settings. Message to first output on the fake harness, measured once on a busy machine: 129 ms
  sandboxed, 45 ms not, medians of 15. `start_process`, `stop_process` and `credentials.*` are real.
- **The gate, wired in (M12 complete).** The orchestrator's run: 517 tests, 0 failed, 10 ignored, clippy and fmt
  clean, nothing left running. `x100d/tests/gate.rs`, daemon as a child process, fake harness and clock,
  bubblewrap: at "High risk only" a registry read and a spec write pass and a hosting-API write is held with
  nothing sent; Approve reaches a replaced driver, whose retry passes once, and the next retry is held again; Deny
  sends nothing and tells the agent; an unknown host goes to a scripted classifier call, which is charged. At
  "Nothing" neither is held, at "Every decision" both are. A held action survives a daemon restart and can then
  be decided. In process: a merge into main is held at Medium and up; Approve merges and Deny sends the task back.
  In the app against a real daemon, Approve and Deny work from the strip. A turn cut off by a restart is replayed
  on the next driver and can use a grant approved meanwhile. `AllowAll` is deleted and `InboxItem::Decision`
  gained a result.
- **M12D, decision models for the classifier.** The orchestrator's run: 532 tests, 0 failed, 13 ignored, clippy and
  fmt clean, nothing left running. `x100d/tests/decision.rs`, daemon as a child process, against a stand-in HTTPS
  server speaking all three APIs. For Gemini, OpenAI and Jev: an unruled write is held or allowed by the answer,
  never below the floor; an answer under 70% confidence is raised a level; an error, a refusal and a hang-up each
  hold the action; each call is charged at the provider's price; a spent budget holds without a call; the stand-in
  got the key in the right header, and a search of the data directory, both logs and every reply finds it
  nowhere. With no model connected, a read goes through, a write is held and no driver starts. Settings has a
  Decision model part, tested against a real daemon. `oneoff.rs` is deleted.
- **M12I, integrations: Homebox and GitHub.** The orchestrator's run: 549 tests, 0 failed, 13 ignored, clippy and
  fmt clean. All on stand-ins: a Homebox server, `docker`, `gh`, and a bare git remote.
  `x100d/tests/integrations.rs`, daemon as a child process: "Use local" is offered first and connects with no key
  typed, and a byte search finds the minted key nowhere outside the vault. Without a local Homebox the builder gives a host and a key; a wrong
  key, a read key and plain HTTP to another host are refused. A project is linked from the protocol and by the project lead
  by name, and the link survives a restart. Without GitHub a deploy is refused with the reason. A deploy from the
  chat is held at "High risk only", runs on Approve, and the project lead is told the address or why it failed. A project
  with no repository is created, pushed, added, linked and deployed in one request. Both `auto_deploy` settings
  deploy once. A deploy cut off by the daemon stopping fails on restart. The app's Settings has Integrations and
  the project's Homebox project. A driver's route to an opened loopback port is still refused.
- **Agent looks, the first-run opening, glass buttons and the threshold setting.** The orchestrator's run: 564
  tests, 0 failed, 13 ignored, clippy and fmt clean, nothing left running. The orchestrator looked at
  `look-color.png`, `glass-states.png` and `opening-2.png`. Every agent has a look: one of eight outlines, and no
  colour or one of eight. The project lead starts as a plain circle. A new agent takes its creator's colour and an outline
  that is not its creator's and, while unused ones remain, not a sibling's. The look is rolled once and recorded in
  the creating event; seeded in tests with `x100d --seed`, the Fernleaf run gives the same looks over ten runs.
  `agents.set_appearance` and a popover with Outline and Color change it, and a look survives a restart. The first
  run opens with a glass shape that squares off into the message box while a rim grows to the window's edges,
  about 750 ms, skipped by any click or key, by reduced motion, and once a project exists. It is a shape morph, not
  liquid: GPUI has no custom shaders, blur or radial gradient. Glass buttons and toggles follow the mock's PAB.
  **Reworked on 2026-11-14** after the owner said the buttons did not look good: the glass's inside (radial
  highlight, drifting light, a glow under the pointer, a ring from the pointer at most every 180 ms, a bigger
  ring and a squeeze on a press) is painted pixel by pixel from the mock's CSS as one image, and the rim and
  glows are GPUI shadows. The orchestrator's run: 704 passed, 0 failed, 15 ignored, clippy and fmt clean; it
  looked at `glass-states.png` (rest, hovered, with a ring, pressed) and did not compare frames with the mock
  itself. The subagent reports a frame by frame comparison with the mock in headless Chromium on a real X11
  window at scale 2, and these costs in a debug build: 1% of a core with the pointer away, 19% hovered and
  still, 43% while the pointer moves over a button. Differs from the mock: the light drifts only under the
  pointer; the label holds still through a squeeze, since GPUI cannot scale laid-out text; the label's shadow is
  a soft box, not one per letter. `held-glass.png` and `settings-glass.png` were captured before the rename to
  "project lead". The classifier threshold is a daemon setting, 70 by default, valid from 50 to
  95.
- **M13, memory and skills.** The orchestrator's run: 587 tests, 0 failed, 13 ignored, clippy and fmt clean,
  nothing left running. `x100d/tests/memory.rs`, daemon as a child process on the fake harness: `remember`,
  `read_note` and `load_skill` round-trip through the files, each change a git commit and an event carrying it; a
  note cannot cite an event not in the log; a replaced driver's start pack carries the index, not the note; with
  1,000 notes the pack's memory section is at most 4 KiB; `search_log` finds a past message; a driver started
  while a skill change is only on a trial branch gets main's skill, and one started after the write to main gets
  the new one. The app's agent page shows notes and skills from the daemon. What an agent read is no longer lost
  on retiring, provided it remembered it.
- **Reflection.** Corrections, skill edits and compaction commit directly. A compaction must reduce the stored text
  and fit the index. The daemon integration test exercises all three changes on a fake harness.
- **M9, handoff.** The orchestrator's run: 633 tests, 0 failed, 15 ignored, clippy and fmt clean.
  `x100d/tests/handoff*.rs`, daemon as a child process, the fake harness posing as two providers, fake clock. A
  driver killed mid-task is taken over by the other provider's, which finishes: the worktree keeps the first
  driver's file, the start pack lists its daemon tool calls, each delegation, message and job is in the log once,
  and the transcript is one record with the change marked. A daemon call in flight when its driver dies takes
  effect once and its result is in the start pack. A real MCP call from a replaced driver is refused. A stalled
  driver is replaced one second past the stall timeout and not before. Each planned reason (context full, effort
  changed, disallowed, range narrowed) hands off after the old driver updates its progress note. Three failures in
  a row report the task failed to its delegator, and no fourth driver starts. After a daemon killed mid-task
  restarts, both working agents carry on.
- **M7, the terminal interface.** The orchestrator's run: 661 tests, 0 failed, 15 ignored, clippy and fmt clean.
  `x100-tui/tests`, against a real daemon on the Fernleaf script: every tab's text matches the client's state; an
  agent three levels down shows its output as it arrives and across a change of driver; quitting and reopening
  shows the same project, in process and as the real binary in a pseudo-terminal; single commands run in bash
  pipelines with pipefail. Screens in `crates/x100-tui/screens/`. A follow-up added looks (`l`), writing a skill,
  and Settings' Integrations with the Homebox link and Deploy now, each tested against a real daemon with
  stand-ins for Homebox and GitHub, and tested notes and skills with content against the daemon. The
  orchestrator's run after it: 668 tests, 0 failed, 15 ignored, clippy and fmt clean.
- **The two load flakes, traced.** The orchestrator's run: 672 tests, 0 failed, 15 ignored, clippy and fmt clean.
  What changed is under [Resolved incidents](#resolved-incidents).
- **The two-part end-to-end capture, prepared.** The orchestrator's run: 673 tests, 0 failed, 15 ignored, clippy
  and fmt clean. `capture-e2e.sh` connects Homebox and GitHub, asks for an edit and its deploy, approves it, waits
  for the live page and records video. `--dry-run` runs it all on the fake harness and stand-ins.
  `cleanup-e2e.sh` undoes a real run's Homebox changes and prints the command for the repository. Deploy now
  refuses unmerged work, the report's reply tells the project lead to deploy, and the Team tab no longer draws the project lead's
  output over its skills.
- **The real two-part end-to-end run, 2026-11-13: passed.** See [The owner's
  goal](#the-owners-goal-of-2026-11-12-met).
- **Task titles and the log, after the owner's first real project, 2026-11-13.** The task was titled with the
  project lead's own wording of the brief, cut mid-sentence, and a package install filled the log: 129 downloads drew 516
  of 619 lines. The title now comes from the builder's words, and a run of routine egress shows as one counted
  line. The subagent's run: 679 passed, 0 failed, 15 ignored, and `x100 log --all` on the owner's project
  printed 96 lines where it had printed 619. The orchestrator's run: 678 passed, 1 failed, 15 ignored, clippy
  and fmt clean; the failure is in [Known flaky tests](#known-flaky-tests-not-traced). Not checked: the app's Log
  tab drawing a folded run, since no app test produces egress. Choosing the longest message as the request is a
  heuristic: a longer message sent after the request would name the task.
- **The agent view folds, and the gate's lookups no longer rescan the log, 2026-11-13.** Both came from the
  owner's first real project.
  - The Team tab's agent view draws the current driver's session whole. An earlier terminal driver is its marker
    line until clicked, and memories, skills and trials are a row each until opened. The orchestrator looked at
    `research-handoff.png`: the three rows are folded with counts. Not seen in a real window: an earlier terminal
    driver's marker and its opened session, which only `tests/agent_terminal.rs` covers. A headless log folded
    under a later terminal driver has no test.
  - The gate read every action in the project on each egress or command request, to find unused approvals and
    hosts the builder had approved. The fold now keeps both as events arrive. `x100-gate/tests/lookups.rs` keeps
    the old scans as a reference and compares every ruling against them over random histories with restarts. A
    core test empties the action and task maps and gets the same answers.
  - The orchestrator's run with both changes: 682 passed, 0 failed, 15 ignored, clippy and fmt clean.
  - Left as found: an unused approval lapses while its agent has no open task and returns if the agent takes
    another, which is not what `once.rs` says ("forgotten when its agent's task ends"). `AllowedOnce::task_ended`
    and `agent_left` are called only by tests. The owner's call which is meant.
- **A routine request out is one event, 2026-11-14.** The owner's decision of 2026-11-13, relayed through a
  subagent. A request the rules let through at low risk is recorded as one `RoutineEgress` event when the proxy
  reports how it ended; everything else keeps a step per event. `x100d/tests/gate.rs` checks the exact events
  that record each kind of request. The subagent folded a copy of the owner's real project log with the new code.
  The orchestrator's run: 686 passed, 1 failed, 15 ignored, clippy and fmt clean; the failure is in
  [Known flaky tests](#known-flaky-tests-not-traced).
  - Wider than "low-risk reads": at "Ask me about" Nothing the rules rate whatever no row covers Low, so such a
    request, a write included, is one event too. The owner has not been asked about that case.
  - A daemon that stops between letting a routine request out and the proxy's report leaves no record of it.
    Accepted in the design text, not tested.
  - Not run: a real daemon serving a real package install on the new build.
- **A server an agent starts can be opened by the builder, 2026-11-14.** The owner's request of that day,
  relayed through a subagent, after a project lead reported a server on its sandbox's own localhost. `start_process`
  takes a port; the daemon listens on 127.0.0.1 and dials into the sandbox through the tunnel, on bubblewrap and
  in a container; the address becomes the project's preview and goes when the process ends. The orchestrator's
  run, with `X100_REQUIRE_SANDBOX=1`: 695 passed, 0 failed, 15 ignored, nothing skipped, clippy and fmt clean.
  - By the subagent, not repeated by the orchestrator: Windows' own `curl.exe` fetched an exposed server at
    `127.0.0.1` and `localhost` on both backends. This machine's WSL networking mode is mirrored; NAT mode was
    not tried.
  - A driver's end does not close the port, since processes outlive drivers. A daemon restart ends the sandbox,
    so the address is cleared and not opened again.
  - Not checked: a real agent using it, macOS, and which browser the app's link opens under WSLg. A project of
    static files with no server has no preview address.
- **The clients reach a daemon in WSL from Windows, 2026-11-14.** The owner's request of that day: "we should
  support Windows, Linux, and Mac eventually, using as much shared code as possible for state". `x100d relay`
  carries the protocol between its standard input and output and the daemon's socket, starts the daemon when
  nothing answers, and refuses to run as root. The client library's connection is one `Transport`: the socket on
  Linux and macOS, `wsl.exe -e x100d relay` on Windows. The platform code is `x100-client`'s `platform` and
  `transport` and the app's `platform`; the state is the same code everywhere. A subagent built it and a machine
  restart cut its run off before it reported. The orchestrator's run on Linux: 710 passed, 0 failed, 15 ignored,
  clippy and fmt clean. `x100d/tests/relay.rs` runs the real relay as a child process: a client reaches a daemon
  the relay started, and the relay carries lines both ways and ends when its input does.
  - For Windows, from WSL: `cargo check -p x100-client -p x100-tui --target x86_64-pc-windows-msvc` passes on
    the orchestrator's run. That compiles and does not link.
  - **Not verified:** the desktop app for Windows. GPUI's build script needs a resource compiler (`llvm-rc`),
    which is not installed here, so `x100-app` could not be checked for that target. Nothing has been built,
    linked or run on Windows: there is no Rust toolchain on this machine's Windows side. The CI job
    `windows-clients` has not run, since nothing is pushed. macOS is not verified either.
  - **Built and started on Windows, 2026-11-14,** after the owner had Rust 1.99.1, MSVC 14.44 and the Windows SDK
    10.0.22621 installed. The orchestrator built `x100-client`, `x100-tui` and, after one fix (an Xlib window id
    is 32 bits there), `x100-app` natively, as debug builds from a clone of `main`. It started `x100-app.exe`
    against a daemon the relay started in WSL on an empty data directory: the process stayed up with a window
    titled "x100" and the daemon ran as the builder's user. It did not look at the window. Seen: `wsl.exe` runs
    as root on this machine, so the relay refused until `X100_WSL_USER` named the user (`/etc/wsl.conf` now has
    the user as default, from the next WSL start); the app's font, Lato, is not on Windows, so GPUI falls back.
    Not done: a project opened or a message sent from Windows, a release build, the terminal interface run.
- **The Preview tab shows the page inside the panel, 2026-11-14.** The owner's request of that day: "preview:
  live browser view, clickable!". Spike S2 (`spikes/preview/REPORT.md`, a subagent's run that the orchestrator
  has not repeated) found that a WebKitGTK window reparented into the app's X11 window works under WSLg, at about
  260 MiB while it runs. The app starts a helper, `x100-preview`, the first time the tab shows a page, places it
  over the panel, hides it when the panel is not drawn and stops it when the address goes or the window closes.
  The tab has Back, Reload and the address, and offers a static build when the project has no address. Without
  the helper, or off X11, the tab is the link it was and says why. A subagent built it and a machine restart cut
  its run off before it reported. The orchestrator's run: 715 passed, 0 failed, 15 ignored, clippy and fmt clean.
  `x100-app/tests/preview.rs` and `x100-preview/tests/helper.rs` drive a scripted stand-in for the helper.
  - The helper is left out of the workspace build, since it links WebKitGTK. The orchestrator built and linted
    it in a container with `libwebkit2gtk-4.1-dev` 2.50.4: `cargo build` and `cargo clippy --all-targets -- -D
    warnings`, both with `-p x100-preview --features webkit`, were clean.
  - **Not verified:** the real helper running. It has never run, here or anywhere: no page in the panel, click,
    keystroke, move or resize has been seen with it. The CI job `preview-helper` has not run, since nothing is
    pushed. Wayland, macOS and Windows have no helper.
- **The project lead and the leads always delegate, 2026-11-14.** The owner's decision of that day, relayed through a
  subagent, after an ML Tutor run where the project lead wrote all the code and started no agents. Git enforces it, as
  ARCHITECTURE's "Delegation, the inbox and waiting" says. A project lead's or lead's branch takes work only from the
  daemon's merges, recorded in a settled ref the sandbox mounts read-only. Its work goes up and down from that
  ref, the daemon never commits its worktree, and while its worktree differs from that ref its `report` and its
  accepts are refused with the files named and the command that undoes them. The guides, the tool descriptions
  and the start pack say the same. The end-to-end brief gained a small API: the dry run hands the API to one
  worker and the UI to another, and a third adds the follow-up's button.
  - The orchestrator's run, with `X100_REQUIRE_SANDBOX=1`: 718 passed, 0 failed, 15 ignored, nothing skipped,
    clippy and fmt clean. It removed `report`'s refusal and both tests in `x100-orch/tests/hands_out.rs` failed,
    then passed again with it restored. Its own `capture-e2e.sh --dry-run` exited 0 in about two minutes: main
    ended as the API, UI and button workers' three commits holding `server.js`, `index.html` and `.gitignore`,
    and `team-after.png` shows the project lead over an API and a UI worker.
  - By the subagent that finished the branch, not repeated by the orchestrator beyond the above:
    `x100-orch/tests/hands_out.rs` has a project lead that writes and commits a file and a lead that writes one. Their
    reports and accepts are refused until they undo the change, the project lead's worker starts without the project lead's
    commit, and main gets only the workers' files. Both tests failed within seconds with the refusal removed, and
    the project lead's failed with work taken from the branch tip instead of the settled ref. `x100d/tests/sandbox.rs`
    has the project lead commit its own files inside bubblewrap and try `git update-ref` on its settled ref: it is
    refused, and with the project's `refs` directory made writable the test failed. Each mutation was undone.
    In `x100d/tests/terminal.rs` the real Codex program, on the fake provider, has the project lead write `todo.md`
    with Codex's own patch tool: its report is refused with the file named, it deletes the file, and its
    second report goes through with nothing of its own on main. `capture-e2e.sh --dry-run` passed in about two
    minutes: main ended as three commits, by the API, UI and button workers, the project lead's branch and settled ref
    equal to main, and the stand-in Homebox served the follow-up's change. `x100-app/tests/real_e2e.rs` on the
    fake provider ran the real Claude Code program as the project lead and its workers: the project lead started a UI and an
    API worker, and in headless Chromium the app from main, run with `node server.js`, kept a todo across a
    restart of the server. The subagent's workspace run: 698 passed, 0 failed, 15 ignored, nothing skipped,
    clippy and fmt clean.
  - Fernleaf, in process and through the daemon, asserts that the project lead and each lead started agents and wrote
    nothing into the project. Its script never has them write, so those assertions show the organisation's
    shape and would pass without the rule.
  - Only prompted: how the project lead splits the work, into workers or leads, and that it splits it at all rather
    than giving everything to one worker.
  - Not enforced: every sandbox can write the agents' branch refs (see [Known limits](#known-limits)), so a project lead
    set on it could put its own commit on a worker's branch and accept it. With `run_without_sandbox` on it could
    move its settled ref.
  - Not run: a real model under the rule, and the container backend, which gets the same git mounts. Not
    verified on macOS.
- **Evidence for finished work, 2026-11-14.** The owner's request of that day, as ARCHITECTURE's Evidence
  section says. A worker calls `record_evidence` with its task, a target and steps; the daemon plays them in a
  headless Chrome or Chromium on the builder's machine, keeps the GIF as a file of the project linked to the task,
  and `report` on completed work that changed a page is refused until a recording by the reporter or an agent
  under it exists, or `no_evidence` gives a reason. The reviewer's inbox item names each recording or the reason,
  and Files shows recordings first, tagged Evidence with their task.
  - The orchestrator's run, with `X100_REQUIRE_BROWSER=1` and `X100_REQUIRE_SANDBOX=1`: 735 passed, 0 failed, 15
    ignored, clippy and fmt clean. With `report`'s refusal replaced by `Ok(Shown::Nothing)`, the first test of
    `x100-orch/tests/evidence.rs` failed, and passed again with it restored. Its own `capture-e2e.sh --dry-run`
    exited 0, and `files.png` lists `write-the-ui.gif` tagged Evidence with "Write the UI". In that capture, taken
    two seconds after the tab opens, the card's picture is still dark; the orchestrator has not seen it play in the
    app. It looked at frames of the subagent's two recordings: a todo typed, added and ticked.
  - By the subagent that finished the branch, rebased on 9edcaf5, not repeated by the orchestrator: the four workspace
    checks, with `X100_REQUIRE_BROWSER=1`: 737 passed, 0 failed, 15 ignored, clippy and fmt clean. With `report`'s
    refusal replaced by `Ok(Shown::Nothing)`, `x100-orch/tests/evidence.rs`'s first test failed (the project lead never got a
    report naming the recording, and it timed out) and two unit tests in `x100-orch/src/tools/tests/evidence.rs`
    failed; with it restored all passed. `x100-recorder/tests/record.rs` with `X100_REQUIRE_BROWSER=1` on snap
    Chromium recorded a page served by the test: a 1024 by 640 looping GIF of 42 KB, 11 frames, 6.6 seconds a loop,
    whose frames show the load, "buy milk" typed a key at a time, the click ring on Add and the added todo. The page
    reached no other loopback port. `x100-app/tests/evidence.rs`, with a real daemon and Chromium, shows the recording
    first in Files with its tag and the worker's task. `capture-e2e.sh --dry-run` exited 0: the UI worker started
    `node server.js` with a port in its sandbox and recorded the app through the exposed address, a GIF of 113 KB in
    Files. The same script played again by a scratch script that kept the file store gave a GIF of 29 frames, 11.5
    seconds a loop, whose frames show two todos added through the API and one ticked.
  - Seen in a real window, by the same subagent, on Xvfb with a debug build: the evidence card stays dark for
    two to four seconds while the GIF decodes, which is why the dry run's `files.png`, taken two seconds after
    the click, shows it dark. It then shows the recording, and plays only once the window has input focus:
    GPUI animates an image only in an active window and not when the system asks for reduced motion.
  - Enforced: the refusal at `report`, and that only the daemon makes a file tagged as evidence. Only prompted:
    that the steps show the feature, and that a `no_evidence` reason is true. Not caught: a feature that changes
    only a page's script.
  - Not run: a real model under the rule. Not verified on macOS.
- **A terminal driver's screen without its program's input box, 2026-11-14.** The owner's decision of that day.
  Built by a subagent. The orchestrator's run, with browser and sandbox tests forced on: 743 passed, 0 failed, 15
  ignored, clippy and fmt clean; it looked at the subagent's before and after captures of the real window and did
  not take its own. `x100-client::chrome`
  says how many rows at the bottom of a Claude Code or Codex screen are the program's box and the hints under it,
  matched by shape and anchored at the bottom, and nothing when the shape is not there or the harness is not one
  of the two. The desktop app does not paint, select or scroll to those rows, the terminal interface does not
  show them, and both ask a live driver's program for that many rows more than the pane holds. Ended drivers'
  screens leave the box out too.
  - The rule was written from screens of the real `claude` 2.1.325 and `codex` 0.167.1, run by the daemon on the
    fake provider (as `x100d/tests/terminal.rs` runs them) and recorded mid-turn and idle, at 100x40, 120x50,
    100x14, 48x30 and 70x20, and after the driver ended. Sixteen of them, and two whole recordings, are in
    `x100-client/tests/data/screens`, with the checkout's path replaced by one of the same length.
  - The subagent's run: the rule's tests find the box at every moment and size of both programs, keep the
    "working" line, and hide nothing on a screen without the box or with rules, dashes, `>` or `›` in its
    output. `x100-app/tests/terminal.rs` replays both recordings into the view: the box is not drawn, the row
    above it is the bottom one in view, a drag below it does not select the box, and the size asked is the
    pane's rows plus five. Undoing the selection clamp and the added rows each failed it.
    `x100-app/tests/agent_terminal.rs` shows the agent view picks the rule by the driver's harness and that an
    unknown harness keeps the whole screen. `x100-app/tests/real_terminal.rs`, on the real `claude` and the fake
    provider, now also checks the pane stops above the prompt. The terminal interface's test replays both
    recordings. The subagent's workspace run: 724 passed, 0 failed, 15 ignored, nothing skipped, clippy and
    fmt clean.
  - The real window: the app built from `main` and from the branch, each started on the same daemon running the
    real `claude` on the fake provider after two turns, captured with `xwd -id` on WSLg. Before, the pane ends
    with the box and "bypass permissions on (shift+tab to cycle)"; after, it ends with the conversation.
  - Not verified: macOS; any other harness, which hides nothing; and Claude Code or Codex versions other than
    those above, which hide nothing if they draw the box differently.
- **The project lead works through leads, 2026-11-14.** The owner's request of that day, as ARCHITECTURE's
  "Delegation, the inbox and waiting" says. The project lead's `delegate` to anyone but one of its own live leads is
  refused, a new worker or a worker already on the team alike. With no lead yet the refusal says to form one with
  `form_team`, named for the work's area, such as Tech, Marketing or Data, and that one is enough for a small
  project; with leads, it names them and says to ask the builder for another with `propose_change`. A team change
  that folds a lead's workers into the project lead is refused. The project lead's guide, the `delegate` and `form_team`
  descriptions, the empty `form_team` refusal and the start pack ("YOUR LEADS") say the same, and the guide says
  the project lead still answers the builder's questions itself and may read, run and look into things to decide. A
  `no_evidence` reason now passes up from the reports on the tasks the reporter handed out, so a lead between a
  worker and the project lead does not repeat it. Every scripted run that had the project lead start workers now forms a lead
  first; the end-to-end dry run goes project lead, Tech, then the API and UI workers, and Tech's third worker adds the
  follow-up's button.
  - The orchestrator's run, with `X100_REQUIRE_SANDBOX=1` and `X100_REQUIRE_BROWSER=1`: 744 passed, 2 failed, 15
    ignored, nothing skipped, clippy and fmt clean. The two were `x100-preview/tests/helper.rs` and
    `x100d/tests/expose.rs`, each of which passed three times alone after (see [Known flaky
    tests](#known-flaky-tests-not-traced)); another agent's build was running beside the run. With the project lead's
    refusal removed from `tools/work.rs`, the new test in `x100-orch/tests/hands_out.rs` failed, and passed again
    with it restored. Its own `capture-e2e.sh --dry-run` exited 0: main held the three workers' commits, and
    `team-lead.png` shows Tech under the project lead with the API and UI workers beneath it.
  - The subagent's run, rebased on 37c00d4, with `X100_REQUIRE_SANDBOX=1` and
    `X100_REQUIRE_BROWSER=1`: 744 passed, 2 failed, 15 ignored, nothing skipped, clippy and fmt clean. The two
    failures are under "Known flaky tests"; each file passed twice alone after.
    Run again on the final commit: 746 passed, 0 failed, 15 ignored, nothing skipped.
  - With the refusal in `work.rs` disabled, `x100-orch/tests/hands_out.rs`'s new test failed in 1.7 seconds ("the
    project lead's own worker is refused") and the unit test `the_chief_delegates_only_to_its_leads` failed (the new
    worker was allowed); both passed again with it restored. Before the `no_evidence` change,
    `x100-orch/tests/evidence.rs`'s no-recorder test failed with the reason given twice, "The recorder failed.;
    The recorder failed.".
  - `capture-e2e.sh --dry-run` exited 0, deploy included. `team-after.png` shows the project lead over one lead, Tech, "2
    agents"; the new `team-lead.png`, Tech opened, shows the API and UI workers under it. `files.png` lists
    `write-the-ui.gif` tagged Evidence with "Write the UI". Main ended as three worker commits. The run took 16
    turns: the project lead 8, Tech 5, the three workers 1 each. Before, by its script and not measured, it took 12: the
    project lead 9 and the workers 3, so the lead costs about four turns on this run. The script's own charges went
    from 57,900 to 72,900 micro-dollars.
  - Enforced: the refusal and the fold rule. Only prompted: which leads the project lead forms and how it names them,
    that it forms one before trying a worker, and that a short answer to the builder stays a `message`. Still
    open: the project lead may `message` a worker, which hands over no task. A builder's message still opens a task
    whenever the project lead has none from the builder in progress (`x100-orch/src/builder.rs`, `send_chat`); that is
    the nested-tasks work's to change.
  - Left as it was: `Delegatee::NewWorker` in `x100-core` keeps its `effort` field, which is now refused for
    every caller, since removing it changes the contract and `x100-gate`; and core's `Payer` still names a worker
    under the project lead, which can only come from a log written before this change.
  - Not run: a real model under the rule. Not verified on macOS.

- **A file dialog and drag and drop for the message box, 2026-11-14.** The owner's decision
  of that day. Built by a subagent; the points below are the subagent's run unless they say otherwise. The
  orchestrator's run: 747 passed, 1 failed, 15 ignored, clippy and fmt clean, the failure being a flaky test in
  `sandbox_real.rs`. It ran the dialog's PowerShell command from WSL itself: a visible window titled "Attach
  files" opened, and closing it ended the command with nothing printed, which the app reads as a cancel. It did
  not click "+" in the real window or try a drop. "+" opens the
  desktop's file dialog through `platform::FileDialog`: GPUI's on macOS, Windows and Linux, and Windows' own
  through `powershell.exe` when the app runs inside WSL, its paths read at their WSL paths. Files dropped on the
  box are attached, and the box says so and lights up while they are over it. The path field shows only when no
  dialog opens.
  - Why the owner saw the path field: the app chose it on purpose under WSL. WSLg's portal is installed but does
    not run. Its journal shows `xdg-desktop-portal-gtk` exiting with "cannot open display" (systemd's user
    session has no `DISPLAY`), and a direct `org.freedesktop.portal.FileChooser.OpenFile` call failed after 67
    seconds with "Failed to activate service". No `zenity` or `kdialog` is installed.
  - Tests: `x100-app/tests/window.rs` drives "+" through GPUI's dialog and through a stand-in for PowerShell that
    prints Windows paths as the real dialog does. A cancelled dialog adds nothing and shows no error; the chosen
    files are attached in the dialog's order, one from a `\\wsl.localhost\...` path with a space in it; a failing
    PowerShell opens the path field with the reason; and a drop of `ExternalPaths` right after typing attaches the
    file, which timed out before the pointer fix below. Unit tests turn Windows paths into WSL paths.
  - The real window under WSLg, the app started on a private data directory and found by its pid: "+" started
    `powershell.exe` as the app's child and a visible top-level window "Attach files" of that process, closed
    unchosen with `WM_CLOSE`, after which the box showed no error and nothing attached. The Windows session was
    locked, so a screen capture shows the lock screen, not the dialog. Filling the dialog's file name through
    window messages with a folder at `\\wsl.localhost\main\...\my files` and two names attached both files, in
    order. `capture.sh` now attaches its two files the same way, through `screenshots/dialog.ps1`.
  - Drag and drop: from Thunar under WSLg (X11, driven with XTEST), the drop target showed and the file attached.
    Before the fix, a drag straight after typing in the box showed the "Drop files" line but no highlight, and the
    drop was lost: GPUI ignores hover while the last input was a key and treats a desktop drag as no input. From
    Windows Explorer it cannot work: the WSLg window (`RAIL_WINDOW` of `msrdc.exe`) registers no OLE drop target
    and has no `WS_EX_ACCEPTFILES`, while a control form in the same check did register one. No drag from
    Explorer was attempted, since the session was locked.
  - The subagent's workspace run, rebased on `37c00d4`: 746 passed, 0 failed, 15 ignored, clippy and fmt clean.
    A first run stopped at one failure in `x100d/tests/integrations.rs` (a Homebox key still counted after
    Disconnect), which passed three times alone and in the full rerun; this change does not touch the daemon.
  - Not verified: macOS, native Windows (`cargo check --target x86_64-pc-windows-msvc` stops in GPUI's build
    script for want of `llvm-rc`), and a Linux desktop with a working portal.
- **R0. Saved logs replay, and builds that differ say so, 2026-11-17.** Built by a subagent on branch
  `stored-logs-readable`; everything below is that subagent's run, not yet the orchestrator's.
  - Verified by a Sonnet subagent that did not build it, then by the orchestrator. The verifier's run: 759 passed,
    0 failed, 15 ignored, clippy and fmt clean. With the default off `Report.shown` the replay test failed on the
    two older builds' fixtures. Two breaks of its own (a wrong parent for workers, progress notes dropped by the
    fold) each failed the facts comparison. A changed exit code and an emptied message failed the terminal
    interface's and the app's tests. The installed older `x100` against the branch's daemon was refused with a
    message naming both builds. Its scan of the fixtures found no path of this machine, user name, host name or
    key. Not exercised by it: the handshake's shape test, a corrupted stored row, the app's real window. The
    orchestrator's run on `main` from an empty build cache: 759 passed, 0 failed, 15 ignored, clippy and fmt
    clean.
  - Fixtures: 44, in `crates/x100-store/tests/stored_logs/`, from three builds: `6fe050a` (before 2026-11-14),
    `9edcaf5` (the build the owner's daemon ran) and `6288e5d` (main on 2026-11-17). Each was built from its own
    clean checkout with one target directory, wiped between builds, by `scripts/save-stored-log.sh` playing
    fifteen of x100d's tests on the fake harness (`expose` does not exist at `6fe050a`). Between them: 5,549
    events of 68 kinds (41 of the 49 top-level kinds; not covered are `budget_reached`, the cool-offs,
    `credential_replaced`, `credential_scope_set`, `harness_updated`, `machine_harnesses_set` and `renamed`, for
    which no daemon test exists) and 2,321 transcript entries. No terminal chunks: the tests that make them run
    the real `claude` and `codex` programs. 5.0 MB. The script's scan and a hand scan found no home path, host
    name, account id or key.
  - `cargo test -p x100-store --test stored_logs` passes on all 44. With `#[serde(default)]` taken off
    `Report.shown` it fails on eight fixtures from the two older builds, row 41 to 162 of their events,
    "missing field `shown`". With `Message.attachments` skipped it fails on 165 rows ("stored [], dropped").
    The facts check caught one real difference while it was built: the project lead's role read "CEO" in old logs and
    "Project lead" now, a label the fold gives and the log does not store, so it is left out of the facts.
  - Other breaks looked for: every row of the older builds read into today's types and written again keeps
    everything it stored. The fields today adds to them are three, and each means what its absence meant:
    `shown` (nothing shown), a `report` call's `no_evidence` (none given) and a file's `evidence` (not evidence).
    Nothing else had to be made readable.
  - The handshake: `PROTOCOL_VERSION` is 2 and hello and welcome carry the build id; see ARCHITECTURE's Protocol.
    Today's `x100` against the real `9edcaf5` daemon printed "this x100 is build 29f9176ffd05 and the daemon is
    a build of protocol 1, from before builds were compared, and they must be the same build: stop the daemon
    (x100d) and start x100 again, which starts the daemon built with it" and exited 5. The `9edcaf5` `x100`
    against today's daemon printed "could not reach the daemon: unsupported_protocol: this daemon is build
    29f9176ffd05 and the client is a build of protocol 1, ..." and exited 1. Each against its own daemon exited 0.
    Tests: `x100-proto/tests/protocol/handshake.rs`, `x100d/tests/protocol.rs`, `relay.rs` and
    `other_build.rs`, `x100-tui/tests/other_build.rs` and `x100-app/tests/other_build.rs`.
  - The subagent's workspace run on `0927693`, rebased on `6288e5d`: 759 passed, 0 failed, 15 ignored, clippy
    and fmt clean. `X100_REQUIRE_SANDBOX` and `X100_REQUIRE_BROWSER` were not set. A first run failed one test,
    the handshake's shape, because the workspace builds serde_json with `preserve_order`; fixed.
  - Not verified: macOS, Windows (the relay was run on Linux only, and the build id's line endings rule was not
    tried on a Windows checkout), and the app's window under a real display: its test opens it in GPUI's test
    context.
- **R9. Capacity: usage windows and queueing, 2026-11-17.** Built by a subagent on branch `r9-capacity`; everything
  below is that subagent's run unless it says whose. The design is in `docs/ARCHITECTURE.md`,
  [Capacity](ARCHITECTURE.md#capacity-usage-windows-room-and-the-queue).
  - Verified in two rounds by Sonnet subagents that did not build it, then by the orchestrator. The first
    verifier failed it, though the Check's two parts held under its own breaks: a delay such as "try again in
    99999999999 days" panicked the parser, the limit classifier was narrower than the one it replaced, and this
    entry sat inside R0's. It also listed behaviours with no test; round 2 below answers each. The second
    verifier's run at `c47eb50`, with browser and sandbox tests forced on: 788 passed, 2 failed, 15 ignored,
    clippy and fmt clean. Both failures passed alone and are in the flaky list (`expose.rs` and
    `sandbox_real.rs`). Each round 2 fix failed its test when undone. About 320 hostile inputs to the limit
    parser, with overflow checks on, panicked nowhere. Two logins both at their limit, over 19 simulated hours,
    kept the same three drivers, left the work queued with the earliest reset as its expected start, and after
    the reset one driver finished the task. A window at 100% with no reset time allowed one start per fallback
    hour. The real window, on a private display, showed both windows, the queue in start order and the
    machine's memory and disk against their floors. Not exercised by it: macOS, any real login.
  - The orchestrator's run on `main` with R9 merged, browser and sandbox tests forced on: 790 passed, 0 failed,
    15 ignored, clippy and fmt clean. A run three hours earlier had 7 failures, none from R9: the machine had
    restarted uncleanly and snap Chromium could not start (five tests; see Resolved incidents), and two tests
    of `x100d/tests/memory.rs` failed under load and passed three times alone.
  - The check's first half, through a real daemon on the fake clock (`x100d/tests/capacity.rs`,
    `a_nearly_spent_window_queues_new_workers_until_its_reset_then_starts_them_in_order`): a worker reports its
    login's 5-hour window at 96%, and three new workers marked later, urgent and normal are queued with the reason
    and the expected start (the reset an hour on); the worker in flight finishes its second turn, and the lead and
    the project lead, inside their reserve, review; nobody is woken to hear of the queue. At the reset the job records it
    and the three start and report urgent, normal, later, none before the reset. The Log says, for each: "Queued
    Urgent's next turn, expected to start at 11 Nov 10:00:00: the fake-subscription account has used 96% of its
    5-hour window and this work starts only below 90%, until it resets at 11 Nov 10:00:00", and after the reset
    "Found a driver for Urgent again".
  - The check's second half (`twenty_agents_run_a_scripted_project_to_the_end_within_the_caps`): the project lead, a lead
    and eighteen workers on the fake harness, each driver in its bubblewrap sandbox, the machine's cap at 6, the
    daemon on the real clock. Each worker writes 2 MB of build output into its worktree, works 0.4 s and reports.
    All 18 reported in 15 s; at most 6 drivers were live at once, and the cap refused a start 15 times. Measured by
    sampling `/proc` every 50 ms: the daemon's peak resident memory (`VmHWM`) 55 MB; everything it ran at once
    (sandbox helpers, bubblewrap, fake harnesses and their commands, at most 60 processes) at most 247 MB, about
    40 MB per live driver; the daemon's data directory 3 MB and the code directories 40 MB, of which 36 MB is the
    workers' build output. Another agent's builds ran on the machine throughout.
  - What a real driver costs, observed with `ps` on this machine and not in a sandbox: Claude Code processes 200 to
    520 MB resident, Codex's app-server about 100 MB and its terminal 8 to 33 MB. What a worker's build output
    costs: this worktree's source is 20 MB, and its `target` directory reached 65 GB after one round of workspace
    builds and tests, 116 GB after several. So seven workers of x100 building at once need 450 GB or more, which
    is the 1 TB disk of the incident. The floors' defaults (2 GB of memory, 50 GB of disk) come from these.
  - A limit in Claude Code's words (`x100-orch/tests/capacity.rs`): "You've hit your 5-hour limit · resets 11pm"
    spends the login's 5-hour window until 11pm in the machine's time zone, schedules its reset, cools nothing
    off, and the work moves to an allowed harness on a key; the subscription starts no other driver. With nothing
    else allowed, "You've hit your weekly limit · resets Nov 16, 11pm" queues the work until then, a day passes
    with no retry, and at the reset a new driver on the same login finishes it. The floors: with 1 GB of memory
    free against a 3 GB floor the project lead is refused, then with 5 GB of disk against 20 GB, and it starts once both
    recover, found by the 50 ms recheck the test sets.
  - The real case the coordinator saw on 2026-11-17, three builders on one login stopped at once by "You've hit
    your 5-hour limit · resets 1:20pm (America/Chicago)" as a 429 of type `rate_limit`, is a test of the
    classifier (`x100-harness/src/failure.rs`), of the reading of its time in the zone it names
    (`limits.rs`), of the orchestrator, and of the daemon
    (`a_limit_through_the_daemon_spends_the_login_until_the_time_in_the_zone_it_names`, whose Log line reads
    "Queued Dev's next turn, expected to start at 11 Nov 19:20:00: the fake-subscription account has used up its
    5-hour window, until it resets at 11 Nov 19:20:00"). The first whole-workspace run caught the classifier
    taking Claude Code's "Server is temporarily limiting requests (not your usage limit)" for a usage limit; it
    no longer does.
  - Found while building and fixed: an agent with no task whose drivers failed at once was started again without
    end, since its failures were not counted. They now count, and three stop it until something new reaches it
    (`a_chief_with_no_task_whose_drivers_fail_stops_after_three`).
  - Round 2's whole-workspace run, the subagent's, at `e23c79c` from an empty build directory, with browser and
    sandbox tests forced on and `CARGO_INCREMENTAL=0`: 790 passed, 0 failed, 15 ignored, clippy and fmt clean.
    The run before it, at `cbcc029`, had 19 failures, all timeouts, while the machine's disk stood at 98% full
    with another agent's builds beside it; this worktree's `target` was then 120 GB, of which 16 GB was
    incremental data. Rebuilt from nothing without incremental builds, one build, test and clippy of the
    workspace left a 45 GB `target`. This is the case the disk floor is for.
  - The first round's whole-workspace run at `ff6f109`, with browser and sandbox tests forced on and no incremental
    build: 783 passed, 0 failed, 15 ignored, clippy and fmt clean. An earlier run of the same kind, before the
    classifier fix above, had three failures: that classifier, `machines.room` missing from x100d's protocol test,
    and `x100-tui/tests/tabs.rs`, `the_log_lists_the_projects_events_newest_first` (the log's newest event was two
    past the state read), which passed three times alone after and is not traced.
  - The Budget tab with a nearly spent window and a queue, in the real window under WSLg:
    `crates/x100-app/screenshots/capture-capacity.sh` (the screenshot is not committed).
  - Round 2, after the independent verification's findings, each with the break that shows its test:
    - A delay in a limit message is counted in checked minutes and refused past 31 days or below zero; "try
      again in 99999999999 days" had panicked the parser. Restoring the unchecked sum panics
      `delays_a_provider_could_not_mean_are_unreadable_not_a_panic`.
    - The classifier is as broad as before R9 ("limit" with "usage", "hit your" or "reset"), less a provider's
      "(not your usage limit)". Restoring R9's first, narrower rule fails `usage_limits_are_told_from_other_errors`
      on "5-hour limit reached ∙ resets 3pm".
    - A zone the machine does not know makes the time unreadable; reading it in the machine's zone fails
      `a_zone_this_machine_does_not_know_makes_the_time_unreadable`.
    - Five limits in a row, each waited out to its reset, never give the task up; counting them as failures
      fails `limits_in_a_row_never_give_the_task_up_and_each_waits_for_its_reset` at the third.
    - A full window with no reset time clears `limit_fallback` after it was heard; leaving it held fails
      `a_full_window_with_no_reset_time_clears_the_fallback_after_it_was_heard`.
    - A reset that fell due while the daemon was stopped fires as it starts on the real clock and the queue
      drains (`a_reset_that_fell_due_while_the_daemon_was_stopped_fires_when_it_starts_and_the_queue_drains`);
      dropping the reset job's event fails it.
    - A queued agent whose wait runs out reports its task failed with its reasons and leaves the queue;
      scheduling no deadline for it fails
      `a_queued_agent_whose_wait_runs_out_reports_its_task_failed_and_leaves_the_queue`.
    - The terminal interface's Budget tab with a nearly spent window and three queued agents in start order
      (`x100-tui/tests/budget.rs`); leaving capacity off the page fails it.
- **R1. A project objective, scored in rounds, 2026-11-17.** Built by a subagent on branch
  `r1-objective-rounds`; everything below is that subagent's run unless it says whose. The design is in
  `docs/ARCHITECTURE.md` "Objective and rounds" and `docs/PRODUCT.md` "Objective and rounds".
  - Verified in three rounds by Sonnet subagents that did not build it, each a different one, then once more
    after it was brought onto R9, then by the orchestrator.
    - Round 1 failed it. The curve was not shown by a test: with the step line removed in both interfaces, and
      with each round's own score plotted in place of the best, the interface tests still passed. The
      orchestrator added a requirement of its own: the scoring command runs agent-written code, so it must run
      contained, where the first design ran it as the builder with the builder's home.
    - Round 2 failed it on one point. The verifier attacked the containment from inside the scoring command and
      it held: a home of its own, none of the daemon's environment, no daemon socket, no vault, no other
      project, nowhere to write but its own copy, no signal to an outside process, and with the network off
      only loopback. But with the daemon made to record each round's own score as the best, every test still
      passed, since the scripted rounds only rose.
    - Round 3 passed, at `87b13af`. Recording each round's score as the best, dropping the earlier best when an
      eval fails, and flipping the comparison for a lower-is-better objective each failed a test through the
      orchestrator on the fake harness. Zeroing the round's spend, the project's spend or the eval's time, and
      emptying the summary, each failed a test. The other parts of the Check each failed under a break of the
      verifier's own. The test of name resolution in a network-on eval shows the resolver's file is readable in
      the sandbox, not that a name resolved. Its whole-workspace run could not start the browser (see Resolved
      incidents): 800 passed, 5 failed, all five browser tests; the recorder's and the evidence test passed with
      another Chromium through `CHROME`.
    - On R9. Both milestones change the router's rules, the wait for a driver and the Budget tab, so a subagent
      rebased R1 onto R9 (`8c17a83`) and wrote the code where they meet: the round is rule 6, after the
      allowance and the machine; a wait on the round's end alone has no deadline, tells nobody and calls off a
      deadline an earlier capacity reason set; the reason after such a wait is told as a new one; and the
      Budget tab shows spend, then the objective, then capacity. A fourth verifier checked that rebase and
      passed it: no test of either milestone was removed or loosened, three breaks of R1 and two of R9 each
      failed a test, each of the three new tests failed under a break of its own, and a capacity queue with no
      round behaves line for line as R9's. Its run at `8c17a83` with browser and sandbox tests forced on: 839
      passed, 0 failed, 15 ignored, clippy and fmt clean. It looked at both captures of the Budget tab on a
      private display: the curve with the windows, queue and machine below it, and the capacity capture
      unchanged. Not covered by a test that runs the daemon: a window and a round together, which have unit and
      router tests only; the verifier ran one such case by hand and it behaved.
    - The orchestrator's runs on `main` with R1 merged, browser and sandbox tests forced on: fmt, build and clippy
      clean; 839 passed, 0 failed, 15 ignored. A first run, while another subagent saved fixtures beside it at a load
      average up to 42, had 2 failures that each passed three times alone: `x100-app/tests/evidence.rs` and
      `x100-sandbox/tests/contract.rs` (see the flaky list).
    - Not verified by anyone: macOS, the eval on the container backend through the daemon, the terminal
      interface's Budget tab in a real terminal.
  - Three rounds: `x100-orch/tests/objective.rs` runs a project lead, a Tech lead and a worker on the fake harness
    that raise `score.txt` by ten a round; the log holds three `Scored` events, 10, 20 and 30, each with its
    round's spend and the project's, and the curve rises. The same run checks that `read_log` and `search_log`
    in the project lead's hands and its start pack never show the command.
  - The round's budget: a round past its budget ends at the charge that took it there, and no driver or turn
    starts until its score is in (`x100-orch/tests/objective.rs`, `x100-router/tests/rounds.rs`).
  - Hidden: through the daemon as a child process with bubblewrap, a sandboxed project lead tries to read, list and
    write the hidden directory and the project's store, which holds the command; every attempt fails and
    nothing on the host changes (`x100d/tests/objective.rs`). In-process, a change to the project's checkout and
    to two agents' worktrees while the eval runs leaves the score as main had it.
  - Restart: a daemon killed with SIGKILL while round 1 is scored scores it once when it starts again, its eval
    run twice and recorded once, and goes on to round 2 (`x100d/tests/objective.rs`).
  - Mutations, each failing its test and then restored: no round end at the charge (the budget test times out),
    no round rule in the router (three router tests and the budget test), the eval run in the project's
    checkout (score 999 for 10), the objective's words dropped from `read_log` (the three-round test), no
    scoring of an unscored round at start (the restart test), the hidden directory inside `.git` (the sandbox
    test reads the suite).
  - Views: the Budget tab's Objective section (headline, round meter, the curve of best score against spend,
    the table of rounds) and Settings' Objective part, in the app and the terminal interface, with a test each
    that sets the objective from Settings, climbs three rounds on a real daemon and clears it. The real window,
    under WSLg on X11: `crates/x100-app/screenshots/capture-climb.sh` set the objective through Settings and
    captured `climb-budget.png` (best 30 after $2.25, the step curve 10, 20, 30), `climb-settings.png` and
    `climb-settings-empty.png`. The "being scored" state was not seen in a window, since the fake eval ends in
    under a second.
  - A project with no objective: `capture-e2e.sh --dry-run` ran to the end on the rebased branch's binaries,
    its Budget tab as before.
  - Stored logs: rebased on R0 (`8f4279e`); a fixture with an objective's scored rounds is saved under
    `x100-store/tests/stored_logs/f00d2b4`, and the replay test passes.
  - The builder subagent's workspace run on the rebased branch, with browser and sandbox tests forced on: build
    exit 0, 791 passed, 0 failed, 15 ignored, clippy and fmt clean. Not verified on macOS.
  - Round 2, after the first verification failed it. The eval now runs contained, in a sandbox of its own made
    by the drivers' backend. Through the daemon with bubblewrap (`x100d/tests/objective.rs`), the eval tries to
    read a file in a stand-in for the builder's home, write beside the projects, into the hidden directory and
    into the project lead's worktree, and reach a port on the host's loopback: only its write into its own copy of
    main works, its `HOME` is not the builder's, and it sees no network interface but loopback. With the
    objective's `network` on, it reaches the host's port and sees the machine's interfaces, and is otherwise
    contained as before. `x100-sandbox/tests/contract.rs` checks the network switch on both backends' spec
    (run here on bubblewrap). Mutations, each failing its test and then restored: the eval run uncontained (it
    read the home file, wrote outside and reached the host), the network switch ignored (the network test),
    the link check skipped (the eval ran in `/tmp` through a committed link), the format characters kept in
    the summary, and a change taken while a round is scored.
  - The curve, round 2: a test in each interface folds a log whose rounds score 10, 30 and 20 and checks the
    step line follows the best (the app reads the drawn `curve-step-N` segments, the terminal decodes its
    Braille). Both of the verifier's mutations fail both tests in my run: the step line removed (`take(0)` on
    `plot.steps.windows(2)`), and `plot` drawing each round's own score in place of the best. Settings sets
    the eval's network in both interfaces; `capture-climb.sh` waits on the window and the daemon, and its
    screenshots were captured again with the network on.
  - Round 2's runs, rebased on `95ed103`, with browser and sandbox tests forced on. A new fixture with the
    objective's `network` is saved under `x100-store/tests/stored_logs/6d0837c`, and the replay test passes.
    The sandbox's network test passed on bubblewrap and on Docker 29.9.2. The whole workspace at `45af1b6`:
    build exit 0; 797 passed, 3 failed, 15 ignored; clippy and fmt clean. One failure was real: the example
    of `projects.set_objective` in `PROTOCOL.md` lacked `network`, fixed in `662fe58` (the protocol tests then
    24 passed). The other two passed alone after, at a load average near 20: `x100-app/tests/evidence.rs`
    (four runs) and `x100-harness/tests/codex_terminal.rs` (once). After the last change (`932641a`, in the
    orchestrator) the orchestrator's, daemon's, router's and core's tests ran again: 336 passed, 0 failed.
- **R6a. The task tree, its threads and their rules, 2026-11-17.** Built by a subagent on branch
  `r6a-task-tree`, first on `95ed103`, then rebased by another subagent onto R9 (`524e236`), and by the
  second builder onto `main` at `f28ccf1`, with R1. The first independent verification failed on one must-fix;
  a second builder's round 2 answers it, and a second verification passed. What now works, by the first
  builder's run unless said otherwise:
  - Tasks are a tree tied to the specs. A task names its `parent`, or at the top the part of a spec it
    `serves` (a section by its heading). The project lead raises new work at the top and takes it up with
    `start_task`; delegated work goes under the delegator's own task; a worker's own steps are refused as
    tasks and sent to `update_task`; a bug a worker raises reaches whoever holds the task above it. A
    builder's message opens no task. Tests: `x100-core/tests/tree.rs`, `x100-orch/src/tools/tests/tree.rs`,
    `x100-orch/tests/beginning.rs` (a rename and a question answered in a line leave the task list as it was),
    `x100-orch/tests/steps.rs` (a worker's three steps raised as tasks: before, three tasks; now none).
  - Threads. A comment on a task or a file (`comments.post`, the `comment` tool) reaches its owner and wakes
    it, and the answer joins the thread, which also holds the task's recordings and reports in order. A comment
    on finished work reopens nothing: the owner answers and raises the change under it, which reaches the project lead
    to take up. Test: `x100-orch/tests/threads.rs`, end to end on the fake harness, the change on main.
  - Fernleaf (`x100-orch/tests/fernleaf.rs`): 12 tasks before and after, now one epic serving the BRD with
    every task under it; the mobile-layout bug sits under "Build the site" and reached Tech.
  - Saved logs: every fixture still folds and reads as its build read it; a new test shows every task of the
    builds that stored tasks flat at the top of the tree, naming no spec. `FLAT` in
    `x100-store/tests/stored_logs.rs` lists four such builds: the three before R6a and R9's `4cc6ad7`, added
    by the rebase.
  - Eight mutations, each reverted after: a message opening a task again, a root with no spec allowed, worker
    steps allowed, comments not delivered, recordings left out of threads, roll-up of the task alone, roots
    hiding tasks with no spec, delegation under any task. Each failed the test named for it.
  - The builder's workspace run on `a66df9b`: 768 passed, 8 failed, 15 ignored, with sandbox and browser
    required and other agents' builds beside it. The eight passed alone after: two were real and fixed in
    `a66df9b` (`x100d/tests/protocol.rs`, which lists every method and counts the project lead's inbox), the other
    six were timeouts under load (`x100-app/tests/tabs.rs` three, `x100d/tests/handoff_restart.rs` two,
    `x100-store/tests/crash.rs` one) that passed alone. The builder's final run, on `d8af6eb` with sandbox
    and browser required: build exit 0, 776 passed, 0 failed, 15 ignored, clippy and fmt clean.
  - `capture-e2e.sh --dry-run`, on a private Xvfb display the script started: exit 0, 7 tasks as before (the
    brief's epic, Tech's story and its two workers' tasks; the follow-up raised under the epic and taken up by
    the project lead, Tech's story and its worker's task), no driver failed, the deploy approved and done.
  - Not verified: macOS. The Tasks tab still lists tasks flat; drawing the tree and threads is R6b.
  - The first verification, by a separate subagent on `de5b547` after the rebase: FAIL on one must-fix. A file
    the builder removed stayed in its task's thread as a recording, so the roll-up above it still counted it
    and the start pack printed "a removed file". Every other part of the Check was shown by a test that failed
    under the verifier's own mutation. Its workspace run: 871 passed, 1 failed (`x100-app/tests/evidence.rs`,
    a timeout under load, five of six passes alone), 16 ignored; clippy and fmt clean. It also noted runs of
    spaces in four tool descriptions, and three cases nobody had run.
  - Round 2, by a second builder subagent: a removed recording leaves its task's thread, every count above it,
    later reports' evidence and the start pack (`x100-core/tests/tree.rs`
    `a_removed_recording_leaves_its_tasks_thread_and_every_count_above_it`,
    `x100-orch/src/tools/tests/evidence.rs` `a_removed_recording_is_no_reports_evidence`,
    `x100-orch/src/pack/tests.rs`). A reviewer is told how many of a report's recordings were removed since, a
    comment on a file removed before its owner reads it says so, and a task whose spec section a revision
    dropped says so in its start pack. A test over every tool description, every description in the schemas
    and the catalogue's fixed replies fails on a run of spaces or a line break; it found only the four strings
    the verifier named. `x100-orch/tests/thread_edges.rs` runs, on the fake harness, a comment on a retired
    owner's task (it reaches the lead above, which answers; the retired worker is not woken), one on an upload
    no task holds (it reaches the project lead), and a project lead that never calls `start_task` (first recorded as a
    loss, now closed: see below).
    A spec part's section defaults to the whole document, which a test pins. Each new test failed under a
    mutation of the round-2 builder's and passed once it was restored. Crate tests only so far; the
    workspace checks wait for the rebase onto R1.
  - A builder's message cannot be dropped (the coordinator's default of 2026-11-17, proposed for the owner),
    by the second builder subagent's run. The fold marks each builder's message read when a turn of the
    project lead's is given it, and handled once the project lead replies, reports to the builder, or opens or takes up work
    after that. A turn that ends with one it was given unhandled, and no task held, puts an `Unanswered` item
    in the project lead's inbox, counted like a task's nudge; at the same limit the chat shows a notice from the
    daemon instead. Tests, each failing under a mutation that removes what it shows:
    `x100-orch/tests/thread_edges.rs` (a project lead whose `delegate` is refused is reminded once, then takes the
    request up with `start_task` and reports it), `x100-orch/tests/unanswered.rs` (two reminders then the
    notice and nothing more; a second message makes one reminder naming both; a message that arrives during a
    turn, before the project lead's answer to another, is judged by the turn that reads it; one that joins work the
    project lead holds brings none; a read, unanswered message from an earlier build is never brought up),
    `x100-orch/tests/beginning.rs` (a rename and a question answered in a line bring neither), and
    `x100d/tests/unanswered.rs` through the daemon. The new stored shape is the inbox item
    `InboxItem::Unanswered`; `MessageRecord.answer` is derived by the fold, never stored. The fixture set
    `stored_logs/077ba0f` holds the new scenario.
  - For R6b: `Rollup.done_below` counts a task whose failed report was accepted as done.
  - The second verification, by a third subagent that had seen none of it, on `e0b47ea`: PASS. Its run with
    browser and sandbox tests forced on: 875 passed, 0 failed, 15 ignored, clippy and fmt clean. Each of the
    Check's seven parts failed a test under a break of its own, except that its break of the refusal of a
    worker's own steps (`holds_branch` looking at the task alone) failed nothing: the behaviour is right, by a
    temporary test of its own, and no kept test shows it for a task below the worker's own. Undoing round 1's
    fix failed the thread, count and report tests. Each test of the unanswered rule failed under a break of
    its own, and five cases it ran by hand brought no false reminder: an answer in the same turn, a question
    to the builder, work opened with no message, a driver killed mid-turn, and two messages read in one turn.
    Its e2e dry run exited 0 with no reminder and no notice in its Log. No fixture of an earlier build shows a
    reminder or a notice. R1's and R9's seven test files are unchanged from `main`. Not exercised by it: a
    daemon restart between a message and the turn's end, a message that arrives while the project lead is queued for
    capacity, macOS.
  - The orchestrator's run on `main` with R6a merged, browser and sandbox tests forced on, while one other subagent was
    building: fmt, build and clippy clean; 875 passed, 0 failed, 15 ignored.
  - On R1, by the second builder subagent's run. A round's task of the objective opens at the top of the tree
    naming no spec, as Reflection's does, and is not the project lead's answer to the builder: only work the project lead
    opens is (`x100-core/tests/tree.rs`
    `a_builders_message_is_handled_by_work_the_chief_opens_not_by_a_task_opened_for_it`). A project lead that reads a
    builder's message, holds no task, and leaves it as the round ends at its budget is reminded; no turn starts
    while the round is scored, and the reminder comes with the score and the next round's task
    (`x100-orch/tests/unanswered.rs` `a_reminder_at_a_rounds_end_waits_for_the_score_and_comes_with_the_next_round`).
    R1's saved logs `f00d2b4` and `6d0837c` join `FLAT`. R1's tests pass as written. The whole workspace at
    `8d35c3c`, browser and sandbox tests forced on, no `CHROME`: build exit 0; 875 passed, 0 failed, 15
    ignored; clippy and fmt clean. `capture-e2e.sh --dry-run` on a private Xvfb exited 0, with no notice of an
    unanswered message in its Log. Not verified on macOS.
- **R2. Outcome signals, and reflection without a button, 2026-11-17.** Built by a subagent on branch
  `r2-signals-reflection` on an early R1 (`d4a14f0`), before R1's second and third rounds, then rebased by another
  subagent onto R6a (`r6a-task-tree` at `e0b47ea`) and then onto `main` at `5383351`, where R6a landed with R9 and R1.
  Its first verification failed, its second passed, and the orchestrator's run is at the end of this entry. The design
  is in `docs/ARCHITECTURE.md` "Outcome signals and reflection without a button" and `docs/PRODUCT.md` "Automatic
  reflection and evolution". What now works, by the first builder's run unless said otherwise:
  - Signals: `x100-core/tests/signals.rs` makes each of the thirteen R2 was built with on a scripted log and checks a
    near miss makes none: accepted first time is not sent back, a clean merge is not redone, a completed report is not
    failed, an approved action is not denied, the second message after a report is not a correction, an answer to the
    project lead's question is not a steer, a planned handoff is not a crash, a task under twice the median is not over its
    effort, one round without gain is not a stall and a failed eval is not a fall. A reflection's own failed report
    makes no signal.
  - Triggers, as the state decides them (`x100-orch/src/reflect/start/tests.rs`): each of the four starts a
    reflection while on and none once its setting is off, the others unaffected; none starts with nothing new
    since the last or while one is open; a reflection never stands in for the builder's task or becomes the
    project lead's current task beside it; a stall is reflected on as a stall, and as a round's end with that switch
    off; the schedule's job follows the setting and running the check twice changes nothing.
  - Scripted runs (`x100-orch/tests/reflection.rs`): under an objective whose score is a constant, round 1 rises
    and is reflected on, round 2 makes no signal and starts none, and round 3's stall starts a second reflection
    with no Reflect now, whose task carries the stall and not the first one's signals, which the project lead's turn
    read. With no objective, the builder's task accepted starts a reflection in the merge's own append, a new
    driver's start pack carries its signals, and the builder's next request is taken up and answered while the
    reflection is still open. The acceptance trigger turned off starts none though there are signals. The
    schedule, set to every 6 hours, fires on the fake clock, starts one reflection, and six hours later finds
    nothing new and starts none.
  - Proposals cite signals: a cited event that made none is refused, and in a reflection given signals a
    proposal citing none is refused (`x100-orch/src/tools/tests/reflect.rs`).
  - Stored logs: every earlier fixture folds as before, and its signals are derived (fernleaf has accepted
    first time, handoff a handoff after a crash, high-risk a denial, objective a score that rose);
    `logs_from_builds_before_signals_have_them_derived` in `x100-store/tests/stored_logs.rs`. The facts record
    signal counts and reflections, so a later fixture pins them. The first builder saved
    `x100-store/tests/stored_logs/c2bf676` from its build on the early R1, with reflections started by
    acceptance, by a round's end and by Reflect now; its tasks were stored flat, so the rebase added it to
    `FLAT`.
  - Views: the Log's lines (`x100-client/src/wording/tests.rs`), the agent page's Signals section and the
    Settings switches in the app (`x100-app/tests/reflection.rs`, `x100-app/tests/lab.rs`), and the same in the
    terminal interface. The real window under WSLg on X11, by the first builder:
    `crates/x100-app/screenshots/capture-reflection.sh` climbs an objective whose score is a constant and
    captured `reflection-chief.png`, `reflection-log.png`, `reflection-log-started.png`,
    `reflection-tasks.png` and `reflection-settings.png`.
  - Mutations by the first builder, each failing its tests and then restored: no stall signal, reflections
    counted as the builder's task, the trigger settings ignored.
  - The first builder's workspace run on `755b9be`, on the early R1: build exit 0, 811 passed, 4 failed (three
    in `x100-app/tests/agent_terminal.rs` and one in `x100-app/tests/evidence.rs`, each passing alone), 15
    ignored, clippy and fmt clean.
  - A new project's triggers are on, so scripts whose project lead meets a reflection gained a rule for it: the e2e dry
    run's (`screenshots/e2e-dry-run.toml`) and the fake provider's replies in `x100-app/tests/real_e2e.rs`.
  - Where R2 meets R6a, by the rebasing subagent: the builder's task whose acceptance starts a reflection is
    the work the project lead takes up for the builder (an epic or a follow-up, with `start_task`), the only work that
    merges into main; a story under it starts none, and a question answered in a line opens no task and starts
    none (`a_question_answered_in_a_line_opens_no_task_and_starts_no_reflection`). A reflection's task opens
    at the top naming no spec, which only the daemon does, and no work is delegated under it
    (`x100-orch/src/tools/tests/reflect.rs` `no_work_is_delegated_under_a_reflection`). A reflection is not the
    builder's work for the unanswered rule: a project lead holding only a reflection is reminded of a message it left
    unanswered (`a_chief_holding_only_a_reflection_is_reminded_of_a_message_it_left_unanswered`), and a
    reflection's report answers nothing (`x100-core/tests/tree.rs`
    `a_reflections_report_is_no_answer_to_the_builder`). Signals stay on the task that earned them, and a
    failed report sent back is one entry in the thread with a signal for each event
    (`a_failed_report_sent_back_is_one_thread_entry_and_its_signals_stay_on_its_task`).
  - The rebasing subagent's checks. Each test it added failed under a mutation that removed what it shows,
    and passed once restored: the reminder (holding any task suppresses it), the reflection's report (counted
    as an answer), and the delegation (a reflection taken as the parent, either way). The fixtures of this
    build held no stored shape that no earlier fixture set holds, by a key-path comparison of every row, so no
    new set was kept. `capture-reflection.sh` on a private Xvfb display, after its Set button moved below R1's
    network switch: the stall's reflection started by x100 and ended in the Log, the project lead's Signals, the Tasks
    tab and Settings' switches beside the objective and its network, looked at. `capture-e2e.sh --dry-run` on
    its own Xvfb: exit 0, a reflection after the brief's epic and one after the follow-up, no reminder and no
    notice. The whole workspace at `5cd78e5`, browser and sandbox tests forced on, no `CHROME`, another
    agent's builds beside it: build exit 0; 902 passed, 3 failed, 15 ignored; clippy and fmt clean. The three
    were `x100-app/tests/window.rs`, timed out at a load average near 15, and passed three times of three
    alone. Not verified on macOS.
  - The builder's comment as a signal, built on the coordinator's request by the rebasing subagent, after
    R6a landed comments: `SignalKind::SteeringComment`, derived from R6a's `Commented` with nothing new
    stored. Tests in `x100-core/tests/signals.rs`: a comment on a live task lands on it and its owner, weak,
    and makes no message signal; on an agent's recording it lands on that agent and the task it is evidence
    of; on finished work it is medium; on an upload a task holds it lands on that task and its owner. Near
    misses: an agent's comment, an agent's reply, the builder's own reply in the thread ("Thanks,
    perfect."), a comment on an upload no task holds, and a comment on a file since removed each leave no
    signal. The reflection's start pack carries it, citing the comment's event and words
    (`x100-orch/src/pack/tests.rs`); the agent's page shows it in its own words in the terminal interface
    (`x100-tui/src/views/agent.rs`) and as its own card in the app (`x100-app/src/reflection.rs`). In R6a's
    saved logs (`20df3de`, `077ba0f`), the one comment is the builder's on a sketch sent with a message and
    then removed, so the replay derives no signal from it, which `stored_logs.rs` now checks; the stored-logs
    tests pass. Each new test in `signals.rs`, the pack and the two pages failed under a mutation of the rule
    it shows and passed once restored; the stored-log check fails only with both the upload rule and the
    removal broken.
  - **First verification, by the verifier's run on `560eb0e`: failed on five must-fixes.** Its four checks
    passed (912 passed, 0 failed, 15 ignored, clippy and fmt clean) and the code behaved as designed in every run
    and mutation it tried. What failed: five mutations of cost over effort passed every test; nothing failed
    when a round's task being accepted started a reflection, which would open in the round's end and defeat
    the stall at its score; the terminal interface's switches were untested and the app's test clicked two
    controls; the owner's open choices were only in agents' reports; and a flat score reflected every round
    from the third, nine times in ten rounds, bounded only by the budgets, which no document said.
  - **Round 2, by the round's builder (a subagent).**
    - A plateau reflects every second round (`proposed`, the coordinator's default of 2026-11-18): the fold
      still makes a stall signal every flat round, now with `Stall { rounds, repeat }`, and a stall within two
      scored rounds of a reflection told of the same plateau is a repeat that starts nothing by itself.
      `x100-orch/tests/reflection.rs`: ten flat rounds with every work trigger on reflect at rounds 1, 3, 5, 7
      and 9 (before: 1 and 3 to 10); with a rise at round 6, at 1, 3, 5, 6, 8 and 10; the same lower-is-better.
      On the fake harness a turn that also reflects costs $0.075 more than a round's alone; spend at round 10's
      score was $1.875 with the rule and $2.10 without it, five reflections against nine started by then
      (eight of them run by then). Unit tests: the stall trigger alone reflects at 3, 5, 7 and 9, and a flat
      round with a steer still reflects at its end and restarts the count. Mutations, each failing those tests:
      the repeat mark removed, the new-signal test counting repeats, the stall trigger counting repeats.
    - A round's task accepted starts no reflection: with the stall and acceptance triggers on, a climb of 5,
      4, 4, 4, 4 reflects at rounds 3 and 5 only. With the exclusion removed it made three acceptance
      reflections and none at round 3.
    - Cost over effort near misses in `x100-core/tests/signals.rs`: two earlier tasks, another effort, a lead
      against workers, and failed peers each make no signal, and each failed when that part of the rule was
      removed. A task with no stated effort cannot be done: every task is delegated with an effort before it
      can be reported, so those two mutations change nothing and no test can tell them apart.
    - Every reflection control in both interfaces against a real daemon: `x100-tui/tests/reflection.rs` turns
      each trigger off and on and sets each schedule; `x100-app/tests/lab.rs` clicks every switch and
      segment. Making any one of the four terminal controls or six app controls do nothing failed its test.
    - Scripted on the fake clock: a daemon stopped and started three hours into a six-hour period keeps its job
      and reflects once at the period's end and not three hours later (fails if the job is remade or kept
      twice); the schedule falling due as the builder's task is accepted starts one reflection, the
      schedule's, and the acceptance's signal waits for the next (with a second allowed to start, the fold
      refuses the merge's append and the test times out); turning the
      acceptance trigger off leaves the reflection it started running to its report. That last has no code to
      remove: the setting is read only where a reflection starts. A round's end that is also a stall is one
      reflection, the stall's: making the round's end win failed four tests.
    - Stored logs: `x100d/tests/signals.rs` climbs a flat score with a send-back each round, a stall reflection and a
      failed round, and `scripts/save-stored-log.sh` keeps it as the `signals` scenario. The round saved
      `x100-store/tests/stored_logs/66e0132` from that commit, and `stored_logs.rs` requires its replay to derive a
      send-back, a failed report and a stall; removing the send-back or the stall signal failed it. Old-log derivation
      is now pinned for nine kinds: accepted first time, denied, corrected, no evidence, score rose, handed off, sent
      back, failed and stalled. Not pinned: redone, steered, a steering comment, a score that fell and cost over
      effort. R2's first build changed `stored_logs/fixture.rs` only to add derived signal counts and reflections to
      the facts a fixture records; facts are compared by the stored keys, so no earlier build's facts changed. A
      redone merge is still in no stored log: no scripted run makes a merge conflict.
    - The round's builder's checks on `cf06940`, browser and sandbox tests forced on, no `CHROME`, at a load
      average near 5: build exit 0; 927 passed, 0 failed, 15 ignored, nothing rerun; clippy and fmt clean. The
      same-moment test first failed in two runs of two: the two jobs due at one moment reach the project lead in
      either order, and when it saw the reflection beside the lead's report nothing held the reflection
      after. A rule in its script now does; it then passed six runs of six alone. Not verified on macOS.
  - **Second verification, by a fresh verifier's run on `ada53e1`: passed.** Its four checks: build exit 0; 927
    passed, 0 failed, 15 ignored, nothing rerun, at a load average of about 30 at the start and 3 to 8 later; clippy
    and fmt clean. Every mutation of the signals it ran failed a test but one. The one that passed every test is the
    boundary of cost over effort: a task at exactly twice the median is tested on neither side, only 1.9 and 3.0
    times. Each of the five must-fixes of the first verification now holds by its own mutations: the four parts of the
    cost rule, a round's task accepted starting a reflection (`let accepted = true` fails
    `a_rounds_task_accepted_starts_no_reflection_so_the_stall_at_its_score_still_does`), each of the four terminal and
    six app controls made to do nothing, the open choices in Open questions, and the plateau rule. It agreed by
    reading that no log can hold a finished task with no stated effort: the fold states one for every delegated
    opening, in logs from before R2 too.
    - The plateau rule, by temporary tests it added and removed: a flat score with only the stall trigger reflects at
      rounds 3, 5, 7 and 9; with only the round's-end trigger at 1, 3, 5, 7 and 9; a failed eval inside a plateau
      counts as flat; a rise by a hair at round 4 and then flat reflects at 1, 3, 4, 5, 6, 8 and 10, since the fall
      back and the new plateau are each new; and a stall that falls due while a reflection is open is reflected on
      when that one closes. Ten flat rounds with every work trigger on made 5 reflections, about $0.075 each on the
      fake harness. No real provider's cost was observed.
    - The real window, on its own Xvfb display: `capture-reflection.sh` exited 0, and it looked at the Log (a
      reflection started because the score had not improved, and ended changing nothing), the project lead's Signals section,
      the Tasks tab's rows and Settings' three switches and schedule row. `capture-e2e.sh --dry-run` exited 0 with two
      reflections in its Log.
    - What it did not verify: the script rule that forces one order of the two jobs in the same-moment test, so it
      cannot say that test covers both orders, though with a second reflection allowed the fold refuses it whichever
      job comes first; one mutation of the schedule's job passed the restart test once in 3 seconds and failed it
      twice after, which it did not explain; the stored-log replay under a broken derivation, which the first
      verification and the round's builder each ran; macOS and any real provider.
  - **The orchestrator's runs on `main` with R2 staged, 2026-11-18,** browser and sandbox tests forced on, no
    `CHROME`, no other build running, load averages of 3 to 7. Three whole-workspace runs, since each of the first two
    had one failure: fmt, build and clippy exit 0 in all three. First: 926 passed, 1 failed, 15 ignored;
    `x100d/tests/gate.rs` `the_level_decides_what_waits` read an approved action as "approved" where it expected
    "carried out" (line 581). Second: 926 passed, 1 failed, 15 ignored; `x100d/tests/handoff_planned.rs`
    `a_driver_below_its_agents_narrowed_range_hands_off` found no start pack for the driver after the handoff
    (`handoff/rig.rs` line 293). Third: 927 passed, 0 failed, 15 ignored. Neither failure came back: the gate file
    passed 61 runs of 61 alone and straight after the file before it, and the planned-handoff file 127 of 127, 72 of
    them six at a time. R2 changed neither test and neither the code that carries an approved action out nor the code
    that starts a driver and records its pack, by the orchestrator's reading of the diff. What R2 does add to the
    handoff tests is a reflection that starts once the project lead's report is merged, which the saved `66e0132/handoff` log
    shows, so the project lead has a turn after the point where those tests stop waiting. Whether that plays a part was not
    traced. Both are in the flaky list below. Before R2 the orchestrator's three quiet runs on `main` had no failure,
    and with R2 two of three had one, which is too few runs to say R2 raised the rate and enough to watch for. The
    orchestrator moved one doc comment in `x100-core/src/tool.rs` above the attributes it had been written under, and
    in PRODUCT moved the schedule's intervals from the owner's label to the proposed one, since the plan's words name
    a schedule and not its intervals. Not verified on macOS.
- **R5. A classifier picks the project lead's model and effort, 2026-11-18.** Built by a subagent on branch
  `r5-chief-classifier` on `main` at `d9c0b12`. Its verification passed, and the orchestrator's run is at the
  end of this entry. The design is in `docs/ARCHITECTURE.md` "The
  project lead's model and effort" and `docs/PRODUCT.md` "Drivers and handoff". What now works, by the builder's run:
  - The decision model's adapters take any choice questions and return the option picked for each; the classifier's
    two questions moved to `x100-gate/src/classify.rs` unchanged, and the rating's one is in `x100-gate/src/rate.rs`.
    The classifier and the rating share one calling path, `x100-orch/src/oneoff.rs`. Before the project lead's turn on
    the builder's first message the daemon asks once, waits at most five seconds, and appends `ChiefRated` with
    the call, its charge to the project, the key's use for the project lead with no driver, and the project lead's range set to
    the rated effort unless its range was set first. The router keeps the project lead's new drivers at or above the
    rated tier (`x100-router/src/tier.rs`), falling back to the highest tier allowed.
  - Scripted ratings through the daemon (`x100d/tests/rating.rs`), on two fake harnesses whose models have other
    names: easy gives the mid model at Low, medium at Medium, hard the top model at High, very hard at Max, on
    either harness, and a hard rating through each of the three providers. The call, its charge of 200 millionths
    to the project, the project's spend and the key's use are checked, the Log line for the project lead's first driver
    is checked word for word, and after a restart the project lead keeps its tier and effort with nothing asked again. No
    decision model, a 500 and a stand-in that answers after eight seconds each give the mid tier at Low (the new
    project lead's range, Low to Medium) and the project lead starts, the slow one inside eight seconds. A range the builder
    set before the first message stays.
  - The real Claude Code and Codex catalogues through the router (`x100-router/tests/tiers.rs`): each rating
    gives claude-sonnet-5-5 or gpt-6.1-sol at Low and Medium, claude-opus-5-5 or gpt-6-astra at High and Max;
    allowing nothing on the rated tier falls back, never stops the project lead, and the Log says so
    (`x100-client/src/wording/tests.rs`); leads are not chosen by tier; a log from before ratings chooses as before.
  - Saved logs: every earlier fixture replays, and a new test (`logs_from_builds_before_ratings_rate_nothing`)
    shows none has a rating due for a project lead that has driven, and their harnesses read as mid tier.
  - Mutations, each restored: the hard rating mapped to the mid tier failed the router's table test; the tier
    filter removed failed four router tests; gpt-6-astra stated as mid failed the Codex row; the fake harness
    ignoring a script's tier failed all four daemon tests; the Log line without the rating's part failed two;
    no rating before the project lead's turn failed all four; the rating overriding a range the builder set failed its
    test.
  - The real window, on a private Xvfb, with a stand-in for Gemini on loopback rating the first message hard: the
    Log shows "Rated the builder's first message hard, 86% sure: the project lead gets the top tier at high effort",
    "Set Project lead's effort to High to High" and "Chose the top tier for a first message rated hard: fake-openai ·
    fake-astra at high effort for Project lead to...", cut at the window's edge.
  - Saved logs from this build at `43146c0`, with the new `rating` scenario.
  - The builder's whole-workspace run at `5b82c92`, browser and sandbox tests forced on, another agent building
    beside it: build exit 0; 946 passed, 1 failed, 15 ignored; clippy and fmt clean. The failure was
    `x100d/tests/sandbox.rs` `every_driver_runs_contained_in_its_agents_sandbox` waiting 30 seconds for the
    builder's task (line 355), at a load average near 19; the file passed twice alone straight after. Under the
    same load `x100d/tests/lab.rs` `a_compaction_is_committed_only_when_it_is_smaller_fits_the_index_and_answers_every_probe`
    timed out once inside `save-stored-log.sh` and passed three times alone. Neither test is about the rating, and
    the rating adds one event to every new project's first turn and no call without a decision model.
  - Not verified on macOS, nor against any real decision model.
  - **Verification, by a fresh verifier's run on `f29b2d1`: passed.** Its four checks: build exit 0; 947 passed, 0
    failed, 15 ignored, at load averages of 11 to 15 with another verifier's build beside it; clippy and fmt clean. It
    broke each cell of the table in turn (each rating's tier and each one's effort, and "not rated" set to the top and
    to the small tier) and a router test failed for each; stating gpt-6.1-sol as small failed two; removing the
    default of a stored model's tier failed four replay tests, and making that default small failed the new one.
    Removing the rule that only the project lead is chosen by tier failed its test. Removing the rule that a lab driver is
    not (`purpose != Work` in `x100-router/src/tier.rs`) failed nothing: that guard has no test.
    - With the real Claude Code and Codex catalogues and a new project's default allowed models (claude-haiku-5-5 and
      gpt-6-luna), by a temporary router test: every rating falls back to the small tier, on either harness or both,
      and the project lead always gets a driver. Easy runs it at Low, medium at Medium, hard at High and very hard at Max, on
      the cheapest model, for the whole project. Every real catalogue model offers all four levels, so no real
      combination of one allowed model and a rating leaves the project lead waiting. Its judgement: the plan's "the mid tier
      at least" does not hold for a default new project as built, and the owner should settle the default before
      relying on the milestone.
    - The bound, through a daemon and a stand-in of its own on loopback: an answer after 4 seconds was used and
      charged; after 6 seconds, or never, the project lead was "not rated" at 5.0 seconds with nothing spent; a closed
      connection, a 500, a refusal and an option outside the scale each gave "not rated", the mid tier, the range
      untouched and a first turn, each asked once. A refusal is charged, since its input was counted. An answer with
      an extra key beside the one asked is read as the one asked. A first message of 11,000 Thai and emoji characters
      was cut to 4,000 on a character boundary. A first message of only whitespace, or of only an attachment, still
      spends a rating call. A second message was never rated, and one sent during the wait queued behind the rating.
    - A daemon killed during the wait had appended nothing, asked again after the restart, and recorded and charged
      the rating once; the provider saw two requests. Killed after the rating's append and before the first driver, it
      asked nothing again and the project lead started on the rated tier and effort.
    - The real window on its own Xvfb display, by the builder's script: the three Log lines, the last cut only after
      "for Project lead to". The effort's line is credited to x100 and does not say the rating caused it; it sits under the
      rating's line. `capture-e2e.sh --dry-run` exited 0.
    - What it did not run: a project budget of zero or already reached (by its reading, a stopped budget skips the
      call and the project lead gets the mid tier); the rated tier's only model cooling off or in a full usage window (by the
      docs and the code, the project lead waits and does not drop a tier); a handoff or a takeover of the project lead; two first
      messages at once; a daemon started on a restored fixture; any mutation of the Log's wording; macOS and any real
      decision model.
  - **The orchestrator's run on `main` with R5 staged, 2026-11-18,** browser and sandbox tests forced on, no `CHROME`,
    R8's verifier working in its own worktree beside it: one whole-workspace run. fmt, build and clippy exit 0; 947
    passed, 0 failed, 15 ignored, nothing rerun, at load averages of 6 to 17. The orchestrator read the staged diff
    for weakened tests: no assertion was removed, the two daemon tests that counted requests to the decision model now
    count the rating's apart from the classifier's, and no saved log changed (`fixture.rs`, the replay test's own
    reader, gained the tier and the rating). At landing it added the builder's unlisted choices to Open questions and
    the verifier's notes to Known limits, and corrected ARCHITECTURE's sentence on logs from before R5. Not verified
    on macOS.

- **R8. What needs the builder, and stop and pause, 2026-11-18.** Built by a subagent on branch
  `r8-needs-builder` from `main` at `5383351`. Its first two verifications failed, its third passed, and the
  orchestrator's run is at the end of this entry. The fold derives one list of what waits for the
  builder (`ProjectState::waiting`): held actions, merges the gate holds, the project lead's questions, budgets reached,
  agents stuck (nothing allowed or no effort in range, a task the daemon gave up, a project lead out of reminders), stops
  and pauses, each with its project, since when and what the builder can do. Nothing about the list is stored;
  the client makes it across projects from the states the events subscription already carries. The desktop app
  shows it as the sidebar's first row and a view of its own, and notifies the desktop once per item added while
  it is open (`notify-rust`); the terminal interface counts and marks it in its title line, opens it with
  Ctrl-W, and has `x100 waiting`, `pause`, `resume`, `stop`, `start-again`, `stop-everything` and `tasks`. A
  pause is stored, holds every turn and every job but a warm period's end, leaves a running turn to end, and on
  resume moves the deadlines it lived through. A stop is stored before the drivers it ends; it holds the agents
  of a task's branch, or an agent and its tasks' branches, the desk refuses their calls, their work stays in their
  worktrees and checkpoints, and the delegator is told. Stop everything pauses every project and ends every
  driver. Merges to review are today's merges the gate holds (`merge.main`, Medium); R7 adds its own source.
  - The builder subagent's run of the whole workspace at `b22aa8c`, browser and sandbox tests forced on: build
    exit 0; 892 passed, 0 failed, 15 ignored; clippy and fmt clean. Its first run, a commit earlier, failed
    three: the protocol's reference and the daemon's method list did not yet name the new methods, and the
    lab's Reflect now test missed its button by a pixel because the pause button made the tab bar taller; the
    button was made a tab's height. The screenshots were taken before that change.
  - The check, part by part. Each kind appears and leaves: `x100d/tests/waiting.rs`
    `each_kind_a_run_makes_is_in_the_list_across_projects_and_leaves_when_handled` (question, budget, stuck,
    held merge, held action, pause, across two projects as the client makes the list), with
    `x100-core/tests/waiting.rs` for every kind on a hand-built state, `x100-store/tests/stored_logs.rs`
    `logs_from_earlier_builds_list_what_waits_in_them` for saved logs, and R6a's `unanswered` saved log for a
    project lead out of reminders. A paused project starts no turn and resumes where it was: `x100d/tests/control.rs`
    `a_paused_project_starts_no_turn_holds_its_timers_and_resumes_where_it_was` (eleven fake hours with a wake,
    a repeating delegation and two wait deadlines pending, a builder's message, and a SIGKILL restart while
    paused; then each fires once and the deadlines moved). Stopping a task: `stopping_a_task_ends_its_drivers_
    keeps_its_work_and_tells_its_delegator` (a lead and two workers, one mid-turn with an uncommitted file),
    `a_stop_holds_across_a_daemon_killed_before_its_drivers_ended`, `a_stop_ends_a_driver_whose_command_ignores_
    sigterm`.
  - Mutations by the builder subagent, each restored after: leaving questions out of the list failed the
    waiting test ("timed out until alpha's question is listed"); letting a paused project's loop start turns
    failed the pause test ("no turn in a pause", 1 against 0); recording a stop without ending its drivers
    failed the stop test (the lead's driver still Warm); telling the delegator something other than the stop
    failed it at the delegator's item. `capture-e2e.sh --dry-run` on the private Xvfb, with the app's
    notifications on a bus of the run's own (`X100_APP_BUS`), exited 0.
  - The real window on a private Xvfb (`:93`), by `crates/x100-app/screenshots/capture-needs.sh`: `needs.png`
    (five kinds from three projects), `needs-stopped.png` (Gamma paused, its form stopped), `needs-notified.png`
    (three notifications shown by `xfce4-notifyd`, which the script's own D-Bus session activated on that
    display; the two items waiting before the app opened were not notified). On the machine's own session bus
    `org.freedesktop.Notifications` is activatable too; no test or capture sent anything there. Not verified on
    macOS: `notify-rust` builds there only in hosted CI.
  - Not built or not shown: no run produces a merge to review through R7's review; a stopped task is handed to
    someone else only by its delegator delegating the work anew; a harness process that itself ignores SIGTERM
    is the supervisor's escalation (`x100-harness`), not shown here; the per-connection order of requests means
    a stop waits behind a slow request on the same connection.
  - First verification, the verifier subagent's run at `86055f1`: FAIL on three must-fixes, with most of the
    check shown by tests its mutations broke. A harness the builder disallowed put `NothingAllowed` in every
    wait, so work only queued on a cool-off was listed as stuck and notified; both harnesses refusing their key
    left the project lead idle with the builder's message unread and nothing listed; and every capture script but
    `capture-needs.sh` started the app on the session bus it inherited, which can be the builder's own desktop.
    Its notes: a pause between a job's firing and its lookup panicked the job clock; untested rules (the project
    in front, a given-up task the builder answers, a stop committing nothing, the terminal's S and P); a second
    stop of held work recorded twice; a doc comment on the wrong function.
  - Round 2, by a second builder subagent on the same branch. What a wait for a driver comes to is one function,
    `DriverWait::of` in `x100-core`, which the orchestrator, the Budget tab's queue and the list ask; a wait is
    stuck only when no reason clears by itself and none is another item's. A refused key, no login or a missing
    program blocks the harness for every project (`DaemonEvent::HarnessBlocked`, router rule 3), listed once as
    the daemon's until the builder tries it again (`harnesses.try_again`) or gives a credential. A wait that ran
    out and drivers that failed three times running are listed while what reached the agent is unread; the
    project lead's ran-out wait is said in the chat, and the agent tries again whenever something could help. The job
    clock reads each job with the due list, and a pause that comes mid-pass holds the rest. Every capture script
    sources `screenshots/lib.sh`, which turns the app's desktop notifications off
    (`X100_DESKTOP_NOTIFICATIONS=off`), and a test fails on a script that starts the app without it. A stop of
    held work is refused; stopping the project lead says in the chat what that means. The terminal shows stopped tasks
    as stopped. Tests: `x100-core/tests/waiting.rs` (a table over every pair of reasons, wait ran out, drivers
    failed, the harness item, a given-up task the builder answers), `x100d/tests/needs_drivers.rs` (a cool-off
    and a window nearly spent with a harness disallowed, the round's end with one disallowed, a refused key on
    both harnesses through to the project lead reading the message, three crashes), `x100-jobs/tests/fake_clock.rs`,
    `x100-app/tests/screenshots.rs`, the project in front in `x100-app/tests/needs.rs`, P and S in
    `x100-tui/tests/needs.rs`, the branch head in `x100d/tests/control.rs`, the overlapping stop and the project lead's
    stop in `x100-orch`'s `control` tests, a missing program in `x100-harness/tests/fake_failures.rs` and
    `x100-orch`'s driver tests. Fixtures saved from `14176b5`. Nineteen mutations by the round-2 builder, each
    restored, each failed the test named for it. Its run of the whole workspace at `66951b8`, browser and sandbox
    tests forced on, no `CHROME`: build exit 0; 909 passed, 0 failed, 15 ignored; clippy and fmt clean.
    `capture-needs.sh` on its own Xvfb `:94` with a decoy session bus as the inherited one, watched by
    `dbus-monitor`: three notifications on the script's own bus, none on the decoy. `capture-e2e.sh --dry-run` on
    the same display exited 0, the app logging that its notifications were off. Not verified on macOS.
  - **Brought onto `main` with R2, by the rebasing subagent's run, 2026-11-18.** The branch was rebased from
    `5383351` onto `d9c0b12`, its 22 commits kept. Conflicts, each resolved by keeping both sides in the file's
    order: the project events, the fold's fields and match, the Log's wording, the app's task rows, the event
    samples (now 47 project events), `save-stored-log.sh`'s scenarios, the stored-log tests, the protocol's
    snapshot example, the round's doc comment, and this file, whose top keeps `main`'s words. Broken where no
    conflict showed and fixed: R2's signal wording had no words for R8's `Failure::Unusable`; R2's capacity test
    read `Incompatible::expected_start`, which R8 replaced, and now reads `DriverWait::of`; the router's table,
    its count and the invariants test still said six rules, and R2's text called the round rule 6 (now seven,
    the round rule 7); and R2's `capture-reflection.sh` started the app without sourcing `screenshots/lib.sh`,
    which R8's `screenshots.rs` test found in the whole-workspace run, so it now does and its captures notify
    no desktop (the script itself was not run). Where the two meet in behaviour, each with a test in `x100-orch/tests/reflection.rs` on
    the fake harness and the fake clock:
    - A paused project starts no reflection, by any trigger or by Reflect now, which is refused saying the
      project is paused (`a_paused_project_starts_no_reflection_and_its_schedule_reflects_once_after_the_resume`:
      the builder approves the held merge of the builder's task in the pause, the schedule falls due and a day
      passes, and no reflection, no turn and no firing of the job follow). The schedule's job is held and, being
      work rather than a deadline, is no longer moved by the resume: it fires once after it and the next is an
      interval later. A round's end, a stall or an acceptance that fell due in the pause starts none; its
      signals are given to the next reflection, here the schedule's.
    - A stopped reflection: stopping it, stopping the project lead and stop everything each end the project lead's driver
      mid-turn with the reflection still open; Reflect now is refused naming the stopped reflection and saying
      to start it again; starting it again, or resuming, has a new driver take it over and report it
      (`a_stopped_reflection_ends_its_driver_holds_the_next_and_carries_on_when_started_again`).
    - The list counts a reflection as no task, as R6a's reminders do: a project lead whose drivers failed three times
      on its only reflection is listed from the third failure on, with no moment it is not
      (`a_chief_holding_only_a_reflection_is_on_no_task_so_drivers_that_failed_are_listed_at_once`), a
      reflection given up is not listed as given up, since its failed report closes it in the same append and
      the item would come and go, and a project lead waiting in its only reflection is listed once its reminders ran
      out (`a_chief_waiting_in_its_only_reflection_is_listed_once_its_reminders_ran_out`).
    - R8's daemon tests (`control.rs`, `needs_drivers.rs`, `waiting.rs`) were run with a temporary line printed
      at every reflection's start, since removed: none of their projects started one, so none races a
      reflection's turn and none was changed. The same line printed in R2's orchestrator tests, so it worked.
    - Seven mutations, each restored, each failed its test: no pause check at all; the pause check for Reflect
      now only (the acceptance in the pause then started one); the resume moving the schedule's job; the
      stopped reflection's words; the drivers-failed rule on `current_task`; a given-up reflection listed; the
      unanswered rule on an idle project lead only.
    - Fixtures saved from `6ba25e8` with the script, the first set holding both R2's reflections and R8's
      pause, stop, start again and blocked harness; every fixture directory of both sides is untouched, and
      `stored_logs` passes with all of them.
    - The whole workspace at `914b507`, browser and sandbox tests forced on, no `CHROME`, another agent's build
      beside it at a load average of 9 to 13: build exit 0; 962 passed, 3 failed, 15 ignored; clippy and fmt
      clean. One failure was real, `capture-reflection.sh` above. The other two passed three times of three
      alone: `x100-harness/tests/codex_terminal.rs`
      `codex_in_a_terminal_reports_each_provider_error_as_the_right_failure` ("codex app-server did not open
      .../app.sock") and `x100d/tests/sandbox_real.rs` `a_claude_code_driver_is_contained_and_its_server_outlives_it`
      (line 178), both now in the flaky list. The run on the branch's last commit is in this subagent's report.
      Not verified on macOS.
  - Second verification, the verifier subagent's run at `debf5de`: FAIL on two must-fixes, with the whole workspace
    green (965 passed, 0 failed, 15 ignored). The app's list test failed 3 of about 12 runs alone, since the
    project in front could be the one the test had already paused; and moving `DriverWait::of`'s budget arm after
    capacity failed no test. Its notes: nothing tested that the app honours `X100_DESKTOP_NOTIFICATIONS=off`;
    the terminal's footer never named `t`; the chat named a harness by its id; one ARCHITECTURE sentence on the
    round's end was stale; and stop everything on the project lead's only reflection, a stop then a pause of a
    reflection, and a stall or a round's end scored in a pause had not been run.
  - **Round 3, brought onto `main` with R5, by the rebasing subagent's run, 2026-11-18.** Rebased from `d9c0b12`
    onto `9aa6e20`, its 28 commits kept; conflicts kept both sides (the fold's exports and fields, `Corrupt`, the
    snapshot example as JSON, the stored-log tests, the scenarios, the event samples, now 48 project events, and
    Open questions). Nothing failed to build where no conflict showed.
    - The verifier's must-fixes. The app's test puts the first project in front itself; with the third in front
      it fails exactly as the verifier saw ("the project is paused already"), so the reading is confirmed. Alone 40
      times, 40 passed. No other R8 test leans on the order of ids; the window opening on the lowest id is the
      app's choice since `9755b91`, the oldest project, and only ids made in one millisecond tie. A table in
      `x100-core/tests/waiting.rs` pins `DriverWait::of` by each arm alone and every pair both ways; swapping any
      two adjacent arms fails it, and `x100-orch`'s
      `work_out_of_its_leads_budget_whose_harness_is_also_cooling_off_is_told_to_its_parent` shows what the
      first swap costs the builder: the parent is no longer told.
    - The notes. `x100-app/tests/desktop_off.rs` starts a bus of its own with no service directories and
      `dbus-monitor` on it, and runs itself again on that bus alone: with the variable off nothing arrives, unset
      one notification does; making `desktop()` ignore the variable fails it. CI installs `dbus` and sets
      `X100_REQUIRE_SESSION_BUS` on Linux. The terminal's footer in the list starts with the selected item's
      keys (`x100-tui/tests/needs.rs`, at 80 columns). The chat names harnesses by name. ARCHITECTURE's sentence
      follows `DriverWait`. Three orchestrator tests in `x100-orch/tests/reflection.rs` run the states the
      verifier had not.
    - Where R8 meets R5, through the daemon in `x100d/tests/rating.rs`: a pause or a stop landing during the
      rating's wait used to start the project lead's turn anyway (a turn in the pause, or a driver the halt then
      ended); the loop now looks again after the rating, which is kept and asked once. A first message in a
      pause is rated on the resume. A project lead rated hard whose only top-tier harness is blocked waits for it and
      is told of it; a rated effort with no model of the tier lists the project lead until its range is widened.
    - Fixtures saved from `4698a4b`, the first set with both R5's ratings and R8's pause, stop and blocked
      harness; every earlier set untouched.
    - The whole workspace, browser, sandbox and session-bus tests forced on, no `CHROME`, at load averages of 4
      to 10. At `b48ed9f`: 993 passed, 1 failed, 15 ignored. The failure was the new
      `a_chief_rated_hard_whose_only_top_tier_harness_is_blocked_waits_for_it_and_is_told`, which read the
      client's copy between the wait and the chat's notice of the same append; it now waits for the notice, and
      passed 20 times of 20 alone. At `84472f9`: build, clippy and fmt exit 0; 994 passed, 0 failed, 15
      ignored. The first run on the rebase, with this subagent editing sources beside it, also failed the
      protocol's build-id test (sources changed under it) and R2's terminal reflection test (now in the flaky
      list). Mutations, each restored and each failing the test named for it, are in this subagent's report.
      Not verified on macOS.
  - **Third verification, by a fresh verifier's run on `139a564`: passed, with no must-fix.** Its four checks, with
    browser, sandbox and session-bus tests forced on, at load averages of 1 to 10: build, clippy and fmt exit 0. Its
    first whole-workspace run had 993 passed, 1 failed, 15 ignored: the failure was `x100d/tests/expose.rs`
    `at_every_decision_nothing_listens_until_the_builder_approves` at line 424, which is in the flaky list at that
    line and passed 3 times of 3 alone. Its second whole run: 994 passed, 0 failed, 15 ignored.
    - The second verification's must-fixes. The list test alone 40 times: no failure, and its fix removed no
      assertion. Every test file R8 added or changed, 5 times each alone: no failure. Swapping each adjacent pair of
      `DriverWait::of`'s arms failed the table test, and budget after capacity also failed the orchestrator's test of
      a parent being told.
    - The notes, each by a mutation that failed a test: `desktop()` ignoring the variable (1 notification against 0,
      with only the test's own call on its bus); the footer's keys emptied; harnesses named by id in the chat; the
      pause check and the stop filter in `evaluate` for the three states nobody had run.
    - Where R8 meets R5: making the loop never look again after a rating failed both the pause test ("no turn in a
      pause") and the stop test ("no driver while stopped"). It did not mutate the blocked top-tier harness or the
      effort no model offers, whose mutations are the third builder's.
    - The real window on its own Xvfb display: `capture-needs.sh` exited 0 with five items from three projects, a
      paused project with Resume, a stopped task with Start again, and three notifications on the script's own bus.
      `capture-e2e.sh --dry-run` exited 0.
    - Its notes, none a must-fix. Once the loop has chosen a driver to start, nothing looks at the pause again, so a
      pause that lands during a slow sandbox or harness start still begins that driver's first turn; it could not
      stage a slow start on the fake harness, and ARCHITECTURE leaves a turn already running to end. `lib.sh`'s
      private bus could let a notification service it starts draw on the caller's Wayland display. The change to CI
      (`dbus`, and the session-bus flag on Linux) has not run on hosted CI. What it did not run:
      `capture-reflection.sh`, a harness that ignores SIGTERM, the terminal interface by hand, macOS and any real
      provider. It read R8's Open questions only for the third builder's three choices.
  - **The orchestrator's run on `main` with R8 staged, 2026-11-18,** browser, sandbox and session-bus tests forced on,
    no `CHROME`, R3's verifier working in its own worktree beside it: one whole-workspace run. fmt, build and clippy
    exit 0; 994 passed, 0 failed, 15 ignored, nothing rerun, and the notifications-off test ran and did not skip. The
    orchestrator scanned the staged diff: no assertion removed from a test, no `#[ignore]` or `todo!` added, no saved
    log changed (`fixture.rs`, the replay test's own reader, gained a helper). At landing it made one change:
    `lib.sh`'s private bus now starts without the caller's Wayland display. It then ran `capture-needs.sh` on an Xvfb
    of its own with `WAYLAND_DISPLAY` set, as it is on this machine: exit 0, and the screenshot shows the three
    notifications drawn on that Xvfb. It did not show that they went to the Wayland display before the change. Not
    verified on macOS.
- **R6b. The Tasks tab as a living roadmap, 2026-11-18.** Built by a subagent on branch `r6b-tasks-roadmap` from
  `main` at `f26f3ed`, beside R3's builder. Its verification passed, and the orchestrator's run is at the end of
  this entry. The design is in `docs/ARCHITECTURE.md`, "The
  roadmap", and `docs/PRODUCT.md`, "Tasks" and "Files". What now works, by the builder's run:
  - `x100-client::roadmap` works out, for both interfaces, the rows of the tree from the fold and the builder's
    `Folding`, and a task's or a file's thread. The tab opens on what is in progress and planned; a task whose
    whole branch is finished is folded behind one control that says how many ("2 finished, folded away") and
    shows in place when opened; a finished task with a follow-up open under it stays in sight. Any branch
    collapses and keeps its roll-up and "N below need you". What waits for the builder is placed on its task.
    Test: `x100-client/tests/roadmap.rs`, on a log with every status, a finished branch that comes back with a
    follow-up, a thread in order, and a log from before the tree.
  - The app's Tasks tab draws it as a list of cached rows that lays out only what is in view; a click opens the
    task's thread in a panel beside the tree, with a box whose comment reaches the task's owner; Files opens a
    file's comments the same way. Tests: `x100-app/tests/roadmap.rs` through the daemon on the fake harness with
    `screenshots/roadmap.toml`: the tab shows the shop's work in progress and planned and none finished until
    Show; a branch collapses and opens; a task's thread, and a comment typed in its box that reaches Site, the
    story's owner, whose answer joins the thread; a file's comment delivered to the project lead; a thousand tasks five
    levels deep and a thread of 501 entries, with under 40 rows and under 60 entries laid out.
  - A recording's card draws its first frame, decoded alone by the app from the file it reads, under the GIF.
    `x100-app/tests/first_frame.rs`: the still is the first frame in GPUI's byte order, and on one of the
    README's recordings (138 frames) the first frame took 90 ms and every frame 3.7 s in a debug build.
  - The terminal interface: the same rows, two lines a task, `f`, Space, ←, →, Enter, `c` and Esc, listed in
    the footer, the tab's key line and `x100 help`. `x100-tui/tests/roadmap.rs` at 80 columns: the same fold,
    collapse, thread and comment reaching Site, a file's comment, and five levels deep with the status on the
    line.
  - The roll-up counts a task closed with an accepted failed report as finished and failed, not done
    (`Rollup.finished_below` and `failed_below` replace `done_below`; `x100-core/tests/tree.rs`).
  - The two guards R6a left without a test now have one each: `x100-orch/src/tools/tests/tree.rs`
    `a_workers_step_under_a_task_below_its_own_work_is_refused`, and `x100-orch/tests/unanswered.rs`
    `a_reminded_chief_is_never_idle_while_its_reminder_waits`. Without `!woken` the project lead went idle with a
    reminder waiting and was woken again; every other test passed.
  - R8's stop and start-again sit on the rows: a task in progress has Stop, one its own stop holds says Stopped
    with Start again and "Needs you", and a task held by a stop above it says Stopped with no button. `S` in the
    terminal interface acts on the selected row as before.
  - The builder's whole-workspace run on `36e49da`, browser, sandbox and session-bus tests forced on, no `CHROME`,
    R3's builder working beside it: build, clippy and fmt exit 0; 1016 passed, 0 failed, 15 ignored.
  - No stored shape changed, so no fixture was saved. Logs from before the tree show their tasks at the top.
  - Mutations, each restored after: showing finished work always (the client's, the app's and the
    terminal's tests of the fold failed), ignoring a collapse (each interface's collapse test failed), leaving
    recordings out of a thread (the client's thread test failed), the app's and the terminal's comment box
    sending nothing (each comment test failed, waiting for Site's answer), the first frame not drawn (the card
    test failed), and a failed task counted as done in the roll-up (the core test failed).
  - `capture-roadmap.sh` on a private Xvfb: exit 0, seven shots in `crates/x100-app/screenshots/`: `roadmap.png`
    (seven tasks in progress and planned, "2 finished, folded away"), `roadmap-finished.png` (the two in place),
    `roadmap-collapsed.png` (the epic with its roll-up and Needs you), `roadmap-thread.png` (the builder's comment
    and Site's answer), `thread-first-frame.png` (the recording's first frame 0.6 s after opening the thread),
    `thread-recording.png` and `files-comments.png`. `capture-e2e.sh --dry-run` on the same display: exit 0; its
    Tasks tab shows "5 finished, folded away" and nothing in progress.
  - Not verified on macOS.
  - **Verification, by a fresh verifier's run on `b6084ef`: passed, with no must-fix.** Its four checks, with browser,
    sandbox and session-bus tests forced on, at load averages of 7 to 38 with R3's builder beside it: build, clippy
    and fmt exit 0; 1016 passed, 0 failed, 15 ignored, nothing rerun.
    - Its own mutations, each failing a test: finished work always shown (4 of the client's 6 tests); a finished
      branch folded with a descendant still open (3); the count of finished work off by one (3); a collapse ignored;
      an accepted failed task not counted as failed; and each of R6a's two guards removed. Outside tests, `x100-core`
      and `x100-orch` changed only in the roll-up. No stored shape changed.
    - The real window on its own Xvfb display: `capture-roadmap.sh` exited 0, and it looked at all seven shots: the
      tab opening on seven rows with "2 finished, folded away"; the two shown in place; a collapsed epic keeping "2 of
      6 done, 1 failed", "Needs you" and Stop; a thread with the ask, a report, the builder's comment and the agent's
      quoted answer; a recording's first frame; a file's comments. Its judgement of the look: the app's own, readable,
      nothing overlapping. With the thread open the tree narrows and long titles clip. `capture-e2e.sh --dry-run`
      exited 0, and a finished project's tab is empty but for "5 finished, folded away" and Show.
    - The terminal interface by hand, in a pty at 80 and 140 columns against a daemon of its own: the tree, `f`, Space
      and the arrows, a comment on a finished story that reached its owner and was answered in the thread, a comment
      on the epic that woke the project lead, and R8's `S` stopping and starting a task again from its row. The first frame's
      timing by its test: 93 ms against 3.7 s for all 138 frames.
    - What it did not run: a comment from the app's panel on a task in progress, an epic and a planned task nobody
      holds (it drove those in the terminal for a finished story and an epic only); a comment the daemon refuses; a
      very long comment or one with markdown; a thread of 500 entries by eye; a corrupt, empty or huge GIF (by its
      reading the still's decoder returns nothing and cannot panic); the burst of 1,500 events against `main`; the
      figures the size test prints; a restart of the app to see folding forgotten; macOS.
  - **The orchestrator's run on `main` with R6b staged, 2026-11-18,** browser, sandbox and session-bus tests forced
    on, no `CHROME`, R3's verifier working in its own worktree beside it: five whole-workspace runs, since each of the
    first four had a failure in a test R6b does not touch; fmt, build and clippy exit 0 in all five. First: 1014
    passed, 2 failed, 15 ignored, at a load average near 10: `x100-app/tests/evidence.rs`
    `a_recorded_page_shows_in_files_as_evidence_of_its_task` ("the builder's task is done: Timeout", in the flaky
    list; 3 of 3 alone after) and `x100d/tests/signals.rs`
    `a_flat_climb_with_a_work_sent_back_reflects_on_its_stall_by_itself` ("the climb stops at round 4"; then 1 failure
    in 3 runs alone, and none in 40 runs four at a time, 20 on this tree and 20 on the tree without R6b). Second: 1015
    passed, 1 failed: `x100d/tests/sandbox.rs` `every_driver_runs_contained_in_its_agents_sandbox` ("the task is done:
    Timeout" at line 355). Run alone, one at a time, on a quiet machine, that test failed 5 of 15 runs on the tree
    without R6b and 1 of 15 with it, so it fails on `main` as R8 left it. Third: 1015 passed, 1 failed:
    `x100d/tests/sandbox_real.rs` `a_codex_driver_is_contained_and_its_server_outlives_it` ("Address already in use",
    in the flaky list). Fourth: 1015 passed, 1 failed, the sandbox test again. Fifth: 1016 passed, 0 failed, 15
    ignored, at load averages of 5 to 22 with a subagent tracing the sandbox and climb failures beside it. The
    orchestrator scanned the staged diff: no assertion removed from a test file, no `#[ignore]` or `todo!` added, and
    nothing outside the app, the terminal interface, the client, the roll-up and the two test files in `x100-orch`. It
    looked at the committed thread screenshot itself. Not verified on macOS.

- **R3. The project lead reshapes the team itself where allowed, 2026-11-18.** Built by a subagent on branch
  `r3-chief-reshapes-team` on `main` at `9aa6e20`. Its first two verifications failed, its third passed, and
  the orchestrator's run is at the end of this entry. The design is in `docs/ARCHITECTURE.md`
  "The project lead reshapes the team" and `docs/PRODUCT.md` "Team", "Settings" and "Automatic reflection". What now
  works, by the builder's run:
  - A project setting, "The project lead reshapes the team" (`ReflectionSettings::reshape_team`, off by default and for
    every stored project), set only by the builder: the log refuses it from an agent. With it on, the project lead's
    team change from an open reflection that cites a signal that reflection was given is allowed by the gate's
    row `tool.team_change.chief`, once per reflection, when its new budgets come from money no lead holds or
    spent; anything else is held as before, with why. A change is one `TeamChanged` event that records each
    step and what it replaced, with the signals and telemetry. `TeamChange::Charter` is new.
  - The Check, through the daemon on the fake harness (`x100d/tests/reshape.rs`): with the setting on, round 3
    of a flat climb stalls, the stall's reflection adds a Research lead with no held action, the change cites
    the stall's signal and is recorded in round 4, and round 4's work, under round 4's task, goes to Research,
    which finishes it. Killed and started again, the change is in the log once; the builder then reverts it
    through `team.revert` and only Tech is left; a second revert is refused. With the setting off the same
    proposal is held, survives a kill and restart, and Approve gives the same leads, applied once.
  - Each kind applied and reverted (`x100-orch/src/tools/tests/reshape.rs`), the live team compared whole:
    add a lead, fold one into another, promote a worker, retire one, rewrite a charter. A charter rewritten
    twice reverts latest first; a lead added is retired with the idle worker it took on, and not while that
    worker is at work; a fold whose worker moved since is refused; the first team is not reverted; a step
    that misstates what it replaced does not fold; one proposal changes the team once at most; the limits
    refuse a lead over the budget, retiring an agent at work, a fold into the project lead and a rewrite of the
    project lead's charter with the setting on. With the setting and "trial before commit" on, a skill edit still
    goes on trial.
  - The gate (`x100-gate/tests/reshape.rs`): the project lead's own change waits only at "Every decision"; with the
    setting off it is held at every level; outside a reflection, citing nothing, recycling a retired lead's
    budget, or a second in one reflection, it is held and says why.
  - Saved logs: every earlier fixture replays, and a new test shows each derives its team's history, every lead
    in a change and the first one the formed team. Fixtures from this build at `be16546`, with `reshape` and
    `approved`.
  - The app (`x100-app/tests/team_history.rs`) shows the history newest first with the signal behind the
    project lead's change and sends `team.revert` on Revert; the terminal interface (`x100-tui/tests/reshape.rs`), on
    a daemon, turns the setting on in Settings, shows the project lead's change with the stall's signal under the Team
    tab and reverts it with `x`.
  - Mutations, each restored: the gate never allowing the project lead's change failed the setting-on daemon test;
    ignoring the setting failed the gate's and the setting-off daemon test; a retirement undone by another
    retirement failed two revert tests; a move undone the same way failed the kinds test; the setting skipping
    trials failed the lab test; the fold taking a second application of one proposal failed its test.
  - The real window on a private Xvfb display, by `crates/x100-app/screenshots/capture-reshape.sh`:
    `reshape-settings.png` (the switch on), `reshape-history.png` (Team, History: "The project lead, by the project's
    setting · round 4", "Added Research as a lead", its telemetry and "Signal #401 score stalled, strong", the
    first team with why it is not reverted) and `reshape-reverted.png` (the revert at the top, the change
    marked "Reverted at #1174").
  - The builder's whole-workspace run at `dcf146a`, browser and sandbox tests forced on, at load averages of 3 to
    7: build exit 0; 968 passed, 0 failed, 15 ignored; clippy and fmt clean. The run before it, at `87f9cb8`,
    had one failure, `x100d/tests/protocol.rs` listing the daemon's real methods without `team.revert`, which
    `dcf146a` adds.
  - Not verified on macOS.
  - First verification, by a fresh verifier's run on `1466607`: failed on one must-fix. The gate tested a cited
    event by range, not by membership in the reflection's signals, so zero, the setting's own event and the
    reflection's own event let the project lead's change through with a "signal" that was none. Notes: nothing capped
    a change's size (500 leads at a millionth of a dollar each were allowed in one proposal); the gate's
    decision rested on the reason's words; nothing tested that the reflection must be open; lenient parsing of
    cited events sat on the stored `Proposal`; no test showed a rewritten charter reaching the agent; after a
    chain of reverts the refusal named a revert that was itself undone; the daemon's tests compared only the
    leads; the capture's climb failed round 10, which showed in the screenshots; the docs did not say what a
    held change does when the setting is turned on. The verifier's four workspace checks passed but for the
    three known flaky tests of the app's terminal view, which passed alone.
  - Round 2, by the round's builder (a subagent), not yet verified. What changed, by the builder's run:
    - The gate holds the project lead's change unless every cited number is the event of a signal the open reflection
      was given and at least one is cited; one bad number among good ones holds it whole, naming the number
      (`x100-gate/tests/reshape.rs`: zero, a number past the log, the setting's event inside the window, the
      reflection's own event, a signal an earlier reflection was given, each alone and among good ones), and
      through the daemon (`x100d/tests/reshape.rs`: with the stall's reflection open, citing the stall and
      round 1's rise is held naming the rise's event, and the stall alone is applied). A non-signal never
      reaches the record: the planner refuses any cited event that made no signal before the gate is asked,
      and the gate is the only way a change becomes the project lead's, so no fold check was added.
    - Bounds, each **proposed** in ARCHITECTURE with its number: at most 3 changes in one proposal the project lead
      applies itself, at most 6 leads reached by its changes, at least a dollar for a lead it adds or promotes,
      never no lead where there was one; past any, the change is held for the builder with why. A charter a
      team change writes is at most 2,000 characters, for the project lead's change and an approved one alike;
      `form_team` has no such limit. Ten stalled rounds with a project lead adding a lead at every stall's reflection
      (`x100-orch/tests/reshape.rs`) end with six leads holding $21; the fourth proposal is held, and the team
      at each round's opening, folded from the log, has 0, 3, 3, 3, 4, 4, 5, 5, 6 and 6 leads.
    - The project lead's own change has its own kind, `ActionKind::TeamChangeByChief`; `gate::holds` reads the kind,
      and the match on the reason's words is gone. A test closes the reflection and shows a later change held.
    - `Proposal.signals` reads numbers only, as on `main`; `ToolCall::from_model` reads `"123"` and `"#123"` as
      numbers where a model's call comes in, over MCP and in the fake harness, with the same refusal for text
      that is no number.
    - A rewritten charter reaches the agent: a start pack test, and through the orchestrator an idle lead whose
      charter was rewritten twice is woken with work and its start pack gives the second charter only.
    - A change reverted already names the last revert of its chain as the one to revert, in the refusal and
      the history; the daemon's test reverts three times through `team.revert` and reads both back.
    - The daemon's two tests of the Check compare the whole live team, workers included, at the moment
      Research finishes round 4's work: with the setting off, round 4 now waits for Approve and then gives
      Research the same work, so both settings give the same team.
    - Through the orchestrator's revert, which `team.revert` calls: each refusal with its reason (an agent at
      work, a worker moved since, a charter rewritten since, budgets that would not fit, reverted already, the
      first team), and a lead whose report waits for review is idle, so the revert retires it and its worker;
      the report waits, and the project lead's acceptance merges its branch and the work reaches main.
    - The climb's script reads Tech's id from the start pack when the project lead's driver is new, so a driver
      started after a restart or a handoff carries on; the captured climb runs past round 13 with no failure
      and the three screenshots are new. Lifting the fake harness's limit would mean keeping saved names per
      agent outside the driver process, in the harness's own files; nothing stored would change. Not done.
    - Fixtures from this build at `2d1e6ab`, every scenario, with `reshape` holding the new kind; `be16546` is
      untouched and still replays.
    - The round's builder's whole-workspace run at `694ded9`, browser and sandbox tests forced on, at load
      averages of 5 to 14: build exit 0; 977 passed, 0 failed, 15 ignored; clippy and fmt clean. The run before
      it, at `5820ca6`, had one failure: the ten-round test compared a log and a state read at different moments
      of a climb that runs on; `694ded9` reads the team from one read of the log.
    - Not verified on macOS.
  - Second verification, by a fresh verifier's run on `85158ac`: failed on one must-fix. The setting-off test of
    the Check failed in the verifier's whole-workspace run and in 2 of 6 runs alone at load averages of 6 to 8:
    the test killed the daemon as soon as the change was held, before the project lead's turn reported and waited, so
    the next driver played the turn again, proposed a second time, and waited on that copy while the test
    approved the first. It found holding: the first verification's must-fix (every probe of a cited number
    held, naming it), each bound by its own gate probes, the action kind deciding the hold, the lenient parse
    only at the model's boundary, every revert refusal through the orchestrator, the saved logs replaying, and
    the capture. Its notes: the fold was no second check on the project lead's signals; three bounds had no test that
    failed without them; cited signals were stored as given, 20,000 copies of one included; no revert refusal
    but "reverted already" went over `team.revert`; a restart in the middle of the project lead's turn leaves two held
    copies of one proposal; and three of round 2's choices were missing from the owner's list.
  - Round 3, brought onto `main` with R8, by the round's builder (a subagent). What changed,
    by the builder's run:
    - The setting-off test of the Check kills the daemon once the project lead's turn has ended on its wait for the
      decision (its driver warm), and asserts the proposal is held once before and after the restart. The
      verifier's reading was reproduced first: alone beside four copies of itself, it failed once in three runs
      at load 4, the second driver's copy held while the first was approved. With the fix, 40 runs alone beside
      four copies at load averages of 3 to 12 passed, and 40 more after the rebase at load averages of 8 to 18;
      with the warm check removed, 2 of 2 failed. Every other R3 test that restarts a daemon or approves a held
      change after a wait, and the two new ones of the stop and the pause, passed 10 of 10 under the same load.
    - A restart in the middle of the project lead's turn plays the turn again, as a turn cut off by a restart has been
      since M12: on `main`'s code a held `schedule` was held twice the same way. Approving both copies of a team
      change added two Research leads; a new lead's role must now be one no live lead has, checked by the plan,
      which runs again on approval, so the second approval is refused with why
      (`x100d/tests/reshape.rs`). With the setting on the second copy is refused by the plan before the gate.
    - The fold refuses a change credited to the project lead that cites no signal or an event that made none
      (`Corrupt::NotSignals`); every saved log still replays.
    - Tests for three bounds that held untested: a signal made during the reflection, a swap on a team over six
      leads, and a change past a bound approved by the builder and recorded as approved.
    - A cited signal is stored once, in the order first cited, and the project lead's own change citing more than 10
      distinct signals is held (`CHIEF_SIGNALS`, **proposed**).
    - Through `team.revert`, reverting the first team is refused and the client reads why.
    - Rebased onto `main` at `f26f3ed`. Where R3 meets R8: a paused project applies no team change (the gate
      holds the project lead's change with "the project is paused", it is listed with why, stays held on resume, and
      approval applies it); the builder's revert in a pause starts no turn and reaches the project lead on resume; an
      agent a stop holds is at work for a team change and a revert; a change the project lead applied is in no list;
      a retired agent brought back by a revert is not listed for drivers that failed before; the capture
      sources `lib.sh`. Fixtures from this build at `e122e1e`, every scenario of both milestones.
    - The round's builder's whole-workspace run at `a1cfc3f`, browser, sandbox and session-bus tests forced on,
      at load averages of 8 to 35: build exit 0; 1033 passed, 0 failed, 15 ignored, nothing rerun; clippy and
      fmt clean. The capture ran on a private Xvfb display and its three screenshots are new.
    - Not verified on macOS.
  - **Third verification, by a fresh verifier's run on `c0167ca`: passed, with no must-fix.** Its four checks, with
    browser, sandbox and session-bus tests forced on, at load averages of 5 to 35 with another verifier beside it:
    build, clippy and fmt exit 0; 1032 passed, 1 failed, 15 ignored. The failure was `x100-tui/tests/reflection.rs`
    `each_trigger_and_each_schedule_is_set_from_settings_and_held_by_the_daemon` at line 19, the test's own read of
    the project straight after creating it, which is in the flaky list and which R3 does not touch; it then passed 3
    of 3 alone and 15 of 15 under load.
    - The second verification's must-fix: the setting-off test of the Check, alone 20 times with three copies of
      itself beside it at loads of 8 to 12, did not fail, and its fix added two assertions and removed none. Every
      test file R3 added or changed, 5 times each under the same load: no failure.
    - By its own mutations, each failing a test: the one-role rule off (both tests of a change held twice by a
      restart); the fold's check of a project lead's signals removed; a signal made during the reflection counted; growth
      allowed on a team over six leads; the bound on cited signals and their de-duplication; an approved change
      credited to the project lead; the pause condition taken out of the gate; the stop check on a fold's workers and on a
      revert's demotion; the clearing of driver failures at retirement. With the one-role rule on, a second copy of a
      retire, a fold, a charter and a promote is each refused by the plan with a reason.
    - The real window on its own Xvfb display: `capture-reshape.sh` exited 0, with the setting on, the project lead's change
      in the history with its round and its signal in words, the revert, "Needs you" at 0 and no failed round.
      `capture-e2e.sh --dry-run` exited 0.
    - Its notes, none a must-fix. The one-role rule compares roles exactly, so "Product" and "product" are two roles:
      the replay after a restart sends the same text, so the fault it fixes is closed, and a project lead that respells a
      role is not stopped by it. A held change the builder approves while the project is paused is applied in the
      pause, which is what the docs say of the builder's own acts. When a second approval is refused by the plan, the
      decide call answers OK and the Log shows only "(refused)" on the reflection's line, as for any approved call
      that fails when run. What it did not run: a pixel comparison of the screenshots, `x100 waiting` itself, the
      terminal interface by hand, its own test of a multi-step change's list, R2's pause check turned off, macOS and
      any real provider.
  - **The orchestrator's run on `main` with R3 staged on R6b, 2026-11-18.** R6b landed while R3 was with its verifier.
    The two changed seven files in common (the client's exports, three files of the terminal interface's keys, and
    three documents), which git merged without a conflict; the keys do not meet, R3's `x` in the Team tab beside R6b's
    in Tasks. Browser, sandbox and session-bus tests forced on, no `CHROME`: three whole-workspace runs, since each of
    the first two had one failure in a test R3 does not touch; fmt, build and clippy exit 0 in all three. First, at
    load averages of 8 to 17 with a subagent tracing other tests beside it: 1054 passed, 1 failed, 15 ignored, the
    failure being `x100-app/tests/evidence.rs` `a_recorded_page_shows_in_files_as_evidence_of_its_task` ("the
    builder's task is done: Timeout", in the flaky list; 3 of 3 alone after). Second, with nothing else running: 1054
    passed, 1 failed, the failure being `x100-preview/tests/helper.rs`
    `the_helper_hears_commands_answers_and_stops_when_dropped`, which could not start the stand-in program it had just
    written ("Text file busy", line 71; 6 of 6 alone after). Third, with nothing else running: 1055 passed, 0 failed,
    15 ignored. The orchestrator scanned the staged diff: no assertion removed from a test file, no `#[ignore]` or
    `todo!` added, no saved log changed. Not verified on macOS.

- **R7. Review before merge, 2026-11-18.** Built by a subagent on branch `r7-review-before-merge` on `main` at
  `ebc0e4b`, in four rounds, with four verifications; the last passed, and the orchestrator's run is at the
  end of this entry. The design is in `docs/ARCHITECTURE.md` "Review before merge" and `docs/PRODUCT.md` "Tasks" and
  "Settings". What now works, by the builder's run:
  - A merge is made ready off to the side (`MergePrepared`, always a merge commit) and landed by a fast-forward to
    exactly that commit. One rule says which merges wait: `Settings.review.merges`, the builder's alone, which
    follows "Ask me about" until chosen; a table test holds each value against each kind of merge.
  - A check command, the builder's alone, runs before every merge into main in a sandbox of its own on the files
    the merge would land (`Checked`, in the task's thread). A failing one sends the task back with the end of its
    output; one that runs past its limit or cannot start is listed for the builder, with Check again.
  - `merges.diff` pages a merge's diff from the repository; `comments.post` with `at` comments on a line, which
    reaches the agent the branches' history says wrote it; `merges.send_back` reopens the tasks that wrote the
    commented lines (`TaskEvent::Reopened`) so the change comes up the tree as a new merge.
  - The app reviews a merge from a task's thread or the list of what needs you (`review.rs`), and Settings has a
    "Review before merge" section; the terminal interface does the same with keys.
  - A report waits for the work its reporter accepted; a merge is not started in a pause; a daemon stopped mid-merge
    lands it once.
  - Tests: `x100-orch/tests/merge_review.rs` (10), `x100d/tests/review.rs` (2, through the daemon, in sandboxes),
    `x100-tui/tests/review.rs`, `x100-gate/tests/table.rs` `the_review_setting_says_which_merges_wait`,
    `x100-store/tests/stored_logs.rs` `logs_from_builds_before_r7_merge_as_they_did_and_r7s_hold_its_review`.
    The real window on a private Xvfb display: `capture-review.sh`, five screenshots `review-*.png`.
  - Changed outside the milestone's crates, for the struct literals a new field needs: the tests of `x100-jobs`
    and `x100-router`, and `x100d` (its protocol handlers and tests).
  - Mutations, each failing its test and then restored: the gate never holding a merge
    (`a_held_merge_shows_its_diff_and_lands_on_approve_and_not_before` times out waiting for the hold); a line
    comment sent to the task's owner instead of the line's writer, and Send back reopening nothing
    (`a_line_comment_reaches_the_worker_and_its_next_report_carries_the_change`); a failing check told without its
    output (the orchestrator's and the daemon's `a_failing_check_stops_the_merge_and_the_chief_is_told_why`), and a
    failing exit read as a pass (the orchestrator's).
  - The builder's whole-workspace runs on `8b239d8`'s parent and on `8b239d8`, browser, sandbox and session-bus
    tests forced on, no `CHROME`, at load averages of 9 to 16 with other agents' builds beside it: build, clippy and
    fmt exit 0. First run: 1071 passed, 3 failed, 15 ignored; the failures were `x100d/tests/protocol.rs`
    `every_method_is_real_and_listed_here`, which did not list R7's methods and was fixed in `8b239d8`, and two in
    the flaky list: `x100-tui/tests/reflection.rs` line 19 (3 of 3 alone after) and `x100d/tests/expose.rs` line 424
    (7 of 8 alone after). Second run, on `8b239d8`: 1073 passed, 1 failed, 15 ignored, the failure being the same
    `x100-tui/tests/reflection.rs` line 19, the test's read of the project before the client holds it, which R7
    does not touch; alone after, 2 of 3 passed.
  - Not verified on macOS.
  - **Round 2, by the round's builder (a subagent),** sent back by the orchestrator before any verification,
    since round 1's check command gated only merges into main where the plan says any merge. Rebased onto `main` at `7e8a8da`, which
    holds the fix to how a turn that waited is judged and the release of a sandbox's port mappings. A check's
    sandbox asks for no endpoint and maps no port, so it holds no `Mapping`; no R7 test writes a program file to
    run; the daemon test that reads the client's copy straight after posting a line comment now waits for
    `caught_up`. What now works:
    - The check gates every merge, as the plan says, unless the builder chooses "into main only" beside the
      command (`CheckCommand.gates`, default every merge). At every level a failing check sends the task back to
      its assignee with the end of the output, so a worker whose merge into its lead's branch fails is told why;
      the agent that accepted it is told the work did not reach its branch (`InboxItem::NotMerged`).
    - An agent waits on a merge into its branch with `wait` on `merge` (`WaitOn::Merge`), which ends when the merge
      lands or goes back; its report stays refused, naming the wait, until then.
    - A pass is reused at every level for the same tree. Merges into one branch are checked in turn, each on what
      the one before landed; checks into different branches run two at a time on the machine, each only while
      the machine has the room a driver needs. A check that holds a merge says since when on its task.
    - The writer of a line is found through every merge of the tasks below, so a line from before a Send back
      still reaches its writer. A removed line can be commented on (`LineRef.removed`, `Line.removed`), and the
      comment reaches the agent whose task removed it.
    - A check that runs past its limit keeps what it printed, shown in the thread and in the list's item.
    - The chat's report card, in the app and the terminal interface, says Reported and what the merge waits on,
      Sent back, or Done once merged.
    - Tests, new: in `x100-orch/tests/merge_review.rs`,
      `a_check_on_every_merge_tells_the_worker_why_and_its_lead_waits_for_the_work`,
      `checks_of_merges_into_different_branches_run_side_by_side`,
      `checks_of_merges_into_the_same_branch_run_one_after_another_on_what_landed`,
      `a_line_reaches_its_writer_through_any_of_its_tasks_merges` and
      `a_comment_on_a_removed_line_reaches_the_agent_whose_task_removed_it`, and the timed-out output asserted in
      `a_check_that_times_out_or_cannot_start_is_the_builders_and_runs_again_on_request`; through the daemon,
      `x100d/tests/review.rs` `a_failing_check_on_a_workers_merge_tells_the_worker_why`; in the terminal
      interface, the chat's cards in `x100-tui/tests/review.rs`; the table of which merges the check gates in
      `x100-core` `review::tests`. The first round's tests that meant the check into main now set main alone.
    - Mutations, each failing its test and then restored, by the round's builder: every merge read as main alone
      and no `NotMerged` told (each fails the every-merge test); a wait on a merge refused as already over (the
      same test times out, the lead nudged); no lane per branch (the same-branch test: two runs on one merge);
      one check at a time (the side-by-side test); only a task's last merge walked (the second-merge test);
      a timed-out run's output dropped (the time-out test); a removed line read at the merge rather than before it
      (the removed-line test); the card Done while held (the terminal interface's review test).
    - The real window on a private Xvfb display (`capture-review.sh`): `review-timeout.png`,
      `review-settings.png`, `review-card.png`, `review-needs.png`, `review-diff.png`, `review-removed.png`,
      `review-comment.png`, `review-again.png`, `review-done.png`. Fixtures from this build in
      `crates/x100-store/tests/stored_logs/62255a0/`, with a new scenario `check-every`.
    - The round's builder's runs on `c313fdd`, browser, sandbox and session-bus tests forced on, no `CHROME`:
      `cargo test --workspace` 1084 passed, 0 failed, 15 ignored, first run; build, clippy and fmt exit 0.
      Not verified on macOS.
  - **First verification, by a fresh verifier's run on `f211ea8`: failed on one must-fix.** Approve could land a
    change nobody reviewed: with a merge held, the target moved (a commit on main, or another held merge approved
    first), and Approve made the merge again on the moved target and landed it at once, with the old approval
    attached and no second hold. The verifier showed it with a temporary test that committed `other.txt` on main
    while the merge was held: main ended at a merge commit that was neither the one reviewed nor the moved head.
    Its notes: a check command that exits 126 or 127 is read as "could not run", so a real suite that exits 127 is
    labelled wrongly, though the merge does not land either way; `stored_logs` took 500 seconds under load. Its
    runs: the four checks on `f211ea8` exit 0 at load averages of 9 to 29; three mutations (the gate never
    holding, the check covering no merge, the writer walk taking only the last merge) each failed their tests;
    the check's sandbox, probed through the daemon test, saw no canary, credential path or network. Not reached:
    the diff's limits, the gate table's mutations, the old-log replay and serde-default removals, Send back's
    reopening, the writer walk beyond one mutation, removed lines, the reuse count, every landing and restart
    path, a stale pass after a command change, the ten-worker run, waiting on a merge, the daemon killed at each
    step, the chat's card in the terminal interface, the real window, the terminal interface by hand, the
    `PROTOCOL.md` check, and other milestones beyond the whole run.
  - **The owner's decision of 2026-11-18.** "lets go with main only": a check command gates the merge into main
    unless the builder chooses every merge (`CheckGates`'s default is now `Main`). A command stored without
    `gates`, as the first round wrote, reads as into main only, which is what that build meant, so the caveat on
    its fixtures in Known limits went; the second round's fixtures store `gates` in both its scenarios. The
    costs of each choice are a table in ARCHITECTURE's "Review before merge".
  - **Round 3, by the round's builder (a subagent).** On `main` at `7e8a8da`. What now works:
    - An approval is of the change the builder read. Approve records with it the candidate shown, the target it
      was made on and its change (`MergeApproved`, `Approval`, `ChangeId`); the fold lets an approved merge land
      only as the candidate its approval speaks for (`TaskRecord.approved`) and stops at `MergeStage::Remade`
      for any other. Made again on a moved target, a merge carrying the same patch, line offsets ignored and
      nothing else, lands on the approval given after its check runs on the new tree, and its thread and the Log
      say how many commits main had moved (`MergeRemade`, `Said::Remade`); one carrying another change, or one
      an earlier build approved without recording a change, spends the approval and is held again: listed again,
      its review showing the new diff and why, the chat's card "Reported · waits for your review again: main
      moved".
    - The same hole elsewhere, each checked: a merge held by "Ask me about" is approved the same way; a pass is
      tied to a tree, and the merge made again is checked on its own (`the_check_runs_on_the_tree_the_merge_would_make`
      now asserts the approval carried over and the second run's tree differs); Send back acts on the merge held
      now, which is the one shown, since a held merge is never made again while held; a comment anchored to an
      earlier candidate shows "of an earlier version", as after a Send back; Approve pressed twice is refused;
      two held merges into one branch approved in either order land one on the other; a daemon killed between
      the merge made again and its new hold holds it on the next start.
    - A check command that exits 126 or 127 says what is known: "exited 127: the command was not found, or the
      command itself exited 127", with its last line, in the list's item and the thread.
    - The owner's decision of 2026-11-18 is built (above), with the terminal interface's review test and the
      capture choosing every merge, which their scenario's lead needs.
    - Tests, new: in `x100-orch/tests/merge_review.rs`,
      `an_approved_merge_made_again_with_another_change_is_held_again_and_lands_once_approved`,
      `an_approved_merge_made_again_with_the_same_change_lands_once_and_says_main_moved`,
      `two_held_merges_into_one_branch_approved_site_first_land_one_on_the_other` and its `copy_first` twin,
      `a_daemon_stopped_between_the_merge_made_again_and_its_new_hold_holds_it_on_the_next_start` and
      `an_approval_an_earlier_build_recorded_without_its_change_is_asked_for_again`; through the daemon,
      `x100d/tests/review.rs`
      `an_approved_merge_made_again_on_a_moved_main_with_another_change_waits_for_review_again`; the change's
      edges in `x100-store/tests/git.rs` `a_merge_made_again_carries_the_same_change_only_when_its_patch_is_the_same`;
      in the terminal interface, main moved under the merge, with the review, the card and the list saying so.
      The two crash tests that wrote Approve into the log now write it as Approve does, with its change.
    - Mutations, each failing its tests and then restored, by the round's builder: the approval carried to any
      candidate made again (seven orchestrator tests fail, the verifier's case among them, and the daemon test);
      the change's identity always the same (the store test, the orchestrator's other-change and killed-daemon
      tests, the daemon test); `index` lines kept in the identity (the store test's lines-far-above case); the
      check's default back to every merge (the gates table test, and `a_passing_check_lets_the_merge_through`
      times out).
    - Each R7 test file run five times alone (`merge_review`, `x100d` `review`, `x100-tui` `review`,
      `x100-gate` `table`, `x100-core` `review::`, `x100-store` `git`): 30 of 30 passed.
    - The real window on a private Xvfb display (`capture-review.sh`), every shot looked at: the new
      `review-moved.png` (the review saying it waits again because main moved 1 commit, the chat's card saying so,
      and the diff without the stylesheet main now has), and `review-settings.png` with every merge chosen beside
      the default's words; the others retaken. Fixtures from this build in
      `crates/x100-store/tests/stored_logs/e8691be/`, with a new scenario `review-again`; no earlier fixture
      changed.
    - Whole-workspace runs by the round's builder, browser, sandbox and session-bus tests forced on, no
      `CHROME`, at load averages of 12 to 18 with another builder beside it. The first, on `2288a77`, did not
      compile: the app's `roadmap` test lacked the thread's new entry, and clippy found a complex type in the
      store test; both fixed in `ae94d20`. On `ae94d20`: `cargo test --workspace` 1092 passed, 0 failed,
      15 ignored, exit 0, with `stored_logs` taking 713 seconds; build, clippy and fmt exit 0 on the final
      commit, whose change from `ae94d20` is this document alone. Not verified on macOS.
  - **Second verification, by a fresh verifier's run on `6e9cd44`: passed, with no must-fix.** It reran round 3's
    tests (`merge_review` 21 of 21) and four mutations of round 3 (the approval carried to any candidate made
    again, the change's identity always equal, `index` lines kept in it, the check's default back to every merge),
    each failing its tests; probed the edges of "the same change" with a temporary test; ran the workspace with
    browser, sandbox and session-bus tests forced on (1085 passed, 1 failed: `reshape.rs`
    `a_change_proposed_in_a_turn_running_when_the_pause_lands_is_held_until_the_builder_decides`, which passed
    3 of 3 alone, in a file R7 did not touch) and `stored_logs` alone (8 passed); clippy and fmt exit 0; and the
    real window on its own Xvfb (`capture-review.sh`, all ten shots looked at). Its notes: `Git::change_id` did
    not pin `diff.suppressBlankEmpty`; a wait on a merge that has already landed is refused; long diff lines are
    cut at the pane's edge. Not reached: the writer walk beyond the first verifier's mutation, the check's
    sandbox, its time limit and child kill, stale passes, Check again while a check runs, clearing the check while
    a merge waits, the wait deadline, a real daemon killed at each step, the terminal interface by hand, the
    round-1 `check` fixture, `PROTOCOL.md` by hand, the objective eval's refactor, and the documents beyond greps.
  - **Third verification, narrow, by a fresh verifier's run on `6e9cd44`: failed on three must-fixes.** With a real
    daemon and a real sandbox on the parts nobody had reached:
    1. A check's pass was reused when only its network setting changed, in both directions: one run in all, and
       the merge landed on the other setting's pass.
    2. A lead's `wait` on a merge that had already landed was refused ("task X is not being merged ...") and the
       turn counted as one without progress: at the daemon tests' limit of one, the lead's task and then the
       project lead's ended `Failed(NoProgress)` with two items in the builder's list, in three scripted cases (no
       check; the check into main only; the check on every merge passing fast while the lead took 2.5 seconds).
    3. The end of a long diff line could not be read: the app drew it in a box that hid what overflowed, and the
       terminal interface clipped it with an ellipsis and no key to show the rest.
    Its notes: a changed command waited out the old run's limit (40.3 seconds with a 40-second limit), and a
    cleared one ran on to its limit holding the lane into main; a slow git call held reads of the log and
    `merges.diff`; at 80 columns the review's "Esc back" and the footer's Esc were cut, and `g check again` showed
    with no check stuck; a lead's own line in a merge cannot exist. What held under a real daemon killed with
    SIGKILL: held for review, after Approve and before the branch moved, after it moved, during a check, after a
    check passed, and during the making of a merge: the merge landed once or not at all, on the candidate, with
    the log and the repository agreeing, and a second restart changed nothing. A check stopped at its time limit
    kept its output and left no process, `setsid` and TERM-ignoring children included. The diff's pages neither
    repeat nor skip, and every shown file's lines match `git diff`. A line comment reached its writer three levels
    down in every case tried. The check's limit bounds, Check again while running and pressed twice, and reuse
    across an empty commit on main, a changed command and a changed tree behaved as designed.
  - **Round 4, by the round's builder (a subagent).** On `main` at `7e8a8da`. What now works:
    - A pass counts again only for the whole of what decides what a run means: `CheckSpec`, the command, its
      directory and its network, recorded with each run (`CheckRun.of`, flattened, so the stored shape only gains
      `network`). `CheckCommand::runs` names every field of the command, so a new one must be placed or said to be
      left out before the build compiles; the time limit and `gates` are left out, and why is in the code. A run
      an earlier build stored has `network: None` and counts for no command: its pass is not taken over and the
      check runs once more, since a pass with the network says nothing about a run without. The round-3 fixtures
      replay (`stored_logs`, below).
    - A wait on a merge that ended before the call is carried out and over at once: opened and closed in one
      append, its answer carrying `merged` with the commit or `merge_failed` with why, and the end of the wait in
      the agent's inbox so it has a turn to carry on in; the turn has waited. A wait on a merge that never began is
      refused in words that say why (the report waits for your review; the task is with its assignee; closed
      without a merge). The accept's reply carries `merged` and says nothing of waiting when the merge landed in
      it, and says to wait while a check runs. The `wait` tool's description names the merge.
    - A long diff line wraps under itself in the app and the terminal interface, its numbers and colour on its
      first row; any row of it comments on the line; past twelve rows (`LINE_ROWS`) the rest is behind one row,
      "Show all: N more characters" in the app and "… N more characters: Enter shows all" in the terminal.
      `x100_client::review::wrap` cuts the rows for both. The review's script (`review.toml`) now writes a longer
      line 10 of prose and a fifth file, `vendor.js`, one line of 3,500 characters with no space.
    - A running check whose result would count for nothing, because the command was changed or cleared or its
      merge is no longer the one made ready, is stopped within half a second as one past its limit is, and nothing
      is recorded of it.
    - The daemon clears at its start the check copies (`checks/`) and merge worktrees (`merges/`) a killed one
      left, the worktrees' registrations with them. Before, a worktree left registered was removed only when the
      same task's merge was made again, and a check's copy only when the same task was checked again.
    - `Git::change_id` also pins `diff.suppressBlankEmpty`, `core.quotePath`, `core.attributesFile`,
      `core.bigFileThreshold`, `--submodule=short` and `--ignore-submodules=none`. The search of `git config
      --help` (git 2.34.1) for `diff.*` and `core.*` options found those three that change the text here, checked
      in a scratch repository; `core.bigFileThreshold` and the submodule ones did not change it there and are
      pinned at their defaults.
    - The terminal interface's review names only the keys that do something on the merge, "Esc back" first, in
      its heading and its footer.
    - Tests, each failing with its change taken out (mutation, then restored, by the round's builder):
      `x100-orch/tests/merge_review.rs` `a_pass_without_the_network_does_not_count_for_the_check_with_it`, its
      reverse, `a_pass_in_another_directory_does_not_count` and `a_pass_counts_under_another_time_limit` (the old
      comparison of command and directory: both network tests fail, one run instead of two), and `x100-core`
      `review::tests::a_run_counts_for_a_command_only_with_its_command_directory_and_network`, with a run stored
      without the network; `x100d/tests/review.rs` `a_wait_on_a_merge_that_landed_in_the_accept_is_over_at_once`,
      `..._into_a_branch_the_check_does_not_gate_...` and `..._whose_check_passed_before_the_call_...` (the lead
      sleeps four seconds), at the limit of one turn, each asserting every task Done, nothing listed, the merge
      landed before the wait and the wait over in the next event (the refusal put back: all three fail), with
      `x100-orch` `tools::tests::a_wait_on_a_merge_that_ended_is_over_at_once_and_one_on_no_merge_is_refused` and
      `merge_review` `an_accept_whose_merge_landed_says_so_and_does_not_say_to_wait` (the wait note always added:
      fails); `x100-tui/tests/review.rs` at 80 columns and `x100-app/tests/review.rs`, new, in the window (the
      lines drawn unwrapped: each fails), and `x100-client` `a_long_line_wraps_under_itself_and_a_longer_one_waits_to_be_shown_all`;
      `merge_review` `a_running_check_whose_command_changed_is_stopped_and_the_new_one_decides` and
      `a_running_check_cleared_is_stopped_and_its_result_never_recorded` (the stop never firing: both fail);
      `x100d` `leftovers_of_a_killed_daemons_checks_and_merges_are_cleared_at_the_next_start` (either clearing
      taken out: fails); `x100-store/tests/git.rs` `a_merge_made_again_carries_the_same_change_only_when_its_patch_is_the_same`
      with a blank line around the hunk, a path with an accent and an attributes file marking every file binary
      (each of the three pins taken out: fails); the terminal test's keys (`g` shown with no check stuck, or Esc
      moved last: fails).
    - The real window on a private Xvfb display (`capture-review.sh :163`), every shot looked at:
      `review-diff.png` shows line 10 wrapped in full on three rows inside the pane; the others are retaken with
      the fifth file and the wrapped line, and `review-needs`, `review-timeout` and `review-done` came out the
      same. Fixtures from this build in `crates/x100-store/tests/stored_logs/301d955/`, every scenario; no
      earlier fixture changed.
    - Each R7 test file run five times alone by the round's builder, browser, sandbox and session-bus tests
      forced on: `merge_review` (28 tests), `x100-orch` `tools::tests` (55), `x100d` `review` (8), `x100-tui`
      `review`, `x100-app` `review` and `roadmap` (6), `x100-gate` `table` (17), `x100-store` `git` (10),
      `x100-core` `review::` (6) and `x100-client` `review::`: 50 of 50 runs passed.
    - Whole-workspace run by the round's builder on `d0b85f2`, browser, sandbox and session-bus tests forced on,
      no `CHROME`, at load averages of 7 to 13: `cargo test --workspace --no-fail-fast` 1107 passed, 0 failed,
      15 ignored, exit 0, first run, with `stored_logs` 8 of 8 in 678 seconds, every fixture from `e8691be` and
      earlier replaying. Build, clippy with `-D warnings` and fmt exit 0 on the final commit, whose change from
      `d0b85f2` is this document alone. Not verified on macOS.
  - **Fourth verification, narrow, by a fresh verifier's run on `b36f09e`: passed, with no must-fix.** It checked only
    what round 4 changed, with a daemon and a sandbox of its own, at load averages of 9 to 18. A flipped network
    switch now makes two runs of the check in either direction, where the third verification saw one. The three cases
    of a lead waiting on a merge that had landed ended with every task done and nothing in the builder's list; the
    refusal put back failed all three. At 80 columns a prose line of 200 characters showed whole on three rows and one
    of 3,500 on twelve rows with the rest behind one row, a comment from a middle row went to its line, and a line of
    100,000 characters opened in 0.12 seconds; in the app's screenshots the long line wraps inside the pane with its
    colour carried. A check whose command was changed or cleared was gone, children and all, within half a second, and
    a command changed just before the old check would have passed never recorded the old pass. After a kill during a
    check and during a merge being made, the next start cleared the leftovers and touched nothing else. The change's
    identity did not move under sixteen git options set in the repository's or a global configuration. Each mutation
    it made failed a test, and each R7 test file passed three times alone.
    - Its notes: a wait on a merge that was sent back before the wait arrived is shown by a unit test and not through
      the daemon; in the terminal interface Down moves a wrapped row at a time; a line with tabs or wide characters is
      wrapped by count and not by width, untested; in the app the 3,500-character line was seen by its test and not by
      eye. Not verified on macOS.
  - **The orchestrator's run on `main` with R7 staged, 2026-11-19,** browser, sandbox and session-bus tests forced on,
    no `CHROME`, R4's verifier working in its own worktree beside it: two whole-workspace runs; fmt, build and clippy
    exit 0 in both. First, at load averages near 15 with R4's verifier building beside it: 1106 passed, 1 failed, 15
    ignored, the failure being `x100-app/tests/evidence.rs` `a_recorded_page_shows_in_files_as_evidence_of_its_task`
    ("the builder's task is done" after its 60-second wait), which is in the flaky list as traced to disk flush
    latency and which R7 does not touch; it passed 3 of 3 alone after. Second, with nothing else running: 1107 passed,
    0 failed, 15 ignored. The orchestrator scanned the staged diff: no assertion removed from a test file, no
    `#[ignore]` or `todo!` added, no saved log changed. Not verified on macOS; hosted CI has not run.

- **R4. The benchmark runner and the climb, end to end, 2026-11-18.** Built by a subagent on branch
  `r4-benchmark-runner` from `b542be8`: a new crate, `x100-bench`, and the task directory `bench/tasks/product-build`.
  Nothing in `x100-core`, `x100-proto`, `x100-client`, `x100-orch` or the daemon changed. The design is in
  `docs/BENCHMARK.md`, "The runner, as built in R4". Its verifications and later rounds are at the end of this entry.
  - What it does. `x100-bench run` runs one arm of a task to its budget: solo outside x100, through x100's own driver
    and sandbox code, since the project lead always works through a lead; fixed and evolving as projects on a daemon of the
    runner's own, on the fake clock. It answers what waits for the builder by the task's operator script and counts
    each act, and writes `result.json` and `curve.csv`. `x100-bench report` writes one HTML page with each arm's curve
    drawn as SVG. `x100-bench score` is the eval's command: 25 user flows in headless Chromium. `x100-bench pilot`
    prints the pilot's commands and its most cost, $150 at list price, and starts nothing.
  - The builder's runs, browser and sandbox present, no `CHROME`: the check's test,
    `climb.rs` `the_three_arms_run_to_their_budget_and_the_report_draws_each_curve`, passed in 504 s (evolving,
    fixed, solo and evolving again, each to $3 in six rounds; areas 37.0, 34.0 and 37.5; the evolving team changed
    in round 5 by the project lead citing the round-4 stall; the two evolving runs alike). `reach.rs` (2 tests, the suite
    out of reach of the project lead and of the solo agent) and `endings.rs` (2 tests: a question answered and counted, and
    blocked without an answer; a run killed with its runner, with its daemon, and its daemon alone, each told from a
    finished one and started again) passed, and 11 unit tests.
  - The builder's whole-workspace runs at `0593a6e`, browser, sandbox and session-bus tests forced on, no `CHROME`, at
    load averages of 10 to 13 with another builder beside it. First: 1070 passed, 2 failed, 15 ignored, the failures
    being `x100-app/tests/evidence.rs` `a_recorded_page_shows_in_files_as_evidence_of_its_task` (in the flaky list)
    and `x100d/tests/fernleaf.rs` `fernleaf_runs_through_the_daemon` ("no start pack for driver", line 365), neither
    touched by R4; each passed 3 of 3 alone after. Second: 1072 passed, 0 failed, 15 ignored. Build, clippy with
    `-D warnings` and `cargo fmt --check` exit 0.
  - Mutations, each failing its test and restored: the area summed to the budget from every step (2 curve tests
    fail); the report leaving out the solo arm (the report's test fails); the suite copied into the starting state
    (`reach.rs`: found by name); a run ending at half its budget (`climb.rs`: evolving spent $1.50); the evolving arm
    without the project lead's reshaping (`climb.rs`: the evolving arm went idle with money left, since its change was held
    and denied).
  - Under load the suite's checks first waited 5 s, and a working app lost a scenario in about one eval in seven
    with three evals at once, which changed the scripted climb. Round 1 raised the wait to 15 s, which the first
    verification found still lost scenarios under load; round 2 replaced it with waiting on the page's own work.
  - Not verified: any real provider (the pilot's solo agent on Claude Code and the attach mode for the x100 arms have
    never run); the provider-side metering, which the pilot needs and which is not built (round 2 built the pilot's
    use of a suite held outside the repository); macOS (not verified on macOS: a run needs bubblewrap and a browser that runs inside it, and on a
    machine without either the tests pass over themselves, failing under `X100_REQUIRE_SANDBOX` and
    `X100_REQUIRE_BROWSER`).
  - **First verification, by a fresh verifier's run on round 1's work: failed on four must-fixes.** A correct app
    lost scenarios under load, so a score depended on the machine; nothing tested the report's numbers; the pilot
    would play the public suite, and its solo arm ran on looser rules than the x100 arms; the owner's choices were
    not written down.
  - **Round 2, 2026-11-19,** after the first verification failed R4 on four things that would make a published
    number wrong. Built by a second subagent on the same branch. What changed, each with a test that fails without
    it (`docs/BENCHMARK.md`, "The runner, as built in R4", has the design):
    - *The suite loses no scenario under load.* The scorer waits on each page's own work, not the clock: a step that
      acts waits until the page has nothing in flight, so no keystroke is lost to an answer still arriving; a check
      fails once the page is idle without it. Apps get ports below the system's own range, held by file locks every
      eval honours; each eval has its own profile and temporary directory. The builder's runs of the full reference
      solution, 60 evals: 20 alone, 20 three at a time each in its own network namespace, and 20 three at a time on
      the host's network under 32 busy loops (load average 58 to 65): 20, 19 and 10 scored 25 before; 60 of 60 after.
      Each part of the reference solution, ten times alone: 8, 15, 21 and 25 every time, before and after; the
      starting state 0 ten times after. An eval of a part took 32, 18, 18 and 3 s before, about 3 s after.
    - *The report's numbers are tested.* `tests/report.rs` and the climb's test read every number the page shows out
      of it as written and hold it to `result.json`. Doubling the area, showing no plateau broken, and showing
      fixed's row under solo's name each failed it.
    - *The pilot's fairness.* `--pilot` refuses a suite in a git checkout or under the repository and says how to
      make a private one; `--suite` takes one with the same scenarios. The solo agent's key is in a vault of the
      run's own and its requests go through that vault's proxy and the gate's rules at the operator's level, as an
      x100 driver's do (`tests/fair.rs`). Each round's ending is recorded, the report counts rounds ended by their
      budget, and `x100-bench pilot --out` warns of them.
    - *Notes.* The brief now says what the suite relied on (`tests/suite.rs` checks the brief names every
      selector, call and field). A score outside 0 to the suite's size is refused and says so. Idle and wall-clock
      endings have a test each.
    - The tests of R4 now: 174 s for all of `x100-bench`'s test files in the builder's run at load averages of 13 to
      23 (`climb.rs` 62, `endings.rs` 64, `suite.rs` 27, `reach.rs` 13, `fair.rs` 8, `report.rs` and the unit tests
      under 1), against about ten minutes in round 1 (`climb.rs` about 510 s, `reach.rs` 51, `endings.rs` 58).
    - Not verified: any real provider, the pilot's private suite (made by hand), whether Claude Code reports usage
      during a turn, hosted CI (see Known limits), and macOS (not verified on macOS).
  - **Second verification, by a fresh verifier's run on `83168e0`: passed, with no must-fix.** Its run: the four
    checks (1091 passed, 0 failed, 15 ignored); the full reference solution scored 25 in 50 of 50 evals, alone,
    three at a time in network namespaces and three at a time under 32 busy loops; each part 8, 15, 21 and 25 and
    the starting state 0, five times each; each test file of `x100-bench` 5 of 5 alone; the three arms through the
    binary as the builder's (solo 15 six times, area 37.5; fixed 34.0; evolving 37.0); the round-2 mutations
    failing their tests. Its notes: solo's table lacked its one conversation; the brief gave no error body for the
    409 of a borrow, which scenario 12 expects; this entry's round-1 lines were stale; a suite in a folder outside
    any git checkout but synced or published is accepted, so keeping it private is the owner's; an app's own timer
    of over a second before it draws is taken as polling (a 2 s delay scores 22), `visibility: hidden` is not taken
    as hidden, and a page that changes every 60 ms is scored right but slowly; the port lock files are never
    removed, which is harmless; no test fails if the call that refuses a broken score is removed. The first three
    were fixed in round 3; the rest stand.
  - **Round 3, brought onto `main` with R7, by the round's builder (a subagent).** Rebased from
    `7e8a8da` onto `2030983`; this file conflicted where R7 and R4 added entries at the same two places, and both
    were kept, R7's first. R7 broke the runner's build three times, each now answered:
    - *`Settings.review`.* Both x100 arms state it: no merge waits for the builder (`merges` set to none, rather
      than left to follow "High risk only", which gives the same) and no check command. A unit test,
      `arm::tests::the_x100_arms_state_one_review_setting_no_merge_waits_and_no_check`, and the climb's test, on
      the settings the daemon reports, hold the arms to it. Giving the evolving arm every merge held, or the fixed
      arm a check command, fails the unit test; the first also fails the climb's test ("evolving went idle with
      money left").
    - *The list's new kind, a check that could not run.* The operator's script can name it (`check`); the
      product build's has no rule for it, so one would end the run blocked, naming it
      (`team::tests::a_check_that_could_not_run_blocks_the_run_naming_it`, which fails when the kind is handled
      by a wildcard). The runner's matches on the list's kinds have no wildcard.
    - *A merge held again.* No merge waits in a benchmark project, so none can be held again, and no scripted run
      can show it. A merge held again is a new action, so the operator's script would answer it as the first and
      count it (`team::tests::a_merge_held_again_is_a_new_item_the_script_answers_as_the_first`).
    - The second verification's one-line notes: solo's table has its one conversation, and its work reaching
      main with no merge; the brief gives the 409 of a borrow its error body; this entry's round-1 lines are
      corrected.
    - The builder's runs at load averages of 11 to 49, another builder working beside it: each of `x100-bench`'s
      test files and its unit tests 5 of 5 alone; the three arms through the binary as before (solo 15 six times,
      area 37.5; fixed 8 then 15, 34.0; evolving 8, 15, 15, 15, 21, 25, 37.0; each $3 spent, each project's
      settings recording no merge waiting and no check command); the full reference solution 25 ten times alone.
      Whole workspace on `6d78871`, browser, sandbox and session-bus tests forced on, no `CHROME`: build, clippy
      with `-D warnings` and `cargo fmt --check` exit 0; tests, first 1142 passed, 1 failed, 15 ignored, the
      failure `x100-store/tests/crash.rs` ("the child rarely got anywhere before it was killed", in the flaky list,
      untouched by R4; 3 of 3 alone after), then a second run, at load averages of 5 to 12, 1143 passed, 0
      failed, 15 ignored. Not verified on macOS; hosted CI has not run.
  - **The orchestrator's run on `main` with R4 staged, 2026-11-19.** R7 landed while R4 was with its second verifier.
    Merged onto `main` as that verifier passed it, R4 did not build: R7 had added a field to a project's settings and
    a kind of item to the list of what needs the builder. Round 3 answered both, and the orchestrator read its change:
    both x100 arms state one review setting (no merge waits, no check command), the new kind of item has a rule of its
    own with no catch-all arm, and nothing else in the runner moved. No verifier ran on round 3; its change is the
    three compile fixes, two rows of the table of how solo differs, one sentence of the brief and documents. With the
    rebased branch staged, browser, sandbox and session-bus tests forced on, no `CHROME`, three runs: two failed on
    load alone, with R12's builder working beside them, and one passed. First, with another project building too:
    1,134 passed and 9 failed, six in `x100d/tests/lab.rs` ("the brief is done and accepted: Timeout" at
    `lab/rig.rs:193`), two in `x100-app/tests/looks.rs` and one in `evidence.rs` ("the run settles: Timeout"), all ten
    tests of those files passing alone after. Second: 1,139 passed and 4 failed, three in `x100-app/tests/tabs.rs` and
    one in `x100d/tests/lab_isolation.rs`, the same timeouts. Third, on 2026-11-19 with nothing else building, from a
    cold cache: 1,143 passed, 0 failed, 15 ignored; build, clippy and fmt clean. Nothing is outside
    `crates/x100-bench`, `bench/`, the documents, `Cargo.lock`, and one row each in `AGENTS.md` and `README.md`; no
    `#[ignore]` or `todo!` added. Not verified on macOS; hosted CI has not run; no real provider was called and the
    pilot waits for the owner.
- **R12, its first part. x100 builds x100, on the fake harness, 2026-11-19.** Built by a subagent on branch
  `r12-x100-builds-x100` on `main` at `2030983`; verified, then landed on 2026-11-20 (below). What it found first,
  each by a run of its own through the daemon on the fake harness with bubblewrap, on a scratch clone of this
  repository whose `origin` was a bare repository beside it:
  - **A project opens on the existing folder.** `projects.create` with `dir` did so already. On the clone (history,
    a second branch, `origin`, ignored `target/`, `site/` and `CLAUDE.local.md`, untracked `.claude/` and a changed
    `README.md`) it added only `.x100/` to `.git/info/exclude`, branches `x100/<agent>`, refs under `refs/x100/`
    and worktrees under `.x100/`. History, branches, the remote, ignored and uncommitted files were as before, and
    nothing was pushed. Missing: the log did not say what the folder held or what was added, and a detached
    checkout was not refused. Seen on the way: this repository's own `git worktree list` holds a worktree a test
    left under `target/tmp/` (`thousand`), which git found by walking up from a test's project folder whose
    `.git` had gone.
  - **A worker's sandbox builds the workspace,** desktop app included, network off: `cargo build --workspace` in
    101 s, 6.6 GB of `target`, once it is given what it was not: the toolchain's paths (a daemon on the fake
    harness shows none; one on real harnesses shows `~/.cargo/{bin,registry,git}` and `~/.rustup`) and
    `CARGO_HOME` and `RUSTUP_HOME`. Without the second, rustup in the sandbox found no toolchain under the
    command's home and installed 1.99.1 there, 1.5 GB, through the daemon's proxy. The linker, git and the
    libraries GPUI links are under `/usr`, which every sandbox shows; cargo wrote nothing in `CARGO_HOME`; no
    credential file of cargo's or git's was visible.
  - **Testing it inside:** `cargo test --workspace --no-fail-fast -- --test-threads=8` with the sandbox, browser
    and session-bus tests forced on, in an agent's sandbox: 2,298 s at load averages near 18 with other agents
    building, 1,078 passed, 29 failed, 15 ignored, against 1,107 passed on the host after R7. Nested bubblewrap,
    private X displays, session buses and real git work. What fails, by its message: the four browser tests (the
    only browser is a snap, which cannot start in a user namespace); the sixteen container tests (no Docker socket,
    which no sandbox may see); five tests that look up the machine's address by a route to 1.1.1.1 and one that
    reads the host's `/etc/resolv.conf` (a sandbox has loopback alone); three that find they "wrote outside" and
    one Terminal interface test that timed out. The three are an artifact of the run, read from their code and
    not shown: the clone's path was too long for the daemon tests' sockets under its worktree ("path must be
    shorter than SUN_LEN" in the first attempt), so the tests built under `/tmp`, which each inner sandbox
    replaces with its own, and they write their "outside" file there. A check does not skip quietly: with
    `X100_REQUIRE_*` set each of these fails by name, and without it they pass as skipped, which cargo's summary
    does not show.
  - **Disk and time for one agent:** 6.6 GB after a build, 57 GB after the tests' build, 2 minutes and 38
    minutes. Before R12, x100 offered the daemon's floor of 50 GB on starting a driver and nothing else: no
    reserve per build, nothing removed when work merged, and worktrees kept for ever, so a new worker per task
    meant a new 60 GB build per task.
  - **The four checks as the check command:** the check runs in a sandbox of its own on a fresh copy of the
    commit, so it builds everything every time: build, clippy, fmt and the tests took 1,602 s and 62 GB in the
    check sandbox's home, which goes with the sandbox, against a default limit of 30 minutes. Before R12 nothing
    told cargo in the check where the toolchain was; with the setup's paths hidden (a mutation below) the check
    could not run cargo and the task never finished. What the thread keeps is the outcome with its exit, the time
    and the last 200 lines within 16 KiB. A command that prints only cargo's summary lines keeps every failing
    test's name in those: the first run's check failed on two tests, both named there. The whole log is not kept.
  Built, smallest first:
  - `ProjectEvent::Opened(Opened)` after `CodeDirSet` when a project opens on a folder: the branch, its commit,
    the branches, the remotes and what x100 added (`Added::{Repository, FirstCommit, Excluded}`); a detached
    checkout is refused. x100's git runs with `GIT_CEILING_DIRECTORIES`, so a folder that lost its `.git` is
    never taken for part of a repository above it.
  - `Settings.sandbox: SandboxSetup { show, env, build_room }`, set by `SettingChange::Sandbox`, the builder's
    alone: paths shown read-only and variables given to every agent's sandbox, the check's, the objective's and
    the lab's. A path at, in or holding a credential location, or the daemon's data or the project's folder, is
    refused, and so is a variable x100 sets or whose name says it is a secret. Settings in the app (its own part)
    and the terminal interface (three rows) set it.
  - Disk: with a build room, a driver starts only while the disk has the floor and the build room for it and each
    of the project's live drivers (`Incompatible::BuildRoom`); a check waits for the floor and one build room.
    When an agent's merge lands and it holds no other task, the files git ignores in its worktree are moved
    aside and removed.
  - Every start pack carries the repository's `AGENTS.md` as committed on main, up to 16 KiB.
  - `docs/DOGFOOD.md`: how the owner starts the real run, the first milestone, its cost, what stays by hand and
    how to stop.
  The Check's first sentence, shown by `crates/x100d/tests/dogfood.rs`
  `a_repository_opens_as_a_project_and_a_worker_builds_tests_and_lands_a_change` on a one-crate workspace of this
  repository's shape (4 to 7 s), and by `x100s_own_repository_by_hand` on the scratch clone, run once by hand:
  the project opened on the clone with nothing to add (its exclude line was there from the runs above); the worker
    printed `x100` for its host and `lo` alone for its network, built in 174 s (6.6 GB) and ran the tests in
    1,754 s (57 GB, under `/tmp` because the clone's path is long), 1,078 passed, 4 failed (the three of `/tmp`
    above and the Terminal interface test), with the tests that cannot run inside left out by name; its check
    failed after 1,602 s on two tests that fail only inside a sandbox (the root of an inner sandbox found
    writable, and the Terminal interface test, timed out in each of three runs there), and main did not move.
    The two were added to the list left out (`CANNOT_RUN_NESTED`, and `docs/DOGFOOD.md`). A second run: the worker
    built in 103 s and tested in 1,580 s, 1,077 passed, 3 failed (two of `/tmp`, and the app's
    `reflect_now_runs_beside_the_builders_task`, which passed in the first run); the check failed after 1,444 s, and
    which test failed cannot be known: the command printed a line per test binary, more than 16 KiB, and the
    failing one's lines were cut from the front of what the thread keeps, with the whole log gone with the
    sandbox. The gap below, shown. The command now prints the failing tests and a count. A third run: the
    worker built in 86 s and tested in 1,299 s, 1,078 passed, 2 failed (the two of `/tmp` alone); its check was
    running the tests when the builder stopped it, by the coordinator's word, to free the machine. Not shown by the first builder: a check of the four checks passing in a sandbox, which round 2 below shows.
  Mutations, each failing the test named and restored: the project made on a fresh folder (no `Opened`
  record); the build run with `run_without_sandbox` (the host's name and interfaces printed); the check command
  left out (no check in the worker's thread); the rules left out of the pack; the build output kept; the
  `Opened` record not appended; the setup's paths not shown (the check could not find cargo and the task never
  finished); the credential rule off (`~/.cargo` taken); the build room rule off
  (`x100-router/tests/capacity.rs`); the ceiling off (`x100-store/tests/git.rs`).
  **Round 2, 2026-11-19, by a second builder from the first's hand-back.** Rebased onto `main` with R4: two
  conflicts in this file, where R4 and R12 added entries at the same two places, both kept, R4's first;
  `x100-bench`'s `arm.rs` gained `sandbox: Default::default()` in the project settings its x100 arms state, its only
  change. Then:
  - **The check's whole output is kept** as one of the project's files, `CheckRun.log` naming it (ARCHITECTURE,
    "Evidence of the checks"). `x100-orch/tests/merge_review.rs`
    `a_checks_whole_output_is_kept_as_a_file_of_the_project_its_end_alone_in_the_log`: a check that names its
    failure first and prints 600 lines more; the log's tail lacks the name and the file holds it, first line to
    last. With the check's reader given no file, it fails ("the run names its whole output"). The stand-in test
    reads each passing check's file through `files.read`. It is what named the two failing tests of the first
    full run below, from 201 KB of output.
  - **The Terminal interface's `reshape` timeout, traced.** Reproduced alone and unloaded in a sandbox made as
    bubblewrap makes an agent's: the test waited until the revert was allowed, which holds for a moment between
    the project lead adding Research and handing it its task as well as after Research's work; nested, the client first
    saw that moment as it closed, and the keys landed after Research had its task ("Research is at work"). It
    now waits for Research's task to be done, as its comment and the daemon's test do: 3 of 3 on the host and 3
    of 3 nested, and it is off the nested-only list.
  - **The nested-only list's reasons, checked.** `bubblewrap::the_network_is_there_only_when_asked_for` fails
    nested because a sandbox given the network gets the outer sandbox's, loopback alone ("network true: status
    Some(1)", no other interface), not for a root found writable; it stays listed with that reason.
  - **Two failures that are not nesting**, from the first full run's check: the Terminal interface's
    `integrations.rs` failed on the host too, 0 of 5, since R12's three sandbox rows pushed the GitHub row below
    its 60-row screen (now 80 rows); and the app's `lab.rs` `reflect_now_runs_beside_the_builders_task` passed on
    the host only because it read the state before the project lead's reflection turn ran. That turn failed on
    `{{input:Accepted}}`, which a project with no accepted task lacks, and three such failures reported the
    builder's task failed, not the reflection (a finding, in Known limits). The held project now has a reflection
    that reports, and the test also asserts after it reports; without that turn it fails on the host too.
  - **The dogfood test's last assertions** asked for `src/` in the worker's worktree, which the stand-in has and
    x100 does not: now `Cargo.toml`.
  - **Screenshots.** `capture-dogfood.sh` on a private Xvfb: the Log's first lines ("Opened the repository on main
    at …, with 2 branches and the remote origin"), and the sandboxes part refusing `~/.cargo` whole with its
    reason, then taking the toolchain's parts, `CARGO_HOME` and `RUSTUP_HOME` and 70G. The refusal ran off the
    left of the row: every Settings notice now wraps (`notice::line`). The capture's driver lacked `=`, `_` and
    `~`.
  - **The check of x100 in a sandbox**, `x100s_own_repository_by_hand`, data at `/home/ant/.r12d`, the clone and
    its bare `origin` in the builder's scratch folder, nothing else building:
    - Run 1 (`7a8351f`, 35 minutes): the check failed, 1,124 passed, 2 failed (`integrations.rs` and
      `lab.rs` above), 16 ignored, 1,044 s.
    - Run 2 (`1b49b20`, 35 minutes): **the check passed**: build, clippy, fmt and 1,126 tests passed, 0 failed,
      16 ignored, in 1,104 s and 66 GB in its sandbox's home; the merge into main reused that pass for the same
      files. The worker built in 64 s and tested in 943 s, 1,122 passed and 4 failed: two read `HOME`, which the
      fake harness's commands do not have ("a home: NotPresent"), and two "wrote outside", the `/tmp` artifact
      above; the check, with a home and building outside `/tmp`, passed all four. The test then stopped at the
      `src/` assertion. Free disk fell from 244 GB to 171 GB at its lowest.
    - Run 3 (`79ebdd5`, 36 minutes): **the test passed, every assertion of the Check on x100 itself**: opened
      with only the exclude line added and history, branches and remote as before; the worker printed `x100` for
      its host, `lo` alone for its network and `bin` alone beside its `.cargo`, built in 65 s (7.1 GB) and tested
      in 961 s (61 GB), with the same four of its own failing as in run 2; its start pack carried `AGENTS.md`;
      the check passed, 1,126 passed, 0 failed, 16 ignored, in 1,073 s and 66 GB, and its whole output, 198 KB,
      was read back as a file; main moved; the worker's `target` was gone after its merge; the bare `origin`
      held its one branch as before. Free disk fell from 239 GB to 166 GB at its lowest.
  - Stored-log fixtures from `0a2d572`, 34 scenarios, in `crates/x100-store/tests/stored_logs/0a2d572/`.
  - The builder's four checks on `b1fabc9`, nothing else building: build, clippy with `-D warnings` and
    `cargo fmt --check` exit 0; tests with browser, sandbox and session-bus tests forced on and no `CHROME`, 1,152
    passed, 0 failed, 16 ignored (the real-provider and real-login tests and `x100s_own_repository_by_hand`), in
    21 minutes 38 s. The commit after it changes this file alone.
  **Round 3, 2026-11-19, by a third builder, closing what the verifier found.** Each guard the verifier could
  remove without a test failing now has one, and two of the tests found faults, fixed:
  - **A link to credentials, through the daemon** (`x100d/tests/dogfood.rs`
    `a_link_that_leads_to_credentials_is_refused_naming_them`): in a stand-in home, links to `~/.cargo`, `~/.ssh`
    and `~/.config` are refused naming the credential each leads to, and a link to `~/.cargo/bin` is taken. The
    daemon is told its home by a link, and then the real path of `~/.cargo` was taken: each path's real place was
    compared with the home as given. The home's real place is now used. With the links not resolved (the
    verifier's mutation), it fails ("a path to credentials is refused").
  - **A check waits for the disk floor and the build room** (`x100-orch/tests/merge_review.rs`
    `a_check_waits_for_the_disk_floor_and_the_build_room_and_starts_once_there_is_room`): a command that cannot
    start, then 25 GB free against a floor of 20 and a build room of 10 and a new command: it does not run in 2 s,
    and runs once 30 GB are free. It failed first: a check after the first in a lane, here the new command taken
    up by the lane's loop, ran without waiting, since the room was awaited once before the loop. Each run now
    waits. With the build room left out of the wait (the verifier's mutation), it fails (2 runs, not 1).
  - **Build output goes only when the agent is idle** (`merge_review.rs`
    `an_idle_workers_build_output_goes_once_its_work_merges` and
    `a_workers_build_output_stays_while_it_holds_another_task`): a worker's ignored `target/` goes when its one
    task merges and stays when its lead hands it a second task before accepting the first. With the idle
    condition `true ||` (the verifier's mutation) the second fails; with it inverted the first fails. A merge
    while the agent runs a process is not tested: the orchestrator's tests have no sandbox, so no process runs.
  - **`AGENTS.md` in every role's start pack** (`merge_review.rs`
    `the_repositorys_rules_reach_every_roles_start_pack`): the project lead's, Tech's and the worker's first packs.
    With the rules not pushed it fails at the project lead; with leads left out it fails at Tech.
  - **Review names the whole output's file**: the app's `review.rs`
    `each_check_names_the_file_with_the_whole_of_its_output` (the line drawn under each check whose run kept a
    file, named as the project's file is) and the terminal interface's review test (the line on screen). With
    the line left out of each view, each fails.
  - **The Log's `Opened` line is cut at the pane's edge by design**: the app's Log draws one line per row of
    fixed height and ends every long line with an ellipsis, as the screenshot's other long lines show, and the
    terminal interface clips each line to its width. Left as it is.
  Not verified on macOS.
  **Round 4, 2026-11-19, by a fourth builder, on four guards still without a test.** Each now has one that fails
  without it, and one of the tests found a fault, fixed:
  - **Build output stays while the worker runs a process** (`x100-orch/tests/merge_review.rs`
    `a_workers_build_output_stays_while_it_runs_a_process`): every merge is held, a running process of the
    worker's is recorded as the daemon records one, and once its merge is approved and lands its `target/` is
    still there. No process runs: the orchestrator reads the record, and its tests have no sandbox. With
    `a.processes.is_empty()` removed (the verifier's mutation) or only processes with a port counted, it fails.
  - **A detached checkout is refused before anything is added** (`x100d/tests/dogfood.rs`
    `a_detached_checkout_is_refused_and_left_as_it_was`): opening a project on a detached checkout of the
    stand-in is refused with the message, no project is listed, and the repository, its exclude file included,
    is as it was. It failed first: the daemon prepared the folder before it found no branch, so a refused
    repository kept `.x100/` in `.git/info/exclude`. The branch is now asked for first. With that check removed
    the message is wrong; moved after `prepare`, the exclude file changes; removed with `opened()` swallowed by
    `.ok()`, the project is created. The verifier's mutation alone, `opened()` swallowed, no longer fails the
    test, since `opened()` can no longer meet a detached checkout.
  - **Every credential location and every secret word** (`x100-core` `sandbox.rs`
    `every_credential_location_is_refused_itself_from_a_folder_that_holds_it_and_inside_it` and
    `every_secret_word_refuses_a_variable_that_holds_it`): each entry is refused as itself, from its folder and
    inside it, naming it; each word refuses a name in either case, naming it. Each test writes its list out, and
    dropping any one of the 17 entries or 9 words, one at a time, fails its test: 26 of 26. So does no longer
    refusing a path inside a credential, or comparing names without upper-casing them.
  Not verified on macOS.
  **Verified and landed, 2026-11-19 to 2026-11-20.** A Sonnet verifier on round 2's end (`726a583`) failed it: its
  whole-workspace run had 1,151 passed and 1 failed (`x100d/tests/expose.rs:424`, on the flaky list, untouched by R12;
  alone it failed once and passed twice), its mutations of the build room, the kept check log, the `Opened` remotes
  and `AGENTS.md` in packs each failed a test, and three guards broke none: the daemon resolving links before its
  credential refusal, the check waiting for room, and the idle rule before build output goes. Its attempt at
  `x100s_own_repository_by_hand` was refused twice by the session's permission check before it started, so the only
  full run of x100's check inside a sandbox is round 2's builder's. Round 3 answered those three; a narrow Sonnet
  verifier on round 3 (`e144dbc`) found both source fixes right, its own mutations of rounds 3 and 1 caught, and four
  guards still untested, answered by round 4. The orchestrator read round 4's change and ran three mutations of its
  own on `73fe5d5`, each failing its test: `.netrc` dropped from `CREDENTIAL_PATHS`, the running-process half of the
  idle rule removed, and the daemon's branch check turned off (`dogfood.rs:728`); restored, `dogfood` passed 3 of 3.
  Squashed onto `main` at `ad82db3` with browser, sandbox and session-bus tests forced on and nothing else building,
  the orchestrator's run: 1,162 passed, 0 failed, 16 ignored (the 15 real-provider and real-login tests and the
  by-hand dogfood run); build, clippy and fmt clean. Not verified on macOS; hosted CI has not run; no real provider
  was called.
- **Settings for every project (owner's request of 2026-11-20), verified and landed.** The daemon's own
  settings, every one `daemon.set_setting` takes, are shown and changed on a page of their own: in the app from the
  foot of the sidebar, in the terminal interface with Ctrl-G. Durations, sizes and shares are read as the builder
  writes them, a refusal (the interface's or the daemon's) shows beside the field, the value shown is the daemon's,
  Default puts one back, and running without a sandbox asks first, in the project's Sandbox part too. The builder's
  run, on this machine:
  - `x100-client` `daemon_settings` unit tests: every field of `DaemonSettings` but the three with methods of
    their own is listed, under the protocol's name, and each default reads back as its reset.
  - `x100-app/tests/daemon_settings.rs` and `x100-tui/tests/daemon_settings.rs`, on a real daemon with no project:
    every row drawn with its value and default; `600s` taken as ten minutes and shown as `10m`; `70G` taken;
    `soon` refused beside the field with nothing sent; the daemon's refusal of 40% shown in its words with nothing
    changed; Default (`d`) back to 5 minutes; running without a sandbox not changed until the builder says yes, and
    off with no question. Four mutations, each run and restored: the request not sent (app: the daemon kept
    300s; terminal: the row never showed `10m`), and the field or the row showing what was typed (app: the field
    kept `600s`; terminal: the row read `600s`); each failed its test.
  - `x100-app/tests/tabs.rs` `running_without_a_sandbox_is_shown_and_set_from_settings` now confirms before on.
  - Screenshots from a private Xvfb, `capture-daemon-settings.sh`: the page, the refusal of `soon`, `10m` taken
    with Default beside it, the page's foot and the question before running unsandboxed, looked at.
  - The builder's whole-workspace run on `0c560c4`, with browser, sandbox and session-bus tests forced on: 1,162
    passed, 8 failed, 16 ignored; build, clippy and fmt clean. The 8 are `x100-bench`'s `climb`, `endings` and
    `reach` tests, each refused because this worktree's `target/tmp` makes the daemon's socket path longer than
    a socket allows ("too long a path for a socket"); with `CARGO_TARGET_DIR=/tmp/xds-t` all 36 of `x100-bench`'s
    tests passed. Nothing in `x100-bench` changed.
  - Not tested: the page's "Open them", which opens a project's Settings tab.
  For the owner: `DaemonSetting::ProjectsRoot` takes a path, so once set the projects root cannot go back to the
  daemon's own default; an `Option` there changes a stored event and needs fixtures, and was not done. Not
  verified on macOS.
  - **Verified and landed, 2026-11-20.** A Sonnet verifier passed it: build, clippy, fmt and the touched test files
    clean; nine mutations of its own each failed a test (a field duplicated in the list, `2h` read as minutes, `50G`
    as megabytes, a reset that sends the wrong value, the daemon's refusal dropped in each client, the question before
    running unsandboxed skipped on the page, in the project's Sandbox part and in the terminal interface, and the page
    reading defaults instead of the daemon); all 21 explanations read against the fields' doc comments; its own
    screenshots matched; an empty value, `0`, an unreadable size, a relative path and Ctrl-G while typing a first
    message each did the right thing. The orchestrator fixed a stray line in the capture script's header and a line of
    ARCHITECTURE over 120 columns. On `main` at `da71c21` with the change staged and another project building on the
    machine (load 10 to 12), the orchestrator's run: 1,169 passed, 1 failed, 16 ignored; build, clippy and fmt clean.
    The failure was `x100-app/tests/evidence.rs` `a_recorded_page_shows_in_files_as_evidence_of_its_task` ("the
    builder's task is done", after 62 s), which timed out the same way under load when R4 landed; alone it passed 3 of
    3 in about 12 s each, and the change touches nothing it uses. With `main`'s short path, `x100-bench`'s socket
    tests passed.

- **R16, access to the builder's files, on the fake harness, 2026-11-20.** The owner's request of 2026-11-20. Built
  by a subagent on branch `r16-file-access` on `main` at `a3552d7`, not yet verified. The design is in ARCHITECTURE,
  "The builder's paths outside the project". The builder's run, on this machine, with real bubblewrap:
  - `x100d/tests/access.rs`, three tests through the daemon as a child process. A file and a folder named with `@`
    are read and written by the project lead in its turn on the message and by a lead in its own sandbox, and an agent of
    another project sees neither. A path written plainly is unseen until the builder approves the project lead's request,
    then read and written; the builder sees the path, what is there and why; a request the project lead makes of its own
    accord for read only is read-only once approved; a denied one stays unseen and asking again is refused at once.
    A revoke ends a process of the project lead's still running in a sandbox that showed the folder before it is answered,
    the folder is gone from the project lead's next sandbox and from the lead's, and a restart keeps the grant left.
    `@~/.ssh`, `@~`, a link to `~/.aws` and a request for `~/.cargo` are refused naming the credential, and
    `~/.cargo/bin` is granted.
  - `x100-app/tests/access.rs` and `x100-tui/tests/access.rs`, on a real daemon: the picker, opened by `@` beside
    `+` and by typing `@`, opens a folder and names it; Tab completes a path after `@`, listing the candidates when
    there are several; the project lead reads and writes what was named in its turn on the message; a message naming
    `~/.ssh` stays in the terminal interface's box with why; Settings lists each grant with how and when it was
    given, and Take back (`x` in the terminal interface) removes it.
  - `x100-core`: the fold refuses a grant from anyone but the builder, by a message that is not the builder's, by
    a request not yet approved, or for another path than the one approved, and a revoke from anyone but the
    builder; a denial stands until the builder names the path again; `@` and plain paths are read as stated; every
    entry of `CREDENTIAL_PATHS` is refused itself, inside it and from the folder that holds it.
    `x100-gate/tests/table.rs`: a request is held at every level.
  - Nine mutations, each run and restored, each failing a test: no grant from `@` (the project lead could not read the
    file); no new sandbox after a grant (the approved folder was not seen); a revoke that ends nothing (the
    process kept running; before that test was added this mutation passed, since the next turn's new sandbox hid
    it); credentials not refused (the daemon granted `~/.ssh`; two core tests); links not resolved (the link to
    `~/.aws` was granted); the fold's builder rule dropped (two core tests); a request held only where the level
    holds it (two gate tests); completion that does not complete (terminal interface); a picked path not put into
    the box (app).
  - Saved logs from `9d97bcd`, with the two access tests among their scenarios and the project's grants among
    their facts.
  - Screenshots from a private Xvfb, `capture-access.sh`, with a stand-in home: the picker on the home and in
    `photos/`, the project lead's request in the chat and in Needs you, and both grants in Settings, looked at. A held
    action's title did not wrap in its card and lost the path's end; it wraps now.
  - The builder's whole-workspace run on `852d868`, with browser and sandbox tests forced on: 1,189 passed, 0
    failed, 16 ignored; build, clippy and fmt clean. An earlier run on `d8ad446` failed one test,
    `x100d/tests/protocol.rs`'s list of every method, which did not name `projects.revoke_access`; it does now. In a
    run of five crates during the build, `x100-orch/tests/reflection.rs`
    `the_builders_task_accepted_starts_a_reflection_that_never_holds_up_the_builder` failed once (the stored log one
    event behind the live state) and passed alone; it passed in both whole-workspace runs.
  Not tested: a revoke while a turn is running, which ends the turn (`StopReason::AccessTakenBack`); the desktop's
  own file and folder dialogs in the picker, hidden under WSL, where no portal answers. Not verified on macOS.
  For the owner: the line no grant crosses (credential locations, x100's data, the project's own folder) is the
  orchestrator's; a grant ends the background processes of each agent's sandbox at its next turn, and a revoke at
  once, since neither backend can change a running sandbox's mounts.
  - **Round 2, the builder's run (a subagent), on this machine with real bubblewrap**, after the verifier found one
    fault and four guards no test held. The fault: `@/out/my dir/x.txt` without quotes granted `/out/my`, a folder
    that exists, and the terminal interface's Tab wrote a folder with a space unquoted. Now `access::mention` writes
    a path so that it reads back as itself (quoted where a word cannot hold it), the app's picker and Tab use it
    (Tab keeps an `@"` open after the cursor while it is a folder), an unquoted mention that could be a longer path
    that exists is refused naming that path and its quoted form, and `chat.send`'s answer (`granted`) and a notice
    in the chat say where each mention leads. The rule is in PRODUCT. A grant by `@` now records the mention as
    written (`Given::Mention.written`, a stored field with `#[serde(default)]`, `None` folded as before), and the
    fold refuses one its message does not make. New tests: in `x100d/tests/access.rs`, the mention with a space
    (refused unquoted, granted exactly quoted, answer and chat), x100's data, `data/projects`, a link to the data,
    the project's folder, a folder in it and a link to it each refused by `@` and by request, the check command and
    the objective's eval reading a granted folder and a shown one and the granted one gone after a revoke (the
    eval's revoke lands while the project lead's turn is running, which ends it and starts it again), and a link changed
    between a request and Approve, to another folder and to `~/.aws`, ending the action Failed naming the change
    with no grant; `x100-app/tests/access.rs` and `x100-tui/tests/access.rs`, a folder with a space chosen with the
    picker and with Tab, sent and granted as chosen; `x100-core`, the longer readings, the round trip of
    `access::mention`, and the fold's mention rule. Mutations, each run, restored byte for byte and touched, each
    failing its test: no ambiguity check (`/out/my` granted again), `granted` answered empty, no `longer`, Tab and
    the picker writing unquoted, an empty `Private` and no `with_project` (the verifier's: x100's data and the
    project's folder granted by `@`, and the requests then not refused), links not resolved, the check's and the
    eval's sandboxes showing nothing (the verifier's), the setup not shown, a revoke that keeps the grant, the
    tool's path comparison dropped (the verifier's: Approve is refused, "the decision could not be recorded"), no
    look again on Approve (the first folder granted), the fold ignoring `written` (the verifier's point 5) and the
    daemon writing none. Saved logs from `9ef3fec`. Build, clippy and fmt clean; the test files touched and every
    test of `x100-core` and `x100-orch` pass; the whole workspace was not run (the orchestrator runs it on `main`).
    `x100d/tests/control.rs` `a_paused_project_starts_no_turn_holds_its_timers_and_resumes_where_it_was` failed
    once while the fixtures were saved, under another agent's load, and passed alone.
  - **Round 3, the builder's run (a subagent), on this machine with real bubblewrap**, after the orchestrator saw
    `the_objectives_eval_reads_what_is_granted_and_shown_until_a_grant_is_taken_back` fail one run in five alone
    ("round 2 is scored", after 61 s). Run alone 15 times on `794b09e`, it failed 8, and in all 8 the round's
    turn reported the reflection on round 1 instead of the round's task, and never in a pass. The round's task
    then failed for no progress and stayed in review, so the round never ended. The cause was in the product,
    not the revoke: the scoring append delivers the round's task, the score and the reflection together, and the
    project loop ordered a turn's items by a map it filled as it read the log, behind the state it decided on. An
    item it had not read yet sorted first, and with none read the order was that of the ids, which are random
    within a millisecond. Printed while it ran, the failing takeover was given the reflection, still unread, ahead
    of two items it had read at seq 76 and 77. Ruled out by the same logs: the takeover's turn started and
    reported every time; the round's end waited on no driver (it was never reached); the eval was not run for
    round 2 at all; the script's turns matched in the same order in passes and failures, only the input's order
    differed. Now the fold records each item's place in the log (`Inbox` keeps it beside the driver holding the
    item; folded state only, nothing stored changes) and the loop reads the order from the state; the map is
    gone. New tests: `x100-orch/tests/waits.rs`
    `items_delivered_together_reach_the_turn_in_the_order_they_arrived` delivers two tasks in one append whose
    ids sort against their arrival, and failed 20 runs of 20 on the old code; `x100-core` `inbox` keeps arrival
    order across a lost turn. Mutation, run and restored: no sort in `Inbox::waiting` fails both. With the fix the
    eval test passed 30 runs of 30 alone (in 23 of them the ids sorted against arrival, and every turn was given
    its items in arrival order), and the whole of `x100d/tests/access.rs` five of five; every test of `x100-core`
    and `x100-orch` passes, and the saved logs replay. In a run of every `x100-tui` test, `daemon_settings.rs`
    `running_without_a_sandbox_asks_before_it_turns_on_from_the_page` failed once at its last line (the setting
    read back still on after the row showed Off), then passed three times alone; not traced, and it reads no
    inbox. The whole workspace was not run.
The marketing site at `https://x100.dev` is deployed by hand through Homebox, not through x100.
  **Verified and landed, 2026-11-20.** A Sonnet verifier failed the first round on test gaps and one fault, with no
  breach found (nothing but the builder made a path visible; 60 and more paths that must never be granted were
  refused): an unquoted `@` with a space granted a shorter sibling path read-write, and the daemon's refusal of the
  data directory and the project's folder, grants in the check's and the objective's sandboxes, and the look again on
  Approve each broke no test. Round 2 answered all of them; a narrow Sonnet verifier passed it, with its own mutation
  of each point failing a test and the first verifier's throwaway cases still holding. On `main` the orchestrator's
  whole-workspace run with round 2 staged had one failure, round 2's own objective test, which then failed 1 run in 5
  alone: round 3 traced it to the order a turn's items were given (an `arrived` map in the project loop could lag the
  state, and ids made in one millisecond sort at random), so the project lead took up a reflection in place of round 2's task
  and the round never ended. Items now reach a turn in the order they arrived in the log. The orchestrator read round
  3's change (the inbox is folded state only, never stored), removed its sort and saw
  `items_delivered_together_reach_the_turn_in_the_order_they_arrived` fail, and restored it. With all three rounds
  staged on `main` at `a3552d7`, the orchestrator's run with browser, sandbox and session-bus tests forced on: 1,200
  passed, 1 failed, 16 ignored; build, clippy and fmt clean. The failure, `x100-orch/tests/merge_review.rs`
  `checks_of_merges_into_the_same_branch_run_one_after_another_on_what_landed`, passed 20 of 20 alone; R16 changes
  only what a check's sandbox is shown, not how checks into one branch queue, so it is listed under [Known flaky
  tests](#known-flaky-tests-not-traced) and is being traced. Not verified on macOS.

## The owner's goal of 2026-11-12: met

"A working GPUI that matches the demo version with integration/e2e test working in full on a simple project."

- **The test:** `X100_REAL_LOGINS=1 cargo test -p x100-app --test real_e2e -- --ignored --nocapture`. The app with
  no display, a real `x100d` on the real clock with default settings, the builder's local logins. It types "Create
  a todo app as a proof of concept, with a small backend API ..." into the first-run box and waits for the project lead's
  final report. It checks: a reply in the chat, a BRD, the task Done, `index.html` on main with an input, a list
  and a `fetch(`, `server.js` on main keeping `todos.json`, agents the project lead started, the project lead on a terminal driver
  with recorded chunks, spend in Budget, the driver choice and report in the Log, nothing left running, and in
  headless Chromium, against `node server.js`, a todo that survives a restart of the server. The runs below used
  the brief before 2026-11-14: one `index.html` keeping its todos in `localStorage`.
- **The orchestrator's run**, on the Codex login only (`claude` taken off the path, since the Claude login was at
  91% of its five-hour window): passed in 60 seconds. One turn on gpt-6-luna at Medium, 21,594 input and 2,258
  output tokens, 0.0042 dollars at list price. The project lead worked alone. `index.html` (5,326 bytes) and the BRD are on
  main. No process left.
- **The subagent's runs:** a full pass on Claude Code (claude-haiku-5-5, 21 seconds, one turn), and two runs of the
  real window on Codex for `crates/x100-app/screenshots/e2e/`. A further Claude Code run was stopped by the usage
  guard when the Claude login passed 90% of its five-hour window. 4 turns and about 29 model requests in all.
- **Real turns on a maintainer's logins up to this point, everything counted:** Claude Code 6 turns, Codex 7
  turns. Part two came after this count.
- **Part two, 2026-11-13,** with `capture-e2e.sh` on a maintainer's logins, about four minutes, all on Codex
  (gpt-6-luna). "hi", the todo brief, `index.html` on main. Then Homebox connected by "Use local" and GitHub by the
  local `gh`, and "Add a 'Clear completed' button, then deploy it with Homebox.": the project lead made the edit, reported,
  asked for the deploy, the held action was approved, and the deployed page answered 200 with the button. The run
  created a private GitHub repository, a Homebox project and a Homebox key. The first attempt stalled when the project lead
  looked for an existing Homebox project to link; the guide and `link_project` now say a deploy with none named
  needs no link. The orchestrator's run after that change: 673 passed, 0 failed, 15 ignored. A Homebox key from
  the first attempt also remains. The capture shows personal account details, so it is kept outside the
  repository.
- **Not shown:** a team. The brief is small, so the project lead worked alone, as rule 4 allowed until 2026-11-14. Leads and workers have met
  only scripted and fake models. The final code was not confirmed end to end on Claude Code, and Claude Code did no
  work in part two. `cleanup-e2e.sh` has not been run against a real Homebox.
- **Rough in the real window at the time:** a terminal driver's screen was scaled down and hard to read at 1400 by
  900 (since changed: the terminal is never shrunk). On Codex the project lead's first chat line arrives only when the turn
  ends, after the report card.

## Open questions

- **Decided by the owner on 2026-11-28** (builder msg_01M8JNBADW5A78DSWXJB1QFDVZ, accepting the project lead's 14
  recommendations): each is marked **decided (owner, 2026-11-28)** where `PRODUCT.md`, `ARCHITECTURE.md` and
  `docs/BENCHMARK.md` state it, and is gone from this list. Lead roles: the project lead invents any role with a short
  charter. Skills are shared across projects with the builder's approval per project (a rule; building it is a
  later task). The category is "agentic management environment". R7's eight review defaults, R3's reshape bounds
  (but the $1 lead minimum, below), reshaping under pause or stop, R8's pause, stop and needs-you choices, R2's
  reflection defaults and R6b's roadmap stand as built. The project lead's rating rates each new task of the builder's,
  not only the first message, and only while the chat picker is on Automatic (built). The pilot spends $150 with
  no decision model (not built
  yet: see `docs/BENCHMARK.md`, "The pilot, prepared and not run"). The Preview tab on Linux stays a link unless
  the builder installs `libwebkit2gtk-4.1-dev`. Unanswered messages keep the reminders and the notice; a message
  that asks nothing ("No reply needed") never counts as unanswered; at the limit the builder is only told (built).
  A wait on something that has already happened is over at once, its answer saying what happened (built).
- **Not built: a branch per builder task for the project lead.** The owner wants each builder task's work to
  reach main on its own. The project lead still merges every lead's accepted work into its one branch, and its
  report on any builder task merges that whole branch into main. Giving it a branch per builder task needs
  more than the leads' and workers' change did: the project lead never writes, so its task branches would be refs
  with no worktree, which `branches::land` cannot move today (it fast-forwards a worktree); its settled ref
  and own-changes check would stay on its own worktree; its own branch would still have to take the
  accepted work, or be refreshed from main, so it can read and run what its leads made; and its branch for
  a builder task would be made when it takes the task up, so that `branches::branch_task` finds it for the
  leads' tasks under it. A test would have two builder tasks each land on main alone, in either order.
- **Pending, the owner's: the least budget for a lead the project lead adds (R3).** The owner kept R3's other bounds on
  2026-11-28 and left the $1 minimum (`CHIEF_LEAST_BUDGET` in `x100-gate`) to the Usage task
  (tsk_01M8HHRC81618E1X90V92GTY25).
- **Pending, the owner's: which models a new project allows its project lead.** R5 chooses the project lead's model by tier from
  what the builder allows, but a new project still allows only each terminal harness's cheapest model,
  claude-haiku-5-5 and gpt-6-luna, both below the mid tier (`x100d/src/defaults.rs`, outside R5's crates). So out
  of the box every rating falls back to the small tier, and the Log line for the project lead's first driver says the
  builder allows nothing on the rated tier. Allowing each terminal harness's mid and top models by default would
  let the rating choose; on a subscription login they cost nothing extra, though budgets count them at list
  price. R5 also places gpt-6.1-terra below the mid tier by its price, half Sonnet's. The verifier confirmed
  the fall-back with the real catalogues: a default project's project lead runs on the cheapest model at the rated
  effort, so a hard first message means Max on Haiku for the whole project. The coordinator's recommendation of
  2026-11-18: allow each terminal harness's mid and top models by default, since the plan's words are "the mid
  tier at least"; it left the default alone because it changes what a new project may spend. Settled by the
  builder on 2026-11-27: a project allows harness accounts, not models, and a new one allows every login harness
  found, so the rating chooses among every model each offers.
- **Pending, the owner's: the benchmark.** `docs/BENCHMARK.md` is the orchestrator's recommendation of
  2026-11-17 for showing whether x100 meets its mission: a hill-climbing track after Evolving Agent Teams, with
  x100 against itself with evolution off as the first comparison, and two smaller tracks for running the fleet
  and for learning across tasks. All of it is proposed and none of it is built.
- **Pending, the owner's: the benchmark's runner (R4).** Choices R4's builders made for the owner, each marked
  **proposed** in `docs/BENCHMARK.md`:
  - Solo runs outside x100, as one harness on x100's driver, sandbox, vault, proxy and gate rules, rather than as a
    project lead told to form no team, which nothing would enforce: the project lead always works through a lead.
  - The suite has 25 scenarios, not about 60, each checked by hand against a reference solution.
  - Rounds without an objective (the objective removed by the owner, 2026-12-09): the runner scores main each
    time the team comes to rest and sends the project lead the score as the builder's message, the text solo is
    given as its next turn's input.
  - The operator script's answers: "High risk only"; one fixed sentence for a question; held actions denied
    (for solo, its requests out that would be held); held merges approved; a fixed nudge for a task given up or a
    message left unanswered; lead and lab budgets left to the project lead.
  - A run killed part way starts again from nothing rather than resuming.
  - At the budget the runner scores once more if anything was spent since the last score.
  - Rounds scored past the budget are kept in the record and left out of every number.
  - The suite's waiting (rewritten in round 2): the scorer waits on the page's own work, not a fixed patience. A
    step that acts waits until the page has nothing in flight and has not changed for a tenth of a second; a
    check fails once the page has nothing in flight, no timer of a second or less, no animation frame and no
    change for three tenths of a second; fifteen seconds bound a page that never rests. No failed scenario is
    played again. Checks look only at what is drawn.
  - The pilot's solo arm (rewritten in round 2): its key in a vault of the run's own, never in its environment;
    its way out the vault's proxy; every request but the provider's put to the gate's rules at the operator's
    level with no decision model connected. That is equal to the x100 arms since the pilot's daemon has no
    decision model connected either, as the owner decided on 2026-11-28.
  - Evolving keeps "after accepted work" on, as a new project does.
  - New in round 2: a pilot's suite is held outside every git checkout and made by hand from the public one, with
    the same scenario names and other data; `--pilot` refuses any other, and a suite whose scenarios differ by
    name is refused as another task's.
  - New in round 2: a score above the suite's size or below nothing is refused as a broken eval's, not clamped.
  - New in round 2: the brief now says the heading is an `h1`, ids count from 1, the author may be left out,
    `#books` and `#on-loan` hold only their items, and no button is ever disabled.
  - New in round 2: the check's test runs on a small task of its own, the product build with one scenario per
    part of the reference solution and the team script's score thresholds rewritten to match, its four runs at
    once; the product build's suite is proved apart, part by part.
  - New in round 3, with R7 on main: both x100 arms set which merges wait to none, stated rather than left to
    follow "High risk only" (which gives the same), so a later build's reading of an unset rule cannot change a
    run; and no check command, so the score is the runner's eval alone. Held merges would be approved unread,
    so holding them would only add acts and waiting to the x100 arms. A check that could not run, which cannot
    arise without a check command, has no rule in the product build's script and would end a run blocked.
- **Pending, the owner's: the helper's memory.** Spike S2's subagent measured about 260 MiB PSS (160 MiB
  private) while the helper runs. As built (UI3), each page shown has a
  helper of its own, hidden but loaded while other tabs show, and four at most run in the whole app: the one shown
  longest ago is stopped, and its page loads again on return. A lower number would free memory at that cost.

- Open question 2 in `PRODUCT.md` is built on its answer: team changes need the builder's agreement. Its questions
  1, 3 and 4 were decided by the owner on 2026-11-28.
- Which program the project lead gets is decided by a price tie between Haiku and luna, broken by harness id, so it differs
  per machine.
- Claude Code on a subscription wrote the one-hour cache, while the model table assumes five minutes for price and
  warm period.

## Known limits

- **Sandbox (M10, M11):** a driver can read the token of the login it runs on, and in a Codex or Antigravity
  login directory it sees entries made after its sandbox and can make new ones (see ARCHITECTURE, "What a
  sandbox shows of a login"). A driver can read every committed object of its project, and with
  `run_without_sandbox` on it can write any branch. The proxy refuses literal loopback but not a name that
  resolves to it, so a driver could reach a local Homebox port (where it holds no key). Process logs inside a
  sandbox and bytes given to `add_file` are not redacted. A process that exits by itself is not recorded as exited.
- **Gate (M12):** at "Every decision" every tool call is held, `wait` and `report` included.
- **The whole-workspace run's length:** the replay of saved logs (`cargo test -p x100-store --test stored_logs`) takes
  about eleven minutes in a debug build, most of a whole-workspace run, and grows with every set of fixtures a
  milestone saves. Nothing has been done about it; it is one for the hardening milestone.
- **Sandbox port mappings:** the daemon takes the sandbox's helper program from beside its own executable and checks
  only that it is there. The tunnel ignores a frame it does not know, so an older helper beside a newer daemon would
  drop the request to stop listening without a word, and the fault fixed on 2026-11-18 would come back; nothing checks
  the two were built together. Two drivers of one agent overlapping in a handoff, and a daemon restart with a driver
  live, are not tested for their mappings.
- **What needs the builder, pause and stop (R8):** a merge waits for the builder as the project's review setting
  says (R7), and a check that could not run is listed too. A stopped task is
  started again by the same agents; handing it to someone else is its delegator's, by delegating the work anew,
  and the stopped task stays listed until it is started again. A harness process that itself ignores SIGTERM
  is ended by the supervisor's SIGKILL in `x100-harness`; R8's tests show a command that ignores SIGTERM ending,
  not a harness. Requests on one connection are answered in order, so a stop sent behind a slow request on the
  same connection waits for it. The list is worked out again for a project on each of its events, a pass over
  its actions, chat, agents and tasks; not measured with many busy projects. A program gone from where the daemon
  found it is told apart by a driver's start and blocks its harness, shown by tests of the driver and the
  orchestrator, not through the daemon: under the sandbox a run with the fake harness taken away also failed
  with exit 1 before the check saw it. A credential added for anything unblocks a harness refused its key, since
  the log cannot say which credential is which harness's; the next failure blocks it again. Once the loop has
  chosen a driver to start, nothing looks at the pause or a stop again before that driver's first turn, so one
  that lands during a slow sandbox or harness start does not hold it; only the wait for a rating is looked at
  again, and no test stages a slow start. Hosted CI has not run since it was changed to install `dbus` and
  require a session bus on Linux.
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
- **Evidence:** a feature that changes only a page's script, not its markup or styles, needs no recording. A
  recording of an app split over two exposed addresses reaches only the one it starts at. A recording's card in
  Files is dark for a few seconds while a debug build decodes the GIF. Not verified on macOS.
- **Capacity (R9):** the queue's order holds within a project; across projects, freed room goes to whichever
  project asks first. The usage thresholds are guesses until a real login shows what one turn uses of a window.
  What Claude Code's `StopFailure` and Codex's `usageLimitExceeded` carry at a real limit, and whether Claude
  Code's status line is current at a turn's end, were not seen: no real login was used. The disk floor stops new
  drivers but not a build already running. Not verified on macOS (memory from `sysinfo`, disk from `statvfs`).
  A limit message is read loosely where its form is unusual, and each such case falls back to the one-hour
  wait: "1,000 minutes" reads as no delay, "5.5 hours" as 5, and a message naming two windows takes the window
  from one and the time from the other. A project lead with no task that hits a limit has no test of its own. The
  test that restarts the daemon on the real clock takes about a minute and allows 20 s for the queue to form.
  The Budget tab's bars for memory and disk show no mark at the floor.
- **Task tree (R6a):** a builder's message the project lead leaves unanswered is handled by the coordinator's
  rule, which the owner kept on 2026-11-28. A project lead that keeps ignoring one gets as many reminders as a
  stalled task gets nudges, and then the builder is told in the chat; the request itself is still not opened as
  work. A project lead that holds a task is taken to have folded the message into it, so a message it ignores while
  waiting on a lead brings no reminder; the report on that work is the answer. A project lead that reads two
  messages and answers one is taken to have answered both. A message needs no reply only if it says so in
  words (`x100_core::message::asks_nothing`): one that asks nothing without saying so, met with silence, still
  costs up to three turns of the project lead's and ends in a notice. A project lead that ends a turn with text only, and
  no `message`, counts as not having answered, since a turn's own text never reaches the chat. Nothing keeps
  the guides, the start pack's fixed lines, inbox wording and refusals free of runs of spaces; the test covers
  tool and schema descriptions.
- **Roadmap (R6b):** what the builder folded and collapsed is kept per project while the window or the terminal
  interface runs, and not across a restart (a default for the owner to confirm). The comment box answers no comment in
  particular: a builder's comment never carries `in_reply_to`. A task stays Promoting only while its merge runs, so
  the scripted run that the window and terminal tests use holds no task in that status; the client's test folds one.
  In the terminal interface a recording in a task's thread says how many comments its file has, and the file's thread
  is opened from Files. The app's window, open while a burst of events arrives, takes them in at the session's own
  pace: 1,500 events in 5.5 s in a debug build with the Tasks tab closed, which is the cost of the list of what needs
  the builder, not of the tab. Not verified on macOS. The app's rows for tasks that have left the list are never
  dropped, a small leak nobody sees. An empty comment is ignored without a word in both interfaces. No test gives the
  first frame's decoder a corrupt, empty or very large GIF. A finished project's tab is empty but for the count of
  finished work and Show.
- **Signals and reflection (R2):** "corrected" and "steered" are read from when the builder wrote, not what, so
  thanks after a report reads as a correction. A steering comment is read the same way: by where the builder
  wrote, and an answer in a thread is no signal whatever it says. x100 records no kind of task; position and
  effort stand in for one when cost is weighed. A turn's cost goes to the task its agent held as current when
  the turn began, so a reflection handled in the same turn as another task is charged to that task. Nothing
  but the project's budget bounds what reflection spends: one runs at a time and none starts without a new
  signal. Old projects have every trigger off,
  as their logs meant. The open choices are under [Open questions](#open-questions).
- **The project lead's rating (R5) and the project lead reshaping the team (R3):** both are gone since K5b1
  (the rating by the owner's answer Q8, 2026-12-08; the team by the owner's plan of record, 2026-12-05, section 15),
  so their limits no longer apply.
- **Review before merge (R7):** a merge an earlier build fast-forwarded stops the walk for a line's writer, whose
  task's assignee passes the comment on. A removed line's remover is found by reverse blame and the child commit that
  drops it; a line removed in a merge's own conflict resolution goes to the task whose merge it was. A removed line
  of a renamed file cannot be commented on, since the clients name it by its new path. Only the root
  `.gitattributes` is read for generated files, with its plain patterns. Stop everything lets a running check end
  rather than killing it. Two checks at once on a machine is a constant, not a setting. Merges into one branch are
  checked in the order their checks were asked for. The check's time on the fake clock reads "<1s". The diff of a
  merge into a project lead's or a lead's branch is read against its settled work. A check command that exits 126 or
  127 is read as one that could not run, since those are the shell's codes for a program it could not run or
  find, so it goes to the builder and the assignee is not told; a suite that exits 127 itself is labelled the
  same, and the list's item and the thread say both ("exited 127: the command was not found, or the command
  itself exited 127"). The merge does not land either way. A merge made again on a moved target is compared with
  the change approved by its patch with three lines around each hunk, so an edit near a hunk asks for a second
  review even where it changes nothing the hunk means. A git call that stalls while the project's writer holds
  its lock, such as a merge landing, holds every read of the log and `merges.diff` until it ends (the third
  verification, with a stalled `git merge --ff-only`); nothing is lost, the clients wait. A lead or the project lead
  cannot have a line of its own in a merge: changes of its own in its worktree stop its accept and its report, so
  every line a merge brings was written in a task below it, and a comment on a line goes to that task's worker.
  The identity of a change still reads the repository's own attributes from its working tree, so editing
  `.gitattributes` there between the review and Approve can make the same change read as another and hold it
  again; it never makes two changes equal. Not verified on macOS.
- **A wait on what has happened already (the owner's decision of 2026-11-28):** a wait on a merge that ended, a
  report that came, a reply, a decision made or a job that fired is carried out and over at once, its answer
  saying what happened, and its agent gets an item that the wait is over. Only a wait on what can no longer
  happen (a job cancelled) is refused, as become impossible, and a turn whose only wait was so refused still
  counts as one without progress. The item that the wait is over says only that it is, not what came of it: the
  wait's answer says that.
- **The benchmark's runner (R4):** with the objective removed (owner, 2026-12-09), a round of an x100 arm ends
  when its team comes to rest and the runner has waited its quiet time (3 s on the fake harness, 30 minutes on a
  real one), so a real run waits that long before each score. Hosted CI: `.github/workflows/ci.yml` sets `X100_REQUIRE_SANDBOX` and `X100_REQUIRE_SESSION_BUS` on Linux but not
  `X100_REQUIRE_BROWSER`, so as it stands R4's browser tests run on the hosted Linux runner if a browser is found
  there (GitHub's Ubuntu image carries Google Chrome at `/opt/google/chrome/chrome`) and fail if it does not start
  inside bubblewrap, and skip with a note if none is found; on macOS they skip, since there is no bubblewrap. The
  tests that need neither (the report's numbers, the brief against the suite, the pilot's refusal, the unit tests)
  run on both. Nobody has run the workflow on R4's branch. The solo agent's commands are not put to the gate, a
  request out is judged with no decision model, and the run's budget interrupts its turn: the full list is in
  `docs/BENCHMARK.md`, "The arms". `x100-bench`'s `team.rs`, `score.rs` and `report.rs` are over 600 lines.
- **x100 builds x100 (R12):** what the first part left, each with what is recommended.
  - A reflection's driver failures fail the builder's task. A reflection is the project lead's current task only while it
    holds no other (`fold/project/signals.rs`), and a driver that fails three times reports the agent's current
    task failed (`x100-orch/src/project/takeover.rs`, `failed`), so a project lead whose reflection turns fail beside
    the builder's task sends the builder's task back failed while the reflection stays open. Seen in round 2 in
    the app's `lab.rs`, whose script's reflection could not run; not fixed, as it is R2's design. Recommended:
    the failure goes to the task the failing turn was given.
  - The fake harness runs an agent's commands with no `HOME`, so two of R12's tests fail in a worker's run of the
    suite ("a home: NotPresent"); they pass in the check, which has one. A real harness gives its agent a home.
  - Tests that cannot run inside an agent's or a check's sandbox: the recorder's and the app's evidence tests need
    a browser, and the only one on this machine is a snap, which cannot start in a user namespace; the container
    backend's tests need Docker's socket, which no sandbox may see since it is root on the machine; and the
    sandbox tests that reach the machine's own network find none, since the sandbox has loopback alone. With
    `X100_REQUIRE_*` set they failed, and without it they passed quietly as skipped, until 2026-11-28, when failing
    became the default (see the entry at the top). The check names them with `--skip`, as `docs/DOGFOOD.md` does,
    and they stay with the orchestrator's run on the host and with CI.
  - A Unix socket's path is at most 107 bytes, and an agent's worktree is 47 characters deeper than the
    repository. The daemon tests put sockets under `target/tmp`, so a repository at a path longer than 22
    characters fails them in a worktree. Recommended, and in `docs/DOGFOOD.md`: a clone at a short path.
  - A long command: a driver that waits on one it started is taken over after six stall timeouts (30 minutes by
    default), and Claude Code ends a command of its own after ten minutes at most, by its documentation, not tested
    here. Recommended: the builder raises the stall timeout, and the suite runs as the check or with
    `start_process`.
  - x100 has no Close for a project: the builder removes its worktrees, branches, refs and exclude line by hand
    (`docs/DOGFOOD.md`).
  - The machine's room measures the daemon's data directory and the projects root, not a project opened on a
    folder on another disk. Recommended as the first milestone of the real run (`docs/DOGFOOD.md`).
  - The git directory, `config` included, is shown read-only to every agent: a remote whose address holds a
    password would be visible. None of this repository's does.
  - No cache shared between agents' builds, and no quota on a running build: the build room is reserved before a
    driver starts, not enforced while it builds.
- **Files over 600 lines:** `desk.rs`, `pack/mod.rs`, `team/mod.rs`, `settings/mod.rs`, `driver/mod.rs` (613) and
  two integration test files.

## Known flaky tests, not traced

Each failed under heavy load and passed alone.

- `x100-mcp/tests/builder.rs`, `a_daemon_gone_or_of_another_build_is_never_answered_from_the_last_snapshot`:
  panics at line 1445 with the "daemon now runs another build" message, after the restarted daemon is resumed by
  another client. Not a stale binary: the test's own build check passes first. On main 0e06b00e (a `git archive`
  built apart) it failed 10 of 24 runs of `cargo test -p x100-client -p x100-app -p x100-tui -p x100-mcp -p x100-store
  -p x100-core a_daemon_gone`, 9 at line 1445 and 1 with no result read; on the cards branch bd2fba16 it failed
  4 of 24 of the same runs. Passes in the whole-workspace run more often than not. Not traced; a guess, not shown:
  the loop at line 1444 tolerates "connection lost" and "paused" only, while the client's retry after a refused
  build waits up to 2 s, so a call before the next retry still says "another build".
- `x100d/tests/capacity.rs`, `twenty_agents_run_a_scripted_project_to_the_end_within_the_caps`: "the project
  did not finish" at line 564, also when run alone. Found on 2026-12-01 while building T-210, and present before
  it: on d76fda8d it failed 3 runs in 8 alone, and on T-210's build 7 in 18 (a
  whole-workspace run, then 1 alone, 5 alone, 3 at once and 8 alone: 1, 1, 0, 0 and 5 failed). Each time one worker's single driver
  stays Running with its part's task in progress, nothing failed, and the rest of the project done. Not traced.
- `x100-orch/tests/merge_review.rs`, `checks_of_merges_into_the_same_branch_run_one_after_another_on_what_landed`: at
  line 1904, "one after another", the two checks' times overlapping, the one holding both files having started first.
  Once in the orchestrator's whole-workspace run on 2026-11-20 with R16 staged, at a load of 3 to 6; 20 passes alone
  after. If real, two checks into one branch ran at once, which R7 forbids: being traced.
- `x100-app/tests/looks.rs`, `the_ceo_is_drawn_like_its_leads_and_its_look_changes_from_its_page` and
  `the_primary_actions_are_glass_buttons`: timed out at `common/mod.rs:285`, the scripted Fernleaf run settling
  before any window opens, in R1's verifier's whole-workspace run. R1's UI subagent reproduced the timeout on
  the commit before R1 (`8f4279e`) at a load average near 21; at loads of 6 to 9 the tests took 5 to 13
  seconds on that commit and on R1's alike.
- `x100d/tests/memory.rs`, the thousand-notes test: the search step got "ok" in place of the note. Once in a
  whole-workspace run on 2026-11-13; five passes alone after.
- `x100-app/tests/real_e2e.rs`, `the_same_run_goes_through_on_the_fake_provider`: in headless Chromium a todo
  added before a reload was lost after it. Once in a whole-workspace run on 2026-11-13; three passes alone after.
- `x100d/tests/sandbox.rs`, `every_driver_runs_contained_in_its_agents_sandbox`: no "fetched" reply within the
  wait. Once in a whole-workspace run on 2026-11-14, where it took 31 s; six passes alone after, under 2 s each.
- `x100d/tests/process.rs`, `a_driver_killed_with_the_daemon_during_its_handshake_is_reaped_on_the_next_start`:
  two processes still running. Once, in a subagent's run.
- `x100d/tests/terminal.rs`, a Codex test: no chunk reported during a turn. Once, in a subagent's run.
- `x100-app/tests/window.rs`, `the_first_message_creates_the_project...` at line 254. Once, in a subagent's run.
- `x100d/tests/expose.rs`, `at_every_decision_nothing_listens_until_the_builder_approves`: the fetch of the
  exposed page at line 424 did not return the page. Once in a whole-workspace run on 2026-11-14, with a second
  agent's build running beside it; three passes alone after.
- `x100d/tests/sandbox_real.rs`, `a_codex_driver_is_contained_and_its_server_outlives_it`: the next driver's
  fetch of the first driver's server was not in its results (line 178). Once in a whole-workspace run on
  2026-11-17, with another agent's builds running beside it; three passes alone after.
- `x100d/tests/handoff.rs`, `a_daemon_call_in_flight_when_its_driver_dies_takes_effect_once`: the drivers after
  the crashed one were not the one expected (line 269). Once in a whole-workspace run on 2026-11-15, in the
  project-lead-through-leads subagent's run; its file passed twice alone after. The test's scenario was not changed.
- `x100d/tests/expose.rs`, the same test as above, failed the same way once more in that run, and passed twice
  alone after.
- `x100d/tests/sandbox_real.rs`, the same Codex test, failed another way in R9's second verification on
  2026-11-17: "codex app-server did not open .../app.sock", then a 138 s timeout, with the load average at 11
  to 19; three passes alone after. `expose.rs` above failed in that run too, at line 424.
- `x100d/tests/sandbox_real.rs`, `a_claude_code_driver_is_contained_and_its_server_outlives_it`: the next driver's
  fetch of the first driver's server was not in its results (line 178), as in the Codex test above. Once in the
  whole-workspace run of R8 rebased onto R2, on 2026-11-18, with another agent's build beside it; three passes
  alone after. Both line-178 failures, by reading and not reproduced (2026-11-18): the test took its server's port
  from the host's own range and freed it, so a driver's route could be given that port and mapped inside before
  the server listened there, and the server could not start. The test now holds a port below that range, as
  `sandbox.rs` does; see "A driver's addresses stayed mapped" under [Resolved incidents](#resolved-incidents).
- `x100-harness/tests/codex_terminal.rs`, `codex_in_a_terminal_reports_each_provider_error_as_the_right_failure`:
  "codex app-server did not open .../app.sock". Once in the same run, and once in R1's round 2 run; three passes
  alone after.
- `x100d/tests/memory.rs`, `remember_and_load_skill_round_trip_through_the_files_and_each_is_a_commit_and_an_event`:
  the project lead's report was missing (line 306). Once in a whole-workspace run on 2026-11-17, minutes after the
  machine restarted; the thousand-notes test above failed beside it, and the file passed three times alone.
  Once more while R6a's fixtures were saved, at a load average of 42; three passes alone after. The test takes
  the last of the project lead's replies by id, and ids made in the same millisecond do not sort in the order they
  were made.
- `x100-app/tests/evidence.rs`, `a_recorded_page_shows_in_files_as_evidence_of_its_task`: "the builder's task is
  done: Timeout" after 60 s (line 121). In whole-workspace runs on 2026-11-17 at load averages of 10 to 42, in
  three different runs; alone it takes 10 to 30 s and passed 14 of 15 times. R6a's first verification hit it
  once more, at a load average of 10 to 22, and it passed five of six times alone. R2's first builder's run hit
  it once more, and it passed alone after. Traced 2026-11-18 (branch `flake-trace-2`), not fixed: the run is
  bound by fsync on the shared disk. With four `dd` writers on the disk it failed 20 of 24 runs, eight at a time;
  with 40 busy loops (load 75) and no writers, 0 of 24; 16 at a time at load 17, 0 of 48. Under the writers
  `strace` showed the daemon's event commits (`synchronous = FULL`) taking up to 11 s each and about 50 s in all,
  and snap Chromium's profile and `git` waiting on the journal as well. Four runs side by side under the writers
  stalled and went on at the same moments. The failing dumps stop at different points, most while the worker's
  page was recorded, and the one log followed past the timeout finished the task. With the daemon's data on
  `tmpfs` the event commits stopped stalling, and the recording still took about 35 s. The test now prints the
  project on a timeout.
- `x100-sandbox/tests/contract.rs`, `container::a_served_port_is_reachable_on_the_hosts_loopback_only`: the page
  read "from a" where "again" was expected (line 591). Once in a whole-workspace run on 2026-11-17 at a load
  average near 40; three passes alone after.
- `x100-app/tests/integrations.rs`, `homebox_and_github_connect_from_settings_and_a_project_is_linked`: a control
  moved between mouse down and up (line 75), the case its earlier fix reports at once. Once in a whole-workspace
  run on 2026-11-14, with a second agent's build running beside it; three passes alone after.
- In R6a's builder run on 2026-11-17, with other agents' builds beside it and the disk near full:
  `x100-app/tests/tabs.rs` (three tests, the scripted run did not settle in time),
  `x100d/tests/handoff_restart.rs` (two tests, a report not in time) and `x100-store/tests/crash.rs` (the child
  rarely got anywhere before it was killed). Each file passed alone right after. `x100-store/tests/crash.rs` again
  in R4 round 3's builder run on 2026-11-19, with another builder beside it; 3 of 3 alone after.
- `x100-app/tests/window.rs`, all three tests: the scripted run did not settle within 60 s (`common/mod.rs`
  lines 286 and 351). Once in R2's rebased whole-workspace run on 2026-11-17, at a load average near 15 with
  another agent's builds beside it; three passes alone after.
- `x100-app/tests/agent_terminal.rs`, all three tests: the screen was never drawn and the view did not settle.
  Once each in R2's first builder's whole-workspace run on 2026-11-17, with other agents' builds beside it; all
  three passed alone after.
- `x100d/tests/handoff_planned.rs`, `a_driver_below_its_agents_narrowed_range_hands_off`: "no start pack for driver"
  for the driver after the handoff (`handoff/rig.rs` line 293). Once in the orchestrator's second whole-workspace run
  with R2 staged on 2026-11-18, with nothing else building; 127 passes of 127 after. A driver writes its pack to the
  transcript before it can act, so the driver the test took as the new one had not got that far, or never did. Not
  traced.

## Resolved incidents

- `x100-orch/tests/merge_review.rs`, `a_checks_whole_output_is_kept_as_a_file_of_the_project_its_end_alone_in_the_log`:
  the mid-run fold check compared event sequence 101 against live sequence 104 while the project was
  still appending events. The test now waits for the project to settle before the comparison.

One line each, kept because each changed something.

- **The owner's daemon started by a builder** (R12, 2026-11-19, 07:16): R12's builder ran a shell command whose
  unquoted here-document expanded a backquoted `x100` into a run of the installed `x100`, which found no daemon
  answering and started `~/.cargo/bin/x100d` on the owner's own data directory. The builder saw it 16 seconds
  later and stopped it by its process id with SIGTERM. It had started no driver (none was recorded and none was
  running) and the builder read nothing of the owner's data; the daemon's log files changed that minute, so it
  wrote something there, most likely its start and what it found installed.
  What changed: the builder's scripts quote every here-document.
- **"Text file busy"** (traced 2026-11-18, branch `flake-trace-2`): a test wrote a stand-in program and ran it,
  and while its write handle was open any other thread that started a program forked a child holding a copy of it
  until that child exec'd; the kernel refuses to run a file open for writing. Both `x100-preview/tests/helper.rs`
  tests failed so (lines 71 and 120). A thread that forks a child slow to exec while the script is open failed
  both 5 of 5. Every test that writes a program now goes through `x100-sandbox/tests/common/program.rs`, where
  `sh` writes the file, so the test's process never opens it; with the same slow fork during the write, 5 of 5
  pass. 4 of 800 failed sixteen at a time before, 0 of 800 after; 0 of 60 alone and 0 of 40 four at a time both
  before and after.
- **A driver's addresses stayed mapped in its sandbox** (traced 2026-11-18): the tunnel never stopped listening inside
  at an address it mapped. When a driver ended the host freed its route's port, and if the host gave that port to the
  next driver's route, mapping it failed inside with "Address already in use" and the driver failed. `sandbox_real.rs`
  failed so ("mapping 127.0.0.1:45038 into the sandbox"). A proxy made to reuse a freed route port failed both
  `sandbox_real.rs` tests in the one run made of it, and both passed in one run with the fix. Dropping a mapping now
  stops the listening inside (an `UNLISTEN` frame on the tunnel); a driver holds its route's and its harness's
  mappings for its life, and a process its route's. `contract.rs` `a_dropped_mapping_frees_its_address_inside` and the
  last driver's route in `sandbox.rs` hold it. The two tests whose server took a port the host had just freed hold one
  below the host's range. `sandbox_real.rs`: 0 of 60 alone and 1 of 40 four at a time before (that one "the server
  outlived its sandbox", not traced), 0 of 60 and 0 of 40 after.
- **A test read the client's copy before it held what a request did** (traced 2026-11-18): the daemon queues a
  request's answer at once and each log's events from a task of their own, and the protocol orders the two in no
  way, so an answer can arrive before the events it caused. `x100-tui/tests/reflection.rs` read a project its
  client did not hold yet (line 19), and `x100d/tests/gate.rs` read "approved" after the daemon had carried the
  call out (line 581). With every event notice held back 25 ms both failed every time. Tests now wait with
  `caught_up` (in x100d's and the terminal interface's test helpers) until the client's copy reaches the log
  position the daemon reports, and pass so; five more terminal interface tests of the shape use it. The
  reflection test: 1 of 60 alone and 1 of 40 four at a time before, 0 of 60 and 0 of 40 after. Still failing
  every time with notices held back, not traced: `x100d` `control.rs:603`, `expose.rs:424` (in the flaky list),
  `handoff_planned.rs:83` (both tests, one in the flaky list), `handoff_restart.rs:174`, `integrations.rs:83`
  and `:160`, `objective.rs:160`, `reshape.rs:676`, `:739` and `:829`, and `x100-tui` `agent.rs:212` and
  `tabs.rs:315`. The app's tests were not run so.
- **The three above, by a fresh verifier's run on `54f3809`, 2026-11-18: passed, with no must-fix.** Its four checks:
  build, clippy and fmt exit 0; 1058 passed, 0 failed, 15 ignored, at load averages of 4 to 15. With the sandbox and
  orchestrator sources of `b542be8` and the host made to reuse a freed route port, both `sandbox_real.rs` tests failed
  with "Address already in use"; with the fix and the same change both passed. With the drop of a mapping made to do
  nothing, `a_dropped_mapping_frees_its_address_inside` failed on bubblewrap and on Docker, and the daemon's sandbox
  test failed on the last driver's route. The two `sandbox_real.rs` tests passed 20 runs alone and 20 four at a time.
  By reading: only the host sends the new frame, the inside end removes only an address it listens at, nothing new is
  reachable, and no mapping is dropped before its driver, its process or its sandbox ends. With event notices held
  back 25 ms the reflection and gate tests passed with `caught_up` and failed without it. No assertion was loosened.
  What it did not run: two drivers of one agent overlapping in a handoff and a daemon restart with a driver live,
  which it checked by reading; the builder's reproduction of "Text file busy"; macOS.
- **The orchestrator's run on `main` with the three staged, 2026-11-18,** browser, sandbox and session-bus tests
  forced on, no `CHROME`, R7's and R4's builders working beside it: one whole-workspace run, at load averages of 10 to
  15. fmt, build and clippy exit 0; 1058 passed, 0 failed, 15 ignored, nothing rerun. The orchestrator corrected one
  sentence of the tracing subagent's entry, which said the reuse of a freed port failed both tests every time where
  one run was made of it. Not verified on macOS.
- **App integrations flake:** a test click is a mouse down and up with ready tasks run between, and a late answer
  moved the button in that gap. The test waits for both late answers, and a press now fails at once, naming the
  control, if it moved. 40 of 40 under load, 30 of 30 alone.
- **In-flight call flake:** the fake harness reported a tool result when the daemon answered, not when it read the
  answer. It now reports its own results as the real harnesses do, and a desk test with no timing proves the wait
  for calls in flight. 7 of 129 failures before, 0 of 120 after.
- **Sandbox test flake:** the test stopped the driver mid-turn, so the next driver never fetched. It now waits for
  a warm driver. The product was right. 8 of 33 before, 0 of 50 after.
- **A turn that waited was counted as one without progress** (traced 2026-11-18, branch `flake-trace`): the end
  of a turn judged "waited on" by the waits still open, so when what an agent waited for came before its turn
  ended, the turn counted as one without progress. At the daemon's limit of 3 that is a needless nudge; at the
  limit of 1 every x100d test sets, the task is reported failed. `signals.rs`
  `a_flat_climb_with_a_work_sent_back_reflects_on_its_stall_by_itself` failed so when the sent-back worker, warm,
  reported before Tech's turn ended: Tech's "Raise the score" failed, its next drivers replayed the worker's report
  with no current task, and the project lead had nothing to do with a failed report. In the code since M6a. A sleep after
  Tech's wait failed it 3 of 3 before and passed 3 of 3 after. The driver now counts the waits its calls opened at
  both ends of a turn; `x100-orch/tests/waits.rs` holds the case on the fake clock. 0 of 60 alone and 0 of 40
  four at a time after.
- **Sandbox test flake, again** (traced 2026-11-18): `every_driver_runs_contained_in_its_agents_sandbox` timed
  out on "the task is done". Its probe turn matched any input with "ESCAPE", and the task at the time
  used the first message as its title, so every project lead driver given that task alone failed on `{{input:Home}}`. The
  test passed only when the third driver's first turn also held Ops's report, a race between agents nothing
  promises. A sleep before Ops's report failed it 3 of 3. The probe now matches only the message, and the test
  prints the project on a timeout. 3 of 30 alone and 4 of 40 four at a time before; 0 of 60 and 0 of 40 after.
- **Both, by the orchestrator's run on `main`, 2026-11-18.** The orchestrator had seen the sandbox test fail 6 of 30
  runs alone before the fix (5 of 15 on `main` as R8 left it, 1 of 15 with R6b), and the climb test fail twice. With
  the fix staged: the new test in `x100-orch/tests/waits.rs` passed, and failed with the count of waits ignored in
  `turns.rs` ("a turn that waited is not one without progress"), restored after; the sandbox test passed 20 of 20
  alone; and the whole workspace, browser, sandbox and session-bus tests forced on, with R7's builder working beside
  it, was clean at the first run: fmt, build and clippy exit 0; 1056 passed, 0 failed, 15 ignored. What the tracing
  subagent left: when what an agent waits for has already happened, its `wait` call is refused, and a turn whose only
  wait was refused still counts as one without progress, since the agent was told and ended its turn anyway. Other
  scripted tests wait on something that can arrive within the same turn (`x100d/tests/waiting.rs`, `control.rs`,
  `x100-tui/tests/needs.rs`, `x100-app/tests/lab.rs`) and now pass for the right reason. Not verified on macOS.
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
- **No browser after an unclean restart:** on 2026-11-17 the machine restarted without shutting down, the
  user's systemd session failed as WSL started, and with no `/run/user/1000` snap Chromium would not run, so
  five browser tests failed. `loginctl enable-linger` for the user brought the session back. The recorder
  takes another browser through `CHROME`; `x100-app/tests/e2e` names `/snap/bin/chromium` and does not.
- **CI failures,** each fixed when found: a macOS app test that pressed Ctrl+C where macOS uses Cmd+C; a sandbox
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
- **A CI race, open:** after CI's first green run, the next push failed on macOS in one test,
  `two_clients_see_the_same_events`, a race in the test between two followers. It was recorded then as being fixed
  with M6a. No later entry records that fix by name; M6b records fixing "a race CI found on macOS" without naming
  the test.
- **Machines that cannot make a sandbox** (macOS CI): containment tests fail unless `X100_SKIP` names `sandbox`
  (then they print SKIPPED), and the rest run with `run_without_sandbox` on, by one rule in
  `x100-sandbox/tests/common/available.rs`. Simulated by hiding `bwrap`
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
  mid-slide; the file dialog seen on screen (the Windows session was locked; its window was found and closed
  through Windows' own calls instead); a terminal driver followed live in the terminal interface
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
- **2026-11-12. Push to the remote** after each accepted milestone. Allowed.
- **2026-11-12. Local subscriptions.** x100 must run the builder's local agents on their own subscriptions, as
  Orca, herdr and T3 Code do, each in a dedicated terminal reachable from the Team tab by drilldown. This replaced
  "API keys only" and added M3T and the two ways of running a harness in ARCHITECTURE.
- **2026-11-12. Cap per login:** at most 4 terminal drivers at once on one login, by default.
- **2026-11-12. The login inside the sandbox** may be writable.
- **2026-11-12. An agent's terminal** is for watching only, for now.
- **2026-11-12. Build M11 and M12 now**, with M10, which they depend on. Homebox follows in its place in the plan,
  not ahead of it.
- **2026-11-12. The agent view.** The terminal must be readable, not shrunk. A drilldown is the terminal filling
  the view, with the head and label in the top-left corner. No drivers, waiting, jobs and inbox table. Memories and
  skills hidden until M13. One "+" button for files.
- **2026-11-12. The project lead's messages to the builder** are an executive summary: the minimum, unless more is asked for
  or likely to be useful. This applies to its messages only, not to the driver's own output.
- **2026-11-12. Integrations.** Homebox is the first supported integration, with a project setting that links a
  project to a Homebox project, and project lead tools for x100's own actions such as that link. OAuth as much as possible,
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
- **2026-11-14. Preview inside the panel is v1.** The owner overruled the default that made Preview a link in
  v1: the page shows in the tab and is clickable. It is built on the operating system's web view in a separate
  process, and on Linux waits on WebKitGTK's development package (see [Open questions](#open-questions)). This
  changed PRODUCT's Preview, ARCHITECTURE's Preview paragraph and list of defaults, and V1_PLAN's scope.
- **2026-11-13. The licence is MIT alone**, in one `LICENSE` file at the root (6fe050a). Given to the site subagent
  directly; the orchestrator checked the commit, renumbered ARCHITECTURE's list of defaults and ran the workspace
  checks (672 passed, 1 failed under load, 15 ignored; see [Known flaky tests](#known-flaky-tests-not-traced)).
- **2026-11-14. The CEO is called the project lead; its direct subordinates are leads.** Every label, piece of copy,
  agent prompt and document says "project lead" ("Project lead" as a label). Code identifiers, protocol field names and stored
  event names keep `ceo`, so the wire format and the stored logs do not change.
- **2026-11-14. The desktop app has no "Raise a task" button.** "remove the "raise a task" button", given to the
  orchestrator. The button, its form and their two app tests are gone. The terminal interface's `n` and the
  protocol's `tasks.raise` are unchanged.
- **2026-11-14. A terminal driver's screen hides its program's input box.** "are you able to hide the text input
  and the "bypass permissions on (shift tab tp cycle)" text in the in-app claude / codex / other agent
  windows?", given to the orchestrator. Both interfaces leave out Claude Code's and Codex's box and the hints
  under it, live or ended; a harness or layout that is not known shows its whole screen. There is no setting.
  This changed PRODUCT's Team section and ARCHITECTURE's Interface section.
- **2026-11-14. A project's stored log stays readable by later builds.** "go with the recommendation", given to
  the orchestrator, after it found that the evidence change had left a real project's log unreadable: a report
  stored before that day has no `shown`, and the fold failed at row 600 of 712. `shown` now defaults to nothing
  shown. The orchestrator replayed a copy of that log with the fix through `ProjectStore::open`, and it folded.
  The test that replays saved logs from earlier builds came with R0 on 2026-11-17 (see Accepted milestones). This
  changed AGENTS.md's first rule and ARCHITECTURE's Store section.
- **2026-11-17. The roadmap to the mission, and x100 as the place its own work is done.** After the
  orchestrator's review of the design against the mission and its benchmark recommendation, the owner said
  "yes. run a loop with opus (builder), sonnet (verifier) agents to complete every part of the roadmap", and
  "the other subgoal for us - is to transition into x100 itself for work instead of this session". This added
  "Roadmap to the mission" to V1_PLAN and accepts `docs/BENCHMARK.md` as the benchmark.
- **2026-11-17. The Tasks tab is a living roadmap.** "the tasks list should function as a living roadmap - old
  / fully completed tasks are out of sight while currently-working and next-planning status tasks are visible,
  collapsable, and drillable (to see the thread/leave comments)", given to the orchestrator. It is part of R6
  in V1_PLAN, which is not built.
- **2026-11-18. The check command gates merges into main unless the builder chooses every merge.** "lets go
  with main only", given to the orchestrator after it showed what each choice costs for ten workers and a
  fifteen-minute suite: every merge, ten or eleven runs and 75 to 150 minutes before the last work reaches its
  lead; into main only, one run per merge into main. Round 2 of R7 had made every merge the default, from the
  plan's "before any merge"; it stays as a setting the builder may choose. This added a dated line beneath R7 in
  V1_PLAN, whose own sentences are the owner's of 2026-11-17 and stay, and changed ARCHITECTURE's and PRODUCT's
  "Review before merge", where the cost table now is.
- **2026-11-19. R12's second part runs once its first part lands; the benchmark's pilot waits for it.** "lets hold off
  on the bench until R12.2 is done, but proceed with R12.2 once R12.1 is done", given to the orchestrator after it
  described both runs: R12's second part is one small milestone built in x100 on a real provider, with the first
  milestone and the $40 budget `docs/DOGFOOD.md` proposes; the pilot is R4's three arms at $50 each.
- **2026-11-20. How R12's second part runs.** Asked by the orchestrator, the owner chose: a daemon of its own, built
  from `main`, on a data directory of its own, so the installed x100 and its projects are untouched; the agents on the
  owner's Claude subscription through local logins (M3T), not an API key, so it costs no money at list price but
  spends the subscription's usage windows; and the owner, not the orchestrator, talks to the project lead in the app, so what
  the builder does by hand is what gets written down.
- **2026-11-17. Tasks are meaningful work tied to specs, and evidence lives in their threads.** Typed to the
  R9 builder while the owner watched it work, and read by the orchestrator in that builder's record: "it seems
  like it is filled with minutia. I want tasks to represent meaningful work that is either directly related to
  a spec or is a subtask or descendant of a task that is related to specs. tasks should have comment threads
  and media/evidence (all evidence that is produced by agents should live in these threads)". It is part of
  R6a in V1_PLAN, which is not built.
- **2026-11-14. Windows is a target.** The desktop app and the terminal interface run as native Windows
  programs and reach a daemon inside WSL2 through `x100d relay`. Given to a subagent directly: "I do want an agent
  to work on Windows regardless. we should support Windows, Linux, and Mac eventually, using as much shared code
  as possible for state". This changed ARCHITECTURE's Interface and Protocol sections.
- **2026-11-14. The project lead and the leads always delegate.** They plan, route, delegate and verify, and
  workers do the work: a small project's project lead splits it among workers, a large one forms leads. After an
  ML Tutor run where the project lead wrote all the code and started nobody. Enforced by git, as ARCHITECTURE's
  "Delegation, the inbox and waiting" says: a project lead's or lead's own changes stop its report and accepts and
  never reach main. The end-to-end brief gained a small API, and the dry run splits it between two workers.
- **2026-11-14. The project lead works through at least one lead.** The owner: "lets have the CEO always focus on
  executive work and push him to delegate out to at least one lead - e.g. Tech (for a web app/tech project),
  Marketing, Data (for a data analysis project), etc so that the CEO can focus on task curation and interfacing
  with the user", and then: "one note about the project lead - he can still answer questions himself and use a coding
  agent when necessary to make decisions. but the distinction should be that he manages tasks but does not
  execute on them. and things like "answering the users question" arent necessarily tasks if its a short answer
  (dont pollute task space)". The project lead no longer starts workers, which replaces the small project's project lead
  splitting work among workers above. Enforced by a refusal at `delegate`. Whether a short answer opens a task
  is left to the nested-tasks work. This changed PRODUCT's rule 4 and its glossary, and ARCHITECTURE's
  "Delegation, the inbox and waiting".
- **2026-11-14. Evidence for finished work.** The owner: "when a new app has been built or a new feature shipped
  for existing app, a video/gif of the feature working (at least on a local environment) should be provided after
  the submission, this should be visible in Files". Built as ARCHITECTURE's Evidence section: the daemon records a
  GIF with a headless Chrome or Chromium when a worker calls `record_evidence`, a report on work that changed pages
  is refused without one or a stated reason, the project lead or lead reviewing it is told which, and Files plays each
  recording tagged with its task. Retention is left for later.

- **2026-11-14. A real file dialog and drag and drop.** The owner: "when you click + for a file it should not
  say "path to a file" it should show a file dialog. you shoudl also support drag and drop into the field". This
  added a decided line to ARCHITECTURE's Interface section and the platforms to PRODUCT's chat attachments.

- **2026-12-01. Infrastructure failures never give a task up.** After T-214 was reported failed because its
  drivers failed to start three times, the owner ruled that driver failures, of any kind, must not report a task
  failed: the agent is held and shown as stuck with the last error, tried again on anything new and by itself
  after a backoff (the cool-off, doubled, up to an hour), and a driver that cannot start is told to the
  delegator at once. This overrules ARCHITECTURE's default 7 and the proposed limit of three failures (T-210).

## Decisions that changed a document

**From the review before M0**, all in **proposed** parts:

- **Six state machines**, not five, as the architecture lists.
- **Task and Trial.** Task says what `report`, accepting and a failed merge do. Trial gained Stopped, which M14's
  check needs.
- **Driver.** Handing off is entered from Warm, since the turn ends first. "Live" is any state that is not final. A
  restart fails mid-turn drivers and ends warm ones.
- **Action** gained Carried out and Failed, so "a held action never runs before it is approved" can be stated.
- **Budget invariant.** Cost is known only after a turn, so: no turn starts once its budget is reached. The daemon,
  not a project lead turn, posts budget notices.
- **Missing tools added:** `review`, `set_budget`, `set_preview`, and the project lead's `read_log`, `read_memories` and
  `propose_change`. `form_team` is defined, and later team changes are always held.
- **Merging.** Accepting a task merges the assignee's branch into the delegator's. The project lead's report merges into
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
  (claude-haiku-5-5, gpt-6-luna) and no headless model, since a key can only come through the vault. The project lead's
  range is Low to Medium. Budget 50 dollars at list price.
- **What a real driver may do** is one setting in `x100-orch/src/spec.rs`, now allow-all inside the sandbox.

**From the real end-to-end run:**

- **A guide at the head of every start pack** (`x100-orch/src/pack/guide.rs`), one each for the project lead, a lead and a
  worker: answer first, write the BRD before building, a small project needs no team (since 2026-11-14 the project lead
  hands all work out), keep the progress note, end every turn with `report` or `wait`, use only ids you were
  given. Nothing had told a real model how x100 works; with it, both programs did the brief in one turn.
- **Workspace rules are told up front,** and a refused command reads as an instruction to write the files directly,
  not as an error to retry.
- **Tool schemas carry no example ids** a model could copy. "Share done" is a percentage from 0 to 100.
- **The Team tab** switches between an agent's own agents and its output, so the project lead's terminal stays reachable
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

Direct builder edits add task creation and field patches, person assignments and specification revisions to the daemon protocol and builder MCP. The single-command CLI lists tasks and has no matching specification reader. The new editing commands are exposed through MCP.
