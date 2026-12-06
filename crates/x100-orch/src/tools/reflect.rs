use std::collections::BTreeMap;

use x100_core::agent::Position;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::id::AgentId;
use x100_core::ledger::Budgets;
use x100_core::party::{Actor, Party};
use x100_core::skill::SkillChange;
use x100_core::team::{Team, TeamChange, TeamChanged, TeamOp, TeamStep};
use x100_core::tool::Proposal;
use x100_skills::Skills;

use super::skills::RecallPlan;
use super::{At, Plan, Refusal, who};
use crate::ids::new_id;

pub(crate) const READ_LOG_MAX: u64 = 200;

pub(crate) const CHARTER_CHARS: usize = 2_000;

fn recall(recall: RecallPlan) -> Plan {
    Plan {
        recall: Some(recall),
        ..Plan::default()
    }
}

pub(crate) fn read_log(at: &At, from: Seq, to: Option<Seq>) -> Result<Plan, Refusal> {
    let last = at.state.seq().map_or(0, |s| s.0);
    if from.0 == 0 || from.0 > last {
        return Err(format!(
            "the log runs from event 1 to event {last}: start within it"
        ));
    }
    if let Some(to) = to
        && to.0 < from.0
    {
        return Err("`to` comes before `from`".into());
    }
    Ok(recall(RecallPlan::ReadLog {
        from,
        to: to.map_or(last, |t| t.0.min(last)),
    }))
}

pub(crate) fn propose(at: &At, proposal: &Proposal) -> Result<Plan, Refusal> {
    cites(at, proposal.signals())?;
    match proposal {
        Proposal::Skill { change, .. } => {
            check_change(change)?;
            Ok(recall(RecallPlan::CommitSkill {
                change: change.clone(),
            }))
        }
        Proposal::Team {
            changes,
            telemetry,
            signals,
            ..
        } => team(at, changes, telemetry, signals),
    }
}

fn cites(at: &At, signals: &[Seq]) -> Result<(), Refusal> {
    if let Some(bad) = signals
        .iter()
        .find(|q| !at.state.signals().iter().any(|g| g.seq == **q))
    {
        return Err(format!(
            "event {} made no signal: cite in `signals` the event numbers your reflection task \
             lists",
            bad.0
        ));
    }
    let given = at.state.open_reflection().is_some_and(|r| r.signals > 0);
    if given && signals.is_empty() {
        return Err(
            "name in `signals` the events of the signals that prompted this change, from those \
             your reflection task lists"
                .into(),
        );
    }
    Ok(())
}

fn check_change(change: &SkillChange) -> Result<(), Refusal> {
    match change {
        SkillChange::EditSkill { name, body } | SkillChange::NewSkill { name, body } => {
            Skills::validate_name(name).map_err(|e| e.to_string())?;
            if body.trim().is_empty() {
                return Err("the skill is empty".into());
            }
        }
    }
    Ok(())
}

/// A team change: each step checked against the team as the steps before it leave it, and the
/// one event that carries it out, appended whole. The gate decides whether that waits for the
/// builder or, under the project's setting, is the chief's to apply now; either way it is
/// checked here against the same limits.
fn team(
    at: &At,
    changes: &[TeamChange],
    telemetry: &str,
    signals: &[Seq],
) -> Result<Plan, Refusal> {
    if changes.is_empty() {
        return Err("a team change needs at least one change".into());
    }
    if telemetry.trim().is_empty() {
        return Err(
            "a team change carries the telemetry that prompted it: what the log shows, with \
             numbers"
                .into(),
        );
    }
    let mut team = at.project.team.clone();
    let mut charters: BTreeMap<AgentId, String> = BTreeMap::new();
    let mut joined: BTreeMap<AgentId, &str> = BTreeMap::new();
    let mut steps = Vec::new();
    let mut outlines = Vec::new();
    for change in changes {
        match change {
            TeamChange::AddLead(lead) => {
                // Asked here so the chief hears what is missing now, not when the builder
                // approves a change the log would refuse.
                if lead.role.trim().is_empty() {
                    return Err("every lead needs a role".into());
                }
                // The plan runs again when the builder approves, so a proposal made twice, as a
                // turn played again after a restart makes it, adds its lead once.
                let role_of = |a: AgentId| {
                    joined
                        .get(&a)
                        .copied()
                        .or_else(|| at.state.agent(a).map(|r| r.role.as_str()))
                };
                if team
                    .lead_budgets()
                    .any(|(a, _)| role_of(a) == Some(lead.role.as_str()))
                {
                    return Err(format!(
                        "the team has a team lead {} already: a new team lead takes a role of its own",
                        lead.role
                    ));
                }
                charter_fits(&lead.charter)?;
                let id = new_id(at.ctx.clock, AgentId::new);
                joined.insert(id, lead.role.as_str());
                let appearance = at.child_look(&outlines);
                outlines.push(appearance.outline);
                push(
                    &mut team,
                    &mut steps,
                    TeamStep::Join(x100_core::agent::Agent {
                        id,
                        role: lead.role.clone(),
                        charter: lead.charter.clone(),
                        position: Position::Lead {
                            effort: lead.effort,
                            budget: lead.budget,
                        },
                        appearance,
                        max_concurrency: 1,
                    }),
                )?;
            }
            TeamChange::Promote {
                worker,
                effort,
                budget,
            } => {
                let Some(Position::Worker {
                    parent,
                    effort: worker_effort,
                    ..
                }) = team.position(*worker).cloned()
                else {
                    return Err(format!(
                        "{} is not a worker",
                        who(at.state, Party::Agent(*worker))
                    ));
                };
                push(
                    &mut team,
                    &mut steps,
                    TeamStep::Promote {
                        agent: *worker,
                        parent,
                        worker_effort,
                        effort: *effort,
                        budget: *budget,
                    },
                )?;
            }
            TeamChange::Retire { agent } => {
                retirable(at, *agent)?;
                push(&mut team, &mut steps, TeamStep::Retire { agent: *agent })?;
            }
            TeamChange::Fold { lead, into } => {
                retirable(at, *lead)?;
                // Folding into the chief would hand it workers, and the chief runs no workers.
                if !matches!(team.position(*into), Some(Position::Lead { .. })) {
                    return Err(format!(
                        "a lead's workers fold into another lead, and {} is not a lead",
                        who(at.state, Party::Agent(*into))
                    ));
                }
                let workers: Vec<AgentId> = team
                    .children(*lead)
                    .filter(|w| !team.is_retired(*w))
                    .collect();
                for w in workers {
                    not_stopped(at, w)?;
                    push(
                        &mut team,
                        &mut steps,
                        TeamStep::Move {
                            agent: w,
                            from: *lead,
                            to: *into,
                        },
                    )?;
                }
                push(&mut team, &mut steps, TeamStep::Retire { agent: *lead })?;
            }
            TeamChange::Charter { agent, charter } => {
                let a = at.live_agent(*agent)?;
                if *agent == at.project.team.ceo() {
                    return Err(
                        "the project lead's charter is the builder's, not a team change".into(),
                    );
                }
                if charter.trim().is_empty() {
                    return Err("a charter says what the agent is for: it cannot be empty".into());
                }
                charter_fits(charter)?;
                let from = charters
                    .get(agent)
                    .cloned()
                    .unwrap_or_else(|| a.charter.clone());
                if from == *charter {
                    return Err(format!(
                        "{}'s charter already reads so",
                        who(at.state, Party::Agent(*agent))
                    ));
                }
                charters.insert(*agent, charter.clone());
                push(
                    &mut team,
                    &mut steps,
                    TeamStep::Charter {
                        agent: *agent,
                        from,
                        to: charter.clone(),
                    },
                )?;
            }
        }
    }
    Budgets::in_force(&at.project.settings, &team)
        .check_leads()
        .map_err(|e| e.to_string())?;
    let changed = TeamChanged {
        action: Some(at.ctx.action),
        signals: signals.to_vec(),
        why: telemetry.to_owned(),
        steps,
        reverts: None,
    };
    Ok(Plan {
        events: vec![(Actor::Agent(at.id()), ProjectEvent::TeamChanged(changed))],
        ..Plan::default()
    })
}

fn charter_fits(charter: &str) -> Result<(), Refusal> {
    let n = charter.chars().count();
    if n > CHARTER_CHARS {
        return Err(format!(
            "a charter is at most {CHARTER_CHARS} characters, and this one has {n}"
        ));
    }
    Ok(())
}

/// Checks `step` against the team as the steps before it leave it, and keeps it.
fn push(team: &mut Team, steps: &mut Vec<TeamStep>, step: TeamStep) -> Result<(), Refusal> {
    if let Some(op) = TeamOp::from_event(&step.event()) {
        *team = team.apply(&op).map_err(|e| e.to_string())?;
    }
    steps.push(step);
    Ok(())
}

/// An agent is retired only between tasks: one at work would lose its task.
fn retirable(at: &At, agent: AgentId) -> Result<(), Refusal> {
    at.live_agent(agent)?;
    if at.project.team.ceo() == agent {
        return Err("the project lead is not retired".into());
    }
    not_stopped(at, agent)?;
    if at.state.holds_work(agent) {
        return Err(format!(
            "{agent} is at work: it can be retired once its tasks are done"
        ));
    }
    Ok(())
}

/// A stop keeps its agent's work for the builder's start again, so the team change waits until
/// that agent is started again and its work is done.
fn not_stopped(at: &At, agent: AgentId) -> Result<(), Refusal> {
    match at.state.stop_holding(agent) {
        Some(_) => Err(format!(
            "{} is stopped by the builder: start it again, and change the team once its work is \
             done",
            who(at.state, Party::Agent(agent))
        )),
        None => Ok(()),
    }
}
