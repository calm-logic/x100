use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::capacity::{Account, ByteCount};
use crate::effort::Effort;
use crate::git::CommitId;
use crate::harness::{Blocked, HarnessModel, Login, ModelName, ProviderFailure};
use crate::id::{ActionId, AgentId, HarnessId, InboxItemId, MachineId, RunId, TaskId};
use crate::machine::{MachineKind, Rejected};
use crate::money::Percent;
use crate::task::{ReviewState, TaskState};
use crate::time::Timestamp;

pub const FAILURES_BEFORE_HOLDING: u32 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Run {
    pub id: RunId,
    pub agent: AgentId,
    pub purpose: RunPurpose,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continues: Option<RunId>,
}

impl Run {
    pub fn branched(&self) -> Option<RunId> {
        self.task.map(|_| self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LeaseGrant {
    pub harness: HarnessId,
    pub model: ModelName,
    pub effort: Effort,
    pub machine: MachineId,
    pub view: View,
    pub why: LeaseStart,
    #[serde(default, skip_serializing_if = "Chosen::is_router")]
    pub chosen: Chosen,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum RunEvent {
    LeaseGranted { generation: u32, grant: LeaseGrant },
    Checkpointed { commit: CommitId },
    CannotSee { what: String },
}

impl RunEvent {
    pub fn name(&self) -> &'static str {
        match self {
            RunEvent::LeaseGranted { .. } => "LeaseGranted",
            RunEvent::Checkpointed { .. } => "Checkpointed",
            RunEvent::CannotSee { .. } => "CannotSee",
        }
    }
}

pub fn assignment_over(agent: AgentId, task: Option<&TaskState>) -> bool {
    task.is_none_or(|t| {
        t.is_finished()
            || t.assignment()
                .is_none_or(|a| a.assignee != agent && !a.handed_on_by(agent))
    })
}

pub fn run_over(run: &Run, task: Option<&TaskState>) -> bool {
    match run.purpose {
        RunPurpose::Review => !matches!(
            task,
            Some(TaskState::InReview(_, _, ReviewState::Requested))
        ),
        RunPurpose::Work | RunPurpose::Lead => assignment_over(run.agent, task),
    }
}

pub fn may_review(agent: AgentId, task: Option<&TaskState>) -> bool {
    match task {
        Some(TaskState::InReview(a, _, ReviewState::Requested)) => a
            .chain()
            .all(|a| a.assignee != agent && a.delegator != crate::party::Party::Agent(agent)),
        _ => false,
    }
}

pub fn next_lease(open: Option<(RunId, u32)>, fresh: RunId) -> Lease {
    match open {
        Some((run, generations)) => Lease {
            run,
            generation: generations + 1,
        },
        None => Lease::first(fresh),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holding<'a> {
    pub open: bool,
    pub generations: u32,
    pub live: Option<Lease>,
    pub acting: &'a [Lease],
    pub on_task: Option<Lease>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ungranted {
    RunClosed,
    OutOfOrder { expected: u32 },
    Held(Lease),
    AgentFull(Lease),
}

pub fn grantable(h: &Holding<'_>, generation: u32) -> Result<(), Ungranted> {
    if !h.open {
        return Err(Ungranted::RunClosed);
    }
    let expected = h.generations + 1;
    if generation != expected {
        return Err(Ungranted::OutOfOrder { expected });
    }
    if let Some(live) = h.live {
        return Err(Ungranted::Held(live));
    }
    if let Some(first) = h.acting.first() {
        return Err(Ungranted::AgentFull(*first));
    }
    match h.on_task {
        Some(other) => Err(Ungranted::Held(other)),
        None => Ok(()),
    }
}

pub fn acts_for(started_for: Option<TaskId>, current: Option<TaskId>) -> Option<TaskId> {
    started_for.or(current)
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

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseStart {
    NewTask { task: TaskId },
    Wake,
    Handoff(Handoff),
    Resumed { from: Lease },
    Continued { from: RunId, why: NotResumed },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotResumed {
    NoSession,
    CannotResume,
    OtherChoice {
        session: ModelName,
        chosen: ModelName,
    },
}

impl NotResumed {
    pub fn words(&self) -> String {
        match self {
            NotResumed::NoSession => {
                "x100 no longer holds its session: the session's window passed or it was not kept"
                    .into()
            }
            NotResumed::CannotResume => "this connection's harness cannot resume a session".into(),
            NotResumed::OtherChoice { session, chosen } => format!(
                "its session ran on {}, and this connection runs on {}, since the session's \
                 model, login or machine could not be granted",
                session.0, chosen.0
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Handoff {
    pub replaces: Lease,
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
            Failure::Error {
                provider: Some(ProviderFailure::PaymentRefused),
                ..
            } => Some(Blocked::PaymentRefused),
            Failure::Unusable { why, .. } => Some(*why),
            _ => None,
        }
    }

    pub fn is_what(&self, words: &str) -> bool {
        match self {
            Failure::Error { detail, .. }
            | Failure::Unusable { detail, .. }
            | Failure::PromptTooLong { detail } => detail.trim() == words.trim(),
            _ => false,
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
    AssignmentEnded,
    WaitsOnTheBuilder,
    NextTask(NextTask),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NextTask {
    Carried,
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
    Rewound,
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
    LoginKeptForDelegators {
        login: Login,
    },
    Budget,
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
                | Incompatible::LoginKeptForDelegators { .. }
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
pub enum RoomWait {
    Budget,
    Queued { expected: Option<Timestamp> },
    Harness,
    Setting,
}

impl RoomWait {
    pub fn of(why: &[Incompatible]) -> RoomWait {
        if why.iter().any(|w| matches!(w, Incompatible::Budget)) {
            RoomWait::Budget
        } else if why.iter().any(Incompatible::is_capacity) {
            RoomWait::Queued {
                expected: why.iter().filter_map(Incompatible::clears_at).min(),
            }
        } else if why
            .iter()
            .any(|w| matches!(w, Incompatible::HarnessBlocked(_)))
        {
            RoomWait::Harness
        } else {
            RoomWait::Setting
        }
    }

    pub fn clears_by_itself(self) -> bool {
        matches!(self, RoomWait::Queued { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Wait,
    Steer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Lease {
    pub run: RunId,
    pub generation: u32,
}

impl Lease {
    pub const fn first(run: RunId) -> Self {
        Self { run, generation: 1 }
    }

    pub const fn next(self) -> Self {
        Self {
            run: self.run,
            generation: self.generation + 1,
        }
    }
}

impl fmt::Display for Lease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.run, self.generation)
    }
}

impl FromStr for Lease {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let (run, generation) = s
            .split_once('/')
            .ok_or_else(|| format!("{s:?} is not a lease: write run_…/<generation>"))?;
        Ok(Self {
            run: run.parse().map_err(|e| format!("{run:?}: {e}"))?,
            generation: generation
                .parse()
                .map_err(|_| format!("{generation:?} is not a generation"))?,
        })
    }
}

impl Serialize for Lease {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Lease {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum Fenced {
    #[error("lease {lease} is stale: the run's live lease is generation {live}")]
    Stale { lease: Lease, live: u32 },
    #[error("lease {lease} has ended and its run has no live lease")]
    Ended { lease: Lease },
}

pub fn admit(live: Option<Lease>, lease: Lease) -> Result<(), Fenced> {
    match live {
        Some(live) if live == lease => Ok(()),
        Some(live) => Err(Fenced::Stale {
            lease,
            live: live.generation,
        }),
        None => Err(Fenced::Ended { lease }),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseState {
    Starting,
    Running,
    Warm,
    Compacting,
    HandingOff(PlannedReason),
    Ended(EndReason),
    Failed(Failure),
}

impl LeaseState {
    pub const INITIAL: LeaseState = LeaseState::Starting;

    pub fn is_live(&self) -> bool {
        !matches!(self, LeaseState::Ended(_) | LeaseState::Failed(_))
    }

    pub fn name(&self) -> &'static str {
        match self {
            LeaseState::Starting => "Starting",
            LeaseState::Running => "Running",
            LeaseState::Warm => "Warm",
            LeaseState::Compacting => "Compacting",
            LeaseState::HandingOff(_) => "HandingOff",
            LeaseState::Ended(_) => "Ended",
            LeaseState::Failed(_) => "Failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseEvent {
    Launched {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    PromptAccepted,
    TurnStarted {
        given: Vec<InboxItemId>,
    },
    TurnEnded,
    ItemsGiven {
        given: Vec<InboxItemId>,
        via: Via,
    },
    SteerRead {
        items: Vec<InboxItemId>,
    },
    TurnInterrupted,
    BackgroundWork,
    LongPause,
    ContextReported(ContextFill),
    OverShare(OverShare),
    CompactionStarted,
    Compacted,
    HandoffStarted(PlannedReason),
    Retired(RetireReason),
    Stopped(StopReason),
    Failed(Failure),
    Rewound,
}

impl LeaseEvent {
    pub fn read(&self) -> Option<&[InboxItemId]> {
        match self {
            LeaseEvent::TurnStarted { given }
            | LeaseEvent::ItemsGiven {
                given,
                via: Via::Wait,
            } => Some(given),
            LeaseEvent::SteerRead { items } => Some(items),
            _ => None,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            LeaseEvent::Launched { .. } => "Launched",
            LeaseEvent::PromptAccepted => "PromptAccepted",
            LeaseEvent::TurnStarted { .. } => "TurnStarted",
            LeaseEvent::TurnEnded => "TurnEnded",
            LeaseEvent::ItemsGiven { .. } => "ItemsGiven",
            LeaseEvent::SteerRead { .. } => "SteerRead",
            LeaseEvent::TurnInterrupted => "TurnInterrupted",
            LeaseEvent::BackgroundWork => "BackgroundWork",
            LeaseEvent::LongPause => "LongPause",
            LeaseEvent::ContextReported(_) => "ContextReported",
            LeaseEvent::OverShare(_) => "OverShare",
            LeaseEvent::CompactionStarted => "CompactionStarted",
            LeaseEvent::Compacted => "Compacted",
            LeaseEvent::HandoffStarted(_) => "HandoffStarted",
            LeaseEvent::Retired(_) => "Retired",
            LeaseEvent::Stopped(_) => "Stopped",
            LeaseEvent::Failed(_) => "Failed",
            LeaseEvent::Rewound => "Rewound",
        }
    }
}

pub fn next(state: &LeaseState, event: &LeaseEvent) -> Result<LeaseState, Rejected> {
    use LeaseEvent as E;
    use LeaseState as S;
    let next = match (state, event) {
        (S::Ended(_) | S::Failed(_), _) => None,
        (S::Starting, E::Launched { .. }) => Some(S::Starting),
        (S::Running, E::PromptAccepted | E::SteerRead { .. }) => Some(S::Running),
        (S::Starting | S::Warm, E::TurnStarted { .. }) => Some(S::Running),
        (S::Running, E::TurnEnded | E::TurnInterrupted) => Some(S::Warm),
        (S::Running, E::ItemsGiven { .. }) => Some(S::Running),
        (S::HandingOff(reason), E::TurnEnded) => Some(S::Ended(EndReason::HandedOff(*reason))),
        (live, E::BackgroundWork | E::LongPause | E::ContextReported(_)) => Some(live.clone()),
        (S::Warm, E::OverShare(_)) => Some(S::Warm),
        (S::Warm, E::CompactionStarted) => Some(S::Compacting),
        (S::Compacting, E::Compacted) => Some(S::Warm),
        (S::Warm, E::HandoffStarted(reason)) => Some(S::HandingOff(*reason)),
        (S::Warm, E::Retired(why)) => Some(S::Ended(EndReason::Retired(*why))),
        (_, E::Stopped(why)) => Some(S::Ended(EndReason::Stopped(*why))),
        (_, E::Failed(failure)) => Some(S::Failed(failure.clone())),
        (_, E::Rewound) => Some(S::Ended(EndReason::Rewound)),
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Lease,
        state: state.name(),
        event: event.name(),
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Receipts {
    pub launched: bool,
    pub accepted: bool,
}

pub fn received(r: Receipts, event: &LeaseEvent) -> Option<Receipts> {
    match event {
        LeaseEvent::Launched { .. } if !r.launched => Some(Receipts {
            launched: true,
            ..r
        }),
        LeaseEvent::PromptAccepted if r.launched && !r.accepted => Some(Receipts {
            accepted: true,
            ..r
        }),
        LeaseEvent::Launched { .. } | LeaseEvent::PromptAccepted => None,
        LeaseEvent::Rewound if r.accepted => None,
        _ => Some(r),
    }
}

pub fn accepting(state: &LeaseState, r: Receipts) -> Option<LeaseEvent> {
    (*state == LeaseState::Running && r.launched && !r.accepted)
        .then_some(LeaseEvent::PromptAccepted)
}

pub fn at_restart(state: &LeaseState, r: Receipts) -> Option<LeaseEvent> {
    match state {
        _ if !state.is_live() => None,
        _ if !r.accepted => Some(LeaseEvent::Rewound),
        LeaseState::Running | LeaseState::HandingOff(_) => {
            Some(LeaseEvent::Failed(Failure::DaemonRestarted))
        }
        _ => Some(LeaseEvent::Stopped(StopReason::DaemonRestarted)),
    }
}

pub fn counts_toward_holding(event: &LeaseEvent) -> bool {
    matches!(event, LeaseEvent::Failed(f)
        if f.counts_against_harness() && f.blocks().is_none() && !f.is_usage_limit())
}

pub fn holds(failures_in_a_row: u32) -> bool {
    failures_in_a_row >= FAILURES_BEFORE_HOLDING
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lease_round_trips_through_its_text_form() {
        let lease = Lease {
            run: RunId::from_u128(7),
            generation: 3,
        };
        let text = lease.to_string();
        assert!(text.starts_with("run_") && text.ends_with("/3"));
        assert_eq!(text.parse::<Lease>(), Ok(lease));
        assert_eq!(
            serde_json::to_string(&lease).unwrap(),
            format!("\"{text}\"")
        );
    }

    #[test]
    fn a_run_is_over_once_its_task_is_finished_or_not_its_agents() {
        use crate::effort::Effort;
        use crate::party::Party;
        use crate::task::Assignment;
        let (worker, below, other) = (
            AgentId::from_u128(1),
            AgentId::from_u128(2),
            AgentId::from_u128(3),
        );
        let own = Assignment::new(Party::Builder, worker, Effort::High);
        let handed = Assignment {
            assignee: below,
            handed_from: Some(Box::new(own.clone())),
            ..own.clone()
        };
        let over = |agent, state: TaskState| assignment_over(agent, Some(&state));
        assert!(!over(worker, TaskState::InProgress(own.clone())));
        assert!(
            !over(worker, TaskState::InProgress(handed.clone())),
            "a task handed on whole comes back to its run"
        );
        assert!(!over(below, TaskState::InProgress(handed.clone())));
        assert!(over(other, TaskState::InProgress(handed)));
        assert!(over(worker, TaskState::Cancelled(Some(own), None)));
        assert!(over(worker, TaskState::Open));
        assert!(assignment_over(worker, None));
    }

    #[test]
    fn work_left_in_the_background_is_taken_in_every_live_state_and_changes_none() {
        let live = [
            LeaseState::Starting,
            LeaseState::Running,
            LeaseState::Warm,
            LeaseState::Compacting,
            LeaseState::HandingOff(PlannedReason::EffortChanged),
        ];
        for state in live {
            assert!(state.is_live());
            assert_eq!(next(&state, &LeaseEvent::LongPause), Ok(state.clone()));
            assert_eq!(next(&state, &LeaseEvent::BackgroundWork), Ok(state));
        }
        let ended = LeaseState::Ended(EndReason::Rewound);
        assert!(next(&ended, &LeaseEvent::BackgroundWork).is_err());
    }

    #[test]
    fn only_the_live_generation_is_admitted() {
        let first = Lease::first(RunId::from_u128(1));
        let second = first.next();
        assert_eq!(admit(Some(second), second), Ok(()));
        assert_eq!(
            admit(Some(second), first),
            Err(Fenced::Stale {
                lease: first,
                live: second.generation
            })
        );
        assert_eq!(admit(None, first), Err(Fenced::Ended { lease: first }));
        assert!(
            admit(Some(second), first)
                .unwrap_err()
                .to_string()
                .contains("generation 2")
        );
    }
}
