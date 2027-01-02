use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use x100_core::event::ProjectEvent;
use x100_core::fold::{MessageRecord, ProjectState};
use x100_core::id::{AgentId, ComputerId, FileId, MessageId, ProjectId};
use x100_core::inbox::InboxItem;
use x100_core::message::{Message, Route};
use x100_core::outside::{ComputerAgents, Outside, OutsideMessage, ProjectAgents};
use x100_core::party::Actor;
use x100_core::time::Timestamp;

use crate::Shared;
use crate::ctx::ProjectCtx;
use crate::ids::new_id;
use crate::settle::deliver;
use crate::store::blocking;

pub type Answered<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Computers: Send + Sync {
    fn agents(&self) -> Answered<'_, Vec<ComputerAgents>>;

    fn deliver(
        &self,
        computer: ComputerId,
        message: OutsideMessage,
    ) -> Answered<'_, Result<(), String>>;
}

const MOST_BYTES: usize = 20_000;

const MOST_AN_HOUR: usize = 60;

const MOST_TAKEN_AN_HOUR: usize = 240;

const HOUR: Duration = Duration::from_secs(60 * 60);

enum Place {
    Here(Arc<ProjectCtx>),
    Computer(ComputerId),
}

struct Found {
    place: Place,
    outside: Outside,
    paused: bool,
}

impl Shared {
    fn projects(&self) -> Vec<(ProjectId, Arc<ProjectCtx>)> {
        let Some(projects) = self.projects.upgrade() else {
            return Vec::new();
        };
        let open: Vec<_> = projects
            .lock()
            .expect("projects lock")
            .iter()
            .map(|(id, p)| (*id, Arc::clone(&p.ctx)))
            .collect();
        self.daemon.with_state(|daemon| {
            open.into_iter()
                .filter(|(id, _)| daemon.project(*id).is_none_or(|p| !p.archived))
                .collect()
        })
    }

    pub(crate) fn agents_here(&self, except: Option<ProjectId>) -> Vec<ProjectAgents> {
        let mut projects: Vec<_> = self
            .projects()
            .into_iter()
            .filter(|(id, _)| Some(*id) != except)
            .filter_map(|(id, ctx)| ctx.store.log.with_state(|s| ProjectAgents::of(id, s)))
            .collect();
        projects.sort_by(|a, b| a.name.cmp(&b.name));
        projects
    }

    pub(crate) fn take_in(&self, message: &OutsideMessage) -> Result<(), String> {
        let (_, ctx) = self
            .projects()
            .into_iter()
            .find(|(_, ctx)| ctx.store.log.with_state(|s| s.agent(message.to).is_some()))
            .ok_or_else(|| no_such(message.to))?;
        take_in(&ctx, message)
    }
}

fn no_such(agent: AgentId) -> String {
    format!(
        "{agent} is not an agent of this project or of one that can be reached now: \
         `other_agents` lists those"
    )
}

fn take_in(ctx: &ProjectCtx, message: &OutsideMessage) -> Result<(), String> {
    ctx.commit(|s, clock| {
        if let Some(held) = s.message(message.id) {
            let same = held.message.route == arriving(message);
            let answer = same.then_some(()).ok_or("another message has that id");
            return (Vec::new(), answer.map_err(str::to_owned));
        }
        let live = ProjectAgents::of(ctx.id, s).is_some_and(|p| p.agent(message.to).is_some());
        if !live {
            return (Vec::new(), Err(finished(s, message.to)));
        }
        if let Err(why) = fits(&message.body).and_then(|()| has_room(s, message, clock.now())) {
            return (Vec::new(), Err(why));
        }
        let mut arrived = Message::new(message.id, arriving(message), message.body.clone());
        let original = message
            .in_reply_to
            .and_then(|id| between(s, id, message.to, message.from));
        arrived.in_reply_to = original.map(|m| m.message.id);
        arrived.thread = original.and_then(|m| m.message.thread);
        arrived.outside = Some(message.sender.clone());
        let events = vec![
            (Actor::Daemon, ProjectEvent::MessageSent(arrived)),
            deliver(
                clock,
                message.to,
                InboxItem::Message {
                    message: message.id,
                },
            ),
        ];
        (events, Ok(()))
    })
    .map_err(|e| e.to_string())?
}

fn arriving(message: &OutsideMessage) -> Route {
    Route::FromOutside {
        from: message.from,
        to: message.to,
    }
}

fn finished(s: &ProjectState, agent: AgentId) -> String {
    let lead = s
        .project()
        .map_or_else(String::new, |p| format!(": write to its lead, {}", p.lead));
    format!("{agent} has finished its work{lead}")
}

fn between(
    s: &ProjectState,
    message: MessageId,
    ours: AgentId,
    theirs: AgentId,
) -> Option<&MessageRecord> {
    s.message(message).filter(|m| match m.message.route {
        Route::FromOutside { from, to } => (from, to) == (theirs, ours),
        Route::ToOutside { from, to } => (from, to) == (ours, theirs),
        _ => false,
    })
}

fn lately(s: &ProjectState, now: Timestamp, of: impl Fn(Route) -> bool) -> usize {
    s.messages()
        .filter(|m| of(m.message.route))
        .filter(|m| m.at + HOUR > now)
        .count()
}

fn fits(body: &str) -> Result<(), String> {
    if body.trim().is_empty() {
        return Err("a message needs some text".into());
    }
    if body.len() > MOST_BYTES {
        return Err(format!(
            "a message to another project is at most {MOST_BYTES} bytes"
        ));
    }
    Ok(())
}

fn has_room(s: &ProjectState, message: &OutsideMessage, now: Timestamp) -> Result<(), String> {
    let (writer, reader) = (message.from, message.to);
    let from_it = lately(
        s,
        now,
        |r| matches!(r, Route::FromOutside { from, .. } if from == writer),
    );
    let to_reader = lately(
        s,
        now,
        |r| matches!(r, Route::FromOutside { to, .. } if to == reader),
    );
    if from_it >= MOST_AN_HOUR || to_reader >= MOST_TAKEN_AN_HOUR {
        return Err(format!(
            "{reader} has had too many messages from other projects in the last hour: write again \
             later"
        ));
    }
    Ok(())
}

fn found_among(projects: &[ProjectAgents], to: AgentId) -> Option<(Outside, bool)> {
    projects.iter().find_map(|p| {
        let agent = p.agent(to)?;
        let outside = Outside {
            computer: None,
            project: p.project,
            project_name: p.name.clone(),
            agent_name: agent.name.clone(),
        };
        Some((outside, p.paused))
    })
}

async fn find(
    shared: &Arc<Shared>,
    computers: Option<&dyn Computers>,
    to: AgentId,
) -> Option<Found> {
    let here = Arc::clone(shared);
    let local = blocking(move || {
        let (_, ctx) = here
            .projects()
            .into_iter()
            .find(|(_, ctx)| ctx.store.log.with_state(|s| s.agent(to).is_some()))?;
        let state = ctx.store.log.with_state(|s| {
            let project = s.project()?;
            let outside = Outside {
                computer: None,
                project: ctx.id,
                project_name: project.name().to_owned(),
                agent_name: s.agent(to)?.name.clone(),
            };
            Some((outside, s.is_paused()))
        });
        state.map(|(outside, paused)| Found {
            place: Place::Here(ctx),
            outside,
            paused,
        })
    })
    .await;
    if local.is_some() {
        return local;
    }
    computers?.agents().await.into_iter().find_map(|c| {
        let (mut outside, paused) = found_among(&c.projects, to)?;
        outside.computer = Some(c.name);
        Some(Found {
            place: Place::Computer(c.computer),
            outside,
            paused,
        })
    })
}

pub(crate) async fn named(
    shared: &Arc<Shared>,
    computers: Option<&dyn Computers>,
    agent: AgentId,
) -> Option<String> {
    let found = find(shared, computers, agent).await?;
    Some(found.outside.words())
}

pub(crate) async fn list(
    shared: &Arc<Shared>,
    computers: Option<&dyn Computers>,
    project: ProjectId,
) -> serde_json::Value {
    let here = Arc::clone(shared);
    let local = blocking(move || here.agents_here(Some(project))).await;
    let linked = match computers {
        Some(computers) => computers.agents().await,
        None => Vec::new(),
    };
    json!({ "this_computer": local, "linked_computers": linked })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sending {
    from: AgentId,
    to: AgentId,
    body: String,
    in_reply_to: Option<MessageId>,
}

impl Sending {
    pub(crate) fn new(
        from: AgentId,
        to: AgentId,
        body: &str,
        attachments: &[FileId],
        in_reply_to: Option<MessageId>,
    ) -> Result<Self, String> {
        if !attachments.is_empty() {
            return Err(
                "files do not go to another project: put what matters in the message".into(),
            );
        }
        fits(body)?;
        Ok(Self {
            from,
            to,
            body: body.to_owned(),
            in_reply_to,
        })
    }

    pub(crate) fn checked<'a>(
        &self,
        s: &'a ProjectState,
        now: Timestamp,
    ) -> Result<Option<&'a MessageRecord>, String> {
        let (from, to) = (self.from, self.to);
        let sent = lately(
            s,
            now,
            |r| matches!(r, Route::ToOutside { from: by, .. } if by == from),
        );
        if sent >= MOST_AN_HOUR {
            return Err(format!(
                "you sent {MOST_AN_HOUR} messages to other projects in the last hour: go on with \
                 your own work, and write again later"
            ));
        }
        let Some(id) = self.in_reply_to else {
            return Ok(None);
        };
        between(s, id, from, to).map(Some).ok_or_else(|| {
            format!("message {id} is not between you and {to}, so you cannot reply to it")
        })
    }
}

pub(crate) struct Sent {
    pub message: Message,
    pub paused: bool,
}

impl Sent {
    pub(crate) fn reply(&self) -> String {
        let id = self.message.id;
        let reply = if self.paused {
            json!({ "message": id, "note": "Its project is paused, so it reads this when the builder resumes it." })
        } else {
            json!({ "message": id })
        };
        reply.to_string()
    }
}

pub(crate) async fn send(
    shared: &Arc<Shared>,
    computers: Option<&dyn Computers>,
    ctx: &Arc<ProjectCtx>,
    sending: Sending,
) -> Result<Sent, String> {
    let now = shared.clock.now();
    let (sender, thread) = ctx.store.log.with_state(|s| {
        let original = sending.checked(s, now)?;
        let project = s.project().ok_or("the project is not in its log")?;
        let sender = Outside {
            computer: None,
            project: ctx.id,
            project_name: project.name().to_owned(),
            agent_name: s
                .agent(sending.from)
                .map_or_else(String::new, |a| a.name.clone()),
        };
        let thread = match original {
            Some(m) => m.message.thread,
            None => s.agent_thread(sending.from),
        };
        Ok::<_, String>((sender, thread))
    })?;
    let Sending {
        from,
        to,
        body,
        in_reply_to,
    } = sending;
    let found = find(shared, computers, to)
        .await
        .ok_or_else(|| no_such(to))?;
    let message = OutsideMessage {
        id: new_id(&*shared.clock, MessageId::new),
        from,
        sender,
        to,
        body: body.clone(),
        in_reply_to,
    };
    let id = message.id;
    match found.place {
        Place::Here(theirs) => blocking(move || take_in(&theirs, &message)).await?,
        Place::Computer(computer) => {
            computers
                .ok_or_else(|| no_such(to))?
                .deliver(computer, message)
                .await?;
        }
    }
    let mut sent = Message::new(id, Route::ToOutside { from, to }, body);
    sent.in_reply_to = in_reply_to;
    sent.thread = thread;
    sent.outside = Some(found.outside);
    Ok(Sent {
        message: sent,
        paused: found.paused,
    })
}
