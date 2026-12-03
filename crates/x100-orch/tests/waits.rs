//! Waiting on the inbox, on the fake clock: anything that arrives ends a wait, a wait past its
//! deadline, a long wait across a stopped driver, a wait that ends before the turn that opened it,
//! an item whose turn never completed, and items that arrive together going to their turn in the
//! order they arrived.

mod common;

use common::*;
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::driver::{DriverEvent, DriverState, EndReason, StopReason};
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::id::{InboxItemId, JobId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::party::{Actor, Party};
use x100_core::task::{Assignment, Opening, TaskState};
use x100_core::transcript::{Item, TurnEnd};
use x100_core::wait::WaitEnd;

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

/// The owner's report of 2026-12-01: a chief that waited on one reply slept through everything
/// else. Waiting names nothing now, so a message of the builder's that answers nothing still ends
/// the wait and wakes it, and the wait does not stay open behind it.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_chief_is_woken_by_a_builder_message_that_is_not_the_reply() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Review checkout" }
steps = [
  { call = { message = { to = "builder", body = "Which checkout screen should we use?", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Asked about checkout." } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Also fix the footer." }
steps = [
  { text = "Noted the footer." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Still asking about checkout." } } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    w.send("Review checkout").await;
    w.settle().await;
    let s = w.state();
    let ceo = s.agent(w.ceo).unwrap();
    assert_eq!(ceo.state, AgentState::Waiting(Waiting::OnWaits));
    let wait = ceo.waits.values().next().expect("the chief waits").clone();
    assert_eq!(s.open_questions().count(), 1);

    // Not a reply to the question: another message of the builder's.
    w.say("Also fix the footer.").await;
    w.settle().await;
    let s = w.state();
    let log = w.log();
    let ended = log.iter().find_map(|e| match &e.event {
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::WaitEnded { wait: id, end },
        } if *agent == w.ceo && *id == wait.id => Some(*end),
        _ => None,
    });
    assert_eq!(ended, Some(WaitEnd::Arrived), "the message ended the wait");
    assert_eq!(
        s.job(wait.deadline_job).unwrap().state,
        JobState::Cancelled,
        "and its deadline"
    );
    assert!(
        w.store
            .transcripts
            .read(w.ceo, None, 1_000)
            .unwrap()
            .iter()
            .any(|(_, e)| matches!(&e.item, Item::Text { text } if text == "Noted the footer.")),
        "the chief had a turn with the message"
    );
    assert_eq!(s.open_questions().count(), 1, "the question is still open");
    // It dealt with the message and waited again: a new wait, as its turn's own.
    let ceo = s.agent(w.ceo).unwrap();
    assert_eq!(ceo.state, AgentState::Waiting(Waiting::OnWaits));
    assert!(!ceo.waits.contains_key(&wait.id) && ceo.waits.len() == 1);
    assert!(!log.iter().any(|e| matches!(
        &e.event,
        ProjectEvent::Agent {
            event: AgentEvent::Delivered {
                what: InboxItem::Nudge { .. },
                ..
            },
            ..
        }
    )));
    w.finish().await;
}

/// A lead that delegated two tasks waits once, on its inbox: the report on the task it delegated
/// first wakes it as the other's would, where a wait on the latest task's report slept through it.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_lead_is_woken_by_a_report_on_a_task_it_delegated_before_its_latest() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Ship two parts" }
steps = [
  { call = { form_team = { leads = [{ role = "Tech", charter = "Tech.", effort = { min = "low", max = "high" }, budget = 5000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Both parts", ask = "Ship both parts.", attachments = [] } }, effort = "medium" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech ships both.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Both parts" }
steps = [
  { call = { delegate = { to = { new_worker = { role = "Early", charter = "Writes the first part." } }, task = { new = { title = "First part", ask = "Write it.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { to = { new_worker = { role = "Late", charter = "Writes the second part." } }, task = { new = { title = "Second part", ask = "Write it.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Both parts are out.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Early\n", input_contains = "A task for you: First part" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The first part is written.", no_evidence = "Nothing to show." } } },
]

# Late never reports: its turn ends with the task still open, and nothing more reaches it.
[[turn]]
when = { start_pack_contains = "ROLE: Late\n", input_contains = "A task for you: Second part" }
steps = [
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Writing slowly.", done = 5 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "The first part is written." }
steps = [
  { text = "The first part is in." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The second part is out.", done = 50 } } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    w.send("Ship two parts").await;
    w.settle().await;
    let s = w.state();
    let tech = agent(&s, "Tech");
    let first = s
        .tasks()
        .find(|t| t.task.title == "First part")
        .expect("the first part")
        .task
        .id;
    let log = w.log();
    let delivered = log
        .iter()
        .position(|e| {
            matches!(&e.event, ProjectEvent::Agent { agent, event: AgentEvent::Delivered {
                what: InboxItem::Report { task }, .. } } if *agent == tech && *task == first)
        })
        .expect("the first part's report reached Tech");
    let ended = log[delivered + 1..].iter().find_map(|e| match &e.event {
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::WaitEnded { end, .. },
        } if *agent == tech => Some(*end),
        _ => None,
    });
    assert_eq!(
        ended,
        Some(WaitEnd::Arrived),
        "the report ended Tech's wait"
    );
    assert!(
        w.store
            .transcripts
            .read(tech, None, 1_000)
            .unwrap()
            .iter()
            .any(
                |(_, e)| matches!(&e.item, Item::Text { text } if text == "The first part is in.")
            ),
        "Tech had a turn with the report"
    );
    w.finish().await;
}

/// A log written by an earlier build can hold a wait still open after something reached its
/// agent, as when the agent held more than one. Attached again, the daemon ends it, and the agent
/// takes up what reached it.
#[tokio::test(flavor = "multi_thread")]
async fn attaching_a_wait_left_open_behind_an_arrival_ends_it() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Plan checkout" }
steps = [
  { call = { message = { to = "builder", body = "Which checkout screen should we use?", attachments = [] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Asked about checkout." } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Look again." }
steps = [
  { text = "Looked again." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Looked again." } } } },
]
"#,
    );
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Plan checkout").await;
    w.settle().await;
    let wait = w
        .state()
        .agent(w.ceo)
        .unwrap()
        .waits
        .values()
        .next()
        .expect("the chief waits")
        .clone();
    // Written straight to the store, as an earlier build's writer did, so nothing ends the wait.
    w.store
        .log
        .append(
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: w.ceo,
                event: AgentEvent::Delivered {
                    item: InboxItemId::from_u128(77),
                    what: InboxItem::Job {
                        job: JobId::from_u128(78),
                        note: "Look again.".into(),
                    },
                },
            },
        )
        .expect("the delivery folds");
    assert!(
        w.state().agent(w.ceo).unwrap().waits.contains_key(&wait.id),
        "the wait is left open"
    );

    w.restart().await;
    w.settle().await;
    let s = w.state();
    assert!(!s.agent(w.ceo).unwrap().waits.contains_key(&wait.id));
    assert_eq!(s.job(wait.deadline_job).unwrap().state, JobState::Cancelled);
    assert!(
        w.log()
            .iter()
            .any(|e| matches!(&e.event, ProjectEvent::Agent {
        agent, event: AgentEvent::WaitEnded { wait: id, end: WaitEnd::Arrived },
    } if *agent == w.ceo && *id == wait.id))
    );
    assert!(
        w.store
            .transcripts
            .read(w.ceo, None, 1_000)
            .unwrap()
            .iter()
            .any(|(_, e)| { matches!(&e.item, Item::Text { text } if text == "Looked again.") })
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_past_its_deadline_wakes_the_agent_and_says_so() {
    // The job that would wake it is ten hours off; its wait's deadline is in one.
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Check the site" }
steps = [
  { call = { schedule = { when = { once = { at = 1794423600000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Look at the site again." } } } }, save = "later" },
  { call = { wait = { deadline = 1794391200000, task = "{{input:Current task}}", progress = { note = "Waiting for the site to come back.", done = 10 } } } },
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
    let later = s
        .jobs()
        .find(|j| matches!(j.job.does, ProjectJob::Wake { .. }))
        .expect("the job it scheduled")
        .job
        .id;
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
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for the morning check.", done = 25 } } } },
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

/// An agent holds one wait: a second `wait` resumes it, and the first thing to reach the inbox
/// ends it, so the agent is not left waiting on the rest of what it once named.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_wait_resumes_the_first_and_the_first_arrival_ends_it() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Watch both" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "The first check is due." } } } } },
  { call = { schedule = { when = { once = { at = 1794394800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "The second check is due." } } } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting on two checks.", done = 10 } } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting on two checks.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "The first check is due." }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "One check left.", done = 50 } } } },
]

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
    assert_eq!(ceo.waits.len(), 1, "the second wait resumed the first");

    w.clock_to(START + HOUR).await;
    w.settle().await;
    let s = w.state();
    let ceo = s.agent(w.ceo).unwrap();
    assert_eq!(ceo.state, AgentState::Waiting(Waiting::OnWaits));
    assert_eq!(ceo.waits.len(), 1, "woken, it waited again");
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
    let opened = w
        .log()
        .iter()
        .filter(|e| {
            matches!(
                &e.event,
                ProjectEvent::Agent {
                    event: AgentEvent::WaitOpened(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(opened, 2, "one wait for each time it waited");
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
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting on the check.", done = 10 } } } },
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

/// A `wait` called while something waits in the inbox opens no wait: there is nothing to wait
/// for. The turn has waited, so it is no turn without progress, and what is there comes next.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_with_something_in_the_inbox_is_over_at_once_and_the_turn_has_waited() {
    let gate = tempfile::tempdir().unwrap();
    let go = gate.path().join("go");
    let script = script(
        &r#"
[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Quick look" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Look again now." } } } } },
  { run = "until [ -e 'GATE' ]; do sleep 0.02; done" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting to look again.", done = 10 } } } },
]

[[turn]]
when = { input_contains = "Look again now." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Looked twice." } } },
]
"#
        .replace("GATE", &go.to_string_lossy()),
    );
    let w = World::new(Setup::new(&script)).await;
    let brief = w.send("Quick look").await;
    let ceo = w.ceo;
    w.until("the job is scheduled", |s| {
        s.jobs()
            .any(|j| matches!(j.job.does, ProjectJob::Wake { .. }))
    })
    .await;
    // The job fires during the turn, so its note waits in the inbox when the chief calls `wait`.
    w.clock_to(START + HOUR).await;
    w.until("the note waits in the inbox", |s| {
        s.agent(ceo).unwrap().inbox.waiting().next().is_some()
    })
    .await;
    std::fs::write(&go, "").unwrap();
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
    assert!(!nudged, "the turn that waited is no turn without progress");
    assert!(
        !log.iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Agent { agent, event: AgentEvent::WaitOpened(_) } if *agent == ceo
        )),
        "no wait was opened"
    );
    assert!(matches!(
        w.state().task(brief).unwrap().state,
        TaskState::Done(..)
    ));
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
                    fresh: false,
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
