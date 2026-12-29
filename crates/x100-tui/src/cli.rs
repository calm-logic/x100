use std::io::Write;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;
use x100_client::{Client, ClientError, words};
use x100_core::action::Decision;
use x100_core::fold::{ChatEntry, ChatItem, ProjectState};
use x100_core::id::ProjectId;
use x100_core::message::{ChatTarget, Route};
use x100_core::task_search::TaskStatus;

use crate::args::{Command, Follow, USAGE};
use crate::logfeed::{self, CATCH_UP};
use crate::remember::Remember;

pub const DONE: u8 = 0;
pub const FAILED: u8 = 1;
pub const USAGE_ERROR: u8 = 2;
pub const NO_DAEMON: u8 = 3;
pub const TIMED_OUT: u8 = 4;
pub const OTHER_BUILD: u8 = 5;

#[derive(Debug)]
pub enum Stop {
    Usage(String),
    Failed(String),
    Timeout,
    Closed,
}

impl From<ClientError> for Stop {
    fn from(e: ClientError) -> Stop {
        match e {
            ClientError::Timeout => Stop::Timeout,
            e => Stop::Failed(e.to_string()),
        }
    }
}

impl From<std::io::Error> for Stop {
    fn from(e: std::io::Error) -> Stop {
        if e.kind() == std::io::ErrorKind::BrokenPipe {
            Stop::Closed
        } else {
            Stop::Failed(e.to_string())
        }
    }
}

pub fn exit_code(result: Result<(), Stop>) -> u8 {
    match result {
        Ok(()) | Err(Stop::Closed) => DONE,
        Err(Stop::Usage(m)) => {
            eprintln!("x100: {m}");
            USAGE_ERROR
        }
        Err(Stop::Failed(m)) => {
            eprintln!("x100: {m}");
            FAILED
        }
        Err(Stop::Timeout) => {
            eprintln!("x100: timed out");
            TIMED_OUT
        }
    }
}

pub fn help() {
    print!("{USAGE}");
}

pub(crate) fn field(s: &str) -> String {
    s.replace(['\t', '\r'], " ").replace('\n', "\\n")
}

async fn after_merge(
    client: &Client,
    id: ProjectId,
    what: crate::args::AfterMergeCmd,
) -> Result<(), Stop> {
    use crate::args::AfterMergeCmd;
    use x100_core::project::SettingChange;
    let current = client.with_state(|s| {
        s.projects
            .get(&id)
            .and_then(|p| p.project())
            .map(|p| (p.settings.after_merge.clone(), p.after_merge.clone()))
    });
    let Some((setting, runs)) = current else {
        return Err(Stop::Failed(format!("no project {id}")));
    };
    match what {
        AfterMergeCmd::Show => {
            out(&format!(
                "{id}\t{}",
                field(
                    &setting
                        .as_ref()
                        .map_or_else(|| "none".into(), words::after_merge)
                )
            ))?;
            if let Some((run, at)) = &runs.running {
                out(&format!(
                    "{id}\trunning\t{}\t{}",
                    words::moment(*at),
                    run.commit.0
                ))?;
            }
            match &runs.last {
                Some(last) => out(&format!(
                    "{id}\tlast\t{}\t{}\t{}",
                    words::moment(last.at),
                    last.commit.0,
                    field(&words::after_merge_outcome(&last.outcome))
                )),
                None => Ok(()),
            }
        }
        AfterMergeCmd::Set(a) => {
            if a.on_host && setting.as_ref() != Some(&a) {
                let question = words::after_merge_on_host_question(&a);
                if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
                    return Err(Stop::Failed(format!(
                        "{question} Not changed: it asks first, so run this on a terminal to \
                         answer"
                    )));
                }
                eprint!("{question} (y/n) ");
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                if !matches!(answer.trim(), "y" | "Y" | "yes") {
                    return Err(Stop::Failed("not changed".into()));
                }
            }
            client
                .change_setting(id, SettingChange::AfterMerge(Some(a)))
                .await?;
            out(&format!("{id}\tset"))
        }
        AfterMergeCmd::Clear => {
            client
                .change_setting(id, SettingChange::AfterMerge(None))
                .await?;
            out(&format!("{id}\tcleared"))
        }
        AfterMergeCmd::Run => {
            let running = client
                .request(x100_proto::RunAfterMerge { project: id })
                .await?;
            out(&format!("{id}\t{}\trunning", running.commit.0))
        }
    }
}

async fn pipeline(
    client: &Client,
    id: ProjectId,
    what: crate::args::PipelineCmd,
) -> Result<(), Stop> {
    use crate::args::PipelineCmd;
    use x100_core::project::SettingChange;
    let current = client.with_state(|s| {
        s.projects
            .get(&id)
            .and_then(|p| p.project())
            .map(|p| p.settings.clone())
    });
    let Some(settings) = current else {
        return Err(Stop::Failed(format!("no project {id}")));
    };
    match what {
        PipelineCmd::Show => {
            let stages = settings.stages();
            if stages.is_empty() {
                return out(&format!("{id}\tnone"));
            }
            for (at, stage) in stages.iter().enumerate() {
                out(&format!(
                    "{id}\t{}\t{}\t{}\t{}\t{}",
                    at + 1,
                    field(&stage.name),
                    stage.environment.name(),
                    if stage.needs_yes { "yes" } else { "no" },
                    field(&stage.command),
                ))?;
            }
            Ok(())
        }
        PipelineCmd::Add(stage) => {
            let mut stages = settings.pipeline;
            stages.push(stage);
            client
                .change_setting(id, SettingChange::Pipeline(stages))
                .await?;
            out(&format!("{id}\tadded"))
        }
        PipelineCmd::Clear => {
            client
                .change_setting(id, SettingChange::Pipeline(Vec::new()))
                .await?;
            out(&format!("{id}\tcleared"))
        }
    }
}

pub(crate) fn out(line: &str) -> Result<(), Stop> {
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{line}")?;
    stdout.flush()?;
    Ok(())
}

async fn project_for(
    client: &Client,
    given: Option<ProjectId>,
    remember: &Remember,
) -> Result<ProjectId, Stop> {
    let env = std::env::var("X100_PROJECT")
        .ok()
        .and_then(|v| v.parse::<ProjectId>().ok());
    let listed = client.request(x100_proto::ListProjects {}).await?;
    let held: Vec<ProjectId> = listed.projects.iter().map(|p| p.project).collect();
    if let Some(p) = given.or(env).or(remember.read().project) {
        return if held.contains(&p) {
            Ok(p)
        } else {
            Err(Stop::Failed(format!("no project {p}")))
        };
    }
    match held.as_slice() {
        [only] => Ok(*only),
        [] => Err(Stop::Failed(
            "there is no project yet; make one with `x100 new`".into(),
        )),
        _ => Err(Stop::Usage(
            "more than one project: give --project ID".into(),
        )),
    }
}

async fn held_project(
    client: &Client,
    given: Option<ProjectId>,
    remember: &Remember,
) -> Result<ProjectId, Stop> {
    let id = project_for(client, given, remember).await?;
    client.hold(id).await?;
    Ok(id)
}

async fn message(text: String) -> Result<String, Stop> {
    if text != "-" {
        return Ok(text);
    }
    let mut s = String::new();
    tokio::io::stdin()
        .read_to_string(&mut s)
        .await
        .map_err(|e| Stop::Failed(format!("reading stdin: {e}")))?;
    Ok(s.trim_end().to_owned())
}

pub async fn run(client: Client, command: Command, remember: &Remember) -> Result<(), Stop> {
    match command {
        Command::Help => {
            help();
            Ok(())
        }
        Command::Projects => {
            let listed = client.request(x100_proto::ListProjects {}).await?;
            listed.projects.iter().try_for_each(|p| {
                out(&format!(
                    "{}\t{}\t{}\t{}",
                    p.project,
                    field(words::listed_name(p)),
                    p.agents,
                    if p.live { "live" } else { "idle" }
                ))
            })
        }
        Command::New {
            source,
            message: text,
        } => {
            let text = match text {
                Some(t) => Some(message(t).await?),
                None => None,
            };
            let id = client.create_project(source).await?;
            if let Some(t) = text.filter(|t| !t.is_empty()) {
                client.send_chat(id, t, vec![], None).await?;
            }
            out(&id.to_string())
        }
        Command::Conversations { project } => {
            let id = held_project(&client, project, remember).await?;
            let p = client
                .project(id)
                .ok_or_else(|| Stop::Failed(format!("no project {id}")))?;
            for conversation in p.conversations() {
                let key = match conversation.target {
                    ChatTarget::Primary => "primary".to_owned(),
                    ChatTarget::Thread(root) => root.to_string(),
                    ChatTarget::New => continue,
                };
                out(&format!("{key}\t{}", field(&conversation.title)))?;
            }
            Ok(())
        }
        Command::Send {
            project,
            target,
            message: text,
        } => {
            let id = held_project(&client, project, remember).await?;
            let body = message(text).await?;
            if body.is_empty() {
                return Err(Stop::Usage("the message is empty".into()));
            }
            let snapshot = client.project(id);
            let (reply, body) = match snapshot {
                Some(p) => {
                    let oldest = p
                        .open_questions()
                        .find(|m| p.message_target(m.message.id) == target)
                        .map(|m| m.message.id);
                    x100_client::questions::terminal_answer(&p, oldest, &body, false)
                        .map_err(Stop::Usage)?
                }
                None => (None, body),
            };
            let sent = client
                .send_chat_in(id, body, vec![], reply, None, target)
                .await?;
            out(&sent.to_string())
        }
        Command::Actions { project } => {
            let id = held_project(&client, project, remember).await?;
            let rows = client.with_state(|s| {
                let (Some(p), d) = (s.projects.get(&id), &s.daemon) else {
                    return Vec::new();
                };
                let files = Default::default();
                let names = x100_client::wording::Names {
                    project: p,
                    daemon: d,
                    files: &files,
                };
                let mut held: Vec<_> = p.held_actions().collect();
                held.sort_by_key(|a| (a.proposed, a.action.id));
                held.into_iter()
                    .map(|a| {
                        format!(
                            "{}\t{}\t{}\t{}",
                            a.action.id,
                            field(
                                &p.agent(a.action.agent)
                                    .map_or_else(String::new, |x| x.name.clone())
                            ),
                            a.classification
                                .as_ref()
                                .map_or("", |c| words::risk(c.risk)),
                            field(&x100_client::wording::request(&names, &a.action.request)),
                        )
                    })
                    .collect::<Vec<_>>()
            });
            rows.iter().try_for_each(|r| out(r))
        }
        Command::Integrations => {
            let rows = client.with_state(|s| {
                let settings = s.daemon.settings();
                let homebox = match &settings.homebox {
                    Some(c) => format!(
                        "homebox\tconnected\t{}\t{}",
                        field(&c.address),
                        field(c.primary_domain.as_deref().unwrap_or("-"))
                    ),
                    None => "homebox\tnot connected\t-\t-".to_owned(),
                };
                let github = match &settings.github {
                    Some(g) => format!("github\tconnected\t{}", field(&g.account)),
                    None => "github\tnot connected\t-".to_owned(),
                };
                [homebox, github]
            });
            rows.iter().try_for_each(|r| out(r))
        }
        Command::Gateway(what) => crate::gateway::gateway(&client, what).await,
        Command::Pair => crate::gateway::pair(&client).await,
        Command::Devices => crate::gateway::devices(&client).await,
        Command::RevokeDevice(device) => crate::gateway::revoke(&client, device).await,
        Command::Computers(what) => crate::gateway::computers(&client, what).await,
        Command::ReleaseWindow { account, window } => {
            let held = client
                .request(x100_proto::ReleaseWindow {
                    account,
                    window: window.clone(),
                })
                .await?;
            out(&format!(
                "{}\t{}%\t{}\t{}",
                field(&window),
                held.used.value(),
                held.resets_at
                    .map_or_else(|| "-".into(), x100_client::words::moment),
                field(held.limit.as_deref().unwrap_or("-"))
            ))
        }
        Command::Decide {
            project,
            action,
            approve,
        } => {
            let id = project_for(&client, project, remember).await?;
            let decision = if approve {
                Decision::Approved
            } else {
                Decision::Denied
            };
            client.decide_action(id, action, decision).await?;
            out(&format!(
                "{action}\t{}",
                if approve { "approved" } else { "denied" }
            ))
        }
        Command::Tasks { project } => {
            let id = held_project(&client, project, remember).await?;
            let rows = client.with_state(|s| {
                let Some(p) = s.projects.get(&id) else {
                    return Vec::new();
                };
                let mut tasks: Vec<_> = p.tasks().collect();
                tasks.sort_by_key(|t| t.seq);
                tasks
                    .into_iter()
                    .map(|t| {
                        format!(
                            "{}\t{}\t{}\t{}",
                            t.task.id,
                            TaskStatus::of(p, t).name(),
                            if p.stop_covering(t.task.id).is_some() {
                                "stopped"
                            } else {
                                "-"
                            },
                            field(&t.task.title)
                        )
                    })
                    .collect::<Vec<_>>()
            });
            rows.iter().try_for_each(|r| out(r))
        }
        Command::TasksThroughput {
            project,
            range,
            filter,
            json,
        } => {
            let project = project_for(&client, project, remember).await?;
            let t = client
                .request(x100_proto::TaskThroughput {
                    project,
                    range,
                    filter: *filter,
                })
                .await?;
            if json {
                let text = serde_json::to_string(&t).map_err(|e| Stop::Failed(e.to_string()))?;
                return out(&text);
            }
            x100_client::throughput::records(&t)
                .iter()
                .try_for_each(|r| out(r))
        }
        Command::Waiting => {
            client.hold_everything().await?;
            let open = x100_client::waiting::inbox(&client).await?;
            let rows = client.with_state(|s| {
                open.iter()
                    .map(|(id, w)| {
                        let p = s.projects.get(id);
                        format!(
                            "{id}\t{}\t{}\t{}\t{}",
                            field(&x100_client::waiting::place(p)),
                            x100_client::waiting::label(w),
                            words::moment(w.since),
                            field(&x100_client::waiting::title(p, &s.daemon, w)),
                        )
                    })
                    .collect::<Vec<_>>()
            });
            rows.iter().try_for_each(|r| out(r))
        }
        Command::Pause { project, pause } => {
            let id = project_for(&client, project, remember).await?;
            if pause {
                client
                    .request(x100_proto::PauseProject { project: id })
                    .await?;
                out(&format!("{id}\tpaused"))
            } else {
                client
                    .request(x100_proto::ResumeProject { project: id })
                    .await?;
                out(&format!("{id}\tresumed"))
            }
        }
        Command::Stop {
            project,
            target,
            again,
        } => {
            let id = project_for(&client, project, remember).await?;
            if again {
                client
                    .request(x100_proto::StartWorkAgain {
                        project: id,
                        target,
                    })
                    .await?;
                out(&format!("{id}\tstarted again"))
            } else {
                client
                    .request(x100_proto::StopWork {
                        project: id,
                        target,
                    })
                    .await?;
                out(&format!("{id}\tstopped"))
            }
        }
        Command::StopEverything => {
            client.request(x100_proto::StopEverything {}).await?;
            out("stopped everything; every project is paused")
        }
        Command::AfterMerge { project, what } => {
            let id = held_project(&client, project, remember).await?;
            after_merge(&client, id, what).await
        }
        Command::Pipeline { project, what } => {
            let id = held_project(&client, project, remember).await?;
            pipeline(&client, id, what).await
        }
        Command::Machines(what) => crate::machines::machines(&client, what).await,
        Command::Environments { project, what } => {
            let id = held_project(&client, project, remember).await?;
            crate::machines::environments(&client, id, what).await
        }
        Command::Skills {
            project,
            scope,
            what,
            json,
        } => skills(&client, remember, project, scope, what, json).await,
        Command::Log {
            project,
            last,
            raw,
            housekeeping,
            follow,
        } => {
            let id = held_project(&client, project, remember).await?;
            log(&client, id, last, raw, housekeeping, follow).await
        }
        Command::Chat {
            project,
            target,
            follow,
        } => {
            let id = held_project(&client, project, remember).await?;
            chat(&client, id, target, follow).await
        }
    }
}

struct Printer<'a> {
    until: Option<&'a str>,
}

impl Printer<'_> {
    fn line(&self, text: &str) -> Result<bool, Stop> {
        out(text)?;
        Ok(self.until.is_some_and(|u| text.contains(u)))
    }
}

async fn changed(
    changes: &mut tokio::sync::broadcast::Receiver<x100_client::Change>,
    deadline: Option<Instant>,
) -> Result<(), Stop> {
    let wait = Duration::from_secs(1);
    let wait = deadline.map_or(wait, |d| {
        d.saturating_duration_since(Instant::now()).min(wait)
    });
    let _ = tokio::time::timeout(wait, changes.recv()).await;
    if deadline.is_some_and(|d| Instant::now() >= d) {
        return Err(Stop::Timeout);
    }
    Ok(())
}

async fn log(
    client: &Client,
    id: ProjectId,
    last: Option<usize>,
    raw: bool,
    housekeeping: bool,
    follow: Follow,
) -> Result<(), Stop> {
    let deadline = follow
        .timeout_secs
        .map(|s| Instant::now() + Duration::from_secs(s));
    let printer = Printer {
        until: follow.until.as_deref(),
    };
    let mut files = Default::default();
    let mut changes = client.changes();
    let format = |events: &[_],
                  files: &mut _,
                  after: Option<x100_core::event::Seq>|
     -> Vec<(x100_core::event::Seq, String)> {
        client.with_state(|s| {
            let Some(p) = s.projects.get(&id) else {
                return Vec::new();
            };
            use x100_client::loglines::{LogLines, View, learn_file_names};
            learn_file_names(events, files);
            let mut lines = LogLines::default();
            lines.add_newer(
                events,
                &x100_client::wording::Names {
                    project: p,
                    daemon: &s.daemon,
                    files,
                },
            );
            lines
                .view(if raw {
                    View::Audit
                } else if housekeeping {
                    View::Housekeeping
                } else {
                    View::Compact
                })
                .into_iter()
                .rev()
                .filter(|r| Some(r.through) > after)
                .map(|r| {
                    (
                        r.seq,
                        format!(
                            "{}\t{}\t{}\t{}",
                            r.seq.0,
                            r.at,
                            field(&r.who),
                            field(&r.text)
                        ),
                    )
                })
                .collect()
        })
    };
    let mut newest = None;
    let mut before = None;
    let mut pages = Vec::new();
    let mut want = last.unwrap_or(usize::MAX);
    while want > 0 {
        let page = u32::try_from(want.min(logfeed::PAGE as usize)).unwrap_or(logfeed::PAGE);
        let mut events = client.read_events_before(id, before, page).await?;
        if events.is_empty() {
            break;
        }
        before = events.last().map(|e| e.seq);
        newest = newest.or(events.first().map(|e| e.seq));
        events.reverse();
        want = want.saturating_sub(events.len());
        let done = events.first().is_some_and(|e| e.seq.0 <= 1);
        pages.push(events);
        if done {
            break;
        }
    }
    let mut history: Vec<_> = pages.into_iter().rev().flatten().collect();
    for (_, line) in format(&history, &mut files, None) {
        if printer.line(&line)? {
            return Ok(());
        }
    }
    if !follow.follow {
        return if follow.until.is_some() {
            Err(Stop::Timeout)
        } else {
            Ok(())
        };
    }
    loop {
        let held = client.project(id).and_then(|p| p.seq());
        if held > newest {
            let events = client.read_events_after(id, newest, CATCH_UP).await?;
            let after = newest;
            newest = events.last().map(|e| e.seq).or(newest);
            history.extend(events);
            for (_, line) in format(&history, &mut files, after) {
                if printer.line(&line)? {
                    return Ok(());
                }
            }
            continue;
        }
        changed(&mut changes, deadline).await?;
    }
}

fn chat_line(p: &ProjectState, entry: &ChatEntry, target: Option<ChatTarget>) -> Option<String> {
    let conversation = match entry.item {
        ChatItem::Message(id) => p.message_target(id),
        ChatItem::Report { task, .. } => p.task_target(task),
    };
    if p.is_held_back(entry) || target.is_some_and(|t| t != conversation) {
        return None;
    }
    let tag = match (target, conversation) {
        (None, ChatTarget::Thread(root)) => format!("[{root}] "),
        _ => String::new(),
    };
    let (who, text) = match &entry.item {
        ChatItem::Message(id) => {
            let m = &p.message(*id)?.message;
            let who = match m.route {
                Route::BuilderToLead => "you",
                Route::DaemonToBuilder => "x100",
                _ => "lead",
            };
            (who, field(&m.body))
        }
        ChatItem::Report { task, report } => {
            let title = p.task(*task).map_or("a task", |t| t.task.title.as_str());
            (
                "lead",
                format!("Report on “{}”: {}", field(title), field(&report.summary)),
            )
        }
    };
    Some(format!("{}\t{who}\t{tag}{text}", entry.seq.0))
}

async fn chat(
    client: &Client,
    id: ProjectId,
    target: Option<ChatTarget>,
    follow: Follow,
) -> Result<(), Stop> {
    if let Some(ChatTarget::Thread(root)) = target
        && client
            .project(id)
            .is_none_or(|p| p.message_target(root) != ChatTarget::Thread(root))
    {
        return Err(Stop::Failed(format!(
            "no conversation {root} in project {id}"
        )));
    }
    let deadline = follow
        .timeout_secs
        .map(|s| Instant::now() + Duration::from_secs(s));
    let printer = Printer {
        until: follow.until.as_deref(),
    };
    let mut changes = client.changes();
    let mut seen = None;
    loop {
        let lines: Vec<String> = client.with_state(|s| {
            let Some(p) = s.projects.get(&id) else {
                return Vec::new();
            };
            let chat = p.chat();
            let start = chat.partition_point(|e| Some(e.seq) <= seen);
            seen = chat.last().map(|e| e.seq);
            chat[start..]
                .iter()
                .filter_map(|e| chat_line(p, e, target))
                .collect()
        });
        for line in lines {
            if printer.line(&line)? {
                return Ok(());
            }
        }
        if !follow.follow {
            return if follow.until.is_some() {
                Err(Stop::Timeout)
            } else {
                Ok(())
            };
        }
        changed(&mut changes, deadline).await?;
    }
}

async fn skills(
    client: &Client,
    remember: &Remember,
    project: Option<ProjectId>,
    scope: Option<x100_core::skill::SkillScope>,
    what: crate::args::SkillsCmd,
    json: bool,
) -> Result<(), Stop> {
    use crate::args::SkillsCmd;
    let resolved_project = match (project, scope) {
        (Some(p), _) => Some(project_for(client, Some(p), remember).await?),
        (None, Some(x100_core::skill::SkillScope::Project)) => {
            Some(project_for(client, None, remember).await?)
        }
        (None, _) => None,
    };
    match what {
        SkillsCmd::List => {
            let listed = client.list_skills(resolved_project, scope).await?;
            if json {
                let text = serde_json::to_string_pretty(&listed)
                    .map_err(|e| Stop::Failed(e.to_string()))?;
                return out(&text);
            }
            for s in listed.skills {
                let rev = s.revision.as_ref().map_or("-", |c| c.0.as_str());
                let shadow = if let Some(over) = s.shadows {
                    format!("shadows:{}", over.as_str())
                } else if s.shadowed {
                    "shadowed".into()
                } else {
                    "-".into()
                };
                out(&format!(
                    "{}\t{}\tv{}\t{rev}\t{shadow}\t{}",
                    s.name.0,
                    s.origin.as_str(),
                    s.version.0,
                    field(&s.description),
                ))?;
            }
            Ok(())
        }
        SkillsCmd::Read { name } => {
            let skill = client.read_skill(resolved_project, scope, name).await?;
            if json {
                let text = serde_json::to_string_pretty(&skill)
                    .map_err(|e| Stop::Failed(e.to_string()))?;
                return out(&text);
            }
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(skill.body.as_bytes())?;
            stdout.flush()?;
            Ok(())
        }
        SkillsCmd::Write {
            name,
            text,
            base_revision,
        } => {
            let scope = scope.ok_or_else(|| {
                Stop::Usage("skills write requires --scope library|project".into())
            })?;
            let body = message(text).await?;
            let written = client
                .write_skill(resolved_project, scope, name.clone(), body, base_revision)
                .await?;
            if json {
                let text = serde_json::to_string_pretty(&written)
                    .map_err(|e| Stop::Failed(e.to_string()))?;
                return out(&text);
            }
            out(&format!(
                "{}\tv{}\t{}",
                name.0, written.version.0, written.commit.0
            ))
        }
    }
}
