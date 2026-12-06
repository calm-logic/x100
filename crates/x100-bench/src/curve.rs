//! The curve of the best score so far against dollars, and the numbers read from it.
//!
//! The curve is a step function over the money spent, from nothing to the budget. Before the
//! first scored round it stands at [`FLOOR`]; at each round scored within the budget it steps to
//! the best score so far, and it holds there until the next. A run that ends under its budget
//! holds its last best to the budget: money it did not spend could not have lowered its best. A
//! round scored past the budget, which a turn running when the budget was reached can cause, is
//! kept in the run's record and left out of every number here.

use serde::{Deserialize, Serialize};
use x100_core::money::Money;

/// Where every curve starts: what a task's starting state scores. The product build's starting
/// state passes no scenario, which its test checks.
pub(crate) const FLOOR: f64 = 0.0;

/// One scored round: the project's spend when its score was recorded, and its score, `None` when
/// its eval failed, which improves nothing.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Scored {
    pub spent: Money,
    pub score: Option<f64>,
}

/// A step of the curve: from `spent` on, the best score so far is `best`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub spent: Money,
    pub best: f64,
}

/// The numbers of one run.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Figures {
    /// The area under the curve from no money to the budget, in score-dollars: for the product
    /// build, scenarios passed times dollars.
    pub area: f64,
    /// The area as a share of the most there could be, a curve at the suite's full score from the
    /// first dollar: `area / (budget × max)`, from 0 to 1. This is the headline.
    pub share: f64,
    /// The best score at the budget.
    pub final_score: f64,
    /// How many times the best rose after two or more scored rounds in a row that did not raise
    /// it: the direct measure of breaking a plateau.
    pub plateau_breaks: u32,
}

/// What a round's eval gave, as the curve takes it: its score, or why it has none. A score the
/// suite could not have given, above its size or below nothing, is a broken eval's: it is refused
/// and counts as a failed eval, never clamped into a number that looks earned.
pub fn admit(
    score: Option<f64>,
    failed: Option<String>,
    max: f64,
) -> (Option<f64>, Option<String>) {
    match score {
        Some(s) if !(FLOOR..=max).contains(&s) => (
            None,
            Some(format!(
                "refused: the eval gave {s}, outside {FLOOR} to {max}"
            )),
        ),
        _ => (score, failed),
    }
}

/// The rounds scored within `budget`, in the order they were scored, as steps of the curve.
pub fn steps(rounds: &[Scored], budget: Money) -> Vec<Step> {
    let mut best = FLOOR;
    rounds
        .iter()
        .filter(|r| r.spent <= budget)
        .map(|r| {
            if let Some(s) = r.score {
                best = best.max(s);
            }
            Step {
                spent: r.spent,
                best,
            }
        })
        .collect()
}

/// The figures of a run whose rounds are `rounds`, at `budget`, on a task whose full score is
/// `max`.
pub fn figures(rounds: &[Scored], budget: Money, max: f64) -> Figures {
    let steps = steps(rounds, budget);
    let dollars = |m: Money| m.micros() as f64 / 1_000_000.0;
    let mut area = 0.0;
    for (i, step) in steps.iter().enumerate() {
        let until = steps.get(i + 1).map_or(budget, |next| next.spent);
        area += step.best * (dollars(until) - dollars(step.spent));
    }
    let final_score = steps.last().map_or(FLOOR, |s| s.best);
    let most = dollars(budget) * max;
    Figures {
        area,
        share: if most > 0.0 { area / most } else { 0.0 },
        final_score,
        plateau_breaks: plateau_breaks(&steps),
    }
}

fn plateau_breaks(steps: &[Step]) -> u32 {
    let mut before = FLOOR;
    let mut flat = 0;
    let mut breaks = 0;
    for step in steps {
        if step.best > before {
            if flat >= 2 {
                breaks += 1;
            }
            flat = 0;
        } else {
            flat += 1;
        }
        before = step.best;
    }
    breaks
}

/// Several runs of one arm, combined as `docs/BENCHMARK.md` asks: the median, with the range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spread {
    pub median: f64,
    pub low: f64,
    pub high: f64,
    pub runs: usize,
}

/// The median and range of `values`; with an even number, the median is the mean of the middle
/// two. `None` for no values.
pub fn spread(values: &[f64]) -> Option<Spread> {
    let mut v: Vec<f64> = values.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    let median = match n {
        0 => return None,
        _ if n % 2 == 1 => v[n / 2],
        _ => (v[n / 2 - 1] + v[n / 2]) / 2.0,
    };
    Some(Spread {
        median,
        low: v[0],
        high: v[n - 1],
        runs: n,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rounds(points: &[(f64, Option<f64>)]) -> Vec<Scored> {
        points
            .iter()
            .map(|&(dollars, score)| Scored {
                spent: Money::from_micros((dollars * 1_000_000.0).round() as u64),
                score,
            })
            .collect()
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} is not {b}");
    }

    #[test]
    fn a_run_with_no_scored_round_has_nothing_under_its_curve() {
        let f = figures(&[], Money::from_dollars(3), 25.0);
        assert_eq!(
            f,
            Figures {
                area: 0.0,
                share: 0.0,
                final_score: 0.0,
                plateau_breaks: 0
            }
        );
    }

    #[test]
    fn the_area_sums_each_best_over_the_money_until_the_next_round() {
        // 0 until $1, 8 from $1 to $2, 15 from $2 to $3: 8 + 15 = 23 scenario-dollars, of a most
        // of 3 × 25 = 75.
        let f = figures(
            &rounds(&[(1.0, Some(8.0)), (2.0, Some(15.0)), (3.0, Some(15.0))]),
            Money::from_dollars(3),
            25.0,
        );
        close(f.area, 23.0);
        close(f.share, 23.0 / 75.0);
        close(f.final_score, 15.0);
        assert_eq!(f.plateau_breaks, 0);
    }

    #[test]
    fn a_run_that_ends_under_its_budget_holds_its_best_to_the_budget() {
        // 10 from $1 to the budget of $4: 30.
        let f = figures(&rounds(&[(1.0, Some(10.0))]), Money::from_dollars(4), 25.0);
        close(f.area, 30.0);
        close(f.final_score, 10.0);
    }

    #[test]
    fn a_round_scored_past_the_budget_counts_for_nothing() {
        // 5 from $1 to $2; the 20 at $2.50 is past the budget.
        let f = figures(
            &rounds(&[(1.0, Some(5.0)), (2.5, Some(20.0))]),
            Money::from_dollars(2),
            25.0,
        );
        close(f.area, 5.0);
        close(f.final_score, 5.0);
    }

    #[test]
    fn a_worse_round_or_a_failed_eval_leaves_the_best_where_it_was() {
        // 10 from $1 to $3: the 6 at $2 and the failed eval at $2.50 do not lower it.
        let f = figures(
            &rounds(&[(1.0, Some(10.0)), (2.0, Some(6.0)), (2.5, None)]),
            Money::from_dollars(3),
            25.0,
        );
        close(f.area, 20.0);
        close(f.final_score, 10.0);
    }

    #[test]
    fn a_plateau_break_is_a_rise_after_two_or_more_flat_rounds() {
        // Rises at rounds 1, 4, 6 and 9; rounds 4 and 9 follow two flat rounds, round 6 one.
        let scores = [5.0, 5.0, 5.0, 9.0, 9.0, 12.0, 12.0, 12.0, 20.0];
        let points: Vec<(f64, Option<f64>)> = scores
            .iter()
            .enumerate()
            .map(|(i, s)| (i as f64 + 1.0, Some(*s)))
            .collect();
        let f = figures(&rounds(&points), Money::from_dollars(9), 25.0);
        assert_eq!(f.plateau_breaks, 2);
        // Two failed evals are two flat rounds, and a first round that scores nothing is flat too.
        let f = figures(
            &rounds(&[(1.0, Some(0.0)), (2.0, None), (3.0, Some(8.0))]),
            Money::from_dollars(3),
            25.0,
        );
        assert_eq!(f.plateau_breaks, 1);
        let f = figures(
            &rounds(&[(1.0, Some(5.0)), (2.0, None), (3.0, Some(8.0))]),
            Money::from_dollars(3),
            25.0,
        );
        assert_eq!(f.plateau_breaks, 0);
    }

    #[test]
    fn a_score_the_suite_could_not_give_is_refused_and_says_so() {
        for broken in [26.0, -1.0, f64::NAN] {
            let (score, why) = admit(Some(broken), None, 25.0);
            assert_eq!(score, None, "{broken}");
            assert!(
                why.unwrap().starts_with("refused: the eval gave"),
                "{broken}"
            );
        }
        assert_eq!(admit(Some(25.0), None, 25.0), (Some(25.0), None));
        assert_eq!(admit(Some(0.0), None, 25.0), (Some(0.0), None));
        let failed = Some("the eval ran past its limit".to_owned());
        assert_eq!(admit(None, failed.clone(), 25.0), (None, failed));
        // A refused round improves nothing.
        let f = figures(
            &rounds(&[(1.0, Some(10.0)), (2.0, admit(Some(40.0), None, 25.0).0)]),
            Money::from_dollars(3),
            25.0,
        );
        close(f.final_score, 10.0);
        close(f.area, 20.0);
    }

    #[test]
    fn runs_combine_as_the_median_with_the_range() {
        assert_eq!(
            spread(&[3.0, 1.0, 2.0]),
            Some(Spread {
                median: 2.0,
                low: 1.0,
                high: 3.0,
                runs: 3
            })
        );
        assert_eq!(spread(&[4.0, 1.0]).unwrap().median, 2.5);
        assert_eq!(spread(&[]), None);
    }
}
