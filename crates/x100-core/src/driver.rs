//! Drivers: one harness running one model at one effort level on one machine, for one agent.
//!
//! A driver's agent is fixed in [`Driver`] when it starts and no [`DriverEvent`] names an agent, so
//! a driver acts for one agent for its whole life by construction.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::capacity::{Account, ByteCount};
use crate::effort::Effort;
use crate::harness::{Blocked, HarnessModel, Login, ModelName, ProviderFailure};
use crate::id::{ActionId, AgentId, DriverId, HarnessId, InboxItemId, MachineId, TaskId, TrialId};
use crate::ledger::BudgetReached;
use crate::machine::{MachineKind, Rejected};
use crate::money::Percent;
use crate::objective::RoundNo;
use crate::time::Timestamp;
use crate::trial::Arm;

/// After this many driver failures in a row, with no turn completed between them, the agent is
/// held: no driver is started for it until something new reaches it or a backoff passes. Its task
/// stays with it, since a driver failing says nothing about the work.
pub const FAILURES_BEFORE_HOLDING: u32 = 3;

/// A driver as it starts: everything about it that never changes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Driver {
    pub id: DriverId,
    pub agent: AgentId,
    pub harness: HarnessId,
    pub model: ModelName,
    pub effort: Effort,
    pub machine: MachineId,
    pub purpose: Purpose,
    /// How an interface shows this driver. Fixed at start, since it follows from how the harness is run.
    pub view: View,
    pub why: StartReason,
    /// What chose its model and effort, which the Log says.
    #[serde(default, skip_serializing_if = "Chosen::is_router")]
    pub chosen: Chosen,
    /// The task this driver was started for: the one its items concern, for a lead or a worker.
    /// `None` for the chief, and for a driver given only items on no task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
}

/// The task a work driver of an agent acts for: the one rule behind the orchestrator's driver
/// slots and the fold's refusal of a second driver for a task. A driver started for a task
/// (`Driver::task`) acts for that task and no other, whatever its agent took up last. Every driver
/// of a lead or worker that is given a task's items is started for that task. One started for no
/// task acts for its agent's `current` task when that agent runs one driver at a time, as the
/// chief does, and for none when it runs several.
pub fn acts_for(
    max_concurrency: u32,
    started_for: Option<TaskId>,
    current: Option<TaskId>,
) -> Option<TaskId> {
    match started_for {
        Some(task) => Some(task),
        None if max_concurrency <= 1 => current,
        None => None,
    }
}

/// What chose a driver's model and effort.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Chosen {
    /// The router, as the cheapest compatible driver.
    #[default]
    Router,
    /// The builder's pick in the chat, which the chief runs on.
    Pick,
    /// The model of the builder's pick in the chat, which every other agent runs on while
    /// subagents are fixed to it.
    Fixed,
    /// An entry of the task's list of models, counted from 0.
    List { entry: u32 },
    /// The router, since no entry of the task's list could run it.
    PastList,
    /// The router used the assignment's preferred tier order.
    Delegated {
        target: crate::harness::Tier,
        actual: crate::harness::Tier,
        past_list: bool,
    },
}

impl Chosen {
    pub fn is_router(&self) -> bool {
        *self == Chosen::Router
    }
}

/// What the builder opens to watch a driver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// The harness's own program runs in a terminal of its own, recorded as a terminal log.
    Terminal,
    /// No terminal exists; the transcript rendered as text is all there is to show.
    Headless,
}

/// A lab driver runs one arm of a trial in a throwaway sandbox. It does not act for its agent: its
/// calls never reach the project, so "one driver acts for an agent" counts work drivers only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Work,
    Lab { trial: TrialId, arm: Arm, run: u8 },
}

/// Why a driver is starting. Every start rebuilds context from the start pack; this says what the
/// pack is for.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartReason {
    NewTask {
        task: TaskId,
    },
    /// Anything else in the inbox: a message, a report, a decision, a job firing, a wait ending.
    Wake,
    Handoff(Handoff),
    /// Resumes an earlier driver's provider session before its prompt cache expires, keeping the
    /// prior conversation and KV cache without holding an idle process.
    Resumed {
        from: DriverId,
    },
}

/// The new driver's record of the one it replaced. This is the handoff event.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Handoff {
    pub replaces: DriverId,
    pub cause: HandoffCause,
    pub in_flight: InFlight,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffCause {
    /// The old driver cannot help.
    Takeover(TakeoverCause),
    /// The old driver is healthy but should not go on. It had a last turn to bring the progress
    /// note up to date.
    Planned(PlannedReason),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TakeoverCause {
    Failed(Failure),
    Stopped(StopReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlannedReason {
    /// Its context was past the daemon's `retire_at_context` mid-task, and compacting could not
    /// bring it under. The new driver takes over with no last turn on the old one.
    ContextFull,
    /// Its task's effort changed and it no longer fits.
    EffortChanged,
    /// The builder disallowed its harness or model.
    Disallowed,
    /// The agent's effort range was narrowed below it.
    RangeNarrowed,
    /// The builder picked another model in the chat for the chief.
    Picked,
}

/// What the old driver was doing when it stopped, so the new one neither repeats nor loses it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InFlight {
    Nothing,
    /// A daemon tool call, which the daemon finishes. Its result is in the start pack.
    ToolCall {
        action: ActionId,
    },
    /// A command in the sandbox, whose outcome is unknown.
    Command {
        command: String,
    },
}

/// Why a driver failed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    ProcessExited {
        code: Option<i32>,
    },
    StreamBroke,
    /// An error it reported and cannot retry. `provider` is set when it looks like the provider's
    /// fault, which makes the harness and model cool off.
    Error {
        detail: String,
        provider: Option<ProviderFailure>,
    },
    Stalled {
        silent_for: Duration,
    },
    /// The last turn of a planned handoff failed or ran out of time, so the handoff became a
    /// takeover.
    LastTurnFailed,
    /// The daemon restarted while it was mid-turn. Drivers do not outlive the daemon.
    DaemonRestarted,
    /// It could not start for a reason only the builder can fix: no login to run on, or its
    /// program gone. A refused key is an `Error` from the provider, and blocks the same way.
    Unusable {
        why: Blocked,
        detail: String,
    },
    /// The model refused the turn's prompt as longer than its context window ("Prompt is too
    /// long"). Neither the provider nor the login is at fault, so nothing is held or cooled off.
    /// The same model is not given the same prompt again: the next driver prefers a model with a
    /// larger window, and its start pack and turn input are smaller.
    PromptTooLong {
        detail: String,
    },
}

impl Failure {
    /// Whether this failure is held against the driver's harness and model when choosing the next
    /// driver for the same task.
    pub fn counts_against_harness(&self) -> bool {
        !matches!(self, Failure::DaemonRestarted)
    }

    /// Whether it failed for a reason only the builder can fix, which keeps its harness out of
    /// every project until then. Nothing about the work failed, so it does not count toward
    /// giving the work up.
    pub fn blocks(&self) -> Option<Blocked> {
        match self {
            Failure::Error {
                provider: Some(ProviderFailure::KeyRefused),
                ..
            } => Some(Blocked::KeyRefused),
            Failure::Unusable { why, .. } => Some(*why),
            _ => None,
        }
    }

    /// Whether the model refused the prompt as longer than its context window.
    pub fn is_prompt_too_long(&self) -> bool {
        matches!(self, Failure::PromptTooLong { .. })
    }

    /// Whether the turn stopped on a subscription's usage window: the login is spent, and
    /// nothing about the work or the driver failed.
    pub fn is_usage_limit(&self) -> bool {
        matches!(
            self,
            Failure::Error {
                provider: Some(ProviderFailure::UsageLimit { .. }),
                ..
            }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetireReason {
    /// Its context was past the daemon's `retire_at_context` when its agent's next turn was
    /// decided, and compacting could not bring it under.
    ContextFull,
    TooManyTasks,
    WarmTooLong,
    /// It has been alive longer than the daemon's setting allows.
    TooOld,
    /// Its task was accepted and its harness cannot compact.
    CannotCompact,
    AgentRetired,
    /// It is healthy, but between turns it no longer fits its agent's work. Retired, not handed
    /// off: between turns there is nothing left for a last turn to write.
    Unfit(Unfit),
    /// It worked in a scratch directory because the project had no code yet. The project is set
    /// up now, and a driver cannot move into the code directory, so a new one starts there.
    ProjectSetUp,
    /// What the project's sandboxes show changed since its sandbox was made: the builder granted
    /// or took back a path, or changed the sandbox setup. A sandbox's mounts are fixed when it
    /// is made, so the agent's next turn is on a new driver in a new sandbox.
    SandboxChanged,
    /// An idle warm driver gave up its process or login slot so another agent could start. Its
    /// provider session may still be resumed if it wakes before its prompt cache expires.
    SlotNeeded,
    /// Its own agent took up another of its tasks while it sat warm, and the agent's driver on
    /// that task needed the room it held. A driver works in its task's worktree and sandbox, so
    /// it cannot move; what becomes of its conversation is said here.
    NextTask(NextTask),
}

/// What became of the conversation of a driver whose agent moved on to another of its tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NextTask {
    /// It goes on there: the agent's driver on that task resumes its provider session.
    Carried,
    /// The task's delegator asked for it to start fresh.
    Fresh,
    /// It cannot go on there: its harness resumes no session, it reported none, or its prompt
    /// cache has expired.
    NoSession,
    /// The agent works on several tasks at once, each in a conversation of its own: its session
    /// may still be resumed on its own task before its prompt cache expires.
    Kept,
}

/// Why a warm driver no longer fits its agent's work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unfit {
    /// The builder disallowed its harness or model.
    Disallowed,
    /// Its harness and model are cooling off after a provider failure.
    CoolingOff,
    /// Its harness failed for a reason only the builder can fix.
    HarnessBlocked,
    /// The account it runs on is past where its agent's work may use one of its usage windows:
    /// spent, for work in flight.
    Allowance,
    /// The agent's effort range was narrowed and no longer holds it.
    RangeNarrowed,
    /// Its agent's task needs more effort than it runs at.
    EffortChanged,
    /// Its agent's task is to run on a list of models it is not on.
    OffTheList,
    /// A higher-priority model fits the task's list or preferred tier.
    PreferredModel,
    /// The builder picked another model in the chat.
    NotPicked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    ReplacedByBuilder,
    /// It was warm when the daemon restarted.
    DaemonRestarted,
    LabRunEnded,
    /// The builder stopped its work: a task above it, its agent, or everything.
    StoppedByBuilder,
    /// The builder took back a path its sandbox showed while it was in a turn. Its agent goes on
    /// in a new sandbox that does not show it.
    AccessTakenBack,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Retired(RetireReason),
    HandedOff(PlannedReason),
    Stopped(StopReason),
}

/// How full a driver's context is, as its harness reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ContextFill {
    pub used: u64,
    pub window: u64,
}

impl ContextFill {
    /// Whether it is past `share` of the window.
    pub fn past(self, share: Percent) -> bool {
        u128::from(self.used) * 100 > u128::from(self.window) * u128::from(share.value())
    }
}

/// A warm driver whose context was past the daemon's `retire_at_context` share when its agent's
/// next turn was decided, and how it is brought back under before that turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OverShare {
    pub fill: ContextFill,
    pub share: Percent,
    pub then: BringUnder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BringUnder {
    /// Its harness compacts it.
    Compact,
    /// Its harness cannot compact, so a new driver takes the turn.
    CannotCompact,
    /// It compacted and is still past the share, so a new driver takes the turn.
    StillOver,
}

/// Why no compatible driver could be found for an agent.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Incompatible {
    NoEffortInRange,
    NothingAllowed,
    /// The model the builder's chat pick runs the agent on is offered by no harness allowed in
    /// the project, so the turn waits rather than run on another model.
    PickNotOffered(crate::harness::ModelName),
    /// Its harness failed for a reason only the builder can fix.
    HarnessBlocked(HarnessId),
    CoolingOff(HarnessModel),
    MachineFull {
        machine: MachineId,
    },
    /// The login its terminal drivers run on has as many live as the daemon allows.
    LoginFull {
        login: Login,
    },
    /// A worker's new driver would take one of the slots the login keeps for the chief and the
    /// leads that have no live driver, of every project that may run on it.
    LoginKeptForManagers {
        login: Login,
    },
    Budget(BudgetReached),
    /// One of the account's usage windows is at or past the share at which this kind of work
    /// stops starting: `stops_at` is that share, 100 for work already in flight.
    Allowance {
        account: Account,
        window: String,
        used: Percent,
        stops_at: Percent,
        resets_at: Option<Timestamp>,
    },
    /// The machine has less free memory than the daemon's floor.
    MemoryLow {
        free: ByteCount,
        floor: ByteCount,
    },
    /// The disk that holds the daemon's data or the projects' code has less free space than the
    /// daemon's floor.
    DiskLow {
        free: ByteCount,
        floor: ByteCount,
    },
    /// The disk has less free space than the daemon's floor plus the project's build room for
    /// each of `builds`: this driver and the project's live ones, which may each be building
    /// (R12).
    BuildRoom {
        free: ByteCount,
        needed: ByteCount,
        builds: u32,
    },
    /// The objective's round is over and waits for its score, or has spent its budget: no turn
    /// starts until the next round opens.
    RoundOver(RoundNo),
}

impl Incompatible {
    /// Whether the reason is shared capacity running short, which the daemon waits out by itself
    /// and nobody can change by deciding something: a usage window, the machine's room, a login's
    /// or a machine's cap, a cool-off. [`DriverWait::of`] says what a whole wait comes to.
    pub fn is_capacity(&self) -> bool {
        matches!(
            self,
            Incompatible::Allowance { .. }
                | Incompatible::MemoryLow { .. }
                | Incompatible::DiskLow { .. }
                | Incompatible::BuildRoom { .. }
                | Incompatible::MachineFull { .. }
                | Incompatible::LoginFull { .. }
                | Incompatible::LoginKeptForManagers { .. }
                | Incompatible::CoolingOff(_)
        )
    }

    /// When this reason is known to clear by itself: the reset of a usage window.
    fn clears_at(&self) -> Option<Timestamp> {
        match self {
            Incompatible::Allowance { resets_at, .. } => *resets_at,
            _ => None,
        }
    }
}

/// What a wait for a driver waits on, from all of its reasons: whether it clears by itself, and
/// when, or who must decide something. The orchestrator (who is told, and the wait's deadline),
/// the Budget tab's queue and the list of what needs the builder all ask this one question, so
/// they cannot disagree.
///
/// Reasons are given per candidate driver, each its first failed rule. A budget and the round's
/// end hold every driver alike, so with either among them nothing starts until it clears. Any
/// other reason that clears by itself has a candidate behind it that starts once it does, however
/// many others are disallowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverWait {
    /// A budget stops every driver until it is raised. The budget is an item of the list itself.
    Budget,
    /// Capacity: a usage window, the machine's room, a login's or a machine's cap, a cool-off.
    /// It clears by itself, at the earliest window reset among the reasons if one is known.
    Queued { expected: Option<Timestamp> },
    /// The objective's round is over: the daemon scores it and opens the next.
    RoundEnd,
    /// Some driver it may run on is on a harness only the builder can make usable again, and
    /// nothing else would clear by itself. Each such harness is an item of the list itself.
    Harness,
    /// Nothing it may run on is allowed, or nothing runs in its effort range: only a setting
    /// clears it.
    Setting,
}

impl DriverWait {
    pub fn of(why: &[Incompatible]) -> DriverWait {
        if why.iter().any(|w| matches!(w, Incompatible::Budget(_))) {
            DriverWait::Budget
        } else if why.iter().any(Incompatible::is_capacity) {
            DriverWait::Queued {
                expected: why.iter().filter_map(Incompatible::clears_at).min(),
            }
        } else if why.iter().any(|w| matches!(w, Incompatible::RoundOver(_))) {
            DriverWait::RoundEnd
        } else if why
            .iter()
            .any(|w| matches!(w, Incompatible::HarnessBlocked(_)))
        {
            DriverWait::Harness
        } else {
            DriverWait::Setting
        }
    }

    /// Whether it clears with nobody deciding anything.
    pub fn clears_by_itself(self) -> bool {
        matches!(self, DriverWait::Queued { .. } | DriverWait::RoundEnd)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverState {
    Starting,
    /// In a turn.
    Running,
    /// Between turns. Still holds a process, and spends nothing.
    Warm,
    Compacting,
    /// Running its last turn before a planned handoff.
    HandingOff(PlannedReason),
    Ended(EndReason),
    Failed(Failure),
}

impl DriverState {
    pub const INITIAL: DriverState = DriverState::Starting;

    /// Live is any state that is not final. A machine's cap counts live drivers.
    pub fn is_live(&self) -> bool {
        !matches!(self, DriverState::Ended(_) | DriverState::Failed(_))
    }

    pub fn name(&self) -> &'static str {
        match self {
            DriverState::Starting => "Starting",
            DriverState::Running => "Running",
            DriverState::Warm => "Warm",
            DriverState::Compacting => "Compacting",
            DriverState::HandingOff(_) => "HandingOff",
            DriverState::Ended(_) => "Ended",
            DriverState::Failed(_) => "Failed",
        }
    }
}

/// How items reached a turn that was already running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// As the answer to a `wait` held open in the turn.
    Wait,
    /// As a steer, after another tool call's result.
    Steer,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverEvent {
    /// A turn begins with these inbox items. They are handled only if this turn ends.
    TurnStarted {
        given: Vec<InboxItemId>,
    },
    TurnEnded,
    /// Inbox items given to the running turn, as the answer to its `wait` or alongside another
    /// tool call's result. Like `TurnStarted`'s, they are handled only if the turn ends. Each
    /// item's kind is in its `Delivered`, as for a turn's first items, so a count of turns started
    /// and one of items handled inside a turn read the same events.
    ItemsGiven {
        given: Vec<InboxItemId>,
        via: Via,
    },
    /// The turn was stopped on request before it ended: what it was given waits for the next.
    TurnInterrupted,
    ContextReported(ContextFill),
    /// Its context was past the daemon's share of the window when its agent's next turn was
    /// decided: it compacts, or a new driver takes the turn.
    OverShare(OverShare),
    CompactionStarted,
    Compacted,
    /// A planned handoff begins, and with it the driver's last turn.
    HandoffStarted(PlannedReason),
    Retired(RetireReason),
    Stopped(StopReason),
    Failed(Failure),
}

impl DriverEvent {
    pub fn name(&self) -> &'static str {
        match self {
            DriverEvent::TurnStarted { .. } => "TurnStarted",
            DriverEvent::TurnEnded => "TurnEnded",
            DriverEvent::ItemsGiven { .. } => "ItemsGiven",
            DriverEvent::TurnInterrupted => "TurnInterrupted",
            DriverEvent::ContextReported(_) => "ContextReported",
            DriverEvent::OverShare(_) => "OverShare",
            DriverEvent::CompactionStarted => "CompactionStarted",
            DriverEvent::Compacted => "Compacted",
            DriverEvent::HandoffStarted(_) => "HandoffStarted",
            DriverEvent::Retired(_) => "Retired",
            DriverEvent::Stopped(_) => "Stopped",
            DriverEvent::Failed(_) => "Failed",
        }
    }
}

/// The driver machine. Starting → Running → Warm → Running again, or Warm → Compacting → Warm. Warm
/// → Handing off → Ended for a planned handoff. Warm → Ended when retired. Any live state → Ended
/// when stopped, or → Failed.
pub fn next(state: &DriverState, event: &DriverEvent) -> Result<DriverState, Rejected> {
    use DriverEvent as E;
    use DriverState as S;
    let next = match (state, event) {
        (S::Ended(_) | S::Failed(_), _) => None,
        (S::Starting | S::Warm, E::TurnStarted { .. }) => Some(S::Running),
        (S::Running, E::TurnEnded | E::TurnInterrupted) => Some(S::Warm),
        (S::Running, E::ItemsGiven { .. }) => Some(S::Running),
        (S::HandingOff(reason), E::TurnEnded) => Some(S::Ended(EndReason::HandedOff(*reason))),
        (live, E::ContextReported(_)) => Some(live.clone()),
        (S::Warm, E::OverShare(_)) => Some(S::Warm),
        (S::Warm, E::CompactionStarted) => Some(S::Compacting),
        (S::Compacting, E::Compacted) => Some(S::Warm),
        (S::Warm, E::HandoffStarted(reason)) => Some(S::HandingOff(*reason)),
        (S::Warm, E::Retired(why)) => Some(S::Ended(EndReason::Retired(*why))),
        (_, E::Stopped(why)) => Some(S::Ended(EndReason::Stopped(*why))),
        (_, E::Failed(failure)) => Some(S::Failed(failure.clone())),
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Driver,
        state: state.name(),
        event: event.name(),
    })
}
