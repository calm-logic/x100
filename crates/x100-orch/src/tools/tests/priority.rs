//! Priority changes follow management authority and leave both history and an inbox item.

use super::*;
use x100_core::capacity::Priority;
use x100_core::party::{Actor, Party};

#[test]
fn a_delegator_or_manager_above_the_assignee_changes_priority() {
    let s = scene();
    let call: ToolCall = serde_json::from_value(
        serde_json::json!({ "prioritize": { "task": s.f.api, "priority": "urgent" } }),
    )
    .unwrap();
    for manager in [s.f.tech, s.f.ceo] {
        let after = s.folds(manager, &call);
        let task = after.task(s.f.api).unwrap();
        assert_eq!(task.priority, Priority::Urgent);
        assert_eq!(task.state, s.state.task(s.f.api).unwrap().state);
        assert!(task.thread.iter().any(|e| serde_json::to_value(&e.said).unwrap() == serde_json::json!({ "priority_changed": { "by": { "agent": manager }, "before": "normal", "priority": "urgent" } })));
        assert!(after.agent(s.f.backend).unwrap().items.values().any(|i| serde_json::to_value(i).unwrap() == serde_json::json!({ "priority_changed": { "task": s.f.api, "by": { "agent": manager }, "before": "normal", "priority": "urgent" } })));
    }
    let mut repeated = scene();
    repeated.state = s.folds(s.f.tech, &call);
    assert!(
        repeated.call(s.f.tech, &call).unwrap().events.is_empty(),
        "the same value sends no second notification"
    );
    for outsider in [s.f.marketing, s.f.product] {
        assert!(s.refused(outsider, &call).contains("delegator"));
    }
    for leaf in [s.f.backend, s.f.migrations] {
        assert!(s.refused(leaf, &call).contains("only managers"));
    }
    // A chief may raise a part of Tech's work: Tech will delegate it, so may set its priority.
    let mut b = x100_core::testing::LogBuilder::after(s.f.log.clone());
    let mut planned = s.state.task(s.f.api).unwrap().task.clone();
    planned.id = TaskId::from_u128(0xcafe);
    planned.parent = Some(s.f.site);
    planned.raised_by = Party::Agent(s.f.ceo);
    let id = planned.id;
    b.push(
        Actor::Agent(s.f.ceo),
        x100_core::event::ProjectEvent::TaskOpened {
            task: planned,
            opening: x100_core::task::Opening::Raised,
        },
    );
    let mut planned_scene = scene();
    planned_scene.state = b.state().clone();
    let call = serde_json::from_value(
        serde_json::json!({ "prioritize": { "task": id, "priority": "urgent" } }),
    )
    .unwrap();
    let after = planned_scene.folds(s.f.tech, &call);
    assert_eq!(after.task(id).unwrap().state, TaskState::NewIdea);
    assert_eq!(after.task(id).unwrap().priority, Priority::Urgent);
}
