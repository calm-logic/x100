mod common;

use common::{PLAN, Rig, mutated};

fn problems(plan: &str) -> String {
    Rig::with(plan).refused(&["validate"])
}

#[test]
fn the_example_validates_and_reports_its_critical_path() {
    let rig = Rig::with(PLAN);
    let out = rig.json(&["validate"]);
    assert_eq!(out["ok"], true);
    assert_eq!(out["nodes"], 5);
    assert_eq!(out["critical_path_min"], 43);
}

#[test]
fn a_cycle_is_refused_and_the_acyclic_plan_is_not() {
    let cycle = mutated(
        "    kind: work\n    goal: Define",
        "    after: [review]\n    kind: work\n    goal: Define",
    );
    assert!(
        problems(&cycle).contains("dependency cycle"),
        "{}",
        problems(&cycle)
    );
    Rig::with(PLAN).json(&["validate"]);
}

#[test]
fn a_dangling_edge_and_a_self_edge_are_refused() {
    let dangling = mutated(
        "after: [contract]\n    owns: [\"web/\"]",
        "after: [contract, ghost]\n    owns: [\"web/\"]",
    );
    assert!(problems(&dangling).contains("`ghost`, which is not a node"));
    let own = mutated(
        "after: [contract]\n    owns: [\"web/\"]",
        "after: [ui]\n    owns: [\"web/\"]",
    );
    assert!(problems(&own).contains("after itself"));
    let renamed = mutated(
        "after: [contract]\n    owns: [\"web/\"]",
        "after: [contract]\n    owns: [\"web/\"]",
    );
    Rig::with(&renamed).json(&["validate"]);
}

#[test]
fn missing_limits_are_refused_and_present_ones_are_not() {
    let no_block = PLAN.replacen(
        "limits:\n  max_concurrent: 4\n  classes: { light: 4, build: 1, browser: 1, network: 2 }\n  max_attempts: 2\n  max_repair_rounds: 1\n",
        "",
        1,
    );
    assert_ne!(no_block, PLAN);
    assert!(
        problems(&no_block).contains("limits"),
        "{}",
        problems(&no_block)
    );

    let no_attempts = mutated("  max_attempts: 2\n", "");
    assert!(problems(&no_attempts).contains("max_attempts"));

    let no_class = mutated("build: 1, browser: 1", "browser: 1");
    assert!(problems(&no_class).contains("resource class `build` has no limit"));

    let zero = mutated("build: 1,", "build: 0,");
    assert!(problems(&zero).contains("limits.classes.build must be at least 1"));

    Rig::with(PLAN).json(&["validate"]);
}

#[test]
fn owns_that_overlap_on_nodes_that_may_run_together_are_refused() {
    let overlap = mutated("owns: [\"web/\"]", "owns: [\"server/api/\"]");
    let out = problems(&overlap);
    assert!(
        out.contains("`backend` and `ui` may run at the same time"),
        "{out}"
    );
    let glob = mutated("owns: [\"web/\"]", "owns: [\"server/*.rs\"]");
    assert!(problems(&glob).contains("overlaps"));

    let brace = mutated("owns: [\"server/\"]", "owns: [\"src/{a,b}.rs\"]").replacen(
        "owns: [\"web/\"]",
        "owns: [\"src/a.rs\"]",
        1,
    );
    assert!(problems(&brace).contains("overlaps"));

    let brace_disjoint = mutated("owns: [\"server/\"]", "owns: [\"src/{a,b}.rs\"]").replacen(
        "owns: [\"web/\"]",
        "owns: [\"web/a.rs\"]",
        1,
    );
    Rig::with(&brace_disjoint).json(&["validate"]);

    let disjoint = mutated("owns: [\"web/\"]", "owns: [\"web/\", \"api/other.rs\"]");
    Rig::with(&disjoint).json(&["validate"]);

    let ordered = mutated("owns: [\"web/\"]", "owns: [\"server/api/\"]").replacen(
        "    after: [contract]\n    owns: [\"server/api/\"]",
        "    after: [contract, backend]\n    owns: [\"server/api/\"]",
        1,
    );
    Rig::with(&ordered).json(&["validate"]);
}

#[test]
fn owns_paths_that_escape_the_checkout_are_refused() {
    for bad in [
        "../x",
        "/etc",
        "a\\\\b",
        "   ",
        "a\\nb",
        "a\\rb",
        "a\\u001bb",
    ] {
        let plan = mutated("owns: [\"web/\"]", &format!("owns: [\"{bad}\"]"));
        assert!(problems(&plan).contains("owns"), "{bad}");
    }
}

#[test]
fn a_review_must_be_fresh_and_review_something_finished() {
    let stale = mutated("reuse: fresh", "reuse: backend");
    assert!(problems(&stale).contains("`reuse: fresh`"));
    let omitted = mutated("    reuse: fresh\n", "");
    assert!(problems(&omitted).contains("`reuse: fresh`"));
    let lost = mutated("reviews: [integrate]", "reviews: [ui, ghost]");
    assert!(problems(&lost).contains("`ghost` is not a node"));
    let bare = mutated(
        "    reviewer: { reviews: [integrate], other_family: true, max_repairs: 1 }\n",
        "",
    );
    assert!(problems(&bare).contains("needs a reviewer block"));
    let greedy = mutated("max_repairs: 1", "max_repairs: 3");
    assert!(problems(&greedy).contains("max_repair_rounds"));
}

#[test]
fn empty_defaults_and_absurd_durations_are_refused() {
    for (from, to, want) in [
        ("model: any", "model: \"   \"", "defaults.model is empty"),
        ("effort: medium", "effort: \"\"", "defaults.effort is empty"),
        (
            "harness: any",
            "harness: \" \"",
            "defaults.harness is empty",
        ),
    ] {
        let bad = mutated(from, to);
        let out = problems(&bad);
        assert!(out.contains(want), "{out}");
    }
    let huge = PLAN
        .replacen(
            "est_min: 5\n    budget_min: 15",
            "est_min: 4294967295\n    budget_min: 4294967295",
            1,
        )
        .replacen(
            "est_min: 15\n    budget_min: 35",
            "est_min: 4294967295\n    budget_min: 4294967295",
            1,
        );
    let out = problems(&huge);
    assert!(out.contains("est_min must be between 1 and"), "{out}");
    assert!(out.contains("budget_min must be at most"), "{out}");
    Rig::with(PLAN).json(&["validate"]);
}

#[test]
fn work_nothing_joins_is_refused() {
    let dead_end = mutated("    after: [backend, ui]", "    after: [backend]");
    let out = problems(&dead_end);
    assert!(out.contains("node `ui`: nothing comes after it"), "{out}");
}

#[test]
fn unknown_keys_and_wrong_types_are_refused_with_the_node_named() {
    let unknown = mutated("est_min: 5\n", "est_min: 5\n    flavour: spicy\n");
    let out = problems(&unknown);
    assert!(
        out.contains("node `contract`") && out.contains("flavour"),
        "{out}"
    );
    let typed = mutated("est_min: 5\n", "est_min: soon\n");
    assert!(problems(&typed).contains("node `contract`"));
    let budget = mutated("budget_min: 15\n", "budget_min: 2\n");
    assert!(problems(&budget).contains("budget_min 2 is under est_min 5"));
}

#[test]
fn skills_must_be_names() {
    let bad = mutated("skills: [build-and-verify]", "skills: [\"../etc\"]");
    assert!(problems(&bad).contains("is not a skill name"));
}

#[test]
fn only_strict_json_compatible_yaml_is_read() {
    let anchored = mutated("classes: { light: 4,", "classes: &c { light: 4,");
    assert!(problems(&anchored).contains("anchors"));
    let aliased = mutated(
        "defaults: { model: any, effort: medium, harness: any }",
        "defaults: *c",
    );
    assert!(
        problems(&aliased).to_lowercase().contains("alias")
            || problems(&aliased).contains("anchor")
    );
    let tagged = mutated("est_min: 5\n", "est_min: !!str 5\n");
    assert!(problems(&tagged).contains("tags"));
    let merged = mutated(
        "defaults: { model: any, effort: medium, harness: any }",
        "defaults: { <<: { model: any } }",
    );
    assert!(problems(&merged).contains("merge keys"));
    let twice = mutated(
        "base: origin/main\n",
        "base: origin/main\nbase: origin/dev\n",
    );
    assert!(problems(&twice).contains("appears twice"));
    let two_documents = format!("{PLAN}---\nversion: 1\n");
    assert!(problems(&two_documents).contains("one document"));
    Rig::with(PLAN).json(&["validate"]);
}

#[test]
fn a_plan_written_as_json_is_a_plan() {
    let json = r#"{"version":1,"base":"origin/main",
      "limits":{"max_concurrent":2,"classes":{"light":2},"max_attempts":1,"max_repair_rounds":0},
      "nodes":[
        {"id":"a","kind":"work","goal":"one","resources":["light"],"est_min":1,"budget_min":2,"accept":{"cmd":"true"}},
        {"id":"b","kind":"review","goal":"two","after":["a"],"resources":["light"],"est_min":1,"budget_min":2,
         "reuse":"fresh","accept":{"cmd":"true"},"reviewer":{"reviews":["a"],"max_repairs":0}}]}"#;
    let rig = Rig::with(json);
    assert_eq!(rig.json(&["validate"])["nodes"], 2);
}

#[test]
fn goals_paths_and_commands_are_data_and_never_run() {
    let dir = tempfile::tempdir().unwrap();
    let probe = dir.path().join("probe");
    let status = std::process::Command::new("/bin/sh")
        .args(["-c", &format!("touch {}", probe.display())])
        .status()
        .unwrap();
    assert!(status.success());
    assert!(probe.is_file());

    let marker = dir.path().join("ran");
    let hostile = mutated(
        "goal: Define shared API schema and types",
        &format!("goal: \"$(touch {m}); `touch {m}`\"", m = marker.display()),
    )
    .replace("./check-schema", &format!("touch {}", marker.display()));
    let rig = Rig::with(&hostile);
    rig.json(&["validate"]);
    let claimed = rig.claimed(&["claim"]);
    let (id, attempt) = &claimed[0];
    let brief = rig.go(&["brief", id, attempt]);
    assert!(
        brief.contains(&format!("touch {}", marker.display())),
        "{brief}"
    );
    assert!(dir.path().is_dir());
    assert!(!marker.exists());
}
