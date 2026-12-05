//! Which row of the table a daemon tool call falls under.
//!
//! The match over [`ToolCall`] has no wildcard on purpose: a new tool does not compile until
//! someone decides its row.

use std::time::Duration;

use std::collections::BTreeSet;
use x100_core::agent::Position;
use x100_core::effort::Effort;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;
use x100_core::job::Schedule;
use x100_core::money::Money;

use x100_core::event::Seq;
use x100_core::fold::ChangedBy;
use x100_core::team::TeamChange;
use x100_core::tool::{Delegatee, Proposal, ToolCall};

use crate::command::{self, Reading};
use crate::rule::{self, Matched, Rule};

/// A job that repeats faster than this is High risk.
const FAST: Duration = Duration::from_secs(10 * 60);

pub fn rule(
    state: &ProjectState,
    _agent: AgentId,
    call: &ToolCall,
    workspace: Option<&str>,
) -> Matched {
    use ToolCall as T;
    let row: &'static Rule = match call {
        T::Delegate { to, effort, .. } => {
            let reaches_max = *effort == Effort::Max
                || matches!(to, Delegatee::NewWorker { effort: Some(r), .. } if r.max() == Effort::Max);
            if reaches_max {
                &rule::DELEGATE_MAX
            } else {
                &rule::DELEGATE
            }
        }
        // Either kind of job costs money each time it fires.
        T::Schedule { when, .. } => match when {
            Schedule::Once { .. } => &rule::SCHEDULE_ONCE,
            Schedule::Every { every, .. } if every.get() < FAST => &rule::SCHEDULE_FAST,
            Schedule::Every { .. } => &rule::SCHEDULE_REPEATING,
        },
        // A command row outranks the port: a deploy is a deploy whether or not it serves.
        T::StartProcess { command, port, .. } => {
            return match command::read(command, workspace) {
                Reading::Matched(m) => m,
                Reading::Unknown | Reading::Ordinary => match port {
                    Some(port) => Matched::because(
                        &rule::START_PROCESS_EXPOSED,
                        format!("port {port} inside, opened on 127.0.0.1"),
                    ),
                    None => Matched::of(&rule::START_PROCESS),
                },
            };
        }
        T::FormTeam { .. } => {
            if has_lead(state) {
                &rule::TEAM_CHANGE
            } else {
                &rule::FORM_FIRST
            }
        }
        T::ProposeChange(Proposal::Team {
            changes, signals, ..
        }) => {
            return match chief_reshapes(state, changes, signals) {
                Ok(()) => Matched::of(&rule::TEAM_CHANGE_CHIEF),
                Err(why) => Matched::because(&rule::TEAM_CHANGE, why),
            };
        }
        T::ProposeChange(Proposal::Memory { .. } | Proposal::Correction { .. }) => &rule::ROUTINE,
        T::SetEffort { agent, range } => {
            let raised = state
                .project()
                .and_then(|p| p.team.effort(*agent))
                .is_some_and(|now| range.max() > now.max() || range.min() > now.min());
            if raised {
                &rule::EFFORT_RAISED
            } else {
                &rule::EFFORT_LOWERED
            }
        }
        T::SetBudget { lead, budget } => return budget_rule(state, *lead, *budget),
        T::ReadSpec { .. }
        | T::ReadFile { .. }
        | T::ReadNote { .. }
        | T::SearchNotes { .. }
        | T::SearchLog { .. }
        | T::Thread { .. }
        | T::ListSecrets {}
        | T::ListSpecDocs {}
        | T::SearchTasks { .. }
        | T::ReadTask { .. }
        | T::ReadMergeRequest { .. }
        | T::ReadSpecDoc { .. }
        | T::ListCodebases {}
        | T::ListEnvironments {}
        | T::Environments {} => &rule::RECALL,
        T::EnvHttp(_) => &rule::ENV_HTTP_UNBOUND,
        T::ClassifyBatch { .. } => &rule::CLASSIFY_BATCH,
        T::ListIntegrations {} => &rule::LIST_INTEGRATIONS,
        T::RecordEvidence { .. } => &rule::RECORD_EVIDENCE,
        T::RequestAccess { .. } => &rule::REQUEST_ACCESS,
        T::LinkProject { .. } => &rule::LINK_PROJECT,
        T::UpsertHomebox { .. } => &rule::UPSERT_HOMEBOX,
        T::UpdateProjectSettings {
            remote_repo: Some(true),
            ..
        } => &rule::REMOTE_REPO_ENABLE,
        // Pushing to a repository x100 has not made yet means making it first.
        T::Deploy { .. } => match state.project() {
            Some(p) if p.homebox.is_some() || p.repository.is_some() => &rule::DEPLOY,
            _ => &rule::DEPLOY_PUBLISH,
        },
        T::CreateWorker { effort, .. } => {
            if effort.is_some_and(|r| r.max() == Effort::Max) {
                &rule::DELEGATE_MAX
            } else {
                &rule::ROUTINE
            }
        }
        T::Review { .. }
        | T::Report { .. }
        | T::Message { .. }
        | T::Wait { .. }
        | T::CancelJob { .. }
        | T::RaiseTask { .. }
        | T::CancelTask { .. }
        | T::ReassignTask { .. }
        | T::StartTask { .. }
        | T::Comment { .. }
        | T::UpdateTask { .. }
        | T::SetTaskSize { .. }
        | T::WriteSpec { .. }
        | T::AddFile { .. }
        | T::SetPreview { .. }
        | T::LoadSkill { .. }
        | T::StopProcess { .. }
        | T::Remember { .. }
        | T::ScratchWrite { .. }
        | T::ScratchUpdate { .. }
        | T::ScratchPrune { .. }
        | T::Promote { .. }
        | T::ReadLog { .. }
        | T::ReadMemories { .. }
        | T::SetUpProject { .. }
        | T::InitializeProject {}
        | T::UpdateProjectSettings { .. }
        | T::WriteSpecDoc { .. }
        | T::DeleteSpecDoc { .. }
        | T::UpsertSpec { .. }
        | T::DeleteSpec { .. }
        | T::ReorderSpecs { .. }
        | T::AddCodebase { .. }
        | T::UpsertEnvironment { .. }
        | T::AddEvidence { .. } => &rule::ROUTINE,
    };
    Matched::of(row)
}

/// Whether the project has ever had a lead, retired or not: after the first team, every change
/// to the team is held.
fn has_lead(state: &ProjectState) -> bool {
    state.project().is_some_and(|p| {
        p.team
            .members()
            .any(|(_, pos)| matches!(pos, Position::Lead { .. }))
    })
}

/// The most changes one proposal the chief applies itself may make. A plateau's fix is a role
/// or two and a charter; a larger reshaping goes to the builder.
pub const CHIEF_CHANGES: usize = 3;

/// The most leads the chief may reach by its own changes.
pub const CHIEF_LEADS: usize = 6;

/// The most distinct signals a change the chief applies itself may cite. The history shows each
/// in words as the change's reason, and a fix for a plateau rests on a few; a change that cites
/// more goes to the builder.
pub const CHIEF_SIGNALS: usize = 10;

/// The least budget of a lead the chief adds or promotes itself, so that money bounds how many it
/// adds: a lead with less cannot finish a task on a real model.
pub const CHIEF_LEAST_BUDGET: Money = Money::from_dollars(1);

/// Whether the chief may apply this team change itself, or why it goes to the builder. Every
/// condition is here, so a new one is one more check.
///
/// The project's setting allows it only while the project is not paused, from an open
/// reflection, citing only signals that reflection was given, once per reflection, so the team
/// changes no faster than reflections start, and they need new signals. One cited number that is no such signal holds the whole
/// change: applied, it would record a reason the chief was never given. The change is small (at
/// most [`CHIEF_CHANGES`] changes and [`CHIEF_SIGNALS`] cited signals, no more than
/// [`CHIEF_LEADS`] leads, never no lead where there was one), and a new lead's budget is at least
/// [`CHIEF_LEAST_BUDGET`] and comes from money no lead holds and no retired lead spent, so
/// retiring a lead that ran out and adding another is not a way round its budget. A change
/// outside these is held for the builder, who may still approve it.
fn chief_reshapes(
    state: &ProjectState,
    changes: &[TeamChange],
    signals: &[Seq],
) -> Result<(), String> {
    let Some(project) = state.project() else {
        return Err("the project is not created".into());
    };
    if !project.settings.reflection.reshape_team {
        return Err("the project's setting leaves team changes to the builder".into());
    }
    // A turn running when the pause landed is left to end, so its call can still come in.
    if state.is_paused() {
        return Err(
            "the project is paused, and the chief changes the team itself only while it \
             runs"
                .into(),
        );
    }
    let Some(open) = state.open_reflection() else {
        return Err("the chief reshapes the team itself only from a reflection".into());
    };
    if signals.is_empty() {
        return Err("it cites none of the signals its reflection was given".into());
    }
    let given: BTreeSet<Seq> = state
        .signals_after(open.after)
        .map(|g| g.seq)
        .filter(|q| *q < open.seq)
        .collect();
    if let Some(q) = signals.iter().find(|q| !given.contains(q)) {
        return Err(format!(
            "event {} is not one of the signals its reflection was given",
            q.0
        ));
    }
    let cited = signals.iter().collect::<BTreeSet<_>>().len();
    if cited > CHIEF_SIGNALS {
        return Err(format!(
            "it cites {cited} signals, and a change the chief makes itself cites at most \
             {CHIEF_SIGNALS}"
        ));
    }
    if state
        .team_history()
        .iter()
        .any(|c| c.by == ChangedBy::Chief && c.seq > open.seq)
    {
        return Err("this reflection has changed the team already".into());
    }
    if changes.len() > CHIEF_CHANGES {
        return Err(format!(
            "it makes {} changes, and the chief makes at most {CHIEF_CHANGES} at once itself",
            changes.len()
        ));
    }
    let team = &project.team;
    let lead_budget = |a: AgentId| match team.position(a) {
        Some(Position::Lead { budget, .. }) if !team.is_retired(a) => budget.micros(),
        _ => 0,
    };
    let mut retiring: BTreeSet<AgentId> = BTreeSet::new();
    let mut added: u64 = 0;
    let mut joining = 0;
    for change in changes {
        let budget = match change {
            TeamChange::AddLead(lead) => lead.budget,
            TeamChange::Promote { budget, .. } => *budget,
            TeamChange::Retire { agent } | TeamChange::Fold { lead: agent, .. } => {
                retiring.insert(*agent);
                continue;
            }
            TeamChange::Charter { .. } => continue,
        };
        if budget < CHIEF_LEAST_BUDGET {
            return Err(format!(
                "a lead it adds would have {} millionths of a dollar, under the {} a lead the \
                 chief adds itself is given at least",
                budget.micros(),
                CHIEF_LEAST_BUDGET.micros()
            ));
        }
        added = added.saturating_add(budget.micros());
        joining += 1;
    }
    let leads = team.lead_budgets().count();
    let leaving = retiring
        .iter()
        .filter(|a| {
            matches!(team.position(**a), Some(Position::Lead { .. })) && !team.is_retired(**a)
        })
        .count();
    let after = leads + joining - leaving;
    if after > CHIEF_LEADS && after > leads {
        return Err(format!(
            "it would leave {after} leads, and the chief takes the team past {CHIEF_LEADS} leads \
             only with the builder"
        ));
    }
    if after == 0 && leads > 0 {
        return Err("it would leave the team with no lead".into());
    }
    let held: u64 = team
        .lead_budgets()
        .filter(|(a, _)| !retiring.contains(a))
        .map(|(_, b)| b.micros())
        .sum();
    let spent_by_gone: u64 = state
        .spend()
        .leads
        .iter()
        .filter(|(a, _)| team.is_retired(**a) || (retiring.contains(a) && lead_budget(**a) > 0))
        .map(|(_, m)| m.micros())
        .sum();
    let total = project.settings.budget.micros();
    if held.saturating_add(added).saturating_add(spent_by_gone) > total {
        return Err(format!(
            "its new budgets would come from money a lead holds or a retired lead spent: \
             {held} held by leads, {spent_by_gone} spent by leads that are gone, {added} new, of \
             {total} millionths of a dollar"
        ));
    }
    Ok(())
}

fn budget_rule(state: &ProjectState, lead: AgentId, new: x100_core::money::Money) -> Matched {
    let Some(project) = state.project() else {
        return Matched::of(&rule::BUDGET_LOWERED);
    };
    let Some(Position::Lead { budget: now, .. }) = project.team.position(lead) else {
        return Matched::of(&rule::BUDGET_LOWERED);
    };
    if new <= *now {
        return Matched::of(&rule::BUDGET_LOWERED);
    }
    let others: u64 = project
        .team
        .lead_budgets()
        .filter(|(id, _)| *id != lead)
        .map(|(_, b)| b.micros())
        .sum();
    let total = others.saturating_add(new.micros());
    let detail = format!(
        "from {} to {} millionths of a dollar",
        now.micros(),
        new.micros()
    );
    if total > project.settings.budget.micros() {
        Matched::because(&rule::BUDGET_OVER_PROJECT, detail)
    } else {
        Matched::because(&rule::BUDGET_RAISED, detail)
    }
}
