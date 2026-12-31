use std::collections::BTreeMap;

use super::ProjectState;
use crate::comment::Target;
use crate::event::Seq;
use crate::id::{ActionId, AgentId, InboxItemId, MessageId, TaskId};
use crate::inbox::InboxItem;
use crate::job::ProjectJob;
use crate::message::{ChatTarget, Conversation, ConversationEdit, ForkPoint, Message, Route};
use crate::stuck::StuckWork;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Conversations {
    roots: Vec<MessageId>,
    #[serde(default)]
    names: BTreeMap<MessageId, String>,
    #[serde(default)]
    removed: std::collections::BTreeSet<MessageId>,
    #[serde(default)]
    forks: BTreeMap<MessageId, ForkPoint>,
    turns: BTreeMap<Seq, Option<MessageId>>,
    actions: BTreeMap<ActionId, MessageId>,
    inbox: BTreeMap<InboxItemId, MessageId>,
}

impl Conversations {
    pub(super) fn empty(&self) -> bool {
        self.roots.is_empty()
    }

    pub(super) fn edit(&mut self, root: MessageId, edit: &ConversationEdit) {
        match edit {
            ConversationEdit::Rename(title) => {
                self.names.insert(root, title.clone());
            }
            ConversationEdit::Remove => {
                self.removed.insert(root);
            }
            ConversationEdit::Fork(point) => {
                self.forks.insert(root, point.clone());
            }
        }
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
    pub fn conversation_root(&self, target: ChatTarget) -> Option<MessageId> {
        match target {
            ChatTarget::Primary => self.conversations.roots.first().copied(),
            ChatTarget::Thread(id) if self.message_target(id) == target => Some(id),
            _ => None,
        }
    }

    pub fn removed_conversation(&self, target: ChatTarget) -> bool {
        self.conversation_root(target)
            .is_some_and(|id| self.conversations.removed.contains(&id))
    }

    pub fn fork_point(&self, target: ChatTarget) -> Option<&ForkPoint> {
        self.conversations
            .forks
            .get(&self.conversation_root(target)?)
    }

    pub fn conversation_contains(
        &self,
        mut target: ChatTarget,
        original: ChatTarget,
        seq: Seq,
    ) -> bool {
        while target != original {
            let Some(point) = self.fork_point(target) else {
                return false;
            };
            if seq > point.through {
                return false;
            }
            target = point.source;
        }
        true
    }

    pub fn has_multiple_conversations(&self) -> bool {
        self.conversations.roots.len() > 1
    }

    pub fn conversations(&self) -> Vec<Conversation> {
        self.conversations
            .roots
            .iter()
            .filter(|id| !self.conversations.removed.contains(id))
            .filter_map(|id| {
                let m = &self.messages.get(id)?.message;
                let title = self
                    .conversations
                    .names
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| {
                        m.body
                            .lines()
                            .map(str::trim)
                            .find(|line| !line.is_empty())
                            .unwrap_or("Attachments")
                            .chars()
                            .take(120)
                            .collect()
                    });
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

    pub fn has_work_in(&self, agent: AgentId, target: ChatTarget) -> bool {
        self.work_in(agent, target).is_some()
    }

    pub fn work_in(&self, agent: AgentId, target: ChatTarget) -> Option<TaskId> {
        self.agent(agent)?
            .open_tasks
            .iter()
            .rev()
            .copied()
            .find(|id| self.task_target(*id) == target && self.reflection_of(*id).is_none())
    }

    pub fn task_target(&self, id: TaskId) -> ChatTarget {
        self.task(id).and_then(|t| t.task.conversation).into()
    }

    pub fn lead_thread_at(&self, seq: Seq) -> Option<MessageId> {
        self.conversations
            .turns
            .range(..=seq)
            .next_back()
            .and_then(|(_, id)| *id)
    }

    pub fn lead_threads(&self) -> impl Iterator<Item = (Seq, Option<MessageId>)> + '_ {
        self.conversations.turns.iter().map(|(at, id)| (*at, *id))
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

    pub fn agent_thread(&self, agent: AgentId) -> Option<MessageId> {
        if self.is_lead(agent) {
            return self.conversations.current();
        }
        self.current_task(agent).and_then(|t| t.task.conversation)
    }

    pub(super) fn remember_action(&mut self, action: &crate::action::Action) {
        let task = match &action.request {
            crate::action::Request::Tool { lease, .. } => {
                self.lease(*lease).and_then(|l| l.run.task)
            }
            _ => None,
        };
        let thread = match task {
            Some(id) if !self.is_lead(action.agent) => {
                self.task(id).and_then(|t| t.task.conversation)
            }
            _ => self.agent_thread(action.agent),
        };
        if let Some(thread) = thread {
            self.conversations.actions.insert(action.id, thread);
        }
    }

    pub(super) fn remember_item(&mut self, id: InboxItemId, item: &InboxItem) {
        let thread = match item {
            InboxItem::Message { message } => self.message(*message).and_then(|m| m.message.thread),
            InboxItem::Job { job, .. } => self.job(*job).and_then(|j| match j.job.does {
                ProjectJob::Wake { conversation, .. }
                | ProjectJob::Delegate { conversation, .. } => conversation,
                ProjectJob::Routine(_) => None,
            }),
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
            | InboxItem::Landed { task }
            | InboxItem::Stopped { task }
            | InboxItem::NotMerged { task, .. }
            | InboxItem::CouldNotStart { task, .. } => {
                self.task(*task).and_then(|t| t.task.conversation)
            }
            InboxItem::Stuck { work, .. } => work.iter().find_map(|w| match w {
                StuckWork::Unreported { task, .. } | StuckWork::LastPart { task, .. } => {
                    self.task(*task)?.task.conversation
                }
                _ => None,
            }),
            _ => None,
        };
        if let Some(thread) = thread {
            self.conversations.inbox.insert(id, thread);
        }
    }
}
