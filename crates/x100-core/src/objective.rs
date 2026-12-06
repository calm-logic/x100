//! A project's objective and the rounds it is scored in.
//!
//! The objective is a command the builder sets. The daemon runs it outside every sandbox, on a
//! clean copy of the project's main branch, at the end of each round, and reads one number from
//! what it prints. Work goes in rounds: each has a budget of its own inside the project's total,
//! and ends when the chief reports the builder's task, when its budget is spent, or when its time
//! is up. Its score is an event, and then the next round opens.
//!
//! A round is a small machine, [`next`]: Open, then Ended, then Scored; or Open, then Dropped when
//! the builder clears the objective. A round is scored at most once.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::git::CommitId;
use crate::id::TaskId;
use crate::machine::{MachineKind, Rejected};
use crate::money::Money;

/// What the builder sets: the command, where it runs, which way is better, and the rounds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Objective {
    /// Run by `/bin/sh -c`. It prints its score as the last line of its standard output.
    pub command: String,
    /// Where it runs, relative to the root of the checkout. Empty for the root.
    pub dir: PathBuf,
    pub direction: Direction,
    /// The longest one run of the command may take before it is stopped and the round recorded as
    /// timed out.
    pub eval_limit: Duration,
    /// What one round may spend, inside the project's total.
    pub round_budget: Money,
    /// How long a round may run before it ends, if it is not ended sooner.
    pub round_time: Option<Duration>,
    /// Whether the eval's sandbox has the machine's network. Off, it has none, as an objective set
    /// before this existed had none.
    #[serde(default)]
    pub network: bool,
}

/// The longest an eval may be given, so a typo cannot hold a round's end for days.
pub(crate) const MAX_EVAL: Duration = Duration::from_secs(6 * 3600);

impl Objective {
    /// Why the builder's objective cannot be used, in words for the builder. Checked where it
    /// comes in; the log holds only objectives that passed.
    pub fn check(&self) -> Result<(), String> {
        if self.command.trim().is_empty() {
            return Err("the objective needs a command".into());
        }
        if self.command.contains('\0') {
            return Err("the command cannot hold a NUL character".into());
        }
        if !relative_inside(&self.dir) {
            return Err(format!(
                "the directory {} must be inside the project: relative, without `..`",
                self.dir.display()
            ));
        }
        if self.eval_limit.is_zero() || self.eval_limit > MAX_EVAL {
            return Err("the eval's time limit must be between a second and six hours".into());
        }
        if self.round_budget == Money::ZERO {
            return Err("a round needs a budget above zero".into());
        }
        if self.round_time.is_some_and(|t| t.is_zero()) {
            return Err("a round's time limit, when set, must be above zero".into());
        }
        Ok(())
    }
}

fn relative_inside(dir: &Path) -> bool {
    dir.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Which way the score should go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Higher,
    Lower,
}

impl Direction {
    /// Whether `a` is better than `b`.
    pub fn better(self, a: Score, b: Score) -> bool {
        match self {
            Direction::Higher => a.get() > b.get(),
            Direction::Lower => a.get() < b.get(),
        }
    }

    /// The better of the two, `b` when `a` is not better.
    pub fn best(self, a: Option<Score>, b: Score) -> Score {
        match a {
            Some(a) if self.better(a, b) => a,
            _ => b,
        }
    }
}

/// One number the command printed. Always finite, so it can be compared, hashed and stored.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Score(f64);

impl Score {
    pub fn new(value: f64) -> Option<Score> {
        // -0.0 and 0.0 are one score.
        value.is_finite().then_some(Score(value + 0.0))
    }

    pub fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Score {
    type Error = String;

    fn try_from(value: f64) -> Result<Score, String> {
        Score::new(value).ok_or_else(|| format!("{value} is not a finite number"))
    }
}

impl From<Score> for f64 {
    fn from(s: Score) -> f64 {
        s.0
    }
}

impl PartialEq for Score {
    fn eq(&self, other: &Score) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

// A score is never NaN, so equality by bits is reflexive.
impl Eq for Score {}

impl std::hash::Hash for Score {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}

impl std::fmt::Display for Score {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A line of the command's standard output that agents may read starts with this. Nothing else
/// the command prints reaches them.
pub(crate) const SUMMARY_PREFIX: &str = "summary: ";
/// The most summary lines a run keeps.
pub const SUMMARY_LINES: usize = 20;
/// The most characters a summary line keeps.
pub const SUMMARY_CHARS: usize = 200;

/// What a run of the command printed, as the daemon reads it: the score is the last line of
/// standard output with anything on it, read as a number; the public summary is the lines that
/// start with [`SUMMARY_PREFIX`], at most [`SUMMARY_LINES`] of them, each cut to
/// [`SUMMARY_CHARS`] characters with control and format characters removed, so a line cannot
/// reorder or hide text in what an agent reads.
pub fn read_output(stdout: &str) -> (Option<Score>, Vec<String>) {
    let score = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .and_then(|l| l.parse::<f64>().ok())
        .and_then(Score::new);
    let summary = stdout
        .lines()
        .filter_map(|l| l.strip_prefix(SUMMARY_PREFIX))
        .map(|l| {
            l.chars()
                .filter(|c| !c.is_control() && !is_format(*c))
                .take(SUMMARY_CHARS)
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .filter(|l| !l.is_empty())
        .take(SUMMARY_LINES)
        .collect();
    (score, summary)
}

/// Unicode's format characters (general category Cf): invisible, and some reorder the text
/// around them, as U+202E does.
pub(crate) fn is_format(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// A round's number. The first is 1.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(transparent)]
pub struct RoundNo(pub u32);

impl RoundNo {
    pub fn next(self) -> RoundNo {
        RoundNo(self.0 + 1)
    }
}

impl std::fmt::Display for RoundNo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// A round as it opens: what never changes about it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Round {
    pub number: RoundNo,
    /// What it may spend, from the objective as it stood when the round opened.
    pub budget: Money,
    pub time: Option<Duration>,
}

/// Why a round ended.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundEnd {
    /// The chief reported the builder's task and its work was merged into main.
    Reported { task: TaskId },
    /// What the round spent reached its budget.
    Budget,
    /// Its time ran out.
    Time,
}

/// What came of running the command.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalOutcome {
    Score(Score),
    Failed(EvalFailure),
}

impl EvalOutcome {
    pub fn score(&self) -> Option<Score> {
        match self {
            EvalOutcome::Score(s) => Some(*s),
            EvalOutcome::Failed(_) => None,
        }
    }
}

/// Why a run gave no score. None of these change the best score.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalFailure {
    /// It ran, and the last line of its output was not a number. `exit` is its exit code, or
    /// `None` when a signal ended it.
    NoScore { exit: Option<i32> },
    /// It ran past the objective's time limit and was stopped with everything it started.
    TimedOut,
    /// It could not be run: the checkout could not be made, or the command could not start.
    CouldNotRun { why: String },
}

/// A round's score, as the daemon recorded it. With [`Scored::spent`] and [`Scored::best`] each
/// event is a point of the curve of the best score against money spent, so the log alone draws
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Scored {
    /// The commit of main that was scored. `None` when main could not be read.
    pub commit: Option<CommitId>,
    pub outcome: EvalOutcome,
    /// The best score of every round so far, this one included, in the direction the objective
    /// had when this one was scored.
    pub best: Option<Score>,
    /// What the project had spent in all when this was recorded.
    pub spent: Money,
    /// What this round spent.
    pub round_spent: Money,
    /// How long the run took.
    pub took: Duration,
    /// What the command marked for agents to read: see [`read_output`].
    pub summary: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundEvent {
    Ended(RoundEnd),
    Scored(Scored),
    /// The builder cleared the objective while the round was open. It is not scored.
    Dropped,
}

impl RoundEvent {
    pub fn name(&self) -> &'static str {
        match self {
            RoundEvent::Ended(_) => "Ended",
            RoundEvent::Scored(_) => "Scored",
            RoundEvent::Dropped => "Dropped",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundState {
    Open,
    /// Over, and waiting for its score. No turn starts meanwhile.
    Ended(RoundEnd),
    Scored(RoundEnd, Scored),
    Dropped,
}

impl RoundState {
    pub fn name(&self) -> &'static str {
        match self {
            RoundState::Open => "Open",
            RoundState::Ended(_) => "Ended",
            RoundState::Scored(..) => "Scored",
            RoundState::Dropped => "Dropped",
        }
    }

    /// Scored or dropped: nothing more happens to it.
    pub fn is_final(&self) -> bool {
        matches!(self, RoundState::Scored(..) | RoundState::Dropped)
    }
}

/// The round machine. Open → Ended → Scored, or Open → Dropped. Anything else is rejected, so a
/// round is ended once and scored once.
pub fn next(state: &RoundState, event: &RoundEvent) -> Result<RoundState, Rejected> {
    match (state, event) {
        (RoundState::Open, RoundEvent::Ended(why)) => Ok(RoundState::Ended(why.clone())),
        (RoundState::Open, RoundEvent::Dropped) => Ok(RoundState::Dropped),
        (RoundState::Ended(why), RoundEvent::Scored(s)) => {
            Ok(RoundState::Scored(why.clone(), s.clone()))
        }
        _ => Err(Rejected {
            machine: MachineKind::Round,
            state: state.name(),
            event: event.name(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scored() -> Scored {
        Scored {
            commit: None,
            outcome: EvalOutcome::Score(Score::new(1.0).unwrap()),
            best: Score::new(1.0),
            spent: Money::ZERO,
            round_spent: Money::ZERO,
            took: Duration::ZERO,
            summary: vec![],
        }
    }

    #[test]
    fn every_pair_of_state_and_event_is_decided_as_the_machine_says() {
        let states = [
            RoundState::Open,
            RoundState::Ended(RoundEnd::Budget),
            RoundState::Scored(RoundEnd::Time, scored()),
            RoundState::Dropped,
        ];
        let events = [
            RoundEvent::Ended(RoundEnd::Budget),
            RoundEvent::Scored(scored()),
            RoundEvent::Dropped,
        ];
        let mut allowed = Vec::new();
        for s in &states {
            for e in &events {
                if let Ok(after) = next(s, e) {
                    allowed.push((s.name(), e.name(), after.name()));
                }
            }
        }
        assert_eq!(
            allowed,
            [
                ("Open", "Ended", "Ended"),
                ("Open", "Dropped", "Dropped"),
                ("Ended", "Scored", "Scored"),
            ]
        );
    }

    #[test]
    fn the_score_is_the_last_line_and_only_marked_lines_are_public() {
        let out = "running 3 tests\nsecret expected output: 42\nsummary: failed: login\n\
                   summary:   failed: checkout  \n\n 17.5 \n\n";
        let (score, summary) = read_output(out);
        assert_eq!(score, Score::new(17.5));
        assert_eq!(summary, ["failed: login", "failed: checkout"]);
    }

    #[test]
    fn a_summary_is_bounded_in_lines_and_characters_and_loses_control_characters() {
        let long = "x".repeat(1000);
        let mut out = String::new();
        for i in 0..50 {
            out.push_str(&format!("summary: {i}\u{1b}[31m{long}\n"));
        }
        out.push_str("3\n");
        let (score, summary) = read_output(&out);
        assert_eq!(score, Score::new(3.0));
        assert_eq!(summary.len(), SUMMARY_LINES);
        assert!(summary.iter().all(|l| l.chars().count() <= SUMMARY_CHARS));
        assert!(summary.iter().all(|l| !l.contains('\u{1b}')));
        assert!(summary[0].starts_with("0[31m"));
    }

    #[test]
    fn a_summary_loses_format_characters_that_reorder_or_hide_text() {
        let (_, summary) =
            read_output("summary: pass\u{202e}deliaf\u{202c} x\u{200b}y\u{feff}\u{e0041}\n1\n");
        assert_eq!(summary, ["passdeliaf xy"]);
    }

    #[test]
    fn no_number_on_the_last_line_is_no_score() {
        assert_eq!(read_output("12\npassed\n").0, None);
        assert_eq!(read_output("").0, None);
        assert_eq!(read_output("NaN\n").0, None);
        assert_eq!(read_output("inf\n").0, None);
    }

    #[test]
    fn a_score_is_finite_and_negative_zero_is_zero() {
        assert!(Score::new(f64::NAN).is_none());
        assert_eq!(Score::new(-0.0), Score::new(0.0));
        assert!(serde_json::from_str::<Score>("1e999").is_err());
        let s: Score = serde_json::from_str("2.5").unwrap();
        assert_eq!(serde_json::to_string(&s).unwrap(), "2.5");
    }

    #[test]
    fn the_better_score_depends_on_the_direction() {
        let (a, b) = (Score::new(1.0).unwrap(), Score::new(2.0).unwrap());
        assert!(Direction::Higher.better(b, a));
        assert!(Direction::Lower.better(a, b));
        assert_eq!(Direction::Lower.best(Some(a), b), a);
        assert_eq!(Direction::Higher.best(Some(a), b), b);
        assert_eq!(Direction::Higher.best(None, a), a);
    }

    fn objective() -> Objective {
        Objective {
            command: "cat score".into(),
            dir: PathBuf::new(),
            direction: Direction::Higher,
            eval_limit: Duration::from_secs(60),
            round_budget: Money::from_dollars(1),
            round_time: None,
            network: false,
        }
    }

    #[test]
    fn an_objective_is_checked_where_it_comes_in() {
        assert_eq!(objective().check(), Ok(()));
        for (bad, what) in [
            (
                Objective {
                    command: "  ".into(),
                    ..objective()
                },
                "command",
            ),
            (
                Objective {
                    dir: "../up".into(),
                    ..objective()
                },
                "inside the project",
            ),
            (
                Objective {
                    dir: "/abs".into(),
                    ..objective()
                },
                "inside the project",
            ),
            (
                Objective {
                    eval_limit: Duration::ZERO,
                    ..objective()
                },
                "time limit",
            ),
            (
                Objective {
                    round_budget: Money::ZERO,
                    ..objective()
                },
                "budget",
            ),
        ] {
            let why = bad.check().unwrap_err();
            assert!(why.contains(what), "{why}");
        }
        assert_eq!(
            Objective {
                dir: "web/tests".into(),
                ..objective()
            }
            .check(),
            Ok(())
        );
    }
}
