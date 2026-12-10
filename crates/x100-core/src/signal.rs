use serde::{Deserialize, Serialize};

use crate::effort::Effort;
use crate::event::Seq;
use crate::harness::ModelName;
use crate::id::{AgentId, HarnessId, TaskId};
use crate::job::Interval;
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
    OverEffort,
    HandedOff,
    AcceptedFirstTime,
}

impl SignalKind {
    pub const ALL: [SignalKind; 11] = [
        SignalKind::SentBack,
        SignalKind::Redone,
        SignalKind::Failed,
        SignalKind::Denied,
        SignalKind::Corrected,
        SignalKind::Steered,
        SignalKind::SteeringComment,
        SignalKind::NoEvidence,
        SignalKind::OverEffort,
        SignalKind::HandedOff,
        SignalKind::AcceptedFirstTime,
    ];

    pub fn good(self) -> bool {
        self == SignalKind::AcceptedFirstTime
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
            SignalKind::OverEffort => "cost over its effort",
            SignalKind::HandedOff => "handed off after a crash",
            SignalKind::AcceptedFirstTime => "accepted first time",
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
    pub words: String,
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
    pub after_accepted: bool,
    pub every: ReflectEvery,
}

impl ReflectionSettings {
    pub const NEW_PROJECT: ReflectionSettings = ReflectionSettings {
        after_accepted: true,
        every: ReflectEvery::Off,
    };

    pub fn on(&self, trigger: AutoTrigger) -> bool {
        match trigger {
            AutoTrigger::Accepted => self.after_accepted,
        }
    }

    pub fn set(&mut self, trigger: AutoTrigger, on: bool) {
        match trigger {
            AutoTrigger::Accepted => self.after_accepted = on,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoTrigger {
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
