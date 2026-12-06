use serde::{Deserialize, Serialize};

use crate::effort::Effort;
use crate::event::Seq;
use crate::harness::ModelName;
use crate::id::{AgentId, HarnessId, TaskId};
use crate::job::Interval;
use crate::objective::RoundNo;
use crate::skill::SkillName;
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    SentBack,
    Redone,
    Failed,
    Denied,
    Corrected,
    Steered,
    SteeringComment,
    NoEvidence,
    ScoreFell,
    ScoreStalled,
    OverEffort,
    HandedOff,
    AcceptedFirstTime,
    ScoreRose,
}

impl SignalKind {
    pub const ALL: [SignalKind; 14] = [
        SignalKind::SentBack,
        SignalKind::Redone,
        SignalKind::Failed,
        SignalKind::Denied,
        SignalKind::Corrected,
        SignalKind::Steered,
        SignalKind::SteeringComment,
        SignalKind::NoEvidence,
        SignalKind::ScoreFell,
        SignalKind::ScoreStalled,
        SignalKind::OverEffort,
        SignalKind::HandedOff,
        SignalKind::AcceptedFirstTime,
        SignalKind::ScoreRose,
    ];

    pub fn good(self) -> bool {
        matches!(self, SignalKind::AcceptedFirstTime | SignalKind::ScoreRose)
    }

    pub fn words(self) -> &'static str {
        match self {
            SignalKind::SentBack => "sent back",
            SignalKind::Redone => "redone after a failed merge",
            SignalKind::Failed => "failed",
            SignalKind::Denied => "denied by the builder",
            SignalKind::Corrected => "corrected by the builder",
            SignalKind::Steered => "steered by the builder",
            SignalKind::SteeringComment => "a steering comment from the builder",
            SignalKind::NoEvidence => "no evidence",
            SignalKind::ScoreFell => "score fell",
            SignalKind::ScoreStalled => "score stalled",
            SignalKind::OverEffort => "cost over its effort",
            SignalKind::HandedOff => "handed off after a crash",
            SignalKind::AcceptedFirstTime => "accepted first time",
            SignalKind::ScoreRose => "score rose",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strength {
    Weak,
    Medium,
    Strong,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ModelUse {
    pub harness: HarnessId,
    pub model: ModelName,
    pub effort: Effort,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signal {
    pub kind: SignalKind,
    pub strength: Strength,
    pub seq: Seq,
    pub at: Timestamp,
    pub task: Option<TaskId>,
    pub agent: Option<AgentId>,
    pub skills: Vec<SkillName>,
    pub model: Option<ModelUse>,
    pub round: Option<RoundNo>,
    pub words: String,
    pub stall: Option<Stall>,
}

impl Signal {
    pub fn fresh(&self) -> bool {
        !self.stall.is_some_and(|s| s.repeat)
    }
}

pub const STALL_ROUNDS: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Stall {
    pub rounds: u32,
    pub repeat: bool,
}

pub(crate) const SIGNAL_WORDS: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reflection {
    pub task: TaskId,
    pub trigger: Trigger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    Builder,
    RoundEnd { round: RoundNo },
    Stalled { round: RoundNo },
    Accepted { task: TaskId },
    Schedule,
}

impl Trigger {
    pub fn automatic(self) -> bool {
        self != Trigger::Builder
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct ReflectionSettings {
    pub at_round_end: bool,
    pub when_stalled: bool,
    pub after_accepted: bool,
    pub every: ReflectEvery,
    #[serde(default)]
    pub reshape_team: bool,
}

impl ReflectionSettings {
    pub const NEW_PROJECT: ReflectionSettings = ReflectionSettings {
        at_round_end: true,
        when_stalled: true,
        after_accepted: true,
        every: ReflectEvery::Off,
        reshape_team: false,
    };

    pub fn on(&self, trigger: AutoTrigger) -> bool {
        match trigger {
            AutoTrigger::RoundEnd => self.at_round_end,
            AutoTrigger::Stalled => self.when_stalled,
            AutoTrigger::Accepted => self.after_accepted,
        }
    }

    pub fn set(&mut self, trigger: AutoTrigger, on: bool) {
        match trigger {
            AutoTrigger::RoundEnd => self.at_round_end = on,
            AutoTrigger::Stalled => self.when_stalled = on,
            AutoTrigger::Accepted => self.after_accepted = on,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoTrigger {
    RoundEnd,
    Stalled,
    Accepted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReflectEvery {
    #[default]
    Off,
    SixHours,
    Daily,
}

impl ReflectEvery {
    pub const ALL: [ReflectEvery; 3] = [
        ReflectEvery::Off,
        ReflectEvery::SixHours,
        ReflectEvery::Daily,
    ];

    pub fn interval(self) -> Option<Interval> {
        let hours = match self {
            ReflectEvery::Off => return None,
            ReflectEvery::SixHours => 6,
            ReflectEvery::Daily => 24,
        };
        Interval::new(std::time::Duration::from_secs(hours * 3600)).ok()
    }
}
