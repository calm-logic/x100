//! What one run of an arm leaves: its result, machine-readable, and its curve as CSV.

use std::path::Path;

use serde::{Deserialize, Serialize};
use x100_core::money::Money;

use crate::arm::{Arm, Given};
use crate::curve::{Figures, Scored};
use crate::task::Waits;

/// One run of one arm of one task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunResult {
    pub task: String,
    pub arm: Arm,
    pub run: u32,
    /// What it ran on, in words: the fake harness, or the harness and model.
    pub on: String,
    pub fake: bool,
    pub given: Given,
    pub max_score: f64,
    pub ending: Ending,
    /// Everything it spent, metered from the daemon's ledger, or for solo from the harness's
    /// reports of usage.
    pub spent: Money,
    pub rounds: Vec<RoundRow>,
    pub figures: Figures,
    /// Each change to the team, in order, with the round it was made in.
    pub team_changes: Vec<TeamChangeRow>,
    pub reflections: Vec<ReflectionRow>,
    /// Every message the operator sent and every decision it made for the builder.
    pub operator: Vec<OperatorAct>,
    /// What still waited for the builder when the run ended.
    pub waiting_at_end: Vec<String>,
    /// How the chief's model and effort were chosen (R5), for an x100 arm.
    pub chief: Option<String>,
    /// The usage windows the harnesses reported (R9), as the daemon held them at the end.
    pub windows: Vec<String>,
    /// Prompt cache and session continuity figures for the run (R17).
    #[serde(default)]
    pub cache: Option<CacheRow>,
    /// How long the run took on the wall clock. Not part of what two runs must agree on.
    pub seconds: f64,
}

/// Prompt cache efficiency and session continuity for one benchmark run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheRow {
    pub hit_rate: Option<u8>,
    pub cache_read: u64,
    pub all_input: u64,
    pub turns: u32,
    pub warm_turns: u32,
    pub cold_starts: u32,
    pub resumed_starts: u32,
}

/// How a run ended. Each is named in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    /// It spent its budget: no turn could start, none was running and no round waited for its
    /// score.
    Budget,
    /// Nothing ran and nothing happened for a while, with money left.
    Idle,
    /// Something waited for the builder that the operator's script has no answer for.
    Blocked { on: String },
    /// It ran past its wall-clock limit.
    WallClock,
    /// It could not go on: the daemon went away, the harness failed, the eval could not run.
    Failed { why: String },
}

impl Ending {
    pub fn words(&self) -> String {
        match self {
            Ending::Budget => "spent its budget".into(),
            Ending::Idle => "went idle with money left".into(),
            Ending::Blocked { on } => format!("blocked on the builder: {on}"),
            Ending::WallClock => "ran past its wall-clock limit".into(),
            Ending::Failed { why } => format!("failed: {why}"),
        }
    }
}

/// How a round ended. A round ended by its budget measures the budget more than the team, so the
/// report counts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundEnding {
    /// The chief reported the round's work.
    Reported,
    /// The solo agent ended its turn.
    TurnEnded,
    /// It spent its round's budget before its work was done.
    Budget,
    /// Its time ran out.
    Time,
    /// It was still open when the run ended, and was not scored.
    Open,
    Dropped,
}

impl RoundEnding {
    pub fn words(self) -> &'static str {
        match self {
            RoundEnding::Reported => "the chief reported its work",
            RoundEnding::TurnEnded => "the agent ended its turn",
            RoundEnding::Budget => "it spent its budget",
            RoundEnding::Time => "its time ran out",
            RoundEnding::Open => "open when the run ended",
            RoundEnding::Dropped => "dropped",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoundRow {
    pub round: u32,
    /// The exact project-main checkpoint scored by the runner, when this is a team round.
    /// Solo and synthetic records have no project checkpoint.
    #[serde(default)]
    pub checkpoint: Option<String>,
    pub ended: RoundEnding,
    /// Whether its eval ran and recorded a result, a score or a failure: only these are points
    /// of the curve.
    pub scored: bool,
    /// The run's spend when the round was scored.
    pub spent: Money,
    /// What the round itself spent.
    pub round_spent: Money,
    /// Its score, `None` when it has none: its eval failed, or it was not scored.
    pub score: Option<f64>,
    /// The best so far once it was scored.
    pub best: f64,
    /// What the eval said in public: the count and the names of the failures.
    pub summary: Vec<String>,
    /// Why the eval gave no score, if it did not.
    pub eval_failed: Option<String>,
    /// The team when the round opened, a line per lead.
    pub team: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamChangeRow {
    pub round: Option<u32>,
    /// Formed, the chief, the builder's approval, or a revert.
    pub by: String,
    pub steps: Vec<String>,
    pub why: String,
    /// The signals it cites, in words.
    pub signals: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflectionRow {
    pub round: Option<u32>,
    pub trigger: String,
    pub signals: usize,
    pub proposals: usize,
}

/// Something the operator did for the builder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorAct {
    /// The round open when it acted, if any.
    pub round: Option<u32>,
    /// What it answered; `None` for the operator's own first message.
    pub waits: Option<Waits>,
    /// What waited, or the message's first line.
    pub what: String,
    /// What it did: sent a message, approved, denied, left it.
    pub did: String,
    /// How long it had waited, on the daemon's clock, when the operator acted.
    pub waited_ms: u64,
}

impl RunResult {
    /// The scored rounds as the curve takes them.
    pub fn scored(&self) -> Vec<Scored> {
        self.rounds
            .iter()
            .filter(|r| r.scored)
            .map(|r| Scored {
                spent: r.spent,
                score: r.score,
            })
            .collect()
    }

    pub fn curve_csv(&self) -> String {
        let mut out = String::from("round,spent_dollars,round_spent_dollars,score,best,ended\n");
        for r in &self.rounds {
            out.push_str(&format!(
                "{},{},{},{},{},{}\n",
                r.round,
                dollars(r.spent),
                dollars(r.round_spent),
                r.score.map(|s| s.to_string()).unwrap_or_default(),
                r.best,
                r.ended.words()
            ));
        }
        out
    }

    /// Writes `result.json` and `curve.csv` into `dir`, the result last and whole, so a run
    /// directory with a result in it is a finished run.
    pub fn write(&self, dir: &Path) -> Result<(), String> {
        let write = |name: &str, text: &str| {
            let path = dir.join(name);
            let part = dir.join(format!("{name}.part"));
            std::fs::write(&part, text)
                .and_then(|()| std::fs::rename(&part, &path))
                .map_err(|e| format!("{} could not be written: {e}", path.display()))
        };
        write("curve.csv", &self.curve_csv())?;
        let json = serde_json::to_string_pretty(self).expect("serializable");
        write(RESULT, &json)
    }

    pub fn read(dir: &Path) -> Result<RunResult, String> {
        let path = dir.join(RESULT);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// The file a finished run leaves.
pub const RESULT: &str = "result.json";

pub fn dollars(m: Money) -> String {
    format!("{:.2}", m.micros() as f64 / 1_000_000.0)
}
