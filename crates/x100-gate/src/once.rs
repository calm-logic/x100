use x100_core::action::{Action, Permit, Request};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, AgentId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub action: ActionId,
    pub agent: AgentId,
    pub task: Option<TaskId>,
    pub permit: Permit,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllowedOnce {
    grants: Vec<Grant>,
}

impl AllowedOnce {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn grant(&mut self, action: &Action, task: Option<TaskId>) -> bool {
        let task = match &action.request {
            Request::EnvironmentHttp(operation) => Some(operation.task),
            _ => task,
        };
        let Some(permit) = Permit::of(&action.request) else {
            return false;
        };
        if self.grants.iter().any(|g| g.action == action.id) {
            return false;
        }
        self.grants.push(Grant {
            action: action.id,
            agent: action.agent,
            task,
            permit,
        });
        true
    }

    pub fn take(
        &mut self,
        agent: AgentId,
        task: Option<TaskId>,
        request: &Request,
    ) -> Option<ActionId> {
        let want = Permit::of(request)?;
        let at = self
            .grants
            .iter()
            .position(|g| g.agent == agent && g.task == task && g.permit == want)?;
        Some(self.grants.remove(at).action)
    }

    pub fn task_ended(&mut self, agent: AgentId, task: TaskId) {
        self.grants
            .retain(|g| g.agent != agent || g.task.is_some_and(|t| t != task));
    }

    pub fn agent_left(&mut self, agent: AgentId) {
        self.grants.retain(|g| g.agent != agent);
    }

    pub fn grants(&self) -> &[Grant] {
        &self.grants
    }

    pub fn for_request(state: &ProjectState, agent: AgentId, request: &Request) -> Self {
        let mut once = Self::new();
        let (Some(permit), Some(record)) = (Permit::of(request), state.agent(agent)) else {
            return once;
        };
        if record.open_tasks.is_empty() && state.ever_assigned(agent) {
            return once;
        }
        let task = match request {
            Request::EnvironmentHttp(op) => Some(op.task),
            _ => state.current_task(agent).map(|t| t.task.id),
        };
        once.grants = state
            .unused_approvals(agent, &permit)
            .map(|action| Grant {
                action,
                agent,
                task,
                permit: permit.clone(),
            })
            .collect();
        once
    }
}
