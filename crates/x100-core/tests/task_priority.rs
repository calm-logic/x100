//! Priority selects the next task, with log order breaking ties on the fake clock.

use x100_core::capacity::Priority;
use x100_core::effort::Effort;
use x100_core::event::ProjectEvent;
use x100_core::id::TaskId;
use x100_core::party::{Actor, Party};
use x100_core::task::{Assignment, Opening, TaskEvent};
use x100_core::testing::{LogBuilder, fernleaf};

#[test]
fn work_is_urgent_then_normal_then_later_oldest_first() {
    let f = fernleaf();
    let mut b = LogBuilder::after(f.log);
    let template = b.state().task(f.site).unwrap().task.clone();
    let open = |b: &mut LogBuilder, n, priority| {
        let mut task = template.clone();
        task.id = TaskId::from_u128(n);
        task.title = format!("Work {n}");
        task.parent = Some(f.prd);
        let id = task.id;
        b.push(
            Actor::Agent(f.product),
            ProjectEvent::TaskOpened {
                task,
                opening: Opening::Delegated(Assignment::new(
                    Party::Agent(f.product),
                    f.research,
                    Effort::Low,
                )),
            },
        );
        b.push(
            Actor::Agent(f.product),
            ProjectEvent::Task {
                task: id,
                event: TaskEvent::PrioritySet(priority),
            },
        );
        id
    };
    // All tasks share a clock, and their ids run opposite to their opening order.
    let old = open(&mut b, 400, Priority::Normal);
    let later = open(&mut b, 300, Priority::Later);
    let normal = open(&mut b, 200, Priority::Normal);
    assert_eq!(b.state().current_task(f.research).unwrap().task.id, old);
    let urgent = open(&mut b, 100, Priority::Urgent);
    assert_eq!(b.state().current_task(f.research).unwrap().task.id, urgent);
    b.push(
        Actor::Agent(f.product),
        ProjectEvent::Task {
            task: later,
            event: TaskEvent::PrioritySet(Priority::Urgent),
        },
    );
    assert_eq!(
        b.state().current_task(f.research).unwrap().task.id,
        later,
        "oldest urgent wins even with a larger id"
    );
    b.push(
        Actor::Agent(f.product),
        ProjectEvent::Task {
            task: later,
            event: TaskEvent::PrioritySet(Priority::Later),
        },
    );
    b.push(
        Actor::Agent(f.product),
        ProjectEvent::Task {
            task: urgent,
            event: TaskEvent::PrioritySet(Priority::Later),
        },
    );
    assert_eq!(b.state().current_task(f.research).unwrap().task.id, old);
    assert_ne!(old, normal);
}

#[test]
fn a_priority_change_preserves_every_lifecycle_state() {
    let f = fernleaf();
    let state = x100_core::fold::ProjectState::fold(&f.log).unwrap();
    let mut phases = std::collections::BTreeSet::new();
    for task in state.tasks() {
        phases.insert(task.state.name());
        let mut b = LogBuilder::after(f.log.clone());
        b.push(
            Actor::Builder,
            ProjectEvent::Task {
                task: task.task.id,
                event: TaskEvent::PrioritySet(Priority::Urgent),
            },
        );
        let after = b.state().task(task.task.id).unwrap();
        assert_eq!(after.state, task.state);
        assert_eq!(after.priority, Priority::Urgent);
    }
    assert_eq!(
        phases,
        ["Done", "InProgress", "InReview", "NewIdea", "Promoting"]
            .into_iter()
            .collect()
    );
}
