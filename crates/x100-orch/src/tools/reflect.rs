use x100_core::event::Seq;
use x100_core::skill::SkillChange;
use x100_core::tool::Proposal;

use super::skills::RecallPlan;
use super::{At, Plan, Refusal};

pub(crate) const READ_LOG_MAX: u64 = 200;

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
            x100_skills::validate_name(name).map_err(|e| e.to_string())?;
            if body.trim().is_empty() {
                return Err("the skill is empty".into());
            }
        }
    }
    Ok(())
}
