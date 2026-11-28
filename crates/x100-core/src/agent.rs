//! Agents: members of a project's team. An agent is a record, not a model and not a process. It
//! keeps its identity and its work while drivers come and go.

use serde::{Deserialize, Serialize};

use crate::appearance::Appearance;
use crate::driver::Incompatible;
use crate::effort::EffortRange;
use crate::harness::DriverPin;
use crate::id::{AgentId, InboxItemId, WaitId};
use crate::inbox::InboxItem;
use crate::machine::{MachineKind, Rejected};
use crate::money::Money;
use crate::wait::{Wait, WaitEnd};

fn is_false(b: &bool) -> bool {
    !*b
}

fn default_one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

/// An agent as it joins the team.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Agent {
    pub id: AgentId,
    /// A short name such as "Tech" or "QA". The CEO may invent any role.
    pub role: String,
    pub charter: String,
    pub position: Position,
    /// Chosen when it is added, from its creator's: see [`Appearance::child`].
    pub appearance: Appearance,
    /// Optional harness, provider, and/or model pinned to this agent (`None` = automatic).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<DriverPin>,
    /// Maximum number of concurrent tasks (and parallel driving agents/sandboxes) this worker
    /// may run at once. Defaults to 1.
    #[serde(default = "default_one", skip_serializing_if = "is_one")]
    pub max_concurrency: u32,
}

/// Where an agent sits in the tree. The CEO has no parent, a lead's parent is the CEO, and a worker
/// names its parent, so every agent but the CEO has exactly one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    Ceo {
        effort: EffortRange,
    },
    Lead {
        effort: EffortRange,
        budget: Money,
    },
    Worker {
        parent: AgentId,
        /// `None` means the parent's range, whatever it is at the time.
        effort: Option<EffortRange>,
        /// Whether this worker is a manager who may create workers, raise tasks, delegate, and
        /// review reports.
        #[serde(default, skip_serializing_if = "is_false")]
        manager: bool,
        /// Optional spending budget for a manager worker.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        budget: Option<Money>,
    },
}

impl Position {
    /// Whether this position has management authority (creating workers, raising tasks,
    /// delegating, and reviewing reports).
    pub fn is_manager(&self) -> bool {
        matches!(
            self,
            Position::Ceo { .. } | Position::Lead { .. } | Position::Worker { manager: true, .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentState {
    /// Named in the team, and no work has reached it yet. A lead is not started until there is work
    /// for it.
    Planned,
    Working,
    Waiting(Waiting),
    /// No open task and nothing to wait for.
    Idle,
    Retired,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Waiting {
    /// It called `wait`. Its waits are its open business.
    OnWaits,
    /// No compatible driver could be found, for these reasons.
    ForDriver(Vec<Incompatible>),
}

impl AgentState {
    pub const INITIAL: AgentState = AgentState::Planned;

    pub fn name(&self) -> &'static str {
        match self {
            AgentState::Planned => "Planned",
            AgentState::Working => "Working",
            AgentState::Waiting(Waiting::OnWaits) => "Waiting(OnWaits)",
            AgentState::Waiting(Waiting::ForDriver(_)) => "Waiting(ForDriver)",
            AgentState::Idle => "Idle",
            AgentState::Retired => "Retired",
        }
    }
}

/// Everything that happens to one agent. Inbox deliveries and waits are here because they are what
/// move the agent between states.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentEvent {
    /// Something reached its inbox. Anything new wakes a waiting or idle agent.
    Delivered {
        item: InboxItemId,
        what: InboxItem,
    },
    /// It called `wait`. An agent may hold several waits, and may wait again in a turn that already
    /// waited.
    WaitOpened(Wait),
    /// A wait ended. Waking is done by the inbox item that says so, not by this.
    WaitEnded {
        wait: WaitId,
        end: WaitEnd,
    },
    NoDriver(Vec<Incompatible>),
    DriverFound,
    /// A turn ended with waits still open and nothing else to do: the agent waits on them again.
    StillWaiting,
    WentIdle,
    Retired,
    EffortSet(EffortRange),
    BudgetSet(Money),
    /// A worker moved under another agent, as when a lead is folded into another.
    Moved {
        under: AgentId,
    },
    /// A worker made a lead.
    Promoted {
        effort: EffortRange,
        budget: Money,
    },
    /// A retired agent back on the team where it was, by a revert of its retirement.
    Reinstated,
    /// A lead made a worker under `parent` again, by a revert of its promotion.
    Demoted {
        parent: AgentId,
        effort: Option<EffortRange>,
    },
    /// Its charter rewritten by a team change.
    CharterSet {
        charter: String,
    },
    /// The builder changed how it looks.
    AppearanceSet(Appearance),
    /// Pinned to a specific allowed harness/provider/model, or cleared (`None`) back to automatic.
    DriverSet(Option<DriverPin>),
    /// Maximum concurrent tasks updated for this worker.
    MaxConcurrencySet(u32),
}

impl AgentEvent {
    pub fn name(&self) -> &'static str {
        match self {
            AgentEvent::Delivered { .. } => "Delivered",
            AgentEvent::WaitOpened(_) => "WaitOpened",
            AgentEvent::WaitEnded { .. } => "WaitEnded",
            AgentEvent::NoDriver(_) => "NoDriver",
            AgentEvent::DriverFound => "DriverFound",
            AgentEvent::StillWaiting => "StillWaiting",
            AgentEvent::WentIdle => "WentIdle",
            AgentEvent::Retired => "Retired",
            AgentEvent::EffortSet(_) => "EffortSet",
            AgentEvent::BudgetSet(_) => "BudgetSet",
            AgentEvent::Moved { .. } => "Moved",
            AgentEvent::Promoted { .. } => "Promoted",
            AgentEvent::Reinstated => "Reinstated",
            AgentEvent::Demoted { .. } => "Demoted",
            AgentEvent::CharterSet { .. } => "CharterSet",
            AgentEvent::AppearanceSet(_) => "AppearanceSet",
            AgentEvent::DriverSet(_) => "DriverSet",
            AgentEvent::MaxConcurrencySet(_) => "MaxConcurrencySet",
        }
    }
}

/// The agent machine. Planned → Working when its first inbox item arrives. Working → Waiting when
/// it waits, or when no driver can be found; Waiting → Working when anything reaches its inbox, or,
/// waiting for a driver, when one is found. Its other waits stay open when it wakes, so a turn that
/// ends with waits open and nothing else to do takes it from Working back to Waiting, and it may
/// open another wait while it is Waiting on its waits. Working → Idle; Idle → Working when
/// anything reaches its inbox. Waiting for a driver → Idle when that wait reached its deadline and the task was
/// reported failed. Idle → Retired, and Planned → Retired for a lead a team change removes before
/// any work reached it. Retired → Idle only when the builder reverts the change that retired it.
/// There is no Failed state: drivers fail, agents do not.
///
/// Changes to the agent's place in the team, and to how it looks, leave its state as it is, and
/// are refused once it is retired. Whether they are allowed by the team's shape is
/// [`crate::team::Team`]'s question.
pub fn next(state: &AgentState, event: &AgentEvent) -> Result<AgentState, Rejected> {
    use AgentEvent as E;
    use AgentState as S;
    let next = match (state, event) {
        (S::Retired, E::Reinstated) => Some(S::Idle),
        (S::Retired, _) => None,
        (_, E::Delivered { .. }) => Some(S::Working),
        (S::Working | S::Waiting(Waiting::OnWaits), E::WaitOpened(_))
        | (S::Working, E::StillWaiting) => Some(S::Waiting(Waiting::OnWaits)),
        (S::Working | S::Waiting(_), E::WaitEnded { .. }) => Some(state.clone()),
        // Waiting for a driver, it is given the reasons of the latest try.
        (S::Working | S::Waiting(Waiting::ForDriver(_)), E::NoDriver(why)) => {
            Some(S::Waiting(Waiting::ForDriver(why.clone())))
        }
        (S::Waiting(Waiting::ForDriver(_)), E::DriverFound) => Some(S::Working),
        (S::Working | S::Waiting(Waiting::ForDriver(_)), E::WentIdle) => Some(S::Idle),
        (S::Planned | S::Idle, E::Retired) => Some(S::Retired),
        (
            _,
            E::EffortSet(_)
            | E::BudgetSet(_)
            | E::Moved { .. }
            | E::Promoted { .. }
            | E::Demoted { .. }
            | E::CharterSet { .. }
            | E::AppearanceSet(_)
            | E::DriverSet(_)
            | E::MaxConcurrencySet(_),
        ) => Some(state.clone()),
        _ => None,
    };
    next.ok_or(Rejected {
        machine: MachineKind::Agent,
        state: state.name(),
        event: event.name(),
    })
}
