//! The objective and its rounds as the fold keeps them: a round is ended once and scored once,
//! charges count in the round that was current, an ended round or one at its budget stops turns,
//! and the curve of the best score against spend comes from the scores alone.

use std::time::Duration;

use x100_core::action::AskMeAbout;
use x100_core::effort::EffortRange;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{Corrupt, ProjectState};
use x100_core::id::{AgentId, OneOffCallId};
use x100_core::ledger::{Charge, ChargeSource, CostBasis, Payer};
use x100_core::money::{Money, Percent, Usage};
use x100_core::objective::{
    Direction, EvalFailure, EvalOutcome, Objective, Round, RoundEnd, RoundEvent, RoundNo,
    RoundState, Score, Scored,
};
use x100_core::party::Actor;
use x100_core::project::{Identity, Settings};
use x100_core::time::Timestamp;

const CEO: AgentId = AgentId::from_u128(1);

fn objective() -> Objective {
    Objective {
        command: "cat score".into(),
        dir: "".into(),
        direction: Direction::Higher,
        eval_limit: Duration::from_secs(60),
        round_budget: Money::from_dollars(2),
        round_time: None,
        network: false,
    }
}

fn start() -> Vec<ProjectEvent> {
    vec![
        ProjectEvent::Created {
            name: "Fernleaf".into(),
            ceo: CEO,
            charter: "Own the outcome.".into(),
            effort: EffortRange::FULL,
            settings: Settings {
                ask_me_about: AskMeAbout::HighRiskOnly,
                budget: Money::from_dollars(50),
                lab_share: Percent::new(10).unwrap(),
                review: Default::default(),
                sandbox: Default::default(),
                trial_before_commit: false,
                remote_repo: false,
                after_merge: None,
                reflection: Default::default(),
                allowed: Default::default(),
            },
        },
        ProjectEvent::CodeDirSet {
            dir: "/code/shop".into(),
        },
        ProjectEvent::Renamed(Identity {
            name: "Shop".into(),
            intent: "A shop.".into(),
        }),
    ]
}

fn charge(dollars: u64) -> ProjectEvent {
    ProjectEvent::Charged(Charge {
        payer: Payer::Project,
        source: ChargeSource::OneOff {
            call: OneOffCallId::from_u128(dollars as u128),
        },
        usage: Usage::default(),
        cost: Money::from_dollars(dollars),
        basis: CostBasis::Reported,
    })
}

fn opened(n: u32) -> ProjectEvent {
    ProjectEvent::RoundOpened(Round {
        number: RoundNo(n),
        budget: Money::from_dollars(2),
        time: None,
    })
}

fn round(n: u32, event: RoundEvent) -> ProjectEvent {
    ProjectEvent::Round {
        round: RoundNo(n),
        event,
    }
}

fn scored(score: Option<f64>, best: Option<f64>, spent: u64, round_spent: u64) -> RoundEvent {
    RoundEvent::Scored(Scored {
        commit: None,
        outcome: match score {
            Some(v) => EvalOutcome::Score(Score::new(v).unwrap()),
            None => EvalOutcome::Failed(EvalFailure::TimedOut),
        },
        best: best.and_then(Score::new),
        spent: Money::from_dollars(spent),
        round_spent: Money::from_dollars(round_spent),
        took: Duration::from_secs(3),
        summary: vec![],
    })
}

fn fold(events: Vec<ProjectEvent>) -> Result<ProjectState, Corrupt> {
    let mut state = ProjectState::default();
    for (i, event) in events.into_iter().enumerate() {
        let envelope = Envelope {
            seq: Seq(i as u64 + 1),
            at: Timestamp::from_millis(1_000 + i as u64),
            by: Actor::Daemon,
            event,
        };
        state.apply(&envelope).map_err(|e| e.cause)?;
    }
    Ok(state)
}

fn with(mut events: Vec<ProjectEvent>, more: Vec<ProjectEvent>) -> Vec<ProjectEvent> {
    events.extend(more);
    events
}

fn set() -> ProjectEvent {
    ProjectEvent::ObjectiveSet {
        objective: objective(),
        hidden: "/data/projects/p/objective".into(),
    }
}

#[test]
fn three_rounds_fold_into_a_rising_curve_of_the_best_score_against_spend() {
    let s = fold(with(
        start(),
        vec![
            set(),
            opened(1),
            charge(1),
            round(1, RoundEvent::Ended(RoundEnd::Budget)),
            // A turn that was running when the round ended is paid for by that round.
            charge(1),
            round(1, scored(Some(3.0), Some(3.0), 2, 2)),
            opened(2),
            charge(1),
            round(2, RoundEvent::Ended(RoundEnd::Time)),
            round(2, scored(None, Some(3.0), 3, 1)),
            opened(3),
            charge(1),
            round(3, RoundEvent::Ended(RoundEnd::Time)),
            round(3, scored(Some(5.0), Some(5.0), 4, 1)),
        ],
    ))
    .unwrap();
    let spent: Vec<_> = s.rounds().map(|r| r.spent).collect();
    assert_eq!(
        spent,
        [
            Money::from_dollars(2),
            Money::from_dollars(1),
            Money::from_dollars(1)
        ]
    );
    let curve: Vec<_> = s
        .curve()
        .iter()
        .map(|p| (p.round.0, p.spent, p.best.get(), p.score.map(Score::get)))
        .collect();
    assert_eq!(
        curve,
        [
            (1, Money::from_dollars(2), 3.0, Some(3.0)),
            (2, Money::from_dollars(3), 3.0, None),
            (3, Money::from_dollars(4), 5.0, Some(5.0)),
        ]
    );
    assert_eq!(s.round_stops(), None);
}

#[test]
fn an_ended_round_and_an_open_one_at_its_budget_stop_turns() {
    let base = with(start(), vec![set(), opened(1)]);
    assert_eq!(fold(base.clone()).unwrap().round_stops(), None);
    let at_budget = fold(with(base.clone(), vec![charge(2)])).unwrap();
    assert_eq!(at_budget.round_stops(), Some(RoundNo(1)));
    let ended = fold(with(
        base,
        vec![round(1, RoundEvent::Ended(RoundEnd::Time))],
    ))
    .unwrap();
    assert_eq!(ended.round_stops(), Some(RoundNo(1)));
}

#[test]
fn a_round_is_ended_once_and_scored_once() {
    let ended = with(
        start(),
        vec![
            set(),
            opened(1),
            round(1, RoundEvent::Ended(RoundEnd::Time)),
        ],
    );
    let twice = with(
        ended.clone(),
        vec![round(1, RoundEvent::Ended(RoundEnd::Budget))],
    );
    assert!(matches!(fold(twice), Err(Corrupt::Rejected(_))));
    let scored_twice = with(
        ended.clone(),
        vec![
            round(1, scored(Some(1.0), Some(1.0), 0, 0)),
            round(1, scored(Some(1.0), Some(1.0), 0, 0)),
        ],
    );
    assert!(matches!(fold(scored_twice), Err(Corrupt::Rejected(_))));
    let open_scored = with(
        start(),
        vec![set(), opened(1), round(1, scored(Some(1.0), None, 0, 0))],
    );
    assert!(matches!(fold(open_scored), Err(Corrupt::Rejected(_))));
}

#[test]
fn rounds_open_in_order_one_at_a_time_and_only_under_an_objective() {
    assert_eq!(
        fold(with(start(), vec![opened(1)])).unwrap_err(),
        Corrupt::NoObjective
    );
    assert_eq!(
        fold(with(start(), vec![set(), opened(2)])).unwrap_err(),
        Corrupt::RoundOutOfOrder {
            expected: RoundNo(1)
        }
    );
    assert_eq!(
        fold(with(start(), vec![set(), opened(1), opened(2)])).unwrap_err(),
        Corrupt::RoundStillOn
    );
}

#[test]
fn clearing_the_objective_needs_the_round_dropped_or_scored_first() {
    let open = with(start(), vec![set(), opened(1)]);
    assert_eq!(
        fold(with(open.clone(), vec![ProjectEvent::ObjectiveCleared])).unwrap_err(),
        Corrupt::RoundStillOn
    );
    let s = fold(with(
        open,
        vec![
            round(1, RoundEvent::Dropped),
            ProjectEvent::ObjectiveCleared,
            charge(1),
        ],
    ))
    .unwrap();
    assert!(s.objective().is_none());
    assert_eq!(s.round(RoundNo(1)).unwrap().state, RoundState::Dropped);
    // A dropped round takes no more charges, and stops nothing.
    assert_eq!(s.round(RoundNo(1)).unwrap().spent, Money::ZERO);
    assert_eq!(s.round_stops(), None);
}

#[test]
fn an_objective_needs_a_code_directory() {
    let created = start().into_iter().take(1).collect();
    assert_eq!(
        fold(with(created, vec![set()])).unwrap_err(),
        Corrupt::NoCodeDirectory
    );
}

#[test]
fn a_project_with_no_objective_has_no_rounds_and_nothing_stops_for_one() {
    let s = fold(with(start(), vec![charge(1)])).unwrap();
    assert!(s.objective().is_none());
    assert_eq!(s.rounds().count(), 0);
    assert_eq!(s.round_stops(), None);
    assert!(s.curve().is_empty());
}

/// A snapshot taken before rounds existed has no `rounds` and a project with no `objective`, and
/// still reads.
#[test]
fn a_state_serialised_without_rounds_still_reads() {
    let s = fold(start()).unwrap();
    let mut value = serde_json::to_value(&s).unwrap();
    value.as_object_mut().unwrap().remove("rounds");
    value["project"]
        .as_object_mut()
        .unwrap()
        .remove("objective");
    let back: ProjectState = serde_json::from_value(value).unwrap();
    assert_eq!(back, s);
}
