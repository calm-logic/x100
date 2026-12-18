use std::fmt::Write as _;

use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, TaskId};
use x100_core::run::{
    EndReason, Failure, Handoff, HandoffCause, InFlight, LeaseStart, LeaseState, PlannedReason,
    StopReason, TakeoverCause,
};

use super::history::History;
use crate::tools::Tool;

pub(super) const STOPPED_WITH_IT: &str = "Every process it had started stopped with it: \
     background commands, checks and builds, and processes from `start_process`. None of them is \
     running now and none will report back, so do not wait on one. Start again any you still need.";

pub(super) fn reason(
    state: &ProjectState,
    agent: AgentId,
    why: &LeaseStart,
    continues: Option<x100_core::id::RunId>,
    history: &History,
) -> String {
    let h = match why {
        LeaseStart::NewTask { task } => {
            return format!("A new task, {task}, reached you.{}", previous(state, agent));
        }
        LeaseStart::Wake => {
            return format!("Something reached your inbox.{}", previous(state, agent));
        }
        LeaseStart::Resumed { from } if continues == Some(from.run) => {
            return format!(
                "Resuming the conversation of connection {from}. {}",
                continued(state, from.run, "You have that conversation above.")
            );
        }
        LeaseStart::Resumed { from } => {
            return format!("Resuming the conversation of connection {from}.");
        }
        LeaseStart::Continued { from, why } => {
            return continued(
                state,
                *from,
                &format!(
                    "This connection starts without that conversation, since {}: read it with \
                     `thread` (thread \"{from}\") for what you did and learned there before \
                     you start.",
                    why.words()
                ),
            );
        }
        LeaseStart::Handoff(h) => h,
    };
    let mut text = format!(
        "You take over the work of your previous connection, {}, which {}.",
        h.replaces,
        cause(&h.cause)
    );
    if matches!(
        h.cause,
        HandoffCause::Takeover(
            TakeoverCause::Failed(Failure::DaemonRestarted)
                | TakeoverCause::Stopped(StopReason::DaemonRestarted)
        )
    ) {
        text.push(' ');
        text.push_str(STOPPED_WITH_IT);
    }
    text.push(' ');
    text.push_str(&in_flight(h, history));
    text.push_str(
        " Your sandbox, your files and your task are as it left them. Carry on from the progress \
         note and the records above, and do again nothing the calls above say took effect.",
    );
    text
}

fn continued(state: &ProjectState, from: x100_core::id::RunId, conversation: &str) -> String {
    let Some(run) = state.run(from) else {
        return format!("A new task reached you. It continues your earlier run {from}.");
    };
    let thread = x100_core::thread::ThreadKey::run(run.run.agent, from);
    let worked = match run.run.task.and_then(|t| state.task(t)) {
        Some(t) => {
            let outcome = t.state.report().map_or_else(
                || "no report".to_owned(),
                |r| match r.outcome {
                    x100_core::task::Outcome::Completed => {
                        format!("its report: {}", super::one_line(&r.summary, 200))
                    }
                    x100_core::task::Outcome::Failed(_) => {
                        format!(
                            "its report of a failure: {}",
                            super::one_line(&r.summary, 200)
                        )
                    }
                },
            );
            format!(
                " There you worked on task {} \"{}\", which is {} with {outcome}.",
                t.task.id,
                t.task.title,
                t.state.name()
            )
        }
        None => String::new(),
    };
    format!(
        "CONTINUES: a new task reached you, and it continues your earlier run {from}, whose \
         thread is {thread}.{worked} {conversation}\nContinues: {from}\n"
    )
}

pub(crate) fn moved_on(from: Option<TaskId>, to: Option<TaskId>) -> String {
    let from = from.map_or_else(|| "your last work".to_owned(), |t| format!("task {t}"));
    let to = to.map_or_else(|| "what reached you".to_owned(), |t| format!("task {t}"));
    format!(
        "YOU MOVED ON: this conversation goes on from {from} to {to}, in a new connection. Your \
         sandbox and working directory are now that task's own copy of the project, on a branch \
         of its own: work in your current working directory, not in paths named earlier in this \
         conversation, which are not there. The earlier task's work stays as you left it.\n"
    )
}

pub(crate) fn times(n: u32) -> String {
    match n {
        1 => "once".to_owned(),
        2 => "twice in a row".to_owned(),
        n => format!("{n} times in a row"),
    }
}

pub(crate) fn last_turn(reason: PlannedReason, task: Option<TaskId>) -> String {
    let mut text = format!(
        "HAND OFF: this connection ends after this, since {}. Another connection carries the task \
         on from your records. Bring the task's progress note up to date with `task` `update`: what is \
         done, what is next, and what was decided. Start no \
         new work, and stop once the note is written.",
        planned(reason)
    );
    if let Some(task) = task {
        let _ = write!(text, "\nTask: {task}");
    }
    text
}

fn cause(cause: &HandoffCause) -> String {
    match cause {
        HandoffCause::Takeover(TakeoverCause::Failed(f)) => format!("failed: {}", failure(f)),
        HandoffCause::Takeover(TakeoverCause::Stopped(s)) => match s {
            StopReason::DaemonRestarted => "stopped when the daemon restarted".into(),
            StopReason::StoppedByBuilder => {
                "stopped by the builder, who has now started the work again".into()
            }
            StopReason::AccessTakenBack => {
                "stopped when the builder took back a path the project's sandboxes showed; your \
                 new sandbox does not show it"
                    .into()
            }
        },
        HandoffCause::Planned(p) => format!(
            "handed the task on after bringing its progress note up to date, since {}",
            planned(*p)
        ),
    }
}

fn planned(reason: PlannedReason) -> &'static str {
    match reason {
        PlannedReason::ContextFull => "its context passed the daemon's share of the window",
        PlannedReason::EffortChanged => "the task's effort changed and it no longer fits",
        PlannedReason::Disallowed => "the builder disallowed its harness or model",
        PlannedReason::RangeNarrowed => "the agent's effort range was narrowed below it",
        PlannedReason::Picked => "the builder picked another model in the chat",
    }
}

pub(super) fn failure(f: &Failure) -> String {
    match f {
        Failure::ProcessExited { code: Some(code) } => {
            format!("its process exited with code {code}")
        }
        Failure::ProcessExited { code: None } => "its process was killed".into(),
        Failure::StreamBroke => "its output stream broke".into(),
        Failure::Error { detail, .. } => format!("it reported an error, {detail}"),
        Failure::Stalled { silent_for } => format!(
            "it was silent for {} seconds, past the stall timeout",
            silent_for.as_secs()
        ),
        Failure::LastTurnFailed => {
            "its last work before a planned handoff failed or ran out of time".into()
        }
        Failure::DaemonRestarted => "the daemon restarted while it was working".into(),
        Failure::Unusable { detail, .. } => format!("it could not start, {detail}"),
        Failure::PromptTooLong { detail } => format!(
            "its prompt was longer than its model's context window ({detail}), so this start \
             pack and what you are given are shorter, and inbox items that do not fit wait until \
             later"
        ),
    }
}

pub(super) fn kind(f: &Failure) -> &'static str {
    match f {
        Failure::ProcessExited { .. } => "process_exited",
        Failure::StreamBroke => "stream_broke",
        Failure::Error { .. } => "error",
        Failure::Stalled { .. } => "stalled",
        Failure::LastTurnFailed => "last_turn_failed",
        Failure::DaemonRestarted => "daemon_restarted",
        Failure::Unusable { .. } => "unusable",
        Failure::PromptTooLong { .. } => "prompt_too_long",
    }
}

fn in_flight(h: &Handoff, history: &History) -> String {
    match &h.in_flight {
        InFlight::Nothing => "Nothing it started was in flight when it stopped.".into(),
        InFlight::ToolCall { action } => {
            let Some(call) = history.calls.iter().find(|c| c.action == *action) else {
                return format!(
                    "It was making a daemon tool call when it stopped, action {action}, which the \
                     daemon finished; it changed nothing that is recorded."
                );
            };
            let result = match &call.result {
                Some(Ok(r)) => format!(
                    "it took effect, and its result was: {}",
                    super::one_line(r, 240)
                ),
                Some(Err(e)) => format!("it was refused: {}", super::one_line(e, 240)),
                None => "it is still being carried out".into(),
            };
            format!(
                "It was making a daemon tool call when it stopped, {} (action {action}), which the \
                 daemon finished: {result}. Do not make it again.",
                Tool::of(&call.call).name()
            )
        }
        InFlight::Command { command } => format!(
            "It was running the command `{command}` when it stopped. Its outcome is unknown: \
             check what it did before relying on it."
        ),
    }
}

fn previous(state: &ProjectState, agent: AgentId) -> String {
    let previous = state.agent(agent).and_then(|a| {
        a.leases
            .iter()
            .rev()
            .filter_map(|d| state.lease(*d))
            .find(|d| !d.state.is_live())
    });
    let Some(d) = previous else {
        return String::new();
    };
    let ended = match &d.state {
        LeaseState::Failed(f) => format!("failed ({}); what it was doing is lost", failure(f)),
        LeaseState::Ended(EndReason::Retired(r)) => format!("retired ({r:?})"),
        LeaseState::Ended(EndReason::Stopped(s)) => format!("was stopped ({s:?})"),
        LeaseState::Ended(other) => format!("ended ({other:?})"),
        _ => "ended".to_owned(),
    };
    let stopped = match &d.state {
        LeaseState::Failed(Failure::DaemonRestarted)
        | LeaseState::Ended(EndReason::Stopped(StopReason::DaemonRestarted)) => {
            format!(" {STOPPED_WITH_IT}")
        }
        _ => String::new(),
    };
    format!(
        " Your previous connection, {}, {ended}.{stopped} Carry on from the progress note and the \
         records above.",
        d.lease
    )
}
