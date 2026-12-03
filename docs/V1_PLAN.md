# x100 v1 plan

The milestones that build v1: what each builds, the crates it owns, what it depends on, the model that builds
it, and the check it must pass. Read it to see what a part of x100 had to prove. Which milestones are accepted,
and the evidence, is in `docs/STATUS.md`.

Revised 2026-11-11 with the owner's answers. Builds on `docs/PRODUCT.md` (what) and `docs/ARCHITECTURE.md`
(how).

## What v1 is

One builder, on one machine, gives a brief to a chief and watches a real team of agents carry it out safely,
from the desktop app or from the terminal.

v1 is done when all of this is true on a clean machine, on Linux, on macOS and under WSL:

1. Create a project, write a brief with an attachment, and send it.
2. The chief replies, writes a BRD, forms a team, and leads delegate to workers. At least two different
   providers' harnesses do real work in the same project.
3. The Team tab shows the tree live, and lists every driver with its harness, model, effort and machine.
   Opening any agent shows its own agents or the thread of its work.
4. Specs, Tasks, Files, Budget, Log and Settings show real data and update in place.
5. A destructive command inside an agent harms nothing outside its sandbox.
6. A credential is used by an agent and its value appears in no transcript, log or event.
7. A high-risk action is held, shown, and resumes on Approve or is dropped on Deny.
8. A lead stops starting work at its own budget, and the project stops at its total.
9. A second task sent to an agent soon after its first runs on the same driver and keeps its context.
10. A driver killed mid-task is replaced by a compatible driver from another provider, which finishes the
    task from where the work stood. The agent's view shows one continuous output with the handoff marked. The
    same holds when the daemon is killed mid-task.
11. An agent schedules a job and waits, a lead waits for its worker's report, and the chief waits for the
    builder's answer, each on its inbox. Each is woken when what it waits for arrives, and the ledger shows nothing spent while it waited.
12. Reflect now tests before it changes anything. It tries a changed skill on past tasks with and without the
    change, commits it only when the trial shows it helps, drops one that does not, and shows both trials with
    their scores. The next task loads the committed skill. Nothing the trials did touched the project.
13. Closing and reopening a client loses nothing, and agents kept working meanwhile.
14. Points 1 to 13 hold in the desktop app and in the terminal interface.
15. Published memory and CPU figures for a stated workload, and sandbox timings for both backends.

Not in v1: the Infra map, the mobile app, more than one device, remote machines (so no handoff between
machines), scheduled reflection, sharing skills across projects, the database storage engine, theming. Preview
inside the window joined v1 by the owner's decision of 2026-11-14; its helper's build waits on the owner.

## How the work is run

- One orchestrator session plans, briefs and verifies. Subagents write the code, one milestone each. Opus where
  the table says so. Sonnet for the rest.
- A milestone's subagent owns the crates named, and no one else edits them meanwhile. One subagent runs at a
  time, except the parallel pairs below, which own disjoint crates.
- `x100-core` and `x100-proto` are the contract. M1 and M2 define all of it, including requests that later
  milestones make real. After those two are accepted, a change to either goes through the orchestrator.
- A milestone whose crate the daemon must call also owns the calls to it in `x100-orch` and `x100d`. Where its
  parallel partner owns one of those crates, that wiring is a short step of its own after both are accepted,
  and the milestone's check is run again through the daemon.
- A subagent finishes by showing its check's output. The orchestrator then runs the check itself, plus the four
  workspace checks in `AGENTS.md`, before the next milestone starts.
- Everything is testable without a paid model. The scripted fake harness from M3 stands in for real harnesses,
  and the fake clock from M1 for time. Tests that call a real provider run only when asked for, the check steps
  marked "when asked to" among them.

## Milestones

| # | Milestone | Crates | Depends on | Model |
|---|---|---|---|---|
| M0 | Workspace and CI | all, empty | | Sonnet |
| S1 | GPUI spike | `spikes/gpui`, thrown away after | M0 | Opus |
| M1 | Domain, events and state machines | `x100-core` | M0 | Opus |
| M2 | Store and protocol | `x100-store`, `x100-proto` | M1 | Sonnet |
| M3 | Drivers and harnesses | `x100-drivers` | M1 | Opus |
| M3T | Terminal drivers on local logins | `x100-drivers` | M3, M6 | Opus |
| M4 | Jobs and the clock | `x100-jobs` | M2 | Sonnet |
| M5 | Daemon and client library | `x100d`, `x100-client`, the turn loop in `x100-orch` | M2, M3, M4 | Sonnet |
| M6 | Orchestration: agents, delegation and waiting | `x100-orch` | M5 | Opus |
| M7 | Terminal interface | `x100-tui` | M6 | Sonnet |
| M8 | Router, budgets and driver reuse | `x100-router` | M6 | Opus |
| M9 | Handoff | `x100-orch` | M8 | Opus |
| M10 | Sandbox | `x100-sandbox` | M6 | Opus |
| M11 | Vault and proxy | `x100-vault` | M10 | Opus |
| M12 | Gate | `x100-gate` | M6 | Sonnet |
| M12D | Decision models for the classifier | `x100-gate` | M12 | Sonnet |
| M12I | Integrations, with Homebox first | `x100-integrations` | M11, M12 | Opus |
| M13 | Memory and skills | `x100-memory` | M6 | Sonnet |
| M14 | Lab: evals and trials | `x100-lab` | M8, M10, M13 | Opus |
| M15 | Desktop app: shell, chat and Team | `x100-app` | M7, S1 | Opus |
| M16 | Desktop app: remaining tabs | `x100-app` | M15 | Sonnet |
| M17 | Hardening and release | all | everything | Opus |

Parallel pairs: S1 with M1. M3 with M2, then with M4. M7 with M8. M3T beside M7 to M9. M9 with M10. M11 with
M12. M15 may run beside M8 to M14.

The terminal interface comes before the desktop app on purpose. It is the cheaper client, it proves the client
library and every tab against the real daemon, and from M7 on it gives the orchestrator a way to drive the
product by hand.

### M0. Workspace and CI

A Cargo workspace with every crate from `ARCHITECTURE.md` as an empty library or binary. Lints, formatting,
the licence, a README that says what x100 is, and CI that runs build, test, clippy and fmt on Linux and macOS.

Check: a fresh clone builds and the four commands pass. CI is green.

### S1. GPUI spike

A throwaway window that shows the three things the desktop app depends on: a list that updates in place
without flicker, a Markdown view, and a live terminal fed by a running process.

Check: it runs on Linux, on macOS and under WSL. A short report says what GPUI cannot do or does badly on any
of the three. If the report says GPUI cannot carry the app, stop and bring that to the owner before M15.

### M1. Domain, events and state machines

All domain types, ids and events, agents and drivers among them. The functions that fold events into the state
each tab shows, so the store and every client compute it with the same code. The six state machines as pure
functions `next(state, event) -> Result`. The `Clock` trait and a fake clock that tests move by hand. No I/O.

Check: unit tests for every transition. Stateright proves the invariants listed in `ARCHITECTURE.md`. A
deliberately broken transition makes a proof fail.

### M2. Store and protocol

Append and read the event log and agents' transcripts in SQLite. File storage. Checkpointing a worktree to a
hidden ref and restoring it. Every request, response and the event subscription as types with a documented
wire format, covering every resource in `ARCHITECTURE.md`'s "API resources", including those M6 to M14 will
make real.

Check:
- Replaying a recorded log gives identical tab state.
- A subscriber that connects late gets a snapshot, then every later event exactly once.
- Killing the process mid-write loses no committed event.
- A checkpoint of a worktree with uncommitted and untracked changes restores the same files.

### M3. Drivers and harnesses

- The harness trait and running a driver: start it, stream its events, give it a further turn, report how full
  its context is, compact it, stop it, and notice when it fails. It fails when its process exits, its stream
  breaks, it reports a provider error, or it is silent past the stall timeout.
- A scripted fake harness driven by a script file. It can be told to crash or stall at a set point and can pose
  as more than one provider.
- Real harnesses for Claude Code and Codex, run headless.

First task, reported before writing the harnesses: confirm for each provider's agent how it is run headless
today, what structured output it gives, whether it can take a further turn in the same process, whether it can
compact, whether it has a permission callback, how it is given the daemon's tools over MCP, and which of its
errors mean the provider is failing.

Check:
- The fake replays a script deterministically.
- When asked to, each real harness completes a one-file edit in a temporary directory and reports usage.
- A second turn given to the same driver keeps the first turn's context.
- Stopping a driver stops its child process.
- A fake told to crash is reported Failed with the reason. One told to stall is reported Failed once the stall
  timeout passes on the fake clock, and not before.

### M3T. Terminal drivers on local logins

Each harness's own interactive program, run in a pseudo-terminal as a driver on the builder's local login:
start it, give it the start pack and later turns, give it the daemon's tools, learn of turn ends, usage and
context fill, compact it, stop it, and notice when it fails. Its terminal is recorded per driver and followed
live through the protocol.

First task, reported before building: confirm how `claude` and `codex` are driven as terminal programs today.
How a prompt is given at start and typed later. Which hook or signal says a turn ended. Where usage and context
fill can be read. How MCP servers and settings are given for one run without loading the builder's own hooks
and memory files while keeping the builder's login. How first-run and trust prompts are avoided. What the
harness's own terms say.

Check:
- Against a fake provider on localhost, each real program in a pseudo-terminal completes a one-file edit,
  calls one of the daemon's tools, takes a second turn that keeps the first turn's context, and is stopped with
  nothing left running.
- The recorded terminal replays to the same screen.
- A client following the terminal sees output as it arrives.
- When asked to, the same on the builder's local login for each harness.

### M4. Jobs and the clock

The real clock behind the `Clock` trait. Jobs: once at a time, after a delay, or on a repeat; cancelling one;
firing as an event; the minimum repeat. A job that fell due while the daemon was stopped fires once on start.

Check:
- On the fake clock, a one-off job fires once at its time, a repeating job fires at each interval, and a
  cancelled job never fires.
- A job due across a restart fires once, not once per missed interval.
- Property tests over random schedules, cancels, restarts and clock moves hold the job invariants in
  `ARCHITECTURE.md`.

### M5. Daemon and client library

- `x100d` serving the protocol on a local socket, surviving its clients and restarting cleanly from the store,
  with the job clock running inside it.
- `x100-client`: connect, take a snapshot, follow events, send requests, and hold the state each tab draws
  from.
- The turn loop in `x100-orch`, which M6 builds on: an inbox item starts a driver in the agent's worktree, the
  driver's turn is recorded, and its reply is an event.

Check:
- An integration test starts the daemon, creates a project and sends a message through the client library with
  the fake harness, and sees the reply arrive as events.
- Restarting the daemon while a driver is running marks every driver that was mid-turn as Failed, with the
  reason, ends every warm one, and never leaves one in a live state.

### M6. Orchestration: agents, delegation and waiting

- The chief, lead and worker behaviour, and the tools the daemon serves to agents.
- Delegation down the tree, with each report going back to the delegator.
- The inbox, where an item counts as handled only when its turn completes.
- Waits with deadlines, on jobs, reports, replies and decisions. `schedule`, and jobs that wake an agent or
  delegate a task.
- The start pack, from which every driver starts. An agent with work and no running driver gets one.
- Lazy leads. Lead to lead messages.
- The chief messaging the builder and waiting for the answer without blocking other work.
- One chat per project: a builder's message goes to the chief only.

Check, with the fake harness and a script modelled on the Fernleaf demo from the website:
- The event log shows a BRD written, three leads formed, workers started under two of them, one worker with its
  own workers, a lead to lead message, a question to the builder answered, tasks moving through their
  statuses, and a final report.
- No lead is started before it has work.
- On the fake clock: a worker waits and is woken when a job it scheduled fires; a lead waits and resumes when
  its worker's report arrives; a repeating job delegates a fresh task to a lead at each firing;
  a wait past its deadline wakes the agent and says so.
- An inbox item given to a driver that is stopped before its turn completes reaches the next driver.
- An agent whose driver is stopped during a long wait resumes on a new driver started from its start pack,
  with its progress note.

### M7. Terminal interface

A full client in the terminal: projects, the first-run brief, chat with the chief, all the tabs, the drivers
list, opening an agent to read its thread (what it was given, said, thought and did, its subagents as links), its waits and jobs, its memories, skills and trials, held
actions with approve and deny, settings and credentials. It also runs single commands without the full screen,
for scripts and tests: create a project, send a message, follow the log.

Check:
- Driven against the daemon with the M6 script, every tab matches the state the client library holds.
- Opening an agent three levels down shows its thread as it arrives; a change of driver is a new run of the
  agent, one key away.
- Quitting and reopening shows the same project.
- The single commands work in a pipeline.

### M8. Router, budgets and driver reuse

- Harnesses' models with effort and price. An effort range per agent. Allowed harnesses and models.
- Finding a driver as `ARCHITECTURE.md` describes: the agent's warm driver if it is compatible, else the
  cheapest compatible new one on a machine under its cap, else a wait for a driver with the reason.
- Cool-offs after provider failures.
- The ledger, with a budget per lead inside the project's total, charged as `ARCHITECTURE.md` describes.
- Warm drivers: compact after an accepted task, retire by context size, task count and age.

Check:
- Table tests for the choice across ranges, allow-lists, cool-offs and full machines, including nothing
  compatible, where the agent waits, its parent is told why, and it starts when a setting changes.
- A lead at its budget starts nothing while other leads carry on. A project at its total starts nothing.
- Changing a range or a lead's budget changes the next decision.
- A task arriving while a compatible driver is warm reuses it. One arriving after the warm period, or needing
  more effort than the warm driver has, gets a new driver.
- A driver past the context threshold between tasks is retired, and what the agent needed from it is in its
  memory.
- A harness and model that fail with a provider error are skipped until their cool-off ends.

### M9. Handoff

Read `ARCHITECTURE.md` from "Agents and drivers" to "Delegation, the inbox and waiting" first.

- Handoff between drivers as `ARCHITECTURE.md` describes.
- Takeover when a driver fails, when the builder replaces it, and after a daemon restart.
- Planned handoff when the context fills mid-task, when the task's effort changes, and when the builder
  disallows the driver's harness or model or narrows the agent's range below it.
- Fencing, so the daemon refuses calls from any driver but the agent's current one.
- A checkpoint at every turn end.
- A start pack that says why the last driver stopped and what was in flight.
- The limit of three failures in a row.

Check, with the fake harness posing as two providers:
- A driver killed mid-task is replaced by one from the other provider at a compatible effort, which finishes
  the task. The worktree holds the first driver's changes. The new driver's start pack lists every daemon tool
  call the first one made in the task, and each delegation, message and job exists once in the log. The
  agent's transcript is one record with the handoff marked.
- A driver killed with a daemon tool call in flight: the call takes effect once, and its result is in the start
  pack.
- A call from a replaced driver is refused.
- A stalled driver is replaced once the stall timeout passes.
- Each planned reason hands off after the old driver brings its progress note up to date.
- Three failures in a row report the task failed to its delegator.
- Killing the daemon mid-task: on restart every working agent carries on.
- When asked to, the kill test passes with Claude Code and Codex as the two harnesses, in both directions.

### M10. Sandbox

Create, run in and destroy a per-agent sandbox holding a git worktree on its own branch, with egress only
through a given proxy address. Two backends behind one trait: bubblewrap for Linux and WSL, containers for
macOS. Every driver an agent has runs in its one sandbox.

Check, passing on both backends:
- From inside, deleting the home directory, writing outside the worktree and opening a direct outbound
  connection all fail or affect only the sandbox.
- Two agents' sandboxes cannot see each other's files.
- Merging an agent's branch brings its work into the project.
- A new driver started in an agent's sandbox sees the files the last one left, and a server the last one
  started in the background is still serving.
- For each backend, record the time to create a sandbox, the time to start a command in one, and the overhead
  on a full build of this workspace against running it unsandboxed.

### M11. Vault and proxy

Read `ARCHITECTURE.md`'s "Vault and auth proxy" first, including the wrapper's limits.

An encrypted store keyed from the OS keychain. References. The egress proxy that swaps references for values on
allowed hosts. The wrapper for named command-line tools that need a credential in their environment.
Redaction of everything a driver emits. An event for every use.

Check:
- An agent makes an authenticated request using only a reference, and succeeds.
- Searching the event log, the agent's transcript and the sandbox's files for the value finds nothing,
  including base64 and URL-encoded forms.
- A request to a host the credential is not allowed on goes out without it.

### M12. Gate

Rules from action kind and target to risk. A model classifier for what the rules miss. The "Ask me about"
levels. Hold, approve, deny, resume. A held action does not hold up the driver.

A file edit inside a sandbox is never an action, so the check's file edit is `write_spec` and its deploy is a
write to a hosting service's API.

Check:
- Table tests for the rules.
- End to end with the fake harness: at "High risk only", a production deploy is held and a file edit is not;
  Approve resumes it; Deny drops it and the agent is told; at "Nothing" neither is held; at "Every decision"
  both are.
- An Approve that arrives after the agent's driver was replaced reaches the new driver.

### M12D. Decision models for the classifier

The gate's classifier calls a decision model: Gemini Decision 1, OpenAI's Decisions API or TypeSafe AI's Jev,
one adapter each behind one trait. The builder connects one with an API key in Settings. The one-off call
through a harness is deleted.

Check, with a stand-in server for each of the three APIs:
- An unruled write is classified by the connected model and held or allowed by its answer.
- An answer under the confidence threshold is raised a level.
- An error, a refusal and no answer each hold the action.
- The call is charged.
- The key is in no event, transcript or reply.
- With no decision model connected, an unruled read goes through, an unruled write is held, and no harness is
  started.
- When asked to, one real call to each provider the builder has a key for.

### M12I. Integrations, with Homebox first

- The builder connects an integration once and projects then use it. x100 lists the supported integrations,
  with one way to connect each: OAuth where the service offers it, a pasted key only where it does not. The
  credential stays in the vault and the daemon makes every call to the service, so no agent holds it.
- A project setting links the project to something in an integration.
- Chief tools do what the builder can: list integrations, link the project ("connect this to the Homebox project
  called foobar"), and deploy.
- Homebox, a self-hostable platform with no OAuth yet, is first. "Use local" is the default when a Homebox
  server is found on the builder's machine. It uses Homebox's own direct local access and needs no key.
  Otherwise the builder gives a host address and an API key. The project is linked to a Homebox project and
  deployed to it.
- GitHub is second, because Homebox deploys only from a hosted repository. "Use local" is the default when the
  `gh` command line is installed and logged in. The daemon then runs `gh` for the few things it needs and
  never reads or stores its token. Otherwise GitHub's own OAuth, with no pasted token. Once connected, x100 can
  create a private repository for a project and push to it. Until then a project's repository stays local and
  cannot be deployed through Homebox, and x100 says so.
- The gate rates a deploy as high risk.

Check, with a stand-in for Homebox's API:
- "Use local" is offered first when a local server is found and connects with no key. Without one, the builder
  gives a host and a key.
- Connecting with a key stores it in the vault, and the key is in no event, transcript or reply.
- The builder links a project from Settings, and the chief links one by name from the chat.
- A deploy asked for in the chat is held at "High risk only", runs on Approve, and reports the deployed
  address. A deploy that fails says why.
- When asked to, the second part of the end-to-end run, on the builder's logins and the builder's own Homebox:
  after the todo app is built, a follow-up message asks for a small edit, then for a deploy through Homebox,
  and the edited page is served at the deployed address.

### M13. Memory and skills

Memories and skills as Markdown in folders under git, with a main branch that agents load from and branches for
changes on trial. `remember` and `load_skill`. No other crate reads or writes these files. They go through this
crate's interface, which a later storage engine will stand behind. Notes cite the events they came from, a start
pack carries a bounded index, agents can search the log, and each note read is an event (see `ARCHITECTURE.md`'s
"Memory, skills and reflection").

Check:
- An agent's `remember` and `load_skill` calls round-trip through the files.
- A start pack holds the index and not the notes, and stays under its size limit however many notes exist.
- A search of the log finds a past message.
- A driver started after a skill changes on the main branch receives the new skill. One started while a change
  is only on a trial branch does not.
- Every change is a git commit and an event.

### M14. Lab: evals and trials

- Reflect now, with the project's "trial before commit" setting, off by default.
- Eval sets built from the project's own accepted past tasks, from checks the chief writes, and from probe
  questions for memories.
- The lab: a fresh sandbox from a checkpoint for each run, lab drivers with no credentials and no outbound
  writes, and a lab line in the ledger with its own cap.
- Scoring, the rule for committing, and merging or deleting the trial branch.

Check, with either setting: a note that contradicts the log is corrected with no trial.

Check, with the setting off: reflection's skill edit and compaction are committed directly, each a commit and an
event, and no lab driver starts.

Check, with the setting on and the fake harness scripted so that one skill change helps and another does
not:
- The helpful change is committed and the other is discarded, each after both arms ran three times, and both
  trials are in the log with their scores.
- A memory compaction is committed only when every probe question is still answered. A compaction that leaves
  the memory larger than it was, or the index over its limit, is discarded.
- After the trials, the project's worktree, files and non-lab ledger lines are byte-for-byte what they were.
- A lab driver's attempt to use a credential or write outbound is refused.
- A trial that would pass the lab's cap is stopped and recorded as such.
- A proposed team change arrives as a held action with its telemetry attached.

### M15. Desktop app: shell, chat and Team

Built on `x100-client`, like the terminal interface. The window, the projects sidebar, the first-run state with
the chief and the brief box, chat with attachments, and the tab bar with change dots. The Team tab: rows with
task, progress, driver, effort and range, the drivers list, opening an agent, the trail back, and an agent's own
agents or its thread.

Check, driven against the daemon with the M6 script:
- A brief can be sent and the tree fills in live. Rows do not flicker when other rows change.
- Three levels down there is a live terminal showing output as it arrives. A change of driver shows as a marked
  change in that same terminal.
- Killing and reopening the app shows the same project.
- A screenshot matches the layout of the website's mock.

### M16. Desktop app: remaining tabs

Specs, Tasks, Files, Budget, Log, Settings with its Credentials part, the Preview link, an agent's memories,
skills and trials in its view, and held actions with Approve and Deny.

Check:
- Each tab matches the state the client library holds for the M6 script.
- Removing a file logs it.
- Changing an effort range, a lead's budget or the allowed harnesses and models reaches the router.
- Approving a held action resumes it.

### M17. Hardening and release

Run the whole definition of v1 on clean machines with real providers, and fix what fails. Tune the thresholds
for reuse, retirement, stalls and the start pack against real providers. Measure memory and CPU with a stated
workload and write the numbers down. Package for Linux and macOS. Write the install and first-project guide,
including WSL.

Check: the fifteen points in [What v1 is](#what-v1-is), each with evidence.

## Roadmap to the mission

**decided (owner, 2026-11-17)** After a review of the design against x100's mission (`docs/BENCHMARK.md` states
it), the owner asked for every part below to be built, and for x100 to become the place its own work is done,
in place of an outside coding session. The order and the checks are the orchestrator's and are **proposed**.

**How it is run.** A loop: an Opus subagent builds one milestone in its own worktree, a Sonnet subagent
verifies it without the builder's help, and the orchestrator lands it. The verifier reruns the milestone's
check and the four workspace checks, breaks the feature to watch its test fail, reads the diff for tests that
assert nothing and checks weakened to pass, and looks at the real window where there is one. What it finds
goes back to the builder. The orchestrator then runs the four checks on `main` itself before the commit. At
most two builders run at once, on disjoint crates. Three failed rounds send a milestone to the owner. A run on
a real provider waits for the owner's yes.

| # | Milestone | Mostly in | Needs |
|---|---|---|---|
| R0 | Saved logs replay, and builds that differ say so | `x100-store`, `x100-proto`, `x100-client` | |
| R1 | A project objective, scored in rounds | `x100-core`, `x100-orch`, `x100d`, clients | R0 |
| R2 | Outcome signals, and reflection without a button | `x100-core`, `x100-orch`, `x100-memory` | R1 |
| R3 | The chief reshapes the team itself where allowed | `x100-orch`, `x100-gate`, clients | R2 |
| R4 | The benchmark runner and the climb, end to end | new `x100-bench` | R3 |
| R5 | A classifier picks the chief's model and effort | `x100-router`, `x100-gate`, `x100-orch` | |
| R6 | Nested tasks and comments, in two parts | `x100-core`, `x100-orch`, then clients | R0 |
| R7 | Review before merge | `x100-orch`, `x100-store`, clients | R6 |
| R8 | What needs the builder, and stop and pause | `x100-orch`, `x100d`, clients | |
| R9 | Capacity: usage windows and queueing | `x100-router`, `x100-drivers` | |
| R10 | Routing that uses recorded outcomes | `x100-router` | R2 |
| R11 | The builder's own memory, across projects | `x100-memory`, `x100-orch` | R2 |
| R12 | x100 builds x100 | all | R7, R8, R9 |
| R13 | Benchmark tracks Operate and Learn | `x100-bench` | R4, R7, R8 |
| R14 | Hardening and release (M17) | all | everything |
| R16 | Access to the builder's files | `x100-core`, `x100-orch`, `x100d`, clients | R12's first part |
| R17 | Continuous driver sessions and prompt caching | `x100-core`, `x100-drivers`, `x100-router`, `x100-orch`, clients, `x100-bench` | R9 |

**R0. Saved logs replay, and builds that differ say so.** Check: a test folds logs saved from earlier builds
and asserts facts of the folded state, and fails with the default taken off `Report.shown`. A client and a
daemon from different builds end the connection with a message naming both and what to do, shown by the app
and printed by the terminal interface.

**R1. A project objective, scored in rounds.** A project may have an objective: a command the daemon runs on a
clean copy of the project's main branch, in a sandbox of its own that no agent can reach, which prints one
number. The copy is code that agents wrote, so the command is contained as a driver is: no credentials, and no
network unless the builder allows it for the objective. Work goes in rounds. At a round's end the daemon merges
what was accepted, runs the command, records the score and the money spent so far as an event, and wakes the
chief with the result. A round has a budget of its own. Check: on the fake harness, a scripted project runs
three rounds and the log holds three scores with their spend; an agent cannot read or change the command or its
hidden files from its sandbox; the command cannot read the builder's home, write outside its own scratch space
or reach the network unless allowed; a round stops starting work at its budget; the app and the terminal
interface show the curve of best score against spend.

**R2. Outcome signals, and reflection without a button.** What reflection learns from is named and recorded:
a report sent back, work redone, an action denied, a correction or steering comment from the builder, a
score that fell or stalled, cost against the effort stated. Reflection starts by itself at a round's end, when
a score has stalled for two rounds, and after the builder's task is accepted, and on a schedule the builder
sets. Check: each signal is recorded in the log or derived from it by the fold, so that logs written before it
have signals too, with a test that produces it and one that shows a near miss does not; a scripted run with a stalled score opens
a reflection task with no "Reflect now", and its start pack carries the signals since the last one; turning
the triggers off in Settings stops them.

**R3. The chief reshapes the team itself where allowed.** A project setting lets the chief apply team changes
without asking: add a lead or a role, fold one into another, retire one, rewrite a charter. Each change is an
event with the signals that prompted it, can be reverted, and shows in a history of the team. With the
setting off, changes are held for the builder as today. Check: with it on, a scripted chief adds a role after
a stalled round and the next round runs with it; with it off the same change waits for Approve; a revert
restores the earlier team; the lab's rules still gate skills and memory.

**R4. The benchmark runner and the climb, end to end.** `x100-bench` drives an arm from an operator script,
meters spend, and collects the curve. The first task is the product build of `docs/BENCHMARK.md` with a
hidden acceptance suite. Check: on the fake harness, the three arms (solo, fixed team, evolving) each run to
their budget and the runner writes each arm's curve and area under it, with the evolving arm's team changing
between rounds; the suite's files are never visible to an agent; a report of the run is written. The same
runs on a real provider are the pilot and wait for the owner's yes.

**R5. A classifier picks the chief's model and effort.** The owner's request of 2026-11-14. The first message
of a project is rated for difficulty, and the chief's model is chosen from those the builder allows: the mid
tier (Sonnet's class) at least, the top tier (Opus's or Fable's class) only for hard and very hard work. The
rating also sets the chief's effort. With no decision model connected, the chief gets the mid tier at a
default effort. Check: scripted ratings of easy, hard and very hard give the stated model and effort; a
harness with other model names maps onto the same tiers; the choice and its reason are in the Log.

**R6. Nested tasks and comments.** The owner's requests of 2026-11-14 and 2026-11-17. An unfinished first
attempt is on the branch `worktree-agent-a0102811f80ad5633`, from before most of this roadmap; it is a
reference, not a base. R6 is built in two parts, R6a then R6b, and its check holds for the whole.

What the owner asked for, in their words:

- 2026-11-14: "lets improve the Task list to be nested, with e.g. high-level epic size task like new product
  surfaces consisting of multiple story/flow size tasks. it shouldnt be one task per user message, there
  should be a task organization that happens internally. ensure that you can provide steerign comments against
  tasks at any level just like against evidence. ensure that such comments/feedback notes can be seen when
  focusing on the corresponding evidence or task." And: "lets allow agents themselves to optionally leave
  comments directly against feedback (addressing user comment threads)". And: "things like "answering the
  users question" arent necessarily tasks if its a short answer (dont pollute task space)".
- 2026-11-17: "the tasks list should function as a living roadmap - old / fully completed tasks are out of
  sight while currently-working and next-planning status tasks are visible, collapsable, and drillable (to see
  the thread/leave comments)".
- 2026-11-17, to a builder while watching it work: "it seems like it is filled with minutia. I want tasks to
  represent meaningful work that is either directly related to a spec or is a subtask or descendant of a task
  that is related to specs. tasks should have comment threads and media/evidence (all evidence that is
  produced by agents should live in these threads)".

**R6a. The task tree, its threads and their rules** (`x100-core`, `x100-orch`, `x100-memory` where a start pack
reads them). Tasks form a tree the chief organises. A task at the top of the tree names the part of a spec it
serves, and every other task descends from one that does, so nothing in the list is detached from what the
project is for. Small steps of an agent's own work are progress on its task, not tasks. A short answer to
the builder opens no task. Every task has a thread: comments from the builder and from agents, and every
piece of evidence agents produce for it. A comment on a task at any level, or on a file, reaches the agent
that owns it and wakes it, and an agent may reply in the thread. Status rolls up the tree. Check: a request
becomes an epic tied to a spec with stories under it, and a task that names no spec and has no parent is
refused; a question answered in a line leaves the task list unchanged; a scripted run that used to open a
task per small step opens none for them; a recording made for a task is in that task's thread; a comment on
a story and one on a file each wake the owner, and an agent's reply joins the thread; status rolls up; logs
saved before it still fold, with their old tasks shown.

**R6b. The Tasks tab as a living roadmap** (`x100-app`, `x100-tui`, `x100-client`). The tab opens on what is
being worked on now and what is planned next. Finished work is folded away behind one control that says how
much there is, and a finished branch folds with it once everything under it is done. Any branch collapses and
opens. Any task opens to its thread, where the builder sees the comments and the evidence in order, and
leaves a comment. A file in Files shows its comments too, and a recording's card shows its first frame at
once. Check: with tasks in every status the tab shows those in progress and those planned, and none that are
done, until the finished ones are opened; a branch can be collapsed and opened; opening a task shows its
thread with its evidence, and a comment left there reaches its owner; the same in the terminal interface; the
real window is looked at.

**R7. Review before merge.** The builder can see what a task changed before it reaches the project's main
branch: the diff, the checks that ran and the evidence. A line comment goes back to the worker that wrote
the line. A project setting says which merges wait for the builder: none, the chief's report on the
builder's task, or all. A project may name a check command that must pass before any merge. Check: a held
merge shows its diff and merges on Approve; a line comment reaches the worker and its next report carries
the change; a failing check command stops a merge and the worker is told why.

decided (owner, 2026-11-18): the check gates merges into main unless the builder chooses every merge; with every
merge chosen the worker whose merge fails is told why, and by default the chief is, at main.

**R8. What needs the builder, and stop and pause.** One view, across projects, lists what waits for the
builder: held actions, questions, merges to review, budgets reached, agents stuck. The desktop notifies when
something is added. The builder can pause and resume a project, and stop an agent, a task or everything, and
nothing is lost by either. Check: each kind of item appears in the view and leaves when handled; a paused
project starts no turn and resumes where it was; stopping a task ends its drivers, keeps its work on its
branch and tells its delegator.

**R9. Capacity: usage windows and queueing.** x100 knows each login's limits where the harness reports
them, slows before a window is spent, queues work by priority when capacity is short, and says when it will
resume. A machine's cap covers memory and disk as well as drivers. Check: a fake harness that reports a
window nearly spent makes the router queue new work and wake it when the window resets; twenty agents on the
fake harness run a scripted project to the end within the caps, with figures for memory and disk written
down.

**R10. Routing that uses recorded outcomes.** For each kind of task the router keeps what each model and
effort cost and how often its work was accepted first time, and uses it to choose, within what the builder
allows. Check: after scripted history in which a cheaper model is sent back on one kind of task, the router
picks the dearer one for that kind and the cheaper one elsewhere, and the Log says why.

**R11. The builder's own memory, across projects.** Notes about the builder (how they like work done, what
they corrected) live outside any project, are written by reflection with the events they came from, and are
in every chief's start pack. A skill can be shared to other projects with the builder's approval. Check: a
correction in one project is in a new project's first start pack; the builder can read, edit and remove
every such note; a shared skill loads in a second project.

**R12. x100 builds x100.** The owner's goal of 2026-11-17: x100's own repository is a project in x100, and
its chief, leads and workers do the roadmap's work under the rules in `AGENTS.md`. Check, first on the fake
harness: the repository opens as a project on its existing folder, a worker builds and tests the workspace
inside its sandbox, and a change reaches a branch with its checks' output as evidence. Then, with the
owner's yes for real providers: one small milestone is built, verified and reviewed in x100 from brief to
merge, and what the builder had to do by hand is written down.

**R13. Benchmark tracks Operate and Learn.** The scripted working day and the learning curve of
`docs/BENCHMARK.md`, run by `x100-bench`. Check: both run to the end on the fake harness and write their
measures.

**R14. Hardening and release.** M17, as written above.

**R16. Access to the builder's files.** The owner's request of 2026-11-20: "lets let the agents request to be
able to view paths and user can approve. for example if a user mentions a path like /home/projects/foo in the
prompt, the agent should be abel to ask to access this folder. if you provide access, then from then on, the
system is allowed to read/write within the folder. or if the user says @foo.png (with a rich file picker that
allows for a specific folder to be selected) then the agent automatically gets access to that file or folder. I
want to ensure that it is easy for agents to access system resources when they need to or when the user gives
permission". It replaces the fixed list of toolchain paths proposed for R15, which builds on it. Check: on the
fake harness, a file and a folder named with `@` in a message, chosen with the picker in the app and with
completion in the terminal interface, are readable and writable from every agent's sandbox in that project at
once, with no question; a path written plainly gets an agent's request, which waits for the builder, and is
visible inside the sandbox only once approved; an agent can request a path by itself; a grant is listed, survives
a restart and can be revoked, after which the path is gone from every sandbox; a credential location, or a folder
that holds one, can never be granted.

**R17. Continuous driver sessions and prompt caching.** The owner's request of 2026-11-22: ensure driver agents
carry continuous sessions across a period of work so prompt caching pays off to the fullest. Five parts:

1. **Session resume and LRU warm-slot eviction.** Provider session continuity is decoupled from live OS
   processes. When an idle warm driver must give up its process or login slot for another agent
   (`RetireReason::SlotNeeded`), or restarts because its sandbox changed, its provider session id is kept until
   its cache expires and the next compatible turn resumes that session (`claude --resume` or Codex
   `thread/resume`, with automatic fallback to a fresh start if resume fails).
2. **Cache-TTL-aware warm and resume lifetimes.** A driver's warm and resumable lifetime honours the actual
   cache TTL the provider wrote: observing `cache_write_long > 0` extends the lifetime to one hour rather than
   ending at five minutes. Chief and lead drivers request extended cache TTL where the harness supports it,
   while workers keep the short sliding cache.
3. **Context-gated post-task compaction.** Post-task compaction runs only when a warm driver's reported context
   fill is at or above the daemon setting `compact_at_context` (default 40% since 2026-11-30), rather than
   compacting unconditionally after every accepted task and busting the KV cache.
4. **Static-first start pack split.** `pack::build` splits instructions into a static system prompt ordered
   from project-wide static sections (project identity, role guide, workspace rules, `AGENTS.md`, skills) to
   agent-static sections (role, id, charter, team), and a volatile initial-turn context block (memory index,
   current task, open business, inbox, handoff reason, tool calls, diff, transcript tail) prepended to the
   driver's first user turn only. Claude Code drivers pass `--exclude-dynamic-system-prompt-sections`.
5. **Cache-efficiency observability.** `BudgetView` derives project-wide and per-role (Chief, Leads, Workers)
   prompt cache hit rates, warm vs total turns, and cold vs resumed driver starts directly from the folded log,
   shown in the Budget tab of both clients and recorded in `x100-bench` reports.

Check: on the fake harness, an idle warm driver evicted to free a login/machine slot or restarted on a sandbox
change resumes with its prior session id when woken before cache expiry, and falls back to a fresh start after
expiry or on resume failure; a driver that writes `cache_write_long` stays warm and resumable for an hour; an
accepted task below `compact_at_context` reuses the warm driver without compacting, and one at or above it
compacts; two workers on the same project share an identical project-static prefix in their system prompts while
volatile task/handoff/progress text appears in turn 1 only; and the Budget tab (desktop app and terminal
interface) and benchmark report display the derived cache hit rate and warm/resumed counts.

## After v1

Rough order, each with its own plan when it comes up:

1. Remote machines as runners for drivers, handoff between machines, and the Machines list.
2. A second device on the same project, and the mobile app.
3. The database storage engine, with several writers.
4. The Infra map.
5. Sharing skills across projects.
6. Theming.
