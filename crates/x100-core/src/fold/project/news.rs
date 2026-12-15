use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::action;
use crate::comment::Target;
use crate::event::Seq;
use crate::fold::Answer;
use crate::id::{ActionId, AgentId, InboxItemId, MessageId};
use crate::inbox::InboxItem;
use crate::message::Route;
use crate::tool::ToolCall;
use crate::wait::WaitEnd;

use super::ProjectState;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::fold) struct LeadTurn {
    news: Vec<News>,
    waits: Vec<WaitCall>,
    private: BTreeSet<InboxItemId>,
    answered: BTreeMap<InboxItemId, MessageId>,
    reflecting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct News {
    read: Seq,
    item: InboxItemId,
    builder: Vec<MessageId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct WaitCall {
    at: Seq,
    action: ActionId,
    held: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeadWait {
    pub call: ToolCall,
    pub held: bool,
}

enum Told {
    News(Vec<MessageId>),
    Nothing,
    Private,
}

impl LeadTurn {
    pub(super) fn started(&mut self) {
        self.news.clear();
        self.waits.clear();
        self.reflecting = false;
    }

    pub(super) fn answered(&mut self, written: Seq, by: MessageId) {
        let answered = self.news.iter().filter(|n| n.read <= written);
        self.answered.extend(answered.map(|n| (n.item, by)));
        self.news.retain(|n| n.read > written);
    }

    pub(super) fn unread_at(&self, written: Seq) -> BTreeSet<MessageId> {
        self.news
            .iter()
            .filter(|n| n.read > written)
            .flat_map(|n| n.builder.iter().copied())
            .collect()
    }

    fn carried_out(&self) -> impl DoubleEndedIterator<Item = &WaitCall> {
        self.waits.iter().filter(|w| w.held.is_some())
    }
}

impl ProjectState {
    pub fn lead_waits(&self) -> Vec<LeadWait> {
        let carried_out = self.lead_turn.carried_out();
        carried_out
            .filter_map(|w| match &self.actions.get(&w.action)?.action.request {
                action::Request::Tool { call, .. } => Some(LeadWait {
                    call: call.clone(),
                    held: w.held == Some(true),
                }),
                _ => None,
            })
            .collect()
    }

    pub fn lead_answers(&self, stored: Seq, waits_before: Option<usize>) -> Option<Seq> {
        let turn = &self.lead_turn;
        let wait = waits_before.and_then(|n| turn.carried_out().nth(n));
        let written = wait.map_or(stored, |w| stored.min(w.at));
        let waited = turn
            .carried_out()
            .filter(|w| w.held == Some(true) && w.at < written)
            .map(|w| w.at)
            .next_back();
        turn.news
            .iter()
            .any(|n| n.read <= written && Some(n.read) > waited)
            .then_some(written)
    }

    pub fn lead_says_again(&self, written: Seq, body: &str) -> bool {
        let turn = &self.lead_turn;
        let mut read = turn.news.iter().filter(|n| n.read <= written);
        let mut said = turn.answered.values().filter_map(|m| self.messages.get(m));
        read.all(|n| turn.answered.contains_key(&n.item)) && said.any(|m| m.message.body == body)
    }

    pub(super) fn is_of_a_reflection(&self, proposed: &action::Action) -> bool {
        let names_one = matches!(
            &proposed.request,
            action::Request::Tool { call: ToolCall::Report { task, .. }, .. }
                if self.reflection_of(*task).is_some()
        );
        let agent = proposed.agent;
        names_one || self.is_lead(agent) && (self.lead_turn.reflecting || self.only_reflects(agent))
    }

    pub(super) fn lead_proposed(&mut self, at: Seq, proposed: &action::Action) {
        let waits = matches!(
            &proposed.request,
            action::Request::Tool {
                call: ToolCall::Wait { .. },
                ..
            }
        );
        if waits && self.is_lead(proposed.agent) {
            self.lead_turn.waits.push(WaitCall {
                at,
                action: proposed.id,
                held: None,
            });
        }
    }

    pub(super) fn lead_wait_carried_out(&mut self, action: ActionId) {
        let mut waits = self.lead_turn.waits.iter_mut();
        if let Some(wait) = waits.find(|w| w.action == action) {
            let lead = self.project.as_ref().and_then(|p| self.agents.get(&p.lead));
            wait.held = Some(lead.is_some_and(|a| !a.waits.is_empty()));
        }
    }

    pub(super) fn resume_lead_chat(&mut self, seq: Seq) {
        if !self.lead_turn.news.is_empty()
            && self.open_reflection().is_none()
            && let Some(last) = self.reflections.last_mut()
        {
            last.chat_resumed.get_or_insert(seq);
        }
    }

    pub(super) fn lead_read(&mut self, at: Seq, agent: AgentId, items: &[InboxItemId]) {
        if !self.is_lead(agent) {
            return;
        }
        let reflects = self.only_reflects(agent);
        let before = self.lead_turn.news.len();
        let mut private = false;
        for id in items {
            match self.told(agent, *id, reflects) {
                Told::News(builder) => self.lead_turn.news.push(News {
                    read: at,
                    item: *id,
                    builder,
                }),
                Told::Private => {
                    self.lead_turn.private.insert(*id);
                    private = true;
                }
                Told::Nothing => {}
            }
        }
        if self.lead_turn.news.len() > before {
            self.lead_turn.reflecting = false;
        } else if private {
            self.lead_turn.reflecting = true;
        }
        if let Some(a) = self.agents.get(&agent) {
            self.lead_turn.private.retain(|i| a.items.contains_key(i));
            self.lead_turn
                .answered
                .retain(|i, _| a.items.contains_key(i));
        }
    }

    fn told(&self, agent: AgentId, id: InboxItemId, reflects: bool) -> Told {
        match self.agents.get(&agent).and_then(|a| a.items.get(&id)) {
            Some(InboxItem::Message { message }) if self.is_from_the_builder(*message) => {
                Told::News(vec![*message])
            }
            Some(InboxItem::Unanswered { messages, .. }) => Told::News(messages.clone()),
            Some(
                InboxItem::Nudge { task, .. }
                | InboxItem::TurnFailed {
                    task: Some(task), ..
                },
            ) if self.reflection_of(*task).is_some() => Told::Private,
            None
            | Some(
                InboxItem::Nudge { .. }
                | InboxItem::TurnFailed { .. }
                | InboxItem::WaitEnded {
                    end: WaitEnd::Expired,
                    ..
                },
            ) => Told::Nothing,
            Some(
                InboxItem::Task { task }
                | InboxItem::Report { task }
                | InboxItem::Reviewed { task, .. }
                | InboxItem::Raised { task }
                | InboxItem::LookAgain { task, .. }
                | InboxItem::Stopped { task }
                | InboxItem::NotMerged { task, .. }
                | InboxItem::CouldNotStart { task, .. }
                | InboxItem::Comment {
                    on: Target::Task(task),
                    ..
                },
            ) if self.reflection_of(*task).is_none() => Told::News(Vec::new()),
            Some(InboxItem::Comment {
                on: Target::File(_),
                ..
            }) => Told::News(Vec::new()),
            Some(InboxItem::Decision { action, .. } | InboxItem::Finished { action, .. })
                if !self.actions.get(action).is_some_and(|a| a.reflects) =>
            {
                Told::News(Vec::new())
            }
            Some(
                InboxItem::Message { .. }
                | InboxItem::Job { .. }
                | InboxItem::WaitEnded { .. }
                | InboxItem::NoRoom { .. }
                | InboxItem::Stuck { .. },
            ) if !reflects && !self.lead_turn.private.contains(&id) => Told::News(Vec::new()),
            Some(_) => Told::Private,
        }
    }

    fn is_from_the_builder(&self, message: MessageId) -> bool {
        self.messages
            .get(&message)
            .is_some_and(|m| m.message.route == Route::BuilderToLead)
    }

    fn only_reflects(&self, agent: AgentId) -> bool {
        let mut open = self
            .agents
            .get(&agent)
            .into_iter()
            .flat_map(|a| &a.open_tasks)
            .peekable();
        open.peek().is_some() && open.all(|t| self.reflection_of(*t).is_some())
    }

    pub(super) fn lead_reported_to_the_builder(&mut self) {
        let waits = |m: &MessageId| {
            self.messages
                .get(m)
                .is_some_and(|m| m.answer == Answer::Read)
        };
        self.lead_turn.news.retain(|n| n.builder.iter().any(waits));
    }
}
