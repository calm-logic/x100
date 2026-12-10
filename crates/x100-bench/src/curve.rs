use serde::{Deserialize, Serialize};
use x100_core::money::Money;

pub(crate) const FLOOR: f64 = 0.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Scored {
    pub spent: Money,
    pub score: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub spent: Money,
    pub best: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Figures {
    pub area: f64,
    pub share: f64,
    pub final_score: f64,
    pub plateau_breaks: u32,
}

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

pub fn rounds_without_a_rise(bests: impl IntoIterator<Item = f64>) -> u32 {
    let mut before = FLOOR;
    let mut flat = 0;
    for best in bests {
        flat = if best > before { 0 } else { flat + 1 };
        before = best;
    }
    flat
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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spread {
    pub median: f64,
    pub low: f64,
    pub high: f64,
    pub runs: usize,
}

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
        let f = figures(&rounds(&[(1.0, Some(10.0))]), Money::from_dollars(4), 25.0);
        close(f.area, 30.0);
        close(f.final_score, 10.0);
    }

    #[test]
    fn a_round_scored_past_the_budget_counts_for_nothing() {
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
        let scores = [5.0, 5.0, 5.0, 9.0, 9.0, 12.0, 12.0, 12.0, 20.0];
        let points: Vec<(f64, Option<f64>)> = scores
            .iter()
            .enumerate()
            .map(|(i, s)| (i as f64 + 1.0, Some(*s)))
            .collect();
        let f = figures(&rounds(&points), Money::from_dollars(9), 25.0);
        assert_eq!(f.plateau_breaks, 2);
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
