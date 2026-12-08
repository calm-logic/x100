use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState};
use crate::agent::AgentEvent;
use crate::event::ProjectEvent;
use crate::fold::{Corrupt, Fail};
use crate::id::{MessageId, TaskId};
use crate::message::Route;
use crate::party::{Actor, Party};
use crate::rating::{ChiefRating, Rates};
use crate::run::{Lease, RunEvent, RunPurpose};
use crate::task::{Opening, TaskEvent, TaskState};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirstMessage {
    #[default]
    Awaited,
    Due(MessageId),
    Passed,
    Rated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InForce {
    pub rating: ChiefRating,
    pub first_lease: Option<Lease>,
}

impl ProjectState {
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

    pub fn chief_rating(&self) -> Option<&ChiefRating> {
        self.rating.as_ref().map(|r| &r.rating)
    }

    pub fn first_rated_lease(&self) -> Option<Lease> {
        self.rating.as_ref().and_then(|r| r.first_lease)
    }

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
            first_lease: None,
        });
        ch.part(ProjectPart::Team);
        Ok(())
    }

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
            ProjectEvent::Run {
                run,
                event: RunEvent::LeaseGranted { generation, .. },
            } if self.runs.get(run).is_some_and(|r| {
                r.run.agent == ceo && matches!(r.run.purpose, RunPurpose::Work | RunPurpose::Lead)
            }) =>
            {
                if matches!(self.first_message, FirstMessage::Due(_)) {
                    self.first_message = FirstMessage::Passed;
                }
                if let Some(r) = self.rating.as_mut().filter(|r| r.first_lease.is_none()) {
                    r.first_lease = Some(Lease {
                        run: *run,
                        generation: *generation,
                    });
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
