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
mod evidence;
mod integrate;
mod memory;
mod process;
mod reflect;
mod schema;
mod setup;
mod talk;
mod team;
mod work;

use serde_json::{Value, json};
use x100_core::agent::{AgentEvent, AgentState};
use x100_core::appearance::{Appearance, Outline};
use x100_core::dice::Dice;
use x100_core::event::ProjectEvent;
use x100_core::fold::{AgentRecord, Project, ProjectState};
use x100_core::id::{ActionId, AgentId, FileId, TaskId};
use x100_core::party::Party;
use x100_core::settings::DaemonSettings;
use x100_core::task::{TaskEvent, TaskState};
use x100_core::time::{Clock, Timestamp};
use x100_core::tool::ToolCall;

use crate::branches::Target;
use crate::ctx::Events;

pub(crate) use catalogue::{END_THE_TURN, ON_MAIN, SET_UP, Tool};
pub(crate) use evidence::RecordJob;
pub(crate) use memory::{MemoryPlan, QUERY_WORDS};
pub(crate) use process::ProcessPlan;
pub(crate) use reflect::{READ_LOG_MAX, TrialPlan};
pub(crate) use schema::schema;
pub(crate) use work::{merged, report_failed};

/// Who is calling, and what the call may assume about the world outside the log.
pub(crate) struct Ctx<'a> {
    pub agent: AgentId,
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
    /// For `report` and an accepting `review`: the files a chief or a lead changed itself, which
    /// stop both until it undoes them.
    pub own_changes: &'a [String],
    /// For `report`: the page files the caller's work changed against its delegator's branch.
    pub pages: &'a [String],
    /// For `request_access`: what the daemon finds at the path now, or why it cannot be granted.
    pub found: Option<&'a Result<x100_core::access::Found, String>>,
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
    /// A change to try in the lab, which also runs after the call returns; its verdict reaches the
    /// agent's inbox.
    pub trial: Option<TrialPlan>,
    /// A recording to make outside the project's lock, whose file is appended when it is done.
    pub record: Option<RecordJob>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeployJob {
    /// `None` for the linked one.
    pub environment: Option<String>,
}

/// Where a project being set up gets its code directory: `<root>/<slug>`, or with a number after
/// the slug if that is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewCodeDir {
    pub root: std::path::PathBuf,
    pub slug: String,
}

/// An accepted task's merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MergePlan {
    pub task: TaskId,
    /// The agent whose acceptance causes it: the delegator, or the CEO for the builder's task.
    pub by: AgentId,
    pub from: AgentId,
    pub into: Target,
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
                into: Target::Agent(delegator),
            },
            Party::Builder => MergePlan {
                task,
                by: a.assignee,
                from: a.assignee,
                into: Target::Main,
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
        return Err(format!("only the chief calls `{}`", tool.name()));
    }
    match call {
        ToolCall::Delegate {
            to,
            task,
            effort,
            priority,
        } => work::delegate(&at, to, task, *effort, *priority),
        ToolCall::Review { task, verdict } => work::review(&at, *task, verdict),
        ToolCall::Report {
            task,
            outcome,
            summary,
            no_evidence,
        } => work::report(&at, *task, outcome, summary, no_evidence.as_deref()),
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
        } => work::raise(&at, title, ask, part, attachments, *parent, serves.as_ref()),
        ToolCall::StartTask { task } => work::start(&at, *task),
        ToolCall::Comment {
            on,
            body,
            in_reply_to,
        } => crate::comments::post(
            state,
            ctx.clock,
            Party::Agent(ctx.agent),
            *on,
            body,
            *in_reply_to,
            None,
        )
        .map(|(_, events)| Plan {
            events,
            ..Plan::default()
        }),
        ToolCall::UpdateTask {
            task,
            progress,
            effort,
        } => work::update(&at, *task, progress, *effort),
        ToolCall::Message {
            to,
            body,
            attachments,
            in_reply_to,
        } => talk::message(&at, *to, body, attachments, *in_reply_to),
        ToolCall::Wait {
            on,
            deadline,
            task,
            progress,
        } => talk::wait(&at, *on, *deadline, *task, progress),
        ToolCall::Schedule { when, does } => talk::schedule(&at, *when, does),
        ToolCall::CancelJob { job } => talk::cancel(&at, *job),
        ToolCall::FormTeam { leads } => team::form(&at, leads),
        ToolCall::SetEffort { agent, range } => team::set_effort(&at, *agent, *range),
        ToolCall::SetBudget { lead, budget } => team::set_budget(&at, *lead, *budget),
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
        ToolCall::Deploy { environment } => integrate::deploy(&at, environment.clone()),
        ToolCall::RequestAccess { access, found, .. } => {
            access::request(&at, *access, found.as_ref())
        }
        ToolCall::Remember {
            note,
            body,
            sources,
        } => memory::remember(&at, note, body, sources),
        ToolCall::ReadNote { note } => memory::read_note(&at, note),
        ToolCall::SearchNotes { query } => memory::search_notes(&at, query),
        ToolCall::SearchLog { query, limit } => memory::search_log(&at, query, *limit),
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

    pub fn is_ceo(&self) -> bool {
        self.project.team.ceo() == self.me.id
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

    /// A task the caller holds: assigned to it and in progress.
    pub fn held_task(&self, task: TaskId) -> Result<x100_core::task::Assignment, Refusal> {
        let rec = self
            .state
            .task(task)
            .ok_or_else(|| format!("there is no task {task}"))?;
        match &rec.state {
            TaskState::InProgress(a) if a.assignee == self.id() => Ok(a.clone()),
            TaskState::InProgress(_) => Err(format!(
                "task {task} is not yours: only the agent it was delegated to can do that"
            )),
            other => Err(format!("task {task} is {}, not in progress", other.name())),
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
                event: TaskEvent::MergeFailed { conflict },
                ..
            } => Some(json!({ "merge_failed": conflict })),
            _ => None,
        })
    };
    let mut out = match call {
        ToolCall::Delegate { .. } => {
            let agent = events.iter().find_map(|e| match e {
                ProjectEvent::Agent {
                    agent,
                    event: AgentEvent::Delivered { .. },
                } => Some(*agent),
                _ => None,
            });
            json!({ "task": task(), "agent": agent })
        }
        ToolCall::Review { task, .. } | ToolCall::Report { task, .. } => json!({ "task": task }),
        ToolCall::RaiseTask { .. } => json!({ "task": task() }),
        ToolCall::StartTask { task } => json!({ "task": task }),
        ToolCall::Comment { .. } => json!({
            "comment": events.iter().find_map(|e| match e {
                ProjectEvent::Commented(c) => Some(c.id),
                _ => None,
            })
        }),
        ToolCall::UpdateTask { task, .. } => json!({ "task": task }),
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
            Some(w) => json!({ "wait": w.id, "deadline": w.deadline.as_millis() }),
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
        ToolCall::WriteSpec { .. } => json!({
            "revision": events.iter().find_map(|e| match e {
                ProjectEvent::SpecWritten(s) => Some(s.revision),
                _ => None,
            })
        }),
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
