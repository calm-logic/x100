use std::collections::{BTreeMap, BTreeSet};

use x100_core::action::{ActionState, Request};
use x100_core::agent::{AgentEvent, AgentState};
use x100_core::comment::Said;
use x100_core::event::{ProjectEvent, Seq};
use x100_core::fold::ProjectState;
use x100_core::fold::{Answer, ChatItem, MessageRecord};
use x100_core::git::CommitId;
use x100_core::id::{AgentId, InboxItemId, JobId, MessageId, RunId, TaskId};
use x100_core::inbox::InboxItem;
use x100_core::job::{Job, JobEvent, JobState, ProjectJob, ProjectRoutine, Schedule};
use x100_core::message::{Message, Route, Written, asks_nothing};
use x100_core::party::{Actor, Party};
use x100_core::run::{Lease, LeaseEvent, LeaseGrant, PlannedReason, RunPurpose};
use x100_core::task::TaskFailure;
use x100_core::thread::{ItemBody, NewThreadItem};
use x100_core::time::{Clock, Timestamp};
use x100_core::tool::ToolCall;

use x100_core::run::RetireReason;
use x100_router::{Upkeep, Warm};

use crate::Shared;
use crate::connection::{Block, Words};
use crate::ctx::Events;
use crate::ids::new_id;
use crate::route;
use crate::settle::deliver;
use crate::tools::report_failed;

pub(crate) fn started(
    state: &ProjectState,
    lease: Lease,
    given: Vec<InboxItemId>,
    refreshed: Vec<ProjectEvent>,
) -> Events {
    let mut out: Events = refreshed.into_iter().map(|e| (Actor::Daemon, e)).collect();
    if let Some(agent) = state.lease(lease).map(|d| d.run.agent) {
        out.extend(route::found(state, agent));
    }
    if let Some(job) = warm_period_job(state, lease) {
        out.push((
            Actor::Daemon,
            ProjectEvent::Job {
                job,
                event: JobEvent::Cancelled { by: Actor::Daemon },
            },
        ));
    }
    out.push((
        Actor::Daemon,
        ProjectEvent::Lease {
            lease,
            event: LeaseEvent::TurnStarted { given },
        },
    ));
    out
}

pub(crate) fn warm_period_job(state: &ProjectState, lease: Lease) -> Option<JobId> {
    state.jobs().find_map(|j| {
        let ours = matches!(
            j.job.does,
            ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { lease: d }) if d == lease
        );
        (ours && matches!(j.state, JobState::Scheduled { .. })).then_some(j.job.id)
    })
}

pub(crate) struct Close {
    pub agent: AgentId,
    pub lease: Lease,
    pub grant: Option<LeaseGrant>,
    pub carried: BTreeSet<TaskId>,
    pub given: Vec<InboxItemId>,
    pub waits_before: usize,
    pub owed_look_before: bool,
    pub last_text: Option<String>,
    pub last_block: Block,
    pub checkpoint: Option<CommitId>,
    pub limit: u32,
    pub observed_cache_ttl: Option<std::time::Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    Warm { until: Timestamp },
    Retired,
    HandOff(PlannedReason),
}

pub(crate) fn close(
    shared: &Shared,
    state: &ProjectState,
    clock: &dyn Clock,
    c: Close,
) -> (Events, After) {
    let warm = Warm {
        lease: c.lease,
        carried: c.carried,
        accepted: false,
        compacted: false,
    };
    let waited = waits_opened(state, c.lease) > c.waits_before;
    let silent = silent_review(
        state,
        c.agent,
        c.lease,
        &c.given,
        c.owed_look_before,
        c.limit,
    );
    let replaced = silent.filter(|t| state.reviews_of_latest_report(*t) < 2);
    let left_to_the_builder = silent
        .filter(|t| replaced.is_none() && state.is_the_builders(*t))
        .is_some();
    let carries_on = carries_on(
        state,
        c.agent,
        c.lease,
        &c.given,
        waited,
        c.owed_look_before,
        c.limit,
    );
    let hand_off = carries_on
        .then(|| route::hand_off_in(shared, state, c.lease, clock.now()))
        .flatten();
    let end: Option<RetireReason> = match route::upkeep_in(shared, state, &warm, clock.now()) {
        _ if replaced.is_some() => Some(RetireReason::AssignmentEnded),
        _ if left_to_the_builder || waits_on_the_builder(state, c.lease) => {
            Some(RetireReason::WaitsOnTheBuilder)
        }
        _ if hand_off.is_some() => None,
        Upkeep::End(why) => Some(why),
        Upkeep::Keep => None,
    };
    let warm_until =
        match (end.is_some() || hand_off.is_some(), &c.grant) {
            (true, _) => None,
            (false, Some(r)) => Some(shared.daemon.with_state(|d| {
                x100_router::warm_until_with(d, r, clock.now(), c.observed_cache_ttl)
            })),
            (false, None) => {
                let lifetime = c.observed_cache_ttl.map_or(x100_router::DEFAULT_WARM, |o| {
                    x100_router::DEFAULT_WARM.max(o)
                });
                Some(clock.now() + lifetime)
            }
        };
    let ending = Ending {
        agent: c.agent,
        lease: c.lease,
        given: c.given,
        waited,
        owed_look_before: c.owed_look_before,
        last_text: c.last_text,
        said: lead_said(state, clock, c.agent, c.lease.run, c.last_block),
        checkpoint: c.checkpoint,
        warm_until,
        limit: c.limit,
    };
    let mut events = ended(state, clock, ending);
    let lease = c.lease;
    if left_to_the_builder {
        let what = NO_FINAL_VERDICT.to_owned();
        events.push((
            Actor::Agent(c.agent),
            ProjectEvent::Run {
                run: lease.run,
                event: x100_core::run::RunEvent::CannotSee { what },
            },
        ));
    }
    let after = match (end, hand_off) {
        (Some(why), _) => {
            let event = LeaseEvent::Retired(why);
            events.push((Actor::Daemon, ProjectEvent::Lease { lease, event }));
            if replaced.is_some() || reviewed(state, c.agent) {
                let event = AgentEvent::Retired;
                let agent = c.agent;
                events.push((Actor::Daemon, ProjectEvent::Agent { agent, event }));
            }
            if let Some(task) = replaced {
                events.extend(crate::tools::review_opened(state, clock, task));
            }
            After::Retired
        }
        (None, Some(reason)) => {
            let event = LeaseEvent::HandoffStarted(reason);
            events.push((Actor::Daemon, ProjectEvent::Lease { lease, event }));
            After::HandOff(reason)
        }
        (None, None) => After::Warm {
            until: warm_until.expect("warm_until is set when keeping warm"),
        },
    };
    (events, after)
}

pub(crate) fn last_turn_ended(
    state: &ProjectState,
    lease: Lease,
    checkpoint: Option<CommitId>,
) -> Events {
    let mut out: Events = checkpoint
        .map(|commit| crate::connection::checkpointed(lease.run, commit))
        .into_iter()
        .collect();
    out.push((
        Actor::Daemon,
        ProjectEvent::Lease {
            lease,
            event: LeaseEvent::TurnEnded,
        },
    ));
    if let Some(job) = warm_period_job(state, lease) {
        let event = JobEvent::Cancelled { by: Actor::Daemon };
        out.push((Actor::Daemon, ProjectEvent::Job { job, event }));
    }
    out
}

fn carries_on(
    state: &ProjectState,
    agent: AgentId,
    lease: Lease,
    given: &[InboxItemId],
    waited: bool,
    owed_look_before: bool,
    limit: u32,
) -> bool {
    matches!(
        stopped(state, agent, lease, given, waited, owed_look_before, limit),
        Some(Stopped::Nudged { .. })
    )
}

enum Stopped {
    Nudged { task: TaskId, turns: u32 },
    GivenUp { task: TaskId, turns: u32 },
}

fn looked_this_turn(
    state: &ProjectState,
    agent: AgentId,
    lease: Lease,
    owed_look_before: bool,
) -> bool {
    owed_look_before && reviewing(state, lease).is_some_and(|task| !state.owes_a_look(agent, task))
}

fn stopped(
    state: &ProjectState,
    agent: AgentId,
    lease: Lease,
    given: &[InboxItemId],
    waited: bool,
    owed_look_before: bool,
    limit: u32,
) -> Option<Stopped> {
    let task = unfinished(state, agent, lease, waited)?;
    let looked = looked_this_turn(state, agent, lease, owed_look_before);
    let turns = if looked {
        1
    } else {
        nudged(state, agent, given, task) + 1
    };
    if looked || turns < limit {
        return Some(Stopped::Nudged { task, turns });
    }
    reviewing(state, lease)
        .is_none()
        .then_some(Stopped::GivenUp { task, turns })
}

pub(crate) fn gives_up(state: &ProjectState, c: &Close) -> bool {
    let waited = waits_opened(state, c.lease) > c.waits_before;
    matches!(
        stopped(
            state,
            c.agent,
            c.lease,
            &c.given,
            waited,
            c.owed_look_before,
            c.limit,
        ),
        Some(Stopped::GivenUp { .. })
    )
}

fn reviewing(state: &ProjectState, lease: Lease) -> Option<TaskId> {
    let run = state.run(lease.run)?;
    (run.run.purpose == RunPurpose::Review && run.is_open())
        .then_some(run.run.task)
        .flatten()
}

fn waits_on_the_builder(state: &ProjectState, lease: Lease) -> bool {
    state
        .run(lease.run)
        .is_some_and(|r| r.is_open() && r.cannot_see.is_some())
}

fn reviewed(state: &ProjectState, agent: AgentId) -> bool {
    state.review_run_of(agent).is_some_and(|r| !r.is_open())
}

pub(crate) fn interrupted(
    state: &ProjectState,
    clock: &dyn Clock,
    agent: AgentId,
    lease: Lease,
    warm: std::time::Duration,
) -> (Events, After) {
    let of_the_lease = |event| (Actor::Daemon, ProjectEvent::Lease { lease, event });
    let of_the_agent = |event| (Actor::Daemon, ProjectEvent::Agent { agent, event });
    let mut events = vec![of_the_lease(LeaseEvent::TurnInterrupted)];
    if reviewed(state, agent) {
        let over = LeaseEvent::Retired(RetireReason::AssignmentEnded);
        events.push(of_the_lease(over));
        if state
            .agent(agent)
            .is_some_and(|a| a.state == AgentState::Working)
        {
            events.push(of_the_agent(AgentEvent::WentIdle));
        }
        events.push(of_the_agent(AgentEvent::Retired));
        return (events, After::Retired);
    }
    let until = clock.now() + warm;
    let job = Job {
        id: new_id(clock, JobId::new),
        when: Schedule::Once { at: until },
        does: ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { lease }),
    };
    events.push((Actor::Daemon, ProjectEvent::JobScheduled(job)));
    (events, After::Warm { until })
}

const NO_FINAL_VERDICT: &str = "The final review of the finished work stopped several times with \
     no verdict. The work itself is reported and on main: look at it and decide.";

fn silent_review(
    state: &ProjectState,
    agent: AgentId,
    lease: Lease,
    given: &[InboxItemId],
    owed_look_before: bool,
    limit: u32,
) -> Option<TaskId> {
    let task = reviewing(state, lease)?;
    if looked_this_turn(state, agent, lease, owed_look_before) {
        return None;
    }
    let stalled = unfinished(state, agent, lease, false).is_some()
        && nudged(state, agent, given, task) + 1 >= limit;
    stalled.then_some(task)
}

fn expects_reply(state: &ProjectState, agent: AgentId, task: TaskId) -> bool {
    use x100_core::task::TaskState;
    if state.is_lead(agent)
        && state
            .open_questions()
            .any(|m| state.message_target(m.message.id) == state.task_target(task))
    {
        return true;
    }
    let Some(parent) = state.task(task) else {
        return false;
    };
    parent.children.iter().any(|child| {
        let Some(child) = state.task(*child) else {
            return false;
        };
        let (TaskState::Pending(a) | TaskState::InProgress(a) | TaskState::InReview(a, ..)) =
            &child.state
        else {
            return false;
        };
        a.delegator == Party::Agent(agent) && a.assignee != agent
    })
}

fn unfinished(state: &ProjectState, agent: AgentId, lease: Lease, waited: bool) -> Option<TaskId> {
    let a = state.agent(agent)?;
    if let Some(task) = reviewing(state, lease) {
        let quiet = a.inbox.unread_steers(lease).next().is_none();
        return (quiet && !waits_on_the_builder(state, lease)).then_some(task);
    }
    let pinned = state.lease(lease).and_then(|d| d.run.task);
    let task = match pinned {
        Some(t) => a.open_tasks.contains(&t).then_some(t)?,
        None if state.is_lead(agent) => state
            .work_in(agent, state.agent_thread(agent).into())
            .or_else(|| a.open_tasks.last().copied())?,
        None => *a.open_tasks.last()?,
    };
    let task = if expects_reply(state, agent, task) {
        if pinned.is_some() {
            return None;
        }
        a.open_tasks
            .iter()
            .rev()
            .copied()
            .find(|id| !expects_reply(state, agent, *id))?
    } else {
        task
    };
    let to_come = a.inbox.waiting().any(|i| {
        a.inbox.wakes(i)
            && matches!(a.items.get(&i), Some(InboxItem::Task { task: t } | InboxItem::Raised { task: t } | InboxItem::Nudge { task: t, .. }) if *t == task)
    });
    let answer_to_come = waited && a.inbox.has_waking_item();
    let steered = a.inbox.unread_steers(lease).next().is_some();
    (!answer_to_come && a.waits.is_empty() && !to_come && !steered).then_some(task)
}

pub(crate) fn waits_opened(state: &ProjectState, lease: Lease) -> usize {
    state
        .actions()
        .filter(|a| a.state == ActionState::CarriedOut)
        .filter(|a| {
            matches!(&a.action.request,
                Request::Tool { lease: d, call: ToolCall::Wait { .. } } if *d == lease)
        })
        .count()
}

pub(crate) struct Ending {
    pub agent: AgentId,
    pub lease: Lease,
    pub given: Vec<InboxItemId>,
    pub waited: bool,
    pub owed_look_before: bool,
    pub last_text: Option<String>,
    pub said: Option<(Actor, ProjectEvent)>,
    pub checkpoint: Option<CommitId>,
    pub warm_until: Option<Timestamp>,
    pub limit: u32,
}

pub(crate) fn ended(state: &ProjectState, clock: &dyn Clock, e: Ending) -> Events {
    let mut out = Vec::new();
    if let Some(commit) = e.checkpoint {
        out.push(crate::connection::checkpointed(e.lease.run, commit));
    }
    let answered = e.said.is_some();
    out.extend(e.said);
    out.push((
        Actor::Daemon,
        ProjectEvent::Lease {
            lease: e.lease,
            event: LeaseEvent::TurnEnded,
        },
    ));
    if let Some(a) = state.agent(e.agent) {
        let mut closed: Option<TaskId> = None;
        match stopped(
            state,
            e.agent,
            e.lease,
            &e.given,
            e.waited,
            e.owed_look_before,
            e.limit,
        ) {
            Some(Stopped::Nudged { task, turns }) => {
                out.push(deliver(clock, e.agent, InboxItem::Nudge { task, turns }));
            }
            Some(Stopped::GivenUp { task, turns }) => {
                let mut summary = format!(
                    "Its agent stopped {turns} times in a row with the task neither reported nor waited on."
                );
                let private = state.is_lead(e.agent);
                if let Some(text) = e.last_text.as_deref().filter(|_| !private) {
                    let snippet = clip_output(text);
                    if !snippet.is_empty() {
                        summary.push_str(&format!(" Last output: {snippet}"));
                    }
                }
                let failure = TaskFailure::NoProgress { turns };
                out.extend(report_failed(state, clock, task, failure, summary));
                closed = Some(task);
            }
            None => {}
        }
        let open = a
            .open_tasks
            .iter()
            .any(|t| Some(*t) != closed && !expects_reply(state, e.agent, *t));
        let woken = match unanswered(state, e.agent, &e.given, e.waited).filter(|_| !answered) {
            Some((messages, turns)) if turns >= e.limit => {
                let thread = messages
                    .first()
                    .and_then(|id| state.message(*id)?.message.thread);
                out.push(route::notice_in(
                    clock,
                    not_answered(state, &messages),
                    thread,
                ));
                false
            }
            Some((messages, turns)) => {
                let what = InboxItem::Unanswered { messages, turns };
                out.push(deliver(clock, e.agent, what));
                true
            }
            None => false,
        };
        let nothing_waiting =
            !a.inbox.has_waking_item() && a.inbox.unread_steers(e.lease).next().is_none();
        let next = if !a.waits.is_empty() {
            Some(AgentEvent::StillWaiting)
        } else {
            (!open).then_some(AgentEvent::WentIdle)
        };
        let idle = a.state == AgentState::Working && nothing_waiting && !woken;
        if let Some(event) = next.filter(|_| idle) {
            if event == AgentEvent::WentIdle {
                out.extend(answered_from_above(
                    state,
                    clock,
                    e.agent,
                    e.last_text.as_deref(),
                ));
            }
            out.push((
                Actor::Daemon,
                ProjectEvent::Agent {
                    agent: e.agent,
                    event,
                },
            ));
        }
    }
    if let Some(at) = e.warm_until {
        let job = Job {
            id: new_id(clock, JobId::new),
            when: Schedule::Once { at },
            does: ProjectJob::Routine(ProjectRoutine::EndWarmPeriod { lease: e.lease }),
        };
        out.push((Actor::Daemon, ProjectEvent::JobScheduled(job)));
    }
    out
}

pub(crate) fn lead_said(
    state: &ProjectState,
    clock: &dyn Clock,
    agent: AgentId,
    run: RunId,
    block: Block,
) -> Option<(Actor, ProjectEvent)> {
    if !state.is_lead(agent) {
        return None;
    }
    let waits_before = block.waits_before;
    let public = |w: &Words| !state.lead_reflected(w.stored, waits_before);
    let mut latest_first = std::iter::once(block.words).chain(block.earlier.into_iter().rev());
    let mut words = latest_first.find(|words| words.is_empty() || words.iter().any(public))?;
    words.retain(public);
    if is_sent(state, run, &words) {
        return None;
    }
    let last = words.last()?;
    let at = last.at;
    let after = state.lead_answers(last.stored, waits_before)?;
    let (items, texts): (Vec<String>, Vec<String>) =
        words.into_iter().map(|w| (w.row, w.text)).unzip();
    let body = texts.join("\n\n").trim().to_owned();
    if state.lead_says_again(after, &body) {
        return None;
    }
    let written = Written {
        run,
        items,
        at,
        after,
    };
    let message = Message {
        id: new_id(clock, MessageId::new),
        outside: None,
        route: Route::LeadToBuilder,
        body,
        attachments: Vec::new(),
        in_reply_to: None,
        question: None,
        thread: state.lead_thread_at(after),
        written: Some(written),
    };
    Some((Actor::Agent(agent), ProjectEvent::MessageSent(message)))
}

fn is_sent(state: &ProjectState, run: RunId, words: &[Words]) -> bool {
    state
        .messages()
        .filter_map(|m| m.message.written.as_ref())
        .any(|w| w.run == run && words.iter().any(|b| w.items.contains(&b.row)))
}

pub(crate) fn steers_unread(
    state: &ProjectState,
    clock: &dyn Clock,
    lease: Lease,
) -> (Events, Vec<NewThreadItem>) {
    let mut told = (Vec::new(), Vec::new());
    let closed = state.run(lease.run).is_some_and(|r| !r.is_open());
    let Some(d) = state.lease(lease).filter(|_| closed) else {
        return told;
    };
    let Some(a) = state.agent(d.run.agent) else {
        return told;
    };
    let task = d.run.task.and_then(|t| state.task(t));
    let on = task.map_or_else(
        || "its run".to_owned(),
        |t| format!("its run on “{}”", t.task.title),
    );
    for item in a.inbox.unread_steers(lease) {
        let Some((sender, said)) = a.items.get(&item).and_then(|i| steer_of(state, i)) else {
            continue;
        };
        let then = match a.state {
            AgentState::Retired => "it has retired, so it will not read it",
            _ => "it waits in its inbox",
        };
        let text = format!(
            "{} did not read your steer before {on} closed; {then}: “{}”",
            a.name,
            clip(&said)
        );
        match (sender, task) {
            (Party::Builder, _) => told.0.push(route::notice(clock, text)),
            (Party::Agent(_), Some(t)) => told.1.push(NewThreadItem::for_task(
                t.task.id,
                format!("x100:{lease}:steer_unread:{item}"),
                Some(a.id),
                "daemon",
                clock.now(),
                ItemBody::TaskNote {
                    kind: "steer_unread".into(),
                    text,
                },
            )),
            (Party::Agent(_), None) => {}
        }
    }
    told
}

fn steer_of(state: &ProjectState, item: &InboxItem) -> Option<(Party, String)> {
    match item {
        InboxItem::Message { message } => {
            let m = &state.message(*message)?.message;
            let sender = match m.route {
                Route::BuilderToAgent { .. } => Party::Builder,
                Route::Between { from, .. } => Party::Agent(from),
                _ => return None,
            };
            Some((sender, m.body.clone()))
        }
        InboxItem::Comment { on, comment } => state.thread(on.clone())?.iter().find_map(|e| {
            e.comment()
                .filter(|c| c.id == *comment)
                .map(|c| (c.by, c.body.clone()))
        }),
        _ => None,
    }
}

fn unanswered(
    state: &ProjectState,
    agent: AgentId,
    given: &[InboxItemId],
    waited: bool,
) -> Option<(Vec<MessageId>, u32)> {
    let project = state.project()?;
    let a = state.agent(agent)?;
    let holds_work = state.has_work_in(agent, state.input_target(given));
    let takes_it_up = holds_work && !waited && !state.lead_ends_reflecting();
    if project.lead != agent || takes_it_up {
        return None;
    }
    let mut before = 0;
    let mut messages: Vec<MessageId> = Vec::new();
    for item in given.iter().filter_map(|i| a.items.get(i)) {
        match item {
            InboxItem::Message { message } => messages.push(*message),
            InboxItem::Unanswered { messages: m, turns } => {
                before = before.max(*turns);
                messages.extend(m);
            }
            _ => {}
        }
    }
    let place = |m: &MessageId| {
        state
            .chat()
            .iter()
            .position(|c| c.item == ChatItem::Message(*m))
    };
    messages.sort_by_key(place);
    messages.dedup();
    messages.retain(|m| state.message(*m).is_some_and(|r| r.answer == Answer::Read));
    (!messages.is_empty()).then_some((messages, before + 1))
}

const NO_WORDS: &str = "It read this message and stopped without writing anything.";

fn answered_from_above(
    state: &ProjectState,
    clock: &dyn Clock,
    agent: AgentId,
    last_text: Option<&str>,
) -> Events {
    let body = last_text
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or(NO_WORDS);
    owed_above(state, agent)
        .into_iter()
        .flat_map(|(to, asked)| {
            let id = new_id(clock, MessageId::new);
            let mut message = Message::new(id, Route::Between { from: agent, to }, body.to_owned());
            message.in_reply_to = Some(asked.message.id);
            message.thread = asked.message.thread;
            [
                (Actor::Agent(agent), ProjectEvent::MessageSent(message)),
                deliver(clock, to, InboxItem::Message { message: id }),
            ]
        })
        .collect()
}

fn owed_above(state: &ProjectState, agent: AgentId) -> BTreeMap<AgentId, &MessageRecord> {
    let mut latest: BTreeMap<AgentId, &MessageRecord> = BTreeMap::new();
    let mut said: BTreeMap<AgentId, Seq> = BTreeMap::new();
    for m in state.messages() {
        match m.message.route {
            Route::Between { from, to } if to == agent => {
                let newest = latest.entry(from).or_insert(m);
                if m.seq > newest.seq {
                    *newest = m;
                }
            }
            Route::Between { from, to } if from == agent => {
                let last = said.entry(to).or_insert(m.seq);
                *last = m.seq.max(*last);
            }
            _ => {}
        }
    }
    latest.retain(|from, m| {
        let retired = state
            .agent(*from)
            .is_none_or(|a| a.state == AgentState::Retired);
        !retired
            && state.descends_from(agent, *from)
            && !asks_nothing(&m.message.body)
            && said.get(from).is_none_or(|last| *last < m.seq)
            && !reported_since(state, agent, m.seq)
    });
    latest
}

fn reported_since(state: &ProjectState, agent: AgentId, seq: Seq) -> bool {
    state.tasks().any(|t| {
        t.thread
            .iter()
            .any(|e| e.seq > seq && matches!(e.said, Said::Report { by, .. } if by == agent))
    })
}

fn not_answered(state: &ProjectState, messages: &[MessageId]) -> String {
    let quoted: Vec<String> = messages
        .iter()
        .filter_map(|m| state.message(*m))
        .map(|m| format!("\"{}\"", clip(&m.message.body)))
        .collect();
    format!(
        "The project lead ended its turns without answering {}. Ask again, or see the Log for what it \
         did.",
        quoted.join(" and ")
    )
}

fn clip(body: &str) -> String {
    const CHARS: usize = 80;
    let line = body.lines().next().unwrap_or_default();
    match line.char_indices().nth(CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

fn clip_output(body: &str) -> String {
    const CHARS: usize = 400;
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(CHARS) {
        Some((end, _)) => format!("{}…", flat[..end].trim_end()),
        None => flat,
    }
}

fn nudged(state: &ProjectState, agent: AgentId, given: &[InboxItemId], task: TaskId) -> u32 {
    let Some(a) = state.agent(agent) else {
        return 0;
    };
    given
        .iter()
        .filter_map(|i| match a.items.get(i) {
            Some(InboxItem::Nudge { task: t, turns }) if *t == task => Some(*turns),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    use x100_core::comment::Target;
    use x100_core::effort::Effort;
    use x100_core::event::{Envelope, Seq};
    use x100_core::id::CommentId;
    use x100_core::run::Via;
    use x100_core::signal::{Reflection, Trigger};
    use x100_core::task::{Outcome, TaskEvent};
    use x100_core::testing::{LogBuilder, fernleaf};
    use x100_core::time::FakeClock;

    fn said(b: &LogBuilder, agent: AgentId, run: RunId, rows: &[(&str, Seq)]) -> Option<String> {
        let words = rows
            .iter()
            .map(|(text, stored)| Words {
                row: (*text).to_owned(),
                text: (*text).to_owned(),
                at: b.now(),
                stored: *stored,
            })
            .collect();
        let block = Block {
            words,
            ..Block::default()
        };
        let clock = FakeClock::new(b.now());
        match lead_said(b.state(), &clock, agent, run, block)?.1 {
            ProjectEvent::MessageSent(m) => Some(m.body),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn prose_about_a_reflection_is_left_out_of_the_answer_to_a_message_that_waits() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log.clone());
        let lead = b.state().live_leases().find(|d| d.run.agent == f.lead);
        let lease = lead.expect("the project lead has a live connection").lease;
        let task = b.open_delegated(
            Party::Builder,
            f.lead,
            "Reflect",
            "Look back.",
            Effort::High,
        );
        let reflection = Reflection {
            task,
            trigger: Trigger::Builder,
        };
        b.push(Actor::Builder, ProjectEvent::ReflectionStarted(reflection));
        b.turn(lease, 1_000, |_| {});
        b.builder_says("What colour is the footer?", None);
        b.turn(lease, 1_000, |b| {
            let public = b.state().seq().unwrap();
            let comment = InboxItem::Comment {
                on: Target::Task(task),
                comment: CommentId::from_u128(1),
            };
            let items = vec![b.deliver(f.lead, comment)];
            let given = LeaseEvent::ItemsGiven {
                given: items.clone(),
                via: Via::Steer,
            };
            for event in [given, LeaseEvent::SteerRead { items }] {
                b.push(Actor::Daemon, ProjectEvent::Lease { lease, event });
            }
            let private = b.state().seq().unwrap();
            let secret = ("PRIVATE", private);
            assert_eq!(said(b, f.lead, lease.run, &[secret]), None);
            let both = [("The footer is blue.", public), secret];
            assert_eq!(
                said(b, f.lead, lease.run, &both).as_deref(),
                Some("The footer is blue.")
            );
        });
    }

    #[test]
    fn an_answer_before_a_reflections_report_is_the_message_whatever_is_written_after_it() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log.clone());
        let lead = b.state().live_leases().find(|d| d.run.agent == f.lead);
        let lease = lead.expect("the project lead has a live connection").lease;
        let task = b.open_delegated(
            Party::Builder,
            f.lead,
            "Reflect",
            "Look back.",
            Effort::High,
        );
        let reflection = Reflection {
            task,
            trigger: Trigger::Builder,
        };
        b.push(Actor::Builder, ProjectEvent::ReflectionStarted(reflection));
        b.turn(lease, 1_000, |_| {});
        b.builder_says("Make it blue.", None);
        b.turn(lease, 1_000, |b| {
            let row = |text: &str, b: &LogBuilder| Words {
                row: text.to_owned(),
                text: text.to_owned(),
                at: b.now(),
                stored: b.state().seq().unwrap(),
            };
            let answer = row("Blue it is.", b);
            b.report(lease, task, "Nothing to change.");
            let block = Block {
                words: vec![row("PRIVATE", b)],
                earlier: vec![vec![answer]],
                waits_before: None,
            };
            let clock = FakeClock::new(b.now());
            let said = lead_said(b.state(), &clock, f.lead, lease.run, block);
            let Some((_, ProjectEvent::MessageSent(m))) = said else {
                panic!("{said:?}");
            };
            assert_eq!(m.body, "Blue it is.");
        });
    }

    #[test]
    fn an_agent_can_yield_to_its_delegates_but_a_leaf_still_needs_to_finish() {
        let f = fernleaf();
        let state = ProjectState::fold(&f.log).unwrap();
        assert!(expects_reply(&state, f.tech, f.site));
        assert!(!expects_reply(&state, f.backend, f.api));
    }

    #[test]
    fn a_delegating_task_in_primary_yields_without_suppressing_another_conversations_reminder() {
        let f = fernleaf();
        let mut b = LogBuilder::after(f.log);
        let lease = b
            .state()
            .live_leases()
            .find(|d| d.run.agent == f.lead)
            .unwrap()
            .lease;
        b.turn(lease, 1000, |_| {});
        assert!(
            b.state()
                .has_work_in(f.lead, x100_core::message::ChatTarget::Primary)
        );
        let root = b.builder_starts_thread("When is the next release?");
        let given = b
            .state()
            .agent(f.lead)
            .unwrap()
            .inbox
            .waiting()
            .collect::<Vec<_>>();
        b.turn(lease, 1000, |b| {
            assert_eq!(
                unanswered(b.state(), f.lead, &given, false),
                Some((vec![root], 1))
            );
            let input = crate::pack::turn_input(b.state(), f.lead, None, &given, &[]);
            assert!(!input.contains("Current task: "), "{input}");
            let primary = b.state().current_task(f.lead).unwrap().task.id;
            assert!(expects_reply(b.state(), f.lead, primary));
            assert_eq!(unfinished(b.state(), f.lead, lease, false), None);
            assert_eq!(
                b.state().task_target(primary),
                x100_core::message::ChatTarget::Primary
            );
            let mut task = b.state().task(primary).unwrap().task.clone();
            let id = b.id(TaskId::new);
            task.id = id;
            task.conversation = Some(root);
            let opening = crate::builder::the_leads(b.state(), f.lead);
            b.push(Actor::Builder, ProjectEvent::TaskOpened { task, opening });
            assert_eq!(unfinished(b.state(), f.lead, lease, false), Some(id));
            let input = crate::pack::turn_input(b.state(), f.lead, None, &given, &[]);
            assert!(input.ends_with(&format!("Current task: {id}")), "{input}");
            assert_eq!(unanswered(b.state(), f.lead, &given, false), None);
        });
    }

    #[test]
    fn no_progress_failure_report_carries_the_agents_last_output() {
        let f = fernleaf();
        let mut state = ProjectState::fold(&f.log).expect("fernleaf folds");
        let clock = FakeClock::new(f.log.last().unwrap().at);
        let agent = f.backend;
        let task = f.api;
        let lease = state
            .agent(agent)
            .and_then(|a| a.leases.last().copied())
            .expect("backend has a connection");
        let nudge_id = InboxItemId::from_u128(0xdead_beef);
        let seq = Seq(state.seq().unwrap().0 + 1);
        state
            .apply(&Envelope {
                seq,
                at: clock.now(),
                by: Actor::Daemon,
                event: ProjectEvent::Agent {
                    agent,
                    event: AgentEvent::Delivered {
                        item: nudge_id,
                        what: InboxItem::Nudge { task, turns: 2 },
                    },
                },
            })
            .expect("deliver nudge");
        state
            .apply(&Envelope {
                seq: Seq(seq.0 + 1),
                at: clock.now(),
                by: Actor::Daemon,
                event: ProjectEvent::Lease {
                    lease,
                    event: LeaseEvent::TurnStarted {
                        given: vec![nudge_id],
                    },
                },
            })
            .expect("start the turn with the nudge");
        let events = ended(
            &state,
            &clock,
            Ending {
                agent,
                lease,
                given: vec![nudge_id],
                waited: false,
                owed_look_before: false,
                said: None,
                last_text: Some(
                    "Command host failed:\n  /home/ant/.local/bin/codex-code-mode-host is missing."
                        .into(),
                ),
                checkpoint: None,
                warm_until: None,
                limit: 3,
            },
        );
        let report = events
            .iter()
            .find_map(|(_, ev)| match ev {
                ProjectEvent::Task {
                    task: t,
                    event: TaskEvent::Reported(r),
                } if *t == task => Some(r),
                _ => None,
            })
            .expect("task reported failed");
        assert!(matches!(
            report.outcome,
            Outcome::Failed(TaskFailure::NoProgress { turns: 3 })
        ));
        assert!(
            report.summary.contains("codex-code-mode-host is missing."),
            "failure summary should carry last output: {}",
            report.summary
        );
    }
}
