//! What a held action shows the builder, as data for the interface to render.
//!
//! Built from the folded state and the action's record, which the app already has, so the gate
//! stores nothing for it and a client can build the same card the daemon would.

use x100_core::action::{ActionKind, Classification, ClassifiedBy, Request, Risk};
use x100_core::fold::{ActionRecord, ProjectState};
use x100_core::id::{ActionId, AgentId, TaskId};
use x100_core::job::Schedule;
use x100_core::money::Money;
use x100_core::tool::{Delegatee, JobRequest, Proposal, Recipient, ToolCall};

use crate::command::shorten;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub action: ActionId,
    /// What it is, in plain words.
    pub what: String,
    pub kind: ActionKind,
    pub risk: Risk,
    /// Why it was flagged: the rule and what matched it, or what the classifier said.
    pub why: String,
    /// Whether a rule or the classifier decided.
    pub judged_by: ClassifiedBy,
    pub who: Who,
    /// The task the agent was working on (for a merge, the task being merged).
    pub task: Option<TaskLine>,
    /// Set for a change to the team and a request for a path, held whatever the level.
    pub always_held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Who {
    pub agent: AgentId,
    pub role: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskLine {
    pub id: TaskId,
    pub title: String,
}

impl Shown {
    /// `None` until the action has been classified.
    pub fn of(state: &ProjectState, record: &ActionRecord) -> Option<Shown> {
        let Classification {
            kind,
            risk,
            by,
            why,
        } = record.classification.clone()?;
        let action = &record.action;
        let task = match &action.request {
            Request::Merge { task } => state.task(*task),
            Request::EnvironmentHttp(op) => state.task(op.task),
            _ => state.current_task(action.agent),
        };
        Some(Shown {
            action: action.id,
            what: what(state, &action.request),
            kind,
            risk,
            why,
            judged_by: by,
            who: Who {
                agent: action.agent,
                role: state.agent(action.agent).map(|a| a.role.clone()),
            },
            task: task.map(|t| TaskLine {
                id: t.task.id,
                title: t.task.title.clone(),
            }),
            always_held: crate::gate::always_held(kind)
                || matches!(&action.request,
                Request::EnvironmentHttp(op) if !op.read && op.purpose == Some(x100_core::environment::EnvironmentPurpose::Production)),
        })
    }
}

fn agent(state: &ProjectState, id: AgentId) -> String {
    state
        .agent(id)
        .map_or_else(|| id.to_string(), |a| a.role.clone())
}

fn dollars(money: Money) -> String {
    format!("${:.2}", money.micros() as f64 / 1_000_000.0)
}

fn minutes(every: std::time::Duration) -> String {
    let secs = every.as_secs();
    if secs >= 3600 && secs.is_multiple_of(3600) {
        format!("{} hour(s)", secs / 3600)
    } else {
        format!("{} minute(s)", secs.div_ceil(60).max(1))
    }
}

fn title(state: &ProjectState, task: TaskId) -> String {
    state
        .task(task)
        .map_or_else(|| task.to_string(), |t| format!("\"{}\"", t.task.title))
}

fn what(state: &ProjectState, request: &Request) -> String {
    match request {
        Request::Tool { call, .. } => describe(state, call),
        Request::EnvironmentHttp(op) => op.request.as_ref().map_or_else(
            || format!("Environment HTTP operation on {}", op.environment),
            |request| {
                format!(
                    "Send to {} ({:?})\n{}",
                    op.environment,
                    op.purpose,
                    serde_json::to_string_pretty(request).expect("the request view serializes")
                )
            },
        ),
        Request::Command { command, .. } => {
            format!("Run the command `{}`", shorten(command, 300))
        }
        Request::Egress {
            host, method, path, ..
        } => format!(
            "Send {}",
            x100_core::action::egress_phrase(method, &shorten(host, 200), &shorten(path, 200))
        ),
        Request::Merge { task } => {
            let t = title(state, *task);
            match state.task(*task).and_then(|t| t.state.assignment()) {
                Some(a) => match a.delegator {
                    x100_core::party::Party::Builder => {
                        format!("Merge the work on {t} into the main branch")
                    }
                    x100_core::party::Party::Agent(by) => format!(
                        "Merge {}'s work on {t} into {}'s branch",
                        agent(state, a.assignee),
                        agent(state, by)
                    ),
                },
                None => format!("Merge the work on {t}"),
            }
        }
    }
}

/// A tool call in plain words. No wildcard: a new tool needs a sentence here too.
fn describe(state: &ProjectState, call: &ToolCall) -> String {
    use ToolCall as T;
    match call {
        T::Delegate { to, task, .. } => {
            let to = match to {
                Delegatee::Child(a) => agent(state, *a),
                Delegatee::NewWorker { role, .. } => format!("a new worker ({role})"),
            };
            match task {
                x100_core::tool::Delegated::New { title, .. } => {
                    format!("Give the task \"{}\" to {to}", shorten(title, 120))
                }
                x100_core::tool::Delegated::Raised(t) => {
                    format!("Give the task {} to {to}", title(state, *t))
                }
                x100_core::tool::Delegated::Held(t) => {
                    format!("Hand the task {} on to {to}", title(state, *t))
                }
            }
        }
        T::Review { task, verdict } => match verdict {
            x100_core::task::Verdict::Accept => {
                format!("Accept the report on {}", title(state, *task))
            }
            x100_core::task::Verdict::SendBack { .. } => {
                format!("Send {} back for more work", title(state, *task))
            }
            x100_core::task::Verdict::Discard { reason } => {
                format!(
                    "Discard {} without merging: {}",
                    title(state, *task),
                    shorten(reason, 160)
                )
            }
        },
        T::Report { task, summary, .. } => {
            format!("Report {}: {}", title(state, *task), shorten(summary, 200))
        }
        T::Message { to, body, .. } => {
            let to = match to {
                Recipient::Builder => "the builder".to_owned(),
                Recipient::Agent(a) => agent(state, *a),
            };
            format!("Send {to} a message: {}", shorten(body, 200))
        }
        T::Wait { task, .. } => format!("Waiting on inbox, in {}", title(state, *task)),
        T::Schedule { when, does } => {
            let job = match does {
                JobRequest::Wake { agent: a, .. } => format!("wake {}", agent(state, *a)),
                JobRequest::Delegate { to, title, .. } => {
                    format!(
                        "give {} the task \"{}\"",
                        agent(state, *to),
                        shorten(title, 80)
                    )
                }
            };
            match when {
                Schedule::Once { .. } => format!("Schedule a job that will {job} once"),
                Schedule::Every { every, .. } => format!(
                    "Schedule a job that will {job} every {}",
                    minutes(every.get())
                ),
            }
        }
        T::CancelJob { .. } => "Cancel a scheduled job".to_owned(),
        T::RaiseTask { title, .. } => format!("Raise the task \"{}\"", shorten(title, 120)),
        T::SearchTasks { filter } => match &filter.query {
            Some(q) => format!("Search the tasks for \"{}\"", shorten(q, 120)),
            None => "Search the tasks".to_owned(),
        },
        T::ReadTask { task } => format!("Read the task {}", shorten(task, 120)),
        T::ReadMergeRequest { task, file, .. } => match file {
            Some(f) => format!(
                "Read {} in the merge request of {}",
                shorten(f, 120),
                title(state, *task)
            ),
            None => format!("Read the merge request of {}", title(state, *task)),
        },
        T::CancelTask { task, reason } => {
            format!("Cancel {}: {}", title(state, *task), shorten(reason, 120))
        }
        T::ReassignTask { task, to } => {
            let to = state
                .agent(*to)
                .map_or_else(|| to.to_string(), |a| a.role.clone());
            format!("Give {} to {to}", title(state, *task))
        }
        T::StartTask { task } => format!("Start {}", title(state, *task)),
        T::Comment { on, body, .. } => {
            let on = match on {
                x100_core::comment::Target::Task(t) => title(state, *t),
                x100_core::comment::Target::File(f) => format!("the file {f}"),
                x100_core::comment::Target::SpecItem { spec, item } => {
                    format!("{spec:?} item \"{item}\"")
                }
                x100_core::comment::Target::Spec(s) => state.spec_entity(*s).map_or_else(
                    || format!("specification {s}"),
                    |spec| format!("specification \"{}\"", shorten(&spec.spec.title, 120)),
                ),
            };
            format!("Comment on {on}: {}", shorten(body, 200))
        }
        T::UpdateTask { task, .. } => format!("Update the progress of {}", title(state, *task)),
        T::SetTaskSize { task, size, why } => format!(
            "Set the size of {} to {}: {}",
            title(state, *task),
            size.words(),
            shorten(why, 160)
        ),
        T::ReadSpec { spec } => format!("Read the {spec:?} document"),
        T::WriteSpec { spec, .. } => format!("Write the {spec:?} document"),
        T::ReadFile { file } => match state.file(*file) {
            Some(f) => format!("Read the file {}", shorten(&f.file.name, 120)),
            None => format!("Read the file {file}"),
        },
        T::AddFile { name, .. } => format!("Add the file {}", shorten(name, 120)),
        T::SetPreview { url } => format!("Point the preview at {}", shorten(url, 200)),
        T::LoadSkill { skill } => format!("Load the skill {}", skill.name.0),
        T::StartProcess {
            name,
            command,
            port,
        } => {
            let reach = match port {
                Some(port) => format!(", and open its port {port} to this machine only"),
                None => String::new(),
            };
            format!(
                "Start `{}` in its sandbox as {}{reach}",
                shorten(command, 300),
                name.0
            )
        }
        T::StopProcess { name } => format!("Stop the process {}", name.0),
        T::RecordEvidence { task, target, .. } => format!(
            "Record {} running at {} in a browser on this machine",
            title(state, *task),
            shorten(target.shown(), 200)
        ),
        T::Remember { note, .. } => format!("Save the memory note {}", note.0),
        T::ScratchWrite { text, .. } => {
            format!("Note in its scratchpad: \"{}\"", shorten(text, 120))
        }
        T::ScratchUpdate { entry, .. } => format!("Update scratchpad entry {entry}"),
        T::ScratchPrune { entries, agent: a } => {
            let whose = a.map_or_else(
                || "its own".to_owned(),
                |a| format!("{}'s", agent(state, a)),
            );
            format!("Prune {} entries of {whose} scratchpad", entries.len())
        }
        T::Promote {
            agent: a,
            entry,
            note,
            ..
        } => format!(
            "Promote scratchpad entry {entry} of {} into the memory note {}",
            agent(state, *a),
            note.0
        ),
        T::ReadNote { note } => format!("Read the memory note {}", note.0),
        T::SearchNotes { query } => format!("Search its notes for \"{}\"", shorten(query, 120)),
        T::SearchLog { query, .. } => {
            format!("Search the project's log for \"{}\"", shorten(query, 120))
        }
        T::Thread { .. } => "Read thread evidence".to_owned(),
        T::FormTeam { leads } => {
            let roles: Vec<&str> = leads.iter().map(|l| l.role.as_str()).collect();
            format!(
                "Form a team of {} lead(s): {}",
                leads.len(),
                roles.join(", ")
            )
        }
        T::SetEffort { agent: a, range } => format!(
            "Set {}'s effort range to {:?} through {:?}",
            agent(state, *a),
            range.min(),
            range.max()
        ),
        T::SetBudget { lead, budget } => {
            format!(
                "Set {}'s budget to {}",
                agent(state, *lead),
                dollars(*budget)
            )
        }
        T::ReadLog { .. } => "Read the project's log".to_owned(),
        T::ReadMemories { agent: a } => format!("Read {}'s memories", agent(state, *a)),
        T::ProposeChange(Proposal::Memory { .. }) => "Propose a skill or memory change".into(),
        T::ProposeChange(Proposal::Correction { agent: a, note, .. }) => format!(
            "Correct {}'s note {} against the log",
            agent(state, *a),
            shorten(&note.0, 80)
        ),
        T::ProposeChange(Proposal::Team {
            changes, telemetry, ..
        }) => format!(
            "Change the team: {}. Telemetry: {}",
            changes
                .iter()
                .map(|c| team_change(state, c))
                .collect::<Vec<_>>()
                .join("; "),
            shorten(telemetry, 600)
        ),
        T::SetUpProject { name, .. } => format!("Set up the project \"{}\"", shorten(name, 120)),
        T::InitializeProject {} => "Initialize the project".to_owned(),
        T::ListIntegrations {} => "List the connected integrations".to_owned(),
        T::LinkProject {
            homebox_project, ..
        } => format!(
            "Link the project to the Homebox project \"{}\"",
            shorten(homebox_project, 120)
        ),
        T::UpsertHomebox { environment } => match environment {
            Some(env) => format!("Upsert the project in Homebox ({env}) and read its URLs"),
            None => {
                "Upsert the project in Homebox and read its remote environments and URLs".to_owned()
            }
        },
        T::Deploy { environment } => deploy(state, environment.as_deref()),
        T::RequestAccess {
            path,
            access,
            reason,
            found,
        } => {
            let at = match found {
                Some(f) => f.words(),
                None => shorten(path, 300),
            };
            format!(
                "Show {at} {} in every sandbox of the project, because: \"{}\"",
                access.words(),
                shorten(reason, 300)
            )
        }
        T::CreateWorker {
            role,
            manager,
            max_concurrency,
            ..
        } => {
            let kind = if *manager { "manager worker" } else { "worker" };
            match max_concurrency.filter(|n| *n > 1) {
                Some(n) => format!("Create a {kind} ({role}, up to {n} concurrent tasks)"),
                None => format!("Create a {kind} ({role})"),
            }
        }
        T::ListSecrets {} => "List available placeholder secret references".to_owned(),
        T::UpdateProjectSettings {
            name,
            intent,
            preview,
            remote_repo,
        } => {
            let mut changed = Vec::new();
            if let Some(n) = name {
                changed.push(format!("name to \"{}\"", shorten(n, 80)));
            }
            if let Some(i) = intent {
                changed.push(format!("intent to \"{}\"", shorten(i, 120)));
            }
            if let Some(p) = preview {
                changed.push(format!("preview to {}", shorten(p, 120)));
            }
            if let Some(on) = remote_repo {
                changed.push(if *on {
                    "remote repository on (auto-pull and push)".to_owned()
                } else {
                    "remote repository off".to_owned()
                });
            }
            if changed.is_empty() {
                "Update project settings".to_owned()
            } else {
                format!("Update project settings: {}", changed.join(", "))
            }
        }
        T::ListSpecDocs {} => "List the project's specification documents".to_owned(),
        T::ReadSpecDoc { doc } => state.spec_doc(*doc).map_or_else(
            || format!("Read specification document {doc}"),
            |d| {
                format!(
                    "Read specification document \"{}\"",
                    shorten(&d.doc.title, 120)
                )
            },
        ),
        T::WriteSpecDoc { title, .. } => {
            format!("Write specification document \"{}\"", shorten(title, 120))
        }
        T::DeleteSpecDoc { doc } => state.spec_doc(*doc).map_or_else(
            || format!("Delete specification document {doc}"),
            |d| {
                format!(
                    "Delete specification document \"{}\"",
                    shorten(&d.doc.title, 120)
                )
            },
        ),
        T::UpsertSpec {
            title, category, ..
        } => format!(
            "Write specification \"{}\" in {}",
            shorten(title, 120),
            shorten(category, 80)
        ),
        T::DeleteSpec { spec } => state.spec_entity(*spec).map_or_else(
            || format!("Delete specification {spec}"),
            |s| format!("Delete specification \"{}\"", shorten(&s.spec.title, 120)),
        ),
        T::ReorderSpecs { doc, .. } => state.spec_doc(*doc).map_or_else(
            || format!("Reorder specifications in {doc}"),
            |d| {
                format!(
                    "Reorder specifications in \"{}\"",
                    shorten(&d.doc.title, 120)
                )
            },
        ),
        T::ListCodebases {} => "List the project's codebases".to_owned(),
        T::AddCodebase { name, path, .. } => format!(
            "Add codebase \"{}\" at {}",
            shorten(name, 80),
            shorten(path, 160)
        ),
        T::ListEnvironments {} => "List the project's environments".to_owned(),
        T::Environments {} => "List environments authorized for this run".into(),
        T::EnvHttp(_) => "Send an environment HTTP request".into(),
        T::UpsertEnvironment { name, .. } => {
            format!("Update environment \"{}\"", shorten(name, 100))
        }
        T::AddEvidence { task, summary, .. } => format!(
            "Attach evidence to {}: {}",
            title(state, *task),
            shorten(summary, 160)
        ),
        T::ClassifyBatch {
            question, items, ..
        } => format!(
            "Classify {} item(s) with the decision model: \"{}\"",
            items.len(),
            shorten(question, 120)
        ),
    }
}

/// One change to the team, in words.
fn team_change(state: &ProjectState, change: &x100_core::team::TeamChange) -> String {
    use x100_core::team::TeamChange as C;
    match change {
        C::AddLead(lead) => format!("add a lead, {}", shorten(&lead.role, 60)),
        C::Fold { lead, into } => {
            format!("fold {} into {}", agent(state, *lead), agent(state, *into))
        }
        C::Promote { worker, .. } => format!("make {} a lead", agent(state, *worker)),
        C::Retire { agent: a } => format!("retire {}", agent(state, *a)),
        C::Charter { agent: a, charter } => format!(
            "rewrite {}'s charter as \"{}\"",
            agent(state, *a),
            shorten(charter, 200)
        ),
    }
}

/// What a deploy will do, from where the project stands: published and linked, or not yet.
fn deploy(state: &ProjectState, environment: Option<&str>) -> String {
    let project = state.project();
    let link = project.and_then(|p| p.homebox.as_ref());
    let env = environment
        .or(link.map(|l| l.environment.as_str()))
        .unwrap_or(x100_core::integration::DEFAULT_ENVIRONMENT);
    match (link, project.and_then(|p| p.repository.as_ref())) {
        (Some(l), _) => format!(
            "Push the main branch to {} and deploy the Homebox project \"{}\" ({env}), which is public",
            l.repo_full_name, l.project_name
        ),
        (None, Some(repo)) => format!(
            "Push the main branch to {repo}, add it to Homebox and deploy it ({env}), which is public"
        ),
        (None, None) => format!(
            "Create a private repository on GitHub, push the main branch to it, add it to Homebox \
             and deploy it ({env}), which is public"
        ),
    }
}
