use std::path::{Component, Path};

use x100_core::comment::{Said, Target as CommentTarget};
use x100_core::evidence::{Evidence, MAX_STEPS, Shown, Step, Target};
use x100_core::fold::ProjectState;
use x100_core::id::{FileId, TaskId};
use x100_core::task::{Outcome, TaskState};
use x100_recorder::Start;
use x100_store::Git;

use super::{At, Plan, Refusal};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecordJob {
    pub start: Start,
    pub evidence: Evidence,
    pub name: String,
}

pub(super) fn record(
    at: &At,
    task: TaskId,
    target: &Target,
    steps: &[Step],
) -> Result<Plan, Refusal> {
    if at.review_task() != Some(task) {
        at.held_task(task)?;
    }
    if steps.len() > MAX_STEPS {
        return Err(format!("a recording plays at most {MAX_STEPS} steps"));
    }
    for (n, step) in steps.iter().enumerate() {
        if n > 0 && matches!(step, Step::Viewport { .. }) {
            return Err("viewport must be the first step".into());
        }
        step.check()
            .map_err(|e| format!("step {} ({}): {e}", n + 1, step.describe()))?;
    }
    let start = match target {
        Target::Url(url) => {
            exposed(at.state, url)?;
            Start::Url(url.clone())
        }
        Target::Page(page) => {
            let dir = at
                .project
                .code_dir
                .as_ref()
                .ok_or("the project has no code yet, so there is no page to record")?;
            let inside = Path::new(page)
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
            if page.trim().is_empty() || !inside {
                return Err(format!(
                    "{page} is not a path inside your working directory, such as index.html"
                ));
            }
            Start::Page {
                root: crate::branches::worktree_dir(
                    &Git::new(dir.clone()),
                    at.id(),
                    at.lease_branch(),
                ),
                page: page.clone(),
            }
        }
    };
    let title = at.state.task(task).map_or("evidence", |t| &t.task.title);
    let n = at
        .state
        .files()
        .filter(|f| f.file.evidence.as_ref().is_some_and(|e| e.task == task))
        .count();
    let name = match n {
        0 => format!("{}.gif", slug(title)),
        _ => format!("{}-{}.gif", slug(title), n + 1),
    };
    Ok(Plan {
        record: Some(RecordJob {
            start,
            evidence: Evidence {
                task,
                of: target.shown().to_owned(),
                steps: steps.to_vec(),
            },
            name,
        }),
        ..Plan::default()
    })
}

fn exposed(state: &ProjectState, url: &str) -> Result<(), Refusal> {
    let served = state
        .agents()
        .flat_map(|a| a.processes.values())
        .filter_map(|p| p.exposed)
        .any(|e| e.serves(url));
    if served {
        Ok(())
    } else {
        Err(format!(
            "{url} is not an address this project exposed. Start the server with \
             `start_process` and its `port`, and record at the `address` that returns, or name \
             a file in your working directory as `page`."
        ))
    }
}

fn slug(title: &str) -> String {
    let words: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(8)
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        "evidence".into()
    } else {
        words.join("-")
    }
}

pub(super) fn shown(
    at: &At,
    task: TaskId,
    outcome: &Outcome,
    pages: &[String],
    no_evidence: Option<&str>,
    extra_recordings: &[FileId],
) -> Result<Shown, Refusal> {
    if *outcome != Outcome::Completed {
        return Ok(Shown::Nothing);
    }
    let branch = branch(at.state, task);
    let mut recorded: Vec<FileId> = branch
        .iter()
        .filter_map(|t| at.state.thread(CommentTarget::Task(*t)))
        .flatten()
        .filter_map(|e| match e.said {
            Said::Evidence { file, .. } => Some(file),
            _ => None,
        })
        .filter(|f| !by_a_reviewer(at.state, *f))
        .collect();
    for f in extra_recordings {
        if !recorded.contains(f) {
            recorded.push(*f);
        }
    }
    if !recorded.is_empty() {
        return Ok(Shown::Recorded(recorded));
    }
    if pages.is_empty() {
        return Ok(Shown::Nothing);
    }
    let why = match no_evidence.map(str::trim).filter(|w| !w.is_empty()) {
        Some(why) => why.to_owned(),
        None => {
            let said: Vec<String> = at
                .state
                .subtasks(task)
                .filter_map(|t| match &t.state {
                    TaskState::InReview(_, r, _) | TaskState::Done(_, r) => match &r.shown {
                        Shown::Missing { why, .. } => Some(why.clone()),
                        _ => None,
                    },
                    _ => None,
                })
                .collect();
            if said.is_empty() {
                return Err(missing(task, pages));
            }
            said.join("; ")
        }
    };
    Ok(Shown::Missing {
        pages: pages.to_vec(),
        why,
    })
}

fn by_a_reviewer(state: &ProjectState, file: FileId) -> bool {
    state.file(file).is_some_and(|f| match f.file.added_by {
        x100_core::party::Party::Agent(a) => state.review_run_of(a).is_some(),
        x100_core::party::Party::Builder => false,
    })
}

fn branch(state: &ProjectState, task: TaskId) -> Vec<TaskId> {
    let mut out = vec![task];
    let mut i = 0;
    while let Some(t) = out.get(i).copied() {
        out.extend(state.subtasks(t).map(|c| c.task.id));
        i += 1;
    }
    out
}

fn missing(task: TaskId, pages: &[String]) -> Refusal {
    format!(
        "Your work changed pages ({}) and task {task} has no recording of it running. Serve it \
         (`start_process` with its `port`) or name the page, record it with `record_evidence`, \
         then report again. If it cannot be recorded, report with `no_evidence` saying why; \
         whoever reviews it is told.",
        list(pages)
    )
}

fn list(pages: &[String]) -> String {
    const SHOWN: usize = 5;
    let mut out = pages
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if pages.len() > SHOWN {
        out.push_str(&format!(" and {} more", pages.len() - SHOWN));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::slug;

    #[test]
    fn a_recording_is_named_for_its_task() {
        assert_eq!(slug("Build the todo UI!"), "build-the-todo-ui");
        assert_eq!(slug("  "), "evidence");
    }
}
