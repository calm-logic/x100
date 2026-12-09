use x100_core::agent::Agent;
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::id::{AgentId, RunId};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::run::{Run, RunPurpose};
use x100_core::tool::ToolCall;

use super::{Scene, named, new_task, scene};

fn set(s: &mut Scene, events: Vec<(Actor, ProjectEvent)>) {
    let mut seq = s.state.seq().unwrap().0;
    let mut state = s.state.clone();
    s.append(&mut state, &mut seq, events, false);
    s.state = state;
}

fn bound(s: &mut Scene, change: SettingChange) {
    set(
        s,
        vec![(Actor::Builder, ProjectEvent::SettingChanged(change))],
    );
}

fn reusing(run: RunId, name: Option<&str>) -> ToolCall {
    ToolCall::Delegate {
        reuse: Some(run),
        name: name.map(Into::into),
        task: new_task("Again"),
        effort: Effort::Low,
        priority: Default::default(),
        models: vec![],
        size: None,
    }
}

fn backend_scene() -> (Scene, RunId) {
    let mut s = scene();
    s.lease = Some(s.f.backend_lease);
    let run = s.f.backend_lease.run;
    (s, run)
}

#[test]
fn the_open_children_bound_follows_its_setting_and_its_refusal_names_it() {
    let (mut s, run) = backend_scene();
    let open = s.state.open_work_children(run).count() as u32;
    bound(&mut s, SettingChange::MaxOpenChildren(open + 1));
    let call = named(None, "One more", Effort::Low);
    let after = s.folds(s.f.backend, &call);
    assert_eq!(after.open_work_children(run).count() as u32, open + 1);
    let s = s.on(after);
    let mut s = Scene {
        lease: Some(s.f.backend_lease),
        ..s
    };
    let refusal = s.refused(s.f.backend, &named(None, "And another", Effort::Low));
    assert!(
        refusal.starts_with(&format!(
            "refused by `max_open_children`, which is {}: your run has {} children open",
            open + 1,
            open + 1
        )),
        "{refusal}"
    );
    bound(&mut s, SettingChange::MaxOpenChildren(open + 2));
    s.call(s.f.backend, &named(None, "And another", Effort::Low))
        .expect("one more place admits it");
}

#[test]
fn the_depth_bound_follows_its_setting_and_its_refusal_names_it() {
    let (mut s, run) = backend_scene();
    let child = s.state.delegation_depth(Some(run)) + 1;
    bound(&mut s, SettingChange::MaxDelegationDepth(child - 1));
    let refusal = s.refused(s.f.backend, &named(None, "Deep", Effort::Low));
    assert!(
        refusal.starts_with(&format!(
            "refused by `max_delegation_depth`, which is {}: a child of yours would be {child} \
             delegations below the project lead",
            child - 1
        )),
        "{refusal}"
    );
    bound(&mut s, SettingChange::MaxDelegationDepth(child));
    s.call(s.f.backend, &named(None, "Deep", Effort::Low))
        .expect("at the bound it is admitted");
}

#[test]
fn a_review_run_is_never_reused_and_a_name_is_refused_with_reuse() {
    let (mut s, run) = backend_scene();
    let reviewer = AgentId::from_u128(0x5e5e);
    let review = RunId::from_u128(0x5e5f);
    set(
        &mut s,
        vec![
            (
                Actor::Daemon,
                ProjectEvent::AgentAdded(Agent {
                    id: reviewer,
                    name: "Reviewer".into(),
                }),
            ),
            (
                Actor::Daemon,
                ProjectEvent::RunOpened(Run {
                    id: review,
                    agent: reviewer,
                    purpose: RunPurpose::Review,
                    task: None,
                    parent: Some(run),
                    continues: None,
                }),
            ),
        ],
    );
    let refusal = s.refused(s.f.backend, &reusing(review, None));
    assert_eq!(
        refusal,
        format!(
            "busy: run {review} cannot be reused, since it is a review run, and a review is \
             never reused. There is no queue: a fresh delegation works, so call `delegate` \
             without `reuse`"
        )
    );
    assert_eq!(
        s.state.reuse_by_parent(review),
        s.state.reuse_refused(s.f.backend, review),
        "runs.list says what delegate decides"
    );
    assert!(
        s.refused(s.f.backend, &reusing(review, Some("Other")))
            .contains("leave `name` out")
    );
}
