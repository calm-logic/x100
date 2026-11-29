//! The Log's lines, shared by the app's Log tab, the terminal's Log tab and `x100 log`: one line
//! per event, except that a successful low-risk action shows as one outcome line and repeated
//! routine actions show as one line with a count. Installing packages alone sends hundreds and
//! would bury everything else. Only the lines fold: every event stays in the log as it was written.
//!
//! A run is a successful low-risk action by one agent, with nothing else of that agent's in
//! between: no event by the agent and no step of another of its actions. Lines of other agents and
//! of x100 may fall between. An action that was held, approved by the builder, denied or failed
//! never folds, nor does one still under way, and each ends its agent's run. A run shows where it
//! began, so lines already read do not move as it grows.
//!
//! A request the rules let through at low risk is one `RoutineEgress` event. Any other, and every
//! request in a log written before that event existed, is a proposal and its steps. A run takes
//! both forms.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};

use x100_core::action::{ActionEvent, ActionState, Ended, Request};
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::id::{ActionId, AgentId, FileId};
use x100_core::party::Actor;

use crate::wording::{self, Names};
use crate::words;

/// Learns the name of every file `events` add, so a removal read later can still name it. Read
/// oldest first, an added file is known by the time its removal is.
pub fn learn_file_names(events: &[Envelope<ProjectEvent>], files: &mut HashMap<FileId, String>) {
    for e in events {
        if let ProjectEvent::FileAdded(f) = &e.event {
            files.insert(f.id, f.name.clone());
        }
    }
}

/// One line of the Log as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The event it is, or for a run, the first event of the run.
    pub seq: Seq,
    pub at: String,
    /// The agent that acted, whose face the app shows. The builder and x100 have none.
    pub by: Option<AgentId>,
    pub who: String,
    pub text: String,
}

/// What one event says of its action, as far as folding goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Proposed, rated or let through: nothing yet of how it ends.
    UnderWay,
    CarriedOut,
    /// Held, decided by the builder, or failed.
    NeverFolds,
}

#[derive(Debug)]
struct Made {
    row: Row,
    action: Option<(ActionId, Step)>,
}

#[derive(Debug)]
enum Shown {
    Made(usize),
    Run(Row),
}

/// The lines of a stretch of the log with no gaps, newest first.
#[derive(Debug, Default)]
pub struct LogLines {
    /// Every event's line, newest first.
    made: VecDeque<Made>,
    /// What is shown, newest first: indexes into `made`, and the runs.
    shown: Vec<Shown>,
}

impl LogLines {
    /// Adds `events`, oldest first, which follow every event held.
    pub fn add_newer(&mut self, events: &[Envelope<ProjectEvent>], n: &Names) {
        for e in events {
            self.made.push_front(made(e, n));
        }
        self.refold(n);
    }

    /// Adds `events`, oldest first, which come before every event held.
    pub fn add_older(&mut self, events: &[Envelope<ProjectEvent>], n: &Names) {
        for e in events.iter().rev() {
            self.made.push_back(made(e, n));
        }
        self.refold(n);
    }

    /// How many lines are shown.
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// The `i`th line shown, counting from the newest.
    pub fn get(&self, i: usize) -> Option<&Row> {
        self.shown.get(i).map(|s| self.row(s))
    }

    pub fn front(&self) -> Option<&Row> {
        self.get(0)
    }

    /// The lines shown, newest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Row> + ExactSizeIterator {
        self.shown.iter().map(|s| self.row(s))
    }

    /// Every event's line, newest first, without the presentation folding.
    ///
    /// The normal iterator is intentionally compact, but callers that need an audit view can
    /// still inspect every event. The stored events themselves are never changed by folding.
    pub fn raw_iter(&self) -> impl DoubleEndedIterator<Item = &Row> + ExactSizeIterator {
        self.made.iter().map(|m| &m.row)
    }

    fn row<'a>(&'a self, s: &'a Shown) -> &'a Row {
        match s {
            Shown::Made(i) => &self.made[*i].row,
            Shown::Run(r) => r,
        }
    }

    /// Works out the runs again from every line held. An action's fate is known only once it
    /// ends, so a line made while it was under way may fold later.
    fn refold(&mut self, n: &Names) {
        let mut seen: HashMap<ActionId, Step> = HashMap::new();
        for m in &self.made {
            if let Some((id, step)) = m.action {
                let s = seen.entry(id).or_insert(Step::UnderWay);
                if step == Step::NeverFolds || *s == Step::UnderWay {
                    *s = step;
                }
            }
        }

        let mut runs: Vec<Run> = Vec::new();
        let mut run_of: HashMap<ActionId, usize> = HashMap::new();
        let mut open: HashMap<AgentId, usize> = HashMap::new();
        for m in self.made.iter().rev() {
            let id = m.action.map(|(id, _)| id);
            match id.and_then(|id| routine(n, &seen, id)) {
                Some(r) => {
                    let Entry::Vacant(free) = run_of.entry(r.id) else {
                        continue;
                    };
                    let i = match open.get(&r.agent) {
                        Some(&i) if runs[i].same_action(&r) => i,
                        _ => {
                            runs.push(Run { count: 0, ..r });
                            runs.len() - 1
                        }
                    };
                    runs[i].count += 1;
                    open.insert(r.agent, i);
                    free.insert(i);
                }
                None => {
                    let agent = m.row.by.or_else(|| {
                        id.and_then(|id| n.project.action(id))
                            .map(|r| r.action.agent)
                    });
                    if let Some(agent) = agent {
                        open.remove(&agent);
                    }
                }
            }
        }

        let mut placed = vec![false; runs.len()];
        let mut shown = Vec::with_capacity(self.made.len());
        for (i, m) in self.made.iter().enumerate().rev() {
            let run = m.action.and_then(|(id, _)| run_of.get(&id).copied());
            match run {
                None => shown.push(Shown::Made(i)),
                Some(r) if !placed[r] => {
                    placed[r] = true;
                    let run = &runs[r];
                    let line = run.line(n);
                    shown.push(Shown::Run(Row {
                        seq: m.row.seq,
                        at: m.row.at.clone(),
                        by: Some(run.agent),
                        who: line.who,
                        text: line.text,
                    }));
                }
                Some(_) => {}
            }
        }
        shown.reverse();
        self.shown = shown;
    }
}

/// A run, or a routine action that may start or join one.
#[derive(Clone)]
struct Run {
    /// Its first action.
    id: ActionId,
    agent: AgentId,
    kind: RunKind,
    count: usize,
}

#[derive(Clone, PartialEq, Eq)]
enum RunKind {
    Egress { method: String, host: String },
    Action { what: String },
}

impl Run {
    fn same_action(&self, other: &Self) -> bool {
        self.kind == other.kind
    }

    fn line(&self, n: &Names<'_>) -> wording::Line {
        match &self.kind {
            RunKind::Egress { method, host } => {
                wording::egress_run(n, self.agent, method, host, self.count)
            }
            RunKind::Action { what } => wording::successful_action(n, self.agent, what, self.count),
        }
    }
}

/// The action as a member of a run, if it is egress let through without asking and carried out.
fn routine(n: &Names<'_>, seen: &HashMap<ActionId, Step>, id: ActionId) -> Option<Run> {
    let r = n.project.action(id)?;
    let seen = seen.get(&id).copied().unwrap_or(Step::UnderWay);
    let unasked = r.decided.is_none()
        && !matches!(r.state, ActionState::Held | ActionState::Failed)
        && seen != Step::NeverFolds;
    let done = r.state == ActionState::CarriedOut || seen == Step::CarriedOut;
    if !unasked || !done || r.classification.as_ref()?.risk != x100_core::action::Risk::Low {
        return None;
    }
    let kind = match &r.action.request {
        Request::Egress { method, host, .. } => RunKind::Egress {
            method: method.clone(),
            host: host.clone(),
        },
        request => RunKind::Action {
            what: wording::request(n, request),
        },
    };
    Some(Run {
        id,
        agent: r.action.agent,
        kind,
        count: 1,
    })
}

fn made(e: &Envelope<ProjectEvent>, n: &Names) -> Made {
    let l = wording::line(e, n);
    let action = match &e.event {
        ProjectEvent::ActionProposed(a) => Some((a.id, Step::UnderWay)),
        ProjectEvent::Action { action, event } => Some((
            *action,
            match event {
                ActionEvent::Classified(_) | ActionEvent::Allowed => Step::UnderWay,
                ActionEvent::CarriedOut => Step::CarriedOut,
                ActionEvent::Held
                | ActionEvent::Approved
                | ActionEvent::Denied
                | ActionEvent::Failed { .. } => Step::NeverFolds,
            },
        )),
        ProjectEvent::RoutineEgress(r) => Some((
            r.action,
            match r.ended {
                Ended::CarriedOut => Step::CarriedOut,
                Ended::Failed { .. } => Step::NeverFolds,
            },
        )),
        _ => None,
    };
    Made {
        row: Row {
            seq: e.seq,
            at: words::moment(e.at),
            by: match e.by {
                Actor::Agent(a) => Some(a),
                Actor::Builder | Actor::Daemon => None,
            },
            who: l.who,
            text: l.text,
        },
        action,
    }
}

#[cfg(test)]
mod tests;
