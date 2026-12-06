use x100_core::capacity::Priority;
use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::Shown;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::party::{Actor, Party};
use x100_core::task::{
    Assignment, Opening, Outcome, Report, ReviewState, Task, TaskEvent, TaskState, Verdict,
};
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
                opening: Opening::Delegated(Assignment::new(
                    Party::Agent(tech),
                    backend,
                    Effort::Low,
                )),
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
        change: None,
        coverage: Vec::new(),
    }
}

#[test]
fn the_scheduler_starts_pending_work_by_priority_then_age_within_one_in_progress_and_three_in_review()
 {
    let f = fernleaf();
    let state = ProjectState::fold(&f.log).expect("the scenario folds");
    let (seq, at) = {
        let last = f.log.last().unwrap();
        (last.seq.0, last.at)
    };
    let mut log = Log { state, seq, at };
    let (tech, backend) = (f.tech, f.backend);
    let api = log.state.task(f.api).unwrap();
    assert_eq!(api.state.worked_by(), Some(backend));
    assert!(matches!(
        api.state.review(),
        Some(ReviewState::ChangesRequested(_))
    ));
    assert_eq!(
        log.state.slots(backend).unwrap().words(),
        "0 of 1 in progress, 1 of 3 in review"
    );

    let first = log.queue(0x51, "First", tech, backend, Priority::Normal);
    let later = log.queue(0x52, "Later", tech, backend, Priority::Later);
    let urgent = log.queue(0x53, "Urgent", tech, backend, Priority::Urgent);
    let second = log.queue(0x54, "Second", tech, backend, Priority::Normal);
    for t in [first, later, urgent, second] {
        assert!(matches!(
            log.state.task(t).unwrap().state,
            TaskState::Pending(_)
        ));
    }
    assert_eq!(log.state.queue(backend), [urgent, first, second, later]);
    assert_eq!(
        log.state.slots(backend).unwrap().words(),
        "0 of 1 in progress, 1 of 3 in review, 4 pending"
    );
    assert!(log.state.holds_work(backend));
    assert_eq!(log.state.promotions(), [(urgent, backend)]);
    log.task(Actor::Daemon, urgent, TaskEvent::Scheduled);
    assert!(log.state.promotions().is_empty());
    assert!(matches!(
        log.state.task(urgent).unwrap().state,
        TaskState::Pending(_)
    ));
    assert!(
        log.state
            .agent(backend)
            .unwrap()
            .open_tasks
            .contains(&urgent)
    );
    assert_eq!(
        log.state.slots(backend).unwrap().words(),
        "1 of 1 in progress, 1 of 3 in review, 3 pending"
    );
    log.task(Actor::Agent(backend), urgent, TaskEvent::Started);
    assert!(matches!(
        log.state.task(urgent).unwrap().state,
        TaskState::InProgress(_)
    ));
    assert!(log.state.promotions().is_empty(), "its one In progress");

    log.task(Actor::Agent(backend), urgent, TaskEvent::Reported(report()));
    assert_eq!(log.state.promotions(), [(first, backend)]);
    log.task(Actor::Daemon, first, TaskEvent::Scheduled);
    log.task(Actor::Agent(backend), first, TaskEvent::Started);
    log.task(Actor::Agent(backend), first, TaskEvent::Reported(report()));
    assert_eq!(
        log.state.slots(backend).unwrap().words(),
        "0 of 1 in progress, 3 of 3 in review, 2 pending"
    );
    assert!(log.state.promotions().is_empty(), "three In review");
    log.task(Actor::Agent(backend), f.api, TaskEvent::Reported(report()));
    assert!(log.state.promotions().is_empty(), "still three In review");

    log.task(
        Actor::Agent(tech),
        urgent,
        TaskEvent::Reviewed(Verdict::Accept),
    );
    assert!(
        log.state.promotions().is_empty(),
        "approved is still In review"
    );
    log.task(
        Actor::Daemon,
        urgent,
        TaskEvent::Merged {
            commit: x100_core::git::CommitId("abc".into()),
        },
    );
    assert_eq!(log.state.promotions(), [(second, backend)]);

    log.task(
        Actor::Agent(tech),
        second,
        TaskEvent::Cancelled {
            reason: "Not needed.".into(),
        },
    );
    assert!(matches!(
        log.state.task(second).unwrap().state,
        TaskState::Cancelled(Some(_), None)
    ));
    assert_eq!(log.state.promotions(), [(later, backend)]);
}
