use x100_core::id::TaskId;
use x100_core::task::{Outcome, TaskEvent, Verdict};

use super::{Names, reflection_end, snippet};
use crate::words;

pub(super) fn task_event(n: &Names, task: TaskId, event: &TaskEvent) -> String {
    let title = n.task(task);
    match event {
        TaskEvent::BuilderReopened => format!("Builder reopened {}", n.task(task)),
        TaskEvent::BuilderCompleted { commit, .. } => {
            format!("Builder completed {} at {}", n.task(task), commit.0)
        }
        TaskEvent::Delegated(a) => format!(
            "Assigned {title} to {}, Pending until its prompt is accepted",
            n.agent(a.assignee)
        ),
        TaskEvent::Started => format!("Started {title}: In progress"),
        TaskEvent::ProgressNoted(p) => match p.done {
            Some(done) => format!(
                "Progress on {title}, {}%: {}",
                done.value(),
                snippet(&p.note)
            ),
            None => format!("Progress on {title}: {}", snippet(&p.note)),
        },
        TaskEvent::EffortChanged(e) => {
            format!("Changed the effort {title} needs to {}", words::effort(*e))
        }
        TaskEvent::PrioritySet(p) => {
            format!("Marked {title} {} in the queue", words::priority(*p))
        }
        TaskEvent::SizeSet { size, why } => {
            format!(
                "Set the size of {title} to {}: {}",
                size.words(),
                snippet(why)
            )
        }
        TaskEvent::SpecsSet(links) => {
            if links.is_empty() {
                format!("Cleared the spec links on {title}")
            } else {
                let listed = links
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("Linked {title} to {listed}")
            }
        }
        TaskEvent::Reported(r) => format!(
            "Reported on {title}, {}: {}",
            match r.outcome {
                Outcome::Completed => "done",
                Outcome::Failed(_) => "failed",
            },
            snippet(&r.summary)
        ),
        TaskEvent::Reviewed(Verdict::Accept) => format!("Approved the work on {title}"),
        TaskEvent::Reviewed(Verdict::SendBack { note, .. }) => {
            format!("Requested changes on {title}: {}", snippet(note))
        }
        TaskEvent::Reviewed(Verdict::Discard { reason }) => {
            format!("Cancelled {title} at review: {}", snippet(reason))
        }
        TaskEvent::Cancelled { reason } => format!("Cancelled {title}: {}", snippet(reason)),
        TaskEvent::Merged { .. } => format!("Merged the work on {title}"),
        TaskEvent::MergeFailed { conflict, by } => format!(
            "The merge of {title} did not happen, {}: {}",
            by.words(),
            snippet(conflict)
        ),
        TaskEvent::Closed => reflection_end(n, task),
        TaskEvent::Reopened { .. } => {
            format!("Opened {title} again for the builder's comments on its lines")
        }
    }
}
