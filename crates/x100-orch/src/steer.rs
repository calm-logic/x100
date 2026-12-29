use x100_core::agent::AgentState;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, FileId, MessageId, ProjectId};
use x100_core::inbox::InboxItem;
use x100_core::message::{ChatPick, Message, Route};
use x100_core::party::Actor;
use x100_core::time::Clock;

use crate::{
    Orchestrator, Refused, Shared, blocking, builder, ctx::Events, ids::new_id, settle::deliver,
    split,
};

impl Orchestrator {
    pub async fn steer(
        &self,
        project: ProjectId,
        agent: AgentId,
        body: String,
        attachments: Vec<FileId>,
    ) -> Result<(), Refused> {
        self.steer_with(project, agent, body, attachments, None)
            .await
    }

    pub async fn steer_with(
        &self,
        project: ProjectId,
        agent: AgentId,
        body: String,
        attachments: Vec<FileId>,
        pick: Option<ChatPick>,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        if body.trim().is_empty() && attachments.is_empty() {
            return Err(Refused::Rejected("The message is empty.".into()));
        }
        if ctx.store.log.with_state(|state| state.is_lead(agent)) {
            if pick.is_some() {
                return Err(Refused::Rejected(
                    "Use the project chat to change the project lead's model or effort.".into(),
                ));
            }
            self.send_chat(project, body, attachments, None).await?;
            return Ok(());
        }
        let shared = self.shared.clone();
        blocking(move || {
            ctx.commit(|state, clock| {
                split(steer_events(
                    &shared,
                    state,
                    clock,
                    agent,
                    body,
                    attachments,
                    pick,
                ))
            })
        })
        .await?
    }
}

fn steer_events(
    shared: &Shared,
    state: &ProjectState,
    clock: &dyn Clock,
    agent: AgentId,
    body: String,
    attachments: Vec<FileId>,
    pick: Option<ChatPick>,
) -> Result<Events, Refused> {
    let recipient = state
        .agent(agent)
        .ok_or_else(|| Refused::NotFound(format!("no agent {agent}")))?;
    if recipient.state == AgentState::Retired {
        return Err(Refused::Rejected("The agent has retired.".into()));
    }
    builder::check_attachments(state, &attachments)?;
    let mut events = Vec::new();
    if let Some(pick) = pick {
        if pick.fix_subagents {
            return Err(Refused::Rejected(
                "Only the project chat can set Fix subagents.".into(),
            ));
        }
        let pick = pick.normalized();
        if let Some(wanted) = &pick {
            check_pick(shared, state, agent, wanted)?;
        }
        if state.agent_pick(agent) != pick.as_ref() {
            events.push((Actor::Builder, ProjectEvent::AgentPickSet { agent, pick }));
        }
    }
    let id = new_id(clock, MessageId::new);
    let message = Message {
        id,
        route: Route::BuilderToAgent { to: agent },
        body,
        attachments,
        thread: None,
        question: None,
        written: None,
        outside: None,
        in_reply_to: None,
    };
    events.push((Actor::Builder, ProjectEvent::MessageSent(message)));
    events.push(deliver(clock, agent, InboxItem::Message { message: id }));
    Ok(events)
}

fn check_pick(
    shared: &Shared,
    state: &ProjectState,
    agent: AgentId,
    pick: &ChatPick,
) -> Result<(), Refused> {
    let project = state.project().expect("the agent belongs to a project");
    if let Some(fixed) = project.chat_pick.as_ref().and_then(ChatPick::fixed_model) {
        return Err(Refused::Rejected(format!(
            "Fix subagents holds this agent to {}. Disable it in the project chat before choosing a model or effort here.",
            fixed.0
        )));
    }
    let review = state.review_run_of(agent).filter(|r| r.is_open());
    let task = review
        .and_then(|r| r.run.task)
        .and_then(|id| state.task(id))
        .or_else(|| state.current_task(agent));
    let assignment = task.and_then(|t| t.state.assignment());
    if review.is_none() && assignment.is_some_and(|a| !a.models.is_empty()) {
        return Err(Refused::Rejected(
            "This task has its own model and effort list. Send with Auto to use that list.".into(),
        ));
    }
    let range = project.settings.effort;
    let minimum = state
        .agent(agent)
        .into_iter()
        .flat_map(|a| &a.open_tasks)
        .filter_map(|id| state.task(*id)?.state.assignment())
        .filter(|task| task.models.is_empty())
        .map(|task| x100_router::minimum_effort(Some(task), range))
        .chain([x100_router::minimum_effort(assignment, range)])
        .max()
        .unwrap_or(range.min());
    if let Some(effort) = pick.effort
        && !range.admits(effort, minimum)
    {
        return Err(Refused::Rejected(format!(
            "This agent’s assignments and project require effort from {minimum:?} through {:?}.",
            range.max()
        )));
    }
    let installed = shared.installed();
    let offered = shared.daemon.with_state(|d| {
        d.harnesses()
            .filter(|h| {
                project.settings.allowed.contains(&h.id) && installed.harnesses.contains(&h.id)
            })
            .flat_map(|h| &h.models)
            .filter(|m| pick.model.as_ref().is_none_or(|wanted| m.model == *wanted))
            .any(|m| {
                m.levels.iter().any(|(level, _)| {
                    pick.effort.is_none_or(|wanted| wanted == *level)
                        && range.admits(*level, minimum)
                })
            })
    });
    if !offered {
        let model = pick.model.as_ref().map_or("a model", |m| m.0.as_str());
        let effort = pick.effort.map_or_else(
            || format!("an effort from {minimum:?} through {:?}", range.max()),
            |e| format!("{e:?} effort"),
        );
        return Err(Refused::Rejected(format!(
            "No installed provider allowed in this project offers {model} at {effort}."
        )));
    }
    Ok(())
}
