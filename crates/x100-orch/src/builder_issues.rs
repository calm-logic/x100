use x100_core::builder_edit::{EditedTask, IssueFields, NewIssue};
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
            let (events, id) = writer.read(|s| create(s, writer.clock(), issue))?;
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

fn create(
    s: &ProjectState,
    clock: &dyn Clock,
    issue: NewIssue,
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
    for id in &issue.specs {
        if s.spec_entity(*id).is_none() {
            return Err(Refused::NotFound(format!("no specification {id}")));
        }
    }
    let project_lead = s
        .project()
        .ok_or_else(|| Refused::NotFound("no project".into()))?
        .lead;
    let id = new_id(clock, TaskId::new);
    let task = Task {
        id,
        title: issue.title,
        ask: issue.ask,
        raised_by: Party::Builder,
        parent: issue.parent,
        part: None,
        attachments: vec![],
        serves: None,
        also_serves: vec![],
        spec_ids: issue.specs,
        codebases: vec![],
    };
    let mut events = vec![(
        Actor::Builder,
        ProjectEvent::TaskOpened {
            task,
            opening: Opening::Raised,
        },
    )];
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
                assignee: issue.assignee,
                milestone: issue.milestone.map(Some),
                ..Default::default()
            },
        },
    ));
    events.push(deliver(clock, project_lead, InboxItem::Raised { task: id }));
    Ok((events, id))
}

use x100_core::builder_edit::{ChangeSpecification, CloseState, NewSpecification, UpdateIssue};
use x100_core::comment::{Comment, Target};
use x100_core::id::{CommentId, SpecId};
use x100_core::spec::{SpecStatus, Specification};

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
                .then(|| writer.read(|s| s.task(id).and_then(|r| r.state.worked_by())))
                .flatten();
            let events = writer.read(|s| update(s, writer.clock(), patch))?;
            writer.append(events)?;
            if let Some(worker) = interrupt {
                ctx.interrupt(worker, Some(id));
            }
            writer.read(|s| receipt(s, id))
        })
        .await
    }

    pub async fn create_specification(
        &self,
        project: ProjectId,
        item: NewSpecification,
    ) -> Result<Specification, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || {
            let w = ctx.writer();
            let (events, spec) = w.read(|s| {
                if s.spec_doc(item.document).is_none() {
                    return Err(Refused::NotFound(format!("no document {}", item.document)));
                }
                let spec = Specification {
                    id: new_id(w.clock(), SpecId::new),
                    doc: item.document,
                    category: item.section.unwrap_or_default(),
                    title: item.title,
                    body: item.text,
                    status: item.status.unwrap_or(SpecStatus::Draft),
                    author: None,
                    revision: 1,
                    code: None,
                    subcategory: None,
                    order: s.specs_in_doc(item.document).len() as u32,
                };
                write_spec(s, w.clock(), spec)
            })?;
            w.append(events)?;
            Ok(spec)
        })
        .await
    }

    pub async fn patch_specification(
        &self,
        project: ProjectId,
        item: ChangeSpecification,
    ) -> Result<Specification, Refused> {
        let ctx = self.ctx(project)?;
        blocking(move || {
            let w = ctx.writer();
            let (events, spec) = w.read(|s| {
                let mut spec = s
                    .spec_entity(item.spec)
                    .ok_or_else(|| Refused::NotFound(format!("no specification {}", item.spec)))?
                    .spec
                    .clone();
                if item.if_revision.is_some_and(|r| r != spec.revision) {
                    return Err(Refused::Rejected(format!(
                        "current revision is {}",
                        spec.revision
                    )));
                }
                if item.title.is_none() && item.text.is_none() && item.status.is_none() {
                    return Err(Refused::Rejected(
                        "no specification fields to update".into(),
                    ));
                }
                if let Some(title) = item.title {
                    spec.title = title;
                }
                if let Some(text) = item.text {
                    spec.body = text;
                }
                if let Some(status) = item.status {
                    spec.status = status;
                }
                spec.revision += 1;
                spec.author = None;
                write_spec(s, w.clock(), spec)
            })?;
            w.append(events)?;
            Ok(spec)
        })
        .await
    }
}

fn write_spec(
    s: &ProjectState,
    clock: &dyn Clock,
    spec: Specification,
) -> Result<(Events, Specification), Refused> {
    if spec.title.trim().is_empty()
        || x100_core::spec::code_only_title(&spec.title, spec.code.as_deref())
    {
        return Err(Refused::Rejected(
            "a specification needs a descriptive title".into(),
        ));
    }
    let mut events = vec![(
        Actor::Builder,
        ProjectEvent::SpecificationWritten(spec.clone()),
    )];
    events.extend(notice(
        s,
        clock,
        Target::Spec(spec.id),
        format!(
            "Builder wrote revision {} of {} ({:?}).",
            spec.revision, spec.title, spec.status
        ),
    )?);
    Ok((events, spec))
}

fn update(s: &ProjectState, clock: &dyn Clock, patch: UpdateIssue) -> Result<Events, Refused> {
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
    if !patch.link_specs.is_empty() || !patch.unlink_specs.is_empty() {
        let mut specs = r.spec_ids().to_vec();
        for spec in patch.link_specs.iter().chain(&patch.unlink_specs) {
            if s.spec_entity(*spec).is_none() {
                return Err(Refused::NotFound(format!("no specification {spec}")));
            }
        }
        specs.retain(|spec| !patch.unlink_specs.contains(spec));
        for spec in &patch.link_specs {
            if !specs.contains(spec) {
                specs.push(*spec);
            }
        }
        events.push(task_event(TaskEvent::SpecIdsSet(specs)));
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

impl Orchestrator {
    pub async fn create_spec_document(
        &self,
        project: ProjectId,
        title: String,
        description: String,
    ) -> Result<x100_core::spec::SpecDocument, Refused> {
        if title.trim().is_empty() {
            return Err(Refused::Rejected("a document needs a title".into()));
        }
        let ctx = self.ctx(project)?;
        blocking(move || {
            let w = ctx.writer();
            let doc = x100_core::spec::SpecDocument {
                id: new_id(w.clock(), x100_core::id::SpecDocId::new),
                title,
                description,
                author: None,
                status: SpecStatus::Draft,
                revision: 1,
            };
            let project_lead = w
                .read(|s| s.project().map(|p| p.lead))
                .ok_or_else(|| Refused::NotFound("no project".into()))?;
            let notice = InboxItem::BuilderDocument { document: doc.id };
            w.append(vec![
                (
                    Actor::Builder,
                    ProjectEvent::SpecDocumentWritten(doc.clone()),
                ),
                deliver(w.clock(), project_lead, notice),
            ])?;
            Ok(doc)
        })
        .await
    }
}
