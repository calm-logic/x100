//! `message`, `wait`, `schedule` and `cancel_job`.

use x100_core::action::ActionState;
use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::id::{FileId, JobId, MessageId, TaskId, WaitId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::message::{Message, Route};
use x100_core::party::{Actor, Party};
use x100_core::task::{Outcome, Progress, ReviewState, TaskEvent, TaskState};
use x100_core::time::Timestamp;
use x100_core::tool::{JobRequest, Recipient};
use x100_core::wait::{Wait, WaitEnd, WaitOn};

use serde_json::json;
use x100_core::git::CommitId;

use super::{At, END_THE_TURN, Plan, Refusal, who};
use crate::ids::new_id;
use crate::settle::{already_over, deliver, over_at_once};

pub(super) fn message(
    at: &At,
    to: Recipient,
    body: &str,
    attachments: &[FileId],
    in_reply_to: Option<MessageId>,
) -> Result<Plan, Refusal> {
    let me = at.id();
    at.files_exist(attachments)?;
    if let Some(m) = in_reply_to
        && at.state.message(m).is_none()
    {
        return Err(format!("there is no message {m} to reply to"));
    }
    let route = match to {
        Recipient::Builder if at.is_ceo() => Route::CeoToBuilder,
        Recipient::Builder => {
            return Err(
                "only the chief messages the builder: comment on your task thread or include it \
                 in your report"
                    .into(),
            );
        }
        Recipient::Agent(_) => {
            return Err(
                "direct worker-to-worker messages are not allowed: communicate via comments on a \
                 task or specification thread with `comment` (using @mentions if needed), or hand \
                 work down with `delegate`"
                    .into(),
            );
        }
    };
    let id = new_id(at.ctx.clock, MessageId::new);
    let mut events = vec![(
        Actor::Agent(me),
        ProjectEvent::MessageSent(Message {
            id,
            route,
            body: body.to_owned(),
            attachments: attachments.to_vec(),
            in_reply_to,
        }),
    )];
    if let Recipient::Agent(a) = to {
        events.push(deliver(at.ctx.clock, a, InboxItem::Message { message: id }));
    }
    Ok(Plan {
        events,
        ..Plan::default()
    })
}

pub(super) fn wait(
    at: &At,
    on: WaitOn,
    deadline: Option<Timestamp>,
    task: TaskId,
    progress: &Progress,
) -> Result<Plan, Refusal> {
    let me = at.id();
    // An agent that handed its task on to one of its own agents still waits in it, on that
    // agent's report: the task is its own again once it accepts the work.
    let handed = handed_on_by(at, task);
    if !handed {
        at.held_task(task)?;
    }
    // The note goes on the task while its worker has the turn, and starts one still Pending; one
    // handed on and reported waits on its reviewer.
    let in_progress = at
        .state
        .task(task)
        .is_some_and(|t| matches!(t.state, TaskState::Pending(_)) || t.state.worked_by().is_some());
    let noted = |progress: &Progress| {
        in_progress.then(|| {
            (
                Actor::Agent(me),
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::ProgressNoted(progress.clone()),
                },
            )
        })
    };
    if let WaitOn::Reply { message, from } = on {
        check_reply(at, message, from)?;
    }
    // A `wait` on what the agent waits for already resumes that wait: a held `wait` that answered
    // "nothing yet" is called again so, and opens no second one.
    if let Some(open) = at
        .state
        .agent(me)
        .and_then(|a| a.waits.values().find(|w| w.on == on))
    {
        return Ok(Plan {
            events: noted(progress).into_iter().collect(),
            reply: Some(
                json!({
                    "wait": open.id,
                    "deadline": open.deadline.as_millis(),
                    "resumed": true,
                    // A harness that holds the call says what comes next itself, after the hold.
                    "next": END_THE_TURN,
                })
                .to_string(),
            ),
            ..Plan::default()
        });
    }
    let merged = check_waitable(at, on)?;
    let now = at.ctx.now;
    let deadline = deadline.unwrap_or(now + at.ctx.settings.default_wait_deadline);
    if deadline <= now {
        return Err("the deadline has passed already".into());
    }
    let id = new_id(at.ctx.clock, WaitId::new);
    let deadline_job = new_id(at.ctx.clock, JobId::new);
    let wait = Wait {
        id,
        on,
        deadline,
        deadline_job,
    };
    // What has happened already ends the wait at once, its answer saying what happened, so the
    // turn has waited; only a wait on what can no longer happen is refused.
    let over = match merged {
        Some(ended) => Some(Over::Merge(ended)),
        None => match already_over(at.state, me, &wait) {
            None => None,
            Some(WaitEnd::Satisfied) => Some(happened(at, on).ok_or(
                "there is nothing to wait for: that has happened already, and is in what you \
                 were given",
            )?),
            Some(_) => {
                return Err("there is nothing to wait for: that has become impossible".into());
            }
        },
    };
    let mut events: Vec<_> = noted(progress).into_iter().collect();
    events.extend([
        (Actor::Daemon, ProjectEvent::JobScheduled(job_of(me, &wait))),
        (
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: me,
                event: AgentEvent::WaitOpened(wait.clone()),
            },
        ),
    ]);
    let reply = over.map(|over| {
        events.extend(over_at_once(me, &wait, at.ctx.clock));
        over.reply(&wait)
    });
    Ok(Plan {
        events,
        reply,
        ..Plan::default()
    })
}

/// Whether `task` is one the caller held and handed on, which it has not had back yet: to one of
/// its own agents, or further down by that agent handing it on again.
fn handed_on_by(at: &At, task: TaskId) -> bool {
    at.state.task(task).is_some_and(|t| match &t.state {
        TaskState::Pending(a) | TaskState::InProgress(a) | TaskState::InReview(a, ..) => {
            a.handed_on_by(at.id())
        }
        _ => false,
    })
}

/// The job that ends `wait` at its deadline.
fn job_of(agent: x100_core::id::AgentId, wait: &Wait) -> Job<ProjectJob> {
    Job {
        id: wait.deadline_job,
        when: Schedule::Once { at: wait.deadline },
        does: ProjectJob::Routine(ProjectRoutine::WaitDeadline {
            agent,
            wait: wait.id,
        }),
    }
}

/// What a wait waited for, when it had happened before the `wait` call. Such a wait is carried
/// out and over at once, and its answer says what happened, so the agent need not look for it.
enum Over {
    Merge(MergeEnded),
    Report {
        task: TaskId,
        report: x100_core::task::Report,
    },
    Reply {
        reply: MessageId,
        body: String,
    },
    Decision {
        action: x100_core::id::ActionId,
        state: ActionState,
    },
    Job(JobId),
}

impl Over {
    fn reply(&self, wait: &Wait) -> String {
        let mut out = match self {
            Over::Merge(ended) => return ended.reply(wait),
            Over::Report { task, report } => {
                let mut out = json!({ "wait": wait.id, "task": task, "summary": report.summary });
                match &report.outcome {
                    Outcome::Completed => out["reported"] = json!("completed"),
                    Outcome::Failed(why) => {
                        out["reported"] = json!("failed");
                        out["why"] = json!(crate::pack::failure(why));
                    }
                }
                out["over"] = json!("The report had come already: what it says is here.");
                out
            }
            Over::Reply { reply, body } => json!({
                "wait": wait.id,
                "reply": { "message": reply, "body": body },
                "over": "The reply had come already: it is here.",
            }),
            Over::Decision { action, state } => json!({
                "wait": wait.id,
                "action": action,
                "decided": decided(*state),
                "over": "The decision had been made already.",
            }),
            Over::Job(job) => json!({
                "wait": wait.id,
                "job": job,
                "over": "The job had fired already.",
            }),
        };
        out["next"] = json!(END_THE_TURN);
        out.to_string()
    }
}

/// What came of a held action, in a word, once it is no longer held.
fn decided(state: ActionState) -> &'static str {
    match state {
        ActionState::Denied => "denied",
        ActionState::CarriedOut => "approved and carried out",
        ActionState::Failed => "approved, and it failed when carried out",
        _ => "approved",
    }
}

/// What `on` waited for, which has happened already, as the wait's answer says it.
fn happened(at: &At, on: WaitOn) -> Option<Over> {
    match on {
        WaitOn::Report(task) => at
            .state
            .task(task)?
            .state
            .report()
            .map(|report| Over::Report {
                task,
                report: report.clone(),
            }),
        WaitOn::Reply { message, .. } => {
            let reply = at.state.message(message)?.reply?;
            let body = at.state.message(reply)?.message.body.clone();
            Some(Over::Reply { reply, body })
        }
        WaitOn::Decision(action) => Some(Over::Decision {
            action,
            state: at.state.action(action)?.state,
        }),
        WaitOn::Job(job) => Some(Over::Job(job)),
        WaitOn::Merge(_) => None,
    }
}

/// How the merge of a task the caller accepted ended, when it ended before the caller's `wait` on
/// it: the accept's reply says to wait while a check runs, and a check that passes fast lands the
/// merge before a model's next call.
enum MergeEnded {
    Landed(CommitId),
    /// It did not land, and the task went back to its assignee, told why.
    WentBack(String),
}

impl MergeEnded {
    /// The wait's answer: what came of the merge, as the accept's reply says it.
    fn reply(&self, wait: &Wait) -> String {
        let mut out = json!({ "wait": wait.id });
        match self {
            MergeEnded::Landed(commit) => {
                out["merged"] = json!(commit.0);
                out["over"] = json!("It had landed already: main has its work.");
            }
            MergeEnded::WentBack(why) => {
                out["merge_failed"] = json!(why);
                out["over"] = json!(
                    "The landing had ended already without reaching main: the task went back to \
                     its assignee, who was told why. Main does not have this work."
                );
            }
        }
        out["next"] = json!(END_THE_TURN);
        out.to_string()
    }
}

fn check_reply(at: &At, message: MessageId, from: Party) -> Result<(), Refusal> {
    let m = at
        .state
        .message(message)
        .ok_or_else(|| format!("there is no message {message}"))?;
    let sent_to = match m.message.route {
        Route::Between { from: sender, to } if sender == at.id() => Party::Agent(to),
        Route::CeoToBuilder if at.is_ceo() => Party::Builder,
        _ => return Err(format!("you did not send message {message}")),
    };
    if sent_to != from {
        return Err(format!(
            "message {message} went to {}, so the reply comes from them",
            who(at.state, sent_to)
        ));
    }
    if from == Party::Builder && !m.message.is_builder_question() {
        return Err(format!(
            "message {message} does not ask the builder a question. Carry on with the work, \
             or send a question that asks for the decision you need before waiting."
        ));
    }
    Ok(())
}

/// Whether the caller may wait on a job, report, action decision or merge. Reply waits are
/// checked before an existing wait can be resumed.
fn check_waitable(at: &At, on: WaitOn) -> Result<Option<MergeEnded>, Refusal> {
    let me = at.id();
    match on {
        WaitOn::Job(job) => match at.state.job(job) {
            None => Err(format!("there is no job {job}")),
            Some(j) if matches!(j.job.does, ProjectJob::Routine(_)) => {
                Err("the daemon's own routines are not waited on".into())
            }
            Some(_) => Ok(None),
        },
        WaitOn::Report(task) => match at.state.task(task).map(|t| &t.state) {
            None => Err(format!("there is no task {task}")),
            // Handing a task on below does not take its report from whoever delegated it: that
            // report comes once the task is back with the agent it was given to.
            Some(s)
                if !s
                    .assignment()
                    .is_some_and(|a| a.delegated_by(Party::Agent(me))) =>
            {
                Err(format!(
                    "you did not delegate task {task}, so its report does not come to you"
                ))
            }
            Some(_) => Ok(None),
        },
        WaitOn::Reply { .. } => Ok(None),
        WaitOn::Decision(action) => match at.state.action(action) {
            Some(a) if a.action.agent == me => Ok(None),
            Some(_) => Err(format!("action {action} is not yours")),
            None => Err(format!("there is no action {action}")),
        },
        WaitOn::Merge(task) => {
            let t = at
                .state
                .task(task)
                .ok_or_else(|| format!("there is no task {task}"))?;
            // A task handed on is back with the agent that handed it once the merge it accepted
            // lands, under the assignment it holds it by: that merge is over.
            let back_with_me = matches!(&t.state, TaskState::InProgress(a) if a.assignee == me)
                && t.conflict.is_none();
            let review = t.state.review();
            if t.state.assignment().map(|a| a.delegator) != Some(Party::Agent(me)) {
                return match (&t.merged, back_with_me) {
                    (Some(commit), true) => Ok(Some(MergeEnded::Landed(commit.clone()))),
                    _ => Err(format!(
                        "you did not delegate task {task}, so its landing is not yours to wait on"
                    )),
                };
            }
            match (&t.state, &t.merged, &t.conflict) {
                _ if review == Some(ReviewState::Approved) => Ok(None),
                (TaskState::Done(..), Some(commit), _) => {
                    Ok(Some(MergeEnded::Landed(commit.clone())))
                }
                (TaskState::InReview(..), _, Some(why))
                    if review.is_some_and(ReviewState::workers_turn) =>
                {
                    Ok(Some(MergeEnded::WentBack(why.clone())))
                }
                (TaskState::InReview(..), _, _)
                    if review.is_some_and(ReviewState::workers_turn) =>
                {
                    Err(format!(
                        "task {task} has changes requested of its assignee and has no merge: its \
                         merge starts when you accept its next report with `review`"
                    ))
                }
                (TaskState::InReview(..), _, _) => Err(format!(
                    "task {task}'s report waits for your review, so nothing is being merged: its \
                     merge starts when you accept the report with `review`"
                )),
                (TaskState::Done(..), None, _) => Err(format!(
                    "task {task} was closed without a merge, so there is none to wait for"
                )),
                (TaskState::Cancelled(..), _, _) => Err(format!(
                    "task {task} was cancelled, so there is no merge to wait for"
                )),
                _ => Err(format!(
                    "task {task} is with its assignee and has no merge: its merge starts when \
                     you accept its next report with `review`"
                )),
            }
        }
    }
}

pub(super) fn schedule(at: &At, when: Schedule, does: &JobRequest) -> Result<Plan, Refusal> {
    let me = at.id();
    if let Schedule::Every { every, .. } = when {
        let min = at.ctx.settings.minimum_repeat;
        if every.get() < min.get() {
            return Err(format!(
                "a job repeats at most every {:?}; {:?} is too often",
                min.get(),
                every.get()
            ));
        }
    }
    let does = match does.clone() {
        JobRequest::Wake { agent, note } => {
            at.live_agent(agent)?;
            if agent != me && !at.is_my_child(agent) {
                return Err(format!(
                    "{} is not one of your agents: an agent schedules jobs for itself and the \
                     agents it delegates to",
                    who(at.state, Party::Agent(agent))
                ));
            }
            ProjectJob::Wake {
                scheduled_by: me,
                agent,
                note,
            }
        }
        JobRequest::Delegate {
            to,
            title,
            ask,
            effort,
        } => {
            if !at.is_manager() {
                return Err(
                    "only managers (chief, leads, and manager workers) may schedule delegated \
                     tasks"
                        .into(),
                );
            }
            at.live_agent(to)?;
            if !at.is_my_child(to) {
                return Err(format!(
                    "{} is not one of your agents: a job delegates only to the agents you \
                     delegate to",
                    who(at.state, Party::Agent(to))
                ));
            }
            if title.trim().is_empty() {
                return Err("a task needs a title".into());
            }
            // Each firing's task is part of the work the scheduler is doing now.
            let parent = at
                .driver_task()
                .or_else(|| at.state.current_task(me).map(|t| t.task.id))
                .ok_or(
                    "you hold no task, and a scheduled task is part of the task it serves: \
                 schedule it while you hold that task",
                )?;
            ProjectJob::Delegate {
                scheduled_by: me,
                to,
                title,
                ask,
                effort,
                parent: Some(parent),
                parent_tier: at.driver_tier(),
            }
        }
    };
    let job = Job {
        id: new_id(at.ctx.clock, JobId::new),
        when,
        does,
    };
    Ok(Plan {
        events: vec![(Actor::Agent(me), ProjectEvent::JobScheduled(job))],
        ..Plan::default()
    })
}

pub(super) fn cancel(at: &At, job: JobId) -> Result<Plan, Refusal> {
    let me = at.id();
    let rec = at
        .state
        .job(job)
        .ok_or_else(|| format!("there is no job {job}"))?;
    let mine = match &rec.job.does {
        ProjectJob::Wake { scheduled_by, .. } | ProjectJob::Delegate { scheduled_by, .. } => {
            *scheduled_by == me
        }
        ProjectJob::Routine(_) => false,
    };
    if !mine {
        return Err(format!(
            "you did not schedule job {job}: an agent cancels only its own"
        ));
    }
    if !matches!(rec.state, JobState::Scheduled { .. }) {
        return Err(format!("job {job} is {}, not scheduled", rec.state.name()));
    }
    let event = ProjectEvent::Job {
        job,
        event: JobEvent::Cancelled {
            by: Actor::Agent(me),
        },
    };
    Ok(Plan {
        events: vec![(Actor::Agent(me), event)],
        ..Plan::default()
    })
}
