#![allow(dead_code)]

use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

pub const PLAN: &str = r#"version: 1
base: origin/main
limits:
  max_concurrent: 4
  classes: { light: 4, build: 1, browser: 1, network: 2 }
  max_attempts: 2
  max_repair_rounds: 1
cache:
  trust: advisory
  key_fields: [tree, toolchain, runner, profile, flags, platform, skip_env]
defaults: { model: any, effort: medium, harness: any }
nodes:
  - id: contract
    kind: work
    goal: Define shared API schema and types
    owns: ["api/schema.*"]
    resources: [light]
    est_min: 5
    budget_min: 15
    accept: { cmd: "./check-schema", cache: use }
  - id: backend
    kind: work
    goal: Implement endpoint and targeted tests
    after: [contract]
    owns: ["server/"]
    resources: [build]
    est_min: 15
    budget_min: 35
    reuse: relevant
    skills: [build-and-verify]
    accept: { cmd: "./test-targeted server", cache: use }
  - id: ui
    kind: work
    goal: Build form and client state
    after: [contract]
    owns: ["web/"]
    resources: [build, browser]
    est_min: 15
    budget_min: 35
    skills: [design, build-and-verify]
    accept: { cmd: "./test-targeted web", cache: use }
  - id: integrate
    kind: integrate
    goal: Merge branches, regenerate fixtures, run full suite
    after: [backend, ui]
    owns: ["docs/", "fixtures/"]
    resources: [build, browser]
    est_min: 15
    budget_min: 40
    accept: { cmd: "./test-full", cache: bypass }
  - id: review
    kind: review
    goal: Independent correctness and security review
    after: [integrate]
    resources: [light]
    est_min: 8
    budget_min: 20
    effort: high
    reuse: fresh
    reviewer: { reviews: [integrate], other_family: true, max_repairs: 1 }
    accept: { cmd: "./verify-evidence", cache: authoritative }
"#;

pub struct Rig {
    pub dir: TempDir,
}

impl Rig {
    pub fn with(plan: &str) -> Rig {
        let rig = Rig {
            dir: tempfile::tempdir().unwrap(),
        };
        rig.write(plan);
        rig
    }

    pub fn write(&self, plan: &str) {
        std::fs::write(self.dir.path().join(x100_orchestrate::PLAN_FILE), plan).unwrap();
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    pub fn at(&self, now: u64, args: &[&str]) -> Result<String, String> {
        let mut full = vec!["--dir".to_owned(), self.path().display().to_string()];
        full.extend(args.iter().map(|a| (*a).to_owned()));
        x100_orchestrate::run(&full, now).map_err(|e| e.to_string())
    }

    pub fn go(&self, args: &[&str]) -> String {
        self.at(0, args)
            .unwrap_or_else(|e| panic!("{args:?} was refused: {e}"))
    }

    pub fn refused(&self, args: &[&str]) -> String {
        match self.at(0, args) {
            Ok(out) => panic!("{args:?} should be refused, and printed {out}"),
            Err(e) => e,
        }
    }

    pub fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.go(args)).unwrap()
    }

    pub fn claimed(&self, args: &[&str]) -> Vec<(String, String)> {
        ids(&self.json(args), "claimed")
    }
}

pub fn ids(value: &Value, key: &str) -> Vec<(String, String)> {
    value[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap().to_owned(),
                c["attempt"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

pub fn mutated(from: &str, to: &str) -> String {
    assert!(PLAN.contains(from), "the example has no `{from}`");
    PLAN.replacen(from, to, 1)
}

impl Rig {
    pub fn node(&self, id: &str) -> Value {
        let status = self.json(&["status"]);
        status["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap_or_else(|| panic!("no node {id}"))
            .clone()
    }

    pub fn state_of(&self, id: &str) -> String {
        self.node(id)["status"].as_str().unwrap().to_owned()
    }

    pub fn attempt_of(&self, id: &str) -> String {
        self.node(id)["attempt"].as_str().unwrap().to_owned()
    }
}

pub struct Spec<'a> {
    pub id: &'a str,
    pub after: &'a [&'a str],
    pub resources: &'a [&'a str],
    pub est: u32,
}

pub fn small_plan(max_concurrent: u32, classes: &str, max_attempts: u32, nodes: &[Spec]) -> String {
    let list = |items: &[&str]| items.join(", ");
    let mut text = format!(
        "version: 1\nbase: main\nlimits:\n  max_concurrent: {max_concurrent}\n  classes: {{ {classes} }}\n  max_attempts: {max_attempts}\n  max_repair_rounds: 0\nnodes:\n"
    );
    let sinks: Vec<&str> = nodes
        .iter()
        .map(|n| n.id)
        .filter(|id| !nodes.iter().any(|m| m.after.contains(id)))
        .collect();
    for n in nodes {
        let kind = if sinks.contains(&n.id) {
            "integrate"
        } else {
            "work"
        };
        text.push_str(&format!(
            "  - id: {id}\n    kind: {kind}\n    goal: do {id}\n    after: [{after}]\n    resources: [{res}]\n    est_min: {est}\n    budget_min: {budget}\n    accept: {{ cmd: \"true\" }}\n",
            id = n.id,
            after = list(n.after),
            res = list(n.resources),
            est = n.est,
            budget = n.est * 2,
        ));
    }
    text
}
