//! `message`, `wait`, `schedule` and `cancel_job`.

use x100_core::agent::AgentEvent;
use x100_core::event::ProjectEvent;
use x100_core::id::{FileId, JobId, MessageId, TaskId, WaitId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::message::{Message, Route};
use x100_core::party::{Actor, Party};
use x100_core::task::{Progress, TaskEvent, TaskState};
use x100_core::time::Timestamp;
use x100_core::tool::{JobRequest, Recipient, Subject};
use x100_core::wait::Wait;

use serde_json::json;

use super::{At, END_THE_TURN, Plan, Refusal, observe, who};
use crate::ids::new_id;
use crate::settle::deliver;

pub(super) fn message(
    at: &At,
    to: Recipient,
    body: &str,
    attachments: &[FileId],
    in_reply_to: Option<MessageId>,
    question: &Option<x100_core::message::Question>,
) -> Result<Plan, Refusal> {
    if let Some(q) = question {
        q.validate()?;
    }
    let me = at.id();
    at.files_exist(attachments)?;
    if let Some(m) = in_reply_to {
        let Some(replied) = at.state.message(m) else {
            return Err(format!("there is no message {m} to reply to"));
        };
        // A reply joins the conversation it answers, so only a party to it may make one.
        if !at.party_to(&replied.message.route) {
            return Err(format!(
                "message {m} is not one you sent or received, so you cannot reply to it"
            ));
        }
    }
    let route = match to {
        Recipient::Builder if at.is_ceo() => Route::CeoToBuilder,
        Recipient::Builder => {
            return Err(
                "only the project lead messages the builder: comment on your task thread or include it \
                 in your report"
                    .into(),
            );
        }
        Recipient::Agent(to) => {
            at.live_agent(to)?;
            let team = &at.project.team;
            if to == me || !(team.parent(me) == Some(to) || team.is_within(to, me)) {
                return Err("message your immediate manager or an agent below you".into());
            }
            Route::Between { from: me, to }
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
            question: question.clone(),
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

impl At<'_> {
    /// Whether the caller is a party to a message on `route`: its sender or its recipient.
    pub(super) fn party_to(&self, route: &Route) -> bool {
        let me = self.id();
        match *route {
            Route::BuilderToCeo | Route::CeoToBuilder | Route::DaemonToBuilder => self.is_ceo(),
            Route::BuilderToAgent { to } => me == to,
            Route::Between { from, to } => me == from || me == to,
        }
    }
}

pub(super) fn wait(
    at: &At,
    deadline: Option<Timestamp>,
    task: TaskId,
    progress: &Progress,
    observe: Option<Subject>,
) -> Result<Plan, Refusal> {
    let me = at.id();
    // What the caller asked to see is decided first and writes nothing: a subject it may not see
    // refuses the whole call, and one that has happened already is answered at once.
    let observed = observe.map(|s| observe::of(at, s)).transpose()?;
    // An agent that handed its task on to one of its own agents still waits in it, for that
    // agent's report: the task is its own again once it accepts the work.
    let handed = handed_on_by(at, task);
    if !handed {
        at.held_task(task)?;
    }
    // The note goes on the task while it is in progress; one handed on and reported is in review.
    let in_progress = at
        .state
        .task(task)
        .is_some_and(|t| matches!(t.state, TaskState::Pending(_)) || t.state.worked_by().is_some());
    let mut events: Vec<_> = in_progress
        .then(|| {
            (
                Actor::Agent(me),
                ProjectEvent::Task {
                    task,
                    event: TaskEvent::ProgressNoted(progress.clone()),
                },
            )
        })
        .into_iter()
        .collect();
    let agent = at.state.agent(me);
    let seen = |mut reply: serde_json::Value| {
        if let Some(o) = &observed {
            reply["observed"] = o.state.clone();
        }
        reply.to_string()
    };
    // What the caller observes has happened already: it learns that at once. Nothing is waited
    // for on it, and the turn goes on, since the wait was for that and it is over.
    if let Some(o) = observed.as_ref().filter(|o| o.finished) {
        return Ok(Plan {
            events,
            reply: Some(
                json!({
                    "over": "What you observe has happened already, so there is nothing to wait \
                             for on it. Carry on with your task; `wait` again without `observe` \
                             when your own work is done.",
                    "observed": o.state,
                })
                .to_string(),
            ),
            ..Plan::default()
        });
    }
    // A `wait` while the agent waits already resumes that wait: a held `wait` that answered
    // "nothing yet" is called again so, and opens no second one.
    if let Some(open) = agent.and_then(|a| a.waits.values().next()) {
        return Ok(Plan {
            events,
            reply: Some(seen(json!({
                "wait": open.id,
                "deadline": open.deadline.as_millis(),
                "resumed": true,
                // A harness that holds the call says what comes next itself, after the hold.
                "next": END_THE_TURN,
            }))),
            ..Plan::default()
        });
    }
    // What reached the inbox already, and waits for a turn, is what a wait would wake on: there
    // is nothing to wait for. A harness that holds the call gives it in this turn; any other
    // gives it in the next.
    if agent.is_some_and(|a| a.inbox.has_waking_item()) {
        return Ok(Plan {
            events,
            reply: Some(seen(json!({
                "over": "Your inbox holds something new already, so there is nothing to wait \
                         for: it comes to you now.",
                "next": END_THE_TURN,
            }))),
            ..Plan::default()
        });
    }
    let now = at.ctx.now;
    let deadline = deadline.unwrap_or(now + at.ctx.settings.default_wait_deadline);
    if deadline <= now {
        return Err("the deadline has passed already".into());
    }
    let wait = Wait {
        id: new_id(at.ctx.clock, WaitId::new),
        deadline,
        deadline_job: new_id(at.ctx.clock, JobId::new),
    };
    let reply = observed.is_some().then(|| {
        seen(json!({
            "wait": wait.id,
            "waiting_on": "inbox",
            "deadline": wait.deadline.as_millis(),
        }))
    });
    events.extend([
        (Actor::Daemon, ProjectEvent::JobScheduled(job_of(me, &wait))),
        (
            Actor::Daemon,
            ProjectEvent::Agent {
                agent: me,
                event: AgentEvent::WaitOpened(wait),
            },
        ),
    ]);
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
                    "only managers (the project lead, team leads and manager workers) may schedule delegated \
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
