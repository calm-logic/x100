mod common;

use std::collections::BTreeSet;

use common::{PLAN, Rig, Spec, ids, small_plan};

fn names(claims: &[(String, String)]) -> Vec<&str> {
    claims.iter().map(|(id, _)| id.as_str()).collect()
}

#[test]
fn the_example_runs_to_the_end_within_its_class_limits() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    assert_eq!(names(&first), ["contract"]);

    rig.go(&["launched", "contract", &first[0].1, "task-1"]);
    rig.go(&["mark", "contract", &first[0].1, "done"]);

    let next = rig.json(&["claim"]);
    let claimed = ids(&next, "claimed");
    assert_eq!(names(&claimed), ["backend"], "build is limited to one");
    let held = ids(&next, "held_back");
    assert_eq!(names(&held), ["ui"]);
    assert!(
        next["held_back"][0]["why"]
            .as_str()
            .unwrap()
            .contains("`build`"),
        "{next}"
    );
    assert!(
        rig.claimed(&["claim"]).is_empty(),
        "nothing fits while the build runs"
    );

    rig.go(&["mark", "backend", &claimed[0].1, "done"]);
    let ui = rig.claimed(&["claim"]);
    assert_eq!(names(&ui), ["ui"]);
    assert!(rig.claimed(&["claim"]).is_empty(), "integrate waits for ui");
    rig.go(&["mark", "ui", &ui[0].1, "done"]);

    let integrate = rig.claimed(&["claim"]);
    assert_eq!(names(&integrate), ["integrate"]);
    rig.go(&["mark", "integrate", &integrate[0].1, "done"]);
    let review = rig.claimed(&["claim"]);
    assert_eq!(names(&review), ["review"]);
    rig.go(&["mark", "review", &review[0].1, "done"]);

    let status = rig.json(&["status"]);
    assert_eq!(status["done"], 5);
    assert_eq!(status["running"], 0);
    assert_eq!(status["remaining_critical_min"], 0);
}

#[test]
fn the_global_limit_caps_how_many_nodes_run() {
    let nodes: Vec<Spec> = ["a", "b", "c", "d"]
        .iter()
        .map(|id| Spec {
            id,
            after: &[],
            resources: &["light"],
            est: 5,
        })
        .chain([Spec {
            id: "join",
            after: &["a", "b", "c", "d"],
            resources: &["light"],
            est: 1,
        }])
        .collect();
    let rig = Rig::with(&small_plan(2, "light: 9", 1, &nodes));
    let first = rig.claimed(&["claim"]);
    assert_eq!(first.len(), 2);
    assert!(rig.claimed(&["claim"]).is_empty());
    rig.go(&["mark", &first[0].0, &first[0].1, "done"]);
    assert_eq!(rig.claimed(&["claim"]).len(), 1);
    assert_eq!(rig.json(&["status"])["running"], 2);
}

#[test]
fn a_node_takes_all_its_classes_or_none() {
    let nodes = [
        Spec {
            id: "browse",
            after: &[],
            resources: &["browser"],
            est: 20,
        },
        Spec {
            id: "both",
            after: &[],
            resources: &["build", "browser"],
            est: 20,
        },
        Spec {
            id: "join",
            after: &["browse", "both"],
            resources: &["light"],
            est: 1,
        },
    ];
    let rig = Rig::with(&small_plan(4, "light: 4, build: 1, browser: 1", 1, &nodes));
    let claimed = rig.claimed(&["claim", "browse"]);
    assert_eq!(names(&claimed), ["browse"]);
    let refusal = rig.refused(&["claim", "both"]);
    assert!(refusal.contains("`browser`"), "{refusal}");
    let status = rig.json(&["status"]);
    assert_eq!(status["used"]["browser"], 1);
    assert!(
        status["used"].get("build").is_none(),
        "build was not taken: {status}"
    );
    assert_eq!(rig.state_of("both"), "pending");
}

#[test]
fn the_critical_path_goes_first_and_light_backfills_when_freeing_a_class_frees_a_slot() {
    let nodes = [
        Spec {
            id: "short-build",
            after: &[],
            resources: &["build"],
            est: 2,
        },
        Spec {
            id: "long-build",
            after: &[],
            resources: &["build"],
            est: 30,
        },
        Spec {
            id: "note-a",
            after: &[],
            resources: &["light"],
            est: 1,
        },
        Spec {
            id: "note-b",
            after: &[],
            resources: &["light"],
            est: 1,
        },
        Spec {
            id: "join",
            after: &["short-build", "long-build", "note-a", "note-b"],
            resources: &["light"],
            est: 1,
        },
    ];
    let rig = Rig::with(&small_plan(2, "light: 4, build: 1", 1, &nodes));
    let first = rig.json(&["claim"]);
    let claimed = ids(&first, "claimed");
    assert_eq!(names(&claimed), ["long-build", "note-a"]);
    let held: Vec<(&str, &str)> = first["held_back"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| (h["id"].as_str().unwrap(), h["why"].as_str().unwrap()))
        .collect();
    assert_eq!(held[0].0, "short-build");
    assert!(held[0].1.contains("`build`"), "{first}");
    assert_eq!(held[1].0, "note-b");
    assert!(held[1].1.contains("max_concurrent 2"), "{first}");

    rig.go(&["mark", "long-build", &claimed[0].1, "done"]);
    let after = rig.claimed(&["claim"]);
    assert_eq!(names(&after), ["short-build"]);
}

#[test]
fn backfill_reserves_a_slot_only_for_imminent_critical_path_fan_out_and_says_why() {
    let nodes = [
        Spec {
            id: "contract",
            after: &[],
            resources: &["light"],
            est: 5,
        },
        Spec {
            id: "backend",
            after: &["contract"],
            resources: &["build"],
            est: 15,
        },
        Spec {
            id: "ui",
            after: &["contract"],
            resources: &["build"],
            est: 15,
        },
        Spec {
            id: "note-a",
            after: &[],
            resources: &["light"],
            est: 1,
        },
        Spec {
            id: "note-b",
            after: &[],
            resources: &["light"],
            est: 1,
        },
        Spec {
            id: "join",
            after: &["backend", "ui", "note-a", "note-b"],
            resources: &["light"],
            est: 1,
        },
    ];
    let rig = Rig::with(&small_plan(3, "light: 4, build: 2", 1, &nodes));
    let first = rig.json(&["claim"]);
    let claimed = ids(&first, "claimed");
    assert_eq!(names(&claimed), ["contract", "note-a"]);
    let held = first["held_back"].as_array().unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0]["id"], "note-b");
    let why = held[0]["why"].as_str().unwrap();
    assert!(why.contains("reserved"), "{why}");
    assert!(!why.contains("max_concurrent"), "{why}");

    rig.go(&["mark", "contract", &claimed[0].1, "done"]);
    let wave = rig.claimed(&["claim"]);
    assert_eq!(names(&wave), ["backend", "ui"]);

    let serial_build = Rig::with(&small_plan(3, "light: 4, build: 1", 1, &nodes));
    let all = serial_build.claimed(&["claim"]);
    assert_eq!(names(&all), ["contract", "note-a", "note-b"]);
}

#[test]
fn a_late_result_from_an_earlier_attempt_is_fenced() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    let old = first[0].1.clone();
    rig.go(&["mark", "contract", &old, "failed", "the child died"]);
    let retry = rig.claimed(&["claim"]);
    assert_eq!(names(&retry), ["contract"]);
    let current = retry[0].1.clone();
    assert_ne!(old, current);

    let late = rig.refused(&["mark", "contract", &old, "done"]);
    assert!(late.contains("not its current attempt"), "{late}");
    assert_eq!(rig.state_of("contract"), "claimed");
    assert_eq!(rig.attempt_of("contract"), current);
    assert!(
        rig.refused(&["launched", "contract", &old, "task-9"])
            .contains("not its current")
    );

    rig.go(&["mark", "contract", &current, "done"]);
    let twice = rig.refused(&["mark", "contract", &current, "failed"]);
    assert!(twice.contains("cannot change"), "{twice}");
    assert_eq!(rig.state_of("contract"), "done");
    assert!(
        rig.refused(&["mark", "contract", &old, "failed"])
            .contains("not its current")
    );
}

#[test]
fn a_released_attempt_cannot_report_after_the_node_starts_again() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    rig.go(&["release", "contract", &first[0].1, "cancelled"]);
    assert!(
        rig.refused(&["mark", "contract", &first[0].1, "done"])
            .contains("cannot change")
    );
    let second = rig.claimed(&["claim"]);
    assert_eq!(names(&second), ["contract"]);
    assert!(
        rig.refused(&["mark", "contract", &first[0].1, "done"])
            .contains("not its current")
    );
}

#[test]
fn a_node_stops_retrying_at_max_attempts_and_asks_for_a_re_plan() {
    let rig = Rig::with(PLAN);
    for round in 1..=2 {
        let claimed = rig.claimed(&["claim"]);
        assert_eq!(names(&claimed), ["contract"], "round {round}");
        rig.go(&["mark", "contract", &claimed[0].1, "failed", "tests red"]);
    }
    assert!(rig.claimed(&["claim"]).is_empty());
    let refusal = rig.refused(&["claim", "contract"]);
    assert!(refusal.contains("max_attempts"), "{refusal}");
    let status = rig.json(&["status"]);
    let reasons = status["replan"].as_array().unwrap();
    assert!(
        reasons
            .iter()
            .any(|r| r.as_str().unwrap().contains("failed 2 times")),
        "{status}"
    );
}

#[test]
fn a_blocked_node_waits_for_a_release_and_says_why() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    rig.go(&[
        "mark",
        "contract",
        &first[0].1,
        "blocked",
        "no reviewer available",
    ]);
    assert!(rig.claimed(&["claim"]).is_empty());
    let status = rig.json(&["status"]);
    assert!(
        status["replan"][0]
            .as_str()
            .unwrap()
            .contains("no reviewer available")
    );
    rig.go(&["release", "contract", &first[0].1]);
    assert_eq!(names(&rig.claimed(&["claim"])), ["contract"]);
}

#[test]
fn an_environmental_failure_is_recorded_without_counting_toward_max_attempts() {
    let rig = Rig::with(PLAN);
    for round in 1..=3 {
        let claimed = rig.claimed(&["claim"]);
        assert_eq!(names(&claimed), ["contract"], "env round {round}");
        rig.go(&[
            "mark",
            "contract",
            &claimed[0].1,
            "env-failed",
            "missing socket scope",
        ]);
    }
    let node = rig.node("contract");
    assert_eq!(node["failures"], 0);
    assert_eq!(node["env_failures"], 3);
    assert_eq!(node["status"], "failed");
    assert_eq!(node["ready"], true);

    for round in 1..=2 {
        let claimed = rig.claimed(&["claim"]);
        assert_eq!(names(&claimed), ["contract"], "real round {round}");
        rig.go(&["mark", "contract", &claimed[0].1, "failed", "assertion red"]);
    }
    assert!(rig.claimed(&["claim"]).is_empty());
    assert_eq!(rig.node("contract")["failures"], 2);
    assert_eq!(rig.node("contract")["env_failures"], 3);
}

#[test]
fn a_slip_past_twice_the_estimate_asks_for_a_re_plan() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    rig.at(0, &["claim"]).ok();
    rig.at(60 * 30, &["mark", "contract", &first[0].1, "done"])
        .unwrap();
    let status = rig.json(&["status"]);
    assert_eq!(rig.node("contract")["elapsed_min"], 30);
    assert!(
        status["replan"][0]
            .as_str()
            .unwrap()
            .contains("30 min against an estimate of 5"),
        "{status}"
    );
}

#[test]
fn parallel_nodes_slipping_slightly_do_not_sum_into_a_false_critical_path_slip() {
    let nodes = [
        Spec {
            id: "a",
            after: &[],
            resources: &["light"],
            est: 10,
        },
        Spec {
            id: "b",
            after: &[],
            resources: &["light"],
            est: 10,
        },
        Spec {
            id: "c",
            after: &[],
            resources: &["light"],
            est: 10,
        },
        Spec {
            id: "d",
            after: &[],
            resources: &["light"],
            est: 10,
        },
        Spec {
            id: "join",
            after: &["a", "b", "c", "d"],
            resources: &["light"],
            est: 5,
        },
    ];
    let rig = Rig::with(&small_plan(4, "light: 4", 1, &nodes));
    let claimed = rig.claimed(&["claim"]);
    assert_eq!(claimed.len(), 4);
    for (id, attempt) in &claimed {
        rig.at(60 * 14, &["mark", id, attempt, "done"]).unwrap();
    }
    let status = rig.json(&["status"]);
    assert!(
        status["replan"].as_array().unwrap().is_empty(),
        "4 min critical-path slip should not re-plan: {status}"
    );
}

#[test]
fn claims_in_two_processes_at_once_never_pass_the_limits() {
    let helper = env!("CARGO_BIN_EXE_x100-orchestrate");
    let nodes: Vec<Spec> = ["n1", "n2", "n3", "n4", "n5", "n6", "n7", "n8"]
        .iter()
        .map(|id| Spec {
            id,
            after: &[],
            resources: &["light"],
            est: 3,
        })
        .chain([Spec {
            id: "join",
            after: &["n1", "n2", "n3", "n4", "n5", "n6", "n7", "n8"],
            resources: &["light"],
            est: 1,
        }])
        .collect();
    let rig = Rig::with(&small_plan(3, "light: 3", 1, &nodes));
    let dir = rig.path().to_path_buf();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
    let workers: Vec<_> = (0..4)
        .map(|_| {
            let dir = dir.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            std::thread::spawn(move || {
                let mut got = Vec::new();
                for _ in 0..4 {
                    barrier.wait();
                    let out = std::process::Command::new(helper)
                        .args(["--dir", &dir.display().to_string(), "claim"])
                        .output()
                        .unwrap();
                    assert!(
                        out.status.success(),
                        "status {:?}: {}",
                        out.status.code(),
                        String::from_utf8_lossy(&out.stderr)
                    );
                    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
                    got.extend(ids(&value, "claimed"));
                }
                got
            })
        })
        .collect();
    let all: Vec<(String, String)> = workers
        .into_iter()
        .flat_map(|w| w.join().unwrap())
        .collect();
    assert_eq!(all.len(), 3, "{all:?}");
    let distinct_nodes: BTreeSet<&String> = all.iter().map(|(id, _)| id).collect();
    let distinct_attempts: BTreeSet<&String> = all.iter().map(|(_, a)| a).collect();
    assert_eq!(distinct_nodes.len(), 3);
    assert_eq!(distinct_attempts.len(), 3);
}

#[test]
fn the_brief_names_the_attempt_the_skills_and_the_owned_paths() {
    let rig = Rig::with(PLAN);
    let first = rig.claimed(&["claim"]);
    rig.go(&["mark", "contract", &first[0].1, "done"]);
    let claim = rig.json(&["claim"]);
    let (id, attempt) = &ids(&claim, "claimed")[0];
    assert_eq!(id, "backend");
    assert_eq!(claim["claimed"][0]["skills"][0], "build-and-verify");
    assert_eq!(claim["claimed"][0]["effort"], "medium");
    let brief = rig.go(&["brief", id, attempt]);
    assert!(
        brief.contains(&format!("Attempt {attempt} of plan node backend")),
        "{brief}"
    );
    assert!(brief.contains("First load these skills with load_skill, by name: build-and-verify."));
    assert!(brief.contains("You may write only these paths: server/."));
    assert!(brief.contains("./test-targeted server"));
    let stale = rig.refused(&["brief", id, "a999"]);
    assert!(stale.contains("not an outstanding attempt"), "{stale}");
}
