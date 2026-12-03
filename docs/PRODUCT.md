# x100 product spec

What x100 does, feature by feature, and which features are in v1. Read it before changing behaviour.
`ARCHITECTURE.md` says how x100 is built and `V1_PLAN.md` what was built first.

Written 2026-11-11 for the first build, from the owner's brief and the decisions made while building the website,
x100.dev. Changed with the owner's decisions since.

## Contents

- [What x100 is](#what-x100-is)
- [Clients](#clients)
- [Words](#words)
- [Rules of the organisation](#rules-of-the-organisation)
- [Features](#features)
  - The window and its tabs: [The app window](#the-app-window), [Chat](#chat), [Team](#team),
    [Waiting and scheduled jobs](#waiting-and-scheduled-jobs), [Specs](#specs), [Tasks](#tasks),
    [Files](#files), [Budget](#budget), [Log](#log), [Preview](#preview), [Infra](#infra),
    [Settings](#settings-per-project), [Settings for every project](#settings-for-every-project),
    [Objective and rounds](#objective-and-rounds)
  - What x100 does underneath: [Bring your own](#bring-your-own-tools-agents-stack-os),
    [Drivers and handoff](#drivers-and-handoff), [Anywhere](#control-everything-from-anywhere),
    [In the loop](#stay-in-the-loop-or-out-of-it), [Security](#strict-security),
    [Reflection](#automatic-reflection-and-evolution), [Performance](#maximum-performance),
    [Free](#free-forever-make-it-yours)
- [What the website shows that is not a requirement](#what-the-website-shows-that-is-not-a-requirement)
- [Open questions](#open-questions)

## What x100 is

An agentic management environment (the category's name, **decided (owner, 2026-11-28)**): a desktop app that
runs teams of coding agents as an organisation. You talk to one agent per project, the chief. The chief plans the
work, forms a team of leads, and reports back. Leads run their own workers. The name is the goal: one builder in effective control of 100 or more agents.

x100 is free and open source.

## Clients

| Client | When |
|---|---|
| Desktop app | MVP |
| Terminal interface (TUI) | MVP |
| Mobile app | V2 |

Every client is a view onto the same daemon, so each shows the same projects, chat and tabs.

- **proposed (2026-11-28)** A client never passes off what it held before as the daemon's state now. When the
  connection to the daemon is lost, or the daemon is now another build, the desktop app and the terminal's
  full screen say so above whatever they show, with how to recover, until a daemon of their build is back; the
  builder's MCP server refuses every call with the same words. A single command of the terminal connects afresh
  each time, so it is never stale.

## Words

| Word | Meaning |
|---|---|
| Builder | The person using x100. Say "builder", not "developer". |
| Project | One body of work with one chief. Projects are separate from each other. |
| Worker | A durable member of a project's team: the chief, a lead, a manager worker, or a leaf worker. It keeps its role, memories, skills, sandbox ownership, and work while agents (drivers) come and go. Stored logs preserve the wire id `agt_` and field name `agent`. |
| Chief | The project manager-type worker: the single worker a builder talks to in main chat. It owns the outcome, exclusively edits specification documents and specifications, curates tasks, and delegates work. Not "CEO". |
| Manager | A worker allowed to create workers under it, raise tasks, delegate, review reports, and update operational project settings, codebases, and environments: the chief, leads, and workers created with `manager: true`. |
| Leaf worker | A non-manager worker (`manager: false`) that executes assigned tasks and reports back. It cannot create workers, raise tasks, delegate, or review reports in x100, though the coding agent driving it may use internal subagents inside its sandbox. |
| Agent (Driver) | The swappable harness and model runtime driving a worker's turn on a local or remote environment. Not pinned 1:1 to a worker: when an agent fails or hands off, another takes over. Stored logs preserve the wire id `drv_` and field name `driver`. |
| Swarm | One durable worker with `max_concurrency > 1` running multiple tasks concurrently, each on its own agent (driver), `(Worker, Task)` sandbox, and per-task branch of its own (`x100/<agent>-<task>`, so a task handed on to another such agent has a branch for each), sharing the worker's memories and skills. |
| Team | The chief and all workers beneath it. |
| Effort | How much capability a task needs, and an agent (driver) gives: Low, Medium, High or Max. |
| Harness | An agent program x100 runs: Claude Code, Codex, Antigravity, or a custom harness around an LLM. |
| Model | A provider's LLM that a harness runs, for example a Claude model. |
| Environment | A first-class local or Homebox remote environment attached to a project for sandbox compute, live preview, dev/staging/production deployment, and evidence capture. |
| Codebase / Branch / Commit | First-class git repositories (`0..*` per project), per-task branches (one per agent working on the task, `x100/<agent>-<task>`), and commit records linked to `(Codebase, Branch, Task, Worker)`. |
| SpecDocument / Specification | Chief-owned living specification documents (`0..*` per project) containing free-form categorized, subcategorized, and ordered specifications, each with its own comment thread. |
| Evidence | First-class verification artifacts (`BrowserRecording`, `Screenshot`, `CommandLog`, `Metric`, `Artifact`) linked to a task and the environment they were captured on. |
| Vault / Secret | Global vault (shared across projects) and per-project vaults storing encrypted secrets. Workers read only placeholder references via `list_secrets`, never raw values. |
| Machine | A computer or VM that runs drivers. In v1, the builder's own plus Homebox remote environments. |
| Handoff | A worker's work moving from one agent (driver) to another, mid-task included. The worker and its work carry on. |
| Delegate | Give a task to a worker below you. It reports back to you. A task you hold with nothing under it can be handed on whole, with no new task opened: once you accept the work, the task is back with you to report. Handing it on, even further down, takes nobody's wait away: each delegator above is woken by the report that comes to it, and keeps its own progress note on the task. |
| Job | Something x100 does at a set time or on a repeat: wake a worker, or delegate a task to it. |
| Skill | A reusable, versioned instruction set a worker can load. |
| Trial | A test the chief runs before changing how the team works: the same tasks done with and without the change, compared. |
| Lab | The chief's private space for running trials. Nothing in it touches the project. |
| Memory | Long-term memory: a curated note a worker keeps between tasks, which reflection and its managers look after. |
| Scratchpad | A worker's short-term memory: a few short entries it jots as it works, which expire and which its manager can read and promote into a note. Kept apart from memory. |
| Objective | A number the builder wants raised or lowered: a command x100 runs on the project's main branch, in a sandbox of its own, which prints a score. |
| Round | A stretch of work under an objective, with a budget of its own, that ends in a score. |

Agents are "it", never "he" or "she", in the product, the documents and the website.

## Rules of the organisation

These are the product's behaviour, not suggestions. Other documents cite them by number.

1. Every project has exactly one chief. Creating a project creates its chief. Starting a conversation creates the
   project, with no name yet. The chief sets it up, with a name and what it is for, once it knows enough from
   the conversation, and may change either later.
2. The builder talks to the chief. The chief answers first, then delegates.
3. The chief works out the team early, while it talks to the builder about the goal. The builder can direct who is
   on it. There is no fixed roster.
4. The chief is a manager-type worker that manages the project and never merges code of its own: it plans,
   maintains specification documents and specifications, routes, delegates and checks, and talks to the builder in
   main chat. The chief may create both manager workers (including leads) and non-manager workers directly under
   it. When a worker's report is incomplete or fails checks, its manager sends it back across as many internal
   rounds as needed until it is finished, or discards a losing competing strategy (`Discard`) without merging,
   which ends the task Cancelled, never Done. The
   chief still answers the builder's questions itself, and may read the code and run it to decide. x100 enforces
   that what the chief writes itself is never merged: it works on no task of its own, and only a task's branch
   lands.
   **Decided by the owner, 2026-12-01:** every accepted task lands on main. A task is an issue and its children
   sub-issues; its branch is the feature branch, cut from main; its completed report opens its merge request (the
   branch's diff against main, the check, the review thread); its delegator's accept, send back and discard are
   approve, request changes and close. Accepting squashes the branch onto main as one commit, "T-<n>: <title>",
   the report's summary and "Closes T-<n>". There is no lead branch in between, and a task is Done exactly when
   its work is on main. A parent (an epic or a story) is reported once its children are Done or Cancelled; its
   review is a real review of what they landed, and a send-back returns it to its assignee, who raises follow-up
   children and reports it again. A landing that would delete more than a few lines another task landed, or a
   file another task added, waits for the builder, naming each such task and what would go.
5. A lead or worker is not started until there is work for it.
6. Each manager is autonomous inside its budget and effort range, can create manager and non-manager workers under
   it, and can run parallel copies of a single durable worker (`max_concurrency > 1`) across competing tasks in
   separate per-task branches and sandboxes. **Decided by the owner, 2026-12-01:** scheduling is x100's job, not
   the managers'. Every task delegated is Pending, with nothing delivered and no branch made, and the delegator
   is told its place. x100 starts each agent on its Pending work as it has room, 1 In progress and 3 In review
   by default: urgent first, then normal, then later, and the one assigned first within each. The agent calls
   `start_task`, which makes it In progress. Changes requested always go to their assignee, even past its limit.
   A task can be cancelled with `cancel_task` from any status, and given to another agent with `reassign_task`,
   its status kept. Workers are told to report a task failed only for a real blocker, never to put work off.
7. Non-chief managers are encouraged to delegate and reuse a durable team of workers, though x100 does not hard
   block them from editing code themselves. Non-manager workers (`manager: false`) cannot create workers, raise
   tasks, delegate, or review reports in x100 (their driving coding agent may still use internal subagents inside
   its sandbox). A worker given its next task while it sits warm on its last carries that conversation on, with
   its prompt cache, unless the delegator sets `fresh`, the task runs on another model or effort, or the
   conversation has grown too old or too long; a long one is compacted first.
8. Work reports up: worker to its manager, manager to chief, chief to builder. A manager reports a task done only
   once the work it delegated under it is in: while a task under it is queued, in progress or waits for its
   review, a completed report is refused, naming each such task and what to do. A failed report always goes, so an agent
   can always give up.
9. No agent messages another, the chief included: `message` is between the builder and the chief in main chat
   only, and its schema names no other recipient. All communication between agents happens through comments on task or specification threads (alerting
   assignees, the task's supervisor when the assignee comments, the chief on spec comments, and any `@mentioned`
   workers) or via the initial prompt of a delegated task. The builder interacts only via main chat or comments on
   tasks and specifications; standalone file comment threads are not created (evidence files share their task's
   thread).
10. No agent is tied to a driver or a provider. A task runs within its assignee's effort range. New leaf workers
    default to Low through High when the chief supplies no range. Manager workers inherit their parent's range
    by default. The router can choose a different harness for each task and switch providers after a failure.
11. The chief can reshape the team after a piece of work: add a lead, fold one into another, or promote a worker
    to a lead.
12. An agent acts when work is delegated to it, a message reaches it, or a job wakes it. It can wait for any of
    these, and spends nothing while it waits.

## Features

Each item is tagged:

- **v1**: in the first release.
- **later**: designed for, not built first.
- **page only**: on the website for illustration, not a requirement.

### The app window

- **v1** A native desktop window with three areas: a projects sidebar, a chat with the chief, and a main panel.
- **v1** With no project open, the window shows the chief and a box to write in. There is no form. Sending the
  first message creates the project and opens the main panel. The project shows as "Untitled" until the chief
  names it. A small control starts a project on a folder that already exists.
  - **decided (owner, 2026-11-17)** x100's own repository can be such a folder: its chief, leads and workers do
    the roadmap's work there under the rules in its `AGENTS.md`.
  - **proposed (R12)** On a repository x100 did not create, x100 adds one line, `.x100/`, to `.git/info/exclude`,
    and keeps its agents' worktrees under `.x100/worktrees/` and their branches under `x100/`. It never rewrites
    history, never pushes, never edits `.gitignore`, and never touches ignored or uncommitted files: no sandbox
    sees the builder's checkout, only each agent's own worktree. The builder's tasks merge into the branch the
    folder has checked out, by a fast-forward of the checkout, so uncommitted work the merge does not touch
    stays as it was, and a merge that would overwrite it is refused and comes back to the chief. A folder with
    no branch checked out is refused before x100 adds anything to it. The Log says what the folder held
    (branch, commit, branches, remotes) and what x100 added. Closing the project leaves the repository as a
    developer expects once the builder removes x100's worktrees and branches; `docs/DOGFOOD.md` says how.
- **v1** A message accepts attached files, added with one "+" button. Attachments show as previews in the chat.
  "+" opens the desktop's own file dialog, choosing several files at once: Windows' dialog on Windows and when the
  app runs inside WSL, the system's own on macOS, and the desktop portal's on Linux. Files dragged onto the message
  box from a file manager are attached too, and the box lights up while they are over it. Only where no dialog
  opens does "+" show a field to type a file's path instead.
- **proposed (Tech, 2026-11-29)** Every agent a file reaches is told its id with its name, as
  `Attached: fil_… (name)`, and can open it with `read_file`: a text file as text, an image as an image the
  model sees. So a screenshot the builder attaches is one the chief, and any worker it hands it to, can look at.
  Large files and other kinds are refused, saying why.
- **v1 (owner, 2026-11-28, PRD-92)** Wherever the app shows what an agent or the builder wrote, in the chat and
  in task, file, spec and merge-line comments, each id it names is drawn as a link to what it names: an agent
  by its name (`@agt_…` as `@` and the name), a task by its number and title, and a comment, message, spec, file
  or evidence item by a short label. An id the project does not know stays as written. The stored text keeps
  the ids, so agents and the builder's MCP server read them unchanged.
- **v1** The main panel has tabs, in this order: Team, Specs, Tasks, Budget, Log, Preview, Infra,
  Settings. The Infra tab is hidden while the project has no Homebox link or non-local environments. Evidence and
  attachments live inline inside task comment threads rather than a separate Files tab. A tab shows a dot when
  something in it changed while it was not open.
- **v1** Multiple projects, listed in the sidebar with a live indicator and an agent count. Projects can be archived
  (hidden into a collapsible Archived section at the bottom of the sidebar, with one-click Restore) or permanently
  deleted from project Settings. The website's demo shows one project only because it is scripted.
- **later** Theming: accent colour, corner radius, sidebar side, density.

### Chat

- **v1** Free-form messages to the chief. The website's canned prompts are a demo device.
- **v1** A model and effort picker sits to the left of the Send button, defaulting to Auto. Opening it shows a
  dynamic three-pane selector built from the project's enabled harnesses and the models discovered at runtime from
  the installed agent CLIs (cached on disk and refreshed on rescan or binary update): provider icons on the left,
  searchable model choices for the chosen provider in the center, and that model's supported effort levels on the
  right. A model or effort picked and sent with a message becomes the project's pick for the chief, kept by the
  daemon with the project, not by the app: the chief runs on it for every later turn (follow-up reports, comments
  and handoffs included) until the builder picks something else or Auto. Restarting the app shows the same pick,
  and MCP (`send` `model`/`effort`, `model: "auto"`; `settings` shows it) reads and sets the same value; the
  terminal's command line does not set it yet. The Log says when the pick changes and that the builder changed it.
  Switching to Auto keeps the picked model while the chief's driver on it is warm; after its warm period the
  router chooses. (PRD-13, PRD-83.)
- **v1** "Fix subagents", a checkbox at the picker's bottom left, holds every agent of the project to the picked
  model, so a run can be made on one model alone (a Haiku-only run, say). With it on, every lead, worker and lab
  driver runs on that model on whichever allowed harness offers it, overriding the router and a task's own list
  of models, and each keeps its own effort: its range and its task's effort, at the nearest level the model
  offers when it offers none inside them. If no allowed harness offers the model, the turn waits and says so; it
  never runs on another model. On Auto the checkbox is off and disabled. The pick carries it, so it is kept with
  the project and sent with the next message; the picker's button adds "All agents", MCP `send` takes
  `fix_subagents`, `settings` says "subagents fixed to it", and the Log says a driver was chosen "as subagents
  are fixed to the chat pick". (Owner, 2026-12-02.)
- **v1** The chief's messages to the builder are an executive summary: what it did and what it needs, with more
  only when asked or when the builder would clearly need it. This governs its messages to the builder only,
  never its own work or its driver's output. While the chief is working, the chat shows "Working for 3m 0s",
  with the tasks opened since the builder last wrote (done of total) and how many agents have worked on them, the
  chief included. Under it one line names what the chief is doing now ("Read src/foo.rs", "Run tests",
  "Thinking"), with light running across it. Clicking that line lists every step of the turn, each with an icon
  for its kind, and clicking a step shows its full thought text, arguments, and output. Each step says its verb
  once: a command whose description already opens with it reads "Run the tests", never "Run Run the tests". A
  step that failed is in red; hovering it says why, and clicking it shows the error first. An expanded list shows
  about 25 steps and scrolls inside itself past that, so the box to write in stays where it is; while steps
  arrive it follows the newest, unless the builder has scrolled up in it. A button at its foot, above the box,
  folds it. Completed turns that performed work stay inline as a clickable summary line. A report that is simply done reads as the chief's
  answer, with no label over it; a failed report or one that asks something says so above it. A task or agent id
  in the chief's message is shown as the task's title or the agent's role, in colour, and clicking it opens it.
- **v1** The box the builder writes in is made taller by the button at its top right, which maximizes it and
  brings it back, or by dragging its top edge.
- **v1** The app opens on a liquid glass ball, lit and folded like the website's, on a window of its own with no
  frame, border or shadow. It swells in and at once spreads to the window's size; the window's frame and the app
  then appear under it as it fades. None of it waits for the daemon: the app shows straight away, says it is
  connecting until the daemon answers, and its projects fill in when it does. A connection that fails is said in
  the app, where the projects would be.
- **v1 (owner, 2026-11-29, PRD-94)** Decisions are cards above the composer. Each has a short header,
  the question, and two to four numbered options with labels and descriptions. The first may be recommended.
  Clicking a row or pressing its number sends its label as a reply to that question. Typing instead sends
  `free-form: <text>`. Cards show oldest first, one at a time with a count, and fold to reveal the chat.
  Plain questions still work. The terminal shows the same numbered choices; MCP `inbox` includes them and
  `send` accepts `choice` or `message` with `in_reply_to`. Each open card counts separately in waiting marks
  and notifications. The chief and leads are instructed to ask one decision per card with a recommendation.
- **v1** The chief can ask the builder a question and wait for the answer without stopping other work.
  - A written question of the chief's ends a sentence with a question mark and calls for a reply. A
    structured question can mark itself explicitly when question cards are available. Each unanswered
    question has its own item in the builder's inbox until answered. Status updates and messages saying
    “No reply needed” stay in chat. The chief's `wait` names no message: the answer reaches its inbox and
    wakes it, as anything else that reaches it does.
  - **proposed (chief, 2026-11-28)** Which open question a builder's message answers is one rule in the app, the
    terminal interface and the builder's MCP server: a message sent as a reply answers the question it replies to;
    one sent with none answers the chief's oldest open question, the one on screen as the builder types. The
    builder can still send a message that answers nothing.
- **v1 (owner, 2026-11-20, R16)** The builder gives the agents a file or folder of theirs outside the project by
  naming it with `@` in a message: `@~/photos/cat.png`, `@/home/projects/foo`. It is granted as the message
  arrives, before the chief reads it, and from then on every agent of the project can read and write it, at the
  same path, inside its sandbox. In the app `@`, beside `+`, or typing `@`, opens a picker that chooses a file or a
  whole folder anywhere on the machine, with the paths already granted at the top; in the terminal interface Tab
  completes a path after `@`.
  - **proposed (R16)** A path that does not exist, or that cannot be granted (below), is answered at once with
    why, and the message is not sent until the builder changes it.
  - **proposed (R16, round 2, 2026-11-20)** A path with a space is written in quotes, `@"~/my photos/cat.png"`,
    and both clients write it so: the picker and Tab completion quote any path that a word cannot hold, so what
    is sent names the path chosen and no other. Without quotes a path ends at the first space. Where the words
    after it on its line make a longer path that exists too, as `@~/my photos/cat.png` does when `~/my` exists,
    the message is refused naming the longer path and how to quote it: x100 never guesses which was meant.
    Where they make none that exists, the path is taken as it reads. Each message that names a path with `@`
    is followed in the chat by x100's note of where each leads, links resolved, and so does the answer to
    `chat.send`, so a path given by mistake is seen at once.
- **v1 (owner, 2026-11-20, R16)** A path written plainly in a message, or one an agent needs, is asked for: the
  agent's request waits for the builder with the path, what is there, why and who asked, and Approve and Deny.
  Approved, it is granted as an `@` would; denied, it is not asked for again unless the builder names it again.
  - **proposed (R16)** x100 finds the paths in the builder's messages and tells the chief which ones no sandbox
    shows yet. An agent asks for read-only where it only needs to look. A request waits for the builder at every
    "Ask me about" level.

### Team

- **v1** A project is initialized before its team is formed. A brand-new project is initialized by its first
  `set_up_project`, with no folder or on an empty one; an imported folder, one that held files or commits before x100
  opened it, by `initialize_project`, once the chief has written a specification in each of its BRD, PRD and ADD. Until
  then no lead or worker joins the team: `form_team`, `create_worker`, `delegate` to a new worker and a team change
  that adds a lead are refused, and the refusal names what is missing. Every project is held to this. A project
  whose team was formed before the rule existed keeps that team at work, and reads as not initialized until its
  chief calls `initialize_project`. When the daemon starts on such a project, it wakes the chief with a note to
  initialize it, and the list of what needs the builder shows the project until it is initialized. The terminal's Settings, the app's Settings, and the `projects` and `settings`
  the builder's MCP server shows each say whether the project is not set up, not initialized or initialized, in the
  same words from `x100_client::words::Initialization`.
- **v1** **decided (owner, 2026-11-28)** The chief invents any lead role it needs, each described in a short
  charter the builder can read; there is no list of roles to choose from.
- **v1** Unified agent detail view focused on one agent at a time, starting on the chief. The focused agent's face
  and status sit centered in the middle, with its direct subagents listed as rows below: name, current task,
  progress, current driver (harness, model and effort), and effort range. When focused on a sub-worker, clickable
  parent breadcrumbs starting with Chief sit at the top so the builder can move smoothly up and down the org tree.
  While an agent is actively working, its face perimeter animates with a physics-simulated rippling wave grounded
  to its natural outline.
- **v1** Rows update in place. Nothing blinks when unrelated state changes.
- **v1** Clicking any subagent focuses the detail view on that agent; clicking any breadcrumb returns to that parent.
  The Team view has no Stop button.
- **v1** **decided (owner, 2026-12-03)** Below the focused agent (expanded by default when the agent has no
  subagents, or toggled and resized from the bottom thought strip) is the **thread** of its current run, in the manner
  of a T3 Code thread. The assistant's words are plain text blocks, full width, with no bubble. The work between
  them folds into one summary row with an icon and a chevron ("Changed 1 file and ran 1 command", "Ran 2
  commands"), closed until opened, with a row for each call inside that opens to its input and output. Thinking is a
  row of its own with a distinct icon, showing its first line. What reached the driver for a turn is a row of its
  own, closed. A subagent is a bordered card: a status dot, its title and state ("Working", "Done", "Failed"), its
  kind and model, its elapsed time and a chevron, which opens the subagent's own thread, with a breadcrumb and a
  Back that return to the thread it came from, not to the newest run. What x100 did about an action stands where
  it happened ("x100 · command cargo test · held for you"). A turn or a change of driver is a thin rule. The foot
  says what the thread waits on ("Waiting on a subagent") and counts the agents active in it ("2/2"); a thread
  whose capture is partial says so there and on the card. An agent may serve two tasks at once, each in a driver of
  its own, so a bar over the thread lists every run that is going, for the builder to switch between, and a button
  lists its earlier runs. A new driver is a new run, with the change marked at the top of its thread. A "Raw
  terminal" toggle shows the terminal of a terminal-harness driver in the thread's place, for debugging and for
  what only its screen shows, such as a prompt that no row of the session holds: it is replayed at the sizes the
  daemon recorded and then followed live, and leaves out the program's own input box and the hint lines under it,
  such as "bypass permissions on (shift+tab to cycle)", since nobody types there: the daemon starts every turn. A
  "working" line above the box stays, and a program whose box is not recognised shows its whole screen. (The
  owner's decision of 2026-11-14.) The thread follows its newest row while scrolled to the bottom; scrolled up, it
  stays put, and a round button brings back the newest and follows it again. The terminal interface has the same,
  in text: `h` shows the thread, `[` and `]` switch between runs, Enter opens a row or a subagent, Esc goes back
  from a subagent's thread, and `R` shows the raw terminal. Under the thread, the agent's memories, skills and
  trials are folded to a row each, with a count, until opened. The agent's waits and jobs show in the Log. (The
  owner removed the table of drivers, waits, jobs and inbox from this view on 2026-11-12.) **Removed by this
  decision:** the stream of stitched sessions, with its seam at the top, its older sessions put in above it, and its
  "New Driver" indicator between sessions.
- **v1** **decided (owner, 2026-12-03)** Every driver of an agent, and every subagent it starts, has a **thread**:
  what it was given, what it thought and said, each tool call with its result, the subagents it started (each a
  link to a thread of its own, joined to the call that started it), and what x100 did about its actions (the gate's
  proposals and rulings, held actions, what was carried out, and landings), in the order they happened, like a
  session of Claude Code or T3 Code. All its context is in the thread: a person need not read terminal bytes to know
  what a run did. A thread whose capture is partial says so, and says how: a subagent whose call could not be told,
  a gap, or a harness that gives only a summary. Two drivers of one agent on two tasks are two threads. **Built:**
  the builder's MCP server reads threads (`thread`, and the threads of a task at the end of `task`), the protocol
  carries them (`threads.list`, `threads.read`, `threads.subscribe`), the Team view of the app and of the terminal
  interface shows them as above, and a task's discussion lists the runs that acted for it, each a link that opens
  that run's thread on its agent's page.
- **v1** Every agent has a look: an outline and a colour. The chief starts as a plain circle. An agent created by
  the chief or a lead takes its creator's colour and a different outline. The builder changes any look, the chief's
  included, from the agent's page in the Team tab. The chief's face appears only where it says who acted or whose
  page it is, never on the first screen or in the chat.
- **v1** An agent's page shows its notes and its skills, read from the files. The builder can write a skill.
- **v1 (owner, 2026-11-30; PRD-112)** An agent's memory is shown in two separate sections, long-term memory (its
  notes) and its scratchpad (its short-term entries, each with when it was written, when it expires and the log
  event that wrote it), by the desktop app, the terminal and the builder's MCP server alike. Under each section is
  its history from the log, newest first (the newest 2000 events; a note says when older ones are left out): a
  promotion is in the history of both tiers, since it leaves the scratchpad and arrives as a note, and a prune is in
  the scratchpad's. In the app they are two sections of the agent's page, folded until opened; in the terminal, the
  agent's memory view (`m`); over MCP, the `memory` tool.
- **v1 (owner, 2026-11-17)** The history of the team: every change after the chief was created, newest first,
  with when it was made, by whom (the chief forming the team, the chief by the project's setting, the builder's
  approval or the builder's revert), in which round, what it did, what prompted it and the signals behind it in
  words. Each change the team has not moved on from has Revert, which puts the team back as the change found
  it; one that cannot be reverted says why. In the app it is the Team tab's History; in the terminal interface,
  under the Team tab's tree.
- **v1** The Team tab can list drivers instead of agents: every live and warm driver in the project, with its
  agent, harness, model, effort, machine, state, how full its context is, and what it has cost.
- **v1** There is one chat per project, with the chief. The builder does not message leads or workers. A request
  for one of them goes to the chief, which passes it on. Opening an agent in the Team tab is for watching only.
- **later** Richer per-agent views: a live browser view for an agent driving a browser, an editor view with the
  file and line being changed.

### Waiting and scheduled jobs

- **v1** **decided (owner, 2026-12-01)** An agent waits on its inbox: `wait` names nothing, and anything that
  reaches the inbox ends the wait and wakes it, whether a worker's report on any of its tasks, a reply or a new
  message from the builder, a comment, a decision on a held action, the end of a merge or a job it scheduled.
  Every client shows a wait as "Waiting on inbox", with its deadline. A waiting agent spends nothing.
- **v1 (builder, 2026-11-28)** On Claude Code and Codex an agent keeps its session while it waits: what reaches
  it answers its `wait` inside the same turn, with no new turn, start pack or branch update. A comment from the
  agent's supervisor or the builder reaches it on its next tool result while it works, as a steer. A stop ends
  the running turn. **proposed** A wait that has heard nothing for four minutes says so and is called again;
  after half an hour of nothing the turn ends and the next item starts a new one as before. The stop is the
  supervisor's comment with `stop`, which only the supervisor may set, or the builder's Stop turn
  (`agents.interrupt_turn`), and the comment starts the next turn. An agent that handed its task on can wait in
  it for the report.
- **v1** **decided (owner, 2026-11-28; reworded with the inbox wait, 2026-12-01)** A `wait` while something
  already waits in the inbox is over at once: there is nothing to wait for, and what is there comes to the agent
  straight away. The turn has waited, so it never counts as one without progress.
- **v1** Agents schedule jobs: wake themselves or an agent below them at a time or on a repeat, or delegate a
  task on a repeat ("run the smoke tests every morning"). The builder asks the chief for one.
- **v1** Jobs scheduled and fired show in the Log. The builder asks the chief to cancel one. The cancel button
  went with the table removed from the agent's view, and has no home yet.

### Specs

- **v1** First-class specification documents (`SpecDocument`, `0..*` per project) and specifications
  (`Specification`, `0..*` per document). Each specification has a free-form `category`, an optional `subcategory`
  (up-to-2-tier taxonomy), an explicit `order` for reordering, a revision number, a status of Draft, Approved or Withdrawn,
  and its own comment thread (`Target::Spec`). The builder and chief can create documents and revise specifications. The chief can also reorder or delete them. Other workers list, read, and comment on them (using `@mentions` when
  needed). Whole-document BRD, PRD and ADD writes update the same records: a code identifies the existing item,
  curated titles and descriptions stay, and a rewrite cannot revive a deleted specification. Item approval and
  subcategory stay unless the chief changes them individually; an explicit Markdown heading changes category.
  Each specification needs a title. For a Markdown item, the words after its optional code supply the title.
  The Specs tab and builder MCP show the code and title. When a curated title differs from the document
  summary, the Specs tab shows both and keeps the links in the summary active.
  An individual specification write owns its full body, including acceptance criteria. A later document
  summary cannot replace it. Markdown continues to update bodies generated from that document.
- **v1** Specs say what the project is and must do. Tasks carry open work, build status, landing dates and
  verification notes, including Evidence paragraphs and operational login-mount notes. `write_spec` and
  `upsert_spec` warn on such notes, including whole build-state sections, while still accepting the write.
  Design marks such as **decided**, **proposed** and the date of an owner's design decision do not warn.
  A whole-document rewrite drops a generated spec item it leaves out, unless someone wrote it individually, it has a thread,
  or a task links it; the chief removes such an item with `delete_spec`.
- **v1** A task names the specs it serves by their id or their code (for example `PRD-105`), and the Tasks tab shows
  those specs in the task's row. A manager that handed a task on whole can relink it once the work below is accepted.
- **v1** Specs always describe the project itself (its business goals, product capabilities and architecture),
  never a single task or the act of importing or setting up the project. When importing an existing folder, the
  chief inspects the repository and writes project-level specs from what the software does and aims to do,
  without opening a setup task unless the builder asked for immediate work.
- **v1** The builder can comment directly on individual specifications (and legacy spec line items) by clicking the
  spec items inline inside the document rather than in separate lists underneath. Spec items with comments unread
  by the builder show an inline green dot on their bullet or item marker. Opening a spec item shows its thread and
  any active tasks linked to it, each clickable to open that task's detail. A spec comment routes to the chief
  (plus any `@mentioned` workers) and wakes it to revise the spec or update the roadmap and reply in that spec's
  thread.
- **later** The builder edits a spec directly and agents pick up the change.

### Tasks

- **v1** Tasks form a tree tied to the specs. **Decided (owner, 2026-11-14 and 2026-11-17).** In the owner's
  words: "high-level epic size task like new product surfaces consisting of multiple story/flow size tasks",
  and "I want tasks to represent meaningful work that is either directly related to a spec or is a subtask or
  descendant of a task that is related to specs". Tasks track work, and any task at any level (epic, story or
  subtask) can link to one or more specific line items or sections across the BRD, PRD and ADD. A task at the top
  of the tree is an epic and must link to at least one spec line item or section. Under an epic are stories, a
  flow or a surface each, and under a story the tasks its lead gives workers. Only the top two levels have names;
  the tree is as deep as the work. A task that names no spec and has no parent is refused, with words that say
  what to do. Tasks from before the tree (2026-11-17) stay as they were, at the top, naming no spec.
- **v1** Small steps of an agent's own work are progress on its task, not tasks. A short answer to the builder
  opens no task: the chief decides, for each message, whether it is answered in the chat, joins work under
  way, or opens new work, and only new work makes a task (the owner: "it shouldnt be one task per user
  message", "dont pollute task space").
- **v1, decided (owner, 2026-11-28; the coordinator's default of 2026-11-17)** No message of the builder's is
  dropped. A chief that ends its turn without answering it or taking it up as work is woken again with a
  reminder, as many times as a stalled task is nudged; then the chat tells the builder that the chief ended its
  turns without answering, so they can ask again or read the Log. That notice is all: the daemon never opens the
  request as a task. A message that asks nothing, one that says "No reply needed", never counts as unanswered.
- **v1** The builder communicates with the team in four modes: comments directly on spec items (routed to the
  chief), comments on work items (epics, stories or tasks, routed to the owner), comments on evidence (which
  share the thread with their task), and the project chat with the chief. Every task has a thread holding its
  comments (from the builder and from agents), the recordings agents made of its work, and the reports on it, in
  order. A non-evidence file has a thread of comments too. A comment wakes the agent that owns what it is on; the
  agent acts on it and answers in the same thread. The owner calls these steering comments.
- **v1** Status rolls up the tree: a branch is in progress while anything in it is, planned while nothing is
  and something is a new idea, and done once all of it is. A task whose failed report was accepted is
  finished but not done: the roll-up counts it as failed ("2 of 6 done, 1 failed").
- **v1** Statuses, in order: Open, Pending, In progress, In review, Done, Cancelled. **Decided by the owner,
  2026-12-01:** tasks behave like issues and statuses only move forward. Open is created and not assigned;
  Pending is refined, sized and assigned, and its worker has not started; In progress is started by the worker;
  In review is the worker's merge request; Done is merged into main by the reviewer; Cancelled is closed with a
  reason (declined, duplicate of T-x, superseded, rejected at review) from any status. In review shows its
  review state beside it, as a pull request does: "In review · review requested", "· changes requested", "·
  check failed", "· conflict", "· needs rebase", "· approved". Review rounds never send the task back to In
  progress. Whether anyone is on a task is shown apart from its status, as "waiting" on work whose worker has
  the turn and is not on it now; the status "Assigned, waiting" is gone. The tab also says Stopped for work in
  progress that a stop of the builder's holds, "Failed, in review" for a report that the work could not be
  done, and Failed once such a report is accepted. Every interface, the agents' task tools and the builder's
  MCP `tasks` show the same status and filter by it. `ARCHITECTURE.md`, "Task", has the rules, who is woken by
  what, the scheduler and liveness.
- **v1** The Tasks tab is a living roadmap. **Decided (owner, 2026-11-17).** In the owner's words: "old /
  fully completed tasks are out of sight while currently-working and next-planning status tasks are visible,
  collapsable, and drillable (to see the thread/leave comments)". The tab draws the tree with Task, Workers (face
  icons of workers working on each task) and Status columns, and opens on what is in progress and what is planned.
  Finished work is an ordinary status filter: the tab opens with the statuses not yet finished chosen, a
  finished task with a follow-up open under it stays in sight with it, and clearing the filter shows finished tasks
  in place in the tree. Task rows do not have Stop buttons. Any branch collapses and opens, and a collapsed one
  keeps its roll-up and says when something under it needs the builder. Clicking a task opens its detail view
  covering the entire panel: what it asks, clickable links to its related specs (jumping straight to the Specs tab),
  its comments with inline attached evidence, recordings and reports in order, and a box to leave a comment. The
  terminal interface shows the same with keys. How each status shows, and the rest of the how, is in
  `ARCHITECTURE.md`, "The roadmap", and is **decided (owner, 2026-11-28)** as built in R6b.
- **v1** The Tasks tab filters, searches and changes form. **Decided (owner, 2026-12-01).** In the owner's words:
  "clicking on any table header opens a filter popover (column-specific, minimal design, icon buttons, modern
  dropdowns) ... once applied, the filter icon appears on the column in a pill that shows filter icon alongside an x
  to clear", with "a sticky header row above the tasks table ... a search button (left) ... and then a form factor
  dropdown (right) which is initially 'table' but lets you switch to 'timeline' or 'chart'". There is no filter
  button. Clicking a column header opens that column's filters: Status (the statuses with their colours), Workers
  (assignees by role, each with its face), and under Task the level, priority, size, the task work is under, the
  spec it serves and how recently it was opened. A set filter shows on its header as a pill with an x that clears
  it, and several columns filter at once; a task kept only for what is under it shows dimmed. The row above the view
  stays put while the list scrolls: the search button opens a field that filters as it is typed over titles,
  descriptions and comments (Escape clears it), and the dropdown switches between Table, Timeline and Chart, kept per
  project while the app runs. In Timeline and Chart the table's header is left out; a filter icon lists every field
  and opens one's filter, the same as in Table, and the set filters show as pills in the row. The timeline has a lane
  per worker that folds, its tasks grouped under the tasks they are under, each a bar from when its work started to
  when it finished, and the work not started after now in the order it will run, urgent first; it scrolls sideways.
  The chart stacks the tasks the filter passes by the status each had at the end of each bar, over 24 hours, 7 days,
  30 days or the project's whole life, the bar's length following the range. The agents' `search_tasks` and the
  builder's MCP `tasks` take the same filter (owner: "give task filter and free-form search functionality to agents
  in both MCPs"), and MCP `tasks_over_time` reads the chart's numbers.
- **v1** The chief and leads raise tasks with `raise_task`. The builder can also create tasks directly over MCP or ask the chief through project chat. Workers do not raise tasks either: their own steps go to
  `update_task`, and bugs or follow-ups they discover go to their lead via `message`, `comment` or their `report`.
- **v1** Use `search_tasks` with `status: ["open"]` to find a planned task's roadmap number and id, and
  `search_tasks` again to check for a duplicate before raising one: it filters by words (in the title,
  description and comments), status, assignees, parent, any task above, spec, priorities, sizes, levels and when a
  task was opened, across every state, as the Tasks tab does. `read_task` reads one task in full by id or number. The chief can
  call `cancel_task` anywhere, a task's reviewer on its own tasks, and other managers in a branch they hold or
  where they hand out the task. A cancel takes the Open and Pending tasks under it, with a reason that stays in
  the Log and task details; a duplicate names its survivor ("duplicate of T-270"). Numbers keep their original
  opening order, including cancelled tasks. A cancelled task stays in the roadmap as Cancelled, with any
  assignee, report and evidence it had, folded away with finished work.
- **v1** A task may carry a **size** from 1 to 5 (PRD-115, owner request): an estimate of the amount of work, how
  uncertain it is, the back-and-forth it will need and what it depends on. 1 is very simple (a contained change
  with one obvious way to do it), 2 simple, 3 medium, 4 complex and 5 very complex, which is split into stories
  before work starts; the five lines are written once, in `x100_core::size`, and the tool descriptions and the
  chief's and leads' instructions quote them. Whoever raises or delegates a task sets its size (`raise_task` and
  `delegate` take an optional `size`), and only its delegator, or the builder, changes it later: an agent with
  `set_task_size`, the builder with the `tasks.set_size` call or MCP's `set_task_size`, each with a reason. A
  change by anyone else is refused, and so is a number outside 1 to 5. Each set and change is an entry in the
  task's timeline with who made it and why. The size shows next to the priority in the task lists of agents' start
  packs, in MCP `tasks` and `task`, and in `read_task` and `search_tasks`; the desktop and terminal badge ("S3") is
  built on the same record. Size is stored with what happened to the task (turns, send-backs, time to Done) so
  routing and staffing can learn from it later; nothing reads it to decide anything yet.
- **v1** The builder sees the project's **tasks over time** (PRD-119, owner request, 2026-12-01): for each day or
  hour, in UTC, how many tasks were opened, done and discarded, how many reflections closed, and how many tasks
  were open at its end, with totals and the count open as the range starts. **Done** counts a task once, at the
  first merge that finishes it: a task reopened by a Send back and merged again is not counted twice, and the
  merge of work a lead handed on inside its task is not the task done. **Reflections** close with nothing to
  merge, so they are counted apart and never in done; they count as opened. **Discarded** counts each discard that
  ends a task, a planned or queued one discarded or a report discarded at review. A
  discarded task stays discarded: only a done one is reopened, and a reopened task is open again. The range is widened to whole buckets and is, by default, the project's whole life in days.
  Nothing new is stored: the series is read from the task events already in the log. The same answer, the
  daemon's `tasks.throughput`, is in the CLI (`x100 tasks throughput --bucket day|hour --from 2026-12-01 --to
  2026-12-03`, records or `--json`; `--to` covers the day or hour it names) and the builder's MCP (`task_throughput`,
  a table). Both take the Tasks view's filters (`--under T-004`, `--assignee`, `--status`, `--level` and the
  rest), read at each bucket's end as the chart reads them. The desktop Tasks view's chart counts the tasks in each status instead (`tasks.series`, MCP
  `tasks_over_time`); throughput itself is not charted.
- **v1** Finished work comes with evidence. **Decided (owner, 2026-11-14).** Evidence items link directly to their
  task and optionally to the comment that posted them. A worker can post a comment with attached evidence and
  `request_review: true` (or attach evidence directly to `report`) in one atomic call so the task owner receives a
  single notification carrying both the comment description and the evidence. When a worker reports a new app or a
  feature for one as done, x100 has a short recording of it working on the builder's machine, made with a headless
  browser, and keeps it with the task. A report on work that changed what a person sees is refused until it has
  one, unless the agent says why it cannot be recorded. The chief or the lead that reviews the report is told which
  recording it has, or why there is none, and the chief's report on the builder's task carries the same.
  Recording needs Google Chrome or Chromium on the builder's machine; without one the agent is told what to
  install and reports why there is no recording.
- **v1 (owner, 2026-12-02)** A reviewer sees the work, and the work shows it covers the ask. **Decided by the
  owner:** "Let reviewers see the work: makes sense, we must fix this urgently." A file converter once passed two
  reviews while turning non-Latin text into "?" and dropping images and tables: its lead could not find the
  worker's branch from its sandbox and accepted on the worker's word, and the chief re-ran the worker's own
  happy-path tests.
  - The report on a task reaches its reviewer with its merge request: the branch, the reported commit, the
    commit it shares with main, and up to 12 files with their lines added and deleted, the rest counted. The
    reviewer reads the whole diff, a page at a time, or any file at that commit with `read_merge_request`, for a
    task it delegated or one under it. Its sandbox's git reads the same commit by its id (`git show`, `git diff`,
    and `git archive` into its scratch to run it); another agent's branch is not shown there by name.
  - A completed report carries its coverage: each requirement of the ask as the worker breaks it down, and every
    spec section or line item the task links, each met or not, how it was checked, and what shows it (an
    evidence item, or a command and its result). A report that leaves out a linked spec item is refused, naming
    it; one with an item not met goes, and the reviewer sees what is not met first. The builder's `task` shows the
    same. "The worker should check its own work and record one or more pieces of evidence that indicate all areas
    of the request are covered."
  - Reviewers are told to read the merge request before they accept, check the coverage against the ask and the
    spec themselves, send back any required item not met, missing or without evidence, try a hard case
    themselves when the work is risky, and refuse a diff that deletes work outside the task's scope. Work a
    reviewer cannot see is an x100 blocker for the builder, never a reason to accept. Nothing refuses an accept
    made without a read: the owner said not to overanchor on it.
  - Leads are told to keep the builder's wait short (2026-12-03, the efficiency loop, agreed with a second model
    family): start an independent evaluator at the same time as the build, preparing its own inputs and checks
    while the build runs; build with at most two workers at first, along clean boundaries, one owning the shared
    parts; collect findings into one repair batch per worker and verify the integrated result once, reopening only
    for a failure of the ask, lost data or a serious regression. Workers run focused checks while working, the full
    suite once before reporting, and bound every whole test command.
  - Whoever writes a task's ask or a spec requirement (the chief, and leads) is told to name the inputs that make
    it hard: for text, non-Latin scripts, emoji and right-to-left; for documents, embedded images, tables, links
    and nested structure; empty, very large and corrupt inputs; whatever else fits. "Instruct agents that create
    tasks (chief and maybe leads in the future) to consider and specify edge cases."
- **v1 (owner, 2026-11-17)** Review before merge. The builder can see what a task changed before it reaches the
  project's main branch: the diff, the checks that ran with their output, and the evidence. A comment on a line
  of the diff goes back to the worker that wrote the line, which answers it. Approve lands the merge exactly as
  it was reviewed; Send back, with a note, sends the work back down to whoever wrote the lines commented on, and
  it comes up again as a new merge to review. A merge waiting for review opens from its task's thread and from
  the list of what needs the builder.
  - **decided (owner, 2026-11-28; R7)** The review shows a page of the diff at a time; a binary file, a
    generated one (a lockfile, a minified bundle, or one `.gitattributes` marks generated) and one with more than
    2,000 changed lines are named with their counts, not shown. The writer of a line is found from the branches'
    history, through every merge of the tasks below, so a line written before a Send back still reaches its
    writer; where that cannot say, the comment goes to the task's owner, which passes it on. A removed line can be
    commented on too, and the comment goes to the agent whose task removed it.
  - **decided (owner, 2026-11-28; R7 round 2)** The chat's card for the chief's report says where its work
    stands: reported and waiting for the builder's review, waiting for its check, its check could not run,
    landing, sent back, and Done only once its work is on main. **Decided by the owner, 2026-12-01:** every
    task's work lands on main as its delegator accepts it, so a merge to review is one task's landing.
  - **decided (owner, 2026-11-28; R7 round 3)** An approval is of the change the builder read. If main
    moves while a merge waits, by a hand commit or another merge landing first, the approved merge is made again
    on it: when it carries the same change, the lines it brings and the three around each unchanged wherever they
    now sit, it lands on the approval given, and its task's thread says main had moved and by how many commits;
    when it carries another change, it lands nothing and waits for review again, in the list, the review and the
    chat's card ("waits for your review again: main moved"), with its new diff.
  - **decided (owner, 2026-11-28; R7 round 4)** A line longer than the pane wraps under itself, in the
    app and the terminal interface, so its end can be read and any of its rows comments on it. A line past twelve
    rows, such as a minified bundle nobody marked generated, shows those twelve and a row that shows the rest.
- **v1** The builder's first task is titled in the builder's own words, shortened to fit.
- **later** Board view, and linking tasks to a map of the product's parts.

### Evidence (folded from Files)

- **v1** Files and evidence are folded into task threads rather than shown in a separate Files tab. Recordings play
  inline as looping GIF cards inside their task thread (with their first frame decoded and shown immediately while
  remaining frames decode, **decided**, owner, 2026-11-17, as part of R6b), and commenting on evidence shares the
  task's thread.
- **later** Automatic retention for old recordings (7, 30 or 90 days).

### Budget

- **v1** A budget is a total for one project, not a monthly fee: the most the chief may spend on models for the
  whole project. A new project starts at $100.
- **v1** Shows spend against the project budget, spend per agent, and tokens used.
- **v1** Nothing new starts once the project budget is reached, and the chief tells the builder.
- **v1** Every lead has a budget of its own, taken out of the project's total. The chief sets it, and the builder
  can set or change it directly. A lead's workers spend from that lead's budget. The tab shows each lead's
  spend against its own budget.
- **v1** A lead that reaches its budget stops starting work and tells the chief.
- **v1** **Decided (owner, 2026-11-17).** Capacity, beside the money: each login's usage windows (a subscription's
  five-hour and weekly ones) with how full each is and when it resets, the work queued because a window or the
  machine is short, with why and when it is expected to start, and the machine's free memory and disk against the
  floors below which no new agent starts. Also in the terminal interface.
- **v1** **Decided (owner, 2026-11-17).** x100 slows before a window is spent: past 90% no new worker starts, past
  97% the chief and the leads wait too, and work already begun runs to the end of the window. A turn that stops on
  a limit anyway moves its work to another allowed harness, or queues it until the time the limit names; nothing
  is retried in a loop. A limit that comes back on the same model before the reset it named counts toward the
  three driver failures that hold an agent for a while. **v1 (T-226)** The builder can release a window x100
  held wrongly with `x100 release-window` or the MCP tool `release_window`. The window then reads as unknown
  until its harness reports it again. When the window resets, queued work starts in order: work in flight, the chief, the leads,
  then workers, urgent before normal before later as the delegator marked them. The thresholds are settings.
- **v1 (owner, 2026-11-17)** A project with an objective shows it here: which way is better, the current
  round's spend against the round's budget, the curve of the best score so far against money spent, and a
  table of rounds, newest first, with how each ended, its score or why it has none, the best so far, what it
  spent, what the project had spent at its score, how long the eval took and what the eval printed for agents.
  The round's meter says when it is stopped at its budget or until its score is in. A project with no
  objective shows the tab as before.
- **later** An estimate of what per-task model choice saved against running everything at maximum effort. The
  website's figure for this is invented.

### Log

- **v1** Every action by every agent, newest first: who, when, what. Includes driver choices and handoffs, jobs
  scheduled and fired, workers started, files added or removed, deploys, settings the builder changed, and the
  rating of the builder's first message with the chief's model and effort it chose.
- **v1** Each line about a network request names its method, its path and its host, such as "POST
  /o/r.git/git-upload-pack to github.com". Nothing of the request's query is shown or kept, so a token in a
  link never reaches the record.
- **v1** A successful low-risk action shows as one outcome line with the rating and the rule or reason
  that applied. A task comment shows its text and task number on that line. Medium and High ratings, and
  anything held, approved, denied or failed, keep their important rows. Repeated routine actions by one
  agent show a count across pages and follow-up appends. Egress reads to the same host with the same rating
  and rule count together within 30 seconds of the first read, including reads separated by successful writes.
  Each write keeps its own line. The raw audit
  view shows every event in the record.
- **v1** A network request that the rules let through at low risk is one event in the record, with how it
  ended. Every other action is recorded step by step: proposed, rated, allowed or held, decided, and carried out
  or failed.

The Log opens on Compact outcomes in the app, terminal and builder MCP. Show housekeeping adds
only warm-period scheduling and cancellation, checkpoints, context reports, turn charges and branch
refreshes. Audit shows every raw row. User jobs, driver transitions, failures, notices and
decision-model charges remain in Compact. The terminal Log uses `h` for housekeeping and `a` for
audit; `x100 log --housekeeping` and `--raw` select the same views.

### Preview

- **v1** An agent that starts a server for the builder makes it reachable on the builder's machine, at an address
  on 127.0.0.1 that nothing beyond the machine can reach, and records the command and port as the project's
  preview launcher. When the server stops (for example after a daemon restart), opening the Preview tab starts it
  again on the project's main branch automatically, and the toolbar offers Restart.
- **v1 (owner, 2026-11-14)** The development build shows inside the Preview tab, and the builder can click,
  type and scroll in it. Above it are Back, Reload, Restart (when a preview command is known), the page's address
  and "Open in your browser". Another tab or another project hides it. This needs the preview helper, which uses
  WebView2 on Windows and WebKitGTK on Linux (X11). Without the helper, or on a system it does not run on yet,
  the tab is a link that opens the build in the builder's own browser and says why. **decided (owner, 2026-11-28)**
  On Linux the Preview tab stays a link unless the builder installs `libwebkit2gtk-4.1-dev` (it needs `sudo`),
  which the helper is built against.
- **v1** With no server or recorded preview command, a static build in the project's folder (`index.html` at its
  root, or in `dist`, `build` or `out`) is offered, and opens in the tab.
- **later** A view of the running app the project is building, with two selectors: which app (a project may
  hold several, for example a website and a dashboard) and which version (In development, Staging,
  Production). Versions not deployed yet are disabled.

### Infra

- **v1** Hidden from the tab bar when the project has no Homebox link or non-local environments. When linked or
  provisioned, shows the project's remote environments and deployment state.
- **later** A live map of the infrastructure the project uses: providers as regions, services as tiles,
  connections between them, and a live metric per service. The website shows Cloudflare, Neon, AWS and Stripe
  as an example. Agents do the provisioning through the builder's own cloud accounts.

### Settings (per project)

- **v1** All toggle switches across Settings use monochrome white when turned on.
- **v1 (owner, 2026-11-28)** The foot of Settings, in the app and in the terminal interface, names x100's version
  and build in the same words, such as "x100 0.1.0-dev · build e313f776cd85". The version is set once for the
  whole workspace in the root `Cargo.toml`, and is 0.1.0-dev until the first release. The build is the id a client
  and a daemon compare before they talk, so two builds of one version are told apart.
- **v1** Project name (Intent is no longer shown in Settings), Archive project, and Delete project. Archiving hides
  the project under the sidebar's collapsible Archived section with a Restore button. Deleting asks for
  confirmation and lets the builder select the scope of deletion: local x100 state (memories, specs, linked files,
  worktrees, and project-only vault credentials) is removed while the source folder stays; optional checkboxes
  (unchecked by default) clean up remote Homebox infrastructure and delete the remote GitHub repository first.
- **v1** Ask me about: Nothing, High risk only, Medium and up, Every decision.
- **v1** Project budget, in total, and a budget for each lead.
- **v1** Harnesses x100 may use: lists only configured harnesses, one row per harness and account rather than per
  model, with a toggle to allow or turn off each account. An allowed account brings every model its harness
  reports it offers, so no setting names a model. A new project allows every local login x100 finds, and no API
  key until the builder allows it. Turning one off hands the work of any driver using it to another driver. A `+` button connects additional Claude Code, Codex or Antigravity accounts, each with its own
  local login directory or vault API key, so multiple subscriptions or keys can run with seamless handover.
- **v1** Each agent's effort range is the chief's to manage. Settings does not show it, and the builder does
  not set it there.
- **v1** Credentials and vaults: one global vault (shared across projects) and per-project vaults. Add a secret to
  the global vault or a project's vault, limit the hosts it may reach and the commands that may receive it, and
  replace or remove it. Values are never read back; workers inspect available placeholder references (`ref_...`),
  names, vault scope, allowed hosts, and allowed commands via `list_secrets`.
- **v1** Two-tier project settings: operational Tier 1 settings (`name`, `intent`, `preview`, `remote_repo`) can be
  updated by the chief or managers via `update_project_settings`; security, approval, budget, sandbox, and review
  guardrails remain builder-only.
- **v1** Remote repository: a per-project toggle (`remote_repo`, off by default), controllable by the builder in
  Settings and by managers or the chief through `update_project_settings`. Turning it on for the first time creates
  a private GitHub repository through the connected `gh` integration and pushes `main`; turning it off pauses
  synchronisation while keeping the recorded repository, and turning it back on reuses that repository. While on,
  x100 automatically fast-forward pulls `main` on project open and before merges into `main`, and automatically
  pushes `main` after a merge lands. Homebox and other cloud deployments require `remote_repo` to be on; to deploy
  to Homebox, the chief enables `remote_repo`, calls `upsert_homebox` (or `deploy`) to register or update the
  project in Homebox and read back its environments and URLs into the project's `Environment` entities, and then
  deploys.
- **v1** Decision models: a Harnesses-style list of configured decision model providers (Gemini Decision 1, OpenAI's
  Decisions API, or TypeSafe AI's Jev). One or more providers can be added with `+`, toggled on or off
  independently, and configured via a settings cog shown on hover to the left of the toggle (to adjust confidence
  threshold, replace the API key, or remove the provider). The active enabled provider rates the risk of actions no
  rule covers, rates how hard the builder's first message and each new task of the builder's are (see [Drivers
  and handoff](#drivers-and-handoff)), routes cold follow-up turns within a lead's effort range, suppresses wakes on FYI-only worker comments that
  mention no one, auto-retries flaky merge checks once before failing the merge, and backs the `classify_batch`
  tool so agents can classify batches of items in parallel without burning frontier tokens. With none enabled,
  unruled reads go through, unruled writes are held, triage defaults safely (no effort override, comments wake,
  failed checks do not auto-retry), and `classify_batch` returns an error explaining that no decision model is
  connected.
  - **decided (owner, 2026-11-28; R5)** The rating has no switch of its own: it is one call per request rated,
    whose input is cut to 4,000 characters, under a fiftieth of a cent at the listed prices, and disconnecting the
    decision model, or picking a model or an effort in the chat, stops it.
- **v1 (owner, 2026-11-17)** Objective: a command, the directory it runs in, whether higher or lower is
  better, the eval's time limit, a round's budget, optionally a round's time limit, and whether the eval may
  use the network (off by default). The builder sets, changes and clears it; only the builder does, and the
  chief may propose one in the chat. Neither a change nor clearing is taken while a round is being scored.
  The network is an On and Off switch in the app and a yes or no question in the terminal, and the objective's
  line in Settings says whether the eval has it. Turned on, the eval shares this machine's network: it can
  reach the internet, which it needs to install dependencies, and anything listening on this machine, such as
  other servers the builder runs. Settings says so beside the switch. Settings shows the folder for the eval's
  hidden files, which no agent can see, and what the command can rely on: `X100_HIDDEN`, `X100_CHECKOUT` and
  `X100_ROUND`. A refusal from x100 shows beside Set.
- **v1 (owner, 2026-11-17)** Review before merge: which merges wait for the builder (none, or every landing on
  main, which since 2026-12-01 is every task's), and a check command that must pass before a merge, with its directory, its time
  limit and whether it has the network. Only the builder sets either.
  - **decided (owner, 2026-11-28; R7)** Until the builder chooses, which merges wait follows Ask me about
    as it did before: the merge into main at Medium and up, every merge at Every decision. Once chosen, the choice
    alone decides. The check runs on the files the merge would make, in a sandbox of its own with no credentials,
    thirty minutes unless the builder sets another limit. One that fails sends the work back to its assignee, the
    worker itself for a worker's merge, with the end of its output; one that runs past its limit or cannot start
    waits for the builder in the list, with the end of what it printed and Check again.
  - **decided (owner, 2026-11-18)** The check runs before the merge into main, unless the builder chooses "every
    merge" beside the command. **Decided by the owner, 2026-12-01:** every task now lands on main, so the check
    runs before every task's landing, one run of the suite per landing, and the worker whose landing fails it is
    told why.
  - **decided (owner, 2026-11-28; R7 round 2)** A pass on the same files is not run again. A project's landings
    are checked one after another, and two checks run at a time on the machine; a check that holds a landing
    says since when on its task.
  - **proposed (R12, for the owner to confirm)** The whole of what a check printed, up to 64 MiB, is one of the
    project's files, named under the check in Review and opened in Files, since its end alone can lose the name of
    a test that failed early.
- **proposed (2026-12-01)** After a merge into main: a command x100 runs once its merges into main have
  stopped for a while (five minutes unless the builder sets another), such as a fresh local build, a preview or
  a deploy. Only the builder sets it, and only the builder can run it by hand; no agent can set, change or start
  it. It runs in a sandbox of its own on a copy of main, as the check does, unless the builder chooses to run it
  on this machine as themselves, outside every sandbox, which every interface asks about first. One runs at a
  time; merges that land while it runs, or close together, are covered by one run of the newest main. A run on
  this machine goes on if the daemon stops, as an install script that replaces the daemon needs, and the next
  daemon records its end. It is stopped with everything it started after an hour unless the builder sets
  another limit. Each start and end is a line in the Log; one that does not pass waits for the builder, with
  the end of what it printed and Run it again, until one passes. The command is given `X100_COMMIT`, the main it
  runs for. Architecture: [After a merge into main](ARCHITECTURE.md#after-a-merge-into-main).
- **v1 (owner, 2026-11-17, R12)** The project's sandboxes: host paths every sandbox of the project shows
  read-only, such as a toolchain and its package cache, the variables every command there is given, such as
  where that toolchain is, and how much disk each agent's build may take. Only the builder sets them.
  - **proposed (R12)** A path that is, holds or sits inside a place credentials are kept (`~/.cargo` whole, for
    cargo's registry token, `~/.git-credentials`, `~/.ssh`, `~/.config/gh`, a harness's login, x100's own data),
    or the project's own folder, is refused; so is a variable x100 sets itself or one whose name says it holds
    a secret. The paths and variables reach every agent's sandbox, the check command's and the objective's, and
    take effect at an agent's next turn. With a build room set, a driver of the project starts only while the
    disk has the daemon's floor free and the build room again for it and for each of the project's live drivers;
    a check waits for the floor and one build room. Settings has a part of its own for these in the app and
    three rows in the terminal interface.
  - **proposed (R12)** Once an agent's work has merged and it holds no other task, the files git ignores in its
    worktree, its build output above all, are removed. Its branch keeps the work.
  - **proposed (2026-12-02)** Every sandbox comes with a current Node and a browser to test pages with, so no
    agent spends its first minutes installing them. The Node is the newest long-term one on the builder's
    machine; a Node install the builder lists in "Also shown to every sandbox" is used instead. The browser is
    Chromium as Playwright drives it, with the Playwright package of the matching version, which x100 installs
    once on the builder's machine. Both are read-only and first on the path; `npx playwright test` and
    `require('playwright')` work in any project with no download. Each agent's start pack says they are there and
    which Playwright version to name in a `package.json`.
  - **proposed (2026-12-02)** x100's own commits of an agent's work never take dependency folders or build
    output (`node_modules`, `target`, `.venv`, `dist` and the like), whether or not the project has a
    `.gitignore`. An agent that means to commit one does so itself.
- **v1 (owner, 2026-11-20, R16)** The paths given to the agents: each with how it was given (named with `@` in a
  message, or asked for by an agent and approved), whether it is read-only, and when, and Take back. Taken back, it
  is gone from every sandbox of the project at once: a turn under way ends and the agent goes on without it. A
  grant and a revoke are each in the Log.
- **v1 (owner, 2026-11-17)** When the chief reflects by itself: at the end of each round, when the score
  stalls, after the builder's task is accepted, and on a schedule the builder sets. Each is on or off.
- **v1 (owner, 2026-11-17)** The chief reshapes the team: on or off, off for a new project. On, the team changes
  the chief's reflections call for are applied without the builder's approval. Only the builder sets it.
  - **decided (owner, 2026-11-28; R2)** A new project has the first three on and no schedule. The
    schedule is every 6 hours, daily, or off, the choices this document listed before R2. A project stored
    before R2 has all four off, which is what it meant then.

### Settings for every project

- **v1 (owner, 2026-11-20)** The daemon's own settings, those that hold for every project, can be read and changed
  in the app and in the terminal interface, in a place of their own apart from any project's Settings tab, so the
  builder never takes one for the other. The owner asked for it after the stall timeout could be set only through
  the protocol.
  - **decided (owner, 2026-11-22)** In the app, "Settings for every project" at the foot of the sidebar opens a
    modal over the window with a side panel of categories and live search, using the same compact field components
    as a project's Settings tab (single-line rows, values floating on the right, plain buttons, dropdown selects,
    toggle switches, file/folder pickers instead of naked path text inputs, and `(?)` tooltip icons instead of
    inline subtext). Setting changes save automatically in real time (on blur, Enter, or after a short debounce
    for text fields; immediately on selection for dropdowns, toggles, and file/folder pickers) with no "Set"
    button beside field values. In the terminal interface, Ctrl-G opens it from anywhere but a question being
    answered, the first message's box included, and Esc goes back to where the builder was.
  - **proposed** It shows every setting `daemon.set_setting` takes, under Agents and drivers, Usage windows, The
    machine's room, Scheduling, Sandbox, Decision model and The desktop app. Each has a label, a sentence on what
    it does, its value as the daemon holds it, and its default.
  - **proposed** A length of time is written as `10m`, `2h` or `90s`, a bare number being minutes; a size as `50G`
    or `512M`; a share as a whole number from 0 to 100; a folder as an absolute path, several separated by `:`. A
    value that cannot be read is refused beside its field, or under its row in the terminal, and nothing is sent.
    What the daemon refuses shows the same way, in its words. A change takes effect through `daemon.set_setting`,
    and what is then shown is what the daemon holds, so `600s` shows as `10m`. Default, or `d` in the terminal,
    puts a setting back.
  - **proposed** Where new projects' folders are made has no Default: until it is set, it is the daemon's own
    (`~/x100`, or the daemon's `--projects-root`), which no change can name. Once set, it can only be set to
    another folder. Making that possible changes a stored event, which is the owner's to decide.
  - **proposed** Running drivers without a sandbox asks before it turns on, on this page and in a project's
    Sandbox part alike, and turns off without asking.
  - **proposed** Connecting a decision model, Homebox or GitHub takes a key or a sign-in, so each stays a part of a
    project's Settings tab, which the page names and opens. In the app those parts and the Sandbox part are headed
    "for every project", since what they change is the daemon's. The decision model's threshold, running without
    a sandbox and desktop notifications also have a control there or in Needs you; both read and change the one
    setting.
  - **proposed (builder, 2026-11-28, PRD-80)** The builder's MCP server reads them all with `daemon_settings`, in
    the same words, with the decision models connected and whether each is on, and changes one with
    `change_daemon_setting`, by name and typed value or back to its default; a connected decision model is turned
    on or off there too. Each change is the builder's, as from the app. A switch that asks first, such as running
    without a sandbox, is never turned on by one call: the first is refused with the question and a one-time
    code, and only a later call that gives the code back turns it on. Connecting or removing a decision model
    takes its key and stays in the app. No agent tool reads or changes any of them.

### Objective and rounds

**v1 (owner, 2026-11-17)** A project may have an objective, so that x100 can hill-climb on a number: the score
of a hidden acceptance suite, a speed-up, an accuracy on held-out data. `docs/BENCHMARK.md` says why.

- Work goes in rounds. A round ends when the chief reports the builder's task (and its work is merged into the
  project's main branch), when the round has spent its budget, or when its time runs out.
- At a round's end x100 runs the objective's command on a copy of main, in a sandbox of its own that no agent
  can reach, and records the score with the money spent so far. Then the next round opens, and the chief is
  told the score, the best so far and what the eval printed for agents.
- The command is contained like an agent: it cannot read the builder's home, write outside its own copy of
  main, or reach the network unless the builder turns the network on for the objective.
- No new turn starts between a round's end and its score, and none once a round has spent its budget. Turns
  already running finish and are paid for by that round.
- Agents never see the command or the eval's hidden files. They get the score and the lines the command marks
  for them.
- A failed, slow or silent eval records why and does not change the best score.
- A project with no objective works exactly as one did before objectives existed.

### The benchmark

**v1 (owner, 2026-11-17)** x100 ships with the runner of its own benchmark, so anyone can repeat the numbers that
say whether its teams climb better than a lone agent or a team that never changes (`docs/BENCHMARK.md`).

- `x100-bench run` runs one arm of a task to its budget: solo (one agent outside x100), a fixed team, or an
  evolving one. `x100-bench report` writes one HTML page with every arm's curve of best score against dollars,
  its area, final score and plateaus broken, the team at each round, and everything the operator did.
- **proposed (R4, 2026-11-18)** The first task is the product build: Shelf, a book-lending app scored by 25
  user flows played in a browser. Runs on the fake harness cost nothing and check the runner; runs on a real
  provider are the pilot, which waits for the owner. **decided (owner, 2026-11-28)** The pilot spends at most $150,
  runs with no decision model connected, and lets a round's reporting turn finish past the round's budget, its cost
  counted in the score.
- **proposed (R4 round 2, 2026-11-19)** A pilot plays a suite the owner holds outside every git checkout:
  `--pilot` refuses the public one. The solo agent never holds the provider's key and reaches only what an x100
  agent may, and the report lists every way it still differs from the x100 arms.
- **v1 (owner, 2026-11-17)** Reflection at each round's end, and when the score has not improved for two rounds,
  by the chief itself (see [Automatic reflection](#automatic-reflection-and-evolution)).
- **v1 (owner, 2026-11-17)** Team changes between rounds by the chief itself, where the builder allows it (see
  [Automatic reflection](#automatic-reflection-and-evolution)).

### Bring your own tools, agents, stack, O/S

- **v1** x100 runs the agent harnesses the builder already has as drivers, on the builder's existing logins,
  subscriptions included. Each such driver runs in a terminal of its own, which the builder sees by opening the
  agent in the Team tab. First targets are Claude Code, Codex and Antigravity. Others, including a custom harness around any
  LLM, plug in through one harness interface.
- **v1** Agents use the builder's own tools and accounts: git hosting, cloud, databases.
- **v1** Runs on the builder's operating system. `ARCHITECTURE.md` says which come first.
- **page only** The fifty-odd logos are illustrative. They are not a list of integrations to build.

### Drivers and handoff

- **v1 (PRD-83)** The builder's model and effort pick in chat stays in force for the chief until the builder
  changes it. Managers can give each task an ordered list of model and effort pairs with `delegate.models`.
  Include an entry for another allowed harness so a task can fail over when the first runs out or fails.
- **v1 (owner, 2026-11-29)** With no list or once it is exhausted, child managers target the delegator's model
  tier. Leaves target Mid under a Top-tier manager and Small under a Mid- or Small-tier manager. The router
  looks across every allowed harness for the cheapest eligible model at the target tier (the newest of those at
  one price), then steps down one tier at a
  time, then steps up to the nearest higher tier that fits. The Log explains the tier and any fallback when a
  driver starts. For difficult architecture, security, concurrency or merge work, managers can
  explicitly choose stronger models. The builder can ask for Opus on all subtasks, or for Opus on manager tasks
  and Sonnet on leaf tasks. Managers apply that instruction with per-task lists and pass it to their managers.
- **v1 (owner, 2026-11-17, asked 2026-11-14)** The chief's model and effort fit what the builder asked for.
  Before the chief's first turn, the decision model rates the builder's first message for difficulty, and the
  chief's model is chosen from those the harnesses the builder allows offer: the mid tier (Sonnet's class) at
  least, the top tier (Opus's or Fable's class) only for hard and very hard work. The rating also sets the chief's
  effort. With no decision model connected, the chief gets the mid tier at its default effort. **decided (owner,
  2026-11-28)** Each new task of the builder's is rated too, not only the first message, and only while the chat's
  picker is on Automatic: a pick decides the chief's model and effort itself.
  - **decided (owner, 2026-11-28; R5)** The scale is easy, medium, hard and very hard: easy is the mid tier at Low,
    medium the mid tier at Medium, hard the top tier at High, very hard the top tier at Max. The chief's effort
    range becomes that one level until the next rating, unless the builder or the chief set the chief's range,
    which stays. A rating that cannot be had (no decision model, an error, a refusal, or no answer within five
    seconds) gives the mid tier and
    leaves the chief's range as it was, Medium to High for a new project. If no allowed harness offers a
    model on the rated tier, the chief runs on the highest tier one does offer, so it always starts. Each harness
    says which tier each of its models is in, so a harness with other model names maps onto the same tiers.
    The Log has the rating and its reason, and the line for the chief's first driver names its model, effort
    and tier and the rating that chose them. The first task, set up from the first message, is that message's
    request and is not rated again; a reflection is never rated, and a task started again is not new.
- **v1** When a driver fails mid-task (it crashes, hangs, or its provider fails), x100 starts a compatible one,
  from another provider if need be, which carries on from where the work stood. The agent, its task, its files
  and its history are unchanged, and the Log says what happened.
- **v1 (T-210, owner, 2026-12-01)** A driver failing never fails the work. The agent whose turn failed is told
  how, in the daemon's own words, and which items it is redoing. A driver that could not start at all (a broken
  worktree, a full disk, a program that would not run) is told to the agent's delegator at once, since the agent
  cannot mend it. After three failures in a row the agent is held, keeps its task, and shows in the list of what
  needs the builder with the last error; it is tried again when something new reaches it, and by itself after a
  wait that starts at the cool-off and doubles up to an hour.
- **v1 (owner, 2026-12-01)** Infrastructure never fails a task. An agent that waits for a driver past its
  deadline (a day past when it was expected to start, by default) keeps its tasks and goes on waiting: it
  starts by itself once capacity returns, and the list of what needs the builder shows it with the reasons
  until then. A worker queued behind a weekly usage limit loses nothing.
- **v1 (T-211, 2026-12-01)** Nothing sits stuck silently. A watchdog looks over each project when something
  could have become stuck and tells the manager who can act, in one inbox item, most urgent first: a report it
  has not reviewed (failed, or with nothing under it still going) after an hour, tasks waiting in a busy
  worker's queue after two hours (with how many, since when and in what order), and an agent waiting for a
  driver an hour past when it was expected to start, or held after its drivers kept failing. A manager is not
  told the same thing again for four hours, but is told at once of anything new. Each of these lengths is a
  daemon setting. A paused project, or one where nothing is stuck, hears nothing.
- **v1 (T-226, 2026-11-30)** A model that refuses a turn's prompt as longer than its context window ("Prompt
  is too long") is not a usage limit or a provider failure.
  - Nothing is held or cooled off.
  - The next driver prefers an allowed model with a larger window. Without one, it gets a shorter prompt: half of
    the start pack's changing part and of the turn's inbox items. So the same model never gets the same prompt
    twice.
  - After three refusals in a row, the agent is held as for any three driver failures; its task stays with it.
  - A turn's inbox items take at most a quarter of the model's window, and never more than 60,000
    characters. What does not fit waits, unhandled, for the agent's next turn, which is told how many wait.
- **v1** x100 keeps every driver's context under half its window. Before an agent's next turn, a driver past
  that share is compacted, or, where its harness cannot compact or compacting leaves it past the share, replaced
  by a new driver that carries on from the progress note. A wait held open in a turn past the share ends the
  turn. The Log shows each of these in one line, with the share the context was at.
- **v1** x100 also hands work to a new driver on purpose: when a task's effort changes, or when the builder turns
  off the driver's harness or model.
- **v1** The builder can replace an agent's driver from the agent's view. The work hands off the same way.

### Control everything from anywhere

- **v1** One machine. The design must not block the items below: the app is a client of a local daemon from day
  one.
- **later** The same project, in step, on more than one device. A message typed on a phone appears on the
  laptop at once.
- **later** Run drivers on any machine the builder has access to: a build server, a cloud GPU, another desktop,
  a VM. A Machines list shows which drivers run where, and a handoff can move an agent's work from one machine
  to another.

### Stay in the loop, or out of it

- **v1** Classifiers label every action an agent is about to take with a kind and a risk level.
- **v1** A git fetch or clone over HTTPS is a read at low risk from any remote. A git push to any remote is high
  risk, so at "High risk only" it waits for the builder: x100 never pushes an agent's work itself. A code host's
  other writes, such as opening an issue, are medium risk, and a delete there is high.
- **v1** The "Ask me about" setting decides which actions wait for the builder. The rest go through.
- **v1** A waiting action shows what it is, why it was flagged, and Approve and Deny.
- **v1** One list, across every project, shows everything that waits for the builder (the owner's decision of
  2026-11-17): held actions, every question the chief asked that the builder has not answered, merges to review,
  budgets reached, agents stuck (an agent nothing allowed can run, a task reported failed that its delegator has
  not reviewed, an agent that has waited too long for a driver, whose work is never given up for it, an agent
  whose drivers kept failing, named with the
  last error and when it is tried again, a chief that
  stopped without answering, a project with a team that was never initialized), a harness that needs the
  builder (no login, its program gone, or a key or login still refused after a quarter of an hour of the
  daemon's tries, which says to sign in again, as `/login` in Claude Code), work the builder stopped, paused
  projects, and a merge whose check could not run. Each says its project, what it
  concerns and since when, and carries what the builder can do: Approve or Deny, Review, Send back, Check again,
  Answer, Raise the budget, Look at the agent, Start again, Resume. A harness item has nothing to press: the
  daemon tries a blocked harness again by itself, and the first try that works clears it, so signing in again
  is all the builder does (the owner's decision of 2026-12-02). An item leaves the list when it is handled. Work that clears by itself is not in it, though a harness
  the builder turned off is among its reasons: work queued for a usage window, the machine's room or a cool-off,
  or held by the objective's round; the Budget tab shows it.
- **v1** In the desktop app the list is the sidebar's first row, "Needs you", with how many items wait and how
  many came since the list was last open. The desktop shows a notification for each item added while the app is
  open, except for the project the builder is looking at; a switch at the top of the list turns notifications
  off. The terminal interface shows the count and a mark in its title line, opens the list with Ctrl-W, and has
  `x100 waiting`.
- **v1** The builder pauses and resumes a project, from the pause/resume icon button at the top right of its tab bar
  (P in the terminal interface, `x100 pause` and `x100 resume`). While paused, no turn starts and nothing that
  would start one fires; a turn already running ends by itself. The builder can still read, comment and answer,
  and what is said waits for the resume. Resuming carries on where the project was, with nothing failed or nudged
  for the time it was paused. No reflection starts in a pause: a scheduled one comes once after the resume, and
  what another trigger would have reflected on waits for the next reflection. Reflect now says the project is
  paused.
- **v1** The builder stops a task or agent via the terminal interface (S) or CLI (`x100 stop`); in the desktop app,
  Stop buttons are omitted from the Team and Tasks views. Every driver working under a stopped target ends at
  once, its work stays on its branch and in its worktree, its delegator is told, and it waits until the builder
  starts it again, which the same agents do. Stop everything, at the top of the list, pauses every project and
  ends every driver at once; resuming a project starts it again.
- **v1** **decided (owner, 2026-11-28)** Pause, stop and the list of what needs the builder stand as built in R8: a
  running turn is let end on pause, a stop leaves the work uncommitted in the agent's worktree, and the other
  choices in `ARCHITECTURE.md`'s sections on them.

### Strict security

- **v1** Sandbox isolation. Every agent runs in its own sandbox with its own files, processes and network
  rules. A destructive command affects only the sandbox.
- **v1 (owner, 2026-11-20, R16)** Nothing of the builder's outside the project is shown to an agent unless the
  builder gives it.
  - **proposed (R16, the orchestrator's line)** No path where credentials are kept (`~/.ssh`, `~/.aws`,
    cargo's credentials, a harness's login, and the rest the R12 setting refuses), no folder that holds one, and
    nothing of x100's own data or of the project's own folder can be given, by `@` or by approving a request,
    whatever a link makes it look like. On Approve the daemon looks at the path again, and one that leads
    elsewhere by then is not granted: the request ends failed, naming where it led and where it leads now.
    A folder that holds one is refused naming it, so `~` and `~/.cargo` are refused and `~/.cargo/bin` is given.
- **v1** Auth proxy. Agents hold references to credentials, never the values. The real credential is added to
  the request outside the sandbox. A secret never enters an agent's context, transcript or log.
- **v1** High-risk action detection, as in [Stay in the loop](#stay-in-the-loop-or-out-of-it): flagged, paused,
  and resumed or dropped on the builder's answer.

### Automatic reflection and evolution

- **v1** Each agent's memories and skills are stored in a repository of their own, in a documented format.
- **v1 (owner, 2026-11-30; PRD-112)** Two tiers of memory. Every agent has a short-term **scratchpad** apart from
  its long-term notes. It writes to it as it works, with `scratch_write`, `scratch_update` and `scratch_prune`: a
  key discovery, a gotcha, a map of the files and symbols that matter, a build or test quirk, the context of a
  task. Its next driver starts with the scratchpad in its start pack, in a section of its own after the notes
  (`YOUR SCRATCHPAD`), so a handoff loses none of it. The scratchpad is bounded and rolling: 24 entries of at most
  1000 characters and 8000 characters in all, an entry lasts a week unless set between 1 and 720 hours, and a write
  that does not fit drops the entries untouched longest. The start pack shows at most 2000 characters of it, the
  newest entries first and whole, with a count of those left out. A manager reads a direct report's scratchpad,
  and the chief anyone's, with `read_memories`, which shows the two tiers apart. It can `promote` an entry into a
  long-term note of that agent in one step, naming the note, optionally pruning the entry; the note says which
  agent, which entry and which log event it came from. It can also `scratch_prune` entries that no longer hold.
  Long-term notes otherwise change only through reflection's `propose_change`, and reflection goes through each
  scratchpad: an entry the log bears out that a later task will need is promoted, and one the log shows false is
  pruned.
- **v1** A skill written once can be loaded by any agent in the project.
- **v1** Reflect now. On request, the chief reads the log and the signals of the work since it last reflected,
  across all leads and workers, then compacts memories, improves existing skills, writes new ones, and proposes
  changes to the team. **decided (owner, 2026-11-28; R2)** It runs beside the chief's other work and is
  refused only while another reflection is open. Before R2 it waited until the chief had finished the
  builder's task.
- **v1 (owner, 2026-11-17)** Outcome signals. x100 names what reflection learns from: a report sent back, work
  redone, an action the builder denied, a correction or steering comment from the builder, a score that fell or
  stalled, and cost against the effort stated.
  - **decided (owner, 2026-11-28; R2)** How each is read, from what already happened: work sent back, redone after
    a failed merge; the builder's message after the chief's report as a correction, and one while the chief works
    as a steer; a comment from the builder on a task or a file; a task that cost over twice what is usual at its
    effort. And five more beside the owner's list: work that failed, a report with no evidence, a score that rose,
    a driver taken over after a crash, and work accepted first time. An agent's page and a task's row show them.
- **v1 (owner, 2026-11-17)** Reflection without a button. The chief reflects by itself at each round's end, when
  the score has not improved for two rounds, after the builder's task is accepted, and on the builder's schedule,
  each a setting the builder can turn off.
- **decided (owner, 2026-11-28; R2)** How it reflects by itself: only when something was signalled since it last
  reflected. A reflection never comes before the builder: a message from the builder is answered, or taken up as
  work, while the chief reflects, and a chief that leaves it unanswered is reminded even while it reflects. "The
  builder's task" is the work the chief takes up for the builder, not each story under it, so a question answered
  in a line starts no reflection. Each change it makes says which signals prompted it, and the Log shows why each
  reflection started and what it changed.
  Turning a trigger off stops it starting reflections; one it already started runs until the chief reports it.
  A round's end that is also a stall starts one reflection, about the stall.
- **v1 decided (owner, 2026-11-28; the coordinator's default of 2026-11-18)** A flat score is reflected on every
  second round, not every round. Once the chief has reflected on a stalled score, the next stall reflection waits
  for two more rounds with no improvement, so whatever the reflection changed has two rounds to show; a rise starts
  the count again. A flat round with something else new, such as failed work, still starts a reflection at the
  round's end. The stall is still shown every flat round, with how many rounds the score has been flat. What
  bounds reflection's spend is then the project's budget and the round's, with one reflection at a time and
  none without something new: there is no cap per reflection.
- **v1** Reflection checks its notes against the log. A note the log shows to be wrong is corrected, with the
  events that show it.
- **v1** Trial before commit, a project setting, off by default.
  - Off: reflection commits its changes directly, and the builder can see and revert each one.
  - On: the chief runs a trial first, for example the same tasks given to a lead with a skill and without it,
    compared on checks, cost and time. It commits the change only if the trial supports it, and drops it
    otherwise.
  - Corrections are never put on trial.
- **v1** The chief has a lab for trials: a private environment where it can try skills, memories and ways of
  working against real past tasks from the project. Nothing done in the lab reaches the project's code, files
  or accounts, and lab spend has its own cap inside the project budget.
- **v1** Trials are visible. For each one the builder can see what was proposed, what it was tested on, how
  each side scored, and whether it was committed or dropped. The chief runs trials in the background without
  asking, but never out of sight.
- **later** **decided (owner, 2026-11-28)** Skills are shared across projects, with the builder's approval per
  project: a skill one project wrote reaches another only once the builder approves it for that project. Building
  it is a later task.
- **v1 (owner, 2026-11-17)** The chief applies team changes itself where a project setting allows it, off unless
  the builder turns it on: adding a lead, folding one into another, retiring one, rewriting a charter. Each
  change says which signals prompted it, shows in the history of the team, and can be reverted by the builder.
  With the setting off, the chief proposes them with the evidence from its telemetry, and the builder accepts.
  - **decided (owner, 2026-11-28; R3)** The chief applies a change itself only from a reflection,
    citing only signals that reflection was given, and at most one per reflection. Each change is small: at
    most three changes at once, no more than six leads, and never a team left with no lead. The minimum budget
    for a lead the chief adds (a dollar as built) is not decided here: it goes with the Usage task
    (tsk_01M8HHRC81618E1X90V92GTY25). A new lead's budget must come from money no lead holds and no retired lead
    spent. Anything outside that waits for the builder, as it does with the setting off, and the builder can still
    approve it. The limits on the team apply either way, among them a charter of at most 2,000 characters.
    Only the builder reverts; the chief undoes its own change with a new one. "Ask me about" holds the chief's
    own change only at "Every decision". **decided (owner, 2026-11-28; R3 round 3)** Under the builder's pause
    and stop the chief's changes behave as built: one from a turn running when the pause landed is held for the
    builder, a revert goes through in a pause, and an agent a stop holds is not retired, folded or demoted.
- **later** Trials of team shape: the same work run by two different teams and compared.

### Maximum performance

- **v1** The interface and the backend are both Rust. There is no browser engine in the app's own interface.
- **v1** Measured, published figures for memory and CPU with a stated workload.
- **page only** The comparison with Orca and T3 Code. Its numbers are invented and must be replaced with
  measurements, or the comparison removed, before the page is published.

### Free, forever. Make it yours

- **v1** The source is public on GitHub under an open-source licence.
- **later** Settings for appearance. Anything further is done by forking.

## What the website shows that is not a requirement

The website, x100.dev, has a scripted, interactive demo. Its details illustrate behaviour. The behaviour is
the requirement. These details are not:

- The Fernleaf scenario, its tasks, file names, costs, timings and chief wording.
- File paths such as `agents/tech/memories/`, `shared/skills/` and `ui/theme.rs`, and skill names such as
  `deploy`.
- The worker names Backend, Frontend, QA, Research, Writer, Designer, Copywriter.
- The security examples (`ref_7f3a`, the Stripe and Postgres commands).
- All figures: gauge values, savings, token counts, "212 tests".

## Open questions

Product decisions only the owner can make. Technical decisions are in `ARCHITECTURE.md`. Other documents cite
these by number.

2. **What reflection may change without asking.** Answered by the owner's decision of 2026-11-17: memories and
   skills freely (or after a trial, by "trial before commit"), and team shape only with the builder's agreement
   unless the builder turns on "The chief reshapes the team".

Questions 1 (which roles exist), 3 (sharing skills across projects) and 4 (the category's name) were decided by
the owner on 2026-11-28 and are stated where they apply: [Team](#team), [Automatic reflection and
evolution](#automatic-reflection-and-evolution) and [What x100 is](#what-x100-is).

The builder can enter and edit tasks and specifications directly, including while a project is paused. A new task can begin with just a title. Work assigned to the builder stays with that person until the builder changes it. A completed builder assignment records its evidence on main. The chief sees each edit in its inbox at its next turn.
