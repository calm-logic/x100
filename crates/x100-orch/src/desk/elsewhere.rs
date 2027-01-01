use std::sync::{Arc, Weak};

use x100_core::action::{Action, Decision, Risk};
use x100_core::event::ProjectEvent;
use x100_core::fold::Project;
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::run::RunPurpose;
use x100_core::tool::{Recipient, ToolCall};

use super::{Desk, Ticket, fence, noted};
use crate::ctx::{Events, ProjectCtx};
use crate::elsewhere::{self, Computers, Sending};
use crate::settle::deliver;
use crate::store::blocking;
use crate::tools::Tool;
use crate::{Shared, gate};

const STOPPING: &str = "x100 is stopping: call again after it restarts";

impl Desk {
    fn still_running(&self) -> Result<Arc<Shared>, String> {
        let shared = self.shared.get().and_then(Weak::upgrade);
        shared.ok_or_else(|| STOPPING.into())
    }

    fn linked_computers(&self) -> Option<&dyn Computers> {
        self.computers.get().map(AsRef::as_ref)
    }

    async fn caller(&self, ticket: &Ticket, tool: Tool) -> Result<AgentId, String> {
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        let allowed = blocking(move || {
            ctx.store.log.with_state(|s| {
                let agent = fence(s, lease)?;
                let purpose = s.lease(lease).map_or(RunPurpose::Work, |d| d.run.purpose);
                Ok(tool.offered_to(purpose, s.is_lead(agent)).then_some(agent))
            })
        })
        .await;
        match allowed {
            Err(why) => Err(self.refuse(lease, Some(tool), why)),
            Ok(None) => Err(format!("this run has no `{}`", tool.name())),
            Ok(Some(agent)) => Ok(agent),
        }
    }

    pub(super) async fn goes_to(&self, ticket: &Ticket, call: &ToolCall) -> Option<String> {
        let ToolCall::Message {
            to: Recipient::Agent(to),
            ..
        } = call
        else {
            return None;
        };
        let asked_about = ticket.ctx.store.log.with_state(|s| {
            let asks = |p: &Project| p.settings.ask_me_about.holds(Risk::Low);
            s.agent(*to).is_none() && s.project().is_some_and(asks)
        });
        if !asked_about {
            return None;
        }
        let shared = self.still_running().ok()?;
        let named = elsewhere::named(&shared, self.linked_computers(), *to).await;
        Some(named.unwrap_or_else(|| "an agent that cannot be found now".into()))
    }

    pub(super) async fn other_agents(&self, ticket: &Ticket) -> Result<String, String> {
        self.caller(ticket, Tool::OtherAgents).await?;
        let shared = self.still_running()?;
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        blocking(move || noted(&ctx.writer(), lease, ToolCall::OtherAgents {})).await?;
        let listed = elsewhere::list(&shared, self.linked_computers(), ticket.ctx.id).await;
        Ok(listed.to_string())
    }
}

pub(super) struct PendingMessage {
    pub action: Action,
    pub sending: Sending,
    pub tell: bool,
}

pub(super) async fn finish(
    ctx: Arc<ProjectCtx>,
    shared: Option<Arc<Shared>>,
    computers: Option<Arc<dyn Computers>>,
    pending: Box<PendingMessage>,
) -> Result<String, String> {
    let PendingMessage {
        action,
        sending,
        tell,
    } = *pending;
    let sent = match shared {
        Some(shared) => elsewhere::send(&shared, computers.as_deref(), &ctx, sending).await,
        None => Err(STOPPING.into()),
    };
    blocking(move || {
        let w = ctx.writer();
        let (agent, mut events) = (action.agent, Events::new());
        let arrived = sent.is_ok();
        let result = sent.map(|sent| {
            let reply = sent.reply();
            events.push((Actor::Agent(agent), ProjectEvent::MessageSent(sent.message)));
            reply
        });
        events.push(gate::finished(action.id, result.clone().err()));
        if tell {
            let words = match &result {
                Ok(reply) => reply.clone(),
                Err(why) => format!("It could not be carried out: {why}"),
            };
            let item = x100_gate::tell_agent(action.id, Decision::Approved, Some(words));
            events.push(deliver(w.clock(), agent, item));
        }
        w.append(events).map_err(|e| match arrived {
            true => format!("it arrived, but this project could not record it: {e}"),
            false => format!("the log refused it: {e}"),
        })?;
        result
    })
    .await
}
