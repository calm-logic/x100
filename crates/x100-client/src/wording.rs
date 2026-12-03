//! How an event reads in the Log, in plain words. Every match here names every variant and has no
//! catch-all arm, so an event added to core without wording here does not compile.

use std::collections::HashMap;

use x100_core::action::{Action, Classification, ClassifiedBy, Decision, Request, egress_phrase};
use x100_core::agent::{AgentEvent, Position};
use x100_core::comment::{Comment, Target};
use x100_core::credential::{UseOutcome, Via};
use x100_core::driver::{DriverWait, Purpose, StartReason};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::fold::{DaemonState, ProjectState};
use x100_core::id::{
    ActionId, AgentId, BranchId, CodebaseId, DriverId, EnvironmentId, EvidenceId, FileId, JobId,
    SpecDocId, SpecId, TaskId, TrialId,
};
use x100_core::inbox::InboxItem;
use x100_core::job::{JobEvent, ProjectJob, ProjectRoutine, Schedule};
use x100_core::ledger::{BudgetReached, ChargeSource, Payer};
use x100_core::objective::RoundEvent;
use x100_core::party::{Actor, Party};
use x100_core::process::ProcessEnd;
use x100_core::project::SettingChange;
use x100_core::task::{Opening, Outcome, TaskEvent, Verdict};
use x100_core::team::TeamChanged;
use x100_core::time::Timestamp;
use x100_core::trial::{TrialChange, TrialEvent, Verdict as TrialVerdict};
use x100_core::wait::WaitEnd;

mod actions;
mod drivers;

pub use actions::{kind, request, request_details};

use crate::words;
use actions::{action_event, routine_egress};
pub use drivers::incompatible;
use drivers::{driver_event, handoff, one_off, rated_choice, rating};
pub(crate) use drivers::{failure, planned, retired, stop_reason};

/// One line of the Log: who did it, and what, as a sentence without a full stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub who: String,
    pub text: String,
}

/// What the wording looks names up in. Anything gone from the state falls back to a plain noun.
pub struct Names<'a> {
    pub project: &'a ProjectState,
    pub daemon: &'a DaemonState,
    /// Names of files that have since been removed, from the events that added them.
    pub files: &'a HashMap<FileId, String>,
}

impl Names<'_> {
    /// What a stop names: a task by its title, or an agent and its work.
    pub(crate) fn stopped(&self, target: x100_core::control::StopTarget) -> String {
        match target {
            x100_core::control::StopTarget::Task(t) => self.task(t),
            x100_core::control::StopTarget::Agent(a) => format!("{} and its work", self.agent(a)),
        }
    }

    pub(crate) fn agent(&self, id: AgentId) -> String {
        self.project
            .agent(id)
            .map_or_else(|| "an agent".into(), |a| a.role.clone())
    }

    pub(crate) fn task(&self, id: TaskId) -> String {
        self.project.task(id).map_or_else(
            || "a task".into(),
            |t| format!("\u{201c}{}\u{201d}", t.task.title),
        )
    }

    fn file(&self, id: FileId) -> String {
        self.project
            .file(id)
            .map(|f| f.file.name.clone())
            .or_else(|| self.files.get(&id).cloned())
            .unwrap_or_else(|| "a file".into())
    }

    fn driver_agent(&self, id: DriverId) -> String {
        self.project
            .driver(id)
            .map_or_else(|| "an agent".into(), |d| self.agent(d.driver.agent))
    }

    fn driver(&self, id: DriverId) -> String {
        self.project.driver(id).map_or_else(
            || "a driver".into(),
            |d| {
                format!(
                    "{} \u{b7} {}",
                    words::harness(self.daemon, d.driver.harness),
                    d.driver.model.0
                )
            },
        )
    }

    fn payer(&self, payer: Payer) -> String {
        match payer {
            Payer::Project => "the project's budget".into(),
            Payer::Lead(lead) => format!("{}'s budget", self.agent(lead)),
            Payer::Lab => "the lab's budget".into(),
        }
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

    pub(crate) fn spec_doc(&self, id: SpecDocId) -> String {
        self.project.spec_doc(id).map_or_else(
            || "a specification document".into(),
            |d| quote(&d.doc.title),
        )
    }

    pub(crate) fn spec_entity(&self, id: SpecId) -> String {
        self.project
            .spec_entity(id)
            .map_or_else(|| "a specification".into(), |s| quote(&s.spec.title))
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

/// The compact outcome for a successful action and any identical outcomes that joined it.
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

/// The task comment itself is the outcome of the successful tool call that posted it.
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

/// The gate stores the rule id in brackets after its reason. Action-specific details such as a
/// path can follow the id. They are still in the raw wording for each request.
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

/// The line for one event of a project's log.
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
        Target::SpecItem { spec, item } => {
            format!("{} item {}", words::spec_abbreviation(*spec), quote(item))
        }
        Target::Spec(s) => format!("specification {}", n.spec_entity(*s)),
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
        P::Created { .. } => "Started a new project, not set up yet".into(),
        P::CodeDirSet { dir } => format!("Keeps the project's code in {}", dir.display()),
        P::Opened(o) => opened(o),
        P::SetUp(i) => format!("Set the project up as {}: {}", quote(&i.name), i.intent),
        P::ProjectInitialized => "Initialized the project: its team can be formed".into(),
        P::Renamed(i) => format!("Renamed the project {}: {}", quote(&i.name), i.intent),
        P::SettingChanged(change) => setting(n, change),
        P::PreviewSet { url } => format!("Set the preview address to {url}"),
        P::AgentAdded(a) => match &a.position {
            Position::Ceo { .. } => "Started the chief".into(),
            Position::Lead { effort, budget } => format!(
                "Brought in a {} lead, effort {} to {}, budget {}",
                a.role,
                words::effort(effort.min()),
                words::effort(effort.max()),
                words::money(*budget)
            ),
            Position::Worker { parent, .. } => {
                format!("Started a {} agent under {}", a.role, n.agent(*parent))
            }
        },
        P::Agent { agent, event } => agent_event(n, *agent, event),
        P::ChatPickSet(Some(pick)) if pick.fix_subagents => format!(
            "Picked {} for the chief, with every other agent fixed to its model, until the pick \
             is changed",
            words::chat_pick_alone(pick)
        ),
        P::ChatPickSet(Some(pick)) => format!(
            "Picked {} for the chief, until the pick is changed",
            words::chat_pick_alone(pick)
        ),
        P::ChatPickSet(None) => {
            "Set the chief back to Auto: the router chooses its model and effort once its \
             driver's warm period is over"
                .into()
        }
        P::DriverStarted(d) => {
            let what = format!(
                "{} \u{b7} {} at {} effort for {}",
                words::harness(n.daemon, d.harness),
                d.model.0,
                words::effort(d.effort).to_lowercase(),
                n.agent(d.agent)
            );
            let why = match &d.why {
                StartReason::NewTask { task } => format!(" to work on {}", n.task(*task)),
                StartReason::Wake => " to wake it".into(),
                StartReason::Handoff(h) => format!(", {}", handoff(n, h)),
                // A session carried on from the agent's driver on another task names the task.
                StartReason::Resumed { from } => {
                    let before = n.project.driver(*from).and_then(|r| r.driver.task);
                    match d.task.filter(|t| before != Some(*t)) {
                        Some(task) => format!(
                            ", resuming {}'s session to work on {}",
                            n.driver(*from),
                            n.task(task)
                        ),
                        None => format!(", resuming {}'s session", n.driver(*from)),
                    }
                }
            };
            let chosen = match d.chosen {
                x100_core::driver::Chosen::Router => String::new(),
                x100_core::driver::Chosen::Pick => ", as the builder picked in the chat".into(),
                x100_core::driver::Chosen::Fixed => {
                    ", as subagents are fixed to the chat pick".into()
                }
                x100_core::driver::Chosen::List { entry } => {
                    format!(", entry {} of its task's list of models", entry + 1)
                }
                x100_core::driver::Chosen::Delegated {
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
                x100_core::driver::Chosen::PastList => {
                    ", the cheapest that fits, as no entry of its task's list of models could \
                     run it"
                        .into()
                }
            };
            match d.purpose {
                Purpose::Work => match rated_choice(n, d) {
                    Some(tier) => format!("Chose {tier}: {what}{why}{chosen}"),
                    None => format!("Chose {what}{why}{chosen}"),
                },
                Purpose::Lab { .. } => format!("Started a lab run on {what}"),
            }
        }
        P::Driver { driver, event } => driver_event(n, *driver, event),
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
        P::Checkpointed { agent, .. } => {
            format!("Saved a checkpoint of {}'s work", n.agent(*agent))
        }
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
        P::ChiefRated(r) => rating(n, r),
        P::Charged(c) => format!(
            "Charged {} to {} for {}",
            words::money(c.cost),
            n.payer(c.payer),
            match c.source {
                ChargeSource::Turn { agent, .. } => format!("a turn of {}", n.agent(agent)),
                ChargeSource::OneOff { .. } => "a call to the decision model".to_owned(),
            }
        ),
        P::BudgetReached(b) => match b {
            BudgetReached::Project => "The project reached its budget".into(),
            BudgetReached::Lead(lead) => format!("{} reached its budget", n.agent(*lead)),
            BudgetReached::Lab => "The lab reached its cap".into(),
        },
        P::BuilderNotice { agent, .. } => format!("Builder notified {}", n.agent(*agent)),
        P::BuilderTaskEdited { task, .. } => format!("Builder edited {}", n.task(*task)),
        P::TaskOpened { task, opening } => {
            let links = task.spec_links();
            let for_specs = || {
                links
                    .iter()
                    .map(|part| format!("the {part}"))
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
                Opening::Delegated(a) if a.starts_at_once() => format!(
                    "Gave {} the task {}{place}",
                    n.agent(a.assignee),
                    quote(&task.title)
                ),
                Opening::Delegated(a) => format!(
                    "Assigned {} the task {}{place}, Pending until it starts it",
                    n.agent(a.assignee),
                    quote(&task.title)
                ),
            }
        }
        P::Commented(c) => comment_text(c, n, None),
        P::MergePrepared { task, commit } => format!(
            "Made the merge of {} ready, as {}",
            n.task(*task),
            &commit.0[..commit.0.len().min(10)]
        ),
        P::Checked(run) => format!(
            "Ran the check on the merge of {}: {}",
            n.task(run.task),
            crate::review::check_words(run)
        ),
        P::AfterMergeStarted(start) => format!(
            "Started the after-merge command `{}` on main at {}{}{}",
            start.command,
            &start.commit.0[..start.commit.0.len().min(10)],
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
            &commit.0[..commit.0.len().min(10)],
            words::after_merge_outcome(outcome)
        ),
        P::MergeApproved { task, approval } => format!(
            "The approval of the merge of {} is of its change as made ready, {}",
            n.task(*task),
            &approval.commit.0[..approval.commit.0.len().min(10)]
        ),
        P::MergeRemade(r) => format!(
            "The approved merge of {} was {}",
            n.task(r.task),
            r.words(&crate::review::target(n.project, r.task))
        ),
        P::Task { task, event } => task_event(n, *task, event),
        P::MessageSent(m) => match m.route {
            x100_core::message::Route::BuilderToCeo => {
                format!("Wrote to the chief: {}", snippet(&m.body))
            }
            x100_core::message::Route::CeoToBuilder => {
                format!("Wrote to the builder: {}", snippet(&m.body))
            }
            x100_core::message::Route::DaemonToBuilder => {
                format!("Told the builder: {}", snippet(&m.body))
            }
            x100_core::message::Route::Between { to, .. } => {
                format!("Wrote to {}: {}", n.agent(to), snippet(&m.body))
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
        P::SpecWritten(s) => format!(
            "{} the {} (revision {}, {})",
            if s.revision > 1 { "Revised" } else { "Wrote" },
            words::spec_name(s.kind).to_lowercase(),
            s.revision,
            words::spec_status(s.status)
        ),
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
        P::MemoryWritten { agent, note, .. } => {
            format!("Wrote the memory note {} for {}", note.0, n.agent(*agent))
        }
        P::ScratchWritten { agent, entry, .. } => {
            format!("{} noted scratchpad entry {entry}", n.agent(*agent))
        }
        P::ScratchUpdated { agent, entry, .. } => {
            format!("{} updated scratchpad entry {entry}", n.agent(*agent))
        }
        P::ScratchPruned { agent, entries } => format!(
            "Pruned {} scratchpad entries of {}",
            entries.len(),
            n.agent(*agent)
        ),
        P::ScratchPromoted {
            agent,
            entry,
            into,
            note,
            source,
            pruned,
            ..
        } => format!(
            "Promoted scratchpad entry {entry} of {} (log event #{}) to the memory note {} of {}{}",
            n.agent(*agent),
            source.0,
            note.0,
            n.agent(*into),
            if *pruned { ", and pruned it" } else { "" }
        ),
        P::NoteRead { agent, note, .. } => {
            format!("{} read the memory note {}", n.agent(*agent), note.0)
        }
        P::SkillLoaded {
            agent,
            skill,
            version,
        } => format!(
            "{} loaded the skill {} (version {})",
            n.agent(*agent),
            skill.name.0,
            version.0
        ),
        P::TrialProposed(t) => format!("Proposed a trial: {}", trial_change(n, &t.change)),
        P::Trial { trial, event } => trial_event(n, *trial, event),
        P::SkillCommitted {
            skill,
            version,
            trial,
            ..
        } => format!(
            "Committed version {} of the skill {}{}",
            version.0,
            skill.name.0,
            if trial.is_some() { "" } else { " directly" }
        ),
        P::MemoryCompacted { agent, trial, .. } => format!(
            "Compacted {}'s memory{}",
            n.agent(*agent),
            if trial.is_some() { "" } else { " directly" }
        ),
        P::ObjectiveSet { objective, .. } => format!(
            "Set the objective: {}, {}, scored in rounds of {}",
            quote(&objective.command),
            words::direction(objective.direction),
            words::money(objective.round_budget)
        ),
        P::ObjectiveCleared => "Cleared the objective".into(),
        P::RoundOpened(r) => format!(
            "Opened round {} with a budget of {}",
            r.number,
            words::money(r.budget)
        ),
        P::Round { round, event } => match event {
            RoundEvent::Ended(why) => format!("Ended round {round}: {}", words::round_end(why)),
            RoundEvent::Scored(s) => format!(
                "Scored round {round}: {}, best {}, after {} spent",
                words::eval(&s.outcome),
                s.best.map_or_else(|| "none yet".into(), words::score),
                words::money(s.spent)
            ),
            RoundEvent::Dropped => format!("Dropped round {round} with the objective"),
        },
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
        P::TeamChanged(c) => team_changed(n, c),
        P::AccessGranted(g) => granted(n, g),
        P::AccessRevoked { path } => format!(
            "Took back {}: no sandbox of the project shows it any more",
            path.display()
        ),
        P::SpecDocumentWritten(doc) => format!(
            "{} specification document {} (revision {})",
            if doc.revision > 1 {
                "Updated"
            } else {
                "Created"
            },
            quote(&doc.title),
            doc.revision
        ),
        P::SpecDocumentRemoved { doc } => {
            format!("Removed specification document {}", n.spec_doc(*doc))
        }
        P::SpecificationWritten(spec) => format!(
            "{} specification {} in {}",
            if spec.revision > 1 {
                "Updated"
            } else {
                "Created"
            },
            quote(&spec.title),
            quote(&spec.category)
        ),
        P::SpecificationRemoved { spec } => {
            format!("Removed specification {}", n.spec_entity(*spec))
        }
        P::SpecificationReordered { doc, .. } => {
            format!("Reordered specifications in {}", n.spec_doc(*doc))
        }
        P::CodebaseAdded(c) => {
            format!("Added codebase {} at {}", quote(&c.name), c.path.display())
        }
        P::CodebaseRemoved { codebase } => format!("Removed codebase {}", n.codebase(*codebase)),
        P::BranchCreated(b) => format!("Created branch {} for {}", b.name, n.task(b.task)),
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
        P::EvidenceRecorded(ev) => format!(
            "Recorded evidence on {}: {}",
            n.task(ev.task),
            snippet(&ev.summary)
        ),
        P::EvidenceRemoved { evidence } => format!("Removed evidence {}", n.evidence(*evidence)),
        P::Removed { migration, what } => {
            format!("Removed by the migration of {migration}: {what}")
        }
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

/// A change to the team: what it did, and why or what it undid.
/// A grant, as the Log and Settings say it.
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

/// How the builder gave a path.
pub fn given(n: &Names, given: &x100_core::access::Given) -> String {
    given_in(n.project, given)
}

fn given_in(p: &ProjectState, given: &x100_core::access::Given) -> String {
    use x100_core::access::Given;
    match given {
        Given::Mention { .. } => "named with @ in a message".to_owned(),
        Given::Request { action } => {
            match p.action(*action).and_then(|a| p.agent(a.action.agent)) {
                Some(a) => format!("asked for by {} and approved", a.role),
                None => "asked for by an agent and approved".to_owned(),
            }
        }
    }
}

/// A grant as Settings lists it: its access, how it was given, and when.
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

pub fn team_changed(n: &Names, c: &TeamChanged) -> String {
    let name = |a| n.agent(a);
    let steps: Vec<String> = c.steps.iter().map(|s| s.words(&name)).collect();
    let steps = steps.join(", ");
    if let Some(undone) = c.reverts {
        return format!(
            "Reverted the change to the team at event #{}: {steps}",
            undone.0
        );
    }
    let how = match c.action.and_then(|a| n.project.action(a)) {
        Some(a) if a.decided.is_some() => "with the builder's approval",
        _ => "by the project's setting",
    };
    let cites = if c.signals.is_empty() {
        String::new()
    } else {
        let seqs: Vec<String> = c.signals.iter().map(|q| format!("#{}", q.0)).collect();
        format!(", on signals {}", seqs.join(", "))
    };
    format!("Changed the team {how}: {steps}{cites}")
}

fn setting(n: &Names, change: &SettingChange) -> String {
    match change {
        SettingChange::AskMeAbout(level) => {
            format!("Changed Ask me about to {}", words::ask_me_about(*level))
        }
        SettingChange::Budget(total) => {
            format!("Set the project budget to {}", words::money(*total))
        }
        SettingChange::LabShare(share) => {
            format!("Set the lab's share of the budget to {}%", share.value())
        }
        SettingChange::TrialBeforeCommit(true) => {
            "Turned on trial before commit: reflection's changes are tried in the lab first".into()
        }
        SettingChange::TrialBeforeCommit(false) => {
            "Turned off trial before commit: reflection's changes are committed directly".into()
        }
        SettingChange::Allow { harness, allowed } => format!(
            "{} {}",
            if *allowed {
                "Allowed"
            } else {
                "Stopped allowing"
            },
            words::harness(n.daemon, *harness)
        ),
        SettingChange::Homebox(Some(link)) => format!(
            "Linked the project to the Homebox project {} ({}), {}",
            link.project_name, link.repo_full_name, link.environment
        ),
        SettingChange::Homebox(None) => "Unlinked the project from Homebox".into(),
        SettingChange::Repository(full) => {
            format!("Published the project to the GitHub repository {full}")
        }
        SettingChange::RemoteRepo(true) => {
            "Turned on remote repository sync (auto-pull and auto-push on main)".into()
        }
        SettingChange::RemoteRepo(false) => {
            "Turned off remote repository sync (auto-pull and auto-push paused)".into()
        }
        SettingChange::ReshapeTeam(true) => {
            "Let the chief change the team itself from its reflections".into()
        }
        SettingChange::ReshapeTeam(false) => {
            "Left changes to the team to the builder's approval".into()
        }
        SettingChange::Reflect { when, on } => format!(
            "Turned {} reflection {}",
            if *on { "on" } else { "off" },
            words::auto_trigger(*when)
        ),
        SettingChange::ReflectEvery(every) => {
            format!(
                "Set the reflection schedule to {}",
                words::reflect_every(*every)
            )
        }
        SettingChange::MergeReview(review) => format!(
            "Set which merges wait for the builder's review: {}",
            words::merge_review(*review)
        ),
        SettingChange::Check(Some(check)) => format!(
            "Set the check command that must pass before a merge into main: `{}`",
            check.command
        ),
        SettingChange::Check(None) => "Cleared the check command".into(),
        SettingChange::AfterMerge(Some(a)) => format!(
            "Set the command run after a merge into main: {}",
            words::after_merge(a)
        ),
        SettingChange::AfterMerge(None) => "Cleared the after-merge command".into(),
        SettingChange::Sandbox(setup) => sandbox_setup(setup),
    }
}

/// What a project opened on an existing folder found and added, in the Log's words.
fn opened(o: &x100_core::project::Opened) -> String {
    use x100_core::project::Added;
    let short: String = o.head.0.chars().take(7).collect();
    let remotes = match o.remotes.as_slice() {
        [] => "no remote".to_owned(),
        [one] => format!("the remote {one}, which x100 never pushes to"),
        many => format!(
            "the remotes {}, which x100 never pushes to",
            many.join(", ")
        ),
    };
    let added: Vec<String> = o
        .added
        .iter()
        .map(|a| match a {
            Added::Repository => "a git repository, since the folder had none".to_owned(),
            Added::FirstCommit(c) => format!(
                "a first commit {} of the files there",
                c.0.chars().take(7).collect::<String>()
            ),
            Added::Excluded => "the line .x100/ to .git/info/exclude".to_owned(),
        })
        .collect();
    format!(
        "Opened the repository on {} at {short}, with {} {} and {remotes}. x100 added {}; its \
         agents work on branches named x100/ in worktrees under .x100/",
        o.branch,
        o.branches,
        if o.branches == 1 {
            "branch"
        } else {
            "branches"
        },
        if added.is_empty() {
            "nothing".to_owned()
        } else {
            added.join(" and ")
        },
    )
}

fn sandbox_setup(s: &x100_core::sandbox::SandboxSetup) -> String {
    let shown = if s.show.is_empty() {
        "nothing more".to_owned()
    } else {
        s.show
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let vars = if s.env.is_empty() {
        "no variables".to_owned()
    } else {
        s.env
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let room = match s.build_room {
        Some(r) => format!("{r} of disk for each build"),
        None => "no disk kept for builds".to_owned(),
    };
    format!("Set what the project's sandboxes see: {shown} read-only; {vars}; {room}")
}

fn trigger(n: &Names, t: x100_core::signal::Trigger) -> String {
    use x100_core::signal::Trigger as T;
    match t {
        T::Builder => "the builder asked".into(),
        T::RoundEnd { round } => format!("round {round} was scored"),
        T::Stalled { round } => {
            format!("the score has not improved for two rounds, at round {round}")
        }
        T::Accepted { task } => format!("{} was accepted", n.task(task)),
        T::Schedule => "the schedule came round".into(),
    }
}

/// What a reflection proposed while it was open, each with the signals it cites.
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
        AgentEvent::NoDriver(why) => {
            let reasons = why
                .iter()
                .map(|i| incompatible(n, i))
                .collect::<Vec<_>>()
                .join("; ");
            if let DriverWait::Queued { expected } = DriverWait::of(why) {
                let expected = expected.map_or_else(
                    || "when a driver ends".into(),
                    |at| format!("at {}", words::moment(at)),
                );
                format!("Queued {who}'s next turn, expected to start {expected}: {reasons}")
            } else {
                format!("No driver fits {who}: {reasons}")
            }
        }
        AgentEvent::DriverFound => format!("Found a driver for {who} again"),
        AgentEvent::StillWaiting => format!("{who} is still waiting on its inbox"),
        AgentEvent::WentIdle => format!("{who} went idle"),
        AgentEvent::Retired => format!("Retired {who}"),
        AgentEvent::EffortSet(r) => format!(
            "Set {who}'s effort to {} to {}",
            words::effort(r.min()),
            words::effort(r.max())
        ),
        AgentEvent::BudgetSet(m) => format!("Set {who}'s budget to {}", words::money(*m)),
        AgentEvent::Moved { under } => format!("Moved {who} under {}", n.agent(*under)),
        AgentEvent::Promoted { effort, budget } => format!(
            "Made {who} a lead, effort {} to {}, budget {}",
            words::effort(effort.min()),
            words::effort(effort.max()),
            words::money(*budget)
        ),
        AgentEvent::AppearanceSet(look) => format!("Made {who} {}", words::look(*look)),
        AgentEvent::MaxConcurrencySet(limit) => {
            format!("Set {who}'s max concurrency to {limit}")
        }
        AgentEvent::Reinstated => format!("Brought {who} back"),
        AgentEvent::Demoted { parent, .. } => {
            format!("Made {who} a worker under {} again", n.agent(*parent))
        }
        AgentEvent::CharterSet { charter } => {
            format!("Rewrote {who}'s charter: {}", snippet(charter))
        }
    }
}

pub fn inbox(n: &Names, item: &InboxItem) -> String {
    match item {
        InboxItem::Task { task } => format!("the task {}", n.task(*task)),
        InboxItem::Message { .. } => "a message".into(),
        InboxItem::Report { task } => format!("the report on {}", n.task(*task)),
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
        InboxItem::NoDriver { .. } => "word that no driver fits".into(),
        InboxItem::BudgetReached { lead } => {
            format!("word that {} reached its budget", n.agent(*lead))
        }
        InboxItem::Nudge { task, .. } => format!("a nudge on {}", n.task(*task)),
        InboxItem::Scored { round } => format!("the score of round {round}"),
        InboxItem::BuilderDocument { document } => format!("Builder created document {document}"),
        InboxItem::TeamReverted { change } => {
            format!("word that the builder reverted team change #{}", change.0)
        }
        InboxItem::Unanswered { .. } => "a reminder of the builder's unanswered message".into(),
        InboxItem::Raised { task } => format!("the raised task {}", n.task(*task)),
        InboxItem::Stopped { task } => format!("word that the builder stopped {}", n.task(*task)),
        InboxItem::NotMerged { task, .. } => {
            format!("word that {} did not merge", n.task(*task))
        }
        InboxItem::TurnFailed { failure, .. } => {
            format!("word that its turn failed: {}", drivers::failure(failure))
        }
        InboxItem::CouldNotStart {
            agent,
            task,
            failure,
        } => format!(
            "word that {} could not start on {}: {}",
            n.agent(*agent),
            n.task(*task),
            drivers::failure(failure)
        ),
        InboxItem::Stuck { work, .. } => format!(
            "word from the watchdog that {} piece{} of work under it {} stuck",
            work.len(),
            if work.len() == 1 { "" } else { "s" },
            if work.len() == 1 { "is" } else { "are" }
        ),
        InboxItem::Comment { on, .. } => match on {
            Target::Task(t) => format!("a comment on {}", n.task(*t)),
            Target::File(f) => format!("a comment on {}", n.file(*f)),
            Target::SpecItem { spec, item } => format!(
                "a comment on {} item {}",
                words::spec_abbreviation(*spec),
                quote(item)
            ),
            Target::Spec(s) => format!("a comment on specification {}", n.spec_entity(*s)),
        },
    }
}

/// How every client words a wait: it names nothing it waits for, only its deadline.
pub fn waiting_on_inbox(deadline: Timestamp) -> String {
    format!("Waiting on inbox until {}", words::moment(deadline))
}

fn task_event(n: &Names, task: TaskId, event: &TaskEvent) -> String {
    let title = n.task(task);
    match event {
        TaskEvent::BuilderReopened => format!("Builder reopened {}", n.task(task)),
        TaskEvent::BuilderCompleted { commit, .. } => {
            format!("Builder completed {} at {}", n.task(task), commit.0)
        }
        TaskEvent::Delegated(a) if a.starts_at_once() => {
            format!("Gave {title} to {}", n.agent(a.assignee))
        }
        TaskEvent::Delegated(a) => format!(
            "Assigned {title} to {}, Pending until it starts it",
            n.agent(a.assignee)
        ),
        TaskEvent::Started => format!("Started {title}: In progress"),
        TaskEvent::Scheduled => format!("Started its assignee on {title}: it had room"),
        TaskEvent::Reassigned { assignee } => {
            format!("Gave {title} to {}, its status kept", n.agent(*assignee))
        }
        TaskEvent::ProgressNoted(p) => match p.done {
            Some(done) => format!(
                "Progress on {title}, {}%: {}",
                done.value(),
                snippet(&p.note)
            ),
            None => format!("Progress on {title}: {}", snippet(&p.note)),
        },
        TaskEvent::EffortChanged(e) => {
            format!("Changed the effort {title} needs to {}", words::effort(*e))
        }
        TaskEvent::PrioritySet(p) => {
            format!("Marked {title} {} in the queue", words::priority(*p))
        }
        TaskEvent::SizeSet { size, why } => {
            format!(
                "Set the size of {title} to {}: {}",
                size.words(),
                snippet(why)
            )
        }
        TaskEvent::SpecLinksSet(links) => {
            if links.is_empty() {
                format!("Cleared the spec links on {title}")
            } else {
                let listed = links
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("Linked {title} to {listed}")
            }
        }
        TaskEvent::SpecIdsSet(ids) => {
            if ids.is_empty() {
                format!("Cleared linked specifications on {title}")
            } else {
                let listed = ids
                    .iter()
                    .map(|id| n.spec_entity(*id))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("Linked {title} to {listed}")
            }
        }
        TaskEvent::Reported(r) => format!(
            "Reported on {title}, {}: {}",
            match r.outcome {
                Outcome::Completed => "done",
                Outcome::Failed(_) => "failed",
            },
            snippet(&r.summary)
        ),
        TaskEvent::Reviewed(Verdict::Accept) => format!("Approved the work on {title}"),
        TaskEvent::Reviewed(Verdict::SendBack { note, .. }) => {
            format!("Requested changes on {title}: {}", snippet(note))
        }
        TaskEvent::Reviewed(Verdict::Discard { reason }) => {
            format!("Cancelled {title} at review: {}", snippet(reason))
        }
        TaskEvent::Cancelled { reason } => format!("Cancelled {title}: {}", snippet(reason)),
        TaskEvent::Merged { .. } => format!("Merged the work on {title}"),
        TaskEvent::MergeFailed { conflict, by } => format!(
            "The merge of {title} did not happen, {}: {}",
            by.words(),
            snippet(conflict)
        ),
        TaskEvent::Closed => reflection_end(n, task),
        TaskEvent::Reopened { .. } => {
            format!("Opened {title} again for the builder's comments on its lines")
        }
    }
}

pub fn job(n: &Names, does: &ProjectJob) -> String {
    match does {
        ProjectJob::Wake { agent, note, .. } => {
            format!("a wake-up for {}: {}", n.agent(*agent), snippet(note))
        }
        ProjectJob::Delegate { to, title, .. } => {
            format!("the task {} for {}", quote(title), n.agent(*to))
        }
        ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { driver }) => {
            format!("the end of {}'s warm period", n.driver_agent(*driver))
        }
        ProjectJob::Routine(ProjectRoutine::WaitDeadline { agent, .. }) => {
            format!("the deadline of {}'s wait", n.agent(*agent))
        }
        ProjectJob::Routine(ProjectRoutine::DriverWaitDeadline { agent }) => {
            format!("the deadline of {}'s wait for a driver", n.agent(*agent))
        }
        ProjectJob::Routine(ProjectRoutine::RoundTime { round }) => {
            format!("the end of round {round}'s time")
        }
        ProjectJob::Routine(ProjectRoutine::Reflect) => "the scheduled reflection".into(),
        ProjectJob::Routine(ProjectRoutine::Watchdog) => {
            "the watchdog's next look for stuck work".into()
        }
        ProjectJob::Routine(ProjectRoutine::AfterMerge) => {
            "the after-merge command's look at whether main is quiet".into()
        }
        ProjectJob::Routine(ProjectRoutine::RetryDrivers { agent }) => {
            format!(
                "another try for {}, whose drivers kept failing",
                n.agent(*agent)
            )
        }
    }
}

fn trial_change(n: &Names, change: &TrialChange) -> String {
    match change {
        TrialChange::EditSkill { skill, .. } => format!("a change to the skill {}", skill.name.0),
        TrialChange::NewSkill { skill, .. } => format!("a new skill, {}", skill.name.0),
        TrialChange::CompactMemory { agent, .. } => {
            format!("compacting {}'s memory", n.agent(*agent))
        }
    }
}

fn trial_event(n: &Names, trial: TrialId, event: &TrialEvent) -> String {
    let about = n
        .project
        .trial(trial)
        .map_or_else(|| "a trial".into(), |t| trial_change(n, &t.trial.change));
    match event {
        TrialEvent::Started => format!("Started the trial of {about}"),
        TrialEvent::RunFinished(r) => format!(
            "A {} run of the trial of {about} passed {} of {} checks",
            match r.arm {
                x100_core::trial::Arm::Baseline => "baseline",
                x100_core::trial::Arm::Changed => "changed",
            },
            r.checks_passed,
            r.checks_total
        ),
        TrialEvent::Scored(TrialVerdict::Supports) => format!("The trial of {about} supports it"),
        TrialEvent::Scored(TrialVerdict::DoesNotSupport) => {
            format!("The trial of {about} does not support it")
        }
        TrialEvent::Committed { .. } => format!("Committed {about}, which the trial supported"),
        TrialEvent::Discarded { why } => format!("Dropped {about}: {why}"),
        TrialEvent::Stopped { why } => format!("Stopped the trial of {about}: {why}"),
    }
}

pub(crate) fn quote(s: &str) -> String {
    format!("\u{201c}{s}\u{201d}")
}

/// The first line of `s`, cut to a length a log line can hold.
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

/// The daemon's line for a step of moving onto a new build of itself, as its log records it: a
/// sentence without a full stop, said by x100.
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
