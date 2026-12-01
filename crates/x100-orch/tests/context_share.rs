//! A driver's context is kept under the daemon's `retire_at_context` share of its window (50%):
//! no turn starts on a driver past it. A worker's turn mid-task fills its context past the share
//! and ends with its task neither reported nor waited on, so a nudge brings its next turn. Before
//! that turn the driver compacts, or, where its harness cannot compact or compacting leaves it
//! past the share, a new driver takes the work over from the progress note, with no last turn on
//! the full one. On the fake harness and the fake clock.

mod common;

use common::*;
use x100_core::driver::{
    BringUnder, ContextFill, DriverEvent, DriverState, EndReason, HandoffCause, InFlight,
    OverShare, PlannedReason, RetireReason, StartReason,
};
use x100_core::event::ProjectEvent;
use x100_core::fold::{DriverRecord, ProjectState};
use x100_core::id::{AgentId, DriverId};
use x100_core::money::Percent;
use x100_core::task::TaskState;

/// The fake harness, with or without compaction, and what a compaction leaves.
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
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "Start: " }}
steps = [
  {{ call = {{ form_team = {{ leads = [{{ role = "Dev", charter = "Does the work.", effort = {{ min = "low", max = "high" }}, budget = 1000000 }}] }} }}, save = "team" }},
  {{ call = {{ delegate = {{ to = {{ child = "{{{{team.Dev}}}}" }}, task = {{ new = {{ title = "{{{{input:Start}}}}", ask = "As named.", attachments = [] }} }}, effort = "low" }} }} }},
  {{ call = {{ report = {{ task = "{{{{input:Current task}}}}", outcome = "completed", summary = "Handed to Dev." }} }} }},
]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n", input_contains = "Report on: " }}
repeat = true
steps = [{{ call = {{ review = {{ task = "{{{{input:Report on}}}}", verdict = "accept" }} }} }}]

[[turn]]
when = {{ start_pack_contains = "ROLE: Chief\n" }}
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

fn dev_drivers(s: &ProjectState, dev: AgentId) -> Vec<&DriverRecord> {
    s.agent(dev)
        .unwrap()
        .drivers
        .iter()
        .filter_map(|d| s.driver(*d))
        .collect()
}

fn done(s: &ProjectState, title: &str) -> bool {
    s.tasks()
        .any(|t| t.task.title == title && matches!(t.state, TaskState::Done(..)))
}

/// `driver`'s events, in the order the log holds them.
fn events_of(w: &World, driver: DriverId) -> Vec<DriverEvent> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Driver { driver: d, event } if d == driver => Some(event),
            _ => None,
        })
        .collect()
}

fn over(then: BringUnder) -> DriverEvent {
    DriverEvent::OverShare(OverShare {
        fill: ContextFill {
            used: 120_000,
            window: 200_000,
        },
        share: Percent::new(50).unwrap(),
        then,
    })
}

/// Dev's work on `title`, until it is done: its first turn ends mid-task at 60% of the window.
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
    let ds = dev_drivers(&s, dev);
    assert_eq!(ds.len(), 1, "the same driver goes on after compacting");
    let events = events_of(&w, ds[0].driver.id);
    let at = events
        .iter()
        .position(|e| *e == over(BringUnder::Compact))
        .unwrap_or_else(|| panic!("the Log shows the forced compaction: {events:?}"));
    assert_eq!(
        events[at - 1..at + 4],
        [
            DriverEvent::TurnEnded,
            over(BringUnder::Compact),
            DriverEvent::CompactionStarted,
            DriverEvent::ContextReported(ContextFill {
                used: 3_000,
                window: 200_000
            }),
            DriverEvent::Compacted,
        ],
        "{events:?}"
    );
    assert!(
        matches!(events[at + 4], DriverEvent::TurnStarted { .. }),
        "its next turn starts on the compacted driver: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, DriverEvent::HandoffStarted(_))),
        "{events:?}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_past_half_its_window_on_a_harness_that_cannot_compact_gets_a_new_driver() {
    let w = world(false, 3_000).await;
    let dev = run(&w, "full-nocompact").await;
    let s = w.state();
    let ds = dev_drivers(&s, dev);
    assert_eq!(ds.len(), 2, "a new driver takes the work over");
    let (old, new) = (ds[0], ds[1]);
    assert_eq!(old.turns, 1, "no last turn runs past the share");
    assert_eq!(
        old.state,
        DriverState::Ended(EndReason::Retired(RetireReason::ContextFull))
    );
    let events = events_of(&w, old.driver.id);
    assert_eq!(
        events[events.len() - 2..],
        [
            over(BringUnder::CannotCompact),
            DriverEvent::Retired(RetireReason::ContextFull)
        ],
        "{events:?}"
    );
    assert_handed_over(&w, old, new);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_still_past_half_its_window_after_compacting_gets_a_new_driver() {
    let w = world(true, 150_000).await;
    let dev = run(&w, "full-stillover").await;
    let s = w.state();
    let ds = dev_drivers(&s, dev);
    assert_eq!(ds.len(), 2, "a new driver takes the work over");
    let (old, new) = (ds[0], ds[1]);
    assert_eq!(old.turns, 1, "no turn runs past the share");
    let events = events_of(&w, old.driver.id);
    let still = DriverEvent::OverShare(OverShare {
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
            DriverEvent::CompactionStarted,
            DriverEvent::ContextReported(ContextFill {
                used: 150_000,
                window: 200_000
            }),
            DriverEvent::Compacted,
            still,
            DriverEvent::Retired(RetireReason::ContextFull),
        ],
        "{events:?}"
    );
    assert_handed_over(&w, old, new);
    w.finish().await;
}

/// The new driver takes the old one's work over as a planned handoff, from the progress note.
fn assert_handed_over(w: &World, old: &DriverRecord, new: &DriverRecord) {
    let StartReason::Handoff(h) = &new.driver.why else {
        panic!("the new driver takes the work over: {:?}", new.driver.why)
    };
    assert_eq!(h.replaces, old.driver.id);
    assert_eq!(h.cause, HandoffCause::Planned(PlannedReason::ContextFull));
    assert_eq!(h.in_flight, InFlight::Nothing);
    let pack = w
        .orch
        .start_pack(w.project, new.driver.id)
        .expect("the new driver's start pack");
    assert!(pack.contains("FULL-NOTE: half done"), "{pack}");
    assert!(pack.contains("You take over"), "{pack}");
}
