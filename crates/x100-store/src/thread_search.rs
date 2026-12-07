use std::collections::{BTreeMap, BTreeSet};

use x100_core::comment::Target;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::id::{AgentId, DriverId, TaskId};
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::task::{TaskEvent, Verdict};
use x100_core::task_search::TaskStatus;
use x100_core::thread::{Capture, InputKind, ItemBody, Partial, SubEnd, ThreadKey, ThreadState};
use x100_core::thread_search::{BlockKind, Passage, Query, Reference, ThreadKind};

use crate::threads::ItemFilter;
use crate::{ProjectStore, Result};

#[derive(Clone, Copy)]
pub enum Reader {
    Builder,
    Run {
        agent: AgentId,
        driver: DriverId,
        task: Option<TaskId>,
    },
}

impl Reader {
    fn task(self, state: &ProjectState, task: TaskId) -> bool {
        match self {
            Self::Builder => true,
            Self::Run {
                agent,
                task: current,
                ..
            } => {
                current == Some(task)
                    || state.task(task).is_some_and(|t| {
                        (t.merged.is_some() && TaskStatus::of(state, t) == TaskStatus::Done)
                            || t.task.raised_by == Party::Agent(agent)
                            || t.state.assignment().is_some_and(|a| {
                                a.assignee == agent || a.delegated_by(Party::Agent(agent))
                            })
                    })
            }
        }
    }
}

fn task_text(event: TaskEvent) -> Option<String> {
    match event {
        TaskEvent::Cancelled { reason } | TaskEvent::Reviewed(Verdict::Discard { reason }) => {
            Some(reason)
        }
        TaskEvent::Reported(report) => Some(report.summary),
        TaskEvent::ProgressNoted(progress) => Some(progress.note),
        TaskEvent::Reviewed(Verdict::SendBack { note, .. }) => Some(note),
        TaskEvent::MergeFailed { conflict, .. } => Some(conflict),
        _ => None,
    }
}

fn passage(reference: Reference, kind: BlockKind, quote: String) -> Passage {
    Passage {
        reference,
        kind,
        quote,
        child: None,
        model: None,
        outcome: None,
        capture: None,
        context_tokens: None,
        child_state: None,
        last_active: None,
        landed: None,
        task_state: None,
    }
}

fn agent_of(by: Party) -> Option<AgentId> {
    match by {
        Party::Agent(agent) => Some(agent),
        Party::Builder => None,
    }
}

fn visible(q: &Query, p: &Passage, state: &ProjectState, reader: Reader) -> bool {
    let r = &p.reference;
    let task_child = q.kind == Some(BlockKind::Subagent)
        && p.child.is_some()
        && r.task
            .is_some_and(|t| q.thread.as_ref().is_some_and(|id| id == &t.to_string()));
    let own_task_link = match reader {
        Reader::Run {
            agent,
            driver,
            task: Some(task),
        } if p.kind == BlockKind::Subagent => {
            r.thread_kind == ThreadKind::Task
                && r.thread == task.to_string()
                && q.thread
                    .as_ref()
                    .is_some_and(|id| id == &ThreadKey::driver(agent, driver).to_string())
        }
        _ => false,
    };
    q.thread_kind.is_none_or(|v| {
        v == r.thread_kind
            || (task_child && v == ThreadKind::Task)
            || (own_task_link && v == ThreadKind::Agent)
    }) && q.kind.is_none_or(|v| v == p.kind)
        && q.thread
            .as_ref()
            .is_none_or(|v| v == &r.thread || task_child || own_task_link)
        && q.agent.is_none_or(|v| Some(v) == r.agent)
        && q.role.as_ref().is_none_or(|v| {
            r.agent
                .and_then(|a| state.agent(a))
                .is_some_and(|a| &a.role == v)
        })
        && q.task.is_none_or(|v| Some(v) == r.task)
        && q.task_state.is_none_or(|v| Some(v) == p.task_state)
        && q.landed.is_none_or(|v| Some(v) == p.landed)
        && q.author.as_ref().is_none_or(|v| v == &r.author)
        && q.since.is_none_or(|v| v <= r.time)
        && q.until.is_none_or(|v| r.time <= v)
        && q.after.is_none_or(|v| r.position > v)
        && q.before.is_none_or(|v| r.position < v)
        && q.around
            .as_ref()
            .is_none_or(|a| a.thread == r.thread && a.thread_kind == r.thread_kind)
}

fn delegated_task(
    state: &ProjectState,
    reader: Reader,
    id: TaskId,
    assignment: &x100_core::task::Assignment,
    seq: u64,
    at: x100_core::time::Timestamp,
) -> Option<Passage> {
    let parent_agent = agent_of(assignment.delegator)?;
    let child = state.task(id)?;
    let parent = child.task.parent?;
    if !reader.task(state, id) || !reader.task(state, parent) {
        return None;
    }
    if let Reader::Run { agent, task, .. } = reader
        && (agent != parent_agent || task != Some(parent))
    {
        return None;
    }
    let mut row = passage(
        Reference {
            thread_kind: ThreadKind::Task,
            thread: parent.to_string(),
            agent: Some(parent_agent),
            task: Some(id),
            run: None,
            turn: None,
            position: seq,
            author: parent_agent.to_string(),
            time: at,
        },
        BlockKind::Subagent,
        format!("{} {}", child.task.title, child.task.ask),
    );
    row.child = Some(id.to_string());
    row.outcome = child
        .state
        .report()
        .map(|r| r.summary.clone())
        .or_else(|| child.discarded.clone());
    row.capture = Some(Capture::Partial {
        why: vec![Partial::SummaryOnly],
    });
    let last_driver = state
        .drivers()
        .filter(|d| d.driver.agent == assignment.assignee && d.task == Some(id))
        .max_by_key(|d| d.started);
    row.context_tokens = last_driver.and_then(|d| d.context.map(|c| c.used));
    row.model = last_driver.map(|d| d.driver.model.0.clone());
    row.last_active = [
        Some(at),
        child.done_at,
        child.thread.last().map(|e| e.at),
        last_driver.map(|d| d.ended.unwrap_or(d.started)),
    ]
    .into_iter()
    .flatten()
    .max();
    Some(row)
}

fn matches_words(text: &str, query: &str) -> bool {
    let lower = text.to_lowercase();
    query
        .split_whitespace()
        .take(32)
        .all(|word| lower.contains(&word.to_lowercase()))
}

impl ProjectStore {
    pub fn search_threads(
        &self,
        reader: Reader,
        q: &Query,
        redact: impl Fn(&str) -> String,
    ) -> Result<Vec<Passage>> {
        let state = self.log.state();
        let chief = state.project().map(|p| p.ceo);
        let chief_chat = match reader {
            Reader::Builder => true,
            Reader::Run { agent, task, .. } => {
                Some(agent) == chief
                    && task.is_none_or(|id| {
                        state.task(id).is_some_and(|t| {
                            t.task.raised_by == Party::Builder
                                && t.state.assignment().is_some_and(|a| a.assignee == agent)
                        })
                    })
            }
        };
        let query_text = q
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut rows = Vec::new();
        let mut hidden = BTreeSet::new();
        let mut delegated = BTreeMap::new();
        let mut cursor = None;
        loop {
            let events = self.log.thread_sources(cursor, 256)?;
            if events.is_empty() {
                break;
            }
            for event in events {
                cursor = Some(event.seq);
                if q.kind == Some(BlockKind::Subagent) {
                    let edge = match &event.event {
                        ProjectEvent::TaskOpened {
                            task,
                            opening: x100_core::task::Opening::Delegated(a),
                        } => Some((task.id, a)),
                        ProjectEvent::Task {
                            task,
                            event: TaskEvent::Delegated(a),
                        } => Some((*task, a)),
                        _ => None,
                    };
                    if let Some((id, a)) = edge
                        && let Some(row) =
                            delegated_task(&state, reader, id, a, event.seq.0, event.at)
                    {
                        delegated.insert(id, row);
                    }
                }
                let (thread_kind, thread, agent, task, author, text) = match event.event {
                    ProjectEvent::ObjectiveSet { objective, .. } => {
                        hidden.insert(objective.command);
                        continue;
                    }
                    ProjectEvent::TaskOpened { task, .. } if reader.task(&state, task.id) => {
                        let agent = agent_of(task.raised_by);
                        (
                            ThreadKind::Task,
                            task.id.to_string(),
                            agent,
                            Some(task.id),
                            agent.map_or_else(|| "builder".into(), |a| a.to_string()),
                            format!("{} {}", task.title, task.ask),
                        )
                    }
                    ProjectEvent::Task {
                        task,
                        event: task_event,
                    } if reader.task(&state, task) => {
                        let Some(text) = task_text(task_event) else {
                            continue;
                        };
                        let (author, agent) = match event.by {
                            x100_core::party::Actor::Agent(a) => (a.to_string(), Some(a)),
                            x100_core::party::Actor::Builder => ("builder".into(), None),
                            x100_core::party::Actor::Daemon => ("daemon".into(), None),
                        };
                        (
                            ThreadKind::Task,
                            task.to_string(),
                            agent,
                            Some(task),
                            author,
                            text,
                        )
                    }
                    ProjectEvent::Commented(c) => {
                        let (kind, task) = match &c.on {
                            Target::Task(id) if reader.task(&state, *id) => {
                                (ThreadKind::Task, Some(*id))
                            }
                            Target::Spec(id)
                                if matches!(reader, Reader::Builder)
                                    || state.tasks().any(|r| {
                                        reader.task(&state, r.task.id) && r.spec_ids().contains(id)
                                    }) =>
                            {
                                (ThreadKind::Spec, None)
                            }
                            Target::SpecItem { spec, item }
                                if matches!(reader, Reader::Builder)
                                    || state.tasks().any(|r| {
                                        reader.task(&state, r.task.id)
                                            && r.spec_links().iter().any(|s| {
                                                s.spec == *spec
                                                    && (s.item.as_ref() == Some(item)
                                                        || s.section.as_ref() == Some(item))
                                            })
                                    }) =>
                            {
                                (ThreadKind::Spec, None)
                            }
                            _ => continue,
                        };
                        let agent = agent_of(c.by);
                        (
                            kind,
                            c.on.to_string(),
                            agent,
                            task,
                            agent.map_or_else(|| "builder".into(), |a| a.to_string()),
                            c.body,
                        )
                    }
                    ProjectEvent::MessageSent(m) if chief_chat => {
                        let author = match m.route {
                            Route::BuilderToCeo => "builder".into(),
                            Route::CeoToBuilder => chief.map(|c| c.to_string()).unwrap_or_default(),
                            Route::DaemonToBuilder => "daemon".into(),
                            _ => continue,
                        };
                        (ThreadKind::Lead, "lead".into(), chief, None, author, m.body)
                    }
                    _ => continue,
                };
                rows.push(passage(
                    Reference {
                        thread_kind,
                        thread,
                        agent,
                        task,
                        run: None,
                        turn: None,
                        position: event.seq.0,
                        author,
                        time: event.at,
                    },
                    BlockKind::Message,
                    text,
                ));
            }
        }
        rows.extend(delegated.into_values());

        let allowed_agents: Vec<AgentId> = state
            .agents()
            .map(|a| a.id)
            .filter(|id| match reader {
                Reader::Builder => true,
                Reader::Run { agent: caller, .. } => caller == *id,
            })
            .filter(|id| q.agent.is_none_or(|want| want == *id))
            .collect();

        for agent in allowed_agents {
            let mut children = BTreeMap::<ThreadKey, Passage>::new();
            let mut child_rows = Vec::new();
            let use_fts = query_text.is_some() && q.kind != Some(BlockKind::Subagent);
            let filter = ItemFilter {
                query: use_fts.then(|| query_text.unwrap().to_owned()),
                agent_id: Some(agent),
                task_id: match reader {
                    Reader::Run { task, .. } => task.or(q.task),
                    Reader::Builder => q.task,
                },
                since: q.since,
                until: q.until,
                ..Default::default()
            };
            let matched = self.threads.search_items(&filter, 10_000)?;
            let mut sub_items = Vec::new();
            if !use_fts {
                sub_items = matched;
            } else {
                let mut need_children = BTreeSet::new();
                for (item, _) in &matched {
                    if let Some(driver) = item.driver_id
                        && item.parent_call.is_some()
                    {
                        need_children.insert(ThreadKey::driver(agent, driver).to_string());
                    }
                }
                for parent_thread in need_children {
                    for kind in ["subagent_start", "subagent_end", "capture_gap"] {
                        for item in self.threads.read_thread_kind(&parent_thread, kind)? {
                            sub_items.push((item, None));
                        }
                    }
                }
                sub_items.extend(matched);
            }
            for (item, snippet) in sub_items {
                if matches!(reader, Reader::Run { task, .. } if item.task_id != task) {
                    continue;
                }
                let Some(driver) = item.driver_id else {
                    continue;
                };
                let parent = ThreadKey::driver(agent, driver);
                let key = item
                    .parent_call
                    .as_ref()
                    .map_or_else(|| parent.clone(), |c| parent.child(c));
                if key.is_unattributed() {
                    continue;
                }
                let r = Reference {
                    thread_kind: ThreadKind::Agent,
                    thread: key.to_string(),
                    agent: Some(agent),
                    task: item.task_id,
                    run: Some(driver),
                    turn: item.turn,
                    position: item.position.0,
                    author: item.author.clone(),
                    time: item.at,
                };
                let (kind, text) = match item.body {
                    ItemBody::Text { text } => (BlockKind::Message, snippet.unwrap_or(text)),
                    ItemBody::Input {
                        kind: InputKind::StartPack,
                        ..
                    } => continue,
                    ItemBody::Input { text, .. } => {
                        let mut r = r;
                        r.author = "inbox".into();
                        child_rows.push((
                            key,
                            passage(r, BlockKind::Message, snippet.unwrap_or(text)),
                        ));
                        continue;
                    }
                    ItemBody::Thinking { text } => (BlockKind::Thinking, snippet.unwrap_or(text)),
                    ItemBody::ToolCall { name, input, .. } => (
                        BlockKind::Tool,
                        snippet.unwrap_or_else(|| format!("{name} {input}")),
                    ),
                    ItemBody::ToolResult { output, .. } => {
                        (BlockKind::Tool, snippet.unwrap_or(output))
                    }
                    ItemBody::Command {
                        command, output, ..
                    } => (
                        BlockKind::Tool,
                        snippet.unwrap_or_else(|| match output {
                            Some(out) if !out.is_empty() => format!("{command}\n{out}"),
                            _ => command,
                        }),
                    ),
                    ItemBody::FileChange { changes, .. } => {
                        (BlockKind::Tool, snippet.unwrap_or_else(|| changes.to_string()))
                    }
                    ItemBody::SubagentStart {
                        call,
                        description,
                        model,
                        ..
                    } if !key.is_child() => {
                        let child = parent.child(call);
                        if child.is_unattributed() {
                            continue;
                        }
                        let mut row =
                            passage(r, BlockKind::Subagent, description.unwrap_or_default());
                        row.model = model;
                        row.child = Some(child.to_string());
                        row.capture = Some(Capture::Whole);
                        row.child_state = Some(ThreadState::Running);
                        row.last_active = Some(row.reference.time);
                        children.insert(child, row);
                        continue;
                    }
                    ItemBody::SubagentEnd { call, how } if !key.is_child() => {
                        let child = parent.child(call);
                        if let Some(row) = children.get_mut(&child) {
                            row.last_active = Some(row.last_active.unwrap_or(r.time).max(r.time));
                            row.child_state = Some(match &how {
                                SubEnd::Completed { .. } => ThreadState::Ended,
                                SubEnd::Failed { .. } => ThreadState::Failed,
                            });
                            row.outcome = Some(match how {
                                SubEnd::Completed { summary } => {
                                    summary.unwrap_or_else(|| "completed".into())
                                }
                                SubEnd::Failed { detail } => detail,
                            });
                        }
                        continue;
                    }
                    ItemBody::CaptureGap {
                        call: Some(call),
                        why,
                    } if !key.is_child() => {
                        let child = parent.child(call);
                        if let Some(row) = children.get_mut(&child) {
                            row.last_active = Some(row.last_active.unwrap_or(r.time).max(r.time));
                            match &mut row.capture {
                                Some(Capture::Partial { why: reasons }) => reasons.push(why),
                                other => *other = Some(Capture::Partial { why: vec![why] }),
                            }
                        }
                        continue;
                    }
                    ItemBody::Usage { usage } if key.is_child() => {
                        if let Some(row) = children.get_mut(&key) {
                            row.context_tokens = Some(usage.all_input());
                            row.last_active = Some(row.last_active.unwrap_or(r.time).max(r.time));
                        }
                        continue;
                    }
                    _ => continue,
                };
                child_rows.push((key, passage(r, kind, text)));
            }
            for (key, row) in child_rows {
                if key.is_child() {
                    let Some(link) = children.get_mut(&key) else {
                        continue;
                    };
                    link.last_active = Some(
                        link.last_active
                            .unwrap_or(row.reference.time)
                            .max(row.reference.time),
                    );
                }
                rows.push(row);
            }
            rows.extend(children.into_values());
        }

        let clean = |source: &str| {
            let mut text = source.to_owned();
            for command in &hidden {
                if !command.is_empty() {
                    text = text.replace(command, "[redacted]");
                }
            }
            redact(&text)
        };
        for p in &mut rows {
            p.quote = clean(&p.quote);
            p.outcome = p
                .outcome
                .as_deref()
                .map(|s| clean(s).chars().take(800).collect());
            if let Some(Capture::Partial { why }) = &mut p.capture {
                for partial in why {
                    if let Partial::Gap { detail } = partial {
                        *detail = clean(detail).chars().take(400).collect();
                    }
                }
            }
            p.model = p.model.as_deref().map(clean);
            if let Some(t) = p.reference.task.and_then(|id| state.task(id)) {
                p.task_state = Some(TaskStatus::of(&state, t));
                p.landed = Some(t.merged.is_some());
            }
        }
        rows.retain(|p| {
            visible(q, p, &state, reader)
                && clean(&p.reference.thread) == p.reference.thread
                && p.child.as_ref().is_none_or(|id| clean(id) == *id)
                && query_text.is_none_or(|qt| matches_words(&p.quote, qt))
        });
        if q.kind == Some(BlockKind::Subagent) {
            rows.sort_by_key(|p| {
                std::cmp::Reverse((
                    p.last_active.unwrap_or(p.reference.time),
                    p.reference.position,
                ))
            });
        }
        if let Some(anchor) = &q.around
            && !rows.iter().any(|p| &p.reference == anchor)
        {
            return Ok(Vec::new());
        }
        let limit = q.limit.unwrap_or(20).min(100) as usize;
        if let Some(anchor) = &q.around {
            rows.sort_by_key(|p| {
                (
                    p.reference.position.abs_diff(anchor.position),
                    p.reference.position,
                )
            });
            rows.truncate(limit);
            rows.sort_by_key(|p| p.reference.position);
        } else if q.kind == Some(BlockKind::Subagent) || q.thread.is_none() {
            rows.sort_by_key(|p| {
                std::cmp::Reverse((
                    p.last_active.unwrap_or(p.reference.time),
                    p.reference.position,
                ))
            });
        } else {
            rows.sort_by_key(|p| p.reference.position);
            if q.before.is_some() {
                rows.reverse()
            }
        }
        rows.truncate(limit);
        let cap = if query_text.is_some() { 800 } else { 2000 };
        for p in &mut rows {
            p.quote = p.quote.chars().take(cap).collect();
        }
        Ok(rows)
    }
}
