//! R4's check, on the fake harness: the three arms each run to their budget, the runner writes
//! each one's curve and its area, the evolving arm's team changes between rounds, two runs of one
//! arm give the same curve, and the report holds every arm with the numbers of its results.
//!
//! The arms are real runs of a small task of the climb's own: the product build with one scenario
//! of each part of its reference solution (see [`common::climb_task`]). A daemon on the fake clock
//! runs the x100 arms and one sandboxed agent runs solo, and every round is scored by the hidden
//! suite in a headless browser against the files the scripted agents wrote. What each scores
//! follows from the scripts in `bench/tasks/product-build/fake`, so the numbers below are worked
//! out from them. The product build's own suite is proved part by part in `suite.rs`.

mod common;

use x100_bench::arm::Arm;
use x100_bench::record::{Ending, RoundEnding, RunResult};
use x100_bench::run::{Found, found};
use x100_bench::task::{Task, dollars};

fn scores(r: &RunResult) -> Vec<Option<f64>> {
    r.rounds
        .iter()
        .filter(|x| x.scored)
        .map(|x| x.score)
        .collect()
}

fn close(a: f64, b: f64, what: &str) {
    assert!((a - b).abs() < 1e-9, "{what}: {a} is not {b}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_three_arms_run_to_their_budget_and_the_report_draws_each_curve() {
    let Some(browser) = common::skip() else {
        return;
    };
    let dir = common::dir();
    let task = Task::read(&common::climb_task(dir.path())).unwrap();
    assert_eq!(task.max_score, 4.0);
    let out = dir.path().join("out");
    // The four runs go at once, each with a daemon or a sandbox of its own: the arms share
    // nothing, so running together must not change what any of them scores.
    let some = |v: &[f64]| v.iter().map(|s| Some(*s)).collect::<Vec<_>>();
    let arms = [
        (Arm::Evolving, 1, &[1.0, 2.0, 2.0, 2.0, 3.0][..]),
        (Arm::Fixed, 1, &[1.0, 2.0, 2.0, 2.0, 2.0][..]),
        (Arm::Solo, 1, &[2.0; 6][..]),
        (Arm::Evolving, 2, &[1.0, 2.0, 2.0, 2.0, 3.0][..]),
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
        assert_eq!(found(&dir), Found::Finished, "{arm} result={r:?}");
        assert!(dir.join("curve.csv").exists());
        // Each ran to its budget, $3, in six rounds of fifty cents, scoring as its script says,
        // and each round ended by its work being done, not by its budget.
        assert_eq!(
            r.ending,
            Ending::Budget,
            "{arm} {} result={r:?}",
            r.ending.words()
        );
        assert_eq!(r.spent, dollars(3.0), "{arm}");
        // Each round's eval runs the suite under its scenarios' own limits on the wall clock (the
        // app's first answer, a page coming to rest, a scenario's whole time), so a score off its
        // script's names the scenarios that failed and why an eval gave none.
        assert_eq!(
            scores(&r),
            some(expected),
            "{arm} run {run}: {:#?}",
            r.rounds
                .iter()
                .filter(|x| x.scored)
                .map(|x| (x.round, x.score, &x.summary, &x.eval_failed))
                .collect::<Vec<_>>()
        );
        let done = if arm == Arm::Solo {
            RoundEnding::TurnEnded
        } else {
            RoundEnding::Reported
        };
        assert!(
            r.rounds
                .iter()
                .filter(|x| x.scored)
                .all(|x| x.ended == done),
            "{arm}: {:?}",
            r.rounds.iter().map(|x| x.ended).collect::<Vec<_>>()
        );
        runs.push(r);
    }
    let [evolving, fixed, solo, again] = &runs[..] else {
        unreachable!()
    };

    // The area under each curve from $0 to $3, of a most of 4 × $3 = 12.
    // Solo: 2 from $0.50 to $3. Fixed: 1 for 50 cents, then 2 for $2. Evolving: as fixed to
    // $2, then 2 to $2.50 and 3 for 50 cents.
    close(solo.figures.area, 5.0, "solo's area");
    close(fixed.figures.area, 3.5, "fixed's area");
    close(evolving.figures.area, 3.5, "evolving's area");
    close(evolving.figures.share, 3.5 / 12.0, "evolving's share");
    assert_eq!(
        [solo, fixed, evolving].map(|r| (r.figures.final_score, r.figures.plateau_breaks)),
        [(2.0, 0), (2.0, 0), (3.0, 1)]
    );
    let csv = std::fs::read_to_string(out.join("evolving-1/curve.csv")).unwrap();
    assert!(csv.contains("\n5,3.00,0.50,3,3,"), "{csv}");

    // The evolving arm's runner-owned stall signal caused the chief to propose a team change,
    // which the scripted builder approved; the fixed arm's never changed.
    let by_builder: Vec<_> = evolving
        .team_changes
        .iter()
        .filter(|c| c.by.starts_with("the builder, approving"))
        .collect();
    assert_eq!(by_builder.len(), 1, "{:#?}", evolving.team_changes);
    assert_eq!(by_builder[0].round, None);
    assert!(by_builder[0].steps[0].starts_with("Product joins"));
    assert!(by_builder[0].signals.is_empty());
    let team = |r: &RunResult, n: u32| r.rounds.iter().find(|x| x.round == n).unwrap().team.clone();
    assert!(team(evolving, 4).iter().any(|l| l.starts_with("Product")));
    assert!(team(evolving, 5).iter().any(|l| l.starts_with("Product")));
    assert_eq!(fixed.team_changes.len(), 1, "only the first team");
    assert!(fixed.reflections.is_empty());
    assert!(evolving.reflections.is_empty());

    // Two runs of one arm give the same curve and the same team.
    let curve = |r: &RunResult| {
        r.rounds
            .iter()
            .map(|x| (x.round, x.spent, x.score, x.best, x.team.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(curve(evolving), curve(again));
    assert_eq!(evolving.team_changes, again.team_changes);
    assert_eq!(evolving.figures, again.figures);

    // The arms differ in nothing but the settings named for them: the x100 arms only in
    // reflection, and solo in having no project at all.
    for r in &runs {
        assert_eq!(
            (
                r.given.budget,
                r.given.round_budget,
                &r.given.harness,
                &r.given.model
            ),
            (
                fixed.given.budget,
                fixed.given.round_budget,
                &fixed.given.harness,
                &fixed.given.model
            ),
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
    // Each daemon gives the harness an id of its own, so only the count of harnesses compares.
    assert_eq!(f.allowed.len(), e.allowed.len());
    e.allowed = f.allowed.clone();
    assert_eq!(f, e, "the x100 arms differ only in reflection");
    assert_eq!(
        f.review,
        x100_core::review::Review {
            merges: Some(x100_core::review::MergeReview::None),
            check: None,
        },
        "the daemon holds the review settings stated: no merge waits, no check command"
    );
    assert!(solo.given.project.is_none());

    // The report holds each run of each arm, its curve drawn, and every number it shows is the
    // number in the `result.json` of its run.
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
