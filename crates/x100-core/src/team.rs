use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::agent::{Agent, AgentEvent, Position};
use crate::effort::EffortRange;
use crate::event::{ProjectEvent, Seq};
use crate::id::{ActionId, AgentId};
use crate::ledger::Payer;
use crate::money::Money;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TeamLeadSpec {
    pub role: String,
    pub charter: String,
    pub effort: EffortRange,
    pub budget: Money,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamChange {
    AddTeamLead(TeamLeadSpec),
    Fold {
        team_lead: AgentId,
        into: AgentId,
    },
    Promote {
        worker: AgentId,
        effort: EffortRange,
        budget: Money,
    },
    Retire {
        agent: AgentId,
    },
    Charter {
        agent: AgentId,
        charter: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamStep {
    Join(Agent),
    Retire {
        agent: AgentId,
    },
    Reinstate {
        agent: AgentId,
    },
    Move {
        agent: AgentId,
        from: AgentId,
        to: AgentId,
    },
    Promote {
        agent: AgentId,
        parent: AgentId,
        worker_effort: Option<EffortRange>,
        effort: EffortRange,
        budget: Money,
    },
    Demote {
        agent: AgentId,
        parent: AgentId,
        worker_effort: Option<EffortRange>,
        effort: EffortRange,
        budget: Money,
    },
    Charter {
        agent: AgentId,
        from: String,
        to: String,
    },
}

impl TeamStep {
    pub fn agent(&self) -> AgentId {
        match self {
            TeamStep::Join(a) => a.id,
            TeamStep::Retire { agent }
            | TeamStep::Reinstate { agent }
            | TeamStep::Move { agent, .. }
            | TeamStep::Promote { agent, .. }
            | TeamStep::Demote { agent, .. }
            | TeamStep::Charter { agent, .. } => *agent,
        }
    }

    pub fn inverse(&self) -> TeamStep {
        match self.clone() {
            TeamStep::Join(a) => TeamStep::Retire { agent: a.id },
            TeamStep::Retire { agent } => TeamStep::Reinstate { agent },
            TeamStep::Reinstate { agent } => TeamStep::Retire { agent },
            TeamStep::Move { agent, from, to } => TeamStep::Move {
                agent,
                from: to,
                to: from,
            },
            TeamStep::Promote {
                agent,
                parent,
                worker_effort,
                effort,
                budget,
            } => TeamStep::Demote {
                agent,
                parent,
                worker_effort,
                effort,
                budget,
            },
            TeamStep::Demote {
                agent,
                parent,
                worker_effort,
                effort,
                budget,
            } => TeamStep::Promote {
                agent,
                parent,
                worker_effort,
                effort,
                budget,
            },
            TeamStep::Charter { agent, from, to } => TeamStep::Charter {
                agent,
                from: to,
                to: from,
            },
        }
    }

    pub fn words(&self, name: &dyn Fn(AgentId) -> String) -> String {
        match self {
            TeamStep::Join(a) => format!("added {} as a lead", a.role),
            TeamStep::Retire { agent } => format!("retired {}", name(*agent)),
            TeamStep::Reinstate { agent } => format!("brought back {}", name(*agent)),
            TeamStep::Move { agent, from, to } => format!(
                "moved {} from under {} to under {}",
                name(*agent),
                name(*from),
                name(*to)
            ),
            TeamStep::Promote { agent, .. } => format!("made {} a lead", name(*agent)),
            TeamStep::Demote { agent, parent, .. } => {
                format!(
                    "made {} a worker under {} again",
                    name(*agent),
                    name(*parent)
                )
            }
            TeamStep::Charter { agent, to, .. } => {
                format!("rewrote {}'s charter as \"{to}\"", name(*agent))
            }
        }
    }

    pub fn event(&self) -> ProjectEvent {
        let agent = self.agent();
        let event = match self.clone() {
            TeamStep::Join(a) => return ProjectEvent::AgentAdded(a),
            TeamStep::Retire { .. } => AgentEvent::Retired,
            TeamStep::Reinstate { .. } => AgentEvent::Reinstated,
            TeamStep::Move { to, .. } => AgentEvent::Moved { under: to },
            TeamStep::Promote { effort, budget, .. } => AgentEvent::Promoted { effort, budget },
            TeamStep::Demote {
                parent,
                worker_effort,
                ..
            } => AgentEvent::Demoted {
                parent,
                effort: worker_effort,
            },
            TeamStep::Charter { to, .. } => AgentEvent::CharterSet { charter: to },
        };
        ProjectEvent::Agent { agent, event }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TeamChanged {
    pub action: Option<ActionId>,
    pub signals: Vec<Seq>,
    pub why: String,
    pub steps: Vec<TeamStep>,
    pub reverts: Option<Seq>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TeamOp {
    Join {
        agent: AgentId,
        position: Position,
    },
    Move {
        agent: AgentId,
        under: AgentId,
    },
    Promote {
        agent: AgentId,
        effort: EffortRange,
        budget: Money,
    },
    Retire {
        agent: AgentId,
    },
    SetEffort {
        agent: AgentId,
        range: EffortRange,
    },
    SetBudget {
        agent: AgentId,
        budget: Money,
    },
    Reinstate {
        agent: AgentId,
    },
    Demote {
        agent: AgentId,
        parent: AgentId,
        effort: Option<EffortRange>,
    },
}

impl TeamOp {
    pub fn from_event(event: &ProjectEvent) -> Option<TeamOp> {
        match event {
            ProjectEvent::AgentAdded(a) => Some(TeamOp::Join {
                agent: a.id,
                position: a.position.clone(),
            }),
            ProjectEvent::Agent { agent, event } => {
                let agent = *agent;
                match event {
                    AgentEvent::Moved { under } => Some(TeamOp::Move {
                        agent,
                        under: *under,
                    }),
                    AgentEvent::Promoted { effort, budget } => Some(TeamOp::Promote {
                        agent,
                        effort: *effort,
                        budget: *budget,
                    }),
                    AgentEvent::Retired => Some(TeamOp::Retire { agent }),
                    AgentEvent::Reinstated => Some(TeamOp::Reinstate { agent }),
                    AgentEvent::Demoted { parent, effort } => Some(TeamOp::Demote {
                        agent,
                        parent: *parent,
                        effort: *effort,
                    }),
                    AgentEvent::EffortSet(range) => Some(TeamOp::SetEffort {
                        agent,
                        range: *range,
                    }),
                    AgentEvent::BudgetSet(budget) => Some(TeamOp::SetBudget {
                        agent,
                        budget: *budget,
                    }),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum TeamError {
    #[error("{0} is not on the team")]
    Unknown(AgentId),
    #[error("{0} is already on the team")]
    AlreadyOnTeam(AgentId),
    #[error("a project has one project lead")]
    SecondLead,
    #[error("{0} is retired")]
    Retired(AgentId),
    #[error("{0} is not a worker")]
    NotAWorker(AgentId),
    #[error("{0} is not a lead")]
    NotATeamLead(AgentId),
    #[error("moving {agent} under {under} would put it below itself")]
    Cycle { agent: AgentId, under: AgentId },
    #[error("{0} still has agents under it")]
    HasChildren(AgentId),
    #[error("the project lead cannot retire")]
    LeadRetires,
    #[error("{0} is not retired")]
    NotRetired(AgentId),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) struct Member {
    pub(crate) position: Position,
    pub(crate) retired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Team {
    pub(crate) lead: AgentId,
    pub(crate) members: BTreeMap<AgentId, Member>,
}

impl Team {
    pub fn new(lead: AgentId, effort: EffortRange) -> Team {
        let lead_member = Member {
            position: Position::Lead { effort },
            retired: false,
        };
        Team {
            lead,
            members: BTreeMap::from([(lead, lead_member)]),
        }
    }

    pub fn lead(&self) -> AgentId {
        self.lead
    }

    pub fn members(&self) -> impl Iterator<Item = (AgentId, &Position)> + '_ {
        self.members.iter().map(|(id, m)| (*id, &m.position))
    }

    pub fn position(&self, agent: AgentId) -> Option<&Position> {
        self.members.get(&agent).map(|m| &m.position)
    }

    pub fn is_retired(&self, agent: AgentId) -> bool {
        self.members.get(&agent).is_some_and(|m| m.retired)
    }

    pub fn is_manager(&self, agent: AgentId) -> bool {
        self.members
            .get(&agent)
            .is_some_and(|m| !m.retired && m.position.is_manager())
    }

    pub fn parent(&self, agent: AgentId) -> Option<AgentId> {
        match self.position(agent)? {
            Position::Lead { .. } => None,
            Position::TeamLead { .. } => Some(self.lead),
            Position::Worker { parent, .. } => Some(*parent),
        }
    }

    pub fn children(&self, agent: AgentId) -> impl Iterator<Item = AgentId> + '_ {
        self.members
            .keys()
            .copied()
            .filter(move |a| self.parent(*a) == Some(agent))
    }

    pub fn team_lead_budgets(&self) -> impl Iterator<Item = (AgentId, Money)> + '_ {
        self.members.iter().filter_map(|(id, m)| {
            if m.retired {
                return None;
            }
            match m.position {
                Position::TeamLead { budget, .. } => Some((*id, budget)),
                Position::Worker {
                    manager: true,
                    budget: Some(budget),
                    ..
                } => Some((*id, budget)),
                _ => None,
            }
        })
    }

    pub fn effort(&self, agent: AgentId) -> Option<EffortRange> {
        let mut at = agent;
        for _ in 0..self.members.len() {
            match self.position(at)? {
                Position::Lead { effort } | Position::TeamLead { effort, .. } => {
                    return Some(*effort);
                }
                Position::Worker {
                    effort: Some(effort),
                    ..
                } => return Some(*effort),
                Position::Worker {
                    parent,
                    effort: None,
                    ..
                } => at = *parent,
            }
        }
        None
    }

    pub fn payer(&self, agent: AgentId) -> Option<Payer> {
        let mut at = agent;
        for _ in 0..self.members.len() {
            match self.position(at)? {
                Position::Lead { .. } => return Some(Payer::Project),
                Position::TeamLead { .. }
                | Position::Worker {
                    manager: true,
                    budget: Some(_),
                    ..
                } => return Some(Payer::TeamLead(at)),
                Position::Worker { parent, .. } if *parent == self.lead => {
                    return Some(Payer::Project);
                }
                Position::Worker { parent, .. } => at = *parent,
            }
        }
        None
    }

    pub fn is_within(&self, agent: AgentId, ancestor: AgentId) -> bool {
        let mut at = Some(agent);
        for _ in 0..=self.members.len() {
            match at {
                Some(a) if a == ancestor => return true,
                Some(a) => at = self.parent(a),
                None => return false,
            }
        }
        false
    }

    fn live(&self, agent: AgentId) -> Result<&Member, TeamError> {
        let m = self.members.get(&agent).ok_or(TeamError::Unknown(agent))?;
        if m.retired {
            Err(TeamError::Retired(agent))
        } else {
            Ok(m)
        }
    }

    pub fn apply(&self, op: &TeamOp) -> Result<Team, TeamError> {
        let mut team = self.clone();
        match op {
            TeamOp::Join { agent, position } => {
                if self.members.contains_key(agent) {
                    return Err(TeamError::AlreadyOnTeam(*agent));
                }
                match position {
                    Position::Lead { .. } => return Err(TeamError::SecondLead),
                    Position::TeamLead { .. } => {}
                    Position::Worker { parent, .. } => {
                        self.live(*parent)?;
                    }
                }
                team.members.insert(
                    *agent,
                    Member {
                        position: position.clone(),
                        retired: false,
                    },
                );
            }
            TeamOp::Move { agent, under } => {
                let Position::Worker {
                    effort,
                    manager,
                    budget,
                    ..
                } = self.live(*agent)?.position
                else {
                    return Err(TeamError::NotAWorker(*agent));
                };
                self.live(*under)?;
                if self.is_within(*under, *agent) {
                    return Err(TeamError::Cycle {
                        agent: *agent,
                        under: *under,
                    });
                }
                team.set_position(
                    *agent,
                    Position::Worker {
                        parent: *under,
                        effort,
                        manager,
                        budget,
                    },
                );
            }
            TeamOp::Promote {
                agent,
                effort,
                budget,
            } => {
                if !matches!(self.live(*agent)?.position, Position::Worker { .. }) {
                    return Err(TeamError::NotAWorker(*agent));
                }
                team.set_position(
                    *agent,
                    Position::TeamLead {
                        effort: *effort,
                        budget: *budget,
                    },
                );
            }
            TeamOp::Retire { agent } => {
                if *agent == self.lead {
                    return Err(TeamError::LeadRetires);
                }
                self.live(*agent)?;
                if self.children(*agent).any(|c| !self.is_retired(c)) {
                    return Err(TeamError::HasChildren(*agent));
                }
                if let Some(m) = team.members.get_mut(agent) {
                    m.retired = true;
                }
            }
            TeamOp::Reinstate { agent } => {
                let m = self.members.get(agent).ok_or(TeamError::Unknown(*agent))?;
                if !m.retired {
                    return Err(TeamError::NotRetired(*agent));
                }
                if let Position::Worker { parent, .. } = m.position {
                    self.live(parent)?;
                }
                if let Some(m) = team.members.get_mut(agent) {
                    m.retired = false;
                }
            }
            TeamOp::Demote {
                agent,
                parent,
                effort,
            } => {
                if !matches!(self.live(*agent)?.position, Position::TeamLead { .. }) {
                    return Err(TeamError::NotATeamLead(*agent));
                }
                self.live(*parent)?;
                if self.is_within(*parent, *agent) {
                    return Err(TeamError::Cycle {
                        agent: *agent,
                        under: *parent,
                    });
                }
                team.set_position(
                    *agent,
                    Position::Worker {
                        parent: *parent,
                        effort: *effort,
                        manager: false,
                        budget: None,
                    },
                );
            }
            TeamOp::SetEffort { agent, range } => {
                let position = match self.live(*agent)?.position.clone() {
                    Position::Lead { .. } => Position::Lead { effort: *range },
                    Position::TeamLead { budget, .. } => Position::TeamLead {
                        effort: *range,
                        budget,
                    },
                    Position::Worker {
                        parent,
                        manager,
                        budget,
                        ..
                    } => Position::Worker {
                        parent,
                        effort: Some(*range),
                        manager,
                        budget,
                    },
                };
                team.set_position(*agent, position);
            }
            TeamOp::SetBudget { agent, budget } => {
                let next_pos = match self.live(*agent)?.position.clone() {
                    Position::TeamLead { effort, .. } => Position::TeamLead {
                        effort,
                        budget: *budget,
                    },
                    Position::Worker {
                        parent,
                        effort,
                        manager: true,
                        ..
                    } => Position::Worker {
                        parent,
                        effort,
                        manager: true,
                        budget: Some(*budget),
                    },
                    _ => return Err(TeamError::NotATeamLead(*agent)),
                };
                team.set_position(*agent, next_pos);
            }
        }
        Ok(team)
    }

    fn set_position(&mut self, agent: AgentId, position: Position) {
        if let Some(m) = self.members.get_mut(&agent) {
            m.position = position;
        }
    }
}
