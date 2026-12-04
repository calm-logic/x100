//! The chief's team in hierarchy order, followed by idle agents.
use x100_core::agent::AgentState;
use x100_core::fold::ProjectState;
use x100_core::id::AgentId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
        // A lead the chief has named and not yet given work is not working; it is listed with the
        // idle ones, last, since no driver has used it.
        let row = TeamRow {
            agent: id,
            depth,
            idle: matches!(agent.state, AgentState::Idle | AgentState::Planned),
        };
        match agent.state {
            AgentState::Working | AgentState::Waiting(_) => working.push(row),
            AgentState::Idle | AgentState::Planned => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chief_table_indents_the_team_and_expands_the_idle_agents() {
        let fixture = x100_core::testing::fernleaf();
        for end in (1..=fixture.log.len()).rev() {
            let project = ProjectState::fold(&fixture.log[..end]).unwrap();
            let (expanded, more) = hierarchy(&project, true);
            if !more || !expanded.iter().any(|r| !r.idle && r.depth >= 2) {
                continue;
            }
            let (short, more) = hierarchy(&project, false);
            assert!(more);
            let idle = expanded.iter().filter(|r| r.idle).collect::<Vec<_>>();
            assert!(idle.len() >= 2);
            assert_eq!(short.last().unwrap().agent, idle[0].agent);
            assert_eq!(short.iter().filter(|r| r.idle).count(), 1);
            for row in &expanded {
                assert_eq!(row.depth + 1, project.trail(row.agent).len());
            }
            let last_use = |r: &TeamRow| {
                project
                    .agent(r.agent)
                    .unwrap()
                    .drivers
                    .iter()
                    .filter_map(|id| project.driver(*id))
                    .map(|d| d.ended.unwrap_or(d.started))
                    .max()
            };
            assert!(
                idle.windows(2)
                    .all(|pair| last_use(pair[0]) >= last_use(pair[1]))
            );
            return;
        }
        panic!("fixture needs working grandchildren and at least two idle agents");
    }
}
