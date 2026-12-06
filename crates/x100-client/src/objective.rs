use std::path::PathBuf;

use x100_core::fold::{CurvePoint, ProjectState};
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective, RoundNo, RoundState, Score};

use crate::words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rounds {
    pub direction: Direction,
    pub best: Option<Best>,
    pub current: Option<Current>,
    pub curve: Vec<CurvePoint>,
    pub spent: Money,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Best {
    pub score: Score,
    pub round: RoundNo,
    pub spent: Money,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Current {
    pub round: RoundNo,
    pub scoring: bool,
    pub spent: Money,
    pub budget: Money,
    pub stopped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub round: RoundNo,
    pub ended: String,
    pub score: String,
    pub best: String,
    pub spent: String,
    pub total: String,
    pub took: String,
    pub summary: Vec<String>,
}

impl Rounds {
    pub fn read(p: &ProjectState) -> Option<Rounds> {
        let objective = &p.objective()?.objective;
        let curve = p.curve();
        let best = curve.last().map(|last| {
            let first = curve.iter().find(|c| c.best == last.best).unwrap_or(last);
            Best {
                score: last.best,
                round: first.round,
                spent: first.spent,
            }
        });
        let current = p.latest_round().and_then(|r| {
            let scoring = match r.state {
                RoundState::Open => false,
                RoundState::Ended(_) => true,
                RoundState::Scored(..) | RoundState::Dropped => return None,
            };
            Some(Current {
                round: r.round.number,
                scoring,
                spent: r.spent,
                budget: r.round.budget,
                stopped: p.round_stops() == Some(r.round.number),
            })
        });
        let rows = p
            .rounds()
            .rev()
            .map(|r| {
                let scored = r.scored();
                let ended = match &r.state {
                    RoundState::Open => "Open".to_owned(),
                    RoundState::Ended(_) => "Being scored".to_owned(),
                    RoundState::Scored(why, _) => capital(words::round_end(why)),
                    RoundState::Dropped => "Dropped, the objective was cleared".to_owned(),
                };
                Row {
                    round: r.round.number,
                    ended,
                    score: scored.map_or_else(String::new, |s| words::eval(&s.outcome)),
                    best: scored
                        .and_then(|s| s.best)
                        .map_or_else(String::new, words::score),
                    spent: words::money(r.spent),
                    total: scored.map_or_else(String::new, |s| words::money(s.spent)),
                    took: scored.map_or_else(String::new, |s| words::duration(s.took)),
                    summary: scored.map(|s| s.summary.clone()).unwrap_or_default(),
                }
            })
            .collect();
        Some(Rounds {
            direction: objective.direction,
            best,
            current,
            curve,
            spent: p.budget().map_or(Money::ZERO, |b| b.project.spent),
            rows,
        })
    }

    pub fn best_line(&self) -> String {
        match self.best {
            Some(b) => format!("Best {}, {}", words::score(b.score), b.detail()),
            None => "No score yet".into(),
        }
    }

    pub fn plot(&self, width: f64, height: f64) -> Option<Plot> {
        plot(&self.curve, self.spent, width, height)
    }
}

impl Best {
    pub fn detail(&self) -> String {
        format!(
            "after {} spent, in round {}",
            words::money(self.spent),
            self.round
        )
    }
}

impl Current {
    pub fn line(&self) -> String {
        if self.scoring {
            format!("Round {} has ended and is being scored", self.round)
        } else {
            format!(
                "Round {}: {} of its {}",
                self.round,
                words::money(self.spent),
                words::money(self.budget)
            )
        }
    }

    pub fn stopped_note(&self) -> Option<&'static str> {
        match (self.stopped, self.scoring) {
            (false, _) => None,
            (true, true) => Some("Stopped until it is scored"),
            (true, false) => Some("Stopped at its budget"),
        }
    }

    pub fn percent(&self) -> u8 {
        if self.budget == Money::ZERO {
            return 100;
        }
        (u128::from(self.spent.micros()) * 100 / u128::from(self.budget.micros())).min(100) as u8
    }
}

fn dollars(m: Money) -> String {
    let (whole, micros) = (m.micros() / 1_000_000, m.micros() % 1_000_000);
    if micros == 0 {
        return whole.to_string();
    }
    format!("{whole}.{micros:06}")
        .trim_end_matches('0')
        .to_owned()
}

fn capital(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plot {
    pub steps: Vec<(f64, f64)>,
    pub marks: Vec<(RoundNo, f64, f64)>,
    pub low: f64,
    pub high: f64,
    pub right: Money,
}

pub fn axis(v: f64) -> String {
    Score::new(v).map_or_else(|| v.to_string(), words::score)
}

pub fn plot(curve: &[CurvePoint], spent: Money, width: f64, height: f64) -> Option<Plot> {
    let last = curve.last()?;
    let right = spent.max(last.spent);
    let values = curve
        .iter()
        .flat_map(|c| [Some(c.best), c.score])
        .flatten()
        .map(Score::get);
    let (mut low, mut high) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    });
    if high <= low {
        let pad = (high.abs() * 0.1).max(1.0);
        (low, high) = (low - pad, high + pad);
    }
    let x = |m: Money| {
        if right == Money::ZERO {
            0.0
        } else {
            m.micros() as f64 / right.micros() as f64 * width
        }
    };
    let y = |v: f64| (high - v) / (high - low) * height;
    let mut steps = Vec::with_capacity(curve.len() * 2 + 1);
    for (i, c) in curve.iter().enumerate() {
        let at = (x(c.spent), y(c.best.get()));
        if i > 0 {
            steps.push((at.0, steps.last().map_or(at.1, |p: &(f64, f64)| p.1)));
        }
        steps.push(at);
    }
    steps.push((x(right), y(last.best.get())));
    let marks = curve
        .iter()
        .filter_map(|c| Some((c.round, x(c.spent), y(c.score?.get()))))
        .collect();
    Some(Plot {
        steps,
        marks,
        low,
        high,
        right,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub command: String,
    pub dir: String,
    pub direction: Direction,
    pub eval_limit: String,
    pub round_budget: String,
    pub round_time: String,
    pub network: bool,
}

impl Default for Form {
    fn default() -> Form {
        Form {
            command: String::new(),
            dir: String::new(),
            direction: Direction::Higher,
            eval_limit: "10m".into(),
            round_budget: String::new(),
            round_time: String::new(),
            network: false,
        }
    }
}

impl Form {
    pub fn of(o: &Objective) -> Form {
        Form {
            command: o.command.clone(),
            dir: o.dir.display().to_string(),
            direction: o.direction,
            eval_limit: words::duration(o.eval_limit),
            round_budget: dollars(o.round_budget),
            round_time: o.round_time.map(words::duration).unwrap_or_default(),
            network: o.network,
        }
    }

    pub fn read(&self) -> Result<Objective, String> {
        let eval_limit = words::parse_duration(&self.eval_limit)
            .ok_or("Give the eval's time limit as a length of time, such as 10m or 90s.")?;
        let round_budget = words::parse_money(&self.round_budget)
            .ok_or("Give the round's budget in dollars, such as 5 or 2.50.")?;
        let round_time = match self.round_time.trim() {
            "" => None,
            t => Some(words::parse_duration(t).ok_or(
                "Give the round's time limit as a length of time, such as 2h, or leave it empty.",
            )?),
        };
        Ok(Objective {
            command: self.command.trim().to_owned(),
            dir: PathBuf::from(self.dir.trim()),
            direction: self.direction,
            eval_limit,
            round_budget,
            round_time,
            network: self.network,
        })
    }
}

pub const ABOUT: &str = "The command runs at the end of each round in a sandbox of its own, which \
    no agent can reach, on a clean copy of main, with a home of its own, the programs agents have, \
    and no network unless you turn it on. Turned on, it shares this machine's network: it can \
    reach the internet, which it needs to install dependencies, and anything listening on this \
    machine, such as other servers you run. It gets X100_HIDDEN, its hidden directory, read-only, \
    X100_CHECKOUT, the root of that copy, and X100_ROUND, the round's number. Its score is the last \
    line it prints. Agents see only the score and the lines it prints that start with \"summary: \".";

pub fn hidden_line(hidden: Option<&PathBuf>) -> String {
    match hidden {
        Some(h) => format!("Hidden directory: {}", h.display()),
        None => "Its hidden directory is made when the objective is set.".into(),
    }
}

pub const NETWORK: &str = "Network for the eval";
pub const NETWORK_DETAIL: &str =
    "Shares this machine's network: the internet, and servers running here";

pub(crate) fn network_line(on: bool) -> &'static str {
    if on {
        "the eval's sandbox has the machine's network"
    } else {
        "the eval's sandbox has no network"
    }
}

pub fn limits(o: &Objective) -> String {
    format!(
        "{}; the eval may take {}; a round may spend {}{}; {}",
        capital(words::direction(o.direction)),
        words::duration(o.eval_limit),
        words::money(o.round_budget),
        o.round_time
            .map_or_else(String::new, |t| format!(" and run {}", words::duration(t))),
        network_line(o.network)
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn point(round: u32, spent: u64, best: f64, score: Option<f64>) -> CurvePoint {
        CurvePoint {
            round: RoundNo(round),
            spent: Money::from_dollars(spent),
            best: Score::new(best).unwrap(),
            score: score.and_then(Score::new),
        }
    }

    #[test]
    fn the_curve_steps_through_each_best_and_runs_on_to_what_is_spent_now() {
        let curve = [
            point(1, 1, 10.0, Some(10.0)),
            point(2, 2, 20.0, Some(20.0)),
            point(3, 3, 20.0, Some(15.0)),
        ];
        let p = plot(&curve, Money::from_dollars(4), 100.0, 10.0).unwrap();
        assert_eq!((p.low, p.high), (10.0, 20.0));
        assert_eq!(
            p.steps,
            [
                (25.0, 10.0),
                (50.0, 10.0),
                (50.0, 0.0),
                (75.0, 0.0),
                (75.0, 0.0),
                (100.0, 0.0)
            ]
        );
        assert_eq!(
            p.marks,
            [
                (RoundNo(1), 25.0, 10.0),
                (RoundNo(2), 50.0, 0.0),
                (RoundNo(3), 75.0, 5.0)
            ]
        );
        assert!(plot(&[], Money::ZERO, 1.0, 1.0).is_none());
    }

    #[test]
    fn a_flat_curve_sits_inside_the_box() {
        let p = plot(&[point(1, 0, 5.0, None)], Money::ZERO, 1.0, 1.0).unwrap();
        assert_eq!(p.steps, [(0.0, 0.5), (0.0, 0.5)]);
        assert!(p.marks.is_empty());
    }

    #[test]
    fn a_form_reads_back_the_objective_it_was_filled_from() {
        let o = Objective {
            command: "cat score.txt".into(),
            dir: "web".into(),
            direction: Direction::Lower,
            eval_limit: Duration::from_secs(90),
            round_budget: Money::from_micros(2_500_000),
            round_time: Some(Duration::from_secs(7_200)),
            network: true,
        };
        assert_eq!(Form::of(&o).read(), Ok(o));
        assert!(
            !Form::default().network,
            "off unless the builder turns it on"
        );
        let bad = Form {
            round_budget: "lots".into(),
            ..Form::default()
        };
        assert!(bad.read().unwrap_err().contains("budget"));
    }
}
