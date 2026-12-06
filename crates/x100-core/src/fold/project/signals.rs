//! The signals each event makes, and the reflections the chief was given.
//!
//! Signals are made here from the state as the event left it, never stored, so a log written
//! before they existed makes them too. A reflection's own task makes none: reflection learning
//! from its own reports would start the next one for nothing.

use super::{Ch, ProjectPart, ProjectState, Stamp};
use crate::action::{ActionEvent, Request};
use crate::agent::Position;
use crate::comment::{Comment, Said, Target, ThreadEntry};
use crate::driver::{Failure, HandoffCause, Purpose, StartReason, TakeoverCause};
use crate::event::{ProjectEvent, Seq};
use crate::evidence::Shown;
use crate::fold::records::{ChatItem, ReflectionRecord};
use crate::fold::{Corrupt, Fail, Record, unknown};
use crate::id::{AgentId, TaskId};
use crate::message::Route;
use crate::money::Money;
use crate::objective::{RoundEvent, RoundNo, RoundState, Scored};
use crate::party::{Actor, Party};
use crate::signal::{
    ModelUse, Reflection, SIGNAL_WORDS, STALL_ROUNDS, Signal, SignalKind, Stall, Strength,
};
use crate::task::{Outcome, TaskEvent, TaskFailure, TaskState, Verdict};

/// The fewest earlier tasks at the same effort and position before a task's cost is weighed
/// against theirs: fewer is too little to call anything usual.
const PEERS: usize = 3;

impl ProjectState {
    /// Every signal, in the order of the events that made them.
    pub fn signals(&self) -> &[Signal] {
        &self.signals
    }

    /// The signals made after event `after`, or all of them for `None`.
    pub fn signals_after(&self, after: Option<Seq>) -> impl Iterator<Item = &Signal> {
        self.signals.iter().filter(move |s| Some(s.seq) > after)
    }

    /// Every reflection the chief was given, oldest first.
    pub fn reflections(&self) -> &[ReflectionRecord] {
        &self.reflections
    }

    /// The reflection whose task this is, if it is one.
    pub fn reflection_of(&self, task: TaskId) -> Option<&ReflectionRecord> {
        self.reflections.iter().find(|r| r.reflection.task == task)
    }

    /// The reflection still under way, whose report has not ended it. There is at most one.
    pub fn open_reflection(&self) -> Option<&ReflectionRecord> {
        self.reflections.last().filter(|r| {
            !self
                .task_state(r.reflection.task)
                .is_some_and(TaskState::is_finished)
        })
    }

    pub(super) fn open_reflection_mut(&mut self) -> Option<&mut ReflectionRecord> {
        let open = self.open_reflection().is_some();
        self.reflections.last_mut().filter(|_| open)
    }

    /// The signals made since the last reflection started, which the next one would cover.
    pub fn new_signals(&self) -> impl Iterator<Item = &Signal> {
        self.signals_after(self.reflections.last().map(|r| r.seq))
    }

    fn task_state(&self, task: TaskId) -> Option<&TaskState> {
        self.tasks.get(&task).map(|t| &t.state)
    }

    pub(super) fn reflection_started(
        &mut self,
        s: Stamp,
        r: &Reflection,
        ch: &mut Ch,
    ) -> Result<(), Fail> {
        let record = Record::Task(r.task);
        let task = self.tasks.get(&r.task).ok_or(unknown(record))?;
        let ceo = self.project.as_ref().map(|p| p.ceo);
        let for_ceo = task.state.assignment().map(|a| Some(a.assignee)) == Some(ceo);
        if !for_ceo || self.reflection_of(r.task).is_some() || self.open_reflection().is_some() {
            return Err((Some(record), Corrupt::Duplicate));
        }
        let after = self.reflections.last().map(|r| r.seq);
        let signals = self.signals_after(after).count();
        self.reflections.push(ReflectionRecord {
            reflection: r.clone(),
            seq: s.seq,
            at: s.at,
            after,
            signals,
            proposals: Vec::new(),
        });
        // A reflection runs beside the chief's other work, so it is the chief's current task only
        // while it holds no other: it goes to the front of the chief's open tasks.
        if let Some(open) = ceo
            .and_then(|c| self.agents.get_mut(&c))
            .map(|a| &mut a.open_tasks)
        {
            open.retain(|t| *t != r.task);
            open.insert(0, r.task);
        }
        ch.part(ProjectPart::Team)
            .part(ProjectPart::Tasks)
            .record(record);
        if let Some(ceo) = ceo {
            ch.record(Record::Agent(ceo));
        }
        Ok(())
    }

    /// Adds the signals `event` makes, from the state it left.
    pub(super) fn signals_of(&mut self, s: Stamp, event: &ProjectEvent, ch: &mut Ch) {
        let made = self.made(s, event);
        for signal in made {
            if let Some(task) = signal.task {
                ch.part(ProjectPart::Tasks).record(Record::Task(task));
            }
            if let Some(agent) = signal.agent {
                ch.part(ProjectPart::Team).record(Record::Agent(agent));
            }
            self.signals.push(signal);
        }
    }

    fn made(&self, s: Stamp, event: &ProjectEvent) -> Vec<Signal> {
        match event {
            ProjectEvent::Task { task, event } => self.of_task(s, *task, event),
            ProjectEvent::Action {
                action,
                event: ActionEvent::Denied,
            } => self.denied(s, *action).into_iter().collect(),
            ProjectEvent::MessageSent(m) if m.route == Route::BuilderToCeo => {
                self.builder_said(s, m).into_iter().collect()
            }
            ProjectEvent::Commented(c) => self.builder_commented(s, c).into_iter().collect(),
            ProjectEvent::DriverStarted(d) => self.taken_over(s, d).into_iter().collect(),
            ProjectEvent::Round {
                round,
                event: RoundEvent::Scored(scored),
            } => self.of_score(s, *round, scored),
            _ => Vec::new(),
        }
    }

    /// A signal about `agent`'s work, with the skills it had loaded and its latest work driver.
    fn about(
        &self,
        s: Stamp,
        kind: SignalKind,
        strength: Strength,
        agent: Option<AgentId>,
        task: Option<TaskId>,
        words: &str,
    ) -> Signal {
        let record = agent.and_then(|a| self.agents.get(&a));
        let skills = record.map_or_else(Vec::new, |a| {
            a.skills.iter().map(|l| l.skill.clone()).collect()
        });
        let model = record.and_then(|a| {
            a.drivers
                .iter()
                .rev()
                .filter_map(|d| self.drivers.get(d))
                .find(|d| d.driver.purpose == Purpose::Work)
                .map(|d| ModelUse {
                    harness: d.driver.harness,
                    model: d.driver.model.clone(),
                    effort: d.driver.effort,
                })
        });
        Signal {
            kind,
            strength,
            seq: s.seq,
            at: s.at,
            task,
            agent,
            skills,
            model,
            round: None,
            words: clip(words),
            stall: None,
        }
    }

    fn of_task(&self, s: Stamp, id: TaskId, event: &TaskEvent) -> Vec<Signal> {
        let Some(t) = self.tasks.get(&id) else {
            return Vec::new();
        };
        if self.reflection_of(id).is_some() {
            return Vec::new();
        }
        let Some(a) = t.state.assignment() else {
            return Vec::new();
        };
        let signal = |kind, strength, words: &str| {
            vec![self.about(s, kind, strength, Some(a.assignee), Some(id), words)]
        };
        match event {
            // Resuming a failed builder task emits SendBack by its assignee, not a reviewer;
            // the Failed signal already recorded the failure.
            TaskEvent::Reviewed(Verdict::SendBack { note, .. })
                if s.by != Actor::Agent(a.assignee) =>
            {
                let strength = if t.returns >= 2 {
                    Strength::Strong
                } else {
                    Strength::Medium
                };
                signal(SignalKind::SentBack, strength, note)
            }
            TaskEvent::Reviewed(Verdict::Accept)
                if t.returns == 0 && matches!(a.delegator, Party::Agent(_)) =>
            {
                signal(
                    SignalKind::AcceptedFirstTime,
                    Strength::Medium,
                    &t.task.title,
                )
            }
            TaskEvent::MergeFailed { conflict, .. } => {
                signal(SignalKind::Redone, Strength::Medium, conflict)
            }
            TaskEvent::Reported(report) => match (&report.outcome, &report.shown) {
                (Outcome::Failed(f), _) => {
                    signal(SignalKind::Failed, Strength::Strong, &failure(f))
                }
                (Outcome::Completed, Shown::Missing { why, .. }) => {
                    signal(SignalKind::NoEvidence, Strength::Weak, why)
                }
                (Outcome::Completed, _) => Vec::new(),
            },
            TaskEvent::Merged { .. } => self
                .over_effort(id)
                .map(|words| signal(SignalKind::OverEffort, Strength::Medium, &words))
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Why task `id`, just done, cost more than usual, if it did: more than twice the median of
    /// the tasks done before it at the same stated effort by agents in the same position.
    fn over_effort(&self, id: TaskId) -> Option<String> {
        let t = self.tasks.get(&id)?;
        let effort = t.stated?;
        let place = |task: &crate::fold::TaskRecord| {
            let a = task.state.assignment()?;
            self.project.as_ref()?.team.position(a.assignee).map(kind)
        };
        let here = place(t)?;
        let mut peers: Vec<Money> = self
            .tasks
            .values()
            .filter(|o| o.task.id != id && self.reflection_of(o.task.id).is_none())
            .filter(
                |o| matches!(&o.state, TaskState::Done(_, r) if r.outcome == Outcome::Completed),
            )
            .filter(|o| o.stated == Some(effort) && place(o) == Some(here))
            .map(|o| o.spent)
            .collect();
        if peers.len() < PEERS {
            return None;
        }
        peers.sort();
        let median = peers[peers.len() / 2];
        (median > Money::ZERO && t.spent > median + median).then(|| {
            format!(
                "cost {} at {effort:?} effort, against a median of {} for {} earlier tasks",
                dollars(t.spent),
                dollars(median),
                peers.len()
            )
        })
    }

    fn denied(&self, s: Stamp, action: crate::id::ActionId) -> Option<Signal> {
        let a = self.actions.get(&action)?;
        let agent = a.action.agent;
        let task = self.agents.get(&agent)?.open_tasks.last().copied();
        let what = match &a.action.request {
            Request::Tool { call, .. } => format!("the tool call {}", tool_name(call)),
            Request::Command { command, .. } => format!("the command {command}"),
            Request::Egress {
                host, method, path, ..
            } => crate::action::egress_phrase(method, host, path),
            Request::Merge { task } => format!("the merge of {}", self.title(*task)),
            Request::EnvironmentHttp(op) => format!("the HTTP operation on {}", op.environment),
        };
        Some(self.about(
            s,
            SignalKind::Denied,
            Strength::Strong,
            Some(agent),
            task,
            &what,
        ))
    }

    /// The builder's message, as a correction or a steer of the builder's task, by when it came.
    /// Only its timing is read, never its words: a message after a report may be thanks, which
    /// is why these are weaker than a send-back.
    fn builder_said(&self, s: Stamp, m: &crate::message::Message) -> Option<Signal> {
        let ceo = self.project.as_ref()?.ceo;
        // While the chief has a question open, what the builder says next is read as its answer.
        if m.in_reply_to.is_some() || self.open_questions().next().is_some() {
            return None;
        }
        let working = self.tasks.values().find(|t| {
            matches!(&t.state, TaskState::InProgress(a)
                if a.delegator == Party::Builder && a.assignee == ceo)
                && self.reflection_of(t.task.id).is_none()
        });
        if let Some(t) = working {
            return Some(self.about(
                s,
                SignalKind::Steered,
                Strength::Weak,
                Some(ceo),
                Some(t.task.id),
                &m.body,
            ));
        }
        let reported = self
            .chat
            .iter()
            .rev()
            .skip(1)
            .find_map(|e| match &e.item {
                ChatItem::Report { task, .. } if self.reflection_of(*task).is_none() => {
                    Some(Some(*task))
                }
                ChatItem::Message(id) => self
                    .messages
                    .get(id)
                    .filter(|r| r.message.route == Route::BuilderToCeo)
                    .map(|_| None),
                ChatItem::Report { .. } => None,
            })??;
        Some(self.about(
            s,
            SignalKind::Corrected,
            Strength::Medium,
            Some(ceo),
            Some(reported),
            &m.body,
        ))
    }

    /// The builder's comment on an agent's work steers it. It lands where the work is: on a task,
    /// that task and its owner, the agent whose work it is even if it has since retired; on a file
    /// an agent made, the agent and the task it is evidence of, if any; on the builder's own
    /// upload, the first task that holds it and that task's owner, as the comment is routed. An
    /// upload no task holds is no agent's work, and a reflection's task makes no signals, so a
    /// comment on either makes none. As with messages, only where and when the builder wrote is
    /// read, never what, and a comment that answers another in its thread is an answer, not a
    /// steer. It is weak on live work, as a steer is, and medium on finished work, as a correction
    /// is. A comment is never in the chat, so the same act never also reads as a message's
    /// correction or steer.
    fn builder_commented(&self, s: Stamp, c: &Comment) -> Option<Signal> {
        if s.by == Actor::Daemon || c.by != Party::Builder || c.in_reply_to.is_some() {
            return None;
        }
        let (task, agent) = match &c.on {
            Target::Task(t) => {
                if self.reflection_of(*t).is_some() {
                    return None;
                }
                (Some(*t), self.task_owner(*t)?)
            }
            Target::File(f) => {
                let file = &self.files.get(f)?.file;
                match file.added_by {
                    Party::Agent(a) => (file.evidence.as_ref().map(|e| e.task), a),
                    Party::Builder => {
                        let held = self
                            .tasks
                            .values()
                            .find(|t| t.task.attachments.contains(f))?;
                        (Some(held.task.id), self.task_owner(held.task.id)?)
                    }
                }
            }
            Target::SpecItem { .. } | Target::Spec(_) => (None, self.project.as_ref()?.ceo),
        };
        let finished = task
            .and_then(|t| self.task_state(t))
            .is_some_and(TaskState::is_finished);
        let strength = if finished {
            Strength::Medium
        } else {
            Strength::Weak
        };
        Some(self.about(
            s,
            SignalKind::SteeringComment,
            strength,
            Some(agent),
            task,
            &c.body,
        ))
    }

    /// A removed file takes its thread with it, and with the thread the signals its comments
    /// made: what the builder said about a file no one can see any more steers nothing.
    pub(super) fn file_thread_removed(&mut self, thread: &[ThreadEntry], ch: &mut Ch) {
        let said: Vec<Seq> = thread
            .iter()
            .filter(|e| matches!(e.said, Said::Comment(_)))
            .map(|e| e.seq)
            .collect();
        let before = self.signals.len();
        self.signals
            .retain(|g| !(g.kind == SignalKind::SteeringComment && said.contains(&g.seq)));
        if self.signals.len() != before {
            ch.part(ProjectPart::Tasks).part(ProjectPart::Team);
        }
    }

    fn taken_over(&self, s: Stamp, d: &crate::driver::Driver) -> Option<Signal> {
        let StartReason::Handoff(h) = &d.why else {
            return None;
        };
        let HandoffCause::Takeover(TakeoverCause::Failed(f)) = &h.cause else {
            return None;
        };
        if d.purpose != Purpose::Work || !f.counts_against_harness() {
            return None;
        }
        let task = self.agents.get(&d.agent)?.open_tasks.last().copied();
        let mut signal = self.about(
            s,
            SignalKind::HandedOff,
            Strength::Weak,
            Some(d.agent),
            task,
            &driver_failure(f),
        );
        signal.model = self.drivers.get(&h.replaces).map(|old| ModelUse {
            harness: old.driver.harness,
            model: old.driver.model.clone(),
            effort: old.driver.effort,
        });
        Some(signal)
    }

    /// A score that rose, fell or stalled. A round improves when its best is better than the
    /// best before it, so a round whose eval failed improves nothing; a dropped round is not
    /// scored and is skipped. The best score stalls when two scored rounds in a row improve
    /// nothing, and is signalled at every such round with how long it has lasted.
    fn of_score(&self, s: Stamp, round: RoundNo, scored: &Scored) -> Vec<Signal> {
        let earlier: Vec<&Scored> = self
            .rounds
            .range(..round)
            .filter_map(|(_, r)| match &r.state {
                RoundState::Scored(_, sc) => Some(sc),
                _ => None,
            })
            .collect();
        let before = earlier.last().copied();
        let improved = |now: &Scored, prev: Option<&Scored>| now.best != prev.and_then(|p| p.best);
        let all: Vec<&Scored> = earlier.iter().copied().chain([scored]).collect();
        let flat = (0..all.len())
            .rev()
            .take_while(|&i| !improved(all[i], i.checked_sub(1).map(|j| all[j])))
            .count();
        let flat = u32::try_from(flat).unwrap_or(u32::MAX);
        let direction = self.objective().map(|o| o.objective.direction);
        let ceo = self.project.as_ref().map(|p| p.ceo);
        let here = |n: Option<crate::objective::Score>| {
            n.map_or_else(|| "no score".to_owned(), |sc| sc.to_string())
        };
        let lasted = match flat {
            0 => String::new(),
            1 => ", not improved this round".to_owned(),
            n => format!(", not improved for {n} scored rounds"),
        };
        let words = format!(
            "round {round} scored {}; best {}{lasted}; the round before scored {}",
            here(scored.outcome.score()),
            here(scored.best),
            here(before.and_then(|b| b.outcome.score()))
        );
        let mut out = Vec::new();
        let mut add = |kind, strength, stall| {
            let mut signal = self.about(s, kind, strength, ceo, None, &words);
            signal.round = Some(round);
            signal.stall = stall;
            out.push(signal);
        };
        if improved(scored, before) {
            add(SignalKind::ScoreRose, Strength::Medium, None);
        }
        if let (Some(now), Some(prev), Some(direction)) = (
            scored.outcome.score(),
            before.and_then(|b| b.outcome.score()),
            direction,
        ) && direction.better(prev, now)
        {
            add(SignalKind::ScoreFell, Strength::Medium, None);
        }
        if flat >= STALL_ROUNDS {
            let stall = Stall {
                rounds: flat,
                repeat: self.stall_told(),
            };
            add(SignalKind::ScoreStalled, Strength::Strong, Some(stall));
        }
        out
    }

    /// Whether a reflection was told of the plateau the score is on fewer than [`STALL_ROUNDS`]
    /// scored rounds ago, counting the round being scored. A plateau starts after the best
    /// score's last rise; a reflection was told of it if a stall of it was among the signals the
    /// reflection was given. Every scored round after the first stall of a plateau stalls too, so
    /// its stalls count its rounds.
    fn stall_told(&self) -> bool {
        let rose = self
            .signals
            .iter()
            .rev()
            .find(|g| g.kind == SignalKind::ScoreRose)
            .map(|g| g.seq);
        let stalls: Vec<Seq> = self
            .signals
            .iter()
            .filter(|g| g.kind == SignalKind::ScoreStalled && Some(g.seq) > rose)
            .map(|g| g.seq)
            .collect();
        let told = self
            .reflections
            .iter()
            .rev()
            .find(|r| stalls.iter().any(|q| Some(*q) > r.after && *q < r.seq));
        told.is_some_and(|r| {
            let since = stalls.iter().filter(|q| **q > r.seq).count() + 1;
            since < STALL_ROUNDS as usize
        })
    }

    /// The stall signal of the last scored round, if the best score has not improved over its
    /// last two scored rounds.
    pub fn stall(&self) -> Option<&Signal> {
        let last = self
            .rounds
            .iter()
            .rev()
            .find(|(_, r)| matches!(r.state, RoundState::Scored(..)))
            .map(|(n, _)| *n)?;
        self.signals
            .iter()
            .rev()
            .find(|s| s.kind == SignalKind::ScoreStalled && s.round == Some(last))
    }

    fn title(&self, task: TaskId) -> String {
        self.tasks
            .get(&task)
            .map_or_else(|| "a task".into(), |t| format!("\"{}\"", t.task.title))
    }
}

/// Where in the team an agent is, without the figures.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Place {
    Chief,
    Lead,
    Worker,
}

fn kind(p: &Position) -> Place {
    match p {
        Position::Ceo { .. } => Place::Chief,
        Position::Lead { .. } => Place::Lead,
        Position::Worker { .. } => Place::Worker,
    }
}

fn clip(words: &str) -> String {
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= SIGNAL_WORDS {
        return line;
    }
    let cut: String = line.chars().take(SIGNAL_WORDS - 1).collect();
    format!("{cut}\u{2026}")
}

fn failure(f: &TaskFailure) -> String {
    match f {
        TaskFailure::Assignee { reason } => reason.clone(),
        TaskFailure::DriverFailures(all) => {
            format!("its drivers failed {} times in a row", all.len())
        }
        TaskFailure::NoProgress { turns } => {
            format!("{turns} turns in a row ended with it neither reported nor waited on")
        }
    }
}

fn driver_failure(f: &Failure) -> String {
    match f {
        Failure::ProcessExited { code: Some(c) } => format!("its driver exited with {c}"),
        Failure::ProcessExited { code: None } => "its driver was killed".into(),
        Failure::StreamBroke => "its driver's output broke off".into(),
        Failure::Error { detail, .. } => format!("its driver failed: {detail}"),
        Failure::Stalled { silent_for } => {
            format!("its driver was silent for {} seconds", silent_for.as_secs())
        }
        Failure::LastTurnFailed => "its driver's last turn before a handoff failed".into(),
        Failure::DaemonRestarted => "the daemon restarted".into(),
        Failure::Unusable { detail, .. } => format!("its driver could not start: {detail}"),
        Failure::PromptTooLong { detail } => {
            format!("its prompt was too long for the model's context window: {detail}")
        }
    }
}

fn tool_name(call: &crate::tool::ToolCall) -> String {
    match serde_json::to_value(call) {
        Ok(serde_json::Value::Object(m)) => m.keys().next().cloned().unwrap_or_default(),
        Ok(serde_json::Value::String(s)) => s,
        _ => "a tool".into(),
    }
}

fn dollars(m: Money) -> String {
    format!(
        "${}.{:02}",
        m.micros() / 1_000_000,
        m.micros() % 1_000_000 / 10_000
    )
}
