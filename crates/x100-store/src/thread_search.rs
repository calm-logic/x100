use std::collections::{BTreeMap, BTreeSet};

use x100_core::fold::{LeaseRecord, ProjectState};
use x100_core::id::{AgentId, RunId, TaskId};
use x100_core::party::Party;
use x100_core::run::{LeaseState, RunPurpose};
use x100_core::task::Verdict;
use x100_core::task_search::{self, TaskStatus};
use x100_core::thread::{
    Capture, InputKind, ItemBody, Partial, Pos, SubEnd, ThreadItem, ThreadKey, ThreadKind,
    ThreadState, UNATTRIBUTED_PREFIX,
};
use x100_core::thread_search::{
    BlockKind, BoundRun, ChildRun, Continuation, DEFAULT_BYTE_BUDGET, MAX_BYTE_BUDGET, Passage,
    Query, Reference, SearchResult, SessionState,
};
use x100_core::time::Timestamp;

use crate::threads::{AuthScope, ItemFilter, Order, Page};
use crate::{Error, ProjectStore, Result};

#[derive(Clone, Copy, Debug)]
pub enum Reader {
    Builder,
    Run {
        run: RunId,
        agent: AgentId,
        task: Option<TaskId>,
        purpose: RunPurpose,
        parent_run: Option<RunId>,
    },
}

impl Reader {
    pub fn of_run(state: &ProjectState, agent: AgentId, run: RunId) -> Self {
        let acting = state.leases_of_run(run).last().and_then(|l| l.task);
        match state.run(run) {
            Some(rec) => Self::Run {
                run,
                agent: rec.run.agent,
                task: acting.or(rec.run.task),
                purpose: rec.run.purpose,
                parent_run: rec.run.parent,
            },
            None => Self::Run {
                run,
                agent,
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
        if let Some(d) = state.run(r) {
            if d.run.purpose == RunPurpose::Review {
                return true;
            }
            cur = d.run.parent;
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
        child_run: None,
        landed: None,
        task_state: None,
    }
}

fn lease_state_of(rec: &LeaseRecord) -> ThreadState {
    match &rec.state {
        LeaseState::Warm => ThreadState::Idle,
        LeaseState::Ended(_) => ThreadState::Ended,
        LeaseState::Failed(_) => ThreadState::Failed,
        _ => ThreadState::Running,
    }
}

fn allowed_subagent_calls(
    store: &ProjectStore,
    agent: AgentId,
    run: RunId,
) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    let parent_thread = ThreadKey::run(agent, run).to_string();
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
    for row in store.threads.run_threads_of(run)? {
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
}

impl Scope {
    fn build(store: &ProjectStore, state: &ProjectState, reader: Reader) -> Result<Self> {
        let Reader::Run {
            run,
            agent,
            task,
            purpose,
            parent_run,
        } = reader
        else {
            return Ok(Self { auth: None });
        };
        let in_review = is_review_lineage(state, reader);
        let project_lead = state.project().map(|p| p.lead);
        let allow_lead = !in_review
            && Some(agent) == project_lead
            && task.is_none_or(|id| {
                state.task(id).is_some_and(|t| {
                    t.task.raised_by == Party::Builder
                        && t.state.assignment().is_some_and(|a| a.assignee == agent)
                })
            });

        let mut allowed_tasks = BTreeSet::new();
        for rec in state.tasks() {
            if reader.can_read_task(state, rec.task.id) {
                allowed_tasks.insert(rec.task.id);
            }
        }
        if let Some(t) = task {
            allowed_tasks.insert(t);
        }

        let mut allowed_runs = BTreeSet::new();
        let mut allowed_run_threads = BTreeSet::new();
        allowed_runs.insert(run);
        allowed_run_threads.insert(ThreadKey::run(agent, run).to_string());
        let (sub_threads, sub_runs) = allowed_subagent_calls(store, agent, run)?;
        allowed_run_threads.extend(sub_threads);
        for r in sub_runs {
            if let Ok(rid) = r.parse::<RunId>() {
                allowed_runs.insert(rid);
            }
        }

        if let Some(parent) = parent_run
            && purpose != RunPurpose::Review
        {
            allowed_runs.insert(parent);
            if let Some(p) = state.run(parent) {
                allowed_run_threads.insert(ThreadKey::run(p.run.agent, parent).to_string());
            }
            if let Some(t) = store.threads.thread_for_run(parent)? {
                allowed_run_threads.insert(t);
            }
        }

        let children = if in_review {
            state.runs().filter(|r| r.run.parent == Some(run)).collect()
        } else {
            state.child_runs_of_agent(agent)
        };
        for child in children {
            if !in_review || child.run.purpose == RunPurpose::Review {
                allowed_runs.insert(child.run.id);
                allowed_run_threads
                    .insert(ThreadKey::run(child.run.agent, child.run.id).to_string());
            }
        }

        if !in_review {
            for earlier in state.continued_runs(run) {
                allowed_runs.insert(earlier);
                if let Some(e) = state.run(earlier) {
                    allowed_run_threads.insert(ThreadKey::run(e.run.agent, earlier).to_string());
                }
            }
        }

        let own_agent_task = if !in_review {
            task.map(|t| (agent, t))
        } else {
            None
        };

        let mut excluded_runs = Vec::new();
        if in_review {
            for r in state.runs() {
                if !allowed_runs.contains(&r.run.id) {
                    excluded_runs.push(r.run.id);
                }
            }
        }

        Ok(Self {
            auth: Some(AuthScope {
                allow_lead,
                allowed_tasks: allowed_tasks.into_iter().collect(),
                allowed_runs: allowed_runs.into_iter().collect(),
                allowed_run_threads: allowed_run_threads.into_iter().collect(),
                own_agent_task,
                excluded_runs,
            }),
        })
    }

    fn reads_lead(&self) -> bool {
        self.auth.as_ref().is_none_or(|a| a.allow_lead)
    }

    fn reads_task(&self, task: TaskId) -> bool {
        self.auth
            .as_ref()
            .is_none_or(|a| a.allowed_tasks.contains(&task))
    }

    fn names_run(&self, run: RunId) -> bool {
        self.auth
            .as_ref()
            .is_none_or(|a| a.allowed_runs.contains(&run))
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
                } if scope.names_run(parent) => {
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
            if !scope.reads_lead() {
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

    if run_id.is_some() {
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
        && !scope.reads_task(tid)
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
        if !scope.reads_task(child.task.id) || !scope.reads_task(parent) {
            continue;
        }
        if let Reader::Run { agent, task, .. } = reader
            && (agent != parent_agent || task != Some(parent))
        {
            continue;
        }
        let last_lease = state
            .leases()
            .filter(|d| d.run.agent == assignment.assignee && d.task == Some(child.task.id))
            .max_by_key(|d| d.started);
        let at = child.opened;
        let mut row = passage(
            Reference {
                thread_kind: ThreadKind::Task,
                thread: parent.to_string(),
                item_id: Some(format!("delegated:{}", child.task.id)),
                agent: Some(parent_agent),
                task: Some(child.task.id),
                run: last_lease.map(|d| d.lease.run),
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
        row.context_tokens = last_lease.and_then(|d| d.context.map(|c| c.used));
        row.model = last_lease.map(|d| d.grant.model.0.clone());
        row.last_active = [
            Some(at),
            child.done_at,
            child.thread.last().map(|e| e.at),
            last_lease.map(|d| d.ended.unwrap_or(d.started)),
        ]
        .into_iter()
        .flatten()
        .max();
        out.push(row);
    }
    out
}

fn listed_run(resolved: &ResolvedTarget) -> Option<RunId> {
    let named = resolved
        .thread
        .as_deref()
        .and_then(|t| t.parse::<ThreadKey>().ok())
        .filter(|k| !k.is_child())
        .map(|k| k.run);
    resolved.run_id.or(named)
}

fn child_runs(
    state: &ProjectState,
    reader: Reader,
    resolved: &ResolvedTarget,
) -> Result<Vec<Passage>> {
    let Some(listed) = listed_run(resolved) else {
        return Ok(Vec::new());
    };
    let owner = state.run(listed).map(|r| r.run.agent);
    if let Reader::Run { agent, .. } = reader
        && owner != Some(agent)
    {
        return Err(Error::BadQuery(format!(
            "you list the child runs of your own runs only, and {listed} is not one of yours"
        )));
    }
    let Some(owner) = owner else {
        return Ok(Vec::new());
    };
    let thread = ThreadKey::run(owner, listed).to_string();
    Ok(state
        .child_runs_of_agent(owner)
        .into_iter()
        .map(|child| child_run_row(state, owner, listed, &thread, child))
        .collect())
}

fn child_run_row(
    state: &ProjectState,
    owner: AgentId,
    listed: RunId,
    thread: &str,
    child: &x100_core::fold::RunRecord,
) -> Passage {
    let id = child.run.id;
    let latest = child.latest().and_then(|l| state.lease(l));
    let task = child.run.task.and_then(|t| state.task(t));
    let name = state.name_of(child.run.agent);
    let title = task.map_or("", |t| t.task.title.as_str());
    let mut row = passage(
        Reference {
            thread_kind: ThreadKind::Run,
            thread: thread.to_owned(),
            item_id: Some(format!("delegated:{id}")),
            agent: Some(owner),
            task: child.run.task,
            run: Some(listed),
            turn: None,
            position: child.opened_at.0,
            author: owner.to_string(),
            time: child.opened,
        },
        BlockKind::Subagent,
        format!("{name}: {title}"),
    );
    row.child = Some(ThreadKey::run(child.run.agent, id).to_string());
    row.model = latest.map(|l| l.grant.model.0.clone());
    row.outcome = task
        .and_then(|t| t.state.report())
        .map(|r| r.summary.clone());
    row.capture = Some(Capture::Partial {
        why: vec![Partial::SummaryOnly],
    });
    row.context_tokens = latest.and_then(|l| l.context.map(|c| c.used));
    row.child_state = latest.map(lease_state_of);
    row.last_active = [
        Some(child.opened),
        child.closed,
        latest.map(|l| l.ended.unwrap_or(l.started)),
    ]
    .into_iter()
    .flatten()
    .max();
    row.child_run = Some(ChildRun {
        run: id,
        agent: child.run.agent,
        name,
        continues: child.run.continues,
        session: SessionState::of(latest),
        reuse_refused: state.reuse_refused(owner, id).map(|why| why.words()),
    });
    row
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

fn visible(q: &Query, resolved: &ResolvedTarget, p: &Passage, state: &ProjectState) -> bool {
    let r = &p.reference;
    let task_child = q.kind == Some(BlockKind::Subagent)
        && p.child.is_some()
        && r.task.is_some_and(|t| {
            resolved
                .thread
                .as_ref()
                .is_some_and(|id| id == &t.to_string())
        });
    resolved
        .thread_kind
        .is_none_or(|v| v == r.thread_kind || (task_child && v == ThreadKind::Task))
        && q.kind.is_none_or(|v| v == p.kind)
        && resolved
            .thread
            .as_ref()
            .is_none_or(|v| v == &r.thread || task_child)
        && resolved.run_id.is_none_or(|v| Some(v) == r.run)
        && q.agent.is_none_or(|v| Some(v) == r.agent)
        && q.name.as_ref().is_none_or(|v| {
            r.agent
                .and_then(|a| state.agent(a))
                .is_some_and(|a| &a.name == v)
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

const PAGE: usize = 256;

const MESSAGE_KINDS: [&str; 11] = [
    "input",
    "text",
    "post",
    "lead_message",
    "task_note",
    "lead_report",
    "report",
    "task_opened",
    "review",
    "progress",
    "evidence",
];

const TOOL_KINDS: [&str; 4] = ["tool_call", "tool_result", "command", "file_change"];

fn passage_kinds(kind: Option<BlockKind>) -> Vec<&'static str> {
    match kind {
        Some(BlockKind::Message) => MESSAGE_KINDS.to_vec(),
        Some(BlockKind::Thinking) => vec!["thinking"],
        Some(BlockKind::Tool) => TOOL_KINDS.to_vec(),
        Some(BlockKind::Subagent) => vec!["subagent_start"],
        None => MESSAGE_KINDS
            .iter()
            .chain(&TOOL_KINDS)
            .copied()
            .chain(["thinking", "subagent_start"])
            .collect(),
    }
}

#[derive(Default)]
struct ParentLinks {
    started: BTreeSet<String>,
    ended: BTreeMap<String, (Timestamp, SubEnd)>,
    gaps: BTreeMap<String, Vec<(Timestamp, Partial)>>,
}

struct Links<'a> {
    store: &'a ProjectStore,
    auth: Option<&'a AuthScope>,
    parents: BTreeMap<String, ParentLinks>,
    synthesized: BTreeSet<String>,
}

impl<'a> Links<'a> {
    fn new(store: &'a ProjectStore, auth: Option<&'a AuthScope>) -> Self {
        Self {
            store,
            auth,
            parents: BTreeMap::new(),
            synthesized: BTreeSet::new(),
        }
    }

    fn all(&self, filter: &ItemFilter, order: Order) -> Result<Vec<ThreadItem>> {
        let mut out = Vec::new();
        loop {
            let page = Page {
                order,
                offset: out.len(),
                limit: PAGE,
            };
            let batch = self
                .store
                .threads
                .search_items_scoped(filter, self.auth, page)?;
            let done = batch.len() < PAGE;
            out.extend(batch.into_iter().map(|(item, _)| item));
            if done {
                return Ok(out);
            }
        }
    }

    fn parent(&mut self, thread: &str) -> Result<&ParentLinks> {
        if !self.parents.contains_key(thread) {
            let filter = ItemFilter {
                thread: Some(thread.to_owned()),
                kinds: vec!["subagent_start", "subagent_end", "capture_gap"],
                ..Default::default()
            };
            let mut links = ParentLinks::default();
            for item in self.all(&filter, Order::PositionAsc)? {
                match item.body {
                    ItemBody::SubagentStart { call, .. } => {
                        links.started.insert(call);
                    }
                    ItemBody::SubagentEnd { call, how } => {
                        links.ended.insert(call, (item.at, how));
                    }
                    ItemBody::CaptureGap {
                        call: Some(call),
                        why,
                    } => links.gaps.entry(call).or_default().push((item.at, why)),
                    _ => {}
                }
            }
            self.parents.insert(thread.to_owned(), links);
        }
        Ok(&self.parents[thread])
    }

    fn newest(&self, thread: &str, kinds: Vec<&'static str>) -> Result<Option<ThreadItem>> {
        let filter = ItemFilter {
            thread: Some(thread.to_owned()),
            kinds,
            ..Default::default()
        };
        let page = Page {
            order: Order::PositionDesc,
            offset: 0,
            limit: 1,
        };
        let mut found = self
            .store
            .threads
            .search_items_scoped(&filter, self.auth, page)?;
        Ok(found.pop().map(|(item, _)| item))
    }

    fn link(&mut self, parent: &ThreadKey, child: &ThreadKey, mut row: Passage) -> Result<Passage> {
        let call = child.call.clone().unwrap_or_default();
        let child_thread = child.to_string();
        let mut last = row.reference.time;
        row.child = Some(child_thread.clone());
        row.capture = Some(if child.is_unattributed() {
            Capture::Partial {
                why: vec![Partial::Unattributed],
            }
        } else {
            Capture::Whole
        });
        row.child_state = Some(ThreadState::Running);
        let links = self.parent(&parent.to_string())?;
        if let Some((at, how)) = links.ended.get(&call) {
            last = last.max(*at);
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
        for (at, why) in links.gaps.get(&call).into_iter().flatten() {
            last = last.max(*at);
            match &mut row.capture {
                Some(Capture::Partial { why: reasons }) => reasons.push(why.clone()),
                other => {
                    *other = Some(Capture::Partial {
                        why: vec![why.clone()],
                    })
                }
            }
        }
        if let Some(newest) = self.newest(&child_thread, Vec::new())? {
            last = last.max(newest.at);
        }
        if let Some(ItemBody::Usage { usage }) =
            self.newest(&child_thread, vec!["usage"])?.map(|i| i.body)
        {
            row.context_tokens = Some(usage.all_input());
        }
        row.last_active = Some(last);
        Ok(row)
    }

    fn unattributed(&mut self, item: &ThreadItem, key: &ThreadKey) -> Result<Option<Passage>> {
        if !self.synthesized.insert(key.to_string()) {
            return Ok(None);
        }
        let parent = key.parent();
        let row = passage(
            Reference {
                thread_kind: ThreadKind::Run,
                thread: parent.to_string(),
                item_id: Some(format!("unattributed:{key}")),
                agent: item.agent_id,
                task: item.task_id,
                run: item.run_id,
                turn: item.turn,
                position: item.position.0,
                author: item.author.clone(),
                time: item.at,
            },
            BlockKind::Subagent,
            "Unattributed subagent".into(),
        );
        let mut row = self.link(&parent, key, row)?;
        row.child_state = Some(ThreadState::Unknown);
        Ok(Some(row))
    }

    fn passages(
        &mut self,
        item: ThreadItem,
        snippet: Option<String>,
        listing: bool,
    ) -> Result<Vec<Passage>> {
        if item.thread_kind != ThreadKind::Run {
            let Some((kind, text)) = item_to_passage(&item, snippet) else {
                return Ok(Vec::new());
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
            return Ok(vec![passage(reference, kind, text)]);
        }
        let Ok(key) = item.thread.parse::<ThreadKey>() else {
            return Ok(Vec::new());
        };
        let agent = key.agent;
        let parent = key.parent();
        let reference = Reference {
            thread_kind: ThreadKind::Run,
            thread: key.to_string(),
            item_id: Some(item.item_id.clone()),
            agent: Some(agent),
            task: item.task_id,
            run: item.run_id.or(Some(key.run)),
            turn: item.turn,
            position: item.position.0,
            author: match &item.body {
                ItemBody::Input { .. } => "inbox".into(),
                _ => item.author.clone(),
            },
            time: item.at,
        };
        if let ItemBody::SubagentStart {
            call,
            child_run,
            description,
            model,
            ..
        } = &item.body
        {
            if key.is_child() {
                return Ok(Vec::new());
            }
            let mut row = passage(
                reference,
                BlockKind::Subagent,
                description.clone().unwrap_or_default(),
            );
            row.reference.run = (*child_run).or(row.reference.run);
            row.model = model.clone();
            return Ok(vec![self.link(&parent, &parent.child(call), row)?]);
        }
        let mut out = Vec::new();
        if key.is_child() {
            let call = key.call.clone().unwrap_or_default();
            let started = self.parent(&parent.to_string())?.started.contains(&call);
            if !started && !key.is_unattributed() {
                return Ok(Vec::new());
            }
            if !started && listing {
                out.extend(self.unattributed(&item, &key)?);
            }
        }
        let Some((kind, text)) = item_to_passage(&item, snippet) else {
            return Ok(out);
        };
        let mut p = passage(reference, kind, text);
        if key.is_unattributed() {
            p.capture = Some(Capture::Partial {
                why: vec![Partial::Unattributed],
            });
        }
        out.push(p);
        Ok(out)
    }
}

fn wanted(rows: &[Passage], limit: usize, continuation: Option<&Continuation>) -> bool {
    match continuation {
        Some(c) if c.item_id.is_some() => rows
            .iter()
            .position(|p| p.reference.item_id == c.item_id)
            .is_some_and(|i| rows.len() > i + limit),
        Some(c) => rows.len() > c.skip + limit,
        None => rows.len() > limit,
    }
}

impl ProjectStore {
    pub fn authorized_task_runs(&self, reader: Reader, task: TaskId) -> Result<Vec<BoundRun>> {
        let state = self.log.state();
        let scope = Scope::build(self, &state, reader)?;
        if !scope.reads_task(task) {
            return Ok(Vec::new());
        }
        let mut by_run: BTreeMap<RunId, BoundRun> = BTreeMap::new();
        for d in state
            .leases()
            .filter(|d| d.task == Some(task) || d.run.task == Some(task))
        {
            let filter = ItemFilter {
                thread_kind: Some(ThreadKind::Run),
                run_id: Some(d.lease.run),
                ..Default::default()
            };
            let page = Page {
                order: Order::TimeAsc,
                offset: 0,
                limit: 1,
            };
            if self
                .threads
                .search_items_scoped(&filter, scope.auth.as_ref(), page)?
                .is_empty()
            {
                continue;
            }
            let thread = ThreadKey::run(d.run.agent, d.lease.run).to_string();
            let entry = BoundRun {
                run: d.lease.run,
                thread,
                agent: d.run.agent,
                purpose: d.run.purpose,
                model: Some(d.grant.model.0.clone()),
                state: lease_state_of(d),
                started: Some(d.started),
                ended: d.ended,
            };
            by_run
                .entry(d.lease.run)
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

    pub fn search_threads(
        &self,
        reader: Reader,
        q: &Query,
        redact: impl Fn(&str) -> String,
    ) -> Result<SearchResult> {
        let state = self.log.state();
        let scope = Scope::build(self, &state, reader)?;
        let resolved = resolve_target(&state, reader, &scope, q)?;
        if resolved.forbidden {
            return Ok(SearchResult::default());
        }
        if (q.before.is_some() || q.after.is_some())
            && q.around.is_none()
            && resolved.thread.is_none()
        {
            return Err(Error::BadQuery(
                "`before` and `after` are positions within one thread: pass `thread` with them"
                    .into(),
            ));
        }
        let hidden: Vec<String> = state
            .objective()
            .map(|o| o.objective.command.clone())
            .filter(|c| !c.is_empty())
            .into_iter()
            .collect();
        let clean = |source: &str| {
            let mut text = source.to_owned();
            for command in &hidden {
                text = text.replace(command, "[redacted]");
            }
            redact(&text)
        };
        let query_text = q.query.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let listing_children = q.kind == Some(BlockKind::Subagent);
        let limit = q.limit.unwrap_or(20).min(100) as usize;
        let keep = |mut p: Passage| -> Option<Passage> {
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
            let shown = visible(q, &resolved, &p, &state)
                && clean(&p.reference.thread) == p.reference.thread
                && p.child.as_ref().is_none_or(|id| clean(id) == *id);
            shown.then_some(p)
        };
        let mut links = Links::new(self, scope.auth.as_ref());
        let mut filter = ItemFilter {
            query: query_text.map(str::to_owned),
            thread_kind: resolved.thread_kind,
            thread: resolved.thread.clone(),
            run_id: resolved.run_id,
            task_id: q.task,
            agent_id: q.agent,
            kinds: passage_kinds(q.kind),
            since: q.since,
            until: q.until,
            after_pos: q.after.map(Pos),
            before_pos: q.before.map(Pos),
            ..Default::default()
        };

        let mut rows: Vec<Passage> = Vec::new();
        if listing_children {
            filter.thread_kind = None;
            filter.thread = None;
            filter.run_id = None;
            filter.task_id = None;
            for item in links.all(&filter, Order::TimeDesc)? {
                for p in links.passages(item, None, true)? {
                    rows.extend(keep(p));
                }
            }
            filter.query = None;
            filter.kinds = Vec::new();
            filter.unattributed_children = true;
            for item in links.all(&filter, Order::TimeDesc)? {
                let Some(key) = item
                    .thread
                    .parse::<ThreadKey>()
                    .ok()
                    .filter(ThreadKey::is_child)
                else {
                    continue;
                };
                rows.extend(links.unattributed(&item, &key)?.and_then(keep));
            }
            rows.extend(
                delegated_subagents(&state, reader, &scope)
                    .into_iter()
                    .chain(child_runs(&state, reader, &resolved)?)
                    .filter(|p| query_text.is_none_or(|qt| matches_words(&p.quote, qt)))
                    .filter_map(&keep),
            );
            rows.sort_by_key(|p| {
                std::cmp::Reverse((
                    p.last_active.unwrap_or(p.reference.time),
                    p.reference.position,
                ))
            });
        } else if let Some(anchor) = &q.around {
            filter.thread_kind = Some(anchor.thread_kind);
            filter.thread = Some(anchor.thread.clone());
            filter.after_pos = None;
            filter.before_pos = Some(Pos(anchor.position + 1));
            let mut earlier = Vec::new();
            let mut offset = 0;
            while earlier.len() < limit {
                let page = Page {
                    order: Order::PositionDesc,
                    offset,
                    limit: PAGE,
                };
                let batch = self
                    .threads
                    .search_items_scoped(&filter, scope.auth.as_ref(), page)?;
                offset += batch.len();
                let done = batch.len() < PAGE;
                for (item, snippet) in batch {
                    for p in links.passages(item, snippet, true)? {
                        earlier.extend(keep(p));
                    }
                }
                if done {
                    break;
                }
            }
            if earlier.first().is_none_or(|p| &p.reference != anchor) {
                return Ok(SearchResult::default());
            }
            filter.before_pos = None;
            filter.after_pos = Some(Pos(anchor.position));
            let mut later = Vec::new();
            let mut offset = 0;
            while later.len() < limit {
                let page = Page {
                    order: Order::PositionAsc,
                    offset,
                    limit: PAGE,
                };
                let batch = self
                    .threads
                    .search_items_scoped(&filter, scope.auth.as_ref(), page)?;
                offset += batch.len();
                let done = batch.len() < PAGE;
                for (item, snippet) in batch {
                    for p in links.passages(item, snippet, true)? {
                        later.extend(keep(p));
                    }
                }
                if done {
                    break;
                }
            }
            rows = earlier.into_iter().chain(later).collect();
            rows.sort_by_key(|p| {
                (
                    p.reference.position.abs_diff(anchor.position),
                    p.reference.position,
                )
            });
            rows.truncate(limit);
            rows.sort_by_key(|p| p.reference.position);
        } else {
            let order = match (query_text, &resolved.thread, q.before) {
                (Some(_), _, _) => Order::Rank,
                (None, Some(_), Some(_)) => Order::PositionDesc,
                (None, Some(_), None) => Order::PositionAsc,
                (None, None, _) if resolved.run_id.is_some() => Order::TimeAsc,
                (None, None, _) => Order::TimeDesc,
            };
            let mut offset = 0;
            loop {
                let page = Page {
                    order,
                    offset,
                    limit: PAGE,
                };
                let batch = self
                    .threads
                    .search_items_scoped(&filter, scope.auth.as_ref(), page)?;
                offset += batch.len();
                let done = batch.len() < PAGE;
                for (item, snippet) in batch {
                    for p in links.passages(item, snippet, query_text.is_none())? {
                        rows.extend(keep(p));
                    }
                }
                if done || wanted(&rows, limit, q.continuation.as_ref()) {
                    break;
                }
            }
            if order == Order::TimeDesc {
                rows.sort_by_key(|p| {
                    std::cmp::Reverse((
                        p.last_active.unwrap_or(p.reference.time),
                        p.reference.position,
                    ))
                });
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
