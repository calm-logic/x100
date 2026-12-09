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

pub(super) fn post_to_lead(
    at: &At,
    text: &str,
    attachments: &[FileId],
    in_reply_to: Option<x100_core::comment::ReplyId>,
    mentions: &[x100_core::id::AgentId],
    question: &Option<x100_core::message::Question>,
) -> Result<Plan, Refusal> {
    if !at.is_lead() {
        return Err(
            "only the project lead posts to `lead`: post to your task thread or include it \
             in your report"
                .into(),
        );
    }
    if text.trim().is_empty() {
        return Err("a post needs some text".into());
    }
    if !mentions.is_empty() {
        return Err("`mentions` are for task posts, not `lead`".into());
    }
    if let Some(q) = question {
        q.validate()?;
    }
    at.files_exist(attachments)?;
    let reply_to = match in_reply_to {
        None => None,
        Some(x100_core::comment::ReplyId::Message(m)) => {
            let Some(replied) = at.state.message(m) else {
                return Err(format!("there is no message {m} to reply to"));
            };
            if !at.party_to(&replied.message.route) {
                return Err(format!(
                    "message {m} is not one you sent or received, so you cannot reply to it"
                ));
            }
            Some(m)
        }
        Some(x100_core::comment::ReplyId::Comment(c)) => {
            return Err(format!(
                "comment {c} is not a message in the lead thread: pass a message id (`msg_...`)"
            ));
        }
    };
    let me = at.id();
    let id = new_id(at.ctx.clock, MessageId::new);
    Ok(Plan {
        events: vec![(
            Actor::Agent(me),
            ProjectEvent::MessageSent(Message {
                id,
                route: Route::LeadToBuilder,
                body: text.to_owned(),
                attachments: attachments.to_vec(),
                in_reply_to: reply_to,
                question: question.clone(),
            }),
        )],
        ..Plan::default()
    })
}

pub(super) fn message(
    at: &At,
    to: Recipient,
    body: &str,
    attachments: &[FileId],
    in_reply_to: Option<MessageId>,
) -> Result<Plan, Refusal> {
    let me = at.id();
    at.files_exist(attachments)?;
    if let Some(m) = in_reply_to {
        let Some(replied) = at.state.message(m) else {
            return Err(format!("there is no message {m} to reply to"));
        };
        if !at.party_to(&replied.message.route) {
            return Err(format!(
                "message {m} is not one you sent or received, so you cannot reply to it"
            ));
        }
    }
    let Recipient::Agent(to) = to;
    at.live_agent(to)?;
    if to == me || !(at.state.parent_of(me) == Some(to) || at.state.descends_from(to, me)) {
        return Err(
            "message the agent that delegated to you or an agent whose run is under yours".into(),
        );
    }
    let route = Route::Between { from: me, to };
    let id = new_id(at.ctx.clock, MessageId::new);
    let events = vec![
        (
            Actor::Agent(me),
            ProjectEvent::MessageSent(Message {
                id,
                route,
                body: body.to_owned(),
                attachments: attachments.to_vec(),
                in_reply_to,
                question: None,
            }),
        ),
        deliver(at.ctx.clock, to, InboxItem::Message { message: id }),
    ];
    Ok(Plan {
        events,
        ..Plan::default()
    })
}

impl At<'_> {
    pub(super) fn party_to(&self, route: &Route) -> bool {
        let me = self.id();
        match *route {
            Route::BuilderToLead | Route::LeadToBuilder | Route::DaemonToBuilder => self.is_lead(),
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
    let observed = observe.map(|s| observe::of(at, s)).transpose()?;
    let handed = handed_on_by(at, task);
    if !handed {
        at.held_task(task)?;
    }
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
    if let Some(open) = agent.and_then(|a| a.waits.values().next()) {
        return Ok(Plan {
            events,
            reply: Some(seen(json!({
                "wait": open.id,
                "deadline": open.deadline.as_millis(),
                "resumed": true,
                "next": END_THE_TURN,
            }))),
            ..Plan::default()
        });
    }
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

fn handed_on_by(at: &At, task: TaskId) -> bool {
    at.state.task(task).is_some_and(|t| match &t.state {
        TaskState::Pending(a) | TaskState::InProgress(a) | TaskState::InReview(a, ..) => {
            a.handed_on_by(at.id())
        }
        _ => false,
    })
}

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
            if agent != me && !at.is_my_delegate(agent) {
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
            name,
            reuse,
            title,
            ask,
            effort,
        } => {
            if let Some(run) = reuse {
                if name.is_some() {
                    return Err(
                        "`reuse` keeps the agent of the run you reuse, and its name: \
                                leave `name` out"
                            .into(),
                    );
                }
                let lasting = at
                    .state
                    .reuse_refused(me, run)
                    .filter(|w| !w.is_transient());
                if let Some(why) = lasting {
                    return Err(super::work::reuse_refusal(run, why));
                }
            }
            if name
                .as_deref()
                .is_some_and(x100_core::agent::takes_leads_name)
            {
                return Err(format!(
                    "`{}` is the project lead's name: name the agent for the work it does",
                    x100_core::agent::LEAD_NAME
                ));
            }
            if title.trim().is_empty() {
                return Err("a task needs a title".into());
            }
            super::work::admitted(at)?;
            let parent = at
                .lease_task()
                .or_else(|| at.state.current_task(me).map(|t| t.task.id))
                .ok_or(
                    "you hold no task, and a scheduled task is part of the task it belongs to: \
                 schedule it while you hold that task",
                )?;
            ProjectJob::Delegate {
                scheduled_by: me,
                name: x100_core::agent::agent_name(name.as_deref(), &title),
                reuse,
                title,
                ask,
                effort,
                parent: Some(parent),
                parent_tier: at.lease_tier(),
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
