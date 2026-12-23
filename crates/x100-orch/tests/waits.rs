mod common;

use common::*;
use x100_core::agent::{AgentEvent, AgentState, Waiting};
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobState, ProjectJob, ProjectRoutine};
use x100_core::party::{Actor, Party};
use x100_core::run::{Failure, Lease, LeaseEvent, LeaseState, StopReason};
use x100_core::task::{Assignment, Opening, TaskState};
use x100_core::thread::{ItemBody, TurnEnd};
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_lead_is_woken_by_a_builder_message_that_is_not_the_reply() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Review checkout" }
steps = [
  { call = { ask = { text = "Which checkout screen should we use?", header = "Checkout", options = [{ label = "One page", description = "Short" }, { label = "Steps", description = "Guided" }] } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Asked about checkout." } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Also fix the footer." }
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
    let lead = s.agent(w.lead).unwrap();
    assert_eq!(lead.state, AgentState::Waiting(Waiting::OnWaits));
    let wait = lead
        .waits
        .values()
        .next()
        .expect("the project lead waits")
        .clone();
    assert_eq!(s.open_questions().count(), 1);

    w.say("Also fix the footer.").await;
    w.settle().await;
    let s = w.state();
    let log = w.log();
    let ended = log.iter().find_map(|e| match &e.event {
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::WaitEnded { wait: id, end },
        } if *agent == w.lead && *id == wait.id => Some(*end),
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
            .threads
            .read_agent(w.lead, None, 1_000)
            .unwrap()
            .iter()
            .any(
                |(_, e)| matches!(&e.body, ItemBody::Text { text } if text == "Noted the footer.")
            ),
        "the project lead had a turn with the message"
    );
    assert_eq!(s.open_questions().count(), 1, "the question is still open");
    let lead = s.agent(w.lead).unwrap();
    assert_eq!(lead.state, AgentState::Waiting(Waiting::OnWaits));
    assert!(!lead.waits.contains_key(&wait.id) && lead.waits.len() == 1);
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_delegator_is_woken_by_the_verdict_on_a_task_it_delegated_before_its_latest() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Ship two parts" }
steps = [
  { call = { delegate = { name = "Tech", task = { new = { title = "Both parts", ask = "Ship both parts.", attachments = [] } }, effort = "medium" } } },
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Tech ships both.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "A task for you: Both parts" }
steps = [
  { call = { delegate = { name = "Early", task = { new = { title = "First part", ask = "Write it.", attachments = [] } }, effort = "low" } } },
  { call = { delegate = { name = "Late", task = { new = { title = "Second part", ask = "Write it.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Both parts are out.", done = 20 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Early\n", input_contains = "A task for you: First part" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "The first part is written.", no_evidence = "Nothing to show." } } },
]

# Late never reports: its turn ends with the task still open, and nothing more reaches it.
[[turn]]
when = { start_pack_contains = "NAME: Late\n", input_contains = "A task for you: Second part" }
steps = [
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Writing slowly.", done = 5 } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Tech\n", input_contains = "The first part is written." }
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
                what: InboxItem::Reviewed { task, .. }, .. } } if *agent == tech && *task == first)
        })
        .expect("the verdict on the first part reached Tech");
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
        "the verdict ended Tech's wait"
    );
    assert!(
        w.store
            .threads
            .read_agent(tech, None, 1_000)
            .unwrap()
            .iter()
            .any(
                |(_, e)| matches!(&e.body, ItemBody::Text { text } if text == "The first part is in.")
            ),
        "Tech had a turn with the verdict"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_past_its_deadline_wakes_the_agent_and_says_so() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Check the site" }
steps = [
  { text = "Checking the site." },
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
        s.agent(w.lead).unwrap().state,
        AgentState::Waiting(_)
    ));
    let wait = s
        .agent(w.lead)
        .unwrap()
        .waits
        .values()
        .next()
        .unwrap()
        .clone();

    w.clock_to(START + HOUR - std::time::Duration::from_millis(1))
        .await;
    w.settle().await;
    assert_eq!(w.state().agent(w.lead).unwrap().waits.len(), 1);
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
    let later = s
        .jobs()
        .find(|j| matches!(j.job.does, ProjectJob::Wake { .. }))
        .expect("the job it scheduled")
        .job
        .id;
    assert_eq!(
        s.job(later).unwrap().cancelled_by,
        Some(Actor::Agent(w.lead))
    );
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_whose_connection_crashes_during_a_long_wait_resumes_from_its_start_pack() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "Progress note (25% done): Waiting for the morning check.", input_contains = "Time for the morning check." }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Checked in the morning." } } },
]

[[turn]]
when = { start_pack_contains = "which failed", input_contains = "Ping." }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for the morning check.", done = 25 } } } },
]

[[turn]]
when = { input_contains = "Ping." }
steps = [{ text = "pinged" }, { crash = 3 }]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Morning check" }
steps = [
  { text = "Checking in the morning." },
  { call = { schedule = { when = { once = { at = 1794394800000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Time for the morning check." } } } }, save = "morning" },
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Ping." } } } }, save = "ping" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting for the morning check.", done = 25 } } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    let brief = w.send("Morning check").await;
    w.settle().await;
    let first = w.state().agent(w.lead).unwrap().leases[0];
    assert_eq!(w.state().lease(first).unwrap().state, LeaseState::Warm);

    w.clock_to(START + HOUR).await;
    w.settle().await;
    let s = w.state();
    assert_eq!(
        s.lease(first).unwrap().state,
        LeaseState::Failed(Failure::ProcessExited { code: Some(3) })
    );
    assert!(s.jobs().all(|j| !matches!(j.job.does,
        ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { lease }) if lease == first)
        || j.state == JobState::Cancelled));

    w.clock_to(START + 2 * HOUR).await;
    w.settle().await;
    let s = w.state();
    let leases = &s.agent(w.lead).unwrap().leases;
    assert_eq!(leases.len(), 2);
    assert_eq!(
        leases[1],
        Lease {
            run: first.run,
            generation: first.generation + 1
        },
        "the takeover is the same run's next lease generation"
    );
    let pack = w.initial_context(leases[1]).expect("a start pack");
    assert!(pack.contains("Waiting for the morning check."), "{pack}");
    assert!(pack.contains("which failed"), "{pack}");
    assert!(!pack.contains("DAEMON TOOL CALLS IN THIS TASK"), "{pack}");
    assert!(
        w.system_prompt(leases[1])
            .unwrap()
            .contains("x100:activity")
    );
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_item_given_to_a_connection_that_crashes_before_its_turn_completes_reaches_the_next() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "which failed" }
steps = [
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Done on the next connection." } } },
]

[[turn]]
when = { input_contains = "Long job" }
steps = [{ text = "Starting the long job." }, { sleep_ms = 500 }, { crash = 3 }]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    let brief = w.send("Long job").await;
    w.until("the first turn is running", |s| {
        s.leases().any(|d| d.state == LeaseState::Running)
    })
    .await;
    let s = w.state();
    let first = s.agent(w.lead).unwrap().leases[0];
    let item = s
        .agent(w.lead)
        .unwrap()
        .inbox
        .unhandled()
        .next()
        .expect("the brief's item");
    assert!(
        s.agent(w.lead).unwrap().inbox.waiting().next().is_none(),
        "it is held by the turn"
    );

    w.settle().await;

    let s = w.state();
    let leases = s.agent(w.lead).unwrap().leases.clone();
    assert_eq!(leases.len(), 2);
    assert_eq!(leases[1].run, first.run, "the takeover continues the run");
    let log = w.log();
    let given_to = |lease| {
        log.iter().any(|e| matches!(&e.event,
            ProjectEvent::Lease { lease: d, event: LeaseEvent::TurnStarted { given } } if *d == lease && given.contains(&item)))
    };
    assert!(given_to(leases[0]) && given_to(leases[1]));
    assert!(
        s.agent(w.lead).unwrap().inbox.is_empty(),
        "handled by the turn that completed"
    );
    assert!(matches!(s.task(brief).unwrap().state, TaskState::Done(..)));
    let entries = w.store.threads.read_agent(w.lead, None, 1000).unwrap();
    assert!(entries.iter().any(|(_, e)| e.lease == Some(first)
        && matches!(
            e.body,
            ItemBody::TurnEnded {
                how: TurnEnd::Failed { .. }
            }
        )));
    assert!(entries.iter().any(|(_, e)| {
        e.lease == Some(leases[1])
            && matches!(e.body, ItemBody::ConnectionStarted { from: Some(f), .. } if f == first)
    }));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_wait_resumes_the_first_and_the_first_arrival_ends_it() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Watch both" }
steps = [
  { text = "Watching both." },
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
    let lead = w.state().agent(w.lead).unwrap().clone();
    assert_eq!(lead.state, AgentState::Waiting(Waiting::OnWaits));
    assert_eq!(lead.waits.len(), 1, "the second wait resumed the first");

    w.clock_to(START + HOUR).await;
    w.settle().await;
    let s = w.state();
    let lead = s.agent(w.lead).unwrap();
    assert_eq!(lead.state, AgentState::Waiting(Waiting::OnWaits));
    assert_eq!(lead.waits.len(), 1, "woken, it waited again");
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
    assert!(s.agent(w.lead).unwrap().waits.is_empty());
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_whose_wait_ends_before_the_turn_does_has_still_waited() {
    let gate = tempfile::tempdir().unwrap();
    let go = gate.path().join("go");
    let script = script(
        &r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Quick check" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "The check is due." } } } }, save = "check" },
  { text = "On it." },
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
    let lead = w.lead;
    w.until("the project lead waits", |s| {
        !s.agent(lead).unwrap().waits.is_empty()
    })
    .await;
    w.clock_to(START + HOUR).await;
    w.until("its wait is over", |s| {
        s.agent(lead).unwrap().waits.is_empty()
    })
    .await;
    assert_eq!(
        w.state()
            .lease(w.state().agent(lead).unwrap().leases[0])
            .unwrap()
            .state,
        LeaseState::Running,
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_with_something_in_the_inbox_is_over_at_once_and_the_turn_has_waited() {
    let gate = tempfile::tempdir().unwrap();
    let go = gate.path().join("go");
    let script = script(
        &r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Quick look" }
steps = [
  { call = { schedule = { when = { once = { at = 1794391200000 } }, does = { wake = { agent = "{{pack:Your id}}", note = "Look again now." } } } } },
  { run = "until [ -e 'GATE' ]; do sleep 0.02; done" },
  { text = "On it." },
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
    let lead = w.lead;
    w.until("the job is scheduled", |s| {
        s.jobs()
            .any(|j| matches!(j.job.does, ProjectJob::Wake { .. }))
    })
    .await;
    w.clock_to(START + HOUR).await;
    w.until("the note waits in the inbox", |s| {
        s.agent(lead).unwrap().inbox.waiting().next().is_some()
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
            ProjectEvent::Agent { agent, event: AgentEvent::WaitOpened(_) } if *agent == lead
        )),
        "no wait was opened"
    );
    assert!(matches!(
        w.state().task(brief).unwrap().state,
        TaskState::Done(..)
    ));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn items_delivered_together_reach_the_turn_in_the_order_they_arrived() {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A task for you" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Took up the first." } } },
]
"#,
    );
    let w = World::new(Setup::new(&script)).await;
    w.settle().await;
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
                    conversation: None,
                    raised_by: Party::Builder,
                    attachments: vec![],
                    parent: None,
                    specs: vec![],
                    codebases: vec![],
                },
                opening: Opening::Delegated(Assignment {
                    reuse: None,
                    delegator: Party::Builder,
                    assignee: w.lead,
                    effort: Effort::High,
                    image_generation: false,
                    models: vec![],
                    parent_tier: None,
                    parent_run: None,
                    handed_from: None,
                }),
            },
        )
    };
    let started = |task| {
        let event = x100_core::task::TaskEvent::Started;
        (Actor::Daemon, ProjectEvent::Task { task, event })
    };
    let delivered = |item, task| {
        (
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: w.lead,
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
            started(first),
            started(second),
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
        ProjectEvent::Lease {
            event: LeaseEvent::TurnStarted { given },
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wait_whose_deadline_fired_in_a_daemon_that_stopped_before_closing_it_is_closed_when_it_starts_again()
 {
    let script = script(
        r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Wait for it" }
steps = [
  { text = "Waiting for it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Waiting." } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n" }
repeat = true
steps = [{ text = "Noted." }]
"#,
    );
    let mut w = World::new(Setup::new(&script)).await;
    w.send("Wait for it").await;
    w.settle().await;
    let s = w.state();
    let wait = s
        .agent(w.lead)
        .unwrap()
        .waits
        .values()
        .next()
        .expect("the project lead waits")
        .clone();
    w.restart_with(|store| {
        let fired = ProjectEvent::Job {
            job: wait.deadline_job,
            event: x100_core::job::JobEvent::Fired { at: wait.deadline },
        };
        store
            .log
            .append(Actor::Daemon, fired)
            .expect("the firing is written");
    })
    .await;
    w.until("the wait is closed", |s| {
        !s.agent(w.lead).unwrap().waits.contains_key(&wait.id)
    })
    .await;
    let log = w.log();
    let ended: Vec<_> = log
        .iter()
        .filter_map(|e| match &e.event {
            ProjectEvent::Agent {
                event: AgentEvent::WaitEnded { wait: id, end },
                ..
            } if *id == wait.id => Some(*end),
            _ => None,
        })
        .collect();
    assert_eq!(ended, [WaitEnd::Expired]);
    assert!(log.iter().any(|e| matches!(
        &e.event,
        ProjectEvent::Agent {
            event: AgentEvent::Delivered {
                what: InboxItem::WaitEnded { wait: id, end: WaitEnd::Expired },
                ..
            },
            ..
        } if *id == wait.id
    )));
    w.finish().await;
}

const WAITS_ON_ITS_CHECK: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Run the long check" }
steps = [
  { text = "On it." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The check runs." } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Every process it had started stopped with it" }
steps = [
  { text = "Starting the check again." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The check runs again." } } } },
]
"#;

async fn waiting_on_its_check(running: bool) -> (World, x100_core::id::WaitId) {
    let w = World::new(Setup::new(&script(WAITS_ON_ITS_CHECK))).await;
    w.send("Run the long check").await;
    w.settle().await;
    let lead = w.state().agent(w.lead).unwrap().clone();
    assert_eq!(lead.state, AgentState::Waiting(Waiting::OnWaits));
    let wait = *lead.waits.keys().next().expect("the project lead waits");
    if running {
        let check = x100_core::process::Process {
            agent: w.lead,
            name: x100_core::process::ProcessName("check".into()),
            command: "scripts/check.sh".into(),
        };
        w.store
            .log
            .append(Actor::Agent(w.lead), ProjectEvent::ProcessStarted(check))
            .expect("the check is started");
    }
    (w, wait)
}

fn restart_notices(w: &World) -> usize {
    w.log()
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Agent {
                agent,
                event: AgentEvent::Delivered {
                    what: InboxItem::TurnFailed { failure: Failure::DaemonRestarted, .. },
                    ..
                },
            } if *agent == w.lead)
        })
        .count()
}

async fn woken_and_told(w: &World, wait: x100_core::id::WaitId) {
    let again = |s: &ProjectState| {
        let said = w.store.threads.read_agent(w.lead, None, 1_000).unwrap();
        said.iter().any(
            |(_, e)| matches!(&e.body, ItemBody::Text { text } if text == "Starting the check again."),
        ) && s.agent(w.lead).unwrap().state == AgentState::Waiting(Waiting::OnWaits)
    };
    w.until("the project lead starts its check again", again)
        .await;
    w.settle().await;
    assert_eq!(restart_notices(w), 1, "one notice of the restart");
    let ended = w.log().iter().find_map(|e| match &e.event {
        ProjectEvent::Agent {
            agent,
            event: AgentEvent::WaitEnded { wait: id, end },
        } if *agent == w.lead && *id == wait => Some(*end),
        _ => None,
    });
    assert_eq!(ended, Some(WaitEnd::Arrived), "the notice ended the wait");
    let given = w.store.threads.read_agent(w.lead, None, 1_000).unwrap();
    let input = given
        .iter()
        .find_map(|(_, e)| match &e.body {
            ItemBody::Input { text, .. } if text.contains("x100 restarted") => Some(text.clone()),
            _ => None,
        })
        .expect("the project lead was told of the restart");
    assert!(
        input.contains("background commands, checks and builds"),
        "{input}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_waiting_on_its_inbox_across_a_restart_is_woken_and_told_its_processes_stopped() {
    let (mut w, wait) = waiting_on_its_check(true).await;
    w.restart().await;
    woken_and_told(&w, wait).await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_waiting_on_its_inbox_across_a_crash_is_woken_and_told_its_processes_stopped() {
    let (mut w, wait) = waiting_on_its_check(true).await;
    w.crash().await;
    woken_and_told(&w, wait).await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_waiting_with_nothing_running_sleeps_through_a_restart() {
    let (mut w, wait) = waiting_on_its_check(false).await;
    w.restart().await;
    w.settle().await;
    assert_eq!(restart_notices(&w), 0, "nothing of its was stopped");
    let lead = w.state().agent(w.lead).unwrap().clone();
    assert!(lead.waits.contains_key(&wait), "it still waits");
    w.finish().await;
}

async fn record_lease_events(w: &World, events: Vec<x100_core::run::LeaseEvent>) {
    let lease = w
        .state()
        .leases()
        .find(|l| l.run.agent == w.lead && l.state.is_live())
        .expect("the project lead has a live lease")
        .lease;
    for event in events {
        w.store
            .log
            .append(Actor::Daemon, ProjectEvent::Lease { lease, event })
            .expect("the event is recorded");
    }
}

async fn restarted_after(events: Vec<x100_core::run::LeaseEvent>) -> usize {
    let (mut w, _wait) = waiting_on_its_check(false).await;
    record_lease_events(&w, events).await;
    w.restart().await;
    w.settle().await;
    let told = restart_notices(&w);
    w.finish().await;
    told
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_whose_turn_left_background_work_running_is_told_once_after_a_restart() {
    let (mut w, wait) = waiting_on_its_check(false).await;
    record_lease_events(&w, vec![LeaseEvent::BackgroundWork]).await;
    w.restart().await;
    woken_and_told(&w, wait).await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_whose_lease_failed_with_background_work_recorded_is_not_told_after_a_restart() {
    let failed = Failure::Stalled {
        silent_for: std::time::Duration::from_secs(1),
    };
    let told = restarted_after(vec![LeaseEvent::BackgroundWork, LeaseEvent::Failed(failed)]).await;
    assert_eq!(told, 0, "its lease had already failed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_whose_lease_was_stopped_on_request_with_background_work_recorded_is_not_told() {
    let stopped = LeaseEvent::Stopped(StopReason::StoppedByBuilder);
    let told = restarted_after(vec![LeaseEvent::BackgroundWork, stopped]).await;
    assert_eq!(told, 0, "its lease had already been stopped");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_whose_background_work_finished_before_a_restart_is_not_told() {
    let started = LeaseEvent::TurnStarted { given: Vec::new() };
    let in_the_same_turn = vec![
        started.clone(),
        LeaseEvent::BackgroundWork,
        LeaseEvent::TurnEnded,
    ];
    let in_a_later_turn = vec![LeaseEvent::BackgroundWork, started, LeaseEvent::TurnEnded];
    for finished in [in_the_same_turn, in_a_later_turn] {
        let events = format!("{finished:?}");
        assert_eq!(restarted_after(finished).await, 0, "{events}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_interrupted_turn_keeps_its_background_work_and_is_told_after_a_restart() {
    let interrupted = vec![
        LeaseEvent::TurnStarted { given: Vec::new() },
        LeaseEvent::BackgroundWork,
        LeaseEvent::TurnInterrupted,
    ];
    assert_eq!(
        restarted_after(interrupted).await,
        1,
        "its work was cut off"
    );
}

const BACKGROUNDS_ITS_CHECK: &str = r#"
[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Every process it had started stopped with it" }
steps = [
  { text = "Starting the check again." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The check runs again." } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Run the long check" }
steps = [
  { text = "Started it in the background." },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "The check runs." } } } },
  { background = true },
  { stall = true },
]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_whose_harness_reported_background_work_is_told_once_after_a_restart() {
    let mut w = World::new(Setup::new(&script(BACKGROUNDS_ITS_CHECK))).await;
    w.send("Run the long check").await;
    w.until(
        "the harness reports work in a turn that is held open",
        |s| {
            s.leases()
                .any(|l| l.run.agent == w.lead && l.background && l.state == LeaseState::Running)
        },
    )
    .await;
    let lead = w.state().agent(w.lead).unwrap().clone();
    let wait = *lead.waits.keys().next().expect("the project lead waits");
    w.restart().await;
    woken_and_told(&w, wait).await;
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_graceful_shutdown_tells_an_agent_whose_running_turn_has_background_work_once() {
    let (mut w, _wait) = waiting_on_its_check(false).await;
    let started = LeaseEvent::TurnStarted { given: Vec::new() };
    record_lease_events(&w, vec![started, LeaseEvent::BackgroundWork]).await;
    assert!(
        w.state()
            .leases()
            .any(|l| l.run.agent == w.lead && l.state == LeaseState::Running && l.background),
        "its lease is running with background work"
    );
    w.restart().await;
    w.settle().await;
    assert_eq!(restart_notices(&w), 1, "one notice of the restart");
    w.finish().await;
}
