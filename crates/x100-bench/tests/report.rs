//! The report's numbers are the results' numbers: each number a person reads in the report, for
//! every arm and every run, is read out of it as written and held to the `result.json` it was
//! made from. The runs are made by hand, so this needs no browser and no daemon.

mod common;

use x100_bench::arm::{Arm, Given};
use x100_bench::curve::{Scored, figures};
use x100_bench::record::{Ending, OperatorAct, RoundEnding, RoundRow, RunResult, TeamChangeRow};
use x100_bench::task::{Task, Waits, dollars};

fn row(round: u32, spent: f64, score: Option<f64>, best: f64, ended: RoundEnding) -> RoundRow {
    RoundRow {
        round,
        checkpoint: None,
        ended,
        scored: ended != RoundEnding::Open,
        spent: dollars(spent),
        round_spent: dollars(0.5),
        score,
        best,
        summary: Vec::new(),
        eval_failed: score
            .is_none()
            .then(|| "the eval ran past its limit".to_owned())
            .filter(|_| ended != RoundEnding::Open),
        team: if round == 1 {
            Vec::new()
        } else {
            vec!["Tech, with 2 workers".into(), "Design".into()]
        },
    }
}

fn result(arm: Arm, run: u32, rounds: Vec<RoundRow>, ending: Ending) -> RunResult {
    let scored: Vec<Scored> = rounds
        .iter()
        .filter(|r| r.scored)
        .map(|r| Scored {
            spent: r.spent,
            score: r.score,
        })
        .collect();
    let team_changes = if arm == Arm::Solo {
        Vec::new()
    } else {
        vec![
            TeamChangeRow {
                round: None,
                by: "the chief, forming the first team".into(),
                steps: vec![
                    "Tech joins: builds it".into(),
                    "Design joins: draws it".into(),
                ],
                why: "The brief needs both.".into(),
                signals: Vec::new(),
            },
            TeamChangeRow {
                round: Some(3),
                by: "the chief, from a reflection".into(),
                steps: vec!["Product joins: owns search & history".into()],
                why: "The score stalled <twice>.".into(),
                signals: vec!["ScoreStalled: no rise in 2 rounds".into()],
            },
        ]
    };
    let operator = vec![
        OperatorAct {
            round: None,
            waits: None,
            what: "Shelf: a book-lending app".into(),
            did: "sent the brief".into(),
            waited_ms: 0,
        },
        OperatorAct {
            round: Some(2),
            waits: Some(Waits::Held),
            what: format!("an action of {arm}'s lead held for the builder"),
            did: "denied".into(),
            waited_ms: 1250 + u64::from(run),
        },
    ];
    RunResult {
        task: "product-build".into(),
        arm,
        run,
        on: "the scripted fake harness, on the fake clock".into(),
        fake: true,
        given: Given {
            budget: dollars(3.0),
            round_budget: dollars(1.0),
            harness: "fake-anthropic".into(),
            model: "fake-small".into(),
            project: None,
        },
        max_score: 25.0,
        ending,
        spent: rounds.iter().map(|r| r.spent).max().unwrap_or_default(),
        figures: figures(&scored, dollars(3.0), 25.0),
        rounds,
        team_changes,
        reflections: Vec::new(),
        operator,
        waiting_at_end: Vec::new(),
        chief: None,
        windows: Vec::new(),
        cache: None,
        seconds: 12.0,
    }
}

#[test]
fn every_number_the_report_shows_is_its_results_number() {
    use RoundEnding::*;
    let runs = [
        result(
            Arm::Solo,
            1,
            vec![
                row(1, 0.5, Some(15.0), 15.0, TurnEnded),
                row(2, 1.5, Some(15.0), 15.0, Budget),
                row(3, 2.0, Some(17.0), 17.0, TurnEnded),
            ],
            Ending::Idle,
        ),
        result(
            Arm::Fixed,
            1,
            vec![
                row(1, 0.5, Some(8.0), 8.0, Reported),
                row(2, 1.0, Some(15.0), 15.0, Reported),
                row(3, 2.5, None, 15.0, Budget),
                row(4, 3.0, None, 15.0, Open),
            ],
            Ending::Budget,
        ),
        result(
            Arm::Evolving,
            1,
            vec![
                row(1, 0.5, Some(8.0), 8.0, Reported),
                row(2, 1.0, Some(15.0), 15.0, Reported),
                row(3, 1.5, Some(15.0), 15.0, Reported),
                row(4, 2.0, Some(15.0), 15.0, Reported),
                row(5, 2.5, Some(21.0), 21.0, Reported),
                row(6, 3.0, Some(25.0), 25.0, Reported),
            ],
            Ending::Budget,
        ),
        result(
            Arm::Evolving,
            2,
            vec![
                row(1, 0.5, Some(8.0), 8.0, Reported),
                row(2, 1.0, Some(8.0), 8.0, Reported),
                row(3, 1.5, Some(8.0), 8.0, Budget),
                row(4, 2.0, Some(19.0), 19.0, Reported),
            ],
            Ending::WallClock,
        ),
    ];
    let out = tempfile::tempdir().unwrap();
    for r in &runs {
        let dir = out.path().join(format!("{}-{}", r.arm, r.run));
        std::fs::create_dir_all(&dir).unwrap();
        r.write(&dir).unwrap();
    }
    let task = Task::read(std::path::Path::new(common::TASK)).unwrap();
    let html =
        std::fs::read_to_string(x100_bench::report::write(&task, out.path()).unwrap()).unwrap();
    // What the report is held to is what the runs wrote, read back as any reader would.
    let written: Vec<RunResult> = runs
        .iter()
        .map(|r| RunResult::read(&out.path().join(format!("{}-{}", r.arm, r.run))).unwrap())
        .collect();
    assert_eq!(written.len(), runs.len());
    common::numbers::check(&html, &written);
}
