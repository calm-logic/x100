use std::path::Path;
use std::sync::Arc;

use x100_core::action::{
    Action, ActionEvent, ActionKind, Classification, ClassifiedBy, Request, Risk,
};
use x100_core::event::ProjectEvent;
use x100_core::id::{ActionId, AgentId, ProjectId, TaskId};
use x100_core::party::Actor;
use x100_core::run::Lease;
use x100_core::time::{FakeClock, Timestamp};

pub type Events = Vec<(Actor, ProjectEvent)>;

fn held(agent: AgentId, id: ActionId, request: Request, classification: Classification) -> Events {
    let by_daemon = |event| (Actor::Daemon, ProjectEvent::Action { action: id, event });
    vec![
        (
            Actor::Agent(agent),
            ProjectEvent::ActionProposed(Action { id, agent, request }),
        ),
        by_daemon(ActionEvent::Classified(classification)),
        by_daemon(ActionEvent::Held),
    ]
}

pub fn command(agent: AgentId, lease: Lease, id: ActionId, command: String) -> Events {
    held(
        agent,
        id,
        Request::Command { lease, command },
        Classification {
            kind: ActionKind::SendOutside,
            risk: Risk::High,
            by: ClassifiedBy::Rules,
            why: "It sends the work out of this machine.".into(),
        },
    )
}

pub fn merge(agent: AgentId, task: TaskId, id: ActionId) -> Events {
    held(
        agent,
        id,
        Request::Merge {
            run: x100_core::id::RunId::from_u128(0x6d),
            task: Some(task),
        },
        Classification {
            kind: ActionKind::Merge,
            risk: Risk::Medium,
            by: ClassifiedBy::Rules,
            why: "Puts work into the main branch, which is the product.".into(),
        },
    )
}

pub fn numbered_lines(lines: usize) -> String {
    (1..=lines)
        .map(|n| format!("step {n:03}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn append(data: &Path, project: ProjectId, at: Timestamp, events: Events) {
    let dir = x100_store::project_dir(data, project);
    let store = x100_store::ProjectStore::open(&dir, Arc::new(FakeClock::new(at)))
        .expect("the project store");
    store
        .log
        .append_all(events)
        .expect("the fixture events are stored");
}
