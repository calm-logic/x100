//! What the gate did about each driver's actions, in the order the log recorded it, so a thread
//! can show them where they happened and a reader can page through them by sequence number.
//!
//! It is not serialised, like the gate's index: everything in it follows from the log, and a
//! restart rebuilds it by folding. A routine request out is left out: the rules let it through
//! at low risk and nobody ruled on it, and an install sends hundreds.

use std::collections::BTreeMap;

use super::ProjectState;
use crate::action::{Action, ActionEvent, Request};
use crate::event::Seq;
use crate::id::{ActionId, DriverId, TaskId};
use crate::thread::{ActionBrief, ActionRow, Step};
use crate::time::Timestamp;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Moment {
    seq: Seq,
    at: Timestamp,
    action: ActionId,
    step: Step,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Home {
    Driver(DriverId),
    /// A merge belongs to the task it lands, and so to the threads of that task.
    Task(TaskId),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Trail {
    by_driver: BTreeMap<DriverId, Vec<Moment>>,
    by_task: BTreeMap<TaskId, Vec<Moment>>,
    home: BTreeMap<ActionId, Home>,
}

/// It follows from the log and is not on the wire, so a state read back from a snapshot, which has
/// none, is still the state the log folds to.
impl PartialEq for Trail {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Trail {}

impl Trail {
    pub(super) fn proposed(&mut self, seq: Seq, at: Timestamp, action: &Action) {
        let home = match &action.request {
            Request::Tool { driver, .. }
            | Request::Command { driver, .. }
            | Request::Egress { driver, .. } => Home::Driver(*driver),
            Request::Merge { task } => Home::Task(*task),
            Request::EnvironmentHttp(op) => Home::Driver(op.run),
        };
        self.home.insert(action.id, home);
        self.push(home, seq, at, action.id, Step::Proposed);
    }

    pub(super) fn stepped(
        &mut self,
        seq: Seq,
        at: Timestamp,
        action: ActionId,
        event: &ActionEvent,
    ) {
        if let Some(home) = self.home.get(&action).copied() {
            self.push(home, seq, at, action, Step::of(event));
        }
    }

    pub(super) fn http_evidence(
        &mut self,
        seq: Seq,
        at: Timestamp,
        evidence: &crate::environment::http::HttpEvidence,
    ) {
        let id = evidence.operation_id;
        if let Some(home) = self.home.get(&id).copied() {
            self.push(
                home,
                seq,
                at,
                id,
                Step::EnvironmentHttp(Box::new(evidence.clone())),
            );
        }
    }

    fn push(&mut self, home: Home, seq: Seq, at: Timestamp, action: ActionId, step: Step) {
        let moment = Moment {
            seq,
            at,
            action,
            step,
        };
        match home {
            Home::Driver(d) => self.by_driver.entry(d).or_default().push(moment),
            Home::Task(t) => self.by_task.entry(t).or_default().push(moment),
        }
    }
}

impl ProjectState {
    /// Up to `limit` steps of the actions of `driver`, and of the merges of `task`, after `after`,
    /// by sequence number.
    pub fn action_rows(
        &self,
        driver: DriverId,
        task: Option<TaskId>,
        after: Option<Seq>,
        limit: usize,
    ) -> Vec<(Seq, Timestamp, ActionRow)> {
        let from = |list: Option<&Vec<Moment>>| -> Vec<Moment> {
            let Some(list) = list else { return Vec::new() };
            let start = after.map_or(0, |a| list.partition_point(|m| m.seq <= a));
            list[start..].iter().take(limit).cloned().collect()
        };
        let mut moments = from(self.trail.by_driver.get(&driver));
        moments.extend(from(task.and_then(|t| self.trail.by_task.get(&t))));
        moments.sort_by_key(|m| m.seq);
        moments.truncate(limit);
        moments
            .into_iter()
            .filter_map(|m| {
                let brief = ActionBrief::of(&self.actions.get(&m.action)?.action.request);
                Some((
                    m.seq,
                    m.at,
                    ActionRow {
                        action: m.action,
                        brief,
                        step: m.step,
                    },
                ))
            })
            .collect()
    }
}
