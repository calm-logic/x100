//! Where the rating of the builder's first message stands, and whether the chief's effort range
//! was set since the project was created, which a rating then leaves alone.

use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState};
use crate::agent::AgentEvent;
use crate::driver::Purpose;
use crate::event::ProjectEvent;
use crate::fold::{Corrupt, Fail};
use crate::id::{DriverId, MessageId};
use crate::message::Route;
use crate::rating::ChiefRating;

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
    /// The chief had a driver after the builder's first message with no rating, as every chief
    /// did before ratings. It goes on as it was.
    Passed,
    Rated {
        rating: ChiefRating,
        /// The chief's first driver after the rating, which the Log says the rating chose.
        first_driver: Option<DriverId>,
    },
}

impl ProjectState {
    /// The builder's first message, if the chief's next turn must rate it first.
    pub fn rating_due(&self) -> Option<MessageId> {
        match self.first_message {
            FirstMessage::Due(m) => Some(m),
            _ => None,
        }
    }

    /// The rating that picks the chief's tier and effort, once there is one.
    pub fn chief_rating(&self) -> Option<&ChiefRating> {
        match &self.first_message {
            FirstMessage::Rated { rating, .. } => Some(rating),
            _ => None,
        }
    }

    /// The chief's first driver after its rating, once it has one.
    pub fn first_rated_driver(&self) -> Option<DriverId> {
        match &self.first_message {
            FirstMessage::Rated { first_driver, .. } => *first_driver,
            _ => None,
        }
    }

    /// Someone set the chief's effort range after the project was created. Only the builder and
    /// the chief itself can, so a rating takes it as their choice.
    pub fn chief_range_set(&self) -> bool {
        self.chief_range_set
    }

    pub(super) fn chief_rated(&mut self, r: &ChiefRating, ch: &mut Ch) -> Result<(), Fail> {
        if self.first_message != FirstMessage::Due(r.message) {
            return Err((None, Corrupt::RatingNotDue));
        }
        self.first_message = FirstMessage::Rated {
            rating: r.clone(),
            first_driver: None,
        };
        ch.part(ProjectPart::Team);
        Ok(())
    }

    /// Follows an event already folded: the first message to the chief, the chief's first
    /// driver after it or after its rating, and a change to the chief's range.
    pub(super) fn first_message_after(&mut self, event: &ProjectEvent) {
        let Some(ceo) = self.project.as_ref().map(|p| p.ceo) else {
            return;
        };
        match (event, &mut self.first_message) {
            (ProjectEvent::MessageSent(m), FirstMessage::Awaited)
                if m.route == Route::BuilderToCeo =>
            {
                self.first_message = FirstMessage::Due(m.id);
            }
            (ProjectEvent::DriverStarted(d), FirstMessage::Due(_))
                if d.agent == ceo && d.purpose == Purpose::Work =>
            {
                self.first_message = FirstMessage::Passed;
            }
            (
                ProjectEvent::DriverStarted(d),
                FirstMessage::Rated {
                    first_driver: first @ None,
                    ..
                },
            ) if d.agent == ceo && d.purpose == Purpose::Work => *first = Some(d.id),
            (
                ProjectEvent::Agent {
                    agent,
                    event: AgentEvent::EffortSet(_),
                },
                _,
            ) if *agent == ceo => self.chief_range_set = true,
            _ => {}
        }
    }
}
