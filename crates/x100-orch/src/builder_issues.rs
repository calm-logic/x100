use x100_core::agent::AgentState;
use x100_core::builder_edit::{EditedTask, IssueFields, NewIssue, PersonAssignment};
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{ProjectId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::party::{Actor, Party};
use x100_core::task::{Opening, Task, TaskEvent};
use x100_core::time::Clock;

use crate::ctx::Events;
use crate::ids::new_id;
fn deliver(
    clock: &dyn Clock,
    agent: x100_core::id::AgentId,
    what: InboxItem,
) -> (Actor, ProjectEvent) {
    (
        Actor::Builder,
        ProjectEvent::BuilderNotice {
            agent,
            item: new_id(clock, x100_core::id::InboxItemId::new),
            what,
        },
    )
}
use crate::{Orchestrator, Refused, blocking};

impl Orchestrator {
    pub async fn create_issue(
        &self,
        project: ProjectId,
        issue: NewIssue,
    ) -> Result<EditedTask, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || {
            let writer = ctx.writer();
            let texts = spec_texts(&writer, &issue.specs);
            let (events, id) = writer.read(|s| create(s, writer.clock(), issue, texts.as_ref()))?;
            if !events.is_empty() {
                writer.append(events)?;
            }
            writer.read(|s| receipt(s, id))
        })
        .await
    }
}

fn receipt(s: &ProjectState, id: TaskId) -> Result<EditedTask, Refused> {
    let r = s
        .task(id)
        .ok_or_else(|| Refused::NotFound(format!("no task {id}")))?;
    Ok(EditedTask {
        task: id,
        number: r.seq + 1,
        revision: r.revision,
    })
}

fn spec_texts(
    writer: &crate::ctx::Writer,
    links: &[x100_core::spec::SpecLink],
) -> Option<Result<crate::specs::Texts, String>> {
    if links.is_empty() {
        return None;
    }
    let git = writer.read(crate::ctx::git_of);
    Some(match git {
        Some(git) => crate::specs::fetch(&git, None, links),
        None => Err("the project has no code directory yet".into()),
    })
}

fn linked(
    s: &ProjectState,
    texts: Option<&Result<crate::specs::Texts, String>>,
    links: &[x100_core::spec::SpecLink],
) -> Result<(), Refused> {
    let project = s
        .project()
        .ok_or_else(|| Refused::NotFound("no project".into()))?;
    crate::specs::check(&project.settings, texts, links).map_err(Refused::Rejected)
}

fn create(
    s: &ProjectState,
    clock: &dyn Clock,
    issue: NewIssue,
    texts: Option<&Result<crate::specs::Texts, String>>,
) -> Result<(Events, TaskId), Refused> {
    if issue.request_id.trim().is_empty() {
        return Err(Refused::Rejected("a creation needs a request id".into()));
    }
    if let Some(r) = s
        .tasks()
        .find(|r| r.builder_request_id.as_ref() == Some(&issue.request_id))
    {
        return Ok((vec![], r.task.id));
    }
    if issue.title.trim().is_empty() {
        return Err(Refused::Rejected("a task needs a title".into()));
    }
    if let Some(parent) = issue.parent
        && s.task(parent).is_none()
    {
        return Err(Refused::NotFound(format!("no parent {parent}")));
    }
    if !issue.specs.is_empty() {
        linked(s, texts, &issue.specs)?;
    }
    let project_lead = s
        .project()
        .ok_or_else(|| Refused::NotFound("no project".into()))?
        .lead;
    let the_leads =
        issue.assignee != Some(PersonAssignment::Builder) && s.builders_work(issue.parent);
    let wakes = issue.assignee != Some(PersonAssignment::Builder)
        && s.agent(project_lead).is_some_and(|a| {
            matches!(
                a.state,
                AgentState::Planned | AgentState::Idle | AgentState::Working
            )
        });
    let id = new_id(clock, TaskId::new);
    let task = Task {
        id,
        title: issue.title,
        ask: issue.ask,
        conversation: issue.parent.and_then(|id| s.task(id)?.task.conversation),
        raised_by: Party::Builder,
        parent: issue.parent,
        part: None,
        attachments: vec![],
        specs: issue.specs,
        codebases: vec![],
    };
    let opening = match the_leads {
        true => crate::builder::the_leads(s, project_lead),
        false => Opening::Raised,
    };
    let mut events = vec![(Actor::Builder, ProjectEvent::TaskOpened { task, opening })];
    if let Some(priority) = issue.priority {
        events.push((
            Actor::Builder,
            ProjectEvent::Task {
                task: id,
                event: TaskEvent::PrioritySet(priority),
            },
        ));
    }
    if let Some(size) = issue.size {
        events.push((
            Actor::Builder,
            ProjectEvent::Task {
                task: id,
                event: TaskEvent::SizeSet {
                    size,
                    why: "Set at creation.".into(),
                },
            },
        ));
    }
    events.push((
        Actor::Builder,
        ProjectEvent::BuilderTaskEdited {
            task: id,
            request_id: Some(issue.request_id),
            fields: IssueFields {
                assignee: issue.assignee.filter(|_| !the_leads),
                milestone: issue.milestone.map(Some),
                ..Default::default()
            },
        },
    ));
    let raised = InboxItem::Raised { task: id };
    events.push(match wakes {
        true => crate::settle::deliver(clock, project_lead, raised),
        false => deliver(clock, project_lead, raised),
    });
    Ok((events, id))
}

use x100_core::builder_edit::{CloseState, UpdateIssue};
use x100_core::comment::{Comment, Target};
use x100_core::id::CommentId;

fn notice(
    s: &ProjectState,
    clock: &dyn Clock,
    target: Target,
    body: String,
) -> Result<Events, Refused> {
    let project_lead = s
        .project()
        .ok_or_else(|| Refused::NotFound("no project".into()))?
        .lead;
    let worker = match target {
        Target::Task(id) => s.task(id).and_then(|r| r.state.worked_by()),
        _ => None,
    };
    let id = new_id(clock, CommentId::new);
    let comment = Comment {
        id,
        on: target.clone(),
        by: Party::Builder,
        body,
        in_reply_to: None,
        at: None,
        mentions: vec![],
        evidence: vec![],
        attachments: vec![],
    };
    let item = InboxItem::Comment {
        on: target,
        comment: id,
    };
    let mut events = vec![
        (Actor::Daemon, ProjectEvent::Commented(comment)),
        deliver(clock, project_lead, item.clone()),
    ];
    if let Some(worker) = worker
        && worker != project_lead
    {
        events.push(deliver(clock, worker, item));
    }
    Ok(events)
}

impl Orchestrator {
    pub async fn update_issue(
        &self,
        project: ProjectId,
        patch: UpdateIssue,
    ) -> Result<EditedTask, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || {
            let writer = ctx.writer();
            let id = patch.task;
            let interrupt = matches!(patch.state, Some(CloseState::Cancel | CloseState::Discard))
                .then(|| {
                    writer.read(|s| {
                        s.task(id)
                            .and_then(|r| r.state.worked_by())
                            .or_else(|| s.open_review_of(id).map(|r| r.run.agent))
                    })
                })
                .flatten();
            let texts = patch
                .specs
                .as_deref()
                .and_then(|links| spec_texts(&writer, links));
            let events = writer.read(|s| update(s, writer.clock(), patch, texts.as_ref()))?;
            writer.append(events)?;
            if let Some(worker) = interrupt {
                ctx.interrupt(worker, Some(id));
            }
            writer.read(|s| receipt(s, id))
        })
        .await
    }
}

fn update(
    s: &ProjectState,
    clock: &dyn Clock,
    patch: UpdateIssue,
    texts: Option<&Result<crate::specs::Texts, String>>,
) -> Result<Events, Refused> {
    let id = patch.task;
    let r = s
        .task(id)
        .ok_or_else(|| Refused::NotFound(format!("no task {id}")))?;
    if patch.if_revision.is_some_and(|v| v != r.revision) {
        return Err(Refused::Rejected(format!(
            "current revision is {}",
            r.revision
        )));
    }
    if patch.title.as_ref().is_some_and(|v| v.trim().is_empty()) {
        return Err(Refused::Rejected("a task needs a title".into()));
    }
    if patch.assignee.is_some() && r.state.assignment().is_some() && !r.state.is_finished() {
        return Err(Refused::WrongState(
            "an agent already holds this task".into(),
        ));
    }
    if matches!(r.state, x100_core::task::TaskState::PersonDone { .. })
        && patch.assignee == Some(x100_core::builder_edit::PersonAssignment::Unassigned)
        && patch.state != Some(CloseState::Reopen)
    {
        return Err(Refused::WrongState(
            "reopen completed builder work before removing its assignee".into(),
        ));
    }
    let mut events = vec![];
    let task_event = |event| (Actor::Builder, ProjectEvent::Task { task: id, event });
    if let Some(p) = patch.priority {
        events.push(task_event(TaskEvent::PrioritySet(p)));
    }
    if let Some(size) = patch.size {
        events.push(task_event(TaskEvent::SizeSet {
            size,
            why: "Builder edited issue size.".into(),
        }));
    }
    if let Some(specs) = &patch.specs {
        linked(s, texts, specs)?;
        if *specs != r.task.specs {
            events.push(task_event(TaskEvent::SpecsSet(specs.clone())));
        }
    }
    let body = format!(
        "Builder edited task {}: {}",
        id,
        serde_json::to_value(&patch)
            .expect("issue fields serialize")
            .as_object()
            .unwrap()
            .iter()
            .filter(|(k, v)| !matches!(k.as_str(), "task" | "if_revision")
                && (match k.as_str() {
                    "sha" | "note" => matches!(patch.state, Some(CloseState::Done)),
                    "reason" =>
                        matches!(patch.state, Some(CloseState::Cancel | CloseState::Discard)),
                    "survivor" => matches!(patch.state, Some(CloseState::Discard)),
                    _ => true,
                })
                && (!v.is_null() || matches!(k.as_str(), "parent" | "milestone"))
                && !v.as_array().is_some_and(Vec::is_empty))
            .map(|(k, v)| format!("{k} = {v}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let fields = IssueFields {
        title: patch.title,
        ask: patch.ask,
        parent: patch.parent,
        milestone: patch.milestone,
        assignee: patch.assignee,
    };
    if let Some(Some(parent)) = fields.parent
        && s.task(parent).is_none()
    {
        return Err(Refused::NotFound(format!("no parent {parent}")));
    }
    if fields != IssueFields::default() {
        events.push((
            Actor::Builder,
            ProjectEvent::BuilderTaskEdited {
                task: id,
                request_id: None,
                fields,
            },
        ));
    }
    if let Some(state) = patch.state {
        match state {
            CloseState::Cancel | CloseState::Discard => {
                let mut reason = patch
                    .reason
                    .filter(|v| !v.trim().is_empty())
                    .ok_or_else(|| Refused::Rejected("closing needs a reason".into()))?;
                if matches!(state, CloseState::Discard) {
                    let survivor = patch
                        .survivor
                        .ok_or_else(|| Refused::Rejected("a duplicate needs a survivor".into()))?;
                    if survivor == id {
                        return Err(Refused::Rejected("a duplicate cannot name itself".into()));
                    }
                    let other = receipt(s, survivor)?;
                    reason = format!("Duplicate of T-{:03}: {reason}", other.number);
                }
                events.extend(
                    crate::tools::curate::cancel_events(s, clock, Actor::Builder, id, &reason)
                        .map_err(Refused::WrongState)?,
                );
            }
            CloseState::Reopen => {
                events.insert(0, task_event(TaskEvent::BuilderReopened));
                for branch in s
                    .task_branches(id)
                    .filter(|b| b.status == x100_core::codebase::BranchStatus::Active)
                {
                    events.push((
                        Actor::Daemon,
                        ProjectEvent::BranchUpdated {
                            branch: branch.id,
                            head: branch.head.clone(),
                            status: Some(x100_core::codebase::BranchStatus::Discarded),
                        },
                    ));
                }
            }
            CloseState::Done => {
                if !patch.assignee.map_or(r.assigned_to_builder, |a| {
                    a == x100_core::builder_edit::PersonAssignment::Builder
                }) {
                    return Err(Refused::WrongState(
                        "completion requires a task assigned to the builder".into(),
                    ));
                }
                let commit = patch
                    .sha
                    .ok_or_else(|| Refused::Rejected("completion needs a commit SHA".into()))?;
                if !matches!(commit.0.len(), 40 | 64)
                    || !commit.0.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err(Refused::Rejected("expected a full commit SHA".into()));
                }
                let git = crate::ctx::git_of(s)
                    .ok_or_else(|| Refused::WrongState("project has no code directory".into()))?;
                let main = git
                    .resolve(&crate::branches::main_branch(&git).map_err(Refused::Rejected)?)
                    .map_err(|e| Refused::Rejected(e.to_string()))?;
                if !git
                    .is_ancestor(&commit, &main)
                    .map_err(|e| Refused::Rejected(e.to_string()))?
                {
                    return Err(Refused::Rejected("commit is not on main".into()));
                }
                events.push(task_event(TaskEvent::BuilderCompleted {
                    commit,
                    note: patch.note,
                }));
            }
        }
    }
    if events.is_empty() {
        return Err(Refused::Rejected("no fields to update".into()));
    }
    let mut state = r.state.clone();
    for (_, event) in &events {
        if let ProjectEvent::Task { task, event } = event
            && *task == id
        {
            state = x100_core::task::next(&state, event)
                .map_err(|e| Refused::WrongState(e.to_string()))?;
        }
    }
    events.extend(notice(s, clock, Target::Task(id), body)?);
    Ok(events)
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::testing::{LogBuilder, fernleaf};
    use x100_core::time::FakeClock;

    #[test]
    fn a_builder_subtask_keeps_its_parents_conversation() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let root = b.builder_starts_thread("Plan the release");
        let mut task = b.state().task(f.site).unwrap().task.clone();
        let parent = b.id(TaskId::new);
        task.id = parent;
        task.conversation = Some(root);
        let opening = crate::builder::the_leads(b.state(), f.lead);
        b.push(Actor::Builder, ProjectEvent::TaskOpened { task, opening });
        let issue = NewIssue {
            request_id: "release".into(),
            title: "Write notes".into(),
            ask: String::new(),
            parent: Some(parent),
            priority: None,
            size: None,
            specs: vec![],
            milestone: None,
            assignee: None,
        };
        let (events, id) = create(b.state(), &FakeClock::new(b.now()), issue, None).unwrap();
        for (by, event) in events {
            b.push(by, event);
        }
        assert_eq!(b.state().task(id).unwrap().task.conversation, Some(root));
    }
}
