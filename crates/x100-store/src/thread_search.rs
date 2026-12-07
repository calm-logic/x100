use std::collections::{BTreeMap, BTreeSet};

use x100_core::comment::Target;
use x100_core::driver::{DriverState, RunPurpose};
use x100_core::fold::{DriverRecord, ProjectState};
use x100_core::id::{AgentId, DriverId, RunId, TaskId};
use x100_core::party::Party;
use x100_core::task::Verdict;
use x100_core::task_search::{self, TaskStatus};
use x100_core::thread::{
    Capture, InputKind, ItemBody, Partial, SubEnd, ThreadItem, ThreadKey, ThreadKind, ThreadState,
    UNATTRIBUTED_PREFIX,
};
use x100_core::thread_search::{
    BlockKind, BoundRun, Continuation, DEFAULT_BYTE_BUDGET, MAX_BYTE_BUDGET, Passage, Query,
    Reference, SearchResult,
};

use crate::threads::{AuthScope, ItemFilter};
use crate::{ProjectStore, Result};

#[derive(Clone, Copy, Debug)]
pub enum Reader {
    Builder,
    Run {
        run: RunId,
        agent: AgentId,
        driver: DriverId,
        task: Option<TaskId>,
        purpose: RunPurpose,
        parent_run: Option<RunId>,
    },
}

impl Reader {
    pub fn from_driver(state: &ProjectState, agent: AgentId, driver: DriverId) -> Self {
        match state.driver(driver) {
            Some(rec) => Self::Run {
                run: rec.driver.run,
                agent: rec.driver.agent,
                driver,
                task: rec.task.or(rec.driver.task),
                purpose: rec.driver.purpose,
                parent_run: rec.driver.parent_run,
            },
            None => Self::Run {
                run: RunId::from_driver(driver),
                agent,
                driver,
                task: None,
                purpose: RunPurpose::Work,
                parent_run: None,
            },
        }
    }

    fn can_read_task(self, state: &ProjectState, task: TaskId) -> bool {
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

fn driver_for_run(state: &ProjectState, run: RunId) -> Option<&DriverRecord> {
    state
        .drivers()
        .filter(|d| d.driver.run == run)
        .max_by_key(|d| d.started)
}

fn run_purpose(state: &ProjectState, run: RunId) -> Option<RunPurpose> {
    driver_for_run(state, run).map(|d| d.driver.purpose)
}

fn is_review_lineage(state: &ProjectState, reader: Reader) -> bool {
    let Reader::Run {
        purpose,
        parent_run,
        ..
    } = reader
    else {
        return false;
    };
    if purpose == RunPurpose::Review {
        return true;
    }
    let mut cur = parent_run;
    let mut hops = 0usize;
    while let Some(r) = cur
        && hops < 32
    {
        hops += 1;
        if let Some(d) = driver_for_run(state, r) {
            if d.driver.purpose == RunPurpose::Review {
                return true;
            }
            cur = d.driver.parent_run;
        } else {
            break;
        }
    }
    false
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

fn driver_state_of(rec: &DriverRecord) -> ThreadState {
    match &rec.state {
        DriverState::Warm => ThreadState::Idle,
        DriverState::Ended(_) => ThreadState::Ended,
        DriverState::Failed(_) => ThreadState::Failed,
        _ => ThreadState::Running,
    }
}

fn allowed_subagent_calls(
    store: &ProjectStore,
    agent: AgentId,
    driver: DriverId,
) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    let parent_thread = ThreadKey::driver(agent, driver).to_string();
    let starts = store
        .threads
        .read_thread_kind(&parent_thread, "subagent_start")?;
    let mut verified = BTreeSet::new();
    for item in starts {
        if let ItemBody::SubagentStart { call, .. } = item.body {
            verified.insert(call);
        }
    }
    let mut threads = BTreeSet::new();
    let mut runs = BTreeSet::new();
    for row in store.threads.run_threads_for_driver(driver)? {
        let Some(call) = row.parent_call else {
            continue;
        };
        if verified.contains(&call) || call.starts_with(UNATTRIBUTED_PREFIX) {
            threads.insert(row.thread);
            if let Some(r) = row.run_id {
                runs.insert(r.to_string());
            }
        }
    }
    Ok((threads, runs))
}

struct Scope {
    auth: Option<AuthScope>,
    allow_lead: bool,
    allowed_tasks: BTreeSet<TaskId>,
    allowed_specs: BTreeSet<String>,
    allowed_runs: BTreeSet<RunId>,
    allowed_run_threads: BTreeSet<String>,
    own_agent_task: Option<(AgentId, TaskId)>,
    in_review: bool,
}

impl Scope {
    fn build(store: &ProjectStore, state: &ProjectState, reader: Reader) -> Result<Self> {
        let Reader::Run {
            run,
            agent,
            driver,
            task,
            purpose,
            parent_run,
        } = reader
        else {
            return Ok(Self {
                auth: None,
                allow_lead: true,
                allowed_tasks: BTreeSet::new(),
                allowed_specs: BTreeSet::new(),
                allowed_runs: BTreeSet::new(),
                allowed_run_threads: BTreeSet::new(),
                own_agent_task: None,
                in_review: false,
            });
        };
        let in_review = is_review_lineage(state, reader);
        let chief = state.project().map(|p| p.ceo);
        let allow_lead = !in_review
            && Some(agent) == chief
            && task.is_none_or(|id| {
                state.task(id).is_some_and(|t| {
                    t.task.raised_by == Party::Builder
                        && t.state.assignment().is_some_and(|a| a.assignee == agent)
                })
            });

        let mut allowed_tasks = BTreeSet::new();
        let mut allowed_specs = BTreeSet::new();
        for rec in state.tasks() {
            if reader.can_read_task(state, rec.task.id) {
                allowed_tasks.insert(rec.task.id);
                for sid in rec.spec_ids() {
                    allowed_specs.insert(Target::Spec(*sid).to_string());
                }
                for link in rec.spec_links() {
                    if let Some(item) = &link.item {
                        allowed_specs.insert(
                            Target::SpecItem {
                                spec: link.spec,
                                item: item.clone(),
                            }
                            .to_string(),
                        );
                    }
                    if let Some(section) = &link.section {
                        allowed_specs.insert(
                            Target::SpecItem {
                                spec: link.spec,
                                item: section.clone(),
                            }
                            .to_string(),
                        );
                    }
                }
            }
        }
        if let Some(t) = task {
            allowed_tasks.insert(t);
        }

        let mut allowed_runs = BTreeSet::new();
        let mut allowed_run_threads = BTreeSet::new();
        allowed_runs.insert(run);
        let own_driver_thread = ThreadKey::driver(agent, driver).to_string();
        allowed_run_threads.insert(own_driver_thread);
        for d in state.drivers().filter(|d| d.driver.run == run) {
            allowed_run_threads.insert(ThreadKey::driver(d.driver.agent, d.driver.id).to_string());
        }
        let (sub_threads, sub_runs) = allowed_subagent_calls(store, agent, driver)?;
        allowed_run_threads.extend(sub_threads);
        for r in sub_runs {
            if let Ok(rid) = r.parse::<RunId>() {
                allowed_runs.insert(rid);
            }
        }

        if let Some(parent) = parent_run {
            let parent_allowed = if !in_review {
                true
            } else if purpose == RunPurpose::Review {
                false
            } else {
                run_purpose(state, parent) == Some(RunPurpose::Review)
            };
            if parent_allowed {
                allowed_runs.insert(parent);
                for d in state.drivers().filter(|d| d.driver.run == parent) {
                    allowed_run_threads
                        .insert(ThreadKey::driver(d.driver.agent, d.driver.id).to_string());
                }
                if let Some(t) = store.threads.thread_for_run(parent)? {
                    allowed_run_threads.insert(t);
                }
            }
        }

        for d in state.drivers().filter(|d| d.driver.parent_run == Some(run)) {
            if !in_review || d.driver.purpose == RunPurpose::Review {
                allowed_runs.insert(d.driver.run);
                allowed_run_threads
                    .insert(ThreadKey::driver(d.driver.agent, d.driver.id).to_string());
            }
        }

        let own_agent_task = if !in_review {
            task.map(|t| (agent, t))
        } else {
            None
        };

        let mut excluded_runs = Vec::new();
        if in_review {
            for d in state.drivers() {
                if !allowed_runs.contains(&d.driver.run) {
                    excluded_runs.push(d.driver.run);
                }
            }
        }

        let auth = AuthScope {
            allow_lead,
            allowed_tasks: allowed_tasks.iter().copied().collect(),
            allowed_specs: allowed_specs.iter().cloned().collect(),
            allowed_runs: allowed_runs.iter().copied().collect(),
            allowed_run_threads: allowed_run_threads.iter().cloned().collect(),
            own_agent_task,
            excluded_runs,
        };
        Ok(Self {
            auth: Some(auth),
            allow_lead,
            allowed_tasks,
            allowed_specs,
            allowed_runs,
            allowed_run_threads,
            own_agent_task,
            in_review,
        })
    }

    fn allows_run_record(&self, rec: &DriverRecord) -> bool {
        if self.auth.is_none() {
            return true;
        }
        if self.allowed_runs.contains(&rec.driver.run) {
            return true;
        }
        let thread = ThreadKey::driver(rec.driver.agent, rec.driver.id).to_string();
        if self.allowed_run_threads.contains(&thread) {
            return true;
        }
        if !self.in_review
            && let Some((a, t)) = self.own_agent_task
            && rec.driver.agent == a
            && (rec.task == Some(t) || rec.driver.task == Some(t))
            && rec.driver.purpose != RunPurpose::Review
        {
            return true;
        }
        false
    }

    fn allows_item(&self, item: &ThreadItem) -> bool {
        if self.auth.is_none() {
            return true;
        }
        match item.thread_kind {
            ThreadKind::Lead => self.allow_lead,
            ThreadKind::Task => item
                .task_id
                .is_some_and(|t| self.allowed_tasks.contains(&t)),
            ThreadKind::Spec => self.allowed_specs.contains(&item.thread),
            ThreadKind::Run => {
                if let Some(r) = item.run_id
                    && self.allowed_runs.contains(&r)
                {
                    return true;
                }
                if self.allowed_run_threads.contains(&item.thread) {
                    return true;
                }
                if !self.in_review
                    && item.parent_call.is_none()
                    && let Some((a, t)) = self.own_agent_task
                    && item.agent_id == Some(a)
                    && item.task_id == Some(t)
                {
                    return true;
                }
                false
            }
        }
    }
}

struct ResolvedTarget {
    thread: Option<String>,
    run_id: Option<RunId>,
    thread_kind: Option<ThreadKind>,
    task_for_runs: Option<TaskId>,
    forbidden: bool,
}

fn resolve_target(
    store: &ProjectStore,
    state: &ProjectState,
    reader: Reader,
    scope: &Scope,
    q: &Query,
) -> Result<ResolvedTarget> {
    let mut thread = q.thread.clone();
    let mut run_id = q.run;
    let mut thread_kind = q.thread_kind;
    let mut task_for_runs = None;

    if let Some(ref raw) = q.thread {
        let trimmed = raw.trim();
        if trimmed == "self" {
            match reader {
                Reader::Run { run, .. } => {
                    run_id = Some(run);
                    thread = None;
                    thread_kind = Some(ThreadKind::Run);
                }
                Reader::Builder => {
                    return Ok(ResolvedTarget {
                        thread: None,
                        run_id: None,
                        thread_kind: None,
                        task_for_runs: None,
                        forbidden: true,
                    });
                }
            }
        } else if trimmed == "parent" {
            match reader {
                Reader::Run {
                    parent_run: Some(parent),
                    ..
                } if scope.auth.is_none() || scope.allowed_runs.contains(&parent) => {
                    run_id = Some(parent);
                    thread = None;
                    thread_kind = Some(ThreadKind::Run);
                }
                _ => {
                    return Ok(ResolvedTarget {
                        thread: None,
                        run_id: None,
                        thread_kind: None,
                        task_for_runs: None,
                        forbidden: true,
                    });
                }
            }
        } else if trimmed == "lead" {
            thread = Some("lead".into());
            thread_kind = Some(ThreadKind::Lead);
            if scope.auth.is_some() && !scope.allow_lead {
                return Ok(ResolvedTarget {
                    thread: None,
                    run_id: None,
                    thread_kind: None,
                    task_for_runs: None,
                    forbidden: true,
                });
            }
        } else if let Ok(rid) = trimmed.parse::<RunId>() {
            run_id = Some(rid);
            thread = None;
            thread_kind = Some(ThreadKind::Run);
        } else if let Ok(tid) = trimmed.parse::<TaskId>() {
            thread = Some(tid.to_string());
            task_for_runs = Some(tid);
        } else if let Ok(numbered) = task_search::find(state, trimmed) {
            let tid = numbered.task.task.id;
            thread = Some(tid.to_string());
            task_for_runs = Some(tid);
        }
    }

    if let Some(rid) = run_id {
        if scope.auth.is_some() {
            let allowed = scope.allowed_runs.contains(&rid)
                || store
                    .threads
                    .thread_for_run(rid)?
                    .is_some_and(|t| scope.allowed_run_threads.contains(&t))
                || driver_for_run(state, rid).is_some_and(|d| scope.allows_run_record(d));
            if !allowed {
                return Ok(ResolvedTarget {
                    thread: None,
                    run_id: None,
                    thread_kind: None,
                    task_for_runs: None,
                    forbidden: true,
                });
            }
        }
        thread_kind = Some(ThreadKind::Run);
    }

    if task_for_runs.is_none()
        && let Some(tid) = q.task
        && q.thread.is_none()
        && q.run.is_none()
        && (q.thread_kind == Some(ThreadKind::Task) || q.thread_kind.is_none())
    {
        task_for_runs = Some(tid);
    }

    if let Some(tid) = task_for_runs
        && scope.auth.is_some()
        && !scope.allowed_tasks.contains(&tid)
    {
        if q.thread.is_some() {
            return Ok(ResolvedTarget {
                thread: None,
                run_id: None,
                thread_kind: None,
                task_for_runs: None,
                forbidden: true,
            });
        }
        task_for_runs = None;
    }

    Ok(ResolvedTarget {
        thread,
        run_id,
        thread_kind,
        task_for_runs,
        forbidden: false,
    })
}

fn delegated_subagents(state: &ProjectState, reader: Reader, scope: &Scope) -> Vec<Passage> {
    let mut out = Vec::new();
    for child in state.tasks() {
        let Some(parent) = child.task.parent else {
            continue;
        };
        let Some(assignment) = child.state.assignment() else {
            continue;
        };
        let Party::Agent(parent_agent) = assignment.delegator else {
            continue;
        };
        if scope.auth.is_some()
            && (!scope.allowed_tasks.contains(&child.task.id)
                || !scope.allowed_tasks.contains(&parent))
        {
            continue;
        }
        if let Reader::Run { agent, task, .. } = reader
            && (agent != parent_agent || task != Some(parent))
        {
            continue;
        }
        let last_driver = state
            .drivers()
            .filter(|d| d.driver.agent == assignment.assignee && d.task == Some(child.task.id))
            .max_by_key(|d| d.started);
        let at = child.opened;
        let mut row = passage(
            Reference {
                thread_kind: ThreadKind::Task,
                thread: parent.to_string(),
                item_id: Some(format!("delegated:{}", child.task.id)),
                agent: Some(parent_agent),
                task: Some(child.task.id),
                run: last_driver.map(|d| d.driver.run),
                turn: None,
                position: child.seq as u64,
                author: parent_agent.to_string(),
                time: at,
            },
            BlockKind::Subagent,
            format!("{} {}", child.task.title, child.task.ask),
        );
        row.child = Some(child.task.id.to_string());
        row.outcome = child
            .state
            .report()
            .map(|r| r.summary.clone())
            .or_else(|| child.discarded.clone());
        row.capture = Some(Capture::Partial {
            why: vec![Partial::SummaryOnly],
        });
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
        out.push(row);
    }
    out
}

fn item_to_passage(item: &ThreadItem, snippet: Option<String>) -> Option<(BlockKind, String)> {
    let text = match &item.body {
        ItemBody::Input {
            kind: InputKind::StartPack,
            ..
        } => return None,
        ItemBody::Input { text, .. }
        | ItemBody::Text { text }
        | ItemBody::Post { text, .. }
        | ItemBody::LeadMessage { text, .. }
        | ItemBody::TaskNote { text, .. } => {
            (BlockKind::Message, snippet.unwrap_or_else(|| text.clone()))
        }
        ItemBody::LeadReport { summary, .. } | ItemBody::Report { summary, .. } => (
            BlockKind::Message,
            snippet.unwrap_or_else(|| summary.clone()),
        ),
        ItemBody::TaskOpened { title, ask, .. } => (
            BlockKind::Message,
            snippet.unwrap_or_else(|| format!("{title} {ask}")),
        ),
        ItemBody::Review { verdict } => {
            let fallback = match verdict {
                Verdict::Accept => "accepted".into(),
                Verdict::SendBack { note, .. } => note.clone(),
                Verdict::Discard { reason } => reason.clone(),
            };
            (BlockKind::Message, snippet.unwrap_or(fallback))
        }
        ItemBody::Progress { note, .. } => {
            (BlockKind::Message, snippet.unwrap_or_else(|| note.clone()))
        }
        ItemBody::Evidence { summary, .. } => (
            BlockKind::Message,
            snippet.unwrap_or_else(|| summary.clone()),
        ),
        ItemBody::Thinking { text } => {
            (BlockKind::Thinking, snippet.unwrap_or_else(|| text.clone()))
        }
        ItemBody::ToolCall { name, input, .. } => (
            BlockKind::Tool,
            snippet.unwrap_or_else(|| format!("{name} {input}")),
        ),
        ItemBody::ToolResult { output, .. } => {
            (BlockKind::Tool, snippet.unwrap_or_else(|| output.clone()))
        }
        ItemBody::Command {
            command, output, ..
        } => (
            BlockKind::Tool,
            snippet.unwrap_or_else(|| match output {
                Some(out) if !out.is_empty() => format!("{command}\n{out}"),
                _ => command.clone(),
            }),
        ),
        ItemBody::FileChange { changes, .. } => (
            BlockKind::Tool,
            snippet.unwrap_or_else(|| changes.to_string()),
        ),
        _ => return None,
    };
    Some(text)
}

fn matches_words(text: &str, query: &str) -> bool {
    let lower = text.to_lowercase();
    query
        .split_whitespace()
        .take(32)
        .all(|word| lower.contains(&word.to_lowercase()))
}

fn visible(
    q: &Query,
    resolved: &ResolvedTarget,
    p: &Passage,
    state: &ProjectState,
    reader: Reader,
) -> bool {
    let r = &p.reference;
    let task_child = q.kind == Some(BlockKind::Subagent)
        && p.child.is_some()
        && r.task.is_some_and(|t| {
            resolved
                .thread
                .as_ref()
                .is_some_and(|id| id == &t.to_string())
        });
    let own_task_link = match reader {
        Reader::Run {
            agent,
            driver,
            task: Some(task),
            ..
        } if p.kind == BlockKind::Subagent => {
            r.thread_kind == ThreadKind::Task
                && r.thread == task.to_string()
                && resolved
                    .thread
                    .as_ref()
                    .is_some_and(|id| id == &ThreadKey::driver(agent, driver).to_string())
        }
        _ => false,
    };
    resolved.thread_kind.is_none_or(|v| {
        v == r.thread_kind
            || (task_child && v == ThreadKind::Task)
            || (own_task_link && v == ThreadKind::Run)
    }) && q.kind.is_none_or(|v| v == p.kind)
        && resolved
            .thread
            .as_ref()
            .is_none_or(|v| v == &r.thread || task_child || own_task_link)
        && resolved.run_id.is_none_or(|v| Some(v) == r.run)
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

fn slice_utf8(s: &str, max_bytes: usize) -> usize {
    if max_bytes >= s.len() {
        return s.len();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    if end == 0 && !s.is_empty() {
        s.chars().next().map_or(0, char::len_utf8)
    } else {
        end
    }
}

fn apply_budget_and_continuation(
    rows: Vec<Passage>,
    limit: usize,
    budget: usize,
    continuation: Option<&Continuation>,
) -> (Vec<Passage>, Option<Continuation>) {
    let start_idx = continuation.map_or(0, |c| {
        if let Some(ref item_id) = c.item_id
            && let Some(pos) = rows
                .iter()
                .position(|p| p.reference.item_id.as_deref() == Some(item_id.as_str()))
        {
            return pos;
        }
        c.skip.min(rows.len())
    });
    let mut offset = continuation.map_or(0, |c| c.text_offset);
    let mut out = Vec::new();
    let mut used_bytes = 0usize;

    for (idx, mut p) in rows.into_iter().enumerate().skip(start_idx) {
        if out.len() >= limit {
            return (
                out,
                Some(Continuation {
                    thread: Some(p.reference.thread.clone()),
                    after_position: Some(p.reference.position),
                    item_id: p.reference.item_id.clone(),
                    text_offset: 0,
                    skip: idx,
                }),
            );
        }
        if offset > 0 {
            let mut safe = offset.min(p.quote.len());
            while safe < p.quote.len() && !p.quote.is_char_boundary(safe) {
                safe += 1;
            }
            p.quote = p.quote[safe..].to_owned();
        }
        let item_bytes = p.quote.len().max(1);
        if used_bytes + item_bytes <= budget {
            used_bytes += item_bytes;
            out.push(p);
            offset = 0;
            continue;
        }
        let remaining = budget.saturating_sub(used_bytes);
        if remaining == 0 && !out.is_empty() {
            return (
                out,
                Some(Continuation {
                    thread: Some(p.reference.thread.clone()),
                    after_position: Some(p.reference.position),
                    item_id: p.reference.item_id.clone(),
                    text_offset: offset,
                    skip: idx,
                }),
            );
        }
        let take_max = remaining.max(1);
        let taken = slice_utf8(&p.quote, take_max);
        if taken < p.quote.len() {
            let next_offset = offset + taken;
            let cont = Continuation {
                thread: Some(p.reference.thread.clone()),
                after_position: Some(p.reference.position),
                item_id: p.reference.item_id.clone(),
                text_offset: next_offset,
                skip: idx,
            };
            p.quote.truncate(taken);
            out.push(p);
            return (out, Some(cont));
        }
        used_bytes += item_bytes;
        out.push(p);
        offset = 0;
    }

    (out, None)
}

impl ProjectStore {
    pub fn authorized_task_runs(&self, reader: Reader, task: TaskId) -> Result<Vec<BoundRun>> {
        let state = self.log.state();
        let scope = Scope::build(self, &state, reader)?;
        if scope.auth.is_some() && !scope.allowed_tasks.contains(&task) {
            return Ok(Vec::new());
        }
        let mut by_run: BTreeMap<RunId, BoundRun> = BTreeMap::new();
        for d in state
            .drivers()
            .filter(|d| d.task == Some(task) || d.driver.task == Some(task))
        {
            if !scope.allows_run_record(d) {
                continue;
            }
            let thread = ThreadKey::driver(d.driver.agent, d.driver.id).to_string();
            let entry = BoundRun {
                run: d.driver.run,
                thread,
                agent: d.driver.agent,
                purpose: d.driver.purpose,
                model: Some(d.driver.model.0.clone()),
                state: driver_state_of(d),
                started: Some(d.started),
                ended: d.ended,
            };
            by_run
                .entry(d.driver.run)
                .and_modify(|existing| {
                    if entry.started >= existing.started {
                        *existing = entry.clone();
                    }
                })
                .or_insert(entry);
        }
        let mut out: Vec<BoundRun> = by_run.into_values().collect();
        out.sort_by_key(|r| (r.started, r.run));
        Ok(out)
    }

    pub fn count_threads(&self, reader: Reader, q: &Query) -> Result<u64> {
        let state = self.log.state();
        let scope = Scope::build(self, &state, reader)?;
        let resolved = resolve_target(self, &state, reader, &scope, q)?;
        if resolved.forbidden {
            return Ok(0);
        }
        let filter = ItemFilter {
            query: q
                .query
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            thread_kind: resolved.thread_kind,
            thread: resolved.thread,
            run_id: resolved.run_id,
            task_id: q.task,
            agent_id: q.agent,
            since: q.since,
            until: q.until,
            after_pos: q.after.map(x100_core::thread::Pos),
            before_pos: q.before.map(x100_core::thread::Pos),
            ..Default::default()
        };
        self.threads
            .count_items_scoped(&filter, scope.auth.as_ref())
    }

    pub fn search_threads(
        &self,
        reader: Reader,
        q: &Query,
        redact: impl Fn(&str) -> String,
    ) -> Result<SearchResult> {
        let state = self.log.state();
        let scope = Scope::build(self, &state, reader)?;
        let resolved = resolve_target(self, &state, reader, &scope, q)?;
        if resolved.forbidden {
            return Ok(SearchResult::default());
        }
        let hidden: Vec<String> = state
            .objective()
            .map(|o| o.objective.command.clone())
            .filter(|c| !c.is_empty())
            .into_iter()
            .collect();
        let query_text = q.query.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let use_fts = query_text.is_some() && q.kind != Some(BlockKind::Subagent);
        let filter = ItemFilter {
            query: use_fts.then(|| query_text.unwrap().to_owned()),
            thread_kind: if q.kind == Some(BlockKind::Subagent) {
                None
            } else {
                resolved.thread_kind
            },
            thread: if q.kind == Some(BlockKind::Subagent) {
                None
            } else {
                resolved.thread.clone()
            },
            run_id: if q.kind == Some(BlockKind::Subagent) {
                None
            } else {
                resolved.run_id
            },
            task_id: if q.kind == Some(BlockKind::Subagent) {
                None
            } else {
                q.task
            },
            agent_id: q.agent,
            since: q.since,
            until: q.until,
            after_pos: q.after.map(x100_core::thread::Pos),
            before_pos: q.before.map(x100_core::thread::Pos),
            ..Default::default()
        };
        let matched = self
            .threads
            .search_items_scoped(&filter, scope.auth.as_ref(), 10_000)?;

        let mut rows: Vec<Passage> = Vec::new();
        if q.kind == Some(BlockKind::Subagent) {
            rows.extend(delegated_subagents(&state, reader, &scope));
        }

        let mut children: BTreeMap<ThreadKey, Passage> = BTreeMap::new();
        let mut child_rows: Vec<(ThreadKey, Passage)> = Vec::new();
        let mut sub_items: Vec<(ThreadItem, Option<String>)> = Vec::new();
        let mut need_parents = BTreeSet::new();
        for (item, _) in &matched {
            if item.thread_kind == ThreadKind::Run
                && let (Some(agent), Some(driver)) = (item.agent_id, item.driver_id)
                && item.parent_call.is_some()
            {
                let parent_thread = ThreadKey::driver(agent, driver).to_string();
                if use_fts || resolved.thread.as_deref() != Some(parent_thread.as_str()) {
                    need_parents.insert(parent_thread);
                }
            }
        }
        for parent_thread in need_parents {
            for kind in ["subagent_start", "subagent_end", "capture_gap"] {
                for item in self.threads.read_thread_kind(&parent_thread, kind)? {
                    if scope.allows_item(&item) {
                        sub_items.push((item, None));
                    }
                }
            }
        }
        sub_items.extend(matched);

        for (item, snippet) in sub_items {
            if !scope.allows_item(&item) {
                continue;
            }
            if item.thread_kind != ThreadKind::Run {
                let Some((kind, text)) = item_to_passage(&item, snippet) else {
                    continue;
                };
                let reference = Reference {
                    thread_kind: item.thread_kind,
                    thread: item.thread.clone(),
                    item_id: Some(item.item_id.clone()),
                    agent: item.agent_id,
                    task: item.task_id,
                    run: item.run_id,
                    turn: item.turn,
                    position: item.position.0,
                    author: item.author.clone(),
                    time: item.at,
                };
                rows.push(passage(reference, kind, text));
                continue;
            }

            let Some(driver) = item.driver_id else {
                continue;
            };
            let Some(agent) = item.agent_id else {
                continue;
            };
            let parent = ThreadKey::driver(agent, driver);
            let key = item
                .parent_call
                .as_ref()
                .map_or_else(|| parent.clone(), |c| parent.child(c));
            let reference = Reference {
                thread_kind: ThreadKind::Run,
                thread: key.to_string(),
                item_id: Some(item.item_id.clone()),
                agent: Some(agent),
                task: item.task_id,
                run: item.run_id.or_else(|| Some(RunId::from_driver(driver))),
                turn: item.turn,
                position: item.position.0,
                author: match &item.body {
                    ItemBody::Input { .. } => "inbox".into(),
                    _ => item.author.clone(),
                },
                time: item.at,
            };
            match &item.body {
                ItemBody::SubagentStart {
                    call,
                    child_run,
                    description,
                    model,
                    ..
                } if !key.is_child() => {
                    let child = parent.child(call);
                    let mut row = passage(
                        reference,
                        BlockKind::Subagent,
                        description.clone().unwrap_or_default(),
                    );
                    row.reference.run = (*child_run).or(row.reference.run);
                    row.model = model.clone();
                    row.child = Some(child.to_string());
                    row.capture = Some(if child.is_unattributed() {
                        Capture::Partial {
                            why: vec![Partial::Unattributed],
                        }
                    } else {
                        Capture::Whole
                    });
                    row.child_state = Some(ThreadState::Running);
                    row.last_active = Some(row.reference.time);
                    children.insert(child, row);
                }
                ItemBody::SubagentEnd { call, how } if !key.is_child() => {
                    let child = parent.child(call);
                    if let Some(row) = children.get_mut(&child) {
                        row.last_active = Some(
                            row.last_active
                                .unwrap_or(reference.time)
                                .max(reference.time),
                        );
                        row.child_state = Some(match how {
                            SubEnd::Completed { .. } => ThreadState::Ended,
                            SubEnd::Failed { .. } => ThreadState::Failed,
                        });
                        row.outcome = Some(match how {
                            SubEnd::Completed { summary } => {
                                summary.clone().unwrap_or_else(|| "completed".into())
                            }
                            SubEnd::Failed { detail } => detail.clone(),
                        });
                    }
                }
                ItemBody::CaptureGap {
                    call: Some(call),
                    why,
                } if !key.is_child() => {
                    let child = parent.child(call);
                    if let Some(row) = children.get_mut(&child) {
                        row.last_active = Some(
                            row.last_active
                                .unwrap_or(reference.time)
                                .max(reference.time),
                        );
                        match &mut row.capture {
                            Some(Capture::Partial { why: reasons }) => reasons.push(why.clone()),
                            other => {
                                *other = Some(Capture::Partial {
                                    why: vec![why.clone()],
                                })
                            }
                        }
                    }
                }
                ItemBody::Usage { usage } if key.is_child() => {
                    if let Some(row) = children.get_mut(&key) {
                        row.context_tokens = Some(usage.all_input());
                        row.last_active = Some(
                            row.last_active
                                .unwrap_or(reference.time)
                                .max(reference.time),
                        );
                    }
                }
                _ => {
                    let Some((kind, text)) = item_to_passage(&item, snippet) else {
                        continue;
                    };
                    let mut p = passage(reference, kind, text);
                    if key.is_unattributed() {
                        p.capture = Some(Capture::Partial {
                            why: vec![Partial::Unattributed],
                        });
                    }
                    child_rows.push((key, p));
                }
            }
        }

        for (key, row) in child_rows {
            if key.is_child() {
                if let Some(link) = children.get_mut(&key) {
                    link.last_active = Some(
                        link.last_active
                            .unwrap_or(row.reference.time)
                            .max(row.reference.time),
                    );
                } else if key.is_unattributed() {
                    let parent = key.parent();
                    let mut synth = passage(
                        Reference {
                            thread_kind: ThreadKind::Run,
                            thread: parent.to_string(),
                            item_id: Some(format!("unattributed:{}", key)),
                            agent: row.reference.agent,
                            task: row.reference.task,
                            run: row.reference.run,
                            turn: row.reference.turn,
                            position: row.reference.position,
                            author: row.reference.author.clone(),
                            time: row.reference.time,
                        },
                        BlockKind::Subagent,
                        "Unattributed subagent".into(),
                    );
                    synth.child = Some(key.to_string());
                    synth.capture = Some(Capture::Partial {
                        why: vec![Partial::Unattributed],
                    });
                    synth.child_state = Some(ThreadState::Unknown);
                    synth.last_active = Some(row.reference.time);
                    children.insert(key, synth);
                } else {
                    continue;
                }
            }
            rows.push(row);
        }
        rows.extend(children.into_values());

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
            visible(q, &resolved, p, &state, reader)
                && clean(&p.reference.thread) == p.reference.thread
                && p.child.as_ref().is_none_or(|id| clean(id) == *id)
                && query_text.is_none_or(|qt| matches_words(&p.quote, qt))
        });

        if let Some(anchor) = &q.around
            && !rows.iter().any(|p| &p.reference == anchor)
        {
            return Ok(SearchResult::default());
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
        } else if q.kind == Some(BlockKind::Subagent)
            || (resolved.thread.is_none() && resolved.run_id.is_none())
        {
            rows.sort_by_key(|p| {
                std::cmp::Reverse((
                    p.last_active.unwrap_or(p.reference.time),
                    p.reference.position,
                ))
            });
        } else {
            rows.sort_by_key(|p| p.reference.position);
            if q.before.is_some() {
                rows.reverse();
            }
        }

        let cap = if query_text.is_some() { 800 } else { 2000 };
        for p in &mut rows {
            if q.byte_budget.is_none() {
                p.quote = p.quote.chars().take(cap).collect();
            }
        }

        let budget =
            q.byte_budget
                .map_or(DEFAULT_BYTE_BUDGET, |b| b.clamp(1, MAX_BYTE_BUDGET)) as usize;
        let (passages, continuation) =
            apply_budget_and_continuation(rows, limit, budget, q.continuation.as_ref());

        let runs = match resolved.task_for_runs {
            Some(tid) if resolved.thread.is_some() => self.authorized_task_runs(reader, tid)?,
            _ => Vec::new(),
        };

        Ok(SearchResult {
            passages,
            continuation,
            runs,
        })
    }
}
