//! The daemon's tools for agents, as pure functions from the folded state and a call to the events
//! that carry it out, or a refusal that says which rule it broke.
//!
//! [`plan`] is the whole decision. It reads nothing but the state and does no I/O, so every rule
//! is tested without a process. What a call needs from git (committing a worktree, merging a
//! branch) is named in the [`Plan`] and done by the desk, which also records the call as an action
//! and appends the events. [`reply`] turns the events into what the driver reads, so the start
//! pack can rebuild a call's result from the log.

mod access;
mod catalogue;
mod coverage;
pub(crate) mod curate;
mod entities;
mod evidence;
mod integrate;
mod memory;
pub(crate) mod merge_request;
mod process;
mod reflect;
mod schema;
pub(crate) mod setup;
mod spec_curation;
mod talk;
mod team;
mod work;

use serde_json::{Value, json};
use x100_core::agent::{AgentEvent, AgentState};
use x100_core::appearance::{Appearance, Outline};
use x100_core::dice::Dice;
use x100_core::event::ProjectEvent;
use x100_core::fold::{AgentRecord, DaemonState, Project, ProjectState};
use x100_core::id::{ActionId, AgentId, FileId, TaskId};
use x100_core::party::Party;
use x100_core::settings::DaemonSettings;
use x100_core::task::{ReviewState, TaskEvent, TaskState};
use x100_core::time::{Clock, Timestamp};
use x100_core::tool::ToolCall;

use crate::ctx::Events;

pub(crate) use catalogue::{
    END_THE_TURN, HARD_INPUTS, ON_MAIN, SET_UP, SET_UP_IMPORTED, SET_UP_READY, Tool,
};
pub(crate) use evidence::RecordJob;
pub(crate) use memory::{MemoryPlan, QUERY_WORDS};
pub(crate) use process::ProcessPlan;
pub(crate) use reflect::{READ_LOG_MAX, TrialPlan};
pub(crate) use schema::schema;
pub(crate) use team::{read_as_image, unreadable};
pub(crate) use work::{merged, promoted, report_failed};

/// Who is calling, and what the call may assume about the world outside the log.
pub(crate) struct Ctx<'a> {
    pub project_id: Option<x100_core::id::ProjectId>,
    pub agent: AgentId,
    /// The driver making this call.
    pub driver: Option<x100_core::id::DriverId>,
    /// The action the call is carried out as, which a team change names.
    pub action: ActionId,
    pub now: Timestamp,
    pub settings: &'a DaemonSettings,
    pub clock: &'a dyn Clock,
    /// What a new agent's look is rolled with.
    pub dice: &'a dyn Dice,
    /// For `add_file`: whether the bytes it names are in the project's file store.
    pub file_stored: bool,
    /// For `list_integrations` and `link_project`: the connected Homebox's projects, asked
    /// before the call is decided, or why they could not be.
    pub homebox: Option<&'a Result<Vec<HomeboxProject>, String>>,
    /// For `deploy`: the caller's worktree holds work the project's main branch does not have yet.
    pub unmerged: bool,
    /// For `report`: the page files the caller's work changed against main.
    pub pages: &'a [String],
    /// For `request_access`: what the daemon finds at the path now, or why it cannot be granted.
    pub found: Option<&'a Result<x100_core::access::Found, String>>,
    /// For `read_file`: the file's bytes, read from the file store when the file is one the tool
    /// reads, or why they could not be.
    pub file_read: Option<&'a Result<Vec<u8>, String>>,
    /// For `read_merge_request`: what the daemon read of the merge request from the repository,
    /// or why it could not.
    pub merge_request: Option<&'a Result<merge_request::Read, String>>,
    /// The daemon's state when available, used to validate requested harnesses and models.
    pub daemon: Option<&'a DaemonState>,
    /// For `comment`: whether the decision model judged this worker comment as FYI-only so its
    /// recipients do not need to be woken.
    pub suppress_comment_wake: bool,
}

pub(crate) use x100_integrations::homebox::Project as HomeboxProject;

/// What carrying out a call takes.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// Worktrees to commit to their branches first, so their work travels with the call.
    pub commit: Vec<AgentId>,
    pub events: Events,
    /// A merge that follows the events, whose outcome decides what is appended after it.
    pub merge: Option<MergePlan>,
    /// A code directory to make before the events are appended, for a project being set up.
    pub code_dir: Option<NewCodeDir>,
    /// A process to start or stop in the agent's sandbox before the events are appended.
    pub process: Option<ProcessPlan>,
    /// Notes, skills or the log to read or write before the events are appended; their events
    /// follow this plan's own.
    pub memory: Option<MemoryPlan>,
    /// What the driver reads, when it is not made from the events.
    pub reply: Option<String>,
    /// A deploy, which the daemon does after the call returns, since it takes minutes; its result
    /// reaches the agent's inbox.
    pub deploy: Option<DeployJob>,
    /// Enabling the remote GitHub repository (private repo creation + initial push), run outside
    /// the project's writer lock.
    pub remote_repo: Option<RemoteRepoJob>,
    /// Upserting the project in Homebox and reading its remote environments and URLs, run outside
    /// the project's writer lock.
    pub upsert_homebox: Option<UpsertHomeboxJob>,
    /// A change to try in the lab, which also runs after the call returns; its verdict reaches the
    /// agent's inbox.
    pub trial: Option<TrialPlan>,
    /// A recording to make outside the project's lock, whose file is appended when it is done.
    pub record: Option<RecordJob>,
    /// A batch classification to run in parallel against the connected decision model outside the
    /// project's writer lock.
    pub classify_batch: Option<ClassifyBatchJob>,
    /// An agent whose running turn stops once the events are appended, at its supervisor's
    /// `comment` with `stop`.
    pub interrupt: Option<AgentId>,
}

/// The assignee of the task `on` names, whose turn the caller may stop: the caller is its
/// supervisor.
fn stop_target(at: &At, on: &x100_core::comment::Target) -> Result<AgentId, Refusal> {
    let x100_core::comment::Target::Task(task) = on else {
        return Err(
            "`stop` is for a comment on a task (`tsk_...`): it stops its assignee's turn".into(),
        );
    };
    let assignee = at
        .state
        .task(*task)
        .and_then(|t| t.state.assignment())
        .map(|a| a.assignee)
        .ok_or_else(|| format!("task {task} has no assignee whose turn could stop"))?;
    let supervisor = at.state.project().and_then(|p| p.team.parent(assignee));
    if supervisor != Some(at.id()) {
        return Err(format!(
            "only the supervisor of task {task}'s assignee stops its turn: you are not"
        ));
    }
    Ok(assignee)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClassifyBatchJob {
    pub question: String,
    pub options: Vec<(String, String)>,
    pub items: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeployJob {
    /// `None` for the linked one.
    pub environment: Option<String>,
}

#[derive(Debug)]
pub(crate) struct RemoteRepoJob {
    /// Any additional operational setting events (`Renamed`, `PreviewSet`) from the same call.
    pub extra_events: Events,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpsertHomeboxJob {
    /// `None` for production (or the linked environment).
    pub environment: Option<String>,
}

/// Where a project being set up gets its code directory: `<root>/<slug>`, or with a number after
/// the slug if that is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewCodeDir {
    pub root: std::path::PathBuf,
    pub slug: String,
}

/// An accepted task's landing on main: its merge request's squash merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MergePlan {
    pub task: TaskId,
    /// The agent whose acceptance causes it: the delegator, or the CEO for the builder's task.
    pub by: AgentId,
    pub from: AgentId,
    /// The builder's own task, which the chief's report closes: its round ends and its accept is
    /// reflected on.
    pub builders: bool,
}

impl MergePlan {
    /// The merge an accepted task waits for, read back from the log, as for a held merge the
    /// builder has just decided.
    pub(crate) fn of(state: &ProjectState, task: TaskId) -> Option<MergePlan> {
        let a = state.task(task)?.state.assignment()?;
        Some(match a.delegator {
            Party::Agent(delegator) => MergePlan {
                task,
                by: delegator,
                from: a.assignee,
                builders: false,
            },
            Party::Builder => MergePlan {
                task,
                by: a.assignee,
                from: a.assignee,
                builders: true,
            },
        })
    }
}

/// A rule the call broke, in words the agent can act on.
pub(crate) type Refusal = String;

/// Decides a call. The caller's driver is assumed to be the agent's current one; the desk checks.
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
    if tool.ceo_only() && !at.is_ceo() {
        if tool == Tool::WriteSpec {
            return Err(
                "only the chief updates the specs with `write_spec`: propose new specs or spec \
                 updates to the chief by commenting on a task or spec thread (`comment`) or in \
                 your `report`"
                    .into(),
            );
        }
        if tool == Tool::Message {
            return Err(
                "only the chief uses `message`, and only to write to the builder; agents talk to \
                 each other on the thread of the task or spec it is about, with `comment` \
                 (an @mention wakes them)"
                    .into(),
            );
        }
        return Err(format!("only the chief calls `{}`", tool.name()));
    }
    if tool.manager_only() && !at.is_manager() {
        if tool == Tool::RaiseTask {
            return Err(
                "only managers (chief, leads, and manager workers) raise tasks: note steps of \
                 your own work with `update_task`, or comment on your task thread (or report) so \
                 your manager can raise a follow-up"
                    .into(),
            );
        }
        return Err(format!(
            "only managers (chief, leads, and manager workers) call `{}`: non-manager workers \
             cannot create workers, raise tasks, delegate, or review reports (though your driving \
             agent may still use its own internal subagents inside your sandbox)",
            tool.name()
        ));
    }
    match call {
        ToolCall::Delegate {
            to,
            task,
            effort,
            priority,
            size,
            models,
            fresh,
        } => work::delegate(&at, to, task, *effort, *priority, *size, models, *fresh),
        ToolCall::SetTaskSize { task, size, why } => work::set_size(&at, *task, *size, why),
        ToolCall::Review { task, verdict } => work::review(&at, *task, verdict),
        ToolCall::Report {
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
        ),
        ToolCall::ReadMergeRequest { task, page, .. } => merge_request::read(&at, *task, *page),
        ToolCall::RecordEvidence {
            task,
            target,
            steps,
        } => evidence::record(&at, *task, target, steps),
        ToolCall::RaiseTask {
            title,
            ask,
            part,
            attachments,
            parent,
            serves,
            spec_links,
            spec_ids,
            codebases,
            size,
        } => {
            let links = crate::tree::combine_links(serves.as_ref(), spec_links);
            work::raise(
                &at,
                title,
                ask,
                part,
                attachments,
                *parent,
                &links,
                spec_ids,
                codebases,
                *size,
            )
        }
        ToolCall::SearchTasks { filter } => curate::search(&at, filter),
        ToolCall::ReadTask { task } => curate::read(&at, task),
        ToolCall::CancelTask { task, reason } => curate::cancel(&at, *task, reason),
        ToolCall::ReassignTask { task, to } => curate::reassign(&at, *task, *to),
        ToolCall::StartTask { task } => work::start(&at, *task),
        ToolCall::Comment {
            on,
            body,
            in_reply_to,
            mentions,
            evidence,
            request_review,
            no_evidence,
            stop,
        } => {
            // A stop ends the assignee's turn, so it is its supervisor's alone to ask for, and it
            // always wakes the assignee: the comment is what its next turn starts with.
            let stops = if *stop {
                if *request_review {
                    return Err("`stop` and `request_review` do not go together".into());
                }
                Some(stop_target(&at, on)?)
            } else {
                None
            };
            let suppress = ctx.suppress_comment_wake && stops.is_none();
            if *request_review {
                work::comment_and_request_review(
                    &at,
                    on,
                    body,
                    *in_reply_to,
                    mentions,
                    evidence,
                    no_evidence.as_deref(),
                )
            } else {
                crate::comments::post_with_options(
                    state,
                    ctx.clock,
                    Party::Agent(ctx.agent),
                    on.clone(),
                    body,
                    *in_reply_to,
                    None,
                    mentions,
                    evidence,
                    suppress,
                    None,
                )
                .map(|(_, _, mut events)| {
                    if stops.is_some() {
                        for (_, e) in &mut events {
                            if let ProjectEvent::Commented(c) = e {
                                c.stop = true;
                            }
                        }
                    }
                    Plan {
                        events,
                        interrupt: stops,
                        ..Plan::default()
                    }
                })
            }
        }
        ToolCall::UpdateTask {
            task,
            progress,
            effort,
            spec_links,
            spec_ids,
        } => work::update(
            &at,
            *task,
            progress,
            *effort,
            spec_links.as_deref(),
            spec_ids.as_deref(),
        ),
        ToolCall::Message {
            to,
            body,
            attachments,
            in_reply_to,
            question,
        } => talk::message(&at, *to, body, attachments, *in_reply_to, question),
        ToolCall::Wait {
            deadline,
            task,
            progress,
        } => talk::wait(&at, *deadline, *task, progress),
        ToolCall::Schedule { when, does } => talk::schedule(&at, *when, does),
        ToolCall::CancelJob { job } => talk::cancel(&at, *job),
        ToolCall::FormTeam { leads } => team::form(&at, leads),
        ToolCall::SetEffort { agent, range } => team::set_effort(&at, *agent, *range),
        ToolCall::SetBudget { lead, budget } => team::set_budget(&at, *lead, *budget),
        ToolCall::ReadSpec { spec } => team::read_spec(&at, *spec),
        ToolCall::ReadFile { file } => team::read_file(&at, *file),
        ToolCall::WriteSpec { spec, status, body } => team::write_spec(&at, *spec, *status, body),
        ToolCall::AddFile {
            name,
            media_type,
            size,
            hash,
        } => team::add_file(&at, name, media_type, *size, hash),
        ToolCall::SetPreview { url } => team::set_preview(&at, url),
        ToolCall::SetUpProject {
            name,
            intent,
            brief,
        } => setup::set_up(&at, name, intent, brief.as_deref()),
        ToolCall::InitializeProject {} => setup::initialize(&at),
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
        ToolCall::CreateWorker {
            role,
            charter,
            manager,
            effort,
            budget,
            max_concurrency,
        } => team::create_worker(
            &at,
            role,
            charter,
            *manager,
            *effort,
            *budget,
            *max_concurrency,
        ),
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
        ToolCall::ListSpecDocs {} => entities::list_spec_docs(&at),
        ToolCall::ReadSpecDoc { doc } => entities::read_spec_doc(&at, *doc),
        ToolCall::WriteSpecDoc {
            id,
            title,
            description,
            status,
        } => entities::write_spec_doc(&at, *id, title, description, *status),
        ToolCall::DeleteSpecDoc { doc } => entities::delete_spec_doc(&at, *doc),
        ToolCall::UpsertSpec {
            id,
            doc,
            code,
            title,
            body,
            category,
            subcategory,
            order,
            status,
        } => entities::upsert_spec(
            &at,
            *id,
            *doc,
            code.as_deref(),
            title,
            body,
            category,
            subcategory.as_deref(),
            *order,
            *status,
        ),
        ToolCall::DeleteSpec { spec } => entities::delete_spec(&at, *spec),
        ToolCall::ReorderSpecs { doc, order } => entities::reorder_specs(&at, *doc, order),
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
        ToolCall::Remember {
            note,
            body,
            sources,
        } => memory::remember(&at, note, body, sources),
        ToolCall::ScratchWrite { text, ttl_hours } => memory::scratch_write(&at, text, *ttl_hours),
        ToolCall::ScratchUpdate {
            entry,
            text,
            ttl_hours,
        } => memory::scratch_update(&at, *entry, text.as_deref(), *ttl_hours),
        ToolCall::ScratchPrune { entries, agent } => memory::scratch_prune(&at, entries, *agent),
        ToolCall::Promote {
            agent,
            entry,
            note,
            prune,
        } => memory::promote(&at, *agent, *entry, note, *prune),
        ToolCall::ReadNote { note } => memory::read_note(&at, note),
        ToolCall::SearchNotes { query } => memory::search_notes(&at, query),
        ToolCall::SearchLog { query, limit } => memory::search_log(&at, query, *limit),
        ToolCall::ReadTranscript { before, limit } => Ok(memory::read_transcript(*before, *limit)),
        ToolCall::LoadSkill { skill } => memory::load_skill(&at, skill),
        ToolCall::ReadMemories { agent } => memory::read_memories(&at, *agent),
        ToolCall::ReadLog { from, to } => reflect::read_log(&at, *from, *to),
        ToolCall::ProposeChange(proposal) => reflect::propose(&at, proposal),
    }
}

/// Everything a handler reads.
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

    pub fn driver_tier(&self) -> Option<x100_core::harness::Tier> {
        let driver = &self.state.driver(self.ctx.driver?)?.driver;
        self.ctx.daemon?.model_tier(driver.harness, &driver.model)
    }

    pub fn is_ceo(&self) -> bool {
        self.project.team.ceo() == self.me.id
    }

    /// The task the calling driver was started for, whose worktree it works in: none for the
    /// chief's.
    pub fn driver_task(&self) -> Option<TaskId> {
        self.state.driver(self.ctx.driver?)?.driver.task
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
    pub fn is_manager(&self) -> bool {
        self.project.team.is_manager(self.me.id)
    }

    /// The agent, if it is on the team and not retired.
    pub fn live_agent(&self, agent: AgentId) -> Result<&AgentRecord, Refusal> {
        match self.state.agent(agent) {
            Some(a) if a.state != AgentState::Retired => Ok(a),
            Some(_) => Err(format!("{agent} is retired")),
            None => Err(format!("{agent} is not on the team")),
        }
    }

    /// The look of an agent the caller adds now, given the outlines of those it adds with it.
    pub fn child_look(&self, also_added: &[Outline]) -> Appearance {
        let mut siblings: Vec<Outline> = self
            .state
            .children(self.id())
            .into_iter()
            .filter_map(|c| Some(self.state.agent(c)?.appearance.outline))
            .collect();
        siblings.extend_from_slice(also_added);
        Appearance::child(self.me.appearance, &siblings, self.ctx.dice.roll())
    }

    pub fn is_my_child(&self, agent: AgentId) -> bool {
        self.project.team.parent(agent) == Some(self.id())
    }

    pub fn files_exist(&self, files: &[FileId]) -> Result<(), Refusal> {
        match files.iter().find(|f| self.state.file(**f).is_none()) {
            Some(f) => Err(format!("there is no file {f}")),
            None => Ok(()),
        }
    }

    /// A task the caller holds: assigned to it, and Pending, In progress, or In review with
    /// changes requested.
    pub fn held_task(&self, task: TaskId) -> Result<x100_core::task::Assignment, Refusal> {
        let rec = self
            .state
            .task(task)
            .ok_or_else(|| format!("there is no task {task}"))?;
        // A Pending task is its assignee's to start: work it records on the task starts it.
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
                "task {task} is {} (failed), not in progress: call `start_task` to resume it, or \
                 `report` to submit a new report directly",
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

/// What a carried-out call tells the driver: the records it made, as JSON so a script can pick a
/// field out. `events` are the call's own events, and the merge's when it had one.
pub(crate) fn reply(call: &ToolCall, events: &[ProjectEvent]) -> String {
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
            let agent = events.iter().find_map(|e| match e {
                ProjectEvent::TaskOpened {
                    opening: x100_core::task::Opening::Delegated(a),
                    ..
                }
                | ProjectEvent::Task {
                    event: TaskEvent::Delegated(a),
                    ..
                } => Some(a.assignee),
                _ => None,
            });
            json!({ "task": task(), "agent": agent, "pending": true })
        }
        ToolCall::Review { task, .. } => json!({ "task": task }),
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
        ToolCall::RaiseTask { .. } => json!({ "task": task() }),
        ToolCall::CancelTask { .. } => {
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
        ToolCall::ReassignTask { task, to } => json!({ "task": task, "agent": to }),
        ToolCall::StartTask { task } => json!({ "task": task }),
        ToolCall::Comment { request_review, .. } => {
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
            m.insert("comment".into(), json!(comment));
            if !evidence.is_empty() {
                m.insert("evidence".into(), json!(evidence));
            }
            if *request_review {
                if let Some(t) = task() {
                    m.insert("task".into(), json!(t));
                }
                m.insert("review_requested".into(), json!(true));
            }
            Value::Object(m)
        }
        ToolCall::UpdateTask { task, .. } => json!({ "task": task }),
        ToolCall::SetTaskSize { task, size, .. } => json!({ "task": task, "size": size.get() }),
        ToolCall::Message { .. } => json!({
            "message": events.iter().find_map(|e| match e {
                ProjectEvent::MessageSent(m) => Some(m.id),
                _ => None,
            })
        }),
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
        ToolCall::FormTeam { .. } => {
            let leads: serde_json::Map<_, _> = events
                .iter()
                .filter_map(|e| match e {
                    ProjectEvent::AgentAdded(a) => Some((a.role.clone(), json!(a.id))),
                    _ => None,
                })
                .collect();
            Value::Object(leads)
        }
        ToolCall::ProposeChange(x100_core::tool::Proposal::Team { .. }) => {
            let mut out = serde_json::Map::new();
            for e in events {
                if let ProjectEvent::TeamChanged(c) = e {
                    out.insert("changed".into(), json!(true));
                    for step in &c.steps {
                        if let x100_core::team::TeamStep::Join(a) = step {
                            out.insert(a.role.clone(), json!(a.id));
                        }
                    }
                }
            }
            Value::Object(out)
        }
        ToolCall::SetEffort { agent, .. } => json!({ "agent": agent }),
        ToolCall::SetBudget { lead, .. } => json!({ "agent": lead }),
        ToolCall::CreateWorker { .. } => {
            let added = events.iter().find_map(|e| match e {
                ProjectEvent::AgentAdded(a) => Some(json!({
                    "agent": a.id,
                    "role": a.role,
                    "manager": a.position.is_manager(),
                    "max_concurrency": a.max_concurrency,
                })),
                _ => None,
            });
            added.unwrap_or_else(|| json!({}))
        }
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
        ToolCall::WriteSpec { .. } => json!({
            "revision": events.iter().find_map(|e| match e {
                ProjectEvent::SpecWritten(s) => Some(s.revision),
                _ => None,
            })
        }),
        ToolCall::WriteSpecDoc { .. } => events
            .iter()
            .find_map(|e| match e {
                ProjectEvent::SpecDocumentWritten(d) => Some(json!({
                    "doc": d.id,
                    "revision": d.revision,
                })),
                _ => None,
            })
            .unwrap_or_else(|| json!({})),
        ToolCall::DeleteSpecDoc { doc } => json!({ "doc": doc, "deleted": true }),
        ToolCall::UpsertSpec { .. } => events
            .iter()
            .find_map(|e| match e {
                ProjectEvent::SpecificationWritten(s) => Some(json!({
                    "spec": s.id,
                    "doc": s.doc,
                    "revision": s.revision,
                })),
                _ => None,
            })
            .unwrap_or_else(|| json!({})),
        ToolCall::DeleteSpec { spec } => json!({ "spec": spec, "deleted": true }),
        ToolCall::ReorderSpecs { doc, order } => json!({ "doc": doc, "count": order.len() }),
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
        ToolCall::Remember { .. } => events
            .iter()
            .find_map(|e| match e {
                ProjectEvent::MemoryWritten { note, commit, .. } => {
                    Some(json!({ "note": note, "commit": commit.0 }))
                }
                _ => None,
            })
            .unwrap_or_else(|| json!({})),
        ToolCall::StartProcess { name, .. } => json!({ "process": name, "running": true }),
        ToolCall::StopProcess { name } => json!({ "process": name, "running": false }),
        ToolCall::InitializeProject {} => {
            if events
                .iter()
                .any(|e| matches!(e, ProjectEvent::ProjectInitialized))
            {
                json!({ "initialized": true })
            } else {
                json!({ "initialized": true, "message": "The project is already initialized." })
            }
        }
        ToolCall::SetUpProject { .. } => {
            let mut out = json!({ "name": events.iter().find_map(|e| match e {
                ProjectEvent::SetUp(i) | ProjectEvent::Renamed(i) => Some(&i.name),
                _ => None,
            }) });
            if let Some(task) = task() {
                out["task"] = json!(task);
            }
            out
        }
        _ => json!({}),
    };
    if let (Some(extra), Value::Object(m)) = (merge(), &mut out)
        && let Value::Object(e) = extra
    {
        m.extend(e);
    }
    if let Some(warning) = spec_curation::warning(call) {
        out["warnings"] = json!([warning]);
    }
    out.to_string()
}

/// Who a party is, for text an agent reads.
pub(crate) fn who(state: &ProjectState, party: Party) -> String {
    match party {
        Party::Builder => "the builder".into(),
        Party::Agent(a) => state
            .agent(a)
            .map_or_else(|| a.to_string(), |r| format!("{} ({a})", r.role)),
    }
}

#[cfg(test)]
mod tests;
