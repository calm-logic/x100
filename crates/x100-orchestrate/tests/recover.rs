mod common;

use common::{PLAN, Rig, Spec, small_plan};

fn outstanding(rig: &Rig) -> Vec<serde_json::Value> {
    rig.json(&["reconcile"]).as_array().unwrap().clone()
}

#[test]
fn a_crash_before_the_launch_leaves_an_uncertain_claim_that_holds_its_slot_and_is_not_repeated() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    let attempt = first[0].1.clone();

    let found = outstanding(&rig);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["id"], "contract");
    assert_eq!(found[0]["attempt"], attempt.as_str());
    assert_eq!(found[0]["status"], "uncertain");
    assert!(found[0]["handle"].is_null());
    assert!(
        found[0]["reason"]
            .as_str()
            .unwrap()
            .contains("no child was recorded")
    );

    assert!(
        rig.claimed(&["claim"]).is_empty(),
        "the work is not started a second time"
    );
    assert!(rig.refused(&["claim", "contract"]).contains("outstanding"));
    assert_eq!(rig.json(&["status"])["running"], 1);

    rig.go(&[
        "release",
        "contract",
        &attempt,
        "no child carries this attempt id",
    ]);
    let again = rig.claimed(&["claim"]);
    assert_eq!(again.len(), 1);
    assert_ne!(again[0].1, attempt);
    assert!(
        rig.refused(&["mark", "contract", &attempt, "done"])
            .contains("not its current")
    );
    assert_eq!(rig.node("contract")["failures"], 0);
}

#[test]
fn a_crash_after_the_launch_before_the_handle_is_recorded_adopts_the_child_instead_of_repeating_it()
{
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    let attempt = first[0].1.clone();
    assert_eq!(outstanding(&rig)[0]["status"], "uncertain");

    rig.go(&["launched", "contract", &attempt, "task-7"]);
    assert_eq!(rig.state_of("contract"), "running");
    assert_eq!(rig.node("contract")["handle"], "task-7");
    assert!(rig.node("contract")["reason"].is_null());
    assert!(rig.claimed(&["claim"]).is_empty());

    assert!(
        rig.refused(&["launched", "contract", &attempt, "task-8"])
            .contains("already running")
    );
    assert_eq!(rig.node("contract")["handle"], "task-7");

    rig.go(&["mark", "contract", &attempt, "done"]);
    assert_eq!(rig.state_of("contract"), "done");
    assert_eq!(rig.attempt_of("contract"), attempt);
}

#[test]
fn launched_refuses_an_empty_handle() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    let attempt = &first[0].1;
    assert!(
        rig.refused(&["launched", "contract", attempt, ""])
            .contains("handle")
    );
    assert!(
        rig.refused(&["launched", "contract", attempt, "   "])
            .contains("handle")
    );
    assert_eq!(rig.state_of("contract"), "claimed");
}

#[test]
fn a_crash_after_the_handle_is_recorded_keeps_the_child_running_for_the_next_coordinator() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    let attempt = first[0].1.clone();
    rig.go(&["launched", "contract", &attempt, "task-7"]);

    let found = outstanding(&rig);
    assert_eq!(found[0]["status"], "running");
    assert_eq!(found[0]["handle"], "task-7");
    assert!(rig.claimed(&["claim"]).is_empty());
    rig.go(&[
        "mark",
        "contract",
        &attempt,
        "failed",
        "the child ended without passing",
    ]);
    assert_eq!(rig.node("contract")["failures"], 1);
}

#[test]
fn an_unknown_launch_outcome_keeps_its_capacity_until_it_is_settled() {
    let nodes = [
        Spec {
            id: "first",
            after: &[],
            resources: &["build"],
            est: 10,
        },
        Spec {
            id: "second",
            after: &[],
            resources: &["build"],
            est: 5,
        },
        Spec {
            id: "join",
            after: &["first", "second"],
            resources: &["light"],
            est: 1,
        },
    ];
    let rig = Rig::with(&small_plan(4, "light: 4, build: 1", 2, &nodes));
    let claimed = rig.claimed(&["claim"]);
    assert_eq!(claimed.len(), 1);
    let (id, attempt) = claimed[0].clone();
    assert_eq!(id, "first");
    rig.go(&[
        "uncertain",
        "first",
        &attempt,
        "the launch call never returned",
    ]);
    assert_eq!(rig.state_of("first"), "uncertain");

    let held = rig.json(&["claim"]);
    assert!(held["claimed"].as_array().unwrap().is_empty());
    assert!(
        held["held_back"][0]["why"]
            .as_str()
            .unwrap()
            .contains("`build`")
    );

    rig.go(&[
        "release",
        "first",
        &attempt,
        "confirmed: nothing was started",
    ]);
    let next = rig.claimed(&["claim"]);
    assert_eq!(next.len(), 1);
}

#[test]
fn reconcile_lists_attempts_of_nodes_a_re_plan_dropped() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    let replanned = small_plan(
        2,
        "light: 2",
        1,
        &[
            Spec {
                id: "only",
                after: &[],
                resources: &["light"],
                est: 1,
            },
            Spec {
                id: "end",
                after: &["only"],
                resources: &["light"],
                est: 1,
            },
        ],
    );
    rig.write(&replanned);
    let found = outstanding(&rig);
    assert_eq!(found[0]["id"], "contract");
    assert_eq!(found[0]["in_plan"], false);
    assert_eq!(found[0]["attempt"], first[0].1.as_str());
    assert_eq!(rig.json(&["status"])["not_in_plan"][0], "contract");
}

#[test]
fn a_dropped_node_keeps_its_per_class_capacity_until_reconciled() {
    let first_plan = small_plan(
        4,
        "light: 4, build: 1",
        2,
        &[
            Spec {
                id: "old-build",
                after: &[],
                resources: &["build"],
                est: 10,
            },
            Spec {
                id: "end",
                after: &["old-build"],
                resources: &["light"],
                est: 1,
            },
        ],
    );
    let rig = Rig::with(&first_plan);
    let claimed = rig.claimed(&["claim"]);
    assert_eq!(claimed[0].0, "old-build");
    let attempt = claimed[0].1.clone();
    rig.go(&["launched", "old-build", &attempt, "task-build"]);

    let replanned = small_plan(
        4,
        "light: 4, build: 1",
        2,
        &[
            Spec {
                id: "new-build",
                after: &[],
                resources: &["build"],
                est: 10,
            },
            Spec {
                id: "end",
                after: &["new-build"],
                resources: &["light"],
                est: 1,
            },
        ],
    );
    rig.write(&replanned);
    assert!(rig.refused(&["claim"]).contains("attempts are outstanding"));
    rig.json(&["replan"]);

    let status = rig.json(&["status"]);
    assert_eq!(status["running"], 1);
    assert_eq!(status["used"]["build"], 1);
    let held = rig.json(&["claim"]);
    assert!(held["claimed"].as_array().unwrap().is_empty());
    assert_eq!(held["held_back"][0]["id"], "new-build");
    assert!(
        held["held_back"][0]["why"]
            .as_str()
            .unwrap()
            .contains("`build`"),
        "{held}"
    );

    rig.go(&["release", "old-build", &attempt, "cancelled on replan"]);
    let next = rig.claimed(&["claim"]);
    assert_eq!(next[0].0, "new-build");
}

#[test]
fn a_new_plan_is_refused_with_outstanding_attempts_and_clears_old_state_once_settled() {
    let rig = Rig::with(PLAN);
    let first = rig.json(&["validate"]);
    assert_eq!(first["plan_id"], "p1");
    assert!(first["plan_digest"].as_str().unwrap().len() == 64);

    let claimed = rig.claimed(&["claim"]);
    let attempt = claimed[0].1.clone();
    assert!(x100_orchestrate::has_outstanding(rig.path()).unwrap());

    let second_plan = PLAN.replace("Define shared API schema and types", "Define v2 API schema");
    rig.write(&second_plan);
    assert!(
        rig.refused(&["validate"])
            .contains("attempts are outstanding")
    );
    assert!(rig.refused(&["claim"]).contains("attempts are outstanding"));
    assert!(rig.refused(&["reset"]).contains("attempts are outstanding"));

    rig.go(&["mark", "contract", &attempt, "done"]);
    assert!(!x100_orchestrate::has_outstanding(rig.path()).unwrap());

    let second = rig.json(&["validate"]);
    assert_eq!(second["plan_id"], "p2");
    assert_eq!(second["archived_plan"], "p1");
    assert!(rig.path().join("archive/p1.state.json").is_file());
    assert_eq!(rig.state_of("contract"), "pending");
    let fresh = rig.claimed(&["claim"]);
    assert_eq!(fresh[0].0, "contract");
    assert_ne!(fresh[0].1, attempt);

    rig.go(&["mark", "contract", &fresh[0].1, "failed", "broken"]);
    let reset = rig.json(&["reset"]);
    assert_eq!(reset["plan_id"], "p3");
    assert_eq!(reset["archived_plan"], "p2");
    assert!(rig.path().join("archive/p2.state.json").is_file());
    assert_eq!(rig.state_of("contract"), "pending");
    assert_eq!(rig.node("contract")["failures"], 0);
}

#[test]
fn replan_keeps_done_nodes_and_updates_the_plan_digest() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    rig.go(&["mark", "contract", &first[0].1, "done"]);

    let updated = PLAN.replace(
        "Implement endpoint and targeted tests",
        "Implement v2 endpoint and targeted tests",
    );
    rig.write(&updated);
    let replanned = rig.json(&["replan"]);
    assert_eq!(replanned["plan_id"], "p1");
    assert_eq!(replanned["kept_done"], 1);
    assert_eq!(rig.state_of("contract"), "done");
    let next = rig.claimed(&["claim"]);
    assert_eq!(next[0].0, "backend");
}

#[test]
fn the_state_lives_beside_the_plan_and_a_new_process_reads_it() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    assert!(rig.path().join(x100_orchestrate::STATE_FILE).is_file());
    let text = std::fs::read_to_string(rig.path().join(x100_orchestrate::STATE_FILE)).unwrap();
    assert!(text.contains(&first[0].1), "{text}");
    assert_eq!(
        rig.go(&["path"]),
        rig.path()
            .join(x100_orchestrate::PLAN_FILE)
            .display()
            .to_string()
    );
}
