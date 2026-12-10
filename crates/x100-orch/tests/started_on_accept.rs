mod common;

use common::*;
use serde_json::json;
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::run::{
    Failure, HandoffCause, Lease, LeaseEvent, LeaseStart, LeaseState, TakeoverCause,
};
use x100_core::task::{TaskEvent, TaskState};

const HEAD: &str = r#"
[harness]
name = "fake-started"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Hand out X" }
steps = [
  { call = { delegate = { name = "Coder", task = { new = { title = "Part X", ask = "Build X.", attachments = [] } }, effort = "low" } } },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Coder has X." } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Raise the waitlist" }
steps = [
  { call = { task = { raise = { title = "Waitlist", ask = "Build the waitlist.", attachments = [] } } } },
  { text = "Raised." },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "neither reported nor waited on" }
steps = [
  { call = { wait = { task = "{{input:Task}}", progress = { note = "Mine until I hand it out." } } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "A task was raised for you to hand out: Fix the login" }
steps = [
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "Mine until I hand it out." } } } },
]
"#;

const TAIL: &str = r#"
[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

fn script(coder: &str) -> String {
    format!(
        "{HEAD}\n[[turn]]\nwhen = {{ start_pack_contains = \"NAME: Coder\\n\", input_contains = \"A task for you: Part X\" }}\nsteps = {coder}\n{TAIL}"
    )
}

const WORKS: &str = r#"[
  { sleep_ms = 600 },
  { text = "On X." },
  { call = { wait = { task = "{{input:Task}}", progress = { note = "On X." } } } },
]"#;

fn titled(s: &ProjectState, title: &str) -> Option<TaskId> {
    s.tasks().find(|t| t.task.title == title).map(|t| t.task.id)
}

fn coder_lease(s: &ProjectState) -> Option<Lease> {
    let coder = s.agents().find(|a| a.name == "Coder")?.id;
    s.leases()
        .filter(|d| d.run.agent == coder)
        .map(|d| d.lease)
        .min_by_key(|l| l.generation)
}

fn next(lease: Lease) -> Lease {
    Lease {
        run: lease.run,
        generation: lease.generation + 1,
    }
}

fn started_at(log: &[Envelope<ProjectEvent>], task: TaskId) -> usize {
    let starts: Vec<usize> = log
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            matches!(&e.event, ProjectEvent::Task { task: t, event: TaskEvent::Started } if *t == task)
        })
        .map(|(i, _)| i)
        .collect();
    assert_eq!(starts.len(), 1, "exactly one Started for {task}");
    assert_eq!(log[starts[0]].by, Actor::Daemon);
    starts[0]
}

fn started_in_accept(log: &[Envelope<ProjectEvent>], task: TaskId) -> Lease {
    let at = started_at(log, task);
    match &log[at - 1].event {
        ProjectEvent::Lease {
            lease,
            event: LeaseEvent::PromptAccepted,
        } => *lease,
        other => panic!("Started follows {other:?}, not a PromptAccepted"),
    }
}

fn accepted_and_started(s: &ProjectState, lease: Lease, task: TaskId) -> (bool, bool) {
    let accepted = s.lease(lease).is_some_and(|d| d.receipts.accepted);
    let started = matches!(s.task(task).unwrap().state, TaskState::InProgress(_));
    (accepted, started)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delegated_task_stays_pending_until_its_prompt_is_accepted_and_starts_in_that_commit() {
    let w = World::new(Setup::new(&script(WORKS))).await;
    w.send("Hand out X").await;
    w.until("Coder's turn runs", |s| {
        coder_lease(s).is_some_and(|l| s.lease(l).unwrap().state == LeaseState::Running)
    })
    .await;
    let s = w.state();
    let (x, lease) = (titled(&s, "Part X").unwrap(), coder_lease(&s).unwrap());
    assert!(
        matches!(&s.task(x).unwrap().state, TaskState::Pending(a) if a.assignee == agent(&s, "Coder")),
        "Pending while the prompt is not accepted: {:?}",
        s.task(x).unwrap().state
    );
    assert_eq!(accepted_and_started(&s, lease, x), (false, false));
    w.until("X is in progress", |s| {
        let (accepted, started) = accepted_and_started(s, lease, x);
        assert_eq!(accepted, started, "accepted and started land in one commit");
        started
    })
    .await;
    assert_eq!(started_in_accept(&w.log(), x), lease);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_before_the_prompt_is_accepted_leaves_the_task_pending_and_counts_no_failure() {
    let mut w = World::new(Setup::new(&script("[{ stall = true }]"))).await;
    w.send("Hand out X").await;
    w.until("Coder's turn runs", |s| {
        coder_lease(s).is_some_and(|l| s.lease(l).unwrap().state == LeaseState::Running)
    })
    .await;
    let s = w.state();
    let (x, lease) = (titled(&s, "Part X").unwrap(), coder_lease(&s).unwrap());
    w.rescript(&script(WORKS));
    w.crash().await;
    w.until("the next connection starts X", |s| {
        accepted_and_started(s, next(lease), x) == (true, true)
    })
    .await;
    let s = w.state();
    assert_eq!(
        format!("{:?}", s.lease(lease).unwrap().state),
        "Ended(Rewound)",
        "rewound, not failed"
    );
    let log = w.log();
    assert!(
        !log.iter().any(|e| matches!(&e.event,
            ProjectEvent::Lease { lease: l, event: LeaseEvent::Failed(_) } if *l == lease)),
        "no failure is counted"
    );
    assert!(
        !log.iter().any(|e| matches!(
            &e.event,
            ProjectEvent::Agent {
                event: x100_core::agent::AgentEvent::Delivered {
                    what: InboxItem::TurnFailed { .. },
                    ..
                },
                ..
            }
        )),
        "nobody is told of a failure"
    );
    assert_eq!(
        started_in_accept(&log, x),
        next(lease),
        "the crashed start left X Pending, and the next accepted prompt started it"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_crash_after_the_prompt_is_accepted_leaves_the_task_in_progress_and_taken_over() {
    let mut w = World::new(Setup::new(&script(
        r#"[{ text = "On X." }, { stall = true }]"#,
    )))
    .await;
    w.send("Hand out X").await;
    w.until("X is in progress", |s| {
        titled(s, "Part X")
            .is_some_and(|x| matches!(s.task(x).unwrap().state, TaskState::InProgress(_)))
    })
    .await;
    let s = w.state();
    let (x, lease) = (titled(&s, "Part X").unwrap(), coder_lease(&s).unwrap());
    w.rescript(&script(WORKS));
    w.crash().await;
    w.until("the next connection takes over", |s| {
        s.lease(next(lease)).is_some_and(|d| d.receipts.accepted)
    })
    .await;
    let s = w.state();
    assert!(matches!(s.task(x).unwrap().state, TaskState::InProgress(_)));
    assert_eq!(
        s.lease(lease).unwrap().state,
        LeaseState::Failed(Failure::DaemonRestarted)
    );
    assert!(
        matches!(&s.lease(next(lease)).unwrap().grant.why,
            LeaseStart::Handoff(h) if h.replaces == lease
                && h.cause == HandoffCause::Takeover(TakeoverCause::Failed(Failure::DaemonRestarted))),
        "{:?}",
        s.lease(next(lease)).unwrap().grant.why
    );
    assert_eq!(
        started_in_accept(&w.log(), x),
        lease,
        "the takeover starts nothing again"
    );
    w.finish().await;
}

fn opened_at(log: &[Envelope<ProjectEvent>], task: TaskId) -> usize {
    log.iter()
        .position(|e| matches!(&e.event, ProjectEvent::TaskOpened { task: t, .. } if t.id == task))
        .expect("the task was opened")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_leads_raised_top_level_task_is_pending_with_it_and_starts_on_its_next_accepted_prompt()
{
    let w = World::new(Setup::new(&script(WORKS))).await;
    w.say("Raise the waitlist").await;
    w.until("the lead starts the waitlist and waits on it", |s| {
        titled(s, "Waitlist")
            .is_some_and(|t| matches!(s.task(t).unwrap().state, TaskState::InProgress(_)))
            && !s.agent(w.lead).unwrap().waits.is_empty()
    })
    .await;
    let log = w.log();
    let s = w.state();
    let waitlist = titled(&s, "Waitlist").unwrap();
    let opened = opened_at(&log, waitlist);
    let raised = ProjectState::fold(&log[..=opened]).unwrap();
    assert!(
        matches!(&raised.task(waitlist).unwrap().state,
            TaskState::Pending(a) if a.assignee == w.lead && a.delegator == Party::Builder),
        "Pending with the lead at once: {:?}",
        raised.task(waitlist).unwrap().state
    );
    let at = started_at(&log, waitlist);
    let turn = log[..at]
        .iter()
        .rposition(|e| {
            matches!(
                &e.event,
                ProjectEvent::Lease {
                    event: LeaseEvent::TurnStarted { .. },
                    ..
                }
            )
        })
        .expect("a turn started before it");
    assert!(
        turn > opened,
        "it starts on the lead's next turn, not the one that raised it"
    );
    let ProjectEvent::Lease { lease, .. } = &log[turn].event else {
        unreachable!()
    };
    assert_eq!(s.lease(*lease).unwrap().run.agent, w.lead);
    assert!(
        !log[turn..at].iter().any(|e| matches!(&e.event,
            ProjectEvent::Lease { lease: l, event: LeaseEvent::TurnEnded } if l == lease)),
        "within that turn"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_builders_task_wakes_an_idle_lead_and_starts_on_its_accepted_prompt() {
    let w = World::new(Setup::new(&script(WORKS))).await;
    let issue = serde_json::from_value(
        json!({"request_id": "login", "title": "Fix the login", "assignee": "unassigned"}),
    )
    .unwrap();
    let login = w.orch.create_issue(w.project, issue).await.unwrap().task;
    let s = w.state();
    assert!(
        matches!(&s.task(login).unwrap().state,
            TaskState::Pending(a) if a.assignee == w.lead && a.delegator == Party::Builder),
        "Pending with the lead at once: {:?}",
        s.task(login).unwrap().state
    );
    w.until("the woken lead starts it and waits on it", |s| {
        matches!(s.task(login).unwrap().state, TaskState::InProgress(_))
            && !s.agent(w.lead).unwrap().waits.is_empty()
    })
    .await;
    let log = w.log();
    let lease = started_in_accept(&log, login);
    assert_eq!(lease.generation, 1, "the first turn of the lead it woke");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_the_lead_raises_while_at_work_waits_pending_behind_that_work() {
    let w = World::new(Setup::new(&script(WORKS))).await;
    let request = w.send("Raise the waitlist").await;
    w.until("the lead waits on its work after the nudge", |s| {
        titled(s, "Waitlist").is_some() && !s.agent(w.lead).unwrap().waits.is_empty()
    })
    .await;
    let s = w.state();
    let waitlist = titled(&s, "Waitlist").unwrap();
    assert!(
        matches!(&s.task(waitlist).unwrap().state, TaskState::Pending(a) if a.assignee == w.lead),
        "{:?}",
        s.task(waitlist).unwrap().state
    );
    assert_eq!(
        s.current_task(w.lead).map(|t| t.task.id),
        Some(request),
        "the raise does not take the place of the work the lead is on"
    );
    assert!(
        !w.log().iter().any(|e| matches!(&e.event,
            ProjectEvent::Task { task, event: TaskEvent::Started } if *task == waitlist)),
        "its next turn acts for the work it is on, so the waitlist is not started"
    );
    w.finish().await;
}

const IN_ONE_TURN: &str = r#"
[harness]
name = "fake-one-turn"
supports = { holds_calls = true }

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { start_pack_contains = "NAME: Lead\n", input_contains = "Ship the shop" }
steps = [
  { call = { task = { raise = { title = "Shop", ask = "Ship the shop.", attachments = [] } } }, save = "shop" },
  { call = { delegate = { name = "Coder", task = { new = { title = "Part X", ask = "Build X.", attachments = [], parent = "{{shop.task}}" } }, effort = "low" } }, save = "x" },
  { call = { wait = { task = "{{shop.task}}", progress = { note = "Coder has X." } } } },
  { call = { review = { task = "{{x.task}}", verdict = "accept" } } },
  { call = { report = { task = "{{shop.task}}", outcome = "completed", summary = "The shop is in.", no_evidence = "Nothing to show." } } },
]

[[turn]]
when = { start_pack_contains = "NAME: Coder\n", input_contains = "A task for you: Part X" }
steps = [
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "X is in.", no_evidence = "Nothing to show." } } },
]

[[turn]]
repeat = true
steps = [{ text = "Noted." }]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_the_lead_raises_and_works_in_one_turn_starts_on_the_answer_to_its_wait() {
    let mut setup = Setup::new(IN_ONE_TURN);
    setup.serial = false;
    let w = World::new(setup).await;
    w.say("Ship the shop").await;
    w.until("the shop is reported", |s| {
        titled(s, "Shop")
            .is_some_and(|t| matches!(s.task(t).unwrap().state, TaskState::InReview(..)))
    })
    .await;
    let log = w.log();
    let s = w.state();
    let shop = titled(&s, "Shop").unwrap();
    let started = started_at(&log, shop);
    assert!(
        matches!(
            &log[started - 1].event,
            ProjectEvent::Lease {
                event: LeaseEvent::ItemsGiven { .. },
                ..
            }
        ),
        "the shop starts in the commit that gives the lead its wait's answer: {:?}",
        log[started - 1].event
    );
    let reported = log
        .iter()
        .position(|e| {
            matches!(&e.event, ProjectEvent::Task { task, event: TaskEvent::Reported(_) } if *task == shop)
        })
        .unwrap();
    assert!(started < reported, "In progress before its report");
    let lead_turns = log[..reported]
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Lease { lease, event: LeaseEvent::TurnStarted { .. } }
                if s.lease(*lease).is_some_and(|d| d.run.agent == s.project().unwrap().lead))
        })
        .count();
    assert_eq!(
        lead_turns, 1,
        "raised, delegated, waited on and reported in one turn"
    );
}
