# x100 architecture

How x100 is built, one section per area, for anyone changing it, person or agent. Read `docs/PRODUCT.md` first
for what it does. This is the design for the first build, revised 2026-11-11 with the owner's answers. Later
decisions carry their own dates.

Every choice carries a marker:

- **decided**: the owner's choice, dated as **decided (owner, DATE)**, or one that follows from the product.
- **proposed**: a default the build follows unless the owner overrules it. Nothing waits on an answer. The ones
  the owner is most likely to care about are listed in [the last section](#defaults-the-owner-may-want-to-overrule).
- **As built (Mn)**: detail that milestone Mn settled while building the design.

Two rules hold throughout:

- There are no users, so nothing is kept for compatibility. When a design changes, the code changes with it and
  the old form is deleted.
- Nothing here was checked against current library versions. A milestone that adopts a library first confirms
  that the library does what this document assumes, on the target operating systems.

## Contents

| Section | What it covers |
|---|---|
| [Constraints](#constraints) | The fixed rules every part obeys. |
| [Shape](#shape), [Crates](#crates) | The daemon, its clients, and the Cargo workspace. |
| [Domain model](#domain-model) | Events, entities, state machines and the invariants to prove. |
| [Agents and drivers](#agents-and-drivers) | The centre of the product: who owns the work and what does it. |
| [Harnesses](#harnesses) | The agent programs, and the two ways of running each. |
| [What lives outside a driver](#what-lives-outside-a-driver) | The records and the start pack any driver rebuilds from. |
| [Finding a driver](#finding-a-driver) | Compatibility, allocation, cool-offs, budgets, and the chief's model and effort. |
| [Capacity](#capacity-usage-windows-room-and-the-queue) | Usage windows, the machine's room, and the queue when either is short. |
| [Reuse, compaction and retirement](#reuse-compaction-and-retirement) | Keeping a driver between tasks, and when to end it. |
| [Handoff](#handoff) | Moving an agent's work to another driver. |
| [Delegation, the inbox and waiting](#delegation-the-inbox-and-waiting) | How work moves through the tree, and the agents' tools. |
| [The task tree and threads](#the-task-tree-and-threads) | Tasks tied to the specs, their threads, and where a comment goes. |
| [Landing on main](#landing-on-main) | Every accepted task lands on main as one squash commit, its merge request, what its reviewer sees of it and the coverage a report carries; nothing holds a landing for what it deletes, since git keeps it. |
| [Review before merge](#review-before-merge) | Which merges wait for the builder, the check command, a merge's diff and comments on its lines. |
| [After a merge into main](#after-a-merge-into-main) | The builder's command run once x100's merges into main stop for a while, on the host or in a sandbox. |
| [What needs the builder, pause and stop](#what-needs-the-builder-pause-and-stop) | One list across projects, the notification, and the builder's controls. |
| [Scheduled jobs](#scheduled-jobs) | The one clock that fires everything time-based. |
| [Objective and rounds](#objective-and-rounds) | A number the builder wants moved, scored in a sandbox of its own at each round's end. |
| [Sandbox](#sandbox), [Vault and auth proxy](#vault-and-auth-proxy), [Gate](#gate) | Containment, credentials and approval. |
| [A repository x100 did not create](#a-repository-x100-did-not-create) | Opening one, what its sandboxes see, disk, the checks as evidence, and its rules (R12). |
| [The builder's paths outside the project](#the-builders-paths-outside-the-project) | Granting a file or folder by `@` or by approving a request, what sandboxes then show, and the line no grant crosses (R16). |
| [Evidence](#evidence) | Recordings of finished work, and the rule a report keeps. |
| [Integrations](#integrations) | Homebox and GitHub, and deploying. |
| [Memory, skills and reflection](#memory-skills-and-reflection) | Per-agent memory, skills and the files on disk. |
| [Evals, trials and the lab](#evals-trials-and-the-lab) | Testing a change before committing it. |
| [Outcome signals and reflection without a button](#outcome-signals-and-reflection-without-a-button) | What reflection learns from, and when the chief reflects by itself. |
| [The chief reshapes the team](#the-chief-reshapes-the-team) | Team changes the chief applies itself under a setting, their history, and revert. |
| [Store](#store), [Protocol](#protocol), [API resources](#api-resources) | Persistence and what clients talk to. |
| [Interface](#interface) | The desktop app and the terminal interface. |
| [Multi-device and remote machines (later)](#multi-device-and-remote-machines-later) | After v1. |
| [Licence](#licence), [Code from elsewhere](#code-from-elsewhere) | Licensing and provenance. |
| [Defaults the owner may want to overrule](#defaults-the-owner-may-want-to-overrule) | The proposed defaults most worth a second look. |

## Constraints

- **decided** Interface and backend in Rust. No browser engine renders the app's own interface.
- **decided** Open source. Prefer existing open-source parts and the owner's own systems to new infrastructure.
- **decided** Agents never hold credential values. References only, injection outside the agent, redaction,
  audit. The one exception is the token of the provider login a terminal driver runs on (see
  [Harnesses](#harnesses)).
- **decided** Explicit state machines are verified, not only tested.
- **decided** The interface is a client of a daemon from the first commit, so more devices and more machines can
  be added without a rewrite.
- **decided (owner, 2026-11-11)** Agents and drivers are separate, and both are first-class. No agent is tied to
  a driver. Any compatible driver, from any provider, can carry on an agent's work, mid-task included.

## Shape

```
 x100-app (desktop app, GPUI)      x100 (terminal interface)          V2: mobile app
          │                               │                                   │
          └────────────── local socket, JSON-RPC + event stream ──────────────┘
                                          │
                                   x100d (daemon, Rust)
        ┌──────────────┬──────────────┬───┴──────────┬──────────────┬──────────────┐
   orchestrator      router          jobs           gate          vault          store
     (agents,      (finds and      (clock,       (classify,    (references,   (event log,
   delegation,     allocates        wakes,         hold,          proxy)      transcripts,
      waits,        drivers,      deadlines)      resume)                     files, git)
     handoff)       budgets)
        │              │
        └──────┬───────┘
            drivers ── harnesses: Claude Code · Codex · Antigravity · custom
               │
   sandboxes (one per agent)
```

One daemon per machine owns all state and all agents. The desktop app holds no state it cannot rebuild from the
daemon. Closing the window does not stop the agents.

**proposed (Tech, 2026-12-01)** `open_daemon_log` in `x100-store` takes a POSIX record lock (`fcntl(2)`
`F_SETLK`) on `daemon.lock` beside `daemon.sqlite`. A POSIX record lock belongs to the process, not to the
open-file description, so a child that `fork(2)`s from the daemon does not inherit it. A killed daemon cannot
leave the lock held by a half-forked child waiting to `exec(2)`, which the previous `flock(2)` approach
allowed. An in-process registry (`HELD`) refuses a second `Lock::take` for the same path in one process,
because POSIX releases all record locks for a file when any descriptor the process holds for it closes; the
registry ensures only one descriptor for the lock path is ever open here. For the same reason a lock path that
is a symlink or has several hard links is refused before it is opened, with an error that names the path and
says it is a link (not "another daemon is running").

## Crates

**proposed** A Cargo workspace. Each crate is one subagent-sized area with a narrow public interface.

| Crate | Owns |
|---|---|
| `x100-core` | Domain types, ids, the events, the functions that fold events into what each tab shows, the state machines, and the `Clock` trait with a fake clock for tests. No I/O. Everything else depends on it. |
| `x100-store` | The event log and agents' transcripts in SQLite, stored once per source and read by thread. File storage. Git operations, including worktree checkpoints. |
| `x100-proto` | The client protocol: requests, responses, event stream. Shared by daemon and clients. |
| `x100-drivers` | The harness trait, running a driver and noticing when it fails, a scripted fake harness for tests that can crash or stall on cue, and one harness per supported agent program. |
| `x100-router` | Finding and allocating drivers: effort ranges, allowed harnesses, cost table, cool-offs, machine caps, warm drivers, the ledger, budget enforcement. |
| `x100-jobs` | The real clock, scheduled jobs, and firing them. |
| `x100-sandbox` | Create, run in, and destroy an isolated workspace for one agent. |
| `x100-vault` | Encrypted credential store, references, the egress proxy, redaction. |
| `x100-gate` | Action classification, risk levels, the pause and resume flow. |
| `x100-integrations` | Services the builder connects once: Homebox and GitHub. Finding a local one, connecting, and the calls. |
| `x100-recorder` | Evidence recordings: a headless Chrome or Chromium on the builder's machine plays steps on a page and the frames become a GIF. |
| `x100-orch` | Agents: the chief, lead and worker behaviour, delegation, the inbox, waits, the start pack, handoff between drivers, the tools agents are given, messaging, reporting, and the objective's rounds and eval. |
| `x100-memory` | The memory and skill repositories. |
| `x100-lab` | Reflection: evals, trials, the lab they run in, scoring, and the rule for committing a change. |
| `x100d` | The daemon binary. Wires the crates together, runs the job clock and serves the protocol. |
| `x100-client` | What every interface shares: the connection to the daemon and the state each tab draws from. |
| `x100-app` | The desktop interface, in GPUI. |
| `x100-preview` | The Preview tab's helper process, which shows the project's page in an OS web view, and the protocol the app talks to it in. |
| `x100-tui` | The terminal interface. |
| `x100-mcp` | The builder's MCP server: the builder's tools for an outside agent, over stdio. |
| `x100-bench` | The benchmark's runner: one arm of a task run to its budget against a daemon, the curve of the best score against dollars, the report, and `x100-bench score`, the program a task's eval runs to play its hidden suite in a browser. |

**proposed** Four binaries: `x100d` (the daemon), `x100` (the terminal interface and its single commands, from
`x100-tui`), `x100-app` (the desktop app) and `x100-mcp` (the builder's MCP server). A fifth, `x100-preview`,
builds only with its `webkit` feature.
`x100-bench` is the benchmark's, not the product's.

**proposed** Dependencies point one way:

- `x100-core` is at the bottom. `x100-store` and `x100-proto` sit on it.
- `x100-drivers`, `x100-jobs`, `x100-router`, `x100-sandbox`, `x100-vault`, `x100-gate`, `x100-memory` and
  `x100-recorder` sit on `x100-core`, use `x100-store` where they persist anything, and do not depend on each other.
- `x100-orch` sits on all of those, `x100-lab` on `x100-orch`, and `x100d` on everything. The daemon routes the
  reflection tools to `x100-lab`, so `x100-orch` never depends on it.
- `x100-client` depends on `x100-core` and `x100-proto` only. The two interfaces and `x100-mcp` depend on
  `x100-client`.
- `x100-preview` depends on no other crate of the workspace. `x100-app` depends on it.
- `x100-bench` is a client of the daemon: it depends on `x100-client`, `x100-proto` and `x100-core`, and on
  `x100-drivers`, `x100-sandbox`, `x100-vault` and `x100-gate` only for the solo arm, which runs one harness
  outside x100 as the daemon would run it, its key in a vault and its requests out through the proxy and the
  gate's rules. No crate depends on it.

## Domain model

**proposed** Event sourced. Every change is an event appended to the project's log. Functions in `x100-core`
compute what a tab shows from the events, and the daemon and every client use those same functions. The Log tab,
sync between devices and reading the log back during reflection all come from the same data.

**proposed** The folded state of a project holds its records, not its log, so a snapshot stays small however
long the project runs. The Log tab reads events from the store a page at a time and follows the stream for new
ones. The store appends only events the fold accepts, so an event the fold rejects when a log is read back is
corruption and is reported, not skipped.

**decided (owner's rule, 2026-11-29)** `ProjectEvent::Removed { migration, what }` stands where a one-off
migration took a row out of a log, with the row's sequence number, time and actor. It changes nothing, and the
Log says "Removed by the migration of <date>: <what>". See [Store](#store).

**decided (the builder, 2026-11-28)** A rule a new event is held to, which a log written before the rule may break,
is a rule of admission: `ProjectState::admit` judges an event against the state before it, and the store's
`EventLog::append_all` admits each event and then applies it, while opening a stored log only applies. So a rule
added later needs no marker event to say which logs it covers: every log is held to it from the next append, and
an older log that breaks it still opens as it was. Initialization is the first such rule (see "Delegation, the
inbox and waiting"). The second is that a driver starts within its agent's effort range, which the builder's chat
pick may exceed for the chief: PRD-83 changed the override from a builder's message at that effort waiting in
the chief's inbox to the project's `chat_pick`, so a log written before holds starts the new rule refuses
(tsk_01M8M4N1B8DTPEMNRZG58RJJHA). Rules every log has always kept stay in `apply`, where a stored log that breaks one is
corruption.

Core entities (aligned with the 20-entity organisation model; stored-log wire names `agent`/`agt_` and `driver`/`drv_` are preserved for backward-compatible event replay):

| Entity | What it holds |
|---|---|
| `Worker` (wire: `Agent`) | Durable org-chart seat: position (`Ceo`, `Lead`, or `Worker { manager, budget }`), parent, role, charter, effort range, `max_concurrency` (default 1; `> 1` enables parallel swarm copies), appearance. No harness, provider or model is pinned to it: the router chooses each driver. Owns memories, skills, inbox, and sandboxes. |
| `Agent` (wire: `Driver`) | Swappable runtime driving a worker's turn: one harness running one model at one effort level on one environment/machine, started for one `TaskId` for a lead or a worker (none for the chief, or for a driver given only items on no task). |
| `Sandbox` | Isolated workspace owned by `(Worker, Option<TaskId>)` running on an `Environment` (`Local` or `Homebox`). |
| `Environment` | First-class execution/deployment target (`0..*` per project): `Local` or `Homebox` remote, with `purpose` (`Compute`, `Preview`, `Development`, `Staging`, `Production`), optional `url`, and `status`. |
| `SpecDocument` & `Specification` | Chief-owned free-form specification documents (`0..*` per project) and individual specifications (`0..*` per doc) with `category`, optional `subcategory`, `order`, `code`, `status`, and comment thread (`Target::Spec`). Legacy BRD/PRD/ADD `SpecWritten` events fold into these seamlessly. |
| `Task` | Work item with parent in task tree, linked `spec_ids` (and legacy `serves`/`also_serves`), touched `codebases`, delegator, assignee, effort, status (`NewIdea`, `Queued`, `InProgress`, `InReview`, `Promoting`, `Done`, `Discarded`), progress note, report, and thread. Supports `Verdict::Discard` for closing losing swarm tasks without merging: the task ends `Discarded`, keeping its assignment and report. |
| `Comment` | Note on a `Task` or `Specification` (`Target::Task`, `Target::Spec`, `Target::SpecItem`; standalone `Target::File` comments are refused for new writes while kept foldable for stored logs), with optional `in_reply_to` and explicit `mentions` / `@Role` parsing. Alerts assignees, supervisor on assignee comment, chief on spec comment, and mentioned workers. |
| `EvidenceItem` | First-class verification evidence (`BrowserRecording`, `Screenshot`, `CommandLog`, `Metric`, `Artifact`) linked to a `Task` and the `Environment` it was captured on (`captured_on`). |
| `Codebase`, `Branch`, `CommitRecord` | First-class git repositories (`0..*` per project), per-`(Task, Codebase)` branches (one per agent that works on the task, `x100/<agent>-<task>`, with status `Active`/`Merged`/`Discarded`), and commit records linked to `(Codebase, Branch, Task, Worker)`. |
| `Vault` & `Secret` (`Credential`) | Explicit `VaultScope::Global` and `VaultScope::Project(ProjectId)` vaults; workers see placeholder refs and scope via `list_secrets` and never raw secret values. |
| `Action`, `Project`, `Harness`, `Machine`, `Message`, `Inbox`, `Job`, `Wait`, `FileRef`, `Ledger`, `Skill`, `Memory` | Described in the sections below. |

### State machines to make explicit and verify

**Agent.** An agent has no Failed state. Its drivers fail, and its tasks can end in a failure report.

| From | To | When |
|---|---|---|
| Planned | Working | Its first inbox item arrives. |
| Working | Waiting | It waits, or no driver can be found for it. |
| Waiting | Working | Anything reaches its inbox, or, for an agent waiting for a driver, one can be found. |
| Working | Idle | It has no open task and nothing to wait for. |
| Idle | Working | Anything reaches its inbox. |
| Waiting | Idle | The wait for a driver reaches its deadline and its task is reported failed. |
| Idle | Retired | It is retired. |
| Planned | Retired | A team change removes a lead before any work reached it. |

**Driver.** Starting → Running → Warm → Running again, or Warm → Compacting → Warm. A driver is Running during a
turn and Warm between turns.

- Warm → Handing off → Ended for a planned handoff. The turn in progress ends first, and the driver's last turn
  runs in Handing off.
- Warm → Ended when retired. Any state that is not final → Ended when stopped, or → Failed.
- Ended and Failed are final and record why. A **live** driver is one in any state that is not final, Warm
  included, since it still holds a process. A machine's cap counts live drivers.
- A start's room on the machine and on its login is taken when the router decides it, inside the same lock as
  the decision (`x100-orch` `fleet.rs`), before the driver's task writes `DriverStarted`, and given back after
  the driver's end is in the log. So two starts decided against one free slot cannot both be admitted. A turn
  loop hears that a driver ended only after that, and may still offer it to the router as the agent's warm
  driver; a warm driver whose end is in the log is no warm driver, so it is neither reused nor its room freed a
  second time for the driver that replaces it (tsk_01M8J21K21AWCJDCW1KP2QWSP6).
- When the turn loop sends a stop, it marks that slot as ending. A turn or compaction notification already
  on its way cannot make the slot warm again. A wake can reach the inbox as the old driver's task cleans
  up, and stays there until the loop receives the driver's exit and prepares the handoff. The ending slot
  counts toward its worker's concurrency limit. In concurrent mode, other slots can still run within the
  fleet's existing machine and login limits.
- The task a work driver acts for is one rule, `x100_core::driver::acts_for`, which the orchestrator's driver
  slots and the fold's refusal of a second driver for a task both read. A driver started for a task (every
  driver of a lead or a worker that is given a task's items) acts for that task alone, whatever its agent took
  up last. One started for no task, the chief's or one given only items on no task, acts for its agent's
  current task when the agent runs one driver at a time, and for none when it runs several. Each turn's cost
  is charged to the task its driver acts for.
- A start the log refuses, decided on a state that changed before the start was written, is no failure:
  nothing ran, so it does not count toward the three that give a task up and hands nothing on. The agent is
  tried again once one of its drivers ends, something new reaches it, or something that could help happens.
- An agent waiting for a driver has found one only when the driver's start, or the turn on its warm driver, is
  written: `DriverFound` and the cancel of its wait's deadline go in that same append. Written earlier, a start
  the log then refused left the agent reading as working with no driver, its deadline called off, and nothing
  to bring a turn (tsk_01M8JRAKEYP74HZM6WKJ7KB25K). Now a refused start leaves it waiting, as the builder sees
  it, until it is tried again or its deadline reports the work failed.
- A driver that goes warm can be retired for an agent queued on the room it holds, so every agent queued for a
  driver is put to the router again when one of the project's drivers goes warm, not only when room comes
  back. The chief's warm driver, kept open while work is under way, gave room back only when it ended, so an
  agent queued behind it waited until its own deadline. A warm driver of another project is not retired for
  this one: a queue behind it waits for its warm period to end.

**Task.** Open → Pending → In progress → In review → Done, and Cancelled from any of them. **Decided by the
owner, 2026-12-01:** tasks behave like issues, and statuses only move forward. In the owner's words, "Tasks,
Commits, Merge Requests mirror how a tech org usually works with GitHub (Issues ~ Tasks)".

| Status | Means | Moved there by |
|---|---|---|
| Open | Created, nobody assigned. | `raise_task`. |
| Pending | Refined, sized, assigned; its worker has not started it. | `delegate` (`TaskEvent::Delegated`). |
| In progress | Its worker started it. | The worker: `start_task` (`TaskEvent::Started`), or the first work it records on the task. |
| In review | Its worker opened the merge request. | The worker's `report`. |
| Done | The reviewer merged it into main. | x100 landing the reviewer's accept (`Merged`). |
| Cancelled | Closed with a reason: declined, duplicate of T-x, superseded, rejected at review. | `cancel_task`, or `review` with `discard`. |

- **Creator, assignee and reviewer are separate.** The creator is `Task::raised_by`. The assignee does the
  work. The reviewer is whoever assigned it (`Assignment::reviewer`, the delegator). The chief creates tasks
  Open and assigns them to a lead when sequencing makes sense, which is one of its core responsibilities.
  Work the builder gives the chief, its tasks, reflections and rounds, is In progress at once
  (`Assignment::starts_at_once`): the chief is on it as it is given.
- **The worker starts its task.** Assigning delivers nothing. The scheduler (below) starts the worker on a
  Pending task with an inbox item that says "It is Pending: call `start_task` on it first"; a worker whose task
  is already In progress is told nothing of the kind. The first work the worker records on a Pending task (a
  progress note, a report, handing it on, giving out work under it) starts it as `start_task` does, so a worker
  that skips the call still moves the task forward, and the log says who started it.
- **In review never goes back.** The task stays In review for every round, and its merge request carries a
  review state beside the status (`TaskState::InReview(Assignment, Report, ReviewState)`), as a GitHub pull
  request does:
  - **Review requested** (`ReviewState::Requested`): the worker asked for review. Its first report opens the
    merge request; each later one asks again. The reviewer's turn.
  - **Changes requested** (`ReviewState::ChangesRequested(ChangesBy)`): the reviewer sent it back
    (`Reviewer`), the builder sent back the held merge (`Builder`), or x100 did because the check failed
    (`Check`), the branch conflicts with main (`Conflict`), or main moved under a merge that was ready and it no
    longer goes on (`Rebase`). The worker's turn.
  - **Approved** (`ReviewState::Approved`): the reviewer accepted. x100 squash-merges it once the check passes,
    and it is Done; the merge failing is changes requested again.
  Whose turn it is follows from the review state (`TaskState::worked_by`) and drives the scheduler and
  liveness. Boards show "In review · changes requested", "In review · needs rebase" and so on. Stored: the
  report is review requested, `Reviewed(SendBack)` is changes requested with its note, `Reviewed(Accept)` is
  approved, and `MergeFailed { by }` names why x100 requested changes. A send back no longer moves the task to
  In progress.
- **Cancelled from any status.** `cancel_task` cancels a task before Done, with the Open and Pending tasks under
  it; one under it In progress or In review is cancelled first. `TaskState::Cancelled` keeps the assignment and
  the report the task had, so its history, evidence and thread still show who did what. Everything that treats a
  task as finished (`TaskState::is_finished`) treats Cancelled as Done, and nothing that counts done work counts
  it. A handed task's cancel ends only the hand-over, as below.
- **Reassigning keeps the status.** `reassign_task` (its reviewer or the chief) gives a task to another agent
  (`TaskEvent::Reassigned`). The new assignee takes over the old one's branch: its branch for the task starts
  from `x100/<old>-<task>` (`TaskRecord::reassigned_from`), and the scheduler starts it on the task.
- **Blocked** is a link ("blocked by T-x") shown on Open and Pending tasks, not a status. **Proposed by the
  builder, 2026-12-01:** not built in this change.
- In progress → Pending when its assignee hands it on whole to one of its own agents (`delegate` with
  `task: { held }`). The new assignment keeps the one it was handed on from, and the agent that handed it on
  is its reviewer. **Decided by the owner, 2026-12-02** (after T-128 went chief → Tech → a worker, landed,
  and was then reported up and accepted again, three `Merged` events for one commit): its merge makes it
  Done, and nobody above its reviewer reviews it again; the levels above see it at their next turn. Its
  cancel at review ends only the hand-over: the task is In progress again with the agent that handed it, to
  do itself.
  - A report goes to the delegator of the assignment it was made under, so it reaches, and wakes, only that
    agent: the worker's wakes the agent that handed the task on, and a send-back reaches no one above.
  - **proposed (2026-11-28)** The task's progress note is its current assignee's, the account a driver that
    takes the work over resumes from. A note from an agent above, such as the one a delegator's `wait` in the
    task carries, is kept as that agent's own (`TaskRecord::handed_notes`). Handing the task on keeps the
    hander's note there, and the note is the task's again when the task comes back to that agent. The start
    pack lists the task among the agent's open business with its own note.
- Done → In progress only when the builder sends back a merge above it with comments on lines it wrote
  (`Reopened`). It is the one way back, and the builder's.

**Who is woken by what. Decided by the owner, 2026-12-01** (the builder proposed the table; the owner agreed to
the model). Every wake is an inbox item, which is what an agent's `wait` waits on.

| What happens | Who is woken |
|---|---|
| Assigned (Open → Pending) | Nobody directly. The scheduler starts the worker when it has room, oldest first. |
| `start_task`, commits, a priority change | Nobody. |
| Review requested (first report, or a later one) | The reviewer (`InboxItem::Report`). |
| Changes requested, by the reviewer or by x100 (check, conflict, rebase) | The worker (`InboxItem::Task`). |
| A worker's comments while it reworks | Nobody: they reach the reviewer with its next review. |
| Merged (Done) | Nobody new: the worker and the levels above see it at their next turn. The reviewer whose landing waited on the check, or on the builder, hears that it landed, as its accept said it would. |
| The last open child of a parent Done | The parent's assignee, to request the parent's review, when another agent accepted the child; the reviewer that accepted it knows already. |
| Cancelled | The worker, only if the task was In progress or In review. A Pending one wakes nobody. |
| Reassigned | The new assignee, through the scheduler. |
| Open past a threshold | The chief, in one batched triage nudge (`StuckWork::Open`). |

A woken agent reads only what is new since its last turn: the item for a task with changes requested, and the
report item for a review asked again, list the comments of others and the failed checks on the task's thread
since the last report (`pack::items::since_review`). One wake carries everything waiting.

**Scheduling is x100's job, not the managers'. Decided by the owner, 2026-12-01.** After every append, and at
each watchdog tick, the sweep (`ProjectState::promotions`, `tools::promoted`) finds the Pending tasks not yet
started on and starts each worker with room on the oldest, urgent before normal before later: it writes
`TaskEvent::Scheduled` and delivers the task in one append, so a restart neither loses a delivery nor makes one
twice. A task reassigned while In progress or In review goes to its new assignee the same way, whatever its
room. Chiefs and leads delegate and review.

- **Capacity per worker: 1 In progress + 3 In review. Decided by the owner, 2026-12-01** (review rework costs
  context). `Slots { max, active, stopped, queued, reviewing }` from `ProjectState::slots`: `active` counts its
  tasks In progress, and the Pending ones x100 started it on, up to `max_concurrency` (1 by default);
  `reviewing` counts its own tasks In review, up to `IN_REVIEW_LIMIT` (3). `words()` reads "1 of 1 in progress,
  2 of 3 in review, 1 pending".
- **Proposed by the builder, 2026-12-01, built, not yet answered by the owner:**
  - Leads, and the chief and manager workers, are started on every task they are given, as before: they hold
    a task while the work they give out is done below it, and a story just assigned has no children yet to
    tell it from the lead's own coding. Only a worker that manages no one is held to 1 + 3. In counting a
    worker's room, a parent In progress or In review while its children are worked does not count. The
    owner's proposed default, that a lead's own coding tasks count as a worker's (1 + 3), is not built: a
    scheduler that held a lead's second story until its first had children starved scripted runs of the
    stories the lead was handing out in one turn.
  - Nobody is started on new work of its own while `REVIEWS_WAITING_LIMIT` (3) reports wait on its review:
    reviews are woken before new work.
  - The 3 In review cap only stops starting new work. Asking for review is always allowed.
  - The sweep starts a Pending task as soon as there is room (the owner's "Pending for X minutes" with X = 0); a
    worker given work is woken by the sweep in the append after the assignment.

**Progress is commits on the worker's branch.** Workers commit at each stopping point; the landing squashes
them into one commit on main (GitHub standard). x100's own checkpoint commits stay only for uncommitted edits
left when a driver ends (**proposed by the builder, 2026-12-01**, unchanged by this change).

**Liveness is apart from the status. Decided by the owner, 2026-12-01.** A task stays In progress while its
worker is not live. The derived "Assigned, waiting" status is gone: its rule (`ProjectState::task_on`,
`assignee_on`) is the liveness of a task whose worker has the turn, shown as a flag ("In progress · waiting"),
not a status. A worker that misses its heartbeat gets a new driver automatically (the handoff and takeover
below). An agent that is gone, retired or stopped by the builder, is raised to the task's reviewer by the
watchdog (`StuckWork::Gone`), who, or the chief over MCP, reassigns it; the status does not change. An agent
held after its drivers kept failing is told to its manager as before (`StuckWork::Driver { held }`).

**The migration (2026-12-01).** `scripts/migrate-issue-statuses.py`, run once by the builder on the data
directory with the daemon stopped, rewrites the rows whose shape changed: `queued` is `delegated`, `promoted`
is `started`, `discarded` is `cancelled`, `merge_failed` names its cause, `discard_task` calls are
`cancel_task`, and `search_tasks` statuses take the new names. The fold maps every other task to its nearest
new state: an old send back or failed merge is In review with changes requested; a task assigned and never
worked on is Pending; one its worker recorded work on is In progress.

A task handed on whole is Done at its first merge, but a log written before 2026-12-02 goes on after it: the
task came back to the agent that handed it on, which noted progress, reported up and was reviewed and merged
again at each level above, and some were sent back, handed on again and merged once more. The fold refuses all
of that on a Done task, so the migration rewrites each such row, keeping its sequence number, time and actor.
What an agent said (a report's summary, with its failure and recordings written into the text, a send back's
note, a discard's or a cancel's reason) is its comment on the task, where agents talk about a task now.
Everything else after the first merge (an accept, a merge and the merge rows beside it, a merge that failed, a
progress note, a hand on, a priority or size, the daemon's own failure reports) becomes `removed`, which
changes nothing and keeps the row whole in its text. The task's merges are its first only. Before landing on
main, that first merge was into the lead's branch: a task whose work went no further, or that was handed on
again with nothing merged since, is Done all the same, and the script names the second kind for the builder
to raise again. The script then folds every project with `x100-fold-check` of the same commit, and if any does
not fold it puts back each log it rewrote and says the migration is not done.

**Job.** Scheduled → Done when a one-off job fires, or back to Scheduled with its next time when a repeating job
fires. Scheduled → Cancelled.

**Action.** Proposed → Classified → Allowed, or Held → Approved or Denied. Allowed or Approved → Carried out or
Failed. Only an Allowed or Approved action is ever carried out. A routine request out is one event that takes it
from Proposed to Carried out or Failed through the same steps (see [Gate](#gate)).

**Round** (of a project's objective). Open → Ended → Scored, or Open → Dropped when the builder clears the
objective. Ended and the score are each recorded once, so a round is scored at most once.

**Trial.** Proposed → Running → Scored → Committed or Discarded. Running → Stopped when the lab's cap would be
passed or the daemon stops. A supported change that can no longer be merged is Discarded. Discarded and Stopped
carry the reason.

### Invariants worth proving

- Every delegated task ends in a report to its delegator, even when the assignee's drivers fail.
- Nothing the chief or a lead writes itself reaches the project's main branch.
- A Held action never runs before it is Approved.
- No turn starts once the budget that pays for it is reached, so spend passes a budget by at most the turns
  already running. The same holds for a round of the objective, and no turn starts between a round's end and
  its score.
- A round is scored at most once, and an ended round is scored even if the daemon stopped first.
- No agent can read or change the objective's command or its hidden files, and the command, contained, cannot
  read the builder's home, write outside its scratch space or reach the network unless the builder allows it.
- An agent has exactly one parent and the tree has one root.
- At most one driver acts for an agent at any time, and a driver acts for one agent only, for its whole life.
  A lab driver is not counted, since nothing it does reaches the project.
- Every driver is compatible when it starts: inside its agent's effort range, at or above its task's effort, on
  a harness the builder allows, on a model that harness offers.
- Nothing delivered to an agent is lost. Every inbox item is handled by a turn that completed.
- No agent waits forever, nor sleeps through its inbox. Every wait has a deadline, and anything that reaches the
  waiter's inbox ends its wait.
- A cancelled job never fires, and a one-off job fires at most once.
- Every change from reflection to an agent's skills or memories is a commit and an event. With the project's
  "trial before commit" setting on, none but a correction reaches them without a Committed trial behind it.
- Nothing a lab driver does reaches the project: no merge, no file, no outbound write, no charge outside the
  lab's cap.

**decided (owner, 2026-11-11)** Verification is exhaustive model checking of the Rust state machines with
Stateright, plus property tests.

## Agents and drivers

This is the centre of the product.

**decided (owner, 2026-11-11)** An agent and a driver are different things, and the design keeps them apart
everywhere. Both are first-class: each has its own id, record, state machine, events, API resource and place in
the interface.

| Term | Meaning |
|---|---|
| Agent | A member of a project's team: the chief, a lead or a worker. The work belongs to it. |
| Driver | What does an agent's work: an agent harness on a specific machine or VM, running a specific model at a specific effort level. |
| Harness | The agent program: Claude Code, Codex, Antigravity, or a custom harness around an LLM. |
| Turn | One round of work. The driver is given input (the start pack, or new inbox items), works with its tools, and ends the turn. |

**proposed** An agent is a record in the daemon: a role, a parent, a charter, an effort range, a budget if it is
a lead, a sandbox, a memory repository, and its tasks, inbox and waits. It is not a model and not a process. It
keeps its identity and its work while drivers come and go.

**decided (owner, 2026-11-11)** If a driver crashes mid-task, a new driver of compatible effort takes over, even
one from another provider. The daemon finds or allocates compatible drivers itself.

**decided** It follows that a driver's context is only a cache. Everything an agent's work needs in order to go
on lives in the daemon, in a form no provider owns, so any compatible driver can rebuild that context. Reusing a
warm driver keeps the cache, compaction shrinks it, retirement drops it, and a handoff rebuilds it on another
driver.

**decided (owner, 2026-11-26; per-task slots for every lead and worker decided by the owner, 2026-11-28)** A
driver works for one worker for its whole life and is never moved to another, since its context is that
worker's. A lead's or a worker's driver is also started for one task, and works for it alone: every task it
holds has its own `Slot = (AgentId, Some(TaskId))`, its own driver (`Driver.task = Some(task)`), its own
`(Worker, Task)` sandbox over its own worktree, and its own git branch (`x100/<agent>-<task>`, as below), while
the worker's memories and skills are shared and serialized. By default (`max_concurrency == 1`) a worker runs
one such driver at a time: before a driver for another task starts, its idle driver gives up its slot. A
driver cannot move into another task's worktree and sandbox, which are fixed when it starts, so the agent's
conversation moves instead (2026-12-02): the router judges the idle driver for the new task as it would the
agent's own warm driver there (`Need.warm`), and it is:

- kept, the idle driver ends (`RetireReason::NextTask(NextTask::Carried)`) and hands its room to a driver on the
  new task, on the same harness, model, effort and machine, which resumes its provider session
  (`StartReason::Resumed`), carrying every task it carried, so `retire_after_tasks` still counts them. The
  session's files are copied from the old sandbox's session folder into the new one (`spec::carry_session`),
  and its first turn opens with a note that its working directory is now the new task's;
- compacted first when its context is past `retire_at_context`, or has reached `compact_at_context` (moving to
  another task counts as an accepted one does), and then judged again;
- ended for the router's own reason when it no longer fits (another model or effort, the task's list,
  `retire_after_tasks`, `retire_after_age`, a context compacting cannot bring under), and the task starts
  clean;
- ended with `NextTask::Fresh` when the delegator set `fresh` on the delegation (`Assignment.fresh`), or
  `NextTask::NoSession` when its harness resumes no session, it reported none or its prompt cache expired, and
  the task starts clean.

`RetireReason::SlotNeeded` is for another agent's need alone; an agent's own idle driver given up for the room
its other task's driver needs, when it runs several at once, ends with `NextTask::Kept`, its session resumable on
its own task. A worker takes its tasks in priority order (urgent, normal, later), then oldest first.
An item about another task (a report on a task it delegated, a comment in another task's thread) goes with its
own task above that one, or with that task itself when it handed it on whole and its branch for it is still
active, since the task comes back to it once the work lands. Items on no task of its own (a message, a
wait that ended) go to a driver it has, or with its current task's, or with the last task it handed on whole;
only an agent with none of these takes them on a driver for no task, in its own worktree on `x100/<agent>`.
Each turn's input names the task its driver was started for on its "Current task" line. The chief
keeps one slot, `(AgentId, None)`, and its own worktree, which nothing lands from (see [Landing on
main](#landing-on-main)). A manager can configure a durable worker with `max_concurrency > 1` (for
example, `Optimizer` with `max_concurrency: 3`) to run competing or parallel tasks at once, each in its slot.
When competing strategies report back, the manager accepts the winner (`Verdict::Accept`, landing its branch on main)
and discards losing strategies (`Verdict::Discard { reason }`, closing them without merging and marking their
branches `BranchStatus::Discarded`).

**Worker concurrency and the scheduler. Decided by the owner, 2026-12-01** (replacing the queue of
T-209/T-212). Every assignment is Pending, for workers and leads alike, and the scheduler starts each agent on
its Pending work as it has room: see "Task" under [State machines](#state-machines-to-make-explicit-and-verify)
for the sweep and the capacity of 1 In progress and 3 In review.

- One projection, `x100_core::fold::Slots`, from `ProjectState::slots`, says where an agent stands. The start
  pack (its manager's YOUR WORKERS lines), the builder's `team` and `tasks`, and `TeamRow.slots` read it.
- An agent's Pending tasks are `AgentRecord.queued`, `TaskRecord.queued` when each was assigned, and
  `ProjectState::queue` orders them urgent, normal, later, then the one assigned first. `TaskRecord.scheduled`
  is the assignee x100 started on it; a Pending task x100 started an agent on is among its `open_tasks`, as its
  tasks In progress and In review with changes requested are.
- `ctx::Writer::append` runs the sweep after every append it makes, in an append of its own. The loop also runs
  it when a project attaches, for a daemon that stopped between an append that freed room and the sweep after
  it. Room frees when a task is reported, handed on, cancelled, or stopped by the builder.
- Changes requested, a merge that failed and the builder's reopening are never held back.
- A Pending task counts as open work: its parent's completed report is refused, a wait on its report waits, and
  its worker holds work, so it is not retired. A stop of a task covers only work its worker has the turn on; a
  stop of the worker holds its Pending work too.

**The watchdog. built (2026-12-01, T-211, PRD-111 part D, ADD-33 item 6)** Nothing sits stuck silently. Each
project has at most one `ProjectRoutine::Watchdog` job (`x100-orch` `watchdog.rs`). A sweep finds work stuck past
a daemon setting and tells the manager who can act on it, with one `InboxItem::Stuck { at, work }` listing every
piece of stuck work under it, urgent before normal before later, then the oldest first:

- `StuckWork::Review { task, failed, since }`: a task in review its delegator has not reviewed for
  `stuck_review_after` (default 1h), counted from the report. A failed report counts whatever is under it; a
  completed one only when nothing under it is queued, in progress or in review. Told to the delegator.
- `StuckWork::Queue { worker, tasks, since }`: tasks in a worker's queue for `stuck_queue_after` (default 2h),
  behind a worker that is full, stopped by the builder or not finishing. `tasks` is the queue in the order it is
  promoted, so the item carries its depth, `since` how long the oldest has waited. A queued task a free slot
  could take is not told: the tick starts it (`tools::promoted`), catching anything the sweep after each
  append missed. Told to the worker's manager.
- `StuckWork::Open { tasks, since }`: tasks Open, with nobody assigned, for `OPEN_TOO_LONG` (1 day, **proposed
  by the builder, 2026-12-01**), all of them in one batched triage nudge. Told to the chief.
- `StuckWork::Gone { task, agent, retired, since }`: a task whose assignee is retired or stopped by the builder.
  Its status does not change. Told to the task's reviewer at once, who reassigns it or cancels it.
- `StuckWork::Driver { agent, held, since }`: an agent waiting for a driver for `stuck_driver_after` (default 1h)
  past when it was expected to start (a usage window's reset, so a known weekly wait is not stuck while it runs),
  or held that long after its drivers kept failing. A wait on the round's end is the daemon's own and never
  told. Told to the agent's manager, and an agent named as waiting is listed for the builder as "waited too
  long" until its wait ends.

The builder is no one's manager here: the chief's own waits, and reports the builder has not reviewed, are on
the builder's list instead. A task the builder stopped, or an agent a stop holds, is not stuck.

Throttle. A manager is told again of a set it was told only after `stuck_renudge_after` (default 4h); a set with
anything new in it is told at once, and a set that only shrank is not news. The fold keeps each manager's last
nudge (`ProjectState::stuck_told`), derived from the delivery in the log, so a restart forgets nothing and tells
nobody again.

Scheduling. The job is `Schedule::Once`, due when the next piece of work would become stuck or be told again,
and no sooner. `ctx::Writer::append` re-arms it after every append (`watchdog::armed`): it keeps a job due no
later than that time, and otherwise cancels and schedules one; it cancels every one in a paused project or where
nothing could become stuck, so a project at rest has none. The tick (`watchdog::tick`) promotes, tells, and
schedules the next. When a project attaches, the loop arms it too, with the settings in force, for a daemon that
stopped between an append and its arming. A paused project's jobs do not fire, and a tick that finds the project
paused does nothing. The thresholds and the window are daemon settings, changed as any other is. The nudge is a
new inbox kind rather than a `Nudge` (which is one task's assignee's) or a notice to the builder (which no agent
reads), so it reaches the one agent that can act, with ids it can use.

Before 2026-11-28 a worker with `max_concurrency == 1` kept one branch and one worktree for all its tasks, so
the merge of one of its tasks carried the commits of the others, and agents made "forward checkpoint" commits
by hand to keep merges apart. The first start of a build with per-task branches moves that layout over
(`branches::adopt`): for each lead or worker that has its own worktree and holds open tasks with no branch,
counting those it handed on whole since, the daemon commits what the worktree has uncommitted to its branch,
starts each such task's branch from it, and removes the worktree. Nothing is lost, but the first landing of each
of those tasks may still carry the other tasks' work that was already on the shared branch.

**decided (owner, 2026-11-28, PRD-89; where work lands decided by the owner, 2026-12-01)** A task handed on
whole between two agents that each run several tasks at once has a branch for each of them: an agent's branch
for a task is `x100/<agent>-<task>` (the name the owner agreed to on 2026-11-28), in
`.x100/worktrees/<a>-<t>` (the last ten characters of each id, see "Worktree names" below), so neither works on the other's checkout and each landing carries only its
own task's work. (`x100/<task>/<agent>` would clash with the `x100/<task>` refs in existing repositories, and
`x100/<agent>/<task>` with the agent branch `x100/<agent>`.) Every task's branch starts from main, whoever
delegated it, and its accept lands it on main ([Landing on main](#landing-on-main)). The worker's accepted
work lands when the hander accepts it; the task comes back to the hander, whose report lands what its own
branch for the task holds beyond that, usually nothing. A send-back leaves the worker on its branch, which
takes main in, and its next report lands from there.

**decided (owner, 2026-11-28)** The same holds for every task of a lead or a worker, whatever its
`max_concurrency`. The working directory, the checkpoint (`refs/x100/checkpoints/<agent>-<task>`), the start
pack's current task and diff, the sandbox's mounts and the landing all follow the task the driver was started
for, so a sandbox never shows another task's worktree. A worktree removed while its branch stays is made again
on that branch by the driver that starts for the task.

**decided (owner, 2026-11-28)** A task's worktree goes once the task is done: when its branch has landed or is
discarded, its ignored build output is moved aside at once (if its agent runs no process), and once no driver
of its slot is running and its agent runs no process, its sandbox is destroyed and its worktree removed, with
the build output in it. The branch stays, with the task's own history.

## Harnesses

**proposed** The harness interface, in `x100-drivers`:

```rust
trait Harness {
    fn models(&self) -> Vec<ModelInfo>;     // each model, its tier, the effort levels it can run at, and the price
    fn supports(&self) -> Support;          // further turns, compaction, context fill, permission hook
    async fn start(&self, spec: DriverSpec) -> Result<DriverHandle>;
}
// DriverSpec: the model, the effort level, the sandbox to run in, the start pack, and this driver's own
// address for the daemon's tools.
// A DriverHandle yields a stream of DriverEvent (text, tool call, tool result, usage, turn ended, failed)
// and accepts input (a turn's input, an approval, stop).
// Where the harness supports it, the handle also takes further turns, reports how full the context is, and
// compacts.
```

**proposed** Every harness must take the start pack as its instructions, call the daemon's tools, stream what it
does and what it spends, end a turn, and stop when told. The rest is optional, and the daemon works without it.
A harness that cannot take a further turn gets a new driver for each turn, and one that cannot compact is
retired instead.

**proposed** The supported harnesses are Claude Code, Codex and Antigravity. All three take further turns, compact
on request, resume sessions and report context fill. Each driver gets a clean environment and its own config or
home directory, so nothing of the builder's own setup is loaded, and the harness's own updating, sandboxing and
automatic compaction are turned off. `docs/HARNESSES.md` records how each behaves. A custom harness around an LLM
is one more implementation of the trait. Antigravity uses the Agent Client Protocol (`agy acp` on stdio) for both
its Gemini API key harness and its local Google login harness.

**decided (owner, 2026-11-12)** x100 runs the builder's local agents on their own subscriptions, the way Orca,
herdr and T3 Code do. Such a driver is the harness's own terminal interface, run in a terminal of its own. The
builder reaches that terminal from the Team tab by opening the agent.

**proposed** So each harness can be run in two ways, and the router treats them as two harnesses with their own
models and prices. The terminal way is the default where a local login exists.

| | In a terminal, on the builder's local login | Headless, on an API key from the vault |
|---|---|---|
| Program | The harness's own interactive program (`claude`, `codex`), unmodified, in a pseudo-terminal in the agent's sandbox. | A child process with structured output, as M3 built: stream-json in and out for Claude Code, `codex app-server` on stdio for Codex. |
| Credential | The login the builder already has. | The key, held by reference and swapped in by the proxy. |
| Input | The start pack as appended instructions, each turn as typed input. The daemon's tools through the harness's MCP settings. | Structured. |
| Turn ends, failures, usage | The harness's own hooks, which post to the daemon, and the state the program reports on its terminal. | The structured output. |
| Opening the agent shows | The terminal's bytes, recorded per driver and followed live. | The transcript, rendered as a terminal. |

For Codex on a login, the daemon also runs Codex's own app-server on the same login and attaches the terminal to
it, which gives structured events as well as the terminal. The daemon keeps a terminal emulator per driver,
since the program asks its terminal questions and expects answers whether or not anyone is watching.
`docs/HARNESSES.md` records how each program is driven.

**decided (owner, 2026-11-12)** A harness on a local login reads its own login, and rewrites it when the token
refreshes, so the login must be reachable and writable inside the agent's sandbox, where commands the agent runs
could read it. This is an exception to "agents never hold credential values", for the provider login only, and
the owner accepted it. Every other credential still goes through the vault. x100 itself never reads, copies or
stores the login, which the providers' terms also require. What limits the exception:

- Nothing else of the builder's home is visible.
- (The builder, 2026-11-28) Only the login of the harness the driver runs on is visible, and of it only what
  the program needs, its token file alone, which a command the agent runs can still read. See [What a sandbox
  shows of a login](#what-a-sandbox-shows-of-a-login).
- The harness is told to refuse reads of the login.
- Anything a driver emits is scanned for it.

How one login is shared among many drivers is open until M3T tries it on a real login. What is known is under
[What a sandbox shows of a login](#what-a-sandbox-shows-of-a-login).

**proposed** The providers' terms leave unclear whether several drivers may run at once on one subscription,
and their limits assume one person's use. So the builder sets how many terminal drivers may run at once on each
login, 4 by default (the owner's choice, 2026-11-12), and the router counts it like a machine's cap.

**proposed (2026-12-01)** The chief, the leads and the workers share that cap. Workers that started first once
held every slot of a login mid-turn while their lead waited to review and merge, so the whole team stalled. So a
login keeps a slot for each chief and lead that has no live driver, of every project that may run on it (one that
allows a harness on the login and is not paused; an agent the builder stopped keeps nothing, and so does one with
nothing in reach, neither working nor waiting and with nothing in its inbox, so an idle project on a shared login
holds back no other project's workers). A worker's new driver
starts only if those slots are still free after it starts; otherwise the worker waits with
`LoginKeptForManagers`, a capacity reason like `LoginFull`. The chief and the leads use the whole cap, and a
warm driver keeps its slot whoever its agent is. At most all but one slot is kept, so a team with at least as
many managers as the cap still gets its workers' work done. Each project's turn loop tells the daemon's fleet
its chief and leads and its logins on every pass, and the fleet counts them across projects as it counts drivers.

Nothing is ended mid-turn: the kept slots stop the starved state from arising. It can still arise where the cap
is lowered while drivers run, where more managers wait than the cap less one, or in the moment before a
project's loop has said that a new lead joined. Then the manager waits for a driver to end or go warm, and a
warm worker's driver is retired for it (`SlotNeeded`, below). A worker held back by a login never retires a
manager's warm driver, since the login would keep that slot for the manager.

**proposed** Three parts of the daemon need a model's answer without an agent: the gate's classifier, the lab's
judge, and the rating of the builder's requests (see [The chief's model and
effort](#the-chiefs-model-and-effort)). None runs in a harness. Each is a **one-off call** to a decision model
(see [Gate](#gate)), made by the daemon. It is not a driver and belongs to no agent. It is an event and a
charge: the classifier's to the acting agent's lead or the project, the judge's to the lab line, the rating's
to the project. The judge asks a score question. M14 builds it.

**As built (R5).** The classifier and the rating share one calling path in `x100-orch/src/oneoff.rs`: the
payer's budget is checked, the request goes through the vault's proxy, and the call, its charge and each use of
the key are events. The adapters in `x100-gate/src/decision` take any set of choice questions and return the
option picked for each, which the classifier and the rating each read in their own terms. A key's use for the
rating names the chief and no driver, since the chief has none yet.

## What lives outside a driver

**proposed** The daemon keeps, for every agent, everything a new driver needs to pick up its work:

| Record | What it holds |
|---|---|
| The agent | Role, charter, parent, children, effort range, memories and skills. |
| Its tasks | What each asks, where it sits in the task tree, who delegated it, the effort it needs, its status, its progress note and its thread. |
| Its inbox | Everything delivered to it and not yet handled. |
| Its open business | Waits, jobs it scheduled, tasks it delegated and has not accepted, messages awaiting a reply, held actions. |
| Its transcript | Every turn of every driver it has had (text, tool calls, results, usage), recorded by the daemon in x100's own format as the driver streams it. No provider's own transcript is relied on. |
| Its work | The worktree in its sandbox. The daemon commits it to a hidden checkpoint ref at the end of every turn, so the work is never lost with a driver. |
| Its spend | In the ledger. |

The progress note is the driver's own short account of where the task stands: what is done, what is next, what
was decided. Drivers keep it current with `update_task`, and `wait` cannot be called without one.

### Threads

**decided (owner, 2026-12-03)** "rather than showing TUI for agents and subagents, use 'threads' similar to how they
work in T3 code (all context is in the thread similar to how it is inside of Claude code, subagents are linked off
from the thread alongside tool calls, thoughts, actions)". A **thread** is what one driver, and each subagent it
started, saw and did, built from the transcript and the project's log, not from terminal bytes. Built (cut 1a of
the owner's phase 1): the data, the ingestion, the model, the protocol and the builder's MCP. Built (cut 1b): the
views, below.

- **The views.** `x100_client::thread_view` turns a thread's assembled `View` into what both interfaces draw:
  assistant text, thinking, what the driver was given, *work* (calls with nothing between them, folded to one summary
  row whose words come from the kinds of call: "Changed 1 file and ran 1 command"), a subagent (its card, from the
  `Subagent` entries; a spawning call is not a row of its own, and one whose child was not captured is a "Delegated"
  row that says it is the summary only), the gate's actions, and rules for a turn, a driver change or a start pack.
  Each item has a key that stays the same as the thread grows, so an opened row stays open. The app's `ThreadPane`
  (`x100-app/src/team/threads.rs`) and the terminal interface's `ThreadUi` (`x100-tui/src/thread.rs`) each hold, for
  the agent open, the list of its threads (`threads.list`, asked again when the team changes and when a followed
  thread's turn or subagent changes), the thread shown (followed with `threads.subscribe` from the start, each row
  once), and the way to it: a *run* (one driver's own thread) picked or, until one is, the newest going, and under it
  the subagents opened. A path opened from a run stays under that run, so Back returns to the thread it came from and
  another run starting does not move the view. A thread that cannot be followed (the daemon refuses the subscription,
  or its stream ends) is opened again from the row it reached, after a wait of half a second that doubles to half a
  minute, and the view says why meanwhile. What is open in a thread is kept per thread, a message's parse per loaded
  thread and checked against its text, and the terminal interface keeps the place of each page that follows its end,
  so a reader paged up is not moved by new lines and Back finds the parent where it was left. An agent in two runs at
  once has both in the selector, and the run shown is always on it, the earlier ones included. The raw
  terminal is a `terminal.subscribe` of the run's driver, replayed and followed as before, shown only when asked for.
  Deleted with it: the stacked live-output sessions (their seam, their New Driver banner, the log writer that turned
  transcript items into terminal text, and the terminal interface's ANSI log).
- **Identity.** A transcript entry is still keyed `(agent, pos)`, and an agent can serve several tasks at once, each
  in a driver of its own, so a thread is never a stretch of positions. An entry now also says, each optional so an
  entry written before is still read, as a *historical* thread (the whole of a driver's entries, with no task, turn or
  subagent), with no migration:
  - `driver`, which is the execution until runs exist (phase 2);
  - `task`, the task the driver acted for when the turn began (`DriverRecord::task`), none for the chief's turns on no
    task;
  - `turn`, counted from 1 within the driver by the actor, as it records `TurnStarted`; the start pack and the change
    of driver come before any turn and have none;
  - `parent`, for an entry of a subagent's own thread, the id of the tool call that spawned it (`agent:<id>` when none
    could be joined to it);
  - `source`, the harness's own id for the entry, scoped to the provider session;
  - `after`, the last event of the project's log when the entry was stored, which the store fills in (see "Reading a
    thread").
  A **thread key** is `(agent, driver)` for a driver's own thread, and `(agent, driver, call)` for a subagent's.
  What a turn was given is recorded as `Input`, the redacted text exactly as the driver was given it, with the inbox
  items it came from. A subagent's start, end and partial capture are `Subagent` entries in the *driver's* thread, at
  the time they happened, so a child that starts late, or ends after the turn that spawned it, still appears where it
  belongs; its own words are in entries whose `parent` is its call, and carry the turn that spawned it.
- **One entry once.** The store admits an entry only if its `source` is not stored for the agent already, checking
  and inserting in one write transaction, and tells followers only of what was stored. A block's source is its row's
  `uuid` and its place in the row, under the session's id (`claude:<session>:<uuid>:<n>`, and `<agent id>` inside it
  for a subagent): a session file's rows share a message id, so the message id is not one. Two blocks of equal text
  from two rows are two entries; one row read twice, or a session resumed by a later driver of the agent and read from
  its start, is one. An entry with no id of its own is stored each time it is told, and the harness tells it once. What
  the actor does about an item follows from whether it was stored: a call the harness gives an id for and tells twice
  opens one call to wait for a result of, not two; and a **charge** is made once for each request: the terminal driver
  tells each request's usage under the id of the request (`claude:<session>:usage:<message id>`), the entry that
  records it is the one that says it was charged, and a duplicate is not charged again. So a session resumed by a later
  driver, read from its top, charges only the requests it did not hold before (a session resumed once by a build before
  this one has its old requests charged once more). Indexes on expressions over the stored entry (`transcript_thread`, `transcript_source`,
  `transcript_kind`) find a thread, a source and a kind of entry without a column, so rows written before are found too.
- **Where each harness's thread comes from, and who owns what** (`docs/HARNESSES.md` has the wire facts).
  - Claude Code in a terminal: the driver's own calls and results come from its hooks, and its text and thinking from the
    session file; a subagent's rows, calls and results come from its own file under the session
    (`<session>/subagents/agent-<id>.jsonl`), joined to its spawning call by the ids Claude Code writes (below). The hooks a
    subagent causes say `agent_id`; they are never read as the driver's calls, and its `StopFailure` is its own.
  - Claude Code headless (stream-json): its messages carry `parent_tool_use_id`, and `task_started` and
    `task_notification` give a subagent's start and end. x100's own stream driver runs `--bare`, which leaves the
    program no `Agent` tool, so it starts none today.
  - Codex: `reasoning` items' summaries; x100 turns Codex's sub-agents off. Antigravity: `agent_thought_chunk`; a subagent
    shows only as its `invoke_subagent` call and result.
- **The join, for Claude Code 2.1.333.** Two ids name the call that spawned a subagent: its meta file's `toolUseId`
  (Claude Code's own record) and the id the spawning call's `PostToolUse` hook returns it by (`tool_response.agentId`,
  which is the file's `<id>`). Heard from both, they must name the same call. One alone is enough. Neither description
  nor order is used: two subagents may be given one description and start at once, and hooks do not arrive in a fixed
  order. A subagent that nothing names after about ten seconds is kept under `agent:<id>` as *unattributed*; two ids
  that disagree are kept there too, as a *gap*. Its rows wait, bounded, until its call is known.
- **Keeping a subagent out of the turn.** What a subagent does is never the driver's: it ends no turn (a turn ends at
  the driver's own `Stop`), fails none, sets none's last words, and bills nothing. Usage is read from the driver's own
  requests only; the stream's `result` already totals a subagent's. A subagent's own requests are not charged by the
  terminal driver today (**known limit**: they were not before either).
- **Thinking.** Only reasoning the harness shows its user is kept, as `Thinking`, and goes through the same redaction as
  tool output at the storage boundary. Claude Code: a `thinking` block's text, never a `redacted_thinking` block or a
  signature. Codex: a `reasoning` item's `summary`, never its `content`. Antigravity: `agent_thought_chunk`, joined into
  one entry per run of chunks.
- **Reading a thread.** `threads.read` pages a thread by one cursor, a place in each of its two sources: the last
  transcript position and the last project event read. The rows of a page are the two sources merged, taking the
  earlier head of the two each time, so each source keeps its own order whatever its clocks said. An entry stored with
  `after` goes after that event and before the next: the store reads the project log's last event number as it stores
  an entry, so what the gate did and what the driver said are ordered by what happened first, not by the clock, which
  cannot tell within one millisecond. A follower, which hears an event and then an entry as they are stored, and a
  reader that reads both later, then agree. (Two writes that race, an entry and an event stored at once, may be
  ordered either way, once, for everyone.) An entry stored before `after` was kept is placed by its time, the
  transcript before the project's log where the milliseconds are equal. The project's side is the gate's steps for the driver's actions (`ProjectState::action_rows`,
  a derived index like the gate's, rebuilt by folding): each action's proposal, rating, hold, approval or denial and
  outcome, with the action's id so a reader folds them into one row, and a merge is shown in the threads of the task it
  lands. Routine requests out are left out. `threads.subscribe` registers with both sources before it reads, reads to the
  end from the cursor, then waits to be woken by either, so a ruling or a landing that comes after the thread's last
  transcript entry still arrives. A subagent's thread has no steps of the gate: its driver answers for what it does.
- **Honest capture.** A thread whose capture is partial says so: a subagent unattributed, with a gap, or a harness that
  gives only the summary it returns (`summary_only`, by the call's tool name when no child was captured). Something a
  harness showed only on its terminal screen, such as a dialog no row of its session holds, is in the raw terminal
  (`terminal.read`), and a thread says its driver has one.

**proposed** Every fresh driver starts from a **start pack** the daemon builds from those records, split into
two parts so the provider's prompt cache stays hot across agents and restarts (R17):

- **Static system prompt** (sent as the harness's appended system prompt or developer instructions, ordered from
  most shared to most specific):
  1. Project-wide static sections: project name and intent, role guide, workspace rules, objective (for the
     chief), check command before merge, the repository's `AGENTS.md` on main (R12), and the skills catalogue.
  2. Agent-static sections: role name, agent id, position, effort range, charter, and team roster.
- **Volatile initial context** (prepended once to the driver's first user turn, never frozen in the system
  prompt):
  1. The agent's memory index, then its scratchpad excerpt in a section of its own (`YOUR SCRATCHPAD`, at most
     2000 characters, ADD-34), and a compact summary of the project's written specs (headings and line items).
  2. The current task, its place in the task tree (the tasks above it and the spec sections or line items its
     branch serves), its progress note, the end of its thread, and main, where its work lands when accepted,
     with the `git diff --stat <main>...HEAD` and `git diff <main>...HEAD -- <path>` that show the agent's own
     work (none for the builder's task, which lands through the tasks under it). The agent's other open tasks follow, one line
     each with the progress note cut to 160 characters; `read_task` gives one in full. The chief also receives
     its latest epics and recent chat.
  3. Open business (waits, jobs, delegated tasks, awaited messages, held actions) and unhandled inbox items.
  4. Why this driver is starting: a new task, a wake, a planned handoff and its reason, or a takeover with what
     failed and what was in flight.
  5. Running sandbox processes, the daemon tool calls made in the task with their results, and the
     transcript's tail.

**proposed (2026-11-28, tsk_01M8JSPG12S5G1Y1P6Z1SRF5FP)** Every file the pack or an inbox item shows is named
with its id, so the agent can pass it on in `attachments` or as `comment` evidence: a message's or a task's files
as one line each, `Attached: fil_… (name)`, the id first as in `Task: tsk_… (title)`; a file on a piece of
evidence, in a comment's item and in thread lines, as `[file: name (fil_…)]`; and a chat message's files in the
chief's recent chat as `[attached: name (fil_…), …]`. The current task lists its own files after its ask. The agent
opens one by its id with `read_file`, among the agents' tools below.

The pack takes at most a set share of the new model's context window, and no section can push it past that.
**proposed (2026-11-30, the owner)** It also takes at most 100,000 characters, about 25,000 tokens, whatever
the window (`pack::PACK_CHARS`): the owner keeps a driver's context under half its window, and a pack of
100,000 tokens on a million-token model was already pushing that before the work began. The share applies
when it is smaller. The tool calls take at most 10% of the budget, 10,000 characters at the cap: the latest 20 are shown with their arguments and results clipped to
300 characters, and earlier ones are counted by tool (a brief lives in its task, so clipping loses nothing
durable). **proposed (2026-11-30)** The pack carries no diff of the agent's work. A diff from the commit the
task began on counted everything the branch had merged since, and reached 500,000 characters; the agent asks
git for its own work against the branch named in its task instead. The transcript tail gets what is left, at
most 20,000 characters whatever the window, each text entry cut to 4,000, and ends with the position to read
back from with `read_transcript`. A final hard ceiling cuts the volatile part to what the system prompt leaves
of the budget, with a note saying so. The system prompt is never cut: it is the guide, the role and
the charter, and each of its sections is bounded. Older transcript is what gets cut, which is why the progress note matters. A fresh task, a wake after a long wait, a planned handoff and a takeover after
a crash all start a driver the same way. They differ only in what the records hold.

**proposed** A failure takeover always rebuilds from the start pack, even when the new driver uses the same
harness, so a broken provider session is never replayed. Healthy warm drivers stopped for capacity
(`SlotNeeded`, `NextTask::Kept`), sandbox mount changes (`SandboxChanged`) or a delegation asked `fresh` may
resume their provider session on their own task before the prompt cache expires (`StartReason::Resumed`), and
one kept for its agent's next task resumes there (above), falling back to a fresh start pack if the session's
files cannot be copied or the resume fails.

## Finding a driver

**decided (owner, 2026-11-11)** The daemon finds or allocates a compatible driver for all work. Nothing pins an
agent to a harness or model.

**decided (owner, 2026-11-28, PRD-83)** A builder's chat pick applies to the chief. A manager's model list applies
to the task it delegates.

**decided (owner, 2026-12-02)** With "Fix subagents" on, the chat pick's model applies to every agent of the
project, so a run can be held to one model.

- **The builder's pick in the chat**, which the chief runs on. The builder sends a message with a model, an
  effort or both picked, and the project keeps the pick (`ProjectEvent::ChatPickSet`, the builder's only, read by
  every client from `Project::chat_pick`) for every later turn of the chief until the builder picks again or
  picks Auto. A message sent with no pick leaves it as it is. It is the only pin. A warm chief driver on another
  model is retired (`Unfit::NotPicked`), and one mid-task hands off (`PlannedReason::Picked`). Switching to Auto
  retires nothing: the warm driver on the picked model keeps the chief's turns until its warm period ends, and
  only the chief's next new driver is the router's.
- **Subagents fixed to the pick.** The pick's `fix_subagents` (serde default off, so a pick stored before it
  reads as off; dropped by `ChatPick::normalized` when the pick has no model) holds every other agent, and every
  lab driver, to the pick's model. `x100_router::pick_for(project, agent, purpose)` is the one place that says
  what the pick holds a turn to: the whole pick for the chief's work, the model alone (`Pick::fixed`) for anyone
  else while the flag is on, nothing otherwise. The orchestrator's turns, lab runs, the warm-driver checks
  (`upkeep`, `hand_off`) and triage all ask it. A fixed turn skips the task's list and its tier, as the chief's
  pick does, and is recorded as `Chosen::Fixed`. Each agent keeps its own effort, since its range and its task's
  effort are what its delegator set for the work, and the decision model's advice holds where the model offers
  that level. A picked model often has one level only (Claude Code reports none for Haiku, which discovery
  offers at Low), so where it offers no level the agent's range admits for its task, the turn runs at the
  least level that meets the task, or the model's highest (`rules::picked_model_effort`). The chief's pick of a
  model alone falls back the same way, where it used to wait with no effort in range. The fold admits a
  driver outside its agent's range only for this, a `Pick` or `Fixed` driver on the pick's model, and for the
  chief's picked effort. A picked model no allowed harness on the machine offers leaves no candidate, and the
  turn waits with `Incompatible::PickNotOffered(model)`, a reason for the builder, rather than run on another
  model. A warm driver on another model is retired, or handed off mid-task, as the chief's is.
- **A task's list of models.** A manager hands a task on with `delegate` `models`, an ordered list of model and
  effort pairs, one per harness it wants used, each optionally naming the harness (the account). The list is
  checked against what the allowed harnesses offer, at the efforts they offer and inside the assignee's range,
  and kept with the assignment (`Assignment::models`). The router starts the first entry every rule passes,
  passing over harness and model pairs that failed on the task. A spent account, a cool-off, a disallowed
  harness or a failure can move the task down the list.

**decided (owner, 2026-11-29)** With no eligible list entry, the router follows the assignee's role and the
delegator's tier. Child managers target the delegator's tier. Leaves target Mid under Top and Small under Mid
or Small. The exact calling driver's catalogue tier is stored in `Assignment::parent_tier`. A scheduled
delegation uses the tier at scheduling time. An agent-delegated assignment written without a tier assumes Mid,
so replay and takeover give it a stable target. The router tries the target tier first, then lower tiers in
descending order, then higher tiers in ascending order. It chooses the cheapest compatible model across the
allowed harnesses within each tier. Among models at one price it takes the lower effort, then the harness, then
that harness's newest model, the one whose id has the highest numbers read in order (`claude-sonnet-5-5` over
`claude-sonnet-5` over `claude-sonnet-4-6`), then the model name and machine so the choice is deterministic.
Discovery gives every model of a tier one inferred price, so without the version the name alone would pick the
oldest. The version comes after the harness because numbers compare only within one provider's ids. It retries a
failed harness and model pair only when every fresh option is exhausted.

A compatible warm driver can keep its turn at the same priority. An earlier eligible list entry or an eligible
tier earlier in the fallback order can replace it. `Driver::chosen` records the builder pick, the selected list
entry, or the automatic choice. The delegated choice records the target and selected tiers and whether the
task's list was exhausted so the Log can explain the fallback. Manager start packs show the active model and
tier, explain the automatic defaults and show how to use lists for hard work or builder instructions.

**proposed** Each harness publishes the models it runs, each at one or more effort levels (Low to Max) with a
price. The delegator states the effort a task needs when it delegates it. A driver is compatible with an agent's
work when all of these hold:

1. Its effort level is at least what the task needs, once that is clamped into the agent's range, and is itself
   inside the range.
2. The builder allows its harness in the project. A project allows harness accounts, never single models:
   every model an allowed harness reports it offers may run, so the models follow what each harness reports.
3. Its harness is not blocked: no driver of it failed for a reason only the builder can fix (see
   [What needs the builder](#what-needs-the-builder-pause-and-stop)).
4. Its harness and model are not cooling off after a provider failure.
5. Every usage window of the login it runs on is below where this kind of work stops (see
   [Capacity](#capacity-usage-windows-room-and-the-queue)).
6. Its machine can run the agent's sandbox, is under its cap on live drivers, and has more free memory and disk
   than its floors. In v1 there is one machine. A terminal driver's login is under its cap, and a worker's
   leaves a slot for each chief and lead without a driver (see [Harnesses](#harnesses)).
7. The lead's budget and the project's both allow it, and so does the objective's round, if the project has
   one (see [Objective and rounds](#objective-and-rounds)).

Every turn needs a compatible driver, a further turn on a warm one included, so a budget that is reached stops
the next turn, not only the next driver. The chief's tier floor (see
[The chief's model and effort](#the-chiefs-model-and-effort)) is not one of the seven: it chooses which models are
candidates for the chief's new drivers before the rules are asked of them, and gives no reason of its own.

**decided (owner, 2026-11-29)** A new leaf worker defaults to Low through High. A manager worker inherits its
parent's range by default. The chief can supply an explicit range for either. A task's effort can change when
its delegator sends it back asking for more or its assignee asks for more in `update_task`. Either is clamped
into the agent's range.

The router looks in this order:

1. **Find.** Reuse a compatible warm driver when it matches the highest eligible list entry or tier, or when
   automatic routing has no task preference.
2. **Allocate.** Start the least expensive eligible driver at the highest eligible priority. The choice and its
   cost go in the log and the ledger.
3. **Wait.** If nothing is compatible, the agent waits for a driver and its parent is told why. A change that
   could help (a setting, a budget, a cool-off ending, a slot freeing) ends the wait. If the wait reaches its
   deadline, the daemon reports the task failed to its delegator.

**proposed** A harness and model that fail for a reason that looks like the provider's (an outage, a rate limit)
cool off for a set time, for every project, and are skipped meanwhile. A refused key is not cooled off: it
blocks the harness, and the daemon tries it again by itself, one driver at a time, until a try works
(Blocked harnesses, under [What needs the builder](#what-needs-the-builder-pause-and-stop)). The end of a
cool-off is a job. Both harnesses retry a failing provider themselves, so their retry counts are set low and the
router is what moves the work elsewhere.

**decided (owner, 2026-11-11)** Budgets are per lead inside a project total. The ledger holds the project's
budget and one budget per lead, set by the chief or by the builder. A driver's cost is charged to the lead at the
top of its agent's branch of the tree, and the chief's own drivers to the project. Before a driver starts, the
router checks both the lead's budget and the project's. The leads' budgets together never exceed the project's
total: a `form_team`, `set_budget` or builder's change that would pass it is refused.

**proposed** How charging works:

- A worker the chief runs directly, with no lead above it, is charged to the project like the chief.
- The cost of a turn is what its harness reports (Claude Code), or the tokens it reports at the model's listed
  price (Codex and Antigravity). The charge records which.
- A price covers input, cached input, output, cache writes at two lifetimes, and a higher tier for long prompts.
- Under a subscription login the figure is what the same work would cost at list price, not what the builder
  pays.
- When a lead reaches its budget, the daemon puts a notice in the chief's inbox. When the project reaches its
  total, the daemon posts the notice in the chat itself, since a chief turn to say so could not be paid for.

### The chief's model and effort

**decided (owner, 2026-11-17, asked 2026-11-14)** The first message of a project is rated for difficulty, and
the chief's model is chosen from those the harnesses the builder allows offer: the mid tier (Sonnet's class) at
least, the top tier (Opus's or Fable's class) only for hard and very hard work. The rating also sets the chief's
effort. With no decision model connected, the chief gets the mid tier at a default effort.

**decided (owner, 2026-11-28)** The rating rates each new task of the builder's, not only the first message,
and only while the chat's picker is on Automatic.

**proposed** How:

- **Tiers.** Each harness's catalogue states a tier for each of its models, small, mid or top, which the adapter
  fills in. Claude Code: Fable and Opus top, Sonnet mid, Haiku small. Codex, by price against Claude's: astra
  top, 6.1-sol mid, 6.1-terra and luna small. Antigravity: Gemini 4 Neon (and Opus on Google login) top, Gemini 4
  Hydrogen and Argon (and Sonnet on Google login) mid, Gemini 3.8 Flash small. A fake harness's script states it
  per model, mid if it does not say. A harness with other model names maps onto the same tiers, and the router
  keeps no table of names.
- **The rating.** One choice question to the decision model, "how hard is what the person asks for, for the
  lead agent to plan and see through", on a closed scale with each option described: easy, medium, hard, very
  hard. The input is the builder's first message, or a new task's title and what it asks, cut to 4,000
  characters. The table, in
  `x100_core::rating`:

  | Rating | Tier | Effort |
  |---|---|---|
  | Easy | Mid | Low |
  | Medium | Mid | Medium |
  | Hard | Top | High |
  | Very hard | Top | Max |
  | Not rated | Mid | The chief's range as it stands: Medium to High for a new project |

- **The builder's pick.** A model or effort the builder picked in the chat holds for every turn of the chief
  (worker reports, comments, waits, handoffs and cold starts included) and comes before the rating's tier and
  any triage of effort, until the builder picks Auto (see [Finding a driver](#finding-a-driver)).
- **When.** Before the chief's turn on the builder's first message, so its first driver already fits, and
  before the chief's next turn after it takes up a new task of the builder's: one opened for it at the top of
  the tree (`start_task`, a round's task, a brief's), not a reflection, and not one started again. The first such
  task after the first message is that message's request, set up from it, and is not rated again. Nothing is
  rated while the builder has a model or an effort picked in the chat, since the pick decides; a task still
  held when the picker returns to Automatic is rated before the chief's next turn on it. The fold keeps where
  the first message stands (awaited, due once the builder writes, rated, or passed when the chief had a driver
  after it with no rating, as with a pick or in a log from before R5), the task due for its rating, and the
  rating in force, which is the latest. A log that stops between a request and the chief's turn on it is rated
  when that chief starts. A rating call in flight when the builder picks a model or an effort is recorded as a
  call and charged, and the rating is not.
- **What it records.** One `ChiefRated` event holds the message or the task, what came of asking (an answer with its
  confidence, not connected, or no answer and why) and the tier and effort the table gave, in the same append
  as the call, its charge and the key's use. The tier and effort are stored, so a later table does not change
  what an earlier rating meant. The rating survives a restart and a takeover, since the router reads it from
  the fold, and is never asked again.
- **What it sets.** The chief's effort range becomes the rated effort alone, by an `EffortSet` from the daemon
  in the same append, so the Team tab shows the range in force, until the next rating sets it again. A new
  effort retires the chief's warm driver, as any change of range does, so its next turn starts on the new tier. The chief hands work only to leads, which have
  ranges of their own, so no other agent inherits it. The tier is a floor on the chief's new drivers: the
  router leaves out every model below it, and "cheapest" picks the lowest tier at or above it. Nothing else's
  driver is chosen by tier, and a warm driver is not ended for its tier.
- **What the builder allows.** If no harness the builder allows that the daemon can start offers a model at or
  above the rated tier, the floor drops to the highest tier one does offer, so the chief always starts. The Log
  line for the chief's first driver says so. A tier the builder allows but that cannot run now (cooling off, a spent
  window) does not lower the floor: the chief takes a higher tier if one can run, and otherwise waits as any
  agent waits.
- **The builder's choice wins.** A range the builder or the chief set for the chief is kept by every later
  rating, and the rating's tier still holds; a range set after a rating replaces the rating's. Only the daemon's
  own setting from a rating is not their choice. An allowed harness offering one
  model gives the chief that model whatever the rating.
- **No answer.** No decision model connected, an error, a refusal, or no answer within five seconds gives the
  mid tier and leaves the chief's range as it is. The rating is asked once, with no second try, so the chief's
  first turn waits at most five seconds for it. A provider that answers with an error or a refusal and counts
  the input is charged for it; one that counts nothing is not.
- **What the builder sees.** The Log has the rating ("Rated the builder's first message hard, 86% sure: the
  chief gets the top tier at high effort", "Rated the builder's task … very hard", or why it was not rated) and,
  on the line that names the chief's first driver after it, its tier and the rating that chose it, and when the builder allows nothing on the rated tier,
  that. The app and the terminal interface show the same lines. There is no switch: the rating costs a
  fraction of a cent per request, and disconnecting the decision model or picking in the chat stops it.

## Capacity: usage windows, room and the queue

**decided (owner, 2026-11-17)** x100 knows how much of each login's allowance is left where the harness reports
it, slows before a window is spent, queues work by priority when capacity is short, and says when it will resume.
A machine's cap covers memory and disk as well as drivers. In the week this was decided, two or three agents on
one subscription used up its five-hour and then its weekly window and stopped with "You've hit your 5-hour limit
· resets 11pm", and seven agents building at once filled a 1 TB disk. The rest of this section is **proposed
(R9)**, the design as built.

**A usage window as data.** A window belongs to an `Account`: the login terminal drivers share, or for a headless
harness the account x100 knows only as that harness. Each window has a name ("5-hour", "7-day", "third-party",
or "limit" for a limit message that names none), a share used (`Percent`), a reset time if the harness gave
one, and the models it holds back when it covers only some of the account's (`models`, left out for every
model). Antigravity's third-party quota is the one such window: it names the account's non-Gemini models and
the model that stopped on it, and the router passes over only those. Claude Code
gives its status line `rate_limits.five_hour` and `.seven_day` with `used_percentage` and `resets_at`, which the
terminal driver reads at each turn's end; Codex sends `account/rateLimits/updated` with a primary and a secondary
window. A harness that reports nothing has no windows, and x100 learns of them only from a limit message. Stored,
in the daemon's log:

- `UsageReported { account, windows, limit }`: each window named replaces what was known of it. `limit` (serde
  default `None`) is what the harness said when a turn stopped on these windows. A report is recorded only when a
  window moves by a whole point or its reset moves, or after ten minutes unchanged, so the log says when each was
  last heard without a line for every turn.
- `WindowReset { account, window }`, appended by the reset job.
- The job `ResetWindow { account, window }`, scheduled at the reset of every window at or past the lowest share
  where work stops.
- The daemon's fold keeps each account's windows with when each was heard. A window whose reset time has passed
  counts as empty whether or not its job has fired.

Held only in memory: the windows a Codex driver last reported, which give a limit its reset time, and the
machine's room, measured when it is needed. Claude Code's driver passes on its windows at every turn's end and
the router decides what is new.

**Slowing before the wall.** Three daemon settings, the same for every project because a login's windows are
shared by every project on it, so a per-project threshold would let one project spend another's reserve:

| Setting | Default | What |
|---|---|---|
| `new_work_below` | 90% | New work below the chief and the leads starts only while every window of its login is below this. |
| `chief_and_leads_below` | 97% | The chief's and the leads' turns start only below this. |
| (work in flight) | 100% | A task already begun (a turn of it ran, a progress note was written, or its driver ended mid-task) goes on until the window is spent. |

The 90 matches where the drivers used to warn. Of the last tenth, seven points are for work already in flight
to finish, and three for the chief and the leads to review it and tell the builder. These are guesses until a
real login shows how much one turn of each kind uses (see `docs/STATUS.md`). A refusal names the window, how full
it is, where this work stops and when the window resets, and the Log says it in those words.

**Queueing by priority.** A refusal with any capacity reason (a usage window, the machine's room, a machine's or a
login's cap, a cool-off) means an allowed driver will fit once it clears, so the agent is queued: it waits for a
driver with the reasons, and the time it is expected to start is the earliest reset among them ("when a driver
ends" for room). A turn waiting on the memory or disk floor is decided again on the project loop's
`room_recheck` beat (30 seconds), the one the low-disk cleanup runs on, since room frees as other programs end
and no event says so: half a minute is short beside a turn, and the beat measures the room for the cleanup
anyway, so it costs nothing while no turn waits. The beat is a `tokio::time::Interval` kept across the loop;
a recheck made as a new sleep each time round the loop never fired while the cleanup beat, of the same period,
woke the loop first, and a chief stayed queued eleven minutes after the disk had freed. Its parent is not woken to hear of it: a lead's turn to note it would spend the reserve the
queue waits for. Other refusals (a budget, a blocked harness, nothing allowed, no effort in range) need a
decision, and the parent is told as before. A budget holds every driver alike, so a refusal with a budget among
its reasons is not queued, whatever else it holds. What a refusal comes to is one function, `DriverWait::of` in
`x100-core`, which the orchestrator, the Budget tab's queue and the list of what needs the builder all ask
(proposed R8, round 2). A queued agent's wait deadline is the daemon's default wait past its expected start, so a queue
for a weekly window is not listed as waiting too long after a day. The deadline fails nothing (see "Nobody
working and nothing listed"). When anything frees, each project's turn loop tries its
queued agents first, in rank order:

1. Work in flight before new work.
2. The chief, then the leads, then the workers.
3. What the delegator marked with `delegate`'s `priority`: urgent, normal (the default), later. It is recorded as
   `TaskEvent::PrioritySet`, and a `delegate` call recorded before priorities existed reads as normal. A task's
   size (see "Task size") orders nothing here.
4. The project's work before the lab's.
5. The longest waiting first.

A turn is decided one at a time and each start takes its room, so a reset starts queued work in that order up to
the caps, not all at once. A pass of the loop judges every agent it walks at one time, read once when the pass
begins, so a window's reset or a cool-off's end that the clock passes meanwhile counts from the next pass, which
the job's `reconsider()` starts after its event is appended, for all of them alike. Judged each on a clock of its
own, Urgent could be found out of room just before the reset and Normal in room just after it, and Normal would
start first. The order holds within a project. Across projects, room goes to whichever project's
loop asks first; a shared queue in the fleet that reserves freed room for a higher-ranked agent of another project
is **proposed** and not built.

**A limit reached anyway.** A turn that stops on a usage limit fails with `ProviderFailure::UsageLimit { said,
resets_at }`. Claude Code reports a usage limit and a provider throttling every caller alike, as a 429 of
category `rate_limit`, so only the words tell them apart. Any text with "limit" and "usage", "hit your" or
"reset" beside it is a limit, broad on purpose since the wording changes between versions, except a provider's
"(not your usage limit)", which is a rate limit that cools off. So "You've hit your 5-hour limit · resets 1:20pm
(America/Chicago)" is a limit. Both Claude Code drivers read the turn's words. The terminal driver also reads
its screen, but only for a failure of category `rate_limit` or none, and only a line that begins as Claude
Code's own notice does ("You've hit your …", "Claude usage limit …", "5-hour limit …", past the markers drawn
before it, `limits::limit_notice`). The screen also shows the prompt the driver typed and the model's and
tools' output. On 2026-11-30 a line of the App worker's inbox about a 7-day usage window was read as the notice,
and held the login's 7-day window at 100% until its real reset (T-226). Codex's `usageLimitExceeded` gets its
reset from the windows it last reported. A limit is not an outage, so nothing cools off, and not the work's
fault, so it does not count toward the three failures that hold an agent while its hold keeps its harness and
model out. A report of the account's real usage replaces a hold. If the same pair is let back in before the
reset its last limit named and stops on a limit again, the hold did not take: that limit counts toward the
three and the pair is skipped, so a limit that does not hold cannot repeat without end. The window it names is recorded at 100% until the time the words name, read by
`x100_drivers::limits::read_limit` ("11pm", "Nov 16, 11pm", "1:20pm (America/Chicago)", "try again in 2
hours", and Antigravity's packed "Resets in 126h29m45s", "24m59s" or "45s"), from when the failure reached the
daemon. A limit can also come as a turn's text rather than an error: Antigravity sends "⚠ Third-party quota
reached. … Resets in …" as an ordinary answer in a turn that ends completed, and its driver fails that turn as a
usage limit, so it is neither the agent's answer nor a turn without progress. Google's `RESOURCE_EXHAUSTED` is a
spent account too, not a rate limit on one model. The failure is recorded with the reset the router holds
the account to, and its Log line names the account, the harness's words and that time. A time with no zone named is in the machine's own zone, which is the one the harness wrote it in. A
zone this machine's database does not know, a delay longer than 31 days or below zero, or a time out of range
makes the time unreadable; the parser never panics on the provider's words. Words that name no window are taken
to mean the account's fullest window that resets later; words with no time it can read fall back on that
window's reset. When nothing gives a reset, the account is held for its backoff (owner, 2026-11-28): two
minutes for the first such limit, doubling on each repeat (4, 8, 16, 32) up to the daemon's `limit_fallback`
(an hour), after which one turn tries again. Google's `RESOURCE_EXHAUSTED` on a Gemini key is the case it is
for: it does not say whether a per-minute or a daily quota ran out, so a per-minute one costs minutes and a
spent daily quota still ends up held for the hour. Logins take the same backoff, for the same reason: a
login's limit nearly always names its reset or has a reported window that does, and when neither does, x100
knows no more of it than of a key's. A turn that completes on the account ends the backoff with
`BackoffReset`, so the next limit starts again from two minutes. Each hold is recorded with its limit in
`UsageReported` (`backoff`: its count and length), so it survives a restart as the hold itself does, and the
failure's Log line names the account, the cool-off and its count.
The agent's next driver is a takeover as for any failure: the router skips every harness on the spent login, so
the work goes to another allowed harness if one fits, or is queued until the reset. Nothing retries in a loop: a
spent login is out of every choice until its reset job fires.

**Resuming.** The reset is a job in the daemon's log. When it fires, `WindowReset` empties the window and every
project's loop tries its queued agents, in rank order. A reset that fell due while the daemon was stopped fires
as it starts, as every job does. A window at or past the lowest threshold whose harness gave no reset time
would hold work back for ever, so it clears `limit_fallback` after it was last heard, by a job like any reset;
a later report of the window replaces it either way.

**A queued agent's task ending another way.** Today only its wait's deadline can end it: no project is deleted
and the builder withdraws no task. When the deadline passes, the task is reported failed to its delegator with
the reasons it waited for, and the agent goes idle and leaves the queue.

**A machine's room.** Before a driver starts, the daemon measures free memory (`sysinfo`'s available memory) and
free disk (`statvfs`, the least free of the daemon's data directory and the projects root). A start is refused
when either is below the daemon's floor, `memory_floor` (2 GB) or `disk_floor` (50 GB), and the Log says how much
is free against the floor. An agent held by room is tried again when a driver ends and every 30 seconds, since
room also frees as other programs on the machine end. A further turn on a warm driver is not refused: its memory
is already taken and its work is in flight. Room is never recorded.

Measured (see `docs/STATUS.md`, R9): a fake driver in its bubblewrap sandbox, with its helper and its command,
takes about 40 MB; a real Claude Code process on this machine 200 to 520 MB, Codex's app-server about 100 MB. The
memory floor of 2 GB keeps room for about four real drivers beyond the floor's own margin. A worktree of a small
project costs little, but its build output does not: x100's own worktree is 20 MB of source and grew a 65 GB
`target` directory through one round of workspace builds and tests. The disk floor of 50 GB keeps one such build's
room. The floor stops new drivers; it does not stop builds already running from filling the disk.

**proposed, not built: a project's build output.** (R12 built the first step and a build room per agent instead
of the third: see [A repository x100 did not create](#a-repository-x100-did-not-create).) Three steps, cheapest
first. A worker's ignored build output
(`target`, `node_modules`, `.next`) is deleted when the worker is retired, since its branch holds the work and the
next worker builds again. Since 2026-11-28 each task has a worktree of its own, which goes once the task is done
(see [Agents and drivers](#agents-and-drivers)), build output and all. A shared cache of compiled crates was the second step; ADD-29 decided against it and
made each build smaller instead, and shares the builder's toolchain and registry read-only (see [A repository x100
did not create](#a-repository-x100-did-not-create), Disk). And a driver whose sandbox's disk use passes a
per-worker quota is told to clean up before it is stopped: built as [Build output](#a-repository-x100-did-not-create),
measured after each turn, a note in the turn input past a cap, and a removal from idle agents when the disk runs low.

**What the builder sees.** The Budget tab, in the app and in the terminal interface, shows each account the
project can run on with its windows (how full, when each resets, what it said when a turn stopped on it, in red
past where new work stops), the queued agents in the order they will start with their task, why, and when they are
expected to start, and the machine's memory and disk against the floors with its live drivers against its cap.
Room comes from `machines.room`, which the tab asks for every five seconds while it is open.

## Reuse, compaction and retirement

**decided (owner, 2026-11-11)** Drivers are reused where it pays.

- **Reuse.** When an agent finishes a task and another arrives soon after, the same driver takes it, so the
  agent keeps its context and the provider's prompt cache stays warm.
- **Retire.** A driver ends once its context is large and filled with many unrelated tasks.
- **Compact.** A driver can be compacted after each task is finished and the chief has verified it.

**proposed** How that works (updated in R17 for continuous sessions and prompt caching):

- **Warm drivers and observed cache TTL.** A driver whose turn ends goes to Warm instead of ending. Its warm
  period is the longer of its model's published `cache_lifetime` and the TTL observed from its provider usage
  (when a driver reports `cache_write_long > 0`, x100 treats its cache lifetime as one hour instead of five
  minutes). The end of that time is a job. Chief and lead drivers request extended cache TTL where their harness
  supports it, since their turns are separated by worker waits, while workers keep the short sliding cache.
- **Session resume and LRU slot eviction.** Provider session continuity is decoupled from a live OS process.
  When a working agent hits a machine or login concurrency cap (`terminal_drivers_per_login`), or a login's slots
  kept for managers, the daemon evicts the oldest idle warm driver (`RetireReason::SlotNeeded`) to free its slot,
  never a chief's or a lead's for a worker held back by a login. On `SlotNeeded` or
  `SandboxChanged`, the orchestrator remembers the driver's provider session id (`Ready.session`) until its cache
  expires; if the agent wakes before expiry on the same harness, model, effort and machine, the next driver
  resumes that provider session (`claude --resume`, Codex `thread/resume`, or Antigravity `session/resume`,
  recorded as `StartReason::Resumed { from }`) and falls back to a fresh cold start if resume fails.
- **A driver's context stays under half its window (decided by the owner, 2026-11-30).** No turn starts on a
  driver whose last reported context is past the daemon setting `retire_at_context` (default 50%), whatever its
  agent (the chief, a lead or a worker) and whether it is mid-task or between tasks. When the router decides the
  agent's next turn and the warm driver is past the share, it compacts first where its harness can (Claude Code,
  Codex and Antigravity do), and the turn is decided again once it has. Where the harness cannot compact, or a
  compaction leaves the reported context still past the share, the driver is retired (`ContextFull`) and a new
  one takes the turn. A driver mid-task gives its work to the new one as a planned handoff with no last turn,
  which would run past the share: the new driver starts from the progress note and the transcript's tail. The
  log records each of these as `DriverEvent::OverShare`, with the fill and the share it was past, which the Log
  shows in one line. Compaction clears the driver's recorded context until its harness reports it again: Claude
  Code headless and Antigravity report it as the compaction ends; Codex and Claude Code in a terminal report it
  with the next turn's end, so a compaction that leaves one of those past the share is found at the turn after. A driver past
  the share that gives up its slot (`SlotNeeded`, `SandboxChanged`) leaves no session to resume. A `wait` held
  open in a turn ends the turn once the driver is past the share (below). Within a turn the harness's own
  auto-compaction is the backstop: Claude Code compacts at 75% of its window (`CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`)
  and Codex at its model's default `model_auto_compact_token_limit`, so one turn that reads a long build's
  output compacts instead of failing on "Prompt is too long". Seen 2026-12-01: three drivers on 200k-token
  models failed that way in one hour while auto-compaction was off.
- **Context-gated post-task compaction.** After a task's delegator accepts and merges it, the driver is compacted
  before its next turn when its reported context fill is at or above the daemon setting `compact_at_context`
  (default 40%; setting 0 compacts after every accepted task). It is below `retire_at_context` so a warm driver
  compacts where a task ends, before it would be forced to at a turn boundary mid-task. Below that threshold the
  warm driver continues uncompacted so the provider's KV cache stays intact across related tasks. When compaction
  is needed and the harness cannot compact, the driver is retired (`CannotCompact`) and the next starts from a
  start pack.
- **Retirement.** A driver is retired between tasks when it has carried `retire_after_tasks` (default 10), when
  it is older than `retire_after_age` (default 4h), or when its warm period ends. Its context is judged only when
  its agent's next turn is decided, as above, so a driver never needed again is not paid to compact.
- **Chief session permanence.** While any project task is active (or an objective is running), the chief's warm
  driver stays open past normal `WarmTooLong`, `TooManyTasks` and `TooOld` thresholds, and LRU slot eviction
  evicts non-chief drivers before the chief. The chief's system guide instructs it to delegate incoming inbox
  processing to a dedicated inbox-processing subagent so updates arrive while its session stays live. Once all
  tasks are idle, the chief's warm period expires normally and closes the session cleanly (`RetireReason::WarmTooLong`).
- **Nothing is lost on retirement.** Anything the agent must keep is written to its memory or its progress note
  before a driver is retired. A warm driver needs no extra turn for this: an idle agent has reported its task,
  and a waiting one wrote its progress note when it called `wait`.
- **Observability.** `BudgetView` derives project-wide and per-role (Chief, Leads, Workers) prompt cache hit
  ratios (`cache_read / all_input`), warm-reused turns vs total turns, and cold vs resumed driver starts directly
  from the event log, shown in the Budget tab of both interfaces and in `x100-bench` reports.

These thresholds are settings with defaults, measured and tuned in M17. They are daemon settings, the same for
every project, along with `compact_at_context`, the stall timeout, the default wait deadline, the minimum repeat,
the start pack's share, the limit on turns that neither report nor wait, and the watchdog's thresholds and window
(`stuck_review_after`, `stuck_queue_after`, `stuck_driver_after`, `stuck_renudge_after`). Changing one is an event in the
daemon's log.

## Handoff

**decided (owner, 2026-11-11)** Handoff between drivers is seamless. When a driver crashes mid-task, a
compatible driver takes over, even from another provider, and carries on from where the work stood.

**proposed** A handoff moves an agent's work from one driver to another. It runs the same way whatever the
reason, except for whether the old driver can help:

| Kind | When |
|---|---|
| Takeover | The old driver cannot help. It failed: its process exited, its stream broke, it reported a provider error it cannot retry, or it was silent for longer than the stall timeout (longer while a command it started is still running). Or the builder replaced it from the agent's view. Or the daemon restarted. |
| Planned | The old driver is healthy but should not go on. Its context is past `retire_at_context` mid-task and compacting cannot bring it under, its task's effort changes and it no longer fits, or the builder disallows its harness or narrows the agent's range below it. |

**proposed** A handoff runs in this order:

1. A planned handoff waits for the current turn to end, then gives the old driver one last turn, with a time
   limit, to bring its progress note up to date and remember what it should. The driver is in Handing off for
   that turn. If the turn fails or runs out of time, the handoff becomes a takeover. A driver whose context is
   past `retire_at_context` gets no last turn: it is retired as its agent's next turn is decided, and the new
   driver starts from the note as it stands and the transcript's tail.
2. The old driver is fenced off. It is marked Ended or Failed and stopped, with the command it was running in
   the foreground. Each driver reaches the daemon's tools at its own address, and the daemon refuses calls from
   any driver that is not the agent's current one, so a driver that is slow to die changes nothing.
3. The worktree is checkpointed as it stands.
4. The router finds a compatible driver as for any start, skipping any that are cooling off, and skipping a
   harness and model whose driver already failed on this task. A driver the builder replaced or a daemon
   restart ended does not count against its harness. If that skip leaves nothing compatible, it is dropped, so
   the limit of three failures below is what holds the attempts.
5. The new driver starts from the start pack, which says why the last one stopped and what was in flight: a
   daemon tool call, which the daemon finishes and whose result is in the pack, or a command, whose outcome is
   unknown.
6. The handoff is an event. The new driver's record names the one it replaced and why, and the agent's
   transcript marks the change.

Throughout, the agent keeps its sandbox and its task, and stays Working unless no compatible driver can be
found, in which case it waits for one. Inbox items stay unhandled until a turn on the new driver completes. Its
workers, messages, jobs and held actions belong to the agent, not to the driver, so they carry on untouched.

**decided (owner, 2026-12-01)** A driver failing never gives work up: nothing about the work failed. After three
failures in a row, with no turn completed between them, the agent is held and its task stays with it, in
progress. A real task (T-214) was reported failed after its drivers failed to start three times, through no
fault of the work, and so this replaced the earlier rule that reported the task failed to its delegator.

**proposed** Drivers are child processes of the daemon and do not outlive it. When the daemon restarts, every
driver the log shows as Starting, Running, Compacting or Handing off is marked Failed, warm ones are Ended, and
every Working agent is taken over as above.

**As built (M9).**

- **Exactly once.** A daemon tool call is admitted before the daemon closes its desk on a driver. A call
  admitted before the close is carried out, and the driver's end is recorded only after its calls are answered.
  A call after the close is refused. So a call in flight when a driver dies takes effect once, and its result is
  in the next driver's start pack.
- **Order at a driver's end.** Close the desk, record the end, stop the process, checkpoint the worktree.
- **Mid-task**, for a planned handoff, means a turn that ended with the task neither reported nor waited on. A
  driver that is unfit between tasks is retired, not handed off.
- **The builder replacing a warm driver** whose agent has an open task makes the agent's next driver a takeover,
  not a wake.
- **The skip** of failed harnesses and models is kept in memory per task and does not survive a restart. An
  agent with no task, such as the chief between the builder's requests, keeps one too, for its next driver
  between tasks, until one of its turns completes: without it, a chief whose cheapest model failed was started on
  the same model again and stopped after three (T-011). A spent account and a blocked harness are not in the skip:
  the router already keeps them out, and they do not count toward the three.
- `agents.replace_driver` is the builder's replacement. Every method in the protocol is now served.
- **Who hears of a failure (T-210).** Every failure reaches someone who can act on it, with the daemon's own
  words, cleared of credential values:
  - *A turn that failed after its driver started* (a crash, a broken stream, a stall, an error): the agent is
    told in the same append as the driver's `Failed`, with `InboxItem::TurnFailed { task, failure, redoing }`.
    `redoing` lists what the failed turn held, which waits for its next turn again, so the next turn says what it
    redoes and that the failed one may have done part of it. A planned handoff's last turn holds nothing and is
    not told; the takeover says it.
  - *A driver that never started* (its worktree could not be made ready, its sandbox could not be placed, its
    harness is not registered or would not start): the agent cannot mend that, so the delegator of its task is
    told at once, with `InboxItem::CouldNotStart { agent, task, failure }`, on the first such failure since a turn
    of the agent's completed. The delegator may wait, comment, or tell its own delegator. The builder's own task
    has no inbox to go to; the list below shows it once the agent is held.
- **Hold.** After three failures in a row the agent is held: no driver starts for it, its task stays with it,
  and the builder's list shows it as "Stuck: drivers failed", with the count, the task and the last failure. It
  is tried again when something new reaches it (word of its own turn failing is not new, or each failure would
  start the next driver), or when its retry job (`ProjectRoutine::RetryDrivers`) fires: the daemon's cool-off
  after the first hold, twice as long each hold after, up to an hour, so a fault that mends by itself or that
  someone mends (WSL interop, a full disk, a broken worktree) does not leave the work stopped. Something new
  calls the job off. A held agent tried again is held again on its next failure, until a turn of its completes.
  The hold and its backoff are kept in memory: after a restart the agent is tried again at once.
- **A prompt too long (T-226).** A model that refuses the prompt as longer than its context window fails as
  `Failure::PromptTooLong`. Its words are Claude Code's "Prompt is too long", Codex's `contextWindowExceeded`
  ("Codex ran out of room in the model's context window") and Gemini's "The input token count (N) exceeds the
  maximum number of tokens allowed (M)" (`x100_drivers::is_prompt_too_long`, checked before any provider
  classification).
  - It holds no usage window and cools nothing off. It counts toward the three failures, and its pair is skipped.
  - The loop keeps the refused model's window and how much of the prompt x100 can shorten (`driver::TooLong`):
    the start pack's volatile half and the turns' input. A model with a larger window comes before every other
    order for the next driver (`Need::wider_than`).
  - A driver whose window is no larger gets at most half of each of those parts, so the same model never gets
    the same prompt again. The system half (role, charter, rules) is the same for every driver.
  - It ends when a turn of the agent's completes. After the third refusal, the agent is held as for any failure.
- **A turn's input is bounded.** A turn's inbox items take at most a quarter of the model's window and at
  most 60,000 characters on any window (`pack::turn_input_within`). They are given in order while they fit, always the first, which is cut if it alone
  is over. The rest stay unhandled in the inbox for the next turn, and the turn says how many wait. A backlog
  given at once had made every driver's prompt too long for its model.
- **Releasing a hold.** `harnesses.release_window`, the builder's alone, ends a usage window's hold that x100
  set wrongly. It appends `WindowReset` as the builder, which leaves the window empty with no reset and no
  limit, as the scheduled reset does, and answers with what the window held and the words it was held on. The
  next report of the account's usage is news and gives the real reading back. A window that holds no work back
  is refused. No agent tool reaches it. The app's needs list does not offer it yet; the terminal's
  `x100 release-window` and the builder's MCP tool `release_window` do.

## Delegation, the inbox and waiting

**decided (owner, 2026-11-11)** Agents act through delegation as well as on a schedule. Work delegated to an
agent makes it act, and the agent that delegated it can wait for the result.

**decided** Delegation goes down the tree: the builder to the chief, the chief to its leads, and a lead or a worker
to its own workers, starting a new one when needed. A report goes back to whoever delegated the task (rule 8 in
`PRODUCT.md`). Leads ask each other for help by message, not by delegation (rule 9).

**decided (owner, 2026-11-14)** The chief and the leads always delegate the work. They plan, route, delegate
and verify, and workers do the work. The owner's word for these workers is "builders"; x100 keeps "builder"
for the person, so the documents and prompts say "workers".

**decided (owner, 2026-11-14)** The chief works through at least one lead and starts no workers itself. In
the owner's words: "lets have the CEO always focus on executive work and push him to delegate out to at least
one lead - e.g. Tech (for a web app/tech project), Marketing, Data (for a data analysis project), etc so that
the CEO can focus on task curation and interfacing with the user". So the chief curates the tasks and talks to
the builder, the leads run the work, and workers do it. Before it hands out any work, the chief forms a lead
named for the work's area with `form_team`: one is enough for a small project. More leads come as the project
grows, through a team change the builder approves, or that the chief applies itself from a
reflection where the project's setting allows it (see
[The chief reshapes the team](#the-chief-reshapes-the-team)). The chief still answers the builder's questions itself,
and it may read the code, run it and use its own harness to look into something it has to decide; in the
owner's words, "he manages tasks but does not execute on them". The chief's own changes reach nothing, by the
rule below.

The daemon enforces it, and the prompts explain it. The chief's `delegate` to anyone but one of its leads is
refused, whether to a new worker or to a worker already on the team, and the refusal says to form a lead for
the area with `form_team`, or names the leads it has and says to ask the builder for another with
`propose_change`. A scheduled job delegates only to the scheduler's own agents, and the chief's are leads. A
team change that folds a lead's workers into the chief, rather than into another lead, is refused, so no
worker ever sits under the chief. The chief can still `message` a worker, as any agent can, but a message
hands over no task.

**decided (owner, 2026-11-14)** Git enforces it, and the prompts only explain it. The reason is what x100 can
restrict for each harness. A terminal harness brings its own tools: Claude Code and Codex both write files
through their edit tools and through any shell command, so a list of tools or a permission hook cannot stop
a write. A read-only worktree in the sandbox would stop it, but then the chief could not run tests, a build
or a dev server to check work. An overlay that throws writes away is not in the bubblewrap 0.6.1 that
Ubuntu 22.04 ships under WSL, and the Docker backend would need one of its own. A rule kept in the sandbox
would also be gone on a daemon with `run_without_sandbox` on. Git covers every harness and both sandbox
backends:

- The chief (the only agent held strictly to delegation-only mode by `branches::hands_out`) works on no task of
  its own: it keeps one slot, `(AgentId, None)`, and its own worktree on `x100/<agent>`, which takes main in at
  each turn. Only a task's branch lands on main, so nothing in the chief's worktree ever does, and the daemon
  never commits it. **Decided by the owner, 2026-12-01**, with landings on main: the settled ref
  (`refs/x100/settled/<agent>`) that once said where the daemon left the chief's branch, and the refusal of a
  report while the chief's worktree held changes of its own, went with the chief's branch as a place work
  passed through.
- A sandbox shows the project's git directory read-only, and what its git writes goes to a private store of
  its worktree's (see [What a sandbox shows of the repository](#what-a-sandbox-shows-of-the-repository)), so a
  sandbox can move only its own worktree's branch.

So nothing the chief writes itself reaches the project, and it can still read, run and start what
it checks. The rule holds against an agent that writes files or commits them, and since 2026-11-28 against
one that moves another agent's branch: a sandbox can move only its own worktree's branch. With
`run_without_sandbox` on a chief could still put a commit on a worker's branch. What git does not enforce at all is that the work is split well:
how many leads the chief forms and how many workers a lead starts is up to their models, guided by their
prompts.
The chief's and leads' guides, the descriptions of `delegate`, `review` and `report`, and the start pack's line
on the working directory say the same, so a model seldom meets a refusal.

**proposed** `delegate` gives a task to one of the agent's children, or starts a new worker to take it. Leads
prefer team permanence: they form a small, durable team of general-purpose workers (such as Backend worker,
Frontend worker and Evaluator) and reuse them via `child` across turns, follow-ups and fixes for continuity,
starting a `new_worker` only for a new enduring role, parallel work or a one-off specialist. A lead's volatile
start-pack context and each turn's input list its existing workers with their current state so warm and fresh
drivers alike reuse them. When a task the delegator holds is one worker's whole job and has no tasks under it,
the delegator hands that task on with `task: { held }` instead of opening a single task under it only to give
it out. The worker reports to the delegator, who reviews it as any other; once accepted and merged, the task is
back with the delegator, which reports it in turn, so a report still goes up one level at a time. The assignee
owns the task until it reports. The delegator then calls `review` to
accept the report or send the task back. There is no cap on internal send-back rounds: when a lead's work is
incomplete or fails checks, the chief keeps sending it back (raising `effort` if needed) until it is done
rather than asking the builder to edit code or accept broken work. Meanwhile the delegator carries on with
other work, or waits for the report.

**decided (owner, 2026-12-01)** Accepting a task lands the assignee's branch for it on main as one squash
commit: see [Landing on main](#landing-on-main). The landing is an action the gate can hold. If it conflicts, the
task goes back to the assignee with the conflict stated. The landing is made ready off to the side and landed as
made, and the project's review setting says which landings the gate holds: see [Review before
merge](#review-before-merge). A task's branch starts from main, and takes main in whenever the task reaches its
agent again.

**decided (owner, 2026-11-12)** A project begins uninitialized. Starting a conversation creates it, with its chief
and with no name, intent or code directory. Until it is set up, a builder's message opens no task: the chief
answers and its turn ends. The chief sets the project up with `set_up_project` (a name, a line on what it is for,
and the brief as it understands it) when it knows enough: at once for a clear brief, later if the builder only
said hello. On a brand-new project the first call records the name and intent, makes the code directory, and opens
the builder's task with the files the builder attached. On a project imported from an existing folder (`code_dir`
already set at creation), `brief` is optional: omitting it records the name and intent without opening a setup
task when the builder only imported the repository and has not requested immediate work yet. A later call only
changes the name or intent.

**decided (the chief, at the builder's request, 2026-11-28; the marker removed at the builder's request the same
day)** Initialization is a separate step from naming, and every project log is held to it.
`ProjectEvent::ProjectInitialized` is the chief's `initialize_project`. It is admitted only once the project has a
name and intent and, for an import, its BRD, PRD and ADD each hold a specification: an item of the document,
written by `write_spec` or `upsert_spec`. An import is a folder that held something before x100 opened it, a file
other than `.git` and `.x100` or a commit. `Git::prepare_holding` asks before it adds or commits anything and
`Opened.held` records the answer, so a project created on an empty folder is a new project like one with no folder.
A second `ProjectInitialized` is not admitted, and the tool answers a second call with "The project is already
initialized." and records nothing. Until the project is initialized, `AgentAdded` and a `TeamChanged` with a
`Join` step are not admitted, so no path adds a lead or a worker; the tools (`form_team`, `create_worker`,
`delegate` to a new worker, `propose_change` adding a lead) refuse first, and name what is missing. The first
`set_up_project` of a project that is not an import records `ProjectInitialized` in the same append as the naming,
so a new project needs no second call; a later call, a rename, records none. These are rules of admission, not of
the fold, so a log written before them, with a team and no `ProjectInitialized`, opens with its team, and that
team keeps taking turns, delegating to the workers it has and reporting. `Project::is_initialized` is
`initialized.is_some()`, so such a project reads as not initialized until its chief calls `initialize_project`.
Clients show the state from the folded project. Nothing else would bring such a project up, so when the daemon
attaches one that has a team and is not initialized, it wakes the chief with a note to call `initialize_project`
(a wake job scheduled and fired in one append, `tools::setup::remind_to_initialize`), unless such a note still
waits in its inbox. The builder's list of what needs them shows the project as `Stuck::NotInitialized` for the
chief, worked out from the fold, until it is initialized.

**proposed** The builder's task is titled in the builder's own words, never the chief's. When the project is set
up, the title comes from the longest of the builder's messages so far, so a greeting or a short answer does not
name it. When a message opens a task, the title comes from that message. A title is the first line with text,
cut on a word boundary to 60 characters with an ellipsis, with no closing full stop and a capital first letter.
The task's ask is the chief's brief, or the message itself.

**proposed** A chief that began in its scratch directory cannot move, so setting the project up ends its turn and
retires that driver, and the task starts a new one in the worktree, whose start pack carries the chat so far. A
project started on an existing folder has its code directory from the start.

**decided (owner, 2026-11-17)** A builder's message opens no task by itself. The chief decides, for each one,
whether it is answered in the chat, joins work under way, or opens new work; only new work makes a task.

**decided (owner, 2026-11-28)** The reminders and the notice stay; a message that asks nothing ("No reply
needed") never counts as unanswered; at the limit the daemon only tells the builder, and never opens a task.
**proposed (the coordinator's default of 2026-11-17, as built)** A builder's message cannot be
dropped. It is handled once the chief, after a turn has given it the message, replies in the chat (a `message`
to the builder, a question included), reports on the builder's work, or opens or takes up work: raises a task,
delegates one, or takes one up with `start_task`. A chief that holds a task has taken the message into that
work, whose report answers it. When a turn of the chief's that was given builder messages ends with any of them
not handled and no task held, the daemon puts an `Unanswered` item in its inbox, which names the messages and
counts the turns, and wakes it with words that say what handles them. The count rides on the item, as a task's
nudge does, and has the same limit: when the turns without progress reach it, the chat shows the builder a
notice from the daemon that the chief ended its turns without answering, and nothing more is sent. The fold
keeps, on each builder's message, whether the chief has read it and handled it since (`MessageRecord.answer`,
derived, never stored). A message that says it needs no reply ("No reply needed", "no need to reply", "no answer
needed" and the like, read without regard to case or line breaks, `x100_core::message::asks_nothing`) is handled
by being read. Only messages the ending turn was given are judged, so a message in a log an earlier
build wrote is never brought up, and one that arrives during a turn waits for the turn it is given to: an
answer the chief gave before reading it does not count. A task the daemon opens for the builder, as each round
of the objective has, is not the chief's answer. With an objective set the chief holds a round's task nearly
always, so a message it reads then joins that work; a reminder the chief earns as a round ends waits, like any
item, until the round is scored and the next one opens.

**proposed** The builder delegates to the chief. The builder's tasks are the ones the chief holds with the builder
as delegator: the first, opened by `set_up_project`; each piece of new work the chief raises at the top of the
tree and takes up with `start_task`; a follow-up it raises under finished work and takes up the same way; and
Reflect now's reflection task. Between them the chief may hold none. The builder has no review step. A task the
builder delegated is accepted when the chief reports it, the report appears in the chat, and the chief's branch is
merged into the project's main branch, which the gate can hold.

**proposed** Everything that can make an agent act reaches it through its **inbox**: a task delegated to it, a
message, a report on a task it delegated, a reply from the builder, a decision on one of its held actions, a job
firing. An agent with unhandled items and no running driver gets one. Items are given to a driver between turns,
never mid-turn. An item counts as handled only when the turn it was given in completes, so if the driver fails
first, the item goes to the next driver.

**proposed** (2026-11-20) A turn is given its items in the order they arrived in the log, and so is the turn
that takes over from a driver that ended. The fold records where in the log each item was delivered, and the
orchestrator reads the order from the state it decides on. Before this it kept the order in a map of its own,
filled as it read the log, which could be behind the state: an item it had not read yet went first, so a chief
given a round's task and a reflection together could take up the reflection as if it were the round.

**decided (the owner, 2026-12-01)** An agent waits on its inbox. `wait` says "my part is done for now": it
takes the agent's progress note and an optional deadline, and names nothing it waits for. Anything that reaches
the inbox ends the wait and wakes the agent: a report on any task it delegated, a reply or any other message, a
comment, the decision on a held action, a job that wakes it, the end of a merge it accepted (as the decision,
the finished call or the merge that did not land), and anything else. Each of those reaches the inbox by itself,
so a wait on one of them would only have hidden the others: the owner saw a chief wait on one task while news
of its other work and the builder's messages came in. Every client words a wait as "Waiting on inbox", with its
deadline. An agent holds one wait at a time: a `wait` while it waits resumes that wait, and a `wait` while
something waits in its inbox opens none, since there is nothing to wait for, and what is there comes at once.
`Wait::ended_by` is the one rule, and `settle` applies it to every append, so the wait ends in the append that
delivers. A wait with no deadline gets the default one, which is a setting. The deadline is a job. When it
fires, the agent is woken and told the wait ran out (`InboxItem::WaitEnded`); a wait that something ended needs
no item of its own. On attach, a wait an earlier build left open behind an arrival, or past its deadline, is
closed (`settle::reconcile`).

A waiting agent has no running driver. Its driver is Warm and spends nothing. If the wait outlasts the warm
period, the driver retires, and when the agent wakes it gets a new driver from its start pack.

**decided (the builder, 2026-11-28, PRD-78)** `wait` blocks inside the turn and returns what reaches the
agent's inbox, so the agent carries on in the same session. A comment from the agent's supervisor or the
builder that arrives while it is busy reaches it on its next tool result, as a steer to act on now. A stop ends
the turn.

**proposed (2026-11-28)** How: on a harness that keeps one of the daemon's tool calls open
(`Support::holds_calls`: Claude Code and Codex, headless and in a terminal), the agent keeps its session across
its waits. The desk records a `wait` as above and then holds the call open (`desk/hold.rs`), following the log
with no lock held, until something reaches the agent's inbox or `x100_orch::WAIT_HOLD` (four minutes) passes.
What arrived answers the call, in the words a turn's input uses, as `arrived`. It is given to the running turn
with `DriverEvent::ItemsGiven` (`via: wait`), so the inbox hands it out once, the turn handles it when it ends, and a turn that
fails or is stopped gives it back, as a turn's start items are. At the hold's end the answer says nothing came
yet, and a `wait` called again resumes the open wait instead of opening another. After 30 minutes held with
nothing (`desk::hold::IDLE_LIMIT`) the answer tells the agent to end its turn, which ends with its wait open as
above. A held turn can grow for that long, so a hold also ends, before anything more is given to it, once the
driver's reported context is past `retire_at_context`: the answer tells the agent to end its turn with its wait
open, and whatever reaches its inbox brings the next turn, before which the driver compacts or is replaced. The hold is four minutes because Claude Code ends a call after 60 s unless `MCP_TOOL_TIMEOUT` says
otherwise and Codex's `exec` gives its model a running cell after about 31 s (both measured on the fake provider,
2026-11-28, by the `#[ignore]`d `how_long_*_keeps_a_tool_call_open` tests). So the drivers set
`MCP_TOOL_TIMEOUT` and `tool_timeout_sec` to ten minutes, and the guide asks a model whose tools run inside
`exec` to start a `wait` with `// @exec: {"yield_time_ms": 300000}`. Claude Code 2.1.332 in a terminal also
moves a call still open after about two minutes (114 s measured, in `x100-app`'s `real_e2e`) into the
background, tells the model to keep working, and brings the answer in later outside any turn the daemon gave: a
chief whose held `wait` was moved went on to report with its lead's work still open. So both Claude Code drivers
also set `CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS=0`, which turns that timer off, and
`CLAUDE_CODE_DISABLE_MCP_TASK_BACKGROUND=1`, which turns off moving a call aside when a message arrives (read
in its code, not measured); `HELD` in `crates/x100-drivers/src/claude/mod.rs` lists them. Four minutes is also inside the providers'
five-minute prompt cache and the warm period, so a `wait` called again reads its context from the cache, and far
inside the stall limit while a tool runs. The hold answers early when its driver's desk is closed or its turn is
over. A daemon that stops drops the open call; the wait stays recorded, and the next item starts a turn as
above. With turns run one at a time (`serial`, on the fake clock) nothing is held, since a held call would keep
every other turn from starting. A turn that waited is one without progress again once its wait was answered
inside it: what came was given to the turn, so nothing is left in the inbox to bring the next one, and a model
that read it and ended its turn without a report or another `wait` has left its task. It is nudged like any
such turn (`turns::unfinished`); counting it as waiting left a lead idle for ever with its worker's report read
and its task open (tsk_01M8JJVSTY92NFNZE6SKAFR9BD, `x100d/tests/done_on_main.rs`).

**proposed (2026-11-28)** While an agent is busy on such a harness, a comment on its task from its
supervisor or the builder rides on its next tool result, after the line "STEER (act on this now):", and is
given to the turn the same way (`via: steer`). Each item given inside a turn has its kind in its `Delivered`,
as a turn's first items do, so a count of turns started and one of items handled inside a turn read the same
events. It goes to the inbox first, so it is not lost if no tool result comes. A
supervisor's `comment` with `stop` (only the assignee's supervisor may set it) and the builder's
`agents.interrupt_turn` stop the running turn (`DriverEvent::TurnInterrupted`): what it was given goes back to
the inbox, the driver stays warm, and the comment, marked `stop` on its record so no held call takes it, starts
the next turn. A driver restarts only for what `RetireReason` names; waiting inside the turn removes the turn
ends and starts, the warm period's job scheduled and called off, and the branch refresh at each start that every
inbox item used to bring.

**proposed** An agent never sits on a task with nothing to wait for. A turn that ends with the task neither
reported nor waited on is followed by another, which asks the agent to carry on, wait or report. After a set
number of such turns in a row, the task is reported failed, carrying a clipped snippet of the agent's last
non-empty output so its delegator can see why it stalled (such as a missing host tool or sandbox error). A turn that opened a wait has waited, even if what
it waited for came before the turn ended and closed the wait (2026-11-18).

**decided (owner, 2026-11-28)** A wait on something that has already happened is over at once, its answer saying
what happened. **proposed** As built: a wait on a merge that ended before the call (R7, round 4), on the report of
a task that has reported (in review, promoting or done), on a reply that has come, on a decision made, or on a job
that has fired is opened and closed in the same append, so its turn has waited and is no turn without progress.
Its answer says what came of it: the merge's commit or why it went back; the report's outcome, reason and
summary; the reply's id and words; the decision, as approved, denied, approved and carried out, or approved and
failed; or that the job fired. Its agent gets an item saying the wait is over, so it has a turn to carry on in. A
wait on what can no longer happen (a job cancelled) is still refused, as one that nothing would end.

**proposed** Agents act on the organisation through tools the daemon serves to each driver over MCP. Each tool
acts on one of the [API resources](#api-resources):

| Acts on | All workers (incl. non-managers) | Managers (Chief, Leads, `manager: true`) | Chief only |
|---|---|---|---|
| `/projects/` | `set_preview` | `update_project_settings` (Tier 1: name, intent, preview) | `set_up_project`, `initialize_project` |
| `/tasks/` | `update_task`, `report`, `comment`, `search_tasks`, `read_task` | `raise_task`, `discard_task`, `delegate`, `review` (`Accept`, `SendBack`, `Discard`) | `start_task` |
| `/messages/` | | | `message` (Chief <-> Builder only; worker DMs disallowed) |
| Waits & jobs | `wait`, `schedule` (Wake self), `cancel_job` | `schedule` (Wake/Delegate children) | |
| `/specs/` | `read_spec`, `list_spec_docs`, `read_spec_doc` | | `write_spec`, `write_spec_doc`, `delete_spec_doc`, `upsert_spec`, `delete_spec`, `reorder_specs` |
| `/codebases/` | `list_codebases` | `add_codebase` | |
| `/environments/` | `list_environments` | `upsert_environment` | |
| `/evidence/` & `/files/` | `read_file` (**proposed (Tech, 2026-11-29)**), `add_file`, `record_evidence`, `add_evidence` | | |
| `/vault/` | `list_secrets` (placeholder refs only) | | |
| Sandbox | `start_process`, `stop_process`, `request_access` | | |
| `/memories/` & `/skills/` | `remember`, `read_note`, `search_notes`, `search_log`, `read_transcript` (its own), `load_skill`, `scratch_write`, `scratch_update`, `scratch_prune`, `read_memories` (its own, a manager's direct reports', the chief's anyone's) | `promote`, `scratch_prune` of a direct report's | `read_log`, `propose_change` |
| `/workers/` | | `create_worker` | `form_team`, `set_effort`, `set_budget` |
| `/integrations/` | | | `list_integrations`, `link_project`, `deploy` |

**proposed (Tech, 2026-11-29, cmt_01M8M13C46TJRP3QJFE7VKKSZT)** `read_file { file }` reads one of the project's
files by its id, as an item or the start pack names it, so an agent given the builder's attachment or a
screenshot can look at it. A text file comes back as its text, at most 256 KiB, after a line naming it
(`name (fil_…), media type, size`); a PNG, JPEG, GIF or WebP image comes back as the image, at most 5 MiB, the
providers' own limit on one image, as an MCP image block after that line. Any other kind, or a larger file, is
refused, saying which limit, and so is an id that is no file of the project's: the record is looked up in the
caller's project and the bytes in its store. It only reads, so the gate rules it as `read_spec` (`tool.recall`).
The fake harness and Antigravity's ACP get the text alone. The builder or the chief may change any of it.

`update_task` carries the progress note and, where the worker can say, the share of the task that is done. No agent messages another, the chief included: `message` reaches the builder alone (its schema offers no other recipient, and a call naming an agent is refused), only the chief calls it, and agents coordinate through `comment` on task or specification threads (an `@mention` wakes the agent named), `delegate` and `review`. `Recipient::Agent` stays in the stored call so that logs holding a refused attempt still read. Non-manager workers are refused `create_worker`, `raise_task`, `delegate`, `review`, `update_project_settings`, `add_codebase`, `upsert_environment`, and `schedule(Delegate)`, though their driving coding agent may still use internal subagents inside its sandbox. Every tool call is an event and an `Action`, an entry in `/actions/`, which is where the gate sits.

**proposed** `form_team` names the leads, each with a role, a charter, an effort range and a budget. A lead it
names is Planned until work reaches it. The first team needs no approval. Any later change to the team (adding a
lead, folding one into another, promoting a worker, retiring one, rewriting a charter) carries the telemetry and
the signals that prompted it, and is a held action whatever the "Ask me about" level, unless the project lets
the chief reshape its team and the change comes from a reflection (R3, see
[The chief reshapes the team](#the-chief-reshapes-the-team)).

## The task tree and threads

**decided (owner, 2026-11-14 and 2026-11-17)** Tasks are a tree the chief organises: epics, such as product
surfaces, made of stories, each a flow. Every task is tied to the project's specs, directly or through a task
above it. Small steps of an agent's own work are progress on its task, and a short answer to the builder is
no task. Every task has a thread holding its comments and all the evidence agents produce for it, and a
comment on a task at any level, or on a file, steers the agent that owns it. The how below is **proposed**.

**Events.** `Task` carries `parent`, `serves` (the primary `SpecPart`) and `also_serves` (additional `SpecPart`
entries, defaulting to empty for logs written by earlier builds). A `SpecPart` names `spec` (BRD, PRD or ADD), an
optional `section` (a Markdown heading), and an optional `item` (a specific numbered, lettered or bulleted line
item, matched by its stable code such as `BRD-1` or by its text, defaulting to `None`). `TaskEvent::SpecLinksSet`
updates a task's spec links after it opens via `update_task`. `parent` and `serves` default to `None`, which is
what a task an earlier build stored means: tasks were a flat list, so every one is a root naming no spec, and the
fold shows them as they were. A comment is `ProjectEvent::Commented(Comment)`: an id, its target (a task id
`tsk_...`, a file id `fil_...`, or a spec item `spec:<brd|prd|add>:<item>`), its author (the builder or an agent),
its text, and the comment it answers in the same thread, if any. The fold refuses a task under a task not in the
log and a reply to a comment not in its thread; it refuses nothing an earlier build wrote. `ProjectJob::Delegate`
gains `parent`, the task each firing goes under. The inbox gains `Comment` and `Raised`.

**The tree.** A parent is set when a task opens and never moves, and is opened before its children, so the
tree has no cycles. Depth names the level: an epic at the top, a story under it, a task below; only the names
are fixed. Any task at any level may link to one or more specific spec line items or sections across the BRD,
PRD and ADD via `spec_links` (or `serves` for one link) on `raise_task`, `delegate` and `update_task`, and agents
inspect the living project specs with `read_spec`. The chief updates Markdown with `write_spec`. The builder can revise individual specifications. Leads propose new
specs or updates per their function via `message` or `report`. Who may put a task where:

| Opening | Rule, enforced by the daemon |
|---|---|
| At the top | The chief names at least one section or line item of a written spec. The builder may create a task from a title alone. The first task, opened by `set_up_project` when a brief is given before any spec, names the BRD whole: the chief writes the project BRD first. Reflection's task names none: it is about the team, not the product. Nor does a round's task of the objective, which serves the builder's objective rather than a part of a spec. |
| `delegate` | The new task goes under a task the delegator holds, or a planned one under it; left out, under the one task it holds. May attach `spec_links` to tie a story or worker task directly to specific PRD, ADD or BRD line items. A raised task is delegated only by whoever holds the task above it, and one at the top only by the chief, with `start_task`. A task the delegator holds with no tasks under it is handed on whole (`task: { held }`), opening nothing: only by the agent that holds it, only to one of its own agents, and never a task with parts or a reflection. |
| `set_task_size` | Chief and leads (`tool.routine`). Changes the size of a task the caller delegated, or raised and has not handed out, with a nonempty `why` that the timeline shows; refused for anyone else and for a number outside 1 to 5. See "Task size". |
| `search_tasks` | Read-only (`tool.recall`), offered to every agent. Finds tasks in any state, discarded included, by the Tasks tab's filter (see [The roadmap](#the-roadmap), "Filtering"): `query` (every word, ignoring case, in the number, id, title, ask, comments or linked spec codes and text), `status` (any of `new_idea`, `queued`, `in_progress`, `assigned`, `in_review`, `promoting`, `done`, `discarded`, the shown status of "Task" under [State machines](#state-machines-to-make-explicit-and-verify), so `in_progress` is a task someone is on now and `assigned` one nobody is), `assignee` (agent ids or roles), `parent` (a task id or `T-` number), `under` (any task above), `spec` (a first-class spec id or code, or a heading or line item a task links to), `priority`, `size`, `level`, `opened_after` and `opened_before`, combined, with `limit` (twenty by default, at most 100). Returns the matches in opening order with their stable roadmap numbers, and the total. The numbers are the roadmap's whatever the filter. The MCP `tasks` tool takes the same filter and reuses the same matching in `x100_core::task_search`. |
| `read_task` | Read-only (`tool.recall`), offered to every agent. Reads one task by id or `T-` number: its ask, status, requestor and owner, progress, parent and subtasks, linked specs, attachments, merge and whole thread, as the fold holds them. The MCP `task` tool reads the same record. |
| `discard_task` | A manager closes a planned task with a nonempty reason. The chief can discard anywhere. Other managers can discard in a branch they hold or where they hand out the task. Planned descendants are discarded in the same append. A descendant that was taken up prevents discard. Each task retains its record, comments and reason. |
| `raise_task` | Chief and leads only (workers are not offered `raise_task` and calls from workers are refused, directing steps to `update_task` and bugs or follow-ups to their lead). Under any existing task, or at the top for the chief with spec links. May attach `spec_links` (and `serves`) at any level. Whoever holds the task above it, or the chief, gets `Raised` in its inbox. |
| `start_task` | The chief takes up a planned task at the top, a follow-up under finished work, or a failed builder task left in `InReview`, as the builder's. Under live work the holder delegates it instead. A failed builder task in `InReview` can also be reported directly with `report`, which resumes it into `InProgress` before submitting the new report. |
| A scheduled delegation | Under the task the scheduler held when it scheduled the job. |

**Task size (PRD-115).** A task has an optional `size`, a `Size` from 1 to 5 (`x100_core::size`), which cannot
be made, read or stored outside that range: it deserialises from a whole number and refuses the rest with the
scale in the message. The five meanings are one table in that module, from which both the array of meanings and
the one-line text `size::guidance()` are made; the descriptions of `raise_task`, `delegate` and `set_task_size`, the
`size` property's schema, the `set_task_size` parameter of the builder's MCP, the sizing paragraph of the chief's
and leads' start packs and every refusal quote it. It is set the way priority is, by an event after the task opens:
`TaskEvent::SizeSet { size, why }`, with the event's actor saying who. `raise_task` and `delegate` take an optional
`size` and append `SizeSet` with the reason "set when raised" or "set when delegated"; a task handed on with
`task: { held }` keeps the size its own delegator gave it, and a `size` in that call is refused. Later changes are
`set_task_size { task, size, why }` for managers (`tool.routine`, offered to the chief and leads) and the
builder's `tasks.set_size` (MCP `set_task_size`); both ask `ProjectState::size_authority`: the builder may change
any open task, an agent only a task it delegated, or handed on, or, for a planned task nobody holds, one it raised
or holds the work above, and never the task's own assignee. A task that is Done or Discarded keeps its size. The
fold keeps `TaskRecord::size` and every change in `sizes`, and each change is one `Said::Size` entry in the task's
thread, which is what the timeline of PRD-93 shows: "changed the size from 3 (Medium) to 4 (Complex): why". The
roadmap row carries `priority` and `size` and `Row::marks()` joins them for a list ("urgent, S3"), which the start
pack's lists, MCP `tasks` and `task` print and the badges of the app and the terminal are built from. Beside what
happened, `TaskRecord::outcome()` and `ProjectState::outcomes()` give each task's current and first size, the turns
its drivers took on it (counted when a work turn starts for it), the send-backs, and the time from opening to its
last becoming Done: read-only, derived from the log, never stored, and read by nothing yet. `SizeSet` is a new
event shape, so the stored-log fixtures were regenerated from this build and no migration is needed.

What is left to judgement, guided by the prompts: how big a story or a task is (never a step), whether a
builder's message joins work under way or is new work, and which spec line items a task serves. A section is
matched by its heading's words, and a line item is matched by its stable code (such as `BRD-1`, `PRD-2`, `ADD-4`)
or its text (so rewording an item while keeping its code preserves every link). A revision that drops a section
or line item leaves the task naming a part the spec no longer has, which `SpecPart::found_in` tells, and the
task stays where it is.

**Threads.** A task's thread holds, in log order, its comments, the recordings made for it (a `FileAdded` whose
`evidence` names the task) and the reports on it. Evidence shares its thread with its task: posting a comment on
an evidence file redirects to the task's thread, and clicking evidence in Files opens that task's thread. A
non-evidence file's thread holds comments only. Each spec item (`Target::SpecItem`) has its own comment thread in
`SpecRecord.threads`, keyed by stable item code when present (otherwise `"{section} > {clipped}"`), preserved
across spec revisions. When the builder removes a file, its recording leaves its task's thread, and with it every
count above it and the start pack, and a non-evidence file's thread goes with the file. The thread keeps no mark
of the removal: the log holds the removal, and the Log shows it. A report already made still names the recordings
it had; its reviewer is told how many of them were removed since. A comment on a file removed before its owner
reads it says so, and asks nothing of it. A link to a section of a spec is kept as the task named it, and when a
later revision drops or renames that heading, the start pack says the section is gone.

**Routing (Rules 1, 5, 6).** New comments are allowed only on tasks (`Target::Task`) and specifications (`Target::Spec`, `Target::SpecItem`); standalone file comments (`Target::File`) are refused (evidence files redirect to their task's thread, while legacy `Target::File` comments remain foldable from stored logs). A comment fans out alerts in the same append (excluding the author, deduplicated) to: (a) the task's assignee when someone else comments, (b) the task's supervisor/delegator when the assignee comments on their own task, (c) the chief on any specification comment, and (d) any live worker explicitly listed in `mentions` or `@mentioned` in the comment body (`@Role` or `@agt_...`). A retired target owner falls back up the hierarchy. Comment alerts never force acknowledgment-only replies, preventing ping-pong loops. A comment on finished work reopens nothing: it reaches the owner, which answers, and a change it asks for is raised as new work under the finished task. The chief remains delegate-only (`branches::hands_out` enforced for Chief only); non-chief managers are encouraged to delegate in prompts without a hard block on editing code.

**Roll-up.** `ProjectState::rollup` gives each task's phase over its branch: Active while anything in it is in
progress, in review or promoting, Planned while nothing is and something is a new idea, Done once all of it is,
with the count of tasks under it, how many of those are finished (`finished_below`, their work closed whatever
its outcome), how many of the finished ones failed (`failed_below`: closed with a failed report its delegator
accepted), and the recordings under it. A failed task is finished, so its branch can be done, but it is not
work done: the roadmap says "2 of 6 done, 1 failed". (R6b, 2026-11-18. Before it the count was `done_below`
and counted a failed task as done.)

### Tasks over time

**Throughput over time (PRD-119, ADD-38; proposed).** `x100_core::task_history::throughput` reads the tasks'
history from the log as it stands, with each event's time, and stores nothing, so no event changes shape and
there is no migration. It is the same replay as the Tasks view's chart (`task_history::series`): `throughput`
applies each event to a `ProjectState`, so the task machine (`task::next`) decides when an event finishes a task
rather than an assignment handed on inside it, and a log the project's fold refuses is `rejected`, as for
`tasks.series`. For each task record an event changes it notes a step: opened at every opening (reflections
included); done at the first `Merged` that leaves the task Done, once per task; a reflection closed at a `Closed`
that leaves it Done with no merge before it; discarded at each change that leaves it Discarded. Steps are kept
for the bucket being filled and counted at its end for the tasks the shared `TaskFilter` passes there, through
the same `Matcher` and task numbering as `tasks.series` and `search_tasks`, so a filter by status, assignee,
parent, subtree, spec, priority, size, level or words counts the flows of the tasks it passes at each bucket's
end. A filter that names a task or an agent the project does not have yet passes nothing until it does. Buckets
are an hour or a day and start on the hour or at midnight UTC (the epoch's millisecond count is whole days), from
`from` widened down to its bucket's start to `to` (not included) widened up to a bucket's end; `from` left out is
the log's first event, `to` left out is the daemon's clock. Each row is `{start, opened, done, discarded,
reflections_closed, open_at_end}`, `open_at_end` being the open tasks the filter passes at the bucket's end, and
the totals add the counts up with `open_at_start` and `open_at_end`. A range that ends before it starts, or of
more than `MAX_ROWS` (10,000) buckets, is `invalid_params`. The daemon answers `tasks.throughput` by replaying
the project's log through the shared log pager off the runtime, on every call: a log of 120,000 events is read
whole each time, which is fine for a query the builder asks now and then; a view that polls it would want the
counts kept with the project's state. `x100_client::throughput` words the answer for the CLI (`x100 tasks
throughput`, `records`, tab-separated) and MCP (`task_throughput`, `table`), and `parse_time` and `label` read
and write the UTC days and hours both take, so the clients cannot count differently. Checked by the module's
tests on exact times, a filter test and the Fernleaf log, and by `x100-mcp`'s round trip through a real daemon on
the fake clock, which compares the request, the MCP tool and the CLI.

### The roadmap

**decided (owner, 2026-11-17)** The Tasks tab, in the app and the terminal interface, is a living roadmap: it
opens on what is being worked on now and what is planned next; finished work is out of sight behind a status
filter, and a finished branch stays in sight while something under it is open; any branch
collapses and opens; any task opens to its thread, where the builder reads the comments and the evidence in
order and leaves a comment. A file in Files shows its comments too, and a recording's card shows its first
frame at once. The how below is as built in R6b (2026-11-18), **decided (owner, 2026-11-28)**.

**Discarded tasks.** The fold records `TaskEvent::Discarded { reason }` for each planned task
closed by the call. The roadmap skips these tasks and excludes them from roll-ups. Their
opening records still determine T-numbers. The Log names the reason, and task links still open
their threads. The discard event only adds a variant. Logs from earlier builds replay directly.
A task discarded at review (`Reviewed(Discard)`) is not skipped: its row shows Discarded, folded with finished
work, and roll-ups leave it out of "N of M done".

**What shows.** `x100-client::roadmap` works the rows out from the fold and the builder's `Folding` alone, so
both interfaces show the same ones. A task is finished when its whole branch is (`rollup(..).phase` is Done),
and only then is it folded away:

| A task that is | Its status in the tab | While finished work is folded |
|---|---|---|
| A new idea | New idea | shown: planned |
| Waiting in its worker's queue | Queued | shown: planned |
| In progress, and its assignee is on it or work under it is in progress | In progress | shown |
| In progress, and nobody is on it now | Assigned, waiting, in a muted colour | shown |
| In review or promoting | In review, Promoting | shown |
| In progress under a stop of the builder's (R8) | Stopped, with Start again where the stop is its own | shown, and it needs the builder |
| Reported as not done, waiting for its delegator | Failed, in review | shown |
| Done, with everything under it finished | Done | folded |
| Closed with a failed report its delegator accepted | Failed | folded; the roll-up counts it as failed |
| Its report discarded at review | Discarded | folded; the roll-up leaves it out |
| Done, with a follow-up or other open work under it | Done | shown, with that work under it |
| Waiting for the builder: a held action, a held merge, a question, a stop, a task given up | as its status, with "Needs you" | as its status says |
| A reflection (R2) or a round's task (R1) | as its status | like any other task: at the top while it runs, folded once it is finished. Its thread is where the builder steers it |
| From a log an earlier build wrote | as its status | at the top of the tree, naming no spec, as R6a folds it |

What waits for the builder is placed on a task by `roadmap::waits_on`: a merge, a task given up or stopped is
on that task; a held action, a stuck agent or a stopped agent on the task its agent holds now; the chief's
question on the chief's task. A budget reached, a pause and a blocked harness are on no task. The count of
finished tasks covers every task whose branch is finished, shown or not. Siblings keep the order they were
opened in, so a task never moves as it changes status, and opening the finished work shows it in place, not
in a list of its own.

**Filtering.** **decided (owner, 2026-12-01)** One filter, `x100_core::task_search::TaskFilter`, says which
tasks show in both interfaces, in the agents' `search_tasks` and in the builder's MCP `tasks`, and one matcher
(`task_search::Matcher`, built once per filter with the tasks and agents it names looked up) reads it, so the same
filter means the same tasks everywhere. Its fields: free text (`query`: every word, ignoring case, in the number,
id, title, ask, comments, or linked spec codes and text), `status` (any of the shown statuses), `assignee` (agent ids
or roles), `parent`, `under` (any task above), `spec`, `priority`, `size`, `level` and `opened_after` /
`opened_before`. A field that takes a list also reads one value alone, as a model or an MCP client often writes it.
The statuses a control offers are `task_search::ALL`, and the ones the tab opens with `task_search::OPEN`, so a
status renamed in the fold is renamed in every control. `Roadmap::read` draws the tasks the filter passes, each
with the tasks above it for context (`Row::context`), in tree order. `x100_client::task_view` gives each field its
control for both interfaces: the choices the project offers, the table column whose header holds it (Task holds
level, priority, size, under, spec and opened; Workers the assignee; Status the status), and a pill's words. The
app's Tasks tab has a row above the view that stays put: search on the left and the form factor (Table, Timeline,
Chart) on the right, and in Timeline and Chart the filter icon and the pills. The terminal interface's `f` toggles
between the open statuses and every status.

**Timeline and chart.** `x100_client::timeline::lay_out` lays the tasks the filter passes out in one lane per
assignee (the tasks nobody holds last), each task under the tasks above it, a heading shown once for the run of
tasks under it. A lane runs in the order the work does: finished work, then what runs, then the queue (urgent
first, then the longest queued), then what is only planned. A task's bar runs from when its work started to when
it finished, or to now; one not started takes a slot after now in that order. The times are the log's: the
daemon's `tasks.times` replays the project's log and gives each task when it was opened, first started, last
reported and finished, with the daemon's time as now. The chart is `tasks.series`: the daemon replays the log
(`x100_core::task_history::series`) and, at each bucket's end, counts the tasks the view's filter passes then by
the status each had then, In progress split from Assigned as the fold splits them. The bucket follows the range:
an hour for 24 hours, six hours for 7 days, a day for 30 days, and for all of a project's life the smallest of a
minute up to thirty days that keeps it to sixty bars. Nothing of either is stored: the events carry their times,
and the replay is read a page at a time on a blocking thread. MCP `tasks_over_time` reads the same series.

**Folding and collapsing.** `Folding` is the builder's view: the filter, and the branches collapsed. It is held by the interface, per project, for as long as it runs: the app's Tasks tab of each
project keeps it while the window is open, and the terminal interface keeps one per project for the run.
Nothing of it is in the log or the daemon: it is how one window looks at the project, not what the project
is, and a window opened later opens on what is in progress and planned (`TaskFilter::open`), every branch open,
which is what the owner asked the tab to open on. The form factor and the timeline's folded lanes are kept the same
way. A collapsed branch keeps its row, its roll-up and "N below need you" when
something under it waits for the builder; a task with nothing under it has nothing to collapse.

**The thread.** `roadmap::Thread` is a task's or a file's thread as both interfaces show it: a task's opens with
its ask, by whoever raised it, then its comments, recordings and reports in the order the log made them; a
file's holds its comments. A comment shows the first line of the comment it answers. In the app the thread
opens in a panel beside the tree, so the tree stays in view and another click opens another task; the tree
then puts what is under each task in its second line, for room. The panel is a GPUI `list`, which lays out
only the entries in view and opens on the newest, as the chat does; the builder's comments are on the right in
the chat's colour for the builder, an agent's on the left under its face. In the terminal interface the thread
takes the tab's place until Esc. The box under it posts `comments.post` with no reply-to, and says who the
comment reaches; on finished work it says the comment reopens nothing and that a change it asks for is raised
as new work under it, which is R6a's rule. A recording in a task's thread shares that task's thread directly,
so comments about the recording live alongside it without opening a second thread.

**Files.** Each card says how many comments its thread has, and opens that thread beside the cards (the task's
shared thread for evidence recordings, or the file's own thread for non-evidence files), with the same panel.

**Specs.** The Specs tab lists each spec's numbered, lettered and bulleted items under the rendered Markdown, with
comment counts and linked task codes. Clicking an item (or pressing Enter / `c` in the terminal interface) opens
its thread beside the spec, routing comments to the chief.

Whole-document `write_spec` updates first-class records by document and requirement code. It preserves the
chief's document title and description and item titles, subcategories and individual approval status. A derived
`SpecItemRecord.body_curated` flag is set by `SpecificationWritten` and is false for Markdown-generated items.
Only generated bodies follow whole-document rewrites; individual writes keep ownership of their full body.
A whole-document rewrite also drops a generated item it leaves out, unless someone wrote it individually, a thread is on it,
or a task links it by id: those stay, and `delete_spec` removes them. The rewrite keeps the ids and threads of the items it still
says, and a code it names again comes back once.
Task spec references (`raise_task`, `delegate`, `update_task` `spec_ids`) take a spec's id or its code, in any case, resolved
against the specs as they stand when the call is planned, so a spec written earlier in the same turn works. A code that
names no spec, or more than one, is refused by name. The stored call keeps the reference as it was written; the task stores
the canonical id. A manager that handed a task on whole may relink it once the work below is accepted; its progress note is
not recorded over the holder's.
The flag survives state snapshots and is reconstructed by replaying the existing individual-write events,
without a new stored event or migration. Order and explicit section headings follow Markdown.
Explicit item removals leave tombstones in derived
project state, keyed by id and document/code, so later whole-document writes cannot revive them. Replaying
the existing removal events rebuilds the tombstones; no event shape changes. A state snapshot keeps them too.
Both spec-writing tools use one advisory warning rule in their JSON result for open work, build status,
landing dates and verification paragraphs. The rule leaves the chief's text intact and accepts the write;
design marks remain valid specification content.

**A recording's first frame.** GPUI decodes every frame of a GIF before it draws any: 3.7 s for the 138
frames of a 960 by 617 recording in a debug build, where its first frame alone takes 90 ms
(`x100-app/tests/first_frame.rs`). So the app decodes the first frame itself, from the bytes it reads to show
the file, on a background thread, and draws it under the GIF, which covers it once GPUI has decoded it. The
frame is derived from the stored file, so nothing is added to the log or the protocol.

**Size.** The tree is a `uniform_list` of cached rows, one view per task, so only the rows in view are laid out
and one task changing redraws its row alone; the thread is a `list`. The rows are worked out again at most
once per frame, however many events came between, and only while the tab is drawn. Measured in a debug build
with a thousand tasks five levels deep and a thread of 501 entries (`x100-app/tests/roadmap.rs`): the roadmap
is worked out in 9 ms, one refresh of all 1,007 rows takes 20 ms, the tab opens in 140 ms of which most is the
test's own waits, under 40 rows are laid out, and the thread opens with under 60 entries laid out.

**Terminal interface.** The same rows, two lines a task: the tree's marker (▾ open, ▸ collapsed) set in two
columns a level, the title cut to fit and the status at the right; then its number, level, who raised it, the
roll-up, its signals, its comments and what needs the builder. Five levels deep at 80 columns the title keeps
48 columns. Keys: Enter opens the thread, `c` comments, Space folds a branch, ← collapses and → opens it, `f`
shows or folds away finished work, `S` stops or starts it; in Specs Enter opens a spec item's thread and `c`
comments; in Files Enter opens a file's (or recording's task) thread and `c` comments; Esc leaves a thread. The
footer, the tab's own key line and `x100 help` list them.

## Landing on main

**Decided by the owner, 2026-12-01.** Every accepted task lands its own branch on main. There is no lead branch
in between, no chief's branch that work passes through, and no settled ref. A task is Done exactly when its work
is on main. In the owner's words: "when workers tasks are done, that work should be merged into main or a lead's
branch that is then merged into main", then, having weighed both, "write this up and implement as an urgent
feature"; the builder recommended landing directly and the owner agreed. The owner's guiding principle: "I want
to have Tasks, Commits, Merge Requests mirror how a tech org usually works with GitHub (Issues ~ Tasks, Commits
and Merge Requests 1:1 with their git equivalents); at the same time keep the system as efficient as possible."

Why, from what happened under lead branches:

- T-137 was accepted into Tech's branch and marked Done; a later hand-built commit in that branch (f59ea893)
  dropped it; Tech's branch then landed on main (8670337c) and the loss was invisible, because main had never
  had the change. Accepted work could vanish inside a lead's branch.
- Lead branches drifted from main: 22 stale reports were closed unmerged in one triage, and several "land T-xxx
  on current main" tasks followed.
- A lead's landing bundled several tasks and the lead's own conflict merges, which is where hand-built trees
  hid. A landing per task is one task's diff, its deletions included.
- Each accepted task reaches main, and the after-merge install, at once, so the owner can try it the same day.

The costs accepted: a half-built epic lands piece by piece (the chief cuts tasks as slices that each work, or
keeps unfinished UI behind a setting); there is no lead-level integration step before main, so breakage shows
on main sooner, gated by the check; and there are more landings (after-merge already waits for main to be quiet).

**A task is an issue, its branch the feature branch, its report a merge request.** A task's children are its
sub-issues. Every task a lead or a worker holds has a branch, `x100/<agent>-<task>`, cut from main when its
driver first starts. The branch takes main in with an ordinary merge whenever the task reaches its agent again
(a send-back, a landing that failed, the builder's reopening; `BranchRefreshed` with `from` the builder, which
is main), and a conflict there is told to the agent, who brings main in itself. The worker's completed report
opens the task's merge request: the branch's diff against main, the check (CI), and the review thread. It is
not a new record: `MergeView` and the task's report, review, check runs, landing and branch are it, so a later
GitHub or GitLab sync (T-194 to T-198) maps one to one. The delegator's accept, send back and discard are
approve, request changes and close. Done is closed as completed (landed); Discarded is closed as not planned,
with a reason that names any duplicate's survivor.

**Landing is a squash merge.** The delegator's accept squashes the task's branch onto main as one commit,
written by x100: "T-<n>: <title>", then the report's summary, then "Closes T-<n>", with the assignee as
co-author (`merging::landing_message`). No checkpoint or WIP commit reaches main (PRD-73); the branch keeps
its own history. Landings are one at a time per project: made ready on main as it is, checked in the project's
one lane, ruled, and landed by a fast-forward of the builder's checkout (`branches::land`), or made again on a
main that moved. A conflict sends the task back to its assignee as `MergeFailed`. A task with nothing to land,
whose branch main already has, is Done with main as it is.

**A parent's review stays a real review.** A parent (an epic or a story) is reported by its assignee once its
children are Done or Discarded (a completed report is refused while one is open, or still landing); its
report summarises what landed, and its delegator reviews what is on main for it. Accepting it closes it as
Done and lands nothing more: its children landed as they were accepted, and its own branch, a working copy of
main for its holder, holds nothing unless the holder changed something itself. Sending it back returns it to
its assignee in progress with the note; the assignee raises follow-up children under it, which land as they
are accepted, and reports it again. The thread shows each round. Nothing waits on a parent's landing. The
chief works on no task of its own, so its report on the builder's task lands nothing.

**No landing guard (owner, 2026-12-03).** "Let's remove this guard in general assuming that commits are saved
in git." A landing is not held for deleting what another task landed. Every task lands as its own squash commit on
main, so whatever a later landing removes stays in history, named by the commit that brought it (`git show`,
`git log -- <file>`), and can be brought back. What guards against lost work now is review: a reviewer reads the
merge request in the report, deletions included, and sends back a diff that deletes work outside the task's
scope (`AGENTS.md`). Why the guard went: in a benchmark run a follow-up task replaced a heuristic an earlier task
of the same chain had added, at the request of the defect it fixed; the guard held both landings for the builder,
nobody was there, and the run waited an hour on an intended change.

Tests on the fake harness, real git and the real store (`x100-orch/tests/direct_to_main.rs`): children land on
main as accepted, one commit each with its message, and a parent sent back closes only after its follow-up
lands, with nothing more landed; a worker's task sent back takes main in; a task that drops the lines another
landed lands without a hold, and the earlier landing keeps them in history; a task that edits them lands too; and
a landing that conflicts goes back to its assignee.

**The transition (2026-12-01)** to landings on main ran once on the builder's data, and its one-off code
(`land_accepted` and its example) was deleted with the landing guard.

### Review: the merge request in the report, and coverage

**decided (owner, 2026-12-02)** "Let reviewers see the work: makes sense, we must fix this urgently." A
completed report carries its merge request and its coverage, both in the `Reported` event's `Report`:

- **`change`** (`ChangeSummary`): the task's branch, the commit the report was made at, the newest commit it
  shares with main, every file's count of lines added and deleted for the first 12 files (`SUMMARY_FILES`),
  and the totals, so what is left out is said. The plan leaves it empty, since it reads no git; the desk fills it
  once the report's commit is made (`summarize_reports` in `desk/carry.rs`, `branches::change_of`). A failed
  report, one the daemon makes, and one that cannot be read have none; the reviewer is told to read the branch.
- **`coverage`** (`Vec<Covered>`): each requirement of the ask as the worker breaks it down, or a spec item the
  task links (`spec`, matched by its label, its text, its code or its `spc_` id), with `met`, `how` it was
  checked, and what shows it: `evi_` ids (checked to exist) or a command it `ran` and its result. A completed
  report whose coverage leaves out a section or line item the task links now (`TaskRecord::spec_links`, and
  `spec_ids`) is refused naming each, as a report on page work with no recording is (`tools/coverage.rs`). A
  link to a whole document names no requirement and is not asked for. An item not met goes through.

Both default empty, so a log from before reads as having none. The reviewer's inbox item (`pack::items`) shows
the merge request in a few lines and the coverage with what is not met first; for the two-file converter of
`review_sees_work.rs` the merge request is about 330 characters, some 85 tokens, and at the cap of 12 files about
200 tokens. The builder's `task` (MCP) shows the same. `read_merge_request` (managers, read-only, gate
`tool.recall`) gives a task's delegator, or a delegator above it, the whole diff of the reported commit against
main (or of the assignee's branch tip before any report names one), 600 changed lines a page
(`AGENT_PAGE_LINES`), or one file at that commit, 400 lines a page. The desk reads it from the repository
before the plan (`tools::merge_request::fetch`), as it reads a report's pages. Nothing refuses an accept made
without a read: the owner said not to overanchor on it. The `review` and `report` descriptions and the managers'
guide say the rest: read the merge request before you accept, check the coverage against the ask and the spec,
send back what is not met, missing or shown by nothing, try a hard case when the work is risky, refuse a diff that
deletes work outside the task's scope, and report work you cannot see as an x100 blocker. The tools that write an
ask or a requirement (`delegate`, `raise_task`, `write_spec`, `upsert_spec`, `write_spec_doc`) and the chief's and
leads' guides name the inputs that make it hard (`HARD_INPUTS`).

## Review before merge

**decided (owner, 2026-11-17)** The builder can see what a task changed before it reaches the project's main
branch: the diff, the checks that ran and the evidence. A comment on a line goes back to the worker that wrote
the line. A project setting says which merges wait for the builder: none, or every landing on main, which since
landings on main (owner, 2026-12-01) is every task's. A project may name a check command that must pass before any merge. The how below is the design
as built in R7 (2026-11-18, with its second and third rounds the same day); its defaults are **decided (owner,
2026-11-28)**: the owner kept the eight R7 left for them as built.

**A merge is made ready, then landed.** Accepting a task no longer merges in the target's own worktree. The
daemon squashes the task's branch onto a copy of main ([Landing on main](#landing-on-main)), in a worktree of its own under the project's store
(`merges/<task>`), which it removes at once, so neither branch and no agent's worktree moves. A daemon killed
while it makes one, or while a check runs, leaves the worktree registered or the check's copy of the files
(`checks/<task>`) behind; the next daemon removes both as it starts, with the sandboxes and drivers the killed one
left (`recover`), whether or not that merge is ever made again (round 4). The result is one
squash commit whose one parent is main as it was: `ProjectEvent::MergePrepared { task, commit }`. Landing it moves the target to exactly that commit by a
fast-forward. So the check runs on the files that will land, and the builder reads the diff of what will land.
What lands is what was read and checked: a held merge lands only as the candidate the builder approved, or as
one made again that carries the same change, and only once its check, where one gates it, has passed on that
candidate's own tree (below). If the target moved on meanwhile, the merge is made again on it, and checked
again; a merge that now conflicts goes back as a conflict always has. A merge that has nothing to merge is done
with the target as it is.

**An approval is of a change** (round 3, after the first verification found Approve landing a merge made again
on a moved target that nobody had read).

- **What it records.** Approve on a held merge appends, with the approval and in the same append,
  `ProjectEvent::MergeApproved { task, approval }`, where `Approval` is the candidate the builder was shown, the
  target it was made on (its first parent), and the change it carries (`ChangeId`). A held merge is never made
  again while held (`advance` rests on it, and Check again is only for a check that could not run), so the
  candidate at the approval is the one held and the one `merges.diff` served. The fold keeps it as
  `TaskRecord.approved`: the approval and the candidate it speaks for, cleared when the task leaves Promoting.
- **The type that lets a merge land.** `MergeView::stage` returns `Landing` for an approved merge only when its
  approval speaks for the candidate made ready now; for any other candidate it returns `Remade`, and the daemon
  compares before anything moves. An approval is never carried to a candidate by a flag.
- **The same change.** `ChangeId` is the SHA-256 of the patch from the candidate's first parent to the
  candidate (`git diff` with renames not looked for, binary files whole, three lines around each hunk, every
  option a user's configuration could change given: round 4 added how a blank line, an unusual path and a large
  file are printed, the submodule format, and the user's attributes file, which could mark a file binary; the
  repository's own attributes still count), with each hunk's `@@` header reduced to `@@` and each file's
  `index` line dropped, and nothing else. So line offsets are ignored and nothing else is. Its edges, each a case
  of `x100-store/tests/git.rs` `a_merge_made_again_carries_the_same_change_only_when_its_patch_is_the_same`:

  | Main moved by | The merge made again |
  |---|---|
  | a file the merge does not touch | the same change: lands |
  | lines far above the hunk, in the same file | the same change: lands |
  | a line among the three read around a hunk, or whitespace on one | another change: held again, since the builder read those lines with the hunk and they may change what it means |
  | the same line changed the same way, so the merge no longer brings it | another change: held again |
  | the same line changed another way | a conflict: it goes back, as a failed merge always has |
- **Made again.** `ProjectEvent::MergeRemade(Remade { task, commit, moved, carries })` records the comparison,
  with how many commits the target's first-parent history gained since the one reviewed on. `Carries::Same`:
  the approval now speaks for the new candidate, its check runs on the new tree where one gates the merge (a
  pass counts only for a tree it ran on), and it lands; the task's thread and the Log say it was made again on a
  target that had moved N commits since the review and carries the change approved. `Carries::Different`: in the
  same append the approved action fails ("the target moved since the review ... waits for review again"), so the
  merge is ruled anew and held as the first candidate was, with a new action: the list of what needs the builder
  has it again, titled "waits for your review again ...: main moved N commits since you approved it, and the
  change differs from the one you read", the review shows the new candidate's diff with the same words, and the
  chat's card says "Reported · waits for your review again: main moved". The spent approval cannot be given again:
  its action is no longer held. `Carries::Unrecorded`: an approval that recorded no change, as R7's first two
  rounds wrote it and as every build before R7 did, is spent the same way, so a merge such a log left approved and
  not landed is held for review again on the next start, and lands nothing it was not approved as.
- **The same rule elsewhere.** A merge held by "Ask me about" with no review setting is approved the same way. Two
  held merges into one branch approved in either order: the second, made on the branch before the first landed, is
  made again on it and lands on its approval only if its change is unchanged. Send back acts on the merge held
  now, which is the one shown. A comment is anchored to the candidate it was made on and shows "of an earlier
  version" on any later one. A daemon killed between the merge made again and its comparison compares on the next
  start; one killed after the comparison and before the new hold rules it on the next start.

**One rule says which merges wait.** `Settings.review.merges: Option<MergeReview>`, the builder's alone (the
fold refuses it from anyone else). Unset, it follows "Ask me about" as merges did before R7, so a project stored
before R7, and a new one until the builder chooses, behaves exactly as it did. Set, it alone decides: the
gate's rule rows still rate a merge (`merge.main` Medium, `merge.branch` Low) for the record, and the level no
longer holds merges. `x100_gate::assess` holds a merge by `Settings::merge_review` and nothing else.

Since landings on main (owner, 2026-12-01) every landing is on main, so the setting reads as whether a
landing waits: "into main" and "every merge" both hold every task's landing. A close that lands nothing, as a
parent's or the chief's report on the builder's task, waits for no one: there is nothing to review.

| Setting | A task's landing on main |
|---|---|
| unset, "Ask me about" Nothing or High risk only | goes through |
| unset, "Ask me about" Medium and up | waits |
| unset, "Ask me about" Every decision | waits |
| None | goes through |
| Into main, or Every merge | waits |

`x100-gate/tests/table.rs`, `the_review_setting_says_which_merges_wait`, holds the same table.

**The check command.** `Settings.review.check: Option<CheckCommand>`: a command for `/bin/sh -c`, the directory
it runs in, a time limit (thirty minutes unless the builder sets another, up to six hours), whether it has
the network, off unless the builder turns it on, and which merges it gates (`gates`). The builder's alone. It
runs on the commit a merge would land and passes when it exits 0. It runs as the objective's eval does
([Objective and rounds](#objective-and-rounds)): the commit's files copied out with `git archive` under the
project's store (`checks/<task>`), a sandbox of its own made by the backend drivers use, the programs agents
have, no credential, no proxy, no network unless allowed, `HOME`, `/tmp`, `PATH`, `USER`, `LANG`, `LC_ALL` and
`X100_CHECKOUT` only. Standard error joins standard output. It runs outside the project's lock, and its result
is appended only while the merge still waits for it, under the command and gates still in force.

- **Which landings it gates.** `CheckGates`, set with the command. **decided (owner, 2026-11-18)**: **into main
  only** unless the builder chooses **every merge**, in the owner's words "lets go with main only", after they were
  shown what each costs. Since landings on main (owner, 2026-12-01) every landing is on main, so both gate every
  task's landing: the check runs once per landing, where under lead branches into main only ran once per piece
  of the builder's work. A project stored before R7 has no check command, so nothing changes for it. Workers are
  told the command in their start pack (CHECK BEFORE MERGE) and asked to run it before they report.
- **The same rule for every landing.** The check runs on the commit that would land; a pass lets the landing on
  to the gate; a failing one sends the task back to its assignee with the end of the output; one that cannot run or runs past its limit is
  the builder's to hear of in the list and not counted against the assignee.
- **A pass is reused.** A pass counts for any merge that would make the same tree under the same command, at any
  level: it is recorded again for that merge with `reused` naming the run it came from, and not run twice. The
  same command is the whole of what decides what a run means, `CheckSpec`: the command's text, its directory and
  whether it has the network, recorded with each run (round 4, after the third verification found a pass with
  the network on landing a merge checked with it off). `CheckCommand::runs` names every field of the command, so
  a new one is put in `CheckSpec` or said to be left out before the build compiles; the time limit is left out,
  since a pass ended within whatever limit it had and a run stopped at its limit is no pass, and so is `gates`,
  which says where the check runs, not what a run means. A run an earlier build recorded has no network
  (`network: None`) and is of no command today, so its pass is not taken over and the check runs once more: one
  run, against a pass that may have had the network the merge's check now lacks.
- **What runs at once.** Landings are checked one after another in the project's one lane, each on main as the
  landing before it left it: a check never runs on a landing that one ahead of it has made stale, and the one
  waiting behind is made again on what landed before its check starts. Checks of different projects run side by
  side, up to `check::AT_ONCE` (two) on the machine, and each starts only while the machine has the room a driver
  needs, the daemon's memory and disk floors ([Capacity](#capacity-usage-windows-room-and-the-queue)), looked at
  again every `room_recheck`.
- **What it costs.** A run is one suite, one per task's landing and one per failing attempt. For a ten-worker
  team with a fifteen-minute suite, every attempt passing, that is ten runs, one after another: 150 minutes
  until the last work is on main, against 15 for the one run into main under lead branches. Each landing is on
  main as soon as its run passes, rather than all at the end.
- **How an agent waits for it.** A landing can take as long as its check. The agent `wait`s on its inbox,
  which the end of the landing reaches: the decision or the finished call when it lands on main,
  `InboxItem::NotMerged` when it goes back. A turn that waited is not one without progress, so nobody is nudged
  for waiting on a check. The accept's reply carries `merged` when the work landed before it answered, as it
  does with no check, and says to wait only while a check runs. A completed `report` is refused while a landing
  the reporter accepted is underway, since the report would go up without the work. When a landing with no
  action yet, as while its check runs, does not reach main, the agent that accepted it is told why
  (`InboxItem::NotMerged`).
- **Its record.** `ProjectEvent::Checked(CheckRun)`: the task, the commit and its tree, what it ran (`CheckSpec`:
  the command, the directory and the network), the outcome (`Passed`, `Failed { exit }`, `TimedOut`, `CouldNotRun { why }`), the last 200 lines
  of its output within 16 KiB with terminal escapes and control and format characters removed, a run that timed
  out included, how long it took on the project's clock, `reused`, and `log` (R12, below). The fold puts it in the task's thread
  (`Said::Check`), so it is evidence beside the recordings and reports. While a check holds a merge, the task's
  thread says since when.
- **A failing check** (any exit but 0, 126 and 127, or a signal) stops the merge in the same append that
  records it: the task goes back to its assignee (`MergeFailed`), which is told why with the last 40 lines of
  the output, and its merge action fails if it had one.
- **A check that cannot run** (the files could not be copied, no sandbox could be made, the shell's 126 or 127
  for a program it could not find or run) or that runs past its limit says nothing about the work. Since a suite
  can exit 126 or 127 itself, those say what is known: "exited 127: the command was not found, or the command
  itself exited 127", with its last line. The task
  stays Promoting, nobody is told it as a fault, and the builder finds it in the list of what needs them, with
  the end of what it printed, Check again, which makes the merge ready anew and runs it once more, and Send
  back. Setting another command runs the new one at once.
- **A check that no longer counts is stopped** (round 4, after the third verification found a changed command
  waiting out the old one's limit, and a cleared one running on and holding the lane into main). A running check
  looks every half second whether its result would still count: the check in force is still the one it runs
  (`CheckSpec`) and its merge is still the one made ready. Once not, it is stopped as one past its limit is,
  everything it started with it, and nothing is recorded of it, so it lands nothing and frees its lane for the
  check the builder set, if any.

**What the builder sees.** `ProjectState::merge_of(task)` says where a Promoting task's merge stands
(`MergeStage`: preparing, made again after an approval, checking, check stuck, ruling, held, landing), with its candidate, its open action, the
check in force and its last run. `merges.diff` returns a page of the diff, from the repository, so none of it is
in the log: every file the merge changes with its counts and its page, and the page's files with their hunks,
each line with its numbers before and after. Renames are found (`-M`). A binary file is named, not shown; so is a
file with more than 2,000 changed lines ("too large"), and a generated one: a lockfile or minified bundle by
name, or one the root `.gitattributes` marks `linguist-generated` or `-diff`. A page holds whole files up to about
3,000 changed lines. `x100_client::review` makes the rows both interfaces draw.

- In the app a task's thread says when its merge waits for the builder, with "Review the change", and the item
  in the list of what needs you has Review, Approve and Send back (Check again and Send back for a check that
  could not run). The review takes the Tasks tab's place: on the left the checks with the end of a failing one's
  output, the evidence under the task, the report the merge carries, and the box for a note to Send back; on the
  right the diff a page at a time. A click on a line the merge would leave opens a box to comment on it.
- A line longer than the pane wraps under itself, its numbers and its added or removed colour on its first row,
  so its end can be read (round 4, after the third verification found the end cut at the pane's edge). Every row
  of it is the line: a click or `c` on any of them comments on that line. A line past `LINE_ROWS` (twelve) rows,
  as a minified bundle not named or marked generated would be, shows those and a row that shows the rest on a
  click or Enter, so the page is drawn at once. `x100_client::review::wrap` cuts the rows for both interfaces,
  after the last space that fits where a row has one; the app reads the pane's width in characters from the
  list's last layout and the monospace font.
- In the terminal interface `r` in a task's thread, or Enter on the item in Ctrl-W's list, opens the same page;
  each line the merge would leave is a row to select, `c` comments on it, `a` approves, `b` sends back with a
  note, `g` checks again, `[` and `]` turn pages, Esc goes back. The page and the footer name only the keys that
  do something on this merge, Esc first, so a terminal of 80 columns keeps the way back in sight.
- Settings has a section of its own, "Review before merge": the switch of which merges wait (As Ask me about
  says, None, Into main, Every merge), what waits now, and the check command's fields with Set, Change and
  Clear.

**A comment on a line.** `Comment.at: Option<Line>`: the file, the line's number, that commit, the line's text,
the lines around it, who wrote it (`Wrote { agent, task }`), and for a line the merge removes, the commit that
removed it (`removed`). The builder posts it with `comments.post` and `at` (`LineRef`: file, line, commit, and
`removed` for a removed line, numbered in the file before the merge), which must be the merge made ready now. The
daemon finds the writer by the branches' history, not by guessing: blame gives the commit that brought the line;
for a removed line, reverse blame from what the merge goes into gives the last commit that had it, and the commit
removing it is that commit's child whose change drops the line, one that is not a merge if there is one. A line
the target had before the work is nobody's in it and the comment goes to the task's owner; otherwise the walk
goes down from the merged task, and at each level takes the task below one of whose merges has that commit in its
merge commit but not in its first parent, the branch before that merge. Every merge of a task counts
(`TaskRecord.merges`), not only its last, so a task sent back and merged again is still walked through, whether
the line came in its first pass or a later one. Where no task below brought it, the line was written, or removed,
in the task reached, by its assignee. Every merge since R7 is a merge commit; one an earlier build fast-forwarded
stops the walk there, and that task's assignee passes the comment on. The comment goes to the writer in the same
append and wakes it, with the line and three lines either side, the comment, and the task it wrote or removed the
line in. It answers in the thread. The merge stays held.

**Send back.** `merges.send_back { task, note }`, and Deny on a held merge, which is the same with no note, for a
merge held for review or one whose check could not run:

- the merge action is denied, if it was held, and its agent told;
- the merged task goes back to its assignee (`MergeFailed`, as a conflict does), told the builder's note, the
  comments of this review (those since the report the merge carries) and which tasks were reopened;
- each comment on a line with a writer under the merged task reopens the task the writer did the line in, and
  every finished task between it and the merged one (`TaskEvent::Reopened { note }`, Done to In progress, the
  same assignment). A retired writer's task is not reopened: the lowest live task on the way passes it on. The
  lowest reopened task on each line's way is told, with the comments on its lines; the leads between are not
  woken, and hear when its report reaches them. So the change comes up the tree the way the work did: the
  worker reports, its lead reviews and reports, the chief reviews and reports, and a new merge is made ready,
  with a new diff, and checked and held as the first was.

R6a's rule that a comment on finished work reopens nothing holds: a comment alone reopens nothing; the
builder's Send back does.

**A report waits for the work it accepted.** A completed `report` is refused while a task its reporter accepted
is still on its way into its branch, since the report would carry the branch up without it; the refusal says why
it waits (its check, the builder's review) and to `wait` until the inbox says it landed. An agent with such a merge counts as at
work, so no team change retires or demotes it ([The chief reshapes the team](#the-chief-reshapes-the-team)).

**A report waits for the work delegated under it** (2026-11-29, after a real_e2e run in which the chief reported
the builder's task done while its lead's task was in progress, so the work never reached main). A completed
`report` is refused while a task under the reported one is in progress or reported and not yet reviewed. The
refusal names each by number (`T-007`), id, title and assignee, and says what to do: wait on its report, or
review it, or, for one under a task already done, who reviews it. Open means delegated and not finished: a task
only planned (`NewIdea`) holds no work, and a discarded one is done with, so neither keeps the report back. A
queued one is open: it was given out, and its report is to come. The
walk stops at an open task, since what is under it is its assignee's to bring in before that task can be
reported. One merging into the reporter's branch is the rule above. A failed report always goes, so an agent can
give up with work still out; that work stays with its assignee and its report comes to the delegator as before.

**Pause, stop and the team.** No merge is started in a pause: made ready, ruled or landed. A check already
running when the builder pauses, stops work or stops everything is let end, since it holds no driver and ends by
its own limit, and its result is kept; what it calls for waits for the resume, when every merge underway is
carried on. The builder can still decide a held merge in a pause; the approved merge lands on the resume. A stop
holds drivers and tasks in progress, not a merge, so a merge into a stopped agent's branch lands when decided. A
held merge whose worker was retired by a team change still lands: the merge made ready holds the work, and the
worker's branch stays. A lead with a merge on its way into its branch is at work, and is not retired.

**Crash safety.** Every step is read back from the log and git, so `merging::advance` carries a merge on from
wherever it stands, when a project is attached, when it resumes, after a check, and after Approve. A daemon killed
between Approve and the landing lands it once on the next start, since the approval and the change it is of are
one append; one killed after the landing and before its record finds the target already at the merge, or past it,
and records it once without merging again. A check whose result was not recorded runs again: a killed daemon's
check sandbox is reaped by the next daemon with the drivers', as an eval's is. A pass recorded before the daemon
died is kept, and the merge goes on from it. An approved merge is no longer failed when a project is attached. A
merge an earlier build left allowed and not done is made ready on the target as it is now, and landed; one it
left approved is made ready and held for review again, since its approval recorded no change.

**Stored shapes.** `ProjectEvent::MergePrepared`, `Checked`, `MergeApproved` and `MergeRemade`,
`TaskEvent::Reopened`, `SettingChange::MergeReview` and `Check`, `Said::Check` and `Said::Remade`,
`WaitingKind::Check`, `Key::Check`, `Act::{Review, SendBack, CheckAgain}` and `InboxItem::NotMerged` are new
variants, which no earlier log holds. `Remade.moved` defaults to not counted. An
approval with no `MergeApproved` beside it, which is every approval written before round 3, reads as one of no
known change. `Settings.review` defaults
to neither set, which is what a project stored before R7 meant: its merges wait as its level says and none is
checked. `CheckCommand.gates` defaults to into main only, the owner's decision of 2026-11-18, which is what the first
round's fixtures, the only ones that hold a command without it, meant; it is always written. `Comment.at` defaults to no line, and `Line.removed` to a line the merge leaves, which is what
every comment on a line before it was. `TaskRecord.merge`, `.candidate`, `.merges` and `.approved` in the fold default
to none. Fixtures saved from each round's build are under `crates/x100-store/tests/stored_logs/`.

**Not built.** A comment from an agent on a line; a lane that orders merges into one branch by anything but the
order their checks were asked for; a number of checks at once that the builder sets.

## After a merge into main

**proposed (2026-12-01, built the same day)** A project setting, the builder's alone, names a command x100 runs
after its merges into main, so a project gets a fresh local build, preview or deploy once work lands. The first
use is x100's own project, whose install script builds and installs the WSL and Windows binaries and starts the
daemon again.

- **The setting.** `SettingChange::AfterMerge(Option<AfterMerge>)`: the command, run by `/bin/sh -c` in the
  project's code folder; `on_host`; `timeout` (an hour unless set, twelve at most); `quiet_for` (five minutes
  unless set); and `network`, for a sandboxed run. The fold refuses it from anyone but the builder, as it refuses
  the check command, and no agent tool names it. The daemon refuses one that fails `AfterMerge::check`.
- **On the host or in a sandbox.** Off the host, a run is the check command's kind: main's commit copied out with
  `git archive` under the project's store, a sandbox of its own, no credential, and the network only if set.
  `on_host` runs it on this machine as the builder, with the daemon's environment and no sandbox. Turning that on,
  or changing a command that has it, asks first everywhere: the builder's MCP refuses the first `change_setting`
  with the question and a code made then, and only a second call with the same change and that code as `confirm`
  sets it, as `run_without_sandbox` is turned on (`x100-mcp` `confirm.rs`, one code per project and change, once,
  five minutes); the command line asks yes or no on a terminal and refuses without one. The protocol itself takes
  it from the builder as any setting.
- **When it runs.** The fold records the newest commit x100 merged into main (every `TaskEvent::Merged`, since
  every accepted task lands on main whoever accepted it) as `AfterMergeRecord::merged`. The project's loop looks on each merge, each run's end, each
  change to the setting and when its `ProjectRoutine::AfterMerge` job fires: when main is owed a run (its newest
  merge is not the commit of the run under way or of the last that ended other than lost) and has been quiet for
  `quiet_for` since that merge, it appends `AfterMergeStarted` and starts it; before then it schedules the job for
  that moment. So merges while one runs, or within `quiet_for` of each other, are covered by one run of the
  newest, and one run is under way at a time; the fold refuses a second start while one runs. Merges are never
  held or slowed by it: the loop reads what the merge appended. The builder's `projects.run_after_merge` (MCP
  `run_after_merge`, `x100 after-merge run`) starts one now on the code folder's `HEAD`, refused while one runs.
- **What it is given.** `X100_COMMIT` (the main it runs for) and `X100_PROJECT`; on the host also
  `X100_DATA_DIR` and `X100_SOCKET`, so a script can use x100's command line, and `X100_DAEMON_PID`.
- **Outliving the daemon.** A run on the host is started in a process group of its own with no terminal, by a
  small `/bin/sh` wrapper that writes its pid, sends the command's output to `output.log`, and writes its exit
  status last, each file whole by a rename, in a directory of the run under the project's store
  (`after-merge/<started-at>-<commit>`; the runs before it are removed as it starts). The daemon follows it by
  those files every tenth of a second. A daemon that starts while the log has a run under way follows it the same
  way: to its status if it ended while none ran, or to its end or its limit if it still runs. Its end is
  appended under the project's lock only while the log still has that run under way, and the fold refuses an end
  with none under way, so each run is recorded ended once. A group gone with no status is lost; nothing is known
  of it and main is owed a run again. A sandboxed run is the daemon's: one under way when the daemon stopped is
  recorded lost when the next starts, and run again.
- **Its end.** Past its limit, measured from its start on the project's clock, the whole group is killed:
  `TimedOut`. Otherwise `Passed` on 0, `Failed` with the code or none for a signal, `CouldNotRun` when it could not
  be started. `AfterMergeFinished` keeps the end of its output, at most 200 lines and 16 KiB, with every
  credential value the vault knows cut; `output.log` is written again cut the same way. A run that does not pass
  is in the list of what needs the builder (`WaitingKind::AfterMerge`, act Run it again) until a run passes or the
  builder clears the command.
- **Where it shows.** One Log line at each start and end; the builder's MCP `settings`, the app's Project card
  and the terminal's Settings tab show the command and its last run, read-only in the app and the terminal for
  now; `x100 after-merge` shows, sets, clears and runs it.

## What needs the builder, pause and stop

**decided (owner, 2026-11-17)** One view, across projects, lists what waits for the builder: held actions,
questions, merges to review, budgets reached and agents stuck. The desktop notifies when something is added. The
builder can pause and resume a project, and stop an agent, a task or everything, and nothing is lost by either.
The rest of this section is the design as built in R8, **decided (owner, 2026-11-28)**: the owner kept R8's
choices for pause, stop and the list as built.

**One derived list.** `ProjectState::waiting()` in `x100-core` gives what waits in one project, oldest first,
worked out from the folded state alone. Nothing about the list is stored, so a log an earlier build wrote shows its
waiting items too. Each item has a kind, the record it concerns, since when, and what the builder can do about it
(`Act`). `Key` tells two items apart across changes, so an item still waiting is the same item. Each kind leaves by
a fact of the log, never by a mark the builder sets:

| Kind | Made from | Leaves when | The builder can |
|---|---|---|---|
| Held action | An action in Held. | It is approved or denied. | Approve, Deny |
| Merge to review | A held action whose request is a merge, held as the project's review setting says (R7). | It is approved or sent back. | Review, Approve, Send back |
| Check could not run | A merge into main whose check command could not run or ran past its limit (R7). | The check runs again, the merge is sent back, or it is made again on a main that moved. | Review, Check again, Send back |
| Question | The chief's message to the builder that asks a written question and calls for a reply, or a message with an explicit structured question when question cards are available. Each is its own item, however many are open. | The builder answers it with a message in reply to it. Clients select the newest open question for an ordinary send; a new thread answers none. | Answer |
| Budget reached | The project's, a lead's or the lab's line stops turns. | It is raised past what was spent: by the builder, or a lead's by the chief, within the project's total. | Raise the budget |
| Stuck: no driver | An agent waits for a driver and only a setting clears the wait: nothing it may run on is allowed, or nothing runs in its effort range (`DriverWait::Setting`). | A driver is found, or the wait's reasons come to something that clears by itself or is an item of its own. | Look at the agent |
| Stuck: waited too long | An agent that still waits for a driver after its wait's deadline fired, or after the watchdog told its manager of the wait. Nothing is given up: its tasks stay in progress with it (the owner's rule of 2026-12-01, infrastructure never fails a task). Not listed while it is listed as "no driver". | A driver is found and its wait ends. | Look at the agent |
| Stuck: drivers failed | An agent whose drivers failed three times running, so the daemon holds it, with what reached it still unread and nothing new since (word of its own turn failing is not new). It names the count, the task the last driver was on, the last failure in the daemon's own words, and when the daemon tries it again. Its task stays with it. Not listed while a driver of its tries again. | A turn of its ends, or anything new reaches it, which has it try again. | Look at the agent |
| Stuck: given up | A task reported failed: by its assignee, or by the daemon for it after the turns without progress. Not a reflection, whose failed report closes it in the same append. | Its delegator reviews the report; for the builder's own task, the builder writes to the chief after it. | Look at the agent |
| Stuck: unanswered | The chief is idle, or holds only a reflection and is idle or waiting in it (R6a's reminders count a reflection as no work of the builder's), and is out of reminders (R6a's `Unanswered`), with messages of the builder's it was reminded of still neither answered nor taken up. A log from before the reminders holds none, so its old messages are never brought up. | It answers them or takes work up, or anything new reaches it. | Answer, Look at the agent |
| Stopped | A stop of the builder's. | The builder starts it again. | Start again |
| Paused | The project is paused. | The builder resumes it. | Resume |
| Harness | A harness a project allows is blocked and needs the builder: no login, its program gone, or a key refused for longer than the daemon's tries last (`KEY_REFUSED_LIMIT`, a quarter of an hour). The daemon's, listed once and in no one project. Its words say what to do outside x100, such as signing in again with `/login` in Claude Code. | A try of the daemon's works (a turn on the harness completes), the builder gives a credential (for a refused key), the daemon finds the harness again, or no project allows it. | Nothing: the daemon tries it by itself |

A lead's budget is the chief's to set as well as the builder's (decided, 2026-11-11), so the chief, which is
told when a lead's line stops it, may raise it within the project's total itself; that is intended, and the item
then leaves without the builder. The item says what was spent against what line, and its act opens the Budget
tab; it does not say only the builder can raise it. The project's and the lab's lines are the builder's alone.

Three things are kept by the fold for the list and derived from stored events: which of the builder's messages
the chief was reminded of, and two times: since when each budget has stopped
turns (`budgets_reached`), and since when each agent has waited for a driver (`driver_wait_since`). The first is
taken when the line first stops after a charge or a setting, so a log from before R8 gets it from its `Charged`
events.

What is not in the list, and why: work queued for a usage window, the machine's room, a login's cap or a cool-off
starts by itself when that clears and needs no decision; the Budget tab shows it. A round that ended at its budget
is scored and the next one opened by the daemon.

A failed report on a task an agent delegated is listed too (T-210): it waits for that agent's `review`, and a
delegator that never reviews it no longer hides it. The delegator's start pack lists it under open business,
with the reason and that it stays open until reviewed.

**A wait for a driver needs the builder only when nothing would clear it by itself** (proposed R8, round 2). The
router gives one reason per candidate driver, so a harness the builder disallowed, an ordinary setting, puts
`NothingAllowed` in every wait. Whether a wait needs anyone is a question about all its reasons together, asked
in one place, `DriverWait::of` in `x100-core`, which the orchestrator (who is told, and the deadline), the Budget
tab's queue and this list all go by:

| The reasons hold | It comes to | Listed |
|---|---|---|
| a budget, whatever else | `Budget`: every driver fails rule 7 alike until it is raised | as the budget item |
| a capacity reason, and no budget | `Queued`: a candidate behind it starts once it clears | no |
| the round's end, and none of the above | `RoundEnd`: the daemon scores the round and opens the next | no |
| a blocked harness, and none of the above | `Harness`: the builder mends it | as the harness item |
| only nothing allowed and no effort in range | `Setting` | as "Stuck: no driver" |

**Blocked harnesses.** **proposed** (R8, round 2; auto-retry decided by the owner, 2026-12-02: "This should auto-resolve inside of
x100 - remove the 'Try again' button.") A driver that fails in a way every driver of its harness would blocks the
harness for every project at once, instead of cooling it off: a refused key (the provider's 401 or 403, or a
login it refuses), no login to run on, or the program gone from where the daemon found it, which a driver tells
apart even when the sandbox wraps its command line. Such a failure is `Failure::Unusable` for a start, or the
provider's `KeyRefused`; `Failure::blocks` says which, and neither counts toward the three failures that hold an
agent, since nothing about the work failed.

*The log.* One line per change of state, none per try. `DaemonEvent::HarnessBlocked { harness, why }` when the
harness becomes blocked or its reason changes; a try that fails the same way records nothing.
`HarnessStillBlocked { harness }` when a refused key has lasted `KEY_REFUSED_LIMIT`, which tells the builder.
`HarnessUnblocked { harness }` by the daemon when a turn on the harness completes. A credential added, replaced or
given a new scope unblocks a refused key too, since the log cannot say which credential is which harness's, and a
rescan that changed what it found unblocks everything.

*The tries* (`x100-orch`'s `retry`). The router's rule 3 skips a blocked harness, with the reason
`HarnessBlocked`, except for one driver at a time the daemon lets start on it when its try is due
(`Occupancy::allow_trial`, chosen under the fleet's lock so no two projects take it). The first try is 10 seconds
after the block, and each that ends without a completed turn makes the next wait twice as long, up to 5 minutes.
The schedule is the running daemon's alone; a daemon started again tries each block in its log from the start.
A try costs no model tokens: a refused login fails before the model runs. No harness offers a check that proves
the provider accepts a login without a request: `claude auth status` reads the local file, and a check that
refreshed the token would be one more process spending the shared refresh token, which is what refuses drivers
(below). So the try is the next turn that needs the harness. A change to the harness's login files, by `stat`,
as signing in again makes, brings the next try forward to now. The daemon ticks every 2 seconds on the real
clock, and after `daemon.set_clock` on the fake one.

*Why 10 seconds to 5 minutes, and 15 minutes.* A refused login is most often one a driver read just before
another process refreshed it, which a driver started a moment later gets past, so the first try is soon. A login
that needs signing in again stays refused, so the waits grow to keep the failed starts few, and 5 minutes is the
longest the builder waits for x100 to notice a sign-in it could not see in the files. A quarter of an hour is
seven tries: past any refresh race, so what is left needs the builder.

*The builder.* A refused key is not listed while the tries go on, so a refusal that clears needs no one. Once
`HarnessStillBlocked` is recorded the harness is listed, which notifies the desktop, in words that say to sign in
again (`/login` in Claude Code) or replace the key in Credentials. No login and a missing program are listed at
once, since only the builder mends them, and are tried the same way. A harness item has no act: the next try
that works clears it.

*Why logins were refused (2026-12-02).* A sandbox binds each login file by what its path names when the driver
starts, and keeps that file for the driver's life. The builder's own Claude Code refreshes its OAuth token by
writing a new `~/.claude/.credentials.json` and renaming it over the old. A driver started before then still
reads the old file, whose refresh token that refresh spent, and when its access token runs out its own refresh
is refused: Claude Code says "Login expired · Please run /login", which reads as `KeyRefused`. A driver started
after reads the new file, which is why "try it again" always worked at once. A contained driver keeps the
device and inode of each login file it was shown (`sandbox::ShownLogin`); a refusal after the builder's file was
replaced does not block the harness, and the agent's next driver reads the current file. A refresh the driver
made itself is written in place and replaces nothing. The builder's Claude Code and the drivers still take
different refresh locks (`~/.claude.lock` and the login's shared `login.lock`), so they do not wait for each
other; with each driver reading the file as it is at its start, that costs at most a driver's refused turn.

The item is the daemon's, listed once, while any project allows the harness.

**Nobody working and nothing listed.** Every way an agent can be left idle or waiting with no driver of its own,
and why the builder is not needed or which item says so:

- *A wait for a driver past its deadline.* **decided (owner, 2026-12-01): infrastructure never fails a
  task.** The deadline (`ProjectRoutine::DriverWaitDeadline`, the daemon's default wait past the expected
  start) gives nothing up: the agent goes on waiting with its tasks in progress and is tried again whenever
  capacity changes, as any waiting agent is. Its firing marks the wait, which is listed as "waited too long"
  with its reasons until a driver is found. The delegator was told when the wait began (`InboxItem::NoDriver`,
  for a wait that needs a decision), and the watchdog tells it again while the wait lasts. For the chief the
  chat says so: "The chief has waited for a driver past its deadline: ... Nothing is given up". The
  builder's message is never dropped: it is read by the chief's next driver. Before 2026-12-01 the deadline
  reported every open task of the agent failed (`TaskFailure::NoDriver`) and left it idle: a worker queued
  behind a weekly usage limit lost its tasks. No stored log held such a report, so the variant is gone.
- *An agent whose drivers failed three times running*, on a task or not. Nothing is reported: "drivers
  failed" lists it until a turn ends, and its retry job tries it again by itself. A message that reaches it
  after the third failure is something new, and it tries again, even when the loop hears of the failure after
  the message.
- *Every harness cooling off.* A cool-off ends at a time, by a job, so the wait clears by itself; if it keeps
  failing, its wait's deadline runs out and the case above lists it. A refused key does not cool off: the
  daemon tries it again by itself, and lists it once it has lasted a quarter of an hour.
- *A held action whose agent was retired or stopped.* It stays a held item until the builder decides it: the
  list holds every held action, whatever became of its agent, and a stopped agent is an item of its own.
- *A question asked just before a pause.* The question is listed whether or not the project is paused, and the
  wait on its answer is moved by the pause.
- *A lead or worker whose parent is stuck.* The parent is listed by its own rule; the child waits on it, which is
  the parent's to clear.

**Merges to review and R7.** A merge waits for the builder when the project's review setting holds it, and its
item opens its review: the diff, the checks and the evidence ([Review before merge](#review-before-merge)). A check
that could not run is an item of its own.

**Across projects.** The daemon keeps no list of its own. The one events subscription already carries every
project's log to each client, for the sidebar, so the client library makes the list from the states it holds
(`x100_client::waiting::Across`). It keeps each project's part by the sequence number it was worked out at, so a
project whose log did not move costs nothing when another one does; with many projects, most of them idle, the
cost is the subscription's, which the sidebar already pays: every project's snapshot once, then its events. The
work per event is one project's `waiting()`, a pass over its actions, chat, agents and tasks. Neither interface
opens a project to show its items. `x100_client::waiting::Watch` says which items are new since it last looked,
none on its first look.

**The notification.** The desktop app uses `notify-rust` 4.19, which GPUI's tree already holds: D-Bus's
`org.freedesktop.Notifications` on Linux and the notification centre on macOS (built there by hosted CI only;
not verified on macOS). The app sends one notification for each item added while it is open, from a thread of its
own since the call is a D-Bus round trip. None is sent for an item that waited when the window opened, for one in
the project the builder is looking at in a window that has the focus, or with notifications off. Off is a daemon
setting, `DesktopNotifications(bool)`, on by default, kept in the daemon's log with the rest so every window reads
one value; the list's header turns it on and off. A process started with `X100_DESKTOP_NOTIFICATIONS=off` sends
none at all, whatever the setting: every script that starts the app for a capture sources `screenshots/lib.sh`,
which sets it, so a capture never reaches the session bus it inherits, the builder's own desktop; a script that
shows notifications asks lib.sh for a bus of its own. A test reads the scripts and fails on one that starts the
app without lib.sh. Tests in-process give the window a notifier of their own. Where no notification service answers, nothing is shown and the
app logs why; the sidebar's row stands by itself: it counts the items and marks those that came since the list
was last open. The terminal interface shows the count and a mark in its title line, and no system notification.

**Pause.** `ProjectEvent::Paused` and `Resumed`, the builder's alone. While a project is paused:

- No turn starts and no driver is started: the turn loop starts none, a lab trial waits between its runs, and a
  warm driver is not given a turn.
- A turn already running is left to end. Interrupting it would lose what its driver held in its context and its
  items would go to a new driver; the builder who wants it ended now stops it instead.
- The job clock fires only the end of a warm period, since that starts no turn and follows the provider's cache,
  which keeps real time. Every other job waits: a wake, a scheduled delegation, a wait's deadline, a wait for a
  driver's deadline, a round's time limit.
- The builder can read everything, comment, answer and decide held actions. What reaches an agent waits in its
  inbox, so a builder's message is there for the resume.
- A usage window that resets frees capacity as ever; the project's queued agents start in their order once it is
  resumed. A held action has no timeout of its own, so a pause changes nothing for it.

On `Resumed` the fold moves every deadline still to come, a wait's, a wait for a driver's and a round's time
limit, later by the part of the pause it lived through: the pause's length, or for a job scheduled during the
pause, the time since it was scheduled. A wait's own deadline moves with its job. A wake, a scheduled
delegation or the schedule's reflection (R2) is not moved: it is past due, and fires once, as a job that fell due
while the daemon was stopped does.
So nothing is nudged or failed for the time spent paused, and each thing that fell due happens once. The pause is
stored, so a daemon that restarts while a project is paused leaves it paused.

**Stop.** `ProjectEvent::Stopped(Stop)` records what the builder named (`StopTarget`: a task, or an agent) and,
worked out when it was asked, every task in progress it covers and every agent it holds. For a task: the task and
every task in progress in its branch, and their assignees. For an agent: the agent, every task it holds with their
branches, and their assignees. In the same append, the delegator of each task named, if it is an agent outside the
stop, gets `InboxItem::Stopped`, which wakes it; a builder's task needs no message, since the builder did it and
the list shows it. The stop is in the log before anything ends, then:

- Every driver of a held agent ends at once, a turn in progress with it, recorded as
  `Stopped(StopReason::StoppedByBuilder)`. A process that ignores the polite end is sent SIGTERM and then SIGKILL
  by its supervisor, three seconds apart, so the stop never waits on it.
- The desk refuses every call of a held agent from the moment the stop is recorded, so a call between the record
  and the driver's end takes no effect.
- Its work stays: a worker's commits on its branch, and its uncommitted changes in its worktree, which is left as
  it is. The driver's end checkpoints the worktree to `refs/x100/checkpoints/<agent>` as every end does, so a
  snapshot is in git too. Committing to the branch was rejected: it would put half-done work where its delegator
  merges from.
- A held agent starts no turn until the stop is lifted. What reaches it waits in its inbox; its tasks stay in
  progress, assigned to it; its waits stay open, with their deadlines.
- An agent stopped by name holds the tasks it held; the agents under it keep working unless they work on those
  tasks.
- A stop of what another stop already holds, a task it covers or an agent it holds, is refused with
  `wrong_state`, naming that stop (proposed R8, round 2). Each piece of work is held by one stop, so starting that
  one again lifts it once. Two stops may still overlap in part, as a task's and then its delegator's: each is
  lifted by its own start again, and work either holds stays held.
- Stopping the chief is allowed and holds it and everything under the builder's tasks it holds. It reads
  nothing the builder writes until it is started again: the messages wait in its inbox. The same append puts a
  notice in the chat saying so and how to go on, besides the item in the list (proposed R8, round 2).

`ProjectEvent::StartedAgain { target }` lifts the stop: the same agents carry on with the same tasks, each on a new
driver that takes its work over with the cause "stopped by the builder". To hand the work to someone else, the
builder tells the delegator, which was told of the stop and can delegate the work anew; nothing else changes who
holds a task. A daemon killed after the stop was recorded and before its drivers ended starts again with the stop
in force; its drivers died with it and are recorded as failed by the restart, and nothing starts for the held
agents.

**Stop everything** (`daemon.stop_everything`) pauses every project not yet paused and ends every driver of every
project at once, turns in progress included. Every project's halt is sent before any is waited on, so drivers end
side by side. To start again the builder resumes each project; each interrupted agent takes its work over on a new
driver.

**Reflection under pause and stop** (proposed, where R8 meets R2). A paused project starts no reflection, by any
trigger or by Reflect now, since a reflection is work the chief would take up on resume with what it knew then.
The schedule's job is held like every other job and fires once after the resume, so a schedule that fell due in
the pause reflects once then. A round's end, a stall or the builder's task accepted that falls due in the pause (a
score that lands, a turn left to end, a merge the builder approves) starts none: its signals stay new and are
given to the next reflection, by the next trigger or Reflect now. Reflect now while paused is refused, and the
builder is told the project is paused and to resume it first. A reflection is a task of the chief's, so stopping
it holds the chief, as stopping any task holds its assignee, and stopping the chief or everything ends its driver
like any other; the reflection stays open with its signals, and starting it again, or resuming, has the chief take
it over on a new driver and carry on. While a stopped reflection is open no other starts: the list shows the stop
with "Start again", and Reflect now is refused naming the stopped reflection and saying to start it again, which is
the way out.

**The chief's rating under pause and stop** (proposed, where R8 meets R5, 2026-11-18). The rating is asked just
before the chief's first turn, so a first message written in a pause is rated on the resume, once, and costs
nothing until then. A call already in flight when the builder pauses, stops the chief or stops everything is let
finish: it is paid for, and its rating is recorded, so it is never asked again. The turn it was asked for is then
held, like any turn in a pause or under a stop, and the chief starts on the rated tier and effort on the resume or
the start again. A stop just after the rating ends the chief's driver like any other; the chief's next new driver
is chosen with the rating's floor and range as before. A harness the builder allows on the rated tier that is
blocked (a refused key, a login needed, a missing program) counts as one that cannot run now, as a cool-off does:
the floor does not drop, and the chief waits rather than running hard work on the mid tier until the builder is
back, since its warm driver would not be ended for its tier once the harness is mended. The chief's wait is the
harness's (`DriverWait::Harness`), the Log says "No driver fits Chief: <harness> is blocked until a try of it
works", and the chat says the chief is waiting and names the harness. A refused key is listed only once it outlasts
the daemon's tries. Mended, the daemon's next try finds it, and the chief starts on the rated tier. A rated effort that no model of the tier
on an allowed harness offers is a wait only a setting clears, so the chief is listed as stuck with no driver
until the builder widens its range or allows a harness that offers it.

**The gate.** Pause, resume, stop and start again are methods of the builder's protocol. No tool an agent is given
reaches them, and the tool catalogue's test holds that no agent tool is named for one.

**Stored shapes.** `ProjectEvent::Paused`, `Resumed`, `Stopped(Stop)` and `StartedAgain { target }`,
`InboxItem::Stopped { task }`, `StopReason::StoppedByBuilder`, and the daemon's `DaemonSetting::DesktopNotifications`
are new variants, which no earlier log holds. Round 2 adds `DaemonEvent::HarnessBlocked` and `HarnessUnblocked`,
`Incompatible::HarnessBlocked`, `Unfit::HarnessBlocked` and `Failure::Unusable`, new variants too: an earlier log
cooled a refused key off and tried it again, so whether it was mended since cannot be read from it, and its
harnesses are not blocked. `DaemonEvent::HarnessStillBlocked` (2026-12-02) is a new variant: a log from before
it reads as before, and a key it holds refused is not listed until it has lasted the limit with this build, or
is cleared by its first try that works. The builder's `HarnessUnblocked` lines in an earlier log read as they
did. "Waited too long" and "drivers failed" are derived from events every build wrote (a
deadline job's firing, the failures), so an earlier log shows them too. `Project.paused` in the folded state defaults to not paused, and
`DaemonSettings.desktop_notifications` to on. The fold's two maps keyed by an enum are written as lists of pairs
in a snapshot, since JSON keys are strings.

## Scheduled jobs

**decided (owner, 2026-11-11)** The daemon runs scheduled jobs of its own. A job can wake an agent, and an agent
can wait for one.

**proposed** A job is a record in its project's log, or in the daemon's log for a routine that belongs to no
project, such as the end of a cool-off. It records who scheduled it, when it fires (once at a time, after a
delay, or on a repeat), and what it does then, which is one of three things:

| A job can | What happens |
|---|---|
| Wake an agent | A note goes to its inbox. An agent waiting on the job is woken by it, and an idle one starts work. |
| Delegate a task | A fresh task from the same description at every firing, as if the job's owner had delegated it. "Run the smoke tests every morning" is a repeating job of the chief that delegates to the QA lead. |
| Run a daemon routine | End a warm driver's warm period, end a cool-off, end a wait at its deadline, end a round of the objective at its time limit, and the builder's reflection schedule: a repeating job whose firing starts a reflection if there is anything new (R2). |

**proposed** An agent schedules jobs with `schedule`, for itself and for its own children, the agents it may
delegate to. The builder asks the chief for one, and can cancel any job an agent scheduled. The daemon schedules
its own routines. A repeat is a fixed interval from a first time, not a calendar rule. A repeat shorter than a
set minimum is refused, and a repeating job that wakes agents is an action the gate classifies as spend.

**proposed** One clock in the daemon fires every job, so everything time-based in x100 takes one path: it is in
the log, it survives a restart, and in tests it runs on a fake clock that the test moves by hand. The one timer
that is not a job is stall detection on a running driver, which `x100-drivers` keeps on the same clock. A job
that fell due while the daemon was stopped fires once when it starts, however many times it was due. A job's
`Fired` is appended under the same lock as the project's other writers hold while they read, decide and append
(`Scheduler::writer`), so no job fires between a writer's read and its append. Without it, a driver's end, which
cancels its warm period's job in the same append, was refused whole when that job fired in between: the end never
reached the log, and the driver stayed live there after its room went back (tsk_01M8J21K21AWCJDCW1KP2QWSP6). While a project is
paused, its jobs wait, but for a warm period's end (see [What needs the builder](#what-needs-the-builder-pause-and-stop)).

A job firing costs nothing. The work it causes is charged as usual.

## Objective and rounds

**decided (owner, 2026-11-17)** A project may have an objective: a command the daemon runs on the project's main
branch, which prints one number. It runs where no agent can reach it, contained in a sandbox of its own, so the
command cannot read the builder's home, write outside its own scratch space or reach the network unless allowed.
Work goes in rounds. At a round's end the daemon merges what was accepted, runs the command, records the score
and the money spent so far as an event, and wakes the chief with the result. A round has a budget of its own.
This is items 1, 2 and 5 of "What x100 needs" in `docs/BENCHMARK.md`: Track A, the climb, needs a number scored
by something no agent can reach.

**proposed** How, as built in R1:

- **What an objective is.** `Objective` in `x100-core`: a command for `/bin/sh -c`, the directory it runs in
  relative to the checkout's root, whether higher or lower is better, the eval's time limit (up to six hours),
  a round's budget, optionally a round's time limit, and whether the eval has the network (off unless the
  builder turns it on; an objective stored before the field existed reads as off). The builder sets, changes
  and clears it, in Settings or with `projects.set_objective`. Only the builder sets it: the chief may propose
  one in the chat, and the builder decides. It needs a project that is set up, and a round's budget no bigger
  than the project's. A change holds from the next round. Clearing drops an open round. Neither is taken while
  a round is being scored, so a score is always of the objective its round ended under.
- **Contained.** Each run gets a sandbox of its own, made by the backend drivers use (bubblewrap or a
  container) and destroyed after the run: the copy of main read-write (its scratch space, with a `/tmp` of its
  own), the hidden directory read-only, the programs agents have read-only (the harnesses' installs and the
  daemon's `sandbox_programs`, so a toolchain the builder lists there is on `PATH` as it is for a driver), the
  system directories read-only, and a home of its own, which is its `HOME`. No credential and no proxy route.
  No network but loopback unless the objective turns it on; then the sandbox has the machine's network as the
  backend gives it (under bubblewrap the host's own, loopback included; in a container the runtime's), with
  everything else contained as before. Where `/etc/resolv.conf` is a link out of `/etc` (to `/mnt/wsl` under
  WSL, to `/run` under systemd-resolved), a network-on eval is shown that one file, read-only, so it can
  resolve names; an agent's sandbox is not. It shares nothing writable with any agent's sandbox: no worktree, git
  directory or login directory is in it, and the copy of main and the hidden directory are in no agent's. With
  the daemon's `run_without_sandbox` on, the eval runs uncontained, as drivers then do. With no sandbox to be
  had otherwise, it records `CouldNotRun` with the reason.
- **The number.** The score is the last line of the command's standard output with anything on it, read as a
  finite number, whatever the command's exit code, since a test runner usually exits non-zero when anything
  fails. A run records `EvalFailure::NoScore` with its exit code when that line is not a number, `TimedOut`
  when it passes its limit (it is stopped with everything it started), and `CouldNotRun` when main could not
  be copied or the command not started. None of these changes the best score.
- **Hidden from agents.** The daemon keeps a directory for the eval's hidden files, `objective/` in the
  project's store in its data directory, made readable by the builder's user alone. No agent's sandbox shows
  any of the data directory but its own home, so no agent can read or write it, nor the project's log, which
  holds the command. `read_log` and `search_log` never print the command: the objective is one of the events
  that `read_log` shows in words, and the words leave it out. The command gets `X100_HIDDEN` (the directory),
  `X100_CHECKOUT` and `X100_ROUND`, its sandbox's `HOME` and `TMPDIR`, and only `PATH`, `USER`, `LANG` and
  `LC_ALL` of the daemon's environment. With the daemon's `run_without_sandbox` on, drivers run as the
  builder and nothing is hidden from them.
- **A clean copy.** The eval runs on `git archive` of the commit the project's checkout has, extracted into
  `evals/<round>/main` in the project's store, and removed after the run. What agents do to their worktrees or
  branches while it runs is not in the copy. Submodules and files kept out of the archive by `.gitattributes`
  are not there, and dependencies are the command's to install, which needs the network turned on. The
  directory it starts in is resolved through any link and refused unless it is inside the copy.
- **The summary.** Agents get the score and the lines of standard output that start with `summary: `, at most
  20 of them and 200 characters each, with control and Unicode format characters (such as U+202E, which
  reverses the text after it) removed. Nothing else the command prints is
  kept: standard error is discarded and the rest of standard output read only for the score. So the suite's
  contents reach an agent only if the builder's command marks them, and then no more than 4,000 characters a
  round.
- **A round's boundary.** A round ends, in the same append as its cause, when the chief's report on the
  builder's task is closed (`RoundEnd::Reported`), when a charge takes the round's spend to its
  budget (`Budget`), or when its time job fires (`Time`). What is on main at the boundary is what was accepted:
  each task landed on main as its delegator accepted it, and the chief's report closes the builder's task. A round
  that ends by budget or time merges nothing the chief has not reported, and is scored on main as it stands,
  so the chief's start pack and its task tell it to report before the budget runs out. Work in flight is not
  stopped: a turn running at the end finishes and is paid for by the round that ended, and tasks carry on into
  the next round on their branches.
- **Between rounds.** From a round's end until its score is recorded, no turn starts (the router's rule 7
  answers `Incompatible::RoundOver`), and an open round whose spend has reached its budget starts none either.
  A turn is decided on what the log holds and written later by its driver's task, and another driver's charge
  can end the round in between, so the same rule is read again when the turn is written, under the project's
  writer. A turn held there is not written: the driver stays warm, its items wait, and the loop decides again,
  which queues the agent for the next round.
  An agent stopped by this and by no budget or capacity, even with other drivers left out because they are
  not allowed, run at no effort in its range or are on a blocked harness (`DriverWait::RoundEnd`), waits for
  a driver with no deadline and tells nobody, since its wait ends within the eval's time limit; the next round
  lets it go on. A deadline left by an earlier reason of the same wait is called off. The rules are checked in
  order, so an agent queued for a usage window when the round ends stays queued on the window, and waits on the
  round only once the window has reset. A reason other than the round's end that follows a wait on it alone is
  told as a new wait would be.
- **The score event.** `RoundEvent::Scored(Scored)`: the commit scored, the outcome, the best score so far in
  the objective's direction, the project's spend when it was recorded, the round's spend, how long the eval
  took and the public summary. Each one is a point of the curve of the best score against money, so the log
  alone draws it; `ProjectState::curve` does.
- **The next round, and the chief.** The score, the next round's opening (with its time job), a task of the
  builder's for the chief if it holds none (titled "Round N of the objective"), and `InboxItem::Scored` for the
  chief are one append, so the chief's turn on the score runs in the new round. The item names the round, and
  the round's record has everything a later reflection or team change needs: how it ended, the score, the
  best, the spend and the summary. The chief's start pack has an OBJECTIVE section with where it stands.
- **Exactly once.** The eval runs outside the project's writer lock, as a recording does, and its score is
  appended only while the round still waits for one. A daemon that stops mid-eval destroys the eval's
  sandbox; one that is killed leaves the sandbox's anchor written down with the drivers', and the next daemon
  stops it, and with it everything in the sandbox.
  When a project is attached, a round that ended and has no score is scored again from the start.
- **What the builder sees.** A section of the Budget tab, not a tab of its own: the curve's axis is money, and
  a round's budget is a line beside the leads' and the lab's. Settings has the objective's fields, Set and
  Clear, and the hidden directory's path.

**Events.** `ObjectiveSet { objective, hidden }`, `ObjectiveCleared`, `RoundOpened(Round)` and
`Round { round, event }` with `RoundEvent::{Ended, Scored, Dropped}`; `InboxItem::Scored { round }`;
`ProjectRoutine::RoundTime { round }`; `Incompatible::RoundOver(round)`. A log with none of them folds and runs
exactly as before.

**Not built, and not to be assumed.** Team changes between rounds by the chief itself are built by R3, in
[The chief reshapes the team](#the-chief-reshapes-the-team); reflection at a round's end is built by R2, in [Outcome signals and reflection without a button](#outcome-signals-and-reflection-without-a-button);
a run that stops by itself after a number of rounds (the project's budget ends it); more than one objective per
project; scoring anything but main.

## The benchmark runner

**decided (owner, 2026-11-17)** `x100-bench` drives an arm of `docs/BENCHMARK.md`'s climb from an operator script,
meters spend and collects the curve; the first task is the product build with a hidden acceptance suite (R4).

**proposed (R4, 2026-11-18)** How, in brief; `docs/BENCHMARK.md`, "The runner, as built in R4", has the whole:

- **A client, not a part of the daemon.** For an x100 arm the runner starts a daemon of its own on the run's
  directory (on the fake harness, with the fake clock and a fixed seed) or attaches to one (`--attach`), creates
  the project with the arm's settings, sends the brief, and watches the project's state. Nothing in the daemon,
  the protocol or the core changed for it.
- **The objective it sets** runs `x100-bench score`: a copy of the runner, shown to every sandbox through the
  daemon's `sandbox_programs` with the browser's directory, plays the suite from the hidden directory against
  the copy of main in headless Chromium, fresh app and page per scenario, and prints the failures' names as
  `summary:` lines and the number passed last.
- **The operator** answers R8's list by the task's script, and a kind with no rule ends the run as blocked. The
  run ends at its budget when R1's and R8's project budget is reached, no agent is at work and no round waits
  for its score; idle, on the wall clock, or failed otherwise.
- **The review settings.** **proposed (R4 round 3, 2026-11-19)** Both x100 arms state R7's settings: no merge
  waits for the builder and no check command, so the score is the objective's eval alone. The list's kind for a
  check that could not run is one the operator's script can name (`check`), and the runner's matches on the
  list's kinds have no wildcard, so a new kind fails its build.
- **The setup pause.** Once the chief has set the project up, the runner pauses it (R8), sets the objective, puts
  the suite in the hidden directory and resumes, so no round ends before the suite is there and every arm's
  round 1 starts with the chief holding the brief's task.
- **Solo** runs one harness through `x100-drivers` in an `x100-sandbox` sandbox, and scores each turn's commit in
  a sandbox of its own, as the daemon's eval would. **proposed (R4 round 2, 2026-11-19)** Its way out is built as
  an x100 driver's from the daemon's own pieces: the provider's key in a vault of the run's own and a reference in
  the agent's environment, the vault's proxy as the sandbox's only way out, and every request but the provider's
  put to the gate's rules at the operator's level, with the operator's script answering what would wait.
- **The scorer waits on the page, not the clock.** **proposed (R4 round 2, 2026-11-19)** Each page carries a
  watch of its requests in flight, short timers and last change; a step that acts waits for the page to have
  nothing in flight, and a check fails only once the page is idle without it. Each eval's apps get ports below
  the system's own range, held by file locks every eval honours, and each eval a directory of its own for the
  browser's profile and temporary files.
- **What it reads back** is the folded state and the log: the rounds' scores and spend, the team at each round's
  opening (the log folded to it), `team_history`, reflections and signals, the chief's rating, and the usage
  windows.

## Sandbox

**decided (owner, 2026-11-11)** Containers or bubblewrap, and it has to perform well.

**proposed** Two backends behind one trait. Bubblewrap is the default on Linux and under WSL: it needs no daemon
and starts in milliseconds. Containers are the default on macOS, where bubblewrap does not exist, and an option
on Linux. Performance is part of the acceptance check: record the time to create a sandbox, the time to start a
command in one, and the overhead on a build, for each backend.

| Option | Isolation | Cost |
|---|---|---|
| Containers (Docker or Podman) | Good, well understood | Needs a container runtime installed |
| OS sandboxing (Landlock and seccomp on Linux, Seatbelt on macOS) | Good, no dependency | Different code per OS, none for Windows |
| MicroVMs | Strongest | Heaviest, Linux-first. Out of scope for v1. |

**proposed** One sandbox per agent, holding a git worktree of the project on its own branch, which starts from
its parent's branch, or from the project's main branch for the chief. Work reaches the project by merging branches
up the tree as tasks are accepted (see [Delegation](#delegation-the-inbox-and-waiting)).

**proposed** The sandbox belongs to the agent, not to a driver. Every driver the agent has runs in it, so a
driver that takes over finds the files as the last one left them. Processes the last driver started in the
background, such as a dev server, belong to the sandbox and keep running through a handoff. Destroying the
sandbox stops them. A harness stops its own background commands when it stops, so such a process is started with
the daemon's `start_process` tool, which runs it in the sandbox outside any driver.

**proposed (2026-11-28)** Stopping such a process returns once it, and everything it started, has ended inside,
so a server stopped there no longer answers and its port is free for the next. A container runtime does not end
what an `exec` started when that `exec`'s client dies, so on containers the helper's `exec` on the host ends the
command through the helper's `kill` inside, which returns only when the helper's `run` has ended it. The stop
signal reaches the runtime's client too, so `exec` stops whether it sees the signal or the client dying of it
first. The host gives `exec` up to 26 seconds (`helper::STOP_TAKES` and one more) before it kills it, rather than
bubblewrap's 3: a runtime under load can take seconds to start the `kill`, and killed before then, `exec` leaves
the command running in the container. `x100-sandbox --test container_stop` checks this on a stand-in runtime,
which runs each `exec` on the host and, like Docker and Podman, does not end it when its client dies.

**proposed** A sandbox has no network of its own. Sandboxes reach the outside only through the vault's proxy,
which is what makes the next section true, and a harness's own traffic to its provider takes the same route. The
backend maps endpoints into the sandbox: the daemon's tool address, and for each driver its own route on the
vault's proxy. Neither harness takes a Unix socket for either, so on both backends the helper that anchors the
sandbox listens inside at each endpoint's own loopback address and carries every connection over its standard
input and output to the daemon, which connects it on the host. A container runs with no network at all. A route
carries the driver's token, relays the hosts a terminal program's login needs untouched, intercepts every other
host, and refuses the host machine's loopback. (2026-11-18) A driver's addresses, its route and any its harness
maps, such as Claude Code's hook server, stop listening inside when the driver ends, and a process's route when
the process does: the host may give the same port to the next route, whose mapping must find it free inside. The
tool address stays for the sandbox's life.

**decided (owner, 2026-11-14)** An agent can make a server it runs reachable by the builder on the builder's
machine. The tunnel then carries connections the other way too, for declared ports only, and only on the host's
loopback.

**proposed** How:

- **The call.** `start_process` takes an optional `port`, the port the server listens on inside the sandbox. A
  port belongs to a process rather than to a tool of its own, so that whatever ends the process closes the port,
  and a port no process serves cannot be opened.
- **The mechanism.** The daemon listens on a free port of 127.0.0.1, never another address, and for each
  connection asks the helper over the tunnel to connect to that port on the sandbox's own loopback, IPv4 first,
  then IPv6. Only the daemon can ask. It is the same on both backends, since both use the tunnel: a container
  with no network cannot publish a port, and a running container's published ports cannot change. Two sandboxes
  serving the same port get different ports on the host.
- **Lifetime.** The listener and its connections close when the process ends by itself, is stopped, or goes
  with its sandbox. A driver's end does not close it: the process outlives drivers, and so does its port.
  Sandboxes end with the daemon, so after a restart nothing is re-opened.
- **The record.** `PortExposed` (the agent, the process, the port inside and the address on the host) follows
  `ProcessStarted`, with `PreviewSet` to the address, so the Preview tab opens it. The process's
  `ProcessStopped`, whatever ended it, ends the exposure, and the fold clears a preview at that address. A
  process that exits by itself is recorded as `Exited` with its code. A daemon that was killed records its
  processes as ended with their sandboxes when it starts again, which clears the preview the same way.
- **The gate.** A start with a port is the row `tool.start_process.exposed`: low risk, since nothing beyond the
  builder's machine can reach the address. A command row still outranks it. At "Every decision" it waits like
  any other action, and nothing listens until it is approved.
- **What the agent is told.** The reply carries `address`, and the guide, the tool's description and the start
  pack's list of running processes say that this address, not the sandbox's own localhost, is the one to give
  the builder.

**proposed** Inside its sandbox a harness's own permission prompts and its own sandbox are off. A command runs
without asking, because the sandbox is what contains it. The desk still gates x100's own tools and merges.

**proposed** At start the daemon makes and destroys one sandbox to prove it can. If it cannot, every harness is
passed over with the reason and no driver starts. The daemon setting `run_without_sandbox`, off by default,
marked unsafe in Settings and asked for before it turns on, lets drivers run uncontained as the builder.
Sandboxes end with the daemon.

**As built (2026-11-28).** No sandbox shows the daemon's socket or its data directory, so nothing run inside can
speak the daemon's protocol: the builder's own tools are kept from agents by the tool catalogue, and this is the
other half. A sandbox's own directory is under the data directory's `sb`, and the proxy's public certificate
(`vault/authority.pem`) is shown to a sandbox that has the proxy; a lab run's checkout is under the data
directory too. Nothing else of it is shown. `x100d --test daemon_socket` runs one probe from inside an agent's,
a preview's, a check's and a lab driver's sandbox, through a real daemon: the socket is not at its path,
connecting there fails, no socket anywhere the sandbox shows has the daemon socket's device and inode, and no
file of the data directory is listed outside `sb`, the sandbox's working directory and the certificate. The same
probe run on the host finds the live socket and connects. With the data directory added to any one kind's
programs, that kind's probe connects to the daemon and the test fails.

**The builder's toolchain (ADD-29, 2026-11-28).** The same four kinds of sandbox are told where the builder's Rust
toolchain and registry are, which each shows read-only: `CARGO_HOME` and `RUSTUP_HOME`, before the project's own
variables (see [A repository x100 did not create](#a-repository-x100-did-not-create), Disk). The same test gives
its daemon a stand-in builder's home and checks from inside each kind that both name it, that its files are
seen there, and that a file written there never reaches it. Each kind's `cargo` is also the build slots' shim
(see Disk, there): with the test holding both slots on the host, a build inside waits, a `--version` does not, and
no slot can be written.

### What a sandbox shows of a login

**proposed (the builder's direction, 2026-11-28: the least a harness needs, read-only where possible, only the
files it must write, never another harness's login, never other agents' session history)** A terminal driver's
program needs its login to run, and rewrites it when the token refreshes, so the login cannot be read-only. Each
harness names the files of its login directory its program needs (`Harness::login_files` in `x100-drivers`), and
a sandbox shows those and nothing else of any login (`login_view` in `x100-orch/src/sandbox.rs`):

- **One login, the driver's own.** A sandbox shows the login of the harness its agent's driver runs on, and
  none of another harness's or another account's. A sandbox made for one login is made again when the agent's
  next driver runs on another login, or on none, and the processes in it end with it, as when the project's
  shown paths change. A lab run's sandbox shows the login of its own driver.
- **The token file alone, in a directory of the agent's own.** For Claude Code `.credentials.json`, for Codex
  `auth.json`, for Antigravity `antigravity-oauth-token`. The sandbox's own directory holds, beside its home and
  out of the agent's reach but through the bind below, a directory of the agent's own for the login,
  `logins/<harness>`, and the builder's token file is bound read-write into it. Nothing the daemon makes or binds
  there is followed through a link: a link or a file in the way, as an agent could leave in a sandbox directory
  that outlived its sandbox, is removed first (`real_dir`), and the session file is read only while it resolves
  inside that directory and is not itself a link. Claude Code's `$HOME/.claude` links to it (Codex's `CODEX_HOME` and Antigravity's home link the token file
  in it), so the sessions, prompt history, file history, backups and the
  rest that Claude Code writes beside its login are the agent's, kept while its sandbox is, and the builder's
  own history is never inside. The daemon reads the session file there (`LoginPlace::here`). Claude Code 2.1.332
  renames a new file over its credential on a refresh, gets `EBUSY` over a mount point, and then writes the file
  in place, which reaches the builder's file. That is read from its code; no refresh has been observed. Inside,
  the directory is at `logins/<harness>/login` under the daemon's sandboxes directory, the same path in every
  sandbox on that login, and that `logins/<harness>` is shared by them, so the refresh lock Claude Code makes
  beside its directory (`login.lock`) is one lock for every agent on the login. The lock it makes inside its
  directory is the agent's own, and neither is shared with the builder's own Claude Code outside x100.
- **The one thing agents on a login share** is that directory, `logins/<harness>` under the daemon's sandboxes
  directory, read-write in each of their sandboxes, for the lock. It holds the mount point `login`, empty on the
  daemon's side, and the lock while one is held. The lock cannot be narrower: Claude Code makes and removes it as
  a directory beside its own, so its parent must be writable. Whatever else is there when a sandbox on the login
  is made, a lock left standing past Claude Code's own 60 seconds included, the daemon removes and says so on its
  error output (`sweep_shared`). Between two sandboxes being made, an agent could leave a file there for another
  agent on the login to read: a channel between agents, carrying nothing of the builder's.
- **Codex and Antigravity fail at the first token refresh they attempt.** Codex 0.171 rewrites `auth.json` by
  renaming a new file over it, which over a file bound alone fails with `EBUSY` (seen with a dummy file); how
  `agy` rewrites its token was not seen, and a rename fails the same way. The directory around the file is not
  shown instead, since a sandbox that could write the builder's `~/.codex` could make a name there the builder's
  own Codex reads outside any sandbox (`config.toml`, `AGENTS.md`) and would see what that Codex writes later. The
  driver's failure says what happened and what to do (`failure::login_not_saved`): sign in again outside x100,
  since the provider may already have replaced the refresh token the builder's file holds. How often Codex
  0.171 refreshes was not found in its program. Hiding the token itself from the agent's commands needs the
  token out of the sandbox: the builder's long-lived token in the vault and a placeholder the proxy swaps, a
  follow-up that changes the decided "a terminal driver uses the builder's local login" and is the builder's to
  choose.
- **What stays.** The program reads its token, so a command the agent runs can read the token too: the
  exception under [Harnesses](#harnesses). x100 opens no file of a login.
  A driver run without a sandbox (`run_without_sandbox`) uses the builder's login directory itself.

`login_tests` in `x100-orch/src/sandbox.rs` checks the mounts a sandbox gets: the token file and the agent's own
directory, nothing else of the login or of another harness's, nothing for a harness on no login, and the shared
directory swept. `x100d/tests/sandbox_real.rs` runs the real `claude` and `codex` in sandboxes with dummy logins
and stand-ins for the builder's history, where they are installed, and checks that a command finds nothing of
another harness's login and none of the builder's history in any, cannot write either, and that Claude Code
writes nothing into the builder's directory. Not verified on macOS, nor on the container backend.

### What a sandbox shows of the repository

**proposed (the builder's direction, 2026-11-28: an agent cannot delete or rewrite existing objects, move
another agent's branch or main, or edit `.git/config` or hooks, and can still commit on its own branch, which the
daemon sees and merges)** Git on a linked worktree reads the project's git directory and writes its objects and
its branch's ref there, so a sandbox cannot be given those directories to write. Instead each worktree's branch
has a private store under `.x100/git/<branch>` in the project's folder (`Git::private_for` in `x100-store`), and
the sandbox (`x100_sandbox::git_paths`) shows, by plain binds that bubblewrap 0.6 and both container runtimes
make:

- nothing of the repository's own git directory but its objects, read-only, as the only alternate of the
  private ones. Git inside takes for the repository's common directory a git directory x100 owns, `common` in
  the store: the worktree's `commondir` is shown naming it instead. There are no mount points under the
  repository's `.git` that its own git removes or renames over: on 2026-11-28 something of the builder's packed
  the refs (`pack-refs --prune` removes an empty `refs/heads/x100`), which detached the read-write ref mount of
  every sandbox made before, so their agents could no longer commit inside;
- in `common`, read-only and written by the daemon alone: a `config` with only
  `core.repositoryformatversion`, `core.bare`, the few `core` keys that say how files are read, and
  `extensions`, so no remote's address is inside and no hook is, and a `user` of the branch's own
  (`x100 <agent> <agent@x100.localhost>`), since a sandbox shows none of the builder's git config and a plain
  `git commit` inside failed without one (2026-11-28); `HEAD`; `info/exclude`; and a `packed-refs`
  holding the repository's refs but the agents' branches, x100's checkpoints and the builder's own stash,
  written again before and after each of the daemon's git runs (`packed_view`), so main and tags move inside
  as they move outside. The stash is the builder's uncommitted work; shown with no reflog of it, it also made
  `git stash` inside take it for a broken stash and try to delete it, which the read-only common directory
  refused, so every `git stash` failed (2026-11-28);
- `common/objects`, read-write, whose `info/alternates`, read-only, names the repository's objects. Git inside
  reads every object and writes new ones privately, and no existing one can be removed or rewritten;
- `common/refs` and `common/logs`, read-write, where the branch's own ref is, and `common/refs/x100`
  read-only, so x100's own refs, the checkpoints among them, cannot be moved. Another branch moved
  inside moves only the sandbox's own view of it;
- the worktree's administrative directory read-write, for what git writes there (its index, `HEAD`, `ORIG_HEAD`,
  `logs/`, a rebase's state), but the files that say which repository the worktree belongs to (the worktree's
  `.git`, the directory's `gitdir`, and its `commondir` as shown) and its per-worktree configuration
  (`config.worktree`, made an empty file of its own, whatever was there) read-only. Each must be a file of its
  own, never a link, or no sandbox is made over the worktree, since a bind follows a link.

What git inside can and cannot do with refs (bubblewrap contract test
`everyday_git_that_writes_refs_works_inside`): `stash` push, list, pop and apply, a new tag, a new local branch,
`reset` and `rebase` work, and none of what they make reaches the repository but the branch the daemon takes.
Deleting a ref does not: git 2.34 takes `packed-refs.lock` in the common directory for every deletion, even of a
loose ref, and that directory is read-only. So `git tag -d`, `git branch -d` and `git stash clear` fail with
"Read-only file system"; `reset --hard` and `rebase` do their work but print that error when they remove their
own pseudo-refs; and dropping or popping the last stash entry empties the list but leaves `refs/stash`, so a
`git stash apply` after it applies the dropped entry again. Making the common directory writable, with each file
the daemon writes bound read-only on it, would let loose refs be deleted; it is not built, and waits for a
decision, since it lets an agent add files there.

**What a reviewer sees of another agent's work** (bubblewrap and container contract test
`a_reviewer_reads_its_workers_reported_commit_inside`). The `packed-refs` view leaves out the agents' branches,
so a lead's sandbox cannot name its worker's branch: on 2026-12-02 a lead told "my branch" found nothing, sent
the work back asking for the files, and then accepted the same claims unseen. Every committed object is readable
all the same, the worker's commits among them once the daemon has taken them, so a commit named by its id is
there: `git show <id>`, `git diff <main> <id>` and `git archive <id> | tar -x -C <scratch>` work inside, and the
last is how a reviewer runs the work. `git worktree add` does not, since it writes to the read-only common
directory, and `git checkout <id>` in the reviewer's own worktree moves its own `HEAD` off its branch, which the
daemon then refuses to commit. So the report names the commit (see [Review: the merge request in the report, and
coverage](#review-the-merge-request-in-the-report-and-coverage)), and no branch is added to the view.

**The daemon's commit of a worktree** (`Git::commit`) runs one at a time per worktree in the daemon, so a report
and a handoff that commit the same worktree in the same second make one commit and no error. Before, the second
found nothing left to commit, which git says only on its standard output, and the error carried only standard
error, so it read "could not commit …: " with nothing after it (log #24730). A `git commit` that fails while the
index then matches `HEAD` is no commit, since the agent's own git may have committed what was staged. Every git
error the store reports carries what git said on standard error and then standard output, with each URL in it
and in the command cut as egress lines are: no user information, and no path segment that looks like a secret.

The daemon's git takes what the sandboxes wrote before it reads or moves a branch (`Git::sync_in`): for each
private store whose ref moved, the objects its new tip names that the repository lacks go through `pack-objects`
into `index-pack --strict`, which computes every object's name from its content, then the tip must resolve with
the repository's objects alone, then the branch moves, by a fast-forward only. A tip that fails any of it, an
object whose content is not its name among them, leaves the branch where it was and is written to the daemon's
error output. A branch the daemon moves itself, by a merge into the worktree, is written back to the private ref
(`Git::sync_out`) unless the sandbox moved it meanwhile. Before it commits a worktree it takes the objects the
worktree's index names that only the private store has, and it refuses to commit, merge or land in a worktree
whose `HEAD` no longer names its own branch, which would otherwise move main, or whose `.git`, `commondir`,
`gitdir` or `config.worktree` is a link, or whose `config.worktree` is not empty. What it reads of a store, a ref
above all, it reads only from a file of its own, never through a link, and never repeats what a ref held; what it
writes there, it writes by a new file renamed over the old, which replaces a link rather than writing through it.
Every git x100 runs also has `gc.auto=0` and `maintenance.auto=false`: x100 never packs the builder's repository
itself. Every git x100 runs has `core.fsmonitor` and `core.hooksPath` off on its command line, which no
configuration overrides: a `core.fsmonitor` planted in a worktree's configuration ran its program outside the
sandbox under x100's own git on the base commit (`a_planted_fsmonitor_runs_nothing_outside_the_sandbox`). A
filter, diff or merge driver a worktree's `.gitattributes` names is defined only in configuration (the
repository's, read-only inside, and the builder's own global and system files, which no sandbox shows), so an
agent can pick among the builder's own drivers, such as git-lfs, and not name a program of its own.

A tip that does not follow the branch, because the agent rewound or rewrote its own branch inside, is not taken,
and not dropped unsaid: the next commit of the worktree, at the agent's report, is refused with words the agent
gets back, naming the branch's tip and how to put the work on top of it (`git reset --soft <tip>` and a new
commit). The daemon's error output says it once per tip.

**proposed (2026-11-29, T-091)** The daemon never makes the commit that throws merged work away. Before it
commits a worktree, at the agent's `delegate` or `report` (`branches::commit`, `commit_task`), it asks git which
files the commit would put back as they were before a merge into the branch (`Git::undone_merges`): for each file
the commit changes, the latest of the branch's last 100 first-parent merges that changed it, if nothing changed it
since and the worktree has it as it was before that merge. Any such file refuses the commit and the call, with
words naming the files and merges, how to keep the work (`git checkout HEAD -- <files>`), and that a revert meant
on purpose is the agent's own commit to make, saying why. When an accept lands on a delegator whose worktree would
undo merged work, the worktree is left uncommitted and the merge lands on the branch as committed. Before, a lead
whose worktree was reset to an older commit had that reset committed as `x100: work of <agent>` at its next call
or at the landing of a worker's accept, and the merge it undid was gone from the branch without a word, as
keep-session nearly was from Tech's (`undone_merge`). An edit that changes a file a merge brought, rather than
putting it back, is the agent's own work and is committed as before.

**proposed (2026-12-02)** The daemon's own commits leave out dependency folders and build output, whatever the
project's `.gitignore` says. Every commit x100 makes of a working directory (`Git::commit` for an agent's or a
task's worktree, a checkpoint's tree, an undone-merge check's tree and the first commit of a folder x100 opened)
stages with `git add -A -- . ':(exclude,glob)<pattern>'…` for each pattern of `x100_store::git::LEFT_OUT`:
`node_modules`, `bower_components`, `target`, `.venv`, `venv`, `__pycache__`, `*.pyc`, `.pytest_cache`,
`.mypy_cache`, `.ruff_cache`, `.tox`, `dist`, `.next`, `.nuxt`, `.svelte-kit`, `.turbo`, `.parcel-cache`,
`.gradle`, `coverage`, `playwright-report` and `test-results` at any depth, and `build` at the top only, since a
folder of that name further down is as often source (a Rust module, a Gradle convention). A pathspec of the
daemon's own command, not an exclude file: `.git/info/exclude` and `core.excludesFile` would change the agent's
own `git add` too, which stays as it was, and the private store's configuration is the agent's to read. A file
already tracked under one of them keeps what was committed of it until an agent commits a change itself. Why: on
2026-12-02 an agent's driver ended before it had written a `.gitignore`, and the daemon's commit of its worktree
took the 6,536 files `npm install` had put in `node_modules` (75 MB), which every later branch of that project
carried. `x100-store --test git`'s `the_daemons_commit_leaves_out_dependencies_and_build_output_with_no_gitignore`
commits and checkpoints a worktree holding `node_modules`, `target` and the rest with no `.gitignore`: neither
holds them, `src/build/mod.rs` is kept, and the agent's own `git add node_modules` still stages them.

The check first takes the sandbox's tip (`Git::sync_in`). A tip the daemon refuses, because it does not follow the
branch the daemon holds, is the refusal the commit would give, and the check returns it. It never compares the
worktree with the daemon's older tip, which still holds what the sandbox dropped (T-184, `undone_merges`'s test
`a_sandbox_tip_that_does_not_follow_its_branch_is_named_not_compared_with_the_old_tip`). A worktree that follows its
branch is compared as above, so a merge's own deletions commit (`a_worktree_following_its_branch_commits_after_a_merge_deleted_files`). On the fake harness, a lead whose worktree follows a merge that deleted a file reports without a refusal (`undone_merge`, `a_lead_that_follows_a_merge_which_deleted_a_file_reports_without_a_refusal`). A worker's uncommitted deletion of a file a merge brought is still refused as an undo; committing the deletion itself is not.

A worktree can name a topic branch that resolves only in its sandbox's private refs. Before comparing
files for a daemon commit, x100 verifies that the worktree's HEAD names a commit in the daemon's view.
An unresolved HEAD stops the comparison. A turn on that worktree starts with the path, symbolic HEAD
and expected branch in its input. Preparation leaves the checkout, index, refs and uncommitted files
in place for the agent to repair. A refused sandbox import still takes precedence in the commit check.

The cost, measured on this repository (45 branches, 665 commits) in an agent's sandbox on a loaded machine, 20
worktrees each with a private store: a checkpoint takes about 24 ms against 11 ms with no store, 43 ms when the
store has a new commit to take in, and a `resolve` 2.5 ms against 1 ms. The taking walks only what the
repository's refs do not reach. If it shows on a large repository, the next step is to take the work in only
where a branch is read for a report, a merge or a diff, rather than before every read. A preview's sandbox, over the
builder's checkout, shows none of its `.git` and none of `.x100/`, and the daemon reads the preview's log only if
it is a file of its own, since what it reads there goes back to the agent.

What this leaves: every committed object of the project is readable from every sandbox, other agents' committed
work included, and so is `packed-refs`. Without a sandbox (`run_without_sandbox`) a driver writes the
repository itself, and its worktree's private store, if a sandbox left one, is taken and removed.
`x100-sandbox --test contract git_inside_cannot_touch_the_repository` checks the wall on bubblewrap, and
`x100-store --test git` the taking. Not verified on macOS or on the container backend.

## A repository x100 did not create

**decided (owner, 2026-11-17)** x100's own repository is a project in x100, and its chief, leads and workers do
the roadmap's work under the rules in its `AGENTS.md`. The how below is **proposed (R12, 2026-11-19)**, the design
as built in R12's first part, which found what stood in the way on the fake harness (`docs/STATUS.md`, R12).
`docs/DOGFOOD.md` is how the owner starts the real run.

**Opening a folder that holds a repository.** `projects.create` with `dir` has opened an existing folder since
M5; R12 states the rule and records it. `Git::prepare` adds what a worktree needs and nothing else: a repository
if there is none, a first commit if it has none, and the line `.x100/` in `.git/info/exclude`, never in
`.gitignore`. It returns what it added (`Added`), and the daemon appends `ProjectEvent::Opened(Opened)` after
`CodeDirSet`: the branch checked out, where it was, how many branches, the remotes, and what was added. The Log
says it in words. A folder with no branch checked out is refused, since the builder's tasks merge into that
branch, and asked before `prepare`, so a refused folder is left as it was. Beyond that:

- Agents' branches are `x100/<agent>-<task>` and their worktrees `.x100/worktrees/<a>-<t>`, the chief's
  `x100/<agent>` in `.x100/worktrees/<a>`, as for any project. Main is
  whatever branch the folder has checked out, whatever it is called (`branches::branch_of`, unchanged).
- A merge into main lands by a fast-forward of the builder's checkout (R7). Uncommitted work it does not touch
  stays; work it would overwrite makes git refuse it, and the merge goes back as a failed one does.
- No sandbox shows the builder's checkout: an agent sees its own worktree and the parts of `.git` its branch
  needs (`x100_sandbox::git_paths`), so uncommitted and ignored files, `site/` and `CLAUDE.local.md` among them,
  are out of every agent's sight. The git directory is shown read-only, with `config` replaced by a copy holding
  only what git needs to open the repository, so a remote's address is not visible (see [What a sandbox shows
  of the repository](#what-a-sandbox-shows-of-the-repository)).
- Nothing pushes. x100's own git runs have hooks off and a fixed identity, and no driver holds a credential for a
  remote.
- Git looks for the repository in the project's folder alone (`GIT_CEILING_DIRECTORIES`): a folder whose `.git`
  was removed is never taken for part of a repository above it. Before R12 it could be, and a test's project
  under this repository's `target/tmp/` left a worktree registered in this repository.
- Closing: x100 has no Close. The builder stops everything and removes the worktrees, the `x100/` branches, the
  `refs/x100/` refs and the exclude line by hand, which `docs/DOGFOOD.md` lists.

**The project's sandboxes.** `Settings.sandbox: SandboxSetup` (serde default: nothing), the builder's alone as the
fold enforces, set with `SettingChange::Sandbox`:

- `show`: host paths every sandbox of the project shows read-only at the same path, beside the daemon's
  `sandbox_programs`: each agent's sandbox, the check command's and the objective's. An agent's sandbox made
  before a change is made again at its next turn, on a new driver (R16, which also adds the paths the builder
  grants: [The builder's paths outside the project](#the-builders-paths-outside-the-project)).
- `env`: variables given to every command there: each harness's driver (through `DriverSpec.env`, which every
  harness puts last), a `start_process` process, the check command and the objective's command.
- `build_room`: below, under Disk.

Refused, by `SandboxSetup::check` in `x100-core` and again by the daemon on the real paths, links resolved in the
path and in the daemon's home: a path that is, holds or sits in one of `CREDENTIAL_PATHS` under the daemon's home
(cargo's `credentials` and `credentials.toml`, `.git-credentials`, `.config/git/credentials`, `.config/gh`, `.ssh`,
`.gnupg`, `.netrc`, `.npmrc`, `.pypirc`, `.aws`, `.docker/config.json`, `.kube`, the harnesses' logins, x100's own
data), so `~/.cargo` whole, `~/.config`, the home itself and `/` are refused; a path that does not exist; the
daemon's data directory or the project's own folder, or anything holding either; a variable x100 or a harness sets
(`HOME`, `PATH`, `TMPDIR`, the proxy and certificate variables, `CODEX_HOME`, `CLAUDE_CONFIG_DIR`, the harnesses'
telemetry switches such as `DISABLE_TELEMETRY` and `DO_NOT_TRACK`, any `X100_`); and
a variable whose name says it holds a secret (`TOKEN`, `SECRET`, `PASSWORD`, `CREDENTIAL`, `API_KEY`, `AUTH`, and
the like).

Why a project setting and not only the daemon's `sandbox_programs`: what to show is the daemon's knowledge of the
machine, but a variable such as `CARGO_HOME` is useless without the paths, and the build settings that keep a
machine standing (`CARGO_BUILD_JOBS`, `CARGO_INCREMENTAL`) belong to the project that builds.

**The builder's toolchain, shared read-only (ADD-29, 2026-11-28).** Never the whole of `~/.cargo`, which can
hold a registry token (`credentials.toml`) or a `config.toml` that carries one: `x100d --test daemon_socket`
plants both in a stand-in builder's home and finds `CARGO_HOME` holding only `bin`, `git` and `registry` from
inside every kind of sandbox. `~/.rustup` is shown whole; on this machine it holds the toolchains, `downloads`,
`tmp`, `update-hashes` and a `settings.toml` naming only the default toolchain, the profile and its version.
A daemon on real harnesses shows
`~/.cargo/bin`, `registry`, `git` and `~/.rustup` read-only in every sandbox (`x100d::contain::programs`), and
tells cargo and rustup where they are: every agent's, lab driver's, check's and preview's sandbox, and every
process an agent starts, gets `CARGO_HOME` naming the `.cargo` and `RUSTUP_HOME` naming the `.rustup` it shows
(`sandbox::toolchain_env`), given before the project's own variables, which win. Each driver has a home of its
own, so before this every new driver fetched the registry and installed the toolchain again into it: about 5 GB
and some minutes each time. Only the builder's own cargo and rustup write them, so nothing an agent compiles from
them was written by another agent. Read-only has a cost: a crate the builder's registry lacks cannot be fetched
into it, and cargo fails on a read-only file system. An agent that adds a dependency builds with
`CARGO_HOME=$HOME/.cargo`, a registry of its own fetched through the proxy, and once that dependency reaches main
every build waits for the builder's own `cargo fetch` (or any build of main). Not built: the daemon fetching for
the builder, which would be a request out on the host driven by what an agent wrote in `Cargo.lock`.

**The shared Node and Playwright (proposed, 2026-12-02).** On 2026-12-02 every agent of a benchmark project
that tested a page spent its first minutes installing a browser: a sandbox's `node` was the first on the
daemon's `PATH`, an `nvm` default of v14 on the builder's machine, too old for a current Playwright, so one agent
installed Playwright 1.20.2 and an old Chromium, its evaluator installed Chromium again, and on Haiku Playwright's
installer failed outright. Every sandbox (an agent's, a lab driver's, a check's, a preview's and the
objective's) now shows read-only, and is given first on `PATH` (`Sandboxes::build_env`):

- **A Node, found on the machine.** The newest of an even major, the long-term-support line, else the newest,
  among every `node` on the daemon's `PATH` and every install under `nvm`'s folder (`$NVM_DIR`, else `~/.nvm`),
  none older than 18 (`x100_sandbox::toolchain::find_node`; `nvm`'s are read by their folders' names, so
  finding them starts no program). Found, not a setting, because the builder's machine already holds the
  right one and the daemon's own `PATH` order is an accident of their shell. The setting is the one there is:
  a folder holding `bin/node` that the builder lists in the daemon's `sandbox_programs` ("Also shown to every
  sandbox") is the Node instead, the first there is, read at each sandbox's making.
- **x100's Playwright, installed by the daemon.** `playwright` and `@playwright/test` at the version pinned in
  `x100_sandbox::toolchain::PLAYWRIGHT` (1.64.1), installed with the found Node's npm into
  `x100/toolchain/playwright-<version>` in the builder's cache folder (`$XDG_CACHE_HOME`, else `~/.cache`;
  `~/Library/Caches` on macOS) laid out as an npm global prefix (`bin/playwright`, `lib/node_modules`), with
  `--ignore-scripts`, then `playwright install chromium` with its browsers in the
  builder's own Playwright cache (`PLAYWRIGHT_BROWSERS_PATH` if the daemon has one, else `~/.cache/ms-playwright`,
  `~/Library/Caches/ms-playwright` on macOS), where the builder's own Playwright keeps them, so a build already
  there is not fetched again. A package and its browser come together or not at all: a browser alone leaves
  agents installing a package of another version, which looks for a browser build that is not there. A daemon on
  real harnesses with a Node and no ready Playwright installs it on a thread of its own at start
  (`x100d::contain::prepare_shared_toolchain`); one on the fake harness fetches nothing. In the cache rather than
  the data directory, so every daemon on the machine, each benchmark run's fresh one among them, installs it once,
  and nothing of a data directory is shown for it. The package goes into a folder of the installing process's
  beside its place and is renamed in, so a daemon stopped halfway leaves nothing taken for ready, and two
  installing at once each end with the one that landed first. Ready means both packages at the pinned version and
  the `chromium` and `chromium-headless-shell` builds its `browsers.json` names complete
  (`INSTALLATION_COMPLETE`). Prefixes of other versions are left, since another x100 build on the machine may
  use one. The version is pinned in x100's source, so what the daemon fetches as the builder is never chosen by an
  agent; this is not the fetch for agents the Rust paragraph above declines. Sandboxes made before it is ready
  keep what they show and are not told of it (`Sandboxes::toolchain_in` gives a sandbox only the parts it shows).
- **The variables.** `NODE_PATH` (its `lib/node_modules`, so `require('playwright')` and a test file's
  `@playwright/test` resolve from any folder), `npm_config_prefix` (the prefix, so `npx playwright` finds the
  installed one before it fetches, and `npm i -g` fails at once on the read-only prefix as it already did on a
  read-only Node install), `PLAYWRIGHT_BROWSERS_PATH`, and `PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD=1` so an older
  package's install script does not try. All given before the project's own variables, which win.
- **What the agent is told.** The start pack's working-directory section carries one line
  (`Toolchain::note`): the Node's version and that it is first on `PATH`, and that Playwright of the pinned
  version and its Chromium are installed, that `npx playwright test`, `require('playwright')` and
  `@playwright/test` work from any folder with no download, not to download browsers, and to name exactly that
  version in a `package.json`. A part a sandbox does not show is not named.

Limits: `npm i playwright` in a project still fetches the newest package through the proxy, which then finds no
browser of its build, hence the line naming the version. An ES module's bare `import 'playwright'` does not read
`NODE_PATH`; `npx playwright test` and CommonJS do. The container backend shows the same host paths, which hold
Linux programs only on Linux (not verified on macOS). Tests: `x100-sandbox --test toolchain` runs the daemon's
own preparation on this machine, then in a bubblewrap sandbox with no network and no `node_modules` runs the
found Node, requires the package, launches its Chromium, reads a page's title, and has `npx --offline playwright
--version` name the pinned version; without bubblewrap, a Node or a Playwright it fails naming them unless
`X100_SKIP` names `bubblewrap`, `node` or `browser`. `x100d --test toolchain` starts a daemon on the fake harness
with stand-in `nvm` installs (v14, v40, v41) and a stand-in ready Playwright in a stand-in builder's cache: the
chief's sandbox runs v40 first
on its `PATH`, is given the variables, sees the browsers, and its start pack names both.

**Disk.** Two rules:

- **A build room per agent.** With `build_room` set, a driver of the project starts only while the disk has
  `disk_needed(floor, build_room, live)` free: the daemon's `disk_floor`, and the build room once for the new driver
  and once for each of the project's live drivers, each of which may be building and has not yet written all it
  will. Refused, the agent is queued with `Incompatible::BuildRoom { free, needed, builds }`, a capacity reason
  like `DiskLow`, and tried again as room frees. A check waits for the floor and one build room. With a build room
  of 70 GB and the floor of 50 GB, four builds need 330 GB free.
- **Build output goes when the work has merged.** When an agent's merge lands and it holds no other task and runs
  no process, the files git ignores in its worktree (`target`, `node_modules`) are renamed into `.x100/trash/` at
  once and removed on a thread of their own (`branches::drop_build_output`). Its branch keeps the work, and its
  next task builds again, about two minutes for this workspace. What a killed daemon left in the trash goes with
  the next removal.

**Build slots (ADD-29, 2026-11-28).** At most two builds run at once in all of a daemon's sandboxes together, by
default: three workers' whole-workspace builds beside the builder's own drove this 32-core machine's load to 275,
and cargo inside a sandbox never saw the builder's own two-slot wrapper. A slot is a file, `slot0` to
`slot<n-1>`, taken with an exclusive `flock -n`, the same shape as the builder's wrapper, so the two can share
one folder. Three daemon settings, shown with the others in `daemon_settings`:
- `build_slots`, how many (2; 0 limits nothing);
- `build_slots_dir`, their folder (unset: x100's own, `sb/builds` in its data folder). Of a folder the builder
  names, every sandbox shows only `slot0` to `slot<n-1>`, each read-only, so nothing else kept there is seen.
  `daemon.set_setting` refuses a folder that does not exist, is not a folder, is a link or is reached through
  one; `/` or a folder at the top of it; the home or a folder holding it; anything in a `.git`; one holding or
  inside a credential location of the builder's, x100's data (but its own `sb/builds`) or a project's folder,
  its worktrees among it (x100d `build_slots` tests each);
- `build_memory_floor`, the free memory a build waits for once it has its slot (8 GB).
- `build_output_cap` (30 GB) and `build_cleanup_margin` (20 GB), the settings of the build output below.

At start the daemon writes `sb/builds/bin/cargo`, a shim that runs the cargo in `~/.cargo/bin`, else the first
on the daemon's `PATH` (`x100d::contain::build_shim`), and its own slots beside it. A sandbox that does not show
that cargo, such as a wrapper of the builder's earlier on the daemon's `PATH`, gets the one in `$CARGO_HOME/bin`,
the toolchain its setup names, else the next `cargo` on its `PATH` that is not the shim; with none the shim says
to show the toolchain and exits 127, as a missing command does. Before a sandbox is made, the daemon makes any of
`slot0` to `slot<n-1>` missing in the folder (`ensure_slots`), leaving the others as they are. Every agent's, lab
driver's, check's and preview's sandbox, and every process an agent starts, shows both folders read-only, with
the shim's `bin` first on its `PATH` and the slots, their number and the floor in `X100_BUILD_SLOTS`,
`X100_BUILD_SLOT_COUNT` and `X100_BUILD_MEMORY_FLOOR`, and the agent's lock in `X100_BUILD_LOCK`
(`Sandboxes::build_env`). For a command that compiles
(`build`, `check`, `clippy`, `test`, `bench`, `doc`, `rustc`, `fix`) the shim takes the first free slot and holds
it with `flock -o` while cargo runs. Inside it, it waits for the memory floor (not on a machine with less memory
than that in all), then runs cargo under `nice -n 19` and `ionice -c 2 -n 7`, or `taskpolicy -b` where there is no `ionice`, as
on macOS (not tried there); without them it runs cargo as it is. While every slot is held it says so
and tries again every two seconds. The held slot goes down as `X100_BUILD_SLOT`, so a cargo started under it
takes no second one. Anything else goes straight through, and so does `cargo run`, which would hold a slot as
long as the server it runs. `flock` needs only a read-only open, so an agent can take a slot but not remove,
replace or add one. Every compile counts, not only a whole workspace's: a build of `x100d` alone compiles nearly
all of it. A sandbox made before `build_slots_dir` changed shows x100's own folder and keeps taking those slots
until it is made again; the daemon's restart makes every sandbox again.

**No incremental data in sandbox builds (ADD-29, 2026-11-30).** `Sandboxes::build_env` also sets
`CARGO_INCREMENTAL=0` for every sandboxed process: an agent's, a lab driver's, a check's and a preview's. The
builder's disk alert of 2026-11-30 found the team's build output near 340 GB. Measured on one build of
`x100-orch` from a clean target: with incremental data the target was 2.07 GB, 0.71 GB of it `incremental/`, and
2.53 GB (1.17 GB) after one rebuild with `x100-core` touched; without it, 1.39 GB both times. A project that wants
incremental builds sets `CARGO_INCREMENTAL=1` in its sandbox variables, which are given after. The first build in
each sandbox after this change is a full one. x100d `daemon_socket` reads it from inside each kind of sandbox.
An agent builds into `target/t` inside its own worktree, not under `/tmp`: the short path keeps a rig test's
daemon socket under `SUN_LEN`, and a `/tmp` target makes the containment tests see a nested sandbox's own `/tmp`.

What it does not do:
- **It is cooperative.** An agent that runs `~/.cargo/bin/cargo` or `rustup run` itself, or unsets the
  variables, is not held. An enforced limit needs a CPU cgroup per sandbox, which bubblewrap 0.6 does not make
  and WSL2 without systemd may not offer.
- **One agent can hold every slot,** with long builds or a `flock` of its own, and stop the others building:
  lost time, not a crossed boundary.
- **The builder's own builds count only through the builder's own wrapper,** pointed at the same folder.
- **Not verified on macOS,** where a container backend's mounts cross a virtual machine and `flock` across it
  was not tried.

**Build output, measured and capped (ADD-29, T-228, 2026-11-30).** Two builds at a time still left the disk
filling: the builder's disk fell under the start floor with about 340 GB of the team's build output. So the
daemon watches what each agent's builds leave, in three steps.
- **Measured after every turn.** When an agent's turn ends the project loop walks its build output off the
  project's writer lock, on the blocking pool, and records the result as `BuildOutputMeasured` when it changed.
  It is a fact folded into the agent's record (`AgentRecord::build_output`): its cargo target directories with
  the disk each takes, largest first. The Team view's row, the app's agent row and the builder MCP's `team` say
  `builds 12.3 GB`, and `over the 30.0 GB cap` past the cap. The walk covers the agent's worktrees
  (`.x100/worktrees/<a>` and one for each task it ran at once) and each of its sandboxes' home and `/tmp`,
  to six levels, reading at most 4 million entries; past that the figure says `at least`. A cargo target is a
  directory cargo marked: a `CACHEDIR.TAG` that has the cache-directory signature and says cargo made it, or a
  `debug/.fingerprint` (`x100_orch::buildout::is_cargo_target`). Never a folder's name or size: a Java
  project's `target` is not one. It never follows a symlink, skips `.git` and `node_modules`, counts the
  blocks a file holds, and counts a file with several links once.
- **The cap.** `build_output_cap` (30 GB; 0 limits nothing). Past it the agent's next turn input carries a
  note that names each directory and its size and says to run `cargo clean` or remove them
  (`BuildOutput::over`). A directory that has gone since the measure, as a merge's removal of ignored files
  takes a worktree's `target`, is left out of the note, and the note with it when nothing is left over the cap.
- **Low-disk cleanup.** When free disk falls under `disk_floor` plus `build_cleanup_margin` (20 GB), the
  project loop, on its `room_recheck` beat (30 seconds), removes cargo target directories, largest first, and
  stops at the first removal that puts the disk above it. Candidates are only an agent that is idle or between
  tasks: not `Working`, with no driver that is not warm (mid-turn, starting or stopping), and no process of its
  own running (`buildout::idle_targets`). One cleanup runs at a time on the machine (`Shared::cleaning`). The
  candidates are chosen from the last measure, so each removal checks again, in this order
  (`buildout::remove`), holding what it checks:
  1. **The agent's building locks.** The cargo shim of the build slots holds `X100_BUILD_LOCK`, the file
     `.x100-building` in the sandbox's home, shared, for as long as a build that took a slot runs. The daemon
     takes it exclusively without waiting; a held lock refuses the removal, and a build that starts during one
     waits for it.
  2. **The agent is idle now, and stays so.** A lock knows nothing of a cargo that is not the shim, `cargo run`
     or a sandbox with `build_slots` 0. So the removal also claims the agent in the project's `Gate`
     (`buildout::Gate`): the project loop marks an agent busy, under the gate's mutex, at the moment it starts a
     turn on it, and the claim is refused for an agent so marked. While the claim is held the loop starts no
     turn on the agent (the turn waits and goes on when the claim is dropped), and the agent's state is read
     again from the log: not `Working` and no process. A turn that begins mid-cleanup therefore never loses
     its target, whichever cargo it runs.
  3. **The path is the agent's.** Inside its own worktrees, sandbox home or sandbox `/tmp` by a path with no
     link in it, and still a cargo target by what cargo wrote in it. Granted or shown folders are not roots:
     a sandbox's mounts of them hold nothing on the host side of its home.
  4. **Git tracks nothing under it.** The daemon asks git on the host (`git ls-files -z -- <dir>` in the
     directory's parent). A target someone committed is source as far as git is concerned and is never
     removed; where git cannot answer for a path in a worktree, it is left alone.
  Then it is removed. Source, refs, logs, the `.git` directory and any other folder are never named. Each
  removal is a `BuildOutputRemoved` event (agent, path, bytes) that the Log shows, and it takes the directory
  out of the agent's figure. A directory left alone for a reason the builder could want to know (tracked, the
  agent no longer idle, no longer a cargo target) is a `BuildOutputKept` event, said once for each directory
  and reason and not at every try. A running build is not said at all.
- **A missing lock file is safe.** `flock(1)` makes `.x100-building` when the first build that takes a slot
  starts, so a sandbox without it has had no such build, and nothing starts one afterwards without a turn or a
  process of the agent's, which the claim of step 2 holds back. The daemon never makes it: a file made in a
  home that is gone would be a stray. The lock covers only what takes a slot; the claim and the process check
  cover the rest.
Not verified on macOS. Not built: a limit that stops a build at the cap; the cap is a request to the agent, and
the cleanup is for what it did not heed.

**Decided against for now (ADD-29, 2026-11-28): a cache of compiled artifacts shared between agents' builds.**
- A shared Cargo build directory (`build.build-dir` or `CARGO_TARGET_DIR`) does not keep branches apart. Cargo
  names a workspace crate's artifacts without its path, so a second worktree took the first's `x100-core` as
  built (measured: 0.24 s, nothing compiled). Two branches would build into the same files, one at a time on
  cargo's lock, and a test could run the other branch's code.
- A cache agents write lets one agent plant code another runs: `sccache` keys an entry by its inputs and checks
  nothing of what is stored under the key. A read-only one filled by a trusted job is safe, but `sccache` copies
  each hit into the worktree's own `target`, so it saves time and not disk.
- Most of a worktree's `target` is its own linked executables, one per integration-test file (197 in this
  workspace, 39 in `x100d`), each holding the whole daemon and every dependency. No shared cache holds those.

What bounds the disk instead is the workspace's dev profile in its root `Cargo.toml`: line tables only for the
workspace's crates (file and line stay in panics and backtraces) and no debug info for dependencies. Full debug
info made one worktree's build and test of this workspace about 120 GB. The measurements are in `docs/STATUS.md`.
`CARGO_PROFILE_DEV_DEBUG=full` gives one build of the workspace's crates full debug info back. Not built: a quota
on a running build.

**Evidence of the checks.** The daemon's run of the project's check command is the evidence, not an agent's own run:
an agent's transcript shows what it ran, but a report can say anything. Each task's landing on main is checked on
the files that would land and the run is in the task's thread (`Said::Check`): the outcome with the exit code, the
time it took, and the last 200 lines within 16 KiB, which for cargo hold the summary of each test binary that ran
last and the list of every binary that failed. The reviewer reads it in the task's thread
and in Review beside the diff.

The whole of what the check printed is kept too (2026-11-19, **proposed**), since the end alone lost a failing test's
name in the R12 run whose command printed a line per test binary. The check's reader writes it to a file in the
check's work directory, outside its sandbox, up to `LOG_BYTES` (64 MiB) from the start with a closing line when it
stops there, while the end is kept as before. When the run is recorded, the bytes go into the project's file store
and the same append adds `FileAdded` with a `text/plain` file `check-<task>-<commit>.log` before `Checked`, whose
`CheckRun.log: Option<FileId>` names it (`#[serde(default)]`: a run stored before R12 has none). The file is
credited to the agent whose work was checked (`Party::Agent`), so the builder's comment on a line of it reaches
that agent as a comment on its recording does: `Party` has no daemon, and widening it would let a daemon be a
task's delegator. A pass reused for the same files names the earlier run's file. A run the log does not take
leaves no bytes behind unless another file holds the same. Review names the file under the check, in the app and
the terminal interface, and it opens in Files. A check that could not start has no log.

**The rules in `AGENTS.md` reach the agents.** No harness reads an instruction file of its own: Claude Code runs with
`CLAUDE_CODE_DISABLE_CLAUDE_MDS` and Codex with `project_doc_max_bytes = 0`, so that nothing of the builder's own
setup reaches an agent. Every start pack now carries the repository's `AGENTS.md` as committed on the project's
main branch, up to 16 KiB, under THE REPOSITORY'S RULES, for every position and every harness alike. What an agent
changes in the file counts once it is merged; what the builder has not committed does not count.

**Long commands.** A driver that waits on a command it started is taken over after six stall timeouts, thirty
minutes by default, and a real Claude Code driver ends a command of its own after ten minutes at most. The
workspace's test suite is longer than either in a sandbox. Nothing in x100 changes for it: the builder raises the
stall timeout, and a long suite runs with `start_process` or as the check.

## The builder's paths outside the project

**decided (owner, 2026-11-20)** Agents reach a file or folder of the builder's outside the project only once the
builder gives it: by naming it with `@` in a message, which grants it at once, picked with a file picker that can
choose a file or a whole folder; or by approving an agent's request. From then on every agent of the project can
read and write inside what was granted, within the sandbox. It replaces the fixed list of toolchain paths proposed
for R15. The how below is **proposed (R16, 2026-11-20)**, as built.

**A grant as data.** `x100_core::access::Grant`: the path where it leads with links resolved, file or folder,
`Access` (`read` or `read_write`), and `Given`, how the builder gave it: `Mention { message, written }` or
`Request { action }`, where `written` is the mention as the message wrote it, `@` and quotes included. Two stored
events, `ProjectEvent::AccessGranted(Grant)` and `ProjectEvent::AccessRevoked { path }`; `written` came in round 2
with `#[serde(default)]`, and a grant stored without it is folded as before. The fold keeps the grants in force
by path, with when each was made (`ProjectState::grants`, `granted(path, access)`), and the requests the builder
denied. It refuses a grant from anyone but the builder: a `Mention` must be appended by the builder, name a
message of the builder's to the chief, and be one of the mentions `access::mentions` finds in that message as
written (the fold cannot follow links or know the builder's home, so where it leads is the daemon's to check);
a `Request` must name an action the builder approved whose request is for that same path, kind and access. A revoke is the builder's alone too. An `@` grants read-write, as the owner
asked; an agent asks for read alone where it only needs to look, as for a toolchain, and the builder approves the
access it asked for.

**`@` in a message.** The body carries the paths, and `ChatSent.granted` answers with where each leads, links
resolved, in the order named. `access::mentions` reads `@/a/path`, `@~/a/path`, `@~` and the quoted `@"/a path"`,
at the start or after a space or an opening bracket, so `@chief` and an address are not paths. A mention without
quotes ends at the first space, and carries `longer`: what it reads as with each further word of its line, up to
the next `@`. Before the append the daemon looks at each: where one of the `longer` readings exists
(`x100_orch::access::ambiguous`), the message is refused naming it and its quoted form, since x100 cannot tell
which was meant; otherwise the path must exist and pass the line below, links resolved
(`x100_orch::access::look`). The grants are in the same append as `MessageSent`, after it and before the chief's
inbox item, so the chief's turn on the message has them, with a notice in the chat (`Route::DaemonToBuilder`) that
names where each mention leads, so a path taken by mistake is seen. One that cannot be granted refuses the whole
message, `rejected` with why, and nothing is sent: no agent is ever told of a path its sandbox does not show, and
the builder's draft stays in the box. The chief's input for the message says what its `@`s granted.
`access::mention` writes a path as a mention that reads back as that path and no other: as it is, or quoted where
it holds a space or ends in punctuation, and not at all where it needs quotes and holds one.

**Paths written plainly, and requests.** The daemon spots them (`access::spotted`: words from the root or from
`~`), and the chief's input for a builder's message lists those no grant covers and outside the project, with how
to ask. The chief or any agent asks with the tool `request_access { path, access, reason }`, offered to every
agent. When the call arrives the daemon fills its `found` (`Found`: where it leads, file or folder, its bytes and
files counted up to 20,000 files, and whether it is in a git repository) over anything the agent sent, so the
builder decides on what is there. The gate's row `tool.request_access`, kind `PathAccess`, holds it at every level,
as a team change is held, so it is a held action like any other: in the one list of what needs the builder, in the
held actions, with the path, what it holds, the reason and who asked, and Approve and Deny. On Approve the daemon
looks again and grants only if the path still leads where it did; the decision reaches the agent's inbox with the
reply. A request the tool would refuse never waits: a path that cannot be granted, one already granted with that
access, one already waiting, and one the builder denied. A denial stands until a later message of the builder's
names the path again, with `@` or plainly, or the builder grants it.

**Inside the sandbox.** `access::mounts` is what every sandbox of the project shows besides its worktree: the
builder's setup read-only, then each grant at its own path, read-only or read-write as granted, so a grant of a path
the setup also shows is writable when it says so. Every agent's sandbox has it, the check command's and the
objective's too. A lab run's sandbox has the setup only: a trial runs on a throwaway copy and needs none of the
builder's files. Neither backend can add a mount to a sandbox once it is made (bubblewrap's namespace and a
container's mounts are fixed at start), so a sandbox is made again when what it should show changes:

- After a grant, an agent's next turn is on a new driver in a new sandbox. Before a turn, a warm driver whose
  sandbox does not show what the project's does is retired, `RetireReason::SandboxChanged`, and the next driver
  starts from the start pack. A turn already running keeps what it started with, so a request approved while the
  agent waits is seen in the turn the decision brings.
- After a revoke, nothing waits for a turn to end. `projects.revoke_access` answers once every driver of the
  project has ended, one in a turn too (`StopReason::AccessTakenBack`, a takeover like the builder's replacing a
  driver), and every sandbox that still showed the path is gone with what ran in it, its processes recorded as
  ended with their sandbox. Each agent goes on in a new sandbox.
- Background processes started with `start_process` go with a sandbox made again, after a grant at the agent's next
  turn and after a revoke at once.

A grant shows nothing to the network side: the proxy, its routes and the network rules are unchanged.

**The line that holds.** This is the orchestrator's line, kept unless the owner says otherwise. No grant, by `@` or
by request, shows a credential location (`CREDENTIAL_PATHS`, under the daemon's home), a path inside one, a folder
that holds one, x100's own data directory or what it holds, or the project's own folder or what holds it. A folder
that holds a credential is refused naming what it holds and asking for a folder inside it, so `~`, `~/.cargo` and
`/` are refused and `~/.cargo/bin` is granted. The path is checked as written and again with its links and the
home's resolved, so a link to `~/.aws` is refused naming `~/.aws`. `access::refusal` is the rule, tested over every
entry of `CREDENTIAL_PATHS` through the setup's check, which shares `shows_credentials`.

**Seeing and taking back.** Settings lists the grants in both clients, each with its path, its access, how it was
given and when, and Take back; the terminal interface takes back the selected one with `x`. The Log has a line for
each grant and revoke, and a request, its approval and its denial show there as every held action's steps do.

**The clients' `@`.** `x100_client::paths` lists a folder (folders first, hidden ones last), completes a path typed
after `@` or inside an open `@"` as a shell does, and both clients write a chosen path with `access::mention`. The
app's composer has an
`@` button beside `+`, and typing `@` at the end of the box opens the same picker: the project's granted paths,
the folder being looked at with its entries (a folder opens, a file is chosen), Choose this folder, and the
desktop's own dialogs for a file or a folder where the platform has them. A choice puts the mention into the box.
In the terminal interface Tab after an `@` word completes it, and lists the candidates when there are several;
a path a word cannot hold goes in quotes, which stay open after the cursor while it is a folder Tab can go on
into and close behind a file.
The paths are the machine's own, which is the daemon's on Linux and macOS.

## Evidence

**decided (owner, 2026-11-14)** When an agent submits finished work, a new app or a feature for one, a short
recording of it working, at least on the builder's machine, is made and kept with its task. It shows in Files,
playable, tagged as evidence and linked to the task. This is enforced, not only asked for.

**decided (owner, 2026-11-14)** The daemon records, not the agent. An agent calls `record_evidence` with its task,
a target and steps. The daemon opens the target in a headless Chrome or Chromium on the builder's machine, plays
the steps as a person would, and encodes the frames as a GIF. The agent's own sandbox has no network and no browser,
so a recording made there would need both. A recording the daemon makes is also one the agent cannot fake, and it
is linked to its task by construction.

- **Who records.** The worker that did the work, since only workers change the project's files (see
  [Delegation, the inbox and waiting](#delegation-the-inbox-and-waiting)). A chief or a lead checks the
  recordings when it reviews, and may record the work it has accepted from several workers together, but its
  own report is covered by the recordings of the agents under it: a chief's by its leads' workers'.
- **Target.** Either an address the project exposed with `start_process` and a port, or a page under it, or a
  file in the worktree the agent's driver works in, its task's, which the recorder serves read-only on a
  loopback port of its own for that recording only. It refuses `..` and links that lead out of the worktree.
  Any other address is refused. An exposed server is given up to 15 seconds to answer its first request, since an agent records right after it
  starts one.
- **Steps.** `click` a selector, `type` text into a selector a key at a time, `press` a key, `wait` up to 5
  seconds, `visit` another path of the same address. At most 30. A frame follows each step, and a ring marks where
  a click lands. Identical frames merge. The page is 1024 by 640, the GIF loops, and the whole recording has 90
  seconds.
- **Containment.** The page is the agent's work running outside its sandbox, so the browser reaches nothing but
  the target's address. Every other request, loopback and WebSockets included, goes to a proxy the recorder runs
  that closes each connection. Chrome keeps its own sandbox on, and each recording has a fresh profile.
- **Off the lock.** The gate rules on the call as on any other (`tool.record_evidence`, low). The action is
  appended open, the recording runs outside the project's writer lock, and the file is appended with the action's
  end. The caller's tool call waits for it and reads the file's id and name. A call the builder approved after a
  hold is told through its inbox.
- **The file.** A `FileRef` whose `evidence` names the task, the target and the steps, named after the task's
  title, of type `image/gif`, added by the agent. The fold places it in its task's thread (see
  [The task tree and threads](#the-task-tree-and-threads)).
- **The rule at `report`.** Before a completed report is planned, the desk reads which files the reporter's
  work on the task adds or changes against main.
  If any is a page (HTML, CSS and its preprocessors, JSX, TSX, Vue, Svelte, Astro), the report needs a recording
  in the thread of its task or of a task under it (since 2026-11-17, when tasks became a tree; before, any made
  since the task opened by the reporter or an agent under it). Without one it is refused, saying what to do,
  unless the agent gives `no_evidence` with a reason. A reason in the report on a task directly under the
  reporter's holds for the reporter too, so when a lead's UI worker could not record, the lead and then the chief pass its
  reason on to the builder, once each, since each reads only the reports on the tasks it handed out. A
  chief's or lead's own changes are refused first, as that section says. The report records what was found:
  `Shown::Recorded` with the files, `Shown::Missing` with the pages and the reason, or `Shown::Nothing`. A plain
  script is not a page, since a server's code is a script too, so a feature that changes only a page's script is
  not caught.
- **The reviewer.** The delegator reads the evidence in the report: each file, where it was played and its steps,
  or "No evidence" with the pages and the reason. The builder sees the chief's report in the chat and the recordings
  in Files.
- **What the builder installs.** Google Chrome or Chromium. Nothing else: no ffmpeg, Node or Playwright. The
  browser is looked for at each recording, in `CHROME`, then by name on the path, then in the usual places,
  including `/Applications` on a Mac. Without one, `record_evidence` fails with what to install, and the agent
  reports with `no_evidence` quoting it.
- **Not built.** Video other than GIF; retention (see PRODUCT's Files); a recording of anything but a web page.

## Vault and auth proxy

**proposed** Credentials are stored encrypted on the builder's machine, keyed from the OS keychain. Where there
is no OS keychain, as on Linux or WSL without a secret service, the vault's key is a file only the builder's user
can read, and the first-run guide says so.

**proposed** An agent sees names such as `ref_7f3a`. The sandbox's only route out is an HTTP proxy run by the
daemon, which replaces references in outbound requests with values, for hosts the credential is allowed to
reach. To see inside HTTPS requests the proxy ends TLS itself, with a certificate authority the daemon creates
and only sandboxes trust. Everything a driver emits is scanned for known values before it is stored or shown.
Every use is an event.

**proposed** The builder manages credentials from a Credentials part of Settings: add one, limit its hosts, name
the commands that may receive it, and choose which projects may use it. A value goes from the client to the
daemon once and is never sent back.

A known limit, to state plainly in the docs: command-line tools that need a credential in their environment (a
deploy tool, for example) cannot be served by an HTTP proxy alone. For those, a wrapper run by the daemon starts
the one named command, gives the credential to that child process only, and scrubs the value from its output,
including encoded forms. The wrapper's limits:

- A command is allowed by name, so only specific named tools qualify. General runners that execute files an
  agent can edit, such as shells, `make`, `npm` scripts or interpreters, are refused.
- A tool that runs a build step from the project's own config would run that step with the credential, so the
  wrapper refuses while the agent's changes touch that config.
- This narrows the routes to a credential. It is not a second sandbox.

## Gate

**proposed** Two stages. Rules first: a table from action kind and target to a risk level (delete data, deploy
to production, spend, send to people outside, change credentials, force-push). Then a decision model classifies
the actions the rules do not cover. The result is compared with the builder's "Ask me about" level. Held actions
are events, the app shows them, and approval or denial is an event the orchestrator resumes on. A new kind of
action is one row in the table in `x100-gate/src/rule.rs`.

**proposed** In v1 the gate rules on every daemon tool call, every merge (held by the project's review setting
alone since R7, see [Review before merge](#review-before-merge)), every request through the vault's proxy
(network egress), which asks before anything leaves, and a deny-list of commands enforced through a harness's
permission hook where the provider has one. It does not ask about every shell command an agent runs inside its
sandbox. The sandbox is what contains those. A driver's traffic to its own provider, and hosts the proxy refuses,
are recorded and not judged. A call the tools would refuse anyway is refused before any hold.

**proposed** A held action does not hold up a driver. The agent is told the action is held and can wait on the
decision. On Approve:

- A held tool call is carried out by the daemon itself.
- For a command stopped by a harness's permission hook, the daemon allows that exact command once for that
  agent. A permission hook pauses the harness's turn while it is unanswered, so the daemon answers a held
  command at once with a denial that says it is held.
- A held proxy request got a 403 naming the action. The agent's identical retry now goes through once. Grants
  are rebuilt from the log, so they survive a restart.

The decision goes to the agent's inbox, so it reaches the agent even if its driver has changed meanwhile. It
carries the result: the held call's reply, why it failed, or that the same request may be sent once more.

**As built.** The project's fold keeps each agent's unused approvals and the hosts the builder has approved up
to date as events arrive, so the gate's lookups on each request cost the same however long the log is, and a
restart rebuilds them by folding the log again.

**decided (owner, 2026-11-13)** A request out that the rule table lets through at low risk is recorded as one
event, not four. The gate still rules on each request. Every other action keeps its proposal and an event for
each step, and every credential use is still an event of its own.

**proposed (the builder, 2026-11-28, PRD-75)** A request out is ruled, and named in every line about it, by its
method, its host and its path. The proxy reads the path from the request's target before it swaps any reference
in it, and keeps it without its query, fragment and anything before it, so no token, password or user name is in
the log or the action (`x100_core::action::egress_path`, cut at 200 characters). Git's smart HTTP is told apart
before any host's row: a fetch or clone (`git-upload-pack`, and its `info/refs?service=git-upload-pack`
discovery) is `egress.git.fetch`, a read at low risk on any host, and a push (`git-receive-pack`) is
`egress.git.push`, high risk and of the kind "sending something outside" on any host, since x100 itself never
pushes an agent's work, so at "High risk only" a push waits for the builder and a fetch goes. The service is read
from the discovery's query (`x100_core::action::git_service`) and kept as the action's `git`, the query itself
nowhere. A code host's other writes keep their rows (`egress.forge.write`, Medium; `egress.forge.delete`, High),
which now name their path. The service is told as a server would read the path: percent-decoded, empty segments
dropped (so `//` and a trailing `/` count for nothing), each segment's `;params` cut, and git's service names
matched whatever their case, in the path and in `service=`, since a server may route without it. A path that does
not decode, a broken escape or bytes that are not UTF-8, is not guessed at: it is `egress.path.unclear`, High.
git's own headers count too, read and kept nowhere: every value of each, a byte that is not visible ASCII read in
place rather than the value dropped, so a second `Content-Type` or an odd byte cannot hide the push type. A request
whose `Content-Type` is `application/x-git-receive-pack-request`, or whose `Accept` asks for git's push
advertisement, is a push whatever its path, and where path and headers disagree the higher risk wins. git's fetch
headers alone never make a request a fetch, which would rule it lower than its
host and method do. The path the log keeps is the path as sent, with what looks like a secret cut to `<cut>`
(`cut_secrets`): a webhook's last segment (Slack's `/services/T…/B…/<secret>`, Discord's
`/api/webhooks/<id>/<token>`), a Telegram bot's token (`/bot<id>:<token>/`), and any segment of 24 characters or
more with letters and digits and over 3.5 bits a character, which cuts a commit's name too. The daemon's
redactor, which knows the vault's values, runs over the path as well; a vault credential is still a reference
when the path is read. An Approve lets the same method, host and path through once. The shared Log counts successful reads by the
same agent to the same host when their ratings and rules match within 30 seconds of the first read. A
successful write has its own row and can fall between those reads. The count names the host. A single read,
each write, and held or denied requests keep their method, host and path.

**As built.** The one event is `RoutineEgress`: the agent, its driver, the method, host and path, the rule's kind and
words, and whether the request was carried out or failed, with why. It is written when the proxy reports how the
request ended, so nothing is written to the log before a routine request goes out. A daemon that stops between
letting one out and its report leaves no record of that request; every other ruling is recorded before the
requester is answered. The fold puts the event through the action machine's steps and makes the record the four
events make, so a log written before the event existed, which holds such requests step by step, folds as before,
and one log may hold both forms. It covers the requests the gate rules on, a driver's traffic to its own
provider, and hosts the proxy refuses. A request that uses an approval, one the decision model judged, one rated
Medium or High, a held one and a lab driver's are recorded step by step. With no decision model connected, a
request no row covers is settled by the rules at once, as asking would have settled it, so an unruled read is one
event too. At "Ask me about" Nothing the rules rate whatever no row covers Low without asking, so such a request
is one event as well.

**decided (owner, 2026-11-12)** The classifier is a decision model, not a language model in a harness: Gemini
Decision 1, OpenAI's Decisions API, or TypeSafe AI's Jev. A harness would start a whole terminal program for one
label. `docs/DECISION_MODELS.md` has what each needs.

**proposed** How the classifier works:

- **Connecting.** Each provider takes an API key only, so the builder connects one in Settings by pasting a key,
  which goes into the vault scoped to that provider's host. Which one classifies is a daemon setting. One trait
  in `x100-gate`, one adapter per provider.
- **The call.** The daemon makes it, through the vault's proxy with the credential's reference, so no code
  outside the vault handles the value. One request asks two choice questions about the action: its kind, with a
  catch-all option, and its risk (low, medium, high). The input is the action as the gate sees it, marked as
  untrusted.
- **The answer.** The risk is never below the rule table's floor. Below a confidence threshold, a daemon setting
  that is 0.7 by default and valid from 0.5 to 0.95, the risk is raised one level. No answer, an error or a
  refusal holds the action.
- **No decision model connected.** Nothing is classified. An unruled read goes through at its floor, and an
  unruled write is held. Settings says a decision model is not connected.
- **Cost.** Input tokens at the provider's price, charged to the acting agent's payer and checked against the
  budget.

**As built.** The key's credential is scoped to the provider's host and to no project, so no driver can use it.
The call goes in process through the proxy, which swaps the reference in the headers only. 429 and 5xx are
retried twice. Gemini's blocked input counts as a refusal. Removing the key disconnects the model.
`decision_model.connect` and `decision_model.disconnect` are the protocol's methods.

Beyond gate classification (`OneOffPurpose::Classify`) and first-message difficulty rating (`OneOffPurpose::Rate`),
`x100-gate::triage` and `x100-orch::triage` reuse the same connected decision model and proxy path for four
orchestrator addins:

- **Per-turn effort routing (`OneOffPurpose::RouteTurn`).** Before starting a cold driver whose effort range spans
  more than one level (and with no explicit builder override), the orchestrator classifies the
  incoming turn prompt and passes an advisory effort into `route::decide`, clamped to the agent's range. Warm
  drivers are not restarted.
- **Worker comment wake suppression (`OneOffPurpose::TriageComment`).** When a worker posts a comment with no
  `@mentions`, the orchestrator classifies whether it requires action or is FYI-only. At confidence >= 0.75 for
  `fyi_only`, the comment is still written to the thread, but `InboxItem::Comment` wakes are skipped. Builder
  comments and `@mentions` always wake.
- **Flaky merge-check auto-retry (`OneOffPurpose::TriageFailure`).** When a merge check fails or times out in
  `check.rs`, the orchestrator classifies the command and tail output. At confidence >= 0.75 for `transient_flake`,
  the check retries once automatically before recording failure or waking any coding agent.
- **Parallel batch classification (`ToolCall::ClassifyBatch`, `OneOffPurpose::ClassifyBatch`).** Exposed to all
  live agents as a read-only tool backed by `x100-gate::decision::DynamicAsking` across all three providers. Runs
  1 to 64 items against 2 to 32 caller-defined options outside the project writer lock with bounded concurrency (8),
  charging input tokens to the calling agent's payer.

## Integrations

An integration is a service the builder connects once and projects then use. It is a daemon setting: the kind,
how it was connected, the credential's reference if there is one, and what was learned at connect. A project has
a link to something in an integration. Connections and links are events and fields of the folded state.
`x100-integrations` holds the clients. The daemon makes every call, so no agent holds a credential.

- **Homebox.** Two ways to connect. "Use local" is the default when a container named `homebox-admin` is found:
  after the builder confirms, the daemon runs one fixed command in that container, which mints an edit key named
  `x100` that goes straight to the vault. Otherwise, a host address and a pasted key, checked with
  `GET /api/auth/me`. Plain HTTP is accepted only to loopback. The key's credential is scoped to that host and
  port and to no project. A project links to a Homebox project by `repo_full_name` and an environment. Whenever
  Homebox is upserted, linked, or deployed, the daemon reads the Homebox project's environments and live URLs and
  upserts matching `EnvironmentKind::Homebox` records into the project's state.
- **GitHub and remote repository sync.** "Use local" is the default when `gh` is installed and logged in: the
  daemon runs `gh` to create a private repository, pulls with `git pull --ff-only --no-tags`, and pushes with gh's
  credential helper, and never reads or stores the token. Each project has a `remote_repo` boolean setting (off by
  default), toggled by the builder in Settings or by managers and the chief via `update_project_settings` (gated on
  `tool.remote_repo.enable`, medium risk, SendOutside). Enabling it for the first time creates a private GitHub
  repository, records `SettingChange::Repository` and `SettingChange::RemoteRepo(true)`, and pushes `main`; turning
  it off pauses auto-sync while keeping the recorded repository; re-enabling reuses the recorded repository without
  creating a duplicate. While `remote_repo` is on, the daemon automatically fast-forward pulls `main` when a
  project attaches and before merges into `main`, and automatically pushes `main` after a merge lands. The OAuth
  device flow is built behind `X100_GITHUB_CLIENT_ID` and is not usable until an OAuth app is registered. A deploy
  through it is not built.
- **Loopback.** The proxy refuses loopback for drivers. `Proxy::open_loopback` adds a port to a set that only
  the daemon's own `Proxy::call` reads, for plain HTTP to a literal loopback address. A driver's route never
  reads it.
- **The chief's tools.** `list_integrations` and `link_project` are low risk. `upsert_homebox` is medium risk
  (`tool.upsert_homebox`): it requires `remote_repo` to be enabled, pushes `main`, upserts the project in Homebox,
  reads back all Homebox environments and URLs, and syncs them into the project's `Environment` entities. `deploy`
  is rated DeployToProduction, high risk (`tool.deploy`, or `tool.deploy.publish_first`), and likewise requires
  `remote_repo` to be enabled (refused with `NO_REMOTE_REPO` when off). Without GitHub connected, enabling
  `remote_repo` or deploying is refused before the gate, with the reason.
- **Deploy ships main.** `deploy` is refused while the caller's worktree holds work that is not on main, and the
  refusal says to report first. The reply to a report that merged into main says to call `deploy` now.
- **A deploy runs in the background.** With `auto_deploy` on, the daemon pushes and waits for the deployment of
  that commit. With it off, it calls deploy and checks the commit. An instance that keeps restarting counts as
  failed. The result, the address or the reason, reaches the chief as the held action's result, or as
  `InboxItem::Finished` when the action was not held. It carries an `Address:` line. One deploy per project runs
  at a time. A deploy cut off by the daemon stopping is failed when it starts again, and the chief is told.
- **Environment.** `X100_DOCKER` and `X100_GH` name the programs, `X100_GITHUB_GIT_BASE` the push address. Tests
  point them at stand-ins, so no test touches the real Docker, gh or GitHub.
- **Scripts.** `x100 integrations` prints what is connected.

## Memory, skills and reflection

**proposed** One git repository per agent under the project, plus one shared skills repository per project.

```
<data dir>/projects/<project id>/     x100's own state for a project, in the daemon's data directory
  store.sqlite                        the project's event log, transcripts and terminals
  files/                              attachments and generated files, by content hash
  scratch/                            where the chief works before the project has code

<code dir>/                           the project's git repository
  .x100/specs/  BRD.md PRD.md ADD.md  written from the event log for people to read
  .x100/worktrees/<a>-<t>/            a lead's or a worker's worktree for one task
  .x100/worktrees/<a>/                the chief's worktree, and an agent's own for work on no task
  .x100/agents/<agent-id>/memory/     one note per file, with front matter (M13)
  .x100/agents/<agent-id>/skills/     (M13)
  .x100/skills/<name>/SKILL.md        shared in the project (M13)
  .x100/team.toml                     the team, written from the event log for people to read
```

A project's state is kept apart from its code, so a project can exist before it has a code directory. The code
directory is made when the chief sets the project up, as `<projects root>/<slug of the name>`, made unique if
taken. The projects root is a daemon setting, `~/x100` by default. Renaming a project moves nothing. `.x100/` is
excluded from the project's own repository.

**Worktree names.** A worktree is named by the last ten characters of its ids, lowercase (`<a>` for the
agent, `<t>` for the task, `x100_store::short_id`), as sandboxes are. Agents' tests bind Unix sockets under
their worktrees, and a socket's path has at most 107 bytes on Linux and 103 on macOS: whole ids made a task
worktree 61 characters long, and x100's own daemon tests failed in a worktree of a project at
`/home/ant/code/x100`. A worker's worktree is now 38 characters deeper than the project, so a socket at
`target/tmp/.tmpXXXXXX/data/x100d.sock` fits for a project folder of up to 31 characters on Linux. An id ends in
50 random bits, so ten characters do not collide among a project's agents and tasks. When x100 makes a worktree
that leaves too little room for that socket, it says so in the daemon's output and tells the agent in its turn
(`x100_store::git::socket_room`); nothing is refused. Branch names keep whole ids.

Skills use the Agent Skills `SKILL.md` layout, so providers' agents can load them unchanged. Versions are git
history plus a `version` field. Reflect now gives the chief a reflection task: the event log for a span of work and
the repositories, with tools to rewrite memories, edit skills and propose a new `team.toml`. A proposed team
change is a held action, which the builder approves or denies.

**proposed** Memory is layered, after Anthropic's "The components of agent memory" (2026-11-06):

- **The log is the ground truth.** Agents can search the project's event log and transcripts with a tool. Notes
  sit on top of that search and do not replace it.
- **Notes cite their source.** A note's front matter names the events it was drawn from, so reflection can check
  it against what happened.
- **A small index is what a start pack carries.** Each agent's memory has an index of bounded size that links to
  its notes. Reflection keeps it small by moving detail down into notes and leaving links.
- **One writer per note.** An agent's notes are its own. Nothing shared is written by two agents at once.
- **Reads are events.** Which notes a driver opened is recorded, so reflection knows what is used and what is
  not.
- **Guidance says what memory is for, not what to record.** Fixed rules such as "record only failures" made
  stronger models worse in that study. Cheaper models are told to read their memory before they act.
- **Reflection checks before it rewrites.** It tests each note against the log, corrects what is wrong, merges
  duplicates, prunes what is unused, and quotes decisions and terms word for word instead of summarising them.
  Its own instructions are a skill, so trials can improve them.

**decided (owner, 2026-11-11)** Markdown, git and folders are the base engine and stay supported. In V2 there
will also be a custom storage engine: a special-purpose database, fast in the way DuckDB or SQLite is, that
supports several simultaneous writers with concurrency controls.

**proposed** In v1 there is one engine and no abstraction over engines. What keeps V2 cheap is that no crate
other than `x100-memory` touches these files, so the second engine has one place to go. In v1 the daemon is the
only writer, which is why one writer at a time is enough. The need for several arrives with more than one
machine.

**As built (M13).** `x100-memory` is the only crate that reads or writes these files.

- The project's skills are one git repository at `.x100/skills/`. Each agent has its own at
  `.x100/agents/<agent-id>/`, holding `memory/INDEX.md`, `memory/<note>.md` and `skills/<name>/SKILL.md`.
- Agents load from `main`. A change on trial sits on a `trial/...` branch, written with git plumbing so the
  checkout never shows it. Reads come from commits, never from the checkout, so a hand edit reaches agents only
  once it is committed.
- Tools: `remember` with the events a note cites, which must be in the log; `read_note`, `search_notes`,
  `search_log` and `read_transcript`, one low-risk gate row; `load_skill`. Each note read is a `NoteRead` event
  and each skill load a `SkillLoaded` event. `search_log` covers messages, tasks, reports, progress notes and
  specs, not transcripts. `read_transcript { before?, limit? }` pages back through the caller's own transcript:
  the entries before position `before`, or the latest, at most `limit` (50 by default, 200 at most) and 20,000
  characters, oldest first with their positions, ending with the `before` of the page before. It appends
  nothing and reads no other agent's transcript.
- A start pack carries the note index, at most 4 KiB with the newest first, and the skills list, at most 6 KiB
  with only the always-loaded skills in full. Note bodies are never in a pack.
- A skill or memory change committed without a trial has `trial: None` in its event. `skills.write` is the
  builder's way to write a skill to main.
- Memory needs the project's code directory. Before the project is set up, the tools refuse.

**As built (ADD-34, PRD-112): the scratchpad.** Memory has two tiers. The notes above are the long-term tier,
curated by reflection. The scratchpad is the short-term tier and is not in a repository at all: it is folded from
events, so the daemon records it like everything else and any driver, after a handoff or a restart, gets it by
the fold.

- Where it lives. `x100_core::scratchpad` holds the type and its rules, since the fold owns them; `AgentRecord`
  has a `scratchpad` field, left out of a snapshot when empty. `x100-memory` renders it (`excerpt`,
  `render_scratchpad`) and writes a promotion's note. Events: `ScratchWritten`, `ScratchUpdated`, `ScratchPruned`
  and `ScratchPromoted`. Only the agent's own event writes or updates its entries (the fold refuses others'); the
  fold takes entries out for a prune or a promotion that prunes. These are additive shapes, so no migration; the
  `scratchpad` fixture saved from this build is in `crates/x100-store/tests/stored_logs/`.
- Bounds, named in `x100_core::scratchpad`: `SCRATCH_ENTRIES` (24), `SCRATCH_ENTRY_CHARS` (1000),
  `SCRATCH_TOTAL_CHARS` (8000), `SCRATCH_TTL_DEFAULT` (a week) and `SCRATCH_TTL_MAX` (30 days), all counted in
  characters; and `x100_memory::EXCERPT_CHARS` (2000). An entry has a number that counts from 1 and is never
  reused. A write is refused if the entry is empty or over its bound. One that does not fit is made room for by
  the fold: first entries whose time has passed, then the entry touched longest ago, the new one never. The
  tool's reply says which. An update moves an entry to the newest place, so it is the last dropped.
- Expiry runs on the time the events carry, the project's clock, so the fake clock drives it in tests. An
  expired entry stays in the record until a write makes room, and no reader shows it: the excerpt, the manager's
  read and `memories.list` filter on `now`, and an update of one is refused.
- The excerpt. The start pack's `YOUR SCRATCHPAD` section follows `YOUR MEMORY`, in the volatile initial context,
  with the newest live entries first, one line each (`[3] text`, whitespace made single) and whole. It adds entries
  while they fit in `EXCERPT_CHARS`; when it must leave some out it keeps 70 characters for a last line that counts
  them, so the section never goes over its budget. The guidance that says what to note is a paragraph of the
  static system prompt, and the tool descriptions say the same.
- Who may do what. Any agent writes, updates, prunes and reads its own. `read_memories` is no longer the chief's
  alone: it answers an agent about itself, a manager about its direct reports, and the chief about anyone, with
  the notes under `# LONG-TERM NOTES` and the entries under `# SCRATCHPAD`. `promote` is for managers, on a direct
  report's entry (the chief's, any agent's). It copies the entry into a note of that agent, whose body ends with
  where it came from, cites the log event that last wrote the entry in the note's `sources`, and appends one
  `ScratchPromoted` event naming the agent, the entry, that event, the note and its commit, and whether the entry
  was pruned in the same append. It is the only way to long-term memory besides `remember` and reflection's
  `propose_change`, which stays the way to rewrite or compact notes. The gate rules all four tools as routine.
- Clients. `memories.list` answers with both tiers, and `x100_client::memory::memory_view` turns that into two
  sections of the same row shape for the desktop app, the terminal and the builder's MCP server. The client adds
  each tier's history: `x100_client::memory::memory_history` picks, from the newest `HISTORY_EVENTS` (2000) log
  events that `Client::read_recent_events` pages in, those about the agent (notes written or compacted, entries
  written, updated, pruned or promoted, a promotion into its notes) and words them with the Log's own wording, so a
  promotion is in both tiers' history and a prune in the scratchpad's. `MemoryView::with_history` and `plain` are
  what the desktop's two sections, the terminal's memory page and the MCP `memory` tool draw from; none derives a
  row or a sentence of its own. No stored event or daemon method changes, so no migration.

## Evals, trials and the lab

**decided (owner, 2026-11-11)** Reflection is driven by evals. The chief uses evals, data and checks to decide
which skills and team arrangements to use. It can test a change before committing it, for example by running a
lead with and without a skill and comparing what happens. The chief has its own private environment for this, and
what it does there is visible to the builder.

**decided (owner, 2026-11-12)** Whether a trial gates a change is a project setting, "trial before commit", off
by default. Off, reflection commits its changes directly, each as a git commit and an event the builder can see
and revert. On, a skill edit, a new skill or a compaction is committed only if its trial supports it. A
correction, where reflection fixes a note the log shows to be wrong and cites the events, is never put on trial
under either setting. The default may change after experiments with both.

**proposed** How a trial works, when the setting is on or the chief chooses to run one:

- **Trial.** A record with a proposed change (a skill edit, a new skill, a memory compaction), an eval set, two
  arms (as things are, and with the change), the runs of each arm, their scores, a verdict and a decision. Every
  step is an event.
- **Eval set.** Tasks to run and how to score them. Three sources, in order of trust:
  1. Past tasks from this project's own event log that ended in an accepted result, replayed from the checkpoint
     they started at, scored by the checks that passed then (tests, builds, the gate's record).
  2. Checks the chief writes for the trial: a script, or a short rubric for a judging model when no script can
     decide.
  3. For memory compaction, probe questions whose answers are in the notes before compaction, asked again after.
- **Lab.** Each run of each arm gets a fresh sandbox made from a checkpoint, and a driver started from the
  agent's start pack with or without the change. Lab drivers are marked as such. Their sandboxes have no route to
  credentials and no outbound writes, and nothing in them is ever merged. Their cost goes to a lab line in the
  ledger with its own cap, inside the project budget, and the router refuses a lab driver past that cap.
- **Scoring.** Checks first: did it pass, how many tool errors, how many turns, how long, how much it cost. A
  judged rubric only where no check exists. Each arm runs more than once, because results vary between runs.
- **Rule.** A change is committed only when the changed arm is no worse on any check and better on at least one
  measure by a set margin, across the repeated runs. Otherwise it is discarded. Either way the trial is kept.
- **Commit.** The proposed change lives on a branch of the memory or skills repository while it is on trial.
  Committing merges it. Discarding deletes the branch. Agents only ever load from the main branch.
- **Seeing it.** Trials appear in the Log, and each agent's view lists the trials that changed its skills or
  memories, with both arms' scores.

In v1, trials can gate skills and memories. A team change is proposed to the builder as a held action, with the
telemetry that prompted it attached, unless the project lets the chief apply it itself (R3). Trials of team shape
come later, since each one means running the same work twice with two teams.

**As built (M14).** `x100-lab` holds the eval set's checks and the commit rule. `x100-orch` runs the trials.

- **Reflect now** opens a reflection task for the chief, which gets `read_log` and `propose_change`. Since R2 it
  runs beside the chief's other work and is refused only while another reflection is open; see
  [Outcome signals and reflection without a button](#outcome-signals-and-reflection-without-a-button). With the setting off, each proposal is committed at once with
  `trial: None`. With it on, a skill edit, a new skill or a compaction becomes a trial. A correction must cite
  events in the log and is committed directly under either setting.
- **Eval set.** The daemon checks and completes the chief's set. At most 5 items, and 3 to 10 runs per arm. A past
  task must be done and accepted, and its checkpoint is the one the log records for its assignee's first turn on
  it, not one the chief names. A skill change needs at least one past task. A compaction needs at least one probe
  whose answer is in the notes before compaction.
- **One run.** Each item is done by its own lab driver in a fresh sandbox. A past task scores one check for a
  completed report and one per script that exits 0 in that sandbox within 300 seconds. A probe scores one check.
  A rubric is marked 0 to 100 by a judging lab driver. Tool errors, turns, time and cost are summed.
- **Rule.** Both arms finish every run. The changed arm is no worse on checks or on the judge's mark. It is
  better on at least one measure by a tenth of the baseline's total, and every changed run is at least as good on
  that measure as every baseline run. The last part keeps noise in time from committing a change that did
  nothing.
- **Compaction.** Tried only if it leaves the memory smaller and the index within its limit, otherwise discarded
  with no run. Committed only when every probe is answered in every changed run. It is merged note by note, so a
  note written meanwhile is kept.
- **Isolation.** The sandbox is over a copy: the checkpoint's tree exported under the daemon's data directory as
  a new one-commit repository, destroyed after the run. The project is only read. The lab's proxy route makes the
  vault refuse every credential. Reads go out under gate row `egress.lab.read` without judging, writes are
  refused under `egress.lab.write`, and the sandbox has no other way out. Charges go to the lab line. The lab
  stops a trial before the run that would pass the cap.
- **One trial per project at a time.** A trial cut off by the daemon stopping is Stopped on the next start and
  its branch deleted. A merge conflict discards the change with the reason.
- **Team change.** A held action that shows each change and the telemetry behind it. Approving it appends the
  change as one event. An agent at work is not retired. Since R3 the chief may apply it itself under a setting:
  see [The chief reshapes the team](#the-chief-reshapes-the-team).
- **Seeing it.** `trials.list` gives every trial with both arms' scores. The chief's page lists them all, since a
  new shared skill belongs to no agent until one loads it. Lab drivers' transcripts are kept for the builder and
  left out of work packs.
- **Limit.** A lab driver on a harness that uses an API key cannot reach its model, because the vault refuses
  lab drivers every credential, the provider's key included. Login harnesses work. Whether a lab route may use
  the key for its provider's host alone is the owner's call.

## Outcome signals and reflection without a button

**decided (owner, 2026-11-17)** What reflection learns from is named and recorded: a report sent back, work
redone, an action denied, a correction or steering comment from the builder, a score that fell or stalled, cost
against the effort stated. Reflection starts by itself at a round's end, when a score has stalled for two rounds,
after the builder's task is accepted, and on a schedule the builder sets. This is the reflect step of the climb
in `docs/BENCHMARK.md`, and what Track C, learning across tasks, measures.

**decided (owner, 2026-11-28)** How, as built in R2, with its defaults:

- **Signals are derived, not stored.** The fold makes each signal from events the log already holds, so a log
  written before signals existed has them too, and nothing new is stored for them. `ProjectState::signals` lists
  them in log order. Each names the event that made it (its seq, by which it is cited), the task it is about, the
  agent whose work it is about, the skills that agent had loaded by then, the model and effort of that agent's
  latest work driver, the round, a strength (weak, medium, strong), a line of words of at most 240 characters,
  and for a stalled score how many rounds it has been flat and whether it repeats one a reflection was told of.
  A reflection's own task makes none, so reflecting cannot start the next reflection.
- **The closed list.**

  | Signal | Made by | About | Strength |
  |---|---|---|---|
  | Sent back | `review` with a send-back | the assignee | medium; strong from the second return of the same task |
  | Redone | an accepted task's merge failing | the assignee | medium |
  | Failed | a report with a failed outcome, the assignee's or the daemon's for it (no driver, no progress; drivers failing in logs from before T-210) | the assignee | strong |
  | Denied | the builder's Deny of a held action | the agent that asked, and its current task | strong |
  | Corrected | the builder's first message after the chief reported the builder's task | the chief and that task | medium |
  | Steered | the builder's message while the chief works on the builder's task | the chief and that task | weak |
  | Steering comment | the builder's comment (R6a's `Commented`) on a task, on a file an agent made, or on the builder's upload a task holds | the task and its owner; for an agent's file, that agent and the task it is evidence of; for an upload, the first task that holds it and its owner | weak on live work; medium on finished work |
  | No evidence | a completed report on work that changed pages, with a reason in place of a recording | the assignee | weak |
  | Score fell | a round scored worse than the round before it | the chief and the round | medium |
  | Score stalled | a round scored with the best not improved over the last two scored rounds, with how many rounds it has been flat | the chief and the round | strong |
  | Cost over effort | a task done costing over twice the median of at least three earlier done tasks at the same stated effort by agents in the same position (chief, lead or worker) | the assignee | medium |
  | Handed off after a crash | a driver started to take over from one that failed, a daemon restart aside | the agent, with the failed driver's model | weak |
  | Accepted first time | a delegator's accept of a report never sent back and never failed to merge | the assignee | medium, good |
  | Score rose | a round that improved the best score | the chief and the round | medium, good |

- **Corrections without a classifier.** Only when the builder wrote is read, never what. A builder's message that
  answers a question of the chief's (`in_reply_to`, or while a genuine question whose reply the chief
  waited for is unanswered) is neither. Otherwise a
  message while the builder's task is in progress steers it, and the first message after the chief's report on
  it corrects it. The limit: a "thanks" after a report reads as a correction, and a new request after one does
  too. That is why both are weaker than a send-back, and why the reflection is given the builder's words to
  judge.
- **Steering comments.** A comment is the builder's other way to steer, so the builder's `Commented` makes a
  signal of its own, derived like the rest, so a log R6a's build wrote has it too. It lands on the work the
  comment is about, as R6a routes it, and stays on that task like every other signal. Its agent is the owner
  of the work even if it has since retired, since the signal is about whose work it was, while the comment
  itself is delivered up the team. The same rule as for messages tells an answer from a steer: a comment that
  answers another in its thread (`in_reply_to`) is an answer, praise and thanks included, and makes none. An
  agent's comment makes none; nor does one on an upload no task holds, which is no agent's work, nor one on a
  reflection's task. A comment is never in the chat, so it never also reads as a message's correction or
  steer: one act by the builder is one signal. When a file is removed, its thread goes with it (R6a), and so
  do the signals its comments made.
- **Stalled, exactly.** A scored round improves when its best score differs from the best of the scored round
  before it, so a round whose eval failed improves nothing and counts towards a stall; it is not a fall, since it
  has no score. A dropped round has no score record and is skipped. The best score stalls at a round when it and
  the scored round before it both improved nothing: with 5, 5, 5 it stalls at round 3, and with two failed evals
  at round 2. It is signalled at every such round, with the number of scored rounds the best has been flat, so a
  log, a reflection and a later reader see how long a plateau has really lasted.
- **A plateau reflects every second round, not every round.** **proposed (coordinator, 2026-11-18, for the owner
  to confirm)** A stall is counted from the last time a reflection was told of it. A reflection is told of a
  stall when a stall of the same plateau, since the best score last rose, is among the signals it was given.
  From then the next stall needs two more scored rounds with no improvement, which gives whatever that
  reflection changed two rounds to show. A stall made sooner is a repeat: the fold still makes it, marked
  `Stall { rounds, repeat: true }`, but it is not new. It starts no `Stalled` reflection, and it does not
  count as the new signal a `RoundEnd`, `Accepted` or scheduled one needs. A rise ends the plateau, so the
  next stall is counted afresh. On a flat score with every trigger on, reflections start at rounds 1 (the
  rise), 3, 5, 7 and 9, where before this rule they started at 1 and then every round from 3. A flat round
  with another new signal, such as a failed report or a send-back, still starts its round's-end reflection,
  which is told of the stall too, so the count starts again from it. Why the fold marks repeats rather than
  making no signal: a signal is what happened, read from the log, so a log written before this rule has
  the same stall signals as it had, the Signals sections and later milestones still count every flat
  round, and a reflection is told the plateau's real length rather than a count reset by the last
  reflection. The mark depends only on `ReflectionStarted` events, which every log that has reflections
  already holds.
- **Cost per task.** A turn's cost is charged to the task its agent held as current when the turn started
  (`DriverRecord::task`), and a task's `spent` sums them, lab runs aside. The effort weighed is the one stated
  when it was delegated (`TaskRecord::stated`). x100 records no kind of task, so position and effort stand in
  for one.
- **A reflection is its own task.** `ProjectEvent::ReflectionStarted(Reflection { task, trigger })` follows the
  `TaskOpened` of a task the builder, or the builder's settings, delegates to the chief. It is not the builder's
  task: `builder_task_open` passes over it, so a round still opens its task; it goes to the front of the chief's
  open tasks, so it is the chief's current task only when the chief holds nothing else; its report closes it
  with `TaskEvent::Closed`, In review to Done with nothing to merge, since it changes notes and skills, never
  code, and so it never ends a round; a failed report closes it too. One that started by itself shows in the
  Log, not the chat. At most one is open at a time.
- **A reflection in the tree.** Its task opens at the top naming no spec, which only the daemon does: the chief's
  `raise_task` at the top must name a spec, and no tool opens a reflection. No
  work goes under it, so `delegate` with no `parent` passes over it and one naming it is refused: it merges
  nothing, and work on the product goes under the task it serves. Holding a reflection is not holding the
  builder's work, so a chief that holds only a reflection and leaves the builder's message unanswered is
  reminded, and a reflection's report answers nothing the builder said. Signals stay on the task that earned
  them and its assignee: a story's send-back is about the story's lead, not its epic's chief, and nothing rolls
  up.
- **Triggers.** `Trigger::{Builder, RoundEnd, Stalled, Accepted, Schedule}`. A round's score starts one in the
  score's own append: `Stalled` when the stall trigger is on and the best has stalled with a stall that is not
  a repeat, otherwise `RoundEnd` when that trigger is on. A round's end that is also a stall is one reflection,
  the stall's, since its ask says what a stall usually needs. The close of the builder's task on the chief's report starts `Accepted` in the
  close's append, unless that close ended a round, whose score will start one. The builder's task is the one
  the builder delegates, which is the work the chief takes up with `start_task` (an epic, or a follow-up under
  finished work) and the first task `set_up_project` opens. A story or task below lands on main as its
  delegator accepts it and starts none, since the epic's acceptance covers its signals, and a
  question answered in a line opens no task and so starts none. The schedule is a repeating
  daemon routine, `ProjectRoutine::Reflect`, which the project's loop brings in line with the setting when it
  changes and when the project is attached. A job kept in the log survives a restart: attaching finds it at the
  same interval and keeps its due time, so a daemon stopped in the middle of a period reflects once, at the
  period's end. Each automatic start needs its trigger on, no reflection open, and at least one signal since the
  last reflection started that is not a repeated stall; Reflect now needs only no reflection open. Neither starts
  while the project is paused (R8; see "Reflection under pause and stop"). Two
  triggers that fall due at one moment in separate appends, such as the schedule firing as the builder's task
  is accepted, make one reflection: the first to be committed starts it, with its own reason in its ask, and
  the second finds it open and starts none. What the second brought after the first started waits for the
  next reflection. The setting gates starts only: turning a trigger off leaves a reflection it started
  running until the chief reports it.
- **Settings.** `Settings::reflection: ReflectionSettings { at_round_end, when_stalled, after_accepted, every }`,
  changed by `SettingChange::Reflect { when, on }` and `SettingChange::ReflectEvery(Off | SixHours | Daily)`.
  A new project has the three work triggers on and no schedule: they follow the work, so a project being worked
  on reflects at the moments that matter, and a quiet one spends nothing. A project stored before R2 reads as all
  off, which is what it meant then.
- **What bounds the cost.** Nothing but the project's budget and, under an objective, the round's: there is no
  cap per reflection. Within those, one reflection runs at a time, none starts without a new signal, and a
  flat score alone is not new more often than every second round. The schedule's shortest interval
  is six hours; a reflection's turns are charged like any other, to the project's budget and, under an objective,
  to the open round's, whose rule stops turns; trials stay under the lab's cap; and the daemon's turns-without-
  progress rule ends one that stalls. There is no cap of its own per reflection: cost is metered per turn, not
  per task, and the chief may be doing round work in the same turn. Under capacity (R9) a reflection's turns are
  the chief's: they rank as the chief's, at the priority of the chief's current task, which for a reflection
  held alone is normal, and start only below `chief_and_leads_below` unless already begun; a turn refused for
  capacity is queued like any other. No turn starts while an ended round waits for its score (the router's rule
  7), so one never runs between rounds: a round's reflection starts in the score's append and runs in the next
  round, on its budget.
- **What it is given.** The task's ask carries the trigger, why it matters (a stall names a team change as the
  usual fix), and the signals since the last reflection, strongest and newest first: by agent with each signal's
  event, kind, strength, task and words, then the events by skill, by model and effort, and counts by kind, cut at
  6,000 characters with the rest left to `read_log`. The ask is in the log, so what the chief was given is
  recorded; it reaches a warm driver in the turn's input, and a new one in its start pack, which shows an open
  reflection that is not the current task under "YOUR REFLECTION, BESIDE YOUR OTHER WORK".
- **What comes out.** The same as Reflect now: corrections, compactions, skill edits and new skills, and team
  changes held for the builder. Each `Proposal` carries `signals: Vec<Seq>`, stored with a default of none. Each
  cited event must have made a signal, and while a reflection that was given signals is open a proposal must cite
  at least one. The fold lists the chief's proposals under the open reflection. The chief applying team changes
  itself is R3, in [The chief reshapes the team](#the-chief-reshapes-the-team).
- **What the builder sees.** The Log says why each reflection started and on how many signals, each proposal with
  the events it cites, and at its end what it proposed and how each fared. An agent's page has a Signals section,
  a task's row its signals, and Settings the three switches and the schedule, in the app and the terminal
  interface.

What later milestones can rely on: R3 can take a stalled score's reflection and the signals a team change cites
from the proposal. R10 can count, per model and effort and per agent, accepted first time against sent back,
redone and failed, and cost against stated effort, from the signals of any log; it cannot rely on a kind of task,
which x100 does not record. R11 can find the builder's corrections and steers by timing and their words, not by
a judgement that they were corrections.

## The chief reshapes the team

**decided (owner, 2026-11-17)** A project setting lets the chief apply team changes without asking: add a lead
or a role, fold one into another, retire one, rewrite a charter. Each change is an event with the signals that
prompted it, can be reverted, and shows in a history of the team. With the setting off, changes are held for
the builder as before. It is what the evolving arm of `docs/BENCHMARK.md` needs: a team that changes between
rounds while the builder is away.

**decided (owner, 2026-11-28)** How, as built in R3 (2026-11-18), with its bounds, save the least budget for a
lead the chief adds, which goes with the Usage task (tsk_01M8HHRC81618E1X90V92GTY25) and is **proposed** until
then:

- **The setting.** One switch, `ReflectionSettings::reshape_team`, changed by `SettingChange::ReshapeTeam(bool)`
  and stored with a default of off, so a new project and every project stored before R3 have it off. It sits
  with reflection's settings because it governs only what a reflection may do. It is one switch, not one per
  kind of change: every kind passes the same limits, is recorded the same way and is reverted the same way, and
  a builder who wants a new lead but not a retirement has Revert. Only the builder sets it: no tool does, and
  the log refuses it from anyone else (`Corrupt::BuildersOnly`). Settings shows it under Reflection, in the app
  and the terminal interface.
- **The changes.** `TeamChange::{AddLead, Fold, Promote, Retire, Charter}`. `Charter` is new: a lead's or a
  worker's charter rewritten. The chief's own charter is the builder's and is refused. An agent at work keeps
  the charter its driver started with; its next start pack reads the new one, and nothing is sent to a warm
  driver.
- **One event.** `ProjectEvent::TeamChanged(TeamChanged { action, signals, why, steps, reverts })`, appended
  whole. `signals` are the proposal's, `why` its telemetry. Each step says what it replaced:
  `TeamStep::{Join(Agent), Retire, Reinstate, Move { from, to }, Promote { parent, worker_effort, effort,
  budget }, Demote { .. }, Charter { from, to }}`. The fold applies each step as the agent event it stands for
  (`AgentEvent::Reinstated`, `Demoted` and `CharterSet` are new, and `Retired → Idle` on `Reinstated` is the
  agent machine's one new move), and refuses a step whose recorded "from" is not what the log holds
  (`Corrupt::NotAsStated`), so a revert worked out from the steps restores what was there. Before R3 an approved
  change was bare agent events; they still fold.
- **Who applied it.** Read from the log, not stored: `ChangedBy::Approved` when the builder decided its action,
  `Chief` when the gate allowed it, `Reverted` for a revert, and `Formed` for the first team.
- **When the chief applies it.** The gate's row `tool.team_change.chief` allows the chief's `propose_change` of
  a team when the setting is on, the project is not paused, a reflection is open, the proposal cites at least one signal and every number
  it cites is the event of a signal that reflection was given (made after the reflection before it started and
  before this one did), the chief has applied no change since that reflection started, the change is within the
  bounds below, and its new budgets come from money no lead holds and no retired lead spent. One cited number
  that is no such signal holds the whole change, naming the number: applied, the history would show a reason the
  chief was never given, and dropping the number would change what the chief said. Every condition is in one
  function, `chief_reshapes` in `x100-gate`, so a later one is one more check. The row's kind is `ActionKind::TeamChangeByChief` at low risk, and that kind is what lets the action
  through: `ActionKind::TeamChange` is held at every level, and the decision reads the kind, never the reason's
  words. Anything else falls to `tool.team_change`, held at every level, with the reason in the action's
  classification, which the chief reads. Low risk means only "Every decision" holds the chief's own change: "High
  risk only" and "Medium and up" let it through, so a builder at either level who turns the setting on has team
  changes applied without being asked. Only from a reflection,
  because the change must carry the signals that prompted it, and because reflections are bounded already: one
  at a time, none without a new signal, and a flat score new only every second round. `form_team` after the
  first team stays held. The same limits apply whoever applies it: the tree's rules, the leads' budgets within
  the project's, an agent at work is not retired, no fold into the chief, no rewrite of the chief's charter, and
  a charter a team change writes, for a new lead or an agent on the team, of at most 2,000 characters, since
  every start pack of that agent carries it. A change they refuse is refused with the setting on too, and the
  reply says why. A model may cite events as text, `"#123"`, as a reflection's ask shows them;
  `ToolCall::from_model` reads them as numbers where a model's call comes in, over MCP and from the fake
  harness alike, so a stored proposal holds numbers only, each cited once, in the order first cited.
- **The setting turned on with a change held.** A change held before the setting was turned on stays held: the
  gate is not run again. The builder decides it, and an approved one is recorded as approved, not as the chief's.
- **Bounds.** At most one change by the chief per reflection, and reflections need new signals. Within it, each
  **decided (owner, 2026-11-28)**, with the numbers in `x100-gate`: at most 3 changes in one proposal
  (`CHIEF_CHANGES`); at most 10 distinct cited signals (`CHIEF_SIGNALS`, round 3), since the history shows each
  in words as the change's reason and a plateau's fix rests on a few; at most 6 live leads reached by the chief's own changes (`CHIEF_LEADS`), so a team the
  builder or the first `form_team` made larger keeps its leads but the chief adds none past it; at least one
  dollar for a lead the chief adds or promotes (`CHIEF_LEAST_BUDGET`, still **proposed**: the owner left it to the
  Usage task); and never a change that leaves no lead
  where there was one. A proposal past any of them is held for the builder with the reason, not refused, so the
  builder can still approve a larger change. The numbers come from the evolving arm of `docs/BENCHMARK.md`: a
  plateau's fix is a new role, a different split or a corrected measurement, which is one or two changes and a
  charter; the pilot's budget is about fifty dollars an arm, and six leads at a few dollars each is as many as
  that money and one machine can keep busy; a lead with less than a dollar cannot finish a task on a real model,
  so a budget under it would make money no bound on how many the chief adds. A new lead's budget is an
  allocation, not spend: it must fit the project's total less the live leads' budgets and less what retired
  leads spent, so retiring a lead that ran out and adding another is not a way round its budget. Its turns are
  paid from its own budget line and count against the project's budget and the round's, like every other turn.
  Ten stalled rounds with a chief that adds a lead at every stall's reflection end at six leads.
- **Once or not at all.** The chief's change is in the same append as its action's proposal, ruling and end;
  an approved one in the append of the approval. The store writes an append as one transaction. The fold takes
  a `TeamChanged` only while its action is allowed or approved and not yet ended, so one proposal changes the
  team once at most, whatever a restart replays. A restart in the middle of the chief's turn plays the turn
  again on its next driver, as for every tool call since M12, so a proposal can be made twice: with the setting
  off both copies are held. The plan runs again when the builder approves, and a new lead's role must be one
  no live lead has (round 3), so approving both adds the lead once and the second is refused with why; with
  the setting on, the second copy is refused by the plan before the gate is asked.
- **The fold stands behind the gate (round 3).** A `TeamChanged` credited to the chief (its action allowed,
  not decided) must cite at least one signal and only events that made one, or it does not fold
  (`Corrupt::NotSignals`), so a later build's planner cannot record a reason the chief was never given. The
  fold checks that each cited event made a signal; that it was one the open reflection was given is the
  gate's.
- **Revert.** `team.revert { project, change }`, the builder's alone: the log refuses a revert from anyone
  else. `ProjectState::revert(seq)` works it out from the log: each step undone, last first. A lead that
  joined is retired with the idle workers it took on since; a fold's lead is brought back and its workers moved
  back; a retired agent is brought back; a promoted worker is made a worker under its old parent again; a
  charter gets its old text. It is refused whole, with why, when an agent it touches is at work, a worker it
  moved has moved since, a charter it wrote was rewritten since (revert the later change first), the leads'
  budgets would pass the project's, it was reverted already, or it is the first team. A change reverted
  already names the revert to make now: the last of its chain of reverts (`ProjectState::last_revert`), since a
  revert that was itself reverted no longer stands; the history says the same. A revert is a
  `TeamChanged` with `reverts`, in the history like any change, and can itself be reverted. The chief is told
  with `InboxItem::TeamReverted`. What a reverted lead did stays done: its tasks, its merged work and its spend.
  A lead whose report waits for its delegator's review holds no open task and is idle, so a revert retires it;
  the report stays for review, and accepting it lands what the lead's branch for the task holds, as any accept.
- **The chief does not revert.** No tool reverts. To undo its own change, such as a role after which the score
  fell, the chief proposes a new one, retiring or folding that role, which passes the same bounds and cites the
  signals behind it. A revert restores exactly and is the builder's override; the chief's change moves forward
  and is bounded.
- **The history.** `ProjectState::team_history()`, a list of `TeamChangeRecord { seq, ends, at, by, round,
  change, reverted_by }` the fold derives: each `TeamChanged`, and for a log from before R3 each run of adjacent
  bare events of a lead joining, a worker moving or promoted, or an agent retired, as one change, since
  `form_team` and an approved change appended theirs together. A worker joining by delegation is not a change
  to the team. The app shows it as Team, History, and the terminal interface under the Team tab's tree: each
  change, when, by whom, in which round, its steps, its telemetry and its signals in words, and Revert, or why
  not.
- **Rounds.** A change takes effect at once: the open round's next delegation can go to a new lead. A stall's
  reflection starts in the score's append that opens the next round, so a change from it is made in that next
  round, which runs with it. The record keeps the round open when it was made, so a later reader, and R4's
  runner, tie a change of score to a change of team; the team at a round's opening is the log folded to it.
- **Pause, stop and the list (R8).** **decided (owner, 2026-11-28)**, as built in R3's round 3 (2026-11-18)
  - *A paused project applies no team change.* A reflection does not start in a pause, so the chief's change
    reaches a paused project only from a turn that was running when the pause landed, which R8 lets end.
    `chief_reshapes` holds it then, saying the project is paused. It stays held when the project resumes, as
    every held action does: the gate is not run again, as with a change held before the setting was turned on,
    and the builder who paused to look decides it.
  - *The builder's revert in a pause* goes through, as an approval does: it is the builder's own act. The chief's
    `InboxItem::TeamReverted` waits in its inbox, since nothing starts a turn, and its first turn after the
    resume is given it.
  - *A stop.* An agent a stop holds is at work for a team change, even one on no task: the stop keeps its work
    for the builder's start again. The plan refuses to retire or fold it, or to fold the lead of a stopped
    worker, whether the chief applies the change itself or the builder approves it, since the plan runs again on
    approval; a revert refuses to retire or demote it. Each refusal names the stop. A revert that brings an
    agent back, or moves a stopped worker back under the lead it left, goes through: nothing it holds is lost,
    and the stop still holds it. So start again never finds its agent retired, and no stop names one.
  - *The list.* A held change of the chief's is a held action, and its item says it is a change to the team and
    why it waits: the action's classification, which names the bound it passed, the signal it should not have
    cited, or the pause. A change the chief applied itself is not an item, since the list is for what waits,
    and sends no desktop notification; the Log and the team's history carry it. The alternative is a
    notification with no item.
  - *Stuck agents.* A retired agent is never listed as stuck. Its drivers' failures end with its retirement, as
    its wait for a driver does, so one a revert brings back is not listed for what came before; what reached it
    then waits unread for its next driver.
- **Skills and memory.** Unchanged by this setting: with "trial before commit" on, a skill change or a
  compaction still goes on trial.

## Store

**decided (owner, 2026-11-14)** A project's stored log stays readable. The log is the ground truth of real
projects and outlives the build that wrote it, so every later build must fold what an earlier one stored. A
field added to a stored event has a default that means what its absence meant, an event kind or a field is not
removed or given a new meaning, and a test replays saved logs from earlier builds. This is the one exception to
"nothing is kept for compatibility". It came from the evidence work, which added a required field to a report
and left a real project's log unreadable until the field was given a default.

**decided (owner, 2026-11-29)** "A change may break the log of a project in use, but only with a tested one-off
migration in the same change, named in its report, which the builder runs before restarting." The script is
deleted in the next change after it has been run. **decided (owner's rule, 2026-11-29)** A migration never
deletes a row: the fold requires sequence numbers 1, 2, 3 with no gap (`Corrupt::OutOfOrder`), and events,
notes and comments cite them. It replaces a row it takes out with `ProjectEvent::Removed { migration, what }` in
place, keeping its sequence number, time and actor; the fold does nothing with it, and the Log says "Removed by
the migration of <date>: <what>", so a reader knows it is no bug. Every later migration uses it. The first,
`scripts/drop-driver-set.py` (2026-11-29), takes out what PRD-83's removed driver pin wrote: each agent's
`driver_set`, and each `set_driver` call with its action's events, whether it went through, was held and
decided, or is still held. What else names such an action stays: the fold looks an action up only for the
action's own events. The migration script and its one-off executable test were deleted after the builder ran them, as
the owner's rule requires. Historical pre-migration rows and the migration result remain in the stored-log
fixtures and task review record.

**As built.** The saved logs are fixtures in `crates/x100-store/tests/stored_logs/<build>/<scenario>/`: each
table's rows as JSON lines, the stored text unparsed, with the paths of the machine that made them replaced by
neutral ones, and `facts.json`, what the writing build folded from them (each project's name, agents, drivers,
tasks and their reports, messages, actions, specs, jobs, trials, and every transcript read whole). The
`stored_logs` test puts each fixture into a new data directory as it was stored, opens it as the daemon does,
and requires that every row read into today's types without losing a field, and that the fold give the writing
build's facts. `scripts/save-stored-log.sh` makes a build's fixtures by playing fifteen of x100d's tests on the
fake harness, so between them they hold about 65 kinds of event. A build that changes the shape of a stored
event, a transcript entry, a terminal chunk or the daemon's log adds its fixtures in the same change.

**proposed** SQLite per project for the event log and the agents' transcripts, under the project's id in the
daemon's data directory. Attachments and generated files go in a content-addressed directory beside it.

**proposed** What belongs to the daemon and not to a project (machines, harnesses and their cool-offs,
credentials, the list of projects, and the jobs for the daemon's own routines) is in a daemon log of the same
form in the user's data directory, with the vault and the app's own settings.

**proposed** A client that finds no daemon on the socket starts one. The daemon keeps running when its clients
close. On Windows the relay (see Protocol) starts it inside WSL in the same way.

## Protocol

**proposed** JSON-RPC over a Unix domain socket.

- One event subscription covers the daemon's log and every project's, with a sequence number per log, so the
  sidebar can show every project live.
- A client starts by asking for a snapshot, then follows the stream after the sequence numbers the snapshot gave.
- **decided (the builder, 2026-11-28)** The client and an interface's session agree on this. `Client::start`
  returns at once and keeps trying until it holds the first snapshot, with the same backoff as after a lost
  connection: a socket with nothing on it, a relay that stops, or a daemon that hangs up or does not say welcome
  within `startup_timeout` is tried again, for as long as the client lives. Its `ready` gives `Ok` once the snapshot
  is held, and an error only when trying again cannot help: the daemon is another build, the daemon could not be
  launched, or the client was closed. `Client::connect`, for a command that should not wait forever, gives up after
  `startup_timeout` with `NoDaemon` and the last try's reason. Every snapshot is announced as `Change::Reset` on
  `Client::changes`, which is a broadcast, so a session that subscribes later misses it. A session therefore
  subscribes first and then reads `Client::is_ready`. If the client already holds a snapshot, the session takes
  it as if `Reset` had come: `Link::Up`, the files' names, the first project selected, what waits for the
  builder. `Reset`, `ready` and that read each lead to the same step once, whichever comes first. Until the
  snapshot, `Client::awaiting` says which step the client is on (the connection, the handshake, the snapshot) and
  `Client::last_error` why the last try failed. After `session::SAY_WHY_AFTER` (3 s) the window says that, in
  the words of `x100_client::words::Connecting`.
- An agent's transcript is too large for the event log. It is followed by a subscription of its own, opened when
  its view is.
- The same protocol goes over a network transport later, for other devices.

**decided (owner, 2026-11-14)** A client on Windows reaches a daemon inside WSL2 through a relay. The daemon,
the sandboxes and the drivers stay Linux programs. A Windows process cannot connect to a Unix socket inside the
WSL2 virtual machine, so the client starts `wsl.exe -e x100d relay [ARGS]`, and the relay carries the protocol
between its standard input and output and the daemon's socket. `ARGS` are the daemon's own: the relay reaches
the daemon that `x100d ARGS` would run, and if nothing answers it starts that daemon, which outlives it. The
relay ends when either side closes.

| Option | For | Against |
|---|---|---|
| Relay over `wsl.exe`'s pipes (chosen) | No listener: only someone who can already run programs as the WSL user can connect, which is who can reach the socket today. Nothing to authenticate. Starting the daemon stays in one place. | One `wsl.exe` process per connection. Works only within one machine. |
| Loopback TCP with a per-user token | One connection path for a later network transport | Every local process can reach the port, so the token is the only boundary: it needs a file only the user can read on both sides, on two file systems, and rotation. |

**proposed** The wire carries no promise between builds: a client and a daemon talk only when they are the same
build, and a mismatch is refused, never bridged. `hello` carries the client's protocol version and build id, and
the daemon answers with its own in `welcome`, or refuses with `unsupported_protocol` whose data is its welcome,
and ends the connection. The build id is 12 hex digits of a hash of `x100-proto`'s and `x100-core`'s sources,
which decide every shape on the wire and in a snapshot; `x100-proto`'s `build.rs` makes it, ignoring line
endings so a Windows checkout of a commit matches its WSL one. The protocol version is the version of the
handshake itself, and is raised only when `hello` or `welcome` changes shape. Each side reads only `protocol`
and `build` from the other's message before anything else, so even a build whose handshake is shaped otherwise is
told apart. A client that can start a new daemon sets `replace_if_idle: true` on its first `hello`: a daemon of
another build, or one whose program was replaced since it started, that no other client and no agent turn uses
answers `replacing: true` and stops cleanly, and the client starts the new daemon and connects to it. Otherwise
the daemon stays up and names why in `busy`; it moves onto a replaced program by itself, as the next paragraph
says. Tests keep both honest without anyone remembering: one checks the baked-in id against the sources,
and one fails when the handshake's shape changes until the version is raised. The client names both builds and
what to do: stop the daemon and start x100 again, which starts the daemon built with it, or use the x100 built
with the daemon. The terminal interface prints that and exits 5. The desktop app shows it in a window of its own
at the start.

**proposed (2026-12-01)** An install replaces the daemon's program on disk while the daemon runs, and the
daemon moves onto it by itself, between agent turns (`x100d` `upgrade`). Every `upgrade_check` (30 s) it compares
its program on disk with what it started from: `/proc/self/exe` marked deleted, or another device, inode, length
or modification time at its path. Once the program was replaced, the daemon's log says the upgrade is pending,
and the daemon starts again on the new program at the first moment no agent turn or compaction runs in any
project. Connected clients do not hold it: each connects again by itself, and follows the new daemon when it is
the same build, or says the daemon is another build in the words of `Stale::says`. A warm driver is ended as at
any stop (`stopped when the daemon restarted`), and its agent's next turn is on a new driver: its provider
session is not in the log, so the new daemon cannot resume it. To be sure no turn starts in the moment it
decides, the daemon first counts the turns each project's loop runs, and when there are none, holds every
loop's turns and counts again, letting them go if one started. If no such moment comes within the daemon
setting `upgrade_wait` (20 minutes), it drains: its log says so, no turn starts, a held `wait` ends its turn
with the usual answer that tells the agent to end it, and no `wait` is held. It starts again once the running
turns end; a turn still running a stall timeout after the drain began stops with the daemon, recorded failed
because the daemon restarted, and the new build takes it over as after any restart. The daemon then stops as on
SIGTERM, every driver ended and its socket, pid file and log let go, and the program starts the new one in its
place with the same arguments and `--upgraded-from` its build, in its own process group. The new daemon waits up
to 30 s for the old one to let go of the data directory's lock, which happens when the old process ends however
it ends, and its log names both builds. A host after-merge run, in a process group of its own, goes on through
the move and is recorded once, by the new daemon, as through any restart. A client's own `replace_if_idle` and a
daemon client started while nothing answered race the new daemon for the lock; one wins and the rest exit, so
one daemon serves.

| Option | For | Against |
|---|---|---|
| The old daemon starts the new one once it has stopped (chosen) | Children of the old one are reparented and reaped as it exits, so a host after-merge run it started is followed by the new daemon's group check, never left a zombie of the new one. Works with any lock that ends with its process. | A moment with no daemon, which clients already ride out. |
| `exec` the new program in place | Same pid, no gap in the process | The new image inherits the old one's children without knowing them: a finished one stays a zombie, which `killpg(pid, 0)` still finds, so an after-merge run would never be seen to end. |
| A client starts the new daemon (`replace_if_idle` only) | Nothing in the daemon | Never happens while the app or the builder's MCP server stays connected, which is always. |

**proposed (2026-11-28)** Once a client has held a snapshot, a connection that goes down, or a daemon of another
build that takes the socket later, leaves the client holding state the daemon has moved on from. `Client::stale`
says so in one place (`x100-client` `link`): the connection is lost, or the daemon is another build, and `None`
while the client follows the daemon. Every client reads it, and says it in the words of `Stale::says`, which end
with how that client is started again. The builder's MCP server answers no tool call while it holds: each call
is refused with those words, before it runs and after one the connection went down under, since a snapshot that
said a project was paused after it had been resumed on a new daemon once misled the builder. The terminal's full
screen and the desktop app show the words above whatever they show, until a daemon of their own build is back
and they follow it again.

| Option | For | Against |
|---|---|---|
| Build id and handshake version (chosen) | Nobody has to remember to raise anything: any change to a shape changes the id. Two builds whose shapes are the same still talk. | A change to a comment in those crates also makes the builds differ, so the daemon is started again more often than strictly needed. |
| Raise `PROTOCOL_VERSION` when a shape changes | One number | Every change to an event, a record or a fold changes a shape, so it would be forgotten, which is how 2026-11-14 happened. |
| Compare the git commit | Names a build a person can find | Any commit, even one to a document, makes them differ; a build from a copy without git has none. |

**proposed** x100's version is set once, as `version` under `[workspace.package]` in the root `Cargo.toml`,
and every crate takes it with `version.workspace = true`. `x100_proto::VERSION` carries it beside `BUILD`, and
the foot of both clients' Settings shows the two in one wording from `x100-client`. Nothing compares versions:
the handshake compares builds, and no stored shape holds the version.

**proposed** How a client connects is one type in `x100-client`, `Transport`: the socket
on Linux and macOS, the relay on Windows. `Options::from_flags` picks it for the platform, so an interface
names no platform. `--socket` and `--daemon` are paths on the daemon's machine, so on Windows they are WSL
paths. Without `--daemon` a login shell inside WSL finds `x100d` on its `PATH`. The relay runs as WSL's
default user unless `X100_WSL_USER` names another, and it refuses to run as root: a root daemon would keep
projects apart from the builder's own and run agents as root.

**As built.** Everything that holds state (core's folds, the protocol, the client library) is the same code on
every platform. What differs is in two small modules: `x100-client`'s `platform` and `transport`, and the
desktop app's `platform`. On Windows a project's folder is a WSL path everywhere in the app; a path pasted
from Windows (`C:\code`, `\\wsl.localhost\Ubuntu\home\ada`) is turned into its WSL form when typed. Turning a
WSL path into a `\\wsl$` one is needed only to open a file in a Windows program, and nothing does that yet.

## API resources

**proposed** The resources the design needs. The protocol is JSON-RPC, so a resource is a kind of record that
methods act on (`drivers.list`, `drivers.stop`) and that appears in the snapshot and the event stream. They are
written as paths here. The first four belong to the daemon, the rest to one project.

| Resource | What it is |
|---|---|
| `/machines/` | Computers or VMs that run drivers, each with the harnesses on it and its cap on live drivers. v1 has one. |
| `/harnesses/` | Agent programs x100 runs as drivers, with what each supports and its models at each effort level and price. |
| `/credentials/` | Credentials by reference: the hosts each may reach, the commands that may receive it, the projects that may use it. Values go in and never come out. |
| `/projects/` | Projects, with the sidebar's live state and agent count, each project's settings (Ask me about, total budget, allowed harnesses), its objective, and the address of its development build. |
| `/rounds/` | A project's rounds of its objective: each round's budget, state, spend, and its score as recorded. With the spend at each score they draw the curve of the best score against money. |
| `/events` | The subscription: a snapshot, then every later event, from the daemon's log and each project's. The Log tab is a project's part of this stream, rendered. |
| `/agents/` | The team: role, parent, charter, effort range, a lead's budget, sandbox, state, current task, current driver. |
| `/agents/{id}/inbox` | What has been delivered to the agent and not yet handled. |
| `/agents/{id}/waits` | What the agent is waiting for, each with its deadline. |
| `/agents/{id}/transcript` | The agent's work across all its drivers, in x100's own format, with each handoff marked. Following it is the live view. Subagents' own entries are in it too, each with its spawning call as `parent`. |
| `/threads/` | The threads of a project, an agent or a task: each driver's own and each subagent's, with task, model, times, state and whether its capture is partial. Reading one pages it by one cursor over the transcript and the project's log; following it is the live view (`threads.list`, `threads.read`, `threads.subscribe`). |
| `/drivers/{id}/terminal` | A terminal driver's screen: the bytes its program wrote, recorded and followed live. |
| `/drivers/` | Every driver, live or ended: agent, harness, model, effort, machine, state, context fill, cost, its start pack, the driver it replaced, and why it ended. Stopping one hands its work on. |
| `/tasks/` | Raised and delegated work, as a tree tied to the specs: what is asked, its parent and the spec sections or line items it serves, delegator, assignee, effort needed, status, progress note, report, and its thread of comments, recordings and reports. |
| `/messages/` | Messages between agents, and between the builder and the chief, which is the chat. |
| `/jobs/` | Scheduled jobs: owner, when and how often, what it does, next firing, state. |
| `/actions/` | Everything agents asked to do, with kind, risk and decision. Held ones take Approve or Deny. |
| `/specs/` | BRD, PRD and ADD, with author, revision and status. |
| `/files/` | Files the project holds outside the code, chat attachments included, and evidence: a recording that names the task it shows. Each has a thread of comments. |
| `/ledger/` | Every charge: driver, agent, lead, tokens, cost. With the budgets on projects and leads, it makes the Budget tab. |
| `/memories/` | Each agent's notes. Read-only in the agent's view. |
| `/skills/` | Shared and per-agent skills, with versions. Read-only in the agent's view. |
| `/trials/` | Reflection's tests: the proposed change, the eval set, both arms' runs and scores, the verdict and the decision. |

Agents reach the same resources through their tools, as the table in
[Delegation](#delegation-the-inbox-and-waiting) shows. Every tool call is also an entry in `/actions/`.

Later, not v1: devices, for more than one device on a project; apps and their deployed versions, for the Preview
selectors; and the Infra map's providers and services.

**Not resources of their own.** Each of these looks like one, and another already covers it:

- Questions to the builder: `Message::is_builder_question` is used by the inbox, chat tags and steer signals.
  While the chief has a question open, the builder's next message is read as its answer, not a steer. No wait
  names a question: the reply reaches the chief's inbox, which ends its wait.
- Starting a worker: delegating to a new worker starts it, so there is one `delegate`, not a tool to start a
  worker and another to give it work.
- The chat: it is the messages between the builder and the chief.
- The Log: it renders `/events`.
- Handoffs: a handoff is the new driver naming the one it replaced, and why.
- Reports: a report is how a task ends.
- Reflections: Reflect now is a task delegated to the chief, its changes are commits and events, and a team change
  it proposes is a held action, or under the project's setting one event the chief applies.
- `team.toml`: it describes the same team as `/agents/`. The event log is the truth. `team.toml` is written from
  it for people to read, and a proposed team change carries a new one.
- Settings: they are fields of the project. Lead budgets and effort ranges show in the Team, Budget and Settings
  tabs but live only on `/agents/`.
- Models: a model matters only as something a harness runs at an effort level, so models are listed under their
  harness.
- Sandboxes: there is one per agent, so a sandbox is a field of the agent.

Two look redundant and are not. The inbox looks like a view over messages, tasks, jobs and actions, but it holds
what they do not: which of them an agent has been given and not yet handled. Waits look like jobs, but most waits
are on something other than time. Only a wait's deadline is a job.

## Interface

**decided (owner, 2026-11-11)** GPUI. It was chosen because the product needs many live terminals and a dense,
animated layout, which is what Zed already does with it. **decided (owner, 2026-11-14)** Target platforms are
Linux, macOS and Windows. On Windows the desktop app and the terminal interface run as native Windows programs,
and the daemon runs inside WSL2 (see Protocol). Running the app itself inside WSL, through WSLg, still works.

| Option | For | Against |
|---|---|---|
| GPUI (Zed's) | GPU-rendered, proven in a large app with terminals and editors in it, fast | Young API, docs thin |
| Iced | Mature, simple model | Text and complex layout less proven at this scale |
| egui | Fastest to build with | Immediate mode fights the polished look the marketing page shows |
| Slint | Solid, designer-friendly | Own language, licence terms to check |

Verify GPUI's state on the three target platforms before building on it, WSL above all, since a GPU-rendered
window under WSL depends on WSLg.

The app needs a terminal view (for a terminal driver's raw terminal, behind a toggle on its thread), Markdown
rendering (specs, chat, the assistant's words in a thread), a list that updates in place, images, and the orb from the marketing page's hero only
if wanted.

**proposed** What spike S1 found, which the app is built on (`spikes/gpui/REPORT.md`):

- GPUI comes from a pinned git revision of Zed's repository. The crates.io release is a year old and renders
  through Vulkan only.
- Under WSL the app chooses X11 in code. Over Wayland, WSLg gives GPUI only a software renderer.
- Zed's terminal, Markdown and widget crates are GPL and x100 cannot depend on them. The app has its own terminal
  view on `alacritty_terminal` and its own Markdown view on `pulldown-cmark`.
- A view that holds often-changing children is not cached. Its rows are.

**proposed** An agent's look is part of the contract. `Appearance` in `x100-core` is an outline and an optional
colour, both closed enums. It is recorded when the agent is created and changed by `AppearanceSet`, through
`agents.set_appearance`. A new agent's look is rolled from a `Dice` source that sits beside the clock, so tests
and scripted runs seed it. Every face in the app is drawn by one widget from the agent's look. Primary buttons
and toggles are one glass widget each. The UI is borderless across panels, cards, inputs, modals and controls;
only the liquid-glass primary action buttons (`glass::primary`, `glass::primary_icon`) carry a rim. All other
clickable controls (icon buttons such as the `+` attach button and sidebar settings gear, clickable labels such as
the model picker and chat thought headers, sidebar items, tab bar items, left-drawer navigation items, and
secondary actions) use `widgets::clickable` / `widgets::clickable_active`, resting at
`theme::INTERACTIVE_IDLE_OPACITY` and brightening to full white on hover. The sidebar is resizable by dragging
between it and the chat panel, shows each project's agent count as a number beside an agent icon, and opens
Settings for every project from a gear icon in its bottom-left corner. The Team tab keeps only the Agents view
(no Drivers/History or team/output switchers) and splits an agent's view into a resizable top/bottom layout: the
agent's team on top and its thread and reflection on the bottom, collapsed by default to a bottom strip showing
the agent's most recent thought. GPUI has no radial gradient, blur or rounded clip, so the glass's inside
(its highlight, drifting light, pointer glow and ripples) is worked out pixel by pixel as the mock's CSS would
draw it and painted as one image clipped to the pill, again only when what it shows changes; the rim and glows
are GPUI shadows. The first run opens with a short shape morph into the message box.

**decided (owner, 2026-11-14)** The Preview tab shows the project's page inside the panel in v1, at the address
an agent's server was made reachable at (see [Sandbox](#sandbox)). The operating system's own web view does it,
in a separate process for that tab only, so no browser engine renders the app's own interface (see
[Constraints](#constraints)). It waits on installing WebKitGTK's development package, which only the owner can
do. Until then, and wherever the helper cannot run, the tab is a link that opens the builder's own browser.
**decided (owner, 2026-11-28)** On Linux it stays a link unless the builder installs `libwebkit2gtk-4.1-dev`
(`sudo apt-get install libwebkit2gtk-4.1-dev`).

**proposed** How it is built:

- `x100-preview` holds the helper, a binary built with `--features webkit` on Linux or `--features webview2` on
  Windows, and the library the app uses to run it. The default workspace build leaves the binary out, so Linux
  builds need no WebKitGTK development package.
- On Linux (X11), the helper owns one WebKitGTK 4.1 view and reparents its GTK window into the app's X11 window.
  On Windows, the helper creates a `WS_CHILD` Win32 window parented to the app's HWND and hosts an Edge WebView2
  controller inside it, using physical device-pixel coordinates matching GPUI.
- The two talk in JSON lines: the app sends `load`, `place` (a rectangle in the window's device pixels),
  `hide`, `blur`, `back` and `reload` on the helper's standard input, and the helper sends `page` (address,
  whether it can go back, whether it is loading) and `focused` on its standard output.
- A click on the page takes keyboard focus, and the helper says `focused`; the app's next mouse-down anywhere
  outside sends `blur` to hand focus back to the app's window.
- The app starts the helper the first time the tab shows a page, places it on every frame the page area is
  drawn when its rectangle changed, hides it when another tab, another project or a modal is drawn instead, and
  stops it when the address goes or the view does. The helper quits when its input closes, so it never outlives
  the app.
- The app finds the helper at `X100_PREVIEW_HELPER`, or as `x100-preview` (`x100-preview.exe` on Windows) beside
  its own executable. It embeds in a Windows HWND and an X11 window; on Wayland and macOS the tab is the link.
- Folding `PortExposed` records `preview_command` (`command` and `port`) on the project and keeps it after the
  process ends. When a project has no running preview address but has a recorded `preview_command`, opening the
  Preview tab calls `projects.start_preview` so the daemon starts a dedicated preview server on the project's
  main checkout and exposes it on `127.0.0.1` automatically.

**decided (owner, 2026-11-14)** A terminal driver's screen is shown without its program's own input box and the
hint lines under it, in both interfaces, live or ended. Nobody types into a driver's terminal from x100, so they
only take room. There is no setting to show them.

**proposed** How it is decided and drawn:

- One rule, `x100-client::chrome`, says how many rows at the bottom of a screen are the box and its hints, from
  the screen's rows as text and the driver's harness kind. Each known program's box is matched by its shape,
  anchored at the bottom of the screen. Claude Code's is a rule of `─`, the `❯` prompt, a second rule and the
  hints under it, with its right-aligned effort hint above the box when shown. Codex's is the `›` prompt between
  two blank rows, then the model's line and the key hints. The rule was written against Claude Code 2.1.325 and
  Codex 0.167.1, from screens recorded on the fake provider at several sizes and moments, kept in
  `x100-client/tests/data/screens`.
- When the bottom does not have that shape, nothing is hidden, so a version that draws its box differently
  shows its whole screen rather than losing output. A harness without a known layout hides nothing. A line above
  the box, such as the "working" line, is output and stays.
- The pane shows the screen as if it ended above the box: the desktop app paints, places the cursor, selects
  and scrolls only that far, and the terminal interface shows only those rows. The size asked of a live driver
  (`terminal.resize`) is what the pane holds plus the box's rows, so the conversation fills the pane. The box's
  height is worked out again whenever the screen changes, and a change in it asks again once it settles.

**decided (owner, 2026-11-14)** "+" in the message box opens a real file dialog, not a field for a path, and
files can be dragged and dropped onto the box.

**proposed** How each platform picks and drops files:

- `x100-app`'s `platform::FileDialog` is chosen once at start-up. On macOS and Windows it is GPUI's dialog, the
  system's own. On Linux it is GPUI's too, which asks the XDG desktop portal. Inside WSL it is Windows' own dialog
  (`System.Windows.Forms.OpenFileDialog`, several files at once), started through `powershell.exe` off the UI
  thread. Each Windows path it prints is read at its WSL path: `C:\x` at `/mnt/c/x`, `\\wsl.localhost\<distro>\x`
  at `/x`. WSLg's own portal does not work: its GTK backend is started by systemd, which has no display, so a
  request fails after about a minute.
- A cancelled dialog adds nothing and says nothing. Where no dialog can be opened at all (PowerShell missing or
  WSL's Windows interop off, or a Linux desktop with no portal), the box says why and shows a field for a file's
  path in its place.
- A drop on the box takes the files GPUI hands over from the desktop (XDND on X11). While a drag is in the window
  the box says it takes files, and lights up while the pointer is over it. GPUI ignores hover while the last input
  was a key and counts a desktop drag as no input, so the box sends GPUI a pointer move where the drag is.
- Under WSLg, files cannot be dropped from Windows Explorer: the window Windows shows for a Linux app accepts no
  drops. A drop from a Linux program, such as Thunar under WSLg, works.

**proposed** The terminal interface is built with ratatui, on the same `x100-client` crate as the desktop app.
Neither interface holds logic of its own beyond drawing and input.

**As built (M7).** `x100` depends on `x100-client`, `x100-core` and `x100-proto` only.

- The app's agent view is a GPUI `list` with one item per driver session, aligned to the bottom and following its
  tail. Each item is a terminal view as tall as the lines it holds: a log's scrollback and lines written, or a
  recorded screen's scrollback and rows above the program's box. The terminal view never scrolls itself, so the
  wheel always moves the stream, and it builds and paints only the lines inside what the window shows. A live
  terminal program is asked to draw at the size of the list's visible area. Older sessions are spliced in at index
  0 when a scroll reaches the top item; the list keeps its anchor on the item that was on view, so nothing moves.
  The memories, skills and trials under it are folded to a row each until opened, held by the view of that agent,
  so they survive refreshes and reset when another agent is opened.
- The words for log events and an agent's output log live in `x100-client`, so both clients say the same thing.
  The mapping from state to rows is still written once per client.
- The Log's lines are the exception: they are made in `x100-client::loglines`, which the app's Log tab, the
  terminal's Log tab and `x100 log` share. A successful low-risk action is projected as one outcome line,
  carrying its rating and the rule or reason recorded at the gate. The task comment from a successful
  comment call is that action's outcome and names the task by its roadmap number. Medium and High ratings,
  and held, approved, denied or failed actions retain their important rows. Repeated routine actions group by
  agent, request and classification across pages and appended batches. Log page ranges count as one request
  kind. Egress counts are for reads and use the 30-second window in [Gate](#gate). Events remain in the log,
  and `LogLines::raw_iter` exposes every row for audit. `x100 log` folds the history it reads at once; with
  `-f` it folds within each read, since a printed line cannot change. `x100 log --raw` prints every event, one
  line each, none folded or hidden, for audit.
- Tabs: Chat, Held, Team, Specs, Tasks, Budget, Log, Preview, Settings (plus Infra when linked). An agent opens to any depth, with
  its agents, output, waits and jobs, memory (long-term notes and scratchpad, apart), skills and trials. A terminal driver's screen is drawn through
  `vt100`, without its program's input box. A secret is typed masked and never drawn.
- The last project and tab are kept in `x100-tui.state` beside the daemon's socket, and on Windows in
  `%LOCALAPPDATA%\x100`.
- Single commands print one tab-separated record per line: `projects`, `new`, `send`, `chat`, `log`, `actions`,
  `approve`, `deny`. `chat` and `log` follow with `-f` and stop at `--until TEXT`. Exit codes: 0 done, 1 refused
  or failed, 2 usage, 3 no daemon, 4 timed out, 5 the daemon is another build.
- The Team tree shows each agent's outline as a one-column glyph in its colour: 24-bit when `COLORTERM` says so,
  the nearest of the 16 named colours otherwise, none with `NO_COLOR`. `l` on an agent's page changes the look.
- `n` and `e` on an agent's skills page write a skill.
- **As built (R1).** `x100-client::objective` holds the Budget tab's objective section (`Rounds`), the curve's
  arithmetic (`plot`, which scales the best score against spend into any box with its origin at the top left)
  and the Settings form (`Form`, which reads back an `Objective` or names the field it cannot read). The app
  draws the curve as placed elements, the terminal interface in Braille. In the terminal interface, Enter on
  the Objective row asks each field in turn, filled from the objective in force; a bare number of time is
  minutes; the eval's network is an On and Off switch in the app and a yes or no question in the terminal.
  `screenshots/climb.toml` is the one scripted climb, used by both interfaces' objective tests and by
  `capture-climb.sh`, which waits on the window holding still and on the daemon (through `x100 chat` and
  `x100 log --until`) rather than on fixed pauses.
- **As built (R6b).** `x100-client::roadmap` holds the Tasks tab's rows (`Roadmap`, from the fold and the
  builder's `Folding`) and a task's or a file's thread (`Thread`) for both interfaces, so neither works out
  which tasks show or what a thread says. See [The roadmap](#the-roadmap).
- **As built (2026-12-01).** `x100-client::task_view` holds the Tasks tab's filter controls and
  `x100-client::timeline` its timeline layout, for both interfaces; the app's `tasks` module draws the table, the
  timeline (`tasks/timeline_view.rs`) and the chart (`tasks/chart.rs`), the two last from the daemon's
  `tasks.times` and `tasks.series`.
- Settings has Integrations, the project's Homebox link and Deploy now. The Homebox key is typed masked. GitHub's
  sign-in by code is offered where the daemon offers it and is untested.
- **proposed (2026-11-20)** Settings for every project. `x100-client::daemon_settings` holds the daemon's
  settings as both interfaces show them. `Field` names each one `daemon.set_setting` takes, with its group, label,
  sentence and protocol name, how its value reads (`shown`) and is typed (`typed`), the change a typed value asks
  for (`parse`, which checks the form only and leaves the rest to the daemon), and the change back to its default
  (`reset`, `None` for the projects root, whose default is the daemon's own and has no `DaemonSetting`). `rows`
  reads them all from the daemon's state. The app's `DaemonSettingsView` and the terminal's `Where::Daemon` draw
  from it and send `daemon.set_setting`; neither holds a value of its own, so what shows is what the daemon's
  events folded to. The app's field is filled again from that state when the daemon's value changes and when a
  change is answered, since the answer and the event may arrive in either order. The app's `DaemonSettingsView`
  renders as a modal overlay over the window (toggled by `Session::settings_open` while keeping the active project
  underneath and hiding any native preview pane), with a left panel of categories and live search and a right pane
  sharing `settings::ui` field components with `SettingsView`. Project settings use the same compact single-line
  rows, `(?)` hover tooltips, right-aligned values, plain flat buttons (no liquid glass style), toggle switches,
  dropdown selects, and native file/folder pickers (`platform::choose_folder` / `choose_files_with` +
  `ui::folder_picker` / `ui::path_list_picker`) for all path settings. Text fields emit `InputEvent::Changed` and
  `InputEvent::Blur` and auto-save on blur, Enter, or a 600ms debounce timer without "Set" confirmation buttons;
  selects, toggles, and pickers save immediately on click. `ChatView` follows the CEO's transcript via
  `Client::follow_transcript` (`chat::activity::ActivityFeed`) to stream live thoughts and tool calls directly
  into the chat with an elapsed working timer and click-to-expand details. An expanded turn's steps are a list
  of their own, at most `activity::VISIBLE_STEPS` (25) lines high, scrolled by the turn's `ScrollHandle`, which
  is sent to its foot on each render only while it was there at the last one; a fold button sits under it. A
  step's line is `x100_client::words::step`, which says a verb once when the target already opens with it. `markdown::Markdown::parse_naming`
  puts each id a message or a comment names (`tsk_`, `agt_`, `cmt_`, `msg_`, `spc_`, `fil_`, `evi_`) by the name
  `refs::named` gives it: an agent by its role, a task by its number and title, the others by a short label.
  Each is a link that `MainPanel::open_ref` opens where `refs::place` says. The chat, the task, file and spec
  threads (`ThreadView`) and a merge's line comments (`ReviewView`) all draw bodies this way; the threads and
  the review send a click up as an `OpenRef` event. An id the project does not hold, or one among other code
  in backticks, stays as written; an id alone in backticks is drawn by name. Only the window changes: the
  stored text keeps its ids. The binary starts the client with
  `Client::start`, which returns at once, and opens the opening first: `loading::Splash` on a see-through
  `WindowKind::PopUp` with no frame (on X11 a window the window manager leaves alone; on Windows the desktop
  window manager is also told, through `winsafe`, to draw no frame, border or shadow round it). Its ball follows
  `site/x100/glass.js`'s shading and is drawn on the CPU, on every core, into a `RenderImage`; `loading::Timeline`
  says where it is. When it covers the window, the main window opens under it on `Session::connecting`, whose
  `session::Link` is `Connecting` until the window takes the first snapshot (see Protocol for how a session made
after it does), then `Up`, `Down` or `Failed`, and the cover fades once
  that window has the focus. The UI font is Inter, bundled in
  `assets/fonts` (SIL OFL 1.1) and registered by `x100_app::init`. `harnesses.connect` and
  `harnesses.disconnect` persist multi-account provider entries in
  `DaemonSettings.accounts` (`HarnessAccount` with `HarnessAuth::Login` or `HarnessAuth::ApiKey`), giving each
  account its own `HarnessId`, optional label, vault credential or login path, and distinct router `Account` for
  seamless handover.

### The builder's MCP server

**proposed (2026-11-27)** `x100-mcp` is a third client of the daemon, for an outside agent that acts as the
builder: Claude Code imports a project, talks to its chief and settles what waits for the builder, while the owner
watches the same project in the app. It is a stdio MCP server named `x100`, on the official SDK (`rmcp`) that
`x100-orch` serves the workers' tools with. How to register it is in `docs/MCP.md`.

- It is a crate of its own, not a binary of `x100-tui`, so neither carries the other's dependencies: the
  terminal interface has no MCP SDK and the server has no ratatui. It depends on `x100-client`, `x100-core` and
  `x100-proto` only.
- It holds nothing of its own. Each reading tool words the state `x100-client` folds, in the words both
  interfaces use (`words`, `wording`, `loglines`, `roadmap`, `review`, `waiting`), and each acting tool is the
  daemon method the app calls for the same thing. A message answers the chief's open question by default, as
  the composer does.
- One table in `tools.rs` names every tool, says what it does and lists its parameters. The listing's JSON
  schemas and the check of each call's arguments are both made from it, so they cannot disagree.
- It reaches the daemon on the first call, starting it as the other clients do, so it answers its own client
  at once. A call made while the daemon cannot be reached says why, and the next one tries again.
- `wait` blocks until the project's log moves past a sequence number (or a new chat line, a new item waiting
  for the builder, or a quiet team), up to a timeout of 60 seconds by default, and reports what changed with the
  number to wait after next. A caller follows the work without polling.
- Answers are plain text with ids, made for a model to read. A refusal is a tool result with its reason, not a
  protocol error. Credentials are never taken or shown; harness accounts, integrations and connecting a
  decision model stay in the app. A binary file read is saved under the system's temporary folder and its path
  given.
- **proposed (2026-11-28, PRD-80)** `daemon_settings` and `change_daemon_setting` read and change the daemon's
  own settings with `x100_client::daemon_settings`, as the app's and the terminal's daemon pages do, through
  `daemon.set_setting` and `decision_model.set_enabled`. A field whose `ask_before_on` is `Some` is turned on only
  by a call that gives back a code the server made at random when it refused an earlier one (`confirm.rs`: one
  setting and value, once, five minutes, in memory). Agents have neither: their tools are `x100-orch`'s catalogue,
  which `no_agent_tool_reads_or_changes_the_daemons_settings` holds apart from these, and the daemon's socket is in
  no sandbox.
- Tested by `crates/x100-mcp/tests/builder.rs` against a real `x100d` on the fake harness, with an MCP client on
  the server's stdio.

## Multi-device and remote machines (later)

**proposed** Each machine runs `x100d`. One is the project's home and holds the log. Other machines are runners
that the home daemon starts drivers and sandboxes on. Choosing a machine becomes part of finding a driver, and a
takeover can move an agent to another machine: its sandbox is rebuilt there from its last checkpoint, and work
done since that checkpoint on a machine that is gone is lost. Phones and other computers are clients of the home
daemon. Machines talk over the builder's own private network. There is no x100-operated server.

Not decided, and not needed before V2: whether a relay run by the x100 project is acceptable for devices that
cannot reach each other directly. It contradicts "no server" but is what makes a phone work away from home.

## Licence

**decided (owner, 2026-11-13)** MIT alone, in one `LICENSE` file at the root.

## Code from elsewhere

**decided (owner, 2026-11-11)** x100 shares no code with any other project. It may take concepts from prior work,
and everything it needs is written down in these documents, so they stand on their own.

## Defaults the owner may want to overrule

None of these blocks work. Each is built as written unless the owner says otherwise.

1. The gate does not ask about every shell command inside a sandbox.
2. The delegator, not a classifier, states the effort a task needs. The chief's own effort is the exception
   (owner's request of 2026-11-14, decided 2026-11-17): the chief has no delegator but the builder, so the
   rating of the builder's first message and of each new task of the builder's sets the chief's effort and the
   tier of its model, unless the builder set the chief's range (see [The chief's model and effort](#the-chiefs-model-and-effort)).
3. The terminal interface uses ratatui.
4. An agent has one driver at a time. Work that should run in parallel goes to workers.
5. A takeover always rebuilds the new driver's context from x100's own records, never from a provider's own
   resume, even on the same harness.
6. Drivers do not outlive the daemon, so a daemon restart is a takeover for every working agent.
7. After three driver failures in a row the agent is held and tried again after a backoff; its task is never
   reported failed for it (the owner overruled the earlier default on 2026-12-01, after T-214).
8. A compatible driver only has to meet the task's effort, so a takeover may run at a lower effort level than the
   driver it replaces when the task needs no more.
9. Trial before commit is off for a new project. A trial runs each arm three times, and a change needs to be no
   worse on every check and at least a tenth better on one measure to be committed.
10. The lab's cap is a tenth of the project budget.
11. Team changes are not put on trial in v1.
12. Accepting a task merges the assignee's branch into its delegator's, and the chief's report merges its branch
    into the project's main branch.
13. After the first team, every change to the team is held for the builder in v1.
14. Budgets count cost at list price, also under a subscription login.
15. A headless driver's provider login is an API key in the vault. A terminal driver uses the builder's local
    login, of which its sandbox shows only what the program needs, read-write since the program rewrites it on
    a refresh (see [What a sandbox shows of a login](#what-a-sandbox-shows-of-a-login)). x100 itself never reads
    it.
16. Opening an agent shows its terminal for watching. The builder does not type into it.
17. Without an OS keychain the vault's key is a file only the builder's user can read.
18. A round of the objective that ends by its budget or its time merges nothing the chief has not reported,
    and is scored on main as it stands.
19. The task tree names only its top two levels, epic and story, and is as deep as the work. The chief links the work it opens at the top to a written specification. The first setup task names the BRD whole. The builder can create an issue directly at any level.
20. A comment on finished work reopens nothing. It reaches the owner, which answers; a change it asks for is a
    follow-up the owner raises under the finished task, and the chief takes it up as new builder's work.
21. Evidence lives in its own task's thread; an epic counts the recordings under it rather than listing them.
22. (R12) A worktree's ignored files are removed once its agent's work has merged and it holds no other task,
    with no setting to keep them: the next task builds again. A new project keeps no build room until the builder
    sets one.
23. (R12) Every start pack carries the repository's `AGENTS.md` from main, and no other instruction file: not
    `CLAUDE.md`, which in this repository only points at `AGENTS.md`, and never a file outside git such as
    `CLAUDE.local.md`.

One question is left for V2: whether a relay run by the x100 project is acceptable for phones (see
[Multi-device and remote machines](#multi-device-and-remote-machines-later)).

Log selectors share `x100_client::loglines::View`. The projection retains each row's first sequence
as its reference and its latest represented raw sequence as `through`. Compact excludes only the
typed housekeeping predicate; Housekeeping adds those rows and Audit uses raw rows. MCP reconstructs
the history through a page's raw cursor before selecting changed groups, so groups keep their
reference and cumulative count across stateless calls. This reads the prefix again per call.
The desktop and terminal retain their projection while ingesting pages and append batches.
Compact terminal follow output may repeat a row's sequence to update its cumulative count.
Raw follow output keeps one event per line in sequence order. A loaded page containing only
hidden housekeeping automatically reads an older page, so Compact can reach meaningful outcomes.
Numeric cursors carry no log-generation identity: a rewritten store that reuses a valid sequence
range cannot be distinguished by the cursor alone.

### Decision cards (PRD-94)

`Message.question` and the message tool's `question` field carry an optional header and two to four
`Choice` records (label, description, recommended). They default to absent and omit absent values on write,
so existing logs still read. A recommendation is allowed only on the first option. A structured question
counts as open even without punctuation or an explicit reply wait. `x100_client::questions` projects cards
in chat order, formats numbered history and converts replies to the chosen label or `free-form: <text>`.
The app, terminal and MCP use that projection; explicit reply ids select their question and an ordinary
send selects the oldest. MCP accepts either message or choice, refusing both together and invalid numbers.

Terminal sends resolve the target id and option label from one immutable project snapshot through
`questions::terminal_answer`. `questions::prepare` rejects a choice when its card has closed, before
an app send takes the draft or its attachments. A plain question still accepts an attachment alone;
a decision with options needs a choice or nonempty text. Numeric shortcuts require unmodified keys.

**Decided (owner, 2026-12-03).** Builder task edits use issue fields. The project writer applies each patch to the latest folded record under its write lock and checks an optional expected revision there. A builder creation records its client request id for replay and retries. The builder authors its own specification revisions. Person assignments prevent agent delegation. Edit notices enter the agent inbox without starting a turn or ending a wait. The daemon writes the edit summary to the thread. Reflection counts direct builder comments as steering and excludes these automatic summaries. A passive edit can join a running worker turn or a turn started by another item. It cannot wake a held wait.
