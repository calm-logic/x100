use crate::id::{AgentId, InboxItemId};
use crate::inbox::InboxItem;
use crate::message::Route;
use crate::wait::WaitEnd;

use super::ProjectState;
use crate::fold::Answer;

enum News {
    Some,
    Nothing,
    Reflection,
}

impl ProjectState {
    pub fn lead_has_news(&self) -> bool {
        self.lead_news
    }

    pub(super) fn lead_was_given(&mut self, agent: AgentId, given: &[InboxItemId]) {
        if !self.is_lead(agent) {
            return;
        }
        let reflects = self.only_reflects(agent);
        let Some(a) = self.agents.get(&agent) else {
            return;
        };
        let news: Vec<News> = given
            .iter()
            .filter_map(|i| a.items.get(i))
            .map(|item| self.news(item, reflects))
            .collect();
        if news.iter().any(|n| matches!(n, News::Some)) {
            self.lead_news = true;
        } else if news.iter().any(|n| matches!(n, News::Reflection)) {
            self.lead_news = false;
        }
    }

    fn news(&self, item: &InboxItem, reflects: bool) -> News {
        match item {
            InboxItem::Message { message }
                if self
                    .messages
                    .get(message)
                    .is_some_and(|m| m.message.route == Route::BuilderToLead) =>
            {
                News::Some
            }
            InboxItem::Unanswered { .. } => News::Some,
            InboxItem::Nudge { .. }
            | InboxItem::WaitEnded {
                end: WaitEnd::Expired,
                ..
            } => News::Nothing,
            InboxItem::Task { task } if self.reflection_of(*task).is_some() => News::Reflection,
            _ if reflects => News::Reflection,
            _ => News::Some,
        }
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
        self.lead_news = self
            .messages
            .values()
            .any(|m| m.message.route == Route::BuilderToLead && m.answer == Answer::Read);
    }
}
