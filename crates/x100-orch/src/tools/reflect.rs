//! The CEO's reflection tools: `read_log` and `propose_change`. The planner checks what the folded
//! state decides. Reading the log, writing a note or a skill, and building an eval set need the
//! store and the repositories, so the plan names that work and the desk does it: a correction or
//! a change committed directly through [`crate::recall`], a trial through [`crate::lab`].
//!
//! The project's "trial before commit" setting decides what a skill change or a compaction does:
//! off, it is committed at once, as a commit and an event; on, it is tried in the lab first. A
//! correction of a note against the log is never put on trial. A team change is one event. The
//! gate holds it for the builder, unless the project lets the chief reshape its team and the
//! change comes from a reflection; either way the limits here apply.

use std::collections::BTreeMap;

use x100_core::agent::Position;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::id::AgentId;
use x100_core::ledger::Budgets;
use x100_core::memory::{NoteName, SkillScope};
use x100_core::party::{Actor, Party};
use x100_core::team::{Team, TeamChange, TeamChanged, TeamOp, TeamStep};
use x100_core::tool::Proposal;
use x100_core::trial::{EvalSet, TrialChange};

use super::memory::MemoryPlan;
use super::{At, Plan, Refusal, who};
use crate::ids::new_id;

/// The most events one `read_log` call returns.
pub(crate) const READ_LOG_MAX: u64 = 200;

/// The longest charter a team change may write, in characters. A charter is read in every start
/// pack of its agent, so one that grows without limit costs every turn.
pub(crate) const CHARTER_CHARS: usize = 2_000;

/// A change to try in the lab, which the desk hands to [`crate::lab`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrialPlan {
    pub change: TrialChange,
    pub eval: EvalSet,
}

fn memory(memory: MemoryPlan) -> Plan {
    Plan {
        memory: Some(memory),
        ..Plan::default()
    }
}

fn need_code_dir(at: &At) -> Result<(), Refusal> {
    match at.project.code_dir {
        Some(_) => Ok(()),
        None => Err("memory and skills start when the project is set up".into()),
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
    Ok(memory(MemoryPlan::ReadLog {
        from,
        to: to.map_or(last, |t| t.0.min(last)),
    }))
}

pub(crate) fn propose(at: &At, proposal: &Proposal) -> Result<Plan, Refusal> {
    cites(at, proposal.signals())?;
    match proposal {
        Proposal::Correction {
            agent,
            note,
            body,
            sources,
            ..
        } => correction(at, *agent, note, body, sources),
        Proposal::Trial { change, eval, .. } => {
            need_code_dir(at)?;
            check_change(at, change)?;
            if at.project.settings.trial_before_commit {
                Ok(Plan {
                    trial: Some(TrialPlan {
                        change: change.clone(),
                        eval: eval.clone(),
                    }),
                    ..Plan::default()
                })
            } else {
                Ok(memory(MemoryPlan::Commit {
                    change: change.clone(),
                }))
            }
        }
        Proposal::Team {
            changes,
            telemetry,
            signals,
            ..
        } => team(at, changes, telemetry, signals),
    }
}

/// Each cited event must have made a signal, and a reflection that was given signals must cite
/// the ones behind each proposal, so the builder can see why it was made.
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

fn correction(
    at: &At,
    agent: AgentId,
    note: &NoteName,
    body: &str,
    sources: &[Seq],
) -> Result<Plan, Refusal> {
    need_code_dir(at)?;
    at.live_agent(agent)?;
    let note = x100_memory::Memory::note_name(note).map_err(|e| e.to_string())?;
    if body.trim().is_empty() {
        return Err("the corrected note is empty".into());
    }
    if sources.is_empty() {
        return Err(
            "a correction cites the events that show the note wrong: name them in `sources`".into(),
        );
    }
    let last = at.state.seq().map_or(0, |s| s.0);
    if let Some(bad) = sources.iter().find(|s| s.0 == 0 || s.0 > last) {
        return Err(format!("event {} is not in the log", bad.0));
    }
    Ok(memory(MemoryPlan::Correct {
        agent,
        note,
        body: body.to_owned(),
        sources: sources.to_vec(),
    }))
}

/// What the state alone can say of a change. Whether a skill exists is the repository's to say.
fn check_change(at: &At, change: &TrialChange) -> Result<(), Refusal> {
    match change {
        TrialChange::EditSkill { skill, body } | TrialChange::NewSkill { skill, body } => {
            if let SkillScope::Agent(owner) = skill.scope {
                at.live_agent(owner)?;
            }
            if body.trim().is_empty() {
                return Err("the skill is empty".into());
            }
        }
        TrialChange::CompactMemory { agent, notes } => {
            at.live_agent(*agent)?;
            if notes.is_empty() {
                return Err(
                    "a compaction names every note the memory keeps: it cannot keep none".into(),
                );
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
                if !at.project.is_initialized() {
                    return Err(super::setup::uninitialized(at));
                }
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
                        "the team has a lead {} already: a new lead takes a role of its own",
                        lead.role
                    ));
                }
                charter_fits(&lead.charter)?;
                let driver = super::team::validate_driver(at, lead.driver.as_ref())?;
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
                        driver,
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
                    return Err("the chief's charter is the builder's, not a team change".into());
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
        return Err("the chief is not retired".into());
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
