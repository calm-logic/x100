use std::sync::{Arc, Weak};

use serde_json::json;
use x100_core::event::ProjectEvent;
use x100_core::id::AgentId;
use x100_core::party::Actor;
use x100_core::run::RunPurpose;
use x100_core::tool::ToolCall;

use super::{Desk, Ticket, fence, noted};
use crate::Shared;
use crate::elsewhere::{self, Computers, Sending};
use crate::store::blocking;
use crate::tools::Tool;

impl Desk {
    fn still_running(&self) -> Result<Arc<Shared>, String> {
        let shared = self.shared.get().and_then(Weak::upgrade);
        shared.ok_or_else(|| "x100 is stopping: call again after it restarts".into())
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

    pub(super) async fn other_agents(&self, ticket: &Ticket) -> Result<String, String> {
        self.caller(ticket, Tool::OtherAgents).await?;
        let shared = self.still_running()?;
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        blocking(move || noted(&ctx.writer(), lease, ToolCall::OtherAgents {})).await?;
        let listed = elsewhere::list(&shared, self.linked_computers(), ticket.ctx.id).await;
        Ok(listed.to_string())
    }

    pub(super) async fn message_outside(
        &self,
        ticket: &Ticket,
        call: ToolCall,
    ) -> Result<String, String> {
        let me = self.caller(ticket, Tool::Message).await?;
        let shared = self.still_running()?;
        let sending = Sending::of(&call, me)?;
        let sent = elsewhere::send(&shared, self.linked_computers(), &ticket.ctx, sending).await?;
        let id = sent.message.id;
        let (ctx, lease) = (Arc::clone(&ticket.ctx), ticket.lease);
        blocking(move || {
            let w = ctx.writer();
            noted(&w, lease, call)?;
            w.append(vec![(
                Actor::Agent(me),
                ProjectEvent::MessageSent(sent.message),
            )])
            .map_err(|e| format!("it arrived, but this project could not record it: {e}"))
        })
        .await?;
        Ok(if sent.paused {
            json!({ "message": id, "note": "Its project is paused, so it reads this when the builder resumes it." })
        } else {
            json!({ "message": id })
        }
        .to_string())
    }
}
