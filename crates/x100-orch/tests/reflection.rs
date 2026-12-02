//! R2: reflection without a button. In-process, on the fake harness and the fake clock, with a real
//! store and real git.
//!
//! A score that stalls for two rounds starts a reflection by itself, carrying the signals since the
//! last one; a round with nothing new starts none. The builder's task accepted starts one, and the
//! builder's next request is taken up and answered while the reflection is still open; a question
//! answered in a line opens no task and starts none, and a message the chief leaves unanswered
//! while it holds only a reflection brings a reminder. A trigger the builder turns off starts
//! nothing, and the schedule fires on the fake clock.
//!
//! With R8's controls: a paused project starts no reflection, and its schedule reflects once after
//! the resume; a stopped reflection ends its driver, holds the next, and carries on when started
//! again; a chief holding only a reflection is on no task for what needs the builder.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::*;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::job::{JobEvent, JobState, ProjectJob, ProjectRoutine};
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective, RoundNo};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::signal::{AutoTrigger, ReflectEvery, ReflectionSettings, SignalKind, Trigger};
use x100_core::task::TaskState;

const HARNESS: &str = r#"
[harness]
name = "fake-reflecting"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }
"#;

/// The chief reports each round's task at once, so each round's score is the eval's constant. Its
/// reflection, which comes with the next round's task, is reported in the same turn; at round 4 it
/// stops the climb by reporting that round failed, which merges nothing.
const ROUNDS: &str = r#"
[[turn]]
when = { input_contains = "A task for you: Round 4" }
steps = [
  { text = "GIVEN {{input}}" },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Read the signals." } } },
  { call = { report = { task = "{{input:Current task}}", outcome = { failed = { reason = "The score has stalled." } }, summary = "Stopping." } } },
]

[[turn]]
when = { input_contains = "Reflection: " }
repeat = true
steps = [
  { text = "GIVEN {{input}}" },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Read the signals." } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done." } } },
]

[[turn]]
when = { input_contains = "A task for you: Round" }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done." } } },
]
"#;

/// The builder's task goes to a Tech lead, whose report the chief accepts first time. The chief's
/// reflection is either reported at once or held open, waiting on a job far ahead, by `REFLECT`.
const WORK: &str = r#"
[[turn]]
when = { input_contains = "Build the shop." }
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Builds it.", effort = { min = "low", max = "high" }, budget = 20000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Build the shop", ask = "Build it.", attachments = [] } }, effort = "low" } }, save = "build" },
  { call = { wait = { on = { report = "{{build.task}}" }, task = "{{input:Task for the builder}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n" }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built." } } },
]

[[turn]]
when = { input_contains = "Built." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The shop is built." } } },
]

[[turn]]
when = { input_contains = "Now add a footer." }
steps = [
  { call = { report = { task = "{{input:Task for the builder}}", outcome = "completed", summary = "Footer added." } } },
]
"#;

const REPORT_IT: &str = r#"
[[turn]]
when = { input_contains = "Reflection: " }
repeat = true
steps = [
  { text = "GIVEN {{input}}" },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Nothing to change." } } },
]
"#;

const HOLD_IT: &str = r#"
[[turn]]
when = { input_contains = "Reflection: " }
steps = [
  { text = "GIVEN {{input}}" },
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Reflection}}", progress = { note = "Reading the signals.", done = 10 } } } },
]
"#;

fn script(parts: &[&str]) -> &'static str {
    Box::leak(parts.concat().into_boxed_str())
}

fn setup(script: &'static str, reflection: ReflectionSettings) -> Setup<'static> {
    let mut s = Setup::new(script);
    s.reflection = reflection;
    s
}

fn triggers(s: &ProjectState) -> Vec<Trigger> {
    s.reflections()
        .iter()
        .map(|r| r.reflection.trigger)
        .collect()
}

/// What the chief wrote down of its turns' input, from the transcript.
fn given(w: &World) -> String {
    w.store
        .transcripts
        .read(w.ceo, None, 10_000)
        .unwrap()
        .into_iter()
        .map(|e| format!("{:?}\n", e.1.item))
        .collect()
}

fn seq_of(w: &World, kind: SignalKind) -> u64 {
    w.state()
        .signals()
        .iter()
        .find(|g| g.kind == kind)
        .unwrap_or_else(|| panic!("no {kind:?} signal"))
        .seq
        .0
}

#[tokio::test(flavor = "multi_thread")]
async fn a_score_stalled_for_two_rounds_starts_a_reflection_with_the_signals_since_the_last() {
    let on = ReflectionSettings {
        at_round_end: true,
        when_stalled: true,
        after_accepted: true,
        every: ReflectEvery::Off,
        reshape_team: false,
    };
    let w = World::new(setup(script(&[HARNESS, ROUNDS]), on)).await;
    let objective = Objective {
        command: "echo 5".into(),
        dir: PathBuf::new(),
        direction: Direction::Higher,
        eval_limit: Duration::from_secs(30),
        round_budget: Money::from_dollars(5),
        round_time: None,
        network: false,
    };
    w.orch
        .set_objective(w.project, Some(objective))
        .await
        .expect("the objective is set");
    w.until("the chief stops at round 4", |s| {
        s.round(RoundNo(4)).is_some()
            && s.reflections().len() == 2
            && s.open_reflection().is_none()
            && quiet(s)
    })
    .await;
    let s = w.state();
    // Round 1 rose and was reflected on; round 2 made no signal, so nothing new started one;
    // round 3 stalled.
    assert_eq!(
        triggers(&s),
        [
            Trigger::RoundEnd { round: RoundNo(1) },
            Trigger::Stalled { round: RoundNo(3) }
        ]
    );
    let started_by: Vec<Actor> = w
        .log()
        .into_iter()
        .filter(|e| matches!(e.event, ProjectEvent::ReflectionStarted(_)))
        .map(|e| e.by)
        .collect();
    assert_eq!(started_by, [Actor::Daemon, Actor::Daemon], "no Reflect now");
    let stall = seq_of(&w, SignalKind::ScoreStalled);
    let rose = seq_of(&w, SignalKind::ScoreRose);
    let second = &s.reflections()[1];
    assert_eq!(second.signals, 1, "only the stall is new since the first");
    let ask = &s.task(second.reflection.task).unwrap().task.ask;
    assert!(ask.contains(&format!("#{stall} score stalled")), "{ask}");
    assert!(
        !ask.contains(&format!("#{rose} ")),
        "the first reflection had it: {ask}"
    );
    assert!(ask.contains("usually a different team"), "{ask}");
    let said = given(&w);
    assert!(said.contains(&format!("#{stall} score stalled")), "{said}");
    assert!(said.contains("SIGNALS SINCE THE LAST REFLECTION"), "{said}");
    // Each reflection ended by its report with nothing merged, and ended no round: the next
    // round was already open.
    for r in s.reflections() {
        let t = s.task(r.reflection.task).unwrap();
        assert!(matches!(t.state, TaskState::Done(..)), "{:?}", t.state);
        assert!(t.merged.is_none());
    }
    w.assert_log_folds();
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_builders_task_accepted_starts_a_reflection_that_never_holds_up_the_builder() {
    let w = World::new(setup(
        script(&[HARNESS, HOLD_IT, WORK]),
        ReflectionSettings::NEW_PROJECT,
    ))
    .await;
    let first = w.send("Build the shop.").await;
    w.until("the chief reflects and waits", |s| {
        s.open_reflection().is_some() && quiet(s)
    })
    .await;
    let s = w.state();
    assert_eq!(triggers(&s), [Trigger::Accepted { task: first }]);
    let log = w.log();
    let merged = log
        .iter()
        .position(|e| {
            matches!(&e.event, ProjectEvent::Task { task, event: x100_core::task::TaskEvent::Merged { .. } } if *task == first)
        })
        .unwrap();
    let started = log
        .iter()
        .position(|e| matches!(e.event, ProjectEvent::ReflectionStarted(_)))
        .unwrap();
    assert!(
        log[merged..started]
            .iter()
            .all(|e| e.by == Actor::Daemon && e.at == log[merged].at),
        "the reflection starts in the merge's own append"
    );
    let accepted = seq_of(&w, SignalKind::AcceptedFirstTime);
    assert!(given(&w).contains(&format!("#{accepted} accepted first time")));
    // A new driver for the chief starts from a start pack, which carries the open reflection.
    let replaced = w
        .orch
        .replace_driver(w.project, w.ceo)
        .await
        .expect("the chief's driver is replaced");

    // The builder writes while the reflection is open, and the chief takes it up as the builder's
    // work, which `send` stands in for, since a message opens no task. It reaches the chief,
    // whose next turn answers it.
    let footer = w.send("Now add a footer.").await;
    let s = w.state();
    assert_eq!(builder_task(&s), Some(footer), "the builder's work");
    assert_ne!(footer, first);
    let message = s
        .chat()
        .iter()
        .rev()
        .find_map(|c| match c.item {
            x100_core::fold::ChatItem::Message(m) => Some(m),
            _ => None,
        })
        .expect("the builder's message is in the chat");
    assert!(
        s.open_reflection().is_some(),
        "the reflection is still open"
    );
    assert_eq!(
        s.current_task(w.ceo).map(|t| t.task.id),
        Some(footer),
        "the builder's task comes first"
    );
    let ceo = s.agent(w.ceo).unwrap();
    assert!(ceo.items.values().any(
        |i| matches!(i, x100_core::inbox::InboxItem::Message { message: m } if *m == message)
    ));
    w.until("the footer is done", |s| {
        matches!(s.task(footer).map(|t| &t.state), Some(TaskState::Done(..)))
    })
    .await;
    assert!(
        w.state().open_reflection().is_some(),
        "answered while the chief was still reflecting"
    );
    let driver = w
        .state()
        .agent(w.ceo)
        .unwrap()
        .drivers
        .last()
        .copied()
        .unwrap();
    assert_ne!(driver, replaced);
    let pack = w.orch.start_pack(w.project, driver).unwrap();
    assert!(
        pack.contains("YOUR REFLECTION, BESIDE YOUR OTHER WORK"),
        "{pack}"
    );
    assert!(pack.contains("SIGNALS SINCE THE LAST REFLECTION"), "{pack}");
    assert!(
        pack.contains(&format!("#{accepted} accepted first time")),
        "{pack}"
    );
    w.assert_log_folds();
    w.finish().await;
}

/// The builder's task the chief holds now, a reflection aside.
fn builder_task(s: &ProjectState) -> Option<x100_core::id::TaskId> {
    s.tasks()
        .filter(|t| {
            matches!(&t.state, TaskState::InProgress(a) if a.delegator == x100_core::party::Party::Builder)
                && s.reflection_of(t.task.id).is_none()
        })
        .map(|t| t.task.id)
        .last()
}

/// The chief answers a question in a line, and leaves another without an answer.
const CHAT: &str = r#"
[[turn]]
when = { input_contains = "What is it called?" }
steps = [
  { call = { message = { to = "builder", body = "It is called Shop.", attachments = [], in_reply_to = "{{input:Message}}" } } },
]

[[turn]]
when = { input_contains = "open on Sundays" }
repeat = true
steps = [{ text = "Thinking about Sundays." }]
"#;

/// The builder's message as the chat holds it.
fn messages(s: &ProjectState) -> Vec<x100_core::id::MessageId> {
    s.chat()
        .iter()
        .filter_map(|c| match c.item {
            x100_core::fold::ChatItem::Message(m) => Some(m),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_answered_in_a_line_opens_no_task_and_starts_no_reflection() {
    let w = World::new(setup(
        script(&[HARNESS, REPORT_IT, CHAT, WORK]),
        ReflectionSettings::NEW_PROJECT,
    ))
    .await;
    let first = w.send("Build the shop.").await;
    w.until("the accepted task's reflection is reported", |s| {
        s.reflections().len() == 1 && s.open_reflection().is_none() && quiet(s)
    })
    .await;
    assert_eq!(triggers(&w.state()), [Trigger::Accepted { task: first }]);
    let tasks = w.state().tasks().count();
    let question = w.say("What is it called?").await;
    w.until("the chief answers", |s| {
        messages(s)
            .iter()
            .filter_map(|m| s.message(*m))
            .any(|m| m.message.in_reply_to == Some(question))
            && quiet(s)
    })
    .await;
    let s = w.state();
    assert_eq!(s.tasks().count(), tasks, "the answer opened no task");
    assert!(
        s.new_signals().count() > 0,
        "a question after a report reads as a correction, so there was something to reflect on"
    );
    assert_eq!(s.reflections().len(), 1, "{:?}", triggers(&s));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_holding_only_a_reflection_is_reminded_of_a_message_it_left_unanswered() {
    let w = World::new(setup(
        script(&[HARNESS, HOLD_IT, CHAT, WORK]),
        ReflectionSettings::NEW_PROJECT,
    ))
    .await;
    w.send("Build the shop.").await;
    w.until("the chief reflects and waits", |s| {
        s.open_reflection().is_some() && quiet(s)
    })
    .await;
    let question = w.say("Is the shop open on Sundays?").await;
    w.settle().await;
    let reminded = w.log().iter().any(|e| {
        matches!(&e.event, ProjectEvent::Agent {
            event: x100_core::agent::AgentEvent::Delivered {
                what: x100_core::inbox::InboxItem::Unanswered { messages, .. },
                ..
            },
            ..
        } if messages.contains(&question))
    });
    assert!(reminded, "the chief is reminded of the message");
    let s = w.state();
    assert!(s.open_reflection().is_some(), "it holds the reflection");
    assert!(
        s.agent(w.ceo)
            .unwrap()
            .open_tasks
            .iter()
            .all(|t| s.reflection_of(*t).is_some()),
        "and nothing else"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trigger_the_builder_turns_off_starts_nothing() {
    let w = World::new(setup(
        script(&[HARNESS, REPORT_IT, WORK]),
        ReflectionSettings::NEW_PROJECT,
    ))
    .await;
    let off = SettingChange::Reflect {
        when: AutoTrigger::Accepted,
        on: false,
    };
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(off))
        .unwrap();
    let first = w.send("Build the shop.").await;
    w.until("the builder's task is done", |s| {
        matches!(s.task(first).map(|t| &t.state), Some(TaskState::Done(..))) && quiet(s)
    })
    .await;
    let s = w.state();
    assert!(
        s.new_signals().count() > 0,
        "there was something to reflect on"
    );
    assert!(s.reflections().is_empty(), "{:?}", triggers(&s));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_schedule_fires_on_the_clock_and_finds_nothing_new_the_second_time() {
    let w = World::new(setup(
        script(&[HARNESS, REPORT_IT, WORK]),
        ReflectionSettings::default(),
    ))
    .await;
    let every = SettingChange::ReflectEvery(ReflectEvery::SixHours);
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(every))
        .unwrap();
    w.until("the schedule is a job", |s| reflect_job(s).is_some())
        .await;
    let first = w.send("Build the shop.").await;
    w.until("the builder's task is done", |s| {
        matches!(s.task(first).map(|t| &t.state), Some(TaskState::Done(..))) && quiet(s)
    })
    .await;
    assert!(w.state().reflections().is_empty(), "acceptance is off");
    let due = reflect_job(&w.state()).unwrap();
    w.clock_to(due).await;
    w.until("the scheduled reflection is reported", |s| {
        s.reflections().len() == 1 && s.open_reflection().is_none() && quiet(s)
    })
    .await;
    assert_eq!(triggers(&w.state()), [Trigger::Schedule]);
    let next = reflect_job(&w.state()).unwrap();
    assert_eq!(next.as_millis() - due.as_millis(), 6 * 3600 * 1000);
    w.clock_to(next).await;
    w.settle().await;
    let fired = w
        .log()
        .iter()
        .filter(|e| {
            matches!(
                e.event,
                ProjectEvent::Job {
                    event: JobEvent::Fired { .. },
                    ..
                }
            )
        })
        .count();
    assert!(fired >= 2, "the schedule fired twice");
    assert_eq!(
        w.state().reflections().len(),
        1,
        "nothing new since the last, so the second firing started none"
    );
    w.finish().await;
}

/// When the scheduled reflection is next due.
fn reflect_job(s: &ProjectState) -> Option<x100_core::time::Timestamp> {
    s.jobs()
        .filter(|j| j.job.does == ProjectJob::Routine(ProjectRoutine::Reflect))
        .find_map(|j| match j.state {
            JobState::Scheduled { due, .. } => Some(due),
            _ => None,
        })
}

/// The chief reports each round's task at once. A reflection that comes with a round's task is
/// reported in the same turn, which costs half as much again as a round's alone, so the
/// reflections' share of the spend shows.
const CLIMB: &str = r#"
[[turn]]
when = { input_contains = "Reflection: " }
repeat = true
steps = [
  { text = "GIVEN {{input}}" },
  { usage = { input = 150000, output = 15000 } },
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Read the signals." } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done." } } },
]

[[turn]]
when = { input_contains = "A task for you: Round" }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done." } } },
]
"#;

/// What the objective's command prints each round: the same, or one score until a round and
/// another from it on.
enum Scores {
    Flat(u32),
    ChangesAt { round: u32, before: u32, after: u32 },
}

/// Climbs until round `upto` is scored, on `scores` read in `direction`, and returns the world.
async fn climb(
    reflection: ReflectionSettings,
    scores: Scores,
    direction: Direction,
    upto: u32,
) -> World {
    let w = World::new(setup(script(&[HARNESS, CLIMB]), reflection)).await;
    // The chief changes no files, so the command counts its own runs, one a round, in the test's
    // directory, which it reaches since these tests run uncontained.
    let runs = w.dir.path().join("evals");
    let command = match scores {
        Scores::Flat(n) => format!("echo {n}"),
        Scores::ChangesAt {
            round,
            before,
            after,
        } => format!(
            "echo r >> '{}'; if [ \"$(wc -l < '{}')\" -ge {round} ]; then echo {after}; else echo {before}; fi",
            runs.display(),
            runs.display()
        ),
    };
    let objective = Objective {
        command,
        dir: PathBuf::new(),
        direction,
        eval_limit: Duration::from_secs(30),
        round_budget: Money::from_dollars(5),
        round_time: None,
        network: false,
    };
    w.orch
        .set_objective(w.project, Some(objective))
        .await
        .expect("the objective is set");
    w.until(&format!("round {upto} is scored"), |s| {
        s.round(RoundNo(upto)).is_some_and(|r| r.scored().is_some())
    })
    .await;
    w
}

/// The scores of the rounds up to `upto`, as the evals gave them.
fn scores(s: &ProjectState, upto: u32) -> Vec<f64> {
    (1..=upto)
        .map(|n| {
            let scored = s.round(RoundNo(n)).and_then(|r| r.scored()).unwrap();
            scored.outcome.score().map_or(f64::NAN, f64::from)
        })
        .collect()
}

/// The reflections a round's score started, up to round `upto`, which are all decided once its
/// score is in, since each starts in its score's own append; and any started by anything else.
fn started_up_to(s: &ProjectState, upto: u32) -> Vec<Trigger> {
    triggers(s)
        .into_iter()
        .filter(|t| match t {
            Trigger::RoundEnd { round } | Trigger::Stalled { round } => round.0 <= upto,
            _ => true,
        })
        .collect()
}

fn round_end(n: u32) -> Trigger {
    Trigger::RoundEnd { round: RoundNo(n) }
}

fn stalled(n: u32) -> Trigger {
    Trigger::Stalled { round: RoundNo(n) }
}

const WORK_TRIGGERS: ReflectionSettings = ReflectionSettings {
    at_round_end: true,
    when_stalled: true,
    after_accepted: true,
    every: ReflectEvery::Off,
    reshape_team: false,
};

#[tokio::test(flavor = "multi_thread")]
async fn a_flat_score_is_reflected_on_every_second_round_from_the_stall_not_every_round() {
    let w = climb(WORK_TRIGGERS, Scores::Flat(5), Direction::Higher, 10).await;
    let s = w.state();
    assert_eq!(scores(&s, 10), [5.0; 10]);
    // Round 1 rose. Round 3 is the first stall, and each stall after a reflection was told of it
    // needs two more flat rounds; a round with nothing else new starts none, though its end is a
    // trigger too.
    assert_eq!(
        started_up_to(&s, 10),
        [round_end(1), stalled(3), stalled(5), stalled(7), stalled(9)]
    );
    // The signal still says every flat round, and how long the score has been flat.
    let stalls: Vec<(u32, u32, bool)> = s
        .signals()
        .iter()
        .filter(|g| g.kind == SignalKind::ScoreStalled && g.round.is_some_and(|r| r.0 <= 10))
        .map(|g| {
            let st = g.stall.unwrap();
            (g.round.unwrap().0, st.rounds, st.repeat)
        })
        .collect();
    assert_eq!(
        stalls,
        [
            (3, 2, false),
            (4, 3, true),
            (5, 4, false),
            (6, 5, true),
            (7, 6, false),
            (8, 7, true),
            (9, 8, false),
            (10, 9, true)
        ]
    );
    // The reflection at round 5 is told how long, and given round 4's stall beside its own.
    let fifth = s
        .reflections()
        .iter()
        .find(|r| r.reflection.trigger == stalled(5))
        .unwrap();
    let ask = &s.task(fifth.reflection.task).unwrap().task.ask;
    assert!(
        ask.contains("has not improved for 4 scored rounds"),
        "{ask}"
    );
    assert!(
        ask.contains("in round 4: round 4 scored 5; best 5, not improved for 3 scored rounds"),
        "{ask}"
    );
    assert_eq!(fifth.signals, 2, "round 4's stall and round 5's");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rise_starts_the_count_of_flat_rounds_again() {
    let w = climb(
        WORK_TRIGGERS,
        Scores::ChangesAt {
            round: 6,
            before: 5,
            after: 6,
        },
        Direction::Higher,
        10,
    )
    .await;
    let s = w.state();
    assert_eq!(
        scores(&s, 10),
        [5.0, 5.0, 5.0, 5.0, 5.0, 6.0, 6.0, 6.0, 6.0, 6.0]
    );
    assert_eq!(
        started_up_to(&s, 10),
        [
            round_end(1),
            stalled(3),
            stalled(5),
            round_end(6),
            stalled(8),
            stalled(10)
        ]
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lower_is_better_score_stalls_and_starts_again_the_same_way() {
    let w = climb(
        WORK_TRIGGERS,
        Scores::ChangesAt {
            round: 6,
            before: 5,
            after: 4,
        },
        Direction::Lower,
        10,
    )
    .await;
    let s = w.state();
    assert_eq!(
        scores(&s, 10),
        [5.0, 5.0, 5.0, 5.0, 5.0, 4.0, 4.0, 4.0, 4.0, 4.0]
    );
    assert_eq!(
        started_up_to(&s, 10),
        [
            round_end(1),
            stalled(3),
            stalled(5),
            round_end(6),
            stalled(8),
            stalled(10)
        ]
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rounds_task_accepted_starts_no_reflection_so_the_stall_at_its_score_still_does() {
    let on = ReflectionSettings {
        at_round_end: false,
        when_stalled: true,
        after_accepted: true,
        every: ReflectEvery::Off,
        reshape_team: false,
    };
    // Round 1 rises and round 2 falls, so each of rounds 2 and 3 ends with something new: had its
    // task's acceptance started a reflection, round 3's would be open at its score, which would
    // find one open and start no stall reflection.
    let w = climb(
        on,
        Scores::ChangesAt {
            round: 2,
            before: 5,
            after: 4,
        },
        Direction::Higher,
        5,
    )
    .await;
    let s = w.state();
    assert_eq!(scores(&s, 5), [5.0, 4.0, 4.0, 4.0, 4.0]);
    assert_eq!(started_up_to(&s, 5), [stalled(3), stalled(5)]);
    assert!(
        s.tasks()
            .filter(|t| t.task.title.starts_with("Round "))
            .any(|t| matches!(t.state, TaskState::Done(..)) && t.merged.is_some()),
        "rounds' tasks were accepted and merged"
    );
    w.finish().await;
}

/// The builder thanks the chief after its report, which reads as a correction: something new.
const THANKS: &str = r#"
[[turn]]
when = { input_contains = "Thanks." }
repeat = true
steps = [{ text = "You are welcome." }]
"#;

fn at(t: x100_core::time::Timestamp, hours: i64) -> x100_core::time::Timestamp {
    let ms = t.as_millis() as i64 + hours * 3600 * 1000;
    x100_core::time::Timestamp::from_millis(ms as u64)
}

/// When each scheduled reflection job is due.
fn reflect_jobs(s: &ProjectState) -> Vec<x100_core::time::Timestamp> {
    s.jobs()
        .filter(|j| j.job.does == ProjectJob::Routine(ProjectRoutine::Reflect))
        .filter_map(|j| match j.state {
            JobState::Scheduled { due, .. } => Some(due),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_restarted_in_the_middle_of_a_period_reflects_once_at_its_end() {
    let mut w = World::new(setup(
        script(&[HARNESS, REPORT_IT, THANKS, WORK]),
        ReflectionSettings::default(),
    ))
    .await;
    let every = SettingChange::ReflectEvery(ReflectEvery::SixHours);
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(every))
        .unwrap();
    w.until("the schedule is a job", |s| reflect_job(s).is_some())
        .await;
    let due = reflect_job(&w.state()).unwrap();
    let first = w.send("Build the shop.").await;
    w.until("the builder's task is done", |s| {
        matches!(s.task(first).map(|t| &t.state), Some(TaskState::Done(..))) && quiet(s)
    })
    .await;
    w.clock_to(at(due, -3)).await;
    w.settle().await;
    w.restart().await;
    w.settle().await;
    assert_eq!(
        reflect_jobs(&w.state()),
        [due],
        "the daemon that started again keeps the job and its time"
    );
    assert!(w.state().reflections().is_empty(), "not before its time");
    w.clock_to(due).await;
    w.until("the scheduled reflection is reported", |s| {
        s.reflections().len() == 1 && s.open_reflection().is_none() && quiet(s)
    })
    .await;
    assert_eq!(triggers(&w.state()), [Trigger::Schedule]);
    // Something new, so a second job made at the restart would start a reflection when due.
    w.say("Thanks.").await;
    w.settle().await;
    assert!(
        w.state()
            .new_signals()
            .any(|g| g.kind == SignalKind::Corrected),
        "there is something to reflect on"
    );
    w.clock_to(at(due, 3)).await;
    w.settle().await;
    assert_eq!(w.state().reflections().len(), 1, "one reflection a period");
    w.clock_to(at(due, 6)).await;
    w.until("the next period's reflection is reported", |s| {
        s.reflections().len() == 2 && s.open_reflection().is_none() && quiet(s)
    })
    .await;
    w.finish().await;
}

/// The Tech lead waits on a job due when the builder's schedule is, so the chief accepts its work
/// at the moment the schedule falls due. The two jobs fire in either order, so the chief sees the
/// reflection alone, which `HOLD_IT` holds open, or with the lead's report, which it accepts first;
/// either way the reflection is still open when it accepts. `HOLD_LEFT` holds a reflection left
/// current once the builder's task is done.
const SAME_MOMENT: &str = r#"
[[turn]]
when = { input_contains = "Built." }
steps = [
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The shop is built." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Build the shop" }
steps = [
  { call = { schedule = { when = { once = { at = 1794409200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Time to finish." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Task}}", progress = { note = "Building.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "Time to finish." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Built." } } },
]

[[turn]]
when = { input_contains = "Make it green." }
steps = [{ text = "Green it is." }]
"#;

const HOLD_LEFT: &str = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Current task: " }
steps = [
  { call = { schedule = { when = { once = { at = 4102444800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "left" },
  { call = { wait = { on = { job = "{{left.job}}" }, task = "{{input:Current task}}", progress = { note = "Reading the signals.", done = 10 } } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn the_schedule_falling_due_as_the_builders_task_is_accepted_starts_one_reflection() {
    let w = World::new(setup(
        script(&[HARNESS, SAME_MOMENT, HOLD_IT, WORK, HOLD_LEFT]),
        ReflectionSettings {
            every: ReflectEvery::SixHours,
            ..ReflectionSettings::NEW_PROJECT
        },
    ))
    .await;
    // The setting was in the project from its start, so the job comes when the project attaches.
    w.until("the schedule is a job", |s| reflect_job(s).is_some())
        .await;
    let due = reflect_job(&w.state()).unwrap();
    assert_eq!(due.as_millis(), 1_794_409_200_000, "the script's moment");
    let work = w.send("Build the shop.").await;
    let tech = |s: &ProjectState| {
        s.agents()
            .find(|a| a.role == "Tech")
            .is_some_and(|a| !a.waits.is_empty())
    };
    w.until("the lead waits for the moment", |s| tech(s) && quiet(s))
        .await;
    w.say("Make it green.").await;
    w.settle().await;
    assert!(
        w.state()
            .new_signals()
            .any(|g| g.kind == SignalKind::Steered),
        "the builder steered the work, so the schedule has something to reflect on"
    );
    w.clock_to(due).await;
    w.until("the builder's task is accepted and merged", |s| {
        s.task(work).is_some_and(|t| t.merged.is_some())
    })
    .await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        triggers(&s),
        [Trigger::Schedule],
        "one reflection: the schedule's, committed first"
    );
    let r = &s.reflections()[0];
    let ask = &s.task(r.reflection.task).unwrap().task.ask;
    assert!(
        ask.contains("the builder's schedule for reflection came round"),
        "{ask}"
    );
    assert!(s.open_reflection().is_some(), "it was open at the merge");
    assert!(
        s.new_signals()
            .any(|g| g.kind == SignalKind::AcceptedFirstTime),
        "what the acceptance brought waits for the next reflection"
    );
    w.finish().await;
}

/// The chief holds its reflection open until an hour on, well before its wait's deadline, and
/// woken then, reports it.
const HOLD_AN_HOUR: &str = r#"
[[turn]]
when = { input_contains = "Reflection: " }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Later." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, task = "{{input:Reflection}}", progress = { note = "Reading the signals.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "Later." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Read the signals." } } },
]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn turning_a_trigger_off_leaves_the_reflection_it_started_running() {
    let w = World::new(setup(
        script(&[HARNESS, HOLD_AN_HOUR, WORK]),
        ReflectionSettings::NEW_PROJECT,
    ))
    .await;
    let first = w.send("Build the shop.").await;
    w.until("the chief reflects and waits", |s| {
        s.open_reflection().is_some() && quiet(s)
    })
    .await;
    assert_eq!(triggers(&w.state()), [Trigger::Accepted { task: first }]);
    let off = SettingChange::Reflect {
        when: AutoTrigger::Accepted,
        on: false,
    };
    w.store
        .log
        .append(Actor::Builder, ProjectEvent::SettingChanged(off))
        .unwrap();
    w.settle().await;
    let s = w.state();
    let open = s.open_reflection().expect("still open").reflection.task;
    assert!(matches!(
        s.task(open).map(|t| &t.state),
        Some(TaskState::InProgress(_))
    ));
    w.clock_to(at(START, 1)).await;
    w.until("the reflection is reported", |s| {
        s.open_reflection().is_none() && quiet(s)
    })
    .await;
    let s = w.state();
    let done = s.task(open).unwrap();
    assert!(
        matches!(&done.state, TaskState::Done(_, r) if r.outcome == x100_core::task::Outcome::Completed),
        "{:?}",
        done.state
    );
    assert_eq!(s.reflections().len(), 1);
    w.finish().await;
}

// Where R8's controls meet reflection: a pause starts none, a stop holds one and starting it
// again carries it on, and a chief holding only a reflection is on no task for the list.

fn reflections_after(w: &World, seq: u64) -> usize {
    w.log()
        .iter()
        .filter(|e| e.seq.0 > seq && matches!(e.event, ProjectEvent::ReflectionStarted(_)))
        .count()
}

fn turns_after(w: &World, seq: u64) -> usize {
    w.log()
        .iter()
        .filter(|e| e.seq.0 > seq)
        .filter(|e| {
            matches!(
                e.event,
                ProjectEvent::DriverStarted(_)
                    | ProjectEvent::Driver {
                        event: x100_core::driver::DriverEvent::TurnStarted { .. },
                        ..
                    }
            )
        })
        .count()
}

fn reflect_fired(w: &World) -> usize {
    let s = w.state();
    let jobs: Vec<_> = s
        .jobs()
        .filter(|j| j.job.does == ProjectJob::Routine(ProjectRoutine::Reflect))
        .map(|j| j.job.id)
        .collect();
    w.log()
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Job { job, event: JobEvent::Fired { .. } }
                if jobs.contains(job))
        })
        .count()
}

/// What the chief is told of a merge the builder approved needs nothing of it.
const NOTED: &str = r#"
[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_project_starts_no_reflection_and_its_schedule_reflects_once_after_the_resume() {
    use x100_core::action::{AskMeAbout, Decision, Request};
    // Tech writes a file, so its task lands on main when the chief accepts it, and that landing
    // is held; the chief reports the builder's task once it has landed.
    let work = WORK.replace(
        r#"  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built." } } },"#,
        r#"  { write = "shop.txt", content = "the shop" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Built." } } },"#,
    );
    let work = work.replace(
        r#"  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The shop is built." } } },"#,
        r#"  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { wait = { on = { merge = "{{input:Report on}}" }, task = "{{input:Current task}}", progress = { note = "The shop lands.", done = 80 } } } },"#,
    );
    assert!(!work.contains("summary = \"The shop is built.\""));
    let landed = r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Your wait is over" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The shop is built." } } },
]
"#;
    let w = World::new(setup(
        script(&[HARNESS, REPORT_IT, landed, &work, NOTED]),
        ReflectionSettings::NEW_PROJECT,
    ))
    .await;
    for change in [
        SettingChange::ReflectEvery(ReflectEvery::SixHours),
        SettingChange::AskMeAbout(AskMeAbout::MediumAndUp),
    ] {
        w.store
            .log
            .append(Actor::Builder, ProjectEvent::SettingChanged(change))
            .unwrap();
    }
    w.until("the schedule is a job", |s| reflect_job(s).is_some())
        .await;
    let task = w.send("Build the shop.").await;
    w.until("the landing of Tech's task is held", |s| {
        s.tasks().any(|t| {
            t.task.title == "Build the shop"
                && s.held_actions()
                    .any(|a| a.action.request == Request::Merge { task: t.task.id })
        }) && quiet(s)
    })
    .await;
    let built = w
        .state()
        .tasks()
        .find(|t| t.task.title == "Build the shop")
        .unwrap()
        .task
        .id;
    assert!(w.state().reflections().is_empty());

    w.orch.pause(w.project).await.unwrap();
    let paused = w.state().seq().unwrap().0;
    let refused = w.orch.reflect(w.project).await.unwrap_err().to_string();
    assert!(
        refused.contains("paused") && refused.contains("resume it"),
        "Reflect now tells the builder why: {refused}"
    );
    // The builder approves the landing in the pause. No landing is made in a pause (R7), so the
    // builder's task is accepted only once it lands after the resume and the chief reports, which
    // is when its reflection starts.
    let merge = w
        .state()
        .held_actions()
        .find(|a| a.action.request == Request::Merge { task: built })
        .unwrap()
        .action
        .id;
    w.orch
        .decide(w.project, merge, Decision::Approved)
        .await
        .unwrap();
    assert!(matches!(
        w.state().task(built).map(|t| &t.state),
        Some(TaskState::InReview(
            _,
            _,
            x100_core::task::ReviewState::Approved
        ))
    ));
    // The schedule falls due in the pause, and a day more passes.
    let due = reflect_job(&w.state()).unwrap();
    w.clock_to(at(due, 24)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(reflections_after(&w, paused), 0, "no reflection in a pause");
    assert_eq!(turns_after(&w, paused), 0, "no turn in a pause");
    assert_eq!(reflect_fired(&w), 0, "the schedule's job is held");
    assert!(
        w.state().new_signals().any(|g| g.fresh()),
        "what the pause brought waits for the next reflection"
    );

    w.orch.resume(w.project).await.unwrap();
    let resumed = w.state().seq().unwrap().0;
    w.until(
        "the approved landing lands, and the builder's task closes, after the resume",
        |s| matches!(s.task(task).map(|t| &t.state), Some(TaskState::Done(..))),
    )
    .await;
    w.clock_to(at(due, 24 + 1)).await;
    w.until("the reflection is reported", |s| {
        s.reflections().len() == 1 && s.open_reflection().is_none() && quiet(s)
    })
    .await;
    let s = w.state();
    assert_eq!(
        triggers(&s),
        [Trigger::Accepted { task }],
        "one, the landing's, which the schedule's firing joins"
    );
    assert!(
        s.reflections()[0].seq.0 > resumed,
        "started after the resume"
    );
    assert!(
        s.reflections()[0].signals > 0,
        "it is given what the pause brought"
    );
    assert_eq!(
        reflect_fired(&w),
        1,
        "the job fired once for the whole pause"
    );
    let next = reflect_job(&s).unwrap();
    assert!(next > at(due, 24 + 1), "and is due once more, later");
    w.clock_to(at(due, 24 + 2)).await;
    w.settle().await;
    assert_eq!(reflect_fired(&w), 1, "not twice");
    assert_eq!(w.state().reflections().len(), 1);
    w.finish().await;
}

/// The chief's reflection runs a long turn, so a stop or a pause finds it mid-turn; the driver
/// that takes it over reports it.
const LONG_REFLECTION: &str = r#"
[[turn]]
when = { start_pack_contains = "You take over", input_contains = "Reflection: " }
repeat = true
steps = [
  { call = { report = { task = "{{input:Reflection}}", outcome = "completed", summary = "Carried on." } } },
]

[[turn]]
when = { input_contains = "Reflection: " }
repeat = true
steps = [{ sleep_ms = 600000 }]
"#;

fn reflecting(s: &ProjectState, ceo: x100_core::id::AgentId) -> Option<x100_core::id::TaskId> {
    let open = s.open_reflection()?.reflection.task;
    let running = s
        .agent(ceo)?
        .drivers
        .iter()
        .filter_map(|d| s.driver(*d))
        .any(|d| d.state == x100_core::driver::DriverState::Running);
    running.then_some(open)
}

fn chief_live(s: &ProjectState, ceo: x100_core::id::AgentId) -> bool {
    s.agent(ceo).is_some_and(|a| {
        a.drivers
            .iter()
            .filter_map(|d| s.driver(*d))
            .any(|d| d.state.is_live())
    })
}

fn reported(s: &ProjectState, task: x100_core::id::TaskId) -> Option<String> {
    match &s.task(task)?.state {
        TaskState::Done(_, r) => Some(r.summary.clone()),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_reflection_ends_its_driver_holds_the_next_and_carries_on_when_started_again() {
    use x100_core::control::StopTarget;
    let w = World::new(setup(
        script(&[HARNESS, LONG_REFLECTION]),
        ReflectionSettings::default(),
    ))
    .await;
    let ceo = w.ceo;
    let mut week = 0;
    for (what, by_agent) in [("the reflection", false), ("the chief", true)] {
        let task = w.orch.reflect(w.project).await.unwrap();
        w.until("the chief is mid-turn on its reflection", |s| {
            reflecting(s, ceo) == Some(task)
        })
        .await;
        let target = if by_agent {
            StopTarget::Agent(ceo)
        } else {
            StopTarget::Task(task)
        };
        w.orch.stop(w.project, target).await.unwrap();
        let s = w.state();
        assert!(
            !chief_live(&s, ceo),
            "stopping {what} ends the chief's driver"
        );
        assert_eq!(
            s.open_reflection().map(|r| r.reflection.task),
            Some(task),
            "the reflection stays open with what it was given"
        );
        assert!(
            s.waiting()
                .iter()
                .any(|i| i.key() == x100_core::fold::Key::Stopped(target)),
            "the stop is listed"
        );
        // The next reflection waits for this one, and the builder is told how to go on.
        let refused = w.orch.reflect(w.project).await.unwrap_err().to_string();
        assert!(
            refused.contains("is stopped") && refused.contains("start it again"),
            "{refused}"
        );
        w.orch.start_again(w.project, target).await.unwrap();
        w.until("the chief carries on and reports the reflection", |s| {
            reported(s, task).is_some() && quiet(s)
        })
        .await;
        assert_eq!(reported(&w.state(), task).as_deref(), Some("Carried on."));
        // The driver that took the reflection over ends with its warm period, so the next
        // reflection starts on a driver of its own and not on one that took work over.
        week += 1;
        w.clock_to(at(START, 24 * 8 * week)).await;
        w.until("the chief's warm driver ended", |s| !chief_live(s, ceo))
            .await;
    }

    // Stop everything pauses the project and ends the driver; resuming carries the reflection on.
    let task = w.orch.reflect(w.project).await.unwrap();
    w.until("the chief is mid-turn on its third reflection", |s| {
        reflecting(s, ceo) == Some(task)
    })
    .await;
    w.orch.stop_everything().await;
    let s = w.state();
    assert!(s.is_paused());
    assert!(
        !chief_live(&s, ceo),
        "stop everything ends the chief's driver"
    );
    assert_eq!(s.open_reflection().map(|r| r.reflection.task), Some(task));
    w.orch.resume(w.project).await.unwrap();
    w.until("the chief carries on after the resume", |s| {
        reported(s, task).is_some() && quiet(s)
    })
    .await;
    let s = w.state();
    assert_eq!(reported(&s, task).as_deref(), Some("Carried on."));
    assert_eq!(s.reflections().len(), 3, "nothing lost and nothing doubled");
    assert!(s.open_reflection().is_none());
    w.finish().await;
}

/// Every driver of the chief's fails at once, on its reflection as on anything else.
const CRASHES: &str = r#"
[[turn]]
repeat = true
steps = [{ crash = 3 }]
"#;

/// A chief whose drivers fail on its reflection is held with it: the reflection stays open, the
/// chief is listed from the third failure on, at every event after it, and word of its own turn
/// failing takes it off the list at no point.
#[tokio::test(flavor = "multi_thread")]
async fn a_chief_whose_drivers_fail_on_a_reflection_keeps_it_and_is_listed_from_the_third_failure()
{
    use x100_core::driver::{DriverEvent, Failure};
    use x100_core::fold::{Key, Stuck, WaitingKind};
    use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
    let w = World::new(setup(
        script(&[HARNESS, CRASHES]),
        ReflectionSettings::default(),
    ))
    .await;
    let task = w.orch.reflect(w.project).await.unwrap();
    let ceo = w.ceo;
    let retry = move |s: &ProjectState| {
        s.jobs().find_map(|j| match (&j.job.does, j.state) {
            (
                ProjectJob::Routine(ProjectRoutine::RetryDrivers { agent }),
                JobState::Scheduled { due, .. },
            ) if *agent == ceo => Some(due),
            _ => None,
        })
    };
    w.until("the chief is held", |s| retry(s).is_some()).await;
    let s = w.state();
    assert!(
        matches!(s.task(task).unwrap().state, TaskState::InProgress(_)),
        "the reflection stays with the chief: {:?}",
        s.task(task).unwrap().state
    );
    assert_eq!(s.open_reflection().map(|r| r.reflection.task), Some(task));
    let listed: Vec<_> = s
        .waiting()
        .into_iter()
        .filter(|i| i.key() == Key::DriversFailed(ceo))
        .map(|i| i.kind)
        .collect();
    assert_eq!(
        listed,
        vec![WaitingKind::Stuck {
            agent: ceo,
            why: Stuck::DriversFailed {
                failures: 3,
                task: Some(task),
                last: Failure::ProcessExited { code: Some(3) },
                retry_at: retry(&s),
            },
        }]
    );
    // Folding the log event by event: from the third failure on it is listed, so no moment hides
    // it and no item comes and goes.
    let log = w.log();
    let mut state = ProjectState::default();
    let mut failures = 0;
    for e in &log {
        state.apply(e).unwrap();
        if let ProjectEvent::Driver {
            driver,
            event: DriverEvent::Failed(f),
        } = &e.event
            && state.driver(*driver).is_some_and(|d| d.driver.agent == ceo)
            && *f != Failure::DaemonRestarted
        {
            failures += 1;
        }
        if failures >= 3 {
            let listed = state
                .waiting()
                .iter()
                .any(|i| i.key() == Key::DriversFailed(ceo));
            assert!(listed, "not listed at {}: {:?}", e.seq.0, e.event);
        }
    }
    assert_eq!(failures, 3);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chief_waiting_in_its_only_reflection_is_listed_once_its_reminders_ran_out() {
    use x100_core::fold::Key;
    let w = World::new(setup(
        script(&[HARNESS, HOLD_IT, CHAT, WORK]),
        ReflectionSettings::NEW_PROJECT,
    ))
    .await;
    w.send("Build the shop.").await;
    w.until("the chief reflects and waits", |s| {
        s.open_reflection().is_some() && quiet(s)
    })
    .await;
    let question = w.say("Is the shop open on Sundays?").await;
    let ceo = w.ceo;
    w.until("the reminders ran out and the chief is listed", |s| {
        s.waiting().iter().any(|i| i.key() == Key::Unanswered(ceo)) && quiet(s)
    })
    .await;
    let s = w.state();
    assert!(
        s.agent(ceo)
            .unwrap()
            .open_tasks
            .iter()
            .all(|t| s.reflection_of(*t).is_some()),
        "it holds only the reflection"
    );
    assert!(s.open_reflection().is_some());
    let item = s
        .waiting()
        .into_iter()
        .find(|i| i.key() == Key::Unanswered(ceo))
        .unwrap();
    assert!(
        matches!(&item.kind, x100_core::fold::WaitingKind::Stuck {
            why: x100_core::fold::Stuck::Unanswered { messages }, ..
        } if messages == &vec![question]),
        "{:?}",
        item.kind
    );
    w.finish().await;
}

/// What needs the builder, by key.
fn listed(w: &World) -> Vec<x100_core::fold::Key> {
    w.state().waiting().iter().map(|i| i.key()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_everything_on_the_chiefs_only_reflection_and_a_stop_then_a_pause_lose_nothing() {
    use x100_core::control::StopTarget;
    use x100_core::fold::Key;
    let w = World::new(setup(
        script(&[HARNESS, LONG_REFLECTION]),
        ReflectionSettings::default(),
    ))
    .await;
    let ceo = w.ceo;

    // Stop everything while the reflection is the chief's only task.
    let task = w.orch.reflect(w.project).await.unwrap();
    w.until("the chief is mid-turn on its reflection", |s| {
        reflecting(s, ceo) == Some(task)
    })
    .await;
    assert_eq!(
        w.state().agent(ceo).unwrap().open_tasks,
        [task],
        "the reflection is the chief's only task"
    );
    w.orch.stop_everything().await;
    let stopped = w.state().seq().unwrap().0;
    let s = w.state();
    assert!(s.is_paused());
    assert!(!chief_live(&s, ceo), "its driver ended");
    assert_eq!(s.open_reflection().map(|r| r.reflection.task), Some(task));
    assert_eq!(
        listed(&w),
        [Key::Paused],
        "the pause, and nothing of the chief's"
    );
    // A day in the pause starts nothing and lists nothing more.
    w.clock_to(at(START, 24)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(turns_after(&w, stopped), 0, "no turn in the pause");
    assert_eq!(listed(&w), [Key::Paused]);
    w.orch.resume(w.project).await.unwrap();
    w.until("the chief carries on and reports the reflection", |s| {
        reported(s, task).is_some() && quiet(s)
    })
    .await;
    let s = w.state();
    assert_eq!(reported(&s, task).as_deref(), Some("Carried on."));
    assert_eq!(s.reflections().len(), 1, "nothing lost and nothing doubled");
    assert!(listed(&w).is_empty(), "{:?}", listed(&w));

    // The driver that took it over ends with its warm period.
    w.clock_to(at(START, 24 * 8)).await;
    w.until("the chief's warm driver ended", |s| !chief_live(s, ceo))
        .await;

    // Stop the reflection, then pause, then resume: the resume does not lift the stop.
    let task = w.orch.reflect(w.project).await.unwrap();
    w.until("the chief is mid-turn on its second reflection", |s| {
        reflecting(s, ceo) == Some(task)
    })
    .await;
    let target = StopTarget::Task(task);
    w.orch.stop(w.project, target).await.unwrap();
    assert!(!chief_live(&w.state(), ceo));
    w.orch.pause(w.project).await.unwrap();
    let mut both = listed(&w);
    both.sort();
    let mut want = vec![Key::Paused, Key::Stopped(target)];
    want.sort();
    assert_eq!(both, want);
    w.orch.resume(w.project).await.unwrap();
    let resumed = w.state().seq().unwrap().0;
    w.clock_to(at(START, 24 * 9)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let s = w.state();
    assert_eq!(turns_after(&w, resumed), 0, "the stop still holds it");
    assert!(reported(&s, task).is_none());
    assert_eq!(s.open_reflection().map(|r| r.reflection.task), Some(task));
    assert_eq!(listed(&w), [Key::Stopped(target)], "only the stop is left");
    w.orch.start_again(w.project, target).await.unwrap();
    w.until(
        "the chief carries on and reports the second reflection",
        |s| reported(s, task).is_some() && quiet(s),
    )
    .await;
    let s = w.state();
    assert_eq!(reported(&s, task).as_deref(), Some("Carried on."));
    assert_eq!(s.reflections().len(), 2, "nothing lost and nothing doubled");
    assert!(listed(&w).is_empty(), "{:?}", listed(&w));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stall_and_a_rounds_end_scored_in_a_pause_reach_the_next_reflection() {
    use x100_core::objective::RoundState;
    let w = World::new(setup(script(&[HARNESS, CLIMB]), WORK_TRIGGERS)).await;
    // Each eval takes long enough for a pause to land between round 3's end and its score.
    let objective = Objective {
        command: "sleep 2; echo 5".into(),
        dir: PathBuf::new(),
        direction: Direction::Higher,
        eval_limit: Duration::from_secs(30),
        round_budget: Money::from_dollars(5),
        round_time: None,
        network: false,
    };
    w.orch
        .set_objective(w.project, Some(objective))
        .await
        .expect("the objective is set");
    w.until("round 3 has ended and waits for its score", |s| {
        matches!(
            s.round(RoundNo(3)).map(|r| &r.state),
            Some(RoundState::Ended(_))
        )
    })
    .await;
    w.orch.pause(w.project).await.unwrap();
    let paused = w.state().seq().unwrap().0;
    w.until("round 3 is scored in the pause", |s| {
        s.round(RoundNo(3)).is_some_and(|r| r.scored().is_some())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let s = w.state();
    assert_eq!(triggers(&s), [round_end(1)], "nothing starts in the pause");
    assert_eq!(turns_after(&w, paused), 0, "no turn in the pause");
    let stall = s
        .signals()
        .iter()
        .find(|g| g.kind == SignalKind::ScoreStalled && g.round == Some(RoundNo(3)))
        .expect("round 3 stalled")
        .seq
        .0;
    assert!(stall > paused, "the stall came in the pause");
    assert!(
        s.new_signals().any(|g| g.seq.0 == stall),
        "it waits for the next reflection"
    );

    w.orch.resume(w.project).await.unwrap();
    let resumed = w.state().seq().unwrap().0;
    w.until("a reflection starts after the resume", |s| {
        s.reflections().len() == 2
    })
    .await;
    let s = w.state();
    let next = &s.reflections()[1];
    assert!(next.seq.0 > resumed, "started after the resume");
    let ask = &s.task(next.reflection.task).unwrap().task.ask;
    assert!(
        ask.contains(&format!("#{stall} score stalled")),
        "the stall from the pause is given to it: {ask}"
    );
    w.finish().await;
}
