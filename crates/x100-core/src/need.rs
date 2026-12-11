use serde::{Deserialize, Serialize};

use crate::agent::AgentEvent;
use crate::event::{DaemonEvent, Envelope, ProjectEvent};
use crate::fold::{Key, Stuck, Waiting, WaitingKind};
use crate::id::TaskId;
use crate::inbox::InboxItem;
use crate::message::Route;
use crate::party::Actor;
use crate::project::SettingChange;
use crate::task::{TaskEvent, Verdict};
use crate::thread::{ItemBody, NewThreadItem};
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Need {
    pub waiting: Waiting,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settled: Option<Settled>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settled {
    pub at: Timestamp,
    pub by: Actor,
    pub how: How,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Approved,
    Cancelled,
    SentBack,
    CheckedAgain,
    LookedAgain,
    StartedAgain,
    Resumed,
    RanAgain,
    BudgetRaised,
    Answered,
    Cleared,
}

impl Need {
    pub fn open(waiting: Waiting) -> Self {
        Self {
            waiting,
            settled: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.settled.is_none()
    }

    pub fn key(&self) -> Key {
        self.waiting.key()
    }

    pub fn item(&self, item_id: String) -> NewThreadItem {
        let mut item = NewThreadItem::for_lead(
            item_id,
            self.waiting.agent(),
            task_of(&self.waiting.kind),
            "x100",
            self.waiting.since,
            ItemBody::Need { need: self.clone() },
        );
        item.streaming = self.is_open();
        item
    }
}

pub fn is_card(kind: &WaitingKind) -> bool {
    !matches!(
        kind,
        WaitingKind::Held { .. } | WaitingKind::Merge { .. } | WaitingKind::Question { .. }
    )
}

pub trait Answers {
    fn answers(&self, kind: &WaitingKind) -> Option<How>;
}

impl Answers for ProjectEvent {
    fn answers(&self, kind: &WaitingKind) -> Option<How> {
        how(kind, self)
    }
}

impl Answers for DaemonEvent {
    fn answers(&self, _kind: &WaitingKind) -> Option<How> {
        None
    }
}

pub fn settled<E: Answers>(
    kind: &WaitingKind,
    envelopes: &[Envelope<E>],
    at: Timestamp,
) -> Settled {
    envelopes
        .iter()
        .find_map(|e| {
            e.event
                .answers(kind)
                .map(|how| Settled { at, by: e.by, how })
        })
        .unwrap_or(Settled {
            at,
            by: envelopes.first().map_or(Actor::Daemon, |e| e.by),
            how: How::Cleared,
        })
}

fn how(kind: &WaitingKind, event: &ProjectEvent) -> Option<How> {
    match (kind, event) {
        (WaitingKind::Stopped { target }, ProjectEvent::StartedAgain { target: t }) => {
            (t == target).then_some(How::StartedAgain)
        }
        (WaitingKind::Paused, ProjectEvent::Resumed) => Some(How::Resumed),
        (WaitingKind::Budget { .. }, ProjectEvent::SettingChanged(SettingChange::Budget(_))) => {
            Some(How::BudgetRaised)
        }
        (WaitingKind::AfterMerge { .. }, ProjectEvent::AfterMergeFinished { .. }) => {
            Some(How::RanAgain)
        }
        (
            WaitingKind::Stuck {
                why: Stuck::Unanswered { .. },
                ..
            },
            ProjectEvent::MessageSent(m),
        ) => (m.route == Route::LeadToBuilder).then_some(How::Answered),
        (
            WaitingKind::Stuck {
                why: Stuck::CannotSee { task, .. },
                ..
            },
            ProjectEvent::Agent {
                event:
                    AgentEvent::Delivered {
                        what: InboxItem::LookAgain { task: t, .. },
                        ..
                    },
                ..
            },
        ) => (t == task).then_some(How::LookedAgain),
        (WaitingKind::Check { task, .. }, ProjectEvent::Checked(run)) => {
            (run.task == Some(*task)).then_some(How::CheckedAgain)
        }
        (WaitingKind::Check { task, .. }, ProjectEvent::MergePrepared { task: t, .. }) => {
            (*t == Some(*task)).then_some(How::CheckedAgain)
        }
        (_, ProjectEvent::Task { task, event }) if task_of(kind) == Some(*task) => match event {
            TaskEvent::Reviewed(Verdict::Accept) | TaskEvent::Merged { .. } => Some(How::Approved),
            TaskEvent::Reviewed(Verdict::SendBack { .. }) => Some(How::SentBack),
            TaskEvent::Reviewed(Verdict::Discard { .. }) | TaskEvent::Cancelled { .. } => {
                Some(How::Cancelled)
            }
            _ => None,
        },
        _ => None,
    }
}

pub fn task_of(kind: &WaitingKind) -> Option<TaskId> {
    match kind {
        WaitingKind::Check { task, .. }
        | WaitingKind::Merge { task, .. }
        | WaitingKind::Stuck {
            why: Stuck::GaveUp { task, .. } | Stuck::CannotSee { task, .. },
            ..
        } => Some(*task),
        _ => None,
    }
}
