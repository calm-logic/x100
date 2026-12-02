//! The history of the team: every change to its shape after the chief was created, as the log
//! records it, and what undoing one would take.
//!
//! Since R3 a change is one [`ProjectEvent::TeamChanged`]. Before it, `form_team` and an approved
//! team change were bare agent events, appended together; the history takes each run of adjacent
//! ones as one change, so an older project shows its first team and its approved changes too.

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

/// Who made a change to the team.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangedBy {
    /// The chief's first team, with `form_team`. It is not reverted.
    Formed,
    /// The builder approved the chief's proposal.
    Approved,
    /// The chief, by the project's setting, from a reflection.
    Chief,
    /// The builder reverted an earlier change.
    Reverted,
}

/// One change in the history of the team.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamChangeRecord {
    /// The event that made it, by which it is reverted. For a change from before R3, the first
    /// of its events.
    pub seq: Seq,
    /// The last of its events: itself since R3, the last of the run before.
    pub ends: Seq,
    pub at: Timestamp,
    pub by: ChangedBy,
    /// The round of the objective that was open when it was made. It takes effect at once, so
    /// the rest of that round runs with it.
    pub round: Option<RoundNo>,
    pub change: TeamChanged,
    /// The revert that undid it.
    pub reverted_by: Option<Seq>,
}

/// Why a change cannot be reverted now, in words the builder can act on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct CannotRevert(pub String);

impl ProjectState {
    /// Every change to the team, oldest first.
    pub fn team_history(&self) -> &[TeamChangeRecord] {
        &self.team_history
    }

    pub fn team_change(&self, seq: Seq) -> Option<&TeamChangeRecord> {
        self.team_history.iter().find(|c| c.seq == seq)
    }

    /// Whether `agent` holds work: an open or queued task, a state other than idle or planned, or
    /// a merge of a task it accepted still on its way into its branch (R7). Such an agent is not
    /// retired or demoted, since it would lose its task or the work coming to it.
    pub fn holds_work(&self, agent: AgentId) -> bool {
        self.agents.get(&agent).is_some_and(|a| {
            !a.open_tasks.is_empty()
                || !a.queued.is_empty()
                || !matches!(a.state, AgentState::Idle | AgentState::Planned)
        }) || self.merging_into(agent).is_some()
    }

    /// A task `agent` delegated whose merge into its branch has not landed: it waits for its
    /// review, or is landing.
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

    /// The last revert in the chain that starts at change `seq`: the revert of it, the revert of
    /// that, and so on. Reverting it is how the builder changes the team back again. `seq` itself
    /// if it was never reverted.
    pub fn last_revert(&self, seq: Seq) -> Seq {
        let mut at = seq;
        while let Some(by) = self.team_change(at).and_then(|c| c.reverted_by) {
            at = by;
        }
        at
    }

    /// The change that undoes change `seq`, on the team as it is now: each of its steps undone,
    /// last first. It is refused whole when the team has moved on from what the change left:
    /// an agent it touched is at work, has moved, or has had its charter rewritten since, or
    /// the leads' budgets would pass the project's. A lead it added goes with the idle workers
    /// it has taken on since.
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
        // A stop keeps its agent's work for the builder's start again, which would find the agent
        // retired or demoted under it.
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
                    // Workers a lead took on since it joined or came back go with it, deepest
                    // first, if none of them is at work.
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
                        != Some(&Position::Lead {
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
            .check_leads()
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
                // Only while its action is being carried out, so one proposal changes the team
                // once at most, whatever a restart does.
                if !matches!(a.state, ActionState::Allowed | ActionState::Approved) {
                    return Err((Some(Record::Action(action)), Corrupt::Duplicate));
                }
                if a.decided.is_some() {
                    ChangedBy::Approved
                } else {
                    // As the gate requires, so a later build's planner cannot record a reason
                    // the chief was never given.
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

    /// A step's record of what it replaced must be what the log has, so a revert worked out from
    /// it restores what was there.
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
                    == Some(&Position::Lead {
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

    /// The step an older log's bare event stands for, read before it is applied: a lead joining
    /// (from `form_team` or an approved change), a worker moved or promoted, or an agent retired.
    pub(super) fn bare_team_step(&self, event: &ProjectEvent) -> Option<TeamStep> {
        let team = &self.project.as_ref()?.team;
        match event {
            ProjectEvent::AgentAdded(a) if matches!(a.position, Position::Lead { .. }) => {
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

    /// Adds an older log's bare step to the history: to the change just before it if that one
    /// ended at the event before this, since one change's events were appended together.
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
        // The first leads ever to join are the first team.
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

/// The change to the team's shape a step makes. A charter is not part of the shape.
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
