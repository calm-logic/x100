use std::collections::{BTreeMap, BTreeSet};

use stateright::{Model, Property};

use super::{is_terminal, prove, refute};
use crate::Rejected;
use crate::agent::{self, AgentEvent, AgentState, Waiting};
use crate::effort::Effort;
use crate::event::Seq;
use crate::fold::NotReusable;
use crate::id::{AgentId, InboxItemId, RunId, TaskId};
use crate::inbox::{Inbox, InboxError, InboxItem};
use crate::job::{self, JobEvent, JobState, Schedule};
use crate::party::{Actor, Party};
use crate::run::{
    self, Fenced, Holding, Lease, LeaseEvent, LeaseState, Run, RunPurpose, Ungranted,
};
use crate::run::{Failure, Incompatible, NextTask, PlannedReason, RetireReason, StopReason};
use crate::task::{self, Assignment, Outcome, Report, TaskEvent, TaskFailure, TaskState, Verdict};
use crate::time::Timestamp;

type LeaseNext = fn(&LeaseState, &LeaseEvent) -> Result<LeaseState, Rejected>;
type Admit = fn(Option<Lease>, Lease) -> Result<(), Fenced>;
type TaskNext = fn(&TaskState, &TaskEvent) -> Result<TaskState, Rejected>;
type Give = fn(&mut Inbox, &[InboxItemId], Lease) -> Result<(), InboxError>;
type Over = fn(&Run, Option<&TaskState>) -> bool;
type MayReview = fn(AgentId, Option<&TaskState>) -> bool;
type NextLease = fn(Option<(RunId, u32)>, RunId) -> Lease;
type Grant = fn(&Holding<'_>, u32) -> Result<(), Ungranted>;
type Busy = fn(Option<RunId>, Option<TaskId>, bool) -> Option<NotReusable>;

#[derive(Clone, Copy)]
struct Machines {
    lease: LeaseNext,
    admit: Admit,
    task: TaskNext,
    give: Give,
    over: Over,
    next_lease: NextLease,
    grant: Grant,
    busy: Busy,
    may_review: MayReview,
}

const REAL: Machines = Machines {
    lease: run::next,
    admit: run::admit,
    task: task::next,
    give: Inbox::give,
    over: run::run_over,
    next_lease: run::next_lease,
    grant: run::grantable,
    busy: NotReusable::agent_busy,
    may_review: run::may_review,
};

const MAX_FAILURES: u8 = 3;
const NUDGE_LIMIT: u8 = 2;
const TASK: TaskId = TaskId::from_u128(1);
const REUSED: TaskId = TaskId::from_u128(2);
const AGENT: AgentId = AgentId::from_u128(1);
const DELEGATOR: AgentId = AgentId::from_u128(99);
const REVIEWER: AgentId = AgentId::from_u128(50);

struct Takeover {
    m: Machines,
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct RunModel {
    agent: AgentId,
    purpose: RunPurpose,
    task: Option<TaskId>,
    leases: Vec<LeaseState>,
    open: bool,
}

impl RunModel {
    fn work(task: Option<TaskId>) -> Self {
        RunModel {
            agent: AGENT,
            purpose: RunPurpose::Work,
            task,
            leases: Vec::new(),
            open: true,
        }
    }

    fn run(&self, index: usize) -> Run {
        Run {
            id: run_id(index),
            agent: self.agent,
            purpose: self.purpose,
            task: self.task,
            parent: None,
            continues: None,
        }
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct State {
    agent: AgentState,
    task: TaskState,
    runs: Vec<RunModel>,
    current: Option<Lease>,
    inbox: Inbox,
    delivered: u8,
    handled: BTreeSet<InboxItemId>,
    in_turn: BTreeMap<Lease, Vec<InboxItemId>>,
    failures: u8,
    in_a_row: u8,
    held: bool,
    was_held: bool,
    gave_up: bool,
    nudges: u8,
    room_wait: Option<JobState>,
    deadline_passed: bool,
    reported: bool,
    message_sent: bool,
    no_room_once: bool,
    restarted: bool,
    planned: bool,
    sent_back: bool,
    discarded: bool,
    reused: Option<usize>,
    kept: bool,
    resumed: bool,
    reviewers: Vec<AgentId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Then {
    Report,
    CarryOn,
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Message,
    Allocate,
    NothingCompatible,
    CompatibleAgain,
    RoomWaitDeadline,
    StartTurn,
    EndTurn(Then),
    EndLastTurn,
    Fail,
    Retry,
    Restart,
    StaleCall,
    PlanHandoff,
    OpenReview(AgentId),
    StartReview,
    Accept,
    SendBack,
    Discard,
    Retire,
    Reuse,
}

fn item(n: u8) -> InboxItemId {
    InboxItemId::from_u128(u128::from(n))
}

fn run_id(index: usize) -> RunId {
    RunId::from_u128(index as u128 + 1)
}

impl State {
    fn task_open(&self) -> bool {
        self.task.worked_by().is_some() && !self.gave_up
    }

    fn has_work(&self) -> bool {
        self.inbox.waiting().next().is_some() || self.task_open()
    }

    fn run_index(lease: Lease) -> usize {
        (lease.run.ulid().0 - 1) as usize
    }

    fn lease_state(&self, lease: Lease) -> &LeaseState {
        &self.runs[Self::run_index(lease)].leases[lease.generation as usize - 1]
    }

    fn lease_state_mut(&mut self, lease: Lease) -> &mut LeaseState {
        &mut self.runs[Self::run_index(lease)].leases[lease.generation as usize - 1]
    }

    fn live_of(&self, index: usize) -> Option<Lease> {
        let leases = &self.runs[index].leases;
        leases.last().filter(|l| l.is_live())?;
        Some(Lease {
            run: run_id(index),
            generation: leases.len() as u32,
        })
    }

    fn live_current(&self) -> Option<Lease> {
        self.current.filter(|l| self.lease_state(*l).is_live())
    }

    fn acting(&self) -> Vec<Lease> {
        (0..self.runs.len())
            .filter(|i| self.runs[*i].agent == AGENT)
            .filter_map(|i| self.live_of(i))
            .collect()
    }

    fn task_runs(&self) -> impl Iterator<Item = &RunModel> {
        self.runs
            .iter()
            .filter(|r| r.task == Some(TASK) && r.purpose == RunPurpose::Work)
    }

    fn review_run(&self) -> Option<usize> {
        self.runs
            .iter()
            .position(|r| r.open && r.purpose == RunPurpose::Review)
    }

    fn reviewing(&self) -> Option<usize> {
        self.review_run()
            .filter(|i| self.runs[*i].leases.last() == Some(&LeaseState::Running))
    }

    fn reused_open(&self) -> Option<usize> {
        self.reused.filter(|i| self.runs[*i].open)
    }

    fn open_run(&self, task: Option<TaskId>) -> Option<usize> {
        self.runs
            .iter()
            .position(|r| r.open && r.task == task && r.agent == AGENT)
    }

    fn generations(&self, index: usize) -> Option<(RunId, u32)> {
        Some((run_id(index), self.runs.get(index)?.leases.len() as u32))
    }

    fn stale(&self) -> impl Iterator<Item = (usize, Lease)> + '_ {
        self.runs.iter().enumerate().flat_map(|(i, r)| {
            (1..r.leases.len() as u32).map(move |generation| {
                (
                    i,
                    Lease {
                        run: run_id(i),
                        generation,
                    },
                )
            })
        })
    }

    fn reported_with(&self, outcome: impl Fn(&Outcome) -> bool) -> bool {
        self.task.report().is_some_and(|r| outcome(&r.outcome))
    }

    fn done_with(&self, outcome: impl Fn(&Outcome) -> bool) -> bool {
        matches!(self.task, TaskState::Done(..)) && self.reported_with(outcome)
    }

    fn deliver(&mut self, what: InboxItem) -> Option<()> {
        if !what.is_failure_notice() {
            self.held = false;
        }
        self.delivered += 1;
        let id = item(self.delivered);
        let was_waiting_for_room = matches!(self.agent, AgentState::Waiting(Waiting::ForRoom(_)));
        self.agent = agent::next(&self.agent, &AgentEvent::Delivered { item: id, what }).ok()?;
        self.inbox.deliver(id, Seq(self.delivered.into())).ok()?;
        if was_waiting_for_room {
            self.end_room_wait();
        }
        Some(())
    }

    fn end_room_wait(&mut self) {
        if let Some(job) = self.room_wait
            && let Ok(cancelled) = job::next(&job, &JobEvent::Cancelled { by: Actor::Daemon })
        {
            self.room_wait = Some(cancelled);
        }
    }

    fn go_idle_if_done(&mut self) {
        if self.inbox.is_empty()
            && !self.task_open()
            && let Ok(idle) = agent::next(&self.agent, &AgentEvent::WentIdle)
        {
            self.agent = idle;
        }
    }
}

impl Takeover {
    fn run_task(&self, s: &State) -> Option<TaskId> {
        let work = RunModel::work(Some(TASK)).run(s.runs.len());
        (!(self.m.over)(&work, Some(&s.task))).then_some(TASK)
    }

    fn task_event(&self, s: &mut State, event: &TaskEvent) -> Option<()> {
        s.task = (self.m.task)(&s.task, event).ok()?;
        for i in 0..s.runs.len() {
            let r = &s.runs[i];
            let over = r.task == Some(TASK) && (self.m.over)(&r.run(i), Some(&s.task));
            s.runs[i].open &= !over;
        }
        Some(())
    }

    fn verdict(&self, s: &mut State, verdict: Verdict) -> Option<()> {
        let i = s.reviewing()?;
        s.reviewers.push(s.runs[i].agent);
        self.task_event(s, &TaskEvent::Reviewed(verdict))?;
        let lease = Lease {
            run: run_id(i),
            generation: s.runs[i].leases.len() as u32,
        };
        self.apply(s, lease, &LeaseEvent::TurnEnded)?;
        self.apply(
            s,
            lease,
            &LeaseEvent::Retired(RetireReason::AssignmentEnded),
        )
    }

    fn allocate(&self, s: &mut State) -> Option<()> {
        let task = s
            .reused_open()
            .map_or_else(|| self.run_task(s), |_| Some(REUSED));
        let open = s.open_run(task);
        if let Some(live) = s.live_current()
            && Some(State::run_index(live)) != open
        {
            self.apply(
                s,
                live,
                &LeaseEvent::Retired(RetireReason::NextTask(NextTask::Carried)),
            )?;
            s.current = None;
        }
        let fresh = run_id(s.runs.len());
        let lease = (self.m.next_lease)(open.and_then(|i| s.generations(i)), fresh);
        let index = State::run_index(lease);
        if index == s.runs.len() {
            s.runs.push(RunModel::work(task));
        }
        let acting = s.acting();
        let on_task = acting.iter().copied().find(|l| {
            task.is_some() && l.run != lease.run && s.runs[State::run_index(*l)].task == task
        });
        let holding = Holding {
            open: s.runs.get(index)?.open,
            generations: s.runs[index].leases.len() as u32,
            live: s.live_of(index),
            acting: &acting,
            on_task,
        };
        (self.m.grant)(&holding, lease.generation).ok()?;
        if s.reused == Some(index) && s.runs[index].leases.is_empty() {
            s.resumed = std::mem::take(&mut s.kept);
        }
        s.runs[index].leases.push(LeaseState::INITIAL);
        s.current = Some(lease);
        Some(())
    }

    fn daemon_reports(&self, s: &mut State, failure: TaskFailure) {
        s.gave_up = true;
        let report = Report {
            outcome: Outcome::Failed(failure),
            summary: String::new(),
            shown: crate::evidence::Shown::Nothing,
            change: None,
            coverage: Vec::new(),
        };
        if self.task_event(s, &TaskEvent::Reported(report)).is_some() {
            s.reported = true;
        }
    }

    fn apply(&self, s: &mut State, lease: Lease, event: &LeaseEvent) -> Option<()> {
        let index = State::run_index(lease);
        (self.m.admit)(s.live_of(index), lease).ok()?;
        if !s.runs[index].open && matches!(event, LeaseEvent::TurnStarted { .. }) {
            return None;
        }
        let next = (self.m.lease)(s.lease_state(lease), event).ok()?;
        *s.lease_state_mut(lease) = next;
        Some(())
    }

    fn fence(&self, s: &mut State, lease: Lease, event: LeaseEvent) -> Option<()> {
        self.apply(s, lease, &event)?;
        s.current = None;
        if s.in_turn.remove(&lease).is_some() {
            s.inbox.turn_lost(lease);
        }
        Some(())
    }
}

impl Model for Takeover {
    type State = State;
    type Action = Step;

    fn init_states(&self) -> Vec<State> {
        let assignment = Assignment {
            reuse: None,
            delegator: Party::Agent(DELEGATOR),
            parent_run: None,
            assignee: AGENT,
            effort: Effort::High,
            image_generation: false,
            models: vec![],
            parent_tier: None,
            handed_from: None,
        };
        let mut s = State {
            agent: AgentState::INITIAL,
            task: TaskState::InProgress(assignment),
            runs: Vec::new(),
            current: None,
            inbox: Inbox::default(),
            delivered: 0,
            handled: BTreeSet::new(),
            in_turn: BTreeMap::new(),
            failures: 0,
            in_a_row: 0,
            held: false,
            was_held: false,
            gave_up: false,
            nudges: 0,
            room_wait: None,
            deadline_passed: false,
            reported: false,
            message_sent: false,
            no_room_once: false,
            restarted: false,
            planned: false,
            sent_back: false,
            discarded: false,
            reused: None,
            kept: false,
            resumed: false,
            reviewers: Vec::new(),
        };
        s.deliver(InboxItem::Task { task: TASK })
            .expect("a planned agent accepts its first task");
        vec![s]
    }

    fn actions(&self, _: &State, actions: &mut Vec<Step>) {
        actions.extend([
            Step::Message,
            Step::Allocate,
            Step::NothingCompatible,
            Step::CompatibleAgain,
            Step::RoomWaitDeadline,
            Step::StartTurn,
            Step::EndTurn(Then::Report),
            Step::EndTurn(Then::CarryOn),
            Step::EndTurn(Then::Nothing),
            Step::EndLastTurn,
            Step::Fail,
            Step::Retry,
            Step::Restart,
            Step::StaleCall,
            Step::PlanHandoff,
            Step::OpenReview(AGENT),
            Step::OpenReview(DELEGATOR),
            Step::OpenReview(REVIEWER),
            Step::StartReview,
            Step::Accept,
            Step::SendBack,
            Step::Discard,
            Step::Retire,
            Step::Reuse,
        ]);
    }

    fn next_state(&self, s: &State, step: Step) -> Option<State> {
        let mut s = s.clone();
        let needs_lease =
            s.agent == AgentState::Working && s.live_current().is_none() && s.has_work() && !s.held;
        match step {
            Step::Message if !s.message_sent => {
                s.message_sent = true;
                s.deliver(InboxItem::Message {
                    message: crate::id::MessageId::from_u128(1),
                })?;
            }
            Step::Allocate if s.agent == AgentState::Working && s.has_work() && !s.held => {
                self.allocate(&mut s)?
            }
            Step::NothingCompatible if needs_lease && !s.no_room_once => {
                s.no_room_once = true;
                s.agent = agent::next(
                    &s.agent,
                    &AgentEvent::NoRoom(vec![Incompatible::NothingAllowed]),
                )
                .ok()?;
                s.room_wait = Some(JobState::initial(&Schedule::Once {
                    at: Timestamp::from_millis(1),
                }));
            }
            Step::CompatibleAgain => {
                s.agent = agent::next(&s.agent, &AgentEvent::RoomFound).ok()?;
                s.end_room_wait();
            }
            Step::RoomWaitDeadline => {
                let job = s.room_wait?;
                s.room_wait = Some(
                    job::next(
                        &job,
                        &JobEvent::Fired {
                            at: Timestamp::from_millis(1),
                        },
                    )
                    .ok()?,
                );
                s.deadline_passed = true;
            }
            Step::StartTurn => {
                let lease = s.live_current()?;
                let fresh = *s.lease_state(lease) == LeaseState::Starting;
                let items: Vec<_> = s.inbox.waiting().collect();
                if s.agent != AgentState::Working || (items.is_empty() && !(fresh && s.task_open()))
                {
                    return None;
                }
                if fresh && !s.runs[State::run_index(lease)].open {
                    let refused = Failure::Error {
                        detail: String::new(),
                        provider: None,
                    };
                    self.fence(&mut s, lease, LeaseEvent::Failed(refused))?;
                    return Some(s);
                }
                (self.m.give)(&mut s.inbox, &items, lease).ok()?;
                self.apply(
                    &mut s,
                    lease,
                    &LeaseEvent::TurnStarted {
                        given: items.clone(),
                    },
                )?;
                s.in_turn.insert(lease, items);
            }
            Step::EndTurn(then) => {
                let lease = s.live_current()?;
                if *s.lease_state(lease) != LeaseState::Running {
                    return None;
                }
                self.apply(&mut s, lease, &LeaseEvent::TurnEnded)?;
                s.inbox.turn_completed(lease);
                s.handled
                    .extend(s.in_turn.remove(&lease).unwrap_or_default());
                s.in_a_row = 0;
                match then {
                    Then::Report if s.task_open() => {
                        let report = Report {
                            outcome: Outcome::Completed,
                            summary: String::new(),
                            shown: crate::evidence::Shown::Nothing,
                            change: None,
                            coverage: Vec::new(),
                        };
                        self.task_event(&mut s, &TaskEvent::Reported(report))?;
                        s.reported = true;
                    }
                    Then::CarryOn if s.task_open() => {
                        s.nudges += 1;
                        let turns = u32::from(s.nudges);
                        if s.nudges >= NUDGE_LIMIT {
                            self.daemon_reports(&mut s, TaskFailure::NoProgress { turns });
                        } else {
                            s.deliver(InboxItem::Nudge { task: TASK, turns })?;
                        }
                    }
                    Then::Nothing if !s.task_open() => {
                        if let Some(i) = s.reused_open().filter(|i| *i == State::run_index(lease)) {
                            s.runs[i].open = false;
                        }
                    }
                    _ => return None,
                }
                s.go_idle_if_done();
            }
            Step::EndLastTurn => {
                let lease = s.live_current()?;
                if !matches!(s.lease_state(lease), LeaseState::HandingOff(_)) {
                    return None;
                }
                self.fence(&mut s, lease, LeaseEvent::TurnEnded)?;
            }
            Step::Fail if s.failures < MAX_FAILURES => {
                let lease = s.live_current()?;
                let redoing = s.in_turn.get(&lease).cloned();
                self.fence(&mut s, lease, LeaseEvent::Failed(Failure::StreamBroke))?;
                s.failures += 1;
                s.in_a_row += 1;
                if let Some(redoing) = redoing {
                    s.deliver(InboxItem::TurnFailed {
                        task: Some(TASK),
                        failure: Failure::StreamBroke,
                        redoing,
                    })?;
                }
                if run::holds(u32::from(s.in_a_row)) {
                    s.held = true;
                    s.was_held = true;
                }
            }
            Step::Retry if s.held => s.held = false,
            Step::Restart if !s.restarted && s.task_open() => {
                let lease = s.live_current()?;
                s.restarted = true;
                self.fence(
                    &mut s,
                    lease,
                    LeaseEvent::Stopped(StopReason::DaemonRestarted),
                )?;
            }
            Step::StaleCall => {
                let (index, stale) = s.stale().last()?;
                let items: Vec<_> = s.inbox.waiting().collect();
                if items.is_empty() {
                    return None;
                }
                (self.m.admit)(s.live_of(index), stale).ok()?;
                (self.m.give)(&mut s.inbox, &items, stale).ok()?;
            }
            Step::PlanHandoff if !s.planned && s.task_open() => {
                let lease = s.live_current()?;
                s.planned = true;
                self.apply(
                    &mut s,
                    lease,
                    &LeaseEvent::HandoffStarted(PlannedReason::ContextFull),
                )?;
            }
            Step::OpenReview(who) if s.review_run().is_none() => {
                if !(self.m.may_review)(who, Some(&s.task)) {
                    return None;
                }
                let index = s.runs.len();
                s.runs.push(RunModel {
                    agent: who,
                    purpose: RunPurpose::Review,
                    ..RunModel::work(Some(TASK))
                });
                if (self.m.over)(&s.runs[index].run(index), Some(&s.task)) {
                    return None;
                }
            }
            Step::StartReview => {
                let i = s.review_run()?;
                if !s.runs[i].leases.is_empty() {
                    return None;
                }
                let lease = Lease::first(run_id(i));
                s.runs[i].leases.push(LeaseState::INITIAL);
                self.apply(&mut s, lease, &LeaseEvent::Launched { session: None })?;
                self.apply(
                    &mut s,
                    lease,
                    &LeaseEvent::TurnStarted { given: Vec::new() },
                )?;
            }
            Step::Accept if s.reported => {
                self.verdict(&mut s, Verdict::Accept)?;
                self.task_event(
                    &mut s,
                    &TaskEvent::Merged {
                        commit: crate::git::CommitId(String::new()),
                    },
                )?;
            }
            Step::SendBack if s.reported && !s.sent_back => {
                self.verdict(
                    &mut s,
                    Verdict::SendBack {
                        note: String::new(),
                        effort: None,
                    },
                )?;
                s.sent_back = true;
                s.reported = false;
                s.gave_up = false;
                s.in_a_row = 0;
                s.nudges = 0;
                s.deliver(InboxItem::Task { task: TASK })?;
            }
            Step::Discard if s.reported && !s.discarded => {
                self.verdict(
                    &mut s,
                    Verdict::Discard {
                        reason: String::new(),
                    },
                )?;
                s.discarded = true;
            }
            Step::Reuse if s.reused.is_none() && s.reported => {
                let open = s
                    .runs
                    .iter()
                    .position(|r| r.open && r.agent == AGENT)
                    .map(run_id);
                let working = s
                    .live_current()
                    .is_some_and(|l| *s.lease_state(l) != LeaseState::Warm);
                if (self.m.busy)(open, None, working).is_some() {
                    return None;
                }
                if let Some(warm) = s.live_current() {
                    self.apply(
                        &mut s,
                        warm,
                        &LeaseEvent::Retired(RetireReason::AssignmentEnded),
                    )?;
                    s.current = None;
                    s.kept = true;
                }
                s.runs.push(RunModel::work(Some(REUSED)));
                s.reused = Some(s.runs.len() - 1);
                s.deliver(InboxItem::Task { task: REUSED })?;
            }
            Step::Retire if s.agent == AgentState::Idle => {
                let lease = s.live_current()?;
                self.apply(
                    &mut s,
                    lease,
                    &LeaseEvent::Retired(RetireReason::WarmTooLong),
                )?;
                s.current = None;
            }
            _ => return None,
        }
        Some(s)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::always(
                "at most one live lease per run, and at most one live lease per agent",
                |_, s: &State| {
                    s.runs
                        .iter()
                        .all(|r| r.leases.iter().filter(|l| l.is_live()).count() <= 1)
                        && s.acting().len() <= 1
                },
            ),
            Property::always("the live generation is admitted", |m, s: &State| {
                s.acting()
                    .into_iter()
                    .all(|l| (m.m.admit)(Some(l), l).is_ok())
            }),
            Property::always("a stale lease generation is refused", |m, s: &State| {
                s.stale()
                    .all(|(i, stale)| (m.m.admit)(s.live_of(i), stale).is_err())
            }),
            Property::always("at most one open Work run per task", |_, s: &State| {
                s.task_runs().filter(|r| r.open).count() <= 1
            }),
            Property::always(
                "a send back continues the author's same run",
                |_, s: &State| !s.sent_back || s.task_runs().count() <= 1,
            ),
            Property::always(
                "a task is reviewed only by a Review run whose agent is not its author's",
                |_, s: &State| s.reviewers.iter().all(|a| *a != AGENT && *a != DELEGATOR),
            ),
            Property::always("a Review run closes with its verdict", |_, s: &State| {
                s.runs.iter().all(|r| {
                    r.purpose != RunPurpose::Review
                        || !r.open
                        || matches!(
                            s.task,
                            TaskState::InReview(_, _, task::ReviewState::Requested)
                        )
                })
            }),
            Property::always(
                "while a reused run is open its agent holds no other open run",
                |_, s: &State| {
                    s.reused_open().is_none_or(|i| {
                        s.runs
                            .iter()
                            .enumerate()
                            .all(|(j, r)| j == i || !r.open || r.agent != AGENT)
                    })
                },
            ),
            Property::sometimes(
                "a reused run resumes the session its continued run's warm lease ended with, and \
                 finishes its work",
                |_, s: &State| {
                    s.resumed
                        && s.reused
                            .is_some_and(|i| !s.runs[i].open && !s.runs[i].leases.is_empty())
                },
            ),
            Property::sometimes(
                "a takeover gives the same run its next lease generation",
                |_, s: &State| s.task_runs().any(|r| r.leases.len() >= 2),
            ),
            Property::sometimes(
                "the task is done after a send-back, in its one run",
                |_, s: &State| {
                    s.sent_back
                        && s.done_with(|o| *o == Outcome::Completed)
                        && s.task_runs().count() == 1
                },
            ),
            Property::always(
                "every delivered item is waiting or was handled by a completed turn",
                |_, s: &State| {
                    let unhandled: BTreeSet<_> = s.inbox.unhandled().collect();
                    (1..=s.delivered)
                        .map(item)
                        .all(|i| unhandled.contains(&i) != s.handled.contains(&i))
                },
            ),
            Property::always(
                "every delegated task ends in a report to its delegator",
                |m, s: &State| !is_terminal(m, s) || (s.reported && s.task.worked_by().is_none()),
            ),
            Property::always("every inbox item is handled in the end", |m, s: &State| {
                !is_terminal(m, s) || s.inbox.is_empty()
            }),
            Property::always("the agent ends idle, not waiting", |m, s: &State| {
                !is_terminal(m, s) || s.agent == AgentState::Idle
            }),
            Property::sometimes("the task is done after a takeover", |_, s: &State| {
                s.failures > 0 && s.done_with(|o| *o == Outcome::Completed)
            }),
            Property::sometimes(
                "the task is done after a takeover on a daemon restart",
                |_, s: &State| s.restarted && s.done_with(|o| *o == Outcome::Completed),
            ),
            Property::sometimes(
                "the task is done after a planned handoff",
                |_, s: &State| s.planned && s.done_with(|o| *o == Outcome::Completed),
            ),
            Property::sometimes(
                "the task is done after the agent was held for three failures",
                |_, s: &State| s.was_held && s.done_with(|o| *o == Outcome::Completed),
            ),
            Property::always(
                "connection failures never report the task failed",
                |_, s: &State| {
                    !s.reported_with(|o| {
                        matches!(o, Outcome::Failed(TaskFailure::ConnectionFailures(_)))
                    })
                },
            ),
            Property::always(
                "a discarded report never ends the task done",
                |_, s: &State| !(s.discarded && matches!(s.task, TaskState::Done(..))),
            ),
            Property::sometimes("the task is discarded at review", |_, s: &State| {
                s.discarded && matches!(s.task, TaskState::Cancelled(Some(_), Some(_)))
            }),
            Property::sometimes(
                "the task is done after its wait for room passed its deadline",
                |_, s: &State| s.deadline_passed && s.done_with(|o| *o == Outcome::Completed),
            ),
        ]
    }
}

fn rejects_failure_reports(s: &TaskState, e: &TaskEvent) -> Result<TaskState, Rejected> {
    match (s, e) {
        (
            TaskState::InProgress(_),
            TaskEvent::Reported(Report {
                outcome: Outcome::Failed(_),
                ..
            }),
        ) => Err(Rejected {
            machine: crate::MachineKind::Task,
            state: s.name(),
            event: e.name(),
        }),
        _ => task::next(s, e),
    }
}

fn discard_ends_done(s: &TaskState, e: &TaskEvent) -> Result<TaskState, Rejected> {
    match (s, e) {
        (TaskState::InReview(a, r, _), TaskEvent::Reviewed(Verdict::Discard { .. })) => {
            Ok(TaskState::Done(a.clone(), r.clone()))
        }
        _ => task::next(s, e),
    }
}

fn handled_when_given(
    inbox: &mut Inbox,
    items: &[InboxItemId],
    holder: Lease,
) -> Result<(), InboxError> {
    inbox.give(items, holder)?;
    inbox.turn_completed(holder);
    Ok(())
}

fn stop_waits_for_turn(s: &LeaseState, e: &LeaseEvent) -> Result<LeaseState, Rejected> {
    match (s, e) {
        (LeaseState::Running, LeaseEvent::Stopped(_)) => Ok(LeaseState::Running),
        _ => run::next(s, e),
    }
}

fn admits_any_generation(_: Option<Lease>, _: Lease) -> Result<(), Fenced> {
    Ok(())
}

fn admits_nothing(_: Option<Lease>, lease: Lease) -> Result<(), Fenced> {
    Err(Fenced::Ended { lease })
}

fn grants_beside_a_live_lease(h: &Holding<'_>, generation: u32) -> Result<(), Ungranted> {
    run::grantable(
        &Holding {
            live: None,
            acting: &[],
            on_task: None,
            ..*h
        },
        generation,
    )
}

fn always_a_new_run(_: Option<(RunId, u32)>, fresh: RunId) -> Lease {
    Lease::first(fresh)
}

fn over_in_review(run: &Run, task: Option<&TaskState>) -> bool {
    let in_review = matches!(task, Some(TaskState::InReview(_, _, r)) if !r.workers_turn());
    (run.purpose == RunPurpose::Work && in_review) || run::run_over(run, task)
}

fn anyone_reviews(_: AgentId, task: Option<&TaskState>) -> bool {
    matches!(task, Some(TaskState::InReview(..)))
}

fn busy_ignoring_open_runs(
    _: Option<RunId>,
    task: Option<TaskId>,
    working: bool,
) -> Option<NotReusable> {
    NotReusable::agent_busy(None, task, working)
}

fn seeded(name: &str, m: Machines, property: &'static str) {
    refute(
        &format!("takeover with bug {name}"),
        Takeover { m },
        property,
    );
}

#[test]
fn delegated_work_survives_connection_failures() {
    prove("takeover", Takeover { m: REAL });
}

#[test]
fn a_task_that_refuses_failure_reports_is_caught() {
    seeded(
        "rejects_failure_reports",
        Machines {
            task: rejects_failure_reports,
            ..REAL
        },
        "every delegated task ends in a report to its delegator",
    );
}

#[test]
fn a_discard_that_ends_the_task_done_is_caught() {
    seeded(
        "discard_ends_done",
        Machines {
            task: discard_ends_done,
            ..REAL
        },
        "a discarded report never ends the task done",
    );
}

#[test]
fn an_inbox_that_handles_items_when_given_is_caught() {
    seeded(
        "handled_when_given",
        Machines {
            give: handled_when_given,
            ..REAL
        },
        "every delivered item is waiting or was handled by a completed turn",
    );
}

#[test]
fn a_stop_that_leaves_the_lease_running_is_caught() {
    seeded(
        "stop_waits_for_turn",
        Machines {
            lease: stop_waits_for_turn,
            ..REAL
        },
        "every delegated task ends in a report to its delegator",
    );
}

#[test]
fn a_grant_beside_a_live_lease_is_caught() {
    seeded(
        "grants_beside_a_live_lease",
        Machines {
            grant: grants_beside_a_live_lease,
            ..REAL
        },
        "at most one live lease per run, and at most one live lease per agent",
    );
}

#[test]
fn a_fence_that_admits_a_stale_generation_is_caught() {
    let m = Machines {
        admit: admits_any_generation,
        ..REAL
    };
    seeded(
        "admits_any_generation",
        m,
        "a stale lease generation is refused",
    );
    seeded(
        "admits_any_generation",
        m,
        "every inbox item is handled in the end",
    );
}

#[test]
fn a_fence_that_refuses_the_live_generation_is_caught() {
    let m = Machines {
        admit: admits_nothing,
        ..REAL
    };
    seeded("admits_nothing", m, "the live generation is admitted");
    seeded(
        "admits_nothing",
        m,
        "every delegated task ends in a report to its delegator",
    );
}

#[test]
fn a_takeover_that_opens_a_new_run_is_caught() {
    seeded(
        "always_a_new_run",
        Machines {
            next_lease: always_a_new_run,
            ..REAL
        },
        "at most one open Work run per task",
    );
}

#[test]
fn a_run_that_closes_in_review_is_caught() {
    seeded(
        "over_in_review",
        Machines {
            over: over_in_review,
            ..REAL
        },
        "a send back continues the author's same run",
    );
}

#[test]
fn a_review_by_its_author_or_delegator_is_caught() {
    seeded(
        "anyone_reviews",
        Machines {
            may_review: anyone_reviews,
            ..REAL
        },
        "a task is reviewed only by a Review run whose agent is not its author's",
    );
}

#[test]
fn a_reuse_beside_an_open_run_is_caught() {
    seeded(
        "busy_ignoring_open_runs",
        Machines {
            busy: busy_ignoring_open_runs,
            ..REAL
        },
        "while a reused run is open its agent holds no other open run",
    );
}
