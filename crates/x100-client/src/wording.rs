use std::collections::HashMap;

use x100_core::action::{Action, Classification, ClassifiedBy, Decision, Request, egress_phrase};
use x100_core::agent::AgentEvent;
use x100_core::comment::{Comment, Target};
use x100_core::credential::{UseOutcome, Via};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{
    ActionId, AgentId, BranchId, CodebaseId, EnvironmentId, EvidenceId, FileId, JobId, RunId,
    TaskId,
};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobEvent, Schedule};
use x100_core::ledger::ChargeSource;
use x100_core::party::{Actor, Party};
use x100_core::process::ProcessEnd;
use x100_core::run::{Lease, LeaseGrant, LeaseStart, RoomWait, RunEvent};
use x100_core::stuck::StuckWork;
use x100_core::task::Opening;
use x100_core::time::Timestamp;
use x100_core::wait::WaitEnd;

mod actions;
mod leases;
mod project;
mod tasks;

pub use actions::{kind, request, request_details};

use crate::words;
use actions::{action_event, remote_end, routine_egress};
pub use leases::incompatible;
pub(crate) use leases::{failure, planned, retired, stop_reason};
use leases::{handoff, lease_event, one_off};
pub use project::job;
use project::{opened, setting};
use tasks::task_event;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub who: String,
    pub text: String,
}

pub struct Names<'a> {
    pub project: &'a ProjectState,
    pub daemon: &'a DaemonState,
    pub files: &'a HashMap<FileId, String>,
}

impl Names<'_> {
    pub(crate) fn stopped(&self, target: x100_core::control::StopTarget) -> String {
        match target {
            x100_core::control::StopTarget::Task(t) => self.task(t),
            x100_core::control::StopTarget::Agent(a) => format!("{} and its work", self.agent(a)),
        }
    }

    pub(crate) fn agent(&self, id: AgentId) -> String {
        self.project
            .agent(id)
            .map_or_else(|| "an agent".into(), |a| a.name.clone())
    }

    pub(crate) fn task(&self, id: TaskId) -> String {
        self.project.task(id).map_or_else(
            || "a task".into(),
            |t| format!("\u{201c}{}\u{201d}", t.task.title),
        )
    }

    pub(crate) fn work(&self, run: RunId, task: Option<TaskId>) -> String {
        match task {
            Some(t) => self.task(t),
            None => format!("{}'s run", self.run_agent(run)),
        }
    }

    fn file(&self, id: FileId) -> String {
        self.project
            .file(id)
            .map(|f| f.file.name.clone())
            .or_else(|| self.files.get(&id).cloned())
            .unwrap_or_else(|| "a file".into())
    }

    fn run_agent(&self, id: RunId) -> String {
        self.project
            .run(id)
            .map_or_else(|| "an agent".into(), |r| self.agent(r.run.agent))
    }

    fn lease_agent(&self, id: Lease) -> String {
        self.project
            .lease(id)
            .map_or_else(|| "an agent".into(), |d| self.agent(d.run.agent))
    }

    fn lease(&self, id: Lease) -> String {
        self.project.lease(id).map_or_else(
            || "a connection".into(),
            |d| {
                format!(
                    "{} \u{b7} {}",
                    words::harness(self.daemon, d.grant.harness),
                    d.grant.model.0
                )
            },
        )
    }

    fn party(&self, party: Party) -> String {
        match party {
            Party::Builder => "the builder".into(),
            Party::Agent(a) => self.agent(a),
        }
    }

    fn job(&self, id: JobId) -> String {
        match self.project.job(id).map(|j| &j.job.does) {
            Some(does) => job(self, does),
            None => "a job".into(),
        }
    }

    pub(crate) fn action(&self, id: ActionId) -> String {
        self.project
            .action(id)
            .map_or_else(|| "an action".into(), |a| request(self, &a.action.request))
    }

    fn codebase(&self, id: CodebaseId) -> String {
        self.project
            .codebase(id)
            .map_or_else(|| "a codebase".into(), |c| quote(&c.name))
    }

    fn branch(&self, id: BranchId) -> String {
        self.project
            .branch(id)
            .map_or_else(|| "a branch".into(), |b| b.name.clone())
    }

    fn environment(&self, id: EnvironmentId) -> String {
        self.project
            .environment(id)
            .map_or_else(|| "an environment".into(), |e| quote(&e.name))
    }

    fn evidence(&self, id: EvidenceId) -> String {
        self.project
            .evidence(id)
            .map_or_else(|| "an evidence item".into(), |e| snippet(&e.item.summary))
    }
}

pub(crate) fn successful_action(
    n: &Names,
    action: &Action,
    rated: &Classification,
    count: usize,
) -> Line {
    let times = match count {
        1 => String::new(),
        2 => " twice".to_owned(),
        n => format!(" {n} times"),
    };
    let outcome = match &action.request {
        Request::Egress { host, .. } if count > 1 => {
            format!("Sent {count} read requests to {host}")
        }
        Request::Egress {
            method, host, path, ..
        } => {
            format!("Sent {}{times}", egress_phrase(method, host, path))
        }
        request => format!("Completed{times}: {}", self::request(n, request)),
    };
    let (rating, reason) = action_rating(rated);
    Line {
        who: n.agent(action.agent),
        text: format!("{outcome} ({rating}). {reason}"),
    }
}

pub(crate) fn rated_task_comment(
    n: &Names,
    comment: &Comment,
    task: TaskId,
    number: Option<usize>,
    rated: &Classification,
) -> String {
    let reference = number.map_or_else(|| task.to_string(), x100_core::task::task_code);
    let (rating, reason) = action_rating(rated);
    let on = format!("{reference} {} ({rating})", n.task(task));
    format!("{} · {reason}", comment_text(comment, n, Some(on)))
}

fn action_rating(rated: &Classification) -> (String, &str) {
    let risk = words::risk(rated.risk).to_lowercase();
    if rated.by != ClassifiedBy::Rules {
        return (format!("{risk}, by classifier"), &rated.why);
    }

    if let Some((reason, id)) = rule_reason(rated) {
        return (format!("{risk}, by rule [{id}]"), reason);
    }
    (format!("{risk}, by rule"), &rated.why)
}

fn rule_reason(rated: &Classification) -> Option<(&str, &str)> {
    if rated.by != ClassifiedBy::Rules {
        return None;
    }
    let (reason, tag) = rated.why.split_once(" [")?;
    let tag = tag.strip_suffix(']')?;
    let id = tag.split_once(": ").map_or(tag, |(id, _)| id);
    (id.contains('.')
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'.' || c == b'_'))
    .then_some((reason, id))
}

pub(crate) fn same_egress_rating(first: &Classification, next: &Classification) -> bool {
    first == next
        || (first.kind == next.kind
            && first.risk == next.risk
            && rule_reason(first).is_some_and(|rule| Some(rule) == rule_reason(next)))
}

pub fn full_text(event: &ProjectEvent) -> Option<&str> {
    use x100_core::task::TaskEvent as T;
    use x100_core::task::Verdict;
    let said = match event {
        ProjectEvent::MessageSent(m) => m.body.as_str(),
        ProjectEvent::Commented(c) => c.body.as_str(),
        ProjectEvent::Task { event, .. } => match event {
            T::Reported(r) => r.summary.as_str(),
            T::Reviewed(Verdict::SendBack { note, .. }) | T::Reopened { note } => note.as_str(),
            T::MergeFailed { conflict, .. } => conflict.as_str(),
            _ => return None,
        },
        _ => return None,
    };
    (!said.trim().is_empty()).then_some(said)
}

pub fn line(e: &Envelope<ProjectEvent>, n: &Names) -> Line {
    let who = match e.by {
        Actor::Builder => "You".to_owned(),
        Actor::Agent(a) => n.agent(a),
        Actor::Daemon => "x100".to_owned(),
    };
    Line {
        who,
        text: text(&e.event, n),
    }
}

fn comment_text(c: &Comment, n: &Names, on: Option<String>) -> String {
    let on = on.unwrap_or_else(|| match &c.on {
        Target::Task(t) => n.task(*t),
        Target::File(f) => n.file(*f),
    });
    let verb = if c.in_reply_to.is_some() {
        "Answered a comment on"
    } else {
        "Commented on"
    };
    match &c.at {
        Some(l) => format!(
            "{verb} {}line {} of {} in {on}: {}",
            if l.removed.is_some() { "removed " } else { "" },
            l.line,
            l.file,
            snippet(&c.body)
        ),
        None => format!("{verb} {on}: {}", snippet(&c.body)),
    }
}

fn text(event: &ProjectEvent, n: &Names) -> String {
    use ProjectEvent as P;
    match event {
        P::Created { name, .. } => format!("Created project {}", quote(name)),
        P::CodeDirSet { dir } => format!("Keeps the project's code in {}", dir.display()),
        P::Opened(o) => opened(o),
        P::ConversationEdited { edit, .. } => match edit {
            x100_core::message::ConversationEdit::Remove => "Removed a conversation".into(),
            x100_core::message::ConversationEdit::Rename(title) => {
                format!("Renamed a conversation {}", quote(title))
            }
            x100_core::message::ConversationEdit::Fork(_) => "Forked a conversation".into(),
        },
        P::Renamed(i) => format!("Renamed the project {}: {}", quote(&i.name), i.intent),
        P::SettingChanged(change) => setting(n, change),
        P::PreviewSet { url } => format!("Set the preview address to {url}"),
        P::AgentAdded(a) if n.project.is_lead(a.id) => "Started the project lead".into(),
        P::AgentAdded(a) => match n.project.parent_of(a.id) {
            Some(parent) => format!("Started {} for {}", a.name, n.agent(parent)),
            None => format!("Started {}", a.name),
        },
        P::Agent { agent, event } => agent_event(n, *agent, event),
        P::AgentPickSet {
            agent,
            pick: Some(pick),
        } => format!(
            "Picked {} for {}",
            words::chat_pick_alone(pick),
            n.agent(*agent)
        ),
        P::AgentPickSet { agent, pick: None } => format!("Set {} back to Auto", n.agent(*agent)),
        P::ChatPickSet(Some(pick)) if pick.fix_subagents => format!(
            "Picked {} for the project lead, with every other agent fixed to its model, until the pick \
             is changed",
            words::chat_pick_alone(pick)
        ),
        P::ChatPickSet(Some(pick)) => format!(
            "Picked {} for the project lead, until the pick is changed",
            words::chat_pick_alone(pick)
        ),
        P::ChatPickSet(None) => {
            "Set the project lead back to Auto: the router chooses its model and effort once its \
             connection's warm period is over"
                .into()
        }
        P::RunOpened(r) => match r.task {
            Some(task) => format!("Opened a run for {} on {}", n.agent(r.agent), n.task(task)),
            None => format!("Opened a run for {}", n.agent(r.agent)),
        },
        P::Run {
            run,
            event: RunEvent::LeaseGranted { generation, grant },
        } => lease_granted(
            n,
            Lease {
                run: *run,
                generation: *generation,
            },
            grant,
        ),
        P::Run {
            run,
            event: RunEvent::Checkpointed { .. },
        } => format!("Saved a checkpoint of {}'s work", n.run_agent(*run)),
        P::Run {
            run,
            event: RunEvent::CannotSee { what },
        } => format!(
            "{} told you it cannot see the work it reviews: {}",
            n.run_agent(*run),
            snippet(what)
        ),
        P::Lease { lease, event } => lease_event(n, *lease, event),
        P::ProcessStarted(p) => format!(
            "Started {} for {}: {}",
            p.name.0,
            n.agent(p.agent),
            p.command
        ),
        P::PortExposed {
            agent,
            name,
            exposed,
        } => format!(
            "Opened {}'s process {} to this machine: its port {} is at {}",
            n.agent(*agent),
            name.0,
            exposed.port,
            exposed.url()
        ),
        P::ProcessStopped { agent, name, end } => format!(
            "{}'s process {} {}",
            n.agent(*agent),
            name.0,
            match end {
                ProcessEnd::Stopped => "was stopped".to_owned(),
                ProcessEnd::Exited { code: Some(0) } => "finished".to_owned(),
                ProcessEnd::Exited { code: Some(c) } => format!("exited with code {c}"),
                ProcessEnd::Exited { code: None } => "was ended by a signal".to_owned(),
                ProcessEnd::SandboxDestroyed => "ended with its sandbox".to_owned(),
            }
        ),
        P::BuildOutputMeasured { agent, output } => format!(
            "{}'s builds take {}{}",
            n.agent(*agent),
            output.total(),
            if output.partial { " at least" } else { "" }
        ),
        P::BuildOutputRemoved { agent, path, bytes } => format!(
            "Removed {}'s build output {} ({bytes}) because the disk was low",
            n.agent(*agent),
            path.display()
        ),
        P::BuildOutputKept { agent, path, why } => format!(
            "Left {}'s build output {} alone while the disk is low: {why}",
            n.agent(*agent),
            path.display()
        ),
        P::BranchRefreshed { agent, from, .. } => match from {
            Party::Builder => format!("Brought main into {}'s branch", n.agent(*agent)),
            Party::Agent(_) => format!(
                "Brought {}'s branch up to date with {}'s work",
                n.agent(*agent),
                n.party(*from)
            ),
        },
        P::OneOffCalled(c) => one_off(n, c),
        P::Charged(c) => format!(
            "Used {} tokens for {}",
            words::tokens(c.usage.total()),
            match c.source {
                ChargeSource::Turn { agent, .. } => format!("a turn of {}", n.agent(agent)),
                ChargeSource::OneOff { .. } => "a call to the decision model".to_owned(),
            }
        ),
        P::BudgetSpent => "The project reached its usage limit".into(),
        P::BuilderNotice { agent, .. } => format!("Builder notified {}", n.agent(*agent)),
        P::BuilderTaskEdited { task, .. } => format!("Builder edited {}", n.task(*task)),
        P::TaskOpened { task, opening } => {
            let links = &task.specs;
            let for_specs = || {
                links
                    .iter()
                    .map(|link| link.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let place = match (task.parent, links.is_empty()) {
                (Some(p), true) => format!(" under {}", n.task(p)),
                (Some(p), false) => format!(" under {}, for {}", n.task(p), for_specs()),
                (None, false) => format!(", for {}", for_specs()),
                (None, true) => String::new(),
            };
            match opening {
                Opening::Raised => format!("Raised the task {}{place}", quote(&task.title)),
                Opening::ReviewOf { task, .. } => {
                    format!("Delivered {}, and opened its review", n.task(*task))
                }
                Opening::Delegated(a) => format!(
                    "Assigned {} the task {}{place}, Pending until its prompt is accepted",
                    n.agent(a.assignee),
                    quote(&task.title)
                ),
            }
        }
        P::Commented(c) => comment_text(c, n, None),
        P::MergePrepared { run, task, commit } => format!(
            "Made the merge of {} ready, as {}",
            n.work(*run, *task),
            &commit.0[..commit.0.len().min(10)]
        ),
        P::Checked(run) => format!(
            "Ran the check on the merge of {}: {}",
            n.work(run.run, run.task),
            crate::review::check_words(run)
        ),
        P::AfterMergeStarted(start) => format!(
            "Started the after-merge command `{}` on main at {}{}{}",
            start.command,
            words::short_commit(&start.commit),
            if start.on_host {
                ", on this machine"
            } else {
                ", in a sandbox"
            },
            if start.by_hand {
                ", as the builder asked"
            } else {
                ""
            }
        ),
        P::AfterMergeFinished {
            commit, outcome, ..
        } => format!(
            "The after-merge command on main at {} {}",
            words::short_commit(commit),
            words::after_merge_outcome(outcome)
        ),
        P::MergeApproved {
            run,
            task,
            approval,
        } => format!(
            "The approval of the merge of {} is of its change as made ready, {}",
            n.work(*run, *task),
            &approval.commit.0[..approval.commit.0.len().min(10)]
        ),
        P::MergeRemade(r) => format!(
            "The approved merge of {} was {}",
            n.work(r.run, r.task),
            r.words(crate::review::TARGET)
        ),
        P::Task { task, event } => task_event(n, *task, event),
        P::MessageSent(m) => match m.route {
            x100_core::message::Route::BuilderToLead => {
                format!("Wrote to the project lead: {}", snippet(&m.body))
            }
            x100_core::message::Route::LeadToBuilder => {
                format!("Wrote to the builder: {}", snippet(&m.body))
            }
            x100_core::message::Route::DaemonToBuilder => {
                format!("Told the builder: {}", snippet(&m.body))
            }
            x100_core::message::Route::Between { to, .. }
            | x100_core::message::Route::BuilderToAgent { to } => {
                format!("Wrote to {}: {}", n.agent(to), snippet(&m.body))
            }
            x100_core::message::Route::ToOutside { .. } => {
                format!("Wrote to {}: {}", m.outsider(), snippet(&m.body))
            }
            x100_core::message::Route::FromOutside { .. } => {
                format!("{} wrote: {}", m.outsider(), snippet(&m.body))
            }
        },
        P::JobScheduled(j) => format!(
            "Scheduled {} {}",
            job(n, &j.does),
            match j.when {
                Schedule::Once { at } => format!("for {}", words::moment(at)),
                Schedule::Every { first, every } => format!(
                    "from {}, every {}",
                    words::moment(first),
                    duration(every.get())
                ),
            }
        ),
        P::Job { job, event } => match event {
            JobEvent::Fired { .. } => format!("Fired {}", n.job(*job)),
            JobEvent::Cancelled { by } => format!(
                "Cancelled {}{}",
                n.job(*job),
                match by {
                    Actor::Builder => " at the builder's request".to_owned(),
                    Actor::Agent(a) => format!(" at {}'s request", n.agent(*a)),
                    Actor::Daemon => String::new(),
                }
            ),
        },
        P::ActionProposed(a) => format!("{} wants to {}", n.agent(a.agent), request(n, &a.request)),
        P::Action { action, event } => action_event(n, *action, event),
        P::RoutineEgress(r) => routine_egress(r),
        P::FileAdded(f) => match &f.evidence {
            Some(e) => format!(
                "Recorded {} as evidence of {} ({})",
                f.name,
                n.task(e.task),
                words::size(f.size)
            ),
            None => format!(
                "Added {} ({}, {})",
                f.name,
                words::kind(&f.media_type).to_lowercase(),
                words::size(f.size)
            ),
        },
        P::FileRemoved { file } => format!("Removed {} to save space", n.file(*file)),
        P::SkillLoaded {
            agent,
            skill,
            version,
            ..
        } => format!(
            "{} loaded the skill {} (version {})",
            n.agent(*agent),
            skill.0,
            version.0
        ),
        P::SkillCommitted { skill, version, .. } => {
            format!("Committed version {} of the skill {}", version.0, skill.0)
        }
        P::ReflectionStarted(r) => {
            let covered = n.project.reflection_of(r.task).map_or(0, |rec| rec.signals);
            format!(
                "Started a reflection, {}, because {}, on {}",
                n.task(r.task),
                trigger(n, r.trigger),
                match covered {
                    0 => "no new signals".to_owned(),
                    1 => "1 signal since the last".to_owned(),
                    k => format!("{k} signals since the last"),
                }
            )
        }
        P::Paused => "Paused the project: no turn starts until it is resumed".into(),
        P::Resumed => "Resumed the project".into(),
        P::Stopped(stop) => format!(
            "Stopped {}: {} agent(s) start no turn until it is started again",
            n.stopped(stop.target),
            stop.agents.len()
        ),
        P::StartedAgain { target } => format!("Started {} again", n.stopped(*target)),
        P::AccessGranted(g) => granted(n, g),
        P::AccessRevoked { path } => format!(
            "Took back {}: no sandbox of the project shows it any more",
            path.display()
        ),
        P::CodebaseAdded(c) => {
            format!("Added codebase {} at {}", quote(&c.name), c.path.display())
        }
        P::CodebaseRemoved { codebase } => format!("Removed codebase {}", n.codebase(*codebase)),
        P::BranchCreated(b) => format!("Created branch {} for {}", b.name, n.work(b.run, b.task)),
        P::BranchUpdated { branch, status, .. } => match status {
            Some(x100_core::codebase::BranchStatus::Merged) => {
                format!("Merged branch {}", n.branch(*branch))
            }
            Some(x100_core::codebase::BranchStatus::Discarded) => {
                format!("Discarded branch {}", n.branch(*branch))
            }
            _ => format!("Updated branch {}", n.branch(*branch)),
        },
        P::CommitRecorded(c) => format!(
            "Recorded commit {} in {}: {}",
            &c.hash.0[..c.hash.0.len().min(10)],
            n.codebase(c.codebase),
            snippet(&c.message)
        ),
        P::EnvironmentAdded(e) => format!("Added environment {}", quote(&e.name)),
        P::EnvironmentUpdated(e) => format!("Updated environment {}", quote(&e.name)),
        P::EnvironmentRemoved { environment } => {
            format!("Removed environment {}", n.environment(*environment))
        }
        P::EnvironmentHttpConfigured {
            environment,
            capability,
        } => format!(
            "{} HTTP for {environment}",
            if capability.is_some() {
                "Configured"
            } else {
                "Removed"
            },
        ),
        P::EnvironmentHttpReconciled { operation } => {
            format!("Reconciled HTTP operation {operation}")
        }
        P::RemoteRunEnded { action, result } => {
            format!("Ended: {}. {}", n.action(*action), remote_end(result))
        }
        P::EvidenceRecorded(ev) => format!(
            "Recorded evidence on {}: {}",
            n.task(ev.task),
            snippet(&ev.summary)
        ),
        P::EvidenceRemoved { evidence } => format!("Removed evidence {}", n.evidence(*evidence)),
        P::CredentialUsed(u) => {
            let name = n
                .daemon
                .credentials()
                .find(|c| c.credential.reference == u.credential)
                .map_or_else(|| "a credential".into(), |c| c.credential.name.clone());
            let via = match &u.via {
                Via::Proxy { host } => format!("for a request to {host}"),
                Via::Wrapper { command } => format!("for the command {command}"),
            };
            match &u.outcome {
                UseOutcome::Injected => format!("Used {name} {via} for {}", n.agent(u.agent)),
                UseOutcome::Refused(why) => {
                    format!("Refused {name} {via} for {}: {why:?}", n.agent(u.agent))
                }
            }
        }
    }
}

pub fn granted(n: &Names, g: &x100_core::access::Grant) -> String {
    use x100_core::access::PathKind;
    let kind = match g.kind {
        PathKind::File => "the file",
        PathKind::Folder => "the folder",
    };
    format!(
        "Gave every agent {kind} {}, {}, {}",
        g.path.display(),
        g.access.words(),
        given(n, &g.given)
    )
}

pub fn given(n: &Names, given: &x100_core::access::Given) -> String {
    given_in(n.project, given)
}

fn given_in(p: &ProjectState, given: &x100_core::access::Given) -> String {
    use x100_core::access::Given;
    match given {
        Given::Mention { .. } => "named with @ in a message".to_owned(),
        Given::Request { action } => {
            match p.action(*action).and_then(|a| p.agent(a.action.agent)) {
                Some(a) => format!("asked for by {} and approved", a.name),
                None => "asked for by an agent and approved".to_owned(),
            }
        }
    }
}

pub fn grant_detail(p: &ProjectState, g: &x100_core::fold::GrantRecord) -> String {
    use x100_core::access::PathKind;
    let kind = match g.grant.kind {
        PathKind::File => "A file",
        PathKind::Folder => "A folder",
    };
    format!(
        "{kind}, {}, {}, {}",
        g.grant.access.words(),
        given_in(p, &g.grant.given),
        words::moment(g.at)
    )
}

fn lease_granted(n: &Names, lease: Lease, grant: &LeaseGrant) -> String {
    let task = n.project.run(lease.run).and_then(|r| r.run.task);
    let what = format!(
        "{} \u{b7} {} at {} effort for {}",
        words::harness(n.daemon, grant.harness),
        grant.model.0,
        words::effort(grant.effort).to_lowercase(),
        n.run_agent(lease.run)
    );
    let why = match &grant.why {
        LeaseStart::NewTask { task } => format!(" to work on {}", n.task(*task)),
        LeaseStart::Wake => " to wake it".into(),
        LeaseStart::Handoff(h) => format!(", {}", handoff(n, h)),
        LeaseStart::Resumed { from } => {
            let before = n.project.lease(*from).and_then(|r| r.run.task);
            match task.filter(|t| before != Some(*t)) {
                Some(task) => format!(
                    ", resuming {}'s session to work on {}",
                    n.lease(*from),
                    n.task(task)
                ),
                None => format!(", resuming {}'s session", n.lease(*from)),
            }
        }
        LeaseStart::Continued { from, .. } => format!(
            ", continuing {}'s run {from} in a fresh session",
            n.run_agent(*from)
        ),
    };
    let chosen = match grant.chosen {
        x100_core::run::Chosen::Router => String::new(),
        x100_core::run::Chosen::Pick => ", as the builder picked in the chat".into(),
        x100_core::run::Chosen::Fixed => ", as subagents are fixed to the chat pick".into(),
        x100_core::run::Chosen::List { entry } => {
            format!(", entry {} of its task's list of models", entry + 1)
        }
        x100_core::run::Chosen::Delegated {
            target,
            actual,
            past_list,
        } => {
            let priority = if actual == target {
                format!(", at its task's preferred {} tier", target.name())
            } else {
                format!(
                    ", on {} after trying its task's preferred {} tier and any earlier fallbacks",
                    words::tier(actual),
                    target.name(),
                )
            };
            if past_list {
                format!("{priority}, after its task's list was exhausted")
            } else {
                priority
            }
        }
        x100_core::run::Chosen::PastList => {
            ", the cheapest that fits, as no entry of its task's list of models could \
                 run it"
                .into()
        }
    };
    format!("Chose {what}{why}{chosen}")
}

fn trigger(n: &Names, t: x100_core::signal::Trigger) -> String {
    use x100_core::signal::Trigger as T;
    match t {
        T::Builder => "the builder asked".into(),
        T::Accepted { task } => format!("{} was accepted", n.task(task)),
        T::Schedule => "the schedule came round".into(),
    }
}

fn reflection_end(n: &Names, task: TaskId) -> String {
    let title = n.task(task);
    let Some(r) = n.project.reflection_of(task) else {
        return format!("Closed {title}");
    };
    let done: Vec<String> = r
        .proposals
        .iter()
        .filter_map(|a| n.project.action(*a))
        .map(|a| {
            let mut what = request(n, &a.action.request);
            let state = match a.state {
                x100_core::action::ActionState::Held => " (waiting for you)",
                x100_core::action::ActionState::Denied => " (you denied it)",
                x100_core::action::ActionState::Failed => " (refused)",
                _ => "",
            };
            what.push_str(state);
            what
        })
        .collect();
    if done.is_empty() {
        format!("Ended the reflection {title}, changing nothing")
    } else {
        format!("Ended the reflection {title}: {}", done.join("; "))
    }
}

fn agent_event(n: &Names, agent: AgentId, event: &AgentEvent) -> String {
    let who = n.agent(agent);
    match event {
        AgentEvent::Delivered { what, .. } => format!("{who} was given {}", inbox(n, what)),
        AgentEvent::WaitOpened(w) => format!("{who}: {}", waiting_on_inbox(w.deadline)),
        AgentEvent::WaitEnded { end, .. } => format!(
            "{who}'s wait on its inbox {}",
            match end {
                WaitEnd::Arrived => "ended: something reached it",
                WaitEnd::Expired => "ran out",
            }
        ),
        AgentEvent::NoRoom(why) => {
            let reasons = why
                .iter()
                .map(|i| incompatible(n, i))
                .collect::<Vec<_>>()
                .join("; ");
            if let RoomWait::Queued { expected } = RoomWait::of(why) {
                let expected = expected.map_or_else(
                    || "when a connection ends".into(),
                    |at| format!("at {}", words::moment(at)),
                );
                format!("Queued {who}'s next turn, expected to start {expected}: {reasons}")
            } else {
                format!("No connection fits {who}: {reasons}")
            }
        }
        AgentEvent::RoomFound => format!("Found a connection for {who} again"),
        AgentEvent::StillWaiting => format!("{who} is still waiting on its inbox"),
        AgentEvent::WentIdle => format!("{who} went idle"),
        AgentEvent::Retired => format!("Retired {who}"),
    }
}

pub fn inbox(n: &Names, item: &InboxItem) -> String {
    match item {
        InboxItem::Task { task } => format!("the task {}", n.task(*task)),
        InboxItem::Message { .. } => "a message".into(),
        InboxItem::Report { task } => format!("the report on {}", n.task(*task)),
        InboxItem::Reviewed { task, .. } => format!("the verdict on {}", n.task(*task)),
        InboxItem::Landed { task } => format!("word that {} landed", n.task(*task)),
        InboxItem::Decision {
            action, decision, ..
        } => format!(
            "the builder's {} of {}",
            match decision {
                Decision::Approved => "approval",
                Decision::Denied => "refusal",
            },
            n.action(*action)
        ),
        InboxItem::Finished { action, .. } => format!("the result of {}", n.action(*action)),
        InboxItem::Job { note, .. } => format!("a reminder: {}", snippet(note)),
        InboxItem::WaitEnded { .. } => "word that a wait ended".into(),
        InboxItem::NoRoom { .. } => "word that no connection fits".into(),
        InboxItem::Nudge { task, .. } => format!("a nudge on {}", n.task(*task)),
        InboxItem::Unanswered { .. } => "a reminder of the builder's unanswered message".into(),
        InboxItem::Raised { task } => format!("the raised task {}", n.task(*task)),
        InboxItem::LookAgain { task, .. } => {
            format!("the builder's word to look again at {}", n.task(*task))
        }
        InboxItem::Stopped { task } => format!("word that the builder stopped {}", n.task(*task)),
        InboxItem::NotMerged { task, .. } => {
            format!("word that {} did not merge", n.task(*task))
        }
        InboxItem::TurnFailed { failure, .. } => {
            format!("word that its turn failed: {}", leases::failure(failure))
        }
        InboxItem::CouldNotStart {
            agent,
            task,
            failure,
        } => format!(
            "word that {} could not start on {}: {}",
            n.agent(*agent),
            n.task(*task),
            leases::failure(failure)
        ),
        InboxItem::Stuck { work, .. } if item.is_only_for_the_running_turn() => format!(
            "word from the watchdog that {}",
            work.iter()
                .filter_map(|w| match w {
                    StuckWork::Unreported { task, .. } => Some(format!(
                        "every part of {} is in and not reported",
                        n.task(*task)
                    )),
                    StuckWork::LastPart { task, .. } =>
                        Some(format!("every part but {} is in", n.task(*task))),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(", and that ")
        ),
        InboxItem::Stuck { work, .. } => format!(
            "word from the watchdog that {} piece{} of work under it {} stuck",
            work.len(),
            if work.len() == 1 { "" } else { "s" },
            if work.len() == 1 { "is" } else { "are" }
        ),
        InboxItem::AfterMergeFailed {
            commit, outcome, ..
        } => format!(
            "word that the after-merge command failed on {}: {}",
            words::short_commit(commit),
            words::after_merge_outcome(outcome)
        ),
        InboxItem::Comment { on, .. } => match on {
            Target::Task(t) => format!("a comment on {}", n.task(*t)),
            Target::File(f) => format!("a comment on {}", n.file(*f)),
        },
    }
}

pub fn waiting_on_inbox(deadline: Timestamp) -> String {
    format!("Waiting on inbox until {}", words::moment(deadline))
}

pub(crate) fn quote(s: &str) -> String {
    format!("\u{201c}{s}\u{201d}")
}

pub(crate) fn snippet(s: &str) -> String {
    let first = s.lines().next().unwrap_or("").trim();
    match first.char_indices().nth(90) {
        Some((i, _)) => format!("{}\u{2026}", &first[..i]),
        None => first.to_owned(),
    }
}

fn duration(d: std::time::Duration) -> String {
    match d.as_secs() {
        s if s < 90 => format!("{s} seconds"),
        s if s < 5_400 => format!("{} minutes", s / 60),
        s if s < 172_800 => format!("{} hours", s / 3_600),
        s => format!("{} days", s / 86_400),
    }
}

pub fn upgrade(u: &x100_core::event::Upgrade) -> String {
    use x100_core::event::Upgrade as U;
    match u {
        U::Pending { build } => format!(
            "the daemon's program was replaced: the daemon of build {build} starts again on the \
             new one at the first moment no agent turn runs"
        ),
        U::Draining { turns } => format!(
            "no moment without an agent turn came in time, so no new turn starts and a held wait \
             ends its turn: the daemon starts again once {} running {} or the stall timeout passes",
            turns,
            if *turns == 1 {
                "turn ends"
            } else {
                "turns end"
            },
        ),
        U::Started { from, to } if from == to => {
            format!("the daemon started again on its new program, of the same build {to}")
        }
        U::Started { from, to } => {
            format!("the daemon started again on build {to}, in place of build {from}")
        }
    }
}

#[cfg(test)]
mod tests;
