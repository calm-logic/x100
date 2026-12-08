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
        T::Schedule { when, .. } => match when {
            Schedule::Once { .. } => &rule::SCHEDULE_ONCE,
            Schedule::Every { every, .. } if every.get() < FAST => &rule::SCHEDULE_FAST,
            Schedule::Every { .. } => &rule::SCHEDULE_REPEATING,
        },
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
            if has_team_lead(state) {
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
        T::ProposeChange(Proposal::Skill { .. }) => &rule::ROUTINE,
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
        T::SetBudget { team_lead, budget } => return budget_rule(state, *team_lead, *budget),
        T::ReadSpec { .. }
        | T::ReadFile { .. }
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
        | T::Post { .. }
        | T::UpdateTask { .. }
        | T::SetTaskSize { .. }
        | T::WriteSpec { .. }
        | T::AddFile { .. }
        | T::SetPreview { .. }
        | T::LoadSkill { .. }
        | T::StopProcess { .. }
        | T::ReadLog { .. }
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

fn has_team_lead(state: &ProjectState) -> bool {
    state.project().is_some_and(|p| {
        p.team
            .members()
            .any(|(_, pos)| matches!(pos, Position::TeamLead { .. }))
    })
}

pub const CHIEF_CHANGES: usize = 3;

pub const CHIEF_TEAM_LEADS: usize = 6;

pub const CHIEF_SIGNALS: usize = 10;

pub const CHIEF_LEAST_BUDGET: Money = Money::from_dollars(1);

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
    if state.is_paused() {
        return Err(
            "the project is paused, and the project lead changes the team itself only while it \
             runs"
                .into(),
        );
    }
    let Some(open) = state.open_reflection() else {
        return Err("the project lead reshapes the team itself only from a reflection".into());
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
            "it cites {cited} signals, and a change the project lead makes itself cites at most \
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
            "it makes {} changes, and the project lead makes at most {CHIEF_CHANGES} at once itself",
            changes.len()
        ));
    }
    let team = &project.team;
    let team_lead_budget = |a: AgentId| match team.position(a) {
        Some(Position::TeamLead { budget, .. }) if !team.is_retired(a) => budget.micros(),
        _ => 0,
    };
    let mut retiring: BTreeSet<AgentId> = BTreeSet::new();
    let mut added: u64 = 0;
    let mut joining = 0;
    for change in changes {
        let budget = match change {
            TeamChange::AddTeamLead(team_lead) => team_lead.budget,
            TeamChange::Promote { budget, .. } => *budget,
            TeamChange::Retire { agent }
            | TeamChange::Fold {
                team_lead: agent, ..
            } => {
                retiring.insert(*agent);
                continue;
            }
            TeamChange::Charter { .. } => continue,
        };
        if budget < CHIEF_LEAST_BUDGET {
            return Err(format!(
                "a lead it adds would have {} millionths of a dollar, under the {} a lead the \
                 project lead adds itself is given at least",
                budget.micros(),
                CHIEF_LEAST_BUDGET.micros()
            ));
        }
        added = added.saturating_add(budget.micros());
        joining += 1;
    }
    let team_leads = team.team_lead_budgets().count();
    let leaving = retiring
        .iter()
        .filter(|a| {
            matches!(team.position(**a), Some(Position::TeamLead { .. })) && !team.is_retired(**a)
        })
        .count();
    let after = team_leads + joining - leaving;
    if after > CHIEF_TEAM_LEADS && after > team_leads {
        return Err(format!(
            "it would leave {after} leads, and the project lead takes the team past {CHIEF_TEAM_LEADS} leads \
             only with the builder"
        ));
    }
    if after == 0 && team_leads > 0 {
        return Err("it would leave the team with no lead".into());
    }
    let held: u64 = team
        .team_lead_budgets()
        .filter(|(a, _)| !retiring.contains(a))
        .map(|(_, b)| b.micros())
        .sum();
    let spent_by_gone: u64 = state
        .spend()
        .team_leads
        .iter()
        .filter(|(a, _)| {
            team.is_retired(**a) || (retiring.contains(a) && team_lead_budget(**a) > 0)
        })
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

fn budget_rule(state: &ProjectState, team_lead: AgentId, new: x100_core::money::Money) -> Matched {
    let Some(project) = state.project() else {
        return Matched::of(&rule::BUDGET_LOWERED);
    };
    let Some(Position::TeamLead { budget: now, .. }) = project.team.position(team_lead) else {
        return Matched::of(&rule::BUDGET_LOWERED);
    };
    if new <= *now {
        return Matched::of(&rule::BUDGET_LOWERED);
    }
    let others: u64 = project
        .team
        .team_lead_budgets()
        .filter(|(id, _)| *id != team_lead)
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
