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
    assert!(rig.claimed(&["claim"]).is_empty());

    rig.go(&["mark", "contract", &attempt, "done"]);
    assert_eq!(rig.state_of("contract"), "done");
    assert_eq!(rig.attempt_of("contract"), attempt);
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
