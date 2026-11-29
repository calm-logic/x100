//! Where the ratings of the builder's requests stand: the first message, rated before the chief's
//! first turn, and each new task of the builder's after it, rated before the chief's next turn
//! while the chat's picker is on Automatic. And whether the chief's effort range was set by the
//! builder or the chief, which a rating then leaves alone.

use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState};
use crate::agent::AgentEvent;
use crate::driver::Purpose;
use crate::event::ProjectEvent;
use crate::fold::{Corrupt, Fail};
use crate::id::{DriverId, MessageId, TaskId};
use crate::message::Route;
use crate::party::{Actor, Party};
use crate::rating::{ChiefRating, Rates};
use crate::task::{Opening, TaskEvent, TaskState};

/// The builder's first message, as far as its rating goes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirstMessage {
    /// The builder has not written yet.
    #[default]
    Awaited,
    /// The builder wrote and the chief has not had a driver since: the chief's next turn waits
    /// for this message's rating.
    Due(MessageId),
    /// The chief had a driver after the builder's first message with no rating: no decision
    /// model was asked, as the picker was not on Automatic or the log is from before ratings.
    Passed,
    Rated,
}

/// The rating in force and the chief's first driver after it, which the Log says it chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InForce {
    pub rating: ChiefRating,
    pub first_driver: Option<DriverId>,
}

impl ProjectState {
    /// What the chief's next turn must rate first: the builder's first message, or a new task of
    /// the builder's the chief holds. Nothing while the builder has picked a model or an effort in
    /// the chat, since the pick decides.
    pub fn rating_due(&self) -> Option<Rates> {
        let project = self.project()?;
        if project.chat_pick.is_some() {
            return None;
        }
        if let FirstMessage::Due(m) = self.first_message {
            return Some(Rates::Message(m));
        }
        let task = self.task_due?;
        let held = matches!(
            &self.task(task)?.state,
            TaskState::InProgress(a) if a.assignee == project.ceo && a.delegator == Party::Builder
        );
        held.then_some(Rates::Task(task))
    }

    /// The rating that picks the chief's tier and effort: the latest, once there is one.
    pub fn chief_rating(&self) -> Option<&ChiefRating> {
        self.rating.as_ref().map(|r| &r.rating)
    }

    /// The chief's first driver after the rating in force, once it has one.
    pub fn first_rated_driver(&self) -> Option<DriverId> {
        self.rating.as_ref().and_then(|r| r.first_driver)
    }

    /// Someone set the chief's effort range after the project was created. Only the builder and
    /// the chief itself can, so a rating takes it as their choice. A rating's own setting is not.
    pub fn chief_range_set(&self) -> bool {
        self.chief_range_set
    }

    pub(super) fn chief_rated(&mut self, r: &ChiefRating, ch: &mut Ch) -> Result<(), Fail> {
        match r.of {
            Rates::Message(m) if self.first_message == FirstMessage::Due(m) => {
                self.first_message = FirstMessage::Rated;
            }
            Rates::Task(t) if self.task_due == Some(t) => self.task_due = None,
            _ => return Err((None, Corrupt::RatingNotDue)),
        }
        self.rating = Some(InForce {
            rating: r.clone(),
            first_driver: None,
        });
        ch.part(ProjectPart::Team);
        Ok(())
    }

    /// Follows an event already folded: the first message to the chief, a new task of the
    /// builder's for it, the chief's first driver after the first message or after a rating, and
    /// a change to the chief's range by someone other than the daemon.
    pub(super) fn first_message_after(&mut self, event: &ProjectEvent, by: Actor) {
        let Some(ceo) = self.project.as_ref().map(|p| p.ceo) else {
            return;
        };
        match event {
            ProjectEvent::MessageSent(m)
                if m.route == Route::BuilderToCeo
                    && self.first_message == FirstMessage::Awaited =>
            {
                self.first_message = FirstMessage::Due(m.id);
            }
            ProjectEvent::DriverStarted(d) if d.agent == ceo && d.purpose == Purpose::Work => {
                if matches!(self.first_message, FirstMessage::Due(_)) {
                    self.first_message = FirstMessage::Passed;
                }
                if let Some(r) = self.rating.as_mut().filter(|r| r.first_driver.is_none()) {
                    r.first_driver = Some(d.id);
                }
            }
            ProjectEvent::TaskOpened {
                task,
                opening: Opening::Delegated(a),
            } if a.delegator == Party::Builder && a.assignee == ceo => self.builder_task(task.id),
            ProjectEvent::Task {
                task,
                event: TaskEvent::Delegated(a),
            } if a.delegator == Party::Builder && a.assignee == ceo => self.builder_task(*task),
            // A reflection is the chief's own, about the team, and asks nothing of the product.
            ProjectEvent::ReflectionStarted(r) => {
                self.builder_tasks.remove(&r.task);
                if self.task_due == Some(r.task) {
                    self.task_due = None;
                }
            }
            ProjectEvent::Agent {
                agent,
                event: AgentEvent::EffortSet(_),
            } if *agent == ceo && by != Actor::Daemon => self.chief_range_set = true,
            _ => {}
        }
    }

    /// A task the builder gave the chief. A new one is rated before the chief's next turn, except
    /// the first after the first message, which is that message's request and was rated with it.
    fn builder_task(&mut self, task: TaskId) {
        if !self.builder_tasks.insert(task) {
            return;
        }
        let first = self.first_message != FirstMessage::Awaited && self.builder_tasks.len() == 1;
        if !first {
            self.task_due = Some(task);
        }
    }
}
