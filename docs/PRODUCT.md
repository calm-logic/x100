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

An agentic management environment: a desktop app that runs teams of coding agents as an organisation. You talk
to one agent per project, the chief. The chief plans the work, forms a team of leads, and reports back. Leads run
their own workers. The name is the goal: one builder in effective control of 100 or more agents.

x100 is free and open source.

## Clients

| Client | When |
|---|---|
| Desktop app | MVP |
| Terminal interface (TUI) | MVP |
| Mobile app | V2 |

Every client is a view onto the same daemon, so each shows the same projects, chat and tabs.

## Words

| Word | Meaning |
|---|---|
| Builder | The person using x100. Say "builder", not "developer". |
| Project | One body of work with one chief. Projects are separate from each other. |
| Agent | A member of a project's team: the chief, a lead or a worker. It keeps its role, memories and work while drivers come and go. |
| Chief | The project lead: the single agent a builder talks to in a project. It owns the outcome, curates the tasks and hands them to its leads. Not "CEO". |
| Lead | An agent directly under the chief, named for an area of the work: for example Tech for a web app or another technical project, Marketing, or Data for a data analysis. Every project has at least one once work is handed out. |
| Worker | An agent started by a lead or another worker, never by the chief. Workers do the work. The tree can be any depth. |
| Team | The chief, its leads and all their workers. The chief "forms" or "chooses" a team. It does not "hire". |
| Effort | How much capability a task needs, and a driver gives: Low, Medium, High or Max. |
| Driver | What does an agent's work right now: a harness running one model at one effort level on one machine. When a driver fails, another takes over. |
| Harness | An agent program x100 runs as a driver: Claude Code, Codex, or a custom harness around an LLM. |
| Model | A provider's LLM that a harness runs, for example a Claude model. |
| Machine | A computer or VM that runs drivers. In v1, the builder's own. |
| Handoff | An agent's work moving from one driver to another, mid-task included. The agent and its work carry on. |
| Delegate | Give a task to an agent below you. It reports back to you. |
| Job | Something x100 does at a set time or on a repeat: wake an agent, or delegate a task to it. |
| Skill | A reusable, versioned instruction set an agent can load. |
| Trial | A test the chief runs before changing how the team works: the same tasks done with and without the change, compared. |
| Lab | The chief's private space for running trials. Nothing in it touches the project. |
| Memory | A note an agent keeps between tasks. |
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
4. The chief manages the tasks and never executes them: it plans, routes, delegates and checks, and talks to
   the builder. It hands work only to leads, and forms at least one before it hands out any, named for the
   work's area: Tech for a web app or another technical project, Marketing, Data for a data analysis project,
   and so on. One lead is enough for a small project; more come as the project grows. The chief still answers
   the builder's questions itself, and may read the code, run it and use its own coding harness to look into
   something it has to decide. x100 enforces this: the chief cannot start a worker, and what it writes
   itself is never merged.
5. A lead is not started until there is work for it.
6. Each lead is autonomous inside its budget and effort range, and has its own drivers.
7. Leads never do the work themselves either: they hand it to workers of their own, starting them as needed,
   and what a lead writes itself is never merged. Workers do the work, and may start workers of their own
   for parts that can go on beside theirs.
8. Work reports up: worker to its parent, lead to chief, chief to builder.
9. Leads message each other directly. The chief is not a relay for work between leads.
10. No agent is tied to a driver or a provider. The chief gives each agent a minimum and a maximum effort. Each
    task runs on the cheapest driver the builder allows that meets the effort the task needs. The same lead may
    be driven by Claude Code for one task and Codex for the next. If its driver fails mid-task, another one,
    from any provider, carries on.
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
- **v1** The main panel has tabs, in this order: Team, Specs, Tasks, Files, Budget, Log, Preview, Infra,
  Settings. A tab shows a dot when something in it changed while it was not open.
- **v1** Multiple projects, listed in the sidebar with a live indicator and an agent count. The website's demo
  shows one project only because it is scripted.
- **later** Theming: accent colour, corner radius, sidebar side, density.

### Chat

- **v1** Free-form messages to the chief. The website's canned prompts are a demo device.
- **v1** The chief's messages to the builder are an executive summary: what it did and what it needs, with more
  only when asked or when the builder would clearly need it. This governs its messages to the builder only,
  never its own work or its driver's output. The chat shows what the chief sends the builder and its reports,
  not everything its driver writes.
- **v1** The chief can ask the builder a question and wait for the answer without stopping other work.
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

- **v1** Shows the chief with its status, and each lead as a row: name, current task, progress, the driver its
  task is running on (harness, model and effort), and the lead's effort range.
- **v1** Rows update in place. Nothing blinks when unrelated state changes.
- **v1** Clicking an agent opens it. The view shows that agent, a trail back to the chief, and either the agents
  it runs or, if it has none, what it is working in right now.
- **v1** What it is working in is the live output of the agent's driver: its terminal and tool output. It fills
  the view at a readable size, with the agent's head and name small in the top-left corner. A terminal driver's
  screen leaves out the program's own input box and the hint lines under it, such as "bypass permissions on
  (shift+tab to cycle)", since nobody types there: the daemon starts every turn. A "working" line above the box
  stays, and a program whose box is not recognised shows its whole screen. (The owner's decision of 2026-11-14.) When the agent
  changes driver, the output carries on in the same view, marked where each driver took over. Only the current
  driver's session is shown whole: each earlier driver is folded to its marker line, and a click opens its session
  and folds it again. Under the output, the agent's memories, skills and trials are folded to a row each, with a
  count, until opened. The agent's waits and jobs show in the Log. (The owner removed the table of drivers, waits, jobs and inbox from this view on
  2026-11-12.)
- **v1** Every agent has a look: an outline and a colour. The chief starts as a plain circle. An agent created by
  the chief or a lead takes its creator's colour and a different outline. The builder changes any look, the chief's
  included, from the agent's page in the Team tab. The chief's face appears only where it says who acted or whose
  page it is, never on the first screen or in the chat.
- **v1** An agent's page shows its notes and its skills, read from the files. The builder can write a skill.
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

- **v1** An agent can wait for a worker's report, a reply, the builder's answer, a decision on a held action,
  or a set time. A waiting agent spends nothing, and anything new for it wakes it.
- **v1** Agents schedule jobs: wake themselves or an agent below them at a time or on a repeat, or delegate a
  task on a repeat ("run the smoke tests every morning"). The builder asks the chief for one.
- **v1** Jobs scheduled and fired show in the Log. The builder asks the chief to cancel one. The cancel button
  went with the table removed from the agent's view, and has no home yet.

### Specs

- **v1** Three documents per project: BRD (business requirements, written by the chief), PRD (product
  requirements, by the Product lead or the chief) and ADD (architecture design, by the Tech lead or the chief).
- **v1** Each has an author, a revision number and a status of Draft or Approved. Agents revise them as
  decisions change. They are stored as Markdown in the project.
- **later** The builder edits a spec directly and agents pick up the change.

### Tasks

- **v1** Tasks form a tree tied to the specs. **Decided (owner, 2026-11-14 and 2026-11-17).** In the owner's
  words: "high-level epic size task like new product surfaces consisting of multiple story/flow size tasks",
  and "I want tasks to represent meaningful work that is either directly related to a spec or is a subtask or
  descendant of a task that is related to specs". A task at the top of the tree is an epic and names the part
  of a spec it serves, a section of the BRD, PRD or ADD by its heading. Under an epic are stories, a flow or a
  surface each, and under a story the tasks its lead gives workers. Only the top two levels have names; the
  tree is as deep as the work. A task that names no spec and has no parent is refused, with words that say
  what to do. Tasks from before the tree (2026-11-17) stay as they were, at the top, naming no spec.
- **v1** Small steps of an agent's own work are progress on its task, not tasks. A short answer to the builder
  opens no task: the chief decides, for each message, whether it is answered in the chat, joins work under
  way, or opens new work, and only new work makes a task (the owner: "it shouldnt be one task per user
  message", "dont pollute task space").
- **v1, proposed (the coordinator's default, 2026-11-17, for the owner to confirm)** No message of the
  builder's is dropped. A chief that ends its turn without answering it or taking it up as work is woken again
  with a reminder, as many times as a stalled task is nudged; then the chat tells the builder that the chief
  ended its turns without answering, so they can ask again or read the Log.
- **v1** Every task has a thread: the comments on it, from the builder and from agents, the recordings agents
  made of its work, and the reports on it, in order. A file has a thread of comments too. A comment on a task
  at any level, or on a file, reaches the agent that owns it and wakes it; the agent acts on it and answers in
  the same thread. The owner calls these steering comments.
- **v1** Status rolls up the tree: a branch is in progress while anything in it is, planned while nothing is
  and something is a new idea, and done once all of it is. A task whose failed report was accepted is
  finished but not done: the roll-up counts it as failed ("2 of 6 done, 1 failed").
- **v1** Statuses, in order: New idea, In progress, In review, Promoting, Done. The tab also says Stopped for
  work in progress that a stop of the builder's holds, "Failed, in review" for a report that the work could
  not be done, and Failed once such a report is accepted.
- **v1** The Tasks tab is a living roadmap. **Decided (owner, 2026-11-17).** In the owner's words: "old /
  fully completed tasks are out of sight while currently-working and next-planning status tasks are visible,
  collapsable, and drillable (to see the thread/leave comments)". The tab draws the tree and opens on what is
  in progress and what is planned. A task whose whole branch is finished is folded away behind one control
  that says how many there are ("2 finished, folded away"); opening it shows them in place in the tree, and
  a finished task with a follow-up open under it stays in sight with it. Any branch collapses and opens, and
  a collapsed one keeps its roll-up and says when something under it needs the builder. A click on a task
  opens its thread beside the tree: what it asks, then its comments, recordings and reports in the order
  they happened, and a box to leave a comment, which reaches the task's owner. The terminal interface shows
  the same with keys. How each status shows, and the rest of the how, is in `ARCHITECTURE.md`, "The
  roadmap", and is **proposed**.
- **v1** Agents raise tasks. A QA worker can raise a bug with a screenshot, under the story or epic it belongs
  to, and whoever holds that task hears of it. The builder asks the chief, which organises the work into
  tasks; the desktop app has no button to raise one (the owner's decision of 2026-11-14). The terminal
  interface still raises one with `n`, under the task selected.
- **v1** Finished work comes with evidence. **Decided (owner, 2026-11-14).** When a worker reports a new app or a
  feature for one as done, x100 has a short recording of it working on the builder's machine, made with a headless
  browser, and keeps it with the task. A report on work that changed what a person sees is refused until it has
  one, unless the agent says why it cannot be recorded. The chief or the lead that reviews the report is told which
  recording it has, or why there is none, and the chief's report on the builder's task carries the same.
  Recording needs Google Chrome or Chromium on the builder's machine; without one the agent is told what to
  install and reports why there is no recording.
- **v1 (owner, 2026-11-17)** Review before merge. The builder can see what a task changed before it reaches the
  project's main branch: the diff, the checks that ran with their output, and the evidence. A comment on a line
  of the diff goes back to the worker that wrote the line, which answers it. Approve lands the merge exactly as
  it was reviewed; Send back, with a note, sends the work back down to whoever wrote the lines commented on, and
  it comes up again as a new merge to review. A merge waiting for review opens from its task's thread and from
  the list of what needs the builder.
  - **proposed (R7, for the owner to confirm)** The review shows a page of the diff at a time; a binary file, a
    generated one (a lockfile, a minified bundle, or one `.gitattributes` marks generated) and one with more than
    2,000 changed lines are named with their counts, not shown. The writer of a line is found from the branches'
    history, through every merge of the tasks below, so a line written before a Send back still reaches its
    writer; where that cannot say, the comment goes to the task's owner, which passes it on. A removed line can be
    commented on too, and the comment goes to the agent whose task removed it.
  - **proposed (R7 round 2, for the owner to confirm)** The chat's card for the chief's report says where its work
    stands: reported and waiting for the builder's review, waiting for its check, its check could not run,
    merging, sent back, and Done only once it has merged into main.
  - **proposed (R7 round 3, for the owner to confirm)** An approval is of the change the builder read. If main
    moves while a merge waits, by a hand commit or another merge landing first, the approved merge is made again
    on it: when it carries the same change, the lines it brings and the three around each unchanged wherever they
    now sit, it lands on the approval given, and its task's thread says main had moved and by how many commits;
    when it carries another change, it lands nothing and waits for review again, in the list, the review and the
    chat's card ("waits for your review again: main moved"), with its new diff.
  - **proposed (R7 round 4, for the owner to confirm)** A line longer than the pane wraps under itself, in the
    app and the terminal interface, so its end can be read and any of its rows comments on it. A line past twelve
    rows, such as a minified bundle nobody marked generated, shows those twelve and a row that shows the rest.
- **v1** The builder's first task is titled in the builder's own words, shortened to fit.
- **later** Board view, filters, and linking tasks to a map of the product's parts.

### Files

- **v1** Every file the project holds outside the code: what the builder attached, reference images agents made
  or found, bug screenshots, generated assets. Each shows a preview, its kind, who added it and its size.
- **v1** Evidence comes first. **Decided (owner, 2026-11-14).** Each recording plays in its card as a looping
  GIF, tagged "Evidence" with the title of the task it shows and what was done on the page. Its first frame
  shows at once, while the rest is still being decoded (**decided**, owner, 2026-11-17, as part of R6b).
- **later** Evidence is deleted after a number of days the builder picks (the page's mock offers 7, 30 or 90).
  Until then it is kept like any file and removed by hand.
- **v1** The builder can remove a file to save space. Removal is logged, and a removed recording leaves its
  task's thread.
- **v1** The builder comments on a file, and the comment reaches the agent that added it, or for one the
  builder added, the owner of the task it is attached to. A recording's comments show in its file's thread;
  the recording itself is in its task's thread. Each card says how many comments its file has, and opens its
  thread beside the cards, where the builder reads them and leaves one; a recording in a task's thread opens
  its file's thread the same way.

### Budget

- **v1** A budget is a total for one project, not a monthly fee: the most the chief may spend on models for the
  whole project.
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
  is retried in a loop. When the window resets, queued work starts in order: work in flight, the chief, the leads,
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
- **v1** Repeated routine network requests by one agent to the same host, such as package downloads, show as
  one line with a count. Anything held, approved, denied or failed always shows on its own lines. The record
  keeps every event.
- **v1** A network request that the rules let through at low risk is one event in the record, with how it
  ended. Every other action is recorded step by step: proposed, rated, allowed or held, decided, and carried out
  or failed.

### Preview

- **v1** An agent that starts a server for the builder makes it reachable on the builder's machine, at an address
  on 127.0.0.1 that nothing beyond the machine can reach. The address goes when the server stops.
- **v1 (owner, 2026-11-14)** The development build shows inside the Preview tab, and the builder can click,
  type and scroll in it. Above it are Back, Reload, the page's address and "Open in your browser". Another tab
  or another project hides it. This needs the preview helper, which on Linux needs WebKitGTK. Without the
  helper, or on a system it does not run on yet, the tab is a link that opens the build in the builder's own
  browser and says why. The helper's build waits on the owner (see `docs/STATUS.md`).
- **v1** With no server, a static build in the project's folder (`index.html` at its root, or in `dist`,
  `build` or `out`) is offered, and opens in the tab.
- **later** A view of the running app the project is building, with two selectors: which app (a project may
  hold several, for example a website and a dashboard) and which version (In development, Staging,
  Production). Versions not deployed yet are disabled.

### Infra

- **later** A live map of the infrastructure the project uses: providers as regions, services as tiles,
  connections between them, and a live metric per service. The website shows Cloudflare, Neon, AWS and Stripe
  as an example. Agents do the provisioning through the builder's own cloud accounts.

### Settings (per project)

- **v1** Ask me about: Nothing, High risk only, Medium and up, Every decision.
- **v1** Project budget, in total, and a budget for each lead.
- **v1** Harnesses and models x100 may use: a list the builder turns on and off. Turning one off hands the work
  of any driver using it to another driver.
- **v1** An effort range per lead, set by the chief and adjustable by the builder.
- **v1** Credentials: add one, limit the hosts it may reach and the commands that may receive it, and choose
  which projects may use it. A value can be entered and replaced, never read back.
- **v1** Decision model: connect Gemini Decision 1, OpenAI's Decisions API or TypeSafe AI's Jev with an API
  key. It rates the risk of actions no rule covers, and how hard the builder's first message is (see
  [Drivers and handoff](#drivers-and-handoff)). With none connected, such a read goes through and such a
  write is held, and the first message is not rated.
  - **proposed (R5)** The rating has no switch of its own: it is one call per project, whose input is cut to
    4,000 characters of the message, under a fiftieth of a cent at the listed prices, and disconnecting the
    decision model stops it.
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
- **v1 (owner, 2026-11-17)** Review before merge: which merges wait for the builder (none, the chief's report on
  the builder's task, or all), and a check command that must pass before a merge, with its directory, its time
  limit and whether it has the network. Only the builder sets either.
  - **proposed (R7, for the owner to confirm)** Until the builder chooses, which merges wait follows Ask me about
    as it did before: the merge into main at Medium and up, every merge at Every decision. Once chosen, the choice
    alone decides. The check runs on the files the merge would make, in a sandbox of its own with no credentials,
    thirty minutes unless the builder sets another limit. One that fails sends the work back to its assignee, the
    worker itself for a worker's merge, with the end of its output; one that runs past its limit or cannot start
    waits for the builder in the list, with the end of what it printed and Check again.
  - **decided (owner, 2026-11-18)** The check runs before the merge into main, unless the builder chooses "every
    merge" beside the command, at the cost of one run of the suite per worker's merge. With every merge chosen the
    worker whose merge fails is told why; by default the chief is, at main, and hands the fix down.
  - **proposed (R7 round 2, for the owner to confirm)** A pass on the same files is not run again at the next level
    up. Checks into different branches run two at a time on the machine, and those into the same branch one after
    another; a check that holds a merge says since when on its task.
  - **proposed (R12, for the owner to confirm)** The whole of what a check printed, up to 64 MiB, is one of the
    project's files, named under the check in Review and opened in Files, since its end alone can lose the name of
    a test that failed early.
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
- **v1 (owner, 2026-11-20, R16)** The paths given to the agents: each with how it was given (named with `@` in a
  message, or asked for by an agent and approved), whether it is read-only, and when, and Take back. Taken back, it
  is gone from every sandbox of the project at once: a turn under way ends and the agent goes on without it. A
  grant and a revoke are each in the Log.
- **v1 (owner, 2026-11-17)** When the chief reflects by itself: at the end of each round, when the score
  stalls, after the builder's task is accepted, and on a schedule the builder sets. Each is on or off.
- **v1 (owner, 2026-11-17)** The chief reshapes the team: on or off, off for a new project. On, the team changes
  the chief's reflections call for are applied without the builder's approval. Only the builder sets it.
  - **proposed (R2, for the owner to confirm)** A new project has the first three on and no schedule. The
    schedule is every 6 hours, daily, or off, the choices this document listed before R2. A project stored
    before R2 has all four off, which is what it meant then.

### Settings for every project

- **v1 (owner, 2026-11-20)** The daemon's own settings, those that hold for every project, can be read and changed
  in the app and in the terminal interface, in a place of their own apart from any project's Settings tab, so the
  builder never takes one for the other. The owner asked for it after the stall timeout could be set only through
  the protocol.
  - **proposed (2026-11-20)** In the app, "Settings for every project" at the foot of the sidebar opens a page in
    place of the project, as "Needs you" does, and it opens with no project at all. In the terminal interface,
    Ctrl-G opens it from anywhere but a question being answered, the first message's box included, and Esc goes
    back to where the builder was.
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
  provider are the pilot, which waits for the owner.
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
  agent in the Team tab. First targets are Claude Code and Codex. Others, including a custom harness around any
  LLM, plug in through one harness interface.
- **v1** Agents use the builder's own tools and accounts: git hosting, cloud, databases.
- **v1** Runs on the builder's operating system. `ARCHITECTURE.md` says which come first.
- **page only** The fifty-odd logos are illustrative. They are not a list of integrations to build.

### Drivers and handoff

- **v1** x100 picks the driver for all work itself: the cheapest one the builder allows that meets the effort
  the work needs. Neither the builder nor the chief picks one by hand.
- **v1 (owner, 2026-11-17, asked 2026-11-14)** The chief's model and effort fit what the builder asked for.
  Before the chief's first turn, the decision model rates the builder's first message for difficulty, and the
  chief's model is chosen from those the builder allows: the mid tier (Sonnet's class) at least, the top tier
  (Opus's or Fable's class) only for hard and very hard work. The rating also sets the chief's effort. With no
  decision model connected, the chief gets the mid tier at its default effort.
  - **proposed (R5)** The scale is easy, medium, hard and very hard: easy is the mid tier at Low, medium the
    mid tier at Medium, hard the top tier at High, very hard the top tier at Max. The chief's effort range
    becomes that one level, unless the builder set the chief's range first, which stays. A rating that cannot
    be had (no decision model, an error, a refusal, or no answer within five seconds) gives the mid tier and
    leaves the chief's range as it was, Low to Medium for a new project. If the builder allows nothing on the
    rated tier, the chief runs on the highest tier the builder does allow, so it always starts. Each harness
    says which tier each of its models is in, so a harness with other model names maps onto the same tiers.
    The Log has the rating and its reason, and the line for the chief's first driver names its model, effort
    and tier and the rating that chose them. Only the first message is rated.
- **v1** When a driver fails mid-task (it crashes, hangs, or its provider fails), x100 starts a compatible one,
  from another provider if need be, which carries on from where the work stood. The agent, its task, its files
  and its history are unchanged, and the Log says what happened.
- **v1** x100 also hands work to a new driver on purpose: when a driver's context fills up mid-task, when a
  task's effort changes, or when the builder turns off the driver's harness or model.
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
- **v1** The "Ask me about" setting decides which actions wait for the builder. The rest go through.
- **v1** A waiting action shows what it is, why it was flagged, and Approve and Deny.
- **v1** One list, across every project, shows everything that waits for the builder (the owner's decision of
  2026-11-17): held actions, questions the chief asked, merges to review, budgets reached, agents stuck (an agent
  nothing allowed can run, a task the daemon gave up for its agent, an agent whose wait for a driver ran out or
  whose drivers kept failing with what reached it unread, a chief that stopped without answering), a harness
  that cannot be used until the builder acts (a refused key, no login, its program gone), work the builder
  stopped, paused projects, and a merge whose check could not run. Each says its project, what it
  concerns and since when, and carries what the builder can do: Approve or Deny, Review, Send back, Check again,
  Answer, Raise the budget, Look at the agent, Start again, Resume, Try it again. An item leaves the list when it is handled. Work that clears by itself is not in it, though a harness
  the builder turned off is among its reasons: work queued for a usage window, the machine's room or a cool-off,
  or held by the objective's round; the Budget tab shows it.
- **v1** In the desktop app the list is the sidebar's first row, "Needs you", with how many items wait and how
  many came since the list was last open. The desktop shows a notification for each item added while the app is
  open, except for the project the builder is looking at; a switch at the top of the list turns notifications
  off. The terminal interface shows the count and a mark in its title line, opens the list with Ctrl-W, and has
  `x100 waiting`.
- **v1** The builder pauses and resumes a project, from the bar of its tabs (P in the terminal interface,
  `x100 pause` and `x100 resume`). While paused, no turn starts and nothing that would start one fires; a turn
  already running ends by itself. The builder can still read, comment and answer, and what is said waits for the
  resume. Resuming carries on where the project was, with nothing failed or nudged for the time it was paused.
  No reflection starts in a pause: a scheduled one comes once after the resume, and what another trigger would
  have reflected on waits for the next reflection. Reflect now says the project is paused.
- **v1** The builder stops a task, from its row in Tasks, or an agent, from its view in Team (S in the terminal
  interface, `x100 stop`). Every driver working under it ends at once, its work stays on its branch and in its
  worktree, its delegator is told, and it waits until the builder starts it again, which the same agents do.
  Stop everything, at the top of the list, pauses every project and ends every driver at once; resuming a project
  starts it again.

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
- **v1** A skill written once can be loaded by any agent in the project.
- **v1** Reflect now. On request, the chief reads the log and the signals of the work since it last reflected,
  across all leads and workers, then compacts memories, improves existing skills, writes new ones, and proposes
  changes to the team. **proposed (R2, for the owner to confirm)** It runs beside the chief's other work and is
  refused only while another reflection is open. Before R2 it waited until the chief had finished the
  builder's task.
- **v1 (owner, 2026-11-17)** Outcome signals. x100 names what reflection learns from: a report sent back, work
  redone, an action the builder denied, a correction or steering comment from the builder, a score that fell or
  stalled, and cost against the effort stated.
  - **proposed (R2)** How each is read, from what already happened: work sent back, redone after a failed merge;
    the builder's message after the chief's report as a correction, and one while the chief works as a steer; a
    comment from the builder on a task or a file; a task that cost over twice what is usual at its effort. And
    five more beside the owner's list: work that failed, a report with no evidence, a score that rose, a driver
    taken over after a crash, and work accepted first time. An agent's page and a task's row show them.
- **v1 (owner, 2026-11-17)** Reflection without a button. The chief reflects by itself at each round's end, when
  the score has not improved for two rounds, after the builder's task is accepted, and on the builder's schedule,
  each a setting the builder can turn off.
- **proposed (R2)** How it reflects by itself: only when something was signalled since it last reflected. A
  reflection never comes before the builder: a message from the builder is answered, or taken up as work, while
  the chief reflects, and a chief that leaves it unanswered is reminded even while it reflects. "The builder's
  task" is the work the chief takes up for the builder, not each story under it, so a question answered in a
  line starts no reflection. Each change it makes says which signals prompted it, and the Log shows why each reflection
  started and what it changed.
  Turning a trigger off stops it starting reflections; one it already started runs until the chief reports it.
  A round's end that is also a stall starts one reflection, about the stall.
- **v1 proposed (coordinator, 2026-11-18, for the owner to confirm)** A flat score is reflected on every second
  round, not every round. Once the chief has reflected on a stalled score, the next stall reflection waits for
  two more rounds with no improvement, so whatever the reflection changed has two rounds to show; a rise starts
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
- **later** Sharing a skill across projects. Who approves a share is open.
- **v1 (owner, 2026-11-17)** The chief applies team changes itself where a project setting allows it, off unless
  the builder turns it on: adding a lead, folding one into another, retiring one, rewriting a charter. Each
  change says which signals prompted it, shows in the history of the team, and can be reverted by the builder.
  With the setting off, the chief proposes them with the evidence from its telemetry, and the builder accepts.
  - **proposed (R3, for the owner to confirm)** The chief applies a change itself only from a reflection,
    citing only signals that reflection was given, and at most one per reflection. Each change is small: at
    most three changes at once, no more than six leads, at least a dollar for a lead it adds, and never a team
    left with no lead. A new lead's budget must come from money no lead holds and no retired lead spent.
    Anything outside that waits for the builder, as it does with the setting off, and the builder can still
    approve it. The limits on the team apply either way, among them a charter of at most 2,000 characters.
    Only the builder reverts; the chief undoes its own change with a new one. "Ask me about" holds the chief's
    own change only at "Every decision".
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

1. **Which roles exist.** Can the chief invent any lead role, or does it choose from a list the builder can edit?
   Recommended: any role, described in a short charter the builder can read.
2. **What reflection may change without asking.** Answered by the owner's decision of 2026-11-17: memories and
   skills freely (or after a trial, by "trial before commit"), and team shape only with the builder's agreement
   unless the builder turns on "The chief reshapes the team".
3. **Sharing skills across projects.** What is shared, and who approves it.
4. **Name of the category.** The website's title and FAQ still say "Agency Management Environment". Its first
   section says "agentic management environment". Pick one.
