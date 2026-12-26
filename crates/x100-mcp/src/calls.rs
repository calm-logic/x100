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
    ActionId, AgentId, CommentId, EvidenceId, FileId, MessageId, ProjectId, TaskId,
};
use x100_core::message::{ChatPick, ChatTarget};
use x100_core::project::SettingChange;
use x100_core::task_search::{self, TaskFilter};
use x100_proto::{
    ListProjects, ListThreads, PauseProject, ProjectSummary, ResumeProject, SearchThreads,
    SendChat, StartWorkAgain, StopWork,
};

use crate::confirm::{self, Confirmations};
use crate::tools::{Args, Spec, Tool};
use crate::view;

mod wait;

use wait::wait;

const SETTLE: Duration = Duration::from_secs(10);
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
        Tool::Projects => {
            let listed = c.request(ListProjects {}).await.map_err(failed)?;
            Ok(view::projects(&listed.projects))
        }
        Tool::NewProject => new_project(c, a).await,
        Tool::DeleteProject => delete_project(c, a).await,
        Tool::Settings => read(c, a, |p, d| {
            view::settings(p, d).ok_or_else(|| "the project is not there yet".into())
        }),
        Tool::ChangeSetting => change_setting(c, confirms, a).await,
        Tool::Environments => {
            let project = a.project()?;
            let state = c
                .request(x100_proto::GetProject { project })
                .await
                .map_err(failed)?;
            let environments: Vec<_> = state.environments().collect();
            serde_json::to_string_pretty(&environments).map_err(|e| e.to_string())
        }
        Tool::SetEnvironmentHttp | Tool::RemoveEnvironmentHttp => {
            let project = a.project()?;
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
            let project = a.project()?;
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
        Tool::Conversations => read(c, a, |p, _| Ok(view::conversations(p))),
        Tool::Chat => {
            let after = a.number("after").map(Seq);
            read(c, a, |p, _| {
                Ok(view::chat(p, after, conversation(p, a, false)?))
            })
        }
        Tool::Thread => thread(c, a).await,
        Tool::Specs => specs(c, a).await,
        Tool::Post => post(c, a).await,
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
            let project = a.project()?;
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
        Tool::SetTaskSize => set_task_size(c, a).await,
        Tool::ReviewReport => review_report(c, a).await,
        Tool::LookAgain => {
            let id = a.project()?;
            let task = read(c, a, |p, _| task_id(p, a.needed("task")))?;
            let note = a.text("note").unwrap_or_default().to_owned();
            c.look_again(id, task, note).await.map_err(failed)?;
            Ok(format!(
                "Its Review run looks at {task} again, in the same run, and gives its verdict."
            ))
        }
        Tool::TaskThroughput => task_throughput(c, a).await,
        Tool::MergeDiff => {
            let id = a.project()?;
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
        Tool::Inbox => inbox(c).await,
        Tool::Decide => {
            let id = a.project()?;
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
                        .map_or("An agent", |r| r.name.as_str()),
                    if matches!(
                        held.action.request,
                        x100_core::action::Request::EnvironmentHttp(_)
                            | x100_core::action::Request::Remote(_)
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
        Tool::Usage => usage(c, a).await,
        Tool::Skills => skills(c, a).await,
        Tool::ReadSkill => read_skill(c, a).await,
        Tool::WriteSkill => write_skill(c, a).await,
        Tool::Log => log(c, a).await,
        Tool::TasksOverTime => {
            let project = a.project()?;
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
        Tool::Pause | Tool::Resume => {
            let project = a.project()?;
            let paused = matches!(tool, Tool::Pause);
            let answer = if paused {
                c.request(PauseProject { project }).await.map_err(failed)?;
                format!("Paused {project}: no turn starts until it is resumed.")
            } else {
                c.request(ResumeProject { project }).await.map_err(failed)?;
                format!("Resumed {project}.")
            };
            let through = c
                .read_events_before(project, None, 1)
                .await
                .ok()
                .and_then(|events| events.first().map(|event| event.seq));
            let _ = c
                .wait_for(SETTLE, |s| {
                    let Some(p) = s.projects.get(&project) else {
                        return Some(());
                    };
                    let caught_up = match through {
                        Some(seq) => p.seq() >= Some(seq),
                        None => p.is_paused() == paused,
                    };
                    caught_up.then_some(())
                })
                .await;
            Ok(answer)
        }
        Tool::Stop => {
            let project = a.project()?;
            let target = read(c, a, |p, _| stop_target(p, a.needed("target")))?;
            c.request(StopWork { project, target })
                .await
                .map_err(failed)?;
            Ok(format!("Stopped {}.", target_words(target)))
        }
        Tool::StartAgain => {
            let project = a.project()?;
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

fn pick(listed: &[ProjectSummary], given: Option<&str>) -> Result<ProjectId, String> {
    if let Some(given) = given.map(str::trim) {
        if let Ok(id) = given.parse::<ProjectId>() {
            return if listed.iter().any(|p| p.project == id) {
                Ok(id)
            } else {
                Err(format!("no project {id}; `projects` lists them"))
            };
        }
        let named: Vec<ProjectId> = listed
            .iter()
            .filter(|p| {
                p.name
                    .as_ref()
                    .is_some_and(|n| n.eq_ignore_ascii_case(given))
            })
            .map(|p| p.project)
            .collect();
        return match named.as_slice() {
            [one] => Ok(*one),
            [] => Err(format!("no project named {given}; `projects` lists them")),
            _ => Err(format!(
                "more than one project is named {given}: give its id"
            )),
        };
    }
    match listed {
        [only] => Ok(only.project),
        [] => Err("there is no project yet; start one with `new_project`".into()),
        _ => Err("there is more than one project: give `project`".into()),
    }
}

pub async fn hold_what_it_reads(c: &Client, spec: &Spec, a: Args) -> Result<Args, ClientError> {
    if spec.tool == Tool::Inbox {
        c.hold_everything().await?;
    }
    if !spec.params.iter().any(|p| p.name == "project") {
        return Ok(a);
    }
    let listed = c.request(ListProjects {}).await?.projects;
    let project = pick(&listed, a.text("project"));
    if let Ok(id) = project {
        c.hold(id).await?;
    }
    Ok(a.about(project))
}

fn read<T>(
    c: &Client,
    a: &Args,
    f: impl FnOnce(&ProjectState, &DaemonState) -> Result<T, String>,
) -> Result<T, String> {
    let id = a.project()?;
    c.with_state(|s| {
        let p = s.projects.get(&id).ok_or("the project is gone")?;
        f(p, &s.daemon)
    })
}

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
        "local" => &["path", "name"],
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
            name: a
                .text("name")
                .filter(|n| !n.trim().is_empty())
                .map(str::to_owned),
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
    let local = matches!(source, ProjectSource::Local { .. });
    let id = c.create_project(source).await.map_err(failed)?;
    c.hold(id).await.map_err(failed)?;
    c.wait_for(SETTLE, |s| ready(s.projects.get(&id)?, local))
        .await
        .map_err(|e| match e {
            ClientError::Timeout if local => format!(
                "Created project {id}, but its folder was not recorded within {} seconds, so it \
                 is not ready. See `projects` for it.",
                SETTLE.as_secs()
            ),
            e => failed(e),
        })?;
    let mut out = format!("Created project {id}. The project is ready.");
    if let Some(m) = a.text("message").filter(|m| !m.trim().is_empty()) {
        let sent = c.send_chat(id, m, vec![], None).await.map_err(failed)?;
        let seq = message_seq(c, id, sent).await;
        out.push_str(&format!(" Sent the first message, {sent}."));
        follow_chat(&mut out, id, ChatTarget::Primary, sent, seq);
    }
    Ok(out)
}

fn ready(p: &ProjectState, local: bool) -> Option<()> {
    let project = p.project()?;
    (!local || project.code_dir.is_some()).then_some(())
}

async fn delete_project(c: &Client, a: &Args) -> Result<String, String> {
    let id = a.project()?;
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
    let id = a.project()?;
    let value = a.object("change")?;
    let change: SettingChange = serde_json::from_value(value.clone())
        .map_err(|e| format!("{value} is not a setting change: {e}. `settings` shows the forms"))?;
    let before = c.with_state(|s| s.projects.get(&id).and_then(|p| p.project()).cloned());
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

async fn specs(c: &Client, a: &Args) -> Result<String, String> {
    let project = a.project()?;
    if let Some(path) = a.text("path") {
        let read = c
            .request(x100_proto::ReadSpec {
                project,
                path: path.into(),
            })
            .await
            .map_err(failed)?;
        return Ok(view::spec_text(&read));
    }
    let list = c
        .request(x100_proto::ListSpecs { project })
        .await
        .map_err(failed)?;
    read(c, a, |p, _| Ok(view::specs(p, &list)))
}

async fn run_after_merge(c: &Client, a: &Args) -> Result<String, String> {
    let id = a.project()?;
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

async fn comment_seq(c: &Client, project: ProjectId, on: &Target, comment: CommentId) -> u64 {
    c.wait_for(SETTLE, |s| {
        s.projects
            .get(&project)?
            .thread(on.clone())?
            .iter()
            .find_map(|e| (e.comment()?.id == comment).then_some(e.seq.0))
    })
    .await
    .unwrap_or(0)
}

fn chat_pick(c: &Client, a: &Args) -> Result<Option<ChatPick>, String> {
    let effort = a
        .text("effort")
        .map(|e| serde_json::from_value(Value::from(e)))
        .transpose()
        .map_err(|e| format!("effort: {e}"))?;
    let fix = a.flag("fix_subagents");
    let kept = read(c, a, |p, _| {
        Ok(p.project().and_then(|p| p.chat_pick.clone()))
    })?;
    Ok(match (a.text("model"), effort) {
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
    })
}

async fn take_back(c: &Client, project: ProjectId, files: &[FileId], why: ClientError) -> String {
    let mut left = Vec::new();
    for file in files {
        if let Err(e) = c.discard_upload(project, *file).await
            && !e.refused()
        {
            left.push(file.to_string());
        }
    }
    let why = failed(why);
    if left.is_empty() {
        return format!("Not sent: {why}");
    }
    format!(
        "Not sent: {why}. Uploaded for it and not removed: {}",
        left.join(", ")
    )
}

fn outcome_unknown(files: &[FileId], why: ClientError) -> String {
    let mut out =
        format!("{why}. The message may have been sent: read `chat` before you send it again.");
    if !files.is_empty() {
        let files: Vec<_> = files.iter().map(ToString::to_string).collect();
        out.push_str(&format!(
            " The files uploaded for it are kept: {}",
            files.join(", ")
        ));
    }
    out
}

fn conversation(p: &ProjectState, a: &Args, writing: bool) -> Result<Option<ChatTarget>, String> {
    let target = match a.text("conversation").map(str::trim) {
        None => return Ok(None),
        Some("primary") => ChatTarget::Primary,
        Some("new") if !writing => return Err("start a conversation with `send`".into()),
        Some("new") if p.conversations().is_empty() => {
            return Err("Send the first message before starting another conversation.".into());
        }
        Some("new") => ChatTarget::New,
        Some(id) => {
            let root = parse::<MessageId>(id)?;
            if p.message_target(root) != ChatTarget::Thread(root) {
                return Err(format!("no conversation {root} in this project"));
            }
            ChatTarget::Thread(root)
        }
    };
    Ok(Some(target))
}

fn destination(p: &ProjectState, a: &Args) -> Result<(ChatTarget, Option<MessageId>), String> {
    let target = conversation(p, a, true)?;
    let reply = a.text("in_reply_to").map(parse::<MessageId>).transpose()?;
    let Some(id) = reply else {
        return Ok((target.unwrap_or_default(), None));
    };
    if p.message(id).is_none() {
        return Err(format!("no message {id} in this project"));
    }
    let origin = p.message_target(id);
    if target.is_some_and(|t| t != origin) {
        return Err("That reply belongs to a different conversation.".into());
    }
    Ok((origin, reply))
}

async fn send(c: &Client, a: &Args) -> Result<String, String> {
    let id = a.project()?;
    let mut body = a.needed("message").to_owned();
    if a.number("choice").is_some() && !body.trim().is_empty() {
        return Err("send either choice or message".into());
    }
    if body.trim().is_empty() && a.number("choice").is_none() {
        return Err("the message is empty".into());
    }
    let (target, in_reply_to) = read(c, a, |p, _| {
        let (target, mut reply) = destination(p, a)?;
        if reply.is_none() && !a.flag("new_thread").unwrap_or(false) {
            reply = p
                .open_questions()
                .find(|m| p.message_target(m.message.id) == target)
                .map(|m| m.message.id);
        }
        let message = reply.and_then(|id| p.message(id));
        if message.is_some_and(|m| m.is_answered_question()) {
            return Err("This question has already been answered, so nothing was sent.".into());
        }
        if let Some(m) = message.filter(|m| m.message.is_builder_question()) {
            body = x100_client::questions::card(m)
                .answer(a.number("choice").map(|n| n as usize), &body)?;
        } else if a.number("choice").is_some() {
            return Err("choice requires an open question".into());
        }
        Ok((target, reply))
    })?;
    let pick = chat_pick(c, a)?;
    let mut uploads = Vec::new();
    for path in a.list("attach") {
        let path = PathBuf::from(path);
        let data = tokio::fs::read(&path)
            .await
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| format!("{} names no file", path.display()))?;
        uploads.push((name, data));
    }
    let mut files = Vec::new();
    for (name, data) in uploads {
        let media = words::media_type(&name);
        match c.upload_file(id, name.clone(), media, data).await {
            Ok(file) => files.push(file.id),
            Err(e) => {
                let unsure = !e.refused();
                let mut why = take_back(c, id, &files, e).await;
                if unsure {
                    why.push_str(&format!(". {name} may be among the project's files"));
                }
                return Err(why);
            }
        }
    }
    let request = SendChat {
        project: id,
        body,
        attachments: files.clone(),
        in_reply_to,
        pick,
        target: Some(target),
    };
    let sent = match c.request(request).await {
        Ok(sent) => sent,
        Err(e) if e.refused() => return Err(take_back(c, id, &files, e).await),
        Err(e) => return Err(outcome_unknown(&files, e)),
    };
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
    follow_chat(&mut out, id, target, sent.message, seq);
    Ok(out)
}

fn follow_chat(out: &mut String, id: ProjectId, target: ChatTarget, message: MessageId, seq: u64) {
    let conversation = match target {
        ChatTarget::Primary => "primary".to_owned(),
        ChatTarget::New => message.to_string(),
        ChatTarget::Thread(root) => root.to_string(),
    };
    out.push_str(&format!(
        " Follow the answer with `wait` project={id} after={seq} until=chat conversation={conversation}."
    ));
}

fn parse_skill_scope(raw: &str) -> Result<x100_core::skill::SkillScope, String> {
    match raw {
        "library" => Ok(x100_core::skill::SkillScope::Library),
        "project" => Ok(x100_core::skill::SkillScope::Project),
        other => Err(format!("scope must be library or project, not {other}")),
    }
}

fn optional_project(
    a: &Args,
    scope: Option<x100_core::skill::SkillScope>,
) -> Result<Option<ProjectId>, String> {
    if a.text("project").is_some() || scope == Some(x100_core::skill::SkillScope::Project) {
        return Ok(Some(a.project()?));
    }
    Ok(a.project().ok())
}

async fn skills(c: &Client, a: &Args) -> Result<String, String> {
    let scope = a.text("scope").map(parse_skill_scope).transpose()?;
    let proj = optional_project(a, scope)?;
    let listed = c.list_skills(proj, scope).await.map_err(failed)?;
    if listed.skills.is_empty() {
        return Ok("No skills found.".into());
    }
    let mut lines = Vec::with_capacity(listed.skills.len());
    for s in listed.skills {
        let mut meta = vec![s.origin.as_str().to_owned(), format!("v{}", s.version.0)];
        if let Some(rev) = &s.revision {
            meta.push(format!("rev {}", rev.0));
        }
        if let Some(over) = s.shadows {
            meta.push(format!("shadows {}", over.as_str()));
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
    let proj = optional_project(a, scope)?;
    let skill = c.read_skill(proj, scope, name).await.map_err(failed)?;
    let mut meta = vec![
        skill.origin.as_str().to_owned(),
        format!("version {}", skill.version.0),
    ];
    if let Some(rev) = &skill.revision {
        meta.push(format!("revision {}", rev.0));
    }
    if let Some(over) = skill.shadows {
        meta.push(format!("shadows {}", over.as_str()));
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
        Some(a.project()?)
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

async fn task(c: &Client, a: &Args) -> Result<String, String> {
    let project = a.project()?;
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
    let name_of = |agent: AgentId| {
        read(c, a, |p, _| {
            Ok(p.agent(agent)
                .map_or_else(|| agent.to_string(), |r| r.name.clone()))
        })
        .unwrap_or_else(|_| agent.to_string())
    };
    text.push_str("\nThreads that acted for this task (read one with `thread`):\n");
    text.push_str(&x100_client::threads::list(&listed.threads, &name_of));
    Ok(text)
}

async fn thread(c: &Client, a: &Args) -> Result<String, String> {
    let project = a.project()?;
    let mut args = a.given(&[
        "query",
        "thread_kind",
        "kind",
        "thread",
        "run",
        "agent",
        "name",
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
        "byte_budget",
        "continuation",
    ]);
    if args.contains_key("around") {
        args.insert("around".into(), a.object("around")?);
    }
    if args.contains_key("continuation") {
        args.insert("continuation".into(), a.object("continuation")?);
    }
    let filter =
        serde_json::from_value(serde_json::Value::Object(args)).map_err(|e| e.to_string())?;
    let result = c
        .request(SearchThreads {
            project,
            filter: Box::new(filter),
        })
        .await
        .map_err(failed)?;
    serde_json::to_string(&result).map_err(|e| e.to_string())
}

async fn post(c: &Client, a: &Args) -> Result<String, String> {
    let id = a.project()?;
    let to = a.needed("to").trim();
    let text = a.needed("text");
    if to.eq_ignore_ascii_case("lead") {
        if a.text("file").is_some() || a.number("line").is_some() {
            return Err("`file` and `line` are for a task's merge, not `lead`".into());
        }
        let (target, in_reply_to) = read(c, a, |p, _| destination(p, a))?;
        let attachments = a
            .list("attachments")
            .into_iter()
            .map(|s| parse::<FileId>(&s))
            .collect::<Result<Vec<_>, _>>()?;
        let reply = c
            .request(SendChat {
                project: id,
                body: text.to_owned(),
                attachments,
                in_reply_to,
                pick: None,
                target: Some(target),
            })
            .await
            .map_err(failed)?;
        let seq = message_seq(c, id, reply.message).await;
        let mut out = format!("Posted {} to lead chat.", reply.message);
        follow_chat(&mut out, id, target, reply.message, seq);
        return Ok(out);
    }
    if a.text("conversation").is_some() {
        return Err("`conversation` is only for posts to the project lead".into());
    }
    if !a.list("attachments").is_empty() {
        return Err(
            "`attachments` go with `to: lead` only; upload the file and name its id in \
                    the text of a post anywhere else"
                .into(),
        );
    }
    let on = read(c, a, |p, _| match to.parse::<Target>() {
        Ok(t) => Ok(t),
        Err(why) => task_id(p, to).map(Target::Task).map_err(|_| why),
    })?;
    let in_reply_to = a.text("in_reply_to").map(parse::<CommentId>).transpose()?;
    let reaches = read(c, a, |p, _| {
        Ok(x100_client::roadmap::Thread::read(p, on.clone())
            .map_or_else(|| "its owner".to_owned(), |t| t.reaches))
    })?;
    let Some(file) = a.text("file") else {
        let comment = c
            .comment(id, on.clone(), text, in_reply_to)
            .await
            .map_err(failed)?;
        let seq = comment_seq(c, id, &on, comment).await;
        return Ok(format!(
            "Posted {comment} on {on}; it reaches {reaches}, who answers in the thread. \
             Follow with `wait` project={id} after={seq}, then read the thread again."
        ));
    };
    let Target::Task(task) = on.clone() else {
        return Err("`file` and `line` are for a task's merge".into());
    };
    let line = a
        .number("line")
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("a post on a file of the merge needs `line`")?;
    let commit = c.merge_diff(id, task, 0).await.map_err(failed)?.commit;
    let at = x100_core::comment::LineRef {
        file: file.to_owned(),
        line,
        commit,
        removed: a.flag("removed").unwrap_or(false),
    };
    let comment = c
        .comment_on_line(id, task, at, text)
        .await
        .map_err(failed)?;
    let seq = comment_seq(c, id, &on, comment).await;
    Ok(format!(
        "Posted {comment} on {file}, line {line} of the merge of {task}; it reaches the agent \
         that wrote the line, and goes with the merge if you send it back. Follow the answer with \
         `wait` project={id} after={seq}."
    ))
}

async fn review_merge(c: &Client, a: &Args) -> Result<String, String> {
    let id = a.project()?;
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
    let id = a.project()?;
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
    let id = a.project()?;
    let task = read(c, a, |p, _| task_id(p, a.needed("task")))?;
    let size = x100_core::size::Size::try_from(
        i64::try_from(a.number("size").ok_or("`set_task_size` needs `size`")?).unwrap_or(i64::MAX),
    )
    .map_err(|e| e.to_string())?;
    let why = a.needed("why");
    c.set_task_size(id, task, size, why).await.map_err(failed)?;
    Ok(format!("Set the size of {task} to {}.", size.words()))
}

async fn usage(c: &Client, a: &Args) -> Result<String, String> {
    let project = a.project()?;
    let agent = a
        .text("agent")
        .map(|given| read(c, a, |p, _| agent_named(p, given)))
        .transpose()?;
    let mut text = read(c, a, |p, _| Ok(view::usage(p, agent)))?;
    if a.flag("by_tool") != Some(true) {
        return Ok(text);
    }
    let tools = c
        .request(x100_proto::ReadToolUsage { project, agent })
        .await
        .map_err(failed)?;
    let name_of = |agent: AgentId| {
        read(c, a, |p, _| Ok(p.agent(agent).map(|r| r.name.clone())))
            .ok()
            .flatten()
            .unwrap_or_else(|| agent.to_string())
    };
    text.push('\n');
    text.push_str(&x100_client::tool_usage::table(&tools, &name_of));
    Ok(text)
}

fn agent_named(p: &ProjectState, given: &str) -> Result<AgentId, String> {
    let given = given.trim();
    if let Ok(id) = given.parse::<AgentId>() {
        return p
            .agent(id)
            .map(|a| a.id)
            .ok_or_else(|| format!("no agent {id}"));
    }
    let mut named = p.agents().filter(|a| a.name == given);
    match (named.next(), named.next()) {
        (Some(a), None) => Ok(a.id),
        (Some(_), Some(_)) => Err(format!("several agents are named {given}: use an agt_ id")),
        _ => Err(format!("no agent {given}")),
    }
}

async fn task_throughput(c: &Client, a: &Args) -> Result<String, String> {
    use x100_core::task_history::throughput::{Edge, Range, parse_time};
    let project = a.project()?;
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
    let id = a.project()?;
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
    let id = a.project()?;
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

async fn log_prefix(
    c: &Client,
    id: ProjectId,
    end: Option<Seq>,
) -> Result<Vec<x100_core::event::Envelope<ProjectEvent>>, String> {
    log_range(c, id, None, end).await
}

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

async fn inbox(c: &Client) -> Result<String, String> {
    let open = x100_client::waiting::inbox(c).await.map_err(failed)?;
    Ok(c.with_state(|s| view::inbox(s, &open)))
}

#[cfg(test)]
mod tests {
    use x100_core::effort::Effort;
    use x100_core::event::Envelope;
    use x100_core::party::{Actor, Party};
    use x100_core::task::{Assignment, Opening, Task, TaskEvent, Verdict};

    use super::wait::quiet;
    use super::*;
    use crate::tools::Tool;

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
            Actor::Agent(f.lead),
            ProjectEvent::TaskOpened {
                task: Task {
                    id: idle,
                    title: "Survey the shops".into(),
                    ask: "Look at three.".into(),
                    part: None,
                    conversation: None,
                    raised_by: Party::Agent(f.lead),
                    attachments: vec![],
                    parent: Some(f.brief),
                    specs: vec![],
                    codebases: vec![],
                },
                opening: Opening::Delegated(Assignment::new(
                    Party::Agent(f.lead),
                    f.research,
                    Effort::Low,
                )),
            },
        );
        let review = p.review_run_on(f.copy).unwrap().run.clone();
        let lease = x100_core::run::Lease::first(review.id);
        let reviewing = x100_core::run::LeaseStart::NewTask { task: f.copy };
        let grant = x100_core::testing::grant(x100_core::testing::sonnet(), Effort::Low, reviewing);
        let given = p.agent(review.agent).unwrap().inbox.waiting().collect();
        let turn = [
            ProjectEvent::Run {
                run: review.id,
                event: x100_core::run::RunEvent::LeaseGranted {
                    generation: lease.generation,
                    grant,
                },
            },
            ProjectEvent::Lease {
                lease,
                event: x100_core::run::LeaseEvent::TurnStarted { given },
            },
            ProjectEvent::Task {
                task: f.copy,
                event: TaskEvent::Reviewed(Verdict::Discard {
                    reason: "Too long.".into(),
                }),
            },
            ProjectEvent::Lease {
                lease,
                event: x100_core::run::LeaseEvent::TurnEnded,
            },
            ProjectEvent::Agent {
                agent: review.agent,
                event: x100_core::agent::AgentEvent::WentIdle,
            },
            ProjectEvent::Lease {
                lease,
                event: x100_core::run::LeaseEvent::Retired(
                    x100_core::run::RetireReason::AssignmentEnded,
                ),
            },
            ProjectEvent::Agent {
                agent: review.agent,
                event: x100_core::agent::AgentEvent::Retired,
            },
        ];
        for event in turn {
            apply(&mut p, Actor::Agent(review.agent), event);
        }
        (f, p, idle)
    }

    #[test]
    fn a_local_project_is_ready_only_once_its_folder_is_recorded() {
        let f = x100_core::testing::fernleaf();
        assert!(matches!(f.log[1].event, ProjectEvent::CodeDirSet { .. }));
        let created = ProjectState::fold(&f.log[..1]).unwrap();
        assert!(created.project().is_some());
        assert_eq!(ready(&created, true), None);
        assert_eq!(ready(&created, false), Some(()));
        let recorded = ProjectState::fold(&f.log[..2]).unwrap();
        assert_eq!(ready(&recorded, true), Some(()));
        assert_eq!(ready(&ProjectState::default(), false), None);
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
        let research = p.agent(f.research).unwrap().name.clone();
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

    #[test]
    fn tasks_filters_by_pending_and_in_review_as_shown() {
        let (f, p, idle) = project();
        let pending = tasks(&p, json!({ "status": ["pending"] }));
        assert!(pending.contains(&idle.to_string()), "{pending}");
        assert!(!pending.contains(&f.api.to_string()), "{pending}");
        for line in pending.lines().filter(|l| l.starts_with("T-")) {
            assert!(line.contains("  pending  "), "{line}");
        }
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
            spec: Some("specs/convert.md#prd-3".into()),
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
            "  NOT MET: Tables kept (specs/convert.md#prd-3). Checked: a file of my own. Shown by: ran `./convert`: done.",
        ] {
            assert!(detail.contains(line), "{line:?} is not in: {detail}");
        }
        assert!(
            detail.find("NOT MET: Tables").unwrap() < detail.find("met: Japanese").unwrap(),
            "{detail}"
        );
    }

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
                agent: f.lead,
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
                agent: f.lead,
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
