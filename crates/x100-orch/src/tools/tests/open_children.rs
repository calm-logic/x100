use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::id::{RunId, TaskId};
use x100_core::party::Actor;
use x100_core::project::SettingChange;
use x100_core::task::{Outcome, Report, TaskEvent, Verdict};

use super::{Scene, named, scene};

fn backend() -> (Scene, RunId) {
    let mut s = scene();
    s.lease = Some(s.f.backend_lease);
    let run = s.f.backend_lease.run;
    (s, run)
}

fn apply(s: &mut Scene, events: Vec<ProjectEvent>) {
    let mut state = s.state.clone();
    let mut seq = state.seq().unwrap().0;
    let batch = events
        .into_iter()
        .map(|e| match e {
            ProjectEvent::SettingChanged(_) => (Actor::Builder, e),
            e => (Actor::Daemon, e),
        })
        .collect();
    s.append(&mut state, &mut seq, batch, false);
    s.state = state;
}

fn task_event(task: TaskId, event: TaskEvent) -> ProjectEvent {
    ProjectEvent::Task { task, event }
}

fn limit(s: &mut Scene, n: u32) {
    apply(
        s,
        vec![ProjectEvent::SettingChanged(
            SettingChange::MaxOpenChildren(n),
        )],
    );
}

fn delegate_more(s: &mut Scene, n: usize) {
    limit(s, 1000);
    for i in 0..n {
        let after = s.folds(
            s.f.backend,
            &named(None, &format!("Extra {i}"), Effort::Low),
        );
        s.state = after;
    }
}

fn held(s: &Scene, run: RunId) -> Vec<(RunId, TaskId)> {
    s.state
        .open_work_children(run)
        .filter_map(|child| {
            let agent = s.state.runs().find(|r| r.run.id == child)?.run.agent;
            let task = *s.state.agent(agent)?.open_tasks.first()?;
            Some((child, task))
        })
        .collect()
}

fn reopen_runs(s: &mut Scene, runs: &[RunId]) {
    let mut json = serde_json::to_value(&s.state).unwrap();
    for run in runs {
        json["runs"][run.to_string()]["closed"] = serde_json::Value::Null;
    }
    s.state = serde_json::from_value(json).unwrap();
}

fn cancel(s: &mut Scene, tasks: &[TaskId]) {
    let events = tasks
        .iter()
        .map(|t| {
            task_event(
                *t,
                TaskEvent::Cancelled {
                    reason: "no".into(),
                },
            )
        })
        .collect();
    apply(s, events);
}

fn report() -> Report {
    Report {
        outcome: Outcome::Completed,
        summary: "Done.".into(),
        shown: Default::default(),
        coverage: vec![],
        change: None,
    }
}

fn in_flight(s: &Scene, run: RunId) -> usize {
    s.state.work_children_in_flight(run).count()
}

fn one_more_is_admitted(s: &Scene) -> bool {
    s.call(s.f.backend, &named(None, "One more", Effort::Low))
        .is_ok()
}

#[test]
fn children_with_every_task_done_or_cancelled_do_not_count() {
    let (mut s, run) = backend();
    delegate_more(&mut s, 3);
    let children = held(&s, run);
    let tasks: Vec<TaskId> = children.iter().map(|(_, t)| *t).collect();
    let runs: Vec<RunId> = children.iter().map(|(r, _)| *r).collect();
    cancel(&mut s, &tasks);
    reopen_runs(&mut s, &runs);
    let open = s.state.open_work_children(run).count();
    assert_eq!(open, runs.len());
    assert_eq!(in_flight(&s, run), 0);
    limit(&mut s, open as u32);
    assert!(one_more_is_admitted(&s));
}

#[test]
fn children_with_work_in_flight_still_fill_the_limit() {
    let (mut s, run) = backend();
    delegate_more(&mut s, 3);
    let flying = in_flight(&s, run);
    assert!(flying >= 3);
    limit(&mut s, flying as u32);
    assert!(!one_more_is_admitted(&s));
}

#[test]
fn one_done_child_leaves_room_beside_a_limit_less_one_in_flight() {
    let (mut s, run) = backend();
    delegate_more(&mut s, 3);
    let children = held(&s, run);
    let flying = in_flight(&s, run);
    limit(&mut s, flying as u32);
    assert!(!one_more_is_admitted(&s));
    cancel(&mut s, &[children[0].1]);
    reopen_runs(&mut s, &[children[0].0]);
    assert_eq!(s.state.open_work_children(run).count(), flying);
    assert_eq!(in_flight(&s, run), flying - 1);
    assert!(one_more_is_admitted(&s));
}

#[test]
fn a_child_whose_task_is_sent_back_counts_again() {
    let (mut s, run) = backend();
    delegate_more(&mut s, 1);
    let (_, task) = *held(&s, run).last().unwrap();
    let flying = in_flight(&s, run);
    apply(
        &mut s,
        vec![
            task_event(task, TaskEvent::Started),
            task_event(task, TaskEvent::Reported(report())),
            task_event(
                task,
                TaskEvent::Reviewed(Verdict::SendBack {
                    note: "Again.".into(),
                    effort: None,
                }),
            ),
        ],
    );
    assert_eq!(in_flight(&s, run), flying);
    limit(&mut s, flying as u32);
    assert!(!one_more_is_admitted(&s));
}

#[test]
fn a_child_waiting_for_review_counts() {
    let (mut s, run) = backend();
    delegate_more(&mut s, 1);
    let (_, task) = *held(&s, run).last().unwrap();
    let flying = in_flight(&s, run);
    apply(
        &mut s,
        vec![
            task_event(task, TaskEvent::Started),
            task_event(task, TaskEvent::Reported(report())),
        ],
    );
    assert_eq!(in_flight(&s, run), flying);
    limit(&mut s, flying as u32);
    assert!(!one_more_is_admitted(&s));
}
