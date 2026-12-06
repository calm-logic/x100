use serde::Serialize;

use crate::check::Checked;
use crate::state::{NodeState, State, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Failed,
    EnvFailed,
    Blocked,
}

impl Outcome {
    pub fn named(word: &str) -> Option<Outcome> {
        match word {
            "done" => Some(Outcome::Done),
            "failed" => Some(Outcome::Failed),
            "env-failed" => Some(Outcome::EnvFailed),
            "blocked" => Some(Outcome::Blocked),
            _ => None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Outstanding {
    pub id: String,
    pub attempt: String,
    pub status: Status,
    pub handle: Option<String>,
    pub reason: Option<String>,
    pub resources: Vec<String>,
    pub in_plan: bool,
}

const OPEN: [Status; 3] = [Status::Claimed, Status::Running, Status::Uncertain];

fn current<'s>(
    state: &'s mut State,
    id: &str,
    attempt: &str,
    allowed: &[Status],
) -> Result<&'s mut NodeState, String> {
    let entry = state
        .nodes
        .get_mut(id)
        .ok_or_else(|| format!("`{id}` has no attempt: nothing was claimed"))?;
    let latest = entry.attempt.as_deref().unwrap_or("none");
    if latest != attempt {
        return Err(format!(
            "attempt {attempt} of `{id}` is not its current attempt ({latest}): a late or \
             duplicate report from an earlier attempt, ignored"
        ));
    }
    if !allowed.contains(&entry.status) {
        return Err(format!(
            "attempt {attempt} of `{id}` is {:?}, which this cannot change",
            entry.status
        ));
    }
    Ok(entry)
}

pub fn launched(state: &mut State, id: &str, attempt: &str, handle: &str) -> Result<(), String> {
    if handle.trim().is_empty() {
        return Err("handle cannot be empty".to_owned());
    }
    let entry = current(state, id, attempt, &OPEN)?;
    if entry.status == Status::Running {
        return Err(format!(
            "attempt {attempt} of `{id}` is already running with handle `{}`",
            entry.handle.as_deref().unwrap_or("")
        ));
    }
    entry.status = Status::Running;
    entry.handle = Some(handle.to_owned());
    entry.reason = None;
    Ok(())
}

pub fn uncertain(
    state: &mut State,
    id: &str,
    attempt: &str,
    reason: Option<String>,
) -> Result<(), String> {
    let entry = current(state, id, attempt, &[Status::Claimed, Status::Running])?;
    entry.status = Status::Uncertain;
    entry.reason = reason;
    Ok(())
}

pub fn mark(
    state: &mut State,
    id: &str,
    attempt: &str,
    outcome: Outcome,
    reason: Option<String>,
    now: u64,
) -> Result<(), String> {
    let entry = current(state, id, attempt, &OPEN)?;
    entry.elapsed_min = Some(now.saturating_sub(entry.claimed_at).div_ceil(60));
    entry.reason = reason;
    entry.resources.clear();
    entry.status = match outcome {
        Outcome::Done => Status::Done,
        Outcome::Blocked => Status::Blocked,
        Outcome::Failed => {
            entry.failures += 1;
            Status::Failed
        }
        Outcome::EnvFailed => {
            entry.env_failures += 1;
            Status::Failed
        }
    };
    Ok(())
}

pub fn release(
    state: &mut State,
    id: &str,
    attempt: &str,
    reason: Option<String>,
) -> Result<(), String> {
    let entry = current(
        state,
        id,
        attempt,
        &[
            Status::Claimed,
            Status::Running,
            Status::Uncertain,
            Status::Blocked,
        ],
    )?;
    entry.status = Status::Pending;
    entry.handle = None;
    entry.reason = reason;
    entry.resources.clear();
    Ok(())
}

pub fn reconcile(checked: &Checked, state: &mut State) -> Vec<Outstanding> {
    let mut out = Vec::new();
    for (id, entry) in &mut state.nodes {
        if entry.status == Status::Claimed {
            entry.status = Status::Uncertain;
            entry.reason = Some(
                "claimed, and no child was recorded: look for a child that carries this attempt id"
                    .to_owned(),
            );
        }
        if !entry.status.holds_capacity() {
            continue;
        }
        out.push(Outstanding {
            id: id.clone(),
            attempt: entry.attempt.clone().unwrap_or_default(),
            status: entry.status,
            handle: entry.handle.clone(),
            reason: entry.reason.clone(),
            resources: entry.resources.clone(),
            in_plan: checked.graph.index.contains_key(id),
        });
    }
    out
}
