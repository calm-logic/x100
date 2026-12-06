use std::cmp::Reverse;
use std::collections::BTreeMap;

use serde::Serialize;

use crate::check::Checked;
use crate::plan::{Kind, Node};
use crate::state::{NodeState, State, Status};

#[derive(Debug, Default)]
pub struct Usage {
    pub running: u32,
    pub used: BTreeMap<String, u32>,
}

#[derive(Debug, Serialize)]
pub struct Claim {
    pub id: String,
    pub attempt: String,
    pub kind: Kind,
    pub resources: Vec<String>,
    pub est_min: u32,
    pub budget_min: u32,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub harness: Option<String>,
    pub reuse: Option<String>,
    pub skills: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct HeldBack {
    pub id: String,
    pub why: String,
}

#[derive(Debug, Serialize)]
pub struct Claimed {
    pub claimed: Vec<Claim>,
    pub held_back: Vec<HeldBack>,
}

enum Blocker {
    Concurrency(u32),
    Class(String, u32),
}

impl Blocker {
    fn message(&self) -> String {
        match self {
            Blocker::Concurrency(cap) => format!("max_concurrent {cap} is reached"),
            Blocker::Class(class, cap) => format!("class `{class}` is at its limit {cap}"),
        }
    }
}

pub fn usage(checked: &Checked, state: &State) -> Usage {
    let mut usage = Usage::default();
    for (id, node_state) in &state.nodes {
        if !node_state.status.holds_capacity() {
            continue;
        }
        usage.running += 1;
        let Some(&i) = checked.graph.index.get(id) else {
            continue;
        };
        for class in &checked.plan.nodes[i].resources {
            *usage.used.entry(class.clone()).or_default() += 1;
        }
    }
    usage
}

fn waiting_for(checked: &Checked, state: &State, i: usize) -> Vec<String> {
    checked.graph.preds[i]
        .iter()
        .map(|&p| &checked.plan.nodes[p].id)
        .filter(|id| state.status_of(id) != Status::Done)
        .cloned()
        .collect()
}

pub fn is_ready(checked: &Checked, state: &State, i: usize) -> bool {
    let id = &checked.plan.nodes[i].id;
    let startable = match state.status_of(id) {
        Status::Pending => true,
        Status::Failed => state.failures_of(id) < checked.plan.limits.max_attempts,
        _ => false,
    };
    startable && waiting_for(checked, state, i).is_empty()
}

pub fn why_not_ready(checked: &Checked, state: &State, i: usize) -> String {
    let id = &checked.plan.nodes[i].id;
    let waiting = waiting_for(checked, state, i);
    match state.status_of(id) {
        Status::Done => "it is already done".to_owned(),
        Status::Claimed | Status::Running | Status::Uncertain => {
            "an attempt of it is outstanding: finish or release it first".to_owned()
        }
        Status::Blocked => "it is blocked: release it or re-plan".to_owned(),
        Status::Failed if state.failures_of(id) >= checked.plan.limits.max_attempts => format!(
            "it failed {} times, which is max_attempts: re-plan",
            state.failures_of(id)
        ),
        _ if !waiting.is_empty() => format!("it waits for: {}", waiting.join(", ")),
        _ => "it is not ready".to_owned(),
    }
}

fn priority(checked: &Checked, i: usize) -> (Reverse<u32>, Reverse<usize>, bool, &str) {
    let node = &checked.plan.nodes[i];
    (
        Reverse(checked.graph.bottom[i]),
        Reverse(checked.graph.succs[i].len()),
        node.kind == Kind::Work,
        node.id.as_str(),
    )
}

pub fn ready_in_order(checked: &Checked, state: &State) -> Vec<usize> {
    let mut ready: Vec<usize> = (0..checked.plan.nodes.len())
        .filter(|&i| is_ready(checked, state, i))
        .collect();
    ready.sort_by_key(|&i| priority(checked, i));
    ready
}

fn fit(checked: &Checked, usage: &Usage, node: &Node, reserve: u32) -> Result<(), Blocker> {
    let limits = &checked.plan.limits;
    if usage.running + reserve + 1 > limits.max_concurrent {
        return Err(Blocker::Concurrency(limits.max_concurrent));
    }
    for class in &node.resources {
        let cap = limits.classes[class];
        if usage.used.get(class).copied().unwrap_or(0) + 1 > cap {
            return Err(Blocker::Class(class.clone(), cap));
        }
    }
    Ok(())
}

fn take(checked: &Checked, state: &mut State, usage: &mut Usage, i: usize, now: u64) -> Claim {
    let node = &checked.plan.nodes[i];
    let defaults = &checked.plan.defaults;
    usage.running += 1;
    for class in &node.resources {
        *usage.used.entry(class.clone()).or_default() += 1;
    }
    let attempt = state.new_attempt();
    let entry = state
        .nodes
        .entry(node.id.clone())
        .or_insert_with(NodeState::pending);
    entry.status = Status::Claimed;
    entry.attempt = Some(attempt.clone());
    entry.handle = None;
    entry.reason = None;
    entry.claimed_at = now;
    entry.elapsed_min = None;
    Claim {
        id: node.id.clone(),
        attempt,
        kind: node.kind,
        resources: node.resources.clone(),
        est_min: node.est_min,
        budget_min: node.budget_min,
        model: node.model(defaults).map(str::to_owned),
        effort: node.effort(defaults).map(str::to_owned),
        harness: node.harness(defaults).map(str::to_owned),
        reuse: node.reuse.clone(),
        skills: node.skills.clone(),
    }
}

pub fn claim(
    checked: &Checked,
    state: &mut State,
    now: u64,
    only: Option<&str>,
) -> Result<Claimed, String> {
    let candidates = match only {
        None => ready_in_order(checked, state),
        Some(id) => {
            let i = *checked
                .graph
                .index
                .get(id)
                .ok_or_else(|| format!("`{id}` is not a node of the plan"))?;
            if !is_ready(checked, state, i) {
                return Err(format!(
                    "`{id}` cannot start: {}",
                    why_not_ready(checked, state, i)
                ));
            }
            vec![i]
        }
    };
    let mut usage = usage(checked, state);
    let mut out = Claimed {
        claimed: Vec::new(),
        held_back: Vec::new(),
    };
    let mut reserve = 0;
    for i in candidates {
        let node = &checked.plan.nodes[i];
        let reserved = if only.is_some() { 0 } else { reserve };
        match fit(checked, &usage, node, reserved) {
            Ok(()) => out.claimed.push(take(checked, state, &mut usage, i, now)),
            Err(blocker) => {
                if matches!(blocker, Blocker::Class(..)) {
                    reserve = 1;
                }
                out.held_back.push(HeldBack {
                    id: node.id.clone(),
                    why: blocker.message(),
                });
            }
        }
    }
    if let (Some(id), Some(held)) = (only, out.held_back.first()) {
        return Err(format!("`{id}` cannot start: {}", held.why));
    }
    Ok(out)
}
