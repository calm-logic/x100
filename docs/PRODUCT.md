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
  - The window and its tabs: [The app window](#the-app-window), [Chat](#chat), [Agents](#agents),
    [Waiting and scheduled jobs](#waiting-and-scheduled-jobs), [Specs](#specs), [Tasks](#tasks),
    [Files](#files), [Usage](#usage), [Log](#log), [Preview](#preview), [Infra](#infra),
    [Settings](#settings-per-project), [Settings for every project](#settings-for-every-project)
  - What x100 does underneath: [Bring your own](#bring-your-own-tools-agents-stack-os),
    [Runs and handoff](#runs-and-handoff), [Anywhere](#control-everything-from-anywhere),
    [In the loop](#stay-in-the-loop-or-out-of-it), [Security](#strict-security),
    [Reflection](#automatic-reflection-and-evolution), [Performance](#maximum-performance),
    [Free](#free-forever-make-it-yours)
- [What the website shows that is not a requirement](#what-the-website-shows-that-is-not-a-requirement)
- [Open questions](#open-questions)

## What x100 is

An agentic management environment (the category's name, **decided (owner, 2026-11-28)**): a desktop app that
runs teams of coding agents as an organisation. You talk to one agent per project, the project lead. The project lead plans the
work, delegates it to agents it names, and reports back. Any agent may delegate in turn. The name is the goal: one builder in effective control of 100 or more agents.

x100 is free and open source.

## Clients

| Client | When |
|---|---|
| Desktop app | MVP |
| Terminal interface (TUI) | MVP |
| Mobile app | V2. The daemon's side is built; the app is in `mobile/`, lists and creates projects, follows each one's chat, tasks, agents and changes, settles what waits for the builder, and is not released |

Every client is a view onto the same daemon, so each shows the same projects, chat and tabs.

- **proposed (2026-11-28)** A client never passes off what it held before as the daemon's state now. When the
  connection to the daemon is lost, or the daemon is now another build, the desktop app and the terminal's
  full screen say so above whatever they show, with how to recover, until a daemon of their build is back; the
  builder's MCP server refuses every call with the same words. A single command of the terminal connects afresh
  each time, so it is never stale. When a client has been told another build answered, it asks again the
  moment the builder acts (a call to the MCP server, for one) instead of waiting out its back-off, so the
  message clears as soon as the right daemon answers.

## Words

| Word | Meaning |
|---|---|
| Builder | The person using x100. Say "builder", not "developer". |
| Project | One body of work with one project lead. Projects share no files, tasks or chat. Their agents can write to each other (owner, 2026-12-28). |
| Agent | An id and a name. The project lead is one; every other agent is minted fresh by `delegate` for one task, with the name its delegator gives it (owner's plan of record, 2026-12-05, section 15). It keeps its sandbox and work while its runs' connections come and go. Stored logs keep the wire id `agt_` and field name `agent`. |
| Project lead | The agent a builder talks to in main chat. It owns the outcome, keeps the project's spec files, curates tasks, and delegates work. Not "CEO". |
| Lineage | Where an agent sits: the run that delegated its task is its parent run, back to the project lead. The terminal interface's Agents tab and the MCP `team` tool show it. **Decided by the owner, 2026-12-05:** the top agent is the project lead; the standing team leads it formed went in K5b1, when any agent became able to delegate (owner's plan of record, 2026-12-05, section 15). |
| Run | A durable piece of an agent's work: one for each task it holds, and one for the project lead's whole conversation. Its thread carries on across its leases. Its wire id is `run_`. |
| Lease | One start of a run, numbered by generation (`run_<ulid>/N`). A takeover, a handoff, a wake or a restart starts the run's next generation, and a call from an older one is refused. |
| Connection | The swappable harness and model runtime behind a lease, on a local or remote environment: the harness process and its provider conversation. Not pinned 1:1 to a worker: when a connection fails or hands off, the run's next lease takes over on another. |
| Handoff | A worker's work moving from one connection to another, under the run's next lease, mid-task included. The worker and its work carry on. |
| Delegate | Give a task to a fresh agent, named by you, or with `reuse` to one of your finished children, whose new run continues its earlier one; either way the run's parent is yours. It reports back to you. A task you hold with nothing under it can be handed on whole, with no new task opened: once you accept the work, its merge makes the task Done, and no report of yours follows (if you discard it, it is back with you to do). Naming a task you hold as `raised` hands it on the same way. Handing it on, even further down, takes nobody's wait away: each delegator above is woken by the report that comes to it, and keeps its own progress note on the task. |
| Job | Something x100 does at a set time or on a repeat: wake a worker, or delegate a task to it. |
| Skill | A reusable, versioned instruction set a worker can load, stored in the machine-wide library or overridden per project, with optional read-only assets. |

Agents are "it", never "he" or "she", in the product, the documents and the website.

## Rules of the organisation

These are the product's behaviour, not suggestions. Other documents cite them by number.

1. Every project has exactly one project lead. The daemon creates the named project, its repository and its project lead
   before the builder sends a message. The project lead starts on the first message.
2. The builder talks to the project lead. The project lead answers first, then delegates.
3. There is no team to form and no fixed roster: each `delegate` mints a fresh agent for its task, or, with `reuse`
   naming one of the delegator's own finished child runs, gives the task to that run's agent in a new run that
   continues the earlier one (owner's plan of record, 2026-12-05, sections 15 and 15.1). An agent reused this way
   resumes its earlier provider session when x100 still has it, and otherwise starts fresh with the earlier run's
   thread named, which it may read. A review is never a reuse. The builder can direct how the project lead
   delegates.
4. The project lead manages the project: it plans,
   keeps the project's spec files, routes, delegates and checks, puts the whole together, and talks to the builder in
   main chat. When an agent's report is incomplete or fails checks, its delegator sends it back across as many internal
   rounds as needed until it is finished, or discards a losing competing strategy (`Discard`) without merging,
   which ends the task Cancelled, never Done. The
   project lead still answers the builder's questions itself, and may read the code and run it to decide.
   **Decided by the owner, 2026-12-26:** the project lead may land code. It writes the core that several parts share,
   small fixes and the joints between parts, and lands each with `land`, as a task of its own under the builder's, with
   one branch and one commit, through the same check, review settings and approvals as an agent's work. What it changes
   and does not land stays off main. This replaces the rule of 2026-12-01 that it never merges code of its own. Why: in
   a measured build each small fix cost a new agent that first had to read the code.
   **Decided by the owner, 2026-12-01:** every accepted task lands on main. A task is an issue and its children
   sub-issues; its branch is the feature branch, cut from main; its completed report opens its merge request (the
   branch's diff against main, the check, the review thread); its Review run's accept, send back and discard are
   approve, request changes and close (the verdict is final, the owner's Q3 answer, 2026-12-08). Accepting squashes the branch onto main as one commit, "T-<n>: <title>",
   the report's summary and "Closes T-<n>". There is no lead branch in between, and a task is Done exactly when
   its work is on main. A parent (an epic or a story) is reported once its children are Done or Cancelled; its
   review is a real review of what they landed, and a send-back returns it to its assignee, who raises follow-up
   children and reports it again.
5. An agent is minted when there is work for it, and is not started until it has room.
6. Each agent is autonomous inside the project's budget and effort range, and may delegate parts of its task to
   fresh agents, competing strategies included, each in its own branch and sandbox. **Decided by the owner,
   2026-12-01:** scheduling is x100's job, not the delegators'. Every task delegated is Pending with its assignee
   and delivered to it in the commit that delegates it, with no branch made yet, and the delegator is told it
   starts when the assignee's prompt is accepted. An agent works one task at a time (the rule was 1 In progress
   and 3 In review; one task at a time by the owner's plan of record, 2026-12-05, sections 15 and 15.1); only
   the project lead holds several, and **proposed (K5c)** it acts for the earliest raised of them next, whatever
   their priority. No tool starts a task: it goes In progress in the same commit as the acceptance of the prompt of the agent's run
   that acts for it, and a run that dies before its prompt is accepted leaves the task Pending, with no failure
   counted (the owner's plan of record, 2026-12-08, K5 item 14). A task the project lead raises at the top of the
   tree or under finished work, and a task the builder creates, is Pending with the project lead at once and
   starts on its next accepted prompt that acts for it. A `report` on a task already Done says it is done and
   merged, and that the project lead tells the builder by writing it. Changes requested always go to their assignee.
   A task can be cancelled with `task { cancel }` from any status; no tool hands a task to another agent. Workers are told to report a task failed only for a real blocker, never to put work off.
   A reuse is refused as busy while the agent has any run open or any task open or waiting for it, and nothing is
   queued: the refusal says a fresh delegation works (plan of record, 2026-12-05, section 15.1 point 2; one assignment at a time, the Sonnet
   check's change 7 adopted by the owner, 2026-12-08). A scheduled `delegate { reuse }` is held to the same rule
   when it fires and, refused, delegates nothing and tells the scheduler why. A `delegate`, scheduled or not, is
   also refused past either of two project
   bounds, named with its value: `max_delegation_depth`, how far below the project lead a run may be (4), and
   `max_open_children`, how many children one run may have open at once (32). Both count open Work runs only
   (section 15.1 point 1).
7. Every agent may raise tasks and delegate; only the project lead is held to
   delegating, and x100 does not block other agents from editing code themselves. A connection ends with its
   task (the warm carry ended with the owner's plan of record, 2026-12-05, section 15.1): a fresh agent's next task
   starts on a fresh connection, and a reused agent resumes its earlier provider session when x100 still has it,
   as rule 3 says.
8. Work reports up: each agent to its delegator, up to the project lead, and the project lead to the builder. An agent reports a task done only
   once the work it delegated under it is in: while a task under it is queued, in progress or waits for its
   review, a completed report is refused, naming each such task and what to do. A failed report always goes, so an agent
   can always give up.
   **Plan of record, K5d:** each report on a task an agent delegated is reviewed by a Review run, a fresh agent named
   "Review of T-012" that x100 starts for that report alone. It is neither the task's author nor its delegator, runs
   at the delegator's model tier, sees the task, its report, its merge request and a checkout of the reported commit,
   and not the author's or the delegator's own threads. Its verdict is final. The delegator hears it as "Reviewed":
   after the merge when it accepts, at once when it sends the task back or discards it. A send back returns the task
   to its author's same run, and the next report gets a new reviewer. A Review run whose turns end with no verdict
   is nudged, and then its report goes to a fresh Review run once (**proposed (K5d)**). The builder still reviews
   the tasks the builder delegated.
   **decided (owner, 2026-12-22)** A project setting, "Agents review", says what agents review. *Every part* is the
   rule above. *The finished work* is what a new project has (**decided (owner, 2026-12-24)**); a project made before
   that keeps what it had. With *The finished work*, a part an agent reports completed
   lands once the project's check passes, and its delegator hears "Landed". **decided (owner, 2026-12-27)** The work is
   delivered first and reviewed after: when the project lead reports the whole, the builder has it at once and the task
   is Done. Then one review tries to break it, as a task of its own, "Review of T-012". Its faults come back to the lead
   as one list, the lead fixes them in one batch, and its report says what changed. A review that finds nothing says so
   in one line. So the first version can have small faults for a while. Why: in three measured builds the review and its
   repairs took 35 minutes or more, and the builder waited for them. A
   report that the work failed is still reviewed, and so is any task that is not part of the builder's work. Why: in
   the SVG editor benchmark reviews and single repairs took 131 of 171 minutes and the result was no better for it.
9. An agent may message the agent of its parent run, or any agent whose run is under its own in the run lineage, for direct run-to-run steering and questions (`message { to: agent }`, delivered as an input item in the recipient's run thread). It may also message an agent of another project, on this computer or a linked one (owner, 2026-12-28). An agent that goes idle without answering a message from above has its last words sent as the answer. The project lead talks to the builder by writing: the words it finishes with are its message in the lead thread, recorded by x100 with no tool call, and shown once (owner, 2026-12-14). What it writes between tool calls is shown as it works and is no message. It asks for a decision with `ask`, one card with 2 to 4 options. Task discussions stay on their threads via `comment`, which may also report an outcome. The owner decided this on 2026-12-03 and updated it with K3b on 2026-12-07; spec discussions were dropped on 2026-12-08 (owner, Q7).
10. No agent is tied to a connection or a provider. A task runs within the project's effort range, Low to High by
    default (owner, 2026-12-09), which the builder sets in Settings (owner's plan of record, 2026-12-05, section 18.1 point 1). The router can choose a different harness for each task and switch providers after a failure.
11. There is no team to reshape (owner's plan of record, 2026-12-05, section 15): what a reflection changes is how the project lead
    delegates, through its corrections and skills.
12. An agent acts when work is delegated to it, a message reaches it, or a job wakes it. It can wait for any of
    these, and spends nothing while it waits.
13. x100's own bookkeeping stays out of an agent's way (owner, 2026-12-03): gating and sandboxing are for outside
    effects, and inside x100's records a repeated call succeeds, a call in the wrong state explains what happens
    next, inputs are normalized, and a delegator's ancestors watch and comment on the tasks below them. They do not
    review them: that stays with the Review run of each report (the owner's Q3 answer, 2026-12-08). See `ARCHITECTURE.md`, "Delegation, the inbox
    and waiting".

## Features

Each item is tagged:

- **v1**: in the first release.
- **later**: designed for, not built first.
- **page only**: on the website for illustration, not a requirement.

### The app window

- **v1** A native desktop window with three areas: a projects sidebar, a chat with the project lead, and a main panel.
- **v1** Choose **+** next to Projects in the sidebar (owner, 2026-12-15) to open the New project picker.
  Start a new Git repository by name, open a local folder in place (named from its metadata unless a name is given), or clone a repository through GitHub or GitLab. New and
  cloned folders live under the projects root. A local folder without Git gets an initial commit
  of its eligible files so agents have a common starting revision. The daemon returns a ready
  project when a harness is available. The project lead starts when the builder sends a message. The
  builder can ask the project lead to describe an imported codebase in spec files as ordinary work.
  - **decided (owner, 2026-11-17)** x100's own repository can be such a folder: its project lead, leads and workers do
    the roadmap's work there under the rules in its `AGENTS.md`.
  - **proposed (R12)** On a repository x100 did not create, x100 adds one line, `.x100/`, to `.git/info/exclude`,
    and keeps its agents' worktrees under `.x100/worktrees/` and their branches under `x100/`. It never rewrites
    history, never pushes, never edits `.gitignore`, and never touches ignored or uncommitted files: no sandbox
    sees the builder's checkout, only each agent's own worktree. The builder's tasks merge into the branch the
    folder has checked out, by a fast-forward of the checkout, so uncommitted work the merge does not touch
    stays as it was, and a merge that would overwrite it is refused and comes back to the project lead. A folder with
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
  model sees. So a screenshot the builder attaches is one the project lead, and any worker it hands it to, can look at.
  Large files and other kinds are refused, saying why.
- **v1 (owner, 2026-11-28, PRD-92)** Wherever the app shows what an agent or the builder wrote, in the chat and
  in task, file and merge-line comments, each id it names is drawn as a link to what it names: an agent
  by its name (`@agt_…` as `@` and the name), a task by its number and title, and a comment, message, file
  or evidence item by a short label. An id the project does not know stays as written. The stored text keeps
  the ids, so agents and the builder's MCP server read them unchanged.
- **v1** **decided (owner, 2026-12-15)** Everything opens in tabs of the main panel. In the owner's words:

  > 1) we should have an (x) in the corner to unselect the current agent so you can see the entire list, 2) no
  > orange text - make it monochrome for `code-text` and other non-link text, make links blue and open inside of the
  > app. lets change the way links work to dynamic tabs - e.g. Tasks itself is a tab, and clicking on
  > tasks/files/spec/code/server inside should open the output as task-specific or file-specific tabs or browser (for
  > a server/URL link). these tabs can be dragged around similar to a browser. for the core tabs e.g.
  > Settings/Usage/Tasks, they can also be dismissed, but when dismissed they become icons on the RHS of the tabs
  > area, s.t. clicking on them easily brings up the tab again

  This replaces the owner's decision of 2026-12-10, "Opening a run from the lead's
  chat (a subagent's row, a delegation's row or a link) shows it in a side panel beside the chat, which another
  opening replaces." There is no side panel.
  - The core tabs are, in their first order, Specs, Tasks, Usage, Log, Preview, Infra and Settings. Tasks is shown
    at first. The app has no Agents tab (owner, 2026-12-15; see [Agents](#agents)). The Infra tab is
    hidden while the project has no Homebox link or non-local environments, and the Specs tab while the project's
    `specs` setting is off.
  - A task, a file or spec, a run, a file's discussion, a merge to review and a web page each open in a tab of
    their own. A click on a link or row that names one opens its tab and shows it. When it is open already its tab
    is shown, at the new line or heading. Pictures, GIFs, PDFs and videos open in the lightbox instead.
  - A tab has a small close button, and a middle click closes it too. Closing the shown tab returns to the last
    tab you used that is still open. For example, opening a task from Tasks and closing it takes you back to Tasks.
    If no earlier tab remains, the tab on the right opens, or the one on the left at the end of the strip.
    Closing a background tab leaves the shown tab in place. A closed core tab is an icon at the right end, before
    Pause, named by its tooltip. A click brings it back where it was. Closing the last tab gives the whole width to the chat.
    Its header keeps the fixed icons and Pause. Opening a tab restores the panel and its previous width.
  - A tab, or a closed tab's icon, shows a dot when something in it changed while it was not shown.
  - Evidence and attachments live inline inside task comment threads rather than in a separate Files tab.
- **v1 proposed (UI3)** How the tabs behave where the owner's words leave it open:
  - A new tab goes to the end. Two files of one name show enough of their paths to tell them apart, two uploads
    of one name are numbered, and a run's or task's tab has its icon and status badge. Its tooltip adds the state as a word and
    the disk its agent's builds take. A harness subagent's tab is named by the work it was given, and its tooltip
    names the run it came from. A file read from a worktree and the same path on main are one tab.
  - An icon before Pause opens the project lead's run in a tab, where its raw terminal is.
  - Dragging a tab shows the place it would take and only moves it. Escape drops the drag.
  - Tabs shrink to a width that can still be read, then the strip scrolls with the shown tab in view, and an arrow
    at each end turns to the tabs past it. Closed tabs' icons wrap when there is no room, so each tab, each icon
    and Pause can be reached at the smallest window and the largest text.
  - Ctrl+W (Cmd+W on macOS) closes the shown tab, and Ctrl+Tab and Ctrl+Shift+Tab show the next and the previous
    one, only outside a text box or a terminal. Every tab and button can be reached with Tab.
  - Each project keeps its tab order, recent visits, closed tabs, open items and selection on this machine across
    restarts. What is gone by then is dropped without a word. None of it goes to the daemon.
  - A tab that is not shown draws nothing and keeps its filters, folds and place.
- **v1** **decided (owner, 2026-12-15: "no orange text - make it monochrome for `code-text` and other non-link
  text, make links blue")** Only a link has a colour in text, and it is blue, in code too. Code spans and names take
  the colour of the text around them. Colour in a file's code, and the colours that say a state, stay. The terminal
  interface follows the same rule.
- **v1 proposed (UI1)** The Specs tab is also hidden while main holds no Markdown file under the spec folder, in
  the app and in the terminal interface. It appears once a spec file lands on main, with no restart. An open
  Specs tab that hides gives way to Tasks in the app and to Agents in the terminal interface. A spec link followed
  while it is hidden changes nothing and says "Main has no spec files yet."; one followed while the first read of
  main is still out opens its file once the read finds it, and says the same otherwise. In the terminal interface
  the number keys keep their numbers and a hidden tab's key, and Tab and Shift+Tab, pass it by.
- **v1 proposed (UI1)** An inline control that shows, hides, expands, collapses, pages or copies is a small icon
  button in the app, and its old words are its tooltip: Show housekeeping and Audit in the Log, Raw terminal in
  a run's thread, Copy on a message, a review's Show all and its previous and next page, the pause button, the
  Tasks tab's search, its close, filter and back, the dock's fold, the message box's size, the picker's close,
  the clear of the search in Settings for every project, the button that opens those settings, the file picker's
  Up, the next part of a long file, the choice of a folder or file in Settings, and the plus that opens a form to
  add an account, a provider, a credential or an address. Every box that sends a message has the same arrow,
  whose tooltip says what it sends and where; it is quiet and does nothing while a message is on its way. A button
  whose press changes something beyond the view (Approve, Send back, Check again, a card's actions, Start
  preview) keeps its words. The sidebar's "Archived (N)" keeps its words on purpose: it is the
  archived list's only label and its count, as the other disclosure headers keep theirs. A control that pages
  shows only when there is more: previous past the first page, next before the last, Show all on a cut line,
  and a picker's "and N more" past what it lists.
- **v1 (owner, 2026-12-16)** Idle projects have no status dot. Active projects show a monochrome
  spinner that changes shape as it turns. It stays still with reduced motion. A yellow attention
  button takes priority. A warm connection alone is idle. The chat header shows the conversation
  title and the current or most recent model, effort and state on hover. Projects can be archived
  (hidden into a collapsible Archived section at the bottom of the sidebar, with one-click Restore) or permanently
  deleted from project Settings. The website's demo shows one project only because it is scripted.
- **v1 (owner, 2026-12-16)** The desktop opens at 110% unless the builder has saved another zoom.
  Ctrl+= or Ctrl++ zooms in, Ctrl+- zooms out and Ctrl+0 restores 110% (Cmd on macOS). Zoom steps
  from 50% to 200% and scales text and layout together. The app remembers the choice on this machine.
  Secondary labels and placeholders use brighter greys. The sidebar and closed panel icons are larger.
- **v1** When the window is too narrow for the desktop split at the current zoom, Projects, Lead and Tabs
  switch between full-width panes. Lead carries its status orb there. Fold the current question or
  approval to make room for earlier messages. The keyboard shortcuts for closing and changing tabs
  work only while Tabs is visible. New project and Settings for every project are in Projects. Following
  a task or file opens its pane. Selecting a project opens its Lead pane, including the project already
  selected. Project rows scroll between New project and Settings. The split restores the divider
  settings when there is room again, and switching panes keeps the draft. In a short window, the input
  scrolls to keep the caret in view and the composer keeps Send below the scrolling draft. Approval
  actions appear after the request details in the same scroll area.
- **v1** The project picker keeps its search, Back control and keyboard shortcuts in view while the source
  list scrolls if needed. Settings for every project puts search and categories above its settings in a
  narrow window or at high zoom, with the settings scrolling below.
- **later** Theming: accent colour, corner radius, sidebar side, density.

### Chat

- **Decided (owner, 2026-12-15).** The first message starts the project's first conversation.
  Right-click a project to start another thread, rename the project or remove it. The sidebar lists the conversations under their
  project. Right-click a thread to rename or remove it. Both removals ask for confirmation. Removing a
  thread hides its history and preserves shared tasks. Removing a project deletes local history and agent
  worktrees. Remote resources stay. On hover, the timestamp and Copy align with the message, on
  the left for agents and on the right for you. Only agent messages in chat offer Fork. A fork starts
  with the conversation through that message and links back to its source. Each conversation has its
  own history, questions, attachments and unsent draft. The same project lead
  coordinates all of them using one task list, team, model choice, budget and approval queue.
  A conversation is a way to organise work within a project. The lead can draw on other work in
  the project and takes one conversation at a time.
- **v1** The project lead and working agents can open a conversation with an attributed note.
  It appears without taking focus. At Medium risk and above or Every decision, the builder reviews
  the opening first. A private reflection cannot start a conversation. The project's status button
  takes you to the conversation that needs an answer.
- **v1** In terminal chat, Ctrl-N starts a conversation and Ctrl-L cycles through them.
  Use `x100 conversations` to list them. The command line and builder MCP accept `conversation`
  on a send or a chat read. Use `primary` or the opening message ID, or `new` for a fresh send.
  Unfiltered reads cover the whole project.

- **v1** Free-form messages to the project lead. The website's canned prompts are a demo device.
- **v1** A model and effort picker sits to the left of the Send button, defaulting to Auto. Press Escape or click
  the button again to return to the draft. The three panes list the project's enabled harnesses and the models discovered
  at runtime from the installed agent CLIs (cached on disk and refreshed on rescan or binary update).
  The picker and composer show the white OpenAI mark on a transparent background for Codex.
  Claude and Antigravity keep their original colours. The picker has the providers on the left,
  searchable model choices for the chosen provider in the center, and that model's supported effort levels on the
  right. A model or effort picked and sent with a message becomes the project's pick for the project lead, kept by the
  daemon with the project, not by the app: the project lead runs on it for every later turn (follow-up reports, comments
  and handoffs included) until the builder picks something else or Auto. Restarting the app shows the same pick,
  and MCP (`send` `model`/`effort`, `model: "auto"`; `settings` shows it) reads and sets the same value; the
  terminal's command line does not set it yet. The Log says when the pick changes and that the builder changed it.
  Switching to Auto keeps the picked model while the project lead's connection on it is warm; after its warm period the
  router chooses. (PRD-13, PRD-83.)
- **v1** A model or effort sent in an agent's own thread stays with that agent until the builder changes
  it or sends Auto. In both chat and agent panes, a compatible message can steer the current turn.
  A message requiring a different model or effort waits for the next turn. The current command keeps
  running. When the new model takes over, chat shows “Model handoff · old model → new model”.
  Staying on the same model adds no handoff notice. A task's model list and Fix subagents take priority.
  The project must allow a provider that offers the pick within the project's range and at the effort the
  task needs or higher. If the pick conflicts, the builder sees why and the message stays unsent.
- **v1** "Fix subagents", a checkbox at the picker's bottom left, holds every agent of the project to the picked
  model, so a run can be made on one model alone (a Haiku-only run, say). With it on, every lead and worker runs on that model on whichever allowed harness offers it, overriding the router and a task's own list
  of models, and each keeps its own effort: its range and its task's effort, at the nearest level the model
  offers when it offers none inside them. If no allowed harness offers the model, the turn waits and says so; it
  never runs on another model. On Auto the checkbox is off and disabled. The pick carries it, so it is kept with
  the project and sent with the next message; the picker's button adds "All agents", MCP `send` takes
  `fix_subagents`, `settings` says "subagents fixed to it", and the Log says a connection was chosen "as subagents
  are fixed to the chat pick". (Owner, 2026-12-02.)
- **v1** The project lead's messages to the builder are an executive summary: what it did and what it needs, with more
  only when asked or when the builder would clearly need it. This governs its messages to the builder only,
  never its own work or its connection's output. While the agent works, the chat and subagent panes
  show one activity row with the command count and shimmering current action or “Thinking”.
  A timer at the right shows seconds, then whole minutes such as “3m”. An agent parked in `wait` is not working: the row
  says “Idle, waiting for your answer” while a card is open in that conversation and “Idle, waiting for updates”
  otherwise, with no shimmer and no timer. The bot button appears
  for any agent that has had children and counts active children only. Clicking the row opens
  one flat list of commands, inputs and thoughts above it. Expand an individual step to see its
  contents. Its heading stays in view for the next click. Messages, media and subagent cards
  separate runs of activity. Completed work stays inline as a summary. Blocking failures use red.
  A report reads like any other answer. Review and failure cards still show decisions and blockers.
  The agent can link the live Preview by writing `xlk_preview` and point to a task with its full id.
  The reader sees Preview or the task number and title. Clicking either opens it in this project.
- **v1 (owner, 2026-12-16)** Hold the middle mouse button and drag to scroll the pane under the initial press.
  Chat, run and task threads have a draggable scrollbar when they overflow. Returning to the bottom
  follows new output again.
- **v1** Drag the top edge of the composer to resize it.
- **v1 (owner, 2026-12-15)** The desktop opens straight into the project with the composer focused.
  It shows connection progress or an error if needed. A first launch with no project opens the source picker.
  If the first project comes from somewhere else, such as an agent over MCP, it takes the place of a picker nobody has
  begun to fill in.
  The name step shows only a back arrow and the input with its placeholder, plus any validation error.
- **v1 (owner, 2026-11-29, PRD-94)** Decisions are cards above the composer. Each has a short header,
  the question, and two to four numbered options with labels and descriptions. The first may be recommended.
  Clicking a row or pressing its number sends its label as a reply to that question. Typing instead sends
  `free-form: <text>`. Cards show in the order they were asked, one at a time with a count, in the same
  stack as held actions (Settings, below), and fold to reveal the chat.
  A question takes one answer. An answer to one that was already answered, from another window or client, is
  refused and says so. It is never sent as an ordinary message. Only the builder's reply answers it: a note the
  project lead adds to its own question leaves it open.
  In the terminal a draft belongs to what was on screen when it was begun, a question or the project lead, and the
  box's title says which. The stack can move on and the draft does not: if its question closes, the title says
  "Already answered" and Enter keeps the draft. Ctrl-T makes it the answer to the question on screen, or a plain
  message, and back. A refused send returns with its text and files, and waits its turn if the builder has begun
  another draft or left the project. For one second after a draft comes back, Enter cannot send it and
  Backspace, Delete, Escape, Ctrl-U and Ctrl-W cannot erase it. Moving the cursor keeps this protection.
  After reopening a project or a failed upload, only sending pauses. Corrections still work.
  Each project keeps its draft while the builder is in another project or in Settings. A file still uploading stays
  with the draft it was chosen for. If that draft is cleared, the terminal says the file was not attached.
  The terminal shows the same numbered choices. MCP `inbox` includes them and
  `send` accepts `choice` or `message` with `in_reply_to`. Each open card counts separately in waiting marks
  and notifications. The project lead and leads are instructed to ask one decision per card with a recommendation.
- **v1** The project lead can ask the builder a question and wait for the answer without stopping other work.
  - **proposed (PO1)** A question is a card the project lead puts up with `ask`, and only that. Each unanswered
    one has its own item in the builder's inbox until answered. What the project lead writes stays in chat as its
    message, a sentence with a question mark included. The project lead's `wait` names no message: the answer reaches its inbox and
    wakes it, as anything else that reaches it does.
  - **proposed (project lead, 2026-11-28)** Which open question a builder's message answers is one rule in the app, the
    terminal interface and the builder's MCP server: a message sent as a reply answers the question it replies to;
    one sent with none answers the question on screen in the app and the terminal interface (in the app, the one that
    was on screen when the draft was begun, unless the builder moved the draft, below), and nothing while an
    approval is on screen, where it goes to the project lead as an ordinary message. The builder's MCP server and the `x100 send`
    command have no screen, so a message sent there with none answers the project lead's oldest open question. The builder can
    still send a message that answers nothing.
- **v1 (owner, 2026-11-20, R16)** The builder gives the agents a file or folder of theirs outside the project by
  naming it with `@` in a message: `@~/photos/cat.png`, `@/home/projects/foo`. It is granted as the message
  arrives, before the project lead reads it, and from then on every agent of the project can read and write it, at the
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
  - **proposed (R16)** x100 finds the paths in the builder's messages and tells the project lead which ones no sandbox
    shows yet. An agent asks for read-only where it only needs to look. A request waits for the builder at every
    "Ask me about" level.

- **v1 proposed (UI2)** A file named in a thread is a link, as a Markdown link, a bare relative or absolute
  path, `path:line` or `path:line:col`. Only a path that is there becomes one: the app asks the daemon about the
  paths a message names once, in one call, never on each frame. Lead chat looks on main first, then in
  the project lead's worktree. Run messages and review links look in the originating run's worktree,
  then on main. They never borrow a later run's copy. A path that was not there, or was only in a worktree, is looked for again when the
  chat or the tasks change, so a link follows its file onto main. In a started project, `http` and
  `https` links open in the app, in Preview for the project's server or a browser tab for another site.
  The system handles `mailto`. Other links outside the project stay text. A message's attachments are links too. Each agent's guide asks it to link a
  file it names as `[name](path:line)`.
- **v1 proposed (UI2)** A click on a file link opens it in a tab of its own, scrolled to its line, in a preview
  made for its kind. Its header names the path and where it was read from ("main at 1a2b3c4d", or "Product's
  worktree, as it is now"), with icon buttons that copy the path, show the file in its folder and open it with
  the system's app (on Windows through `\\wsl$`).
  - Code and text are highlighted, with line numbers; a long file scrolls without lag, and a line link marks its
    line. A large text file is read in parts, and the arrow under it ("Read the next part") reads the next.
  - Markdown is drawn as it reads, with a button that shows its source.
  - A thumbnail of each image a message names or attaches is drawn under it.
  - In Lead chat and run threads, successful file reads appear under the work summary even when it is
    folded. Images keep their full aspect ratio, fit the pane and open in the lightbox. Other files appear
    as compact links to their existing views. Each file appears once per summary. Files resolve in the
    worktree of the run that read them, with main as a fallback when the file or worktree is gone.
    Reading a rewritten image again updates its previews. Even a very thin image has a frame large enough to click.
  - A CSV or TSV file is a table with its header fixed, columns as wide as what they hold within limits, cut
    cells that show the whole text on hover, its row and column counts, and later rows read in parts.
  - An HTML page is drawn in the preview helper's web view with no network, with a button that shows its
    source. Where there is no web view, its source is shown with "Open in your browser".
  - Any other non-media file is a card with its name, size and kind and the open buttons, never its bytes.
- **v1 proposed (UI2)** One fullscreen lightbox over the whole window handles every media preview: images,
  animated GIFs, recordings, PDFs and videos. A click on any image link, thumbnail, inline recording, composer
  attachment, PDF link or video link opens it in this lightbox rather than in a tab. Images, GIFs and
  rendered PDF pages open centered and fitted to the window at any interface zoom, with floating icon controls to zoom around the pointer (also via
  wheel, pinch, `+` and `-`), pan by dragging without leaving the window, toggle fitted and 100% (`0` or
  double-click), step between gallery images or PDF pages (arrow keys or chevrons), open or show in folder, and
  close (Escape, close button or backdrop click). Videos play in the preview helper's embedded web view when
  available. Where there is none, a card says so and the lightbox's own buttons open the file or show it in its folder.
- **v1 proposed (UI2)** x100 never shows a credential file: a link to `.env`, a key or another credential path
  opens "x100 does not show credential files", and so does a link inside the tree that leads to one. A path
  that climbs out of the project with `..` or through a link is refused, and the refusal says why.
- **v1 proposed (UI2)** In the terminal interface a file link is underlined and can be selected. Enter opens text,
  Markdown (as its source) or a CSV (as a table) in place of the chat, at its line, and Esc goes back. An image,
  a PDF or an HTML page shows its kind and size, and `o` opens it with the system's app.

### Folders and Git history

This is in the desktop app. Nothing here changes the repository.

- **v1 proposed** Each folder in a file tab's path is a button, and the folder icon before them stands for the
  project. A click lists that folder where the file was read from: main, or the same agent's worktree. Folders
  come first. A folder in the list opens in place, the row above it goes back up, and a file opens in a tab of its
  own or, for media, in the lightbox. A submodule is listed and does not open. A very long folder says that only
  its first entries are listed.
- **v1 proposed** Credential files and folders are not listed. The list says how many it leaves out. A folder that
  is not in a worktree is refused there and is never shown from main instead. The same holds for a file or
  picture chosen in a worktree's list that is removed before it opens.
- **v1 proposed** For a file read at main, "main" and the commit under the path are links. "main" opens the Git
  history and the commit opens that exact commit. A project has one Git tab, which moves between the two and comes
  back after a restart.
- **v1 proposed** The history lists the commits main reaches, newest first, each with its short hash, subject,
  author and time. "Older commits" at the end reads the next 50, from the main the list began at.
- **v1 proposed** A commit shows its message, author, time, full hash and parents, the files it changed with their
  counts, and the diff of each. A click on a changed file goes to its diff, and a parent opens that commit. A merge
  is shown against its first parent, and says so. A long diff comes in pages. A binary, generated or very large
  file is named and says why its lines are not shown, and a credential file's lines are never read.
- **v1 proposed** All of it works from the keyboard. Tab reaches each folder and link. In a list the arrows, Page
  Up, Page Down, Home and End move and Enter opens. In the folder list Left goes up, Right enters a folder and
  Escape closes it. In a commit the same keys scroll, and Escape goes back to the history.

### Agents

- **v1** **decided (owner, 2026-11-28; changed by the owner's plan of record, 2026-12-05, section 15)** The project lead names each
  agent it delegates to for the work it does; there is no list of roles to choose from.
- **v1** **decided (owner, 2026-12-15)** In the app each agent's thread is a tab of its own, and there is no Agents
  page:

  > lets remove the agents page and instead add a subagent page type that represents a single subagent as a pane.
  > and to represent teh subagents for any given pane, lets add a new subagent indicator in the bottom right (in the
  > row of the current thinking block, but right-aligned instead of left) which says e.g. "3 <agent icon>", clicking
  > on this opens a popup of subagents that were used by the current agent thread (active + see more for the list of
  > the inactive ones), and clicking on one of them opens it in its own pane. this way, you can have any number of
  > subagent panes open

  This replaces the app's tree of runs, and with it the (x) that unselected a run (owner, 2026-12-15).
  - A tab holds one exact thread: one run, or one subagent a harness started inside a run. Any number can be open.
    Opening one that is open already shows its tab. A run's tab is named by its task's title ("Review of T-4" for a
    review run; **proposed (K6b)** "Lead" for the project lead's own run).
  - **Decided by the owner, 2026-12-15.** Lead and subagent panes share the conversation and composer.
    When the thread has a task, a one-line strip below the header opens that task. It stays in place as messages
    scroll. A task-bound run keeps its link even when finished. Lead shows its current assignment while it works.
  - The chat header uses the thread title. Expand a thread in the sidebar for its active subagents.
    The bot icon shows the number currently working. The count disappears at zero. Click for active subagents, then See more for earlier ones. Each opens in its own tab.
    A conversation lists its own children. A worker's pane has the same button if that worker has ever
    had a child, including on an earlier assignment. Each child opens its own run. A leaf has no button.
  - During work both kinds of pane show elapsed time and an expandable description of the current
    activity. A shimmer marks live work unless reduced motion is on. A queued request shows why it waits.
    Use Ctrl+V, Cmd+V or right-click Paste to attach a clipboard image. Its name appears in the draft,
    and removing the preview also removes the matching placeholder.
  - The run header names the agent, and its icon opens the account, model, effort and state. A parent arrow returns from a harness subagent
    to the run that started it. The raw terminal is offered only for a run that has one.
  - **proposed** A link to an agent that has no run yet shows Tasks. Escape leaves a run's tab open.
- **v1** **decided (owner, 2026-12-05; plan of record section 19.2; owner, 2026-12-10)** In the terminal interface
  the Agents tab is execution and the Tasks tab is planning. The Agents tab is the lineage of runs as a tree that
  starts at the project lead, expanded at first. Each node is a run, under the run that delegated it, named as a
  run's tab is in the app, with its state as a word and a dot. A node with runs under it folds and unfolds, and
  stays as it was left until the program closes. In both, a task's row in the Tasks tab opens the task.
- **v1 (UI3)** Each thread keeps its own draft, files and destination when switching or closing tabs.
  A subagent created inside a harness has no separate x100 inbox. Its composer says “To parent” and sends
  to the agent that started it. When that parent is Lead the same question and answer rules apply.
  Direct messages to workers appear with their files in the thread that receives them.
  Each attached file has a remove button. A worker's composer always sends to the agent. To comment
  on the task, click the task strip at the top of the pane. Its discussion has a separate text field.
  Sending a message leaves the worker's saved model alone unless the builder changes the selection.
  A message to the run's task goes to the task named by that run, including an earlier run. A send in progress
  can finish after the run closes. A successful send clears the draft and preserves edits made during the send.
  A failed send leaves the draft and its destination available for retry.
  The project lead's run opens the Lead chat composer, keeping its draft and question
  target. A lead run with a bound task can still post a comment on that task.
  Text entered through an input method joins the draft when composition ends. If marked text stays after leaving
  the field, Finish composition keeps it in the draft for a separate send.
- **v1** Opening a run from the lead's chat (a subagent's row, a delegation's row or a link) opens it in a tab of its
  own, beside the chat (owner, 2026-12-15; see [The app window](#the-app-window)). In the terminal interface
  the same opening replaces the whole view with the run's thread, and Esc goes back through what was opened, to
  where it started. There is no split screen in the terminal.
- **v1** Any run or agent id written in a thread is a link that opens that run's thread (an agent's latest run),
  and a task's id opens the task. **proposed (K6b)** In the terminal interface, Enter on a message opens the first
  run or agent it names.
- **v1** The project lead chat, agent pages and task discussions share thread primitives. Messages can have
  attachments. Tool calls, thinking and linked subagent threads appear in agent conversations. Between two
  pieces of text, the agent's tool calls, thinking and x100's routine outcomes for its actions form one work
  group, closed by default. “Changed 2 files and ran 10 commands” includes x100 actions and tools.
  Opening the group shows changed files and any inline diffs supplied by the provider.
  Closing it hides the file paths and patches together. Expand a command for its arguments
  and result. Shell commands show the working directory and highlighted command. Internal tools use
  a short heading such as `x100 wait` followed by indented fields and multiline text. Links have a pointing hand on hover and each kind of project reference has a distinct icon. A builder message already shown as a bubble needs no duplicate input row. A hold, an approval, a denial, a merge, a question waiting for the
  builder, a live subagent and a turn that failed or was interrupted are never inside a closed group. A turn
  that ends normally draws no line, so work across turns of one run reads as one group until text or another
  run comes between. The reader can scroll back through previous runs in place. Each run starts with its reason
  and time. (Owner, 2026-12-08.)
- **v1 (owner, 2026-12-11)** At the top level of a thread, the lead's chat and a run's thread in both clients,
  every run of two or more rows between messages folds into one group, so a thread reads as events, then
  messages, then events, and never two groups in a row. A group is closed by default and says what it holds in
  one line. In the app a click reveals one chronological list of commands, actions, thoughts and inputs.
  An input between two commands appears where it arrived. Opening details keeps the clicked row in
  view so another click closes it, even for long output. An ordinary failed command keeps the group neutral and shows its failure inside.
  Critical failures stay red. Each row opens on its own, a delegation
  or a subagent opening its run. The newest group of a run that is still working stays as it was left and its
  line counts on as rows arrive. **(owner, 2026-12-11)** Messages, open needs, held actions and
  direct subagent cards stand outside the groups. Warning, error and failed-turn text is shown
  without the terminal's colour codes. A lone row between two messages stays a row. A group opens on its own when it forms around a row the reader had open,
  or when two groups merge and either was open; once the reader closes it, it stays closed.
- **v1 (owner, 2026-12-15)** In the app's threads, the lead's chat included, a divider is a small block at the
  left with no rules beside it. The notices of how a run starts (its reason and time, its system prompt, a
  connection, a change of model) that follow one another join into one line in the order they came, such as
  "Woken by its inbox · 15 Dec 22:13:36 · system prompt · first connection on gpt-6.3-astra". A click opens the
  line on each notice's full words, the size of the system prompt included. Closed, the line is cut with an ellipsis
  where the column is narrow or zoomed. Open, every notice wraps. A run never shares a line with another run,
  and any other row between two notices keeps them apart: warnings, errors, failed and interrupted turns,
  compactions and capture gaps stay blocks of their own. A lone notice shows its full words. A line counts as
  one row of its group, and a line with no other row beside it stands without a group. The terminal interface
  keeps its dividers.
- **v1 (owner, 2026-12-11)** A thread has no foot. Its header names the run's state (running, waiting, ended or
  failed), or "waiting on N subagents" while subagents it started still work, and a partial capture is said on a
  line under the header.
- **v1 (owner, 2026-12-08)** In an agent's own thread, the project lead's chat included, messages carry no
  author name. The builder's messages are set apart by their place and colour. Reports have no extra
  heading. Task discussions keep each author's name.
- **v1 (owner, 2026-12-08)** Hovering a message in any thread of the app shows, in a line kept free under it,
  when it was sent with the full time in a tooltip: the time alone within the last 24 hours ("2:30am"), the date
  and time before that ("Dec 2, 2:30pm"), and the year too when it is not this year ("Dec 2, 2025, 2:30pm").
  Beside it a copy icon, with the tooltip "Copy", copies the message's Markdown source and turns into a check
  for a moment. Nothing moves when it shows. In the terminal interface the time, in the same form, is on the
  message's header line, and Ctrl-Y
  in the chat (`y` in a task or agent thread) copies the selected message through the terminal's
  clipboard (OSC 52) where the terminal takes it, and says so where it does not.
- **v1** A worker's composer addresses the agent by default. The builder can instead post on its run's task.
  In the terminal, `i` writes to the agent, `t` opens its task, `T` writes to the task and `w` shows what it
  waits on and the jobs it scheduled.
- **v1** **decided (owner, 2026-12-03; one thread per run across its leases by the owner's plan of record,
  2026-12-05, and the project lead's one run by the owner's answer of 2026-12-07)** Every run of an agent, and
  every subagent it starts, has a **thread**, which carries on across the run's leases:
  what it was given, what it thought and said, each tool call with its result, the subagents it started (each a
  link to a thread of its own, joined to the call that started it), and what x100 did about its actions (the gate's
  proposals and rulings, held actions, what was carried out, and landings), in the order they happened, like a
  session of Claude Code or T3 Code. All its context is in the thread: a person need not read terminal bytes to know
  what a run did. A thread whose capture is partial says so, and says how: a subagent whose call could not be told,
  a gap, or a harness that gives only a summary. Two runs of one agent on two tasks are two threads, and a run's thread carries on across its leases. **Built:**
  the builder's MCP server reads threads (`thread`, and the threads of a task at the end of `task`), the protocol
  carries them (`threads.list`, `threads.read`, `threads.subscribe`), a run's tab in the app and the Agents tab of the
  terminal interface show them as above, and a task's discussion lists the runs that acted for it. In the app each
  is the card the chat uses for an agent (provider logo with a status badge, name, state and time) and opens that
  run's thread in its own tab.
- **v1 (owner, 2026-12-17)** What a message or comment names is a link. A commit id, short or full, opens that
  commit, on an agent's branch or in a skills repository too. A skill's name opens the skill, and a number such
  as #2727 opens that event or signal from the log, each in a tab. A one-word skill name links only as code, and
  a number links when it is a signal or is 100 or more, so a list's "#3" stays text. An author's name opens that
  agent's thread.
- **v1 (owner, 2026-12-17)** A page shows what is needed first and keeps the rest one click away. An agent's
  thread and its tab show the provider's logo (a robot where there is none) with a status badge. A click on the
  logo in the thread's header shows its account, model, effort and state. A task's page and tab show a task icon
  with a status badge in the same way. Above the title is the task it belongs to, or "All tasks". The tasks under
  it are one row with their number, which a click unfolds. A recording shows its summary and picture, and its
  kind, machine, steps and file name follow a click on "Details".
- **v1 (owner, 2026-12-17)** Homebox, GitHub and GitLab are each one menu in Settings, which shows what is
  connected. Choosing a way connects it, and Disconnect is in the same menu. Making a key in the Homebox on this
  machine is still confirmed first.
- **v1 (owner, 2026-12-17)** A dropdown in Settings works from the keyboard: Enter or Space opens it and chooses,
  the arrows and Tab move, and Escape closes it and gives the focus back.
- **v1** The skills available to the project (from the machine-wide library, project overrides and shipped defaults) are listed with each skill's origin, revision, shadowing and any read-only assets. The builder reads and writes them with `x100 skills` and the builder's MCP server (`skills`, `read_skill`, `write_skill`).
- **v1** The terminal interface's Agents tab can list connections instead of runs: every live and warm connection in
  the project, with its agent, harness, model, effort, machine, state, how full its context is, and what it has cost.
- **later** Richer per-agent views: a live browser view for an agent driving a browser, an editor view with the
  file and line being changed.

### Waiting and scheduled jobs

- **v1** **decided (owner, 2026-12-01)** An agent waits on its inbox: `wait` names nothing, and anything that
  reaches the inbox ends the wait and wakes it, whether a worker's report on any of its tasks, a reply or a new
  message from the builder, a comment, a decision on a held action, the end of a merge or a job it scheduled.
  Every client shows a wait as "Waiting on inbox", with its deadline. A waiting agent spends nothing.
- **v1 (builder, 2026-11-28)** On Claude Code and Codex an agent keeps its session while it waits: what reaches
  it answers its `wait` inside the same turn, with no new turn, start pack or branch update. While Codex works,
  x100 sends direct builder messages and comments from the builder or supervisor on the running task
  straight into the turn, even during a shell command. A message to the lead in a different conversation
  waits for its own turn. A private reflection stays separate. Both Codex logins and API keys support this.
  Claude Code in a terminal gets the steer with the result of its next tool call, and elsewhere with its next x100
  tool result. A wait that begins with a steer still unread returns for it. If Codex refuses a steer, x100 can give it on the next x100 tool result, including a held wait. Steering
  leaves the command, its worktree and any permission request alone. A stop ends the running turn.
  **proposed** A wait that has heard nothing for four minutes says so and is called again.
  After half an hour of nothing the turn ends and the next item starts a new one as before. Stopping a running
  turn is owned by the builder's Stop turn (`agents.interrupt_turn`) or task cancellation (`task { cancel }`), never by
  `comment`. An agent that handed its task on can wait in it for the report.
- **v1** **decided (owner, 2026-11-28; reworded with the inbox wait, 2026-12-01)** A `wait` while something
  already waits in the inbox is over at once: there is nothing to wait for, and what is there comes to the agent
  straight away. The turn has waited, so it never counts as one without progress.
- **v1** Agents schedule jobs: wake themselves or an agent below them at a time or on a repeat, or delegate a
  task on a repeat ("run the smoke tests every morning"). The builder asks the project lead for one.
- **v1** Jobs scheduled and fired show in the Log. The builder asks the project lead to cancel one. The cancel button
  went with the table removed from the agent's view, and has no home yet.

### Specs

- **v1** Specs are Markdown files in the project's repository, under one folder that is a project setting
  (`spec_dir`, `specs` by default; x100 itself keeps its specs in `docs/`). A spec item is a heading. A link to it
  is `path#anchor`: the path from the repository's root and the anchor GitHub's slug of the heading, with `-1`,
  `-2` after a repeated heading. An anchor that is a code, such as `#prd-12`, also finds the heading whose text
  starts with that code followed by `-`, `:`, a space or nothing ("PRD-12: Signup"), so a link outlives a reworded
  title; it never finds "PRD-120". A link is stored as written. **(Owner's plan of record, 2026-12-05, section
  19.2; folder setting, owner, 2026-12-08, Q4.)**
- **v1** Agents edit spec files like any file in their checkout, and the edits land through the ordinary review
  and merge. The guide says the specs are the project lead's to change; other agents propose a change in their
  report. The project lead may write or change a spec file in its own checkout and commit it on its branch before
  it raises the task that links it; the spec lands on main with that task's merge. There is no spec tool.
- **v1** A project with no spec file yet needs none to start: while the spec folder on main and on the project
  lead's committed branch holds no Markdown file with a heading, a top-level task needs no link.
  An agent can load `x100:specs` for the current rule and heading links. Once a spec file exists, every top-level task links a heading.
  **(Owner, 2026-12-09.)**
- **v1** Specs say what the project is and must do: its business goals, product capabilities and architecture,
  never a single task or the act of importing or setting up the project. Tasks carry open work, build status and
  verification notes. After opening an existing folder, the builder may ask the project lead to inspect the
  repository and write project-level specs as ordinary work.
- **v1** The Specs tab, in the app and in the terminal interface, lists the spec files at main's head with their
  headings, each heading's anchor and the tasks that link it, and links main does not have under their task. A
  file opens in its own tab, rendered as Markdown, in the app, and as text with its headings marked in the terminal.
  A task's links open it at the linked heading, and a task marks a link whose heading main does not have. The builder's MCP
  has one read-only `specs` tool over the same list and text.
- **v1** Discussion of a spec happens on a task that serves it or in the project lead's chat; a spec has no thread
  of its own. **(Owner, 2026-12-08, Q7.)**
- **v1** The project's `specs` setting turns specs off. Then the Specs tab and task links are hidden, a task takes
  no links, a top-level task needs none, and the files stay as they are in the repository. A task keeps its links
  while they are hidden. Turning it on again shows them as before. A change reaches each agent's tools at its next
  lease, and both clients' settings say so.
- **later** The builder edits a spec directly in the app.
- **later** The builder turns tasks on and off per project, as specs are (owner, 2026-12-09).

### Tasks

- **v1** Tasks form a tree tied to the specs. **Decided (owner, 2026-11-14 and 2026-11-17; the links are
  `path#anchor` headings of spec files under the owner's plan of record, 2026-12-05, section 19.2; no link needed
  while the project has no spec file (owner, 2026-12-09)).** In the owner's
  words: "high-level epic size task like new product surfaces consisting of multiple story/flow size tasks",
  and "I want tasks to represent meaningful work that is either directly related to a spec or is a subtask or
  descendant of a task that is related to specs". Tasks track work, and any task at any level (epic, story or
  subtask) can link one or more spec headings as `path#anchor`. A task at the top of the tree is an epic and must
  link at least one spec heading while specs are on and the project has a spec file. While the spec folder on main
  and on the project lead's committed branch holds no spec file (a Markdown file with a heading), a top-level task
  needs no link, so a new project's first task is never blocked. Under an epic are stories, a flow or a surface each, and under
  a story the tasks its lead gives workers. Only the top two levels have names; the tree is as deep as the work. A
  task that names no spec and has no parent is refused, naming the spec files there are. A link is checked when it
  is written, against the caller's committed branch and then main, and refused with the nearest headings when
  neither has it, saying to write the heading in that file in the caller's checkout, commit it on its branch and
  raise the task again; the spec lands on main with the task's merge. A link whose heading later goes is shown as missing and is never refused afterwards.
- **v1** Small steps of an agent's own work are progress on its task, not tasks. A short answer to the builder
  opens no task: the project lead decides, for each message, whether it is answered in the chat, joins work under
  way, or opens new work, and only new work makes a task (the owner: "it shouldnt be one task per user
  message", "dont pollute task space").
- **v1, decided (owner, 2026-11-28; the coordinator's default of 2026-11-17)** No message of the builder's is
  dropped: every one gets an answer, a thanks too, in a few words. A project lead that stops without writing anything to the builder or taking the message up as work is woken again with a
  reminder, as many times as a stalled task is nudged; then the chat tells the builder that the project lead ended its
  turns without answering, so they can ask again or read the Log. That notice is all: the daemon never opens the
  request as a task. A message that asks nothing, one that says "No reply needed", never counts as unanswered. A card the builder answers is a message too. A project lead that ends its turn in `wait` after a
  message or a card answer it has not replied to is reminded the same way, whatever work it holds: a progress note
  and a `wait` are no answer.
- **v1** The builder communicates with the team in three modes: comments on work items (epics, stories or tasks,
  routed to the owner), comments on evidence (which share the thread with their task), and the project chat with
  the project lead. Every task has a thread holding its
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
  collapsable, and drillable (to see the thread/leave comments)". The desktop table has no header. A coloured dot before each title
  shows its status. All statuses, including Done, are shown at first. Task rows do not have Stop buttons. Any branch collapses and opens, and a collapsed one
  keeps its roll-up and says when something under it needs the builder. Clicking a task opens it in
  a tab of its own: what it asks, its spec links as `path#anchor` (each opening its file's tab at the heading),
  its comments with inline attached evidence, recordings and reports in order, and a box to leave a comment. The
  terminal interface shows the same with keys. How each status shows, and the rest of the how, is in
  `ARCHITECTURE.md`, "The roadmap", and is **decided (owner, 2026-11-28)** as built in R6b.
- **v1** The Tasks tab filters, searches and changes form. **Decided (owner, 2026-12-16).**
  Search stays on the left. The filter button just before the view picker offers status, assignee,
  level, priority, size, ancestor, spec and date. Applied filters can be cleared individually.
  Tasks raised by the agent answering a thread show the thread title as their source.
  In the terminal, the counts for a branch come before its source, so a long title cannot hide them.
  Table, Timeline, Chart and Kanban share search and filters. Kanban groups cards by status and opens
  the task when clicked. Clicking an open menu's button closes it. The timeline opens in By task.
  Children sit underneath their parents. A parent spans its own work and all descendants, including
  completed and filtered-out children and work on other agents. By worker shows collapsible lanes.
  Planned work appears after now, urgent first. The timeline scrolls sideways.
  The chart stacks the tasks the filter passes by the status each had at the end of each bar, over 24 hours, 7 days,
  30 days or the project's whole life, the bar's length following the range. The agents' `task { search }` and the
  builder's MCP `tasks` take the same filter (owner: "give task filter and free-form search functionality to agents
  in both MCPs"), and MCP `tasks_over_time` reads the chart's numbers.
- **v1** Every agent raises tasks with `task { raise }`. The builder can also create tasks directly over MCP or ask the
  project lead through project chat. An agent's own structured progress goes to `task { update }` (text-only progress
  notes become a comment on the task), and a bug or follow-up it finds goes into a task it raises or to its delegator via
  `message`, `comment` or its `report`.
- **v1** Use `task { search }` with `status: ["open"]` to find a planned task's roadmap number and id, and
  `task { search }` again to check for a duplicate before raising one: it filters by words (in the title,
  description and comments), status, assignees, parent, any task above, spec, priorities, sizes, levels and when a
  task was opened, across every state, as the Tasks tab does. `task { read }` reads one task in full by id or number. The project lead can
  call `task { cancel }` anywhere, a task's reviewer on its own tasks, and other agents in a branch they hold or
  where they hand out the task. A cancel takes the Open and Pending tasks under it, with a reason that stays in
  the Log and task details; a duplicate names its survivor ("duplicate of T-270"). Numbers keep their original
  opening order, including cancelled tasks. A cancelled task stays in the roadmap as Cancelled, with any
  assignee, report and evidence it had, folded away with finished work.
- **v1** A task may carry a **size** from 1 to 5 (PRD-115, owner request): an estimate of the amount of work, how
  uncertain it is, the back-and-forth it will need and what it depends on. 1 is very simple (a contained change
  with one obvious way to do it), 2 simple, 3 medium, 4 complex and 5 very complex, which is split into stories
  before work starts; the five lines are written once, in `x100_core::size`, and the tool descriptions and the
  project lead's and leads' instructions quote them. Whoever raises or delegates a task sets its size (`task { raise }` and
  `delegate` take an optional `size`), and only its delegator, or the builder, changes it later: an agent with
  `task { size }`, the builder with the `tasks.set_size` call or MCP's `set_task_size`, each with a reason. A
  change by anyone else is refused, and so is a number outside 1 to 5. Each set and change is an entry in the
  task's timeline with who made it and why. The size shows next to the priority in the task lists of agents' start
  packs, in MCP `tasks` and `task`, and in `task { read }` and `task { search }`; the desktop and terminal badge ("S3") is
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
  task and optionally to the report post that attached them. A worker attaches evidence with `add_evidence`,
  `record_evidence`, or directly on `report` (`evidence: [...]`) so the report and evidence arrive in one
  notification. An agent can also use one `comment` with text, file ids and an optional `status` of
  `done` or `failed`. Images on a done comment count as evidence. Set `contains_evidence` to include
  every attachment, including logs, even without a status change. The thread shows the author's name,
  the comment and its files together, then a separate line for each actual status change. A first
  `viewport` recording step can set the browser size for desktop or narrow-screen evidence. When a worker reports a new app or a
  feature for one as done, x100 has a short recording of it working on the builder's machine, made with a headless
  browser, and keeps it with the task. A report on work that changed what a person sees is refused until it has
  one, unless the agent says why it cannot be recorded. The Review run of the report is told which
  recording it has, or why there is none, and the project lead's report on the builder's task carries the same.
  Recording needs Google Chrome or Chromium on the builder's machine; without one the agent is told what to
  install and reports why there is no recording.
- **v1 (owner, 2026-12-02)** A reviewer sees the work, and the work shows it covers the ask. **Decided by the
  owner:** "Let reviewers see the work: makes sense, we must fix this urgently." A file converter once passed two
  reviews while turning non-Latin text into "?" and dropping images and tables: its lead could not find the
  worker's branch from its sandbox and accepted on the worker's word, and the project lead re-ran the worker's own
  happy-path tests.
  - The report on a task reaches its reviewer with its merge request: the branch, the reported commit, the
    commit it shares with main, and up to 12 files with their lines added and deleted, the rest counted. The
    reviewer reads the whole diff, a page at a time, or any file at that commit with `read_merge_request`, for a
    task it delegated or one under it. Its sandbox's git reads the same commit by its id (`git show`, `git diff`,
    and `git worktree add --detach <dir> <commit>` to run it); another agent's branch is not shown there by name.
  - A completed report carries its coverage: each requirement of the ask as the worker breaks it down, and every
    spec heading the task links (`path#anchor`), each met or not, how it was checked, and what shows it (an
    evidence item, or a command and its result). A report that leaves out a linked spec heading is refused, naming
    its `path#anchor`; one with an item not met goes, and the reviewer sees what is not met first. The builder's `task` shows the
    same. "The worker should check its own work and record one or more pieces of evidence that indicate all areas
    of the request are covered."
  - Reviewers are told to read the merge request before they accept, check the coverage against the ask and the
    spec themselves, send back any required item not met, missing or without evidence, try a hard case
    themselves when the work is risky, and refuse a diff that deletes work outside the task's scope. Before
    they accept they open what the work produced: for a page or an app, its recorded evidence and the page itself,
    served from their checkout of the reported commit and used as a person would; for code, the diff and its tests run
    (2026-12-10: in the Fourier end-to-end run the lead accepted a quiz 48 seconds after its report, and every
    question listed its right answer first, which one look would have shown). Work a
    reviewer cannot see is an x100 blocker for the builder, never a reason to accept. Nothing refuses an accept
    made without a read: the owner said not to overanchor on it.
  - **decided (owner, 2026-12-10: "Reviewer raises it to you")** A Review run that cannot see the work tells the
    builder directly, as a card in the lead thread, without a verdict; the builder has it look again or reviews
    the task itself.
  - **proposed** The Review run says it with `cannot_see { task, what }`. The task stays In review, and the
    builder gets one item in `inbox`, with the task, the Review run and the reviewer's words, and one card in the
    lead thread. While the builder holds it, the Review run is not nudged or replaced for its silent turns, and
    its delegator gets no stuck-review notice. The builder answers with one call: `look_again` (protocol
    `tasks.look_again`), and the same Review run gets a new input saying the builder fixed what it could not see,
    with the builder's note, and goes on to its verdict; or `review_report` (`tasks.review`), and the builder
    decides the task itself. The delegator's `Reviewed` then says the builder decided it.
  - Leads are told to keep the builder's wait short (2026-12-03, the efficiency loop, agreed with a second model
    family): start an independent evaluator at the same time as the build, preparing its own inputs and checks
    while the build runs; build with at most two workers at first, along clean boundaries, one owning the shared
    parts; collect findings into one repair batch per worker and verify the integrated result once, reopening only
    for a failure of the ask, lost data or a serious regression. Workers run focused checks while working, the full
    suite once before reporting, and bound every whole test command.
  - Whoever writes a task's ask or a spec requirement (the project lead, and leads) is told to name the inputs that make
    it hard: for text, non-Latin scripts, emoji and right-to-left; for documents, embedded images, tables, links
    and nested structure; empty, very large and corrupt inputs; whatever else fits. "Instruct agents that create
    tasks (project lead and maybe leads in the future) to consider and specify edge cases."
- **v1 (owner, 2026-11-17)** Review before merge. The builder can see what a task changed before it reaches the
  project's main branch: the diff, the checks that ran with their output, and the evidence. A comment on a line
  of the diff goes back to the worker that wrote the line, which answers it. Approve lands the merge exactly as
  it was reviewed; Send back, with a note, sends the work back down to whoever wrote the lines commented on, and
  it comes up again as a new merge to review. A merge waiting for review opens from its task's thread and from
  the dock.
  - **decided (owner, 2026-11-28; R7)** The review shows a page of the diff at a time; a binary file, a
    generated one (a lockfile, a minified bundle, or one `.gitattributes` marks generated) and one with more than
    2,000 changed lines are named with their counts, not shown. The writer of a line is found from the branches'
    history, through every merge of the tasks below, so a line written before a Send back still reaches its
    writer; where that cannot say, the comment goes to the task's owner, which passes it on. A removed line can be
    commented on too, and the comment goes to the agent whose task removed it.
  - **decided (owner, 2026-11-28; R7 round 2)** The task shows where the reported work
    stands: reported and waiting for the builder's review, waiting for its check, its check could not run,
    landing, sent back, and Done only once its work is on main. **Decided by the owner, 2026-12-01:** every
    task's work lands on main as the review of its report accepts it (its Review run's since the owner's Q3
    answer, 2026-12-08), so a merge to review is one task's landing.
  - **decided (owner, 2026-11-28; R7 round 3)** An approval is of the change the builder read. If main
    moves while a merge waits, by a hand commit or another merge landing first, the approved merge is made again
    on it: when it carries the same change, the lines it brings and the three around each unchanged wherever they
    now sit, it lands on the approval given, and its task's thread says main had moved and by how many commits;
    when it carries another change, it lands nothing and waits for review again, in the dock, the review and the
    chat's card ("waits for your review again: main moved"), with its new diff.
  - **v1 (UI3)** Approval and line comments are available after the app reads a diff for the current candidate.
    A new candidate clears the line selection, comment draft, and Send back note. A successful Send back clears
    the note it sent and preserves any later edits. If the diff fails to load, the builder can read it again.
    The diff shows the candidate. Open current file takes the builder to the candidate run's worktree or main, with
    the source and fallback in its tooltip. Deleted and unavailable paths appear as text. Report links open
    their usual app targets. Full check logs open as files, and recordings open in the lightbox.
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

### Usage

- **v1 (owner, 2026-12-17)** The Usage tab, in the desktop app and the terminal, shows the project's total
  tokens, input, output and cache, and tokens per agent. Each token counts once. Neither client shows a dollar
  figure or a budget setting.
- **v1 (owner, 2026-12-19)** Usage also shows where the input goes by tool, so the builder can see which tools are
  worth making leaner. A tool result is read again, as cached input, by every later request until the conversation is
  compacted. A table by tool and one by shell program (the command's real program, with how many calls were piped
  through `head` or `tail`) give the calls, the tokens their results returned, the tokens later requests carried
  them for and that as a share of the project's input, sortable by each column, then the twenty calls carried most
  with agent, time, command, result and carried tokens, each opening its thread at that call, with the group
  holding it unfolded. An agent's thread has the same
  tables for that agent, behind the chart button in its header, and the terminal interface lists them under Usage.
  Sizes are estimates, about four characters a token, and the view says so. The builder's MCP server gives the
  numbers with `usage` and `by_tool`. This measures only; no tool changes.
- **v1** A project has one usage limit, a safety stop for the whole project and not a monthly fee. It is
  counted at list price inside x100, and a new project starts at $100. When it is reached, a card in chat says
  so and **Allow as much again** raises it by the old limit on top of what was used (Alt+u in the terminal).
- **v1** Nothing new starts once the usage limit is reached, and the project lead tells the builder.
- **v1** **Decided (owner, 2026-11-17).** Capacity, alongside usage: each login's usage windows (a subscription's
  five-hour and weekly ones) with how full each is and when it resets, the work queued because a window or the
  machine is short, with why and when it is expected to start, and the machine's free memory and disk against the
  floors below which no new agent starts. Also in the terminal interface.
- **v1** **Decided (owner, 2026-11-17).** x100 slows before a window is spent: past 90% no new work starts for a run
  that has not delegated, past 97% the project lead and runs that have delegated wait too, and work already begun runs to the end of the window. A turn that stops on
  a limit anyway moves its work to another allowed harness, or queues it until the time the limit names; nothing
  is retried in a loop. A limit that comes back on the same model before the reset it named counts toward the
  three connection failures that hold an agent for a while. **v1 (T-226)** The builder can release a window x100
  held wrongly with `x100 release-window` or the MCP tool `release_window`. The window then reads as unknown
  until its harness reports it again. When the window resets, queued work starts in order: work in flight, the project lead, runs that have delegated,
  then the rest, urgent before normal before later as the delegator marked them. The thresholds are settings.
  "Runs that have delegated" replaced the leads by the owner's plan of record (2026-12-05) and the Sonnet check's
  change 11, adopted by the owner on 2026-12-08.
- **later** An estimate of what per-task model choice saved against running everything at maximum effort. The
  website's figure for this is invented.

### Log

- **v1** Every action by every agent, newest first: who, when, what. Includes connection choices and handoffs, jobs
  scheduled and fired, agents started, files added or removed, deploys and settings the builder changed. The rating
  of the builder's first message is dropped (owner's answer Q8, 2026-12-08).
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
- **v1 (owner, 2026-12-16)** An agent reading `read_log` skips successful routine network traffic,
  including the harness's own model connections. Failures and decisions remain visible.
- **v1** **decided (owner, 2026-12-25)** The first time an agent sends something to a private address, such as a
  router, a file server, a container or a company's own server, x100 asks the builder, and says which address the name
  leads to. An approval holds for that name at that address, for the whole project, from then on.
- **v1** A network request that the rules let through at low risk is one event in the record, with how it
  ended. Every other action is recorded step by step: proposed, rated, allowed or held, decided, and carried out
  or failed.

The Log opens on Compact outcomes in the app, terminal and builder MCP. Show housekeeping adds
only warm-period scheduling and cancellation, checkpoints, context reports, turn charges and branch
refreshes. Audit shows every raw row. User jobs, lease transitions, failures, notices and
decision-model charges remain in Compact. The terminal Log uses `h` for housekeeping and `a` for
audit; `x100 log --housekeeping` and `--raw` select the same views.

### Preview

- **v1** An agent that starts a server for the builder makes it reachable on the builder's machine, at an address
  on 127.0.0.1 that nothing beyond the machine can reach, and records the command and port as the project's
  preview launcher. When the server stops (for example after a daemon restart), opening the Preview tab starts it
  again on the project's main branch automatically, and the toolbar offers Restart.
- **v1 (owner, 2026-11-14)** The development build shows inside the Preview tab, and the builder can click,
  type and scroll in it. Above it are Back, Reload, Restart (when a preview command is known), the page's address
  and "Open in your browser". Another tab or another project hides it. The buttons are icons, named by their
  tooltips. This needs the preview helper, which uses
  WebView2 on Windows and WebKitGTK on Linux (X11). Without the helper, or on a system it does not run on yet,
  the tab says why, with "Open in your browser". **decided (owner, 2026-11-28)**
  On Linux pages open in the builder's own browser unless the builder installs `libwebkit2gtk-4.1-dev` (it needs `sudo`),
  which the helper is built against.
- **v1** With no server or recorded preview command, a static build in the project's folder (`index.html` at its
  root, or in `dist`, `build` or `out`) is offered, and opens in the tab.
- **v1** **decided (owner, 2026-12-15: "open inside of the app" and "browser (for a server/URL link)")** A click on a
  web address, in a message, a document, Infra or Preview, opens the page in a browser tab: Back, Reload, its address
  and "Open in your browser" over the page, shown by the same helper. The project's own preview address shows the
  Preview tab instead, at that page. The tab is named by the page's title.
- **v1 proposed (UI3)** A web page is a stranger. It reaches nothing of x100's and no file of this computer, gets no
  permission (camera, microphone, place, notifications), and downloads nothing; a refusal is said over the page. A
  link that asks for a new window opens another tab, and only after a click. Sign-ins are kept in x100's own profile
  folder and nowhere else. An HTML file, a static build and a video keep nothing and stay within their own folder or
  server. On Windows a page can still ask the builder to pick a file, as a browser does: the web view has no way to
  refuse it.
- **v1 proposed (UI3)** Four pages at most stay loaded. The one shown longest ago is let go, and loads again at its
  address when it is shown. While a page has the keyboard, the app's shortcuts do not reach the app.
- **later** A view of the running app the project is building, with two selectors: which app (a project may
  hold several, for example a website and a dashboard) and which version (In development, Staging,
  Production). Versions not deployed yet are disabled.

### Infra

- **v1** Hidden from the tab bar when the project has no Homebox link or non-local environments. When linked or
  provisioned, shows the project's remote environments and deployment state.
- **later** A live map of the infrastructure the project uses: providers as regions, services as tiles,
  connections between them, and a live metric per service. The website shows Cloudflare, Neon, AWS and Stripe
  as an example. Agents do the provisioning through the builder's own cloud accounts.

### Environment HTTP

The builder can add, edit or remove an API capability on a project environment from Settings or
the builder's MCP. It sets the API's base URL, allowed routes and methods, and can select a vault
credential by reference. Agents on an active task discover the capabilities they can use with
`environments` and make requests with `env_http`. The daemon sends the request and keeps the
credential in the vault and the proxy.

The builder approves production writes from the held actions list, which shows the full effective
path, query, headers and body with sensitive values masked. Staging writes wait at the default gate level. A call that
can change development is allowed at that level. Reads are identified by the API's configured
endpoints. Production responses show only approved fields and headers. The task and its run thread
show the operation, ruling and outcome. If the daemon stops during a write, the task records an
unknown outcome and the builder checks what happened upstream before another write can start.

### Upgrading x100

- **v1 (owner, 2026-12-16)** Starting with 0.1.0, a daemon upgrade keeps your projects, settings,
  tasks, files and conversation history. You can keep working without resetting or rebuilding the logs.
  Update the app and daemon together.

### Settings (per project)

- **v1** All toggle switches across Settings use monochrome white when turned on.
- **v1 (owner, 2026-11-28)** The foot of Settings, in the app and in the terminal interface, names x100's version
  and build in the same words, such as "x100 0.1.0 · build e313f776cd85". The version is set once for the
  whole workspace in the root `Cargo.toml`. The build is the id a client
  and a daemon compare before they talk, so two builds of one version are told apart.
- **v1** Project name (Intent is no longer shown in Settings), Archive project, and Delete project. Archiving hides
  the project under the sidebar's collapsible Archived section with a Restore button. Deleting asks for
  confirmation and lets the builder select the scope of deletion: local x100 state (skills, specs, linked files,
  worktrees, and project-only vault credentials) is removed while the source folder stays; optional checkboxes
  (unchecked by default) clean up remote Homebox infrastructure and delete the remote GitHub repository first.
- **v1 (owner, 2026-12-16)** Open the model picker in project chat, then Ask me about. Choose
  Nothing, High risk only, Medium and up, or Every decision. This applies immediately across the
  project. It keeps the selected model and draft. Escape first dismisses the choices.
  Desktop Settings puts model accounts and services together under Integrations. Sandboxes
  combines the machine-wide isolation switch with project paths, variables and build disk.
  The code directory, project budget, post-merge command, effort range and delegation limits
  stay out of this view. Existing values still apply.
- **v1** Harnesses x100 may use: lists only configured harnesses, one row per harness and account rather than per
  model, with a toggle to allow or turn off each account. An allowed account brings every model its harness
  reports it offers, so no setting names a model. A new project allows every local login x100 finds, and no API
  key until the builder allows it. Turning one off hands the work of any connection using it to another. A `+` button connects additional Claude Code, Codex or Antigravity accounts, each with its own
  local login directory or vault API key, so multiple subscriptions or keys can run with seamless handover.
- **v1** Effort: one range for the whole project, Low to High by default (owner, 2026-12-09), which the builder sets in
  the terminal interface and MCP `change_setting` (`projects.set` with `effort`). Every task's effort is
  clamped into it (owner's plan of record, 2026-12-05, section 18.1 point 1; agents have no ranges of their own, and the project lead
  no longer sets any).
- **v1** Delegation bounds: Delegation depth (`max_delegation_depth`, 4 below the project lead) and Open children
  per run (`max_open_children`, 32), each 1 or more, set by the builder in the terminal interface and MCP
  `change_setting`. The project lead cannot change them (owner's plan of record, 2026-12-05, section 15.1 point 1).
- **v1** Code Mode (experimental): a project setting, off by default, for Claude terminal connections. On, they
  start with Claude Code's experimental Code Mode (`CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1`), where the model writes
  one script that calls several tools in one step instead of one tool call per request, so the builder can measure
  its effect on tokens, time and load. It is in Settings in the app and the terminal interface as "Code Mode
  (experimental)" and in MCP `change_setting` as `{"code_mode": true}`. It applies to connections started after the
  change, and to every start and resume of one, since a session resumed without it moves to the ordinary tools for
  good. The chat shows the script as one row and each call it makes as an ordinary tool row. Claude Code does not
  offer Code Mode through a gateway (`ANTHROPIC_BASE_URL`), so a connection with a custom base URL starts with the
  ordinary tools and Claude Code says so on its screen.
- **v1** Credentials and vaults: one global vault (shared across projects) and per-project vaults. Add a secret to
  the global vault or a project's vault, limit the hosts it may reach and the commands that may receive it, and
  replace or remove it. Values are never read back; workers inspect available placeholder references (`ref_...`),
  names, vault scope, allowed hosts, and allowed commands via `list_secrets`. A reference works in a request's
  headers, not in its address or body.
- **v1** Two-tier project settings: operational Tier 1 settings (`name`, `intent`, `preview`, `remote_repo`) can be
  updated by the project lead via `update_project_settings`; security, approval, budget, sandbox, and review
  guardrails remain builder-only.
- **v1** Remote repository: a per-project toggle (`remote_repo`, off by default), controllable by the builder in
  Settings and by the project lead through `update_project_settings`. Turning it on for the first time creates
  a private GitHub repository through the connected `gh` integration and pushes `main`; turning it off pauses
  synchronisation while keeping the recorded repository, and turning it back on reuses that repository. While on,
  x100 automatically fast-forward pulls `main` on project open and before merges into `main`, and automatically
  pushes `main` after a merge lands. Homebox and other cloud deployments require `remote_repo` to be on; to deploy
  to Homebox, the project lead enables `remote_repo`, calls `upsert_homebox` (or `deploy`) to register or update the
  project in Homebox and read back its environments and URLs into the project's `Environment` entities, and then
  deploys.
- **proposed (owner asked for it, 2026-12-20)** Work on GitHub: a per-project setting, the builder's alone and off by
  default. While on, a task is linked to a GitHub issue and its accepted work waits in a pull request until it is
  approved, then lands on GitHub's main. When the other machine has been silent for a set time, a review by a fresh
  agent on this machine is enough, and the other machine reviews it when it is back. A task shows its issue, its pull
  request and what it waits for. Two machines can divide one repository's issues, and each works only on those it has
  claimed. Comments from accounts the builder has not listed are shown and never acted on. See ARCHITECTURE, "Working
  on GitHub".
- **v1** Decision models: a Harnesses-style list of configured decision model providers (Gemini Decision 1, OpenAI's
  Decisions API, or TypeSafe AI's Jev). One or more providers can be added with `+`, toggled on or off
  independently, and configured via a settings cog shown on hover to the left of the toggle (to adjust confidence
  threshold, replace the API key, or remove the provider). The active enabled provider rates the risk of actions no
  rule covers, routes cold turns, the project lead's first included, within the project's effort range, suppresses wakes on FYI-only worker comments that
  mention no one, auto-retries flaky merge checks once before failing the merge, and backs the `classify_batch`
  tool so agents can classify batches of items in parallel without burning frontier tokens. With none enabled,
  unruled reads go through, unruled writes are held, triage defaults safely (no effort override, comments wake,
  failed checks do not auto-retry), and `classify_batch` returns an error explaining that no decision model is
  connected.
  - The rating of the builder's requests, and its decided paragraph (owner, 2026-11-28; R5), are dropped (owner's
    answer Q8, 2026-12-08).
- **v1** Review controls whether merges wait for the builder, the check command, its time limit and
  network access. Editing these fields preserves the check directory, which is hidden on desktop.
  - **decided (owner, 2026-11-28; R7)** Until the builder chooses, which merges wait follows Ask me about
    as it did before: the merge into main at Medium and up, every merge at Every decision. Once chosen, the choice
    alone decides. The check runs on the files the merge would make, in a sandbox of its own with no credentials,
    thirty minutes unless the builder sets another limit. One that fails sends the work back to its assignee, the
    worker itself for a worker's merge, with the end of its output; one that runs past its limit or cannot start
    waits for the builder as a card in the project's chat, with the end of what it printed and Check again.
  - **decided (owner, 2026-11-18)** The check runs before the merge into main, unless the builder chooses "every
    merge" beside the command. **Decided by the owner, 2026-12-01:** every task now lands on main, so the check
    runs before every task's landing, one run of the suite per landing, and the worker whose landing fails it is
    told why.
  - **decided (owner, 2026-11-28; R7 round 2)** A pass on the same files is not run again. A project's landings
    are checked one after another, and two checks run at a time on the machine; a check that holds a landing
    says since when on its task.
  - **proposed (R12, for the owner to confirm)** The whole of what a check printed, up to 64 MiB, is one of the
    project's files. Select its name under the check in Review to open the full log in a file tab, where a test
    that failed early can still be found.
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
- **proposed (2026-12-18, #5)** The release pipeline: an ordered list of stages, each with a name, a command,
  the environment it runs in by purpose (development, staging or production) and whether it needs the builder's yes.
  Only the builder sets it, through the builder's MCP `change_setting` as `{"pipeline": [...]}` or with
  `x100 pipeline add` and `x100 pipeline clear`; an empty list clears it. Stage names are unique and `after-merge` is
  kept for the after-merge command. A project with an after-merge command reads it as its first stage, named
  after-merge, and nothing changes for it; a project without one has no stages until the builder sets some. The
  builder's `settings` and `x100 pipeline` show the stages in order. Running the stages is not built yet: today a
  stage is only kept and shown. Architecture: [Release pipeline](ARCHITECTURE.md#release-pipeline).
- **v1 (owner, 2026-11-17, R12)** The project's sandboxes: host paths every sandbox of the project shows
  read-only, such as a toolchain and its package cache, the variables every command there is given, such as
  where that toolchain is, and how much disk each agent's build may take. Only the builder sets them.
  - **proposed (R12)** A path that is, holds or sits inside a place credentials are kept (`~/.cargo` whole, for
    cargo's registry token, `~/.git-credentials`, `~/.ssh`, `~/.config/gh`, a harness's login, x100's own data),
    or the project's own folder, is refused; so is a variable x100 sets itself or one whose name says it holds
    a secret. The paths and variables reach every agent's sandbox and the check command's, and
    take effect at an agent's next turn. With a build room set, a connection of the project starts only while the
    disk has the daemon's floor free and the build room again for it and for each of the project's live connections;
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
- **v1 (owner, 2026-11-17; objective removed (owner, 2026-12-09))** When the project lead reflects by itself:
  after the builder's task is accepted, and on a schedule the builder sets. Each is on or off.
  - **decided (owner, 2026-11-28; R2; objective removed (owner, 2026-12-09))** A new project has reflection after
    an accepted task on and no schedule. The schedule is every 6 hours, daily, or off, the choices this document
    listed before R2. A project stored before R2 has both off, which is what it meant then.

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
  - **proposed** It shows every setting `daemon.set_setting` takes, under Agents and connections, Usage windows, The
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
  - **proposed** Running connections without a sandbox asks before it turns on, on this page and in a project's
    Sandbox part alike, and turns off without asking.
  - **proposed** Connecting a decision model, Homebox or GitHub takes a key or a sign-in, so each stays a part of a
    project's Settings tab, which the page names and opens. In the app those parts and the Sandbox part are headed
    "for every project", since what they change is the daemon's. The decision model's threshold, running without
    a sandbox and desktop notifications have a control there too; both read and change the one
    setting.
  - **proposed (builder, 2026-11-28, PRD-80)** The builder's MCP server reads them all with `daemon_settings`, in
    the same words, with the decision models connected and whether each is on, and changes one with
    `change_daemon_setting`, by name and typed value or back to its default; a connected decision model is turned
    on or off there too. Each change is the builder's, as from the app. A switch that asks first, such as running
    without a sandbox, is never turned on by one call: the first is refused with the question and a one-time
    code, and only a later call that gives the code back turns it on. Connecting or removing a decision model
    takes its key and stays in the app. No agent tool reads or changes any of them.

### The benchmark

**v1 (owner, 2026-11-17)** x100 ships with the runner of its own benchmark, so anyone can repeat the numbers that
say whether its teams climb better than a lone agent or a team that never changes (`docs/BENCHMARK.md`).

- `x100-bench run` runs one arm of a task to its budget: solo (one agent outside x100), a fixed team, or an
  evolving one. `x100-bench report` writes one HTML page with every arm's curve of best score against dollars,
  its area, final score and plateaus broken, the team at each round, and everything the operator did.
- **proposed (2026-12-09)** The runner, not x100, scores the project's main branch each time the team comes to
  rest and tells the project lead the score in a message.
- **proposed (R4, 2026-11-18)** The first task is the product build: Shelf, a book-lending app scored by 25
  user flows played in a browser. Runs on the fake harness cost nothing and check the runner; runs on a real
  provider are the pilot, which waits for the owner. **decided (owner, 2026-11-28; objective removed (owner,
  2026-12-09))** The pilot spends at most $150 and runs with no decision model connected.
- **proposed (R4 round 2, 2026-11-19)** A pilot plays a suite the owner holds outside every git checkout:
  `--pilot` refuses the public one. The solo agent never holds the provider's key and reaches only what an x100
  agent may, and the report lists every way it still differs from the x100 arms.
- **v1 (owner, 2026-11-17)** Team changes between rounds by the project lead itself, where the builder allows it (see
  [Automatic reflection](#automatic-reflection-and-evolution)).

### Bring your own tools, agents, stack, O/S

- **v1** x100 runs the agent harnesses the builder already has, each as a connection, on the builder's existing logins,
  subscriptions included. Each such connection runs in a terminal of its own, which the builder sees by opening its
  run: from any link to it, from the icon before Pause in the app for the project lead's, or in the terminal
  interface's Agents tab. First targets are Claude Code, Codex and Antigravity. Others, including a custom
  harness around any LLM, plug in through one harness interface.
- **v1** Agents use the builder's own tools and accounts: git hosting, cloud, databases.
- **v1** Runs on the builder's operating system. `ARCHITECTURE.md` says which come first.
- **page only** The fifty-odd logos are illustrative. They are not a list of integrations to build.

### Runs and handoff

- **v1 (PRD-83)** The builder's model and effort pick in chat stays in force for the project lead until the builder
  changes it. A delegator can give each task an ordered list of model and effort pairs with `delegate.models`.
  Include an entry for another allowed harness so a task can fail over when the first runs out or fails.
- **v1** For original images, agents first try a managed Codex subagent with `delegate.image_generation`
  set to true. It needs a Codex login the project allows, on the picked model when Fix subagents is on.
  It waits for room if the login is busy. The subagent checks for `image_gen`, saves the images in its
  working directory and reports their paths. A missing login or tool or a failed generation is a blocker.
  Agents never ask for a key, switch to a paid fallback or silently substitute stock images.
- **v1 (owner, 2026-11-29; changed by the owner's plan of record, 2026-12-05, section 18.1 point 1, and the owner's answer Q2,
  2026-12-08)** With no list or once it is exhausted, a child targets one tier below its delegator's: Mid under
  Top, Small under Mid or Small. There are no manager and leaf roles to tell apart. The router
  looks across every allowed harness for the cheapest eligible model at the target tier (the newest of those at
  one price), then steps down one tier at a
  time, then steps up to the nearest higher tier that fits. The Log explains the tier and any fallback when a
  connection starts. For difficult architecture, security, concurrency or merge work, a delegator can
  explicitly choose stronger models. The builder can ask for Opus on all subtasks, and delegators apply that
  instruction with per-task lists and pass it on to the agents they delegate to.
- **v1 (owner, 2026-11-17, asked 2026-11-14; the rating dropped by the owner's answer Q8, 2026-12-08)** The project
  lead's model and effort fit what the builder asked for. Its model is the builder's pick in the chat, or else the
  router's cheapest compatible model, as for any agent, and its effort the decision model's triage of its turn,
  clamped into the project's effort range. Three decided paragraphs stood here (owner, 2026-11-17 and 2026-11-28,
  and R5's scale): the decision model rated the builder's first message and each new task of the builder's for
  difficulty, the rating chose the project lead's tier and effort, and the scale was easy, medium, hard and very
  hard. The owner dropped the rating.
- **v1** When a connection fails mid-task (it crashes, hangs, or its provider fails), x100 starts a compatible one,
  from another provider if need be, under the run's next lease, which carries on from where the work stood. The agent, its task, its files
  and its history are unchanged, and the Log says what happened.
- **v1 (T-210, owner, 2026-12-01)** A connection failing never fails the work. The agent whose turn failed is told
  how, in the daemon's own words, and which items it is redoing. A connection that could not start at all (a broken
  worktree, a full disk, a program that would not run) is told to the agent's delegator at once, since the agent
  cannot mend it. After three failures in a row the agent is held, keeps its task, and has a card in the project's
  chat with the last error; it is tried again when something new reaches it, and by itself after a
  wait that starts at the cool-off and doubles up to an hour.
- **v1 (owner, 2026-12-01)** Infrastructure never fails a task. An agent that waits for room for a connection past its
  deadline (a day past when it was expected to start, by default) keeps its tasks and goes on waiting: it
  starts by itself once capacity returns, and a card in the project's chat shows it with the reasons
  until then. A worker queued behind a weekly usage limit loses nothing.
- **v1 (T-211, 2026-12-01)** Nothing sits stuck silently. A watchdog looks over each project when something
  could have become stuck and tells the delegator who can act (`parent_of`, else the project lead), in one inbox item, most urgent first: a report it
  has not reviewed (failed, or with nothing under it still going) after an hour, and an agent waiting for
  room an hour past when it was expected to start, or held after its connections kept failing. A delegator is not
  told the same thing again for four hours, but is told at once of anything new. Each of these lengths is a
  daemon setting. A paused project, or one where nothing is stuck, hears nothing. Where agents review only finished
  work, a lead still at work four minutes after its last part came in is told to report what it has, and an agent
  whose part is the only one still out is told that the others are in.
- **v1 (T-226, 2026-11-30)** A model that refuses a turn's prompt as longer than its context window ("Prompt
  is too long") is not a usage limit or a provider failure.
  - Nothing is held or cooled off.
  - The next connection prefers an allowed model with a larger window. Without one, it gets a shorter prompt: half of
    the start pack's changing part and of the turn's inbox items. So the same model never gets the same prompt
    twice.
  - After three refusals in a row, the agent is held as for any three connection failures; its task stays with it.
  - The first turn carries the builder's message, a worker's assignment or a reviewer's report
    once. The trace separates the stable system prompt, initial context and current input. A wake gives
    the agent a short summary of the task, progress and outstanding work. It can read the full task and
    discussion with `task` and `thread`. The longer role guide, specs, recent activity and delegation options
    are available through `load_skill`. The full model list, examples and transcript stay out of the prompt.
  - A turn's inbox items take at most a quarter of the model's window, and never more than 60,000
    characters. What does not fit waits, unhandled, for the agent's next turn, which is told how many wait.
- **v1** x100 keeps every connection's context under half its window. Before an agent's next turn, a connection past
  that share is compacted, or, where its harness cannot compact or compacting leaves it past the share, replaced
  by a new connection that carries on from the progress note. A wait held open in a turn past the share ends the
  turn. The Log shows each of these in one line, with the share the context was at.
- **v1** x100 also hands work to a new connection on purpose: when a task's effort changes, or when the builder turns
  off the connection's harness or model.
- **v1** The builder has no control that replaces or stops one connection. Work moves to a new connection only by
  a takeover or a planned handoff, and the builder stops work with Stop and Start again.

### Control everything from anywhere

- **v1** One machine runs the agents. The design must not block the items below: the app is a client of a local daemon
  from day one.
- **v1** An agent can run a command on another machine over SSH, for instance a Mac that builds an app. The builder
  adds the machine in the terminal interface, compares and confirms its host key's fingerprint, and grants it to a
  project with a purpose and a starting directory. Commands run as the builder's account there and no sandbox contains
  them.
  - Such a command is medium risk at least, staging is high, and production always waits for the builder. The builder
    can set a higher floor for a machine.
  - The approval card names the machine, its purpose, the directory and the command. The thread shows the command as one
    block with the machine, the directory, each output stream and how it ended. When x100 cannot tell how it ended, it
    says that.
  - A command with a name runs in the background for up to a day. Pausing or stopping the work, withdrawing the grant or
    stopping the daemon ends the commands on the machine.
  - A changed host key stops everything there until the builder confirms the new one.
- **proposed (2026-12-23)** A phone pairs with the daemon by scanning a QR code from `x100 pair`, once the builder
  has turned the gateway on with `x100 gateway on`. It then follows projects, chats, decides held actions and
  stops work, over an encrypted connection to an address the builder chose. It cannot change settings, read
  credentials or give the agents a folder. `x100 devices` lists phones and revokes one.
- **proposed (2026-12-27)** The phone app's "Waiting on you" lists what waits in every project. A tap opens one with
  its full text: approve or deny a held action, approve a merge or send it back with a note, run a check again, resume
  a project, or open the chat for a question. What a phone may not settle says so. A merge opens its changed lines,
  and a tap on a line sends a comment about it to the task.
- **proposed (2026-12-28)** The phone app creates a project by name or from a GitHub or GitLab repository, and opens
  its chat. A project of a folder on the machine is made on the machine.
- **proposed (2026-12-28)** In a project the phone shows the lead's chat by conversation, the tasks, the agents and
  their threads, the commits, the specs and the token usage. It sends messages with a model and effort, stops a turn,
  pauses and resumes the project, comments on a task and changes its status or priority. It follows the phone's light
  or dark setting unless told otherwise.
- **proposed (2026-12-28)** A phone sends photos to a project's lead, from the camera or the phone's library, up
  to eight with a message and with or without words. The chat shows them, and a tap opens one whole. Other files are
  sent from the machine.
- **proposed (2026-12-28)** Phone notifications are off until the builder turns them on. The phone then asks the
  daemon about every 15 minutes while the app is closed, and tells of what newly waits and of new messages from a lead.
- **later** The same project, in step, on more than one device. A message typed on a phone appears on the
  laptop at once.
- **proposed (2026-12-28; decided as a later feature by the owner, 2026-12-15)** Several machines: each runs its own
  projects, and they are linked once with a code from `x100 computers link`. A phone paired with one shows the projects
  of all of them, and makes a new project on the one the builder picks. Nothing is copied between machines, and a
  project can be reached only while its machine is on. Revoking a phone on one revokes it on all.
- **proposed (2026-12-28)** Agents find and write to agents of other projects, on the same computer or a linked one.
  The other agent sees who wrote and that it was not the builder.
- **later** The desktop app and the terminal interface show the projects of linked computers too.

### Stay in the loop, or out of it

- **v1** Classifiers label every action an agent is about to take with a kind and a risk level.
- **v1** A git fetch or clone over HTTPS is a read at low risk from any remote. A git push to any remote is high
  risk, so at "High risk only" it waits for the builder: x100 never pushes an agent's work itself. A code host's
  other writes, such as opening an issue, are medium risk, and a delete there is high.
- **v1** The "Ask me about" setting decides which actions wait for the builder. The rest go through.
  If you change it while the decision model is assessing a local command, remote command or outgoing request,
  the new setting applies to that decision.
- **v1** A waiting action shows what it is, why it was flagged, and Approve and Deny.
  A remote command shows the machine, directory and command. Its risk line says "remote command"
  unless the classifier identified a more specific action.
  - **v1 (owner, 2026-12-08)** Held actions, held merges and the project lead's questions share one stack, shown
    one item at a time in a dock between the chat and the box the builder writes in. It is in the lead chat of
    the app and on the Chat tab of the terminal interface, and it holds every agent's items, oldest first. The
    Held tab is gone.
    - The dock reads "Approval", "Merge" or the question's header, then "N of M" (also "1 of 1"), with arrows to
      move between items and a fold that is kept for each item. A new item never replaces the one on screen: it
      only raises M. When the item on screen is settled, here or by MCP or the other client, the item that followed
      it shows, or the one before it if it was the last.
    - An approval card says who wants to do what, links the task and the agent's thread (in the app, each opening in its
      own tab) with the time it began, shows the exact request in a box, and says how risky it is and why it
      was flagged. A merge has Review, Approve and Send back; any other action has Approve and Deny. The
      buttons are disabled while a decision is on its way, and come back with the error if it fails, so the builder
      can try again. An action already settled elsewhere leaves with no error. A request of more than about 4,000
      characters shows its first 2,000 and its last 2,000 characters, even when it is one line, and says how many
      are left out. In the app each button names its key in a tooltip.
    - The dock normally takes at most two fifths of the chat's height in the app, and of the body in the
      terminal interface. Its header and buttons stay fixed and the card between them scrolls (in the
      terminal interface Alt+PgUp and Alt+PgDn). In a short desktop window the dock can take just over
      half the chat. Scroll through the request to reach the decision buttons. Fold the dock to one row
      to see more of the conversation. The task link, subagent count and box to write in stay in view.
    - Keys. Alt+Y approves and Alt+N denies, or sends a merge back (Option on macOS). Both are ignored for one
      second after an item comes on screen, so a key meant for the last item never decides the next. Alt+Up and
      Alt+Down move through the stack. Alt+Y and Alt+N do nothing while the card is folded. A digit chooses an option of the question on screen when the box to write
      in is empty (in the terminal interface an option number and Enter). In the app the box must also have the
      keyboard and hold no file, and a digit is ignored for one second after a card that came on screen by itself.
      The second press of a double click decides and answers nothing. In the app one press of Alt+Y, Alt+N or a digit
      decides one item: a key held down does nothing more until it is let go, and a held digit is not typed either.
    - In the app, while New project, Settings or a file opened large is over the chat, it has the keyboard. Tab and
      Shift+Tab stay inside it, and Escape closes it whatever was last clicked in it.
    - A message the builder writes answers the question on screen. While an approval is on screen it goes to the
      project lead as an ordinary message and the approval stays held.
    - In the app a draft, its text and its files, keeps the question it was begun for. A line over the box names it:
      "Answering Shipping · 1 of 2". A question with no header is named by its own words. Only two things move a draft:
      "Answer Carrier" on that line, and the reply arrow beside a question in the chat. The arrow also opens a folded card.
      Moving through the stack, the project's orb and a card leaving the dock show another card and move nothing.
    - A click on an option, or its number, sends that option alone as the answer to its own card. The draft stays,
      with its files, even when it was for the same question.
    - When the draft's question is answered, the line says "Already answered: Shipping". Sending is refused, and
      the line turns red, until the builder picks "Answer Carrier" or "New message".
    - "New message" is shown whenever a card is open, with or without a draft. It makes the box write an ordinary
      message and leaves the question open: the line says "Separate message, not an answer" and a digit is typed,
      not chosen. "Answer Carrier" switches back. The choice is for one message only: after one is sent the box
      answers again.
    - Once the daemon records an answer, from this app, the terminal or MCP, the card, its "N of M" and the
      "Answering" line leave, and an empty box is an ordinary message again. Another card keeps its place in the
      count.
    - A sent draft leaves the box once the daemon has taken it. Text edited and files added in the meantime stay. A
      send that is refused keeps the draft and what it answers. If the connection drops first, the app says the send
      is not confirmed, not that it failed, since the daemon may have taken it.
    - In an agent's own thread a held action keeps its "held for you" block, with an "Open in chat" link that
      shows it in the dock. The lead's own chat has no such link, since the dock is below it.
    - A question's post in the chat puts its header, the question and each option with its description on their
      own lines. Once it is answered, the app keeps only the question, marked "Answered", and the answer is the
      builder's own message, with its files and without the `free-form:` that is stored with typed text. A line over
      it says which question it answers: "Re: Which day should we ship?". The terminal
      interface says "Answered: <the option or the text>" under the question.
    - Not part of this: always allowing an action, a note with a denial, and the project thread's own record rows
      for other agents' holds. Approve and Deny are the only decisions.
- **v1 (owner, 2026-12-10; K6c)** What waits for the builder and is not in the dock is a card in the project's
  chat, which the daemon writes into the lead thread when the need arises, in time order with the rest of the
  chat. The dock keeps held actions, merges to review and questions. A card is written for: usage limits reached,
  agents stuck (an agent nothing allowed can run, a task reported failed that its delegator has not reviewed, an
  agent that has waited too long for room, whose work is never given up for it, an agent whose connections kept
  failing, named with the last error and when it is tried again, a project lead that stopped without answering,
  a review that cannot see what it reviews), a harness that needs the builder (no login, its program gone, a key
  or login still refused after a quarter of an hour of the daemon's tries, which says to sign in again, as
  `/login` in Claude Code, or a login refused for payment, written at once), work the builder stopped, a paused
  project, a run after merge that failed, and a merge whose check could not run. The project lead is told of a
  failed run after merge too, with the end of its output, so it can have the code fixed.
  - Each card says what it concerns and since when, and carries what the builder can do: Review, Send back,
    Check again, Look again, Cancel, Allow as much again, Look at the agent, Start again, Resume, Run it again.
    The daemon tries a blocked harness again by itself, and the first try that works settles it (the owner's
    decision of 2026-12-02). A block that belongs to a login (a refused key or payment, or no login) holds
    every harness on that login, so
    every agent passes it over at once and there is one card for it; a login refused for payment is tried again
    each hour, or at once when its login files change. A harness card is written in every project it holds up
    and settles in all of them together.
  - When the need ends, by a button, by the MCP, by the other client or by the daemon itself, the same card
    changes in place: it loses its buttons and says how it was settled, by whom and when, such as "Resumed by
    you · 14:02" or "Cleared by x100 · 14:10". A card that is open is never written twice. **proposed (K6c)**
    How a card says it was settled follows from what settled it: starting work again, resuming, raising the
    budget, running after merge again, answering the project lead, looking again, checking again, or a review
    of its task that accepts, sends back or discards it. Anything else, such as a setting changed or a need
    that ended by itself, reads "Cleared".
  - A review verdict stays a one-line progress row in the chat, not a card.
  - Work that clears by itself has no card, though a harness the builder turned off is among its reasons: work
    queued for a usage window, the machine's room or a cool-off; Usage shows it.
- **v1 (owner, 2026-12-10; K6c)** The terminal interface's projects list counts the open cards and dock items
  ("2 open"), and `x100 waiting` lists them across projects. The desktop shows a
  notification for each card or dock item added while the app is open, except for the project the builder is
  looking at; desktop notifications are turned off on the daemon settings page.
  - **proposed (K6c)** In the terminal interface a card is a row of the chat: Enter on it does its first action
    that opens something (Review, Look at the agent), and Alt with a letter presses a button:
    Alt+A approve, Alt+X cancel, Alt+B send back, Alt+L look again, Alt+G check again, Alt+S start again, Alt+R
    resume, Alt+M run it again. The card's row names its keys.
- **v1 (owner, 2026-12-15)** Clicking the yellow desktop status orb scrolls the chat to the oldest open card
  that still needs attention or opens the dock when only dock items need attention. Clicking the spinner
  or project name selects the project. A harness card has an Acknowledge alert button. The open card stays in chat and
  shows that it was acknowledged. This device remembers that choice for this project across restarts and
  retries with the same reason. For a login refusal, this also holds when the project switches between
  connections on the still-blocked login or allows it again.
  A change of reason or a block after recovery needs its own acknowledgement, including when it happens
  while the app is closed or disconnected. A payment alert names
  the account, for example "the login at ~/.codex was refused for payment (out of credit or HTTP 402)", gives
  the recovery steps and states the hourly retry interval.
- **v1** The builder pauses and resumes a project, from the pause/resume icon button at the top right of its tab bar
  (P in the terminal interface, `x100 pause` and `x100 resume`). While paused, no turn starts and nothing that
  would start one fires; a turn already running ends by itself. The builder can still read, comment and answer,
  and what is said waits for the resume. Resuming carries on where the project was, with nothing failed or nudged
  for the time it was paused. No reflection starts in a pause: a scheduled one comes once after the resume, and
  what another trigger would have reflected on waits for the next reflection. Reflect now says the project is
  paused.
- **v1** The builder stops a task or agent via the terminal interface (S) or CLI (`x100 stop`); in the desktop app,
  Stop buttons are omitted from a run's tab and the Tasks view. Every connection working under a stopped target ends at
  once, its work stays on its branch and in its worktree, its delegator is told, and it waits until the builder
  starts it again, which the same agents do. **proposed (K6c)** Stop everything, on the daemon settings page (X twice on the
  terminal interface's projects list), pauses every project and ends every connection at once; resuming a
  project starts it again.
- **v1** **decided (owner, 2026-11-28)** Pause, stop and what needs the builder stand as built in R8: a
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

- **v1 (owner, 2026-12-06; K2-A)** One skills library per machine, plus per-project overrides, in git repositories
  under the daemon's data directory. Resolution prefers a project override over the machine library over a shipped
  default. Agents load skills by name with `load_skill`, and each load records the resolved origin and commit
  revision. Per-agent notes, scratchpads and memory compaction are removed (clean slate).
- **v1 (owner, 2026-12-06; K2-A)** Built-in skills ship with x100 and are seeded into the machine library on daemon
  startup. The project lead can load `executive-summary` on demand, alongside the other skills (`build-and-verify`,
  `design`, `brand-kit` with read-only starter templates, `brand-voice`, and the two orchestration skills below).
  Seeding adds missing built-ins, refreshes
  unedited built-ins when shipped text changes, and leaves any builder-edited built-in untouched.
- **v1 (owner, 2026-12-06; K2-B)** Two more built-in skills, both on demand, for any agent that delegates:
  `orchestrate-plan` and `orchestrate`. The first decides whether splitting work pays (one agent, plus an
  independent review, when the serial work is short, the modules are coupled or the write sets overlap) and, if it
  does, writes a plan graph: nodes with a goal, an acceptance command, the paths each owns, the resource classes it
  needs together, an estimate and a budget, and edges between them, under limits for concurrent nodes overall and
  per class. A node may name skills (`skills: [design, build-and-verify]`) that its child run loads first. The
  second runs the graph: it claims the ready nodes the limits allow, critical path first, starts each as a child
  agent, records the outcome only for the current attempt, settles unfinished attempts after a crash before it
  repeats any work, and re-plans when a node fails twice, the estimates slip or the capacity changes. The plan and
  its state live outside the project's checkout, so a clean-tree test cache keeps working and nothing is committed by
  accident. A small checked helper program does the bookkeeping, so the agent never edits state by hand.
- **v1 (owner, 2026-12-06; K2-A)** Skill assets are read-only files materialized by the daemon and mounted into every
  sandbox at `/x100/skills/<skill>`. Project skills cannot replace shipped assets or confer permissions.
- **v1** Reflect now. On request, the project lead reads the log and the signals of the work since it last reflected,
  across all leads and workers, then improves project skills, writes new project skills, and proposes changes to the
  team. **decided (owner, 2026-11-28; R2)** It runs beside the project lead's other work and is refused only while
  another reflection is open. Its report stays on that task, including when it fails. It never answers a chat message.
  Before R2 it waited until the project lead had finished the builder's task.
- **v1 (owner, 2026-11-17; objective removed (owner, 2026-12-09))** Outcome signals. x100 names what reflection
  learns from: a report sent back, work redone, an action the builder denied, a correction or steering comment
  from the builder, and cost against the effort stated.
  - **decided (owner, 2026-11-28; R2; objective removed (owner, 2026-12-09))** How each is read, from what already happened: work sent back, redone after
    a failed merge; the builder's message after the project lead's report as a correction, and one while the project lead works
    as a steer; a comment from the builder on a task or a file; a task that cost over twice what is usual at its
    effort. And four more beside the owner's list: work that failed, a report with no evidence, a connection
    taken over after a crash, and work accepted first time. An agent's page and a task's row show them.
- **v1 (owner, 2026-11-17; objective removed (owner, 2026-12-09))** Reflection without a button. The project lead
  reflects by itself after the builder's task is accepted and on the builder's schedule, each a setting the
  builder can turn off.
- **decided (owner, 2026-11-28; R2; objective removed (owner, 2026-12-09))** How it reflects by itself: only when something was signalled since it last
  reflected. A reflection never comes before the builder: a message from the builder is answered, or taken up as
  work, while the project lead reflects, and a project lead that leaves it unanswered is reminded even while it reflects. "The
  builder's task" is the work the project lead takes up for the builder, not each story under it, so a question answered
  in a line starts no reflection. Each change it makes says which signals prompted it, and the Log shows why each
  reflection started and what it changed.
  Turning a trigger off stops it starting reflections; one it already started runs until the project lead reports it.
- **v1** Reflection commits project skill changes directly. The builder can inspect and revert each commit, or promote
  a project skill into the machine-wide library.
- **v1 (owner, 2026-11-17)** The project lead applied team changes itself where a project setting allowed it, and
  R3 decided how (owner, 2026-11-28). Both decided paragraphs are removed with the team (owner's plan of record, 2026-12-05, section
  15): every `delegate` mints a fresh agent or reuses one of the delegator's finished children, so there is no
  team to change.

### Maximum performance

- **v1** The interface and the backend are both Rust. There is no browser engine in the app's own interface.
- **v1** Measured, published figures for memory and CPU with a stated workload.
- **page only** The comparison with Orca and T3 Code. Its numbers are invented and must be replaced with
  measurements, or the comparison removed, before the page is published.

### Free, forever. Make it yours

- **v1** The source is public on GitHub under an open-source licence.
- **later** Settings for the app's look. Anything further is done by forking.

## What the website shows that is not a requirement

The website, x100.dev, has a scripted, interactive demo. Its details illustrate behaviour. The behaviour is
the requirement. These details are not:

- The Fernleaf scenario, its tasks, file names, costs, timings and project lead wording.
- File paths such as `shared/skills/` and `ui/theme.rs`, and skill names such as
  `deploy`.
- The worker names Backend, Frontend, QA, Research, Writer, Designer, Copywriter.
- The security examples (`ref_7f3a`, the Stripe and Postgres commands).
- All figures: gauge values, savings, token counts, "212 tests".

## Open questions

Product decisions only the owner can make. Technical decisions are in `ARCHITECTURE.md`. Other documents cite
these by number.

2. **What reflection may change without asking.** Answered by the owner's decision of 2026-11-17 (updated 2026-12-06
   when notes were removed): project skills directly, and team shape only with the builder's agreement
   unless the builder turns on "The project lead reshapes the team".

Questions 1 (which roles exist), 3 (sharing skills across projects) and 4 (the category's name) were decided by
the owner on 2026-11-28 and are stated where they apply: [Agents](#agents), [Automatic reflection and
evolution](#automatic-reflection-and-evolution) and [What x100 is](#what-x100-is).

The builder can enter and edit tasks directly, including while a project is paused. A new task can begin with just a title. Work assigned to the builder stays with that person until the builder changes it. A completed builder assignment records its evidence on main. The project lead sees each edit in its inbox at its next turn. A new task the builder creates for the project lead, not assigned to the builder, starts the project lead's turn when it is idle, or its next turn when it is at work; one created while the project lead waits on its team is given to it when the wait ends (owner, 2026-12-09).
