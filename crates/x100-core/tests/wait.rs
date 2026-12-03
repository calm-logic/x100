//! Which events end a wait: anything delivered to the waiter, or its deadline.

use x100_core::action::{ActionEvent, Decision};
use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::id::{ActionId, AgentId, InboxItemId, JobId, MessageId, TaskId, WaitId};
use x100_core::inbox::InboxItem;
use x100_core::job::JobEvent;
use x100_core::task::{Outcome, Report, TaskEvent};
use x100_core::time::Timestamp;
use x100_core::wait::{Wait, WaitEnd};

const WAITER: AgentId = AgentId::from_u128(1);

fn wait() -> Wait {
    Wait {
        id: WaitId::from_u128(1),
        deadline: Timestamp::from_millis(1_000),
        deadline_job: JobId::from_u128(99),
    }
}

fn job(n: u128, event: JobEvent) -> ProjectEvent {
    ProjectEvent::Job {
        job: JobId::from_u128(n),
        event,
    }
}

fn delivered(to: AgentId, what: InboxItem) -> ProjectEvent {
    ProjectEvent::Agent {
        agent: to,
        event: AgentEvent::Delivered {
            item: InboxItemId::from_u128(5),
            what,
        },
    }
}

const FIRED: JobEvent = JobEvent::Fired {
    at: Timestamp::from_millis(5),
};

#[test]
fn a_wait_expires_when_its_deadline_job_fires_and_no_other_job_ends_it() {
    let w = wait();
    assert_eq!(w.ended_by(WAITER, &job(99, FIRED)), Some(WaitEnd::Expired));
    assert_eq!(w.ended_by(WAITER, &job(1, FIRED)), None);
}

#[test]
fn anything_delivered_to_the_waiter_ends_its_wait() {
    let w = wait();
    for what in [
        InboxItem::Message {
            message: MessageId::from_u128(1),
        },
        InboxItem::Report {
            task: TaskId::from_u128(1),
        },
        InboxItem::Report {
            task: TaskId::from_u128(2),
        },
        InboxItem::Decision {
            action: ActionId::from_u128(1),
            decision: Decision::Approved,
            result: None,
        },
        InboxItem::Job {
            job: JobId::from_u128(1),
            note: "look again".into(),
        },
        InboxItem::NotMerged {
            task: TaskId::from_u128(1),
            why: "the check failed".into(),
        },
    ] {
        assert_eq!(
            w.ended_by(WAITER, &delivered(WAITER, what.clone())),
            Some(WaitEnd::Arrived),
            "{what:?} ends the wait"
        );
    }
}

#[test]
fn what_reaches_another_agent_or_happens_without_reaching_the_inbox_ends_nothing() {
    let w = wait();
    let other = AgentId::from_u128(2);
    let message = InboxItem::Message {
        message: MessageId::from_u128(1),
    };
    assert_eq!(w.ended_by(WAITER, &delivered(other, message)), None);
    let reported = ProjectEvent::Task {
        task: TaskId::from_u128(1),
        event: TaskEvent::Reported(Report {
            outcome: Outcome::Completed,
            summary: String::new(),
            shown: x100_core::evidence::Shown::Nothing,
            change: None,
            coverage: Vec::new(),
        }),
    };
    assert_eq!(w.ended_by(WAITER, &reported), None);
    let decided = ProjectEvent::Action {
        action: ActionId::from_u128(1),
        event: ActionEvent::Approved,
    };
    assert_eq!(w.ended_by(WAITER, &decided), None);
}
