use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::action::{self, ActionState};
use crate::comment::Target;
use crate::event::Seq;
use crate::fold::Answer;
use crate::id::{ActionId, AgentId, InboxItemId, JobId, MessageId};
use crate::inbox::InboxItem;
use crate::job::ProjectJob;
use crate::message::Route;
use crate::tool::ToolCall;
use crate::wait::WaitEnd;

use super::ProjectState;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::fold) struct LeadTurn {
    news: Vec<News>,
    waits: Vec<WaitCall>,
    private: BTreeSet<InboxItemId>,
    answered: BTreeMap<InboxItemId, BTreeSet<MessageId>>,
    switches: Vec<Switch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Switch {
    at: Seq,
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
    pub came: LeadWaitCame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeadWaitCame {
    Pending,
    Refused,
    Observed,
    Held,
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
        self.switches.clear();
    }

    pub(super) fn answered(&mut self, written: Seq, by: MessageId) {
        for news in self.news.iter().filter(|n| n.read <= written) {
            self.answered.entry(news.item).or_default().insert(by);
        }
        self.news.retain(|n| n.read > written);
    }

    pub(super) fn unread_at(&self, written: Seq) -> BTreeSet<MessageId> {
        self.news
            .iter()
            .filter(|n| n.read > written)
            .flat_map(|n| n.builder.iter().copied())
            .collect()
    }

    fn switched(&mut self, at: Seq, reflecting: bool) {
        self.switches.push(Switch { at, reflecting });
    }

    fn reflecting(&self) -> bool {
        self.switches.last().is_some_and(|s| s.reflecting)
    }

    fn reflecting_at(&self, at: Seq) -> bool {
        let mut before = self.switches.iter().rev().filter(|s| s.at <= at);
        before.next().is_some_and(|s| s.reflecting)
    }

    fn is_private(&self, stored: Seq, waits_before: Option<usize>) -> bool {
        self.reflecting_at(stored) || self.reflecting_at(self.written(stored, waits_before))
    }

    fn written(&self, stored: Seq, waits_before: Option<usize>) -> Seq {
        let wait = waits_before.and_then(|n| self.waits.get(n));
        wait.map_or(stored, |w| stored.min(w.at))
    }

    fn carried_out(&self) -> impl DoubleEndedIterator<Item = &WaitCall> {
        self.waits.iter().filter(|w| w.held.is_some())
    }
}

impl ProjectState {
    pub fn lead_waits(&self) -> Vec<LeadWait> {
        let waits = self.lead_turn.waits.iter();
        waits
            .filter_map(|w| {
                let asked = self.actions.get(&w.action)?;
                let action::Request::Tool { call, .. } = &asked.action.request else {
                    return None;
                };
                let came = match (w.held, asked.state) {
                    (Some(true), _) => LeadWaitCame::Held,
                    (Some(false), _) => LeadWaitCame::Observed,
                    (None, ActionState::Denied | ActionState::Failed) => LeadWaitCame::Refused,
                    (None, _) => LeadWaitCame::Pending,
                };
                Some(LeadWait {
                    call: call.clone(),
                    came,
                })
            })
            .collect()
    }

    pub fn lead_answers(&self, stored: Seq, waits_before: Option<usize>) -> Option<Seq> {
        let turn = &self.lead_turn;
        let written = turn.written(stored, waits_before);
        if turn.is_private(stored, waits_before) {
            return None;
        }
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

    pub fn lead_reflected(&self, stored: Seq, waits_before: Option<usize>) -> bool {
        self.lead_turn.is_private(stored, waits_before)
    }

    pub fn lead_ends_reflecting(&self) -> bool {
        self.lead_turn.reflecting()
    }

    pub fn taken_at_a_start(&self, agent: AgentId, items: Vec<InboxItemId>) -> Vec<InboxItemId> {
        let public = |i: &InboxItemId| self.is_for_a_reflection(agent, *i) == Some(false);
        let private = !items.iter().any(public);
        let mut selected = self.of_one_kind(agent, items, private);
        if self.is_lead(agent) {
            let thread = self.input_target(&selected);
            selected.retain(|id| self.input_target(&[*id]) == thread);
        }
        selected
    }

    pub fn taken_in_a_turn(&self, agent: AgentId, items: Vec<InboxItemId>) -> Vec<InboxItemId> {
        let mut selected = self.of_one_kind(agent, items, self.lead_turn.reflecting());
        if self.is_lead(agent) {
            selected.retain(|id| self.conversations.for_item(*id) == self.conversations.current());
        }
        selected
    }

    fn of_one_kind(
        &self,
        agent: AgentId,
        mut items: Vec<InboxItemId>,
        private: bool,
    ) -> Vec<InboxItemId> {
        if self.is_lead(agent) {
            items.retain(|i| {
                self.is_for_a_reflection(agent, *i)
                    .is_none_or(|p| p == private)
            });
        }
        items
    }

    fn is_for_a_reflection(&self, agent: AgentId, item: InboxItemId) -> Option<bool> {
        match self.told(agent, item) {
            Told::News(_) => Some(false),
            Told::Private => Some(true),
            Told::Nothing => None,
        }
    }

    pub fn lead_says_again(&self, written: Seq, body: &str) -> bool {
        let turn = &self.lead_turn;
        let mut read = turn.news.iter().filter(|n| n.read <= written);
        let answers = turn.answered.values().flatten();
        let mut said = answers.filter_map(|m| self.messages.get(m));
        read.all(|n| turn.answered.contains_key(&n.item)) && said.any(|m| m.message.body == body)
    }

    pub(super) fn is_of_a_reflection(&self, proposed: &action::Action) -> bool {
        self.reports_a_reflection(proposed) || self.reflecting_now(proposed.agent)
    }

    pub fn reflecting_now(&self, agent: AgentId) -> bool {
        self.is_lead(agent) && (self.lead_turn.reflecting() || self.only_reflects(agent))
    }

    fn reports_a_reflection(&self, proposed: &action::Action) -> bool {
        matches!(
            &proposed.request,
            action::Request::Tool { call: ToolCall::Report { task, .. }, .. }
                if self.reflection_of(*task).is_some()
        )
    }

    pub(super) fn lead_proposed(&mut self, at: Seq, proposed: &action::Action) {
        let waits = matches!(
            &proposed.request,
            action::Request::Tool {
                call: ToolCall::Wait { .. },
                ..
            }
        );
        if self.is_lead(proposed.agent) && self.reports_a_reflection(proposed) {
            self.set_narration(at, false);
            self.lead_turn.switched(at, true);
        }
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
            let observes = self.actions.get(&action).is_some_and(|a| {
                matches!(
                    &a.action.request,
                    action::Request::Tool {
                        call: ToolCall::Wait {
                            observe: Some(_),
                            ..
                        },
                        ..
                    }
                )
            });
            wait.held =
                Some(lead.is_some_and(|a| {
                    !a.waits.is_empty() || !observes && a.inbox.has_waking_item()
                }));
        }
    }

    pub fn shows_narration(&self, at: Seq) -> bool {
        self.narration
            .range(..=at)
            .next_back()
            .is_none_or(|(_, visible)| *visible)
    }

    pub fn narration_changes(&self) -> impl Iterator<Item = (Seq, bool)> + '_ {
        self.narration.iter().map(|(at, visible)| (*at, *visible))
    }

    pub(super) fn set_narration(&mut self, at: Seq, visible: bool) {
        if self.shows_narration(at) != visible {
            self.narration.insert(at, visible);
        }
    }

    pub(super) fn lead_read(&mut self, at: Seq, agent: AgentId, items: &[InboxItemId]) {
        if !self.is_lead(agent) {
            return;
        }
        let before = self.lead_turn.news.len();
        let mut private = false;
        for id in items {
            match self.told(agent, *id) {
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
        let news = &self.lead_turn.news[before..];
        let fresh = news
            .iter()
            .any(|n| !self.lead_turn.answered.contains_key(&n.item));
        if private || !news.is_empty() {
            self.lead_turn.switched(at, private);
            self.set_narration(at, fresh && !private && self.open_reflection().is_none());
        }
        if let Some(a) = self.agents.get(&agent) {
            self.lead_turn.private.retain(|i| a.items.contains_key(i));
            self.lead_turn
                .answered
                .retain(|i, _| a.items.contains_key(i));
        }
    }

    pub(super) fn lead_was_sent(&mut self, agent: AgentId, id: InboxItemId, item: &InboxItem) {
        if !self.is_lead(agent) {
            return;
        }
        self.remember_item(id, item);
        if self.arrives_private(agent, item) {
            self.lead_turn.private.insert(id);
        }
    }

    pub fn hold_a_reflection(&self, agent: AgentId, items: &[InboxItemId]) -> bool {
        let private = |i: &InboxItemId| self.is_for_a_reflection(agent, *i) == Some(true);
        self.is_lead(agent) && items.iter().any(private)
    }

    fn arrives_private(&self, agent: AgentId, item: &InboxItem) -> bool {
        match item {
            InboxItem::TurnFailed { task, redoing, .. } if redoing.is_empty() => {
                self.lead_turn.reflecting() || task.is_some_and(|t| self.reflection_of(t).is_some())
            }
            InboxItem::TurnFailed { redoing, .. } => self.hold_a_reflection(agent, redoing),
            InboxItem::Message { message } => {
                !self.is_from_the_builder(*message) && self.only_reflects(agent)
            }
            InboxItem::Job { job, .. } => {
                self.only_reflects(agent) || self.is_scheduled_by_a_reflection(*job)
            }
            InboxItem::WaitEnded { .. }
            | InboxItem::NoRoom { .. }
            | InboxItem::Stuck { .. }
            | InboxItem::AfterMergeFailed { .. } => self.only_reflects(agent),
            _ => false,
        }
    }

    fn is_scheduled_by_a_reflection(&self, job: JobId) -> bool {
        self.jobs
            .get(&job)
            .is_some_and(|j| matches!(j.job.does, ProjectJob::Wake { reflects: true, .. }))
    }

    fn told(&self, agent: AgentId, id: InboxItemId) -> Told {
        match self.agents.get(&agent).and_then(|a| a.items.get(&id)) {
            Some(InboxItem::Message { message }) if self.is_from_the_builder(*message) => {
                Told::News(vec![*message])
            }
            Some(InboxItem::Unanswered { messages, .. }) => Told::News(messages.clone()),
            Some(InboxItem::Nudge { task, .. }) if self.reflection_of(*task).is_some() => {
                Told::Private
            }
            Some(InboxItem::TurnFailed { .. }) if self.lead_turn.private.contains(&id) => {
                Told::Private
            }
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
                | InboxItem::Landed { task }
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
                | InboxItem::Stuck { .. }
                | InboxItem::AfterMergeFailed { .. },
            ) if !self.lead_turn.private.contains(&id) => Told::News(Vec::new()),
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
