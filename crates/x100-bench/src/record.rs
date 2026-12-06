use std::path::Path;

use serde::{Deserialize, Serialize};
use x100_core::money::Money;

use crate::arm::{Arm, Given};
use crate::curve::{Figures, Scored};
use crate::task::Waits;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunResult {
    pub task: String,
    pub arm: Arm,
    pub run: u32,
    pub on: String,
    pub fake: bool,
    pub given: Given,
    pub max_score: f64,
    pub ending: Ending,
    pub spent: Money,
    pub rounds: Vec<RoundRow>,
    pub figures: Figures,
    pub team_changes: Vec<TeamChangeRow>,
    pub reflections: Vec<ReflectionRow>,
    pub operator: Vec<OperatorAct>,
    pub waiting_at_end: Vec<String>,
    pub chief: Option<String>,
    pub windows: Vec<String>,
    #[serde(default)]
    pub cache: Option<CacheRow>,
    pub seconds: f64,
}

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ending {
    Budget,
    Idle,
    Blocked { on: String },
    WallClock,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoundEnding {
    Reported,
    TurnEnded,
    Budget,
    Time,
    Open,
    Dropped,
}

impl RoundEnding {
    pub fn words(self) -> &'static str {
        match self {
            RoundEnding::Reported => "the project lead reported its work",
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
    pub ended: RoundEnding,
    pub scored: bool,
    pub spent: Money,
    pub round_spent: Money,
    pub score: Option<f64>,
    pub best: f64,
    pub summary: Vec<String>,
    pub eval_failed: Option<String>,
    pub team: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamChangeRow {
    pub round: Option<u32>,
    pub by: String,
    pub steps: Vec<String>,
    pub why: String,
    pub signals: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReflectionRow {
    pub round: Option<u32>,
    pub trigger: String,
    pub signals: usize,
    pub proposals: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorAct {
    pub round: Option<u32>,
    pub waits: Option<Waits>,
    pub what: String,
    pub did: String,
    pub waited_ms: u64,
}

impl RunResult {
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

    pub(crate) fn curve_csv(&self) -> String {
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

pub(crate) const RESULT: &str = "result.json";

pub fn dollars(m: Money) -> String {
    format!("{:.2}", m.micros() as f64 / 1_000_000.0)
}
