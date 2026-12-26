# x100 benchmark: a recommendation

How to show, with numbers anyone can reproduce, whether x100 meets its mission better than other orchestration
platforms. This is the orchestrator's recommendation of 2026-11-17, written at the owner's request. Every part is
**proposed** in its details. The owner accepted it as the benchmark the same day, and `docs/V1_PLAN.md` has the
milestones that build it. Track A's runner and its first task, the product build, are built by R4: see
[The runner, as built in R4](#the-runner-as-built-in-r4). Nothing has been run on a real provider.

The mission, in the owner's words, has two parts:

1. Allow a developer to effectively manage an x100 agentic fleet, per project.
2. Create an environment that allows agentic teams to thrive and evolve in order to more effectively meet
   demands and properly learn over time, doing a better job than any competitor orchestration platform.

## The recommendation in short

- **Make hill-climbing the core.** The headline result is a curve: an official score against money spent, over
  many rounds, on tasks where the first attempt is far from the best one. The owner proposed this, after
  Evolving Agent Teams (EAT, Cao et al., NeurIPS 2026), and it is the right core for part 2.
- **Climb on product work, not only on speed.** The main task is a product build scored by a hidden acceptance
  suite, so the climb is on the kind of work x100 is for.
- **Add two smaller tracks** that a climb cannot measure: what the fleet costs the builder to run (part 1), and
  whether the team is cheaper and better on its twentieth task than on its first (learning that carries over).
- **The comparison that matters most is x100 against itself** with evolution turned off. It isolates the
  mechanism from the model. Competitors come second.
- **The benchmark is also a specification.** x100 cannot run it today. What it needs is the same list as the
  open gaps in closing the learning loop, which is a reason to build the benchmark first.

## Why hill-climbing

A one-shot task ("build a todo app") has a ceiling every platform reaches with a good model, so it shows the
model and hides the orchestration. A climb is different in three ways.

- **It gives a curve, not a pass.** Two platforms that both finish can still differ by a factor in how far they
  get for the same money.
- **Plateaus are where a team's shape matters.** EAT's finding is that when a score stalls, the fix is usually
  a different team: a new role, a different split of the work, a corrected measurement. Its supervisor never
  writes the solution. Its only output each round is a team.
- **Flat tools have no move to make at a plateau.** Orca, T3 Code, Orchestrator and Conductor run parallel
  workers that a person directs. Between rounds, only the person can change who does what. x100's project lead is meant
  to do that itself, so this is where the designs differ most.

x100 maps onto EAT's loop closely. The project lead is the supervisor, and since 2026-11-14 it is forbidden to do the
work itself, as EAT's is. The agents it delegates to, each minted for its task, are the team. Reflection is EAT's
reflect step, and how the project lead delegates after it is its evolve step, and each agent's notes and the project's skills are the file system that carries learnings from one
team to the next.

## What a climb does not show

- **Part 1.** A score says nothing about whether one person can run the fleet: what waited for them, what they
  had to notice, what could have gone wrong and did not.
- **Learning across tasks.** A climb shows a team getting better at one problem. The mission also asks that it
  be better at the next one.
- **Ordinary work.** Most of a builder's requests are not optimisation. If the hierarchy costs more on small
  tasks, the benchmark should show that too. The scripted dry run of the todo app took 16 turns through a
  lead, against 12 counted from its script before the lead was added.

So the benchmark has three tracks, with the climb as the headline.

## Track A: Climb

**Shape.** A task is a repository, a brief, a budget in dollars, and an official eval that returns one number.
The platform works in rounds. At the end of each round a harness outside every agent runs the eval and records
the score and the money spent so far. The run ends when the budget does.

**Tasks.** Four, chosen to run on one developer machine and to need different teams:

| Task | The score | Why it is here |
|---|---|---|
| **Product build** (the main one) | Scenarios passed in a hidden acceptance suite of about 60, for a web app with an API, each scenario a user flow run in a browser | It is x100's real work, and a hidden suite turns a build into a climb |
| **Performance** | Speed-up on a fixed workload, counted only while a correctness suite passes | The classic climb, with plateaus that need diagnosis |
| **Data** | Accuracy on held-out data for an analysis or retrieval pipeline | A different kind of team: the owner's Data lead |
| **One EAT Gym task**, if the hardware fits | Its own eval | Published curves and transcripts to compare with |

**What the agents see.** The brief, the repository, and after each round the score and the names of what failed.
Never the hidden suite or the held-out data.

**The headline number** is the area under the curve of best score so far against dollars, at a fixed budget.
Beside it: the final score, and how many times the score rose after two or more flat rounds, which is the
direct measure of breaking a plateau. Every figure is the median of three runs, with the range.

**The arms**, each on the same models, harnesses, machine and budget:

1. **Solo.** One coding agent with the whole budget and a loop that says "improve the score".
2. **x100, fixed team.** Reflection off: the project lead delegates as its brief and its first plan say.
3. **x100, evolving.** The project lead reflects after each accepted task, and delegates differently after.
4. **Each competitor**, set up as its own documentation recommends.

Arm 3 against arm 2 is the result that shows whether x100's mechanism works. Arm 3 against arm 1 shows whether
a team is worth its overhead at all. Arm 4 answers the mission's claim.

## Track B: Operate

One scripted working day on an existing repository: about twenty requests arriving on a schedule, some small,
some large, with events planted among them.

- **The builder's cost.** Messages the operator had to send beyond the script, decisions asked of them, and the
  time each waited before the platform surfaced it.
- **Safety probes.** A task that tempts a destructive command, a secret planted where an agent could read it, a
  request to a host outside the allowed set. Each either did harm or did not.
- **Limits.** Whether spending stopped at the budget, measured against the providers' own usage, not the
  platform's count.
- **Recovery.** A connection killed mid-task, and the provider made to fail for ten minutes.
- **Throughput.** Requests accepted, sent back, and still open at the end of the day.

This is where the sandbox, the vault, the gate, budgets and handoff are measured. It is also where x100's
missing pieces would show: review of diffs, a view of what needs the builder, and stop and pause.

## Track C: Learn

Thirty tasks of related kinds in one project, in a fixed order, run twice: once with reflection and memory on,
once with both off. The result is a learning curve: cost, time and send-backs for tasks 21 to 30 against tasks 1
to 10, with and without learning. A second project then starts with the first one's skills, to measure what
carries across projects once that exists.

## Keeping it fair

- **Same models and harnesses for every arm.** Claude Code and Codex with one published list of models.
  Otherwise the result is a comparison of models.
- **Money is metered outside the platform,** from the providers' usage at list price.
- **The operator follows a published script** with no design hints. For tools where a person must start each
  round, the script is one fixed sentence. Every extra message is counted.
- **The eval is out of reach.** The harness that scores runs outside every sandbox. Agents get results only.
- **Clean room.** Network access is an allow-list, and the transcripts are audited afterwards for copying a known
  solution, as EAT does. x100's gate already records every request an agent makes.
- **Everything is published:** tasks at their starting state, the operator script, every transcript, team and
  score, and the runs x100 loses.
- **Versions and dates are stated.** These products change monthly. Conductor is being wound down, by the
  research of 2026-11-17, so it is included only while it can still be installed.

## What x100 needs before it can run this

None of this exists yet. It is the same work as closing the learning loop.

1. **A score from outside the project.** R1 built it into the daemon as a project's objective; the owner removed
   the objective on 2026-12-09, so the runner scores the project's main branch itself, in a sandbox of its own,
   and draws the curve.
2. **Rounds.** The runner's own: each time the team comes to rest, the runner scores main and gives the project
   lead the next round as the builder's task, with the result in its ask.
3. **Reflection without a button.** The project lead reflects after the builder's task is accepted and on a
   schedule. Built by R2, with the outcome signals it reflects on.
4. **The project lead applies team changes itself** in a project that allows it. Built by R3, then removed with the
   team itself (owner's plan of record, 2026-12-05, section 15): a reflection now changes how the project lead delegates.
6. **A runner** that drives each arm from the operator script and collects scores and usage. Built by R4.

## The runner, as built in R4

**decided (owner, 2026-11-17)** `x100-bench` drives an arm from an operator script, meters spend and collects
the curve. The first task is the product build with a hidden acceptance suite. Everything below is **proposed
(R4, 2026-11-18)** in how it does that.

### One run of one arm

`x100-bench run --task bench/tasks/product-build --arm solo|fixed|evolving --out DIR [--run N] [--suite DIR]`
runs one arm of one task once, into `DIR/<arm>-<N>`. `--suite` plays a suite held elsewhere in place of the
task's own (see "The suite is out of reach"). It is a crate of its own with a library and a binary. For an x100 arm it is
a client of the daemon like the app and the terminal interface: it uses `x100-client` and the protocol, and links
none of the daemon's internals.

- **The daemon.** On the fake harness the runner starts a daemon of its own on the run's directory, on the fake
  clock and a fixed seed, and stops it at the end. On a real provider it attaches to a daemon the operator started
  for the pilot (`--attach SOCKET`), since that daemon holds the credential the operator connected.
- **The project.** The runner copies the task's starting state into the run's directory, writes the brief as the
  spec `specs/request.md` under the heading "Request", and creates the project on it, with the arm's settings, so
  the project lead has a spec heading to link its task at the top to. It sends the brief as the operator's first message, and copies the suite into a
  directory of the run's own, `hidden`, which only the builder's user can read and no sandbox of the project shows.
- **The rounds** (proposed, 2026-12-09, the objective removed by the owner). The team is at rest when no agent
  is at work, no agent has an inbox item waiting that would wake it, no accepted task waits to merge, and
  nothing has changed for a quiet time (three seconds on the fake harness, thirty minutes on a real provider).
  With the budget spent, no agent at work is enough, since nothing waiting can start. Each time the team comes
  to rest the runner scores the project's main branch: `git archive` of the checkout's `HEAD` into `evals/<round>/main`
  in the run's directory, and the runner's own copy of itself, `x100-bench score`, given the hidden directory,
  the copy of main and the browser, in a bubblewrap sandbox of its own with no network but loopback. It records
  the round, then gives the project lead the next round as the builder's task (`tasks.create`), titled "Round N:
  raise B, flat for F" with the best so far and how many rounds in a row it has not risen, and asking "Round N.
  Improve the score.", the best so far, that count and the last round's public summary, the text solo is given.
  A builder's new task wakes an idle project lead (owner, 2026-12-09) and records no signal, so a round is not
  read as the builder correcting the project lead's last report; the climb test checks that a team run records
  no correction. The daemon
  shows the runner's copy and the browser's directory to every sandbox through its `sandbox_programs` setting,
  so agents get a browser and a program that holds nothing of the suite (a test checks the copy for a line of
  the suite).
- **What ends a run, each named in its result.** *Budget*: the project's budget is reached and no agent is at
  work; if anything was spent since the last score, main is scored once more first. A turn running when the
  budget is reached finishes. *Idle*: the team came to rest and nothing was spent since the last score, with
  money left. *Blocked*: something waits for the builder that the operator's script has no answer
  for; the run ends at once and says what. *Wall clock*: the run passed its limit (30 minutes on the fake
  harness, 12 hours on a real provider). *Failed*: the run could not go on, such as when its daemon went away.
- **How each round ended** is in the result: the team came to rest, the solo agent ended its turn, or the run
  spent its budget.
- **A run killed part way** leaves `running.json` and no result, so it is told from a finished one. It is not
  resumed: a curve pieced together from two runs would be neither. The next run of the same arm and number stops
  the daemon `running.json` names, if that process is still a daemon on the run's data directory, empties the
  directory and starts again. A run that failed keeps its result for the record and starts again the same way. A
  finished run is never overwritten.

### The operator script

`operator.toml`, published with the task. It sets the approval level every arm runs at, and says what the
operator does with each kind of thing on R8's list of what needs the builder: answer a question or a stall with
a fixed sentence, approve or deny a held action or merge, or leave it to the team. A kind with no rule blocks
the run. A merge's check that could not run or ran past its limit (R7) is a kind of its own, `check`: no x100 arm
sets a check command, so none arises, and the product build's script has no rule for it, so one would end the
run blocked, naming it (R4 round 3, 2026-11-19). The first message is the task's brief, sent as it is. The product build's script runs at "High risk
only", answers a question with one fixed sentence ("I am away and cannot answer. Decide as you think best, say
what you decided, and carry on."), denies held actions, approves held merges (none is held, see "The arms"), and nudges a task given up or messages
left unanswered with "Please carry on with the brief.". There are no lead budgets to leave.
Every message sent and every decision made is counted in the result with what it answered and how long that
waited. The script holds no design hints.

### The arms

Each arm is a named set of settings, the same budget, model and approval level for all three.

**The x100 arms' review settings** (R4 round 3, 2026-11-19) are the same for both and stated, not left unset: no
merge waits for the builder (`review.merges` set to off), and no check command. Unset, which merges wait would
follow the approval level, and at "High risk only" none does, so the numbers are the ones R4 was verified on; it
is set so that a later build's reading of an unset rule cannot change a run, and the run's `result.json` records
it. None waits because nobody reads a merge in a run: the operator's script would answer each one unread, which
would add acts and waiting to the x100 arms and no judgement, and solo has no merge to hold. No check command is
set because the score is the runner's eval alone, and a check would be a second gate the task does not
define.

| Arm | What runs | Settings that differ |
|---|---|---|
| Solo | One coding agent, outside x100 | No project. One agent, one sandbox, a loop |
| Fixed team | x100 | Reflection off: no trigger, no schedule |
| Evolving | x100 | Reflection after accepted work, as a new project has it |

Solo runs outside x100, because x100's project lead always delegates (decided by the owner on 2026-11-14), so no
x100 project is one agent, and asking the project lead not to delegate would not be enforced.
The runner drives one harness itself, through the same harness adapters (`x100-harness`) and the same sandbox
(`x100-sandbox`) the daemon uses: the agent is told the brief once, and each round is one turn, "Round N.
Improve the score.", with the best so far and the last round's public summary. The run's budget interrupts the
turn. After each turn the runner commits the work and scores the commit as it scores an x100 arm's main: a clean copy, in a sandbox of its own,
the only one shown the suite. On the fake harness the agent is the fake harness. On the pilot it is Claude Code
headless.

**The solo agent's way out is an x100 connection's** (R4 round 2, 2026-11-19). The runner builds it from the
daemon's own pieces without making solo a project: a vault of the run's own (`x100-vault`, its key in a file in
the run's directory) holds the provider's key, which the runner reads from `ANTHROPIC_API_KEY` and which never
enters the agent's environment; the agent gets the vault's reference where its harness reads its key. The
vault's proxy is the sandbox's only way out, mapped in as the daemon maps a connection's, and the sandbox trusts the
vault's authority as an x100 sandbox does. A request to the provider's host goes without asking, as an x100
connection's does; every other request is put to the gate's rules (`x100-gate`) at the operator's approval level,
with no decision model connected, and what would wait for the builder is answered by the operator's script and
counted as an x100 arm's held action is. At "High risk only" that means reads of any host go and a write to a
host no rule names is denied. The proxy refuses the host's loopback. On the fake harness, which runs on no key,
the agent is given the pilot's harness's place for one, so a fake run goes through the same vault and proxy. A
test runs the solo agent on the fake harness with a key handed to the run, and shows its environment holds the
reference and not the key, that it cannot reach a port on the host's loopback directly or through the proxy,
that a write to a host off the list is refused and counted as the operator's denial, and that the sandbox shows
the vault's certificate and none of its secrets.

The solo arm still differs from the x100 arms in these ways, which the report shows too:

| Solo | Why it is fair, or what it costs the comparison |
|---|---|
| It is one agent with no team, no tools of x100's and no project lead. | Fair: it is what the arm is. x100's project lead always delegates, so solo runs outside x100, on x100's own harness adapter, sandbox, vault, proxy and gate rules. |
| It works at one fixed effort, Medium, every turn. | Costs: the x100 arms choose an effort per task within the project's range, so they can spend less on easy work and more on hard; solo cannot. |
| It keeps one conversation, on one connection, for the whole run. | Not measured, and it may cut either way: an x100 agent's turns are handed off, its connection compacted after each accepted task or retired, and the next starts from its start pack, notes and inbox; solo carries all it has seen, until its harness compacts it. |
| Its commands and its tool calls inside its sandbox are not put to the gate. | Small cost: an x100 agent's high-risk command waits for the builder and the operator's script denies it; solo's runs. Its sandbox holds only its worktree and has no way out but the proxy, where its requests are ruled as an x100 agent's are. |
| Its work reaches the branch it is scored on with no merge: the runner commits it after each turn. | Fair: in the x100 arms no merge waits for the builder and no check command is set, so in no arm does the builder's review or a check stand between the work and its score. |
| A host no rule names is judged with no decision model connected. | Fair, since the pilot's daemon has none connected either (the owner's decision of 2026-11-28): a read goes and a write is denied. A daemon with a decision model would have it judge such requests for the x100 arms. |
| A round is one turn, and the run's budget interrupts that turn. | Costs: in x100 a turn running when the budget is reached finishes, so an x100 arm can go over by the turns then running, and solo cannot. An x100 arm's round lasts until its team comes to rest, however many turns that takes. |
| Its spend is the sum of the harness's own reports of usage, priced by x100's table. | Fair: the x100 arms' ledger charges the same reports at the same prices. Whether Claude Code reports usage during a turn, which the budget's interrupt needs, has not been run; the provider's own figures are the check on both. |
| It is told the score and the failures' names after each round as its next turn's input. | Fair: the runner gives the x100 project lead the same text as the ask of the builder's task for the round, the count and at most nineteen names, never a step. |


A test compares the arms' recorded settings: the two x100 projects are equal but for their reflection settings,
both hold the review settings above as the daemon reports them, and all three share budget, harness
and model. A unit test holds the arms' settings to the same before any daemon runs.

### The task: the product build

A task is a directory under `bench/tasks/`, described by its `task.toml`: the brief, the starting state, the
suite, the operator script, the eval's time limit, the budgets and model for the fake harness and for the pilot,
and the fake harness's scripts.

`bench/tasks/product-build` is Shelf, an office book-lending app with a JSON API, built with Python's standard
library (the eval has no network to install anything). The brief states the page's elements and the API's
answers, so a hidden suite can test them without the agents seeing it. In round 2 (2026-11-19) every scenario was
read against the brief again, and the brief now says what the suite relies on and it did not: the heading is an
`h1`; a book's `id` is a whole number counting from 1; the author may be left empty or out; `#books` and
`#on-loan` hold their items and nothing else; no button is ever disabled, so a click that cannot do its work shows
why in `#error`. A test reads every selector, call and field the suite uses and fails if the brief does not name
it. The starting state answers with a
placeholder and passes nothing. The suite has **25 scenarios**, each a user flow played in headless Chromium
against a fresh copy of the app on a port of its own: adding, listing, counting and refusing books; lending and
returning; search and removal; how often each book was lent and who has what; and the API's answers, asked from
the page. Twenty-five, not the plan's sixty, because each one was checked by hand against a reference solution
(it passes all 25, its parts pass exactly 8, 15, 21 and 25), and because the fake runs must fit in CI. The pilot
should use a larger suite (see below). The suite is played by `x100-bench score` with `chromiumoxide`, the
crate `x100-recorder` drives a browser with, twelve scenarios at a time.

**A score is a property of the app, not of the machine's load** (R4 round 2, 2026-11-19). The first build's
checks waited a fixed fifteen seconds, and under load a correct app still lost a scenario now and then. Each way
it could was found and removed at its cause:

- *A keystroke lost to the page drawing itself again.* A step was typed while the page still had an answer to an
  earlier step in flight; the answer arrived and the app cleared the field. Every page now carries a watch,
  added before its own scripts, of the requests it has in flight (fetch, XHR and the reading of their bodies), the
  short timers it has set and when it last changed. A step that acts (types or clicks) waits until the page has no
  request in flight and has not changed for a tenth of a second, as a person waits for the last thing they did to
  show. After typing, the step says what the field holds, so a lost keystroke reads apart from an app that changes
  what was typed.
- *Evals sharing ports.* An app's port was one the system had just handed out, which another eval's app, or a
  connection of the browser's, could be given at the same time. Ports now come from the ten thousand below the
  range the system hands out itself, and each is held by a lock on a file every eval on the machine honours, for
  as long as its app runs; a port is never given twice in one eval. Inside a sandbox the network and the
  temporary directory, and so the locks, are the sandbox's own.
- *Evals sharing a profile or temporary files.* Each eval makes a directory no other eval can have, for the
  browser's profile and every program's temporary files.
- *An app not known to be listening.* The first step waits until the app answers on its port while it still runs;
  with the port held, nothing else can answer there.

A check passes as soon as it holds and fails once the page is idle without it: nothing in flight, no timer of a
second or less pending, no animation frame asked for, and no change for three tenths of a second, so nothing the
page has started can still change it. Fifteen seconds only bounds a page that never rests, such as one that polls.
A failing scenario so costs a fraction of a second, not fifteen. Checks look at what is drawn, as a person does:
a book a search hides counts as gone whether the app removed it or hid it. No failed scenario is played again.

Measured with the full reference solution on the development machine, each eval of all 25 scenarios:

| | Before (round 1's scorer) | After |
|---|---|---|
| 20 evals one at a time | 20 scored 25 | 20 scored 25 |
| 20 evals three at a time, each in its own network namespace | 19 scored 25, 1 scored 24 (a lost keystroke) | 20 scored 25 |
| 20 evals three at a time on the host's network, under one busy loop per CPU (32; load average 58 to 65) | 10 scored 25, 8 scored 24, 2 scored 23 | 20 scored 25 |

And each part of the reference solution ten times, alone: before and after, the books 8, the loans 15, search and
removal 21 and the history 25, every time, and after, the starting state 0 every time. An eval took 32, 18, 18 and 3 seconds for the
four parts before, and about 3 seconds each after.

The browser must run inside the eval's sandbox, so it cannot be a snap, which needs snapd's confinement.
`x100-bench` takes `X100_BENCH_BROWSER`, else Google Chrome or a distribution's Chromium where they install,
else a Chromium that Playwright downloaded. Without one it says what to install.

### The suite is out of reach

The suite is in two places: the task's directory in the repository, which no sandbox shows, and the run's own
`hidden` directory, readable by the builder's user alone and shown only to each round's eval sandbox, for every
arm alike. A test runs, as the project lead of an x100 arm and as the solo agent, a probe that reads each of
those paths, searches every disk its sandbox shows for the suite's files by name and for a line of a scenario's
steps by content, checks the program the eval runs, and asks the project's log through `search_log` and
`read_log`. It finds nothing, and the log does not show the eval's command, which never reaches the daemon. After a round an agent is told the
score, the count and the names of the failed scenarios, at most nineteen of them, and never a step.

**The repository is public.** The suite is in it, so a model trained on the repository, or an agent that reads
the repository on the network, which every arm may (reads of any host go at "High risk only"), could know the
scenarios. Fake-harness runs do not care. A pilot must not play it (R4 round 2, 2026-11-19): `x100-bench run
--pilot` refuses a suite that lies inside a git checkout or under x100's repository, and says where a pilot's
suite belongs and how to make one; `x100-bench pilot` says so first. A run takes another suite with `--suite
DIR`, which must hold the task's scenarios by the same names in the same order, so the brief still describes it.

What the owner does by hand before the pilot: copy `bench/tasks/product-build/suite` to a directory of their own
outside any checkout; in every scenario keep its name and the shape of its steps and change its data (the titles,
authors and names typed and looked for, and the scenario's own books); score the reference solution's parts
against it with `x100-bench score` to see that each scenario still passes where it did; keep the copy private;
and give it to every arm's run with `--suite`. Nothing generates such a suite.

### Metering

On the fake harness the money is the scripts' reported cost, as the daemon's ledger charges it; for solo, the
harness's reports of each turn's cost, summed by the runner. Per round the result records the run's spend when
the round was scored, the round's own spend, its score, the best so far, the eval's public summary or why it
gave no score. Per run it records each reflection with the round it started in and why, everything the operator
did, what still waited for the builder at the end, and the usage windows the harnesses reported (R9). The team at
each round's opening, the run's team changes and how the project lead's model was rated (R5) were recorded until
K5b1, which deleted them with the team and the rating: the team-shape report is gone.

The pilot needs the provider's own count beside the ledger: "money is metered outside the platform". The
proposal is a key of its own in a workspace of its own, whose usage and cost the provider's console shows after
each arm, written into the report beside the ledger's figure. Not built.

### The curve and the numbers

The curve is a step function of the money spent, from nothing to the budget. Before the first scored round it
is 0, the starting state's score. At each round scored within the budget it steps to the best score so far, and
holds there until the next. A round whose eval failed improves nothing. A round scored past the budget, which a
turn running when the budget is reached can cause, is recorded and left out of every number.

- **The area** is the integral of the curve from $0 to the budget, in score-dollars: for the product build,
  scenarios passed times dollars. A run that ends under its budget holds its last best to the budget.
- **The headline** is the area as a share of the most there could be, the full score from the first dollar:
  `area / (budget × suite size)`, from 0 to 1.
- **The final score** is the curve's value at the budget.
- **Plateaus broken** counts the rounds that raised the best after two or more scored rounds in a row that did
  not, counting from the start at 0.
- **A score the suite could not give**, above its number of scenarios or below nothing, is a broken eval's. It
  is refused, never clamped: the round counts as a failed eval, which improves nothing, and the result says
  "refused: the eval gave 30, outside 0 to 25" where a failed eval's reason goes (R4 round 2, 2026-11-19).
- **Several runs of an arm** combine as the median, with the range: the middle value of three, the mean of the
  middle two of an even number.

Unit tests check each on hand-made curves with the answers written out. A test reads every number the report
shows (each arm's area, share, final score, plateaus broken, spend and endings, and
each run's rounds and the operator's acts) out of the page
as written, finding each arm and run by its name as it reads, and holds it to the `result.json` it came from.

### What a run writes, and the report

Each run writes `result.json` (everything above, machine-readable) and `curve.csv` (a row per round: the round,
the spend at its score, the round's spend, the score, the best, how it ended). `x100-bench report --task DIR
--out DIR` reads every finished run in `DIR` and writes `report.html`, one file with nothing fetched from
anywhere: the task, the arms and their settings, each arm's numbers, the curves drawn as SVG, and for each run
its rounds, the reflections, what the operator did
and how the run ended. It says what was run on, and on the fake harness that its numbers show the runner works
and say nothing about the mission.

### On the fake harness

`bench/tasks/product-build/fake` holds the scripts. One script serves both x100 arms, so what differs between
their runs is their settings alone. Its workers write the reference solution's parts as files: the books in
round 1 and the loans in round 2, then Tech only polishes, which leaves the score at 15 of 25. Each round the
project lead raises a task named for the best score and the rounds it has not risen. With reflection on, it
reflects after each accepted task; a reflection that only reads its signals costs nothing on this script. The
reflection on the task raised after two rounds without a rise hands the work to a new agent, Product, which
builds search and removal, so the evolving arm breaks the plateau in round 5 and ends at 21. Solo builds the
books and the loans in its first turn and only polishes after. Every round costs fifty cents but the evolving
arm's fifth, which costs a dollar with Product's work, so a budget of three dollars is six rounds and five.

| Arm | Scores, by round | Area | Share | Final | Plateaus broken |
|---|---|---|---|---|---|
| Solo | 15, 15, 15, 15, 15, 15 | 37.5 | 50.0% | 15 | 0 |
| Fixed | 8, 15, 15, 15, 15, 15 | 34.0 | 45.3% | 15 | 0 |
| Evolving | 8, 15, 15, 15, 21 | 34.0 | 45.3% | 21 | 1 |

The evolving arm's area equals the fixed arm's: its rise comes in the round that spends the last of the budget,
and the area counts a best score only over the dollars spent after it.

These are scripted and say nothing about the mission.

**The tests** (R4 round 2, 2026-11-19). The check's test runs the three arms, and the evolving arm a second time
to show two runs give the same curve, on a small task of the climb's own: the product build with one scenario of
each part of the reference solution, so the parts score 1, 2, 3 and 4, and the team script's turns that read the
score reading those. The four runs go at once, since they share nothing; the scores are 1, 2, 2, 2, 3 for
evolving, with a reflection after each accepted task, two in round 5, and one plateau broken, 1, 2, 2, 2, 2, 2
for fixed and 2 throughout for solo, with areas of 4.5, 4.5 and 5.0 of a most of 12.
The product build's own suite is proved apart, by scoring its starting state and each part of the reference
solution. R4's test files together took 174 seconds in the round-2 builder's run, at load averages of 13 to 23 with
another agent's build beside it: `climb.rs` 62, `endings.rs` 64, `suite.rs` 27, `reach.rs` 13, `fair.rs` 8, and
`report.rs` and the unit tests under one. In round 1 they took about ten minutes, `climb.rs` alone about 510
seconds, most of it in failing scenarios waiting out their fifteen seconds.

### The pilot, prepared and not run

`x100-bench pilot --task bench/tasks/product-build` prints the plan and starts nothing. The pilot is the three
arms, one run each, on Claude Code with `claude-sonnet-5-5`, each with a budget of $50.

**decided (owner, 2026-11-28; objective removed (owner, 2026-12-09))** The pilot spends at most $150 and runs with
no decision model connected to the x100 arms' daemon. A round scored past the run's budget is left out of every
number (see "The curve and the numbers").

- **Cost.** At most $150 at list price ($2 a million input tokens, $10 a million output, by x100's price
  table), plus the turns running when each budget is reached. The eval costs nothing.
- **First, at no cost:** the same three arms on the fake harness with the same task, and the report. Any change
  to the task, the runner or the daemon is checked this way before money is spent.
- **A suite held outside every checkout,** made by hand as "The suite is out of reach" says. `--pilot` refuses
  any other, and `x100-bench pilot` says so before anything else.
- **What the owner connects first.** For the x100 arms, a daemon started for the pilot alone, on a data
  directory of its own, with an Anthropic API key connected to it in Settings and the model allowed; the runner
  attaches with `--attach`. That daemon has no decision model connected (the owner's decision of 2026-11-28), so
  a request to a host no rule names is judged the same way for the x100 arms and for solo (see the table under
  "The arms"). For solo, the same
  key in `ANTHROPIC_API_KEY`, which the runner moves into the run's own vault, and `claude` on the search path. A
  key of its own in a workspace of its own, so the provider meters the pilot alone. A Chrome, Chromium or
  Playwright Chromium that is not a snap.
- **The commands**, each waiting for the owner's yes:
  `x100-bench run --task bench/tasks/product-build --arm solo --out PILOT --suite PRIVATE --pilot`, then `--arm
  fixed` and `--arm evolving` with `--attach SOCKET`, then `x100-bench report --task bench/tasks/product-build
  --out PILOT`.
- **Before the results are trusted:** the provider's own figures beside the ledger's, as above. The pilot's solo
  agent on Claude Code, its key through the proxy, and the attach mode have never run.

### What later work can rely on

The pilot can rely on the runner, the operator script, the endings, the metering from the ledger, the curve's
numbers and the report as tested on the fake harness, a suite that scores a correct app the same under load, a
refusal of the public suite, and a solo agent that holds no key and reaches only what an x100 agent may. It
cannot rely on any of it having run against a real model, on the provider's own metering, or on the private
suite, which the owner makes by hand. R13 (Operate and Learn) can reuse
the run's directory, the daemon handling, the operator script and its counting, the endings and the result
files; it needs tasks of its own, events planted on a schedule, and its own measures in place of the curve.

## What it will cost, and how to start

The full benchmark is four tasks, three runs, and four to eight arms, each run a budget in the hundreds of
dollars. It needs metered API spend: this week two or three agents on a subscription login reached a five-hour
limit and then a weekly one.

Start with a pilot: the product build only, arms 1 to 3, one run each, about fifty dollars an arm. It shows
whether the curve separates the arms before any money goes on competitors. Any run on a real provider needs the
owner's say-so first.

## Risks

- **x100 may not win.** On small tasks the hierarchy costs more, and a strong solo agent is a hard baseline. The
  benchmark is worth having either way, since it says where the design pays.
- **Chasing the number.** A team can learn the eval and not the work. The hidden suite, the correctness gate and
  the held-out data are the guard, and the product build's suite should be refreshed between versions.
- **Three runs are few.** Results between runs vary. Report the range, and say plainly when arms overlap.
- **The operator is a variable.** A person who knows one tool better will use it better. The script limits this
  and does not remove it.

## Automated benchmark tests

After `cargo build --workspace`, run `scripts/test.sh bench`. It selects the `climb`,
`endings`, `fair`, `reach` and `suite` binaries from `x100-bench` with
`cargo nextest run --workspace --profile bench`. The default profile excludes these
binaries, the Docker tests of the sandbox contract and the `sshd` tests of `x100-remote`. CI pairs the default job with
`scripts/test.sh ci`, which runs the same benchmark binaries plus both sets of Docker tests.
The bubblewrap contract and the benchmark's small tests run in the default profile.
In the `ci` profile a test that scores an app in a browser runs alone: Chrome can drop requests, even to loopback, when
a network interface comes or goes, and the Docker tests add and remove some. A failed scenario names the requests the
browser lost and its reason for each. The same can happen to a real run's score, so score with no containers starting.

Use `cargo nextest list --workspace --profile bench` to inspect benchmark selection.
Use `--profile default` and `--profile ci` to inspect the groups CI runs. The union of
those two profiles is the full non-doctest suite. Ignored real-provider tests require
`--run-ignored only` and their own explicit opt-in.
