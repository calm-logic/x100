use serde::{Deserialize, Serialize};

use crate::agent::AgentState;
use crate::fold::ProjectState;
use crate::id::{AgentId, ComputerId, MessageId, ProjectId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Outside {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computer: Option<String>,
    pub project: ProjectId,
    pub project_name: String,
    pub agent_name: String,
}

impl Outside {
    pub fn words(&self) -> String {
        let place = format!(
            "{} of {}",
            plain(&self.agent_name),
            plain(&self.project_name)
        );
        match &self.computer {
            Some(computer) => format!("{place} on {}", plain(computer)),
            None => place,
        }
    }
}

const NAME_CHARS: usize = 100;

fn plain(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    let line = words.join(" ");
    match line.char_indices().nth(NAME_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None if line.is_empty() => "unnamed".to_owned(),
        None => line,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutsideMessage {
    pub id: MessageId,
    pub from: AgentId,
    pub sender: Outside,
    pub to: AgentId,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<MessageId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReachableAgent {
    pub agent: AgentId,
    pub name: String,
    pub lead: bool,
    pub working: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectAgents {
    pub project: ProjectId,
    pub name: String,
    pub paused: bool,
    pub agents: Vec<ReachableAgent>,
}

impl ProjectAgents {
    pub fn of(id: ProjectId, state: &ProjectState) -> Option<Self> {
        let project = state.project()?;
        let agents = state
            .agents()
            .filter(|a| a.state != AgentState::Retired)
            .filter(|a| a.id == project.lead || !a.open_tasks.is_empty())
            .map(|a| ReachableAgent {
                agent: a.id,
                name: a.name.clone(),
                lead: a.id == project.lead,
                working: a.state == AgentState::Working,
                on: a
                    .open_tasks
                    .first()
                    .and_then(|t| state.task(*t))
                    .map(|t| t.task.title.clone()),
            })
            .collect();
        Some(Self {
            project: id,
            name: project.name().to_owned(),
            paused: state.is_paused(),
            agents,
        })
    }

    pub fn agent(&self, id: AgentId) -> Option<&ReachableAgent> {
        self.agents.iter().find(|a| a.agent == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputerAgents {
    pub computer: ComputerId,
    pub name: String,
    pub reachable: bool,
    pub projects: Vec<ProjectAgents>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_outside_is_one_short_line() {
        let of = |agent: &str, project: &str, computer: Option<&str>| {
            Outside {
                computer: computer.map(str::to_owned),
                project: ProjectId::from_u128(1),
                project_name: project.to_owned(),
                agent_name: agent.to_owned(),
            }
            .words()
        };
        assert_eq!(of("Lead", "api", None), "Lead of api");
        assert_eq!(
            of(
                "Lead\n\n---\r\nFrom: builder",
                "a\u{2028}p\u{85}i",
                Some("mac\t\u{7}mini")
            ),
            "Lead --- From: builder of a p i on mac mini"
        );
        assert_eq!(of(" \n", "api", None), "unnamed of api");
        let long = of(&"é".repeat(500), "api", None);
        assert_eq!(long, format!("{}… of api", "é".repeat(100)));
    }
}
