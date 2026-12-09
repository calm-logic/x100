use std::collections::BTreeMap;

use crate::fold::records::RunRecord;
use crate::id::{AgentId, RunId};
use crate::run::Run;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LineageIndex {
    by_agent: BTreeMap<AgentId, Vec<RunId>>,
    by_parent: BTreeMap<RunId, Vec<RunId>>,
}

impl LineageIndex {
    pub(crate) fn of(runs: &BTreeMap<RunId, RunRecord>) -> Self {
        let mut opened: Vec<&RunRecord> = runs.values().collect();
        opened.sort_by_key(|r| r.opened_at);
        let mut index = Self::default();
        for r in opened {
            index.opened(&r.run);
        }
        index
    }

    pub(crate) fn opened(&mut self, run: &Run) {
        self.by_agent.entry(run.agent).or_default().push(run.id);
        if let Some(parent) = run.parent {
            self.by_parent.entry(parent).or_default().push(run.id);
        }
    }

    pub(crate) fn runs_of(&self, agent: AgentId) -> &[RunId] {
        self.by_agent.get(&agent).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn children_of(&self, run: RunId) -> &[RunId] {
        self.by_parent.get(&run).map_or(&[], Vec::as_slice)
    }
}
