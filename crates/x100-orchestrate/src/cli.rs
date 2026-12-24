use std::fmt;

use serde::Serialize;

use crate::attempts::{self, Outcome};
use crate::check::Checked;
use crate::report;
use crate::schedule;
use crate::state::{State, Store};

pub const DEFAULT_DIR: &str = "/x100/orchestration";
pub const DIR_ENV: &str = "X100_ORCHESTRATION";

const USAGE: &str = "usage: x100-orchestrate [--dir DIR] COMMAND\n\
    path\n\
    validate\n\
    replan\n\
    reset\n\
    claim [ID]\n\
    brief ID ATTEMPT\n\
    launched ID ATTEMPT HANDLE\n\
    mark ID ATTEMPT done|failed|env-failed|blocked [REASON...]\n\
    uncertain ID ATTEMPT [REASON...]\n\
    release ID ATTEMPT [REASON...]\n\
    reconcile\n\
    status";

#[derive(Debug)]
pub enum Failure {
    Usage(String),
    Refused(String),
}

impl Failure {
    pub fn code(&self) -> u8 {
        match self {
            Failure::Refused(_) => 1,
            Failure::Usage(_) => 2,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Usage(text) | Failure::Refused(text) => f.write_str(text),
        }
    }
}

fn refused(text: String) -> Failure {
    Failure::Refused(text)
}

fn refused_plan(problems: Vec<String>) -> Failure {
    let lines: Vec<String> = problems.iter().map(|p| format!("- {p}")).collect();
    Failure::Refused(format!("the plan is refused:\n{}", lines.join("\n")))
}

fn json(value: &impl Serialize) -> Result<String, Failure> {
    serde_json::to_string_pretty(value).map_err(|e| refused(e.to_string()))
}

fn reason(words: &[String]) -> Option<String> {
    (!words.is_empty()).then(|| words.join(" "))
}

fn plan_of(store: &Store) -> Result<Checked, Failure> {
    store.plan().map_err(refused_plan)
}

pub fn run(args: &[String], now: u64) -> Result<String, Failure> {
    let (dir, rest) = match args {
        [flag, dir, rest @ ..] if flag == "--dir" => (dir.as_str(), rest),
        _ => (DEFAULT_DIR, args),
    };
    let store = Store::at(dir);
    let Some((command, words)) = rest.split_first() else {
        return Err(Failure::Usage(USAGE.to_owned()));
    };
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    match (command.as_str(), words.as_slice()) {
        ("path", []) => Ok(store.plan_path().display().to_string()),
        ("validate", []) => validate(&store),
        ("replan", []) => replan(&store),
        ("reset", []) => reset(&store),
        ("status", []) => status(&store),
        ("reconcile", []) => reconcile(&store),
        ("claim", []) => claim(&store, now, None),
        ("claim", [id]) => claim(&store, now, Some(id)),
        ("brief", [id, attempt]) => brief(&store, id, attempt),
        ("launched", [id, attempt, handle]) => {
            change(&store, |s| attempts::launched(s, id, attempt, handle))
        }
        ("mark", [id, attempt, outcome, why @ ..]) => {
            let outcome = Outcome::named(outcome).ok_or_else(|| {
                Failure::Usage(format!(
                    "`{outcome}` is not done, failed, env-failed or blocked"
                ))
            })?;
            let why = reason(&owned(why));
            change(&store, |s| {
                attempts::mark(s, id, attempt, outcome, why, now)
            })
        }
        ("uncertain", [id, attempt, why @ ..]) => {
            let why = reason(&owned(why));
            change(&store, |s| attempts::uncertain(s, id, attempt, why))
        }
        ("release", [id, attempt, why @ ..]) => {
            let why = reason(&owned(why));
            change(&store, |s| attempts::release(s, id, attempt, why))
        }
        _ => Err(Failure::Usage(USAGE.to_owned())),
    }
}

fn owned(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

fn validate(store: &Store) -> Result<String, Failure> {
    let checked = plan_of(store)?;
    let (plan_id, archived_plan) = store
        .change(|state| {
            let archived = store.sync_plan(state, &checked.digest)?;
            Ok((state.plan_id.clone(), archived))
        })
        .map_err(refused)?;
    let critical = checked.graph.bottom.iter().max().copied().unwrap_or(0);
    json(&serde_json::json!({
        "ok": true,
        "plan_id": plan_id,
        "plan_digest": checked.digest,
        "archived_plan": archived_plan,
        "nodes": checked.plan.nodes.len(),
        "critical_path_min": critical,
    }))
}

fn replan(store: &Store) -> Result<String, Failure> {
    let checked = plan_of(store)?;
    let (plan_id, kept_done, outstanding) = store
        .change(|state| {
            store.replan(state, &checked.digest);
            let kept_done = checked
                .plan
                .nodes
                .iter()
                .filter(|n| state.status_of(&n.id) == crate::state::Status::Done)
                .count();
            let outstanding = state.outstanding().len();
            Ok((state.plan_id.clone(), kept_done, outstanding))
        })
        .map_err(refused)?;
    let critical = checked.graph.bottom.iter().max().copied().unwrap_or(0);
    json(&serde_json::json!({
        "ok": true,
        "plan_id": plan_id,
        "plan_digest": checked.digest,
        "nodes": checked.plan.nodes.len(),
        "critical_path_min": critical,
        "kept_done": kept_done,
        "outstanding": outstanding,
    }))
}

fn reset(store: &Store) -> Result<String, Failure> {
    let (plan_id, archived_plan) = store
        .change(|state| {
            let archived = store.reset(state)?;
            Ok((state.plan_id.clone(), archived))
        })
        .map_err(refused)?;
    json(&serde_json::json!({
        "ok": true,
        "plan_id": plan_id,
        "archived_plan": archived_plan,
    }))
}

fn status(store: &Store) -> Result<String, Failure> {
    let checked = plan_of(store)?;
    store
        .read(|state| json(&report::status(&checked, state)).map_err(|e| e.to_string()))
        .map_err(refused)
}

fn claim(store: &Store, now: u64, only: Option<&str>) -> Result<String, Failure> {
    let checked = plan_of(store)?;
    let claimed = store
        .change(|state| {
            store.sync_plan(state, &checked.digest)?;
            schedule::claim(&checked, state, now, only)
        })
        .map_err(refused)?;
    json(&claimed)
}

fn brief(store: &Store, id: &str, attempt: &str) -> Result<String, Failure> {
    let checked = plan_of(store)?;
    store
        .read(|state| {
            let entry = state.nodes.get(id);
            let current = entry.is_some_and(|e| {
                e.attempt.as_deref() == Some(attempt) && e.status.holds_capacity()
            });
            if !current {
                return Err(format!(
                    "attempt {attempt} of `{id}` is not an outstanding attempt"
                ));
            }
            report::brief(&checked, id, attempt)
        })
        .map_err(refused)
}

fn reconcile(store: &Store) -> Result<String, Failure> {
    let checked = plan_of(store)?;
    let outstanding = store
        .change(|state| Ok(attempts::reconcile(&checked, state)))
        .map_err(refused)?;
    json(&outstanding)
}

fn change(
    store: &Store,
    f: impl FnOnce(&mut State) -> Result<(), String>,
) -> Result<String, Failure> {
    store.change(f).map_err(refused)?;
    Ok("ok".to_owned())
}
