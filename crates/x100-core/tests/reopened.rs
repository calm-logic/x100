//! A log stored by a build between 2026-12-01 and this one, or by any build before 6ed6be40,
//! may reopen a task whose report was discarded at review: the builder sent back a merge above
//! it with comments on lines it wrote, which an earlier build allowed because it had ended the
//! task Done. The same log reads today: the task is Cancelled at review, then In progress again
//! with its assignee, and the whole log folds.

use x100_core::effort::Effort;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::evidence::Shown;
use x100_core::fold::ProjectState;
use x100_core::id::TaskId;
use x100_core::party::{Actor, Party};
use x100_core::task::{Assignment, Opening, Outcome, Report, Task, TaskEvent, TaskState, Verdict};
use x100_core::testing::fernleaf;
use x100_core::time::Timestamp;

#[test]
fn a_task_discarded_at_review_and_later_reopened_folds_in_progress() {
    let f = fernleaf();
    let mut log = f.log.clone();
    let (mut seq, mut at) = {
        let last = log.last().unwrap();
        (last.seq.0, last.at)
    };
    let mut push = |log: &mut Vec<Envelope<ProjectEvent>>, by: Actor, event: ProjectEvent| {
        seq += 1;
        at = Timestamp::from_millis(at.as_millis() + 1_000);
        log.push(Envelope {
            seq: Seq(seq),
            at,
            by,
            event,
        });
    };
    let losing = TaskId::from_u128(0x77);
    let site = ProjectState::fold(&log)
        .unwrap()
        .tasks()
        .find(|t| t.task.title.contains("site"))
        .map(|t| t.task.id);
    push(
        &mut log,
        Actor::Agent(f.tech),
        ProjectEvent::TaskOpened {
            task: Task {
                id: losing,
                title: "Losing strategy".into(),
                ask: "Try it the slow way.".into(),
                part: None,
                raised_by: Party::Agent(f.tech),
                attachments: vec![],
                parent: site,
                serves: None,
                also_serves: vec![],
                spec_ids: vec![],
                codebases: vec![],
            },
            opening: Opening::Delegated(Assignment::new(
                Party::Agent(f.tech),
                f.backend,
                Effort::Low,
            )),
        },
    );
    let task = |event| ProjectEvent::Task {
        task: losing,
        event,
    };
    // As an earlier build stored it: delegated, reported, discarded at review, reopened.
    push(
        &mut log,
        Actor::Agent(f.backend),
        task(TaskEvent::Reported(Report {
            outcome: Outcome::Completed,
            summary: "Slow, but it works.".into(),
            shown: Shown::Nothing,
            change: None,
            coverage: Vec::new(),
        })),
    );
    push(
        &mut log,
        Actor::Agent(f.tech),
        task(TaskEvent::Reviewed(Verdict::Discard {
            reason: "The other strategy was faster.".into(),
        })),
    );
    let folded = ProjectState::fold(&log).expect("the log folds");
    assert!(matches!(
        folded.task(losing).unwrap().state,
        TaskState::Cancelled(Some(_), Some(_))
    ));
    push(
        &mut log,
        Actor::Daemon,
        task(TaskEvent::Reopened {
            note: "The builder commented on lines this task wrote.".into(),
        }),
    );
    let folded = ProjectState::fold(&log).expect("the reopened log folds");
    let rec = folded.task(losing).unwrap();
    assert!(
        matches!(&rec.state, TaskState::InProgress(a) if a.assignee == f.backend),
        "{:?}",
        rec.state
    );
    assert_eq!(rec.discarded, None, "it is no longer cancelled");
    assert!(
        folded
            .agent(f.backend)
            .unwrap()
            .open_tasks
            .contains(&losing)
    );
}
