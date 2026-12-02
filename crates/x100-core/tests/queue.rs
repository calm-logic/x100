//! A worker's slots and queue as the fold keeps them: which tasks hold a slot, which wait, the
//! order they are promoted in, and when one is due. Backend, a worker of Fernleaf's with one slot,
//! has the API in progress when the scenario ends.

use x100_core::capacity::Priority;
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::Shown;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::task::{Assignment, Opening, Outcome, Report, Task, TaskEvent, TaskState, Verdict};
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;

struct Log {
    state: ProjectState,
    seq: u64,
    at: Timestamp,
}

impl Log {
    fn push(&mut self, by: Actor, event: ProjectEvent) {
        self.seq += 1;
        self.at = Timestamp::from_millis(self.at.as_millis() + 1_000);
        let e = Envelope {
            seq: Seq(self.seq),
            at: self.at,
            by,
            event,
        };
        self.state.apply(&e).expect("the event folds");
    }

    fn task(&mut self, by: Actor, task: TaskId, event: TaskEvent) {
        self.push(by, ProjectEvent::Task { task, event });
    }

    /// A task Tech gives Backend under the site, queued, at `priority`.
    fn queue(
        &mut self,
        id: u128,
        title: &str,
        tech: AgentId,
        backend: AgentId,
        priority: Priority,
    ) -> TaskId {
        let id = TaskId::from_u128(id);
        let parent = self
            .state
            .tasks()
            .find(|t| t.task.title.contains("site"))
            .map(|t| t.task.id);
        self.push(
            Actor::Agent(tech),
            ProjectEvent::TaskOpened {
                task: Task {
                    id,
                    title: title.into(),
                    ask: "Do it.".into(),
                    part: None,
                    raised_by: Party::Agent(tech),
                    attachments: vec![],
                    parent,
                    serves: None,
                    also_serves: vec![],
                    spec_ids: vec![],
                    codebases: vec![],
                },
                opening: Opening::Queued(Assignment::new(Party::Agent(tech), backend, Effort::Low)),
            },
        );
        if !priority.is_normal() {
            self.task(Actor::Agent(tech), id, TaskEvent::PrioritySet(priority));
        }
        id
    }
}

fn report() -> Report {
    Report {
        outcome: Outcome::Completed,
        summary: "Done.".into(),
        shown: Shown::Nothing,
    }
}

#[test]
fn a_full_workers_queue_is_promoted_by_priority_then_age_and_never_past_its_limit() {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).expect("the scenario folds");
    let (seq, at) = {
        let last = f.log.last().unwrap();
        (last.seq.0, last.at)
    };
    let mut log = Log { state, seq, at };
    let (tech, backend) = (f.tech, f.backend);
    assert!(
        matches!(log.state.task(f.api).unwrap().state, TaskState::InProgress(ref a) if a.assignee == backend)
    );
    assert!(
        log.state.queues_work(backend),
        "a worker that manages no one"
    );
    assert!(
        !log.state.queues_work(tech),
        "a lead is given all it is delegated"
    );
    assert!(!log.state.queues_work(f.ceo));
    assert!(
        log.state.delegation_queues(backend),
        "its one slot is the API's"
    );
    assert_eq!(log.state.slots(backend).unwrap().words(), "1 of 1 active");

    let first = log.queue(0x51, "First", tech, backend, Priority::Normal);
    let later = log.queue(0x52, "Later", tech, backend, Priority::Later);
    let urgent = log.queue(0x53, "Urgent", tech, backend, Priority::Urgent);
    let second = log.queue(0x54, "Second", tech, backend, Priority::Normal);
    assert_eq!(log.state.queue(backend), [urgent, first, second, later]);
    assert_eq!(
        log.state.slots(backend).unwrap().words(),
        "1 of 1 active, 4 queued"
    );
    assert!(log.state.promotions().is_empty(), "no slot is free");
    assert!(log.state.holds_work(backend));
    let row = log.state.row(backend).unwrap();
    assert_eq!(row.slots.queued, 4);

    // The API's report frees the slot for the urgent task.
    log.task(Actor::Agent(backend), f.api, TaskEvent::Reported(report()));
    assert_eq!(log.state.promotions(), [(urgent, backend)]);
    log.task(Actor::Daemon, urgent, TaskEvent::Promoted);
    assert!(log.state.promotions().is_empty());
    assert_eq!(log.state.queue(backend), [first, second, later]);

    // Sent back, the API is Backend's again past its limit, and nothing is promoted until both
    // are reported.
    log.task(
        Actor::Agent(tech),
        f.api,
        TaskEvent::Reviewed(Verdict::SendBack {
            note: "More.".into(),
            effort: None,
        }),
    );
    assert_eq!(
        log.state.slots(backend).unwrap().words(),
        "2 of 1 active, 3 queued"
    );
    assert!(log.state.promotions().is_empty());
    log.task(Actor::Agent(backend), urgent, TaskEvent::Reported(report()));
    assert!(log.state.promotions().is_empty(), "still at its limit");
    log.task(Actor::Agent(backend), f.api, TaskEvent::Reported(report()));
    assert_eq!(log.state.promotions(), [(first, backend)]);

    // A queued task discarded leaves the queue and is not promoted.
    log.task(
        Actor::Agent(tech),
        first,
        TaskEvent::Discarded {
            reason: "Not needed.".into(),
        },
    );
    assert_eq!(
        log.state.task(first).unwrap().state,
        TaskState::Discarded(None)
    );
    assert_eq!(log.state.promotions(), [(second, backend)]);
}
