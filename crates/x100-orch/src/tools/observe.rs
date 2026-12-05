//! What `wait` reports of a subject it observes: a task, a message or a job, read only.
//!
//! Observing grants nothing. The caller must already be allowed to see the subject, by the rule
//! for its kind below, and each field returned is one the caller may see: a message's reply only
//! when the caller is a party to the reply, a job's state but never what it did. Nothing here
//! writes to the subject or to anyone's inbox.

use serde_json::{Value, json};
use x100_core::id::{JobId, MessageId, TaskId};
use x100_core::job::{JobState, ProjectJob};
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::task::{ReviewState, TaskState};
use x100_core::task_search;
use x100_core::tool::Subject;

use super::{At, Refusal, who};

/// What is known of the subject now.
pub(super) struct Observed {
    /// It has happened already, or can no longer: there is nothing to wait for on it.
    pub finished: bool,
    pub state: Value,
}

pub(super) fn of(at: &At, subject: Subject) -> Result<Observed, Refusal> {
    match subject {
        Subject::Task(task) => task_state(at, task),
        Subject::Message(message) => message_state(at, message),
        Subject::Job(job) => job_state(at, job),
    }
}

impl At<'_> {
    /// Whether the caller may see where `task` stands: the chief, anyone who delegated it or
    /// holds it, anyone above them in the team, and whoever holds a task it is part of.
    /// A task in a sibling branch is not.
    pub(super) fn observes_task(&self, task: TaskId) -> bool {
        if self.is_ceo() {
            return true;
        }
        let me = self.id();
        let team = &self.project.team;
        let own = |a: x100_core::id::AgentId| team.is_within(a, me);
        let rec = match self.state.task(task) {
            Some(rec) => rec,
            None => return false,
        };
        if rec.task.raised_by == Party::Agent(me) || self.state.holds_branch(me, task) {
            return true;
        }
        self.state.ancestry(task).into_iter().any(|t| {
            self.state
                .task(t)
                .and_then(|r| r.state.assignment())
                .is_some_and(|a| {
                    a.chain().any(|a| {
                        own(a.assignee) || matches!(a.delegator, Party::Agent(d) if own(d))
                    })
                })
        })
    }
}

fn task_state(at: &At, task: TaskId) -> Result<Observed, Refusal> {
    // A task that is not there and one that is not the caller's are refused alike.
    let rec = at
        .state
        .task(task)
        .filter(|_| at.observes_task(task))
        .ok_or_else(|| {
            format!(
                "task {task} is not one you may watch: you wait on tasks you hold, tasks you \
                 delegated and tasks below them. A task in another branch is its own manager's"
            )
        })?;
    let a = rec.state.assignment();
    let (finished, ends) = match &rec.state {
        TaskState::Done(..) => (true, "it is done and landed on main".to_owned()),
        TaskState::Cancelled(..) => (true, "it was discarded and will not be worked".to_owned()),
        TaskState::Open => (
            false,
            "nobody holds it yet: it ends when its manager delegates it, and then its \
             assignee reports it"
                .to_owned(),
        ),
        TaskState::Pending(a) => (
            false,
            format!(
                "it is queued with {}: it ends when that agent starts it and reports it",
                who(at.state, Party::Agent(a.assignee))
            ),
        ),
        TaskState::InReview(a, _, ReviewState::Requested) => (
            false,
            format!(
                "it is reported and {} reviews it: it ends when that review accepts it and it \
                 lands on main",
                who(at.state, a.reviewer())
            ),
        ),
        TaskState::InReview(a, _, ReviewState::ChangesRequested(_)) => (
            false,
            format!(
                "changes were requested: it ends when {} reports it again and it is accepted",
                who(at.state, Party::Agent(a.assignee))
            ),
        ),
        TaskState::InReview(_, _, ReviewState::Approved) => (
            false,
            "it was accepted and x100 is landing it on main".to_owned(),
        ),
        other => (
            false,
            format!(
                "it is {}: it ends when its assignee reports it and the report is accepted",
                other.name()
            ),
        ),
    };
    Ok(Observed {
        finished,
        state: json!({
            "task": task,
            "title": rec.task.title,
            "status": task_search::status_words(at.state, rec),
            "assignee": a.map(|a| who(at.state, Party::Agent(a.assignee))),
            "reviewer": a.map(|a| who(at.state, a.reviewer())),
            "finished": finished,
            "ends_when": ends,
        }),
    })
}

fn message_state(at: &At, message: MessageId) -> Result<Observed, Refusal> {
    let me = at.id();
    // A message that is not there and one the caller is no party to are refused alike.
    let rec = at
        .state
        .message(message)
        .filter(|m| at.party_to(&m.message.route))
        .ok_or_else(|| {
            format!("message {message} is not one you sent or received: you wait on your own")
        })?;
    let sent = matches!(rec.message.route, Route::Between { from, .. } if from == me)
        || (at.is_ceo() && matches!(rec.message.route, Route::CeoToBuilder));
    // The reply is shown only when the caller is a party to it as well.
    let reply = at
        .state
        .messages()
        .find(|m| m.message.in_reply_to == Some(message) && at.party_to(&m.message.route))
        .map(|m| m.message.id);
    let (finished, ends) = match (reply, sent) {
        (Some(_), _) => (true, "it has been answered".to_owned()),
        (None, true) => (
            false,
            "its reply reaches your inbox, which ends the wait".to_owned(),
        ),
        (None, false) => (
            false,
            "it waits for your reply: send one with `message` and `in_reply_to`".to_owned(),
        ),
    };
    Ok(Observed {
        finished,
        state: json!({
            "message": message,
            "sent_by_you": sent,
            "reply": reply,
            "finished": finished,
            "ends_when": ends,
        }),
    })
}

fn job_state(at: &At, job: JobId) -> Result<Observed, Refusal> {
    let me = at.id();
    let refused = || {
        format!("job {job} is not one you scheduled or one that wakes you: you wait on your own")
    };
    let rec = at.state.job(job).ok_or_else(refused)?;
    let mine = match &rec.job.does {
        ProjectJob::Wake {
            scheduled_by,
            agent,
            ..
        } => *scheduled_by == me || *agent == me,
        ProjectJob::Delegate { scheduled_by, .. } => *scheduled_by == me,
        ProjectJob::Routine(_) => false,
    };
    if !mine {
        return Err(refused());
    }
    let (finished, ends) = match &rec.state {
        JobState::Scheduled { due, every } => (
            false,
            format!(
                "it fires at {} ms{}, and what it sends reaches the inbox it is for",
                due.as_millis(),
                if every.is_some() {
                    " and again after that"
                } else {
                    ""
                }
            ),
        ),
        JobState::Done => (true, "it fired already".to_owned()),
        JobState::Cancelled => (true, "it was cancelled and will not fire".to_owned()),
    };
    Ok(Observed {
        finished,
        state: json!({
            "job": job,
            "state": rec.state.name(),
            "finished": finished,
            "ends_when": ends,
        }),
    })
}
