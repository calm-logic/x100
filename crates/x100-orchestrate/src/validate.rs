use std::collections::BTreeSet;

use crate::graph::Graph;
use crate::owns;
use crate::plan::{Kind, Node, Plan};

pub const MAX_MINUTES: u32 = 10_080;

pub fn skill_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.split('-').all(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

pub fn problems(plan: &Plan, graph: &Graph) -> Vec<String> {
    let mut out = Vec::new();
    header(plan, &mut out);
    for (i, node) in plan.nodes.iter().enumerate() {
        node_problems(plan, graph, i, node, &mut out);
    }
    sinks(plan, graph, &mut out);
    overlaps(plan, graph, &mut out);
    out
}

fn check_routing(
    prefix: &str,
    model: &Option<String>,
    effort: &Option<String>,
    harness: &Option<String>,
    report: &mut impl FnMut(String),
) {
    for (field, value) in [("model", model), ("effort", effort), ("harness", harness)] {
        if value.as_deref().is_some_and(|v| v.trim().is_empty()) {
            report(format!("{prefix}{field} is empty"));
        }
    }
}

fn header(plan: &Plan, out: &mut Vec<String>) {
    if plan.version != 1 {
        out.push(format!("version is {}, and only 1 is known", plan.version));
    }
    if plan.base.trim().is_empty() {
        out.push("base names no git ref".to_owned());
    }
    let limits = &plan.limits;
    if limits.max_concurrent == 0 {
        out.push("limits.max_concurrent must be at least 1".to_owned());
    }
    if limits.max_attempts == 0 {
        out.push("limits.max_attempts must be at least 1".to_owned());
    }
    if limits.classes.is_empty() {
        out.push("limits.classes names no resource class".to_owned());
    }
    for (class, cap) in &limits.classes {
        if !skill_name_ok(class) {
            out.push(format!("limits.classes: `{class}` is not a class name"));
        }
        if *cap == 0 {
            out.push(format!("limits.classes.{class} must be at least 1"));
        }
    }
    if let Some(cache) = &plan.cache
        && cache.key_fields.iter().any(|f| f.trim().is_empty())
    {
        out.push("cache.key_fields holds an empty name".to_owned());
    }
    check_routing(
        "defaults.",
        &plan.defaults.model,
        &plan.defaults.effort,
        &plan.defaults.harness,
        &mut |msg| out.push(msg),
    );
}

fn node_problems(plan: &Plan, graph: &Graph, i: usize, node: &Node, out: &mut Vec<String>) {
    let id = &node.id;
    let mut bad = |why: String| out.push(format!("node `{id}`: {why}"));
    if node.goal.trim().is_empty() {
        bad("the goal is empty".into());
    }
    if node.accept.cmd.trim().is_empty() {
        bad("accept.cmd is empty".into());
    }
    if node.est_min == 0 || node.est_min > MAX_MINUTES {
        bad(format!("est_min must be between 1 and {MAX_MINUTES}"));
    }
    if node.budget_min > MAX_MINUTES {
        bad(format!("budget_min must be at most {MAX_MINUTES}"));
    }
    if node.budget_min < node.est_min {
        bad(format!(
            "budget_min {} is under est_min {}",
            node.budget_min, node.est_min
        ));
    }
    if node.resources.is_empty() {
        bad("resources names no class".into());
    }
    let mut seen = BTreeSet::new();
    for class in &node.resources {
        if !plan.limits.classes.contains_key(class) {
            bad(format!(
                "resource class `{class}` has no limit in limits.classes"
            ));
        }
        if !seen.insert(class) {
            bad(format!("resource class `{class}` is listed twice"));
        }
    }
    for path in &node.owns {
        if let Some(why) = owns::path_problem(path) {
            bad(format!("owns `{path}`: {why}"));
        }
    }
    for name in &node.skills {
        if !skill_name_ok(name) {
            bad(format!("`{name}` is not a skill name"));
        }
    }
    check_routing("", &node.model, &node.effort, &node.harness, &mut bad);
    if node.kind == Kind::Integrate && node.after.is_empty() {
        bad("an integrate node joins branches, so it must come after some".into());
    }
    reuse(graph, i, node, &mut bad);
    reviewer(plan, graph, i, node, &mut bad);
}

fn reuse(graph: &Graph, i: usize, node: &Node, bad: &mut impl FnMut(String)) {
    let Some(reuse) = node.reuse.as_deref() else {
        if node.kind == Kind::Review {
            bad("a review node must set `reuse: fresh`".into());
        }
        return;
    };
    if node.kind == Kind::Review && reuse != "fresh" {
        bad("a review node must use `reuse: fresh`".into());
    }
    if reuse == "fresh" || reuse == "relevant" {
        return;
    }
    match graph.index.get(reuse) {
        None => bad(format!("reuse `{reuse}` is not fresh, relevant or a node")),
        Some(&j) if !graph.is_ancestor(j, i) => {
            bad(format!(
                "reuse `{reuse}` is a node that has not finished before this one starts"
            ));
        }
        Some(_) => {}
    }
}

fn reviewer(plan: &Plan, graph: &Graph, i: usize, node: &Node, bad: &mut impl FnMut(String)) {
    let Some(reviewer) = &node.reviewer else {
        if node.kind == Kind::Review {
            bad("a review node needs a reviewer block".into());
        }
        return;
    };
    if node.kind != Kind::Review {
        bad("only a review node has a reviewer block".into());
    }
    if reviewer.reviews.is_empty() {
        bad("reviewer.reviews names no node".into());
    }
    if reviewer.max_repairs > plan.limits.max_repair_rounds {
        bad(format!(
            "reviewer.max_repairs {} is over limits.max_repair_rounds {}",
            reviewer.max_repairs, plan.limits.max_repair_rounds
        ));
    }
    for target in &reviewer.reviews {
        match graph.index.get(target) {
            None => bad(format!("reviewer.reviews `{target}` is not a node")),
            Some(&j) if !graph.is_ancestor(j, i) => {
                bad(format!(
                    "reviewer.reviews `{target}` has not finished before the review starts"
                ));
            }
            Some(_) => {}
        }
    }
}

fn sinks(plan: &Plan, graph: &Graph, out: &mut Vec<String>) {
    for (i, node) in plan.nodes.iter().enumerate() {
        if graph.succs[i].is_empty() && node.kind == Kind::Work {
            out.push(format!(
                "node `{}`: nothing comes after it and it is not an integrate or review node, \
                 so its work is never joined",
                node.id
            ));
        }
    }
}

fn overlaps(plan: &Plan, graph: &Graph, out: &mut Vec<String>) {
    for (a, node_a) in plan.nodes.iter().enumerate() {
        for (b, node_b) in plan.nodes.iter().enumerate().skip(a + 1) {
            if !graph.may_run_together(a, b) {
                continue;
            }
            for path_a in &node_a.owns {
                for path_b in node_b.owns.iter().filter(|p| owns::overlap(path_a, p)) {
                    out.push(format!(
                        "nodes `{}` and `{}` may run at the same time, and `{path_a}` overlaps `{path_b}`",
                        node_a.id, node_b.id
                    ));
                }
            }
        }
    }
}
