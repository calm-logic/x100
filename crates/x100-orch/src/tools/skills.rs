use x100_core::event::Seq;
use x100_core::skill::{SkillChange, SkillName};
use x100_skills::Skills;

use super::{At, Plan, Refusal};

pub(crate) const SEARCH_DEFAULT: usize = 10;
pub(crate) const SEARCH_MAX: usize = 50;
pub(crate) const QUERY_WORDS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RecallPlan {
    LoadSkill { name: SkillName },
    SearchLog { query: String, limit: usize },
    ReadLog { from: Seq, to: u64 },
    CommitSkill { change: SkillChange },
}

fn plan(recall: RecallPlan) -> Plan {
    Plan {
        recall: Some(recall),
        ..Plan::default()
    }
}

fn query(text: &str) -> Result<(), Refusal> {
    if text.split_whitespace().next().is_none() {
        return Err("the query has no words".into());
    }
    Ok(())
}

pub(crate) fn load_skill(_at: &At, name: &SkillName) -> Result<Plan, Refusal> {
    Skills::validate_name(name).map_err(|e| e.to_string())?;
    Ok(plan(RecallPlan::LoadSkill { name: name.clone() }))
}

pub(crate) fn search_log(_at: &At, text: &str, limit: Option<u32>) -> Result<Plan, Refusal> {
    query(text)?;
    let limit = limit
        .map_or(SEARCH_DEFAULT, |l| l as usize)
        .clamp(1, SEARCH_MAX);
    Ok(plan(RecallPlan::SearchLog {
        query: text.to_owned(),
        limit,
    }))
}
