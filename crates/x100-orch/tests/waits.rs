//! Waiting, on the fake clock: a wait past its deadline, a long wait across a stopped driver, a wait
//! that ends before the turn that opened it, an item whose turn never completed, and items that
//! arrive together going to their turn in the order they arrived.

mod common;

use common::*;
use x100_core::action::{ActionState, Request};
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::driver::{DriverEvent, DriverState, EndReason, StopReason};
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::id::{InboxItemId, JobId, MessageId, TaskId, WaitId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::message::{Message, Route};
use x100_core::party::{Actor, Party};
use x100_core::task::{Assignment, Opening, TaskState};
use x100_core::tool::ToolCall;
use x100_core::transcript::{Item, TurnEnd};
use x100_core::wait::{Wait, WaitEnd, WaitOn};

const HEADER: &str = r#"
[harness]
name = "fake-waits"

[[model]]
model = "fake-long"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }
"#;

fn script(turns: &str) -> String {
    format!("{HEADER}\n{turns}")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chief_keeps_its_turn_after_a_status_wait_refusal_and_can_wait_on_a_question() {
    let script = script(
        r#"
[[turn]]
when = { input_contains = "Review checkout" }
steps = [
  { call = { message = { to = "builder", body = "I discarded the old task.", attachments = [] } }, save = "status" },
  { call = { wait = { on = { reply = { message = "{{status.message}}", from = "builder" } }, task = "{{input:Current task}}", progress = { note = "Waiting on status." } } } },
  { call = { message = { to = "builder", body = "Which checkout screen should we use?", attachments = [] } }, save = "question" },
  { call = { wait = { on = { reply = { message = "{{question.message}}", from = "builder" } }, task = "{{input:Current task}}", progress = { note = "Asked about checkout." } } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    w.send("Review checkout").await;
    w.settle().await;

    let s = w.state();
    let status = s
        .messages()
        .find(|m| m.message.body == "I discarded the old task.")
        .unwrap();
    assert!(!status.awaited, "the status wait never opened");
    let question = s.open_questions().next().expect("a question is open");
    assert_eq!(
        question.message.body,
        "Which checkout screen should we use?"
    );
    assert_eq!(s.open_questions().count(), 1);
    let replies = |message| WaitOn::Reply {
        message,
        from: Party::Builder,
    };
    let waits = &s.agent(w.ceo).unwrap().waits;
    assert_eq!(waits.len(), 1);
    assert_eq!(
        waits.values().next().unwrap().on,
        replies(question.message.id)
    );
    let attempt =
        |message| {
            s.actions().find(|a| matches!(&a.action.request,
            Request::Tool { call: ToolCall::Wait { on, .. }, .. } if *on == replies(message)
        )).expect("a recorded attempt to wait")
        };
    let refused = attempt(status.message.id);
    assert_eq!(refused.state, ActionState::Failed);
    assert!(
        refused
            .error
            .as_deref()
            .unwrap()
            .contains("does not ask the builder a question")
    );
    let asked = attempt(question.message.id);
    let caller = |a: &x100_core::fold::ActionRecord| match a.action.request {
        Request::Tool { driver, .. } => driver,
        _ => panic!("the chief called a tool"),
    };
    assert_eq!(caller(refused), caller(asked));
    assert_eq!(s.driver(caller(asked)).unwrap().turns, 1);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attaching_a_legacy_status_wait_releases_it_and_preserves_a_genuine_question() {
    let script = script(
        r#"
[[turn]]
when = { input_contains = "Plan checkout" }
steps = [
  { call = { message = { to = "builder", body = "Which checkout screen should we use?", attachments = [] } }, save = "question" },
  { call = { wait = { on = { reply = { message = "{{question.message}}", from = "builder" } }, task = "{{input:Current task}}", progress = { note = "Asked about checkout." } } } },
]

[[turn]]
when = { input_contains = "what it waited for can no longer happen" }
steps = [{ text = "I can carry on with the valid question open." }]
"#,
    );
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Plan checkout").await;
    w.settle().await;
    let s = w.state();
    let genuine = s
        .agent(w.ceo)
        .unwrap()
        .waits
        .values()
        .next()
        .unwrap()
        .clone();
    let status = MessageId::from_u128(91);
    let legacy = Wait {
        id: WaitId::from_u128(92),
        on: WaitOn::Reply {
            message: status,
            from: Party::Builder,
        },
        deadline: START + HOUR,
        deadline_job: JobId::from_u128(93),
    };
    w.store
        .log
        .append_all(vec![
            (
                Actor::Agent(w.ceo),
                ProjectEvent::MessageSent(Message {
                    id: status,
                    route: Route::CeoToBuilder,
                    body: "I discarded the old task.".into(),
                    attachments: vec![],
                    in_reply_to: None,
                }),
            ),
            (
                Actor::Daemon,
                ProjectEvent::JobScheduled(Job {
                    id: legacy.deadline_job,
                    when: Schedule::Once {
                        at: legacy.deadline,
                    },
                    does: ProjectJob::Routine(ProjectRoutine::WaitDeadline {
                        agent: w.ceo,
                        wait: legacy.id,
                    }),
                }),
            ),
            (
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent: w.ceo,
                    event: AgentEvent::WaitOpened(legacy.clone()),
                },
            ),
        ])
        .expect("the old wait still folds");
    assert_eq!(w.state().agent(w.ceo).unwrap().waits.len(), 2);

    w.restart().await;
    w.until(
        "the legacy wait is released and its deadline cancelled",
        |s| {
            !s.agent(w.ceo).unwrap().waits.contains_key(&legacy.id)
                && s.job(legacy.deadline_job).unwrap().state == JobState::Cancelled
        },
    )
    .await;
    w.settle().await;
    let s = w.state();
    let waits = &s.agent(w.ceo).unwrap().waits;
    assert_eq!(waits.len(), 1);
    assert_eq!(waits.get(&genuine.id), Some(&genuine));
    assert!(matches!(
        s.job(genuine.deadline_job).unwrap().state,
        JobState::Scheduled { .. }
    ));
    assert_eq!(s.open_questions().count(), 1);
    assert!(s.message(status).unwrap().awaited);
    let log = w.log();
    assert!(log.iter().any(|e| matches!(&e.event, ProjectEvent::Agent {
        agent, event: AgentEvent::WaitEnded { wait, end: WaitEnd::CannotHappen },
    } if *agent == w.ceo && *wait == legacy.id)));
    assert!(log.iter().any(|e| matches!(&e.event, ProjectEvent::Agent {
        agent, event: AgentEvent::Delivered { what: InboxItem::WaitEnded { wait, end: WaitEnd::CannotHappen }, .. },
    } if *agent == w.ceo && *wait == legacy.id)));
    assert!(w.store.transcripts.read(w.ceo, None, 1_000).unwrap().iter().any(|(_, e)| {
        matches!(&e.item, Item::Text { text } if text == "I can carry on with the valid question open.")
    }));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_past_its_deadline_wakes_the_agent_and_says_so() {
    // The job it waits for is ten hours off; its own deadline is in one.
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Check the site" }
steps = [
  { call = { schedule = { when = { once = { at = 1794423600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Look at the site again." } } } }, save = "later" },
  { call = { wait = { on = { job = "{{later.job}}" }, deadline = 1794391200000, task = "{{input:Current task}}", progress = { note = "Waiting for the site to come back.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "ran out" }
steps = [
  { call = { cancel_job = { job = "{{later.job}}" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The site stayed down; gave up waiting." } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    let brief = w.send("Check the site").await;
    w.settle().await;
    let s = w.state();
    assert!(matches!(
        s.agent(w.ceo).unwrap().state,
        AgentState::Waiting(_)
    ));
    let wait = s
        .agent(w.ceo)
        .unwrap()
        .waits
        .values()
        .next()
        .unwrap()
        .clone();

    // Just before the deadline nothing happens; at it, the agent is woken and told.
    w.clock_to(START + HOUR - std::time::Duration::from_millis(1))
        .await;
    w.settle().await;
    assert_eq!(w.state().agent(w.ceo).unwrap().waits.len(), 1);
    w.clock_to(START + HOUR).await;
    w.settle().await;

    let s = w.state();
    let log = w.log();
    let ended = log.iter().find_map(|e| match &e.event {
        ProjectEvent::Agent {
            event: AgentEvent::WaitEnded { wait: id, end },
            ..
        } if *id == wait.id => Some(*end),
        _ => None,
    });
    assert_eq!(ended, Some(WaitEnd::Expired));
    assert_eq!(s.job(wait.deadline_job).unwrap().state, JobState::Done);
    let told = log.iter().any(|e| matches!(&e.event,
        ProjectEvent::Agent { event: AgentEvent::Delivered { what: InboxItem::WaitEnded { wait: id, end: WaitEnd::Expired }, .. }, .. }
            if *id == wait.id));
    assert!(told, "the agent is told its wait ran out");
    // It read that its wait ran out, cancelled the job it no longer needs, and reported.
    let x100_core::wait::WaitOn::Job(later) = wait.on else {
        panic!("a wait on a job")
    };
    assert_eq!(
        s.job(later).unwrap().cancelled_by,
        Some(Actor::Agent(w.ceo))
    );
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_whose_driver_is_stopped_during_a_long_wait_resumes_from_its_start_pack() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "Progress note (25% done): Waiting for the morning check.", input_contains = "Time for the morning check." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Checked in the morning." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Morning check" }
steps = [
  { call = { schedule = { when = { once = { at = 1794394800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Time for the morning check." } } } }, save = "morning" },
  { call = { wait = { on = { job = "{{morning.job}}" }, task = "{{input:Current task}}", progress = { note = "Waiting for the morning check.", done = 25 } } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    let brief = w.send("Morning check").await;
    w.settle().await;
    let first = w.state().agent(w.ceo).unwrap().drivers[0];
    assert_eq!(w.state().driver(first).unwrap().state, DriverState::Warm);

    // The builder stops the warm driver. The agent keeps waiting, with no driver at all.
    w.orch.stop_driver(w.project, first).await.expect("stopped");
    w.settle().await;
    let s = w.state();
    assert_eq!(
        s.driver(first).unwrap().state,
        DriverState::Ended(EndReason::Stopped(StopReason::ReplacedByBuilder))
    );
    assert!(s.acting_driver(w.ceo).is_none());
    assert!(matches!(
        s.agent(w.ceo).unwrap().state,
        AgentState::Waiting(_)
    ));
    // Its warm period has nothing left to end.
    assert!(s.jobs().all(|j| !matches!(j.job.does,
        ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { driver }) if driver == first)
        || j.state == JobState::Cancelled));

    w.clock_to(START + 2 * HOUR).await;
    w.settle().await;
    let s = w.state();
    let drivers = &s.agent(w.ceo).unwrap().drivers;
    assert_eq!(drivers.len(), 2);
    let pack = w
        .orch
        .start_pack(w.project, drivers[1])
        .expect("a start pack");
    assert!(pack.contains("Waiting for the morning check."), "{pack}");
    assert!(pack.contains("which the builder replaced"), "{pack}");
    assert!(pack.contains("DAEMON TOOL CALLS IN THIS TASK"), "{pack}");
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_given_to_a_driver_stopped_before_its_turn_completes_reaches_the_next() {
    // The first driver goes quiet mid-turn. The second knows from its start pack why it started.
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "which the builder replaced" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done on the next driver." } } },
]

[[turn]]
when = { input_contains = "Long job" }
steps = [{ text = "Starting the long job." }, { stall = true }]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    let brief = w.send("Long job").await;
    w.until("the first turn is running", |s| {
        s.drivers().any(|d| d.state == DriverState::Running)
    })
    .await;
    let s = w.state();
    let first = s.agent(w.ceo).unwrap().drivers[0];
    let item = s
        .agent(w.ceo)
        .unwrap()
        .inbox
        .unhandled()
        .next()
        .expect("the brief's item");
    assert!(
        s.agent(w.ceo).unwrap().inbox.waiting().next().is_none(),
        "it is held by the turn"
    );

    w.orch.stop_driver(w.project, first).await.expect("stopped");
    w.settle().await;

    let s = w.state();
    let drivers = s.agent(w.ceo).unwrap().drivers.clone();
    assert_eq!(drivers.len(), 2);
    let log = w.log();
    let given_to = |driver| {
        log.iter().any(|e| matches!(&e.event,
            ProjectEvent::Driver { driver: d, event: DriverEvent::TurnStarted { given } } if *d == driver && given.contains(&item)))
    };
    assert!(given_to(drivers[0]) && given_to(drivers[1]));
    assert!(
        s.agent(w.ceo).unwrap().inbox.is_empty(),
        "handled by the turn that completed"
    );
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    // The agent's transcript shows the first turn cut short and the change of driver.
    let entries = w.store.transcripts.read(w.ceo, None, 1000).unwrap();
    assert!(entries.iter().any(|(_, e)| e.driver == first
        && e.item
            == Item::TurnEnded {
                how: TurnEnd::Interrupted
            }));
    assert!(entries.iter().any(
        |(_, e)| e.driver == drivers[1] && e.item == Item::DriverChanged { from: Some(first) }
    ));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_holds_several_waits_and_waits_on_the_rest_when_one_ends() {
    // Two jobs and a wait on each, opened in the same turn.
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Watch both" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "The first check is due." } } } }, save = "first" },
  { call = { schedule = { when = { once = { at = 1794394800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "The second check is due." } } } }, save = "second" },
  { call = { wait = { on = { job = "{{first.job}}" }, task = "{{input:Current task}}", progress = { note = "Waiting on two checks.", done = 10 } } } },
  { call = { wait = { on = { job = "{{second.job}}" }, task = "{{input:Current task}}", progress = { note = "Waiting on two checks.", done = 10 } } } },
]

# Woken by the first, it does not wait again: its other wait is still open.
[[turn]]
when = { input_contains = "The first check is due." }
steps = [{ text = "The first check is fine." }]

[[turn]]
when = { input_contains = "The second check is due." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Both checks are fine." } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    let brief = w.send("Watch both").await;
    w.settle().await;
    let ceo = w.state().agent(w.ceo).unwrap().clone();
    assert_eq!(ceo.state, AgentState::Waiting(Waiting::OnWaits));
    assert_eq!(ceo.waits.len(), 2, "both waits are open");

    w.clock_to(START + HOUR).await;
    w.settle().await;
    let s = w.state();
    let ceo = s.agent(w.ceo).unwrap();
    assert_eq!(
        ceo.state,
        AgentState::Waiting(Waiting::OnWaits),
        "after its turn it waits on what is left, not working on nothing"
    );
    assert_eq!(ceo.waits.len(), 1);
    assert!(
        !w.log().iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Agent {
                event: AgentEvent::Delivered {
                    what: InboxItem::Nudge { .. },
                    ..
                },
                ..
            }
        )),
        "an agent with a wait open is not nudged"
    );

    w.clock_to(START + 2 * HOUR).await;
    w.settle().await;
    let s = w.state();
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    assert!(s.agent(w.ceo).unwrap().waits.is_empty());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_whose_wait_ends_before_the_turn_does_has_still_waited() {
    // The turn waits, then holds on until the test lets it end, after what it waited for came.
    let gate = tempfile::tempdir().unwrap();
    let go = gate.path().join("go");
    let script = script(
        &r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Quick check" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "The check is due." } } } }, save = "check" },
  { call = { wait = { on = { job = "{{check.job}}" }, task = "{{input:Current task}}", progress = { note = "Waiting on the check.", done = 10 } } } },
  { run = "until [ -e 'GATE' ]; do sleep 0.02; done" },
]

[[turn]]
when = { input_contains = "The check is due." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Checked." } } },
]
"#
        .replace("GATE", &go.to_string_lossy()),
    );
    let w = World::new(Setup::new(&script)).await;
    let brief = w.send("Quick check").await;
    let ceo = w.ceo;
    w.until("the chief waits", |s| {
        !s.agent(ceo).unwrap().waits.is_empty()
    })
    .await;
    w.clock_to(START + HOUR).await;
    w.until("its wait is over", |s| {
        s.agent(ceo).unwrap().waits.is_empty()
    })
    .await;
    assert_eq!(
        w.state()
            .driver(w.state().agent(ceo).unwrap().drivers[0])
            .unwrap()
            .state,
        DriverState::Running,
        "the turn that waited is still going"
    );
    std::fs::write(&go, "").unwrap();
    w.settle().await;

    let nudged = w.log().iter().any(|e| {
        matches!(
            &e.event,
            ProjectEvent::Agent {
                event: AgentEvent::Delivered {
                    what: InboxItem::Nudge { .. },
                    ..
                },
                ..
            }
        )
    });
    assert!(!nudged, "a turn that waited is not one without progress");
    assert!(matches!(
        w.state().task(brief).unwrap().state,
        TaskState::Done(..)
    ));
    w.finish().await;
}

/// The owner's decision of 2026-11-28: a wait on a job that has fired already is over at once,
/// so the turn that asked for it has waited and is no turn without progress. The agent is woken
/// to carry on.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_on_a_job_that_fired_already_is_over_at_once_and_the_turn_has_waited() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Quick look" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Look again now." } } } }, save = "look" },
  { call = { wait = { on = { job = "{{look.job}}" }, task = "{{input:Current task}}", progress = { note = "Waiting to look again.", done = 10 } } } },
]

# Woken by the job, the chief waits on it again: it has fired already.
[[turn]]
when = { input_contains = "Look again now." }
steps = [
  { call = { wait = { on = { job = "{{input:Job}}" }, task = "{{input:Current task}}", progress = { note = "Looked again.", done = 50 } } } },
]

[[turn]]
when = { input_contains = "Your wait is over: what it waited for happened" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Looked twice." } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    let brief = w.send("Quick look").await;
    let ceo = w.ceo;
    w.until("the chief waits", |s| {
        !s.agent(ceo).unwrap().waits.is_empty()
    })
    .await;
    w.clock_to(START + HOUR).await;
    w.settle().await;
    let log = w.log();
    let nudged = log.iter().any(|e| {
        matches!(
            &e.event,
            ProjectEvent::Agent {
                event: AgentEvent::Delivered {
                    what: InboxItem::Nudge { .. },
                    ..
                },
                ..
            }
        )
    });
    assert!(
        !nudged,
        "the turn that waited on what had fired is no turn without progress"
    );
    let opened = log
        .iter()
        .filter(|e| {
            matches!(
                &e.event,
                ProjectEvent::Agent { agent, event: AgentEvent::WaitOpened(_) } if *agent == ceo
            )
        })
        .count();
    assert_eq!(opened, 2, "both waits were opened");
    assert!(matches!(
        w.state().task(brief).unwrap().state,
        TaskState::Done(..)
    ));
    assert!(w.state().agent(ceo).unwrap().waits.is_empty());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn items_delivered_together_reach_the_turn_in_the_order_they_arrived() {
    // The turn takes up the first task it is given, as the eval test's chief did when a round's
    // task and a reflection arrived together.
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Took up the first." } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    w.settle().await;
    // Ids made in the same millisecond sort in no particular order: here the one that arrives
    // first sorts last.
    let (first, second) = (TaskId::from_u128(2), TaskId::from_u128(1));
    let (first_item, second_item) = (InboxItemId::from_u128(2), InboxItemId::from_u128(1));
    let opened = |task, title: &str| {
        (
            Actor::Builder,
            ProjectEvent::TaskOpened {
                task: x100_core::task::Task {
                    id: task,
                    title: title.into(),
                    ask: title.into(),
                    part: None,
                    raised_by: Party::Builder,
                    attachments: vec![],
                    parent: None,
                    serves: None,
                    also_serves: vec![],
                    spec_ids: vec![],
                    codebases: vec![],
                },
                opening: Opening::Delegated(Assignment {
                    delegator: Party::Builder,
                    assignee: w.ceo,
                    effort: Effort::High,
                    models: vec![],
                    parent_tier: None,
                    handed_from: None,
                }),
            },
        )
    };
    let delivered = |item, task| {
        (
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: w.ceo,
                event: AgentEvent::Delivered {
                    item,
                    what: InboxItem::Task { task },
                },
            },
        )
    };
    w.store
        .log
        .append_all(vec![
            opened(first, "The first"),
            opened(second, "The second"),
            delivered(first_item, first),
            delivered(second_item, second),
        ])
        .expect("both tasks arrive in one append");
    w.until("a task is reported", |s| {
        [first, second]
            .iter()
            .any(|t| !matches!(s.task(*t).unwrap().state, TaskState::InProgress(_)))
    })
    .await;
    let given = w.log().into_iter().find_map(|e| match e.event {
        ProjectEvent::Driver {
            event: DriverEvent::TurnStarted { given },
            ..
        } if given.contains(&first_item) => Some(given),
        _ => None,
    });
    assert_eq!(
        given,
        Some(vec![first_item, second_item]),
        "the turn's items in the order they arrived"
    );
    assert!(
        matches!(
            w.state().task(first).unwrap().state,
            TaskState::InReview(_, _, x100_core::task::ReviewState::Approved) | TaskState::Done(..)
        ),
        "the task that arrived first is the one taken up\n{}",
        w.summary()
    );
    assert!(matches!(
        w.state().task(second).unwrap().state,
        TaskState::InProgress(_)
    ));
    w.finish().await;
}
