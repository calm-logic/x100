use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Serialize;

use crate::check::Checked;
use crate::plan::{CacheUse, Kind};
use crate::schedule;
use crate::state::{State, Status};

const SLIP_MIN: u64 = 15;

#[derive(Serialize)]
struct NodeLine<'a> {
    id: &'a str,
    kind: Kind,
    status: Status,
    attempt: Option<&'a str>,
    handle: Option<&'a str>,
    failures: u32,
    env_failures: u32,
    reason: Option<&'a str>,
    est_min: u32,
    elapsed_min: Option<u64>,
    ready: bool,
    path_min: u32,
}

#[derive(Serialize)]
pub struct Report<'a> {
    plan_id: &'a str,
    plan_changed: bool,
    done: usize,
    total: usize,
    running: u32,
    max_concurrent: u32,
    used: BTreeMap<String, u32>,
    class_limits: &'a BTreeMap<String, u32>,
    remaining_critical_min: u32,
    replan: Vec<String>,
    not_in_plan: Vec<&'a str>,
    nodes: Vec<NodeLine<'a>>,
}

pub fn status<'a>(checked: &'a Checked, state: &'a State) -> Report<'a> {
    let plan = &checked.plan;
    let usage = schedule::usage(state);
    let nodes: Vec<NodeLine> = plan
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let entry = state.nodes.get(&node.id);
            NodeLine {
                id: &node.id,
                kind: node.kind,
                status: state.status_of(&node.id),
                attempt: entry.and_then(|e| e.attempt.as_deref()),
                handle: entry.and_then(|e| e.handle.as_deref()),
                failures: state.failures_of(&node.id),
                env_failures: state.env_failures_of(&node.id),
                reason: entry.and_then(|e| e.reason.as_deref()),
                est_min: node.est_min,
                elapsed_min: entry.and_then(|e| e.elapsed_min),
                ready: schedule::is_ready(checked, state, i),
                path_min: checked.graph.bottom[i],
            }
        })
        .collect();
    let remaining_critical_min = nodes
        .iter()
        .filter(|n| n.status != Status::Done)
        .map(|n| n.path_min)
        .max()
        .unwrap_or(0);
    let plan_changed = state
        .plan_digest
        .as_deref()
        .is_some_and(|digest| digest != checked.digest);
    Report {
        plan_id: &state.plan_id,
        plan_changed,
        done: nodes.iter().filter(|n| n.status == Status::Done).count(),
        total: nodes.len(),
        running: usage.running,
        max_concurrent: plan.limits.max_concurrent,
        used: usage.used,
        class_limits: &plan.limits.classes,
        remaining_critical_min,
        replan: replan_reasons(checked, state),
        not_in_plan: state
            .nodes
            .keys()
            .filter(|id| !checked.graph.index.contains_key(*id))
            .map(String::as_str)
            .collect(),
        nodes,
    }
}

fn critical_path_done(checked: &Checked, state: &State) -> (u64, u64) {
    let n = checked.plan.nodes.len();
    let mut est_path = vec![0u64; n];
    let mut actual_path = vec![0u64; n];
    for &i in &checked.graph.order {
        let prev_est = checked.graph.preds[i]
            .iter()
            .map(|&p| est_path[p])
            .max()
            .unwrap_or(0);
        let prev_actual = checked.graph.preds[i]
            .iter()
            .map(|&p| actual_path[p])
            .max()
            .unwrap_or(0);
        if let Some(entry) = state.nodes.get(&checked.plan.nodes[i].id)
            && entry.status == Status::Done
        {
            est_path[i] = prev_est.saturating_add(u64::from(checked.plan.nodes[i].est_min));
            actual_path[i] = prev_actual.saturating_add(entry.elapsed_min.unwrap_or(0));
        } else {
            est_path[i] = prev_est;
            actual_path[i] = prev_actual;
        }
    }
    (
        est_path.into_iter().max().unwrap_or(0),
        actual_path.into_iter().max().unwrap_or(0),
    )
}

fn replan_reasons(checked: &Checked, state: &State) -> Vec<String> {
    let max_attempts = checked.plan.limits.max_attempts;
    let mut reasons = Vec::new();
    for node in &checked.plan.nodes {
        let entry = state.nodes.get(&node.id);
        if state.status_of(&node.id) == Status::Failed
            && state.failures_of(&node.id) >= max_attempts
        {
            reasons.push(format!(
                "`{}` failed {} times, which is max_attempts",
                node.id,
                state.failures_of(&node.id)
            ));
        }
        if state.status_of(&node.id) == Status::Blocked {
            let why = entry
                .and_then(|e| e.reason.as_deref())
                .unwrap_or("no reason given");
            reasons.push(format!("`{}` is blocked: {why}", node.id));
        }
        if state.status_of(&node.id) == Status::Uncertain {
            reasons.push(format!(
                "`{}` has an uncertain attempt: reconcile it",
                node.id
            ));
        }
    }
    let (estimated, elapsed) = critical_path_done(checked, state);
    if elapsed > estimated.saturating_mul(2) || elapsed > estimated.saturating_add(SLIP_MIN) {
        reasons.push(format!(
            "critical path of finished nodes took {elapsed} min against an estimate of {estimated} min"
        ));
    }
    reasons
}

pub fn brief(checked: &Checked, id: &str, attempt: &str) -> Result<String, String> {
    let i = *checked
        .graph
        .index
        .get(id)
        .ok_or_else(|| format!("`{id}` is not a node of the plan"))?;
    let node = &checked.plan.nodes[i];
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Attempt {attempt} of plan node {id} ({:?}).",
        node.kind
    );
    if !node.skills.is_empty() {
        let _ = writeln!(
            out,
            "First load these skills with load_skill, by name: {}.",
            node.skills.join(", ")
        );
    }
    let _ = writeln!(out, "Goal: {}", node.goal);
    match node.owns.as_slice() {
        [] => {
            let _ = writeln!(out, "You write no files in the checkout.");
        }
        paths => {
            let _ = writeln!(out, "You may write only these paths: {}.", paths.join(", "));
        }
    }
    if let Some(reviewer) = &node.reviewer {
        let _ = writeln!(
            out,
            "You review the work of: {}. Read only the diff against {} and the recorded test \
             evidence, and run only checks that are missing. Report findings; do not repeat full suites.",
            reviewer.reviews.join(", "),
            checked.plan.base
        );
        if reviewer.other_family {
            let _ = writeln!(
                out,
                "Review under a different model family than the author's."
            );
        }
        let _ = writeln!(
            out,
            "At most {} repair batch(es) follow your findings.",
            reviewer.max_repairs
        );
    }
    let cache = match node.accept.cache.unwrap_or(CacheUse::Use) {
        CacheUse::Use => "a cached pass may count",
        CacheUse::Authoritative => "only a runner-recorded pass counts",
        CacheUse::Bypass => "the cache is bypassed: run it fresh",
    };
    let trust = checked.plan.cache.as_ref().map_or(String::new(), |c| {
        format!(", plan cache trust {:?}", c.trust)
    });
    let _ = writeln!(
        out,
        "Acceptance command: {} ({cache}{trust}).",
        node.accept.cmd
    );
    if !node.accept.unkeyed.is_empty() {
        let _ = writeln!(
            out,
            "Inputs outside the cache key: {}. A cached pass never counts when they matter.",
            node.accept.unkeyed.join(", ")
        );
    }
    let _ = writeln!(
        out,
        "You have standing permission for routine edits and test runs inside your paths. Wait \
         for builds and tests to finish or time out: do not end your turn or ask permission \
         while one runs. If you must write outside your paths or change a shared contract, stop \
         and report. Budget: {} minutes. Stop when the acceptance command passes; add nothing \
         unasked.",
        node.budget_min
    );
    Ok(out)
}
