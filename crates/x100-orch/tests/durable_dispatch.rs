mod common;

use std::path::Path;
use std::time::Duration;

use common::*;
use x100_core::agent::AgentEvent;
use x100_core::comment::Target;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, InboxItemId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::message::Route;
use x100_core::party::Actor;
use x100_core::run::{
    Failure, HandoffCause, Lease, LeaseEvent, LeaseStart, LeaseState, RunEvent, TakeoverCause,
};
use x100_core::task::TaskEvent;
use x100_core::thread::{InputKind, ItemBody, ReadState};

const HEAD: &str = r#"
[harness]
name = "fake-dispatch"
supports = { holds_calls = true }

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }
"#;

const TAIL: &str = r#"
[[turn]]
when = { input_contains = "STEER-" }
repeat = true
steps = [{ text = "Took the steer." }]

[[turn]]
repeat = true
steps = [{ text = "noted" }]
"#;

fn script(turns: &[(&str, &str)]) -> String {
    let turns: String = turns
        .iter()
        .map(|(start, steps)| {
            format!(
                "\n[[turn]]\nwhen = {{ input_contains = \"Start: {start}\" }}\nsteps = {steps}\n"
            )
        })
        .collect();
    format!(
        r#"{HEAD}
[[turn]]
when = {{ input_contains = "Start: held" }}
steps = [{{ text = "Started." }}]
{turns}{TAIL}"#
    )
}

fn steer_script(flag: &Path, closed: &Path) -> String {
    let (flag, closed) = (flag.display(), closed.display());
    let wait = |f: &dyn std::fmt::Display| {
        format!(r#"{{ run = "while [ ! -f '{f}' ]; do sleep 0.05; done" }}"#)
    };
    let (wait_flag, wait_closed) = (wait(&flag), wait(&closed));
    let look = r#"{ call = { read_log = { from = 1, limit = 5 } } }"#;
    let unreported = r#"{ call = { read_log = { from = 1, limit = 5 } }, shown = "call" }"#;
    let started = r#"{ call = { update_task = { task = "{{input:Current task}}", progress = { note = "Started.", done = 5 } } } }"#;
    let post_unreported = r#"{ call = { post = { to = "{{input:Current task}}", text = "Still on it." } }, shown = "call" }"#;
    format!(
        r#"{HEAD}
[[turn]]
when = {{ input_contains = "Start: steer-unread" }}
steps = [{look}, {wait_flag}, {unreported}, {{ text = "Turn over." }}]

[[turn]]
when = {{ input_contains = "Start: steer-read" }}
steps = [{look}, {wait_flag}, {look}, {{ text = "Turn over." }}]

[[turn]]
when = {{ start_pack_contains = "ROLE: Lead\n", input_contains = "Start: steer-closed" }}
steps = [
  {{ call = {{ form_team = {{ team_leads = [{{ role = "Tech", charter = "Builds.", effort = {{ min = "low", max = "high" }}, budget = 5000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Tech}}}}" }}, task = {{ new = {{ title = "Steer-closed work", ask = "Build it.", attachments = [] }} }}, effort = "low" }} }} }},
  {{ call = {{ wait = {{ task = "{{{{input:Current task}}}}", progress = {{ note = "Delegated.", done = 10 }} }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Tech\n", input_contains = "Current task: " }}
steps = [{started}, {wait_flag}, {post_unreported}, {wait_closed}, {{ text = "Turn over." }}]
{TAIL}"#
    )
}

fn next(lease: Lease) -> Lease {
    Lease {
        run: lease.run,
        generation: lease.generation + 1,
    }
}

fn lease_events(w: &World, lease: Lease) -> Vec<LeaseEvent> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Lease { lease: l, event } if l == lease => Some(event),
            _ => None,
        })
        .collect()
}

fn granted(w: &World, lease: Lease) -> bool {
    w.log().iter().any(|e| {
        matches!(&e.event,
            ProjectEvent::Run { run, event: RunEvent::LeaseGranted { generation, .. } }
                if *run == lease.run && *generation == lease.generation)
    })
}

fn given_at_start(w: &World, lease: Lease) -> Vec<InboxItemId> {
    lease_events(w, lease)
        .into_iter()
        .find_map(|e| match e {
            LeaseEvent::TurnStarted { given } => Some(given),
            _ => None,
        })
        .unwrap_or_default()
}

fn told(w: &World) -> Vec<InboxItem> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Agent {
                event: AgentEvent::Delivered { what, .. },
                ..
            } => Some(what),
            _ => None,
        })
        .filter(|what| {
            matches!(
                what,
                InboxItem::TurnFailed { .. } | InboxItem::CouldNotStart { .. }
            )
        })
        .collect()
}

fn only_lease(s: &ProjectState) -> Lease {
    let mut leases = s.leases().map(|d| d.lease);
    let lease = leases.next().expect("a connection");
    assert!(leases.next().is_none(), "one connection so far");
    lease
}

async fn next_settles(w: &World, lease: Lease) {
    w.until("the next generation runs and ends its turn", |s| {
        s.lease(next(lease))
            .is_some_and(|d| d.turns > 0 && d.state != LeaseState::Running)
    })
    .await;
    w.settle().await;
}

async fn thread_shows(w: &World, agent: AgentId, what: &str, found: impl Fn(&ItemBody) -> bool) {
    let started = std::time::Instant::now();
    loop {
        let items = w.store.threads.read_agent(agent, None, 1_000).unwrap();
        if items.iter().any(|(_, i)| found(&i.body)) {
            return;
        }
        assert!(
            started.elapsed() < WAIT,
            "timed out waiting until {what}\n{}",
            w.summary()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_granted_but_never_carried_out_is_carried_out_once_after_a_crash() {
    let mut w = World::new(Setup::new(&script(&[]))).await;
    let mut held = w.orch.hold_starts_after_grant(None);
    w.send("Start: held").await;
    let lease = tokio::time::timeout(WAIT, held.recv())
        .await
        .expect("a start is granted")
        .expect("the hook reports it");
    let before = w.state().lease(lease).expect("the grant").clone();
    assert!(granted(&w, lease), "the intent is in the log");
    assert_eq!(before.state, LeaseState::Starting);
    assert!(
        lease_events(&w, lease).is_empty(),
        "no receipt: {:?}",
        lease_events(&w, lease)
    );
    assert!(w.starts().is_empty(), "the fake started 0 times");

    w.crash().await;
    next_settles(&w, lease).await;

    let s = w.state();
    assert_eq!(
        w.starts(),
        vec![next(lease)],
        "exactly one start, one generation on"
    );
    assert_eq!(
        format!("{:?}", s.lease(lease).unwrap().state),
        "Ended(Rewound)",
        "the intent is rewound, not failed"
    );
    assert_eq!(
        s.lease(next(lease)).unwrap().grant.why,
        before.grant.why,
        "granted again for the same reason"
    );
    assert_eq!(s.leases().count(), 2, "no third connection");
    assert!(told(&w).is_empty(), "{:?}", told(&w));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_whose_prompt_was_accepted_is_taken_over_after_a_crash() {
    let stalls = r#"[{ text = "Working." }, { stall = true }]"#;
    let mut w = World::new(Setup::new(&script(&[("accepted", stalls)]))).await;
    w.send("Start: accepted").await;
    thread_shows(
        &w,
        w.lead,
        "the connection says it is working",
        |b| matches!(b, ItemBody::Text { text } if text == "Working."),
    )
    .await;
    let lease = only_lease(&w.state());

    w.crash().await;
    w.rescript(&script(&[("accepted", r#"[{ text = "Carried on." }]"#)]));
    next_settles(&w, lease).await;

    let s = w.state();
    assert_eq!(
        w.starts(),
        vec![lease, next(lease)],
        "the ordinary takeover"
    );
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
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_whose_prompt_was_never_accepted_is_rewound_not_failed_after_a_crash() {
    let stalls = "[{ stall = true }]";
    let mut w = World::new(Setup::new(&script(&[("unaccepted", stalls)]))).await;
    w.send("Start: unaccepted").await;
    w.until("the connection's turn starts", |s| {
        s.leases().any(|d| d.state == LeaseState::Running)
    })
    .await;
    let lease = only_lease(&w.state());
    let why = w.state().lease(lease).unwrap().grant.why.clone();
    let given = given_at_start(&w, lease);
    assert!(!given.is_empty());

    w.crash().await;
    w.rescript(&script(&[(
        "unaccepted",
        r#"[{ text = "Started over." }]"#,
    )]));
    next_settles(&w, lease).await;

    let s = w.state();
    assert_eq!(w.starts(), vec![lease, next(lease)]);
    assert_eq!(
        format!("{:?}", s.lease(lease).unwrap().state),
        "Ended(Rewound)",
        "rewound, not failed"
    );
    assert!(
        !lease_events(&w, lease)
            .iter()
            .any(|e| matches!(e, LeaseEvent::Failed(_))),
        "no failure is counted: {:?}",
        lease_events(&w, lease)
    );
    assert!(
        told(&w).is_empty(),
        "nobody is told of a failure: {:?}",
        told(&w)
    );
    assert_eq!(s.lease(next(lease)).unwrap().grant.why, why);
    let again = given_at_start(&w, next(lease));
    assert!(
        given.iter().all(|i| again.contains(i)),
        "what the rewound start was given is given again: {given:?} then {again:?}"
    );
    w.finish().await;
}

fn previews(w: &World) -> usize {
    w.log()
        .iter()
        .filter(|e| matches!(e.event, ProjectEvent::PreviewSet { .. }))
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_whose_first_call_took_effect_before_any_output_is_taken_over_not_rewound_after_a_crash()
 {
    let unseen = r#"[{ call = { set_preview = { url = "http://effect.test" } }, shown = "nothing" }, { stall = true }]"#;
    let mut w = World::new(Setup::new(&script(&[("effect", unseen)]))).await;
    w.send("Start: effect").await;
    let started = std::time::Instant::now();
    while previews(&w) == 0 {
        assert!(
            started.elapsed() < WAIT,
            "the call never took effect\n{}",
            w.summary()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let lease = only_lease(&w.state());

    w.crash().await;
    w.rescript(&script(&[("effect", r#"[{ text = "Carried on." }]"#)]));
    next_settles(&w, lease).await;

    let s = w.state();
    assert_eq!(
        s.lease(lease).unwrap().state,
        LeaseState::Failed(Failure::DaemonRestarted),
        "a start that took effect is taken over, not rewound"
    );
    assert!(
        matches!(&s.lease(next(lease)).unwrap().grant.why,
            LeaseStart::Handoff(h) if h.replaces == lease),
        "{:?}",
        s.lease(next(lease)).unwrap().grant.why
    );
    assert_eq!(previews(&w), 1, "the call is not repeated");
    w.finish().await;
}

struct Steered {
    w: World,
    agent: AgentId,
    task: TaskId,
    closed: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

async fn steered(start: &str, marker: &str, delegated: bool) -> Steered {
    let dir = tempfile::tempdir().unwrap();
    let (flag, closed) = (dir.path().join("go.flag"), dir.path().join("closed.flag"));
    let script = steer_script(&flag, &closed);
    let mut setup = Setup::new(&script);
    setup.serial = false;
    let w = World::new(setup).await;
    let sent = w.send(start).await;
    let (agent, task) = match delegated {
        false => (w.lead, sent),
        true => {
            w.until("the project lead delegates to Tech", |s| {
                tech_task(s).is_some()
            })
            .await;
            tech_task(&w.state()).unwrap()
        }
    };
    thread_shows(&w, agent, "the first call's result", |b| {
        matches!(b, ItemBody::ToolResult { .. })
    })
    .await;
    w.orch
        .comment(
            w.project,
            Target::Task(task),
            format!("{marker}: change direction now"),
            None,
            None,
        )
        .await
        .unwrap();
    std::fs::write(&flag, "go").unwrap();
    let marker = marker.to_owned();
    thread_shows(&w, agent, "the steer is given", move |b| {
        matches!(b, ItemBody::Input { kind: InputKind::Steer, text, .. } if text.contains(&marker))
    })
    .await;
    Steered {
        w,
        agent,
        task,
        closed,
        _dir: dir,
    }
}

fn tech_task(s: &ProjectState) -> Option<(AgentId, TaskId)> {
    let tech = s.agents().find(|a| a.role == "Tech")?.id;
    let task = s
        .tasks()
        .find(|t| t.state.assignment().is_some_and(|a| a.assignee == tech))?;
    Some((tech, task.task.id))
}

fn steer_items(w: &World, agent: AgentId, marker: &str) -> (Vec<InboxItemId>, Option<ReadState>) {
    let items = w.store.threads.read_agent(agent, None, 1_000).unwrap();
    let mut steers = items.into_iter().filter_map(|(_, i)| match i.body {
        ItemBody::Input {
            kind: InputKind::Steer,
            text,
            inbox,
        } if text.contains(marker) => Some((inbox, i.read_state)),
        _ => None,
    });
    let steer = steers.next().expect("the steer is in the run thread");
    assert!(steers.next().is_none(), "the steer is given once");
    steer
}

fn turns_given(w: &World, items: &[InboxItemId]) -> usize {
    w.log()
        .iter()
        .filter(|e| {
            matches!(&e.event,
                ProjectEvent::Lease { event: LeaseEvent::TurnStarted { given }, .. }
                    if items.iter().any(|i| given.contains(i)))
        })
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_never_confirmed_read_reaches_the_next_turn_once() {
    let Steered { w, agent, _dir, .. } =
        steered("Start: steer-unread", "STEER-UNREAD", false).await;
    w.settle().await;
    let (items, read) = steer_items(&w, agent, "STEER-UNREAD");
    assert_eq!(read, Some(ReadState::Unread));
    assert_eq!(
        turns_given(&w, &items),
        1,
        "the steer's items start one later turn\n{}",
        w.summary()
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_confirmed_read_is_not_given_again() {
    let Steered { w, agent, _dir, .. } = steered("Start: steer-read", "STEER-READ", false).await;
    w.settle().await;
    let (items, read) = steer_items(&w, agent, "STEER-READ");
    assert_eq!(read, Some(ReadState::Read));
    assert_eq!(turns_given(&w, &items), 0, "the steer is not repeated");
    w.finish().await;
}

fn told_back(w: &World, agent: AgentId, task: TaskId, marker: &str) {
    let (items, read) = steer_items(w, agent, marker);
    assert_eq!(read, Some(ReadState::Unread));
    let s = w.state();
    assert!(
        s.leases()
            .filter(|d| d.run.agent == agent && d.run.task == Some(task))
            .all(|d| s.run(d.lease.run).is_some_and(|r| !r.is_open())),
        "the steered run is closed"
    );
    let waiting: Vec<_> = s.agent(agent).unwrap().inbox.waiting().collect();
    let back = turns_given(w, &items) == 1 || items.iter().all(|i| waiting.contains(i));
    assert!(
        back,
        "the steer's items are back in the inbox\n{}",
        w.summary()
    );
    let notices: Vec<_> = s
        .messages()
        .filter(|m| m.message.route == Route::DaemonToBuilder)
        .map(|m| m.message.body.clone())
        .collect();
    assert!(
        notices.iter().any(|b| b.contains(marker)),
        "the builder, who sent the steer, is told: {notices:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_unread_when_its_run_closes_under_a_turn_that_ends_normally_goes_back_and_its_sender_is_told()
 {
    let Steered {
        w,
        agent,
        task,
        closed,
        _dir,
    } = steered("Start: steer-closed", "STEER-CLOSED", true).await;
    let cancelled = TaskEvent::Cancelled {
        reason: "No longer needed.".into(),
    };
    w.store
        .log
        .append(
            Actor::Builder,
            ProjectEvent::Task {
                task,
                event: cancelled,
            },
        )
        .expect("the run closes with no interrupt");
    std::fs::write(&closed, "go").unwrap();
    w.settle().await;
    told_back(&w, agent, task, "STEER-CLOSED");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_unread_when_the_builder_cancels_its_task_goes_back_and_its_sender_is_told() {
    let Steered {
        w,
        agent,
        task,
        _dir,
        ..
    } = steered("Start: steer-closed", "STEER-CANCELLED", true).await;
    let cancel = serde_json::from_value(serde_json::json!({
        "task": task,
        "state": "cancel",
        "reason": "No longer needed.",
    }))
    .unwrap();
    w.orch
        .update_issue(w.project, cancel)
        .await
        .expect("the builder cancels the task");
    w.until(
        "the steered turn ends and the builder hears of the steer",
        |s| {
            let told = s.messages().any(|m| {
                m.message.route == Route::DaemonToBuilder
                    && m.message.body.contains("STEER-CANCELLED")
            });
            let ended = s
                .leases()
                .filter(|d| d.run.agent == agent)
                .all(|d| d.state != LeaseState::Running);
            told && ended
        },
    )
    .await;
    let interrupted = w.log().iter().any(|e| {
        matches!(&e.event,
            ProjectEvent::Lease { lease, event: LeaseEvent::TurnInterrupted }
                if w.state().lease(*lease).is_some_and(|d| d.run.agent == agent))
    });
    assert!(
        interrupted,
        "the cancel interrupts the turn\n{}",
        w.summary()
    );
    told_back(&w, agent, task, "STEER-CANCELLED");
    w.finish().await;
}
