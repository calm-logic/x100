use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::action::Decision;
use crate::after_merge::AfterMergeOutcome;
use crate::comment::Target;
use crate::event::Seq;
use crate::git::CommitId;
use crate::id::{
    ActionId, AgentId, CommentId, InboxItemId, JobId, MessageId, RunId, TaskId, WaitId,
};
use crate::run::{Failure, Incompatible, Lease, LeaseEvent, Via};
use crate::stuck::StuckWork;
use crate::task::Verdict;
use crate::time::Timestamp;
use crate::wait::WaitEnd;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxItem {
    Task {
        task: TaskId,
    },
    Message {
        message: MessageId,
    },
    Report {
        task: TaskId,
    },
    Reviewed {
        task: TaskId,
        run: RunId,
        verdict: Verdict,
        by: crate::party::Party,
    },
    Landed {
        task: TaskId,
    },
    Raised {
        task: TaskId,
    },
    LookAgain {
        task: TaskId,
        note: String,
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
    Nudge {
        task: TaskId,
        turns: u32,
    },
    Unanswered {
        messages: Vec<MessageId>,
        turns: u32,
    },
    Stopped {
        task: TaskId,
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
    AfterMergeFailed {
        commit: CommitId,
        outcome: AfterMergeOutcome,
        output: String,
    },
}

impl InboxItem {
    pub fn is_failure_notice(&self) -> bool {
        matches!(self, InboxItem::TurnFailed { .. })
    }

    pub fn is_only_for_the_running_turn(&self) -> bool {
        matches!(self, InboxItem::Stuck { work, .. }
            if work.iter().all(|w| matches!(w, StuckWork::Unreported { .. })))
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unread: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum InboxError {
    #[error("{0} was already delivered")]
    AlreadyDelivered(InboxItemId),
    #[error("{0} is not waiting for a turn")]
    NotWaiting(InboxItemId),
    #[error("{0} is not an unread steer of this lease")]
    NotUnread(InboxItemId),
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
                unread: false,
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

    pub fn awaiting_delivery(&self) -> impl Iterator<Item = InboxItemId> + '_ {
        self.items
            .iter()
            .filter_map(|(id, slot)| (slot.given.is_none() || slot.unread).then_some(*id))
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

    pub fn apply(
        &mut self,
        lease: Lease,
        event: &LeaseEvent,
    ) -> Result<Vec<InboxItemId>, InboxError> {
        match event {
            LeaseEvent::TurnStarted { given }
            | LeaseEvent::ItemsGiven {
                given,
                via: Via::Wait,
            } => self.give(given, lease)?,
            LeaseEvent::ItemsGiven {
                given,
                via: Via::Steer,
            } => self.steer(given, lease)?,
            LeaseEvent::SteerRead { items } => self.steer_read(items, lease)?,
            LeaseEvent::TurnEnded => return Ok(self.turn_completed(lease)),
            LeaseEvent::Failed(_)
            | LeaseEvent::Stopped(_)
            | LeaseEvent::TurnInterrupted
            | LeaseEvent::Rewound => {
                self.turn_lost(lease);
            }
            _ => {}
        }
        Ok(Vec::new())
    }

    pub fn steer(&mut self, items: &[InboxItemId], lease: Lease) -> Result<(), InboxError> {
        self.give(items, lease)?;
        for item in items {
            if let Some(slot) = self.items.get_mut(item) {
                slot.unread = true;
            }
        }
        Ok(())
    }

    pub fn steer_read(&mut self, items: &[InboxItemId], lease: Lease) -> Result<(), InboxError> {
        let unread: Vec<_> = self.unread_steers(lease).collect();
        if let Some(bad) = items.iter().find(|i| !unread.contains(i)) {
            return Err(InboxError::NotUnread(*bad));
        }
        for item in items {
            if let Some(slot) = self.items.get_mut(item) {
                slot.unread = false;
            }
        }
        Ok(())
    }

    pub fn turn_completed(&mut self, lease: Lease) -> Vec<InboxItemId> {
        let unread: Vec<_> = self.unread_steers(lease).collect();
        self.give_back(&unread);
        let handled: Vec<_> = self.held_by(lease).collect();
        for item in &handled {
            self.items.remove(item);
        }
        handled
    }

    pub(crate) fn turn_lost(&mut self, lease: Lease) -> Vec<InboxItemId> {
        let back: Vec<_> = self.held_by(lease).collect();
        self.give_back(&back);
        back
    }

    fn give_back(&mut self, items: &[InboxItemId]) {
        for item in items {
            if let Some(slot) = self.items.get_mut(item) {
                slot.given = None;
                slot.unread = false;
            }
        }
    }

    pub fn unread_steers(&self, lease: Lease) -> impl Iterator<Item = InboxItemId> + '_ {
        self.items
            .iter()
            .filter(move |(_, slot)| slot.given == Some(lease) && slot.unread)
            .map(|(id, _)| *id)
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
    fn an_unread_steer_waits_again_after_its_turn_and_a_read_one_is_handled() {
        let d = Lease::first(RunId::from_u128(1));
        let mut inbox = Inbox::default();
        for n in 1..=3 {
            inbox.deliver(item(n), Seq(n as u64)).unwrap();
        }
        inbox.give(&[item(1)], d).unwrap();
        inbox.steer(&[item(2)], d).unwrap();
        inbox.steer(&[item(3)], d).unwrap();
        assert_eq!(
            inbox.unread_steers(d).collect::<Vec<_>>(),
            [item(2), item(3)]
        );
        inbox.steer_read(&[item(3)], d).unwrap();
        assert_eq!(
            inbox.steer_read(&[item(1)], d),
            Err(InboxError::NotUnread(item(1)))
        );
        assert_eq!(inbox.turn_completed(d), [item(1), item(3)]);
        assert_eq!(inbox.waiting().collect::<Vec<_>>(), [item(2)]);
        assert!(inbox.wakes(item(2)));
        let next = Lease::first(RunId::from_u128(2));
        inbox.give(&[item(2)], next).unwrap();
        assert_eq!(inbox.turn_completed(next), [item(2)]);
        assert!(inbox.is_empty());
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
