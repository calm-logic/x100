mod access;
mod catalogue;
mod coverage;
pub(crate) mod curate;
mod entities;
mod evidence;
mod integrate;
pub(crate) mod land;
pub(crate) mod merge_request;
mod observe;
mod process;
mod reflect;
pub(crate) mod schema;
mod skills;
mod talk;
mod team;
mod work;

use serde_json::{Value, json};
use x100_core::agent::{AgentEvent, AgentState};
use x100_core::event::ProjectEvent;
use x100_core::fold::{AgentRecord, DaemonState, Project, ProjectState};
use x100_core::id::{ActionId, AgentId, FileId, RunId, TaskId};
use x100_core::party::Party;
use x100_core::review::MergeKey;
use x100_core::settings::DaemonSettings;
use x100_core::task::{ReviewState, TaskEvent, TaskState};
use x100_core::time::{Clock, Timestamp};
use x100_core::tool::{TaskOp, ToolCall};

use crate::ctx::Events;

pub(crate) use catalogue::{HARD_INPUTS, ON_MAIN, STOP_HERE, THE_BUILDER_HAS_IT, Tool};
pub(crate) use evidence::RecordJob;
pub(crate) use process::ProcessPlan;
pub(crate) use reflect::READ_LOG_MAX;
pub(crate) use schema::offered;
pub(crate) use skills::{QUERY_WORDS, RecallPlan};
pub use team::{READ_IMAGE_MAX, READ_IMAGES};
pub(crate) use team::{read_as_image, unreadable};
pub(crate) use work::{merged, report_failed, reuse_refusal, review_opened};

pub(crate) struct Ctx<'a> {
    pub project_id: Option<x100_core::id::ProjectId>,
    pub agent: AgentId,
    pub lease: Option<x100_core::run::Lease>,
    pub action: ActionId,
    pub now: Timestamp,
    pub settings: &'a DaemonSettings,
    pub clock: &'a dyn Clock,
    pub file_stored: bool,
    pub homebox: Option<&'a Result<Vec<HomeboxProject>, String>>,
    pub unmerged: bool,
    pub pages: &'a [String],
    pub found: Option<&'a Result<x100_core::access::Found, String>>,
    pub file_read: Option<&'a Result<Vec<u8>, String>>,
    pub merge_request: Option<&'a Result<merge_request::Read, String>>,
    pub spec_texts: Option<&'a Result<crate::specs::Texts, String>>,
    pub daemon: Option<&'a DaemonState>,
    pub installed: Option<&'a x100_router::Installed>,
    pub suppress_comment_wake: bool,
}

pub(crate) use x100_integrations::homebox::Project as HomeboxProject;

#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub commit: Vec<AgentId>,
    pub events: Events,
    pub merge: Option<MergePlan>,
    pub land: Option<land::Landing>,
    pub process: Option<ProcessPlan>,
    pub recall: Option<RecallPlan>,
    pub thread: Option<Box<x100_core::thread_search::Query>>,
    pub task_read: Option<TaskId>,
    pub reply: Option<String>,
    pub deploy: Option<DeployJob>,
    pub remote_repo: Option<RemoteRepoJob>,
    pub upsert_homebox: Option<UpsertHomeboxJob>,
    pub record: Option<RecordJob>,
    pub classify_batch: Option<ClassifyBatchJob>,
    pub outside: Option<crate::elsewhere::Sending>,
    pub interrupt: Option<AgentId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassifyBatchJob {
    pub question: String,
    pub options: Vec<(String, String)>,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeployJob {
    pub environment: Option<String>,
}

#[derive(Debug)]
pub(crate) struct RemoteRepoJob {
    pub extra_events: Events,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpsertHomeboxJob {
    pub environment: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MergePlan {
    pub run: RunId,
    pub task: Option<TaskId>,
    pub by: AgentId,
    pub from: AgentId,
    pub builders: bool,
}

impl MergePlan {
    pub(crate) fn of(state: &ProjectState, key: MergeKey) -> Option<MergePlan> {
        let task = key.task?;
        let a = state.task(task)?.state.assignment()?;
        let (by, builders) = match a.delegator {
            Party::Agent(delegator) => (delegator, false),
            Party::Builder => (a.assignee, true),
        };
        Some(MergePlan {
            run: key.run,
            task: key.task,
            by,
            from: a.assignee,
            builders,
        })
    }

    pub(crate) fn key(&self) -> MergeKey {
        MergeKey {
            run: self.run,
            task: self.task,
        }
    }

    pub(crate) fn request(&self) -> x100_core::action::Request {
        x100_core::action::Request::Merge {
            run: self.run,
            task: self.task,
        }
    }
}

pub(crate) type Refusal = String;

pub(crate) fn plan(state: &ProjectState, ctx: &Ctx, call: &ToolCall) -> Result<Plan, Refusal> {
    let tool = Tool::of(call);
    let project = state.project().ok_or("the project is not created yet")?;
    let me = state
        .agent(ctx.agent)
        .ok_or("the calling agent is not on the team")?;
    if me.state == AgentState::Retired {
        return Err("a retired agent has no tools".into());
    }
    let at = At {
        state,
        project,
        me,
        ctx,
    };
    if tool.lead_only() && !at.is_lead() {
        return Err(format!("only the project lead calls `{}`", tool.name()));
    }
    if !tool.offered_to(at.purpose(), at.is_lead()) {
        return Err(not_offered(tool, at.purpose()));
    }
    if let Some(bound) = at.review_task() {
        reviews_only(state, call, bound)?;
    }
    match call {
        ToolCall::Delegate {
            name,
            reuse,
            task,
            effort,
            priority,
            size,
            image_generation,
            models,
        } => work::delegate(
            &at,
            name.as_deref(),
            *reuse,
            task,
            *effort,
            *priority,
            *size,
            *image_generation,
            models,
        ),
        ToolCall::Review { task, verdict } => work::review(&at, *task, verdict),
        ToolCall::CannotSee { task, what } => work::cannot_see(&at, *task, what),
        ToolCall::Report {
            post,
            task,
            outcome,
            summary,
            no_evidence,
            evidence,
            coverage,
        } => work::report(
            &at,
            *task,
            outcome,
            summary,
            no_evidence.as_deref(),
            evidence,
            coverage,
            post.as_deref(),
        ),
        ToolCall::Land {
            title,
            summary,
            paths,
            task,
            parent,
        } => land::land(&at, title, summary, paths, *task, *parent),
        ToolCall::ReadMergeRequest { task, page, .. } => merge_request::read(&at, *task, *page),
        ToolCall::RecordEvidence {
            task,
            target,
            steps,
        } => evidence::record(&at, *task, target, steps),
        ToolCall::Task(op) => task(&at, op),
        ToolCall::Ask {
            text,
            header,
            options,
        } => talk::ask(&at, text, header, options),
        ToolCall::StartThread { title, body } => talk::start_thread(&at, title, body),
        ToolCall::Comment {
            contains_evidence,
            on,
            text,
            attachments,
            in_reply_to,
            mentions,
        } => crate::comments::comment_with_options(
            state,
            ctx.clock,
            Party::Agent(ctx.agent),
            on.clone(),
            text,
            *in_reply_to,
            None,
            attachments,
            mentions,
            &crate::comments::attached_evidence(state, attachments, *contains_evidence, false),
            ctx.suppress_comment_wake,
            None,
        )
        .map(|(id, _, events)| Plan {
            events,
            reply: second_half(&at, on, *in_reply_to)
                .map(|next| json!({ "comment": id, "next": next }).to_string()),
            ..Plan::default()
        }),
        ToolCall::Message {
            to,
            body,
            attachments,
            in_reply_to,
        } => talk::message(&at, *to, body, attachments, *in_reply_to),
        ToolCall::Wait {
            deadline,
            task,
            progress,
            observe,
        } => talk::wait(&at, *deadline, *task, progress, *observe),
        ToolCall::Schedule { when, does } => talk::schedule(&at, *when, does),
        ToolCall::CancelJob { job } => talk::cancel(&at, *job),
        ToolCall::ReadFile { file } => team::read_file(&at, *file),
        ToolCall::AddFile {
            name,
            media_type,
            size,
            hash,
        } => team::add_file(&at, name, media_type, *size, hash),
        ToolCall::SetPreview { url } => team::set_preview(&at, url),
        ToolCall::StartProcess {
            name,
            command,
            port,
        } => process::start(&at, name, command, *port),
        ToolCall::StopProcess { name } => process::stop(&at, name),
        ToolCall::ListIntegrations {} => integrate::list(&at),
        ToolCall::LinkProject {
            homebox_project,
            environment,
        } => integrate::link(&at, homebox_project, environment.as_deref()),
        ToolCall::UpsertHomebox { environment } => {
            integrate::upsert_homebox(&at, environment.clone())
        }
        ToolCall::Deploy { environment } => integrate::deploy(&at, environment.clone()),
        ToolCall::RequestAccess { access, found, .. } => {
            access::request(&at, *access, found.as_ref())
        }
        ToolCall::ListSecrets {} => team::list_secrets(&at),
        ToolCall::UpdateProjectSettings {
            name,
            intent,
            preview,
            remote_repo,
        } => team::update_project_settings(
            &at,
            name.as_deref(),
            intent.as_deref(),
            preview.as_deref(),
            *remote_repo,
        ),
        ToolCall::ListCodebases {} => entities::list_codebases(&at),
        ToolCall::AddCodebase {
            name,
            path,
            default_branch,
            repository,
        } => entities::add_codebase(
            &at,
            name,
            path,
            default_branch.as_deref(),
            repository.as_deref(),
        ),
        ToolCall::ListEnvironments {} => entities::list_environments(&at),
        ToolCall::Environments {}
        | ToolCall::OtherAgents {}
        | ToolCall::EnvHttp(_)
        | ToolCall::RemoteRun(_)
        | ToolCall::RemoteStatus { .. }
        | ToolCall::RemoteStop { .. } => Err("this tool requires the live run desk".into()),
        ToolCall::UpsertEnvironment {
            id,
            name,
            kind,
            purpose,
            url,
            status,
        } => entities::upsert_environment(&at, *id, name, kind, *purpose, url.as_deref(), status),
        ToolCall::AddEvidence {
            task,
            captured_on,
            kind,
            file,
            summary,
        } => entities::add_evidence(&at, *task, *captured_on, kind, *file, summary),
        ToolCall::ClassifyBatch {
            question,
            options,
            items,
        } => classify_batch(&at, question, options, items),
        ToolCall::SearchLog { query, limit } => skills::search_log(&at, query, *limit),
        ToolCall::Thread { filter } => Ok(Plan {
            thread: Some(filter.clone()),
            ..Plan::default()
        }),
        ToolCall::LoadSkill { name } => skills::load_skill(&at, name),
        ToolCall::ReadLog { from, to } => reflect::read_log(&at, *from, *to),
        ToolCall::ProposeChange(proposal) => reflect::propose(&at, proposal),
    }
}

fn not_offered(tool: Tool, purpose: x100_core::run::RunPurpose) -> Refusal {
    match (tool, purpose) {
        (Tool::Review, _) => {
            "`review` is not offered to you: a Review run, started by x100 with an \
             agent of its own, reviews each report on a task you delegated, and its verdict is \
             final. You hear it as Reviewed in your inbox: after the merge when it accepts, at \
             once when it sends the task back or discards it"
                .into()
        }
        (_, x100_core::run::RunPurpose::Review) => format!(
            "`{}` is not offered to a Review run: you review your one task with `review`, \
             reading it with `thread`, `task` (`read` and `search`), `read_merge_request`, \
             `read_file` and your working directory",
            tool.name()
        ),
        _ => format!("`{}` is not offered to you", tool.name()),
    }
}

fn reviews_only(state: &ProjectState, call: &ToolCall, bound: TaskId) -> Result<(), Refusal> {
    let named = match call {
        ToolCall::Review { task, .. }
        | ToolCall::CannotSee { task, .. }
        | ToolCall::ReadMergeRequest { task, .. }
        | ToolCall::RecordEvidence { task, .. } => Some(*task),
        ToolCall::Task(TaskOp::Read { task }) => x100_core::task_search::find(state, task)
            .ok()
            .map(|n| n.task.task.id),
        ToolCall::Task(op) if !op.reads_only() => {
            return Err(format!(
                "a Review run reads tasks and searches them with `task`, and changes none: \
                 your verdict on task {bound} is `review`"
            ));
        }
        ToolCall::Comment { on, .. } => match on {
            x100_core::comment::Target::Task(task) => Some(*task),
            x100_core::comment::Target::File(_) => {
                return Err(format!(
                    "a Review run comments only on the task it reviews, {bound}"
                ));
            }
        },
        _ => None,
    };
    let doing = match call {
        ToolCall::Review { .. } => "review",
        ToolCall::CannotSee { .. } => "raise what you cannot see on",
        ToolCall::ReadMergeRequest { .. } => "read the merge request of",
        ToolCall::RecordEvidence { .. } => "record evidence on",
        ToolCall::Comment { .. } => "comment on",
        _ => "read",
    };
    let reads = matches!(
        call,
        ToolCall::ReadMergeRequest { .. } | ToolCall::Task(TaskOp::Read { .. })
    );
    match named {
        Some(task) if reads && state.reviewed_by_x100(bound) == Some(task) => Ok(()),
        Some(task) if task != bound => Err(format!(
            "you review task {bound} and work on no other, so you cannot {doing} task {task}"
        )),
        _ => Ok(()),
    }
}

pub(crate) struct At<'a> {
    pub state: &'a ProjectState,
    pub project: &'a Project,
    pub me: &'a AgentRecord,
    pub ctx: &'a Ctx<'a>,
}

impl At<'_> {
    pub fn id(&self) -> AgentId {
        self.me.id
    }

    pub(crate) fn specs(&self, links: &[x100_core::spec::SpecLink]) -> Result<(), String> {
        crate::specs::check(&self.project.settings, self.ctx.spec_texts, links)
    }

    pub(crate) fn unlinked_specs(
        &self,
        links: &[x100_core::spec::SpecLink],
    ) -> Result<Vec<crate::specs::SpecFile>, String> {
        if !self.project.settings.specs || !links.is_empty() {
            return Ok(Vec::new());
        }
        match self.ctx.spec_texts {
            Some(Ok(texts)) => Ok(texts.on_record.clone()),
            Some(Err(why)) => Err(why.clone()),
            None => Ok(Vec::new()),
        }
    }

    pub(crate) fn lease_tier(&self) -> Option<x100_core::harness::Tier> {
        let grant = &self.state.lease(self.ctx.lease?)?.grant;
        self.ctx.daemon?.model_tier(grant.harness, &grant.model)
    }

    pub(crate) fn is_lead(&self) -> bool {
        self.state.is_lead(self.me.id)
    }

    pub(crate) fn lease_run(&self) -> Option<x100_core::id::RunId> {
        Some(self.ctx.lease?.run)
    }

    pub(crate) fn purpose(&self) -> x100_core::run::RunPurpose {
        self.ctx
            .lease
            .and_then(|l| self.state.lease(l))
            .map_or(x100_core::run::RunPurpose::Work, |d| d.run.purpose)
    }

    pub(crate) fn review_task(&self) -> Option<TaskId> {
        let d = self.state.lease(self.ctx.lease?)?;
        (d.run.purpose == x100_core::run::RunPurpose::Review)
            .then_some(d.run.task)
            .flatten()
    }

    pub(crate) fn lease_branch(&self) -> Option<x100_core::id::RunId> {
        self.state.lease(self.ctx.lease?)?.run.branched()
    }

    fn conversation(&self) -> Option<x100_core::id::MessageId> {
        if self.state.action(self.ctx.action).is_some() {
            return self.state.action_thread(self.ctx.action);
        }
        if !self.is_lead()
            && let Some(id) = self.lease_task()
        {
            return self.state.task(id)?.task.conversation;
        }
        self.state.agent_thread(self.id())
    }

    pub(crate) fn lease_task(&self) -> Option<TaskId> {
        self.state.lease(self.ctx.lease?)?.run.task
    }
}

fn classify_batch(
    at: &At,
    question: &str,
    options: &[x100_core::tool::ClassifyOption],
    items: &[String],
) -> Result<Plan, Refusal> {
    if at.ctx.settings.active_decision_model().is_none() {
        return Err(
            "no decision model is connected: connect Jev, Gemini Decision 1, or OpenAI Decisions \
             in Settings first"
                .into(),
        );
    }
    let question = question.trim();
    if question.is_empty() {
        return Err("`question` cannot be empty".into());
    }
    if items.is_empty() || items.len() > x100_gate::triage::MAX_BATCH_ITEMS {
        return Err(format!(
            "`items` must contain between 1 and {} entries",
            x100_gate::triage::MAX_BATCH_ITEMS
        ));
    }
    if options.len() < x100_gate::triage::MIN_BATCH_OPTIONS
        || options.len() > x100_gate::triage::MAX_BATCH_OPTIONS
    {
        return Err(format!(
            "`options` must contain between {} and {} choices",
            x100_gate::triage::MIN_BATCH_OPTIONS,
            x100_gate::triage::MAX_BATCH_OPTIONS
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut parsed = Vec::with_capacity(options.len());
    for opt in options {
        let name = opt.name.trim();
        let desc = opt.description.trim();
        if name.is_empty() || desc.is_empty() {
            return Err("each option needs a non-empty `name` and `description`".into());
        }
        if !seen.insert(name.to_owned()) {
            return Err(format!("duplicate option name `{name}`"));
        }
        parsed.push((name.to_owned(), desc.to_owned()));
    }
    Ok(Plan {
        classify_batch: Some(ClassifyBatchJob {
            question: question.to_owned(),
            options: parsed,
            items: items.to_vec(),
        }),
        ..Plan::default()
    })
}

impl At<'_> {
    pub(crate) fn live_agent(&self, agent: AgentId) -> Result<&AgentRecord, Refusal> {
        match self.state.agent(agent) {
            Some(a) if a.state != AgentState::Retired => Ok(a),
            Some(_) => Err(format!("{agent} is retired")),
            None => Err(format!("{agent} is not on the team")),
        }
    }

    pub(crate) fn is_my_delegate(&self, agent: AgentId) -> bool {
        self.state.parent_of(agent) == Some(self.id())
    }

    pub(crate) fn files_exist(&self, files: &[FileId]) -> Result<(), Refusal> {
        match files.iter().find(|f| self.state.file(**f).is_none()) {
            Some(f) => Err(format!("there is no file {f}")),
            None => Ok(()),
        }
    }

    pub fn held_task(&self, task: TaskId) -> Result<x100_core::task::Assignment, Refusal> {
        let rec = self
            .state
            .task(task)
            .ok_or_else(|| format!("there is no task {task}"))?;
        let mine = match &rec.state {
            TaskState::Pending(a) => Some(a),
            s if s.worked_by().is_some() => s.assignment(),
            _ => None,
        };
        match (mine, &rec.state) {
            (Some(a), _) if a.assignee == self.id() => Ok(a.clone()),
            (Some(_), _) => Err(format!(
                "task {task} is not yours: only the agent it was delegated to can do that"
            )),
            (_, other) if work::failed_builder_task(self, task).is_some() => Err(format!(
                "task {task} is {} (failed), not in progress: resume it with `task` `update` and \
                 your progress, or `report` to submit a new report directly",
                other.name()
            )),
            (_, TaskState::InReview(_, _, ReviewState::Requested)) => Err(format!(
                "task {task} is In review, waiting on its reviewer: it is yours to work on again \
                 only if changes are requested"
            )),
            (_, other) => Err(format!("task {task} is {}, not in progress", other.name())),
        }
    }
}

fn task(at: &At, op: &TaskOp) -> Result<Plan, Refusal> {
    match op {
        TaskOp::Raise {
            title,
            ask,
            part,
            attachments,
            parent,
            specs,
            codebases,
            size,
        } => work::raise(
            at,
            title,
            ask,
            part,
            attachments,
            *parent,
            specs,
            codebases,
            *size,
        ),
        TaskOp::Read { task } => curate::read(at, task),
        TaskOp::Search(filter) => curate::search(at, filter),
        TaskOp::Update {
            task,
            progress,
            effort,
            specs,
        } => work::update(at, *task, progress.as_ref(), *effort, specs.as_deref()),
        TaskOp::Cancel { task, reason } => curate::cancel(at, *task, reason),
        TaskOp::Size { task, size, why } => work::set_size(at, *task, *size, why),
    }
    .map_err(|why| format!("`task` `{}` refused: {why}", op.name()))
}

fn second_half(
    at: &At,
    on: &x100_core::comment::Target,
    in_reply_to: Option<x100_core::id::CommentId>,
) -> Option<String> {
    let task = at
        .review_task()
        .filter(|t| in_reply_to.is_none() && *on == x100_core::comment::Target::Task(*t))?;
    at.state
        .owes_a_look(at.id(), task)
        .then(|| crate::pack::second_half(at.state, task))
        .flatten()
}

pub(crate) fn reply(call: &ToolCall, events: &[ProjectEvent]) -> String {
    let message = || {
        events.iter().find_map(|e| match e {
            ProjectEvent::MessageSent(m) => Some(m.id),
            _ => None,
        })
    };
    let task = || {
        events.iter().find_map(|e| match e {
            ProjectEvent::TaskOpened { task, .. } => Some(task.id),
            ProjectEvent::Task { task, .. } => Some(*task),
            _ => None,
        })
    };
    let merge = || {
        events.iter().find_map(|e| match e {
            ProjectEvent::Task {
                event: TaskEvent::Merged { commit },
                ..
            } => Some(json!({ "merged": commit.0 })),
            ProjectEvent::Task {
                event: TaskEvent::MergeFailed { conflict, .. },
                ..
            } => Some(json!({ "merge_failed": conflict })),
            _ => None,
        })
    };
    let mut out = match call {
        ToolCall::Delegate { .. } => {
            let run = events.iter().find_map(|e| match e {
                ProjectEvent::RunOpened(r) => Some(r),
                _ => None,
            });
            json!({
                "task": task(),
                "agent": run.map(|r| r.agent),
                "run": run.map(|r| r.id),
                "continues": run.and_then(|r| r.continues),
                "pending": true,
            })
        }
        ToolCall::Review { task, .. } => json!({ "task": task }),
        ToolCall::Land { .. } => json!({ "task": task() }),
        ToolCall::CannotSee { task, .. } => json!({
            "task": task,
            "raised": true,
            "note": "The builder is told, and the task stays In review. The builder's answer \
                     comes to your inbox: look again, or the builder reviews it.",
        }),
        ToolCall::Report { task, .. } => {
            let comment = events.iter().find_map(|e| match e {
                ProjectEvent::Commented(c) => Some(c.id),
                _ => None,
            });
            let evidence: Vec<_> = events
                .iter()
                .filter_map(|e| match e {
                    ProjectEvent::EvidenceRecorded(item) => Some(item.id),
                    _ => None,
                })
                .collect();
            let mut m = serde_json::Map::new();
            m.insert("task".into(), json!(task));
            if let Some(c) = comment {
                m.insert("comment".into(), json!(c));
            }
            if !evidence.is_empty() {
                m.insert("evidence".into(), json!(evidence));
            }
            Value::Object(m)
        }
        ToolCall::Task(TaskOp::Raise { .. }) => json!({ "task": task() }),
        ToolCall::Task(TaskOp::Cancel { .. }) => {
            let cancelled: Vec<_> = events
                .iter()
                .filter_map(|e| match e {
                    ProjectEvent::Task {
                        task,
                        event: TaskEvent::Cancelled { .. },
                    } => Some(task),
                    _ => None,
                })
                .collect();
            json!({ "cancelled": cancelled })
        }
        ToolCall::StartThread { .. } => json!({ "thread": message() }),
        ToolCall::Ask { .. } | ToolCall::Message { .. } => json!({ "message": message() }),
        ToolCall::Comment { .. } => json!({
            "comment": events.iter().find_map(|e| match e {
                ProjectEvent::Commented(c) => Some(c.id),
                _ => None,
            })
        }),
        ToolCall::Task(TaskOp::Update { task, .. }) => {
            let comment = events.iter().find_map(|e| match e {
                ProjectEvent::Commented(c) => Some(c.id),
                _ => None,
            });
            match comment {
                Some(c) => json!({ "task": task, "comment": c }),
                None => json!({ "task": task }),
            }
        }
        ToolCall::Task(TaskOp::Size { task, size, .. }) => {
            json!({ "task": task, "size": size.get() })
        }
        ToolCall::Wait { .. } => match events.iter().find_map(|e| match e {
            ProjectEvent::Agent {
                event: AgentEvent::WaitOpened(w),
                ..
            } => Some(w),
            _ => None,
        }) {
            Some(w) => json!({
                "wait": w.id,
                "waiting_on": "inbox",
                "deadline": w.deadline.as_millis(),
            }),
            None => json!({}),
        },
        ToolCall::Schedule { .. } => json!({
            "job": events.iter().find_map(|e| match e {
                ProjectEvent::JobScheduled(j) => Some(j.id),
                _ => None,
            })
        }),
        ToolCall::CancelJob { job } => json!({ "job": job, "cancelled": true }),
        ToolCall::UpdateProjectSettings { .. } => {
            let mut out = serde_json::Map::new();
            for e in events {
                match e {
                    ProjectEvent::Renamed(i) => {
                        out.insert("name".into(), json!(i.name));
                        out.insert("intent".into(), json!(i.intent));
                    }
                    ProjectEvent::PreviewSet { url } => {
                        out.insert("preview".into(), json!(url));
                    }
                    ProjectEvent::SettingChanged(
                        x100_core::project::SettingChange::RemoteRepo(on),
                    ) => {
                        out.insert("remote_repo".into(), json!(on));
                        out.insert("auto_sync".into(), json!(on));
                    }
                    ProjectEvent::SettingChanged(
                        x100_core::project::SettingChange::Repository(full),
                    ) => {
                        out.insert("repository".into(), json!(full));
                    }
                    _ => {}
                }
            }
            Value::Object(out)
        }
        ToolCall::AddCodebase { .. } => events
            .iter()
            .find_map(|e| match e {
                ProjectEvent::CodebaseAdded(c) => Some(json!({
                    "codebase": c.id,
                    "name": c.name,
                })),
                _ => None,
            })
            .unwrap_or_else(|| json!({})),
        ToolCall::UpsertEnvironment { .. } => events
            .iter()
            .find_map(|e| match e {
                ProjectEvent::EnvironmentAdded(env) | ProjectEvent::EnvironmentUpdated(env) => {
                    Some(json!({
                        "environment": env.id,
                        "name": env.name,
                    }))
                }
                _ => None,
            })
            .unwrap_or_else(|| json!({})),
        ToolCall::AddEvidence { .. } => events
            .iter()
            .find_map(|e| match e {
                ProjectEvent::EvidenceRecorded(item) => Some(json!({
                    "evidence": item.id,
                    "task": item.task,
                    "captured_on": item.captured_on,
                })),
                _ => None,
            })
            .unwrap_or_else(|| json!({})),
        ToolCall::AddFile { .. } => json!({
            "file": events.iter().find_map(|e| match e {
                ProjectEvent::FileAdded(f) => Some(f.id),
                _ => None,
            })
        }),
        ToolCall::SetPreview { url } => json!({ "preview": url }),
        ToolCall::StartProcess { name, .. } => json!({ "process": name, "running": true }),
        ToolCall::StopProcess { name } => json!({ "process": name, "running": false }),
        _ => json!({}),
    };
    if let (Some(extra), Value::Object(m)) = (merge(), &mut out)
        && let Value::Object(e) = extra
    {
        m.extend(e);
    }
    out.to_string()
}

pub(crate) fn reviewer(state: &ProjectState, task: TaskId) -> Option<String> {
    let a = state.task(task)?.state.assignment()?;
    if a.delegator == Party::Builder && !state.in_final_review(task) {
        return Some(who(state, Party::Builder));
    }
    Some(state.review_run_on(task).map_or_else(
        || "its Review run".to_owned(),
        |r| format!("its Review run, {}", who(state, Party::Agent(r.run.agent))),
    ))
}

pub(crate) fn who(state: &ProjectState, party: Party) -> String {
    match party {
        Party::Builder => "the builder".into(),
        Party::Agent(a) => state
            .agent(a)
            .map_or_else(|| a.to_string(), |r| format!("{} ({a})", r.name)),
    }
}

#[cfg(test)]
mod tests;
