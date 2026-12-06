//! The objective as the builder sees it, the same in the app and the terminal: the rounds section
//! of the Budget tab, the curve of the best score against spend scaled into a box, and the form
//! Settings sets the objective with.

use std::path::PathBuf;

use x100_core::fold::{CurvePoint, ProjectState};
use x100_core::money::Money;
use x100_core::objective::{Direction, Objective, RoundNo, RoundState, Score};

use crate::words;

/// What the Budget tab shows of the objective. A project without one has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rounds {
    pub direction: Direction,
    pub best: Option<Best>,
    /// The round under way or being scored, if one is.
    pub current: Option<Current>,
    pub curve: Vec<CurvePoint>,
    /// What the project has spent in all now, where the curve's last step ends.
    pub spent: Money,
    /// Every round, newest first.
    pub rows: Vec<Row>,
}

/// The best score so far, and the round and spend that first reached it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Best {
    pub score: Score,
    pub round: RoundNo,
    pub spent: Money,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Current {
    pub round: RoundNo,
    /// It has ended and waits for its score.
    pub scoring: bool,
    pub spent: Money,
    pub budget: Money,
    /// No new turn starts until it is scored, or, while it is open, because its budget is spent.
    pub stopped: bool,
}

/// One round in the table, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub round: RoundNo,
    /// How it ended, or that it is open, being scored, or was dropped.
    pub ended: String,
    /// Its score, or why it has none; empty until it is scored.
    pub score: String,
    pub best: String,
    /// What this round spent.
    pub spent: String,
    /// What the project had spent in all when it was scored.
    pub total: String,
    /// How long its eval took.
    pub took: String,
    /// The command's public lines.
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

    /// The best score's line: `Best 30, after $1.20 spent, in round 3`.
    pub fn best_line(&self) -> String {
        match self.best {
            Some(b) => format!("Best {}, {}", words::score(b.score), b.detail()),
            None => "No score yet".into(),
        }
    }

    /// The axes and the line of the curve in a box `width` by `height`, or `None` before any
    /// round has a score.
    pub fn plot(&self, width: f64, height: f64) -> Option<Plot> {
        plot(&self.curve, self.spent, width, height)
    }
}

impl Best {
    /// Where it was reached: `after $1.20 spent, in round 3`.
    pub fn detail(&self) -> String {
        format!(
            "after {} spent, in round {}",
            words::money(self.spent),
            self.round
        )
    }
}

impl Current {
    /// `Round 4: $0.40 of its $5.00`, or that it is being scored.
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

    /// Why no new turn starts, when none does.
    pub fn stopped_note(&self) -> Option<&'static str> {
        match (self.stopped, self.scoring) {
            (false, _) => None,
            (true, true) => Some("Stopped until it is scored"),
            (true, false) => Some("Stopped at its budget"),
        }
    }

    /// Its spend as a share of its budget, out of 100.
    pub fn percent(&self) -> u8 {
        if self.budget == Money::ZERO {
            return 100;
        }
        (u128::from(self.spent.micros()) * 100 / u128::from(self.budget.micros())).min(100) as u8
    }
}

/// An amount as plain dollars, exactly, for a field to hold: `5`, `2.5`, `0.000001`.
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

/// The curve in a box: x is money from nothing at the left to the most spent at the right, y is the
/// score from the lowest at the bottom to the highest at the top. Coordinates have their origin at
/// the box's top left and grow right and down, as both a window and a terminal draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Plot {
    /// The corners of the step line of the best score so far: level while money is spent, then up
    /// or down to the new best where a round scored one, and level again to what is spent now.
    pub steps: Vec<(f64, f64)>,
    /// Each round's own score, where it has one.
    pub marks: Vec<(RoundNo, f64, f64)>,
    /// The scores at the bottom and the top of the box.
    pub low: f64,
    pub high: f64,
    /// The spend at the right of the box.
    pub right: Money,
}

/// A score at the end of an axis, written as a score is.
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
    // A flat curve sits in the middle of the box rather than on its edge.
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

/// The objective as the builder types it in Settings, each field as text until it is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    pub command: String,
    /// Relative to the project's root; empty for the root.
    pub dir: String,
    pub direction: Direction,
    pub eval_limit: String,
    pub round_budget: String,
    /// Empty for no limit.
    pub round_time: String,
    /// Whether the eval's sandbox has the network.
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
    /// The objective in force, to change rather than retype.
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

    /// The objective the fields describe, or what is wrong with how one is written. Whether the
    /// objective can be used is the daemon's to say.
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

/// What the objective's command can rely on, and who sees what, said once for both interfaces.
pub const ABOUT: &str = "The command runs at the end of each round in a sandbox of its own, which \
    no agent can reach, on a clean copy of main, with a home of its own, the programs agents have, \
    and no network unless you turn it on. Turned on, it shares this machine's network: it can \
    reach the internet, which it needs to install dependencies, and anything listening on this \
    machine, such as other servers you run. It gets X100_HIDDEN, its hidden directory, read-only, \
    X100_CHECKOUT, the root of that copy, and X100_ROUND, the round's number. Its score is the last \
    line it prints. Agents see only the score and the lines it prints that start with \"summary: \".";

/// The hidden directory's line: where it is, or that it is made when the objective is set.
pub fn hidden_line(hidden: Option<&PathBuf>) -> String {
    match hidden {
        Some(h) => format!("Hidden directory: {}", h.display()),
        None => "Its hidden directory is made when the objective is set.".into(),
    }
}

/// The network setting's label, and what turning it on means, said once for both interfaces.
pub const NETWORK: &str = "Network for the eval";
/// Kept to one line: a Settings row does not wrap.
pub const NETWORK_DETAIL: &str =
    "Shares this machine's network: the internet, and servers running here";

/// Whether the eval's sandbox has the network, as the objective in force says.
pub(crate) fn network_line(on: bool) -> &'static str {
    if on {
        "the eval's sandbox has the machine's network"
    } else {
        "the eval's sandbox has no network"
    }
}

/// The eval's limit, the round's and the network, in a line.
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
