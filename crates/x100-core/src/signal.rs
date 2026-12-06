//! Outcome signals and reflection: what went well and badly in a project's work, named, and when
//! the chief reflects on it.
//!
//! A signal is never stored. The fold makes each one from events the log already holds, so a log
//! written before signals existed has them too. Each names the event that made it, which is how
//! reflection's proposals cite it. What a reflection was started for is stored, as
//! [`Reflection`], since nothing else in the log says it.

use serde::{Deserialize, Serialize};

use crate::effort::Effort;
use crate::event::Seq;
use crate::harness::ModelName;
use crate::id::{AgentId, HarnessId, TaskId};
use crate::job::Interval;
use crate::objective::RoundNo;
use crate::skill::SkillName;
use crate::time::Timestamp;

/// The closed list of signals. Each says what made it in its comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    /// A delegator sent a report back: `review` with a verdict other than accept.
    SentBack,
    /// Accepted work came back to its assignee because merging it failed.
    Redone,
    /// A task was reported failed, by its assignee or by the daemon for it.
    Failed,
    /// The builder denied an action that was held for them.
    Denied,
    /// The builder's first message after the chief reported the builder's task, unless it answers
    /// a question of the chief's.
    Corrected,
    /// The builder's message while the chief works on the builder's task, unless it answers a
    /// question of the chief's.
    Steered,
    /// The builder's comment on a task, or on a file an agent made or a task holds, unless it
    /// answers another comment in its thread.
    SteeringComment,
    /// A completed report on work that changed pages, with a reason in place of a recording.
    NoEvidence,
    /// A round scored worse than the round before it.
    ScoreFell,
    /// The best score did not improve over the last two scored rounds. Made at every such round,
    /// with how long the plateau has lasted.
    ScoreStalled,
    /// A task cost more than twice the median of earlier tasks done at the same effort by agents
    /// in the same position, once there are three of them.
    OverEffort,
    /// A new driver took an agent's work over because its driver failed.
    HandedOff,
    /// A delegator accepted a report that was never sent back and never failed to merge.
    AcceptedFirstTime,
    /// A round improved the best score.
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

    /// Something went well, rather than badly.
    pub fn good(self) -> bool {
        matches!(self, SignalKind::AcceptedFirstTime | SignalKind::ScoreRose)
    }

    /// Its name in words, for the builder and for the chief.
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

/// How much a signal says about the work. Ordered weakest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strength {
    Weak,
    Medium,
    Strong,
}

/// The model and effort a driver ran at.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ModelUse {
    pub harness: HarnessId,
    pub model: ModelName,
    pub effort: Effort,
}

/// One signal, as the fold made it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signal {
    pub kind: SignalKind,
    pub strength: Strength,
    /// The event that made it, by which reflection cites it.
    pub seq: Seq,
    pub at: Timestamp,
    /// The task it is about.
    pub task: Option<TaskId>,
    /// The agent whose work it is about: a task's assignee, the agent whose action was denied,
    /// the chief for the builder's words, the agent a driver was taken over for.
    pub agent: Option<AgentId>,
    /// The skills that agent had loaded by then.
    pub skills: Vec<SkillName>,
    /// The model and effort of that agent's latest driver doing its work then. For a handoff,
    /// the driver that failed.
    pub model: Option<ModelUse>,
    pub round: Option<RoundNo>,
    /// What it says, in a line of at most [`SIGNAL_WORDS`] characters: the note it was sent back
    /// with, why it failed, the builder's words, the scores.
    pub words: String,
    /// For a stalled score, how long the best has been flat and whether a reflection was told.
    pub stall: Option<Stall>,
}

impl Signal {
    /// It is a reason for the chief to reflect by itself: anything but a stall a reflection was
    /// told of too recently for what it changed to show.
    pub fn fresh(&self) -> bool {
        !self.stall.is_some_and(|s| s.repeat)
    }
}

/// How many scored rounds a stall needs, counted from the best score's last rise and again from
/// the last reflection told of the stall.
pub const STALL_ROUNDS: u32 = 2;

/// A stalled score, as long as it has really lasted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Stall {
    /// The scored rounds in a row, this one included, that have not improved the best score.
    pub rounds: u32,
    /// A reflection was told of this plateau fewer than [`STALL_ROUNDS`] scored rounds ago. The
    /// score is still flat, so the signal is made, but it starts no reflection by itself.
    pub repeat: bool,
}

/// The most characters a signal keeps of the words it cites.
pub(crate) const SIGNAL_WORDS: usize = 240;

/// A reflection the chief was given, and why. Its task is delegated by the builder, or by the
/// builder's settings for one that started by itself. It is not the builder's task: it never
/// stops a round's task from opening, no work goes under it, its report merges nothing, ends no
/// round and answers nothing the builder said, and it runs beside whatever else the chief holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reflection {
    pub task: TaskId,
    pub trigger: Trigger,
}

/// Why a reflection started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    /// The builder pressed Reflect now.
    Builder,
    /// A round of the objective was scored.
    RoundEnd { round: RoundNo },
    /// A round was scored and the best score has not improved over two scored rounds, or over two
    /// more since a reflection was last told of it.
    Stalled { round: RoundNo },
    /// The chief's report on the builder's task was accepted and merged into main.
    Accepted { task: TaskId },
    /// The builder's schedule fired.
    Schedule,
}

impl Trigger {
    /// It started by itself, not because the builder pressed a button.
    pub fn automatic(self) -> bool {
        self != Trigger::Builder
    }
}

/// When the chief reflects by itself. Each trigger is the builder's to turn off. A log written
/// before triggers existed reads as all of them off, which is what it meant then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct ReflectionSettings {
    /// When a round of the objective is scored.
    pub at_round_end: bool,
    /// When a round is scored and the best score has not improved over two scored rounds.
    pub when_stalled: bool,
    /// When the chief's report on the builder's task is accepted, outside an objective's rounds.
    pub after_accepted: bool,
    pub every: ReflectEvery,
    /// The chief applies the team changes its reflections call for, without the builder's
    /// approval. Only the builder sets it. Off for a new project, and for one stored before it
    /// existed, which is what that meant then.
    #[serde(default)]
    pub reshape_team: bool,
}

impl ReflectionSettings {
    /// A new project's: every trigger on that follows the work, and no schedule, since the work's
    /// own moments already cover a project that is being worked on.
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

/// The triggers that follow the work, which the builder turns on and off one by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoTrigger {
    RoundEnd,
    Stalled,
    Accepted,
}

/// The builder's schedule for reflection.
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
