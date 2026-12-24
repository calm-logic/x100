mod common;

use x100_bench::arm::Arm;
use x100_bench::record::{Ending, RoundEnding, RunResult};
use x100_bench::run::{Found, found};
use x100_bench::task::{Task, dollars};

fn scores(r: &RunResult) -> Vec<Option<f64>> {
    r.rounds.iter().map(|x| x.score).collect()
}

fn close(a: f64, b: f64, what: &str) {
    assert!((a - b).abs() < 1e-9, "{what}: {a} is not {b}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_three_arms_run_to_their_budget_and_the_report_draws_each_curve() {
    let Some(browser) = common::skip() else {
        return;
    };
    let dir = common::dir();
    let task = Task::read(&common::climb_task(dir.path())).unwrap();
    assert_eq!(task.max_score, 4.0);
    let out = dir.path().join("out");
    let some = |v: &[f64]| v.iter().map(|s| Some(*s)).collect::<Vec<_>>();
    let arms: [(Arm, u32, &[f64]); 4] = [
        (Arm::Evolving, 1, &[1.0, 2.0, 2.0, 2.0, 3.0]),
        (Arm::Fixed, 1, &[1.0, 2.0, 2.0, 2.0, 2.0, 2.0]),
        (Arm::Solo, 1, &[2.0; 6]),
        (Arm::Evolving, 2, &[1.0, 2.0, 2.0, 2.0, 3.0]),
    ];
    let ran = futures::future::join_all(arms.iter().map(|(arm, run, _)| {
        let mut plan = common::plan(&task, *arm, *run, &out, &browser);
        async move {
            let r = x100_bench::run::run(&mut plan).await;
            (plan.dir, r)
        }
    }))
    .await;
    let mut runs = Vec::new();
    for ((arm, run, expected), (dir, r)) in arms.into_iter().zip(ran) {
        let r = r.unwrap_or_else(|e| panic!("{arm} run {run}: {e}"));
        assert_eq!(found(&dir), Found::Finished);
        assert!(dir.join("curve.csv").exists());
        assert_eq!(r.ending, Ending::Budget, "{arm} {}", r.ending.words());
        assert_eq!(r.spent, dollars(3.0), "{arm}");
        assert_eq!(
            scores(&r),
            some(expected),
            "{arm} run {run}: {:#?}",
            r.rounds
                .iter()
                .map(|x| (x.round, x.score, &x.summary, &x.eval_failed))
                .collect::<Vec<_>>()
        );
        let done = if arm == Arm::Solo {
            RoundEnding::TurnEnded
        } else {
            RoundEnding::Rested
        };
        if arm != Arm::Solo {
            assert_eq!(
                common::corrections(&dir),
                0,
                "{arm} run {run}: a round given as the builder's task is no correction"
            );
        }
        let (last, before) = r.rounds.split_last().expect("a round");
        assert!(
            before.iter().all(|x| x.ended == done) && last.ended == RoundEnding::Budget,
            "{arm}: {:?}",
            r.rounds.iter().map(|x| x.ended).collect::<Vec<_>>()
        );
        runs.push(r);
    }
    let [evolving, fixed, solo, again] = &runs[..] else {
        unreachable!()
    };

    close(solo.figures.area, 5.0, "solo's area");
    close(fixed.figures.area, 4.5, "fixed's area");
    close(evolving.figures.area, 4.5, "evolving's area");
    close(evolving.figures.share, 4.5 / 12.0, "evolving's share");
    assert_eq!(
        [solo, fixed, evolving].map(|r| (r.figures.final_score, r.figures.plateau_breaks)),
        [(2.0, 0), (2.0, 0), (3.0, 1)]
    );
    assert!(evolving.figures.final_score > fixed.figures.final_score);
    let csv = std::fs::read_to_string(out.join("evolving-1/curve.csv")).unwrap();
    assert!(csv.contains("\n5,3.00,1.00,3,3,"), "{csv}");

    let rounds: Vec<Option<u32>> = evolving.reflections.iter().map(|f| f.round).collect();
    assert_eq!(
        rounds,
        [1, 2, 3, 4, 5, 5].map(Some),
        "a reflection after each accepted task, two in round 5 where Product's task is accepted too: {:#?}",
        evolving.reflections
    );
    assert!(
        evolving
            .reflections
            .iter()
            .all(|f| f.trigger == "the builder's task was accepted")
    );
    assert!(fixed.reflections.is_empty());

    let curve = |r: &RunResult| {
        r.rounds
            .iter()
            .map(|x| (x.round, x.spent, x.score, x.best))
            .collect::<Vec<_>>()
    };
    assert_eq!(curve(evolving), curve(again));
    assert_eq!(evolving.reflections, again.reflections);
    assert_eq!(evolving.figures, again.figures);

    for r in &runs {
        assert_eq!(
            (r.given.budget, &r.given.harness, &r.given.model),
            (fixed.given.budget, &fixed.given.harness, &fixed.given.model),
            "{}",
            r.arm
        );
    }
    let (f, mut e) = (
        fixed.given.project.clone().unwrap(),
        evolving.given.project.clone().unwrap(),
    );
    assert_ne!(f.reflection, e.reflection);
    e.reflection = f.reflection;
    assert_eq!(f.allowed.len(), e.allowed.len());
    e.allowed = f.allowed.clone();
    assert_eq!(f, e, "the x100 arms differ only in reflection");
    assert_eq!(
        f.review,
        x100_core::review::Review {
            merges: Some(false),
            check: None,
            agents: x100_core::review::AgentsReview::EveryPart,
        },
        "the daemon holds the review settings stated: no merge waits, no check command"
    );
    assert!(solo.given.project.is_none());

    let report = x100_bench::report::write(&task, &out).unwrap();
    let html = std::fs::read_to_string(report).unwrap();
    for slot in 0..3 {
        let drawn = format!("fill=\"none\" stroke=\"var(--c{slot})\"");
        assert!(html.contains(&drawn), "a curve in colour {slot}");
    }
    assert_eq!(html.matches("<path d=\"M").count(), 4, "a curve per run");
    assert!(html.contains("These numbers come from the scripted fake harness"));
    let written: Vec<RunResult> = ["evolving-1", "fixed-1", "solo-1", "evolving-2"]
        .iter()
        .map(|d| RunResult::read(&out.join(d)).unwrap())
        .collect();
    common::numbers::check(&html, &written);
}
