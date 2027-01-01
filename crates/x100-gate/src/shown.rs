use x100_core::action::{ActionKind, Classification, ClassifiedBy, Request, Risk};
use x100_core::fold::{ActionRecord, ProjectState};
use x100_core::id::{ActionId, AgentId, TaskId};
use x100_core::job::Schedule;
use x100_core::tool::{JobRequest, Proposal, Recipient, TaskOp, ToolCall};

use crate::command::shorten;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub action: ActionId,
    pub what: String,
    pub kind: ActionKind,
    pub risk: Risk,
    pub why: String,
    pub judged_by: ClassifiedBy,
    pub who: Who,
    pub task: Option<TaskLine>,
    pub always_held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Who {
    pub agent: AgentId,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskLine {
    pub id: TaskId,
    pub title: String,
}

impl Shown {
    pub fn of(state: &ProjectState, record: &ActionRecord) -> Option<Shown> {
        let Classification {
            kind,
            risk,
            by,
            why,
        } = record.classification.clone()?;
        let action = &record.action;
        let task = match &action.request {
            Request::Merge { task, .. } => task.and_then(|t| state.task(t)),
            Request::EnvironmentHttp(op) => state.task(op.task),
            Request::Remote(op) => state.task(op.task),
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
                name: state.agent(action.agent).map(|a| a.name.clone()),
            },
            task: task.map(|t| TaskLine {
                id: t.task.id,
                title: t.task.title.clone(),
            }),
            always_held: crate::gate::always_held(kind)
                || matches!(&action.request,
                Request::EnvironmentHttp(op) if !op.read && op.purpose == Some(x100_core::environment::EnvironmentPurpose::Production))
                || matches!(&action.request, Request::Remote(op) if crate::remote::always_held(op)),
        })
    }
}

fn agent(state: &ProjectState, id: AgentId) -> String {
    state
        .agent(id)
        .map_or_else(|| id.to_string(), |a| a.name.clone())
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
        Request::EnvironmentHttp(op) => op.approval_view().map_or_else(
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
        Request::Remote(op) => format!(
            "Run on {} ({:?}), starting in {}:\n{}",
            op.machine_name,
            op.purpose,
            op.place(),
            op.command
        ),
        Request::Command { command, .. } => {
            format!("Run the command `{}`", shorten(command, 300))
        }
        Request::Egress {
            host,
            method,
            path,
            private,
            ..
        } => format!(
            "Send {}{}",
            x100_core::action::egress_phrase(method, &shorten(host, 200), &shorten(path, 200)),
            x100_core::action::leads_to(host, private)
        ),
        Request::Merge { run, task: None } => format!("Merge the work of run {run} into main"),
        Request::Merge {
            task: Some(task), ..
        } => {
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

fn describe(state: &ProjectState, call: &ToolCall) -> String {
    use ToolCall as T;
    match call {
        T::Delegate { name, task, .. } => {
            let to = match name {
                Some(name) => format!("a new agent ({})", shorten(name, 60)),
                None => "a new agent".to_owned(),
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
        T::Land { title, summary, .. } => format!(
            "Land its own work, \"{}\": {}",
            shorten(title, 120),
            shorten(summary, 160)
        ),
        T::CannotSee { task, what } => format!(
            "Tell the builder it cannot see the work on {}: {}",
            title(state, *task),
            shorten(what, 160)
        ),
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
            let Recipient::Agent(a) = to;
            match state.agent(*a) {
                Some(to) => format!("Send {} a message: {}", to.name, shorten(body, 200)),
                None => format!("Send a message to {a}, an agent of another project:\n{body}"),
            }
        }
        T::Wait { task, .. } => format!("Waiting on inbox, in {}", title(state, *task)),
        T::Schedule { when, does } => {
            let job = match does {
                JobRequest::Wake { agent: a, .. } => format!("wake {}", agent(state, *a)),
                JobRequest::Delegate { title, .. } => {
                    format!("give a new agent the task \"{}\"", shorten(title, 80))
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
        T::Task(TaskOp::Raise { title, .. }) => {
            format!("Raise the task \"{}\"", shorten(title, 120))
        }
        T::Task(TaskOp::Search(filter)) => match &filter.query {
            Some(q) => format!("Search the tasks for \"{}\"", shorten(q, 120)),
            None => "Search the tasks".to_owned(),
        },
        T::Task(TaskOp::Read { task }) => format!("Read the task {}", shorten(task, 120)),
        T::ReadMergeRequest { task, file, .. } => match file {
            Some(f) => format!(
                "Read {} in the merge request of {}",
                shorten(f, 120),
                title(state, *task)
            ),
            None => format!("Read the merge request of {}", title(state, *task)),
        },
        T::Task(TaskOp::Cancel { task, reason }) => {
            format!("Cancel {}: {}", title(state, *task), shorten(reason, 120))
        }
        T::Ask { text, .. } => format!("Ask the builder: {}", shorten(text, 200)),
        T::StartThread { title, body } => {
            format!(
                "Start a new chat thread \"{title}\"\n{}",
                shorten(body, 200)
            )
        }
        T::Comment { on, text, .. } => {
            let on = match on {
                x100_core::comment::Target::Task(t) => title(state, *t),
                x100_core::comment::Target::File(f) => format!("the file {f}"),
            };
            format!("Comment on {on}: {}", shorten(text, 200))
        }
        T::Task(TaskOp::Update { task, .. }) => {
            format!("Update the progress of {}", title(state, *task))
        }
        T::Task(TaskOp::Size { task, size, why }) => format!(
            "Set the size of {} to {}: {}",
            title(state, *task),
            size.words(),
            shorten(why, 160)
        ),
        T::ReadFile { file } => match state.file(*file) {
            Some(f) => format!("Read the file {}", shorten(&f.file.name, 120)),
            None => format!("Read the file {file}"),
        },
        T::AddFile { name, .. } => format!("Add the file {}", shorten(name, 120)),
        T::SetPreview { url } => format!("Point the preview at {}", shorten(url, 200)),
        T::LoadSkill { name } => format!("Load the skill {}", name.0),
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
        T::SearchLog { query, .. } => {
            format!("Search the project's log for \"{}\"", shorten(query, 120))
        }
        T::Thread { .. } => "Read thread evidence".to_owned(),
        T::ReadLog { .. } => "Read the project's log".to_owned(),
        T::ProposeChange(Proposal::Skill { .. }) => "Propose a skill change".into(),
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
        T::ListCodebases {} => "List the project's codebases".to_owned(),
        T::AddCodebase { name, path, .. } => format!(
            "Add codebase \"{}\" at {}",
            shorten(name, 80),
            shorten(path, 160)
        ),
        T::ListEnvironments {} => "List the project's environments".to_owned(),
        T::OtherAgents {} => "List the agents of other projects".into(),
        T::Environments {} => "List environments authorized for this run".into(),
        T::EnvHttp(_) => "Send an environment HTTP request".into(),
        T::RemoteRun(input) => format!("Run a command on {}", shorten(&input.environment, 60)),
        T::RemoteStatus { .. } => "Look at its commands on other machines".into(),
        T::RemoteStop { .. } => "Stop its command on another machine".into(),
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
