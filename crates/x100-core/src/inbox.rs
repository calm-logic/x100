//! The inbox: everything that can make an agent act, and which of it has not been handled yet.
//!
//! Items are given to a driver between turns, never mid-turn. An item counts as handled only when
//! the turn it was given in completes, so if the driver fails or is stopped first, the item goes to
//! the next driver.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::action::Decision;
use crate::comment::Target;
use crate::driver::{Failure, Incompatible};
use crate::event::Seq;
use crate::id::{
    ActionId, AgentId, CommentId, DriverId, InboxItemId, JobId, MessageId, TaskId, WaitId,
};
use crate::objective::RoundNo;
use crate::stuck::StuckWork;
use crate::time::Timestamp;
use crate::wait::WaitEnd;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxItem {
    BuilderDocument {
        document: crate::id::SpecDocId,
    },
    /// A task delegated to it, or sent back to it.
    Task {
        task: TaskId,
    },
    /// A message from another agent, or for the CEO, from the builder.
    Message {
        message: MessageId,
    },
    /// The report on a task it delegated.
    Report {
        task: TaskId,
    },
    /// A task another agent raised that is its to hand out, or for the chief, to take up.
    Raised {
        task: TaskId,
    },
    /// A comment on a task or a file it owns, to act on and answer in the thread.
    Comment {
        on: Target,
        comment: CommentId,
    },
    /// The decision on one of its held actions. It reaches the agent even if its driver changed
    /// meanwhile.
    Decision {
        action: ActionId,
        decision: Decision,
        /// What came of it, in words the agent can act on: the reply of a held tool call the
        /// daemon carried out, why it failed, or that a command or request may now be tried
        /// once more. `None` when there is nothing to add to the decision.
        result: Option<String>,
    },
    /// A call of its own that the daemon carried out in the background, such as a deploy, is
    /// done, with what came of it in words the agent can act on. A held call the builder
    /// approved ends with its [`InboxItem::Decision`] instead, which carries the same.
    Finished {
        action: ActionId,
        result: String,
    },
    /// A job woke it.
    Job {
        job: JobId,
        note: String,
    },
    /// Its wait ended with nothing else in its inbox: its deadline came. A wait that something
    /// else ended needs no item of its own, since what ended it is in the inbox.
    WaitEnded {
        wait: WaitId,
        end: WaitEnd,
    },
    /// One of its children is waiting for a driver, and why.
    NoDriver {
        agent: AgentId,
        why: Vec<Incompatible>,
    },
    /// For the CEO: a lead reached its budget.
    BudgetReached {
        lead: AgentId,
    },
    /// Its last `turns` turns ended with the task neither reported nor waited on: carry on, wait or
    /// report.
    Nudge {
        task: TaskId,
        turns: u32,
    },
    /// For the chief: a round of the project's objective was scored. The round's record holds
    /// the score, the best so far, what was spent and the public summary; the next round is open.
    Scored {
        round: RoundNo,
    },
    /// For the chief: its last `turns` turns ended with these messages of the builder's neither
    /// answered nor taken up as work.
    Unanswered {
        messages: Vec<MessageId>,
        turns: u32,
    },
    /// The builder stopped a task it delegated: its drivers have ended and its work is on its
    /// assignee's branch. It stays stopped until the builder starts it again.
    Stopped {
        task: TaskId,
    },
    /// For the chief: the builder reverted the change to the team made at event `change`.
    TeamReverted {
        change: Seq,
    },
    /// The merge of a task it accepted did not land in its branch before any action stood for
    /// it, such as when its check failed: the task went back to its assignee, for `why`.
    NotMerged {
        task: TaskId,
        why: String,
    },
    /// One of its turns failed after its driver started: how, with the daemon's own words, and
    /// the items that turn held, which wait for its next turn again. `task` is the one its driver
    /// was on, if any. It is not news: an agent whose drivers keep failing is not tried again for
    /// it, or every failure would start the next.
    TurnFailed {
        task: Option<TaskId>,
        failure: Failure,
        redoing: Vec<InboxItemId>,
    },
    /// For a delegator: a driver for `agent`, to whom it gave `task`, could not start, so no turn
    /// on it began: how, with the daemon's own words. The task stays with `agent`, which is tried
    /// again. Told on the first such failure since a turn of the agent's last completed.
    CouldNotStart {
        agent: AgentId,
        task: TaskId,
        failure: Failure,
    },
    /// For a manager, from the watchdog: work under it has been stuck past the daemon's
    /// thresholds, most urgent first and then the oldest. It is told again of the same work only
    /// after the daemon's window, and at once of anything new. `at` is when the watchdog looked.
    Stuck {
        at: Timestamp,
        work: Vec<StuckWork>,
    },
}

impl InboxItem {
    /// Whether it tells an agent only that its own turn failed, which is no reason to try again.
    pub fn is_failure_notice(&self) -> bool {
        matches!(self, InboxItem::TurnFailed { .. })
    }
}

/// Which items an agent has been given and not yet handled.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Inbox {
    items: BTreeMap<InboxItemId, Slot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Slot {
    /// Where in the log it was delivered: ids made in the same millisecond do not sort in the
    /// order they were made, so the log's order is the order items arrived in.
    arrived: Seq,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    passive: bool,
    /// `None` while it waits for a turn, or the driver whose current turn holds it.
    given: Option<DriverId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
pub enum InboxError {
    #[error("{0} was already delivered")]
    AlreadyDelivered(InboxItemId),
    #[error("{0} is not waiting for a turn")]
    NotWaiting(InboxItemId),
}

impl Inbox {
    /// `item` arrived at `arrived` in the log.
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

    /// Items waiting for a turn, in the order they arrived.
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

    /// Where in the log the item waiting longest arrived.
    pub fn waiting_since(&self) -> Option<Seq> {
        self.items
            .values()
            .filter(|slot| slot.given.is_none())
            .map(|slot| slot.arrived)
            .min()
    }

    /// Everything delivered and not yet handled, whether or not a running turn holds it.
    pub fn unhandled(&self) -> impl Iterator<Item = InboxItemId> + '_ {
        self.items.keys().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Gives items to the turn `driver` is starting. Either all are given or none.
    pub fn give(&mut self, items: &[InboxItemId], driver: DriverId) -> Result<(), InboxError> {
        let waiting = |i: &InboxItemId| self.items.get(i).is_some_and(|s| s.given.is_none());
        if let Some(bad) = items.iter().find(|i| !waiting(i)) {
            return Err(InboxError::NotWaiting(*bad));
        }
        for item in items {
            if let Some(slot) = self.items.get_mut(item) {
                slot.given = Some(driver);
            }
        }
        Ok(())
    }

    /// The turn on `driver` completed: what it was given is handled. Returns those items.
    pub fn turn_completed(&mut self, driver: DriverId) -> Vec<InboxItemId> {
        let handled: Vec<_> = self.held_by(driver).collect();
        for item in &handled {
            self.items.remove(item);
        }
        handled
    }

    /// The turn on `driver` will not complete: what it was given waits for the next turn. Returns
    /// those items.
    pub(crate) fn turn_lost(&mut self, driver: DriverId) -> Vec<InboxItemId> {
        let back: Vec<_> = self.held_by(driver).collect();
        for item in &back {
            if let Some(slot) = self.items.get_mut(item) {
                slot.given = None;
            }
        }
        back
    }

    /// What the running turn on `driver` has been given, at its start and since.
    pub fn held_by(&self, driver: DriverId) -> impl Iterator<Item = InboxItemId> + '_ {
        self.items
            .iter()
            .filter(move |(_, slot)| slot.given == Some(driver))
            .map(|(id, _)| *id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(n: u128) -> InboxItemId {
        InboxItemId::from_u128(n)
    }

    #[test]
    fn an_item_is_handled_only_when_its_turn_completes() {
        let d = DriverId::from_u128(1);
        let mut inbox = Inbox::default();
        inbox.deliver(item(1), Seq(1)).unwrap();
        inbox.give(&[item(1)], d).unwrap();
        assert_eq!(inbox.waiting().count(), 0);
        assert_eq!(inbox.unhandled().collect::<Vec<_>>(), vec![item(1)]);
        assert_eq!(inbox.turn_completed(d), vec![item(1)]);
        assert!(inbox.is_empty());
    }

    #[test]
    fn a_lost_turn_returns_its_items_for_the_next_driver() {
        let (first, second) = (DriverId::from_u128(1), DriverId::from_u128(2));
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
        let d = DriverId::from_u128(1);
        let mut inbox = Inbox::default();
        inbox.deliver(item(1), Seq(1)).unwrap();
        inbox.give(&[item(1)], d).unwrap();
        inbox.deliver(item(2), Seq(2)).unwrap();
        assert_eq!(inbox.turn_completed(d), vec![item(1)]);
        assert_eq!(inbox.waiting().collect::<Vec<_>>(), vec![item(2)]);
    }

    #[test]
    fn an_item_cannot_be_given_twice_or_delivered_twice() {
        let d = DriverId::from_u128(1);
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
        let d = DriverId::from_u128(1);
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
        let d = DriverId::from_u128(1);
        let mut inbox = Inbox::default();
        inbox.deliver(item(1), Seq(1)).unwrap();
        assert!(inbox.give(&[item(1), item(2)], d).is_err());
        assert_eq!(inbox.waiting().collect::<Vec<_>>(), vec![item(1)]);
    }
}
