//! Builder messages addressed to one agent use the ordinary inbox wake path.
use x100_core::agent::AgentState;
use x100_core::event::ProjectEvent;
use x100_core::id::{AgentId, FileId, MessageId, ProjectId};
use x100_core::inbox::InboxItem;
use x100_core::message::{Message, Route};
use x100_core::party::Actor;

use crate::{Orchestrator, Refused, blocking, builder, ids::new_id, settle::deliver};

impl Orchestrator {
    pub async fn steer(
        &self,
        project: ProjectId,
        agent: AgentId,
        body: String,
        attachments: Vec<FileId>,
    ) -> Result<(), Refused> {
        let ctx = self.ctx(project)?;
        if body.trim().is_empty() && attachments.is_empty() {
            return Err(Refused::Rejected("The message is empty.".into()));
        }
        // The chief is spoken to in the project's chat: it is read there with the history, the
        // paths given with @ and the question being answered, which a message to it as one agent
        // among the others would skip.
        if ctx
            .store
            .log
            .with_state(|state| state.project().is_some_and(|p| p.ceo == agent))
        {
            self.send_chat(project, body, attachments, None).await?;
            return Ok(());
        }
        blocking(move || {
            ctx.commit(|state, clock| {
                let Some(recipient) = state.agent(agent) else {
                    return (vec![], Err(Refused::NotFound(format!("no agent {agent}"))));
                };
                if recipient.state == AgentState::Retired {
                    return (
                        vec![],
                        Err(Refused::Rejected("The agent has retired.".into())),
                    );
                }
                if body.trim().is_empty() && attachments.is_empty() {
                    return (
                        vec![],
                        Err(Refused::Rejected("The message is empty.".into())),
                    );
                }
                if let Err(error) = builder::check_attachments(state, &attachments) {
                    return (vec![], Err(error));
                }
                let id = new_id(clock, MessageId::new);
                let message = Message {
                    id,
                    route: Route::BuilderToAgent { to: agent },
                    body,
                    attachments,
                    question: None,
                    in_reply_to: None,
                };
                (
                    vec![
                        (Actor::Builder, ProjectEvent::MessageSent(message)),
                        deliver(clock, agent, InboxItem::Message { message: id }),
                    ],
                    Ok(()),
                )
            })
        })
        .await?
    }
}
