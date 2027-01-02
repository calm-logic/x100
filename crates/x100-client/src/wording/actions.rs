use x100_core::action::{
    ActionEvent, ActionKind, ClassifiedBy, Ended, Request, RoutineEgress, egress_phrase, leads_to,
};
use x100_core::comment::Target;
use x100_core::environment::remote::{RemoteResult, RemoteStream};
use x100_core::id::ActionId;
use x100_core::task::Verdict;
use x100_core::tool::{Delegated, Recipient, TaskOp, ToolCall};

use super::{Names, quote, snippet};
use crate::words;

pub fn request(n: &Names, r: &Request) -> String {
    match r {
        Request::Tool { call, .. } => tool(n, call),
        Request::Command { command, .. } => format!("run {command}"),
        Request::Egress {
            host,
            method,
            path,
            private,
            ..
        } => format!(
            "send {}{}",
            egress_phrase(method, host, path),
            leads_to(host, private)
        ),
        Request::Merge { run, task } => format!("merge the work on {}", n.work(*run, *task)),
        Request::EnvironmentHttp(op) => format!(
            "make an HTTP request on {} ({:?})",
            op.environment, op.purpose
        ),
        Request::Remote(op) => format!(
            "run a command on {} ({}), starting in {}",
            op.machine_name,
            words::purpose(op.purpose),
            op.place()
        ),
    }
}

fn tool(n: &Names, call: &ToolCall) -> String {
    match call {
        ToolCall::Delegate { task, .. } => match task {
            Delegated::New { title, .. } => format!("delegate {}", quote(title)),
            Delegated::Raised(id) => format!("delegate {}", n.task(*id)),
            Delegated::Held(id) => format!("hand on {}", n.task(*id)),
        },
        ToolCall::Review { task, verdict } => format!(
            "{} the work on {}",
            match verdict {
                Verdict::Accept => "accept",
                Verdict::SendBack { .. } => "send back",
                Verdict::Discard { .. } => "discard",
            },
            n.task(*task)
        ),
        ToolCall::CannotSee { task, .. } => {
            format!("tell you it cannot see the work on {}", n.task(*task))
        }
        ToolCall::Report { task, .. } => format!("report on {}", n.task(*task)),
        ToolCall::Land { title, .. } => format!("land its own work, {}", quote(title)),
        ToolCall::Message { to, .. } => {
            let Recipient::Agent(a) = to;
            format!("message {}", n.agent(*a))
        }
        ToolCall::Wait { .. } => "wait on its inbox".into(),
        ToolCall::Schedule { .. } => "schedule a job".into(),
        ToolCall::CancelJob { job } => format!("cancel {}", n.job(*job)),
        ToolCall::Task(TaskOp::Raise { title, .. }) => format!("raise the task {}", quote(title)),
        ToolCall::Task(TaskOp::Search(_)) => "search the tasks".into(),
        ToolCall::Task(TaskOp::Read { task }) => format!("read the task {task}"),
        ToolCall::ReadMergeRequest { task, .. } => {
            format!("read the merge request of {}", n.task(*task))
        }
        ToolCall::Task(TaskOp::Cancel { task, .. }) => format!("cancel {}", n.task(*task)),
        ToolCall::Ask { .. } => "ask you to decide".into(),
        ToolCall::StartThread { title, .. } => {
            format!("start a chat thread about {}", quote(title))
        }
        ToolCall::Comment { on, .. } => match on {
            Target::Task(t) => format!("comment on {}", n.task(*t)),
            Target::File(f) => format!("comment on {}", n.file(*f)),
        },
        ToolCall::Task(TaskOp::Update { task, .. }) => format!("update {}", n.task(*task)),
        ToolCall::Task(TaskOp::Size { task, size, .. }) => {
            format!("set the size of {} to {}", n.task(*task), size.words())
        }
        ToolCall::ReadFile { file } => format!("read the file {}", n.file(*file)),
        ToolCall::AddFile { name, .. } => format!("add the file {name}"),
        ToolCall::SetPreview { url } => format!("set the preview address to {url}"),
        ToolCall::ListIntegrations {} => "list the integrations".into(),
        ToolCall::LinkProject {
            homebox_project, ..
        } => format!(
            "link the project to the Homebox project {}",
            quote(homebox_project)
        ),
        ToolCall::UpsertHomebox { environment } => match environment {
            Some(env) => format!("upsert the project in Homebox ({env}) and read its URLs"),
            None => "upsert the project in Homebox and read its remote URLs".into(),
        },
        ToolCall::Deploy { environment } => match environment {
            Some(env) => format!("deploy the project through Homebox to {env}"),
            None => "deploy the project through Homebox".into(),
        },
        ToolCall::RequestAccess {
            path,
            access,
            reason,
            found,
        } => {
            let at = found
                .as_ref()
                .map_or_else(|| path.clone(), x100_core::access::Found::words);
            format!(
                "see {at} {} in every sandbox of the project, because {}",
                access.words(),
                quote(reason)
            )
        }
        ToolCall::ListSecrets {} => "list placeholder secret references".into(),
        ToolCall::UpdateProjectSettings {
            remote_repo: Some(on),
            ..
        } => {
            if *on {
                "enable remote repository sync (auto-pull and push)".into()
            } else {
                "disable remote repository sync".into()
            }
        }
        ToolCall::UpdateProjectSettings { .. } => "update operational project settings".into(),
        ToolCall::OtherAgents {} => "list the agents of other projects".into(),
        ToolCall::ListCodebases {} => "list the project's codebases".into(),
        ToolCall::AddCodebase { name, .. } => format!("add codebase {}", quote(name)),
        ToolCall::Environments {} => "list environments available to this run".into(),
        ToolCall::EnvHttp(_) => "make an environment HTTP request".into(),
        ToolCall::RemoteRun(input) => format!("run a command on {}", quote(&input.environment)),
        ToolCall::RemoteStatus { .. } => "look at its commands on other machines".into(),
        ToolCall::RemoteStop { operation } => format!("stop {}", n.action(*operation)),
        ToolCall::ListEnvironments {} => "list the project's environments".into(),
        ToolCall::UpsertEnvironment { name, .. } => format!("update environment {}", quote(name)),
        ToolCall::AddEvidence { task, .. } => format!("attach evidence to {}", n.task(*task)),
        ToolCall::ClassifyBatch { items, .. } => {
            format!("classify {} item(s) with the decision model", items.len())
        }
        ToolCall::LoadSkill { name } => format!("load the skill {}", name.0),
        ToolCall::StartProcess {
            command,
            port: None,
            ..
        } => format!("start {command}"),
        ToolCall::StartProcess {
            command,
            port: Some(port),
            ..
        } => format!("start {command} and open its port {port} to this machine"),
        ToolCall::StopProcess { name } => format!("stop {}", name.0),
        ToolCall::RecordEvidence { task, target, .. } => {
            format!("record {} running at {}", n.task(*task), target.shown())
        }
        ToolCall::SearchLog { query, .. } => format!("search the log for {}", quote(query)),
        ToolCall::Thread { .. } => "search or read a thread".into(),
        ToolCall::ReadLog { .. } => "read the log".into(),
        ToolCall::ProposeChange(p) => {
            let what = match p {
                x100_core::tool::Proposal::Skill { change, .. } => match change {
                    x100_core::skill::SkillChange::EditSkill { name, .. } => {
                        format!("propose an edit to skill {}", name.0)
                    }
                    x100_core::skill::SkillChange::NewSkill { name, .. } => {
                        format!("propose a new skill {}", name.0)
                    }
                },
            };
            match p.signals() {
                [] => what,
                cited => format!(
                    "{what}, citing {}",
                    cited
                        .iter()
                        .map(|q| format!("#{}", q.0))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            }
        }
    }
}

pub fn request_details(n: &Names, r: &Request) -> Vec<String> {
    if let Request::EnvironmentHttp(op) = r {
        return op
            .approval_view()
            .map(|request| {
                serde_json::to_string_pretty(request)
                    .expect("the request view serializes")
                    .lines()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
    }
    if let Request::Remote(op) = r {
        return op.command.lines().map(str::to_owned).collect();
    }
    let Request::Tool { call, .. } = r else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    match call {
        ToolCall::StartThread { body, .. } | ToolCall::Message { body, .. } => {
            lines.extend(whole("", body));
        }
        ToolCall::Delegate {
            name, task, effort, ..
        } => {
            lines.push(format!(
                "To {} \u{b7} effort {}",
                name.as_deref().unwrap_or("a new agent"),
                words::effort(*effort)
            ));
            if let Delegated::New { ask, .. } = task {
                lines.extend(asked(ask));
            }
        }
        ToolCall::Schedule { when, does } => {
            let cadence = match when {
                x100_core::job::Schedule::Once { .. } => "Once".to_owned(),
                x100_core::job::Schedule::Every { every, .. } => {
                    format!("Every {}s", every.get().as_secs())
                }
            };
            match does {
                x100_core::tool::JobRequest::Wake { agent, note } => {
                    let wakes = format!("{cadence} \u{b7} wake {}: ", n.agent(*agent));
                    lines.extend(whole(&wakes, note));
                }
                x100_core::tool::JobRequest::Delegate {
                    name,
                    title,
                    ask,
                    effort,
                    ..
                } => {
                    lines.push(format!(
                        "{cadence} \u{b7} delegate {} to {} ({})",
                        quote(title),
                        name.as_deref().unwrap_or("a new agent"),
                        words::effort(*effort)
                    ));
                    lines.extend(asked(ask));
                }
            }
        }
        _ => {}
    }
    lines
}

fn asked(ask: &str) -> Vec<String> {
    if ask.trim().is_empty() {
        return Vec::new();
    }
    whole("Ask: ", ask)
}

fn whole(before: &str, text: &str) -> Vec<String> {
    format!("{before}{}", text.trim())
        .lines()
        .map(str::to_owned)
        .collect()
}

pub(super) fn action_event(n: &Names, action: ActionId, event: &ActionEvent) -> String {
    use ActionEvent as A;
    let what = n.action(action);
    match event {
        A::Classified(c) => format!(
            "Rated as {} ({}), by {}: {what}. {}",
            kind(c.kind),
            words::risk(c.risk).to_lowercase(),
            match c.by {
                ClassifiedBy::Rules => "rule",
                ClassifiedBy::Classifier(_) => "classifier",
            },
            c.why
        ),
        A::Allowed => format!("Let through: {what}"),
        A::Held => format!("Held for the builder: {what}"),
        A::Approved => format!("The builder approved: {what}"),
        A::Denied => format!("The builder denied: {what}"),
        A::CarriedOut => format!("Carried out: {what}"),
        A::Failed { error } => format!("Failed: {what}. {}", snippet(error)),
        A::NotSent { why } => format!("Not sent: {what}, as {}.", snippet(why)),
        A::Refused { error } => format!("Refused: {what}. {}", snippet(error)),
    }
}

pub(super) fn remote_end(result: &RemoteResult) -> String {
    let Some(output) = &result.output else {
        return result.words();
    };
    let stream =
        |name: &str, s: &RemoteStream| format!("{name} {} bytes, SHA-256 {}", s.bytes, s.sha256);
    format!(
        "{}. {}; {}",
        result.words(),
        stream("Output", &output.stdout),
        stream("errors", &output.stderr)
    )
}

pub(super) fn routine_egress(r: &RoutineEgress) -> String {
    let what = egress_phrase(&r.method, &r.host, &r.path);
    let sent = format!("Sent {what}, let through at low risk by rule");
    match &r.ended {
        Ended::CarriedOut => format!("{sent}. {}", r.why),
        Ended::Failed { error } => format!("{sent}, and it failed: {}. {}", snippet(error), r.why),
        Ended::NotSent { why } => format!("Not sent: {what}, as {}.", snippet(why)),
    }
}

pub fn kind(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::DeleteData => "deleting data",
        ActionKind::DeployToProduction => "a deploy to production",
        ActionKind::Spend => "spending",
        ActionKind::SendOutside => "sending something outside",
        ActionKind::ChangeCredentials => "a credentials change",
        ActionKind::ForcePush => "a force push",
        ActionKind::Merge => "a merge",
        ActionKind::PathAccess => "a request for a path",
        ActionKind::Other => "something else",
    }
}
