use std::collections::BTreeMap;

use super::ProjectState;
use crate::comment::Target;
use crate::event::Seq;
use crate::id::{ActionId, AgentId, InboxItemId, MessageId, TaskId};
use crate::inbox::InboxItem;
use crate::message::{ChatTarget, Conversation, Message, Route};
use crate::party::Party;
use crate::task::Task;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Conversations {
    roots: Vec<MessageId>,
    turns: BTreeMap<Seq, Option<MessageId>>,
    tasks: BTreeMap<TaskId, MessageId>,
    actions: BTreeMap<ActionId, MessageId>,
    inbox: BTreeMap<InboxItemId, MessageId>,
}

impl Conversations {
    pub(super) fn empty(&self) -> bool {
        self.roots.is_empty()
    }

    pub(super) fn sent(&mut self, m: &Message) {
        if m.thread == Some(m.id) || self.empty() && m.route == Route::BuilderToLead {
            self.roots.push(m.id);
        }
    }

    pub(super) fn for_item(&self, id: InboxItemId) -> Option<MessageId> {
        self.inbox.get(&id).copied()
    }

    pub(super) fn current(&self) -> Option<MessageId> {
        self.turns.last_key_value().and_then(|(_, id)| *id)
    }

    pub(super) fn start(&mut self, seq: Seq, given: &[InboxItemId]) {
        let target = given.first().and_then(|id| self.for_item(*id));
        if self.current() != target {
            self.turns.insert(seq, target);
        }
    }

    pub(super) fn remove(&mut self, id: InboxItemId) {
        self.inbox.remove(&id);
    }
}

impl ProjectState {
    pub fn has_multiple_conversations(&self) -> bool {
        self.conversations.roots.len() > 1
    }

    pub fn conversations(&self) -> Vec<Conversation> {
        self.conversations
            .roots
            .iter()
            .filter_map(|id| {
                let m = &self.messages.get(id)?.message;
                let title = m
                    .body
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .unwrap_or("Attachments")
                    .chars()
                    .take(120)
                    .collect();
                Some(Conversation {
                    target: m.thread.into(),
                    title,
                })
            })
            .collect()
    }

    pub fn message_target(&self, id: MessageId) -> ChatTarget {
        self.message(id).and_then(|m| m.message.thread).into()
    }

    pub fn task_target(&self, id: TaskId) -> ChatTarget {
        self.conversations.tasks.get(&id).copied().into()
    }

    pub fn lead_thread_at(&self, seq: Seq) -> Option<MessageId> {
        self.conversations
            .turns
            .range(..=seq)
            .next_back()
            .and_then(|(_, id)| *id)
    }

    pub fn action_thread(&self, id: ActionId) -> Option<MessageId> {
        self.conversations.actions.get(&id).copied()
    }

    pub fn input_target(&self, items: &[InboxItemId]) -> ChatTarget {
        items
            .first()
            .and_then(|id| self.conversations.for_item(*id))
            .into()
    }

    fn agent_thread(&self, agent: AgentId) -> Option<MessageId> {
        if self.is_lead(agent) {
            return self.conversations.current();
        }
        self.current_task(agent)
            .and_then(|t| self.conversations.tasks.get(&t.task.id).copied())
    }

    pub(super) fn remember_action(&mut self, id: ActionId, agent: AgentId) {
        if let Some(thread) = self.agent_thread(agent) {
            self.conversations.actions.insert(id, thread);
        }
    }

    pub(super) fn remember_task(&mut self, task: &Task) {
        let thread = match (task.parent, task.raised_by) {
            (_, Party::Agent(agent)) if self.is_lead(agent) => self.conversations.current(),
            (Some(parent), _) => self.conversations.tasks.get(&parent).copied(),
            (None, Party::Agent(agent)) => self.agent_thread(agent),
            _ => None,
        };
        if let Some(thread) = thread {
            self.conversations.tasks.insert(task.id, thread);
        }
    }

    pub(super) fn remember_item(&mut self, id: InboxItemId, item: &InboxItem) {
        let thread = match item {
            InboxItem::Message { message } => {
                self.message(*message).and_then(|m| match m.message.route {
                    Route::Between { from, .. } => self.agent_thread(from),
                    _ => m.message.thread,
                })
            }
            InboxItem::Unanswered { messages, .. } => messages
                .first()
                .and_then(|m| self.message(*m)?.message.thread),
            InboxItem::Decision { action, .. } | InboxItem::Finished { action, .. } => {
                self.action_thread(*action)
            }
            InboxItem::TurnFailed { .. } | InboxItem::WaitEnded { .. } => {
                self.conversations.current()
            }
            InboxItem::Task { task }
            | InboxItem::Nudge { task, .. }
            | InboxItem::Raised { task }
            | InboxItem::LookAgain { task, .. }
            | InboxItem::Comment {
                on: Target::Task(task),
                ..
            }
            | InboxItem::Report { task }
            | InboxItem::Reviewed { task, .. }
            | InboxItem::Stopped { task }
            | InboxItem::NotMerged { task, .. }
            | InboxItem::CouldNotStart { task, .. } => self.conversations.tasks.get(task).copied(),
            _ => None,
        };
        if let Some(thread) = thread {
            self.conversations.inbox.insert(id, thread);
        }
    }
}
