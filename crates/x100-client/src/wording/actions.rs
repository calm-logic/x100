use x100_core::action::{
    ActionEvent, ActionKind, ClassifiedBy, Ended, Request, RoutineEgress, egress_phrase, leads_to,
};
use x100_core::comment::Target;
use x100_core::environment::remote::{RemoteResult, RemoteStream};
use x100_core::environment::{EnvironmentKind, EnvironmentStatus};
use x100_core::evidence::Step;
use x100_core::id::{ActionId, FileId};
use x100_core::job::Schedule;
use x100_core::skill::SkillChange;
use x100_core::task::Verdict;
use x100_core::tool::{AgentOutcome, Delegated, JobRequest, Proposal, Recipient, TaskOp, ToolCall};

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
    match r {
        Request::Tool { call, .. } => tool_details(n, call),
        _ => Vec::new(),
    }
}

fn tool_details(n: &Names, call: &ToolCall) -> Vec<String> {
    match call {
        ToolCall::StartThread { body, .. } => whole("", body),
        ToolCall::Message {
            body, attachments, ..
        } => [whole("", body), attached(n, attachments)].concat(),
        ToolCall::Comment {
            text, attachments, ..
        } => [whole("", text), attached(n, attachments)].concat(),
        ToolCall::Delegate {
            name, task, effort, ..
        } => {
            let to = format!(
                "To {} \u{b7} effort {}",
                name.as_deref().unwrap_or("a new agent"),
                words::effort(*effort)
            );
            match task {
                Delegated::New {
                    ask, attachments, ..
                } => [vec![to], whole("Ask: ", ask), attached(n, attachments)].concat(),
                Delegated::Raised(_) | Delegated::Held(_) => vec![to],
            }
        }
        ToolCall::Schedule { when, does } => scheduled(n, when, does),
        ToolCall::Review { verdict, .. } => match verdict {
            Verdict::Accept => Vec::new(),
            Verdict::SendBack { note, .. } => whole("", note),
            Verdict::Discard { reason } => whole("", reason),
        },
        ToolCall::CannotSee { what, .. } => whole("", what),
        ToolCall::Report {
            outcome,
            summary,
            no_evidence,
            evidence,
            coverage,
            ..
        } => {
            let mut lines = match outcome {
                AgentOutcome::Completed => Vec::new(),
                AgentOutcome::Failed { reason } => whole("Failed: ", reason),
            };
            lines.extend(whole("", summary));
            lines.extend(given("No evidence: ", no_evidence));
            lines.extend(
                evidence
                    .iter()
                    .flat_map(|e| whole("Evidence: ", &e.summary)),
            );
            for c in coverage {
                let met = if c.met { "Met" } else { "Not met" };
                lines.extend(whole(&format!("{met}: "), &c.requirement));
                lines.extend(whole("", &c.how));
            }
            lines
        }
        ToolCall::Land { summary, paths, .. } => [whole("", summary), paths.clone()].concat(),
        ToolCall::RecordEvidence { steps, .. } => steps.iter().map(Step::describe).collect(),
        ToolCall::Task(op) => match op {
            TaskOp::Raise {
                ask, attachments, ..
            } => [whole("Ask: ", ask), attached(n, attachments)].concat(),
            TaskOp::Cancel { reason, .. } => whole("", reason),
            TaskOp::Size { why, .. } => whole("", why),
            TaskOp::Update {
                progress,
                effort,
                specs,
                ..
            } => {
                let mut lines = Vec::new();
                if let Some(progress) = progress {
                    lines.extend(whole("", &progress.note));
                }
                if let Some(effort) = effort {
                    lines.push(format!("Effort: {}", words::effort(*effort)));
                }
                let specs = specs.iter().flatten();
                lines.extend(specs.map(|s| format!("Spec: {}", s.as_str())));
                lines
            }
            TaskOp::Read { .. } | TaskOp::Search(_) => Vec::new(),
        },
        ToolCall::Ask { text, options, .. } => {
            let options = options
                .iter()
                .flat_map(|o| whole(&format!("{}: ", o.label), &o.description));
            whole("", text).into_iter().chain(options).collect()
        }
        ToolCall::ProposeChange(Proposal::Skill { change, .. }) => match change {
            SkillChange::EditSkill { body, .. } | SkillChange::NewSkill { body, .. } => {
                whole("", body)
            }
        },
        ToolCall::LinkProject { environment, .. } => given("Environment: ", environment),
        ToolCall::UpdateProjectSettings {
            name,
            intent,
            preview,
            remote_repo: _,
        } => [
            given("Name: ", name),
            given("Intent: ", intent),
            given("Preview address: ", preview),
        ]
        .concat(),
        ToolCall::AddCodebase {
            path,
            default_branch,
            repository,
            ..
        } => [
            whole("Path: ", path),
            given("Repository: ", repository),
            given("Default branch: ", default_branch),
        ]
        .concat(),
        ToolCall::UpsertEnvironment {
            kind,
            purpose,
            url,
            status,
            ..
        } => {
            let failed = match status {
                EnvironmentStatus::Failed { reason } => whole("Failed: ", reason),
                _ => Vec::new(),
            };
            let purpose = whole("Purpose: ", words::purpose(*purpose));
            [purpose, place(kind), given("Address: ", url), failed].concat()
        }
        ToolCall::Wait { progress, .. } => whole("", &progress.note),
        ToolCall::AddEvidence { summary, .. } => whole("", summary),
        ToolCall::ClassifyBatch {
            question,
            options,
            items,
        } => {
            let options = options
                .iter()
                .flat_map(|o| whole(&format!("{}: ", o.name), &o.description));
            let items = items.iter().flat_map(|i| whole("Item: ", i));
            whole("", question)
                .into_iter()
                .chain(options)
                .chain(items)
                .collect()
        }
        ToolCall::RemoteRun(input) => whole("", &input.command),
        ToolCall::ReadMergeRequest { .. }
        | ToolCall::CancelJob { .. }
        | ToolCall::ReadFile { .. }
        | ToolCall::AddFile { .. }
        | ToolCall::SetPreview { .. }
        | ToolCall::LoadSkill { .. }
        | ToolCall::StartProcess { .. }
        | ToolCall::StopProcess { .. }
        | ToolCall::SearchLog { .. }
        | ToolCall::Thread { .. }
        | ToolCall::ReadLog { .. }
        | ToolCall::ListIntegrations {}
        | ToolCall::UpsertHomebox { .. }
        | ToolCall::Deploy { .. }
        | ToolCall::RequestAccess { .. }
        | ToolCall::ListSecrets {}
        | ToolCall::ListCodebases {}
        | ToolCall::ListEnvironments {}
        | ToolCall::Environments {}
        | ToolCall::OtherAgents {}
        | ToolCall::EnvHttp(_)
        | ToolCall::RemoteStatus { .. }
        | ToolCall::RemoteStop { .. } => Vec::new(),
    }
}

fn place(kind: &EnvironmentKind) -> Vec<String> {
    match kind {
        EnvironmentKind::Local { workdir, .. } => workdir
            .iter()
            .map(|dir| format!("Folder: {}", dir.display()))
            .collect(),
        EnvironmentKind::Machine { workdir, .. } => whole("Folder on another machine: ", workdir),
        EnvironmentKind::Homebox {
            project_name,
            environment,
            ..
        } => whole(
            "Homebox project: ",
            &format!("{project_name} ({environment})"),
        ),
    }
}

fn scheduled(n: &Names, when: &Schedule, does: &JobRequest) -> Vec<String> {
    let cadence = match when {
        Schedule::Once { .. } => "Once".to_owned(),
        Schedule::Every { every, .. } => format!("Every {}s", every.get().as_secs()),
    };
    match does {
        JobRequest::Wake { agent, note } => whole(
            &format!("{cadence} \u{b7} wake {}: ", n.agent(*agent)),
            note,
        ),
        JobRequest::Delegate {
            name,
            title,
            ask,
            effort,
            ..
        } => {
            let to = format!(
                "{cadence} \u{b7} delegate {} to {} ({})",
                quote(title),
                name.as_deref().unwrap_or("a new agent"),
                words::effort(*effort)
            );
            [vec![to], whole("Ask: ", ask)].concat()
        }
    }
}

fn attached(n: &Names, files: &[FileId]) -> Vec<String> {
    files
        .iter()
        .map(|f| format!("Attached: {}", n.file(*f)))
        .collect()
}

fn given(before: &str, text: &Option<String>) -> Vec<String> {
    text.as_deref().map_or_else(Vec::new, |t| whole(before, t))
}

fn whole(before: &str, text: &str) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    format!("{before}{text}")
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
