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
        let place = format!("{} of {}", self.agent_name, self.project_name);
        match &self.computer {
            Some(computer) => format!("{place} on {computer}"),
            None => place,
        }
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
