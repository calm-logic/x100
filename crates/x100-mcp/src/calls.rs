//! Each tool's call: read the folded state through `view`, or make the one daemon request the app
//! makes for the same thing.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use x100_client::{Client, ClientError, review, words};
use x100_core::action::Decision;
use x100_core::comment::Target;
use x100_core::control::StopTarget;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::fold::{ChatItem, DaemonState, ProjectState};
use x100_core::harness::ModelName;
use x100_core::id::{
    ActionId, AgentId, CommentId, EvidenceId, FileId, MessageId, ProjectId, SpecDocId, TaskId,
};
use x100_core::message::{ChatPick, Route};
use x100_core::project::SettingChange;
use x100_core::task_search::{self, TaskFilter};
use x100_core::transcript::Pos;
use x100_proto::{
    ListThreads, PauseProject, ReadTranscript, ResumeProject, SearchThreads, SendChat, Snapshot,
    StartWorkAgain, StopWork,
};

use crate::confirm::{self, Confirmations};
use crate::tools::{Args, Tool};
use crate::view;

/// How long an acting call waits for the client to hold what it did, so the answer can say so.
const SETTLE: Duration = Duration::from_secs(10);
/// Text longer than this comes back cut, with the whole saved to a file.
const INLINE: usize = 100_000;

fn failed(e: ClientError) -> String {
    e.to_string()
}

pub async fn call(
    c: &Client,
    confirms: &Confirmations,
    tool: Tool,
    a: &Args,
) -> Result<String, String> {
    match tool {
        Tool::Projects => Ok(c.with_state(view::projects)),
        Tool::NewProject => new_project(c, a).await,
        Tool::DeleteProject => delete_project(c, a).await,
        Tool::Settings => read(c, a, |p, d| {
            view::settings(p, d).ok_or_else(|| "the project is not there yet".into())
        }),
        Tool::ChangeSetting => change_setting(c, confirms, a).await,
        Tool::Environments => {
            let project = project(c, a)?;
            let state = c
                .request(x100_proto::GetProject { project })
                .await
                .map_err(failed)?;
            let environments: Vec<_> = state.environments().collect();
            serde_json::to_string_pretty(&environments).map_err(|e| e.to_string())
        }
        Tool::SetEnvironmentHttp | Tool::RemoveEnvironmentHttp => {
            let project = project(c, a)?;
            let environment = parse(a.needed("environment"))?;
            let capability = (tool == Tool::SetEnvironmentHttp)
                .then(|| {
                    serde_json::from_value(a.object("capability")?)
                        .map_err(|_| "invalid HTTP capability configuration".to_owned())
                })
                .transpose()?;
            c.request(x100_proto::SetEnvironmentHttp {
                project,
                environment,
                expected_revision: None,
                capability,
            })
            .await
            .map_err(failed)?;
            Ok("Environment HTTP capability updated".into())
        }
        Tool::ReconcileEnvironmentHttp => {
            let project = project(c, a)?;
            let operation = parse(a.needed("operation"))?;
            c.request(x100_proto::ReconcileEnvironmentHttp { project, operation })
                .await
                .map_err(failed)?;
            Ok("Environment HTTP operation reconciled".into())
        }
        Tool::RunAfterMerge => run_after_merge(c, a).await,
        Tool::DaemonSettings => Ok(c.with_state(|s| view::daemon_settings(&s.daemon))),
        Tool::ChangeDaemonSetting => change_daemon_setting(c, confirms, a).await,
        Tool::ReleaseWindow => release_window(c, a).await,
        Tool::Send => send(c, a).await,
        Tool::Chat => {
            let after = a.number("after").map(Seq);
            read(c, a, |p, _| Ok(view::chat(p, after)))
        }
        Tool::Activity => activity(c, a).await,
        Tool::Thread => thread(c, a).await,
        Tool::Specs => read(c, a, |p, _| Ok(view::specs(p))),
        Tool::Spec => {
            let id = a.needed("id");
            read(c, a, |p, _| {
                let found = match id.parse::<SpecDocId>() {
                    Ok(doc) => view::spec_doc(p, doc),
                    Err(_) => view::thread(p, id.parse::<Target>()?),
                };
                found.ok_or_else(|| format!("no spec {id} in this project"))
            })
        }
        Tool::Comment => comment(c, a).await,
        Tool::Tasks => {
            let finished = a.flag("finished").unwrap_or(true);
            match task_filter(a)? {
                Some(filter) => read(c, a, |p, _| {
                    let found = task_search::search(p, &filter)?;
                    Ok(view::found_tasks(p, &found))
                }),
                None => read(c, a, |p, _| Ok(view::tasks(p, finished))),
            }
        }
        Tool::Task => task(c, a).await,
        Tool::CreateTask | Tool::UpdateTask => {
            let project = project(c, a)?;
            let mut args = a.edit_fields();
            let mut items = if let Some(batch) = args.remove("items") {
                if !args.is_empty() {
                    return Err("use either items or the fields of one task".into());
                }
                serde_json::from_value::<Vec<Value>>(batch).map_err(|e| e.to_string())?
            } else {
                vec![Value::Object(args)]
            };
            if tool == Tool::CreateTask {
                for item in &mut items {
                    if let Some(obj) = item.as_object_mut()
                        && obj.get("request_id").is_none_or(Value::is_null)
                    {
                        let mut bytes = [0; 16];
                        getrandom::fill(&mut bytes)
                            .map_err(|e| format!("could not create a request id: {e}"))?;
                        obj.insert(
                            "request_id".into(),
                            Value::String(format!("{:032x}", u128::from_be_bytes(bytes))),
                        );
                    }
                }
            }
            let result = if tool == Tool::CreateTask {
                c.request(x100_proto::CreateTasks { project, items }).await
            } else {
                c.request(x100_proto::UpdateTasks { project, items }).await
            }
            .map_err(failed)?;
            c.wait_for(SETTLE, |snapshot| {
                let state = snapshot.projects.get(&project)?;
                result
                    .iter()
                    .all(|row| match row {
                        x100_proto::TaskEditResult::Applied(task) => state
                            .task(task.task)
                            .is_some_and(|t| t.revision >= task.revision),
                        x100_proto::TaskEditResult::Refused { .. } => true,
                    })
                    .then_some(())
            })
            .await
            .map_err(failed)?;
            serde_json::to_string_pretty(&result).map_err(|e| e.to_string())
        }
        Tool::CreateSpecDocument => {
            let project = project(c, a)?;
            let doc = c
                .request(x100_proto::CreateSpecDocument {
                    project,
                    title: a.needed("title").into(),
                    description: a.text("description").unwrap_or_default().into(),
                })
                .await
                .map_err(failed)?;
            c.wait_for(SETTLE, |snapshot| {
                snapshot
                    .projects
                    .get(&project)?
                    .spec_doc(doc.id)
                    .map(|_| ())
            })
            .await
            .map_err(failed)?;
            Ok(format!("{} revision {}", doc.id, doc.revision))
        }
        Tool::CreateSpec | Tool::UpdateSpec => {
            let project = project(c, a)?;
            let data = Value::Object(a.given(&[
                "spec",
                "document",
                "section",
                "title",
                "text",
                "status",
                "if_revision",
            ]));
            let result = if tool == Tool::CreateSpec {
                c.request(x100_proto::CreateSpecification {
                    project,
                    item: serde_json::from_value(data).map_err(|e| e.to_string())?,
                })
                .await
            } else {
                c.request(x100_proto::UpdateSpecification {
                    project,
                    item: serde_json::from_value(data).map_err(|e| e.to_string())?,
                })
                .await
            }
            .map_err(failed)?;
            c.wait_for(SETTLE, |snapshot| {
                let current = snapshot.projects.get(&project)?.spec_entity(result.id)?;
                (current.spec.revision >= result.revision).then_some(())
            })
            .await
            .map_err(failed)?;
            Ok(format!("{} revision {}", result.id, result.revision))
        }
        Tool::SetTaskSize => set_task_size(c, a).await,
        Tool::ReviewReport => review_report(c, a).await,
        Tool::TaskThroughput => task_throughput(c, a).await,
        Tool::MergeDiff => {
            let id = project(c, a)?;
            let task = read(c, a, |p, _| task_id(p, a.needed("task")))?;
            let page = usize::try_from(a.number("page").unwrap_or(0)).unwrap_or(usize::MAX);
            let diff = c.merge_diff(id, task, page).await.map_err(failed)?;
            read(c, a, |p, _| Ok(view::diff(p, &diff)))
        }
        Tool::ReviewMerge => review_merge(c, a).await,
        Tool::Files => read(c, a, |p, _| {
            let task = a.text("task").map(|t| task_id(p, t)).transpose()?;
            Ok(view::files(p, task))
        }),
        Tool::ReadFile => read_file(c, a).await,
        Tool::Inbox => Ok(c.with_state(view::inbox)),
        Tool::Decide => {
            let id = project(c, a)?;
            let action: ActionId = parse(a.needed("action"))?;
            let approve = a.flag("approve").unwrap_or(false);
            let what = read(c, a, |p, d| {
                let held = p
                    .action(action)
                    .ok_or_else(|| format!("no action {action}"))?;
                let files = Default::default();
                let names = x100_client::wording::Names {
                    project: p,
                    daemon: d,
                    files: &files,
                };
                Ok(format!(
                    "{} wants to {}",
                    p.agent(held.action.agent)
                        .map_or("An agent", |r| r.role.as_str()),
                    if matches!(
                        held.action.request,
                        x100_core::action::Request::EnvironmentHttp(_)
                    ) {
                        format!(
                            "{}\n{}",
                            x100_client::wording::request(&names, &held.action.request),
                            x100_client::wording::request_details(&names, &held.action.request)
                                .join("\n")
                        )
                    } else {
                        x100_client::wording::request(&names, &held.action.request)
                    }
                ))
            })?;
            let decision = if approve {
                Decision::Approved
            } else {
                Decision::Denied
            };
            c.decide_action(id, action, decision)
                .await
                .map_err(failed)?;
            Ok(format!(
                "{} {action}: {what}.",
                if approve { "Approved" } else { "Denied" }
            ))
        }
        Tool::Team => read(c, a, |p, d| Ok(view::team(p, d))),
        Tool::Skills => skills(c, a).await,
        Tool::ReadSkill => read_skill(c, a).await,
        Tool::WriteSkill => write_skill(c, a).await,
        Tool::Log => log(c, a).await,
        Tool::TasksOverTime => {
            let project = project(c, a)?;
            let range = serde_json::from_value(json!(a.text("range").unwrap_or("7d")))
                .map_err(|e| e.to_string())?;
            let series = c
                .request(x100_proto::ReadTaskSeries {
                    project,
                    range,
                    bucket_ms: a.number("bucket_minutes").map(|m| m.saturating_mul(60_000)),
                    filter: TaskFilter::default(),
                })
                .await
                .map_err(failed)?;
            Ok(view::task_series(&series))
        }
        Tool::Pause => {
            let project = project(c, a)?;
            c.request(PauseProject { project }).await.map_err(failed)?;
            Ok(format!(
                "Paused {project}: no turn starts until it is resumed."
            ))
        }
        Tool::Resume => {
            let project = project(c, a)?;
            c.request(ResumeProject { project }).await.map_err(failed)?;
            Ok(format!("Resumed {project}."))
        }
        Tool::Stop => {
            let project = project(c, a)?;
            let target = read(c, a, |p, _| stop_target(p, a.needed("target")))?;
            c.request(StopWork { project, target })
                .await
                .map_err(failed)?;
            Ok(format!("Stopped {}.", target_words(target)))
        }
        Tool::StartAgain => {
            let project = project(c, a)?;
            let target = read(c, a, |p, _| stop_target(p, a.needed("target")))?;
            c.request(StartWorkAgain { project, target })
                .await
                .map_err(failed)?;
            Ok(format!("Started {} again.", target_words(target)))
        }
        Tool::Wait => wait(c, a).await,
    }
}

fn parse<T: std::str::FromStr>(text: &str) -> Result<T, String>
where
    T::Err: std::fmt::Display,
{
    text.trim().parse().map_err(|e| format!("{text}: {e}"))
}

/// The project a call is about: by id or name, or the only one there is.
fn pick(s: &Snapshot, given: Option<&str>) -> Result<ProjectId, String> {
    if let Some(given) = given.map(str::trim) {
        if let Ok(id) = given.parse::<ProjectId>() {
            return if s.projects.contains_key(&id) {
                Ok(id)
            } else {
                Err(format!("no project {id}; `projects` lists them"))
            };
        }
        let named: Vec<ProjectId> = s
            .projects
            .iter()
            .filter(|(_, p)| {
                p.project()
                    .map(|x| x.name())
                    .is_some_and(|n| n.eq_ignore_ascii_case(given))
            })
            .map(|(id, _)| *id)
            .collect();
        return match named.as_slice() {
            [one] => Ok(*one),
            [] => Err(format!("no project named {given}; `projects` lists them")),
            _ => Err(format!(
                "more than one project is named {given}: give its id"
            )),
        };
    }
    let mut ids = s.projects.keys();
    match (ids.next(), ids.next()) {
        (Some(only), None) => Ok(*only),
        (None, _) => Err("there is no project yet; start one with `new_project`".into()),
        _ => Err("there is more than one project: give `project`".into()),
    }
}

fn project(c: &Client, a: &Args) -> Result<ProjectId, String> {
    c.with_state(|s| pick(s, a.text("project")))
}

/// Reads the project the call is about.
fn read<T>(
    c: &Client,
    a: &Args,
    f: impl FnOnce(&ProjectState, &DaemonState) -> Result<T, String>,
) -> Result<T, String> {
    c.with_state(|s| {
        let id = pick(s, a.text("project"))?;
        let p = s.projects.get(&id).ok_or("the project is gone")?;
        f(p, &s.daemon)
    })
}

/// The filter the `tasks` arguments name, or `None` when none is given and the roadmap is listed.
/// The arguments are the shared filter's own fields, read by its own reader.
fn task_filter(a: &Args) -> Result<Option<TaskFilter>, String> {
    let mut given = a.given(&[
        "query",
        "status",
        "assignee",
        "parent",
        "under",
        "spec",
        "priority",
        "size",
        "level",
        "opened_after",
        "opened_before",
        "limit",
    ]);
    if given.is_empty() {
        return Ok(None);
    }
    // A size may come as text, "3", from clients that send every value as a string.
    if let Some(size) = given.get_mut("size") {
        let number = |v: &mut Value| {
            if let Some(n) = v.as_str().and_then(|s| s.trim().parse::<u64>().ok()) {
                *v = json!(n);
            }
        };
        match size {
            Value::Array(all) => all.iter_mut().for_each(number),
            one => number(one),
        }
    }
    serde_json::from_value(Value::Object(given))
        .map(Some)
        .map_err(|e| format!("not a task filter: {e}"))
}

/// A task by its id or its number, `T-004` or `4`, as the core's search reads them.
fn task_id(p: &ProjectState, given: &str) -> Result<TaskId, String> {
    task_search::find(p, given).map(|n| n.task.task.id)
}

fn stop_target(p: &ProjectState, given: &str) -> Result<StopTarget, String> {
    if let Ok(agent) = given.trim().parse::<AgentId>() {
        return Ok(StopTarget::Agent(agent));
    }
    task_id(p, given).map(StopTarget::Task)
}

fn target_words(t: StopTarget) -> String {
    match t {
        StopTarget::Task(t) => format!("task {t} with its branch"),
        StopTarget::Agent(a) => format!("agent {a} with its tasks"),
    }
}

async fn new_project(c: &Client, a: &Args) -> Result<String, String> {
    use x100_proto::{ProjectSource, RepositoryProvider};
    let field = |name| {
        a.text(name)
            .filter(|v| !v.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("Give a {name} for this source"))
    };
    let kind = a.needed("kind");
    let fields: &[&str] = match kind {
        "new" => &["name"],
        "local" => &["path"],
        "repository" => &["provider", "owner", "repo"],
        _ => return Err("Choose new, local or repository".into()),
    };
    for key in ["name", "path", "provider", "owner", "repo"] {
        if a.text(key).is_some() && !fields.contains(&key) {
            return Err(format!("{key} does not apply to a {kind} project"));
        }
    }
    let source = match a.needed("kind") {
        "new" => ProjectSource::New {
            name: field("name")?,
        },
        "local" => ProjectSource::Local {
            path: field("path")?,
        },
        "repository" => {
            let provider = match a.text("provider") {
                Some("github") => RepositoryProvider::GitHub,
                Some("gitlab") => RepositoryProvider::GitLab,
                _ => return Err("Choose github or gitlab".into()),
            };
            ProjectSource::Repository {
                provider,
                owner: field("owner")?,
                repo: field("repo")?,
            }
        }
        _ => return Err("Choose new, local or repository".into()),
    };
    let id = c.create_project(source).await.map_err(failed)?;
    c.wait_for(SETTLE, |s| s.projects.get(&id)?.project().map(|_| ()))
        .await
        .map_err(failed)?;
    let mut out = format!("Created project {id}. The project is ready.");
    if let Some(m) = a.text("message").filter(|m| !m.trim().is_empty()) {
        let sent = c.send_chat(id, m, vec![], None).await.map_err(failed)?;
        let seq = message_seq(c, id, sent).await;
        out.push_str(&format!(
            " Sent the first message, {sent}. Follow the project lead's answer with `wait` \
             project={id} after={seq} until=chat."
        ));
    }
    Ok(out)
}

async fn delete_project(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let name = c.with_state(|s| words::project_name(s.projects.get(&id)));
    let infra = a.flag("delete_remote_infra").unwrap_or(false);
    let repo = a.flag("delete_remote_repo").unwrap_or(false);
    c.delete_project(id, infra, repo).await.map_err(failed)?;
    let _ = c
        .wait_for(SETTLE, |s| (!s.projects.contains_key(&id)).then_some(()))
        .await;
    let kept = match (infra, repo) {
        (false, false) => "Its Homebox infrastructure and GitHub repository, if any, are kept.",
        (true, false) => "Its Homebox infrastructure was deleted; its GitHub repository is kept.",
        (false, true) => "Its GitHub repository was deleted; its Homebox infrastructure is kept.",
        (true, true) => "Its Homebox infrastructure and GitHub repository were deleted too.",
    };
    Ok(format!("Deleted {name} ({id}). {kept}"))
}

async fn change_setting(c: &Client, confirms: &Confirmations, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let value = a.object("change")?;
    let change: SettingChange = serde_json::from_value(value.clone())
        .map_err(|e| format!("{value} is not a setting change: {e}. `settings` shows the forms"))?;
    let before = c.with_state(|s| s.projects.get(&id).and_then(|p| p.project()).cloned());
    // A command that runs on the host, outside every sandbox, is set only by a second call with
    // the code the first gave: a new one, or any change to one.
    if let SettingChange::AfterMerge(Some(after)) = &change
        && after.on_host
        && before
            .as_ref()
            .and_then(|p| p.settings.after_merge.as_ref())
            != Some(after)
    {
        let asked = confirm::Change::Project(id, change.clone());
        let confirmed = a
            .text("confirm")
            .is_some_and(|code| confirms.take(code, &asked));
        if !confirmed {
            let code = confirms.ask(&asked)?;
            let given = if a.text("confirm").is_some() {
                "That code is not this change's, was used already or has expired, so nothing \
                 changed. "
            } else {
                "Not changed: a command on the host asks first. "
            };
            return Err(format!(
                "{given}{}\nTo set it, call change_setting again with the same project and change, \
                 and confirm=\"{code}\". The code works once, for this change only, for {} \
                 minutes.",
                x100_client::words::after_merge_on_host_question(after),
                confirm::LIFETIME.as_secs() / 60,
            ));
        }
    }
    c.change_setting(id, change).await.map_err(failed)?;
    let _ = c
        .wait_for(SETTLE, |s| {
            let now = s.projects.get(&id)?.project().cloned();
            (now != before).then_some(())
        })
        .await;
    let now = read(c, a, |p, d| Ok(view::settings(p, d).unwrap_or_default()))?;
    Ok(format!("Changed {value}.\n\n{now}"))
}

async fn run_after_merge(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let running = c
        .request(x100_proto::RunAfterMerge { project: id })
        .await
        .map_err(failed)?;
    Ok(format!(
        "Started the after-merge command on main at {}. `log` shows when it ends, and `inbox` \
         lists it if it does not pass.",
        running.commit.0
    ))
}

async fn release_window(c: &Client, a: &Args) -> Result<String, String> {
    use x100_core::capacity::Account;
    let account = match (a.text("login"), a.text("harness")) {
        (Some(login), None) => Account::Login(x100_core::harness::Login(login.trim().into())),
        (None, Some(harness)) => Account::Harness(parse(harness)?),
        _ => return Err("give either `login` or `harness`".into()),
    };
    let window = a.needed("window").trim().to_owned();
    let held = c
        .request(x100_proto::ReleaseWindow {
            account,
            window: window.clone(),
        })
        .await
        .map_err(failed)?;
    let until = held.resets_at.map_or_else(
        || "no reset".into(),
        |at| format!("until {}", words::moment(at)),
    );
    let said = held
        .limit
        .map_or_else(String::new, |l| format!(" It was held on the words: {l}"));
    Ok(format!(
        "Released the {window} window. It held {}% used, {until}.{said} Its harness's next \
         report gives its real reading.",
        held.used.value()
    ))
}

async fn change_daemon_setting(
    c: &Client,
    confirms: &Confirmations,
    a: &Args,
) -> Result<String, String> {
    use x100_client::daemon_settings::{Field, decision};
    let name = a.needed("name").trim();
    let reset = a.flag("reset").unwrap_or(false);
    let value = a.text("value");
    if reset == value.is_some() {
        return Err("give either `value` or `reset: true`".into());
    }
    if name == "decision_model" {
        let Some(value) = value else {
            return Err(format!(
                "a decision model has no default to put back. {}",
                decision::NEEDS_KEY
            ));
        };
        let (provider, on) = decision::parse(value)?;
        c.set_decision_model_enabled(provider, on)
            .await
            .map_err(|e| match e {
                ClientError::Rpc(r) if r.code == x100_proto::ErrorCode::NotFound => format!(
                    "{} is not connected. {}",
                    words::decision_provider(provider),
                    decision::NEEDS_KEY
                ),
                e => failed(e),
            })?;
        let _ = c
            .wait_for(SETTLE, |s| {
                decision::connected(s.daemon.settings())
                    .contains(&(provider, on))
                    .then_some(())
            })
            .await;
        let now = c.with_state(|s| decision::shown(s.daemon.settings()));
        return Ok(format!("Changed. {}: {now}", decision::LABEL));
    }
    let field = Field::ALL
        .into_iter()
        .find(|f| f.name() == name)
        .ok_or_else(|| {
            format!("there is no daemon setting `{name}`: `daemon_settings` lists them")
        })?;
    let change = match value {
        Some(v) => field.parse(v)?,
        None => field.reset().ok_or_else(|| {
            format!(
                "{} has no default a change can name: it is the daemon's own. Give a value instead.",
                field.label()
            )
        })?,
    };
    // A switch that asks first is turned on only by a second call, with the code the first gave.
    let turns_on = field.switched(true).as_ref() == Some(&change)
        && c.with_state(|s| field.is_on(s.daemon.settings())) != Some(true);
    if let (Some(ask), true) = (field.ask_before_on(), turns_on) {
        let asked = confirm::Change::Daemon(change.clone());
        let confirmed = a
            .text("confirm")
            .is_some_and(|code| confirms.take(code, &asked));
        if !confirmed {
            let code = confirms.ask(&asked)?;
            let given = if a.text("confirm").is_some() {
                "That code is not this change's, was used already or has expired, so nothing \
                 changed. "
            } else {
                "Not changed: this switch asks first. "
            };
            return Err(format!(
                "{given}{ask}\nTo turn it on, call change_daemon_setting again with name={} \
                 value=\"{}\" confirm=\"{code}\". The code works once, for this change only, \
                 for {} minutes.",
                field.name(),
                value.unwrap_or("on"),
                confirm::LIFETIME.as_secs() / 60,
            ));
        }
    }
    c.request(x100_proto::SetDaemonSetting {
        setting: change.clone(),
    })
    .await
    .map_err(failed)?;
    let _ = c
        .wait_for(SETTLE, |s| {
            (field.setting(s.daemon.settings()).as_ref() == Some(&change)).then_some(())
        })
        .await;
    let row = c.with_state(|s| {
        x100_client::daemon_settings::rows(s.daemon.settings())
            .into_iter()
            .find(|r| r.field == field)
    });
    let now = row.map(|r| view::daemon_setting(&r)).unwrap_or_default();
    Ok(format!("Changed.\n{now}"))
}

/// The sequence number of a message's line in the chat, once the client holds it.
async fn message_seq(c: &Client, project: ProjectId, message: MessageId) -> u64 {
    c.wait_for(SETTLE, |s| {
        s.projects
            .get(&project)?
            .chat()
            .iter()
            .find_map(|e| matches!(e.item, ChatItem::Message(m) if m == message).then_some(e.seq.0))
    })
    .await
    .unwrap_or(0)
}

async fn send(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let mut body = a.needed("message").to_owned();
    if a.number("choice").is_some() && !body.trim().is_empty() {
        return Err("send either choice or message".into());
    }
    if body.trim().is_empty() && a.number("choice").is_none() {
        return Err("the message is empty".into());
    }
    let in_reply_to = match a.text("in_reply_to") {
        Some(r) => Some(parse::<MessageId>(r)?),
        None if a.flag("new_thread").unwrap_or(false) => None,
        // As the app and the terminal do: the chief's oldest open question.
        None => read(c, a, |p, _| {
            Ok(x100_client::waiting::question_answered(p, None).map(|m| m.message.id))
        })?,
    };
    if let Some(card) = read(c, a, |p, _| {
        Ok(x100_client::questions::cards(p)
            .into_iter()
            .find(|q| Some(q.id) == in_reply_to))
    })? {
        body = card.answer(a.number("choice").map(|n| n as usize), &body)?;
    } else if a.number("choice").is_some() {
        return Err("choice requires an open question".into());
    }
    let mut attachments = Vec::new();
    for path in a.list("attach") {
        let path = PathBuf::from(path);
        let data = tokio::fs::read(&path)
            .await
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| format!("{} names no file", path.display()))?;
        let media = words::media_type(&name);
        let file = c.upload_file(id, name, media, data).await.map_err(failed)?;
        attachments.push(file.id);
    }
    let effort = a
        .text("effort")
        .map(|e| serde_json::from_value(Value::from(e)))
        .transpose()
        .map_err(|e| format!("effort: {e}"))?;
    // As the picker does: a model or an effort sets the project's pick, and `auto` clears it.
    // `fix_subagents` left out keeps what the project has; given alone, it changes only that.
    let fix = a.flag("fix_subagents");
    let kept = read(c, a, |p, _| {
        Ok(p.project().and_then(|p| p.chat_pick.clone()))
    })?;
    let pick = match (a.text("model"), effort) {
        (Some(m), _) if m.eq_ignore_ascii_case("auto") => {
            if fix == Some(true) {
                return Err("fix_subagents needs a model: Auto fixes nothing".into());
            }
            Some(ChatPick::default())
        }
        (None, None) => match fix {
            None => None,
            Some(fix) => match kept {
                Some(kept) if kept.model.is_some() => Some(ChatPick {
                    fix_subagents: fix,
                    ..kept
                }),
                _ if fix => {
                    return Err("fix_subagents needs a model: pick one with `model`".into());
                }
                kept => kept,
            },
        },
        (model, effort) => {
            if fix == Some(true) && model.is_none() {
                return Err("fix_subagents needs a model: pick one with `model`".into());
            }
            let fix_subagents =
                model.is_some() && fix.unwrap_or(kept.is_some_and(|k| k.fix_subagents));
            Some(ChatPick {
                model: model.map(|m| ModelName(m.to_owned())),
                effort,
                fix_subagents,
            })
        }
    };
    let sent = c
        .request(SendChat {
            project: id,
            body: body.to_owned(),
            attachments,
            in_reply_to,
            pick,
        })
        .await
        .map_err(failed)?;
    let seq = message_seq(c, id, sent.message).await;
    let mut out = format!("Sent {}", sent.message);
    if let Some(q) = in_reply_to {
        out.push_str(&format!(", answering {q}"));
    }
    out.push('.');
    for g in &sent.granted {
        out.push_str(&format!(
            " Gave the agents {} to read and write.",
            g.display()
        ));
    }
    out.push_str(&format!(
        " Follow the answer with `wait` project={id} after={seq} until=chat."
    ));
    Ok(out)
}

fn parse_skill_scope(raw: &str) -> Result<x100_core::skill::SkillScope, String> {
    match raw {
        "library" => Ok(x100_core::skill::SkillScope::Library),
        "project" => Ok(x100_core::skill::SkillScope::Project),
        other => Err(format!("scope must be library or project, not {other}")),
    }
}

fn origin_str(origin: x100_core::skill::SkillOrigin) -> &'static str {
    match origin {
        x100_core::skill::SkillOrigin::Project => "project",
        x100_core::skill::SkillOrigin::Library => "library",
        x100_core::skill::SkillOrigin::Shipped => "shipped",
    }
}

fn optional_project(
    c: &Client,
    a: &Args,
    scope: Option<x100_core::skill::SkillScope>,
) -> Result<Option<ProjectId>, String> {
    if a.text("project").is_some() || scope == Some(x100_core::skill::SkillScope::Project) {
        return Ok(Some(project(c, a)?));
    }
    Ok(project(c, a).ok())
}

async fn skills(c: &Client, a: &Args) -> Result<String, String> {
    let scope = a.text("scope").map(parse_skill_scope).transpose()?;
    let proj = optional_project(c, a, scope)?;
    let listed = c.list_skills(proj, scope).await.map_err(failed)?;
    if listed.skills.is_empty() {
        return Ok("No skills found.".into());
    }
    let mut lines = Vec::with_capacity(listed.skills.len());
    for s in listed.skills {
        let mut meta = vec![
            origin_str(s.origin).to_owned(),
            format!("v{}", s.version.0),
        ];
        if let Some(rev) = &s.revision {
            meta.push(format!("rev {}", rev.0));
        }
        if let Some(over) = s.shadows {
            meta.push(format!("shadows {}", origin_str(over)));
        }
        if s.shadowed {
            meta.push("shadowed".into());
        }
        if let Some(assets) = &s.assets_path {
            meta.push(format!("assets {assets}"));
        }
        lines.push(format!(
            "- {} ({}): {}",
            s.name.0,
            meta.join(", "),
            s.description
        ));
    }
    Ok(lines.join("\n"))
}

async fn read_skill(c: &Client, a: &Args) -> Result<String, String> {
    let name = x100_core::skill::SkillName(a.needed("name").to_owned());
    let scope = a.text("scope").map(parse_skill_scope).transpose()?;
    let proj = optional_project(c, a, scope)?;
    let skill = c.read_skill(proj, scope, name).await.map_err(failed)?;
    let mut meta = vec![
        origin_str(skill.origin).to_owned(),
        format!("version {}", skill.version.0),
    ];
    if let Some(rev) = &skill.revision {
        meta.push(format!("revision {}", rev.0));
    }
    if let Some(over) = skill.shadows {
        meta.push(format!("shadows {}", origin_str(over)));
    }
    if skill.shadowed {
        meta.push("shadowed".into());
    }
    if let Some(assets) = &skill.assets_path {
        meta.push(format!("assets {assets}"));
    }
    Ok(format!(
        "Skill {} ({})\n\n{}",
        skill.name.0,
        meta.join(", "),
        skill.body
    ))
}

async fn write_skill(c: &Client, a: &Args) -> Result<String, String> {
    let name = x100_core::skill::SkillName(a.needed("name").to_owned());
    let scope = parse_skill_scope(a.needed("scope"))?;
    let text = a.needed("text").to_owned();
    let base_revision = a
        .text("base_revision")
        .map(|r| x100_core::git::CommitId(r.to_owned()));
    let proj = if a.text("project").is_some() || scope == x100_core::skill::SkillScope::Project {
        Some(project(c, a)?)
    } else {
        None
    };
    let written = c
        .write_skill(proj, scope, name.clone(), text, base_revision)
        .await
        .map_err(failed)?;
    let scope_name = match scope {
        x100_core::skill::SkillScope::Library => "library",
        x100_core::skill::SkillScope::Project => "project",
    };
    Ok(format!(
        "Wrote skill {} ({scope_name}) version {} at commit {}.",
        name.0, written.version.0, written.commit.0
    ))
}

/// A task, then the threads that acted for it, each as `thread` takes it.
async fn task(c: &Client, a: &Args) -> Result<String, String> {
    let project = project(c, a)?;
    let (id, mut text) = read(c, a, |p, _| {
        let task = task_id(p, a.needed("task"))?;
        let text = view::task(p, task).ok_or_else(|| format!("no task {task}"))?;
        Ok((task, text))
    })?;
    let listed = c
        .request(ListThreads {
            project,
            agent: None,
            task: Some(id),
        })
        .await
        .map_err(failed)?;
    let role = |agent: AgentId| {
        read(c, a, |p, _| {
            Ok(p.agent(agent)
                .map_or_else(|| agent.to_string(), |r| r.role.clone()))
        })
        .unwrap_or_else(|_| agent.to_string())
    };
    text.push_str("\nThreads that acted for this task (read one with `thread`):\n");
    text.push_str(&x100_client::threads::list(&listed.threads, &role));
    Ok(text)
}

async fn thread(c: &Client, a: &Args) -> Result<String, String> {
    let project = project(c, a)?;
    let mut args = a.given(&[
        "query",
        "thread_kind",
        "kind",
        "thread",
        "agent",
        "role",
        "task",
        "task_state",
        "landed",
        "author",
        "since",
        "until",
        "around",
        "after",
        "before",
        "limit",
    ]);
    if args.contains_key("around") {
        args.insert("around".into(), a.object("around")?);
    }
    let filter =
        serde_json::from_value(serde_json::Value::Object(args)).map_err(|e| e.to_string())?;
    let result = c
        .request(SearchThreads { project, filter })
        .await
        .map_err(failed)?;
    serde_json::to_string(&result).map_err(|e| e.to_string())
}

async fn activity(c: &Client, a: &Args) -> Result<String, String> {
    let project = project(c, a)?;
    let agent = match a.text("agent") {
        Some(given) => parse::<AgentId>(given)?,
        None => read(c, a, |p, _| {
            p.project()
                .map(|x| x.ceo)
                .ok_or("the project lead is not there yet".into())
        })?,
    };
    let limit = a.number("limit").unwrap_or(60).clamp(1, 500) as usize;
    let page = |after: Option<Pos>, limit: u32| {
        c.request(ReadTranscript {
            project,
            agent,
            after,
            limit,
        })
    };
    let entries = match a.number("after") {
        Some(after) => {
            page(Some(Pos(after)), limit as u32)
                .await
                .map_err(failed)?
                .entries
        }
        // The latest entries: the transcript is read to its end, keeping the last ones.
        None => {
            let mut kept = std::collections::VecDeque::with_capacity(limit);
            let mut after = None;
            loop {
                let got = page(after, 500).await.map_err(failed)?.entries;
                let full = got.len() == 500;
                after = got.last().map(|e| e.position).or(after);
                for e in got {
                    if kept.len() == limit {
                        kept.pop_front();
                    }
                    kept.push_back(e);
                }
                if !full {
                    break;
                }
            }
            kept.into_iter().collect()
        }
    };
    let role = read(c, a, |p, _| {
        Ok(p.agent(agent)
            .map_or_else(|| agent.to_string(), |r| r.role.clone()))
    })?;
    let next = entries.last().map(|e| e.position.0);
    let mut out = format!("{role} ({agent}):\n{}", view::activity(&entries));
    if let Some(n) = next {
        out.push_str(&format!("Next: `activity` after={n}\n"));
    }
    Ok(out)
}

async fn comment(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let on = read(c, a, |p, _| {
        let given = a.needed("on").trim();
        match given.parse::<Target>() {
            Ok(t) => Ok(t),
            Err(why) => task_id(p, given).map(Target::Task).map_err(|_| why),
        }
    })?;
    let in_reply_to = a.text("in_reply_to").map(parse::<CommentId>).transpose()?;
    let reaches = read(c, a, |p, _| {
        Ok(x100_client::roadmap::Thread::read(p, on.clone())
            .map_or_else(|| "its owner".to_owned(), |t| t.reaches))
    })?;
    let body = a.needed("body");
    let Some(file) = a.text("file") else {
        let comment = c
            .comment(id, on.clone(), body, in_reply_to)
            .await
            .map_err(failed)?;
        return Ok(format!(
            "Commented {comment} on {on}; it reaches {reaches}, who answers in the thread. \
             Follow with `wait`, then read the thread again."
        ));
    };
    // A line of the merge, as the diff made ready now shows it.
    let Target::Task(task) = on else {
        return Err("`file` and `line` are for a task's merge".into());
    };
    let line = a
        .number("line")
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("a comment on a file of the merge needs `line`")?;
    let commit = c.merge_diff(id, task, 0).await.map_err(failed)?.commit;
    let at = x100_core::comment::LineRef {
        file: file.to_owned(),
        line,
        commit,
        removed: a.flag("removed").unwrap_or(false),
    };
    let comment = c
        .comment_on_line(id, task, at, body)
        .await
        .map_err(failed)?;
    Ok(format!(
        "Commented {comment} on {file}, line {line} of the merge of {task}; it reaches the agent \
         that wrote the line, and goes with the merge if you send it back."
    ))
}

async fn review_merge(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let (task, review) = read(c, a, |p, _| {
        let task = task_id(p, a.needed("task"))?;
        let r = review::Review::read(p, task)
            .ok_or_else(|| format!("{task} has no merge under way"))?;
        Ok((task, r))
    })?;
    match a.needed("verdict") {
        "approve" => {
            let action = review.held.ok_or_else(|| {
                format!("the merge is not held for your review: {}", review.status)
            })?;
            c.decide_action(id, action, Decision::Approved)
                .await
                .map_err(failed)?;
            Ok(format!("Approved the merge of {task}: it lands."))
        }
        "send_back" => {
            let note = a
                .text("note")
                .filter(|n| !n.trim().is_empty())
                .ok_or("say what to change in `note`")?;
            if !review.can_send_back {
                return Err(format!(
                    "the merge is not waiting for you: {}",
                    review.status
                ));
            }
            c.send_back(id, task, note).await.map_err(failed)?;
            Ok(format!(
                "Sent the merge of {task} back; it goes to its assignee with your line comments."
            ))
        }
        _ => {
            if !review.can_check_again {
                return Err(format!(
                    "its check is not waiting for you: {}",
                    review.status
                ));
            }
            c.check_again(id, task).await.map_err(failed)?;
            Ok(format!("The check on the merge of {task} runs again."))
        }
    }
}

async fn review_report(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let task = read(c, a, |p, _| task_id(p, a.needed("task")))?;
    let (verdict, done) = match a.needed("verdict") {
        "approve" => (
            x100_proto::ReportVerdict::Approve,
            format!("Approved {task}: what it holds lands, and it is Done."),
        ),
        "cancel" => (
            x100_proto::ReportVerdict::Cancel {
                reason: a.text("reason").unwrap_or_default().to_owned(),
            },
            format!("Cancelled {task}."),
        ),
        other => return Err(format!("`verdict` is approve or cancel, not {other}")),
    };
    c.review_report(id, task, verdict).await.map_err(failed)?;
    Ok(done)
}

async fn set_task_size(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let task = read(c, a, |p, _| task_id(p, a.needed("task")))?;
    let size = x100_core::size::Size::try_from(
        i64::try_from(a.number("size").ok_or("`set_task_size` needs `size`")?).unwrap_or(i64::MAX),
    )
    .map_err(|e| e.to_string())?;
    let why = a.needed("why");
    c.set_task_size(id, task, size, why).await.map_err(failed)?;
    Ok(format!("Set the size of {task} to {}.", size.words()))
}

/// The daemon's `tasks.throughput` answer, as a table, for the tasks the `tasks` filters pass.
async fn task_throughput(c: &Client, a: &Args) -> Result<String, String> {
    use x100_core::task_history::throughput::{Edge, Range, parse_time};
    let project = project(c, a)?;
    let range = Range {
        bucket: a.text("bucket").map(parse).transpose()?.unwrap_or_default(),
        from: a
            .text("from")
            .map(|t| parse_time(t, Edge::From))
            .transpose()?,
        to: a.text("to").map(|t| parse_time(t, Edge::To)).transpose()?,
    };
    let filter = task_filter(a)?.unwrap_or_default();
    let t = c
        .request(x100_proto::TaskThroughput {
            project,
            range,
            filter,
        })
        .await
        .map_err(failed)?;
    Ok(x100_client::throughput::table(&t))
}

fn is_text(media_type: &str, data: &[u8]) -> bool {
    let textual = media_type.starts_with("text/")
        || ["json", "xml", "yaml", "toml", "javascript", "x-sh"]
            .iter()
            .any(|t| media_type.contains(t));
    (textual || !data.contains(&0)) && std::str::from_utf8(data).is_ok()
}

/// Where a file read from the daemon is kept on this machine, under the system's temporary
/// folder: one folder per file, keeping its own name.
fn saved_at(file: FileId, name: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| if c == '/' || c == '\\' { '_' } else { c })
        .collect();
    std::env::temp_dir()
        .join("x100-mcp")
        .join(file.to_string())
        .join(safe)
}

async fn read_file(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let given = a.needed("id").trim();
    let (mut out, file) = match given.parse::<EvidenceId>() {
        Ok(evidence) => read(c, a, |p, _| {
            let e = p
                .evidence(evidence)
                .ok_or_else(|| format!("no evidence {evidence}"))?;
            let text = format!(
                "{} on {}: {}\n",
                e.item.id,
                view::task_code(p, e.item.task),
                e.item.summary
            );
            Ok((text, e.item.file))
        })?,
        Err(_) => (String::new(), Some(parse::<FileId>(given)?)),
    };
    let Some(file) = file else {
        out.push_str("It has no file.");
        return Ok(out);
    };
    let (rf, data) = c.read_file(id, file).await.map_err(failed)?;
    let about = format!(
        "{} ({}, {}, {})",
        rf.name,
        file,
        words::kind(&rf.media_type),
        words::size(rf.size)
    );
    let save = || async {
        let path = saved_at(file, &rf.name);
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        tokio::fs::write(&path, &data)
            .await
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok::<_, String>(path)
    };
    if is_text(&rf.media_type, &data) {
        let text = String::from_utf8_lossy(&data);
        match text.char_indices().nth(INLINE) {
            None => out.push_str(&format!("{about}:\n{text}")),
            Some((cut, _)) => {
                let path = save().await?;
                out.push_str(&format!(
                    "{about}, the first {INLINE} characters; the whole is at {}:\n{}",
                    path.display(),
                    &text[..cut]
                ));
            }
        }
    } else {
        let path = save().await?;
        out.push_str(&format!(
            "{about} is binary, saved at {}: open it with a file reader.",
            path.display()
        ));
    }
    Ok(out)
}

async fn log(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    if a.number("after").is_some_and(|after| {
        c.project(id)
            .and_then(|p| p.seq())
            .is_none_or(|n| after > n.0)
    }) {
        return Err("after is ahead of this project's current log cursor".into());
    }
    let events = match a.number("after") {
        Some(after) => c
            .read_events_after(id, Some(Seq(after)), 500)
            .await
            .map_err(failed)?,
        None => {
            let last = a.number("last").unwrap_or(50).clamp(1, 500) as u32;
            let mut e = c.read_events_before(id, None, last).await.map_err(failed)?;
            e.reverse();
            e
        }
    };
    let next = events.last().map(|e| e.seq.0);
    let raw = a.flag("raw").unwrap_or(false);
    let after = a
        .number("after")
        .map(Seq)
        .or_else(|| events.first().map(|e| Seq(e.seq.0.saturating_sub(1))));
    let prefix = log_prefix(c, id, next.map(Seq)).await?;
    let at_cursor = ProjectState::fold(&prefix).map_err(|e| e.to_string())?;
    let lines = read(c, a, |_, d| {
        Ok(view::log_lines(
            &prefix,
            &at_cursor,
            d,
            after,
            raw,
            a.flag("housekeeping").unwrap_or(false),
        ))
    })?;
    let mut out = if lines.is_empty() {
        "Nothing in the log there.\n".to_owned()
    } else {
        lines.join("\n") + "\n"
    };
    if let Some(n) = next {
        out.push_str(&format!("Next: `log` after={n}\n"));
    }
    Ok(out)
}

/// Reconstruct the same projection at any cursor, including groups begun on earlier pages.
async fn log_prefix(
    c: &Client,
    id: ProjectId,
    end: Option<Seq>,
) -> Result<Vec<x100_core::event::Envelope<ProjectEvent>>, String> {
    log_range(c, id, None, end).await
}

/// Read exactly the requested contiguous range. A missing or replaced prefix is an error,
/// rather than a successful partial projection with reset group counts.
async fn log_range(
    c: &Client,
    id: ProjectId,
    start: Option<Seq>,
    end: Option<Seq>,
) -> Result<Vec<x100_core::event::Envelope<ProjectEvent>>, String> {
    let mut events = Vec::new();
    let end = end.unwrap_or(Seq(0));
    let mut cursor = start.unwrap_or(Seq(0));
    while cursor < end {
        let page = c
            .read_events_after(id, Some(cursor), 500)
            .await
            .map_err(failed)?;
        let before = cursor;
        for event in page {
            if event.seq > end {
                break;
            }
            if event.seq.0 != cursor.0 + 1 {
                return Err(
                    "The log has a gap at this cursor; read log again without after.".into(),
                );
            }
            cursor = event.seq;
            events.push(event);
        }
        if before == cursor {
            return Err(
                "The log cursor is no longer readable; read log again without after.".into(),
            );
        }
    }
    Ok(events)
}

/// No turn running or starting, and nothing in any inbox waiting for one.
fn quiet(p: &ProjectState) -> bool {
    use x100_core::driver::DriverState;
    let busy = p.drivers().any(|d| {
        matches!(
            d.state,
            DriverState::Starting | DriverState::Running | DriverState::Compacting
        )
    });
    !busy && p.agents().all(|a| !a.inbox.has_waking_item())
}

fn waiting_keys(p: &ProjectState) -> BTreeSet<x100_core::fold::Key> {
    p.waiting().iter().map(|w| w.key()).collect()
}

async fn wait(c: &Client, a: &Args) -> Result<String, String> {
    let id = project(c, a)?;
    let secs = a.number("timeout_secs").unwrap_or(60).min(600);
    let until = a.text("until").unwrap_or("event");
    let invocation = c.state();
    let initial = invocation
        .projects
        .get(&id)
        .ok_or("The project is no longer held.")?;
    let now = initial.seq();
    let after = a.number("after").map(Seq).or(now);
    if after > now {
        return Err("after is ahead of this project's current log cursor".into());
    }
    let use_snapshot = after == now;
    let mut prior = if use_snapshot {
        Vec::new()
    } else {
        log_prefix(c, id, after).await?
    };
    let before = if use_snapshot {
        initial.clone()
    } else {
        ProjectState::fold(&prior).map_err(|e| e.to_string())?
    };
    let waited_before = waiting_keys(&before);
    let global_before = x100_client::waiting::Across::default()
        .update(&invocation.projects, &invocation.daemon)
        .iter()
        .filter(|i| i.project.is_none())
        .map(|i| i.waiting.key())
        .collect();
    let found = c
        .wait_for(Duration::from_secs(secs), |s| {
            let p = s.projects.get(&id)?;
            let moved = p.seq() > after;
            let done = match until {
                "chat" => p.chat().iter().any(|e| {
                    Some(e.seq) > after
                        && match e.item {
                            ChatItem::Message(m) => p
                                .message(m)
                                .is_some_and(|m| m.message.route != Route::BuilderToCeo),
                            ChatItem::Report { .. } => true,
                        }
                }),
                "inbox" => !waiting_keys(p).is_subset(&waited_before),
                "idle" => moved && quiet(p),
                _ => moved,
            };
            done.then_some(())
        })
        .await;
    let snapshot = c.state();
    let (seq, name, chat, chief) = {
        let s = &snapshot;
        let p = s.projects.get(&id);
        (
            p.and_then(|p| p.seq()),
            words::project_name(p),
            p.map(|p| view::chat_lines(p, after)).unwrap_or_default(),
            p.map(view::chief).unwrap_or_default(),
        )
    };
    let seq_words = seq.map_or_else(|| "0".to_owned(), |s| s.0.to_string());
    let mut out = match found {
        Ok(()) => format!(
            "New in {name} since #{}, now at #{seq_words}:\n",
            after.map_or(0, |s| s.0)
        ),
        Err(ClientError::Timeout) => {
            format!("Nothing new ({until}) in {secs}s in {name}; it is at #{seq_words}.\n")
        }
        Err(e) => return Err(failed(e)),
    };
    {
        if !chat.is_empty() {
            out.push_str(&format!("Chat:\n{}\n", chat.join("\n")));
        }
        let raw = a.flag("raw").unwrap_or(false);
        let delta = log_range(c, id, after, seq).await?;
        let events = if use_snapshot {
            delta
        } else {
            prior.extend(delta);
            prior
        };
        let waiting = view::new_inbox_lines(&snapshot, Some(id), Some(&before), &global_before);
        let at_cursor = if use_snapshot {
            snapshot
                .projects
                .get(&id)
                .ok_or("The project is no longer held.")?
                .clone()
        } else {
            ProjectState::fold(&events).map_err(|e| e.to_string())?
        };
        let lines = view::log_lines(&events, &at_cursor, &snapshot.daemon, after, raw, false);
        if raw {
            out.push_str("Raw log:\n");
            for line in &lines {
                out.push_str(line);
                out.push('\n');
            }
        } else {
            out.push_str(&format!(
                "Log: {} changed outcomes; read with `log` after={} (raw=true for audit).\n",
                lines.len(),
                after.map_or(0, |s| s.0)
            ));
        }
        if waiting.is_empty() {
            out.push_str("No new inbox items.\n");
        } else {
            out.push_str(&format!("New inbox items:\n{}\n", waiting.join("\n")));
        }
    }
    out.push_str(&chief);
    out.push_str(&format!(
        "\nNext: `wait` project={id} after={seq_words}{}",
        if until == "event" {
            String::new()
        } else {
            format!(" until={until}")
        }
    ));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use x100_core::effort::Effort;
    use x100_core::event::Envelope;
    use x100_core::party::{Actor, Party};
    use x100_core::task::{Assignment, Opening, Task, TaskEvent, Verdict};

    use super::*;
    use crate::tools::Tool;

    /// Fernleaf, with a task delegated to its researcher that nothing has reached, and the copy's
    /// report, waiting for review, discarded.
    fn project() -> (x100_core::testing::Fernleaf, ProjectState, TaskId) {
        let f = x100_core::testing::fernleaf();
        let mut p = ProjectState::fold(&f.log).unwrap();
        let mut seq = f.log.last().unwrap().seq.0;
        let at = f.log.last().unwrap().at;
        let mut apply = |p: &mut ProjectState, by, event| {
            seq += 1;
            p.apply(&Envelope {
                seq: Seq(seq),
                at,
                by,
                event,
            })
            .expect("the event folds");
        };
        let idle = TaskId::from_u128(77);
        apply(
            &mut p,
            Actor::Agent(f.ceo),
            ProjectEvent::TaskOpened {
                task: Task {
                    id: idle,
                    title: "Survey the shops".into(),
                    ask: "Look at three.".into(),
                    part: None,
                    raised_by: Party::Agent(f.ceo),
                    attachments: vec![],
                    parent: Some(f.brief),
                    serves: None,
                    also_serves: vec![],
                    spec_ids: vec![],
                    codebases: vec![],
                },
                opening: Opening::Delegated(Assignment::new(
                    Party::Agent(f.ceo),
                    f.research,
                    Effort::Low,
                )),
            },
        );
        let reviewer = match p
            .task(f.copy)
            .unwrap()
            .state
            .assignment()
            .unwrap()
            .delegator
        {
            Party::Agent(a) => Actor::Agent(a),
            Party::Builder => Actor::Builder,
        };
        apply(
            &mut p,
            reviewer,
            ProjectEvent::Task {
                task: f.copy,
                event: TaskEvent::Reviewed(Verdict::Discard {
                    reason: "Too long.".into(),
                }),
            },
        );
        (f, p, idle)
    }

    fn tasks(p: &ProjectState, args: Value) -> String {
        let spec = Tool::named("tasks").expect("the tool");
        let Value::Object(map) = args else {
            panic!("arguments are an object")
        };
        let args = Args::check(spec, map).expect("valid arguments");
        let filter = task_filter(&args).unwrap().expect("a filter");
        view::found_tasks(p, &task_search::search(p, &filter).unwrap())
    }

    /// The ids `tasks` lists for `args`, in order.
    fn listed(p: &ProjectState, args: Value) -> Vec<String> {
        tasks(p, args)
            .lines()
            .filter(|l| l.starts_with("T-"))
            .map(|l| l.split_whitespace().nth(1).unwrap().to_owned())
            .collect()
    }

    fn searched(p: &ProjectState, filter: TaskFilter) -> Vec<String> {
        task_search::search(p, &filter)
            .unwrap()
            .matches
            .iter()
            .map(|m| m.task.task.id.to_string())
            .collect()
    }

    /// The builder's `tasks` takes the Tasks view's fields, one value alone or a list, and free
    /// text over the description, and lists what the shared matcher passes.
    #[test]
    fn tasks_takes_the_view_s_fields_and_free_text() {
        use x100_core::task::Level;
        let (f, p, idle) = project();
        let stories = listed(&p, json!({ "level": "story" }));
        assert_eq!(
            stories,
            searched(
                &p,
                TaskFilter {
                    level: vec![Level::Story],
                    ..TaskFilter::default()
                }
            )
        );
        assert!(stories.contains(&idle.to_string()), "{stories:?}");
        let research = p.agent(f.research).unwrap().role.clone();
        let theirs = listed(
            &p,
            json!({ "assignee": [research], "under": f.brief.to_string(), "query": "THREE" }),
        );
        assert!(theirs.contains(&idle.to_string()), "{theirs:?}");
        assert_eq!(
            theirs,
            searched(
                &p,
                TaskFilter {
                    assignee: vec![research.clone()],
                    under: Some(f.brief.to_string()),
                    query: Some("three".into()),
                    ..TaskFilter::default()
                }
            )
        );
        assert!(
            !listed(&p, json!({ "query": "THREE", "level": "epic" })).contains(&idle.to_string()),
            "the survey is a story"
        );
        let sized = listed(&p, json!({ "size": ["1", 2, "3", 4, 5] }));
        assert_eq!(
            sized,
            searched(
                &p,
                TaskFilter {
                    size: (1..=5)
                        .map(|n| x100_core::size::Size::new(n).unwrap())
                        .collect(),
                    ..TaskFilter::default()
                }
            ),
            "a size given as text reads as a number"
        );
        let spec = Tool::named("tasks").unwrap();
        let Value::Object(bad) = json!({ "size": 9 }) else {
            unreachable!()
        };
        let err = task_filter(&Args::check(spec, bad).unwrap()).unwrap_err();
        assert!(err.contains("not a task filter"), "{err}");
    }

    /// The builder's `tasks` filters by the status every interface shows: `assigned` lists the
    /// tasks in progress that nobody is on, and not the one a worker's turn runs on, which
    /// `in_progress` lists.
    #[test]
    fn tasks_filters_by_pending_and_in_review_as_shown() {
        let (f, p, idle) = project();
        // Assigned and never started by its worker: Pending.
        let pending = tasks(&p, json!({ "status": ["pending"] }));
        assert!(pending.contains(&idle.to_string()), "{pending}");
        assert!(!pending.contains(&f.api.to_string()), "{pending}");
        for line in pending.lines().filter(|l| l.starts_with("T-")) {
            assert!(line.contains("  pending  "), "{line}");
        }
        // Sent back, the API stays In review with changes requested.
        let in_review = tasks(&p, json!({ "status": ["in_review"] }));
        assert!(in_review.contains(&f.api.to_string()), "{in_review}");
        assert!(!in_review.contains(&idle.to_string()), "{in_review}");
        assert!(view::task(&p, idle).unwrap().contains("Pending"));
        assert!(
            view::task(&p, f.api)
                .unwrap()
                .contains("In review \u{b7} changes requested")
        );
    }

    /// The builder's `task` shows the latest report's merge request and its coverage, what is
    /// not met first, as the reviewer reads them.
    #[test]
    fn a_reported_task_shows_its_merge_request_and_coverage_not_met_first() {
        use x100_core::git::CommitId;
        use x100_core::review::{ChangeSummary, Changed, FileStatus};
        use x100_core::task::{Covered, Outcome, Ran, Report};
        let (f, mut p, _) = project();
        let seq = p.seq().unwrap().0 + 1;
        let changed = [Changed {
            path: "src/convert.rs".into(),
            old_path: None,
            status: FileStatus::Modified,
            added: Some(40),
            removed: Some(2),
            page: 0,
        }];
        let covered = |requirement: &str, met| Covered {
            requirement: requirement.into(),
            spec: Some("PRD-3".into()),
            met,
            how: "a file of my own".into(),
            evidence: vec![],
            ran: Some(Ran {
                command: "./convert".into(),
                result: "done".into(),
            }),
        };
        p.apply(&Envelope {
            seq: Seq(seq),
            at: f.log.last().unwrap().at,
            by: Actor::Agent(f.backend),
            event: ProjectEvent::Task {
                task: f.api,
                event: TaskEvent::Reported(Report {
                    outcome: Outcome::Completed,
                    summary: "Again.".into(),
                    shown: x100_core::evidence::Shown::Nothing,
                    coverage: vec![
                        covered("Japanese kept", true),
                        covered("Tables kept", false),
                    ],
                    change: Some(Box::new(ChangeSummary::of(
                        "x100/api".into(),
                        CommitId("b".repeat(40)),
                        CommitId("c".repeat(40)),
                        &changed,
                    ))),
                }),
            },
        })
        .unwrap();
        let detail = view::task(&p, f.api).unwrap();
        for line in [
            "Merge request: x100/api at cccccccccccc, against main at bbbbbbbbbbbb: 1 file, +40 -2.",
            "Coverage, 1 of 2 NOT MET:",
            "  NOT MET: Tables kept (PRD-3). Checked: a file of my own. Shown by: ran `./convert`: done.",
        ] {
            assert!(detail.contains(line), "{line:?} is not in: {detail}");
        }
        assert!(
            detail.find("NOT MET: Tables").unwrap() < detail.find("met: Japanese").unwrap(),
            "{detail}"
        );
    }

    /// A report discarded at review shows Cancelled, is found under `cancelled`, and not under
    /// `done`.
    #[test]
    fn a_task_discarded_at_review_reads_cancelled_and_not_done() {
        let (f, p, _) = project();
        let copy = f.copy.to_string();
        let cancelled = tasks(&p, json!({ "status": ["cancelled"] }));
        assert!(cancelled.contains(&copy), "{cancelled}");
        let line = cancelled.lines().find(|l| l.contains(&copy)).unwrap();
        assert!(line.contains("  cancelled  "), "{line}");
        let done = tasks(&p, json!({ "status": ["done"] }));
        assert!(!done.contains(&copy), "{done}");
        let detail = view::task(&p, f.copy).unwrap();
        assert!(detail.contains("· Cancelled ·"), "{detail}");
    }

    #[test]
    fn passive_builder_notice_does_not_block_quiet() {
        use x100_core::agent::AgentEvent;
        use x100_core::event::{Envelope, ProjectEvent};
        use x100_core::id::InboxItemId;
        use x100_core::inbox::InboxItem;
        use x100_core::party::Actor;

        let (f, mut p, _) = project();
        assert!(quiet(&p), "fixture project should start quiet");
        let seq = p.seq().map_or(1, |s| s.0 + 1);
        let at = f.log.last().unwrap().at;
        p.apply(&Envelope {
            seq: Seq(seq),
            at,
            by: Actor::Builder,
            event: ProjectEvent::BuilderNotice {
                agent: f.ceo,
                item: InboxItemId::from_u128(101),
                what: InboxItem::Task { task: f.api },
            },
        })
        .unwrap();
        assert!(
            quiet(&p),
            "passive BuilderNotice must not keep wait(until=idle) from seeing quiet"
        );
        p.apply(&Envelope {
            seq: Seq(seq + 1),
            at,
            by: Actor::Daemon,
            event: ProjectEvent::Agent {
                agent: f.ceo,
                event: AgentEvent::Delivered {
                    item: InboxItemId::from_u128(102),
                    what: InboxItem::Task { task: f.api },
                },
            },
        })
        .unwrap();
        assert!(
            !quiet(&p),
            "a waking inbox item must keep quiet false until handled"
        );
    }
}
