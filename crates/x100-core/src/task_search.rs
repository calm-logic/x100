//! Finding tasks by what they say and where they stand. The agents' `search_tasks` and the
//! builder's MCP `tasks` share this filter, so the same question gets the same answer in both.
//! Numbers are the roadmap's: every task is numbered in opening order before any filter applies,
//! so a number stays the same whatever the search asks.

use serde::{Deserialize, Serialize};

use crate::capacity::Priority;
use crate::comment::Said;
use crate::fold::ProjectState;
use crate::fold::TaskRecord;
use crate::id::{AgentId, SpecId, TaskId};
use crate::spec::SpecPart;
use crate::task::{TaskState, task_code};

/// The matches a search returns when `limit` is left out.
pub const DEFAULT_LIMIT: usize = 20;
/// The most matches a search returns, whatever `limit` asks for.
pub const MAX_LIMIT: usize = 100;

/// A task's status as every interface shows it and every filter reads it: its state, without what
/// it is assigned to or reported with, and with In progress split by whether anyone is on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Discarded,
    NewIdea,
    Queued,
    /// In progress, and its assignee is on it now, or a task under it shows In progress: see
    /// [`ProjectState::task_on`].
    InProgress,
    /// In progress, and nobody is on it now: its assignee is idle, stopped, held after failures,
    /// without a driver, or at work on another task.
    Assigned,
    InReview,
    Promoting,
    Done,
}

impl TaskStatus {
    pub fn of(state: &ProjectState, task: &TaskRecord) -> TaskStatus {
        match &task.state {
            TaskState::Discarded(_) => TaskStatus::Discarded,
            TaskState::NewIdea => TaskStatus::NewIdea,
            TaskState::Queued(_) => TaskStatus::Queued,
            TaskState::InProgress(_) if state.task_on(task.task.id) => TaskStatus::InProgress,
            TaskState::InProgress(_) => TaskStatus::Assigned,
            TaskState::InReview(..) => TaskStatus::InReview,
            TaskState::Promoting(..) => TaskStatus::Promoting,
            TaskState::Done(..) => TaskStatus::Done,
        }
    }

    /// The name it has in tool results and filters.
    pub fn name(self) -> &'static str {
        match self {
            TaskStatus::Discarded => "discarded",
            TaskStatus::NewIdea => "new_idea",
            TaskStatus::Queued => "queued",
            TaskStatus::InProgress => "in_progress",
            TaskStatus::Assigned => "assigned",
            TaskStatus::InReview => "in_review",
            TaskStatus::Promoting => "promoting",
            TaskStatus::Done => "done",
        }
    }

    /// What an interface calls it.
    pub fn label(self) -> &'static str {
        match self {
            TaskStatus::Discarded => "Discarded",
            TaskStatus::NewIdea => "New idea",
            TaskStatus::Queued => "Queued",
            TaskStatus::InProgress => "In progress",
            TaskStatus::Assigned => "Assigned, waiting",
            TaskStatus::InReview => "In review",
            TaskStatus::Promoting => "Promoting",
            TaskStatus::Done => "Done",
        }
    }
}

/// What to find. Every field narrows the search, and a task must pass all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskFilter {
    /// Words that must all appear, ignoring case, in a task's number, id, title, ask, comments
    /// or linked specification codes and text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// Any of these states; empty means any state, discarded tasks included.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub status: Vec<TaskStatus>,
    /// The agent it is assigned to, by its id or its role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// The task it is directly under, by its id or number (T-004).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// A first-class specification by its id or code (PRD-105), or a heading or line item of a
    /// spec as a task linked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    /// How many matches to return, at most; [`DEFAULT_LIMIT`] if left out, and never more than
    /// [`MAX_LIMIT`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// The matches of a search, each with its roadmap number, and how many there were in all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search<'a> {
    pub matches: Vec<Numbered<'a>>,
    pub total: usize,
}

/// A task with its roadmap number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Numbered<'a> {
    pub number: usize,
    pub task: &'a TaskRecord,
}

impl Numbered<'_> {
    pub fn code(&self) -> String {
        task_code(self.number)
    }
}

/// The task's roadmap number, from 1, in opening order.
pub fn number_of(state: &ProjectState, id: TaskId) -> Option<usize> {
    state
        .opened_tasks()
        .iter()
        .position(|t| t.task.id == id)
        .map(|i| i + 1)
}

/// A task by its id (`tsk_...`) or its roadmap number (`T-004`, or `4`).
pub fn find<'a>(state: &'a ProjectState, reference: &str) -> Result<Numbered<'a>, String> {
    let reference = reference.trim();
    if reference.starts_with("tsk_") {
        let id: TaskId = reference
            .parse()
            .map_err(|_| format!("`{reference}` is not a task id"))?;
        return state
            .task(id)
            .and_then(|task| {
                Some(Numbered {
                    number: number_of(state, id)?,
                    task,
                })
            })
            .ok_or_else(|| format!("no task {reference} in this project"));
    }
    let digits = reference
        .strip_prefix("T-")
        .or_else(|| reference.strip_prefix("t-"))
        .unwrap_or(reference);
    let number: usize = digits.parse().map_err(|_| {
        format!("`{reference}` is neither a task id (tsk_...) nor a number (T-004)")
    })?;
    state
        .opened_tasks()
        .into_iter()
        .enumerate()
        .find(|(i, _)| i + 1 == number)
        .map(|(i, task)| Numbered {
            number: i + 1,
            task,
        })
        .ok_or_else(|| format!("no task {} in this project", task_code(number)))
}

/// Runs `filter` over the project's tasks, in opening order.
pub fn search<'a>(state: &'a ProjectState, filter: &TaskFilter) -> Result<Search<'a>, String> {
    let limit = match filter.limit {
        Some(0) => return Err("`limit` must be at least 1".into()),
        Some(n) => n.min(MAX_LIMIT),
        None => DEFAULT_LIMIT,
    };
    let parent = match &filter.parent {
        Some(p) => Some(find(state, p)?.task.task.id),
        None => None,
    };
    let assignees = match &filter.assignee {
        Some(a) => Some(assignees(state, a)?),
        None => None,
    };
    let spec = filter.spec.as_deref().map(|s| SpecMatch::new(state, s));
    let query = filter.query.as_deref().map(|q| q.to_lowercase());

    let mut matches = Vec::new();
    for (i, task) in state.opened_tasks().into_iter().enumerate() {
        let numbered = Numbered {
            number: i + 1,
            task,
        };
        if !filter.status.is_empty() && !filter.status.contains(&TaskStatus::of(state, task)) {
            continue;
        }
        if let Some(p) = parent
            && task.task.parent != Some(p)
        {
            continue;
        }
        if let Some(ids) = &assignees {
            let holder = task.state.assignment().map(|a| a.assignee);
            if !holder.is_some_and(|h| ids.contains(&h)) {
                continue;
            }
        }
        if let Some(priority) = filter.priority
            && task.priority != priority
        {
            continue;
        }
        if let Some(spec) = &spec
            && !spec.matches(state, task)
        {
            continue;
        }
        if let Some(q) = &query
            && !words_in(state, numbered, q)
        {
            continue;
        }
        matches.push(numbered);
    }
    let total = matches.len();
    matches.truncate(limit);
    Ok(Search { matches, total })
}

/// The agents an assignee names: one by id, or every agent in a role.
fn assignees(state: &ProjectState, named: &str) -> Result<Vec<AgentId>, String> {
    let named = named.trim();
    if let Ok(id) = named.parse::<AgentId>() {
        return Ok(vec![id]);
    }
    let ids: Vec<AgentId> = state
        .agents()
        .filter(|a| a.role.eq_ignore_ascii_case(named))
        .map(|a| a.id)
        .collect();
    if ids.is_empty() {
        return Err(format!("no agent has the id or role `{named}`"));
    }
    Ok(ids)
}

/// A specification named in a filter, resolved once: the first-class ids it stands for, and the
/// words a legacy link to it would carry.
struct SpecMatch {
    ids: Vec<SpecId>,
    words: String,
}

impl SpecMatch {
    fn new(state: &ProjectState, named: &str) -> SpecMatch {
        let named = named.trim();
        let ids: Vec<SpecId> = match named.parse::<SpecId>() {
            Ok(id) => vec![id],
            Err(_) => state
                .spec_entities()
                .filter(|s| {
                    s.spec
                        .code
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(named))
                })
                .map(|s| s.spec.id)
                .collect(),
        };
        SpecMatch {
            ids,
            words: named.to_lowercase(),
        }
    }

    fn matches(&self, _state: &ProjectState, task: &TaskRecord) -> bool {
        if task.task.spec_ids.iter().any(|id| self.ids.contains(id)) {
            return true;
        }
        task.task
            .spec_links()
            .iter()
            .any(|part| part_is(part, &self.words))
    }
}

/// Whether a legacy spec link names `words`: its heading, its whole line item, or the code that
/// opens the line item (`BRD-1`).
fn part_is(part: &SpecPart, words: &str) -> bool {
    let heading = part
        .section
        .as_deref()
        .is_some_and(|s| s.to_lowercase() == words);
    let item = part.item.as_deref().is_some_and(|i| {
        let i = i.to_lowercase();
        i == words || i.split_whitespace().next() == Some(words)
    });
    heading || item
}

/// Whether every word of `query` (lowercased) appears in the task's searchable text.
fn words_in(state: &ProjectState, numbered: Numbered<'_>, query: &str) -> bool {
    let task = numbered.task;
    let mut text = format!(
        "{} {} {} {}",
        numbered.code(),
        task.task.id,
        task.task.title,
        task.task.ask
    );
    for part in task.task.spec_links() {
        for s in [part.section.as_deref(), part.item.as_deref()]
            .into_iter()
            .flatten()
        {
            text.push(' ');
            text.push_str(s);
        }
    }
    for id in &task.task.spec_ids {
        if let Some(spec) = state.spec_entity(*id) {
            text.push(' ');
            text.push_str(spec.spec.code.as_deref().unwrap_or_default());
            text.push(' ');
            text.push_str(&spec.spec.title);
        }
    }
    for entry in &task.thread {
        match &entry.said {
            Said::Comment(c) => {
                text.push(' ');
                text.push_str(&c.body);
            }
            Said::Report { report, .. } => {
                text.push(' ');
                text.push_str(&report.summary);
            }
            _ => {}
        }
    }
    let text = text.to_lowercase();
    query.split_whitespace().all(|word| text.contains(word))
}
