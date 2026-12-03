//! The chief's team in hierarchy order, followed by idle agents.
use x100_core::agent::AgentState;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;

pub struct TeamRow {
    pub agent: AgentId,
    pub depth: usize,
    pub idle: bool,
}

pub fn hierarchy(project: &ProjectState, expanded: bool) -> (Vec<TeamRow>, bool) {
    let Some(root) = project.project() else {
        return (Vec::new(), false);
    };
    let mut pending = vec![(root.ceo, 0)];
    let mut working = Vec::new();
    let mut idle = Vec::new();
    while let Some((id, depth)) = pending.pop() {
        let Some(agent) = project.agent(id) else {
            continue;
        };
        let mut children = project.children(id);
        children.sort_by_key(|id| project.agent(*id).map(|a| (a.joined, &a.role, a.id)));
        pending.extend(children.into_iter().rev().map(|child| (child, depth + 1)));
        let row = TeamRow {
            agent: id,
            depth,
            idle: agent.state == AgentState::Idle,
        };
        match agent.state {
            AgentState::Working | AgentState::Waiting(_) => working.push(row),
            AgentState::Idle => {
                let latest = agent
                    .drivers
                    .iter()
                    .filter_map(|id| project.driver(*id))
                    .map(|d| d.ended.unwrap_or(d.started))
                    .max();
                idle.push((latest, row));
            }
            _ => {}
        }
    }
    idle.sort_by_key(|(latest, _)| std::cmp::Reverse(*latest));
    let more = idle.len() > 1;
    working.extend(
        idle.into_iter()
            .take(if expanded { usize::MAX } else { 1 })
            .map(|(_, row)| row),
    );
    (working, more)
}
