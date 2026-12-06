//! The objective and its rounds, as the fold keeps them, and what the router and the tabs read.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::fold::{Corrupt, Fail};
use crate::money::Money;
use crate::objective::{Objective, Round, RoundEvent, RoundNo, RoundState, Score, Scored};
use crate::time::Timestamp;

/// The objective in force, and where its hidden files are kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectiveRecord {
    pub objective: Objective,
    pub hidden: PathBuf,
}

/// One round: as it opened, where it is, and what was spent while it was the current round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoundRecord {
    pub round: Round,
    pub opened: Timestamp,
    pub state: RoundState,
    /// Every charge made from its opening until the next round opened, the turns still running
    /// when it ended included.
    pub spent: Money,
}

impl RoundRecord {
    pub fn scored(&self) -> Option<&Scored> {
        match &self.state {
            RoundState::Scored(_, s) => Some(s),
            _ => None,
        }
    }
}

/// A point of the curve: the best score so far against what the project had spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CurvePoint {
    pub round: RoundNo,
    pub spent: Money,
    pub best: Score,
    /// This round's own score, which is below the best when the round did worse.
    pub score: Option<Score>,
}

impl ProjectState {
    /// The objective in force, if the builder set one.
    pub fn objective(&self) -> Option<&ObjectiveRecord> {
        self.project.as_ref()?.objective.as_ref()
    }

    /// Every round, oldest first.
    pub fn rounds(&self) -> impl DoubleEndedIterator<Item = &RoundRecord> {
        self.rounds.values()
    }

    pub fn round(&self, round: RoundNo) -> Option<&RoundRecord> {
        self.rounds.get(&round)
    }

    /// The newest round, whatever its state.
    pub fn latest_round(&self) -> Option<&RoundRecord> {
        self.rounds.values().next_back()
    }

    /// The round that stops new turns, if one does: one that has ended and waits for its score,
    /// or an open one whose spend has reached its budget. A project with no objective has none.
    pub fn round_stops(&self) -> Option<RoundNo> {
        let r = self.latest_round()?;
        match r.state {
            RoundState::Ended(_) => Some(r.round.number),
            RoundState::Open if r.spent >= r.round.budget => Some(r.round.number),
            _ => None,
        }
    }

    /// The curve of the best score against spend, one point for each round scored with a score
    /// or after one, from the scores as recorded.
    pub fn curve(&self) -> Vec<CurvePoint> {
        self.rounds
            .values()
            .filter_map(|r| {
                let s = r.scored()?;
                Some(CurvePoint {
                    round: r.round.number,
                    spent: s.spent,
                    best: s.best?,
                    score: s.outcome.score(),
                })
            })
            .collect()
    }

    pub(super) fn objective_set(
        &mut self,
        objective: &Objective,
        hidden: &Path,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let project = self.project_mut()?;
        if project.code_dir.is_none() {
            return Err((None, Corrupt::NoCodeDirectory));
        }
        project.objective = Some(ObjectiveRecord {
            objective: objective.clone(),
            hidden: hidden.to_owned(),
        });
        ch.part(ProjectPart::Settings).part(ProjectPart::Budget);
        Ok(())
    }

    pub(super) fn objective_cleared(&mut self, ch: &mut Ch) -> Result<(), Fail> {
        if self
            .latest_round()
            .is_some_and(|r| r.state == RoundState::Open)
        {
            return Err((None, Corrupt::RoundStillOn));
        }
        let project = self.project_mut()?;
        if project.objective.take().is_none() {
            return Err((None, Corrupt::NoObjective));
        }
        ch.part(ProjectPart::Settings).part(ProjectPart::Budget);
        Ok(())
    }

    pub(super) fn round_opened(
        &mut self,
        s: Stamp,
        round: &Round,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        if self.objective().is_none() {
            return Err((None, Corrupt::NoObjective));
        }
        let expected = self
            .latest_round()
            .map_or(RoundNo(1), |r| r.round.number.next());
        if round.number != expected {
            return Err((None, Corrupt::RoundOutOfOrder { expected }));
        }
        if self.latest_round().is_some_and(|r| !r.state.is_final()) {
            return Err((None, Corrupt::RoundStillOn));
        }
        self.rounds.insert(
            round.number,
            RoundRecord {
                round: round.clone(),
                opened: s.at,
                state: RoundState::Open,
                spent: Money::ZERO,
            },
        );
        ch.part(ProjectPart::Budget);
        Ok(())
    }

    pub(super) fn round_event(
        &mut self,
        round: RoundNo,
        event: &RoundEvent,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let r = self
            .rounds
            .get_mut(&round)
            .ok_or((None, Corrupt::NoSuchRound(round)))?;
        r.state = crate::objective::next(&r.state, event).map_err(|e| (None, e.into()))?;
        ch.part(ProjectPart::Budget);
        Ok(())
    }

    /// A charge counts in the newest round while it is open or waits for its score: a turn
    /// running when a round ended is paid for by that round.
    pub(super) fn round_charged(&mut self, cost: Money) {
        if let Some(r) = self.rounds.values_mut().next_back()
            && !r.state.is_final()
        {
            r.spent += cost;
        }
    }
}
