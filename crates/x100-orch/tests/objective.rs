//! R1: a project objective, scored in rounds. In-process, on the fake harness and the fake clock,
//! with a real store, real git and the eval run as the daemon runs it.
//!
//! The scripted team raises a number in `score.txt` by ten each round; the objective's command
//! prints it. Three rounds are scored with what each cost, the curve rises, the round budget stops
//! new turns until the round is scored, the eval reads a clean copy of main that agents cannot
//! touch while it runs, and no agent's tool shows the command.

mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::*;
use x100_core::agent::{AgentState, Waiting};
use x100_core::driver::{DriverEvent, Incompatible};
use x100_core::event::{Envelope, ProjectEvent};
use x100_core::money::Money;
use x100_core::objective::{
    Direction, EvalFailure, EvalOutcome, Objective, RoundEnd, RoundEvent, RoundNo, RoundState,
    Score,
};

/// A round of the chief's: it hands the score to its Tech lead, which hands it to a new worker,
/// which adds ten to `score.txt`; each accepts the report from below and reports up. Round 4's task
/// the chief reports failed, which merges nothing and so ends no round: the climb stops there.
const CLIMB: &str = r#"
[harness]
name = "fake-climb"

[[model]]
model = "fake-one"
context_window = 200000
cache_lifetime_secs = 604800
efforts = ["low", "medium", "high", "max"]
price = { input = 1.0, output = 5.0 }

[[turn]]
when = { input_contains = "A task for you: Round 4 of the objective" }
steps = [
  { text = "ROUND 4 INPUT {{input}}" },
  { call = { read_log = { from = 1, to = 1000 } }, save = "log" },
  { text = "READ LOG {{log}}" },
  { call = { search_log = { query = "best" } }, save = "found" },
  { text = "SEARCHED {{found}}" },
  { call = { report = { task = "{{input:Current task}}", outcome = { failed = { reason = "Three rounds are enough." } }, summary = "Stopping here." } } },
]

[[turn]]
when = { input_contains = "A task for you: Round 1 of the objective" }
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { form_team = { leads = [{ role = "Tech", charter = "Raises the score.", effort = { min = "low", max = "high" }, budget = 20000000 }] } }, save = "team" },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Raise the score", ask = "Add ten.", attachments = [] } }, effort = "low" } }, save = "raise" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "A task for you: Round" }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { delegate = { to = { child = "{{team.Tech}}" }, task = { new = { title = "Raise the score", ask = "Add ten.", attachments = [] } }, effort = "low" } }, save = "raise" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With Tech.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "A task for you: Raise the score" }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { delegate = { to = { new_worker = { role = "Scorer", charter = "Adds ten." } }, task = { new = { title = "Add ten", ask = "Add ten to score.txt.", attachments = [] } }, effort = "low" } }, save = "add" },
  { call = { wait = { task = "{{input:Current task}}", progress = { note = "With a worker.", done = 10 } } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Scorer\n" }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { run = "echo $(( $(cat score.txt 2>/dev/null || echo 0) + 10 )) > score.txt" },
  { call = { report = { task = "{{input:Task}}", outcome = "completed", summary = "Added ten." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Tech\n", input_contains = "Added ten." }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "Raised by ten." } } },
]

[[turn]]
when = { start_pack_contains = "ROLE: Chief\n", input_contains = "Raised by ten." }
repeat = true
steps = [
  { usage = { input = 100000, output = 10000 } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
  { call = { report = { task = "{{input:Current task}}", outcome = "completed", summary = "The score is up." } } },
]
"#;

/// The log's events from a little before `from` to a little after `to`, one a line, for a check
/// that failed to say what the project did around it.
fn around(log: &[Envelope<ProjectEvent>], from: usize, to: usize) -> String {
    let start = from.saturating_sub(8);
    let end = (to + 3).min(log.len());
    log[start..end]
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let event: String = format!("{:?}", e.event).chars().take(240).collect();
            format!("#{} {:?} {event}", start + i, e.by)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn objective(command: &str) -> Objective {
    Objective {
        command: command.into(),
        dir: PathBuf::new(),
        direction: Direction::Higher,
        eval_limit: Duration::from_secs(30),
        round_budget: Money::from_dollars(5),
        round_time: None,
        network: false,
    }
}

fn scored(w: &World) -> Vec<(RoundNo, x100_core::objective::Scored)> {
    w.log()
        .into_iter()
        .filter_map(|e| match e.event {
            ProjectEvent::Round {
                round,
                event: RoundEvent::Scored(s),
            } => Some((round, s)),
            _ => None,
        })
        .collect()
}

fn score(v: f64) -> Score {
    Score::new(v).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn three_rounds_are_scored_with_their_spend_and_the_best_score_rises() {
    let w = World::new(Setup::new(CLIMB)).await;
    w.orch
        .set_objective(
            w.project,
            Some(objective(
                "echo summary: three tests ran; cat score.txt # the suite is in xyzzy",
            )),
        )
        .await
        .expect("the objective is set");
    w.until("round 4 opens after three scores", |s| {
        s.round(RoundNo(4)).is_some()
    })
    .await;
    w.until("the chief stops at round 4", |s| {
        s.round(RoundNo(4)).is_some() && quiet(s)
    })
    .await;

    let scores = scored(&w);
    assert_eq!(scores.len(), 3, "{scores:#?}");
    let mut last_spent = Money::ZERO;
    for (i, (round, s)) in scores.iter().enumerate() {
        let n = i as f64 + 1.0;
        assert_eq!(*round, RoundNo(i as u32 + 1));
        assert_eq!(s.outcome, EvalOutcome::Score(score(10.0 * n)));
        assert_eq!(s.best, Some(score(10.0 * n)));
        assert_eq!(s.summary, ["three tests ran"]);
        assert!(s.round_spent > Money::ZERO, "round {round} spent nothing");
        assert!(s.spent > last_spent, "spend rises round on round");
        assert!(s.commit.is_some());
        last_spent = s.spent;
    }
    let s = w.state();
    let curve = s.curve();
    assert_eq!(
        curve.iter().map(|p| p.best).collect::<Vec<_>>(),
        [score(10.0), score(20.0), score(30.0)]
    );
    // Each round ended by the chief's report, and the spend of the three adds up to the project's
    // spend at the third score.
    for n in 1..=3 {
        assert!(matches!(
            s.round(RoundNo(n)).unwrap().state,
            RoundState::Scored(RoundEnd::Reported { .. }, _)
        ));
    }
    let sum = scores
        .iter()
        .fold(Money::ZERO, |a, (_, sc)| a + sc.round_spent);
    assert_eq!(sum, scores[2].1.spent);
    assert_eq!(s.round(RoundNo(4)).unwrap().state, RoundState::Open);
    // The chief was told each score through its inbox.
    let told = w
        .log()
        .iter()
        .filter(|e| {
            matches!(&e.event, ProjectEvent::Agent { event: x100_core::agent::AgentEvent::Delivered { what: x100_core::inbox::InboxItem::Scored { .. }, .. }, agent } if *agent == w.ceo)
        })
        .count();
    assert_eq!(told, 3);
    // Nothing of the evals is left behind.
    assert!(!w.store.dir.join("evals").join("1").exists());
    // The chief read the whole log and searched it in round 4, and its start pack tells it where
    // the objective stands: none of it shows the command.
    let said: String = w
        .store
        .transcripts
        .read(w.ceo, None, 10_000)
        .unwrap()
        .into_iter()
        .map(|e| format!("{:?}\n", e.1.item))
        .collect();
    assert!(said.contains("READ LOG"), "{said}");
    assert!(said.contains("the builder set the objective"), "{said}");
    assert!(said.contains("round 3: 30; best 30"), "{said}");
    assert!(!said.contains("xyzzy"), "an agent read the command: {said}");
    let driver = s.agent(w.ceo).unwrap().drivers.last().copied().unwrap();
    let pack = w.orch.start_pack(w.project, driver).unwrap();
    assert!(pack.contains("OBJECTIVE:"), "{pack}");
    assert!(!pack.contains("xyzzy"));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_round_at_its_budget_ends_and_no_turn_starts_until_it_is_scored() {
    let w = World::new(Setup::new(CLIMB)).await;
    // The chief's first turn and Tech's first take round 1 past this.
    let o = Objective {
        round_budget: Money::from_micros(300_000),
        ..objective("sleep 1; cat score.txt")
    };
    w.orch
        .set_objective(w.project, Some(o))
        .await
        .expect("the objective is set");
    w.until("round 1 is scored", |s| {
        s.round(RoundNo(1)).is_some_and(|r| r.scored().is_some())
    })
    .await;
    let log = w.log();
    let ended = log
        .iter()
        .position(|e| {
            matches!(
                &e.event,
                ProjectEvent::Round {
                    event: RoundEvent::Ended(RoundEnd::Budget),
                    ..
                }
            )
        })
        .unwrap_or_else(|| {
            panic!(
                "round 1 ended at its budget\n{}",
                around(&log, 0, log.len())
            )
        });
    let scored_at = log
        .iter()
        .position(|e| {
            matches!(
                &e.event,
                ProjectEvent::Round {
                    event: RoundEvent::Scored(_),
                    ..
                }
            )
        })
        .unwrap();
    let started_between = log[ended..scored_at].iter().any(|e| {
        matches!(
            &e.event,
            ProjectEvent::DriverStarted(_)
                | ProjectEvent::Driver {
                    event: DriverEvent::TurnStarted { .. },
                    ..
                }
        )
    });
    // The host saw this test fail once under load and the run here never did, so each check
    // below names the events between the round's end and its score, which say which way it went.
    assert!(
        !started_between,
        "a turn started in an ended round\n{}",
        around(&log, ended, scored_at)
    );
    // An agent that wanted a turn meanwhile waited for the round and told nobody.
    let waited = log[ended..scored_at].iter().any(|e| {
        matches!(&e.event, ProjectEvent::Agent { event: x100_core::agent::AgentEvent::NoDriver(why), .. }
            if why.iter().all(|w| matches!(w, Incompatible::RoundOver(RoundNo(1)))))
    });
    assert!(
        waited,
        "nobody asked for a turn while the round was scored\n{}",
        around(&log, ended, scored_at)
    );
    let s = w.state();
    let r1 = s.round(RoundNo(1)).unwrap();
    assert!(r1.spent >= r1.round.budget);
    // Nothing was reported yet, so main had no score file.
    assert_eq!(
        r1.scored().unwrap().outcome,
        EvalOutcome::Failed(EvalFailure::NoScore { exit: Some(1) })
    );
    // Round 2 opened and the work that waited goes on in it, to its end.
    w.until("round 2 ends", |s| {
        s.round(RoundNo(2))
            .is_some_and(|r| !matches!(r.state, RoundState::Open))
    })
    .await;
    let s = w.state();
    let scorer = w.agent("Scorer");
    assert!(
        !matches!(
            s.agent(scorer).unwrap().state,
            AgentState::Waiting(Waiting::ForDriver(_))
        ),
        "the worker still waits for a driver"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_command_reads_its_hidden_files_and_only_its_marked_lines_are_public() {
    let w = World::new(Setup::new(CLIMB)).await;
    let o = objective("cat score.txt; cat \"$X100_HIDDEN/suite\"; echo 7");
    w.orch.set_objective(w.project, Some(o)).await.unwrap();
    let hidden = w.state().objective().unwrap().hidden.clone();
    assert!(hidden.starts_with(&w.store.dir), "{}", hidden.display());
    std::fs::write(
        hidden.join("suite"),
        "expected: the answer is 42\nsummary: failed: checkout\n",
    )
    .unwrap();
    w.until("round 1 is scored", |s| {
        s.round(RoundNo(1)).is_some_and(|r| r.scored().is_some())
    })
    .await;
    let s = w.state();
    let scored = s.round(RoundNo(1)).unwrap().scored().unwrap().clone();
    assert_eq!(scored.outcome, EvalOutcome::Score(score(7.0)));
    assert_eq!(scored.summary, ["failed: checkout"]);
    let all = serde_json::to_string(&w.log()).unwrap();
    assert!(!all.contains("the answer is 42"));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_to_the_working_tree_during_the_eval_does_not_change_the_score() {
    let w = World::new(Setup::new(CLIMB)).await;
    w.orch
        .set_objective(w.project, Some(objective("sleep 2; cat score.txt")))
        .await
        .unwrap();
    w.until("round 1 ends", |s| {
        s.round(RoundNo(1))
            .is_some_and(|r| !matches!(r.state, RoundState::Open))
    })
    .await;
    // While the eval sleeps: the project's checkout, the chief's worktree and every worktree
    // the worker still has are all changed, as an agent or the builder might.
    let dir = w.project_dir();
    let worktrees: Vec<_> = std::fs::read_dir(dir.join(".x100/worktrees"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert!(
        worktrees.contains(&x100_store::Git::new(&dir).worktree_path(w.ceo)),
        "the chief's worktree is there"
    );
    for d in std::iter::once(dir.clone()).chain(worktrees) {
        std::fs::write(d.join("score.txt"), "999\n").unwrap();
    }
    w.until("round 1 is scored", |s| {
        s.round(RoundNo(1)).is_some_and(|r| r.scored().is_some())
    })
    .await;
    let s = w.state();
    assert_eq!(
        s.round(RoundNo(1)).unwrap().scored().unwrap().outcome,
        EvalOutcome::Score(score(10.0))
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_eval_past_its_time_limit_is_stopped_and_records_no_score() {
    let w = World::new(Setup::new(CLIMB)).await;
    let o = Objective {
        eval_limit: Duration::from_secs(1),
        ..objective("(sleep 30; echo late > \"$X100_HIDDEN/late\") & sleep 30; echo 5")
    };
    w.orch.set_objective(w.project, Some(o)).await.unwrap();
    let hidden = w.state().objective().unwrap().hidden.clone();
    w.until("round 1 is scored", |s| {
        s.round(RoundNo(1)).is_some_and(|r| r.scored().is_some())
    })
    .await;
    let s = w.state();
    let r = s.round(RoundNo(1)).unwrap().scored().unwrap().clone();
    assert_eq!(r.outcome, EvalOutcome::Failed(EvalFailure::TimedOut));
    assert_eq!(r.best, None);
    // What it started in the background went with it.
    std::thread::sleep(Duration::from_secs(1));
    assert!(!hidden.join("late").exists());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_objective_is_checked_and_clearing_it_drops_the_open_round() {
    let w = World::new(Setup::new(CLIMB)).await;
    let refused = w
        .orch
        .set_objective(
            w.project,
            Some(Objective {
                round_budget: Money::from_dollars(500),
                ..objective("cat score.txt")
            }),
        )
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("more than the project's whole budget")
    );
    assert!(w.state().objective().is_none());
    assert!(w.orch.set_objective(w.project, None).await.is_err());

    w.orch
        .set_objective(w.project, Some(objective("cat score.txt")))
        .await
        .unwrap();
    w.orch.set_objective(w.project, None).await.unwrap();
    let s = w.state();
    assert!(s.objective().is_none());
    assert_eq!(s.round(RoundNo(1)).unwrap().state, RoundState::Dropped);
    assert_eq!(s.round_stops(), None);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_directory_that_leads_out_of_main_through_a_link_is_refused() {
    let w = World::new(Setup::new(CLIMB)).await;
    let dir = w.project_dir();
    std::os::unix::fs::symlink("/", dir.join("out")).unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(["-c", "user.name=b", "-c", "user.email=b@x100"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["add", "out"]);
    git(&["commit", "-qm", "a link out"]);
    let o = Objective {
        dir: "out/tmp".into(),
        ..objective("echo 1")
    };
    w.orch.set_objective(w.project, Some(o)).await.unwrap();
    w.until("round 1 is scored", |s| {
        s.round(RoundNo(1)).is_some_and(|r| r.scored().is_some())
    })
    .await;
    let s = w.state();
    match &s.round(RoundNo(1)).unwrap().scored().unwrap().outcome {
        EvalOutcome::Failed(EvalFailure::CouldNotRun { why }) => {
            assert!(why.contains("leads out of main"), "{why}")
        }
        other => panic!("the eval ran: {other:?}"),
    }
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_objective_is_not_changed_or_cleared_while_a_round_is_scored() {
    let w = World::new(Setup::new(CLIMB)).await;
    w.orch
        .set_objective(w.project, Some(objective("sleep 2; cat score.txt")))
        .await
        .unwrap();
    w.until("round 1 ends", |s| {
        s.round(RoundNo(1))
            .is_some_and(|r| matches!(r.state, RoundState::Ended(_)))
    })
    .await;
    let changed = w
        .orch
        .set_objective(w.project, Some(objective("echo 99")))
        .await
        .unwrap_err();
    assert!(changed.to_string().contains("being scored"), "{changed}");
    let cleared = w.orch.set_objective(w.project, None).await.unwrap_err();
    assert!(cleared.to_string().contains("being scored"), "{cleared}");
    w.until("round 1 is scored", |s| {
        s.round(RoundNo(1)).is_some_and(|r| r.scored().is_some())
    })
    .await;
    let s = w.state();
    assert_eq!(
        s.objective().unwrap().objective.command,
        "sleep 2; cat score.txt"
    );
    assert_eq!(
        s.round(RoundNo(1)).unwrap().scored().unwrap().outcome,
        EvalOutcome::Score(score(10.0))
    );
    w.finish().await;
}

/// The chief's input for round 4 as it read it: the words of round 3's score among them.
fn round_4_input(w: &World) -> String {
    w.store
        .transcripts
        .read(w.ceo, None, 10_000)
        .unwrap()
        .into_iter()
        .find_map(|e| match e.1.item {
            x100_core::transcript::Item::Text { text } if text.starts_with("ROUND 4 INPUT") => {
                Some(text)
            }
            _ => None,
        })
        .expect("the chief read its round 4 input")
}

/// Runs the climb to round 4 with `objective`, whose command reads `score.txt` (10, 20 and 30 in
/// rounds 1 to 3) and prints what it likes, and returns each scored round's record.
async fn climb(w: &World, objective: Objective) -> Vec<x100_core::objective::Scored> {
    w.orch
        .set_objective(w.project, Some(objective))
        .await
        .unwrap();
    w.until("the chief stops at round 4", |s| {
        s.round(RoundNo(4)).is_some() && quiet(s)
    })
    .await;
    scored(w).into_iter().map(|(_, s)| s).collect()
}

fn bests(scores: &[x100_core::objective::Scored]) -> Vec<Option<f64>> {
    scores.iter().map(|s| s.best.map(Score::get)).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_round_that_scores_below_the_best_keeps_the_earlier_best_everywhere() {
    let w = World::new(Setup::new(CLIMB)).await;
    // 10, then 30, then 20.
    let scores = climb(
        &w,
        objective("case $(cat score.txt) in 20) echo 30;; 30) echo 20;; *) cat score.txt;; esac"),
    )
    .await;
    let own: Vec<_> = scores
        .iter()
        .map(|s| s.outcome.score().map(Score::get))
        .collect();
    assert_eq!(own, [Some(10.0), Some(30.0), Some(20.0)]);
    assert_eq!(bests(&scores), [Some(10.0), Some(30.0), Some(30.0)]);
    let curve: Vec<_> = w
        .state()
        .curve()
        .iter()
        .map(|p| (p.best.get(), p.score.map(Score::get)))
        .collect();
    assert_eq!(
        curve,
        [(10.0, Some(10.0)), (30.0, Some(30.0)), (30.0, Some(20.0))]
    );
    let told = round_4_input(&w);
    assert!(
        told.contains("Score: 20\nBest so far: 30 (higher is better)"),
        "{told}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rounds_whose_eval_fails_keep_the_earlier_best_and_add_no_score_to_the_curve() {
    let w = World::new(Setup::new(CLIMB)).await;
    // 10, then no number, then past the time limit.
    let o = Objective {
        eval_limit: Duration::from_secs(2),
        ..objective(
            "case $(cat score.txt) in 20) echo none; exit 3;; 30) sleep 30;; *) cat score.txt;; esac",
        )
    };
    let scores = climb(&w, o).await;
    assert_eq!(
        scores.iter().map(|s| s.outcome.clone()).collect::<Vec<_>>(),
        [
            EvalOutcome::Score(score(10.0)),
            EvalOutcome::Failed(EvalFailure::NoScore { exit: Some(3) }),
            EvalOutcome::Failed(EvalFailure::TimedOut),
        ]
    );
    assert_eq!(bests(&scores), [Some(10.0), Some(10.0), Some(10.0)]);
    let curve: Vec<_> = w
        .state()
        .curve()
        .iter()
        .map(|p| (p.best.get(), p.score.map(Score::get)))
        .collect();
    assert_eq!(curve, [(10.0, Some(10.0)), (10.0, None), (10.0, None)]);
    let told = round_4_input(&w);
    assert!(
        told.contains(
            "No score: the eval ran past its time limit and was stopped\nBest so far: 10"
        ),
        "{told}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_lower_better_a_higher_later_score_does_not_replace_the_best() {
    let w = World::new(Setup::new(CLIMB)).await;
    // 10, then 30, then 20, where lower is better.
    let o = Objective {
        direction: Direction::Lower,
        ..objective("case $(cat score.txt) in 20) echo 30;; 30) echo 20;; *) cat score.txt;; esac")
    };
    let scores = climb(&w, o).await;
    assert_eq!(bests(&scores), [Some(10.0), Some(10.0), Some(10.0)]);
    let curve: Vec<_> = w.state().curve().iter().map(|p| p.best.get()).collect();
    assert_eq!(curve, [10.0, 10.0, 10.0]);
    let told = round_4_input(&w);
    assert!(
        told.contains("Score: 20\nBest so far: 10 (lower is better)"),
        "{told}"
    );
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_eval_time_and_the_spend_recorded_are_what_the_clock_and_the_ledger_say() {
    let w = World::new(Setup::new(CLIMB)).await;
    w.orch
        .set_objective(
            w.project,
            Some(objective(
                "touch \"$X100_HIDDEN/started\"; until [ -e \"$X100_HIDDEN/go\" ]; do sleep 0.05; done; cat score.txt",
            )),
        )
        .await
        .unwrap();
    // These tests run uncontained, so the eval can say through its hidden directory that it has
    // started, and wait there until the clock has moved: a fixed sleep would let a slow machine
    // see it start only once it had ended.
    let hidden = w.state().objective().unwrap().hidden.clone();
    let started = hidden.join("started");
    let hung = std::time::Instant::now() + HUNG;
    while !started.exists() {
        // The eval runs once round 1 ends, after the turns that take it past its budget; until
        // then something works towards it.
        let s = w.state();
        let open = s
            .round(RoundNo(1))
            .is_some_and(|r| r.state == RoundState::Open);
        assert!(!(open && quiet(&s)), "round 1 never ended\n{}", w.summary());
        assert!(
            s.round(RoundNo(1)).is_none_or(|r| r.scored().is_none()),
            "round 1 was scored before its eval started"
        );
        assert!(
            std::time::Instant::now() < hung,
            "hung: the eval never started"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // The eval takes the time the clock says it took, not the machine's.
    w.clock.advance(Duration::from_secs(90));
    std::fs::write(hidden.join("go"), "").unwrap();
    w.until("round 1 is scored", |s| {
        s.round(RoundNo(1)).is_some_and(|r| r.scored().is_some())
    })
    .await;
    let s = w.state();
    let r1 = s.round(RoundNo(1)).unwrap();
    let scored = r1.scored().unwrap();
    assert_eq!(scored.took, Duration::from_secs(90));
    // The spend recorded is the ledger's: the project's in all, and what this round charged.
    let charged: Money = w
        .log()
        .iter()
        .take_while(|e| {
            !matches!(
                &e.event,
                ProjectEvent::Round {
                    event: RoundEvent::Scored(_),
                    ..
                }
            )
        })
        .filter_map(|e| match &e.event {
            ProjectEvent::Charged(c) => Some(c.cost),
            _ => None,
        })
        .fold(Money::ZERO, |a, c| a + c);
    assert!(charged > Money::ZERO);
    assert_eq!(scored.spent, charged);
    assert_eq!(scored.round_spent, charged);
    assert_eq!(r1.spent, charged);
    w.finish().await;
}
