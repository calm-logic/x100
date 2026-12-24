mod common;
#[path = "handoff/rig.rs"]
mod rig;

use rig::*;
use x100_core::action::Request;
use x100_core::effort::{Effort, EffortRange};
use x100_core::event::ProjectEvent;
use x100_core::id::TaskId;
use x100_core::project::SettingChange;
use x100_core::run::{
    EndReason, HandoffCause, InFlight, LeaseEvent, LeaseStart, LeaseState, PlannedReason,
};
use x100_core::task::TaskState;
use x100_core::tool::{TaskOp, ToolCall};

const NEEDS_MORE: &str = r#"  { call = { task = { update = { task = "{{input:Task}}", progress = { note = "EFFORT-MORE: this needs more.", done = 30 }, effort = "max" } } } },"#;
const BACKGROUND: &str = "  { background = true },";

fn turns(word: &str, work: &str, last_of_all: &str) -> String {
    format!(
        r#"{set_up}
[[turn]]
when = {{ input_contains = "HAND OFF" }}
repeat = true
steps = [
  {{ call = {{ task = {{ update = {{ task = "{{{{input:Task}}}}", progress = {{ note = "{word}-HANDOFF-NOTE: the work is half done; next, finish it.", done = 60 }} }} }} }} }},
{last_of_all}
]

[[turn]]
when = {{ start_pack_contains = "{word}-HANDOFF-NOTE" }}
repeat = true
steps = [
  {{ call = {{ report = {{ task = "{{{{input:Task}}}}", outcome = "completed", summary = "{word} finished from the note.", coverage = [{{ spec = "specs/request.md#request", requirement = "Hand work between connections", met = true, how = "The work described by the task reached the reported state." }}] }} }} }},
]

[[turn]]
when = {{ input_contains = "A task for you: SCENARIO {word}" }}
steps = [
  {{ call = {{ task = {{ update = {{ task = "{{{{input:Task}}}}", progress = {{ note = "{word}-EARLY-NOTE", done = 20 }} }} }} }} }},
{work}
]
"#,
        set_up = set_up(word)
    )
}

type Change<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>>;

const HELD: &str = r#"  { run = "while [ ! -e release ]; do sleep 0.05; done; rm -f release" },"#;

async fn planned(
    word: &str,
    work: &str,
    reason: PlannedReason,
    change: Option<fn(&Rig) -> Change<'_>>,
) -> (Rig, TaskId, x100_core::fold::LeaseRecord) {
    planned_ending(word, work, reason, change, "").await
}

async fn planned_ending(
    word: &str,
    work: &str,
    reason: PlannedReason,
    change: Option<fn(&Rig) -> Change<'_>>,
    last_of_all: &str,
) -> (Rig, TaskId, x100_core::fold::LeaseRecord) {
    let rig = Rig::start(&word.to_lowercase(), &turns(word, work, last_of_all)).await;
    rig.client
        .change_setting(rig.project, SettingChange::Effort(EffortRange::FULL))
        .await
        .unwrap();
    let task = rig.brief(word).await;
    let lead = rig.lead;
    if let Some(change) = change {
        let held = rig.begins(lead, "run").await;
        change(&rig).await;
        std::fs::write(rig.worktree(lead).join("release"), "").unwrap();
        assert_eq!(rig.state().lease(held).unwrap().state, LeaseState::Running);
    }
    rig.until("the task is reported", |p| {
        (!matches!(
            p.task(task)?.state,
            TaskState::Pending(_) | TaskState::InProgress(_)
        ))
        .then_some(())
    })
    .await;

    let log = rig.log().await;
    let started = log
        .iter()
        .position(|e| matches!(&e.event, ProjectEvent::Lease { event: LeaseEvent::HandoffStarted(r), .. } if *r == reason))
        .unwrap_or_else(|| {
            let leases: Vec<_> = rig
                .leases_of(lead)
                .into_iter()
                .map(|d| (d.grant.effort, d.grant.why, d.state))
                .collect();
            let task = rig.state().task(task).cloned();
            panic!("no planned handoff began: {leases:#?}\n{task:#?}")
        });
    let ProjectEvent::Lease { lease: old, .. } = log[started].event else {
        unreachable!()
    };
    let note = log
        .iter()
        .position(|e| matches!(&e.event, ProjectEvent::ActionProposed(a)
            if matches!(&a.request, Request::Tool { lease, call: ToolCall::Task(TaskOp::Update { progress: Some(progress), .. }) }
                if *lease == old && progress.note.starts_with(&format!("{word}-HANDOFF-NOTE")))))
        .expect("the old connection's last turn writes the note");
    let ended = log
        .iter()
        .enumerate()
        .skip(note)
        .find_map(|(i, e)| {
            matches!(&e.event, ProjectEvent::Lease { lease, event: LeaseEvent::TurnEnded } if *lease == old)
                .then_some(i)
        })
        .expect("the last turn ends");
    let new = rig
        .leases_since(lead, old)
        .get(1)
        .cloned()
        .expect("a new connection");
    let new_started = log
        .iter()
        .position(|e| matches!(&e.event, ProjectEvent::Run { run, event: x100_core::run::RunEvent::LeaseGranted { generation, .. } } if x100_core::run::Lease { run: *run, generation: *generation } == new.lease))
        .unwrap();
    assert!(
        started < note && note < ended && ended < new_started,
        "the handoff begins, the note is written, the old connection ends, then the new one starts"
    );
    assert_eq!(
        rig.state().lease(old).unwrap().state,
        LeaseState::Ended(EndReason::HandedOff(reason))
    );
    let LeaseStart::Handoff(h) = &new.grant.why else {
        panic!(
            "the new connection's record names the handoff: {:?}",
            new.grant.why
        )
    };
    assert_eq!(h.replaces, old);
    assert_eq!(h.cause, HandoffCause::Planned(reason));
    assert_eq!(h.in_flight, InFlight::Nothing);
    let pack = rig.start_pack(new.lease).await;
    assert!(
        pack.contains(&format!(
            "Progress note (60% done): {word}-HANDOFF-NOTE: the work is half done"
        )),
        "{pack}"
    );
    assert!(pack.contains("You take over"), "{pack}");
    (rig, task, new)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_below_its_tasks_new_effort_hands_off() {
    let (rig, task, new) = planned("EFFORT", NEEDS_MORE, PlannedReason::EffortChanged, None).await;
    let needs = rig
        .state()
        .task(task)
        .unwrap()
        .state
        .assignment()
        .unwrap()
        .effort;
    assert_eq!(needs, Effort::Max);
    assert_eq!(new.grant.effort, Effort::Max);
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_last_turn_that_leaves_work_in_the_background_still_hands_off() {
    let reason = PlannedReason::EffortChanged;
    let (rig, _, new) = planned_ending("EFFORT", NEEDS_MORE, reason, None, BACKGROUND).await;
    assert_eq!(new.grant.effort, Effort::Max);
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_whose_harness_the_builder_disallows_hands_off() {
    fn disallow(rig: &Rig) -> Change<'_> {
        Box::pin(async move {
            let harness = rig.client.with_state(|s| {
                s.daemon
                    .harnesses()
                    .find(|h| {
                        h.kind == x100_core::harness::HarnessKind::Custom { name: CHEAP.into() }
                    })
                    .map(|h| h.id)
            });
            let change = SettingChange::Allow {
                harness: harness.expect("the cheap provider"),
                allowed: false,
            };
            rig.client
                .change_setting(rig.project, change)
                .await
                .unwrap();
        })
    }
    let (rig, _, new) = planned(
        "DISALLOW",
        HELD,
        PlannedReason::Disallowed,
        Some(disallow as fn(&Rig) -> Change<'_>),
    )
    .await;
    assert_eq!(rig.provider(new.lease), DEAR);
    rig.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_connection_below_its_agents_narrowed_range_hands_off() {
    fn narrow(rig: &Rig) -> Change<'_> {
        Box::pin(async move {
            let range = EffortRange::new(Effort::Max, Effort::Max).unwrap();
            rig.client
                .change_setting(rig.project, SettingChange::Effort(range))
                .await
                .unwrap();
        })
    }
    let (rig, _, new) = planned(
        "NARROW",
        HELD,
        PlannedReason::RangeNarrowed,
        Some(narrow as fn(&Rig) -> Change<'_>),
    )
    .await;
    assert_eq!(new.grant.effort, Effort::Max);
    rig.finish().await;
}
