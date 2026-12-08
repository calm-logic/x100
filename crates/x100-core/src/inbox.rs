use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::action::Decision;
use crate::comment::Target;
use crate::event::Seq;
use crate::id::{ActionId, AgentId, CommentId, InboxItemId, JobId, MessageId, TaskId, WaitId};
use crate::objective::RoundNo;
use crate::run::{Failure, Incompatible, Lease};
use crate::stuck::StuckWork;
use crate::time::Timestamp;
use crate::wait::WaitEnd;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxItem {
    BuilderDocument {
        document: crate::id::SpecDocId,
    },
    Task {
        task: TaskId,
    },
    Message {
        message: MessageId,
    },
    Report {
        task: TaskId,
    },
    Raised {
        task: TaskId,
    },
    Comment {
        on: Target,
        comment: CommentId,
    },
    Decision {
        action: ActionId,
        decision: Decision,
        result: Option<String>,
    },
    Finished {
        action: ActionId,
        result: String,
    },
    Job {
        job: JobId,
        note: String,
    },
    WaitEnded {
        wait: WaitId,
        end: WaitEnd,
    },
    NoRoom {
        agent: AgentId,
        why: Vec<Incompatible>,
    },
    BudgetReached {
        lead: AgentId,
    },
    Nudge {
        task: TaskId,
        turns: u32,
    },
    Scored {
        round: RoundNo,
    },
    Unanswered {
        messages: Vec<MessageId>,
        turns: u32,
    },
    Stopped {
        task: TaskId,
    },
    TeamReverted {
        change: Seq,
    },
    NotMerged {
        task: TaskId,
        why: String,
    },
    TurnFailed {
        task: Option<TaskId>,
        failure: Failure,
        redoing: Vec<InboxItemId>,
    },
    CouldNotStart {
        agent: AgentId,
        task: TaskId,
        failure: Failure,
    },
    Stuck {
        at: Timestamp,
        work: Vec<StuckWork>,
    },
}

impl InboxItem {
    pub fn is_failure_notice(&self) -> bool {
        matches!(self, InboxItem::TurnFailed { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Inbox {
    items: BTreeMap<InboxItemId, Slot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Slot {
    arrived: Seq,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    passive: bool,
    given: Option<Lease>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum InboxError {
    #[error("{0} was already delivered")]
    AlreadyDelivered(InboxItemId),
    #[error("{0} is not waiting for a turn")]
    NotWaiting(InboxItemId),
}

impl Inbox {
    pub fn deliver(&mut self, item: InboxItemId, arrived: Seq) -> Result<(), InboxError> {
        self.insert(item, arrived, false)
    }

    pub fn notify(&mut self, item: InboxItemId, arrived: Seq) -> Result<(), InboxError> {
        self.insert(item, arrived, true)
    }

    pub fn has_waking_item(&self) -> bool {
        self.waiting().any(|id| self.wakes(id))
    }

    pub fn wakes(&self, item: InboxItemId) -> bool {
        self.items
            .get(&item)
            .is_some_and(|s| s.given.is_none() && !s.passive)
    }

    fn insert(&mut self, item: InboxItemId, arrived: Seq, passive: bool) -> Result<(), InboxError> {
        if self.items.contains_key(&item) {
            return Err(InboxError::AlreadyDelivered(item));
        }
        self.items.insert(
            item,
            Slot {
                arrived,
                passive,
                given: None,
            },
        );
        Ok(())
    }

    pub fn waiting(&self) -> impl Iterator<Item = InboxItemId> + use<> {
        let mut waiting: Vec<_> = self
            .items
            .iter()
            .filter(|(_, slot)| slot.given.is_none())
            .map(|(id, slot)| (slot.arrived, *id))
            .collect();
        waiting.sort();
        waiting.into_iter().map(|(_, id)| id)
    }

    pub fn waiting_since(&self) -> Option<Seq> {
        self.items
            .values()
            .filter(|slot| slot.given.is_none())
            .map(|slot| slot.arrived)
            .min()
    }

    pub fn unhandled(&self) -> impl Iterator<Item = InboxItemId> + '_ {
        self.items.keys().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn give(&mut self, items: &[InboxItemId], lease: Lease) -> Result<(), InboxError> {
        let waiting = |i: &InboxItemId| self.items.get(i).is_some_and(|s| s.given.is_none());
        if let Some(bad) = items.iter().find(|i| !waiting(i)) {
            return Err(InboxError::NotWaiting(*bad));
        }
        for item in items {
            if let Some(slot) = self.items.get_mut(item) {
                slot.given = Some(lease);
            }
        }
        Ok(())
    }

    pub fn turn_completed(&mut self, lease: Lease) -> Vec<InboxItemId> {
        let handled: Vec<_> = self.held_by(lease).collect();
        for item in &handled {
            self.items.remove(item);
        }
        handled
    }

    pub(crate) fn turn_lost(&mut self, lease: Lease) -> Vec<InboxItemId> {
        let back: Vec<_> = self.held_by(lease).collect();
        for item in &back {
            if let Some(slot) = self.items.get_mut(item) {
                slot.given = None;
            }
        }
        back
    }

    pub fn held_by(&self, lease: Lease) -> impl Iterator<Item = InboxItemId> + '_ {
        self.items
            .iter()
            .filter(move |(_, slot)| slot.given == Some(lease))
            .map(|(id, _)| *id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::RunId;

    fn item(n: u128) -> InboxItemId {
        InboxItemId::from_u128(n)
    }

    #[test]
    fn an_item_is_handled_only_when_its_turn_completes() {
        let d = Lease::first(RunId::from_u128(1));
        let mut inbox = Inbox::default();
        inbox.deliver(item(1), Seq(1)).unwrap();
        inbox.give(&[item(1)], d).unwrap();
        assert_eq!(inbox.waiting().count(), 0);
        assert_eq!(inbox.unhandled().collect::<Vec<_>>(), vec![item(1)]);
        assert_eq!(inbox.turn_completed(d), vec![item(1)]);
        assert!(inbox.is_empty());
    }

    #[test]
    fn a_lost_turn_returns_its_items_for_the_next_connection() {
        let (first, second) = (
            Lease::first(RunId::from_u128(1)),
            Lease::first(RunId::from_u128(2)),
        );
        let mut inbox = Inbox::default();
        inbox.deliver(item(1), Seq(1)).unwrap();
        inbox.give(&[item(1)], first).unwrap();
        assert_eq!(inbox.turn_lost(first), vec![item(1)]);
        assert_eq!(inbox.waiting().collect::<Vec<_>>(), vec![item(1)]);
        inbox.give(&[item(1)], second).unwrap();
        assert_eq!(inbox.turn_completed(first), vec![]);
        assert_eq!(inbox.turn_completed(second), vec![item(1)]);
    }

    #[test]
    fn an_item_arriving_mid_turn_waits_for_the_next_turn() {
        let d = Lease::first(RunId::from_u128(1));
        let mut inbox = Inbox::default();
        inbox.deliver(item(1), Seq(1)).unwrap();
        inbox.give(&[item(1)], d).unwrap();
        inbox.deliver(item(2), Seq(2)).unwrap();
        assert_eq!(inbox.turn_completed(d), vec![item(1)]);
        assert_eq!(inbox.waiting().collect::<Vec<_>>(), vec![item(2)]);
    }

    #[test]
    fn an_item_cannot_be_given_twice_or_delivered_twice() {
        let d = Lease::first(RunId::from_u128(1));
        let mut inbox = Inbox::default();
        inbox.deliver(item(1), Seq(1)).unwrap();
        assert_eq!(
            inbox.deliver(item(1), Seq(1)),
            Err(InboxError::AlreadyDelivered(item(1)))
        );
        inbox.give(&[item(1)], d).unwrap();
        assert_eq!(
            inbox.give(&[item(1)], d),
            Err(InboxError::NotWaiting(item(1)))
        );
        assert_eq!(
            inbox.give(&[item(9)], d),
            Err(InboxError::NotWaiting(item(9)))
        );
    }

    #[test]
    fn items_wait_in_the_order_they_arrived_and_a_lost_turn_keeps_their_place() {
        let d = Lease::first(RunId::from_u128(1));
        let mut inbox = Inbox::default();
        inbox.deliver(item(3), Seq(10)).unwrap();
        inbox.deliver(item(1), Seq(11)).unwrap();
        inbox.deliver(item(2), Seq(12)).unwrap();
        assert_eq!(
            inbox.waiting().collect::<Vec<_>>(),
            [item(3), item(1), item(2)]
        );
        assert_eq!(inbox.waiting_since(), Some(Seq(10)));
        inbox.give(&[item(3), item(1)], d).unwrap();
        assert_eq!(inbox.waiting_since(), Some(Seq(12)));
        inbox.turn_lost(d);
        assert_eq!(
            inbox.waiting().collect::<Vec<_>>(),
            [item(3), item(1), item(2)]
        );
    }

    #[test]
    fn giving_is_all_or_nothing() {
        let d = Lease::first(RunId::from_u128(1));
        let mut inbox = Inbox::default();
        inbox.deliver(item(1), Seq(1)).unwrap();
        assert!(inbox.give(&[item(1), item(2)], d).is_err());
        assert_eq!(inbox.waiting().collect::<Vec<_>>(), vec![item(1)]);
    }
}
