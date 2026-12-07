use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::capacity::{Account, ByteCount};
use crate::effort::Effort;
use crate::harness::{Blocked, HarnessModel, Login, ModelName, ProviderFailure};
use crate::id::{ActionId, AgentId, DriverId, HarnessId, InboxItemId, MachineId, RunId, TaskId};
use crate::ledger::BudgetReached;
use crate::machine::{MachineKind, Rejected};
use crate::money::Percent;
use crate::objective::RoundNo;
use crate::time::Timestamp;

pub const FAILURES_BEFORE_HOLDING: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Driver {
    pub id: DriverId,
    pub run: RunId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run: Option<RunId>,
    pub agent: AgentId,
    pub harness: HarnessId,
    pub model: ModelName,
    pub effort: Effort,
    pub machine: MachineId,
    pub purpose: RunPurpose,
    pub view: View,
    pub why: StartReason,
    #[serde(default, skip_serializing_if = "Chosen::is_router")]
    pub chosen: Chosen,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
}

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Chosen {
    #[default]
    Router,
    Pick,
    Fixed,
    List {
        entry: u32,
    },
    PastList,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Terminal,
    Headless,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunPurpose {
    #[default]
    Work,
    Review,
    Lead,
}

impl RunPurpose {
    pub fn is_execution(self) -> bool {
        matches!(
            self,
            RunPurpose::Work | RunPurpose::Review | RunPurpose::Lead
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartReason {
    NewTask { task: TaskId },
    Wake,
    Handoff(Handoff),
    Resumed { from: DriverId },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Handoff {
    pub replaces: DriverId,
    pub cause: HandoffCause,
    pub in_flight: InFlight,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffCause {
    Takeover(TakeoverCause),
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
    ContextFull,
    EffortChanged,
    Disallowed,
    RangeNarrowed,
    Picked,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InFlight {
    Nothing,
    ToolCall { action: ActionId },
    Command { command: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    ProcessExited {
        code: Option<i32>,
    },
    StreamBroke,
    Error {
        detail: String,
        provider: Option<ProviderFailure>,
    },
    Stalled {
        silent_for: Duration,
    },
    LastTurnFailed,
    DaemonRestarted,
    Unusable {
        why: Blocked,
        detail: String,
    },
    PromptTooLong {
        detail: String,
    },
}

impl Failure {
    pub fn counts_against_harness(&self) -> bool {
        !matches!(self, Failure::DaemonRestarted)
    }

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

    pub fn is_prompt_too_long(&self) -> bool {
        matches!(self, Failure::PromptTooLong { .. })
    }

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
    ContextFull,
    TooManyTasks,
    WarmTooLong,
    TooOld,
    CannotCompact,
    AgentRetired,
    Unfit(Unfit),
    SandboxChanged,
    SlotNeeded,
    NextTask(NextTask),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NextTask {
    Carried,
    Fresh,
    NoSession,
    Kept,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unfit {
    Disallowed,
    CoolingOff,
    HarnessBlocked,
    Allowance,
    RangeNarrowed,
    EffortChanged,
    OffTheList,
    PreferredModel,
    NotPicked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    ReplacedByBuilder,
    DaemonRestarted,
    StoppedByBuilder,
    AccessTakenBack,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Retired(RetireReason),
    HandedOff(PlannedReason),
    Stopped(StopReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ContextFill {
    pub used: u64,
    pub window: u64,
}

impl ContextFill {
    pub fn past(self, share: Percent) -> bool {
        u128::from(self.used) * 100 > u128::from(self.window) * u128::from(share.value())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OverShare {
    pub fill: ContextFill,
    pub share: Percent,
    pub then: BringUnder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BringUnder {
    Compact,
    CannotCompact,
    StillOver,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Incompatible {
    NoEffortInRange,
    NothingAllowed,
    PickNotOffered(crate::harness::ModelName),
    HarnessBlocked(HarnessId),
    CoolingOff(HarnessModel),
    MachineFull {
        machine: MachineId,
    },
    LoginFull {
        login: Login,
    },
    LoginKeptForManagers {
        login: Login,
    },
    Budget(BudgetReached),
    Allowance {
        account: Account,
        window: String,
        used: Percent,
        stops_at: Percent,
        resets_at: Option<Timestamp>,
    },
    MemoryLow {
        free: ByteCount,
        floor: ByteCount,
    },
    DiskLow {
        free: ByteCount,
        floor: ByteCount,
    },
    BuildRoom {
        free: ByteCount,
        needed: ByteCount,
        builds: u32,
    },
    RoundOver(RoundNo),
}

impl Incompatible {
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

    fn clears_at(&self) -> Option<Timestamp> {
        match self {
            Incompatible::Allowance { resets_at, .. } => *resets_at,
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverWait {
    Budget,
    Queued { expected: Option<Timestamp> },
    RoundEnd,
    Harness,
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

    pub fn clears_by_itself(self) -> bool {
        matches!(self, DriverWait::Queued { .. } | DriverWait::RoundEnd)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverState {
    Starting,
    Running,
    Warm,
    Compacting,
    HandingOff(PlannedReason),
    Ended(EndReason),
    Failed(Failure),
}

impl DriverState {
    pub const INITIAL: DriverState = DriverState::Starting;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Wait,
    Steer,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriverEvent {
    TurnStarted { given: Vec<InboxItemId> },
    TurnEnded,
    ItemsGiven { given: Vec<InboxItemId>, via: Via },
    TurnInterrupted,
    ContextReported(ContextFill),
    OverShare(OverShare),
    CompactionStarted,
    Compacted,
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
