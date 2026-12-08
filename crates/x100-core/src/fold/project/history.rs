use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::action::ActionState;
use crate::agent::{AgentEvent, AgentState, Position};
use crate::event::{ProjectEvent, Seq};
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::id::AgentId;
use crate::ledger::Budgets;
use crate::objective::{RoundNo, RoundState};
use crate::party::Actor;
use crate::team::{Team, TeamChanged, TeamError, TeamOp, TeamStep};
use crate::time::Timestamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangedBy {
    Formed,
    Approved,
    Chief,
    Reverted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamChangeRecord {
    pub seq: Seq,
    pub ends: Seq,
    pub at: Timestamp,
    pub by: ChangedBy,
    pub round: Option<RoundNo>,
    pub change: TeamChanged,
    pub reverted_by: Option<Seq>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CannotRevert(pub String);

impl ProjectState {
    pub fn team_history(&self) -> &[TeamChangeRecord] {
        &self.team_history
    }

    pub fn team_change(&self, seq: Seq) -> Option<&TeamChangeRecord> {
        self.team_history.iter().find(|c| c.seq == seq)
    }

    pub fn holds_work(&self, agent: AgentId) -> bool {
        self.agents.get(&agent).is_some_and(|a| {
            !a.open_tasks.is_empty()
                || !a.queued.is_empty()
                || !matches!(a.state, AgentState::Idle | AgentState::Planned)
        }) || self.merging_into(agent).is_some()
    }

    pub fn merging_into(&self, agent: AgentId) -> Option<crate::id::TaskId> {
        self.tasks.values().find_map(|t| match &t.state {
            crate::task::TaskState::InReview(a, ..)
                if t.state.approved() && a.delegator == crate::party::Party::Agent(agent) =>
            {
                Some(t.task.id)
            }
            _ => None,
        })
    }

    pub fn last_revert(&self, seq: Seq) -> Seq {
        let mut at = seq;
        while let Some(by) = self.team_change(at).and_then(|c| c.reverted_by) {
            at = by;
        }
        at
    }

    pub fn revert(&self, seq: Seq) -> Result<TeamChanged, CannotRevert> {
        let no = |why: String| Err(CannotRevert(why));
        let Some(record) = self.team_change(seq) else {
            return no(format!("there is no change to the team at event {}", seq.0));
        };
        if record.by == ChangedBy::Formed {
            return no("the first team is not reverted: change it with a team change".into());
        }
        if let Some(by) = record.reverted_by {
            let last = self.last_revert(seq);
            return no(if last == by {
                format!(
                    "it was reverted already, at event {}, which is the one to revert now",
                    by.0
                )
            } else {
                format!(
                    "it was reverted already, at event {}, and that revert was reverted in \
                     turn: event {} is the last of the chain and the one to revert now",
                    by.0, last.0
                )
            });
        }
        let Some(project) = &self.project else {
            return no("the project is not created".into());
        };
        let name = |a: AgentId| {
            self.agents
                .get(&a)
                .map_or(a.to_string(), |r| r.role.clone())
        };
        let busy = |a: AgentId| format!("{} is at work: revert once its tasks are done", name(a));
        let stopped = |a: AgentId| {
            format!(
                "{} is stopped by the builder: start it again, and revert once its work is done",
                name(a)
            )
        };
        let mut team = project.team.clone();
        let mut steps = Vec::new();
        for step in record.change.steps.iter().rev() {
            let undo = step.inverse();
            let agent = undo.agent();
            match &undo {
                TeamStep::Retire { .. } => {
                    let mut below: Vec<AgentId> = team
                        .members()
                        .map(|(a, _)| a)
                        .filter(|a| {
                            *a != agent && team.is_within(*a, agent) && !team.is_retired(*a)
                        })
                        .collect();
                    below.sort_by_key(|a| std::cmp::Reverse(depth(&team, *a)));
                    for w in below.into_iter().chain([agent]) {
                        if self.stop_holding(w).is_some() {
                            return no(stopped(w));
                        }
                        if self.holds_work(w) {
                            return no(busy(w));
                        }
                        let retire = TeamStep::Retire { agent: w };
                        team = apply(&team, &retire).map_err(|e| CannotRevert(e.to_string()))?;
                        steps.push(retire);
                    }
                    continue;
                }
                TeamStep::Demote { .. } if self.stop_holding(agent).is_some() => {
                    return no(stopped(agent));
                }
                TeamStep::Demote { .. } if self.holds_work(agent) => return no(busy(agent)),
                TeamStep::Move { from, .. } if team.parent(agent) != Some(*from) => {
                    return no(format!(
                        "{} has moved since: it is no longer under {}",
                        name(agent),
                        name(*from)
                    ));
                }
                TeamStep::Demote { effort, budget, .. }
                    if team.position(agent)
                        != Some(&Position::TeamLead {
                            effort: *effort,
                            budget: *budget,
                        }) =>
                {
                    return no(format!(
                        "{}'s place as a lead has changed since: set it by hand",
                        name(agent)
                    ));
                }
                TeamStep::Charter { from, .. }
                    if self.agents.get(&agent).map(|a| &a.charter) != Some(from) =>
                {
                    return no(format!(
                        "{}'s charter was rewritten since: revert the later change first",
                        name(agent)
                    ));
                }
                _ => {}
            }
            if let Some(op) = op_of(&undo) {
                team = team.apply(&op).map_err(|e| CannotRevert(e.to_string()))?;
            }
            steps.push(undo);
        }
        Budgets::in_force(&project.settings, &team)
            .check_team_leads()
            .map_err(|e| CannotRevert(e.to_string()))?;
        Ok(TeamChanged {
            action: None,
            signals: Vec::new(),
            why: String::new(),
            steps,
            reverts: Some(seq),
        })
    }

    pub(super) fn team_changed(
        &mut self,
        s: Stamp,
        change: &TeamChanged,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let by = match (change.reverts, change.action) {
            (Some(target), _) => {
                if s.by != Actor::Builder {
                    return Err((None, Corrupt::BuildersOnly));
                }
                let t = self
                    .team_history
                    .iter()
                    .find(|c| c.seq == target)
                    .ok_or((None, Corrupt::Unknown))?;
                if t.by == ChangedBy::Formed || t.reverted_by.is_some() {
                    return Err((None, Corrupt::NotRevertible(target)));
                }
                ChangedBy::Reverted
            }
            (None, Some(action)) => {
                let a = self
                    .actions
                    .get(&action)
                    .ok_or(unknown(Record::Action(action)))?;
                if !matches!(a.state, ActionState::Allowed | ActionState::Approved) {
                    return Err((Some(Record::Action(action)), Corrupt::Duplicate));
                }
                if a.decided.is_some() {
                    ChangedBy::Approved
                } else {
                    let signal = |q: &Seq| self.signals.iter().any(|g| g.seq == *q);
                    if change.signals.is_empty() || !change.signals.iter().all(signal) {
                        return Err((Some(Record::Action(action)), Corrupt::NotSignals));
                    }
                    ChangedBy::Chief
                }
            }
            (None, None) => return Err((None, Corrupt::Unknown)),
        };
        if change.steps.is_empty() {
            return Err((None, Corrupt::Unknown));
        }
        for step in &change.steps {
            self.replaced_as_stated(step)?;
            self.event(s, &step.event(), ch)?;
        }
        if let Some(target) = change.reverts
            && let Some(t) = self.team_history.iter_mut().find(|c| c.seq == target)
        {
            t.reverted_by = Some(s.seq);
        }
        let round = self.open_round();
        self.team_history.push(TeamChangeRecord {
            seq: s.seq,
            ends: s.seq,
            at: s.at,
            by,
            round,
            change: change.clone(),
            reverted_by: None,
        });
        ch.part(ProjectPart::Team);
        Ok(())
    }

    fn replaced_as_stated(&self, step: &TeamStep) -> Result<(), Fail> {
        let agent = step.agent();
        let record = Some(Record::Agent(agent));
        let team = &self
            .project
            .as_ref()
            .ok_or((None, Corrupt::NotCreated))?
            .team;
        let as_stated = match step {
            TeamStep::Move { from, .. } => team.parent(agent) == Some(*from),
            TeamStep::Promote {
                parent,
                worker_effort,
                ..
            } => {
                matches!(
                    team.position(agent),
                    Some(Position::Worker {
                        parent: p,
                        effort: e,
                        ..
                    }) if p == parent && e == worker_effort
                )
            }
            TeamStep::Demote { effort, budget, .. } => {
                team.position(agent)
                    == Some(&Position::TeamLead {
                        effort: *effort,
                        budget: *budget,
                    })
            }
            TeamStep::Charter { from, .. } => {
                self.agents.get(&agent).map(|a| &a.charter) == Some(from)
            }
            TeamStep::Join(_) | TeamStep::Retire { .. } | TeamStep::Reinstate { .. } => true,
        };
        if as_stated {
            Ok(())
        } else {
            Err((record, Corrupt::NotAsStated))
        }
    }

    pub(super) fn bare_team_step(&self, event: &ProjectEvent) -> Option<TeamStep> {
        let team = &self.project.as_ref()?.team;
        match event {
            ProjectEvent::AgentAdded(a) if matches!(a.position, Position::TeamLead { .. }) => {
                Some(TeamStep::Join(a.clone()))
            }
            ProjectEvent::Agent { agent, event } => {
                let agent = *agent;
                match event {
                    AgentEvent::Retired => Some(TeamStep::Retire { agent }),
                    AgentEvent::Moved { under } => Some(TeamStep::Move {
                        agent,
                        from: team.parent(agent)?,
                        to: *under,
                    }),
                    AgentEvent::Promoted { effort, budget } => match team.position(agent)? {
                        Position::Worker {
                            parent, effort: e, ..
                        } => Some(TeamStep::Promote {
                            agent,
                            parent: *parent,
                            worker_effort: *e,
                            effort: *effort,
                            budget: *budget,
                        }),
                        _ => None,
                    },
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub(super) fn bare_team_history(&mut self, s: Stamp, step: TeamStep) {
        if let Some(last) = self.team_history.last_mut()
            && last.change.action.is_none()
            && last.change.reverts.is_none()
            && last.ends.0 + 1 == s.seq.0
        {
            last.change.steps.push(step);
            last.ends = s.seq;
            return;
        }
        let formed = matches!(step, TeamStep::Join(_))
            && !self.team_history.iter().any(|c| {
                c.change
                    .steps
                    .iter()
                    .any(|st| matches!(st, TeamStep::Join(_)))
            });
        let round = self.open_round();
        self.team_history.push(TeamChangeRecord {
            seq: s.seq,
            ends: s.seq,
            at: s.at,
            by: if formed {
                ChangedBy::Formed
            } else {
                ChangedBy::Approved
            },
            round,
            change: TeamChanged {
                action: None,
                signals: Vec::new(),
                why: String::new(),
                steps: vec![step],
                reverts: None,
            },
            reverted_by: None,
        });
    }

    fn open_round(&self) -> Option<RoundNo> {
        self.latest_round()
            .filter(|r| r.state == RoundState::Open)
            .map(|r| r.round.number)
    }
}

fn op_of(step: &TeamStep) -> Option<TeamOp> {
    TeamOp::from_event(&step.event())
}

fn apply(team: &Team, step: &TeamStep) -> Result<Team, TeamError> {
    match op_of(step) {
        Some(op) => team.apply(&op),
        None => Ok(team.clone()),
    }
}

fn depth(team: &Team, agent: AgentId) -> usize {
    let mut n = 0;
    let mut at = agent;
    while let Some(p) = team.parent(at) {
        n += 1;
        at = p;
    }
    n
}
