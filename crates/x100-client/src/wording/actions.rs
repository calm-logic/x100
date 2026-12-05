//! Wording for actions: what a request is, and each step an action goes through.

use x100_core::action::{
    ActionEvent, ActionKind, ClassifiedBy, Ended, Request, RoutineEgress, egress_phrase,
};
use x100_core::id::ActionId;
use x100_core::task::Verdict;
use x100_core::tool::{Delegated, Delegatee, Recipient, ToolCall};

use super::{Names, quote, snippet};
use crate::words;

/// What an action is, as a phrase that follows "wants to".
pub fn request(n: &Names, r: &Request) -> String {
    match r {
        Request::Tool { call, .. } => tool(n, call),
        Request::Command { command, .. } => format!("run {command}"),
        Request::Egress {
            host, method, path, ..
        } => format!("send {}", egress_phrase(method, host, path)),
        Request::Merge { task } => format!("merge the work on {}", n.task(*task)),
        Request::EnvironmentHttp(op) => format!(
            "make an HTTP request on {} ({:?})",
            op.environment, op.purpose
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
        ToolCall::Report { task, .. } => format!("report on {}", n.task(*task)),
        ToolCall::Message { to, .. } => match to {
            Recipient::Agent(a) => format!("message {}", n.agent(*a)),
            Recipient::Builder => "message the builder".into(),
        },
        ToolCall::Wait { .. } => "wait on its inbox".into(),
        ToolCall::Schedule { .. } => "schedule a job".into(),
        ToolCall::CancelJob { job } => format!("cancel {}", n.job(*job)),
        ToolCall::RaiseTask { title, .. } => format!("raise the task {}", quote(title)),
        ToolCall::SearchTasks { .. } => "search the tasks".into(),
        ToolCall::ReadTask { task } => format!("read the task {task}"),
        ToolCall::ReadMergeRequest { task, .. } => {
            format!("read the merge request of {}", n.task(*task))
        }
        ToolCall::CancelTask { task, .. } => format!("cancel {}", n.task(*task)),
        ToolCall::ReassignTask { task, to } => {
            format!("give {} to {}", n.task(*task), n.agent(*to))
        }
        ToolCall::StartTask { task } => format!("start {}", n.task(*task)),
        ToolCall::Comment { on, .. } => match on {
            x100_core::comment::Target::Task(t) => format!("comment on {}", n.task(*t)),
            x100_core::comment::Target::File(f) => format!("comment on {}", n.file(*f)),
            x100_core::comment::Target::SpecItem { spec, item } => format!(
                "comment on {} item {}",
                words::spec_abbreviation(*spec),
                quote(item)
            ),
            x100_core::comment::Target::Spec(s) => {
                format!("comment on specification {}", n.spec_entity(*s))
            }
        },
        ToolCall::UpdateTask { task, .. } => format!("update {}", n.task(*task)),
        ToolCall::SetTaskSize { task, size, .. } => {
            format!("set the size of {} to {}", n.task(*task), size.words())
        }
        ToolCall::ReadSpec { spec } => {
            format!("read the {}", words::spec_name(*spec).to_lowercase())
        }
        ToolCall::WriteSpec { spec, .. } => {
            format!("write the {}", words::spec_name(*spec).to_lowercase())
        }
        ToolCall::ReadFile { file } => format!("read the file {}", n.file(*file)),
        ToolCall::AddFile { name, .. } => format!("add the file {name}"),
        ToolCall::SetPreview { url } => format!("set the preview address to {url}"),
        ToolCall::SetUpProject { name, .. } => format!("set the project up as {}", quote(name)),
        ToolCall::InitializeProject {} => "initialize the project".into(),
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
        ToolCall::CreateWorker { role, manager, .. } => {
            let kind = if *manager { "manager" } else { "worker" };
            format!("create {kind} {}", quote(role))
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
        ToolCall::ListSpecDocs {} => "list specification documents".into(),
        ToolCall::ReadSpecDoc { doc } => {
            format!("read specification document {}", n.spec_doc(*doc))
        }
        ToolCall::WriteSpecDoc { title, .. } => {
            format!("write specification document {}", quote(title))
        }
        ToolCall::DeleteSpecDoc { doc } => {
            format!("delete specification document {}", n.spec_doc(*doc))
        }
        ToolCall::UpsertSpec { title, .. } => format!("write specification {}", quote(title)),
        ToolCall::DeleteSpec { spec } => {
            format!("delete specification {}", n.spec_entity(*spec))
        }
        ToolCall::ReorderSpecs { doc, .. } => {
            format!("reorder specifications in {}", n.spec_doc(*doc))
        }
        ToolCall::ListCodebases {} => "list the project's codebases".into(),
        ToolCall::AddCodebase { name, .. } => format!("add codebase {}", quote(name)),
        ToolCall::Environments {} => "list environments available to this run".into(),
        ToolCall::EnvHttp(_) => "make an environment HTTP request".into(),
        ToolCall::ListEnvironments {} => "list the project's environments".into(),
        ToolCall::UpsertEnvironment { name, .. } => format!("update environment {}", quote(name)),
        ToolCall::AddEvidence { task, .. } => format!("attach evidence to {}", n.task(*task)),
        ToolCall::ClassifyBatch { items, .. } => {
            format!("classify {} item(s) with the decision model", items.len())
        }
        ToolCall::LoadSkill { skill } => format!("load the skill {}", skill.name.0),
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
        ToolCall::Remember { note, .. } => format!("write the memory note {}", note.0),
        ToolCall::ScratchWrite { text, .. } => {
            format!("note in its scratchpad: {}", quote(text))
        }
        ToolCall::ScratchUpdate { entry, .. } => format!("update scratchpad entry {entry}"),
        ToolCall::ScratchPrune { entries, agent } => match agent {
            Some(a) => format!(
                "prune {} scratchpad entries of {}",
                entries.len(),
                n.agent(*a)
            ),
            None => format!("prune {} of its scratchpad entries", entries.len()),
        },
        ToolCall::Promote {
            agent, entry, note, ..
        } => format!(
            "promote scratchpad entry {entry} of {} to the memory note {}",
            n.agent(*agent),
            note.0
        ),
        ToolCall::ReadNote { note } => format!("read the memory note {}", note.0),
        ToolCall::SearchNotes { query } => format!("search its notes for {}", quote(query)),
        ToolCall::SearchLog { query, .. } => format!("search the log for {}", quote(query)),
        ToolCall::Thread { .. } => "search or read a thread".into(),
        ToolCall::FormTeam { leads } => format!("form a team of {} leads", leads.len()),
        ToolCall::SetEffort { agent, .. } => format!("change {}'s effort range", n.agent(*agent)),
        ToolCall::SetBudget { lead, budget } => {
            format!(
                "set {}'s budget to {}",
                n.agent(*lead),
                words::money(*budget)
            )
        }
        ToolCall::ReadLog { .. } => "read the log".into(),
        ToolCall::ReadMemories { agent } => format!("read {}'s memories", n.agent(*agent)),
        ToolCall::ProposeChange(p) => {
            let what = match p {
                x100_core::tool::Proposal::Memory { change, .. } => match change {
                    x100_core::memory::MemoryChange::EditSkill { skill, .. } => {
                        format!("propose an edit to skill {}", skill.name.0)
                    }
                    x100_core::memory::MemoryChange::NewSkill { skill, .. } => {
                        format!("propose a new skill {}", skill.name.0)
                    }
                    x100_core::memory::MemoryChange::CompactMemory { agent, .. } => {
                        format!("propose compacting {}'s memory", n.agent(*agent))
                    }
                },
                x100_core::tool::Proposal::Correction { agent, note, .. } => {
                    format!("correct {}'s note {}", n.agent(*agent), note.0)
                }
                x100_core::tool::Proposal::Team { changes, .. } => {
                    let summary = changes
                        .iter()
                        .map(|c| team_change_short(n, c))
                        .collect::<Vec<_>>()
                        .join(", ");
                    if summary.is_empty() {
                        "propose a change to the team".into()
                    } else {
                        format!("propose a change to the team: {summary}")
                    }
                }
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

fn team_change_short(n: &Names, change: &x100_core::team::TeamChange) -> String {
    use x100_core::team::TeamChange as C;
    match change {
        C::AddLead(lead) => {
            format!("add lead {} ({})", lead.role, words::money(lead.budget))
        }
        C::Fold { lead, into } => format!("fold {} into {}", n.agent(*lead), n.agent(*into)),
        C::Promote { worker, budget, .. } => {
            format!(
                "promote {} to lead ({})",
                n.agent(*worker),
                words::money(*budget)
            )
        }
        C::Retire { agent } => format!("retire {}", n.agent(*agent)),
        C::Charter { agent, .. } => format!("rewrite {}'s charter", n.agent(*agent)),
    }
}

/// Concise detail lines explaining what a held action will actually change, shown beneath its
/// headline so the builder can decide without guessing.
pub fn request_details(n: &Names, r: &Request) -> Vec<String> {
    if let Request::EnvironmentHttp(op) = r {
        return op
            .request
            .as_ref()
            .map(|request| {
                serde_json::to_string_pretty(request)
                    .expect("the request view serializes")
                    .lines()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
    }
    let Request::Tool { call, .. } = r else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    match call {
        ToolCall::ProposeChange(x100_core::tool::Proposal::Team {
            changes, telemetry, ..
        }) => {
            for change in changes {
                match change {
                    x100_core::team::TeamChange::AddLead(lead) => {
                        let parts = [
                            format!("Add lead {}", lead.role),
                            format!("budget {}", words::money(lead.budget)),
                            format!(
                                "effort {} to {}",
                                words::effort(lead.effort.min()),
                                words::effort(lead.effort.max())
                            ),
                        ];
                        lines.push(parts.join(" \u{b7} "));
                        let charter = clip_detail(&lead.charter, 200);
                        if !charter.is_empty() {
                            lines.push(format!("Charter: {charter}"));
                        }
                    }
                    x100_core::team::TeamChange::Promote {
                        worker,
                        effort,
                        budget,
                    } => {
                        lines.push(format!(
                            "Promote {} to lead \u{b7} budget {} \u{b7} effort {} to {}",
                            n.agent(*worker),
                            words::money(*budget),
                            words::effort(effort.min()),
                            words::effort(effort.max()),
                        ));
                    }
                    x100_core::team::TeamChange::Fold { lead, into } => {
                        lines.push(format!("Fold {} into {}", n.agent(*lead), n.agent(*into)));
                    }
                    x100_core::team::TeamChange::Retire { agent } => {
                        lines.push(format!("Retire {}", n.agent(*agent)));
                    }
                    x100_core::team::TeamChange::Charter { agent, charter } => {
                        lines.push(format!(
                            "Rewrite {}'s charter: {}",
                            n.agent(*agent),
                            clip_detail(charter, 220)
                        ));
                    }
                }
            }
            let reason = clip_detail(telemetry, 240);
            if !reason.is_empty() {
                lines.push(format!("Reason: {reason}"));
            }
        }
        ToolCall::FormTeam { leads } => {
            for lead in leads {
                let parts = [
                    format!("Lead {}", lead.role),
                    format!("budget {}", words::money(lead.budget)),
                    format!(
                        "effort {} to {}",
                        words::effort(lead.effort.min()),
                        words::effort(lead.effort.max())
                    ),
                ];
                lines.push(parts.join(" \u{b7} "));
                let charter = clip_detail(&lead.charter, 180);
                if !charter.is_empty() {
                    lines.push(format!("Charter: {charter}"));
                }
            }
        }
        ToolCall::Delegate {
            to, task, effort, ..
        } => {
            match to {
                Delegatee::Child(agent) => {
                    lines.push(format!(
                        "To {} \u{b7} effort {}",
                        n.agent(*agent),
                        words::effort(*effort)
                    ));
                }
                Delegatee::NewWorker { role, charter, .. } => {
                    let parts = [
                        format!("New worker {role}"),
                        format!("effort {}", words::effort(*effort)),
                    ];
                    lines.push(parts.join(" \u{b7} "));
                    let charter = clip_detail(charter, 180);
                    if !charter.is_empty() {
                        lines.push(format!("Charter: {charter}"));
                    }
                }
            }
            if let Delegated::New { ask, .. } = task {
                let ask = clip_detail(ask, 200);
                if !ask.is_empty() {
                    lines.push(format!("Ask: {ask}"));
                }
            }
        }
        ToolCall::SetEffort { agent, range } => {
            lines.push(format!(
                "{}: {} to {}",
                n.agent(*agent),
                words::effort(range.min()),
                words::effort(range.max())
            ));
        }
        ToolCall::Schedule { when, does } => {
            let cadence = match when {
                x100_core::job::Schedule::Once { .. } => "Once".to_owned(),
                x100_core::job::Schedule::Every { every, .. } => {
                    format!("Every {}s", every.get().as_secs())
                }
            };
            let action = match does {
                x100_core::tool::JobRequest::Wake { agent, note } => {
                    format!("wake {}: {}", n.agent(*agent), clip_detail(note, 180))
                }
                x100_core::tool::JobRequest::Delegate {
                    to, title, effort, ..
                } => format!(
                    "delegate {} to {} ({})",
                    quote(title),
                    n.agent(*to),
                    words::effort(*effort)
                ),
            };
            lines.push(format!("{cadence} \u{b7} {action}"));
        }
        _ => {}
    }
    lines
}

fn clip_detail(s: &str, max_chars: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}\u{2026}", flat[..end].trim_end()),
        None => flat,
    }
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
        A::Refused { error } => format!("Refused: {what}. {}", snippet(error)),
    }
}

/// One line for a routine request out: what was sent, the rule that let it through and how it
/// ended, which the step-by-step record says in four.
pub(super) fn routine_egress(r: &RoutineEgress) -> String {
    let sent = format!(
        "Sent {}, let through at low risk by rule",
        egress_phrase(&r.method, &r.host, &r.path)
    );
    match &r.ended {
        Ended::CarriedOut => format!("{sent}. {}", r.why),
        Ended::Failed { error } => format!("{sent}, and it failed: {}. {}", snippet(error), r.why),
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
        ActionKind::TeamChange => "a team change",
        ActionKind::TeamChangeByChief => "the chief's own team change",
        ActionKind::Merge => "a merge",
        ActionKind::PathAccess => "a request for a path",
        ActionKind::Other => "something else",
    }
}
