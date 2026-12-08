mod common;

use common::*;
use x100_core::event::ProjectEvent;
use x100_core::fold::{LeaseRecord, ProjectState};
use x100_core::id::{AgentId, DriverId};
use x100_core::money::Percent;
use x100_core::run::{
    BringUnder, ContextFill, EndReason, HandoffCause, InFlight, LeaseEvent, LeaseState, OverShare,
    PlannedReason, RetireReason, StartReason,
};
use x100_core::task::TaskState;

fn script(compaction: bool, context_after: u64) -> String {
    format!(
        r#"
[harness]
name = "fake-share"
supports = {{ compaction = {compaction} }}

[[model]]
model = "fake-small"
context_window = 200000
efforts = ["low", "medium", "high"]
price = {{ input = 1.0, output = 5.0 }}

[compaction]
context_after = {context_after}
steps = []

[[turn]]
when = {{ start_pack_contains = "ROLE: Lead\n", input_contains = "Start: " }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Dev", charter = "Does the work.", effort = {{ min = "low", max = "high" }}, budget = 1000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Dev}}}}" }}, task = {{ new = {{ title = "{{{{input:Start}}}}", ask = "As named.", attachments = [] }} }}, effort = "low" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Handed to Dev." }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Lead\n", input_contains = "Report on: " }}
repeat = true
steps = [{{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }}]

[[turn]]
when = {{ start_pack_contains = "ROLE: Lead\n" }}
repeat = true
steps = [{{ text = "Noted." }}]

# The nudge after a turn that left the task open: the work is finished.
[[turn]]
when = {{ input_contains = "neither reported nor waited on" }}
repeat = true
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "Finished after the nudge." }} }} }},
]

# The first turn fills the context past half the window and ends mid-task.
[[turn]]
when = {{ input_contains = "A task for you: full-" }}
steps = [
  {{ context = 120000 }},
  {{ call = {{ update_task = {{ task = "{{{{input:Task}}}}", progress = {{ note = "FULL-NOTE: half done; next, finish it.", done = 50 }} }} }} }},
]
"#
    )
}

async fn world(compaction: bool, context_after: u64) -> World {
    let script = script(compaction, context_after);
    World::new(Setup::new(&script)).await
}

fn dev_leases(s: &ProjectState, dev: AgentId) -> Vec<&LeaseRecord> {
    s.agent(dev)
        .unwrap()
        .leases
        .iter()
        .filter_map(|d| s.lease(*d))
        .collect()
}

fn done(s: &ProjectState, title: &str) -> bool {
    s.tasks()
        .any(|t| t.task.title == title && matches!(t.state, TaskState::Done(..)))
}

fn events_of(w: &World, lease: DriverId) -> Vec<LeaseEvent> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Driver { lease: d, event } if d == lease => Some(event),
            _ => None,
        })
        .collect()
}

fn over(then: BringUnder) -> LeaseEvent {
    LeaseEvent::OverShare(OverShare {
        fill: ContextFill {
            used: 120_000,
            window: 200_000,
        },
        share: Percent::new(50).unwrap(),
        then,
    })
}

async fn run(w: &World, title: &str) -> AgentId {
    w.send(&format!("Start: {title}")).await;
    w.until("the task is done", |s| done(s, title)).await;
    w.settle().await;
    w.agent("Dev")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_mid_task_past_half_its_window_compacts_before_its_next_turn() {
    let w = world(true, 3_000).await;
    let dev = run(&w, "full-compact").await;
    let s = w.state();
    let ds = dev_leases(&s, dev);
    assert_eq!(ds.len(), 1, "the same connection goes on after compacting");
    let events = events_of(&w, ds[0].lease.id);
    let at = events
        .iter()
        .position(|e| *e == over(BringUnder::Compact))
        .unwrap_or_else(|| panic!("the Log shows the forced compaction: {events:?}"));
    assert_eq!(
        events[at - 1..at + 4],
        [
            LeaseEvent::TurnEnded,
            over(BringUnder::Compact),
            LeaseEvent::CompactionStarted,
            LeaseEvent::ContextReported(ContextFill {
                used: 3_000,
                window: 200_000
            }),
            LeaseEvent::Compacted,
        ],
        "{events:?}"
    );
    assert!(
        matches!(events[at + 4], LeaseEvent::TurnStarted { .. }),
        "its next turn starts on the compacted connection: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, LeaseEvent::HandoffStarted(_))),
        "{events:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_past_half_its_window_on_a_harness_that_cannot_compact_gets_a_new_connection() {
    let w = world(false, 3_000).await;
    let dev = run(&w, "full-nocompact").await;
    let s = w.state();
    let ds = dev_leases(&s, dev);
    assert_eq!(ds.len(), 2, "a new connection takes the work over");
    let (old, new) = (ds[0], ds[1]);
    assert_eq!(old.turns, 1, "no last turn runs past the share");
    assert_eq!(
        old.state,
        LeaseState::Ended(EndReason::Retired(RetireReason::ContextFull))
    );
    let events = events_of(&w, old.lease.id);
    assert_eq!(
        events[events.len() - 2..],
        [
            over(BringUnder::CannotCompact),
            LeaseEvent::Retired(RetireReason::ContextFull)
        ],
        "{events:?}"
    );
    assert_handed_over(&w, old, new);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_still_past_half_its_window_after_compacting_gets_a_new_connection() {
    let w = world(true, 150_000).await;
    let dev = run(&w, "full-stillover").await;
    let s = w.state();
    let ds = dev_leases(&s, dev);
    assert_eq!(ds.len(), 2, "a new connection takes the work over");
    let (old, new) = (ds[0], ds[1]);
    assert_eq!(old.turns, 1, "no turn runs past the share");
    let events = events_of(&w, old.lease.id);
    let still = LeaseEvent::OverShare(OverShare {
        fill: ContextFill {
            used: 150_000,
            window: 200_000,
        },
        share: Percent::new(50).unwrap(),
        then: BringUnder::StillOver,
    });
    assert_eq!(
        events[events.len() - 6..],
        [
            over(BringUnder::Compact),
            LeaseEvent::CompactionStarted,
            LeaseEvent::ContextReported(ContextFill {
                used: 150_000,
                window: 200_000
            }),
            LeaseEvent::Compacted,
            still,
            LeaseEvent::Retired(RetireReason::ContextFull),
        ],
        "{events:?}"
    );
    assert_handed_over(&w, old, new);
    w.finish().await;
}

fn assert_handed_over(w: &World, old: &LeaseRecord, new: &LeaseRecord) {
    let StartReason::Handoff(h) = &new.lease.why else {
        panic!(
            "the new connection takes the work over: {:?}",
            new.lease.why
        )
    };
    assert_eq!(h.replaces, old.lease.id);
    assert_eq!(h.cause, HandoffCause::Planned(PlannedReason::ContextFull));
    assert_eq!(h.in_flight, InFlight::Nothing);
    let pack = w
        .orch
        .start_pack(w.project, new.lease.id)
        .expect("the new connection's start pack");
    assert!(pack.contains("FULL-NOTE: half done"), "{pack}");
    assert!(pack.contains("You take over"), "{pack}");
}
