# x100 benchmark: a recommendation

How to show, with numbers anyone can reproduce, whether x100 meets its mission better than other orchestration
platforms. This is the orchestrator's recommendation of 2026-11-17, written at the owner's request. Every part is
**proposed** in its details. The owner accepted it as the benchmark the same day, and `docs/V1_PLAN.md` has the
milestones that build it. Nothing here is built yet.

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
  workers that a person directs. Between rounds, only the person can change who does what. x100's chief is meant
  to do that itself, so this is where the designs differ most.

x100 maps onto EAT's loop closely. The chief is the supervisor, and since 2026-11-14 it is forbidden to do the
work itself, as EAT's is. Leads and workers are the team. Reflection is EAT's reflect step, a team change is its
evolve step, and each agent's notes and the project's skills are the file system that carries learnings from one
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
2. **x100, fixed team.** The team the chief first forms, never changed, reflection off.
3. **x100, evolving.** The chief reflects at every round and reshapes the team.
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
- **Recovery.** A driver killed mid-task, and the provider made to fail for ten minutes.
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

1. **A project objective.** An eval command the daemon runs outside the sandboxes, whose result is an event and
   shows in the app as a curve.
2. **Rounds.** A boundary at which work is merged, the eval runs and the chief is woken with the result.
3. **Reflection without a button.** The chief reflects at each round and when a score stalls. Built by R2, with
   the outcome signals it reflects on.
4. **The chief applies team changes itself** in a project that allows it. Today each is held for the builder.
5. **A round's budget,** so one round cannot spend the run.
6. **A runner** that drives each arm from the operator script and collects scores and usage.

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
