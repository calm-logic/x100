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

- The daemon preserves existing projects and histories on upgrade, starting with 0.1.0.
- Nothing here was checked against current library versions. A milestone that adopts a library first confirms
  that the library does what this document assumes, on the target operating systems.

## Contents

| Section | What it covers |
|---|---|
| [Constraints](#constraints) | The fixed rules every part obeys. |
| [Shape](#shape), [Crates](#crates) | The daemon, its clients, and the Cargo workspace. |
| [Domain model](#domain-model) | Events, entities, state machines and the invariants to prove. |
| [Agents and runs](#agents-and-runs) | The centre of the product: who owns the work and what does it. |
| [Harnesses](#harnesses) | The agent programs, and the two ways of running each. |
| [What lives outside a connection](#what-lives-outside-a-connection) | The records and the start pack any connection rebuilds from. |
| [Finding a connection](#finding-a-connection) | Compatibility, allocation, cool-offs, budgets, and the project lead's model and effort. |
| [Capacity](#capacity-usage-windows-room-and-the-queue) | Usage windows, the machine's room, and the queue when either is short. |
| [Reuse, compaction and retirement](#reuse-compaction-and-retirement) | Keeping a connection between tasks, and when to end it. |
| [Handoff](#handoff) | Moving a run's work to a new lease on another connection. |
| [Delegation, the inbox and waiting](#delegation-the-inbox-and-waiting) | How work moves through the tree, and the agents' tools. |
| [The task tree and threads](#the-task-tree-and-threads) | Tasks tied to the specs, their threads, and where a comment goes. |
| [Landing on main](#landing-on-main) | Every accepted task lands on main as one squash commit, its merge request, what its reviewer sees of it and the coverage a report carries; nothing holds a landing for what it deletes, since git keeps it. |
| [Review before merge](#review-before-merge) | Which merges wait for the builder, the check command, a merge's diff and comments on its lines. |
| [Working on GitHub](#working-on-github) | Proposed: tasks as issues, landing through pull requests, claims between machines, and who is trusted. |
| [After a merge into main](#after-a-merge-into-main) | The builder's command run once x100's merges into main stop for a while, on the host or in a sandbox. |
| [What needs the builder, pause and stop](#what-needs-the-builder-pause-and-stop) | One list across projects, the notification, and the builder's controls. |
| [Scheduled jobs](#scheduled-jobs) | The one clock that fires everything time-based. |
| [Sandbox](#sandbox), [Vault and auth proxy](#vault-and-auth-proxy), [Gate](#gate) | Containment, credentials and approval. |
| [A repository x100 did not create](#a-repository-x100-did-not-create) | Opening one, what its sandboxes see, disk, the checks as evidence, and its rules (R12). |
| [The builder's paths outside the project](#the-builders-paths-outside-the-project) | Granting a file or folder by `@` or by approving a request, what sandboxes then show, and the line no grant crosses (R16). |
| [Evidence](#evidence) | Recordings of finished work, and the rule a report keeps. |
| [Integrations](#integrations) | Homebox and GitHub, and deploying. |
| [Commands on another machine](#commands-on-another-machine) | Reaching a machine over SSH, its host key, a run there, and what ends with it. |
| [Skills and reflection](#skills-and-reflection) | Machine-wide skills library, project overrides, read-only assets and files on disk. |
| [Outcome signals and reflection without a button](#outcome-signals-and-reflection-without-a-button) | What reflection learns from, and when the project lead reflects by itself. |
| [The project lead reshapes the team](#the-project-lead-reshapes-the-team) | Removed: there is no team to reshape. |
| [Store](#store), [Protocol](#protocol), [Gateway](#gateway), [API resources](#api-resources) | Persistence, what clients talk to, and the phone's way in. |
| [Interface](#interface) | The desktop app and the terminal interface. |
| [Several machines](#several-machines) | Linked daemons, each with its own projects. |
| [Licence](#licence), [Code from elsewhere](#code-from-elsewhere) | Licensing and provenance. |
| [Defaults the owner may want to overrule](#defaults-the-owner-may-want-to-overrule) | The proposed defaults most worth a second look. |

## Constraints

- **decided** Interface and backend in Rust. No browser engine renders the app's own interface.
- **decided** Open source. Prefer existing open-source parts and the owner's own systems to new infrastructure.
- **decided** Agents never hold credential values. References only, injection outside the agent, redaction,
  audit. The one exception is the token of the provider login a terminal connection runs on (see
  [Harnesses](#harnesses)).
- **decided** Explicit state machines are verified, not only tested.
- **decided** The interface is a client of a daemon from the first commit, so more devices and more machines can
  be added without a rewrite.
- **decided (owner, 2026-11-11)** Agents and runs are separate, and both are first-class. No agent is tied to
  a connection. Any compatible connection, from any provider, can carry on an agent's work, mid-task included.

## Shape

```
 x100-app (desktop app, GPUI)      x100 (terminal interface)          mobile app
          │                               │                                   │
          └── local socket, JSON-RPC + event stream ──┘          gateway: WSS, opt-in
                                          │                                   │
                                          ├───────────────────────────────────┘
                                   x100d (daemon, Rust)
        ┌──────────────┬──────────────┬───┴──────────┬──────────────┬──────────────┐
   orchestrator      router          jobs           gate          vault          store
     (agents,      (finds and      (clock,       (classify,    (references,   (event log,
   delegation,     allocates        wakes,         hold,          proxy)      transcripts,
      waits,        leases,       deadlines)      resume)                     files, git)
     handoff)       budgets)
        │              │
        └──────┬───────┘
        connections ── harnesses: Claude Code · Codex · Antigravity · custom
               │
   sandboxes (one per agent)
```

One daemon per machine owns all state and all agents. The desktop app holds no state it cannot rebuild from the
daemon. Closing the window does not stop the agents.

**proposed (Tech, 2026-12-09)** The daemon's tokio runtime has four worker threads (`x100d/src/main.rs`), not one
per core. Its async work waits on sockets, pipes, child processes and timers; the event store, git and file work
mostly runs on tokio's separate blocking pool through `spawn_blocking`. Not all of it: `ProcessRegistry::record_named`
(`x100-orch/src/processes.rs`) runs `ps` and rewrites the registry file under a `std::sync::Mutex` on the async
path, once per process or sandbox started, so a worker can block for that long. Four let several
clients and connections make progress at once, and a test run that starts dozens of daemons holds four threads
for each instead of 32 on a 32-core machine. `x100d relay`, which only copies between its standard streams and
the daemon's socket, has one. The tests' runtimes have two, as do `x100-mcp` and `x100-bench`, which tests
start (`x100_client::runtime`).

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
| `x100-harness` | The harness trait, running a connection and noticing when it fails, a scripted fake harness for tests that can crash or stall on cue, and one harness per supported agent program. |
| `x100-router` | Finding and allocating leases: effort ranges, allowed harnesses, cost table, cool-offs, machine caps, warm connections, the ledger, budget enforcement. |
| `x100-jobs` | The real clock, scheduled jobs, and firing them. |
| `x100-sandbox` | Create, run in, and destroy an isolated workspace for one agent. |
| `x100-seatbelt` | On macOS, which of the user's processes a Seatbelt profile holds, and a signal to exactly one of them, and letting go of `launchd` and the terminal. The only calls into the kernel for this, so the `unsafe` they need is in one module. Empty elsewhere. |
| `x100-vault` | Encrypted credential store, references, the egress proxy, redaction. |
| `x100-gate` | Action classification, risk levels, the pause and resume flow. |
| `x100-integrations` | Services the builder connects once: Homebox and GitHub. Finding a local one, connecting, and the calls. |
| `x100-remote` | Another machine over the system `ssh`: its host key, a probe, and commands run there, ended with the processes they started that x100 can find, and found out later. |
| `x100-recorder` | Evidence recordings: a headless Chrome or Chromium on the builder's machine plays steps on a page and the frames become a GIF. |
| `x100-orch` | Agents: the project lead, lead and worker behaviour, delegation, the inbox, waits, the start pack, runs and their leases, handoff between connections, the tools agents are given, messaging and reporting. |
| `x100-skills` | The machine-wide skills library, per-project skill overrides, and embedded read-only skill assets. |
| `x100-orchestrate` | The orchestration helper: a library and one binary that check a plan graph and keep claims and state for a coordinating agent. Depends on no other crate of the workspace. |
| `x100d` | The daemon binary. Wires the crates together, runs the job clock and serves the protocol. |
| `x100-client` | What every interface shares: the connection to the daemon and the state each tab draws from, and the approval stack (`stack`) that both interfaces' docks show. |
| `x100-app` | The desktop interface, in GPUI. Its chat column ends in the approval dock above the composer. |
| `x100-preview` | The helper process that shows a web page in an OS web view, for the Preview tab, browser tabs, HTML files and videos, and the protocol the app talks to it in. |
| `x100-tui` | The terminal interface. |
| `x100-mcp` | The builder's MCP server: the builder's tools for an outside agent, over stdio. |
| `x100-bench` | The benchmark's runner: one arm of a task run to its budget against a daemon, the curve of the best score against dollars, the report, and `x100-bench score`, the program a task's eval runs to play its hidden suite in a browser. |

**proposed** Four binaries: `x100d` (the daemon), `x100` (the terminal interface and its single commands, from
`x100-tui`), `x100-app` (the desktop app) and `x100-mcp` (the builder's MCP server). A fifth, `x100-preview`,
builds only with its `webkit` feature. `x100-orchestrate`, the orchestration helper, is shipped beside `x100d`
and shown to sandboxes, not run by the builder.
`x100-bench` is the benchmark's, not the product's.

**proposed** Dependencies point one way:

- `x100-core` is at the bottom. `x100-store` and `x100-proto` sit on it.
- `x100-harness`, `x100-jobs`, `x100-router`, `x100-sandbox`, `x100-vault`, `x100-gate`, `x100-skills` and
  `x100-recorder` sit on `x100-core`, use `x100-store` where they persist anything, and do not depend on each other
  except `x100-sandbox` using `x100-skills` to mount read-only skill assets.
- `x100-seatbelt` depends on no other crate of the workspace. Only `x100-sandbox` depends on it, and only on macOS.
- `x100-remote` depends on `x100-core` only.
- `x100-orch` sits on all of those, and `x100d` on everything, `x100-client` included for the words of
  `waiting.list`. Reflection is carried out inside `x100-orch`.
- `x100-client` depends on `x100-core` and `x100-proto` only. The two interfaces and `x100-mcp` depend on
  `x100-client`.
- `x100-preview` depends on no other crate of the workspace. `x100-app` depends on it.
- `x100-orchestrate` depends on no other crate of the workspace, and none depends on it: the daemon copies its
  binary. Its tests use `x100-sandbox` and `x100-skills`.
- `x100-bench` is a client of the daemon: it depends on `x100-client`, `x100-proto` and `x100-core`, and on
  `x100-harness`, `x100-sandbox`, `x100-vault` and `x100-gate` only for the solo arm, which runs one harness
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

**decided (the owner, 2026-12-05)** One rule set holds an event whether it is being appended or read back from the
store: `ProjectState::apply` judges each event against the state before it, and a stored log that breaks a rule does
not open. No step of admission stands apart from the fold, and no rule is kept off for logs written before it. One
such rule is that a lease is granted within the project's effort range, which the project's `chat_pick` lets the builder's
chat message exceed for the project lead (tsk_01M8M4N1B8DTPEMNRZG58RJJHA). A change of rule changes the log with it:
stored data of an earlier build is archived and the project starts again.

Core entities (aligned with the 20-entity organisation model; the wire names are `agent`/`agt_`, `run`/`run_` and
`lease`/`run_<ulid>/N`):

| Entity | What it holds |
|---|---|
| `Agent` | An id and a name (`Agent { id, name }`); the project lead is the agent the project names as `lead`, and no other agent may be named `Lead`. Each `delegate` mints a fresh one for its task, unless it names `reuse`, which gives the task to the agent of one of the delegator's finished child runs (owner's plan of record, 2026-12-05, sections 15, 15.1 and 19). Where it sits comes from its runs: `ProjectState::parent_of` is the agent of its latest run's parent run, else the project lead. No harness, provider or model is pinned to it: the router chooses each lease's. Owns its inbox and sandboxes. |
| `Run` | The durable identity of a piece of a worker's work: `Run { id, agent, purpose, task, parent, continues }`, one per `(Worker, TaskId)` for a lead or a worker, and one for the project lead's whole conversation (or for a worker's items on no task). `continues` names the closed Work run of the same agent that a `delegate { reuse }` continued; the fold refuses any other (`Corrupt::NotContinuable`). Its thread continues across its leases, and its last `Checkpointed` commit is its checkpoint. |
| `Lease` | One start of a run, `Lease { run, generation }`: one harness running one model at one effort level on one environment/machine (`LeaseGrant`), behind which runs a connection, the harness process and its provider conversation. A takeover, handoff, wake or restart grants the run's next generation, and only the live generation is admitted (`run::admit`). |
| `Sandbox` | Isolated workspace owned by `(Worker, Option<TaskId>)` running on an `Environment` (`Local` or `Homebox`). |
| `Environment` | First-class execution/deployment target (`0..*` per project): `Local`, `Homebox` remote or `Machine` (a machine the builder granted, with its work directory), with `purpose` (`Compute`, `Preview`, `Development`, `Staging`, `Production`), optional `url`, and `status`. |
| Spec file | A Markdown file under the project's `spec_dir` (default `specs`) in its repository, read through git at main's head. A spec item is a heading; a `SpecLink` is `path#anchor` (`x100-core/src/spec.rs`). No event or record holds a spec. |
| `Task` | Work item with parent in task tree, linked `specs` (`Vec<SpecLink>`), touched `codebases`, delegator, assignee, effort, status (`NewIdea`, `Queued`, `InProgress`, `InReview`, `Promoting`, `Done`, `Discarded`), progress note, report, and thread. Supports `Verdict::Discard` for closing losing swarm tasks without merging: the task ends `Discarded`, keeping its assignment and report. |
| `Comment` | Note on a `Task` (`Target::Task`; standalone `Target::File` comments are refused for new writes while kept foldable for stored logs), with optional `in_reply_to` and explicit `mentions` / `@agt_...` parsing. Alerts the assignee, the delegator on an assignee's comment, and the agents mentioned by id. |
| `EvidenceItem` | First-class verification evidence (`BrowserRecording`, `Screenshot`, `CommandLog`, `Metric`, `Artifact`) linked to a `Task` and the `Environment` it was captured on (`captured_on`). |
| `Codebase`, `Branch`, `CommitRecord` | First-class git repositories (`0..*` per project), per-run branches (one per agent run that holds a task, `x100/<agent>-<run>`, carrying the run and the task, with status `Active`/`Merged`/`Discarded`), and commit records linked to `(Codebase, Branch, Task, Worker)`. |
| `Vault` & `Secret` (`Credential`) | Explicit `VaultScope::Global` and `VaultScope::Project(ProjectId)` vaults; workers see placeholder refs and scope via `list_secrets` and never raw secret values. |
| `Action`, `Project`, `Harness`, `Machine`, `Message`, `Inbox`, `Job`, `Wait`, `FileRef`, `Ledger`, `Skill` | Described in the sections below. |

### State machines to make explicit and verify

**Agent.** An agent has no Failed state. Its connections fail, and its tasks can end in a failure report.

| From | To | When |
|---|---|---|
| Planned | Working | Its first inbox item arrives. |
| Working | Waiting | It waits, or no room for a connection can be found for it. |
| Waiting | Working | Anything reaches its inbox, or, for an agent waiting for room, room can be found. |
| Working | Idle | It has no open task and nothing to wait for. |
| Idle | Working | Anything reaches its inbox. |
| Waiting | Idle | The wait for room reaches its deadline and its task is reported failed. |
| Idle | Retired | It is retired. |
| Planned | Retired | A team change removes a lead before any work reached it. |

**Lease.** Starting → Running → Warm → Running again, or Warm → Compacting → Warm (`LeaseState`, moved by
`run::next`). A lease is Running during a turn and Warm between turns.

- Warm → Handing off → Ended for a planned handoff. The turn in progress ends first, and the lease's last turn
  runs in Handing off.
- Warm → Ended when retired. Any state that is not final → Ended when stopped, or → Failed.
- Ended and Failed are final and record why. A **live** lease is one in any state that is not final, Warm
  included, since its connection still holds a process. A run has at most one live lease, and a machine's cap
  counts live leases.
- A start's room on the machine and on its login is taken when the router decides it, inside the same lock as
  the decision (`x100-orch` `fleet.rs`), before the connection's task writes the run's `LeaseGranted`, and given
  back after the lease's end is in the log. So two starts decided against one free slot cannot both be admitted. A
  turn loop hears that a lease ended only after that, and may still offer it to the router as the agent's warm
  connection; a warm lease whose end is in the log is no warm connection, so it is neither reused nor its room
  freed a second time for the lease that replaces it (tsk_01M8J21K21AWCJDCW1KP2QWSP6).
- When the turn loop sends a stop, it marks that slot as ending. A turn or compaction notification already
  on its way cannot make the slot warm again. A wake can reach the inbox as the old connection's task cleans
  up, and stays there until the loop receives the connection's exit and prepares the handoff. The ending slot
  counts toward its worker's concurrency limit. In concurrent mode, other slots can still run within the
  fleet's existing machine and login limits.
- The task a work lease acts for is one rule, `x100_core::run::acts_for`, which the orchestrator's slots and
  the fold's refusal of a second live lease for a task both read. A lease of a run opened for a task (every run
  of a lead or a worker that is given a task's items) acts for that task alone, whatever its agent took up
  last. One of a run on no task, the project lead's or one given only items on no task, acts for its agent's
  current task when the agent runs one connection at a time, and for none when it runs several. Each turn's
  cost is charged to the task its lease acts for.
- A start the log refuses, decided on a state that changed before the start was written, is no failure:
  nothing ran, so it does not count toward the three that give a task up and hands nothing on. The agent is
  tried again once one of its leases ends, something new reaches it, or something that could help happens.
- An agent waiting for room has found it only when the lease's grant, or the turn on its warm connection, is
  written: `RoomFound` and the cancel of its wait's deadline go in that same append. Written earlier, a start
  the log then refused left the agent reading as working with no connection, its deadline called off, and nothing
  to bring a turn (tsk_01M8JRAKEYP74HZM6WKJ7KB25K). Now a refused start leaves it waiting, as the builder sees
  it, until it is tried again or its deadline reports the work failed.
- A connection that goes warm can be retired for an agent queued on the room it holds, so every agent queued for
  room is put to the router again when one of the project's connections goes warm, not only when room comes
  back. The project lead's warm connection, kept open while work is under way, gave room back only when it ended,
  so an agent queued behind it waited until its own deadline. A warm connection of another project is not retired for
  this one: a queue behind it waits for its warm period to end.
- A paused project holds no warm connection. Its loop ends every warm connection of the project with `SlotNeeded`
  (its session stays resumable) as soon as the project is paused and whenever a turn ends in the pause, so the
  login's slots go to projects that can use them. A turn running when the pause came is not cut short: its connection
  ends when the turn does. Resuming warms connections again as turns start. A daemon restarted with the project
  paused starts none, since a paused project starts no turn.

**Task.** Open → Pending → In progress → In review → Done, and Cancelled from any of them. **Decided by the
owner, 2026-12-01:** tasks behave like issues, and statuses only move forward. In the owner's words, "Tasks,
Commits, Merge Requests mirror how a tech org usually works with GitHub (Issues ~ Tasks)".

| Status | Means | Moved there by |
|---|---|---|
| Open | Created, nobody assigned. | `task` `raise` under live work. |
| Pending | Refined, sized, assigned; its worker has not started it. | `delegate` (`TaskEvent::Delegated`); `task` `raise` at the top or under finished work, and a task the builder creates, Pending with the project lead at once. |
| In progress | Its worker's prompt for it was accepted. | x100, in the commit that records the accepted prompt (`TaskEvent::Started`). |
| In review | Its worker opened the merge request. | The worker's `report`. |
| Done | The reviewer merged it into main. | x100 landing the reviewer's accept (`Merged`). |
| Cancelled | Closed with a reason: declined, duplicate of T-x, superseded, rejected at review. | `task` `cancel`, or `review` with `discard`. |

- **Creator, assignee and reviewer are separate.** The creator is `Task::raised_by`. The assignee does the
  work. The reviewer is whoever assigned it (`Assignment::reviewer`, the delegator). The project lead creates tasks
  Open and assigns them to a lead when sequencing makes sense, which is one of its core responsibilities.
  Work the builder gives the project lead is Pending with it at once, delegator the builder
  (`builder::the_leads`): a task at the top of the tree the project lead raises (`task` `raise`), a task the
  builder creates, and a reflection. It starts like any other task. **Proposed (K5c), not yet answered by the
  owner:** a follow-up anyone raises under work that has all finished is the builder's work held by the project
  lead too, since nobody else holds anything above it to plan it for; and the project lead's `delegate` of an
  Open task at the top as `raised` hands it out directly, without first making it the project lead's own,
  since the lead is handing it out in that same call.
- **The accepted prompt starts the task. Decided in the owner's plan of record, 2026-12-08 (K5 item 14).**
  No tool starts a task. x100 records `TaskEvent::Started`, by the daemon, in the commit that records that the
  turn's prompt was accepted, for the task the turn acts for (`run::acts_for`) when it is Pending with the run's
  agent (`ProjectState::starts_on_accept`, `connection::prompt_accepted`). A connection's first turn records it
  with the `PromptAccepted` receipt; a later turn records it with that turn's first accepted output. Items given
  to a running turn, such as the answer to its `wait`, are accepted input too: the commit that gives them
  (`LeaseEvent::ItemsGiven`) points the lease at the task its agent now acts for and records `Started` when that
  task is Pending with the agent (`ProjectState::starts_on_given`), so a task the project lead raises, works and
  reports in one turn is In progress before its report. A start that is never accepted leaves the task Pending:
  a daemon stopped before acceptance rewinds the connection and counts no failure, and the next accepted prompt
  starts the task. The project lead's own Pending work starts on its next accepted prompt that acts for it.
- **The order of an agent's held work. Proposed (K5c), not yet answered by the owner.** A task that becomes
  held while Pending goes behind the work its holder is on (the front of `AgentRecord::open_tasks`), and a task
  that starts becomes the one its holder acts for (the back). Why: the task an agent acts for is the last it
  holds, and without this a raise would take the place of the task the project lead is on, so its next
  delegation would land under the raise. So the earliest raised is acted for next, and priority does not order
  the project lead's held work. A Reflect now reflection waits behind the task the project lead is on in the
  same way: its turn acts for that task, and it reports the reflection by its id.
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
- **Cancelled from any status.** `task` `cancel` cancels a task before Done, with the Open and Pending tasks under
  it; one under it In progress or In review is cancelled first. `TaskState::Cancelled` keeps the assignment and
  the report the task had, so its history, evidence and thread still show who did what. Everything that treats a
  task as finished (`TaskState::is_finished`) treats Cancelled as Done, and nothing that counts done work counts
  it. A handed task's cancel ends only the hand-over, as below.
- **Blocked** is a link ("blocked by T-x") shown on Open and Pending tasks, not a status. **Proposed by the
  builder, 2026-12-01:** not built in this change.
- In progress → Pending when its assignee hands it on whole to one of its own agents (`delegate` with
  `task: { held }`). The new assignment keeps the one it was handed on from, and the agent that handed it on
  is its reviewer. **Decided by the owner, 2026-12-02** (after T-128 went project lead → Tech → a worker, landed,
  and was then reported up and accepted again, three `Merged` events for one commit): its merge makes it
  Done, and nobody above its reviewer reviews it again; the levels above see it at their next turn. Its
  cancel at review ends only the hand-over: the task is In progress again with the agent that handed it, to
  do itself.
  - A report goes to the delegator of the assignment it was made under, so it reaches, and wakes, only that
    agent: the worker's wakes the agent that handed the task on, and a send-back reaches no one above.
  - **proposed (2026-11-28)** The task's progress note is its current assignee's, the account a connection that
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
| A start (the accepted prompt), commits, a priority change | Nobody. |
| Review requested (first report, or a later one) | The reviewer (`InboxItem::Report`). |
| Changes requested, by the reviewer or by x100 (check, conflict, rebase) | The worker (`InboxItem::Task`). |
| A worker's comments while it reworks | Nobody: they reach the reviewer with its next review. |
| Merged (Done) | Nobody new: the worker and the levels above see it at their next turn. The reviewer whose landing waited on the check, or on the builder, hears that it landed, as its accept said it would. |
| The last open child of a parent Done | The parent's assignee, to request the parent's review, when another agent accepted the child; the reviewer that accepted it knows already. |
| Cancelled | The worker, only if the task was In progress or In review. A Pending one wakes nobody. |
| Open past a threshold | The project lead, in one batched triage nudge (`StuckWork::Open`). |

A woken agent reads only what is new since its last turn: the item for a task with changes requested, and the
report item for a review asked again, list the comments of others and the failed checks on the task's thread
since the last report (`pack::items::since_review`). One wake carries everything waiting.

**Scheduling is x100's job, not the delegators'. Decided by the owner, 2026-12-01.** The commit that makes a
task Pending with an agent delivers it to that agent and makes it held: a Pending task is among its assignee's
`open_tasks` from that commit on, so there is one write, and a restart between a delegation and its delivery
cannot happen. x100 then starts it when the agent's prompt is accepted. The project lead and the agents that
delegate also review.

- **Capacity per agent: one task at a time. Decided by the owner, 2026-12-01; changed by the owner's plan of record, 2026-12-05,
  sections 15 and 15.1, with the Sonnet check's change 7 the owner adopted on 2026-12-08.** The rule was 1 In
  progress + 3 In review per worker. Every `delegate` now mints a fresh agent for its task or reuses an agent
  with no run open, an agent holds at most
  one live lease (`run::grantable` refuses a second with `AgentFull`), and In review no longer limits room.
  Only the reassign tool gave an agent a second task, and K5c removed it, so no worker waits on a second task:
  a reuse is refused while the agent has a run open. Only the project lead holds several, its top-level work
  and the builder's, each Pending with it at once. `TaskEvent::Scheduled`, `ProjectState::promotions` and
  `Slots` are gone with it, as planned (the Sonnet check's change 15, adopted by the owner).
- **Proposed by the builder, 2026-12-01, built, not yet answered by the owner:**
  - The project lead and agents that have delegated are started on every task they are given, as before: they hold
    a task while the work they give out is done below it, and a story just assigned has no children yet to
    tell it from its own coding. In counting an agent's room, a parent In progress or In review while its children
    are worked does not count.
  - A Pending task starts as soon as its agent's prompt is accepted (the owner's "Pending for X minutes" with
    X = 0); a worker given work is woken by the delivery in the commit that assigns it.

**Progress is commits on the worker's branch.** Workers commit at each stopping point; the landing squashes
them into one commit on main (GitHub standard). x100's own checkpoint commits stay only for uncommitted edits
left when a connection ends (**proposed by the builder, 2026-12-01**, unchanged by this change).

**Liveness is apart from the status. Decided by the owner, 2026-12-01.** A task stays In progress while its
worker is not live. The derived "Assigned, waiting" status is gone: its rule (`ProjectState::task_on`,
`assignee_on`) is the liveness of a task whose worker has the turn, shown as a flag ("In progress · waiting"),
not a status. A worker that misses its heartbeat gets a new connection automatically (the handoff and takeover
below). An agent that is gone, retired or stopped by the builder, is raised to the task's reviewer by the
watchdog (`StuckWork::Gone`), who, or the project lead over MCP, reassigns it; the status does not change. An agent
held after its connections kept failing is told to the agent of its parent run as before (`StuckWork::Room { held }`).

**Job.** Scheduled → Done when a one-off job fires, or back to Scheduled with its next time when a repeating job
fires. Scheduled → Cancelled.

**Action.** Proposed → Classified → Allowed, or Held → Approved or Denied. Allowed or Approved → Carried out or
Failed. Only an Allowed or Approved action is ever carried out. A routine request out is one event that takes it
from Proposed to Carried out or Failed through the same steps (see [Gate](#gate)).

### Invariants worth proving

- Every delegated task ends in a report to its delegator, even when the assignee's connections fail.
- Nothing the project lead or a lead writes itself reaches the project's main branch.
- A Held action never runs before it is Approved.
- No turn starts once the project's budget is reached, so spend passes it by at most the turns
  already running.
- Every run but the project lead's has one parent run, so the lineage has one root.
- At most one lease of a run is live at any time, at most one lease of an agent is live, and a
  run acts for one agent only, for its whole life. A stale lease generation is refused, and the live one is
  admitted.
- Every lease is compatible when it is granted: inside the project's effort range, at or above its task's effort, on
  a harness the builder allows, on a model that harness offers.
- Nothing delivered to an agent is lost. Every inbox item is handled by a turn that completed.
- No agent waits forever, nor sleeps through its inbox. Every wait has a deadline, and anything that reaches the
  waiter's inbox ends its wait.
- A cancelled job never fires, and a one-off job fires at most once.
- Every change from reflection to a skill is a commit and an event.

**decided (owner, 2026-11-11)** Verification is exhaustive model checking of the Rust state machines with
Stateright, plus property tests.

## Agents and runs

### Project conversations

**Decided (owner, 2026-12-15).** A project has many top-level conversations with one lead.
Each conversation uses the same project, task tree, grants, approvals and routing settings.

**As built.** The first builder message anchors Primary. Each further opening message names
itself in `Message.thread`. Its ID identifies that conversation on later messages. The writer
checks the root and the reply destination together. With no explicit target a reply follows
the question, and an ordinary message goes to Primary. The sidebar derives titles from the first
nonempty line. A new draft becomes a saved conversation on successful send. Each desktop
conversation retains its own composer and scroll position. The live thread pane moves between them
and shares one set of subscriptions. The lead and its children serialize the first sends to a new
conversation so later sends follow the opening message. Returning to the lead restarts the one-second
guard on decisions. The task board and approval queue stay shared.

The lead takes one conversation per turn. Other conversations wait in the same inbox. Steers
and held waits respect that boundary. The input names the current conversation and recent
open project tasks. On a change of conversation the turn input carries a bounded excerpt of the
destination chat, keeping the newest messages first. Otherwise a fresh connection gets its recent chat
in the start pack. An agent's opening note travels with the conversation heading.
A reply quotes its question. The fold records changes of conversation by log sequence,
so late prose and transcript rows follow the turn that wrote them. The conversation is recorded
on proposed actions, new tasks, scheduled delegations and wakes. Reports, delayed approvals and
reminders follow that origin even after the lead changes conversations. A builder subtask inherits its
parent's conversation. A nudge first considers unfinished work here, then work in another conversation
and goes to the conversation that owns the task. If a reflection is the only task the lead holds in
this conversation, the input includes its ID for waiting and reporting. The reflection leaves reminders
for unanswered messages enabled. Clients filter questions per conversation and keep open project
needs and approvals visible throughout.

`start_thread` is a Medium risk tool for lead and work runs. It requires an existing conversation,
a unique single-line title of up to 120 characters and a nonempty opening note. The gate applies
before publication. An approved note names its author and adds a sidebar row without changing
selection or waking the lead. Review and private reflection work cannot open threads.

**decided (owner, 2026-12-05)** The project's top agent is called the lead, in prose the project lead: every label,
message, tool description and document that a person or an agent reads says so. The agent's seeded name is "Lead",
and its role group is "Project lead". The agents below it are shown by the name their delegator gave them (owner's plan of record, 2026-12-05,
section 15: the standing team leads went in K5b1, when any agent became able to delegate). Identifiers and stored names say "lead" too, since K5-0 (2026-12-08) renamed them. A test at each
display and protocol boundary fails on the retired title, `x100_core::testing::RETIRED_TITLE`.

This is the centre of the product.

**decided (owner, 2026-11-11; runs and leases by the owner's plan of record, 2026-12-05, and the project lead's
one run by the owner's answer of 2026-12-07)** An agent and a run are different things, and the design
keeps them apart everywhere. Both are first-class: each has its own id, record, events, API resource and place in
the interface. An agent has its own state machine, as it always had; a run has none, and each of its leases has
one. A run is the durable identity of a piece of an agent's work: one run for each task the agent holds,
and one run for the project lead's whole conversation ("One run for the lead"). Each start of a run's work is a
lease, a numbered generation of the run with its own state machine; a takeover, a handoff, a wake or a restart
grants the run's next generation. The connection behind a lease, the harness process and its provider
conversation, is internal to the daemon.

A run opens when its agent's work on its task first starts, and closes, for good, when:

- its task is finished (Done, Cancelled or done by a person);
- its task is no longer its agent's, unless its agent handed it on whole and it may come back (a review run,
  whose agent reviews a task it never held, is exempt and closes only when the task is finished);
- its agent retires.

It stays open through review, a send-back and a hand-on-whole, so the work's next lease is the same run's next
generation and its thread carries on. The project lead's run never closes. A task that is reopened, or that comes
back to an agent after its run closed, opens a new run with a new thread. The fold enforces this: a run other
than a review run is never opened for a task its agent does not hold (`Corrupt::RunOver`), and a closed run gets
no new lease and starts no turn (`Corrupt::RunClosed`), though its last lease's ending is still recorded.
`x100_core::run` holds these rules (`run_over`, `assignment_over`, `next_lease`, `grantable`); the fold, the
orchestrator and the Stateright model of takeover call them.

| Term | Meaning |
|---|---|
| Agent | A member of a project's team: the project lead, a lead or a worker. The work belongs to it. |
| Run | A piece of an agent's work with an identity that outlasts any process: one per task the agent holds, and one for the project lead's conversation. Its thread continues across its leases. |
| Lease | One start of a run, written `run_<ulid>/N` for generation N: an agent harness on a specific machine or VM, running a specific model at a specific effort level. Only the run's live generation may act. |
| Connection | The harness process and its provider conversation behind a lease. Internal to the daemon. |
| Harness | The agent program: Claude Code, Codex, Antigravity, or a custom harness around an LLM. |
| Turn | One round of work. The live lease's connection is given input (the start pack, or new inbox items), works with its tools, and ends the turn. |

**proposed** An agent is a record in the daemon: a name, a sandbox, and its tasks, inbox and waits. Its place in
the lineage comes from its runs' parents, its effort from the project's `effort` setting and its spend from the
project's one budget. It is not a model and not a process. It
keeps its identity and its work while connections come and go.

**decided (owner, 2026-11-11)** If a connection crashes mid-task, a new lease of the same run takes over on a
connection of compatible effort, even one from another provider. The daemon finds or allocates compatible
connections itself.

**decided** It follows that a connection's context is only a cache. Everything an agent's work needs in order to
go on lives in the daemon, in a form no provider owns, so any compatible connection can rebuild that context.
Reusing a warm connection keeps the cache, compaction shrinks it, retirement drops it, and a handoff rebuilds it on
another connection.

**decided (owner, 2026-11-26; per-task slots for every lead and worker decided by the owner, 2026-11-28; one live
lease per agent and the warm carry's end by the owner's plan of record, 2026-12-05, sections 15 and 15.1)** A
run and its connections work for one agent for their whole life and are never moved to another, since their
context is that agent's. An agent's run is also opened for one task, and works for it alone: every
task it holds has its own `Slot = (AgentId, Some(TaskId))`, its own run (`Run.task = Some(task)`), its own
`(Agent, Task)` sandbox over its own worktree, and its own git branch (`x100/<agent>-<run>`, as below), while
the agent's inbox and waits are shared and serialized. An agent runs one connection at a time. A connection's
lease ends when its run's assignment ends (`RetireReason::AssignmentEnded`): nothing is carried warm to the next
task, which starts clean on a lease of its own run. Before 2026-12-08 an idle connection could carry the agent's
session to its next task (`NextTask::Carried`) unless the delegator asked for a fresh start. Since K5b2 the
session is carried only on request: a lease ended with its assignment keeps its provider session resumable in
the pool for the rest of its warm period, and only a `delegate { reuse }` naming that run takes it. The new run's
first lease then resumes it (`LeaseStart::Resumed`) when the router's choice of harness, model and machine is the
session's, and otherwise starts fresh with `LeaseStart::Continued { from }`, whose start pack names the earlier
run's thread, task and outcome (owner's plan of record, 2026-12-05, section 15.1 point 4; K5 item 4). The grant
is checked again when the lease is granted, as for any lease, and the lease records which of the two happened.

`RetireReason::SlotNeeded` is for another agent's need alone. An agent takes its tasks in priority order (urgent, normal, later), then oldest first.
An item about another task (a report on a task it delegated, a comment in another task's thread) goes with its
own task above that one, or with that task itself when it handed it on whole and its branch for it is still
active, since the task comes back to it once the work lands. Items on no task of its own (a message, a
wait that ended) go to a live lease it has whose run is still open, or with its current task's, or with the last
task it handed on whole that it still holds; only an agent with none of these takes them on a run for no task, in
its own worktree on `x100/<agent>`, and an item about a finished task goes there too. A warm connection whose run
is not the run the turn is for, because its run closed or the agent now holds a task, is carried to that run or
ended; it never works another run's turn.
Each turn's input names the task its run was opened for on its "Current task" line. The project lead
keeps one slot, `(AgentId, None)`, and its own worktree, which nothing lands from (see [Landing on
main](#landing-on-main)). Competing or parallel tasks go to fresh agents, one per task, each in its slot.
When competing strategies report back, each report's Review run accepts the winner (`Verdict::Accept`, landing its
branch on main) and discards losing strategies (`Verdict::Discard { reason }`, closing them without merging
and marking their branches `BranchStatus::Discarded`); see [Review runs](#review-runs).

**Agent concurrency and the scheduler. Decided by the owner, 2026-12-01** (replacing the queue of
T-209/T-212; one task at a time by the owner's plan of record, 2026-12-05, sections 15 and 15.1). Every assignment is
Pending and held by its assignee from the commit that assigns it, and x100 starts it when the agent's prompt is
accepted: see "Task" under [State machines](#state-machines-to-make-explicit-and-verify) for the capacity of one
task at a time.

- An agent's Pending tasks are among its `open_tasks`, as its tasks In progress and In review with changes
  requested are, and `TaskRecord.queued` says when each was assigned. `ProjectState::queue` lists the Pending
  ones other than the task it acts for, in the order it will act for them.
- `ctx::Writer::append` runs the sweep after every append it makes, in an append of its own. The loop also runs
  it when a project attaches, for a daemon that stopped between an append that freed room and the sweep after
  it. Room frees when a task is reported, handed on, cancelled, or stopped by the builder.
- Changes requested, a merge that failed and the builder's reopening are never held back.
- A Pending task counts as open work: its parent's completed report is refused, a wait on its report waits, and
  its worker holds work, so it is not retired. A stop of a task covers only work its worker has the turn on; a
  stop of the worker holds its Pending work too.

**The watchdog. built (2026-12-01, T-211, PRD-111 part D, ADD-33 item 6)** Nothing sits stuck silently. Each
project has at most one `ProjectRoutine::Watchdog` job (`x100-orch` `watchdog.rs`). A sweep finds work stuck past
a daemon setting and tells the agent who can act on it, with one `InboxItem::Stuck { at, work }` listing every
piece of stuck work under it, urgent before normal before later, then the oldest first:

- `StuckWork::Review { task, failed, since }`: a task in review whose Review run has given no verdict for
  `stuck_review_after` (default 1h), counted from the report. A failed report counts whatever is under it; a
  completed one only when nothing under it is queued, in progress or in review. Told to the delegator.
- `StuckWork::Open { tasks, since }`: tasks Open, with nobody assigned, for `OPEN_TOO_LONG` (1 day, **proposed
  by the builder, 2026-12-01**), all of them in one batched triage nudge. Told to the project lead.
  An agent that waits while every unfinished task under its own is Open is told of those after `WAITS_ON_NOBODY`
  (10 minutes, **proposed, 2026-12-25**, issue 140), counted from its `wait` or the last word on one of those tasks:
  nobody is at work who could end its wait. It is not told while an agent under it works or waits for room, a process
  or background work of its own runs, a job it scheduled is still to fire, the builder has a question or a held action
  of its to answer, or one of those tasks is the builder's.
- `StuckWork::Gone { task, agent, retired, since }`: a task whose assignee is retired or stopped by the builder.
  Its status does not change. Told to the task's reviewer at once, who reassigns it or cancels it.
- `StuckWork::Room { agent, held, since }`: an agent waiting for room for `stuck_connection_after` (default 1h)
  past when it was expected to start (a usage window's reset, so a known weekly wait is not stuck while it runs),
  or held that long after its connections kept failing. Told to the agent of its parent run, and an agent named as waiting is listed for the builder as "waited too
  long" until its wait ends.
- `StuckWork::Unreported { task, since }` (**proposed, 2026-12-28**, issue 202): where agents review only finished
  work, the lead is still at work `REPORTS_SOON` (4 minutes) after the last part it handed out came in, and the
  builder has no version yet. Told to the lead in its running turn, as a steer. It wakes nobody: if the turn ends
  first, it waits for the next one. The lead's own landings are not parts (`ProjectState::every_part_in_since`).
  From the same moment `delegate` is refused once for a new part, and the same call made again goes through.
- `StuckWork::LastPart { task, since }` (**proposed, 2026-12-30**, issue 202): where agents review only finished
  work, one part is still at work and every other part handed out is finished. Told to the agent that holds it, in
  its running turn, as a steer: report if the part does what its task asks, else do only what is missing. It comes
  `LAST_ALONE` (1 minute) after the others came in, and not before the part has had `LAST_HAS_HAD` (8 minutes).
  Like the one above it wakes nobody, and it is told once (`ProjectState::last_part_since`). A part that x100 sent
  back, for a conflict or a failed check, is still at work.

The builder is told none of these: the project lead's own waits, and reports the builder has not reviewed, are on
the builder's list instead. A task the builder stopped, or an agent a stop holds, is not stuck.

Throttle. An agent is told again of a set it was told only after `stuck_renudge_after` (default 4h); a set with
anything new in it is told at once, and a set that only shrank is not news. The fold keeps each told agent's last
nudge (`ProjectState::stuck_told`), derived from the delivery in the log, so a restart forgets nothing and tells
nobody again.

Scheduling. The job is `Schedule::Once`, due when the next piece of work would become stuck or be told again,
and no sooner. `ctx::Writer::append` re-arms it after every append (`watchdog::armed`): it keeps a job due no
later than that time, and otherwise cancels and schedules one; it cancels every one in a paused project or where
nothing could become stuck, so a project at rest has none. A tick that
finds nothing appends nothing, so `jobs::fired` re-arms it for the next deadline. The tick (`watchdog::tick`) tells, and
schedules the next. When a project attaches, the loop arms it too, with the settings in force, for a daemon that
stopped between an append and its arming. A paused project's jobs do not fire, and a tick that finds the project
paused does nothing. The thresholds and the window are daemon settings, changed as any other is. The nudge is a
new inbox kind rather than a `Nudge` (which is one task's assignee's) or a notice to the builder (which no agent
reads), so it reaches the one agent that can act, with ids it can use.

Before 2026-11-28 a worker kept one branch and one worktree for all its tasks, so
the merge of one of its tasks carried the commits of the others, and agents made "forward checkpoint" commits
by hand to keep merges apart. The first start of a build with per-task branches moves that layout over
(`branches::adopt`): for each lead or worker that has its own worktree and holds open tasks with no branch,
counting those it handed on whole since, the daemon commits what the worktree has uncommitted to its branch,
starts each such task's branch from it, and removes the worktree. Nothing is lost, but the first landing of each
of those tasks may still carry the other tasks' work that was already on the shared branch.

**decided (owner, 2026-11-28, PRD-89; where work lands decided by the owner, 2026-12-01)** A task handed on
whole between two agents that each run several tasks at once has a branch for each of them: an agent's branch
for a task is `x100/<agent>-<run>`, named by the run that holds the task (the owner approved the rename from
`x100/<agent>-<task>` on 2026-12-10), in
`.x100/worktrees/<a>-<r>` (the last ten characters of each id, see "Worktree names" below), so neither works on the other's checkout and each landing carries only its
own task's work. (`x100/<task>/<agent>` would clash with the `x100/<task>` refs in existing repositories, and
`x100/<agent>/<task>` with the agent branch `x100/<agent>`.) Every task's branch starts from main, whoever
delegated it, and its accept lands it on main ([Landing on main](#landing-on-main)). The worker's accepted
work lands when the hander accepts it, and that merge makes the task Done (the owner's decision of 2026-12-02,
under the task's states above), so no report of the hander's follows. A send-back leaves the worker on its branch, which
takes main in, and its next report lands from there.

**decided (owner, 2026-12-10; plan of record, 2026-12-05, K5 item 31)** Branches, worktrees, checkpoints and
merges are named and keyed by run, not by task: the owner named the branch `x100/<agent>-<task>` on 2026-11-28,
and the owner approved the rename to `x100/<agent>-<run>` on 2026-12-10. A task's run is the one run that holds it,
so each task still has one branch per agent that works on it. `Branch`, `MergePlan`, `MergePrepared`,
`MergeApproved`, `Request::Merge`, `Remade`, `CheckRun` and `TriageFailure` carry the run and the task
(`x100_core::review::MergeKey { run, task }`), the merge's scratch directory and its check log are named by the run,
and the builder's `merges.*` methods still name a merge by its task, which x100 resolves to the run that holds it.

**decided (owner, 2026-11-28)** The same holds for every task of every agent. The working directory, the checkpoint (`refs/x100/checkpoints/<agent>-<run>`), the start
pack's current task and diff, the sandbox's mounts and the landing all follow the task the run was opened
for, so a sandbox never shows another task's worktree. A worktree removed while its branch stays is made again
on that branch by the connection that starts for the task.

**decided (owner, 2026-11-28)** A task's worktree goes once the task is done: when its branch has landed or is
discarded, its ignored build output is moved aside at once (if its agent runs no process), and once no connection
of its slot is running and its agent runs no process, its sandbox is destroyed and its worktree removed, with
the build output in it. The branch stays, with the task's own history.

## Harnesses

**proposed** The harness interface, in `x100-harness`:

```rust
trait Harness {
    fn models(&self) -> Vec<ModelInfo>;     // each model, its tier, the effort levels it can run at, and the price
    fn supports(&self) -> Support;          // further turns, compaction, context fill, permission hook
    async fn start(&self, spec: ConnectionSpec) -> Result<ConnectionHandle>;
}
// ConnectionSpec: the lease, the model, the effort level, the sandbox to run in, the start pack, and the lease's
// own address for the daemon's tools.
// A ConnectionHandle yields a stream of ConnectionOutput (text, tool call, tool result, usage, turn ended, failed)
// and accepts input (a turn's input, an approval, stop).
// Where the harness supports it, the handle also takes further turns, reports how full the context is, and
// compacts.
```

**proposed** Every harness must accept the system prompt and initial context separately, call the daemon's tools, stream what it
does and what it spends, end a turn, and stop when told. The rest is optional, and the daemon works without it.
A harness that cannot take a further turn gets a new connection for each turn, and one that cannot compact is
retired instead.

**proposed** The supported harnesses are Claude Code, Codex and Antigravity. All three take further turns, compact
on request, resume sessions and report context fill. Each connection gets a clean environment and its own config or
home directory, so nothing of the builder's own setup is loaded, and the harness's own updating, sandboxing and
automatic compaction are turned off. `docs/HARNESSES.md` records how each behaves. A custom harness around an LLM
is one more implementation of the trait. Antigravity uses the Agent Client Protocol (`agy acp` on stdio) for both
its Gemini API key harness and its local Google login harness.

**decided (owner, 2026-11-12)** x100 runs the builder's local agents on their own subscriptions, the way Orca,
herdr and T3 Code do. Such a connection is the harness's own terminal interface, run in a terminal of its own. The
builder reaches that terminal by opening the run: in a tab of its own in the app, where an icon before Pause opens
the project lead's, and from the Agents tab in the terminal interface.

**proposed** So each harness can be run in two ways, and the router treats them as two harnesses with their own
models and prices. The terminal way is the default where a local login exists.

| | In a terminal, on the builder's local login | Headless, on an API key from the vault |
|---|---|---|
| Program | The harness's own interactive program (`claude`, `codex`), unmodified, in a pseudo-terminal in the agent's sandbox. | A child process with structured output, as M3 built: stream-json in and out for Claude Code, `codex app-server` on stdio for Codex. |
| Credential | The login the builder already has. | The key, held by reference and swapped in by the proxy. |
| Input | The system prompt as appended instructions, initial context once before the first typed input. The daemon's tools through the harness's MCP settings. | Structured. |
| Turn ends, failures, usage | The harness's own hooks, which post to the daemon, and the state the program reports on its terminal. | The structured output. |
| Opening the agent shows | The terminal's bytes, recorded per lease and followed live. | The transcript, rendered as a terminal. |

For Codex on a login, the daemon also runs Codex's own app-server on the same login and attaches the terminal to
it, which gives structured events as well as the terminal. The daemon keeps a terminal emulator per connection,
since the program asks its terminal questions and expects answers whether or not anyone is watching.
`docs/HARNESSES.md` records how each program is driven.

*Claude Code in a terminal can also run on a token from the vault, and on macOS in a sandbox it must: see
[Seatbelt on macOS](#seatbelt-on-macos), point 4 (decided, owner, 2026-12-20).*

**decided (owner, 2026-11-12)** A harness on a local login reads its own login, and rewrites it when the token
refreshes, so the login must be reachable and writable inside the agent's sandbox, where commands the agent runs
could read it. This is an exception to "agents never hold credential values", for the provider login only, and
the owner accepted it. Every other credential still goes through the vault. x100 itself never reads, copies or
stores the login, which the providers' terms also require. What limits the exception:

- Nothing else of the builder's home is visible.
- (The builder, 2026-11-28) Only the login of the harness the connection runs on is visible, and of it only what
  the program needs, its token file alone, which a command the agent runs can still read. See [What a sandbox
  shows of a login](#what-a-sandbox-shows-of-a-login).
- The harness is told to refuse reads of the login.
- Anything a connection emits is scanned for it.

How one login is shared among many connections is open until M3T tries it on a real login. What is known is under
[What a sandbox shows of a login](#what-a-sandbox-shows-of-a-login).

**proposed** The providers' terms leave unclear whether several connections may run at once on one subscription,
and their limits assume one person's use. So the builder sets how many terminal connections may run at once on each
login, 4 by default (the owner's choice, 2026-11-12), and the router counts it like a machine's cap.

**proposed (2026-12-01)** Every agent shares that cap. Agents that started first once held every slot of a login
mid-turn while their delegator waited to review and merge, so the whole project stalled. So a login keeps a slot for
the project lead and for each agent whose open run has delegated (`ProjectState::delegates`) that has no live lease,
of every project that may run on it (one that allows a harness on the login and is not paused; an agent the
builder stopped keeps nothing, and so does one with nothing in reach, neither working nor waiting and with nothing
in its inbox, so an idle project on a shared login holds back no other project's agents). Any other agent's new
connection starts only if those slots are still free after it starts; otherwise it waits with
`LoginKeptForDelegators`, a capacity reason like `LoginFull`. Delegators use the whole cap, and a warm connection
keeps its slot whoever its agent is. At most all but one slot is kept, so a project with at least as many
delegators as the cap still gets its other agents' work done. Each project's turn loop tells the daemon's fleet its
delegators and its logins on every pass, and the fleet counts them across projects as it counts leases.

Nothing is ended mid-turn: the kept slots stop the starved state from arising. It can still arise where the cap
is lowered while connections run, where more delegators wait than the cap less one, or in the moment before a
project's loop has said that an agent delegated. Then the delegator waits for a connection to end or go warm, and
a warm connection of an agent that has not delegated is retired for it (`SlotNeeded`, below). An agent that has
not delegated, held back by a login, never retires a delegator's warm connection, since the login would keep that
slot for the delegator: it waits until that connection ends or its warm period does. A login with one slot
keeps none, so there a delegator's warm connection yields like any other.

**proposed** Parts of the daemon need a model's answer without an agent: the gate's classifier and the triage
below (see [Gate](#gate)). None runs in a harness. Each is a **one-off call** to a decision model, made by the
daemon. It is not a run and belongs to no agent. It is an event and a charge to the project. The rating of the
builder's requests was one until the owner dropped it (Q8, 2026-12-08).

**As built (R5).** The classifier and the triage share one calling path in `x100-orch/src/oneoff.rs`: the
project's budget is checked, the request goes through the vault's proxy, and the call, its charge and each use of
the key are events. The adapters in `x100-gate/src/decision` take any set of choice questions and return the
option picked for each, which each caller reads in its own terms.

## What lives outside a connection

**proposed** The daemon keeps, for every agent, everything a new connection needs to pick up its work:

| Record | What it holds |
|---|---|
| The agent | Name, the run that delegated to it, the runs it delegated. |
| Its tasks | What each asks, where it sits in the task tree, who delegated it, the effort it needs, its status, its progress note and its thread. |
| Its inbox | Everything delivered to it and not yet handled. |
| Its open business | Waits, jobs it scheduled, tasks it delegated and has not accepted, messages awaiting a reply, held actions. |
| Its transcript | Every turn of every lease it has had (text, tool calls, results, usage), recorded by the daemon in x100's own format as the connection streams it. No provider's own transcript is relied on. |
| Its work | The worktree in its sandbox. The daemon commits it to a hidden checkpoint ref at the end of every turn, so the work is never lost with a connection. |
| Its spend | In the ledger. |

The progress note is the agent's own short account of where the task stands: what is done, what is next, what
was decided. Agents keep it current with `task` `update`, and `wait` cannot be called without one.

### Threads

**decided (owner, 2026-12-03 and 2026-12-07; spec threads dropped, owner, 2026-12-08, Q7)** Every run (`kind = run`, including each subagent under it), every task discussion (`kind = task`), and the project lead chat (`kind = lead`) is stored as items in one unified `thread_items` table with an incremental SQLite FTS5 index (`thread_items_fts`) inside the project's single `ProjectStore` write connection.

- **Two streams, no leakage (owner decision 19.3).** Run threads (`kind = run`, `visibility = run_private`) hold what a run's connections saw and did: start pack, inputs, model prose, full reasoning, tool calls, tool results, commands, file changes, subagent lifecycle, capture gaps, gate actions, and landings. Task threads (`kind = task`, `visibility = shared`) and the project lead chat (`kind = lead`, `visibility = shared`) hold deliberate communication and durable records: comments, the project lead's messages, builder messages, question cards, task openings, reports, reviews, structured progress notes, and evidence. Thinking, tool chatter and model prose in a run thread never enter `kind = task`, and only the project lead's own last words enter `kind = lead`, as the next point says.
- **What the project lead writes is its message. decided (owner, 2026-12-14), changing 19.3 for the lead chat only.** The owner: "I want to prevent outputs like this: `Acknowledged the builder's approval via post (to: "lead"). No open tasks remain; ending the turn.` maybe just remove the post tool as we are directly connected to agent chat streams at this point. no need to use post in this case considering a message was just emitted. no need to reference "the turn", turns are not necessary for agents to know about".
  - **What counts. proposed (PO1)** At a `wait` and at the end of the run's work, the project lead's latest block of prose is its message, whatever calls came after it, if something reached the lead since its last message. A block is the contiguous text rows with no call between them. So an answer followed by `task` `update`, `ask` or `delegate` is recorded at the next `wait` or the end, and narration that a later block replaces is not.
  - **What reached it. proposed (PO1)** A message of the builder's, a report, a raise or any other inbox item counts once the run confirms it read it. A nudge, a wait that expired and a failed attempt bring nothing new, and neither does a steer the harness has not confirmed. What is written after a `wait` that brought nothing is no message, even when a message of the builder's is still unanswered: the reminder below covers that one. A `wait` that was refused, or answered at once with what it observed, never waited and changes nothing: the words before it are the message only if no later block replaces them. A `wait` row of the thread is paired with the `wait` the project log says was carried out with the same call, so one that x100 or the harness refused shifts none of the others, and the words before a `wait` are recorded once it is held. A `wait` x100 refused is in the log too, but one only the harness refused is not. So a row stored before its `wait` was proposed is paired as soon as that `wait` is held, and a row that comes after the same call is in the log is paired only by what follows it: its result, the next block, or the end. Until then it cannot be told from a refused attempt, so the words before it can reach the lead chat as late as the `wait` ends (`desk::hold`). The run shows them meanwhile. Live rows and a restart go through the same rule. The desk carries a `wait` or a `report` out only once the harness has shown every call it holds back (`ConnectionControl::settled`) and those rows are stored. So a refused `wait` is not taken for the same call made again. An item that concerns a reflection is private to the lead, the decision on an action it proposed while reflecting (`ActionRecord.reflects`) included, and so is one that names no task while the lead has only a reflection open. The two kinds never share a turn: `taken_at_a_start` gives the lead its public items first and leaves the private ones for the next turn, also after an interruption gave both back, and `taken_in_a_turn` keeps a steer or a held `wait` to the turn's own kind, ending the turn when something of the other kind should wake it. A turn whose log gives both all the same is private. An item that names no task is sorted when it is queued, into `lead_turn.private`, so a reflection that closes before the item is read changes nothing: a wake is private if a reflection scheduled it or only a reflection was open, and word of a failed turn is as private as what that turn had been given. The start pack lists only the inbox items the first input gives. The lead has one run for all its work, so this is decided by what it was given, and what it writes about a reflection alone is never sent. Once the lead reads something of a reflection by itself, or reports one, every row it writes is private until it reads news again, also when a message of the builder's is still waiting: `lead_turn.switches` keeps where it turned, an earlier block that was public still answers when every later one is private, and a message it left unanswered is brought to it again, also while it holds other work. A scheduled wake carries the privacy of the action that created that job. The start pack omits private wakes from scheduled work and reflection actions from the history of tool calls. The lead’s transcript tail skips rows stored while narration was hidden. The private inbox still delivers the wake. The guide and a successful `ask` result tell the lead that the builder already sees the card and to avoid repeating it in prose. The report on a reflection is no row of the lead chat, and the summary of a task the lead was given up on never quotes its prose. A comment of the builder's on other work is news meanwhile. A report on the builder's own task is itself a message, because the lead chat shows it, so afterwards only a builder's message that is still unanswered counts.
  - **A small causal model. proposed (PO1)** Order is decided by the project log, never by the clock, which steps back under WSL. Each thread row keeps `after`, the sequence number of the log's last event when the row was first stored. `ProjectState.lead_turn` keeps the sequence number at which each thing the lead was given was read, and that of each `wait` it called. `ProjectState::lead_answers` compares them: a block answers only what was read after the last `wait` and at or before its last row, and a block whose row was stored late is taken to be no later than the `wait` it was written before. `Written.after` stores the result, and the builder's messages read after it stay unanswered. So a late row cannot answer a message the lead had not seen.
  - **Cut short. proposed (PO1)** When a connection fails, is stopped or the daemon restarts, the blocks that were whole are recorded first. A restart reads every row of the open turn and goes through the same rule once per block, so a crash between a `wait` and its message loses nothing and sends nothing twice. Text still streaming is not whole and is left out, and so is text that is only the provider's notice of the failure. `lead_turn.answered` keeps every answer given to each item the lead still holds, so a redo that answers only what was already answered and repeats any of those answers adds nothing, after any number of interruptions. A stop reads what the harness has written before it is acknowledged, also when the program has already exited. One that writes other words is a new message, and so is the same "Done." to another message of the builder's.
  - **After a `report`. proposed (PO1)** The answer to the project lead's report on the builder's own task says that the builder has the summary, and to write only if a message of the builder's is still unanswered. Every other report of the lead's is answered as before.
  - **Where it is recorded. proposed (PO1)** `connection/prose.rs` follows the run's stored rows, so what it holds is whole, redacted and never streaming, and knows nothing of the harness. `turns::lead_said` is the one way to make the `MessageSent` event (`Route::LeadToBuilder`, by the project lead). No other agent's prose passes it.
  - **Rows in the harness's order. proposed (PO1)** Claude Code in a terminal gives its text in the session file and its calls through hooks. The program writes that file about 100 ms after the hook, also while the call is still running or held for the daemon. So a call is held until the session file shows it, for 5 seconds at most, and the text before it is stored before it; a stop and an end read the file to date. An Antigravity session update that is not a call, such as usage or a plan, does not end the text it arrives in. A thought parts two whole sentences and never one.
  - **A question card comes only from `ask`. proposed (PO1)** Prose that ends in a question mark is words: it opens no card and waits for no answer.
  - **The gate does not hold it. proposed (PO1)** A post was a tool call, so "Ask me about" at Every decision held the project lead's answers for approval. The words are already on the builder's screen when they are recorded, so there is nothing left to hold. `ask` and `comment` are tool calls and wait at Every decision as every call does.
  - **Reflection text in the desktop and terminal.** Starting a reflection, reading a private follow-up or
    retrying an answered input hides unlinked narration. The project records each change of visibility at
    its log sequence. An equal phrase from a fresh turn has no bearing on earlier rows.
    The interval ends when the lead starts new work with fresh input after the reflection closes. An answer linked to its source
    rows appears once. The merged chat omits other prose in that interval, even after restart. The raw run
    still holds its text. The store projects only reports present in project chat. Both requested and automatic reflections keep their reports in the task, outside project chat.
  - **One copy, where it was written. proposed (PO1)** `Message.written` names the run, the item ids of the rows, when the last of them was written and its `after`. A message is refused when an earlier one already names one of those rows. The lead chat stays in the order of the log, so a reader's cursor never misses or repeats an entry. Clients draw a message with `written` in the place of its run rows (`thread_view::draw_messages_where_written`), by those ids and never by comparing text, and merge the lead chat and the run by `after`. So a message the builder wrote meanwhile stands below the answer that had not seen it, whatever the clock read.
  - **It does all a post to the lead chat did**: the lead thread and its search, the start pack's recent chat, the notification, the builder's MCP tools, and every builder message the project lead has read is handled.
- **Atomic projection at ingest.** `ProjectState::project_items` projects project events (gate action steps, landings, task openings, reports, reviews, structured progress, cancellations, merges, posts, evidence, and lead chat messages) into `thread_items` in the same SQLite transaction as the event log commit. A message to an agent (`message { to: agent }` or the builder's steer) is not projected when it is sent: its delivery writes it once, as an input item in the recipient's run thread (a mid-turn steer starts `read_state = unread` and turns `read` only when the harness confirms it), so a run thread holds only what its model was given.
- **proposed (K6b)** **A call is in its thread before the gate's record of it.** The transcript's tool call and the gate's action steps are two writers to one run thread, and a row's position is the order it was written. So before the desk carries an x100 call it asks the lease's connection to ingest what the harness has already given it (`ProjectCtx::caught_up`, `Cmd::CaughtUp`), and the harness supervisor gives a call's transcript output before it starts the daemon call. A call row then comes before its action steps, and a thread reads the same on every run of a script (`x100-orch/tests/fernleaf.rs`). For a harness that reaches the daemon over MCP the barrier covers what the supervisor has already read from the harness, not what is still in its pipe.
- **Runs and identity.** Each run (`Run`, `run_...`) has a `RunPurpose` (`Work`, `Review`, or `Lead`) and an optional immediate parent (`Run.parent: Option<RunId>`), and each lease belongs to one run. A run thread is keyed by `ThreadKey { agent, run, call }`, so it continues across the run's lease generations. Each `thread_items` row has a stable `(thread, item_id)` upsert key, monotonic per-thread `position`, `thread_kind`, `run_id`, `lease` (the lease that wrote it), `thread_run`, `parent_call`, `agent_id`, `task_id`, `turn`, `author`, `at`, `visibility`, `streaming`, `read_state`, JSON `body`, and `search_text` indexed into `thread_items_fts` by SQLite triggers.
- **Full capture and honest gaps (18.2).** All four adapters (Claude Code headless, Claude Code terminal, Codex, and Antigravity) capture full user-visible reasoning (`Thinking`), tool calls and results, subagent lifecycles, and compaction boundaries into `thread_items`, redacted at the storage boundary. A subagent that cannot be joined to a spawning call is kept under `agent:<id>` (`Partial::Unattributed`) and never dropped; any capture gap is recorded as `ItemBody::CaptureGap` (`Partial::Gap` or `Partial::SummaryOnly`). Terminal-only screen interactions stay in `terminal.read`.
- **`ask` and `comment`. proposed (PO1)** Agents have no `post`. `ask { text, header, options }` is the project lead's alone and puts one decision card in the lead chat, with 2 to 4 options. `comment { on: task | file, text, attachments, in_reply_to, mentions }` writes on a task or a file, and wakes its owner. An optional status submits a report with the comment. The project lead shows the builder a file by naming it: a link to its path, or its `fil_` id, opens it. The builder's own MCP server keeps its `post`. `message { to: agent }` steers a related run directly. A review request and report evidence go with `report` (`request_review`, `no_evidence`), standalone evidence with `add_evidence` or `record_evidence`, and a turn is interrupted with `agents.interrupt_turn` or `task` `cancel`. `task` `update` with a `progress` that has `done` records the task's progress; a `progress` without `done`, and no other change, is a comment on the task. A start pack shows the newest of the two as the task's progress note.
- **`thread` tool and permissions.** Agents (`thread`) and the builder (`threads.search`) query `thread_items` and `thread_items_fts` directly, with `thread_kind` (`run`, `lead`, `task`), `run` (`RunId`), `byte_budget` (default 32768, maximum 262144), and a UTF-8-safe `continuation` cursor. Reading a task thread (and `task` `read`) returns `BoundRun` links to the runs bound to that task that the reader may read. One rule decides what a run may read, and it is the SQL `WHERE` clause built from the reader's scope (`x100-store/src/threads.rs`, `push_auth_cond`): rows, FTS snippets and bound-run links all come through it, and nothing is read unscoped and filtered afterwards.
  - A run reads its immediate `parent_run` (`thread: "parent"` or `run: <parent_run>`), never its grandparent.
  - A `RunPurpose::Review` run never reads its parent, and neither it nor any run under it reads a run outside its own lineage, so a reviewer never sees the author's run thread, even through a parent that saw it. A run under a review reads its own Work parent.
  - Since K5d every report on a task an agent delegated is reviewed in a `Review` run x100 opens for it (see [Review runs](#review-runs)), so reviewer isolation holds end to end: the delegator's own `Work` or `Lead` run reads its child's run but no longer reviews.
- **Protocol and views.** `threads.read` and `threads.subscribe` take a `ThreadAddress` (`Run(ThreadKey)` or `Named("lead" | "tsk_...")`) and stream rows straight from `thread_items`. A run's thread can be followed from the moment its lease is granted, before its first row. The app's `ThreadPane` (`x100-app/src/team/threads/mod.rs`) and the terminal's `ThreadUi` (`x100-tui/src/thread.rs`) follow `ThreadAddress::lead()` alongside the project lead's runs and enrich live question and report state from `ProjectState`.
- **Accepted exception: the lead chat's merge.** The lead chat keeps its current look until K6, which interleaves the lead stream with the project lead's run rows by time. Each client does that interleave in `x100_client::thread_view::interleave_lead_chat`. Serving it from the daemon would need a cursor across two threads that K6 replaces, so the one client-side merge stays until K6.
  - **K6c kept it, and that needs the owner.** The K6c brief asked to delete the merge (then `merge_lead_view`, renamed `interleave_lead_chat` in the K6c repair) so the clients read the lead thread as stored. It holds no needs: it puts the project lead's own run rows (its words, its tool calls, and K6b's delegated rows that open a run's tab) between the lead thread's posts by time. The lead thread does not store those rows, so deleting it would take the project lead's own run out of its chat, against K6b's decided chat. The orchestrator kept it and reported it to the owner. Removing it needs the run rows written into the lead thread too, or the owner's word that the lead chat drops them.

**As built (2026-12-16)** A **start pack** is the daemon's internal name for the two parts of
connection setup. The run shows them separately, followed by the input that starts the turn.

- **System prompt.** `ConnectionSpec.system_prompt` holds the project and role, workspace and repository
  rules, a short skill index and the agent's identity. Shared instructions precede agent-specific text.
  Codex receives developer instructions. Claude Code and Antigravity use their system prompt settings.
  This keeps the prefix stable across changes to the inbox, current work and model catalogue.
- **Initial context.** A fresh connection gets the reason for starting, model and delegation tier, image
  availability, current task and progress, and short summaries of other work and running processes.
  The lead also gets the preview status and up to three recent messages in the same conversation.
  A resumed session gets changes of assignment and current image guidance. The adapters label this
  background once at the beginning of the first user turn, with a boundary before the current input.
- **Current input.** Inbox items arrive here, including the builder's words and attachments, a new
  assignment's full brief or a report to review. Recent chat leaves out pending messages and questions
  already quoted in full without files. A change of conversation brings a short excerpt from the
  destination. The lead gets its current task from that conversation, with the project board shared. Further turns and steers use the same session without repeating the setup.

The agent can ask `load_skill` for `x100:workflow` (the full guide for its role, ending with the models it can
delegate to, and short enough together that Claude Code shows all of it when it is read with other results;
**proposed, 2026-12-30**, issue 202) and `x100:specs`
(heading links and the rules for linking tasks). A lead or worker can also ask for `x100:models`
(the project's allowed models and effort levels) and `x100:activity` (recent work, calls and discussion).
The description of `delegate` points to the live catalogue, so a model change does not rewrite the tool
description. A name with the `x100:` prefix that is no reference loads the skill of that name, and is recorded under
the skill's own name; a reference comes first. A name that is neither, or that this run may not use, is refused with
the skills and references it may (2026-12-26). The agent reads a task in full with `task` and earlier messages or evidence with `thread`.
A reviewer keeps its existing limits on whose work it can read.

**proposed (2026-11-28, tsk_01M8JSPG12S5G1Y1P6Z1SRF5FP)** Every file the pack or an inbox item shows is named
with its id, so the agent can pass it on in `attachments` or as `report` evidence: a message's or a task's files
as one line each, `Attached: fil_… (name)`, the id first as in `Task: tsk_… (title)`; a file on a piece of
evidence, in a comment's item and in thread lines, as `[file: name (fil_…)]`; and a chat message's files in the
project lead's recent chat as `[attached: name (fil_…), …]`. The current task lists its own files after its ask. The agent
opens one by its id with `read_file`, among the agents' tools below.

The configured share of the model window and a 100,000-byte ceiling bound the setup budget.
The system prompt stays intact. The initial context takes what remains and marks a cut when it has room.
There is no automatic transcript tail or patch. The agent can check the branch against the merge target.
On request, `x100:activity` gives up to 20 recent task calls in 10,000 bytes, with arguments and results
clipped to 300 bytes each and earlier calls counted by tool. It omits reflection calls.

**proposed** A failure takeover always rebuilds from the start pack, even when the new connection uses the same
harness, so a broken provider session is never replayed. Healthy warm connections stopped for capacity
(`SlotNeeded`, `NextTask::Kept`), sandbox mount changes (`SandboxChanged`) or a delegation asked `fresh` may
resume their provider session on their own task before the prompt cache expires (`LeaseStart::Resumed`), and
one kept for its agent's next task resumes there (above), falling back to a fresh start pack if the session's
files cannot be copied or the resume fails.

## Finding a connection

**decided (owner, 2026-11-11)** The daemon finds or allocates a compatible connection for all work. Nothing pins an
agent to a harness or model.

**decided (owner, 2026-11-28, PRD-83)** A builder's chat pick applies to the project lead. A delegator's model list applies
to the task it delegates.

**decided (owner, 2026-12-02)** With "Fix subagents" on, the chat pick's model applies to every agent of the
project, so a run can be held to one model.

- **The builder's pick in the chat**, which the project lead runs on. The builder sends a message with a model, an
  effort or both picked, and the project keeps the pick (`ProjectEvent::ChatPickSet`, the builder's only, read by
  every client from `Project::chat_pick`) for every later turn of the project lead until the builder picks again or
  picks Auto. A message sent with no pick leaves it as it is. A warm project lead connection on another
  model is retired (`Unfit::NotPicked`), and one mid-task hands off (`PlannedReason::Picked`). Switching to Auto
  retires nothing: the warm connection on the picked model keeps the project lead's turns until its warm period ends, and
  only the project lead's next new lease is the router's.
  The desk checks the effective model and effort before a steer or wait delivery. If they differ,
  the message stays queued for the next turn. A held wait can finish, and a running command finishes
  normally. The client compares the previous connection from `ConnectionStarted.from` with the model
  at the new turn. An actual model change gets a separate handoff notice naming both models.
- **Subagents fixed to the pick.** The pick's `fix_subagents` (serde default off, so a pick stored before it
  reads as off; dropped by `ChatPick::normalized` when the pick has no model) holds every other agent to the pick's model. `x100_router::pick_for(project, agent, purpose)` is the one place that says
  what the pick holds a turn to: the whole pick for the project lead's work, the model alone (`Pick::fixed`) for anyone
  else while the flag is on, otherwise the recipient's own pick if present. The orchestrator's turns, the warm-connection checks
  (`upkeep`, `hand_off`) and triage all ask it. A fixed turn skips the task's list and its tier, as the project lead's
  pick does, and is recorded as `Chosen::Fixed`. Each agent keeps its own effort, since its task's
  effort is what its delegator set for the work, and the decision model's advice holds where the model offers
  that level. A picked model often has one level only (Claude Code reports none for Haiku, which discovery
  offers at Low), so where it offers no level the project's range admits for its task, the turn runs at the
  least level that meets the task, or the model's highest (`rules::picked_model_effort`). The project lead's pick of a
  model alone falls back the same way, where it used to wait with no effort in range. The fold admits a
  lease outside the project's range only for this, a `Pick` or `Fixed` lease on the pick's model, and for the
  project lead's picked effort. A picked model no allowed harness on the machine offers leaves no candidate, and the
  turn waits with `Incompatible::PickNotOffered(model)`, a reason for the builder, rather than run on another
  model. A warm connection on another model is retired, or handed off mid-task, as the project lead's is.
- **An agent's own pick.** A builder's `agents.steer` can set or clear a model and effort for its recipient
  (`ProjectEvent::AgentPickSet`, read through `ProjectState::agent_pick`). The writer checks the pick and
  appends its change, the message and its delivery together. An omitted pick preserves it and an empty pick
  clears it. The project lead's pick and Fix subagents can only be set through `chat.send`. While Fix subagents
  or a task's model list governs the work, the saved local pick stays dormant and a new nonempty pick is refused.
  An allowed installed harness must offer the requested model and effort together within the project's range
  and meeting the minimum of each open assignment that relies on this pick. A running turn keeps its lease. The next route or handoff checks the
  constraints again, without the lead's effort exception. If the pick no longer fits, the turn waits.
- **A task's list of models.** A delegator hands a task on with `delegate` `models`, an ordered list of model and
  effort pairs, one per harness it wants used, each optionally naming the harness (the account). The list is
  checked against what the allowed harnesses offer, at the efforts they offer and inside the project's range,
  and kept with the assignment (`Assignment::models`). The router starts the first entry every rule passes,
  passing over harness and model pairs that failed on the task. A spent account, a cool-off, a disallowed
  harness or a failure can move the task down the list.
  An agent woken with no task under way, such as by a comment on one it finished, keeps the list of the
  last task it worked on (`ProjectState::last_assignment`), unless a model is picked for it (#170). As with
  a task under way, an effort picked alone does not set the list aside.
- **Original images.** `delegate.image_generation` defaults to false. When true, the desk checks for an
  installed Codex terminal login allowed by the project, with a model that meets the task's
  effort in range or offers the model fixed by the builder. It explains a refusal before opening the task
  or agent. It leaves temporary capacity checks to the router. `Assignment::image_generation` limits the
  assignee's work to Codex logins for every choice, including warm reuse, list fallback and handoff.
  Fix subagents still selects the model and uses the nearest effort offered on a login. A busy login
  queues the work. A blocked one can take the normal retry when it falls due. Handing the whole task on
  keeps its image requirement. The review runs independently and ordinary tasks retain their usual fallback.
  Both fresh and resumed connections receive the current image guidance in their first turn. A login
  makes generation possible only if the subagent finds the built-in `image_gen` tool.

**decided (owner, 2026-11-29; one tier below the delegator by the owner's plan of record, 2026-12-05, section 18.1 point 1,
and the owner's answer Q2, 2026-12-08)** With no eligible list entry, a child targets one tier below its
delegator's: Mid under Top, Small under Mid, and Small under Small, the lowest tier. There are no roles, so a
child that will delegate in turn is treated as any other. The exact calling lease's catalogue tier is stored in `Assignment::parent_tier`. A scheduled
delegation uses the tier at scheduling time. An agent-delegated assignment written without a tier assumes Mid,
so replay and takeover give it a stable target. The router tries the target tier first, then lower tiers in
descending order, then higher tiers in ascending order. It chooses the cheapest compatible model across the
allowed harnesses within each tier. Among models at one price it takes the lower effort, then the harness, then
that harness's newest model, the one whose id has the highest numbers read in order (`claude-sonnet-5-5` over
`claude-sonnet-5` over `claude-sonnet-4-6`), then the model name and machine so the choice is deterministic.
Discovery gives every model of a tier one inferred price, so without the version the name alone would pick the
oldest. The version comes after the harness because numbers compare only within one provider's ids. It retries a
failed harness and model pair only when every fresh option is exhausted.

A compatible warm connection can keep its turn at the same priority. An earlier eligible list entry or an eligible
tier earlier in the fallback order can replace it. `LeaseGrant::chosen` records the builder pick, the selected list
entry, or the automatic choice. The delegated choice records the target and selected tiers and whether the
task's list was exhausted so the Log can explain the fallback. The guide shows the active model and
tier, explains the automatic defaults and shows how to use lists for hard work or builder instructions.

**proposed** Each harness publishes the models it runs, each at one or more effort levels (Low to Max) with a
price. The delegator states the effort a task needs when it delegates it. A lease is compatible with an agent's
work when all of these hold:

1. Its effort level is at least what the task needs, once that is clamped into the project's `effort` range, and
   is itself inside the range.
2. The builder allows its harness in the project. A project allows harness accounts, never single models:
   every model an allowed harness reports it offers may run, so the models follow what each harness reports.
3. Its harness is not blocked: no connection of it failed for a reason only the builder can fix (see
   [What needs the builder](#what-needs-the-builder-pause-and-stop)).
4. Its harness and model are not cooling off after a provider failure.
5. Every usage window of the login it runs on is below where this kind of work stops (see
   [Capacity](#capacity-usage-windows-room-and-the-queue)).
6. Its machine can run the agent's sandbox, is under its cap on live leases, and has more free memory and disk
   than its floors. In v1 there is one machine. A terminal connection's login is under its cap, and a leaf's
   leaves a slot for each project lead and each run that has delegated without a live lease (see [Harnesses](#harnesses)).
7. The project's budget allows it.

Every turn needs a compatible lease, a further turn on a warm one included, so a budget that is reached stops
the next turn, not only the next lease.

**Effort is one project setting (owner's plan of record, 2026-12-05, section 18.1 point 1; this replaces the defaults decided by
the owner, 2026-11-29, that a new leaf defaulted to Low through High and a manager inherited its parent's
range).** The project has one `effort: EffortRange`, Low to High by default (owner, 2026-12-09;
`EffortRange::NEW_PROJECT`), which the builder sets
(`projects.set`, `SettingChange::Effort`); there are no per-agent ranges and no tool to set one. A delegation states the
effort its task needs, and it is clamped into the project's range. A task's effort can change when its delegator
sends it back asking for more or its assignee asks for more in `task` `update`; either is clamped the same way.

The router looks in this order:

1. **Find.** Reuse a compatible warm connection when it matches the highest eligible list entry or tier, or when
   automatic routing has no task preference.
2. **Allocate.** Grant a lease on the least expensive eligible harness, model and effort at the highest eligible
   priority. The choice and its
   cost go in the log and the ledger.
3. **Wait.** If nothing is compatible, the agent waits for room and its parent (`parent_of`) is told why. A change that
   could help (a setting, a budget, a cool-off ending, a slot freeing) ends the wait. If the wait reaches its
   deadline, the daemon reports the task failed to its delegator.

**proposed** A harness and model that fail for a reason that looks like the provider's (an outage, a rate limit)
cool off for a set time, for every project, and are skipped meanwhile. A refused key is not cooled off: it
blocks the harness, and the daemon tries it again by itself, one connection at a time, until a try works
(Blocked harnesses, under [What needs the builder](#what-needs-the-builder-pause-and-stop)). The end of a
cool-off is a job. Both harnesses retry a failing provider themselves, so their retry counts are set low and the
router is what moves the work elsewhere.

**One budget per project (owner's plan of record, 2026-12-05, section 18.1 point 1; this replaces budgets per lead inside the
project total, decided by the owner, 2026-11-11).** The ledger holds the project's budget, which the builder
sets. Every lease's cost is charged to the project, and before a lease is granted the router checks the
project's budget. There are no lead budgets and no tool to set one; `verify/budget.rs` proves the project total.

**proposed** How charging works:

- The cost of a turn is what its harness reports (Claude Code), or the tokens it reports at the model's listed
  price (Codex and Antigravity). The charge records which.
- A price covers input, cached input, output, cache writes at two lifetimes, and a higher tier for long prompts.
- Under a subscription login the figure is what the same work would cost at list price, not what the builder
  pays.
- When the project reaches its total, the daemon posts the notice in the chat itself, since a project lead turn to
  say so could not be paid for.

### The project lead's model and effort

**The rating is dropped (owner's answer Q8, 2026-12-08).** Two decided paragraphs stood here: the first message
of a project was rated for difficulty and the rating chose the project lead's tier and effort (owner,
2026-11-17), and each new task of the builder's was rated while the chat's picker was on Automatic (owner,
2026-11-28). The owner dropped the rating: the project lead's effort comes from the project's `effort` setting and
the router's per-turn choice, and its model from the builder's pick in the chat or the router's cheapest
compatible model, as any agent's. The rating's module in `x100-gate`, its fold, its event and its Log wording are
deleted.

- **Tiers.** Each harness's catalogue states a tier for each of its models, small, mid or top, which the adapter
  fills in. Claude Code: Fable and Opus top, Sonnet mid, Haiku small. Codex, by price against Claude's: astra
  top, 6.1-sol mid, 6.1-terra and luna small. Antigravity: Gemini 4 Neon (and Opus on Google login) top, Gemini 4
  Hydrogen and Argon (and Sonnet on Google login) mid, Gemini 3.8 Flash small. A fake harness's script states it
  per model, mid if it does not say. A harness with other model names maps onto the same tiers, and the router
  keeps no table of names. A child's default tier is one below its delegator's (see [Finding a connection](#finding-a-connection)).
- **The builder's pick.** A model or effort the builder picked in the chat holds for every turn of the project lead
  (worker reports, comments, waits, handoffs and cold starts included) and comes before any triage of effort,
  until the builder picks Auto (see [Finding a connection](#finding-a-connection)).

## Capacity: usage windows, room and the queue

**decided (owner, 2026-11-17)** x100 knows how much of each login's allowance is left where the harness reports
it, slows before a window is spent, queues work by priority when capacity is short, and says when it will resume.
A machine's cap covers memory and disk as well as connections. In the week this was decided, two or three agents on
one subscription used up its five-hour and then its weekly window and stopped with "You've hit your 5-hour limit
· resets 11pm", and seven agents building at once filled a 1 TB disk. The rest of this section is **proposed
(R9)**, the design as built.

**A usage window as data.** A window belongs to an `Account`: the login terminal connections share, or for a headless
harness the account x100 knows only as that harness. Each window has a name ("5-hour", "7-day", "third-party",
or "limit" for a limit message that names none), a share used (`Percent`), a reset time if the harness gave
one, and the models it holds back when it covers only some of the account's (`models`, left out for every
model). Antigravity's third-party quota is the one such window: it names the account's non-Gemini models and
the model that stopped on it, and the router passes over only those. Claude Code
gives its status line `rate_limits.five_hour` and `.seven_day` with `used_percentage` and `resets_at`, which the
terminal adapter reads at each turn's end; Codex sends `account/rateLimits/updated` with a primary and a secondary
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

Held only in memory: the windows a Codex connection last reported, which give a limit its reset time, and the
machine's room, measured when it is needed. Claude Code's adapter passes on its windows at every turn's end and
the router decides what is new.

**Slowing before the wall.** Three daemon settings, the same for every project because a login's windows are
shared by every project on it, so a per-project threshold would let one project spend another's reserve:

| Setting | Default | What |
|---|---|---|
| `new_work_below` | 90% | New work of a run that has not delegated starts only while every window of its login is below this. |
| `lead_and_delegators_below` | 97% | The project lead's turns, and those of runs that have delegated, start only below this. |
| (work in flight) | 100% | A task already begun (a turn of it ran, a progress note was written, or its connection ended mid-task) goes on until the window is spent, and so does a Review run, whose verdict its delegator waits on (**proposed (K5d)**). |

The 90 matches where the harnesses used to warn. Of the last tenth, seven points are for work already in flight
to finish, and three for the project lead and the leads to review it and tell the builder. These are guesses until a
real login shows how much one turn of each kind uses (see `docs/STATUS.md`). A refusal names the window, how full
it is, where this work stops and when the window resets, and the Log says it in those words.

**Queueing by priority.** A refusal with any capacity reason (a usage window, the machine's room, a machine's or a
login's cap, a cool-off) means an allowed connection will fit once it clears, so the agent is queued: it waits for
room with the reasons, and the time it is expected to start is the earliest reset among them ("when a connection
ends" for room). A turn waiting on the memory or disk floor is decided again on the project loop's
`room_recheck` beat (30 seconds), the one the low-disk cleanup runs on, since room frees as other programs end
and no event says so: half a minute is short beside a turn, and the beat measures the room for the cleanup
anyway, so it costs nothing while no turn waits. The beat is a `tokio::time::Interval` kept across the loop;
a recheck made as a new sleep each time round the loop never fired while the cleanup beat, of the same period,
woke the loop first, and a project lead stayed queued eleven minutes after the disk had freed. Its parent is not woken to hear of it: a lead's turn to note it would spend the reserve the
queue waits for. Other refusals (a budget, a blocked harness, nothing allowed, no effort in range) need a
decision, and the parent is told as before. A budget holds every lease alike, so a refusal with a budget among
its reasons is not queued, whatever else it holds. What a refusal comes to is one function, `RoomWait::of` in
`x100-core`, which the orchestrator, the usage queue and the list of what needs the builder all ask
(proposed R8, round 2). A queued agent's wait deadline is the daemon's default wait past its expected start, so a queue
for a weekly window is not listed as waiting too long after a day. The deadline fails nothing (see "Nobody
working and nothing listed"). When anything frees, each project's turn loop tries its
queued agents first, in rank order:

1. Work in flight before new work.
2. The project lead, then the leads, then the workers.
3. What the delegator marked with `delegate`'s `priority`: urgent, normal (the default), later. It is recorded as
   `TaskEvent::PrioritySet`, and a `delegate` call recorded before priorities existed reads as normal. A task's
   size (see "Task size") orders nothing here.
4. The longest waiting first.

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
(America/Chicago)" is a limit. Both Claude Code adapters read the turn's words. The terminal adapter also reads
its screen, but only for a failure of category `rate_limit` or none, and only a line that begins as Claude
Code's own notice does ("You've hit your …", "Claude usage limit …", "5-hour limit …", past the markers drawn
before it, `limits::limit_notice`). The screen also shows the prompt the adapter typed and the model's and
tools' output. On 2026-11-30 a line of the App worker's inbox about a 7-day usage window was read as the notice,
and held the login's 7-day window at 100% until its real reset (T-226). Codex's `usageLimitExceeded` gets its
reset from the windows it last reported. A limit is not an outage, so nothing cools off, and not the work's
fault, so it does not count toward the three failures that hold an agent while its hold keeps its harness and
model out. A report of the account's real usage replaces a hold. If the same pair is let back in before the
reset its last limit named and stops on a limit again, the hold did not take: that limit counts toward the
three and the pair is skipped, so a limit that does not hold cannot repeat without end. The window it names is recorded at 100% until the time the words name, read by
`x100_harness::limits::read_limit` ("11pm", "Nov 16, 11pm", "1:20pm (America/Chicago)", "try again in 2
hours", and Antigravity's packed "Resets in 126h29m45s", "24m59s" or "45s"), from when the failure reached the
daemon. A limit can also come as a turn's text rather than an error: Antigravity sends "⚠ Third-party quota
reached. … Resets in …" as an ordinary answer in a turn that ends completed, and its adapter fails that turn as a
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
The agent's next lease is a takeover as for any failure: the router skips every harness on the spent login, so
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

**A machine's room.** Before a connection starts, the daemon measures free memory (`sysinfo`'s available memory) and
free disk (`statvfs`, the least free of the daemon's data directory and the projects root). A start is refused
when either is below the daemon's floor, `memory_floor` (2 GB) or `disk_floor` (25 GB for a daemon made since 2026-12-20, see below), and the Log says how much
is free against the floor. An agent held by room is tried again when a connection ends and every 30 seconds, since
room also frees as other programs on the machine end. A further turn on a warm connection is not refused: its memory
is already taken and its work is in flight. Room is never recorded.

Measured (see `docs/STATUS.md`, R9): a fake connection in its bubblewrap sandbox, with its helper and its command,
takes about 40 MB; a real Claude Code process on this machine 200 to 520 MB, Codex's app-server about 100 MB. The
memory floor of 2 GB keeps room for about four real connections beyond the floor's own margin. A worktree of a small
project costs little, but its build output does not: x100's own worktree is 20 MB of source and grew a 65 GB
`target` directory through one round of workspace builds and tests. The disk floor was 50 GB, to keep one such build's
room. **decided (owner, 2026-12-20)** The floor is 25 GB: a Mac mini with a 228 GB disk, or a hosted runner, is often
below 50 GB free and then starts no agent. So that a recorded history reads as it was written, the default in
`DaemonSettings` stays 50 GB, and a new daemon records `disk_floor` 25 GB through the setting event when its log is
first created (`NEW_DAEMON_DISK_FLOOR`). A daemon made before that keeps 50 GB until the builder changes the setting.
The settings show 25 GB as the default, and resetting the setting sets 25 GB (`DaemonSettings::new_daemon`).
A machine that builds large output sets the floor higher, and a project's own builds are covered by `build_room`. The floor stops new connections; it does not stop builds already running from filling the disk.

**proposed, not built: a project's build output.** (R12 built the first step and a build room per agent instead
of the third: see [A repository x100 did not create](#a-repository-x100-did-not-create).) Three steps, cheapest
first. A worker's ignored build output
(`target`, `node_modules`, `.next`) is deleted when the worker is retired, since its branch holds the work and the
next worker builds again. Since 2026-11-28 each task has a worktree of its own, which goes once the task is done
(see [Agents and runs](#agents-and-runs)), build output and all. A shared cache of compiled crates was the second step; ADD-29 decided against it and
made each build smaller instead, and shares the builder's toolchain and registry read-only (see [A repository x100
did not create](#a-repository-x100-did-not-create), Disk). And a connection whose sandbox's disk use passes a
per-worker quota is told to clean up before it is stopped: built as [Build output](#a-repository-x100-did-not-create),
measured after each turn, a note in the turn input past a cap, and a removal from idle agents when the disk runs low.

**What the builder sees.** The Usage tab shows each account the
project can run on with its windows (how full, when each resets, what it said when a turn stopped on it, in red
past where new work stops), the queued agents in the order they will start with their task, why, and when they are
expected to start, and the machine's memory and disk against the floors with its live connections against its cap.
Room comes from `machines.room`, which the tab asks for every five seconds while it is open.

## Reuse, compaction and retirement

**decided (owner, 2026-11-11)** Connections are reused where it pays.

- **Reuse.** When an agent finishes a task and another arrives soon after, the same connection takes it, so the
  agent keeps its context and the provider's prompt cache stays warm.
- **Retire.** A connection ends once its context is large and filled with many unrelated tasks.
- **Compact.** A connection can be compacted after each task is finished and the project lead has verified it.

**proposed** How that works (updated in R17 for continuous sessions and prompt caching):

- **Warm connections and observed cache TTL.** A lease whose turn ends goes to Warm instead of ending, its
  connection kept. Its warm period is the longer of its model's published `cache_lifetime` and the TTL observed
  from its provider usage (when a connection reports `cache_write_long > 0`, x100 treats its cache lifetime as one
  hour instead of five minutes). The end of that time is a job. The connections of the project lead and of agents whose open run has delegated ask
  for the one-hour cache where their harness supports it, since their turns are separated by waits on their children.
  Other agents start on the five-minute cache, whose writes cost less. **proposed (issue 202)** When an
  agent on it waits more than five minutes for a tool, such as a slow build, the cache is lost and the next request
  writes the whole context again. The daemon records such a wait as `LeaseEvent::LongPause`. From the second one in a
  project, every connection that starts asks for one hour (`ProjectState::long_cache`). One wait can be an accident,
  such as a server run as an ordinary command, and waits that overlap count once. Connections that are open keep what
  they started with. Claude Code takes the lifetime from `CLAUDE_CODE_PROMPT_CACHE_TTL`, which its
  documentation says needs 2.1.242; an older one keeps its default, one hour on a subscription.
- **Session resume and LRU slot eviction.** Provider session continuity is decoupled from a live OS process.
  When a working agent hits a machine or login concurrency cap (`terminal_connections_per_login`), or a login's slots
  kept for delegators, the daemon evicts the oldest idle warm connection (`RetireReason::SlotNeeded`) to free its
  slot, never a delegator's for an agent that has not delegated and is held back by a login that keeps slots (one
  with more than one), and the project lead's last. On `SlotNeeded` or
  `SandboxChanged`, the orchestrator remembers the connection's provider session id (`Ready.session`) until its cache
  expires; if the agent wakes before expiry on the same harness, model, effort and machine, the run's next lease
  resumes that provider session (`claude --resume`, Codex `thread/resume`, or Antigravity `session/resume`,
  recorded as `LeaseStart::Resumed { from }`) and falls back to a fresh cold start if resume fails.
- **A connection's context stays under half its window (decided by the owner, 2026-11-30).** No turn starts on a
  connection whose last reported context is past the daemon setting `retire_at_context` (default 50%), whatever its
  agent (the project lead, a lead or a worker) and whether it is mid-task or between tasks. When the router decides the
  agent's next turn and the warm connection is past the share, it compacts first where its harness can (Claude Code,
  Codex and Antigravity do), and the turn is decided again once it has. Where the harness cannot compact, or a
  compaction leaves the reported context still past the share, the lease is retired (`ContextFull`) and a new
  one takes the turn. A connection mid-task gives its work to the new one as a planned handoff with no last turn,
  which would run past the share: the new connection starts from the progress note and the transcript's tail. The
  log records each of these as `LeaseEvent::OverShare`, with the fill and the share it was past, which the Log
  shows in one line. Compaction clears the lease's recorded context until its harness reports it again: Claude
  Code headless and Antigravity report it as the compaction ends; Codex and Claude Code in a terminal report it
  with the next turn's end, so a compaction that leaves one of those past the share is found at the turn after. A connection past
  the share that gives up its slot (`SlotNeeded`, `SandboxChanged`) leaves no session to resume. A `wait` held
  open in a turn ends the turn once the connection is past the share (below). Within a turn the harness's own
  auto-compaction is the backstop: Claude Code compacts at 75% of its window (`CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`),
  **proposed (2026-12-20)** counted as 200k tokens whatever the model has (`CLAUDE_CODE_AUTO_COMPACT_WINDOW`), so at
  about 150k at the latest. **proposed (2027-01-01)** For an agent that delegates (`delegates`: the project lead, and an
  agent whose open run has handed work on) it is counted as 300k, so its history is cut later, at about 225k at the
  latest. The lead holds the plan, the contract between the parts and what each part reported; in all 19 SVG editor
  builds checked it was cut before delivery, mostly between minutes 13 and 22, then stood still for about 38 seconds and
  read its own files again. What is given up: waking such an agent after its cache ran out costs more. It is settled when
  a connection starts, so an agent that first delegates later keeps 200k until its next connection. The shares x100
  judges a connection by still use the model's own window. A worker does its whole job in
  one turn and every request sends the history again, so on a model with a 1M window the turn-boundary rules above
  never act and the cost of a long job grows with the square of its length. In the SVG editor benchmark one worker's
  history reached 452k tokens, and four workers used 85M of the build's 108M. Codex compacts at its model's default
  `model_auto_compact_token_limit`, so one turn that reads a long build's output compacts instead of failing on
  "Prompt is too long". Seen 2026-12-01: three connections on 200k-token models failed that way in one hour while
  auto-compaction was off.
- **Context-gated post-task compaction.** After a task's Review run accepts it and x100 merges it, the connection is compacted
  before its next turn when its reported context fill is at or above the daemon setting `compact_at_context`
  (default 40%; setting 0 compacts after every accepted task). It is below `retire_at_context` so a warm connection
  compacts where a task ends, before it would be forced to at a turn boundary mid-task. Below that threshold the
  warm connection continues uncompacted so the provider's KV cache stays intact across related tasks. When compaction
  is needed and the harness cannot compact, the lease is retired (`CannotCompact`) and the next starts from a
  start pack.
- **Retirement.** An agent other than the project lead retires when it has no open run on a task, no live lease and
  no open or queued task, and either it has had `retire_after_tasks` runs (default 10) or it has been quiet for
  `retire_after_age` (default 4h) since its last run closed or its last lease ended. A run on no task, which a message
  or word of a cancelled task opens, stays open until then and does not hold it. The same two settings replace a
  warm connection between tasks: when it has carried `retire_after_tasks` tasks (`TooManyTasks`) or is older than
  `retire_after_age` (`TooOld`). A connection also retires when its warm period ends. Its context is judged only
  when its agent's next turn is decided, as above, so a connection never needed again is not paid to compact.
- **Project lead session permanence.** While any project task is active, the project lead's warm
  connection stays open past normal `WarmTooLong`, `TooManyTasks` and `TooOld` thresholds, and LRU slot eviction
  evicts non-project-lead connections before the project lead. The project lead's system guide instructs it to delegate incoming inbox
  processing to a dedicated inbox-processing subagent so updates arrive while its session stays live. Once all
  tasks are idle, the project lead's warm period expires normally and closes the session cleanly (`RetireReason::WarmTooLong`).
- **Nothing is lost on retirement.** Anything the agent must keep is written to its progress note
  before a connection is retired. A warm connection needs no extra turn for this: an idle agent has reported its task,
  and a waiting one wrote its progress note when it called `wait`.
- **Observability.** `BudgetView` derives project-wide and per-group (the project lead and other agents) prompt cache hit
  ratios (`cache_read / all_input`), warm-reused turns vs total turns, and cold vs resumed lease starts directly
  from the event log, shown in Usage and in `x100-bench` reports.
- **Usage by tool.** A result a tool returns is read again, as cached input, by every later request of the same
  conversation until it is compacted, so a small change to a tool's output pays back many times. The daemon's
  `usage.tools` (**proposed**) measures where that goes, derived on read, with one new stored row kind
  (`model_request`, below): it reads the run threads already stored, one conversation at a time (a subagent's thread is its own conversation, and a
  compaction or a connection that did not resume ends the context), and for every tool call records the program of a
  shell command (the real one, past `cd`, environment assignments, wrappers and `bash -c`, and whether a `head` or
  `tail` stage follows a pipe), the size of what the model wrote and of the result, and how many later requests carried
  the result. Sizes are estimates, a quarter token for an ASCII character and one for any other, because the
  transcripts carry no count for a single result. A result cut to the stored limit is counted at its whole size from
  the cut's own marker. Which model request a call belongs to is read two ways. The Codex adapter stores a
  `model_request` row (a unit item, shown nowhere) before the first thing each model response produces, found from
  the end of the response before it (`thread/tokenUsage/updated`) or the start of the turn, because a Codex command
  is one row holding both the call and its result and so says nothing of which response it came from; commands of
  one response share a request however their rows interleave. Where a connection stored no such row, a request is
  a run of model output, text, thinking or calls, that follows an input or a result, which counts a call that
  launches while an earlier call of the same response has already answered as a request of its own (Claude's
  parallel subagent launches). The display-only `read_file` rows Codex adds for a read-only command are not calls
  (`x100_core::thread::display_read_call` names them for the adapter and the analysis alike). A compaction or a
  connection that did not resume ends the context. The carried cost is the result size times
  those requests, the shares are read against the input the project or agent was billed for, and `x100_core::tool_usage`
  holds the whole derivation, so the app, the terminal interface and the builder's MCP `usage` tool show the same
  numbers.

These thresholds are settings with defaults, measured and tuned in M17. They are daemon settings, the same for
every project, along with `compact_at_context`, the stall timeout, the default wait deadline, the minimum repeat,
the start pack's share, the limit on turns that neither report nor wait, and the watchdog's thresholds and window
(`stuck_review_after`, `stuck_connection_after`, `stuck_renudge_after`). Changing one is an event in the
daemon's log.

## Handoff

**decided (owner, 2026-11-11)** Handoff between connections is seamless. When a connection crashes mid-task, a
compatible connection takes over under the run's next lease, even from another provider, and carries on from
where the work stood.

**proposed** A handoff moves a run's work from one lease to the run's next, on a new connection. It runs the same
way whatever the reason, except for whether the old connection can help:

| Kind | When |
|---|---|
| Takeover | The old connection cannot help. It failed: its process exited, its stream broke, it reported a provider error it cannot retry, or it was silent for longer than the stall timeout (longer while a command it started is still running). Or the builder stopped it and has started the work again. Or the daemon restarted. |
| Planned | The old connection is healthy but should not go on. Its context is past `retire_at_context` mid-task and compacting cannot bring it under, its task's effort changes and it no longer fits, or the builder disallows its harness or narrows the project's range below it. |

**proposed** A handoff runs in this order:

1. A planned handoff waits for the current turn to end, then gives the old connection one last turn, with a time
   limit, to bring its progress note up to date. The lease is in Handing off for
   that turn. If the turn fails or runs out of time, the handoff becomes a takeover. A connection whose context is
   past `retire_at_context` gets no last turn: it is retired as its agent's next turn is decided, and the new
   connection starts from the note as it stands and the transcript's tail.
2. The old lease is fenced off. It is marked Ended or Failed and its connection stopped, with the command it was
   running in the foreground. Each lease reaches the daemon's tools at its own address,
   `/runs/<run>/<generation>/mcp`, and the daemon admits calls only from the run's live generation
   (`run::admit`): a call from an older one is refused with "lease X is stale: the run's live lease is
   generation N", so a connection that is slow to die changes nothing.
3. The worktree is checkpointed as it stands.
4. The router finds a compatible harness, model and effort as for any start, skipping any that are cooling off,
   and skipping a harness and model whose connection already failed on this task. A connection a daemon restart
   ended does not count against its harness. If that skip leaves nothing compatible, it is dropped, so the limit
   of three failures below is what holds the attempts.
5. The run's next lease is granted (`RunEvent::LeaseGranted` with the next generation), and its connection
   starts from the start pack, which says why the last one stopped and what was in flight: a daemon tool call,
   which the daemon finishes and whose result is in the pack, or a command, whose outcome is unknown.
6. The handoff is an event. The new lease's grant names the lease it replaced and why (`LeaseStart::Handoff`),
   and the run's thread, which continues across both, marks the change.

Throughout, the agent keeps its sandbox and its task, and stays Working unless no compatible connection can be
found, in which case it waits for room. Inbox items stay unhandled until a turn on the new connection completes.
Its workers, messages, jobs and held actions belong to the agent, not to the lease, so they carry on untouched.

**decided (owner, 2026-12-01)** A connection failing never gives work up: nothing about the work failed. After
three failures in a row, with no turn completed between them, the agent is held and its task stays with it, in
progress. A real task (T-214) was reported failed after its connections failed to start three times, through no
fault of the work, and so this replaced the earlier rule that reported the task failed to its delegator.

**proposed** Connections are child processes of the daemon and do not outlive it. The log is the outbox for
dispatch (K4c): a lease's grant (`RunEvent::LeaseGranted`) is the intent, committed before its connection
starts, and two lease events are its receipts, `Launched { session }` once the process runs and `PromptAccepted`
once the harness took its first prompt. A daemon tool call commits `PromptAccepted` before it takes effect when
the lease's output has not yet done so (`run::accepting`), so a lease whose calls changed anything is never
rewound. When a project's loop starts after a restart, it ends every live lease by `run::at_restart` in one
commit, and if the log refuses that commit the project's loop stops:
- A lease with no `PromptAccepted` is rewound (`LeaseEvent::Rewound`, `EndReason::Rewound`): what it held waits
  in the inbox again, nothing counts it as a failure and nobody is told of one, and the next dispatch grants the
  run's next generation once, for the same reason. A rewound takeover's handoff is made again. A rewound carry or
  resume (`LeaseStart::Resumed { from }`) is granted again from `from`'s session, the one its `Launched` receipt
  recorded. The session's files are not copied, since their folder is not in the log, so a harness that cannot
  find them starts fresh, as after any failed resume.
- An accepted lease that was Running or Handing off is marked Failed, any other is Stopped, and every Working
  agent whose task is open is taken over as above, by its run's next lease. The takeover checkpoints the worktree
  unless it is unchanged since the run's last checkpoint (`RunRecord::checkpoint`).
- Nothing the old daemon started is still running: the connection, a command it ran in the background, a check,
  and the processes from `start_process`. An agent whose lease the restart ended is told so when it next starts:
  the takeover or wake text of its next lease (`pack::why`) says every process it had started stopped and none
  will report back. A lease that was Running, which a Claude Code turn still is while a background command runs,
  gives back what it held, so its agent is woken by that. An agent whose `start_process` processes a graceful
  shutdown or the next start's recovery ended is also given a `TurnFailed` item with `Failure::DaemonRestarted`
  and nothing to redo (`recover::told_of_the_restart`), which wakes it and ends its wait in the same commit, and
  none while one is still waiting in its inbox. The same item goes to an agent whose turn had work running in the
  background, or a `ScheduleWakeup` pending, when the daemon stopped (#6). The harness says so when it holds a turn open
  for it (`ConnectionOutput::BackgroundWork`), and the log keeps it as `LeaseEvent::BackgroundWork`, which marks the
  lease (`LeaseRecord::background`). The end of that turn, or the start of another, takes the mark away, and a turn
  that was interrupted keeps it. A turn that goes on after its work has ended is marked until it ends, so a restart in
  between tells its agent too; that turn is done again anyway. A lease takes the report in every live state, the last
  turn before a handoff included. One that failed or was stopped for another reason is not told of. An agent with
  nothing running sleeps through the restart. Older logs read as no such work. Tested by `x100-orch`'s `tests/waits.rs`
  and `x100d`'s `tests/background.rs`, whose log is the stored-log fixture.

A graceful shutdown ends its leases by the same rule. Rewinding applies only across a restart: a start that
fails while the daemon runs, accepted or not, counts toward the three failures below. The dispatch model
(`verify/dispatch.rs`) checks these rules through two crashes, with start failures before and after them. The
outbox covers run dispatch only. A lease that failed while the daemon ran, before its takeover was granted, is
not covered either: the takeover's handoff is kept in memory, so if the daemon dies then, the next start has no
takeover pack, though what the lease held and the agent's `TurnFailed` item survive. Merges
(`merging::underway`), checks and after-merge runs (`after_merge::Run::of`) keep their own recovery, and
`recover` ends what environment calls and processes were left and clears the scratch of checks and merges.

**As built (M9).**

- **Exactly once.** A daemon tool call is admitted before the daemon closes its desk on a lease. A call
  admitted before the close is carried out, and the lease's end is recorded only after its calls are answered.
  A call after the close is refused. So a call in flight when a connection dies takes effect once, and its result
  is in the next lease's start pack.
- **Order at a lease's end.** Close the desk, record the end, stop the process, checkpoint the worktree.
- **A thread written by its live lease only (K4c).** A connection writes its run thread only while its lease is
  the run's live one, checked under the lock the log commits under (`ThreadStore::upsert_from_live`). A write
  that finishes after a restart ended its lease leaves nothing under the dead generation.
- **A prompt accepted (K4c).** An adapter's confirmation of the turn's input accepts the prompt where there is
  one: Claude's stream-json echo of the user message, Codex app-server's completed `userMessage` item and
  Antigravity's `user_message_chunk` all arrive as `InputConfirmed`. Otherwise the turn's first work does: text,
  thinking, a tool call or result, a command, a file change, a permission request, a charge or a completed turn
  end (`ConnectionOutput::accepts_prompt`). The Claude terminal adapter has no confirmation, so its first output of
  the turn is the acceptance. The fake harness confirms each turn's input unless the turn's first step crashes,
  stalls or fails. `PromptAccepted` is committed once, by the connection on the first such output of its first
  turn or by the desk before the lease's first daemon tool call takes effect, whichever comes first. Every turn's
  first accepted output, or its first daemon tool call, commits `connection::prompt_accepted`: the receipt when
  the lease has none yet, and `TaskEvent::Started` for the task the turn acts for while it is Pending with the
  run's agent, in the same commit (see "Task" above).
- **Mid-task**, for a planned handoff, means a turn that ended with the task neither reported nor waited on. A
  connection that is unfit between tasks is retired, not handed off.
- **The builder stopping a warm connection** whose agent has an open task makes the agent's next lease, once
  the builder starts the work again, a takeover, not a wake.
- **The skip** of failed harnesses and models is kept in memory per task and does not survive a restart. An
  agent with no task, such as the project lead between the builder's requests, keeps one too, for its next lease
  between tasks, until one of its turns completes: without it, a project lead whose cheapest model failed was started on
  the same model again and stopped after three (T-011). A spent account and a blocked harness are not in the skip:
  the router already keeps them out, and they do not count toward the three.
- The builder has no action that replaces or stops one connection: work moves to a new lease only by a takeover
  or a planned handoff, and the builder stops work with `projects.stop`. Every method in the protocol is served.
- **Who hears of a failure (T-210).** Every failure reaches someone who can act on it, with the daemon's own
  words, cleared of credential values:
  - *A turn that failed after its connection started* (a crash, a broken stream, a stall, an error): the agent is
    told in the same append as the lease's `Failed`, with `InboxItem::TurnFailed { task, failure, redoing }`.
    `redoing` lists what the failed turn held, which waits for its next turn again, so the next turn says what it
    redoes and that the failed one may have done part of it. A planned handoff's last turn holds nothing and is
    not told; the takeover says it.
  - *A connection that never took its prompt* (its worktree could not be made ready, its sandbox could not be
    placed, its harness is not registered or would not start, or its process failed before the provider accepted
    its first prompt): the agent cannot mend that, so the delegator of its task is told at once, with
    `InboxItem::CouldNotStart { agent, task, failure }`, on the first such failure since a turn of the agent's
    completed. Whether the prompt was accepted is the lease's `PromptAccepted` receipt in the log. The delegator
    may wait, comment, or tell its own delegator. The builder's own task has no inbox to go to; the list below
    shows it once the agent is held.
- **Hold.** After three failures in a row (`run::holds`, which the Stuck view reads too) the agent is held: no lease
  is granted for it, its task stays with it, and the builder's list shows it as "Stuck: connections failed", with the
  count, the task and the last failure. It is tried again when something new reaches it (word of its own turn failing
  is not new, or each failure would start the next connection), or when its retry job (`ProjectRoutine::RetryHeld`)
  fires: the daemon's cool-off after the first hold, twice as long each hold after, up to an hour, so a fault that
  mends by itself or that someone mends (WSL interop, a full disk, a broken worktree) does not leave the work
  stopped. Something new calls the job off. A held agent tried again is held again on its next failure, until a turn
  of its completes. The hold and its backoff are kept in memory: after a restart the agent is tried again at once.
- **A prompt too long (T-226).** A model that refuses the prompt as longer than its context window fails as
  `Failure::PromptTooLong`. Its words are Claude Code's "Prompt is too long", Codex's `contextWindowExceeded`
  ("Codex ran out of room in the model's context window") and Gemini's "The input token count (N) exceeds the
  maximum number of tokens allowed (M)" (`x100_harness::is_prompt_too_long`, checked before any provider
  classification).
  - It holds no usage window and cools nothing off. It counts toward the three failures, and its pair is skipped.
  - The loop keeps the refused model's window and how much of the prompt x100 can shorten (`connection::TooLong`):
    the start pack's volatile half and the turns' input. A model with a larger window comes before every other
    order for the next lease (`Need::wider_than`).
  - A connection whose window is no larger gets at most half of each of those parts, so the same model never gets
    the same prompt again. The system half (guide, name, rules) is the same for every connection.
  - It ends when a turn of the agent's completes. After the third refusal, the agent is held as for any failure.
- **A turn's input is bounded.** A turn's inbox items take at most a quarter of the model's window and at
  most 60,000 characters on any window (`pack::turn_input_within`). They are given in order while they fit, always the first, which is cut if it alone
  is over. The rest stay unhandled in the inbox for the next turn, and the turn says how many wait. A backlog
  given at once had made every connection's prompt too long for its model.
- **Releasing a hold.** `harnesses.release_window`, the builder's alone, ends a usage window's hold that x100
  set wrongly. It appends `WindowReset` as the builder, which leaves the window empty with no reset and no
  limit, as the scheduled reset does, and answers with what the window held and the words it was held on. The
  next report of the account's usage is news and gives the real reading back. A window that holds no work back
  is refused. No agent tool reaches it. The app's needs list does not offer it yet; the terminal's
  `x100 release-window` and the builder's MCP tool `release_window` do.

## Delegation, the inbox and waiting

**decided (owner, 2026-11-11)** Agents act through delegation as well as on a schedule. Work delegated to an
agent makes it act, and the agent that delegated it can wait for the result.

**decided; changed by the owner's plan of record, 2026-12-05, sections 15, 15.1 and 19** Delegation goes down the lineage of
runs: the builder to the project lead, and any agent to a fresh agent that `delegate` mints for the task, with
the name the delegator gives it (`delegate { name, task, effort }`), or to the agent of one of its own finished
child runs (`delegate { reuse, task, effort }`, below). The child's run is opened in the same commit
as the task event, with the delegator's run as its parent (`Run.parent`), and the reply names the run. A report
goes back to whoever delegated the task (rule 8 in `PRODUCT.md`). An agent asks a related agent for help by
message, not by delegation (rule 9). Before the plan of record, delegation went from the project lead to its leads
and from a lead or a worker to its own named workers, kept in a team tree.

**decided (owner, 2026-11-14; changed by the owner's plan of record, 2026-12-05, section 15)** The project lead always delegates
the work: it plans, routes, delegates and verifies, and the agents it delegates to do the work or delegate it on.
There is no manager or worker distinction below the project lead: any agent may delegate. The owner's word for
the agents that do the work is "builders"; x100 keeps "builder" for the person, so the documents and prompts say
"agents".

**decided (owner, 2026-11-14; changed by the owner's plan of record, 2026-12-05, sections 15 and 19)** The project lead does not
execute the work itself. In the owner's words: "lets have the CEO always focus on executive work and push him to
delegate out to at least one lead - e.g. Tech (for a web app/tech project), Marketing, Data (for a data analysis
project), etc so that the CEO can focus on task curation and interfacing with the user". So the project lead
curates the tasks and talks to the builder, and the agents it delegates to run the work. With no team, the
project lead delegates to a fresh agent it names for the work's area, such as Tech, and that agent may delegate
on; nothing requires a lead between them, and there is no team to form. The project lead still answers the
builder's questions itself, and it may read the code, run it and use its own harness to look into something it
has to decide; in the owner's words, "he manages tasks but does not execute on them".

**Changed by the owner, 2026-12-26 (#202):** "Let's also relax the constraint that the lead doesn't land code". The
project lead still delegates what is worth an agent, and now writes what several parts share, small fixes and the
joints between parts itself. Its changes reach main only through `land`, described below.

The daemon enforces it, and the prompts explain it. Every `delegate` without `reuse` mints a fresh agent; one
named `Lead` is refused, since the project lead alone has that name. A scheduled job's `delegate` mints a fresh
agent each time it fires, and one that names `reuse` takes it like `delegate` (the plan of record's K5 note:
`schedule`'s delegate "takes `reuse` like `delegate`; nothing else about jobs changes"; no implicit queue, section
15.1 point 2). So it is refused when scheduled if the run can never be reused, and when it fires it reuses the
run if `delegate` would; otherwise nothing is delegated and the scheduler's inbox says why, with the same `busy`
reason. A scheduled `delegate` is held to the two bounds below when it is scheduled, against the scheduler's
run, and again when it fires, against the run it will be parented on, since the tree may have grown; a firing
past either delegates nothing and tells the scheduler the same way.

**decided (owner's plan of record, 2026-12-05, sections 15 and 15.1; the Sonnet check's changes 6 and 7, adopted
by the owner, 2026-12-08), except where a point says proposed. Built in K5b2.** Reuse, discovery and admission:

- **Reuse.** `delegate { reuse: <run> }` gives the new task to the agent of `<run>` in a new run with
  `continues: Some(<run>)` and `Assignment.reuse` naming it. `ProjectState::reuse_refused` decides, and is the
  one rule `delegate`, `schedule`, a fired job and `runs.list` use: the run is a Work run (a Review run is never
  reused), its parent is a run of the caller's agent (so a delegator that was itself reused keeps its children),
  its agent is not retired, and its agent works one assignment at a time: it has no run open on a task, no task open
  or waiting for it, no connection working and no open child run. A run on no task does not count: one opens when an
  agent whose task was cancelled is told so, and it never closes while the agent lives.
  Otherwise the call is refused `busy`, with the reason and that a fresh delegation works; nothing is queued.
- **Resume.** The reused run's first lease resumes the earlier provider session when x100 still holds it and the
  router's choice keeps its harness, model and machine; the router prefers that choice for a reuse
  (`Need.resumes`). Otherwise the lease starts `LeaseStart::Continued { from, why }`, and `why`
  (`NotResumed`) says whether there was no session, the harness cannot resume, or the grant ran elsewhere.
- **Discovery.** `thread { kind: subagent }` naming a run thread of the caller's agent (`self` or its id) lists
  the child runs of every run of that agent, newest first, beside native subagents: the run, the agent's name,
  the task and its state, the outcome, the model, the last activity, the context size, whether the session is
  live, resumable or gone (`SessionState`; resumable means inside its warm window now and not continued by a
  newer run), and why a reuse would be refused.
- **Code Mode.** `Settings::code_mode` (off; a project stored before it reads off) is read when a connection is
  built, as `ConnectionSpec::code_mode`, so a running connection keeps what it started with and every start and
  resume of a new one applies the same value. The Claude terminal harness then sets
  `CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1` and writes `codeModeCaveatsAcceptedV1` and
  `codeModeAutoModeCaveatAcceptedV1` into the connection's home, so the consent screen never shows. Without the
  keys Claude Code asks once and restarts itself in the same terminal, as a child of the process the harness
  started, which stays alive; the harness does not treat that as an end. In Code Mode the model's call is a
  `REPL` tool call whose input is `{code}`, and each call the script makes is a `PreToolUse` and `PostToolUse`
  pair nested inside the REPL's, with a tool use id `repl_<uuid>`; the session file gets an `assistant` row for
  each, with model `<synthetic>`, zero usage, a uuid for message id and `isVirtual`, and its result row has no
  content. The harness shows the hooks' calls and results as ordinary rows, charges only rows that are not
  synthetic (one charge per real request), shows a `repl_` call without waiting for the session file to name it,
  and shows a `REPL` result as what the script returned (`tool_response.result`, with its stdout and stderr), not
  the code or "(dispatched #N)". A script's text is bounded as a tool result is. `searchTools` fires no hook and so
  shows nothing.
- **Bounds.** Two project settings: `max_delegation_depth` (4) is how many Work runs below the project lead a
  child may be, and `max_open_children` (32) is how many open Work child runs with work in flight one run may have (a task held pending, in progress, in review or sent back; a child whose tasks are all done or cancelled does not count). A `delegate`, a
  `schedule` of one, and a fired one past either are refused naming the setting and its value
  (`ProjectState::over_bounds`). Review runs count toward neither.

**proposed (K5b2 and its repair, 2026-12-09)** Choices the plan of record and the owner's answers do not state,
built this way until the owner decides:

- A `name` with `reuse` is refused: the agent keeps its name.
- A run whose latest lease failed cannot be reused.
- A run that was already continued cannot be reused; the refusal names the newest run of the chain to reuse
  instead ("run X cannot be reused, since it was continued by run Y; reuse run Y").
- The two bounds are set by the builder only, each to 1 or more.
- `thread { kind: subagent }` on a run thread of another agent lists no child runs, and the rest of the query
  answers as usual.
- Resuming a real Claude Code or Codex session from a new worktree, after the sweep destroyed the slot's files,
  is untested; the sweep drops a resumable session whose files are gone, so such a reuse starts `Continued`.

Any agent can `message` the agent of its parent run, or any agent whose run is under its own in the run
lineage, so the project lead can reach every agent; a message hands over no task. This is the rule inside one
project. An agent of another project is reached by its id, see
[Agents of other projects](#agents-of-other-projects).

**proposed (2026-12-25, issue 140)** An agent answers a message from above. When it goes idle and has neither messaged
the sender nor reported since the sender's last message, x100 sends the sender the last text the agent wrote, as a
reply from it (`turns::answered_from_above`), or says that it wrote nothing. The sender may be waiting for just that,
and an agent with no task has nothing to report on. A message that says it needs no reply gets none.

**decided (owner, 2026-12-14)** Agents are not told about turns: "turns are not necessary for agents to know
about". Their guide, start packs, inbox items, tool descriptions, answers and refusals, and the skills x100 ships
say what to do instead: stop here, before you stop, you are woken when something reaches your inbox. x100's own
code, events, Log and settings keep their turns, and so does what it tells the builder.
`pack::words_tests` reads every such text, the sentences in the source of `x100-orch` included, and fails on a
`turn` or a `post` tool. **proposed (PO1)** It reads the sources of `x100-orch`, `x100-gate` and `x100-core`
but the files it lists, which speak only to the builder, the Log, a decision model or x100's own code.

**decided (owner, 2026-11-14)** Git enforces it, and the prompts only explain it. The reason is what x100 can
restrict for each harness. A terminal harness brings its own tools: Claude Code and Codex both write files
through their edit tools and through any shell command, so a list of tools or a permission hook cannot stop
a write. A read-only worktree in the sandbox would stop it, but then the project lead could not run tests, a build
or a dev server to check work. An overlay that throws writes away is not in the bubblewrap 0.6.1 that
Ubuntu 22.04 ships under WSL, and the Docker backend would need one of its own. A rule kept in the sandbox
would also be gone on a daemon with `run_without_sandbox` on. Git covers every harness and both sandbox
backends:

- The project lead keeps one slot, `(AgentId, None)`, and its own worktree on `x100/<agent>`, which takes main in at
  each turn. Only a task's branch lands on main, so what it changes there stays off main until it calls `land`.
  **Decided by the owner, 2026-12-26 (#202):** the project lead may land code. This replaces the rule of 2026-12-01
  that nothing it writes ever lands.
- **`land { title, summary, paths, task?, parent? }`** (`tools/land.rs`, `branches::land_own`), offered to the project
  lead alone:
  - x100 commits `paths` on the lead's branch, and takes main in. A conflict, or nothing that main does not have,
    refuses the call before any task is opened. `paths` is asked for since the lead leaves pictures and trial files in
    its worktree. What it committed there itself lands too.
  - It opens a task under the builder's task, delegated by the lead to itself, points the branch `x100/<agent>-<task>`
    at the commit, and reports the task. From there it goes the way of any report: the project's check, a Review run
    first where every part is reviewed, the gate, the builder's review of merges, and one squash commit.
  - After the landing the lead's branch takes main in, so the next landing holds only what is new. The lead hears of a
    landing in the reply, and in its inbox if it waited for a check or for the builder.
  - A landing that fails is the lead's again, and `land` with its `task` reports it once more. A builder's task with a
    landing under it counts as built in parts, so the finished whole still gets its review.
  - The lead keeps its worktree rather than get one per task: its connection and its sandbox are bound to that folder.
  - Tests: `x100-orch/tests/lead_lands.rs`.
- **Decided by the owner, 2026-12-01**, with landings on main: the settled ref
  (`refs/x100/settled/<agent>`) that once said where the daemon left the project lead's branch, and the refusal of a
  report while the project lead's worktree held changes of its own, went with the project lead's branch as a place work
  passed through.
- A sandbox shows the project's git directory read-only, and what its git writes goes to a private store of
  its worktree's (see [What a sandbox shows of the repository](#what-a-sandbox-shows-of-the-repository)), so a
  sandbox can move only its own worktree's branch.

So nothing the project lead writes reaches the project unless it lands it, and it can read, run and start what
it checks. The rule holds against an agent that writes files or commits them, and since 2026-11-28 against
one that moves another agent's branch: a sandbox can move only its own worktree's branch. With
`run_without_sandbox` on a project lead could still put a commit on a worker's branch. What git does not enforce at all is that the work is split well:
how many agents the project lead and the agents under it delegate to is up to their models, guided by their
prompts.
The guide and the project lead's section of it, the descriptions of `delegate`, `review` and `report`, and the start pack's line
on the working directory say the same, so a model seldom meets a refusal.

**proposed** `delegate` mints a fresh agent with the name it is given and gives it the task. A follow-up for an
agent that finished goes to it with `delegate { reuse }` when its run's context is relevant; an agent still at
work takes no second task, so that follow-up goes to a fresh agent or waits until the agent is done. When a task the delegator holds is one worker's whole job and has no tasks under it,
the delegator hands that task on with `task: { held }` instead of opening a single task under it only to give
it out. The worker's report goes to a Review run as any other; once accepted and merged, the task is
back with the delegator, which reports it in turn, so a report still goes up one level at a time. The assignee
owns the task until it reports. A Review run then accepts the report, sends the task back or discards it, and the
delegator hears the verdict (see [Review runs](#review-runs)). There is no cap on internal send-back rounds. Meanwhile
the delegator carries on with other work, or waits for the verdict.

### Review runs

**decided (plan of record, K5d)** A report no longer goes to the delegator to review. In the commit where a task
enters `InReview(Requested)` from a report on a task an agent delegated, the daemon mints a fresh agent named
"Review of T-012", opens a `RunPurpose::Review` run for it with the task bound and the delegator's run as its parent,
and delivers the `Report` item to that agent (`x100-orch` `tools/work.rs` `review_opened`). The Review run's verdict
(`accept`, `send_back` or `discard`) is final, and the delegator can no longer review: `review` is offered only to a
Review run, and only for its own task (`tools/catalogue.rs` `Tool::listed`, `tools/mod.rs` `reviews_only`).

- **When the delegator hears it.** **decided (the Sonnet check's change 12, adopted by the owner, 2026-12-08)** The
  delegator gets `InboxItem::Reviewed { task, run, verdict, by }`, which names the Review run and who gave the
  verdict (**proposed** `by`: the Review run's agent, or the builder when it decided a task whose Review run could
  not see the work). On
  `accept` it comes after the merge, in the commit that records `Merged` (`tools::merged`). On `send_back` or
  `discard` it comes at once, in the verdict's own commit. Its text is read from the item, so a later report on the
  task does not change what it says. **proposed (K5d)** A merge that fails sends the task back to its author with no
  `Reviewed`, and the next report opens a new Review run.
- **What agents review.** **decided (owner, 2026-12-22, #94)** `Settings::review.agents` (`AgentsReview`, set with
  `SettingChange::AgentsReview`, MCP `{"agents_review": "finished_work"}`) is `FinishedWork` in
  a new project (**decided (owner, 2026-12-24, #132)**, `x100d/src/defaults.rs`), stored with the project when it is
  made. Settings stored without a choice read as `EveryPart`, so a project from before keeps it. With `FinishedWork`:
  - A completed report on a task whose top task is the builder's (`ProjectState::lands_without_a_review_of_its_own`) is
    accepted by the daemon in the commit that records it, as the lead's own report on a builder's task is, and lands
    through the project's check and the builder's review before merge as any accepted work does. The delegator gets
    `InboxItem::Landed { task }` with the merge. A merge that fails sends the task back as before.
  - A failed report, and a task under no task of the builder's, still get a Review run.
  - **decided (owner, 2026-12-27, #202)** The work is delivered first and reviewed after. The report on the builder's
    task is accepted as it arrives, also when an agent the whole was handed to gives it. In the commit that makes the
    task Done, x100 opens a task under it with `Opening::ReviewOf { task, given }` (`tools::work::review_after`,
    `ProjectState::wants_review_after`). It is the builder's, held by the lead, carries the delivered task's ask, report
    and coverage, and waits for its one review from the start. `TaskRecord::reviews` names the delivered task. There is
    one such task for each delivered one, also after one part, and none for a task that only the lead's words answered.
    Why a task of its own and not a review of a Done task: who may review, when a Review run ends, the watchdog and the
    builder's answer to a reviewer that cannot see the work all hang on a task that waits for its review.
  - The review's guide says it is the only one and asks for an attempt to break the work (`pack/guide.rs` `ONLY_REVIEW`,
    `BREAK`). Faults send the review's task back to the lead with one list. The report after it is accepted as it
    arrives and reaches the builder, so the lead is told to have each fault repeated before and after its repair, and to
    name what is left. A review that finds nothing puts one line of x100's in the chat and wakes nobody; one that
    the builder ended says nothing, since no agent gave a verdict. The copy of the
    delivered report that the review reads never shows in the chat (`ProjectState::is_held_back`).
  - A fix the lead lands while the review runs goes under the review's task (`tools::land::parent_of_landing`), so it
    is part of the same delivery and opens no second review. When the builder has written to the lead since the
    delivery, the fix may be new work: the lead then names the review or the delivered task as `parent`, or raises a
    task of its own, which gets its own review. The running review is not told of the fix. If it finds nothing,
    x100's line in the chat names the fix.
  - The reflection after accepted work starts once the review's task is done, not at the delivery, and is about the
    delivered task.
  - The review opens only once the delivered work is on main, in the commit that records its landing (`tools::merged`).
    A landing that waits for a check or the builder, or fails, opens none. A final review that was under way before an
    upgrade or a change of the setting ends the old way: a task whose completed report had a Review run gets no second
    one after it. The review after a delivery stays the only one if the setting changes meanwhile.
  - The reviewer may read the delivered task beside its own (`tools::reviews_only`), whose discussion and evidence it
    is told of. The builder may cancel the review: the delivered task stays Done.
  - Agents are told the rule in force: `pack/guide.rs` takes the setting for the lead's, the worker's and the
    reviewer's guide. Switching back from `FinishedWork` to `EveryPart` while a task is in flight leaves a single
    already-landed part without a final review unless a second part lands, because `EveryPart` asks for two parts
    before a final review.
- **Who reviews.** The fold refuses a Review run whose agent is the task's assignee or delegator at any step of its
  chain, or whose task is not waiting for review (`Corrupt::NotAReviewer`, `run::may_review`). The model in
  `x100-core/src/verify/takeover.rs` checks "a task is reviewed only by a Review run whose agent is not its author's",
  "a send back continues the author's same run", "a Review run closes with its verdict" and "at most one open Work run
  per task".
- **Model tier.** The Review run takes the delegator's model tier (`x100-router` `choose.rs`, the parent tier rather
  than the child tier), and its effort is the task's assignment effort. **proposed (K5d)** for the effort. A Review
  run ranks as in flight (`x100-router` `rank.rs`): an allowance window that holds new work back never holds it,
  since its verdict is what unblocks its delegator, so it starts up to the window's end as a begun task does.
- **Rounds.** A send back continues the author's same Work run. Each report opens its own Review run with a new agent,
  so a second report gets a second, independent reviewer. The Review run closes as soon as its task leaves
  `InReview(Requested)` (`run::run_over`). Its agent, whose runs are all reviews, retires in the commit that ends
  its turn, with its lease (`turns::close`), never later through a watchdog wake, so the delegator's next turn
  does not race the reviewer's retirement. **proposed (K5d)** for the retirement.
- **A turn with no verdict.** **proposed (K5d)** A Review run's turn that ends with its report still in review is a
  turn without progress (`turns::unfinished` returns the bound task): it is nudged with a review's own words, which
  ask for a verdict and say what happens next. When `turns_without_progress` turns in a row end that way, its run
  and lease close, its agent retires, and a fresh Review run with a new agent gets the same report in the same
  commit (`turns::review_replaced`, `tools::review_opened`); the new one's start pack says a run before it closed
  with no verdict. This happens once per report: a second silent run stays open, and after `stuck_review_after`
  the watchdog tells the delegator, which can cancel the task and cannot review it.
- **Work it cannot see.** **decided (owner, 2026-12-10: "Reviewer raises it to you")** A Review run that cannot see
  the work tells the builder directly, as a card in the lead thread, without a verdict; the builder has it look
  again or reviews the task itself.
  **proposed** for all that follows. The Review run says it with `cannot_see { task, what }`, offered only to
  Review runs and only for its own task, rather than with a form of `review`, so that `review` is a verdict every
  time, final and with a required `verdict`, and the catalogue offers and describes the blocker on its own. It
  writes one event, `RunEvent::CannotSee { what }` on the Review run (`RunRecord::cannot_see`), and the tool ends
  the turn; the fold refuses a second one while the first waits, and the tool answers it with `raised: false`.
  The task stays In review. The builder gets one item, `Stuck::CannotSee { task, run, what }` under the reviewer's
  agent, and the lead thread one card, `ItemBody::CannotSee { task, run, what }`, which the task thread also holds.
  While the run holds it, `turns::unfinished` returns nothing for the run, so it is not nudged or replaced, the
  watchdog leaves its task out of `StuckWork::Review`, and `review` from the run is refused. `turns::close` ends
  the turn's lease with `RetireReason::WaitsOnTheBuilder`, which keeps the session for the next lease, and the
  agent stays, since its run is open. The builder answers with one call. `tasks.look_again { task, note }` (MCP
  `look_again`) delivers `InboxItem::LookAgain { task, note }` to the same Review run; the delivery, by the
  builder and naming the run's own task, clears the run's `cannot_see` in the fold, so the item leaves by a fact
  of the log, and a new lease opens on the same run, whose next turn goes on to its verdict. `tasks.review` (MCP
  `review_report`) has the builder decide the task, as for its own tasks, which closes the run. In that commit
  the Review run's agent retires, as K5d has a reviewer retire with the commit that ends its run, never later
  through a watchdog wake; if its turn is still running, `turns::close` retires it when the turn ends. On the
  builder's accept the delegator hears `Reviewed` after the merge, and on its cancel at once, with the same
  consequences as any discard (`tools::curate::nothing_lands`: the task goes back to the agent it was handed from,
  and the assignee's active branches are discarded). `InboxItem::Reviewed` carries `by`, so the delegator reads
  that the builder decided it, not the Review run.
- **What it sees.** The Review run's checkout is a worktree on a branch of its own at the reported commit, or main
  when the report records none (`branches::ready_review`), so a sandbox sets up its git as for a task's worktree;
  nothing it writes is merged, and the sweep removes the worktree once the run closes. Its tools are `review`, `cannot_see`, `thread`, `task`, `read_merge_request`, `read_file`, `comment`, `load_skill`,
  `start_process`, `stop_process`, `record_evidence`, `environments`, `env_http` and `request_access`. `task` `read`,
  `read_merge_request`, `record_evidence`, `cannot_see` and `comment` must name its own task; `task` `search` is allowed but changes to
  tasks are refused. The schema still lists every `task` op, and the restriction holds at call time. **proposed
  (K5d)** Thread scope is the Review purpose's isolation: no parent, no lead thread, no run outside its lineage.
- **Its guide.** The system prompt names the review role and its limits. The full review guide,
  including hard inputs and verdict rules, is available through `x100:workflow`.
- **The builder's tasks.** A task delegated by the builder is the builder's to decide (`tasks.review`), and so is a
  task whose Review run told the builder it cannot see the work, while it waits. The lead's completed report on one
  is accepted as it arrives, unless the work was built in parts.
- **The final review.** **proposed (2026-12-20)** When the work below the builder's task was done in two or more
  parts, at any depth, the lead's completed report on it opens a Review run for the whole
  (`ProjectState::wants_final_review`), and the task stays In review until its verdict. The run's start pack says it
  is the final review and quotes what the builder wrote. Everything worth fixing goes back in one note. Why: in the
  SVG editor benchmark every part was reviewed and nobody independent used the whole, so faults that any user would
  meet were reported as done.
  - The review has two halves, and x100 gives them one at a time (`pack/guide.rs` `final_review`). The start pack
    asks only for looking: open the pictures of each state one at a time, and put what is in each in one `comment` on
    the task. The answer to that comment asks the reviewer to use the product, repeat each fault before counting it,
    and give its verdict. `review` is refused until the comment is in (`ProjectState::owes_a_look`, read from the
    task's thread). Why: a reviewer asked for both at once opened its pictures several at a time and missed faults
    that the same model named when looking was all it was asked to do. Asking it to give the looking to a subagent did
    not help: it opened five pictures, described none and accepted.
  - On the first review any fault that happened again sends the work back, small ones too. After a
    repair only something that breaks the ask does. Why: a reviewer told to judge what a person would plainly notice repeated
    four visible faults, called them small and accepted.
  - The lead reports as soon as every part has landed and the whole starts. **proposed (2026-12-25, #183)** Where such
    a review follows, its guide tells it not to go over the work again first, and to give what it knows is missing as
    not met (`pack/guide.rs` `LEAD_COVERAGE`). Since 2026-12-26 (#202) it uses each main thing once and fixes what it
    finds itself, and starts no agent for a fix. Why: it was also told to check each
    requirement itself, as every agent is, and in one measured build it opened twelve fix tasks in 87 minutes before
    its report, which moved neither score by more than a point.
  - **proposed (2026-12-26, #202)** An agent reports the first version that does all its task asks and tunes nothing
    beyond it. The lead says in each ask what is good enough, and has an agent that is long at work alone report what
    works (`pack/guide.rs` `PACE`, `LEAD_PACE`). Why: the builder waits for the slowest part, and in one measured build
    that part worked long before its agent stopped tuning it.
  - **proposed (2026-12-27, #202)** While an agent works on a fix it repeats only the check that shows it, and runs the
    full set once, at the end. Why: in the next build one fix took 52 minutes, five runs of a whole table of cases.
  - Both rules are in the short brief too. An agent reads the guide only when it asks for it, and one of the five
    building agents of that build did.
  - The lead hears the verdict as `Reviewed`, on `accept` after the merge. On `send_back` it gets its task again with
    the note, and delegates the repairs. `discard` is refused: only the builder drops its own ask. The reviewer's
    comments do not wake the lead, so it acts on the verdict and not on half of it.
  - **decided (owner, 2026-12-25, #172)** The reviewer aims at the tier of the model the lead last ran on, as the review
    of a delegated task aims at its delegator's. The builder's task has no agent that delegated it, so without this the
    review of the whole went to the cheapest model allowed.
  - The report is kept from the builder's chat until the task is done (`ProjectState::is_held_back`), since it says
    the work is done before anyone independent agrees. A report that was sent back stays hidden.
  - The reviewer's checkout is the reported commit with main merged in, so it holds every part that landed.
  - At most two builder-bound reports on a task get a final review (reports by an earlier handed-on assignee do not
    count toward the limit). A report after the second is accepted as it arrives, so a disagreement cannot hold the
    work back for ever.
  - Posting the first-half comment counts as progress and resets the reviewer's silent-turn count, so a reviewer that
    stops after its first half is nudged for the second half instead of being replaced as silent.
  - A run that keeps stopping with no verdict is replaced once, as for any report. When no further review is left,
    `turns::close` writes `RunEvent::CannotSee` for it, so the builder gets the usual card and decides. A final
    reviewer that stays busy past `stuck_review_after` without giving a verdict (measured from the latest of when its
    live connection began a turn, its last comment, the builder's `look_again`, or the project's last resume, leaving
    out reviewers with no live turn such as those waiting for room or a usage reset) is also noticed by the watchdog,
    which writes `RunEvent::CannotSee` so the builder gets the card and can inspect or decide.
  - The builder can decide at any time with `tasks.review`, which closes the run and stops the reviewer.

**decided (owner, 2026-12-01)** Accepting a task lands the assignee's branch for it on main as one squash
commit: see [Landing on main](#landing-on-main). The landing is an action the gate can hold. If it conflicts, the
task goes back to the assignee with the conflict stated. The landing is made ready off to the side and landed as
made, and the project's review setting says which landings the gate holds: see [Review before
merge](#review-before-merge). A task's branch starts from main, and takes main in whenever the task reaches its
agent again.

**decided (owner, 2026-12-03)** The daemon prepares the project's code directory and records its
name and project lead during `projects.create`. A local folder stays in place. New and cloned folders
are claimed by creating a directory beneath the projects root. Concurrent claims take distinct
names. GitHub and GitLab clones use the connected local CLI. The daemon discards authentication
status output and leaves cloning to the CLI.

**decided (owner, 2026-11-17)** A builder's message opens no task by itself. The project lead decides, for each one,
whether it is answered in the chat, joins work under way, or opens new work; only new work makes a task.

**decided (owner, 2026-11-28)** The reminders and the notice stay; a message that asks nothing ("No reply
needed") never counts as unanswered; at the limit the daemon only tells the builder, and never opens a task.
**proposed (the coordinator's default of 2026-11-17, as built)** A builder's message cannot be
dropped. It is handled once the project lead, after a turn has given it the message, replies in the chat (words it
writes once it has read it, or a question it asks), reports on the builder's work, or opens work: raises a task or delegates
one. A project lead that holds a task has taken the message into that
work, whose report answers it, unless the turn ends in a `wait`: a progress note and a `wait` are no answer, so a turn
that waits with a message unhandled counts as unanswered whatever work the lead holds. A builder's answer to a card is a
message like any other. When a turn of the project lead's that was given builder messages ends with any of them
not handled and no task held, the daemon puts an `Unanswered` item in its inbox, which names the messages and
counts the turns, and wakes it with words that say what handles them. The count rides on the item, as a task's
nudge does, and has the same limit: when the turns without progress reach it, the chat shows the builder a
notice from the daemon that the project lead ended its turns without answering, and nothing more is sent. The fold
keeps, on each builder's message, whether the project lead has read it and handled it since (`MessageRecord.answer`,
derived, never stored). A message that says it needs no reply ("No reply needed", "no need to reply", "no answer
needed" and the like, read without regard to case or line breaks, `x100_core::message::asks_nothing`) is handled
by being read. Only messages the ending turn was given are judged, so a message in a log an earlier
build wrote is never brought up, and one that arrives during a turn waits for the turn it is given to: an
answer the project lead gave before reading it does not count.

**proposed** The builder delegates to the project lead. The builder's tasks are the ones the project lead holds with the builder
as delegator: each piece of new work the project lead raises at the top of the
tree, Pending with it at once and started by its next accepted prompt that acts for it; a follow-up raised under
finished work, the same way; a task the builder creates for it; and Reflect now's reflection task. Between them the project lead may hold none. The builder has no review step. A task the
builder delegated is accepted when the project lead reports it, the report appears in the chat, and the project lead's branch is
merged into the project's main branch, which the gate can hold.

**proposed** Everything that can make an agent act reaches it through its **inbox**: a task delegated to it, a
message, a report on a task it delegated, a reply from the builder, a decision on one of its held actions, a job
firing. An agent with unhandled items and no running connection gets one. Items are given to a lease between turns,
never mid-turn. An item counts as handled only when the turn it was given in completes, so if the connection fails
first, the item goes to the next lease.

**proposed** (2026-11-20) A turn is given its items in the order they arrived in the log, and so is the turn
that takes over from a lease that ended. The fold records where in the log each item was delivered, and the
orchestrator reads the order from the state it decides on. Before this it kept the order in a map of its own,
filled as it read the log, which could be behind the state: an item it had not read yet went first, so a project lead
given a builder's task and a reflection together could take up the reflection as if it were that task.

**decided (the owner, 2026-12-01)** An agent waits on its inbox. `wait` says "my part is done for now": it
takes the agent's progress note and an optional deadline, and names nothing it waits for. Anything that reaches
the inbox ends the wait and wakes the agent: a report on any task it delegated, a reply or any other message, a
comment, the decision on a held action, a job that wakes it, the end of a merge it accepted (as the decision,
the finished call or the merge that did not land), and anything else. Each of those reaches the inbox by itself,
so a wait on one of them would only have hidden the others: the owner saw a project lead wait on one task while news
of its other work and the builder's messages came in. Every client words a wait as "Waiting on inbox", with its
deadline. An agent holds one wait at a time: a `wait` while it waits resumes that wait, and a `wait` while
something waits in its inbox opens none, since there is nothing to wait for, and what is there comes at once.
`Wait::ended_by` is the one rule, and `settle` applies it to every append, so the wait ends in the append that
delivers. A wait with no deadline gets the default one, which is a setting. The deadline is a job. When it
fires, the agent is woken and told the wait ran out (`InboxItem::WaitEnded`); a wait that something ended needs
no item of its own.

**decided (the owner, 2026-12-03)** Gating and sandboxing stay for anything with an effect outside x100's own
records: the network, credentials, the shared repository, production and the builder's files. Inside x100's own
bookkeeping (tasks, threads, waits, processes an agent started, notes, evidence) the tools stay out of an agent's way.
In the owner's words, "keep gating and sandboxing for outside effects but open up x100 bookkeeping". Five rules
follow, each with its limit:

- Reads are open to anything the agent may see. A read grants nothing: what an agent may see is decided by who it
  is in the tree, not by what it asks for, and a refusal says the same of a subject that is not there and of one
  the agent may not see.
- Repeating what is already done succeeds and does nothing twice. A retry is defined by the operation and its review
  round: an identical `report` of a task already reported (the same operation and every argument the log recorded: outcome,
  summary, coverage, evidence and the reason for none) returns what was recorded, with no second merge,
  notification or attachment; to add to a task already reported, the agent uses `comment`. A task sent back is the
  assignee's again, so its next report is a new round, and a failed builder task the project lead resumes takes a fresh one.
  `stop_process` on a name the caller has no process under succeeds and says so, and never says whose any other is.
- A call in the wrong state explains what will happen instead of refusing, and records nothing: `review` from a Review
  run whose task is no longer waiting for review says where it stands and records nothing;
  a `task` `update` note on a task that is reported or done becomes the caller's comment through the ordinary comment
  path. State changes still follow the state machine.
- Inputs are normalized and ambiguity is explicit. A spec link names one heading of one file; one the caller's
  branch and main both lack is refused with the file's nearest headings. With specs on, a task the project lead
  raises at the top of the tree needs its link at the raise once the project has a spec file; a task the builder
  creates needs none. `delegate` infers its `parent` only when the caller holds exactly one task,
  and otherwise lists them.
- A delegator has authority over its own subtree to watch and to talk, not to decide. Any ancestor of a task in the
  tree may `wait` on it with `observe`, read it and `comment` on it; a task in a sibling branch is refused. Review
  stays with the direct reviewer of each handoff (the outer one when a task is handed down whole), nobody reviews
  their own work, and nobody takes over a task someone holds. Reassignment, if ever needed, is a separate
  transition with one active holder, a recorded reason and an independent reviewer; it is not built.

`wait` still takes no target and waits on the inbox. Its optional `observe` names a task, a message or a job and
reports its state read only, to a caller allowed to see it: the caller must be on the task's delegation chain, hold a
task it is part of, or be above those in the team (the project lead sees every task); a message's party (a reply is shown
only to a party of the reply); a job's scheduler or the agent it wakes. What the call writes is the caller's own
progress note on its own task; it writes nothing to the subject and sends nothing to its recipient. A subject that
has happened already is answered at once, by a harness that holds calls too, and nothing is waited for on it; any other is described with what would end
it, and the wait is on the inbox as before. What arrives later arrives as the inbox items each agent already gets by
its route, so seeing a task's status exposes no private reply or job result.

A waiting agent has no running turn. Its lease is Warm and spends nothing. If the wait outlasts the warm
period, the connection retires, and when the agent wakes its run gets a new lease, whose connection starts from
its start pack.

**decided (the builder, 2026-11-28, PRD-78)** `wait` blocks inside the turn and returns what reaches the
agent's inbox, so the agent carries on in the same session. A comment from the agent's supervisor or the
builder on the task it is working on reaches it as a steer to act on now. Codex can take the steer during a
shell command, and Claude Code in a terminal with the result of any tool call. Other harnesses that hold calls give it on the next x100 tool result. A stop ends the turn.

**proposed (2026-11-28)** How: on a harness that keeps one of the daemon's tool calls open
(`Support::holds_calls`: Claude Code and Codex, headless and in a terminal), the agent keeps its session across
its waits. The desk records a `wait` as above and then holds the call open (`desk/hold.rs`), following the log
with no lock held, until something reaches the agent's inbox or `x100_orch::WAIT_HOLD` (four minutes) passes.
What arrived answers the call, in the words a turn's input uses, as `arrived`. It is given to the running turn
with `LeaseEvent::ItemsGiven` (`via: wait`), so the inbox hands it out once, the turn handles it when it ends, and a turn that
fails or is stopped gives it back, as a turn's start items are. At the hold's end the answer says nothing came
yet, and a `wait` called again resumes the open wait instead of opening another. After 30 minutes held with
nothing (`desk::hold::IDLE_LIMIT`) the answer tells the agent to end its turn, which ends with its wait open as
above. A held turn can grow for that long, so a hold also ends, before anything more is given to it, once the
connection's reported context is past `retire_at_context`: the answer tells the agent to end its turn with its wait
open, and whatever reaches its inbox brings the next turn, before which the connection compacts or is replaced. The hold is four minutes because Claude Code ends a call after 60 s unless `MCP_TOOL_TIMEOUT` says
otherwise and Codex's `exec` gives its model a running cell after about 31 s (both measured on the fake provider,
2026-11-28, by the `#[ignore]`d `how_long_*_keeps_a_tool_call_open` tests). So the adapters set
`MCP_TOOL_TIMEOUT` and `tool_timeout_sec` to ten minutes, and the guide asks a model whose tools run inside
`exec` to start a `wait` with `// @exec: {"yield_time_ms": 300000}`. Claude Code 2.1.332 in a terminal also
moves a call still open after about two minutes (114 s measured, in `x100-app`'s `real_e2e`) into the
background, tells the model to keep working, and brings the answer in later outside any turn the daemon gave: a
project lead whose held `wait` was moved went on to report with its lead's work still open. So both Claude Code adapters
also set `CLAUDE_CODE_MCP_AUTO_BACKGROUND_MS=0`, which turns that timer off, and
`CLAUDE_CODE_DISABLE_MCP_TASK_BACKGROUND=1`, which turns off moving a call aside when a message arrives (read
in its code, not measured); `HELD` in `crates/x100-harness/src/claude/mod.rs` lists them. Four minutes is also inside the providers'
five-minute prompt cache and the warm period, so a `wait` called again reads its context from the cache, and far
inside the stall limit while a tool runs. The hold answers early when its lease's desk is closed or its turn is
over. A daemon that stops drops the open call; the wait stays recorded, and the next item starts a turn as
above. With turns run one at a time (`serial`, on the fake clock) nothing is held, since a held call would keep
every other turn from starting. A turn that waited is one without progress again once its wait was answered
inside it: what came was given to the turn, so nothing is left in the inbox to bring the next one, and a model
that read it and ended its turn without a report or another `wait` has left its task. It is nudged like any
such turn (`turns::unfinished`); counting it as waiting left a lead idle for ever with its worker's report read
and its task open (tsk_01M8JJVSTY92NFNZE6SKAFR9BD, `x100d/tests/done_on_main.rs`).

**As built (2026-12-16)** A steer is a builder or supervisor comment on the running task, a direct builder
message to the agent, a message from above it in the run lineage, or the watchdog's word that every part is in
(`StuckWork::Unreported`) or that the agent's own part is the last one out (`StuckWork::LastPart`). Builder messages to the lead can steer
its current conversation. Other conversations and private turns stay separate. The project loop tells the busy connection
when a comment or message arrives and when the project resumes. Both Codex adapters announce `SteerReady`
once `turn/start` gives the turn id. A user item that completed first confirms input only if the id matches.
Once the prompt is accepted and the turn id is known, the connection checks the inbox for arrivals during
startup. A held `wait` answers the inbox itself. Releasing the last wait checks the inbox again in case
something arrived while the answer was on its way. During normal work the connection sends
`turn/steer` with the thread id and `expectedTurnId`. The harness checks the local turn number first. Steering
does not answer a permission request or interrupt a turn.

**As built (2026-12-28)** Claude Code in a terminal takes a steer natively too, in x100's answer to the hook that
follows every tool call, so the model reads it with that call's result. It confirms the steer when the hook has taken
the answer. A text over 9,000 characters is refused, as Claude Code moves a longer hook answer to a file, and goes
with the next x100 tool result. Until then a message to a busy lead waited for its next x100 tool call.
A steer a harness has taken can still be unread when the agent calls `wait`, and both Claude Code and Codex pass it
on only once that call returns. So a wait that finds an unread steer after a second returns and says that a message
comes with the result. The same steer ends one wait only.

The native path and the next x100 tool result compete for the same waiting items in `desk::hold`. Under the
writer the desk checks the acting lease, open run, turn, assignment, sender and public or private turn again.
It renders one input with `pack::turn_input`, records the redacted run-thread row and gives the items
(`via: steer`) in one transaction. A steer keeps the turn's task even when another task returns to the lead.
Only a turn start or a wait can prepare the worktree or switch the task. Only the winner sends the text
after "STEER (act on this now):". An RPC acknowledgement alone confirms nothing. If Codex explicitly
rejects a request, its request id identifies the exact inbox items and turn. The desk can put that unread
row's redacted text on one x100 tool result in the same turn, after checking eligibility again. A held
wait carries this text in its `arrived` field. Confirmation reads that field after JSON decoding. This writes
no second delivery and sends no further native request. An uncertain outcome leaves the steer unread for
normal turn recovery. Each item given inside a turn has its kind in its `Delivered`,
as a turn's first items do, so a count of turns started and one of items handled inside a turn read the same
events. It goes to the inbox first, so it is not lost if no tool result comes. A steer stays unread until the
harness confirms the model read it, by the steer's text in a confirmed input or a tool result; the connection
then commits `LeaseEvent::SteerRead`, and the store marks its run-thread item read in the same transaction. A
turn that ends with a steer unread does not count it as handled: it waits in the inbox again, in its place, and
the agent's next turn is given it. When the steer's run has closed by then (its task was cancelled or handed on,
its report accepted, or its agent retired), the sender is told rather than the run thread, which holds only
what the model processed: the builder by a card in the lead thread, an agent by a note in the task's
discussion. The builder's `agents.interrupt_turn`, and a cancel of the task the turn works on, stop the running
turn (`LeaseEvent::TurnInterrupted`): what it was given goes back to the inbox, unread steers included, the
connection stays warm, and the inbox starts the next turn. A reviewer whose Review run closed meanwhile has no
next turn: its connection and the agent retire in the same commit (`turns::interrupted`, issue 212). When the cancel closed the steer's run, its sender is
told as above. A connection restarts only for what `RetireReason` names; waiting inside the turn removes the turn
ends and starts, the warm period's job scheduled and called off, and the branch refresh at each start that every
inbox item used to bring.

**proposed** An agent never sits on a task with nothing to wait for. A turn that ends with the task neither
reported nor waited on is followed by another, which asks the agent to carry on, wait or report. After a set
number of such turns in a row, the task is reported failed, carrying a clipped snippet of the agent's last
non-empty output so its delegator can see why it stalled (such as a missing host tool or sandbox error). A turn that opened a wait has waited, even if what
it waited for came before the turn ended and closed the wait (2026-11-18).

**proposed (2026-12-17)** A turn the harness ends while work it runs in the background goes on is no turn without
progress: the turn has not ended. Claude Code's `Stop` hook lists that work in `background_tasks`, each with its
`type` (`shell` for a Bash call with `run_in_background`, `monitor` for `Monitor`) and its `status`. While a shell
or a monitor that ends is `running`, the connection does not end the turn: it waits for Claude Code to start a turn
of its own when the work ends or a monitor speaks or times out, and ends the daemon's turn at the first `Stop` with
none running. A monitor ends when its own call's response said `persistent: false`, matched by its `taskId`. A
persistent monitor, or one the session's calls did not start, runs until the session ends, so it holds no turn. A
command that never ends, such as a web server, looks the same in that list as a build. So the first `Stop` that lists
such work is answered with `decision: block` and a reason that names each command: the agent stops what never ends by
itself and ends its turn again. Only the `Stop` after that answer (`stop_hook_active`) waits (2026-12-20; before, a
worker and its finished work sat for 78 minutes behind two `python3 -m http.server` processes). A pending
`ScheduleWakeup` counts the same way: a `Stop` while its `delaySeconds` from the call's input has not yet passed, plus a
60 s margin (`WAKE_MARGIN`), holds the turn, and the turn ends at that time if nothing else holds it. The delay is read
as Claude Code runs it, between one minute and one hour, and a call with `stop: true` takes the wake back. Claude Code
resuming (a `working` state while the turn is held) means the wake has fired, so a stop after it ends the turn at
once. If work in the background also held the turn, that work may be what resumed it, and a wake not yet due stays
pending. A `working` state that carries a message while the turn is held is not Claude Code resuming: right after
the `Stop` it reports `working` with "1 monitor still running", and it resumes with a `working` that has no message
(2026-12-25; before, that report ended the turn when it came before the last text was in the session file). Meanwhile the idle
state on the terminal ends nothing, an interrupt ends the turn at once, and the connection stalls only after the
time a running tool has (`StallPolicy::while_tool_runs`), or after the wake's delay and margin if that is longer
(`Protocol::expected_silence`). Why: on T-001 a worker ran its crate's tests in the
background and ended its turn to wait for them, and each such end was counted as stopping, twice within two
minutes, so the task was reported failed while the tests still compiled. Codex has no equivalent: its app-server
starts a turn only on `turn/start` and reports no background work at `turn/completed` (0.177.4's schema). Tested by
`x100-harness`'s `claude_in_a_terminal_waiting_on_a_background_command_ends_the_turn_after_it` (the installed Claude
Code against the fake provider), `claude_in_a_terminal_waiting_on_a_monitor_ends_the_turn_after_its_timeout`,
`claude_in_a_terminal_asked_about_a_server_it_left_running_stops_it_and_ends_the_turn`,
`a_stop_with_a_command_still_running_asks_once_and_then_waits_for_it`,
`a_working_state_that_names_the_running_work_keeps_the_turn_open`,
`a_stop_with_work_running_in_the_background_waits_for_the_stop_after_it`,
`a_stop_with_only_a_monitor_that_runs_until_the_session_ends_ends_the_turn` and
`a_turn_waiting_on_work_in_the_background_has_the_time_a_running_tool_has`, and for a pending wake
`a_stop_with_a_schedule_wakeup_pending_waits_until_its_time_plus_a_margin`,
`a_stop_after_a_schedule_wakeup_fired_ends_the_turn_though_its_margin_has_not_passed`,
`a_stop_past_the_wakeups_time_plus_its_margin_ends_the_turn_as_any_stop_does`,
`a_schedule_wakeup_that_was_called_off_holds_no_turn`,
`a_wakeup_that_expires_while_the_last_text_is_awaited_ends_the_turn`,
`work_that_ends_before_a_wakeup_is_due_leaves_the_wakeup_pending`,
`a_pending_wakeup_is_expected_to_be_silent_as_long_as_claude_code_lets_it_be` and
`a_turn_that_said_how_long_it_will_be_silent_is_not_stalled_before_then`.

**proposed (2026-12-17)** When the daemon reports a task failed for its agent after the turns without progress, it
first commits the agent's working directory to the task's branch, as the agent's own `report` does
(`connection::end::save_work`, the same `CommitRecorded` and `BranchUpdated`), so the Review run that the report
opens reads the work. Why: on T-001 the review of such a report saw a branch equal to main and sent it back as "no
implementation", while the work was only in a checkpoint. Tested by `x100-orch --test failures`'s
`a_task_given_up_for_its_agent_has_its_saved_work_on_its_branch_before_the_review`.
When the review accepts such a report, the commit that lands it on main carries the task's title and no summary: a
landing message quotes a report's summary only when the report says the work is completed, so a failure the review
overruled never becomes the body of a commit on main (`merging::landing_message`; T-001's 521c276cb quoted "Its agent
stopped 3 times in a row"; `a_failed_report_its_review_accepts_lands_under_the_tasks_title_not_the_failure`).

**decided (owner, 2026-11-28)** A wait on something that has already happened is over at once, its answer saying
what happened. **proposed** As built: a wait on a merge that ended before the call (R7, round 4), on the report of
a task that has reported (in review, promoting or done), on a reply that has come, on a decision made, or on a job
that has fired is opened and closed in the same append, so its turn has waited and is no turn without progress.
Its answer says what came of it: the merge's commit or why it went back; the report's outcome, reason and
summary; the reply's id and words; the decision, as approved, denied, approved and carried out, or approved and
failed; or that the job fired. Its agent gets an item saying the wait is over, so it has a turn to carry on in. A
wait on what can no longer happen (a job cancelled) is still refused, as one that nothing would end.

**proposed** Agents act on the organisation through tools the daemon serves to each lease over MCP. Each tool
acts on one of the [API resources](#api-resources):

| Acts on | Every agent | Project lead only |
|---|---|---|
| `/projects/` | `set_preview` | `update_project_settings` |
| `/tasks/` | `task` (`raise`, `read`, `search`, `update`, `cancel`, `size`), `report`, `comment`, `delegate`, `review` (`Accept`, `SendBack`, `Discard`), `read_merge_request` | |
| `/messages/` | `message` (the agent of its parent run, or any agent whose run is under its own) | |
| Waits & jobs | `wait`, `schedule` (Wake self, or Delegate), `cancel_job` | |
| `/codebases/` | `list_codebases` | `add_codebase` |
| `/environments/` | `list_environments`, `environments`, `env_http` | `upsert_environment` |
| `/evidence/` & `/files/` | `read_file` (**proposed (Tech, 2026-11-29)**), `add_file`, `record_evidence`, `add_evidence` | |
| `/vault/` | `list_secrets` (placeholder refs only) | |
| Sandbox | `start_process`, `stop_process`, `request_access` | |
| `/skills/` & threads | `search_log`, `thread` (what its run may see), `load_skill`, `classify_batch` | `read_log`, `propose_change` |
| `/integrations/` | | `list_integrations`, `link_project`, `upsert_homebox`, `deploy` |

The two columns are `Tool::listed` and `Tool::lead_only` in `x100-orch/src/tools/catalogue.rs`, and a test there
names every tool in each (owner's plan of record, 2026-12-05, section 19).

**proposed (Tech, 2026-11-29, cmt_01M8M13C46TJRP3QJFE7VKKSZT)** `read_file { file }` reads one of the project's
files by its id, as an item or the start pack names it, so an agent given the builder's attachment or a
screenshot can look at it. A text file comes back as its text, at most 256 KiB, after a line naming it
(`name (fil_…), media type, size`); a PNG, JPEG, GIF or WebP image comes back as the image, at most 5 MiB, the
providers' own limit on one image, as an MCP image block after that line. Any other kind, or a larger file, is
refused, saying which limit, and so is an id that is no file of the project's: the record is looked up in the
caller's project and the bytes in its store. It only reads, so the gate rules it `tool.recall`.
The fake harness and Antigravity's ACP get the text alone. The builder or the project lead may change any of it.

**Decided in the owner's plan of record, 2026-12-08 (K5 items 12 and 13).** An agent's task operations are one
tool, `task`, whose input names one operation: `raise`, `read`, `search`, `update`, `cancel` or `size`
(`ToolCall::Task(TaskOp)`). Each keeps the authority the tool it replaced had, the gate rules `read` and `search`
`tool.recall` and the rest `tool.routine`, and a refusal names the operation ("`task` `raise` refused: ...").
No tool starts or reassigns a task. `task` `update` carries the progress note with the share of the task that is done; a note without that share is a comment on the task. An agent may `message` the agent of its parent run, or any agent whose run is under its own in the run lineage, for steering and questions, and an agent of another project ([Agents of other projects](#agents-of-other-projects)). The project lead talks to the builder by writing, and asks for a decision with `ask`. Task work stays on its thread. The owner decided this on 2026-12-03; spec threads were dropped on 2026-12-08 (owner, Q7). Every agent in a Work or Lead run may `delegate`, `task` `raise` and `schedule(Delegate)`, and only a Review run may `review`, and its verdict is final (the owner's Q3 answer, 2026-12-08); only the project lead has `ask`, `update_project_settings`, `add_codebase`, `upsert_environment`, `read_log`, `propose_change`, `list_integrations`, `link_project`, `upsert_homebox` and `deploy`. A driving coding agent may still use internal subagents inside its sandbox. Every tool call is an event and an `Action`, an entry in `/actions/`, which is where the gate sits.

## The task tree and threads

**decided (owner, 2026-11-14 and 2026-11-17)** Tasks are a tree the project lead organises: epics, such as product
surfaces, made of stories, each a flow. Every task is tied to the project's specs, directly or through a task
above it. Small steps of an agent's own work are progress on its task, and a short answer to the builder is
no task. Every task has a thread holding its comments and all the evidence agents produce for it, and a
comment on a task at any level, or on a file, steers the agent that owns it. The how below is **proposed**.

**Events.** `Task` carries `parent` and `specs`, a list of `SpecLink`s, each `path#anchor` as written.
`TaskEvent::SpecsSet` replaces a task's links after it opens, through `task` `update`, which checks only the links
the task does not already carry, so a link whose heading main has since lost is kept. A comment is
`ProjectEvent::Commented(Comment)`: an id, its target (a task id `tsk_...` or a file id `fil_...`), its author (the builder or an agent),
its text, and the comment it answers in the same thread, if any. The fold refuses a task under a task not in the
log and a reply to a comment not in its thread; it refuses nothing an earlier build wrote. `ProjectJob::Delegate`
gains `parent`, the task each firing goes under. The inbox gains `Comment` and `Raised`.

**The tree.** A parent is set when a task opens and never moves, and is opened before its children, so the
tree has no cycles. Depth names the level: an epic at the top, a story under it, a task below; only the names
are fixed. Any task at any level may link spec headings with `specs` on `task` `raise`, `delegate` and
`task` `update`. Agents read and edit the spec files in their checkout like any file, and the edits land through the
ordinary review and merge; the guide says the specs are the project lead's to change and others propose a change in
their report. There is no spec tool (owner's plan of record, 2026-12-05, section 19.2). Who may put a task where:

| Opening | Rule, enforced by the daemon |
|---|---|
| At the top | While the project's `specs` setting is on and the spec folder on main or on the project lead's committed branch holds a spec file (a Markdown file with a heading), the project lead links at least one spec heading, and a raise without one is refused naming those files. While it holds none, a top-level task needs no link (owner, 2026-12-09). The builder may create a task from a title alone. Reflection's task names none: it is about the team, not the product. |
| `delegate` | The new task goes under a task the delegator holds, or a planned one under it; left out, under the one task it holds. May attach `specs` to tie a story or worker task directly to spec headings. A raised task is delegated only by whoever holds the task above it; one at the top or under finished work is Pending with the project lead from its raise, and the project lead hands it on whole or delegates its parts under it. A task the delegator holds with no tasks under it is handed on whole (`task: { held }`), opening nothing: only by the agent that holds it, only to one of its own agents, and never a task with parts or a reflection. A task the caller holds named as `raised` is handed on whole the same way (2026-12-10: the Fourier end-to-end run's lead raised a task, started it, then delegated it as `raised` and was refused; the `raised` form names no one else's work, so nothing is lost by reading it as a hand-on). |
| `task` `size` | Every agent (`tool.routine`). Changes the size of a task the caller delegated, or raised and has not handed out (a raise that is Pending with the project lead and not started counts), with a nonempty `why` that the timeline shows; refused for anyone else and for a number outside 1 to 5. See "Task size". |
| `task` `search` | Read-only (`tool.recall`), offered to every agent. Finds tasks in any state, discarded included, by the Tasks tab's filter (see [The roadmap](#the-roadmap), "Filtering"): `query` (every word, ignoring case, in the number, id, title, ask, comments or spec links), `status` (any of `new_idea`, `queued`, `in_progress`, `assigned`, `in_review`, `promoting`, `done`, `discarded`, the shown status of "Task" under [State machines](#state-machines-to-make-explicit-and-verify), so `in_progress` is a task someone is on now and `assigned` one nobody is), `assignee` (agent ids or roles), `parent` (a task id or `T-` number), `under` (any task above), `spec` (a spec link as a task carries it, `path#anchor`, or its path or anchor alone; ignored while the project's `specs` setting is off), `priority`, `size`, `level`, `opened_after` and `opened_before`, combined, with `limit` (twenty by default, at most 100). Returns the matches in opening order with their stable roadmap numbers, and the total. The numbers are the roadmap's whatever the filter. The MCP `tasks` tool takes the same filter and reuses the same matching in `x100_core::task_search`. |
| `task` `read` | Read-only (`tool.recall`), offered to every agent. Reads one task by id or `T-` number: its ask, status, requestor and owner, progress, parent and subtasks, linked specs, attachments, merge and whole thread, as the fold holds them. The MCP `task` tool reads the same record. |
| `discard_task` | A manager closes a planned task with a nonempty reason. The project lead can discard anywhere. Other managers can discard in a branch they hold or where they hand out the task. Planned descendants are discarded in the same append. A descendant that was taken up prevents discard. Each task retains its record, comments and reason. |
| `task` `raise` | Every agent. Under any existing task, or at the top for the project lead, with spec links as "At the top" says. May attach `specs` at any level. Under live work it is Open, planned for whoever holds the work above, who gets `Raised` in its inbox. At the top, or under work that is all finished, it is the builder's work: Pending with the project lead at once, delegator the builder, whoever raised it, and the project lead gets `Raised` when someone else raised it. It starts on the project lead's next accepted prompt that acts for it. |
| `task` `update` | The caller's own task: progress, effort and spec links. On the project lead's own failed builder task left in `InReview`, a `progress` resumes it into `InProgress` (K5 item 16); `report` also resumes it before submitting the new report. |
| `report` | A `report` on a Done task is refused with words that say it is done (and merged, with the commit), that no report follows a merge, and that the project lead tells the builder by writing it, or that a `comment` tells the delegator. |
| A scheduled delegation | Under the task the scheduler held when it scheduled the job. |

**Task size (PRD-115).** A task has an optional `size`, a `Size` from 1 to 5 (`x100_core::size`), which cannot
be made, read or stored outside that range: it deserialises from a whole number and refuses the rest with the
scale in the message. The five meanings are one table in that module, from which both the array of meanings and
the one-line text `size::guidance()` are made; the descriptions of `task` `raise`, `delegate` and `task` `size`, the
`size` property's schema, the `set_task_size` parameter of the builder's MCP, the sizing paragraph of
`x100:workflow` and every refusal quote it. It is set the way priority is, by an event after the task opens:
`TaskEvent::SizeSet { size, why }`, with the event's actor saying who. `task` `raise` and `delegate` take an optional
`size` and append `SizeSet` with the reason "set when raised" or "set when delegated"; a task handed on with
`task: { held }` keeps the size its own delegator gave it, and a `size` in that call is refused. Later changes are
`task { size: { task, size, why } }` for every agent (`tool.routine`) and the
builder's `tasks.set_size` (MCP `set_task_size`); both ask `ProjectState::size_authority`: the builder may change
any open task, an agent only a task it delegated, or handed on, or, for a planned task nobody holds, one it raised
or holds the work above, and never the task's own assignee. A task that is Done or Discarded keeps its size. The
fold keeps `TaskRecord::size` and every change in `sizes`, and each change is one `Said::Size` entry in the task's
thread, which is what the timeline of PRD-93 shows: "changed the size from 3 (Medium) to 4 (Complex): why". The
roadmap row carries `priority` and `size` and `Row::marks()` joins them for a list ("urgent, S3"), which the start
pack's lists, MCP `tasks` and `task` print and the badges of the app and the terminal are built from. Beside what
happened, `TaskRecord::outcome()` and `ProjectState::outcomes()` give each task's current and first size, the turns
its leases took on it (counted when a work turn starts for it), the send-backs, and the time from opening to its
last becoming Done: read-only, derived from the log, never stored, and read by nothing yet. `SizeSet` is a new
event shape, so the stored-log fixtures were regenerated from this build and no migration is needed.

What is left to judgement, guided by the prompts: how big a story or a task is (never a step), whether a
builder's message joins work under way or is new work, and which spec headings a task serves.

**Spec links (owner's plan of record, 2026-12-05, section 19.2).** A link is `path#anchor`: the path from the
repository's root, a Markdown file under the project's `spec_dir`, and the anchor GitHub's slug of a heading,
lower case with spaces as `-` and punctuation dropped, `-1`, `-2` after a repeated heading (`spec::headings`). An
anchor also finds the first heading whose text starts with it as a code, a word of letters, `-` and digits followed
by `-`, `:`, a space or the end: `#prd-12` finds "PRD-12: Signup" after it is reworded, and never "PRD-120"
(`spec::find`). A link is resolved when it is written, against the caller's committed branch (its task branch
`x100/<agent>-<run>` when its run holds a task, otherwise `x100/<agent>`) and then main's head, both read through git
(`x100-orch/src/specs.rs`), and refused with the five nearest headings when neither has it (`spec::offered`). For an agent the refusal says
to write the heading in that file in its checkout, commit it on its branch and raise the task again; the spec lands
on main with the task's merge. The
task stores it as written. A link whose heading later goes is listed as missing and is never refused afterwards.
While `specs` is off every call that carries links is refused, saying to leave them out, and a top-level task
needs none. Turning `specs` off or on changes no file.

**Threads.** A task's thread holds, in log order, its comments, the recordings made for it (a `FileAdded` whose
`evidence` names the task) and the reports on it. Evidence shares its thread with its task: posting a comment on
an evidence file redirects to the task's thread, and clicking evidence in Files opens that task's thread. A
non-evidence file's thread holds comments only. A spec has no thread: its discussion happens on a task that serves
it or in the lead chat (owner, 2026-12-08, Q7). When the builder removes a file, its recording leaves its task's thread, and with it every
count above it and the start pack, and a non-evidence file's thread goes with the file. The thread keeps no mark
of the removal: the log holds the removal, and the Log shows it. A report already made still names the recordings
it had; its reviewer is told how many of them were removed since. A comment on a file removed before its owner
reads it says so, and asks nothing of it.

**Routing (Rules 1, 5, 6).** New comments are allowed only on tasks (`Target::Task`); standalone file comments (`Target::File`) are refused (evidence files redirect to their task's thread, while legacy `Target::File` comments remain foldable from stored logs). A comment fans out alerts in the same append (excluding the author, deduplicated) to: (a) the task's assignee when someone else comments, (b) the task's supervisor/delegator when the assignee comments on their own task, and (c) any live agent explicitly listed in `mentions` or `@mentioned` by id in the comment body (`@agt_...`; a name mentions no one). A retired target owner falls back to the agent of its parent run. Comment alerts never force acknowledgment-only replies, preventing ping-pong loops. A comment on finished work reopens nothing: it reaches the owner, which answers, and a change it asks for is raised as new work under the finished task. The project lead remains delegate-only (`branches::hands_out` enforced for the project lead only); other agents that delegate may still edit code.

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
the same `Matcher` and task numbering as `tasks.series` and `task` `search`, so a filter by status, assignee,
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
| Waiting for the builder: a held action, a held merge, a question, a stop, a task given up | as its status, with "Open for you" (its dock item or its card in the chat) | as its status says |
| A reflection (R2) | as its status | like any other task: at the top while it runs, folded once it is finished. Its thread is where the builder steers it |
| From a log an earlier build wrote | as its status | at the top of the tree, naming no spec, as R6a folds it |

What waits for the builder is placed on a task by `roadmap::waits_on`: a merge, a task given up or stopped is
on that task; a held action, a stuck agent or a stopped agent on the task its agent holds now; the project lead's
question on the project lead's task. A budget reached, a pause and a blocked harness are on no task. The count of
finished tasks covers every task whose branch is finished, shown or not. Siblings keep the order they were
opened in, so a task never moves as it changes status, and opening the finished work shows it in place, not
in a list of its own.

**Filtering.** **decided (owner, 2026-12-01; search reads spec links, plan of record, 2026-12-05, section 19.2)** One filter, `x100_core::task_search::TaskFilter`, says which
tasks show in both interfaces, in the agents' `task` `search` and in the builder's MCP `tasks`, and one matcher
(`task_search::Matcher`, built once per filter with the tasks and agents it names looked up) reads it, so the same
filter means the same tasks everywhere. Its fields: free text (`query`: every word, ignoring case, in the number,
id, title, ask, comments, or spec links), `status` (any of the shown statuses), `assignee` (agent ids
or roles), `parent`, `under` (any task above), `spec`, `priority`, `size`, `level` and `opened_after` /
`opened_before`. A field that takes a list also reads one value alone, as a model or an MCP client often writes it.
The desktop starts with all statuses. `Roadmap::read` draws matching tasks and their ancestors for
context in tree order. The table draws status as a dot beside the title. Table, Timeline, Chart and
Kanban share one filter picker beside the view menu, search and removable pills. A Tasks menu closes on a press
outside it. While the menu is open, its anchor has no click listener, so releasing that press cannot reopen it.
The terminal interface's `f` toggles between the open statuses and every status.

**Timeline and chart.** `x100_client::timeline::lay_out` assigns planned slots per worker, then extends
each parent over all descendants before filtering. Completed work and planned slots count across
worker boundaries. The desktop opens in By task with indented children and parent spans. By worker
groups those bars into collapsible lanes. The times are the log's: the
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
way. A collapsed branch keeps its row, its roll-up and "N open below" when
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

**proposed (UI2)** Repository file reads, links and previews.

- **Methods (`x100-proto`, `x100d/src/methods/paths.rs`, `x100-store/src/git/blob.rs`, `x100-core/src/repo_file.rs`).**
  `files.read_path { project, path, from, offset }` reads a file at `main` (`HEAD` through git blobs, following
  in-tree symlinks up to 8 hops) or in an agent's active run worktree as it stands on disk (`FileFrom::Worktree`).
  `FileFrom::Run` identifies the exact worktree by project, agent and run. Runs without their own branch use
  the shared agent worktree. The daemon verifies the run belongs to the agent in the project. When a task run's
  worktree is swept, its absolute and relative paths can resolve to main. File tabs and picture lookups keep
  distinct origins for runs that have a file at the same path.
  `files.find { project, paths, from }` checks a batch of candidate paths from a message in one call (worktree
  first when an agent is given, then main, then the project lead's worktree) so only paths that resolve become
  links, never on each frame. `x100-client::found_files` keeps the answers for both clients. When the chat or
  the tasks change, and after a reconnect, misses are dropped, a file found anywhere but where it was asked for
  is asked about again, and only what is drawn is asked; the old answer stands until the new one comes. A file
  gone from a worktree is read at main, so a link in a run's thread still opens once the work has landed.
  A restored file tab keeps its saved location when it resolves there. A worktree tab can also read from main
  after landing. If a main file is now only in a worktree, the saved tab is dropped.
- **Confinement and caps.** Every path is checked by `repo_file::relative` and resolved inside the repository or
  worktree root; `..`, absolute paths outside the project, and symlinks leaving the tree are refused with
  `Rejected` and a reason. Any path matching the sandbox credential rules (`CREDENTIAL_PATHS`, `.env` files, key
  material), directly or after symlink resolution, is refused with `"x100 does not show credential files"`. Types
  are sniffed from magic bytes and extension (`repo_file::sniff`) into `FileKind`: text, Markdown, CSV, TSV and
  HTML are read in 2 MiB pages (`TEXT_PAGE`, with `offset` and `next`); images up to 25 MiB (`IMAGE_CAP`); PDFs
  and videos up to 50 MiB (`PDF_CAP`, `VIDEO_CAP`); `Other` returns metadata with 0 bytes so binary files never
  dump bytes.
- **Client links and preview modules.** `x100-client::file_links` finds Markdown file links, bare paths,
  `path:line` and `path:line:col`, and `x100-client::table` parses CSV and TSV with `csv` 1 (Unlicense OR MIT) for
  both clients. In the desktop app, `found.rs` batches `files.find`, `chat/thumbs.rs` renders inline thumbnails for
  image links and attachments, one fullscreen `lightbox.rs` handles all media previews (static images, galleries,
  animated GIFs, rendered PDF pages via `viewer/pdf.rs`, and embedded HTML5 video playback via `viewer/video.rs`
  with a loopback byte-range server and `x100-preview`), and `viewer::FileView` delegates non-media previews to
  one module per type under `x100-app/src/viewer/` (`text.rs`, `document.rs` for Markdown, `table.rs`, `reveal.rs`),
  handing sniffed media files to `lightbox.rs` via `FileEvent::Media`. In the terminal interface,
  `x100-tui/src/files.rs` and `views/file.rs` handle link selection, text/Markdown/CSV previews and system-app
  opening. When a desktop file preview refreshes, it reads through all previously loaded pages again.
  Following a Markdown heading reads enough pages to find its anchor and scrolls to that heading.
  The desktop thread view takes automatic previews from completed file-reading tool calls and their inputs.
  Codex supplies image-view items and completed commands whose structured actions are all file reads. The x100
  `read_file` tool identifies attachments by the `file` argument. The preview strip sits below the outer
  fold summary when there is one. Repository paths go through the same `files.find` cache with `readable`
  enabled, starting in the worktree of the run that made each read. Run messages carry that same origin even when several runs share one thread. Review file links use the candidate run's
  worktree. The daemon checks credential paths and resolves safe
  symlinks before offering links. The strip deduplicates resolved targets and reuses the app's picture cache.
  SVG previews render their own content and embedded data images. External image references are ignored.
- **Chosen crates (all allowed by `deny.toml`, pure Rust, no prebuilt native libraries).**
  `syntect` 5.3 (MIT, `default-features = false`, `regex-fancy` pure-Rust regex) for syntax highlighting;
  `hayro` 0.10 (Apache-2.0 OR MIT) for pure-Rust PDF page rendering; `resvg` 0.46 (Apache-2.0 OR MIT, already in
  GPUI's graph) for SVG rendering; `image` 0.25 (MIT OR Apache-2.0, `gif`, `png`, `jpeg`, `webp`, `bmp`) for raster
  images; `csv` 1 (Unlicense OR MIT) for quoted/multiline CSV and TSV tables.
- **Inline images.** The desktop session keeps up to 64 still thumbnails of at most 576 by 360 pixels.
  It batches requests at the end of a draw, keeping visible thumbnails ahead of those off screen and
  loading at most two at a time. Extra images in a read summary remain links. Each thumbnail tracks
  the count of completed reads per thread and summary before deduplication. Drawing a new read refreshes
  the target across summaries and supersedes any load still in flight. Failure keeps the last good
  thumbnail until another read or a reconnect. A message without a thumbnail offers to open the image
  directly. Raster thumbnail decoding asks for a 128 MiB allocation limit. SVG thumbnails render directly
  at the smaller size.
  The lightbox uses the original dimensions for zoom and loads the full image only for the selected
  thumbnail. It checks a hash of the bytes against the thumbnail's source before decoding. A changed
  file or a failed fetch leaves the thumbnail on screen with an explanation and a retry button.
  Retry shows progress as it reloads the thumbnail and then fetches the matching full image. A failed retry shows the latest error. A reconnect
  retries only the version already shown. Leaving a gallery image releases its full image, the cached
  GIF animation and the animation's textures.
- **Offline HTML preview.** `viewer::html_page` injects a no-network Content-Security-Policy (`reveal::offline_html`),
  writes the page to a temporary file, and loads its `file://` URL in a `web::PageView` (see [Interface](#interface)) with a
  toggle to show source; where no web view helper is available (Linux without WebKitGTK), it shows the source and
  "Open in your browser". Opening or revealing a file on Windows converts WSL paths to `\\wsl$` (`viewer/reveal.rs`).

**proposed** Folder listing and Git history. Three read-only methods and two desktop views.

- **Folders (`x100d/src/methods/folders.rs`).** `files.list { project, path, from }` lists one level of a folder.
  `from` is the same `FileFrom` that `files.read_path` takes, resolved by the same `place`, so a run must belong to
  its agent in this project. Main is read with `git ls-tree` at `HEAD`, and a worktree from disk. The path passes
  `repo_file::relative`, and a worktree folder must still be inside the worktree once its links are resolved.
  There is no fallback from a worktree to main. Folders the worktree's own index holds as gitlinks are listed as
  submodules and cannot be entered. An index git cannot read names none. The answer holds at most 2,000 entries,
  folders first, with `cut` when there are more. `.git`, and `.x100` in the top folder, are left out. Entries
  `credential_file` matches are left out and counted in `withheld`.
- **History (`x100d/src/methods/history.rs`, `x100-store/src/git/history.rs`).** `git.history { project, head, skip }`
  returns up to 50 commits and the head they were read from. Git orders commits by committer date, newest first,
  with every child before its parents (`--date-order`). Later pages send that head back, so main moving does not
  shift them. `git.commit { project, commit, page }` returns one commit, its message and a page of its diff against
  its first parent, or against the empty tree for a first commit. A commit is accepted only as a full lowercase
  object id. A branch, tag, short id or expression is `Rejected` before git sees it. `git.history` starts only at
  a commit `HEAD` reaches. `git.commit` reads any commit reached by a branch or an x100 ref (`refs/heads/`,
  `refs/x100/`) of the project's repository, its skills repository or the skills library, because agents name
  those in their comments. A stash, a tag or a remote's branch alone does not count. Another project's commit is `NotFound`.
  `git.find_commits { project, names }` turns the short ids a text names into full ones. `file_links::bare`
  offers 7 to 64 lowercase hex digits, `Found` asks for up to 200 at once, and only an id the daemon knows becomes
  a link (`Ref::Commit`), which opens the Git tab on that commit. An id it does not know is looked up as a file.
- **Skills and events in text (`x100-app/src/refs.rs`, `detail.rs`).** `Ref::Skill` links a name the project's
  history, its agents or `skills.list` knows, the list read once per project. `Ref::Event` links a number in the
  log. Both open `DetailView`, which reads `skills.read` or one event.
- **No writes.** These reads take `HEAD` from `Git::head` and never call `sync_in`, so they import no sandbox's
  commits and move no refs, the private ones included.
- **Limits.** `Git::diff_page` serves this and `merges.diff`. A page holds up to 3,000 changed lines and 2 MiB of
  diff. Git's output is read up to that size and git is stopped when it goes over. The page's files are then read
  one at a time, up to 512 KiB each, and one that does not fit is `TooLarge`. A subject is cut at 300 characters
  and a message at 16,384.
- **Credentials in diffs.** `diff_page` takes `CredentialFiles`. `git.commit` passes `Withheld`: a file whose new
  or old path is a credential path gets the body `FileBody::Credentials`, and git is never asked for its lines.
  A file can become a folder in the same commit. The patch request excludes changed descendants outside the
  requested paths, keeping both ends of a rename and the gitlink for a submodule. The raw path records must
  match the requested files before the viewer pairs them with hunks. The same check applies to single-file reads.
  Reviews pass `Shown`, as before, because a reviewer has to see what would land.
- **Desktop.** `viewer::folders::FolderPicker` is the list under a breadcrumb and `git::GitView` is the Git tab.
  A file chosen in the list opens as a `FileTarget::Repo` with `picked` set. `viewer::read_start`, which tabs and
  the lightbox share, refuses it when `read_from` in the answer is not the place it was listed in. A link leaves
  `picked` unset and still falls back to main.
  Both views move their selection through `listbox.rs`. `diff.rs` draws hunks and lines for `GitView` and
  `ReviewView`. `Item::Git(GitPlace)` is one saved tab per project, and `Open::Git` turns it to the history or to a commit. The
  history is read again when the project's files may have moved, while only its first page is loaded.

**Specs.** `specs.list { project }` returns the Markdown files under `spec_dir` at main's head (`SpecList`): each
file's headings with their level, text and anchor and the tasks that link each, and the links no file at main has,
under their task (`missing`). `specs.read { project, path }` returns one file's text and the commit it was read
at (`SpecText`); a path outside `spec_dir`, or one main lacks, is `NotFound`. Both read git, not a worktree, and
answer `WrongState` while `specs` is off. The app's Specs tab lists the files and headings with each linking
task's code beside its heading (`x100-app/src/specs.rs`), and a spec file opens in a file tab like any other;
the terminal's shows the same as rows and the file as text with its heading lines, found by the same parser, as
rows (`x100-tui/src/views/specs.rs`). A task's links, in its thread's header, open the file there at the linked
heading: the app opens the file's tab with the heading at the top, the terminal selects its row. Each task
view reads `specs.list` for the task and marks a link listed under `missing`. Both reload the list on entering the
tab and when tasks or the setting change. `missing` leaves out cancelled tasks. Only regular files are listed: a
symlink under `spec_dir` is not a spec. The tab, every task's links and the `Spec` filter field are hidden while
`specs` is off (`ProjectState::shown_specs`); the links stay stored and show again when it is on. The builder's MCP has one read-only `specs` tool over the two
methods.

**proposed (UI1)** Whether the Specs tab shows is one `specs.list` read, kept by
`x100_client::spec_files::SpecFiles`. `SpecFiles::due` says a read is due when what it last asked about (the spec
folder and main's last merge, `after_merge.merged`, while `specs` is on) differs from now, or when the last read
failed. The app's `MainPanel` uses the same answer for the Specs list and the tab's visibility. It reads when
it is made, when returning to the project or switching to Specs, on each project change when a read is due,
when files may have moved, and after a reconnect. When Specs appears, the selected tab stays in view.
The terminal reads when it opens a project, including at startup, on each change to the open project when a read
is due, and after a reconnect. An answer for a main that
has since moved is dropped. A commit made to main outside x100 shows at the next of these reads. A spec link
followed while the tab is hidden is held while a read is out (`SpecFiles::reading`) and opens once the read
finds files; otherwise the client says `spec_files::NO_SPECS` and changes nothing.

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
shows or folds away finished work, `S` stops or starts it; in Specs Enter opens a file or a heading's task and Esc
closes the file; in Files Enter opens a file's (or recording's task) thread and `c` comments; Esc leaves a thread. The
footer, the tab's own key line and `x100 help` list them.

## Landing on main

**Decided by the owner, 2026-12-01.** Every accepted task lands its own branch on main. There is no lead branch
in between, no project lead's branch that work passes through, and no settled ref. A task is Done exactly when its work
is on main. In the owner's words: "when workers tasks are done, that work should be merged into main or a lead's
branch that is then merged into main", then, having weighed both, "write this up and implement as an urgent
feature"; the builder recommended landing directly and the owner agreed. The owner's guiding principle: "I want
to have Tasks, Commits, Merge Requests mirror how a tech org usually works with GitHub (Issues ~ Tasks, Commits
and Merge Requests 1:1 with their git equivalents); at the same time keep the system as efficient as possible."

**Changed by the owner, 2026-12-20,** for a project that uses pull requests: its accepted task waits for its pull
request first. See [Working on GitHub](#working-on-github).

Why, from what happened under lead branches:

- T-137 was accepted into Tech's branch and marked Done; a later hand-built commit in that branch (f59ea893)
  dropped it; Tech's branch then landed on main (8670337c) and the loss was invisible, because main had never
  had the change. Accepted work could vanish inside a lead's branch.
- Lead branches drifted from main: 22 stale reports were closed unmerged in one triage, and several "land T-xxx
  on current main" tasks followed.
- A lead's landing bundled several tasks and the lead's own conflict merges, which is where hand-built trees
  hid. A landing per task is one task's diff, its deletions included.
- Each accepted task reaches main, and the after-merge install, at once, so the owner can try it the same day.

The costs accepted: a half-built epic lands piece by piece (the project lead cuts tasks as slices that each work, or
keeps unfinished UI behind a setting); there is no lead-level integration step before main, so breakage shows
on main sooner, gated by the check; and there are more landings (after-merge already waits for main to be quiet).

**A task is an issue, its branch the feature branch, its report a merge request.** A task's children are its
sub-issues. Every task a lead or a worker holds has a branch, `x100/<agent>-<run>`, cut from main when its
run's first lease starts. The branch takes main in with an ordinary merge whenever the task reaches its agent again
(a send-back, a landing that failed, the builder's reopening; `BranchRefreshed` with `from` the builder, which
is main), and a conflict there is told to the agent, who brings main in itself. The worker's completed report
opens the task's merge request: the branch's diff against main, the check (CI), and the review thread. It is
not a new record: `MergeView` and the task's report, review, check runs, landing and branch are it, so a later
GitHub or GitLab sync (T-194 to T-198) maps one to one. The review's accept, send back and discard (its Review run's, or the builder's
for the project lead's tasks) are approve, request changes and close. Done is closed as completed (landed); Discarded is closed as not planned,
with a reason that names any duplicate's survivor.

**Landing is a squash merge.** The review's accept squashes the task's branch onto main as one commit,
written by x100: "T-<n>: <title>", then the report's summary, then "Closes T-<n>", with the assignee as
co-author (`merging::landing_message`). No checkpoint or WIP commit reaches main (PRD-73); the branch keeps
its own history. Landings are one at a time per project: made ready on main as it is, checked in the project's
one lane, ruled, and landed by a fast-forward of the builder's checkout (`branches::land`), or made again on a
main that moved. A conflict sends the task back to its assignee as `MergeFailed`. A task with nothing to land,
whose branch main already has, is Done with main as it is.

**A parent's review stays a real review.** A parent (an epic or a story) is reported by its assignee once its
children are Done or Discarded (a completed report is refused while one is open, or still landing); its
report summarises what landed, and its Review run reviews what is on main for it. Accepting it closes it as
Done and lands nothing more: its children landed as they were accepted, and its own branch, a working copy of
main for its holder, holds nothing unless the holder changed something itself. Sending it back returns it to
its assignee in progress with the note; the assignee raises follow-up children under it, which land as they
are accepted, and reports it again. The thread shows each round. Nothing waits on a parent's landing. The
project lead's report on the builder's task lands nothing: what it wrote itself landed with `land`, task by task.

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
  and the totals. The incoming report lists up to five paths with totals for the rest. The reviewer opens
  the full change through `read_merge_request`. The desk fills the summary
  once the report's commit is made (`summarize_reports` in `desk/carry.rs`, `branches::change_of`). A failed
  report, one the daemon makes, and one that cannot be read have none; the reviewer is told to read the branch.
- **`coverage`** (`Vec<Covered>`): each requirement of the ask as the worker breaks it down, or a spec heading
  the task links (`spec`, its `path#anchor` with the file, never a bare anchor), with `met`, `how` it was
  checked, and what shows it: `evi_` ids (checked to exist) or a command it `ran` and its result. An entry covers
  a link in the same file whose anchor is the same, ignoring case, or resolves to the same heading on the
  caller's branch or main, so an entry `specs/export.md#prd-3-non-latin-text` covers the link
  `specs/export.md#PRD-3`. Each linked heading needs its own entry, and two files that share an anchor need one
  each. While specs are on, a `spec` that is not a
  `path#anchor` is refused. A completed report whose coverage leaves out a heading the task links is refused
  naming its `path#anchor`, as a report on page work with no recording is (`tools/coverage.rs`). An item not met
  goes through.

Both default empty, so a log from before reads as having none. The reviewer's inbox item (`pack::items`) shows
the merge request in a few lines and the coverage with what is not met first; for the two-file converter of
`review_sees_work.rs` the merge request is about 330 characters, some 85 tokens, and at the cap of 12 files about
200 tokens. The builder's `task` (MCP) shows the same. `read_merge_request` (every agent, read-only, gate
`tool.recall`) gives a task's delegator, or a delegator above it, the whole diff of the reported commit against
main (or of the assignee's branch tip before any report names one), 600 changed lines a page
(`AGENT_PAGE_LINES`), or one file at that commit, 400 lines a page. The desk reads it from the repository
before the plan (`tools::merge_request::fetch`), as it reads a report's pages. Nothing refuses an accept made
without a read: the owner said not to overanchor on it. The `review` and `report` descriptions and the agents'
guide say the rest: read the merge request before you accept, check the coverage against the ask and the spec,
send back what is not met, missing or shown by nothing, try a hard case when the work is risky, refuse a diff that
deletes work outside the task's scope, and raise work you cannot see to the builder with `cannot_see`, which gives
no verdict (see [Review runs](#review-runs)). The tools that write an
ask or a requirement (`delegate`, `task` `raise`) and the project lead's and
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
(`checks/<task>`) behind; the next daemon removes both as it starts, with the sandboxes and connections the killed one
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

**One rule says which merges wait.** `Settings.review.merges: Option<bool>`, the builder's alone (the fold
refuses it from anyone else). Unset, it follows "Ask me about". Set, it alone decides: on holds every merge, off
holds none. The gate's rule rows still rate a merge (`merge.main` Medium, `merge.branch` Low) for the record,
and the level no longer holds a merge once the setting is set. `x100_gate::assess` holds a merge by
`Settings::merges_wait` and nothing else.

Every landing is on main (owner, 2026-12-01), so the setting reads as whether a landing waits. A close that
lands nothing, as a parent's or the project lead's report on the builder's task, waits for no one: there is
nothing to review.

| Setting | A task's landing on main |
|---|---|
| unset, "Ask me about" Nothing or High risk only | goes through |
| unset, "Ask me about" Medium and up | waits |
| unset, "Ask me about" Every decision | waits |
| off | goes through |
| on | waits |

`x100-gate/tests/table.rs`, `the_review_setting_says_which_merges_wait`, holds the same table.

**The check command.** `Settings.review.check: Option<CheckCommand>`: a command for `/bin/sh -c`, the directory
it runs in, a time limit (thirty minutes unless the builder sets another, up to six hours), whether it has
the network, off unless the builder turns it on. The builder's alone. It
runs on the commit a merge would land and passes when it exits 0. It runs contained: the commit's files copied out with `git archive` under the
project's store (`checks/<task>`), a sandbox of its own made by the backend connections use, the programs agents
have, no credential, no proxy, no network unless allowed, `HOME`, `/tmp`, `PATH`, `USER`, `LANG`, `LC_ALL` and
`X100_CHECKOUT` only. Its sandbox has the commit's files read-write with a `/tmp` of its own, the programs
agents have read-only (the harnesses' installs and the daemon's `sandbox_programs`), the system directories
read-only, and a home of its own. With the network on it has the machine's network as the backend gives it
(under bubblewrap the host's own, loopback included); where `/etc/resolv.conf` is a link out of `/etc`, it is
shown that one file, read-only, so it can resolve names. It shares nothing writable with any agent's sandbox.
With the daemon's `run_without_sandbox` on, it runs uncontained, as connections then do. Standard error joins
standard output. It runs outside the project's lock, and its result
is appended only while the merge still waits for it, under the command still in force.

- **Every landing is checked.** The check runs once per landing. Workers are told the command in their start
  pack (CHECK BEFORE MERGE) and asked to run it before they report.
- **The same rule for every landing.** The check runs on the commit that would land; a pass lets the landing on
  to the gate; a failing one sends the task back to its assignee with the end of the output; one that cannot run or runs past its limit is
  the builder's to hear of in the list and not counted against the assignee.
- **A pass is reused.** A pass counts for any merge that would make the same tree under the same command, at any
  level: it is recorded again for that merge with `reused` naming the run it came from, and not run twice. The
  same command is the whole of what decides what a run means, `CheckSpec`: the command's text, its directory and
  whether it has the network, recorded with each run (round 4, after the third verification found a pass with
  the network on landing a merge checked with it off). `CheckCommand::runs` names every field of the command, so
  a new one is put in `CheckSpec` or said to be left out before the build compiles; the time limit is left out,
  since a pass ended within whatever limit it had and a run stopped at its limit is no pass.
- **What runs at once.** Landings are checked one after another in the project's one lane, each on main as the
  landing before it left it: a check never runs on a landing that one ahead of it has made stale, and the one
  waiting behind is made again on what landed before its check starts. Checks of different projects run side by
  side, up to `check::AT_ONCE` (two) on the machine, and each starts only while the machine has the room a connection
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

- In the app a task's thread says when its merge waits for the builder, with "Review the change", the dock's
  merge item has Review, Approve and Send back, and the chat's card for a check that could not run has Review,
  Check again and Send back. The review opens in a tab of its own: on the left the checks with the end of a failing one's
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
  note, `g` checks again, `[` and `]` turn pages (each named only where there is a page that way), Esc goes back. The page and the footer name only the keys that
  do something on this merge, Esc first, so a terminal of 80 columns keeps the way back in sight.
- The desktop Review section controls merge holds and the check command, timeout and network.
  It retains the stored check directory when another field changes.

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
  worker reports, its lead reviews and reports, the project lead reviews and reports, and a new merge is made ready,
  with a new diff, and checked and held as the first was.

R6a's rule that a comment on finished work reopens nothing holds: a comment alone reopens nothing; the
builder's Send back does.

**A report waits for the work it accepted.** A completed `report` is refused while a task its reporter accepted
is still on its way into its branch, since the report would carry the branch up without it; the refusal says why
it waits (its check, the builder's review) and to `wait` until the inbox says it landed. An agent with such a merge counts as at
work, so it does not retire.

**A report waits for the work delegated under it** (2026-11-29, after a real_e2e run in which the project lead reported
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
running when the builder pauses, stops work or stops everything is let end, since it holds no connection and ends by
its own limit, and its result is kept; what it calls for waits for the resume, when every merge underway is
carried on. The builder can still decide a held merge in a pause; the approved merge lands on the resume. A stop
holds connections and tasks in progress, not a merge, so a merge into a stopped agent's branch lands when decided. A
held merge whose worker was retired by a team change still lands: the merge made ready holds the work, and the
worker's branch stays. A lead with a merge on its way into its branch is at work, and is not retired.

**Crash safety.** Every step is read back from the log and git, so `merging::advance` carries a merge on from
wherever it stands, when a project is attached, when it resumes, after a check, and after Approve. A daemon killed
between Approve and the landing lands it once on the next start, since the approval and the change it is of are
one append; one killed after the landing and before its record finds the target already at the merge, or past it,
and records it once without merging again. A check whose result was not recorded runs again: a killed daemon's
check sandbox is reaped by the next daemon with the connections'. A pass recorded before the daemon
died is kept, and the merge goes on from it. An approved merge is not failed when a project is attached: it is made ready on the target as it is now,
and landed.

**Stored shapes.** `ProjectEvent::MergePrepared`, `Checked`, `MergeApproved` and `MergeRemade`,
`TaskEvent::Reopened`, `SettingChange::MergeReview` and `Check`, `Said::Check` and `Said::Remade`,
`WaitingKind::Check`, `Key::Check`, `Act::{Review, SendBack, CheckAgain}` and `InboxItem::NotMerged`. `Settings.review`
is `{ merges: Option<bool>, check: Option<CheckCommand> }`, and an approval is always written with its
`MergeApproved`, so the daemon makes a merge ready again from the change the approval records.

**Not built.** A comment from an agent on a line; a lane that orders merges into one branch by anything but the
order their checks were asked for; a number of checks at once that the builder sets.

## Working on GitHub

**decided (owner, 2026-12-20)** x100's own tasks and merge requests are tracked on GitHub, in public: "I want to start
tracking all of it in GitHub including merge requests and issues-as-tasks". Two machines build x100, each with its own
daemon and its own project, and they divide the work through that repository.

This section says how x100 supports it, for any project that turns it on. Nothing in it is built, and everything below
is **proposed**.

It keeps [Several machines](#several-machines) as decided: each daemon owns its projects and their log, and
nothing is copied between daemons. GitHub is the only thing they share. It is for one builder with several machines.
Several people on one project stays out of scope.

**decided (owner, 2026-12-20)** In a project that uses pull requests, an accepted task waits for its pull request
before it lands, and Done means that its work is on GitHub's main. This changes [Landing on main](#landing-on-main) for
those projects only, which otherwise moves the local main as soon as a task is accepted and its check passes. A
project that does not use them lands as it does today.

**The setting.** A project's `github` setting is the builder's alone: off, or on with the repository and this
machine's name there (`pc`, `mac`). It replaces `remote_repo` in a project that has it on: `remote_repo` pushes main
after every landing, with no pull request, so the two cannot both be on. A lead cannot turn either on in such a project.
Turning it on is refused, saying what is missing, unless GitHub protects the repository's main with these rules, for
administrators too: a pull request's branch must be up to date with main, and the `x100/check` status must have passed
on it. The builder sets them on GitHub. x100 reads them and never changes them. For x100's own repository the
`x100/check` rule is switched on only when this is built, since nothing sets that status on the pull requests merged by
hand until then.

**What each side decides.**

| | x100's log | GitHub |
|---|---|---|
| Who owns an issue, and whether it is open | a copy | decides |
| An issue's title, parent and labels | a copy, once linked | decides |
| An issue's body | a copy, see "Who is trusted" | decides, when its author is trusted |
| Runs, messages, reports, evidence, checks | decides | a summary in the pull request |
| What is on main | follows | decides |

**What is stored.** A task gains `issue: Option<IssueRef>` and a merge gains `pull: Option<PullRef>`. Both name their
repository beside the number, so `#12` keeps its meaning if the setting changes, and changing the repository is refused
while a task that is not finished links an issue. Both are events with defaults, so an earlier log reads as having
neither, and both get a stored-log fixture. Task numbers stay local to a project, and the issue's number is the one the
machines share. A landing commit in such a project is titled without the local number and ends with `Closes #<issue>`.

**Landing through a pull request.** It reuses [Review before merge](#review-before-merge): the candidate, the check,
and the rule that an approval is of a change. `MergeStage` gains one stage, `Published`, between a check that passed
and the landing. GitHub makes the commit that lands, as its own squash merge.

1. The reviewer accepts. x100 makes the candidate on GitHub's main and checks it.
2. The daemon pushes the candidate as `<machine>/<issue>-<slug>`, sets `x100/check` on it and opens the pull request:
   the report's summary, the coverage, the check that passed and `Closes #<issue>`. The task's own branch takes the
   candidate in with an ordinary merge, so later work builds on what was published. Checkpoints are never pushed.
3. The task waits. Its assignee's run has ended, so nothing is held open and no agent is nudged.
4. An approval names the branch's commit. One of an older commit counts only if the change against main is the same
   (`ChangeId`).
5. The daemon asks GitHub to squash the pull request, naming the commit it checked. GitHub refuses if the branch has
   another commit or is behind main.
6. The daemon fetches main and compares the new commit's tree with the one it checked. They are the same when the rules
   above hold. If they differ, the builder is told at once. The local main follows, and the task is Done.

When main moved, the daemon merges it into the pull request's branch, as an ordinary merge, and pushes that. The check
runs again, and the approval carries over if the change is the same, or is asked for again. Work done after a request
for changes is one more commit on the same branch. So no branch is ever pushed with force, the pull request and its
review stay one thread, and main gets one commit for each task.

A request for changes sends the task back to its assignee with the review, as the builder's send back does. Closing the
pull request without merging does the same. A commit on the branch that the daemon did not push stops the landing, and
the builder is told.

**Records around a call to GitHub.** Each call that changes something is recorded before it is made and again with
GitHub's answer, so a restart or a lost answer is settled by asking GitHub and never by guessing from a commit's text:

- *Branch and pull request.* The branch's name is recorded first. On start the daemon looks for an open pull request
  from that branch in the same repository, never from a fork, and adopts it. It opens one only if there is none.
- *The merge.* The pull request and its commit are recorded first. On start the daemon reads the pull request. If it is
  merged, GitHub names the commit and the landing is recorded once. If it is open, the daemon asks again, which is safe
  because the request names the commit.
- *A comment.* It carries the id of the record it came from, so one already posted is found and not posted twice.

**Comments that count.** Claims, releases and approvals have a fixed form, which is read only from a comment's first
line. The daemon alone writes them, from the builder's own action or from the review stage. Both machines can post as
the same account, so an agent's words must never pass for one: every comment that carries an agent's text starts with a
fixed line naming the agent, and the text comes below it.

- *An approval* gives the machine, the verdict and the full commit. GitHub does not let an account approve its own pull
  request, so it is a comment. It counts only from a trusted account and from a machine other than the one that opened
  the pull request, except as "When the other machine is away" says. A GitHub review by a trusted account counts too,
  so the builder can approve on the site.
- *A claim* gives the machine. Of the claims made since the last release, the one with the lowest comment id holds the
  issue. The loser removes its own label and says that it let go. The comments decide, and the label is only for
  people. The daemon reads them again before it cuts the branch. An edited claim no longer counts, so a machine that
  finds its own edited claims again. A deleted one is a release.
- A claim does not expire by itself, since a machine that is off has not let go. Only its holder or the builder
  releases it.

**When the other machine is away. decided (owner, 2026-12-20)** A machine may land its own pull request when the other
is unreachable, without asking the builder each time, after a review by a fresh agent on the same machine. The owner
chose this over asking each time, which was recommended. **proposed** How:

- *Unreachable* means silent on GitHub. The machine has asked for a review, and the other has written nothing anywhere
  in the repository, neither a comment nor a push, for the whole wait. The wait is a project setting, two hours by
  default. It runs from the request or from the other machine's last sign, whichever is later, so a machine that is
  only busy can hold its review by saying so. When GitHub itself cannot be read, nothing is known about the other
  machine and the wait does not run.
- *The fresh review* is a run of its own (`RunPurpose::Review`) by an agent that neither wrote nor planned the change.
  It gets the issue, the pull request with its comments, and the code, and not the author's thread. It reads the whole
  change against main, deletions included. If the other machine had asked for changes before it went silent, the
  review says for each point how it was settled, and one that was not settled stops the landing.
- *The record* is a comment in the approval's fixed form, marked as a stand-in: the machine, the machine it stands in
  for, the verdict, the full commit, when the review was asked for and the other machine's last sign. Below the fixed
  line come what was read and run, and what could not be checked here, such as the other platform. The log holds the
  same as an event, so a stand-in is never counted as the other machine's approval.
- *The landing* is the same as any other: the check passes on the exact commit and GitHub makes the squash merge. Just
  before it asks, the daemon reads the pull request again. If the other machine has written anything since, the landing
  stops and waits for its review.
- *The review after the fact.* The pull request gets the label `review-after`. A machine that comes back lists the
  merged pull requests that carry it, oldest first, and reviews each before it takes new work. It reads and runs what
  the stand-in could not, posts its verdict there and removes the label. A fault it finds becomes an issue and a new
  pull request. What landed is not undone by itself. The builder sees which landings still wait for this.

**Who is trusted.** On a public repository anyone can write an issue or a comment. Only accounts the builder lists give
x100 an instruction: an approval, a claim, a change to an issue. The list starts with the account that is signed in.
Text from anyone else is shown to the builder as theirs and never enters an agent's pack or inbox. An issue by someone
else becomes a task only when the builder takes it, and the task keeps the title and body as they were then. The author
can still edit them on GitHub: such an edit is shown to the builder beside the kept text, and reaches an agent only if
the builder accepts it.

**What is sent out.** The daemon talks to GitHub, with the builder's own `gh` login, as it does today. No agent pushes
or holds a token. The builder's setting is the standing yes for the project's issues, branches and pull requests, and
for merging one that is approved. Everything else an agent wants to send still goes through the [Gate](#gate). Before a
text leaves for a public repository, it is checked for credential values and for paths of this machine, and one that
has either is held for the builder. Task threads are never sent.

**Staying in step.** The daemon fetches main when the project opens, before it cuts a task's branch and before it makes
a candidate. Issues and pull requests are read on a schedule while something waits on them, and no process is kept for
it. A failure to fetch, push or read is shown to the builder with its reason, and the work waits. Today's sync only
writes such a failure to the daemon's log.

**Cases it must hold for.**

| Case | What happens |
|---|---|
| Main moves between the approval and the merge | GitHub refuses. Main is merged into the branch and the check runs again. |
| The daemon stops after the merge and before its record | On start the pull request says it is merged, and by which commit. Recorded once. |
| GitHub merged, and its answer was lost | The same, without a restart. |
| Two machines claim one issue at once | The lower comment id holds it. The other lets go before it cuts a branch. |
| The pull request is closed by hand | The task goes back to its assignee, saying so. |
| The pull request is merged by hand | Recorded as landed, with the person who merged it. The builder is told if its tree differs from the one x100 checked, as in step 6. |
| The branch is deleted by hand | The daemon pushes it again from its own copy, while the task still waits. |
| GitHub cannot be reached for a day | Running work goes on. Claims, pull requests and merges wait, and the builder sees since when. |
| A stranger posts a comment in the form of an approval | Shown to the builder as theirs. It approves nothing. |
| An issue is renamed on GitHub while its task is renamed here | GitHub's title wins, and the builder is told what it replaced. |
| Two tasks here link one issue | The second link is refused, naming the first task. |
| The other machine is silent for the whole wait | A fresh agent here reviews, and the pull request lands with the label `review-after`. |
| The other machine comes back during that review | Its own review is waited for, and the stand-in does not count. |
| The local main has commits that GitHub lacks | Landings stop and say so. It is never reset, rebased or pushed over. |

**The order of work.** The stored links and the GitHub calls come first, then landing through a pull request, and beside
it issues, claims and the trusted accounts. Before any of it, one trial on a scratch repository confirms what this
section assumes of GitHub and has not been tried: that the rules on main hold for an administrator's own request, and
that the squash commit's tree is the branch's. Making that repository needs the owner's yes. Tests run on the fake harness with a stand-in for `gh` and a local bare
repository as the remote, as the sync's tests do today, so none touches GitHub.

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
  every accepted task lands on main whoever accepted it) as `AfterMergeRecord::merged`. Commits that reach main
  outside x100 (for instance pushed or pulled from another machine) are not picked up automatically; the wording
  says so plainly, and `projects.run_after_merge` (MCP `run_after_merge`, `x100 after-merge run`) runs the command
  on main's `HEAD` whenever needed. The project's loop looks on each merge, each run's end, each
  change to the setting and when its `ProjectRoutine::AfterMerge` job fires: when main is owed a run (its newest
  recorded merge is neither the commit of the run under way or of the last that ended other than lost, nor an
  ancestor of that covered commit) and has been quiet for
  `quiet_for` since that merge, it appends `AfterMergeStarted` and starts it; before then it schedules the job for
  that moment. So merges while one runs, or within `quiet_for` of each other, are covered by one run of the
  newest, an older recorded merge never replaces a newer covered commit, and one run is under way at a time; the
  fold refuses a second start while one runs. Merges are never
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
  builder clears the command. The project lead is told in the same commit (`InboxItem::AfterMergeFailed`: the
  commit, the outcome and the last 60 lines within 4 KiB), so it can have the code fixed, and the next merge runs
  the command again. A run that passes wakes nobody, nor does a lost one that main is owed again.
- **Where it shows.** One Log line at each start and end; the builder's MCP `settings`, the app's Project card
  and the terminal's Settings tab show the command and its last run, read-only in the app and the terminal for
  now; `x100 after-merge` shows, sets, clears and runs it.

## Release pipeline

**proposed (2026-12-18, #5)** The project's release pipeline is an ordered list of stages, each a `Stage` of
name, command, `StageEnvironment` (`development`, `staging` or `production`, by purpose) and `needs_yes`. It is
`Settings::pipeline`, with a serde default and skipped when empty, so every stored settings value and each
`SettingChanged` event written before it reads as an empty pipeline. Only the builder sets it: `SettingChange::Pipeline`
goes through `projects.change_setting` (MCP `change_setting`, `{"pipeline": [...]}`; `x100 pipeline add` and `clear`
append to or replace the list the same way), which checks it with
`pipeline::check_pipeline` before it is taken: a non-empty name and command, no space at either end of a name and no
control character in it, no NUL character in a command, names unique, and `after-merge` reserved. Refusals are
`rejected` with the reason. The fold refuses it from any actor but the builder (`Corrupt::BuildersOnly`, with the
other builder-only settings) and replaces the list whole; an empty list clears it.

`Settings::stages()` is the one reading of it: the after-merge command, when set, comes first as a stage named
`after-merge`, in the development environment and with no `needs_yes`, then the pipeline's stages in order. A command on
the host asks the builder when it is set, not before each run, so it reads as asking nothing here. The after-merge command keeps its own setting, its own events and its own runs, so a project with only
that command behaves as before. A stage names its environment by purpose, not by id, so a stage whose purpose has
no environment yet is kept as it is; nothing resolves the purpose until a stage runs. No stage runs yet. When one
does, its output will be cut of every credential value the vault knows, as the after-merge output is.
Stored shapes: `SettingChanged(Pipeline)` is a new stored shape with its fixture in `scripts/save-stored-log.sh`
(scenario `pipeline`); the 0.1.0 log and every `AfterMerge` event and record are read as before.
The builder's `settings` shows the stages in order, with each environment's purpose and whether it asks.

## What needs the builder, pause and stop

**decided (owner, 2026-11-17)** One view, across projects, lists what waits for the builder: held actions,
questions, merges to review, budgets reached and agents stuck. The desktop notifies when something is added. The
builder can pause and resume a project, and stop an agent, a task or everything, and nothing is lost by either.
The rest of this section is the design as built in R8, **decided (owner, 2026-11-28)**: the owner kept R8's
choices for pause, stop and the list as built.

**decided (owner, 2026-12-10; K6c)** The one view is gone. What waits and is not a held action, a merge to review
or a question (which the dock settles) is a card the daemon writes into the project's lead thread, in time order,
and settles in place. The dock is unchanged. Stored shapes changed with no migration.

**One derived list.** `ProjectState::waiting()` in `x100-core` gives what waits in one project, oldest first,
worked out from the folded state alone. Nothing about the list is stored, so a log an earlier build wrote shows its
waiting items too. Each item has a kind, the record it concerns, since when, and what the builder can do about it
(`Act`). `Key` tells two items apart across changes, so an item still waiting is the same item. Each kind leaves by
a fact of the log, never by a mark the builder sets.

Items sort by since when, then by key. Questions are the exception: they keep the order the project lead asked
them, which is their order in the chat, when two have the same time or the clock was set back between them. A
question sorts at the latest time of any open question asked up to it, so the order of everything else is by time
and key alone, and a new question never moves what already waits. `since` still says what the clock read.
`Waiting::sort_oldest_first` is this order for `waiting()`, `x100_client::waiting::open` and `inbox`, where it
holds for each project's questions.

| Kind | Made from | Leaves when | The builder can |
|---|---|---|---|
| Held action | An action in Held. | It is approved or denied. | Approve, Deny |
| Merge to review | A held action whose request is a merge, held as the project's review setting says (R7). | It is approved or sent back. | Review, Approve, Send back |
| Check could not run | A merge into main whose check command could not run or ran past its limit (R7). | The check runs again, the merge is sent back, or it is made again on a main that moved. | Review, Check again, Send back |
| Question | The project lead's message to the builder that asks a written question and calls for a reply, or a message with an explicit structured question when question cards are available. Each is its own item, however many are open. | The builder answers it with a message in reply to it. Which one a message with no id answers is in [Decision cards](#decision-cards-prd-94); a new thread answers none. | Answer |
| Usage limit reached | The project's budget stops turns. | The builder raises it past what was used. | Allow as much again |
| Stuck: no room | An agent waits for room and only a setting clears the wait: nothing it may run on is allowed, or nothing runs in its effort range (`RoomWait::Setting`). | Room is found, or the wait's reasons come to something that clears by itself or is an item of its own. | Look at the agent |
| Stuck: waited too long | An agent that still waits for room after its wait's deadline fired, or after the watchdog told the agent of its parent run of the wait. Nothing is given up: its tasks stay in progress with it (the owner's rule of 2026-12-01, infrastructure never fails a task). Not listed while it is listed as "no room". | Room is found and its wait ends. | Look at the agent |
| Stuck: connections failed | An agent whose connections failed three times running, so the daemon holds it, with what reached it still unread and nothing new since (word of its own turn failing is not new). It names the count, the task the last lease was on, the last failure in the daemon's own words, and when the daemon tries it again. Its task stays with it. Not listed while a connection of its tries again. | A turn of its ends, or anything new reaches it, which has it try again. | Look at the agent |
| Stuck: given up | A task reported failed: by its assignee, or by the daemon for it after the turns without progress. Not a reflection, whose failed report closes it in the same append. | Its Review run reviews the report; for the builder's own task, the builder writes to the project lead after it. | Look at the agent |
| Stuck: cannot see the work | A Review run said with `cannot_see` that it cannot see the work it reviews, and its run is open: the task, the Review run and the reviewer's words. | The builder answers it: `tasks.look_again` gives the same Review run a new input, or `tasks.review` decides the task, which closes the run. | Look again, Approve, Cancel, Look at the agent |
| Stuck: unanswered | The project lead is idle, or holds only a reflection and is idle or waiting in it (R6a's reminders count a reflection as no work of the builder's), and is out of reminders (R6a's `Unanswered`), with messages of the builder's it was reminded of still neither answered nor taken up. A log from before the reminders holds none, so its old messages are never brought up. | It answers them or takes work up, or anything new reaches it. | Answer, Look at the agent |
| Stopped | A stop of the builder's. | The builder starts it again. | Start again |
| Paused | The project is paused. | The builder resumes it. | Resume |
| Harness | A harness a project allows is blocked and needs the builder: no login, its program gone, or a key refused for longer than the daemon's tries last (`KEY_REFUSED_LIMIT`, a quarter of an hour). The daemon's, listed once and in no one project. Its words say what to do outside x100, such as signing in again with `/login` in Claude Code. | A try of the daemon's works (a turn on the harness completes), the builder gives a credential (for a refused key), the daemon finds the harness again, or no project allows it. | Nothing: the daemon tries it by itself |

The project's budget is the builder's alone (owner's plan of record, 2026-12-05, section 18.1 point 1; a lead's budget, which the
project lead could set as well as the builder, decided 2026-11-11, is gone with lead budgets). Both clients show tokens and no dollar amount. The card's
button, Allow as much again, sets the budget to what was spent plus the old limit (`waiting::press`). The MCP's
`change_setting` takes an exact amount.

Three things are kept by the fold for the list and derived from stored events: which of the builder's messages
the project lead was reminded of, and two times: since when the budget has stopped
turns (`budgets_reached`), and since when each agent has waited for room (`room_wait_since`). The first is
taken when the line first stops after a charge or a setting, so a log from before R8 gets it from its `Charged`
events.

What is not listed, and why: work queued for a usage window, the machine's room, a login's cap or a cool-off
starts by itself when that clears and needs no decision; the usage view shows it.

A failed report on a task an agent delegated is listed too (T-210): it waits for its Review run's verdict, and a
review that never comes no longer hides it. The delegator's start pack lists it under open business,
with the reason and that its Review run decides it.

**Cards in the lead thread (K6c).** `waiting()` still says what waits; the store makes the cards from it. A
kind is a card when `x100_core::need::is_card` says so: every kind but `Held`, `Merge` and `Question`, which stay
in the dock. A card is a lead-thread item of kind `need` (`ItemBody::Need`), author `x100`, whose `Need` holds the
`Waiting` it shows (its kind, its key, its since and the acts its buttons offer) and, once settled, `Settled`:
when, by whom (`Actor`) and how (`How`). The item's time is the need's `since`, its agent and task ids are the
need's, and its id is `need:<n>`, numbered in the order the cards were written.

- *Written in the same commit as what raised it.* `EventLog::commit_with_items` applies the events, asks the fold
  for `Folded::needs` (a project's `waiting()`), and compares the card kinds with the open cards it keeps
  (`x100-store` `needs.rs`, `Cards`, loaded from the lead thread's open `need` rows the first time). A need with
  no open card gets one; an open card whose need changed (a count, an error, a time to try again) is written
  again under the same id; an open card whose need is gone is written settled. All of it goes in the transaction
  that appends the events, so a card is never ahead of or behind the log, and a crash loses neither.
- *In place.* An open card is stored with `streaming` set, which lets the same row be written again; a settled one
  without it, so a settled card is final and its position never moves. A need is open while its key is open, so
  one key has one open card, and a second commit of the same need writes no duplicate.
- *How it was settled.* **proposed (K6c)** `need::settled` reads the events of the commit that ended it, in
  order, and takes the first that answers the need: `StartedAgain` for a stop (Started again), `Resumed` for a
  pause, a budget setting for a budget (Budget raised), `AfterMergeFinished` (Ran again), a message from the
  project lead to the builder for "unanswered" (Answered), `LookAgain` delivered for "cannot see" (Looked again),
  `Checked` or a new `MergePrepared` for a check (Checked again), and for a need tied to a task, a review of it
  (Approved, Sent back or Cancelled) or its merge or cancel. Anything else is Cleared. By is the actor of that
  event, or of the commit's first event, or the daemon when the need ended in a commit of the daemon's own.
  Which event answers which need is the event type's (`need::Answers`): no daemon event answers one. A check run
  again or an after-merge command run again is the daemon's event, so its card reads "by x100" even when the
  builder pressed the button; an unanswered card closes when the builder's message reaches the project lead,
  so it reads "Cleared by you". Both are known and left as they are.
- *A daemon-wide need.* A blocked harness is the daemon's, in no one project's `waiting()`. Each project's loop
  in `x100-orch` follows the daemon's log and, at start, on each daemon event and on a change of what the project
  allows, sets the project's outside needs with `EventLog::set_outside_needs` from `DaemonState::waiting_on`
  (the harnesses that project allows). The store syncs them with the project's own, so the harness card is
  written in each project it holds up, and when a try works it settles in all of them, by the daemon, as Cleared.
  When the store first reads a project's cards (`needs::load`, once per open log), it takes the open harness
  cards as the outside needs it last had, so a commit of the project's own before the loop has read the daemon
  (a restart's, a client's) keeps them open, and only a real change of the outside needs settles one.
- *What the clients do with them.* A card is a lead-thread item like any post, `Block::Need` in `thread::View` and
  `thread_view::Item::Need` in the clients, which draw it with its buttons, or with how it was settled and none.
  The lead chat is not the lead thread as stored: `interleave_lead_chat` puts the lead thread's posts between the
  project lead's run rows by time or where the lead wrote them. Then while an earlier run of the lead is not read yet it holds back the posts
  older than the rows it has, so they come in with that run. It never holds back an open card. An open card
  older than every row read is drawn first. The app shows the lead chat, not its
  first-run screen, once a project has an open card, though the builder has not written yet. Cards are not
  searchable yet: their stored search text is empty.
  A button does what the old list did (`x100_client::waiting::press`): Review and Look at the agent
  open the place (`waiting::go`); the others call the method that settles the need. The terminal
  interface reaches them from the card's row, Enter for the first that opens a place and Alt with a letter for
  the rest (**proposed (K6c)**). `needs.open` (`OpenNeeds`) returns a project's open cards, for the MCP's
  `inbox` and `x100 waiting`.
- *Desktop attention.* The project row and the Lead header use one palette for work, attention and inactivity.
  The compact Lead button carries the same orb and tooltip in place of a second heading. A native web view
  hides when its pane is covered by a model or attachment picker and returns when the picker closes.
  An open card or dock item that needs the builder turns the orb yellow even while agents work. The Lead
  header uses the lead's activity and needs that apply to that agent or the whole project. The sidebar orb
  reveals the first open card that needs attention or the dock. A harness alert can be acknowledged in the
  desktop app. An acknowledgement affects the orb and desktop reveal. The card retains its recorded state,
  and the daemon, terminal and MCP continue to see the open need.
- The start pack does not carry cards (`pack::entry_line` skips them): the project lead hears of each need by its
  own notices, as before.

**A wait for room needs the builder only when nothing would clear it by itself** (proposed R8, round 2). The
router gives one reason per candidate, so a harness the builder disallowed, an ordinary setting, puts
`NothingAllowed` in every wait. Whether a wait needs anyone is a question about all its reasons together, asked
in one place, `RoomWait::of` in `x100-core`, which the orchestrator (who is told, and the deadline), the Usage
tab's queue and this list all go by:

| The reasons hold | It comes to | Listed |
|---|---|---|
| a budget, whatever else | `Budget`: every candidate fails rule 7 alike until it is raised | as the budget item |
| a capacity reason, and no budget | `Queued`: a candidate behind it starts once it clears | no |
| a blocked harness, and none of the above | `Harness`: the builder mends it | as the harness item |
| only nothing allowed and no effort in range | `Setting` | as "Stuck: no room" |

**Blocked harnesses.** **proposed** (R8, round 2; auto-retry decided by the owner, 2026-12-02: "This should auto-resolve inside of
x100 - remove the 'Try again' button.") A connection that fails in a way every connection of its harness would blocks the
harness for every project at once, instead of cooling it off: a refused key (the provider's 401 or 403, or a
login it refuses), a refusal for payment (the provider's 402, or Claude Code's `billing_error`), no login to run
on, or the program gone from where the daemon found it, which a connection tells apart even when the sandbox wraps
its command line. Such a failure is `Failure::Unusable` for a start, or the provider's `KeyRefused` or
`PaymentRefused`; `Failure::blocks` says which, and none counts toward the three failures that hold an agent,
since nothing about the work failed. Codex's app server gives a 402 no error code of its own ("unexpected status
402 Payment Required: ..."), so its classifier reads the status from the message.

*The log.* One line per change of state, none per try. `DaemonEvent::HarnessBlocked { harness, why }` when the
harness becomes blocked or its reason changes; a try that fails the same way records nothing.
`HarnessStillBlocked { harness }` when a refused key has lasted `KEY_REFUSED_LIMIT`, which tells the builder.
`HarnessUnblocked { harness }` by the daemon, one line per harness it clears. What each path clears:

- A turn that completes on a harness (`x100_router::unblock`): that harness's own block, whatever its reason, and
  every block on its login whose reason belongs to the login (a refused key or payment, no login), even when its
  own harness was not blocked. A missing program on another harness of the login stays.
- A credential added, replaced or given a new scope: every refused key or payment on every harness
  (`Blocked::mended_by_a_key`), since the log cannot say which credential is which harness's.
- An edit to a harness (`HarnessUpdated`): that harness's block alone, whatever its reason. An edit may point the
  harness at another login, so it proves nothing about the others on the old one; when the harness is still on
  the same login, its next try that completes clears them.
- A rescan that changed what it found (`MachineHarnessesSet`): every block.
- A change to the login files clears nothing by itself: it brings the next try forward to now.

*The login.* **proposed** (2026-12-10, from the Fourier end-to-end run, where the machine's Codex login was out of
credit and every new agent paid two failed Codex launches, one per model, before it reached Claude Code.) A block
whose reason belongs to the login (`Blocked::holds_the_login`: a refused key, a refused payment, no login) is
recorded for every harness whose account (`Account::of`) is that login, so the router passes the login over for
every agent at once, and a turn that completes on any of them clears them all (`x100_router::block` and
`unblock`). A block already there for a missing program is left as it is. A missing program blocks only its own
harness. The builder's list shows one item per login, naming the harness and the login's directory.

*A refused payment.* The builder sees a payment refusal at once. The warning names the provider account or
login, says it was refused for payment (out of credit or HTTP 402), gives the recovery steps and says when the
daemon tries again. Agents can use other working connections if the project allows any. Its tries wait
`PAYMENT_REFUSED_WAIT`, an hour, every time, where a
refused key waits 10 seconds doubling to 5 minutes (`Blocked::retry_floor`). It is cleared by the paths under
*The log*: in practice by the hourly try, or the next try after the builder signs in again, since a change to the
login files brings the try forward to now, or by a credential added or replaced. A refusal from a connection whose
login file was replaced since it started, which read the login before the builder signed in again, blocks
nothing, for a refused payment as for a refused key (`end::refused_on_a_replaced_login`). Codex's 402 is read
from its message only when its error code says nothing, so a structured 429 whose text mentions 402 stays a rate
limit. A failure that may not repeat (a crash, a stall, a 5xx, a rate limit) is no
block: its agent fails over to its next connection as before, cooling off the model where the provider said so,
and the next agent may try the same harness.

*The tries* (`x100-orch`'s `retry`). The router's rule 3 skips a blocked harness, with the reason
`HarnessBlocked`, except for one connection at a time the daemon lets start on it when its try is due
(`Occupancy::allow_trial`, chosen under the fleet's lock so no two projects take it). The first try is 10 seconds
after the block, and each that ends without a completed turn makes the next wait twice as long, up to 5 minutes.
The schedule is the running daemon's alone; a daemon started again tries each block in its log from the start.
A try costs no model tokens: a refused login fails before the model runs. No harness offers a check that proves
the provider accepts a login without a request: `claude auth status` reads the local file, and a check that
refreshed the token would be one more process spending the shared refresh token, which is what refuses connections
(below). So the try is the next turn that needs the harness. A change to the harness's login files, by `stat`,
as signing in again makes, brings the next try forward to now. The daemon ticks every 2 seconds on the real
clock, and after `daemon.set_clock` on the fake one.

*Why 10 seconds to 5 minutes, and 15 minutes.* A refused login is most often one a connection read just before
another process refreshed it, which a connection started a moment later gets past, so the first try is soon. A login
that needs signing in again stays refused, so the waits grow to keep the failed starts few, and 5 minutes is the
longest the builder waits for x100 to notice a sign-in it could not see in the files. A quarter of an hour is
seven tries: past any refresh race, so what is left needs the builder.

*The builder.* A refused key is not listed while the tries go on, so a refusal that clears needs no one. Once
`HarnessStillBlocked` is recorded the harness is listed, which notifies the desktop, in words that say to sign in
again (`/login` in Claude Code) or replace the key in Credentials. No login and a missing program are listed at
once, since only the builder mends them, and are tried the same way. A harness item has no act: the next try
that works clears it.

*Why logins were refused (2026-12-02).* A sandbox binds each login file by what its path names when the connection
starts, and keeps that file for the connection's life. The builder's own Claude Code refreshes its OAuth token by
writing a new `~/.claude/.credentials.json` and renaming it over the old. A connection started before then still
reads the old file, whose refresh token that refresh spent, and when its access token runs out its own refresh
is refused: Claude Code says "Login expired · Please run /login", which reads as `KeyRefused`. A connection started
after reads the new file, which is why "try it again" always worked at once. A contained connection keeps the
device and inode of each login file it was shown (`sandbox::ShownLogin`); a refusal after the builder's file was
replaced does not block the harness, and the agent's next connection reads the current file. A refresh the connection
made itself is written in place and replaces nothing. The builder's Claude Code and the connections still take
different refresh locks (`~/.claude.lock` and the login's shared `login.lock`), so they do not wait for each
other; with each connection reading the file as it is at its start, that costs at most a connection's refused turn.

The item is the daemon's, listed once, while any project allows the harness.

**Nobody working and nothing listed.** Every way an agent can be left idle or waiting with no connection of its own,
and why the builder is not needed or which item says so:

- *A wait for room past its deadline.* **decided (owner, 2026-12-01): infrastructure never fails a
  task.** "Room" here is anything a lease waits for before it is granted: a budget, capacity (connections,
  memory, disk or a usage window), a harness that is blocked, or a setting that allows
  nothing, as `RoomWait::of` sorts them. The deadline (`ProjectRoutine::RoomWaitDeadline`, the daemon's default wait past the expected
  start) gives nothing up: the agent goes on waiting with its tasks in progress and is tried again whenever
  capacity changes, as any waiting agent is. Its firing marks the wait, which is listed as "waited too long"
  with its reasons until room is found. The delegator was told when the wait began (`InboxItem::NoRoom`,
  for a wait that needs a decision), and the watchdog tells it again while the wait lasts. For the project lead the
  chat says so: "The project lead has waited for a connection past its deadline: ... Nothing is given up". The
  builder's message is never dropped: it is read by the project lead's next lease. Before 2026-12-01 the deadline
  reported every open task of the agent failed (with a `TaskFailure` variant for the wait) and left it idle: a worker queued
  behind a weekly usage limit lost its tasks. No stored log held such a report, so the variant is gone.
- *An agent whose connections failed three times running*, on a task or not. Nothing is reported: "connections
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

**Across projects.** The clients get the open cards and dock items from the states the events subscription holds
(`x100_client::waiting::open`, which takes a project's `waiting()` and the daemon's harness needs that project
allows; `waiting::Open` keeps the counts and says which items are new since it last looked, none on its first).
The terminal shows the count. `waiting::inbox` lists every project's open items for the MCP's `inbox` and
`x100 waiting`. It reads the open cards from `needs.open` and the dock's items from the fold, oldest first.

**Desktop status and acknowledgement.** **decided (owner, 2026-12-16)** Idle projects have no indicator.
Active work shows a monochrome spinner that interpolates between several shapes. Reduced motion
holds it still. A yellow attention button takes priority and opens the oldest relevant card or the dock.
A warm connection alone is idle. The chat header uses the thread title and shows run details on hover.
The Projects
heading has a New project button.

A harness block's occurrence is the daemon event sequence of its first block or the latest change of reason.
Connections blocked on the same login share the occurrence. A retry with the same reason keeps it, including
when an edited connection rejoins a login that is still blocked. Recovery drops it. The chat card carries
the occurrence in its waiting kind, including when the store updates the existing card in place. The desktop
keeps an acknowledgement per project and occurrence in its local config. The card, both orbs, navigation and
notifications use the same acknowledgement rule on the folded state. A notification is issued at most once
per project and occurrence while the app is open. The button is tied to the occurrence it showed.

After lag or a disconnect, the lead thread subscription resumes from the last position received. The
subscription result refreshes positions previously seen open from the same snapshot as the backlog. The
client applies the refreshed rows before the backlog and live notices so it sees in-place changes and
settlements.

**The notification.** The desktop app uses `notify-rust` 4.19, which GPUI's tree already holds: D-Bus's
`org.freedesktop.Notifications` on Linux and the notification centre on macOS (built there by hosted CI only;
not verified on macOS). The app sends one notification for each item added while it is open, from a thread of its
own since the call is a D-Bus round trip. None is sent for an item that waited when the window opened, for one in
the project the builder is looking at in a window that has the focus, or with notifications off. Off is a daemon
setting, `DesktopNotifications(bool)`, on by default, kept in the daemon's log with the rest so every window reads
one value; the daemon settings page turns it on and off. A process started with `X100_DESKTOP_NOTIFICATIONS=off` sends
none at all, whatever the setting: every script that starts the app for a capture sources `screenshots/lib.sh`,
which sets it, so a capture never reaches the session bus it inherits, the builder's own desktop; a script that
shows notifications asks lib.sh for a bus of its own. A test reads the scripts and fails on one that starts the
app without lib.sh. Tests in-process give the window a notifier of their own. Where no notification service answers, nothing is shown and the
app logs why and the sidebar still shows each project's status. The terminal interface shows the count on its
projects list and sends no system notification.

**Pause.** `ProjectEvent::Paused` and `Resumed`, the builder's alone. While a project is paused:

- No turn starts and no lease is granted: the turn loop starts none, and a
  warm connection is not given a turn.
- A turn already running is left to end. Interrupting it would lose what its connection held in its context and its
  items would go to a new connection; the builder who wants it ended now stops it instead.
- The job clock fires only the end of a warm period, since that starts no turn and follows the provider's cache,
  which keeps real time. Every other job waits: a wake, a scheduled delegation, a wait's deadline, a wait for
  room's deadline.
- The builder can read everything, comment, answer and decide held actions. What reaches an agent waits in its
  inbox, so a builder's message is there for the resume.
- A usage window that resets frees capacity as ever; the project's queued agents start in their order once it is
  resumed. A held action has no timeout of its own, so a pause changes nothing for it.

On `Resumed` the fold moves every deadline still to come, a wait's and a wait for room's, later by the part of the pause it lived through: the pause's length, or for a job scheduled during the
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
its card shows it. The stop is in the log before anything ends, then:

- Every live lease of a held agent ends at once, a turn in progress with it, recorded as
  `Stopped(StopReason::StoppedByBuilder)`. A process that ignores the polite end is sent SIGTERM and then SIGKILL
  by its supervisor, three seconds apart, so the stop never waits on it.
- The desk refuses every call of a held agent from the moment the stop is recorded, so a call between the record
  and the lease's end takes no effect.
- Its work stays: a worker's commits on its branch, and its uncommitted changes in its worktree, which is left as
  it is. The lease's end checkpoints the worktree to `refs/x100/checkpoints/<agent>` as every end does, so a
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
- Stopping the project lead is allowed and holds it and everything under the builder's tasks it holds. It reads
  nothing the builder writes until it is started again: the messages wait in its inbox. The same append puts a
  notice in the chat saying so and how to go on, besides its card (proposed R8, round 2).

`ProjectEvent::StartedAgain { target }` lifts the stop: the same agents carry on with the same tasks, each run on
its next lease, which takes its work over with the cause "stopped by the builder". To hand the work to someone
else, the builder tells the delegator, which was told of the stop and can delegate the work anew; nothing else
changes who holds a task. A daemon killed after the stop was recorded and before its connections ended starts
again with the stop in force; its connections died with it and their leases are recorded as failed by the
restart, and nothing starts for the held agents.

**Stop everything** (`daemon.stop_everything`; **proposed (K6c)** on the daemon settings page, and X twice on the
terminal interface's projects list) pauses every project not yet paused and ends every connection of every
project at once, turns in progress included. Every project's halt is sent before any is waited on, so connections end
side by side. To start again the builder resumes each project; each interrupted agent takes its work over on its
run's next lease.

**Reflection under pause and stop** (proposed, where R8 meets R2). A paused project starts no reflection, by any
trigger or by Reflect now, since a reflection is work the project lead would take up on resume with what it knew then.
The schedule's job is held like every other job and fires once after the resume, so a schedule that fell due in
the pause reflects once then. The builder's task accepted in the pause (a turn left to end, a merge the builder
approves) starts none: its signals stay new and are
given to the next reflection, by the next trigger or Reflect now. Reflect now while paused is refused, and the
builder is told the project is paused and to resume it first. A reflection is a task of the project lead's, so stopping
it holds the project lead, as stopping any task holds its assignee, and stopping the project lead or everything ends its connection
like any other; the reflection stays open with its signals, and starting it again, or resuming, has the project lead take
it over on a new lease and carry on. While a stopped reflection is open no other starts: the stop's card has
"Start again", and Reflect now is refused naming the stopped reflection and saying to start it again, which is
the way out.

**The project lead's first turn under pause and stop.** A first message written in a pause is held like any turn
and starts on the resume. The rating that used to be asked before it (proposed, 2026-11-18) is dropped (owner's
answer Q8, 2026-12-08). A harness the builder allows that is blocked (a refused key, a login needed, a missing
program) counts as one that cannot run now, as a cool-off does: the project lead's wait is the harness's
(`RoomWait::Harness`), the Log says "No connection fits Project lead: <harness> is blocked until a try of it
works", and the chat says the project lead is waiting and names the harness.

**The gate.** Pause, resume, stop and start again are methods of the builder's protocol. No tool an agent is given
reaches them, and the tool catalogue's test holds that no agent tool is named for one.

**Stored shapes.** `ProjectEvent::Paused`, `Resumed`, `Stopped(Stop)` and `StartedAgain { target }`,
`InboxItem::Stopped { task }`, `StopReason::StoppedByBuilder`, and the daemon's `DaemonSetting::DesktopNotifications`
are new variants, which no earlier log holds. Round 2 adds `DaemonEvent::HarnessBlocked` and `HarnessUnblocked`,
`Incompatible::HarnessBlocked`, `Unfit::HarnessBlocked` and `Failure::Unusable`, new variants too: an earlier log
cooled a refused key off and tried it again, so whether it was mended since cannot be read from it, and its
harnesses are not blocked. `DaemonEvent::HarnessStillBlocked` (2026-12-02) is a new variant: a log from before
it reads as before, and a key it holds refused is not listed until it has lasted the limit with this build, or
is cleared by its first try that works. `ProviderFailure::PaymentRefused` and `Blocked::PaymentRefused`
(2026-12-10) are new variants, which no earlier log holds. The builder's `HarnessUnblocked` lines in an earlier log read as they
did. "Waited too long" and "connections failed" are derived from events every build wrote (a
deadline job's firing, the failures), so an earlier log shows them too. `Project.paused` in the folded state defaults to not paused, and
`DaemonSettings.desktop_notifications` to on. The fold's two maps keyed by an enum are written as lists of pairs
in a snapshot, since JSON keys are strings. K6c adds the thread item kind `need` (`ItemBody::Need`), with no
migration (the owner's rule of 2026-12-05).

## Scheduled jobs

**decided (owner, 2026-11-11)** The daemon runs scheduled jobs of its own. A job can wake an agent, and an agent
can wait for one.

**proposed** A job is a record in its project's log, or in the daemon's log for a routine that belongs to no
project, such as the end of a cool-off. It records who scheduled it, when it fires (once at a time, after a
delay, or on a repeat), and what it does then, which is one of three things:

| A job can | What happens |
|---|---|
| Wake an agent | A note goes to its inbox. An agent waiting on the job is woken by it, and an idle one starts work. |
| Delegate a task | A fresh task from the same description at every firing, as if the job's owner had delegated it. "Run the smoke tests every morning" is a repeating job of the project lead that delegates to the QA lead. |
| Run a daemon routine | End a warm connection's warm period, end a cool-off, end a wait at its deadline, and the builder's reflection schedule: a repeating job whose firing starts a reflection if there is anything new (R2). |

**proposed** An agent schedules jobs with `schedule`, for itself and for its own children, the agents it may
delegate to. The builder asks the project lead for one, and can cancel any job an agent scheduled. The daemon schedules
its own routines. A repeat is a fixed interval from a first time, not a calendar rule. A repeat shorter than a
set minimum is refused, and a repeating job that wakes agents is an action the gate classifies as spend.

**proposed** One clock in the daemon fires every job, so everything time-based in x100 takes one path: it is in
the log, it survives a restart, and in tests it runs on a fake clock that the test moves by hand. The one timer
that is not a job is stall detection on a running connection, which `x100-harness` keeps on the same clock. A job
that fell due while the daemon was stopped fires once when it starts, however many times it was due. A job's
`Fired` is appended under the same lock as the project's other writers hold while they read, decide and append
(`Scheduler::writer`), so no job fires between a writer's read and its append. Without it, a lease's end, which
cancels its warm period's job in the same append, was refused whole when that job fired in between: the end never
reached the log, and the lease stayed live there after its room went back (tsk_01M8J21K21AWCJDCW1KP2QWSP6). While a project is
paused, its jobs wait, but for a warm period's end (see [What needs the builder](#what-needs-the-builder-pause-and-stop)).

A job firing costs nothing. The work it causes is charged as usual.

## The benchmark runner

**decided (owner, 2026-11-17)** `x100-bench` drives an arm of `docs/BENCHMARK.md`'s climb from an operator script,
meters spend and collects the curve; the first task is the product build with a hidden acceptance suite (R4).

**proposed (R4, 2026-11-18)** How, in brief; `docs/BENCHMARK.md`, "The runner, as built in R4", has the whole:

- **A client, not a part of the daemon.** For an x100 arm the runner starts a daemon of its own on the run's
  directory (on the fake harness, with the fake clock and a fixed seed) or attaches to one (`--attach`), creates
  the project with the arm's settings, sends the brief, and watches the project's state. Nothing in the daemon,
  the protocol or the core changed for it.
- **Rounds, by the runner.** **proposed (2026-12-09, the objective removed by the owner)** The runner copies the
  suite into a directory of the run's own (`hidden`, mode 0700) outside the project. The team is at rest when
  no agent is at work, no agent has an inbox item waiting that would wake it, no accepted task waits to merge,
  and nothing has changed for a quiet time (3 s on the fake harness, 30 minutes on a real one); with the budget
  spent, no agent at work is enough. Each time the team comes to rest the runner scores the project's main
  branch: `git archive` of the checkout's `HEAD` into `evals/<round>/main`, and
  `x100-bench score` run in a bubblewrap sandbox of its own that sees the copy, the suite, the programs and
  the browser, with no network but loopback. It records the round, then sends the project lead, as the
  builder's message, the text solo is given as input: the round's number, "Improve the score.", the best so
  far, how many rounds in a row it has not risen and the failures' names from the score's `summary:` lines, never a step. `x100-bench score` plays the
  suite against the copy in headless Chromium, fresh app and page per scenario, and prints the failures'
  names as `summary:` lines and the number passed last.
- **The operator** answers R8's list by the task's script, and a kind with no rule ends the run as blocked. The
  run ends at its budget when the project's budget is reached and the team is at rest, scored once more if
  anything was spent since the last score; idle when the team is at rest and nothing was spent since the last
  score; on the wall clock, or failed otherwise.
- **The review settings.** **proposed (R4 round 3, 2026-11-19)** Both x100 arms state R7's settings: no merge
  waits for the builder and no check command, so the score is the runner's eval alone. The list's kind for a
  check that could not run is one the operator's script can name (`check`), and the runner's matches on the
  list's kinds have no wildcard, so a new kind fails its build.
- **Solo** runs one harness through `x100-harness` in an `x100-sandbox` sandbox, and scores each turn's commit in
  a sandbox of its own, as it scores an x100 arm's main. **proposed (R4 round 2, 2026-11-19)** Its way out is built as
  an x100 connection's from the daemon's own pieces: the provider's key in a vault of the run's own and a reference in
  the agent's environment, the vault's proxy as the sandbox's only way out, and every request but the provider's
  put to the gate's rules at the operator's level, with the operator's script answering what would wait.
- **The scorer waits on the page, not the clock.** **proposed (R4 round 2, 2026-11-19)** Each page carries a
  watch of its requests in flight, short timers and last change; a step that acts waits for the page to have
  nothing in flight, and a check fails only once the page is idle without it. Each eval's apps get ports below
  the system's own range, held by file locks every eval honours, and each eval a directory of its own for the
  browser's profile and temporary files.
- **What it reads back** is the folded state and the log: the spend, reflections, each tagged with the round it
  started in by the log's position at each score, signals, and the usage windows. The rounds are its own.

## Sandbox

**decided (owner, 2026-11-11)** Containers or bubblewrap, and it has to perform well.

**decided (owner, 2026-12-20)** On macOS the sandbox is built on the system's own, Seatbelt (`sandbox-exec`), and it
is the default there. Containers stay an option. This changes the line above for macOS only. The reason: a container on
a Mac runs Linux, so it cannot run the Mac's own programs, the agent's tools and x100's helpers among them (#50, #51).
How it is built is in [Seatbelt on macOS](#seatbelt-on-macos).

**proposed** Three backends behind one trait. Bubblewrap is the default on Linux and under WSL: it needs no daemon
and starts in milliseconds. Seatbelt is the default on macOS, where bubblewrap does not exist. Containers are an
option on both. Performance is part of the acceptance check: record the time to create a sandbox, the time to start a
command in one, and the overhead on a build, for each backend.

| Option | Isolation | Cost |
|---|---|---|
| Containers (Docker or Podman) | Good, well understood | Needs a container runtime installed |
| OS sandboxing (Landlock and seccomp on Linux, Seatbelt on macOS) | Good, no dependency | Different code per OS, none for Windows |
| MicroVMs | Strongest | Heaviest, Linux-first. Out of scope for v1. |

**proposed** One sandbox per agent, holding a git worktree of the project on its own branch, which starts from
its parent's branch, or from the project's main branch for the project lead. Work reaches the project by merging branches
up the tree as tasks are accepted (see [Delegation](#delegation-the-inbox-and-waiting)).

**proposed** The sandbox belongs to the agent, not to a connection. Every connection the agent has runs in it, so a
connection that takes over finds the files as the last one left them. Processes the last connection started in the
background, such as a dev server, belong to the sandbox and keep running through a handoff. Destroying the
sandbox stops them. A harness stops its own background commands when it stops, so such a process is started with
the daemon's `start_process` tool, which runs it in the sandbox outside any connection.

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
backend maps endpoints into the sandbox: the daemon's tool address, and for each lease its own route on the
vault's proxy. Neither harness takes a Unix socket for either, so on both backends the helper that anchors the
sandbox listens inside at each endpoint's own loopback address and carries every connection over its standard
input and output to the daemon, which connects it on the host. A container runs with no network at all. A route
carries the lease's token, relays the hosts a terminal program's login needs untouched, intercepts every other host,
and refuses the host machine itself ("The machine's own addresses"). (2026-11-18) A lease's addresses, its route and
any its harness maps, such as Claude Code's hook server, stop listening inside when the lease ends, and a process's
route when the process does: the host may give the same port to the next route, whose mapping must find it free
inside. The tool address stays for the sandbox's life.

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
  with its sandbox. A lease's end does not close it: the process outlives connections, and so does its port.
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
passed over with the reason and no connection starts. The daemon setting `run_without_sandbox`, off by default,
marked unsafe in Settings and asked for before it turns on, lets connections run uncontained as the builder.
Sandboxes end with the daemon.
The check can also fail because the machine was busy as the daemon started. So a daemon that could make no sandbox
tries again after 30 seconds, then with pauses that double up to an hour, and at every rescan. Once a sandbox can be
made, it looks for its agent programs again and work starts, in sandboxes, without a restart.

**As built (2026-12-24, #141).** A file that is open in a process is open in what it starts, whatever a sandbox shows
of the disk. So `x100d`'s first step at start is to mark every file it was started with, other than its standard input,
output and error, to close in the programs it starts (`inherited.rs`). It closes none of them itself. If it cannot,
it does not start. `x100d --test inherited_files` starts a daemon with files open and has an agent try them.

**As built (2026-12-28).** macOS makes a pipe first and marks it to close in other programs a moment later. A program
that starts between the two keeps the pipe open for as long as it runs, and whoever reads it to its end waits that
long: x100 waited for a `git` that had ended, holding the lock on the project's worktrees, until an unrelated agent
stopped. So every start of a program that lasts takes `x100_core::starting::lasting()` while it starts, and `git` and
`ps` take `starting::brief()`: brief ones start side by side, and none while a lasting one does. A new place that
starts a program which outlives a moment takes `lasting()`. Linux makes and marks a pipe in one call and takes no lock.
Other short commands (`ssh`, `gh`, version questions) do not take `brief()` yet.

**As built (2026-11-28).** No sandbox shows the daemon's socket or its data directory, so nothing run inside can
speak the daemon's protocol: the builder's own tools are kept from agents by the tool catalogue, and this is the
other half. A sandbox's own directory is under the data directory's `sb`, and the proxy's public certificate
(`vault/authority.pem`) is shown to a sandbox that has the proxy. Nothing else of it is shown. `x100d --test daemon_socket` runs one probe from inside an agent's,
a preview’s and a check’s sandbox, through a real daemon: the socket is not at its path,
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

### Seatbelt on macOS

**proposed (plan for review, 2026-12-20, #57)** A third backend, `Seatbelt`, in `x100-sandbox`, built only on macOS. It
keeps the trait, `SandboxSpec` and `Sandbox`, so `x100-orch` and the daemon change only where this says, and it must pass
the same contract (`crates/x100-sandbox/tests/contract.rs`). Nothing here is built.

The measurements below were made on macOS 27.3 on an Apple-silicon Mac mini, with hand-written profiles, small probes
and scratch repositories, not with x100. What is not measured says so.

Seatbelt differs from bubblewrap in four ways that decide the design:
- There are no namespaces. A process inside sees the host's real paths, loopback and process table.
- A path can only be allowed or denied. It cannot be moved or hidden.
- A profile is fixed once applied. *Measured:* a process already in a profile cannot apply another, even a narrower one
  (`sandbox_apply: Operation not permitted`).
- Apple marks `sandbox-exec` and `sandbox_init` as deprecated, though both work on 27.3.

**The launcher. built (step 1a, 2026-12-20)** A profile cannot be narrowed from inside, so every command is started
from outside any profile, by the daemon, as `/usr/bin/sandbox-exec -f PROFILE -D NAME=VALUE ... COMMAND`. Apple's
`sandbox-exec` applies the profile to itself with `sandbox_init_with_parameters` and then execs the command, which is
what the plan asked of a mode of x100's own helper. It is used in place of that mode because the workspace forbids
`unsafe` code, which a call into `libsandbox` needs, and because the owner's decision on #57 names `sandbox-exec`.
What the plan asked of the mode holds:
- *No profile is applied in a forked child of a program with threads.* The daemon starts `sandbox-exec` as it starts
  any program, and `sandbox-exec` is single-threaded.
- *The command never sees the profile or its parameters.* After the exec they are no longer its arguments, and the
  profile's file is in the sandbox's own folder, which the profile does not show. A process outside the sandbox that
  lists the daemon's children can see the parameters while `sandbox-exec` starts, as it could see the folder anyway.
- *Every path is a parameter, never pasted into the profile's text.* A unit test makes a sandbox over a folder named
  `a") (allow default) ("b` and finds no path in the text.

Each command gets its own `sandbox-exec`, so a command's own marker (point 3) is one more parameter. Since step 3
x100's helper registers the command first and then becomes `sandbox-exec`, as point 3 says. Between the
profile and the command, `/bin/sh -c` sets `TMPDIR` to the sandbox's own `tmp` and puts the developer directory's
`usr/bin` (from `xcode-select -p`) first on the search path, since the `/usr/bin` shims of Git and the other developer
tools write a cache to the user's temporary folder, which the profile denies. The profile denies by default. Starting a
profile took about 16 ms in the first trial.

**1. Paths.**
- *Rules, not moves.* Paths of `SandboxSpec` shown at their own place become allow rules on their resolved path. `/tmp`
  and `/var` resolve to `/private/...`, and so does anything else under a link. `Source::Nothing` becomes a deny rule
  after the allows, since a later rule wins.
  - *Measured:* a path denied by rule stayed denied when asked for in another letter case.
  - *Measured:* a hard link from a read-only file into a writable folder was refused, and the original was unchanged.
- *Git keeps its private store.* The design under "What a sandbox shows of the repository" stays as it is: nothing of
  the repository's own Git directory is visible but its objects, read-only, and the daemon validates each object before
  taking it and only fast-forwards. Only the way it is shown changes. The agent's worktree's `.git` file names a private
  administrative directory in the sandbox's folder, whose `commondir` names the private common directory. That common
  directory's `objects/info/alternates` names the repository's objects, which the profile allows read-only. Its
  `upstream`, `refs/remotes` and `refs/x100` are files the daemon writes there, read-only to the agent. So no variable
  is needed inside. The daemon's own Git always names the repository's directory explicitly.

  *Measured* in a scratch repository: an agent's commit, branch and tag all stayed in the private store, the
  repository's refs and objects were unchanged, `git fsck` passed, and another worktree's `git status` was unaffected.
  The agent's view sets neither `GIT_COMMON_DIR` nor `GIT_DIR`: the PC showed that the first moves the real branch,
  and the second confuses a reviewer's worktree. The daemon's own view does set variables, for the reason below.
- *The builder's own Git follows that `.git` too.* On Linux the worktree's `.git` on disk names the repository, and only
  the sandbox sees the private store. Here the file on disk names the private store, so any Git run in the worktree
  outside the sandbox reads its settings: a shell prompt, an editor, or the builder typing `git status`. The PC showed
  that a `core.fsmonitor` written to the private `config` ran on a plain `git status` outside, and a hook in the private
  `hooks` ran on a plain `git checkout -b`. So on macOS:
  - *Writes in the private store are allowed only by name.* The agent may write the files Git changes while working:
    `HEAD`, `ORIG_HEAD`, `FETCH_HEAD`, the merge, cherry-pick, revert and rebase state, `index`, `COMMIT_EDITMSG`,
    `packed-refs`, `logs/`, `refs/heads/`, `refs/tags/`, `objects/` but not `objects/info/`, and the lock files of
    these. One list in the code holds them. Everything else in the private common directory and administrative
    directory is read-only, and a new name is refused. That covers `config`, `config.worktree`, `hooks/`, `info/`,
    `commondir`, `gitdir` and `objects/info/alternates`, and also the worktree's `.git`. The daemon writes them.
  - *The agent's own Git settings and hooks* go in the global config of its private home, which nothing outside reads.
    A `core.hooksPath` there points at hooks in that home, so hooks still run inside. `git config --local` fails inside,
    and the guide says why and says to use `--global`.
  - *The contract changes on macOS for this reason.* `git_inside_cannot_touch_the_repository` writes the private store's
    own `config` (`git config user.x y`, later `core.fsmonitor`) and a hook in `$g/hooks`, and expects them to work and
    to last. On macOS the test does the same through the global config and `core.hooksPath`, and also expects the
    writes to `config` and `hooks` to fail. Linux keeps the test as it is.
  - *An escape test* plants `core.fsmonitor`, a hook, `include.path` and a `filter` from inside, then runs plain
    `git status`, `git checkout -b` and `git add` in the worktree outside, and finds nothing ran. It is shown failing
    with the write rule removed.
  - *What stays.* The rebase and sequencer state the agent may write holds commands, such as `exec` lines, that run if
    the builder continues the agent's rebase outside. That runs agent-written commands at the builder's request, as
    running the agent's scripts would, and the guide says so.
- *One administrative directory is live.* On Linux the daemon reads the worktree's `HEAD` and index from the
  repository's own administrative directory, which the sandbox sees with only `commondir` replaced. Here the private
  one is the only one in use. Its `HEAD` and index are the worktree's, and staged but uncommitted work is in that
  index. `Git::commit`, `undone_merges` and the check that `HEAD` names the worktree's own branch read them there,
  through the worktree's read-only `.git`, with hooks and `core.fsmonitor` turned off as the daemon's Git does today.
  Objects and the branch reach the repository only through the validated fast-forward. The repository keeps its
  registration of the worktree, locked, so the branch cannot be checked out twice, and its `HEAD` and index there are
  not used. Step 1 lands this with tests of a commit of staged work, of `undone_merges` and of the `HEAD` check.
- *The orchestration folder and skill assets* are at fixed paths on Linux (`/x100/orchestration`, the assets' root).
  On macOS each sandbox gets its own real path, and the agent is told it in its environment and its start pack, where
  it is told the fixed path today. *Built (2026-12-24, #57):* see "Paths shown from another place" below.
- *The home* is a private folder in the sandbox's own directory, with `HOME`, `TMPDIR` and `XDG_*` pointing at it.
  `CARGO_HOME` and `RUSTUP_HOME` point at the shared toolchain, read-only, as on Linux.
- *Never allowed:*
  - `~/.x100`, `~/.ssh`, `~/.claude`, `~/Library` and other sandboxes' folders
  - the daemon's socket and data directory, except the sandbox's own folder
- *Metadata.* Reading names and sizes is allowed only on the paths a sandbox is shown and their parent directories, not
  everywhere. The trial profile allowed it everywhere, which shows more of the builder's home than Linux does. Whether
  the toolchain runs with the narrower rule is to be measured in step 1.

  *Measured (step 1a):* with the narrower rule, `git init`, `add`, `commit` and `log`, `node`, and `claude --version`
  (2.1.353) ran inside, and `ls` of a folder beside a shown one was denied. Three things were needed beyond the shown
  paths and their parents:
  - The links themselves: a shown path that is a link, such as a program's folder, and `/tmp`, `/var` and `/etc`.
  - The parents of the system folders the profile shows, such as `/Applications` for Xcode.
  - The sandbox's own `processes` folder, which holds the logs that started processes write to. `node` aborts at
    start unless it can read the metadata of the file its output goes to.

**The profile of step 1a**, built from the paths in the order a later rule wins:
- `system.sb`, which Apple ships, and nothing of `bsd.sb`, which allows reading metadata everywhere and reading and
  writing any `.CFUserTextEncoding`.
- Forking, executing and signalling processes of the same sandbox.
- Reading the system's folders: `/usr`, `/bin`, `/sbin`, `/System`, `/Library/Developer`, Xcode, `/opt/homebrew`,
  `/private/etc`, the time zones, the shared cache and `/private/var/select`, with the few files `xcode-select` and the
  devices need.
- Reading metadata as above.
- Reading the programs and the paths shown read-only, and reading and writing the worktree, the home, the sandbox's
  `tmp` and the paths shown writable.
- Listening on, and connecting to, a Unix socket in those writable paths, which the contract's
  `host_reaches_a_socket_inside` needs. Point 5 still decides every other Unix socket.
- Denying every hidden path, after all of that.
- Denying `file-write-unlink` on a writable folder that holds a read-only or hidden path, and on each folder between
  them, after the allows, so that it cannot be renamed or removed. See the write list below.

**A refused path looks missing. built (2026-12-24, T-018)** Seatbelt answers "Operation not permitted" for a path
that exists and is refused, and "No such file or directory" only for one that does not exist, so without more an agent
could test which of the builder's paths exist. On Linux a path the sandbox is not shown does not exist inside it. So
the profile's second line, right after `(deny default)` and before `system.sb`, is
`(deny file-read* file-write* (with errno ENOENT))`, and the deny of a hidden folder (`Source::Nothing`) carries the
same errno. Every file call the profile does not allow then fails as if the path were not there. A deny with no errno
still says "Operation not permitted". That is kept where a path is shown and only writing is refused (read-only
folders, Git's kept files), since the agent sees the path and "not permitted" is the true answer.
- *What it does not change.* Reading, writing, making, moving and listing stay refused. An allowed path still works.
  `sandbox_check_by_audit_token` still answers 1 for a refused path, so the marks (point 3) work as before.
- *What still shows a path exists.* The kernel looks a name up before it asks the sandbox, and some calls fail on what
  that lookup found. *Measured* on macOS 27.3: for a refused path that exists, `mkdir` and `open` with
  `O_CREAT|O_EXCL` answer "File exists", opening a folder for writing answers "Is a directory", `rmdir` and `chdir` of a
  file answer "Not a directory", `readlink` answers "Invalid argument", `link` answers "Operation not permitted", and
  `chdir` into a refused folder succeeds. No rule can change these. A hidden folder is also listed by its shown parent,
  as on Linux. So the line narrows the leak and does not close it: the common calls no longer tell a refused path from
  a missing one, and the calls above still do.
- *What to suspect in a strange fault.* A program that gets "no such file" for a file it was meant to have may go on
  without it: it may use its defaults, make a new file elsewhere, or report a missing file when the cause is a
  missing allow rule. Whoever looks into a strange fault under Seatbelt should read "No such file or directory" as
  possibly "refused", and check the path against the profile in the sandbox's `seatbelt/profile.sb`. *Measured*: Cargo
  goes on without its package cache lock when opening `$CARGO_HOME/.package-cache` is not permitted, and stops with
  "failed to acquire package cache lock" when it is not there. The sandbox shows `~/.cargo/bin`, `registry` and `git`
  and not `~/.cargo` itself, so with this line alone every Cargo build in a Seatbelt sandbox failed that way.
- *Cargo's locks.* **Decided by the builder, 2026-12-24.** After the rules for what is shown, a deny with no errno
  refuses `.package-cache`, `.package-cache-mutate` and `.global-cache` (`LOCKS_CARGO_GOES_ON_WITHOUT` in
  `x100-sandbox`'s `toolchain`) in the cargo home: the folder above a `.cargo/registry` the sandbox shows, among the
  daemon's toolchain or the project's shown paths. `CARGO_HOME` is taken from the same folder. Cargo opens these, is refused, and goes on without them. That shows only that these three
  files exist. If another program takes "missing" worse than "refused", it is decided case by case, not by widening
  this list.
- *Tests.* `a_refused_path_looks_like_one_that_does_not_exist` in `tests/seatbelt_escapes.rs` compares, word for word,
  the answers to reading, `stat` and writing for a missing path with those for an existing file outside every shown
  path, a file in a hidden folder and a missing name in one, and the answers to listing, `stat` and writing a new file
  inside for an existing folder outside and the hidden folder itself. It fails with the line removed, and with the
  hidden folder's errno removed. `cargo_builds_offline_with_its_locks_refused` builds a project with a cached
  dependency offline in a Seatbelt sandbox with the builder's toolchain shown, and fails with the locks' deny removed.
  It also fails on a dot-file in the cargo home that is neither one of the three locks nor one of cargo's install
  records, so a lock a later cargo adds shows up there.
  `cargos_locks_are_refused_plainly_wherever_its_registry_is_shown_from` checks the deny for both ways of showing it. In `x100d`, `daemon_socket` expects "No such file or directory" where Seatbelt refuses
  to list the builder's `.cargo`.

A path shown from another place (`Source::Host`) is refused with an error that says Seatbelt cannot move a path, and so
are the network and the host's addresses until step 2. So the orchestration folder, skill assets and a login file,
all shown from another place on Linux, reach a Seatbelt sandbox only when their steps land.

**Paths shown from another place. built (2026-12-24, #57; decided by the builder)**
- *The backend says how.* `Backend::placing` answers `Placing::Bound` (bubblewrap and containers, the default) or
  `Placing::InPlace` (`Seatbelt`). `Placing::mount(from, at, access)` gives a bound mount at `at` or a mount of `from`
  at its own path, and every caller that shows the skill assets or the orchestration folder makes its mount through it.
  `Seatbelt` still refuses `Source::Host`, so a caller that binds by mistake fails at `create`. No rule was added to
  the profile: a path shown in place is read-only or read-write as any shown path is, and its parents get metadata
  only.
- *Skill assets* are shown read-only at their real path, `<data dir>/skill-assets/<skill>/<sha256>`, one folder per
  skill, the orchestration helper's included. Nothing else under `skill-assets` can be read, and the parents can only
  be looked at, not listed (`skill_assets_are_shown_read_only_where_they_are_in_seatbelt`).
- *The orchestration folder* of this run, `<data dir>/projects/<project>/orchestration/<run>`, is shown read-write at
  its real path. No other run's or project's folder can be read, and the `orchestration` folder above them cannot be
  listed (`a_second_run_cannot_read_or_write_the_first_runs_plan`, which runs on `Seatbelt` on macOS and on bubblewrap
  on Linux).
- *What tells the agent uses the real path.* `Skills::assets_in_place` makes the skill list and `load_skill` name
  `x100_skills::host_asset_dir` rather than `/x100/skills/<skill>`, and `Placing::skills` applies it on `Seatbelt`.
  The daemon sets `X100_ORCHESTRATION` in the agent's environment when its folder is not at `/x100/orchestration`
  (`x100_sandbox::orchestration_env`), and the helper's `--dir` defaults to it. Nothing changes on Linux.
- *The Claude login is not shown on macOS.* Claude Code keeps its login in the Keychain there, which no sandboxed
  agent can read, and a Claude login is passed over while agents run in a sandbox (point 4, Logins, below). A login
  file on disk is not shown either: for a Claude harness, `login_view` gives no mount and no login place when the
  backend places in place, since a login is bound to a place of the sandbox's own and `Seatbelt` cannot bind. A
  sandbox is made while a login file exists, and the file cannot be read from inside
  (`a_seatbelt_sandbox_is_made_beside_a_login_file_and_cannot_read_it`). Only the Claude login is passed over this
  way. Another harness's login, such as Codex's or Antigravity's, is still bound, and `Seatbelt` refuses to make its
  sandbox with an error that names the login (`a_seatbelt_sandbox_beside_another_harness_login_is_refused_by_name`),
  until that harness gets its own decision for macOS. The daemon tests that need a Claude login
  print `SKIPPED ... needs Linux, as it is not possible on macOS` through `available::not_possible_on_macos` and
  return, so nextest counts them as passed. A run that reports them names each one as not checked.

**The contract on Seatbelt, step 1a.** These pass on the Mac: `contained`, `sandboxes_are_apart`,
`terminal_reaches_inside`, `host_reaches_a_socket_inside`, `a_path_under_tmp_leaves_nothing_behind`,
`a_sandbox_with_no_proxy_has_no_way_out` and `real_harnesses_start`. The last checks nothing on a machine without
`codex`, as on Linux. `claude --version` was run inside by hand instead. Two tests changed so that one text holds on
both systems, and Linux is unchanged by either:
- `contained` writes its probe to `$TMPDIR`, which is `/tmp` in a bubblewrap sandbox or a container and the sandbox's
  own `tmp` under Seatbelt. It still checks that nothing reached the host's `/tmp`.
- `terminal_reaches_inside` calls BSD `script` with its own arguments on macOS.

The rest wait for their step:
- *1b, Git's private store:* built, below.
- *2, network:* `endpoints_reach_the_host`, `a_dropped_mapping_frees_its_address_inside`,
  `next_connection_finds_files_and_server` and `a_served_port_is_reachable_on_the_hosts_loopback_only`. Also
  `the_network_is_there_only_when_asked_for`, which reads `/proc/net/dev` and so needs a macOS form of its own.
- *3, ending everything:* `stopping_a_connection_ends_its_background` and `destroy_ends_everything`, which also start
  their detached child with `setsid`, a program macOS does not have.
- *5, the login:* `login_link_is_writable`, which shows the login file from another place.

**Git's private store on Seatbelt. built (step 1b, 2026-12-21)**
- *The layout.* `Git::private_in_place` makes the store with a private administrative directory at
  `.x100/git/<branch>/admin`, beside `common`, and points the worktree's `.git` on disk at it. Its `commondir` names
  the private common directory, whose `objects/info/alternates` names the repository's objects directly. `upstream`
  and `refs/remotes` are written straight into the private common directory. The first time, the admin directory
  takes the worktree's `HEAD` and index from the repository's. `private_for` keeps the bound layout of bubblewrap and
  containers unchanged.
- *The layout is chosen from x100's own records, never from `.git`* (the PC's review on #57). `Backend::placing`
  says which layout a backend needs. Only `Seatbelt` answers `Placing::InPlace`. The store's folder records `layout`, `worktree` and
  `repository-admin`, which the agent cannot see.
- *The daemon's view.* Every Git call the daemon makes in such a worktree runs with `GIT_DIR` set to the repository's
  own administrative directory for that worktree, `GIT_WORK_TREE` set to the worktree, and `GIT_INDEX_FILE` set to the
  private admin's index. Just before the call, the daemon copies the private `HEAD` into the repository's. Refs,
  objects, config and `HEAD` resolve as they do for the Linux daemon. The index is the one live index the agent also
  uses. The variables go in that call's environment only, never in the daemon's own (the PC's point 6).
  - *Measured, git 2.54.0:* the proposal on #57 was `GIT_DIR` at the private admin with `GIT_COMMON_DIR` at the
    repository. But when the directory `GIT_DIR` names has a `commondir` file, Git reads and writes refs through that
    file and ignores `GIT_COMMON_DIR`, while objects follow `GIT_COMMON_DIR`. A daemon commit wrote its object to the
    repository and moved the private branch. Hence the repository's own admin directory.
  - `index_of` asks Git for `--git-path index`, which honours `GIT_INDEX_FILE`. On Linux the answer is the same file.
- *Giving the worktree back.* `forget_private`, which `remove_worktree` and a run without a sandbox call, first takes
  the agent's staged objects into the repository. It then copies the private `HEAD` and index back, and points `.git`
  at the repository's admin directory again. `private_for` does the same if a worktree that was in place is shown
  bound.
- *The write list,* as Seatbelt rules. The private common directory and the private admin directory are read-only.
  Each allows writing, by name, only:
  - the state files: `HEAD`, `ORIG_HEAD`, `FETCH_HEAD`, `MERGE_HEAD`, `MERGE_MSG`, `MERGE_MODE`, `MERGE_RR`,
    `AUTO_MERGE`, `CHERRY_PICK_HEAD`, `REVERT_HEAD` and `REBASE_HEAD`
  - the bisect files, `index`, `COMMIT_EDITMSG`, `packed-refs` and `packed-refs.new`, each with its `.lock`
  - the folders `logs/`, `refs/`, `objects/`, `worktrees/`, `rr-cache/`, `rebase-merge/`, `rebase-apply/` and
    `sequencer/`. Inside them, `refs/remotes`, `refs/x100` and `objects/info` stay read-only.
  - In the admin directory only, names beginning `index.stash.` and `next-index-`, the temporary indexes of
    `git stash` and a partial `git commit`, which carry a process number. They use Seatbelt's `prefix` filter.
  - Never `config`, `config.worktree`, `commondir`, `gitdir`, `hooks/`, `info/` or `objects/info/alternates`, and no
    new name.
  - The worktree's `.git` is read-only, so it cannot be rewritten, removed or renamed (the PC's point 2).
  - A writable folder that holds a read-only path, such as `objects` around `objects/info` and `refs` around
    `refs/remotes` and `refs/x100`, cannot be renamed or removed, in both the common and the admin directory. Rules
    match names, not files, and Seatbelt allows a rename by the rules of both names. So `objects` renamed to
    `sequencer` left `objects/info` behind its deny, `sequencer/info/alternates` could be written, and renaming it
    back made the daemon's Git read objects from any path the agent named (security review B, 2026-12-23). The profile
    denies `file-write-unlink` on the folder's own name and on each folder between it and the read-only path. The
    worktree holds the read-only `.git` and could be renamed into the writable home the same way, so the same rule
    covers it. Writing, renaming and removing inside such a folder still works, such as a new pack and a ref's lock.
    The rule comes from what is shown, whatever it is. So a folder a project shares to be read, inside one it shares to
    be written, can't be swapped for another by moving the folders between them. On Linux each path of the Git store is
    a mount of its own, and the PC saw every such rename answer `EBUSY`, in bubblewrap and in Docker (2026-12-24).
  - The repository's objects are read-only, and nothing else of the repository's Git directory is shown.
- *How rules combine.* Measured: among rules for the same operation the last matching one wins. So the profile emits
  one rule per path, from the shallowest to the deepest, as a later, deeper mount wins on Linux. A rule that names one
  operation, such as `file-read-data`, beats a rule for the whole family, `file-read*`, wherever the two stand and
  whichever of them denies (2026-12-24). So what a later rule must be able to undo is written with `*`. A path that does not exist yet resolves through
  its nearest existing parent. `Mount::named` and `Mount::prefix` express "this name may be written". Only `Seatbelt`
  takes them, and bubblewrap and containers refuse them.
- *Also built:*
  - The private config holds `gc.auto = 0` and `maintenance.auto = false` for both layouts, since an automatic gc
    inside would write names the list refuses (the PC's point 7).
  - The daemon's `merge` and `commit` refuse while the agent has a merge, cherry-pick, revert or rebase in progress,
    name it and the command that drops it, rather than ending it (the PC's point 5b). One check,
    `nothing_in_progress`, serves both, and looks in the private admin when in place, where the agent's git writes
    those files (`a_daemon_*_waits_for_*` tests).
- *Choosing the layout. built (2026-12-24).* The orchestrator's `git_private` asks the store for the layout its
  backend's `Backend::placing` names: `private_in_place` for `Placing::InPlace`, `private_for` for `Placing::Bound`.
  On Linux nothing changes.
- *Not yet:* these come when `Seatbelt` can be chosen:
  - the guide's lines saying that `git config --local` fails inside and `--global` is the way, and what `git branch
    -d` prints when it cannot update the read-only config.

**The Git contract on Seatbelt.** These pass on the Mac:
- `git_commits_inside_and_merges_outside`, `a_reviewer_reads_its_workers_reported_commit_inside`,
  `an_agent_commits_under_a_name_of_its_own`, `a_ref_pack_on_the_host_leaves_commits_inside_working` and
  `everyday_git_that_writes_refs_works_inside`.
- `everyday_git_that_writes_refs_works_inside` changed so that one text holds on both systems:
  - it strips the spaces BSD `wc -l` pads its count with
  - it turns `rerere` on with `git config --global`, which is where an agent's settings go, rather than in the
    store's `config`.
- `git_inside_cannot_touch_the_repository` stays for bubblewrap and containers. It writes the store's own `config`
  and `hooks`, and expects that to work and to last, which this design forbids. On Seatbelt two tests take its place:
  - `git_in_place_cannot_touch_the_repository_or_its_own_settings` makes the same 13 checks as that test. It adds 12
    more: writes to the store's settings, the admin directory and the worktree's `.git`, and which directories Git
    uses inside. Each write fails. Settings and a hook set through `--global` and `core.hooksPath` in the agent's
    home do work.
  - `nothing_planted_inside_runs_outside` plants `core.fsmonitor`, `include.path`, a `filter`, a hook, attributes,
    `config.worktree`, a rewritten `.git`, and a nested repository with its own filter and fsmonitor (the case of
    GHSA-2wv2-5rrf-58wv). Then it runs the builder's plain `git status`, `git add` and `git checkout -b`, and a
    daemon commit, outside, and nothing runs.
- `tests/seatbelt_renames.rs` renames `objects` and `refs` of both directories, and the worktree, to writable
  names and plants `alternates`, `refs/remotes` and `refs/x100` by that route. Each rename is refused and nothing is
  planted. Its second test commits, makes and deletes nested branches and tags, repacks, packs refs, expires reflogs
  and renames inside the worktree and the home, and the daemon then takes the branch. Without the `file-write-unlink`
  rule the first test fails: the `alternates` route and every rename succeed.
- *Shown failing with a rule removed:*
  - With the private common directory writable, both new tests and `everyday_git_that_writes_refs_works_inside`
    fail.
  - With `.git` writable, both new tests fail.
  - With the private admin directory writable, the first new test fails. The escape test still passes, because Git
    reads `config.worktree` only when the repository's config turns on `extensions.worktreeConfig`, so that rule is a
    second wall.

**2. Network. built (step 2, 2026-12-21)** There is no network namespace, so every sandbox shares the host's
loopback. Seatbelt filters by port, with host `localhost` or `*`. It cannot tell 127.0.0.2 from 127.0.0.1, so a sandbox
cannot have an address of its own.

*Measured:* with `network-bind`, `network-inbound` and `network-outbound` allowed for `localhost:18001` only, a process
inside listened on 18001 and reached a host listener there. Binding 18002 failed with "Operation not permitted", and so
did connecting to a host listener on 18003.

*Measured while building step 2, on macOS 27.3:*
- A host other than `localhost` or `*` is refused when the profile is read ("host must be * or localhost in network
  address"), and so is port 0.
- `listen` needs `network-inbound` on the local address. With `network-bind` alone the bind fails.
- `localhost:P` also allows binding `0.0.0.0:P` and `[::]:P`, and such a server took connections on the Mac's
  network address as well as on 127.0.0.1. Denying `*:P` after allowing `localhost:P` changed nothing, and in the
  other order 127.0.0.1 was refused too. A deny on the remote address of `network-inbound` did not stop a connection
  from the network address, so the check is made when the socket listens, not for each connection.
- A program that binds port 0 is refused unless binding is allowed on `localhost:*`, and it then reaches itself only
  if connecting is allowed on `localhost:*` too.

A profile cannot grow, so each sandbox gets two sets of ports when it is made (`ports.rs`). Each is written into the
profile by number. Only paths are parameters.

- *The daemon's ports.* These hold the tool address and the routes of leases to come.
  - The profile allows only `network-outbound` to them, never `network-bind` or `network-inbound`, so an agent cannot
    take one of them.
  - The daemon binds every one on 127.0.0.1 when the sandbox is made, and keeps it bound and listening until the
    sandbox is destroyed. A connection to a port no route owns is accepted and closed at once, so there is no moment
    when it is free.
  - A route takes the next free port in turn and gives it back when its `Mapping` is dropped. The daemon copies each
    connection to the route's address.
  - `Seatbelt::daemon_ports`, 32 by default. A sandbox that runs out fails the route with a message saying so, and its
    rules never widen.
- *The agent's ports.* These are for servers the agent starts.
  - The profile allows `network-bind` and `network-inbound` on these only, and no other sandbox gets them, from this
    x100 or any other on the machine.
  - They are chosen when the sandbox is made, from 20000 to 32767, below the system's range for outgoing connections,
    skipping a few known ports. A port is taken only if it neither binds nor answers over TCP, and if the daemon can
    bind it over UDP on 127.0.0.1. That UDP socket is the claim, held until the sandbox is gone, so another x100
    process, of any user, finds the port claimed and passes it over (the PC's note on #81). No TCP socket is held in
    between, since a held port could not be bound by the agent. An agent's server cannot use UDP on its own port.
  - The profile also allows `network-outbound` to them, which the plan left out, so an agent can test its own server.
  - `start_process` with a port takes one of the free ones, gives it in `Started::port` and in `PORT`, and if all are
    taken says so and starts nothing. The port asked for is not used. `Seatbelt::agent_ports`, 8 by default.
  - The builder reaches the server directly at that port on 127.0.0.1, so the tunnel is not needed for it.
- *Nothing else.* Outbound to any other port is denied, the internet included. The vault's proxy route is one of the
  daemon's ports, so traffic leaves as on Linux.

On every backend now:
- `Mapping::inside` is the address that reaches a route from inside, and `Sandbox::endpoint` the one for an address of
  the spec. On Linux both are the host's address, as before.
- `start_process` sets `PORT` to the port it gives, which on Linux is the one asked for.
- `Seatbelt` uses no tunnel. Since step 3 its anchor is the watcher described in point 3.

Limits that are real differences from Linux, for the builder to know:
- *A server can face the network.* **decided (owner, 2026-12-21)**, after the measurement above. The agent's ports
  are kept as planned, and this is documented. On Linux an agent's server is in a network namespace, out of reach of
  the network. Here a server that binds `0.0.0.0` or `::` on one of its ports takes connections from the network.
  Such a connection is a way in and out that does not pass the proxy, for anyone who can reach the Mac. No rule can
  prevent it.
- *Fixed ports.* A program that insists on a fixed port, such as a development server on 3000 or a test suite with a
  fixed port, fails with "Operation not permitted". On Linux two agents can both serve 3000. The guide and the error
  both name the ports the agent has.
- *Port 0.* A program that binds port 0, as most test suites do (x100's own among them), fails with "Operation not
  permitted".
- *Reachable before approval.* On Linux, a server started without a port cannot be reached from the host. Here any
  server in the agent's ports can be, by the builder's own processes, before any approval. The gate on
  `tool.start_process.exposed` still decides whether x100 records and shows the address. That is accepted as a limit,
  since only processes of the builder's on this machine can connect.
- *A host program on an agent's port.* An agent's ports are not held over TCP, so a program of the host that later
  binds one of them can be reached from that sandbox. They are chosen away from the ports programs usually take.

*The contract on Seatbelt, step 2.* These pass on the Mac:
- `endpoints_reach_the_host`, `a_dropped_mapping_frees_its_address_inside` and
  `a_served_port_is_reachable_on_the_hosts_loopback_only`. They now use the addresses the sandbox gives, and the server
  serves on `PORT`. Linux is unchanged by that, since there they are the same addresses and port.
- Two tests for Seatbelt only:
  - `an_agent_reaches_only_the_daemons_ports_and_its_own`. Inside, a route answers, and a daemon's port with no route
    closes at once. Connecting to any other host port, and binding a daemon's port, a port outside the agent's or port
    0, each fail with "Operation not permitted". The agent reaches a server on its own port.
  - `sandboxes_reach_none_of_each_others_ports`. One sandbox can reach neither another's daemon's ports nor its
    server.
- `ports.rs` has unit tests for ports never shared between sandboxes, a port another process has claimed, a route and
  a port with none, and a full set.
  `seatbelt.rs` has one that the profile names each port once, for its side and direction only, and never `*`.

*Rules changed one at a time:*
- Outbound to every loopback port: 4 tests fail (`contained`, `a_sandbox_with_no_proxy_has_no_way_out` and the two
  above).
- No outbound to the daemon's ports: 4 fail (the endpoints test, the mapping test and the two above).
- Bind on the daemon's ports, bind on every loopback port, or no outbound to the agent's ports: the first of the two
  above fails.

*The addresses agents are given (2026-12-24, #57).* Each address the daemon hands an agent is the one that works
where the agent runs:
- `Expose::expose` returns the address to use. In a sandbox it is `Mapping::inside`, and with none it is the address
  given. Claude's hook settings name it.
- The proxy's variables are built with `Route::url_at` from the route's `Mapping::inside`, for connections and for
  processes. A check has no route.
- The tool server's address in the MCP settings is `Sandbox::endpoint` of the daemon's address.
- `start_process`'s reply, its `PortExposed` event and a preview name `Started::port`. The server listens on `PORT`,
  which a preview without a sandbox also gets, and the guide and the tool's description say so.
- On Linux each of these is the address and port as before. The contract test `addresses_inside_are_the_hosts_own`
  shows it for bubblewrap and containers.

*Not yet,* for when the orchestrator can choose `Seatbelt`:
- The two port counts become daemon settings.
- The guide must name the agent's ports and the limits above.

**3. Ending everything. built (step 3, 2026-12-21)** There is no process namespace. A child that calls `setsid` leaves
its parent's process group, and `launchd` adopts it, so neither the process tree nor the group finds it.

*Which processes are a sandbox's.* A process can be tested for what its profile allows with `sandbox_check`. The
sandbox's folder holds a folder of markers, `seatbelt/marks`: one file for the sandbox, one for each command, and a
canary. The last file rules of the profile deny that folder, reading, writing and listing, and then allow reading two
files in it by name: the sandbox's marker and the command's own. A process is a member of a marker when it is
sandboxed, may read the marker and may not read the canary. *Measured on macOS 27.3:*
- 42 of the builder's own processes, sandboxed services of macOS, could read both a marker and the canary. Without the
  canary they would be taken for the agent's and killed.
- A marker must exist for the test to work, but the test goes by its path. A marker, or the whole folder, that was
  removed and made again found the same members. So x100 makes a missing marker again before it ends anything, where
  the plan made it an error.
- A command in a profile cannot leave it: applying another is refused, and so is running a setuid program.
- Processes started from the same profile file are not the "same sandbox" to Seatbelt. A command may signal only what
  descends from its own `sandbox-exec`, so a second connection cannot stop a process the first one left. On Linux it
  cannot see that process either.

*A signal reaches exactly one process.* The plan said macOS has no process handle to signal by. It has one: an audit
token holds a pid and its version, and `proc_signal_with_audittoken`, which Apple's `libproc.h` declares, refuses a
token whose process has ended or changed program. *Measured:* a token with another version was refused with `ESRCH`.
The membership test takes the same token. So a pid that was freed and used again is never signalled.

*The calls are in a crate of their own.* `x100-seatbelt` holds every `unsafe` block, in one private module, as
`x100-preview` does for Windows. The rest of the workspace still forbids `unsafe`. `sandbox_check` and the flavour of
`proc_pidinfo` that gives a pid's version are not public interfaces.

*How a command starts.* `/usr/bin/env HELPER confine ...` runs outside any profile. It writes its name, pid and unique
id to a named pipe in the markers' folder, the gate, and then becomes `sandbox-exec` with `exec`. The pid, the
terminal, the signals and the exit status are the command's own, with nothing in between.
- `env` is there because the helper runs outside the sandbox with the command's environment. macOS removes `DYLD_*`
  from the environment of its own programs. *Measured:* with `DYLD_PRINT_LIBRARIES` set, the loader reported 84 lines
  for the helper started directly and none through `env`. A `DYLD_INSERT_LIBRARIES` that named an agent's file would
  otherwise run it outside. A helper whose path holds a `=` is refused, since `env` would take it for a variable.
- Inside the profile, before anything of the agent's runs, `/bin/sh` checks that the gate is still there. A sandbox
  removes its gate first when it ends. So a command that was still starting either finds no gate and exits, or is
  already a member and is found.

*Who ends what.* Each sandbox has a watcher, `HELPER watch`, outside the profile. It is the sandbox's anchor.
- It is told by the kernel when a command's main process ends, however it ended, and then ends the command's members at
  once. This is what bubblewrap's process namespace does on Linux. So a harness that kills its connection with
  `SIGKILL` leaves nothing.
- It ends every member of the sandbox when the daemon lets go of it or dies.
- The polite signal goes to the command's process group, with the same grace as bubblewrap. What the main process
  leaves gets no second grace. The plan gave detached members one, which Linux does not.
- `stop_process` and a process's exit wait for the command's members, so the port is freed after they ended. `destroy`
  closes the gate and ends every member itself, then stops the watcher and removes the folder. If some process cannot
  be ended, `destroy` keeps the folder and its error names the processes.
- `Seatbelt::end_leftovers` ends the members of every sandbox folder on disk, for a daemon that finds folders of an
  earlier one whose watcher died too.

*How a set is ended.* x100 lists the user's processes, stops the members with `SIGSTOP`, and looks again at the pids
that are new until a look finds none. Then it kills the members and starts over. It is done when a full look finds no
member and no process that ended before it could be told apart. Such a process may have been a member that left a
child. After 10 seconds it gives up and says what still runs.
- *Measured:* the plan's way, a full look and then `SIGSTOP`, did not end a process that forks and exits without pause:
  each copy lived less than a full look takes, 6 to 11 ms over 460 processes. Looking only at new pids does. Eight such
  chains written in C ended in 35 ms on average and 52 ms at most, over 50 stops. With one look between stopping and
  killing it was 50 ms and 107 ms.
- With processes that vanished unseen ignored, 1 of 50 stops said it was done while a chain still ran.

*Every sandbox proves it first.* `create` starts a command that detaches a `setsid` child. It must find the child by the
sandbox's marker, must not find the daemon, and must see the watcher end the child after the command ends. If any of
that fails, `create` returns an error and there is no sandbox. The daemon's startup probe creates a sandbox, so it
proves this too, with no code of its own. *Measured in a debug build:* creating a sandbox takes 58 ms (39 before), a
command that does nothing 39 ms (31 before) and `destroy` 12 ms (1 before).

*Tests* (`tests/contract.rs` and `tests/seatbelt_ending.rs`): the contract's `destroy_ends_everything`,
`stopping_a_connection_ends_its_background` and the next connection finding files and a server now pass on `Seatbelt`.
A new contract test, a connection that ends by itself ends its background, runs on every backend. Each rule was
removed in turn:
- With every sandbox's markers readable by every command, 10 tests fail.
- With a watcher that ends no command's leftovers, no sandbox can be made and 33 fail.
- With nothing ended when the daemon goes, 2 fail.
- Without `env`, without the gate's check, or without making lost markers again, 1 fails each.
- With `destroy` or `stop_process` leaving the ending to the watcher, 3 and 2 fail.
- A sandbox dropped without letting go of the watcher fails 1.
- The rule about vanished processes has a unit test, since the end-to-end test meets it too rarely.
- The canary was not removed in a run, because that would have killed macOS's own services. A test keeps a process in a
  profile that may read everything beside a sandbox that is destroyed, and it survives.

*Limits.*
- A process started for the agent by a system service would have no profile and would not be a member. Since step 4 no
  service can be reached (point 5).
- If both the daemon and the watcher are killed, the agent's processes run until a daemon ends the leftovers.

*A mark that is gone (2026-12-24).* macOS answers "refused" for a path that does not exist. So once the canary is
removed, every sandboxed program that may read files looks like a member. This paused 18 of a Mac's own services, the
keychain's among them, when a sandbox's folder was removed while its watcher was ending it. So each look at the
processes ends by checking that the canary and the sandbox's mark are still the same files. If not, the ending fails and
says so, before anything is signalled. Whatever was paused and not ended is resumed when the ending returns.
*Measured:* it answers the same for an ended process, for one that has become another program since, and for a name it
can't resolve, so a refusal alone proves nothing. The canary is asked about first and the mark last: a "may read" for the
mark then shows that the process was still the one asked about. A paused process is found again by the identity that it
keeps when it becomes another program.

*Daemon start:* on macOS the daemon's start calls `end_leftovers` on the sandboxes' folder before it removes that
folder, whichever sandbox it now uses: the folder is the only record of what a crashed daemon left running. If the
ending fails, the daemon says so, makes no sandbox and starts no agent in one. `tests/seatbelt_leftovers.rs` starts a
daemon on its own folder with a sandbox left by a dead watcher, once in `Seatbelt` and once in another sandbox, and
sees its member ended.

**4. Logins. decided (owner, 2026-12-20)** On macOS a Claude terminal connection does not use the builder's local
login. The builder makes a long-lived token once with `claude setup-token`, x100 keeps it in the vault, and the proxy
adds it to the agent's requests to `api.anthropic.com` and to no other host. No token is inside the sandbox, so nothing refreshes and no file of a login is shared.
This changes the decided "a terminal connection uses the builder's local login" for macOS. It is the follow-up that
"What a sandbox shows of a login" already describes, the placeholder the proxy swaps.

Why not the local login:
- Claude Code 2.1.353 refuses to write its credentials through a link (read from its program: "Refusing to write
  through symlink"). So the trick of a link to the builder's file does not work.
- A copy per agent lets one agent's refresh sign out the others and the builder, and splits Claude Code's refresh lock,
  as the review of the first version of this plan showed.
- A login in the keychain cannot be used inside a sandbox at all. *Measured:* `security find-generic-password` for Claude
  Code's item answered "could not be found" inside, while the item exists.

Without a token in the vault, the Claude harness on macOS is passed over, with that reason and what to run. Other
harnesses that need a login get the same treatment when they come to macOS. Whether Claude Code accepts the proxy's
token in place of its own, with no login of its own inside, was the first thing step 5 measured: it does.

*Built (step 5, 2026-12-23), on Linux and macOS.*
- *A token is a third way to connect Claude Code*, beside a login directory and an API key (`HarnessAuth::Token`, chosen
  in Settings). The builder pastes what `claude setup-token` prints. x100 never runs that command. The token goes into the
  vault with `api.anthropic.com` as its one host and no commands, and leaves with the account.
- *The connection is the terminal one.* `CLAUDE_CODE_OAUTH_TOKEN` holds the credential's reference, which Claude Code
  sends as it would a token, and the proxy swaps it in the header. So `api.anthropic.com` is opened by the proxy for
  such a connection, not passed through as for a login, and no other host is passed through.
- *Its `.claude` is a folder of the agent's own*, the one its sessions are kept in for an API key (`session_dir`). No
  login folder is shown, and nothing of the Keychain is linked.
- *On macOS a Claude login is passed over while agents run in a sandbox*, a login directory the builder connected
  included, and the reason says what to run. With `run_without_sandbox` on, the login works, since nothing hides the
  Keychain. On Linux the login stays the default, and a token keeps it out of reach of the agent's commands.
- *A harness with no key of its own never takes an account's token* (`credential_for` in `x100-orch/src/spec.rs`).
  Both name the same host, and the token would go out as an API key.
- *Nothing refreshes a token.* When the provider refuses it, the harness is blocked as for a refused key, and the
  builder is told to make a new one and replace it in Credentials. Settings shows the day the token was added.

What an agent can still do with it: make requests to `api.anthropic.com` that carry the token, as with a login or a key.
Whether the proxy should allow only the paths Claude Code uses is open, until a real token shows what it may do.

**5. Mach services, Unix sockets and Apple events. built (step 4, 2026-12-21)** A port rule covers none of these.

*An agent has no line to launchd.* Every process inherits a "bootstrap port", its line to `launchd`, which hands out
every other service and runs the user's background jobs. The launcher lets go of it just before it becomes
`sandbox-exec`, and what it starts inherits none. It lets go of the registered ports and of the exception ports, which
lead to the crash reporter, in the same place. So a crash inside leaves no report.
- *Why the profile is not enough.* *Measured:* with every service denied by name, a command inside could still start and
  disable a job of the user's own with `launchctl kickstart` and `disable`, and print the login session's services. It
  could not add a job. No rule stopped it without breaking ordinary programs. Apple's BlastDoor profile filters these
  messages by number, but applying such a filter needs an entitlement (`sandbox_apply: Operation not permitted`).
- *It cannot be taken back.* A test program tries every special and registered port it inherits, and none answers as
  `launchd` does.
- *So no service can be looked up at all.* *Measured:* 2,076 of the machine's services answered outside, 20 in a
  sandbox of step 3, all of them allowed by `system.sb`, and none now. That closes `open` and LaunchServices, Apple
  events, the clipboard, preferences, the keychain, screen capture, and the services that use the network for their
  caller. The profile also denies every service by name, a second lock for the first.

*What an agent may ask of the kernel.*
- *Other processes.* On macOS a program may read the arguments and the environment of the user's other programs,
  Apple's own excepted, and tokens are often in them. *Measured:* a sandbox of step 3 could. The profile now denies
  `kern.procargs*`, the process table (`kern.proc.*`) and `process-info` of anything but the sandbox's own processes.
- *Unix sockets* outside the sandbox's folders are denied. `system.sb` allows the system log's, and the profile takes
  that back.
- *The machine's connections and hardware.* The lists of open connections (`net.*pcblist`) and the properties of
  devices, the serial number among them, were readable and are denied. No driver could be opened, before or after.
- *System V memory, queues and semaphores.* *Measured:* no rule on `ipc-sysv` stopped a command from making one. It
  could not use what it had made, and nobody inside could remove it, while the machine has room for 32 pieces of
  memory. The six system calls are now denied.
- *Another process's task.* `task_for_pid`, `task_name_for_pid` and `ptrace` on a process outside are refused.
- *Priority.* `(allow system-sched (target self))` lets a program lower its own priority and put itself in the
  background, so `nice` and `taskpolicy -b` work and the cargo shim can run builds. *Measured:* without it both failed
  with `setpriority(): Operation not permitted`, and `taskpolicy` exited 70. Raising `nice` again is refused by
  the kernel, as outside. The background is not one way: a program can take itself out of it again, which harms
  nothing outside, and the shim's `nice -n 19` still holds then. Still refused: a command's own child by its number, a process outside, its process group,
  and all of the user's processes. *Measured:* a bare `(allow system-sched)` let a command lower a process outside.
- *Setuid programs* such as `crontab`, `at`, `su`, `sudo` and `ps` do not start.

*Files, after the PC's review.*
- *A file has other names on macOS:* `/System/Volumes/Data/Users/...` and `/.vol/DEVICE/INODE`. *Measured:* both are
  refused as the plain name is, for reading, writing and looking. A test holds it.
- *A file is not named by its number.* *Measured:* `fsgetpath` and `fsgetpath_ext` turn an inode number into a path and
  ask no file rule, so a loop over the numbers listed every name on the disk. The profile refuses both calls, and
  `openbyid_np` and `searchfs` with them. Xcode's `xcodebuild` crashes without `fsgetpath` when it can't reach
  `coreservicesd`, and then the first `cc` in a new home finds no compiler. So that one program, by its path, may still
  make the call. An agent can't load its own code into it. Another program of Apple's may turn out to need it too.
- *What Homebrew's services keep.* The profile shows `/opt/homebrew`, and `/usr/local` through `/usr`. Databases and
  other services keep their data in `var` there and their configuration in `etc`, as files of the builder's. Reading
  both is denied, but for the certificates, OpenSSL's folder without its `private`, and Git's configuration in `etc`.
  Homebrew's Node does not start without OpenSSL's settings. A program that needs more of `etc` cannot read it, unless
  the builder shares it with the project. A program of the machine's that is shown whole can be all of `/opt/homebrew`,
  so these rules are repeated after each such program. A folder the builder shares is not cut down.

*The daemon's terminal.* A daemon started from a terminal passes that terminal on to what it starts, and the profile
allows `/dev/tty`. So the launcher lets go of its terminal unless its own input is one, as it is for a connection that
runs in a terminal the daemon made for it.

*A rule needs a filter to undo one of `system.sb`'s.* *Measured:* `(deny mach-lookup)` changed nothing, since
`system.sb` allows services by name. `(deny mach-lookup (global-name-prefix ""))` denies them all.

*What does not work inside for this reason:*
- *The user's name by number.* `whoami` prints `501`, and Node's `os.userInfo()` and Python's `pwd.getpwuid` fail.
  Programs that read `USER` or `HOME` are not affected, so the daemon should set `USER` and `LOGNAME`.
- *The system's certificate check* (`trustd`). A program that relies on it cannot check a certificate. Node carries its
  own roots and does not need it. No TLS connection was tried in this step: how programs trust the proxy's certificate
  is part of step 5.
- *A browser that needs the window server.* See below.

The rest of the toolchain needs no service: `git`, `node`, `npm`, `cargo`, `rustc`, `cc`, `swiftc`, `python3`, `make`,
`codesign`, `zsh` and Claude Code start and work. `mktemp` and `swiftc` failed in step 3 and work now, because without
the service that names the user's temporary folder they use `TMPDIR`.

*Tests* (`tests/seatbelt_escapes.rs`). Each checks its effect from outside, and all but the desktop one also show that
the same thing works outside. Each rule was removed in turn, and one test failed each time:
- Keeping the line to `launchd`: the `launchd` test.
- Keeping it and allowing the services: the services test. Allowing the services alone changes nothing, as the first
  lock still holds.
- Each of the `process-info`, `kern.procargs` and `kern.proc` rules: the test of other processes. It also fails if a
  command cannot see its own child.
- The system log's socket: the socket test.

- Each of the rules for connections, device properties, System V calls, the exception ports, the daemon's terminal, and
  Homebrew's folders: the test named for it.
- The priority rule, removed or widened to a bare `(allow system-sched)`: the priority test.

The file names, the tasks, the drivers and the setuid programs were refused already. Their tests keep it so.

The Apple event was tried only without a line to `launchd`, so no prompt could appear on the builder's screen.

*Found on the way, not part of this step:*
- Claude Code stops at start because it wants `/tmp/claude-UID`. With `CLAUDE_CODE_TMPDIR` set to the sandbox's own
  folder it starts. The launcher sets it beside `TMPDIR` (step 5).
- A command inside cannot make a pseudo-terminal, as `script` does, or a named POSIX semaphore, as Python's
  `multiprocessing` does. Neither is allowed yet.

**A browser. built (step 6, 2026-12-23)** The headless Chromium of x100's Playwright runs in the agent's own sandbox,
as one of its commands. Agents use Playwright as it is.

*What Chromium needs.* Chromium's processes find each other through `launchd`. The browser registers a port under
`org.chromium.Chromium.MachPortRendezvousServer.<pid>` with `bootstrap_check_in`, and each child looks it up with
`bootstrap_look_up` and asks it for the rest of its ports. An agent's sandbox has no line to `launchd` (point 5).
*Measured* with Playwright 1.64.1 and Chromium 156: as one process (`--single-process`) it runs there with nothing
opened, but a second browser context fails, even after the first is closed, and Playwright's test runner makes a context
for each test. It fails so outside a sandbox too.

*The port library.* A new task inherits the ports its parent registered with `mach_ports_register`, so the rendezvous
needs no `launchd`. `x100-seatbelt/ports/ports.c` is a small library that answers the two calls for names with that
prefix only. `bootstrap_check_in` makes a port and registers it, and `bootstrap_look_up` returns the one the process
inherited. Every other name goes to the system's calls unchanged. The crate's `build.rs` compiles it with the system
`cc` and the crate embeds it, so nothing new is installed. On Linux the build script does nothing.

*How it is reached.*
- `Seatbelt::browsers` names the installed browsers. The sandbox then writes the library into a folder of its own and
  makes a second folder (`Sandbox::browsers`), for `PLAYWRIGHT_BROWSERS_PATH`, in which the browser's program is a
  stand-in. The agent may read both and write neither.
- The daemon sets `Seatbelt::browsers` to the builder's Playwright cache, and an agent's toolchain points
  `PLAYWRIGHT_BROWSERS_PATH` at `Sandbox::browsers` when the sandbox has one. Until the browsers are installed, a
  sandbox is made without that folder.
- The stand-in is a script that sets `DYLD_INSERT_LIBRARIES` to the library and execs the real headless browser. It adds
  `--no-sandbox` when that is missing, since Chromium cannot make a sandbox inside another. The browser's helpers
  inherit the setting.
- Full Chromium, with a window, is refused with a message that says to use the headless one.
- The browser reaches the same ports as the agent, since it is the agent's. A debugging port the system chooses is
  refused, so a tool that asks for one, as Puppeteer does by default, must use a pipe or name one of the agent's ports.

*What the library gives an agent: nothing.* It calls only `mach_port_allocate`, `mach_port_insert_right`,
`mach_ports_register` and `mach_ports_lookup` on its own process, which any program of the agent's may call without it.
A registered port passes only to the processes its holder starts after registering it. The launcher sets a command's
registered ports, bootstrap port and exception ports to none before the command starts, so a command inherits nothing
from the daemon, and what it registers reaches only its own descendants, which are in the same sandbox. Checked:
- The bootstrap port a browser inherits is none, so a name the library passes on reaches nothing. With the port kept,
  the agent's profile alone makes `launchd` refuse a lookup and a check-in, the rendezvous names included, with
  `BOOTSTRAP_NOT_PRIVILEGED` (1100).
- A second sandbox's browser looks up the first one's rendezvous name and finds nothing. So does another command in the
  first sandbox.

*Why the second sandbox went.* Until 2026-12-23 the browser ran in a second sandbox beside the agent's, whose only
purpose was a line to `launchd` limited to the rendezvous names. That line was the main risk: whoever took over Chromium
through a page held it, and it could start and disable the user's own jobs. Two sandboxes' browsers could also take each
other's names. Keeping it safe took a server outside the sandbox, a socket, a profile of its own that let only the
browser's program run, and code to hand the browser's files, pipes and signals across. With the library Chromium needs no
line to `launchd`, so none of that is needed.

*What the browser may do now.* What the agent may do. A page that takes over Chromium gets the agent's rights, where it
got the narrower ones of the second sandbox before: it may run other programs, load a library the agent wrote, read the
agent's home and write the worktree. Switches that name another program, such as `--browser-subprocess-path`, are no
longer refused, since the agent may run any program in its sandbox anyway.

*It ends with the agent's sandbox.* It is one of the sandbox's commands and carries its marks.

*What is left.* The recorder still starts its browser outside this sandbox, which is a step of its own.

**If Apple removes it, or `sandbox_check` changes.** The startup probe makes a sandbox, runs the membership test above
and destroys it. If `sandbox_init_with_parameters` is missing, refuses the profile, or the membership test fails, every
harness is passed over with that reason, and creating a project says so. Agents never run without a sandbox, except
through the builder's existing, unsafe `run_without_sandbox`. Containers do not help on a Mac today (#50, #51), so until
they are fixed the honest answer is that agents do not run.

**Performance**, as the decided line asks, for each backend: the time to make a sandbox, the time to start a command in
one, and the overhead on a build of x100 itself.

**Not a default, nor selectable in a release, until steps 1 to 4 and the security review are done.** Until then
`Seatbelt` is reachable only with a development setting.

**Done when**, beside #57's own list:
- The contract tests pass on the Mac against `Seatbelt`. A test that cannot hold there is named with its reason, not
  weakened.
- Every escape test in points 1, 2, 3 and 5 is shown failing with its rule removed. These include Git settings and
  hooks planted for the builder's Git, an agent binding the daemon's block, a detached child after `destroy`, a command
  that is a member of another command's marker, and one connection's background ending while another's runs.
- With no sandbox available, the new-project error names the real reason.
- One Claude agent edits a file, runs a command, commits and merges inside it on the Mac, using the vault token.
- Linux is unchanged: the PC runs the sandbox and daemon tests (rule 8 of #1).
- An agent that did not write it does a security review.

**The order of work.** These wait on review of this plan. Each lands as its own pull request:
1. The launcher, the profile and paths, including Git's private store, its write list and its one live
   administrative directory, with the contract tests that need no network. It lands in two parts:
   - *1a, built:* the launcher, the profile and paths, with the contract tests that need neither the network nor
     Git's private store.
   - *1b, built:* Git's private store, its write list and its one live administrative directory, with the Git
     contract tests.
2. *Network, built.*
3. *Ending everything, built.*
4. *Mach services, sockets and the escape tests, built.*
5. The vault token for Claude on macOS.
6. The browser.

The end-to-end check needs step 5.

**Nothing runs a real agent under `Seatbelt` before step 4 lands.** Steps 1 to 3 take Apple's `system.sb` whole, and
with it the Mach services it allows. The known Seatbelt escapes go through those services rather than files:
`launchctl submit`, `open` through LaunchServices, Apple events, and `defaults write` through `cfprefsd` into another
application's settings. Point 5 tests each of them, in step 4. Until then the backend is used by its own tests only,
and no daemon code, setting or development switch chooses it (the PC's condition on #75).

The profile lets a command write to `/dev/tty`, its controlling terminal. Since step 4 that is only ever a terminal
the daemon made for it (point 5). It also lets a command change the modes of a terminal (`file-ioctl`, 2026-12-24).
Without that Claude Code draws its screen and can't take a key at a time, so its connection never starts. The rule names
every terminal, since the one of a connection isn't known when its sandbox is made. It helps only with a terminal that
is open already: opening another one is refused, for reading and for writing, and a test holds that.
A command can't type into its own terminal either (`TIOCSTI`), as one that Claude Code runs might to answer a question
on Claude's screen. *Measured:* macOS allows it outside a sandbox, and asks the profile for `hid-control`, which is
not allowed and must stay so. A test holds this too.
`x100d --test claude_token` runs Claude Code in it through a real daemon.

### What a sandbox shows of a login

**proposed (the builder's direction, 2026-11-28: the least a harness needs, read-only where possible, only the
files it must write, never another harness's login, never other agents' session history)** A terminal connection's
program needs its login to run, and rewrites it when the token refreshes, so the login cannot be read-only. Each
harness names the files of its login directory its program needs (`Harness::login_files` in `x100-harness`), and
a sandbox shows those and nothing else of any login (`login_view` in `x100-orch/src/sandbox.rs`):

- **One login, the connection's own.** A sandbox shows the login of the harness its agent's connection runs on, and
  none of another harness's or another account's. A sandbox made for one login is made again when the agent's
  next connection runs on another login, or on none, and the processes in it end with it, as when the project's
  shown paths change.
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
  connection's failure says what happened and what to do (`failure::login_not_saved`): sign in again outside x100,
  since the provider may already have replaced the refresh token the builder's file holds. How often Codex
  0.171 refreshes was not found in its program. Hiding the token itself from the agent's commands needs the
  token out of the sandbox: the builder's long-lived token in the vault and a placeholder the proxy swaps, a
  follow-up that changes the decided "a terminal connection uses the builder's local login" and is the builder's to
  choose.
- **What stays.** The program reads its token, so a command the agent runs can read the token too: the
  exception under [Harnesses](#harnesses). x100 opens no file of a login.
  A connection run without a sandbox (`run_without_sandbox`) uses the builder's login directory itself.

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
- Each sandbox writes its own common directory. The daemon seeds its config once with the repository format,
  file handling settings and an agent identity. Local config, hooks, reflogs, rerere,
  local branches, tags and packed refs belong to the agent and persist across connections. Scratch worktree
  registrations live in the sandbox directory. Destroying it cleans the registrations and checkouts in its tmp.
  Avoid running host Git directly inside `.x100/git/*/common`. The agent can write `common/config`.
- The private object directory has a read-only alternate containing the project's objects. The daemon
  validates the objects it takes and advances only the branch assigned in its own records.
- Project branches outside `x100/` appear under `refs/remotes/` through a separate read-only mount.
  For example, `git diff main` resolves the remote-tracking ref unless the agent creates a local main.
  Deleting an absent local branch reports that Git cannot find it. Updating an advertised upstream ref
  fails when Git tries to lock it. These names are symbolic refs to read-only tips under `upstream/`,
  so Git skips them when packing private refs. The upstream view mirrors only branches. The builder's
  tags, `refs/notes`, stash and sibling branches stay in the project repository. `git describe` and
  `git tag -l` see only the agent's tags.
- the worktree's administrative directory read-write, for what git writes there (its index, `HEAD`, `ORIG_HEAD`,
  `logs/`, a rebase's state), but the files that say which repository the worktree belongs to (the worktree's
  `.git`, the directory's `gitdir`, and its `commondir` as shown) and its per-worktree configuration
  (`config.worktree`, made an empty file of its own, whatever was there) read-only. Each must be a file of its
  own, never a link, or no sandbox is made over the worktree, since a bind follows a link.

Names under `refs/x100` inside a sandbox are informational only. The daemon resolves checkpoint names
in the project repository and restores that commit. Private loose and packed refs can name anything
in the sandbox. Only the assigned branch's tip is considered for import.

A reviewer can inspect a reported commit by ID with `git show` and `git diff`, and run it in a detached
scratch worktree with `git worktree add --detach "$TMPDIR/review" <commit>`. Keep scratch checkouts under
`$TMPDIR`. A checkpoint would stage a nested checkout inside the persistent agent worktree because it is
unregistered in the host repository. The primary worktree stays on its assigned branch. Git runs local hooks
inside the sandbox. The daemon's Git uses its own configuration and disables hooks.

**The daemon's commit of a worktree** (`Git::commit`) runs one at a time per worktree in the daemon, so a report
and a handoff that commit the same worktree in the same second make one commit and no error. Before, the second
found nothing left to commit, which git says only on its standard output, and the error carried only standard
error, so it read "could not commit …: " with nothing after it (log #24730). It never runs `git commit`
(2026-12-20, #77). It stages into an index of its own, writes that tree, makes the commit with `commit-tree` on the
tip of the worktree's own branch alone, and moves that branch with `update-ref <branch> <new> <old>`. A tree the
same as the tip's is no commit. `HEAD` and `MERGE_HEAD` are never read, so an agent cannot point `HEAD` at another
branch after the check below and have the daemon's commit move it, as it could with `git commit`, nor choose the
commit's parents. A worktree with a merge, cherry-pick, revert or rebase in progress is refused, with how to drop
it. The daemon's merge
into a worktree (`Git::merge`) runs `git merge` with `GIT_DIR` set to a fresh directory of its own under
`.x100/merge`, which no sandbox shows. It holds a `commondir` file naming the repository, a `HEAD` naming the
worktree's own branch and a copy of the worktree's index. The copy replaces the worktree's index, under its lock,
once the merge is made, so nothing in the worktree's administrative directory steers the merge (`a_head_pointed_*`
tests). With git 2.34, `GIT_COMMON_DIR` in the environment did not resolve the repository's branches, so the file
is used. A copy of an index keeps the original's modification time, which git compares with its entries' to catch a
file changed in the same second at the same size (`commits_of_one_worktree_at_once_make_one_commit_and_no_error`).
Every git error the store reports carries what git said on standard error and then standard output, with each URL in it
and in the command cut as egress lines are: no user information, and no path segment that looks like a secret.

The daemon's git takes what the sandboxes wrote before it reads or moves a branch (`Git::sync_in`): for each
private store whose ref moved, the objects its new tip names that the repository lacks go through `pack-objects`
into `index-pack --strict`, which computes every object's name from its content, then the tip must resolve with
the repository's objects alone, then the branch moves, by a fast-forward only. A tip that fails any of it, an
object whose content is not its name among them, leaves the branch where it was and is written to the daemon's
error output. A branch the daemon moves itself, by a merge into the worktree, is written back to the private ref
(`Git::sync_out`) unless the sandbox moved it meanwhile. Both syncs reuse the last upstream refresh while the
advertised branch tips and backing directories are unchanged. Before it commits a worktree it takes the objects
the worktree's index names that only the private store has, and it refuses to commit, merge or land in a worktree
whose `HEAD` no longer names its own branch, which would otherwise move main, or whose `.git`, `commondir`,
`gitdir` or `config.worktree` is a link, or whose `config.worktree` is not empty. What it reads of a store, a ref
above all, it reads only from a file of its own, never through a link, and never repeats what a ref held; what it
writes there, it writes by a new file renamed over the old, which replaces a link rather than writing through it.
Every git x100 runs also has `gc.auto=0` and `maintenance.auto=false`: x100 never packs the builder's repository
itself. Every git x100 runs has `core.fsmonitor` and `core.hooksPath` off on its command line, which no
configuration overrides: a `core.fsmonitor` planted in a worktree's configuration ran its program outside the
sandbox under x100's own git on the base commit (`a_planted_fsmonitor_runs_nothing_outside_the_sandbox`). A
filter, diff or merge driver a worktree's `.gitattributes` names is defined only in configuration that host git
reads (the repository's own config, never shown in the sandbox, and the builder's own global and system files,
which no sandbox shows), so an agent can pick among the builder's own drivers, such as git-lfs, and not name a
program of its own for host git to run.

**A repository inside a worktree (2026-12-20).** Git asks a nested repository that its index names for its status, and
that run reads the nested repository's own configuration, which the agent writes: a filter named there ran under x100's
own git, outside the sandbox. No flag stops it for `git add`. So the daemon stages in an index of its own under
`.x100/index`, which no sandbox shows, and takes nested repositories out of it first. Git then adds each again at its
current commit without running anything in it (`Git::stage`, `a_nested_repository_runs_nothing_outside_the_sandbox`). A
nested repository with no commit checked out (for instance after `git init`) cannot be added by `git add -A`, so
`add_all` leaves it out of staging with a literal exclude pathspec while still staging the rest of the worktree and
running nothing inside any nested repository (`a_nested_repository_with_no_commit_is_left_out_of_staging`). A
submodule that is not checked out keeps its entry. For a commit the daemon holds the worktree's `index.lock` from before
it stages until its index has replaced the worktree's. It reads the files of a conflict from the index, not with
`git diff`. This covers x100's own git only. The builder's plain `git status` in an agent's worktree still runs what a
nested repository there names.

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
folder of that name further down is as often source (a Rust module, a Gradle convention). The runtime files Claude
Code writes in a working directory are left out too, at any depth: in `.claude`, `scheduled_tasks.lock`,
`scheduled_tasks.json`, `agent-registry.json`, `first-run`, and the folders `worktrees`, `checkpoints`, `mailbox`
and `routines/.state`. That is the list Claude Code 2.1.347 itself writes under `# claude-code-runtime`. The rest of
`.claude`, such as `settings.json`, skills and routines, is the project's and is committed (2026-12-17, after
`.claude/scheduled_tasks.lock` reached a worker's commit on T-001; `x100-store --test git`'s
`the_daemons_commit_leaves_out_claude_codes_runtime_files`). A pathspec of the
daemon's own command, not an exclude file: `.git/info/exclude` and `core.excludesFile` would change the agent's
own `git add` too, which stays as it was, and the private store's configuration is the agent's own. A file
already tracked under one of them keeps what was committed of it until an agent commits a change itself. Why: on
2026-12-02 an agent's connection ended before it had written a `.gitignore`, and the daemon's commit of its worktree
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
work included. Without a sandbox (`run_without_sandbox`) a connection writes the
repository itself, and its worktree's private store, if a sandbox left one, is taken and removed.
`x100-sandbox --test contract git_inside_cannot_touch_the_repository` checks the wall on bubblewrap and the
container backend (Docker), and `x100-store --test git` the taking. Not verified on macOS.

## A repository x100 did not create

**decided (owner, 2026-11-17)** x100's own repository is a project in x100, and its project lead, leads and workers do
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

- Agents' branches are `x100/<agent>-<run>` and their worktrees `.x100/worktrees/<a>-<r>`, the project lead's
  `x100/<agent>` in `.x100/worktrees/<a>`, as for any project. Main is
  whatever branch the folder has checked out, whatever it is called (`branches::branch_of`, unchanged).
- A merge into main lands by a fast-forward of the builder's checkout (R7). Uncommitted work it does not touch
  stays; work it would overwrite makes git refuse it, and the merge goes back as a failed one does.
- No sandbox shows the builder's checkout: an agent sees its own worktree and its private git store
  (`x100_sandbox::git_paths`), so uncommitted and ignored files, `site/` and `CLAUDE.local.md` among them,
  are out of every agent's sight. The repository's own git directory stays out of the sandbox, and the agent's
  private common directory is seeded once with a sanitized `config` holding only what git needs to open the
  repository, so a remote's address is not visible (see [What a sandbox shows
  of the repository](#what-a-sandbox-shows-of-the-repository)).
- Nothing pushes. x100's own git runs have hooks off and a fixed identity, and no connection holds a credential for a
  remote.
- Git looks for the repository in the project's folder alone (`GIT_CEILING_DIRECTORIES`): a folder whose `.git`
  was removed is never taken for part of a repository above it. Before R12 it could be, and a test's project
  under this repository's `target/tmp/` left a worktree registered in this repository.
- Closing: x100 has no Close. The builder stops everything and removes the worktrees, the `x100/` branches, the
  `refs/x100/` refs and the exclude line by hand, which `docs/DOGFOOD.md` lists.

**The project's sandboxes.** `Settings.sandbox: SandboxSetup` (serde default: nothing), the builder's alone as the
fold enforces, set with `SettingChange::Sandbox`:

- `show`: host paths every sandbox of the project shows read-only at the same path, beside the daemon's
  `sandbox_programs`: each agent's sandbox and the check command's. An agent's sandbox made
  before a change is made again at its next turn, on a new connection (R16, which also adds the paths the builder
  grants: [The builder's paths outside the project](#the-builders-paths-outside-the-project)).
- `env`: variables given to every command there: each harness's connection, a `start_process` process, the project's
  preview, the check command and one that runs after a merge. (2026-12-25) They are set inside the sandbox, by
  `/usr/bin/env` in front of the program (`CommandLine::with_vars`), and no program outside is given them. Before, the
  programs that enter the sandbox ran with them too, and with `LD_LIBRARY_PATH` naming a folder an agent can write to,
  they would have loaded the agent's code outside. On a Mac without system integrity protection `DYLD_*` did the same.
  A port x100 gives a process still wins over a `PORT` of the project's.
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
tells cargo and rustup where they are: every agent's, check's and preview's sandbox, and every
process an agent starts, gets `CARGO_HOME` naming the `.cargo` and `RUSTUP_HOME` naming the `.rustup` it shows
(`sandbox::toolchain_env`), given before the project's own variables, which win. Each connection has a home of its
own, so before this every new connection fetched the registry and installed the toolchain again into it: about 5 GB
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
installer failed outright. Every sandbox (an agent's, a check's and a preview's) now shows read-only, and is given first on `PATH` (`Sandboxes::build_env`):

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
project lead's sandbox runs v40 first
on its `PATH`, is given the variables, sees the browsers, and its start pack names both.

**Disk.** Two rules:

- **A build room per agent.** With `build_room` set, a connection of the project starts only while the disk has
  `disk_needed(floor, build_room, live)` free: the daemon's `disk_floor`, and the build room once for the new connection
  and once for each of the project's live connections, each of which may be building and has not yet written all it
  will. Refused, the agent is queued with `Incompatible::BuildRoom { free, needed, builds }`, a capacity reason
  like `DiskLow`, and tried again as room frees. A check waits for the floor and one build room. With a build room
  of 70 GB and the floor of 25 GB, four builds need 305 GB free.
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
`slot0` to `slot<n-1>` missing in the folder (`ensure_slots`), leaving the others as they are. Every agent's, check's and preview's sandbox, and every process an agent starts, shows both folders read-only, with
the shim's `bin` first on its `PATH` and the slots, their number and the floor in `X100_BUILD_SLOTS`,
`X100_BUILD_SLOT_COUNT` and `X100_BUILD_MEMORY_FLOOR`, and the agent's lock in `X100_BUILD_LOCK`
(`Sandboxes::build_env`). For a command that compiles
(`build`, `check`, `clippy`, `test`, `bench`, `doc`, `rustc`, `fix`) the shim takes the first free slot and holds
it with `flock -o` while cargo runs. Where there is no `flock` program, as on macOS, the sandbox's helper takes
the same `flock(2)` locks (`x100d-sandbox lock`, with the options of `flock` that the shim uses), so the slots,
the agent's lock and the builder's wrapper still meet on Linux and on macOS alike. Inside the slot, it waits for
the memory floor (not on a machine with less memory than that in all). It reads free memory from `/proc/meminfo`
where there is one, else from `x100d-sandbox memory`, which prints the total and the free memory as
`x100_sandbox::memory::memory` reads them, the same function the daemon's room uses. Then it runs cargo under `nice -n 19` and `ionice -c 2 -n 7`, or `taskpolicy -b` where there is no `ionice`, as
on macOS; without them it runs cargo as it is. In a Seatbelt sandbox the profile allows
`(allow system-sched (target self))`, so a program may lower its own priority and `nice` and `taskpolicy -b` run
cargo. Raising `nice` again, its child by pid, an outside process, a process group and the user's processes stay
refused ([Seatbelt on macOS](#seatbelt-on-macos), point 5). While every slot is held it says so
and tries again every two seconds. The held slot goes down as `X100_BUILD_SLOT`, so a cargo started under it
takes no second one. Anything else goes straight through, and so does `cargo run`, which would hold a slot as
long as the server it runs. `flock` needs only a read-only open, and so does the helper's `lock`, which opens an existing
file read-only and makes it only when it is missing, so an agent can take a slot but not remove,
replace or add one. Every compile counts, not only a whole workspace's: a build of `x100d` alone compiles nearly
all of it. A sandbox made before `build_slots_dir` changed shows x100's own folder and keeps taking those slots
until it is made again; the daemon's restart makes every sandbox again.

**No incremental data in sandbox builds (ADD-29, 2026-11-30).** `Sandboxes::build_env` also sets
`CARGO_INCREMENTAL=0` for every sandboxed process: an agent's, a check's and a preview's. The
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
- **Not verified on macOS with a container backend,** whose mounts cross a virtual machine, where `flock` across
  it was not tried. The slots, the lock and the floor were checked on macOS without a sandbox, by the x100d
  `contain::slot_tests` (issue 88).

**Build output, measured and capped (ADD-29, T-228, 2026-11-30).** Two builds at a time still left the disk
filling: the builder's disk fell under the start floor with about 340 GB of the team's build output. So the
daemon watches what each agent's builds leave, in three steps.
- **Measured after every turn.** When an agent's turn ends the project loop walks its build output off the
  project's writer lock, on the blocking pool, and records the result as `BuildOutputMeasured` when it changed.
  It is a fact folded into the agent's record (`AgentRecord::build_output`): its cargo target directories with
  the disk each takes, largest first. Each of the agent's runs in the terminal's Agents tree
  (`team_view::builds`, a dim suffix on the run's line), the tooltip of each of its runs' tabs in the app
  (`words::builds`), and the builder MCP's `team` say `builds 12.3 GB`, and
  `over the 30.0 GB cap` past the cap. The walk covers the agent's worktrees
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
  tasks: not `Working`, with no lease that is not warm (mid-turn, starting or stopping), and no process of its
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
- **A missing lock file is safe.** `flock(1)`, or the helper's `lock`, makes `.x100-building` when the first build that takes a slot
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
and the same append adds `FileAdded` with a `text/plain` file `check-<run>-<commit>.log` before `Checked`, whose
`CheckRun.log: Option<FileId>` names it (`#[serde(default)]`: a run stored before R12 has none). The file is
credited to the agent whose work was checked (`Party::Agent`), so the builder's comment on a line of it reaches
that agent as a comment on its recording does: `Party` has no daemon, and widening it would let a daemon be a
task's delegator. A pass reused for the same files names the earlier run's file. A run the log does not take
leaves no bytes behind unless another file holds the same. Review names the file under the check in both
clients. In the app, selecting its name opens the log in a file tab. A check that could not start has no log.

**The rules in `AGENTS.md` reach the agents.** No harness reads an instruction file of its own: Claude Code runs with
`CLAUDE_CODE_DISABLE_CLAUDE_MDS` and Codex with `project_doc_max_bytes = 0`, so that nothing of the builder's own
setup reaches an agent. Every start pack now carries the repository's `AGENTS.md` as committed on the project's
main branch, up to 16 KiB, under THE REPOSITORY'S RULES, for every position and every harness alike. What an agent
changes in the file counts once it is merged; what the builder has not committed does not count.

**Long commands.** A connection that waits on a command it started is taken over after six stall timeouts, thirty
minutes by default, and a real Claude Code connection ends a command of its own after ten minutes at most. The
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
message of the builder's to the project lead, and be one of the mentions `access::mentions` finds in that message as
written (the fold cannot follow links or know the builder's home, so where it leads is the daemon's to check);
a `Request` must name an action the builder approved whose request is for that same path, kind and access. A revoke is the builder's alone too. An `@` grants read-write, as the owner
asked; an agent asks for read alone where it only needs to look, as for a toolchain, and the builder approves the
access it asked for.

**`@` in a message.** The body carries the paths, and `ChatSent.granted` answers with where each leads, links
resolved, in the order named. `access::mentions` reads `@/a/path`, `@~/a/path`, `@~` and the quoted `@"/a path"`,
at the start or after a space or an opening bracket, so `@lead` and an address are not paths. A mention without
quotes ends at the first space, and carries `longer`: what it reads as with each further word of its line, up to
the next `@`. Before the append the daemon looks at each: where one of the `longer` readings exists
(`x100_orch::access::ambiguous`), the message is refused naming it and its quoted form, since x100 cannot tell
which was meant; otherwise the path must exist and pass the line below, links resolved
(`x100_orch::access::look`). The grants are in the same append as `MessageSent`, after it and before the project lead's
inbox item, so the project lead's turn on the message has them, with a notice in the chat (`Route::DaemonToBuilder`) that
names where each mention leads, so a path taken by mistake is seen. One that cannot be granted refuses the whole
message, `rejected` with why, and nothing is sent: no agent is ever told of a path its sandbox does not show, and
the builder's draft stays in the box. The project lead's input for the message says what its `@`s granted.
`access::mention` writes a path as a mention that reads back as that path and no other: as it is, or quoted where
it holds a space or ends in punctuation, and not at all where it needs quotes and holds one.

**Paths written plainly, and requests.** The daemon spots them (`access::spotted`: words from the root or from
`~`), and the project lead's input for a builder's message lists those no grant covers and outside the project, with how
to ask. The project lead or any agent asks with the tool `request_access { path, access, reason }`, offered to every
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
the setup also shows is writable when it says so. Every agent's sandbox has it, the check command's too. Neither backend can add a mount to a sandbox once it is made (bubblewrap's namespace and a
container's mounts are fixed at start), so a sandbox is made again when what it should show changes:

- After a grant, an agent's next turn is on a new connection in a new sandbox. Before a turn, a warm connection whose
  sandbox does not show what the project's does is retired, `RetireReason::SandboxChanged`, and the next connection
  starts from the start pack. A turn already running keeps what it started with, so a request approved while the
  agent waits is seen in the turn the decision brings.
- After a revoke, nothing waits for a turn to end. `projects.revoke_access` answers once every connection of the
  project has ended, one in a turn too (`StopReason::AccessTakenBack`, a takeover like the builder's stopping a
  connection), and every sandbox that still showed the path is gone with what ran in it, its processes recorded as
  ended with their sandbox. Each agent goes on in a new sandbox.
- Background processes started with `start_process` go with a sandbox made again, after a grant at the agent's next
  turn and after a revoke at once.

A mount can't be renamed from inside, but an ordinary folder above it can, and the mount goes with it. So where a
read-only mount sits below a writable one, `x100-sandbox` makes every folder between the two a mount of its own, bound to
itself. What was shared read-only then stays at its path. An agent can't rename or delete those folders, and moving a file
from one to another is a copy. A read-only path that is reached through a symbolic link is not covered.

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
  [Delegation, the inbox and waiting](#delegation-the-inbox-and-waiting)). A project lead or a lead checks the
  recordings when it reviews, and may record the work it has accepted from several workers together, but its
  own report is covered by the recordings of the agents under it: a project lead's by its leads' workers'.
  A Review run may record the task it reviews while that task waits for its verdict, from its own checkout, and
  attaches the file to its `comment` to show a fault (issue 214). Such a recording is in the task's thread but
  never counts as the evidence of the author's report.
- **Target.** Either an address the project exposed with `start_process` and a port, or a page under it, or a
  file in the worktree the agent's connection works in, its task's, which the recorder serves read-only on a
  loopback port of its own for that recording only. It refuses `..` and links that lead out of the worktree.
  Any other address is refused. An exposed server is given up to 15 seconds to answer its first request, since an agent records right after it
  starts one.
- **Steps.** `click` a selector, `type` text into a selector a key at a time, `press` a key, `wait` up to 5
  seconds, `visit` another path of the same address. At most 30. A frame follows each step, and a ring marks where
  a click lands. Identical frames merge. The page defaults to 1024 by 640. One optional first
  `viewport` step sets the width from 240 to 1920 and height from 240 to 1200 before navigation.
  The GIF loops and the whole recording has 90 seconds.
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
  reporter's holds for the reporter too, so when a lead's UI worker could not record, the lead and then the project lead pass its
  reason on to the builder, once each, since each reads only the reports on the tasks it handed out. A
  project lead's or lead's own changes are refused first, as that section says. The report records what was found:
  `Shown::Recorded` with the files, `Shown::Missing` with the pages and the reason, or `Shown::Nothing`. A plain
  script is not a page, since a server's code is a script too, so a feature that changes only a page's script is
  not caught.
- **The reviewer.** The delegator reads the evidence in the report: each file, where it was played and its steps,
  or "No evidence" with the pages and the reason. The builder sees the project lead's report in the chat and the recordings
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
daemon, which replaces references in the headers of outbound requests with values, for hosts the credential is allowed
to reach. A reference in the address or the body goes out as it is (#103): a host that works on what it is sent, such as
a model or a page others can read, could show the value in a form no scan knows. A credential that a host takes only in
the body, such as an OAuth client secret, does not work through the proxy. The proxy writes the `Host` header itself,
from the host it was asked to reach, so a request cannot be led to another site by that name on a network that serves
many. To see inside HTTPS requests the proxy ends TLS itself, with a certificate authority the daemon creates
and only sandboxes trust. Everything a connection emits is scanned for known values before it is stored or shown.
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

### Environment HTTP

**Decided** The builder grants a typed HTTP capability to a project environment. The capability
revision is the sequence of its last configuration event. Its purpose governs policy even when
the environment kind is Local. A fixed origin and optional base path contain canonical request
segments, with the query encoded separately. Configured prefixes match on segment boundaries.
Caller headers are limited to Accept, Accept-Language, If-Match, If-None-Match and If-Unmodified-Since.
The proxy fixes Host, Content-Length when applicable, and Accept-Encoding. It substitutes the
vault credential only in the daemon's approved authentication header and requires the reference to
be scoped to the project and destination. A connection failure or injection refusal never falls
back to an unauthenticated request. The proxy looks up the credential after the peer and TLS
checks and records injection once the authenticated request headers are sent.

DNS resolves before approval. The chosen IP and port are pinned and checked again at connection.
Private addresses need an exact IP grant. Plain HTTP also needs a loopback grant and a
non-production purpose. HTTPS verifies the name against the upstream certificate. The proxy
makes one exchange and does not follow redirects. An endpoint is a read only when its exact
method and effective path are named as read-only and there are no caller headers, parameters or
body. Production writes always wait for approval. Staging writes are high risk and other writes
are low risk, so the project's Ask me about level governs them and reads.

The action id identifies the operation within its project. The immutable in-memory call is sealed to its project, actor,
task, run generation, live grant, capability revision, IP, authority, credential reference and
effective request bytes. At dispatch, the project writer and the log admission check revalidate the grant and
capability inside the claim transaction that records Allowed or Approved. Each project can hold up to 128
operations. The daemon retires expired requests and requests that lose their task, run or capability grant.
Approvals show the builder the effective path, query, headers and body with sensitive values masked. The agent's
evidence and log reads apply the production disclosure policy.
The daemon never replays a claimed write. On restart the recorded outcome is unknown and the
builder must reconcile it before another write to that environment can start. Duplicate ids
return the recorded result to the same actor and task.

The response transfer limit is 1 MiB and the displayed body limit is 16 KiB. Production passes
only allowlisted response headers and named scalar JSON fields from a successful, complete body.
Known vault values are masked before display truncation. SHA-256 covers the sanitized status,
headers and body as a JSON array before display truncation. It states whether this was the whole
output or a prefix of a transfer that hit its limit. The task's typed evidence gives the run
thread a tool block with the request, ruling and disposition.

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
sandbox. The sandbox is what contains those. A connection's traffic to its own provider, and hosts the proxy refuses,
are recorded and not judged.

**decided (the owner, 2026-12-03)** Known harness telemetry is dropped quietly, scoped to the connection that runs it.
A harness lists the exact requests (method, host and path) it is seen to send whatever it is told, and the proxy's
route for that harness's connections alone drops them before the gate is asked and before anything goes out, answers 202
with an empty JSON object so the client neither retries nor reads an error, and records the request with the row
`egress.telemetry_dropped`, its path redacted as for any request, and a note that it was not sent. It is never held
for the builder. Nothing is listed by whole host: Claude Code's list is `POST
http-intake.logs.us5.datadoghq.com/api/v2/logs`, seen sent by a Claude Code run by hand without its switches
(`HARNESSES.md`), and Antigravity's is `POST play.googleapis.com/log`. A neighbouring request to the same host, and the
same request from a connection of another harness in the same project, go to the gate as any other. The model provider
exemption is likewise per route: `api.openai.com` is a provider host only for Codex connections (its login hosts, or the
host its API key goes to), so a Claude Code or Antigravity agent that calls it, as a project's code under test does, is
held, which is the rule and stays.
 A call the tools would refuse anyway is refused before any hold.

**decided (owner, 2026-12-25)** A request to a private address waits for the builder the first time, and is
remembered for the project. Private are the ranges for private networks, a carrier's shared range (100.64.0.0/10,
which Tailscale uses), 240.0.0.0/4, and their IPv6 counterparts (`x100-vault/src/proxy/private.rs`). That covers a
router, a file server, a container or virtual machine on the host, and a company's own servers. The machine x100
runs on stays refused.

- The rule is `egress.private_address`, High, and comes before every other row, so a known host's name does not get
  past it. At "Nothing" it goes through as any High action does.
- What is approved is a host at an address. Another name for the same address, or another address for the same name,
  asks again, so a name can't be pointed at something else later.
- The gate rules on the name first, and only then does the proxy look it up. A lookup is itself a way out: an agent
  could put what it knows into a name. If the name leads to a private address that is not approved yet, the first
  action ends as `NotSent`, and a second one that carries the addresses is put to the gate. The proxy then connects
  only to the addresses it found, and looks nothing up again for that connection.
- A write to an unknown name can so ask twice at "Medium and up": once for the write and once for where it leads.
  The second approval covers the retry whole.
- Not asked about: a connection's own provider, the hosts of a harness's login, and an environment's address, which
  has a grant of its own. 198.18.0.0/15 does not count, since some VPN tools answer with it for every host on the
  internet.
- Not seen: a device on the local network with a public IPv6 address, and anything when x100 runs without its
  sandbox.

**proposed** A held action does not hold up a connection. The agent is told the action is held and can wait on the
decision. On Approve:

- A held tool call is carried out by the daemon itself.
- For a command stopped by a harness's permission hook, the daemon allows that exact command once for that
  agent. A permission hook pauses the harness's turn while it is unanswered, so the daemon answers a held
  command at once with a denial that says it is held.
- A held proxy request got a 403 naming the action. The agent's identical retry now goes through once. Grants
  are rebuilt from the log, so they survive a restart.

A proxy request tried again while it is still held gets the held action's answer and no action of its own
(`still_held` in `x100-orch/src/admit.rs`). The same request is the same agent's, with the same method, host, path, git
service and private addresses. The path is the one the log keeps, without its query. A decision model is not asked
again either, so an agent can't repeat a request until the model lets it through. If the builder's level no longer
holds what the action was rated, the retry is ruled on afresh. A held command still adds an action each time.

The decision goes to the agent's inbox, so it reaches the agent even if its connection has changed meanwhile. It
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

Agent `read_log` omits `RoutineEgress` events that ended in `CarriedOut`. It reads successive
batches until the requested range ends or it has 200 visible events. Sequence numbers and the
continuation refer to the original project log. The builder's audit view keeps the entire log.

**As built.** The one event is `RoutineEgress`: the agent, its lease, the method, host and path, the rule's kind and
words, and whether the request was carried out, failed, or was not sent, with why. Not sent (`NotSent`) are
requests x100 kept back itself: to a host the proxy refuses, dropped telemetry, and a name that leads to a private
address, which is asked about on its own. The Log's line for one begins with "Not sent". It is written when the proxy reports how the
request ended, so nothing is written to the log before a routine request goes out. A daemon that stops between
letting one out and its report leaves no record of that request; every other ruling is recorded before the
requester is answered. The fold puts the event through the action machine's steps and makes the record the four
events make, so a log written before the event existed, which holds such requests step by step, folds as before,
and one log may hold both forms. It covers the requests the gate rules on, a connection's traffic to its own
provider, and hosts the proxy refuses. A request that uses an approval, one the decision model judged, one rated
Medium or High, and a held one are recorded step by step. With no decision model connected, a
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

**As built.** The key's credential is scoped to the provider's host and to no project, so no connection can use it.
The call goes in process through the proxy, which swaps the reference in the headers only. 429 and 5xx are
retried twice. Gemini's blocked input counts as a refusal. Removing the key disconnects the model.
`decision_model.connect` and `decision_model.disconnect` are the protocol's methods.

Beyond gate classification (`OneOffPurpose::Classify`),
`x100-gate::triage` and `x100-orch::triage` reuse the same connected decision model and proxy path for four
orchestrator addins:

- **Per-turn effort routing (`OneOffPurpose::RouteTurn`).** Before starting a cold connection whose effort range spans
  more than one level (and with no explicit builder override), the orchestrator classifies the
  incoming turn prompt and passes an advisory effort into `route::decide`, clamped to the project's range. The
  project lead's first turn is triaged the same way, now that its rating is dropped (owner's answer Q8, 2026-12-08). Warm
  connections are not restarted.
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
  default), toggled by the builder in Settings or by the project lead via `update_project_settings` (gated on
  `tool.remote_repo.enable`, medium risk, SendOutside). Enabling it for the first time creates a private GitHub
  repository, records `SettingChange::Repository` and `SettingChange::RemoteRepo(true)`, and pushes `main`; turning
  it off pauses auto-sync while keeping the recorded repository; re-enabling reuses the recorded repository without
  creating a duplicate. While `remote_repo` is on, the daemon automatically fast-forward pulls `main` when a
  project attaches and before merges into `main`, and automatically pushes `main` after a merge lands. The OAuth
  device flow is built behind `X100_GITHUB_CLIENT_ID` and is not usable until an OAuth app is registered. A deploy
  through it is not built.
- **The machine's own addresses.** The proxy connects no lease's route to the machine it runs on: loopback, the
  unspecified address, link-local and multicast ones, and every address of its own network cards, which it knows by
  whether a socket can be bound there. Only the system's answer that it has no such address, or no such kind of
  address, counts as elsewhere: any other error is refused. (2026-12-25) It decides by the address and not by its
  spelling, so `127.1`, `2130706433`, `0x7f.1` and an IPv4 address inside an IPv6 one are refused too, and so is any
  name whose last part is a number. A name is looked up once: if any address it leads to is this machine's, the
  connection is refused, and otherwise the proxy connects to the addresses it just checked. A host that a test maps
  to an address is exempt. On a Linux host with `net.ipv4.ip_nonlocal_bind` set, every address can be bound, so the
  proxy refuses them all. The daemon's own `Proxy::call` goes only to hosts that the builder or x100 chose, so it is
  refused loopback alone, and a Homebox on this machine still answers under its own name.
- **Loopback.** The proxy refuses loopback for connections. `Proxy::open_loopback` adds a port to a set that only
  the daemon's own `Proxy::call` reads, for plain HTTP to a literal loopback address. A lease's route never
  reads it.
- **The project lead's tools.** `list_integrations` and `link_project` are low risk. `upsert_homebox` is medium risk
  (`tool.upsert_homebox`): it requires `remote_repo` to be enabled, pushes `main`, upserts the project in Homebox,
  reads back all Homebox environments and URLs, and syncs them into the project's `Environment` entities. `deploy`
  is rated DeployToProduction, high risk (`tool.deploy`, or `tool.deploy.publish_first`), and likewise requires
  `remote_repo` to be enabled (refused with `NO_REMOTE_REPO` when off). Without GitHub connected, enabling
  `remote_repo` or deploying is refused before the gate, with the reason.
- **Deploy ships main.** `deploy` is refused while the caller's worktree holds work that is not on main, and the
  refusal says to report first. The reply to a report that merged into main says to call `deploy` now.
- **A deploy runs in the background.** With `auto_deploy` on, the daemon pushes and waits for the deployment of
  that commit. With it off, it calls deploy and checks the commit. An instance that keeps restarting counts as
  failed. The result, the address or the reason, reaches the project lead as the held action's result, or as
  `InboxItem::Finished` when the action was not held. It carries an `Address:` line. One deploy per project runs
  at a time. A deploy cut off by the daemon stopping is failed when it starts again, and the project lead is told.
- **Environment.** `X100_DOCKER` and `X100_GH` name the programs, `X100_GITHUB_GIT_BASE` the push address. Tests
  point them at stand-ins, so no test touches the real Docker, gh or GitHub.
- **Scripts.** `x100 integrations` prints what is connected.

## Commands on another machine

An agent can run a gated command on a machine the owner added and granted to its project. `x100-remote` is the SSH
half, a library that knows no project. The daemon (`x100-orch`, `machines.rs`, `desk/remote.rs` and `remote/`) keeps
the machines, rules on each command, and records how it ended.

What the owner decided:

- **decided (owner, 2026-12-12)** Commands run as the owner's own account on the other machine, not a dedicated one,
  so nothing contains them there.
- **decided (owner, 2026-12-12)** A remote command is medium risk, and each machine has a risk floor that can raise
  it.
- **decided (owner, 2026-12-12)** x100 keeps its own list of known hosts, filled only after the owner confirms a
  fingerprint.
- **decided (owner, 2026-12-15)** Each machine runs its own projects and the app shows them all. Nothing is copied
  between machines.

**proposed (RM1)** The rest of this section is as built.

### Machines and grants

- A machine is a record in the daemon's log: its name, `Reach`, confirmed host key, risk floor and last health. A
  project may use one only through an `Environment` of the kind `Machine { machine, workdir }`, which also carries the
  purpose. Only the builder adds, confirms, rates, removes and grants. The terminal interface has `x100 machines` and
  `x100 environments` for it. Neither the desktop app nor the builder's MCP server has a control for it yet.
- **The work directory is where a command starts, not a fence.** A `directory` in a call is taken from it, and an
  absolute one replaces it. The command is any shell text and reaches whatever the account reaches.
- Changes to machines and grants, and the start of every remote command, take one lock (`Machines::changing`), so a
  grant cannot name a machine that is being removed and a key cannot change between the last check and the start.
- A machine's key cannot be replaced while a command is in touch with it, and a machine cannot be removed while a
  command on it has no recorded end or an open project has a grant on it. Archived projects are not looked at: one
  that comes back with a grant on a removed machine is refused each command.
- A refused key found by a probe or by a run is recorded as `HostKeyChanged`. Only the builder's confirmation of a key
  clears that. A later probe that finds the old key again, or no machine at all, changes nothing, and nothing runs there
  until then.

### A command's way

- `remote_run`, `remote_status` and `remote_stop` are listed to the project lead and to working agents, not to
  reviewers, while the project has a machine environment. Each `tools/list` is answered from the grants at that moment,
  and no notice is sent when they change. An agent program that asks once, when it connects, shows a later grant only
  after it asks again, at the latest on its next connection. A call goes by the grants at the time of the call and not
  by the list, so one after a withdrawal is refused. It also needs a task, so the project lead's chat without one
  cannot run a command.
- The call is turned into a `RemoteOperation`: project, agent, task, lease, environment with its name, purpose and
  work directory, machine with its name, address, host key and floor, directory, command, time limit and the name of a
  background run. It is proposed as `Request::Remote`, and the action's id is the operation id on the machine. A call
  refused before that is recorded as a refused tool call.
- A command that holds a credential value is refused.
- **The gate takes the highest** of what the command's own rows say, the environment's purpose and the machine's floor.
  Compute, preview and development are medium, staging is high, and production is always held, whatever "Ask me about"
  says. A command no row knows goes to the decision model, which can raise the risk and not lower it below the place's.
  "Ask me about" is read when the command is let through or held, after the model has answered. A change of the setting
  takes the project's writer lock like that step does, so it comes wholly before or wholly after it. Local
  commands and outgoing requests follow the same rule. The decision model runs outside the lock.
- **Every sealed fact is compared with the records again at the start**, right away or after an approval: the machine's
  name, address, key, floor and health, the grant with its name, purpose and directory, the lease, the task and its
  agent, a pause and a stop. One that differs refuses the command with the reason. An approval is for one operation, so
  it can start nothing else and nothing twice.
- A held command is dropped, and its agent told to ask again, when the machine's key or floor or the grant changes and
  when the daemon restarts. When the connection that asked has ended, the card stays and approving it refuses the
  command and tells the agent. While the work is paused or stopped, approving is refused and the card stays.

### What the daemon keeps

- The operation is in the project's log, approved, before anything is sent. `RemoteRunEnded` then records one outcome:
  exited with a code, timed out, stopped, link dropped, unwatched, not run or unknown, with the processes left over, or
  that their number is not known. Only exit code 0 with a known count of none left over counts as a success.
- Each stream goes through the vault's redactor as it arrives, across chunk borders, before it is kept, shown, hashed
  or returned. The last 24 KiB of each is kept, and the log has each stream's length and SHA-256 after redaction. The
  agent gets the last 16 KiB of each.
- The thread has one command item per operation: the machine and directory, the command, the output under `[stdout]` and
  `[stderr]`, and the end. It is updated every 300 ms, and every 2 s for a background run. The two streams are shown one
  after the other because SSH does not keep their order.
- **A start is never repeated.** After a lost link, an unchecked start or a daemon restart the daemon asks the machine
  to end the operation and how it ended. It asks for up to ten minutes, with pauses from 1 to 30 s, and stops after
  three answers that nothing is known of it. What it could not find out is recorded as unknown.
- **Only the machine it was sent to can say how it ended.** The daemon asks under the sealed address and host key, never
  under a key confirmed since. After each answer it waits for a confirmation in progress and compares the machine's
  record with the sealed one. If they differ, the answer does not count and the end is recorded as unknown, since a
  replacement has no record of the command and would say that it never ran. Recovery reports a changed key
  against the original machine record, just as a probe does.
- **What ends a command on the machine:** its time limit, `remote_stop`, a stop of its agent or task, a pause of the
  project, the grant's withdrawal, the end of its task, a closed project and the daemon's shutdown. Each event after
  the one that let the command through is read, so a pause or a stop ends it even if it was lifted at once. A
  foreground command ends with its connection too. A named one goes on across connections of the same task.
- **A background run** is a call with a `name`. It returns within about 3 s and its end reaches the agent's inbox. What
  a foreground command leaves behind with `&` ends with the command, and the tool's description says so.
- Limits: a foreground command has 10 minutes unless it asks, and at most 2 hours. A named one has at most a day. A
  project has at most 16 commands running or held.

### Reaching a machine

- `x100_core::machine::Reach` is `Here` or `Ssh { host, user, port, host_key }`. `SshHost` and `SshUser` hold only
  letters, digits, `.`, `_` and `-` and never start with `-`; a host may also be an IPv6 address. So neither can be read
  as an option or as shell, in a stored value as in a typed one. The host may be an alias from the owner's SSH config.
- x100 runs the system `ssh` program, OpenSSH 8.7 or later, as the user who runs the daemon. It opens no key file and
  asks for no password. The owner's `~/.ssh/config` applies, and the options x100 gives win over it.
- Each connection checks the confirmed key in `<data>/ssh/known_hosts` against the required fingerprint.
  It gives SSH a private file containing only that entry and removes the file when the call ends. Confirming
  another key while SSH starts cannot change the key that connection will accept.
- The options in `options.rs` include `BatchMode` and strict host key checking against that file alone, with the
  system's list, DNS and key commands off; one master connection per machine that stays ten idle minutes; no
  forwarding of the agent, ports, X11, tunnels or Kerberos credentials; no local or configured remote command; a plain
  session that keeps its standard input and stays in the foreground; keepalives every 15 s, three missed at most; 10 s
  to connect; nothing added to the owner's SSH agent.
- **`GSSAPIKeyExchange` is off wherever `ssh` knows it.** With it a server need not show a host key, so the confirmed
  fingerprint would prove nothing. Debian, Ubuntu and some others add the option; `ssh` without it refuses the name. So
  before every call x100 asks `ssh -G` whether it takes the pin. Yes pins it, "Bad configuration option" means there is
  nothing to pin, and any other answer refuses the call. An `ssh -G` that does not end within 30 s is named as a program
  of this computer, not as a machine that does not answer. `IgnoreUnknown` was rejected: `ssh` keeps only the first one,
  so x100's would replace the owner's and break a config that needs it.
- **`NoHostAuthenticationForProxyCommand` is off in the same way (2026-12-26).** Apple's `ssh` has it. A config that turns
  it on and reaches the machine through a `ProxyCommand` would have `ssh` accept any host key.
- **What is left to the owner's config.** The test `pins` gives `ssh -G` a config that contradicts every pin and reads
  back what `ssh` would do. It also holds a list of every option that OpenSSH 8.9, 9.6, 10.0 and 10.6 and Apple's
  10.6 print, and fails on one that nobody has judged. Not pinned, and why:
  - The way to the machine: names, addresses, port, user, `ProxyCommand`, `ProxyJump`, timing. They choose whom `ssh`
    reaches, and the host key is still checked against the confirmed one under x100's own name for it.
  - How the owner proves who they are: keys, agent, certificates, host-based, Kerberos. They are not about the
    machine's identity. Questions for a password are off through `BatchMode`.
  - Ciphers, key exchanges, host key kinds and stricter checks such as `RevokedHostKeys`. A certificate is accepted only
    from an authority on the known hosts list, which x100's never has.
  - Options about forwarding, X11, tunnels, escapes and host key display, which do nothing beside the pins.
  - **The config can still run programs of the owner's here:** `ProxyCommand`, `Match exec`, and the libraries of
    `PKCS11Provider` and `SecurityKeyProvider`. x100 trusts that file as `ssh` in a terminal does.
- **Nothing of the daemon's environment is offered to the machine.** `SendEnv` adds up over a config and cannot be
  cleared on the command line, so `ssh` is given a config of x100's own, in `<data>/ssh`, that includes the owner's and
  the system's and then clears it. `SetEnv` is taken by the first value, which is the constant `X100=1`.
- What `ssh` itself says is read from a log file it writes for the one call (`-E`), removed after it. Standard error
  also carries what the account's start files print, so no reason is ever read from there.
- "Permission denied" is the same answer for a key the machine does not know, a key with a passphrase and an agent the
  daemon was not told of through `SSH_AUTH_SOCK`. The words name all three.
- A probe, `find`, `end` or `clean` that gets no answer in time retires its connection with `-O stop`: later calls open
  a new one and the commands running over the old one go on. `forget`, a newly confirmed key and `disconnect` close it
  with `-O exit`, and that ends what runs over it.
- **Two kinds of connection are out of reach of `forget` and `disconnect`:** a retired one, and the ones `ssh` opens for
  runs beyond the sessions the server allows on one connection, 10 by default. Of 13 runs at once, `forget` ends 10.
  What runs over the others goes on until it ends, reaches its limit or is stopped with `end`.
- The control socket's path must fit the 104 bytes macOS allows, with the 17 that `ssh` adds while it makes one. A data
  folder too long for that gets `/tmp/x100-<user id>-<hash>`, which must be ours and closed to others at every call.

### Host keys

- `scan` asks `ssh-keyscan` for a host's keys and gives back their fingerprints, `ssh-ed25519` first. It trusts none.
  `confirm` scans again and writes only the key whose fingerprint the caller names. `forget` removes it and closes its
  connections.
- Keys are listed under a name x100 chooses, given to `ssh` as `HostKeyAlias`, so an address that changes in the owner's
  config does not change which key is expected.
- Before every call the key on the list must be the one in the target, or the call is refused as unknown. The control
  socket's name holds a hash of the key, so a connection made under an older key is never reused.
- A host key that is not the confirmed one is `HostKeyChanged`, also when the machine offers another kind of key.
- OpenSSH 9.8 and later turns a caller away for some seconds after about five scans in a row. That is `TurnedAway`,
  which says to wait, so a client must not scan in a loop.
- A machine that the owner's config reaches through another one (`ProxyJump`) cannot be scanned. The connection to that
  other one is made by `ssh` itself under the owner's config and known hosts.

### A run

`ssh` is asked to run one fixed line, `exec /bin/sh -c 'eval "$(dd ...)"'`, that means the same in every login shell.
The operation's id is its last argument, which is how x100's processes there are found again. It reads a script of a
known length from standard input. The script holds the command and the directory in single quotes, inside one brace
group, so a script cut short by a lost link runs nothing. The rest of standard input is the link's pulse: a beat every
10 s, and `stop`. A run's limit is a `Limit`, which holds at most 24 hours; more is refused, not cut.

- The command runs with `/bin/sh -c` in its directory, which is absolute or relative to the home folder. A `~` is an
  ordinary character. A space is put before the text, so a command that starts with `-` or `+` is not read as options.
- It has the umask and the environment that `sshd` and the account's non-interactive shell give, an empty standard
  input, and the `PATH` of the account's login shell. `zsh -c` reads only `.zshenv`, so without that a Mac would find no
  `brew`, `node` or `cargo`. Each run asks `$SHELL -l -c` for it, for at most 5 s, before the limit starts to count.
  What the start files print reaches nobody, and with no answer the `PATH` stays as it was.
- **Not covered:** whatever is set up only in `.zshrc` or `.bashrc`, which a login shell that is not interactive does
  not read. `nvm` is the common case. Aliases, shell functions and other variables a login shell sets are not taken
  over either. Such a command must load what it needs itself.
- Output goes to the caller's sink as it arrives. The end of each stream is kept up to a cap, with a flag when it was
  cut. What the login shell prints first is dropped: marks with a random word tell the command's output apart and carry
  how it ended, so an exit code of 255 is never taken for a failure of `ssh`.
- `~/.x100-remote/<operation id>` on the machine is made with a plain `mkdir`, which fails when it is there, so an
  operation never starts twice: the second call gives `AlreadyStarted`, which does not say that nothing ran. A record
  that was removed while its command runs does not open the way: the process table is asked for the operation's holder
  before a start. Before x100 ends a run it writes `ending` in the record, making the record again if it was removed, and
  a start looks for that after the table, so one that looks just as the holder goes does not run the command again
  (2026-12-25). If that table cannot be read, nothing is started and the answer is `Unchecked`, which says that an
  earlier start may still run. The record holds how the run ended and a stop asked for from another connection. Records
  older than a week, counted in minutes because macOS rounds days up, are removed by `clean`, except of a run that goes
  on.

### Ending a run

Three helpers and a supervisor run beside the command, in the session's own process group. A listener passes on the
link's words, a ticker the time, and a launcher starts the holder, which leads the command's process group and runs the
command as its child. They all write events to one pipe that the supervisor reads. Nothing that keeps a run alive is a
file, so a full disk there is not taken for silence. `perl`'s `setpgrp` makes the group where there is a `perl`, as on
macOS, and `setsid` otherwise. `set -m` was rejected: Debian's `sh` turns it off without a terminal. The holder checks
with `ps` that it leads its group, and the command is not started if it does not (`NoGroup`).

- A timeout, a stop, a closed link, a link with no beat for 60 s and the command's own end all end the run the same way:
  TERM, up to 5 s of waiting, then KILL, at most five times. So **what a command leaves in the background ends with it**.
- **What is ended.** Every second, before TERM and before each KILL, the supervisor reads the process table and gathers
  the holder's descendants by parent, what it found before, and every member of a group one of them is in. So a command
  that takes a group of its own, as GNU `timeout` does, is ended too. The session's own group is left out.
- **How a process is known to be ours.** Each one is remembered with its start, counted in seconds from the start of
  process 1, which a step of the clock does not change. A number that now belongs to a process with another start is
  dropped. The holder stays until last, so the group keeps its number; if it is killed, the number still cannot be
  given out while the group has a member. Before each look x100 asks whether the group still has one, and a group found
  empty once is never searched again. Both systems give out process numbers in turn, so one cannot come round again in
  the moments between a look and a signal.
- **A reason to end that comes before the holder is remembered.** A stop or a lost link can overtake the holder on its
  way to the supervisor. The supervisor then goes on listening until it hears of the holder, or that none came. If the
  process that starts the holder is dead and nothing is heard for 10 s, the run ends with an unknown count. A holder
  that can no longer tell anyone that it starts the command does not start it.
- **Nothing is counted while something can still be started.** Only the holder starts the command. So it is killed
  first if the command has not started, and last otherwise, and the count is taken from a look in which it is gone. What
  that look finds is ended too. A holder that cannot be ended leaves the count unknown.
- **A look at the process table counts only when it is whole.** `ps` must have ended well, process 1 and the supervisor
  must be in the table, and no process known to be ours may be missing from it while it still exists. Otherwise what was
  known stays, nothing is signalled, and the look is tried again. A single line that makes no sense is passed over. A
  whole-looking table from which only a process not yet known is missing cannot be told from a true one.
- **An end that could not be checked says so.** After 10 s without a whole look the run ends with `Survivors::Unknown` in
  place of a count, and the command may still be running. The ticker stays behind and tries every second. Once `ps`
  works again it ends the command and puts the count into the record, where `find` sees it. While `ps` never works, the
  command and that ticker go on.
- **The supervisor leaves the ticker its list.** After each whole look it records the holder, whether its group
  still exists, and everything found. It also updates an existing list as soon as it sees the group empty.
  The ticker then stops looking for that group, even if another group takes its number. The supervisor empties `list` when it cannot write it or the run ends. A ticker that has to take
  over starts from the list, so it also finds what has left the group and lost its parent. Without a list it ends what
  it finds from the holder, and the count stays unknown. There is also no list where process 1 cannot be seen.
- **A write that failed is forgotten.** bash 3.2, the `sh` of macOS, keeps what `echo` or `printf` could not write and
  puts it in front of the next output, also that of a program whose answer the script reads. So where a script goes on
  after such a write, to a full disk or to a supervisor that is gone, it first writes a line to `/dev/null`, which
  empties what was kept. Descriptors are closed on the program itself, or with `exec` in a subshell, and not on a shell
  function: every shell then keeps copies while the function runs, and bash 3.2 passes them on to what it starts.
- The holder carries the number of its own session's first process, so one run never takes over the holder of another.
- **What is not found:** a process that leaves the group and loses its parent between two whole looks at the table, such
  as a daemon that detaches at once. Looks are a second apart, and further while `ps` does not work or between the
  supervisor's last look and the ticker's first. Such a process is not in the count either. **What cannot be ended:** a
  process of another user, after `sudo`. Processes found and still alive after the last KILL are counted in
  `Ending::survivors`, and its words say so.
- **The loss of any one of x100's processes there ends the run** as `Unwatched`: the exit code is not known then, and
  none is made up. The supervisor notices a dead helper at the next beat or tick, so within about 10 s. If the
  supervisor is the one killed, the ticker notices within a second, ends the command and writes the record. With both
  of those killed at once, the command goes on until it ends by itself, and the holder is gone an hour after that.
- **Time** is the sum of what the clock moved between ticks, each at least 1 s and at most 10 s. It is counted in whole
  seconds of the clock, so a limit can end up to a second early. Naps that run long do
  not stretch the limit, a clock that steps moves it by at most 10 s, and a machine that sleeps is charged 10 s for it.
  The supervisor checks for a stop or lost link during login setup. It starts the command timer when the holder
  announces that the command is starting.
- **A stop pressed while the connection is still being made** does not cancel the start: the run starts there and is
  then ended, and a command that had not begun by then never does.
- `find` says whether a run is over and how, still goes on, or is `Unknown`, which says that the command may have run. A
  run whose link was lost gives `Lost`, which is the caller's cue to ask `find`.
- `end` stops a run from another connection. Where there is no record it leaves one that refuses a later start, and
  answers `Barred`; the start that was still on its way then gives `EndedFirst`.

### Checks

- `x100_remote::standin`, behind the `testing` feature, is a program in the place of `ssh` that checks the options and
  runs the remote part in a temporary home. The daemon's tests can use it.
- `x100-remote --test sshd` runs against a real `sshd` in a container on loopback, in `scripts/test.sh ci`. Its
  `/bin/sh` is bash 3.2.57, the version macOS ships, its login shell is zsh, and its `PATH` is set in `.zprofile` as
  Homebrew does it.
- **Not verified on macOS.** A Mac still has to show: `perl`'s `setpgrp` under Apple's `/bin/sh`, its `ps`, `awk` and
  `find` with the flags used here, that process 1 is visible there, that `sshd` closes a dropped session's standard
  input, and Remote Login itself. The stand-in tests are in the default profile, so the hosted macOS job will exercise
  all but the last two.

## Skills and reflection

**decided (owner, 2026-12-06; K2-A)** One machine-wide skills library in the daemon's data directory, plus
per-project skill overrides and content-addressed read-only skill assets. Per-agent notes, scratchpads and
memory compaction are removed (clean slate).

```
<data dir>/skills/                    machine-wide skills library (git repository, main branch)
  <name>/SKILL.md                     built-in and builder-edited skills
<data dir>/skill-assets/<skill>/<sha256>/
                                      read-only built-in assets materialized by the daemon
<data dir>/skill-assets/orchestrate/<sha256>/orchestrate-helper
                                      the installed orchestration helper (a copy, mode 0555)
<data dir>/projects/<project id>/     x100's own state for a project, in the daemon's data directory
  store.sqlite                        the project's event log, transcripts and terminals
  files/                              attachments and generated files, by content hash
  scratch/                            temporary worktrees for branch preparation and trials
  orchestration/<agent>[-<task>]/     one run's orchestration.yml, state.json, archive and lock (read-write in that
                                      run's sandbox only; outside every checkout; removed on slot destruction unless
                                      attempts are outstanding, and removed with the project)
  skills/                             per-project skill overrides (git repository, main branch)
    <name>/SKILL.md

<code dir>/                           the project's git repository
  .x100/worktrees/<a>-<r>/            a lead's or a worker's worktree for the run that holds one task
  .x100/worktrees/<a>/                the project lead's worktree, and an agent's own for work on no task
  .x100/team.toml                     the team, written from the event log for people to read
```

A project's store and skills overrides are separate from its code directory. Creation uses the selected local folder in place or
prepares a unique folder under the projects root for a new or cloned repository. The projects root is a daemon setting, `~/x100` by default. Renaming a project moves nothing. `.x100/` is
excluded from the project's own repository.

**Worktree names.** A worktree is named by the last ten characters of its ids, lowercase (`<a>` for the
agent, `<r>` for the run, `x100_store::short_id`), as sandboxes are. Agents' tests bind Unix sockets under
their worktrees, and a socket's path has at most 107 bytes on Linux and 103 on macOS: whole ids made a task
worktree 61 characters long, and x100's own daemon tests failed in a worktree of a project at
`/home/ant/code/x100`. A worker's worktree is now 38 characters deeper than the project, so a socket at
`target/tmp/.tmpXXXXXX/data/x100d.sock` fits for a project folder of up to 31 characters on Linux. An id ends in
50 random bits, so ten characters do not collide among a project's agents and tasks. When x100 makes a worktree
that leaves too little room for that socket, it says so in the daemon's output and tells the agent in its turn
(`x100_store::git::socket_room`); nothing is refused. Branch names keep whole ids.

Skills use the Agent Skills `SKILL.md` layout, so providers' agents can load them unchanged. Versions are git
history plus a `version` field. Reflect now gives the project lead a reflection task: the event log for a span of work,
with tools to edit or create project skills and propose a new `team.toml`. A proposed team change is a held action
unless the project allows the project lead to apply small team changes directly.

**As built (K2-A, 2026-12-06).** `x100-skills` is the only crate that reads or writes skill repositories and
materializes embedded skill assets.

- **Library and project overrides.** The daemon manages one machine-wide git repository at `<data dir>/skills/`
  and one per-project override repository at `<data dir>/projects/<project id>/skills/`. Agents load committed
  revisions from `main`; reading or loading skills does not require a project code directory. The start pack's
  skill list reads names, versions and descriptions only; the walk of the repository's history that finds each
  skill's revision runs for the builder's listings.
- **Resolution and precedence.** Resolving a skill name prefers a project override (`SkillOrigin::Project`) over
  the machine library (`SkillOrigin::Library`) over the shipped built-in default (`SkillOrigin::Shipped`).
  `load_skill` takes `name` only and records `SkillLoaded` with the resolved `origin` and git `revision`
  (`Option<CommitId>`). Skill listings (`skills.list`, `x100 skills`, MCP `skills`) report each skill's `origin`,
  whether it `shadows` or is `shadowed`, its `revision`, and its sandbox `assets_path` when built-in assets exist.
- **Seeding and refreshing built-ins.** On daemon startup, `ensure_library` seeds missing built-in skills into
  `<data dir>/skills/`, tagging each seeded commit with an `x100-seeded: <sha256>` trailer. On later starts, if a
  built-in's latest commit carries that trailer, matches the previous shipped hash, and the working tree has no
  uncommitted edits to that skill, seeding commits the new shipped text. Any skill edited by the builder (via
  `skills.write` or a manual git commit) or dirty in the working tree is left untouched, and so is an untracked
  `SKILL.md` where a missing built-in would go. Seeding runs once, when the orchestrator starts, and nowhere else:
  loads, listings, pack builds and reflection never seed, and a failed seed is logged and leaves resolution on the
  shipped text. A built-in removed from the library resolves to its shipped text and returns to the library at
  the next start.
- **Built-in skills.** Seven on-demand skills ship in `x100-skills`: `executive-summary` (listed for the
  project lead) and six others (`build-and-verify`, `design`, `brand-kit` with `templates/` assets,
  `brand-voice`, and the two orchestration skills of K2-B below).
- **Base revisions on write.** `skills.write` (used by the app, `x100 skills write`, and builder MCP `write_skill`)
  writes to `SkillScope::Library` or `SkillScope::Project` and requires `base_revision: Option<CommitId>` matching
  the current HEAD commit of that skill (`None` for a new skill, `Some(rev)` to update), refusing stale writes.
  A write is refused while the skill's file has uncommitted edits in the checkout. Project skills are written by the
  builder and by reflection: the project lead's `propose_change` commits to `SkillScope::Project` directly, with
  its evidence, and no other agent writes a skill.
- **Read-only skill assets.** Embedded built-in assets are materialized by the daemon under
  `<data dir>/skill-assets/<skill>/<sha256>/` with `0444` file permissions and mounted read-only into every
  sandbox at `/x100/skills/<skill>` through one shared function, `x100_sandbox::skill_asset_mounts`, called at
  every `SandboxSpec` construction site (`x100-orch`, `x100d`, `x100-bench`). On `Seatbelt` they are shown at
  their own path instead (see [Seatbelt on macOS](#seatbelt-on-macos)). When a loaded skill has assets,
  `load_skill` prepends `Assets (read-only): <path>\n\n`, where the path is the one the agent's sandbox shows. The bytes come only from the binary: a
  directory that no longer matches is rebuilt at the next mount, and the orchestrator removes directories of
  earlier digests when it starts, when no sandbox of this daemon exists (sandboxes end with the daemon). Project
  skills cannot replace shipped assets or confer sandbox permissions: only the name, description and version in
  the front matter are read, and a skill's assets path comes from its name alone.
- **Start pack budget.** The static system prompt carries the skills catalogue within `SKILLS_LIMIT` (6 KiB),
  listing each skill by name and description. The agent loads the full text when needed.

**As built (K2-B, 2026-12-06): the orchestration helper and its two skills.** Two built-in skills,
`orchestrate-plan` and `orchestrate` (on demand, so the start pack lists them in a line each within
`SKILLS_LIMIT`), carry the practice. A compiled helper does the bookkeeping, so no prose has to.

- **The helper.** `crates/x100-orchestrate`, a library and the binary `x100-orchestrate`, built with the
  workspace. It reads `orchestration.yml` as strict JSON-compatible YAML: the parser's events are walked, and an
  anchor, alias, tag, merge key, duplicate key or second document is refused; unknown keys are refused by the
  types. `validate` refuses a missing or zero limit, empty defaults, absurd durations, a resource class with no
  limit, a duplicate id, a dangling or self edge, a cycle, work that nothing joins, a review that omits or does
  not set `reuse: fresh` or reviews something not yet finished, control characters or whitespace-only `owns`
  paths, and `owns` paths that overlap between two nodes that may run at the same time (neither is an ancestor of
  the other; `*`, `?`, `[` and `{` are treated as globs and compared by literal prefix, so the check errs towards
  refusing). Bottom-level durations use saturating addition. Goals, paths and commands are data: the helper prints
  them and never runs them.
- **Commands.** `path`, `validate`, `replan`, `reset`, `claim [id]`, `brief id attempt`,
  `launched id attempt handle`, `mark id attempt done|failed|env-failed|blocked [reason]`,
  `uncertain id attempt [reason]`, `release id attempt [reason]`, `reconcile` and `status`; output is JSON except
  `path`, `brief` and `ok`. A refusal exits 1, a usage error 2. `--dir` names the run's directory and defaults to
  `X100_ORCHESTRATION` when that is set, and to `/x100/orchestration` otherwise.
- **Plan identity.** `state.json` records `plan_id` and the SHA-256 `plan_digest` of `orchestration.yml`. Changing
  `orchestration.yml` while attempts are outstanding refuses `validate`, `claim` and `reset` until those attempts
  are reconciled and settled (or `replan` explicitly adopts the edited graph while keeping finished nodes and
  outstanding attempts). With no attempts outstanding, `reset` or validating a new plan archives the prior state
  under `archive/<plan_id>.state.json`, clears node status and advances `plan_id` so a new plan never inherits
  `done` or `failed` state from an earlier one.
- **Claims.** One lock (`.lock`, held with the standard library's file lock) serializes every command that reads
  or writes `state.json`, which is replaced atomically. `claim` takes every ready node that fits, most urgent
  first: the bottom level (the node's `est_min` plus the longest path after it), then the number of nodes that
  follow it, then integrate and review nodes, then the id. A node takes all its resource classes and one slot of
  `max_concurrent`, or none, and stores its claimed `resources` on its node state so a node dropped by a re-plan
  still holds its per-class capacity until settled. Light nodes backfill when a class is full without reserving a
  global slot when freeing that class also frees a global slot; a global slot is reserved only when an imminent
  critical-path fan-out needs more global slots than finishing its running predecessor frees, and `held_back`
  reports that reservation directly. Each claim gets a fresh attempt id (`a1`, `a2`, ...), and `brief` puts it in
  the child's instructions together with the node's `skills`, so a child can be found by it.
- **Fencing and reconciliation.** `launched`, `mark`, `uncertain`, `release` and `brief` take the attempt id and
  are refused unless it is the node's current attempt and the node's state allows the change, so a late or
  repeated report from an earlier attempt changes nothing. `launched` refuses an empty handle or overwriting a
  running node's handle, and clears stale `reconcile`/`uncertain` reason text when adopting a child. `reconcile`
  marks a claim that has no recorded child `uncertain` and lists every outstanding attempt, including those of
  nodes a re-plan dropped. An outstanding attempt holds its capacity and its node cannot be claimed again until
  the coordinator adopts the child (`launched`), finishes it (`mark`) or confirms it absent (`release`), so a
  crash on either side of a launch never repeats work or frees capacity early. A `release` does not count as a
  failure; `mark ... env-failed` records an environmental failure without counting toward `max_attempts`;
  `mark ... failed` counts toward `max_attempts`, and `max_attempts` of them stop retries and show in `status` as
  a reason to re-plan alongside critical-path duration slip. The state file coordinates a single coordinator; it
  does not authenticate.
- **Where plan and state live.** `<data dir>/projects/<project id>/orchestration/<agent>[-<task>]/`, one
  directory per agent sandbox key under the project's data directory, mounted read-write at `/x100/orchestration`
  in that run's sandbox only (`x100_sandbox::orchestration_mount`, called where the agent's sandbox is made). On
  `Seatbelt` it is shown read-write at its own path, which `X100_ORCHESTRATION` names. It
  is outside every checkout, so a clean tree stays clean, and outside `SandboxSpec.dir`, so a coordinator that
  restarts finds its plan and attempts. Deleting a project removes its orchestration directories with it;
  destroying a finished task slot removes that slot's directory unless `state.json` still has outstanding
  attempts.
- **Shipping and mounting.** The daemon finds the binary beside `x100d` (`x100-orchestrate`, as `x100d-sandbox`
  is found), or at `--orchestrate-helper` / `X100_ORCHESTRATE_HELPER`, and `x100_skills::install_helper` copies it
  at start to `<data dir>/skill-assets/orchestrate/<sha256>/orchestrate-helper` (mode `0555`, earlier digests
  removed). `skill_asset_mounts` binds that directory read-only at `/x100/skills/orchestrate` with the other
  assets, or shows it at its own path on `Seatbelt`. The skills `orchestrate` and `orchestrate-plan` both report that path; a project skill of either name
  changes the text and nothing else. On non-Linux hosts using a container backend (`docker` or `podman`), the host
  binary beside `x100d` is withheld unless `--orchestrate-helper` / `X100_ORCHESTRATE_HELPER` supplies a Linux
  binary. If no binary is installed, no asset is mounted, the daemon says so, and `load_skill` begins with
  `Assets: none here, because the orchestration helper is not installed` and tells the agent to keep the plan by
  hand. `scripts/install.py` builds and installs the binary beside `x100d`.
- **Tests.** The helper's crate holds the refusals each with a passing control, the claim sequences, OS-process
  lock contention, plan identity and reset/replan, environmental failures, critical-path slip, dropped-node
  capacity, fencing and crash cases, a test that the skill's example is the tested example and that the commands
  the skills name exist, and the bubblewrap tests (in the `sandbox` nextest group): inside a real sandbox the
  agent reads and runs the helper at its path, every attempt to write to it fails, a new sandbox on the same run
  directory reconciles the first one's claim, and a second run cannot read or write the first run's plan. The
  bubblewrap tests need the sandbox's own helper program built beside the test binaries (`cargo build --workspace`
  first); `CARGO_BIN_EXE_*` reaches only a package's own binaries.

**As built (cut 1c, 2026-12-03): one thread tool for context.** `x100-store` keeps a full-text index of what
agents and people said, and `thread` (an agent's tool, the builder's MCP tool and the daemon's `threads.search`)
searches and reads it. **Decided by the owner, 2026-12-03:** agents scan threads, their own and task threads, with
one tool that returns both, with full-text search and filters by field, and their subagents reach it too.

- **Index.** SQLite FTS5, in each project's own database: the `thread_items_fts` external-content table over
  `thread_items.search_text`, kept in step by triggers on every insert, update and delete, so there is no rebuild
  and no second writer. There is no `transcript` table: one `thread_items` table holds every thread, and a read
  of one thread is one query on it, so there is no cursor to merge across tables. `search_text` comes from
  `ItemBody::search_text`: model prose, thinking, inputs except the start pack, tool calls and tool results,
  commands and their output, file changes, subagent descriptions and outcomes, posts, the project lead's chat, task
  text, reports, reviews, progress notes and evidence. Raw terminal output is not in it. Each text passes the
  vault's redactor before it is stored. A streaming item (a message,
  thinking or command output that is still growing) is written once when it starts, then at most every 250 ms
  while it grows, and once more when it is final (`x100-orch/src/connection/streams.rs`); each write updates its
  index entry.
- **Paging.** Every read filters, orders and limits in SQL: by rank for a search, by position within one thread
  (newest first for a latest read or `before`, oldest first for `after`), and around one position for a window.
  `before` and `after` are positions within one `thread`, and a query that names them without `thread` is
  refused. A thread of any length reads its newest rows, or rows before any position, without loading the rest.
- **Following a thread.** A follower reads its backlog on the read-only connection, without the write lock. Each
  row carries a per-thread `revision` that every insert and update raises. Under the write lock the follower then
  reads the rows revised after its backlog and joins live delivery, so nothing written meanwhile is missed or
  sent twice.
- **What a search returns.** Ranked, bounded passages, each with a typed reference: thread kind (agent, task,
  project lead) and id, agent, task, run, turn, position, author and time. Filters: block kind (message, thinking,
  tool, subagent), agent, agent name, task, task state, whether the task's work landed, author and a time range. A
  read is a window around a reference or a page of one thread, forward or back. `kind=subagent` on the caller's
  thread lists the caller's subagents from verified child links, newest first, each with its thread, task, state,
  outcome, last activity, context size, capture coverage (full or summary only) and model; on a run thread of
  the caller's agent it lists that agent's x100 child runs as well, as in "Reuse, discovery and admission".
- **Permissions.** The scope is derived from the authenticated run, never from arguments, and applied before
  SQLite sees a word, so snippets, counts, rankings and windows all obey it. A run reads the shared record of
  its own tasks (the ones it raised, was assigned or delegated, and the current one) and of finished work that
  landed, and the transcripts of its own agent on its current task, including leases a handoff or a crash
  replaced. Outside a review it also reads three kinds of related run (K5b2): its parent run, one level and no
  further up; the child runs its own agent delegated, one level; and the run it continues, then the run that one
  continues, back to the first. It never reads any other agent's transcript, so a fresh reviewer cannot rebuild
  the author's session through search. A delegation links to the child
  task's shared record only. The builder reads everything.
- **Evidence.** A passage is quoted evidence with its author and position. It never authorizes an action: only
  the daemon's authenticated records do, at the action boundary.
- **Subagents.** A native subagent acts as its parent run: it reaches the x100 server through the parent's
  endpoint and bearer and gets the parent's scope. Which harnesses start native subagents is in
  `HARNESSES.md`. General SQL over the log stays deferred.

## Outcome signals and reflection without a button

**decided (owner, 2026-11-17; objective removed (owner, 2026-12-09))** What reflection learns from is named and
recorded: a report sent back, work redone, an action denied, a correction or steering comment from the builder,
cost against the effort stated. Reflection starts by itself after the builder's task is accepted, and on a
schedule the builder sets. This is the reflect step of the climb
in `docs/BENCHMARK.md`, and what Track C, learning across tasks, measures.

**decided (owner, 2026-11-28; objective removed (owner, 2026-12-09))** How, as built in R2, with its defaults:

- **Signals are derived, not stored.** The fold makes each signal from events the log already holds, so a log
  written before signals existed has them too, and nothing new is stored for them. `ProjectState::signals` lists
  them in log order. Each names the event that made it (its seq, by which it is cited), the task it is about, the
  agent whose work it is about, the skills that agent had loaded by then, the model and effort of that agent's
  latest work lease, a strength (weak, medium, strong) and a line of words of at most 240 characters.
  A reflection's own task makes none, so reflecting cannot start the next reflection.
- **The closed list.**

  | Signal | Made by | About | Strength |
  |---|---|---|---|
  | Sent back | `review` with a send-back | the assignee | medium; strong from the second return of the same task |
  | Redone | an accepted task's merge failing | the assignee | medium |
  | Failed | a report with a failed outcome, the assignee's or the daemon's for it (no room, no progress; connections failing in logs from before T-210) | the assignee | strong |
  | Denied | the builder's Deny of a held action | the agent that asked, and its current task | strong |
  | Corrected | the builder's first message after the project lead reported the builder's task | the project lead and that task | medium |
  | Steered | the builder's message while the project lead works on the builder's task | the project lead and that task | weak |
  | Steering comment | the builder's comment (R6a's `Commented`) on a task, on a file an agent made, or on the builder's upload a task holds | the task and its owner; for an agent's file, that agent and the task it is evidence of; for an upload, the first task that holds it and its owner | weak on live work; medium on finished work |
  | No evidence | a completed report on work that changed pages, with a reason in place of a recording | the assignee | weak |
  | Cost over effort | a task done costing over twice the median of at least three earlier done tasks at the same stated effort by agents in the same position (project lead, lead or worker) | the assignee | medium |
  | Handed off after a crash | a lease granted to take over from one that failed, a daemon restart aside | the agent, with the failed lease's model | weak |
  | Accepted first time | a Review run's accept of a report never sent back and never failed to merge | the assignee | medium, good |

- **Corrections without a classifier.** Only when the builder wrote is read, never what. A builder's message that
  answers a question of the project lead's (`in_reply_to`, or while a genuine question whose reply the project lead
  waited for is unanswered) is neither. Otherwise a
  message while the builder's task is in progress steers it, and the first message after the project lead's report on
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
- **Cost per task.** A turn's cost is charged to the task its agent held as current when the turn started
  (`LeaseRecord::task`), and a task's `spent` sums them. The effort weighed is the one stated
  when it was delegated (`TaskRecord::stated`). x100 records no kind of task, so position and effort stand in
  for one.
- **A reflection is its own task.** `ProjectEvent::ReflectionStarted(Reflection { task, trigger })` follows the
  `TaskOpened` of a task the builder, or the builder's settings, delegates to the project lead. It is not the builder's
  task: `builder_task_open` passes over it; it goes to the front of the project lead's
  open tasks, so it is the project lead's current task only when the project lead holds nothing else; its report closes it
  with `TaskEvent::Closed`, In review to Done with nothing to merge, since it changes project skills, never
  code; a failed report closes it too. One that started by itself shows in the
  Log, not the chat. At most one is open at a time.
- **A reflection in the tree.** Its task opens at the top naming no spec, which only the daemon does: the project lead's
  `task` `raise` at the top must link a spec while `specs` is on and a spec file exists, and no tool opens a
  reflection. No
  work goes under it, so `delegate` with no `parent` passes over it and one naming it is refused: it merges
  nothing, and work on the product goes under the task it serves. Holding a reflection is not holding the
  builder's work, so a project lead that holds only a reflection and leaves the builder's message unanswered is
  reminded, and a reflection's report answers nothing the builder said. Signals stay on the task that earned
  them and its assignee: a story's send-back is about the story's lead, not its epic's project lead, and nothing rolls
  up.
- **Triggers.** `Trigger::{Builder, Accepted, Schedule}`. The close of the builder's task on the project lead's
  report starts `Accepted` in the close's append. The builder's task is the one
  the builder delegates, which is the work Pending with the project lead from its raise (an epic, or a follow-up
  under finished work). A story or task below lands on main as its
  Review run accepts it and starts none, since the epic's acceptance covers its signals, and a
  question answered in a line opens no task and so starts none. The schedule is a repeating
  daemon routine, `ProjectRoutine::Reflect`, which the project's loop brings in line with the setting when it
  changes and when the project is attached. A job kept in the log survives a restart: attaching finds it at the
  same interval and keeps its due time, so a daemon stopped in the middle of a period reflects once, at the
  period's end. Each automatic start needs its trigger on, no reflection open, and at least one signal since the
  last reflection started; Reflect now needs only no reflection open. Neither starts
  while the project is paused (R8; see "Reflection under pause and stop"). Two
  triggers that fall due at one moment in separate appends, such as the schedule firing as the builder's task
  is accepted, make one reflection: the first to be committed starts it, with its own reason in its ask, and
  the second finds it open and starts none. What the second brought after the first started waits for the
  next reflection. The setting gates starts only: turning a trigger off leaves a reflection it started
  running until the project lead reports it.
- **Settings.** `Settings::reflection: ReflectionSettings { after_accepted, every }`,
  changed by `SettingChange::ReflectAfterAccepted(bool)` and `SettingChange::ReflectEvery(Off | SixHours | Daily)`.
  A new project has the work trigger on and no schedule: it follows the work, so a project being worked
  on reflects at the moments that matter, and a quiet one spends nothing. A project stored before R2 reads as all
  off, which is what it meant then.
- **What bounds the cost.** Nothing but the project's budget: there is no
  cap per reflection. Within it, one reflection runs at a time and none starts without a new signal. The
  schedule's shortest interval is six hours; a reflection's turns are charged like any other, to the project's
  budget, and the daemon's turns-without-
  progress rule ends one that stalls. There is no cap of its own per reflection: cost is metered per turn, not
  per task, and the project lead may be doing other work in the same turn. Under capacity (R9) a reflection's turns are
  the project lead's: they rank as the project lead's, at the priority of the project lead's current task, which for a reflection
  held alone is normal, and start only below `lead_and_delegators_below` unless already begun; a turn refused for
  capacity is queued like any other.
- **What it is given.** The task's ask carries the trigger, why it matters, and the signals since the last reflection, strongest and newest first: by agent with each signal's
  event, kind, strength, task and words, then the events by skill, by model and effort, and counts by kind, cut at
  6,000 characters with the rest left to `read_log`. The ask is in the log, so what the project lead was given is
  recorded. The assignment carries it in the private turn's input. While the lead does other work,
  initial context gives the open reflection's task ID so the lead can read it when resuming privately.
- **What comes out.** The same as Reflect now: corrections, compactions, skill edits and new skills, and team
  skill changes held for the builder. Each `Proposal` carries `signals: Vec<Seq>`, stored with a default of none. Each
  cited event must have made a signal, and while a reflection that was given signals is open a proposal must cite
  at least one. The fold lists the project lead's proposals under the open reflection.
- **What the builder sees.** The Log says why each reflection started and on how many signals, each proposal with
  the events it cites, and at its end what it proposed and how each fared. An agent's page has an Events pane,
  a task's row its signals, and Settings the three switches and the schedule, in the app and the terminal
  interface.

What later milestones can rely on: R10 can count, per model and effort and per agent, accepted first time against sent back,
redone and failed, and cost against stated effort, from the signals of any log; it cannot rely on a kind of task,
which x100 does not record. R11 can find the builder's corrections and steers by timing and their words, not by
a judgement that they were corrections.

## The project lead reshapes the team

**Removed by the owner's plan of record, 2026-12-05, sections 15 and 19: there is no team to reshape.** Two decided paragraphs
stood here: a project setting let the project lead apply team changes from a reflection without asking (owner,
2026-11-17), and how R3 built it, with its bounds, history and revert (owner, 2026-11-28). With every `delegate`
minting a fresh agent there is no durable team, so the reflection setting that allowed it, its
setting change, the team proposal and its changes, the team event, the team history, the revert method and its
inbox item are deleted. A reflection changes how the project lead delegates through its
corrections and skills. The evolving arm of `docs/BENCHMARK.md` evolves the work between rounds through
reflection alone.

## Store

**decided (owner, 2026-12-16)** Version 0.1.0 is the baseline for daemon storage compatibility.
Upgrading must keep existing projects, settings, files, tasks and conversations usable. The daemon
must be able to append to the existing logs and restart without losing history. Preserve old meanings
with defaults or versioned readers. A database layout change that needs a migration must apply it
automatically in a transaction, advance the schema version on success and tolerate another open.
The release uses SQLite user version 2. The client and daemon still compare build IDs at connection time.

**As built.** `crates/x100-store/tests/stored_logs/0.1.0/` preserves seven anonymized scenarios from
`dfbbafcd3`, whose storage layout is unchanged in the release. Each fixture set includes the writing
build's daemon and project schema. The test creates temporary databases with those tables, indexes,
triggers and user version, then loads the original JSON rows before opening either database with
the current store. It checks field retention and the recorded facts, then checks a second open.
A separate test appends to both logs and checks the whole history after restart. Keep older fixture
sets when adding new ones with `scripts/save-stored-log.sh`.

**proposed** SQLite per project for the event log, unified `thread_items` (with incremental `thread_items_fts`), and
terminal chunks, under the project's id in the daemon's data directory. Attachments and generated files go in a
content-addressed directory beside it.

**proposed** What belongs to the daemon and not to a project (machines, harnesses and their cool-offs,
credentials, the list of projects, and the jobs for the daemon's own routines) is in a daemon log of the same
form in the user's data directory, with the vault and the app's own settings.

**proposed** A client that finds no daemon on the socket starts one. The daemon keeps running when its clients
close. On Windows the relay (see Protocol) starts it inside WSL in the same way.

## Protocol

**proposed** JSON-RPC over a Unix domain socket. A paired phone reaches the daemon through the
[Gateway](#gateway) instead. The daemon opens no network listener unless the builder turns the gateway on.

- One event subscription covers the daemon's log and every project's, with a sequence number per log, so the
  sidebar can show every project live.
- A client starts by asking for a snapshot, then follows the stream after the sequence numbers the snapshot gave.
- A client that needs only a part of the state asks for that part. A command of `x100` and a tool of `x100-mcp` start
  with the daemon's state and no project's (`Options::on_demand`, `only` in `events.subscribe`), list the projects with
  `projects.list`, and hold just the project they are about (`Client::hold`). What is about every project, the inbox,
  holds them all. A hold gives up after `startup_timeout`, as connecting does. The desktop app and the full screen hold
  every project, as before.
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
- Thread items are too large for the event stream. Each thread (run, lead or task) is read with `threads.read` and followed with `threads.subscribe` (`ThreadAddress`), opened when its view is.
- Event, thread and terminal notices start after the daemon has written their subscription response. If the
  response has not been queued and written within 30 s, the daemon closes the socket and ends every follow on
  the connection. A live subscription has 10 s to get space in the notice queue before it is closed for lag.
  If the queue cannot take the closure notice, the daemon disconnects the client so it can resume its follows.
- The client retries subscriptions that lag, including those closed while another subscription request is in
  flight. A follow interrupted before its first reply resumes on reconnect. The client handles commands between
  retries. A shutdown notice ends the session even during a request. An invalid or out-of-order event makes the
  next session request a fresh snapshot.
- The same protocol goes over the [Gateway](#gateway) for phones. Other daemons and desktop clients on other
  machines are not built.

**decided (owner, 2026-11-14)** A client on Windows reaches a daemon inside WSL2 through a relay. The daemon,
the sandboxes and the connections stay Linux programs. A Windows process cannot connect to a Unix socket inside the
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
its program on disk with the program it started from. At start it opens its program file and keeps it open,
close-on-exec, so no child process inherits it. On macOS, a file at its path with the same device and inode as that open
file, and another length or modification time, was changed in place: a replacement, even when its bytes are the same.
On Linux this in-place rule does not apply, so a touch of the running program is not a replacement there. Any other
file at its path is a replacement unless its bytes equal the open file's, so an install of the same build by rename is
not one. Once the program was replaced, the daemon's log says the upgrade is pending,
and the daemon starts again on the new program at the first moment no agent turn or compaction runs in any
project. Connected clients do not hold it: each connects again by itself, and follows the new daemon when it is
the same build, or says the daemon is another build in the words of `Stale::says`. A warm connection is ended as at
any stop (`stopped when the daemon restarted`), and its agent's next turn is on its run's next lease: its provider
session is not in the log, so the new daemon cannot resume it. To be sure no turn starts in the moment it
decides, the daemon first counts the turns each project's loop runs, and when there are none, holds every
loop's turns and counts again, letting them go if one started. If no such moment comes within the daemon
setting `upgrade_wait` (20 minutes), it drains: its log says so, no turn starts, a held `wait` ends its turn
with the usual answer that tells the agent to end it, and no `wait` is held. It starts again once the running
turns end; a turn still running a stall timeout after the drain began stops with the daemon, recorded failed
because the daemon restarted, and the new build takes it over as after any restart. The daemon then stops as on
SIGTERM, every connection ended and its socket, pid file and log let go, and the program starts the new one in its
place with the same arguments and `--upgraded-from` its build, in a session of its own. The new daemon waits up
to 30 s for the old one to let go of the data directory's lock, which happens when the old process ends however
it ends, and its log names both builds. A host after-merge run, in a process group of its own, goes on through
the move and is recorded once, by the new daemon, as through any restart. A client's own `replace_if_idle` and a
daemon client started while nothing answered race the new daemon for the lock; one wins and the rest exit, so
one daemon serves.

**The daemon has no terminal.** Before anything else `x100d` starts a session of its own, so neither it nor anything it
starts has the terminal it was started from as its own. A daemon started by hand leads its session already and cannot
leave it, so it starts itself again as a child and ends with it. Ctrl-C, a request to end and closing the terminal
all end both. A daemon that a client started goes on when the terminal is closed. Tested by `x100d`'s
`tests/started_in_a_terminal.rs`, in both ways.

| Option | For | Against |
|---|---|---|
| The old daemon starts the new one once it has stopped (chosen) | Children of the old one are reparented and reaped as it exits, so a host after-merge run it started is followed by the new daemon's group check, never left a zombie of the new one. Works with any lock that ends with its process. | A moment with no daemon, which clients already ride out. |
| `exec` the new program in place | Same pid, no gap in the process | The new image inherits the old one's children without knowing them: a finished one stays a zombie, which `killpg(pid, 0)` still finds, so an after-merge run would never be seen to end. |
| A client starts the new daemon (`replace_if_idle` only) | Nothing in the daemon | Never happens while the app or the builder's MCP server stays connected, which is always. |

**proposed (2026-12-17)** `scripts/install.py` installs x100 from its repository and puts the earlier build back
when the new one does not come up, so that x100's own project can name it as its after-merge command. It runs on
Linux, and on WSL it also builds and installs the Windows app.

- **Build.** It builds the commit in `X100_COMMIT` (or `--commit`, or `HEAD`) from a checkout and a target
  directory of its own in `~/.cache/x100-install`, so a checkout in use is neither read nor changed.
- **Save.** The installed programs, the daemon's arguments and a checked copy of every database go to
  `~/.local/share/x100-install/versions`. The last three are kept.
- **Try.** The new daemon opens that copy in bubblewrap with no network and only the fake harness. If it does not
  answer, or a project, a stored event, a thread item or a terminal recording is gone, nothing is installed.
- **Swap.** The Windows window is asked to close, the programs are replaced by renames, and the installer waits for
  the running daemon to move onto its new program between turns, as above. It then makes the same comparison with
  the live data, where a project deleted meanwhile does not count, and opens the window again if it was open.
- **Put back.** If no daemon answers for 90 seconds, or a check fails, the earlier programs are put back and their
  daemon started, after the earlier daemon has opened a copy of the data as it is now. A daemon that is starting
  gets five times as long, since on a busy machine opening every project can take minutes. It is starting while it
  holds the data's lock and nothing listens on its socket yet. If the earlier daemon cannot read the data, it is
  not put back and the installer says so. The data itself is never changed: a daemon with an older log deletes
  the credentials that log does not name, so going back to saved data is a choice for a person.
  `install.py restore` puts the earlier build back by hand, from a copy of the script kept outside the repository.
- **Interrupted.** A file names the build being replaced until the swap has ended. An install or restore that finds
  it puts that build back first. If that fails, the next install still keeps that build as the one to go back to,
  so a half-replaced set of programs is never saved as one that worked. Nor is a build the running daemon has not
  moved onto.
- **Hung.** A daemon that holds the data's lock, runs the failed build and does not answer is stopped, by a kill if
  it must be, before the earlier one starts.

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

## Gateway

**proposed (2026-12-23)** A second transport inside the daemon (`x100d/src/gateway`), for paired phones. The
protocol's side of it is in the [Gateway section of PROTOCOL.md](../crates/x100-proto/PROTOCOL.md#gateway).

- **Off until asked.** `x100 gateway on --address IPV4` turns it on. It listens on that one address, never on
  `0.0.0.0`, on port 8443 unless another is set. `x100 gateway off` closes the listener and every session.
- **Pinned TLS.** The daemon makes a self-signed certificate once and keeps it in its data directory, readable by
  the builder alone. The pairing address carries its SHA-256 fingerprint and the phone accepts no other. A broken
  identity file is reported and never replaced.
- **Device keys.** `x100 pair` makes a one-time secret that lasts two minutes, shown as a QR code. The phone
  redeems it with a P-256 public key that it keeps. Each later connection signs a fresh challenge
  together with the certificate's fingerprint, so a sign-in for one gateway is worth nothing at another.
  `x100 devices revoke` removes the key and ends that phone's connections. Pairings are events in the daemon's log.
- **Less than the local socket.** A phone reads projects, threads, tasks, commits and what waits for the builder,
  creates a project by name or from a repository, sends chat with photos and comments without files, decides held
  actions, and pauses or stops work. Settings, machines, credentials, integrations, files that are not images,
  terminals and the gateway itself are refused (`x100d/src/gateway/scope.rs`, which names every method, so a new one
  does not compile until it is classed). `events.subscribe` shows a phone the project list and each project's log, and
  nothing else of the daemon.
- **Photos in parts.** A phone sends an image with `files.upload_image_part`, a part per message, so the 64 KiB a
  stranger may send before signing in stays the limit and a photo on a slow link holds up no ping or other call. The
  signed-in connection holds the parts of one image in memory, up to the 5 MiB an agent can read, and drops them when
  it ends. The daemon records the image once it is whole and its bytes are those of a PNG, JPEG, GIF or WebP image. A
  phone reads images back with `files.read`, by the same test. The app draws a photo again as a JPEG of at most 4
  megapixels before it sends it, which leaves out the place and the camera that the original names.
- **A phone gives the agents no path.** A chat message from a phone that names a path with `@` is refused, since that
  would share the folder with the project's agents. So is approving an agent's request for a path. A phone may deny
  one. Nor can a phone make a project of a folder on the machine. It gives a name, or a repository that the
  machine's own GitHub or GitLab login can clone, and both land under the projects folder with the default settings.
- **Small answers for a small client.** `projects.get` holds a whole project and can pass the gateway's 8 MiB. A phone
  reads `tasks.list` for the task tree and `chat.overview` for what the lead's chat needs: the lead's run, the models
  its harnesses offer, and which conversation each message is in. Both are worded and ordered by `x100-client`, as the
  desktop's own views are.
- **What waits, in words.** `waiting.list` gives a phone everything that waits for the builder, in every project, in
  the words `x100-client` gives the other clients, so the phone needs neither a project's whole state nor a second
  copy of the wording. A wait on a harness names the harness and its login folder there. A text over 4,000 characters
  is cut and marked, and the app offers no approval of an action it cannot show whole. A phone
  may read the changed lines of a merge (`merges.diff`), as it may a commit's, so that it approves what it has seen.
  In both a credential file is named and its lines are withheld. The desktop shows them in a merge.
- **Linked computers.** The gateway also lets in the daemons of [linked computers](#several-machines), with a scope of
  their own: they read this computer's name, phones and reachable agents, deliver a message and end the link, and
  nothing else (`Scope::Computer`). A phone may do none of those.
- **What a phone is worth.** Whoever holds a paired phone can ask a project's agents for anything they are able to do,
  and approve the other actions they are held for. With `run_without_sandbox` on that is anything the builder can do on
  the machine, and `x100 pair` says so.
- **Limits.** 64 KiB in and 8 MiB out per message, 16 connections that have not signed in and 64 in all, 10
  seconds to sign in, and an address that fails five times in a minute is dropped for a while. A loopback address
  is not, since a forwarder on this machine brings every phone and every stranger from it. The daemon pings
  every 30 seconds and closes a connection it has heard nothing from for 45. The 16 places are shared by all
  addresses, so a stranger who can reach the port can hold them, 10 seconds at a time, and keep phones out.
- **No build match.** A phone's `hello` checks the protocol version only, since the app is built apart from the
  daemon.

The address must be one the phone can reach, such as a LAN or VPN address. The gateway does no discovery, relay
or port forwarding, and under WSL2 the address inside the virtual machine is not reachable from the LAN without
forwarding it on Windows. That is not checked.

## API resources

**proposed** The resources the design needs. The protocol is JSON-RPC, so a resource is a kind of record that
methods act on (`threads.list`, `terminal.read`) and that appears in the snapshot and the event stream. They are
written as paths here. The first four belong to the daemon, the rest to one project.

| Resource | What it is |
|---|---|
| `/machines/` | Computers or VMs that run connections, each with the harnesses on it and its cap on live connections. v1 has one. |
| `/harnesses/` | Agent programs x100 runs as connections, with what each supports and its models at each effort level and price. |
| `/credentials/` | Credentials by reference: the hosts each may reach, the commands that may receive it, the projects that may use it. Values go in and never come out. |
| `/projects/` | Projects, with the sidebar's live state and agent count, each project's settings (Ask me about, total budget, allowed harnesses), and the address of its development build. |
| `/events` | The subscription: a snapshot, then every later event, from the daemon's log and each project's. The Log tab is a project's part of this stream, rendered. |
| `/agents/` | The agents: id, name, sandbox, state, current task, live leases. |
| `/runs/` | The lineage of runs from the project lead (`runs.list`): each run's parent, agent, purpose, task and its title, state, latest lease and spend. |
| `/agents/{id}/inbox` | What has been delivered to the agent and not yet handled. |
| `/agents/{id}/waits` | What the agent is waiting for, each with its deadline. |
| `/agents/{id}/transcript` | The agent's work across all its runs and their leases, in x100's own format, with each handoff marked. Following it is the live view. Subagents' own entries are in it too, each with its spawning call as `parent`. |
| `/threads/` | The threads of a project, an agent or a task: each run's own, across its leases, and each subagent's, with task, model, times, state and whether its capture is partial. Reading one pages it by one cursor over the transcript and the project's log; following it is the live view (`threads.list`, `threads.read`, `threads.subscribe`). |
| `/runs/{id}/terminal` | A terminal connection's screen, one per lease generation of the run: the bytes its program wrote, recorded and followed live (`terminal.read`, `terminal.subscribe`). |
| `/runs/` | Every run, open or closed: agent, purpose, task, parent and checkpoint, and each of its leases, live or ended: harness, model, effort, machine, state, context fill, cost, the lease it replaced, and why it ended. Its start pack is the first item of its thread. No builder method stops or replaces a lease. |
| `/tasks/` | Raised and delegated work, as a tree tied to the specs: what is asked, its parent and the spec headings it links (`path#anchor`), delegator, assignee, effort needed, status, progress note, report, and its thread of comments, recordings and reports. |
| `/messages/` | Messages between agents, and between the builder and the project lead, which is the chat. |
| `/jobs/` | Scheduled jobs: owner, when and how often, what it does, next firing, state. |
| `/actions/` | Everything agents asked to do, with kind, risk and decision. Held ones take Approve or Deny. |
| `/specs/` | The Markdown files under the project's `spec_dir` at main's head, read through git: each file's headings and the tasks linking each (`specs.list`), and one file's text (`specs.read`). |
| `/files/` | Files the project holds outside the code, chat attachments included, and evidence: a recording that names the task it shows. Each has a thread of comments. |
| `/ledger/` | Every charge: lease, agent, lead, tokens, cost. It supplies Usage. |
| `/skills/` | The machine-wide library and the project's overrides, with revisions. Read-only in the agent's view. |

Agents reach the same resources through their tools, as the table in
[Delegation](#delegation-the-inbox-and-waiting) shows. Every tool call is also an entry in `/actions/`.

Later, not v1: devices, for more than one device on a project; apps and their deployed versions, for the Preview
selectors; and the Infra map's providers and services.

**Not resources of their own.** Each of these looks like one, and another already covers it:

- Questions to the builder: `Message::is_builder_question` is used by the inbox, chat tags and steer signals.
  While the project lead has a question open, the builder's next message is read as its answer, not a steer. No wait
  names a question: the reply reaches the project lead's inbox, which ends its wait.
- Starting a worker: delegating to a new worker starts it, so there is one `delegate`, not a tool to start a
  worker and another to give it work.
- The chat: it is the messages between the builder and the project lead.
- The Log: it renders `/events`.
- Handoffs: a handoff is the run's new lease naming the one it replaced, and why.
- Reports: a report is how a task ends.
- Reflections: Reflect now is a task delegated to the project lead, its changes are commits and events, and a team change
  it proposes is a held action, or under the project's setting one event the project lead applies.
- Settings: they are fields of the project, the effort range and the budget among them.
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

The app needs a terminal view (for a terminal connection's raw terminal, behind a toggle on its thread), Markdown
rendering (specs, chat, the assistant's words in a thread), a list that updates in place, images, and the orb from the marketing page's hero only
if wanted.

**proposed** What spike S1 found, which the app is built on (`spikes/gpui/REPORT.md`):

- GPUI comes from a pinned git revision of Zed's repository. The crates.io release is a year old and renders
  through Vulkan only.
- Under WSL the app chooses X11 in code. Over Wayland, WSLg gives GPUI only a software renderer.
- Zed's terminal, Markdown and widget crates are GPL and x100 cannot depend on them. The app has its own terminal
  view on `alacritty_terminal` and its own Markdown view on `pulldown-cmark`.
- A view that holds often-changing children is not cached. Its rows are.

**proposed** Agents have no faces: an agent is shown by its name. Primary buttons
and toggles are one glass widget each. The UI is borderless across panels, cards, inputs, modals and controls;
only the liquid-glass primary action buttons (`glass::primary`, `glass::primary_icon`) carry a rim. All other
clickable controls (icon buttons such as the `+` attach button and sidebar settings gear, clickable labels such as
the model picker and chat thought headers, sidebar items, tab bar items, left-drawer navigation items, and
secondary actions) use `widgets::clickable` / `widgets::clickable_active`, resting at
`theme::INTERACTIVE_IDLE_OPACITY` and brightening to full white on hover. Icons are one set of line drawings
(`chat::icons`), `widgets::tipped` is the hover tooltip of a control and its accessible name, and
`widgets::send_button` is the one send control, for the project lead, an agent, a task and a review comment.
`widgets::reachable` makes a control a Tab stop with a ring and leaves the focus alone on a mouse press. The message box's
controls, except Send, and the dock's options, arrows and fold have it, and every text input is a Tab stop. Send has Enter,
and approvals have their own keys. The composer's pickers open in one `popover`, anchored to the
box and kept inside the window. At the narrowest chat (220 px) the model's label is cut before Send is, and the dock's
header and actions wrap, as do a setting's label and its control. The sidebar is resizable by dragging
between it and the chat panel. The Projects heading has a New project icon. Each project row has its name and a
spinner or attention button when applicable. Its tooltip gives the agent count. A gear in the bottom-left corner opens Settings for every
project. The app has no list of runs of its own: each run is a tab, named by `team_view::label`. Worker and project lead
conversations assemble run blocks and project messages with `x100_client::thread_view`. Task
discussions use the same message block and scrolling list in the app. A run's header is one line,
`thread_view::header(..).line()`, with its task a link. In chat the header uses the conversation title and the run details are
in the status orb's tooltip.

Desktop zoom defaults and resets to 110%. Saved levels are absolute. Sidebar controls use 24, 28
and 32 app pixels for a conversation, a project and global settings. Idle button text must keep at
least 4.5 to 1 contrast even in the dimmest grey on a message background. The model picker and
composer use the same bundled OpenAI vector mark for Codex.

The shell measures the viewport in app pixels at the current zoom. Below 710 app pixels it mounts one
of Projects, Lead and Tabs at a time. The selected project's views keep their entities, including the
composer and its draft. Opening main content selects Tabs, and revealing a waiting card selects Lead.
The split clamps rendered columns to their minimum widths and keeps the divider preferences across
resize and zoom. The project list scrolls between its fixed heading and settings button. A sidebar
activation shows Lead even when the selected project stays the same. Main opens the requested tab
while a project is unstarted, and the shell keeps Lead visible through its first message.

The thread reserves space for its task link and activity row. In windows shorter than 460 app pixels the
dock takes up to 52% of chat height and the composer up to 48%. The dock shrinks to fit the pinned rows.
When folded, the card preview shares the header line. The composer actions stay below a scrollable draft, which scrolls
when the caret moves out of view. The dock scrolls through approval details and outcomes before reaching
the actions. Decision shortcuts there require visible action controls. Folding the dock frees space for
the lead's thread.

The project picker bounds its panel to the viewport and scrolls only the choices. Moving the selection
with the keyboard scrolls that choice into view. The daemon settings modal moves its category list above
the settings on compact viewports and wraps the categories, leaving the settings page its own scroll area.

What is open over the shell holds the keyboard. `Shell::keep_focus_in` takes the topmost of the lightbox, the project
picker and the daemon settings, focuses it when it opens, and brings the focus back when a click has left nothing
focused or something drawn beneath it has taken it, so Escape always reaches it. gpui's Tab order spans the
whole window, so `widgets::confined`, on the picker's panel and the settings, catches Tab and Shift+Tab and steps past
every stop outside.

`agents.steer` records the builder's message and its inbox delivery in one append under the project writer. For the project lead it is a message in the project's chat, with its history, `@` paths and question tracking.
The recipient's next turn reads the message and its attachment references through its usual inbox path.
GPUI has no radial gradient, blur or rounded clip, so the glass's inside
(its highlight, drifting light, pointer glow and ripples) is worked out pixel by pixel as the mock's CSS would
draw it and painted as one image clipped to the pill, again only when what it shows changes; the rim and glows
are GPUI shadows. The first run opens with a short shape morph into the message box.

**decided (owner, 2026-11-14)** The Preview tab shows the project's page inside the panel in v1, at the address
an agent's server was made reachable at (see [Sandbox](#sandbox)). The operating system's own web view does it,
in a separate process, so no browser engine renders the app's own interface (see
[Constraints](#constraints)). It waits on installing WebKitGTK's development package, which only the owner can
do. Until then, and wherever the helper cannot run, the tab says why and opens the builder's own browser.
**decided (owner, 2026-11-28)** On Linux it stays so unless the builder installs `libwebkit2gtk-4.1-dev`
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
  title, whether it can go back, whether it is loading), `focused`, `open` and `refused` on its standard
  output. An explicit follow in Preview always requests a load. The address reported by the helper may
  come from an earlier navigation.
- A click on the page takes keyboard focus, and the helper says `focused`; the app's next mouse-down anywhere
  outside sends `blur` to hand focus back to the app's window.
- The app starts a helper when its page is shown and hides it when another tab, project, pane or modal covers
  the page. A helper's request to open a tab requires its page to be placed both when the request arrives and
  on a fresh frame before the app opens the tab. Restoration combines tabs that reached the same address and
  keeps the surviving tab selected if one of the duplicates was selected.
- The app reserves at most four helper slots. When another page needs a slot and all four helpers are still
  attached to pages, the least recently shown page rests and keeps its address. The next helper waits for a
  process to exit. A command thread owns each process and handles input, shutdown and reaping while the app
  keeps drawing. Closing the helper's input requests a graceful exit. The helper library kills it if it has
  yet to exit after one second.
- `x100-app::web::PageView` is the one page view. The Preview tab, a browser tab (`web::BrowserTab`), an HTML file
  and the lightbox's video draw it. It starts its helper when it is first drawn and places it whenever its rectangle
  changes. `web::frame`, called at the start of each of the window's draws, hides each live page that draw did not
  place, so another tab, another project, a dialog or the lightbox never has a native window over it, whatever hid
  the page. A video is above the lightbox it is in. The helper quits when its input closes, so it never outlives the
  app.
- **proposed (UI3)** What a page may do is one table, `x100-preview::rules`, that both web views ask.
  `Pages::Web` (Preview's server, browser tabs) goes to `http` and `https` addresses only, with a lasting profile in
  x100's own folder: `x100/webkit` under the user's data folder on Linux, `%LOCALAPPDATA%\x100\webview2` on Windows.
  `Pages::Document` (an HTML file, a static build, a video) keeps nothing and stays in its own folder or on its own
  server. A new window is a tab after a click and refused otherwise. Downloads, permissions and other schemes are
  refused with a word the app draws over the page. On Linux the file picker is refused as well; WebView2 has no call
  to refuse it. Nothing of the app is exposed to a page's scripts: no host objects, no web messages, no developer
  tools. WebKit's own sandbox is on where `bwrap`, `xdg-dbus-proxy` and the display's socket allow it. x100's loopback
  ports each ask for a secret, so a page that guesses a port gets nothing; the video server's is in its path.
- A web address that is the recorded preview's server (its scheme and port, with every name of this computer taken as
  one) goes to the Preview tab. Any other opens a browser tab, whose identity is the address it shows now.
- The app finds the helper at `X100_PREVIEW_HELPER`, or as `x100-preview` (`x100-preview.exe` on Windows) beside
  its own executable. It embeds in a Windows HWND and an X11 window; on Wayland and macOS the tab says why and
  offers "Open in your browser".
- Folding `PortExposed` records `preview_command` (`command` and `port`) on the project and keeps it after the
  process ends. When a project has no running preview address but has a recorded `preview_command`, opening the
  Preview tab calls `projects.start_preview` so the daemon starts a dedicated preview server on the project's
  main checkout and exposes it on `127.0.0.1` automatically.

**decided (owner, 2026-11-14)** A terminal connection's screen is shown without its program's own input box and the
hint lines under it, in both interfaces, live or ended. Nobody types into a connection's terminal from x100, so they
only take room. There is no setting to show them.

**proposed** How it is decided and drawn:

- One rule, `x100-client::chrome`, says how many rows at the bottom of a screen are the box and its hints, from
  the screen's rows as text and the lease's harness kind. Each known program's box is matched by its shape,
  anchored at the bottom of the screen. Claude Code's is a rule of `─`, the `❯` prompt, a second rule and the
  hints under it, with its right-aligned effort hint above the box when shown. Codex's is the `›` prompt between
  two blank rows, then the model's line and the key hints. The rule was written against Claude Code 2.1.325 and
  Codex 0.167.1, from screens recorded on the fake provider at several sizes and moments, kept in
  `x100-client/tests/data/screens`.
- When the bottom does not have that shape, nothing is hidden, so a version that draws its box differently
  shows its whole screen rather than losing output. A harness without a known layout hides nothing. A line above
  the box, such as the "working" line, is output and stays.
- The pane shows the screen as if it ended above the box: the desktop app paints, places the cursor, selects
  and scrolls only that far, and the terminal interface shows only those rows. The size asked of a run's live lease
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

- The app's agent view is a GPUI `list` of one agent's thread: every turn of every run, oldest at the top and the
  newest at the bottom, aligned to the bottom and following its tail. A run starts at a thin divider that names
  why it was woken and when; there is no run selector. Older runs are read in bounded pages as the reader
  scrolls up, and the list keeps its anchor on the row that was on view, so nothing moves. The same message
  block, list and composer (`x100-app/src/thread.rs`) draw the project lead's chat and the task discussions.
  Skills and Events are icon buttons on the agent's header row; each opens a pane beside the thread, held
  by the view of that agent, so what is open survives refreshes and resets when another agent is opened.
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
- Tabs: Chat, Agents, Specs, Tasks, Usage, Log, Preview, Settings (plus Infra when linked). Any run opens from the
  tree, with its thread, and its agent's waits and jobs under `w`. A terminal connection's screen is drawn through
  `vt100`, without its program's input box. A secret is typed masked and never drawn.
- The last project and tab are kept in `x100-tui.state` beside the daemon's socket, and on Windows in
  `%LOCALAPPDATA%\x100`.
- Single commands print one tab-separated record per line: `projects`, `new`, `send`, `chat`, `log`, `actions`,
  `approve`, `deny`. `chat` and `log` follow with `-f` and stop at `--until TEXT`. Exit codes: 0 done, 1 refused
  or failed, 2 usage, 3 no daemon, 4 timed out, 5 the daemon is another build.
- **As built (R6b).** `x100-client::roadmap` holds the Tasks tab's rows (`Roadmap`, from the fold and the
  builder's `Folding`) and a task's or a file's thread (`Thread`) for both interfaces, so neither works out
  which tasks show or what a thread says. See [The roadmap](#the-roadmap).
- **As built (2026-12-01).** `x100-client::task_view` holds the Tasks tab's filter controls and
  `x100-client::timeline` its timeline layout, for both interfaces; the app's `tasks` module draws the table, the
  timeline (`tasks/timeline_view.rs`) and the chart (`tasks/chart.rs`), the two last from the daemon's
  `tasks.times` and `tasks.series`.
- **As built (K6a, 2026-12-10).** One thread controller, `x100-client::thread_controller::ThreadController`,
  decides an agent's thread for both interfaces: the listing of the agent's runs, the run shown and the run pinned
  (`select_run`, `follow_newest`), the trail into a subagent's thread and back (`open_child`, `back`, `go_to`), the
  fold keys (one set for the runs, one per subagent thread), the older pages read as the reader scrolls up
  (`read_older`, `older_arrived`), the follows of the shown run and of the other live runs, and the lead stream.
  Its selection is a run's `ThreadKey`; the agent only scopes the listing. Each interface implements its
  `Adapter` (list, follow a run, follow the lead, read an older page) on its own runtime: the app's `ThreadPane`
  with GPUI tasks, the terminal's `ThreadUi` with tokio tasks whose messages come back through its event loop.
  One follow loop, `thread_controller::follow`, retries a lost follow from its last row after 0.5 s, doubling to
  30 s. The interfaces keep drawing, input mapping, invalidation and the raw terminal, and each adds one guard
  before an older page: the app reads none after a failed read until the reader scrolls to the top again, the
  terminal none while the raw terminal is shown.
- **As built (K6b, 2026-12-10; the app's Agents tab removed 2026-12-15).** The Agents tab replaced the Team tab in
  both clients, and only the terminal still has it. `x100-client::team_view`
  builds the tree (`tree`, with the set of folded runs the client keeps for the session) from the fold's run rows,
  the same rows `runs.list` returns, and names each run (`label`, `run_label`). `ThreadController::for_run` scopes
  a controller to one run: its listing keeps only that run's threads and it never moves to another run, so a
  node, a run's tab and a terminal view each show exactly the run they opened. `thread_view::Item::Delegated`
  carries the run an x100 `delegate` call started (`delegated_run`, read from the call's result), so the row
  links to it. In the app, `ThreadPane` has two hosts: the lead's chat (agent-scoped, following the lead) and a
  run's tab (run-scoped). It emits `PaneEvent`s (open a run, a task or a reference) that its
  host turns into a `tabs::Open`. `refs::resolve` is the one place a found reference becomes a
  `Place`. An `agt_` id is a
  link only when the agent has a run. A pane drops its parsed messages when the project's team or tasks change,
  so an id written before its run was known is named once it is. `markdown::Ref::Run` makes a `run_` id a link like an
  `agt_` id; both open the run's thread. The terminal keeps a stack of `RunUi`, each a `ThreadUi` for one run and
  the tab and place it was opened from: Enter on a subagent, a delegation, a run in a task's thread or a message
  naming a run pushes one, and Esc pops it. The stack holds at most `RUN_STACK_DEPTH` runs; past that its oldest
  is dropped and the next keeps its way home. A tab key (a number, Tab or Shift+Tab) clears the stack, so the
  Agents key shows the tree and Esc never jumps to another tab. Folded nodes are kept per project in
  `App::collapsed`.
  **proposed (K6b)** The stack depth of eight in the terminal, and
  opening a subagent there as a new view on the stack rather than in place.
- **As built (UI3, 2026-12-15).** The app's main panel is one strip of tabs (`x100-app/src/tabs/`), by the owner's
  words of 2026-12-15 quoted in `PRODUCT.md`, "The app window". They replace the side panel of 2026-12-10, and
  `side::SidePanel` is gone.
  - With no tab open the shell omits the divider and gives the chat the full width. The main panel
    renders only its controls in the lead header, or beside the compact pane buttons. Its saved split
    remains in place for the next opening.
  - `strip::Strip` is the state, with no GPUI in it: the core tabs, each open or closed, the opened items, their order
    and the one shown. A separate list keeps earlier visits, once per tab. Closing the current tab selects the
    most recently visited tab still open. Dragging changes only the strip order, which also determines keyboard
    cycling. The saved list uses slot positions so that restored items can get new IDs. Property tests check that
    every core tab is accounted for and every tab in the history is open and appears only once.
    `item::Item` defines what an item tab holds (a task, a file, a run, a discussion, a review or a page),
    how to tell whether two items are the same and how to title them.
  - Every opening is a `tabs::Open` that goes through `MainPanel::follow`, which emits `tabs::Opened`, so a shell that
    shows one panel at a time knows when to turn to this one. A view emits `Open` and never opens a tab itself.
  - `Item::Run` holds a `ThreadKey`, so each run, and each subagent a harness started inside one (`ThreadKey::call`),
    has a tab of its own, and `Open::Run` is how any view opens one. A subagent's title comes from its pane's header
    (`MainPanel::name_from_views`), since the fold does not hold it: until its tab is first shown after a restart it
    reads "Subagent of" and its run's name. On restore the daemon's thread list checks saved child keys.
    `agents::Drafts` holds a `Composer` per exact thread in the project, so a draft outlives a closed tab.
    Lead and run tabs render `chat::conversation` around the same `ThreadPane` and `Composer` types.
    The sticky task link and activity row sit outside the scrolling list. The elapsed time shares
    the current action's row. The combined list opens above it. The worker's composer sends
    directly to that agent. The link opens the run's task discussion with its own comment field.
    The subagent menu follows the run's parent links and the harness's thread list. A worker tab
    keeps child metadata across that agent's work runs, while its transcript and subscriptions
    stay on the selected run. A native child needs its own run id to have children of its own.
    A finished parent lease cannot keep a native child in the active count.
    A native child's composer addresses its parent.
    A child of Lead observes the existing question dock without moving the draft in Lead chat.
    `MessageRecord.delivered` gives the first run and event sequence that received a direct builder message.
    The client omits a duplicate single-message input from merged chat and keeps the original in the run. `Open::Agent` opens the
    agent's latest run, and shows Tasks when it has none. The `lead-run` icon follows it for the project lead.
  - Tasks is the core tab shown at first, and the one shown when the shown core tab is hidden.
  - A core tab's view is made when it is first shown and kept when the tab closes. An item's view is dropped with its
    tab. Only the shown view is drawn.
  - `saved` writes the strip as JSON under the user's config folder, `x100/tabs/<project>.json`, when it changes. On
    the way back an item whose task, run, upload or file is gone is dropped.
  - **proposed (UI3)** A link in a document is looked for beside the document, then at the project's root, and `../`
    goes no further than the project. A link with a line into Markdown or HTML shows the source at that line.
  - Measured on Linux under WSL2 in a development build, three runs each, by `screenshots/measure-tabs.sh`: ten files
    of 1,000 lines (63 KB) opened and coloured take the app's private memory from 89 to 95 MB to 121 to 129 MB, and
    thirty to 163 to 169 MB, so about 3 MB a file. Ten tabs restored and not yet shown cost nothing that shows (92 to
    95 MB). With thirty tabs the app's processor time over 20 idle seconds is what it is with none (0.2 to 0.3 s).
- The app draws commands inside an open fold directly alongside inputs and thoughts. The outer
  summary owns file previews and diffs. Opening a row converts the end position to a visible scroll
  offset. When row identities stay the same the list remeasures them in place, keeping even a
  partially visible group anchored. The thread scrollbar uses the same list state. Middle-button
  movement past the drag threshold sends pixel scroll events to the pane where the press began.
- Both clients render a chat report as ordinary thread text. The stable instructions for the project
  agent explain `xlk_preview` and full task ids. The shared reference scanner recognizes whole
  tokens. Each client resolves them in the current project to Preview and named task links.
- **The clients' modules (K6a).** No source file of `x100-client`, `x100-app` or `x100-tui` is over 1,000 lines.
  `x100-client::thread_view` keeps the rows of a thread and has `group` (work groups and their call lines) and
  `runs` (the run listing, headers, the header's "waiting on N subagents" and subagent states) and `fold` (the
  groups of events between messages: `stands_alone` is the rule, true only for a message, a post that is not `By::X100`, a need and a held action, and a `Fold` carries the marks a click flips,
  `fold:` on a member to open it and `shut:` on every member once closed, so a fold's open state survives a
  merge and a reader's close holds) and `notices` (`coalesced` joins the adjacent notices of one run's start into
  an `Item::Notices`, which keeps the rows it was made from, their short `line` and their full `words`; `notice`
  names the rows that join, and a `RunBoundary` always begins a new line). The app calls `coalesced` before
  `folded`, so a line is one row of its fold while the fold's summary still counts each notice. The line has its
  first row's key, so it stays open as it grows. The terminal does not call it; `wording` has `actions`, `leases`, `project`
  (settings, project setup and jobs) and `tasks`. In the app, `settings` has `connect` (the harness connect form)
  and `draw`; `tasks`, `chat/model_picker` and `agents/threads` each have a `draw`, and `agents/threads/notices` draws the
  notice blocks; `select` has `text` (selectable
  text) and `input` has `field` (the text field element).
- **decided (owner, 2026-12-16)** The desktop calls the existing `Tab::Budget` tab Usage, preserving
  saved tab positions. It displays `Usage::all_input()` plus output for both project and agent totals.
  The ledger and spending gate stay unchanged. In the project model picker, Ask me about sends
  `SettingChange::AskMeAbout` independently of the model selection and the next message.
  Settings uses one Integrations card for accounts and services and one Sandboxes card for
  machine and project controls. An omitted field keeps its daemon value.
- Settings has the project's Homebox link and Deploy now. The Homebox key is typed masked. GitHub's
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
  selects, toggles, and pickers save immediately on click. The shared thread pane uses
  `thread_view::folded_with_media` to keep adjacent commands, thoughts and inputs together. The final
  live group shares a control with the current action and timer. Expanding it shows its rows once in
  the main list. Messages, media and subagent cards separate groups. Blocking notices and model
  handoffs stay visible. The lightbox uses the window's pixel coordinates directly for the fitted
  image and recomputes the fit on resize. `markdown::Markdown::parse_naming`
  puts each id a message or a comment names (`tsk_`, `agt_`, `cmt_`, `msg_`, `fil_`, `evi_`) by the name
  `refs::named` gives it: an agent by its role, a task by its number and title, the others by a short label.
  Each is a link that `MainPanel::open_ref` opens where `refs::place` says. The chat, the task and file
  threads (`ThreadView`) and a merge's line comments (`ReviewView`) all draw bodies this way; the threads and
  the review send a click up as an `OpenRef` event. An id the project does not hold, or one among other code
  in backticks, stays as written; an id alone in backticks is drawn by name. Only the window changes: the
  stored text keeps its ids. The binary starts the client with
  `Client::start`, then opens the main window directly. The motion preference is read on another thread and
  animations stay off until it arrives. `Session::connecting` takes a ready snapshot immediately or shows
  connection progress until it arrives. The selected project's composer takes focus on creation.
  The UI font is Geist and the code and terminal font
  is Geist Mono, on every platform. `x100_app::init` registers the ten static TTFs the app uses from `assets/fonts`: Geist
  regular, medium, semibold, bold, italic and bold italic, and Geist Mono regular, bold, italic and bold italic. They are
  unmodified files of the official v1.10.0 release (`geist.zip`, SHA-256
  `d1d0044f445342e257e83689207d38c0ebb027906b37f353d31ffb773af13232`), with its licence beside them (`OFL.txt`, SIL OFL 1.1).
  Geist Mono turns on no ligatures, so a code line keeps one glyph for each character. Symbols neither font has,
  such as a check mark or braille, come from the system's fonts. `harnesses.connect` and
  `harnesses.disconnect` persist multi-account provider entries in
  `DaemonSettings.accounts` (`HarnessAccount` with `HarnessAuth::Login` or `HarnessAuth::ApiKey`), giving each
  account its own `HarnessId`, optional label, vault credential or login path, and distinct router `Account` for
  seamless handover.

### The builder's MCP server

**proposed (2026-11-27)** `x100-mcp` is a third client of the daemon, for an outside agent that acts as the
builder: Claude Code imports a project, talks to its project lead and settles what waits for the builder, while the owner
watches the same project in the app. It is a stdio MCP server named `x100`, on the official SDK (`rmcp`) that
`x100-orch` serves the workers' tools with. How to register it is in `docs/MCP.md`.

- It is a crate of its own, not a binary of `x100-tui`, so neither carries the other's dependencies: the
  terminal interface has no MCP SDK and the server has no ratatui. It depends on `x100-client`, `x100-core` and
  `x100-proto` only.
- It holds nothing of its own. Each reading tool words the state `x100-client` folds, in the words both
  interfaces use (`words`, `wording`, `loglines`, `roadmap`, `review`, `waiting`), and each acting tool is the
  daemon method the app calls for the same thing. A message answers the project lead's open question by default, as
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

## Several machines

**decided (owner, 2026-12-15)** Each machine runs its own `x100d`, which owns that machine's projects, their log and
their agents. Machines are linked once, with a pairing code, and the app shows the projects of all of them, each
addressed by its machine and its own id there. Nothing is replicated and no agent moves between machines, so a project
can be reached only while its machine is on. There is no home daemon and there are no runners.

A command that an agent here runs on another machine is a separate thing and needs no daemon there: see
[Commands on another machine](#commands-on-another-machine).

**proposed (2026-12-28)** How the link works (`x100d/src/computers`, `x100d/src/gateway`):

- **One code, once.** `x100 computers link` on one computer shows a code that links one other computer within two
  minutes, and `x100 computers link CODE` on the other uses it. Both need the gateway on. The one that made the code
  calls the other back at the address it gave before it agrees, so a link always works both ways.
- **Keys.** A computer's identity is its gateway's certificate and key. Each side keeps the other's public key, address
  and fingerprint. A connection is pinned to that fingerprint and signed in to as a phone's is.
- **Looking.** While its gateway is on, a daemon asks each linked one every 10 seconds for its name, phones and
  reachable agents (`computers.read`), and less often while it does not answer, up to once a minute. It gives its own
  address each time, so a computer that moved is found again once it reaches the other.
- **Phones are shared.** A phone paired with one computer may sign in to every computer linked to that one, with the
  same key. It learns their addresses from `computers.list` and connects to each directly, so no project passes
  through another daemon. Only the phones paired with a computer itself are passed on. Revoking a phone anywhere
  revokes it on every linked computer. Each is told at once and confirms it. `x100 devices revoke` names every computer
  that did not confirm within 5 seconds, because such a computer may let the phone in until it next reaches this one.
  The phone's key is kept with the time it was revoked, and passed on with it. So a computer that was off cannot bring the
  phone back, and neither can one that paired it under another id, even one linked only to a computer in between. The
  phone is taken again once it is paired after that time. Times of two computers are compared here, so their clocks
  should agree: a pairing made while one clock is behind may have to be made again.
- **Ending it.** `x100 computers unlink` ends the link on both sides and unpairs the phones that came with it. A
  computer that was off hears of it when it is refused three times in a row.
- **What a link is worth.** A linked computer can let its phones in here and write to the agents here. With
  `run_without_sandbox` on that is anything the builder can do on the machine, and `x100 computers link` says so.

The phone app lists the projects and what waits of every computer together, and names the computer when there is more
than one. The desktop app and the terminal interface show only their own computer's projects so far.

### Agents of other projects

**decided (owner, 2026-12-28)** Agents can write to agents of other projects, on the same computer and on linked ones.

**proposed (2026-12-28)** (`x100-orch/src/elsewhere.rs`)

- `other_agents` lists every project that can be reached, with its lead and the agents that hold work, what each works
  on, and which computer it is on. `message` takes an id from that list. Inside a project the lineage rule stands.
- The message is recorded in both projects, as `Route::ToOutside` and `Route::FromOutside`, with the name of the
  project, agent and computer at the other end. The receiving daemon names the computer from its link, never from the
  message. It takes the same message once, however often it is sent.
- The receiver is told that the writer is an agent of another project and not the builder, that it can approve nothing,
  and how to answer. Every line of the message is shown to it after a `>`, and the names of the agent, project and
  computer are shown on one line, so nothing another project writes can read as a message from the builder or x100.
  The message is in the agents' threads and the log, not in the builder's chat.
- The message passes the gate like any other tool call. With `ask_me_about` at every decision it is held, and the
  builder sees the whole text and whom it goes to. It is sent once approved.
- No files go along, a message is at most 20,000 bytes, and an agent sends at most 60 an hour, so two agents cannot
  keep each other busy without end. The receiving daemon holds the sender to both, and lets one agent take at most 240
  an hour from outside its project. Known credential values are taken out first, as from every tool call.
- A computer that is off refuses the message to its sender, which can try again. Nothing is queued. When a computer
  stops answering on the way, the sender is told that the message may not have arrived.

Phones and other computers are clients of those daemons, over the builder's own private network. There is no
x100-operated server. Not decided, and not needed before V2: whether a relay run by the x100 project is acceptable for
devices that cannot reach each other directly. It contradicts "no server" but is what makes a phone work away from home.

## Licence

**decided (owner, 2026-11-13)** MIT alone, in one `LICENSE` file at the root.

## Code from elsewhere

**decided (owner, 2026-11-11)** x100 shares no code with any other project. It may take concepts from prior work,
and everything it needs is written down in these documents, so they stand on their own.

## Defaults the owner may want to overrule

None of these blocks work. Each is built as written unless the owner says otherwise.

1. The gate does not ask about every shell command inside a sandbox.
2. The delegator, not a classifier, states the effort a task needs, clamped into the project's `effort` range. The
   project lead's own effort comes from that range and the router's per-turn choice: the rating that set it
   (decided 2026-11-17) is dropped (owner's answer Q8, 2026-12-08).
3. The terminal interface uses ratatui.
4. An agent has one connection at a time. Work that should run in parallel goes to fresh agents.
5. A takeover always rebuilds the new connection's context from x100's own records, never from a provider's own
   resume, even on the same harness.
6. Connections do not outlive the daemon, so a daemon restart is a takeover for every working agent.
7. After three connection failures in a row the agent is held and tried again after a backoff; its task is never
   reported failed for it (the owner overruled the earlier default on 2026-12-01, after T-214).
8. A compatible lease only has to meet the task's effort, so a takeover may run at a lower effort level than the
   lease it replaces when the task needs no more.
9. Accepting a task merges the assignee's branch into its delegator's, and the project lead's report merges its branch
    into the project's main branch.
10. There is no team to change (owner's plan of record, 2026-12-05, section 15): every `delegate` mints a fresh agent
    or reuses a finished child of the delegator's agent.
11. Budgets count cost at list price, also under a subscription login.
12. A headless connection's provider login is an API key in the vault. A terminal connection uses the builder's local
    login, of which its sandbox shows only what the program needs, read-write since the program rewrites it on
    a refresh (see [What a sandbox shows of a login](#what-a-sandbox-shows-of-a-login)). x100 itself never reads
    it.
13. Opening an agent shows its terminal for watching. The builder does not type into it.
14. Without an OS keychain the vault's key is a file only the builder's user can read.
15. The task tree names only its top two levels, epic and story, and is as deep as the work. The project lead links the work it opens at the top to a spec heading, `path#anchor`, while `specs` is on (owner's plan of record, 2026-12-05, section 19.2) and the project has a spec file; before its first spec file, a top-level task needs no link (owner, 2026-12-09). The builder can create an issue directly at any level.
16. A comment on finished work reopens nothing. It reaches the owner, which answers; a change it asks for is a
    follow-up the owner raises under the finished task, and the project lead takes it up as new builder's work.
17. Evidence lives in its own task's thread; an epic counts the recordings under it rather than listing them.
18. (R12) A worktree's ignored files are removed once its agent's work has merged and it holds no other task,
    with no setting to keep them: the next task builds again. A new project keeps no build room until the builder
    sets one.
19. (R12) Every start pack carries the repository's `AGENTS.md` from main, and no other instruction file: not
    `CLAUDE.md`, which in this repository only points at `AGENTS.md`, and never a file outside git such as
    `CLAUDE.local.md`.

One question is left for V2: whether a relay run by the x100 project is acceptable for phones (see
[Several machines](#several-machines)).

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
The app, terminal and MCP use that projection. MCP and `x100 send` answer the oldest open question when no id is
given; the app answers the question on screen in the approval stack (below), the terminal the one its draft was begun under, and a plain message
goes to the lead as an ordinary message while an approval is on screen. MCP accepts either message or choice,
refusing both together and invalid numbers.

Terminal sends resolve the target id and option label from one immutable project snapshot through
`questions::terminal_answer`, which takes the question the draft was begun under. `questions::prepare` refuses a choice or typed text for
a question that has closed, before an app send takes the draft or its attachments, and never drops the target or
picks another. A plain question still accepts an attachment alone;
a decision with options needs a choice or nonempty text. Numeric shortcuts require unmodified keys.

In the app, what a message answers belongs to its draft. `chat::composer` holds `Option<Aim>`, `Answer(question)` or
`Apart`, which is set from the dock when a draft begins and dropped when it is sent or emptied, so no choice outlives
its draft. The dock only shows cards: its keys and arrows, `SessionEvent::Stack` from the project's orb and an item
leaving never touch the aim. `Composer::answer` alone sets it on an existing draft, from "Answer <name>" over the box
and from Answer in the chat. `Composer::choose` submits an option with no text and no files, so it cannot take a draft's.
A send whose question is no longer open, or whose project is not loaded, is refused with the draft kept and never goes
out unlinked. `submit` keeps a `Sent`, the text and files that went, and on success `take_out` removes only those, so an
edit or an upload made while waiting stays. The text is matched by `TextInput::revision`, which every change to it
raises, and the files by their ids, each apart from the other, so the same words typed again for another question are a
new draft. `Fault::of_send` says "Not sent" only for an error that proves it; a
lost connection or a timeout is "Not confirmed".

A press belongs to the card it began on. The dock's elements are keyed by its item, so a button held down while the card
changes presses nothing, the second press of a double click is dropped, and a digit is taken only from the message
input, and after `DECIDE_AFTER` on a card that came by itself. The window tracks decision keys above the text
selection scope, so a press that began on selected text stays held across focus and project changes. Only a fresh
press can decide or choose. GPUI marks repeats on macOS, Windows and Wayland. On X11 it can deliver a synthetic release and
press in separate batches. A release must last 50 ms before the window accepts another press of that key.
A release that went elsewhere costs one press that does nothing. In the thread, `say_each_answer_once` drops the
choices of an answered question and the stored `free-form:` prefix from what is drawn, unless the answer is exactly one of
the question's labels. `question_answered` finds the question named over the builder's answer.

A question takes one answer. A client's snapshot can be behind, so the daemon decides: `chat.send` checks the
question inside the commit that writes the answer, under the project's writer lock. Of two clients that answer at
once, the first writes its message and the other gets `wrong_state`, with nothing written. The check reads the
folded reply, so it holds after a restart. A reply to any other message, and a message with no target, are taken as
before, so a builder who wants to add to an answer sends an ordinary message.

`Message::replies_to` says what counts as a reply in the fold: a message from the lead to the builder is answered
only by one from the builder to the lead. The lead's own post in reply to its question, and a message between
agents that names it, keep their `in_reply_to` and leave the question open.

A terminal `Draft` is the text, the files and `to`, the lead or one question. `to` is set by the edit that makes an
empty draft not empty, from `StackUi::on_screen`, which drawing the dock sets, so a question that closed or came up
since the last draw cannot change it. `App::drafts` holds each project's `Drafts`, the open one and the refused ones
that wait for the box to be empty, so a tab, Settings or another project on screen does not touch them. Enter moves
the whole draft into the send and `Msg::Sent` returns it on an error. An upload belongs to the draft in which
its path was asked for: `App::choose_file` gives that draft a token, the upload counts as part of it until it ends,
and `Msg::Uploaded` finds the draft by project and token. A draft that came back while the path was typed waits
again. The restored draft keeps its one-second guard against sending and deletion across cursor moves.
Opening the file in a different draft leaves the guard behind. If the draft was cleared, the file joins no other. `ClientError::refused` separates a
daemon's refusal, after which nothing was written, from an error that leaves the outcome unknown.

A file's bytes are stored and removed only under the project's writer lock, together with the event that names
them: `Writer::keep_bytes` and `drop_bytes`, for uploads, recordings and check output. So removing the last file
with some content cannot take the bytes from another that is being added. `files.remove` with
`unless_used` refuses a file that `ProjectState::file_in_use` finds named, which is how MCP `send` takes back the
uploads of a message the daemon refused.

**The approval stack.** One list holds what waits for the builder to decide in the open project: held approvals,
held merges and the lead's questions. `x100_client::stack::items` makes it from `waiting()`, in its order (oldest
first, questions as they were asked), keeping the `Held`, `Merge` and `Question` kinds, each with the acts
`Waiting::acts` gives it. `stack::settle` says which item shows: the one selected while it is still open; when it leaves, the next open item
after it, else the nearest before it; with none selected, the oldest; and something whenever any item waits. A new
item never changes what is shown, only the count. `stack::shown`, `position`, `step` and `reply_target` read the
list for both interfaces, and `stack::clip_middle` cuts a request of more than 4,000 characters to its first and
last 2,000, naming how many are left out. The app draws it as `Dock` (`x100-app` `dock.rs`) between the chat's
thread and its composer, and the terminal as a row of its own between the chat and the input. Each keeps the item
selected by key, the time it came on screen, the fold per item and, in the app, the decisions in flight. Alt+Y and
Alt+N are ignored for one second after an item comes on screen, on the clock the tests control: the executor's in
the app, an injected `Clock` in the terminal. Nothing else reads the stack. What waits and is not in the stack is a card in the lead thread
(see [What needs the builder](#what-needs-the-builder-pause-and-stop)).

**Decided (owner, 2026-12-03; spec revisions replaced by spec files, plan of record, 2026-12-05, section 19.2; builder's new task for the project lead wakes it (owner, 2026-12-09)).** Builder task edits use issue fields. The project writer applies each patch to the latest folded record under its write lock and checks an optional expected revision there. A builder creation records its client request id for replay and retries. The builder edits the project's spec files in the repository like any other file; x100 keeps no spec record of its own. Person assignments prevent agent delegation. Edit notices enter the agent inbox without starting a turn or ending a wait. The one exception is a new task the builder creates for the project lead and does not assign to the builder: while the project lead is planned, idle or at work, its notice is delivered as a waking item (`builder_issues::create`), so it starts a turn, or the next turn after the one running. While the project lead holds a wait, the notice joins the inbox without ending the wait, and the end of the wait gives it with the items that ended it. The daemon writes the edit summary to the thread. Reflection counts direct builder comments as steering and excludes these automatic summaries. A passive edit can join a running worker turn or a turn started by another item. It cannot wake a held wait.

### Provider marks and task delivery (2026-12-15)

The desktop embeds the three providers' own colour images from `assets/providers`. Custom providers use an
initial. Auto keeps its neutral star. A builder comment shows the names of the agents whose inboxes still have
that comment waiting or awaiting confirmation. Delivery removes the label. This says nothing about whether
the agent has acted on the advice.

## Conversation controls and live work (owner, 2026-12-16)

The project menu opens a new thread or changes the project. Thread edits go through
`EditConversation`. The project log records a rename, removal or fork against a root message.
The desktop aligns hover controls with the sender in chat, run tabs and task discussions.
Only agent messages in a project conversation offer the fork control.
A fork has its own root. Its source and sequence limit select the inherited messages for display
and prompt history. Earlier questions are read-only in the copy. A removal hides a thread, keeps
its tasks and history, and requires outstanding questions to be answered first.

The desktop renders patches only in an open command group. When a group spans inputs,
the enclosing summary owns the combined patches. Previews of files read remain visible
when the group is closed.

The sidebar and chat test the same live lease and run. A warm connection is idle. A native child
also needs a running thread from that lease. The activity row reads the current turn, expands to
show the work and refreshes the elapsed time once a second. The shimmer follows the motion setting.
Tool arguments and results remain unchanged in storage. Only the display flattens shell inputs,
indents x100 fields and links project references. Each reference type has its own vector icon
inside the clickable text range. Moving between a link and plain text updates the cursor.
Pasting an image goes through the composer upload path and associates the file id with a removable name in that draft.

When another agent owes a report or a question awaits the builder, the agent can finish its response
and yield. An inbox delivery wakes it. Explicit `wait` remains available for deadlines and progress.
An unfinished leaf task without a pending reply still gets a nudge.

A `comment` with a status becomes a report with a `TaskPost` before the gate. The report keeps its
assignment, coverage and review checks. File validation, evidence, the comment and the report commit
together. The task thread combines duplicate report text with the comment and shows status transitions
in order. A recording can request its viewport before the first page load. A failure card includes
the full assignee reason and a link to the task.
