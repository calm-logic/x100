//! "Allowed once": what an Approve of a command or an egress request leaves behind.
//!
//! A command stopped by a permission hook, or an egress request refused at once, was answered
//! while it was held. On Approve nothing is run for it: the agent tries again, and this record
//! lets exactly that attempt through, one time.
//!
//! The rules: a grant matches only the same agent, and only the exact command (or the exact host
//! and method), not a similar one and not through another driver's address. A match uses it up.
//! A grant is forgotten when its agent's task ends or the agent leaves the team.
//!
//! The record is not stored on its own. An approved command or egress action that has not been
//! carried out is a grant, so [`AllowedOnce::for_request`] reads it from the folded log, which a
//! restart rebuilds, and using a grant is the action's `CarriedOut` event, which the caller
//! appends.

use x100_core::action::{Action, Permit, Request};
use x100_core::fold::ProjectState;
use x100_core::id::{ActionId, AgentId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    /// The approved action. Using the grant carries it out.
    pub action: ActionId,
    pub agent: AgentId,
    /// The task the agent was on when the builder approved, if it had one.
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

    /// Records the builder's Approve of `action`. Only a command or an egress request leaves a
    /// grant; a tool call is carried out by the daemon and a merge is done, so neither does.
    /// Approving the same action twice grants once.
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

    /// Lets `request` through if `agent` holds a grant for exactly it, and uses the grant up.
    /// Returns the approved action, which the caller marks carried out.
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

    /// The agent's task ended: its grants are forgotten, and so are those it got with no task.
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

    /// The grants `agent` holds for exactly `request`: its approved actions for it that were not
    /// carried out, if the agent still has a task, or has never had one, such as a CEO before its
    /// project is set up, since then no task of its has ended and nothing has forgotten its grants.
    /// The grant's task is the agent's current one, which is the nearest the log comes to the one
    /// it had when the builder approved.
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
